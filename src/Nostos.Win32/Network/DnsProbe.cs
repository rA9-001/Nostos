using System.Buffers.Binary;
using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Text;
using Nostos.Core.SystemCheck;

namespace Nostos.Win32.Network;

/// <summary>
/// Times DNS servers by asking them directly: one plain query over UDP, the way Windows' own
/// resolver asks, timed from send to answer. Windows' cache is not involved, so what is measured
/// is the server, not this PC remembering the answer.
///
/// The names are well-known sites. A big public resolver has those cached, and so does a router
/// that has been on for a while; that is fair, because it is what browsing feels like. A
/// resolver that is slow even for these is slow for everything.
/// </summary>
public static class DnsProbe
{
    public static readonly string[] Names =
    [
        "www.google.com", "www.youtube.com", "www.wikipedia.org", "www.amazon.com", "www.reddit.com",
        "store.steampowered.com", "www.microsoft.com", "discord.com", "www.twitch.tv", "www.netflix.com",
    ];

    public static IReadOnlyList<DnsTiming> Benchmark(IReadOnlyList<string> currentServers, TimeSpan timeout)
    {
        var servers = new List<(string Provider, string Address, bool Current)>();
        var current = currentServers.Where(a => IPAddress.TryParse(a, out var ip) && ip.AddressFamily == AddressFamily.InterNetwork).ToList();
        var first = current.FirstOrDefault();

        if (first is not null && NetworkChecks.ProviderOf(first) is null)
            servers.Add(("current", first, true));

        foreach (var (provider, addresses) in NetworkChecks.DnsAddresses)
            servers.Add((provider, addresses[0], first is not null && NetworkChecks.ProviderOf(first) == provider));

        // All at once: each server gets its own socket, and the run takes as long as the slowest.
        var tasks = servers.Select(s => Task.Run(() => Time(s.Provider, s.Address, s.Current, timeout))).ToArray();
        Task.WaitAll(tasks);
        return [.. tasks.Select(t => t.Result)];
    }

    private static DnsTiming Time(string provider, string address, bool current, TimeSpan timeout)
    {
        var times = new List<double>();
        var asked = 0;
        var endpoint = new IPEndPoint(IPAddress.Parse(address), 53);

        // Twice through: the first round may fill the server's cache, the median sees both.
        for (var round = 0; round < 2; round++)
        {
            foreach (var name in Names)
            {
                // A server that answered none of the first three is not going to: a VPN or a
                // network blocking outside DNS. Waiting out the rest would only stall the page.
                if (asked >= 3 && times.Count == 0)
                    break;

                asked++;
                if (Query(endpoint, name, timeout) is { } ms)
                    times.Add(ms);
            }
        }

        times.Sort();
        double? median = times.Count == 0 ? null : times[times.Count / 2];
        return new DnsTiming(provider, address, current, median, times.Count, asked);
    }

    /// <summary>One A query; the milliseconds to a matching answer, or null.</summary>
    public static double? Query(IPEndPoint server, string name, TimeSpan timeout)
    {
        var id = (ushort)Random.Shared.Next(ushort.MaxValue);
        var packet = Build(id, name);

        try
        {
            using var socket = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            socket.ReceiveTimeout = (int)timeout.TotalMilliseconds;
            socket.Connect(server);

            var watch = Stopwatch.StartNew();
            socket.Send(packet);

            var buffer = new byte[1500];
            while (watch.Elapsed < timeout)
            {
                var read = socket.Receive(buffer);
                if (read >= 12 && BinaryPrimitives.ReadUInt16BigEndian(buffer) == id && (buffer[2] & 0x80) != 0)
                    return watch.Elapsed.TotalMilliseconds;
            }
        }
        catch (SocketException)
        {
            // A timeout, or a network that refuses DNS to anything but its own server.
        }

        return null;
    }

    /// <summary>A standard query, recursion wanted, one question: name, type A, class IN.</summary>
    public static byte[] Build(ushort id, string name)
    {
        var bytes = new List<byte>(32 + name.Length);
        bytes.AddRange([(byte)(id >> 8), (byte)id, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
        foreach (var label in name.Split('.'))
        {
            bytes.Add((byte)label.Length);
            bytes.AddRange(Encoding.ASCII.GetBytes(label));
        }
        bytes.AddRange([0, 0, 1, 0, 1]);
        return [.. bytes];
    }
}
