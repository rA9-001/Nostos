using System.Collections.ObjectModel;
using Nostos.App.Startup;
using Nostos.Core.Localization;
using Nostos.Core.Settings;
using Nostos.Core.Updates;
using Nostos.Win32.ServiceControl;
using Nostos.Win32.Updates;

namespace Nostos.App.ViewModels;

/// <summary>
/// What the settings panel needs from the window behind it.
///
/// Narrow on purpose. The panel can ask about updates, undo everything, and tell the window to
/// stop talking to the machine — and that is the whole surface. Anything wider and the removal
/// path would start to be a second, differently-behaved copy of the ordinary one.
/// </summary>
public interface ISettingsHost
{
    /// <summary>Changes this program has made and not yet undone.</summary>
    int OutstandingCount { get; }

    /// <summary>Runs an update check now and returns what to show the person who asked.</summary>
    Task<string> CheckForUpdatesAsync(CancellationToken ct = default);

    /// <summary>The newer release the last check found, as "0.5.0", or null when there is none.</summary>
    string? AvailableUpdate { get; }

    /// <summary>Downloads and installs <see cref="AvailableUpdate"/>, the same way the banner's button does.</summary>
    Task InstallUpdateAsync();

    /// <summary>Undoes every change in the journal. Returns how many were undone.</summary>
    Task<int> RevertEverythingAsync(CancellationToken ct = default);

    /// <summary>
    /// Drops the backend and stops the background refresh.
    ///
    /// Called immediately before the service is stopped and the data folder is deleted, so that
    /// nothing is holding the journal open and no timer is about to re-create the folder that
    /// was just removed.
    /// </summary>
    Task DetachAsync();
}

/// <summary>One row in the "how often" list.</summary>
/// <param name="Value">The stored enum.</param>
/// <param name="Label">What the user reads, in the language they picked.</param>
public sealed record CadenceOption(UpdateCadence Value, string Label);

/// <summary>
/// One row in the language list.
/// </summary>
/// <param name="Value">The stored enum.</param>
/// <param name="Label">
/// The language's name written in itself. A picker that offers "German" to somebody who cannot
/// read English is a picker that cannot be used by the person who needs it.
/// </param>
public sealed record LanguageOption(Language Value, string Label);

/// <summary>
/// The settings panel: what the app does about updates, and how to get rid of it.
///
/// The two live together because they are the only two decisions in this program that are about
/// the program rather than about the machine, and because they are the two a person goes looking
/// for in the same place.
/// </summary>
public sealed class SettingsViewModel : ObservableObject, IGameChoices, ISettingsHostForWatch
{
    private readonly ISettingsHost _host;
    private readonly ISystemRemover _remover;
    private readonly ISettingsStore _store;

    private AppSettings _settings;
    private string? _installDirectory;
    private readonly IInstallInfo _install;
    private InstallFacts? _facts;

    /// <summary>Set once removal has run, so nothing here re-creates what was just deleted.</summary>
    private bool _removed;

    public SettingsViewModel(
        ISettingsHost host,
        ISystemRemover? remover = null,
        ISettingsStore? store = null,
        IInstallInfo? install = null)
    {
        _host = host;
        _install = install ?? LocalInstallInfo.Instance;
        _remover = remover ?? new WindowsRemover();
        _store = store ?? new FileSettingsStore();
        _settings = _store.Load();

        Languages =
        [
            new LanguageOption(Language.English, Strings.NativeNameOf(Language.English)),
            new LanguageOption(Language.German, Strings.NativeNameOf(Language.German)),
        ];

        Cadences = BuildCadences();

        // The labels in the list above are text like everything else, so they have to be
        // rebuilt when the language changes. The list is replaced rather than mutated because
        // SelectedCadence finds its row by value, so a new set of rows re-selects correctly.
        Strings.LanguageChanged += OnLanguageChanged;

        CheckNowCommand = new AsyncCommand(CheckNowAsync, () => !IsCheckingUpdates && !_removed);
        ArmRemovalCommand = new AsyncCommand(ArmRemovalAsync, () => !IsRemoving && !RemovalFinished);
        CancelRemovalCommand = new AsyncCommand(() => { RemovalArmed = false; return Task.CompletedTask; });
        RemoveCommand = new AsyncCommand(RemoveAsync, () => !IsRemoving && !RemovalFinished);
        CloseCommand = new AsyncCommand(() => { Exit?.Invoke(); return Task.CompletedTask; });
        OpenInstallFolderCommand = new AsyncCommand(() => OpenFolder(Facts.InstallDirectory));
        OpenDataFolderCommand = new AsyncCommand(() => OpenFolder(Facts.DataDirectory));
        OpenServiceFolderCommand = new AsyncCommand(
            () => Facts.Service.ExecutablePath is { } path ? OpenFolder(Path.GetDirectoryName(path)) : Task.CompletedTask);
        InstallUpdateCommand = new AsyncCommand(() => _host.InstallUpdateAsync(), () => _host.AvailableUpdate is not null);
    }

    /// <summary>Raised when the user asks to close the app after removing it.</summary>
    public event Action? Exit;

    // ----------------------------------------------------------------- language

    public IReadOnlyList<LanguageOption> Languages { get; }

    /// <summary>
    /// The interface language, applied the moment it is picked.
    ///
    /// Applying it here rather than on the next launch is the difference between a setting and
    /// a promise. Everything on screen is bound through the string table, so the window
    /// rewrites itself; nothing is reloaded and nothing is lost.
    /// </summary>
    public LanguageOption SelectedLanguage
    {
        get => Languages.First(l => l.Value == _settings.InterfaceLanguage);
        set
        {
            // A ComboBox reports a null selection while its items are being rebuilt.
            if (value is null || value.Value == _settings.InterfaceLanguage)
                return;

            Persist(_settings with { Language = value.Value });
            Strings.Language = value.Value;
            Raise();
        }
    }

    private static IReadOnlyList<CadenceOption> BuildCadences() =>
    [
        new CadenceOption(UpdateCadence.EveryLaunch, Strings.Get("cadence.everylaunch")),
        new CadenceOption(UpdateCadence.Daily, Strings.Get("cadence.daily")),
        new CadenceOption(UpdateCadence.Weekly, Strings.Get("cadence.weekly")),
    ];

    private void OnLanguageChanged()
    {
        Cadences = BuildCadences();
        Raise(nameof(Cadences));
        Raise(nameof(SelectedCadence));
        Raise(nameof(UpdatePolicyText));
        Raise(nameof(LastCheckedText));
        Raise(nameof(RevertChangesLabel));
        RaiseCopy();
    }

    // ----------------------------------------------------------------- this copy

    /// <summary>
    /// What is running and from where, read when the panel opens. Not at construction: asking
    /// the service manager is cheap but not free, and a window that never opens Settings should
    /// never pay for it. The header chip needs only the version, which costs nothing.
    /// </summary>
    public InstallFacts Facts => _facts ??= _install.Read();

    /// <summary>Re-reads <see cref="Facts"/>. Called each time the panel opens.</summary>
    public void RefreshFacts()
    {
        _facts = _install.Read();
        RaiseCopy();
    }

    /// <summary>Called by the window when an update check finished or an update was installed.</summary>
    public void OnUpdateStatusChanged()
    {
        Raise(nameof(UpdateStatusText));
        Raise(nameof(HasAvailableUpdate));
        Raise(nameof(LastCheckedText));
        InstallUpdateCommand.RaiseCanExecuteChanged();
    }

    public AsyncCommand OpenInstallFolderCommand { get; }

    public AsyncCommand OpenDataFolderCommand { get; }

    public AsyncCommand OpenServiceFolderCommand { get; }

    public AsyncCommand InstallUpdateCommand { get; }

    /// <summary>"0.4.0 (454abef)", or a development build said as such.</summary>
    public string CopyVersionText => Facts.Version.IsDevelopment
        ? Strings.Format("about.version.dev", Facts.Version.Commit ?? "?")
        : Facts.Version.ToString();

    /// <summary>What sort of copy this is, which decides how it updates and whether it has a service.</summary>
    public string CopyKindText
    {
        get
        {
            var kind = Strings.Get(Facts.Kind == InstallKind.SingleFile
                ? "about.kind.single"
                : Facts.ServiceBeside ? "about.kind.folder" : "about.kind.folder.bare");
            return Facts.IsPortable ? Strings.Format("about.kind.portable", kind) : kind;
        }
    }

    public string CopyLocationText => Facts.ExecutablePath;

    public string CopyDataText => Facts.DataDirectory;

    /// <summary>The background service, in one sentence about this copy rather than about Windows.</summary>
    public string ServiceText
    {
        get
        {
            var service = Facts.Service;
            if (!service.IsInstalled)
            {
                return Strings.Get(Facts.Kind == InstallKind.SingleFile && !Facts.IsPortable
                    ? "about.service.none.single"
                    : "about.service.none");
            }

            var state = Strings.Get(service.State switch
            {
                ServiceState.Running => "about.service.state.running",
                ServiceState.Stopped => "about.service.state.stopped",
                ServiceState.Starting or ServiceState.Stopping => "about.service.state.changing",
                _ => "about.service.state.unknown",
            });
            var version = service.Version?.ToString() ?? Strings.Get("about.service.version.unknown");
            var text = Strings.Format("about.service.installed", version, state);

            // A portable copy never talks to it, even when it is running; saying so stops the
            // version below reading as though it were this copy's.
            return Facts.IsPortable ? text + " " + Strings.Get("about.service.portable") : text;
        }
    }

    public string? ServicePathText => Facts.Service.ExecutablePath;

    public bool HasServicePath => Facts.Service.ExecutablePath is not null;

    /// <summary>
    /// Something about the service that needs attention, or null. Only the cases that actually
    /// matter: it points at a file that is gone, it is a different build from this app, or it
    /// runs from somewhere other than this copy.
    /// </summary>
    public string? ServiceWarning
    {
        get
        {
            var service = Facts.Service;
            if (!service.IsInstalled || service.ExecutablePath is not { } path)
                return null;

            if (service.IsOrphaned)
                return Strings.Format("about.service.orphaned", path);

            // A portable copy does not use it, so its version is not this copy's problem.
            if (Facts.IsPortable)
                return null;

            if (service.Version is { } theirs && Differs(theirs, Facts.Version))
                return Strings.Format("about.service.mismatch", theirs, Facts.Version);

            var folder = Path.GetDirectoryName(path);
            if (Facts.Kind == InstallKind.Folder
                && !string.Equals(Normalise(folder), Normalise(Facts.InstallDirectory), StringComparison.OrdinalIgnoreCase))
            {
                return Strings.Format("about.service.othercopy", folder);
            }

            return null;
        }
    }

    public bool HasServiceWarning => ServiceWarning is not null;

    public bool HasAvailableUpdate => _host.AvailableUpdate is not null;

    /// <summary>Whether this copy is current, in one sentence, with the last check behind it.</summary>
    public string UpdateStatusText
    {
        get
        {
            if (_host.AvailableUpdate is { } newer)
                return Strings.Format("about.update.available", newer, Facts.Version.NumberText);
            if (Facts.Version.IsDevelopment)
                return Strings.Get("settings.version.dev");
            if (_settings.LastCheckedUtc is null)
                return Strings.Get("about.update.unchecked");
            return Strings.Format("about.update.current", Facts.Version.NumberText);
        }
    }

    /// <summary>
    /// Two builds differ when their numbers do, or -- for two development builds, which are all
    /// 0.0.0 -- when both know their commit and the commits differ.
    /// </summary>
    private static bool Differs(BuildVersion a, BuildVersion b)
        => a.Number != b.Number
           || (a.IsDevelopment && b.IsDevelopment && a.Commit is not null && b.Commit is not null
               && !string.Equals(a.Commit, b.Commit, StringComparison.OrdinalIgnoreCase));

    private static string Normalise(string? path)
    {
        if (string.IsNullOrEmpty(path))
            return "";
        try
        {
            return Path.GetFullPath(path).TrimEnd(Path.DirectorySeparatorChar);
        }
        catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return path;
        }
    }

    private static Task OpenFolder(string? folder)
    {
        if (string.IsNullOrEmpty(folder) || !Directory.Exists(folder))
            return Task.CompletedTask;

        // Explorer with the folder as its one argument. ArgumentList quotes it, so a path with
        // spaces is one argument rather than three.
        var start = new System.Diagnostics.ProcessStartInfo("explorer.exe") { UseShellExecute = false };
        start.ArgumentList.Add(folder);
        try
        {
            System.Diagnostics.Process.Start(start)?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // No Explorer -- a stripped-down machine. The path is on screen to copy instead.
        }

        return Task.CompletedTask;
    }

    private void RaiseCopy()
    {
        Raise(nameof(CopyVersionText));
        Raise(nameof(CopyKindText));
        Raise(nameof(CopyLocationText));
        Raise(nameof(CopyDataText));
        Raise(nameof(ServiceText));
        Raise(nameof(ServicePathText));
        Raise(nameof(HasServicePath));
        Raise(nameof(ServiceWarning));
        Raise(nameof(HasServiceWarning));
        Raise(nameof(UpdateStatusText));
        Raise(nameof(HasAvailableUpdate));
    }

    /// <summary>The settings as they stand, for the window's own launch-time check.</summary>
    public AppSettings Current => _settings;

    // ------------------------------------------------------------------ the Games tab's choices

    public IReadOnlyList<string> AddedGames => _settings.AddedGames ?? [];

    public void AddGame(string executable)
    {
        if (AddedGames.Contains(executable, StringComparer.OrdinalIgnoreCase))
            return;

        Persist(_settings with { AddedGames = [.. AddedGames, executable] });
    }

    public void RemoveAddedGame(string executable)
        => Persist(_settings with
        {
            AddedGames = [.. AddedGames.Where(e => !string.Equals(e, executable, StringComparison.OrdinalIgnoreCase))],
        });

    public string? ExecutableFor(string gameId)
        => _settings.GameExecutables?.TryGetValue(gameId, out var path) == true ? path : null;

    /// <summary>Remembers the program picked for a game, or forgets it when <paramref name="executable"/> is null.</summary>
    public void SetExecutable(string gameId, string? executable)
    {
        var map = new Dictionary<string, string>(_settings.GameExecutables ?? new Dictionary<string, string>(),
            StringComparer.OrdinalIgnoreCase);
        if (executable is null)
            map.Remove(gameId);
        else
            map[gameId] = executable;

        Persist(_settings with { GameExecutables = map });
    }

    // ------------------------------------------------------------------ updates

    public IReadOnlyList<CadenceOption> Cadences { get; private set; }

    public AsyncCommand CheckNowCommand { get; }

    public bool CheckForUpdates
    {
        get => _settings.UpdateChecksEnabled;
        set
        {
            if (_settings.UpdateChecksEnabled == value)
                return;

            Persist(_settings with { CheckForUpdates = value });
            Raise();
            Raise(nameof(CadenceEnabled));
            Raise(nameof(InstallAutomatically));
            Raise(nameof(UpdatePolicyText));
        }
    }

    /// <summary>
    /// Whether a release found by the launch check is installed without a click. Only means
    /// anything while checking is on, so it is greyed out with the cadence when it is off.
    /// </summary>
    public bool InstallAutomatically
    {
        get => _settings.AutoInstallEnabled;
        set
        {
            if (_settings.AutoInstallEnabled == value)
                return;

            Persist(_settings with { InstallUpdatesAutomatically = value });
            Raise();
            Raise(nameof(UpdatePolicyText));
        }
    }

    public CadenceOption SelectedCadence
    {
        get => Cadences.First(c => c.Value == _settings.Cadence);
        set
        {
            // A ComboBox reports a null selection while its items are being rebuilt.
            if (value is null || value.Value == _settings.Cadence)
                return;

            Persist(_settings with { Cadence = value.Value });
            Raise();
            Raise(nameof(UpdatePolicyText));
        }
    }

    /// <summary>The cadence only means anything while checking is on.</summary>
    public bool CadenceEnabled => _settings.UpdateChecksEnabled;

    /// <summary>The whole policy in one sentence, so it can be read without decoding two controls.</summary>
    public string UpdatePolicyText => !_settings.UpdateChecksEnabled
        ? Strings.Get("settings.policy.off")
        : Strings.Get((_settings.Cadence switch
        {
            UpdateCadence.Daily => "settings.policy.daily",
            UpdateCadence.Weekly => "settings.policy.weekly",
            _ => "settings.policy.everylaunch",
        }) + (_settings.AutoInstallEnabled ? ".auto" : ""));

    public string VersionText
    {
        get
        {
            var version = UpdateClient.CurrentVersion();

            // A local build is stamped 0.0.0 so that it can never be mistaken for a release --
            // which also means it thinks every release is newer, and saying so here is kinder
            // than letting the banner look like a bug.
            return version == new Version(0, 0, 0, 0)
                ? Strings.Get("settings.version.dev")
                : Strings.Format("settings.version", version.ToString(3));
        }
    }

    public string LastCheckedText
    {
        get
        {
            if (_settings.LastCheckedUtc is not { } last)
                return Strings.Get("settings.checked.never");

            var age = DateTimeOffset.UtcNow - last;
            return age.TotalMinutes switch
            {
                < 2 => Strings.Get("settings.checked.now"),
                < 60 => Strings.Format("settings.checked.minutes", (int)age.TotalMinutes),
                < 24 * 60 => Strings.Format("settings.checked.hours", (int)age.TotalHours),
                _ => Strings.Format("settings.checked.date", Strings.DateText(last.ToLocalTime(), withYear: true)),
            };
        }
    }

    public bool IsCheckingUpdates
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                CheckNowCommand.RaiseCanExecuteChanged();
        }
    }

    /// <summary>What the last manual check found, or null. Unlike the launch check, this is news.</summary>
    public string? CheckResult
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasCheckResult));
        }
    }

    public bool HasCheckResult => !string.IsNullOrEmpty(CheckResult);

    /// <summary>Set when the preferences file could not be written. Almost always a permissions problem.</summary>
    public string? SaveProblem
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasSaveProblem));
        }
    }

    public bool HasSaveProblem => !string.IsNullOrEmpty(SaveProblem);

    private void Persist(AppSettings updated)
    {
        _settings = updated;

        // After removal there is no data folder, and saving would quietly re-create it along
        // with the file inside. "Nothing left on the PC" has to survive the user clicking
        // something in a panel that is still on screen.
        if (_removed)
            return;

        SaveProblem = _store.Save(updated)
            ? null
            : Strings.Format("settings.saveproblem", AppSettings.Path);
    }

    /// <summary>Whether the user installed the background watcher, on the Watcher tab. Off until they do.</summary>
    public bool WatchInBackground
    {
        get => _settings.WatchEnabled;
        set
        {
            if (value == _settings.WatchEnabled && _settings.WatchInBackground is not null)
                return;
            Persist(_settings with { WatchInBackground = value });
            Raise();
            Raise(nameof(WatchChosen));
        }
    }

    /// <summary>Whether the user has answered about the watcher, either way. Until then the Welcome page asks.</summary>
    public bool WatchChosen => _settings.WatchInBackground is not null;

    /// <summary>Records that a check happened, whatever its outcome. Called by the window too.</summary>
    public void RecordCheck(DateTimeOffset? at = null)
    {
        Persist(_settings with { LastCheckedUtc = at ?? DateTimeOffset.UtcNow });
        Raise(nameof(LastCheckedText));
        OnUpdateStatusChanged();
    }

    private async Task CheckNowAsync()
    {
        IsCheckingUpdates = true;
        CheckResult = null;
        try
        {
            CheckResult = await _host.CheckForUpdatesAsync().ConfigureAwait(true);
            RecordCheck();
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            CheckResult = e.Message;
        }
        finally
        {
            IsCheckingUpdates = false;
        }
    }

    // ------------------------------------------------------------------ removal

    public AsyncCommand ArmRemovalCommand { get; }
    public AsyncCommand CancelRemovalCommand { get; }
    public AsyncCommand RemoveCommand { get; }
    public AsyncCommand CloseCommand { get; }

    /// <summary>What removal will do on this machine, in the order it will do it.</summary>
    public ObservableCollection<string> RemovalPlan { get; } = [];

    /// <summary>What it actually did.</summary>
    public ObservableCollection<string> RemovalSteps { get; } = [];

    /// <summary>Anything that would not go, outside the app's own folder. Normally empty.</summary>
    public ObservableCollection<string> Leftovers { get; } = [];

    /// <summary>What the user deletes themselves when everything else is gone.</summary>
    public ObservableCollection<string> DeleteByHand { get; } = [];

    public bool HasLeftovers => Leftovers.Count > 0;

    /// <summary>True once the confirm step is showing. The first click arms; the second acts.</summary>
    public bool RemovalArmed
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseRemovalVisibility();
        }
    }

    /// <summary>The three states of the removal card are exclusive, and each is one property.</summary>
    public bool ShowRemoveButton => !RemovalArmed && !IsRemoving && !RemovalFinished;

    public bool ShowRemovalConfirmation => RemovalArmed && !IsRemoving && !RemovalFinished;

    public bool ShowRemovalOutcome => RemovalFinished;

    /// <summary>True while there is a status line worth a place on screen.</summary>
    public bool HasRemovalStatus => IsRemoving || RemovalFinished;

    private void RaiseRemovalVisibility()
    {
        Raise(nameof(ShowRemoveButton));
        Raise(nameof(ShowRemovalConfirmation));
        Raise(nameof(ShowRemovalOutcome));
        Raise(nameof(HasRemovalStatus));
    }

    public bool IsRemoving
    {
        get;
        private set
        {
            if (!SetField(ref field, value))
                return;

            RemoveCommand.RaiseCanExecuteChanged();
            ArmRemovalCommand.RaiseCanExecuteChanged();
            RaiseRemovalVisibility();
        }
    }

    /// <summary>True when removal has run to the end, whether or not everything went.</summary>
    public bool RemovalFinished
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                RemoveCommand.RaiseCanExecuteChanged();
                ArmRemovalCommand.RaiseCanExecuteChanged();
                RaiseRemovalVisibility();
            }
        }
    }

    /// <summary>Whether to undo every applied tweak first. On by default, and the whole point.</summary>
    public bool RevertChanges
    {
        get;
        set
        {
            if (SetField(ref field, value))
                Raise(nameof(RemovalWarning));
        }
    } = true;

    public bool HasChangesToRevert => _host.OutstandingCount > 0;

    public string RevertChangesLabel => _host.OutstandingCount == 1
        ? Strings.Get("removal.revert.one")
        : Strings.Format("removal.revert.many", _host.OutstandingCount);

    /// <summary>The one sentence that has to be read before the second click.</summary>
    public string RemovalWarning => RevertChanges
        ? Strings.Get("removal.warning.reverting")
        : Strings.Get("removal.warning.keeping");

    public string? RemovalStatus
    {
        get;
        private set => SetField(ref field, value);
    }

    /// <summary>Why removal stopped short, or null. A declined prompt lands here.</summary>
    public string? RemovalProblem
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasRemovalProblem));
        }
    }

    public bool HasRemovalProblem => !string.IsNullOrEmpty(RemovalProblem);

    /// <summary>The folder this copy runs from. Shown in the plan before anything happens.</summary>
    public string? InstallDirectory => _installDirectory;

    /// <summary>
    /// Reads the machine and builds the plan.
    ///
    /// Deferred until the panel is opened rather than done in the constructor: it queries the
    /// Service Control Manager, and every window that never opens Settings should never pay for
    /// that, nor for the surprise of a view model that touches the SCM to exist.
    /// </summary>
    public void PrepareRemoval()
    {
        if (_removed)
            return;

        var targets = _remover.Inspect();
        _installDirectory = targets.InstallDirectory;

        DeleteByHand.Clear();
        foreach (var path in targets.DeleteByHand)
            DeleteByHand.Add(path);

        RemovalPlan.Clear();

        if (HasChangesToRevert)
            RemovalPlan.Add(RevertChangesLabel + Strings.Get("removal.warning.unlessuntick"));

        if (targets.ServiceInstalled)
            RemovalPlan.Add(Strings.Get("removal.plan.service"));

        RemovalPlan.Add(Strings.Format("removal.plan.dataroot", targets.DataRoot));

        if (targets.LocalState is { } cache)
            RemovalPlan.Add(Strings.Format("removal.plan.cache", cache));

        // Two paths get named by file, not in full. A one-file copy's executable and its data
        // folder sit in the same directory, and printing both absolute paths in a bullet meant
        // the same forty characters twice on one line.
        RemovalPlan.Add(targets.DeleteByHand.Count == 1
            ? Strings.Format("removal.plan.byhand.one", targets.DeleteByHand[0])
            : Strings.Format(
                "removal.plan.byhand.many",
                string.Join(Strings.Get("removal.plan.and"),
                            targets.DeleteByHand.Select(Path.GetFileName)),
                targets.InstallDirectory));

        Raise(nameof(HasChangesToRevert));
        Raise(nameof(RevertChangesLabel));
        Raise(nameof(InstallDirectory));
    }

    private Task ArmRemovalAsync()
    {
        PrepareRemoval();
        RemovalArmed = true;
        return Task.CompletedTask;
    }

    private async Task RemoveAsync()
    {
        RemovalArmed = false;
        IsRemoving = true;
        RemovalProblem = null;
        RemovalSteps.Clear();
        Leftovers.Clear();

        try
        {
            if (RevertChanges && _host.OutstandingCount > 0)
            {
                RemovalStatus = Strings.Get("removal.status.reverting");
                var reverted = await _host.RevertEverythingAsync().ConfigureAwait(true);
                RemovalSteps.Add(reverted == 1
                    ? Strings.Get("removal.status.undone.one")
                    : Strings.Format("removal.status.undone.many", reverted));
            }

            // Before the service is stopped and the folder is deleted, not after: the pipe and
            // the refresh loop both hold state that is about to stop existing.
            RemovalStatus = Strings.Get("removal.status.removing");
            await _host.DetachAsync().ConfigureAwait(true);

            var result = await _remover.RemoveAsync().ConfigureAwait(true);

            foreach (var step in result.Done)
                RemovalSteps.Add(step);

            foreach (var leftover in result.Leftovers)
                Leftovers.Add(leftover);

            // Read off the disk by the remover rather than predicted here, so what the panel
            // tells the user to delete is what is actually still there.
            DeleteByHand.Clear();
            foreach (var path in result.DeleteByHand)
                DeleteByHand.Add(path);

            _removed = true;
            RemovalProblem = result.Problem;
            RemovalFinished = true;

            RemovalStatus = result.Problem is not null
                ? Strings.Get("removal.status.failed")
                : result.Completed
                    ? Strings.Get("removal.status.done")
                    : Strings.Get("removal.status.partial");
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            RemovalProblem = e.Message;
            RemovalStatus = Strings.Get("removal.status.failed");
        }
        finally
        {
            IsRemoving = false;
            Raise(nameof(HasLeftovers));
            CheckNowCommand.RaiseCanExecuteChanged();
        }
    }
}
