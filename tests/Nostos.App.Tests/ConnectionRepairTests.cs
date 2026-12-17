using Nostos.App.ViewModels;
using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;
using Nostos.Ipc;

namespace Nostos.App.Tests;

/// <summary>The repair sequence over a connection that exists only as a list of measurements.</summary>
public sealed class ConnectionRepairTests
{
    public ConnectionRepairTests() => Strings.Language = Language.English;

    /// <summary>Returns the measurements in order, then the last one for ever.</summary>
    private static Func<NetSample> Probe(params NetLayer?[] layers)
    {
        var i = 0;
        return () => new NetSample(DateTime.UtcNow, layers[Math.Min(i++, layers.Length - 1)], 3, 3, 12, "Ethernet");
    }

    private sealed class Steps
    {
        public List<string> Run { get; } = [];
        public List<string> Tweaks { get; } = [];
        public Func<string, NetworkRepairResult>? Answer { get; init; }

        public ConnectionRepair For(Func<NetSample> probe, string? fastest = "network.dns-cloudflare") => new(
            probe,
            (step, adapter) =>
            {
                Run.Add(step);
                return Task.FromResult(Answer?.Invoke(step) ?? new NetworkRepairResult(step, true, "ok"));
            },
            () => Task.FromResult(fastest),
            id =>
            {
                Tweaks.Add(id);
                return Task.CompletedTask;
            },
            settle: TimeSpan.FromMilliseconds(1));
    }

    private static readonly IProgress<string> Quiet = new Progress<string>(_ => { });

    [Fact]
    public async Task A_working_connection_is_left_alone()
    {
        var steps = new Steps();
        var report = await steps.For(Probe(new NetLayer?[] { null })).RunAsync(Quiet);

        Assert.Equal((null, true), (report.Found, report.Fixed));
        Assert.Empty(steps.Run);
    }

    [Fact]
    public async Task No_address_asks_the_router_again_and_stops_as_soon_as_that_works()
    {
        var steps = new Steps();
        var report = await steps.For(Probe(NetLayer.Address, null)).RunAsync(Quiet);

        Assert.Equal(["RenewAddress"], steps.Run);
        Assert.Equal((NetLayer.Address, true), (report.Found, report.Fixed));
    }

    [Fact]
    public async Task When_a_new_address_does_not_help_the_network_card_is_restarted()
    {
        var down = Enumerable.Repeat<NetLayer?>(NetLayer.Address, 9).Append(null).ToArray();
        var steps = new Steps();
        var report = await steps.For(Probe(down)).RunAsync(Quiet);

        Assert.Equal(["RenewAddress", "RestartAdapter"], steps.Run);
        Assert.True(report.Fixed);
    }

    [Fact]
    public async Task Names_that_do_not_resolve_get_the_cache_cleared_then_a_faster_server_as_a_tweak()
    {
        var steps = new Steps();
        // Down for the first look and the six after clearing the cache; working after the switch.
        var report = await steps.For(Probe(Enumerable.Repeat<NetLayer?>(NetLayer.Dns, 7).Append(null).ToArray())).RunAsync(Quiet);

        Assert.Equal(["FlushDns"], steps.Run);
        Assert.Equal(["network.dns-cloudflare"], steps.Tweaks);
        Assert.Equal([("FlushDns", true), ("SwitchDns", true)], report.Steps);
        Assert.True(report.Fixed);
    }

    [Fact]
    public async Task The_internet_beyond_the_router_is_not_something_this_pc_can_repair()
    {
        var steps = new Steps();
        var report = await steps.For(Probe(NetLayer.Internet)).RunAsync(Quiet);

        Assert.Empty(steps.Run);
        Assert.Equal((NetLayer.Internet, false), (report.Found, report.Fixed));
    }

    [Fact]
    public async Task A_step_refused_for_want_of_rights_is_reported_as_that()
    {
        var steps = new Steps { Answer = s => new NetworkRepairResult(s, false, "needs admin", NeedsAdministrator: true) };
        var report = await steps.For(Probe(NetLayer.Router)).RunAsync(Quiet);

        Assert.Equal(["RestartAdapter"], steps.Run);
        Assert.Equal((false, true), (report.Fixed, report.NeedsAdministrator));
    }
}
