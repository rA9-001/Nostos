//! Programs updated, installed or removed through winget and the Store. There is no prior value
//! to put back once the old version is gone, so Revert everything leaves these lines alone.

use super::{Journal, JournalEntry, committed_or_failed};
use crate::Result;
use crate::text::strip_prefix_ignore_case;

pub const ID_PREFIX: &str = "app-update:";
pub const ORIGIN: &str = "app-update";
/// A program installed new from the Install view.
pub const INSTALL_ORIGIN: &str = "app-install";
/// A Windows app removed, or brought back from the Store, from the Windows apps view.
pub const REMOVED_ORIGIN: &str = "windows-app-removed";
pub const RESTORED_ORIGIN: &str = "windows-app-restored";

pub fn owns(tweak_id: &str) -> bool {
    strip_prefix_ignore_case(tweak_id, ID_PREFIX).is_some()
}

/// `name` is what History shows, `version` the one it was updated to or tried to be (may be
/// empty), `origin` one of the constants above.
pub fn record(
    journal: &dyn Journal,
    package_id: &str,
    name: &str,
    version: &str,
    succeeded: bool,
    error: Option<&str>,
    origin: &str,
) -> Result<()> {
    let detail = if version.is_empty() { name.into() } else { format!("{name} {version}") };
    journal.append(&JournalEntry {
        detail: Some(detail),
        error: error.map(Into::into),
        ..JournalEntry::bare(format!("{ID_PREFIX}{package_id}"), committed_or_failed(succeeded), origin)
    })
}
