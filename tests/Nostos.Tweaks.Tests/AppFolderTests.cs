using Nostos.Win32.Apps;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// Where a program lives and how big it is there.
///
/// The number that matters most here is the one that must never be wrong by a lot: a folder
/// shared by many programs measured as one of them, or a launcher counted with every game
/// inside it. These hold the rules that keep the Apps tab from showing either.
/// </summary>
public sealed class AppFolderTests : IDisposable
{
    // Not under %TEMP%: the temp folder is one of the shared places a program's folder is
    // never allowed to be, so a test program "installed" there would be refused on that ground.
    private readonly string _root = Path.Combine(AppContext.BaseDirectory, "app-folder-tests", Guid.NewGuid().ToString("n"));

    public AppFolderTests() => Directory.CreateDirectory(_root);

    public void Dispose()
    {
        try
        {
            Directory.Delete(_root, recursive: true);
        }
        catch (IOException)
        {
        }
    }

    private string Folder(string relative)
    {
        var path = Path.Combine(_root, relative);
        Directory.CreateDirectory(path);
        return path;
    }

    private static void File(string path, int bytes) => System.IO.File.WriteAllBytes(path, new byte[bytes]);

    private static InstalledApp App(string? location = null, string? icon = null, string? uninstall = null)
        => new("machine:Widget", "Contoso Widget", AppSource.Machine,
            InstallLocation: location, IconPath: icon, UninstallCommand: uninstall);

    [Fact]
    public void A_recorded_folder_is_used_as_it_is()
    {
        var folder = Folder("Widget");

        var location = AppFolder.Locate(App(location: folder + "\\"));

        Assert.Equal(new AppLocation(folder, FolderOrigin.Recorded), location);
    }

    [Fact]
    public void Without_a_recorded_folder_the_programs_own_file_says_where_it_is()
    {
        var folder = Folder("Widget");

        var location = AppFolder.Locate(App(icon: Path.Combine(folder, "widget.exe")));

        Assert.Equal(new AppLocation(folder, FolderOrigin.FromIcon), location);
    }

    [Fact]
    public void An_uninstaller_in_a_folder_of_its_own_stands_for_the_folder_above()
    {
        var folder = Folder("Widget");
        var uninstall = Folder(Path.Combine("Widget", "uninstall"));

        var location = AppFolder.Locate(App(uninstall: $"\"{Path.Combine(uninstall, "unins000.exe")}\" /S"));

        Assert.Equal(new AppLocation(folder, FolderOrigin.FromUninstaller), location);
    }

    [Fact]
    public void A_recorded_folder_that_is_gone_is_not_shown_as_where_the_program_is()
    {
        Assert.Null(AppFolder.Locate(App(location: Path.Combine(_root, "never-existed"))));
    }

    [Fact]
    public void An_msi_or_package_cache_uninstaller_does_not_point_at_a_program_folder()
    {
        // MsiExec lives in System32, and a bootstrapper's cached copy lives in the Package
        // Cache: neither is where the program went, and both hold many other things.
        var cache = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "Package Cache", "{e6ecf35a-b1bb-4e59-9d90-4c98fde2ffa8}", "Setup.exe");

        Assert.Null(AppFolder.Locate(App(uninstall: "MsiExec.exe /X{46277FA1-5E03-4933-9CE1-D9905D55E49C}")));
        Assert.Null(AppFolder.Locate(App(uninstall: $"\"{cache}\" /uninstall", icon: cache)));
    }

    [Theory]
    [InlineData(Environment.SpecialFolder.ProgramFiles)]
    [InlineData(Environment.SpecialFolder.ProgramFilesX86)]
    [InlineData(Environment.SpecialFolder.LocalApplicationData)]
    [InlineData(Environment.SpecialFolder.Windows)]
    [InlineData(Environment.SpecialFolder.CommonProgramFiles)]
    public void A_folder_many_programs_share_is_never_one_programs_folder(Environment.SpecialFolder special)
    {
        var shared = Environment.GetFolderPath(special);

        Assert.True(AppFolder.IsShared(shared));
        Assert.Null(AppFolder.Locate(App(location: shared)));
    }

    [Fact]
    public void A_drive_root_is_never_one_programs_folder()
    {
        Assert.True(AppFolder.IsShared(Path.GetPathRoot(Environment.SystemDirectory)!));
    }

    [Fact]
    public void A_program_inside_program_files_is_its_own()
    {
        var steam = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), "Steam");
        Assert.False(AppFolder.IsShared(steam));
    }

    [Theory]
    [InlineData("\"C:\\Program Files\\Widget\\unins000.exe\" /S", "C:\\Program Files\\Widget\\unins000.exe")]
    [InlineData("C:\\Program Files\\Widget\\uninstall.exe /S", "C:\\Program Files\\Widget\\uninstall.exe")]
    [InlineData("MsiExec.exe /X{GUID}", "MsiExec.exe")]
    [InlineData("", null)]
    public void The_executable_is_read_from_a_command_line_quoted_or_not(string command, string? expected)
    {
        Assert.Equal(expected, AppFolder.ExecutableOf(command));
    }

    [Fact]
    public void Measuring_adds_up_every_file_below_the_folder()
    {
        var folder = Folder("Game");
        File(Path.Combine(folder, "game.exe"), 3000);
        File(Path.Combine(Folder(Path.Combine("Game", "data", "maps")), "map.pak"), 5000);

        var size = AppFolder.Measure(folder);

        Assert.Equal(8000, size.Bytes);
        Assert.Equal(2, size.Files);
        Assert.True(size.Complete);
    }

    [Fact]
    public void A_launcher_is_measured_without_the_games_listed_on_their_own()
    {
        // Steam's own folder holds every game it installed, and each game is its own row.
        // Counting them again as Steam would make it the biggest program by the library's size.
        var steam = Folder("Steam");
        File(Path.Combine(steam, "steam.exe"), 1000);
        var game = Folder(Path.Combine("Steam", "steamapps", "common", "Game"));
        File(Path.Combine(game, "game.pak"), 90_000);

        Assert.Equal(91_000, AppFolder.Measure(steam).Bytes);
        Assert.Equal(1000, AppFolder.Measure(steam, skip: [game]).Bytes);
    }

    [Fact]
    public void A_folder_too_large_to_walk_says_its_number_is_a_floor()
    {
        var folder = Folder("Huge");
        for (var i = 0; i < 5; i++)
            File(Path.Combine(folder, $"{i}.bin"), 100);

        var size = AppFolder.Measure(folder, fileLimit: 3);

        Assert.False(size.Complete);
        Assert.Equal(300, size.Bytes);
    }

    [Fact]
    public void Measuring_can_be_stopped()
    {
        var folder = Folder("Stopped");
        for (var i = 0; i < 1100; i++)
            File(Path.Combine(folder, $"{i}.bin"), 1);

        using var cancel = new CancellationTokenSource();
        cancel.Cancel();

        Assert.ThrowsAny<OperationCanceledException>(() => AppFolder.Measure(folder, cancel.Token));
    }
}
