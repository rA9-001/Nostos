using System.Diagnostics;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using Nostos.Core.Watch;
using Nostos.Win32.Network;

namespace Nostos.Win32.Watch;

/// <summary>
/// The watcher's measurements, each as small as it can be.
///
/// A network look is three pings of 32 bytes and, when they answer, one DNS question: well
/// under a kilobyte a minute. Only when the pings fail does it look further, to say where the
/// connection broke.
/// </summary>
public static partial class WatchProbe
{
    public const string Target = NetworkProbe.InternetTarget;

    /// <summary>The name asked of the DNS server: Microsoft's own connectivity test, which Windows asks too.</summary>
    public const string DnsName = "www.msftconnecttest.com";

    public static NetSample Network(DateTime utc)
    {
        var sample = Look(utc);
        if (sample.Adapter.Length == 0)
            return sample;

        // On Wi-Fi, the signal and channel at the moment of the look, so a problem can say
        // later whether it came with a weak signal or a crowded band.
        var wifi = DnsServers.PhysicalUp().FirstOrDefault(n => n.Name == sample.Adapter
                                                              && n.NetworkInterfaceType == NetworkInterfaceType.Wireless80211);
        if (wifi is null || !Guid.TryParse(wifi.Id, out var id))
            return sample;
        var (signal, channel) = WifiInfo.Read(id);
        return sample with { WifiSignal = signal, WifiChannel = channel };
    }

    private static NetSample Look(DateTime utc)
    {
        var physical = DnsServers.PhysicalUp();
        if (physical.Count == 0)
            return new NetSample(utc, NetLayer.Adapter, 0, 0, null);

        var link = physical.FirstOrDefault(n => Gateway(n) is not null) ?? physical[0];
        var adapter = link.Name;

        if (Gateway(link) is not { } gateway || !HasAddress(link))
            return new NetSample(utc, NetLayer.Address, 0, 0, null, adapter);

        var times = new List<double>();
        using (var ping = new Ping())
        {
            for (var i = 0; i < 3; i++)
            {
                if (Once(ping, Target, 1000) is { } ms)
                    times.Add(ms);
                if (i < 2)
                    Thread.Sleep(200);
            }
        }

        if (times.Count == 0)
        {
            // Some networks drop pings to the internet and nothing else. A connection to the
            // same address on the HTTPS port says whether the internet is there at all.
            if (Reachable(Target, 443))
                return new NetSample(utc, DnsWorks(link) ? null : NetLayer.Dns, 0, 0, null, adapter);

            using var ping = new Ping();
            var router = Once(ping, gateway, 1000) ?? Once(ping, gateway, 1000);
            return new NetSample(utc, router is null ? NetLayer.Router : NetLayer.Internet, 3, 0, null, adapter);
        }

        times.Sort();
        var median = times[times.Count / 2];
        return new NetSample(utc, DnsWorks(link) ? null : NetLayer.Dns, 3, times.Count, median, adapter);
    }

    private static double? Once(Ping ping, string target, int timeout)
    {
        try
        {
            var reply = ping.Send(target, timeout, new byte[32]);
            return reply.Status == IPStatus.Success ? Math.Max(reply.RoundtripTime, 0.5) : null;
        }
        catch (PingException)
        {
            return null;
        }
    }

    private static bool Reachable(string address, int port)
    {
        try
        {
            using var socket = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
            var connect = socket.BeginConnect(IPAddress.Parse(address), port, null, null);
            var done = connect.AsyncWaitHandle.WaitOne(2000);
            if (done)
                socket.EndConnect(connect);
            return done && socket.Connected;
        }
        catch (SocketException)
        {
            return false;
        }
    }

    /// <summary>The connection's own DNS server answers, asked twice before it counts as not answering.</summary>
    private static bool DnsWorks(NetworkInterface link)
    {
        var server = link.GetIPProperties().DnsAddresses.FirstOrDefault(a => a.AddressFamily == AddressFamily.InterNetwork);
        if (server is null)
            return true;

        var endpoint = new IPEndPoint(server, 53);
        return DnsProbe.Query(endpoint, DnsName, TimeSpan.FromSeconds(2)) is not null
               || DnsProbe.Query(endpoint, DnsName, TimeSpan.FromSeconds(2)) is not null;
    }

    public static string? Gateway(NetworkInterface n)
    {
        try
        {
            return n.GetIPProperties().GatewayAddresses
                .Select(g => g.Address)
                .FirstOrDefault(a => a.AddressFamily == AddressFamily.InterNetwork && !a.Equals(IPAddress.Any))
                ?.ToString();
        }
        catch (NetworkInformationException)
        {
            return null;
        }
    }

    /// <summary>A real IPv4 address, not the 169.254 one Windows gives itself when the router gave none.</summary>
    public static bool HasAddress(NetworkInterface n)
    {
        try
        {
            return n.GetIPProperties().UnicastAddresses.Any(a =>
                a.Address.AddressFamily == AddressFamily.InterNetwork
                && !a.Address.ToString().StartsWith("169.254.", StringComparison.Ordinal));
        }
        catch (NetworkInformationException)
        {
            return false;
        }
    }

    /// <summary>Free and total space on the drive Windows is on, in GB.</summary>
    public static (string Drive, double FreeGb, double TotalGb) SystemDrive()
    {
        var root = Path.GetPathRoot(Environment.SystemDirectory) ?? @"C:\";
        try
        {
            var drive = new DriveInfo(root);
            return (root.TrimEnd('\\'), drive.AvailableFreeSpace / 1e9, drive.TotalSize / 1e9);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
        {
            return (root.TrimEnd('\\'), 0, 0);
        }
    }

    /// <summary>How full memory is, in percent, as Task Manager shows it.</summary>
    public static int MemoryLoad()
    {
        var status = new MemoryStatus { Length = (uint)Marshal.SizeOf<MemoryStatus>() };
        return GlobalMemoryStatusEx(ref status) ? (int)status.MemoryLoad : 0;
    }

    /// <summary>The program holding the most memory, by its name. Asked only when memory is full.</summary>
    public static string BiggestProgram()
    {
        var biggest = ("", 0L);
        foreach (var process in Process.GetProcesses())
        {
            using (process)
            {
                try
                {
                    if (process.Id <= 4 || process.ProcessName is "Memory Compression" or "Registry")
                        continue;
                    if (process.WorkingSet64 > biggest.Item2)
                        biggest = (process.ProcessName, process.WorkingSet64);
                }
                catch (InvalidOperationException)
                {
                    // It ended while being looked at.
                }
            }
        }

        return biggest.Item1;
    }

    /// <summary>True on a laptop running on its battery: the watcher then looks less often.</summary>
    public static bool OnBattery()
        => GetSystemPowerStatus(out var status) && status.AcLineStatus == 0;

    [StructLayout(LayoutKind.Sequential)]
    private struct MemoryStatus
    {
        public uint Length;
        public uint MemoryLoad;
        public ulong TotalPhys;
        public ulong AvailPhys;
        public ulong TotalPageFile;
        public ulong AvailPageFile;
        public ulong TotalVirtual;
        public ulong AvailVirtual;
        public ulong AvailExtendedVirtual;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PowerStatus
    {
        public byte AcLineStatus;
        public byte BatteryFlag;
        public byte BatteryLifePercent;
        public byte SystemStatusFlag;
        public uint BatteryLifeTime;
        public uint BatteryFullLifeTime;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GlobalMemoryStatusEx(ref MemoryStatus buffer);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetSystemPowerStatus(out PowerStatus status);

    /// <summary>Processor time spent idle and in all, across every core, since Windows started (100 ns units).</summary>
    public static (ulong Idle, ulong Total) ProcessorTimes()
        => GetSystemTimes(out var idle, out var kernel, out var user) ? (idle, kernel + user) : (0, 0);

    /// <summary>Kernel time includes idle time, so kernel + user is the whole.</summary>
    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetSystemTimes(out ulong idle, out ulong kernel, out ulong user);
}
