//! Starts a program with the rights the desktop has, from a program running as administrator.
//!
//! The way Windows itself does it: the token of the shell, Explorer, is copied and the program is
//! started with that. Used to update programs installed for one account, which winget refuses to
//! touch from a program running as administrator.

use std::ffi::c_void;

use nostos_core::{Error, Result};
use nostos_sys::process::quote;
use nostos_sys::{Handle, WinResult, wide};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    DuplicateTokenEx, SecurityImpersonation, TOKEN_ACCESS_MASK, TOKEN_DUPLICATE, TokenPrimary,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::SystemServices::MAXIMUM_ALLOWED;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_PROCESS_LOGON_FLAGS, CREATE_UNICODE_ENVIRONMENT, CreateProcessWithTokenW, OpenProcess,
    OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
use windows::core::{PCWSTR, PWSTR};

use crate::files;

/// The user's own variables, Temp among them, rather than this process's.
struct Environment(*mut c_void);

impl Environment {
    fn of(token: &Handle) -> Self {
        let mut block = std::ptr::null_mut();
        let _ = unsafe { CreateEnvironmentBlock(&mut block, Some(token.get()), false) };
        Self(block)
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { DestroyEnvironmentBlock(self.0) };
        }
    }
}

/// Starts it, hidden, and returns a handle to it. Fails when there is no desktop shell to borrow
/// from, or Windows refused.
pub fn start(executable: &str, arguments: &[String]) -> Result<Handle> {
    unsafe {
        let mut shell = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell));
        if shell == 0 {
            return Err(Error::other("there is no desktop shell running"));
        }
        let process = Handle(OpenProcess(PROCESS_QUERY_INFORMATION, false, shell).win()?);
        let mut token = HANDLE::default();
        OpenProcessToken(process.get(), TOKEN_DUPLICATE, &mut token).win()?;
        let token = Handle(token);
        let mut primary = HANDLE::default();
        let access = TOKEN_ACCESS_MASK(MAXIMUM_ALLOWED);
        DuplicateTokenEx(token.get(), access, None, SecurityImpersonation, TokenPrimary, &mut primary).win()?;
        let primary = Handle(primary);
        let environment = Environment::of(&primary);

        let program = wide(executable);
        let mut line = wide(command_line(executable, arguments));
        let folder = files::folder_of(executable).map(wide);
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut started = PROCESS_INFORMATION::default();
        CreateProcessWithTokenW(
            primary.get(),
            CREATE_PROCESS_LOGON_FLAGS(0),
            PCWSTR(program.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            Some(environment.0),
            PCWSTR(folder.as_ref().map_or(std::ptr::null(), |f| f.as_ptr())),
            &startup,
            &mut started,
        )
        .win()?;
        drop(Handle(started.hThread));
        Ok(Handle(started.hProcess))
    }
}

/// A command line Windows splits back into exactly these arguments.
pub fn command_line(executable: &str, arguments: &[String]) -> String {
    let mut line = quote(executable);
    for argument in arguments {
        line.push(' ');
        line.push_str(&quote(argument));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_comes_apart_into_the_arguments_it_was_made_of() {
        for (argument, quoted) in [
            (r"C:\Program Files\Nostos\Nostos.exe", r#""C:\Program Files\Nostos\Nostos.exe""#),
            (r"C:\Users\Me\AppData\Local\Temp\x.txt", r"C:\Users\Me\AppData\Local\Temp\x.txt"),
            (r"C:\with space\", r#""C:\with space\\""#),
            (r#"say "hi""#, r#""say \"hi\"""#),
        ] {
            assert_eq!(command_line(argument, &[]), quoted);
        }
        assert_eq!(command_line("a.exe", &["b c".into(), "d".into()]), r#"a.exe "b c" d"#);
    }
}
