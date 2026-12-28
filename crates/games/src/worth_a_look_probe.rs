//! Reads what `worth_a_look` chooses from: the files and folders at the top of Downloads, the
//! installed programs, the games whose launcher records when they were last played, what graphics
//! driver installers leave on C:, and Windows' own leftovers. Names, sizes, dates and an
//! installer's product name only; never what is in a file.

use std::ops::ControlFlow;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use nostos_apps::apps::app_folder::measure_up_to;
use nostos_apps::apps::installed_apps::{self, InstalledApp};
use nostos_apps::apps::storage_map;
use nostos_checks::date::DateOnly;
use nostos_checks::system_check::worth_a_look::{
    DownloadFile, INSTALLED_MIN_BYTES, LookCandidate, LookKind, ProgramUse, from_downloads, pick, unused,
};
use nostos_core::text::contains_ignore_case;
use nostos_core::{Cancel, Timestamp};
use nostos_machine::system_check::storage::system_root;
use nostos_sys::version::FileVersion;
use nostos_sys::{paths, time};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_SYSTEM,
};

use crate::games::exe_files::{self, has_extension};
use crate::games::installed_games;

/// `runs` is when each program last ran, from the service; empty without it, and then no program
/// is called unused.
pub fn read(now_utc: Timestamp, runs: &[(String, Timestamp)]) -> Vec<LookCandidate> {
    std::thread::scope(|scope| {
        let downloads = scope.spawn(|| downloads(Path::new(&storage_map::downloads())));
        let leftovers = scope.spawn(leftovers);

        let installed = installed_apps::list();
        let names: Vec<_> = installed.iter().map(|app| app.name.clone()).collect();
        let used = if runs.is_empty() { Vec::new() } else { unused(&programs(&installed), runs) };
        let games = installed_games::list_with(&[], &installed).into_iter().filter(|g| g.last_played_utc.is_some());

        let (files, folders) = downloads.join().unwrap_or_default();
        let mut found = from_downloads(&files, &folders, &names);
        found.extend(used);
        found.extend(games.map(|g| LookCandidate {
            last_used_utc: g.last_played_utc,
            id: Some(g.id),
            ..candidate(LookKind::Game, g.name, g.folder, g.size_bytes)
        }));
        found.extend(leftovers.join().unwrap_or_default());
        pick(found, now_utc)
    })
}

fn candidate(kind: LookKind, name: String, path: String, bytes: i64) -> LookCandidate {
    LookCandidate { kind, name, path, bytes, last_used_utc: None, id: None, about: None }
}

/// The files at the top of a folder, and the names of the folders beside them.
fn downloads(folder: &Path) -> (Vec<DownloadFile>, Vec<String>) {
    /// A file OneDrive keeps online takes no room here.
    const ONLINE: u32 = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

    let (mut files, mut folders) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        // Part of the listing: no file is opened for it.
        let Ok(data) = entry.metadata() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if data.file_attributes() & FILE_ATTRIBUTE_SYSTEM.0 != 0 {
            continue;
        }
        if data.is_dir() {
            folders.push(name);
        } else if data.file_attributes() & ONLINE == 0 {
            files.push(DownloadFile {
                name,
                path: entry.path().to_string_lossy().into_owned(),
                bytes: data.file_size() as i64,
                added_utc: timestamp(data.creation_time().max(data.last_write_time())),
                product: None,
            });
        }
    }
    let products = exe_files::map(&files, product_of);
    for (file, product) in files.iter_mut().zip(products) {
        file.product = product;
    }
    (files, folders)
}

fn timestamp(filetime: u64) -> Timestamp {
    time::from_filetime(FILETIME { dwLowDateTime: filetime as u32, dwHighDateTime: (filetime >> 32) as u32 })
}

/// The product name an .exe installer carries in its version information, if it is one.
fn product_of(file: &DownloadFile) -> Option<String> {
    if !has_extension(&file.name, ".exe") || file.bytes < INSTALLED_MIN_BYTES {
        return None;
    }
    let version = FileVersion::read(&file.path)?;
    version.string("ProductName").or_else(|| version.string("FileDescription"))
}

/// Installed programs with a folder, and the executables in it (two levels down, at most 200).
fn programs(installed: &[InstalledApp]) -> Vec<ProgramUse> {
    let program = |app: &InstalledApp| {
        let folder = app.install_location.as_deref().filter(|folder| folder.chars().count() > 3)?;
        if app.size_bytes <= 0 || contains_ignore_case(folder, "steamapps") || !Path::new(folder).is_dir() {
            return None;
        }
        let mut exes = Vec::new();
        exe_files::each(folder, 2, |_, name, _| {
            if !name.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("unins")) {
                exes.push(name);
            }
            if exes.len() < 200 { ControlFlow::Continue(()) } else { ControlFlow::Break(()) }
        });
        Some(ProgramUse {
            id: app.id.clone(),
            name: app.name.clone(),
            bytes: app.size_bytes,
            exes,
            installed_on: app.installed_on.map(|(year, month, day)| DateOnly::new(year, month, day)),
        })
    };
    exe_files::map(installed, program).into_iter().flatten().collect()
}

/// What driver installers unpack and leave on the system drive, and what Windows keeps after an
/// upgrade or a blue screen. Sizes are what this account can read: Windows.old has folders only an
/// administrator may open, so its size is a floor.
fn leftovers() -> Vec<LookCandidate> {
    let system = system_root();
    let mut found = Vec::new();
    for name in ["NVIDIA", "AMD"] {
        let folder = format!("{system}{name}");
        if Path::new(&folder).is_dir() {
            let bytes = size(&folder);
            let about = Some(name.to_string());
            found.push(LookCandidate { about, ..candidate(LookKind::DriverLeftover, folder.clone(), folder, bytes) });
        }
    }

    let old = format!("{system}Windows.old");
    if let Ok(data) = std::fs::metadata(&old)
        && data.is_dir()
    {
        let last_used_utc = Some(timestamp(data.creation_time()));
        let bytes = size(&old);
        found.push(LookCandidate { last_used_utc, ..candidate(LookKind::WindowsOld, old.clone(), old, bytes) });
    }

    let dump = paths::windows().join("MEMORY.DMP");
    let minidumps = paths::windows().join("Minidump").to_string_lossy().into_owned();
    let whole = std::fs::metadata(&dump).ok().filter(|data| data.is_file()).map(|data| data.file_size() as i64);
    let bytes = whole.unwrap_or(0) + size(&minidumps);
    if bytes > 0 {
        let path = if whole.is_some() { dump.to_string_lossy().into_owned() } else { minidumps };
        found.push(candidate(LookKind::MemoryDump, path.clone(), path, bytes));
    }
    found
}

/// Nothing for a folder that is not there.
fn size(folder: &str) -> i64 {
    measure_up_to(folder, &Cancel::new(), &[], i32::MAX).map_or(0, |size| size.bytes)
}

#[cfg(test)]
mod tests {
    use nostos_sys::wide;
    use windows::Win32::Storage::FileSystem::SetFileAttributesW;
    use windows::core::PCWSTR;

    use super::*;
    use crate::testing::Folder;

    #[test]
    fn downloads_are_read_without_what_is_online_only_or_windows_own() {
        let folder = Folder::new();
        folder.file("setup.exe", 6);
        folder.file("photos/one.jpg", 1);
        for (name, attribute) in [("online.iso", FILE_ATTRIBUTE_OFFLINE), ("desktop.ini", FILE_ATTRIBUTE_SYSTEM)] {
            let path = wide(folder.file(name, 1));
            unsafe { SetFileAttributesW(PCWSTR(path.as_ptr()), attribute) }.unwrap();
        }

        let (files, folders) = downloads(&folder.0);
        assert_eq!(folders, ["photos"]);
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].name.as_str(), files[0].bytes, &files[0].product), ("setup.exe", 6 << 20, &None));
        assert!(Timestamp::now().since(files[0].added_utc).as_secs() < 60);
    }

    #[test]
    fn a_programs_executables_are_found_two_levels_down_without_its_uninstaller() {
        let folder = Folder::new();
        for file in ["app.exe", "unins000.exe", "readme.txt", r"bin\Tool.EXE", r"a\b\deep.exe", r"a\b\c\deeper.exe"] {
            folder.file(file, 0);
        }
        let app = |location: &str, size| InstalledApp {
            install_location: Some(location.into()),
            size_bytes: size,
            installed_on: Some((2026, 12, 17)),
            ..Default::default()
        };
        // One without a size, and one that is gone.
        let found = programs(&[app(folder.text(), 9), app(folder.text(), 0), app(r"C:\not there", 9)]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].installed_on, Some(DateOnly::new(2026, 12, 17)));
        let mut exes = found[0].exes.clone();
        exes.sort();
        assert_eq!(exes, ["Tool.EXE", "app.exe", "deep.exe"]);
    }
}
