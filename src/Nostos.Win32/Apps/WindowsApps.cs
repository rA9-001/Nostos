using System.Diagnostics;
using System.Text.RegularExpressions;
using Microsoft.Win32;

namespace Nostos.Win32.Apps;

/// <summary>
/// The apps Microsoft ships with Windows, as packages: which are here, removing one, and the
/// Store id that brings it back.
///
/// Removed for this account, the way Settings does it, not taken out of the Windows image: what is
/// removed can then come back from the Store at any time, and nothing about Windows itself is
/// altered. A feature update may put some back; removing them again is one click.
/// </summary>
public static partial class WindowsApps
{
    private const string Repository =
        @"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

    /// <summary>The package names installed for this account, without version or publisher.</summary>
    public static IReadOnlySet<string> InstalledNames()
    {
        using var root = Registry.CurrentUser.OpenSubKey(Repository);
        return (root?.GetSubKeyNames() ?? [])
            .Where(full =>
            {
                using var key = root!.OpenSubKey(full);
                return key?.GetValue("PackageRootFolder") is string folder && Directory.Exists(folder);
            })
            .Select(full => full.Split('_')[0])
            .ToHashSet(StringComparer.OrdinalIgnoreCase);
    }

    /// <summary>The logo inside an installed package, or null when it is not here or ships none.</summary>
    public static string? LogoOf(string name)
    {
        using var root = Registry.CurrentUser.OpenSubKey(Repository);
        foreach (var full in root?.GetSubKeyNames() ?? [])
        {
            if (!full.StartsWith(name + "_", StringComparison.OrdinalIgnoreCase))
                continue;
            using var key = root!.OpenSubKey(full);
            if (key?.GetValue("PackageRootFolder") is string folder && Directory.Exists(folder)
                && PackageAssets.FindLogo(full, folder) is { } logo)
            {
                return logo;
            }
        }

        return null;
    }

    /// <summary>Removes the package for this account. Returns null when it went, or why it did not.</summary>
    public static async Task<string?> RemoveAsync(string name)
    {
        if (!PackageName().IsMatch(name))
            return "not a package name";

        var start = new ProcessStartInfo(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.System),
            "WindowsPowerShell", "v1.0", "powershell.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardError = true,
            RedirectStandardOutput = true,
        };
        foreach (var argument in new[]
                 {
                     "-NoProfile", "-NonInteractive", "-Command",
                     $"Get-AppxPackage -Name '{name}' | Remove-AppxPackage -ErrorAction Stop",
                 })
        {
            start.ArgumentList.Add(argument);
        }

        try
        {
            using var process = Process.Start(start) ?? throw new InvalidOperationException("PowerShell did not start");
            var errors = await process.StandardError.ReadToEndAsync().ConfigureAwait(false);
            await process.StandardOutput.ReadToEndAsync().ConfigureAwait(false);
            await process.WaitForExitAsync().ConfigureAwait(false);

            if (!InstalledNames().Contains(name))
                return null;

            var reason = errors.Split('\n').Select(l => l.Trim()).FirstOrDefault(l => l.Length > 0);
            return reason ?? $"PowerShell stopped with code {process.ExitCode}";
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return e.Message;
        }
    }

    /// <summary>Letters, digits and dots, the way Microsoft names its packages.</summary>
    [GeneratedRegex(@"^[A-Za-z0-9][A-Za-z0-9.\-]{2,100}$")]
    private static partial Regex PackageName();
}
