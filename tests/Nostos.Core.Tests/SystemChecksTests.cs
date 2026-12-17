using Nostos.Core.Localization;
using Nostos.Core.SystemCheck;
using Xunit;

namespace Nostos.Core.Tests;

/// <summary>
/// The System check's rules, against machines that do not exist.
///
/// Each rule is a claim about somebody's PC -- "your memory is below its rated speed", "your
/// monitor is in the wrong port" -- and a wrong claim sends somebody into their BIOS or under
/// their desk for nothing. So the rules are held here case by case, including the cases where
/// the honest answer is "fine" or "cannot tell".
/// </summary>
public sealed class SystemChecksTests : IDisposable
{
    public void Dispose() => Strings.Language = Language.English;

    private static readonly DateOnly Today = new(2026, 12, 11);
    private const long Gb = 1024L * 1024 * 1024;

    private const string Nvidia = @"PCI\VEN_10DE&DEV_2484&SUBSYS_146B10DE&REV_A1";
    private const string IntelIgpu = @"PCI\VEN_8086&DEV_4680&SUBSYS_7D251462&REV_0C";

    private static MemoryModule Stick(string locator = "ChannelA-DIMM1", long size = 16 * Gb, int speed = 3200,
        int configured = 3200, int kind = 0x1A, string? part = null)
        => new(locator, size, speed, configured, kind, "04EF", part);

    private static MemoryFacts Memory(params MemoryModule[] modules)
        => new(modules, modules.Sum(m => m.SizeBytes), HasPagingFile: true);

    private static DisplayFacts Screen(int current = 144, int max = 144, bool primary = true,
        string adapter = "NVIDIA GeForce RTX 3070", string id = Nvidia, string name = @"\\.\DISPLAY1")
        => new(name, adapter, id, primary, 2560, 1440, current, max);

    private static GpuFacts Card(string name = "NVIDIA GeForce RTX 3070", string id = Nvidia + @"\4&1", int width = 16,
        int maxWidth = 16, int speed = 4, int maxSpeed = 4, DateOnly? driver = null)
        => new(name, id, width, maxWidth, speed, maxSpeed, driver ?? new DateOnly(2026, 8, 20), "32.0.16.1656");

    private static readonly PowerFacts Desktop = new(new Guid("381b4222-f694-41f0-9685-ff5bb260df2e"), "Balanced", false, false);

    private static DriveFacts Drive(string root = @"C:\", bool? hdd = false, long free = 200 * Gb, long total = 1000 * Gb, bool system = true)
        => new(root, hdd, total, free, system);

    private static readonly WindowsFacts Defaults = new(true, false, true, false, 26200);

    /// <summary>A well set-up gaming PC: every check comes out fine.</summary>
    private static SystemFacts Healthy() => new(
        Memory: Memory(Stick(), Stick("ChannelB-DIMM1")),
        Displays: [Screen()],
        Gpus: [Card()],
        Power: Desktop,
        Drives: [Drive()],
        Libraries: [new GameLibrary("Steam", @"C:\Program Files (x86)\Steam", 4)],
        Windows: Defaults,
        DriveHealth: [Nvme()],
        Batteries: [new BatteryHealth("Laptop battery", 57_000, 54_000, 120)],
        Backup: new BackupFacts(["Desktop", "Documents", "Pictures"], false, null, []),
        History: Kept([Nvme()], [Nvme()], [new BatteryHealth("Laptop battery", 57_000, 54_000, 100)], [new BatteryHealth("Laptop battery", 57_000, 54_000, 120)]));

    /// <summary>Readings kept <paramref name="days"/> ago and today, as the history holds them.</summary>
    private static HealthHistory Kept(
        IEnumerable<DriveHealth> then, IEnumerable<DriveHealth> now,
        IEnumerable<BatteryHealth>? batteriesThen = null, IEnumerable<BatteryHealth>? batteriesNow = null, int days = 60)
        => HealthHistory.Empty
            .WithDrives(Today.AddDays(-days), then).WithDrives(Today, now)
            .WithBatteries(Today.AddDays(-days), batteriesThen ?? []).WithBatteries(Today, batteriesNow ?? []);

    private static DriveHealth Nvme(int used = 3, int temperature = 38, int warning = 0, int spare = 100, long errors = 0)
        => new("Samsung SSD 990 PRO 2TB", "C:", IsNvme: true, IsSsd: true, IsUsb: false, Readable: true,
            CriticalWarning: warning, TemperatureC: temperature, AvailableSparePercent: spare, SpareThresholdPercent: 10,
            LifeUsedPercent: used, PowerOnHours: 2460, MediaErrors: errors);

    private static DriveHealth Sata(bool ssd = false, bool failing = false, long reallocated = 0, long pending = 0, int temperature = 34)
        => new(ssd ? "Crucial MX500" : "TOSHIBA HDWD110", "D:", IsNvme: false, IsSsd: ssd, IsUsb: false, Readable: true,
            FailurePredicted: failing, TemperatureC: temperature, PowerOnHours: 24017, MediaErrors: 0,
            Reallocated: reallocated, Pending: pending);

    private static CheckResult Only(SystemFacts facts, string id)
        => Assert.Single(SystemChecks.Evaluate(facts, Today), r => r.Id == id);

    [Fact]
    public void A_well_set_up_pc_has_nothing_to_fix()
    {
        var results = SystemChecks.Evaluate(Healthy(), Today);

        Assert.All(results, r => Assert.Equal(CheckStatus.Good, r.Status));
        // The wear rows appear only once their trend has something to say.
        Assert.Equal(
            SystemChecks.Ids.Except(["storage.wear", "battery.wear"]).OrderBy(i => i, StringComparer.Ordinal),
            results.Select(r => r.Id).Distinct().OrderBy(i => i, StringComparer.Ordinal));
    }

    [Fact]
    public void Problems_are_listed_first_then_what_to_consider_then_what_is_fine()
    {
        var facts = Healthy() with
        {
            Memory = Memory(Stick(configured: 2933, speed: 2933, part: "TEAMGROUP-UD4-3200"), Stick("B", configured: 2933, speed: 2933)),
            Windows = Defaults with { HardwareSchedulingOn = false },
        };

        var statuses = SystemChecks.Evaluate(facts, Today).Select(r => r.Status).ToList();

        Assert.Equal(statuses.OrderBy(s => s), statuses);
        Assert.Equal(CheckStatus.Problem, statuses[0]);
    }

    // ------------------------------------------------------------------ display

    [Fact]
    public void A_monitor_below_its_fastest_rate_is_a_problem_with_both_numbers()
    {
        var result = Only(Healthy() with { Displays = [Screen(current: 60, max: 165)] }, "display.refresh");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Equal("low", result.Outcome);
        Assert.Equal(60, result.Args[0]);
        Assert.Equal(165, result.Args[1]);
        Assert.Equal(CheckActionKind.OpenSettings, result.Action?.Kind);
    }

    [Fact]
    public void Fifty_nine_and_sixty_hertz_are_the_same_rate()
    {
        Assert.Equal(CheckStatus.Good, Only(Healthy() with { Displays = [Screen(current: 59, max: 60)] }, "display.refresh").Status);
    }

    [Fact]
    public void Each_display_is_checked_and_named_when_there_are_several()
    {
        var facts = Healthy() with
        {
            Displays = [Screen(), Screen(current: 60, max: 144, primary: false, name: @"\\.\DISPLAY2")],
        };

        var rows = SystemChecks.Evaluate(facts, Today).Where(r => r.Id == "display.refresh").ToList();

        Assert.Equal(2, rows.Count);
        var slow = Assert.Single(rows, r => r.Status == CheckStatus.Problem);
        Assert.Equal("low.n", slow.Outcome);
        Assert.Equal("2", slow.Args[3]);
    }

    [Fact]
    public void A_desktop_monitor_on_the_processors_graphics_beside_a_card_is_a_problem()
    {
        var facts = Healthy() with
        {
            Displays = [Screen(adapter: "Intel(R) UHD Graphics 770", id: IntelIgpu)],
            Gpus = [Card(), Card("Intel(R) UHD Graphics 770", IntelIgpu + @"\3&1")],
        };

        var result = Only(facts, "display.adapter");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Equal("integrated", result.Outcome);
        Assert.Equal("NVIDIA GeForce RTX 3070", result.Args[1]);
    }

    [Fact]
    public void A_laptop_driving_its_screen_from_the_processors_graphics_is_working_as_designed()
    {
        var facts = Healthy() with
        {
            Displays = [Screen(adapter: "Intel(R) Iris(R) Xe Graphics", id: IntelIgpu)],
            Gpus = [Card("NVIDIA GeForce RTX 4060 Laptop GPU"), Card("Intel(R) Iris(R) Xe Graphics", IntelIgpu + @"\3&1")],
            Power = Desktop with { HasBattery = true },
        };

        Assert.Equal(CheckStatus.Good, Only(facts, "display.adapter").Status);
    }

    [Fact]
    public void No_graphics_driver_at_all_is_a_problem_with_the_makers_download()
    {
        var facts = Healthy() with { Gpus = [Card("Microsoft Basic Display Adapter")] };

        var result = Only(facts, "display.adapter");

        Assert.Equal("basic", result.Outcome);
        Assert.Equal(CheckActionKind.OpenWeb, result.Action?.Kind);
        Assert.StartsWith("https://www.nvidia.com/", result.Action!.Target, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData("NVIDIA GeForce RTX 3070", @"PCI\VEN_10DE&DEV_2484", true, false)]
    [InlineData("AMD Radeon RX 7800 XT", @"PCI\VEN_1002&DEV_747E", true, false)]
    [InlineData("AMD Radeon(TM) Graphics", @"PCI\VEN_1002&DEV_164E", false, true)]
    [InlineData("AMD Radeon Vega 8 Graphics", @"PCI\VEN_1002&DEV_15D8", false, true)]
    [InlineData("Intel(R) UHD Graphics 770", @"PCI\VEN_8086&DEV_4680", false, true)]
    [InlineData("Intel(R) Arc(TM) A770 Graphics", @"PCI\VEN_8086&DEV_56A0", true, false)]
    [InlineData("Intel(R) Arc(TM) Graphics", @"PCI\VEN_8086&DEV_7D55", false, true)]
    [InlineData("Microsoft Basic Display Adapter", @"PCI\VEN_10DE&DEV_2484", false, false)]
    public void A_graphics_card_is_told_from_the_processors_own_graphics(string name, string id, bool card, bool integrated)
    {
        Assert.Equal(card, SystemChecks.IsDiscrete(name, id));
        Assert.Equal(integrated, SystemChecks.IsIntegrated(name, id));
    }

    // ------------------------------------------------------------------ memory

    [Fact]
    public void One_memory_stick_on_a_desktop_is_single_channel()
    {
        var result = Only(Healthy() with { Memory = Memory(Stick()) }, "memory.channels");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Equal("single", result.Outcome);
        Assert.Equal(16, result.Args[0]);
    }

    [Fact]
    public void Soldered_lpddr_is_never_called_single_channel()
    {
        var facts = Healthy() with { Memory = Memory(Stick(kind: 0x23, size: 32 * Gb, speed: 7500, configured: 7500)) };

        var result = Only(facts, "memory.channels");

        Assert.Equal(CheckStatus.Good, result.Status);
        Assert.Equal("soldered", result.Outcome);
    }

    [Fact]
    public void Memory_slower_than_its_part_number_says_is_a_problem()
    {
        // This PC, as read while writing the check: TEAMGROUP DDR4-3200 running at 2933.
        var facts = Healthy() with
        {
            Memory = Memory(
                Stick(speed: 2933, configured: 2933, part: "TEAMGROUP-UD4-3200"),
                Stick("ChannelB-DIMM1", speed: 2933, configured: 2933, part: "TEAMGROUP-UD4-3200")),
        };

        var result = Only(facts, "memory.speed");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Equal("below", result.Outcome);
        Assert.Equal(new object[] { 2933, 3200, "DDR4" }, result.Args);
    }

    [Fact]
    public void Memory_at_the_firmwares_reported_speed_but_slower_than_configured_is_a_problem_too()
    {
        // Some boards report the profile's speed in the Speed field and the running speed in
        // Configured; that difference is the same finding with no part number needed.
        var facts = Healthy() with { Memory = Memory(Stick(speed: 3600, configured: 2133), Stick("B", speed: 3600, configured: 2133)) };

        Assert.Equal("below", Only(facts, "memory.speed").Outcome);
    }

    [Fact]
    public void Memory_at_standard_speed_with_no_rating_to_compare_is_a_suggestion_not_an_accusation()
    {
        var facts = Healthy() with { Memory = Memory(Stick(speed: 2666, configured: 2666, part: "M378A1K43CB2-CTD"), Stick("B", speed: 2666, configured: 2666)) };

        var result = Only(facts, "memory.speed");

        Assert.Equal(CheckStatus.Consider, result.Status);
        Assert.Equal("standard", result.Outcome);
    }

    [Fact]
    public void Memory_at_its_rated_speed_is_fine()
    {
        var facts = Healthy() with { Memory = Memory(Stick(speed: 6000, configured: 6000, kind: 0x22, part: "F5-6000J3038F16G"), Stick("B", speed: 6000, configured: 6000, kind: 0x22)) };

        var result = Only(facts, "memory.speed");

        Assert.Equal(CheckStatus.Good, result.Status);
        Assert.Equal("DDR5", result.Args[1]);
    }

    [Theory]
    [InlineData("TEAMGROUP-UD4-3200", 3200)]
    [InlineData("F4-3600C16-8GVKC", 3600)]
    [InlineData("CMK16GX4M2B3200C16", 3200)]
    [InlineData("F5-6000J3038F16G", 6000)]
    [InlineData("M378A1K43CB2-CTD", null)]
    [InlineData("KF432C16BB/8", null)]
    [InlineData("9905734-1234", null)]
    [InlineData(null, null)]
    public void A_rated_speed_is_only_read_from_a_part_number_when_it_is_one(string? part, int? expected)
    {
        Assert.Equal(expected, SystemChecks.RatedSpeedFromPartNumber(part));
    }

    [Theory]
    [InlineData(4, CheckStatus.Problem)]
    [InlineData(8, CheckStatus.Consider)]
    [InlineData(16, CheckStatus.Good)]
    [InlineData(64, CheckStatus.Good)]
    public void Installed_memory_is_judged_against_what_games_ask_for(int gigabytes, CheckStatus expected)
    {
        var facts = Healthy() with { Memory = Memory(Stick(size: gigabytes * Gb / 2), Stick("B", size: gigabytes * Gb / 2)) };

        Assert.Equal(expected, Only(facts, "memory.amount").Status);
    }

    [Fact]
    public void No_paging_file_is_a_problem()
    {
        var facts = Healthy() with { Memory = Healthy().Memory! with { HasPagingFile = false } };

        var result = Only(facts, "windows.pagefile");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Contains(result.Action!.Target, SystemChecks.AllowedSettings);
    }

    // ------------------------------------------------------------------ graphics card

    [Fact]
    public void A_card_on_fewer_lanes_than_it_has_is_a_problem()
    {
        var result = Only(Healthy() with { Gpus = [Card(width: 4)] }, "gpu.link");

        Assert.Equal(CheckStatus.Problem, result.Status);
        Assert.Equal("narrow", result.Outcome);
    }

    [Fact]
    public void A_lower_generation_at_idle_is_reported_but_not_judged()
    {
        // Cards drop to a lower PCIe generation when idle, and the reading is taken at idle.
        var result = Only(Healthy() with { Gpus = [Card(speed: 1, maxSpeed: 4)] }, "gpu.link");

        Assert.Equal(CheckStatus.Good, result.Status);
        Assert.Equal("idle", result.Outcome);
        Assert.Equal("1.0", result.Args[2]);
    }

    [Fact]
    public void A_driver_over_a_year_old_is_a_suggestion_with_the_download()
    {
        var result = Only(Healthy() with { Gpus = [Card(driver: new DateOnly(2025, 6, 1))] }, "gpu.driver");

        Assert.Equal(CheckStatus.Consider, result.Status);
        Assert.Equal(18, result.Args[3]);
        Assert.Equal(CheckActionKind.OpenWeb, result.Action?.Kind);
    }

    // ------------------------------------------------------------------ power and storage

    [Fact]
    public void Power_saver_is_a_problem_and_battery_a_suggestion()
    {
        var saver = Desktop with { ActiveScheme = new Guid("a1841308-3541-4fab-bc81-f71556f20b4a"), SchemeName = "Power saver" };
        Assert.Equal(CheckStatus.Problem, Only(Healthy() with { Power = saver }, "power.plan").Status);

        var battery = Desktop with { HasBattery = true, OnBattery = true };
        Assert.Equal(CheckStatus.Consider, Only(Healthy() with { Power = battery }, "power.plan").Status);
    }

    [Theory]
    [InlineData(10, 1000, CheckStatus.Problem)]
    [InlineData(40, 1000, CheckStatus.Consider)]
    [InlineData(84, 1000, CheckStatus.Good)]      // 9% of a large drive is plenty
    [InlineData(400, 4000, CheckStatus.Good)]
    public void Free_space_is_judged_in_gigabytes_not_percent(int free, int total, CheckStatus expected)
    {
        var facts = Healthy() with { Drives = [Drive(free: free * Gb, total: total * Gb)] };

        Assert.Equal(expected, Only(facts, "storage.free").Status);
    }

    [Fact]
    public void A_game_library_on_a_hard_disk_is_named()
    {
        var facts = Healthy() with
        {
            Drives = [Drive(), Drive(@"D:\", hdd: true, system: false)],
            Libraries = [new GameLibrary("Steam", @"C:\Program Files (x86)\Steam", 2), new GameLibrary("Steam", @"D:\SteamLibrary", 9)],
        };

        var result = Only(facts, "storage.games");

        Assert.Equal(CheckStatus.Consider, result.Status);
        Assert.Contains(@"D:\SteamLibrary", (string)result.Args[0], StringComparison.Ordinal);
        Assert.DoesNotContain(@"C:\", (string)result.Args[0], StringComparison.Ordinal);
    }

    [Fact]
    public void No_game_libraries_means_no_row_rather_than_a_claim()
    {
        var results = SystemChecks.Evaluate(Healthy() with { Libraries = [] }, Today);

        Assert.DoesNotContain(results, r => r.Id == "storage.games");
    }

    // ------------------------------------------------------------------ Windows settings

    [Fact]
    public void A_setting_the_catalog_has_points_at_the_tweak_rather_than_changing_it()
    {
        var facts = Healthy() with { Windows = new WindowsFacts(false, true, false, false, 26200) };
        var results = SystemChecks.Evaluate(facts, Today);

        Assert.Equal("shell.game-mode", results.Single(r => r.Id == "windows.gamemode").Action?.Target);
        Assert.Equal("gamedvr.user-capture-off", results.Single(r => r.Id == "windows.recording").Action?.Target);
        Assert.Equal("graphics.hags", results.Single(r => r.Id == "windows.hags").Action?.Target);
        Assert.All(results.Where(r => r.Action?.Kind == CheckActionKind.ShowTweak), r => Assert.Equal(CheckStatus.Consider, r.Status));
    }

    [Fact]
    public void A_section_that_could_not_be_read_says_so_rather_than_passing()
    {
        var results = SystemChecks.Evaluate(new SystemFacts(), Today);

        Assert.NotEmpty(results);
        Assert.All(results, r => Assert.Equal(CheckStatus.Unknown, r.Status));
        Assert.All(results, r => Assert.Equal("check.unreadable", r.FindingKey));
    }

    // ------------------------------------------------------------------ every sentence

    /// <summary>Machines that between them produce every outcome every check has.</summary>
    private static IEnumerable<SystemFacts> EveryOutcome()
    {
        yield return Healthy();
        yield return new SystemFacts();
        yield return Healthy() with
        {
            Displays = [Screen(current: 60, max: 144)],
            Memory = new MemoryFacts([Stick(speed: 2933, configured: 2933, part: "F4-3600C16-8GVKC", size: 4 * Gb)], 4 * Gb, false),
            Gpus = [Card(width: 8, driver: new DateOnly(2024, 1, 1))],
            Power = Desktop with { ActiveScheme = new Guid("a1841308-3541-4fab-bc81-f71556f20b4a") },
            Drives = [Drive(free: 10 * Gb), Drive(@"D:\", hdd: true, system: false)],
            Libraries = [new GameLibrary("Steam", @"D:\SteamLibrary", 3)],
            Windows = new WindowsFacts(false, true, false, true, 26200),
        };
        yield return Healthy() with
        {
            Displays = [Screen(), Screen(current: 60, max: 144, primary: false, name: @"\\.\DISPLAY2")],
            Memory = Memory(Stick(speed: 2666, configured: 2666, size: 4 * Gb), Stick("B", speed: 2666, configured: 2666, size: 4 * Gb)),
            Gpus = [Card(speed: 3, maxSpeed: 4)],
            Power = Desktop with { HasBattery = true, OnBattery = true },
            Drives = [Drive(free: 40 * Gb)],
            Windows = Defaults with { HardwareSchedulingOn = null },
        };
        yield return Healthy() with
        {
            Displays = [Screen(adapter: "Intel(R) UHD Graphics 770", id: IntelIgpu)],
            Gpus = [Card(), Card("Intel(R) UHD Graphics 770", IntelIgpu + @"\3&1")],
            Memory = Memory(Stick(kind: 0x23, speed: 7500, configured: 7500)),
        };
        yield return Healthy() with { Gpus = [Card("Microsoft Basic Display Adapter")] };
        yield return Healthy() with
        {
            DriveHealth =
            [
                Sata(), Sata(failing: true), Sata(pending: 8), Sata(reallocated: 12), Sata(temperature: 61),
                Nvme(warning: 4), Nvme(spare: 5), Nvme(used: 104), Nvme(used: 85), Nvme(errors: 3), Nvme(temperature: 78),
                new DriveHealth("USB SanDisk", "E:", false, null, IsUsb: true, Readable: false),
            ],
            Batteries = [new BatteryHealth(null, 50_000, 35_000, 600), new BatteryHealth("Old battery", 50_000, 20_000, null)],
        };
    }

    // ------------------------------------------------------------------ drive and battery health

    [Fact]
    public void Each_drive_gets_its_own_row_and_the_worst_sign_decides_it()
    {
        var results = SystemChecks.DriveHealthChecks(
            [Nvme(), Sata(failing: true, reallocated: 3), Nvme(used: 85, temperature: 80), Sata(temperature: 61)]).ToList();

        Assert.Equal(["ok", "failing", "worn", "hot"], results.Select(r => r.Outcome));
        Assert.Equal([CheckStatus.Good, CheckStatus.Problem, CheckStatus.Consider, CheckStatus.Consider], results.Select(r => r.Status));
        Assert.Equal("Samsung SSD 990 PRO 2TB (C:)", results[0].Args[0]);
    }

    [Fact]
    public void A_hard_disk_runs_hotter_than_an_ssd_is_allowed_to_before_it_is_mentioned()
    {
        Assert.Equal("hot", SystemChecks.DriveHealthChecks([Sata(temperature: 56)]).Single().Outcome);
        Assert.Equal("ok", SystemChecks.DriveHealthChecks([Nvme(temperature: 56)]).Single().Outcome);
    }

    [Fact]
    public void A_desktop_without_a_battery_has_no_battery_row()
        => Assert.Empty(SystemChecks.BatteryChecks([]));

    [Theory]
    [InlineData(54_000, "ok", 95)]
    [InlineData(35_000, "worn", 61)]
    [InlineData(20_000, "poor", 35)]
    public void A_battery_is_judged_against_itself_when_new(long full, string outcome, int percent)
    {
        var result = SystemChecks.BatteryChecks([new BatteryHealth("B", 57_000, full, null)]).Single();
        Assert.Equal(outcome, result.Outcome);
        Assert.Equal(percent, result.Args[1]);
    }

    private static IEnumerable<SystemFacts> WearOutcomes()
    {
        SystemFacts Drives(DriveHealth then, DriveHealth now) => Healthy() with { DriveHealth = [now], History = Kept([then], [now]) };

        yield return Drives(Nvme(), Nvme(errors: 3));
        yield return Drives(Sata(), Sata(reallocated: 12));
        yield return Drives(Nvme(used: 3), Nvme(used: 60));
        yield return Drives(Nvme(used: 3), Nvme(used: 4));
        yield return Drives(Sata(), Sata());
        yield return Healthy() with { History = Kept([], [Nvme()], [], [new BatteryHealth("Laptop battery", 57_000, 54_000, 120)]) };

        SystemFacts Battery(long then, long now) => Healthy() with
        {
            Batteries = [new BatteryHealth("B", 57_000, now, null)],
            History = Kept([Nvme()], [Nvme()], [new BatteryHealth("B", 57_000, then, null)], [new BatteryHealth("B", 57_000, now, null)]),
        };

        yield return Battery(56_000, 50_000);
        yield return Battery(56_000, 55_400);

        foreach (var backup in Backups())
            yield return Healthy() with { Backup = backup };
    }

    private static readonly DateTime Noon = Today.ToDateTime(new TimeOnly(12, 0), DateTimeKind.Utc);

    private static IEnumerable<BackupFacts> Backups() =>
    [
        new([], true, Noon.AddDays(-2), []),
        new([], false, null, ["Macrium Reflect Free"]),
        new(["Desktop"], false, null, []),
        new([], true, Noon.AddDays(-40), []),
        new([], false, null, []),
    ];

    [Fact]
    public void A_backup_is_judged_by_whether_it_covers_the_files_and_still_runs()
    {
        Assert.Equal("onedrive", SystemChecks.Backup(Healthy().Backup, Today).Outcome);
        var results = Backups().Select(b => SystemChecks.Backup(b, Today)).ToList();
        Assert.Equal(["filehistory", "app", "partial", "stale", "none"], results.Select(r => r.Outcome));
        Assert.Equal([CheckStatus.Good, CheckStatus.Good, CheckStatus.Consider, CheckStatus.Consider, CheckStatus.Problem],
            results.Select(r => r.Status));
        Assert.Equal("Documents, Pictures", results[2].Args[0]);
    }

    [Fact]
    public void A_drive_is_judged_by_which_way_it_is_going()
    {
        // Nothing to say -- no change, or not a month of readings yet -- is no row at all.
        var outcomes = WearOutcomes().Take(6)
            .Select(f => SystemChecks.Evaluate(f, Today).Where(r => r.Id == "storage.wear").Select(r => r.Outcome).SingleOrDefault())
            .ToList();
        Assert.Equal(["damage", "reallocating", "fast", "rate", null, null], outcomes);
    }

    [Fact]
    public void Wear_is_turned_into_years_left_only_once_there_is_a_month_of_it()
    {
        var row = SystemChecks.DriveWearChecks([Nvme(used: 4)], Kept([Nvme(used: 3)], [Nvme(used: 4)])).Single();
        Assert.Equal("rate", row.Outcome);
        Assert.Equal("16", row.Args[5]);

        Assert.Empty(SystemChecks.DriveWearChecks([Nvme(used: 4)], Kept([Nvme(used: 3)], [Nvme(used: 4)], days: 10)));
    }

    [Fact]
    public void A_battery_losing_capacity_fast_is_told_apart_from_ordinary_ageing()
    {
        var outcomes = WearOutcomes().Skip(6).Take(2)
            .Select(f => SystemChecks.Evaluate(f, Today).Single(r => r.Id == "battery.wear").Outcome)
            .ToList();
        Assert.Equal(["fast", "normal"], outcomes);
        Assert.DoesNotContain(SystemChecks.Evaluate(Healthy(), Today), r => r.Id == "battery.wear");
    }

    [Fact]
    public void Only_damage_that_grows_counts_as_a_drive_getting_worse()
    {
        var day = Today;
        DriveSample S(DriveHealth d) => DriveSample.Of(d, day);
        Assert.Null(HealthTrends.Worse(S(Nvme(used: 3)), S(Nvme(used: 9, temperature: 80))));
        Assert.Equal("failing", HealthTrends.Worse(S(Sata()), S(Sata(failing: true))));
        Assert.Equal("damage", HealthTrends.Worse(S(Sata(pending: 1)), S(Sata(pending: 4))));
        Assert.Equal("spare", HealthTrends.Worse(S(Nvme(spare: 50)), S(Nvme(spare: 5))));
        Assert.Equal("reallocated", HealthTrends.Worse(S(Sata(reallocated: 2)), S(Sata(reallocated: 3))));
        Assert.Null(HealthTrends.Worse(S(Sata(reallocated: 3)), S(Sata(reallocated: 3))));
    }

    [Fact]
    public void The_history_keeps_one_reading_a_day_and_drops_what_is_over_a_year_old()
    {
        var history = HealthHistory.Empty
            .WithDrives(Today.AddDays(-500), [Nvme(used: 1)])
            .WithDrives(Today, [Nvme(used: 2)])
            .WithDrives(Today, [Nvme(used: 3)]);
        Assert.Equal(3, Assert.Single(history.Drives).LifeUsed);
    }

    private static List<CheckResult> AllOutcomes()
        => EveryOutcome().Concat(WearOutcomes()).SelectMany(f => SystemChecks.Evaluate(f, Today)).ToList();

    [Fact]
    public void The_machines_above_reach_every_outcome_the_string_table_has()
    {
        var reached = AllOutcomes().Select(r => r.FindingKey).ToHashSet(StringComparer.Ordinal);
        var written = Strings.Keys(Language.English)
            .Where(k => k.StartsWith("check.", StringComparison.Ordinal))
            .Where(k => SystemChecks.Ids.Any(id => k.StartsWith($"check.{id}.", StringComparison.Ordinal)))
            .Where(k => !k.EndsWith(".title", StringComparison.Ordinal) && !k.EndsWith(".why", StringComparison.Ordinal)
                        && !k.EndsWith(".fix", StringComparison.Ordinal))
            .ToList();

        Assert.All(written, key => Assert.Contains(key, reached));
    }

    [Theory]
    [InlineData(Language.English)]
    [InlineData(Language.German)]
    public void Every_outcome_reads_as_a_finished_sentence_in_both_languages(Language language)
    {
        // The bug this exists for: a sentence expecting its numbers in different positions from
        // the ones the rule passed, which Format answers by showing "{0} Hz at {2}" to the reader.
        Strings.Language = language;

        foreach (var result in AllOutcomes())
        {
            foreach (var key in new[] { result.TitleKey, result.WhyKey, result.FindingKey })
            {
                var text = Strings.Format(key, [.. result.Args]);
                Assert.NotEqual(key, text);
                Assert.DoesNotContain("{", text, StringComparison.Ordinal);
            }

            if (Strings.GetOr(result.FixKey, "") is { Length: > 0 })
                Assert.DoesNotContain("{", Strings.Format(result.FixKey, [.. result.Args]), StringComparison.Ordinal);
        }
    }

    [Fact]
    public void Everything_marked_for_fixing_says_how()
    {
        Assert.All(
            AllOutcomes().Where(r => r.Status is CheckStatus.Problem or CheckStatus.Consider),
            r => Assert.NotEqual("", Strings.GetOr(r.FixKey, "")));
    }

    [Fact]
    public void Every_button_a_check_can_show_is_one_the_page_will_open()
    {
        foreach (var action in AllOutcomes().Select(r => r.Action).OfType<CheckAction>())
        {
            Assert.NotEqual(action.LabelKey, Strings.Get(action.LabelKey));

            switch (action.Kind)
            {
                case CheckActionKind.OpenSettings:
                    Assert.Contains(action.Target, SystemChecks.AllowedSettings);
                    break;
                case CheckActionKind.OpenWeb:
                    Assert.StartsWith("https://", action.Target, StringComparison.Ordinal);
                    break;
            }
        }
    }
}
