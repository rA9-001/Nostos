use super::*;
use crate::test::*;
use CheckStatus::{Consider, Good, Problem as Bad};

fn t0() -> Timestamp {
    at("2026-12-16T20:00:00Z")
}

/// A problem that ended when it started, which is how Windows' log records them.
fn moment(kind: &str, args: &[&str]) -> Problem {
    lasting(kind, 0, args)
}

fn lasting(kind: &str, minutes: u32, args: &[&str]) -> Problem {
    Problem::new(kind, t0(), Some(t0() + minutes * MINUTE), args.iter().copied())
}

fn open(kind: &str, args: &[&str]) -> Problem {
    Problem::new(kind, t0(), None, args.iter().copied())
}

fn times(count: i32, problem: Problem) -> Problem {
    Problem { count, ..problem }
}

fn page_of(facts: ProblemFacts) -> Vec<CheckResult> {
    evaluate(&SystemFacts { problems: Some(facts), ..Default::default() }, DateOnly::new(2026, 12, 17))
}

fn page(problems: Vec<Problem>) -> Vec<CheckResult> {
    page_of(ProblemFacts { problems, watch: WatchStatus::On, ..Default::default() })
}

fn repaired(found: Option<NetLayer>, steps: &[&str], fixed: bool, needs_administrator: bool) -> Vec<CheckResult> {
    let steps = steps.iter().map(|s| (s.to_string(), true)).collect();
    let last_repair = Some(RepairReport { found, steps, fixed, needs_administrator });
    page_of(ProblemFacts { last_repair, watch: WatchStatus::On, ..Default::default() })
}

const STATUSES: [WatchStatus; 4] = [WatchStatus::On, WatchStatus::Off, WatchStatus::Stopped, WatchStatus::Unavailable];

#[test]
fn nothing_found_is_one_good_line_that_says_what_was_looked_at() {
    // Without the watcher only Windows' own records were read, and the line does not claim more.
    for watch in STATUSES {
        let rows = page_of(ProblemFacts { watch, ..Default::default() });
        assert_eq!(ids(&rows), ["problem.none"]);
        let outcome = if watch == WatchStatus::On { "ok" } else { "windows" };
        assert_eq!((rows[0].status, rows[0].outcome.as_str(), &rows[0].args), (Good, outcome, &args![14]));
    }
    let unread = evaluate(&SystemFacts::default(), DateOnly::default());
    assert_eq!((unread.len(), unread[0].status), (1, CheckStatus::Unknown));
}

#[test]
fn problems_are_newest_first_and_only_the_newest_network_one_offers_the_repair() {
    let from = |hours: u32, p: Problem| Problem {
        start_utc: p.start_utc - hours * 60 * MINUTE,
        end_utc: p.end_utc.map(|end| end - hours * 60 * MINUTE),
        ..p
    };
    let rows = page(vec![
        from(5, lasting(NET_OUTAGE, 3, &["internet", "Ethernet"])),
        from(2, times(3, moment(APP_CRASH, &["game.exe"]))),
        from(1, lasting(NET_LOSS, 60, &["14"])),
    ]);

    assert_eq!(ids(&rows), ["problem.net.loss", "problem.app.crash", "problem.net.outage"]);
    assert_eq!(rows[0].action.unwrap().target, "repair");
    assert_eq!(rows[2].action, None);
    assert_eq!((rows[1].outcome.as_str(), &rows[1].args[3]), ("many", &3.into()));
    assert_eq!(text(&rows[2].args[1]), "3 min");
}

#[test]
fn an_outage_still_going_on_is_a_problem_and_one_that_ended_is_worth_a_look() {
    let now = &page(vec![open(NET_OUTAGE, &["router", "Wi-Fi"])])[0];
    assert_eq!((now.status, now.outcome.as_str(), text(&now.args[1])), (Bad, "now.router", ""));
    let past = &page(vec![lasting(NET_OUTAGE, 2, &["router", "Wi-Fi"])])[0];
    assert_eq!((past.status, past.outcome.as_str()), (Consider, "router"));
}

#[test]
fn problems_older_than_two_weeks_are_not_shown() {
    let old = |days: u32| {
        let when = t0() - days * DAY;
        page(vec![Problem::new(APP_CRASH, when, Some(when), ["old.exe"])])
    };
    assert_eq!(ids(&old(20)), ["problem.none"]);
    assert_eq!(ids(&old(12)), ["problem.app.crash"]);
}

#[test]
fn each_kind_sends_the_reader_to_the_page_that_deals_with_it() {
    for (problem, target) in [
        (open(DISK_LOW, &["C:", "12"]), pages::CLEANUP),
        (open(MEMORY_HIGH, &["97", "chrome"]), pages::STARTUP),
        (moment(GPU_RESET, &["nvlddmkm"]), pages::CHECK),
        (moment(UPDATE_FAILED, &["KB1", "0x80070005"]), pages::UPDATES),
        (times(4, moment(DISK_ERRORS, &[])), pages::CHECK),
    ] {
        let action = page(vec![problem])[0].action.unwrap();
        assert_eq!((action.kind, action.target), (CheckActionKind::OpenPage, target));
    }
}

#[test]
fn windows_records_are_listed_whether_or_not_the_watcher_is_installed() {
    for watch in STATUSES {
        let problems = vec![moment(APP_CRASH, &["game.exe"])];
        assert_eq!(ids(&page_of(ProblemFacts { problems, watch, ..Default::default() })), ["problem.app.crash"]);
    }
}

#[test]
fn the_repair_report_says_what_was_wrong_and_what_fixed_it() {
    let fixed = &repaired(Some(NetLayer::Address), &["FlushDns", "RenewAddress"], true, false)[0];
    assert_eq!((fixed.id.as_str(), fixed.outcome.as_str()), ("problem.repair", "fixed"));
    assert_eq!(fixed.args, args!["@problem.step.FlushDns → @problem.step.RenewAddress", "@problem.layer.address"]);

    let beyond = &repaired(Some(NetLayer::Internet), &[], false, false)[0];
    assert_eq!((beyond.status, beyond.outcome.as_str()), (Bad, "failed.internet"));
    assert_eq!(beyond.action.unwrap().target, "repair");
}

#[test]
fn only_the_five_newest_fixes_are_listed() {
    let fixes = (0..8).map(|i| WatchFix {
        utc: t0() - i * MINUTE,
        problem: NET_DNS.into(),
        step: "FlushDns".into(),
        ..Default::default()
    });
    let rows = page_of(ProblemFacts { fixes: fixes.rev().collect(), ..Default::default() });
    let listed: Vec<_> = rows.iter().filter(|r| r.id == "problem.autofix").map(|r| r.args[0].clone()).collect();
    assert_eq!(listed, (0..5).map(|i| Arg::from(t0() - i * MINUTE)).collect::<Vec<_>>());
}

#[test]
fn how_long_reads_in_units_every_language_shares() {
    for (seconds, expected) in
        [(0, "1 s"), (5, "5 s"), (200, "3 min"), (7500, "2 h 5 min"), (7200, "2 h"), (90_061, "25 h 1 min")]
    {
        assert_eq!(duration(Duration::from_secs(seconds)), expected);
    }
}

#[test]
fn an_unknown_stop_code_keeps_the_general_advice() {
    assert_eq!(page(vec![moment(BLUE_SCREEN, &["0x00000abc"])])[0].outcome, "code");
}

#[test]
fn one_program_crashing_in_the_driver_is_its_row_but_several_make_a_pattern() {
    let one = page(vec![times(5, moment(APP_CRASH, &["a.exe", "nvwgf2umx.dll", "c0000005"]))]);
    assert!(!ids(&one).contains(&"problem.pattern"));

    let several = page(vec![
        times(2, moment(APP_CRASH, &["a.exe", "nvwgf2umx.dll", "c0000005"])),
        moment(APP_CRASH, &["b.exe", "d3d11.dll", "c0000005"]),
    ]);
    assert_eq!((several[0].id.as_str(), several[0].outcome.as_str()), ("problem.pattern", "graphics"));
    assert_eq!(several[0].args, args![3, 14, "a.exe, b.exe", "graphics"]);
}

fn weak_wifi() -> Vec<Problem> {
    vec![
        lasting(NET_OUTAGE, 3, &["router", "Wi-Fi", "22", "5"]),
        lasting(NET_LOSS, 9, &["14", "31", "2.4"]),
        lasting(NET_LAG, 5, &["140", "20", "18", "5"]),
    ]
}

fn crowded_wifi() -> Vec<Problem> {
    vec![
        lasting(NET_LOSS, 9, &["14", "80", "2.4"]),
        lasting(NET_LAG, 5, &["140", "20", "74", "2.4"]),
        lasting(NET_LOSS, 9, &["11", "90", "2.4"]),
    ]
}

#[test]
fn dropouts_on_wifi_are_put_down_to_the_signal_or_the_band_they_share() {
    for (problems, outcome, signal) in [(weak_wifi(), "wifi.weak", 22), (crowded_wifi(), "wifi.crowded", 80)] {
        let row = &page(problems)[0];
        assert_eq!((row.outcome.as_str(), &row.args), (outcome, &args![3, 14, signal, "wifi"]));
    }
    // On a cable the details end before the signal, and two on Wi-Fi are no pattern.
    let cable = vec![lasting(NET_LOSS, 9, &["14"]); 5];
    assert!(!ids(&page(cable)).contains(&"problem.pattern"));
    assert!(!ids(&page(weak_wifi().split_off(1))).contains(&"problem.pattern"));
}

/// Every kind and outcome there is, to hold the string table to them.
fn every_outcome() -> Vec<CheckResult> {
    let mut problems = Vec::new();
    for layer in ["adapter", "address", "router", "internet"] {
        problems.push(lasting(NET_OUTAGE, 1, &[layer, "Ethernet"]));
        problems.push(open(NET_OUTAGE, &[layer, "Ethernet"]));
    }
    for kind in [NET_LOSS, NET_LAG, NET_DNS, DISK_LOW, MEMORY_HIGH] {
        problems.push(open(kind, &["12", "34"]));
        problems.push(lasting(kind, 4, &["12", "34"]));
    }
    problems.extend([
        moment(APP_CRASH, &["a.exe"]),
        times(4, moment(APP_CRASH, &["a.exe"])),
        moment(BLUE_SCREEN, &["0x00000abc"]),
        moment(BLUE_SCREEN, &[""]),
        moment(SHUTDOWN, &["button"]),
        moment(SHUTDOWN, &[""]),
        moment(GPU_RESET, &["nvlddmkm"]),
        times(3, moment(DISK_ERRORS, &[])),
        moment(UPDATE_FAILED, &["KB5000", "0x8024"]),
        open(SPACE_FOUND, &["23.4", "9.1", "14.3"]),
        moment("future.kind", &[]),
    ]);
    // Every cause a crash can be put down to, once and many times.
    for (module, code) in [
        ("nvwgf2umx.dll", "c0000005"),
        ("atiumd64.dll", "c0000005"),
        ("igd10iumd64.dll", "c0000005"),
        ("GameOverlayRenderer64.dll", "c0000005"),
        ("d3d11.dll", "c0000005"),
        ("AudioSes.dll", "c0000005"),
        ("VCRUNTIME140.dll", "c0000409"),
        ("KERNELBASE.dll", "e0434352"),
        ("ntdll.dll", "c0000374"),
        ("a.exe", "c0000005"),
        ("ntdll.dll", "c000001d"),
        ("plugin.dll", "c0000005"),
    ] {
        problems.push(moment(APP_CRASH, &["a.exe", module, code]));
        problems.push(times(3, moment(APP_CRASH, &["a.exe", module, code])));
    }
    for code in ["0x000000d1", "0x00000116", "0x0000001a", "0x00000124", "0x0000007a", "0x1000009f", "0x000000ef"] {
        problems.push(moment(BLUE_SCREEN, &[code]));
    }
    for reason in ["failing", "damage", "spare", "reallocated"] {
        problems.push(open(DRIVE_WORSE, &["Samsung SSD (C:)", reason, "3"]));
    }

    let mut all = page(problems);
    // The causes several problems share.
    let reset = || moment(GPU_RESET, &["nvlddmkm"]);
    all.extend(page(vec![reset(), moment(BLUE_SCREEN, &["0x00000116"]), reset()]));
    all.extend(page(vec![moment(BLUE_SCREEN, &["0x00000124"]), moment(BLUE_SCREEN, &["0x0000001a"])]));
    all.extend(page(weak_wifi()));
    all.extend(page(crowded_wifi()));
    for watch in STATUSES {
        all.extend(page_of(ProblemFacts { watch, ..Default::default() }));
    }

    all.extend(repaired(None, &["check"], true, false));
    all.extend(repaired(Some(NetLayer::Dns), &["FlushDns"], true, false));
    all.extend(repaired(Some(NetLayer::Router), &["RestartAdapter"], false, true));
    for layer in [NetLayer::Adapter, NetLayer::Address, NetLayer::Router, NetLayer::Internet, NetLayer::Dns] {
        all.extend(repaired(Some(layer), &["RestartAdapter", "SwitchDns", "ResetWinsock"], false, false));
    }

    // One of each kind of fix the watcher can report, for each step it knows.
    use fix_steps::*;
    for step in [FLUSH_DNS, RENEW_ADDRESS, RESTART_ADAPTER, SWITCH_DNS, CLEAN_TEMP, CLEAN_CACHES] {
        let problem = if is_cleaning(step) { DISK_LOW } else { NET_DNS };
        let fix = |ok, helped, freed_gb, needs_service| WatchFix {
            utc: t0(),
            problem: problem.into(),
            step: step.into(),
            ok,
            helped,
            freed_gb,
            needs_service,
        };
        let fixes = vec![
            fix(true, true, 1.5, false),
            fix(true, false, 0.2, false),
            fix(false, false, 0.0, false),
            fix(false, false, 0.0, true),
        ];
        all.extend(page_of(ProblemFacts { fixes, ..Default::default() }));
    }
    all
}

#[test]
fn every_outcome_is_worded_in_both_languages_and_every_sentence_is_used() {
    let results = every_outcome();
    assert_reads_well(&results, |r| {
        if r.id == "problem.repair" { r.outcome.starts_with("failed") } else { r.status == Bad }
    });
    assert_buttons_work(&results);
    assert_every_sentence_is_reached(&results, |key| key.starts_with("problem."));
}
