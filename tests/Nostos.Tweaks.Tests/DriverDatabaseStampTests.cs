using Nostos.Win32.Nvidia;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>
/// The check that decides whether a loaded driver session can be reused.
///
/// It is the only thing standing between the cache and writing a stale copy of the database over
/// somebody else's change, so it is tested against real files: equal only when nothing has been
/// written, and never equal when it cannot tell.
/// </summary>
public sealed class DriverDatabaseStampTests : IDisposable
{
    private readonly string _folder = Path.Combine(Path.GetTempPath(), "nostos-tests", Guid.NewGuid().ToString("n"));

    public DriverDatabaseStampTests()
    {
        Directory.CreateDirectory(_folder);
        foreach (var name in DriverDatabaseStamp.Files)
            File.WriteAllBytes(Path.Combine(_folder, name), [1, 2, 3]);
    }

    public void Dispose()
    {
        if (Directory.Exists(_folder))
            Directory.Delete(_folder, recursive: true);
    }

    [Fact]
    public void Nothing_written_means_the_same_stamp()
        => Assert.Equal(DriverDatabaseStamp.Read(_folder), DriverDatabaseStamp.Read(_folder));

    [Fact]
    public void A_save_that_changes_a_file_changes_the_stamp()
    {
        var before = DriverDatabaseStamp.Read(_folder);

        File.SetLastWriteTimeUtc(Path.Combine(_folder, "nvdrsdb1.bin"), DateTime.UtcNow.AddSeconds(5));

        Assert.NotEqual(before, DriverDatabaseStamp.Read(_folder));
    }

    [Fact]
    public void A_save_that_changes_only_the_size_changes_the_stamp()
    {
        var file = Path.Combine(_folder, "nvdrsdb0.bin");
        var when = File.GetLastWriteTimeUtc(file);
        var before = DriverDatabaseStamp.Read(_folder);

        File.WriteAllBytes(file, [1, 2, 3, 4]);
        File.SetLastWriteTimeUtc(file, when);

        Assert.NotEqual(before, DriverDatabaseStamp.Read(_folder));
    }

    [Fact]
    public void The_selector_file_counts_too()
    {
        var before = DriverDatabaseStamp.Read(_folder);

        File.SetLastWriteTimeUtc(Path.Combine(_folder, "nvdrssel.bin"), DateTime.UtcNow.AddSeconds(5));

        Assert.NotEqual(before, DriverDatabaseStamp.Read(_folder));
    }

    [Fact]
    public void A_folder_without_the_database_gives_no_stamp_so_nothing_is_reused()
    {
        var empty = Path.Combine(_folder, "empty");
        Directory.CreateDirectory(empty);

        Assert.Null(DriverDatabaseStamp.Read(empty));
        Assert.Null(DriverDatabaseStamp.Read(Path.Combine(_folder, "does-not-exist")));
    }

    [Fact]
    public void The_app_launch_log_is_not_part_of_it()
    {
        // nvAppTimestamps changes every time a game starts. Counting it would reload the
        // database for no reason after every launch.
        Assert.DoesNotContain("nvAppTimestamps", DriverDatabaseStamp.Files);
    }
}
