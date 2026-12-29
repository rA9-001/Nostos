use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::json::{from_lenient, null_default, pascal_keys};
use crate::localization::Language;
use crate::{Result, Timestamp, paths};

/// How often the app asks GitHub whether there is a newer release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateCadence {
    #[default]
    EveryLaunch,
    Daily,
    Weekly,
}

/// A program the Updates view leaves out, for a while or for good.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ExcludedUpdate {
    /// winget's package id.
    pub id: String,
    /// Shown while winget has nothing newer for it.
    pub name: String,
    /// `None` is until the user includes it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_utc: Option<Timestamp>,
}

impl ExcludedUpdate {
    /// winget does not always write an id the way it listed it.
    pub fn is(&self, id: &str) -> bool {
        self.id.eq_ignore_ascii_case(id)
    }

    pub fn holds(&self, now: Timestamp) -> bool {
        self.until_utc.is_none_or(|until| now < until)
    }
}

/// The handful of things the user decides about the app itself, as opposed to about their
/// machine. Deliberately not a settings framework.
///
/// The optional ones are `None` when the file does not say, which is not the same as a choice.
/// Read them through the methods, which apply the defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AppSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check_for_updates: Option<bool>,
    #[serde(deserialize_with = "null_default")]
    pub cadence: UpdateCadence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub install_updates_automatically: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<Language>,
    /// Programs added on the Games tab by hand, by full path, for launchers it cannot read.
    #[serde(deserialize_with = "null_default", skip_serializing_if = "Vec::is_empty")]
    pub added_games: Vec<String>,
    /// The program picked for a game when the guess was wrong, by the game's id ("steam:1172470").
    #[serde(deserialize_with = "null_default", skip_serializing_if = "BTreeMap::is_empty")]
    pub game_executables: BTreeMap<String, String>,
    /// Programs that are not offered on the Updates view of the Apps page.
    #[serde(deserialize_with = "null_default", skip_serializing_if = "Vec::is_empty")]
    pub excluded_updates: Vec<ExcludedUpdate>,
    /// When the last check completed, successful or not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_checked_utc: Option<Timestamp>,
    /// Whether the user installed the background watcher.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch_in_background: Option<bool>,
}

impl AppSettings {
    /// On unless the user said otherwise: a program that rewrites machine state should not be the
    /// one that never learns a fix exists.
    pub fn update_checks_enabled(&self) -> bool {
        self.check_for_updates.unwrap_or(true)
    }

    /// Whether an update found at launch is installed without a click. On by default; only signed
    /// releases, and only where it needs no administrator prompt.
    pub fn auto_install_enabled(&self) -> bool {
        self.update_checks_enabled() && self.install_updates_automatically.unwrap_or(true)
    }

    /// English unless the user chose otherwise. Not taken from Windows: the docs and the tweak
    /// ids are English, and a German Windows is no statement about wanting half of that.
    pub fn interface_language(&self) -> Language {
        self.language.unwrap_or_default()
    }

    /// Nothing runs in the background until the user asks for it.
    pub fn watch_enabled(&self) -> bool {
        self.watch_in_background.unwrap_or(false)
    }

    /// How long the cadence asks to wait between checks.
    pub fn interval(&self) -> Duration {
        const DAY: u64 = 24 * 60 * 60;
        Duration::from_secs(match self.cadence {
            UpdateCadence::EveryLaunch => 0,
            UpdateCadence::Daily => DAY,
            UpdateCadence::Weekly => 7 * DAY,
        })
    }

    /// Whether an automatic check is due. A failed check counts as one, or a machine that is
    /// offline for a week would ask on every launch.
    pub fn is_check_due(&self, now: Timestamp) -> bool {
        self.update_checks_enabled()
            && self.last_checked_utc.is_none_or(|last| {
                // A stamp in the future means the clock moved backwards. Waiting for time to
                // catch up would switch checking off for as long as the error lasted.
                last > now || now.since(last) >= self.interval()
            })
    }

    /// The defaults when there is no file, or none that can be read.
    pub fn load() -> Self {
        Self::load_from(&paths::settings_path()).unwrap_or_default()
    }

    /// False when the settings could not be saved, for the panel to say so.
    pub fn save(&self) -> bool {
        paths::ensure_created().and_then(|()| self.save_to(&paths::settings_path())).is_ok()
    }

    fn load_from(path: &Path) -> Result<Self> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    fn parse(json: &str) -> Result<Self> {
        Ok(serde_json::from_value(pascal_keys(from_lenient(json)?, &["GameExecutables"]))?)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        crate::json::write_file(path, self)
    }
}

/// Where the settings come from and go to, so a test need not touch the real file.
pub trait SettingsStore: Send + Sync {
    fn load(&self) -> AppSettings;

    /// False when the settings could not be written.
    fn save(&self, settings: &AppSettings) -> bool;
}

/// The real file: [`paths::settings_path`].
pub struct FileSettingsStore;

impl SettingsStore for FileSettingsStore {
    fn load(&self) -> AppSettings {
        AppSettings::load()
    }

    fn save(&self, settings: &AppSettings) -> bool {
        settings.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::TempDir;

    const HOUR: Duration = Duration::from_secs(3600);

    fn now() -> Timestamp {
        Timestamp::parse("2026-08-26T12:00:00Z").unwrap()
    }

    fn excluded(until_utc: Option<Timestamp>) -> ExcludedUpdate {
        ExcludedUpdate { id: "Git.Git".into(), name: "Git".into(), until_utc }
    }

    #[test]
    fn a_program_is_left_out_until_its_time_is_up_or_for_good() {
        for (until, holds) in [(None, true), (Some(now() + HOUR), true), (Some(now()), false)] {
            assert_eq!(excluded(until).holds(now()), holds, "{until:?}");
        }
        assert!(excluded(None).is("git.GIT") && !excluded(None).is("Git.Git.MSI"));
    }

    #[test]
    fn a_check_is_due_when_its_interval_has_passed() {
        assert!(AppSettings::default().is_check_due(now()));
        for (cadence, hours_ago, due) in [
            (UpdateCadence::EveryLaunch, 0, true),
            (UpdateCadence::Daily, 23, false),
            (UpdateCadence::Daily, 25, true),
            (UpdateCadence::Weekly, 24 * 6, false),
            (UpdateCadence::Weekly, 24 * 8, true),
        ] {
            let last_checked_utc = Some(now() - HOUR * hours_ago);
            let settings = AppSettings { cadence, last_checked_utc, ..Default::default() };
            assert_eq!(settings.is_check_due(now()), due, "{cadence:?} {hours_ago}");

            let off = AppSettings { check_for_updates: Some(false), ..settings };
            assert!(!off.is_check_due(now()));
        }
    }

    #[test]
    fn a_check_stamped_in_the_future_does_not_disable_checking() {
        let last_checked_utc = Some(now() + HOUR * 24 * 365 * 3);
        let settings = AppSettings { cadence: UpdateCadence::Weekly, last_checked_utc, ..Default::default() };
        assert!(settings.is_check_due(now()));
    }

    #[test]
    fn a_file_from_an_older_build_keeps_the_defaults_for_what_it_lacks() {
        let settings = AppSettings::parse(r#"{"lastCheckedUtc":"2026-08-26T12:00:00+00:00"}"#).unwrap();
        assert_eq!(settings.last_checked_utc, Some(now()));
        assert!(settings.update_checks_enabled() && settings.auto_install_enabled());
        assert_eq!(settings.cadence, UpdateCadence::EveryLaunch);
        assert_eq!(settings.interface_language(), Language::English);
        assert!(!settings.watch_enabled());
    }

    #[test]
    fn a_file_written_by_0_8_1_is_read() {
        let settings = AppSettings::parse(
            r#"{
              "CheckForUpdates": null, "Cadence": "Weekly", "InstallUpdatesAutomatically": false,
              "Language": "German", "AddedGames": null, "GameExecutables": {"steam:1": "C:\\g\\a.exe"},
              "LastCheckedUtc": null, "WatchInBackground": true, "WatchEnabled": true
            }"#,
        )
        .unwrap();
        assert_eq!(settings.cadence, UpdateCadence::Weekly);
        assert_eq!(settings.interface_language(), Language::German);
        assert_eq!(settings.game_executables["steam:1"], "C:\\g\\a.exe");
        assert!(settings.watch_enabled() && settings.added_games.is_empty() && !settings.auto_install_enabled());
    }

    #[test]
    fn nothing_is_installed_that_was_never_looked_for() {
        let settings = AppSettings {
            check_for_updates: Some(false),
            install_updates_automatically: Some(true),
            ..Default::default()
        };
        assert!(!settings.auto_install_enabled());
    }

    #[test]
    fn settings_survive_the_file_with_names_a_person_can_read() {
        let dir = TempDir::new();
        let path = dir.path().join("settings.json");
        let settings = AppSettings {
            check_for_updates: Some(false),
            cadence: UpdateCadence::Daily,
            language: Some(Language::German),
            last_checked_utc: Some(now()),
            added_games: vec!["C:\\Spiele\\a.exe".into()],
            excluded_updates: vec![excluded(None), excluded(Some(now()))],
            ..Default::default()
        };
        AppSettings::default().save_to(&path).unwrap();
        settings.save_to(&path).unwrap();

        assert_eq!(AppSettings::load_from(&path).unwrap(), settings);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"Cadence\": \"Daily\"") && text.contains("\"Language\": \"German\""), "{text}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
