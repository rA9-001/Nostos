//! This process's rights, and starting others through the shell.

use std::ffi::c_void;
use std::path::Path;

use nostos_core::{Error, ErrorKind, Result};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWNORMAL};
use windows::core::PCWSTR;

use crate::{Handle, WinResult, wide};

/// Whether this process has administrator rights right now.
pub fn is_elevated() -> bool {
    let mut token = HANDLE::default();
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Handle(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        GetTokenInformation(
            token.get(),
            TokenElevation,
            Some((&raw mut elevation).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
        .is_ok()
            && elevation.TokenIsElevated != 0
    }
}

/// Opens a file, folder, settings page or web address the way Explorer would.
pub fn open(target: &str) -> Result<()> {
    shell_execute(None, target, "", None, false, SW_SHOWNORMAL).map(drop)
}

pub fn open_with(target: &str, arguments: &str) -> Result<()> {
    shell_execute(None, target, arguments, None, false, SW_SHOWNORMAL).map(drop)
}

/// Starts a program as administrator, behind Windows' prompt, waits for it and returns its exit
/// code. A declined prompt is `ErrorKind::Access` with code 1223.
pub fn run_elevated(program: &Path, args: &[&str], hidden: bool) -> Result<i32> {
    let line = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    let show = if hidden { SW_HIDE } else { SW_SHOWNORMAL };
    let process = shell_execute(Some("runas"), &program.to_string_lossy(), &line, program.parent(), true, show)?
        .ok_or_else(|| Error::other("the elevated program did not start"))?;
    let mut code = 0;
    unsafe {
        WaitForSingleObject(process.get(), INFINITE);
        GetExitCodeProcess(process.get(), &mut code).win()?;
    }
    Ok(code as i32)
}

pub fn shell_execute(
    verb: Option<&str>,
    file: &str,
    arguments: &str,
    directory: Option<&Path>,
    keep_process: bool,
    show: SHOW_WINDOW_CMD,
) -> Result<Option<Handle>> {
    let _com = crate::com::ComGuard::sta();
    let verb = verb.map(wide);
    let (file, arguments) = (wide(file), wide(arguments));
    let directory = directory.map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // Without NO_UI a missing program is an error box from Windows as well as an error here.
        fMask: SEE_MASK_NOASYNC
            | SEE_MASK_FLAG_NO_UI
            | if keep_process { SEE_MASK_NOCLOSEPROCESS } else { Default::default() },
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb.as_ref().map_or(std::ptr::null(), |v| v.as_ptr())),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        lpDirectory: PCWSTR(directory.as_ref().map_or(std::ptr::null(), |d| d.as_ptr())),
        nShow: show.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }.win().map_err(|e| {
        if e.code == Some(0x8007_04C7_u32 as i32) {
            Error::new(ErrorKind::Access, "The operation was canceled by the user.").with_code(1223)
        } else {
            e
        }
    })?;
    let handle = Handle(info.hProcess);
    Ok(handle.is_valid().then_some(handle))
}

/// One argument, quoted by the rules `CommandLineToArgvW` undoes.
pub fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
        return argument.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                slashes = 0;
                out.push('"');
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn arguments_are_quoted_the_way_windows_reads_them() {
        assert_eq!(super::quote("plain"), "plain");
        assert_eq!(super::quote(r"C:\Program Files\x\"), r#""C:\Program Files\x\\""#);
        assert_eq!(super::quote(r#"a "b" c"#), r#""a \"b\" c""#);
        assert_eq!(super::quote(""), "\"\"");
    }
}
