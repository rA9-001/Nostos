use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::thread::{available_parallelism, scope};

use nostos_machine::system_check::storage;

/// Calls `visit` with the folder, name and size of each `.exe` in a folder and up to `depth`
/// levels below it, those nearest the top first, until it says stop. Links are not followed, and
/// a folder that cannot be read is passed over.
pub fn each(folder: &str, depth: usize, mut visit: impl FnMut(&str, String, i64) -> ControlFlow<()>) {
    let mut level = vec![PathBuf::from(folder)];
    for depth_left in (0..=depth).rev() {
        // A hard disk would only move its head between several folders.
        let several = level.len() > 32 && folder.get(..3).and_then(storage::incurs_seek_penalty) == Some(false);
        let list = |folder: &PathBuf| list(folder, depth_left > 0);
        let listed = if several { map(&level, list) } else { level.iter().map(list).collect() };
        let mut below = Vec::new();
        for (folder, (folders, programs)) in level.iter().zip(listed) {
            let folder = folder.to_string_lossy();
            for (name, size) in programs {
                if visit(&folder, name, size).is_break() {
                    return;
                }
            }
            below.extend(folders);
        }
        level = below;
    }
}

/// The folders directly in one, if they are `wanted`, and its programs with their sizes.
fn list(folder: &PathBuf, wanted: bool) -> (Vec<PathBuf>, Vec<(String, i64)>) {
    let (mut folders, mut programs) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        // Part of the listing: no file is opened for it.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if wanted {
                folders.push(entry.path());
            }
        } else if kind.is_file()
            && Path::new(&entry.file_name()).extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            && let Ok(data) = entry.metadata()
        {
            programs.push((entry.file_name().to_string_lossy().into_owned(), data.len() as i64));
        }
    }
    (folders, programs)
}

/// `work` on every item, over a few threads. The results are in the items' order.
pub fn map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = available_parallelism().map_or(1, |n| n.get()).min(6);
    let work = &work;
    scope(|s| {
        let each = |share| s.spawn(move || <[T]>::iter(share).map(work).collect::<Vec<R>>());
        let shares: Vec<_> = items.chunks(items.len().div_ceil(threads).max(1)).map(each).collect();
        shares.into_iter().flat_map(|share| share.join().unwrap_or_default()).collect()
    })
}

/// `extension` with its dot, ignoring case.
pub fn has_extension(name: &str, extension: &str) -> bool {
    let at = name.len().wrapping_sub(extension.len());
    name.get(at..).is_some_and(|end| end.eq_ignore_ascii_case(extension))
}
