using System.Globalization;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;

namespace Nostos.App.ViewModels;

/// <summary>One figure on the Watcher tab: what it is, its value, and a line under it.</summary>
public sealed record WatchTile(string Label, string Value, string Detail, bool IsBad, bool IsWarning);

/// <summary>
/// One figure of the weekly summary: this week's value, and how it compares with last week.
/// </summary>
/// <param name="Trend">"better", "worse", or "" when it is the same, not comparable, or neither.</param>
public sealed record WeekTile(string Label, string Value, string Compare, string Trend)
{
    public bool IsBetter => Trend == "better";
    public bool IsWorse => Trend == "worse";
    public bool HasTrend => Trend.Length > 0;
    public string TrendText => Trend.Length > 0 ? Strings.Get("watch.week." + Trend) : "";
}

/// <summary>One look in the ping history: a bar as tall as the answer took, or a red one for no answer.</summary>
public sealed record PingBar(double Height, bool IsLost, string Tip);

/// <summary>
/// The top of the Watcher tab. Without the watcher: what it would do, and the button that
/// installs it. With it: whether it is running, its latest figures, and the last hour of pings.
///
/// The list of what went wrong sits under this panel on the same page. Windows' own records are
/// in that list whether the watcher is installed or not, since reading them costs nothing.
/// </summary>
public sealed class WatchPanelViewModel : ObservableObject
{
    /// <summary>How often the open tab re-reads the watcher's file. It writes once a minute.</summary>
    public static readonly TimeSpan LiveInterval = TimeSpan.FromSeconds(20);

    public const double BarMax = 56;

    private readonly Func<WatchNow?>? _readNow;
    private readonly IWatchSettingsStore _store;
    private readonly Func<DateTime> _clock;
    private CancellationTokenSource? _live;
    private WatchStatus _status = WatchStatus.Off;
    private WatchNow? _now;
    private ProblemFacts? _facts;
    private WatchSettings _choice;
    private bool _read;

    /// <param name="runTest">Runs "watch-on" or "watch-off" through the page, which then reads again.</param>
    /// <param name="readNow">Reads the watcher's latest figures while the tab is open; null under a test.</param>
    /// <param name="store">The user's choices for the watcher; in memory when not given, as under a test.</param>
    /// <param name="clock">The time now, UTC, for the weekly summary.</param>
    public WatchPanelViewModel(
        Func<string, Task> runTest,
        Func<WatchNow?>? readNow = null,
        IWatchSettingsStore? store = null,
        Func<DateTime>? clock = null)
    {
        _readNow = readNow;
        _store = store ?? new MemoryWatchSettingsStore();
        _clock = clock ?? (() => DateTime.UtcNow);
        _choice = _store.Read();
        InstallCommand = new AsyncCommand(() => runTest("watch-on"));
        RemoveCommand = new AsyncCommand(() => runTest("watch-off"));
        TestAlertCommand = new AsyncCommand(() =>
        {
            _store.ShowAlert(WatchAlerts.Example());
            return Task.CompletedTask;
        });
    }

    /// <summary>Whether the deeper fixes may switch to a public DNS server. Only means anything with deeper fixes on.</summary>
    public bool AllowDnsSwitch
    {
        get => _choice.SwitchDns;
        set => Choose(_choice with { SwitchDns = value });
    }

    public AsyncCommand TestAlertCommand { get; }

    /// <summary>The weekly checkup also empties caches and temporary files. Off unless chosen.</summary>
    public bool CleanWeekly
    {
        get => _choice.CleanWeekly;
        set => Choose(_choice with { CleanWeekly = value });
    }

    /// <summary>A Windows notification when the watcher sees something go wrong. Off until the user turns it on.</summary>
    public bool AlertsOn
    {
        get => _choice.Alerts;
        set => Choose(_choice with { Alerts = value });
    }

    public bool FixQuick
    {
        get => _choice.Fixes == FixLevel.Quick;
        set { if (value) Choose(_choice with { Fixes = FixLevel.Quick }); }
    }

    public bool FixDeeper
    {
        get => _choice.Fixes == FixLevel.Deeper;
        set { if (value) Choose(_choice with { Fixes = FixLevel.Deeper }); }
    }

    public bool FixOff
    {
        get => _choice.Fixes == FixLevel.Off;
        set { if (value) Choose(_choice with { Fixes = FixLevel.Off }); }
    }

    public FixLevel FixLevel => _choice.Fixes;

    /// <summary>
    /// The choices, open. Folded by default: they are set once, and open they pushed the list
    /// the page is for below three cards.
    /// </summary>
    public bool ShowSettings
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(SettingsButton));
        }
    }

    public string SettingsButton => Strings.Get(ShowSettings ? "watch.settings.done" : "watch.settings.change");

    public AsyncCommand ToggleSettingsCommand => field ??= new AsyncCommand(() =>
    {
        ShowSettings = !ShowSettings;
        return Task.CompletedTask;
    });

    /// <summary>The choices in one line, for the folded card.</summary>
    public string SettingsSummary => string.Join(" · ",
        Strings.Get("watch.settings.fix." + _choice.Fixes.ToString().ToLowerInvariant()),
        Strings.Get(_choice.Alerts ? "watch.settings.alerts.on" : "watch.settings.alerts.off"),
        Strings.Get(_choice.CleanWeekly ? "watch.settings.clean.on" : "watch.settings.clean.off"));

    /// <summary>Saved at once, with the language, so the watcher's next look uses it.</summary>
    private void Choose(WatchSettings choice)
    {
        choice = choice with { Language = Strings.CodeOf(Strings.Language) };
        if (choice == _choice)
            return;
        _choice = choice;
        _store.Write(choice);
        Raise(nameof(AlertsOn));
        Raise(nameof(FixQuick));
        Raise(nameof(FixDeeper));
        Raise(nameof(FixOff));
        Raise(nameof(FixLevel));
        Raise(nameof(AllowDnsSwitch));
        Raise(nameof(CleanWeekly));
        Raise(nameof(SettingsSummary));
    }

    /// <summary>This week against last week: crashes, dropouts, time offline, ping, fixes.</summary>
    public IReadOnlyList<WeekTile> Week { get; private set; } = [];

    public bool HasWeek => ShowRunning && Week.Count > 0;

    /// <summary>"The last 7 days", or that the comparison starts once the watcher has a week behind it.</summary>
    public string WeekNote { get; private set; } = "";

    public AsyncCommand InstallCommand { get; }
    public AsyncCommand RemoveCommand { get; }

    public WatchStatus Status => _status;

    public bool ShowInstall => _read && _status == WatchStatus.Off;
    public bool ShowUnavailable => _read && _status == WatchStatus.Unavailable;
    public bool ShowStopped => _read && _status == WatchStatus.Stopped;
    public bool ShowRunning => _read && _status == WatchStatus.On;
    public bool IsInstalled => _status is WatchStatus.On or WatchStatus.Stopped;

    /// <summary>"Watching · last look at 10:41", or that the first look is still to come.</summary>
    public string RunningText => _now is { } now
        ? Strings.Format("watch.running", now.Utc.ToLocalTime().ToString("t", CultureInfo.CurrentCulture))
        : Strings.Get("watch.running.first");

    public IReadOnlyList<WatchTile> Tiles { get; private set; } = [];

    public bool HasTiles => ShowRunning && Tiles.Count > 0;

    public IReadOnlyList<PingBar> Bars { get; private set; } = [];

    public bool HasBars => ShowRunning && Bars.Count > 1;

    /// <summary>The heading over the list: with the watcher, everything; without it, only what Windows recorded.</summary>
    public string ListHeading => Strings.Get(_status == WatchStatus.On ? "watch.list.all" : "watch.list.windows");

    public bool ShowListHeading => _read;

    /// <summary>The page read the machine: the watcher's state and figures from it.</summary>
    public void Update(ProblemFacts? facts)
    {
        _read = true;
        _status = facts?.Watch ?? WatchStatus.Unavailable;
        _now = facts?.Now;
        _facts = facts;
        Build();
    }

    /// <summary>The tab is open: its figures follow the watcher's file. Closed: nothing is read.</summary>
    public void SetActive(bool active)
    {
        _live?.Cancel();
        _live = null;
        if (!active || _readNow is null)
            return;

        var stop = _live = new CancellationTokenSource();
        _ = LiveAsync(stop.Token);
    }

    private async Task LiveAsync(CancellationToken stop)
    {
        try
        {
            while (true)
            {
                await Task.Delay(LiveInterval, stop).ConfigureAwait(true);
                if (_status != WatchStatus.On)
                    continue;

                var now = await Task.Run(_readNow!, stop).ConfigureAwait(true);
                if (now is not null && now != _now)
                {
                    _now = now;
                    Build();
                }
            }
        }
        catch (OperationCanceledException)
        {
            // The tab was left.
        }
    }

    /// <summary>The language changed: the page's words, and the watcher's notifications from its next look.</summary>
    public void RefreshText()
    {
        Raise(nameof(SettingsSummary));
        Raise(nameof(SettingsButton));
        if (IsInstalled)
            Choose(_choice);
        Build();
    }

    private void Build()
    {
        Tiles = _now is { } now ? MakeTiles(now) : [];
        Bars = _now is { } n ? MakeBars(n) : [];

        if (_facts is { } facts)
        {
            var summary = WeeklySummary.Build(facts.Problems, facts.Days, facts.Fixes, _clock());
            Week = MakeWeek(summary);
            WeekNote = Strings.Get(summary.HasLastWeek ? "watch.week.note" : "watch.week.note.first");
        }

        Raise(null);
    }

    private static string Number(double value, string format = "0") => value.ToString(format, CultureInfo.CurrentCulture);

    /// <summary>The four figures: the connection, packet loss, memory, and the drive Windows is on.</summary>
    public static IReadOnlyList<WatchTile> MakeTiles(WatchNow now)
    {
        var tiles = new List<WatchTile>();

        // The connection: how fast it answers, against what is normal for this line.
        if (now.Down is { } down)
        {
            tiles.Add(new WatchTile(Strings.Get("watch.tile.ping"), Strings.Get("watch.tile.ping.down"),
                Strings.Get("problem.layer." + down), IsBad: true, IsWarning: false));
        }
        else if (now.PingMs is { } ms)
        {
            var slow = now.NormalMs is { } normal && ms > normal * 2 + 30;
            tiles.Add(new WatchTile(Strings.Get("watch.tile.ping"), Number(ms) + " ms",
                now.NormalMs is { } n ? Strings.Format("watch.tile.ping.normal", Number(n)) : Strings.Get("watch.tile.ping.learning"),
                IsBad: false, IsWarning: slow));
        }

        if (now.LossPercent is { } loss)
        {
            tiles.Add(new WatchTile(Strings.Get("watch.tile.loss"), Number(loss, "0.#") + " %", Strings.Get("watch.tile.loss.detail"),
                IsBad: loss >= WatchRules.LossOpenPercent, IsWarning: loss >= WatchRules.LossClosePercent));
        }

        if (now.MemoryPercent > 0)
        {
            tiles.Add(new WatchTile(Strings.Get("watch.tile.memory"), now.MemoryPercent + " %", Strings.Get("watch.tile.memory.detail"),
                IsBad: now.MemoryPercent >= WatchRules.MemoryHighPercent, IsWarning: now.MemoryPercent >= WatchRules.MemoryClearPercent));
        }

        if (now.TotalGb > 0)
        {
            var total = now.TotalGb >= 1000 ? Number(now.TotalGb / 1000, "0.#") + " TB" : Number(now.TotalGb) + " GB";
            tiles.Add(new WatchTile(Strings.Format("watch.tile.drive", now.Drive),
                Number(now.FreeGb, now.FreeGb < 100 ? "0.#" : "0") + " GB",
                Strings.Format("watch.tile.drive.detail", total),
                IsBad: now.FreeGb < WatchRules.DiskLowGb, IsWarning: now.FreeGb < WatchRules.DiskLowGb + 5));
        }

        return tiles;
    }

    /// <summary>
    /// The weekly figures. Crashes and blue screens come from Windows' own records, which reach
    /// back two weeks, so they always compare; the watcher's own figures compare only once it has
    /// a week behind it.
    /// </summary>
    public static IReadOnlyList<WeekTile> MakeWeek(WeeklySummary summary)
    {
        var (now, last) = (summary.ThisWeek, summary.LastWeek);
        var tiles = new List<WeekTile>
        {
            Count("watch.week.crashes", now.Crashes, last.Crashes, comparable: true),
        };

        if (now.BlueScreens > 0 || last.BlueScreens > 0)
            tiles.Add(Count("watch.week.bluescreens", now.BlueScreens, last.BlueScreens, comparable: true));

        tiles.Add(Count("watch.week.dropouts", now.Dropouts, last.Dropouts, summary.HasLastWeek));
        tiles.Add(new WeekTile(Strings.Get("watch.week.offline"), Span(now.Offline),
            Compared(summary.HasLastWeek, Span(last.Offline)),
            summary.HasLastWeek ? Trend(now.Offline.TotalMinutes, last.Offline.TotalMinutes, slack: 1) : ""));

        if (now.AveragePingMs is { } ping)
        {
            var before = last.AveragePingMs;
            tiles.Add(new WeekTile(Strings.Get("watch.week.ping"), Number(ping) + " ms",
                Compared(summary.HasLastWeek && before is not null, before is { } b ? Number(b) + " ms" : ""),
                summary.HasLastWeek && before is { } was ? Trend(ping, was, slack: Math.Max(2, was * 0.1)) : ""));
        }

        // More fixes is neither better nor worse: it only says how much the watcher did.
        tiles.Add(new WeekTile(Strings.Get("watch.week.fixed"), now.Fixed.ToString(CultureInfo.CurrentCulture),
            Compared(summary.HasLastWeek, last.Fixed.ToString(CultureInfo.CurrentCulture)), ""));

        return tiles;
    }

    private static WeekTile Count(string key, int now, int last, bool comparable)
        => new(Strings.Get(key), now.ToString(CultureInfo.CurrentCulture),
            Compared(comparable, last.ToString(CultureInfo.CurrentCulture)),
            comparable ? Trend(now, last, slack: 0) : "");

    private static string Compared(bool comparable, string last)
        => comparable ? Strings.Format("watch.week.last", last) : Strings.Get("watch.week.nolast");

    /// <summary>Lower is better for everything the summary compares. Within the slack it is the same.</summary>
    private static string Trend(double now, double last, double slack)
        => Math.Abs(now - last) <= slack ? "" : now < last ? "better" : "worse";

    private static string Span(TimeSpan span)
        => span <= TimeSpan.Zero ? "0 min" : ProblemChecks.Duration(span);

    /// <summary>
    /// The last hour of pings as bars, scaled to the slowest answer or to twice normal, whichever
    /// is more, so a calm hour stays low and a spike stands out.
    /// </summary>
    public static IReadOnlyList<PingBar> MakeBars(WatchNow now)
    {
        var answered = now.Pings.Where(p => p is not null).Select(p => p!.Value).ToList();
        var top = Math.Max(answered.Count > 0 ? answered.Max() : 0, Math.Max((now.NormalMs ?? 0) * 2, 20));

        return [.. now.Pings.Select(p => p is { } ms
            ? new PingBar(Math.Max(3, ms / top * BarMax), false, Number(ms) + " ms")
            : new PingBar(BarMax, true, Strings.Get("watch.bars.lost")))];
    }
}
