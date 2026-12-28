//! Takes Nostos back off the machine: the service, the data folder, the per-user cache. Whatever
//! it wrote outside its own folder, so that deleting that folder leaves no trace.
//!
//! It does not revert tweaks: that happens first, through the ordinary revert, and belongs in the
//! journal that is deleted here. It does not touch restore points: Windows made those, and they
//! protect everything else on the PC as well.

use std::path::{Path, PathBuf};

use nostos_core::{localization, paths};
use nostos_sys::process;

use crate::service_control::service_installer;

/// What removing this copy would touch on this machine.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovalTargets {
    pub service_installed: bool,
    /// Journal, logs, profiles and settings.
    pub data_root: PathBuf,
    /// True when `data_root` is inside the app's own folder.
    pub is_portable: bool,
    /// A portable copy on a PC that also has an installed one. The service, the watcher and the
    /// per-user folder are that one's, so they are neither named here nor touched.
    pub beside_installed: bool,
    /// The per-user folder, when there is one.
    pub local_state: Option<PathBuf>,
    pub install_directory: PathBuf,
    pub executable_path: PathBuf,
    /// One executable with no service beside it.
    pub single_file: bool,
    /// The elevated helper, when this copy has one.
    pub helper: Option<PathBuf>,
}

impl RemovalTargets {
    /// What is left for the user to delete. For a one-file copy never the folder it is in: that
    /// is usually Downloads.
    pub fn delete_by_hand(&self) -> Vec<PathBuf> {
        match (self.single_file, self.is_portable) {
            (true, true) => vec![self.executable_path.clone(), self.data_root.clone()],
            (true, false) => vec![self.executable_path.clone()],
            (false, _) => vec![self.install_directory.clone()],
        }
    }

    /// Only the service makes an administrator prompt certain. Files usually go without one, so
    /// that is tried first.
    pub fn needs_elevation(&self) -> bool {
        self.service_installed
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemovalResult {
    /// Nothing this program put on the machine is left outside its own folder.
    pub completed: bool,
    /// What was removed, in order, for the user to read.
    pub done: Vec<String>,
    /// Paths that would not go.
    pub leftovers: Vec<PathBuf>,
    /// What the user still has to delete, and that still exists.
    pub delete_by_hand: Vec<PathBuf>,
    /// Why it stopped short.
    pub problem: Option<String>,
}

/// The steps that belong to crates above this one.
pub struct RemovalSteps<'a> {
    /// Takes the background watcher out of startup and stops it; false when there was none.
    pub remove_watcher: &'a dyn Fn() -> bool,
    /// `delayed_start::undo_all`: how many programs were put back in the ordinary startup list.
    pub undo_delayed_starts: &'a dyn Fn() -> usize,
}

/// The argument the elevated half is started with: `Nostos.Service.exe remove`.
pub const HELPER_VERB: &str = "remove";

const SERVICE_EXE: &str = "Nostos.Service.exe";

/// `helper` is where the caller knows `Nostos.Service.exe` to be; beside this program otherwise.
pub fn inspect(helper: Option<PathBuf>) -> RemovalTargets {
    let executable_path = nostos_sys::paths::current_exe();
    let install_directory = nostos_sys::paths::current_dir_of_exe();
    let beside = install_directory.join(SERVICE_EXE);
    // The updater tells the two shapes of installation apart the same way.
    let single_file = !beside.is_file();
    let is_portable = paths::is_portable();
    let service_installed = service_installer::is_installed();
    let beside_installed = is_portable && (service_installed || paths::default_root().is_dir());
    RemovalTargets {
        service_installed: service_installed && !beside_installed,
        data_root: paths::root().to_path_buf(),
        is_portable,
        beside_installed,
        local_state: Some(paths::local_state_root()).filter(|p| p.is_dir() && !beside_installed),
        install_directory,
        executable_path,
        single_file,
        helper: Some(helper.unwrap_or(beside)).filter(|p| p.is_file()),
    }
}

/// Removes everything outside the app's own folder. Call it after reverting: the journal goes
/// here, and applied tweaks without a journal are changes nobody can prove or undo.
pub fn run(helper: Option<PathBuf>, steps: &RemovalSteps) -> RemovalResult {
    let targets = inspect(helper);
    let mut done = Vec::new();

    // The watcher first: it runs from the data folder and writes there.
    if !targets.beside_installed && (steps.remove_watcher)() {
        done.push(localization::get("removal.step.watcher").into());
    }

    // Programs that start a minute after sign-in are scheduled tasks, which would outlive the
    // record of them.
    let later = (steps.undo_delayed_starts)();
    if later > 0 {
        done.push(localization::format("removal.step.later", &[later.into()]));
    }

    if targets.needs_elevation() {
        if let Err(problem) = run_helper(targets.helper.as_deref()) {
            let delete_by_hand = remaining(&targets);
            return RemovalResult { done, delete_by_hand, problem: Some(problem), ..Default::default() };
        }
        // An open services.msc is enough for Windows to put off removing the registration. The
        // service never runs again either way, but "removed" would not be true yet.
        let step = if service_installer::is_installed() {
            "removal.step.servicestopped"
        } else {
            "removal.step.serviceremoved"
        };
        done.push(localization::get(step).into());
    }

    // Whether something is gone is read off the disk, not from the helper's exit code.
    let mut leftovers = Vec::new();
    delete_tree(&targets.data_root, &mut leftovers);
    // Files the service wrote as LocalSystem do not go without rights, and are worth a prompt.
    if !leftovers.is_empty()
        && !targets.is_portable
        && !targets.needs_elevation()
        && targets.helper.is_some()
        && run_helper(targets.helper.as_deref()).is_ok()
    {
        leftovers.clear();
        delete_tree(&targets.data_root, &mut leftovers);
    }
    if !targets.data_root.is_dir() {
        done.push(deleted(&targets.data_root));
    }

    if let Some(cache) = &targets.local_state
        && cache.is_dir()
    {
        delete_tree(cache, &mut leftovers);
        if !cache.is_dir() {
            done.push(deleted(cache));
        }
    }

    // What is inside the app's own folder goes when the user deletes that, as they are told to.
    leftovers.retain(|path| !is_inside(path, &targets.install_directory));
    RemovalResult {
        completed: leftovers.is_empty(),
        done,
        delete_by_hand: remaining(&targets),
        leftovers,
        problem: None,
    }
}

fn deleted(path: &Path) -> String {
    localization::format("removal.step.deleted", &[path.display().to_string().into()])
}

/// Read off the disk: nobody should be sent looking for a folder that is already gone.
fn remaining(targets: &RemovalTargets) -> Vec<PathBuf> {
    let mut paths = targets.delete_by_hand();
    paths.retain(|p| p.exists());
    paths
}

/// Runs the elevated half and waits for it.
fn run_helper(helper: Option<&Path>) -> Result<(), String> {
    let Some(helper) = helper else {
        return Err(localization::get("removal.problem.servicenothere").into());
    };
    match process::run_elevated(helper, &[HELPER_VERB], true) {
        Ok(0) => Ok(()),
        Ok(code) => Err(localization::format("removal.problem.helperfailed", &[code.into()])),
        // A declined prompt is a decision, not a fault.
        Err(e) if e.code == Some(1223) => Err(localization::get("removal.problem.uacdeclined").into()),
        Err(e) => Err(localization::format("removal.problem.helperrun", &[(&e.message).into()])),
    }
}

/// Deletes a folder with everything in it, and names what would not go instead of failing. Fine
/// when it does not exist.
pub fn delete_tree(root: &Path, leftovers: &mut Vec<PathBuf>) {
    match std::fs::remove_dir_all(root) {
        Ok(()) => return,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !root.exists() => return,
        Err(_) => {}
    }
    // One locked file is enough to stop that, so everything is tried on its own.
    let before = leftovers.len();
    if !delete_each(root, leftovers) && leftovers.len() == before {
        leftovers.push(root.to_path_buf());
    }
}

/// Depth first. True when the folder itself is gone too. Never follows a link out of the tree.
fn delete_each(folder: &Path, leftovers: &mut Vec<PathBuf>) -> bool {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            delete_each(&path, leftovers);
        } else if delete_file(&path).is_err() {
            leftovers.push(path);
        }
    }
    std::fs::remove_dir(folder).is_ok()
}

fn delete_file(path: &Path) -> std::io::Result<()> {
    // The second one is for a link to a folder.
    std::fs::remove_file(path).or_else(|e| std::fs::remove_dir(path).map_err(|_| e))
}

/// Whether a path is inside a folder, decided on whole names: `C:\A-old` is not inside `C:\A`.
pub fn is_inside(path: &Path, directory: &Path) -> bool {
    let full = |p: &Path| std::path::absolute(p).map(|p| p.to_string_lossy().to_lowercase());
    let (Ok(path), Ok(root)) = (full(path), full(directory)) else {
        return false;
    };
    path.strip_prefix(root.trim_end_matches('\\')).is_some_and(|rest| rest.starts_with('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder;

    fn write(folder: &Path, relative: &str) -> PathBuf {
        let path = folder.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x").unwrap();
        path
    }

    #[test]
    fn a_whole_tree_goes_and_reports_nothing_left() {
        let folder = test_folder("tree");
        let root = folder.join("data");
        write(&root, "journal.jsonl");
        write(&root, r"logs\service-20260826.log");
        let read_only = write(&root, r"profiles\balanced.json");
        let mut permissions = std::fs::metadata(&read_only).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&read_only, permissions).unwrap();

        let mut leftovers = Vec::new();
        delete_tree(&root, &mut leftovers);
        assert!(!root.exists());
        delete_tree(&root, &mut leftovers);
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn a_locked_file_is_named_and_everything_else_goes() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = test_folder("locked");
        let journal = write(&folder, "journal.jsonl");
        let locked = write(&folder, r"runtime\renderer.dll");
        write(&folder, r"zz\last.txt");
        let _open = std::fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();

        let mut leftovers = Vec::new();
        delete_tree(&folder, &mut leftovers);
        assert_eq!(leftovers, [locked]);
        assert!(!journal.exists() && !folder.join("zz").exists());
    }

    #[test]
    fn a_link_is_deleted_and_what_it_points_at_is_not() {
        let folder = test_folder("link");
        let kept = write(&folder, r"elsewhere\keep.txt");
        let locked = write(&folder, r"data\locked.txt");
        let link = folder.join(r"data\link");
        // A junction needs no rights, unlike a symbolic link.
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &folder.join("elsewhere")])
            .output()
            .unwrap();
        assert!(made.status.success());
        use std::os::windows::fs::OpenOptionsExt;
        let _open = std::fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();

        let mut leftovers = Vec::new();
        delete_tree(&folder.join("data"), &mut leftovers);
        assert_eq!(leftovers, [locked]);
        assert!(kept.exists() && !link.exists());
    }

    #[test]
    fn a_one_file_copy_never_names_the_folder_it_is_in() {
        let targets = |single_file, is_portable| RemovalTargets {
            service_installed: false,
            data_root: r"C:\Users\Sam\Downloads\data".into(),
            is_portable,
            beside_installed: false,
            local_state: None,
            install_directory: r"C:\Users\Sam\Downloads".into(),
            executable_path: r"C:\Users\Sam\Downloads\Nostos.exe".into(),
            single_file,
            helper: None,
        };
        let (exe, data) = (r"C:\Users\Sam\Downloads\Nostos.exe", r"C:\Users\Sam\Downloads\data");
        assert_eq!(targets(true, true).delete_by_hand(), [Path::new(exe), Path::new(data)]);
        assert_eq!(targets(true, false).delete_by_hand(), [Path::new(exe)]);
        assert_eq!(targets(false, false).delete_by_hand(), [Path::new(r"C:\Users\Sam\Downloads")]);
    }

    #[test]
    fn inside_a_folder_is_decided_on_whole_names() {
        for (path, directory, inside) in [
            (r"C:\Games\Nostos\data\runtime\x.dll", r"C:\Games\Nostos", true),
            (r"C:\Games\Nostos\Nostos.exe", r"C:\Games\Nostos\", true),
            (r"C:\GAMES\nostos\Nostos.exe", r"C:\Games\Nostos", true),
            (r"C:\ProgramData\Nostos\journal.jsonl", r"C:\Games\Nostos", false),
            (r"C:\Games\Nostos-old\Nostos.exe", r"C:\Games\Nostos", false),
            (r"C:\Games\Nostos\..\x", r"C:\Games\Nostos", false),
        ] {
            assert_eq!(is_inside(Path::new(path), Path::new(directory)), inside, "{path}");
        }
    }
}
