using Nostos.Core.Abstractions;
using Nostos.Core.SystemCheck;
using Nostos.Win32.Network;
using Xunit;

namespace Nostos.Tweaks.Tests;

/// <summary>The Network page's "Fix" buttons apply tweaks by id; every one has to exist, and read nothing it should not.</summary>
public sealed class NetworkTweaksTests
{
    private static readonly HashSet<string> Catalog = CatalogFactory.CreateAll().Select(t => t.Metadata.Id).ToHashSet(StringComparer.Ordinal);

    [Fact]
    public void Every_fix_on_the_network_page_is_a_tweak_in_the_catalog()
    {
        var broken = new NetworkFacts(
            new NetworkConnection("Ethernet", "Realtek", LinkKind.Wired, 1000, 1500, null, "192.168.2.1", ["192.168.2.1"], PowerSavingOn: true),
            Tcp: new TcpStackFacts("disabled", "ctcp", false, ["DefaultTTL"]),
            Dns:
            [
                new DnsTiming("current", "192.168.2.1", true, 80, 20, 20),
                new DnsTiming("cloudflare", "1.1.1.1", false, 11, 20, 20),
                new DnsTiming("google", "8.8.8.8", false, 30, 20, 20),
                new DnsTiming("quad9", "9.9.9.9", false, 30, 20, 20),
            ]);

        var targets = NetworkChecks.Evaluate(new SystemFacts(Network: broken), new DateOnly(2026, 12, 16))
            .Select(r => r.Action).OfType<CheckAction>().Where(a => a.Kind == CheckActionKind.ShowTweak).Select(a => a.Target).ToList();

        Assert.Equal(6, targets.Count);
        Assert.All(targets, id => Assert.Contains(id, Catalog));
        Assert.All(NetworkChecks.DnsTweaks.Values, id => Assert.Contains(id, Catalog));
    }

    [Fact]
    public void The_network_fixes_put_windows_defaults_back_and_ask_for_administrator_rights()
    {
        var fixes = CatalogFactory.CreateAll().Where(t => t.Metadata.Id is "network.tcp-autotuning-normal" or "network.rss-on"
            or "network.congestion-cubic" or "network.legacy-tcp-cleanup" || t.Metadata.Id.StartsWith("network.dns-", StringComparison.Ordinal)).ToList();

        Assert.Equal(7, fixes.Count);
        Assert.All(fixes, t =>
        {
            // The cleanup needs a restart to show, and everything that does is rated Moderate.
            Assert.Equal(t.Metadata.RequiresReboot ? Risk.Moderate : Risk.Safe, t.Metadata.Risk);
            Assert.True(t.Metadata.RequiresElevation);
            Assert.Equal(TweakScope.Machine, t.Metadata.Scope);
        });
    }

    [Fact]
    public void Netsh_is_read_by_its_english_labels_and_by_position_when_they_are_translated()
    {
        const string english = """

            TCP Global Parameters
            ----------------------------------------------
            Receive-Side Scaling State          : enabled
            Receive Window Auto-Tuning Level    : restricted
            Add-On Congestion Control Provider  : default
            """;
        const string german = """

            TCP-globale Parameter
            ----------------------------------------------
            Status der empfangsseitigen Skalierung : disabled
            Optimierungsebene der automatischen Optimierung des Empfangsfensters : normal
            """;

        var lines = TcpStack.Lines(english);
        Assert.Equal("restricted", TcpStack.Find(lines, "Receive Window Auto-Tuning Level", 1));
        Assert.Equal("enabled", TcpStack.Find(lines, "Receive-Side Scaling State", 0));
        Assert.Null(TcpStack.Find(lines, "Something Windows does not have", 0));

        var translated = TcpStack.Lines(german);
        Assert.Equal("disabled", TcpStack.Find(translated, "Receive-Side Scaling State", 0));
        Assert.Equal("normal", TcpStack.Find(translated, "Receive Window Auto-Tuning Level", 1));
    }

    [Fact]
    public void A_dns_query_is_a_standard_recursive_question_for_one_a_record()
    {
        var packet = DnsProbe.Build(0x1234, "discord.com");
        Assert.Equal([0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0], packet[..12]);
        Assert.Equal([7, (byte)'d'], packet[12..14]);
        Assert.Equal([0, 0, 1, 0, 1], packet[^5..]);
    }
}
