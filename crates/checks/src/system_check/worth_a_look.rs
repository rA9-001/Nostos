//! The Storage page's list of space that is most likely wasted, so that nobody has to go
//! looking. Only what can be said with confidence, and nothing is removed except by a click on
//! that one item.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use nostos_core::Timestamp;

use crate::date::DateOnly;

/// What an item is, which decides what it says and what its button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LookKind {
    /// An installer in Downloads for over a month: it has done its job.
    Installer,
    /// "setup (1).exe" beside an identical "setup.exe": the browser saved it twice.
    Duplicate,
    /// The installer of a program that is installed now.
    Installed,
    /// An archive beside the folder it was unpacked into.
    Unpacked,
    /// Any large file that has sat in Downloads for months.
    LargeDownload,
    /// A game nobody has played in months.
    Game,
    /// What a graphics driver's installer unpacked to C:\NVIDIA or C:\AMD and left behind.
    DriverLeftover,
    /// The previous Windows, kept after an upgrade.
    WindowsOld,
    /// The memory dumps Windows writes on a blue screen.
    MemoryDump,
    /// An installed program not opened for months, by Windows' own record of what ran.
    UnusedProgram,
}

/// Something large that is probably not needed, with what is known about it.
#[derive(Clone, Debug, PartialEq)]
pub struct LookCandidate {
    pub kind: LookKind,
    pub name: String,
    /// The file or folder.
    pub path: String,
    pub bytes: i64,
    /// When the file arrived, or the game was last played; `None` where it does not matter.
    pub last_used_utc: Option<Timestamp>,
    /// The launcher's id for a game ("steam:1172470"), which its uninstall goes through.
    pub id: Option<String>,
    /// What the row names besides the item: the original of a copy, the installed program, the
    /// unpacked folder.
    pub about: Option<String>,
}

/// An installed program, with the programs in its folder that Windows could have seen run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgramUse {
    /// The Apps page's id for it, so its row can open it there.
    pub id: String,
    pub name: String,
    pub bytes: i64,
    pub exes: Vec<String>,
    pub installed_on: Option<DateOnly>,
}

/// A file at the top of Downloads, as the probe found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadFile {
    pub name: String,
    pub path: String,
    pub bytes: i64,
    /// The later of its creation and last change: when it arrived here.
    pub added_utc: Timestamp,
    /// The product name in an installer's version information, when it has one.
    pub product: Option<String>,
}

impl LookCandidate {
    /// Removed by moving it to the Recycle Bin. Not a driver's leftovers: the installer ran as
    /// administrator, so only an administrator can delete them, which Explorer asks for itself.
    pub fn goes_to_bin(&self) -> bool {
        use LookKind::*;
        !matches!(self.kind, Game | WindowsOld | MemoryDump | UnusedProgram | DriverLeftover)
    }

    /// Certain to be unneeded, so "move all" may take it. A large download is only probably
    /// unneeded, and is decided one at a time.
    pub fn is_sure(&self) -> bool {
        matches!(self.kind, LookKind::Duplicate | LookKind::Installed | LookKind::Unpacked)
    }

    /// Only Windows' own Disk Cleanup may remove it: it needs administrator rights and Windows'
    /// own bookkeeping.
    pub fn needs_windows_cleanup(&self) -> bool {
        matches!(self.kind, LookKind::WindowsOld | LookKind::MemoryDump)
    }
}

const MB: i64 = 1 << 20;
const GB: i64 = 1 << 30;

/// An installer smaller than this is not worth asking about, nor worth reading its version.
pub const INSTALLED_MIN_BYTES: i64 = 5 * MB;

const MAX_ITEMS: usize = 50;

const fn days(count: u64) -> Duration {
    Duration::from_secs(count * 86_400)
}

/// The items worth showing, largest first.
pub fn pick(candidates: impl IntoIterator<Item = LookCandidate>, now_utc: Timestamp) -> Vec<LookCandidate> {
    let worth = |c: &LookCandidate| {
        let (least, age) = match c.kind {
            LookKind::Installer if is_installer(&c.name) => (20 * MB, days(30)),
            LookKind::Installer => return false,
            LookKind::Duplicate | LookKind::Unpacked => (MB, Duration::ZERO),
            // A setup downloaded this week may still be about to be run again.
            LookKind::Installed => (INSTALLED_MIN_BYTES, days(3)),
            LookKind::LargeDownload => (500 * MB, days(90)),
            LookKind::Game => (5 * GB, days(90)),
            LookKind::DriverLeftover | LookKind::WindowsOld | LookKind::MemoryDump => (50 * MB, Duration::ZERO),
            LookKind::UnusedProgram => (200 * MB, days(180)),
        };
        c.bytes >= least && (age.is_zero() || c.last_used_utc.is_some_and(|at| now_utc >= at + age))
    };
    let mut seen = HashSet::new();
    let mut picked: Vec<_> =
        candidates.into_iter().filter(worth).filter(|c| seen.insert(c.path.to_lowercase())).collect();
    picked.sort_by_key(|c| std::cmp::Reverse(c.bytes));
    picked.truncate(MAX_ITEMS);
    picked
}

// ---------------------------------------------------------------- programs

/// Fewer programs than this in Prefetch means it is switched off or was just cleared, and a
/// program missing from it says nothing.
const MIN_RUNS: usize = 50;

/// Programs that run without being opened, or that other programs need: never called unused.
const NEVER_UNUSED: [&str; 32] = [
    "runtime",
    "redistributable",
    "driver",
    "sdk",
    "framework",
    ".net",
    "visual c++",
    "webview",
    "directx",
    "update",
    "helper",
    "service",
    "nvidia",
    "amd ",
    "intel",
    "realtek",
    "chipset",
    "microsoft edge",
    "windows",
    "nostos",
    "steam",
    "epic games launcher",
    "ea app",
    "ubisoft connect",
    "battle.net",
    "gog galaxy",
    "antivirus",
    "security",
    "defender",
    "vpn",
    "backup",
    "onedrive",
];

/// The name as Prefetch records it, without case: Windows keeps the first 29 characters of a
/// program's file name, and a longer one would otherwise never match, so that a program used
/// every day would be called unused.
fn prefetch_name(exe: &str) -> String {
    exe.chars().take(29).flat_map(char::to_lowercase).collect()
}

/// Installed programs, by Windows' Prefetch: each program's executables against the last time
/// Windows saw each run ("BLENDER.EXE" and when). A program Prefetch has no record of has not run
/// since at least its oldest record, which is what the row says, never more. Nothing at all when
/// Prefetch looks switched off. [`pick`] then drops those that ran lately.
pub fn unused(programs: &[ProgramUse], runs: &[(String, Timestamp)]) -> Vec<LookCandidate> {
    let Some(oldest) = runs.iter().map(|(_, at)| *at).min().filter(|_| runs.len() >= MIN_RUNS) else {
        return Vec::new();
    };
    let mut last: HashMap<String, Timestamp> = HashMap::with_capacity(runs.len());
    for (exe, at) in runs {
        let seen = last.entry(prefetch_name(exe)).or_insert(*at);
        *seen = (*seen).max(*at);
    }

    let look = |p: &ProgramUse| {
        let name = p.name.to_lowercase();
        if p.exes.is_empty() || NEVER_UNUSED.iter().any(|word| name.contains(word)) {
            return None;
        }
        let ran = p.exes.iter().filter_map(|e| last.get(&prefetch_name(e))).max();
        let (when, about) = match ran {
            Some(at) => (*at, "ran"),
            None if p.installed_on.is_none_or(|day| day.start_utc() < oldest) => (oldest, "before"),
            None => return None,
        };
        Some(LookCandidate {
            kind: LookKind::UnusedProgram,
            name: p.name.clone(),
            path: p.id.clone(),
            bytes: p.bytes,
            last_used_utc: Some(when),
            id: Some(p.id.clone()),
            about: Some(about.to_string()),
        })
    };
    programs.iter().filter_map(look).collect()
}

// ---------------------------------------------------------------- Downloads

/// What people download to install something once. Archives and disk images are not on the list:
/// one may hold anything, and is only called a leftover once it has been unpacked, or when it is
/// large and has not been touched for months.
fn is_installer(file_name: &str) -> bool {
    [".exe", ".msi", ".msix", ".msixbundle", ".appx", ".appxbundle"].contains(&extension(file_name).as_str())
}

fn is_archive(file_name: &str) -> bool {
    [".zip", ".7z", ".rar", ".tar", ".gz"].contains(&extension(file_name).as_str())
}

/// "Setup", ".EXE".
fn split_name(file_name: &str) -> (&str, &str) {
    file_name.split_at(file_name.rfind('.').unwrap_or(file_name.len()))
}

/// Lower case, with its dot.
fn extension(file_name: &str) -> String {
    split_name(file_name).1.to_ascii_lowercase()
}

/// What each file at the top of Downloads is, most certain first: a second copy, an installer of
/// something installed, an archive already unpacked, an old installer, a large old file. Each file
/// gets one kind; [`pick`] then applies the sizes and ages.
///
/// `folders` are the names of the folders beside the files, for archives already unpacked;
/// `installed` the names of the installed programs, as the Apps page lists them.
pub fn from_downloads(files: &[DownloadFile], folders: &[String], installed: &[String]) -> Vec<LookCandidate> {
    let by_name: HashMap<_, _> = files.iter().map(|f| (f.name.to_lowercase(), f)).collect();
    let folders: HashSet<_> = folders.iter().map(|f| f.to_lowercase()).collect();
    let programs: Vec<_> =
        installed.iter().map(|name| (squash(name), name.as_str())).filter(|(s, _)| s.chars().count() >= 3).collect();

    let look = |f: &DownloadFile| {
        let stem = split_name(&f.name).0;
        let original =
            original_of(&f.name).and_then(|name| by_name.get(&name.to_lowercase())).filter(|o| o.bytes == f.bytes);
        let program = || installed_program(f, &programs);
        let (kind, about) = if let Some(original) = original {
            (LookKind::Duplicate, Some(original.name.as_str()))
        } else if is_installer(&f.name) {
            program().map_or((LookKind::Installer, None), |name| (LookKind::Installed, Some(name)))
        } else if is_archive(&f.name) && folders.contains(&stem.to_lowercase()) {
            (LookKind::Unpacked, Some(stem))
        } else {
            (LookKind::LargeDownload, None)
        };
        LookCandidate {
            kind,
            name: f.name.clone(),
            path: f.path.clone(),
            bytes: f.bytes,
            last_used_utc: Some(f.added_utc),
            id: None,
            about: about.map(str::to_string),
        }
    };
    files.iter().map(look).collect()
}

/// "setup.exe" for "setup (1).exe" or "setup (12).exe"; `None` for a name that is not a numbered copy.
fn original_of(file_name: &str) -> Option<String> {
    let (stem, extension) = split_name(file_name);
    let uncounted = |name: &str| {
        let (original, number) = name.strip_suffix(')')?.rsplit_once(" (")?;
        let counts = (1..=3).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
        (counts && !original.is_empty()).then(|| original.to_string())
    };
    match extension {
        "" | "." => uncounted(file_name),
        _ => uncounted(stem).map(|original| original + extension).or_else(|| uncounted(file_name)),
    }
}

/// Words that name no program in particular, so a file name starting with one says nothing.
const GENERIC: [&str; 22] = [
    "setup",
    "install",
    "installer",
    "update",
    "updater",
    "client",
    "windows",
    "win",
    "win32",
    "win64",
    "x64",
    "x86",
    "microsoft",
    "google",
    "download",
    "file",
    "app",
    "application",
    "driver",
    "drivers",
    "the",
    "new",
];

/// The installed program this installer installs, by the product name in its version information
/// when it has one, otherwise by the first word of its file name. `programs` are pairs of the
/// squashed name and the name.
fn installed_program<'a>(file: &DownloadFile, programs: &[(String, &'a str)]) -> Option<&'a str> {
    let product = file.product.as_deref().map(|p| {
        let words = p.split(' ').filter(|w| !GENERIC.contains(&w.to_lowercase().as_str()));
        squash(&words.collect::<String>())
    });
    let keys = product.filter(|p| p.chars().count() >= 4).into_iter().chain(first_word(&file.name));
    keys.into_iter().find_map(|key| {
        let same = |name: &str| name.contains(&key) || (name.chars().count() >= 6 && key.contains(name));
        programs.iter().find(|(squashed, _)| same(squashed)).map(|(_, name)| *name)
    })
}

/// "lazarus" from "lazarus-2.2.2-fpc-3.2.2-win64.exe"; `None` when the first word is short or says
/// nothing.
fn first_word(file_name: &str) -> Option<String> {
    let stem = split_name(file_name).0;
    let end = stem.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(stem.len());
    let word = stem[..end].to_ascii_lowercase();
    (word.len() >= 4 && !word.starts_with(|c: char| c.is_ascii_digit()) && !GENERIC.contains(&word.as_str()))
        .then_some(word)
}

/// Lower case, letters and digits only: "Visual Studio Code" and "visualstudiocode" are the same name.
fn squash(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[cfg(test)]
mod tests;
