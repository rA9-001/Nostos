using System.Globalization;

namespace Nostos.Core.SystemCheck;

public enum LinkKind
{
    Wired,
    WiFi,
    Other,
}

/// <summary>
/// The physical connection to the router: the cable or the Wi-Fi, not a VPN tunnel on top.
/// </summary>
/// <param name="Name">The adapter's name in Windows, "Ethernet".</param>
/// <param name="Description">The hardware, "Realtek PCIe GbE Family Controller".</param>
/// <param name="LinkMbps">What the link negotiated, in megabits; 0 when unknown.</param>
/// <param name="Mtu">The largest packet Windows sends on the route to the internet.</param>
/// <param name="Vpn">The VPN carrying the traffic, when one is; null otherwise.</param>
/// <param name="Gateway">The router's address.</param>
/// <param name="DnsServers">The DNS servers this connection asks, in order.</param>
/// <param name="WifiSignalPercent">Wi-Fi signal quality, 0 to 100; null when not readable.</param>
/// <param name="WifiChannel">Wi-Fi channel; 1 to 14 is the 2.4 GHz band.</param>
/// <param name="SpeedDuplexForced">The adapter's speed is set by hand instead of negotiated.</param>
/// <param name="PowerSavingOn">Energy Efficient Ethernet or Green Ethernet is on; null when the card has neither.</param>
public sealed record NetworkConnection(
    string Name,
    string Description,
    LinkKind Kind,
    long LinkMbps,
    int Mtu,
    string? Vpn,
    string? Gateway,
    IReadOnlyList<string> DnsServers,
    int? WifiSignalPercent = null,
    int? WifiChannel = null,
    bool SpeedDuplexForced = false,
    bool? PowerSavingOn = null);

/// <summary>A run of pings to one address.</summary>
/// <param name="JitterMs">The average difference between one reply and the next.</param>
public sealed record PingStats(string Target, int Sent, int Received, double? MedianMs, double? JitterMs, double? WorstMs)
{
    public double LossPercent => Sent == 0 ? 0 : (Sent - Received) * 100.0 / Sent;
}

/// <summary>How fast one DNS server answered.</summary>
/// <param name="Provider">"cloudflare", "google", "quad9", or "current" for one that is none of those.</param>
/// <param name="IsCurrent">This connection asks this server now.</param>
/// <param name="MedianMs">The median answer time; null when it answered nothing.</param>
public sealed record DnsTiming(string Provider, string Address, bool IsCurrent, double? MedianMs, int Answered, int Asked);

/// <summary>Windows' TCP settings, as netsh reports them. Null where it could not be read.</summary>
/// <param name="AutoTuning">The receive window auto-tuning level: normal, restricted, highlyrestricted, disabled, experimental.</param>
/// <param name="CongestionProvider">The Internet template's congestion control: cubic, ctcp, newreno, dctcp, bbr2, default.</param>
/// <param name="LegacyValues">Old registry values left by tuning tools, by name.</param>
public sealed record TcpStackFacts(string? AutoTuning, string? CongestionProvider, bool? Rss, IReadOnlyList<string> LegacyValues);

/// <summary>A speed test with the ping measured during it.</summary>
/// <param name="IdleMs">Ping before the test, with the line quiet.</param>
/// <param name="LoadedDownMs">Ping while downloading flat out.</param>
/// <param name="LoadedUpMs">Ping while uploading flat out.</param>
public sealed record SpeedTestResult(double DownMbps, double UpMbps, double IdleMs, double LoadedDownMs, double LoadedUpMs)
{
    /// <summary>How much the line's own queue adds when it is busy: bufferbloat.</summary>
    public double AddedMs => Math.Max(0, Math.Max(LoadedDownMs, LoadedUpMs) - IdleMs);
}

/// <summary>What the Network page judges. Null always means "not measured".</summary>
/// <param name="PathMtu">The largest packet that reached the internet without being split.</param>
public sealed record NetworkFacts(
    NetworkConnection? Connection = null,
    PingStats? Router = null,
    PingStats? Internet = null,
    IReadOnlyList<DnsTiming>? Dns = null,
    int? PathMtu = null,
    TcpStackFacts? Tcp = null,
    SpeedTestResult? Speed = null);

/// <summary>
/// The rules behind the Network page.
///
/// Measured first, judged second, and changed only where the measurement says so. Most of what
/// network "optimizers" set is either Windows' default already, ignored by Windows since Vista,
/// or a trade that only pays on one kind of link. So this page does two things such tools do
/// not: it measures the line (ping, jitter, loss, DNS, lag under load) to say where a delay
/// actually comes from, and it looks for the settings old tools left behind that now cost
/// speed. Every change it offers is a tweak, journalled and undoable.
/// </summary>
public static class NetworkChecks
{
    public static readonly string[] Ids =
    [
        "network.link",
        "network.vpn",
        "network.router",
        "network.internet",
        "network.load",
        "network.dns",
        "network.mtu",
        "network.autotuning",
        "network.congestion",
        "network.rss",
        "network.legacy",
        "network.adapterpower",
    ];

    /// <summary>The DNS providers Nostos can switch to, with the tweak that does it.</summary>
    public static readonly IReadOnlyDictionary<string, string> DnsTweaks = new Dictionary<string, string>(StringComparer.Ordinal)
    {
        ["cloudflare"] = "network.dns-cloudflare",
        ["google"] = "network.dns-google",
        ["quad9"] = "network.dns-quad9",
    };

    /// <summary>Their primary addresses: how a current server is recognised as one of them.</summary>
    public static readonly IReadOnlyDictionary<string, string[]> DnsAddresses = new Dictionary<string, string[]>(StringComparer.Ordinal)
    {
        ["cloudflare"] = ["1.1.1.1", "1.0.0.1"],
        ["google"] = ["8.8.8.8", "8.8.4.4"],
        ["quad9"] = ["9.9.9.9", "149.112.112.112"],
    };

    /// <summary>A DNS server this much faster, and a third faster, is worth switching to. Less is noise.</summary>
    public const double DnsWorthMs = 15;

    private static CheckAction Fix(string tweak) => new(CheckActionKind.ShowTweak, tweak, "check.action.fix");

    private static CheckResult Unknown(string id) => new(id, CheckStatus.Unknown, SystemChecks.Unreadable, []);

    private static string Ms(double? value) => value is { } v
        ? v < 1 ? "<1" : v < 10 ? v.ToString("0.0", CultureInfo.CurrentCulture) : v.ToString("0", CultureInfo.CurrentCulture)
        : "–";

    private static string Pct(double value) => value.ToString("0", CultureInfo.CurrentCulture);

    public static string Speed(long mbps) => mbps switch
    {
        <= 0 => "–",
        >= 1000 when mbps % 1000 == 0 => $"{mbps / 1000} Gbit/s",
        >= 1000 => (mbps / 1000.0).ToString("0.#", CultureInfo.CurrentCulture) + " Gbit/s",
        _ => $"{mbps} Mbit/s",
    };

    public static IReadOnlyList<CheckResult> Evaluate(SystemFacts facts, DateOnly today)
    {
        // Not measured is not "no connection": every line says it could not tell.
        if (facts.Network is not { } n)
            return [.. Ids.Where(id => id is not ("network.vpn" or "network.adapterpower")).Select(Unknown)];

        var results = new List<CheckResult>
        {
            Link(n.Connection),
        };

        if (n.Connection?.Vpn is { } vpn)
            results.Add(new CheckResult("network.vpn", CheckStatus.Good, "on", [vpn]));

        results.Add(Router(n.Connection, n.Router));
        results.Add(Internet(n.Internet));
        results.Add(Load(n.Speed));
        results.Add(Dns(n.Connection, n.Dns));
        results.Add(Mtu(n.Connection, n.PathMtu));
        results.Add(AutoTuning(n.Tcp));
        results.Add(Congestion(n.Tcp));
        results.Add(Rss(n.Tcp));
        results.Add(Legacy(n.Tcp));

        if (n.Connection is { Kind: LinkKind.Wired, PowerSavingOn: { } saving })
        {
            results.Add(saving
                ? new CheckResult("network.adapterpower", CheckStatus.Consider, "on", [n.Connection.Description],
                    Fix("network.energy-efficient-ethernet-off"))
                : new CheckResult("network.adapterpower", CheckStatus.Good, "off", [n.Connection.Description]));
        }

        // The speed test that has not run goes straight after what needs doing, not to the bottom
        // with the lines that could not be read: it is the one measurement waiting on a click.
        return [.. results.OrderBy(r => r.Outcome == "notrun" ? (int)CheckStatus.Consider + 0.5 : (int)r.Status)];
    }

    /// <summary>
    /// The cable or the Wi-Fi. Args: adapter name, link speed, Wi-Fi signal %, band.
    /// A wired gigabit card that comes up at 100 Mbit/s is nearly always the cable.
    /// </summary>
    private static CheckResult Link(NetworkConnection? c)
    {
        const string id = "network.link";
        if (c is null)
            return new CheckResult(id, CheckStatus.Problem, "none", ["", "", "", ""]);

        var band = c.WifiChannel switch
        {
            null => "",
            <= 14 => "2.4 GHz",
            _ => "5 GHz",
        };
        object[] args = [c.Name, Speed(c.LinkMbps), c.WifiSignalPercent?.ToString(CultureInfo.CurrentCulture) ?? "–", band];

        if (c.SpeedDuplexForced)
            return new CheckResult(id, CheckStatus.Consider, "forced", args);

        if (c.Kind == LinkKind.Wired)
        {
            return c.LinkMbps is > 0 and <= 100
                ? new CheckResult(id, CheckStatus.Consider, "slow", args)
                : new CheckResult(id, CheckStatus.Good, "wired", args);
        }

        if (c.Kind == LinkKind.WiFi)
        {
            if (c.WifiSignalPercent is < 50)
                return new CheckResult(id, CheckStatus.Consider, "weak", args);
            if (c.WifiChannel is <= 14)
                return new CheckResult(id, CheckStatus.Consider, "band24", args);
            return new CheckResult(id, CheckStatus.Good, c.WifiSignalPercent is null || c.WifiChannel is null ? "wifi" : "wifigood", args);
        }

        return new CheckResult(id, CheckStatus.Good, "other", args);
    }

    /// <summary>
    /// Ping to the router: the part of the trip inside the home. Args: median, jitter, loss %, worst.
    /// Wired, anything over a few milliseconds is the home network; Wi-Fi gets more room.
    /// </summary>
    private static CheckResult Router(NetworkConnection? c, PingStats? p)
    {
        const string id = "network.router";
        if (p is null || p.Sent == 0)
            return Unknown(id);

        object[] args = [Ms(p.MedianMs), Ms(p.JitterMs), Pct(p.LossPercent), Ms(p.WorstMs)];
        if (p.Received == 0)
            return new CheckResult(id, CheckStatus.Unknown, "noreply", args);

        var wifi = c?.Kind == LinkKind.WiFi;
        if (p.LossPercent >= 10)
            return new CheckResult(id, CheckStatus.Problem, "loss", args);
        if (p.LossPercent > 0)
            return new CheckResult(id, CheckStatus.Consider, "someloss", args);

        var slow = wifi ? 15 : 5;
        var jittery = wifi ? 10 : 3;
        if (p.MedianMs > slow || p.JitterMs > jittery)
            return new CheckResult(id, CheckStatus.Consider, wifi ? "slowwifi" : "slow", args);

        return new CheckResult(id, CheckStatus.Good, "ok", args);
    }

    /// <summary>Ping to the internet. Args: median, jitter, loss %, worst, the address.</summary>
    private static CheckResult Internet(PingStats? p)
    {
        const string id = "network.internet";
        if (p is null || p.Sent == 0)
            return Unknown(id);

        object[] args = [Ms(p.MedianMs), Ms(p.JitterMs), Pct(p.LossPercent), Ms(p.WorstMs), p.Target];
        if (p.Received == 0)
            return new CheckResult(id, CheckStatus.Problem, "noreply", args);
        // One ping in twenty can go missing on a healthy line; two is a pattern.
        if (p.LossPercent >= 10)
            return new CheckResult(id, CheckStatus.Problem, "loss", args);
        if (p.LossPercent > 0)
            return new CheckResult(id, CheckStatus.Consider, "someloss", args);
        if (p.JitterMs > 10)
            return new CheckResult(id, CheckStatus.Consider, "jitter", args);
        if (p.MedianMs > 60)
            return new CheckResult(id, CheckStatus.Consider, "far", args);

        return new CheckResult(id, CheckStatus.Good, "ok", args);
    }

    /// <summary>
    /// The grade on the same scale as the common bufferbloat tests, from the ping the line adds
    /// when it is full.
    /// </summary>
    public static string Grade(double addedMs) => addedMs switch
    {
        < 5 => "A+",
        < 30 => "A",
        < 60 => "B",
        < 200 => "C",
        < 400 => "D",
        _ => "F",
    };

    /// <summary>
    /// Speed, and how much the ping rises while the line is full. Args: down, up, idle ping,
    /// ping added, grade. The rise is the one network delay a home can usually fix, and no
    /// setting in Windows fixes it: it is the router's queue.
    /// </summary>
    private static CheckResult Load(SpeedTestResult? s)
    {
        const string id = "network.load";
        if (s is null)
            return new CheckResult(id, CheckStatus.Unknown, "notrun", ["", "", "", "", ""],
                new CheckAction(CheckActionKind.RunTest, "speed", "check.action.runtest"));

        var again = new CheckAction(CheckActionKind.RunTest, "speed", "check.action.runagain");
        object[] args =
        [
            s.DownMbps.ToString("0", CultureInfo.CurrentCulture),
            s.UpMbps.ToString("0", CultureInfo.CurrentCulture),
            Ms(s.IdleMs),
            Ms(s.AddedMs),
            Grade(s.AddedMs),
        ];

        return s.AddedMs switch
        {
            < 30 => new CheckResult(id, CheckStatus.Good, "ok", args, again),
            < 100 => new CheckResult(id, CheckStatus.Consider, "bloat", args, again),
            _ => new CheckResult(id, CheckStatus.Problem, "badbloat", args, again),
        };
    }

    private static bool IsPrivate(string address)
        => address.StartsWith("10.", StringComparison.Ordinal)
           || address.StartsWith("192.168.", StringComparison.Ordinal)
           || (address.StartsWith("172.", StringComparison.Ordinal)
               && int.TryParse(address.Split('.')[1], out var b) && b is >= 16 and <= 31)
           || address.StartsWith("fd", StringComparison.OrdinalIgnoreCase)
           || address.StartsWith("fe80", StringComparison.OrdinalIgnoreCase);

    /// <summary>A provider's name as people know it. Names, so the same in every language.</summary>
    public static string Display(string provider) => provider switch
    {
        "cloudflare" => "Cloudflare",
        "google" => "Google",
        "quad9" => "Quad9",
        _ => provider,
    };

    /// <summary>Which provider a DNS address belongs to, by key; null for any other server.</summary>
    public static string? ProviderOf(string address)
        => DnsAddresses.FirstOrDefault(p => p.Value.Contains(address)).Key;

    /// <summary>
    /// The current DNS server against the three big public ones. Args: current (provider key or
    /// address), its time, the fastest's provider key, its time.
    ///
    /// A DNS server on the local network that is not the router is somebody's own (a Pi-hole, a
    /// company's) and is never second-guessed. Behind a VPN the VPN owns DNS.
    /// </summary>
    private static CheckResult Dns(NetworkConnection? c, IReadOnlyList<DnsTiming>? timings)
    {
        const string id = "network.dns";
        if (c is null || timings is null || timings.Count == 0)
            return Unknown(id);

        var current = timings.FirstOrDefault(t => t.IsCurrent);
        if (current is null)
            return Unknown(id);

        var name = current.Provider != "current"
            ? Display(current.Provider)
            : current.Address == c.Gateway ? "@network.dns.router" : current.Address;

        var best = timings
            .Where(t => t.Provider != "current" && t.MedianMs is not null && t.Answered * 2 >= t.Asked)
            .OrderBy(t => t.MedianMs)
            .FirstOrDefault();

        object[] args = [name, Ms(current.MedianMs), best is null ? "" : Display(best.Provider), Ms(best?.MedianMs)];

        if (c.Vpn is not null)
            return new CheckResult(id, CheckStatus.Good, "vpn", args);

        if (current.Provider == "current" && current.Address != c.Gateway && IsPrivate(current.Address))
            return new CheckResult(id, CheckStatus.Good, "custom", args);

        if (current.MedianMs is null || current.Answered * 2 < current.Asked)
        {
            return best is null
                ? new CheckResult(id, CheckStatus.Problem, "failing", args)
                : new CheckResult(id, CheckStatus.Problem, "failing", args, Fix(DnsTweaks[best.Provider]));
        }

        if (best is not null
            && best.Provider != current.Provider
            && current.MedianMs - best.MedianMs >= DnsWorthMs
            && best.MedianMs < current.MedianMs * 0.67)
        {
            return new CheckResult(id, CheckStatus.Consider, "slower", args, Fix(DnsTweaks[best.Provider]));
        }

        return new CheckResult(id, CheckStatus.Good, best is null || best.Provider == current.Provider ? "best" : "fast", args);
    }

    /// <summary>
    /// Whether full-size packets reach the internet whole. Args: the adapter's MTU, the path's.
    /// Information, not a fix: Windows finds a smaller path on its own, and pinning the PC's MTU
    /// to one path would shrink every packet on the home network too.
    /// </summary>
    private static CheckResult Mtu(NetworkConnection? c, int? path)
    {
        const string id = "network.mtu";
        if (c is null || path is null || c.Mtu <= 0)
            return Unknown(id);

        object[] args = [c.Mtu, path];
        return path < c.Mtu
            ? new CheckResult(id, CheckStatus.Good, "smaller", args)
            : new CheckResult(id, CheckStatus.Good, "ok", args);
    }

    /// <summary>Receive window auto-tuning. Anything below normal caps how fast one download can go.</summary>
    private static CheckResult AutoTuning(TcpStackFacts? t)
    {
        const string id = "network.autotuning";
        return t?.AutoTuning?.ToLowerInvariant() switch
        {
            null => Unknown(id),
            "normal" => new CheckResult(id, CheckStatus.Good, "normal", ["normal"]),
            "experimental" => new CheckResult(id, CheckStatus.Consider, "experimental", ["experimental"], Fix("network.tcp-autotuning-normal")),
            var level => new CheckResult(id, CheckStatus.Problem, "limited", [level], Fix("network.tcp-autotuning-normal")),
        };
    }

    /// <summary>How TCP backs off when the line is full. CUBIC is Windows' own choice for a PC.</summary>
    private static CheckResult Congestion(TcpStackFacts? t)
    {
        const string id = "network.congestion";
        var provider = t?.CongestionProvider?.ToLowerInvariant();
        return provider switch
        {
            null => Unknown(id),
            "cubic" or "default" => new CheckResult(id, CheckStatus.Good, "cubic", [provider.ToUpperInvariant()]),
            "bbr2" => new CheckResult(id, CheckStatus.Consider, "bbr2", ["BBR2"], Fix("network.congestion-cubic")),
            _ => new CheckResult(id, CheckStatus.Consider, "old", [provider.ToUpperInvariant()], Fix("network.congestion-cubic")),
        };
    }

    /// <summary>Receive-side scaling: incoming traffic spread over several cores instead of one.</summary>
    private static CheckResult Rss(TcpStackFacts? t)
    {
        const string id = "network.rss";
        return t?.Rss switch
        {
            null => Unknown(id),
            true => new CheckResult(id, CheckStatus.Good, "on", []),
            false => new CheckResult(id, CheckStatus.Consider, "off", [], Fix("network.rss-on")),
        };
    }

    /// <summary>Registry values old tuning tools wrote. Args: how many, their names.</summary>
    private static CheckResult Legacy(TcpStackFacts? t)
    {
        const string id = "network.legacy";
        if (t is null)
            return Unknown(id);

        return t.LegacyValues.Count == 0
            ? new CheckResult(id, CheckStatus.Good, "none", [0, ""])
            : new CheckResult(id, CheckStatus.Consider, "found", [t.LegacyValues.Count, string.Join(", ", t.LegacyValues)],
                Fix("network.legacy-tcp-cleanup"));
    }
}
