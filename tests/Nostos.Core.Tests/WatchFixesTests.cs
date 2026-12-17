using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;

namespace Nostos.Core.Tests;

/// <summary>
/// What the watcher may fix on its own, how its week is summed up, and the health score: all
/// pure, so tested against problems that never happened.
/// </summary>
public sealed class WatchFixesTests : IDisposable
{
    private static readonly DateTime Now = new(2026, 12, 17, 12, 0, 0, DateTimeKind.Utc);

    public WatchFixesTests() => Strings.Language = Language.English;

    public void Dispose() => Strings.Language = Language.English;

    private static Problem Open(string kind, params string[] args) => new(kind, Now.AddMinutes(-5), null, args);

    [Fact]
    public void Quick_fixes_change_nothing_lasting_and_deeper_ones_only_come_when_allowed()
    {
        var dns = Open(ProblemKinds.NetDns, "Ethernet");
        Assert.Equal([FixSteps.FlushDns], FixPlan.For(dns, FixLevel.Quick));
        Assert.Equal([FixSteps.FlushDns, FixSteps.SwitchDns], FixPlan.For(dns, FixLevel.Deeper));
        Assert.Empty(FixPlan.For(dns, FixLevel.Off));

        var disk = Open(ProblemKinds.DiskLow, "C:", "12");
        Assert.Equal([FixSteps.CleanTemp], FixPlan.For(disk, FixLevel.Quick));
        Assert.Equal([FixSteps.CleanTemp, FixSteps.CleanCaches], FixPlan.For(disk, FixLevel.Deeper));

        var address = Open(ProblemKinds.NetOutage, "address", "Wi-Fi");
        Assert.Equal([FixSteps.RenewAddress], FixPlan.For(address, FixLevel.Quick));
        Assert.Equal([FixSteps.RenewAddress, FixSteps.RestartAdapter], FixPlan.For(address, FixLevel.Deeper));
        Assert.Equal("Wi-Fi", FixPlan.Adapter(address));
    }

    [Fact]
    public void Switching_DNS_can_be_left_out_of_the_deeper_fixes_on_its_own()
    {
        Assert.True(WatchSettings.Default.SwitchDns);
        Assert.Equal([FixSteps.FlushDns], FixPlan.For(Open(ProblemKinds.NetDns, "Ethernet"), FixLevel.Deeper, switchDns: false));
        Assert.Equal([FixSteps.RenewAddress, FixSteps.RestartAdapter],
            FixPlan.For(Open(ProblemKinds.NetOutage, "address", "Wi-Fi"), FixLevel.Deeper, switchDns: false));
    }

    [Theory]
    [InlineData("adapter")]
    [InlineData("internet")]
    public void Nothing_is_tried_for_what_a_PC_cannot_fix(string layer)
        => Assert.Empty(FixPlan.For(Open(ProblemKinds.NetOutage, layer, "Ethernet"), FixLevel.Deeper));

    [Theory]
    [InlineData(ProblemKinds.MemoryHigh)]
    [InlineData(ProblemKinds.NetLag)]
    [InlineData(ProblemKinds.NetLoss)]
    [InlineData(ProblemKinds.AppCrash)]
    public void What_only_the_user_can_decide_is_left_to_them(string kind)
        => Assert.Empty(FixPlan.For(Open(kind, "95", "game.exe"), FixLevel.Deeper));

    [Fact]
    public void A_problem_that_is_over_is_not_fixed()
        => Assert.Empty(FixPlan.For(new Problem(ProblemKinds.NetDns, Now.AddHours(-1), Now, ["Ethernet"]), FixLevel.Deeper));

    [Fact]
    public void Every_step_that_needs_rights_goes_to_the_service_and_the_rest_need_none()
    {
        Assert.True(FixSteps.NeedsService(FixSteps.RenewAddress));
        Assert.True(FixSteps.NeedsService(FixSteps.SwitchDns));
        Assert.False(FixSteps.NeedsService(FixSteps.FlushDns));
        Assert.False(FixSteps.NeedsService(FixSteps.CleanTemp));
    }

    [Fact]
    public void Settings_default_to_quick_fixes_and_no_alerts_and_survive_a_round_trip()
    {
        Assert.Equal(new WatchSettings(false, FixLevel.Quick), WatchSettings.Default);

        var path = Path.Combine(Path.GetTempPath(), $"nostos-watch-settings-{Guid.NewGuid():n}.json");
        try
        {
            Assert.Equal(WatchSettings.Default, WatchSettings.Read(path));
            var chosen = new WatchSettings(true, FixLevel.Deeper, "de");
            Assert.True(chosen.Write(path));
            Assert.Equal(chosen, WatchSettings.Read(path));
            Assert.Contains("\"deeper\"", File.ReadAllText(path), StringComparison.OrdinalIgnoreCase);

            File.WriteAllText(path, "{ not json");
            Assert.Equal(WatchSettings.Default, WatchSettings.Read(path));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void Each_day_adds_its_looks_and_old_days_are_dropped()
    {
        IReadOnlyList<WatchDay> days = [];
        var today = new DateOnly(2026, 12, 17);
        days = WatchDay.Record(days, today, 20);
        days = WatchDay.Record(days, today, 30);
        days = WatchDay.Record(days, today, null);

        var day = Assert.Single(days);
        Assert.Equal((3, 2), (day.Looks, day.Answered));
        Assert.Equal(25, day.AveragePingMs);

        for (var i = 1; i <= 30; i++)
            days = WatchDay.Record(days, today.AddDays(i), 10);
        Assert.Equal(WatchDay.Keep, days.Count);
        Assert.Equal(today.AddDays(30), days[^1].Date);
    }

    [Fact]
    public void The_week_counts_crashes_dropouts_and_time_offline_against_the_week_before()
    {
        var today = DateOnly.FromDateTime(Now.ToLocalTime());
        IReadOnlyList<Problem> problems =
        [
            new(ProblemKinds.AppCrash, Now.AddDays(-1), Now.AddDays(-1), ["game.exe"], 3),
            new(ProblemKinds.AppCrash, Now.AddDays(-9), Now.AddDays(-9), ["game.exe"], 5),
            new(ProblemKinds.BlueScreen, Now.AddDays(-2), Now.AddDays(-2), ["0x9f"]),
            new(ProblemKinds.NetOutage, Now.AddDays(-3), Now.AddDays(-3).AddMinutes(10), ["router", "Wi-Fi"]),
            new(ProblemKinds.NetOutage, Now.AddDays(-10), Now.AddDays(-10).AddMinutes(2), ["router", "Wi-Fi"]),
            new(ProblemKinds.NetOutage, Now.AddDays(-11), Now.AddDays(-11).AddMinutes(3), ["router", "Wi-Fi"]),
        ];
        IReadOnlyList<WatchDay> days =
        [
            new(today.AddDays(-1), 100, 100, 2000),
            new(today.AddDays(-9), 100, 100, 3000),
        ];
        IReadOnlyList<WatchFix> fixes = [new(Now.AddDays(-3), ProblemKinds.NetOutage, FixSteps.RenewAddress, true, true)];

        var week = WeeklySummary.Build(problems, days, fixes, Now);

        Assert.True(week.HasLastWeek);
        Assert.Equal(new WeekFigures(3, 1, 1, TimeSpan.FromMinutes(10), 20, 1), week.ThisWeek);
        Assert.Equal(new WeekFigures(5, 0, 2, TimeSpan.FromMinutes(5), 30, 0), week.LastWeek);
    }

    [Fact]
    public void A_first_week_says_so_rather_than_comparing_with_nothing()
    {
        var week = WeeklySummary.Build([], [new WatchDay(DateOnly.FromDateTime(Now.ToLocalTime()), 10, 10, 200)], [], Now);
        Assert.False(week.HasLastWeek);
        Assert.Equal(20, week.ThisWeek.AveragePingMs);
        Assert.Null(week.LastWeek.AveragePingMs);
    }

    [Fact]
    public void An_outage_still_going_counts_up_to_now()
    {
        var week = WeeklySummary.Build([new Problem(ProblemKinds.NetOutage, Now.AddMinutes(-30), null, ["router", ""])], [], [], Now);
        Assert.Equal(TimeSpan.FromMinutes(30), week.ThisWeek.Offline);
    }

    [Fact]
    public void A_clean_PC_scores_100_and_each_page_can_only_take_off_its_share()
    {
        Assert.Equal(100, HealthScore.From([new HealthPage(0, 0), new HealthPage(0, 0), new HealthPage(0, 0)]));
        Assert.Equal(100 - 12 - 4, HealthScore.From([new HealthPage(1, 1)]));
        Assert.Equal(100 - HealthScore.PageCap, HealthScore.From([new HealthPage(20, 0)]));
        Assert.Equal(100 - HealthScore.WatcherCap, HealthScore.From([new HealthPage(20, 0, HealthScore.WatcherCap)]));
        Assert.Equal(0, HealthScore.From([new HealthPage(20, 0), new HealthPage(20, 0), new HealthPage(20, 0)]));
    }

    [Fact]
    public void The_score_ignores_hardware_preferences_and_what_another_page_already_counts()
    {
        // One memory stick cannot be fixed by software, Game Mode off is a choice, and low space
        // is the System check's storage row already: none of them may take points off.
        Assert.False(HealthScore.Counts("memory.channels"));
        Assert.False(HealthScore.Counts("windows.gamemode"));
        Assert.False(HealthScore.Counts("problem.disk.low"));
        Assert.True(HealthScore.Counts("storage.free"));
        Assert.True(HealthScore.Counts("problem.app.crash"));

        foreach (var id in HealthScore.NotScored)
            Assert.Contains(id, SystemChecks.Ids);
    }

    [Theory]
    [InlineData(100, "good")]
    [InlineData(85, "good")]
    [InlineData(84, "fair")]
    [InlineData(60, "fair")]
    [InlineData(59, "poor")]
    public void The_word_beside_the_number(int score, string grade) => Assert.Equal(grade, HealthScore.Grade(score));

    [Fact]
    public void A_network_problem_is_left_a_minute_to_clear_by_itself_before_anything_is_tried()
    {
        var dns = new Problem(ProblemKinds.NetDns, Now.AddSeconds(-30), null, ["Ethernet"]);
        Assert.False(FixPlan.Ready(dns, Now));
        Assert.True(FixPlan.Ready(dns, Now.AddSeconds(31)));
        Assert.True(FixPlan.Ready(new Problem(ProblemKinds.DiskLow, Now, null, ["C:", "12"]), Now));
    }

    private static Problem Since(string kind, TimeSpan ago, params string[] args) => new(kind, Now - ago, null, args);

    [Fact]
    public void Only_what_needs_the_user_interrupts_them()
    {
        var memory = new AlertMemory();
        IReadOnlyList<Problem> problems =
        [
            Since(ProblemKinds.MemoryHigh, TimeSpan.FromHours(1), "97", "game.exe"),
            Since(ProblemKinds.NetOutage, TimeSpan.FromHours(1), "adapter", "Ethernet"),
            Since(ProblemKinds.DiskLow, TimeSpan.FromHours(1), "C:", "14.2"),
            Since(ProblemKinds.NetLag, TimeSpan.FromMinutes(5), "120", "20"),
            Since(ProblemKinds.NetOutage, TimeSpan.FromSeconds(50), "router", "Wi-Fi"),
            new Problem(ProblemKinds.NetDns, Now.AddHours(-1), Now.AddMinutes(-50), ["Ethernet"]),
        ];

        Assert.Empty(WatchAlerts.Due(problems, [], Now, memory));
    }

    [Fact]
    public void A_problem_that_lasts_alerts_once_and_its_kind_then_keeps_quiet_for_a_while()
    {
        var memory = new AlertMemory();
        var first = Since(ProblemKinds.NetOutage, TimeSpan.FromMinutes(3), "router", "Wi-Fi");

        var alert = Assert.Single(WatchAlerts.Due([first], [], Now, memory));
        Assert.Equal(("Your router is not answering", AlertTone.Problem), (alert.Title, alert.Tone));
        Assert.Empty(WatchAlerts.Due([first], [], Now.AddMinutes(1), memory));

        // The connection came back and dropped again ten minutes later: still the same hour.
        var second = Since(ProblemKinds.NetOutage, TimeSpan.FromMinutes(-10), "router", "Wi-Fi");
        Assert.Empty(WatchAlerts.Due([second], [], Now.AddMinutes(13), memory));
        Assert.Single(WatchAlerts.Due([second], [], Now.AddMinutes(75), memory));
    }

    [Fact]
    public void An_alert_says_what_Nostos_already_tried_and_what_to_do()
    {
        var dns = Since(ProblemKinds.NetDns, TimeSpan.FromMinutes(5), "Ethernet");
        var alert = Assert.Single(WatchAlerts.Due([dns], [new WatchFix(Now.AddMinutes(-4), ProblemKinds.NetDns, FixSteps.FlushDns, true, false)], Now, new AlertMemory()));

        Assert.Equal("Websites are not loading", alert.Title);
        Assert.StartsWith("The internet works", alert.Text, StringComparison.Ordinal);
        Assert.EndsWith("Already tried: clearing the DNS cache.", alert.Text, StringComparison.Ordinal);

        var disk = WatchAlerts.For(Since(ProblemKinds.DiskLow, TimeSpan.Zero, "C:", "6.4"), []);
        Assert.Equal(("Drive C: is nearly full", AlertTone.Warning), (disk.Title, disk.Tone));
        Assert.StartsWith("Only 6.4 GB left", disk.Text, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData(ProblemKinds.NetOutage, "address")]
    [InlineData(ProblemKinds.NetOutage, "router")]
    [InlineData(ProblemKinds.NetOutage, "internet")]
    [InlineData(ProblemKinds.NetDns, "Ethernet")]
    [InlineData(ProblemKinds.NetLoss, "12")]
    [InlineData(ProblemKinds.NetLag, "120")]
    [InlineData(ProblemKinds.DiskLow, "C:")]
    public void Every_alert_is_written_in_every_language(string kind, string first)
    {
        foreach (var language in Enum.GetValues<Language>())
        {
            Strings.Language = language;
            var alert = WatchAlerts.For(new Problem(kind, Now, null, [first, kind == ProblemKinds.DiskLow ? "6" : "20"]),
                [new WatchFix(Now, kind, FixSteps.FlushDns, true, false)]);
            foreach (var text in new[] { alert.Title, alert.Text, WatchAlerts.Caption, WatchAlerts.Action })
            {
                Assert.DoesNotContain("alert.", text, StringComparison.Ordinal);
                Assert.DoesNotContain("{", text, StringComparison.Ordinal);
            }
        }
    }

    [Fact]
    public void The_language_code_the_app_writes_is_the_one_the_watcher_reads()
    {
        foreach (var language in Enum.GetValues<Language>())
            Assert.Equal(language, WatchAlerts.LanguageOf(Strings.CodeOf(language)));
        Assert.Null(WatchAlerts.LanguageOf("xx"));
        Assert.Null(WatchAlerts.LanguageOf(null));
    }
}
