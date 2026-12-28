//! Where Windows keeps things.

use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW};
use windows::Win32::UI::Shell::{
    FOLDERID_CommonPrograms, FOLDERID_CommonStartup, FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_LocalAppData,
    FOLDERID_LocalAppDataLow, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
    FOLDERID_Programs, FOLDERID_PublicDesktop, FOLDERID_RoamingAppData, FOLDERID_Startup, KF_FLAG_DEFAULT,
    SHGetKnownFolderPath,
};
use windows::core::GUID;

use crate::from_wide;

/// Any known folder, or an empty path where this PC has none.
pub fn known(id: &GUID) -> PathBuf {
    unsafe {
        match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            Ok(p) => {
                let path = PathBuf::from(crate::from_pwstr(p));
                CoTaskMemFree(Some(p.0.cast()));
                path
            }
            Err(_) => PathBuf::new(),
        }
    }
}

macro_rules! folders {
    ($($(#[$doc:meta])* $name:ident = $id:ident;)*) => {$(
        $(#[$doc])*
        pub fn $name() -> PathBuf {
            static PATH: OnceLock<PathBuf> = OnceLock::new();
            PATH.get_or_init(|| known(&$id)).clone()
        }
    )*};
}

folders! {
    program_data = FOLDERID_ProgramData;
    local_app_data = FOLDERID_LocalAppData;
    local_low = FOLDERID_LocalAppDataLow;
    roaming_app_data = FOLDERID_RoamingAppData;
    program_files = FOLDERID_ProgramFiles;
    program_files_x86 = FOLDERID_ProgramFilesX86;
    user_profile = FOLDERID_Profile;
    desktop = FOLDERID_Desktop;
    public_desktop = FOLDERID_PublicDesktop;
    downloads = FOLDERID_Downloads;
    startup = FOLDERID_Startup;
    common_startup = FOLDERID_CommonStartup;
    /// This user's Start menu programs.
    programs = FOLDERID_Programs;
    common_programs = FOLDERID_CommonPrograms;
}

pub fn system32() -> PathBuf {
    let mut buffer = [0u16; 260];
    unsafe { GetSystemDirectoryW(Some(&mut buffer)) };
    from_wide(&buffer).into()
}

pub fn windows() -> PathBuf {
    let mut buffer = [0u16; 260];
    unsafe { GetSystemWindowsDirectoryW(Some(&mut buffer)) };
    from_wide(&buffer).into()
}

/// The running executable.
pub fn current_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

pub fn current_dir_of_exe() -> PathBuf {
    current_exe().parent().map(PathBuf::from).unwrap_or_default()
}

/// Whether two paths name the same place, without asking the disk.
pub fn same(left: &std::path::Path, right: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        std::path::absolute(p)
            .unwrap_or_else(|_| p.into())
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    norm(left) == norm(right)
}

/// `%NAME%` replaced from the environment; unknown names stay as written.
pub fn expand_env(text: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    let source = crate::wide(text);
    let source = windows::core::PCWSTR(source.as_ptr());
    let size = unsafe { ExpandEnvironmentStringsW(source, None) } as usize;
    let mut buffer = vec![0u16; size.max(1)];
    unsafe { ExpandEnvironmentStringsW(source, Some(&mut buffer)) };
    from_wide(&buffer)
}
