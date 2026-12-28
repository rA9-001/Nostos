//! Startup entries on their way over the pipe, and back to the thing they name.

use nostos_core::ipc::StartupEntry;

use super::startup_items::{self, StartupItem};

pub fn to_wire(item: &StartupItem) -> StartupEntry {
    StartupEntry {
        id: item.id.clone(),
        name: item.name.clone(),
        source: item.source.to_string(),
        command: item.command.clone(),
        executable_path: item.executable_path.clone(),
        is_enabled: item.is_enabled,
        location: item.location.clone(),
        is_machine_wide: item.is_machine_wide(),
    }
}

pub fn to_wire_all(items: &[StartupItem]) -> Vec<StartupEntry> {
    items.iter().map(to_wire).collect()
}

/// The live entry an id refers to, read from the PC again. This is the whole security story of
/// `startup-set`: the service is told a name and finds the entry itself, and is never handed a
/// registry path by an unprivileged caller.
pub fn find(id: &str) -> Option<StartupItem> {
    // Only the place the id names is read, not every task and service.
    startup_items::list_for(id).into_iter().find(|i| i.id.to_lowercase() == id.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_that_names_nothing_is_simply_not_found() {
        assert_eq!(find("user-run:definitely-not-a-real-startup-entry"), None);
        assert_eq!(find(r"machine-run:..\..\SomewhereElse"), None);
        assert_eq!(find("task:no such task"), None);
        assert_eq!(find("nonsense"), None);
    }
}
