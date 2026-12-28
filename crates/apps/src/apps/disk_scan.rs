//! Reads every folder on a drive once and adds it up.
//!
//! One pass rather than a walk per question, so that the parts of the drive, the programs and any
//! folder somebody opens all come from the same numbers and cannot disagree. Only names and
//! sizes are read, never a file's contents, and folders this user may not read are passed over.
//!
//! What counts is the room a file takes, once. Package stores and Windows itself give one file
//! many names, and adding up every name can come to more than the drive holds.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use nostos_core::{Cancel, Result};

use super::app_folder::ONLINE_ONLY;
use crate::files;
use crate::walk::{self, Folder};

/// A folder or file on a scanned drive, with everything inside it added up.
#[derive(Clone, Debug, PartialEq)]
pub struct DiskNode {
    pub name: String,
    pub bytes: i64,
    pub is_file: bool,
    /// What is in it, largest first. Only what is worth a row of its own: a drive has a million
    /// files and nobody is looking for the ones that take nothing.
    pub children: Vec<Arc<DiskNode>>,
    /// The rest, counted.
    pub small_items: i32,
    pub small_bytes: i64,
}

/// A drive, scanned.
#[derive(Clone, Debug, PartialEq)]
pub struct DiskTree {
    /// Ends in a separator.
    pub root: String,
    pub top: Arc<DiskNode>,
}

impl DiskTree {
    /// The folder or file at a full path, or `None` when it is elsewhere, gone or too small to
    /// have been kept.
    pub fn find(&self, path: &str) -> Option<&Arc<DiskNode>> {
        let inside = path.get(self.root.len()..).unwrap_or_default();
        if !files::same(&path[..path.len() - inside.len()], &self.root) {
            return None;
        }
        inside
            .split('\\')
            .filter(|part| !part.is_empty())
            .try_fold(&self.top, |node, part| node.children.iter().find(|c| files::same(&c.name, part)))
    }
}

/// Smaller than this is not kept as a row of its own.
pub const SMALLEST: i64 = 5 * 1024 * 1024;

/// Smaller than this is not remembered to find its other names: there are far too many of them for
/// what they add up to.
const REMEMBERED: i64 = 16 * 1024;

/// The files seen so far, over many locks so that the threads do not wait for each other.
struct Seen([Mutex<HashSet<u128>>; 64]);

impl Seen {
    /// Whether this is another name of a file that already counts.
    fn again(&self, entry: &walk::Entry) -> bool {
        let Some(id) = entry.id().filter(|_| entry.on_disk() >= REMEMBERED) else { return false };
        !self.0[id as usize % self.0.len()].lock().unwrap_or_else(|e| e.into_inner()).insert(id)
    }
}

/// `parallel`: several folders at a time. Much faster on an SSD, and slower on a hard disk, which
/// then spends its time moving the head between them. `found` is told the bytes found as they
/// are, from several threads at once.
pub fn scan(root: &str, parallel: bool, found: Option<&(dyn Fn(i64) + Sync)>, cancel: &Cancel) -> Result<DiskTree> {
    scan_keeping(root, parallel, found, cancel, SMALLEST)
}

pub fn scan_keeping(
    root: &str,
    parallel: bool,
    found: Option<&(dyn Fn(i64) + Sync)>,
    cancel: &Cancel,
    smallest: i64,
) -> Result<DiskTree> {
    let threads = || if parallel { walk::threads() } else { 1 };
    let whole = Mutex::new(Sum::default());
    let start = walk::folder(root)?;
    // Links are not followed, so what goes for this folder goes for everything below it.
    let has_ids = walk::list_with_ids(&start, |_| ControlFlow::Break(())).is_ok();
    let seen = Seen(std::array::from_fn(|_| Mutex::default()));
    let top = Arc::new(Pending::new(start, None));

    walk::each(threads, cancel, vec![top], |folder: Arc<Pending>, below| {
        let mut sum = Sum::default();
        let already = below.len();
        let visit = |entry: &walk::Entry| {
            if entry.is_folder() {
                if !entry.is_link() {
                    below.push(Arc::new(Pending::new(walk::child(&folder.path, entry.name()), Some(folder.clone()))));
                }
            } else if entry.attributes() & ONLINE_ONLY == 0 && !seen.again(entry) {
                // A name is only worth making for what is kept: nearly all files are only added up.
                sum.add(entry.on_disk(), smallest, || DiskNode {
                    name: String::from_utf16_lossy(entry.name()),
                    bytes: entry.on_disk(),
                    is_file: true,
                    children: Vec::new(),
                    small_items: 0,
                    small_bytes: 0,
                });
            }
            ControlFlow::Continue(())
        };
        // Not ours to read, or gone since its parent was read. What was found still counts.
        let _ = if has_ids { walk::list_with_ids(&folder.path, visit) } else { walk::list(&folder.path, visit) };
        if let Some(found) = found.filter(|_| sum.bytes > 0) {
            found(sum.bytes);
        }
        folder.waiting.fetch_add((below.len() - already) as u32, Ordering::Relaxed);
        folder.sum().merge(sum);
        add_up(folder, smallest, &whole);
    })?;

    let whole = std::mem::take(&mut *whole.lock().unwrap_or_else(|e| e.into_inner()));
    Ok(DiskTree { root: format!("{}\\", files::trimmed(root)), top: Arc::new(whole.into_node(root.to_string())) })
}

/// A folder read but not yet added up. It lives only until everything below it is known, so what
/// is in memory at any moment is the way down to where the threads are, not the drive.
struct Pending {
    path: Folder,
    parent: Option<Arc<Pending>>,
    /// Itself, and the folders in it that are not added up yet.
    waiting: AtomicU32,
    sum: Mutex<Sum>,
}

impl Pending {
    fn new(path: Folder, parent: Option<Arc<Pending>>) -> Self {
        Self { path, parent, waiting: AtomicU32::new(1), sum: Mutex::default() }
    }

    fn sum(&self) -> std::sync::MutexGuard<'_, Sum> {
        self.sum.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn name(&self) -> String {
        let from = self.path.iter().rposition(|&c| c == u16::from(b'\\')).map_or(0, |i| i + 1);
        String::from_utf16_lossy(&self.path[from..])
    }
}

#[derive(Default)]
struct Sum {
    bytes: i64,
    kept: Vec<Arc<DiskNode>>,
    small_items: i32,
    small_bytes: i64,
}

impl Sum {
    fn add(&mut self, bytes: i64, smallest: i64, node: impl FnOnce() -> DiskNode) {
        self.bytes += bytes;
        if bytes >= smallest {
            self.kept.push(Arc::new(node()));
        } else {
            self.small_items += 1;
            self.small_bytes += bytes;
        }
    }

    fn merge(&mut self, other: Self) {
        self.bytes += other.bytes;
        self.kept.extend(other.kept);
        self.small_items += other.small_items;
        self.small_bytes += other.small_bytes;
    }

    fn into_node(mut self, name: String) -> DiskNode {
        self.kept.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        self.kept.shrink_to_fit();
        DiskNode {
            name,
            bytes: self.bytes,
            is_file: false,
            children: self.kept,
            small_items: self.small_items,
            small_bytes: self.small_bytes,
        }
    }
}

/// Notes that a folder's own listing is done. Whoever finishes the last thing in a folder adds
/// the folder to the one above, and so on up.
fn add_up(mut folder: Arc<Pending>, smallest: i64, whole: &Mutex<Sum>) {
    while folder.waiting.fetch_sub(1, Ordering::AcqRel) == 1 {
        let sum = std::mem::take(&mut *folder.sum());
        let Some(parent) = folder.parent.clone() else {
            *whole.lock().unwrap_or_else(|e| e.into_inner()) = sum;
            return;
        };
        parent.sum().add(sum.bytes, smallest, || sum.into_node(folder.name()));
        folder = parent;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicI64;

    use super::*;

    #[test]
    fn a_scan_adds_up_folders_keeps_what_is_large_and_does_not_follow_a_link() {
        // The largest unit a drive is usually divided into, so that a file takes what it is long.
        const UNIT: i64 = 64 * 1024;
        let root = std::env::temp_dir().join(format!("nostos-scan-{}", nostos_core::id::new_id()));
        for (path, units) in
            [(r"big\deep\er\film.mkv", 6), (r"big\note.txt", 1), (r"small\a.txt", 2), (r"loose.bin", 4)]
        {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![1; units * UNIT as usize]).unwrap();
        }
        // The same file under another name.
        std::fs::hard_link(root.join(r"big\deep\er\film.mkv"), root.join(r"big\deep\er\copy.mkv")).unwrap();
        // A junction needs no rights to make, unlike a symbolic link.
        let junction = nostos_sys::tool::run_default(
            "cmd.exe",
            &["/c", "mklink", "/J", &files::text(root.join("loop")), &files::text(&root)],
        );
        assert!(junction.unwrap().ok());

        let root_text = files::text(&root);
        for parallel in [true, false] {
            let found = AtomicI64::new(0);
            let add = |bytes| {
                found.fetch_add(bytes, Ordering::Relaxed);
            };
            let tree = scan_keeping(&root_text, parallel, Some(&add), &Cancel::new(), 3 * UNIT).unwrap();

            assert_eq!(tree.top.bytes, 13 * UNIT);
            assert_eq!(found.into_inner(), 13 * UNIT);
            assert_eq!(tree.top.children.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["big", "loose.bin"]);
            assert_eq!((tree.top.small_items, tree.top.small_bytes), (1, 2 * UNIT));
            let deep = tree.find(&files::text(root.join(r"BIG\deep\er"))).unwrap();
            assert_eq!((deep.bytes, deep.children.len(), deep.small_items), (6 * UNIT, 1, 0));
            assert_eq!(tree.find(&files::text(root.join("small"))), None);
            assert_eq!(tree.find(r"Q:\elsewhere"), None);
            assert_eq!(tree.find("Q:"), None);
        }

        let cancelled = Cancel::new();
        cancelled.cancel();
        assert!(scan(&root_text, true, None, &cancelled).unwrap_err().is_cancelled());

        std::fs::remove_dir(root.join("loop")).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
