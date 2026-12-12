using System.Collections.ObjectModel;
using System.Globalization;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Win32.SystemCheck;

namespace Nostos.App.ViewModels;

/// <summary>Where the System check page gets its facts. The live one reads this PC.</summary>
public interface ISystemFactsSource
{
    Task<SystemFacts> ReadAsync(CancellationToken cancel);
}

public sealed class LiveSystemFacts : ISystemFactsSource
{
    public static readonly LiveSystemFacts Instance = new();

    /// <summary>On the pool: the reads are quick, but they are Win32 calls and one walks display modes.</summary>
    public Task<SystemFacts> ReadAsync(CancellationToken cancel) => Task.Run(SystemProbe.Read, cancel);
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
    private readonly Func<DateTime> _now;
    private IReadOnlyList<CheckResult> _results = [];
    private DateTime? _checkedAt;
    private bool _checkedOnce;

    public SystemCheckViewModel(
        Action<string> showTweak,
        ISystemFactsSource? source = null,
        ICheckLauncher? launcher = null,
        Func<DateTime>? now = null)
    {
        _showTweak = showTweak;
        _source = source ?? LiveSystemFacts.Instance;
        _launcher = launcher ?? ShellCheckLauncher.Instance;
        _now = now ?? (() => DateTime.Now);

        CheckCommand = new AsyncCommand(CheckAsync, () => !IsChecking);
        RunActionCommand = new AsyncCommand(p =>
        {
            if (p is CheckRowViewModel row)
                RunAction(row);
            return Task.CompletedTask;
        });
        ToggleCommand = new AsyncCommand(p =>
        {
            if (p is CheckRowViewModel row)
                row.IsOpen = !row.IsOpen;
            return Task.CompletedTask;
        });
    }

    public ObservableCollection<CheckRowViewModel> Rows { get; } = [];

    public AsyncCommand CheckCommand { get; }
    public AsyncCommand RunActionCommand { get; }
    public AsyncCommand ToggleCommand { get; }

    /// <summary>The last read, for a test to wait on.</summary>
    public Task Checked { get; private set; } = Task.CompletedTask;

    /// <summary>Bound to the tab's IsSelected. The first visit reads the machine.</summary>
    public bool IsActive
    {
        get;
        set
        {
            if (SetField(ref field, value) && value && !_checkedOnce)
                Checked = CheckAsync();
        }
    }

    public bool IsChecking
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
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

        try
        {
            var facts = await _source.ReadAsync(CancellationToken.None).ConfigureAwait(true);
            var now = _now();
            _results = SystemChecks.Evaluate(facts, DateOnly.FromDateTime(now));
            _checkedAt = now;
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

    private void RunAction(CheckRowViewModel row)
    {
        if (row.Result.Action is not { } action)
            return;

        if (action.Kind == CheckActionKind.ShowTweak)
            _showTweak(action.Target);
        else
            _launcher.Open(action);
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
    }

    /// <summary>A language change: every sentence is re-read from the results already held.</summary>
    public void RefreshText()
    {
        foreach (var row in Rows)
            row.RefreshText();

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

    public string Finding => Strings.Format(Result.FindingKey, [.. Result.Args]);

    public string Why => Strings.Get(Result.WhyKey);

    /// <summary>What to do, for outcomes that have something to do. Empty otherwise.</summary>
    public string Fix => Strings.GetOr(Result.FixKey, "") is { Length: > 0 } fix
        ? Strings.Format(Result.FixKey, [.. Result.Args])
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
