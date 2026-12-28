//! Deleting for good, several files at once, each reached through the folder it is in.
//!
//! **What a file holds hardly matters, how many there are does.** Windows gives back 24 GB in one
//! file as fast as in a small one, and spends its time on finding, opening and unlisting each. So
//! every folder is opened once and its files are named to Windows relative to that, which saves
//! looking up the whole path for each; and several threads take the files of one folder as readily
//! as those of several.
//!
//! That is also what keeps a delete where it belongs. A folder that is swapped for a junction half
//! way changes nothing for the handle that is already open, and a link is only ever opened as
//! itself, never as what it leads to.

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};

use nostos_core::{Cancel, Result, Timestamp};
use nostos_sys::Handle;
use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS, NtOpenFile,
};
use windows::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, HANDLE, OBJ_CASE_INSENSITIVE, UNICODE_STRING,
};
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_ACCESS_RIGHTS, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO,
    FILE_DISPOSITION_INFO_EX, FILE_DISPOSITION_INFO_EX_FLAGS, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx,
    GetFileInformationByHandleEx, SYNCHRONIZE, SetFileInformationByHandle,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;
use windows::core::PWSTR;

use crate::walk::{self, Entry};

/// What becomes of one entry of a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A file or a link goes. So does a folder, once everything in it has.
    Take,
    /// Only the contents of a folder. A link has none.
    Empty,
    /// It stays, and is counted as left behind.
    Skip,
    /// It stays, and nobody asked for it to go.
    Leave,
}

pub struct Rules<'a> {
    /// Asked about everything in the folder and below it; the flag is set for what lies directly
    /// in the folder itself.
    pub choose: &'a (dyn Fn(&Entry, bool) -> Choice + Sync),
    /// Leave a file written since then. Asked of the file itself: its folder's listing may be
    /// behind for one that somebody has open.
    pub not_written_since: Option<Timestamp>,
    /// Told after every few files, from several threads at once.
    pub progress: &'a (dyn Fn(Step) + Sync),
    pub threads: usize,
}

/// Some files that have just gone.
pub struct Step<'a> {
    pub bytes: i64,
    folder: &'a Node,
    name: &'a [u16],
}

impl Step<'_> {
    /// The last of them.
    pub fn path(&self) -> String {
        walk::text(&walk::child(&self.folder.path(), self.name))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Deleted {
    pub bytes: i64,
    pub files: i32,
    /// Files and links that stayed: in use, not ours, or skipped by the rules.
    pub left: i32,
}

/// Few enough that the threads share even one folder evenly and a progress bar moves, and enough
/// that handing them over costs nothing beside deleting them.
const AT_ONCE: usize = 16;

/// Rounds of those before the other threads start: most caches are empty sooner.
const ALONE: usize = 4;

/// How many files to delete at once on the drive a path is on.
///
/// Far more than there are processors, for these threads mostly wait. An SSD takes its time to be
/// told which room is free again, up to a millisecond for each file, and once it has fallen behind
/// with that, whoever deletes has to wait for it. The more of them wait at once, the sooner it is
/// over. 20,000 files with 6 GB in them, several times in turn on a busy SSD: 24 s with one thread,
/// 7 s with 8, 1.7 s with 128, and no better with 256. On one with nothing else to do, 8 are as
/// fast as 128.
pub fn threads_for(path: &str) -> usize {
    if walk::is_on_ssd(path) { 128 } else { 1 }
}

/// Files of this size go before all others. Nearly all the room is in them, and there are few: of
/// a game with 100 GB, all but a little is free again at once, however long the rest takes.
const LARGE: i64 = 16 << 20;

/// Deletes what is in a folder, but never the folder itself. Stops when cancelled, and then says
/// so rather than what had gone.
pub fn inside(folder: &str, rules: &Rules, cancel: &Cancel) -> Result<Deleted> {
    let only_large = |entry: &Entry, at_top: bool| match (rules.choose)(entry, at_top) {
        Choice::Take if entry.is_folder() => Choice::Empty,
        Choice::Take if entry.size() >= LARGE => Choice::Take,
        Choice::Empty => Choice::Empty,
        _ => Choice::Leave,
    };
    // Reading everything twice costs a hundredth of deleting it.
    let large = round(folder, &Rules { choose: &only_large, ..*rules }, cancel)?;
    let rest = round(folder, rules, cancel)?;
    // What stayed the first time was there to stay again.
    Ok(Deleted { bytes: large.bytes + rest.bytes, files: large.files + rest.files, left: rest.left })
}

fn round(folder: &str, rules: &Rules, cancel: &Cancel) -> Result<Deleted> {
    cancel.check()?;
    let path = walk::folder(folder)?;
    let root = Node { handle: walk::open(&path)?, takes_itself: false, name: path, parent: None };
    let (bytes, files, left) = (AtomicI64::new(0), AtomicI32::new(0), AtomicI32::new(0));

    walk::each_after(
        ALONE,
        || rules.threads,
        cancel,
        vec![Item::Listing(Arc::new(root))],
        |item, below| match item {
            Item::Folder(parent, name, takes_itself) => {
                // One that may not be read or deleted stays, like everything in it.
                if let Some(folder) = Node::open(parent, name, takes_itself) {
                    left.fetch_add(list(Arc::new(folder), rules, below), Ordering::Relaxed);
                }
            }
            Item::Listing(folder) => {
                left.fetch_add(list(folder, rules, below), Ordering::Relaxed);
            }
            Item::Files(folder, names) => {
                let mut gone = Deleted::default();
                let mut last = None;
                for (name, size) in names.iter() {
                    if cancel.is_cancelled() {
                        break;
                    }
                    if remove(&folder, name, rules.not_written_since) {
                        gone.bytes += size;
                        gone.files += 1;
                        last = Some(name);
                    } else {
                        gone.left += 1;
                    }
                }
                bytes.fetch_add(gone.bytes, Ordering::Relaxed);
                files.fetch_add(gone.files, Ordering::Relaxed);
                left.fetch_add(gone.left, Ordering::Relaxed);
                if let Some(name) = last {
                    (rules.progress)(Step { bytes: gone.bytes, folder: &folder, name });
                }
            }
        },
    )?;
    Ok(Deleted { bytes: bytes.into_inner(), files: files.into_inner(), left: left.into_inner() })
}

enum Item {
    /// A folder in another, not opened yet, and whether it goes too.
    Folder(Arc<Node>, walk::Folder, bool),
    /// What is left of a folder's listing.
    Listing(Arc<Node>),
    Files(Arc<Node>, Names),
}

/// Reads the next part of a folder and shares out what is in it. The rest of the listing goes
/// first, so that it is done last: of a folder with a million files, only a few thousand names
/// are ever in memory. Returns how many entries the rules skip.
fn list(folder: Arc<Node>, rules: &Rules, below: &mut Vec<Item>) -> i32 {
    let at_top = folder.parent.is_none();
    let rest = below.len();
    let (mut skipped, mut names) = (0, Names::default());
    let more = walk::list_some(&folder.handle, |entry| {
        let can_enter = entry.is_folder() && !entry.is_link();
        match (rules.choose)(entry, at_top) {
            Choice::Skip => skipped += 1,
            choice @ (Choice::Take | Choice::Empty) if can_enter => {
                below.push(Item::Folder(folder.clone(), entry.name().into(), choice == Choice::Take));
            }
            Choice::Take => {
                names.push(entry.name(), if entry.is_folder() { 0 } else { entry.size() });
                if names.len() == AT_ONCE {
                    below.push(Item::Files(folder.clone(), std::mem::take(&mut names)));
                }
            }
            Choice::Empty | Choice::Leave => {}
        }
    });
    if names.len() > 0 {
        below.push(Item::Files(folder.clone(), names));
    }
    if more.unwrap_or(false) {
        below.insert(rest, Item::Listing(folder));
    }
    skipped
}

/// An open folder. It lives as long as something in it is still to be done, and the last one to
/// let go of it deletes it.
struct Node {
    handle: Handle,
    takes_itself: bool,
    /// The whole path for the first one, and its name for every other.
    name: walk::Folder,
    parent: Option<Arc<Node>>,
}

impl Node {
    fn open(parent: Arc<Node>, name: walk::Folder, takes_itself: bool) -> Option<Self> {
        let read = FILE_LIST_DIRECTORY | SYNCHRONIZE;
        let options = FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT;
        let whole = takes_itself.then(|| open(&parent.handle, &name, read | DELETE, options)).flatten();
        // Not ours to delete, but what is in it may be.
        let (handle, takes_itself) = match whole {
            Some(handle) => (handle, true),
            None => (open(&parent.handle, &name, read, options)?, false),
        };
        Some(Self { handle, takes_itself, name, parent: Some(parent) })
    }

    fn path(&self) -> walk::Folder {
        let (mut at, mut names) = (self, Vec::new());
        while let Some(parent) = &at.parent {
            names.push(&at.name);
            at = parent;
        }
        names.iter().rev().fold(at.name.clone(), |path, name| walk::child(&path, name))
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        if self.takes_itself {
            // Windows refuses one with something in it, which is the answer wanted.
            mark(&self.handle);
        }
        // Gone only once it is closed, and its parent can only go after it.
        drop(std::mem::replace(&mut self.handle, Handle(HANDLE::default())));
        // One after the other: folders can be nested deeper than calls can.
        let mut next = self.parent.take();
        while let Some(mut parent) = next.and_then(Arc::into_inner) {
            next = parent.parent.take();
        }
    }
}

/// The names of some files with their sizes, in one piece of memory rather than one each.
#[derive(Default)]
struct Names {
    text: Vec<u16>,
    /// Where each name ends.
    files: Vec<(u32, i64)>,
}

impl Names {
    fn push(&mut self, name: &[u16], size: i64) {
        self.text.extend_from_slice(name);
        self.files.push((self.text.len() as u32, size));
    }

    fn len(&self) -> usize {
        self.files.len()
    }

    fn iter(&self) -> impl Iterator<Item = (&[u16], i64)> {
        let mut start = 0;
        self.files.iter().map(move |&(end, size)| {
            let name = &self.text[start..end as usize];
            start = end as usize;
            (name, size)
        })
    }
}

fn remove(folder: &Node, name: &[u16], not_written_since: Option<Timestamp>) -> bool {
    let access = if not_written_since.is_some() { DELETE | FILE_READ_ATTRIBUTES } else { DELETE };
    let Some(file) = open(&folder.handle, name, access, NTCREATEFILE_CREATE_OPTIONS(0)) else { return false };
    if not_written_since.is_some_and(|since| written(&file).is_none_or(|at| at > since)) {
        return false;
    }
    mark(&file)
}

fn written(file: &Handle) -> Option<Timestamp> {
    let mut info = FILE_BASIC_INFO::default();
    let size = size_of_val(&info) as u32;
    unsafe { GetFileInformationByHandleEx(file.get(), FileBasicInfo, (&raw mut info).cast(), size) }.ok()?;
    Some(Timestamp::from_filetime(info.LastWriteTime))
}

/// Opens something by its name in an open folder. Win32 has no such call. A link is opened as
/// itself.
fn open(
    folder: &Handle,
    name: &[u16],
    access: FILE_ACCESS_RIGHTS,
    options: NTCREATEFILE_CREATE_OPTIONS,
) -> Option<Handle> {
    // Windows never lists such a name. One would lead somewhere else.
    if name.is_empty() || name.contains(&u16::from(b'\\')) {
        return None;
    }
    let bytes = u16::try_from(size_of_val(name)).ok()?;
    let name = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(name.as_ptr().cast_mut()) };
    let what = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: folder.get(),
        ObjectName: &raw const name,
        Attributes: OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let (mut handle, mut status) = (HANDLE::default(), IO_STATUS_BLOCK::default());
    let options = (options | FILE_OPEN_REPARSE_POINT).0;
    let opened = unsafe { NtOpenFile(&mut handle, access.0, &what, &mut status, share.0, options) };
    opened.is_ok().then(|| Handle(handle))
}

/// Has Windows delete what is open. The name goes at once, even while a virus scanner still looks
/// at the file, so that the folder it was in can go too. Read-only is no reason to keep one:
/// whoever gets here has decided about the folder it is in.
fn mark(file: &Handle) -> bool {
    let all = FILE_DISPOSITION_FLAG_DELETE.0
        | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
        | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0;
    let info = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_INFO_EX_FLAGS(all) };
    let size = size_of_val(&info) as u32;
    match unsafe { SetFileInformationByHandle(file.get(), FileDispositionInfoEx, (&raw const info).cast(), size) } {
        Ok(()) => true,
        // Memory sticks and other drives without NTFS know only the old way.
        Err(e)
            if [ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, ERROR_INVALID_FUNCTION]
                .iter()
                .any(|old| e.code() == old.to_hresult()) =>
        {
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            let size = size_of_val(&info) as u32;
            unsafe { SetFileInformationByHandle(file.get(), FileDispositionInfo, (&raw const info).cast(), size) }
                .is_ok()
        }
        Err(_) => false,
    }
}

/// Every folder here is one the test made.
#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::Mutex;

    use super::*;
    use crate::files;
    use crate::testing::Folder;

    fn everything(folder: &str, threads: usize) -> Deleted {
        let rules = Rules { choose: &|_, _| Choice::Take, not_written_since: None, progress: &|_| {}, threads };
        inside(folder, &rules, &Cancel::new()).unwrap()
    }

    fn is_empty(folder: &str) -> bool {
        std::fs::read_dir(files::verbatim(folder)).unwrap().next().is_none()
    }

    #[test]
    fn everything_goes_but_the_folder_itself_however_many_threads_there_are() {
        for threads in [1, 8] {
            let root = Folder::new();
            for i in 0..1500 {
                root.file(&format!(r"flat\file with a name of some length {i}"), 1);
            }
            for i in 0..300 {
                root.file(&format!(r"deep\{}\{}\{i}", i % 7, i % 5), 2);
            }
            root.folder(r"empty\inside");
            let read_only = root.file("read only", 5);
            let mut permissions = std::fs::metadata(&read_only).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(&read_only, permissions).unwrap();

            let gone = everything(root.root(), threads);
            assert_eq!(gone, Deleted { bytes: 1500 + 600 + 5, files: 1801, left: 0 }, "{threads} threads");
            assert!(files::folder_exists(root.root()) && is_empty(root.root()));
        }
    }

    #[test]
    fn a_link_goes_without_what_it_leads_to() {
        let root = Folder::new();
        let treasure = root.file(r"outside\important.txt", 16);
        root.file(r"bin\deep\junk", 4);
        root.junction(r"bin\link", &root.path("outside"));
        root.junction(r"bin\deep\link", &root.path("outside"));
        assert_eq!(everything(&root.path("bin"), 8), Deleted { bytes: 4, files: 3, left: 0 });
        assert!(is_empty(&root.path("bin")) && files::file_exists(&treasure));
    }

    #[test]
    fn a_file_in_use_stays_with_the_folders_it_is_in() {
        let root = Folder::new();
        let held = root.file(r"a\b\held", 5);
        root.file(r"a\b\free", 5);
        root.file(r"a\c\free", 5);
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(&held).unwrap();
        assert_eq!(everything(root.root(), 8), Deleted { bytes: 10, files: 2, left: 1 });
        drop(open);
        assert!(files::file_exists(&held) && !files::folder_exists(&root.path(r"a\c")));
    }

    /// A folder's listing is brought up to date when a file is closed, not when it is written.
    #[test]
    fn a_file_is_asked_itself_when_it_was_written() {
        let root = Folder::new();
        let files = [root.file("old", 1), root.file("new", 1)];
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        let old = std::fs::File::options().write(true).open(&files[0]).unwrap();
        old.set_modified(std::time::SystemTime::now() - day * 3).unwrap();
        drop(old);
        let since = Timestamp(Timestamp::now().0 - nostos_core::time::duration_to_ticks(day));
        let rules =
            Rules { choose: &|_, _| Choice::Take, not_written_since: Some(since), progress: &|_| {}, threads: 1 };
        let gone = inside(root.root(), &rules, &Cancel::new()).unwrap();
        assert_eq!((gone.files, gone.left), (1, 1));
        assert!(!files::file_exists(&files[0]) && files::file_exists(&files[1]));
    }

    #[test]
    fn folders_nested_very_deep_are_deleted() {
        let root = Folder::new();
        let deep = files::verbatim(&root.path(&vec!["d"; 800].join(r"\")));
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(format!(r"{deep}\x"), "x").unwrap();
        assert_eq!(everything(root.root(), 2), Deleted { bytes: 1, files: 1, left: 0 });
        assert!(is_empty(root.root()));
    }

    #[test]
    fn progress_adds_up_and_names_a_file_that_has_gone() {
        let root = Folder::new();
        for i in 0..200 {
            root.file(&format!(r"some\where\{i}"), 3);
        }
        let told = Mutex::new((0, Vec::new()));
        let progress = |step: Step| {
            let mut told = told.lock().unwrap();
            told.0 += step.bytes;
            told.1.push(step.path());
        };
        let rules = Rules { choose: &|_, _| Choice::Take, not_written_since: None, progress: &progress, threads: 4 };
        inside(root.root(), &rules, &Cancel::new()).unwrap();
        let (bytes, paths) = told.into_inner().unwrap();
        assert_eq!((bytes, paths.len()), (600, 200usize.div_ceil(AT_ONCE)));
        assert!(paths.iter().all(|p| files::below(p, &root.path(r"some\where")) && !files::file_exists(p)));
    }

    #[test]
    fn the_large_ones_go_first() {
        let root = Folder::new();
        for i in 0..500 {
            root.file(&format!(r"{}\{i}", i % 9), 1);
        }
        let large = root.file(r"3\deep\large", 0);
        std::fs::File::options().write(true).open(&large).unwrap().set_len(LARGE as u64).unwrap();
        let first = Mutex::new(None);
        let progress = |step: Step| _ = first.lock().unwrap().get_or_insert_with(|| step.path());
        let rules = Rules { choose: &|_, _| Choice::Take, not_written_since: None, progress: &progress, threads: 8 };
        let gone = inside(root.root(), &rules, &Cancel::new()).unwrap();
        assert_eq!(gone, Deleted { bytes: LARGE + 500, files: 501, left: 0 });
        assert_eq!(first.into_inner().unwrap(), Some(large));
        assert!(is_empty(root.root()));
    }

    #[test]
    fn stopped_half_way_it_leaves_the_rest() {
        let root = Folder::new();
        for i in 0..2000 {
            root.file(&format!("{i}"), 0);
        }
        let cancel = Cancel::new();
        let stop = |_: Step| cancel.cancel();
        let rules = Rules { choose: &|_, _| Choice::Take, not_written_since: None, progress: &stop, threads: 4 };
        assert!(inside(root.root(), &rules, &cancel).unwrap_err().is_cancelled());
        assert!(std::fs::read_dir(root.root()).unwrap().count() > 1000);
    }

    #[test]
    fn a_name_that_leads_elsewhere_is_not_opened() {
        let root = Folder::new();
        root.file(r"a\b", 1);
        let folder = walk::open(&walk::folder(root.root()).unwrap()).unwrap();
        let opens = |name: &str| {
            let name: Vec<u16> = name.encode_utf16().collect();
            open(&folder, &name, FILE_READ_ATTRIBUTES, NTCREATEFILE_CREATE_OPTIONS(0)).is_some()
        };
        assert!(opens("a"));
        assert!(!opens(r"a\b") && !opens("") && !opens("..") && !opens(r"..\x"));
    }
}
