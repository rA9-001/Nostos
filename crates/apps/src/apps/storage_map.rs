//! Turns a scanned drive into the things somebody would recognise: their programs, their own
//! folders, what programs keep elsewhere, Windows, and the rest.
//!
//! Every byte is in exactly one entry. A program inside Documents is a program and not a
//! document, and a game inside Steam's folder is the game and not Steam. Whatever the drive says
//! is used beyond what could be read becomes an entry of its own, so the parts always add up.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nostos_sys::paths;
use nostos_sys::registry::{self, HKCU};
use windows::Win32::UI::Shell::{FOLDERID_Documents, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos};

use super::disk_scan::{DiskNode, DiskTree, SMALLEST};
use crate::files::{self, join, trimmed};

/// What a drive's space goes to. The order is the order the bar is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StoragePart {
    /// The folders of the programs and games on the Apps page.
    Programs,
    /// The Windows folder, the paging file and the hibernation file.
    Windows,
    /// Desktop, Documents, Downloads, Music, Pictures, Videos.
    Personal,
    /// What programs keep outside their own folder: caches, settings, saves.
    ProgramData,
    /// Everything the others do not account for.
    Other,
}

/// A folder or file whose part is known.
#[derive(Clone, Debug, PartialEq)]
pub struct StoragePlace {
    pub part: StoragePart,
    pub path: String,
    /// How many levels to look inside for the things to list. "AppData" says nothing; the folders
    /// two levels into it are the ones with a program's name on them.
    pub open: i32,
}

impl StoragePlace {
    pub fn new(part: StoragePart, path: impl Into<String>, open: i32) -> Self {
        Self { part, path: path.into(), open }
    }
}

/// One thing that takes space: what the table lists.
#[derive(Clone, Debug, PartialEq)]
pub struct StorageEntry {
    pub part: StoragePart,
    /// Where it is. Empty for space that could not be read.
    pub path: String,
    /// What is in it, when it was read.
    pub node: Option<Arc<DiskNode>>,
    /// Its size, without any other program that happens to sit inside it.
    pub bytes: i64,
    /// Many small things gathered into one line, rather than one thing.
    pub items: i32,
}

pub struct StorageMap {
    tree: DiskTree,
    /// The places on this drive, by lower-case path, in the order they were given.
    claims: Vec<(String, StoragePlace, Arc<DiskNode>)>,
    claimed: HashSet<String>,
    /// Every folder with a claim somewhere below it, in lower case.
    above: HashSet<String>,
    entries: Vec<StorageEntry>,
}

type Small = HashMap<StoragePart, (i32, i64)>;

impl StorageMap {
    /// `programs` are the folders of the programs on the Apps page, wherever they are; `used` is
    /// what Windows says is used on the drive.
    pub fn new(tree: DiskTree, programs: &[String], places: &[StoragePlace], used: i64) -> Self {
        let mut map = Self { tree, claims: vec![], claimed: HashSet::new(), above: HashSet::new(), entries: vec![] };

        // Programs first: one wins over the place it is in, and one too small to have been kept
        // is counted with whatever it is inside.
        let programs = programs.iter().map(|p| StoragePlace::new(StoragePart::Programs, p, 0));
        for mut place in programs.chain(places.iter().cloned()) {
            let Some(node) = map.tree.find(&place.path).cloned() else { continue };
            place.path.truncate(trimmed(&place.path).len());
            let key = place.path.to_lowercase();
            if !map.claimed.insert(key.clone()) {
                continue;
            }
            let mut parent = key.as_str();
            while let Some(at) = parent.rfind('\\') {
                parent = &parent[..at];
                if !map.above.insert(parent.to_string()) {
                    break;
                }
            }
            map.claims.push((key, place, node));
        }

        let (mut entries, mut small) = (Vec::new(), Small::new());
        let root = trimmed(&map.tree.root).to_string();
        map.collect(&map.tree.top, root, StoragePart::Other, 1, &mut entries, &mut small);
        for (key, place, node) in &map.claims {
            if place.part == StoragePart::Programs {
                entries.push(StorageEntry {
                    part: place.part,
                    path: place.path.clone(),
                    node: Some(node.clone()),
                    bytes: map.net(key, node),
                    items: 0,
                });
            } else {
                map.collect(node, place.path.clone(), place.part, place.open, &mut entries, &mut small);
            }
        }

        let mut small: Vec<_> = small.into_iter().filter(|(_, (_, bytes))| *bytes > 0).collect();
        small.sort_unstable_by_key(|(part, _)| *part);
        entries.extend(small.into_iter().map(|(part, (items, bytes))| gathered(part, items, bytes)));

        let unread = used - entries.iter().map(|e| e.bytes).sum::<i64>();
        if unread >= SMALLEST {
            entries.push(gathered(StoragePart::Other, 0, unread));
        }
        map.entries = largest_first(entries);
        map
    }

    /// Everything on the drive, largest first.
    pub fn entries(&self) -> &[StorageEntry] {
        &self.entries
    }

    /// What is inside a folder, largest first, leaving out other programs that live in it.
    pub fn inside(&self, folder: &StorageEntry) -> Vec<StorageEntry> {
        let Some(node) = &folder.node else { return Vec::new() };
        let mut entries = Vec::with_capacity(node.children.len() + 1);
        for child in &node.children {
            let path = join(&folder.path, &child.name);
            let key = path.to_lowercase();
            if !self.claimed.contains(&key) {
                let bytes = self.net(&key, child);
                entries.push(StorageEntry { part: folder.part, path, node: Some(child.clone()), bytes, items: 0 });
            }
        }
        if node.small_bytes > 0 {
            entries.push(gathered(folder.part, node.small_items, node.small_bytes));
        }
        largest_first(entries)
    }

    fn collect(
        &self,
        node: &Arc<DiskNode>,
        path: String,
        part: StoragePart,
        open: i32,
        entries: &mut Vec<StorageEntry>,
        small: &mut Small,
    ) {
        if node.is_file || (open == 0 && !self.above.contains(&path.to_lowercase())) {
            entries.push(StorageEntry { part, path, node: Some(node.clone()), bytes: node.bytes, items: 0 });
            return;
        }
        for child in &node.children {
            let at = join(&path, &child.name);
            if !self.claimed.contains(&at.to_lowercase()) {
                self.collect(child, at, part, (open - 1).max(0), entries, small);
            }
        }
        let (items, bytes) = small.entry(part).or_default();
        *items += node.small_items;
        *bytes += node.small_bytes;
    }

    /// A folder's size without the claimed folders in it, each taken off once however deep they nest.
    fn net(&self, key: &str, node: &DiskNode) -> i64 {
        node.bytes - self.claimed_below(key, node)
    }

    fn claimed_below(&self, key: &str, node: &DiskNode) -> i64 {
        if !self.above.contains(key) {
            return 0;
        }
        node.children
            .iter()
            .map(|child| {
                let at = join(key, &child.name.to_lowercase());
                if self.claimed.contains(&at) { child.bytes } else { self.claimed_below(&at, child) }
            })
            .sum()
    }
}

fn gathered(part: StoragePart, items: i32, bytes: i64) -> StorageEntry {
    StorageEntry { part, path: String::new(), node: None, bytes, items }
}

fn largest_first(mut entries: Vec<StorageEntry>) -> Vec<StorageEntry> {
    entries.retain(|e| e.bytes > 0);
    entries.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    entries
}

// ------------------------------------------------------------------ where things are on this PC

pub fn places() -> Vec<StoragePlace> {
    use StoragePart::{Other, Personal, ProgramData, Windows};

    let windows = files::text(paths::windows());
    let root = windows.get(..3).unwrap_or(r"C:\").to_string();
    let profile = files::text(paths::user_profile());
    let known = |id| files::text(paths::known(id));

    let places = [
        StoragePlace::new(Windows, windows, 1),
        StoragePlace::new(Windows, join(&root, "pagefile.sys"), 0),
        StoragePlace::new(Windows, join(&root, "hiberfil.sys"), 0),
        StoragePlace::new(Windows, join(&root, "swapfile.sys"), 0),
        StoragePlace::new(Personal, files::text(paths::desktop()), 0),
        StoragePlace::new(Personal, known(&FOLDERID_Documents), 0),
        StoragePlace::new(Personal, downloads(), 0),
        StoragePlace::new(Personal, known(&FOLDERID_Music), 0),
        StoragePlace::new(Personal, known(&FOLDERID_Pictures), 0),
        StoragePlace::new(Personal, known(&FOLDERID_Videos), 0),
        StoragePlace::new(ProgramData, join(&profile, "AppData"), 2),
        StoragePlace::new(ProgramData, files::text(paths::program_data()), 1),
        // Not parts of their own, but folders that would hide what is in them.
        StoragePlace::new(Other, files::text(paths::program_files()), 1),
        StoragePlace::new(Other, files::text(paths::program_files_x86()), 1),
        StoragePlace::new(Other, profile.clone(), 1),
        StoragePlace::new(Other, files::folder_of(&profile).unwrap_or_default(), 1),
    ];

    let mut seen = HashSet::new();
    places.into_iter().filter(|p| p.path.len() > 3 && seen.insert(trimmed(&p.path).to_lowercase())).collect()
}

/// Where Explorer keeps Downloads; people do move it.
pub fn downloads() -> String {
    let key = registry::Key::open(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders");
    key.and_then(|k| k.string_expanded("{374DE290-123F-4565-9164-39C4925E467B}"))
        .filter(|moved| !moved.is_empty())
        .unwrap_or_else(|| files::text(paths::user_profile().join("Downloads")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: i64 = 1 << 30;

    fn file(name: &str, gigabytes: i64) -> Arc<DiskNode> {
        Arc::new(DiskNode {
            name: name.into(),
            bytes: gigabytes * GB,
            is_file: true,
            children: vec![],
            small_items: 0,
            small_bytes: 0,
        })
    }

    fn folder_with(name: &str, small_items: i32, small_gb: i64, children: &[Arc<DiskNode>]) -> Arc<DiskNode> {
        let mut children = children.to_vec();
        children.sort_by_key(|c| std::cmp::Reverse(c.bytes));
        Arc::new(DiskNode {
            name: name.into(),
            bytes: children.iter().map(|c| c.bytes).sum::<i64>() + small_gb * GB,
            is_file: false,
            children,
            small_items,
            small_bytes: small_gb * GB,
        })
    }

    fn folder(name: &str, children: &[Arc<DiskNode>]) -> Arc<DiskNode> {
        folder_with(name, 0, 0, children)
    }

    /// A drive with 400 GB in it, of which Windows says 410 are used.
    fn map() -> StorageMap {
        let steam = folder(
            "Steam",
            &[
                folder(
                    "steamapps",
                    &[folder("common", &[folder("Game", &[file("game.pak", 120)])]), file("cache.bin", 2)],
                ),
                file("steam.dll", 3),
            ],
        );
        let app_data = folder(
            "AppData",
            &[
                folder_with(
                    "Local",
                    30,
                    1,
                    &[folder("Docker", &[file("disk.vhdx", 60)]), folder("Chat", &[file("chat.exe", 4)])],
                ),
                folder("Roaming", &[folder("Editor", &[file("cache", 20)])]),
            ],
        );
        let me = folder(
            "me",
            &[
                folder("Videos", &[folder("Holiday", &[file("beach.mp4", 70)]), file("clip.mp4", 10)]),
                folder("Documents", &[file("thesis.docx", 1), folder("Old game", &[file("old.exe", 9)])]),
                app_data,
                folder("Projects", &[file("big.iso", 25)]),
            ],
        );
        let top = folder(
            r"C:\",
            &[
                folder("Windows", &[folder("WinSxS", &[file("a.dll", 20)]), folder("System32", &[file("b.dll", 15)])]),
                file("pagefile.sys", 10),
                folder("Program Files", &[steam, folder("Unregistered", &[file("tool.exe", 5)])]),
                folder("Users", &[me, folder("other", &[file("x", 5)])]),
                folder_with("Stuff", 500, 2, &[file("backup.zip", 18)]),
            ],
        );

        use StoragePart::{Other, Personal, ProgramData, Windows};
        let places = [
            (Windows, r"C:\Windows", 1),
            (Windows, r"C:\pagefile.sys", 0),
            (Windows, r"C:\hiberfil.sys", 0),
            (Personal, r"C:\Users\me\Videos", 0),
            (Personal, r"C:\Users\me\Documents", 0),
            (ProgramData, r"C:\Users\me\AppData", 2),
            (Other, r"C:\Program Files", 1),
            (Other, r"C:\Users", 1),
            (Other, r"C:\Users\me", 1),
        ]
        .map(|(part, path, open)| StoragePlace::new(part, path, open));
        let programs = [
            r"C:\Program Files\Steam",
            r"C:\Program Files\Steam\steamapps\common\game",
            r"C:\Users\me\Documents\Old game\",
            r"C:\Users\me\AppData\Local\Chat",
            r"D:\Elsewhere",
        ]
        .map(String::from);
        StorageMap::new(DiskTree { root: r"C:\".into(), top }, &programs, &places, 410 * GB)
    }

    fn names(entries: &[StorageEntry]) -> Vec<(String, i64)> {
        entries.iter().map(|e| (files::name_of(&e.path).to_string(), e.bytes / GB)).collect()
    }

    #[test]
    fn every_byte_is_in_one_entry_and_the_entries_come_to_what_is_used() {
        let map = map();
        let part = |part| map.entries().iter().filter(|e| e.part == part).map(|e| e.bytes).sum::<i64>() / GB;

        assert_eq!(map.entries().iter().map(|e| e.bytes).sum::<i64>(), 410 * GB);
        assert!(map.entries().is_sorted_by_key(|e| std::cmp::Reverse(e.bytes)));
        assert_eq!(
            [StoragePart::Programs, StoragePart::Personal, StoragePart::ProgramData, StoragePart::Windows].map(part),
            [138, 81, 81, 45]
        );
        // What Windows counts and the scan could not see.
        assert!(map.entries().contains(&gathered(StoragePart::Other, 0, 10 * GB)));
    }

    #[test]
    fn a_program_is_a_program_wherever_it_is_and_never_counted_twice() {
        let map = map();
        let found = names(map.entries());
        // The game lives in Steam's folder, another in Documents, and a third in AppData.
        for expected in [("game", 120), ("Steam", 5), ("Old game", 9), ("Chat", 4), ("Unregistered", 5), ("Stuff", 20)]
        {
            assert!(found.contains(&(expected.0.to_string(), expected.1)), "{expected:?} in {found:?}");
        }
        for hidden in ["Elsewhere", "Program Files", "Users", "AppData", "Local"] {
            assert!(!found.iter().any(|(name, _)| name == hidden), "{hidden}");
        }
    }

    #[test]
    fn a_folder_opens_into_rows_that_come_to_its_own_size() {
        let map = map();
        let entry = |name: &str| map.entries().iter().find(|e| files::name_of(&e.path) == name).unwrap();

        assert_eq!(names(&map.inside(entry("Steam"))), [("steam.dll".into(), 3), ("steamapps".into(), 2)]);
        assert_eq!(names(&map.inside(entry("Videos"))), [("Holiday".into(), 70), ("clip.mp4".into(), 10)]);
        let stuff = map.inside(entry("Stuff"));
        assert_eq!(stuff[1], gathered(StoragePart::Other, 500, 2 * GB));
        assert!(map.inside(&stuff[1]).is_empty());
        assert_eq!(map.entries().iter().find(|e| e.items == 30).unwrap().part, StoragePart::ProgramData);
    }

    #[test]
    fn the_places_on_this_pc_are_real_and_listed_once() {
        let places = places();
        assert!(places.iter().all(|p| files::is_rooted(&p.path)));
        assert!(places.iter().any(|p| p.part == StoragePart::Personal));
        assert!(!downloads().contains('%'));
    }
}
