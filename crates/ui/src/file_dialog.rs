//! Windows' own window for picking a file.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::{HSTRING, PCWSTR};

/// Lets somebody pick a file that exists, and waits for it: for a thread of its own, which is what
/// `Cx::spawn` gives. `filter` is what to offer, `("Programs", "*.exe")`.
pub fn open_file(title: &str, filter: &[(&str, &str)]) -> Option<PathBuf> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().ok()?;
    let picked = ask(title, filter);
    unsafe { CoUninitialize() };
    picked.ok()
}

fn ask(title: &str, filter: &[(&str, &str)]) -> windows::core::Result<PathBuf> {
    let filter: Vec<_> = filter.iter().map(|(name, files)| (HSTRING::from(*name), HSTRING::from(*files))).collect();
    let types: Vec<_> = filter
        .iter()
        .map(|(name, files)| COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(files.as_ptr()) })
        .collect();
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        dialog.SetFileTypes(&types)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)?;
        dialog.Show(own_window())?;
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let picked = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(picked.into())
    }
}

/// The window in front when it is this program's: it cannot be used while the dialog is open.
fn own_window() -> Option<HWND> {
    unsafe {
        let front = GetForegroundWindow();
        let mut process = 0;
        GetWindowThreadProcessId(front, Some(&mut process));
        (process == GetCurrentProcessId()).then_some(front)
    }
}
