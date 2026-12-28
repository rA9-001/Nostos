use nostos_core::tweak::{Evidence, Risk, TweakLifetime, TweakScope};
use nostos_core::{Error, Result};
use nostos_machine::services::registry_access::{self, RegistryValueKind, RegistryValueRef};
use nostos_sys::registry::Value;
use serde::Deserialize;

use super::CategoryId;

/// A tweak that only writes registry values: one object in registry.json.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegistryTweakDefinition {
    pub id: String,
    pub title: String,
    pub summary: String,
    #[serde(deserialize_with = "super::category")]
    pub category: CategoryId,
    #[serde(default)]
    pub scope: TweakScope,
    #[serde(default)]
    pub lifetime: TweakLifetime,
    /// Never defaulted, like the evidence: silence must not be read as the flattering answer.
    pub risk: Risk,
    pub evidence: Evidence,
    #[serde(default)]
    pub requires_reboot: bool,
    /// True for a machine-wide tweak when the file does not say.
    pub requires_elevation: Option<bool>,
    /// The Windows build the setting arrived in. 0 for any.
    #[serde(default)]
    pub min_build: i32,
    /// Only makes things worse on battery.
    #[serde(default)]
    pub desktop_only: bool,
    /// A Windows Update for Business policy. Home accepts the value and never reads it, so there
    /// the tweak would apply, verify and change nothing.
    #[serde(default)]
    pub pro_only: bool,
    pub overridden_by: Option<PolicyOverride>,
    pub values: Vec<RegistryValueSpec>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub conflicts_with: Vec<String>,
    #[serde(default)]
    pub choices: Vec<RegistryChoiceDefinition>,
}

/// One registry value a tweak sets.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "RawValueSpec")]
pub struct RegistryValueSpec {
    pub reference: RegistryValueRef,
    pub value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawValueSpec {
    hive: String,
    key: String,
    /// Empty for the key's default value.
    #[serde(default)]
    name: String,
    #[serde(default = "dword")]
    kind: RegistryValueKind,
    /// As text. A DWORD may be decimal or `0x` hex.
    value: String,
}

fn dword() -> RegistryValueKind {
    RegistryValueKind::DWord
}

impl TryFrom<RawValueSpec> for RegistryValueSpec {
    type Error = Error;

    fn try_from(raw: RawValueSpec) -> Result<Self> {
        let value = registry_access::decode(&raw.value, raw.kind)?;
        Ok(Self { reference: RegistryValueRef { hive: raw.hive, sub_key: raw.key, name: raw.name }, value })
    }
}

/// A setting the user picks, with what each option writes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryChoiceDefinition {
    pub id: String,
    pub title: String,
    pub description: String,
    /// The option used when nobody picked one.
    pub default: String,
    pub options: Vec<RegistryChoiceOptionDefinition>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryChoiceOptionDefinition {
    pub id: String,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub recommended: bool,
    /// Written on top of the tweak's own values. None at all is fine: "leave it alone" is a choice.
    #[serde(default)]
    pub values: Vec<RegistryValueSpec>,
}

/// A Group Policy value that takes a setting out of the user's hands.
///
/// While such a policy is in force Windows refuses every write to the value behind the setting,
/// not through permissions but in a kernel callback, so nothing shows it beforehand. A tweak that
/// names its policy says it is not applicable instead of offering a button that cannot work.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PolicyOverride {
    pub hive: String,
    pub key: String,
    pub name: String,
    /// The value that takes the setting over. Without one, any value does.
    pub when_value: Option<String>,
    /// Where a reader finds the policy.
    pub describe: String,
}

impl PolicyOverride {
    /// Read each time it is asked: a policy can come and go while the program runs.
    pub fn is_in_force(&self) -> Result<bool> {
        let current = registry_access::read(&RegistryValueRef::new(&*self.hive, &*self.key, &*self.name))?;
        Ok(current.is_some_and(|value| {
            let wanted = self.when_value.as_deref();
            wanted.is_none_or(|wanted| registry_access::encode(&value).eq_ignore_ascii_case(wanted))
        }))
    }
}

pub fn load_embedded() -> Result<Vec<RegistryTweakDefinition>> {
    nostos_core::json::from_lenient(include_str!("../../catalog/registry.json"))
}
