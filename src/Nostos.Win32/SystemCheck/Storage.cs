using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.RegularExpressions;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Fixed drives, whether each is an SSD, and where game launchers install.
///
/// SSD or hard disk is Windows' own answer to "does this drive incur a seek penalty", the same
/// property Defragment and Optimize Drives uses to decide between TRIM and defragmenting. It is
/// asked of the volume with no access rights requested, which needs no privilege.
/// </summary>
public static partial class Storage
{
    private const uint QueryProperty = 0x2D1400;       // IOCTL_STORAGE_QUERY_PROPERTY
    private const int SeekPenaltyProperty = 7;          // StorageDeviceSeekPenaltyProperty
    private const int StandardQuery = 0;                // PropertyStandardQuery
    private const uint ShareReadWrite = 0x3;
    private const uint OpenExisting = 3;

    public static IReadOnlyList<DriveFacts> ReadDrives()
    {
        var systemRoot = Path.GetPathRoot(Environment.SystemDirectory) ?? "C:\\";
        var drives = new List<DriveFacts>();

        foreach (var drive in DriveInfo.GetDrives())
        {
            try
            {
                if (drive.DriveType != DriveType.Fixed || !drive.IsReady)
                    continue;

                drives.Add(new DriveFacts(
                    Root: drive.Name,
                    IsHardDisk: IncursSeekPenalty(drive.Name),
                    TotalBytes: drive.TotalSize,
                    FreeBytes: drive.AvailableFreeSpace,
                    IsSystem: string.Equals(drive.Name, systemRoot, StringComparison.OrdinalIgnoreCase)));
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                // A drive that went away between listing and asking.
            }
        }

        return drives;
    }

    /// <summary>True for a spinning disk, false for an SSD, null when the drive does not say.</summary>
    public static unsafe bool? IncursSeekPenalty(string root)
    {
        var volume = @"\\.\" + root.TrimEnd('\\');

        using var handle = CreateFileW(volume, 0, ShareReadWrite, IntPtr.Zero, OpenExisting, 0, IntPtr.Zero);
        if (handle.IsInvalid)
            return null;

        // STORAGE_PROPERTY_QUERY { PropertyId, QueryType, AdditionalParameters[1] }, padded to 12.
        var query = stackalloc int[3] { SeekPenaltyProperty, StandardQuery, 0 };

        // DEVICE_SEEK_PENALTY_DESCRIPTOR { Version, Size, BOOLEAN IncursSeekPenalty }, padded to 12.
        var answer = stackalloc byte[12];
        if (!DeviceIoControl(handle, QueryProperty, query, 12, answer, 12, out var returned, IntPtr.Zero) || returned < 9)
            return null;

        return answer[8] != 0;
    }

    // ------------------------------------------------------------------ game libraries

    public static IReadOnlyList<GameLibrary> ReadLibraries()
    {
        var libraries = new List<GameLibrary>();
        libraries.AddRange(SteamLibraries());
        libraries.AddRange(EpicLibraries());
        return libraries;
    }

    private static IEnumerable<GameLibrary> SteamLibraries()
    {
        var steam = SteamFolder();
        if (steam is null)
            yield break;

        var manifest = Path.Combine(steam, "steamapps", "libraryfolders.vdf");
        string text;
        try
        {
            text = File.ReadAllText(manifest);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            yield break;
        }

        foreach (var folder in ParseLibraryFolders(text).Append(steam).Distinct(StringComparer.OrdinalIgnoreCase))
        {
            var apps = Path.Combine(folder, "steamapps");
            if (!Directory.Exists(apps))
                continue;

            int games;
            try
            {
                games = Directory.EnumerateFiles(apps, "appmanifest_*.acf").Count();
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                continue;
            }

            yield return new GameLibrary("Steam", folder, games);
        }
    }

    public static string? SteamFolder()
    {
        try
        {
            using var user = Registry.CurrentUser.OpenSubKey(@"Software\Valve\Steam");
            if (user?.GetValue("SteamPath") is string path && Directory.Exists(path))
                return Path.GetFullPath(path);

            using var machine = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\WOW6432Node\Valve\Steam");
            if (machine?.GetValue("InstallPath") is string installed && Directory.Exists(installed))
                return Path.GetFullPath(installed);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
        }

        return null;
    }

    /// <summary>
    /// The library folders listed in Steam's libraryfolders.vdf: every <c>"path"</c> value, with
    /// the VDF escaping of backslashes undone. Steam's own folder is usually the first entry.
    /// </summary>
    public static IReadOnlyList<string> ParseLibraryFolders(string vdf)
    {
        var folders = new List<string>();
        foreach (Match match in LibraryPath().Matches(vdf))
        {
            var path = match.Groups[1].Value.Replace(@"\\", @"\", StringComparison.Ordinal);
            try
            {
                folders.Add(Path.GetFullPath(path));
            }
            catch (Exception e) when (e is ArgumentException or NotSupportedException or PathTooLongException)
            {
            }
        }

        return folders;
    }

    [GeneratedRegex("\"path\"\\s+\"([^\"]+)\"", RegexOptions.IgnoreCase)]
    private static partial Regex LibraryPath();

    /// <summary>
    /// Epic's install manifests, one .item file per game, grouped by the folder the games sit
    /// in. Epic has no library list of its own; the folder holding the games is the library.
    /// </summary>
    private static IEnumerable<GameLibrary> EpicLibraries()
    {
        var manifests = Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData),
            "Epic", "EpicGamesLauncher", "Data", "Manifests");
        if (!Directory.Exists(manifests))
            return [];

        var parents = new List<string>();
        try
        {
            foreach (var file in Directory.EnumerateFiles(manifests, "*.item"))
            {
                if (EpicInstallLocation(File.ReadAllText(file)) is { } location
                    && Path.GetDirectoryName(location.TrimEnd('\\')) is { } parent)
                {
                    parents.Add(parent);
                }
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }

        return parents
            .GroupBy(p => p, StringComparer.OrdinalIgnoreCase)
            .Select(g => new GameLibrary("Epic", g.Key, g.Count()));
    }

    public static string? EpicInstallLocation(string json)
    {
        try
        {
            using var document = JsonDocument.Parse(json);
            return document.RootElement.TryGetProperty("InstallLocation", out var location)
                   && location.ValueKind == JsonValueKind.String
                   && location.GetString() is { Length: > 0 } text
                ? text
                : null;
        }
        catch (JsonException)
        {
            return null;
        }
    }

    [LibraryImport("kernel32.dll", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    private static partial SafeFileHandle CreateFileW(
        string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool DeviceIoControl(
        SafeFileHandle device, uint code, void* input, uint inputSize, void* output, uint outputSize,
        out uint returned, IntPtr overlapped);
}
