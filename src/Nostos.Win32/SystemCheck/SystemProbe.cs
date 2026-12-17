using System.Runtime.InteropServices;
using Microsoft.Win32;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Services;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Reads everything the System check page judges, in one pass. Safe on any thread, needs no
/// privilege, changes nothing.
///
/// Each section is read on its own and fails on its own: a machine whose firmware table cannot
/// be read still gets its displays checked. A section that throws is reported as unreadable,
/// which the page says in words, rather than taking the rest of the page with it.
/// </summary>
public static partial class SystemProbe
{
    public static SystemFacts Read()
    {
        var drives = Try(Storage.ReadDrives);

        return new SystemFacts(
            Memory: Try(ReadMemory),
            Displays: Try(Displays.Read),
            Gpus: Try(GraphicsAdapters.Read),
            Power: Try(ReadPower),
            Drives: drives,
            Libraries: Try(Storage.ReadLibraries),
            Windows: Try(ReadWindows),
            Security: Try(SecurityProbe.Read),
            DriveHealth: Try(DriveHealthProbe.Read),
            Batteries: Try(BatteryProbe.Read),
            Privacy: Try(PrivacyProbe.Read),
            Backup: Try(BackupProbe.Read));
    }

    private static T? Try<T>(Func<T?> read) where T : class
    {
        try
        {
            return read();
        }
        catch (Exception e) when (e is not OutOfMemoryException)
        {
            return null;
        }
    }

    // ------------------------------------------------------------------ memory

    private static MemoryFacts ReadMemory()
        => new(Smbios.ReadMemoryModules() ?? [], TotalPhysicalBytes(), HasPagingFile());

    private static unsafe long TotalPhysicalBytes()
    {
        // MEMORYSTATUSEX: dwLength, dwMemoryLoad, ullTotalPhys at 8, ... 64 bytes in all.
        var status = stackalloc byte[64];
        new Span<byte>(status, 64).Clear();
        *(uint*)status = 64;
        return GlobalMemoryStatusEx(status) ? (long)*(ulong*)(status + 8) : 0;
    }

    /// <summary>
    /// Whether any paging file is configured, from the setting System Properties writes. An
    /// entry such as "?:\pagefile.sys" is "system managed, on whichever drive"; an empty list,
    /// or a list of empty strings, is "No paging file".
    /// </summary>
    private static bool? HasPagingFile()
    {
        using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management");
        return key?.GetValue("PagingFiles") switch
        {
            string[] entries => entries.Any(e => !string.IsNullOrWhiteSpace(e)),
            string entry => !string.IsNullOrWhiteSpace(entry),
            null => key is null ? null : false,
            _ => null,
        };
    }

    // ------------------------------------------------------------------ power

    private static PowerFacts ReadPower()
    {
        var scheme = PowerSchemes.GetActive();
        return new PowerFacts(scheme, PowerSchemes.GetFriendlyName(scheme), SystemInfo.HasBattery,
            SystemInfo.HasBattery && SystemInfo.IsOnBatteryPower);
    }

    // ------------------------------------------------------------------ Windows settings

    private static WindowsFacts ReadWindows()
        => new(GameModeOn(), BackgroundRecordingOn(), HardwareSchedulingOn(), MemoryIntegrityOn(), SystemInfo.Build);

    /// <summary>
    /// Game Mode is on unless switched off: Windows ships it on and writes the value only when
    /// somebody turns the switch in Settings. "AllowAutoGameMode" is the older name for it.
    /// </summary>
    private static bool? GameModeOn()
    {
        using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\GameBar");
        if (key is null)
            return true;

        return key.GetValue("AutoGameModeEnabled") is not 0 && key.GetValue("AllowAutoGameMode") is not 0;
    }

    /// <summary>
    /// "Record what happened": the Game Bar keeping the last minutes of play. Off if any of the
    /// switches above it is off -- the machine policy, the per-user capture switch, or captures
    /// as a whole -- and otherwise on only when somebody turned it on, which is the default off.
    /// </summary>
    private static bool? BackgroundRecordingOn()
    {
        using (var policy = Registry.LocalMachine.OpenSubKey(@"SOFTWARE\Policies\Microsoft\Windows\GameDVR"))
        {
            if (policy?.GetValue("AllowGameDVR") is 0)
                return false;
        }

        using (var store = Registry.CurrentUser.OpenSubKey(@"System\GameConfigStore"))
        {
            if (store?.GetValue("GameDVR_Enabled") is 0)
                return false;
        }

        using var dvr = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\GameDVR");
        if (dvr?.GetValue("AppCaptureEnabled") is 0)
            return false;

        return dvr?.GetValue("HistoricalCaptureEnabled") is 1;
    }

    /// <summary>HwSchMode: 2 on, 1 off. Absent is "never set", whose meaning depends on the driver.</summary>
    private static bool? HardwareSchedulingOn()
    {
        using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Control\GraphicsDrivers");
        return key?.GetValue("HwSchMode") switch
        {
            2 => true,
            1 => false,
            _ => null,
        };
    }

    /// <summary>
    /// Whether Memory Integrity is running now, from the kernel's own code integrity flags
    /// (SystemCodeIntegrityInformation, CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED, winternl.h).
    /// The registry only says what was asked for at the last boot; this says what happened.
    /// </summary>
    private static unsafe bool? MemoryIntegrityOn()
    {
        const int systemCodeIntegrityInformation = 103;
        const uint hvciEnabled = 0x400;

        var info = stackalloc uint[2] { 8, 0 };
        try
        {
            if (NtQuerySystemInformation(systemCodeIntegrityInformation, info, 8, out _) == 0)
                return (info[1] & hvciEnabled) != 0;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
        }

        using var key = Registry.LocalMachine.OpenSubKey(
            @"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity");
        return key?.GetValue("Enabled") switch
        {
            1 => true,
            0 => false,
            _ => null,
        };
    }

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool GlobalMemoryStatusEx(byte* status);

    [LibraryImport("ntdll.dll")]
    private static unsafe partial int NtQuerySystemInformation(int informationClass, void* information, uint length, out uint returned);
}
