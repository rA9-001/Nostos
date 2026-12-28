//! What keeps a copy of this account's files, from what any account can read:
//!
//! - OneDrive folder backup moves Desktop, Documents and Pictures into the OneDrive folder, so
//!   their shell folder paths start with an OneDrive account's folder.
//! - File History keeps its configuration and catalogue under LocalAppData; the catalogue is
//!   rewritten after each run, so its date is when it last copied.
//! - Other backup programs, by name, from the installed programs.

use nostos_checks::system_check::system_facts::BackupFacts;
use nostos_core::Timestamp;
use nostos_sys::paths;
use nostos_sys::registry::{HKCU, Key};

use crate::apps::installed_apps;
use crate::files;

/// Programs whose job is backing up or keeping files in a cloud, by the start of their name.
const APPS: [&str; 28] = [
    "Macrium Reflect",
    "Veeam Agent",
    "Acronis True Image",
    "Acronis Cyber Protect",
    "Backblaze",
    "Google Drive",
    "Dropbox",
    "IDrive",
    "Carbonite",
    "EaseUS Todo Backup",
    "AOMEI Backupper",
    "Paragon Backup",
    "Duplicati",
    "SyncBack",
    "pCloud",
    "Arq",
    "Synology Drive Client",
    "Synology Active Backup",
    "Cobian",
    "MEGAsync",
    "Nextcloud",
    "iCloud",
    "Sync.com",
    "Tresorit",
    "Box Drive",
    "UrBackup",
    "Kopia",
    "Restic",
];

pub fn read() -> BackupFacts {
    let history = paths::local_app_data().join(r"Microsoft\Windows\FileHistory\Configuration");
    let file_history = files::file_exists(&files::text(history.join("Config1.xml")));
    let file_history_last_utc = file_history
        .then(|| std::fs::metadata(history.join("Catalog1.edb")).and_then(|m| m.modified()).ok())
        .flatten()
        .and_then(|when| when.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| Timestamp::from_unix_seconds(since.as_secs() as i64));
    BackupFacts {
        one_drive_folders: one_drive_folders(),
        file_history,
        file_history_last_utc,
        backup_apps: backup_apps(installed_apps::list().into_iter().map(|a| a.name).collect()),
    }
}

/// Which of the folders people keep things in are inside an OneDrive account's folder.
fn one_drive_folders() -> Vec<String> {
    let Some(accounts) = Key::open(HKCU, r"Software\Microsoft\OneDrive\Accounts") else { return Vec::new() };
    let roots: Vec<String> = accounts
        .subkeys()
        .iter()
        .filter_map(|name| accounts.subkey(name)?.string_expanded("UserFolder"))
        .filter(|folder| folder.len() > 3)
        .collect();
    let shell = Key::open(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders");
    [("Desktop", "Desktop"), ("Documents", "Personal"), ("Pictures", "My Pictures")]
        .into_iter()
        .filter(|(_, value)| {
            let path = shell.as_ref().and_then(|key| key.string_expanded(value)).map(|p| paths::expand_env(&p));
            path.is_some_and(|path| roots.iter().any(|root| files::below(&path, root)))
        })
        .map(|(folder, _)| folder.to_string())
        .collect()
}

fn backup_apps(mut names: Vec<String>) -> Vec<String> {
    names.retain(|name| APPS.iter().any(|app| files::starts_with(name, app)));
    names.sort_by_cached_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| files::same(a, b));
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_program_is_known_by_how_its_name_starts() {
        let names = ["restic 0.17", "Dropbox", "Macrium Reflect Free", "DROPBOX", "My Dropbox Helper", "Notepad"];
        assert_eq!(backup_apps(names.map(String::from).into()), ["Dropbox", "Macrium Reflect Free", "restic 0.17"]);
    }

    #[test]
    fn reading_this_pc_gives_an_answer() {
        let facts = read();
        assert!(facts.one_drive_folders.len() <= 3);
        assert!(facts.file_history || facts.file_history_last_utc.is_none());
    }
}
