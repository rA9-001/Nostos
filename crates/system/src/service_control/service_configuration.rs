//! Settings of the service, written when it is installed and read when it starts.

use std::path::{Path, PathBuf};

use nostos_core::{Result, json, paths};
use nostos_sys::{Handle, WinResult, from_pwstr};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{Owned, PWSTR};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct ServiceConfiguration {
    /// Accounts admitted on the control pipe besides SYSTEM and administrators. They get to drive
    /// a LocalSystem process, so this holds the installing user and never a group like Users.
    #[serde(deserialize_with = "json::null_default")]
    pub allowed_sids: Vec<String>,
    /// How often to re-apply what Windows has reset.
    pub reconcile_minutes: i32,
}

impl Default for ServiceConfiguration {
    fn default() -> Self {
        Self { allowed_sids: Vec::new(), reconcile_minutes: 30 }
    }
}

impl ServiceConfiguration {
    pub fn path() -> PathBuf {
        paths::root().join("service.json")
    }

    /// A file that is missing or torn gives the defaults, which admit nobody extra: the safe side.
    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn save(&self) -> Result<()> {
        paths::ensure_created()?;
        self.save_to(&Self::path())
    }

    fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(text.trim_start_matches('\u{feff}')).ok())
            .and_then(|value| serde_json::from_value(json::pascal_keys(value, &[])).ok())
            .unwrap_or_default()
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_string_pretty(self)?)?;
        Ok(std::fs::rename(&temp, path)?)
    }

    /// The account running this, so that its app can reach the service later.
    pub fn current_user_sid() -> Result<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).win()?;
            let token = Handle(token);

            // The structure is followed by the SID it points at. u64 keeps it aligned.
            let mut buffer = [0u64; 32];
            let mut size = 0;
            let bytes = size_of_val(&buffer) as u32;
            GetTokenInformation(token.get(), TokenUser, Some(buffer.as_mut_ptr().cast()), bytes, &mut size).win()?;

            let mut text = PWSTR::null();
            ConvertSidToStringSidW((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text).win()?;
            let _free = Owned::new(HLOCAL(text.0.cast()));
            Ok(from_pwstr(text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_keeps_its_names_and_survives_a_round_trip() {
        let folder = crate::test_folder("service-configuration");
        let path = folder.join("service.json");
        let configuration = ServiceConfiguration { allowed_sids: vec!["S-1-5-21-1".into()], reconcile_minutes: 45 };
        configuration.save_to(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "{\n  \"AllowedSids\": [\n    \"S-1-5-21-1\"\n  ],\n  \"ReconcileMinutes\": 45\n}");
        assert_eq!(ServiceConfiguration::load_from(&path), configuration);
    }

    #[test]
    fn a_missing_or_torn_file_admits_nobody() {
        let folder = crate::test_folder("service-configuration-bad");
        let path = folder.join("service.json");
        assert_eq!(ServiceConfiguration::load_from(&path), ServiceConfiguration::default());
        for (text, minutes) in [
            ("{\"AllowedSids\": [\"S-1", 30),
            ("null", 30),
            ("{\"AllowedSids\": null, \"Later\": {}}", 30),
            ("{\"allowedSids\": [], \"reconcileMinutes\": 5}", 5),
        ] {
            std::fs::write(&path, text).unwrap();
            let read = ServiceConfiguration::load_from(&path);
            assert_eq!((read.allowed_sids.len(), read.reconcile_minutes), (0, minutes), "{text}");
        }
    }

    #[test]
    fn the_account_has_a_sid() {
        assert!(ServiceConfiguration::current_user_sid().unwrap().starts_with("S-1-5-"));
    }
}
