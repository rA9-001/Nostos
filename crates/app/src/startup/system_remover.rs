//! Taking Nostos off the machine again.

use nostos_machine::services::delayed_start;
use nostos_net::watch::watch_registration;
use nostos_system::removal::system_removal::{self, RemovalResult, RemovalSteps, RemovalTargets};

use super::bootstrapper;

pub trait SystemRemover: Send + Sync {
    fn inspect(&self) -> RemovalTargets;
    fn remove(&self) -> RemovalResult;
}

pub struct WindowsRemover;

/// The service program, which can delete what this process may not.
fn helper() -> Option<std::path::PathBuf> {
    bootstrapper::service_executable().filter(|p| p.is_file())
}

impl SystemRemover for WindowsRemover {
    fn inspect(&self) -> RemovalTargets {
        system_removal::inspect(helper())
    }

    fn remove(&self) -> RemovalResult {
        let steps = RemovalSteps { remove_watcher: &remove_watcher, undo_delayed_starts: &delayed_start::undo_all };
        system_removal::run(helper(), &steps)
    }
}

/// Every watcher of this account, whichever copy of Nostos put it there. Its folder goes with the
/// data.
fn remove_watcher() -> bool {
    let was_there = watch_registration::registered_command().is_some() || watch_registration::is_running();
    if was_there {
        let _ = watch_registration::unregister();
        watch_registration::stop();
    }
    was_there
}
