//! Reading folders: one listing each, shared out over a few threads.
//!
//! A folder's listing already carries each entry's size, date and attributes, so nothing in it is
//! ever opened. That, and not following links, is all there is to a fast walk.

use std::cell::Cell;
use std::mem::offset_of;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

use nostos_core::{Cancel, Result, Timestamp};
use nostos_machine::system_check::storage;
use nostos_sys::{Handle, WinResult};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FULL_DIR_INFO, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileFullDirectoryInfo, FileIdExtdDirectoryInfo, GetFileInformationByHandleEx, OPEN_EXISTING,
};
use windows::core::PCWSTR;

use crate::files;

/// A folder to read: UTF-16 in the `\\?\` form, which has no length limit and which Windows takes
/// as it is.
pub type Folder = Box<[u16]>;

const PREFIX: usize = r"\\?\".len();

pub fn folder(path: &str) -> Result<Folder> {
    let full = std::path::absolute(path)?;
    Ok(files::verbatim(files::trimmed(&full.to_string_lossy())).encode_utf16().collect())
}

/// The path as people write it.
pub fn text(folder: &[u16]) -> String {
    let text = String::from_utf16_lossy(folder);
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => String::from_utf16_lossy(&folder[PREFIX.min(folder.len())..]),
    }
}

pub fn child(folder: &[u16], name: &[u16]) -> Folder {
    let mut path = Vec::with_capacity(folder.len() + 1 + name.len());
    path.extend_from_slice(folder);
    path.push(u16::from(b'\\'));
    path.extend_from_slice(name);
    path.into()
}

/// One line of a folder's listing.
pub struct Entry<'a> {
    info: &'a FILE_FULL_DIR_INFO,
    name: &'a [u16],
    /// Only when it was asked for.
    extended: Option<&'a FILE_ID_EXTD_DIR_INFO>,
}

impl Entry<'_> {
    pub fn name(&self) -> &[u16] {
        self.name
    }

    pub fn attributes(&self) -> u32 {
        self.info.FileAttributes
    }

    pub fn is_folder(&self) -> bool {
        self.attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    pub fn is_reparse(&self) -> bool {
        self.attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }

    /// A junction or symbolic link, whose contents are somewhere else and counted there. OneDrive
    /// marks its folders with the same attribute, and those do hold files. Which it is has a place
    /// of its own in the longer form, and else stands where the size of the extended attributes
    /// would be.
    pub fn is_link(&self) -> bool {
        // Windows' own mark on every kind of link: IsReparseTagNameSurrogate.
        const STANDS_FOR_ANOTHER: u32 = 0x2000_0000;
        let tag = self.extended.map_or(self.info.EaSize, |e| e.ReparsePointTag);
        self.is_reparse() && tag & STANDS_FOR_ANOTHER != 0
    }

    pub fn size(&self) -> i64 {
        self.info.EndOfFile
    }

    /// The room it takes, which is less than its size where Windows compresses it or leaves out
    /// what is empty.
    pub fn on_disk(&self) -> i64 {
        self.info.AllocationSize
    }

    /// What the file is on its drive, whatever its name. Two names with one id are one file.
    pub fn id(&self) -> Option<u128> {
        self.extended.map(|e| u128::from_le_bytes(e.FileId.Identifier))
    }

    pub fn modified(&self) -> Timestamp {
        Timestamp::from_filetime(self.info.LastWriteTime)
    }

    pub fn created(&self) -> Timestamp {
        Timestamp::from_filetime(self.info.CreationTime)
    }
}

/// Room for some 500 entries, so that nearly every folder is one question.
const BUFFER: usize = 64 * 1024;

thread_local! {
    static SPARE: Cell<Vec<u64>> = const { Cell::new(Vec::new()) };
}

/// Calls `visit` for everything in a folder except `.` and `..`, until it says stop. An error
/// means the rest could not be read; what was visited still counts.
///
/// By handle rather than FindFirstFile, which takes a sixth longer for the same: it copies every
/// entry out one call at a time.
pub fn list(folder: &[u16], visit: impl FnMut(&Entry) -> ControlFlow<()>) -> Result<()> {
    list_as(folder, false, visit)
}

/// The same with every entry's [`Entry::id`], which sticks and memory cards (FAT, exFAT) refuse.
pub fn list_with_ids(folder: &[u16], visit: impl FnMut(&Entry) -> ControlFlow<()>) -> Result<()> {
    list_as(folder, true, visit)
}

fn list_as(folder: &[u16], ids: bool, mut visit: impl FnMut(&Entry) -> ControlFlow<()>) -> Result<()> {
    let handle = open(folder)?;
    while read(&handle, ids, &mut visit)?.is_continue() {}
    Ok(())
}

/// A folder to be listed, which may be reached through a link.
pub fn open(folder: &[u16]) -> Result<Handle> {
    let mut path = Vec::with_capacity(folder.len() + 2);
    path.extend_from_slice(folder);
    // Without the separator `C:` would be the raw volume.
    path.extend([u16::from(b'\\'), 0]);
    let handle = Handle(
        unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
        .win()?,
    );
    Ok(handle)
}

/// The next part of an open folder's listing, up to some 500 entries. False once there is no more.
pub fn list_some(folder: &Handle, mut visit: impl FnMut(&Entry)) -> Result<bool> {
    let more = read(folder, false, &mut |entry| {
        visit(entry);
        ControlFlow::Continue(())
    })?;
    Ok(more.is_continue())
}

/// One answer from Windows. `Break` at the end of the folder, or when `visit` says stop.
fn read(handle: &Handle, ids: bool, visit: &mut impl FnMut(&Entry) -> ControlFlow<()>) -> Result<ControlFlow<()>> {
    // Taken rather than borrowed: `visit` may list another folder.
    let mut buffer = SPARE.take();
    buffer.resize(BUFFER / 8, 0);
    let result = read_into(&mut buffer, handle, ids, visit);
    SPARE.set(buffer);
    result
}

fn read_into(
    buffer: &mut [u64],
    handle: &Handle,
    ids: bool,
    visit: &mut impl FnMut(&Entry) -> ControlFlow<()>,
) -> Result<ControlFlow<()>> {
    const DOT: u16 = b'.' as u16;
    let class = if ids { FileIdExtdDirectoryInfo } else { FileFullDirectoryInfo };
    let into = buffer.as_mut_ptr().cast();
    if let Err(e) = unsafe { GetFileInformationByHandleEx(handle.get(), class, into, BUFFER as u32) } {
        // An empty drive has not even "." in it, and says so differently.
        let is_end = [ERROR_NO_MORE_FILES, ERROR_FILE_NOT_FOUND].iter().any(|end| e.code() == end.to_hresult());
        return if is_end { Ok(ControlFlow::Break(())) } else { Err(e).win() };
    }
    let mut at = buffer.as_ptr().cast::<u8>();
    loop {
        // Windows wrote these: aligned to 8, and chained inside the buffer. The longer form
        // begins like the short one and differs from where the short one has its name.
        let entry = unsafe {
            let info = &*at.cast::<FILE_FULL_DIR_INFO>();
            let extended = ids.then(|| &*at.cast::<FILE_ID_EXTD_DIR_INFO>());
            let name = match extended {
                Some(_) => offset_of!(FILE_ID_EXTD_DIR_INFO, FileName),
                None => offset_of!(FILE_FULL_DIR_INFO, FileName),
            };
            let name = std::slice::from_raw_parts(at.add(name).cast(), info.FileNameLength as usize / 2);
            Entry { info, name, extended }
        };
        if !matches!(entry.name, [DOT] | [DOT, DOT]) && visit(&entry).is_break() {
            return Ok(ControlFlow::Break(()));
        }
        if entry.info.NextEntryOffset == 0 {
            return Ok(ControlFlow::Continue(()));
        }
        at = unsafe { at.add(entry.info.NextEntryOffset as usize) };
    }
}

/// Lists a folder given as text; one that is not there or may not be read has nothing in it.
pub fn list_text(path: &str, mut visit: impl FnMut(&Entry)) {
    if let Ok(folder) = folder(path) {
        let _ = list(&folder, |entry| {
            visit(entry);
            ControlFlow::Continue(())
        });
    }
}

/// The full paths of the folders directly in one. Nothing when it cannot be read.
pub fn subfolders(path: &str) -> Vec<String> {
    let mut found = Vec::new();
    list_text(path, |e| {
        if e.is_folder() {
            found.push(files::join(path, &String::from_utf16_lossy(e.name())));
        }
    });
    found
}

/// How many folders to read at once on an SSD. Nearly all the time goes to Windows opening them,
/// which more than eight threads only make each other wait for: measured with 20 processors, 15
/// threads were slower than 8.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 8))
}

/// Whether a path is on an SSD, and Windows is sure of it. A hard disk would only move its head
/// between several threads.
pub fn is_on_ssd(path: &str) -> bool {
    path.get(..3).and_then(storage::incurs_seek_penalty) == Some(false)
}

/// How many folders to read at once on the drive a path is on.
pub fn threads_for(path: &str) -> usize {
    if is_on_ssd(path) { threads() } else { 1 }
}

/// Folders the calling thread reads by itself first. Most walks end before other threads would
/// have started.
const ALONE: usize = 64;

/// How often a thread looks whether it should stop.
const CHECK_EVERY: usize = 32;

struct Pool<T> {
    state: Mutex<Waiting<T>>,
    wake: Condvar,
    /// Threads with nothing to do, readable without the lock.
    hungry: AtomicUsize,
    stop: AtomicBool,
}

struct Waiting<T> {
    items: Vec<T>,
    idle: usize,
    threads: usize,
}

/// Runs `work` on every item and on every item it adds, over up to `threads()` threads. Items
/// come back in no particular order. `Err` only when cancelled.
///
/// Each thread works on its own pile, newest first, which keeps the pile as short as the tree is
/// deep; when another thread runs dry it hands over the older half, the folders nearest the top
/// and so the largest. The lock is only taken when somebody is waiting.
pub fn each<T: Send>(
    threads: impl FnOnce() -> usize,
    cancel: &Cancel,
    items: Vec<T>,
    work: impl Fn(T, &mut Vec<T>) + Sync,
) -> Result<()> {
    each_after(ALONE, threads, cancel, items, work)
}

/// The same with another number of items before the other threads start.
pub fn each_after<T: Send>(
    alone: usize,
    threads: impl FnOnce() -> usize,
    cancel: &Cancel,
    mut items: Vec<T>,
    work: impl Fn(T, &mut Vec<T>) + Sync,
) -> Result<()> {
    cancel.check()?;
    let mut done = 0;
    while done < alone || items.len() < 2 {
        let Some(item) = items.pop() else { return cancel.check() };
        work(item, &mut items);
        done += 1;
        if done % CHECK_EVERY == 0 {
            cancel.check()?;
        }
    }

    let pool = Pool {
        state: Mutex::new(Waiting { items, idle: 0, threads: 1 }),
        wake: Condvar::new(),
        hungry: AtomicUsize::new(0),
        stop: AtomicBool::new(false),
    };
    std::thread::scope(|scope| {
        for _ in 1..threads() {
            pool.state().threads += 1;
            // Windows may be out of threads. Those there are do the work as well.
            if std::thread::Builder::new().spawn_scoped(scope, || pool.run(cancel, &work)).is_err() {
                pool.state().threads -= 1;
                break;
            }
        }
        pool.run(cancel, &work);
    });
    cancel.check()
}

impl<T> Pool<T> {
    fn state(&self) -> MutexGuard<'_, Waiting<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn run(&self, cancel: &Cancel, work: &(impl Fn(T, &mut Vec<T>) + Sync)) {
        let mut mine = Vec::new();
        let mut done = 0usize;
        while self.take(&mut mine) {
            while let Some(item) = mine.pop() {
                done += 1;
                if done.is_multiple_of(CHECK_EVERY) && cancel.is_cancelled() {
                    self.stop.store(true, Ordering::Relaxed);
                }
                if self.stop.load(Ordering::Relaxed) {
                    mine.clear();
                    break;
                }
                work(item, &mut mine);
                if mine.len() > 1 && self.hungry.load(Ordering::Relaxed) > 0 {
                    let mut state = self.state();
                    let half = mine.len() / 2;
                    state.items.extend(mine.drain(..half));
                    drop(state);
                    self.wake.notify_all();
                }
            }
        }
    }

    /// Waits for something to do. False once every thread is waiting, for then nothing can come.
    fn take(&self, mine: &mut Vec<T>) -> bool {
        let mut state = self.state();
        state.idle += 1;
        self.hungry.store(state.idle, Ordering::Relaxed);
        loop {
            if self.stop.load(Ordering::Relaxed) {
                state.items.clear();
            }
            if !state.items.is_empty() {
                let share = state.items.len().div_ceil(state.idle);
                let rest = state.items.len() - share;
                mine.extend(state.items.drain(rest..));
                state.idle -= 1;
                self.hungry.store(state.idle, Ordering::Relaxed);
                return true;
            }
            if state.idle == state.threads {
                self.wake.notify_all();
                return false;
            }
            state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU64;

    use super::*;

    #[test]
    fn every_item_is_worked_on_once_however_many_threads_there_are() {
        for threads in [1, 2, 16] {
            let (count, sum) = (AtomicU64::new(0), AtomicU64::new(0));
            // Each number stands for a folder holding all smaller powers of two.
            each(
                || threads,
                &Cancel::new(),
                vec![14u64],
                |n, below| {
                    count.fetch_add(1, Ordering::Relaxed);
                    sum.fetch_add(n, Ordering::Relaxed);
                    below.extend(0..n);
                },
            )
            .unwrap();
            assert_eq!(count.into_inner(), 1 << 14, "{threads} threads");
            assert_eq!(sum.into_inner(), (1 << 14) - 1);
        }
    }

    #[test]
    fn a_walk_that_never_ends_can_be_stopped() {
        for threads in [1, 8] {
            let cancel = Cancel::new();
            let seen = AtomicU64::new(0);
            let result = each(
                || threads,
                &cancel,
                vec![()],
                |(), below| {
                    if seen.fetch_add(1, Ordering::Relaxed) == 5000 {
                        cancel.cancel();
                    }
                    below.extend([(), ()]);
                },
            );
            assert!(result.unwrap_err().is_cancelled());
        }
    }

    #[test]
    fn a_folder_with_more_in_it_than_one_answer_holds_is_read_to_its_end() {
        let root = crate::testing::Folder::new();
        let long = "n".repeat(200);
        for i in 0..400 {
            root.file(&format!("{long}{i}"), i % 3);
        }
        root.file(r"below\x", 1);
        let (mut names, mut bytes) = (std::collections::HashSet::new(), 0);
        list_text(root.root(), |entry| {
            // One listing inside another has a buffer of its own.
            if entry.is_folder() {
                list_text(&root.path("below"), |inner| assert_eq!((inner.name(), inner.size()), (&[120u16][..], 1)));
            }
            bytes += entry.size();
            names.insert(entry.name().to_vec());
        });
        assert_eq!((names.len(), bytes), (401, 399));
    }

    #[test]
    fn a_long_path_is_read_like_any_other() {
        let root = std::env::temp_dir().join(format!("nostos-walk-{}", nostos_core::id::new_id()));
        let deep = (0..12).fold(root.clone(), |p, i| p.join(format!("a folder with a long name {i}")));
        std::fs::create_dir_all(files::verbatim(&files::text(&deep))).unwrap();
        std::fs::write(files::verbatim(&files::text(deep.join("x.txt"))), "hello").unwrap();

        let mut found = Vec::new();
        list_text(&files::text(&deep), |e| found.push((String::from_utf16_lossy(e.name()), e.size())));
        assert_eq!(found, [("x.txt".to_string(), 5)]);
        assert_eq!(text(&folder(&files::text(&deep)).unwrap()), files::text(&deep));
        assert!(files::file_exists(&files::text(deep.join("x.txt"))));

        std::fs::remove_dir_all(files::verbatim(&files::text(&root))).unwrap();
    }
}
