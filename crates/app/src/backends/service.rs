//! The background service, over its pipe.

use std::sync::{Arc, Mutex, PoisonError};

use nostos_core::engine::BatchProgress;
use nostos_core::ipc::{
    ApplyProfileRequest, ChangeRequest, ChangeResult, JournalLine, NetworkRepairRequest, NetworkRepairResult,
    OptimizerClient, ProfileSummary, SelfUpdateRequest, SelfUpdateResult, StartupSetRequest, StartupSetResult,
    TweakStatusSummary, WindowsUpdateInstallRequest, WindowsUpdateInstallResult,
};
use nostos_core::text::contains_ignore_case;
use nostos_core::tweak::Options;
use nostos_core::{Error, ErrorKind, Result};

use super::Backend;
use crate::kit::tf;

const ORIGIN: &str = "gui";

pub struct ServiceBackend {
    client: Mutex<Arc<OptimizerClient>>,
    version: String,
}

impl ServiceBackend {
    /// Fails when the service is not there, or speaks another version of the protocol.
    pub fn connect() -> Result<Self> {
        let client = OptimizerClient::connect(OptimizerClient::TIMEOUT)?;
        let ping = client.ping()?;
        Ok(Self { client: Mutex::new(Arc::new(client)), version: ping.service_version })
    }

    fn client(&self) -> Arc<OptimizerClient> {
        self.client.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Asks, and when the connection turns out to be gone, once more over a new one: the service
    /// restarts when it updates itself. Only for reading. A change may have been made before the
    /// line went dead, so that is for the person to look at, not for this to repeat.
    fn read<T>(&self, ask: impl Fn(&OptimizerClient) -> Result<T>) -> Result<T> {
        match ask(&self.client()) {
            Err(e) if matches!(e.kind, ErrorKind::Io | ErrorKind::Unavailable) => {
                let fresh = Arc::new(OptimizerClient::connect(OptimizerClient::TIMEOUT)?);
                *self.client.lock().unwrap_or_else(PoisonError::into_inner) = fresh.clone();
                ask(&fresh)
            }
            answer => answer,
        }
    }

    /// For work that takes minutes: a connection of its own, so the one everything else goes
    /// through is not held up by it.
    fn alone<T>(run: impl FnOnce(&OptimizerClient) -> Result<T>, too_old: impl FnOnce() -> T) -> Result<T> {
        match run(&OptimizerClient::connect(OptimizerClient::TIMEOUT)?) {
            Err(e) if is_unknown_command(&e) => Ok(too_old()),
            answer => answer,
        }
    }
}

/// How a service from before a command existed answers it.
fn is_unknown_command(e: &Error) -> bool {
    contains_ignore_case(&e.to_string(), "unknown command")
}

fn request(tweak_ids: &[&str], options: &Options) -> ChangeRequest {
    ChangeRequest {
        tweak_ids: tweak_ids.iter().map(|id| id.to_string()).collect(),
        options: options.clone(),
        origin: ORIGIN.into(),
        ..Default::default()
    }
}

impl Backend for ServiceBackend {
    fn description(&self) -> String {
        tf!("connection.service", self.version.as_str())
    }

    fn is_service(&self) -> bool {
        true
    }

    fn can_apply_machine_scope(&self) -> bool {
        true
    }

    fn status(&self) -> Result<Vec<TweakStatusSummary>> {
        self.read(|c| c.status(&ChangeRequest::default()))
    }

    fn status_of(&self, tweak_id: &str, options: &Options) -> Result<Option<TweakStatusSummary>> {
        let request = request(&[tweak_id], options);
        Ok(self.read(|c| c.status(&request))?.into_iter().next())
    }

    fn apply(&self, tweak_id: &str, options: &Options, dry_run: bool) -> Result<Vec<ChangeResult>> {
        self.client().apply(&ChangeRequest { dry_run, ..request(&[tweak_id], options) })
    }

    fn revert(&self, tweak_id: &str) -> Result<Vec<ChangeResult>> {
        self.client().revert(&request(&[tweak_id], &Options::new()))
    }

    fn revert_all(&self) -> Result<Vec<ChangeResult>> {
        self.client().revert(&ChangeRequest { all: true, ..request(&[], &Options::new()) })
    }

    fn journal(&self, tail: usize) -> Result<Vec<JournalLine>> {
        self.read(|c| c.journal(tail as i32))
    }

    fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        self.read(OptimizerClient::profiles)
    }

    fn apply_profile(&self, name: &str, _progress: &dyn Fn(BatchProgress)) -> Result<Vec<ChangeResult>> {
        self.client().apply_profile(&ApplyProfileRequest { name: name.into(), dry_run: false })
    }

    fn set_startup_enabled(&self, id: &str, enabled: bool) -> Result<StartupSetResult> {
        self.client().startup_set(&StartupSetRequest { id: id.into(), enabled })
    }

    fn repair_network(&self, step: &str, adapter: Option<&str>) -> Result<NetworkRepairResult> {
        self.client().network_repair(&NetworkRepairRequest { step: step.into(), adapter: adapter.map(Into::into) })
    }

    fn install_windows_update(&self, update_id: &str) -> Result<WindowsUpdateInstallResult> {
        Self::alone(
            |client| client.windows_update_install(&WindowsUpdateInstallRequest { update_id: update_id.into() }),
            || WindowsUpdateInstallResult {
                update_id: update_id.into(),
                message: "the background service is an older build that cannot install updates".into(),
                service_too_old: true,
                ..Default::default()
            },
        )
    }

    fn install_release(&self, version: &str) -> Result<SelfUpdateResult> {
        Self::alone(
            |client| client.self_update(&SelfUpdateRequest { version: version.into() }),
            || SelfUpdateResult {
                started: false,
                message: "the background service is an older build that cannot update itself".into(),
                service_too_old: true,
            },
        )
    }
}
