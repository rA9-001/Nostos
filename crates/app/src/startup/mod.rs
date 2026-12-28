//! From a double click to a connected window.

pub mod bootstrapper;
pub mod carried_files;
pub mod embedded_service;
mod shipped_state;
pub mod startup_step;
pub mod system_remover;
pub mod watch_control;

pub use bootstrapper::{BootstrapResult, Bootstrapper};
pub use startup_step::{StartupStep, StepId, StepStatus};

/// The window could not be shown at all, so a message box is the only thing left.
pub fn report_fatal(why: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    use windows::core::{HSTRING, w};
    unsafe { MessageBoxW(None, &HSTRING::from(why), w!("Nostos"), MB_ICONERROR) };
}
