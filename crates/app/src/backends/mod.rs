//! Who makes the changes: this process, the background service, or each for what it can reach.

mod local;
mod service;
mod split;

pub use local::LocalBackend;
pub use service::ServiceBackend;
pub use split::SplitBackend;

use nostos_apps::apps::app_removal::{RemovalProgress, RemovalReport};
use nostos_apps::cleanup::cleanup::{CleanupFinding, CleanupResult};
use nostos_core::engine::{BatchProgress, TweakSelection};
use nostos_core::ipc::{
    ChangeResult, JournalLine, NetworkRepairResult, ProfileSummary, SelfUpdateResult, StartupSetResult,
    TweakStatusSummary, WindowsUpdateInstallResult,
};
use nostos_core::tweak::{Options, TweakScope};
use nostos_core::{Cancel, Result};

pub type OnRemoval<'a> = &'a dyn Fn(RemovalProgress);

/// Every method works on the machine and may take a while: call them from `Cx::spawn`.
pub trait Backend: Send + Sync {
    /// Shown in the header, so it is always clear which mode is in use.
    fn description(&self) -> String;
    fn is_service(&self) -> bool;
    /// Whether machine-wide changes can be made at all, or need elevation first.
    fn can_apply_machine_scope(&self) -> bool;

    fn status(&self) -> Result<Vec<TweakStatusSummary>>;
    /// One tweak's state with particular options chosen. Drift means something different per
    /// option: a machine on the "basic" level is not drifted, it is on basic.
    fn status_of(&self, tweak_id: &str, options: &Options) -> Result<Option<TweakStatusSummary>>;

    fn apply(&self, tweak_id: &str, options: &Options, dry_run: bool) -> Result<Vec<ChangeResult>>;
    fn revert(&self, tweak_id: &str) -> Result<Vec<ChangeResult>>;
    fn revert_all(&self) -> Result<Vec<ChangeResult>>;

    fn journal(&self, tail: usize) -> Result<Vec<JournalLine>>;
    fn profiles(&self) -> Result<Vec<ProfileSummary>>;
    fn apply_profile(&self, name: &str, progress: &dyn Fn(BatchProgress)) -> Result<Vec<ChangeResult>>;

    fn set_startup_enabled(&self, id: &str, enabled: bool) -> Result<StartupSetResult>;
    fn repair_network(&self, step: &str, adapter: Option<&str>) -> Result<NetworkRepairResult>;
    fn install_windows_update(&self, update_id: &str) -> Result<WindowsUpdateInstallResult>;
    /// Has the service replace itself with a release.
    fn install_release(&self, version: &str) -> Result<SelfUpdateResult>;

    // The rest is always done by the app itself. An uninstaller belongs in the session of the
    // person who can answer it, and a cache is emptied by whoever is looking at it.

    fn remove_app(&self, _app_id: &str, _progress: OnRemoval) -> Result<RemovalReport> {
        Ok(refused_removal("the service does not run uninstallers; this has to be done by the app"))
    }
    /// Takes a program that is gone off the list of installed ones.
    fn forget_app(&self, _app_id: &str, _progress: OnRemoval) -> Result<RemovalReport> {
        Ok(refused_removal("the service does not remove registrations; this has to be done by the app"))
    }
    /// Removes one leftover folder or key of a program.
    fn remove_item(&self, _app_id: &str, _path: &str) -> Result<RemovalReport> {
        Ok(refused_removal("the service does not remove app files or keys; this has to be done by the app"))
    }
    fn scan_cleanup(&self) -> Result<Vec<CleanupFinding>> {
        Ok(Vec::new())
    }
    /// Empties one target, telling `progress` of a file now and then, from several threads.
    fn clean(&self, target_id: &str, _progress: &(dyn Fn(&str) + Sync), _cancel: &Cancel) -> Result<CleanupResult> {
        let problems = vec!["the service does not empty caches; this has to be done by the app".into()];
        Ok(CleanupResult { id: target_id.into(), problems, ..Default::default() })
    }
}

/// A backend in this process, which can also say where a change belongs.
pub trait OwnProcess: Backend {
    fn scope_of(&self, tweak_id: &str) -> Option<TweakScope>;
    fn status_of_many(&self, tweak_ids: &[&str]) -> Result<Vec<TweakStatusSummary>>;
    /// What a profile applies, with the options it asks for.
    fn profile_selections(&self, name: &str) -> Result<Vec<TweakSelection>>;
}

fn refused_removal(why: &str) -> RemovalReport {
    RemovalReport { problems: vec![why.into()], ..Default::default() }
}
