use super::*;
use crate::test::*;
use crate::watch::watch_fixes::fix_steps::FLUSH_DNS;

fn now() -> Timestamp {
    at("2026-12-17T12:00:00Z")
}

fn open(kind: &str, start_utc: Timestamp, args: &[&str]) -> Problem {
    Problem::new(kind, start_utc, None, args.iter().copied())
}

fn flushed(utc: Timestamp) -> WatchFix {
    WatchFix { utc, problem: NET_DNS.into(), step: FLUSH_DNS.into(), ok: true, ..Default::default() }
}

fn fresh(problem: Problem) -> Vec<WatchAlert> {
    due(&[problem], &[], now(), &mut AlertMemory::default())
}

#[test]
fn only_what_needs_the_user_interrupts_them() {
    let hour_ago = now() - 60 * MINUTE;
    for problem in [
        open(MEMORY_HIGH, hour_ago, &["97", "game.exe"]),
        open(NET_OUTAGE, hour_ago, &["adapter", "Ethernet"]),
        open(DISK_LOW, hour_ago, &["C:", "14.2"]),
        open(SPACE_FOUND, hour_ago, &["12", "8", "4"]),
        open(NET_LAG, now() - 5 * MINUTE, &["120", "20"]),
        open(NET_OUTAGE, now() - Duration::from_secs(50), &["router", "Wi-Fi"]),
        Problem { end_utc: Some(now() - 50 * MINUTE), ..open(NET_DNS, hour_ago, &["Ethernet"]) },
    ] {
        assert_eq!(fresh(problem.clone()), [], "{problem:?}");
    }
    for problem in [
        open(DISK_LOW, now(), &["C:", "6.4"]),
        open(SPACE_FOUND, now(), &["25", "15", "10"]),
        open(DRIVE_WORSE, now(), &["SSD (C:)", "damage", "7"]),
        open(NET_LOSS, now() - 15 * MINUTE, &["14"]),
    ] {
        assert_eq!(fresh(problem.clone()).len(), 1, "{problem:?}");
    }
}

#[test]
fn a_problem_that_lasts_alerts_once_and_its_kind_then_keeps_quiet_for_a_while() {
    in_english(|| {
        let mut memory = AlertMemory::default();
        let mut say = |p: &Problem, at| due(std::slice::from_ref(p), &[], at, &mut memory);
        let first = open(NET_OUTAGE, now() - 3 * MINUTE, &["router", "Wi-Fi"]);
        let alerts = say(&first, now());
        assert_eq!(
            (alerts[0].title.as_str(), alerts[0].tone, alerts[0].icon),
            ("Your router is not answering", AlertTone::Problem, '\u{E701}')
        );
        assert_eq!(say(&first, now() + MINUTE), []);

        // The connection came back and dropped again ten minutes later: still the same hour.
        let second = open(NET_OUTAGE, now() + 10 * MINUTE, &["router", "Wi-Fi"]);
        assert_eq!(say(&second, now() + 13 * MINUTE), []);
        assert_eq!(say(&second, now() + 75 * MINUTE).len(), 1);
    });
}

#[test]
fn an_alert_says_what_nostos_already_tried_and_what_to_do() {
    in_english(|| {
        let dns = open(NET_DNS, now() - 5 * MINUTE, &["Ethernet"]);
        // One from an earlier problem, and the same step twice, which is said once.
        let fixes = [flushed(now() - 90 * MINUTE), flushed(now() - 4 * MINUTE), flushed(now() - 3 * MINUTE)];
        let alert = &due(&[dns], &fixes, now(), &mut AlertMemory::default())[0];
        assert_eq!(alert.title, "Websites are not loading");
        assert!(alert.text.starts_with("The internet works"), "{}", alert.text);
        assert!(alert.text.ends_with("Already tried: clearing the DNS cache."), "{}", alert.text);

        let disk = &fresh(open(DISK_LOW, now(), &["C:", "6.4"]))[0];
        assert_eq!((disk.title.as_str(), disk.tone), ("Drive C: is nearly full", AlertTone::Warning));
        assert!(disk.text.starts_with("Only 6.4 GB left"), "{}", disk.text);
    });
}

#[test]
fn every_alert_is_written_in_every_language() {
    in_each_language(|| {
        let mut texts = vec![caption().to_string(), action().to_string(), example().title, example().text];
        for (kind, args) in [
            (NET_OUTAGE, ["address", "Wi-Fi", ""]),
            (NET_OUTAGE, ["router", "Ethernet", ""]),
            (NET_OUTAGE, ["internet", "Ethernet", ""]),
            (NET_DNS, ["Ethernet", "", ""]),
            (NET_LOSS, ["12", "", ""]),
            (NET_LAG, ["120", "20", ""]),
            (DISK_LOW, ["C:", "6", ""]),
            (SPACE_FOUND, ["25", "15", "10"]),
            (DRIVE_WORSE, ["SSD (C:)", "failing", "0"]),
            (DRIVE_WORSE, ["SSD (C:)", "damage", "7"]),
            (DRIVE_WORSE, ["SSD (C:)", "spare", "0"]),
            (DRIVE_WORSE, ["SSD (C:)", "reallocated", "3"]),
        ] {
            let alert = for_problem(&open(kind, now(), &args), [flushed(now())].iter());
            texts.extend([alert.title, alert.text]);
        }
        for text in texts {
            assert!(!text.is_empty() && !text.contains("alert.") && !text.contains('{'), "{text}");
        }
    });
}

#[test]
fn the_language_code_the_app_writes_is_the_one_the_watcher_reads() {
    for language in Language::ALL {
        assert_eq!(language_of(Some(code_of(language))), Some(language));
    }
    assert_eq!((language_of(Some("xx")), language_of(None)), (None, None));
}
