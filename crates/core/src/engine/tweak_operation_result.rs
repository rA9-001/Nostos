use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Error;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    #[default]
    Applied,
    AlreadyApplied,
    Reverted,
    NothingToRevert,
    /// Blocked before anything changed: not applicable, not elevated, conflicting, or refused.
    Skipped,
    /// Apply failed and the captured snapshot was restored.
    RolledBack,
    /// Applied, but not confirmed by reading back. Journaled and revertible.
    Unverified,
    Failed,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Where a batch has got to: reported from inside the loop that does the work, once as each
/// tweak starts and once as it finishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchProgress {
    /// 1-based position in the batch.
    pub index: usize,
    pub total: usize,
    pub tweak_id: String,
    /// `None` while it is running.
    pub outcome: Option<Outcome>,
}

impl BatchProgress {
    pub fn is_running(&self) -> bool {
        self.outcome.is_none()
    }
}

#[derive(Clone, Debug)]
pub struct TweakOperationResult {
    pub tweak_id: String,
    pub outcome: Outcome,
    pub message: String,
    pub requires_reboot: bool,
    pub error: Option<Error>,
}

impl TweakOperationResult {
    pub fn new(tweak_id: impl Into<String>, outcome: Outcome, message: impl Into<String>) -> Self {
        Self { tweak_id: tweak_id.into(), outcome, message: message.into(), requires_reboot: false, error: None }
    }

    pub fn reboot(mut self, requires_reboot: bool) -> Self {
        self.requires_reboot = requires_reboot;
        self
    }

    pub fn because(mut self, error: Error) -> Self {
        self.error = Some(error);
        self
    }

    /// True for everything that is not an error. A skip is a deliberate, explained decision.
    pub fn is_success(&self) -> bool {
        !matches!(self.outcome, Outcome::Failed | Outcome::RolledBack)
    }

    /// True when the machine actually changed.
    pub fn changed_something(&self) -> bool {
        matches!(self.outcome, Outcome::Applied | Outcome::Reverted | Outcome::Unverified)
    }
}
