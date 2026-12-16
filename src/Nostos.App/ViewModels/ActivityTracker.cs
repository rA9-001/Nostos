namespace Nostos.App.ViewModels;

/// <summary>
/// Everything the program is doing right now, for the panel at the top of the window.
///
/// One place for all of it, whichever page started it, so that what is happening and how far it
/// has got can be read from anywhere in the window, and nothing has to be watched from the page it
/// started on. Several things can run at once; the panel shows the latest and says how many others
/// there are.
///
/// Two thresholds keep it honest without making it twitchy. Work that finishes inside
/// <see cref="ShowAfter"/> is never shown at all, because an indicator that appears and vanishes
/// inside two frames reads as a glitch. Work that is shown stays up for at least
/// <see cref="MinimumVisible"/>, so it can be read.
/// </summary>
public sealed class ActivityTracker : ObservableObject
{
    private readonly Func<TimeSpan, CancellationToken, Task> _delay;
    private readonly List<Entry> _entries = [];
    private Entry? _lastShown;
    private DateTimeOffset _shownAt;

    public ActivityTracker(Func<TimeSpan, CancellationToken, Task>? delay = null)
        => _delay = delay ?? ((duration, ct) => Task.Delay(duration, ct));

    public TimeSpan ShowAfter { get; init; } = TimeSpan.FromMilliseconds(180);

    public TimeSpan MinimumVisible { get; init; } = TimeSpan.FromMilliseconds(650);

    /// <summary>One thing being done.</summary>
    internal sealed class Entry(string caption, int? page, bool holdsRefresh)
    {
        public string Caption { get; set; } = caption;
        public string? Step { get; set; }
        public double? Fraction { get; set; }
        public int? Page { get; } = page;
        public bool HoldsRefresh { get; } = holdsRefresh;
    }

    public bool IsVisible
    {
        get;
        private set => SetField(ref field, value);
    }

    /// <summary>What the latest thing is: the panel's headline.</summary>
    public string? Caption => Current?.Caption;

    /// <summary>Where it has got to, in words: "3 of 12: Git". Null when it cannot say.</summary>
    public string? Step => Current?.Step;

    /// <summary>How far, from 0 to 1, when that is known. Null draws a bar that only says "working".</summary>
    public double? Fraction => Current?.Fraction;

    /// <summary>The page it was started from, so the panel can offer to go back there.</summary>
    public int? Page => Current?.Page;

    /// <summary>How many other things are running besides the one shown.</summary>
    public int Others => Math.Max(0, _entries.Count - 1);

    /// <summary>
    /// True while anything that must not overlap the background refresh is running. Long work on
    /// a page of its own, an update or a drive being read, does not hold the refresh up.
    /// </summary>
    public bool IsRunning => _entries.Any(e => e.HoldsRefresh);

    private Entry? Current => _entries.Count > 0 ? _entries[^1] : _lastShown;

    /// <param name="page">The page it belongs to, which the panel offers to go back to.</param>
    /// <param name="holdsRefresh">False for long work that a background re-read of the tweaks cannot disturb.</param>
    public Scope Begin(string caption, TimeSpan? showAfter = null, int? page = null, bool holdsRefresh = true)
    {
        var entry = new Entry(caption, page, holdsRefresh);
        _entries.Add(entry);
        RaiseAll();

        if (_entries.Count == 1 && !IsVisible)
            _ = ShowIfSlowAsync(showAfter ?? ShowAfter);

        return new Scope(this, entry);
    }

    private async Task ShowIfSlowAsync(TimeSpan showAfter)
    {
        await _delay(showAfter, CancellationToken.None).ConfigureAwait(true);

        // Finished inside the grace period: the user never needed to know it was working.
        if (_entries.Count == 0)
            return;

        IsVisible = true;
        _shownAt = DateTimeOffset.UtcNow;
    }

    private void Update(Entry entry, Action<Entry> change)
    {
        change(entry);
        if (_entries.Count > 0 && ReferenceEquals(entry, _entries[^1]))
            RaiseAll();
    }

    private async Task EndAsync(Entry entry)
    {
        if (!_entries.Remove(entry))
            return;

        if (_entries.Count > 0)
        {
            RaiseAll();
            return;
        }

        if (!IsVisible)
        {
            // Never became visible, so there is nothing to hold or to clear on screen.
            RaiseAll();
            return;
        }

        // Held on screen as it ended, at full, so the last thing read is that it finished.
        _lastShown = entry;
        if (entry.Fraction is not null)
            entry.Fraction = 1;
        RaiseAll();

        var shownFor = DateTimeOffset.UtcNow - _shownAt;
        if (shownFor < MinimumVisible)
            await _delay(MinimumVisible - shownFor, CancellationToken.None).ConfigureAwait(true);

        // Another operation may have started while this one was held. It owns the panel now,
        // and putting it away here would flicker the very thing the hold prevents.
        if (_entries.Count > 0)
            return;

        _lastShown = null;
        IsVisible = false;
        RaiseAll();
    }

    private void RaiseAll()
    {
        Raise(nameof(Caption));
        Raise(nameof(Step));
        Raise(nameof(Fraction));
        Raise(nameof(Page));
        Raise(nameof(Others));
        Raise(nameof(IsRunning));
    }

    /// <summary>One thing in progress, for its owner to describe as it goes and to end.</summary>
    public readonly struct Scope : IAsyncDisposable
    {
        private readonly ActivityTracker _owner;
        private readonly Entry _entry;

        internal Scope(ActivityTracker owner, Entry entry)
        {
            _owner = owner;
            _entry = entry;
        }

        /// <summary>A new headline, for work that moves from one stage to the next.</summary>
        public void Describe(string caption) => _owner.Update(_entry, e => e.Caption = caption);

        /// <summary>Where it is now, without a count.</summary>
        public void Step(string? step) => _owner.Update(_entry, e => e.Step = step);

        /// <summary>Where it is now, as "this many of that many", and in words.</summary>
        public void Report(int done, int total, string? step = null) => _owner.Update(_entry, e =>
        {
            e.Fraction = total > 0 ? Math.Clamp((double)done / total, 0, 1) : null;
            e.Step = step;
        });

        /// <summary>Where it is now, as a share of the whole.</summary>
        public void Report(double fraction, string? step = null) => _owner.Update(_entry, e =>
        {
            e.Fraction = Math.Clamp(fraction, 0, 1);
            e.Step = step;
        });

        public ValueTask DisposeAsync() => new(_owner.EndAsync(_entry));
    }
}
