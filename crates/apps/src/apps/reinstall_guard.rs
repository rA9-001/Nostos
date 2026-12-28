//! Keeps a program's data through removing and installing it again.
//!
//! An uninstaller deletes what it considers its own, and some consider a great deal their own:
//! Docker Desktop's takes the disk image that holds every container and image. So before a
//! reinstall the program is closed and its data folders are moved aside, next to where they were,
//! under a name no uninstaller knows. After the install they are moved back.
//!
//! Moved, not copied: on the same drive a move is a rename, instant and needing no free space,
//! and the data is never in two places to get out of step.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use nostos_core::text::contains_ignore_case;
use nostos_core::{Error, Result, Timestamp};
use nostos_sys::registry::{HKCU, Key};
use nostos_sys::{paths, tool};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};
use windows::core::BOOL;

use super::installed_apps::InstalledApp;
use super::recycle_bin::{self, RecycleResult};
use super::{app_folder, leftovers};
use crate::processes::{self, Running};
use crate::{files, walk};

/// A data folder moved out of the way, and where it belongs.
#[derive(Clone, Debug, PartialEq)]
pub struct SetAside {
    pub original: String,
    pub saved: String,
}

pub const SAVED_MARK: &str = ".nostos-saved-";
const FRESH_MARK: &str = ".nostos-fresh-";

fn profile() -> String {
    files::text(paths::user_profile())
}

fn parents() -> impl Iterator<Item = String> {
    [paths::local_app_data(), paths::roaming_app_data(), paths::local_low()]
        .into_iter()
        .map(files::text)
        .filter(|p| !p.is_empty())
}

/// Names of publishers rather than programs. "Microsoft Visual Studio Code" starts with
/// "Microsoft", and %APPDATA%\Microsoft holds the state of Windows itself; moving it aside for a
/// reinstall would break every other program that keeps data there.
const PUBLISHERS: &[&str] = &[
    "Microsoft",
    "Google",
    "Mozilla",
    "Adobe",
    "Apple",
    "Intel",
    "NVIDIA",
    "AMD",
    "Realtek",
    "Logitech",
    "Razer",
    "Corsair",
    "Steam",
    "Valve",
    "Epic",
    "Oracle",
    "Sun",
    "Packages",
    "Programs",
    "Temp",
    "Windows",
    "JetBrains",
    "Electronic",
    "Ubisoft",
    "Riot",
    "Blizzard",
    "Autodesk",
    "Dell",
    "Lenovo",
    "HP",
    "ASUS",
    "Acer",
    "Samsung",
    "Sony",
    "Canon",
    "Brother",
    "Mullvad",
    "Proton",
];

fn is_publisher(name: &str) -> bool {
    PUBLISHERS.iter().any(|p| p.eq_ignore_ascii_case(name))
}

/// The program's first word, when it names the program and not its publisher.
fn first_word(app: &InstalledApp) -> Option<String> {
    let name = leftovers::clean(&app.name);
    let mut words = name.split(' ').filter(|w| !w.is_empty());
    let first = words.next().filter(|w| w.chars().count() >= 4 && !is_publisher(w))?;
    words.next().map(|_| first.to_string())
}

fn install_folder(app: &InstalledApp) -> Option<String> {
    let location = app.install_location.as_deref().filter(|l| !l.is_empty())?;
    files::full(location).ok().map(|f| files::trimmed(&f).to_string())
}

/// The folders in this account's profile that hold the program's data. Wider than the
/// uninstaller's search on purpose: "Docker Desktop" keeps its data under "Docker" and ".docker".
/// That is safe here and only here, because nothing found is deleted, only moved and put back,
/// and only for a first word that is not a publisher's name.
pub fn data_folders(app: &InstalledApp) -> Vec<String> {
    let names = leftovers::name_variants(&app.name).into_iter().filter(|n| !is_publisher(n)).chain(first_word(app));
    let install = install_folder(app);
    let mut seen = HashSet::new();
    names
        .flat_map(|name| {
            let hidden = format!(".{}", name.to_lowercase().replace(' ', ""));
            parents().map(move |p| files::join(&p, &name)).chain([files::join(&profile(), &hidden)])
        })
        .filter_map(|folder| files::full(&folder).ok())
        .filter(|folder| seen.insert(folder.to_lowercase()) && files::folder_exists(folder))
        // Never the program itself, and never a folder it is installed inside.
        .filter(|f| install.as_ref().is_none_or(|i| !files::within(f, i) && !files::within(i, f)))
        .collect()
}

/// Closes the program: its windows first, then whatever is left of it, and a WSL engine named
/// after it (Docker Desktop's "docker-desktop"), which otherwise holds its disk image open.
/// Returns what was closed, for the reader.
pub fn close(app: &InstalledApp) -> Vec<String> {
    // A registration that names a shared folder must not close every program in it.
    let install = install_folder(app).filter(|folder| !app_folder::is_shared(folder));
    let mut closed = install.map_or_else(Vec::new, |folder| close_programs_in(&folder));

    if let Some(first) = first_word(app) {
        for distro in wsl_distros().into_iter().filter(|d| contains_ignore_case(d, &first)) {
            tool::run("wsl.exe", &["--terminate", &distro], Duration::from_secs(60));
            closed.push(format!("WSL {distro}"));
        }
    }
    let mut seen = HashSet::new();
    closed.retain(|name| seen.insert(name.to_lowercase()));
    closed
}

fn close_programs_in(folder: &str) -> Vec<String> {
    let running: Vec<Running> = processes::list()
        .into_iter()
        .filter(|p| p.id != std::process::id())
        .filter_map(|p| Running::open(p.id))
        .filter(|p| files::below(&p.path, folder))
        .collect();
    if running.is_empty() {
        return Vec::new();
    }
    let until = Instant::now() + if close_windows(&running) { Duration::from_secs(3) } else { Duration::ZERO };
    while Instant::now() < until && running.iter().any(Running::is_running) {
        std::thread::sleep(Duration::from_millis(50));
    }
    // One that would not go holds its folder, and that says so when it is moved.
    running.iter().filter(|p| !p.is_running() || p.end_tree()).map(|p| p.name().to_string()).collect()
}

/// Asks each program's main windows to close, as their own X would. False when there are none, and
/// so nothing to wait for.
fn close_windows(running: &[Running]) -> bool {
    struct Asking {
        ids: Vec<u32>,
        asked: bool,
    }
    unsafe extern "system" fn ask(window: HWND, asking: LPARAM) -> BOOL {
        unsafe {
            let asking = &mut *(asking.0 as *mut Asking);
            let mut id = 0;
            GetWindowThreadProcessId(window, Some(&mut id));
            if asking.ids.contains(&id)
                && !GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.is_invalid())
                && IsWindowVisible(window).as_bool()
                && IsWindowEnabled(window).as_bool()
            {
                asking.asked |= PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok();
            }
        }
        true.into()
    }
    let mut asking = Asking { ids: running.iter().map(|p| p.id).collect(), asked: false };
    let _ = unsafe { EnumWindows(Some(ask), LPARAM(&raw mut asking as isize)) };
    asking.asked
}

/// The names `wsl --list` would give, from where it reads them, without starting it.
fn wsl_distros() -> Vec<String> {
    let Some(root) = Key::open(HKCU, r"Software\Microsoft\Windows\CurrentVersion\Lxss") else { return Vec::new() };
    root.subkeys().iter().filter_map(|id| root.subkey(id)?.string("DistributionName")).collect()
}

/// Moves each folder aside, next to where it was. If one cannot be moved, everything already
/// moved goes back and the error's message is that folder, so nothing is left half done.
pub fn set_aside_all(folders: &[String]) -> Result<Vec<SetAside>> {
    let now = Timestamp::now().local();
    let stamp =
        format!("{:04}{:02}{:02}-{:02}{:02}{:02}", now.year, now.month, now.day, now.hour, now.minute, now.second);
    let mut moved = Vec::new();
    for folder in folders {
        let saved = format!("{folder}{SAVED_MARK}{stamp}");
        if let Err(e) = files::move_folder(folder, &saved) {
            put_back_all(&moved);
            return Err(Error::new(e.kind, folder.clone()));
        }
        moved.push(SetAside { original: folder.clone(), saved });
    }
    Ok(moved)
}

/// Moves each folder back. One the installer has created meanwhile is moved aside and sent to the
/// Recycle Bin, so the data that was there before wins and nothing is deleted for good. Returns
/// the ones that could not be put back, which stay where they were saved.
pub fn put_back_all(moved: &[SetAside]) -> Vec<SetAside> {
    put_back(moved, &recycle_bin::send)
}

fn put_back(moved: &[SetAside], recycle: &dyn Fn(&str) -> RecycleResult) -> Vec<SetAside> {
    let back = |item: &SetAside| -> Result<()> {
        // Its data has to be there before anything makes room for it.
        if !files::folder_exists(&item.saved) {
            return Err(Error::not_found(item.saved.clone()));
        }
        if !files::folder_exists(&item.original) {
            return files::move_folder(&item.saved, &item.original);
        }
        let now = Timestamp::now().local();
        let fresh = format!("{}{FRESH_MARK}{:02}{:02}{:02}", item.original, now.hour, now.minute, now.second);
        files::move_folder(&item.original, &fresh)?;
        if let Err(e) = files::move_folder(&item.saved, &item.original) {
            let _ = files::move_folder(&fresh, &item.original);
            return Err(e);
        }
        recycle(&fresh);
        Ok(())
    };
    moved.iter().filter(|item| back(item).is_err()).cloned().collect()
}

/// Data set aside by a reinstall that never finished, a crash or a power cut in the middle, put
/// back wherever its place is still free. Called before a check, so it heals itself.
pub fn recover() -> Vec<String> {
    parents().chain([profile()]).flat_map(|parent| recover_in(&parent)).collect()
}

fn recover_in(parent: &str) -> Vec<String> {
    let mut recovered = Vec::new();
    for folder in walk::subfolders(parent) {
        let Some(at) = folder.rfind(SAVED_MARK).filter(|&at| at > parent.len() + 1) else { continue };
        let original = &folder[..at];
        // One that will not move is left where it is; the next check tries again.
        if !files::folder_exists(original) && files::move_folder(&folder, original).is_ok() {
            recovered.push(original.to_string());
        }
    }
    recovered
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;

    use super::*;
    use crate::apps::installed_apps::AppSource;
    use crate::testing::Folder;

    fn app(name: &str, location: Option<String>) -> InstalledApp {
        InstalledApp {
            id: "user:x".into(),
            name: name.into(),
            source: AppSource::User,
            install_location: location,
            ..Default::default()
        }
    }

    #[test]
    fn data_is_moved_aside_and_comes_back_over_what_an_installer_made_meanwhile() {
        let root = Folder::new();
        root.file(r"Docker\data.vhdx", 6);
        let docker = root.path("Docker");
        let moved = set_aside_all(std::slice::from_ref(&docker)).unwrap();
        assert!(!files::folder_exists(&docker) && files::folder_exists(&moved[0].saved));

        // The installer creates a fresh, empty one in its place.
        root.file(r"Docker\fresh.txt", 1);
        let recycled = RefCell::new(Vec::new());
        let failed = put_back(&moved, &|path| {
            recycled.borrow_mut().push(path.to_string());
            RecycleResult { path: path.into(), recycled: true, message: String::new() }
        });

        assert_eq!(failed, []);
        assert!(files::file_exists(&root.path(r"Docker\data.vhdx")));
        assert!(!files::file_exists(&root.path(r"Docker\fresh.txt")) && !files::folder_exists(&moved[0].saved));
        let recycled = recycled.take();
        assert_eq!(recycled.len(), 1);
        assert!(files::file_exists(&files::join(&recycled[0], "fresh.txt")));

        // What was put back once is not there to put back again, and stays as it is.
        assert_eq!(put_back(&moved, &|_| unreachable!()), moved);
        assert!(files::file_exists(&root.path(r"Docker\data.vhdx")));
    }

    #[test]
    fn a_folder_that_cannot_be_moved_puts_back_those_that_were() {
        let root = Folder::new();
        root.file(r"First\data.vhdx", 5);
        let held = root.file(r"Held\data.vhdx", 5);
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(held).unwrap();

        let error = set_aside_all(&[root.path("First"), root.path("Held")]).unwrap_err();
        assert_eq!(error.message, root.path("Held"));
        assert!(files::file_exists(&root.path(r"First\data.vhdx")));
        assert!(!walk::subfolders(root.root()).iter().any(|f| f.contains(SAVED_MARK)));
        drop(open);
    }

    #[test]
    fn data_left_aside_by_a_crash_comes_back_where_its_place_is_free() {
        let root = Folder::new();
        root.file(&format!(r"Docker{SAVED_MARK}20260101-120000\data.vhdx"), 5);
        root.file(&format!(r"Taken{SAVED_MARK}20260101-120000\old.txt"), 5);
        root.file(r"Taken\new.txt", 5);
        root.folder(&format!("{SAVED_MARK}20260101-120000"));

        assert_eq!(recover_in(root.root()), [root.path("Docker")]);
        assert!(files::file_exists(&root.path(r"Docker\data.vhdx")));
        assert!(files::file_exists(&root.path(&format!(r"Taken{SAVED_MARK}20260101-120000\old.txt"))));
    }

    #[test]
    fn a_programs_own_folder_is_never_counted_as_its_data() {
        let location = files::text(paths::local_app_data().join("Zqxv Guard Test Program"));
        assert_eq!(data_folders(&app("Zqxv Guard Test Program 1.0", Some(location))), Vec::<String>::new());
    }

    /// %APPDATA%\Microsoft exists on every PC and holds Windows' own state.
    #[test]
    fn a_publishers_folder_is_never_moved_aside_for_one_of_its_programs() {
        let roaming = files::text(paths::roaming_app_data().join("Microsoft"));
        for name in ["Microsoft Visual Studio Code", "Microsoft"] {
            assert!(!data_folders(&app(name, None)).iter().any(|f| files::same(f, &roaming)), "{name}");
        }
        for (name, word) in [
            ("Docker Desktop", Some("Docker")),
            ("Microsoft Visual Studio Code", None),
            ("NVIDIA App", None),
            ("Docker 4.1", None),
            ("Git GUI", None),
        ] {
            assert_eq!(first_word(&app(name, None)).as_deref(), word, "{name}");
        }
    }

    /// Closes only a program this test put in its own folder and started.
    #[test]
    fn a_program_is_closed_with_what_it_started_and_its_neighbours_are_not() {
        let root = Folder::new();
        let system = paths::system32();
        let program = root.file(r"Program\waiter.exe", 0);
        let neighbour = root.file(r"Program2\waiter.exe", 0);
        for copy in [&program, &neighbour] {
            std::fs::copy(system.join("ping.exe"), copy).unwrap();
        }
        let start = |exe: &str| {
            std::process::Command::new(exe)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(std::process::Stdio::null())
                .creation_flags(0x0800_0000)
                .spawn()
                .unwrap()
        };
        let (mut closed, mut kept) = (start(&program), start(&neighbour));

        let names = close_programs_in(&root.path("Program"));
        let still_running = kept.try_wait().unwrap().is_none();
        kept.kill().unwrap();
        kept.wait().unwrap();
        assert_eq!(names, ["waiter"]);
        assert!(closed.wait().is_ok() && still_running);
        assert!(close_programs_in(&root.path("Program")).is_empty());
    }
}
