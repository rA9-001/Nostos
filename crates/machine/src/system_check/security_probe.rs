//! Reads what the Security page judges. Antivirus and firewall come from Windows Security Center,
//! the verdict behind the shield in the taskbar, so a third-party antivirus counts as one. Each
//! fact is read on its own: one that fails is unknown and the rest are still there.

use std::thread;

use nostos_checks::system_check::security_checks::SecurityFacts;
use nostos_sys::com::ComGuard;
use nostos_sys::registry::{self, HKLM, Value};
use nostos_sys::wide;
use windows::Win32::Foundation::{FreeLibrary, PROPERTYKEY};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::TpmBaseServices::{TPM_DEVICE_INFO, Tbsi_GetDeviceInfo};
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::core::{HRESULT, PCWSTR, s, w};

const POLICY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";

/// Security Center, the TPM and the shell each take their time, so they are asked at once.
pub fn read() -> SecurityFacts {
    let text = |key, name| {
        registry::read(HKLM, key, name).and_then(|v| match v {
            Value::Dword(number) => Some(number.to_string()),
            v => v.as_str().map(Into::into),
        })
    };
    thread::scope(|scope| {
        let providers = scope.spawn(provider_health);
        let encrypted = scope.spawn(system_drive_encrypted);
        let tpm_version = read_tpm_version();
        let (antivirus_ok, firewall_ok) = providers.join().unwrap_or_default();
        SecurityFacts {
            antivirus_ok,
            firewall_ok,
            account_control_on: is_set(POLICY, "EnableLUA"),
            account_control_silent: is_set(POLICY, "ConsentPromptBehaviorAdmin").map(|asks| !asks),
            secure_boot_on: is_set(r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled"),
            tpm_version,
            system_drive_encrypted: encrypted.join().unwrap_or_default(),
            // The policy wins over the setting, as it does in Windows.
            remote_desktop_on: is_set(
                r"SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services",
                "fDenyTSConnections",
            )
            .or_else(|| is_set(r"SYSTEM\CurrentControlSet\Control\Terminal Server", "fDenyTSConnections"))
            .map(|denied| !denied),
            automatic_sign_in: Some(
                text(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon", "AutoAdminLogon").as_deref()
                    == Some("1"),
            ),
            credential_protection_on: Some(
                registry::read_dword(HKLM, r"SYSTEM\CurrentControlSet\Control\Lsa", "RunAsPPL")
                    .is_some_and(|level| level as i32 > 0),
            ),
        }
    })
}

fn is_set(key: &str, name: &str) -> Option<bool> {
    registry::read_dword(HKLM, key, name).map(|value| value != 0)
}

/// The verdict on the antivirus and on the firewall. The library is not part of every Windows
/// Server, so it is not one this program needs to start.
fn provider_health() -> (Option<bool>, Option<bool>) {
    const FIREWALL: u32 = 1;
    const ANTIVIRUS: u32 = 4;
    type GetHealth = unsafe extern "system" fn(providers: u32, health: *mut i32) -> HRESULT;
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("wscapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return (None, None);
        };
        let answers = match GetProcAddress(library, s!("WscGetSecurityProviderHealth")) {
            Some(function) => {
                let get_health: GetHealth = std::mem::transmute(function);
                let ask = |provider| {
                    let mut health = -1;
                    let result = get_health(provider, &mut health);
                    judge(result, health)
                };
                (ask(ANTIVIRUS), ask(FIREWALL))
            }
            None => (None, None),
        };
        let _ = FreeLibrary(library);
        answers
    }
}

/// Good is yes; poor or snoozed is no. "Not monitored" is unknown, and so is anything but S_OK:
/// with its service stopped Security Center says S_FALSE and "poor", which would accuse a PC whose
/// antivirus is fine.
fn judge(result: HRESULT, health: i32) -> Option<bool> {
    match (result, health) {
        (HRESULT(0), 0) => Some(true),
        (HRESULT(0), 2 | 3) => Some(false),
        _ => None,
    }
}

/// 1 or 2, and 0 for a PC without one.
fn read_tpm_version() -> Option<i32> {
    const TPM_NOT_FOUND: u32 = 0x8028_400F;
    let mut info = TPM_DEVICE_INFO { structVersion: 1, ..Default::default() };
    match unsafe { Tbsi_GetDeviceInfo(size_of_val(&info) as u32, (&raw mut info).cast()) } {
        0 => Some(info.tpmVersion as i32),
        TPM_NOT_FOUND => Some(0),
        _ => None,
    }
}

/// The shell property behind Explorer's padlock on a drive. BitLocker's own interface needs
/// administrator rights to say the same.
fn system_drive_encrypted() -> Option<bool> {
    let _com = ComGuard::sta();
    let drive = wide(super::storage::system_root());
    let mut key = PROPERTYKEY::default();
    let state = unsafe {
        PSGetPropertyKeyFromName(w!("System.Volume.BitLockerProtection"), &mut key).ok()?;
        let item: IShellItem2 = SHCreateItemFromParsingName(PCWSTR(drive.as_ptr()), None).ok()?;
        item.GetInt32(&key).ok()?
    };
    match state {
        // On, encrypting, on and locked.
        1 | 3 | 6 => Some(true),
        // Off, decrypting, suspended, waiting to be activated.
        2 | 4 | 5 | 8 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_security_center_accuses_nobody() {
        const S_FALSE: HRESULT = HRESULT(1);
        for (result, health, verdict) in [
            (HRESULT(0), 0, Some(true)),
            (HRESULT(0), 1, None),
            (HRESULT(0), 2, Some(false)),
            (HRESULT(0), 3, Some(false)),
            (S_FALSE, 2, None),
            (HRESULT(-1), 0, None),
        ] {
            assert_eq!(judge(result, health), verdict);
        }
    }
}
