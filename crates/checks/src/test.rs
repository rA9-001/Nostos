//! Shared by the tests of this crate.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use nostos_core::Timestamp;
use nostos_core::localization::{Arg, Language, format, get, get_or, keys, set_language};

use crate::system_check::system_checks::{ALLOWED_SETTINGS, CheckActionKind, CheckResult, CheckStatus};

pub const DAY: Duration = Duration::from_secs(86_400);
pub const MINUTE: Duration = Duration::from_secs(60);

pub fn at(text: &str) -> Timestamp {
    Timestamp::parse(text).unwrap()
}

/// The language is one for the whole program, so tests that read text take turns.
fn turn() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn in_english(check: impl FnOnce()) {
    let _turn = turn();
    set_language(Language::English);
    check();
}

pub fn in_each_language(check: impl Fn()) {
    let _turn = turn();
    for language in Language::ALL {
        set_language(language);
        check();
    }
    set_language(Language::English);
}

pub fn only<'a>(results: &'a [CheckResult], id: &str) -> &'a CheckResult {
    let found: Vec<_> = results.iter().filter(|r| r.id == id).collect();
    assert_eq!(found.len(), 1, "{id}");
    found[0]
}

pub fn ids(results: &[CheckResult]) -> Vec<&str> {
    results.iter().map(|r| r.id.as_str()).collect()
}

pub fn text(arg: &Arg) -> &str {
    match arg {
        Arg::Text(t) => t,
        other => panic!("{other:?} is not a text"),
    }
}

/// Every sentence of every result is there and has all its values, in both languages, and
/// whatever `needs_fix` says how. The bug this exists for: a sentence expecting its numbers in
/// other positions than the rule passed them, which shows the reader "{0} Hz at {2}".
pub fn assert_reads_well(results: &[CheckResult], needs_fix: fn(&CheckResult) -> bool) {
    in_each_language(|| {
        for r in results {
            let words = r.words();
            let mut keys = vec![r.title_key(), r.why_key(), r.finding_key()];
            if !get_or(&r.fix_key(), "").is_empty() {
                keys.push(r.fix_key());
            } else {
                assert!(!needs_fix(r), "{} is missing", r.fix_key());
            }
            for key in keys {
                let text = format(&key, &words);
                assert!(text != key && !text.contains(['{', '@']) && !text.contains("problem."), "{key}: {text}");
            }
        }
    });
}

pub fn is_not_fine(r: &CheckResult) -> bool {
    matches!(r.status, CheckStatus::Problem | CheckStatus::Consider)
}

/// Every button has its label, and opens nothing the page is not allowed to open.
pub fn assert_buttons_work(results: &[CheckResult]) {
    in_each_language(|| {
        for action in results.iter().filter_map(|r| r.action) {
            assert_ne!(get(action.label_key), action.label_key);
            match action.kind {
                CheckActionKind::OpenSettings => {
                    assert!(ALLOWED_SETTINGS.contains(&action.target), "{}", action.target)
                }
                CheckActionKind::OpenWeb => assert!(action.target.starts_with("https://")),
                _ => {}
            }
        }
    });
}

/// Every finding written in the string table for ids that pass `wanted` is one of the results.
pub fn assert_every_sentence_is_reached(results: &[CheckResult], wanted: impl Fn(&str) -> bool) {
    let reached: Vec<_> = results.iter().map(CheckResult::finding_key).collect();
    let missed: Vec<_> = keys(Language::English)
        .filter(|k| k.strip_prefix("check.").is_some_and(&wanted))
        .filter(|k| ![".title", ".why", ".fix"].iter().any(|end| k.ends_with(end)))
        .filter(|k| !reached.iter().any(|r| r == k))
        .collect();
    assert_eq!(missed, Vec::<&str>::new());
}

/// A folder of its own for one test, removed afterwards.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("nostos-checks-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.path().join(name)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
