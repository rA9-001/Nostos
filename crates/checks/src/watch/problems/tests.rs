use super::problem_kinds::*;
use super::*;
use crate::date::DateOnly;
use crate::test::*;

fn t0() -> Timestamp {
    at("2026-12-16T20:00:00Z")
}

fn minute(m: u32) -> Timestamp {
    t0() + m * MINUTE
}

/// One look: three pings, `received` of them answered in `ms`.
fn look(m: u32, ms: f64, received: i32) -> NetSample {
    NetSample {
        utc: minute(m),
        sent: 3,
        received,
        median_ms: Some(ms),
        adapter: "Ethernet".into(),
        ..Default::default()
    }
}

fn healthy(m: u32) -> NetSample {
    look(m, 12.0, 3)
}

fn down(m: u32, layer: NetLayer) -> NetSample {
    NetSample { down: Some(layer), median_ms: None, ..look(m, 0.0, 0) }
}

fn rules() -> WatchRules {
    WatchRules::new(vec![], t0())
}

#[track_caller]
fn single(rules: &WatchRules) -> &Problem {
    assert_eq!(rules.problems().len(), 1);
    &rules.problems()[0]
}

#[test]
fn a_healthy_line_produces_nothing() {
    let mut rules = rules();
    assert!((0..120).all(|m| !rules.observe(&look(m, f64::from(11 + m % 3), 3))));
    assert!(rules.problems().is_empty());
}

#[test]
fn an_outage_is_one_problem_for_as_long_as_it_lasts_named_by_where_it_broke() {
    let mut rules = rules();
    rules.observe(&healthy(0));
    assert!(rules.observe(&down(1, NetLayer::Router)));
    assert!(!rules.observe(&down(2, NetLayer::Router)));
    assert!(rules.observe(&healthy(5)));
    assert_eq!(*single(&rules), Problem::new(NET_OUTAGE, minute(1), Some(minute(5)), ["router", "Ethernet"]));
}

#[test]
fn on_wifi_the_signal_and_band_are_kept_with_the_problem() {
    let mut rules = rules();
    rules.observe(&NetSample { wifi_signal: Some(31), wifi_channel: Some(6), ..down(0, NetLayer::Internet) });
    assert_eq!(single(&rules).args, ["internet", "Ethernet", "31", "2.4"]);
}

#[test]
fn names_that_do_not_resolve_are_their_own_problem() {
    let mut rules = rules();
    rules.observe(&NetSample { down: Some(NetLayer::Dns), ..healthy(0) });
    rules.observe(&healthy(3));
    assert_eq!(*single(&rules), Problem::new(NET_DNS, t0(), Some(minute(3)), ["Ethernet"]));
}

#[test]
fn one_lost_ping_is_not_packet_loss_and_a_pattern_is() {
    let mut rules = rules();
    rules.observe(&look(0, 12.0, 2));
    for m in 1..10 {
        rules.observe(&healthy(m));
    }
    assert!(rules.problems().is_empty());

    // Three of thirty pings lost: ten per cent.
    rules.observe(&look(10, 12.0, 1));
    rules.observe(&look(11, 12.0, 2));
    assert_eq!(*single(&rules), Problem::new(NET_LOSS, minute(11), None, ["10"]));

    // Clean again for a full window: closed.
    for m in 12..25 {
        rules.observe(&healthy(m));
    }
    assert!(!single(&rules).is_open());
}

#[test]
fn lag_needs_a_normal_to_compare_with_and_several_minutes_above_it() {
    // Straight away, before the watcher knows this line, high ping is not reported.
    let mut new = rules();
    for m in 0..5 {
        new.observe(&look(m, 200.0, 3));
    }
    assert!(new.problems().is_empty());

    let mut rules = rules();
    for m in 0..15 {
        rules.observe(&healthy(m));
    }
    // Two minutes of a spike: not yet.
    rules.observe(&look(15, 150.0, 3));
    rules.observe(&look(16, 150.0, 3));
    assert!(rules.problems().is_empty());
    rules.observe(&look(17, 180.0, 3));
    assert_eq!(*single(&rules), Problem::new(NET_LAG, minute(17), None, ["180", "12"]));

    // The worst it got is kept; calm again closes it.
    rules.observe(&look(18, 240.0, 3));
    rules.observe(&look(19, 200.0, 3));
    rules.observe(&look(20, 13.0, 3));
    assert_eq!((single(&rules).arg(0), single(&rules).is_open()), ("240", false));
}

#[test]
fn a_problem_left_open_by_a_watcher_that_stopped_is_closed_not_continued() {
    let left = Problem::new(NET_OUTAGE, t0(), None, ["internet", "Ethernet"]);
    assert_eq!(single(&WatchRules::new(vec![left], minute(30))).end_utc, Some(minute(30)));
}

#[test]
fn a_drive_is_low_on_space_by_the_same_line_the_system_check_draws() {
    let mut rules = rules();
    assert!(!rules.observe_disk(t0(), "C:", 46.0, 1000.0));
    assert!(rules.observe_disk(minute(1), "C:", 19.0, 1000.0));
    // The least there was is kept, and a little room above the line does not close it yet.
    assert!(rules.observe_disk(minute(2), "C:", 6.44, 1000.0));
    assert!(!rules.observe_disk(minute(3), "C:", 22.0, 1000.0));
    assert_eq!(*single(&rules), Problem::new(DISK_LOW, minute(1), None, ["C:", "6.4"]));
    assert!(rules.observe_disk(minute(4), "C:", 26.0, 1000.0));
    assert!(!single(&rules).is_open());
}

#[test]
fn memory_counts_as_full_only_after_three_looks_and_names_the_biggest_program() {
    let mut rules = rules();
    let too_early = || -> String { panic!("asked for the biggest program too early") };
    assert!(!rules.observe_memory(minute(0), 96, too_early));
    assert!(!rules.observe_memory(minute(1), 96, too_early));
    assert!(rules.observe_memory(minute(2), 97, || "chrome".into()));
    assert_eq!(single(&rules).args, ["97", "chrome"]);
    assert!(rules.observe_memory(minute(3), 70, too_early));
    assert!(!single(&rules).is_open());
}

#[test]
fn a_drive_that_got_worse_opens_a_problem_that_survives_a_restart_and_closes_after_three_days() {
    let before = DriveSample {
        day: DateOnly::new(2026, 12, 1),
        drive: "SSD (C:)".into(),
        life_used: Some(3),
        media_errors: Some(0),
        ..Default::default()
    };
    let worn = DriveSample { life_used: Some(4), ..before.clone() };
    let damaged = DriveSample { media_errors: Some(7), ..before.clone() };
    let mut rules = rules();
    assert!(!rules.observe_drives(t0(), &[(before.clone(), worn)]));
    assert!(rules.observe_drives(t0(), &[(before.clone(), damaged.clone())]));
    assert!(!rules.observe_drives(minute(360), &[(before, damaged)]));

    let mut restarted = WatchRules::new(rules.problems().to_vec(), minute(480));
    assert_eq!(*single(&restarted), Problem::new(DRIVE_WORSE, t0(), None, ["SSD (C:)", "damage", "7"]));
    assert!(restarted.observe_drives(t0() + 3 * DAY, &[]));
    assert!(!single(&restarted).is_open());
}

#[test]
fn the_weekly_checkup_replaces_its_last_finding_and_leaves_out_a_small_one() {
    let mut rules = rules();
    rules.observe_checkup(t0(), 4.0, 3.0);
    assert!(rules.problems().is_empty());
    rules.observe_checkup(t0(), 8.0, 4.0);
    assert_eq!(single(&rules).args, ["12", "8", "4"]);
    rules.observe_checkup(minute(1), 15.0, 10.0);
    assert_eq!(single(&rules).args, ["25", "15", "10"]);
    assert!(single(&WatchRules::new(rules.problems().to_vec(), minute(2))).is_open());
}

#[test]
fn the_rules_report_loss_and_what_is_normal_once_they_know() {
    let mut rules = rules();
    assert_eq!((rules.loss_percent(), rules.normal_ms()), (None, None));
    for m in 0..10 {
        rules.observe(&look(m, f64::from(10 + m), if m == 0 { 2 } else { 3 }));
    }
    assert_eq!((rules.loss_percent(), rules.normal_ms()), (Some(100.0 / 30.0), Some(15.0)));
}

#[test]
fn the_log_survives_a_round_trip_and_forgets_what_is_older_than_a_month() {
    let dir = TempDir::new();
    let path = dir.file("watch.json");
    let old = t0() - 40 * DAY;
    let now = WatchNow {
        utc: t0(),
        ping_ms: Some(12.0),
        memory_percent: 93,
        drive: "C:".into(),
        pings: vec![Some(12.0), None, Some(14.5)],
        ..Default::default()
    };
    let outage = Problem::new(NET_OUTAGE, t0() - 60 * MINUTE, Some(t0()), ["router", "Wi-Fi"]);
    let fix = |utc| WatchFix { utc, problem: NET_DNS.into(), step: "FlushDns".into(), ok: true, ..Default::default() };
    let log = WatchLog {
        last_sample_utc: Some(t0()),
        problems: vec![Problem::new(NET_LOSS, old, Some(old), ["12"]), outage.clone()],
        now: Some(now),
        fixes: vec![fix(old), fix(t0())],
        days: vec![WatchDay { date: DateOnly::new(2026, 12, 16), looks: 3, answered: 2, ping_sum_ms: 25.5 }],
        last_checkup_utc: None,
    }
    .trimmed(t0());
    assert_eq!((&log.problems, &log.fixes), (&vec![outage], &vec![fix(t0())]));

    assert!(log.write(&path));
    assert_eq!(WatchLog::read(&path), log);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(r#"{"lastSampleUtc":"2026-12-16T20:00:00Z","problems":[{"kind":"net.outage","startUtc":"2026-12-16T19:00:00Z""#), "{text}");
    assert!(text.contains(r#""pings":[12.0,null,14.5]"#) && !text.contains("+00:00"), "{text}");
}

#[test]
fn the_log_0_8_1_wrote_is_read() {
    let log: WatchLog = serde_json::from_str(concat!(
        r#"{"lastSampleUtc":"2026-12-16T20:00:00.5Z","problems":[{"kind":"disk.low","startUtc":"2026-12-16T19:00:00Z","#,
        r#""args":["C:","12"],"count":1,"isOpen":true},{"kind":"app.crash","startUtc":"2026-12-16T18:00:00Z","endUtc":null}],"#,
        r#""fixes":[{"utc":"2026-12-16T19:01:00Z","problem":"disk.low","step":"CleanTemp","ok":true,"helped":false,"freedGb":1,"#,
        r#""needsService":false}],"days":[{"date":"2026-12-16","looks":3,"answered":0,"pingSumMs":0,"averagePingMs":null}]}"#
    ))
    .unwrap();
    assert_eq!(log.last_sample_utc, Some(at("2026-12-16T20:00:00.5Z")));
    assert!(log.problems[0].is_open());
    assert_eq!((log.problems[1].count, log.problems[1].args.len(), log.fixes[0].freed_gb), (1, 0, 1.0));
    assert_eq!((log.days[0].date, log.now), (DateOnly::new(2026, 12, 16), None));
}
