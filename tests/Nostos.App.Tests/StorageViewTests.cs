using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Apps;

namespace Nostos.App.Tests;

/// <summary>
/// The Storage view of the Apps page, over a drive that does not exist. A table of what fills a
/// disk is only worth having if it adds up and every byte is in it once, so that is most of
/// what is held here.
/// </summary>
public sealed class StorageViewTests : IDisposable
{
    public StorageViewTests() => Strings.Language = Language.English;

    public void Dispose() => Strings.Language = Language.English;

    private const long Gb = 1024L * 1024 * 1024;

    private static DiskNode File(string name, long gigabytes) => new(name, gigabytes * Gb, true, []);

    private static DiskNode Folder(string name, params DiskNode[] children) => Folder(name, 0, 0, children);

    private static DiskNode Folder(string name, int smallItems, long smallGb, params DiskNode[] children) => new(
        name, children.Sum(c => c.Bytes) + smallGb * Gb, false, [.. children.OrderByDescending(c => c.Bytes)], smallItems, smallGb * Gb);

    /// <summary>A drive with 400 GB in it, of which Windows says 410 are used.</summary>
    private static DiskTree Tree() => new(@"C:\", Folder(@"C:\",
        Folder("Windows", Folder("WinSxS", File("a.dll", 20)), Folder("System32", File("b.dll", 15))),
        File("pagefile.sys", 10),
        Folder("Program Files",
            Folder("Steam", Folder("steamapps", Folder("common", Folder("Game", File("game.pak", 120))), File("cache.bin", 2)), File("steam.dll", 3)),
            Folder("Unregistered", File("tool.exe", 5))),
        Folder("Users",
            Folder("me",
                Folder("Videos", Folder("Holiday", File("beach.mp4", 70)), File("clip.mp4", 10)),
                Folder("Documents", File("thesis.docx", 1), Folder("Old game", File("old.exe", 9))),
                Folder("AppData",
                    Folder("Local", 30, 1, Folder("Docker", File("disk.vhdx", 60)), Folder("Chat", File("chat.exe", 4))),
                    Folder("Roaming", Folder("Editor", File("cache", 20)))),
                Folder("Projects", File("big.iso", 25))),
            Folder("other", File("x", 5))),
        Folder("Stuff", 500, 2, File("backup.zip", 18))));

    private sealed class FakeSource : IStorageSource
    {
        public List<string> Revealed { get; } = [];
        public int Scans { get; private set; }

        public IReadOnlyList<DriveFacts> Drives() => [new(@"C:\", false, 1000 * Gb, 590 * Gb, true)];

        public IReadOnlyList<StoragePlace> Places() =>
        [
            new(StoragePart.Windows, @"C:\Windows", Open: 1),
            new(StoragePart.Windows, @"C:\pagefile.sys"),
            new(StoragePart.Windows, @"C:\hiberfil.sys"),
            new(StoragePart.Personal, @"C:\Users\me\Videos"),
            new(StoragePart.Personal, @"C:\Users\me\Documents"),
            new(StoragePart.ProgramData, @"C:\Users\me\AppData", Open: 2),
            new(StoragePart.Other, @"C:\Program Files", Open: 1),
            new(StoragePart.Other, @"C:\Users", Open: 1),
            new(StoragePart.Other, @"C:\Users\me", Open: 1),
        ];

        public DiskTree Scan(DriveFacts drive, Action<long> found, CancellationToken cancel)
        {
            Scans++;
            return Tree();
        }

        public void Reveal(string path) => Revealed.Add(path);

        public List<string> Emptied { get; } = [];

        public bool EmptyRecycleBin(string root)
        {
            Emptied.Add(root);
            return true;
        }

        public List<string> Recycled { get; } = [];
        public List<string> Uninstalled { get; } = [];

        public IReadOnlyList<LookCandidate> WorthALook(DateTime nowUtc) =>
        [
            new(LookKind.Game, "Old Game", @"D:\SteamLibrary\steamapps\common\Old Game", 60 * Gb, nowUtc.AddDays(-200), "steam:440"),
            new(LookKind.Installer, "setup.exe", @"C:\Users\me\Downloads\setup.exe", Gb / 2, nowUtc.AddDays(-60)),
        ];

        public bool Recycle(string path)
        {
            Recycled.Add(path);
            return true;
        }

        public void Uninstall(string gameId) => Uninstalled.Add(gameId);
    }

    private static AppItemViewModel App(string name, string folder) => new(
        new InstalledApp("machine:" + name, name, AppSource.Machine), _ => Task.CompletedTask, default,
        new AppLocation(folder, FolderOrigin.Recorded));

    private static readonly AppItemViewModel[] Apps =
    [
        App("Steam", @"C:\Program Files\Steam"),
        App("The Game", @"C:\Program Files\Steam\steamapps\common\Game"),
        App("Old Game", @"C:\Users\me\Documents\Old game"),
        App("Chat", @"C:\Users\me\AppData\Local\Chat"),
        App("Elsewhere", @"D:\Elsewhere"),
    ];

    private static async Task<(StorageViewModel View, FakeSource Source, List<AppItemViewModel> Shown)> Load()
    {
        var source = new FakeSource();
        var shown = new List<AppItemViewModel>();
        var view = new StorageViewModel(() => Apps, () => Task.CompletedTask, shown.Add, source);
        await view.LoadAsync();
        return (view, source, shown);
    }

    private static long Size(StorageViewModel view, string name) => view.Rows.Single(r => r.Name == name).Entry.Bytes / Gb;

    private static DrivePart Part(StorageViewModel view, StoragePart? part) => view.Drives[0].Parts.Single(p => p.Part == part);

    // ------------------------------------------------------------------ the split

    [Fact]
    public async Task Programs_folders_and_files_are_in_one_table_largest_first()
    {
        var (view, _, _) = await Load();

        Assert.Equal(["The Game", "Videos", "Docker"], view.Rows.Take(3).Select(r => r.Name));
        Assert.Equal(view.Rows.Take(view.Rows.Count - 1).Select(r => r.Entry.Bytes).OrderDescending(),
            view.Rows.Take(view.Rows.Count - 1).Select(r => r.Entry.Bytes));
        Assert.Equal("Paging file", view.Rows.Single(r => r.Entry.Path == @"C:\pagefile.sys").Name);
        Assert.False(view.IsMeasuring);
    }

    [Fact]
    public async Task Every_byte_is_in_one_row_and_the_table_comes_to_what_is_used()
    {
        var (view, _, _) = await Load();

        Assert.Equal(410, view.Rows.Sum(r => r.Entry.Bytes) / Gb);
        Assert.Equal("410 GB", view.TotalText);
        Assert.Equal(410, view.Drives[0].Parts.Where(p => p.Part is not null).Sum(p => p.Bytes) / Gb);
        Assert.Equal(1000, view.Drives[0].Blocks.Sum(p => p.Bytes) / Gb);

        // What Windows counts and the scan could not see.
        Assert.Equal(10, Size(view, "Could not be read"));
    }

    [Fact]
    public async Task A_program_is_a_program_wherever_it_is_and_never_counted_twice()
    {
        var (view, _, _) = await Load();

        // The game lives in Steam's folder, another in Documents, and a third in AppData.
        Assert.Equal((120, 5, 9, 4), (Size(view, "The Game"), Size(view, "Steam"), Size(view, "Old Game"), Size(view, "Chat")));
        Assert.Equal(138, Part(view, StoragePart.Programs).Bytes / Gb);
        Assert.Equal(81, Part(view, StoragePart.Personal).Bytes / Gb);
        Assert.Equal(81, Part(view, StoragePart.ProgramData).Bytes / Gb);
        Assert.Equal(45, Part(view, StoragePart.Windows).Bytes / Gb);
        Assert.DoesNotContain(view.Rows, r => r.Name is "Elsewhere" or "Program Files" or "Users" or "AppData" or "Local");
        Assert.Equal((5, 25, 20), (Size(view, "Unregistered"), Size(view, "Projects"), Size(view, "Stuff")));
    }

    // ------------------------------------------------------------------ getting around

    [Fact]
    public async Task A_part_filters_the_table_and_a_folder_opens_with_a_way_back()
    {
        var (view, _, _) = await Load();
        Assert.True(Part(view, null).IsShown);

        await view.FilterCommand.ExecuteAsync(Part(view, StoragePart.Personal));
        Assert.Equal(["Videos", "thesis.docx"], view.Rows.Select(r => r.Name));
        Assert.True(Part(view, StoragePart.Personal).IsShown);

        await view.OpenCommand.ExecuteAsync(view.Rows[0]);
        Assert.Equal(["Holiday", "clip.mp4"], view.Rows.Select(r => r.Name));
        await view.OpenCommand.ExecuteAsync(view.Rows[0]);
        Assert.Equal(["C:  ·  Your files", "Videos", "Holiday"], view.Steps.Select(s => s.Name));
        Assert.True(view.Rows.Single().IsFile);
        Assert.False(view.Rows.Single().CanOpen);

        await view.OpenCommand.ExecuteAsync(view.Rows[0]);   // a file: nothing to open
        Assert.Equal(3, view.Steps.Count);

        await view.GoToCommand.ExecuteAsync(view.Steps[1]);
        Assert.Equal("Holiday", view.Rows[0].Name);
        await view.GoToCommand.ExecuteAsync(view.Steps[0]);
        Assert.Equal("Videos", view.Rows[0].Name);
        await view.FilterCommand.ExecuteAsync(Part(view, null));
        Assert.Equal("The Game", view.Rows[0].Name);
    }

    [Fact]
    public async Task Inside_a_program_the_rows_still_come_to_the_programs_own_size()
    {
        var (view, _, _) = await Load();

        await view.OpenCommand.ExecuteAsync(view.Rows.Single(r => r.Name == "Steam"));

        Assert.Equal("5 GB", view.TotalText);
        Assert.Equal((3, 2), (Size(view, "steam.dll"), Size(view, "steamapps")));
    }

    [Fact]
    public async Task Small_things_share_the_last_row_and_it_cannot_be_opened_or_shown()
    {
        var (view, _, _) = await Load();
        await view.FilterCommand.ExecuteAsync(Part(view, StoragePart.ProgramData));

        var last = view.Rows[^1];
        Assert.Equal("30 smaller items", last.Name);
        Assert.Equal("1 GB", last.SizeText);
        Assert.False(last.CanOpen || last.HasPath || last.IsProgram);
    }

    [Fact]
    public async Task A_program_leads_to_the_list_and_anything_with_a_path_to_Explorer()
    {
        var (view, source, shown) = await Load();

        var game = view.Rows.Single(r => r.Name == "The Game");
        Assert.True(game.IsProgram);
        await view.ManageCommand.ExecuteAsync(game);
        await view.RevealCommand.ExecuteAsync(game);
        await view.ManageCommand.ExecuteAsync(view.Rows.Single(r => r.Name == "Videos"));

        Assert.Equal("The Game", Assert.Single(shown).Name);
        Assert.Equal([@"C:\Program Files\Steam\steamapps\common\Game"], source.Revealed);
    }

    [Fact]
    public async Task A_language_change_rewrites_the_table_where_it_is()
    {
        var (view, source, _) = await Load();
        await view.FilterCommand.ExecuteAsync(Part(view, StoragePart.Windows));

        Strings.Language = Language.German;
        view.RefreshText();

        Assert.Equal("C:  ·  Windows", view.Steps[0].Name);
        Assert.Contains(view.Rows, r => r.Name == "Auslagerungsdatei");
        Assert.Equal("Ihre Dateien", Part(view, StoragePart.Personal).Name);
        Assert.Equal(1, source.Scans);
        foreach (var part in view.Drives[0].Parts)
            Assert.DoesNotContain("storage.", part.Name + part.Explanation, StringComparison.Ordinal);
    }

    // ------------------------------------------------------------------ the scan itself

    [Fact]
    public void A_scan_adds_up_folders_keeps_what_is_large_and_does_not_follow_a_link()
    {
        var root = Directory.CreateTempSubdirectory("nostos-scan-").FullName;
        try
        {
            void Write(string path, int bytes)
            {
                path = Path.Combine(root, path);
                Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                System.IO.File.WriteAllBytes(path, new byte[bytes]);
            }

            Write(@"big\deep\er\film.mkv", 9000);
            Write(@"big\note.txt", 10);
            Write(@"small\a.txt", 20);
            Write(@"loose.bin", 5000);

            foreach (var parallel in new[] { true, false })
            {
                long found = 0;
                var tree = DiskScan.Scan(root, parallel, b => Interlocked.Add(ref found, b), smallest: 1000);

                Assert.Equal(14030, tree.Top.Bytes);
                Assert.Equal(14030, found);
                Assert.Equal(["big", "loose.bin"], tree.Top.Children.Select(c => c.Name));
                Assert.Equal((1, 20L), (tree.Top.SmallItems, tree.Top.SmallBytes));
                Assert.Equal(9000, tree.Find(Path.Combine(root, "BIG", "deep", "er", "film.mkv"))!.Bytes);
                Assert.Null(tree.Find(Path.Combine(root, "small")));
                Assert.Null(tree.Find(@"Q:\elsewhere"));
            }

            using var cancelled = new CancellationTokenSource();
            cancelled.Cancel();
            Assert.ThrowsAny<OperationCanceledException>(() => DiskScan.Scan(root, true, cancel: cancelled.Token));
        }
        finally
        {
            Directory.Delete(root, recursive: true);
        }
    }

    // ------------------------------------------------------------------ in the window

    [Fact]
    public async Task Nothing_is_scanned_until_Storage_is_shown_and_a_program_leads_back_to_the_list()
    {
        var source = new FakeSource();
        var window = new MainWindowViewModel(new FakeBackend(), storageSource: source);
        await window.InitialiseAsync();
        Assert.True(window.ShowAppList);
        Assert.Equal(0, source.Scans);

        await window.ShowStorageCommand.ExecuteAsync(null);
        await window.StorageLoaded;
        Assert.Equal(1, source.Scans);
        Assert.False(window.ShowAppList);

        await window.ShowAppListCommand.ExecuteAsync(null);
        await window.ShowStorageCommand.ExecuteAsync(null);
        Assert.Equal(1, source.Scans);
    }

    [Fact]
    public async Task The_recycle_bin_is_emptied_from_its_row_only_after_saying_what_that_costs()
    {
        var source = new FakeSource();
        var storage = new StorageViewModel(() => Apps, () => Task.CompletedTask, _ => { }, source);
        await storage.LoadAsync();
        var bin = new StorageRow(
            new StorageEntry(StoragePart.Other, @"C:\$Recycle.Bin", null, 38 * Gb), null, 38 * Gb, 1000 * Gb);
        Assert.True(bin.IsRecycleBin);
        Assert.Equal("Recycle Bin", bin.Name);

        await storage.EmptyBinCommand.ExecuteAsync(bin);
        Assert.Empty(source.Emptied);
        Assert.Contains("deleted for good", storage.EmptyQuestion, StringComparison.Ordinal);
        Assert.Contains("C:", storage.EmptyQuestion, StringComparison.Ordinal);

        await storage.CancelEmptyCommand.ExecuteAsync(null);
        Assert.False(storage.IsConfirmingEmpty);

        await storage.EmptyBinCommand.ExecuteAsync(bin);
        var scans = source.Scans;
        await storage.ConfirmEmptyCommand.ExecuteAsync(null);

        Assert.Equal([@"C:\"], source.Emptied);
        Assert.Equal("Recycle Bin emptied: 38 GB freed.", storage.Notice);
        Assert.True(source.Scans > scans);
    }

    [Fact]
    public async Task Worth_a_look_offers_the_bin_for_a_file_and_the_launcher_for_a_game()
    {
        var (view, source, _) = await Load();
        Assert.True(view.HasLooks);
        Assert.Equal(["Old Game", "setup.exe"], view.Looks.Select(l => l.Name));
        var (game, file) = (view.Looks[0], view.Looks[1]);
        Assert.True(game.IsGame && !game.IsFile && file.IsFile && !file.IsGame);

        await view.UninstallLookCommand.ExecuteAsync(game);
        Assert.Equal(["steam:440"], source.Uninstalled);
        Assert.Equal(2, view.Looks.Count);

        await view.RecycleLookCommand.ExecuteAsync(game);
        Assert.Empty(source.Recycled);

        await view.RecycleLookCommand.ExecuteAsync(file);
        Assert.Equal([@"C:\Users\me\Downloads\setup.exe"], source.Recycled);
        Assert.Equal(["Old Game"], view.Looks.Select(l => l.Name));
        Assert.True(view.HasNotice);
    }

    [Fact]
    public async Task Moving_all_to_the_bin_asks_first_and_leaves_games_alone()
    {
        var (view, source, _) = await Load();
        Assert.False(view.CanRecycleAll);   // one file and one game: a button per row is enough

        var two = new TwoFiles();
        var storage = new StorageViewModel(() => Apps, () => Task.CompletedTask, _ => { }, two);
        await storage.LoadAsync();
        Assert.True(storage.CanRecycleAll);

        await storage.RecycleAllCommand.ExecuteAsync(null);
        Assert.True(storage.IsConfirmingRecycleAll);
        Assert.Empty(two.Recycled);

        await storage.ConfirmRecycleAllCommand.ExecuteAsync(null);
        Assert.Equal([@"C:\Users\me\Downloads\a (1).exe", @"C:\Users\me\Downloads\app-setup.exe"], two.Recycled);
        Assert.Equal(["Old Game", "big.iso", @"C:\NVIDIA"], storage.Looks.Select(l => l.Name));
        Assert.False(storage.IsConfirmingRecycleAll);
    }

    private sealed class TwoFiles : IStorageSource
    {
        public List<string> Recycled { get; } = [];
        public IReadOnlyList<DriveFacts> Drives() => [];
        public IReadOnlyList<StoragePlace> Places() => [];
        public DiskTree Scan(DriveFacts drive, Action<long> found, CancellationToken cancel) => throw new NotSupportedException();
        public void Reveal(string path) { }
        public bool EmptyRecycleBin(string root) => false;

        public IReadOnlyList<LookCandidate> WorthALook(DateTime nowUtc) =>
        [
            new(LookKind.Game, "Old Game", @"D:\Games\Old Game", 60 * Gb, nowUtc.AddDays(-200), "steam:440"),
            new(LookKind.Duplicate, "a (1).exe", @"C:\Users\me\Downloads\a (1).exe", 3 * Gb, nowUtc, About: "a.exe"),
            new(LookKind.Installed, "app-setup.exe", @"C:\Users\me\Downloads\app-setup.exe", Gb, nowUtc, About: "App"),
            // Probably, not certainly, unneeded: never part of "all".
            new(LookKind.LargeDownload, "big.iso", @"C:\Users\me\Downloads\big.iso", 5 * Gb, nowUtc.AddDays(-400)),
            // Needs administrator rights: Explorer deletes it, not the bin button.
            new(LookKind.DriverLeftover, @"C:\NVIDIA", @"C:\NVIDIA", Gb, null, About: "NVIDIA"),
        ];

        public bool Recycle(string path)
        {
            Recycled.Add(path);
            return true;
        }
    }
}
