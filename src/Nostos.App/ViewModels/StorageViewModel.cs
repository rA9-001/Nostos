using System.Globalization;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Apps;
using Nostos.Win32.SystemCheck;

namespace Nostos.App.ViewModels;

/// <summary>Something drawn at a size in proportion to a number.</summary>
public interface IWeighted
{
    double Weight { get; }
}

/// <summary>Where the Storage view reads the machine. A test supplies drives that do not exist.</summary>
public interface IStorageSource
{
    IReadOnlyList<DriveFacts> Drives();
    IReadOnlyList<StoragePlace> Places();
    DiskTree Scan(DriveFacts drive, Action<long> found, CancellationToken cancel);

    /// <summary>Opens Explorer with the folder or file selected.</summary>
    void Reveal(string path);

    /// <summary>Empties one drive's Recycle Bin. True when it worked.</summary>
    bool EmptyRecycleBin(string root);

    /// <summary>Old installers and unplayed games, already chosen by <see cref="Core.SystemCheck.WorthALook"/>.</summary>
    IReadOnlyList<LookCandidate> WorthALook(DateTime nowUtc) => [];

    /// <summary>Moves one file to the Recycle Bin. True when it worked.</summary>
    bool Recycle(string path) => false;

    /// <summary>Asks the game's launcher to uninstall it; the launcher asks the user to confirm.</summary>
    void Uninstall(string gameId)
    {
    }

    /// <summary>Opens Windows' own Disk Cleanup, for what only it may remove.</summary>
    void OpenWindowsCleanup()
    {
    }
}

public sealed class LiveStorageSource : IStorageSource
{
    public static readonly LiveStorageSource Instance = new();

    public IReadOnlyList<DriveFacts> Drives() => Storage.ReadDrives();

    public IReadOnlyList<StoragePlace> Places() => StorageMap.Places();

    public DiskTree Scan(DriveFacts drive, Action<long> found, CancellationToken cancel)
        => DiskScan.Scan(drive.Root, parallel: drive.IsHardDisk == false, found, cancel);

    public bool EmptyRecycleBin(string root) => RecycleBin.Empty(root);

    public IReadOnlyList<LookCandidate> WorthALook(DateTime nowUtc) => WorthALookProbe.Read(nowUtc, ProgramRuns());

    /// <summary>
    /// When each program last ran, from the service, which alone may read Windows' Prefetch.
    /// Empty without the service, or with one too old to know the request.
    /// </summary>
    private static IReadOnlyList<(string, DateTime)> ProgramRuns()
    {
        try
        {
            return Task.Run(async () =>
            {
                await using var client = await Nostos.Ipc.OptimizerClient.ConnectAsync(1500).ConfigureAwait(false);
                return (await client.ProgramRunsAsync().ConfigureAwait(false)).Select(r => (r.Exe, r.LastRunUtc)).ToList();
            }).GetAwaiter().GetResult();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return [];
        }
    }

    public bool Recycle(string path) => Path.Exists(path) && RecycleBin.Send(path).Recycled;

    /// <summary>Disk Cleanup on the system drive; its "Clean up system files" button covers Windows.old and memory dumps.</summary>
    public void OpenWindowsCleanup()
    {
        var drive = (Path.GetPathRoot(Environment.SystemDirectory) ?? "C:").TrimEnd('\\');
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo(
                Path.Combine(Environment.SystemDirectory, "cleanmgr.exe"), $"/d {drive}") { UseShellExecute = false })?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // Disk Cleanup is gone on this build of Windows; Settings > Storage does the same.
        }
    }

    /// <summary>Steam's own uninstall, by its documented link; a game id that is not a Steam number opens nothing.</summary>
    public void Uninstall(string gameId)
    {
        if (!gameId.StartsWith("steam:", StringComparison.Ordinal) || !uint.TryParse(gameId[6..], NumberStyles.None, CultureInfo.InvariantCulture, out var app))
            return;
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo($"steam://uninstall/{app}") { UseShellExecute = true })?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // Steam is not installed any more; nothing to uninstall it with.
        }
    }

    public void Reveal(string path)
    {
        if (!Path.Exists(path))
            return;

        // Explorer takes "/select," and the path as one argument, quoted only around the path.
        // A path cannot contain a quote, so there is nothing in it to escape.
        var start = new System.Diagnostics.ProcessStartInfo("explorer.exe", $"/select,\"{path}\"") { UseShellExecute = false };
        try
        {
            System.Diagnostics.Process.Start(start)?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
            // No Explorer. The path is in the row to read.
        }
    }
}

/// <summary>
/// The Storage view of the Apps page: what each drive is filled with, and a table of the
/// largest things on it -- programs, folders and files in one list, with every folder open to
/// be looked into.
///
/// All of it comes from one scan of the drive, made when the view is first opened.
/// </summary>
public sealed class StorageViewModel : ObservableObject
{
    /// <summary>Rows past this are not what anybody came to see; the last row says how many there are.</summary>
    private const int MaxRows = 50;

    private readonly Func<IReadOnlyList<AppItemViewModel>> _apps;
    private readonly Func<Task> _appsMeasured;
    private readonly IStorageSource _source;
    private readonly Dictionary<string, StorageMap> _maps = new(StringComparer.OrdinalIgnoreCase);
    private readonly List<StorageEntry> _path = [];
    private IReadOnlyList<DriveFacts> _facts = [];
    private CancellationTokenSource? _cancel;
    private string? _drive;
    private StoragePart? _part;

    /// <param name="apps">Every program the Apps page lists.</param>
    /// <param name="appsMeasured">The list's own folder walk, to wait for rather than compete with.</param>
    /// <param name="show">Shows a program in the list.</param>
    public StorageViewModel(
        Func<IReadOnlyList<AppItemViewModel>> apps, Func<Task> appsMeasured, Action<AppItemViewModel> show,
        IStorageSource? source = null)
    {
        _apps = apps;
        _appsMeasured = appsMeasured;
        _source = source ?? LiveStorageSource.Instance;

        OpenCommand = Command<StorageRow>(row =>
        {
            if (!row.CanOpen)
                return;
            _path.Add(row.Entry);
            Rebuild();
        });
        FilterCommand = Command<DrivePart>(part =>
        {
            _drive = part.Root;
            _part = part.Part;
            _path.Clear();
            Rebuild();
        });
        GoToCommand = Command<StorageStep>(step =>
        {
            _path.RemoveRange(step.Depth, _path.Count - step.Depth);
            Rebuild();
        });
        RevealCommand = Command<StorageRow>(row => _source.Reveal(row.Entry.Path));
        ManageCommand = Command<StorageRow>(row =>
        {
            if (row.App is { } app)
                show(app);
        });

        // Two clicks: this one cannot be undone, and it takes the uninstaller's undo with it.
        EmptyBinCommand = Command<StorageRow>(row =>
        {
            if (row.IsRecycleBin)
                EmptyingBin = row;
        });
        CancelEmptyCommand = new AsyncCommand(() =>
        {
            EmptyingBin = null;
            return Task.CompletedTask;
        });
        ConfirmEmptyCommand = new AsyncCommand(EmptyBinAsync);

        RevealLookCommand = Command<LookRow>(row => _source.Reveal(row.Item.Path));
        UninstallLookCommand = Command<LookRow>(row =>
        {
            if (row.Item.Id is { } id)
                _source.Uninstall(id);
        });
        // Two clicks for all of them at once: each can be put back from the bin, but it is a lot to put back.
        RecycleAllCommand = new AsyncCommand(() =>
        {
            IsConfirmingRecycleAll = BinRows.Any();
            return Task.CompletedTask;
        });
        CancelRecycleAllCommand = new AsyncCommand(() =>
        {
            IsConfirmingRecycleAll = false;
            return Task.CompletedTask;
        });
        ConfirmRecycleAllCommand = new AsyncCommand(RecycleAllAsync);
        ShowProgramLookCommand = Command<LookRow>(row =>
        {
            if (row.IsProgram && _apps().FirstOrDefault(a => a.Id == row.Item.Id) is { } app)
                show(app);
        });
        WindowsCleanupLookCommand = Command<LookRow>(row =>
        {
            if (row.IsWindows)
                _source.OpenWindowsCleanup();
        });
        RecycleLookCommand = new AsyncCommand(async p =>
        {
            if (p is not LookRow { IsFile: true } row)
                return;
            var moved = await Task.Run(() => _source.Recycle(row.Item.Path)).ConfigureAwait(true);
            Notice = Strings.Format(moved ? "storage.look.recycled" : "storage.look.notrecycled", row.Name);
            if (moved)
                Looks = [.. Looks.Where(l => l != row)];
        });
    }

    // ------------------------------------------------------------------ worth a look

    public AsyncCommand RevealLookCommand { get; }
    public AsyncCommand RecycleLookCommand { get; }
    public AsyncCommand UninstallLookCommand { get; }
    public AsyncCommand WindowsCleanupLookCommand { get; }
    public AsyncCommand ShowProgramLookCommand { get; }
    public AsyncCommand RecycleAllCommand { get; }
    public AsyncCommand CancelRecycleAllCommand { get; }
    public AsyncCommand ConfirmRecycleAllCommand { get; }

    private IEnumerable<LookRow> BinRows => Looks.Where(l => l.IsFile && l.Item.IsSure);

    /// <summary>More than one item can go to the bin, so a button for all of them is worth its place.</summary>
    public bool CanRecycleAll => BinRows.Count() > 1;

    public string RecycleAllText => Strings.Format("storage.look.all", BinRows.Count(), AppItemViewModel.Format(BinRows.Sum(l => l.Item.Bytes)));

    public string RecycleAllQuestion => Strings.Format("storage.look.all.question", BinRows.Count(), AppItemViewModel.Format(BinRows.Sum(l => l.Item.Bytes)));

    public bool IsConfirmingRecycleAll
    {
        get;
        private set => SetField(ref field, value);
    }

    private async Task RecycleAllAsync()
    {
        IsConfirmingRecycleAll = false;
        var rows = BinRows.ToList();
        var moved = await Task.Run(() => rows.Where(r => _source.Recycle(r.Item.Path)).ToList()).ConfigureAwait(true);
        Looks = [.. Looks.Except(moved)];
        Notice = moved.Count == rows.Count
            ? Strings.Format("storage.look.all.done", moved.Count, AppItemViewModel.Format(moved.Sum(r => r.Item.Bytes)))
            : Strings.Format("storage.look.all.partly", moved.Count, rows.Count);
    }

    /// <summary>Space most likely wasted: old installers in Downloads, games not played for months.</summary>
    public IReadOnlyList<LookRow> Looks
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(HasLooks));
                Raise(nameof(LooksSummary));
                Raise(nameof(CanRecycleAll));
                Raise(nameof(RecycleAllText));
                Raise(nameof(RecycleAllQuestion));
            }
        }
    } = [];

    public bool HasLooks => Looks.Count > 0;

    public string LooksSummary => Strings.Format("storage.look.summary", AppItemViewModel.Format(Looks.Sum(l => l.Item.Bytes)));

    private static LookRow Row(LookCandidate c)
    {
        var when = c.LastUsedUtc?.ToLocalTime().ToString("d", CultureInfo.CurrentCulture) ?? "";
        var name = c.Kind switch
        {
            LookKind.WindowsOld => Strings.Get("storage.look.windowsold.name"),
            LookKind.MemoryDump => Strings.Get("storage.look.memorydump.name"),
            _ => c.Name,
        };
        return new LookRow(c, name,
            Strings.Format("storage.look." + c.Kind.ToString().ToLowerInvariant() + (c.Kind == LookKind.UnusedProgram ? "." + c.About : ""),
                when, c.About ?? ""),
            AppItemViewModel.Format(c.Bytes));
    }


    /// <summary>The window's activity panel, where what this page is doing shows from anywhere.</summary>
    public ActivityTracker Activity { get; set; } = new();

    public AsyncCommand EmptyBinCommand { get; }
    public AsyncCommand CancelEmptyCommand { get; }
    public AsyncCommand ConfirmEmptyCommand { get; }

    /// <summary>The Recycle Bin row whose emptying is waiting to be confirmed.</summary>
    public StorageRow? EmptyingBin
    {
        get;
        private set
        {
            if (SetField(ref field, value))
            {
                Raise(nameof(IsConfirmingEmpty));
                Raise(nameof(EmptyQuestion));
            }
        }
    }

    public bool IsConfirmingEmpty => EmptyingBin is not null;

    public string EmptyQuestion => EmptyingBin is { } row
        ? Strings.Format("storage.bin.question", row.SizeText, Path.GetPathRoot(row.Entry.Path)?.TrimEnd('\\') ?? "")
        : "";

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

    private async Task EmptyBinAsync()
    {
        if (EmptyingBin is not { } row || Path.GetPathRoot(row.Entry.Path) is not { Length: > 0 } root)
            return;

        EmptyingBin = null;
        Notice = null;
        bool emptied;
        await using (Activity.Begin(Strings.Format("storage.bin.emptying", root.TrimEnd('\\'), row.SizeText),
                         page: MainWindowViewModel.AppsTab, holdsRefresh: false))
        {
            emptied = await Task.Run(() => _source.EmptyRecycleBin(root)).ConfigureAwait(true);
        }

        Notice = emptied
            ? Strings.Format("storage.bin.emptied", row.SizeText)
            : Strings.Get("storage.bin.failed");

        // Read again, so the row and the drive's bar say what is there now.
        await LoadAsync().ConfigureAwait(true);
    }

    private static AsyncCommand Command<T>(Action<T> action) where T : class => new(p =>
    {
        if (p is T item)
            action(item);
        return Task.CompletedTask;
    });

    /// <summary>Looks inside a folder.</summary>
    public AsyncCommand OpenCommand { get; }

    /// <summary>Shows one part of a drive, or all of it.</summary>
    public AsyncCommand FilterCommand { get; }

    /// <summary>Goes back up to a step of the path.</summary>
    public AsyncCommand GoToCommand { get; }

    public AsyncCommand RevealCommand { get; }

    /// <summary>Finds a program in the list, where it can be removed.</summary>
    public AsyncCommand ManageCommand { get; }

    public IReadOnlyList<DriveViewModel> Drives { get; private set => SetField(ref field, value); } = [];

    public IReadOnlyList<StorageRow> Rows { get; private set => SetField(ref field, value); } = [];

    /// <summary>Where the table is: the drive, the part, and each folder gone into.</summary>
    public IReadOnlyList<StorageStep> Steps { get; private set => SetField(ref field, value); } = [];

    public string TotalText { get; private set => SetField(ref field, value); } = "";

    public bool HasRows => Rows.Count > 0;

    public bool IsMeasuring { get; private set => SetField(ref field, value); }

    /// <summary>How far the scan is, from 0 to 1, by the space it has accounted for.</summary>
    public double Progress { get; private set => SetField(ref field, value); }

    public string ProgressText { get; private set => SetField(ref field, value); } = "";

    /// <summary>Scans again. A run already going is dropped.</summary>
    public async Task LoadAsync()
    {
        _cancel?.Cancel();
        var cancel = _cancel = new CancellationTokenSource();
        _maps.Clear();
        _path.Clear();
        _part = null;
        Progress = 0;
        ProgressText = "";
        IsMeasuring = true;

        await using var activity = Activity.Begin(Strings.Get("storage.activity.reading"),
            page: MainWindowViewModel.AppsTab, holdsRefresh: false);
        try
        {
            // The totals first: they are instant, and the bars have something to fill.
            _facts = await Task.Run(_source.Drives, cancel.Token).ConfigureAwait(true);
            _drive = _facts.FirstOrDefault(d => d.IsSystem)?.Root ?? _facts.FirstOrDefault()?.Root;
            Rebuild();

            // Worth a look alongside the scan rather than before it: it reads Downloads, the
            // game libraries and Prefetch, and the drive's table should not wait for any of it.
            var appsReady = _appsMeasured();
            var looks = LoadLooksAsync(appsReady, cancel.Token);
            var places = await Task.Run(_source.Places, cancel.Token).ConfigureAwait(true);

            // The drive being looked at first, so its table is not waiting for a backup disk.
            foreach (var drive in _facts.OrderByDescending(d => d.Root == _drive).ToList())
            {
                var used = Math.Max(1, drive.TotalBytes - drive.FreeBytes);
                long found = 0;
                var scan = Task.Run(() => _source.Scan(drive, bytes => Interlocked.Add(ref found, bytes), cancel.Token), cancel.Token);

                while (!scan.IsCompleted)
                {
                    Progress = Math.Min(1, (double)Interlocked.Read(ref found) / used);
                    ProgressText = Strings.Format("storage.scanning", drive.Root.TrimEnd('\\'),
                        AppItemViewModel.Format(Math.Max(1, Interlocked.Read(ref found))), AppItemViewModel.Format(used));
                    activity.Report(Progress, Strings.Format("storage.activity.step", drive.Root.TrimEnd('\\'),
                        AppItemViewModel.Format(Math.Clamp(Interlocked.Read(ref found), 1, used)), AppItemViewModel.Format(used)));
                    await Task.WhenAny(scan, Task.Delay(150, cancel.Token)).ConfigureAwait(true);
                }

                var tree = await scan.ConfigureAwait(true);
                await appsReady.ConfigureAwait(true);
                cancel.Token.ThrowIfCancellationRequested();
                _maps[drive.Root] = new StorageMap(tree, _apps().Select(a => a.Location?.Path).OfType<string>(), places, used);
                Rebuild();
            }

            await looks.ConfigureAwait(true);
        }
        catch (OperationCanceledException)
        {
            // A newer run has taken over, and owns IsMeasuring now.
            return;
        }

        IsMeasuring = false;
    }

    public void Stop() => _cancel?.Cancel();

    private async Task LoadLooksAsync(Task appsReady, CancellationToken cancel)
    {
        await appsReady.ConfigureAwait(true);
        var found = await Task.Run(() => _source.WorthALook(DateTime.UtcNow), cancel).ConfigureAwait(true);
        cancel.ThrowIfCancellationRequested();
        Looks = [.. found.Select(Row)];
    }

    private void Rebuild()
    {
        Drives = [.. _facts.Select(f => new DriveViewModel(f, _maps.GetValueOrDefault(f.Root), f.Root == _drive, _part))];

        if (_drive is null || !_maps.TryGetValue(_drive, out var map))
        {
            Rows = [];
            Steps = [];
            TotalText = "";
            Raise(nameof(HasRows));
            return;
        }

        var entries = _path.Count > 0 ? map.Inside(_path[^1])
            : _part is { } part ? [.. map.Entries.Where(e => e.Part == part)]
            : map.Entries;

        var programs = _apps().Where(a => a.Location is not null)
            .DistinctBy(a => a.Location!.Path, StringComparer.OrdinalIgnoreCase)
            .ToDictionary(a => a.Location!.Path, StringComparer.OrdinalIgnoreCase);
        var total = _facts.First(f => f.Root == _drive).TotalBytes;
        var largest = entries.Count > 0 ? entries[0].Bytes : 0;

        StorageRow Row(StorageEntry e) => new(e,
            e.Part == StoragePart.Programs && _path.Count == 0 ? programs.GetValueOrDefault(e.Path) : null, largest, total);

        // The lines that stand for many small things go into the one at the end.
        var single = entries.Where(e => e.Items == 0).ToList();
        var rows = single.Take(MaxRows).Select(Row).ToList();
        var restItems = entries.Sum(e => e.Items) + Math.Max(0, single.Count - MaxRows);
        if (restItems > 0)
        {
            var bytes = entries.Where(e => e.Items > 0).Sum(e => e.Bytes) + single.Skip(MaxRows).Sum(e => e.Bytes);
            rows.Add(Row(new StorageEntry(_part ?? StoragePart.Other, "", null, bytes) { Items = restItems }));
        }

        Rows = rows;
        Steps = BuildSteps();
        TotalText = AppItemViewModel.Format(entries.Sum(e => e.Bytes));
        Raise(nameof(HasRows));
    }

    private List<StorageStep> BuildSteps()
    {
        var first = _drive!.TrimEnd('\\') + "  ·  " + (_part is { } p ? DrivePart.NameOf(p) : Strings.Get("storage.everything"));
        var steps = new List<StorageStep> { new(first, 0, _path.Count == 0) };
        for (var i = 0; i < _path.Count; i++)
            steps.Add(new StorageStep(Path.GetFileName(_path[i].Path), i + 1, i == _path.Count - 1));

        return steps;
    }

    public void RefreshText() => Rebuild();
}

/// <summary>One step of the path above the table.</summary>
public sealed record StorageStep(string Name, int Depth, bool IsLast)
{
    public bool IsLink => !IsLast;
    public bool HasSeparator => Depth > 0;
}

/// <summary>One drive: its bar, and the figures under it, which choose what the table shows.</summary>
public sealed class DriveViewModel
{
    public DriveViewModel(DriveFacts facts, StorageMap? map, bool isShown, StoragePart? shown)
    {
        var used = Math.Max(0, facts.TotalBytes - facts.FreeBytes);

        DrivePart Make(StoragePart part) => new(facts.Root, part,
            map?.Entries.Where(e => e.Part == part).Sum(e => e.Bytes) ?? 0, facts.TotalBytes, isShown && shown == part);

        var parts = map is null ? [] : Enum.GetValues<StoragePart>().Select(Make).Where(p => p.Bytes > 0).ToList();
        var everything = new DrivePart(facts.Root, null, used, facts.TotalBytes, isShown && shown is null);
        var free = new DrivePart(facts.Root, null, facts.FreeBytes, facts.TotalBytes, false) { IsFree = true };

        Parts = map is null ? [] : [everything, .. parts];
        Blocks = map is null ? [everything, free] : [.. parts, free];
        Name = facts.Root.TrimEnd('\\');
        KindText = facts.IsHardDisk switch
        {
            true => Strings.Get("storage.kind.hdd"),
            false => Strings.Get("storage.kind.ssd"),
            null => "",
        };
        FreeText = Strings.Format("storage.free", AppItemViewModel.Format(facts.FreeBytes), AppItemViewModel.Format(facts.TotalBytes));
        UsedText = facts.TotalBytes > 0
            ? Strings.Format("storage.used", (int)Math.Round(100.0 * used / facts.TotalBytes))
            : "";
        Description = $"{Name} {FreeText}. " + string.Join(", ", parts.Select(p => p.Tip));
    }

    public string Name { get; }
    public string KindText { get; }
    public string FreeText { get; }
    public string UsedText { get; }

    /// <summary>The whole bar in words, for a screen reader.</summary>
    public string Description { get; }

    /// <summary>Everything, then each part: the filters.</summary>
    public IReadOnlyList<DrivePart> Parts { get; }

    /// <summary>What the bar is drawn from, the free space last.</summary>
    public IReadOnlyList<DrivePart> Blocks { get; }
}

/// <summary>One part of a drive. A null part is all of what is used, or what is free.</summary>
public sealed class DrivePart(string root, StoragePart? part, long bytes, long total, bool isShown) : IWeighted
{
    /// <summary>
    /// Checked for colour blindness and for contrast on the app's own card colour. A part keeps
    /// its colour on every drive and in every row, whichever parts are shown.
    /// </summary>
    private static readonly Dictionary<StoragePart, IBrush> Colours = new()
    {
        [StoragePart.Programs] = Brush.Parse("#3987E5"),
        [StoragePart.Windows] = Brush.Parse("#D95926"),
        [StoragePart.Personal] = Brush.Parse("#199E70"),
        [StoragePart.ProgramData] = Brush.Parse("#C98500"),
        [StoragePart.Other] = Brush.Parse("#66738C"),
    };

    private static readonly IBrush All = Brush.Parse("#93A0B8");
    private static readonly IBrush Free = Brush.Parse("#262D3F");

    public static IBrush ColourOf(StoragePart part) => Colours[part];

    public static string NameOf(StoragePart part) => Strings.Get($"storage.part.{part.ToString().ToLowerInvariant()}");

    public string Root { get; } = root;
    public StoragePart? Part { get; } = part;
    public bool IsFree { get; init; }
    public bool IsShown { get; } = isShown;
    public long Bytes { get; } = bytes;
    public double Weight => Bytes;
    public IBrush Fill => Part is { } p ? Colours[p] : IsFree ? Free : All;
    public string Name => Part is { } p ? NameOf(p) : Strings.Get(IsFree ? "storage.part.free" : "storage.everything");
    public string SizeText => AppItemViewModel.Format(Bytes);

    public string Explanation => Part is { } p
        ? Strings.Get($"storage.part.{p.ToString().ToLowerInvariant()}.what")
        : IsFree ? "" : Strings.Get("storage.everything.what");

    public string Tip => string.Create(CultureInfo.CurrentCulture,
        $"{Name}: {SizeText} ({(total > 0 ? 100.0 * Bytes / total : 0):0.#} %)");
}

/// <summary>One row of the table.</summary>
public sealed class StorageRow(StorageEntry entry, AppItemViewModel? app, long largest, long total)
{
    public StorageEntry Entry { get; } = entry;

    /// <summary>The program this is, when it is one.</summary>
    public AppItemViewModel? App { get; } = app;

    public bool IsProgram => App is not null;
    public Bitmap? Icon => App?.Icon;
    public bool HasIcon => Icon is not null;
    public bool IsFile => !HasIcon && Entry.Node is { IsFile: true };
    public bool IsFolder => !HasIcon && !IsFile;

    /// <summary>There is something inside worth a row.</summary>
    public bool CanOpen => Entry.Node is { IsFile: false, Children.Count: > 0 };

    public bool HasPath => Entry.Path.Length > 0;

    /// <summary>A drive's Recycle Bin, which can be emptied from its row.</summary>
    public bool IsRecycleBin => App is null && HasPath
        && string.Equals(Path.GetFileName(Entry.Path), "$Recycle.Bin", StringComparison.OrdinalIgnoreCase);

    /// <summary>Names Windows gives things that nobody should have to look up. The path stays under them.</summary>
    private static readonly Dictionary<string, string> KnownNames = new(StringComparer.OrdinalIgnoreCase)
    {
        ["pagefile.sys"] = "storage.row.pagefile",
        ["hiberfil.sys"] = "storage.row.hiberfil",
        ["swapfile.sys"] = "storage.row.swapfile",
        ["$Recycle.Bin"] = "storage.row.recyclebin",
    };

    private static readonly string TempFolder = Path.GetTempPath().TrimEnd('\\');

    public string Name
    {
        get
        {
            if (App is not null)
                return App.Name;
            if (Entry.Items > 0)
                return Strings.Format("storage.row.small", Entry.Items);
            if (!HasPath)
                return Strings.Get("storage.row.unread");

            var name = Path.GetFileName(Entry.Path);
            if (string.Equals(Entry.Path, TempFolder, StringComparison.OrdinalIgnoreCase))
                return Strings.Get("storage.row.temp");

            return KnownNames.TryGetValue(name, out var key) ? Strings.Get(key) : name;
        }
    }

    public string Detail => HasPath ? Entry.Path
        : Entry.Items > 0 ? Strings.Get("storage.row.small.what")
        : Strings.Get("storage.row.unread.what");

    public string SizeText => AppItemViewModel.Format(Entry.Bytes);

    public string ShareText => total > 0
        ? string.Create(CultureInfo.CurrentCulture, $"{100.0 * Entry.Bytes / total:0.0} %")
        : "";

    /// <summary>Against the largest row shown, so the bars compare the rows with each other.</summary>
    public double Fraction => largest > 0 ? Math.Clamp((double)Entry.Bytes / largest, 0, 1) : 0;

    public string PartName => DrivePart.NameOf(Entry.Part);

    public IBrush Fill => DrivePart.ColourOf(Entry.Part);
}

/// <summary>One item on the "worth a look" card.</summary>
public sealed record LookRow(LookCandidate Item, string Name, string Detail, string SizeText)
{
    /// <summary>A Steam game, which Steam's own uninstall link can remove; other launchers have none.</summary>
    public bool IsGame => Item.Kind == LookKind.Game && Item.Id?.StartsWith("steam:", StringComparison.Ordinal) == true;

    /// <summary>Goes to the Recycle Bin: every file and folder except what only Windows may remove.</summary>
    public bool IsFile => Item.GoesToBin;

    public bool IsWindows => Item.NeedsWindowsCleanup;

    /// <summary>An installed program: removed through the Apps page's own uninstall.</summary>
    public bool IsProgram => Item.Kind == LookKind.UnusedProgram;

    public bool CanReveal => !IsProgram;
}
