//! Moves files and folders to the Recycle Bin, and never deletes anything.
//!
//! This is the piece that lets the uninstaller be thorough without being dangerous. Finding
//! leftovers is guesswork, and a great many games keep their saves in %LOCALAPPDATA%\<GameName>.
//! Recycling makes a wrong guess survivable: Windows does the undo, in a place people know.
//!
//! **A failure is never turned into a delete.** If the Recycle Bin cannot take something, the item
//! is left exactly where it is and reported.

use std::sync::OnceLock;

use nostos_core::text::contains_ignore_case;
use nostos_sys::com::ComGuard;
use nostos_sys::{paths, wide};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Documents, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHFILEOPSTRUCTW,
    SHFileOperationW,
};
use windows::core::PCWSTR;

use crate::files::{self, trimmed};

/// What happened to one thing this program tried to move to the Recycle Bin.
#[derive(Clone, Debug, PartialEq)]
pub struct RecycleResult {
    pub path: String,
    pub recycled: bool,
    pub message: String,
}

impl RecycleResult {
    fn left(path: &str, message: impl Into<String>) -> Self {
        Self { path: path.to_string(), recycled: false, message: message.into() }
    }
}

/// Empties the Recycle Bin of one drive, for the signed-in user, without Explorer's own
/// confirmation: the window asks first, in its own words. True when it is empty afterwards, which
/// includes when it already was.
pub fn empty(root: &str) -> bool {
    let _com = ComGuard::sta();
    let root = wide(root);
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    match unsafe { SHEmptyRecycleBinW(None, PCWSTR(root.as_ptr()), flags) } {
        Ok(()) => true,
        // E_UNEXPECTED is what an already empty bin answers.
        Err(e) => e.code().0 as u32 == 0x8000_FFFF,
    }
}

/// Everything that stands in the way of recycling a path, asked before anything is touched. The
/// full path when nothing does. Reads only.
fn check(path: &str) -> Result<String, RecycleResult> {
    if path.trim().is_empty() {
        return Err(RecycleResult::left(path, "no path"));
    }
    let full = files::full(path).map_err(|e| RecycleResult::left(path, format!("not a usable path: {e}")))?;
    if files::attributes(&full).is_none() {
        return Err(RecycleResult::left(&full, "already gone"));
    }
    if is_protected(&full) {
        return Err(RecycleResult::left(&full, "refused: this is a Windows directory"));
    }
    // Network shares and removable drives have no Recycle Bin: "recycling" there is a permanent
    // delete. Refuse rather than rely on the warning in `send`.
    if !has_recycle_bin(&full) {
        return Err(RecycleResult::left(&full, "refused: this drive has no Recycle Bin"));
    }
    Ok(full)
}

/// Sends one file or folder to the Recycle Bin. Says what went wrong rather than failing: this
/// runs over a list, and one locked folder must not abandon the others.
pub fn send(path: &str) -> RecycleResult {
    let full = match check(path) {
        Ok(full) => full,
        Err(refused) => return refused,
    };

    // A list of paths, ended by an extra null.
    let mut from = wide(&full);
    from.push(0);
    // WANTNUKEWARNING: when an item cannot go to the bin (too large for its quota, recycling
    // turned off on that drive), Windows asks before deleting it for good. Without it,
    // NOCONFIRMATION answers that question "yes" on the user's behalf.
    let flags =
        FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT | FOF_NOERRORUI | FOF_NOCONFIRMMKDIR;
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: flags.0 as u16,
        ..Default::default()
    };
    let _com = ComGuard::sta();
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 {
        return RecycleResult::left(&full, format!("the shell refused it (0x{code:x})"));
    }
    if operation.fAnyOperationsAborted.as_bool() {
        return RecycleResult::left(&full, "cancelled");
    }
    // Believe the machine rather than the return code, which can report success for an item that
    // was not moved.
    if files::attributes(&full).is_some() {
        return RecycleResult::left(&full, "reported success but it is still there");
    }
    RecycleResult { path: full, recycled: true, message: "moved to the Recycle Bin".into() }
}

/// True for a path on a local fixed drive, the only kind with a Recycle Bin.
pub fn has_recycle_bin(full_path: &str) -> bool {
    let Some(drive) = full_path.get(..2).filter(|d| d.ends_with(':')) else { return false };
    let root = wide(format!("{drive}\\"));
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED }
}

/// Paths this program will not send to the Recycle Bin whatever it was asked.
///
/// A leftover scan is name matching, and name matching can be wrong. It cannot be wrong about
/// these: a drive, Windows itself, or the whole of Program Files is never a leftover, and the
/// cost of being wrong once is the machine.
pub fn is_protected(full_path: &str) -> bool {
    let path = trimmed(full_path);
    if path.len() <= 3 {
        return true;
    }
    // The MSIX package store: owned by the deployment stack, and moving a folder of it aside
    // corrupts state nothing else can repair.
    if contains_ignore_case(&format!("{path}\\"), r"\WindowsApps\") {
        return true;
    }
    static PROTECTED: OnceLock<(String, Vec<String>)> = OnceLock::new();
    let (windows, roots) = PROTECTED.get_or_init(|| {
        let roots = [
            paths::system32(),
            paths::program_files(),
            paths::program_files_x86(),
            paths::program_data(),
            paths::local_app_data(),
            paths::roaming_app_data(),
            paths::user_profile(),
            paths::desktop(),
            paths::known(&FOLDERID_Documents),
        ];
        (files::text(paths::windows()), roots.into_iter().map(files::text).filter(|r| !r.is_empty()).collect())
    });
    // Anywhere inside Windows. For the others the folder itself is refused; inside it is the
    // normal case and is fine.
    files::within(path, windows) || roots.iter().any(|r| files::same(path, trimmed(r)))
}

/// Nothing here calls `send` or `empty`: a test must not rely on the guard it is testing to keep
/// it from moving Windows, nor leave things in somebody's Recycle Bin.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn the_places_that_are_never_a_leftover_are_refused() {
        for path in [
            r"C:\",
            r"C:\Windows",
            r"c:\WINDOWS\",
            r"C:\Windows\System32",
            r"C:\Windows\System32\drivers\etc",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\Program Files\WindowsApps",
            r"C:\Program Files\WindowsApps\Microsoft.Foo_1.0_x64__8wekyb3d8bbwe",
        ] {
            assert!(is_protected(path), "{path}");
        }
        let profile = files::text(paths::user_profile());
        assert!(is_protected(&profile));
        assert!(!is_protected(&files::join(&profile, "SomeProgram")));
    }

    #[test]
    fn an_ordinary_program_folder_is_not_refused() {
        for path in [
            r"C:\Users\Someone\AppData\Local\Discord",
            r"C:\Program Files\Contoso\Widget",
            r"C:\Program Files (x86)\Steam\steamapps\common\Some Game",
            r"C:\ProgramData\Contoso",
            r"C:\WindowsAppsOfMine\x",
        ] {
            assert!(!is_protected(path), "{path}");
        }
    }

    #[test]
    fn the_check_refuses_a_protected_folder_however_it_is_written() {
        let refusal = |path: &str| check(path).unwrap_err().message;
        for path in [r"C:\Windows\..\Windows", "C:/Windows/System32", r"C:\Program Files\.", r"c:\users\..\WINDOWS\"] {
            assert_eq!(refusal(path), "refused: this is a Windows directory", "{path}");
        }
        assert_eq!(refusal(" "), "no path");
        assert_eq!(refusal(r"C:\nothing\here\at all"), "already gone");
    }

    #[test]
    fn the_check_lets_an_ordinary_folder_through() {
        let root = Folder::new();
        let folder = root.folder("Left behind");
        assert_eq!(check(&folder), files::full(&folder).map_err(|_| unreachable!()));
    }

    #[test]
    fn a_network_share_has_no_recycle_bin_and_is_refused_rather_than_deleted() {
        assert!(!has_recycle_bin(r"\\server\share\folder"));
        assert!(!has_recycle_bin("relative"));
        assert!(has_recycle_bin(&files::text(paths::windows())));
    }
}
