using System.Diagnostics;
using Microsoft.Win32;

namespace Nostos.Win32.Watch;

/// <summary>
/// Starting the watcher with Windows, and starting and stopping it now.
///
/// It starts from this account's Run key, like any other program that starts at sign-in, so it
/// shows on the Startup page with its memory and can be switched off there as well as here. It
/// runs as the signed-in user, which is what it needs: it measures this user's connection, and
/// writes to this user's folder.
/// </summary>
public static class WatchRegistration
{
    public const string ExeName = "nostos-watch.exe";
    public const string ProcessName = "nostos-watch";
    public const string RunValue = "Nostos Watch";

    private const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run";

    public static string? RegisteredCommand()
    {
        using var key = Registry.CurrentUser.OpenSubKey(RunKey, writable: false);
        return key?.GetValue(RunValue) as string;
    }

    /// <summary>Starts with Windows from this path. Rewritten when the app has moved.</summary>
    public static void Register(string exePath)
    {
        var command = $"\"{exePath}\"";
        if (RegisteredCommand() == command)
            return;

        using var key = Registry.CurrentUser.CreateSubKey(RunKey, writable: true);
        key.SetValue(RunValue, command, RegistryValueKind.String);
    }

    public static void Unregister()
    {
        using var key = Registry.CurrentUser.OpenSubKey(RunKey, writable: true);
        key?.DeleteValue(RunValue, throwOnMissingValue: false);
    }

    /// <summary>Watchers running for this account, from any folder.</summary>
    public static IReadOnlyList<Process> Running()
    {
        var session = Process.GetCurrentProcess().SessionId;
        var mine = new List<Process>();
        foreach (var process in Process.GetProcessesByName(ProcessName))
        {
            if (process.SessionId == session)
                mine.Add(process);
            else
                process.Dispose();
        }

        return mine;
    }

    public static bool IsRunning()
    {
        var running = Running();
        foreach (var process in running)
            process.Dispose();
        return running.Count > 0;
    }

    /// <summary>Starts it now, if it is not already running. It stays running when the app closes.</summary>
    public static bool Start(string exePath)
    {
        if (IsRunning())
            return true;

        try
        {
            Process.Start(new ProcessStartInfo(exePath) { UseShellExecute = false, CreateNoWindow = true })?.Dispose();
            return true;
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            return false;
        }
    }

    /// <summary>Stops every watcher of this account. Only ever this program, by its own name.</summary>
    public static void Stop()
    {
        foreach (var process in Running())
        {
            using (process)
            {
                try
                {
                    process.Kill();
                    process.WaitForExit(3000);
                }
                catch (Exception e) when (e is InvalidOperationException or System.ComponentModel.Win32Exception)
                {
                }
            }
        }
    }
}
