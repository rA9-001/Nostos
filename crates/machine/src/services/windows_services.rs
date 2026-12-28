//! Reads and changes how Windows services start.
//!
//! The point of this module is what it refuses. A service whose absence is a preference (no
//! controller, no Bluetooth) belongs in the catalog; one whose absence is a fault (no sound, no
//! boot, no firewall) is refused here, below the catalog, so nothing can get around it.

use std::fmt;

use nostos_core::{Error, Result};
use nostos_sys::{WinResult, from_pwstr};
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{
    ERROR_DEPENDENT_SERVICES_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_NOT_ACTIVE, WIN32_ERROR,
};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService, ENUM_SERVICE_TYPE, OpenSCManagerW,
    OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfig2W, QueryServiceConfigW, QueryServiceStatus, SC_HANDLE,
    SC_MANAGER_CONNECT, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONTROL_STOP,
    SERVICE_DELAYED_AUTO_START_INFO, SERVICE_ERROR, SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS,
    SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED,
};
use windows::core::{HRESULT, HSTRING, PCWSTR};

/// The numbers are the service manager's, and the ones journals hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceStartType {
    /// By the boot loader. Drivers only; never changed here.
    Boot = 0,
    /// During kernel start. Drivers only; never changed here.
    System = 1,
    Automatic = 2,
    Manual = 3,
    /// Cannot be started by anything until this is changed back.
    Disabled = 4,
}

impl ServiceStartType {
    pub fn from_number(number: i64) -> Option<Self> {
        [Self::Boot, Self::System, Self::Automatic, Self::Manual, Self::Disabled]
            .into_iter()
            .find(|t| *t as i64 == number)
    }

    fn is_driver(self) -> bool {
        matches!(self, Self::Boot | Self::System)
    }
}

impl fmt::Display for ServiceStartType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceInfo {
    pub name: String,
    pub display_name: String,
    pub start_type: ServiceStartType,
    pub is_running: bool,
    /// Only ever true together with `Automatic`. Kept so a revert can tell the two apart.
    pub delayed_auto_start: bool,
}

/// What this program will not touch, whatever asks it to, and what would break. Two kinds only:
/// the PC stops working, or it stops defending itself. Anything merely unpopular belongs in the
/// catalog instead.
pub const PROTECTED: &[(&str, &str)] = &[
    // Turning BFE off silently takes the firewall with it.
    (
        "BFE",
        "Base Filtering Engine: Windows Firewall and IPsec stop filtering, while the firewall UI still reports itself as enabled.",
    ),
    ("mpssvc", "Windows Defender Firewall itself."),
    ("WinDefend", "Microsoft Defender Antivirus."),
    ("SecurityHealthService", "Windows Security. Disabling it hides the state of every other protection."),
    ("wscsvc", "Security Center, which is what tells you any of the above has been turned off."),
    // Missed at once, and hard to trace back.
    ("Audiosrv", "Windows Audio. There is no sound at all, and no message explaining why."),
    ("AudioEndpointBuilder", "Windows Audio Endpoint Builder: audio devices stop being enumerated."),
    ("EventLog", "Windows Event Log. Diagnosing anything afterwards becomes guesswork."),
    ("RpcSs", "RPC. Windows does not boot."),
    ("DcomLaunch", "DCOM Server Process Launcher. Windows does not boot."),
    ("PlugPlay", "Plug and Play: new hardware stops being detected."),
    ("Power", "Power service: power plans and CPU throttling policy stop applying."),
    ("ProfSvc", "User Profile Service. Sign-in fails."),
    ("Dhcp", "DHCP Client. The machine loses its IP address."),
    ("Dnscache", "DNS Client. Name resolution stops."),
    ("NlaSvc", "Network Location Awareness: the firewall cannot tell which profile to apply."),
    ("nsi", "Network Store Interface: networking stops."),
    ("CryptSvc", "Cryptographic Services: Windows Update and driver signature checks fail."),
    (
        "BrokerInfrastructure",
        "Background Tasks Infrastructure. Store apps and the shell misbehave in ways that look like corruption.",
    ),
];

/// Why this service is protected, or `None` when it is not.
pub fn protection_reason(service_name: &str) -> Option<&'static str> {
    PROTECTED.iter().find(|p| p.0.eq_ignore_ascii_case(service_name)).map(|p| p.1)
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn because(message: impl fmt::Display) -> impl FnOnce(Error) -> Error {
    move |e| Error { message: format!("{message} {}", e.message), ..e }
}

/// Opens one service. The manager itself is only ever asked for the right to connect: what may be
/// done to a service is decided by the rights asked of the service.
fn open(service_name: &str, access: u32) -> Result<Handle> {
    unsafe {
        let manager = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
            .win()
            .map(Handle)
            .map_err(because("Could not open the service control manager."))?;
        OpenServiceW(manager.0, &HSTRING::from(service_name), access).win().map(Handle)
    }
}

fn is(e: &Error, code: WIN32_ERROR) -> bool {
    e.code == Some(HRESULT::from_win32(code.0).0)
}

/// `None` when no such service is registered.
pub fn query(service_name: &str) -> Result<Option<ServiceInfo>> {
    let service = match open(service_name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS) {
        Ok(service) => service,
        Err(e) if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) => return Ok(None),
        Err(e) => return Err(because(format!("Could not open service '{service_name}'."))(e)),
    };
    let (display_name, start_type) = read_config(&service, service_name)?;
    let mut status = SERVICE_STATUS::default();
    let is_running =
        unsafe { QueryServiceStatus(service.0, &mut status) }.is_ok() && status.dwCurrentState != SERVICE_STOPPED;
    Ok(Some(ServiceInfo {
        name: service_name.into(),
        display_name,
        start_type,
        is_running,
        delayed_auto_start: start_type == ServiceStartType::Automatic && is_delayed(&service),
    }))
}

fn read_config(service: &Handle, service_name: &str) -> Result<(String, ServiceStartType)> {
    let mut needed = 0;
    // Fails with the size it wants; the texts it points at live in the same buffer.
    let _ = unsafe { QueryServiceConfigW(service.0, None, 0, &mut needed) };
    let mut buffer = vec![0u64; (needed as usize).max(size_of::<QUERY_SERVICE_CONFIGW>()).div_ceil(8)];
    let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    let size = buffer.len() as u32 * 8;
    unsafe { QueryServiceConfigW(service.0, Some(config), size, &mut needed) }
        .win()
        .map_err(because(format!("Could not read the config for '{service_name}'.")))?;
    let (display, start) = unsafe { (from_pwstr((*config).lpDisplayName), (*config).dwStartType.0) };
    let start_type = ServiceStartType::from_number(start.into())
        .ok_or_else(|| Error::other(format!("'{service_name}' has the unknown start type {start}.")))?;
    Ok((if display.is_empty() { service_name.into() } else { display }, start_type))
}

fn is_delayed(service: &Handle) -> bool {
    let mut flag = [0u8; size_of::<SERVICE_DELAYED_AUTO_START_INFO>()];
    let mut needed = 0;
    unsafe { QueryServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&mut flag), &mut needed) }
        .is_ok()
        && flag != [0; 4]
}

/// Changes how a service starts. Refuses protected ones and anything Windows loads as a driver:
/// Windows would allow it, and the PC would not come back.
pub fn set_start_type(service_name: &str, start_type: ServiceStartType) -> Result<()> {
    if let Some(reason) = protection_reason(service_name) {
        return Err(Error::other(format!(
            "'{service_name}' is on the protected list and will not be modified. {reason}"
        )));
    }
    if start_type.is_driver() {
        return Err(Error::invalid(
            "Boot and System start are for drivers. This tool only moves services between Automatic, Manual and \
             Disabled.",
        ));
    }
    let current = query(service_name)?
        .ok_or_else(|| Error::not_found(format!("No service named '{service_name}' is registered on this machine.")))?;
    if current.start_type.is_driver() {
        return Err(Error::other(format!(
            "'{service_name}' starts at {} scope, which means it is a driver rather than a background service. \
             Changing it can leave the machine unbootable.",
            current.start_type
        )));
    }
    configure_start(&open_to_change(service_name)?, start_type)
        .map_err(because(format!("Could not set '{service_name}' to {start_type}.")))
}

fn open_to_change(service_name: &str) -> Result<Handle> {
    open(service_name, SERVICE_CHANGE_CONFIG)
        .map_err(because(format!("Could not open service '{service_name}' for writing.")))
}

fn configure_start(service: &Handle, start_type: ServiceStartType) -> Result<()> {
    let none = PCWSTR::null();
    unsafe {
        ChangeServiceConfigW(
            service.0,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            SERVICE_START_TYPE(start_type as u32),
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            none,
            none,
            None,
            none,
            none,
            none,
            none,
        )
    }
    .win()
}

fn configure_delayed(service: &Handle, delayed: bool) -> Result<()> {
    let info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: delayed.into() };
    unsafe { ChangeServiceConfig2W(service.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const info).cast())) }
        .win()
}

/// Sets both at once, as `sc config start=` does. For the services other programs installed, which
/// the startup list switches; those are never the protected ones.
pub(super) fn configure(service_name: &str, start_type: ServiceStartType, delayed: bool) -> Result<()> {
    let service = open(service_name, SERVICE_CHANGE_CONFIG)?;
    configure_start(&service, start_type)?;
    if start_type == ServiceStartType::Automatic { configure_delayed(&service, delayed) } else { Ok(()) }
}

/// Stops a service if it runs. `false`, with the reason, when it refuses: something else still
/// using it is a reason to leave it until the next start, not to fail an apply that worked.
pub fn try_stop(service_name: &str) -> Result<(bool, String)> {
    if let Some(reason) = protection_reason(service_name) {
        return Err(Error::other(format!(
            "'{service_name}' is on the protected list and will not be stopped. {reason}"
        )));
    }
    let Ok(service) = open(service_name, SERVICE_STOP | SERVICE_QUERY_STATUS) else {
        return Ok((false, format!("could not open '{service_name}' to stop it")));
    };
    let mut status = SERVICE_STATUS::default();
    if unsafe { QueryServiceStatus(service.0, &mut status) }.is_ok() && status.dwCurrentState == SERVICE_STOPPED {
        return Ok((true, "already stopped".into()));
    }
    Ok(match unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) }.win() {
        Ok(()) => (true, "stopped".into()),
        Err(e) if is(&e, ERROR_SERVICE_NOT_ACTIVE) => (true, "already stopped".into()),
        Err(e) if is(&e, ERROR_DEPENDENT_SERVICES_RUNNING) => {
            (false, "still in use by another service, so it keeps running until the next reboot".into())
        }
        Err(e) => {
            let code = e.code.unwrap_or_default() & 0xFFFF;
            (false, format!("stop refused (error {code}), so it keeps running until the next reboot"))
        }
    })
}

/// Only means anything for `Automatic`, and only a revert needs it: putting a service back to
/// plain Automatic when it was on Automatic (Delayed Start) would start it earlier than before.
pub fn set_delayed_auto_start(service_name: &str, delayed: bool) -> Result<()> {
    if let Some(reason) = protection_reason(service_name) {
        return Err(Error::other(format!("'{service_name}' is on the protected list. {reason}")));
    }
    configure_delayed(&open_to_change(service_name)?, delayed)
        .map_err(because(format!("Could not set the delayed-auto-start flag on '{service_name}'.")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_would_break_the_pc_is_protected_and_a_matter_of_taste_is_not() {
        // No boot, no sign-in, no network, no sound, no defence. The list may not go below this.
        for name in [
            "RpcSs",
            "DcomLaunch",
            "ProfSvc",
            "Dhcp",
            "Dnscache",
            "nsi",
            "Audiosrv",
            "AudioEndpointBuilder",
            "BFE",
            "mpssvc",
            "WinDefend",
            "bfe",
        ] {
            assert!(protection_reason(name).is_some(), "{name}");
        }
        for name in ["XboxGipSvc", "XblAuthManager", "Spooler", "bthserv"] {
            assert_eq!(protection_reason(name), None);
        }
    }

    #[test]
    fn every_protected_entry_explains_what_breaks() {
        for (name, reason) in PROTECTED {
            assert!(reason.len() > 25 && reason.ends_with('.'), "{name}");
        }
    }

    #[test]
    fn protected_services_and_driver_start_types_are_refused_before_anything_is_opened() {
        for name in ["WinDefend", "Dhcp"] {
            let refusals = [
                set_start_type(name, ServiceStartType::Disabled).unwrap_err(),
                try_stop(name).unwrap_err(),
                set_delayed_auto_start(name, true).unwrap_err(),
            ];
            assert!(refusals.iter().all(|e| e.message.contains("protected list")));
        }
        for start in [ServiceStartType::Boot, ServiceStartType::System] {
            assert!(set_start_type("Spooler", start).unwrap_err().message.contains("drivers"));
        }
    }

    #[test]
    fn a_service_reads_without_rights_and_a_missing_one_is_not_an_error() {
        let rpc = query("RpcSs").unwrap().unwrap();
        assert_eq!(
            (rpc.start_type, rpc.is_running, rpc.delayed_auto_start),
            (ServiceStartType::Automatic, true, false)
        );
        assert_ne!(rpc.display_name, "");
        assert_eq!(query("NostosNoSuchService").unwrap(), None);
    }
}
