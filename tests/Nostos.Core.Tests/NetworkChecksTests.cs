using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;

namespace Nostos.Core.Tests;

/// <summary>The rules behind the Network page, over connections that do not exist.</summary>
public sealed class NetworkChecksTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private static readonly DateOnly Today = new(2026, 12, 16);

    private static NetworkConnection Cable(long mbps = 1000, string[]? dns = null) => new(
        "Ethernet", "Realtek PCIe GbE Family Controller", LinkKind.Wired, mbps, 1500, null, "192.168.2.1",
        dns ?? ["1.1.1.1"], PowerSavingOn: false);

    private static NetworkConnection Wifi(int signal, int channel) => new(
        "Wi-Fi", "Intel Wi-Fi 6 AX200", LinkKind.WiFi, 866, 1500, null, "192.168.2.1", ["192.168.2.1"],
        WifiSignalPercent: signal, WifiChannel: channel);

    private static PingStats Pings(string target, double median, double jitter = 0.2, int received = 20)
        => new(target, 20, received, received == 0 ? null : median, received == 0 ? null : jitter, received == 0 ? null : median + 1);

    private static IReadOnlyList<DnsTiming> Dns(double current, double cloudflare = 11, double google = 13, double quad9 = 16, string currentAddress = "1.1.1.1")
    {
        var provider = NetworkChecks.ProviderOf(currentAddress);
        var list = new List<DnsTiming>();
        if (provider is null)
            list.Add(new DnsTiming("current", currentAddress, true, current, 20, 20));
        list.Add(new DnsTiming("cloudflare", "1.1.1.1", provider == "cloudflare", provider == "cloudflare" ? current : cloudflare, 20, 20));
        list.Add(new DnsTiming("google", "8.8.8.8", provider == "google", google, 20, 20));
        list.Add(new DnsTiming("quad9", "9.9.9.9", provider == "quad9", quad9, 20, 20));
        return list;
    }

    private static readonly TcpStackFacts Clean = new("normal", "cubic", true, []);

    private static NetworkFacts Healthy() => new(
        Cable(), Pings("192.168.2.1", 0.5), Pings("1.1.1.1", 11), Dns(11), 1500, Clean,
        new SpeedTestResult(268, 43, 11, 14, 20));

    private static IReadOnlyList<CheckResult> Check(NetworkFacts facts) => NetworkChecks.Evaluate(new SystemFacts(Network: facts), Today);

    private static CheckResult Row(NetworkFacts facts, string id) => Check(facts).Single(r => r.Id == id);

    [Fact]
    public void A_healthy_connection_is_fine_everywhere_and_offers_nothing_to_change()
    {
        var results = Check(Healthy());
        Assert.All(results, r => Assert.Equal(CheckStatus.Good, r.Status));
        Assert.DoesNotContain(results, r => r.Action is { Kind: CheckActionKind.ShowTweak });
        Assert.Equal(NetworkChecks.Ids.Where(id => id != "network.vpn").Order(), results.Select(r => r.Id).Order());
    }

    [Fact]
    public void Not_measured_is_unknown_on_every_line_and_never_no_connection()
        => Assert.All(NetworkChecks.Evaluate(new SystemFacts(), Today), r => Assert.Equal(CheckStatus.Unknown, r.Status));

    [Fact]
    public void Settings_old_tools_leave_behind_are_each_found_and_each_has_its_fix()
    {
        var facts = Healthy() with { Tcp = new TcpStackFacts("restricted", "ctcp", false, ["TcpWindowSize", "DefaultTTL"]) };

        var autotuning = Row(facts, "network.autotuning");
        Assert.Equal((CheckStatus.Problem, "limited", "network.tcp-autotuning-normal"), (autotuning.Status, autotuning.Outcome, autotuning.Action!.Target));
        Assert.Equal(("old", "network.congestion-cubic"), (Row(facts, "network.congestion").Outcome, Row(facts, "network.congestion").Action!.Target));
        Assert.Equal("CTCP", Row(facts, "network.congestion").Args[0]);
        Assert.Equal(("off", "network.rss-on"), (Row(facts, "network.rss").Outcome, Row(facts, "network.rss").Action!.Target));

        var legacy = Row(facts, "network.legacy");
        Assert.Equal(("found", "network.legacy-tcp-cleanup"), (legacy.Outcome, legacy.Action!.Target));
        Assert.Equal("TcpWindowSize, DefaultTTL", legacy.Args[1]);

        Assert.All(Check(facts).Where(r => r.Action?.Kind == CheckActionKind.ShowTweak),
            r => Assert.Equal("check.action.fix", r.Action!.LabelKey));
    }

    [Theory]
    [InlineData("default")]
    [InlineData("cubic")]
    public void Windows_own_congestion_control_is_fine_whatever_it_is_called(string provider)
        => Assert.Equal(CheckStatus.Good, Row(Healthy() with { Tcp = Clean with { CongestionProvider = provider } }, "network.congestion").Status);

    [Fact]
    public void Bbr2_is_worth_reconsidering_but_not_a_problem()
    {
        var row = Row(Healthy() with { Tcp = Clean with { CongestionProvider = "bbr2" } }, "network.congestion");
        Assert.Equal((CheckStatus.Consider, "bbr2"), (row.Status, row.Outcome));
    }

    [Fact]
    public void A_clearly_faster_dns_server_is_offered_and_a_slightly_faster_one_is_not()
    {
        var slow = Row(Healthy() with { Dns = Dns(60, cloudflare: 30, google: 12, currentAddress: "192.168.2.1") }, "network.dns");
        Assert.Equal((CheckStatus.Consider, "slower", "network.dns-google"), (slow.Status, slow.Outcome, slow.Action!.Target));
        Assert.Equal(("@network.dns.router", "Google"), (slow.Args[0], slow.Args[2]));

        var close = Row(Healthy() with { Dns = Dns(20, cloudflare: 12, currentAddress: "192.168.2.1") }, "network.dns");
        Assert.Equal((CheckStatus.Good, "fast"), (close.Status, close.Outcome));
        Assert.Null(close.Action);
    }

    [Fact]
    public void A_dns_server_of_your_own_or_behind_a_vpn_is_left_alone_however_slow()
    {
        var own = Healthy() with
        {
            Connection = Cable(dns: ["192.168.2.5"]),
            Dns = Dns(90, currentAddress: "192.168.2.5"),
        };
        var pihole = Row(own, "network.dns");
        Assert.Equal((CheckStatus.Good, "custom"), (pihole.Status, pihole.Outcome));
        Assert.Null(pihole.Action);

        var vpn = Healthy() with { Connection = Cable() with { Vpn = "Mullvad" }, Dns = Dns(90, currentAddress: "10.64.0.1") };
        Assert.Equal("vpn", Row(vpn, "network.dns").Outcome);
        Assert.Null(Row(vpn, "network.dns").Action);
        Assert.Equal(("on", "Mullvad"), (Row(vpn, "network.vpn").Outcome, Row(vpn, "network.vpn").Args[0]));
    }

    [Fact]
    public void A_dns_server_that_does_not_answer_is_a_problem_with_the_fastest_one_as_its_fix()
    {
        var dns = Dns(11, currentAddress: "192.168.2.1").Select(t => t.Provider == "current" ? t with { MedianMs = null, Answered = 0, Asked = 3 } : t).ToList();
        var row = Row(Healthy() with { Dns = dns }, "network.dns");
        Assert.Equal((CheckStatus.Problem, "failing", "network.dns-cloudflare"), (row.Status, row.Outcome, row.Action!.Target));
    }

    [Theory]
    [InlineData(100, "slow", CheckStatus.Consider)]
    [InlineData(10, "slow", CheckStatus.Consider)]
    [InlineData(1000, "wired", CheckStatus.Good)]
    [InlineData(2500, "wired", CheckStatus.Good)]
    public void A_cable_that_comes_up_at_100_megabits_is_flagged(long mbps, string outcome, CheckStatus status)
    {
        var row = Row(Healthy() with { Connection = Cable(mbps) }, "network.link");
        Assert.Equal((status, outcome), (row.Status, row.Outcome));
    }

    [Theory]
    [InlineData(80, 36, "wifigood", CheckStatus.Good)]
    [InlineData(80, 6, "band24", CheckStatus.Consider)]
    [InlineData(35, 36, "weak", CheckStatus.Consider)]
    public void Wifi_is_judged_by_its_signal_and_its_band(int signal, int channel, string outcome, CheckStatus status)
    {
        var row = Row(Healthy() with { Connection = Wifi(signal, channel) }, "network.link");
        Assert.Equal((status, outcome), (row.Status, row.Outcome));
    }

    [Fact]
    public void Router_ping_gets_more_room_over_wifi_than_over_a_cable()
    {
        Assert.Equal("slow", Row(Healthy() with { Router = Pings("192.168.2.1", 8) }, "network.router").Outcome);
        Assert.Equal("ok", Row(Healthy() with { Connection = Wifi(80, 36), Router = Pings("192.168.2.1", 8, jitter: 3) }, "network.router").Outcome);
        Assert.Equal("slowwifi", Row(Healthy() with { Connection = Wifi(80, 36), Router = Pings("192.168.2.1", 30) }, "network.router").Outcome);
    }

    [Fact]
    public void Lost_packets_count_more_than_slow_ones()
    {
        Assert.Equal((CheckStatus.Problem, "loss"), Status(Row(Healthy() with { Router = Pings("192.168.2.1", 1, received: 17) }, "network.router")));
        Assert.Equal((CheckStatus.Consider, "someloss"), Status(Row(Healthy() with { Router = Pings("192.168.2.1", 1, received: 19) }, "network.router")));
        Assert.Equal((CheckStatus.Problem, "loss"), Status(Row(Healthy() with { Internet = Pings("1.1.1.1", 11, received: 18) }, "network.internet")));
        Assert.Equal((CheckStatus.Consider, "someloss"), Status(Row(Healthy() with { Internet = Pings("1.1.1.1", 11, received: 19) }, "network.internet")));
        Assert.Equal((CheckStatus.Consider, "jitter"), Status(Row(Healthy() with { Internet = Pings("1.1.1.1", 20, jitter: 15) }, "network.internet")));
        Assert.Equal((CheckStatus.Problem, "noreply"), Status(Row(Healthy() with { Internet = Pings("1.1.1.1", 0, received: 0) }, "network.internet")));
    }

    private static (CheckStatus, string) Status(CheckResult r) => (r.Status, r.Outcome);

    [Theory]
    [InlineData(13, 2, "A+")]
    [InlineData(20, 9, "A")]
    [InlineData(73, 62, "C")]
    [InlineData(450, 439, "F")]
    public void Bufferbloat_is_graded_on_the_usual_scale(double loadedUp, double added, string grade)
    {
        var result = new SpeedTestResult(268, 43, 11, 12, loadedUp);
        Assert.Equal(added, result.AddedMs, 3);
        Assert.Equal(grade, NetworkChecks.Grade(result.AddedMs));
    }

    [Fact]
    public void The_speed_test_is_only_offered_until_it_has_run_and_bloat_is_judged_by_the_ping_it_adds()
    {
        var notRun = Row(Healthy() with { Speed = null }, "network.load");
        Assert.Equal((CheckStatus.Unknown, "notrun", CheckActionKind.RunTest), (notRun.Status, notRun.Outcome, notRun.Action!.Kind));

        Assert.Equal((CheckStatus.Consider, "bloat"), Status(Row(Healthy() with { Speed = new SpeedTestResult(268, 43, 11, 12, 73) }, "network.load")));
        Assert.Equal((CheckStatus.Problem, "badbloat"), Status(Row(Healthy() with { Speed = new SpeedTestResult(268, 43, 11, 12, 300) }, "network.load")));
    }

    [Fact]
    public void A_smaller_path_mtu_is_information_with_nothing_to_change()
    {
        var row = Row(Healthy() with { PathMtu = 1492 }, "network.mtu");
        Assert.Equal((CheckStatus.Good, "smaller"), Status(row));
        Assert.Null(row.Action);
    }

    [Fact]
    public void Power_saving_on_a_cable_offers_the_tweak_that_turns_it_off_and_wifi_never_gets_the_line()
    {
        var row = Row(Healthy() with { Connection = Cable() with { PowerSavingOn = true } }, "network.adapterpower");
        Assert.Equal((CheckStatus.Consider, "network.energy-efficient-ethernet-off"), (row.Status, row.Action!.Target));
        Assert.DoesNotContain(Check(Healthy() with { Connection = Wifi(80, 36) }), r => r.Id == "network.adapterpower");
    }

    /// <summary>A connection that trips every outcome there is, between the facts above.</summary>
    private static IEnumerable<CheckResult> EveryOutcome()
    {
        var bad = new TcpStackFacts("disabled", "ctcp", false, ["DefaultTTL"]);
        NetworkFacts[] all =
        [
            Healthy(),
            new NetworkFacts(),
            Healthy() with { Connection = null },
            Healthy() with { Connection = Cable(100) with { PowerSavingOn = true }, Tcp = bad, Speed = null, PathMtu = 1492,
                             Router = Pings("192.168.2.1", 1, received: 19), Internet = Pings("1.1.1.1", 11, received: 19),
                             Dns = Dns(60, google: 12, currentAddress: "192.168.2.1") },
            Healthy() with { Connection = Cable() with { SpeedDuplexForced = true, Vpn = "Mullvad" }, Router = Pings("192.168.2.1", 1, received: 10),
                             Internet = Pings("1.1.1.1", 11, received: 10), Speed = new SpeedTestResult(268, 43, 11, 12, 73),
                             Tcp = Clean with { AutoTuning = "experimental", CongestionProvider = "bbr2" } },
            Healthy() with { Connection = Wifi(35, 6), Router = Pings("192.168.2.1", 30), Internet = Pings("1.1.1.1", 20, jitter: 15),
                             Speed = new SpeedTestResult(268, 43, 11, 12, 300), Dns = Dns(90, currentAddress: "192.168.2.5") },
            Healthy() with { Connection = Wifi(80, 6), Router = Pings("192.168.2.1", 0, received: 0), Internet = Pings("1.1.1.1", 0, received: 0) },
            Healthy() with { Connection = Wifi(80, 36), Router = Pings("192.168.2.1", 8), Internet = Pings("1.1.1.1", 90) },
            Healthy() with { Connection = Wifi(80, 36) with { WifiChannel = null }, Dns = Dns(20, cloudflare: 12, currentAddress: "192.168.2.1") },
            Healthy() with { Connection = Cable() with { Kind = LinkKind.Other }, Router = Pings("192.168.2.1", 8) },
            Healthy() with { Dns = Dns(11, currentAddress: "192.168.2.1").Select(t => t.Provider == "current" ? t with { MedianMs = null, Answered = 0 } : t).ToList() },
        ];

        return all.SelectMany(Check);
    }

    [Fact]
    public void The_outcome_machine_reaches_every_sentence_in_the_string_table()
    {
        var reached = EveryOutcome().Select(r => r.FindingKey).ToHashSet();
        var table = Strings.Keys(Language.English).Where(k => k.StartsWith("check.network.", StringComparison.Ordinal)
                                                              && !k.EndsWith(".title", StringComparison.Ordinal)
                                                              && !k.EndsWith(".why", StringComparison.Ordinal)
                                                              && !k.EndsWith(".fix", StringComparison.Ordinal));
        Assert.All(table, key => Assert.Contains(key, reached));
    }

    [Theory]
    [InlineData(Language.English)]
    [InlineData(Language.German)]
    public void Every_outcome_reads_as_a_finished_sentence_and_says_what_to_do(Language language)
    {
        Strings.Language = language;
        foreach (var result in EveryOutcome())
        {
            var args = result.Args.Select(a => a is string { Length: > 1 } s && s[0] == '@' ? Strings.Get(s[1..]) : a).ToArray();
            foreach (var key in new[] { result.TitleKey, result.WhyKey, result.FindingKey })
            {
                var text = Strings.Format(key, args);
                Assert.NotEqual(key, text);
                Assert.DoesNotContain("{", text, StringComparison.Ordinal);
                Assert.DoesNotContain("@", text, StringComparison.Ordinal);
            }

            if (result.Status is CheckStatus.Consider or CheckStatus.Problem && result.Outcome != SystemChecks.Unreadable)
                Assert.NotEqual("", Strings.GetOr(result.FixKey, ""));
        }
    }
}
