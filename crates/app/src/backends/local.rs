//! The engine in this process. All there is when Nostos is portable, and beside the service the
//! one that makes the changes belonging to the person at the screen.

use std::sync::Arc;

use nostos_apps::apps::app_removal::{self, RemovalReport};
use nostos_apps::apps::installed_apps::{self, InstalledApp};
use nostos_apps::cleanup::cleanup::{self, CleanupFinding, CleanupResult};
use nostos_apps::cleanup::cleanup_targets;
use nostos_core::engine::{BatchProgress, TweakEngine, TweakOperationResult, TweakSelection};
use nostos_core::ipc::{
    ChangeResult, JournalLine, NetworkRepairResult, ProfileSummary, SelfUpdateResult, StartupSetResult,
    TweakStatusSummary, WindowsUpdateInstallResult,
};
use nostos_core::journal::{Journal, JsonlJournal, removal_journal, startup_journal};
use nostos_core::log::Log;
use nostos_core::profiles::{self, TweakProfile};
use nostos_core::tweak::{Options, TweakContext, TweakScope};
use nostos_core::{Cancel, Error, Result, paths};
use nostos_machine::services::system_info::WindowsPrivilegeCheck;
use nostos_machine::services::system_restore_safety_gate::SystemRestoreSafetyGate;
use nostos_machine::services::{startup_items, startup_wire};
use nostos_net::network::network_repair::{self, RepairStep};
use nostos_sys::process::is_elevated;
use nostos_system::windows_update::windows_update_client;

use super::{Backend, OnRemoval, OwnProcess, refused_removal};
use crate::kit::t;

/// Who a change in the journal came from.
const ORIGIN: &str = "gui";

pub struct LocalBackend {
    engine: TweakEngine,
    journal: Arc<JsonlJournal>,
    elevated: bool,
}

impl LocalBackend {
    pub fn new() -> Result<Self> {
        let _ = paths::ensure_created();
        let log = Log::default();
        let journal = Arc::new(JsonlJournal::new(paths::journal_path(), log.clone()));
        let engine = TweakEngine::new(nostos_tweaks::catalog_factory::create_registry()?, journal.clone())
            .with_privileges(WindowsPrivilegeCheck)
            .with_gate(SystemRestoreSafetyGate::new(log.clone()))
            .with_log(log);
        Ok(Self { engine, journal, elevated: is_elevated() })
    }

    fn profile(&self, name: &str) -> Result<TweakProfile> {
        profiles::load_directory(&paths::profiles_directory())?
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::not_found(format!("No profile named '{name}'.")))
    }

    /// Runs a removal and writes it down once the program is really gone.
    fn removal(&self, app_id: &str, run: impl FnOnce(&InstalledApp) -> Result<RemovalReport>) -> Result<RemovalReport> {
        let Some(app) = installed_apps::find(app_id) else {
            return Ok(refused_removal("no such program is listed"));
        };
        let report = run(&app)?;
        if !app_removal::still_installed(&app) {
            let (folders, keys) = (report.folders_recycled as usize, report.keys_removed as usize);
            removal_journal::record(&*self.journal, &app.id, &app.name, folders, keys)?;
        }
        Ok(report)
    }
}

fn results(from: Vec<TweakOperationResult>) -> Vec<ChangeResult> {
    from.into_iter().map(Into::into).collect()
}

impl Backend for LocalBackend {
    fn description(&self) -> String {
        t(if self.elevated { "connection.direct.elevated" } else { "connection.direct.plain" }).into()
    }

    fn is_service(&self) -> bool {
        false
    }

    fn can_apply_machine_scope(&self) -> bool {
        self.elevated
    }

    fn status(&self) -> Result<Vec<TweakStatusSummary>> {
        let statuses = self.engine.get_status(None, &TweakContext::default(), &Cancel::new())?;
        Ok(statuses.into_iter().map(Into::into).collect())
    }

    fn status_of(&self, tweak_id: &str, options: &Options) -> Result<Option<TweakStatusSummary>> {
        let Some(tweak) = self.engine.registry.find(tweak_id) else { return Ok(None) };
        let context = TweakContext { options: options.clone(), ..Default::default() };
        Ok(self.engine.get_status(Some(&[tweak]), &context, &Cancel::new())?.pop().map(Into::into))
    }

    fn apply(&self, tweak_id: &str, options: &Options, dry_run: bool) -> Result<Vec<ChangeResult>> {
        let context = TweakContext { options: options.clone(), dry_run, ..Default::default() };
        Ok(vec![self.engine.apply(tweak_id, &context, ORIGIN, &Cancel::new())?.into()])
    }

    fn revert(&self, tweak_id: &str) -> Result<Vec<ChangeResult>> {
        Ok(vec![self.engine.revert(tweak_id, &TweakContext::default(), ORIGIN)?.into()])
    }

    fn revert_all(&self) -> Result<Vec<ChangeResult>> {
        Ok(results(self.engine.revert_all(&TweakContext::default(), ORIGIN, None, &Cancel::new())?))
    }

    fn journal(&self, tail: usize) -> Result<Vec<JournalLine>> {
        Ok(self.journal.read_last(tail)?.into_iter().map(Into::into).collect())
    }

    fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        Ok(profiles::load_directory(&paths::profiles_directory())?.into_iter().map(Into::into).collect())
    }

    fn apply_profile(&self, name: &str, progress: &dyn Fn(BatchProgress)) -> Result<Vec<ChangeResult>> {
        let profile = self.profile(name)?;
        let origin = format!("profile:{}", profile.name);
        let context = TweakContext::default();
        Ok(results(self.engine.apply_many(&profile.tweaks, &context, &origin, Some(progress), &Cancel::new())?))
    }

    fn set_startup_enabled(&self, id: &str, enabled: bool) -> Result<StartupSetResult> {
        let answer = |ok, message: &str| StartupSetResult { id: id.into(), ok, message: message.into() };
        let Some(item) = startup_wire::find(id) else {
            return Ok(answer(
                false,
                "no startup entry with that id; it may have been uninstalled since the list was read",
            ));
        };
        if let Err(e) = startup_items::set_enabled(&item, enabled) {
            return Ok(answer(false, &e.to_string()));
        }
        startup_journal::record(&*self.journal, &item.id, &item.name, enabled)?;
        Ok(answer(true, if enabled { "enabled" } else { "disabled" }))
    }

    fn repair_network(&self, step: &str, adapter: Option<&str>) -> Result<NetworkRepairResult> {
        let answer = |ok, message: String| NetworkRepairResult { step: step.into(), ok, message, ..Default::default() };
        let Some(parsed) = RepairStep::parse(step) else {
            return Ok(answer(false, "unknown repair".into()));
        };
        if network_repair::needs_elevation(parsed) && !self.elevated {
            let refused = answer(false, "this repair needs administrator rights".into());
            return Ok(NetworkRepairResult { needs_administrator: true, ..refused });
        }
        let (ok, message) = network_repair::run(parsed, adapter);
        Ok(answer(ok, message))
    }

    fn install_windows_update(&self, update_id: &str) -> Result<WindowsUpdateInstallResult> {
        if !self.elevated {
            return Ok(WindowsUpdateInstallResult {
                update_id: update_id.into(),
                message: "installing updates needs administrator rights".into(),
                hresult: windows_update_client::ACCESS_DENIED,
                needs_administrator: true,
                ..Default::default()
            });
        }
        let result = windows_update_client::install(update_id);
        windows_update_client::record(&*self.journal, &result)?;
        Ok(result)
    }

    fn install_release(&self, _version: &str) -> Result<SelfUpdateResult> {
        let message = "there is no background service to install it".into();
        Ok(SelfUpdateResult { started: false, message, service_too_old: true })
    }

    fn remove_app(&self, app_id: &str, progress: OnRemoval) -> Result<RemovalReport> {
        self.removal(app_id, |app| app_removal::remove(app, true, Some(progress), &Cancel::new()))
    }

    fn forget_app(&self, app_id: &str, progress: OnRemoval) -> Result<RemovalReport> {
        self.removal(app_id, |app| app_removal::forget(app, Some(progress), &Cancel::new()))
    }

    fn remove_item(&self, app_id: &str, path: &str) -> Result<RemovalReport> {
        self.removal(app_id, |app| app_removal::remove_item(app, path, None, &Cancel::new()))
    }

    fn scan_cleanup(&self) -> Result<Vec<CleanupFinding>> {
        Ok(cleanup::scan(self.elevated))
    }

    fn clean(&self, target_id: &str, progress: &(dyn Fn(&str) + Sync), cancel: &Cancel) -> Result<CleanupResult> {
        match cleanup_targets::all().iter().find(|t| t.id.eq_ignore_ascii_case(target_id)) {
            Some(target) => cleanup::clean(target, self.elevated, Some(progress), cancel),
            None => {
                let problems = vec!["no such cleanup target".into()];
                Ok(CleanupResult { id: target_id.into(), problems, ..Default::default() })
            }
        }
    }
}

impl OwnProcess for LocalBackend {
    fn scope_of(&self, tweak_id: &str) -> Option<TweakScope> {
        self.engine.registry.find(tweak_id).map(|t| t.metadata().scope)
    }

    fn status_of_many(&self, tweak_ids: &[&str]) -> Result<Vec<TweakStatusSummary>> {
        let tweaks: Vec<_> = tweak_ids.iter().filter_map(|id| self.engine.registry.find(id)).collect();
        let statuses = self.engine.get_status(Some(&tweaks), &TweakContext::default(), &Cancel::new())?;
        Ok(statuses.into_iter().map(Into::into).collect())
    }

    fn profile_selections(&self, name: &str) -> Result<Vec<TweakSelection>> {
        Ok(self.profile(name)?.tweaks)
    }
}
