//! A permanent CPU priority for an executable, which the loader applies each time it starts.
//!
//! Kept in `Image File Execution Options\<image>.exe\PerfOptions\CpuPriorityClass`. That key is
//! machine-wide and matched on the bare file name, so it covers every `cs2.exe` in any folder. Its
//! `Debugger` value is a well-known malware trick: nothing here touches it, and `clear` never
//! deletes a key that holds anything but our own value.

use nostos_core::{Error, Result};
use nostos_sys::registry::{HKLM, Key, Value};
use nostos_sys::wide;
use windows::Win32::System::Registry::{KEY_WOW64_64KEY, RegDeleteKeyExW};
use windows::core::PCWSTR;

use super::process_control::ProcessPriorityClass;
use super::registry_access::{self, RegistryValueRef};

const IFEO: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
const PERF_OPTIONS: &str = "PerfOptions";
const VALUE: &str = "CpuPriorityClass";

/// The loader has a numbering of its own: High is 3 here and 128 for a running process, and mixing
/// them up pins a game to a priority Windows does not know. Realtime is refused on purpose: one
/// that applies before anything is running could not be taken back.
pub fn to_ifeo(priority: ProcessPriorityClass) -> Result<u32> {
    Ok(match priority {
        ProcessPriorityClass::Idle => 1,
        ProcessPriorityClass::Normal => 2,
        ProcessPriorityClass::High => 3,
        ProcessPriorityClass::BelowNormal => 5,
        ProcessPriorityClass::AboveNormal => 6,
        ProcessPriorityClass::RealTime => {
            return Err(Error::invalid(
                "Image File Execution Options has no constant for this priority class. Realtime in particular is \
                 deliberately unreachable here.",
            ));
        }
    })
}

pub fn from_ifeo(value: u32) -> Option<ProcessPriorityClass> {
    Some(match value {
        1 => ProcessPriorityClass::Idle,
        2 => ProcessPriorityClass::Normal,
        3 => ProcessPriorityClass::High,
        5 => ProcessPriorityClass::BelowNormal,
        6 => ProcessPriorityClass::AboveNormal,
        _ => return None,
    })
}

pub fn describe(value: u32) -> String {
    from_ifeo(value).map_or_else(|| format!("unrecognised ({value})"), |p| p.to_string())
}

/// The file name the loader matches, from what a person or a picker gives: `cs2`, `cs2.exe` or a
/// whole path, quoted or not.
pub fn normalise_image_name(name: &str) -> Result<String> {
    let trimmed = name.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err(Error::invalid("Empty image name."));
    }
    let leaf = trimmed.rsplit(['\\', '/', ':']).next().unwrap_or_default();
    if leaf.is_empty() {
        return Err(Error::invalid(format!("'{name}' names no file.")));
    }
    let has_extension = leaf.len() >= 4 && leaf.as_bytes()[leaf.len() - 4..].eq_ignore_ascii_case(b".exe");
    Ok(if has_extension { leaf.into() } else { format!("{leaf}.exe") })
}

/// `None` when the image has no permanent priority.
pub fn read(image_name: &str) -> Result<Option<u32>> {
    Ok(registry_access::read(&reference(&normalise_image_name(image_name)?))?.and_then(|v| v.as_dword()))
}

pub fn set(image_name: &str, ifeo_value: u32) -> Result<()> {
    registry_access::write(&reference(&normalise_image_name(image_name)?), &Value::Dword(ifeo_value))
}

/// Removes the priority, and the keys around it that are then empty.
pub fn clear(image_name: &str) -> Result<()> {
    let image = normalise_image_name(image_name)?;
    registry_access::delete_value(&reference(&image))?;

    let Some(ifeo) = Key::try_open(HKLM, IFEO)? else { return Ok(()) };
    for path in [format!("{image}\\{PERF_OPTIONS}"), image] {
        let empty = ifeo.subkey(&path).is_some_and(|k| k.value_names().is_empty() && k.subkeys().is_empty());
        if empty {
            let path = wide(&path);
            // Refuses a key with keys below it, so one added this instant is not lost.
            let code = unsafe { RegDeleteKeyExW(ifeo.raw(), PCWSTR(path.as_ptr()), KEY_WOW64_64KEY.0, None) };
            if code.is_err() {
                return Err(nostos_sys::win32_error(code.0));
            }
        }
    }
    Ok(())
}

/// Every image with a permanent priority, whoever set it: a snapshot has to be the machine as it
/// was. An entry that cannot be read is one we cannot have set, and is left out.
pub fn all() -> Vec<(String, u32)> {
    let Some(ifeo) = Key::open(HKLM, IFEO) else { return Vec::new() };
    let priority = |image: &str| ifeo.subkey(&format!("{image}\\{PERF_OPTIONS}"))?.dword(VALUE);
    ifeo.subkeys().into_iter().filter_map(|image| priority(&image).map(|v| (image, v))).collect()
}

fn reference(image: &str) -> RegistryValueRef {
    RegistryValueRef::new("HKLM", format!("{IFEO}\\{image}\\{PERF_OPTIONS}"), VALUE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loader_has_its_own_numbering_and_realtime_has_no_permanent_form() {
        for (priority, expected) in [
            (ProcessPriorityClass::Idle, 1),
            (ProcessPriorityClass::Normal, 2),
            (ProcessPriorityClass::High, 3),
            (ProcessPriorityClass::BelowNormal, 5),
            (ProcessPriorityClass::AboveNormal, 6),
        ] {
            assert_eq!(to_ifeo(priority).unwrap(), expected);
            assert_eq!(from_ifeo(expected), Some(priority));
        }
        assert!(to_ifeo(ProcessPriorityClass::RealTime).is_err());
        assert_eq!(from_ifeo(4), None);
        assert_eq!((describe(4).as_str(), describe(3).as_str()), ("unrecognised (4)", "High"));
    }

    #[test]
    fn every_way_of_spelling_an_executable_becomes_one() {
        for (given, expected) in [
            ("cs2", "cs2.exe"),
            ("cs2.exe", "cs2.exe"),
            ("CS2.EXE", "CS2.EXE"),
            (r"C:\Program Files\Game\cs2.exe", "cs2.exe"),
            ("C:/Games/cs2.exe", "cs2.exe"),
            ("  cs2.exe  ", "cs2.exe"),
            (r#""C:\Games\cs2.exe""#, "cs2.exe"),
            ("é", "é.exe"),
        ] {
            assert_eq!(normalise_image_name(given).unwrap(), expected);
        }
        for refused in ["", "   ", r"C:\Games\", "\"\""] {
            assert!(normalise_image_name(refused).is_err(), "{refused}");
        }
    }
}
