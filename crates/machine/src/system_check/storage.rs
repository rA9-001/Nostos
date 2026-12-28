//! Fixed drives, whether each is an SSD, and where game launchers install.

use std::collections::HashSet;
use std::path::{Path, PathBuf, absolute};

use nostos_checks::system_check::system_facts::{DriveFacts, GameLibrary};
use nostos_sys::registry::{self, HKCU, HKLM};
use nostos_sys::{paths, wide};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::core::PCWSTR;

use super::device::{self, Device};

/// `C:\`, or wherever Windows is.
pub fn system_root() -> String {
    paths::system32().components().take(2).collect::<PathBuf>().to_string_lossy().into_owned()
}

pub fn read_drives() -> Vec<DriveFacts> {
    let system = system_root();
    let read = |(root, _): (String, u32)| {
        let name = wide(&root);
        let (mut free, mut total) = (0, 0);
        // Fails for a drive that is not ready or has just gone.
        unsafe { GetDiskFreeSpaceExW(PCWSTR(name.as_ptr()), Some(&mut free), Some(&mut total), None) }.ok()?;
        Some(DriveFacts {
            is_hard_disk: incurs_seek_penalty(&root),
            total_bytes: total as i64,
            free_bytes: free as i64,
            is_system: root.eq_ignore_ascii_case(&system),
            root,
        })
    };
    device::drives().filter(|(_, kind)| *kind == DRIVE_FIXED).filter_map(read).collect()
}

/// True for a spinning disk, false for an SSD, `None` when the drive does not say.
pub fn incurs_seek_penalty(root: &str) -> Option<bool> {
    Device::open(&format!(r"\\.\{}", root.trim_end_matches('\\')), 0)?.incurs_seek_penalty()
}

pub fn read_libraries() -> Vec<GameLibrary> {
    let mut libraries = steam_libraries();
    libraries.extend(epic_libraries());
    libraries
}

fn steam_libraries() -> Vec<GameLibrary> {
    let Some(steam) = steam_folder() else { return Vec::new() };
    let Ok(list) = std::fs::read(steam.join(r"steamapps\libraryfolders.vdf")) else { return Vec::new() };
    let mut folders = parse_library_folders(&String::from_utf8_lossy(&list));
    folders.push(steam);

    let mut seen = HashSet::new();
    folders.retain(|f| seen.insert(f.to_string_lossy().to_lowercase()));
    let library = |folder: PathBuf| {
        let is_game = |name: &str| {
            let name = name.to_ascii_lowercase();
            name.starts_with("appmanifest_") && name.ends_with(".acf")
        };
        let files = std::fs::read_dir(folder.join("steamapps")).ok()?;
        let games = files.flatten().filter(|f| f.file_name().to_str().is_some_and(is_game)).count();
        Some(GameLibrary { launcher: "Steam".into(), path: folder.to_string_lossy().into_owned(), games: games as i32 })
    };
    folders.into_iter().filter_map(library).collect()
}

pub fn steam_folder() -> Option<PathBuf> {
    let places =
        [(HKCU, r"Software\Valve\Steam", "SteamPath"), (HKLM, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath")];
    let folder = |(hive, key, name)| registry::read_string(hive, key, name).filter(|f| Path::new(f).is_dir());
    absolute(places.into_iter().find_map(folder)?).ok()
}

/// The folders in Steam's libraryfolders.vdf: every `"path"` value, with the doubled backslashes
/// undone. Steam's own is usually the first.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    const KEY: &str = "\"path\"";
    let lower = vdf.to_ascii_lowercase();
    let folder = |(at, _): (usize, &str)| {
        let after = &vdf[at + KEY.len()..];
        let value = after.trim_start();
        let (path, _) = value.strip_prefix('"')?.split_once('"')?;
        // Without a space between it is a value that happens to read "path".
        if path.is_empty() || value.len() == after.len() {
            return None;
        }
        absolute(path.replace(r"\\", r"\")).ok()
    };
    lower.match_indices(KEY).filter_map(folder).collect()
}

/// Epic keeps one .item file per game and no list of libraries: the folder the games are in is
/// the library.
fn epic_libraries() -> Vec<GameLibrary> {
    let manifests = paths::program_data().join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let mut libraries: Vec<GameLibrary> = Vec::new();
    for file in std::fs::read_dir(manifests).into_iter().flatten().flatten() {
        let path = file.path();
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("item")) {
            continue;
        }
        let Some(location) = std::fs::read(&path).ok().and_then(|json| epic_install_location(&json)) else { continue };
        let location = location.replace('/', r"\");
        let Some(folder) = Path::new(location.trim_end_matches('\\')).parent() else { continue };
        let folder = folder.to_string_lossy();
        match libraries.iter_mut().find(|l| l.path.to_lowercase() == folder.to_lowercase()) {
            Some(library) => library.games += 1,
            None => libraries.push(GameLibrary { launcher: "Epic".into(), path: folder.into_owned(), games: 1 }),
        }
    }
    libraries
}

pub fn epic_install_location(json: &[u8]) -> Option<String> {
    let json = json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json);
    let manifest: serde_json::Value = serde_json::from_slice(json).ok()?;
    manifest.get("InstallLocation")?.as_str().filter(|l| !l.is_empty()).map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steams_library_list_is_read_with_its_escaping_undone() {
        let vdf = r#"
            "libraryfolders"
            {
                "0"
                {
                    "path"		"C:\\Program Files (x86)\\Steam"
                    "label"		""
                    "apps" { "228980"		"0" }
                }
                "1"
                {
                    "Path"		"D:\\SteamLibrary"
                }
                "2" { "path" "" "path""x" "path" "never closed
            }
        "#;
        let expected = [r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary"].map(PathBuf::from);
        assert_eq!(parse_library_folders(vdf), expected);
    }

    #[test]
    fn an_epic_manifest_gives_its_install_folder_and_a_broken_one_gives_nothing() {
        let whole = "\u{feff}{ \"DisplayName\": \"Fortnite\", \"InstallLocation\": \"E:\\\\Epic Games\\\\Fortnite\" }";
        assert_eq!(epic_install_location(whole.as_bytes()).as_deref(), Some(r"E:\Epic Games\Fortnite"));
        for broken in [r#"{ "DisplayName": "Fortnite" }"#, "not json", "[]", ""] {
            assert_eq!(epic_install_location(broken.as_bytes()), None);
        }
    }
}
