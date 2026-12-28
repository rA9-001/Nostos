//! Windows updates installed. History shows what and when; an installed update has no prior value
//! this program could put back, so Revert everything leaves it alone.

use super::{Journal, JournalEntry, committed_or_failed};
use crate::Result;
use crate::text::strip_prefix_ignore_case;

pub const ID_PREFIX: &str = "windows-update:";
pub const ORIGIN: &str = "windows-update";

pub fn owns(tweak_id: &str) -> bool {
    strip_prefix_ignore_case(tweak_id, ID_PREFIX).is_some()
}

/// "Windows Update: KB5048685", for History. `None` when the id is not one of these.
pub fn title_for(tweak_id: &str) -> Option<String> {
    strip_prefix_ignore_case(tweak_id, ID_PREFIX).map(|label| format!("Windows Update: {label}"))
}

/// `label` is the KB number when the update has one, otherwise its update id.
pub fn record(journal: &dyn Journal, label: &str, title: &str, succeeded: bool, error: Option<&str>) -> Result<()> {
    journal.append(&JournalEntry {
        detail: Some(title.into()),
        error: error.map(Into::into),
        ..JournalEntry::bare(format!("{ID_PREFIX}{label}"), committed_or_failed(succeeded), ORIGIN)
    })
}
