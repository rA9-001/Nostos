//! Installed programs: the list, and the four views beside it.
//!
//! The list itself is quick to read. Pictures and folder sizes are not, and nobody needs them
//! before looking, so both are read once this page is opened and fill in as they come.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use nostos_apps::apps::app_details::{self, AppDetail, EvidenceItem, RemovableItem, RemovableKind};
use nostos_apps::apps::app_folder::{self, AppLocation, FolderOrigin, FolderSize};
use nostos_apps::apps::app_icons;
use nostos_apps::apps::app_removal::{self, RemovalProgress, RemovalReport, RemovalStage};
use nostos_apps::apps::installed_apps::{self, AppSource, InstalledApp};
use nostos_core::text::{contains_ignore_case, strip_prefix_ignore_case};
use nostos_core::{Cancel, Result};
use nostos_sys::com::ComGuard;
use nostos_sys::{paths, process};
use nostos_ui::rgb;

use super::{app_install, app_updates, storage, windows_apps};
use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::change_summary::ChangeSummary;
use crate::kit::*;
use crate::texts::admin;

/// Pictures larger than this are made smaller. A row draws 26, and a screen may be set to 175 %.
const ICON: u32 = 48;

#[derive(Default)]
pub struct State {
    pub showing: Show,
    /// By name.
    rows: Vec<AppRow>,
    /// The rows that match the search, in the order shown.
    shown: Vec<u32>,
    /// What those take up together.
    total: i64,
    search: String,
    by_size: bool,
    /// Whether the list has been read at all.
    known: bool,
    /// The read that is on its way. An earlier one has nothing to say any more.
    reading: Option<u64>,
    reads: u64,
    /// The folders being measured, to stop it.
    measuring: Option<Cancel>,
    measured: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    List,
    Storage,
    Updates,
    Install,
    WindowsApps,
}

/// One installed program.
pub struct AppRow {
    pub app: InstalledApp,
    pub icon: Option<Image>,
    /// Its folder, where one is known.
    pub location: Option<String>,
    /// What the folder holds, once measured.
    pub size: Option<i64>,
    /// How the folder was found.
    origin: Option<FolderOrigin>,
    /// Counting stopped at its limit, so that `size` is the least it can be.
    at_least: bool,
    /// Names the row for good: its id, hashed.
    key: u64,
    picture: Picture,
    /// Remove was pressed once, and the row asks whether it was meant.
    confirming: bool,
    stage: Stage,
    open: bool,
    detail: Option<AppDetail>,
    /// The read of `detail` that is on its way.
    looking: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picture {
    Unread,
    Reading,
    /// Read, and there may still be none.
    Read,
}

/// Where a row has got to while its program is being removed.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Idle,
    Uninstalling,
    Scanning,
    Sweeping(String),
    Removed(Removed),
    Failed(Why),
}

#[derive(Clone, Debug, PartialEq)]
enum Removed {
    Swept {
        folders: i32,
        keys: i32,
        bytes: i64,
        kept: Option<(i32, String)>,
    },
    /// Something was left, and this is why.
    Partly(String),
    /// Only its entry in Windows' list.
    Entry,
}

#[derive(Clone, Debug, PartialEq)]
enum Why {
    NeedsAdmin,
    Said(String),
}

impl State {
    pub fn rows(&self) -> &[AppRow] {
        &self.rows
    }

    pub fn row(&self, id: &str) -> Option<&AppRow> {
        self.rows.iter().find(|r| r.app.id == id)
    }

    /// The program of this name, or the first whose name begins with it or that it begins with.
    pub fn by_name(&self, name: &str) -> Option<&AppRow> {
        let begins = |text: &str, with: &str| !with.is_empty() && strip_prefix_ignore_case(text, with).is_some();
        let exact = self.rows.iter().find(|r| r.app.name.eq_ignore_ascii_case(name));
        exact.or_else(|| self.rows.iter().find(|r| begins(&r.app.name, name) || begins(name, &r.app.name)))
    }

    /// Whether every folder has been measured.
    pub fn are_measured(&self) -> bool {
        self.measured
    }

    fn row_mut(&mut self, key: u64) -> Option<&mut AppRow> {
        self.rows.iter_mut().find(|r| r.key == key)
    }

    fn next_read(&mut self) -> u64 {
        self.reads += 1;
        self.reads
    }

    fn arrange(&mut self) {
        let fits = |r: &AppRow| matches(r, &self.search);
        self.shown = (0u32..).zip(&self.rows).filter(|(_, r)| fits(r)).map(|(i, _)| i).collect();
        if self.by_size {
            // They come by name, which decides among equals.
            self.shown.sort_by_key(|&i| Reverse(self.rows[i as usize].bytes()));
        }
        self.add_up();
    }

    /// Two entries may share a folder, which is then on the disk only once.
    fn add_up(&mut self) {
        let mut seen = HashSet::new();
        let rows = self.shown.iter().map(|&i| &self.rows[i as usize]);
        let once = rows.filter(|r| match (&r.location, r.size) {
            (Some(folder), Some(_)) => seen.insert(folder.to_lowercase()),
            _ => true,
        });
        self.total = once.map(AppRow::bytes).sum();
    }
}

#[cfg(test)]
impl State {
    /// Made-up programs in these folders, for the tests of the views beside the list.
    pub fn with_programs(programs: &[(&str, &str)]) -> Self {
        let row = |&(name, folder): &(&str, &str)| {
            let app = InstalledApp { id: format!("machine:{name}"), name: name.into(), ..Default::default() };
            let place = AppLocation { path: folder.into(), origin: FolderOrigin::Recorded };
            AppRow { size: Some(0), ..AppRow::new(app, Some(place)) }
        };
        Self { rows: programs.iter().map(row).collect(), known: true, measured: true, ..Self::default() }
    }
}

fn matches(row: &AppRow, search: &str) -> bool {
    let found = |text: Option<&str>| text.is_some_and(|text| contains_ignore_case(text, search));
    search.trim().is_empty()
        || found(Some(&row.app.name))
        || found(row.app.publisher.as_deref())
        || found(row.location.as_deref())
}

impl AppRow {
    fn new(app: InstalledApp, place: Option<AppLocation>) -> Self {
        let (location, origin) = place.map(|p| (p.path, p.origin)).unzip();
        Self {
            key: hash(&app.id),
            app,
            icon: None,
            location,
            size: None,
            origin,
            at_least: false,
            picture: Picture::Unread,
            confirming: false,
            stage: Stage::Idle,
            open: false,
            detail: None,
            looking: None,
        }
    }

    /// Takes over what is still true of the row that stood here before the list was read again.
    fn follow(mut self, old: Self) -> Self {
        if old.is_working() {
            self.stage = old.stage;
        }
        if old.app == self.app {
            (self.icon, self.picture) = (old.icon, old.picture);
        }
        if old.location == self.location {
            (self.size, self.at_least) = (old.size, old.at_least);
        }
        Self { confirming: old.confirming, open: old.open, detail: old.detail, looking: old.looking, ..self }
    }

    /// Measured when it can be, and else what the installer claimed.
    pub fn bytes(&self) -> i64 {
        self.size.unwrap_or(self.app.size_bytes).max(0)
    }

    fn is_working(&self) -> bool {
        matches!(self.stage, Stage::Uninstalling | Stage::Scanning | Stage::Sweeping(_))
    }

    /// Whether something can be started from it.
    fn is_ready(&self) -> bool {
        matches!(self.stage, Stage::Idle | Stage::Failed(_))
    }

    /// Letters for a program without a picture: two where the name is two words.
    fn monogram(&self) -> String {
        let words = self.app.name.split([' ', '-', '.', '_']);
        let mut words = words.filter(|w| w.chars().next().is_some_and(char::is_alphanumeric));
        let letters: String = match (words.next(), words.next()) {
            (None, _) => "?".into(),
            (Some(only), None) => only.chars().take(2).collect(),
            (Some(a), Some(b)) => a.chars().take(1).chain(b.chars().take(1)).collect(),
        };
        letters.to_uppercase()
    }

    /// From the name, so that a program has the same colour every time and can be found by it.
    fn tone(&self) -> Tone {
        const TONES: [Tone; 6] = [Tone::Accent, Tone::Accent, Tone::Good, Tone::Warn, Tone::Warn, Tone::Neutral];
        let letters = self.app.name.chars().flat_map(char::to_uppercase);
        let fnv = letters.fold(2_166_136_261u32, |hash, c| (hash ^ c as u32).wrapping_mul(16_777_619));
        TONES[fnv as usize % TONES.len()]
    }

    fn subtitle(&self) -> String {
        let parts = [&self.app.publisher, &self.app.version];
        let parts: Vec<&str> = parts.into_iter().flatten().map(String::as_str).filter(|p| !p.is_empty()).collect();
        parts.join("  ·  ")
    }

    /// Where the size comes from, so that an estimate never passes for a measurement.
    fn size_note(&self, measuring: bool) -> &'static str {
        match self.size {
            Some(_) if self.at_least => t("apps.size.atleast"),
            Some(_) => t("apps.size.ondisk"),
            None if measuring && self.location.is_some() => t("apps.size.measuring"),
            None if self.app.size_bytes > 0 => t("apps.size.estimate"),
            None => "",
        }
    }

    fn location_tip(&self) -> &'static str {
        t(match self.origin {
            Some(FolderOrigin::Recorded) => "apps.location.recorded",
            Some(FolderOrigin::FromIcon) => "apps.location.fromicon",
            Some(FolderOrigin::FromUninstaller) => "apps.location.fromuninstaller",
            None => "apps.location.nonetip",
        })
    }

    fn status(&self) -> Option<String> {
        Some(match &self.stage {
            Stage::Idle => return None,
            Stage::Uninstalling => t("apps.state.uninstalling").into(),
            Stage::Scanning => t("apps.state.scanning").into(),
            Stage::Sweeping(what) => tf!("apps.state.sweeping", what),
            Stage::Failed(Why::NeedsAdmin) => admin::explain().into(),
            Stage::Failed(Why::Said(why)) | Stage::Removed(Removed::Partly(why)) => why.clone(),
            Stage::Removed(Removed::Entry) => t("apps.details.entrygone").into(),
            Stage::Removed(Removed::Swept { folders, keys, bytes, kept }) => {
                let done = match folders + keys {
                    0 => t("apps.removed.clean").into(),
                    _ => tf!("apps.removed.swept", *folders, *keys, size_text(*bytes)),
                };
                match kept {
                    Some((count, such_as)) => tf!("apps.removed.kept", done, *count, such_as),
                    None => done,
                }
            }
        })
    }

    fn advance(&mut self, p: RemovalProgress) {
        match p.stage {
            RemovalStage::Uninstalling => self.stage = Stage::Uninstalling,
            RemovalStage::Scanning => self.stage = Stage::Scanning,
            RemovalStage::Sweeping => self.stage = Stage::Sweeping(p.detail),
            // What the row says next is in the report, which is on its way.
            RemovalStage::Finished => {}
        }
    }
}

// ------------------------------------------------------------------ the list

pub fn opened(app: &mut App, cx: &mut Cx) {
    read_pictures(app, cx);
    measure(app, cx);
}

/// Reads the list again. `announce`: say so in the activity panel.
pub fn reload(app: &mut App, cx: &mut Cx, announce: bool) {
    if !app.live {
        return;
    }
    let task = announce.then(|| app.begin(cx, t("apps.activity.reading"), Begin::reading(Tab::Apps)));
    let state = &mut app.pages.apps;
    let read = state.next_read();
    state.reading = Some(read);
    let list = || {
        let placed = |app| {
            let place = app_folder::locate(&app);
            (app, place)
        };
        installed_apps::list().into_iter().map(placed).collect()
    };
    cx.spawn(list, move |app, cx, found| {
        if app.pages.apps.reading == Some(read) {
            loaded(app, cx, found);
        }
        if let Some(task) = task {
            app.end(cx, task);
        }
    });
}

/// Every program on the PC by name, each with its folder.
pub fn loaded(app: &mut App, cx: &mut Cx, found: Vec<(InstalledApp, Option<AppLocation>)>) {
    let state = &mut app.pages.apps;
    let mut old: HashMap<u64, AppRow> = state.rows.drain(..).map(|r| (r.key, r)).collect();
    let rows = found.into_iter().map(|(app, place)| AppRow::new(app, place));
    state.rows = rows
        .map(|row| match old.remove(&row.key) {
            Some(before) => row.follow(before),
            None => row,
        })
        .collect();
    (state.known, state.reading, state.measured) = (true, None, false);
    if let Some(running) = state.measuring.take() {
        running.cancel();
    }
    state.arrange();
    let open: Vec<u64> = state.rows.iter().filter(|r| r.open).map(|r| r.key).collect();
    for key in open {
        look_into(app, cx, key);
    }
    read_pictures(app, cx);
    measure(app, cx);
    if app.pages.apps.showing == Show::Storage {
        storage::opened(app, cx);
    }
}

fn read_pictures(app: &mut App, cx: &mut Cx) {
    if !app.live || app.tab != Tab::Apps {
        return;
    }
    let unread = app.pages.apps.rows.iter_mut().filter(|r| r.picture == Picture::Unread);
    let wanted: Vec<(u64, InstalledApp)> = unread
        .map(|r| {
            r.picture = Picture::Reading;
            (r.key, r.app.clone())
        })
        .collect();
    if wanted.is_empty() {
        return;
    }
    cx.spawn_progress(
        move |progress| pictures(&wanted, &|some| progress.send(some)),
        |app, _, some: Vec<(u64, Option<Image>)>| {
            for (key, icon) in some {
                if let Some(row) = app.pages.apps.row_mut(key) {
                    (row.icon, row.picture) = (icon, Picture::Read);
                }
            }
        },
        |_, _, ()| {},
    );
}

/// Programs that look the same, such as a dozen runtimes, share one picture. One thread is quick
/// enough, and the shell gives no icon to a second one that asks while it is still starting up.
fn pictures(apps: &[(u64, InstalledApp)], found: &dyn Fn(Vec<(u64, Option<Image>)>)) {
    let _com = ComGuard::sta();
    let mut made = HashMap::new();
    let mut read = |app| {
        let icon = app_icons::read_icon(app, ICON)?;
        let look = hash((icon.width, icon.height, &icon.pixels));
        made.entry(look).or_insert_with(|| Image::from_pixels(icon.width, icon.height, icon.pixels)).clone()
    };
    for some in apps.chunks(16) {
        found(some.iter().map(|(key, app)| (*key, read(app))).collect());
    }
}

/// Adds up the programs' folders, which are walked only once somebody is on this page.
fn measure(app: &mut App, cx: &mut Cx) {
    let state = &mut app.pages.apps;
    if !state.known || state.measured || state.measuring.is_some() || app.tab != Tab::Apps {
        return;
    }
    let mut seen = HashSet::new();
    let folders = state.rows.iter().filter_map(|r| Some((r.location.clone()?, r.app.name.clone())));
    let folders: Vec<_> = folders.filter(|(folder, _)| seen.insert(folder.to_lowercase())).collect();
    if folders.is_empty() || !app.live {
        state.measured = true;
        return;
    }
    let cancel = Cancel::new();
    state.measuring = Some(cancel.clone());
    let task = app.begin(cx, t("apps.activity.measuring"), Begin::reading(Tab::Apps));
    let (stop, stopped, total, mut done) = (cancel.clone(), cancel.clone(), folders.len(), 0);
    cx.spawn_progress(
        move |progress| measure_all(&folders, &cancel, &|folder, name, size| progress.send((folder, name, size))),
        move |app, _, (folder, name, size): (String, String, FolderSize)| {
            if !stop.is_cancelled() {
                measured(app, &folder, size);
                done += 1;
                let step = tf!("apps.activity.measuring.step", done, total, name);
                app.report_progress(task, done, total, Some(step));
            }
        },
        move |app, cx, ()| {
            app.end(cx, task);
            let state = &mut app.pages.apps;
            if !stopped.is_cancelled() {
                (state.measuring, state.measured) = (None, true);
                // Not before: rows that change places again and again cannot be read.
                if state.by_size {
                    state.arrange();
                }
            }
        },
    );
}

fn measure_all(folders: &[(String, String)], cancel: &Cancel, found: &dyn Fn(String, String, FolderSize)) {
    for (folder, name) in folders {
        // A game inside Steam's folder is listed for itself, and is not Steam.
        let inside = folders.iter().map(|(f, _)| f).filter(|f| {
            strip_prefix_ignore_case(f, folder).is_some_and(|below| below.len() > 1 && below.starts_with('\\'))
        });
        let inside: Vec<String> = inside.cloned().collect();
        let Ok(size) = app_folder::measure(folder, cancel, &inside) else { return };
        found(folder.clone(), name.clone(), size);
    }
}

fn measured(app: &mut App, folder: &str, size: FolderSize) {
    let (state, folder) = (&mut app.pages.apps, folder.to_lowercase());
    let there = |r: &&mut AppRow| r.location.as_ref().is_some_and(|l| l.to_lowercase() == folder);
    for row in state.rows.iter_mut().filter(there) {
        (row.size, row.at_least) = (Some(size.bytes), !size.complete);
    }
    state.add_up();
}

/// Goes to one of the views of this page.
pub fn go_to(app: &mut App, cx: &mut Cx, showing: Show) {
    app.pages.apps.showing = showing;
    match showing {
        Show::List => {}
        Show::Storage => storage::opened(app, cx),
        Show::Updates => app_updates::opened(app, cx),
        Show::Install => app_install::opened(app, cx),
        Show::WindowsApps => windows_apps::opened(app, cx),
    }
}

/// Goes to the list and shows this program in it.
pub fn show_app(app: &mut App, cx: &mut Cx, id: &str) {
    if let Some(name) = app.pages.apps.row(id).map(|r| r.app.name.clone()) {
        app.pages.apps.by_size = true;
        search_for(app, cx, name);
    }
    app.open(cx, Tab::Apps);
    go_to(app, cx, Show::List);
}

fn search_for(app: &mut App, cx: &mut Cx, words: String) {
    app.pages.apps.search = words;
    app.pages.apps.arrange();
    cx.scroll_to_top("apps");
}

fn sort(app: &mut App, cx: &mut Cx, by_size: bool) {
    app.pages.apps.by_size = by_size;
    app.pages.apps.arrange();
    cx.scroll_to_top("apps");
}

// ------------------------------------------------------------------- one row

fn open_folder(app: &mut App, cx: &mut Cx, key: u64) {
    let folder = app.pages.apps.row_mut(key).and_then(|r| r.location.clone()).filter(|_| app.live);
    let Some(folder) = folder else { return };
    cx.spawn(
        move || {
            if std::path::Path::new(&folder).is_dir() {
                let explorer = paths::windows().join("explorer.exe");
                // Without Explorer the path is still on the row, to be copied.
                let _ = process::open_with(&explorer.to_string_lossy(), &process::quote(&folder));
            }
        },
        |_, _, ()| {},
    );
}

/// Opens what there is to know about a program, and reads it the first time: looking for
/// leftovers takes a moment, too long to do for every row up front.
fn toggle_details(app: &mut App, cx: &mut Cx, key: u64) {
    let Some(row) = app.pages.apps.row_mut(key) else { return };
    row.open = !row.open;
    if row.open && row.detail.is_none() && row.looking.is_none() {
        look_into(app, cx, key);
    }
}

fn look_into(app: &mut App, cx: &mut Cx, key: u64) {
    let (live, read) = (app.live, app.pages.apps.next_read());
    let Some(row) = app.pages.apps.row_mut(key) else { return };
    row.looking = Some(read);
    let program = row.app.clone();
    cx.spawn(
        move || live.then(|| app_details::for_app(&program, None)),
        move |app, _, detail| {
            if let Some(row) = app.pages.apps.row_mut(key).filter(|r| r.looking == Some(read)) {
                row.looking = None;
                row.detail = detail.or(row.detail.take());
            }
        },
    );
}

/// The first press only asks. An uninstall is not something one stray click should start.
fn press_remove(app: &mut App, cx: &mut Cx, key: u64) {
    match app.pages.apps.row_mut(key) {
        Some(row) if row.confirming => take_away(app, cx, key, false),
        Some(row) => row.confirming = row.is_ready(),
        None => {}
    }
}

/// Uninstalls a program and clears up after it, or with `entry_only` takes one that is gone off
/// the list together with what is left of it.
fn take_away(app: &mut App, cx: &mut Cx, key: u64, entry_only: bool) {
    let Some(backend) = app.backend.clone() else { return };
    let Some(row) = app.pages.apps.row_mut(key).filter(|r| r.is_ready()) else { return };
    row.confirming = false;
    // Known since the panel was read. Trying it anyway would come back with reg.exe's own words,
    // which do not say whose access was denied.
    if entry_only && row.detail.as_ref().is_some_and(AppDetail::forget_needs_admin) {
        row.stage = Stage::Failed(Why::NeedsAdmin);
        return;
    }
    row.stage = if entry_only { Stage::Scanning } else { Stage::Uninstalling };
    let (id, name) = (row.app.id.clone(), row.app.name.clone());
    let task = app.begin(cx, tf!("apps.activity", &name), Begin::default());
    cx.spawn_progress(
        move |progress| {
            let tell = |p| progress.send(p);
            if entry_only { backend.forget_app(&id, &tell) } else { backend.remove_app(&id, &tell) }
        },
        move |app, _, p| {
            if let Some(row) = app.pages.apps.row_mut(key).filter(|r| r.is_working()) {
                row.advance(p);
            }
        },
        move |app, cx, result| {
            taken_away(app, cx, key, name, result);
            app.end(cx, task);
            app.reload_history(cx);
        },
    );
}

fn taken_away(app: &mut App, cx: &mut Cx, key: u64, name: String, result: Result<RemovalReport>) {
    let report = result.unwrap_or_else(|e| RemovalReport { problems: vec![e.to_string()], ..Default::default() });
    let (folders, keys) = (report.folders_recycled, report.keys_removed);
    let stage = match report.problems.into_iter().next() {
        Some(problem) => {
            let why = problem.clone();
            app.report(move || ChangeSummary::new(tf!("apps.failed", &name, &problem), None, true));
            if folders + keys > 0 { Stage::Removed(Removed::Partly(why)) } else { Stage::Failed(Why::Said(why)) }
        }
        None => {
            app.report(move || ChangeSummary::new(tf!("apps.done", &name), None, false));
            let kept = report.left.into_iter().find(|l| l.holds_user_data).filter(|_| report.kept > 0);
            let kept = kept.map(|l| (report.kept, l.path));
            Stage::Removed(Removed::Swept { folders, keys, bytes: report.bytes_reclaimed, kept })
        }
    };
    let Some(row) = app.pages.apps.row_mut(key) else { return };
    row.stage = stage;
    what_is_left(app, cx, key);
}

/// Removes one thing a program owns. Its path goes along with the program, because that pair is
/// what the backend checks: a path that is not on the program's own list is refused.
fn remove_item(app: &mut App, cx: &mut Cx, key: u64, path: String) {
    let read = app.pages.apps.next_read();
    let Some(backend) = app.backend.clone() else { return };
    let Some(row) = app.pages.apps.row_mut(key).filter(|r| r.is_ready() && r.looking.is_none()) else { return };
    let items = row.detail.iter().flat_map(|d| &d.removable);
    let Some(item) = items.into_iter().find(|i| i.path == path) else { return };
    if item.needs_admin {
        row.stage = Stage::Failed(Why::NeedsAdmin);
        return;
    }
    let is_entry = item.is_registration;
    let id = row.app.id.clone();
    row.looking = Some(read);
    cx.spawn(
        move || backend.remove_item(&id, &path),
        move |app, cx, result| {
            let problem = match result {
                Ok(report) => report.problems.into_iter().next(),
                Err(e) => Some(e.to_string()),
            };
            let Some(row) = app.pages.apps.row_mut(key) else { return };
            row.looking = None;
            row.stage = match problem {
                Some(why) => Stage::Failed(Why::Said(why)),
                None if is_entry => Stage::Removed(Removed::Entry),
                None => Stage::Idle,
            };
            if row.stage == Stage::Removed(Removed::Entry) {
                app.reload_history(cx);
            }
            what_is_left(app, cx, key);
        },
    );
}

/// Shows what is there after a removal rather than what it is believed to have done. A row whose
/// program is gone has nothing left to show.
fn what_is_left(app: &mut App, cx: &mut Cx, key: u64) {
    let Some(row) = app.pages.apps.row_mut(key) else { return };
    if !row.is_ready() {
        (row.open, row.detail, row.looking) = (false, None, None);
    } else if row.open {
        look_into(app, cx, key);
    } else {
        (row.detail, row.looking) = (None, None);
    }
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.apps;
    let showing = state.showing;
    // Narrower than elsewhere: five of them have to fit the smallest window.
    let tab = |key, show| {
        sub_tab(t(key), showing == show).min_w(104.0).on_click(move |app: &mut App, cx: &mut Cx| go_to(app, cx, show))
    };
    let tabs = sub_track()
        .child(tab("apps.view.list", Show::List))
        .child(tab("apps.view.storage", Show::Storage))
        .child(tab("apps.view.updates", Show::Updates))
        .child(tab("apps.view.install", Show::Install))
        .child(tab("apps.view.windows", Show::WindowsApps));
    let body = match showing {
        Show::List => programs(app),
        Show::Storage => storage::view(app),
        Show::Updates => app_updates::view(app),
        Show::Install => app_install::view(app),
        Show::WindowsApps => windows_apps::view(app),
    };
    let tabs = row().margin(14.0, 0.0, 14.0, 14.0).child(tabs);
    let page = panel().pad_ltrb(10.0, 14.0, 10.0, 10.0).child(head(state)).child(tabs).child(body.grow());
    // In a low window the list would have no room left between what stands above and below it.
    scroll("apps-page", page.grow().min_h(570.0))
}

fn head(state: &State) -> El<'_> {
    let (shown, all) = (state.shown.len(), state.rows.len());
    let count = match state.total {
        0 => tf!("apps.summary", shown, all),
        bytes => tf!("apps.summary.size", shown, all, size_text(bytes)),
    };
    let words = col()
        .gap(4.0)
        .child(row().gap(10.0).child(title(t("apps.heading"))).when(state.known, || chip(count, Tone::Neutral)))
        .when(state.showing == Show::List, || muted(tf!("apps.blurb", all)).wrapped().line_height(22.0))
        .when(state.showing == Show::List, || {
            faint(t("apps.hint")).wrapped().line_height(20.0).margin(0.0, 2.0, 0.0, 0.0)
        });
    let again = ghost(t("apps.refresh")).enabled(state.reading.is_none()).on_click(|app, cx| {
        // Whoever looks at one of the views beside the list means that one as well.
        match app.pages.apps.showing {
            Show::Storage => storage::reload(app, cx),
            Show::Updates => app_updates::check(app, cx),
            _ => {}
        }
        reload(app, cx, true);
    });
    row().align(Align::Start).gap(20.0).margin(14.0, 2.0, 14.0, 14.0).child(readable(words)).child(again)
}

fn programs(app: &App) -> El<'_> {
    let state = &app.pages.apps;
    let order = row()
        .bg(SURFACE_HOVER)
        .radius(PILL)
        .pad(3.0)
        .gap(2.0)
        .child(mode_tab(t("apps.sort.name"), !state.by_size).on_click(|app, cx| sort(app, cx, false)))
        .child(mode_tab(t("apps.sort.size"), state.by_size).on_click(|app, cx| sort(app, cx, true)));
    let tools = row()
        .gap(10.0)
        .margin(14.0, 0.0, 14.0, 12.0)
        .child(search("apps.search", &state.search, t("apps.search"), search_for).grow())
        .child(order);
    let note = |words| faint(words).wrapped().line_height(20.0);
    let backups = tf!("apps.backups", app_removal::backup_directory().to_string_lossy().as_ref());
    let notes = inset().gap(4.0).margin(14.0, 10.0, 14.0, 4.0);
    let notes = notes.child(note(backups.into())).child(note(std::borrow::Cow::from(t("apps.note.portable"))));
    let program_at = |i: usize| &state.rows[state.shown[i] as usize];
    let body = if state.shown.is_empty() {
        let words = if state.known { t("apps.empty") } else { t("apps.activity.reading") };
        col().child(muted(words).text_align(Align::Center).margin(14.0, 20.0, 14.0, 0.0))
    } else {
        list("apps", state.shown.len(), 82.0, move |i| program_at(i).key, move |i| program(app, program_at(i)))
            .margin(4.0, 0.0, 4.0, 4.0)
    };
    col().child(tools).child(body.grow()).child(notes)
}

fn program<'a>(app: &'a App, r: &'a AppRow) -> El<'a> {
    let key = r.key;
    let small = |words: &'a str| faint(words).size(FONT_LABEL);
    let words = col()
        .gap(2.0)
        .grow()
        .child(text(&r.app.name).semibold())
        .with(Some(r.subtitle()).filter(|s| !s.is_empty()), faint)
        .child(place(r))
        .with(r.status(), |status| {
            muted(status).size(FONT_DETAIL).wrapped().line_height(19.0).margin(0.0, 2.0, 0.0, 0.0)
        });
    let size = col()
        .gap(1.0)
        .align(Align::End)
        .min_w(110.0)
        .child(text(size_text(r.bytes())).size(FONT_LEAD).semibold())
        .child(small(r.size_note(app.pages.apps.measuring.is_some())));
    let source = col()
        .gap(3.0)
        .align(Align::End)
        .min_w(114.0)
        .child(chip(source_text(r.app.source), Tone::Neutral))
        .child(small(t(if r.app.can_remove_silently() { "apps.silent" } else { "apps.asks" })));

    let line = row().gap(14.0).child(picture(r)).child(words).child(size).child(source).child(actions(app, r));
    let p = Paint::default();
    col()
        .paint(p.bg(SURFACE_FLAT))
        .hover(p.bg(rgb(0x1E2537)).border(STROKE_STRONG))
        .radius(CORNER_CARD)
        .pad_xy(12.0, 9.0)
        .margin(0.0, 2.0, 0.0, 2.0)
        .opacity(if matches!(r.stage, Stage::Removed(_)) { 0.45 } else { 1.0 })
        .child(line)
        .when(r.open, || {
            let panel = inset().pad_xy(14.0, 12.0).gap(10.0).margin(44.0, 10.0, 0.0, 4.0);
            panel
                .when(r.looking.is_some(), || muted(t("apps.details.reading")).size(FONT_DETAIL))
                .each(r.detail.iter().flat_map(|d| details(app, r, d, key)))
        })
}

/// A fixed box whether or not there is a picture yet, so that the names stay in one column.
fn picture(r: &AppRow) -> El<'_> {
    let place = stack().w(30.0).h(30.0).align(Align::Center);
    match &r.icon {
        Some(icon) => place.child(image(icon, 26.0, 26.0).align_self(Align::Center)),
        None if r.picture == Picture::Reading => place,
        None => {
            let letters = text(r.monogram()).size(FONT_DETAIL).semibold().color(r.tone().color());
            let tile = row().w(28.0).h(28.0).radius(7.0).bg(r.tone().tint()).justify(Align::Center);
            place.child(tile.align_self(Align::Center).child(letters))
        }
    }
}

/// The folder reads as a line of text, and opens in Explorer when clicked.
fn place(r: &AppRow) -> El<'_> {
    let Some(folder) = &r.location else {
        return faint(t("apps.location.none")).tip(r.location_tip());
    };
    let (p, key) = (Paint::default(), r.key);
    row()
        .gap(6.0)
        .align_self(Align::Start)
        .paint(p.fg(MUTED))
        .hover(p.fg(ACCENT_BRIGHT))
        .radius(4.0)
        .child(icon(icons::FOLDER, 12.0))
        .child(text(folder).size(FONT_DETAIL))
        .tip(format!("{folder}\n{}", r.location_tip()))
        .on_click(move |app, cx| open_folder(app, cx, key))
}

fn source_text(source: AppSource) -> &'static str {
    t(match source {
        AppSource::Machine => "apps.source.machine",
        AppSource::Machine32 => "apps.source.machine32",
        AppSource::User => "apps.source.user",
        AppSource::Store => "apps.source.store",
        AppSource::Scoop => "apps.source.scoop",
        AppSource::Chocolatey => "apps.source.chocolatey",
    })
}

fn actions<'a>(app: &'a App, r: &'a AppRow) -> El<'a> {
    let key = r.key;
    let remove =
        |label| danger(t(label)).enabled(app.backend.is_some()).on_click(move |app, cx| press_remove(app, cx, key));
    let buttons = row().gap(4.0);
    let room = col().min_w(196.0).align(Align::End);
    if r.is_working() {
        room.align(Align::Center).child(ring(18.0))
    } else if !r.is_ready() {
        room
    } else if r.confirming {
        let ask = tf!("apps.remove.confirm", &r.app.name);
        let cancel = button(t("apps.remove.cancel")).on_click(move |app, _| {
            if let Some(row) = app.pages.apps.row_mut(key) {
                row.confirming = false;
            }
        });
        room.gap(6.0)
            .child(text(ask).size(FONT_DETAIL).wrapped().text_align(Align::End).max_w(260.0))
            .child(buttons.child(cancel).child(remove("apps.remove.yes")))
    } else {
        let label = if r.open { "apps.details.hide" } else { "apps.details" };
        let details = button(t(label)).on_click(move |app, cx| toggle_details(app, cx, key));
        room.child(buttons.child(details).child(remove("apps.remove")))
    }
}

// ------------------------------------------------------------------- details

/// Why the row is in the list, what the entry points at, and what is left to take away.
fn details<'a>(app: &App, r: &AppRow, d: &'a AppDetail, key: u64) -> Vec<El<'a>> {
    let head = |key| faint(t(key)).size(FONT_LABEL).semibold();
    let say = |words: String| text(words).size(FONT_DETAIL).wrapped().line_height(20.0);
    let free = app.backend.is_some() && r.is_ready() && r.looking.is_none();

    let why = col().gap(5.0).child(head("apps.details.why")).child(say(why_listed(d)));
    let evidence = col().gap(3.0).each(d.evidence.iter().enumerate().map(|(i, e)| {
        let (note, color) = if e.present { ("apps.details.present", MUTED) } else { ("apps.details.missing", WARNING) };
        let label = t(match e.item {
            EvidenceItem::Registration => "apps.details.item.registration",
            EvidenceItem::InstallFolder => "apps.details.item.installfolder",
            EvidenceItem::Uninstaller => "apps.details.item.uninstaller",
            EvidenceItem::Icon => "apps.details.item.icon",
        });
        row()
            .align(Align::Start)
            .gap(10.0)
            .child(faint(label).w(176.0))
            .child(verbatim(key, i, &e.path).grow())
            .child(text(t(note)).size(FONT_LABEL).color(color))
    }));
    let owns = col()
        .gap(5.0)
        .child(head("apps.details.owns"))
        .child(say(left_over(d)))
        .when(!d.removable.is_empty(), || faint(t("apps.details.pickone")).size(FONT_LABEL));
    let removable = d.removable.iter().enumerate().map(|(i, item)| leftover(item, key, i, free));

    let still_there = d.evidence.iter().any(|e| e.item == EvidenceItem::InstallFolder && e.present);
    let advice = |key| muted(t(key)).size(FONT_DETAIL).wrapped().line_height(20.0);
    let mut parts = vec![why, evidence, owns];
    if !d.removable.is_empty() {
        parts.push(col().gap(4.0).each(removable));
    }
    // Its own uninstaller knows more than a search by name. Not a block: that may be broken.
    if still_there {
        parts.push(advice("apps.details.stillinstalled"));
    }
    if d.can_forget {
        let forget = danger(t("apps.details.forget"))
            .align_self(Align::Start)
            .enabled(free)
            .on_click(move |app, cx| take_away(app, cx, key, true));
        parts.push(
            col()
                .gap(6.0)
                .when(d.forget_needs_admin(), || say(admin::explain().into()).color(WARNING))
                .child(forget)
                .child(faint(t("apps.details.forgetnote")).size(FONT_LABEL).wrapped().line_height(18.0)),
        );
    } else {
        parts.push(advice("apps.details.cannotforget"));
    }
    parts
}

/// A path as the machine has it, to be selected and copied.
fn verbatim<'a>(row: u64, i: usize, path: &'a str) -> El<'a> {
    select_text(&format!("{row}/{i}/{path}"), path).mono().size(FONT_DETAIL)
}

/// As much as the evidence allows: everything there, nothing there, or how much is missing.
fn why_listed(d: &AppDetail) -> String {
    match (d.checked_count(), d.missing_count()) {
        (0, _) => t("apps.details.norecords").into(),
        (_, 0) => t("apps.details.allthere").into(),
        _ if d.nothing_left() => t("apps.details.nothingleft").into(),
        (checked, missing) => tf!("apps.details.somemissing", missing, checked),
    }
}

/// How much is in the list below, or that there is only the entry.
fn left_over(d: &AppDetail) -> String {
    if d.removable.iter().all(|i| i.is_registration) {
        return t("apps.details.nothingondisk").into();
    }
    match d.removable.iter().map(|i| i.size_bytes).sum() {
        0 => tf!("apps.details.total.nosize", d.removable.len()),
        bytes => tf!("apps.details.total", d.removable.len(), size_text(bytes)),
    }
}

fn leftover<'a>(item: &'a RemovableItem, key: u64, i: usize, free: bool) -> El<'a> {
    let kind = t(match item.kind {
        _ if item.is_registration => "apps.details.kind.registration",
        RemovableKind::Folder => "apps.details.kind.folder",
        RemovableKind::RegistryKey => "apps.details.kind.registrykey",
        RemovableKind::File => "apps.details.kind.file",
    });
    let warning = |words| text(words).size(FONT_LABEL).color(WARNING);
    let words = col()
        .gap(1.0)
        .grow()
        .child(verbatim(key, i + 100, &item.path))
        .when(item.needs_admin, || warning(admin::badge()))
        .when(item.holds_user_data, || warning(t("apps.details.userdata")));
    let path = item.path.clone();
    let remove = compact(danger(t("apps.details.removeone")))
        .enabled(free)
        .on_click(move |app, cx| remove_item(app, cx, key, path.clone()));
    row()
        .bg(SURFACE_FLAT)
        .border(STROKE)
        .radius(6.0)
        .pad_xy(9.0, 6.0)
        .gap(10.0)
        .child(faint(kind).w(140.0))
        .child(words)
        .child(faint(size_text(item.size_bytes)))
        .child(remove)
}

#[cfg(test)]
mod tests {
    use nostos_apps::apps::app_details::AppEvidence;
    use nostos_apps::apps::leftovers::{Leftover, LeftoverKind};

    use super::*;
    use crate::testing::FakeBackend;

    const MB: i64 = 1024 * 1024;

    fn program(name: &str) -> InstalledApp {
        InstalledApp {
            id: format!("machine:{name}"),
            name: name.into(),
            publisher: Some("Contoso".into()),
            version: Some("1.2.3".into()),
            ..Default::default()
        }
    }

    fn at(path: &str) -> Option<AppLocation> {
        Some(AppLocation { path: path.into(), origin: FolderOrigin::Recorded })
    }

    /// A row shown with these programs, none of which has a folder.
    fn listing(names: &[&str]) -> (App, Cx, FakeBackend) {
        let (mut app, mut cx, fake) = App::with_tweaks(Vec::new());
        app.tab = Tab::Apps;
        loaded(&mut app, &mut cx, names.iter().map(|n| (program(n), None)).collect());
        (app, cx, fake)
    }

    fn row(app: &App, i: usize) -> &AppRow {
        &app.pages.apps.rows[i]
    }

    fn row_mut(app: &mut App, i: usize) -> &mut AppRow {
        &mut app.pages.apps.rows[i]
    }

    fn key(app: &App, i: usize) -> u64 {
        row(app, i).key
    }

    fn shown(app: &App) -> Vec<&str> {
        let state = &app.pages.apps;
        state.shown.iter().map(|&i| state.rows[i as usize].app.name.as_str()).collect()
    }

    fn item(path: &str, is_registration: bool, needs_admin: bool) -> RemovableItem {
        RemovableItem {
            kind: if is_registration { RemovableKind::RegistryKey } else { RemovableKind::Folder },
            path: path.into(),
            size_bytes: 0,
            holds_user_data: false,
            is_registration,
            needs_admin,
        }
    }

    fn found(present: &[bool], removable: Vec<RemovableItem>) -> AppDetail {
        let evidence = present.iter().map(|&present| AppEvidence {
            item: EvidenceItem::Uninstaller,
            path: "C:\\x\\unins.exe".into(),
            present,
        });
        AppDetail {
            id: String::new(),
            name: String::new(),
            registration: String::new(),
            evidence: evidence.collect(),
            leftovers: Vec::new(),
            removable,
            can_forget: true,
        }
    }

    /// Opens the first row on what was found about it.
    fn open_on(app: &mut App, detail: AppDetail) -> u64 {
        let row = row_mut(app, 0);
        (row.open, row.detail) = (true, Some(detail));
        row.key
    }

    #[test]
    fn a_program_without_a_picture_gets_letters() {
        let letters = |name| AppRow::new(program(name), None).monogram();
        for (name, want) in [
            ("Epic Games Launcher", "EG"),
            ("Discord", "DI"),
            ("Battle.net", "BN"),
            ("7-Zip", "7Z"),
            ("R", "R"),
            ("(x)", "?"),
            ("", "?"),
        ] {
            assert_eq!(letters(name), want, "{name}");
        }
        let tone = |name| AppRow::new(program(name), None).tone();
        assert!(tone("Discord") == tone("DISCORD"));
    }

    #[test]
    fn a_size_says_where_it_comes_from() {
        let mut row = AppRow::new(InstalledApp { size_bytes: 2 * MB, ..program("Widget") }, at("C:\\Widget"));
        assert_eq!((row.bytes(), row.size_note(false)), (2 * MB, t("apps.size.estimate")));
        assert_eq!(row.size_note(true), t("apps.size.measuring"));
        row.size = Some(80 * MB);
        assert_eq!((row.bytes(), row.size_note(true)), (80 * MB, t("apps.size.ondisk")));
        row.at_least = true;
        assert_eq!(row.size_note(false), t("apps.size.atleast"));
        // Neither an estimate nor a folder: nothing is said, and not zero.
        let row = AppRow::new(program("Widget"), None);
        assert_eq!((size_text(row.bytes()).as_str(), row.size_note(true)), ("", ""));
    }

    #[test]
    fn the_search_looks_at_name_publisher_and_folder() {
        let (mut app, mut cx, _) = App::with_tweaks(Vec::new());
        let other = InstalledApp { publisher: Some("Übersoft".into()), ..program("Beta") };
        loaded(&mut app, &mut cx, vec![(program("Alpha"), at("D:\\Spiele\\Alpha")), (other, None)]);
        let mut hits = |words: &str| {
            search_for(&mut app, &mut cx, words.into());
            shown(&app).join(",")
        };
        assert_eq!(hits("ALPH"), "Alpha");
        assert_eq!(hits("übers"), "Beta");
        assert_eq!(hits("spiele"), "Alpha");
        assert_eq!(hits("nothing like it"), "");
        assert_eq!(hits("  "), "Alpha,Beta");
    }

    #[test]
    fn largest_first_and_back() {
        let (mut app, mut cx, _) = App::with_tweaks(Vec::new());
        let sized = |name, size_bytes| (InstalledApp { size_bytes, ..program(name) }, None);
        loaded(&mut app, &mut cx, vec![sized("A", 1), sized("B", 5), sized("C", 1), sized("D", 9)]);
        sort(&mut app, &mut cx, true);
        assert_eq!(shown(&app), ["D", "B", "A", "C"]);
        sort(&mut app, &mut cx, false);
        assert_eq!(shown(&app), ["A", "B", "C", "D"]);
    }

    #[test]
    fn a_folder_two_programs_share_is_counted_once() {
        let (mut app, mut cx, _) = App::with_tweaks(Vec::new());
        let list = vec![
            (program("A"), at("C:\\Shared")),
            (program("B"), at("c:\\shared")),
            (InstalledApp { size_bytes: 5, ..program("C") }, None),
        ];
        loaded(&mut app, &mut cx, list);
        assert_eq!(app.pages.apps.total, 5);
        measured(&mut app, "C:\\Shared", FolderSize { bytes: 100, files: 1, complete: true });
        assert_eq!((row(&app, 0).size, row(&app, 1).size), (Some(100), Some(100)));
        assert_eq!(app.pages.apps.total, 105);
    }

    #[test]
    fn a_size_that_arrives_moves_no_row() {
        let (mut app, mut cx, _) = App::with_tweaks(Vec::new());
        loaded(&mut app, &mut cx, vec![(program("A"), at("C:\\A")), (program("B"), at("C:\\B"))]);
        sort(&mut app, &mut cx, true);
        measured(&mut app, "C:\\B", FolderSize { bytes: 100, files: 1, complete: true });
        assert_eq!(shown(&app), ["A", "B"]);
    }

    #[test]
    fn a_program_inside_another_ones_folder_is_not_part_of_it() {
        let root = std::env::temp_dir().join(format!("nostos-apps-{}", std::process::id()));
        let game = root.join("Steam\\common\\Game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(root.join("Steam\\steam.exe"), [0; 10]).unwrap();
        std::fs::write(game.join("game.exe"), [0; 1000]).unwrap();
        let folder = |path: &std::path::Path| (path.to_string_lossy().into_owned(), String::new());
        let folders = [folder(&root.join("Steam")), folder(&game)];
        let sizes = std::cell::RefCell::new(Vec::new());
        let add = |_, _, size: FolderSize| sizes.borrow_mut().push(size.bytes);
        measure_all(&folders, &Cancel::new(), &add);
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(*sizes.borrow(), [10, 1000]);
    }

    #[test]
    fn nothing_is_measured_before_the_page_is_opened() {
        let (mut app, mut cx, _) = App::with_tweaks(Vec::new());
        loaded(&mut app, &mut cx, vec![(program("A"), None)]);
        assert!(!app.pages.apps.are_measured());
        app.open(&mut cx, Tab::Apps);
        assert!(app.pages.apps.are_measured());
    }

    #[test]
    fn a_new_list_keeps_what_is_still_true() {
        let (mut app, mut cx, _) = listing(&["A", "B", "C"]);
        for i in 0..3 {
            let row = row_mut(&mut app, i);
            (row.size, row.picture) = (Some(7), Picture::Read);
        }
        row_mut(&mut app, 0).stage = Stage::Uninstalling;
        row_mut(&mut app, 1).stage = Stage::Failed(Why::NeedsAdmin);
        let newer = InstalledApp { version: Some("2".into()), ..program("B") };
        loaded(&mut app, &mut cx, vec![(program("A"), None), (newer, at("C:\\B"))]);
        let (a, b) = (row(&app, 0), row(&app, 1));
        assert_eq!((a.size, a.picture == Picture::Read, &a.stage), (Some(7), true, &Stage::Uninstalling));
        // Its folder and its record are new, so neither the size nor the picture need be right.
        assert_eq!((b.size, b.picture == Picture::Unread, &b.stage), (None, true, &Stage::Idle));
        assert!(app.pages.apps.row("machine:C").is_none());
    }

    #[test]
    fn a_list_that_was_asked_for_again_meanwhile_is_out_of_date() {
        let (mut app, mut cx, _) = listing(&["A"]);
        reload(&mut app, &mut cx, false);
        app.pages.apps.reading = Some(app.pages.apps.next_read());
        cx.settle(&mut app);
        assert_eq!(app.pages.apps.rows.len(), 1);
    }

    #[test]
    fn a_program_is_found_by_the_name_others_give_it() {
        let (app, ..) = listing(&["Git Extensions", "Git", "Mozilla Firefox (x64 de)"]);
        let found = |name| app.pages.apps.by_name(name).map(|r| r.app.name.as_str());
        assert_eq!(found("git"), Some("Git"));
        assert_eq!(found("mozilla firefox"), Some("Mozilla Firefox (x64 de)"));
        assert_eq!(found("Git LFS"), Some("Git"));
        assert_eq!(found("Discord"), None);
        assert_eq!(found(""), None);
    }

    #[test]
    fn a_program_can_be_shown_from_elsewhere() {
        let (mut app, mut cx, _) = listing(&["Alpha", "Beta"]);
        app.tab = Tab::Home;
        app.pages.apps.showing = Show::Storage;
        show_app(&mut app, &mut cx, "machine:Beta");
        assert!(app.tab == Tab::Apps && app.pages.apps.showing == Show::List);
        assert_eq!(shown(&app), ["Beta"]);
    }

    #[test]
    fn one_press_of_remove_only_asks() {
        let (mut app, mut cx, fake) = listing(&["A"]);
        let key = key(&app, 0);
        press_remove(&mut app, &mut cx, key);
        cx.settle(&mut app);
        assert!(row(&app, 0).confirming && fake.made().calls.is_empty());
        press_remove(&mut app, &mut cx, key);
        // Pressed again while it runs: a second uninstaller must not start.
        press_remove(&mut app, &mut cx, key);
        press_remove(&mut app, &mut cx, key);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["remove machine:A"]);
        assert_eq!(row(&app, 0).status().as_deref(), Some(t("apps.removed.clean")));
        // What is gone cannot be removed once more.
        press_remove(&mut app, &mut cx, key);
        assert!(!row(&app, 0).confirming);
    }

    #[test]
    fn a_removal_says_what_it_took_and_what_it_left() {
        let (mut app, mut cx, fake) = listing(&["A", "B", "C", "D"]);
        let saves = Leftover {
            kind: LeftoverKind::Folder,
            path: "C:\\Saved Games\\Thing".into(),
            size_bytes: 10,
            holds_user_data: true,
        };
        let swept =
            RemovalReport { folders_recycled: 3, keys_removed: 2, bytes_reclaimed: 700 * MB, ..Default::default() };
        let stuck = vec!["still listed as installed".to_string()];
        let mut remove = |i: usize, report: RemovalReport| {
            fake.made().removal = report;
            let key = key(&app, i);
            take_away(&mut app, &mut cx, key, false);
            cx.settle(&mut app);
            (row(&app, i).status().unwrap(), row(&app, i).is_ready())
        };
        let (said, again) = remove(0, swept.clone());
        assert!(said.contains('3') && said.contains('2') && said.contains("700 MB") && !again, "{said}");
        let (said, _) = remove(1, RemovalReport { left: vec![saves], kept: 1, ..swept.clone() });
        assert!(said.contains("Saved Games\\Thing"), "{said}");
        // Nothing was touched, so it can be tried again; or some of it was, and it cannot.
        assert_eq!(
            remove(2, RemovalReport { problems: stuck.clone(), ..Default::default() }),
            (stuck[0].clone(), true)
        );
        assert_eq!(remove(3, RemovalReport { problems: stuck.clone(), ..swept }), (stuck[0].clone(), false));
    }

    #[test]
    fn a_removal_that_breaks_off_says_why() {
        let (mut app, mut cx, fake) = listing(&["A"]);
        fake.made().failure = Some("no such program".into());
        let key = key(&app, 0);
        take_away(&mut app, &mut cx, key, false);
        cx.settle(&mut app);
        assert_eq!(row(&app, 0).stage, Stage::Failed(Why::Said("no such program".into())));
        assert!(app.status().is_some_and(|s| s.is_problem));
    }

    #[test]
    fn taking_an_entry_off_the_list_is_not_removing_a_program() {
        let (mut app, mut cx, fake) = listing(&["A"]);
        let key = open_on(&mut app, found(&[false], vec![item("HKCU\\A", true, false)]));
        take_away(&mut app, &mut cx, key, true);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["forget machine:A"]);
        assert!(matches!(row(&app, 0).stage, Stage::Removed(_)) && !row(&app, 0).open);
    }

    #[test]
    fn what_needs_an_administrator_is_not_even_tried() {
        let (mut app, mut cx, fake) = listing(&["A"]);
        let key = open_on(&mut app, found(&[false], vec![item("HKLM\\A", true, true)]));
        for one in [true, false] {
            row_mut(&mut app, 0).stage = Stage::Idle;
            if one {
                remove_item(&mut app, &mut cx, key, "HKLM\\A".into());
            } else {
                take_away(&mut app, &mut cx, key, true);
            }
            cx.settle(&mut app);
            assert_eq!(row(&app, 0).stage, Stage::Failed(Why::NeedsAdmin));
        }
        assert!(fake.made().calls.is_empty());
    }

    #[test]
    fn one_thing_goes_without_the_others() {
        let (mut app, mut cx, fake) = listing(&["A"]);
        let things = vec![item("C:\\ProgramData\\A", false, false), item("HKCU\\A", true, false)];
        let key = open_on(&mut app, found(&[false], things));
        remove_item(&mut app, &mut cx, key, "C:\\not on its list".into());
        remove_item(&mut app, &mut cx, key, "C:\\ProgramData\\A".into());
        // The panel is about to change: what is pressed now may not be there any more.
        remove_item(&mut app, &mut cx, key, "HKCU\\A".into());
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["remove C:\\ProgramData\\A of machine:A"]);
        assert!(row(&app, 0).open && row(&app, 0).stage == Stage::Idle);

        fake.made().removal.problems = vec!["the Recycle Bin would not take it".into()];
        remove_item(&mut app, &mut cx, key, "HKCU\\A".into());
        cx.settle(&mut app);
        assert_eq!(row(&app, 0).status().as_deref(), Some("the Recycle Bin would not take it"));

        fake.made().removal.problems.clear();
        remove_item(&mut app, &mut cx, key, "HKCU\\A".into());
        cx.settle(&mut app);
        assert_eq!(row(&app, 0).stage, Stage::Removed(Removed::Entry));
        assert!(!row(&app, 0).open);
    }

    #[test]
    fn why_a_row_is_listed_goes_as_far_as_the_evidence() {
        let why = |present: &[bool]| why_listed(&found(present, Vec::new()));
        assert_eq!(why(&[]), t("apps.details.norecords"));
        assert_eq!(why(&[true, true]), t("apps.details.allthere"));
        assert_eq!(why(&[false, false]), t("apps.details.nothingleft"));
        assert_eq!(why(&[false, true, true]), tf!("apps.details.somemissing", 1, 3));
    }
}
