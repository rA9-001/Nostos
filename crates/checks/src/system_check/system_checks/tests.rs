use nostos_core::Timestamp;

use super::*;
use crate::system_check::health_history::worse;
use crate::test::*;

const NVIDIA: &str = r"PCI\VEN_10DE&DEV_2484&SUBSYS_146B10DE&REV_A1";
const INTEL_IGPU: &str = r"PCI\VEN_8086&DEV_4680&SUBSYS_7D251462&REV_0C";
const DDR5: i32 = 0x22;
const LPDDR5: i32 = 0x23;

fn today() -> DateOnly {
    DateOnly::new(2026, 12, 11)
}

fn stick(speed: i32, configured: i32) -> MemoryModule {
    MemoryModule {
        locator: "ChannelA-DIMM1".into(),
        size_bytes: 16 * GIGABYTE,
        speed_mts: speed,
        configured_mts: configured,
        kind: 0x1A,
        manufacturer: Some("04EF".into()),
        part_number: None,
    }
}

fn labelled(speed: i32, part: &str) -> MemoryModule {
    MemoryModule { part_number: Some(part.into()), ..stick(speed, speed) }
}

fn memory(modules: Vec<MemoryModule>) -> Option<MemoryFacts> {
    let total_physical_bytes = modules.iter().map(|m| m.size_bytes).sum();
    Some(MemoryFacts { modules, total_physical_bytes, has_paging_file: Some(true) })
}

fn screen(current_hz: i32, max_hz: i32) -> DisplayFacts {
    DisplayFacts {
        name: r"\\.\DISPLAY1".into(),
        adapter_name: "NVIDIA GeForce RTX 3070".into(),
        adapter_device_id: NVIDIA.into(),
        is_primary: true,
        width: 2560,
        height: 1440,
        current_hz,
        max_hz,
    }
}

fn second_screen() -> DisplayFacts {
    DisplayFacts { name: r"\\.\DISPLAY2".into(), is_primary: false, ..screen(60, 144) }
}

fn screen_on(adapter: &str) -> DisplayFacts {
    DisplayFacts { adapter_name: adapter.into(), adapter_device_id: INTEL_IGPU.into(), ..screen(144, 144) }
}

fn card() -> GpuFacts {
    GpuFacts {
        name: "NVIDIA GeForce RTX 3070".into(),
        instance_id: format!(r"{NVIDIA}\4&1"),
        link_width: Some(16),
        max_link_width: Some(16),
        link_speed: Some(4),
        max_link_speed: Some(4),
        driver_date: Some(DateOnly::new(2026, 8, 20)),
        driver_version: Some("32.0.16.1656".into()),
    }
}

fn intel_graphics(name: &str) -> GpuFacts {
    GpuFacts { name: name.into(), instance_id: format!(r"{INTEL_IGPU}\3&1"), ..card() }
}

fn desktop() -> PowerFacts {
    PowerFacts {
        active_scheme: 0x381b4222_f694_41f0_9685_ff5bb260df2e,
        scheme_name: "Balanced".into(),
        has_battery: false,
        on_battery: false,
    }
}

fn drive(free: i64, total: i64) -> DriveFacts {
    DriveFacts {
        root: r"C:\".into(),
        is_hard_disk: Some(false),
        total_bytes: total * GIGABYTE,
        free_bytes: free * GIGABYTE,
        is_system: true,
    }
}

fn hard_disk() -> DriveFacts {
    DriveFacts { root: r"D:\".into(), is_hard_disk: Some(true), is_system: false, ..drive(200, 1000) }
}

fn library(path: &str, games: i32) -> GameLibrary {
    GameLibrary { launcher: "Steam".into(), path: path.into(), games }
}

fn windows(game_mode: bool, recording: bool, scheduling: Option<bool>) -> Option<WindowsFacts> {
    Some(WindowsFacts {
        game_mode_on: Some(game_mode),
        background_recording_on: Some(recording),
        hardware_scheduling_on: scheduling,
        memory_integrity_on: Some(false),
        build: 26200,
    })
}

fn nvme() -> DriveHealth {
    DriveHealth {
        name: "Samsung SSD 990 PRO 2TB".into(),
        letters: "C:".into(),
        is_nvme: true,
        is_ssd: Some(true),
        readable: true,
        critical_warning: Some(0),
        temperature_c: Some(38),
        available_spare_percent: Some(100),
        spare_threshold_percent: Some(10),
        life_used_percent: Some(3),
        power_on_hours: Some(2460),
        media_errors: Some(0),
        ..Default::default()
    }
}

fn worn(used: i32) -> DriveHealth {
    DriveHealth { life_used_percent: Some(used), ..nvme() }
}

fn sata() -> DriveHealth {
    DriveHealth {
        name: "TOSHIBA HDWD110".into(),
        letters: "D:".into(),
        is_ssd: Some(false),
        readable: true,
        failure_predicted: Some(false),
        temperature_c: Some(34),
        power_on_hours: Some(24017),
        media_errors: Some(0),
        reallocated: Some(0),
        pending: Some(0),
        ..Default::default()
    }
}

fn reallocated(count: i64) -> DriveHealth {
    DriveHealth { reallocated: Some(count), ..sata() }
}

fn failing() -> DriveHealth {
    DriveHealth { failure_predicted: Some(true), ..sata() }
}

fn battery(full: i64) -> BatteryHealth {
    BatteryHealth {
        name: Some("Laptop battery".into()),
        design_milliwatt_hours: 57_000,
        full_charge_milliwatt_hours: full,
        cycle_count: Some(120),
    }
}

/// Readings kept some days ago and today, as the history holds them.
fn kept(days: i32, drives: [&[DriveHealth]; 2], batteries: [&[BatteryHealth]; 2]) -> HealthHistory {
    let then = today().add_days(-days);
    HealthHistory::default()
        .with_drives(then, drives[0])
        .with_drives(today(), drives[1])
        .with_batteries(then, batteries[0])
        .with_batteries(today(), batteries[1])
}

/// A well set-up gaming PC: every check comes out fine.
fn healthy() -> SystemFacts {
    SystemFacts {
        memory: memory(vec![stick(3200, 3200), stick(3200, 3200)]),
        displays: Some(vec![screen(144, 144)]),
        gpus: Some(vec![card()]),
        power: Some(desktop()),
        drives: Some(vec![drive(200, 1000)]),
        libraries: Some(vec![library(r"C:\Program Files (x86)\Steam", 4)]),
        windows: windows(true, false, Some(true)),
        drive_health: Some(vec![nvme()]),
        batteries: Some(vec![battery(54_000)]),
        backup: Some(BackupFacts { one_drive_folders: BACKUP_FOLDERS.map(String::from).into(), ..Default::default() }),
        history: Some(kept(60, [&[nvme()], &[nvme()]], [&[battery(54_000)], &[battery(54_000)]])),
        ..Default::default()
    }
}

fn check(facts: &SystemFacts) -> Vec<CheckResult> {
    evaluate(facts, today())
}

#[track_caller]
fn assert_row(facts: &SystemFacts, id: &str, status: CheckStatus, outcome: &str) -> CheckResult {
    let row = only(&check(facts), id).clone();
    assert_eq!((row.status, row.outcome.as_str()), (status, outcome), "{id}");
    row
}

use CheckStatus::{Consider, Good, Problem, Unknown};

#[test]
fn a_well_set_up_pc_has_nothing_to_fix() {
    let results = check(&healthy());
    assert!(results.iter().all(|r| r.status == Good), "{results:?}");
    // The wear rows appear only once their trend has something to say.
    let expected: Vec<_> = IDS.into_iter().filter(|id| !id.ends_with(".wear")).collect();
    assert_eq!(ids(&results), expected);
}

#[test]
fn problems_are_listed_first_then_what_to_consider_then_what_is_fine() {
    let facts = SystemFacts {
        memory: memory(vec![labelled(2933, "TEAMGROUP-UD4-3200"), stick(2933, 2933)]),
        windows: windows(true, false, Some(false)),
        ..healthy()
    };
    let results = check(&facts);
    assert!(results.is_sorted_by_key(|r| r.status));
    assert_eq!(results[0].status, Problem);
}

#[test]
fn a_section_that_could_not_be_read_says_so_rather_than_passing() {
    let results = check(&SystemFacts::default());
    assert!(!results.is_empty());
    assert!(results.iter().all(|r| r.status == Unknown && r.finding_key() == "check.unreadable"));
}

// ---------------------------------------------------------------- display

#[test]
fn a_monitor_below_its_fastest_rate_is_a_problem_with_both_numbers() {
    let on = |hz, max| SystemFacts { displays: Some(vec![screen(hz, max)]), ..healthy() };
    let row = assert_row(&on(60, 165), "display.refresh", Problem, "low");
    assert_eq!(row.args[..3], args![60, 165, "2560×1440"]);
    assert_eq!(row.action, Some(DISPLAY_SETTINGS));

    // The same NTSC-derived rate reported two ways.
    assert_row(&on(59, 60), "display.refresh", Good, "max");
}

#[test]
fn each_display_is_checked_and_named_when_there_are_several() {
    let facts = SystemFacts { displays: Some(vec![second_screen(), screen(144, 144)]), ..healthy() };
    let rows: Vec<_> = check(&facts).into_iter().filter(|r| r.id == "display.refresh").collect();
    assert_eq!(rows.iter().map(|r| r.outcome.as_str()).collect::<Vec<_>>(), ["low.n", "max.n"]);
    assert_eq!(text(&rows[0].args[3]), "2");
}

#[test]
fn a_desktop_monitor_on_the_processors_graphics_beside_a_card_is_a_problem() {
    let desk = SystemFacts {
        displays: Some(vec![screen_on("Intel(R) UHD Graphics 770")]),
        gpus: Some(vec![card(), intel_graphics("Intel(R) UHD Graphics 770")]),
        ..healthy()
    };
    let row = assert_row(&desk, "display.adapter", Problem, "integrated");
    assert_eq!(text(&row.args[1]), "NVIDIA GeForce RTX 3070");

    // A laptop does this by design.
    let laptop = SystemFacts { power: Some(PowerFacts { has_battery: true, ..desktop() }), ..desk };
    assert_row(&laptop, "display.adapter", Good, "connected");
}

#[test]
fn no_graphics_driver_at_all_is_a_problem_with_the_makers_download() {
    let gpu = GpuFacts { name: "Microsoft Basic Display Adapter".into(), ..card() };
    let row = assert_row(&SystemFacts { gpus: Some(vec![gpu]), ..healthy() }, "display.adapter", Problem, "basic");
    let action = row.action.unwrap();
    assert_eq!(action.kind, CheckActionKind::OpenWeb);
    assert!(action.target.starts_with("https://www.nvidia.com/"));
}

#[test]
fn a_graphics_card_is_told_from_the_processors_own_graphics() {
    for (name, id, card, integrated) in [
        ("NVIDIA GeForce RTX 3070", r"PCI\VEN_10DE&DEV_2484", true, false),
        ("AMD Radeon RX 7800 XT", r"PCI\VEN_1002&DEV_747E", true, false),
        ("AMD Radeon(TM) Graphics", r"PCI\VEN_1002&DEV_164E", false, true),
        ("AMD Radeon Vega 8 Graphics", r"PCI\VEN_1002&DEV_15D8", false, true),
        ("AMD Radeon(TM) 780M", r"PCI\VEN_1002&DEV_15BF", false, true),
        ("Intel(R) UHD Graphics 770", r"PCI\VEN_8086&DEV_4680", false, true),
        ("Intel(R) Arc(TM) A770 Graphics", r"PCI\VEN_8086&DEV_56A0", true, false),
        ("Intel(R) Arc(TM) Graphics", r"pci\ven_8086&dev_7d55", false, true),
        ("Microsoft Basic Display Adapter", r"PCI\VEN_10DE&DEV_2484", false, false),
        ("Some Adapter", "ROOT", false, false),
    ] {
        assert_eq!((is_discrete(name, id), is_integrated(name, id)), (card, integrated), "{name}");
    }
}

// ---------------------------------------------------------------- memory

#[test]
fn one_memory_stick_on_a_desktop_is_single_channel_and_soldered_memory_never_is() {
    let one = SystemFacts { memory: memory(vec![stick(3200, 3200)]), ..healthy() };
    assert_eq!(assert_row(&one, "memory.channels", Problem, "single").args, args![16]);

    let soldered = MemoryModule { kind: LPDDR5, size_bytes: 32 * GIGABYTE, ..stick(7500, 7500) };
    assert_row(&SystemFacts { memory: memory(vec![soldered]), ..healthy() }, "memory.channels", Good, "soldered");
}

#[test]
fn memory_is_judged_against_the_speed_it_is_sold_at() {
    let ddr5 = |part: &str| MemoryModule { kind: DDR5, ..labelled(6000, part) };
    for (modules, status, outcome, expected) in [
        // As read from a real PC: DDR4-3200 running at 2933.
        (
            vec![labelled(2933, "TEAMGROUP-UD4-3200"), labelled(2933, "TEAMGROUP-UD4-3200")],
            Problem,
            "below",
            args![2933, 3200, "DDR4"],
        ),
        // Some boards report the profile's speed as Speed and the running one as Configured.
        (vec![stick(3600, 2133), stick(3600, 2133)], Problem, "below", args![2133, 3600, "DDR4"]),
        // At a standard speed with no rating to compare: a suggestion, not an accusation.
        (vec![labelled(2666, "M378A1K43CB2-CTD"), stick(2666, 2666)], Consider, "standard", args![2666, "DDR4"]),
        (vec![ddr5("F5-6000J3038F16G"), ddr5("")], Good, "rated", args![6000, "DDR5"]),
    ] {
        let row = assert_row(&SystemFacts { memory: memory(modules), ..healthy() }, "memory.speed", status, outcome);
        assert_eq!(row.args, expected);
    }
}

#[test]
fn a_rated_speed_is_only_read_from_a_part_number_when_it_is_one() {
    for (part, expected) in [
        ("TEAMGROUP-UD4-3200", Some(3200)),
        ("F4-3600C16-8GVKC", Some(3600)),
        ("CMK16GX4M2B3200C16", Some(3200)),
        ("F5-6000J3038F16G", Some(6000)),
        ("M378A1K43CB2-CTD", None),
        ("KF432C16BB/8", None),
        ("9905734-1234", None),
        ("", None),
    ] {
        assert_eq!(rated_speed_from_part_number(part), expected, "{part}");
    }
}

#[test]
fn installed_memory_is_judged_against_what_games_ask_for() {
    for (gigabytes, status, outcome) in
        [(4, Problem, "low"), (8, Consider, "some"), (16, Good, "enough"), (64, Good, "enough")]
    {
        let half = MemoryModule { size_bytes: gigabytes * GIGABYTE / 2, ..stick(3200, 3200) };
        assert_row(
            &SystemFacts { memory: memory(vec![half.clone(), half]), ..healthy() },
            "memory.amount",
            status,
            outcome,
        );
    }
}

#[test]
fn no_paging_file_is_a_problem() {
    let mut facts = healthy();
    facts.memory.as_mut().unwrap().has_paging_file = Some(false);
    assert!(assert_row(&facts, "windows.pagefile", Problem, "off").action.is_some());
}

// ---------------------------------------------------------------- graphics card

#[test]
fn missing_lanes_are_a_problem_and_a_lower_generation_at_idle_is_only_reported() {
    let with = |gpu| SystemFacts { gpus: Some(vec![gpu]), ..healthy() };
    assert_row(&with(GpuFacts { link_width: Some(4), ..card() }), "gpu.link", Problem, "narrow");
    let idle = assert_row(&with(GpuFacts { link_speed: Some(1), ..card() }), "gpu.link", Good, "idle");
    assert_eq!(idle.args[2..], args!["1.0", "4.0"]);
}

#[test]
fn a_driver_over_a_year_old_is_a_suggestion_with_the_download() {
    let gpu = GpuFacts { driver_date: Some(DateOnly::new(2025, 6, 1)), ..card() };
    let row = assert_row(&SystemFacts { gpus: Some(vec![gpu]), ..healthy() }, "gpu.driver", Consider, "old");
    assert_eq!(row.args[2..], args!["2025-06-01", 18]);
    assert_eq!(row.action.unwrap().kind, CheckActionKind::OpenWeb);
}

// ---------------------------------------------------------------- power, storage, settings

fn power_saver() -> Option<PowerFacts> {
    Some(PowerFacts { active_scheme: POWER_SAVER, scheme_name: "Power saver".into(), ..desktop() })
}

fn on_battery() -> Option<PowerFacts> {
    Some(PowerFacts { has_battery: true, on_battery: true, ..desktop() })
}

#[test]
fn power_saver_is_a_problem_and_battery_a_suggestion() {
    assert_row(&SystemFacts { power: power_saver(), ..healthy() }, "power.plan", Problem, "saver");
    assert_row(&SystemFacts { power: on_battery(), ..healthy() }, "power.plan", Consider, "battery");
}

#[test]
fn free_space_is_judged_in_gigabytes_not_percent() {
    for (free, total, status, outcome) in [
        (10, 1000, Problem, "low"),
        (40, 1000, Consider, "tight"),
        (84, 1000, Good, "ok"), // 8% of a large drive is plenty
        (400, 4000, Good, "ok"),
    ] {
        assert_row(
            &SystemFacts { drives: Some(vec![drive(free, total)]), ..healthy() },
            "storage.free",
            status,
            outcome,
        );
    }
}

#[test]
fn a_game_library_on_a_hard_disk_is_named() {
    let facts = SystemFacts {
        drives: Some(vec![drive(200, 1000), hard_disk()]),
        libraries: Some(vec![library(r"C:\Program Files (x86)\Steam", 2), library(r"d:\SteamLibrary", 9)]),
        ..healthy()
    };
    assert_eq!(assert_row(&facts, "storage.games", Consider, "hdd").args, args![r"d:\SteamLibrary (Steam, 9)", 9]);

    // No games: no row, rather than a claim.
    let none = check(&SystemFacts { libraries: Some(vec![]), ..healthy() });
    assert!(!ids(&none).contains(&"storage.games"));
}

#[test]
fn a_setting_the_catalog_has_points_at_the_tweak_rather_than_changing_it() {
    let facts = SystemFacts { windows: windows(false, true, Some(false)), ..healthy() };
    for (id, outcome, tweak) in [
        ("windows.gamemode", "off", "shell.game-mode"),
        ("windows.recording", "on", "gamedvr.user-capture-off"),
        ("windows.hags", "off", "graphics.hags"),
    ] {
        let action = assert_row(&facts, id, Consider, outcome).action.unwrap();
        assert_eq!((action.kind, action.target), (CheckActionKind::ShowTweak, tweak));
    }
}

// ---------------------------------------------------------------- drive and battery health

fn sick_drives() -> Vec<(DriveHealth, CheckStatus, &'static str)> {
    vec![
        (nvme(), Good, "ok"),
        (sata(), Good, "okdisk"),
        (DriveHealth { reallocated: Some(3), ..failing() }, Problem, "failing"),
        (DriveHealth { critical_warning: Some(4), ..nvme() }, Problem, "failing"),
        (DriveHealth { pending: Some(8), ..sata() }, Problem, "badsectors"),
        (DriveHealth { available_spare_percent: Some(5), ..nvme() }, Problem, "spare"),
        (worn(104), Problem, "wornout"),
        (DriveHealth { temperature_c: Some(80), ..worn(85) }, Consider, "worn"),
        (reallocated(12), Consider, "reallocated"),
        (DriveHealth { media_errors: Some(3), ..nvme() }, Consider, "errors"),
        (DriveHealth { temperature_c: Some(78), ..nvme() }, Consider, "hot"),
        // A hard disk is hot well before an SSD is.
        (DriveHealth { temperature_c: Some(56), ..sata() }, Consider, "hot"),
        (DriveHealth { temperature_c: Some(56), ..nvme() }, Good, "ok"),
        (
            DriveHealth { name: "USB SanDisk".into(), letters: "E:".into(), is_usb: true, ..Default::default() },
            Unknown,
            "nodata",
        ),
    ]
}

#[test]
fn each_drive_gets_its_own_row_and_the_worst_sign_decides_it() {
    let (drives, expected): (Vec<_>, Vec<_>) =
        sick_drives().into_iter().map(|(d, s, o)| (d, (s, o.to_string()))).unzip();
    let results = drive_health_checks(Some(&drives));
    assert_eq!(results.iter().map(|r| (r.status, r.outcome.clone())).collect::<Vec<_>>(), expected);
    assert_eq!(results[0].args, args!["Samsung SSD 990 PRO 2TB (C:)", "3%", "38 °C", "C:", 2460, 0]);
}

#[test]
fn a_battery_is_judged_against_itself_when_new_and_a_desktop_has_no_row() {
    for (full, outcome, percent) in [(54_000, "ok", 95), (35_000, "worn", 61), (20_000, "poor", 35)] {
        let results = battery_checks(Some(&[battery(full)]));
        assert_eq!((results[0].outcome.as_str(), &results[0].args[1]), (outcome, &percent.into()));
    }
    assert!(battery_checks(Some(&[])).is_empty());
}

fn drive_going(then: DriveHealth, now: DriveHealth) -> SystemFacts {
    let history = kept(60, [&[then], std::slice::from_ref(&now)], [&[], &[]]);
    SystemFacts { drive_health: Some(vec![now]), history: Some(history), ..healthy() }
}

fn battery_going(then: i64, now: i64) -> SystemFacts {
    let history = kept(60, [&[], &[]], [&[battery(then)], &[battery(now)]]);
    SystemFacts { batteries: Some(vec![battery(now)]), history: Some(history), ..healthy() }
}

/// What the wear rows say, and `None` where there is nothing to say and so no row.
fn wear() -> Vec<(SystemFacts, &'static str, Option<&'static str>)> {
    vec![
        (drive_going(nvme(), DriveHealth { media_errors: Some(3), ..nvme() }), "storage.wear", Some("damage")),
        (drive_going(sata(), reallocated(12)), "storage.wear", Some("reallocating")),
        (drive_going(worn(3), worn(60)), "storage.wear", Some("fast")),
        (drive_going(worn(3), worn(4)), "storage.wear", Some("rate")),
        (drive_going(sata(), sata()), "storage.wear", None),
        (battery_going(56_000, 50_000), "battery.wear", Some("fast")),
        (battery_going(56_000, 55_400), "battery.wear", Some("normal")),
        (battery_going(54_000, 54_000), "battery.wear", None),
    ]
}

#[test]
fn drives_and_batteries_are_judged_by_which_way_they_are_going() {
    for (facts, id, expected) in wear() {
        let results = check(&facts);
        let outcome = results.iter().find(|r| r.id == id).map(|r| r.outcome.as_str());
        assert_eq!(outcome, expected, "{id}");
    }
}

#[test]
fn wear_is_turned_into_years_left_only_once_there_is_a_month_of_it() {
    let row = |days| drive_wear_checks(Some(&[worn(4)]), Some(&kept(days, [&[worn(3)], &[worn(4)]], [&[], &[]])));
    assert_eq!(row(60)[0].args[4..], args![4, "16", 0]);
    assert!(row(10).is_empty());
}

#[test]
fn only_damage_that_grows_counts_as_a_drive_getting_worse() {
    let spare = |left| DriveHealth { available_spare_percent: Some(left), ..nvme() };
    let pending = |count| DriveHealth { pending: Some(count), ..sata() };
    for (before, now, expected) in [
        (nvme(), DriveHealth { temperature_c: Some(80), ..worn(9) }, None),
        (sata(), failing(), Some("failing")),
        (pending(1), pending(4), Some("damage")),
        (spare(50), spare(5), Some("spare")),
        (reallocated(2), reallocated(3), Some("reallocated")),
        (reallocated(3), reallocated(3), None),
    ] {
        assert_eq!(worse(&DriveSample::of(&before, today()), &DriveSample::of(&now, today())), expected);
    }
}

// ---------------------------------------------------------------- backup

fn backups() -> Vec<(BackupFacts, CheckStatus, &'static str)> {
    let noon = today().start_utc() + DAY / 2;
    let history =
        |last: Option<Timestamp>| BackupFacts { file_history: true, file_history_last_utc: last, ..Default::default() };
    vec![
        (history(Some(noon - 2 * DAY)), Good, "filehistory"),
        (history(None), Good, "filehistory"),
        (BackupFacts { backup_apps: vec!["Macrium Reflect Free".into()], ..Default::default() }, Good, "app"),
        (BackupFacts { one_drive_folders: vec!["desktop".into()], ..Default::default() }, Consider, "partial"),
        (history(Some(noon - 40 * DAY)), Consider, "stale"),
        (BackupFacts::default(), Problem, "none"),
    ]
}

#[test]
fn a_backup_is_judged_by_whether_it_covers_the_files_and_still_runs() {
    assert_eq!(backup(healthy().backup.as_ref(), today()).outcome, "onedrive");
    for (facts, status, outcome) in backups() {
        let row = backup(Some(&facts), today());
        assert_eq!((row.status, row.outcome.as_str()), (status, outcome));
        if outcome == "partial" {
            assert_eq!(text(&row.args[0]), "Documents, Pictures");
        }
    }
}

// ---------------------------------------------------------------- every sentence

/// Machines that between them produce every outcome every check has.
fn every_outcome() -> Vec<CheckResult> {
    let small = |module: MemoryModule| MemoryModule { size_bytes: 4 * GIGABYTE, ..module };
    let mut machines = vec![
        healthy(),
        SystemFacts::default(),
        SystemFacts {
            displays: Some(vec![screen(60, 144)]),
            memory: Some(MemoryFacts {
                has_paging_file: Some(false),
                ..memory(vec![small(labelled(2933, "F4-3600C16-8GVKC"))]).unwrap()
            }),
            gpus: Some(vec![GpuFacts { link_width: Some(8), driver_date: Some(DateOnly::new(2024, 1, 1)), ..card() }]),
            power: power_saver(),
            drives: Some(vec![drive(10, 1000), hard_disk()]),
            libraries: Some(vec![library(r"D:\SteamLibrary", 3)]),
            windows: windows(false, true, Some(false)),
            ..healthy()
        },
        SystemFacts {
            displays: Some(vec![screen(144, 144), second_screen()]),
            memory: memory(vec![small(stick(2666, 2666)), small(stick(2666, 2666))]),
            gpus: Some(vec![GpuFacts { link_speed: Some(3), ..card() }]),
            power: on_battery(),
            drives: Some(vec![drive(40, 1000)]),
            windows: windows(true, false, None),
            ..healthy()
        },
        SystemFacts {
            displays: Some(vec![screen_on("Intel(R) UHD Graphics 770")]),
            gpus: Some(vec![card(), intel_graphics("Intel(R) UHD Graphics 770")]),
            memory: memory(vec![MemoryModule { kind: LPDDR5, ..stick(7500, 7500) }]),
            ..healthy()
        },
        SystemFacts {
            gpus: Some(vec![GpuFacts { name: "Microsoft Basic Display Adapter".into(), ..card() }]),
            drive_health: Some(sick_drives().into_iter().map(|(d, ..)| d).collect()),
            batteries: Some(vec![BatteryHealth { name: None, ..battery(35_000) }, battery(20_000)]),
            ..healthy()
        },
    ];
    machines.extend(wear().into_iter().map(|(facts, ..)| facts));
    machines.extend(backups().into_iter().map(|(b, ..)| SystemFacts { backup: Some(b), ..healthy() }));
    machines.iter().flat_map(check).collect()
}

#[test]
fn every_outcome_is_worded_in_both_languages_and_whatever_is_not_fine_says_what_to_do() {
    let results = every_outcome();
    assert_reads_well(&results, is_not_fine);
    assert_buttons_work(&results);
    assert_every_sentence_is_reached(&results, |key| {
        IDS.iter().any(|id| key.strip_prefix(id).is_some_and(|rest| rest.starts_with('.')))
    });
}
