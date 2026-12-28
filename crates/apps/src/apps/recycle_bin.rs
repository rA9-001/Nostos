//! Moves files and folders to the Recycle Bin, and empties it when that is what was asked for.
//!
//! This is the piece that lets the uninstaller be thorough without being dangerous. Finding
//! leftovers is guesswork, and a great many games keep their saves in %LOCALAPPDATA%\<GameName>.
//! Recycling makes a wrong guess survivable: Windows does the undo, in a place people know.
//!
//! **A failure is never turned into a delete.** If the Recycle Bin cannot take something, the item
//! is left exactly where it is and reported.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::OnceLock;

use nostos_core::text::contains_ignore_case;
use nostos_core::{Cancel, Result};
use nostos_sys::com::ComGuard;
use nostos_sys::{paths, wide};
use nostos_system::service_control::service_configuration::ServiceConfiguration;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOLDERID_Documents, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHFILEOPSTRUCTW,
    SHFileOperationW,
};
use windows::core::PCWSTR;

use crate::delete::{self, Choice, Rules, Step};
use crate::files::{self, trimmed};
use crate::walk::{self, Entry};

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
/// confirmation: the window asks first, in its own words. `gone` is told the bytes as they go,
/// from several threads. True when it is empty afterwards, which includes when it already was.
///
/// Windows can do this too, but takes one file after the other: two minutes for 100,000 of them
/// where this takes twenty seconds. It still gets every bin that is not where NTFS drives have
/// theirs. It is not asked for what is left here: that is in use, and Explorer would only open a
/// window of its own about it and wait.
pub fn empty(root: &str, gone: &(dyn Fn(i64) + Sync)) -> bool {
    let _com = ComGuard::sta();
    if let Some(emptied) = own_folder(root).and_then(|folder| empty_folder(&folder, gone).ok()) {
        windows::core::link!("shell32.dll" "system" fn SHUpdateRecycleBinIcon());
        unsafe { SHUpdateRecycleBinIcon() };
        return emptied;
    }
    let root = wide(root);
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    match unsafe { SHEmptyRecycleBinW(None, PCWSTR(root.as_ptr()), flags) } {
        Ok(()) => true,
        // E_UNEXPECTED is what an already empty bin answers.
        Err(e) => e.code().0 as u32 == 0x8000_FFFF,
    }
}

/// Where a drive keeps what this user has thrown away.
fn own_folder(root: &str) -> Option<String> {
    let user = ServiceConfiguration::current_user_sid().ok()?;
    let folder = files::join(&files::join(root, "$Recycle.Bin"), &user);
    let attributes = files::attributes(&folder)?;
    let is_plain = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0;
    is_plain.then_some(folder)
}

/// Deletes what is in one user's bin right now, but not what is thrown away while it is at it:
/// nobody was asked about that. True when all of it went.
///
/// Each thing in there is two files. `$R…` is the thing itself, and `$I…` says what it was called
/// and where it was. That one goes last, so that whatever is left when this is interrupted can
/// still be seen in the bin, put back, or emptied again.
fn empty_folder(folder: &str, gone: &(dyn Fn(i64) + Sync)) -> Result<bool> {
    let names = || {
        let mut names = HashSet::new();
        let list = walk::list(&walk::folder(folder)?, |entry| {
            // Explorer's own, for the bin's name and picture.
            if !files::same(&String::from_utf16_lossy(entry.name()), "desktop.ini") {
                names.insert(Box::<[u16]>::from(entry.name()));
            }
            ControlFlow::Continue(())
        });
        list.map(|()| names)
    };
    const NOTE: [u16; 2] = [b'$' as u16, b'I' as u16];
    const THING: [u16; 2] = [b'$' as u16, b'R' as u16];
    let run = |wanted: &(dyn Fn(&[u16]) -> bool + Sync)| {
        let choose = |entry: &Entry, at_top: bool| {
            if at_top && !wanted(entry.name()) { Choice::Leave } else { Choice::Take }
        };
        let progress = |step: Step| gone(step.bytes);
        let threads = delete::threads_for(folder);
        let rules = Rules { choose: &choose, not_written_since: None, progress: &progress, threads };
        delete::inside(folder, &rules, &Cancel::new())
    };

    let there = names()?;
    run(&|name| !name.starts_with(&NOTE) && there.contains(name))?;
    let left = names()?;
    let thing = |note: &[u16]| [&THING, &note[NOTE.len()..]].concat();
    run(&|name| name.starts_with(&NOTE) && there.contains(name) && !left.contains(thing(name).as_slice()))?;
    Ok(names()?.is_disjoint(&there))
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
/// it from moving Windows, nor leave things in somebody's Recycle Bin, let alone empty it. Where
/// one is needed it is a folder the test made.
#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicI64, Ordering};

    use super::*;
    use crate::testing::Folder;

    /// A bin with a file, a folder and what a program left there without a note.
    fn bin() -> Folder {
        let bin = Folder::new();
        for (name, bytes) in [
            ("desktop.ini", 129),
            ("$IAAAAAA.txt", 50),
            ("$RAAAAAA.txt", 1000),
            ("$IBBBBBB", 50),
            (r"$RBBBBBB\deep\$I is only a name here", 2000),
            (r"$RBBBBBB\file", 3000),
            (".00460000000de50d", 4000),
        ] {
            bin.file(name, bytes);
        }
        bin
    }

    fn names(bin: &Folder) -> Vec<String> {
        let name = |e: std::io::Result<std::fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
        let mut names: Vec<_> = std::fs::read_dir(bin.root()).unwrap().map(name).collect();
        names.sort();
        names
    }

    #[test]
    fn an_emptied_bin_keeps_only_what_explorer_put_there() {
        let bin = bin();
        let bytes = AtomicI64::new(0);
        assert!(empty_folder(bin.root(), &|more| _ = bytes.fetch_add(more, Ordering::Relaxed)).unwrap());
        assert_eq!(names(&bin), ["desktop.ini"]);
        assert_eq!(bytes.into_inner(), 10_100);
        assert!(empty_folder(bin.root(), &|_| {}).unwrap(), "an empty one is no failure");
    }

    #[test]
    fn what_could_not_go_can_still_be_seen_in_the_bin() {
        let bin = bin();
        let held = bin.path(r"$RBBBBBB\file");
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(held).unwrap();
        assert!(!empty_folder(bin.root(), &|_| {}).unwrap());
        assert_eq!(names(&bin), ["$IBBBBBB", "$RBBBBBB", "desktop.ini"]);
        drop(open);
        assert!(empty_folder(bin.root(), &|_| {}).unwrap());
    }

    #[test]
    fn what_is_thrown_away_meanwhile_stays() {
        let bin = bin();
        let throw_away = |_| {
            bin.file("$RNEWNEW", 1);
            bin.file("$INEWNEW", 1);
        };
        assert!(empty_folder(bin.root(), &throw_away).unwrap(), "all that was there has gone");
        assert_eq!(names(&bin), ["$INEWNEW", "$RNEWNEW", "desktop.ini"]);
    }

    #[test]
    fn this_users_bin_is_found_where_windows_keeps_it() {
        let windows = files::text(paths::windows());
        // A drive on which nothing was ever thrown away has none yet.
        if let Some(folder) = own_folder(&windows[..3]) {
            assert!(folder.contains(r":\$Recycle.Bin\S-1-5-"), "{folder}");
        }
        assert_eq!(own_folder(&Folder::new().path("no drive")), None);
    }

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
