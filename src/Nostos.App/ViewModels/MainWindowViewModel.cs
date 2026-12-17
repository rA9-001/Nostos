using System.Collections.ObjectModel;
using Nostos.App.Backends;
using Nostos.App.Localization;
using Nostos.App.Startup;
using Nostos.Core;
using Nostos.Core.Abstractions;
using Nostos.Core.Localization;
using Nostos.Core.Settings;
using Nostos.Core.SystemCheck;
using Nostos.Core.Updates;
using Nostos.Win32.Updates;
using Nostos.Core.Engine;
using Nostos.Ipc;
using Nostos.Win32.Services;

// The type and the property that lists them want the same name. The alias keeps the
// property called what it should be called on screen.
using Win32Apps = Nostos.Win32.Apps;
using Win32Cleanup = Nostos.Win32.Cleanup;
using Win32Startup = Nostos.Win32.Services.StartupItems;

namespace Nostos.App.ViewModels;

public sealed partial class MainWindowViewModel : ObservableObject, IDisposable, ISettingsHost
{
    private readonly List<TweakItemViewModel> _allTweaks = [];
    private readonly CancellationTokenSource _shutdown = new();
    private ReleaseInfo? _update;
    private readonly IUpdateRestart _restart;

    private readonly IOptimizerBackend? _injectedBackend;
    private readonly DriverProfilesViewModel? _injectedNvidia;

    /// <summary>NVIDIA changes in the journal not yet undone. Part of <see cref="OutstandingCount"/>.</summary>
    private int _driverOutstanding;
    private int _gameOutstanding;

    private IOptimizerBackend? _backend;
    private string _connectionText = Strings.Get("connection.connecting");
    private string? _connectionDetail;
    private bool _isServiceMode;
    private bool _canApplyMachineScope = true;
    private bool _isBusy;
    private string _statusMessage = "";
    private bool _statusIsError;
    private string? _searchText;
    private string _selectedCategory = AllCategories;
    private TweakItemViewModel? _selectedTweak;
    private RunningProcess? _selectedProcess;
    private int _outstandingCount;
    private bool _isSettingUp = true;
    private bool _serviceReady;
    private string? _setupNotice;
    private bool _serviceNeedsRepair;
    private Bootstrapper _bootstrapper = new();
    private readonly ActivityTracker _activity;
    private DateTimeOffset? _lastUpdatedUtc;
    private bool _isLive;
    private Task? _liveLoop;

    /// <summary>Set once the app has been removed from the machine. Nothing may touch it after.</summary>
    private bool _detached;

    /// <summary>
    /// How often the catalog re-reads itself when nothing else is happening.
    ///
    /// The machine is not the only thing that writes these values: Windows Update resets
    /// several of them, the service's reconciler re-applies drifted ones, and the user can
    /// change any of them in Settings while the window is open. A view that is only correct
    /// immediately after you clicked something is a view you cannot trust.
    /// </summary>
    private static readonly TimeSpan LiveInterval = TimeSpan.FromSeconds(5);

    // Re-exported so the converters and the tests keep one name for these. The values, and
    // the reasoning behind them, live with the filtering they belong to.
    public const string AllCategories = CatalogFilter.AllCategories;
    public const string NotApplicableCategory = CatalogFilter.NotApplicableCategory;
    public static string NotApplicableHeader => CatalogFilter.NotApplicableHeader;

    /// <param name="backend">
    /// Supplied by tests. When null the view model discovers a backend for itself, preferring
    /// the service and falling back to the in-process engine.
    /// </param>
    /// <param name="activity">
    /// Supplied by tests so the show-delay and minimum-visible thresholds can be driven without
    /// sleeping. Production uses the real clock.
    /// </param>
    /// <param name="remover">
    /// How the app takes itself off the machine. Supplied by tests, because the real one talks
    /// to the Service Control Manager and deletes folders.
    /// </param>
    /// <param name="store">Where preferences are read and written. Supplied by tests.</param>
    /// <param name="nvidia">
    /// The NVIDIA tab. Tests pass one over a fake driver; left out, the window builds the real
    /// one -- except under an injected backend, where it is given an empty journal so a test
    /// never counts NVIDIA changes from the journal of the machine it happens to run on.
    /// </param>
    public MainWindowViewModel(
        IOptimizerBackend? backend = null,
        ActivityTracker? activity = null,
        ISystemRemover? remover = null,
        ISettingsStore? store = null,
        DriverProfilesViewModel? nvidia = null,
        WindowsUpdatesViewModel? windowsUpdates = null,
        ISystemFactsSource? systemFacts = null,
        ICheckLauncher? checkLauncher = null,
        IUpdateRestart? updateRestart = null,
        IGameSource? gameSource = null,
        IStorageSource? storageSource = null,
        IAppUpdateSource? appUpdateSource = null,
        IAppInstallSource? appInstallSource = null,
        IWindowsAppsSource? windowsAppsSource = null)
    {
        _injectedBackend = backend;
        _restart = updateRestart ?? LiveUpdateRestart.Instance;
        _injectedNvidia = nvidia;

        _activity = activity ?? new ActivityTracker();
        _activity.PropertyChanged += (_, _) =>
        {
            Raise(nameof(IsWorking));
            Raise(nameof(BusyText));
            Raise(nameof(ActivityTitle));
            Raise(nameof(ActivityDetail));
            RaiseActivityProgress();
        };
        GoToActivityCommand = new AsyncCommand(() =>
        {
            if (_activity.Page is { } page)
                SelectedTab = page;
            return Task.CompletedTask;
        });

        RefreshCommand = new AsyncCommand(RefreshAsync, () => !IsBusy && !_detached);
        InstallUpdateCommand = new AsyncCommand(
            InstallUpdateAsync, () => _update is not null && !IsBusy && !_detached);
        RevertAllCommand = new AsyncCommand(
            RevertAllAsync, () => !IsBusy && OutstandingCount > 0 && !_detached);
        ApplyCommand = new AsyncCommand(p => ApplyAsync(p as TweakItemViewModel));
        RevertCommand = new AsyncCommand(p => RevertAsync(p as TweakItemViewModel));
        DryRunCommand = new AsyncCommand(p => DryRunAsync(p as TweakItemViewModel));
        ApplyProfileCommand = new AsyncCommand(p => ApplyProfileAsync(p as ProfileViewModel));
        ToggleProfileCommand = new AsyncCommand(p =>
        {
            (p as ProfileViewModel)?.Toggle();
            return Task.CompletedTask;
        });
        RefreshProcessesCommand = new AsyncCommand(() =>
        {
            RefreshProcesses();
            return Task.CompletedTask;
        });
        ToggleTweakCommand = new AsyncCommand(p => p is TweakItemViewModel tweak
            ? tweak.ShowsAsApplied ? RevertAsync(tweak) : ApplyAsync(tweak)
            : Task.CompletedTask);
        ToggleUpdateDetailsCommand = new AsyncCommand(p =>
        {
            if (p is UpdateSettingViewModel row)
                row.IsOpen = !row.IsOpen;
            return Task.CompletedTask;
        });
        FoldUpdateGroupCommand = new AsyncCommand(p =>
        {
            if (p is UpdateSettingGroup group)
                group.IsOpen = !group.IsOpen;
            return Task.CompletedTask;
        });
        ShowUpdateTweakCommand = new AsyncCommand(p =>
        {
            if (p is UpdateSettingViewModel row)
                ShowTweak(row.Tweak.Id);
            return Task.CompletedTask;
        });
        UseUpdateModeCommand = new AsyncCommand(p => UseUpdateModeAsync(p as UpdateModeViewModel));
        ShowUpdateSwitchesCommand = new AsyncCommand(() =>
        {
            ShowUpdateSwitches = !ShowUpdateSwitches;
            return Task.CompletedTask;
        });

        RemoveAppCommand = new AsyncCommand(p =>
        {
            if (p is not AppItemViewModel app)
                return Task.CompletedTask;

            // The first press asks on the row; only the second removes.
            if (!app.IsConfirming)
            {
                app.IsConfirming = true;
                return Task.CompletedTask;
            }

            app.IsConfirming = false;
            return app.RemoveAsync();
        });
        CancelRemoveCommand = new AsyncCommand(p =>
        {
            if (p is AppItemViewModel app)
                app.IsConfirming = false;
            return Task.CompletedTask;
        });
        ToggleDetailsCommand = new AsyncCommand(p =>
            p is AppItemViewModel app ? app.ToggleDetailsAsync() : Task.CompletedTask);
        ForgetAppCommand = new AsyncCommand(p =>
            p is AppItemViewModel app ? ForgetAppAsync(app) : Task.CompletedTask);
        RemoveItemCommand = new AsyncCommand(p =>
            p is LeftoverRow row ? RemoveItemAsync(row) : Task.CompletedTask);
        ScanCleanupCommand = new AsyncCommand(ReloadCleanupAsync);
        CleanItemCommand = new AsyncCommand(p =>
            p is CleanupItemViewModel item ? CleanAsync(item) : Task.CompletedTask);
        CleanAllCommand = new AsyncCommand(CleanEverythingAsync);
        RefreshAppsCommand = new AsyncCommand(async () =>
        {
            // On the Updates view the reader means the updates, which a re-read of the list
            // alone left as they were.
            if (ShowAppUpdates && AppUpdates is { IsUpdating: false })
                await AppUpdates.CheckCommand.ExecuteAsync(null).ConfigureAwait(true);

            await ReloadAppsAsync().ConfigureAwait(true);
        });
        SortAppsByNameCommand = new AsyncCommand(() =>
        {
            AppsBySize = false;
            return Task.CompletedTask;
        });
        SortAppsBySizeCommand = new AsyncCommand(() =>
        {
            AppsBySize = true;
            return Task.CompletedTask;
        });

        ToggleStartupCommand = new AsyncCommand(p =>
            p is StartupItemViewModel item ? item.ToggleAsync() : Task.CompletedTask);
        RefreshStartupCommand = new AsyncCommand(ReloadStartupAsync);
        EnableServiceCommand = new AsyncCommand(
            EnableServiceAsync,
            () => !AppPaths.IsPortable && (!_serviceReady || _serviceNeedsRepair) && !IsBusy && !_detached);

        // Built before the commands that close over it, so that neither the compiler nor a
        // reader has to wonder whether a click could arrive first.
        Settings = new SettingsViewModel(this, remover, store);
        Nvidia = _injectedNvidia ?? new DriverProfilesViewModel(
            () => _detached ? null : _backend,
            outstanding: _injectedBackend is null
                ? null
                : _ => Task.FromResult<IReadOnlyCollection<OutstandingChange>>([]));
        Nvidia.ChangesMade += OnDriverChangesMadeAsync;
        Nvidia.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(DriverProfilesViewModel.IsUnavailable))
                SyncNvidiaPage();
        };
        if (_injectedNvidia is null && _injectedBackend is null)
            Nvidia.Games = () => InstalledGamesForNvidia(Settings.AddedGames);

        // Under an injected backend -- a test -- an empty Windows Update, so nothing that opens
        // the tab ever asks Microsoft anything.
        WindowsUpdates = windowsUpdates ?? new WindowsUpdatesViewModel(
            () => _detached ? null : _backend,
            _injectedBackend is null ? null : NoWindowsUpdates.Instance);
        WindowsUpdates.InstallsMade += () => ReloadJournalAsync();
        SystemCheck = new SystemCheckViewModel(ShowTweak, systemFacts, checkLauncher) { Activity = _activity };
        Security = new SystemCheckViewModel(ShowTweak, systemFacts, checkLauncher, page: CheckPage.Security)
        {
            Activity = _activity,
            Page = SecurityTab,
        };
        Privacy = new SystemCheckViewModel(ShowTweak, systemFacts, checkLauncher, page: CheckPage.Privacy,
            applyTweak: ApplyTweakByIdAsync)
        {
            Activity = _activity,
            Page = PrivacyTab,
        };
        // The Watcher tab. Under a test, the facts the test gave, or none: a test never reads
        // this PC's event log, installs the watcher, reads its file or repairs a connection.
        Problems = new SystemCheckViewModel(ShowTweak,
            systemFacts ?? (_injectedBackend is null
                ? new LiveProblemFacts(Settings, RepairNetworkAsync, ApplyTweakByIdAsync)
                : new EmptyFacts()),
            checkLauncher, page: CheckPage.Problems, applyTweak: ApplyTweakByIdAsync, openPage: OpenPage,
            watchNow: _injectedBackend is null ? () => Nostos.Core.Watch.WatchLog.Read(AppPaths.WatchLogPath).Now : null,
            watchSettings: _injectedBackend is null ? FileWatchSettingsStore.Instance : null)
        {
            Activity = _activity,
            Page = ProblemsTab,
        };

        // Under a test, the facts the test gave, or none: never pings and DNS queries from a test run.
        Network = new SystemCheckViewModel(ShowTweak,
            systemFacts ?? (_injectedBackend is null ? new LiveNetworkFacts() : new EmptyFacts()),
            checkLauncher, page: CheckPage.Network, applyTweak: ApplyTweakByIdAsync)
        {
            Activity = _activity,
            Page = NetworkTab,
        };
        WindowsUpdates.Activity = _activity;
        Nvidia.Activity = _activity;

        // Under an injected backend -- a test -- an empty journal, so a test never counts
        // per-game changes from the journal of the machine it happens to run on.
        Games = new GamesViewModel(
            () => _detached ? null : _backend,
            Settings,
            ShowNvidiaProfileAsync,
            gameSource,
            _injectedBackend is null ? null : _ => Task.FromResult<IReadOnlyCollection<string>>([]));
        Games.ChangesMade += OnGameChangesMadeAsync;
        Games.Activity = _activity;

        Storage = new StorageViewModel(() => _allApps, () => AppsMeasured, ShowAppInList, storageSource) { Activity = _activity };
        ShowAppListCommand = new AsyncCommand(() =>
        {
            ShowStorage = false;
            return Task.CompletedTask;
        });
        ShowStorageCommand = new AsyncCommand(() =>
        {
            ShowStorage = true;
            return Task.CompletedTask;
        });
        ShowAppUpdatesCommand = new AsyncCommand(() =>
        {
            ShowAppUpdates = true;
            return Task.CompletedTask;
        });

        // Under an injected backend -- a test -- nothing is ever run or written.
        AppUpdates = new AppUpdatesViewModel(
            appUpdateSource,
            name => _allApps.FirstOrDefault(a => string.Equals(a.Name, name, StringComparison.OrdinalIgnoreCase))?.Icon
                    ?? _allApps.FirstOrDefault(a => a.Name.StartsWith(name, StringComparison.OrdinalIgnoreCase)
                                                    || name.StartsWith(a.Name, StringComparison.OrdinalIgnoreCase))?.Icon,
            _injectedBackend is null ? RecordAppUpdateAsync : null,
            _injectedBackend is null ? new FileAppUpdateMemory(Path.Combine(AppPaths.Root, "app-updates-refused.txt")) : null,
            _injectedBackend is null
                ? new LiveReinstallGuard(name =>
                    (_allApps.FirstOrDefault(a => string.Equals(a.Name, name, StringComparison.OrdinalIgnoreCase))
                     ?? _allApps.FirstOrDefault(a => a.Name.StartsWith(name, StringComparison.OrdinalIgnoreCase)))?.App)
                : null,
            _injectedBackend is null
                ? (name, wanted) => _allApps.FirstOrDefault(a => string.Equals(a.Name, name, StringComparison.OrdinalIgnoreCase)) is { } found
                    ? Win32Apps.InstalledVersion.AtLeast(found.App, wanted)
                    : null
                : null);
        AppUpdates.Activity = _activity;
        ShowAppInstallCommand = new AsyncCommand(() =>
        {
            ShowAppInstall = true;
            return Task.CompletedTask;
        });
        AppInstall = new AppInstallViewModel(appInstallSource, appUpdateSource,
            _injectedBackend is null ? RecordAppInstallAsync : null) { Activity = _activity };
        ShowWindowsAppsCommand = new AsyncCommand(() =>
        {
            ShowWindowsApps = true;
            return Task.CompletedTask;
        });
        WindowsApps = new WindowsAppsViewModel(windowsAppsSource,
            _injectedBackend is null ? RecordWindowsAppAsync : null) { Activity = _activity };
        WindowsApps.Changed += async () =>
        {
            await ReloadJournalAsync().ConfigureAwait(true);
            await ReloadAppsAsync().ConfigureAwait(true);
        };
        AppInstall.InstallsMade += async () =>
        {
            await ReloadJournalAsync().ConfigureAwait(true);
            await ReloadAppsAsync().ConfigureAwait(true);
        };
        AppUpdates.UpdatesMade += async () =>
        {
            await ReloadJournalAsync().ConfigureAwait(true);
            await ReloadAppsAsync().ConfigureAwait(true);
        };
        Welcome = new WelcomeViewModel(this);
        Settings.Exit += () => ExitRequested?.Invoke();

        OpenSettingsCommand = new AsyncCommand(() =>
        {
            // The removal plan is built on open rather than on construction: it reads the SCM,
            // and a window that never opens Settings should never pay for that.
            Settings.PrepareRemoval();
            Settings.RefreshFacts();
            ShowSettings = true;
            return Task.CompletedTask;
        });

        CloseSettingsCommand = new AsyncCommand(() =>
        {
            ShowSettings = false;
            return Task.CompletedTask;
        });

        Strings.LanguageChanged += OnLanguageChanged;
        SyncNavigation();
    }

    /// <summary>
    /// Rewrites the window in the new language, without reloading anything.
    ///
    /// Nothing here goes back to the machine. Every string on screen is either a binding
    /// through the string table, which re-reads itself, or a computed property over data the
    /// window already has, which only needs telling to ask again. Re-running the filter is what
    /// rebuilds the section bands, whose text is the translated group name.
    /// </summary>
    private void OnLanguageChanged()
    {
        RefreshNavigationText();

        // The backend names itself, and that name is on screen, so it has to be re-read too.
        if (_backend is not null)
            ConnectionText = _backend.Description;

        foreach (var tweak in _allTweaks)
            tweak.RefreshText();

        // The journal rows are plain objects with no change notification of their own, so they
        // are rebuilt from the lines they already hold rather than told to re-read. No I/O:
        // the lines are in memory, and only the words wrapped around them change.
        RebuildJournal(Journal.Select(e => e.Line).ToList());

        foreach (var profile in Profiles)
            profile.RefreshText();

        foreach (var item in StartupItems)
            item.RefreshText();
        StartupBoot.RefreshText();
        ApplyStartupFilter();

        foreach (var group in UpdateGroups)
            group.RefreshText();

        foreach (var mode in UpdateModes)
            mode.RefreshText();

        Raise(nameof(UpdateSwitchesLabel));
        RaiseUpdateSettings();
        Nvidia.RefreshText();
        WindowsUpdates.RefreshText();
        SystemCheck.RefreshText();
        Security.RefreshText();
        Privacy.RefreshText();
        Network.RefreshText();
        Problems.RefreshText();
        Games.RefreshText();
        Storage.RefreshText();
        AppUpdates.RefreshText();
        AppInstall.RefreshText();
        WindowsApps.RefreshText();
        Welcome.RefreshText();

        foreach (var app in _allApps)
            app.RefreshText();

        ApplyFilter();

        if (_lastSummary is not null)
            Report(_lastSummary);

        Raise(nameof(OutstandingText));
        Raise(nameof(ActivityTitle));
        Raise(nameof(ActivityDetail));
        Raise(nameof(LastUpdatedText));
        Raise(nameof(UpdateTitle));
        Raise(nameof(UpdateDetail));
        RaiseVersionChip();
        Raise(nameof(SetupBannerTitle));
        Raise(nameof(SetupActionLabel));
        Raise(nameof(SelectedCategoryPromise));
        Raise(nameof(TargetNote));
        Raise(nameof(StartupSummary));
        Raise(nameof(UpdateSummary));
        Raise(nameof(AppsSummary));
        Raise(nameof(AppsBlurb));
        Raise(nameof(AppsBackupPath));
    }

    /// <summary>
    /// Raised when the app should close itself, which happens exactly once: after the user has
    /// removed it and clicked the button that says so.
    /// </summary>
    public event Action? ExitRequested;

    // ------------------------------------------------------------- collections

    public ObservableCollection<TweakItemViewModel> Tweaks { get; } = [];
    public ObservableCollection<string> Categories { get; } = [AllCategories];
    public ObservableCollection<JournalEntryViewModel> Journal { get; } = [];
    public ObservableCollection<ProfileViewModel> Profiles { get; } = [];

    /// <summary>Live checklist shown while the app sets itself up on first launch.</summary>
    public ObservableCollection<StartupStep> SetupSteps => _bootstrapper.Steps;

    // ---------------------------------------------------------------- commands

    public AsyncCommand RefreshCommand { get; }
    public AsyncCommand InstallUpdateCommand { get; }
    public AsyncCommand RevertAllCommand { get; }
    public AsyncCommand ApplyCommand { get; }
    public AsyncCommand RevertCommand { get; }
    public AsyncCommand DryRunCommand { get; }
    public AsyncCommand ApplyProfileCommand { get; }

    /// <summary>
    /// Opens or closes a profile card.
    ///
    /// A command rather than a click handler in the view, because the whole header strip is the
    /// hit target: a nine-pixel arrow is a fiddly thing to ask somebody to hit, and the card is
    /// the thing they are looking at.
    /// </summary>
    public AsyncCommand ToggleProfileCommand { get; }
    public AsyncCommand EnableServiceCommand { get; }
    public AsyncCommand OpenSettingsCommand { get; }
    public AsyncCommand CloseSettingsCommand { get; }

    /// <summary>Updates, and removing the app. See <see cref="SettingsViewModel"/>.</summary>
    public SettingsViewModel Settings { get; }

    /// <summary>The NVIDIA tab. See <see cref="DriverProfilesViewModel"/>.</summary>
    public DriverProfilesViewModel Nvidia { get; }

    /// <summary>The update list on the Windows Update tab. See <see cref="WindowsUpdatesViewModel"/>.</summary>
    public WindowsUpdatesViewModel WindowsUpdates { get; }

    /// <summary>The System check tab. See <see cref="SystemCheckViewModel"/>.</summary>
    public SystemCheckViewModel SystemCheck { get; }

    /// <summary>The Security page: the same kind of page, over <see cref="SecurityChecks"/>.</summary>
    public SystemCheckViewModel Security { get; }

    /// <summary>The Privacy page: who used the camera, microphone and location, and what Windows shares.</summary>
    public SystemCheckViewModel Privacy { get; }

    /// <summary>The Problems page: what went wrong while nobody was looking, from the watcher and the event log.</summary>
    public SystemCheckViewModel Problems { get; }

    /// <summary>One repair step through whichever backend has the rights for it.</summary>
    private Task<Nostos.Ipc.NetworkRepairResult> RepairNetworkAsync(string step, string? adapter)
        => _backend is { } backend && !_detached
            ? backend.RepairNetworkAsync(step, adapter, _shutdown.Token)
            : Task.FromResult(new Nostos.Ipc.NetworkRepairResult(step, false, "not connected to the background service"));

    /// <summary>A problem's button that sends the reader to the page that deals with it.</summary>
    private void OpenPage(string page)
        => SelectedTab = page switch
        {
            ProblemChecks.Pages.Cleanup => CleanupTab,
            ProblemChecks.Pages.Check => SystemCheckTab,
            ProblemChecks.Pages.Startup => StartupTab,
            ProblemChecks.Pages.Updates => UpdatesTab,
            ProblemChecks.Pages.Network => NetworkTab,
            _ => SelectedTab,
        };

    /// <summary>The Network page: the line measured, and Windows' TCP and DNS settings judged against it.</summary>
    public SystemCheckViewModel Network { get; }

    /// <summary>Facts with nothing in them, for a test that gave none.</summary>
    private sealed class EmptyFacts : ISystemFactsSource
    {
        public Task<SystemFacts> ReadAsync(CancellationToken cancel) => Task.FromResult(new SystemFacts());
    }

    /// <summary>
    /// Applies one tweak by id, for a check page's "Turn off": the same path as the Tweaks tab, so
    /// it is journalled and History can undo it.
    /// </summary>
    private Task ApplyTweakByIdAsync(string id)
        => Tweaks.FirstOrDefault(t => string.Equals(t.Id, id, StringComparison.Ordinal)) is { } tweak
            ? ApplyAsync(tweak)
            : Task.CompletedTask;

    /// <summary>The first page. See <see cref="WelcomeViewModel"/>.</summary>
    public WelcomeViewModel Welcome { get; }

    // Where each page is in the sidebar, for everything that sends the reader to one. A test holds
    // these to the order the pages have in MainWindow.axaml.
    public const int WelcomeTab = 0;
    public const int ProblemsTab = 1;
    public const int SystemCheckTab = 2;
    public const int TweaksTab = 3;
    public const int ProfilesTab = 4;
    public const int StartupTab = 5;
    public const int NetworkTab = 6;
    public const int SecurityTab = 7;
    public const int PrivacyTab = 8;
    public const int GamesTab = 9;
    public const int NvidiaTab = 10;
    public const int UpdatesTab = 11;
    public const int AppsTab = 12;
    public const int CleanupTab = 13;
    public const int HistoryTab = 14;

    /// <summary>The Games tab. See <see cref="GamesViewModel"/>.</summary>
    public GamesViewModel Games { get; }

    /// <summary>Opens a game's NVIDIA driver profile on the NVIDIA tab.</summary>
    public async Task ShowNvidiaProfileAsync(string profile)
    {
        SelectedTab = NvidiaTab;
        await Nvidia.ShowProfileAsync(profile).ConfigureAwait(true);
    }

    /// <summary>Bound to the tab strip's SelectedIndex, so a check's button can move to the Tweaks tab.</summary>
    public int SelectedTab
    {
        get;
        set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(CanGoToActivity));
                SyncNavigation();
            }
        }
    }

    /// <summary>
    /// Shows one tweak on the Tweaks tab: every category, searched by its id, selected. What a
    /// check's "Show on the Tweaks tab" does, so the change is made where it is journalled and
    /// can be undone, rather than by the check page reaching into the registry itself.
    /// </summary>
    public void ShowTweak(string id)
    {
        SelectedCategory = AllCategories;
        SearchText = id;
        SelectedTweak = Tweaks.FirstOrDefault(t => string.Equals(t.Id, id, StringComparison.Ordinal));
        SelectedTab = TweaksTab;
    }

    /// <summary>True while the settings panel is covering the window.</summary>
    public bool ShowSettings
    {
        get;
        private set => SetField(ref field, value);
    }

    // -------------------------------------------------------------- properties

    public string ConnectionText
    {
        get => _connectionText;
        private set => SetField(ref _connectionText, value);
    }

    /// <summary>Why the app fell back to the in-process engine, if it did.</summary>
    public string? ConnectionDetail
    {
        get => _connectionDetail;
        private set
        {
            if (SetField(ref _connectionDetail, value))
                Raise(nameof(HasConnectionDetail));
        }
    }

    public bool HasConnectionDetail => !string.IsNullOrEmpty(_connectionDetail);

    public bool IsServiceMode
    {
        get => _isServiceMode;
        private set => SetField(ref _isServiceMode, value);
    }

    public bool CanApplyMachineScope
    {
        get => _canApplyMachineScope;
        private set
        {
            if (SetField(ref _canApplyMachineScope, value))
            {
                Raise(nameof(ShowElevationWarning));
                Raise(nameof(ShowSetupBanner));

                // Pushed down to the rows rather than left for each to ask, because a row is
                // built from what came over the pipe and has no way to know where that pipe
                // goes. Without this the banner said machine-wide changes were unavailable
                // while thirty rows underneath it went on offering to make them.
                foreach (var tweak in _allTweaks)
                    tweak.MachineScopeAvailable = value;

                foreach (var entry in StartupItems)
                    entry.MachineScopeAvailable = value;

                RaiseUpdateSettings();
            }
        }
    }

    public bool ShowElevationWarning => !_canApplyMachineScope || !_serviceReady;

    /// <summary>
    /// The banner also carries notices that have nothing to do with elevation -- an orphaned
    /// service registration, an enforced Smart App Control -- so it is shown for those too.
    /// </summary>
    public bool ShowSetupBanner => ShowElevationWarning || HasSetupNotice;

    public string SetupBannerTitle =>
        !_serviceReady ? Strings.Get("banner.service.missing")
        : _serviceNeedsRepair ? Strings.Get("banner.service.broken")
        : Strings.Get("banner.service.known");

    /// <summary>
    /// Only the missing-service case needs the standing explanation of what is lost, and only
    /// when installing the service is actually an option. In portable mode it is not, and the
    /// portable notice already says what the trade-off is.
    /// </summary>
    public bool ShowServiceExplanation => !_serviceReady && !IsPortableMode;

    /// <summary>True when this copy keeps its data beside the executable and installs nothing.</summary>
    public bool IsPortableMode => AppPaths.IsPortable;

    /// <summary>
    /// Whether to offer the setup button at all. Portable mode has nothing to enable: there is
    /// no service executable to install, and installing one would contradict the mode.
    /// </summary>
    public bool CanOfferServiceSetup => !IsPortableMode;

    /// <summary>Repairing an existing registration is a different act from enabling a new one.</summary>
    public string SetupActionLabel =>
        _serviceReady ? Strings.Get("banner.service.repair") : Strings.Get("banner.service.enable");

    /// <summary>True when the service works now but will not survive a restart.</summary>
    public bool ServiceNeedsRepair
    {
        get => _serviceNeedsRepair;
        private set
        {
            if (!SetField(ref _serviceNeedsRepair, value))
                return;

            Raise(nameof(SetupBannerTitle));
            EnableServiceCommand.RaiseCanExecuteChanged();
        }
    }

    /// <summary>True while the startup checklist is running, which the window shows as an overlay.</summary>
    public bool IsSettingUp
    {
        get => _isSettingUp;
        private set => SetField(ref _isSettingUp, value);
    }

    /// <summary>True when the privileged service is installed, running and reachable.</summary>
    public bool ServiceReady
    {
        get => _serviceReady;
        private set
        {
            if (!SetField(ref _serviceReady, value))
                return;

            Raise(nameof(ShowElevationWarning));
            Raise(nameof(ShowSetupBanner));
            Raise(nameof(SetupBannerTitle));
            Raise(nameof(ShowServiceExplanation));
            Raise(nameof(SetupActionLabel));
            EnableServiceCommand.RaiseCanExecuteChanged();
        }
    }

    /// <summary>What the setup could not do, phrased for a human. Null when everything worked.</summary>
    public string? SetupNotice
    {
        get => _setupNotice;
        private set
        {
            if (SetField(ref _setupNotice, value))
            {
                Raise(nameof(HasSetupNotice));
                Raise(nameof(ShowSetupBanner));
            }
        }
    }

    public bool HasSetupNotice => !string.IsNullOrEmpty(_setupNotice);

    public bool IsBusy
    {
        get => _isBusy;
        private set
        {
            if (!SetField(ref _isBusy, value))
                return;

            Raise(nameof(IsWorking));
            RaiseActivityProgress();
            Raise(nameof(CanUseUpdateMode));
            RefreshCommand.RaiseCanExecuteChanged();
            RevertAllCommand.RaiseCanExecuteChanged();
            EnableServiceCommand.RaiseCanExecuteChanged();
        }
    }

    /// <summary>
    /// What is happening right now, or null when nothing is.
    ///
    /// Separate from <see cref="StatusMessage"/>, which is the result of the *last* thing.
    /// Collapsing the two meant the outcome of an apply was overwritten by "workingâ€¦" the next
    /// time anything ran, and there was nowhere to say what the spinner was spinning for.
    /// </summary>
    public string? BusyText => _activity.Caption;

    /// <summary>
    /// Whether the activity panel should be showing progress rather than the last result.
    ///
    /// Deliberately not "is an operation running". Work that finishes in a few milliseconds
    /// never sets this, because a spinner that appears and vanishes inside two frames reads as
    /// a glitch. <see cref="ActivityTracker"/> owns that decision.
    /// </summary>
    public bool IsWorking => _activity.IsVisible;

    /// <summary>The panel's bar fills when the work can say how far it has got, and only says "working" when not.</summary>
    public bool ActivityIndeterminate => IsWorking && _activity.Fraction is null;

    public double ActivityFraction => _activity.Fraction ?? 0;

    public bool HasActivityPercent => IsWorking && _activity.Fraction is not null;

    public string ActivityPercentText => _activity.Fraction is { } f
        ? f.ToString("P0", System.Globalization.CultureInfo.CurrentCulture)
        : "";

    /// <summary>Offered while the work runs on a page other than the one on screen.</summary>
    public bool CanGoToActivity => IsWorking && _activity.Page is { } page && page != SelectedTab;

    public AsyncCommand GoToActivityCommand { get; }

    private void RaiseActivityProgress()
    {
        Raise(nameof(ActivityIndeterminate));
        Raise(nameof(ActivityFraction));
        Raise(nameof(HasActivityPercent));
        Raise(nameof(ActivityPercentText));
        Raise(nameof(CanGoToActivity));
    }

    /// <summary>The activity panel's headline: what is happening, or what last happened.</summary>
    public string ActivityTitle => _activity.IsVisible
        ? _activity.Caption ?? Strings.Get("activity.working")
        : string.IsNullOrWhiteSpace(StatusMessage) ? Strings.Get("activity.ready") : StatusMessage;

    /// <summary>
    /// The activity panel's second line: what the headline means, or what to do next.
    ///
    /// Falls back to the standing summary of the machine when the last operation had nothing
    /// more to add, so the line is never empty and never stale.
    /// </summary>
    public string ActivityDetail
    {
        get
        {
            if (_activity.IsVisible)
            {
                // What it is doing now, and whether anything else is running alongside.
                var step = _activity.Step
                           ?? Strings.Get(_activity.Page is null ? "activity.saved.first" : "activity.working.detail");
                return _activity.Others > 0 ? $"{step}  ·  {Strings.Format("activity.others", _activity.Others)}" : step;
            }

            if (!string.IsNullOrWhiteSpace(StatusDetail))
                return StatusDetail;

            return OutstandingCount == 0
                ? Strings.Get("activity.changes.none")
                : OutstandingCount == 1
                    ? Strings.Get("activity.changes.one")
                    : Strings.Format("activity.changes.many", OutstandingCount);
        }
    }

    /// <summary>Explanation for the last result, or null when there is nothing to add.</summary>
    public string? StatusDetail
    {
        get;
        private set => SetField(ref field, value);
    }

    /// <summary>True once the background refresh loop is running.</summary>
    public bool IsLive
    {
        get => _isLive;
        private set => SetField(ref _isLive, value);
    }

    /// <summary>
    /// How stale the displayed state is, in words. Shown next to the live indicator so that
    /// "nothing is outdated" is something the user can check rather than something we assert.
    /// </summary>
    public string LastUpdatedText
    {
        get
        {
            if (_lastUpdatedUtc is not { } at)
                return Strings.Get("activity.updated.never");

            var age = DateTimeOffset.UtcNow - at;
            return age.TotalSeconds switch
            {
                < 3 => Strings.Get("activity.updated.live"),
                < 60 => Strings.Format("activity.updated.seconds", (int)age.TotalSeconds),
                < 3600 => Strings.Format("activity.updated.minutes", (int)age.TotalMinutes),
                _ => Strings.Get("activity.updated.stale"),
            };
        }
    }

    public string StatusMessage
    {
        get => _statusMessage;
        private set => SetField(ref _statusMessage, value);
    }

    public bool StatusIsError
    {
        get => _statusIsError;
        private set => SetField(ref _statusIsError, value);
    }

    public string? SearchText
    {
        get => _searchText;
        set
        {
            if (SetField(ref _searchText, value))
                ApplyFilter();
        }
    }

    public string SelectedCategory
    {
        get => _selectedCategory;
        // Coalesce null: the bound ListBox reports a null selection whenever its items are
        // rebuilt, and a null category would filter every row out of the catalog.
        set
        {
            var effective = value ?? AllCategories;

            if (SetField(ref _selectedCategory, effective))
            {
                Raise(nameof(SelectedCategoryPromise));
                ApplyFilter();
            }
            else if (value is null)
            {
                // The value did not change, so SetField raised nothing -- but the control that
                // sent the null still shows no selection. Push the coalesced value back to it.
                Raise();
            }
        }
    }

    /// <summary>
    /// What the selected category claims about the tweaks inside it, or null for "all".
    ///
    /// Shown under the filter list so the heading is not left to carry the meaning on its own:
    /// "FPS" is a promise, and the user is entitled to see it spelled out before deciding that
    /// six rows under it are worth applying.
    /// </summary>
    public string? SelectedCategoryPromise => CatalogFilter.PromiseOf(_selectedCategory);

    public TweakItemViewModel? SelectedTweak
    {
        get => _selectedTweak;
        set
        {
            if (!SetField(ref _selectedTweak, value))
                return;

            Raise(nameof(HasSelection));
            Raise(nameof(NeedsTargetProcess));
            Raise(nameof(TargetNote));

            // Filled the moment a process-scoped row is selected, so the picker is populated by
            // the time the reader looks at it. Refreshed then rather than once at startup
            // because the interesting process is usually one they started after opening this.
            if (NeedsTargetProcess)
                RefreshProcesses();
        }
    }

    public bool HasSelection => _selectedTweak is not null;

    // ------------------------------------------------- the target of a process-scoped tweak

    /// <summary>
    /// True when the selected tweak acts on one running process and therefore needs to be told
    /// which.
    ///
    /// Two tweaks in the catalog are like this. process.game-tuning was unusable from the window
    /// for as long as the window had no way to say: it reported itself not applicable with "no
    /// target process specified", which is true and useless, and the only way to use it at all
    /// was `nos apply process.game-tuning --pid`. process.persistent-priority needs the same
    /// answer for a different reason -- it wants the executable's name, not the process -- and
    /// picking a running copy of the game is the least error-prone way to spell it.
    /// </summary>
    public bool NeedsTargetProcess => _selectedTweak?.NeedsTarget == true;

    public ObservableCollection<RunningProcess> Processes { get; } = [];

    /// <summary>
    /// What the picker says the chosen program is for, which is not the same sentence for
    /// both tweaks that show one.
    ///
    /// A process-scoped tweak acts on that one process and dies with it. A machine-scoped
    /// one is only using the process to spell an executable's name, and what it writes
    /// outlives it -- telling somebody it "is undone when that process exits" would be the
    /// opposite of true.
    /// </summary>
    public string TargetNote => Strings.Get(_selectedTweak?.Scope == TweakScope.Process
        ? "tweaks.target.note"
        : "tweaks.target.note.persistent");

    /// <summary>
    /// The process the next apply will act on, or null while nothing is chosen.
    ///
    /// Setting it re-reads the tweak against that process, which is what moves the row out of
    /// "not applicable": applicability for this one is not a fact about the machine, it is a
    /// fact about whether the question has been answered yet.
    /// </summary>
    public RunningProcess? SelectedProcess
    {
        get => _selectedProcess;
        set
        {
            if (!SetField(ref _selectedProcess, value))
                return;

            ApplyCommand.RaiseCanExecuteChanged();
            DryRunCommand.RaiseCanExecuteChanged();

            if (_selectedTweak is { } tweak && value is not null)
                _ = RefreshTweakAsync(tweak);
        }
    }

    public AsyncCommand RefreshProcessesCommand { get; }

    // ------------------------------------------------------------------- startup

    /// <summary>
    /// Everything that runs when you sign in.
    ///
    /// Read in-process rather than over the pipe: it needs no privilege, so a round trip to be
    /// told what a plain registry read would have said is latency for nothing -- and it means
    /// the tab works before the service is installed. Only switching an entry goes through the
    /// backend, and only machine-wide ones actually leave this process.
    /// </summary>
    public ObservableCollection<StartupItemViewModel> StartupItems { get; } = [];

    /// <summary>
    /// Everything this program can do about Windows Update, on one page.
    ///
    /// Drawn from the "windows-update" tag rather than a category, because these tweaks are
    /// deliberately spread across three of them: stopping a driver swap is Crashes and Freezes,
    /// a restart toast is Interruptions, and a background download competing with the game for
    /// the link is Ping. A category is a claim about what a tweak does for the player, and
    /// "which part of Windows it writes to" is not one -- so the categories stay as they are
    /// and this tab is a second way in, for a reader who arrived thinking "Windows Update"
    /// rather than thinking "ping".
    ///
    /// The same view models as the Tweaks tab, not copies: a row switched here is the same
    /// object that is already on screen there, so the two can never disagree.
    /// </summary>
    public ObservableCollection<TweakItemViewModel> UpdateTweaks { get; } = [];

    /// <summary>
    /// The same rows as the page shows them: what suits nearly everybody first, what is a matter of
    /// taste next, and what can do harm folded away. See <see cref="UpdateSettingViewModel"/>.
    /// </summary>
    public IReadOnlyList<UpdateSettingGroup> UpdateGroups { get; } =
        [.. Enum.GetValues<UpdateSettingLevel>().Select(level => new UpdateSettingGroup(level))];

    public AsyncCommand ToggleUpdateDetailsCommand { get; }
    public AsyncCommand FoldUpdateGroupCommand { get; }
    public AsyncCommand ShowUpdateTweakCommand { get; }

    /// <summary>The cards: Windows' own way, the recommended way, and the monthly security updates with little else.</summary>
    public IReadOnlyList<UpdateModeViewModel> UpdateModes { get; } =
        [.. Enum.GetValues<UpdateMode>().Select(mode => new UpdateModeViewModel(mode))];

    /// <summary>Sets the page to one of the cards, given as the parameter.</summary>
    public AsyncCommand UseUpdateModeCommand { get; }

    public AsyncCommand ShowUpdateSwitchesCommand { get; }

    /// <summary>
    /// What the cards cannot show: that the PC matches none of them, or that switches no card
    /// covers are on as well. Empty when the marked card is the whole answer.
    /// </summary>
    public string UpdateModeNote
    {
        get
        {
            if (UpdateTweaks.Count == 0)
                return "";

            if (!UpdateModes.Any(m => m.IsCurrent))
                return Strings.Get("updates.mode.custom");

            var extra = UpdateTweaks.Count(t =>
                t.ShowsAsApplied && UpdateModeViewModel.Wants(UpdateMode.Recommended, t.Id) is null);
            return extra > 0 ? Strings.Format("updates.mode.extra", extra) : "";
        }
    }

    public bool HasUpdateModeNote => UpdateModeNote.Length > 0;

    /// <summary>The single switches, folded away until somebody wants to choose for themselves.</summary>
    public bool ShowUpdateSwitches
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(UpdateSwitchesLabel));
        }
    }

    public string UpdateSwitchesLabel => Strings.Get(ShowUpdateSwitches ? "updates.fold.hide" : "updates.switches.show");

    public bool CanUseUpdateMode => !UpdatesNeedAdmin && !IsBusy;

    /// <summary>
    /// Said once above the list. Every switch on the page needs the same rights, so a note on each
    /// row was the same sentence ten times over.
    /// </summary>
    public bool UpdatesNeedAdmin => UpdateTweaks.Any(t => t.NeedsAdmin);

    public string UpdatesAdminNote => Strings.Get("updates.needsadmin");

    /// <summary>
    /// Turns on what the mode has on and undoes what it has off, touching nothing already right.
    ///
    /// Undoing needs the value from before, and Nostos only has that for what it turned on itself.
    /// A switch something else turned on therefore stays on, and the summary says so: the card the
    /// reader pressed will not be the one marked, and that needs a reason next to it.
    /// </summary>
    private async Task UseUpdateModeAsync(UpdateModeViewModel? card)
    {
        if (card is null || !card.IsAvailable || _backend is null || !CanUseUpdateMode)
            return;

        IsBusy = true;
        var activity = _activity.Begin(Strings.Format("activity.applying", card.Title));
        try
        {
            var results = new List<ChangeResult>();
            foreach (var tweak in UpdateTweaks.Where(t => t.IsApplicable).ToList())
            {
                if (UpdateModeViewModel.Wants(card.Mode, tweak.Id) is not { } wanted
                    || wanted == tweak.IsApplied)
                {
                    continue;
                }

                results.AddRange(wanted
                    ? await _backend.ApplyAsync(tweak.Id, tweak.SelectedOptions, ct: _shutdown.Token)
                    : await _backend.RevertAsync(tweak.Id, _shutdown.Token));
            }

            var kept = results.Count(r => r.Outcome == Outcome.NothingToRevert);
            var failed = results.Any(r => r.Outcome is Outcome.Failed or Outcome.RolledBack or Outcome.Unverified);
            Report(() => kept > 0 && !failed
                ? new ChangeSummary(
                    Strings.Format("updates.mode.kept", kept), Strings.Get("updates.mode.kept.detail"), IsProblem: false)
                : ChangeSummary.ForMany(results, card.Title));

            await ReloadAsync();
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    private void RaiseUpdateSettings()
    {
        Raise(nameof(UpdateSummary));

        // One card at most: the first that fits, where too little applies here to tell them apart.
        var found = false;
        foreach (var mode in UpdateModes)
        {
            mode.Update(UpdateTweaks, found);
            found |= mode.IsCurrent;
        }

        Raise(nameof(UpdateModeNote));
        Raise(nameof(HasUpdateModeNote));
        Raise(nameof(CanUseUpdateMode));
        Raise(nameof(UpdatesNeedAdmin));
        Raise(nameof(UpdatesAdminNote));
    }

    /// <summary>The tag that puts a tweak on the Windows Update tab.</summary>
    public const string UpdateTag = "windows-update";

    /// <summary>How many of them are on, for the chip above the list.</summary>
    public string UpdateSummary => Strings.Format(
        "updates.summary", UpdateTweaks.Count(t => t.ShowsAsApplied), UpdateTweaks.Count);

    /// <summary>
    /// Switch one tweak the way the Startup tab switches a program: on if it is off, off if it
    /// is on. The Tweaks tab keeps Apply, Dry run and Revert as separate buttons, because that
    /// is a page for reading a tweak before deciding. This is a page for deciding.
    /// </summary>
    public AsyncCommand ToggleTweakCommand { get; }

    public AsyncCommand ToggleStartupCommand { get; }

    public AsyncCommand RefreshStartupCommand { get; }

    // ------------------------------------------------------------------ installed programs

    /// <summary>
    /// Everything installed on this machine, from every source that can be enumerated.
    ///
    /// Read in-process rather than over the pipe, the same as the startup list and for the same
    /// reason: enumerating needs no privilege, so a round trip to be told what a registry read
    /// would have said is latency for nothing, and the tab works before the service exists.
    /// Only the removal goes through a backend.
    /// </summary>
    public ObservableCollection<AppItemViewModel> Apps { get; } = [];

    private readonly List<AppItemViewModel> _allApps = [];

    public AsyncCommand RemoveAppCommand { get; }

    public AsyncCommand CancelRemoveCommand { get; }

    /// <summary>Opens or closes the panel explaining why a row is in the list.</summary>
    public AsyncCommand ToggleDetailsCommand { get; }

    /// <summary>Removes a registration that outlived its program, and what it left behind.</summary>
    public AsyncCommand ForgetAppCommand { get; }

    /// <summary>Removes one thing an entry owns: a folder, a key, or the entry itself.</summary>
    public AsyncCommand RemoveItemCommand { get; }

    /// <summary>Measures the places that can be emptied.</summary>
    public AsyncCommand ScanCleanupCommand { get; }

    /// <summary>Empties one of them.</summary>
    public AsyncCommand CleanItemCommand { get; }

    /// <summary>Empties every one that has anything in it.</summary>
    public AsyncCommand CleanAllCommand { get; }

    public AsyncCommand RefreshAppsCommand { get; }
    public AsyncCommand SortAppsByNameCommand { get; }
    public AsyncCommand SortAppsBySizeCommand { get; }
    public AsyncCommand ShowAppListCommand { get; }
    public AsyncCommand ShowStorageCommand { get; }
    public AsyncCommand ShowAppUpdatesCommand { get; }
    public AsyncCommand ShowAppInstallCommand { get; }
    public AsyncCommand ShowWindowsAppsCommand { get; }

    /// <summary>The Windows apps view of the Apps page. See <see cref="WindowsAppsViewModel"/>.</summary>
    public WindowsAppsViewModel WindowsApps { get; }

    /// <summary>Microsoft's own apps rather than the other views.</summary>
    public bool ShowWindowsApps
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            if (value)
            {
                ShowStorage = false;
                ShowAppUpdates = false;
                ShowAppInstall = false;
                WindowsApps.Load();
            }

            Raise(nameof(ShowAppList));
        }
    }

    /// <summary>The Install view of the Apps page. See <see cref="AppInstallViewModel"/>.</summary>
    public AppInstallViewModel AppInstall { get; }

    /// <summary>Install rather than the list, Storage or Updates.</summary>
    public bool ShowAppInstall
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            if (value)
            {
                ShowStorage = false;
                ShowAppUpdates = false;
                ShowWindowsApps = false;
                _ = AppInstall.LoadAsync();
            }

            Raise(nameof(ShowAppList));
        }
    }

    /// <summary>The Updates view of the Apps page. See <see cref="AppUpdatesViewModel"/>.</summary>
    public AppUpdatesViewModel AppUpdates { get; }

    /// <summary>Updates rather than the list or Storage.</summary>
    public bool ShowAppUpdates
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            if (value)
            {
                ShowStorage = false;
                ShowAppInstall = false;
                ShowWindowsApps = false;
            }

            Raise(nameof(ShowAppList));
        }
    }

    /// <summary>The Storage view of the Apps page.</summary>
    public StorageViewModel Storage { get; }

    private bool _storageWanted = true;

    /// <summary>Storage rather than the list. Measured the first time it is shown, and after a refresh.</summary>
    public bool ShowStorage
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;

            if (value)
            {
                ShowAppUpdates = false;
                ShowAppInstall = false;
                ShowWindowsApps = false;
            }

            Raise(nameof(ShowAppList));
            if (value && _storageWanted)
                LoadStorage();
        }
    }

    public bool ShowAppList => !ShowStorage && !ShowAppUpdates && !ShowAppInstall && !ShowWindowsApps;

    /// <summary>The last measuring of the Storage view, for a test to wait on.</summary>
    public Task StorageLoaded { get; private set; } = Task.CompletedTask;

    private void LoadStorage()
    {
        _storageWanted = false;
        StorageLoaded = Storage.LoadAsync();
    }

    /// <summary>
    /// Writes an update into History, as removing a program does. Tried a few times, because the
    /// service may be writing to the same file at that moment.
    /// </summary>
    private static async Task RecordAppUpdateAsync(AppUpdateRow row, Win32Apps.AppUpdateResult result)
    {
        var journal = new Core.Journal.JsonlJournal(AppPaths.JournalPath);
        for (var attempt = 0; ; attempt++)
        {
            try
            {
                await Core.Journal.AppUpdateJournal.RecordAsync(
                    journal, row.Id, row.Name, row.ToVersion, result.Succeeded,
                    result.Succeeded ? null : row.FailureText).ConfigureAwait(false);
                return;
            }
            catch (IOException) when (attempt < 4)
            {
                await Task.Delay(150).ConfigureAwait(false);
            }
        }
    }

    private static async Task RecordWindowsAppAsync(WindowsAppRow row, bool removed, bool succeeded)
    {
        var journal = new Core.Journal.JsonlJournal(AppPaths.JournalPath);
        for (var attempt = 0; ; attempt++)
        {
            try
            {
                await Core.Journal.AppUpdateJournal.RecordAsync(
                    journal, row.Info.Package, row.Name, "", succeeded, succeeded ? null : row.Problem,
                    origin: removed ? Core.Journal.AppUpdateJournal.RemovedOrigin : Core.Journal.AppUpdateJournal.RestoredOrigin)
                    .ConfigureAwait(false);
                return;
            }
            catch (IOException) when (attempt < 4)
            {
                await Task.Delay(150).ConfigureAwait(false);
            }
        }
    }

    private static async Task RecordAppInstallAsync(InstallRow row, bool succeeded)
    {
        var journal = new Core.Journal.JsonlJournal(AppPaths.JournalPath);
        for (var attempt = 0; ; attempt++)
        {
            try
            {
                await Core.Journal.AppUpdateJournal.RecordAsync(
                    journal, row.Id, row.Name, "", succeeded, succeeded ? null : row.FailureText, installed: true).ConfigureAwait(false);
                return;
            }
            catch (IOException) when (attempt < 4)
            {
                await Task.Delay(150).ConfigureAwait(false);
            }
        }
    }

    /// <summary>From the map to the list, at one program.</summary>
    private void ShowAppInList(AppItemViewModel app)
    {
        AppsBySize = true;
        AppSearch = app.Name;
        ShowStorage = false;
    }

    private string _appSearch = "";
    private bool _appsActive;
    private bool _appsBySize;
    private bool _measureWanted = true;
    private CancellationTokenSource? _measuring;

    /// <summary>
    /// Bound to the Apps tab's IsSelected. The folders are measured the first time the tab is
    /// shown, and again after a refresh while it is showing: walking every program's folder is
    /// disk work, and nobody who never opens the tab should pay for it.
    /// </summary>
    public bool AppsActive
    {
        get => _appsActive;
        set
        {
            if (SetField(ref _appsActive, value) && value && _measureWanted)
                MeasureApps();
        }
    }

    /// <summary>Largest first rather than A to Z. The question "what is taking my space" sorted for.</summary>
    public bool AppsBySize
    {
        get => _appsBySize;
        set
        {
            if (SetField(ref _appsBySize, value))
            {
                Raise(nameof(AppsByName));
                ApplyAppFilter();
            }
        }
    }

    public bool AppsByName => !_appsBySize;

    /// <summary>The last folder walk, for a test to wait on.</summary>
    public Task AppsMeasured { get; private set; } = Task.CompletedTask;

    /// <summary>
    /// Filters the list as you type.
    ///
    /// A hundred-odd rows is more than anybody scrolls, and the question people arrive with is
    /// almost always about one program they can already name.
    /// </summary>
    public string AppSearch
    {
        get => _appSearch;
        set
        {
            if (SetField(ref _appSearch, value ?? ""))
                ApplyAppFilter();
        }
    }

    public string AppsSummary => AppsTotalBytes is > 0 and var total
        ? Strings.Format("apps.summary.size", Apps.Count, _allApps.Count, AppItemViewModel.Format(total))
        : Strings.Format("apps.summary", Apps.Count, _allApps.Count);

    /// <summary>
    /// What the rows showing add up to. Two registrations of one folder count it once, and a
    /// row without a measured folder counts its installer's estimate.
    /// </summary>
    public long AppsTotalBytes => Apps
        .DistinctBy(a => a.IsMeasured && a.Location is { } location ? location.Path : "id:" + a.Id,
            StringComparer.OrdinalIgnoreCase)
        .Sum(a => Math.Max(0, a.SizeBytes));

    /// <summary>The line under the heading. Carries the total, so the count is stated once.</summary>
    public string AppsBlurb => Strings.Format("apps.blurb", _allApps.Count);

    /// <summary>
    /// Where the registry backups a sweep writes are kept.
    ///
    /// On the page rather than only in the documentation. "Registry keys are exported before they
    /// are removed" is a promise, and a promise about a file is worth much less if the reader
    /// cannot see where the file went.
    /// </summary>
    public string AppsBackupPath => Strings.Format("apps.backups", Win32Apps.AppRemoval.BackupDirectory);

    /// <summary>
    /// Re-reads what is installed, including the icons, off the UI thread.
    ///
    /// The registry walk always went to the pool. The rows did not, and the rows are where the
    /// cost is: each one extracts the program's icon, and a hundred of those measured 81ms of a
    /// window that could not repaint. They are built on the pool now and handed over here.
    ///
    /// <para>What must stay on the UI thread is the handover itself. Filling the bound
    /// collection from a worker crashed the window with "Collection was modified; enumeration
    /// operation may not execute", thrown from inside Avalonia's own item generator as it
    /// walked the list being rebuilt underneath it. So the pool builds a plain list and this
    /// method, back on the UI thread, is the only thing that touches what is bound.</para>
    /// </summary>
    /// <param name="announce">False during startup, which says "Reading your PC" for all of it.</param>
    private async Task ReloadAppsAsync(bool announce = true)
    {
        await using var reading = announce
            ? _activity.Begin(Strings.Get("apps.activity.reading"), page: AppsTab, holdsRefresh: false)
            : default(ActivityTracker.Scope?);
        var read = await Task.Run(
            () => Win32Apps.InstalledApps.List()
                .Select(app => (App: app, Icon: AppItemViewModel.ReadIcon(app), Location: Win32Apps.AppFolder.Locate(app)))
                .ToList(),
            _shutdown.Token).ConfigureAwait(true);

        _allApps.Clear();
        _allApps.AddRange(read.Select(r => new AppItemViewModel(r.App, RemoveAppAsync, r.Icon, r.Location)));

        ApplyAppFilter();

        _measureWanted = true;
        if (_appsActive)
            MeasureApps();

        _storageWanted = true;
        if (ShowStorage)
            LoadStorage();
    }

    /// <summary>
    /// Measures every listed program's folder, one at a time, on a background thread, filling
    /// each row in as its number arrives.
    ///
    /// One at a time because these are mostly on the same disk, and several walks at once on a
    /// hard drive are slower than the same walks in a row. A folder two registrations share is
    /// walked once. A program's folder that holds other programs' folders -- Steam and its games
    /// -- is measured without them, since each of those is its own row.
    /// </summary>
    private void MeasureApps()
    {
        _measureWanted = false;
        _measuring?.Cancel();
        var cancel = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token);
        _measuring = cancel;

        var rows = _allApps.Where(a => a.HasLocation).ToList();
        var folders = rows.Select(a => a.Location!.Path).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        foreach (var row in rows)
            row.BeginMeasuring();

        // Shown in the panel with a count, because on a full disk this is minutes of work.
        var measuring = _activity.Begin(Strings.Get("apps.activity.measuring"), page: AppsTab, holdsRefresh: false);
        var measured = 0;

        AppsMeasured = Task.Factory.StartNew(() =>
        {
            var done = new Dictionary<string, Win32Apps.FolderSize>(StringComparer.OrdinalIgnoreCase);

            foreach (var row in rows)
            {
                if (cancel.IsCancellationRequested)
                    return;

                var path = row.Location!.Path;
                if (!done.TryGetValue(path, out var size))
                {
                    var inside = folders
                        .Where(f => f.Length > path.Length + 1
                                    && f.StartsWith(path + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                        .ToList();

                    try
                    {
                        size = Win32Apps.AppFolder.Measure(path, cancel.Token, inside);
                    }
                    catch (OperationCanceledException)
                    {
                        return;
                    }

                    done[path] = size;
                }

                // Set from here rather than posted: the row's notifications are marshalled to
                // the UI thread by Raise already, and only the list itself has to be touched there.
                row.SetMeasured(size);
                Raise(nameof(AppsSummary));

                var count = ++measured;
                OnUi(() => measuring.Report(count, rows.Count, Strings.Format("apps.activity.measuring.step", count, rows.Count, row.Name)));
            }

            OnUi(() =>
            {
                _ = measuring.DisposeAsync();
                // Re-sorted once at the end rather than as each number lands, so the list does
                // not reshuffle under somebody reading it.
                if (!cancel.IsCancellationRequested && _appsBySize)
                    ApplyAppFilter();
            });
        }, cancel.Token, TaskCreationOptions.LongRunning, TaskScheduler.Default);
    }

    private static void OnUi(Action action)
    {
        if (Avalonia.Threading.Dispatcher.UIThread.CheckAccess())
            action();
        else
            Avalonia.Threading.Dispatcher.UIThread.Post(action);
    }

    private void ApplyAppFilter()
    {
        Apps.Clear();

        var shown = _allApps.Where(a => Matches(a, _appSearch));
        if (_appsBySize)
            shown = shown.OrderByDescending(a => a.SizeBytes).ThenBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase);

        foreach (var app in shown)
            Apps.Add(app);

        Raise(nameof(AppsSummary));
        Raise(nameof(AppsBlurb));
    }

    private static bool Matches(AppItemViewModel app, string search)
    {
        if (string.IsNullOrWhiteSpace(search))
            return true;

        return app.Name.Contains(search, StringComparison.CurrentCultureIgnoreCase)
               || (app.App.Publisher?.Contains(search, StringComparison.CurrentCultureIgnoreCase) ?? false)
               || (app.Location?.Path.Contains(search, StringComparison.OrdinalIgnoreCase) ?? false);
    }

    /// <summary>
    /// Uninstalls one program, showing each stage on its row as it happens.
    ///
    /// The row is not removed from the list when it finishes. What the reader wants at that
    /// moment is the sentence saying what was swept up, and a row that vanished the instant the
    /// work completed would take the answer with it. The next refresh drops it.
    /// </summary>
    // ------------------------------------------------------------------ reclaiming space

    /// <summary>Every place that can be emptied, measured.</summary>
    public ObservableCollection<CleanupItemViewModel> Cleanup { get; } = [];

    private bool _scanningCleanup;
    private bool _cleanupWanted;

    /// <summary>
    /// Called when the Cleanup tab is first shown.
    ///
    /// Not simply the command, because of the order these can happen in. The tab can be on
    /// screen before <see cref="InitialiseAsync"/> has a backend -- at startup, or on a machine
    /// slow enough that the window is up before the service answers -- and a scan that ran then
    /// would find no backend, return quietly, and leave the tab reading "nothing to reclaim"
    /// over a machine with nine gigabytes in it. So the request is remembered and honoured when
    /// there is something to honour it with.
    /// </summary>
    public Task RequestCleanupAsync()
    {
        _cleanupWanted = true;
        return _backend is null ? Task.CompletedTask : ReloadCleanupAsync();
    }

    /// <summary>True while the machine is being measured.</summary>
    public bool IsScanningCleanup
    {
        get => _scanningCleanup;
        private set
        {
            if (SetField(ref _scanningCleanup, value))
            {
                Raise(nameof(CanClean));
                Raise(nameof(CanCleanAnything));
            }
        }
    }

    /// <summary>How much is there, across everything that can actually be emptied.</summary>
    public string CleanupSummary
    {
        get
        {
            var bytes = Cleanup.Where(c => c.CanClean).Sum(c => c.Bytes);

            return bytes > 0
                ? Strings.Format("clean.summary", AppItemViewModel.Format(bytes))
                : Strings.Get("clean.nothing");
        }
    }

    /// <summary>True when there is something the button could actually empty.</summary>
    public bool CanClean => !_scanningCleanup && Cleanup.Any(c => c.CanClean);

    /// <summary>
    /// Whether "Clean everything" is offered at all, which is the looser question.
    ///
    /// A page whose only remaining rows are the machine-wide ones has something to say, and a
    /// greyed-out button says none of it. Pressing it there marks those rows and states what
    /// would reach them, which is the answer somebody standing in front of that page wants.
    /// </summary>
    public bool CanCleanAnything => !_scanningCleanup
        && Cleanup.Any(c => c.CanClean || (c.NeedsAdmin && c.HasAnything));

    /// <summary>
    /// How much an elevated launch would additionally reach.
    ///
    /// Worth a line of its own above the list. The four machine-wide places are measured either
    /// way -- that was always deliberate -- but until this line existed the only place that
    /// measurement appeared was as four rows the headline total quietly disagreed with.
    /// </summary>
    public string CleanupAdminNote
    {
        get
        {
            var bytes = Cleanup.Where(c => c.NeedsAdmin).Sum(c => c.Bytes);

            return bytes > 0 ? AdminNeeded.More(AppItemViewModel.Format(bytes)) : "";
        }
    }

    public bool HasCleanupAdminNote => CleanupAdminNote.Length > 0;

    /// <summary>What this refuses to look at, and why, straight from the catalogue.</summary>
    public string CleanupNever => Strings.Format(
        "clean.never",
        string.Join(", ", Win32Cleanup.CleanupTargets.NeverTouched.Select(n => n.Path)));

    /// <summary>
    /// Measures everything.
    ///
    /// Done on demand rather than at startup: it walks several directory trees and adds up file
    /// sizes, and a tab nobody has opened has not earned that. The rows are built here and only
    /// mutated on the UI thread -- filling a bound collection from the thread pool is what
    /// crashed the Apps tab with "collection was modified" out of Avalonia's own item generator.
    /// </summary>
    private async Task ReloadCleanupAsync()
    {
        // One at a time. A scan is started by opening the tab as well as by the button, and on a
        // full Temp folder the second used to begin on top of the first and slow both down.
        if (_backend is null || IsScanningCleanup)
            return;

        IsScanningCleanup = true;
        await using var activity = _activity.Begin(Strings.Get("clean.activity.scan"), page: CleanupTab, holdsRefresh: false);
        try
        {
            var findings = await _backend.ScanCleanupAsync(_shutdown.Token).ConfigureAwait(true);
            var existing = Cleanup.ToDictionary(c => c.Id, StringComparer.OrdinalIgnoreCase);

            Cleanup.Clear();

            foreach (var finding in findings)
            {
                if (existing.TryGetValue(finding.Target.Id, out var row))
                {
                    row.Update(finding);
                    Cleanup.Add(row);
                }
                else
                {
                    Cleanup.Add(new CleanupItemViewModel(finding));
                }
            }

            Raise(nameof(CleanupSummary));
            Raise(nameof(CanClean));
            Raise(nameof(CanCleanAnything));
            Raise(nameof(CleanupAdminNote));
            Raise(nameof(HasCleanupAdminNote));
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException)
        {
            // A measurement that fails leaves the previous numbers, which are stale rather than
            // wrong. Nothing here has changed the machine.
        }
        finally
        {
            IsScanningCleanup = false;
        }
    }

    /// <summary>Empties one place and says what it got.</summary>
    private async Task CleanAsync(CleanupItemViewModel item, (int Index, int Total)? batch = null)
    {
        if (_backend is null)
            return;

        // Answered here rather than in the sweep. The backend would refuse this too, and would
        // be right to, but a refusal that arrives as a result reads as something having gone
        // wrong -- and nothing has: the machine is fine, this copy simply cannot reach that
        // folder. Saying so before the attempt is the difference between an error and an
        // instruction.
        if (item.NeedsAdmin)
        {
            item.State = CleanupRowState.NeedsAdmin;
            item.Detail = null;
            SetStatus(AdminNeeded.Status, isError: true);
            return;
        }

        if (!item.CanClean)
            return;

        item.State = CleanupRowState.Working;

        var activity = _activity.Begin(
            batch is { } of ? Strings.Format("clean.activity.of", item.Name, of.Index, of.Total) : Strings.Format("clean.activity", item.Name),
            page: CleanupTab);
        if (batch is { } counted)
            activity.Report(counted.Index - 1, counted.Total, null);

        // Each file as it goes, a few times a second: the line under the headline is then what
        // is being deleted, not a promise that something is.
        var lastShown = DateTime.MinValue;
        try
        {
            var result = await _backend
                .CleanAsync(item.Id, file =>
                {
                    if ((DateTime.UtcNow - lastShown).TotalMilliseconds >= 120)
                    {
                        lastShown = DateTime.UtcNow;
                        OnUi(() => activity.Step(Strings.Format("clean.activity.file", file)));
                    }

                    return Task.CompletedTask;
                }, _shutdown.Token)
                .ConfigureAwait(true);

            item.Describe(result);

            // Re-measured rather than assumed: the row now shows what is there, not what this
            // program believes it removed.
            item.Update(await Task.Run(
                () => Win32Cleanup.Cleanup.Measure(item.Target, Win32Cleanup.Cleanup.IsElevated),
                _shutdown.Token).ConfigureAwait(true));

            Raise(nameof(CleanupSummary));
            Raise(nameof(CanClean));
            Raise(nameof(CanCleanAnything));
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException)
        {
            item.State = CleanupRowState.Failed;
            item.Detail = e.Message;
        }
        finally
        {
            await activity.DisposeAsync();
        }
    }

    /// <summary>
    /// Empties everything that has something in it, one at a time.
    ///
    /// Sequentially on purpose. These are disk-bound and running them together would make the
    /// whole thing slower while making the progress meaningless, and a row at a time is what the
    /// window can honestly show.
    /// </summary>
    private async Task CleanEverythingAsync()
    {
        var items = Cleanup.Where(c => c.CanClean).ToList();
        for (var i = 0; i < items.Count; i++)
        {
            _shutdown.Token.ThrowIfCancellationRequested();
            await CleanAsync(items[i], (i + 1, items.Count)).ConfigureAwait(true);
        }

        // The rows this could not take are marked rather than passed over in silence. "Clean
        // everything listed" that leaves four rows sitting there at their full size has to
        // account for them, or it has broken its own promise in front of the reader.
        foreach (var item in Cleanup.Where(c => c.NeedsAdmin && c.HasAnything))
            item.State = CleanupRowState.NeedsAdmin;

        if (Cleanup.Any(c => c.NeedsAdmin && c.HasAnything))
            SetStatus(AdminNeeded.Status, isError: true);
    }

    /// <summary>
    /// Removes one thing an entry owns.
    ///
    /// The row and the path travel together because that pairing is what the removal is checked
    /// against: the backend rebuilds the list of what the program owns from the live machine and
    /// refuses a path that is not on it. A command that took a path alone would be a way to
    /// recycle anything on the machine.
    /// </summary>
    private async Task RemoveItemAsync(LeftoverRow row)
    {
        if (_backend is null)
            return;

        var app = row.Owner;

        // The panel read this off the machine when it was opened, so the answer is already on
        // the row. Attempting it anyway would export nothing, delete nothing, and come back
        // with reg.exe's own wording, which says access is denied without saying whose.
        if (row.NeedsAdmin)
        {
            app.State = RemovalRowState.Failed;
            app.Detail = AdminNeeded.Explain;
            return;
        }

        await app.RemoveItemAsync(row.Path, async (id, path) =>
        {
            var report = await _backend.RemoveItemAsync(id, path, null, _shutdown.Token).ConfigureAwait(true);

            // Both outcomes are stated on the row, and that is the whole point of this block.
            // The first version reported neither for the entry itself: it reloaded the tab, and
            // the tab's reload does not rebuild the installed list. So a successful removal and
            // a failed one produced exactly the same thing on screen -- nothing -- and the only
            // way to find out which had happened was to open regedit.
            if (report.Problems.Count > 0)
            {
                app.State = RemovalRowState.Failed;
                app.Detail = report.Problems[0];
                return false;
            }

            if (row.IsRegistration)
            {
                // Removing the registration takes the program out of Windows' own list, so the
                // row now describes something that is not there. Marked the way a finished
                // removal is marked rather than made to vanish: the sentence saying what
                // happened is what somebody pressed the button for, and a row that tidies itself
                // away takes the answer with it.
                app.State = RemovalRowState.Removed;
                app.Detail = Strings.Get("apps.details.entrygone");

                // For the History tab, which is where the line about it lands.
                await ReloadAsync().ConfigureAwait(true);
            }

            return true;
        }).ConfigureAwait(true);
    }

    /// <summary>
    /// Removes an entry that outlived its program, together with whatever was found under its
    /// name.
    ///
    /// Deliberately a separate command from Remove rather than a mode of it. The two make
    /// different claims: Remove says "uninstall this", and this says "the program is gone, take
    /// its entry away as well". A single button that quietly did whichever seemed to apply would
    /// be guessing on the reader's behalf about the one thing they are here to decide.
    /// </summary>
    private async Task ForgetAppAsync(AppItemViewModel app)
    {
        if (_backend is null)
            return;

        if (app.ForgetNeedsAdmin)
        {
            app.State = RemovalRowState.Failed;
            app.Detail = AdminNeeded.Explain;
            return;
        }

        app.Detail = null;
        app.State = RemovalRowState.Scanning;

        var activity = _activity.Begin(Strings.Format("apps.activity", app.Name));
        try
        {
            var report = await _backend.ForgetAppAsync(
                app.Id,
                progress =>
                {
                    app.State = AppItemViewModel.StateFor(progress.Stage, app.State);

                    if (progress.Stage == Win32Apps.RemovalStage.Sweeping)
                        app.Detail = progress.Detail;

                    return Task.CompletedTask;
                },
                _shutdown.Token).ConfigureAwait(true);

            Describe(app, report);
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException)
        {
            app.State = RemovalRowState.Failed;
            app.Detail = e.Message;
        }
        finally
        {
            await activity.DisposeAsync();
            await ReloadAsync();
        }
    }

    private async Task RemoveAppAsync(AppItemViewModel app)
    {
        if (_backend is null)
            return;

        app.Detail = null;
        app.State = RemovalRowState.Uninstalling;

        var activity = _activity.Begin(Strings.Format("apps.activity", app.Name));
        try
        {
            var report = await _backend.RemoveAppAsync(
                app.Id,
                progress =>
                {
                    app.State = AppItemViewModel.StateFor(progress.Stage, app.State);

                    if (progress.Stage == Win32Apps.RemovalStage.Sweeping)
                        app.Detail = progress.Detail;

                    return Task.CompletedTask;
                },
                _shutdown.Token).ConfigureAwait(true);

            Describe(app, report);
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException)
        {
            app.State = RemovalRowState.Failed;
            app.Detail = e.Message;
        }
        finally
        {
            await activity.DisposeAsync();
            await ReloadAsync();
        }
    }

    /// <summary>
    /// Turns a removal report into the sentence on the row.
    ///
    /// A removal that could not finish says so on the row rather than only in the status bar,
    /// because by the time somebody reads the status bar they have usually moved on to the next
    /// program in the list.
    /// </summary>
    private void Describe(AppItemViewModel app, Win32Apps.RemovalReport report)
    {
        if (report.Problems.Count > 0)
        {
            app.State = report.FoldersRecycled + report.KeysRemoved > 0
                ? RemovalRowState.Removed
                : RemovalRowState.Failed;

            app.Detail = report.Problems[0];
            SetStatus(Strings.Format("apps.failed", app.Name, report.Problems[0]), isError: true);
            return;
        }

        app.State = RemovalRowState.Removed;
        var done = report.FoldersRecycled + report.KeysRemoved == 0
            ? Strings.Get("apps.removed.clean")
            : Strings.Format(
                "apps.removed.swept",
                report.FoldersRecycled,
                report.KeysRemoved,
                AppItemViewModel.Format(report.BytesReclaimed));

        var kept = report.Left.FirstOrDefault(l => l.HoldsUserData);
        app.Detail = report.Kept > 0 && kept is not null
            ? Strings.Format("apps.removed.kept", done, report.Kept, kept.Path)
            : done;

        SetStatus(Strings.Format("apps.done", app.Name));
    }

    private string? _startupError;

    /// <summary>Why the last switch did not take, or null when nothing has gone wrong.</summary>
    public string? StartupError
    {
        get => _startupError;
        private set
        {
            if (SetField(ref _startupError, value))
                Raise(nameof(HasStartupError));
        }
    }

    public bool HasStartupError => _startupError is not null;

    /// <summary>How many of the listed entries actually run, for the line above the list.</summary>
    public string StartupSummary => Strings.Format(
        "startup.summary", StartupItems.Count(i => i.IsEnabled), StartupItems.Count);

    /// <summary>
    /// What starts with the PC first, then what does not, each by name. The question the page is
    /// opened with is "what is running", and the answer should not be scattered through the list.
    /// </summary>
    public static IEnumerable<T> StartupOrder<T>(IEnumerable<T> items, Func<T, StartupEntry> entry) => items
        .OrderByDescending(i => entry(i).IsEnabled)
        .ThenBy(i => entry(i).Name, StringComparer.CurrentCultureIgnoreCase)
        .ThenBy(i => entry(i).Id, StringComparer.OrdinalIgnoreCase);

    /// <summary>Moves a row that has just been switched to where it now belongs, leaving the rest alone.</summary>
    private void PlaceStartupItem(StartupItemViewModel item)
    {
        var from = StartupItems.IndexOf(item);
        var to = StartupOrder(StartupItems, i => i.Entry).ToList().IndexOf(item);

        if (from >= 0 && from != to)
            StartupItems.Move(from, to);
    }

    /// <summary>
    /// Rebuilds the startup list, doing the reading and the icons off the UI thread.
    ///
    /// It used to be synchronous on the grounds that five registry keys are not worth an await.
    /// The registry was never the cost: each row also pulls the program's icon out of its
    /// executable, which is a shell call apiece, and fifteen of those measured 92ms of a window
    /// that could not repaint. What comes back here is a list of rows to hand to the bound
    /// collection, which is the one part that has to be on this thread.
    /// </summary>
    private async Task ReloadStartupAsync()
    {
        var machineScope = _canApplyMachineScope;

        // A window built for a test reads what the old list read and nothing that starts a
        // process: the parsers have tests of their own, and hundreds of windows each asking Task
        // Scheduler and the event log took the suite from twenty seconds to two minutes.
        var live = _injectedBackend is null;
        var (read, boot, bootHistory) = await Task.Run(
            () =>
            {
                var running = live ? RunningPrograms.Snapshot() : RunningSnapshot.Empty;
                var rows = Win32Startup.List(tasksAndServices: live)
                    .Select(item => (
                        Entry: item.ToWire(),
                        Icon: StartupItemViewModel.ReadIcon(item.ExecutablePath),
                        Running: running.Find(ProgramOf(item))))
                    .ToList();
                if (!live)
                    return (rows, new BootTimeline([], null), HealthHistory.Empty);

                // Every start Windows still has in its log goes into the history, so the chart
                // reaches further back than the log does.
                var timeline = BootTimes.Read(40);
                var history = HealthHistory.Update(AppPaths.HealthHistoryPath,
                    h => h.WithBoots(BootTimes.Samples(timeline, BootTimes.StartupPrograms())));
                return (rows, new BootTimeline([.. timeline.Boots.Take(10)], timeline.FirmwareSeconds), history);
            },
            _shutdown.Token).ConfigureAwait(true);

        StartupError = null;
        StartupItems.Clear();
        var delayed = _injectedBackend is null ? DelayedStart.Delayed() : new HashSet<string>();

        foreach (var (entry, icon, running) in StartupOrder(read, r => r.Entry))
        {
            var row = new StartupItemViewModel(entry, ToggleStartupAsync, icon)
            {
                MachineScopeAvailable = machineScope,
            };
            row.SetRuntime(running, boot.Last?.SignInUtc);
            row.IsDelayed = delayed.Contains(entry.Id);
            row.Later = StartLaterAsync;
            StartupItems.Add(row);
        }

        _bootTimeline = boot;
        ApplyStartupFilter();
        StartupBoot.Update(boot, StartupItems, StartupTrends.From(bootHistory.Boots, DateTime.UtcNow));
        Raise(nameof(StartupSummary));
    }

    private BootTimeline _bootTimeline = new([], null);

    /// <summary>
    /// Moves one of this account's startup programs to a minute after sign-in, or back. Its own
    /// scheduled task and Run switch, so no administrator and no service.
    /// </summary>
    /// <summary>Each installed game with the programs that could be it, for the NVIDIA list.</summary>
    private static IReadOnlyList<(string Name, IReadOnlyList<string> Exes)> InstalledGamesForNvidia(IEnumerable<string> added)
        => [.. Nostos.Win32.Games.InstalledGames.List(added).Select(g => (g.Name, (IReadOnlyList<string>)(g.Executable is { } exe
            ? [exe]
            : [.. Nostos.Win32.Games.InstalledGames.Candidates(g.Folder, g.Name, limit: 40).Select(c => c.Path)])))];

    private async Task StartLaterAsync(StartupItemViewModel row)
    {
        StartupError = null;
        var done = await Task.Run(() =>
        {
            if (Win32Startup.List(tasksAndServices: false).FirstOrDefault(i => i.Id == row.Id) is not { } item)
                return false;
            if (row.IsDelayed)
                return DelayedStart.Undo(item);

            return DelayedStart.Start(item);
        }).ConfigureAwait(true);

        if (!done)
            StartupError = Strings.Get("startup.later.failed");
        await ReloadStartupAsync().ConfigureAwait(true);
    }

    /// <summary>The program an entry starts: a shortcut's target, otherwise the resolved command.</summary>
    private static string? ProgramOf(StartupItem item)
        => item.Source is StartupSource.UserStartupFolder or StartupSource.MachineStartupFolder
            ? ShortcutTarget.Read(item.Command)
            : item.ExecutablePath;

    /// <summary>The card above the list: how the last start of Windows went.</summary>
    public BootSummaryViewModel StartupBoot { get; } = new();

    /// <summary>Which kind of entry the list shows.</summary>
    public StartupKind StartupFilter
    {
        get;
        set
        {
            if (SetField(ref field, value))
                ApplyStartupFilter();
        }
    } = StartupKind.All;

    public AsyncCommand StartupFilterCommand => field ??= new AsyncCommand(p =>
    {
        if (p is string name && Enum.TryParse<StartupKind>(name, out var kind))
            StartupFilter = kind;
        return Task.CompletedTask;
    });

    public bool StartupFilterAll => StartupFilter == StartupKind.All;
    public bool StartupFilterPrograms => StartupFilter == StartupKind.Program;
    public bool StartupFilterTasks => StartupFilter == StartupKind.Task;
    public bool StartupFilterServices => StartupFilter == StartupKind.Service;

    public string StartupFilterAllText => Strings.Format("startup.filter.all", StartupItems.Count);
    public string StartupFilterProgramsText => Strings.Format("startup.filter.programs", StartupItems.Count(i => i.Kind == StartupKind.Program));
    public string StartupFilterTasksText => Strings.Format("startup.filter.tasks", StartupItems.Count(i => i.Kind == StartupKind.Task));
    public string StartupFilterServicesText => Strings.Format("startup.filter.services", StartupItems.Count(i => i.Kind == StartupKind.Service));

    private void ApplyStartupFilter()
    {
        foreach (var item in StartupItems)
            item.IsShown = StartupFilter == StartupKind.All || item.Kind == StartupFilter;

        Raise(nameof(StartupFilterAll));
        Raise(nameof(StartupFilterPrograms));
        Raise(nameof(StartupFilterTasks));
        Raise(nameof(StartupFilterServices));
        Raise(nameof(StartupFilterAllText));
        Raise(nameof(StartupFilterProgramsText));
        Raise(nameof(StartupFilterTasksText));
        Raise(nameof(StartupFilterServicesText));
    }

    /// <summary>
    /// Switches one entry, then re-reads it rather than assuming.
    ///
    /// The row shows what the machine says, not what was asked for. A machine-wide entry goes to
    /// the service and can be refused -- an unelevated app with no service installed cannot
    /// write HKLM -- and a row that flipped anyway would be lying about the state of the machine,
    /// which is the one thing this program must not do.
    /// </summary>
    private async Task ToggleStartupAsync(StartupItemViewModel item, bool enabled)
    {
        StartupError = null;

        // Started later: its switch is off because the task starts it. Switching it on means
        // "at sign-in again", which also removes the task, or it would start twice.
        if (item.IsDelayed)
        {
            await StartLaterAsync(item).ConfigureAwait(true);
            return;
        }

        if (_backend is null)
        {
            StartupError = Strings.Get("startup.error.nobackend");
            return;
        }

        // Before the write rather than after the refusal. The re-read below is what makes a
        // refused write honest, and it works -- but the switch flicking and springing back is
        // the visual language of a broken control, and the sentence that used to accompany it
        // came from whatever threw inside the registry API.
        if (item.NeedsAdmin)
        {
            StartupError = item.AdminNote;
            return;
        }

        try
        {
            var result = await _backend
                .SetStartupEnabledAsync(item.Id, enabled, _shutdown.Token)
                .ConfigureAwait(true);

            if (!result.Ok)
                StartupError = result.Message;
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException)
        {
            StartupError = e.Message;
        }

        // Re-read whether or not the write reported success: a refusal and a success that did
        // not stick look identical from here, and both have to leave the row telling the truth.
        // Off the UI thread: the list now includes scheduled tasks, which is a process to ask.
        var everything = _injectedBackend is null;
        var now = await Task.Run(() => Win32Startup.List(everything)
            .FirstOrDefault(i => string.Equals(i.Id, item.Id, StringComparison.OrdinalIgnoreCase))).ConfigureAwait(true);

        if (now is not null)
        {
            item.Update(now.ToWire());
            PlaceStartupItem(item);
            StartupBoot.Update(_bootTimeline, StartupItems);
        }
        else
        {
            StartupItems.Remove(item);
        }

        Raise(nameof(StartupSummary));

        // The History tab is the record of what this program did to the machine, and a switch
        // flicked here is one of those things. Re-read rather than appending a row locally, so
        // the tab shows what is actually on disk -- including a line the service wrote for a
        // machine-wide entry, which this process never saw.
        await ReloadJournalAsync().ConfigureAwait(true);
    }

    /// <summary>The target to send with a change, or null for every tweak that does not take one.</summary>
    private TweakTarget? TargetFor(TweakItemViewModel tweak)
        => tweak.NeedsTarget && _selectedProcess is { } process
            ? new TweakTarget(process.Id, process.Name)
            : null;

    private void RefreshProcesses()
    {
        var previous = _selectedProcess?.Id;

        Processes.Clear();
        foreach (var process in RunningProcesses.List())
            Processes.Add(process);

        // Keep the choice across a refresh when that process is still running, so pressing
        // Refresh to pick up a game that has just started does not clear the one already
        // chosen. Cleared when it has exited, because a stale pid is the one thing here that
        // could act on the wrong process.
        SelectedProcess = previous is { } id
            ? Processes.FirstOrDefault(p => p.Id == id)
            : null;
    }

    public int OutstandingCount
    {
        get => _outstandingCount;
        private set
        {
            if (!SetField(ref _outstandingCount, value))
                return;

            Raise(nameof(OutstandingText));
            Raise(nameof(ActivityDetail));
            RevertAllCommand.RaiseCanExecuteChanged();
        }
    }

    public string OutstandingText => _outstandingCount == 1
        ? Strings.Get("app.managed.one")
        : Strings.Format("app.managed.many", _outstandingCount);

    // ------------------------------------------------------------------ actions

    public async Task InitialiseAsync()
    {
        IsBusy = true;
        if (_injectedBackend is null)
            _ = Nvidia.ProbeAsync();

        // How long the setup checklist should stay up. Started while the reads run rather than
        // before them, and already finished for the ordinary case: a launch that fixed nothing.
        var linger = Task.CompletedTask;

        // The setup overlay hides the window until the backend is chosen, but the first catalog
        // read happens after it closes. Without a caption that gap is an unlabelled busy state
        // on a window the user is seeing for the first time.
        //
        // Given a longer fuse than anything else, because this is the one piece of work nobody
        // asked for. It takes about half a second now, and at the usual threshold that was long
        // enough to raise the indicator and then hold it up for its minimum -- so a window that
        // had finished loading went on saying it was loading for another half second.
        var activity = _activity.Begin(
            Strings.Get("activity.reading"), showAfter: TimeSpan.FromMilliseconds(700));
        try
        {
            if (_injectedBackend is not null)
            {
                // Tests supply a backend directly; there is nothing to bootstrap.
                _backend = _injectedBackend;
                IsSettingUp = false;
                ServiceReady = _injectedBackend.IsService;
            }
            else
            {
                // On the pool, not here. Bootstrapping creates folders, hashes and rewrites
                // profile files, asks the SCM about a service and reads the registry -- all of
                // it synchronous, and all of it ran inline on the UI thread of a window that
                // was already on screen. The steps report their progress through
                // ObservableObject, which marshals back to the UI thread on its own.
                var result = await Task.Run(() => _bootstrapper.RunAsync(_shutdown.Token), _shutdown.Token);

                _backend = result.Backend;
                ServiceReady = result.ServiceReady;
                ServiceNeedsRepair = result.ServiceNeedsRepair;
                SetupNotice = result.Notice ?? Bootstrapper.EnvironmentWarning();

                // Leave the checklist up briefly when it did real work, so a first-run user can
                // see what was installed rather than a panel that flashes past.
                //
                // Started rather than awaited. Awaited, it was 1.2 seconds of nothing happening
                // in front of somebody opening the app for the first time: the reads below did
                // not begin until it elapsed, so the pause and the loading were added together
                // instead of overlapping. Now the checklist comes down when what is behind it
                // is ready, and the pause costs nothing it did not already cost.
                linger = _bootstrapper.Steps.Any(step => step.Status == StepStatus.Fixed)
                    ? Task.Delay(TimeSpan.FromSeconds(1.2), _shutdown.Token)
                    : Task.CompletedTask;
            }

            IsServiceMode = _backend.IsService;
            CanApplyMachineScope = _backend.CanApplyMachineScope;

            // Whether updates can be installed from here depends on the backend, which did not
            // exist when the tab was built.
            WindowsUpdates.RefreshText();
            ConnectionText = _backend.Description;
            ConnectionDetail = null;

            // The three reads are independent -- none is another's input -- so they run at the
            // same time rather than one after another. Each does its work on the pool and comes
            // back only to fill a bound collection, which is the part that must be on this
            // thread and the part that costs microseconds.
            var catalog = ReloadAsync();
            var startup = ReloadStartupAsync();
            var apps = ReloadAppsAsync(announce: false);

            // Only the catalog is waited for, because the catalog is the tab in front of the
            // reader. The other two fill tabs nobody is looking at yet; holding the window's
            // first usable moment behind them bought nothing.
            await catalog;

            await linger;
            IsSettingUp = false;

            var count = _allTweaks.Count;
            Report(() => new ChangeSummary(
                Strings.Format("activity.loaded", count), null, IsProblem: false));

            // Started after the first read, so the loop never races the initial load. Left
            // unawaited on purpose: it runs for the lifetime of the window.
            _liveLoop ??= LiveLoopAsync();

            // Unawaited, and last. A failed or slow update check must never be something the
            // user waits through to reach a catalog that is already on screen.
            //
            // On the pool as well, for a reason that only shows up on a real machine: the
            // synchronous head of an HTTP request -- building the client, resolving the name,
            // negotiating TLS for the first time in a process -- runs inline on whichever
            // thread starts it, and measured here that was 450ms of the UI thread on a window
            // that had otherwise finished loading.
            //
            // Skipped when a backend was injected, which means a test: a unit test has no
            // business making an HTTP request to GitHub, and until this condition was here
            // every test that loaded the window made one.
            // The background watcher, when the user installed it: registered again (the app may
            // have moved, or been updated) and started if it is not running. Never installed
            // here: that is the user's choice, on the Watcher tab. Not under a test, which must
            // never start a program.
            if (_injectedBackend is null && Settings.WatchInBackground)
            {
                _ = Task.Run(() =>
                {
                    FileWatchSettingsStore.Instance.SyncLanguage();
                    WatchControl.Refresh();
                }, _shutdown.Token);
            }

            if (_injectedBackend is null && Settings.Current.IsCheckDue(DateTimeOffset.UtcNow))
                _ = Task.Run(LaunchUpdateCheckAsync, _shutdown.Token);

            // A tab that asked to be measured before there was anything to measure with.
            if (_cleanupWanted && Cleanup.Count == 0)
                await ReloadCleanupAsync();

            // Last, and only so that a failure in either surfaces rather than being dropped:
            // both have been filling their tabs since well before this line.
            await Task.WhenAll(startup, apps);
        }
        catch (Exception e)
        {
            IsSettingUp = false;
            SetStatus(Strings.Format("status.couldnotstart", e.Message), isError: true);
        }
        finally
        {
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    /// <summary>
    /// Re-runs setup, overriding a previous refusal.
    ///
    /// Exists because the first answer to a UAC prompt is not always the final one: someone who
    /// clicked No on launch needs a way back that is not "reinstall the app".
    /// </summary>
    private async Task EnableServiceAsync()
    {
        IsBusy = true;
        var setup = _activity.Begin(Strings.Get("activity.settingupservice"));
        try
        {
            Bootstrapper.ClearDecline();

            if (_backend is not null)
                await _backend.DisposeAsync();
            _backend = null;

            _bootstrapper = new Bootstrapper { ForceServiceSetup = true };
            Raise(nameof(SetupSteps));
            IsSettingUp = true;

            var result = await _bootstrapper.RunAsync(_shutdown.Token);

            _backend = result.Backend;
            ServiceReady = result.ServiceReady;
            ServiceNeedsRepair = result.ServiceNeedsRepair;
            SetupNotice = result.Notice;
            IsServiceMode = result.Backend.IsService;
            CanApplyMachineScope = result.Backend.CanApplyMachineScope;
            ConnectionText = result.Backend.Description;
            IsSettingUp = false;

            await ReloadAsync();
            SetStatus(Strings.Get(result.ServiceReady
                ? "status.service.running"
                : "status.service.without"));
        }
        catch (Exception e)
        {
            IsSettingUp = false;
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            IsBusy = false;
            await setup.DisposeAsync();
        }
    }

    private async Task RefreshAsync()
    {
        IsBusy = true;
        var activity = _activity.Begin(Strings.Get("activity.checking"));
        try
        {
            await ReloadAsync();
            SetStatus(Strings.Get("status.refreshed"));
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    /// <param name="includeHistory">
    /// Whether to re-read the journal and the profile list as well as the catalog. False for
    /// the background loop, which runs often and would otherwise pay for two reads of things
    /// that only this app changes.
    /// </param>
    private async Task ReloadAsync(bool includeHistory = true)
    {
        if (_backend is null)
            return;

        var statuses = await _backend.GetStatusAsync(_shutdown.Token);

        // Update in place where possible so the selection and scroll position survive a refresh.
        var existing = _allTweaks.ToDictionary(t => t.Id, StringComparer.OrdinalIgnoreCase);
        var rebuilt = new List<TweakItemViewModel>(statuses.Count);

        var changed = false;
        foreach (var status in statuses)
        {
            if (existing.TryGetValue(status.Tweak.Id, out var item))
            {
                changed |= !TweakItemViewModel.SameState(item.Status, status);
                item.Status = status;
                rebuilt.Add(item);
            }
            else
            {
                var created = new TweakItemViewModel(status);
                created.SelectionChanged += OnChoiceSelectionChanged;
                rebuilt.Add(created);
            }
        }

        _allTweaks.Clear();
        _allTweaks.AddRange(rebuilt);

        foreach (var tweak in _allTweaks)
            tweak.MachineScopeAvailable = _canApplyMachineScope;

        SyncCategories();
        SyncUpdateTweaks();
        ApplyFilter();
        SyncRetired();

        // The profile cards count the same tweaks, so they follow a change whoever made it, the
        // background refresh included. Only on a change: an open card rebuilds its list for this.
        if (changed)
        {
            foreach (var card in Profiles.Where(p => !p.IsApplying))
                card.Invalidate();
        }

        // Driver changes are not in the catalog, so the status read above cannot see them. They
        // are counted from the journal, and only when the journal is being read anyway: the
        // background loop keeps the last count, which changes only when somebody changes
        // something, and that path counts them again (OnDriverChangesMadeAsync).
        if (includeHistory)
        {
            _driverOutstanding = await Nvidia.CountOutstandingAsync();
            _gameOutstanding = await Games.CountOutstandingAsync();
        }
        OutstandingCount = _allTweaks.Count(t => t.IsManaged) + _driverOutstanding + _gameOutstanding;

        // The bulk read above uses default selections, because a single call has nowhere to
        // carry per-tweak choices. Anything the user has chosen differently is re-read here, or
        // its badge would flip back to reflect an option they did not pick.
        //
        // Only what they have actually changed. Fifty of the eighty-nine tweaks carry choices,
        // and re-reading all of them asked the same question twice: on a row still on its
        // defaults the bulk read had already resolved to exactly those defaults. That was fifty
        // extra calls per refresh -- fifty round trips over the pipe on an installed copy, four
        // times a minute, for answers already in hand. A machine where nothing has been
        // customised now makes none of them.
        var customised = _allTweaks.Where(t => t.HasChoices && !t.UsesDefaultChoices).ToList();
        foreach (var tweak in customised)
            await RefreshTweakAsync(tweak);

        // The journal and the profile list only change when something acts on them, so they are
        // refreshed after an operation and on an explicit Refresh rather than on every tick of
        // the background loop. Over the pipe that is the difference between two round trips
        // every five seconds and four.
        if (includeHistory)
        {
            await ReloadJournalAsync();
            await ReloadProfilesAsync();
        }

        _lastUpdatedUtc = DateTimeOffset.UtcNow;
        Raise(nameof(LastUpdatedText));
    }

    /// <summary>
    /// Re-reads the machine every few seconds for as long as the window is open.
    ///
    /// Deliberately not a "refresh" the user has to remember to press. These values are changed
    /// by things other than this app -- Windows Update resets several of them, the service's
    /// reconciler re-applies drifted ones, and Settings can change any of the user-scoped ones
    /// while the window is open -- so a display that is only correct straight after you clicked
    /// something is a display that quietly lies for the rest of the session.
    ///
    /// Cheap because the read runs on the thread pool and the list reconciles in place: a tick
    /// that finds nothing changed mutates no bound collection and repaints nothing.
    /// </summary>
    private async Task LiveLoopAsync()
    {
        using var timer = new PeriodicTimer(LiveInterval);
        IsLive = true;

        try
        {
            while (await timer.WaitForNextTickAsync(_shutdown.Token).ConfigureAwait(true))
            {
                // The app has been removed from the machine. There is nothing left to read, and
                // a read would re-create the data folder that was just deleted.
                if (_detached)
                    break;

                // The age caption ticks even when a read is skipped, so a loop that has stalled
                // shows itself as stale rather than as fresh.
                Raise(nameof(LastUpdatedText));

                // Never while the user's own operation is in flight: re-reading mid-apply would
                // race the change and could report a half-applied tweak as its final state.
                if (IsBusy || _activity.IsRunning || _allTweaks.Any(t => t.IsBusy))
                    continue;

                try
                {
                    await ReloadAsync(includeHistory: false);
                }
                catch (OperationCanceledException)
                {
                    break;
                }
                catch (Exception e)
                {
                    // A background read that fails must not shout. The service being restarted
                    // under us is the common case, and the next tick usually recovers.
                    System.Diagnostics.Debug.WriteLine(e);
                }
            }
        }
        catch (OperationCanceledException)
        {
        }
        finally
        {
            IsLive = false;
        }
    }

    private void OnChoiceSelectionChanged(TweakItemViewModel tweak)
    {
        // Fired from a radio button, so it cannot be awaited. RefreshTweakAsync swallows its
        // own failures precisely so this cannot become an unobserved exception.
        _ = RefreshTweakAsync(tweak);
    }

    /// <summary>Re-reads one tweak under its current choices, leaving the rest of the list alone.</summary>
    private async Task RefreshTweakAsync(TweakItemViewModel tweak)
    {
        if (_backend is null)
            return;

        try
        {
            var status = await _backend.GetStatusAsync(tweak.Id, tweak.SelectedOptions, TargetFor(tweak), _shutdown.Token);
            if (status is not null)
                tweak.Status = status;
        }
        catch (OperationCanceledException)
        {
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
    }

    /// <summary>
    /// Reconciles the category list in place.
    ///
    /// Deliberately never calls Clear(): emptying a collection bound to ListBox.SelectedItem
    /// drives the selection to null and the control cannot recover it, which both wipes the
    /// user's filter and leaves nothing highlighted. Adding and removing individual entries
    /// leaves an unaffected selection alone.
    /// </summary>
    /// <summary>
    /// Rebuilds the Windows Update tab's list from the catalog.
    ///
    /// Cleared and refilled rather than diffed, unlike the Tweaks list: this one has no
    /// selection and no scroll position worth preserving at a dozen rows, and the items
    /// themselves are shared with the Tweaks tab, so nothing about a row is lost by dropping
    /// the reference to it here.
    /// </summary>
    /// <summary>
    /// Rebuilds the Windows Update tab's list, in place.
    ///
    /// Reconciled rather than emptied and refilled, for the same reason the catalog list is:
    /// this runs on every background refresh, and a bound collection that clears itself first
    /// makes the list drop its scroll position and its selection on every tick. The rows are
    /// the same objects the catalog holds, so in the ordinary case nothing here changes at all.
    /// </summary>
    private void SyncUpdateTweaks()
    {
        var wanted = _allTweaks.Where(t => t.IsWindowsUpdate && !t.IsRetired)
            .OrderBy(t => t.Risk)
            .ThenBy(t => t.Id, StringComparer.OrdinalIgnoreCase)
            .ToList();

        for (var i = UpdateTweaks.Count - 1; i >= 0; i--)
        {
            if (!wanted.Contains(UpdateTweaks[i]))
                UpdateTweaks.RemoveAt(i);
        }

        for (var i = 0; i < wanted.Count; i++)
        {
            if (i >= UpdateTweaks.Count)
                UpdateTweaks.Add(wanted[i]);
            else if (!ReferenceEquals(UpdateTweaks[i], wanted[i]))
                UpdateTweaks.Insert(i, wanted[i]);
        }

        foreach (var group in UpdateGroups)
            group.Sync(UpdateTweaks);

        RaiseUpdateSettings();
    }

    private void SyncCategories()
    {
        var desired = CatalogFilter.CategoriesFor(_allTweaks);

        for (var i = Categories.Count - 1; i >= 1; i--)
        {
            if (!desired.Contains(Categories[i], StringComparer.OrdinalIgnoreCase))
                Categories.RemoveAt(i);
        }

        foreach (var category in desired)
        {
            if (!Categories.Contains(category, StringComparer.OrdinalIgnoreCase))
                Categories.Add(category);
        }
    }

    private void ApplyFilter()
    {
        var filtered = CatalogFilter.Select(_allTweaks, _selectedCategory, _searchText);

        // Reconciled in place rather than Clear()-and-refill. The background refresh runs every
        // few seconds, and a collection that empties itself first makes the ListBox drop its
        // scroll position and its selection on every tick -- the list would jump under the
        // cursor while you were reading it. Same reasoning as SyncCategories.
        for (var i = Tweaks.Count - 1; i >= 0; i--)
        {
            if (!filtered.Contains(Tweaks[i]))
                Tweaks.RemoveAt(i);
        }

        for (var i = 0; i < filtered.Count; i++)
        {
            if (i >= Tweaks.Count)
                Tweaks.Add(filtered[i]);
            else if (!ReferenceEquals(Tweaks[i], filtered[i]))
                Tweaks.Insert(i, filtered[i]);
        }

        if (SelectedTweak is not null && !filtered.Contains(SelectedTweak))
            SelectedTweak = null;
    }

    private async Task ReloadJournalAsync()
    {
        if (_backend is null)
            return;

        RebuildJournal(await _backend.GetJournalAsync(80, _shutdown.Token));
    }

    /// <summary>
    /// Turns journal lines into rows.
    ///
    /// Split out from the read so that a language change can rebuild the rows from the lines
    /// already in memory. The rows are plain objects with no change notification, which is
    /// right for a list of things that happened: nothing about a past change can change.
    /// </summary>
    private void RebuildJournal(IReadOnlyList<JournalLine> lines)
    {
        // Titles come from the loaded catalog. A tweak that has since been removed still has
        // journal entries, and falling back to the id keeps those rows readable rather than
        // blank -- a record of a change you can no longer name is worse than an ugly name.
        var titles = _allTweaks.ToDictionary(t => t.Id, t => t.Title, StringComparer.OrdinalIgnoreCase);
        var built = JournalEntryViewModel.Build(
            lines, id => titles.TryGetValue(id, out var title)
                ? title
                : Nostos.Tweaks.Native.AppMadeChanges.TitleFor(id)
                  ?? Core.Journal.WindowsUpdateJournal.TitleFor(id)
                  ?? id);

        Journal.Clear();
        foreach (var entry in built)
            Journal.Add(entry);

        Raise(nameof(HasJournal));
        UnfinishedCount = built.Count(e => e.IsUnfinished);
    }

    /// <summary>
    /// Whether anything has ever been changed on this PC by this program.
    ///
    /// Exists so the History tab can say that nothing has, rather than showing an empty panel.
    /// A blank page is indistinguishable from a page that failed to load, and on a tool whose
    /// whole claim is that it keeps a record, "the record is empty" and "the record is missing"
    /// are very different things to leave a reader guessing between.
    /// </summary>
    public bool HasJournal => Journal.Count > 0;

    /// <summary>
    /// Changes that were started and never confirmed finished, normally a crash or a power cut
    /// mid-apply. Surfaced because it is the one journal state that asks the user to act.
    /// </summary>
    public int UnfinishedCount
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                Raise(nameof(HasUnfinished));
        }
    }

    public bool HasUnfinished => UnfinishedCount > 0;

    /// <summary>
    /// The loaded catalog row for an id, or null when this build has no such tweak.
    ///
    /// Handed to each profile card so it can name what it would apply. A profile carries ids
    /// and nothing else; every word next to one -- title, category, risk -- belongs to the
    /// catalog, and the catalog is what gets translated.
    /// </summary>
    private TweakItemViewModel? FindTweak(string id)
        => _allTweaks.FirstOrDefault(t => string.Equals(t.Id, id, StringComparison.OrdinalIgnoreCase));

    private async Task ReloadProfilesAsync()
    {
        if (_backend is null)
            return;

        var loaded = await _backend.GetProfilesAsync(_shutdown.Token);

        // Reconciled in place rather than cleared and rebuilt, the same way the tweak list is.
        // Rebuilding kept which cards were open by copying a set of names across, which worked
        // while a card was inert data; it does not work now that a card can be mid-apply, because
        // the live loop ticks every few seconds and would replace the object the progress
        // reports are being delivered to.
        var existing = Profiles.ToDictionary(p => p.Name, StringComparer.OrdinalIgnoreCase);

        for (var i = Profiles.Count - 1; i >= 0; i--)
        {
            if (!loaded.Any(l => string.Equals(l.Name, Profiles[i].Name, StringComparison.OrdinalIgnoreCase)))
                Profiles.RemoveAt(i);
        }

        for (var i = 0; i < loaded.Count; i++)
        {
            if (existing.TryGetValue(loaded[i].Name, out var card))
            {
                // The rows hold what the machine said when they were built, so they are thrown
                // away and rebuilt on the next read. Not while the card is being applied: that
                // would clear the ticks out from under somebody watching them appear.
                if (!card.IsApplying)
                    card.Invalidate();

                if (Profiles.IndexOf(card) != i)
                {
                    Profiles.Remove(card);
                    Profiles.Insert(i, card);
                }

                continue;
            }

            Profiles.Insert(i, new ProfileViewModel(loaded[i], FindTweak));
        }
    }

    // ------------------------------------------------------------------ updates

    /// <summary>The release on offer, or null when this is the newest build.</summary>
    public bool UpdateAvailable => _update is not null;

    /// <summary>The newer release, as "0.5.0", for the settings panel. Null when there is none.</summary>
    public string? AvailableUpdate => _update?.Version.ToString(3);

    /// <summary>
    /// The version, always on screen in the header. Which build is running used to be one
    /// click into Settings away, and the answer to "am I up to date" only appeared when the
    /// answer was no. The chip says both, and opens Settings, where the rest of it is.
    /// </summary>
    public string VersionChipText => DescribeVersion(UpdateClient.CurrentVersion(), _update?.Version);

    /// <summary>"v0.4.0", "Development build", or either followed by "· 0.5.0 available".</summary>
    public static string DescribeVersion(Version current, Version? available)
    {
        var mine = current == new Version(0, 0, 0, 0)
            ? Strings.Get("app.version.dev")
            : Strings.Format("app.version", current.ToString(3));
        return available is null ? mine : Strings.Format("app.version.update", mine, available.ToString(3));
    }

    /// <summary>Where this copy runs from, under the pointer, so the chip answers "which one is this".</summary>
    public string VersionChipTip => Strings.Format(
        "app.version.tip", Environment.ProcessPath ?? AppContext.BaseDirectory);

    private void RaiseVersionChip()
    {
        Raise(nameof(VersionChipText));
        Raise(nameof(VersionChipTip));
        Raise(nameof(AvailableUpdate));
    }

    public string UpdateTitle => _update is null
        ? ""
        : Strings.Format("update.available.title", _update.Version.ToString(3));

    /// <summary>
    /// The line under the banner headline.
    ///
    /// It says which version you are on and nothing else. It used to carry the first line of
    /// the release notes as well, which sounds useful and is not: release notes are markdown
    /// written for a changelog, so what landed in the banner was whatever sentence happened to
    /// come first, truncated mid-clause. The one fact the banner needs to supply is the one
    /// the headline does not already give -- what you are upgrading from.
    /// </summary>
    public string UpdateDetail => _update is null
        ? ""
        : Strings.Format("update.available.detail", UpdateClient.CurrentVersion().ToString(3));

    /// <summary>
    /// The launch-time check, run only when the user's cadence says it is due.
    ///
    /// Whether it succeeded or not, the attempt is recorded: a machine that is offline for a
    /// week must not ask on every single launch, because that is precisely the machine least
    /// able to answer.
    /// </summary>
    private async Task LaunchUpdateCheckAsync()
    {
        await CheckForUpdatesAsync(_shutdown.Token).ConfigureAwait(true);
        await OnUiThreadAsync(() => Settings.RecordCheck()).ConfigureAwait(true);

        if (_update is not null && InstallsAutomatically)
        {
            await Avalonia.Threading.Dispatcher.UIThread
                .InvokeAsync(() => InstallUpdateAsync(automatic: true))
                .ConfigureAwait(true);
        }
    }

    /// <summary>
    /// Whether an update found at launch is installed without a click.
    ///
    /// The user's setting, on unless they turned it off -- and never for a build stamped 0.0.0,
    /// which is a copy somebody built from source: every release is "newer" than it, and
    /// replacing a developer's build with the last release would undo whatever they were
    /// working on.
    /// </summary>
    public bool InstallsAutomatically
        => Settings.Current.AutoInstallEnabled && UpdateClient.CurrentVersion() > new Version(0, 0, 0, 0);

    /// <summary>
    /// Runs window state changes on the UI thread, wherever the caller is.
    ///
    /// The launch check runs on the pool on purpose (see where it is started), and its result
    /// used to be applied from there. Raising a property is marshalled for us, but a command's
    /// CanExecuteChanged is not: Avalonia's button reacts to it on the calling thread and throws.
    /// The throw landed after the banner had been told about the update and before the button
    /// had, so every update offered at launch came with an Update button that could not be
    /// pressed.
    /// </summary>
    private static Task OnUiThreadAsync(Action action)
    {
        if (Avalonia.Threading.Dispatcher.UIThread.CheckAccess())
        {
            action();
            return Task.CompletedTask;
        }

        return Avalonia.Threading.Dispatcher.UIThread.InvokeAsync(action).GetTask();
    }

    /// <summary>
    /// Asks GitHub whether there is a newer release. Nothing is downloaded here.
    ///
    /// Checking and installing are separate steps. Installing what a launch check found happens
    /// only under the "install new versions on their own" setting (see
    /// <see cref="InstallsAutomatically"/>), only for signed releases, and only where it needs no
    /// prompt; everything else waits for a click on the banner.
    /// </summary>
    /// <returns>
    /// What to tell somebody who asked for this check. On launch nobody did, and the caller
    /// throws it away: a failed check is not news when it was nobody's idea. In Settings it is
    /// the whole point of having pressed the button.
    /// </returns>
    public async Task<string> CheckForUpdatesAsync(CancellationToken ct = default)
    {
        using var linked = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token, ct);

        try
        {
            using var client = new UpdateClient();
            var status = await client.CheckAsync(linked.Token).ConfigureAwait(true);

            if (status.Problem is { } problem)
                return Strings.Format("update.checkfailed", problem);

            if (!status.UpdateAvailable)
                return Strings.Format("update.newest", status.Current.ToString(3));

            var latest = status.Latest!;
            await OnUiThreadAsync(() => OfferUpdate(latest)).ConfigureAwait(true);

            return Strings.Format("update.available.status", latest.Version.ToString(3));
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            return Strings.Format("update.checkfailed", e.Message);
        }
    }

    // ------------------------------------------------------------ ISettingsHost

    /// <summary>
    /// Undoes everything, for the removal path.
    ///
    /// Deliberately the same backend call the Revert everything button makes. An uninstaller
    /// with its own idea of how to put settings back is an uninstaller whose bugs nobody finds
    /// until the day somebody uses it.
    /// </summary>
    public async Task<int> RevertEverythingAsync(CancellationToken ct = default)
    {
        if (_backend is null)
            return 0;

        using var linked = CancellationTokenSource.CreateLinkedTokenSource(_shutdown.Token, ct);

        var results = await _backend.RevertAllAsync(linked.Token).ConfigureAwait(true);
        await ReloadAsync().ConfigureAwait(true);
        await Nvidia.RefreshAfterRevertAsync().ConfigureAwait(true);
        await Games.RefreshAfterRevertAsync().ConfigureAwait(true);
        return results.Count;
    }

    /// <summary>
    /// Stops talking to the machine, permanently.
    ///
    /// Called between "undo everything" and "delete everything". The pipe has to be closed
    /// before the service is stopped, and the refresh loop has to stop before the data folder
    /// is deleted -- a tick landing afterwards would re-create the folder that was just removed
    /// and leave the app having lied about the machine being clean.
    /// </summary>
    public async Task DetachAsync()
    {
        _detached = true;

        if (_backend is not null)
        {
            await _backend.DisposeAsync().ConfigureAwait(true);
            _backend = null;
        }

        IsLive = false;
        ConnectionText = Strings.Get("connection.removed");
        OutstandingCount = 0;

        RefreshCommand.RaiseCanExecuteChanged();
        RevertAllCommand.RaiseCanExecuteChanged();
        EnableServiceCommand.RaiseCanExecuteChanged();
    }

    /// <summary>Puts a release on offer: the banner, the version chip, Settings.</summary>
    public void OfferUpdate(ReleaseInfo? release)
    {
        _update = release;
        Raise(nameof(UpdateAvailable));
        Raise(nameof(UpdateTitle));
        Raise(nameof(UpdateDetail));
        InstallUpdateCommand.RaiseCanExecuteChanged();
        RaiseVersionChip();
        Settings.OnUpdateStatusChanged();
    }

    /// <summary>Installs the release on offer. The banner's button, and Settings' as well.</summary>
    public Task InstallUpdateAsync() => InstallUpdateAsync(automatic: false);

    /// <summary>
    /// Installs the release on offer, and restarts into it.
    ///
    /// <para><b>A folder install</b> -- the app with the background service beside it -- is
    /// handed to the service, which downloads and verifies the release itself and replaces both
    /// halves with no prompt (see SelfUpdater in the service). Only a service too old to know
    /// how sends this to the installer that asks for administrator rights instead, and an
    /// automatic update never does: a prompt nobody asked for is the one thing it must not
    /// produce. The banner stays, and the click is theirs.</para>
    ///
    /// <para><b>A single file</b> swaps itself in place, which needs no rights at all. When its
    /// service is installed in Program Files, that service is asked to update itself first, from
    /// the same signed release and with no prompt either. If it cannot, the window still updates,
    /// and the next start replaces the service the way the first one installed it.</para>
    ///
    /// <para>Either way, once the new build is on disk this window starts it and closes. A
    /// window left running the old build next to a service on the new one is the state the
    /// "service too old" messages exist to explain, so it is not left that way.</para>
    /// </summary>
    public async Task InstallUpdateAsync(bool automatic)
    {
        if (_update is not { } release || IsBusy)
            return;

        var version = release.Version.ToString(3);
        IsBusy = true;
        await using var activity = _activity.Begin(Strings.Format("update.downloading", version));

        try
        {
            if (_restart.Kind == InstallKind.Folder)
            {
                var viaService = _backend is null
                    ? new SelfUpdateResult(false, "no connection", ServiceTooOld: true)
                    : await _backend.InstallReleaseAsync(version, _shutdown.Token).ConfigureAwait(true);

                if (viaService.Started)
                {
                    activity.Describe(Strings.Format("update.installing", version));
                    SetStatus(Strings.Format("update.installing", version));
                    OfferUpdate(null);

                    if (await _restart.WaitForServiceAsync(release.Version, _shutdown.Token).ConfigureAwait(true)
                        && _restart.Relaunch())
                    {
                        ExitRequested?.Invoke();
                    }
                    else
                    {
                        SetStatus(Strings.Format("update.restartlater", version));
                    }

                    return;
                }

                if (!viaService.ServiceTooOld)
                {
                    SetStatus(Strings.Format("update.failed", viaService.Message), isError: true);
                    return;
                }

                if (automatic)
                    return;
            }
            else if (_restart.UpdatesServiceFirst && _backend is not null)
            {
                activity.Describe(Strings.Get("update.service"));
                var service = await _backend.InstallReleaseAsync(version, _shutdown.Token).ConfigureAwait(true);
                if (service.Started)
                    await _restart.WaitForServiceAsync(release.Version, _shutdown.Token).ConfigureAwait(true);
            }

            using var client = new UpdateClient();
            var progress = new Progress<double>(fraction =>
                activity.Describe(
                    Strings.Format("update.downloading.percent", (int)(fraction * 100))));

            var outcome = await new UpdateInstaller()
                .ApplyAsync(client, release, progress, _shutdown.Token)
                .ConfigureAwait(true);

            SetStatus(outcome.Message, isError: !outcome.Applied);

            if (outcome.Applied)
            {
                // The banner has to go even though the running process is still the old build:
                // leaving it up invites a second download of something already installed.
                OfferUpdate(null);

                if (outcome.NeedsRelaunch && _restart.Relaunch())
                    ExitRequested?.Invoke();
            }
        }
        catch (Exception e) when (e is not OperationCanceledException)
        {
            SetStatus(Strings.Format("update.failed", e.Message), isError: true);
        }
        finally
        {
            IsBusy = false;
        }
    }

    private Task ApplyAsync(TweakItemViewModel? tweak) => RunChangeAsync(tweak, "activity.applying", async backend =>
        await backend.ApplyAsync(tweak!.Id, tweak.SelectedOptions, target: TargetFor(tweak), ct: _shutdown.Token));

    private Task DryRunAsync(TweakItemViewModel? tweak) => RunChangeAsync(tweak, "activity.dryrun", async backend =>
        await backend.ApplyAsync(tweak!.Id, tweak.SelectedOptions, dryRun: true, target: TargetFor(tweak), ct: _shutdown.Token));

    private Task RevertAsync(TweakItemViewModel? tweak) => RunChangeAsync(tweak, "activity.reverting.one", async backend =>
        await backend.RevertAsync(tweak!.Id, _shutdown.Token));

    private async Task RunChangeAsync(
        TweakItemViewModel? tweak,
        string captionKey,
        Func<IOptimizerBackend, Task<IReadOnlyList<ChangeResult>>> operation)
    {
        if (tweak is null || _backend is null || tweak.IsBusy)
            return;

        // Refused here, where the answer has been on the row since it was drawn. The engine
        // refuses this too, and its sentence -- "requires elevation; run the service or start
        // the CLI as administrator" -- is written for somebody at a command line. Sending a
        // change down a pipe in order to be told what the window already knew also spends a
        // round trip to produce a worse sentence.
        if (tweak.NeedsAdmin)
        {
            Report(new ChangeSummary(AdminNeeded.Status, tweak.AdminNote, IsProblem: true));
            return;
        }

        tweak.IsBusy = true;
        // The key rather than a verb: German does not put the verb where English does, so
        // the whole caption has to come out of the table as one sentence.
        var activity = _activity.Begin(Strings.Format(captionKey, tweak.Title));
        try
        {
            var results = await operation(_backend);

            // One tweak, one result: name it and say what it means. A batch summary here would
            // read "1 change made" about a row the user is looking straight at.
            Report(results.Count == 1
                ? ChangeSummary.ForOne(results[0], tweak.Title)
                : ChangeSummary.ForMany(results, tweak.Title));

            // Re-read rather than assuming: the point of Verify is that an apply which reports
            // success can still not have landed.
            activity.Describe(Strings.Get("activity.confirming"));
            await ReloadAsync();
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            tweak.IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    /// <summary>
    /// After the NVIDIA tab changed something: count it, and show it in History. Re-read from
    /// the journal rather than added up locally, the same way a startup switch is.
    /// </summary>
    private async Task OnDriverChangesMadeAsync()
    {
        _driverOutstanding = await Nvidia.CountOutstandingAsync().ConfigureAwait(true);
        OutstandingCount = _allTweaks.Count(t => t.IsManaged) + _driverOutstanding + _gameOutstanding;
        await ReloadJournalAsync().ConfigureAwait(true);
    }

    /// <summary>After the Games tab changed something: count it, and show it in History.</summary>
    private async Task OnGameChangesMadeAsync()
    {
        _gameOutstanding = await Games.CountOutstandingAsync().ConfigureAwait(true);
        OutstandingCount = _allTweaks.Count(t => t.IsManaged) + _driverOutstanding + _gameOutstanding;
        await ReloadJournalAsync().ConfigureAwait(true);
    }

    private async Task RevertAllAsync()
    {
        if (_backend is null)
            return;

        IsBusy = true;
        var activity = _activity.Begin(Strings.Format("activity.reverting", OutstandingCount));
        try
        {
            var results = await _backend.RevertAllAsync(_shutdown.Token);
            Report(results.Count == 0
                ? new ChangeSummary(
                    Strings.Get("activity.nothing.title"),
                    Strings.Get("activity.nothing.detail"),
                    IsProblem: false)
                : ChangeSummary.ForMany(results, Strings.Get("activity.everything")));

            await ReloadAsync();
            await Nvidia.RefreshAfterRevertAsync();
            await Games.RefreshAfterRevertAsync();
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    /// <summary>
    /// Applies a profile, showing the card being worked through rather than a spinner over a
    /// frozen list.
    ///
    /// Forty-two tweaks is fifteen seconds of nothing moving, and "is it stuck, or is it
    /// working?" is the only question a reader has during it. The reports come from inside the
    /// loop that does the work -- see <see cref="BatchProgress"/> -- so what is on screen is
    /// where the batch actually is, and it stops on the tweak that stops rather than animating
    /// cheerfully past it.
    /// </summary>
    private async Task ApplyProfileAsync(ProfileViewModel? card)
    {
        if (card is null || _backend is null)
            return;

        IsBusy = true;
        card.BeginRun();

        var activity = _activity.Begin(
            Strings.Format("activity.applying.profile", card.Name, card.Summary.TweakCount));
        try
        {
            var results = await _backend.ApplyProfileAsync(
                card.Name,
                progress =>
                {
                    card.Report(progress);

                    // The activity panel names the tweak too, so the answer is on screen even
                    // for somebody who is looking at a different tab. Only on the way in: naming
                    // it again on the way out would make the caption flicker twice per tweak.
                    if (progress.IsRunning && TitleOf(card, progress.TweakId) is { } title)
                        activity.Describe(Strings.Format("activity.applying.one", title));

                    return Task.CompletedTask;
                },
                _shutdown.Token);

            // Without the refusals the card had listed beforehand: repeating them here read as
            // something having gone wrong.
            var told = results.Where(r => !card.WasExpected(r)).ToList();
            Report(ChangeSummary.ForMany(told, Strings.Format("activity.preset.named", card.Name)));

            await ReloadAsync();
        }
        catch (Exception e)
        {
            SetStatus(e.Message, isError: true);
        }
        finally
        {
            card.EndRun();

            // The refresh above passes over a card that is mid-run, which this one still was, so
            // without this it went on showing the counts from before it was applied.
            card.Invalidate();
            IsBusy = false;
            await activity.DisposeAsync();
        }
    }

    /// <summary>The translated title of one of a card's rows, or null when it has no such row.</summary>
    private static string? TitleOf(ProfileViewModel card, string tweakId)
        => card.Tweaks.FirstOrDefault(t =>
            string.Equals(t.Id, tweakId, StringComparison.OrdinalIgnoreCase))?.Title;

    private static bool IsSuccess(Outcome outcome)
        => outcome is not (Outcome.Failed or Outcome.RolledBack);

    private void SetStatus(string message, bool isError = false)
        => Report(new ChangeSummary(message, null, isError));

    /// <summary>
    /// Puts a summary into the activity panel: headline on top, meaning underneath.
    ///
    /// The factory is kept, not just the text it produced. The panel holds the last thing that
    /// happened, which can be minutes old by the time somebody changes the language, and a line
    /// left in the old language is the one thing on screen that would not have moved. Re-running
    /// the closure re-renders it from the same facts in the new language.
    /// </summary>
    private void Report(ChangeSummary summary) => Report(() => summary);

    private void Report(Func<ChangeSummary> summarise)
    {
        _lastSummary = summarise;
        var summary = summarise();

        StatusMessage = summary.Headline;
        StatusDetail = summary.Detail;
        StatusIsError = summary.IsProblem;

        Raise(nameof(ActivityTitle));
        Raise(nameof(ActivityDetail));
    }

    /// <summary>How to re-render the standing status line. Null until something has happened.</summary>
    private Func<ChangeSummary>? _lastSummary;

    public void Dispose()
    {
        Strings.LanguageChanged -= OnLanguageChanged;
        _shutdown.Cancel();
        Storage.Stop();

        // The live loop observes the same token, so cancelling is enough to end it. It is not
        // waited on: it can be parked inside a backend read, and blocking the shutdown path on
        // a pipe round-trip is how a window ends up refusing to close.
        _liveLoop = null;

        _backend?.DisposeAsync().AsTask().GetAwaiter().GetResult();
        _shutdown.Dispose();
    }
}
