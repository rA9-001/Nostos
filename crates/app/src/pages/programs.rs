//! What the views beside the list of programs share: their way to the machine, running winget for
//! several programs, why one did not work, and a program's picture.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use nostos_apps::apps::app_icons;
use nostos_apps::apps::disk_scan::{self, DiskTree};
use nostos_apps::apps::installed_apps::InstalledApp;
use nostos_apps::apps::reinstall_guard::{self, SetAside};
use nostos_apps::apps::storage_map::{self, StoragePlace};
use nostos_apps::apps::windows_apps::{self, NameSet};
use nostos_apps::apps::winget::{self, AppUpdate, AppUpdateOutcome, AppUpdateResult};
use nostos_apps::apps::{installed_version, recycle_bin, store_icons, winget_batch};
use nostos_checks::system_check::system_facts::DriveFacts;
use nostos_checks::system_check::worth_a_look::LookCandidate;
use nostos_core::ipc::OptimizerClient;
use nostos_core::journal::{JsonlJournal, app_update_journal};
use nostos_core::log::Log;
use nostos_core::{Cancel, Error, Result, Timestamp, paths};
use nostos_games::worth_a_look_probe;
use nostos_machine::system_check::storage;
use nostos_sys::process;

use crate::app::App;
use crate::kit::*;

/// Words made again every time they are shown, so they follow the language.
pub type Words = Box<dyn Fn() -> String>;

// ----------------------------------------------------------------- the machine

/// Everything these views ask of the machine or do to it. Doing nothing is the default, so a test
/// that forgets one of these cannot touch the PC it runs on.
#[allow(unused_variables)]
pub trait Machine: Send + Sync {
    fn is_elevated(&self) -> bool {
        false
    }
    fn record(&self, entry: &Entry) {}

    // winget
    fn has_winget(&self) -> bool {
        false
    }
    fn updates(&self) -> Result<Vec<AppUpdate>> {
        Ok(Vec::new())
    }
    fn installed_ids(&self) -> Result<NameSet> {
        Ok(NameSet::default())
    }
    fn search(&self, query: &str) -> Result<Vec<(String, String)>> {
        Ok(Vec::new())
    }
    fn for_everyone(&self, id: &str) -> Result<bool> {
        Ok(false)
    }
    /// One program, in the way the request's prefix says.
    fn update(&self, request: &str) -> Result<AppUpdateResult> {
        Err(Error::unavailable("nothing to ask"))
    }
    /// Several, in a process with the other kind of rights. False when that was declined.
    fn update_apart(
        &self,
        requests: &[String],
        started: &dyn Fn(&str),
        finished: &dyn Fn(AppUpdateResult),
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        Ok(false)
    }

    // Updates not to be offered again, and reinstalling.
    fn refused(&self) -> Vec<String> {
        Vec::new()
    }
    fn remember_refused(&self, keys: &[String]) {}
    fn files_at_least(&self, app: &InstalledApp, version: &str) -> Option<String> {
        None
    }
    fn data_folders(&self, app: &InstalledApp) -> Vec<String> {
        Vec::new()
    }
    fn close(&self, app: &InstalledApp) {}
    fn set_aside(&self, folders: &[String]) -> Result<Vec<SetAside>> {
        Ok(Vec::new())
    }
    /// Returns what could not be put back.
    fn put_back(&self, moved: &[SetAside]) -> Vec<SetAside> {
        Vec::new()
    }
    fn recover(&self) -> Vec<String> {
        Vec::new()
    }

    // Windows' own apps
    fn windows_apps(&self) -> NameSet {
        NameSet::default()
    }
    /// Why it could not be removed, or `None` when it went.
    fn remove_windows_app(&self, package: &str) -> Option<String> {
        Some(String::new())
    }
    fn logo(&self, package: &str) -> Option<Image> {
        None
    }
    fn store_logos(&self, ids: &[String]) -> HashMap<String, Image> {
        HashMap::new()
    }

    // storage
    fn drives(&self) -> Vec<DriveFacts> {
        Vec::new()
    }
    fn places(&self) -> Vec<StoragePlace> {
        Vec::new()
    }
    fn scan(&self, drive: &DriveFacts, found: &(dyn Fn(i64) + Sync), cancel: &Cancel) -> Result<DiskTree> {
        Err(Error::cancelled())
    }
    fn worth_a_look(&self) -> Vec<LookCandidate> {
        Vec::new()
    }
    fn recycle(&self, path: &str) -> bool {
        false
    }
    /// `gone` is told the bytes as they go. True when the bin is empty afterwards.
    fn empty_bin(&self, root: &str, gone: &(dyn Fn(i64) + Sync)) -> bool {
        false
    }

    // Leading elsewhere
    /// Explorer, with this file or folder selected.
    fn reveal(&self, path: &str) {}
    fn open(&self, target: &str, arguments: &str) {}
}

/// A line for History.
pub struct Entry<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub error: Option<String>,
    pub origin: &'static str,
}

struct Live;

impl Live {
    fn refused_file() -> std::path::PathBuf {
        paths::root().join("app-updates-refused.txt")
    }
}

impl Machine for Live {
    fn is_elevated(&self) -> bool {
        process::is_elevated()
    }
    fn record(&self, e: &Entry) {
        let journal = JsonlJournal::new(paths::journal_path(), Log::default());
        let error = e.error.as_deref();
        // History not being written is no reason to stop.
        let _ = app_update_journal::record(&journal, e.id, e.name, e.version, error.is_none(), error, e.origin);
    }

    fn has_winget(&self) -> bool {
        winget::is_available()
    }
    fn updates(&self) -> Result<Vec<AppUpdate>> {
        winget::list(&Cancel::new())
    }
    fn installed_ids(&self) -> Result<NameSet> {
        winget::installed_ids(&Cancel::new())
    }
    fn search(&self, query: &str) -> Result<Vec<(String, String)>> {
        winget::search(query, &Cancel::new())
    }
    fn for_everyone(&self, id: &str) -> Result<bool> {
        winget::for_everyone(id, &Cancel::new())
    }
    fn update(&self, request: &str) -> Result<AppUpdateResult> {
        winget::update(request, &Cancel::new())
    }
    fn update_apart(
        &self,
        requests: &[String],
        started: &dyn Fn(&str),
        finished: &dyn Fn(AppUpdateResult),
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        winget_batch::run_apart(requests, started, finished, stop)
    }

    fn refused(&self) -> Vec<String> {
        let text = std::fs::read_to_string(Self::refused_file()).unwrap_or_default();
        text.lines().filter(|l| !l.is_empty()).map(Into::into).collect()
    }
    fn remember_refused(&self, keys: &[String]) {
        // Not written, they are only offered once more than they need to be.
        let _ = std::fs::write(Self::refused_file(), keys.iter().map(|k| format!("{k}\r\n")).collect::<String>());
    }
    fn files_at_least(&self, app: &InstalledApp, version: &str) -> Option<String> {
        installed_version::at_least(app, version)
    }
    fn data_folders(&self, app: &InstalledApp) -> Vec<String> {
        reinstall_guard::data_folders(app)
    }
    fn close(&self, app: &InstalledApp) {
        reinstall_guard::close(app);
    }
    fn set_aside(&self, folders: &[String]) -> Result<Vec<SetAside>> {
        reinstall_guard::set_aside_all(folders)
    }
    fn put_back(&self, moved: &[SetAside]) -> Vec<SetAside> {
        reinstall_guard::put_back_all(moved)
    }
    fn recover(&self) -> Vec<String> {
        reinstall_guard::recover()
    }

    fn windows_apps(&self) -> NameSet {
        windows_apps::installed_names()
    }
    fn remove_windows_app(&self, package: &str) -> Option<String> {
        windows_apps::remove(package)
    }
    fn logo(&self, package: &str) -> Option<Image> {
        picture(&windows_apps::logo_of(package)?)
    }
    fn store_logos(&self, ids: &[String]) -> HashMap<String, Image> {
        let folder = paths::root().join("store-icons");
        let files = store_icons::fetch(ids, &folder.to_string_lossy(), &Cancel::new());
        files.into_iter().filter_map(|(id, file)| Some((id, picture(&file)?))).collect()
    }

    fn drives(&self) -> Vec<DriveFacts> {
        storage::read_drives()
    }
    fn places(&self) -> Vec<StoragePlace> {
        storage_map::places()
    }
    fn scan(&self, drive: &DriveFacts, found: &(dyn Fn(i64) + Sync), cancel: &Cancel) -> Result<DiskTree> {
        disk_scan::scan(&drive.root, drive.is_hard_disk == Some(false), Some(found), cancel)
    }
    fn worth_a_look(&self) -> Vec<LookCandidate> {
        // Only the service may read when programs last ran. Without it, no program is called unused.
        let client = OptimizerClient::connect(std::time::Duration::from_millis(1500));
        let runs = client.and_then(|c| c.program_runs()).unwrap_or_default();
        let runs: Vec<_> = runs.into_iter().map(|r| (r.exe, r.last_run_utc)).collect();
        worth_a_look_probe::read(Timestamp::now(), &runs)
    }
    fn recycle(&self, path: &str) -> bool {
        recycle_bin::send(path).recycled
    }
    fn empty_bin(&self, root: &str, gone: &(dyn Fn(i64) + Sync)) -> bool {
        recycle_bin::empty(root, gone)
    }

    fn reveal(&self, path: &str) {
        if std::path::Path::new(path).exists() {
            // Quoted around the path only, which cannot contain a quote itself.
            let explorer = nostos_sys::paths::windows().join("explorer.exe");
            self.open(&explorer.to_string_lossy(), &format!("/select,\"{path}\""));
        }
    }
    fn open(&self, target: &str, arguments: &str) {
        // What it leads to may be gone; there is nothing to add to that.
        let _ = process::open_with(target, arguments);
    }
}

/// Twice the size it is drawn at, for screens at 200 %.
fn picture(file: &str) -> Option<Image> {
    let icon = app_icons::read_png(file, 64)?;
    Image::from_pixels(icon.width, icon.height, icon.pixels)
}

struct Nothing;

impl Machine for Nothing {}

#[derive(Default)]
pub struct State {
    /// Stands in for the PC in tests.
    machine: Option<Arc<dyn Machine>>,
}

pub fn machine(app: &App) -> Arc<dyn Machine> {
    match &app.pages.programs.machine {
        Some(m) => m.clone(),
        None if app.live => Arc::new(Live),
        None => Arc::new(Nothing),
    }
}

/// After a change to what is installed.
pub fn changed(app: &mut App, cx: &mut Cx) {
    app.reload_history(cx);
    super::apps::reload(app, cx, false);
}

// ------------------------------------------------------- winget, several at once

/// How far one program is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Progress {
    #[default]
    Waiting,
    Working,
    Done,
    NeedsRestart,
    Failed(Failure),
}

impl Progress {
    pub fn is_done(&self) -> bool {
        matches!(self, Self::Done | Self::NeedsRestart)
    }

    pub fn failure(&self) -> Option<&Failure> {
        if let Self::Failed(f) = self { Some(f) } else { None }
    }

    /// Whether it can be ticked to be run.
    pub fn can_start(&self) -> bool {
        matches!(self, Self::Waiting | Self::Failed(_))
    }
}

/// Why something was not updated, installed or removed. Becomes words when it is shown.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The programs using it, when the installer said which.
    InUse(String),
    /// The installer's own code.
    Installer(String),
    Busy,
    /// Another kind of installer than the installed copy came from.
    Technology,
    /// The new version only installs for every user, and this copy is for one.
    NotApplicable,
    /// The old version is gone and the new one did not install.
    Removed(Box<Failure>),
    Said(String),
    Code(i32),
    Declined,
    Unfinished,
    /// Everybody says it worked, and the version is still this one.
    NoChange(String),
    NotSeen,
    /// This folder of its data could not be set aside.
    FolderInUse(String),
}

impl Failure {
    pub fn of(message: Option<&str>, exit_code: i32) -> Self {
        let message = message.unwrap_or_default();
        match message {
            "" => Self::Code(exit_code),
            "busy" => Self::Busy,
            "technology" => Self::Technology,
            "notapplicable" => Self::NotApplicable,
            m => match m.split_once(':') {
                Some(("in use", who)) => Self::InUse(who.into()),
                Some(("installer", code)) => Self::Installer(code.into()),
                Some(("removed", why)) => Self::Removed(Box::new(Self::of(Some(why), exit_code))),
                _ => Self::Said(m.into()),
            },
        }
    }

    pub fn words(&self) -> String {
        match self {
            Self::InUse(who) if who.is_empty() => t("appupdates.reason.inuse").into(),
            Self::InUse(who) => tf!("appupdates.reason.inuse.named", who),
            Self::Installer(code) => tf!("appupdates.reason.installer", code),
            Self::Busy => t("appupdates.reason.busy").into(),
            Self::Technology => t("appupdates.reason.technology").into(),
            Self::NotApplicable => t("appupdates.reason.notapplicable").into(),
            Self::Removed(why) => tf!("appupdates.reason.removed", why.words()),
            Self::Said(words) if words.is_empty() => t("winapps.failed").into(),
            Self::Said(words) => words.clone(),
            Self::Code(code) => tf!("appupdates.reason.code", format!("0x{code:08X}")),
            Self::Declined => t("appupdates.reason.declined").into(),
            Self::Unfinished => t("appupdates.reason.unfinished").into(),
            Self::NoChange(version) => tf!("appupdates.reason.nochange", version),
            Self::NotSeen => t("install.reason.notseen").into(),
            Self::FolderInUse(folder) => tf!("appupdates.reason.inuse.folder", folder),
        }
    }
}

/// A program for winget.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub id: String,
    pub for_everyone: bool,
}

pub enum Step {
    /// Windows is asking for administrator rights, once for this many.
    Asking(usize),
    Started(String),
    /// With the installer's log, when it left one.
    Finished(String, Progress, Option<String>),
}

/// Runs winget for each program, and returns how each went. Those that need the other kind of
/// rights than this process has go together, in a copy that has them, so Windows asks only once.
/// The rest follow one at a time. Stopping never interrupts an installer, only what comes after.
pub fn run(machine: &dyn Machine, queue: &[Wanted], prefix: &str, stop: &Cancel, step: &dyn Fn(Step)) -> Vec<Progress> {
    let elevated = machine.is_elevated();
    let all = RefCell::new(vec![Progress::Waiting; queue.len()]);
    let set = |id: &str, progress: Progress| {
        if let Some(i) = queue.iter().position(|w| w.id.eq_ignore_ascii_case(id)) {
            all.borrow_mut()[i] = progress;
        }
    };
    let started = |id: &str| {
        set(id, Progress::Working);
        step(Step::Started(id.into()));
    };
    let ended = |id: &str, progress: Progress, log| {
        set(id, progress.clone());
        step(Step::Finished(id.into(), progress, log));
    };
    let finished = |r: AppUpdateResult| {
        let (progress, log) = match r.outcome {
            AppUpdateOutcome::Updated => (Progress::Done, None),
            AppUpdateOutcome::UpdatedNeedsRestart => (Progress::NeedsRestart, None),
            AppUpdateOutcome::Failed => {
                let log = r.log_path.filter(|l| std::path::Path::new(l).is_file());
                (Progress::Failed(Failure::of(r.message.as_deref(), r.exit_code)), log)
            }
        };
        ended(&r.id, progress, log);
    };
    let request = |w: &Wanted| format!("{prefix}{}", w.id);

    let (apart, alone): (Vec<_>, Vec<_>) = queue.iter().partition(|w| w.for_everyone != elevated);
    if !apart.is_empty() && !stop.is_cancelled() {
        if !elevated {
            step(Step::Asking(apart.len()));
        }
        let requests: Vec<_> = apart.iter().map(|w| request(w)).collect();
        let given = machine.update_apart(&requests, &started, &finished, &|| stop.is_cancelled());
        for (i, w) in queue.iter().enumerate().filter(|(_, w)| w.for_everyone != elevated) {
            let reached = all.borrow()[i].clone();
            let failure = match (&given, reached) {
                (_, Progress::Done | Progress::NeedsRestart | Progress::Failed(_)) => continue,
                (Err(e), _) => Failure::Said(e.to_string()),
                (Ok(false), _) => Failure::Declined,
                (Ok(true), Progress::Working) => Failure::Unfinished,
                // Stopped before its turn.
                (Ok(true), Progress::Waiting) => continue,
            };
            ended(&w.id, Progress::Failed(failure), None);
        }
    }
    for w in alone {
        if stop.is_cancelled() {
            break;
        }
        started(&w.id);
        match machine.update(&request(w)) {
            Ok(result) => finished(AppUpdateResult { id: w.id.clone(), ..result }),
            Err(e) => ended(&w.id, Progress::Failed(Failure::Said(e.to_string())), None),
        }
    }
    all.into_inner()
}

// ----------------------------------------------------------------- the pieces

/// A program's icon, or the first letter of its name where it has none.
pub fn tile<'a>(icon: Option<&Image>, name: &str, size: f32, letter: f32) -> El<'a> {
    let tile = row().w(size).h(size).justify(Align::Center);
    match icon {
        Some(icon) => tile.child(image(icon, size, size)),
        None => {
            let first = name.chars().next().map_or("?".into(), |c| c.to_uppercase().to_string());
            let first = text(first).semibold().color(ACCENT_BRIGHT);
            let square = row().w(letter).h(letter).radius(letter / 4.0).bg(ACCENT_TINT);
            tile.child(square.justify(Align::Center).child(first))
        }
    }
}

/// A banner with nothing but words, above a list.
pub fn note<'a>(tone: Tone, words: impl Into<std::borrow::Cow<'a, str>>) -> El<'a> {
    banner(tone).margin(0.0, 0.0, 0.0, 0.0).child(muted(words).wrapped().grow())
}

/// A row's own small words, in a colour that says how it is.
pub fn state_text<'a>(words: impl Into<std::borrow::Cow<'a, str>>, color: Color) -> El<'a> {
    text(words).size(FONT_DETAIL).semibold().color(color)
}

pub fn problem<'a>(words: impl Into<std::borrow::Cow<'a, str>>) -> El<'a> {
    text(words).size(FONT_DETAIL).color(DANGER_TEXT).wrapped()
}

#[cfg(test)]
pub mod fake {
    use std::sync::{Mutex, MutexGuard};

    use nostos_apps::apps::disk_scan::DiskNode;

    use super::*;

    /// What the made-up PC answers, and what was asked of it.
    #[derive(Default)]
    pub struct Made {
        pub elevated: bool,
        /// What each look for updates finds, in order; the last one stays.
        pub updates: Vec<Result<Vec<AppUpdate>>>,
        pub installed: Vec<&'static str>,
        /// Ids that show up as installed only after an installer ran.
        pub installs: Vec<&'static str>,
        pub search: Vec<(&'static str, &'static str)>,
        pub everyone: Vec<&'static str>,
        /// How a request ends, by its id. Anything else is updated.
        pub results: HashMap<&'static str, AppUpdateResult>,
        pub declined: bool,
        /// The copy with the other rights is gone after this many.
        pub dies_after: Option<usize>,
        pub refused: Vec<String>,
        pub files: Option<&'static str>,
        pub folders: Vec<&'static str>,
        pub locked: bool,
        pub stuck: bool,
        pub recovered: Vec<&'static str>,
        pub windows_apps: Vec<&'static str>,
        /// Windows apps that will not go.
        pub stubborn: Vec<&'static str>,
        pub drives: Vec<DriveFacts>,
        pub places: Vec<StoragePlace>,
        pub trees: HashMap<&'static str, Arc<DiskNode>>,
        pub looks: Vec<LookCandidate>,
        pub cannot_recycle: Vec<&'static str>,
        pub bin_stays: bool,
        pub calls: Vec<String>,
        pub recorded: Vec<String>,
    }

    #[derive(Clone, Default)]
    pub struct Fake(Arc<Mutex<Made>>);

    impl Fake {
        pub fn made(&self) -> MutexGuard<'_, Made> {
            self.0.lock().unwrap()
        }

        pub fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.made().calls)
        }
    }

    impl App {
        pub fn on_machine(made: Made) -> (Self, Cx, Fake) {
            let mut app = Self::for_test();
            let fake = Fake(Arc::new(Mutex::new(made)));
            app.pages.programs.machine = Some(Arc::new(fake.clone()));
            (app, Cx::default(), fake)
        }
    }

    pub fn update(name: &str, version: &str, available: &str) -> AppUpdate {
        AppUpdate {
            name: name.into(),
            id: format!("Maker.{name}"),
            version: version.into(),
            available: available.into(),
            ..Default::default()
        }
    }

    pub fn failed(id: &str, message: &str) -> AppUpdateResult {
        AppUpdateResult { message: Some(message.into()), ..AppUpdateResult::new(id, AppUpdateOutcome::Failed, 5) }
    }

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    impl Fake {
        fn end(&self, id: &str) -> AppUpdateResult {
            let mut m = self.made();
            let done = AppUpdateResult::new(id, AppUpdateOutcome::Updated, 0);
            let result = m.results.get(id).cloned().unwrap_or(done);
            if let Some(at) = m.installs.iter().position(|i| *i == id) {
                let id = m.installs.remove(at);
                m.installed.push(id);
            }
            result
        }
    }

    impl Machine for Fake {
        fn is_elevated(&self) -> bool {
            self.made().elevated
        }
        fn record(&self, e: &Entry) {
            let error = e.error.as_deref().map(|e| format!(" - {e}")).unwrap_or_default();
            let line = format!("{} {} {} {}{error}", e.origin, e.id, e.name, e.version);
            self.made().recorded.push(line);
        }
        fn has_winget(&self) -> bool {
            true
        }
        fn updates(&self) -> Result<Vec<AppUpdate>> {
            let mut m = self.made();
            m.calls.push("list".into());
            if m.updates.len() > 1 { m.updates.remove(0) } else { m.updates.first().cloned().unwrap_or(Ok(vec![])) }
        }
        fn installed_ids(&self) -> Result<NameSet> {
            Ok(self.made().installed.iter().collect())
        }
        fn search(&self, query: &str) -> Result<Vec<(String, String)>> {
            let mut m = self.made();
            m.calls.push(format!("search {query}"));
            Ok(m.search.iter().map(|(name, id)| (name.to_string(), id.to_string())).collect())
        }
        fn for_everyone(&self, id: &str) -> Result<bool> {
            Ok(self.made().everyone.contains(&id))
        }
        fn update(&self, request: &str) -> Result<AppUpdateResult> {
            self.made().calls.push(request.into());
            Ok(self.end(winget::id_of(request)))
        }
        fn update_apart(
            &self,
            requests: &[String],
            started: &dyn Fn(&str),
            finished: &dyn Fn(AppUpdateResult),
            stop: &dyn Fn() -> bool,
        ) -> Result<bool> {
            self.made().calls.push(format!("apart {}", requests.join(" ")));
            if self.made().declined {
                return Ok(false);
            }
            for (i, request) in requests.iter().enumerate() {
                if stop() {
                    break;
                }
                let id = winget::id_of(request);
                started(id);
                if self.made().dies_after == Some(i) {
                    break;
                }
                finished(self.end(id));
            }
            Ok(true)
        }
        fn refused(&self) -> Vec<String> {
            self.made().refused.clone()
        }
        fn remember_refused(&self, keys: &[String]) {
            self.made().refused = keys.to_vec();
        }
        fn files_at_least(&self, _: &InstalledApp, _: &str) -> Option<String> {
            self.made().files.map(Into::into)
        }
        fn data_folders(&self, _: &InstalledApp) -> Vec<String> {
            list(&self.made().folders)
        }
        fn close(&self, app: &InstalledApp) {
            self.made().calls.push(format!("close {}", app.name));
        }
        fn set_aside(&self, folders: &[String]) -> Result<Vec<SetAside>> {
            let mut m = self.made();
            m.calls.push(format!("aside {}", folders.join(" ")));
            if m.locked {
                return Err(Error::access(folders[0].clone()));
            }
            Ok(folders.iter().map(|f| SetAside { original: f.clone(), saved: format!("{f}.saved") }).collect())
        }
        fn put_back(&self, moved: &[SetAside]) -> Vec<SetAside> {
            let mut m = self.made();
            m.calls.push(format!("back {}", moved.len()));
            if m.stuck { moved.to_vec() } else { vec![] }
        }
        fn recover(&self) -> Vec<String> {
            list(&std::mem::take(&mut self.made().recovered))
        }
        fn windows_apps(&self) -> NameSet {
            self.made().windows_apps.iter().collect()
        }
        fn remove_windows_app(&self, package: &str) -> Option<String> {
            let mut m = self.made();
            m.calls.push(format!("remove {package}"));
            if m.stubborn.contains(&package) {
                return Some("Windows said no".into());
            }
            m.windows_apps.retain(|p| *p != package);
            None
        }
        fn logo(&self, package: &str) -> Option<Image> {
            self.made().calls.push(format!("logo {package}"));
            Image::from_pixels(1, 1, vec![0; 4])
        }
        fn store_logos(&self, ids: &[String]) -> HashMap<String, Image> {
            self.made().calls.push(format!("store logos {}", ids.len()));
            HashMap::new()
        }
        fn drives(&self) -> Vec<DriveFacts> {
            self.made().calls.push("drives".into());
            self.made().drives.clone()
        }
        fn places(&self) -> Vec<StoragePlace> {
            self.made().places.clone()
        }
        fn scan(&self, drive: &DriveFacts, found: &(dyn Fn(i64) + Sync), cancel: &Cancel) -> Result<DiskTree> {
            cancel.check()?;
            let top = self.made().trees.get(drive.root.as_str()).cloned();
            let top = top.ok_or_else(|| Error::not_found("no such drive"))?;
            found(top.bytes);
            Ok(DiskTree { root: drive.root.clone(), top })
        }
        fn worth_a_look(&self) -> Vec<LookCandidate> {
            self.made().looks.clone()
        }
        fn recycle(&self, path: &str) -> bool {
            let mut m = self.made();
            m.calls.push(format!("recycle {path}"));
            !m.cannot_recycle.contains(&path)
        }
        fn empty_bin(&self, root: &str, gone: &(dyn Fn(i64) + Sync)) -> bool {
            gone(1 << 30);
            let mut m = self.made();
            m.calls.push(format!("empty {root}"));
            !m.bin_stays
        }
        fn reveal(&self, path: &str) {
            self.made().calls.push(format!("reveal {path}"));
        }
        fn open(&self, target: &str, arguments: &str) {
            self.made().calls.push(format!("open {target} {arguments}").trim_end().into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{Made, failed};
    use super::*;

    fn wanted(ids: &[(&str, bool)]) -> Vec<Wanted> {
        ids.iter().map(|&(id, for_everyone)| Wanted { id: id.into(), for_everyone }).collect()
    }

    /// The steps as short words, and how each program ended.
    fn run_all(made: Made, queue: &[Wanted], stop_after: Option<&str>) -> (Vec<String>, Vec<Progress>) {
        let (app, _, _) = App::on_machine(made);
        let (steps, stop) = (RefCell::new(Vec::new()), Cancel::new());
        let progress = run(&*machine(&app), queue, "", &stop, &|step| {
            steps.borrow_mut().push(match step {
                Step::Asking(n) => format!("ask {n}"),
                Step::Started(id) => format!("start {id}"),
                Step::Finished(id, _, _) => {
                    if stop_after == Some(id.as_str()) {
                        stop.cancel();
                    }
                    format!("end {id}")
                }
            });
        });
        (steps.into_inner(), progress)
    }

    #[test]
    fn those_that_need_other_rights_go_together_and_first() {
        use Progress::Done;
        let queue = wanted(&[("mine", false), ("all1", true), ("all2", true)]);
        let (steps, ended) = run_all(Made::default(), &queue, None);
        assert_eq!(steps, ["ask 2", "start all1", "end all1", "start all2", "end all2", "start mine", "end mine"]);
        assert_eq!(ended, [Done, Done, Done]);

        // Run as administrator it is the other way round, and nobody is asked anything.
        let (steps, _) = run_all(Made { elevated: true, ..Default::default() }, &queue, None);
        assert_eq!(steps[0], "start mine");
        assert_eq!(steps[2], "start all1");
    }

    #[test]
    fn what_never_ran_says_why_or_waits() {
        use Failure::{Busy, Declined, Unfinished};
        use Progress::{Done, Failed, Waiting};
        let queue = wanted(&[("a", true), ("b", true), ("c", false), ("d", false)]);
        let busy = HashMap::from([("c", failed("c", "busy"))]);
        for (made, stop_after, expected) in [
            (
                Made { declined: true, results: busy, ..Default::default() },
                None,
                [Failed(Declined), Failed(Declined), Failed(Busy), Done],
            ),
            (Made { dies_after: Some(1), ..Default::default() }, None, [Done, Failed(Unfinished), Done, Done]),
            (Made { dies_after: Some(0), ..Default::default() }, None, [Failed(Unfinished), Waiting, Done, Done]),
            (Made::default(), Some("a"), [Done, Waiting, Waiting, Waiting]),
            (Made::default(), Some("c"), [Done, Done, Done, Waiting]),
        ] {
            assert_eq!(run_all(made, &queue, stop_after).1, expected);
        }
    }

    #[test]
    fn a_failure_is_told_in_words_a_person_can_use() {
        for (message, exit, expected) in [
            (Some("in use:"), 0, "The program is open. Close it and try again."),
            (
                Some("in use:Steam, steamwebhelper"),
                0,
                "These are using it: Steam, steamwebhelper. Close them and try again.",
            ),
            (Some("busy"), 0, "Another installation is running. Try again when it has finished."),
            (Some("No network"), 0, "No network"),
            (None, -1978335212, "winget stopped with code 0x8A150014."),
            (
                Some("removed:busy"),
                0,
                "The old version was removed, but the new one did not install: Another installation is running. \
                 Try again when it has finished. Press Replace again to retry.",
            ),
        ] {
            assert_eq!(Failure::of(message, exit).words(), expected);
        }
        assert!(Failure::of(Some("installer:1603"), 0).words().contains("1603"));
    }
}
