use super::*;
use crate::test::*;

fn now() -> Timestamp {
    at("2026-12-17T12:00:00Z")
}

fn boot(days_ago: u32, ready: Option<f64>, programs: Option<&[&str]>) -> BootSample {
    BootSample {
        start_utc: now() - days_ago * DAY,
        kind: "full".into(),
        to_sign_in_seconds: Some(20.0),
        ready_seconds: ready,
        programs: programs.map(|p| p.iter().map(|n| n.to_string()).collect()),
        ..Default::default()
    }
}

#[test]
fn a_start_read_again_from_the_log_keeps_what_the_watcher_measured() {
    let again = BootSample { start_utc: now() - DAY + Duration::from_secs(20), ..boot(1, None, None) };
    let history = HealthHistory::default()
        .with_boots([boot(1, Some(35.0), Some(&["Steam"]))])
        .with_boots([again, boot(0, None, None)]);

    assert_eq!(history.boots.len(), 2);
    assert_eq!(history.boots[0].ready_seconds, Some(35.0));
    assert_eq!(history.boots[0].programs, Some(vec!["Steam".to_string()]));
}

#[test]
fn a_second_reading_on_a_day_replaces_the_first_and_an_old_one_is_dropped() {
    let drive =
        |used| DriveHealth { name: "SSD".into(), readable: true, life_used_percent: Some(used), ..Default::default() };
    let day = DateOnly::new(2026, 12, 17);
    let history = HealthHistory::default()
        .with_drives(day.add_days(-401), &[drive(1)])
        .with_drives(day.add_days(-400), &[drive(2)])
        .with_drives(day, &[drive(3)])
        .with_drives(day, &[drive(4), DriveHealth { readable: false, ..drive(9) }]);
    assert_eq!(history.drives.iter().map(|s| s.life_used).collect::<Vec<_>>(), [Some(2), Some(4)]);
}

/// As 0.8.1 writes it, with the computed fields this version neither needs nor writes.
const WRITTEN_BY_081: &str = concat!(
    r#"{"drives":[{"day":"2026-12-16","drive":"SSD (C:)","lifeUsed":3,"mediaErrors":0,"failing":false,"spare":100,"#,
    r#""spareThreshold":10,"hours":2460,"unreadable":0,"spareLow":false}],"#,
    r#""batteries":[{"day":"2026-12-16","battery":"Laptop battery","fullMwh":54000,"designMwh":57000,"percent":95}],"#,
    r#""boots":[{"startUtc":"2026-12-17T06:30:12.1234567Z","kind":"fast","firmwareSeconds":9.5,"toSignInSeconds":18.2,"#,
    r#""readySeconds":31,"programs":["Steam"]}],"byDrive":[],"byBattery":[]}"#
);

#[test]
fn the_file_0_8_1_wrote_is_read_and_written_back_in_the_same_form() {
    let dir = TempDir::new();
    let path = dir.file(HealthHistory::FILE_NAME);
    std::fs::write(&path, WRITTEN_BY_081).unwrap();

    let read = HealthHistory::read(&path);
    assert_eq!((read.drives[0].hours, read.batteries[0].percent()), (Some(2460), 95));
    assert_eq!(read.boots[0].start_utc, at("2026-12-17T06:30:12.1234567Z"));

    let written = serde_json::to_string(&read).unwrap();
    assert!(
        written.contains(r#""startUtc":"2026-12-17T06:30:12.1234567Z","kind":"fast","firmwareSeconds":9.5"#),
        "{written}"
    );
    assert!(!written.contains("null") && !written.contains("+00:00"), "{written}");
    assert_eq!(serde_json::from_str::<HealthHistory>(&written).unwrap(), read);
}

#[test]
fn samples_added_at_the_same_time_are_all_kept() {
    let dir = TempDir::new();
    // The first writer also makes the folder.
    let path = dir.path().join("new").join(HealthHistory::FILE_NAME);
    HealthHistory::update(&path, |h| h.with_boots([boot(9, None, None)]));

    thread::scope(|s| {
        for day in 1..=8 {
            let path = &path;
            s.spawn(move || HealthHistory::update(path, |h| h.with_boots([boot(day, None, None)])));
        }
    });
    assert_eq!(HealthHistory::read(&path).boots.len(), 9);
}

#[test]
fn a_missing_or_torn_file_is_an_empty_history() {
    let dir = TempDir::new();
    let path = dir.file(HealthHistory::FILE_NAME);
    assert_eq!(HealthHistory::read(&path), HealthHistory::default());
    for torn in [r#"{"drives":[{"day":"2026-"#, r#"{"drives":null,"boots":null}"#] {
        std::fs::write(&path, torn).unwrap();
        assert_eq!(HealthHistory::read(&path), HealthHistory::default());
    }
}

#[test]
fn years_are_said_the_way_people_say_them() {
    for (value, expected) in [(0.2, "0"), (1.3, "1.5"), (3.4, "3.5"), (4.9, "5"), (7.6, "8")] {
        assert_eq!(years(value), expected);
    }
}
