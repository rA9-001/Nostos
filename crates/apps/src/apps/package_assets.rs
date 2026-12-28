//! Finds the logo image shipped inside an MSIX package.
//!
//! A packaged app has no icon the shell will hand over: its launcher under `WindowsApps` is a
//! zero-length reparse point. What it does have is the artwork the Store shows, as ordinary PNG
//! files. The assets usually live in a *different* package from the one the registry names, a
//! sibling ending `_split.scale-100`, because Windows splits resources out by display scale; and
//! the file names are chosen by the app's author, so they are ranked rather than known.

use std::cmp::Reverse;

use nostos_core::text::contains_ignore_case;
use nostos_sys::paths;

use crate::{files, walk};

/// Where a package keeps its artwork. "Assets" is only a convention (MSI Center uses "Images"),
/// and a few small packages put their logo beside the manifest and no deeper.
const ASSET_FOLDERS: [&str; 4] = ["Assets", "Images", "Resources", ""];

/// The display scales Windows defines a resource package for.
const SCALES: [u32; 5] = [100, 125, 150, 200, 400];

/// The best logo file for a package, or `None` when it ships none this can find. `package_root` is
/// the folder the package repository recorded: a package can live on any volume, each with a
/// WindowsApps of its own.
pub fn find_logo(package_full_name: &str, package_root: Option<&str>) -> Option<String> {
    // Nothing here lists the WindowsApps folder, and that is the point. Listing it needs
    // administrator rights, while reading inside a package whose name is already known does not.
    // So the names of the siblings are built instead of discovered.
    let container = package_root
        .and_then(files::folder_of)
        .map_or_else(|| files::text(paths::program_files().join("WindowsApps")), String::from);

    // The role first, then the largest within it: these ship at several sizes, and a 48 px one
    // scaled down looks right where a 16 px one scaled up looks like a mistake.
    let mut best: Option<((i32, Reverse<i64>), String)> = None;
    for package in candidate_folder_names(package_full_name) {
        let package = files::join(&container, &package);
        if !files::folder_exists(&package) {
            continue;
        }
        for assets in ASSET_FOLDERS {
            let folder = if assets.is_empty() { package.clone() } else { files::join(&package, assets) };
            walk::list_text(&folder, |entry| {
                let name = String::from_utf16_lossy(entry.name());
                if entry.is_folder() || !has_extension(&name, ".png") || !is_usable(&name) {
                    return;
                }
                let order = (rank(&name), Reverse(entry.size()));
                if best.as_ref().is_none_or(|(known, _)| order < *known) {
                    best = Some((order, files::join(&folder, &name)));
                }
            });
        }
    }
    best.map(|(_, path)| path)
}

fn has_extension(name: &str, extension: &str) -> bool {
    name.len()
        .checked_sub(extension.len())
        .and_then(|at| name.get(at..))
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// Every folder name a package's artwork could be under, most likely first. A split package has
/// its parent's identity, version and publisher and differs only in the scale, of which Windows
/// defines a fixed set; when there is one, the main package is left with little but the program.
pub fn candidate_folder_names(package_full_name: &str) -> Vec<String> {
    let parts: Vec<&str> = package_full_name.split('_').collect();
    let [identity, version, _, ..] = parts[..] else { return Vec::new() };
    let publisher = parts[parts.len() - 1];
    let mut names = Vec::with_capacity(SCALES.len() + 1);
    if !(identity.is_empty() || version.is_empty() || publisher.is_empty()) {
        names.extend(SCALES.map(|scale| format!("{identity}_{version}_neutral_split.scale-{scale}_{publisher}")));
    }
    names.push(package_full_name.to_string());
    names
}

/// High-contrast variants are flat silhouettes for accessibility themes, and picked up by
/// accident they look like a broken icon.
pub fn is_usable(path: &str) -> bool {
    !contains_ignore_case(files::name_of(path), "contrast-")
}

/// Lower is better. The roles meant to be shown small come first; a large tile scaled down to 26
/// pixels is mostly padding, and a wide one is a banner.
pub fn rank(path: &str) -> i32 {
    const ROLES: [(i32, &[&str]); 8] = [
        (90, &["Wide", "SplashScreen", "BadgeLogo"]),
        (0, &["AppList"]),
        (1, &["Square44x44"]),
        (2, &["StoreLogo"]),
        (3, &["Square150x150", "MedTile"]),
        (4, &["SmallTile", "Square71x71"]),
        (6, &["LargeTile", "Square310x310"]),
        (5, &["Logo", "Icon"]),
    ];
    let name = files::name_of(path);
    ROLES.iter().find(|(_, marks)| marks.iter().any(|m| contains_ignore_case(name, m))).map_or(50, |(rank, _)| *rank)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const CALCULATOR: &str = "Microsoft.WindowsCalculator_11.2502.2.0_x64__8wekyb3d8bbwe";

    #[test]
    fn the_icon_shaped_artwork_is_preferred_over_the_banner_shaped_kind() {
        for (better, worse) in [
            ("CalculatorAppList.scale-100.png", "CalculatorMedTile.scale-100.png"),
            ("Square44x44Logo.targetsize-32.png", "StoreLogo.png"),
            ("StoreLogo.png", "LargeTile.scale-100.png"),
            ("AppList.targetsize-16.png", "Wide310x150Logo.scale-100.png"),
        ] {
            assert!(rank(better) < rank(worse), "{better} vs {worse}");
        }
    }

    #[test]
    fn high_contrast_artwork_is_never_picked() {
        assert!(!is_usable("CalculatorAppList.scale-100_contrast-black.png"));
        assert!(!is_usable("CalculatorAppList.scale-100_contrast-white.png"));
        assert!(is_usable(r"C:\contrast-x\CalculatorAppList.scale-100.png"));
    }

    /// The search used to list the folder the packages are in, which only an administrator may:
    /// every packaged app lost its icon for everybody else, and nobody testing elevated saw it.
    #[test]
    fn a_packages_artwork_is_found_in_the_package_split_off_from_it() {
        const FULL: &str = "Contoso.Widget_1.2.3.0_x64__abcdefghijklm";
        const SPLIT: &str = "Contoso.Widget_1.2.3.0_neutral_split.scale-100_abcdefghijklm";
        let root = Folder::new();
        root.file(&format!(r"{FULL}\Assets\StoreLogo.png"), 64);
        root.file(&format!(r"{SPLIT}\Assets\AppList.targetsize-16.png"), 16);
        root.file(&format!(r"{SPLIT}\Assets\AppList.targetsize-256.png"), 256);
        root.file(&format!(r"{SPLIT}\Assets\AppList.targetsize-256_contrast-black.png"), 999);
        root.file(r"Contoso.Other_1.2.3.0_x64__abcdefghijklm\Assets\AppList.png", 9999);

        assert_eq!(
            find_logo(FULL, Some(&root.path(FULL))),
            Some(root.path(&format!(r"{SPLIT}\Assets\AppList.targetsize-256.png")))
        );
    }

    #[test]
    fn a_split_resource_packages_name_is_built_from_its_parents() {
        let names = candidate_folder_names(CALCULATOR);
        assert_eq!(names[0], "Microsoft.WindowsCalculator_11.2502.2.0_neutral_split.scale-100_8wekyb3d8bbwe");
        for scale in SCALES {
            assert!(names.iter().any(|n| n.contains(&format!("split.scale-{scale}_"))));
        }
        // The package itself last: once split, it usually keeps only a Store logo.
        assert_eq!(names.last().unwrap(), CALCULATOR);
        for other in ["", "nonsense", "Contoso.Widget_1.0.0.0"] {
            assert!(candidate_folder_names(other).is_empty(), "{other}");
        }
    }
}
