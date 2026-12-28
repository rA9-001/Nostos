//! Well-known locations.
//!
//! Machine-wide state lives under %ProgramData%, so the SYSTEM service and an unelevated window
//! read the same journal. A portable copy keeps the whole tree beside the executable.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::{Error, Result};

pub const PRODUCT_FOLDER: &str = "Nostos";

struct Root {
    path: PathBuf,
    portable: bool,
}

static ROOT: OnceLock<Root> = OnceLock::new();
static BASE_FOLDERS: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();

/// Says where %ProgramData% and %LocalAppData% are, for a program that can ask Windows. Without
/// it they come from the environment. Call it before anything else here.
pub fn set_base_folders(program_data: PathBuf, local_app_data: PathBuf) {
    let _ = BASE_FOLDERS.set((program_data, local_app_data));
}

fn base_folders() -> &'static (PathBuf, PathBuf) {
    BASE_FOLDERS.get_or_init(|| {
        let folder = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        if cfg!(windows) {
            let local = folder("LOCALAPPDATA").or_else(|| folder("USERPROFILE").map(|p| p.join("AppData\\Local")));
            let program = folder("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into());
            let local = local.unwrap_or_else(|| program.clone());
            (program, local)
        } else {
            let local = folder("XDG_DATA_HOME").or_else(|| folder("HOME").map(|p| p.join(".local/share")));
            ("/usr/share".into(), local.unwrap_or_else(std::env::temp_dir))
        }
    })
}

fn resolved() -> &'static Root {
    ROOT.get_or_init(|| Root { path: default_root(), portable: false })
}

pub fn root() -> &'static Path {
    &resolved().path
}

pub fn default_root() -> PathBuf {
    base_folders().0.join(PRODUCT_FOLDER)
}

/// True when state has been redirected out of %ProgramData%.
pub fn is_portable() -> bool {
    resolved().portable
}

/// Keeps all state in `root`. Must come before anything reads [`root`], which in practice means
/// the first lines of startup.
pub fn use_portable_root(root: impl Into<PathBuf>) -> Result<()> {
    let path = root.into();
    let now = ROOT.get_or_init(|| Root { path: path.clone(), portable: true });
    if !now.portable || !now.path.as_os_str().eq_ignore_ascii_case(&path) {
        return Err(Error::other("Paths were already resolved; set the portable root earlier."));
    }
    ensure_created()
}

pub fn journal_path() -> PathBuf {
    root().join("journal.jsonl")
}

pub fn logs_directory() -> PathBuf {
    root().join("logs")
}

pub fn profiles_directory() -> PathBuf {
    root().join("profiles")
}

/// The user's preferences for the app itself.
pub fn settings_path() -> PathBuf {
    root().join("settings.json")
}

/// Per-user state: what the watcher, which runs as the user, writes. Named here because removing
/// the app has to know every place the app writes.
pub fn local_state_root() -> PathBuf {
    base_folders().1.join(PRODUCT_FOLDER)
}

/// Per user, or beside a portable copy.
fn user_root() -> PathBuf {
    if is_portable() { root().to_path_buf() } else { local_state_root() }
}

/// Where versions up to 0.8 unpacked their graphics libraries.
pub fn unpacked_libraries() -> PathBuf {
    user_root().join("runtime")
}

/// What the background watcher has seen.
pub fn watch_log_path() -> PathBuf {
    user_root().join("watch.json")
}

/// Where the watcher is installed to: beside its log, so it finds the log from where it runs.
pub fn watch_directory() -> PathBuf {
    user_root().join("watch")
}

/// What the user chose for the watcher: alerts and fixes.
pub fn watch_settings_path() -> PathBuf {
    user_root().join("watch-settings.json")
}

/// Drives, batteries and starts of Windows over time. The app and the watcher both add to it.
pub fn health_history_path() -> PathBuf {
    user_root().join("health.json")
}

pub fn ensure_created() -> Result<()> {
    std::fs::create_dir_all(logs_directory())?;
    std::fs::create_dir_all(profiles_directory())?;
    remove_legacy_pending_marker(root());
    Ok(())
}

/// Deletes the marker of the auto-revert watchdog, which no longer exists. Nothing reads it, but
/// a "pending.json" beside the journal suggests something is still queued to happen. Failing to
/// remove it costs nothing.
pub fn remove_legacy_pending_marker(root: &Path) {
    let _ = std::fs::remove_file(root.join("pending.json"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test::TempDir;

    #[test]
    fn a_leftover_watchdog_marker_is_removed_and_nothing_else() {
        let dir = TempDir::new();
        let (marker, journal) = (dir.path().join("pending.json"), dir.path().join("journal.jsonl"));
        std::fs::write(&marker, r#"{"Id":"old","TweakIds":["graphics.hags"]}"#).unwrap();
        std::fs::write(&journal, "{}").unwrap();

        remove_legacy_pending_marker(dir.path());
        assert!(!marker.exists());
        assert!(journal.exists());

        // A clean install, and every launch after the first.
        remove_legacy_pending_marker(dir.path());
    }

    #[cfg(windows)]
    #[test]
    fn a_marker_that_cannot_be_deleted_does_not_take_startup_down() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TempDir::new();
        let marker = dir.path().join("pending.json");
        let held = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(&marker).unwrap();
        remove_legacy_pending_marker(dir.path());
        assert!(marker.exists());
        drop(held);
    }
}
