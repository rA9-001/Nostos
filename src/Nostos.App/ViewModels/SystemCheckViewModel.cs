using System.Collections.ObjectModel;
using System.Globalization;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;
using Nostos.Win32.SystemCheck;

namespace Nostos.App.ViewModels;

/// <summary>Where the System check page gets its facts. The live one reads this PC.</summary>
public interface ISystemFactsSource
{
    Task<SystemFacts> ReadAsync(CancellationToken cancel);
}

/// <summary>
/// A source that can also take a measurement the page does not take on its own, because it costs
/// time or data. The result is part of every read after it.
/// </summary>
public interface ITestingFactsSource : ISystemFactsSource
{
    Task RunTestAsync(string test, IProgress<string> progress, CancellationToken cancel);
}

/// <summary>
/// The Network page's facts: measured afresh on every read, which takes about three seconds, and
/// the last speed test carried along, since that one runs only on request.
/// </summary>
public sealed class LiveNetworkFacts : ITestingFactsSource
{
    private Core.SystemCheck.SpeedTestResult? _speed;

    public Task<SystemFacts> ReadAsync(CancellationToken cancel)
        => Task.Run(() => new SystemFacts(Network: Win32.Network.NetworkProbe.Read(_speed)), cancel);

    public async Task RunTestAsync(string test, IProgress<string> progress, CancellationToken cancel)
    {
        var steps = new Progress<Win32.Network.SpeedTest.Step>(step =>
            progress.Report(Strings.Get($"network.test.{step.ToString().ToLowerInvariant()}")));
        _speed = await Win32.Network.SpeedTest.RunAsync(steps, cancel).ConfigureAwait(false);
    }
}

public sealed class LiveSystemFacts : ISystemFactsSource
{
    public static readonly LiveSystemFacts Instance = new();

    /// <summary>
    /// On the pool: the reads are quick, but they are Win32 calls and one walks display modes.
    /// Each read also adds today's drive and battery readings to the history the wear rows compare against.
    /// </summary>
    public Task<SystemFacts> ReadAsync(CancellationToken cancel) => Task.Run(() =>
    {
        var facts = SystemProbe.Read();
        var day = DateOnly.FromDateTime(DateTime.Now);
        var history = HealthHistory.Update(Core.AppPaths.HealthHistoryPath,
            h => h.WithDrives(day, facts.DriveHealth ?? []).WithBatteries(day, facts.Batteries ?? []));
        return facts with { History = history };
    }, cancel);
}

/// <summary>Opens what a check's button points at. Behind an interface so a test can see it without anything opening.</summary>
public interface ICheckLauncher
{
    void Open(CheckAction action);
}

public sealed class ShellCheckLauncher : ICheckLauncher
{
    public static readonly ShellCheckLauncher Instance = new();

    /// <summary>
    /// Settings pages by their fixed names, and web pages over https only. A target that is not
    /// one of those is ignored: a result is data, and data does not get to start programs.
    /// </summary>
    public void Open(CheckAction action)
    {
        var allowed = action.Kind switch
        {
            CheckActionKind.OpenSettings => SystemChecks.AllowedSettings.Contains(action.Target),
            CheckActionKind.OpenWeb => action.Target.StartsWith("https://", StringComparison.Ordinal),
            _ => false,
        };

        if (!allowed)
            return;

        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(action.Target) { UseShellExecute = true })?.Dispose();
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            // Nothing registered for the link. The row still says in words where to go.
        }
    }
}

/// <summary>
/// What one page of checks is about: its texts, by string-table prefix, and its rules. System
/// check and Security are the same page over different rules.
/// </summary>
public sealed record CheckPage(string Prefix, Func<SystemFacts, DateOnly, IReadOnlyList<CheckResult>> Evaluate)
{
    public static readonly CheckPage System = new("check", SystemChecks.Evaluate);
    public static readonly CheckPage Security = new("security", SecurityChecks.Evaluate);
    public static readonly CheckPage Privacy = new("privacy", PrivacyChecks.Evaluate);
    public static readonly CheckPage Network = new("network", NetworkChecks.Evaluate);
    public static readonly CheckPage Problems = new("problems", ProblemChecks.Evaluate);
}

/// <summary>
/// The System check tab: facts about this PC that cost more than any tweak, each with what it
/// means and what to do.
///
/// Read when the tab is first shown and again on the button. Unlike a Windows Update search,
/// this asks nothing of the network and takes a tenth of a second, so waiting for a click
/// would only be a click; the button is there for after something has been changed.
/// </summary>
public sealed class SystemCheckViewModel : ObservableObject
{
    private readonly ISystemFactsSource _source;
    private readonly ICheckLauncher _launcher;
    private readonly Action<string> _showTweak;
    private readonly Func<string, Task>? _applyTweak;
    private readonly Action<string>? _openPage;
    private readonly Func<DateTime> _now;
    private readonly CheckPage _page;
    private IReadOnlyList<CheckResult> _results = [];
    private DateTime? _checkedAt;
    private bool _checkedOnce;

    public SystemCheckViewModel(
        Action<string> showTweak,
        ISystemFactsSource? source = null,
        ICheckLauncher? launcher = null,
        Func<DateTime>? now = null,
        CheckPage? page = null,
        Func<string, Task>? applyTweak = null,
        Action<string>? openPage = null,
        Func<WatchNow?>? watchNow = null,
        IWatchSettingsStore? watchSettings = null)
    {
        _openPage = openPage;
        _applyTweak = applyTweak;
        _page = page ?? CheckPage.System;
        _showTweak = showTweak;
        _source = source ?? LiveSystemFacts.Instance;
        _launcher = launcher ?? ShellCheckLauncher.Instance;
        _now = now ?? (() => DateTime.Now);

        if (_page == CheckPage.Problems)
            Watch = new WatchPanelViewModel(RunTestAsync, watchNow, watchSettings);

        CheckCommand = new AsyncCommand(CheckAsync, () => !IsChecking);
        RunActionCommand = new AsyncCommand(p => p is CheckRowViewModel row ? RunActionAsync(row) : Task.CompletedTask);
        TurnAllOffCommand = new AsyncCommand(TurnAllOffAsync);
        ToggleCommand = new AsyncCommand(p =>
        {
            if (p is CheckRowViewModel row)
                row.IsOpen = !row.IsOpen;
            return Task.CompletedTask;
        });
    }

    public ObservableCollection<CheckRowViewModel> Rows { get; } = [];

    /// <summary>The Watcher tab's panel over the list: install, or the watcher's figures. Null on other pages.</summary>
    public WatchPanelViewModel? Watch { get; }

    public bool HasWatch => Watch is not null;

    public string Heading => Strings.Get($"{_page.Prefix}.heading");

    public string Blurb => Strings.Get($"{_page.Prefix}.blurb");

    public AsyncCommand CheckCommand { get; }
    public AsyncCommand RunActionCommand { get; }

    /// <summary>The window's activity panel, where what this page is doing shows from anywhere.</summary>
    public ActivityTracker Activity { get; set; } = new();

    /// <summary>The page this is, which the activity panel offers to go back to.</summary>
    public int Page { get; set; } = MainWindowViewModel.SystemCheckTab;

    public AsyncCommand ToggleCommand { get; }

    /// <summary>The last read, for a test to wait on.</summary>
    public Task Checked { get; private set; } = Task.CompletedTask;

    /// <summary>Bound to the tab's IsSelected. The first visit reads the machine.</summary>
    public bool IsActive
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            Watch?.SetActive(value);
            if (value)
                _ = EnsureCheckedAsync();
        }
    }

    /// <summary>Reads the machine unless that has been done: for the welcome page, which shows the outcome.</summary>
    public Task EnsureCheckedAsync()
    {
        if (!_checkedOnce)
            Checked = CheckAsync();

        return Checked;
    }

    /// <summary>The drive Windows is on, from the last read.</summary>
    public DriveFacts? SystemDrive { get; private set; }

    /// <summary>What the page is doing while it works: its own sentence, or a test's step.</summary>
    public string CheckingText => _testStep ?? Strings.GetOr($"{_page.Prefix}.checking", Strings.Get("check.checking"));

    private string? _testStep;

    public bool IsChecking
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(CheckingText));
                Raise(nameof(HasTurnOff));
                Raise(nameof(ShowResults));
                Raise(nameof(CheckLabel));
                CheckCommand.RaiseCanExecuteChanged();
            }
        }
    }

    public bool HasChecked => _checkedAt is not null;

    public bool ShowResults => HasChecked && !IsChecking;

    public string? Error
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasError));
        }
    }

    public bool HasError => Error is not null;

    public int ProblemCount => _results.Count(r => r.Status == CheckStatus.Problem);
    public int ConsiderCount => _results.Count(r => r.Status == CheckStatus.Consider);
    public int GoodCount => _results.Count(r => r.Status == CheckStatus.Good);

    public string CheckLabel => Strings.Get(HasChecked ? "check.again" : "check.run");

    public string SummaryText => !HasChecked
        ? ""
        : ProblemCount == 0 && ConsiderCount == 0
            ? Strings.Format("check.allgood", _results.Count)
            : Strings.Format("check.summary", ProblemCount, ConsiderCount, GoodCount);

    public string LastCheckedText => _checkedAt is { } at
        ? Strings.Format("check.lastchecked", at.ToString("t", CultureInfo.CurrentCulture))
        : "";

    private async Task CheckAsync()
    {
        _checkedOnce = true;
        IsChecking = true;
        Error = null;
        await using var activity = Activity.Begin(Strings.Format("check.activity", Heading), page: Page, holdsRefresh: false);

        try
        {
            var facts = await _source.ReadAsync(CancellationToken.None).ConfigureAwait(true);
            var now = _now();
            _results = _page.Evaluate(facts, DateOnly.FromDateTime(now));
            _checkedAt = now;
            SystemDrive = facts.Drives?.FirstOrDefault(d => d.IsSystem);
            Watch?.Update(facts.Problems);
            Rebuild();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = Strings.Format("check.failed", e.Message);
        }
        finally
        {
            IsChecking = false;
            RaiseAll();
        }
    }

    /// <summary>
    /// Rows are rebuilt, but a row that was open stays open: re-checking after changing
    /// something is exactly when somebody is reading the explanation of that thing.
    /// </summary>
    private void Rebuild()
    {
        var open = Rows.Where(r => r.IsOpen).Select(r => r.Key).ToHashSet(StringComparer.Ordinal);
        Rows.Clear();

        foreach (var result in _results)
        {
            var row = new CheckRowViewModel(result);
            row.IsOpen = open.Contains(row.Key) || result.Status == CheckStatus.Problem;
            Rows.Add(row);
        }
    }

    private async Task RunActionAsync(CheckRowViewModel row)
    {
        if (row.Result.Action is not { } action)
            return;

        if (IsTurnOff(action) && _applyTweak is not null)
        {
            // Applied as the tweak it is, so it is journalled and History can undo it; then the
            // page is read again, so the row says what the machine says now.
            await _applyTweak(action.Target).ConfigureAwait(true);
            await CheckAsync().ConfigureAwait(true);
        }
        else if (action.Kind == CheckActionKind.OpenPage)
        {
            _openPage?.Invoke(action.Target);
        }
        else if (action.Kind == CheckActionKind.RunTest)
        {
            await RunTestAsync(action.Target).ConfigureAwait(true);
        }
        else if (action.Kind == CheckActionKind.ShowTweak)
        {
            _showTweak(action.Target);
        }
        else
        {
            _launcher.Open(action);
        }
    }

    /// <summary>
    /// A measurement that costs time or data, run on request: the Network page's speed test. Then
    /// the page is read again with its result.
    /// </summary>
    private async Task RunTestAsync(string test)
    {
        if (_source is not ITestingFactsSource source || IsChecking)
            return;

        IsChecking = true;
        Error = null;
        var testing = true;

        // Progress posts to the window's thread, so a step can arrive after the test is over;
        // one that does is dropped, or it would stay on the page as if the test were running.
        var progress = new Progress<string>(step =>
        {
            if (!testing)
                return;
            _testStep = step;
            Raise(nameof(CheckingText));
        });

        try
        {
            await using (Activity.Begin(Strings.Get($"{_page.Prefix}.test.activity"), page: Page, holdsRefresh: false))
                await source.RunTestAsync(test, progress, CancellationToken.None).ConfigureAwait(true);
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = Strings.Format($"{_page.Prefix}.test.failed", e.Message);
        }
        finally
        {
            testing = false;
            _testStep = null;
            IsChecking = false;
        }

        if (Error is null)
            await CheckAsync().ConfigureAwait(true);
        else
            RaiseAll();
    }

    /// <summary>A button that applies the tweak it names: "Turn off" on Privacy, "Fix" on Network.</summary>
    private static bool IsTurnOff(CheckAction action)
        => action is { Kind: CheckActionKind.ShowTweak, LabelKey: "check.action.turnoff" or "check.action.fix" };

    // ------------------------------------------------------------------ turn everything off

    public AsyncCommand TurnAllOffCommand { get; }

    private IEnumerable<string> TurnOffTweaks => _applyTweak is null
        ? []
        : _results.Where(r => r.Action is { } a && IsTurnOff(a)).Select(r => r.Action!.Target).Distinct();

    public int TurnOffCount => TurnOffTweaks.Count();

    public bool HasTurnOff => ShowResults && TurnOffCount > 0;

    public string TurnOffAllText => Strings.Format(
        Strings.GetOr($"{_page.Prefix}.fixall", "").Length > 0 ? $"{_page.Prefix}.fixall" : "check.turnoffall",
        TurnOffCount);

    /// <summary>Every setting on the page that shares something, off in one go: one tweak at a time, each journalled.</summary>
    private async Task TurnAllOffAsync()
    {
        if (_applyTweak is null)
            return;

        foreach (var tweak in TurnOffTweaks.ToList())
            await _applyTweak(tweak).ConfigureAwait(true);

        await CheckAsync().ConfigureAwait(true);
    }

    private void RaiseAll()
    {
        Raise(nameof(HasChecked));
        Raise(nameof(ShowResults));
        Raise(nameof(CheckLabel));
        Raise(nameof(SummaryText));
        Raise(nameof(LastCheckedText));
        Raise(nameof(ProblemCount));
        Raise(nameof(ConsiderCount));
        Raise(nameof(GoodCount));
        Raise(nameof(TurnOffCount));
        Raise(nameof(HasTurnOff));
        Raise(nameof(TurnOffAllText));
        Raise(nameof(CheckingText));
    }

    /// <summary>A language change: every sentence is re-read from the results already held.</summary>
    public void RefreshText()
    {
        foreach (var row in Rows)
            row.RefreshText();

        Watch?.RefreshText();
        Raise(nameof(Heading));
        Raise(nameof(Blurb));
        RaiseAll();
    }
}

/// <summary>One check on the page.</summary>
public sealed class CheckRowViewModel(CheckResult result) : ObservableObject
{
    public CheckResult Result { get; } = result;

    /// <summary>Stable across a re-check, so an open row stays open. A display's row carries its number.</summary>
    public string Key => $"{Result.Id}:{(Result.Args.Count > 3 ? Result.Args[3] : "")}:{(Result.Args.Count > 0 ? Result.Args[0] : "")}";

    public CheckStatus Status => Result.Status;

    public bool IsProblem => Status == CheckStatus.Problem;
    public bool IsConsider => Status == CheckStatus.Consider;
    public bool IsGood => Status == CheckStatus.Good;
    public bool IsUnknown => Status == CheckStatus.Unknown;

    public string StatusText => Strings.Get($"check.status.{Status.ToString().ToLowerInvariant()}");

    public string Title => Strings.Get(Result.TitleKey);

    public string Finding => Strings.Format(Result.FindingKey, Args);

    /// <summary>The arguments, with any "@key" turned into its words in the current language.</summary>
    private object[] Args => [.. Result.Args.Select(a => a switch
    {
        string { Length: > 1 } s when s[0] == '@' => Translate(s),
        DateTime time => new RegionalTime(time),
        _ => a,
    })];

    /// <summary>
    /// A time written the way this PC's region writes it. The sentences are formatted with the
    /// invariant culture, which suits counts and versions, but "12/16/2026" is the wrong date for
    /// most of the world.
    /// </summary>
    private sealed class RegionalTime(DateTime time) : IFormattable
    {
        public string ToString(string? format, IFormatProvider? provider) => time.ToString(format, CultureInfo.CurrentCulture);

        public override string ToString() => time.ToString(CultureInfo.CurrentCulture);
    }

    /// <summary>"@key", or several joined by arrows: "@a → @b", each read in the current language.</summary>
    private static string Translate(string text)
        => string.Join(" → ", text.Split(" → ").Select(part => part.StartsWith('@') ? Strings.Get(part[1..]) : part));

    public string Why => Strings.Get(Result.WhyKey);

    /// <summary>What to do, for outcomes that have something to do. Empty otherwise.</summary>
    public string Fix => Strings.GetOr(Result.FixKey, "") is { Length: > 0 } fix
        ? Strings.Format(Result.FixKey, Args)
        : "";

    public bool HasFix => Fix.Length > 0;

    public bool HasAction => Result.Action is not null;

    public string ActionLabel => Result.Action is { } action ? Strings.Get(action.LabelKey) : "";

    public bool IsOpen
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(ToggleLabel));
        }
    }

    public string ToggleLabel => Strings.Get(IsOpen ? "check.less" : "check.more");

    public void RefreshText() => Raise(null);
}
