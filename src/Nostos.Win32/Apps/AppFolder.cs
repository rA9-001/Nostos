using System.IO.Enumeration;

namespace Nostos.Win32.Apps;

/// <summary>How a program's folder was found.</summary>
public enum FolderOrigin
{
    /// <summary>The installer wrote it down: InstallLocation, or the package's own folder.</summary>
    Recorded,

    /// <summary>Worked out from where the program's own icon file sits.</summary>
    FromIcon,

    /// <summary>Worked out from where its uninstaller sits.</summary>
    FromUninstaller,
}

/// <summary>A program's folder, and how sure that is.</summary>
public sealed record AppLocation(string Path, FolderOrigin Origin);

/// <summary>What a folder holds, measured.</summary>
/// <param name="Complete">
/// False when the walk stopped at its file limit, so the size is a floor, not a total.
/// </param>
public readonly record struct FolderSize(long Bytes, int Files, bool Complete);

/// <summary>
/// Where a program lives, and how much room it takes there.
///
/// InstallLocation is optional and a good half of installers leave it out, so a folder recorded
/// nowhere is worked out from the files the registration does name: the program's icon, which
/// is almost always its own executable, and failing that its uninstaller, which almost always
/// sits beside the program. Neither is used when it points somewhere shared -- the Windows
/// folder, the MSI cache, Program Files itself -- because a "folder" that holds a hundred other
/// programs would be measured as this one.
///
/// The size Windows shows (EstimatedSize) is whatever the installer claimed on the day, when it
/// claimed anything. Measuring the folder is the number that is true today: a game that has
/// downloaded 80 GB of patches since its 2 MB launcher installed is 80 GB.
/// </summary>
public static class AppFolder
{
    /// <summary>Folders with so many files that walking them would take longer than it is worth.</summary>
    public const int FileLimit = 400_000;

    public static AppLocation? Locate(InstalledApp app)
    {
        if (Usable(app.InstallLocation) is { } recorded)
            return new AppLocation(recorded, FolderOrigin.Recorded);

        if (FolderOfFile(app.IconPath) is { } fromIcon)
            return new AppLocation(fromIcon, FolderOrigin.FromIcon);

        if (FolderOfFile(ExecutableOf(app.UninstallCommand)) is { } fromUninstaller)
            return new AppLocation(fromUninstaller, FolderOrigin.FromUninstaller);

        return null;
    }

    /// <summary>
    /// The executable a command line starts: the quoted first token, or everything up to the
    /// first ".exe" when it is not quoted (a path with spaces is often written unquoted).
    /// </summary>
    public static string? ExecutableOf(string? command)
    {
        if (command is not { Length: > 0 })
            return null;

        var text = command.Trim();
        if (text.StartsWith('"'))
        {
            var close = text.IndexOf('"', 1);
            return close > 1 ? text[1..close] : null;
        }

        var exe = text.IndexOf(".exe", StringComparison.OrdinalIgnoreCase);
        return exe > 0 ? text[..(exe + 4)] : text.Split(' ')[0];
    }

    /// <summary>
    /// The folder a file is in, when that folder is the program's own. An uninstaller kept in a
    /// subfolder of its own ("uninstall", "_uninst") stands for the folder above it.
    /// </summary>
    public static string? FolderOfFile(string? file)
    {
        if (file is not { Length: > 0 })
            return null;

        string? folder;
        try
        {
            folder = Path.GetDirectoryName(Environment.ExpandEnvironmentVariables(file));
        }
        catch (Exception e) when (e is ArgumentException or PathTooLongException)
        {
            return null;
        }

        if (folder is null)
            return null;

        var name = Path.GetFileName(folder.TrimEnd('\\'));
        if (name.StartsWith("unins", StringComparison.OrdinalIgnoreCase)
            || name.StartsWith("_unins", StringComparison.OrdinalIgnoreCase)
            || name.Equals("uninstall", StringComparison.OrdinalIgnoreCase)
            || name.Equals("uninstaller", StringComparison.OrdinalIgnoreCase))
        {
            folder = Path.GetDirectoryName(folder.TrimEnd('\\'));
        }

        return Usable(folder);
    }

    /// <summary>The folder, normalised, when it exists and is not a shared one.</summary>
    public static string? Usable(string? folder)
    {
        if (folder is not { Length: > 0 })
            return null;

        string full;
        try
        {
            full = Path.GetFullPath(Environment.ExpandEnvironmentVariables(folder.Trim().Trim('"')));
        }
        catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
        {
            return null;
        }

        full = full.Length > 3 ? full.TrimEnd('\\') : full;
        if (IsShared(full) || !Directory.Exists(full))
            return null;

        return full;
    }

    /// <summary>
    /// True for a folder that belongs to many programs or to Windows, where measuring it as one
    /// program's would be wrong by everything else in it.
    /// </summary>
    public static bool IsShared(string folder)
    {
        if (Path.GetPathRoot(folder) is { } root && root.TrimEnd('\\').Equals(folder.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
            return true;

        foreach (var shared in SharedRoots.Value)
        {
            if (folder.Equals(shared, StringComparison.OrdinalIgnoreCase))
                return true;
        }

        foreach (var inside in SharedTrees.Value)
        {
            if (folder.Equals(inside, StringComparison.OrdinalIgnoreCase)
                || folder.StartsWith(inside + "\\", StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }

        return false;
    }

    /// <summary>Folders that hold programs, and are not one themselves.</summary>
    private static readonly Lazy<string[]> SharedRoots = new(() => Known(
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),
        Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData),
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "WindowsApps"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86), "Steam", "steamapps", "common")));

    /// <summary>Folders where nothing inside is one program's own.</summary>
    private static readonly Lazy<string[]> SharedTrees = new(() => Known(
        Environment.GetFolderPath(Environment.SpecialFolder.Windows),
        Environment.GetFolderPath(Environment.SpecialFolder.CommonProgramFiles),
        Environment.GetFolderPath(Environment.SpecialFolder.CommonProgramFilesX86),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Package Cache"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData), "Microsoft"),
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Temp"),
        Path.GetTempPath()));

    private static string[] Known(params string[] folders)
        => folders.Where(f => f is { Length: > 0 })
            .Select(f => f.TrimEnd('\\'))
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToArray();

    /// <summary>FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS (winnt.h).</summary>
    internal const FileAttributes OnlineOnly = (FileAttributes)(0x1000 | 0x40000 | 0x400000);

    /// <summary>
    /// Adds up the files under a folder, the way Explorer's Properties does.
    ///
    /// Junctions and symbolic links are not followed: a link into another drive or back up the
    /// tree would count something twice or forever. Folders that cannot be read are skipped
    /// rather than ending the walk, and the entry's own length is used rather than opening each
    /// file, which is what makes a 60,000-file game take a second rather than a minute.
    ///
    /// <para><paramref name="skip"/> is other programs' folders that happen to sit inside this
    /// one. Steam is the case that matters: every game it installed is listed on its own, inside
    /// Steam's folder, and counting them again as Steam would make it the largest program on
    /// the machine by the size of the library.</para>
    /// </summary>
    public static FolderSize Measure(string folder, CancellationToken cancel = default,
        IReadOnlyCollection<string>? skip = null, int fileLimit = FileLimit)
    {
        var options = new EnumerationOptions
        {
            RecurseSubdirectories = true,
            IgnoreInaccessible = true,
            AttributesToSkip = FileAttributes.ReparsePoint,
            ReturnSpecialDirectories = false,
        };

        var apart = skip is { Count: > 0 } ? new HashSet<string>(skip, StringComparer.OrdinalIgnoreCase) : null;
        long bytes = 0;
        var files = 0;

        try
        {
            var walk = new FileSystemEnumerable<long>(folder,
                (ref FileSystemEntry entry) => entry.Length, options)
            {
                // A file OneDrive keeps online has its full length in the folder and nothing on
                // the disk, so counting it would invent space.
                ShouldIncludePredicate = (ref FileSystemEntry entry)
                    => !entry.IsDirectory && (entry.Attributes & OnlineOnly) == 0,
                ShouldRecursePredicate = (ref FileSystemEntry entry)
                    => apart is null || !apart.Contains(entry.ToFullPath().TrimEnd('\\')),
            };

            foreach (var length in walk)
            {
                if ((++files & 1023) == 0)
                    cancel.ThrowIfCancellationRequested();

                if (files > fileLimit)
                    return new FolderSize(bytes, files - 1, Complete: false);

                bytes += length;
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return new FolderSize(bytes, files, Complete: false);
        }

        return new FolderSize(bytes, files, Complete: true);
    }
}
