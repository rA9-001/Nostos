use std::io::Write;
use std::sync::{Arc, Mutex};

use serde_json::json;

use super::*;
use crate::log::{Log, LogLevel, LogSink};
use crate::test::TempDir;

fn journal(dir: &TempDir) -> JsonlJournal {
    JsonlJournal::new(dir.path().join("data").join("journal.jsonl"), Log::default())
}

fn entry(id: &str, action: JournalAction, prior: Option<&str>) -> JournalEntry {
    JournalEntry {
        snapshot: prior.map(|prior| TweakSnapshot::create(id, json!({ "prior": prior }))),
        ..JournalEntry::create(id, action, &TweakContext::default(), "test")
    }
}

/// The outstanding ids with their prior values after these lines.
fn outstanding_after(lines: &[(&str, JournalAction, Option<&str>)]) -> Vec<(String, String)> {
    let dir = TempDir::new();
    let journal = journal(&dir);
    for (id, action, prior) in lines {
        journal.append(&entry(id, *action, *prior)).unwrap();
    }
    let outstanding = journal.get_outstanding().unwrap();
    outstanding.iter().map(|(id, s)| (id.clone(), s.data["prior"].as_str().unwrap().into())).collect()
}

#[test]
fn only_a_finished_revert_closes_a_change_and_the_oldest_value_counts() {
    use JournalAction::*;
    let a = |prior: &str| vec![("a".to_string(), prior.to_string())];
    // Either failure may have left the machine changed.
    assert_eq!(outstanding_after(&[("a", ApplyIntent, Some("1")), ("a", ApplyFailed, None)]), a("1"));
    assert_eq!(outstanding_after(&[("a", ApplyIntent, Some("1")), ("a", RevertFailed, None)]), a("1"));
    assert_eq!(outstanding_after(&[("a", ApplyIntent, Some("1")), ("A", RevertCommitted, None)]), []);
    assert_eq!(outstanding_after(&[("a", ApplyIntent, Some("1")), ("A", ApplyIntent, Some("2"))]), a("1"));
    // After a revert, the next apply captures afresh.
    let again = [("a", ApplyIntent, Some("1")), ("a", RevertCommitted, None), ("a", ApplyIntent, Some("2"))];
    assert_eq!(outstanding_after(&again), a("2"));
    // An intent without a snapshot has nothing to go back to.
    assert_eq!(outstanding_after(&[("a", ApplyIntent, None), ("a", ApplyCommitted, None)]), []);
}

#[test]
fn a_torn_line_costs_only_itself() {
    #[derive(Clone, Default)]
    struct Warnings(Arc<Mutex<Vec<String>>>);
    impl LogSink for Warnings {
        fn log(&self, _: LogLevel, message: &str, _: Option<&crate::Error>) {
            self.0.lock().unwrap().push(message.into());
        }
    }
    let dir = TempDir::new();
    let warnings = Warnings::default();
    let journal = JsonlJournal::new(dir.path().join("journal.jsonl"), Log::new(warnings.clone()));
    journal.append(&entry("a", JournalAction::ApplyIntent, Some("1"))).unwrap();
    journal.append(&entry("b", JournalAction::ApplyIntent, Some("2"))).unwrap();
    // The power went out in the middle of a line.
    let mut file = std::fs::OpenOptions::new().append(true).open(journal.path()).unwrap();
    file.write_all(b"{\"EntryId\":\"trunc").unwrap();
    drop(file);
    assert_eq!(journal.read_all().unwrap().len(), 2);

    // What comes next is not swallowed by the torn line.
    journal.append(&entry("c", JournalAction::ApplyIntent, Some("3"))).unwrap();
    assert_eq!(journal.read_all().unwrap().len(), 3);
    assert_eq!(journal.get_outstanding().unwrap().len(), 3);
    let last: Vec<_> = journal.read_last(2).unwrap().into_iter().map(|e| e.tweak_id).collect();
    assert_eq!(last, ["b", "c"]);
    assert!(warnings.0.lock().unwrap().iter().all(|w| w.starts_with("journal: skipping unreadable line 3 in ")));
}

#[test]
fn concurrent_appends_do_not_interleave() {
    let dir = TempDir::new();
    // Two journals over one file, as the app and the service have.
    let journals = [journal(&dir), journal(&dir)];
    std::thread::scope(|scope| {
        for i in 0..10 {
            let journal = &journals[i % 2];
            scope.spawn(move || {
                for n in 0..5 {
                    journal.append(&entry(&format!("tweak{i}.{n}"), JournalAction::ApplyCommitted, None)).unwrap();
                }
            });
        }
    });
    assert_eq!(journals[0].read_all().unwrap().len(), 50);
}

#[test]
fn a_missing_journal_is_an_empty_one() {
    let dir = TempDir::new();
    let journal = journal(&dir);
    assert!(journal.read_all().unwrap().is_empty());
    assert!(journal.read_last(5).unwrap().is_empty());
    assert!(journal.get_outstanding().unwrap().is_empty());
}

#[test]
fn a_line_written_by_0_8_1_is_read_and_written_the_same_way() {
    let line = r#"{"EntryId":"4f0c","TimestampUtc":"2026-12-17T22:34:36.1234567+00:00","TweakId":"startup:user-run:Steam","Action":"ApplyIntent","Snapshot":{"TweakId":"x","CapturedUtc":"2026-12-17T22:34:36+00:00","Data":{"prior":null}},"Options":{"level":"max"},"TargetProcessId":42,"Origin":"profile:security","Verified":true,"Error":"e","Detail":"Steam \u2192 off"}"#;
    let entry: JournalEntry = serde_json::from_str(line).unwrap();
    assert_eq!(entry.detail.as_deref(), Some("Steam → off"));
    assert_eq!(serde_json::to_string(&entry).unwrap(), line.replace("\\u2192", "→"));

    // What 0.8.1 leaves out, and what a hand edit may put in.
    let bare = r#"{"EntryId":"1","TimestampUtc":"2026-12-17T22:34:36+00:00","TweakId":"a","Action":"ApplyCommitted","Options":null,"Origin":null,"Later":1}"#;
    let entry: JournalEntry = serde_json::from_str(bare).unwrap();
    assert_eq!((entry.origin.as_str(), entry.options.len(), entry.verified), ("manual", 0, None));
}

fn only_line(record: impl FnOnce(&dyn Journal) -> Result<()>) -> JournalEntry {
    let dir = TempDir::new();
    let journal = journal(&dir);
    record(&journal).unwrap();
    // Seen in the history, never something Revert everything goes looking for.
    assert!(journal.get_outstanding().unwrap().is_empty());
    let mut entries = journal.read_all().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].snapshot, None);
    entries.remove(0)
}

fn shape(entry: &JournalEntry) -> (&str, JournalAction, &str, &str) {
    (&entry.tweak_id, entry.action, &entry.origin, entry.detail.as_deref().unwrap())
}

#[test]
fn a_startup_switch_is_recorded_and_read_back() {
    use startup_journal::*;
    let line = only_line(|j| record(j, "user-run:Steam", "Steam", false));
    let expected = ("startup:user-run:Steam", JournalAction::ApplyCommitted, "startup", "Steam → off");
    assert_eq!(shape(&line), expected);

    assert!(owns("STARTUP:machine-run:Portmaster"));
    assert!(!owns("process.persistent-priority"));
    // The name, not the id, which is a location.
    assert_eq!(name_of("startup:user-run:EADM", Some("EA Desktop → on")), "EA Desktop");
    assert_eq!(name_of("startup:user-run:Steam", None), "user-run:Steam");
    assert_eq!(name_of("whatever", Some("")), "whatever");
    assert!(was_enabled(Some("Steam → on")));
    assert!(!was_enabled(Some("Steam → off")) && !was_enabled(Some("→")) && !was_enabled(None));
}

#[test]
fn a_removal_is_recorded_and_read_back() {
    use removal_journal::*;
    let line = only_line(|j| record(j, "Discord", "Discord", 2, 1));
    let detail = "Discord — uninstalled, 2 folder(s) to the Recycle Bin, 1 registry key(s) backed up and removed";
    assert_eq!(shape(&line), ("app:Discord", JournalAction::ApplyCommitted, "uninstall", detail));

    assert_eq!(describe("X", 0, 0), "X — uninstalled, nothing left behind");
    assert_eq!(name_of("app:Discord", Some(detail)), "Discord");
    assert_eq!(name_of("app:Discord", None), "Discord");
    assert!(owns("App:x") && !owns("app-update:x"));
}

#[test]
fn updates_are_recorded_with_what_became_of_them() {
    let line = only_line(|j| {
        app_update_journal::record(j, "Valve.Steam", "Steam", "3.1", true, None, app_update_journal::ORIGIN)
    });
    let expected = ("app-update:Valve.Steam", JournalAction::ApplyCommitted, "app-update", "Steam 3.1");
    assert_eq!(shape(&line), expected);
    let line = only_line(|j| {
        app_update_journal::record(j, "x", "X", "", false, Some("no"), app_update_journal::REMOVED_ORIGIN)
    });
    assert_eq!(shape(&line), ("app-update:x", JournalAction::ApplyFailed, "windows-app-removed", "X"));
    assert_eq!(line.error.as_deref(), Some("no"));

    use windows_update_journal::*;
    let line = only_line(|j| record(j, "KB5048685", "2026-12 Update", true, None));
    let expected = ("windows-update:KB5048685", JournalAction::ApplyCommitted, "windows-update", "2026-12 Update");
    assert_eq!(shape(&line), expected);
    assert_eq!(title_for(&line.tweak_id).as_deref(), Some("Windows Update: KB5048685"));
    assert_eq!(title_for("graphics.hags"), None);
}
