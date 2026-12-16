using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using Microsoft.Win32;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.Network;

/// <summary>
/// Reads and measures the network for the Network page: which connection carries the traffic,
/// ping to the router and to the internet, DNS servers raced against each other, the largest
/// packet that gets through whole, and Windows' TCP settings. The measurements run side by side
/// and the whole read takes about three seconds.
///
/// Nothing here sends more than a few kilobytes. The speed test, which does, is
/// <see cref="SpeedTest"/>, and runs only when asked.
/// </summary>
public static partial class NetworkProbe
{
    /// <summary>Cloudflare's resolver: answers ping from everywhere, and is near nearly everyone.</summary>
    public const string InternetTarget = "1.1.1.1";

    private const string AdapterClassKey =
        @"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";

    /// <summary>Energy Efficient Ethernet in its vendors' spellings; the same list as the tweak that turns it off.</summary>
    private static readonly string[] PowerSavingKeywords =
        ["*EEE", "EnableGreenEthernet", "AdvancedEEE", "EEELinkAdvertisement", "EnableSavePowerNow", "PowerSavingMode"];

    public static NetworkFacts Read(SpeedTestResult? lastSpeed = null)
    {
        var connection = Connection(out var best);

        var router = Task.Run(() => connection?.Gateway is { } gateway ? Pings(gateway, 20) : null);
        var internet = Task.Run(() => Pings(InternetTarget, 20));
        var dns = Task.Run(() => best is null ? null : DnsProbe.Benchmark(DnsOf(best), TimeSpan.FromMilliseconds(1000)));
        var mtu = Task.Run(() => connection is null ? null : PathMtu(InternetTarget, connection.Mtu));
        var tcp = Task.Run(Tcp);

        Task.WaitAll(router, internet, dns, mtu, tcp);

        return new NetworkFacts(connection, router.Result, internet.Result, dns.Result, mtu.Result, tcp.Result, lastSpeed);
    }

    private static TcpStackFacts? Tcp()
    {
        try
        {
            return TcpStack.Read();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            return null;
        }
    }

    /// <summary>The connection the internet goes out over, and the interface that route starts on.</summary>
    public static NetworkConnection? Connection(out NetworkInterface? best)
    {
        best = null;
        NetworkInterface[] all;
        try
        {
            all = NetworkInterface.GetAllNetworkInterfaces();
        }
        catch (NetworkInformationException)
        {
            return null;
        }

        var target = BitConverter.ToUInt32(IPAddress.Parse(InternetTarget).GetAddressBytes());
        if (GetBestInterface(target, out var index) == 0)
        {
            foreach (var n in all)
            {
                if (IndexOf(n) == index)
                    best = n;
            }
        }

        var physical = DnsServers.PhysicalUp();
        var bestId = best?.Id;
        var link = bestId is not null && physical.Any(p => p.Id == bestId)
            ? best
            : physical.FirstOrDefault(p => GatewayOf(p) is not null) ?? physical.FirstOrDefault();

        if (link is null)
            return null;

        var vpn = best is not null && bestId != link.Id ? best.Name : null;
        var kind = link.NetworkInterfaceType == NetworkInterfaceType.Wireless80211 ? LinkKind.WiFi : LinkKind.Wired;

        int? signal = null, channel = null;
        if (kind == LinkKind.WiFi && Guid.TryParse(link.Id, out var guid))
        {
            try
            {
                (signal, channel) = WifiInfo.Read(guid);
            }
            catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
            {
            }
        }

        var (forced, saving) = AdapterSettings(link.Id);

        return new NetworkConnection(
            Name: link.Name,
            Description: link.Description,
            Kind: kind,
            LinkMbps: link.Speed > 0 ? link.Speed / 1_000_000 : 0,
            Mtu: MtuOf(best ?? link),
            Vpn: vpn,
            Gateway: GatewayOf(link),
            DnsServers: DnsOf(best ?? link),
            WifiSignalPercent: signal,
            WifiChannel: channel,
            SpeedDuplexForced: forced,
            PowerSavingOn: saving);
    }

    private static int IndexOf(NetworkInterface n)
    {
        try
        {
            return n.GetIPProperties().GetIPv4Properties()?.Index ?? -1;
        }
        catch (NetworkInformationException)
        {
            return -1;
        }
    }

    private static int MtuOf(NetworkInterface n)
    {
        try
        {
            return n.GetIPProperties().GetIPv4Properties()?.Mtu ?? 0;
        }
        catch (NetworkInformationException)
        {
            return 0;
        }
    }

    private static string? GatewayOf(NetworkInterface n)
        => n.GetIPProperties().GatewayAddresses
            .Select(g => g.Address)
            .FirstOrDefault(a => a.AddressFamily == AddressFamily.InterNetwork && !a.Equals(IPAddress.Any))
            ?.ToString();

    private static IReadOnlyList<string> DnsOf(NetworkInterface n)
        => [.. n.GetIPProperties().DnsAddresses.Where(a => a.AddressFamily == AddressFamily.InterNetwork).Select(a => a.ToString())];

    /// <summary>
    /// From the adapter's driver settings: is the speed set by hand, and is link power saving on.
    /// The same values the "Advanced" tab of the adapter's properties shows.
    /// </summary>
    private static (bool Forced, bool? PowerSaving) AdapterSettings(string interfaceId)
    {
        try
        {
            using var adapters = Registry.LocalMachine.OpenSubKey(AdapterClassKey, writable: false);
            if (adapters is null)
                return (false, null);

            foreach (var name in adapters.GetSubKeyNames())
            {
                if (name.Length != 4 || !name.All(char.IsAsciiDigit))
                    continue;

                using var adapter = adapters.OpenSubKey(name, writable: false);
                if (adapter?.GetValue("NetCfgInstanceId") is not string id
                    || !id.Equals(interfaceId, StringComparison.OrdinalIgnoreCase))
                    continue;

                var forced = adapter.GetValue("*SpeedDuplex") is string speed && speed.Trim() != "0";

                bool? saving = null;
                foreach (var keyword in PowerSavingKeywords)
                {
                    if (adapter.GetValue(keyword) is string value)
                        saving = (saving ?? false) || value.Trim() != "0";
                }

                return (forced, saving);
            }
        }
        catch (Exception e) when (e is System.Security.SecurityException or UnauthorizedAccessException or IOException)
        {
        }

        return (false, null);
    }

    /// <summary>A run of pings a tenth of a second apart.</summary>
    public static PingStats Pings(string target, int count)
    {
        var times = new List<double>();
        using var ping = new Ping();
        var buffer = new byte[32];

        for (var i = 0; i < count; i++)
        {
            var started = System.Diagnostics.Stopwatch.GetTimestamp();
            try
            {
                var reply = ping.Send(target, 1000, buffer);
                if (reply.Status == IPStatus.Success)
                    times.Add(Math.Max(reply.RoundtripTime, 0.5));
            }
            catch (PingException)
            {
            }

            var spent = System.Diagnostics.Stopwatch.GetElapsedTime(started);
            if (i < count - 1 && spent < TimeSpan.FromMilliseconds(100))
                Thread.Sleep(TimeSpan.FromMilliseconds(100) - spent);
        }

        return Stats(target, count, times);
    }

    public static PingStats Stats(string target, int sent, IReadOnlyList<double> times)
    {
        if (times.Count == 0)
            return new PingStats(target, sent, 0, null, null, null);

        var sorted = times.Order().ToList();
        var jitter = times.Count < 2 ? 0 : times.Zip(times.Skip(1), (a, b) => Math.Abs(a - b)).Average();
        return new PingStats(target, sent, times.Count, sorted[sorted.Count / 2], jitter, sorted[^1]);
    }

    /// <summary>
    /// The largest packet that reaches the target whole: pings marked "do not fragment", halved
    /// toward the size that just gets through. Null when even a small one gets no answer.
    /// </summary>
    public static int? PathMtu(string target, int interfaceMtu)
    {
        if (interfaceMtu is <= 576 or > 9000)
            interfaceMtu = 1500;

        using var ping = new Ping();
        var options = new PingOptions(64, dontFragment: true);

        bool Fits(int mtu)
        {
            // Twice before giving up on a size: one lost ping is not a packet that is too big.
            for (var attempt = 0; attempt < 2; attempt++)
            {
                try
                {
                    if (ping.Send(target, 800, new byte[mtu - 28], options).Status == IPStatus.Success)
                        return true;
                }
                catch (PingException)
                {
                }
            }

            return false;
        }

        if (Fits(interfaceMtu))
            return interfaceMtu;
        if (!Fits(576))
            return null;

        int low = 576, high = interfaceMtu;
        while (high - low > 1)
        {
            var mid = (low + high) / 2;
            if (Fits(mid))
                low = mid;
            else
                high = mid;
        }

        return low;
    }

    [LibraryImport("iphlpapi.dll")]
    private static partial uint GetBestInterface(uint destination, out uint index);
}
