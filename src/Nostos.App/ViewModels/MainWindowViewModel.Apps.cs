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

/// <summary>Installed programs: the Apps page's list and removal.</summary>
public sealed partial class MainWindowViewModel
{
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
}
