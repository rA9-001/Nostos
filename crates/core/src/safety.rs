//! The checks between "apply" and the machine.

use crate::tweak::TweakMetadata;
use crate::{Cancel, Result};

/// Whether this process runs elevated, behind a trait so the engine is testable anywhere.
pub trait PrivilegeCheck: Send + Sync {
    fn is_elevated(&self) -> bool;
}

pub struct AlwaysElevated;

impl PrivilegeCheck for AlwaysElevated {
    fn is_elevated(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafetyClearance {
    /// False stops the apply before anything is touched.
    pub allowed: bool,
    /// Shown to the user when refused.
    pub reason: Option<String>,
}

impl SafetyClearance {
    pub const ALLOW: Self = Self { allowed: true, reason: None };

    pub fn refuse(reason: impl Into<String>) -> Self {
        Self { allowed: false, reason: Some(reason.into()) }
    }
}

/// Runs before a batch of changes and can refuse it. The Windows one takes a restore point.
///
/// There is deliberately no "after" hook: its only use was an auto-revert timer, and nothing
/// undoes a change any more unless a person asks for it.
pub trait SafetyGate: Send + Sync {
    fn before_batch(&self, batch: &[&TweakMetadata], cancel: &Cancel) -> Result<SafetyClearance>;
}

pub struct PermissiveSafetyGate;

impl SafetyGate for PermissiveSafetyGate {
    fn before_batch(&self, _: &[&TweakMetadata], _: &Cancel) -> Result<SafetyClearance> {
        Ok(SafetyClearance::ALLOW)
    }
}
