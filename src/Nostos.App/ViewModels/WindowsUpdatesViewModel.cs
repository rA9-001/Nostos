using System.Diagnostics;
using Nostos.App.Backends;
using Nostos.Core.Localization;
using Nostos.Ipc;
using Nostos.Win32.WindowsUpdate;

namespace Nostos.App.ViewModels;

/// <summary>Asks Windows Update what is available. An interface so the tab can be tested without contacting Microsoft.</summary>
public interface IWindowsUpdateSource
{
    Task<WindowsUpdateSearch> SearchAsync();
}

/// <summary>The real Windows Update.</summary>
public sealed class LiveWindowsUpdateSource : IWindowsUpdateSource
{
    public static LiveWindowsUpdateSource Instance { get; } = new();

    public Task<WindowsUpdateSearch> SearchAsync() => WindowsUpdateClient.SearchAsync();
}

/// <summary>A Windows Update with nothing to offer. What the window uses under test.</summary>
public sealed class NoWindowsUpdates : IWindowsUpdateSource
{
    public static NoWindowsUpdates Instance { get; } = new();

    public Task<WindowsUpdateSearch> SearchAsync() => Task.FromResult(new WindowsUpdateSearch([], false));
}

/// <summary>Where one update stands on this visit to the tab.</summary>
public enum WindowsUpdateRowState
{
    Waiting,
    Installing,
    Installed,
    InstalledNeedsRestart,
    Failed,
}

/// <summary>
/// The update list on the Windows Update tab: what Windows Update is offering this PC, and a way
/// to install it from here rather than from Settings.
///
/// Nothing is asked of Windows Update until somebody presses Check for updates. A search
/// contacts Microsoft and can take a minute, and opening a tab to look at it is not asking for
/// that.
///
/// The search runs in this process, because it needs no privilege. Installing goes through the
/// backend, which is the service when there is one -- it has the rights -- or this process when
/// it was started as administrator. Without either, the tab says so and offers Windows' own
/// Windows Update page, which can install without asking.
///
/// Drivers are listed apart and not ticked, the way Windows lists them under optional updates:
/// a driver Windows Update offers is not necessarily newer than the one the manufacturer's own
/// tool installed, and replacing a GPU driver behind somebody's back is the problem the
/// "stop driver updates" tweak on the same tab exists to solve.
/// </summary>
public sealed class WindowsUpdatesViewModel : ObservableObject
{
    private readonly Func<IOptimizerBackend?> _backend;
    private readonly IWindowsUpdateSource _source;
    private readonly Func<Task> _restart;
    private readonly Action _openSettings;

    public WindowsUpdatesViewModel(
        Func<IOptimizerBackend?> backend,
        IWindowsUpdateSource? source = null,
        Func<Task>? restart = null,
        Action? openSettings = null)
    {
        _backend = backend;
        _source = source ?? LiveWindowsUpdateSource.Instance;
        _restart = restart ?? RestartWindowsAsync;
        _openSettings = openSettings ?? OpenWindowsUpdateSettings;

        CheckCommand = new AsyncCommand(CheckAsync, () => !IsChecking && !IsInstalling);
        InstallCommand = new AsyncCommand(InstallAsync, () => CanInstall);
        OpenSettingsCommand = new AsyncCommand(() =>
        {
            _openSettings();
            return Task.CompletedTask;
        });
        ArmRestartCommand = new AsyncCommand(() =>
        {
            RestartArmed = true;
            return Task.CompletedTask;
        }, () => !IsInstalling);
        CancelRestartCommand = new AsyncCommand(() =>
        {
            RestartArmed = false;
            return Task.CompletedTask;
        });
        RestartCommand = new AsyncCommand(RestartAsync, () => RestartArmed && !IsInstalling);
        ShowUpdatesCommand = new AsyncCommand(() =>
        {
            ShowBehaviour = false;
            return Task.CompletedTask;
        });
        ShowBehaviourCommand = new AsyncCommand(() =>
        {
            ShowBehaviour = true;
            return Task.CompletedTask;
        });
    }

    public AsyncCommand CheckCommand { get; }
    public AsyncCommand InstallCommand { get; }
    public AsyncCommand OpenSettingsCommand { get; }
    public AsyncCommand ArmRestartCommand { get; }
    public AsyncCommand CancelRestartCommand { get; }
    public AsyncCommand RestartCommand { get; }
    public AsyncCommand ShowUpdatesCommand { get; }
    public AsyncCommand ShowBehaviourCommand { get; }

    /// <summary>The window's activity panel, where what this page is doing shows from anywhere.</summary>
    public ActivityTracker Activity { get; set; } = new();

    /// <summary>Raised after an install run, so the window can show it in History.</summary>
    public event Func<Task>? InstallsMade;

    // ------------------------------------------------------------------ state

    /// <summary>
    /// Which half of the tab is showing: the updates waiting (the default), or the settings for
    /// how Windows Update goes about things. Two questions, asked at different times; one page
    /// stacking both made the second one easy to miss and the first one a long scroll.
    /// </summary>
    public bool ShowBehaviour
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(ShowUpdates));
        }
    }

    public bool ShowUpdates => !ShowBehaviour;

    /// <summary>Before the first search: the page is the button that starts one.</summary>
    public bool IsFresh => !HasChecked && !IsChecking;

    /// <summary>After a search and not in the middle of another: the list.</summary>
    public bool ShowResults => HasChecked && !IsChecking;

    public bool IsChecking
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    public bool IsInstalling
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    public bool HasChecked
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    public DateTimeOffset? LastChecked
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(LastCheckedText));
        }
    }

    public string LastCheckedText => LastChecked is { } at
        ? Strings.Format("wu.checked", at.ToLocalTime().ToString("HH:mm", System.Globalization.CultureInfo.InvariantCulture))
        : Strings.Get("wu.checked.never");

    /// <summary>Updates Windows Update offers, drivers apart.</summary>
    public IReadOnlyList<WindowsUpdateRow> Updates
    {
        get;
        private set => SetField(ref field, value);
    } = [];

    /// <summary>Drivers Windows Update offers. Listed, not ticked.</summary>
    public IReadOnlyList<WindowsUpdateRow> Drivers
    {
        get;
        private set => SetField(ref field, value);
    } = [];

    public bool HasUpdates => Updates.Count > 0;

    public bool HasDrivers => Drivers.Count > 0;

    /// <summary>"3 updates available", "Up to date", or nothing before the first search.</summary>
    public string SummaryText
    {
        get
        {
            if (IsChecking)
                return Strings.Get("wu.checking");
            if (!HasChecked)
                return Strings.Get("wu.notchecked");
            var waiting = Updates.Count(r => r.State == WindowsUpdateRowState.Waiting);
            var drivers = Drivers.Count(r => r.State == WindowsUpdateRowState.Waiting);
            return waiting switch
            {
                0 when drivers == 0 => Strings.Get("wu.uptodate"),
                0 => Strings.Format("wu.onlydrivers", drivers),
                1 => Strings.Get("wu.available.one"),
                _ => Strings.Format("wu.available.many", waiting),
            };
        }
    }

    /// <summary>True when Windows is waiting for a restart to finish an install.</summary>
    public bool RebootPending
    {
        get;
        private set => SetField(ref field, value);
    }

    public bool RestartArmed
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RestartCommand.RaiseCanExecuteChanged();
        }
    }

    /// <summary>"Installing 2 of 3: …" while a run is going.</summary>
    public string? ProgressText
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasProgress));
        }
    }

    public bool HasProgress => ProgressText is not null;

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

    public string? Notice
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasNotice));
        }
    }

    public bool HasNotice => Notice is not null;

    /// <summary>
    /// Whether this copy can install at all. The service can; the app in direct mode can only
    /// when it was started as administrator.
    /// </summary>
    public bool CanInstallHere => _backend() is { CanApplyMachineScope: true };

    /// <summary>Why installing is not possible from here, and what to do instead. Null when it is.</summary>
    public string? InstallBlockedText => _backend() is null || CanInstallHere ? null : Strings.Get("wu.needsadmin");

    public bool IsInstallBlocked => InstallBlockedText is not null;

    public int SelectedCount => Updates.Concat(Drivers).Count(r => r.IsSelected && r.CanSelect);

    public bool CanInstall => !IsChecking && !IsInstalling && CanInstallHere && SelectedCount > 0;

    public string InstallText => Strings.Format("wu.install", SelectedCount);

    // ------------------------------------------------------------------ search

    private async Task CheckAsync()
    {
        Error = null;
        Notice = null;
        IsChecking = true;
        await using var activity = Activity.Begin(Strings.Get("wu.activity.checking"),
            page: MainWindowViewModel.UpdatesTab, holdsRefresh: false);
        try
        {
            var found = await _source.SearchAsync().ConfigureAwait(true);
            Updates = [.. found.Updates.Where(u => !u.IsDriver).Select(u => NewRow(u, selected: true))];
            Drivers = [.. found.Updates.Where(u => u.IsDriver).Select(u => NewRow(u, selected: false))];
            RebootPending = found.RebootPending;
            LastChecked = DateTimeOffset.Now;
            HasChecked = true;
        }
        catch (WindowsUpdateException e)
        {
            Error = Strings.Format("wu.checkfailed", e.Message);
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            Error = Strings.Format("wu.checkfailed", e.Message);
        }
        finally
        {
            IsChecking = false;
        }
    }

    private WindowsUpdateRow NewRow(WindowsUpdateInfo info, bool selected)
    {
        var row = new WindowsUpdateRow(info) { IsSelected = selected };
        row.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(WindowsUpdateRow.IsSelected))
                RaiseAll();
        };
        return row;
    }

    // ----------------------------------------------------------------- install

    private async Task InstallAsync()
    {
        if (_backend() is not { } backend)
            return;

        var queue = Updates.Concat(Drivers).Where(r => r.IsSelected && r.CanSelect).ToList();
        if (queue.Count == 0)
            return;

        Error = null;
        Notice = null;
        IsInstalling = true;
        var installed = 0;
        var restart = false;
        await using var activity = Activity.Begin(Strings.Format("wu.activity.installing", queue.Count),
            page: MainWindowViewModel.UpdatesTab, holdsRefresh: false);
        try
        {
            for (var i = 0; i < queue.Count; i++)
            {
                var row = queue[i];
                ProgressText = Strings.Format("wu.progress", i + 1, queue.Count, row.Title);
                activity.Report(i, queue.Count, ProgressText);
                row.State = WindowsUpdateRowState.Installing;

                WindowsUpdateInstallResult result;
                try
                {
                    result = await backend.InstallWindowsUpdateAsync(row.UpdateId).ConfigureAwait(true);
                }
                catch (Exception e) when (e is not OperationCanceledException)
                {
                    result = new WindowsUpdateInstallResult(row.UpdateId, false, false, e.Message);
                }

                if (result.Succeeded)
                {
                    installed++;
                    restart |= result.RebootRequired;
                    row.Complete(result.RebootRequired
                        ? WindowsUpdateRowState.InstalledNeedsRestart
                        : WindowsUpdateRowState.Installed, null);
                    continue;
                }

                row.Complete(WindowsUpdateRowState.Failed, result.Message);

                // Two failures that will fail every other update the same way. Stop, and say
                // what would make it work, rather than trying the rest one by one.
                if (result.ServiceTooOld)
                {
                    Error = Strings.Get("wu.servicetooold");
                    break;
                }

                if (result.NeedsAdministrator)
                {
                    Error = Strings.Get("wu.needsadmin");
                    break;
                }
            }
        }
        finally
        {
            ProgressText = null;
            IsInstalling = false;
        }

        if (restart)
            RebootPending = true;

        var failed = queue.Count(r => r.State == WindowsUpdateRowState.Failed);
        if (Error is null)
        {
            Notice = (installed, failed) switch
            {
                (_, 0) when restart => Strings.Format("wu.done.restart", installed),
                (_, 0) => Strings.Format("wu.done", installed),
                (0, _) => Strings.Format("wu.done.nonefailed", failed),
                _ => Strings.Format("wu.done.some", installed, failed),
            };
        }

        RaiseAll();
        if (InstallsMade is { } handler)
        {
            try
            {
                await handler().ConfigureAwait(true);
            }
            catch
            {
                // The window's History failing to refresh is not this tab's error to show.
            }
        }
    }

    // ----------------------------------------------------------------- restart

    private async Task RestartAsync()
    {
        RestartArmed = false;
        try
        {
            await _restart().ConfigureAwait(true);
        }
        catch (Exception e)
        {
            Error = Strings.Format("wu.restartfailed", e.Message);
        }
    }

    /// <summary>
    /// A restart with a short countdown and a message that says who asked for it. The signed-in
    /// user holds the right to shut down their own machine, so this needs no elevation.
    /// </summary>
    private static Task RestartWindowsAsync()
    {
        var start = new ProcessStartInfo("shutdown.exe") { UseShellExecute = false, CreateNoWindow = true };
        foreach (var argument in new[] { "/r", "/t", "10", "/c", "Nostos: restarting to finish installing Windows updates." })
            start.ArgumentList.Add(argument);
        Process.Start(start)?.Dispose();
        return Task.CompletedTask;
    }

    private static void OpenWindowsUpdateSettings()
    {
        try
        {
            Process.Start(new ProcessStartInfo("ms-settings:windowsupdate") { UseShellExecute = true })?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // No Settings app to hand the link to. Nothing else to do.
        }
    }

    public void RefreshText()
    {
        foreach (var row in Updates.Concat(Drivers))
            row.RefreshText();
        RaiseAll();
        Raise(nameof(LastCheckedText));
    }

    private void RaiseAll()
    {
        Raise(nameof(IsFresh));
        Raise(nameof(ShowResults));
        Raise(nameof(SummaryText));
        Raise(nameof(HasUpdates));
        Raise(nameof(HasDrivers));
        Raise(nameof(SelectedCount));
        Raise(nameof(CanInstall));
        Raise(nameof(InstallText));
        Raise(nameof(CanInstallHere));
        Raise(nameof(InstallBlockedText));
        Raise(nameof(IsInstallBlocked));
        CheckCommand.RaiseCanExecuteChanged();
        InstallCommand.RaiseCanExecuteChanged();
        ArmRestartCommand.RaiseCanExecuteChanged();
        RestartCommand.RaiseCanExecuteChanged();
    }
}

/// <summary>One update in the list.</summary>
public sealed class WindowsUpdateRow(WindowsUpdateInfo info) : ObservableObject
{
    public WindowsUpdateInfo Info { get; } = info;

    public string UpdateId => Info.UpdateId;

    public string Title => Info.Title;

    public string Description => Info.Description;

    /// <summary>"KB5048685 · Security Updates · Critical", leaving out what is not known.</summary>
    public string DetailText => string.Join(" · ", new[] { Info.KbArticle, Info.Classification, Info.Severity }
        .Where(s => !string.IsNullOrWhiteSpace(s)));

    public bool IsSelected
    {
        get;
        set => SetField(ref field, value);
    }

    /// <summary>An update that has been installed, or is being, is no longer something to tick.</summary>
    public bool CanSelect => State is WindowsUpdateRowState.Waiting or WindowsUpdateRowState.Failed;

    public WindowsUpdateRowState State
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            Raise(nameof(StateText));
            Raise(nameof(CanSelect));
            Raise(nameof(IsInstalled));
            Raise(nameof(IsFailed));
            Raise(nameof(IsInstalling));
            Raise(nameof(HasState));
        }
    }

    /// <summary>Why it failed, in Windows Update's words. Null otherwise.</summary>
    public string? FailureText
    {
        get;
        private set => SetField(ref field, value);
    }

    public bool HasState => State != WindowsUpdateRowState.Waiting;

    public bool IsInstalled => State is WindowsUpdateRowState.Installed or WindowsUpdateRowState.InstalledNeedsRestart;

    public bool IsFailed => State == WindowsUpdateRowState.Failed;

    public bool IsInstalling => State == WindowsUpdateRowState.Installing;

    public string StateText => Strings.Get(State switch
    {
        WindowsUpdateRowState.Installing => "wu.state.installing",
        WindowsUpdateRowState.Installed => "wu.state.installed",
        WindowsUpdateRowState.InstalledNeedsRestart => "wu.state.restart",
        WindowsUpdateRowState.Failed => "wu.state.failed",
        _ => "wu.state.waiting",
    });

    public void Complete(WindowsUpdateRowState state, string? failure)
    {
        FailureText = failure;
        State = state;
        if (state != WindowsUpdateRowState.Failed)
            IsSelected = false;
    }

    public void RefreshText() => Raise(nameof(StateText));
}
