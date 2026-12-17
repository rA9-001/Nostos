using System.Diagnostics;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Games;

namespace Nostos.Win32.Apps;

/// <summary>
/// Reads what <see cref="WorthALook"/> chooses from: the files and folders at the top of
/// Downloads, the installed programs, the games whose launcher records when they were last
/// played, what graphics driver installers leave on C:, and Windows' own leftovers. Names, sizes,
/// dates and an installer's product name only; never what is in a file.
/// </summary>
public static class WorthALookProbe
{
    /// <summary>A file OneDrive keeps online takes no room here (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS).</summary>
    private const int Online = 0x400000;

    /// <param name="runs">When each program last ran, from the service; empty without it, and then no program is called unused.</param>
    public static IReadOnlyList<LookCandidate> Read(DateTime nowUtc, IReadOnlyList<(string Exe, DateTime LastRunUtc)>? runs = null)
    {
        var found = new List<LookCandidate>();
        Try(() => found.AddRange(Downloads()));
        if (runs is { Count: > 0 })
            Try(() => found.AddRange(WorthALook.Unused(Programs(), runs)));
        Try(() => found.AddRange(Games()));
        Try(() => found.AddRange(Leftovers()));
        return WorthALook.Pick(found, nowUtc);
    }

    private static void Try(Action read)
    {
        try
        {
            read();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            // That part has nothing to show.
        }
    }

    private static IEnumerable<LookCandidate> Downloads()
    {
        var downloads = new DirectoryInfo(StorageMap.Downloads());
        if (!downloads.Exists)
            return [];

        var options = new EnumerationOptions { IgnoreInaccessible = true, AttributesToSkip = FileAttributes.System };
        var files = new List<DownloadFile>();
        foreach (var file in downloads.EnumerateFiles("*", options))
        {
            if (file.Attributes.HasFlag(FileAttributes.Offline) || ((int)file.Attributes & Online) != 0)
                continue;
            var added = file.CreationTimeUtc > file.LastWriteTimeUtc ? file.CreationTimeUtc : file.LastWriteTimeUtc;
            files.Add(new DownloadFile(file.Name, file.FullName, file.Length, added, ProductOf(file)));
        }

        var folders = downloads.EnumerateDirectories("*", options).Select(d => d.Name).ToList();
        var installed = InstalledApps.List().Select(a => a.Name).ToList();
        return WorthALook.FromDownloads(files, folders, installed).ToList();
    }

    /// <summary>The product name an .exe installer carries in its version information, if it is one.</summary>
    private static string? ProductOf(FileInfo file)
    {
        if (!file.Extension.Equals(".exe", StringComparison.OrdinalIgnoreCase) || file.Length < WorthALook.InstalledMinBytes)
            return null;
        try
        {
            var info = FileVersionInfo.GetVersionInfo(file.FullName);
            return info.ProductName is { Length: > 0 } product ? product : info.FileDescription;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or FileNotFoundException)
        {
            return null;
        }
    }

    /// <summary>Installed programs with a folder, and the executables in it (two levels down, at most 200).</summary>
    private static List<ProgramUse> Programs()
    {
        var options = new EnumerationOptions
        {
            RecurseSubdirectories = true, MaxRecursionDepth = 2, IgnoreInaccessible = true,
            AttributesToSkip = FileAttributes.ReparsePoint,
        };
        var programs = new List<ProgramUse>();
        foreach (var app in InstalledApps.List())
        {
            if (app.InstallLocation is not { Length: > 3 } folder || !Directory.Exists(folder) || app.SizeBytes <= 0
                || folder.Contains("steamapps", StringComparison.OrdinalIgnoreCase))
                continue;
            try
            {
                var exes = Directory.EnumerateFiles(folder, "*.exe", options)
                    .Select(Path.GetFileName).OfType<string>()
                    .Where(n => !n.StartsWith("unins", StringComparison.OrdinalIgnoreCase))
                    .Take(200)
                    .ToList();
                programs.Add(new ProgramUse(app.Id, app.Name, app.SizeBytes, exes, app.InstalledOn));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // A folder that cannot be read is not judged.
            }
        }

        return programs;
    }

    private static IEnumerable<LookCandidate> Games()
        => InstalledGames.List()
            .Where(g => g.LastPlayedUtc is not null)
            .Select(g => new LookCandidate(LookKind.Game, g.Name, g.Folder, g.SizeBytes, g.LastPlayedUtc, g.Id))
            .ToList();

    /// <summary>
    /// What driver installers unpack and leave on the system drive, and what Windows keeps after an
    /// upgrade or a blue screen. Sizes are what this account can read: Windows.old has folders only
    /// an administrator may open, so its size is a floor.
    /// </summary>
    private static IEnumerable<LookCandidate> Leftovers()
    {
        var system = Path.GetPathRoot(Environment.SystemDirectory) ?? @"C:\";
        var windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);

        foreach (var name in new[] { "NVIDIA", "AMD" })
        {
            var folder = Path.Combine(system, name);
            if (Directory.Exists(folder))
                yield return new LookCandidate(LookKind.DriverLeftover, folder, folder, Size(folder), null, About: name);
        }

        var old = Path.Combine(system, "Windows.old");
        if (Directory.Exists(old))
            yield return new LookCandidate(LookKind.WindowsOld, old, old, Size(old), Directory.GetCreationTimeUtc(old));

        var dump = Path.Combine(windows, "MEMORY.DMP");
        var minidumps = Path.Combine(windows, "Minidump");
        var dumpBytes = (File.Exists(dump) ? new FileInfo(dump).Length : 0) + (Directory.Exists(minidumps) ? Size(minidumps) : 0);
        if (dumpBytes > 0)
            yield return new LookCandidate(LookKind.MemoryDump, File.Exists(dump) ? dump : minidumps, File.Exists(dump) ? dump : minidumps, dumpBytes, null);
    }

    private static long Size(string folder)
    {
        try
        {
            return new DirectoryInfo(folder)
                .EnumerateFiles("*", new EnumerationOptions { RecurseSubdirectories = true, IgnoreInaccessible = true, AttributesToSkip = FileAttributes.ReparsePoint })
                .Sum(f => f.Length);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return 0;
        }
    }
}
