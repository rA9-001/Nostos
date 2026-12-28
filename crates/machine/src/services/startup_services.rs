//! Services of other programs that start with Windows: updaters, launchers' helpers, vendor tools.
//!
//! Switching one off sets it to start when needed rather than disabling it, so a program that asks
//! for its service still gets it. A mark in the service's own key keeps it on the list, as off, and
//! remembers the start it had.

use nostos_core::{Error, ErrorKind, Result};
use nostos_sys::paths::{self, expand_env};
use nostos_sys::registry::{HKLM, Key, Value};
use nostos_sys::{from_wide, wide};
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::core::PCWSTR;

use super::startup_items::{self, StartupItem, StartupSource, starts_with};
use super::windows_services::{self, ServiceStartType};

const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";

/// 1 on a service that started automatically before Nostos set it to manual, 2 when delayed.
pub const MARK: &str = "NostosStartedAutomatically";

const AUTOMATIC: u32 = 2;

pub fn list() -> Vec<StartupItem> {
    let Some(services) = Key::open(HKLM, SERVICES) else { return Vec::new() };
    let windows = paths::windows().to_string_lossy().into_owned();
    services.subkeys().iter().filter_map(|name| item(&services.subkey(name)?, name, &windows)).collect()
}

fn item(key: &Key, name: &str, windows: &str) -> Option<StartupItem> {
    // Most entries are drivers or start by hand. One read settles those.
    let start = key.dword("Start").unwrap_or(0);
    let marked = start != AUTOMATIC && key.dword(MARK).is_some();
    if start != AUTOMATIC && !marked {
        return None;
    }
    let service_type = key.dword("Type").unwrap_or(0);
    let protected = key.dword("LaunchProtected").unwrap_or(0);
    let image = key.string("ImagePath").unwrap_or_default();
    if !is_offered_in(name, service_type, start, marked, protected, &image, windows) {
        return None;
    }
    Some(StartupItem {
        id: format!("service:{name}"),
        name: display_name(key.string_expanded("DisplayName"), name),
        source: StartupSource::Service,
        executable_path: startup_items::resolve_executable(&image),
        command: image,
        is_enabled: start == AUTOMATIC,
        location: startup_items::location_of(StartupSource::Service).into(),
    })
}

/// A program's own service (not a driver), automatic or set to manual by Nostos, and not part of
/// Windows, its antivirus or Nostos.
pub fn is_offered(name: &str, service_type: u32, start: u32, marked: bool, protected: u32, image_path: &str) -> bool {
    let windows = paths::windows();
    is_offered_in(name, service_type, start, marked, protected, image_path, &windows.to_string_lossy())
}

fn is_offered_in(
    name: &str,
    service_type: u32,
    start: u32,
    marked: bool,
    protected: u32,
    image: &str,
    windows: &str,
) -> bool {
    if service_type & 0x30 == 0
        || protected != 0
        || (start != AUTOMATIC && !marked)
        || name.eq_ignore_ascii_case("Nostos")
    {
        return false;
    }
    let image = expand_env(image.trim().trim_matches('"'));
    !image.is_empty()
        && !starts_with(&image, windows)
        && !starts_with(&image, r"\SystemRoot")
        && !starts_with(&image, "system32")
        && !nostos_core::text::contains_ignore_case(&image, r"\Microsoft\Windows Defender")
}

/// Manual when off, its old automatic start when on. Needs administrator rights.
pub fn set_enabled(item: &StartupItem, enabled: bool) -> Result<()> {
    let name = item.id.strip_prefix("service:").unwrap_or(&item.id);
    let key = Key::open_write(HKLM, &format!("{SERVICES}\\{name}")).map_err(|e| match e.kind {
        ErrorKind::NotFound => Error::not_found("the service is no longer installed"),
        _ => refused(e),
    })?;
    if enabled {
        let delayed = key.dword(MARK) == Some(2);
        windows_services::configure(name, ServiceStartType::Automatic, delayed).map_err(refused)?;
        key.delete_value(MARK)
    } else {
        let delayed = key.dword("DelayedAutostart") == Some(1);
        windows_services::configure(name, ServiceStartType::Manual, false).map_err(refused)?;
        key.set(MARK, &Value::Dword(if delayed { 2 } else { 1 }))
    }
}

fn refused(e: Error) -> Error {
    if e.kind == ErrorKind::Access {
        Error { message: "changing a service needs administrator rights".into(), ..e }
    } else {
        e
    }
}

/// The name people know it by, which may be a reference into the program's resources.
fn display_name(name: Option<String>, fallback: &str) -> String {
    let Some(name) = name.filter(|n| !n.trim().is_empty()) else { return fallback.into() };
    if !name.starts_with('@') {
        return name;
    }
    let source = wide(&name);
    let mut buffer = [0u16; 512];
    match unsafe { SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut buffer, None) } {
        Ok(()) => from_wide(&buffer),
        Err(_) => fallback.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_other_softwares_own_services_are_offered() {
        let brave = r#""C:\Program Files (x86)\BraveSoftware\Update\BraveUpdate.exe" /svc"#;
        let defender = r#""C:\ProgramData\Microsoft\Windows Defender\Platform\4.18\MsMpEng.exe""#;
        let shared = r"%SystemRoot%\System32\svchost.exe -k LocalServiceNetworkRestricted";
        for (name, kind, start, marked, protected, image, offered) in [
            ("brave", 0x10, 2, false, 0, brave, true),
            ("set to manual by Nostos", 0x10, 3, true, 0, brave, true),
            ("manual all along", 0x10, 3, false, 0, r"C:\Program Files\Other\svc.exe", false),
            ("Audiosrv", 0x20, 2, false, 0, shared, false),
            ("old style", 0x10, 2, false, 0, r"\SystemRoot\System32\x.exe", false),
            ("WinDefend", 0x10, 2, false, 0, defender, false),
            ("Nostos", 0x10, 2, false, 0, r"C:\Program Files\Nostos\Nostos.Service.exe run", false),
            ("protected", 0x10, 2, false, 1, r"C:\Program Files\Anti\svc.exe", false),
            ("driver", 0x01, 2, false, 0, r"C:\Program Files\Thing\drv.sys", false),
            ("empty", 0x10, 2, false, 0, "", false),
        ] {
            assert_eq!(is_offered(name, kind, start, marked, protected, image), offered, "{name}");
        }
    }
}
