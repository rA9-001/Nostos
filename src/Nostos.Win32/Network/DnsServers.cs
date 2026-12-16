using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace Nostos.Win32.Network;

/// <summary>
/// The DNS servers of the PC's real network adapters, read from where Windows keeps them and set
/// through SetInterfaceDnsSettings, the call Settings itself makes. Set that way, the change is
/// live at once and survives a reboot, and an empty list hands the adapter back to its router.
/// </summary>
public static partial class DnsServers
{
    private const string V4 = @"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
    private const string V6 = @"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces";

    /// <summary>
    /// Ethernet and Wi-Fi adapters that are connected, leaving out virtual switches, VPN tunnels
    /// and the like: their DNS belongs to whatever made them.
    /// </summary>
    public static IReadOnlyList<NetworkInterface> PhysicalUp()
    {
        try
        {
            return
            [
                .. NetworkInterface.GetAllNetworkInterfaces().Where(n =>
                    n.OperationalStatus == OperationalStatus.Up
                    && (n.NetworkInterfaceType is NetworkInterfaceType.Ethernet or NetworkInterfaceType.Wireless80211
                        or NetworkInterfaceType.GigabitEthernet or NetworkInterfaceType.FastEthernetT)
                    && !IsVirtual(n.Description)),
            ];
        }
        catch (NetworkInformationException)
        {
            return [];
        }
    }

    private static readonly string[] VirtualWords =
    [
        "Hyper-V", "Virtual", "VPN", "TAP-", "WireGuard", "Wintun", "VMware", "VirtualBox",
        "Loopback", "Npcap", "Bluetooth", "Tunnel", "ZeroTier", "Tailscale", "OpenVPN",
    ];

    public static bool IsVirtual(string description)
        => VirtualWords.Any(w => description.Contains(w, StringComparison.OrdinalIgnoreCase));

    /// <summary>The servers set by hand on an adapter, comma-separated; empty when it takes them from the router.</summary>
    public static string ReadStatic(string interfaceId, bool ipv6)
    {
        using var key = Registry.LocalMachine.OpenSubKey($@"{(ipv6 ? V6 : V4)}\{interfaceId}", writable: false);
        return (key?.GetValue("NameServer") as string ?? "").Replace(' ', ',').Trim(',');
    }

    /// <summary>Sets an adapter's servers; an empty list means "from the router" again.</summary>
    public static void Set(string interfaceId, bool ipv6, string servers)
    {
        var settings = new DnsInterfaceSettings
        {
            Version = 1,
            Flags = NameServerFlag | (ipv6 ? Ipv6Flag : 0),
        };

        var text = Marshal.StringToHGlobalUni(servers);
        try
        {
            settings.NameServer = text;
            var error = SetInterfaceDnsSettings(Guid.Parse(interfaceId), in settings);
            if (error != 0)
                throw new System.ComponentModel.Win32Exception((int)error);
        }
        finally
        {
            Marshal.FreeHGlobal(text);
        }
    }

    /// <summary>So the next lookup asks the new server instead of answering from memory.</summary>
    public static void FlushCache()
    {
        try
        {
            DnsFlushResolverCache();
        }
        catch (EntryPointNotFoundException)
        {
        }
    }

    private const ulong Ipv6Flag = 0x1;
    private const ulong NameServerFlag = 0x2;

    [StructLayout(LayoutKind.Sequential)]
    private struct DnsInterfaceSettings
    {
        public uint Version;
        public ulong Flags;
        public IntPtr Domain;
        public IntPtr NameServer;
        public IntPtr SearchList;
        public uint RegistrationEnabled;
        public uint RegisterAdapterName;
        public uint EnableLlmnr;
        public uint QueryAdapterName;
        public IntPtr ProfileNameServer;
    }

    [LibraryImport("iphlpapi.dll")]
    private static partial uint SetInterfaceDnsSettings(Guid interfaceId, in DnsInterfaceSettings settings);

    [LibraryImport("dnsapi.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DnsFlushResolverCache();
}
