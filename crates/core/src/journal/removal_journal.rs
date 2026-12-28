//! Programs uninstalled. Visible in the history, never something Revert everything would try to
//! put back: folders went to the Recycle Bin and keys were exported to .reg files, and that is
//! where the undo is.

use super::{Journal, JournalAction, JournalEntry};
use crate::Result;
use crate::text::strip_prefix_ignore_case;

pub const ID_PREFIX: &str = "app:";
pub const ORIGIN: &str = "uninstall";

pub fn owns(tweak_id: &str) -> bool {
    strip_prefix_ignore_case(tweak_id, ID_PREFIX).is_some()
}

/// The program's name, recovered from a line this wrote. Falls back to the raw id.
pub fn name_of<'a>(tweak_id: &'a str, detail: Option<&'a str>) -> &'a str {
    match detail.filter(|d| !d.is_empty()) {
        Some(text) => match text.split_once('—') {
            Some((name, _)) if !name.is_empty() => name.trim(),
            _ => text.trim(),
        },
        None => strip_prefix_ignore_case(tweak_id, ID_PREFIX).unwrap_or(tweak_id),
    }
}

/// What was removed and what the sweep did.
pub fn describe(name: &str, folders_recycled: usize, keys_removed: usize) -> String {
    let mut parts = Vec::with_capacity(2);
    if folders_recycled > 0 {
        parts.push(format!("{folders_recycled} folder(s) to the Recycle Bin"));
    }
    if keys_removed > 0 {
        parts.push(format!("{keys_removed} registry key(s) backed up and removed"));
    }
    let swept = if parts.is_empty() { "nothing left behind".into() } else { parts.join(", ") };
    format!("{name} — uninstalled, {swept}")
}

pub fn record(
    journal: &dyn Journal,
    app_id: &str,
    name: &str,
    folders_recycled: usize,
    keys_removed: usize,
) -> Result<()> {
    journal.append(&JournalEntry {
        detail: Some(describe(name, folders_recycled, keys_removed)),
        ..JournalEntry::bare(format!("{ID_PREFIX}{app_id}"), JournalAction::ApplyCommitted, ORIGIN)
    })
}
