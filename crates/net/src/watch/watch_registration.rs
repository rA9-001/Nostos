//! Starting the watcher with Windows, and starting and stopping it now.
//!
//! It starts from this account's Run key like any other program, so it shows on the Startup page
//! and can be switched off there too. It runs as the signed-in user, which is what it needs: it
//! measures this user's connection and writes to this user's folder.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use nostos_core::Result;
use nostos_sys::Handle;
use nostos_sys::registry::{self, HKCU, Value};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};

use super::processes;

pub const EXE_NAME: &str = "nostos-watch.exe";
pub const RUN_VALUE: &str = "Nostos Watch";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn registered_command() -> Option<String> {
    registry::read_string(HKCU, RUN_KEY, RUN_VALUE)
}

/// Starts with Windows from this path. Rewritten when the app has moved.
pub fn register(exe_path: &Path) -> Result<()> {
    let command = format!("\"{}\"", exe_path.display());
    if registered_command().as_deref() == Some(&command) {
        return Ok(());
    }
    registry::write(HKCU, RUN_KEY, RUN_VALUE, &Value::String(command))
}

pub fn unregister() -> Result<()> {
    registry::delete_value(HKCU, RUN_KEY, RUN_VALUE)
}

/// The process ids of the watchers running for this account, from any folder.
pub fn running() -> Vec<u32> {
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.is_err() {
        return Vec::new();
    }
    let mut mine = Vec::new();
    processes::for_each(|p| {
        if p.session_id == session
            && p.image_name.len() == EXE_NAME.len()
            && String::from_utf16_lossy(p.image_name).eq_ignore_ascii_case(EXE_NAME)
        {
            mine.push(p.id);
        }
    });
    mine
}

pub fn is_running() -> bool {
    !running().is_empty()
}

/// Starts it now, if it is not already running. It stays running when the app closes.
pub fn start(exe_path: &Path) -> bool {
    // Without this program's own pipes, which it would keep open.
    is_running()
        || Command::new(exe_path)
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
}

/// Stops every watcher of this account. Only ever this program, by its own name.
pub fn stop() {
    for id in running() {
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) {
                let process = Handle(process);
                // Refused when it has just ended by itself.
                let _ = TerminateProcess(process.get(), 1);
                WaitForSingleObject(process.get(), 3000);
            }
        }
    }
}
