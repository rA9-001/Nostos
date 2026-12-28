use nostos_core::tweak::{Applicability, Risk, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Result, categories};
use nostos_sys::registry::{HKLM, Key};

use super::INTERFACES;
use crate::retired_tweak::no_longer_offered;
use crate::snapshots::{key_exists, restore_values};

/// Turned off delayed acknowledgements and Nagle's algorithm on every network interface. Retired,
/// so what is left is reading and undoing it.
pub struct TcpLatencyTweak {
    metadata: TweakMetadata,
}

impl Default for TcpLatencyTweak {
    fn default() -> Self {
        Self {
            metadata: TweakMetadata {
                id: "network.tcp-latency".into(),
                title: "Send small TCP packets immediately".into(),
                summary: "Turns off delayed acknowledgements and Nagle coalescing on every network adapter, so a \
                          game's small, frequent TCP writes go out at once instead of waiting to be batched."
                    .into(),
                category: categories::PING,
                risk: Risk::Moderate,
                requires_reboot: true,
                tags: ["tcp", "nagle", "latency"].map(Into::into).to_vec(),
                ..Default::default()
            },
        }
    }
}

/// For each interface, whether both values are set.
fn interfaces() -> Vec<bool> {
    let Some(interfaces) = Key::open(HKLM, INTERFACES) else {
        return Vec::new();
    };
    let is_set = |interface: &Key| ["TcpAckFrequency", "TCPNoDelay"].iter().all(|v| interface.dword(v) == Some(1));
    interfaces.subkeys().iter().map(|name| interfaces.subkey(name).as_ref().is_some_and(is_set)).collect()
}

impl Tweak for TcpLatencyTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn check_applicability(&self, _: &TweakContext) -> Result<Applicability> {
        Ok(if interfaces().is_empty() {
            let reason = "no network interfaces are registered on this machine";
            Applicability::no_with_key("notapplicable.nointerfaces", reason, &[])
        } else {
            Applicability::APPLICABLE
        })
    }

    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        let interfaces = interfaces();
        if interfaces.is_empty() {
            return Ok(TweakState::unknown("no network interfaces found"));
        }
        let set = interfaces.iter().filter(|set| **set).count();
        Ok(TweakState::new(
            set == interfaces.len(),
            format!("{set} of {} adapter(s) set to send immediately", interfaces.len()),
        ))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        no_longer_offered(&self.metadata.id)
    }

    fn apply(&self, _: &TweakContext) -> Result<()> {
        no_longer_offered(&self.metadata.id)
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        restore_values(snapshot, context, key_exists)
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}
