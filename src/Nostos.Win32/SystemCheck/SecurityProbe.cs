using System.Runtime.InteropServices;
using Microsoft.Win32;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.SystemCheck;

/// <summary>
/// Reads what the Security page judges. No privilege, no WMI, nothing changed.
///
/// Antivirus and firewall come from Windows Security Center, the same verdict the shield in the
/// taskbar shows, so a third-party antivirus counts as one. Each fact is read on its own: one
/// that fails is unknown, and the rest are still reported.
/// </summary>
public static partial class SecurityProbe
{
    private const string PolicySystem = @"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";

    public static SecurityFacts Read() => new(
        AntivirusOk: Try(() => ProviderHealthy(WscAntivirus)),
        FirewallOk: Try(() => ProviderHealthy(WscFirewall)),
        AccountControlOn: Try(() => IsSet(Dword(PolicySystem, "EnableLUA"))),
        AccountControlSilent: Try(() => !IsSet(Dword(PolicySystem, "ConsentPromptBehaviorAdmin"))),
        SecureBootOn: Try(() => IsSet(Dword(@"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled"))),
        TpmVersion: Try(ReadTpmVersion),
        SystemDriveEncrypted: Try(SystemDriveEncrypted),
        RemoteDesktopOn: Try(RemoteDesktopOn),
        AutomaticSignIn: Try<bool>(() => Text(@"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "AutoAdminLogon") == "1"),
        CredentialProtectionOn: Try<bool>(() => Dword(@"SYSTEM\CurrentControlSet\Control\Lsa", "RunAsPPL") is > 0));

    private static T? Try<T>(Func<T?> read) where T : struct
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

    private static bool? IsSet(int? value) => value is { } v ? v != 0 : null;

    private static int? Dword(string key, string name)
    {
        using var opened = Registry.LocalMachine.OpenSubKey(key);
        return opened?.GetValue(name) as int?;
    }

    private static string? Text(string key, string name)
    {
        using var opened = Registry.LocalMachine.OpenSubKey(key);
        return opened?.GetValue(name)?.ToString();
    }

    /// <summary>The policy wins over the setting, as it does in Windows.</summary>
    private static bool? RemoteDesktopOn()
        => !IsSet(Dword(@"SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services", "fDenyTSConnections")
                  ?? Dword(@"SYSTEM\CurrentControlSet\Control\Terminal Server", "fDenyTSConnections"));

    // ------------------------------------------------------------------ Security Center

    private const uint WscFirewall = 0x1;
    private const uint WscAntivirus = 0x4;

    /// <summary>
    /// Good is yes; poor or snoozed is no. "Not monitored" is unknown, and so is anything but
    /// S_OK: wscapi.h documents that with the service stopped it returns S_FALSE and always says
    /// "poor", which would accuse a PC whose antivirus is fine.
    /// </summary>
    private static bool? ProviderHealthy(uint provider)
    {
        if (WscGetSecurityProviderHealth(provider, out var health) != 0)
            return null;

        return health switch { 0 => true, 2 or 3 => false, _ => null };
    }

    [LibraryImport("wscapi.dll")]
    private static partial int WscGetSecurityProviderHealth(uint providers, out int health);

    // ------------------------------------------------------------------ TPM

    private const uint TpmNotFound = 0x8028400F;   // TBS_E_TPM_NOT_FOUND

    private static unsafe int? ReadTpmVersion()
    {
        // TPM_DEVICE_INFO: structVersion, tpmVersion, tpmInterfaceType, tpmImpRevision.
        var info = stackalloc uint[4] { 1, 0, 0, 0 };
        return Tbsi_GetDeviceInfo(16, info) switch
        {
            0 => (int)info[1],
            TpmNotFound => 0,
            _ => null,
        };
    }

    [LibraryImport("tbs.dll")]
    private static unsafe partial uint Tbsi_GetDeviceInfo(uint size, uint* info);

    // ------------------------------------------------------------------ drive encryption

    /// <summary>
    /// The shell property behind Explorer's padlock on a drive. BitLocker's own interface needs
    /// administrator rights to say the same thing.
    /// </summary>
    private static unsafe bool? SystemDriveEncrypted()
    {
        var drive = Path.GetPathRoot(Environment.SystemDirectory)!;
        var iid = new Guid("7e9fb0d3-919f-4307-ab2e-9b1860310c93");   // IShellItem2

        if (PSGetPropertyKeyFromName("System.Volume.BitLockerProtection", out var key) != 0
            || SHCreateItemFromParsingName(drive, 0, in iid, out var item) != 0)
        {
            return null;
        }

        var vtable = *(void***)item;
        try
        {
            // Slots from IShellItem2Vtbl in ShObjIdl_core.h: GetInt32 is 16, Release is 2.
            int value;
            if (((delegate* unmanaged[Stdcall]<nint, PropertyKey*, int*, int>)vtable[16])(item, &key, &value) != 0)
                return null;

            return value switch
            {
                1 or 3 or 6 => true,         // on, encrypting, on and locked
                2 or 4 or 5 or 8 => false,   // off, decrypting, suspended, waiting to be activated
                _ => null,
            };
        }
        finally
        {
            ((delegate* unmanaged[Stdcall]<nint, uint>)vtable[2])(item);
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PropertyKey
    {
        public Guid FormatId;
        public uint PropertyId;
    }

    [LibraryImport("propsys.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int PSGetPropertyKeyFromName(string name, out PropertyKey key);

    [LibraryImport("shell32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int SHCreateItemFromParsingName(string path, nint bindContext, in Guid iid, out nint item);
}
