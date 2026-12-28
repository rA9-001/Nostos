//! Measures and empties the places in [`cleanup_targets`](super::cleanup_targets).
//!
//! Everything here is deliberately dull. Which places, and why each is safe, was decided in the
//! list; what is left is doing it without surprises:
//!
//! - Never the folder itself, only what is inside it. Programs expect their cache folder to exist.
//! - Never across a junction or symbolic link. One inside Temp can point anywhere on the machine,
//!   and following it turns "empty a cache" into "delete somebody's documents".
//! - Never a file in use. That is the normal case in Temp, not an error: it is skipped and counted.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};

use nostos_core::{Cancel, Result, Timestamp};
use nostos_sys::time::from_filetime;
use windows::Win32::Storage::FileSystem::{
    DeleteFileW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesExW, GetFileExInfoStandard, RemoveDirectoryW, SetFileAttributesW,
    WIN32_FILE_ATTRIBUTE_DATA,
};
use windows::core::PCWSTR;

use super::cleanup_targets::{self, CleanupTarget};
use crate::files;
use crate::walk::{self, Folder};

/// Why a target cannot be emptied by this process, when that is knowable without trying. A value
/// rather than a sentence, because the sentence is the window's to write, in its reader's language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CleanupBlock {
    #[default]
    None,
    /// Outside this user's profile, and this process is not elevated.
    NeedsAdmin,
}

/// What one target holds right now.
#[derive(Clone, Debug, PartialEq)]
pub struct CleanupFinding {
    pub target: CleanupTarget,
    /// Total size of the files that would be removed.
    pub bytes: i64,
    pub files: i32,
    /// Files that match but are younger than the age rule allows, so that a number that looks too
    /// small has an explanation next to it.
    pub held: i32,
    /// Set for a machine-wide folder while not elevated. It is measured all the same: "you would
    /// get 2 GB back if you ran this elevated" is worth knowing.
    pub blocked: CleanupBlock,
    pub exists: bool,
}

impl CleanupFinding {
    pub fn has_anything(&self) -> bool {
        self.files > 0
    }

    pub fn needs_admin(&self) -> bool {
        self.blocked == CleanupBlock::NeedsAdmin
    }

    pub fn can_clean(&self) -> bool {
        self.blocked == CleanupBlock::None && self.files > 0
    }
}

/// What actually happened when a target was emptied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CleanupResult {
    pub id: String,
    pub bytes_freed: i64,
    pub files_removed: i32,
    pub skipped: i32,
    pub problems: Vec<String>,
    /// Set when the sweep was refused before it started.
    pub blocked: CleanupBlock,
}

impl CleanupResult {
    pub fn needs_admin(&self) -> bool {
        self.blocked == CleanupBlock::NeedsAdmin
    }
}

fn blocked(target: &CleanupTarget, elevated: bool) -> CleanupBlock {
    if target.needs_elevation && !elevated { CleanupBlock::NeedsAdmin } else { CleanupBlock::None }
}

/// Written too recently for the target's age rule. A date in the future is as recent as it gets.
fn is_too_young(target: &CleanupTarget, now: Timestamp, modified: Timestamp) -> bool {
    target.minimum_age.is_some_and(|age| now.since(modified) < age)
}

// ------------------------------------------------------------------ measuring

/// Measures every target. Reads only; changes nothing.
pub fn scan(elevated: bool) -> Vec<CleanupFinding> {
    measure_all(cleanup_targets::all(), elevated)
}

/// Measures one target.
pub fn measure(target: &CleanupTarget, elevated: bool) -> CleanupFinding {
    measure_all(std::slice::from_ref(target), elevated).remove(0)
}

/// All targets in one walk, so that threads done with a small one help with the large ones. A
/// folder's listing already carries each file's size, date and attributes, so nothing else is
/// asked; the walk that deletes asks again about every file, which would be far too slow here.
fn measure_all(targets: &[CleanupTarget], elevated: bool) -> Vec<CleanupFinding> {
    #[derive(Default)]
    struct Sum {
        bytes: AtomicI64,
        files: AtomicI32,
        held: AtomicI32,
    }
    let now = Timestamp::now();
    let sums: Vec<Sum> = targets.iter().map(|_| Sum::default()).collect();
    let exists: Vec<bool> = targets.iter().map(|t| files::folder_exists(&t.path)).collect();
    let roots = targets.iter().enumerate().filter(|(at, _)| exists[*at]);
    let folders = roots.filter_map(|(at, t)| Some((at, walk::folder(&t.path).ok()?))).collect();

    let _ = walk::each(walk::threads, &Cancel::new(), folders, |(at, folder): (usize, Folder), below| {
        let (target, sum) = (&targets[at], &sums[at]);
        let (mut bytes, mut files, mut held) = (0, 0, 0);
        // Gone since its parent was read, or not ours: what was found still counts.
        let _ = walk::list(&folder, |entry| {
            // Links are passed over here exactly as they are when deleting.
            if entry.is_reparse() {
            } else if entry.is_folder() {
                below.push((at, walk::child(&folder, entry.name())));
            } else if matches(target.pattern, entry.name()) {
                if is_too_young(target, now, entry.modified()) {
                    held += 1;
                } else {
                    bytes += entry.size();
                    files += 1;
                }
            }
            ControlFlow::Continue(())
        });
        sum.bytes.fetch_add(bytes, Ordering::Relaxed);
        sum.files.fetch_add(files, Ordering::Relaxed);
        sum.held.fetch_add(held, Ordering::Relaxed);
    });

    let findings = targets.iter().zip(sums).zip(exists);
    findings
        .map(|((target, sum), exists)| CleanupFinding {
            target: target.clone(),
            bytes: sum.bytes.into_inner(),
            files: sum.files.into_inner(),
            held: sum.held.into_inner(),
            blocked: blocked(target, elevated),
            exists,
        })
        .collect()
}

/// `*` and `?`, without case.
fn matches(pattern: &str, name: &[u16]) -> bool {
    if pattern == "*" {
        return true;
    }
    let same = |p: u8, c: u16| p == b'?' || u8::try_from(c).is_ok_and(|c| c.eq_ignore_ascii_case(&p));
    let pattern = pattern.as_bytes();
    let (mut p, mut n) = (0, 0);
    // Where to go on from when what follows the last star turns out not to fit.
    let mut star = None;
    while n < name.len() {
        if pattern.get(p) == Some(&b'*') {
            star = Some((p, n));
            p += 1;
        } else if pattern.get(p).is_some_and(|&c| same(c, name[n])) {
            p += 1;
            n += 1;
        } else if let Some((at, from)) = star {
            star = Some((at, from + 1));
            p = at + 1;
            n = from + 1;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}

// ------------------------------------------------------------------ emptying

/// Empties one target, and reports what it could not take.
///
/// Deleted rather than recycled, the one place in this program that does that. The list earns it:
/// everything on it regenerates, so there is nothing to undo, and recycling would free no space.
pub fn clean(
    target: &CleanupTarget,
    elevated: bool,
    on_progress: Option<&dyn Fn(&str)>,
    cancel: &Cancel,
) -> Result<CleanupResult> {
    let mut result =
        CleanupResult { id: target.id.to_string(), blocked: blocked(target, elevated), ..Default::default() };
    if result.needs_admin() || !files::folder_exists(&target.path) {
        return Ok(result);
    }
    let root = files::full(&target.path)?;
    let now = Timestamp::now();

    // Every folder below the target, each after the one it is in.
    let mut folders: Vec<Folder> = Vec::new();
    let mut pending = vec![walk::folder(&root)?];
    let mut is_top = true;
    while let Some(folder) = pending.pop() {
        cancel.check()?;
        // Asked again: it was a folder when its parent was listed, and may be a link by now.
        if !std::mem::take(&mut is_top) && is_link_at(&folder) {
            continue;
        }
        // The whole listing first, so that deleting does not disturb it.
        let mut found = Vec::new();
        let _ = walk::list(&folder, |entry| {
            if entry.is_reparse() {
            } else if entry.is_folder() {
                let below = walk::child(&folder, entry.name());
                if inside(&root, &walk::text(&below)) {
                    folders.push(below.clone());
                    pending.push(below);
                }
            } else if matches(target.pattern, entry.name()) {
                found.push(walk::child(&folder, entry.name()));
            }
            ControlFlow::Continue(())
        });
        for file in found {
            cancel.check()?;
            let path = walk::text(&file);
            if !inside(&root, &path) {
                continue;
            }
            match remove_file(&file, target, now, || on_progress.iter().for_each(|report| report(&path))) {
                Removal::Removed(bytes) => {
                    result.bytes_freed += bytes;
                    result.files_removed += 1;
                }
                Removal::Skipped => result.skipped += 1,
                Removal::IsLink => {}
            }
        }
    }

    // The empty folders left behind, deepest first, but never the target itself: a cache folder
    // that disappears is a bug in whatever owned it. Only for a target that is all of its folder.
    if target.pattern == "*" {
        for folder in folders.iter().rev() {
            cancel.check()?;
            // A new empty one may be what an installer has just made to unpack into. By when it was
            // made: emptying it a moment ago counts as a change.
            if !is_link_at(folder) && !created(folder).is_some_and(|made| is_too_young(target, now, made)) {
                // Windows refuses one with something in it, which is the answer wanted.
                let _ = unsafe { RemoveDirectoryW(PCWSTR(terminated(folder).as_ptr())) };
            }
        }
    }
    Ok(result)
}

enum Removal {
    Removed(i64),
    /// In use, too young, or not ours.
    Skipped,
    IsLink,
}

/// Deletes one file, by what it is now rather than what its folder's listing said.
fn remove_file(file: &[u16], target: &CleanupTarget, now: Timestamp, report: impl FnOnce()) -> Removal {
    let name = terminated(file);
    let name = PCWSTR(name.as_ptr());
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    if unsafe { GetFileAttributesExW(name, GetFileExInfoStandard, (&raw mut data).cast()) }.is_err() {
        return Removal::Skipped;
    }
    if data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Removal::IsLink;
    }
    if is_too_young(target, now, from_filetime(data.ftLastWriteTime)) {
        return Removal::Skipped;
    }
    report();
    // Read-only is not a claim about importance here: installers leave such files in Temp all the
    // time, and this is the file's own folder being emptied.
    if data.dwFileAttributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
        let rest = data.dwFileAttributes & !FILE_ATTRIBUTE_READONLY.0;
        let rest = if rest == 0 { FILE_ATTRIBUTE_NORMAL } else { FILE_FLAGS_AND_ATTRIBUTES(rest) };
        let _ = unsafe { SetFileAttributesW(name, rest) };
    }
    match unsafe { DeleteFileW(name) } {
        Ok(()) => Removal::Removed((i64::from(data.nFileSizeHigh) << 32) | i64::from(data.nFileSizeLow)),
        Err(_) => Removal::Skipped,
    }
}

fn created(path: &[u16]) -> Option<Timestamp> {
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    let name = terminated(path);
    unsafe { GetFileAttributesExW(PCWSTR(name.as_ptr()), GetFileExInfoStandard, (&raw mut data).cast()) }.ok()?;
    Some(from_filetime(data.ftCreationTime))
}

fn terminated(path: &[u16]) -> Vec<u16> {
    let mut text = Vec::with_capacity(path.len() + 1);
    text.extend_from_slice(path);
    text.push(0);
    text
}

/// A junction, symbolic link or mount point. Unreadable is treated as one: both mean "do not walk
/// into it".
pub fn is_link(path: &str) -> bool {
    files::attributes(path).is_none_or(|a| a & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0)
}

fn is_link_at(folder: &[u16]) -> bool {
    is_link(&String::from_utf16_lossy(folder))
}

/// Whether a resolved path is genuinely the root or under it. The backstop for the link check
/// rather than a duplicate of it: a delete that escapes its root is the one failure this feature
/// must not have.
pub fn inside(root: &str, path: &str) -> bool {
    match (files::full(root), files::full(path)) {
        (Ok(root), Ok(path)) => files::within(&path, &root),
        _ => false,
    }
}

/// Whether this process could touch machine-wide locations.
pub fn is_elevated() -> bool {
    nostos_sys::process::is_elevated()
}

/// Every target here is a folder the test made. The list of real ones is only ever measured.
#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::Duration;

    use super::super::cleanup_targets::CleanupGroup;
    use super::*;
    use crate::testing::Folder;

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn target(path: &str) -> CleanupTarget {
        CleanupTarget {
            id: "test.target",
            group: CleanupGroup::Temp,
            path: path.into(),
            pattern: "*",
            minimum_age: None,
            needs_elevation: false,
        }
    }

    fn aged(path: &str) -> CleanupTarget {
        CleanupTarget { minimum_age: Some(DAY), ..target(path) }
    }

    fn clean_all(target: &CleanupTarget) -> CleanupResult {
        clean(target, true, None, &Cancel::new()).unwrap()
    }

    fn make_old(path: &str) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - DAY * 3).unwrap();
    }

    #[test]
    fn nothing_outside_the_target_counts_as_inside_it() {
        for (path, expected) in [
            (r"C:\cache\a\b.txt", true),
            (r"C:\cache", true),
            (r"c:\CACHE\a", true),
            (r"C:\cache\..\other\b.txt", false),
            (r"C:\cacheother\b.txt", false),
            (r"C:\Windows\System32", false),
        ] {
            assert_eq!(inside(r"C:\cache", path), expected, "{path}");
        }
    }

    #[test]
    fn a_name_matches_its_pattern_whatever_its_case() {
        for (pattern, name, expected) in [
            ("*", "anything", true),
            ("*cache_*.db", "thumbcache_100.db", true),
            ("*cache_*.db", "IconCache_.DB", true),
            ("*cache_*.db", "thumbcache_100.db.bak", false),
            ("*cache_*.db", "settings.dat", false),
            ("*cache_*.db", "cache_cache_.dbx.db", true),
            ("a?c", "abc", true),
            ("a?c", "ac", false),
        ] {
            let name: Vec<u16> = name.encode_utf16().collect();
            assert_eq!(matches(pattern, &name), expected, "{pattern} {}", String::from_utf16_lossy(&name));
        }
    }

    /// An installer that left a junction in Temp pointing at somebody's documents would otherwise
    /// turn "empty a cache" into "delete my documents".
    #[test]
    fn a_junction_out_of_the_folder_is_not_followed() {
        let root = Folder::new();
        let treasure = root.file(r"outside\important.txt", 16);
        root.file(r"cache\deep\junk.tmp", 4);
        let links = [r"cache\link", r"cache\deep\link"].map(|l| root.junction(l, &root.path("outside")));
        assert!(links.iter().all(|l| is_link(l)) && !is_link(&root.path("cache")));

        let target = target(&root.path("cache"));
        let finding = measure(&target, true);
        assert_eq!((finding.files, finding.bytes), (1, 4));
        let result = clean_all(&target);
        assert_eq!((result.files_removed, result.bytes_freed, result.skipped), (1, 4, 0));
        assert!(files::file_exists(&treasure), "the sweep followed a link out of its own folder");
        assert!(links.iter().all(|l| files::folder_exists(l)));
    }

    #[test]
    fn the_folder_itself_survives_being_emptied() {
        let root = Folder::new();
        root.file("a.txt", 3);
        let read_only = root.file(r"deep\deeper\b.txt", 4);
        root.folder(r"empty\inside");
        let mut permissions = std::fs::metadata(&read_only).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&read_only, permissions).unwrap();

        let seen = RefCell::new(Vec::new());
        let report = |path: &str| seen.borrow_mut().push(path.to_string());
        let result = clean(&target(root.root()), true, Some(&report), &Cancel::new()).unwrap();

        assert_eq!((result.files_removed, result.bytes_freed, result.skipped), (2, 7, 0));
        assert!(files::folder_exists(root.root()));
        assert_eq!(std::fs::read_dir(root.root()).unwrap().count(), 0, "empty subfolders should go");
        assert_eq!(seen.take(), [root.path("a.txt"), read_only]);
    }

    #[test]
    fn a_file_younger_than_the_age_rule_is_left_alone_and_counted() {
        let root = Folder::new();
        let old = root.file("old.txt", 5);
        make_old(&old);
        let fresh = [root.file("fresh1.txt", 1), root.file(r"below\fresh2.txt", 1)];
        let unpacking = root.folder("just made");
        let target = aged(root.root());

        let finding = measure(&target, true);
        assert_eq!((finding.files, finding.bytes, finding.held), (1, 5, 2));
        let result = clean_all(&target);
        assert_eq!((result.files_removed, result.skipped), (1, 2));
        assert!(!files::file_exists(&old) && fresh.iter().all(|f| files::file_exists(f)));
        assert!(files::folder_exists(&unpacking), "an installer may be about to use it");
    }

    #[test]
    fn a_file_in_use_is_skipped_and_its_folder_stays() {
        let root = Folder::new();
        let held = root.file(r"in use\held.tmp", 5);
        root.file(r"in use\free.tmp", 5);
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(&held).unwrap();
        let result = clean_all(&target(root.root()));
        assert_eq!((result.files_removed, result.skipped, result.problems.len()), (1, 1, 0));
        drop(open);
        assert!(files::file_exists(&held));
    }

    #[test]
    fn only_files_matching_the_pattern_are_touched() {
        let root = Folder::new();
        let cache = root.file("thumbcache_100.db", 9);
        let other = root.file("settings.dat", 9);
        let empty = root.folder("not a cache");
        let result = clean_all(&CleanupTarget { pattern: "*cache_*.db", ..target(root.root()) });
        assert_eq!(result.files_removed, 1);
        assert!(!files::file_exists(&cache) && files::file_exists(&other) && files::folder_exists(&empty));
    }

    #[test]
    fn a_machine_wide_target_is_measured_but_refused_without_elevation() {
        let root = Folder::new();
        let kept = root.file("a.txt", 500);
        let target = CleanupTarget { needs_elevation: true, ..target(root.root()) };

        let finding = measure(&target, false);
        assert_eq!(finding.bytes, 500);
        assert!(finding.has_anything() && finding.needs_admin() && !finding.can_clean());
        let result = clean(&target, false, None, &Cancel::new()).unwrap();
        assert!(result.needs_admin() && result.problems.is_empty() && result.files_removed == 0);
        assert!(files::file_exists(&kept));
    }

    #[test]
    fn a_target_that_is_not_on_this_machine_is_not_a_failure() {
        let root = Folder::new();
        let missing = target(&root.path("nope"));
        let finding = measure(&missing, true);
        assert!(!finding.exists && !finding.has_anything());
        assert_eq!(clean_all(&missing), CleanupResult { id: "test.target".into(), ..Default::default() });
    }

    #[test]
    fn a_cancelled_sweep_stops_before_it_takes_anything() {
        let root = Folder::new();
        let file = root.file("a.txt", 1);
        let cancel = Cancel::new();
        cancel.cancel();
        assert!(clean(&target(root.root()), true, None, &cancel).unwrap_err().is_cancelled());
        assert!(files::file_exists(&file));
    }
}
