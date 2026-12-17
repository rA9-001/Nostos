using Nostos.Core.Settings;
using Nostos.Core.SystemCheck;
using Nostos.Core.Watch;
using Xunit;

namespace Nostos.Core.Tests;

public sealed class HealthHistoryTests
{
    private static readonly DateTime Now = new(2026, 12, 17, 12, 0, 0, DateTimeKind.Utc);

    private static BootSample Boot(double daysAgo, double toSignIn, double? ready = null, string kind = "full", IReadOnlyList<string>? programs = null)
        => new(Now.AddDays(-daysAgo), kind, null, toSignIn, ready, programs);

    // ------------------------------------------------------------------ starts of Windows

    [Fact]
    public void A_start_read_again_from_the_log_keeps_what_the_watcher_measured()
    {
        var history = HealthHistory.Empty
            .WithBoots([Boot(1, 20, ready: 35, programs: ["Steam"])])
            .WithBoots([Boot(1, 20) with { StartUtc = Now.AddDays(-1).AddSeconds(20) }, Boot(0, 18)]);

        Assert.Equal(2, history.Boots.Count);
        Assert.Equal(35, history.Boots[0].ReadySeconds);
        Assert.Equal(["Steam"], history.Boots[0].Programs);
    }

    [Fact]
    public void The_chart_uses_the_time_to_ready_once_the_watcher_has_measured_a_few_starts()
    {
        Assert.False(StartupTrends.From([Boot(3, 20, 30), Boot(2, 22, 31), Boot(1, 21)], Now).UsesReady);

        var trend = StartupTrends.From([Boot(3, 20, 30), Boot(2, 22, 31), Boot(1, 21, 29), Boot(0.5, 900)], Now);
        Assert.True(trend.UsesReady);
        Assert.Equal([30.0, 31, 29], trend.Points.Select(p => p.Seconds));
    }

    [Fact]
    public void A_resume_from_hibernation_and_a_walk_away_from_the_sign_in_screen_are_left_out()
    {
        var trend = StartupTrends.From([Boot(3, 20), Boot(2, 25, kind: "resume"), Boot(1, 600), Boot(0.5, 22)], Now);
        Assert.Equal([20.0, 22], trend.Points.Select(p => p.Seconds));
    }

    [Fact]
    public void A_slower_week_names_what_started_with_windows_since()
    {
        var boots = new List<BootSample>();
        for (var day = 30; day > 7; day -= 3)
            boots.Add(Boot(day, 20, 25, programs: ["OneDrive", "Steam"]));
        boots.Add(Boot(3, 20, 40, programs: ["OneDrive", "Steam", "Discord"]));
        boots.Add(Boot(1, 20, 42, programs: ["OneDrive", "Steam", "Discord", "Razer Synapse"]));

        var trend = StartupTrends.From(boots, Now);
        Assert.True(trend.Slower);
        Assert.Equal(41, trend.ThisWeek);
        Assert.Equal(25, trend.Before);
        Assert.Equal(["Discord", "Razer Synapse"], trend.NewPrograms);
    }

    [Fact]
    public void A_few_seconds_either_way_is_not_a_trend()
    {
        var boots = new List<BootSample> { Boot(20, 20, 25), Boot(15, 20, 26), Boot(10, 20, 24), Boot(2, 20, 28), Boot(1, 20, 29) };
        var trend = StartupTrends.From(boots, Now);
        Assert.False(trend.Slower);
        Assert.False(trend.Faster);
    }

    // ------------------------------------------------------------------ worth a look

    [Fact]
    public void Only_old_large_installers_and_long_unplayed_large_games_are_worth_a_look()
    {
        const long mb = 1024 * 1024, gb = 1024 * mb;
        var picked = WorthALook.Pick(
        [
            new LookCandidate(LookKind.Installer, "setup.exe", @"C:\D\setup.exe", 200 * mb, Now.AddDays(-60)),
            new LookCandidate(LookKind.Installer, "fresh.exe", @"C:\D\fresh.exe", 200 * mb, Now.AddDays(-2)),
            new LookCandidate(LookKind.Installer, "tiny.msi", @"C:\D\tiny.msi", 2 * mb, Now.AddDays(-60)),
            new LookCandidate(LookKind.Installer, "notes.pdf", @"C:\D\notes.pdf", 900 * mb, Now.AddDays(-60)),
            new LookCandidate(LookKind.Game, "Old Game", @"D:\Steam\common\Old", 60 * gb, Now.AddDays(-200), "steam:1"),
            new LookCandidate(LookKind.Game, "Played Game", @"D:\Steam\common\New", 80 * gb, Now.AddDays(-5), "steam:2"),
            new LookCandidate(LookKind.Game, "Small Game", @"D:\Steam\common\S", 1 * gb, Now.AddDays(-400), "steam:3"),
        ], Now);

        Assert.Equal(["Old Game", "setup.exe"], picked.Select(p => p.Name));
    }

    [Theory]
    [InlineData("setup (1).exe", "setup.exe")]
    [InlineData("Docker Desktop Installer (12).exe", "Docker Desktop Installer.exe")]
    [InlineData("notes (draft).txt", null)]
    [InlineData("setup.exe", null)]
    public void A_numbered_copy_is_traced_to_its_original(string name, string? original)
        => Assert.Equal(original, WorthALook.OriginalOf(name));

    [Fact]
    public void Each_download_gets_the_most_certain_reason_it_can_go()
    {
        const long mb = WorthALook.Mb;
        var old = Now.AddDays(-100);
        var files = new List<DownloadFile>
        {
            new("Docker Desktop Installer.exe", @"C:\D\Docker Desktop Installer.exe", 540 * mb, old, "Docker Desktop"),
            new("Docker Desktop Installer (1).exe", @"C:\D\Docker Desktop Installer (1).exe", 540 * mb, old, "Docker Desktop"),
            new("VSCodeUserSetup-x64-1.117.0.exe", @"C:\D\VSCodeUserSetup-x64-1.117.0.exe", 150 * mb, Now.AddDays(-10), "Visual Studio Code"),
            new("LibreOffice_26.8.0_Win_x86-64.msi", @"C:\D\LibreOffice_26.8.0_Win_x86-64.msi", 357 * mb, Now.AddDays(-10)),
            new("tools.zip", @"C:\D\tools.zip", 80 * mb, Now.AddDays(-1)),
            new("clips.zip", @"C:\D\clips.zip", 80 * mb, old),
            new("OllamaSetup.exe", @"C:\D\OllamaSetup.exe", 1300 * mb, old, "Ollama"),
            new("holiday.mp4", @"C:\D\holiday.mp4", 2048 * mb, old),
            new("setup.exe", @"C:\D\setup.exe", 30 * mb, Now.AddDays(-1), "Setup"),
        };
        string[] installed = ["Docker Desktop", "Microsoft Visual Studio Code (User)", "LibreOffice 26.8.0.1", "Steam"];

        var kinds = WorthALook.FromDownloads(files, ["tools"], installed).ToDictionary(c => c.Name, c => (c.Kind, c.About));

        Assert.Equal((LookKind.Installed, "Docker Desktop"), kinds["Docker Desktop Installer.exe"]);
        Assert.Equal((LookKind.Duplicate, "Docker Desktop Installer.exe"), kinds["Docker Desktop Installer (1).exe"]);
        Assert.Equal((LookKind.Installed, "Microsoft Visual Studio Code (User)"), kinds["VSCodeUserSetup-x64-1.117.0.exe"]);
        Assert.Equal((LookKind.Installed, "LibreOffice 26.8.0.1"), kinds["LibreOffice_26.8.0_Win_x86-64.msi"]);
        Assert.Equal((LookKind.Unpacked, "tools"), kinds["tools.zip"]);
        Assert.Equal((LookKind.Installer, null), kinds["OllamaSetup.exe"]);
        Assert.Equal((LookKind.LargeDownload, null), kinds["holiday.mp4"]);
        Assert.Equal((LookKind.Installer, null), kinds["setup.exe"]);

        // An archive of one's own is not an installer: only large and months old does it count.
        Assert.Equal((LookKind.LargeDownload, null), kinds["clips.zip"]);

        // A plain "setup.exe" from yesterday is not old enough to be worth a look yet.
        var picked = WorthALook.Pick(WorthALook.FromDownloads(files, ["tools"], installed), Now).Select(c => c.Name).ToList();
        Assert.DoesNotContain("setup.exe", picked);
        Assert.Equal(7, picked.Count);
    }

    [Fact]
    public void A_copy_that_differs_from_its_original_is_not_called_a_copy()
    {
        var files = new List<DownloadFile>
        {
            new("report.pdf", @"C:\D\report.pdf", 5 * WorthALook.Mb, Now),
            new("report (1).pdf", @"C:\D\report (1).pdf", 6 * WorthALook.Mb, Now),
        };
        Assert.DoesNotContain(WorthALook.FromDownloads(files, [], []), c => c.Kind == LookKind.Duplicate);
    }

    [Fact]
    public void What_only_windows_may_remove_is_left_to_its_own_cleanup()
    {
        var old = new LookCandidate(LookKind.WindowsOld, "Windows.old", @"C:\Windows.old", 20 * WorthALook.Gb, Now);
        Assert.True(old.NeedsWindowsCleanup);
        Assert.False(old.GoesToBin);
        // An installer running as administrator unpacked it, so Explorer deletes it, asking for rights.
        Assert.False(new LookCandidate(LookKind.DriverLeftover, @"C:\NVIDIA", @"C:\NVIDIA", WorthALook.Gb, null).GoesToBin);
    }

    [Fact]
    public void Move_all_takes_only_what_is_certainly_unneeded()
    {
        LookCandidate C(LookKind kind) => new(kind, "x", @"C:\x", WorthALook.Gb, Now);
        Assert.True(C(LookKind.Duplicate).IsSure);
        Assert.True(C(LookKind.Installed).IsSure);
        Assert.True(C(LookKind.Unpacked).IsSure);
        Assert.False(C(LookKind.LargeDownload).IsSure);
        Assert.False(C(LookKind.Installer).IsSure);
        Assert.False(C(LookKind.UnusedProgram).IsSure);
    }

    [Fact]
    public void A_long_program_name_matches_the_name_prefetch_cut_short()
    {
        var name = "ThisLauncherHasAVeryLongName.exe";
        var found = WorthALook.Unused(
            [new ProgramUse("m:x", "Long", 2 * WorthALook.Gb, [name], new DateOnly(2025, 1, 1))],
            Runs((name.ToUpperInvariant()[..29], 1)));
        var ran = Assert.Single(found);
        Assert.Equal(("ran", Now.AddDays(-1)), (ran.About, ran.LastUsedUtc!.Value));
    }

    // ------------------------------------------------------------------ unused programs

    private static List<(string, DateTime)> Runs(params (string Exe, double DaysAgo)[] runs)
    {
        var list = runs.Select(r => (r.Exe, Now.AddDays(-r.DaysAgo))).ToList();
        for (var i = list.Count; i < WorthALook.MinRuns; i++)
            list.Add(($"FILLER{i}.EXE", Now.AddDays(-300)));
        return list;
    }

    [Fact]
    public void A_program_is_unused_by_its_last_run_or_by_its_absence_from_a_long_record()
    {
        ProgramUse P(string name, params string[] exes) => new("machine:" + name, name, 2 * WorthALook.Gb, exes, new DateOnly(2025, 1, 1));
        var found = WorthALook.Unused(
            [P("Blender", "blender.exe"), P("Daily Tool", "tool.exe"), P("Never Opened", "never.exe"), P("Microsoft Visual C++ 2015 Redistributable", "x.exe")],
            Runs(("BLENDER.EXE", 250), ("TOOL.EXE", 1))).ToDictionary(c => c.Name);

        Assert.Equal(("ran", Now.AddDays(-250)), (found["Blender"].About, found["Blender"].LastUsedUtc!.Value));
        Assert.Equal("before", found["Never Opened"].About);
        Assert.Equal(["Blender", "Never Opened"], WorthALook.Pick(found.Values, Now).Select(c => c.Name).Order());
        Assert.DoesNotContain("Microsoft Visual C++ 2015 Redistributable", found.Keys);
    }

    [Fact]
    public void Without_a_real_prefetch_record_no_program_is_called_unused()
        => Assert.Empty(WorthALook.Unused(
            [new ProgramUse("a", "Blender", 2 * WorthALook.Gb, ["blender.exe"], null)],
            [("OTHER.EXE", Now.AddDays(-400))]));

    // ------------------------------------------------------------------ proof

    [Fact]
    public void Switching_programs_off_is_shown_to_have_helped_when_it_measurably_did()
    {
        string[] before = ["OneDrive", "Razer Synapse", "Steam"], after = ["OneDrive", "Steam"];
        var boots = new List<BootSample>
        {
            Boot(10, 20, 31, programs: before), Boot(9, 20, 30, programs: before), Boot(8, 20, 32, programs: before),
            Boot(5, 20, 22, programs: after), Boot(4, 20, 21, programs: after), Boot(3, 20, 23, programs: after),
        };
        var proof = StartupTrends.From(boots, Now).Proof;
        Assert.NotNull(proof);
        Assert.Equal(["Razer Synapse"], proof.Removed);
        Assert.Equal((31.0, 22.0), (proof.Before, proof.After));

        boots[3] = boots[3] with { ReadySeconds = 30 };
        boots[4] = boots[4] with { ReadySeconds = 31 };
        boots[5] = boots[5] with { ReadySeconds = 29 };
        Assert.Null(StartupTrends.From(boots, Now).Proof);
    }

    // ------------------------------------------------------------------ weekly checkup

    [Fact]
    public void The_weekly_checkup_replaces_its_last_finding_and_alerts_only_when_it_is_a_lot()
    {
        var rules = new WatchRules([], Now);
        rules.ObserveCheckup(Now, 4, 3);
        Assert.Empty(rules.Problems);

        rules.ObserveCheckup(Now, 8, 4);
        var small = Assert.Single(rules.Problems);
        Assert.Equal(["12", "8", "4"], small.Args);
        Assert.Empty(WatchAlerts.Due(rules.Problems, [], Now, new AlertMemory()));

        rules.ObserveCheckup(Now.AddDays(7), 15, 10);
        var big = Assert.Single(new WatchRules(rules.Problems, Now.AddDays(7)).Problems);
        Assert.True(big.IsOpen);
        Assert.Single(WatchAlerts.Due([big], [], Now.AddDays(7), new AlertMemory()));
    }

    // ------------------------------------------------------------------ settings file

    [Fact]
    public void Settings_survive_the_trip_through_the_zip()
    {
        var folder = Directory.CreateTempSubdirectory("nostos-transfer").FullName;
        try
        {
            var bundle = new SettingsBundle(1, Now, "0.7.0", ["power.ultimate", "privacy.ads"], ["Razer Synapse"], ["Discord"],
                new WatchSettings(Alerts: true, Fixes: FixLevel.Deeper, SwitchDns: false, CleanWeekly: true));
            var path = SettingsTransfer.FileFor(folder, new DateTime(2026, 12, 17));
            Assert.EndsWith("Nostos settings 2026-12-17.zip", path);
            SettingsTransfer.Write(path, bundle, "note");
            Assert.EndsWith("Nostos settings 2026-12-17 (2).zip", SettingsTransfer.FileFor(folder, new DateTime(2026, 12, 17)));

            var back = SettingsTransfer.Read(path)!;
            Assert.Equal(bundle.Tweaks, back.Tweaks);
            Assert.Equal(bundle.StartupOff, back.StartupOff);
            Assert.Equal(bundle.StartLater, back.StartLater);
            Assert.Equal(bundle.Watch, back.Watch);

            File.WriteAllText(Path.Combine(folder, "other.zip"), "not a zip");
            Assert.Null(SettingsTransfer.Read(Path.Combine(folder, "other.zip")));
        }
        finally
        {
            Directory.Delete(folder, recursive: true);
        }
    }
}
