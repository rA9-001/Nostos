using System.Collections.ObjectModel;
using Nostos.Core.Localization;
using Nostos.Win32.Apps;

namespace Nostos.App.ViewModels;

/// <summary>What the Install view asks winget. An interface so the view can be tested without it.</summary>
public interface IAppInstallSource
{
    /// <summary>The winget ids of what is installed, whichever way it was installed.</summary>
    Task<IReadOnlySet<string>> InstalledAsync();

    Task<IReadOnlyList<(string Name, string Id)>> SearchAsync(string query);

    /// <summary>Whether the program has an installer for every user.</summary>
    Task<bool> ForEveryoneAsync(string id);
}

public sealed class WingetInstallSource : IAppInstallSource
{
    public static readonly WingetInstallSource Instance = new();

    public Task<IReadOnlySet<string>> InstalledAsync() => Task.Run(() => Winget.InstalledIdsAsync());

    public Task<IReadOnlyList<(string Name, string Id)>> SearchAsync(string query) => Task.Run(() => Winget.SearchAsync(query));

    public Task<bool> ForEveryoneAsync(string id) => Task.Run(() => Winget.ForEveryoneAsync(id));
}

/// <summary>One program that can be installed.</summary>
public sealed class InstallRow(string id, string name, string? description, string category) : ObservableObject
{
    public string Id { get; } = id;
    public string Name { get; } = name;
    public string Monogram => Name.Length > 0 ? char.ToUpperInvariant(Name[0]).ToString() : "?";

    private bool _iconRead;

    /// <summary>The program's logo, for those on the list; a search result outside it has none.</summary>
    public Avalonia.Media.Imaging.Bitmap? Icon
    {
        get
        {
            if (!_iconRead)
            {
                _iconRead = true;
                field = AppCatalog.Icon(Id);
            }

            return field;
        }
    }

    public bool HasIcon => Icon is not null;

    public string Description { get; private set; } = description ?? "";
    public bool HasDescription => Description.Length > 0;
    public string Category { get; } = category;

    public string CategoryName => Strings.Get($"install.cat.{Category}");

    public bool IsInstalled
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            Raise(nameof(CanSelect));
            Raise(nameof(StateText));
            Raise(nameof(HasStateText));
            Raise(nameof(StateBrushKey));
            if (value)
                IsSelected = false;
        }
    }

    public bool IsSelected
    {
        get;
        set => SetField(ref field, value);
    }

    public bool CanSelect => !IsInstalled && State is AppUpdateState.Waiting or AppUpdateState.Failed;

    public AppUpdateState State
    {
        get;
        set
        {
            if (!SetField(ref field, value))
                return;
            Raise(nameof(CanSelect));
            Raise(nameof(IsWorking));
            Raise(nameof(IsFailed));
            Raise(nameof(StateText));
            Raise(nameof(HasStateText));
            Raise(nameof(StateBrushKey));
        }
    }

    public string? FailureText
    {
        get;
        set => SetField(ref field, value);
    }

    public bool IsWorking => State == AppUpdateState.Updating;
    public bool IsFailed => State == AppUpdateState.Failed;

    public string StateText => IsInstalled && State is AppUpdateState.Waiting
        ? "✓ " + Strings.Get("install.state.installed")
        : Strings.Get(State switch
        {
            AppUpdateState.Updating => "install.state.installing",
            AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart => "install.state.done",
            AppUpdateState.Failed => "appupdates.state.failed",
            _ => "appupdates.state.waiting",
        });

    public bool HasStateText => IsInstalled || State != AppUpdateState.Waiting;

    public string StateBrushKey => State switch
    {
        AppUpdateState.Failed => "DangerText",
        AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart => "RiskSafe",
        _ => IsInstalled ? "RiskSafe" : "Muted",
    };

    public void RefreshText(string? description)
    {
        if (description is not null)
            Description = description;
        Raise(null);
    }
}

/// <summary>A category button above the list.</summary>
public sealed class InstallCategory(string? key) : ObservableObject
{
    public string? Key { get; } = key;

    public string Name => Strings.Get(Key is null ? "install.cat.all" : $"install.cat.{Key}");

    public bool IsSelected
    {
        get;
        set => SetField(ref field, value);
    }

    public void RefreshText() => Raise(nameof(Name));
}

/// <summary>
/// The Install view of the Apps page: common programs to set a PC up with, and a search of all of
/// winget, installed the way Nostos can look after them afterwards.
///
/// That way is winget's, by exact id from its own source, so winget always recognises the program
/// again when there is an update. And for every user wherever the program has an installer for
/// that: a copy for one account is what winget could not update for Docker Desktop. A program that
/// only installs for one account is installed for it, with the account's ordinary rights. The
/// installing itself is the Updates view's: one prompt for everything that needs administrator
/// rights, progress in the window's activity panel, and a line in History for each.
/// </summary>
public sealed class AppInstallViewModel : ObservableObject
{
    private readonly IAppInstallSource _catalog;
    private readonly IAppUpdateSource _winget;
    private readonly Func<InstallRow, bool, Task> _record;
    private readonly List<InstallRow> _all = [];
    private IReadOnlySet<string> _installed = new HashSet<string>();
    private CancellationTokenSource? _stop;
    private bool _loaded;

    public AppInstallViewModel(
        IAppInstallSource? catalog = null,
        IAppUpdateSource? winget = null,
        Func<InstallRow, bool, Task>? record = null)
    {
        _catalog = catalog ?? WingetInstallSource.Instance;
        _winget = winget ?? WingetSource.Instance;
        _record = record ?? ((_, _) => Task.CompletedTask);

        Categories = [new InstallCategory(null) { IsSelected = true }, .. AppCatalog.Categories.Select(c => new InstallCategory(c))];
        foreach (var app in AppCatalog.All)
            _all.Add(Watch(new InstallRow(app.Id, app.Name, app.Description, app.Category)));

        PickCategoryCommand = new AsyncCommand(p =>
        {
            if (p is InstallCategory category)
            {
                foreach (var c in Categories)
                    c.IsSelected = ReferenceEquals(c, category);
                Filter();
            }

            return Task.CompletedTask;
        });
        SearchCommand = new AsyncCommand(SearchAsync, () => !IsSearching);
        InstallCommand = new AsyncCommand(InstallAsync, () => !IsInstalling && SelectedCount > 0);
        StopCommand = new AsyncCommand(() =>
        {
            _stop?.Cancel();
            return Task.CompletedTask;
        }, () => IsInstalling);
        Filter();
    }

    public ActivityTracker Activity { get; set; } = new();

    public ObservableCollection<InstallRow> Rows { get; } = [];

    public IReadOnlyList<InstallCategory> Categories { get; }

    public AsyncCommand PickCategoryCommand { get; }
    public AsyncCommand SearchCommand { get; }
    public AsyncCommand InstallCommand { get; }
    public AsyncCommand StopCommand { get; }

    /// <summary>Raised after programs were installed, so the list of installed programs and History follow.</summary>
    public event Func<Task>? InstallsMade;

    public string Query
    {
        get;
        set => SetField(ref field, value ?? "");
    } = "";

    public bool IsSearching
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                SearchCommand.RaiseCanExecuteChanged();
        }
    }

    public bool IsInstalling
    {
        get;
        private set
        {
            if (SetField(ref field, value))
                RaiseCounts();
        }
    }

    /// <summary>What winget found for the last search, shown above the suggestions.</summary>
    public bool HasSearchResults { get; private set; }

    public int SelectedCount => _all.Count(r => r.IsSelected && r.CanSelect);

    public string InstallText => Strings.Format("install.selected", SelectedCount);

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

    /// <summary>Reads what is installed, the first time the view is shown.</summary>
    public async Task LoadAsync()
    {
        if (_loaded)
            return;

        _loaded = true;
        await using var activity = Activity.Begin(Strings.Get("install.activity.reading"),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);
        await MarkInstalledAsync().ConfigureAwait(true);
    }

    private async Task MarkInstalledAsync()
    {
        try
        {
            _installed = await _catalog.InstalledAsync().ConfigureAwait(true);
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = Strings.Format("appupdates.checkfailed", e.Message);
            return;
        }

        foreach (var row in _all)
            row.IsInstalled = _installed.Contains(row.Id);
        RaiseCounts();
    }

    private InstallRow Watch(InstallRow row)
    {
        row.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName is nameof(InstallRow.IsSelected) or nameof(InstallRow.State) or nameof(InstallRow.IsInstalled))
                RaiseCounts();
        };
        return row;
    }

    private void Filter()
    {
        var category = Categories.FirstOrDefault(c => c.IsSelected)?.Key;
        Rows.Clear();
        foreach (var row in _all.Where(r => category is null ? true : r.Category == category))
            Rows.Add(row);
    }

    private async Task SearchAsync()
    {
        var query = Query.Trim();
        if (query.Length < 2)
            return;

        IsSearching = true;
        Error = null;
        await using var activity = Activity.Begin(Strings.Format("install.activity.searching", query),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);
        try
        {
            var found = await _catalog.SearchAsync(query).ConfigureAwait(true);

            // Results go to the top, under their own heading, and are kept with the suggestions so a
            // tick survives switching category.
            _all.RemoveAll(r => r.Category == "search" && !r.IsSelected && r.State == AppUpdateState.Waiting);
            // In winget's order, a suggestion that matches included: searching "handbrake" puts
            // HandBrake first, not only the programs the suggestions did not have.
            foreach (var (name, id) in found.Take(30).Reverse())
            {
                var row = _all.FirstOrDefault(r => string.Equals(r.Id, id, StringComparison.OrdinalIgnoreCase))
                          ?? Watch(new InstallRow(id, name, null, "search") { IsInstalled = _installed.Contains(id) });
                _all.Remove(row);
                _all.Insert(0, row);
            }

            HasSearchResults = found.Count > 0;
            Raise(nameof(HasSearchResults));
            if (found.Count == 0)
                Notice = Strings.Format("install.search.none", query);

            foreach (var c in Categories)
                c.IsSelected = c.Key is null;
            Filter();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            Error = Strings.Format("install.search.failed", e.Message);
        }
        finally
        {
            IsSearching = false;
        }
    }

    private async Task InstallAsync()
    {
        var queue = _all.Where(r => r.IsSelected && r.CanSelect).ToList();
        if (queue.Count == 0)
            return;

        Error = null;
        Notice = null;
        _stop = new CancellationTokenSource();
        IsInstalling = true;
        await using var activity = Activity.Begin(Strings.Format(queue.Count == 1 ? "install.activity.one" : "install.activity.many", queue.Count),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);

        try
        {
            // Which way each installs: for every user where the program offers that, otherwise for
            // this account. Asked first, of winget, so the one prompt covers all that need it.
            var everyone = new HashSet<InstallRow>();
            for (var i = 0; i < queue.Count; i++)
            {
                activity.Report(i, queue.Count * 2, Strings.Format("install.step.how", queue[i].Name));
                if (await _catalog.ForEveryoneAsync(queue[i].Id).ConfigureAwait(true))
                    everyone.Add(queue[i]);
            }

            var together = queue.Where(r => everyone.Contains(r) != _winget.IsElevated).ToList();
            var alone = queue.Except(together).ToList();
            var position = 0;

            void Started(InstallRow row)
            {
                row.FailureText = null;
                row.State = AppUpdateState.Updating;
                activity.Report(queue.Count + position, queue.Count * 2,
                    Strings.Format("install.progress", ++position, queue.Count, row.Name));
            }

            if (together.Count > 0)
            {
                var given = await _winget.UpdateTogetherAsync(
                    [.. together.Select(r => Winget.InstallPrefix + r.Id)],
                    id => { if (together.FirstOrDefault(r => r.Id == id) is { } row) Started(row); },
                    result => { if (together.FirstOrDefault(r => r.Id == result.Id) is { } row) Finish(row, result); },
                    () => _stop.IsCancellationRequested).ConfigureAwait(true);

                foreach (var row in together.Where(r => r.State is AppUpdateState.Waiting or AppUpdateState.Updating))
                {
                    row.State = AppUpdateState.Failed;
                    row.FailureText = Strings.Get(given ? "appupdates.reason.unfinished" : "appupdates.reason.declined");
                }
            }

            foreach (var row in alone)
            {
                if (_stop.IsCancellationRequested)
                    break;

                Started(row);
                AppUpdateResult result;
                try
                {
                    result = await _winget.UpdateAsync(Winget.InstallPrefix + row.Id, CancellationToken.None).ConfigureAwait(true);
                }
                catch (Exception e) when (e is not OutOfMemoryException)
                {
                    result = new AppUpdateResult(row.Id, AppUpdateOutcome.Failed, e.Message);
                }

                Finish(row, result);
            }

            // Asked again, so a row says installed because winget now sees it, not because an
            // installer said so.
            activity.Step(Strings.Get("install.step.verify"));
            await MarkInstalledAsync().ConfigureAwait(true);
            foreach (var row in queue.Where(r => r.State is AppUpdateState.Updated && !r.IsInstalled))
            {
                row.State = AppUpdateState.Failed;
                row.FailureText = Strings.Get("install.reason.notseen");
                row.IsSelected = true;
            }

            foreach (var row in queue.Where(r => r.State is AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart or AppUpdateState.Failed))
            {
                try
                {
                    await _record(row, row.State != AppUpdateState.Failed).ConfigureAwait(true);
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                {
                    // History not being written is no reason to stop.
                }
            }
        }
        finally
        {
            IsInstalling = false;
        }

        var done = queue.Count(r => r.State is AppUpdateState.Updated or AppUpdateState.UpdatedNeedsRestart);
        var failed = queue.Count(r => r.State == AppUpdateState.Failed);
        Notice = failed == 0
            ? Strings.Format("install.done", done)
            : Strings.Format("install.done.some", done, failed);

        if (InstallsMade is { } handler)
            await handler().ConfigureAwait(true);
    }

    private static void Finish(InstallRow row, AppUpdateResult result)
    {
        row.State = result.Outcome switch
        {
            AppUpdateOutcome.Failed => AppUpdateState.Failed,
            AppUpdateOutcome.UpdatedNeedsRestart => AppUpdateState.UpdatedNeedsRestart,
            _ => AppUpdateState.Updated,
        };
        row.FailureText = result.Outcome == AppUpdateOutcome.Failed
            ? result.Message switch
            {
                { } m when m.StartsWith("in use:", StringComparison.Ordinal) => Strings.Format("appupdates.reason.inuse.named", m[7..]),
                { } m when m.StartsWith("installer:", StringComparison.Ordinal) => Strings.Format("appupdates.reason.installer", m[10..]),
                "busy" => Strings.Get("appupdates.reason.busy"),
                { Length: > 0 } m => m,
                _ => Strings.Format("appupdates.reason.code", $"0x{result.ExitCode:X8}"),
            }
            : null;
        row.IsSelected = result.Outcome == AppUpdateOutcome.Failed;
    }

    private void RaiseCounts()
    {
        Raise(nameof(SelectedCount));
        Raise(nameof(InstallText));
        InstallCommand.RaiseCanExecuteChanged();
        StopCommand.RaiseCanExecuteChanged();
    }

    public void RefreshText()
    {
        var descriptions = AppCatalog.All.ToDictionary(a => a.Id, a => a.Description, StringComparer.OrdinalIgnoreCase);
        foreach (var row in _all)
            row.RefreshText(descriptions.GetValueOrDefault(row.Id));
        foreach (var category in Categories)
            category.RefreshText();
        RaiseCounts();
    }
}
