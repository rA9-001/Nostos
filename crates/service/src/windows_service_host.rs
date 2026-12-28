//! Runs some work as a Windows service.
//!
//! The Service Control Manager is strict in one way: the service has to report RUNNING quickly,
//! and must not return from its main function before the work is finished, or Windows takes it for
//! hung and kills it.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use nostos_core::{Cancel, Error, Result};
use nostos_system::service_control::service_installer::SERVICE_NAME;
use nostos_system::service_control::service_interop::{self, StatusReporter};
use windows::Win32::System::Services::{
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING,
    SERVICE_START_PENDING, SERVICE_STOP_PENDING, SERVICE_STOPPED,
};
use windows::core::PWSTR;

type Work = dyn Fn(&Cancel) -> Result<()> + Send + Sync;

struct Host {
    work: Box<Work>,
    stopping: Cancel,
    working: AtomicBool,
    status: OnceLock<StatusReporter>,
    /// Why there was no status to report.
    problem: OnceLock<Error>,
}

/// Windows calls plain functions, so what they work on has to be here.
static HOST: OnceLock<Host> = OnceLock::new();

/// Hands this process to the SCM and blocks until the service stops. `false` when the process was
/// not started by the SCM. Once in a process.
pub fn run_as_service(work: impl Fn(&Cancel) -> Result<()> + Send + Sync + 'static) -> Result<bool> {
    let host = HOST.get_or_init(|| Host {
        work: Box::new(work),
        stopping: Cancel::new(),
        working: AtomicBool::new(true),
        status: OnceLock::new(),
        problem: OnceLock::new(),
    });
    let started = service_interop::dispatch(SERVICE_NAME, service_main)?;
    host.problem.get().map_or(Ok(started), |problem| Err(problem.clone()))
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let Some(host) = HOST.get() else { return };
    let status = match StatusReporter::register(SERVICE_NAME, handle_control, std::ptr::null()) {
        Ok(status) => host.status.get_or_init(|| status),
        Err(e) => {
            // Nobody to report to; the SCM will notice that the process ends.
            let _ = host.problem.set(e);
            return;
        }
    };
    status.report(SERVICE_START_PENDING, 30_000, 0);
    status.report(SERVICE_RUNNING, 0, 0);
    let result = (host.work)(&host.stopping);
    host.working.store(false, Ordering::Relaxed);
    let failed = result.is_err_and(|e| !e.is_cancelled());
    status.report(SERVICE_STOPPED, 0, failed.into());
}

unsafe extern "system" fn handle_control(control: u32, _: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    let Some((host, status)) = HOST.get().and_then(|host| Some((host, host.status.get()?))) else { return 0 };
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            // Plenty of time: a revert that is under way has to finish, rather than leave the
            // machine half changed because the SCM lost patience.
            status.report(SERVICE_STOP_PENDING, 20_000, 0);
            host.stopping.cancel();
        }
        SERVICE_CONTROL_INTERROGATE => {
            let state = if !host.working.load(Ordering::Relaxed) {
                SERVICE_STOPPED
            } else if host.stopping.is_cancelled() {
                SERVICE_STOP_PENDING
            } else {
                SERVICE_RUNNING
            };
            status.report(state, 0, 0);
        }
        _ => {}
    }
    0
}
