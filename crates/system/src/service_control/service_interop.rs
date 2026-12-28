//! The Service Control Manager, from both sides: opening and reading services, and being one.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use nostos_core::{Error, Result};
use nostos_sys::{from_pwstr, wide, win_error};
use windows::Win32::Foundation::{ERROR_FAILED_SERVICE_CONTROLLER_CONNECT, WIN32_ERROR};
use windows::Win32::System::Services::*;
use windows::core::{Owned, PCWSTR, PWSTR};

/// Closes itself.
pub type ServiceHandle = Owned<SC_HANDLE>;

/// `SC_MANAGER_CONNECT` is enough to query and needs no administrator rights.
pub fn open_manager(access: u32) -> windows::core::Result<ServiceHandle> {
    unsafe { OpenSCManagerW(None, None, access).map(|h| Owned::new(h)) }
}

pub fn open_service(manager: &ServiceHandle, name: &str, access: u32) -> windows::core::Result<ServiceHandle> {
    let name = wide(name);
    unsafe { OpenServiceW(**manager, PCWSTR(name.as_ptr()), access).map(|h| Owned::new(h)) }
}

/// Whether a call failed with this Win32 error.
pub fn is(e: &windows::core::Error, code: WIN32_ERROR) -> bool {
    e.code() == code.to_hresult()
}

/// The error with a message of ours, keeping Windows' code.
pub fn failed(message: &str) -> impl Fn(windows::core::Error) -> Error + '_ {
    move |e| Error { message: message.to_string(), ..win_error(e) }
}

pub fn status(service: &ServiceHandle) -> windows::core::Result<SERVICE_STATUS> {
    let mut status = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(**service, &mut status) }.map(|()| status)
}

/// What the registration says, as far as anything here asks.
#[derive(Clone, Debug, PartialEq)]
pub struct ServiceConfigInfo {
    pub start_type: SERVICE_START_TYPE,
    pub binary_path_name: String,
    pub display_name: String,
}

pub fn config(service: &ServiceHandle) -> windows::core::Result<ServiceConfigInfo> {
    // A header followed by the strings it points into, so the size has to be asked for first.
    let mut needed = 0;
    let sized = unsafe { QueryServiceConfigW(**service, None, 0, &mut needed) };
    if needed == 0 {
        sized?;
    }
    // u64, because the structure holds pointers and has to be aligned for them.
    let mut buffer = vec![0u64; (needed as usize).max(size_of::<QUERY_SERVICE_CONFIGW>()).div_ceil(8)];
    let header = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    unsafe {
        QueryServiceConfigW(**service, Some(header), (buffer.len() * 8) as u32, &mut needed)?;
        let header = &*header;
        Ok(ServiceConfigInfo {
            start_type: header.dwStartType,
            binary_path_name: from_pwstr(header.lpBinaryPathName),
            display_name: from_pwstr(header.lpDisplayName),
        })
    }
}

/// Hands this process to the SCM and blocks until the service stops. `false` when the process was
/// not started by the SCM, which is how a program run by hand finds out.
pub fn dispatch(name: &str, main: unsafe extern "system" fn(u32, *mut PWSTR)) -> Result<bool> {
    let mut name = wide(name);
    let table = [
        SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_mut_ptr()), lpServiceProc: Some(main) },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    match unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } {
        Ok(()) => Ok(true),
        Err(e) if is(&e, ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) => Ok(false),
        Err(e) => Err(failed("StartServiceCtrlDispatcher failed.")(e)),
    }
}

/// Tells the SCM how the running service is doing.
pub struct StatusReporter {
    handle: SERVICE_STATUS_HANDLE,
    check_point: AtomicU32,
}

// The handle is a number the SCM looks up, and SetServiceStatus may be called from any thread.
unsafe impl Send for StatusReporter {}
unsafe impl Sync for StatusReporter {}

impl StatusReporter {
    /// Call from the service's main function. `context` is what `handler` gets as its last
    /// argument, and has to stay valid until the process ends.
    pub fn register(
        name: &str,
        handler: unsafe extern "system" fn(u32, u32, *mut c_void, *mut c_void) -> u32,
        context: *const c_void,
    ) -> Result<Self> {
        let name = wide(name);
        let handle = unsafe { RegisterServiceCtrlHandlerExW(PCWSTR(name.as_ptr()), Some(handler), Some(context)) }
            .map_err(failed("RegisterServiceCtrlHandlerEx failed; the service cannot report status."))?;
        Ok(Self { handle, check_point: AtomicU32::new(1) })
    }

    pub fn report(&self, state: SERVICE_STATUS_CURRENT_STATE, wait_hint_ms: u32, win32_exit_code: u32) {
        let pending = state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING;
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: win32_exit_code,
            dwServiceSpecificExitCode: 0,
            // A pending state has to advance this with each report, or the SCM assumes a hang.
            dwCheckPoint: if pending { self.check_point.fetch_add(1, Ordering::Relaxed) } else { 0 },
            dwWaitHint: wait_hint_ms,
        };
        let _ = unsafe { SetServiceStatus(self.handle, &status) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;

    #[test]
    fn a_service_every_windows_has_can_be_read_without_rights() {
        let manager = open_manager(SC_MANAGER_CONNECT).unwrap();
        let service = open_service(&manager, "RpcSs", SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG).unwrap();
        assert_eq!(status(&service).unwrap().dwCurrentState, SERVICE_RUNNING);
        let config = config(&service).unwrap();
        assert_eq!(config.start_type, SERVICE_AUTO_START);
        assert!(config.binary_path_name.to_lowercase().contains("svchost.exe"));
        assert!(!config.display_name.is_empty());

        let missing = open_service(&manager, "NostosTestsNoSuchService", SERVICE_QUERY_STATUS).err().unwrap();
        assert!(is(&missing, ERROR_SERVICE_DOES_NOT_EXIST));
    }

    #[test]
    fn a_program_run_by_hand_is_not_a_service() {
        unsafe extern "system" fn main(_: u32, _: *mut PWSTR) {}
        assert!(!dispatch("NostosTests", main).unwrap());
    }
}
