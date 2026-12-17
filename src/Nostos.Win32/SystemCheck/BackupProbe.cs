using Microsoft.Win32;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Apps;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// What keeps a copy of this account's files, from what any account can read:
/// <list type="bullet">
/// <item>OneDrive folder backup moves Desktop, Documents and Pictures into the OneDrive folder, so
/// their shell folder paths start with an OneDrive account's folder.</item>
/// <item>File History keeps its configuration and catalogue under LocalAppData; the catalogue is
/// rewritten after each run, so its date is when it last copied.</item>
/// <item>Other backup programs, by name, from the installed programs.</item>
/// </list>
/// </summary>
public static class BackupProbe
{
    /// <summary>Programs whose job is backing up or keeping files in a cloud, by the start of their name.</summary>
    private static readonly string[] Apps =
    [
        "Macrium Reflect", "Veeam Agent", "Acronis True Image", "Acronis Cyber Protect", "Backblaze", "Google Drive",
        "Dropbox", "IDrive", "Carbonite", "EaseUS Todo Backup", "AOMEI Backupper", "Paragon Backup", "Duplicati",
        "SyncBack", "pCloud", "Arq", "Synology Drive Client", "Synology Active Backup", "Cobian", "MEGAsync", "Nextcloud",
        "iCloud", "Sync.com", "Tresorit", "Box Drive", "UrBackup", "Kopia", "Restic",
    ];

    public static BackupFacts Read()
    {
        var roots = OneDriveRoots();
        var inOneDrive = new List<string>();
        using (var shell = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders"))
        {
            foreach (var (folder, value) in new[] { ("Desktop", "Desktop"), ("Documents", "Personal"), ("Pictures", "My Pictures") })
            {
                if (shell?.GetValue(value) is string path
                    && roots.Any(r => Environment.ExpandEnvironmentVariables(path).StartsWith(r, StringComparison.OrdinalIgnoreCase)))
                    inOneDrive.Add(folder);
            }
        }

        var history = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            "Microsoft", "Windows", "FileHistory", "Configuration");
        var configured = File.Exists(Path.Combine(history, "Config1.xml"));
        DateTime? last = null;
        if (configured)
        {
            var catalog = Path.Combine(history, "Catalog1.edb");
            last = File.Exists(catalog) ? File.GetLastWriteTimeUtc(catalog) : null;
        }

        List<string> apps = [];
        try
        {
            apps = [.. InstalledApps.List()
                .Select(a => a.Name)
                .Where(n => Apps.Any(b => n.StartsWith(b, StringComparison.OrdinalIgnoreCase)))
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .Order()];
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            // No programs to name.
        }

        return new BackupFacts(inOneDrive, configured, last, apps);
    }

    /// <summary>The folder of each OneDrive account signed in on this account, with a trailing separator.</summary>
    private static List<string> OneDriveRoots()
    {
        var roots = new List<string>();
        using var accounts = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\OneDrive\Accounts");
        foreach (var name in accounts?.GetSubKeyNames() ?? [])
        {
            using var account = accounts!.OpenSubKey(name);
            if (account?.GetValue("UserFolder") is string { Length: > 3 } folder)
                roots.Add(Path.TrimEndingDirectorySeparator(folder) + Path.DirectorySeparatorChar);
        }

        return roots;
    }
}
