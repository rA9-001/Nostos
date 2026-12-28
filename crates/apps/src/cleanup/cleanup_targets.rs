//! Everywhere this program is willing to empty, and everywhere it refuses to.
//!
//! **A fixed list of named places, never a search for folders that look like caches.** That
//! distinction is the whole safety argument: on the machine this was written on,
//! `Steam\steamapps\downloading` held 172 GB, a paused update for a game, in a folder whose name
//! and contents look exactly like disposable staging.
//!
//! The second rule follows from the first: **everything here regenerates.** A shader cache is
//! rebuilt on the next launch, a thumbnail database on the next folder view. That is what makes
//! deleting them outright correct, and why the Recycle Bin is not used here: recycling a cache
//! frees nothing until the bin is emptied, and the bin is the undo for the uninstaller. Anything
//! that does not regenerate does not belong on this list.

use std::sync::OnceLock;
use std::time::Duration;

use nostos_sys::paths;

use crate::files;

/// How a target is grouped in the window. Presentation only; nothing depends on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CleanupGroup {
    /// Scratch space Windows and installers write to and rarely clear.
    Temp,
    /// Compiled shaders. The reason this feature is worth having on a gaming machine.
    Shaders,
    /// Game launchers' web and asset caches.
    Launchers,
    /// Caches Windows itself keeps.
    Windows,
    /// Crash dumps and error reports.
    Diagnostics,
}

impl CleanupGroup {
    pub const ALL: [Self; 5] = [Self::Temp, Self::Shaders, Self::Launchers, Self::Windows, Self::Diagnostics];

    /// The end of its `clean.group.` text.
    pub fn key(self) -> &'static str {
        match self {
            Self::Temp => "temp",
            Self::Shaders => "shaders",
            Self::Launchers => "launchers",
            Self::Windows => "windows",
            Self::Diagnostics => "diagnostics",
        }
    }
}

/// One place that can be emptied, and the rules for emptying it.
#[derive(Clone, Debug, PartialEq)]
pub struct CleanupTarget {
    pub id: &'static str,
    pub group: CleanupGroup,
    /// Never removed itself, only its contents: the program that owns it expects it to exist, and
    /// several will not recreate it.
    pub path: String,
    /// Which files inside it belong to this target. The Explorer folder keeps the thumbnail
    /// databases alongside things that are not caches at all.
    pub pattern: &'static str,
    /// How old a file must be before it is touched. For scratch folders only: a file written into
    /// Temp a minute ago is very likely an installer's, and deleting it breaks what is mid-flight.
    pub minimum_age: Option<Duration>,
    /// Outside the user's own profile. Nostos never elevates itself, so these are measured either
    /// way and skipped with a reason when it is not running elevated.
    pub needs_elevation: bool,
}

/// Every target, whether or not it exists on this machine.
pub fn all() -> &'static [CleanupTarget] {
    static ALL: OnceLock<Vec<CleanupTarget>> = OnceLock::new();
    ALL.get_or_init(build)
}

fn build() -> Vec<CleanupTarget> {
    use CleanupGroup::{Diagnostics, Launchers, Shaders, Temp, Windows};
    let (local, roaming) = (paths::local_app_data(), paths::roaming_app_data());
    let (windows, program_data) = (paths::windows(), paths::program_data());

    let targets = [
        ("temp.user", Temp, &local, "Temp"),
        ("temp.windows", Temp, &windows, "Temp"),
        // The ones worth having: a shader cache grows without limit, and a corrupt one is a real
        // cause of stutter and visual glitches.
        ("shaders.directx", Shaders, &local, "D3DSCache"),
        ("shaders.directx-store", Shaders, &local, r"Microsoft\DirectX Shader Cache"),
        ("shaders.nvidia-dx", Shaders, &local, r"NVIDIA\DXCache"),
        ("shaders.nvidia-gl", Shaders, &local, r"NVIDIA\GLCache"),
        ("shaders.nvidia-legacy", Shaders, &local, r"NVIDIA Corporation\NV_Cache"),
        ("shaders.amd", Shaders, &local, r"AMD\DxCache"),
        ("shaders.amd-dxc", Shaders, &local, r"AMD\DxcCache"),
        ("shaders.intel", Shaders, &local, r"Intel\ShaderCache"),
        ("launcher.steam-html", Launchers, &local, r"Steam\htmlcache"),
        ("launcher.epic-web", Launchers, &local, r"EpicGamesLauncher\Saved\webcache"),
        ("launcher.epic-logs", Launchers, &local, r"EpicGamesLauncher\Saved\Logs"),
        ("launcher.battlenet", Launchers, &local, r"Battle.net\Cache"),
        ("launcher.discord", Launchers, &roaming, r"discord\Cache"),
        ("launcher.discord-gpu", Launchers, &roaming, r"discord\GPUCache"),
        ("windows.update-downloads", Windows, &windows, r"SoftwareDistribution\Download"),
        (
            "windows.delivery-optimization",
            Windows,
            &windows,
            r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization",
        ),
        ("windows.thumbnails", Windows, &local, r"Microsoft\Windows\Explorer"),
        ("diagnostics.crash-dumps", Diagnostics, &local, "CrashDumps"),
        ("diagnostics.wer-user", Diagnostics, &local, r"Microsoft\Windows\WER"),
        ("diagnostics.wer-machine", Diagnostics, &program_data, r"Microsoft\Windows\WER"),
    ];
    targets
        .into_iter()
        // A folder this PC does not have would leave a bare "Temp", relative to who knows where.
        .filter(|(_, _, root, _)| root.is_absolute())
        .map(|(id, group, root, below)| CleanupTarget {
            id,
            group,
            path: files::text(root.join(below)),
            // Only the cache databases. Emptying the whole Explorer folder is how a cleaner loses
            // somebody's taskbar layout.
            pattern: if id == "windows.thumbnails" { "*cache_*.db" } else { "*" },
            // The same idea as Windows' own Storage Sense: what is in Temp right now is probably
            // in use by something running.
            minimum_age: (group == Temp).then_some(Duration::from_secs(24 * 60 * 60)),
            needs_elevation: *root == windows || *root == program_data,
        })
        .collect()
}

/// Places this will not empty, and the reason each one is refused. Written down rather than merely
/// left out, so that a future change that adds one has to argue with the reason.
pub fn never_touched() -> &'static [(&'static str, &'static str)] {
    &[
        (
            r"steamapps\downloading",
            "a paused or interrupted download. 172 GB of one on the machine this was written on, in a folder that \
             looks exactly like disposable staging.",
        ),
        (r"steamapps\workshop", "mod and workshop content somebody chose to install."),
        (r"%USERPROFILE%\Downloads", "files a person put there on purpose. Every cleaner that offers this is wrong."),
        (
            r"C:\Windows\Prefetch",
            "Windows uses it to start programs faster and rebuilds it slowly. Clearing it is a cost with no benefit, \
             and it is the most commonly recommended bad idea in this space.",
        ),
        (
            r"C:\Windows.old",
            "the rollback path to the previous Windows build. Windows removes it on its own schedule; taking it early \
             removes the way back.",
        ),
        (
            "pagefile.sys / hiberfil.sys",
            "not caches. Their size is a power and memory setting, and changing it belongs in a tweak that says so, \
             not in a sweep.",
        ),
        (
            "browser profiles",
            "cookies, sessions and saved passwords live beside the cache. The space is not worth signing somebody out \
             of everything.",
        ),
        (
            "the Recycle Bin",
            "it is the undo for this program's own removals. Emptying it as part of a sweep would quietly destroy the \
             way back from an uninstall.",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use nostos_core::localization;
    use nostos_core::text::contains_ignore_case;

    use super::*;

    #[test]
    fn the_places_that_are_refused_have_a_reason_and_are_not_quietly_in_the_list() {
        for (path, why) in never_touched() {
            assert!(!path.is_empty() && why.len() > 30, "{path} has no real reason attached");
        }
        for fragment in ["downloading", "workshop", "Downloads", "Prefetch", "Windows.old"] {
            assert!(!all().iter().any(|t| contains_ignore_case(&t.path, fragment)), "{fragment}");
            assert!(never_touched().iter().any(|(path, _)| contains_ignore_case(path, fragment)), "{fragment}");
        }
    }

    #[test]
    fn every_target_is_a_place_of_its_own_below_a_known_folder() {
        let ids: HashSet<_> = all().iter().map(|t| t.id).collect();
        let places: HashSet<_> = all().iter().map(|t| t.path.to_lowercase()).collect();
        assert_eq!((ids.len(), places.len()), (all().len(), all().len()));
        let profile = files::text(paths::user_profile());
        for target in all() {
            assert!(files::is_rooted(&target.path) && target.path.matches('\\').count() >= 2, "{}", target.id);
            assert_eq!(target.needs_elevation, !files::below(&target.path, &profile), "{}", target.id);
        }
    }

    /// A shader cache is held open or it is not; what is in Temp right now is probably an
    /// installer's.
    #[test]
    fn scratch_folders_and_only_those_have_an_age_rule() {
        for target in all() {
            assert_eq!(target.minimum_age.is_some(), target.group == CleanupGroup::Temp, "{}", target.id);
        }
    }

    /// The cost is the line that must never be missing: a size and a button with nothing said
    /// about the trade asks a person to gamble with their own machine.
    #[test]
    fn every_target_says_what_it_is_and_what_it_costs() {
        let keys = all().iter().flat_map(|t| [format!("clean.name.{}", t.id), format!("clean.cost.{}", t.id)]);
        let groups = CleanupGroup::ALL.iter().map(|g| format!("clean.group.{}", g.key()));
        let missing: Vec<_> = keys.chain(groups).filter(|key| localization::get_or(key, "").is_empty()).collect();
        assert!(missing.is_empty(), "no text for {missing:?}");
    }
}
