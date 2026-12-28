//! Finds what an uninstaller left behind. Reads only.
//!
//! This is name matching, and name matching is guesswork: the only way to know what an installer
//! created is to have watched it, which needs a kernel driver this program will not ship. So the
//! guessing is as narrow as it can be, and what it finds goes to the Recycle Bin:
//!
//! - A candidate must match the program's name exactly, never as a substring. Substring matching
//!   is how uninstalling "Microsoft Teams" proposes deleting %LOCALAPPDATA%\Microsoft, taking
//!   Edge, OneDrive and the Windows shell's own state with it.
//! - Only a fixed set of parent folders and keys is looked in. The scan never walks the disk.

use std::collections::HashSet;

use nostos_core::Cancel;
use nostos_sys::paths;
use nostos_sys::registry::{self, Hive};
use windows::Win32::UI::Shell::FOLDERID_Documents;

use super::installed_apps::{AppSource, InstalledApp, uninstall_key};
use super::installed_version::Version;
use super::{app_folder, recycle_bin};
use crate::files::{self, join};
use crate::walk;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftoverKind {
    Folder,
    RegistryKey,
}

/// One thing an uninstaller left behind.
#[derive(Clone, Debug, PartialEq)]
pub struct Leftover {
    pub kind: LeftoverKind,
    /// The folder, or the registry key in HIVE\subkey form.
    pub path: String,
    pub size_bytes: i64,
    /// The folder looks like it holds something the person made: saves, screenshots, settings
    /// they edited. A sweep leaves it where it is.
    pub holds_user_data: bool,
}

/// Everything that still mentions this program, after its uninstaller has run.
pub fn scan(app: &InstalledApp) -> Vec<Leftover> {
    if !is_worth_scanning(app.source) {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for path in folder_candidates(app) {
        if files::folder_exists(&path) && may_be_swept(&path) && seen.insert(path.to_lowercase()) {
            found.push(Leftover {
                kind: LeftoverKind::Folder,
                size_bytes: size_of(&path),
                holds_user_data: looks_like_user_data(&path),
                path,
            });
        }
    }
    for path in registry_candidates(app) {
        if key_exists(&path) && seen.insert(path.to_lowercase()) {
            found.push(Leftover { kind: LeftoverKind::RegistryKey, path, size_bytes: 0, holds_user_data: false });
        }
    }
    found.sort_by_cached_key(|l| (l.kind, l.path.to_lowercase()));
    found
}

/// A registration may name anything as its folder: Common Files, or the root of a games drive.
/// Neither the protected folders nor any that many programs share are ever a leftover.
fn may_be_swept(path: &str) -> bool {
    files::full(path).is_ok_and(|full| !recycle_bin::is_protected(&full) && !app_folder::is_shared_root(&full))
}

/// Only Win32 installers leave leftovers worth hunting for.
///
/// MSIX packages are self-contained, so a scan over one finds only false ones: its own directory
/// under WindowsApps, which belongs to the deployment stack, and system keys that merely share
/// its name (the Store package called "DirectX" proposed HKLM\SOFTWARE\Microsoft\DirectX, which
/// is Windows' own). scoop and Chocolatey clean up after themselves.
pub fn is_worth_scanning(source: AppSource) -> bool {
    matches!(source, AppSource::Machine | AppSource::Machine32 | AppSource::User)
}

/// The folders worth looking at. A fixed list, never a search. InstallLocation is included
/// because many uninstallers leave their own directory standing with a log file in it.
pub fn folder_candidates(app: &InstalledApp) -> Vec<String> {
    let local = files::text(paths::local_app_data());
    let documents = files::text(paths::known(&FOLDERID_Documents));
    let parents = [
        local.clone(),
        files::text(paths::roaming_app_data()),
        files::text(paths::program_data()),
        if local.is_empty() { String::new() } else { join(&local, "Programs") },
        if documents.is_empty() { String::new() } else { join(&documents, "My Games") },
    ];
    let mut found: Vec<String> = app.install_location.iter().filter(|l| !l.is_empty()).cloned().collect();
    for parent in parents.iter().filter(|p| !p.is_empty()) {
        found.extend(named_below(parent, app));
    }
    found
}

/// Registry keys worth looking at. Also a fixed list, and deliberately without a search of
/// HKCU\Software for anything containing the name: that is where other tools' worst outcomes come
/// from.
pub fn registry_candidates(app: &InstalledApp) -> Vec<String> {
    let mut found: Vec<String> = [r"HKCU\Software", r"HKLM\SOFTWARE", r"HKLM\SOFTWARE\WOW6432Node"]
        .iter()
        .flat_map(|root| named_below(root, app))
        .collect();

    // The uninstall entry itself, when the uninstaller failed to remove its own record: the one
    // that leaves a ghost in Programs and Features that cannot be uninstalled.
    if let Some((hive, key)) = uninstall_key(app.source).filter(|_| app.id.contains(':') && !app.key().is_empty()) {
        let hive = if hive == Hive::CurrentUser { "HKCU" } else { "HKLM" };
        found.push(format!("{hive}\\{key}\\{}", app.key()));
    }
    found
}

/// `parent\Program`, and `parent\Publisher\Program`, the other common shape: Valve\Steam.
fn named_below(parent: &str, app: &InstalledApp) -> Vec<String> {
    let names = name_variants(&app.name);
    let publisher = app.publisher.as_deref().map(clean).filter(|p| !p.is_empty()).map(|p| join(parent, &p));
    let direct = names.iter().map(|n| join(parent, n));
    direct.chain(publisher.iter().flat_map(|p| names.iter().map(move |n| join(p, n)))).collect()
}

/// The forms of a program's name that a folder might actually be called: "EA Desktop" is
/// sometimes "EADesktop". Every variant still has to match a folder name in full, and a name too
/// short to be distinctive has none.
pub fn name_variants(name: &str) -> Vec<String> {
    let cleaned = clean(name);
    if cleaned.chars().count() < 3 {
        return Vec::new();
    }
    let tight = cleaned.replace(' ', "");
    if tight.chars().count() >= 3 && tight != cleaned { vec![cleaned, tight] } else { vec![cleaned] }
}

/// Strips the marks and the trailing version installers put in a display name, which are never
/// part of the folder's.
pub fn clean(name: &str) -> String {
    let mut text = name.replace(['®', '™'], "");
    for mark in ["(R)", "(TM)", "(r)", "(tm)", "(Tm)", "(tM)"] {
        text = text.replace(mark, "");
    }
    let words: Vec<&str> = text.split(' ').filter(|w| !w.is_empty()).collect();
    if let [front @ .., last] = words.as_slice()
        && !front.is_empty()
        && Version::parse(last.trim_start_matches(['v', 'V'])).is_some()
    {
        text = front.join(" ");
    }
    text.retain(|c| !files::is_invalid_in_name(c));
    // Windows drops trailing dots, which would turn a name of nothing else into the folder above.
    if text.trim().chars().all(|c| c == '.') { String::new() } else { text.trim().to_string() }
}

/// Whether a folder looks like it holds something the person made.
pub fn looks_like_user_data(folder: &str) -> bool {
    const MARKERS: [&str; 8] =
        ["save", "saves", "savegame", "savegames", "screenshots", "profiles", "config", "replays"];
    let mut found = false;
    walk::list_text(folder, |entry| {
        if !found {
            let name = String::from_utf16_lossy(entry.name());
            found = if entry.is_folder() {
                MARKERS.iter().any(|m| name.eq_ignore_ascii_case(m))
            } else {
                name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".sav")
            };
        }
    });
    found
}

/// How big a folder is, for the row. Capped: measuring a 200,000-file folder somebody is about to
/// recycle anyway is not worth the wait.
pub(super) fn size_of(folder: &str) -> i64 {
    app_folder::measure_up_to(folder, &Cancel::new(), &[], 20_000).map_or(0, |size| size.bytes)
}

fn key_exists(path: &str) -> bool {
    path.split_once('\\').is_some_and(|(hive, key)| Hive::parse(hive).is_ok_and(|hive| registry::exists(hive, key)))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::testing::Folder;

    pub fn app(name: &str, publisher: &str, source: AppSource) -> InstalledApp {
        InstalledApp {
            id: format!("machine:{name}"),
            name: name.into(),
            publisher: Some(publisher.into()),
            source,
            ..Default::default()
        }
    }

    #[test]
    fn a_candidate_folder_must_match_the_whole_name_never_a_prefix_of_it() {
        let candidates = folder_candidates(&app("Microsoft Teams", "Microsoft", AppSource::Machine));
        let local = files::text(paths::local_app_data());
        assert!(!candidates.contains(&join(&local, "Microsoft")));
        assert!(candidates.contains(&join(&local, "Microsoft Teams")));
        assert!(candidates.contains(&join(&local, "MicrosoftTeams")));
        assert!(candidates.contains(&join(&local, r"Microsoft\Microsoft Teams")));
    }

    #[test]
    fn the_scan_never_walks_the_disk() {
        let mut widget = app("Widget", "Contoso", AppSource::Machine);
        widget.install_location = Some(r"C:\Program Files\Contoso\Widget".into());
        let allowed = [
            files::text(paths::local_app_data()),
            files::text(paths::roaming_app_data()),
            files::text(paths::program_data()),
            files::text(paths::known(&FOLDERID_Documents)),
            r"C:\Program Files\Contoso\Widget".into(),
        ];
        for candidate in folder_candidates(&widget) {
            assert!(allowed.iter().any(|a| files::within(&candidate, a)), "{candidate}");
        }
    }

    #[test]
    fn the_registry_scan_is_a_fixed_list_and_not_a_search() {
        let keys = registry_candidates(&app("Widget", "Contoso", AppSource::Machine));
        for key in [
            r"HKCU\Software\Widget",
            r"HKCU\Software\Contoso\Widget",
            r"HKLM\SOFTWARE\WOW6432Node\Contoso\Widget",
            r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Widget",
        ] {
            assert!(keys.iter().any(|k| k == key), "{key}");
        }
        // The publisher's own key may hold settings for its other programs.
        assert!(!keys.iter().any(|k| k == r"HKCU\Software\Contoso" || k == r"HKLM\SOFTWARE\Contoso"));
    }

    #[test]
    fn a_display_name_is_trimmed_back_to_what_a_folder_would_be_called() {
        for (display, expected) in [
            ("Brave Browser 1.2.3", "Brave Browser"),
            ("Widget(R)", "Widget"),
            ("Widget™", "Widget"),
            ("Wootility v5.4.1", "Wootility"),
            ("Battle.net", "Battle.net"),
            ("...", ""),
        ] {
            assert_eq!(clean(display), expected);
        }
        for short in ["R", "7z", "..."] {
            assert!(name_variants(short).is_empty(), "{short}");
        }
        assert_eq!(name_variants("EA Desktop"), ["EA Desktop", "EADesktop"]);
    }

    #[test]
    fn only_win32_installers_are_swept_up_after() {
        for (source, scanned) in [
            (AppSource::Machine, true),
            (AppSource::Machine32, true),
            (AppSource::User, true),
            (AppSource::Store, false),
            (AppSource::Scoop, false),
            (AppSource::Chocolatey, false),
        ] {
            assert_eq!(is_worth_scanning(source), scanned);
        }
    }

    #[test]
    fn a_folder_many_programs_share_is_never_a_leftover_whatever_the_entry_says() {
        let common = files::text(paths::program_files().join("Common Files"));
        for shared in [common.clone(), common.replace('\\', "/"), format!(r"{common}\.\")] {
            assert!(!may_be_swept(&shared), "{shared}");
        }
    }

    #[test]
    fn what_an_uninstaller_left_is_measured_and_saves_are_noticed() {
        let root = Folder::new();
        root.file(r"Game\log.txt", 100);
        root.file(r"Game\deep\x.bin", 50);
        root.file(r"Saver\SaveGames\1.dat", 10);
        root.file(r"Loose\slot.SAV", 10);

        let mut game = app("Zqxv Game", "Zqxv", AppSource::User);
        game.install_location = Some(root.path("Game"));
        assert_eq!(
            scan(&game),
            [Leftover { kind: LeftoverKind::Folder, path: root.path("Game"), size_bytes: 150, holds_user_data: false }]
        );
        assert!(looks_like_user_data(&root.path("Saver")) && looks_like_user_data(&root.path("Loose")));
    }
}
