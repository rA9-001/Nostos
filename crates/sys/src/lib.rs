//! The thin layer over Windows everything else is built on: registry, files, tools, HTTP,
//! hashing. Documented APIs only.
#![cfg(windows)]

pub mod com;
pub mod crypto;
pub mod handle;
pub mod http;
pub mod paths;
pub mod process;
pub mod registry;
pub mod time;
pub mod tool;
pub mod version;
pub mod wide;

pub use handle::Handle;
pub use wide::{from_pwstr, from_wide, wide};

use nostos_core::{Error, ErrorKind, Result};
use windows::core::HRESULT;

/// Turns a Windows error into the program's own, keeping the code.
pub fn win_error(e: windows::core::Error) -> Error {
    let code = e.code();
    let win32 = if (code.0 as u32) & 0xFFFF_0000 == 0x8007_0000 { code.0 & 0xFFFF } else { 0 };
    let kind = match win32 {
        5 | 1223 | 1314 | 740 => ErrorKind::Access,
        2 | 3 | 1060 | 1168 => ErrorKind::NotFound,
        121 | 258 | 1460 => ErrorKind::Timeout,
        87 | 13 => ErrorKind::Invalid,
        _ => ErrorKind::Other,
    };
    let text = e.message();
    let text = text.trim();
    let message = if text.is_empty() { format!("Windows error 0x{:08X}", code.0) } else { text.to_string() };
    Error { kind, message, code: Some(code.0) }
}

/// The error for a Win32 code returned rather than set, as the registry functions do.
pub fn win32_error(code: u32) -> Error {
    win_error(windows::core::Error::from_hresult(HRESULT::from_win32(code)))
}

pub fn last_error() -> Error {
    win_error(windows::core::Error::from_thread())
}

/// `.win()?` on anything the `windows` crate returns.
pub trait WinResult<T> {
    fn win(self) -> Result<T>;
}

impl<T> WinResult<T> for windows::core::Result<T> {
    fn win(self) -> Result<T> {
        self.map_err(win_error)
    }
}
