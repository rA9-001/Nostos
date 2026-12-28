//! Which Windows this is, and whether the PC runs on a battery.

use std::sync::OnceLock;

use nostos_core::safety::PrivilegeCheck;
use nostos_sys::registry::{self, HKLM};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;

use crate::ntdll::RtlGetVersion;

const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// Smart App Control decides whether unsigned programs may run at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmartAppControlState {
    Off,
    Enforced,
    Evaluation,
    Unknown,
}

/// The engine's question whether it runs as administrator, answered for this process.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsPrivilegeCheck;

impl PrivilegeCheck for WindowsPrivilegeCheck {
    fn is_elevated(&self) -> bool {
        nostos_sys::process::is_elevated()
    }
}

/// The Windows build: 22631 and so on. 22000 and up is Windows 11.
pub fn build() -> i32 {
    static BUILD: OnceLock<i32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        let mut version =
            OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
        // GetVersionEx answers with whatever the program's manifest claims to support.
        let _ = unsafe { RtlGetVersion(&mut version) };
        version.dwBuildNumber as i32
    })
}

/// "Core" on Home, "Professional", "Enterprise" and so on. Not ProductName, which still says
/// "Windows 10 Pro" on Windows 11.
pub fn edition() -> String {
    registry::read_string(HKLM, CURRENT_VERSION, "EditionID").unwrap_or_default()
}

/// Home ignores the Windows Update for Business policies. Asked this way round so that an edition
/// nobody has heard of gets a tweak offered rather than hidden.
pub fn is_home_edition() -> bool {
    is_home(&edition())
}

pub fn is_home(edition_id: &str) -> bool {
    edition_id.as_bytes().get(..4).is_some_and(|start| start.eq_ignore_ascii_case(b"Core"))
}

fn power_status() -> Option<SYSTEM_POWER_STATUS> {
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    Some(status)
}

/// Several power tweaks only make a laptop worse.
pub fn has_battery() -> bool {
    const NO_SYSTEM_BATTERY: u8 = 128;
    power_status().is_some_and(|s| s.BatteryFlag & NO_SYSTEM_BATTERY == 0)
}

pub fn is_on_battery_power() -> bool {
    power_status().is_some_and(|s| s.ACLineStatus == 0)
}

pub fn smart_app_control() -> SmartAppControlState {
    match registry::read_dword(HKLM, r"SYSTEM\CurrentControlSet\Control\CI\Policy", "VerifiedAndReputablePolicyState") {
        Some(0) => SmartAppControlState::Off,
        Some(1) => SmartAppControlState::Enforced,
        Some(2) => SmartAppControlState::Evaluation,
        _ => SmartAppControlState::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_is_every_core_edition_and_nothing_else() {
        for (edition, home) in [
            ("Core", true),
            ("CoreN", true),
            ("CoreSingleLanguage", true),
            ("Professional", false),
            ("Enterprise", false),
            ("SomethingNew", false),
            ("", false),
        ] {
            assert_eq!(is_home(edition), home, "{edition}");
        }
    }

    #[test]
    fn this_windows_has_a_build_and_an_edition() {
        assert!(build() >= 10_240);
        assert!(!edition().is_empty());
        assert_eq!(is_home_edition(), is_home(&edition()));
    }
}
