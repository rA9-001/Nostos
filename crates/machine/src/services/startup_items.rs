//! The list of things that start with Windows, and the switch that turns one off.
//!
//! Nothing here deletes anything. Windows keeps its own record of the entries somebody switched
//! off, under `Explorer\StartupApproved`, which is what Task Manager writes. Through that one the
//! entry itself survives, Task Manager and this program agree, and removing Nostos leaves nothing
//! behind that Windows cannot manage on its own.

use std::cmp::Ordering;
use std::fmt;
use std::path::{Path, PathBuf};
use std::thread;

use nostos_core::{Result, Timestamp};
use nostos_sys::registry::{HKCU, HKLM, Hive, Key, Value};
use nostos_sys::{paths, wide};
use serde::{Deserialize, Serialize};
use windows::Win32::Globalization::{CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringEx, LINGUISTIC_IGNORECASE};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
use windows::core::PCWSTR;

use super::{startup_services, startup_tasks};

const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

/// Where Windows found something to launch. The names go over the pipe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StartupSource {
    /// HKLM Run, for every account.
    MachineRun,
    /// HKLM Run as a 32-bit program sees it. A separate list, not a view of the first.
    MachineRun32,
    /// HKCU Run, for this account only.
    UserRun,
    MachineStartupFolder,
    UserStartupFolder,
    /// A scheduled task that runs when someone signs in.
    TaskAtSignIn,
    /// A scheduled task that runs when Windows starts, before anyone signs in.
    TaskAtStart,
    /// Another program's service, set to start automatically.
    Service,
}

impl StartupSource {
    pub const ALL: [Self; 8] = [
        Self::MachineRun,
        Self::MachineRun32,
        Self::UserRun,
        Self::MachineStartupFolder,
        Self::UserStartupFolder,
        Self::TaskAtSignIn,
        Self::TaskAtStart,
        Self::Service,
    ];

    /// What ids of this source start with.
    fn prefix(self) -> &'static str {
        match self {
            Self::MachineRun => "machine-run",
            Self::MachineRun32 => "machine-run32",
            Self::UserRun => "user-run",
            Self::MachineStartupFolder => "machine-folder",
            Self::UserStartupFolder => "user-folder",
            Self::TaskAtSignIn | Self::TaskAtStart => "task",
            Self::Service => "service",
        }
    }

    fn hive(self) -> Hive {
        if matches!(self, Self::UserRun | Self::UserStartupFolder) { HKCU } else { HKLM }
    }

    /// The key with this source's approvals. Always in the 64-bit view, also for 32-bit programs:
    /// that is what "Run32" is for, and Windows does not look anywhere else.
    fn approvals(self) -> String {
        let leaf = match self {
            Self::MachineRun32 => "Run32",
            Self::MachineStartupFolder | Self::UserStartupFolder => "StartupFolder",
            _ => "Run",
        };
        format!("{APPROVED}\\{leaf}")
    }
}

impl fmt::Display for StartupSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

/// One thing that runs when you sign in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupItem {
    /// Stable, e.g. `user-run:Steam`. What the window and the pipe pass around.
    pub id: String,
    /// The Run value's name, or the shortcut's file name.
    pub name: String,
    pub source: StartupSource,
    /// The command line exactly as Windows stored it.
    pub command: String,
    /// The file the icon comes from, or `None` when the command cannot be resolved.
    pub executable_path: Option<String>,
    /// False when Windows has been told to skip it.
    pub is_enabled: bool,
    /// Where it lives, written the way a person would look for it.
    pub location: String,
}

impl StartupItem {
    /// True when switching this affects every account, and so needs the service.
    pub fn is_machine_wide(&self) -> bool {
        !matches!(self.source, StartupSource::UserRun | StartupSource::UserStartupFolder)
    }

    pub fn is_task_or_service(&self) -> bool {
        matches!(self.source, StartupSource::TaskAtSignIn | StartupSource::TaskAtStart | StartupSource::Service)
    }
}

/// Everything, by name: somebody looking for Steam does not know which of the places Windows
/// keeps it in. Without `tasks_and_services` it is only a quick read of the Run keys and folders.
pub fn list(tasks_and_services: bool) -> Vec<StartupItem> {
    let quick = &StartupSource::ALL[..5];
    let mut found: Vec<_> = if tasks_and_services {
        thread::scope(|scope| {
            // Both kinds of task come from one read.
            let slow = [StartupSource::TaskAtSignIn, StartupSource::Service].map(|s| scope.spawn(move || from(s)));
            let quick = quick.iter().flat_map(|s| from(*s)).collect::<Vec<_>>();
            quick.into_iter().chain(slow.into_iter().flat_map(|s| s.join().unwrap_or_default())).collect()
        })
    } else {
        quick.iter().flat_map(|s| from(*s)).collect()
    };
    found.sort_by_cached_key(|i| i.id.to_lowercase());
    found.sort_by(|a, b| compare(&a.name, &b.name));
    found
}

/// The entries of the one place an id names. Unsorted.
pub(super) fn list_for(id: &str) -> Vec<StartupItem> {
    let prefix = id.split_once(':').map_or("", |(prefix, _)| prefix);
    let source = StartupSource::ALL.into_iter().find(|s| s.prefix().eq_ignore_ascii_case(prefix));
    source.map(from).unwrap_or_default()
}

fn from(source: StartupSource) -> Vec<StartupItem> {
    match source {
        StartupSource::MachineRun | StartupSource::MachineRun32 | StartupSource::UserRun => from_run_key(source),
        StartupSource::MachineStartupFolder => from_folder(source, &paths::common_startup()),
        StartupSource::UserStartupFolder => from_folder(source, &paths::startup()),
        StartupSource::TaskAtSignIn | StartupSource::TaskAtStart => startup_tasks::list(),
        StartupSource::Service => startup_services::list(),
    }
}

fn from_run_key(source: StartupSource) -> Vec<StartupItem> {
    let open = if source == StartupSource::MachineRun32 { Key::open_32 } else { Key::open };
    let Some(key) = open(source.hive(), RUN) else { return Vec::new() };
    let approvals = Key::open(source.hive(), &source.approvals());
    let item = |name: String| {
        let command = key.string(&name).unwrap_or_default();
        StartupItem {
            id: format!("{}:{name}", source.prefix()),
            source,
            executable_path: resolve_executable(&command),
            command,
            is_enabled: is_enabled(approvals.as_ref(), &name),
            location: location_of(source).into(),
            name,
        }
    };
    key.value_names().into_iter().filter(|name| !name.is_empty()).map(item).collect()
}

fn from_folder(source: StartupSource, folder: &Path) -> Vec<StartupItem> {
    if folder.as_os_str().is_empty() {
        return Vec::new();
    }
    let Ok(files) = std::fs::read_dir(folder) else { return Vec::new() };
    let approvals = Key::open(source.hive(), &source.approvals());
    files
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| !t.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Explorer's own folder settings, not something to start.
            if name.eq_ignore_ascii_case("desktop.ini") {
                return None;
            }
            let path = entry.path();
            let file = path.to_string_lossy().into_owned();
            Some(StartupItem {
                id: format!("{}:{name}", source.prefix()),
                name: path.file_stem()?.to_string_lossy().into_owned(),
                source,
                is_enabled: is_enabled(approvals.as_ref(), &name),
                // The shortcut itself: Windows draws its target's icon for it anyway.
                executable_path: Some(file.clone()),
                command: file,
                location: location_of(source).into(),
            })
        })
        .collect()
}

/// Turns one entry on or off, the way Task Manager does. Takes the item rather than an id so that
/// the caller must have read it first: "switch off an entry that exists" is something a privileged
/// process may do for an unprivileged one, "write these bytes into HKLM" is not.
pub fn set_enabled(item: &StartupItem, enabled: bool) -> Result<()> {
    match item.source {
        StartupSource::TaskAtSignIn | StartupSource::TaskAtStart => return startup_tasks::set_enabled(item, enabled),
        StartupSource::Service => return startup_services::set_enabled(item, enabled),
        _ => {}
    }
    let folder = matches!(item.source, StartupSource::MachineStartupFolder | StartupSource::UserStartupFolder);
    // Shortcuts are filed under their file name, with the extension.
    let file = PathBuf::from(&item.command).file_name().map(|n| n.to_string_lossy().into_owned());
    let name = if folder { file.unwrap_or_default() } else { item.name.clone() };

    let key = Key::create(item.source.hive(), &item.source.approvals())?;
    let approval = switched(key.binary(&name).as_deref(), enabled, Timestamp::now());
    key.set(&name, &Value::Binary(approval.to_vec()))
}

/// The approval record after a switch. Starts from the one that is there: the bits of the first
/// byte other than the lowest are undocumented, and keeping them is free.
fn switched(existing: Option<&[u8]>, enabled: bool, now: Timestamp) -> [u8; 12] {
    let mut value: [u8; 12] = existing.and_then(|e| e.try_into().ok()).unwrap_or_default();
    if enabled {
        // The rest is when it was switched off, which it no longer is.
        value = [value[0] & 0xFE, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    } else {
        value[0] |= 1;
        if value[0] == 1 {
            // Nothing was there before; 3 is what Windows writes.
            value[0] = 3;
        }
        value[4..].copy_from_slice(&now.to_filetime().to_le_bytes());
    }
    value
}

/// Whether Windows will run an entry with this approval record. The lowest bit of the first byte
/// is "disabled" and the rest is not an enum: 2 and 6 are both on, 3 and 7 both off. No record
/// means on, since one only appears once something was switched off.
pub fn is_approved_enabled(approval: Option<&[u8]>) -> bool {
    approval.and_then(<[u8]>::first).is_none_or(|first| first & 1 == 0)
}

fn is_enabled(approvals: Option<&Key>, name: &str) -> bool {
    is_approved_enabled(approvals.and_then(|k| k.binary(name)).as_deref())
}

/// The executable a Run command points at, or `None` where that is not certain: no icon is better
/// than one from the wrong file.
pub fn resolve_executable(command: &str) -> Option<String> {
    let text = paths::expand_env(command.trim());
    if text.is_empty() {
        return None;
    }
    // Quotes say exactly where the path ends, so whether the file is there is not asked. A Store
    // app's launcher under WindowsApps is a link that reports itself as absent.
    if let Some(rest) = text.strip_prefix('"') {
        return Some(rest.split_once('"').map_or(rest, |(path, _)| if path.is_empty() { rest } else { path }).into());
    }
    if !text.contains(' ') {
        return Some(text);
    }
    // `C:\Program Files\A B\c.exe /x` could end at any of its spaces. The longest that exists wins.
    let ends = std::iter::once(text.len()).chain(text.rmatch_indices(' ').map(|(at, _)| at));
    ends.map(|end| text[..end].trim_end()).find(|path| !path.is_empty() && is_file(path)).map(Into::into)
}

fn is_file(path: &str) -> bool {
    let path = wide(path);
    let attributes = unsafe { GetFileAttributesW(PCWSTR(path.as_ptr())) };
    attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
}

pub(super) fn starts_with(text: &str, start: &str) -> bool {
    text.as_bytes().get(..start.len()).is_some_and(|head| head.eq_ignore_ascii_case(start.as_bytes()))
}

/// Alphabetical the way this account's language has it, ignoring case.
pub(super) fn compare(left: &str, right: &str) -> Ordering {
    let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    // A null name is the user's own locale.
    let order = unsafe {
        CompareStringEx(PCWSTR::null(), LINGUISTIC_IGNORECASE, &units(left), &units(right), None, None, None)
    };
    match order {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

/// Where entries of a source live, written the way somebody would go and look for them.
pub fn location_of(source: StartupSource) -> &'static str {
    match source {
        StartupSource::MachineRun => r"HKLM\...\CurrentVersion\Run",
        StartupSource::MachineRun32 => r"HKLM\...\CurrentVersion\Run (32-bit)",
        StartupSource::UserRun => r"HKCU\...\CurrentVersion\Run",
        StartupSource::MachineStartupFolder => "Startup folder (all users)",
        StartupSource::UserStartupFolder => "Startup folder",
        StartupSource::TaskAtSignIn => "Scheduled task, at sign-in",
        StartupSource::TaskAtStart => "Scheduled task, at Windows start",
        StartupSource::Service => "Service, starts with Windows",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_zero_is_the_disabled_flag_and_the_rest_of_the_byte_is_not_an_enum() {
        for (first, enabled) in [(2, true), (6, true), (3, false), (7, false)] {
            assert_eq!(is_approved_enabled(Some(&[first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])), enabled);
        }
        assert!(is_approved_enabled(None));
        assert!(is_approved_enabled(Some(&[])));
    }

    #[test]
    fn switching_keeps_the_bits_nobody_documented_and_notes_when_it_was_switched_off() {
        let now = Timestamp::from_filetime(0x0102_0304_0506_0708);
        let off = |first| [first, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1];
        for (before, enabled, after) in [
            (None, false, off(3)),
            (Some([2; 12]), false, [3, 2, 2, 2, 8, 7, 6, 5, 4, 3, 2, 1]),
            (Some([6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), false, off(7)),
            (Some(off(7)), true, [6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            (None, true, [0; 12]),
        ] {
            let result = switched(before.as_ref().map(|b| b.as_slice()), enabled, now);
            assert_eq!(result, after);
            assert_eq!(is_approved_enabled(Some(&result)), enabled);
        }
    }

    #[test]
    fn a_run_command_is_reduced_to_the_program_it_launches() {
        let teams = r"C:\Users\Someone\AppData\Local\Microsoft\WindowsApps\MSTeams_8wekyb3d8bbwe\ms-teams.exe";
        let explorer = paths::windows().join("explorer.exe").to_string_lossy().into_owned();
        for (command, expected) in [
            (r#""C:\Program Files\Steam\steam.exe" -silent"#, Some(r"C:\Program Files\Steam\steam.exe")),
            (r#""C:\Games\a.exe""#, Some(r"C:\Games\a.exe")),
            (r"C:\Windows\system32\thing.exe", Some(r"C:\Windows\system32\thing.exe")),
            // Unquoted, with a space, and no such file: there is no answer.
            (r"C:\Windows\system32\thing.exe /background", None),
            (&format!("\"{teams}\" msteams:system-initiated"), Some(teams)),
            (r"%windir%\explorer.exe /a b", Some(explorer.as_str())),
            ("", None),
            ("   ", None),
        ] {
            let resolved = resolve_executable(command);
            assert!(
                resolved.as_deref().map(str::to_lowercase) == expected.map(str::to_lowercase),
                "{command}: {resolved:?}"
            );
        }
    }

    #[test]
    fn scope_decides_which_half_of_the_program_can_switch_an_entry() {
        for source in StartupSource::ALL {
            let item = StartupItem {
                id: "id".into(),
                name: "Name".into(),
                source,
                command: "cmd".into(),
                executable_path: None,
                is_enabled: true,
                location: location_of(source).into(),
            };
            let own = matches!(source, StartupSource::UserRun | StartupSource::UserStartupFolder);
            assert_eq!(item.is_machine_wide(), !own);
            assert!(!item.location.is_empty());
        }
    }

    #[test]
    fn the_real_list_reads_and_every_id_is_there_once() {
        let items = list(true);
        let ids: std::collections::HashSet<_> = items.iter().map(|i| i.id.to_lowercase()).collect();
        assert_eq!(ids.len(), items.len());
        assert!(items.is_sorted_by(|a, b| compare(&a.name, &b.name).is_le()));
    }
}
