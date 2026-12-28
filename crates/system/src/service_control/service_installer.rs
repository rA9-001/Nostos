//! Install, uninstall, start, stop and query the background service.
//!
//! Queries ask for read-only access, so the app can look at every launch without a prompt. Only
//! the functions that change something need administrator rights.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nostos_core::{Error, Result};
use nostos_sys::wide;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE,
};
use windows::Win32::System::Services::*;
use windows::core::{BOOL, Owned, PCWSTR, PWSTR};

use super::service_configuration::ServiceConfiguration;
use super::service_interop::{ServiceHandle, config, failed, is, open_manager, open_service, status};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    NotInstalled,
    Stopped,
    Starting,
    Stopping,
    Running,
    Unknown,
}

impl fmt::Display for ServiceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

pub const SERVICE_NAME: &str = "Nostos";

/// Spelled out: this is what somebody sees in services.msc months later.
pub const DISPLAY_NAME: &str = "Nostos Windows Utility";

const DESCRIPTION: &str = "Applies and reverts changes to Windows on request, and re-applies the ones Windows has \
                           reset behind your back. Does not watch running processes, and never undoes a change on its \
                           own. Every change is journaled and revertible.";

/// Registers the service, or points an existing registration at this executable: a folder that
/// was moved would otherwise leave behind a service nothing in the app can repair.
/// `allowed_sid` is the account admitted on the control pipe; the caller's own when `None`.
pub fn install(binary_path: impl AsRef<Path>, allowed_sid: Option<&str>) -> Result<()> {
    let binary = binary_path.as_ref();
    if !binary.is_file() {
        return Err(Error::not_found(format!("Service executable not found: {}", binary.display())));
    }
    let manager = manager_for_changes()?;
    // "run" tells the started process that it is the service and not a console call.
    let command_line = wide(format!("\"{}\" run", binary.display()));
    let command_line = PCWSTR(command_line.as_ptr());

    let service = match open_service(&manager, SERVICE_NAME, SERVICE_ALL_ACCESS) {
        Ok(service) => {
            unsafe {
                ChangeServiceConfigW(
                    *service,
                    ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    SERVICE_AUTO_START,
                    SERVICE_ERROR(SERVICE_NO_CHANGE),
                    command_line,
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .map_err(failed("ChangeServiceConfig failed."))?;
            service
        }
        Err(e) if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) => {
            let (name, display) = (wide(SERVICE_NAME), wide(DISPLAY_NAME));
            unsafe {
                CreateServiceW(
                    *manager,
                    PCWSTR(name.as_ptr()),
                    PCWSTR(display.as_ptr()),
                    SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    command_line,
                    None,
                    None,
                    None,
                    // No account means LocalSystem, which machine-wide changes need.
                    None,
                    None,
                )
                .map(|h| Owned::new(h))
            }
            .map_err(failed("CreateService failed."))?
        }
        Err(e) => return Err(failed("OpenService failed.")(e)),
    };
    configure(&service)?;

    // Without this the pipe admits only SYSTEM and administrators, and the app could not reach
    // the service it has just set up.
    let mut configuration = ServiceConfiguration::load();
    let sid = match allowed_sid {
        Some(sid) => sid.to_string(),
        None => ServiceConfiguration::current_user_sid()?,
    };
    if !configuration.allowed_sids.contains(&sid) {
        configuration.allowed_sids.push(sid);
    }
    configuration.save()
}

fn configure(service: &ServiceHandle) -> Result<()> {
    let mut text = wide(DESCRIPTION);
    let description = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(text.as_mut_ptr()) };
    configure_2(service, SERVICE_CONFIG_DESCRIPTION, &description, "Setting the description failed.")?;

    // Out of the way of the boot: nothing here is needed in the first seconds of a session.
    let delayed = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: BOOL(1) };
    configure_2(service, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, &delayed, "Setting delayed autostart failed.")?;

    // A dead service fails quietly, which is the worst way. Three escalating restarts, then it
    // is left alone.
    let mut actions = [5_000, 15_000, 60_000].map(|delay| SC_ACTION { Type: SC_ACTION_RESTART, Delay: delay });
    let failure = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: 86_400, // seconds; the failure count is forgotten after a day
        cActions: actions.len() as u32,
        lpsaActions: actions.as_mut_ptr(),
        ..Default::default()
    };
    configure_2(service, SERVICE_CONFIG_FAILURE_ACTIONS, &failure, "Setting failure actions failed.")
}

fn configure_2<T>(service: &ServiceHandle, level: SERVICE_CONFIG, info: &T, problem: &str) -> Result<()> {
    unsafe { ChangeServiceConfig2W(**service, level, Some((&raw const *info).cast())) }.map_err(failed(problem))
}

/// Fine when it is not installed.
pub fn uninstall() -> Result<()> {
    let manager = manager_for_changes()?;
    let service = match open_service(&manager, SERVICE_NAME, SERVICE_ALL_ACCESS) {
        Ok(service) => service,
        Err(e) if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(()),
        Err(e) => return Err(failed("OpenService failed.")(e)),
    };
    try_stop(&service)?;
    unsafe { DeleteService(*service) }.map_err(failed("DeleteService failed."))
}

pub fn start() -> Result<()> {
    let service = service_for_changes()?;
    match unsafe { StartServiceW(*service, None) } {
        Ok(()) => wait_for_state(&service, SERVICE_RUNNING),
        Err(e) if is(&e, ERROR_SERVICE_ALREADY_RUNNING) => {}
        Err(e) => return Err(failed("StartService failed.")(e)),
    }
    Ok(())
}

/// Fine when it is not running.
pub fn stop() -> Result<()> {
    try_stop(&service_for_changes()?)
}

pub fn is_installed() -> bool {
    query_state() != ServiceState::NotInstalled
}

/// Needs no rights and never fails; `Unknown` when Windows does not say.
pub fn query_state() -> ServiceState {
    let Ok(manager) = open_manager(SC_MANAGER_CONNECT) else {
        return ServiceState::Unknown;
    };
    let service = match open_service(&manager, SERVICE_NAME, SERVICE_QUERY_STATUS) {
        Ok(service) => service,
        Err(e) if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) => return ServiceState::NotInstalled,
        Err(_) => return ServiceState::Unknown,
    };
    match status(&service).map(|s| s.dwCurrentState) {
        Ok(SERVICE_STOPPED) => ServiceState::Stopped,
        Ok(SERVICE_START_PENDING) => ServiceState::Starting,
        Ok(SERVICE_STOP_PENDING) => ServiceState::Stopping,
        Ok(SERVICE_RUNNING) => ServiceState::Running,
        _ => ServiceState::Unknown,
    }
}

/// The executable the SCM would start; `None` when the service is not installed or cannot be
/// read. Shows when a registration points at a copy that no longer exists.
pub fn query_binary_path() -> Option<PathBuf> {
    let manager = open_manager(SC_MANAGER_CONNECT).ok()?;
    let service = open_service(&manager, SERVICE_NAME, SERVICE_QUERY_CONFIG).ok()?;
    executable_from_command_line(&config(&service).ok()?.binary_path_name).map(PathBuf::from)
}

/// Without the quotes and the trailing "run".
fn executable_from_command_line(command_line: &str) -> Option<&str> {
    let line = command_line.trim();
    if let Some(rest) = line.strip_prefix('"') {
        return rest.split_once('"').map(|(path, _)| path).filter(|p| !p.is_empty());
    }
    // We only ever register a quoted path, so this is somebody else's: up to the first space.
    line.split(' ').next().filter(|p| !p.is_empty())
}

fn try_stop(service: &ServiceHandle) -> Result<()> {
    let mut ignored = SERVICE_STATUS::default();
    match unsafe { ControlService(**service, SERVICE_CONTROL_STOP, &mut ignored) } {
        Ok(()) => wait_for_state(service, SERVICE_STOPPED),
        Err(e) if is(&e, ERROR_SERVICE_NOT_ACTIVE) => {}
        Err(e) => return Err(failed("ControlService(STOP) failed.")(e)),
    }
    Ok(())
}

fn wait_for_state(service: &ServiceHandle, desired: SERVICE_STATUS_CURRENT_STATE) {
    // The service may be finishing a revert; it gets the time the SCM was told about.
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        if !status(service).is_ok_and(|s| s.dwCurrentState != desired) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn service_for_changes() -> Result<ServiceHandle> {
    open_service(&manager_for_changes()?, SERVICE_NAME, SERVICE_ALL_ACCESS).map_err(|e| {
        if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) {
            Error::not_found("The optimizer service is not installed.")
        } else {
            failed("OpenService failed.")(e)
        }
    })
}

fn manager_for_changes() -> Result<ServiceHandle> {
    open_manager(SC_MANAGER_ALL_ACCESS).map_err(|e| {
        let denied = is(&e, ERROR_ACCESS_DENIED);
        failed(if denied { "Managing the service requires administrator rights." } else { "OpenSCManager failed." })(e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_executable_is_taken_out_of_a_command_line() {
        for (line, expected) in [
            (
                r#""C:\Program Files\Nostos\Nostos.Service.exe" run"#,
                Some(r"C:\Program Files\Nostos\Nostos.Service.exe"),
            ),
            (r#"  "C:\x.exe""#, Some(r"C:\x.exe")),
            (r"C:\x.exe run", Some(r"C:\x.exe")),
            (r"C:\x.exe", Some(r"C:\x.exe")),
            (r#""C:\unclosed"#, None),
            (r#""""#, None),
            ("  ", None),
        ] {
            assert_eq!(executable_from_command_line(line), expected, "{line}");
        }
    }

    #[test]
    fn asking_needs_no_rights_and_agrees_with_itself() {
        assert_eq!(query_binary_path().is_some(), is_installed());
    }

    #[test]
    fn a_missing_executable_is_refused_before_anything_is_opened() {
        assert!(install(r"C:\no\such\Nostos.Service.exe", None).unwrap_err().message.contains("not found"));
    }
}
