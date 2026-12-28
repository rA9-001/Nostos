//! What the machine says about itself, read once, before any judgement.

use nostos_core::Timestamp;

use super::health_history::HealthHistory;
use super::network_checks::NetworkFacts;
use super::privacy_checks::PrivacyFacts;
use super::problem_checks::ProblemFacts;
use super::security_checks::SecurityFacts;
use crate::date::DateOnly;

/// Every section is optional. `None` means "could not be read", which is a different statement
/// from "read, and nothing wrong", and the page says which.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemFacts {
    pub memory: Option<MemoryFacts>,
    pub displays: Option<Vec<DisplayFacts>>,
    pub gpus: Option<Vec<GpuFacts>>,
    pub power: Option<PowerFacts>,
    pub drives: Option<Vec<DriveFacts>>,
    pub libraries: Option<Vec<GameLibrary>>,
    pub windows: Option<WindowsFacts>,
    pub security: Option<SecurityFacts>,
    pub drive_health: Option<Vec<DriveHealth>>,
    pub batteries: Option<Vec<BatteryHealth>>,
    pub privacy: Option<PrivacyFacts>,
    pub network: Option<NetworkFacts>,
    pub problems: Option<ProblemFacts>,
    pub history: Option<HealthHistory>,
    pub backup: Option<BackupFacts>,
}

/// What a drive says about its own health, from its SMART data (SATA) or its health log (NVMe);
/// `None` where this drive does not report a figure.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriveHealth {
    /// The model, as the drive gives it.
    pub name: String,
    /// Its drive letters, "C: D:", or empty.
    pub letters: String,
    pub is_nvme: bool,
    pub is_ssd: Option<bool>,
    pub is_usb: bool,
    /// False when the drive answered neither health query: usually USB or RAID.
    pub readable: bool,
    /// The drive's own SMART verdict that it is about to fail.
    pub failure_predicted: Option<bool>,
    /// NVMe critical-warning bits; any set is the drive raising an alarm.
    pub critical_warning: Option<i32>,
    pub temperature_c: Option<i32>,
    pub available_spare_percent: Option<i32>,
    pub spare_threshold_percent: Option<i32>,
    /// How much of its rated write endurance an SSD has used. Can pass 100.
    pub life_used_percent: Option<i32>,
    pub power_on_hours: Option<i64>,
    /// Data it could not read back: NVMe media errors, or SATA uncorrectable sectors.
    pub media_errors: Option<i64>,
    /// Sectors a SATA drive has retired and replaced with spares.
    pub reallocated: Option<i64>,
    /// Sectors a SATA drive could not read and is waiting to replace.
    pub pending: Option<i64>,
}

/// What keeps a copy of the user's own files elsewhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BackupFacts {
    /// Which of Desktop, Documents and Pictures live in a OneDrive folder.
    pub one_drive_folders: Vec<String>,
    /// File History is set up for this account.
    pub file_history: bool,
    /// When File History last updated its record of what it copied; `None` when unknown.
    pub file_history_last_utc: Option<Timestamp>,
    /// Installed programs whose job is backing up, by name; what they cover is theirs to know.
    pub backup_apps: Vec<String>,
}

/// A laptop battery: what it holds now against what it held new.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BatteryHealth {
    pub name: Option<String>,
    pub design_milliwatt_hours: i64,
    pub full_charge_milliwatt_hours: i64,
    pub cycle_count: Option<i32>,
}

/// One installed memory module, from the firmware's SMBIOS table (type 17).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryModule {
    pub locator: String,
    pub size_bytes: i64,
    /// The speed the firmware reports: on most boards what the module is set to run at rather
    /// than what the kit is sold as, which is why the part number is read as well.
    pub speed_mts: i32,
    /// The speed it is running at, in MT/s. 0 when not reported.
    pub configured_mts: i32,
    /// The SMBIOS memory type: 0x1A DDR4, 0x22 DDR5, 0x1E LPDDR4, 0x23 LPDDR5.
    pub kind: i32,
    pub manufacturer: Option<String>,
    pub part_number: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemoryFacts {
    pub modules: Vec<MemoryModule>,
    /// What Windows can use, from GlobalMemoryStatusEx.
    pub total_physical_bytes: i64,
    /// False when no paging file is configured on any drive.
    pub has_paging_file: Option<bool>,
}

/// One active display, and what it could be running at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayFacts {
    /// Windows' device name, `\\.\DISPLAY1`.
    pub name: String,
    /// The graphics adapter it is plugged into, as Windows names it.
    pub adapter_name: String,
    /// That adapter's PnP id, `PCI\VEN_10DE&DEV_2484...`.
    pub adapter_device_id: String,
    pub is_primary: bool,
    pub width: i32,
    pub height: i32,
    pub current_hz: i32,
    /// The highest refresh rate Windows offers at the current resolution.
    pub max_hz: i32,
}

/// One graphics adapter, from Device Manager's properties.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpuFacts {
    pub name: String,
    pub instance_id: String,
    pub link_width: Option<i32>,
    pub max_link_width: Option<i32>,
    /// PCI Express generation the link is running at: 1 to 5. `None` when not PCIe.
    pub link_speed: Option<i32>,
    /// The highest generation the card supports.
    pub max_link_speed: Option<i32>,
    pub driver_date: Option<DateOnly>,
    pub driver_version: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerFacts {
    /// The plan's GUID, as `windows::core::GUID::to_u128` gives it.
    pub active_scheme: u128,
    pub scheme_name: String,
    pub has_battery: bool,
    pub on_battery: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DriveFacts {
    /// `C:\`.
    pub root: String,
    /// True for a spinning disk (Windows' "incurs seek penalty"), false for an SSD, `None` when
    /// the drive would not say: a RAID set, some USB enclosures.
    pub is_hard_disk: Option<bool>,
    pub total_bytes: i64,
    pub free_bytes: i64,
    pub is_system: bool,
}

/// A folder a game launcher installs into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameLibrary {
    pub launcher: String,
    pub path: String,
    pub games: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsFacts {
    pub game_mode_on: Option<bool>,
    pub background_recording_on: Option<bool>,
    pub hardware_scheduling_on: Option<bool>,
    pub memory_integrity_on: Option<bool>,
    /// The Windows build, 22631 and so on.
    pub build: i32,
}
