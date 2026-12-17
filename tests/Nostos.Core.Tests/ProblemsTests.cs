using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;

namespace Nostos.Core.Tests;

/// <summary>The watcher's rules and the Problems page, over measurements that never happened.</summary>
public sealed class ProblemsTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private static readonly DateTime T0 = new(2026, 12, 16, 20, 0, 0, DateTimeKind.Utc);

    private static DateTime At(int minute) => T0.AddMinutes(minute);

    private static NetSample Healthy(int minute, double ms = 12, int received = 3)
        => new(At(minute), null, 3, received, received == 0 ? null : ms, "Ethernet");

    private static NetSample Down(int minute, NetLayer layer) => new(At(minute), layer, 3, 0, null, "Ethernet");

    [Fact]
    public void A_healthy_line_produces_nothing()
    {
        var rules = new WatchRules([], T0);
        for (var m = 0; m < 120; m++)
            Assert.False(rules.Observe(Healthy(m, 11 + m % 3)));
        Assert.Empty(rules.Problems);
    }

    [Fact]
    public void An_outage_is_one_problem_for_as_long_as_it_lasts_named_by_where_it_broke()
    {
        var rules = new WatchRules([], T0);
        rules.Observe(Healthy(0));
        Assert.True(rules.Observe(Down(1, NetLayer.Router)));
        Assert.False(rules.Observe(Down(2, NetLayer.Router)));
        Assert.True(rules.Observe(Healthy(5)));

        var outage = Assert.Single(rules.Problems);
        Assert.Equal((ProblemKinds.NetOutage, "router", At(1), At(5)), (outage.Kind, outage.Arg(0), outage.StartUtc, outage.EndUtc));
    }

    [Fact]
    public void Names_that_do_not_resolve_are_their_own_problem()
    {
        var rules = new WatchRules([], T0);
        rules.Observe(Healthy(0) with { Down = NetLayer.Dns });
        rules.Observe(Healthy(3));

        var dns = Assert.Single(rules.Problems);
        Assert.Equal((ProblemKinds.NetDns, At(3)), (dns.Kind, dns.EndUtc));
    }

    [Fact]
    public void One_lost_ping_is_not_packet_loss_and_a_pattern_is()
    {
        var rules = new WatchRules([], T0);
        rules.Observe(Healthy(0, received: 2));
        for (var m = 1; m < 10; m++)
            rules.Observe(Healthy(m));
        Assert.Empty(rules.Problems);

        // Three of thirty pings lost: ten per cent.
        rules.Observe(Healthy(10, received: 1));
        rules.Observe(Healthy(11, received: 2));
        var loss = Assert.Single(rules.Problems);
        Assert.Equal((ProblemKinds.NetLoss, true), (loss.Kind, loss.IsOpen));

        // Clean again for a full window: closed.
        for (var m = 12; m < 25; m++)
            rules.Observe(Healthy(m));
        Assert.False(Assert.Single(rules.Problems).IsOpen);
    }

    [Fact]
    public void Lag_needs_a_normal_to_compare_with_and_several_minutes_above_it()
    {
        var rules = new WatchRules([], T0);

        // Straight away, before the watcher knows this line, high ping is not reported.
        for (var m = 0; m < 5; m++)
            rules.Observe(Healthy(m, 200));
        Assert.Empty(rules.Problems);

        rules = new WatchRules([], T0);
        for (var m = 0; m < 15; m++)
            rules.Observe(Healthy(m, 12));

        // Two minutes of a spike: not yet.
        rules.Observe(Healthy(15, 150));
        rules.Observe(Healthy(16, 150));
        Assert.Empty(rules.Problems);

        rules.Observe(Healthy(17, 180));
        var lag = Assert.Single(rules.Problems);
        Assert.Equal((ProblemKinds.NetLag, "180", "12"), (lag.Kind, lag.Arg(0), lag.Arg(1)));

        // The worst it got is kept; calm again closes it.
        rules.Observe(Healthy(18, 240));
        rules.Observe(Healthy(19, 13));
        Assert.Equal(("240", false), (rules.Problems[0].Arg(0), rules.Problems[0].IsOpen));
    }

    [Fact]
    public void A_problem_left_open_by_a_watcher_that_stopped_is_closed_not_continued()
    {
        var left = new Problem(ProblemKinds.NetOutage, At(0), null, ["internet", "Ethernet"]);
        var rules = new WatchRules([left], At(30));
        Assert.Equal(At(30), Assert.Single(rules.Problems).EndUtc);
    }

    [Theory]
    [InlineData(19.0, true)]
    [InlineData(46.0, false)]
    public void A_drive_is_low_on_space_by_the_same_line_the_system_check_draws(double freeGb, bool low)
    {
        var rules = new WatchRules([], T0);
        Assert.Equal(low, rules.ObserveDisk(T0, "C:", freeGb, 1000));
        Assert.Equal(low ? 1 : 0, rules.Problems.Count);
    }

    [Fact]
    public void Memory_counts_as_full_only_after_three_looks_and_names_the_biggest_program()
    {
        var rules = new WatchRules([], T0);
        var asked = 0;
        string Biggest()
        {
            asked++;
            return "chrome";
        }

        Assert.False(rules.ObserveMemory(At(0), 96, Biggest));
        Assert.False(rules.ObserveMemory(At(1), 96, Biggest));
        Assert.Equal(0, asked);
        Assert.True(rules.ObserveMemory(At(2), 97, Biggest));
        Assert.Equal(("97", "chrome"), (rules.Problems[0].Arg(0), rules.Problems[0].Arg(1)));
        Assert.True(rules.ObserveMemory(At(3), 70, Biggest));
        Assert.False(rules.Problems[0].IsOpen);
    }

    [Fact]
    public void The_log_survives_a_round_trip_and_forgets_what_is_older_than_a_month()
    {
        var path = Path.Combine(Path.GetTempPath(), $"nostos-watch-{Guid.NewGuid():n}.json");
        try
        {
            var log = new WatchLog(T0, [
                new Problem(ProblemKinds.NetLoss, T0.AddDays(-40), T0.AddDays(-40), ["12"]),
                new Problem(ProblemKinds.NetOutage, T0.AddHours(-1), T0, ["router", "Wi-Fi"]),
            ]).Trimmed(T0);
            Assert.True(log.Write(path));

            var read = WatchLog.Read(path);
            Assert.Equal(T0, read.LastSampleUtc);
            var outage = Assert.Single(read.Problems);
            Assert.Equal(["router", "Wi-Fi"], outage.Args);
        }
        finally
        {
            File.Delete(path);
        }
    }

    // ------------------------------------------------------------------ the page

    private static readonly DateOnly Today = new(2026, 12, 17);

    private static IReadOnlyList<CheckResult> Page(IReadOnlyList<Problem> problems, WatchStatus watch = WatchStatus.On,
        RepairReport? repair = null, IReadOnlyList<WatchFix>? fixes = null)
        => ProblemChecks.Evaluate(new SystemFacts(Problems: new ProblemFacts(problems, watch, T0, repair, Fixes: fixes)), Today);

    [Fact]
    public void Nothing_found_is_one_good_line_that_says_what_was_looked_at()
    {
        var rows = Page([]);
        Assert.Equal(["problem.none"], rows.Select(r => r.Id));
        Assert.Equal((CheckStatus.Good, "ok"), (rows[0].Status, rows[0].Outcome));

        // Without the watcher only Windows' own records were read, and the line does not claim more.
        Assert.All([WatchStatus.Off, WatchStatus.Stopped, WatchStatus.Unavailable],
            watch => Assert.Equal("windows", Page([], watch)[0].Outcome));
    }

    [Fact]
    public void Problems_are_newest_first_and_only_the_newest_network_one_offers_the_repair()
    {
        var rows = Page([
            new Problem(ProblemKinds.NetOutage, T0.AddHours(-5), T0.AddHours(-5).AddMinutes(3), ["internet", "Ethernet"]),
            new Problem(ProblemKinds.AppCrash, T0.AddHours(-2), T0.AddHours(-2), ["game.exe"], 3),
            new Problem(ProblemKinds.NetLoss, T0.AddHours(-1), T0, ["14"]),
        ]);

        Assert.Equal(["problem.net.loss", "problem.app.crash", "problem.net.outage"], rows.Select(r => r.Id));
        Assert.Equal("repair", rows[0].Action!.Target);
        Assert.Null(rows[2].Action);
        Assert.Equal(("many", 3), (rows[1].Outcome, rows[1].Args[3]));
        Assert.Equal("3 min", rows[2].Args[1]);
    }

    [Fact]
    public void An_outage_still_going_on_is_a_problem_and_one_that_ended_is_worth_a_look()
    {
        var now = Page([new Problem(ProblemKinds.NetOutage, T0, null, ["router", "Wi-Fi"])]);
        Assert.Equal((CheckStatus.Problem, "now.router"), (now[0].Status, now[0].Outcome));

        var past = Page([new Problem(ProblemKinds.NetOutage, T0, T0.AddMinutes(2), ["router", "Wi-Fi"])]);
        Assert.Equal((CheckStatus.Consider, "router"), (past[0].Status, past[0].Outcome));
    }

    [Fact]
    public void Problems_older_than_two_weeks_are_not_shown()
        => Assert.Equal("problem.none", Page([new Problem(ProblemKinds.AppCrash, T0.AddDays(-20), T0.AddDays(-20), ["old.exe"])])[0].Id);

    [Fact]
    public void Each_kind_sends_the_reader_to_the_page_that_deals_with_it()
    {
        var rows = Page([
            new Problem(ProblemKinds.DiskLow, T0, null, ["C:", "12"]),
            new Problem(ProblemKinds.GpuReset, T0.AddMinutes(-1), T0.AddMinutes(-1), ["nvlddmkm"]),
            new Problem(ProblemKinds.UpdateFailed, T0.AddMinutes(-2), T0.AddMinutes(-2), ["KB1", "0x80070005"]),
            new Problem(ProblemKinds.DiskErrors, T0.AddMinutes(-3), T0.AddMinutes(-3), [], 4),
        ]);

        Assert.Equal(
            [ProblemChecks.Pages.Cleanup, ProblemChecks.Pages.Check, ProblemChecks.Pages.Updates, ProblemChecks.Pages.Check],
            rows.Take(4).Select(r => r.Action!.Target));
        Assert.All(rows.Take(4), r => Assert.Equal(CheckActionKind.OpenPage, r.Action!.Kind));
    }

    [Fact]
    public void Windows_records_are_listed_whether_or_not_the_watcher_is_installed()
    {
        var crash = new Problem(ProblemKinds.AppCrash, T0, T0, ["game.exe"]);
        Assert.All(Enum.GetValues<WatchStatus>(),
            watch => Assert.Equal(["problem.app.crash"], Page([crash], watch).Select(r => r.Id)));
    }

    // ------------------------------------------------------------------ the figures

    [Fact]
    public void The_rules_report_loss_and_what_is_normal_once_they_know()
    {
        var rules = new WatchRules([], T0);
        Assert.Null(rules.LossPercent);
        Assert.Null(rules.NormalMs);

        for (var i = 0; i < 10; i++)
            rules.Observe(new NetSample(T0.AddMinutes(i), null, 3, i == 0 ? 2 : 3, 10 + i));

        Assert.Equal(100.0 / 30, rules.LossPercent!.Value, 3);
        Assert.Equal(15, rules.NormalMs);
    }

    [Fact]
    public void The_latest_figures_go_through_the_file_and_back()
    {
        var path = Path.Combine(Path.GetTempPath(), $"nostos-watch-now-{Guid.NewGuid():N}.json");
        try
        {
            var now = new WatchNow(T0, null, 12, 11, 0, 93, "C:", 46.2, 1000, [12, null, 14]);
            Assert.True(new WatchLog(T0, []) { Now = now }.Write(path));

            var back = WatchLog.Read(path).Now!;
            Assert.Equal((12.0, 93, "C:"), (back.PingMs!.Value, back.MemoryPercent, back.Drive));
            Assert.Equal([12, null, 14], back.Pings);
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void The_repair_report_says_what_was_wrong_and_what_fixed_it()
    {
        var fixedIt = Page([], repair: new RepairReport(NetLayer.Address, [("RenewAddress", true)], true))[0];
        Assert.Equal(("problem.repair", "fixed", "@problem.step.RenewAddress"), (fixedIt.Id, fixedIt.Outcome, fixedIt.Args[0]));

        var beyond = Page([], repair: new RepairReport(NetLayer.Internet, [], false))[0];
        Assert.Equal((CheckStatus.Problem, "failed.internet"), (beyond.Status, beyond.Outcome));
    }

    [Theory]
    [InlineData(5, "5 s")]
    [InlineData(200, "3 min")]
    [InlineData(7500, "2 h 5 min")]
    [InlineData(7200, "2 h")]
    public void How_long_reads_in_units_every_language_shares(int seconds, string text)
        => Assert.Equal(text, ProblemChecks.Duration(TimeSpan.FromSeconds(seconds)));

    /// <summary>Every kind and outcome there is, to hold the string table to them.</summary>
    private static IEnumerable<CheckResult> EveryOutcome()
    {
        var problems = new List<Problem>();
        foreach (var layer in new[] { "adapter", "address", "router", "internet" })
        {
            problems.Add(new Problem(ProblemKinds.NetOutage, T0, T0.AddMinutes(1), [layer, "Ethernet"]));
            problems.Add(new Problem(ProblemKinds.NetOutage, T0, null, [layer, "Ethernet"]));
        }

        foreach (var kind in new[] { ProblemKinds.NetLoss, ProblemKinds.NetLag, ProblemKinds.NetDns, ProblemKinds.DiskLow, ProblemKinds.MemoryHigh })
        {
            problems.Add(new Problem(kind, T0, null, ["12", "34"]));
            problems.Add(new Problem(kind, T0, T0.AddMinutes(4), ["12", "34"]));
        }

        problems.Add(new Problem(ProblemKinds.AppCrash, T0, T0, ["a.exe"]));
        problems.Add(new Problem(ProblemKinds.AppCrash, T0, T0, ["a.exe"], 4));
        problems.Add(new Problem(ProblemKinds.BlueScreen, T0, T0, ["0x00000abc"]));
        problems.Add(new Problem(ProblemKinds.BlueScreen, T0, T0, [""]));
        problems.Add(new Problem(ProblemKinds.Shutdown, T0, T0, ["button"]));
        problems.Add(new Problem(ProblemKinds.Shutdown, T0, T0, [""]));
        problems.Add(new Problem(ProblemKinds.GpuReset, T0, T0, ["nvlddmkm"]));
        problems.Add(new Problem(ProblemKinds.DiskErrors, T0, T0, [], 3));
        problems.Add(new Problem(ProblemKinds.UpdateFailed, T0, T0, ["KB5000", "0x8024"]));
        problems.Add(new Problem("future.kind", T0, T0, []));

        // Every cause a crash can be put down to, once and many times.
        foreach (var (module, code) in new[]
                 {
                     ("nvwgf2umx.dll", "c0000005"), ("atiumd64.dll", "c0000005"), ("igd10iumd64.dll", "c0000005"),
                     ("GameOverlayRenderer64.dll", "c0000005"), ("d3d11.dll", "c0000005"), ("AudioSes.dll", "c0000005"),
                     ("VCRUNTIME140.dll", "c0000409"), ("KERNELBASE.dll", "e0434352"), ("ntdll.dll", "c0000374"),
                     ("a.exe", "c0000005"), ("ntdll.dll", "c000001d"), ("plugin.dll", "c0000005"),
                 })
        {
            problems.Add(new Problem(ProblemKinds.AppCrash, T0, T0, ["a.exe", module, code]));
            problems.Add(new Problem(ProblemKinds.AppCrash, T0, T0, ["a.exe", module, code], 3));
        }

        foreach (var code in new[] { "0x000000d1", "0x00000116", "0x0000001a", "0x00000124", "0x0000007a", "0x1000009f", "0x000000ef" })
            problems.Add(new Problem(ProblemKinds.BlueScreen, T0, T0, [code]));

        problems.Add(new Problem(ProblemKinds.SpaceFound, T0, null, ["23.4", "9.1", "14.3"]));

        foreach (var reason in new[] { "failing", "damage", "spare", "reallocated" })
            problems.Add(new Problem(ProblemKinds.DriveWorse, T0, null, ["Samsung SSD (C:)", reason, "3"]));

        var all = Page(problems).ToList();

        // The causes several crashes share.
        all.AddRange(Page([
            new Problem(ProblemKinds.GpuReset, T0, T0, ["nvlddmkm"]),
            new Problem(ProblemKinds.BlueScreen, T0, T0, ["0x00000116"]),
            new Problem(ProblemKinds.GpuReset, T0, T0, ["nvlddmkm"]),
        ]));
        // Wi-Fi: dropouts at a weak signal, and at a good one on a crowded band.
        all.AddRange(Page([
            new Problem(ProblemKinds.NetOutage, T0, T0.AddMinutes(3), ["router", "Wi-Fi", "22", "5"]),
            new Problem(ProblemKinds.NetLoss, T0, T0.AddMinutes(9), ["14", "31", "2.4"]),
            new Problem(ProblemKinds.NetLag, T0, T0.AddMinutes(5), ["140", "20", "18", "5"]),
        ]));
        all.AddRange(Page([
            new Problem(ProblemKinds.NetLoss, T0, T0.AddMinutes(9), ["14", "80", "2.4"]),
            new Problem(ProblemKinds.NetLag, T0, T0.AddMinutes(5), ["140", "20", "74", "2.4"]),
            new Problem(ProblemKinds.NetLoss, T0, T0.AddMinutes(9), ["11", "90", "2.4"]),
        ]));
        all.AddRange(Page([
            new Problem(ProblemKinds.BlueScreen, T0, T0, ["0x00000124"]),
            new Problem(ProblemKinds.BlueScreen, T0, T0, ["0x0000001a"]),
        ]));
        all.AddRange(Page([]));
        foreach (var watch in Enum.GetValues<WatchStatus>())
            all.AddRange(Page([], watch));
        all.AddRange(Page([], repair: new RepairReport(null, [("check", true)], true)));
        all.AddRange(Page([], repair: new RepairReport(NetLayer.Dns, [("FlushDns", true)], true)));
        all.AddRange(Page([], repair: new RepairReport(NetLayer.Router, [("RestartAdapter", false)], false, NeedsAdministrator: true)));
        foreach (var layer in Enum.GetValues<NetLayer>())
            all.AddRange(Page([], repair: new RepairReport(layer, [("RestartAdapter", true), ("SwitchDns", true), ("ResetWinsock", true)], false)));

        // One of each kind of fix the watcher can report, for each step it knows.
        foreach (var step in new[] { FixSteps.FlushDns, FixSteps.RenewAddress, FixSteps.RestartAdapter, FixSteps.SwitchDns, FixSteps.CleanTemp, FixSteps.CleanCaches })
        {
            var kind = FixSteps.IsCleaning(step) ? ProblemKinds.DiskLow : ProblemKinds.NetDns;
            all.AddRange(Page([], fixes:
            [
                new WatchFix(T0, kind, step, true, true, 1.5),
                new WatchFix(T0, kind, step, true, false, 0.2),
                new WatchFix(T0, kind, step, false, false),
                new WatchFix(T0, kind, step, false, false, NeedsService: true),
            ]));
        }

        return all;
    }

    [Fact]
    public void The_pages_outcomes_reach_every_sentence_written_for_them()
    {
        var reached = EveryOutcome().Select(r => r.FindingKey).ToHashSet();
        var written = Strings.Keys(Language.English)
            .Where(k => k.StartsWith("check.problem.", StringComparison.Ordinal))
            .Where(k => !k.EndsWith(".title", StringComparison.Ordinal) && !k.EndsWith(".why", StringComparison.Ordinal)
                        && !k.EndsWith(".fix", StringComparison.Ordinal));
        Assert.Equal("", string.Join(" ", written.Where(key => !reached.Contains(key))));
    }

    [Theory]
    [InlineData(Language.English)]
    [InlineData(Language.German)]
    public void Every_outcome_reads_as_a_finished_sentence_and_says_what_to_do(Language language)
    {
        Strings.Language = language;
        foreach (var result in EveryOutcome())
        {
            var args = result.Args.Select(a => a is string { Length: > 1 } s && s[0] == '@'
                ? string.Join(" → ", s.Split(" → ").Select(p => Strings.Get(p[1..])))
                : a).ToArray();

            foreach (var key in new[] { result.TitleKey, result.WhyKey, result.FindingKey })
            {
                var text = Strings.Format(key, args);
                Assert.NotEqual(key, text);
                Assert.DoesNotContain("{", text, StringComparison.Ordinal);
                Assert.DoesNotContain("@", text, StringComparison.Ordinal);
                Assert.DoesNotContain("problem.", text, StringComparison.Ordinal);
            }

            if (result.Status is CheckStatus.Problem && result.Id != "problem.repair" || result.Id == "problem.repair" && result.Outcome.StartsWith("failed", StringComparison.Ordinal))
                Assert.NotEqual("", Strings.GetOr(result.FixKey, ""));
        }
    }

    [Theory]
    [InlineData("game.exe", "nvwgf2umx_cfg.dll", "c0000005", "nvidia")]
    [InlineData("game.exe", "amdxc64.dll", "c0000005", "amd")]
    [InlineData("game.exe", "GameOverlayRenderer64.dll", "c0000005", "overlay")]
    [InlineData("game.exe", "game.exe", "c0000005", "itself")]
    [InlineData("game.exe", "ntdll.dll", "c000001d", "cpu")]
    [InlineData("tool.exe", "KERNELBASE.dll", "e0434352", "dotnet")]
    [InlineData("game.exe", "unknown", "c0000005", null)]
    [InlineData("game.exe", "", "", null)]
    public void A_program_crash_is_put_down_to_the_file_it_stopped_in(string app, string module, string code, string? cause)
        => Assert.Equal(cause, CrashCauses.ForApp(app, module, code));

    [Theory]
    [InlineData("0x00000116", "VIDEO_TDR_FAILURE", "graphics")]
    [InlineData("0x1000007e", "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED", "driver")]
    [InlineData("124", "WHEA_UNCORRECTABLE_ERROR", "hardware")]
    public void A_stop_code_is_named_and_explained(string code, string name, string cause)
        => Assert.Equal((name, cause), CrashCauses.ForStopCode(code));

    [Fact]
    public void An_unknown_stop_code_keeps_the_general_advice()
    {
        Assert.Null(CrashCauses.ForStopCode("0x00000abc"));
        Assert.Null(CrashCauses.ForStopCode("not a code"));
        var row = Page([new Problem(ProblemKinds.BlueScreen, T0, T0, ["0x00000abc"])]).Single();
        Assert.Equal("code", row.Outcome);
    }

    [Fact]
    public void One_program_crashing_in_the_driver_is_its_row_but_several_make_a_pattern()
    {
        var one = Page([new Problem(ProblemKinds.AppCrash, T0, T0, ["a.exe", "nvwgf2umx.dll", "c0000005"], 5)]);
        Assert.DoesNotContain(one, r => r.Id == "problem.pattern");

        var several = Page([
            new Problem(ProblemKinds.AppCrash, T0, T0, ["a.exe", "nvwgf2umx.dll", "c0000005"], 2),
            new Problem(ProblemKinds.AppCrash, T0, T0, ["b.exe", "d3d11.dll", "c0000005"]),
        ]);
        var pattern = several.First();
        Assert.Equal(("problem.pattern", "graphics"), (pattern.Id, pattern.Outcome));
        Assert.Equal(3, pattern.Args[0]);
        Assert.Equal("a.exe, b.exe", pattern.Args[2]);
    }

    [Fact]
    public void A_drive_that_got_worse_opens_a_problem_that_survives_a_restart_and_alerts_at_once()
    {
        var rules = new WatchRules([], T0);
        var before = new SystemCheck.DriveSample(new DateOnly(2026, 12, 1), "SSD (C:)", 3, 0, null, null, false, 100, 10, 100);
        Assert.False(rules.ObserveDrives(T0, [(before, before with { LifeUsed = 4 })]));
        Assert.True(rules.ObserveDrives(T0, [(before, before with { MediaErrors = 7 })]));
        Assert.False(rules.ObserveDrives(T0.AddHours(6), [(before, before with { MediaErrors = 7 })]));

        var restarted = new WatchRules(rules.Problems, T0.AddHours(8));
        var open = Assert.Single(restarted.Problems, p => p.IsOpen);
        Assert.Equal(["SSD (C:)", "damage", "7"], open.Args);

        var alert = Assert.Single(WatchAlerts.Due(restarted.Problems, [], T0.AddHours(8), new AlertMemory()));
        Assert.Equal(AlertTone.Problem, alert.Tone);

        Assert.True(restarted.ObserveDrives(T0 + WatchRules.DriveWorseOpen, []));
        Assert.DoesNotContain(restarted.Problems, p => p.IsOpen);
    }
}
