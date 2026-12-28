use nostos_core::tweak::{Risk, Tweak, TweakContext, TweakMetadata, TweakSnapshot, TweakState};
use nostos_core::{Result, categories};
use nostos_machine::services::registry_access::{self, RegistryValueRef};
use nostos_net::network::tcp_stack::{self, PARAMETERS_KEY};

use crate::snapshots::{capture_values, restore_values};

/// Removes TCP registry values that tuning tools wrote for Windows XP. A clean install has none of
/// them: Windows has sized the window itself since Vista, and a value that pins it only ever pins it
/// lower than a modern line needs.
pub struct LegacyTcpCleanupTweak {
    metadata: TweakMetadata,
}

impl Default for LegacyTcpCleanupTweak {
    fn default() -> Self {
        Self {
            metadata: TweakMetadata {
                id: "network.legacy-tcp-cleanup".into(),
                title: "Remove old TCP tuning values".into(),
                summary: "Deletes TcpWindowSize, GlobalMaxTcpWindowSize, DefaultTTL, SackOpts, TcpMaxDupAcks and a \
                          disabled EnablePMTUDiscovery from the TCP settings, where tuning tools for Windows XP put \
                          them. Windows has managed all of these itself since Vista, and a value pinned by hand is \
                          only ever worse on a modern line."
                    .into(),
                category: categories::PING,
                // Back to Windows' defaults, but rated like everything else that needs a restart.
                risk: Risk::Moderate,
                // The TCP driver reads these when it starts.
                requires_reboot: true,
                tags: ["network", "tcp", "cleanup"].map(Into::into).to_vec(),
                ..Default::default()
            },
        }
    }
}

fn present() -> Vec<RegistryValueRef> {
    tcp_stack::legacy_present().into_iter().map(|name| RegistryValueRef::new("HKLM", PARAMETERS_KEY, name)).collect()
}

impl Tweak for LegacyTcpCleanupTweak {
    fn metadata(&self) -> &TweakMetadata {
        &self.metadata
    }

    fn read(&self, _: &TweakContext) -> Result<TweakState> {
        let present = tcp_stack::legacy_present();
        let shown = if present.is_empty() { "none present".into() } else { present.join(", ") };
        Ok(TweakState::new(present.is_empty(), shown))
    }

    fn capture(&self, _: &TweakContext) -> Result<TweakSnapshot> {
        capture_values(&self.metadata.id, &present())
    }

    fn apply(&self, context: &TweakContext) -> Result<()> {
        for reference in present() {
            registry_access::delete_value(&reference)?;
            context.log.debug(format!("{}: deleted {}", self.metadata.id, reference.name));
        }
        tcp_stack::invalidate();
        Ok(())
    }

    fn revert(&self, snapshot: &TweakSnapshot, context: &TweakContext) -> Result<()> {
        let result = restore_values(snapshot, context, |_| true);
        tcp_stack::invalidate();
        result
    }

    fn verify(&self, context: &TweakContext) -> Result<bool> {
        Ok(self.read(context)?.is_applied)
    }
}
