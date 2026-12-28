//! Writes and reads the settings zip: `nostos-settings.json` and a note saying what it is.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::json::null_default;
use crate::time::{Civil, zulu};
use crate::{Result, Timestamp, zip};

pub const ENTRY_NAME: &str = "nostos-settings.json";
pub const NOTE_NAME: &str = "READ ME.txt";
/// The format, so a later Nostos can still read an older file.
pub const CURRENT_VERSION: i32 = 1;

const MAX_BYTES: usize = 1024 * 1024;

/// Everything a person chose in Nostos that is worth taking to another PC. Programs are named
/// rather than identified, since another PC has its own paths; what it lacks is passed over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsBundle {
    pub version: i32,
    #[serde(with = "zulu")]
    pub exported_utc: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_version: Option<String>,
    /// The ids of the tweaks applied by Nostos when the file was made.
    #[serde(default, deserialize_with = "null_default")]
    pub tweaks: Vec<String>,
    /// Startup programs switched off, by name.
    #[serde(default, deserialize_with = "null_default")]
    pub startup_off: Vec<String>,
    /// Startup programs moved to a minute after sign-in, by name.
    #[serde(default, deserialize_with = "null_default")]
    pub start_later: Vec<String>,
    /// The watcher's settings, as `nostos_checks` writes them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<Value>,
}

/// "Nostos settings 2026-12-17.zip" in the given folder, numbered when the name is taken.
pub fn file_for(folder: &Path, now_local: Civil) -> PathBuf {
    let stem = format!("Nostos settings {:04}-{:02}-{:02}", now_local.year, now_local.month, now_local.day);
    let mut path = folder.join(format!("{stem}.zip"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem} ({n}).zip"));
        n += 1;
    }
    path
}

pub fn write(path: &Path, bundle: &SettingsBundle, note: &str) -> Result<()> {
    let json = serde_json::to_vec_pretty(bundle)?;
    crate::json::replace_file(path, &zip::write(&[(ENTRY_NAME, &json), (NOTE_NAME, note.as_bytes())]))
}

/// The bundle in a settings zip, or `None` when it is not one, or is from a newer Nostos.
pub fn read(path: &Path) -> Option<SettingsBundle> {
    // The user picked this file, and it could be anything.
    if std::fs::metadata(path).ok()?.len() > 16 * MAX_BYTES as u64 {
        return None;
    }
    let archive = std::fs::read(path).ok()?;
    let entries = zip::entries(&archive).ok()?;
    let json = entries.iter().find(|e| e.name() == ENTRY_NAME)?.read(MAX_BYTES).ok()?;
    let bundle: SettingsBundle = serde_json::from_slice(&json).ok()?;
    (1..=CURRENT_VERSION).contains(&bundle.version).then_some(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::TempDir;

    #[test]
    fn the_settings_file_keeps_what_was_chosen_and_nothing_else_is_taken_for_one() {
        let dir = TempDir::new();
        let day = Timestamp::parse("2026-12-17T10:00:00Z").unwrap();
        let bundle = SettingsBundle {
            version: CURRENT_VERSION,
            exported_utc: day,
            from_version: Some("0.7.0".into()),
            tweaks: vec!["power.ultimate".into(), "privacy.ads".into()],
            startup_off: vec!["Razer Synapse".into()],
            start_later: vec!["Discord".into()],
            watch: Some(serde_json::json!({ "alerts": true, "fixes": "Deeper" })),
        };
        let path = file_for(dir.path(), day.utc());
        assert!(path.ends_with("Nostos settings 2026-12-17.zip"));
        write(&path, &bundle, "note").unwrap();
        assert!(file_for(dir.path(), day.utc()).ends_with("Nostos settings 2026-12-17 (2).zip"));
        assert_eq!(read(&path), Some(bundle.clone()));

        write(&path, &SettingsBundle { version: CURRENT_VERSION + 1, ..bundle }, "note").unwrap();
        assert_eq!(read(&path), None);
        std::fs::write(&path, "not a zip").unwrap();
        assert_eq!(read(&path), None);
        assert_eq!(read(&dir.path().join("none.zip")), None);
    }
}
