use nostos_core::tweak::{Applicability, Risk, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Result, categories};
use nostos_machine::services::registry_access::{self, RegistryValueRef};
use nostos_sys::registry::{HKLM, Key, Value};

use crate::declarative::native_tweak_definitions::AdapterTweakDefinition;
use crate::snapshots::{capture_values, key_exists, restore_values};

/// The device class of every network adapter, with one subkey per adapter. Fixed by Windows.
const ADAPTERS: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";

/// Sets one NDIS advanced property, as on the Advanced tab of an adapter's properties, on every
/// adapter that has it.
///
/// Two things are easy to get wrong. The values are REG_SZ even where they are numbers: a DWORD is
/// ignored by some drivers and rejected by others, while the registry looks right. And a keyword an
/// adapter does not have is never created: to its driver that is not a setting that is off but one
/// that does not exist, and it can keep the driver from loading its configuration.
///
/// That also takes care of the vendors: Realtek has `EnableGreenEthernet` where Intel has `*EEE`,
/// a tweak names both, and each adapter gets the one it has.
pub struct NetworkAdapterTweak {
    metadata: TweakMetadata,
    keywords: Vec<String>,
    target: String,
    absent_reason: String,
}

impl NetworkAdapterTweak {
    pub fn new(definition: AdapterTweakDefinition) -> Self {
        Self {
            metadata: TweakMetadata {
                id: definition.id,
                title: definition.title,
                summary: definition.summary,
                category: categories::PING,
                risk: Risk::Moderate,
                // The driver reads this when the adapter starts. Restarting the adapter would do as
                // well, and cut the connection under whoever is using it.
                requires_reboot: true,
                tags: definition.tags,
                ..Default::default()
            },
            keywords: definition.keywords,
            target: definition.target,
            absent_reason: definition.absent_reason,
        }
    }

    /// Every keyword an adapter has right now, with its value. The pseudo-adapters that share the
    /// class have none, so they drop out by themselves.
    fn targets(&self) -> Vec<(RegistryValueRef, Value)> {
        let Some(class) = Key::open(HKLM, ADAPTERS) else { return Vec::new() };
        let mut targets = Vec::new();
        for name in class.subkeys() {
            if name.len() != 4 || !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Some(adapter) = class.subkey(&name) else { continue };
            for keyword in &self.keywords {
                if let Some(value) = adapter.get(keyword) {
                    targets.push((RegistryValueRef::new("HKLM", format!(r"{ADAPTERS}\{name}"), keyword), value));
                }
            }
        }
        targets
    }
}

impl Tweak for NetworkAdapterTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        Ok(if self.targets().is_empty() {
            // Each names the setting it looked for, so each has a key of its own.
            Applicability::no_with_key(format!("notapplicable.{}", self.metadata.id), &self.absent_reason, &[])
        } else {
            Applicability::APPLICABLE
        })
    }

    /// Partly applied is not applied: otherwise the latency depends on which adapter is in use.
    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        let targets = self.targets();
        if targets.is_empty() {
            return Ok(TweakState::unknown(&self.absent_reason));
        }
        let is_set = |v: &Value| v.as_str().is_some_and(|v| v.trim().eq_ignore_ascii_case(&self.target));
        let set = targets.iter().filter(|(_, value)| is_set(value)).count();
        Ok(TweakState::new(
            set == targets.len(),
            format!("{set} of {} adapter setting(s) at {}", targets.len(), self.target),
        ))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        capture_values(&self.metadata.id, self.targets().iter().map(|(reference, _)| reference))
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        for (reference, _) in self.targets() {
            registry_access::write(&reference, &Value::String(self.target.clone()))?;
            context.log.debug(format!("{}: set {reference} = {}", self.metadata.id, self.target));
        }
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        restore_values(snapshot, context, key_exists)
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}
