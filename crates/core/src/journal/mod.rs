//! The append-only change log: the single source of truth for what this program has done to this
//! machine, and the only input Revert everything needs.

pub mod app_update_journal;
pub mod jsonl_journal;
pub mod removal_journal;
pub mod startup_journal;
pub mod windows_update_journal;

pub use jsonl_journal::JsonlJournal;

use serde::{Deserialize, Deserializer, Serialize};

use crate::id::new_id;
use crate::json::null_default;
use crate::tweak::{Options, TweakContext, TweakSnapshot};
use crate::{Result, Timestamp};

pub trait Journal: Send + Sync {
    fn append(&self, entry: &JournalEntry) -> Result<()>;

    fn read_all(&self) -> Result<Vec<JournalEntry>>;

    /// The newest `count` entries, oldest first.
    fn read_last(&self, count: usize) -> Result<Vec<JournalEntry>> {
        let mut entries = self.read_all()?;
        entries.drain(..entries.len().saturating_sub(count));
        Ok(entries)
    }

    /// Tweaks applied and not yet reverted, with the snapshot needed to undo them. Replays the
    /// log rather than keeping a "current state" file, so a torn write costs at most the last
    /// entry instead of the ability to restore the machine.
    fn get_outstanding(&self) -> Result<Outstanding>;
}

/// Un-reverted changes in the order they were made. Ids compare without case.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outstanding(pub Vec<(String, TweakSnapshot)>);

impl Outstanding {
    pub fn get(&self, tweak_id: &str) -> Option<&TweakSnapshot> {
        self.0.iter().find(|(id, _)| id.eq_ignore_ascii_case(tweak_id)).map(|(_, snapshot)| snapshot)
    }

    pub fn contains(&self, tweak_id: &str) -> bool {
        self.get(tweak_id).is_some()
    }
}

impl std::ops::Deref for Outstanding {
    type Target = [(String, TweakSnapshot)];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// Lifecycle of a change, written in order. The intent goes to disk before the machine is
/// touched: if the power goes out mid-apply, the prior value is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum JournalAction {
    /// Prior value captured, change about to be made.
    ApplyIntent,
    ApplyCommitted,
    /// The tweak stays outstanding: a partial apply is still a change.
    ApplyFailed,
    RevertCommitted,
    RevertFailed,
}

impl std::fmt::Display for JournalAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

/// One line of the log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct JournalEntry {
    pub entry_id: String,
    pub timestamp_utc: Timestamp,
    pub tweak_id: String,
    pub action: JournalAction,
    /// The prior value. Carried on `ApplyIntent` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<TweakSnapshot>,
    #[serde(default, deserialize_with = "null_default")]
    pub options: Options,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_process_id: Option<u32>,
    /// Where the change came from: "manual", "profile:security", "reconcile".
    #[serde(default = "manual", deserialize_with = "or_manual")]
    pub origin: String,
    /// Whether Verify confirmed the change. `None` when it was not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// For a person, e.g. "SystemResponsiveness 20 -> 10".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

fn manual() -> String {
    "manual".into()
}

fn or_manual<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_else(manual))
}

impl JournalEntry {
    /// A line about a tweak, stamped now. The rest is filled in with `..`.
    pub fn create(tweak_id: &str, action: JournalAction, context: &TweakContext, origin: &str) -> Self {
        Self {
            options: context.options.clone(),
            target_process_id: context.target_process_id,
            ..Self::bare(tweak_id.into(), action, origin)
        }
    }

    /// A line about something other than a tweak. With no intent and no snapshot before it, it
    /// shows in the history and Revert everything never goes looking for it.
    pub(crate) fn bare(tweak_id: String, action: JournalAction, origin: &str) -> Self {
        Self {
            entry_id: new_id(),
            timestamp_utc: Timestamp::now(),
            tweak_id,
            action,
            snapshot: None,
            options: Options::new(),
            target_process_id: None,
            origin: origin.into(),
            verified: None,
            error: None,
            detail: None,
        }
    }
}

fn committed_or_failed(succeeded: bool) -> JournalAction {
    if succeeded { JournalAction::ApplyCommitted } else { JournalAction::ApplyFailed }
}

#[cfg(test)]
mod tests;
