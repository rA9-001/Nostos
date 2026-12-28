//! Startup entries switched on or off. A committed line with no intent, so Revert everything
//! never turns a program back on months later as a side effect of undoing something else.

use super::{Journal, JournalAction, JournalEntry};
use crate::Result;
use crate::text::strip_prefix_ignore_case;

pub const ID_PREFIX: &str = "startup:";
pub const ORIGIN: &str = "startup";

pub fn owns(tweak_id: &str) -> bool {
    strip_prefix_ignore_case(tweak_id, ID_PREFIX).is_some()
}

/// The program's name, recovered from a line this wrote. It is carried in the detail because an
/// id is a location ("user-run:Steam") and the reader wants the program.
pub fn name_of<'a>(tweak_id: &'a str, detail: Option<&'a str>) -> &'a str {
    match detail.and_then(|d| d.split_once('→')) {
        Some((name, _)) if !name.is_empty() => name.trim(),
        _ => strip_prefix_ignore_case(tweak_id, ID_PREFIX).unwrap_or(tweak_id),
    }
}

/// True when the line records an entry being switched on rather than off.
pub fn was_enabled(detail: Option<&str>) -> bool {
    detail.is_some_and(|d| d.len() >= 2 && d.as_bytes()[d.len() - 2..].eq_ignore_ascii_case(b"on"))
}

pub fn record(journal: &dyn Journal, entry_id: &str, name: &str, enabled: bool) -> Result<()> {
    journal.append(&JournalEntry {
        detail: Some(format!("{name} → {}", if enabled { "on" } else { "off" })),
        ..JournalEntry::bare(format!("{ID_PREFIX}{entry_id}"), JournalAction::ApplyCommitted, ORIGIN)
    })
}
