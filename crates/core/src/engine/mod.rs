//! Applying and reverting tweaks.

mod tweak_engine;
mod tweak_operation_result;
mod tweak_registry;

pub use tweak_engine::TweakEngine;
pub use tweak_operation_result::{BatchProgress, Outcome, TweakOperationResult};
pub use tweak_registry::{Resolver, TweakRegistry};

use serde::{Deserialize, Serialize};

use crate::json::null_default;
use crate::tweak::{Applicability, Options, TweakMetadata, TweakState};

/// A tweak plus the parameters to apply it with. What a profile is made of.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TweakSelection {
    pub tweak_id: String,
    #[serde(default, deserialize_with = "null_default", skip_serializing_if = "Options::is_empty")]
    pub options: Options,
}

impl TweakSelection {
    pub fn new(tweak_id: impl Into<String>) -> Self {
        Self { tweak_id: tweak_id.into(), options: Options::new() }
    }

    pub fn with_options(tweak_id: impl Into<String>, options: Options) -> Self {
        Self { tweak_id: tweak_id.into(), options }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TweakStatus {
    pub metadata: TweakMetadata,
    /// Read from the machine just now.
    pub state: TweakState,
    /// True when the journal holds an un-reverted snapshot for this tweak.
    pub is_managed_by_us: bool,
    pub applicability: Applicability,
}

#[cfg(test)]
mod tests;
