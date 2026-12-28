//! What the check pages judge, each in one pass. Safe on any thread, needs no privilege,
//! changes nothing. What takes time runs side by side, so the whole takes about as long as its
//! slowest part. A section that cannot be read is `None`, which the page says in words.

use std::thread;

use nostos_checks::system_check::system_facts::{BackupFacts, MemoryFacts, PowerFacts, SystemFacts, WindowsFacts};
use nostos_sys::registry::{self, HKCU, HKLM, Key, Value};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::{
    battery_probe, displays, drive_health_probe, graphics_adapters, privacy_probe, security_probe, smbios, storage,
};
use crate::ntdll::NtQuerySystemInformation;
use crate::services::{power_schemes, system_info};

/// `backup` reads the one section that lives elsewhere, with the list of installed programs.
/// `early` gets everything but `drive_health` as soon as it is there: a hard disk takes a third of
/// a second to answer for its health.
pub fn read(backup: impl FnOnce() -> Option<BackupFacts> + Send, early: impl FnOnce(&SystemFacts)) -> SystemFacts {
    thread::scope(|scope| {
        let health = scope.spawn(drive_health_probe::read);
        let backup = scope.spawn(backup);
        let displays = scope.spawn(displays::read);
        let gpus = scope.spawn(graphics_adapters::read);
        let drives = scope.spawn(|| (storage::read_drives(), storage::read_libraries()));

        let memory = Some(read_memory());
        let power = read_power();
        let windows = Some(read_windows());
        let batteries = Some(battery_probe::read());
        let (drives, libraries) = drives.join().ok().unzip();
        let mut facts = SystemFacts {
            memory,
            displays: displays.join().ok(),
            gpus: gpus.join().ok().flatten(),
            power,
            drives,
            libraries,
            windows,
            batteries,
            backup: backup.join().ok().flatten(),
            ..Default::default()
        };
        early(&facts);
        facts.drive_health = health.join().ok();
        facts
    })
}

/// What the Security page judges.
pub fn read_security() -> SystemFacts {
    SystemFacts { security: Some(security_probe::read()), windows: Some(read_windows()), ..Default::default() }
}

/// What the Privacy page judges.
pub fn read_privacy() -> SystemFacts {
    SystemFacts { privacy: Some(privacy_probe::read()), ..Default::default() }
}

fn read_memory() -> MemoryFacts {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let known = unsafe { GlobalMemoryStatusEx(&mut status) }.is_ok();
    MemoryFacts {
        modules: smbios::read_memory_modules().unwrap_or_default(),
        total_physical_bytes: if known { status.ullTotalPhys as i64 } else { 0 },
        has_paging_file: has_paging_file(),
    }
}

/// From the setting System Properties writes. `?:\pagefile.sys` is "Windows decides", and an empty
/// list or one of empty texts is "No paging file".
fn has_paging_file() -> Option<bool> {
    let key = Key::open(HKLM, r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management")?;
    match key.get("PagingFiles") {
        Some(Value::MultiString(entries)) => Some(entries.iter().any(|e| !e.trim().is_empty())),
        Some(value) => value.as_str().map(|entry| !entry.trim().is_empty()),
        None => Some(false),
    }
}

fn read_power() -> Option<PowerFacts> {
    let scheme = power_schemes::get_active().ok()?;
    let has_battery = system_info::has_battery();
    Some(PowerFacts {
        active_scheme: scheme.to_u128(),
        scheme_name: power_schemes::get_friendly_name(scheme),
        has_battery,
        on_battery: has_battery && system_info::is_on_battery_power(),
    })
}

fn read_windows() -> WindowsFacts {
    const GRAPHICS: &str = r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers";
    WindowsFacts {
        game_mode_on: Some(game_mode_on()),
        background_recording_on: Some(background_recording_on()),
        // Never set means whatever the driver wants.
        hardware_scheduling_on: match registry::read_dword(HKLM, GRAPHICS, "HwSchMode") {
            Some(2) => Some(true),
            Some(1) => Some(false),
            _ => None,
        },
        memory_integrity_on: memory_integrity_on(),
        build: system_info::build(),
    }
}

/// On unless switched off: Windows only writes the value when somebody turns the switch.
/// "AllowAutoGameMode" is its older name.
fn game_mode_on() -> bool {
    Key::open(HKCU, r"Software\Microsoft\GameBar")
        .is_none_or(|key| key.dword("AutoGameModeEnabled") != Some(0) && key.dword("AllowAutoGameMode") != Some(0))
}

/// "Record what happened", the Game Bar keeping the last minutes of play. Off when the policy or
/// one of the switches above it is, and otherwise on only when somebody turned it on.
fn background_recording_on() -> bool {
    const GAME_DVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
    registry::read_dword(HKLM, r"SOFTWARE\Policies\Microsoft\Windows\GameDVR", "AllowGameDVR") != Some(0)
        && registry::read_dword(HKCU, r"System\GameConfigStore", "GameDVR_Enabled") != Some(0)
        && registry::read_dword(HKCU, GAME_DVR, "AppCaptureEnabled") != Some(0)
        && registry::read_dword(HKCU, GAME_DVR, "HistoricalCaptureEnabled") == Some(1)
}

/// Whether Memory Integrity runs now, from the kernel's own flags. The registry only says what was
/// asked for at the last start; this says what happened.
fn memory_integrity_on() -> Option<bool> {
    const CODE_INTEGRITY_INFORMATION: u32 = 103;
    const HVCI_ENABLED: u32 = 0x400;
    const SCENARIO: &str = r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity";
    let mut info = [8u32, 0];
    let mut returned = 0;
    if unsafe { NtQuerySystemInformation(CODE_INTEGRITY_INFORMATION, info.as_mut_ptr().cast(), 8, &mut returned) }
        .is_ok()
    {
        return Some(info[1] & HVCI_ENABLED != 0);
    }
    match registry::read_dword(HKLM, SCENARIO, "Enabled") {
        Some(1) => Some(true),
        Some(0) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use nostos_checks::date::DateOnly;
    use nostos_checks::system_check::system_checks;

    use super::*;

    #[test]
    fn reading_this_pc_answers_every_check() {
        let mut early = None;
        let backup = || Some(BackupFacts { file_history: true, ..Default::default() });
        let mut facts = read(backup, |facts| early = Some(facts.clone()));
        let results = system_checks::evaluate(&facts, DateOnly::today());
        assert!(!results.is_empty());
        assert!(results.iter().all(|r| system_checks::IDS.contains(&r.id.as_ref())));

        // Every PC has a system drive, a build and some memory, whatever else it lacks.
        assert_eq!(
            facts.drives.as_ref().unwrap().iter().filter(|d| d.is_system && d.total_bytes > d.free_bytes).count(),
            1
        );
        assert!(facts.windows.as_ref().unwrap().build > 0);
        assert!(facts.memory.as_ref().unwrap().total_physical_bytes > 0);
        assert!(facts.backup.as_ref().unwrap().file_history);
        assert!(facts.drive_health.take().is_some());
        assert_eq!(early, Some(facts));
    }
}
