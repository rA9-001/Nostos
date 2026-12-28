//! The entries of services.json and adapters.json. What they share is code; what differs is text.

use nostos_core::Result;
use nostos_core::json::from_lenient;
use nostos_core::tweak::{Evidence, Risk};
use serde::Deserialize;

use super::CategoryId;

/// A Windows service this program offers to take off Automatic start.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceTweakDefinition {
    pub id: String,
    /// The service manager's name, such as "WSearch". Not the display name.
    pub service: String,
    pub title: String,
    pub summary: String,
    #[serde(deserialize_with = "super::category")]
    pub category: CategoryId,
    pub evidence: Evidence,
    #[serde(default = "moderate")]
    pub risk: Risk,
    #[serde(default = "service")]
    pub tags: Vec<String>,
}

fn moderate() -> Risk {
    Risk::Moderate
}

fn service() -> Vec<String> {
    vec!["service".into()]
}

/// An NDIS setting that costs latency by design, set on every adapter that has it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdapterTweakDefinition {
    pub id: String,
    pub title: String,
    pub summary: String,
    /// What the vendors call the property. One an adapter does not have is skipped, never created.
    pub keywords: Vec<String>,
    /// The value to write. A string, even where it reads like a number.
    pub target: String,
    /// What to say when no adapter has any of the keywords.
    pub absent_reason: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

pub fn load_services() -> Result<Vec<ServiceTweakDefinition>> {
    from_lenient(include_str!("../../catalog/services.json"))
}

pub fn load_adapters() -> Result<Vec<AdapterTweakDefinition>> {
    from_lenient(include_str!("../../catalog/adapters.json"))
}
