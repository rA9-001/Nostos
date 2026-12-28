//! Everything the service actually does: answer the control pipe, and put back what Windows has
//! quietly reset. It knows nothing about the Service Control Manager, so the same daemon runs in
//! the foreground under `--console`.
//!
//! Nothing here undoes a change on its own: there is no timer that waits for somebody to confirm
//! that the PC still works. Nothing lists processes or reacts to a game starting either; the
//! service sleeps while you play.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::thread;
use std::time::Duration;

use nostos_core::engine::{Outcome, TweakEngine, TweakOperationResult, TweakSelection};
use nostos_core::ipc::*;
use nostos_core::journal::{Journal, JsonlJournal, startup_journal};
use nostos_core::log::Log;
use nostos_core::tweak::{TweakContext, TweakScope};
use nostos_core::updates::current_version;
use nostos_core::{Cancel, Error, Result, Timestamp, paths, profiles};
use nostos_machine::services::system_info::WindowsPrivilegeCheck;
use nostos_machine::services::system_restore_safety_gate::SystemRestoreSafetyGate;
use nostos_machine::services::{startup_items, startup_wire};
use nostos_net::network::network_repair::{self, RepairStep};
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use nostos_system::updates::transport;
use nostos_system::windows_update::windows_update_client;
use nostos_tweaks::catalog_factory;
use nostos_tweaks::native::app_made_changes;
use serde::de::DeserializeOwned;

use crate::control_pipe_server::ControlPipeServer;
use crate::{security, self_updater};

/// NVIDIA driver settings and per-game settings are changed by the app, as the signed-in user,
/// the way NVIDIA's own control panel does it. Whether the driver behaves the same for SYSTEM is
/// not established, and a per-game setting put back here would land in SYSTEM's own registry.
const DRIVER_CHANGES_REFUSAL: &str =
    "NVIDIA driver profile changes and per-game settings are made by the app, not by the service";

const USER_SCOPED_REFUSAL: &str = "this tweak belongs to one user's account, so the window makes it, not the service";

pub struct OptimizerDaemon {
    configuration: ServiceConfiguration,
    log: Log,
    engine: TweakEngine,
    journal: Arc<dyn Journal>,
    profiles: PathBuf,
    /// This runs as LocalSystem, whose HKCU is not the user's. What belongs to the user is then
    /// refused: it would appear to succeed, and even pass its check, without the user ever seeing it.
    is_system: bool,
    /// Held while tweaks change, so that a check for drift never meets a change half made, and
    /// takes for drift what somebody is just reverting.
    changing: Mutex<()>,
    updating: Mutex<()>,
    /// Log every request.
    pub verbose: bool,
}

impl OptimizerDaemon {
    pub fn new(configuration: ServiceConfiguration, log: Log) -> Result<Self> {
        paths::ensure_created()?;
        let journal: Arc<dyn Journal> = Arc::new(JsonlJournal::new(paths::journal_path(), log.clone()));
        let engine = TweakEngine::new(catalog_factory::create_registry()?, journal.clone())
            .with_privileges(WindowsPrivilegeCheck)
            .with_gate(SystemRestoreSafetyGate::new(log.clone()))
            .with_log(log.clone());
        Ok(Self {
            configuration,
            log,
            engine,
            journal,
            profiles: paths::profiles_directory(),
            is_system: security::is_system(),
            changing: Mutex::new(()),
            updating: Mutex::new(()),
            verbose: false,
        })
    }

    /// Runs until it is cancelled, and lets requests that are under way finish first.
    pub fn run(&self, pipe_name: &str, stopping: &Cancel) -> Result<()> {
        self.log.info(format!(
            "starting v{}, catalog has {} tweaks",
            current_version(),
            self.engine.registry.all().len()
        ));
        self.log.info(format!("running as {}", security::current_account()));

        let server = ControlPipeServer::new(pipe_name, &self.configuration, self.log.clone(), self.verbose)?;
        let handler = |request: &IpcRequest| self.handle(request, stopping);
        thread::scope(|scope| {
            scope.spawn(|| server.run(&handler));
            self.reconcile_until(stopping);
            server.stop();
        });
        self.log.info("stopped");
        Ok(())
    }

    fn reconcile_until(&self, stopping: &Cancel) {
        let minutes = self.configuration.reconcile_minutes.clamp(1, 24 * 60);
        let interval = Duration::from_secs(minutes as u64 * 60);
        loop {
            match self.reconcile(stopping) {
                Ok(results) => {
                    for r in results {
                        self.log.warn(format!("reconcile: {} had drifted, re-applied: {}", r.tweak_id, r.message));
                    }
                }
                Err(e) if e.is_cancelled() => return,
                Err(e) => self.log.error("reconcile failed", Some(&e)),
            }
            if stopping.sleep(interval) {
                return;
            }
        }
    }

    fn reconcile(&self, cancel: &Cancel) -> Result<Vec<TweakOperationResult>> {
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        let context = TweakContext { log: self.log.clone(), ..Default::default() };
        self.engine.reconcile(&context, Some(&|id| self.refusal(id).is_none()), cancel)
    }

    // -------------------------------------------------------------- requests

    fn handle(&self, request: &IpcRequest, cancel: &Cancel) -> Result<IpcResponse> {
        let id = &request.id;
        Ok(match request.command.as_str() {
            commands::PING => IpcResponse::success(id, &self.ping()?),
            commands::STATUS => IpcResponse::success(id, &self.status(request.payload_as()?, cancel)?),
            commands::APPLY => IpcResponse::success(id, &self.apply(required(request)?, cancel)?),
            commands::REVERT => IpcResponse::success(id, &self.revert(required(request)?, cancel)?),
            commands::JOURNAL => IpcResponse::success(id, &self.journal(request.payload_as()?)?),
            commands::PROFILES => IpcResponse::success(id, &self.list_profiles()?),
            commands::APPLY_PROFILE => IpcResponse::success(id, &self.apply_profile(&required(request)?, cancel)?),
            commands::STARTUP_SET => IpcResponse::success(id, &self.set_startup(required(request)?)),
            commands::NETWORK_REPAIR => IpcResponse::success(id, &self.repair_network(required(request)?)),
            commands::PROGRAM_RUNS => {
                IpcResponse::success(id, &program_runs(&nostos_sys::paths::windows().join("Prefetch")))
            }
            commands::WINDOWS_UPDATE_INSTALL => {
                IpcResponse::success(id, &self.install_windows_update(&required(request)?)?)
            }
            commands::SELF_UPDATE => IpcResponse::success(id, &self.update_itself(&required(request)?, cancel)?),
            unknown => IpcResponse::failure(id, format!("unknown command '{unknown}'")),
        })
    }

    fn ping(&self) -> Result<PingResult> {
        Ok(PingResult {
            protocol_version: PROTOCOL_VERSION,
            service_version: current_version().to_string(),
            process_id: std::process::id(),
            catalog_size: self.engine.registry.all().len(),
            outstanding_changes: self.journal.get_outstanding()?.len(),
        })
    }

    fn status(&self, request: Option<ChangeRequest>, cancel: &Cancel) -> Result<Vec<TweakStatusSummary>> {
        let request = request.unwrap_or_default();
        let subset: Vec<_> = request.tweak_ids.iter().map(|id| self.engine.registry.get(id)).collect::<Result<_>>()?;
        let subset = (!subset.is_empty()).then_some(&subset[..]);
        let statuses = self.engine.get_status(subset, &self.context(&request), cancel)?;
        Ok(statuses.into_iter().map(Into::into).collect())
    }

    fn apply(&self, request: ChangeRequest, cancel: &Cancel) -> Result<Vec<ChangeResult>> {
        let selections =
            request.tweak_ids.iter().map(|id| TweakSelection::with_options(id, request.options.clone())).collect();
        self.apply_allowed(selections, &request, cancel)
    }

    /// Those this service may not change come first in the answer, each with the reason.
    fn apply_allowed(
        &self,
        mut selections: Vec<TweakSelection>,
        request: &ChangeRequest,
        cancel: &Cancel,
    ) -> Result<Vec<ChangeResult>> {
        let mut results = Vec::new();
        selections.retain(|selection| match self.refusal(&selection.tweak_id) {
            Some(why) => {
                results.push(ChangeResult::new(&selection.tweak_id, Outcome::Skipped, why));
                false
            }
            None => true,
        });
        if !selections.is_empty() {
            let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
            let applied = self.engine.apply_many(&selections, &self.context(request), &request.origin, None, cancel)?;
            results.extend(applied.into_iter().map(ChangeResult::from));
        }
        Ok(results)
    }

    /// Why this service leaves a tweak alone. Asked before everything it does to one, undoing and
    /// repairing included: as SYSTEM it would read and write SYSTEM's own settings, find the prior
    /// value there, and the journal would say the user's was put back.
    fn refusal(&self, tweak_id: &str) -> Option<&'static str> {
        if app_made_changes::owns(tweak_id) {
            return Some(DRIVER_CHANGES_REFUSAL);
        }
        let is_users = |id| self.engine.registry.find(id).is_some_and(|t| t.metadata().scope == TweakScope::User);
        (self.is_system && is_users(tweak_id)).then_some(USER_SCOPED_REFUSAL)
    }

    fn revert(&self, request: ChangeRequest, cancel: &Cancel) -> Result<Vec<ChangeResult>> {
        let context = self.context(&request);
        let _changing = self.changing.lock().unwrap_or_else(PoisonError::into_inner);
        if request.all {
            // The app reverts the rest itself, as the user.
            let ours = |id: &str| self.refusal(id).is_none();
            let results = self.engine.revert_all(&context, &request.origin, Some(&ours), cancel)?;
            return Ok(results.into_iter().map(Into::into).collect());
        }
        let revert = |id: &String| {
            if let Some(why) = self.refusal(id) {
                return Ok(ChangeResult::new(id, Outcome::Skipped, why));
            }
            cancel.check()?;
            self.engine.revert(id, &context, &request.origin).map(Into::into)
        };
        request.tweak_ids.iter().map(revert).collect()
    }

    fn apply_profile(&self, request: &ApplyProfileRequest, cancel: &Cancel) -> Result<Vec<ChangeResult>> {
        // A folder that cannot be read holds no such profile; `profiles` is what tells why.
        let profile = profiles::load_directory(&self.profiles)
            .unwrap_or_default()
            .into_iter()
            .find(|profile| profile.name.to_lowercase() == request.name.to_lowercase())
            .ok_or_else(|| {
                Error::not_found(format!("No profile named '{}' in {}.", request.name, self.profiles.display()))
            })?;
        let change = ChangeRequest {
            dry_run: request.dry_run,
            origin: format!("profile:{}", profile.name),
            ..Default::default()
        };
        self.apply_allowed(profile.tweaks, &change, cancel)
    }

    fn journal(&self, request: Option<JournalRequest>) -> Result<Vec<JournalLine>> {
        let tail = request.unwrap_or_default().tail.clamp(1, 1000);
        Ok(self.journal.read_last(tail as usize)?.into_iter().map(Into::into).collect())
    }

    fn list_profiles(&self) -> Result<Vec<ProfileSummary>> {
        Ok(profiles::load_directory(&self.profiles)?.into_iter().map(Into::into).collect())
    }

    /// Switches one machine-wide startup entry.
    ///
    /// The service is told a name and finds the entry on the PC itself. The pipe carries "switch
    /// the thing called X", never "write these bytes to this key", so a caller reaches no part of
    /// the registry that is not a startup entry already.
    fn set_startup(&self, request: StartupSetRequest) -> StartupSetResult {
        let switched = match startup_wire::find(&request.id) {
            None => Err(Error::not_found(
                "no startup entry with that id; it may have been uninstalled since the list was read",
            )),
            Some(item) if self.is_system && !item.is_machine_wide() => Err(Error::access(
                "per-user startup entries cannot be switched by the LocalSystem service; the app does those itself",
            )),
            Some(item) => startup_items::set_enabled(&item, request.enabled).and_then(|()| {
                let state = if request.enabled { "enabled" } else { "disabled" };
                self.log.info(format!("startup: {} -> {state}", item.id));
                startup_journal::record(&*self.journal, &item.id, &item.name, request.enabled).map(|()| state)
            }),
        };
        let ok = switched.is_ok();
        let message = switched.map_or_else(|e| e.message, Into::into);
        StartupSetResult { id: request.id, ok, message }
    }

    /// One repair step, by name; there are no others. The adapter is looked up among those the PC
    /// has before it gets anywhere near a command line.
    fn repair_network(&self, request: NetworkRepairRequest) -> NetworkRepairResult {
        let (ok, message) = match RepairStep::parse(&request.step) {
            None => (false, "unknown repair".into()),
            Some(step) => {
                let (ok, message) = network_repair::run(step, request.adapter.as_deref());
                let (adapter, result) = (request.adapter.as_deref().unwrap_or("-"), if ok { "ok" } else { "failed" });
                self.log.info(format!("network repair: {} on {adapter}: {result} {message}", step.name()));
                (ok, message)
            }
        };
        NetworkRepairResult { step: request.step, ok, message, ..Default::default() }
    }

    /// The caller names the update by Windows Update's own id, and the service searches for it
    /// again. So a caller can only pick one of those that Windows already offers this PC.
    fn install_windows_update(&self, request: &WindowsUpdateInstallRequest) -> Result<WindowsUpdateInstallResult> {
        let id = &request.update_id;
        self.log.info(format!("windows update: installing {id}"));
        let result = windows_update_client::install(id);
        self.log.info(format!("windows update: {id}: {}", result.message));
        windows_update_client::record(&*self.journal, &result)?;
        Ok(result)
    }

    fn update_itself(&self, request: &SelfUpdateRequest, cancel: &Cancel) -> Result<SelfUpdateResult> {
        // A second one would delete the folder the first one is unpacking into.
        let _updating = match self.updating.try_lock() {
            Err(TryLockError::WouldBlock) => {
                let message = "an update is being installed already".into();
                return Ok(SelfUpdateResult { started: false, message, ..Default::default() });
            }
            Err(TryLockError::Poisoned(lock)) => lock.into_inner(),
            Ok(lock) => lock,
        };
        let install = nostos_sys::paths::current_dir_of_exe();
        self_updater::run(&transport::client(), &install, &request.version, &self.log, cancel)
    }

    fn context(&self, request: &ChangeRequest) -> TweakContext {
        TweakContext {
            options: request.options.clone(),
            target_process_id: request.target_process_id,
            target_process_name: request.target_process_name.clone(),
            dry_run: request.dry_run,
            log: self.log.clone(),
        }
    }
}

fn required<T: DeserializeOwned>(request: &IpcRequest) -> Result<T> {
    request.payload_as()?.ok_or_else(|| Error::invalid(format!("'{}' requires a payload.", request.command)))
}

/// Each program in Windows' Prefetch folder and when it last ran: Windows writes
/// "PROGRAM.EXE-1A2B3C4D.pf" again each time the program starts. Names and dates only; nothing in
/// the files is read. With Prefetch turned off nothing is known, and nothing is claimed.
fn program_runs(folder: &Path) -> Vec<ProgramRun> {
    let mut runs = BTreeMap::<String, ProgramRun>::new();
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        // Part of the listing: no file is opened for it.
        let (Some((stem, kind)), Ok(data)) = (name.rsplit_once('.'), file.metadata()) else { continue };
        let Some((exe, _)) = stem.rsplit_once('-').filter(|(exe, _)| !exe.is_empty()) else { continue };
        let Ok(written) = data.modified().map(Timestamp::from) else { continue };
        if !kind.eq_ignore_ascii_case("pf") || !data.is_file() {
            continue;
        }
        runs.entry(exe.to_lowercase())
            .and_modify(|run| run.last_run_utc = run.last_run_utc.max(written))
            .or_insert_with(|| ProgramRun { exe: exe.into(), last_run_utc: written });
    }
    runs.into_values().collect()
}

#[cfg(test)]
mod tests;
