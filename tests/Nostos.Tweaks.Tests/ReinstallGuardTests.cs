using Nostos.Win32.Apps;

namespace Nostos.Tweaks.Tests;

/// <summary>Moving a program's data aside and back, on folders made for the test.</summary>
public sealed class ReinstallGuardTests : IDisposable
{
    private readonly string _root = Path.Combine(Path.GetTempPath(), "nostos-guard-" + Guid.NewGuid().ToString("n"));

    public ReinstallGuardTests() => Directory.CreateDirectory(_root);

    public void Dispose() => Directory.Delete(_root, recursive: true);

    private string Folder(string name, string file = "data.vhdx")
    {
        var path = Path.Combine(_root, name);
        Directory.CreateDirectory(path);
        File.WriteAllText(Path.Combine(path, file), name);
        return path;
    }

    [Fact]
    public void Data_is_moved_aside_and_comes_back_over_what_an_installer_made_meanwhile()
    {
        var docker = Folder("Docker");
        var moved = ReinstallGuard.SetAsideAll([docker]);

        Assert.False(Directory.Exists(docker));
        Assert.True(Directory.Exists(moved[0].Saved));

        // The installer creates a fresh, empty one in its place.
        Folder("Docker", "fresh.txt");

        Assert.Empty(ReinstallGuard.PutBackAll(moved));
        Assert.True(File.Exists(Path.Combine(docker, "data.vhdx")));
        Assert.False(File.Exists(Path.Combine(docker, "fresh.txt")));
        Assert.False(Directory.Exists(moved[0].Saved));
    }

    [Fact]
    public void A_folder_that_cannot_be_moved_puts_back_those_that_were()
    {
        var first = Folder("First");
        var held = Folder("Held");
        using var open = File.Open(Path.Combine(held, "data.vhdx"), FileMode.Open, FileAccess.Read, FileShare.None);

        var e = Assert.Throws<IOException>(() => ReinstallGuard.SetAsideAll([first, held]));

        Assert.Equal(held, e.Message);
        Assert.True(File.Exists(Path.Combine(first, "data.vhdx")));
        Assert.Empty(Directory.GetDirectories(_root, "*" + ReinstallGuard.SavedMark + "*"));
    }

    [Fact]
    public void A_programs_own_folder_is_never_counted_as_its_data()
    {
        var app = new InstalledApp("user:x", "Nostos Guard Test Program 1.0", AppSource.User,
            InstallLocation: Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Nostos Guard Test Program"));

        Assert.Empty(ReinstallGuard.DataFolders(app));
    }

    [Fact]
    public void A_programs_own_files_say_it_is_current_when_its_record_does_not()
    {
        var folder = Path.Combine(_root, "Program");
        Directory.CreateDirectory(folder);
        var exe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System), "notepad.exe");
        File.Copy(exe, Path.Combine(folder, "notepad.exe"));
        var version = System.Diagnostics.FileVersionInfo.GetVersionInfo(exe).FileVersion!.Split(' ')[0];
        var parsed = Version.Parse(version);
        var app = new InstalledApp("user:p", "Program", AppSource.User, Version: "0.1", InstallLocation: folder);

        Assert.NotNull(InstalledVersion.AtLeast(app, $"{parsed.Major}.{parsed.Minor}.0.0"));
        Assert.Null(InstalledVersion.AtLeast(app, $"{parsed.Major}.{parsed.Minor}.99999.0"));
        Assert.Null(InstalledVersion.AtLeast(app, $"{parsed.Major + 1}.0"));
    }
}
