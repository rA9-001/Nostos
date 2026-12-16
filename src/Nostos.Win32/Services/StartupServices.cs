using System.Diagnostics;
using Microsoft.Win32;
using Nostos.Win32.Interop;

namespace Nostos.Win32.Services;

/// <summary>
/// Services from other software that start with Windows.
///
/// <para>Updaters (Google, Brave, Edge), game launchers' helpers and vendor tools install
/// services set to start automatically, and every one of them starts with Windows whether or not
/// it is wanted that day. Windows' own services are not listed: they live under the Windows
/// folder, and switching those is what the tweaks are for, one considered change at a time.
/// Windows Defender and Nostos's own service are not listed either.</para>
///
/// <para>Switching one off sets it to start <em>when needed</em> (manual) rather than disabling
/// it, so a program that asks for its service still gets it. A mark is left in the service's own
/// key so it stays on the list afterwards, as off, and switching it back on restores exactly the
/// start it had, delayed or not.</para>
/// </summary>
public static class StartupServices
{
    private const string ServicesKey = @"SYSTEM\CurrentControlSet\Services";

    /// <summary>The mark left on a service Nostos set to manual: 1 when it started automatically, 2 when delayed.</summary>
    public const string Mark = "NostosStartedAutomatically";

    private const int Automatic = 2;

    public static IReadOnlyList<StartupItem> List()
    {
        var items = new List<StartupItem>();
        try
        {
            using var services = Registry.LocalMachine.OpenSubKey(ServicesKey);
            foreach (var name in services?.GetSubKeyNames() ?? [])
            {
                try
                {
                    using var key = services!.OpenSubKey(name);
                    if (key is null)
                        continue;

                    var type = key.GetValue("Type") as int? ?? 0;
                    var start = key.GetValue("Start") as int? ?? 0;
                    var marked = key.GetValue(Mark) is int;
                    var protectedLaunch = key.GetValue("LaunchProtected") as int? ?? 0;
                    var image = key.GetValue("ImagePath", "", RegistryValueOptions.DoNotExpandEnvironmentNames) as string ?? "";

                    if (!IsOffered(name, type, start, marked, protectedLaunch, image))
                        continue;

                    items.Add(new StartupItem(
                        Id: "service:" + name,
                        Name: DisplayName(key.GetValue("DisplayName") as string, name),
                        Source: StartupSource.Service,
                        Command: image,
                        ExecutablePath: StartupItems.ResolveExecutable(image),
                        IsEnabled: start == Automatic,
                        Location: StartupItems.LocationOf(StartupSource.Service)));
                }
                catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException or IOException)
                {
                    // A service whose key this account may not read is not listed.
                }
            }
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException)
        {
        }

        return items;
    }

    /// <summary>
    /// Whether a service belongs on the list: a program's own service (not a driver), starting
    /// automatically or set to manual by Nostos, and not part of Windows, its antivirus or Nostos.
    /// </summary>
    public static bool IsOffered(string name, int type, int start, bool marked, int launchProtected, string imagePath)
    {
        if ((type & 0x30) == 0 || launchProtected != 0)
            return false;
        if (start != Automatic && !marked)
            return false;
        if (string.Equals(name, "Nostos", StringComparison.OrdinalIgnoreCase))
            return false;

        var image = Environment.ExpandEnvironmentVariables(imagePath.Trim().Trim('"'));
        if (image.Length == 0)
            return false;

        var windows = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
        return !image.StartsWith(windows, StringComparison.OrdinalIgnoreCase)
               && !image.StartsWith(@"\SystemRoot", StringComparison.OrdinalIgnoreCase)
               && !image.StartsWith("system32", StringComparison.OrdinalIgnoreCase)
               && !image.Contains(@"\Microsoft\Windows Defender", StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>Manual when off, its old automatic start when on. Needs administrator rights.</summary>
    public static void SetEnabled(StartupItem item, bool enabled)
    {
        var name = item.Id["service:".Length..];
        using var key = Registry.LocalMachine.OpenSubKey($@"{ServicesKey}\{name}", writable: true)
            ?? throw new InvalidOperationException("the service is no longer installed");

        if (enabled)
        {
            var delayed = key.GetValue(Mark) is 2;
            Configure(name, delayed ? "delayed-auto" : "auto");
            key.DeleteValue(Mark, throwOnMissingValue: false);
        }
        else
        {
            var delayed = key.GetValue("DelayedAutostart") is 1;
            Configure(name, "demand");
            key.SetValue(Mark, delayed ? 2 : 1, RegistryValueKind.DWord);
        }
    }

    private static void Configure(string name, string start)
    {
        var info = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "sc.exe"))
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        foreach (var argument in new[] { "config", name, "start=", start })
            info.ArgumentList.Add(argument);

        using var process = Process.Start(info) ?? throw new InvalidOperationException("sc.exe did not start");
        var output = process.StandardOutput.ReadToEnd();
        process.WaitForExit(15_000);
        if (process.ExitCode == 5)
            throw new UnauthorizedAccessException("changing a service needs administrator rights");
        if (process.ExitCode != 0)
            throw new InvalidOperationException(output.Trim().Length > 0 ? output.Trim() : $"sc.exe failed ({process.ExitCode})");
    }

    /// <summary>The name people know it by, read from the program's resources when it is given as a reference.</summary>
    private static string DisplayName(string? displayName, string fallback)
    {
        if (string.IsNullOrWhiteSpace(displayName))
            return fallback;
        if (!displayName.StartsWith('@'))
            return displayName;

        var buffer = new char[512];
        return NativeMethods.SHLoadIndirectString(displayName, buffer, (uint)buffer.Length, IntPtr.Zero) == 0
            ? new string(buffer, 0, Array.IndexOf(buffer, '\0') is var end and >= 0 ? end : buffer.Length)
            : fallback;
    }
}
