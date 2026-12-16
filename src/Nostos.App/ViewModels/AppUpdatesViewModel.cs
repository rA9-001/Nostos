using Avalonia.Media.Imaging;
using Nostos.Core.Localization;
using Nostos.Win32.Apps;
using Nostos.Win32.Services;

namespace Nostos.App.ViewModels;

/// <summary>
/// Updates winget lists and cannot install on this PC, remembered so they are not offered again.
/// A key is a package id and the version it was refused at: a newer version is tried afresh.
/// </summary>
public interface IAppUpdateMemory
{
    IReadOnlySet<string> Load();

    void Save(IReadOnlySet<string> keys);
}

/// <summary>A line per refused update, in the data folder.</summary>
public sealed class FileAppUpdateMemory(string path) : IAppUpdateMemory
{
    public IReadOnlySet<string> Load()
    {
        try
        {
            return File.Exists(path)
                ? File.ReadAllLines(path).Where(l => l.Length > 0).ToHashSet(StringComparer.OrdinalIgnoreCase)
                : new HashSet<string>();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return new HashSet<string>();
        }
    }

    public void Save(IReadOnlySet<string> keys)
    {
        try
        {
            File.WriteAllLines(path, keys.Order(StringComparer.OrdinalIgnoreCase));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // Forgetting means the row is offered once more and refused once more. Nothing worse.
        }
    }
}

/// <summary>Remembers for as long as the window is open. What tests and a copy with nowhere to write use.</summary>
public sealed class MemoryAppUpdateMemory : IAppUpdateMemory
{
    private HashSet<string> _keys = new(StringComparer.OrdinalIgnoreCase);

    public IReadOnlySet<string> Load() => _keys;

    public void Save(IReadOnlySet<string> keys) => _keys = new HashSet<string>(keys, StringComparer.OrdinalIgnoreCase);
}

/// <summary>
/// Keeps a program's data through a reinstall: see <see cref="ReinstallGuard"/>. An interface so
/// the page can be tested without moving anybody's folders.
/// </summary>
public interface IReinstallGuard
{
    /// <summary>The data folders of the installed program with this name. Empty when it is not found.</summary>
    IReadOnlyList<string> DataFolders(string name);

    Task<IReadOnlyList<string>> CloseAsync(string name);

    IReadOnlyList<SetAside> SetAsideAll(IReadOnlyList<string> folders);

    IReadOnlyList<SetAside> PutBackAll(IReadOnlyList<SetAside> moved);

    IReadOnlyList<string> Recover();
}

/// <summary>The real thing, over the programs the Apps page lists.</summary>
public sealed class LiveReinstallGuard(Func<string, InstalledApp?> find) : IReinstallGuard
{
    public IReadOnlyList<string> DataFolders(string name) => find(name) is { } app ? ReinstallGuard.DataFolders(app) : [];

    public Task<IReadOnlyList<string>> CloseAsync(string name)
        => find(name) is { } app ? Task.Run(() => ReinstallGuard.CloseAsync(app)) : Task.FromResult<IReadOnlyList<string>>([]);

    public IReadOnlyList<SetAside> SetAsideAll(IReadOnlyList<string> folders) => ReinstallGuard.SetAsideAll(folders);

    public IReadOnlyList<SetAside> PutBackAll(IReadOnlyList<SetAside> moved) => ReinstallGuard.PutBackAll(moved);

    public IReadOnlyList<string> Recover() => ReinstallGuard.Recover();
}

/// <summary>Finds nothing and moves nothing: what a page without the real one uses.</summary>
public sealed class NoReinstallGuard : IReinstallGuard
{
    public IReadOnlyList<string> DataFolders(string name) => [];
    public Task<IReadOnlyList<string>> CloseAsync(string name) => Task.FromResult<IReadOnlyList<string>>([]);
    public IReadOnlyList<SetAside> SetAsideAll(IReadOnlyList<string> folders) => [];
    public IReadOnlyList<SetAside> PutBackAll(IReadOnlyList<SetAside> moved) => [];
    public IReadOnlyList<string> Recover() => [];
}

/// <summary>Where updates come from. An interface so the page can be tested without running winget.</summary>
public interface IAppUpdateSource
{
    bool IsAvailable { get; }

    /// <summary>True when updating cannot raise a permission prompt, because this copy already has the rights.</summary>
    bool IsElevated { get; }

    Task<IReadOnlyList<AppUpdate>> ListAsync(CancellationToken ct);

    Task<AppUpdateResult> UpdateAsync(string id, CancellationToken ct);

    /// <summary>
    /// Updates several programs with the other kind of rights from this copy's: with administrator
    /// rights, for one prompt in all, or from a copy running as administrator, with the desktop's
    /// ordinary rights and no prompt. False when that could not be done.
    /// </summary>
    Task<bool> UpdateTogetherAsync(
        IReadOnlyList<string> ids, Action<string> started, Action<AppUpdateResult> finished, Func<bool> stop);
}

public sealed class WingetSource : IAppUpdateSource
{
    public static readonly WingetSource Instance = new();

    public bool IsAvailable => Winget.IsAvailable;

    public bool IsElevated => WindowsPrivilegeCheck.Instance.IsElevated;

    public Task<IReadOnlyList<AppUpdate>> ListAsync(CancellationToken ct) => Task.Run(() => Winget.ListAsync(ct), ct);

    public Task<AppUpdateResult> UpdateAsync(string id, CancellationToken ct) => Task.Run(() => Winget.UpdateAsync(id, ct), ct);

    public Task<bool> UpdateTogetherAsync(
        IReadOnlyList<string> ids, Action<string> started, Action<AppUpdateResult> finished, Func<bool> stop)
        => WingetBatch.RunApartAsync(ids, started, finished, stop);
}

public enum AppUpdateState
{
    Waiting,
    Updating,
    Updated,
    UpdatedNeedsRestart,
    Failed,
}

/// <summary>One program with a newer version.</summary>
public sealed class AppUpdateRow(AppUpdate update, Bitmap? icon) : ObservableObject
{
    public AppUpdate Update { get; } = update;

    public string Name => Update.Name;

    public string Id => Update.Id;

    public Bitmap? Icon { get; } = icon;

    public bool HasIcon => Icon is not null;

    public string Monogram => Name.Length > 0 ? char.ToUpperInvariant(Name[0]).ToString() : "?";

    public string FromVersion => Winget.Version(Update.Version);

    public string ToVersion => Update.Available;


    public bool IsSelected
    {
        get;
        set => SetField(ref field, value);
    }

    /// <summary>
    /// winget refused this version for this copy before, so it is shown with the reason and not
    /// offered: pressing Update again would only be refused again.
    /// </summary>
    public bool CannotUpdate
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            Raise(nameof(CanSelect));
            Raise(nameof(CanRetryWithWindow));
            Raise(nameof(HasProblem));
            Raise(nameof(ProblemBrushKey));
            Raise(nameof(ReplaceLabel));
            Raise(nameof(ReplaceNowLabel));
            Raise(nameof(ReplaceWarning));
            if (value)
                IsSelected = false;
        }
    }

    public string MemoryKey => $"{Id}@{Update.Available}";

    /// <summary>Another try with the installer showing, where that could help.</summary>
    public bool CanRetryWithWindow => !CanReplace && !CannotUpdate;

    /// <summary>Something to say under the name: it failed, or winget cannot update this copy.</summary>
    public bool HasProblem => IsFailed || CannotUpdate;

    public string ProblemBrushKey => IsFailed ? "DangerText" : "Muted";

    /// <summary>The first click on Replace or Reinstall, which shows what it costs before the second does it.</summary>
    public bool ConfirmingReplace
    {
        get;
        set => SetField(ref field, value);
    }

    public string ReplaceLabel => Strings.Get(CannotUpdate ? "appupdates.reinstall" : "appupdates.replace");

    public string ReplaceNowLabel => Strings.Get(CannotUpdate ? "appupdates.reinstall.now" : "appupdates.replace.now");

    /// <summary>The data folders that will be kept through a reinstall, read when it is first asked for.</summary>
    public IReadOnlyList<string> KeptFolders
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(ReplaceWarning));
        }
    } = [];

    public string ReplaceWarning => KeptFolders.Count > 0
        ? Strings.Format(CannotUpdate ? "appupdates.reinstall.keeps" : "appupdates.replace.keeps",
            Name, ToVersion, string.Join(", ", KeptFolders))
        : Strings.Format(CannotUpdate ? "appupdates.reinstall.nodata" : "appupdates.replace.nodata", Name, ToVersion);

    public bool CanSelect => !CannotUpdate && State is AppUpdateState.Waiting or AppUpdateState.Failed;

    /// <summary>True when the installed edition differs from the new one, which only replacing fixes.</summary>
    public bool CanReplace
    {
        get;
        set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(CanRetryWithWindow));
                Raise(nameof(ReplaceLabel));
            }
        }
    }

    /// <summary>Something worth knowing about a program that did update, said under its name.</summary>
    public string? Note
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasNote));
        }
    }

    public bool HasNote => Note is not null;

    /// <summary>The installer's own log, for a failure winget could not explain.</summary>
    public string? LogPath
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasLog));
        }
    }

    public bool HasLog => LogPath is { Length: > 0 } && File.Exists(LogPath);

    public AppUpdateState State
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            Raise(nameof(CanSelect));
            Raise(nameof(StateText));
            Raise(nameof(HasState));
            Raise(nameof(IsUpdating));
            Raise(nameof(IsFailed));
            Raise(nameof(StateBrushKey));
            Raise(nameof(HasProblem));
            Raise(nameof(ProblemBrushKey));
        }
    }

    public string? FailureText
    {
        get;
        set => SetField(ref field, value);
    }

    public bool HasState => State != AppUpdateState.Waiting;

    public bool IsUpdating => State == AppUpdateState.Updating;

    public bool IsFailed => State == AppUpdateState.Failed;

    public string StateText => Strings.Get(State switch
    {
        AppUpdateState.Updating => "appupdates.state.updating",
        AppUpdateState.Updated => "appupdates.state.updated",
        AppUpdateState.UpdatedNeedsRestart => "appupdates.state.restart",
        AppUpdateState.Failed => "appupdates.state.failed",
        _ => "appupdates.state.waiting",
    });

    public string StateBrushKey => State switch
    {
        AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart => "RiskSafe",
        AppUpdateState.Failed => "DangerText",
        _ => "Muted",
    };

    public void RefreshText()
    {
        Raise(nameof(StateText));
        Raise(nameof(FailureText));
    }
}

/// <summary>
/// The Updates view of the Apps page: which programs have a newer version, and updating them.
///
/// Nothing is asked until the button is pressed: a check contacts the internet. Updates run one at
/// a time, because two installers at once is what makes Windows Installer refuse the second.
/// Each is silent, which only one thing can still interrupt: a program installed for every user
/// needs administrator rights to update, and a copy without them makes Windows ask, once per
/// program. The page says so before anything starts.
/// </summary>
public sealed class AppUpdatesViewModel : ObservableObject
{
    private readonly IAppUpdateSource _source;
    private readonly Func<string, Bitmap?> _iconFor;
    private readonly Func<AppUpdateRow, AppUpdateResult, Task> _record;
    private readonly IAppUpdateMemory _memory;
    private readonly IReinstallGuard _guard;
    private readonly Func<string, string, string?> _filesAt;

    /// <summary>Marks a program whose files are current while its record is not: see <see cref="InstalledVersion"/>.</summary>
    private const string CurrentMark = "current:";
    private CancellationTokenSource? _stop;

    public AppUpdatesViewModel(
        IAppUpdateSource? source = null,
        Func<string, Bitmap?>? iconFor = null,
        Func<AppUpdateRow, AppUpdateResult, Task>? record = null,
        IAppUpdateMemory? memory = null,
        IReinstallGuard? guard = null,
        Func<string, string, string?>? filesAt = null)
    {
        _memory = memory ?? new MemoryAppUpdateMemory();
        _guard = guard ?? new NoReinstallGuard();
        _filesAt = filesAt ?? ((_, _) => null);
        _source = source ?? WingetSource.Instance;
        _iconFor = iconFor ?? (_ => null);
        _record = record ?? ((_, _) => Task.CompletedTask);

        CheckCommand = new AsyncCommand(CheckAsync, () => !IsChecking && !IsUpdating);
        UpdateSelectedCommand = new AsyncCommand(() => RunAsync(Rows.Where(r => r.IsSelected && r.CanSelect).ToList()),
            () => CanUpdate && SelectedCount > 0);
        UpdateAllCommand = new AsyncCommand(() => RunAsync(Rows.Where(r => r.CanSelect).ToList()),
            () => CanUpdate && Rows.Any(r => r.CanSelect));
        StopCommand = new AsyncCommand(() =>
        {
            _stop?.Cancel();
            Stopping = true;
            return Task.CompletedTask;
        }, () => IsUpdating && !Stopping);
        RetryWithWindowCommand = new AsyncCommand(p => p is AppUpdateRow row ? RunAsync([row], Winget.WindowPrefix) : Task.CompletedTask,
            _ => !IsUpdating);
        ReplaceCommand = new AsyncCommand(p =>
        {
            if (p is not AppUpdateRow { CanReplace: true } row)
                return Task.CompletedTask;

            // The first click says what it will do, with the folders it keeps; only the second does it.
            if (!row.ConfirmingReplace)
            {
                row.KeptFolders = _guard.DataFolders(row.Name);
                row.ConfirmingReplace = true;
                return Task.CompletedTask;
            }

            row.ConfirmingReplace = false;
            return ReinstallAsync(row);
        }, _ => !IsUpdating);
        CancelReplaceCommand = new AsyncCommand(p =>
        {
            if (p is AppUpdateRow row)
                row.ConfirmingReplace = false;
            return Task.CompletedTask;
        });
        OpenLogCommand = new AsyncCommand(p =>
        {
            if (p is AppUpdateRow { HasLog: true, LogPath: { } log } && log.EndsWith(".log", StringComparison.OrdinalIgnoreCase))
            {
                try
                {
                    System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(log) { UseShellExecute = true })?.Dispose();
                }
                catch (System.ComponentModel.Win32Exception)
                {
                    // Nothing registered to open a .log file.
                }
            }

            return Task.CompletedTask;
        });
        SelectAllCommand = new AsyncCommand(() => Select(true));
        SelectNoneCommand = new AsyncCommand(() => Select(false));
    }

    public AsyncCommand CheckCommand { get; }
    public AsyncCommand UpdateSelectedCommand { get; }
    public AsyncCommand UpdateAllCommand { get; }
    public AsyncCommand StopCommand { get; }
    public AsyncCommand SelectAllCommand { get; }

    public AsyncCommand OpenLogCommand { get; }

    /// <summary>The window's activity panel, where what this page is doing shows from anywhere.</summary>
    public ActivityTracker Activity { get; set; } = new();


    /// <summary>A failed update again, with the program's installer showing its own window, to answer whatever it wants.</summary>
    public AsyncCommand RetryWithWindowCommand { get; }

    public AsyncCommand ReplaceCommand { get; }

    public AsyncCommand CancelReplaceCommand { get; }
    public AsyncCommand SelectNoneCommand { get; }

    /// <summary>Raised after a run, so History can show what was updated.</summary>
    public event Func<Task>? UpdatesMade;

    public IReadOnlyList<AppUpdateRow> Rows
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    } = [];

    public bool IsWingetMissing => !_source.IsAvailable;

    /// <summary>Before the first check: the page is the button.</summary>
    public bool IsFresh => !HasChecked && !IsChecking && !IsWingetMissing;

    public bool ShowResults => HasChecked && !IsChecking;

    public bool HasChecked
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    public bool IsChecking
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    public bool IsUpdating
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    public bool Stopping
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseAll();
        }
    }

    private bool CanUpdate => HasChecked && !IsChecking && !IsUpdating;

    public int SelectedCount => Rows.Count(r => r.IsSelected && r.CanSelect);

    /// <summary>What can still be updated: the count in the chip leaves out what winget cannot do.</summary>
    private int Updatable => Rows.Count(r => r.CanSelect);

    public bool HasRows => Rows.Count > 0;

    public bool IsUpToDate => HasChecked && Rows.Count == 0;

    public string UpdateSelectedText => Strings.Format("appupdates.update.selected", SelectedCount);

    public string SummaryText => !HasChecked
        ? ""
        : Updatable is var left and > 0
            ? Strings.Format(left == 1 ? "appupdates.available.one" : "appupdates.available.many", left)
            : Strings.Get("appupdates.uptodate");

    /// <summary>Said before anything starts, and only when one prompt is coming.</summary>
    public bool MayAsk => !_source.IsElevated && Rows.Any(r => r.Update.ForEveryone && r.CanSelect);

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

    private async Task CheckAsync()
    {
        Error = null;
        Notice = null;
        IsChecking = true;

        // Data set aside by a reinstall that was cut short goes back first.
        if (await Task.Run(_guard.Recover).ConfigureAwait(true) is { Count: > 0 } recovered)
            Notice = Strings.Format("appupdates.recovered", string.Join(", ", recovered));

        await using var activity = Activity.Begin(Strings.Get("appupdates.activity.checking"),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);
        try
        {
            var found = await _source.ListAsync(CancellationToken.None).ConfigureAwait(true);
            var refused = _memory.Load();
            Rows =
            [
                .. found
                    // Not the programs winget lists apart as needing to be named: they update
                    // themselves when they start, so a row for one is noise, and winget's update
                    // can clash with their own.
                    .Where(u => !u.ExplicitOnly)
                    // Not those already found up to date by their own files, whose record is
                    // only out of date: winget lists them for ever.
                    .Where(u => !refused.Contains(CurrentMark + u.Id + "@" + u.Available))
                    .OrderBy(u => u.Name, StringComparer.CurrentCultureIgnoreCase)
                    .Select(u =>
                    {
                        // Ticked unless the program keeps itself up to date: then it is the
                        // program's own updater's job, and winget's can trip over it.
                        var row = new AppUpdateRow(u, _iconFor(u.Name));
                        if (refused.Contains(row.MemoryKey))
                        {
                            row.CannotUpdate = true;
                            row.CanReplace = true;
                            row.FailureText = Strings.Get("appupdates.reason.notapplicable");
                        }

                        row.IsSelected = row.CanSelect;
                        row.PropertyChanged += (_, e) =>
                        {
                            if (e.PropertyName is nameof(AppUpdateRow.IsSelected) or nameof(AppUpdateRow.State))
                                RaiseAll();
                        };
                        return row;
                    }),
            ];
            HasChecked = true;
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = Strings.Format("appupdates.checkfailed", e.Message);
        }
        finally
        {
            IsChecking = false;
        }
    }

    private Task Select(bool selected)
    {
        foreach (var row in Rows.Where(r => r.CanSelect))
            row.IsSelected = selected;
        return Task.CompletedTask;
    }

    /// <param name="how">Nothing for a silent update, or one of Winget's prefixes.</param>
    private async Task RunAsync(IReadOnlyList<AppUpdateRow> queue, string how = "")
    {
        if (queue.Count == 0)
            return;

        Error = null;
        Notice = null;
        Stopping = false;
        _stop = new CancellationTokenSource();
        IsUpdating = true;
        var restart = false;
        await using var activity = Activity.Begin(Strings.Format(queue.Count == 1 ? "appupdates.activity.one" : "appupdates.activity.many", queue.Count),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);
        activity.Report(0, queue.Count, null);

        // Each program updated with the rights it was installed with. Those this copy does not
        // have go together to a copy that does, first, so that a prompt for them comes while
        // somebody is still looking at the window: administrator rights for programs installed
        // for every user, or, from a copy running as administrator, ordinary ones for programs
        // installed for one account, which winget will not update otherwise.
        var together = queue.Where(r => r.Update.ForEveryone != _source.IsElevated).ToList();
        var alone = queue.Except(together).ToList();
        var position = 0;

        try
        {
            if (together.Count > 0)
            {
                ProgressText = _source.IsElevated
                    ? Strings.Format("appupdates.progress", 1, queue.Count, together[0].Name)
                    : Strings.Format("appupdates.progress.together", together.Count);
                activity.Report(0, queue.Count, ProgressText);
                var given = await _source.UpdateTogetherAsync(
                    [.. together.Select(r => how + r.Id)],
                    id =>
                    {
                        if (together.FirstOrDefault(r => r.Id == id) is { } row)
                        {
                            row.FailureText = null;
                            row.State = AppUpdateState.Updating;
                            ProgressText = Strings.Format("appupdates.progress", ++position, queue.Count, row.Name);
                            activity.Report(position - 1, queue.Count, ProgressText);
                        }
                    },
                    result =>
                    {
                        if (together.FirstOrDefault(r => r.Id == result.Id) is { } row)
                            restart |= Finish(row, result);
                        activity.Report(position, queue.Count, ProgressText);
                    },
                    () => _stop.IsCancellationRequested).ConfigureAwait(true);

                foreach (var row in together.Where(r => r.State is AppUpdateState.Waiting or AppUpdateState.Updating))
                {
                    if (!given)
                    {
                        row.State = AppUpdateState.Failed;
                        row.FailureText = Strings.Get("appupdates.reason.declined");
                    }
                    else if (row.State == AppUpdateState.Updating)
                    {
                        row.State = AppUpdateState.Failed;
                        row.FailureText = Strings.Get("appupdates.reason.unfinished");
                    }
                }
            }

            foreach (var row in alone)
            {
                if (_stop.IsCancellationRequested)
                    break;

                ProgressText = Strings.Format("appupdates.progress", ++position, queue.Count, row.Name);
                activity.Report(position - 1, queue.Count, ProgressText);
                row.FailureText = null;
                row.State = AppUpdateState.Updating;

                AppUpdateResult result;
                try
                {
                    // Not cancelled half way: an installer stopped in the middle is how a program
                    // ends up half old and half new. Stop waits for the one under way.
                    result = await _source.UpdateAsync(how + row.Id, CancellationToken.None).ConfigureAwait(true);
                }
                catch (Exception e) when (e is not OutOfMemoryException)
                {
                    result = new AppUpdateResult(row.Id, AppUpdateOutcome.Failed, e.Message);
                }

                restart |= Finish(row, result);
                activity.Report(position, queue.Count, ProgressText);
            }

            foreach (var row in queue.Where(r => r.State is AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart or AppUpdateState.Failed))
            {
                try
                {
                    await _record(row, new AppUpdateResult(row.Id,
                        row.State == AppUpdateState.Failed ? AppUpdateOutcome.Failed : AppUpdateOutcome.Updated)).ConfigureAwait(true);
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                {
                    // History not being written is no reason to stop updating.
                }
            }
        }
        finally
        {
            ProgressText = null;
            IsUpdating = false;
            Stopping = false;
        }

        await VerifyAsync(queue).ConfigureAwait(true);

        // Refused because winget has nothing that fits this copy: remembered, so the next check
        // shows why instead of offering the same refusal again.
        var refusedNow = queue.Where(r => r.CannotUpdate && r.State == AppUpdateState.Failed).Select(r => r.MemoryKey).ToList();
        var solved = queue.Where(r => r.State is AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart)
            .Select(r => r.MemoryKey).ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (refusedNow.Count > 0 || solved.Count > 0)
        {
            _memory.Save(new HashSet<string>(
                _memory.Load().Concat(refusedNow).Where(k => !solved.Contains(k)), StringComparer.OrdinalIgnoreCase));
        }

        var done = queue.Count(r => r.State is AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart);
        var failed = queue.Count(r => r.State == AppUpdateState.Failed);
        Notice = (done, failed) switch
        {
            (0, 0) => null,
            (_, 0) when restart => Strings.Format("appupdates.done.restart", done),
            (_, 0) => Strings.Format("appupdates.done", done),
            (0, _) => Strings.Format("appupdates.done.none", failed),
            _ => Strings.Format("appupdates.done.some", done, failed),
        };

        RaiseAll();
        if (UpdatesMade is { } handler)
            await handler().ConfigureAwait(true);
    }

    /// <summary>
    /// Removes a program and installs it again, keeping its data: closed, its folders set aside,
    /// reinstalled, the folders put back. Every step is in the activity panel, and a step that
    /// fails stops what comes after it with the data where it can be found.
    /// </summary>
    private async Task ReinstallAsync(AppUpdateRow row)
    {
        Error = null;
        Notice = null;
        var folders = row.KeptFolders;
        await using var activity = Activity.Begin(Strings.Format("appupdates.activity.reinstall", row.Name),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);

        activity.Report(0, 4, Strings.Format("appupdates.step.close", row.Name));
        await _guard.CloseAsync(row.Name).ConfigureAwait(true);

        IReadOnlyList<SetAside> moved;
        activity.Report(1, 4, Strings.Format("appupdates.step.aside", folders.Count));
        try
        {
            moved = await Task.Run(() => _guard.SetAsideAll(folders)).ConfigureAwait(true);
        }
        catch (IOException e)
        {
            // Nothing has been removed, and what was moved is back.
            row.State = AppUpdateState.Failed;
            row.FailureText = Strings.Format("appupdates.reason.inuse.folder", e.Message);
            return;
        }

        activity.Report(2, 4, Strings.Format("appupdates.step.reinstall", row.Name, row.ToVersion));
        await RunAsync([row], Winget.ReplacePrefix).ConfigureAwait(true);

        // Closed again before the data goes back: an installer often starts what it installed,
        // and the new copy would be holding the fresh folders the old data is to replace.
        activity.Report(3, 4, Strings.Format("appupdates.step.back", moved.Count));
        await _guard.CloseAsync(row.Name).ConfigureAwait(true);
        var stuck = await Task.Run(() => _guard.PutBackAll(moved)).ConfigureAwait(true);
        activity.Report(4, 4, null);

        if (stuck.Count > 0)
            Error = Strings.Format("appupdates.back.failed", string.Join(", ", stuck.Select(s => s.Saved)));
        else if (moved.Count > 0)
            Notice = Strings.Format("appupdates.back.done", row.Name, string.Join(", ", moved.Select(m => m.Original)));
    }

    /// <summary>
    /// Asks winget again whether what it called updated really is. An installer can report success
    /// and change nothing, and a program can be current while Windows' record of it is not; both
    /// look like success, and both come back at the next check. So a program still listed at its
    /// old version is looked at once more: its own files say whether it is in fact up to date.
    /// </summary>
    private async Task VerifyAsync(IReadOnlyList<AppUpdateRow> queue)
    {
        var claimed = queue.Where(r => r.State is AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart).ToList();
        if (claimed.Count == 0)
            return;

        await using var activity = Activity.Begin(Strings.Get("appupdates.activity.verifying"),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);

        IReadOnlyList<AppUpdate> after;
        try
        {
            after = await _source.ListAsync(CancellationToken.None).ConfigureAwait(true);
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return;
        }

        var current = new List<string>();
        foreach (var row in claimed)
        {
            if (after.FirstOrDefault(u => string.Equals(u.Id, row.Id, StringComparison.OrdinalIgnoreCase)) is not { } still
                || still.Version != row.Update.Version
                || row.State == AppUpdateState.UpdatedNeedsRestart)
            {
                continue;
            }

            if (await Task.Run(() => _filesAt(row.Name, row.ToVersion)).ConfigureAwait(true) is { } files)
            {
                row.Note = Strings.Format("appupdates.note.recordstale", files, row.FromVersion);
                current.Add(CurrentMark + row.MemoryKey);
            }
            else
            {
                row.State = AppUpdateState.Failed;
                row.FailureText = Strings.Format("appupdates.reason.nochange", row.FromVersion);
            }
        }

        if (current.Count > 0)
            _memory.Save(new HashSet<string>(_memory.Load().Concat(current), StringComparer.OrdinalIgnoreCase));
    }

    /// <summary>Puts one result on its row. True when it wants a restart.</summary>
    private static bool Finish(AppUpdateRow row, AppUpdateResult result)
    {
        row.State = result.Outcome switch
        {
            AppUpdateOutcome.UpdatedNeedsRestart => AppUpdateState.UpdatedNeedsRestart,
            AppUpdateOutcome.Failed => AppUpdateState.Failed,
            _ => AppUpdateState.Updated,
        };
        row.FailureText = result.Outcome == AppUpdateOutcome.Failed ? Reason(result) : null;
        row.LogPath = result.Outcome == AppUpdateOutcome.Failed ? result.LogPath : null;
        row.CannotUpdate = result.Message == "notapplicable" || (row.CannotUpdate && result.Outcome == AppUpdateOutcome.Failed);

        // Removed and installed again is the way out of both: a different edition, and a copy
        // installed for one account where winget only has a version for every user.
        row.CanReplace = result.Message is "technology" or "notapplicable";
        row.IsSelected = result.Outcome == AppUpdateOutcome.Failed && row.IsSelected;
        return result.Outcome == AppUpdateOutcome.UpdatedNeedsRestart;
    }

    /// <summary>The reasons that have something to do about them, in words; the rest as winget gave them.</summary>
    private static string Reason(AppUpdateResult result) => result.Message switch
    {
        "in use:" => Strings.Get("appupdates.reason.inuse"),
        { } m when m.StartsWith("in use:", StringComparison.Ordinal) => Strings.Format("appupdates.reason.inuse.named", m[7..]),
        { } m when m.StartsWith("installer:", StringComparison.Ordinal) => Strings.Format("appupdates.reason.installer", m[10..]),
        "busy" => Strings.Get("appupdates.reason.busy"),
        "technology" => Strings.Get("appupdates.reason.technology"),
        "notapplicable" => Strings.Get("appupdates.reason.notapplicable"),
        { } m when m.StartsWith("removed:", StringComparison.Ordinal) => Strings.Format("appupdates.reason.removed", m[8..]),
        { Length: > 0 } message => message,
        _ => Strings.Format("appupdates.reason.code", $"0x{result.ExitCode:X8}"),
    };

    public void RefreshText()
    {
        foreach (var row in Rows)
            row.RefreshText();
        RaiseAll();
    }

    private void RaiseAll()
    {
        Raise(nameof(IsFresh));
        Raise(nameof(ShowResults));
        Raise(nameof(HasRows));
        Raise(nameof(IsUpToDate));
        Raise(nameof(SelectedCount));
        Raise(nameof(UpdateSelectedText));
        Raise(nameof(SummaryText));
        Raise(nameof(IsWingetMissing));
        Raise(nameof(MayAsk));
        CheckCommand.RaiseCanExecuteChanged();
        UpdateSelectedCommand.RaiseCanExecuteChanged();
        UpdateAllCommand.RaiseCanExecuteChanged();
        StopCommand.RaiseCanExecuteChanged();
        RetryWithWindowCommand.RaiseCanExecuteChanged();
        ReplaceCommand.RaiseCanExecuteChanged();
    }
}
