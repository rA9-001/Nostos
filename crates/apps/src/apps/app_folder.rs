//! Where a program lives, and how much room it takes there.
//!
//! InstallLocation is optional and a good half of installers leave it out, so a folder recorded
//! nowhere is worked out from the files the registration does name: the program's icon, which is
//! almost always its own executable, and failing that its uninstaller. Neither is used when it
//! points somewhere shared, because a "folder" that holds a hundred other programs would be
//! measured as this one.
//!
//! The size Windows shows is whatever the installer claimed on the day. Measuring the folder is
//! the number that is true today: a 2 MB launcher with 80 GB of patches is 80 GB.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};

use nostos_core::{Cancel, ErrorKind, Result};
use nostos_machine::system_check::storage;
use nostos_sys::paths;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFilesCommon, FOLDERID_ProgramFilesCommonX86};

use super::installed_apps::InstalledApp;
use crate::files::{self, join, trimmed};
use crate::walk;

/// How a program's folder was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderOrigin {
    /// The installer wrote it down: InstallLocation, or the package's own folder.
    Recorded,
    /// Worked out from where the program's own icon file sits.
    FromIcon,
    /// Worked out from where its uninstaller sits.
    FromUninstaller,
}

/// A program's folder, and how sure that is.
#[derive(Clone, Debug, PartialEq)]
pub struct AppLocation {
    pub path: String,
    pub origin: FolderOrigin,
}

/// What a folder holds, measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FolderSize {
    pub bytes: i64,
    pub files: i32,
    /// False when the walk stopped at its file limit, so the size is a floor, not a total.
    pub complete: bool,
}

/// Folders with so many files that walking them would take longer than it is worth.
pub const FILE_LIMIT: i32 = 400_000;

pub fn locate(app: &InstalledApp) -> Option<AppLocation> {
    let found = |path, origin| AppLocation { path, origin };
    usable(app.install_location.as_deref())
        .map(|p| found(p, FolderOrigin::Recorded))
        .or_else(|| folder_of_file(app.icon_path.as_deref()).map(|p| found(p, FolderOrigin::FromIcon)))
        .or_else(|| {
            let uninstaller = executable_of(app.uninstall_command.as_deref());
            folder_of_file(uninstaller).map(|p| found(p, FolderOrigin::FromUninstaller))
        })
}

/// The executable a command line starts: the quoted first token, or everything up to the first
/// ".exe" when it is not quoted (a path with spaces is often written unquoted).
pub fn executable_of(command: Option<&str>) -> Option<&str> {
    let text = command.filter(|c| !c.is_empty())?.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        return quoted.find('"').filter(|&close| close > 0).map(|close| &quoted[..close]);
    }
    match find_exe(text) {
        Some(end) => Some(&text[..end]),
        None => text.split(' ').next(),
    }
}

/// Where the first ".exe" ends, when something comes before it.
pub(super) fn find_exe(text: &str) -> Option<usize> {
    text.as_bytes().windows(4).position(|w| w.eq_ignore_ascii_case(b".exe")).filter(|&at| at > 0).map(|at| at + 4)
}

/// The folder a file is in, when that folder is the program's own. An uninstaller kept in a
/// subfolder of its own ("uninstall", "_uninst") stands for the folder above it.
pub fn folder_of_file(file: Option<&str>) -> Option<String> {
    let file = paths::expand_env(file.filter(|f| !f.is_empty())?);
    let folder = files::folder_of(&file)?;
    let name = files::name_of(folder);
    let is_uninstallers = files::starts_with(name, "unins") || files::starts_with(name, "_unins");
    usable(if is_uninstallers { files::folder_of(folder) } else { Some(folder) })
}

/// The folder, normalised, when it exists and is not a shared one.
pub fn usable(folder: Option<&str>) -> Option<String> {
    let folder = folder.filter(|f| !f.is_empty())?;
    let mut full = files::full(&paths::expand_env(folder.trim().trim_matches('"'))).ok()?;
    if full.len() > 3 {
        full.truncate(trimmed(&full).len());
    }
    (!is_shared(&full) && files::folder_exists(&full)).then_some(full)
}

/// True for a folder that belongs to many programs or to Windows, where measuring it as one
/// program's would be wrong by everything else in it.
pub fn is_shared(folder: &str) -> bool {
    let shared = shared();
    is_shared_root(folder) || shared.trees.iter().any(|tree| files::within(folder, tree))
}

/// The shared folders themselves, not what is in them: a drive, Program Files, Common Files, Temp.
/// Whatever a registration says, none of these is one program's.
pub(super) fn is_shared_root(folder: &str) -> bool {
    let (folder, shared) = (trimmed(folder), shared());
    files::is_root(folder) || shared.roots.iter().chain(&shared.trees).any(|s| files::same(folder, s))
}

struct Shared {
    /// Folders that hold programs, and are not one themselves.
    roots: Vec<String>,
    /// Folders where nothing inside is one program's own.
    trees: Vec<String>,
}

fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| {
        let text = |p| files::text(p);
        let (local, program_data) = (text(paths::local_app_data()), text(paths::program_data()));
        let (program_files, program_files_x86) = (text(paths::program_files()), text(paths::program_files_x86()));
        let known = |folders: Vec<String>| {
            folders.iter().map(|f| trimmed(f)).filter(|f| !f.is_empty()).map(String::from).collect()
        };
        Shared {
            roots: known(vec![
                join(&local, "Programs"),
                join(&program_files, "WindowsApps"),
                join(&program_files_x86, r"Steam\steamapps\common"),
                program_files,
                program_files_x86,
                program_data.clone(),
                local.clone(),
                text(paths::roaming_app_data()),
                text(paths::user_profile()),
            ]),
            trees: known(vec![
                text(paths::windows()),
                text(paths::known(&FOLDERID_ProgramFilesCommon)),
                text(paths::known(&FOLDERID_ProgramFilesCommonX86)),
                join(&program_data, "Package Cache"),
                join(&program_data, "Microsoft"),
                join(&local, "Temp"),
                // Often given by its short name, such as `C:\Users\LONGNA~1`.
                files::full(&text(std::env::temp_dir())).unwrap_or_default(),
            ]),
        }
    })
}

/// FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS. A file OneDrive keeps online
/// has its full length in the folder and nothing on the disk, so counting it would invent space.
pub(crate) const ONLINE_ONLY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;

/// Adds up the files under a folder, the way Explorer's Properties does.
///
/// Junctions and symbolic links are not followed: a link into another drive or back up the tree
/// would count something twice or forever. Folders that cannot be read are skipped.
///
/// `skip` is other programs' folders that happen to sit inside this one: every game Steam
/// installed is listed on its own, and counting them again as Steam would make it the largest
/// program on the machine by the size of the library.
pub fn measure(folder: &str, cancel: &Cancel, skip: &[String]) -> Result<FolderSize> {
    measure_up_to(folder, cancel, skip, FILE_LIMIT)
}

/// The limit is exact within a folder; other threads may pass it by the folders they are in.
pub fn measure_up_to(folder: &str, cancel: &Cancel, skip: &[String], file_limit: i32) -> Result<FolderSize> {
    let Some(root) = walk::folder(folder).ok().filter(|_| files::folder_exists(folder)) else {
        return Ok(FolderSize::default());
    };
    let apart: HashSet<String> = skip.iter().map(|s| trimmed(s).to_lowercase()).collect();
    let (bytes, count, complete) = (AtomicI64::new(0), AtomicI32::new(0), AtomicBool::new(true));

    walk::each(
        || threads_for(folder),
        cancel,
        vec![root],
        |at, below| {
            let counted = count.load(Ordering::Relaxed);
            if counted > file_limit {
                return;
            }
            let (mut here, mut files) = (0, 0);
            let listed = walk::list(&at, |entry| {
                if entry.is_reparse() {
                    return ControlFlow::Continue(());
                }
                if entry.is_folder() {
                    let inside = walk::child(&at, entry.name());
                    if apart.is_empty() || !apart.contains(&walk::text(&inside).to_lowercase()) {
                        below.push(inside);
                    }
                } else if entry.attributes() & ONLINE_ONLY == 0 {
                    if counted + files >= file_limit {
                        complete.store(false, Ordering::Relaxed);
                        // Past the limit, so that no thread starts another folder.
                        count.fetch_add(1, Ordering::Relaxed);
                        return ControlFlow::Break(());
                    }
                    files += 1;
                    here += entry.size();
                }
                ControlFlow::Continue(())
            });
            // Not ours to read, or gone since its parent was read: passed over.
            if listed.is_err_and(|e| !matches!(e.kind, ErrorKind::Access | ErrorKind::NotFound)) {
                complete.store(false, Ordering::Relaxed);
            }
            bytes.fetch_add(here, Ordering::Relaxed);
            count.fetch_add(files, Ordering::Relaxed);
        },
    )?;

    let complete = complete.into_inner();
    let files = count.into_inner();
    Ok(FolderSize { bytes: bytes.into_inner(), files: if complete { files } else { files.min(file_limit) }, complete })
}

/// Several folders at a time, except on a hard disk, which would only move its head between them.
fn threads_for(folder: &str) -> usize {
    match folder.get(..3).and_then(storage::incurs_seek_penalty) {
        Some(false) => walk::threads(),
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::installed_apps::AppSource;
    use crate::testing::Folder;

    fn app(location: Option<String>, icon: Option<String>, uninstall: Option<String>) -> InstalledApp {
        InstalledApp {
            id: "machine:Widget".into(),
            name: "Contoso Widget".into(),
            source: AppSource::Machine,
            install_location: location,
            icon_path: icon,
            uninstall_command: uninstall,
            ..Default::default()
        }
    }

    #[test]
    fn a_programs_folder_is_the_recorded_one_or_where_its_own_files_are() {
        // This crate's own folder, only looked at: one made for the test would be under %TEMP%,
        // which is a shared place and so never a program's.
        let widget = files::backslashed(env!("CARGO_MANIFEST_DIR"));
        let uninstaller = join(&widget, r"uninstall\unins000.exe");

        for (app, origin) in [
            (app(Some(format!("{widget}\\")), None, None), FolderOrigin::Recorded),
            (app(None, Some(join(&widget, "widget.exe")), None), FolderOrigin::FromIcon),
            // An uninstaller in a folder of its own stands for the folder above.
            (app(None, None, Some(format!("\"{uninstaller}\" /S"))), FolderOrigin::FromUninstaller),
        ] {
            assert_eq!(locate(&app), Some(AppLocation { path: widget.clone(), origin }));
        }
        // A recorded folder that is gone is not where the program is.
        assert_eq!(locate(&app(Some(join(&widget, "never existed")), None, None)), None);
    }

    #[test]
    fn an_msi_or_package_cache_uninstaller_does_not_point_at_a_program_folder() {
        let cache = join(&files::text(paths::program_data()), r"Package Cache\{e6ecf35a}\Setup.exe");
        let msi = "MsiExec.exe /X{46277FA1-5E03-4933-9CE1-D9905D55E49C}";
        assert_eq!(locate(&app(None, None, Some(msi.into()))), None);
        assert_eq!(locate(&app(None, Some(cache.clone()), Some(format!("\"{cache}\" /uninstall")))), None);
    }

    #[test]
    fn a_folder_many_programs_share_is_never_one_programs_folder() {
        for shared in [
            paths::program_files(),
            paths::program_files_x86(),
            paths::local_app_data(),
            paths::windows(),
            paths::known(&FOLDERID_ProgramFilesCommon),
            r"C:\".into(),
        ] {
            let shared = files::text(shared);
            assert!(is_shared(&shared), "{shared}");
            assert!(is_shared(&shared.to_uppercase()), "{shared}");
            assert_eq!(locate(&app(Some(shared), None, None)), None);
        }
        let steam = join(&files::text(paths::program_files_x86()), "Steam");
        assert!(!is_shared(&steam));
        let inside_windows = join(&files::text(paths::windows()), "System32");
        assert!(is_shared(&inside_windows) && !is_shared_root(&inside_windows));
    }

    #[test]
    fn the_executable_is_read_from_a_command_line_quoted_or_not() {
        for (command, expected) in [
            (r#""C:\Program Files\Widget\unins000.exe" /S"#, Some(r"C:\Program Files\Widget\unins000.exe")),
            (r"C:\Program Files\Widget\uninstall.EXE /S", Some(r"C:\Program Files\Widget\uninstall.EXE")),
            ("MsiExec.exe /X{GUID}", Some("MsiExec.exe")),
            ("", None),
        ] {
            assert_eq!(executable_of(Some(command)), expected);
        }
    }

    #[test]
    fn measuring_adds_up_every_file_except_in_the_programs_listed_on_their_own() {
        let root = Folder::new();
        let steam = root.folder("Steam");
        root.file(r"Steam\steam.exe", 1000);
        root.file(r"Steam\steamapps\common\Game\game.pak", 90_000);
        let game = root.path(r"Steam\STEAMAPPS\common\Game\");

        let whole = measure(&steam, &Cancel::new(), &[]).unwrap();
        assert_eq!(whole, FolderSize { bytes: 91_000, files: 2, complete: true });
        assert_eq!(measure(&steam, &Cancel::new(), &[game]).unwrap().bytes, 1000);
        assert!(!measure(&root.path("gone"), &Cancel::new(), &[]).unwrap().complete);
    }

    #[test]
    fn a_folder_too_large_to_walk_says_its_number_is_a_floor() {
        let root = Folder::new();
        for i in 0..5 {
            root.file(&format!("{i}.bin"), 100);
        }
        let size = measure_up_to(root.root(), &Cancel::new(), &[], 3).unwrap();
        assert_eq!(size, FolderSize { bytes: 300, files: 3, complete: false });
        assert!(measure_up_to(root.root(), &Cancel::new(), &[], 5).unwrap().complete);
    }

    #[test]
    fn a_wide_tree_adds_up_the_same_over_several_threads_and_can_be_stopped() {
        let root = Folder::new();
        for i in 0..200 {
            root.file(&format!(r"{}\{i}\x.bin", i % 7), i);
        }
        let size = measure(root.root(), &Cancel::new(), &[]).unwrap();
        assert_eq!(size, FolderSize { bytes: 19_900, files: 200, complete: true });

        let cancel = Cancel::new();
        cancel.cancel();
        assert!(measure(root.root(), &cancel, &[]).unwrap_err().is_cancelled());
    }
}
