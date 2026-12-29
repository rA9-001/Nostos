//! Which programs have a newer version, and updating them through winget, silently.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use nostos_apps::apps::installed_apps::InstalledApp;
use nostos_apps::apps::reinstall_guard::SetAside;
use nostos_apps::apps::winget::{self, AppUpdate, INSTALL_PREFIX, REPLACE_PREFIX, WINDOW_PREFIX};
use nostos_core::journal::app_update_journal::ORIGIN;
use nostos_core::localization::date_text;
use nostos_core::settings::ExcludedUpdate;
use nostos_core::text::strip_prefix_ignore_case;
use nostos_core::{Cancel, Result, Timestamp, paths};

use super::programs::{self, Entry, Failure, Machine, Progress, Step, Wanted, Words};
use crate::activity::{Begin, Task};
use crate::app::{App, Tab};
use crate::kit::*;

#[derive(Default)]
pub struct State {
    no_winget: bool,
    elevated: bool,
    checked: bool,
    checking: bool,
    rows: Vec<Row>,
    run: Option<Run>,
    /// Asking for how many days to leave these out.
    asking: Option<Asking>,
    error: Option<Words>,
    notice: Option<Words>,
}

struct Row {
    update: AppUpdate,
    progress: Progress,
    selected: bool,
    /// Left out by the user, see [`mark_excluded`].
    excluded: bool,
    /// winget has nothing newer that fits this copy.
    cannot: bool,
    can_replace: bool,
    /// The old version was removed and the new one did not install.
    gone: bool,
    /// Asking whether to replace it, with the folders of its data that would be kept.
    replacing: Option<Vec<String>>,
    /// Already this new by its own files; only Windows' record is behind.
    files_version: Option<String>,
    log: Option<String>,
}

impl Row {
    fn new(update: AppUpdate, refused: &[String]) -> Self {
        let cannot = contains(refused, &key_of(&update));
        Self {
            update,
            progress: Progress::Waiting,
            selected: !cannot,
            excluded: false,
            cannot,
            can_replace: cannot,
            gone: false,
            replacing: None,
            files_version: None,
            log: None,
        }
    }

    fn can_select(&self) -> bool {
        !self.excluded && !self.cannot && !self.gone && self.progress.can_start()
    }

    /// Why it did not update, or cannot.
    fn problem(&self) -> Option<&Failure> {
        self.progress.failure().or(self.cannot.then_some(&Failure::NotApplicable))
    }

    fn finish(&mut self, progress: Progress, log: Option<String>) {
        let failure = progress.failure();
        let refused = matches!(failure, Some(Failure::NotApplicable));
        let other_kind = matches!(failure, Some(Failure::Technology));
        // All of these last through another failure, whatever that one says.
        self.gone = matches!(failure, Some(Failure::Removed(_))) || (self.gone && failure.is_some());
        self.cannot = refused || (self.cannot && failure.is_some());
        self.can_replace = refused || other_kind || self.gone || (self.can_replace && failure.is_some());
        self.selected &= failure.is_some() && !self.cannot && !self.gone;
        self.log = log;
        self.progress = progress;
    }
}

/// A run through winget, of several programs or of one that is reinstalled.
struct Run {
    task: Task,
    stop: Cancel,
    /// Programs, and how many of them had their turn.
    total: usize,
    position: usize,
    doing: Doing,
}

enum Doing {
    Starting,
    /// Windows is asking for administrator rights, for so many.
    Asking(usize),
    Updating(String),
    Closing(String),
    SettingAside(usize),
    Reinstalling(String, String),
    PuttingBack(usize),
    Verifying,
}

impl Run {
    fn words(&self) -> Option<String> {
        Some(match &self.doing {
            Doing::Starting => return None,
            Doing::Asking(n) => tf!("appupdates.progress.together", *n),
            Doing::Updating(name) => tf!("appupdates.progress", self.position, self.total, name),
            Doing::Closing(name) => tf!("appupdates.step.close", name),
            Doing::SettingAside(n) => tf!("appupdates.step.aside", *n),
            Doing::Reinstalling(name, version) => tf!("appupdates.step.reinstall", name, version),
            Doing::PuttingBack(n) => tf!("appupdates.step.back", *n),
            Doing::Verifying => t("appupdates.activity.verifying").into(),
        })
    }
}

/// winget does not always write an id the way it listed it.
fn find<'a>(rows: &'a mut [Row], id: &str) -> Option<&'a mut Row> {
    rows.iter_mut().find(|r| r.update.id.eq_ignore_ascii_case(id))
}

// ----------------------------------------------------- what is not offered again

/// One version of one program. A newer one is offered again.
fn key_of(update: &AppUpdate) -> String {
    format!("{}@{}", update.id, update.available)
}

/// Before the key of an update that turned out to be installed already.
const CURRENT: &str = "current:";

fn contains(keys: &[String], key: &str) -> bool {
    keys.iter().any(|k| k.eq_ignore_ascii_case(key))
}

// ------------------------------------------------- what the user wants left out

/// A program by winget's id and its name.
type Named = (String, String);

struct Asking {
    who: Vec<Named>,
    typed: String,
}

impl Asking {
    fn days(&self) -> Option<u32> {
        self.typed.trim().parse().ok().filter(|days| (1..=MOST_DAYS).contains(days))
    }
}

/// How long a program can be left out without typing anything. No days is for good.
const PERIODS: [(&str, Option<u32>); 5] = [
    ("appupdates.exclude.day", Some(1)),
    ("appupdates.exclude.week", Some(7)),
    ("appupdates.exclude.month", Some(30)),
    ("appupdates.exclude.quarter", Some(90)),
    (FOR_GOOD, None),
];
const FOR_GOOD: &str = "appupdates.exclude.always";
/// Ten years. Whoever wants longer wants it for good.
const MOST_DAYS: u32 = 3650;

fn after(days: u32) -> Timestamp {
    Timestamp::now() + Duration::from_secs(u64::from(days) * 24 * 60 * 60)
}

/// Marks the rows that are left out now, and forgets the exclusions whose time is up.
fn mark_excluded(app: &mut App) {
    let (excluded, now) = (&mut app.settings.excluded_updates, Timestamp::now());
    let before = excluded.len();
    excluded.retain(|e| e.holds(now));
    let over = excluded.len() < before;
    for row in &mut app.pages.app_updates.rows {
        row.excluded = excluded.iter().any(|e| e.is(&row.update.id));
    }
    if over {
        app.save_settings();
    }
}

/// Leaves these out for so many days, or for good. For one that is left out already it changes
/// for how long.
fn exclude(app: &mut App, who: Vec<Named>, days: Option<u32>) {
    let until_utc = days.map(after);
    let excluded = &mut app.settings.excluded_updates;
    for (id, name) in who {
        excluded.retain(|e| !e.is(&id));
        excluded.push(ExcludedUpdate { id, name, until_utc });
    }
    excluded.sort_by_cached_key(|e| e.name.to_lowercase());
    app.pages.app_updates.asking = None;
    mark_excluded(app);
    app.save_settings();
}

fn exclude_typed(app: &mut App, _: &mut Cx) {
    if let Some(asking) = app.pages.app_updates.asking.take_if(|asking| asking.days().is_some()) {
        let days = asking.days();
        exclude(app, asking.who, days);
    }
}

/// Offers these again.
fn include(app: &mut App, which: impl Fn(&ExcludedUpdate) -> bool) {
    app.settings.excluded_updates.retain(|e| !which(e));
    mark_excluded(app);
    app.save_settings();
}

// ----------------------------------------------------------------- checking

/// Nothing is asked of winget until the button: it takes seconds, and goes online.
pub fn opened(app: &mut App, cx: &mut Cx) {
    mark_excluded(app);
    let machine = programs::machine(app);
    cx.spawn(
        move || (!machine.has_winget(), machine.is_elevated()),
        |app, _, (no_winget, elevated)| {
            let state = &mut app.pages.app_updates;
            (state.no_winget, state.elevated) = (no_winget, elevated);
        },
    );
}

pub fn check(app: &mut App, cx: &mut Cx) {
    let machine = programs::machine(app);
    let state = &mut app.pages.app_updates;
    if state.checking || state.run.is_some() {
        return;
    }
    (state.checking, state.error, state.notice) = (true, None, None);
    let task = app.begin(cx, t("appupdates.activity.checking"), Begin::reading(Tab::Apps));
    cx.spawn(
        // A reinstall that never finished first, so it heals itself.
        move || (machine.recover(), machine.updates(), machine.refused()),
        move |app, cx, (recovered, found, refused)| {
            app.end(cx, task);
            let state = &mut app.pages.app_updates;
            state.checking = false;
            if !recovered.is_empty() {
                let folders = recovered.join(", ");
                state.notice = Some(Box::new(move || tf!("appupdates.recovered", &folders)));
            }
            loaded(state, found, &refused);
            mark_excluded(app);
        },
    );
}

fn loaded(state: &mut State, found: Result<Vec<AppUpdate>>, refused: &[String]) {
    let mut found = match found {
        Ok(found) => found,
        Err(e) => {
            state.error = Some(Box::new(move || tf!("appupdates.checkfailed", &e.message)));
            return;
        }
    };
    // Programs that update themselves are left to that.
    found.retain(|u| !u.explicit_only && !contains(refused, &format!("{CURRENT}{}", key_of(u))));
    found.sort_by_cached_key(|u| u.name.to_lowercase());
    state.rows = found.into_iter().map(|u| Row::new(u, refused)).collect();
    state.checked = true;
}

// ----------------------------------------------------------------- updating

/// One program of a run.
struct Item {
    update: AppUpdate,
    /// winget had nothing for this copy before.
    refused: bool,
    /// What it is on this PC.
    program: Option<InstalledApp>,
}

/// A reinstall: the program to close, and the folders to keep while it is gone.
struct Replace {
    program: Option<InstalledApp>,
    folders: Vec<String>,
}

struct Job {
    machine: Arc<dyn Machine>,
    queue: Vec<Item>,
    prefix: &'static str,
    replace: Option<Replace>,
    stop: Cancel,
}

enum Told {
    /// With how far the whole of it is.
    Doing(usize, Doing),
    Started(String),
    Finished(String, Progress, Option<String>),
}

/// The steps of a reinstall.
const STEPS: usize = 4;

#[derive(Default)]
struct Ended {
    /// By id, where the last word differs from what winget said.
    corrected: Vec<(String, Progress)>,
    /// By id, the version its files already have.
    current: Vec<(String, String)>,
    moved: Vec<SetAside>,
    stuck: Vec<SetAside>,
    nothing_ran: bool,
}

impl Job {
    fn work(self, told: &dyn Fn(Told)) -> Ended {
        let machine = &*self.machine;
        let mut ended = Ended::default();
        let close = |replace: &Replace| {
            if let Some(program) = &replace.program {
                machine.close(program);
            }
        };
        if let Some(replace) = &self.replace {
            let update = &self.queue[0].update;
            told(Told::Doing(0, Doing::Closing(update.name.clone())));
            close(replace);
            told(Told::Doing(1, Doing::SettingAside(replace.folders.len())));
            match machine.set_aside(&replace.folders) {
                Ok(moved) => ended.moved = moved,
                // Nothing has been removed yet, and nothing is.
                Err(e) => {
                    let failed = Progress::Failed(Failure::FolderInUse(e.message));
                    ended.corrected.push((update.id.clone(), failed));
                    ended.nothing_ran = true;
                    return ended;
                }
            }
            told(Told::Doing(2, Doing::Reinstalling(update.name.clone(), update.available.clone())));
        }

        let wanted = |item: &Item| Wanted { id: item.update.id.clone(), for_everyone: item.update.for_everyone };
        let wanted: Vec<_> = self.queue.iter().map(wanted).collect();
        let mut progress = programs::run(machine, &wanted, self.prefix, &self.stop, &|step| {
            told(match step {
                Step::Asking(n) => Told::Doing(if self.replace.is_some() { 2 } else { 0 }, Doing::Asking(n)),
                Step::Started(id) => Told::Started(id),
                Step::Finished(id, progress, log) => Told::Finished(id, progress, log),
            });
        });

        if let Some(replace) = &self.replace {
            told(Told::Doing(3, Doing::PuttingBack(ended.moved.len())));
            // The installer may have started it.
            close(replace);
            ended.stuck = machine.put_back(&ended.moved);
        }
        if progress.iter().any(Progress::is_done) {
            told(Told::Doing(if self.replace.is_some() { STEPS } else { self.queue.len() }, Doing::Verifying));
            self.verify(&mut progress, &mut ended);
        }
        self.remember(&progress, &ended);
        for (Item { update, .. }, progress) in self.queue.iter().zip(&progress) {
            if *progress != Progress::Waiting {
                machine.record(&Entry {
                    id: &update.id,
                    name: &update.name,
                    version: &update.available,
                    error: progress.failure().map(Failure::words),
                    origin: ORIGIN,
                });
            }
        }
        ended
    }

    /// Asks winget again. Some installers say they are done and have changed nothing.
    fn verify(&self, progress: &mut [Progress], ended: &mut Ended) {
        let Ok(after) = self.machine.updates() else { return };
        for (Item { update, program, .. }, progress) in self.queue.iter().zip(progress) {
            let still = after.iter().any(|u| u.id.eq_ignore_ascii_case(&update.id) && u.version == update.version);
            // One that waits for a restart is expected to look like before.
            if !still || *progress != Progress::Done {
                continue;
            }
            match program.as_ref().and_then(|p| self.machine.files_at_least(p, &update.available)) {
                Some(version) => ended.current.push((update.id.clone(), version)),
                None => {
                    *progress = Progress::Failed(Failure::NoChange(winget::version(&update.version).into()));
                    ended.corrected.push((update.id.clone(), progress.clone()));
                }
            }
        }
    }

    /// What winget refused is not offered again, and what is solved is forgotten.
    fn remember(&self, progress: &[Progress], ended: &Ended) {
        let before = self.machine.refused();
        let mut keys: BTreeMap<_, _> = before.iter().map(|k| (k.to_lowercase(), k.clone())).collect();
        for (Item { update, refused, .. }, progress) in self.queue.iter().zip(progress) {
            let key = key_of(update);
            if progress.is_done() {
                keys.remove(&key.to_lowercase());
            } else if progress.failure().is_some_and(|f| *refused || *f == Failure::NotApplicable) {
                keys.insert(key.to_lowercase(), key.clone());
            }
            if ended.current.iter().any(|(id, _)| *id == update.id) {
                let key = format!("{CURRENT}{key}");
                keys.insert(key.to_lowercase(), key);
            }
        }
        let keys: Vec<_> = keys.into_values().collect();
        if keys != before {
            self.machine.remember_refused(&keys);
        }
    }
}

/// The installed program of this name. Not one whose name merely begins like it: its files are
/// asked for their version.
fn exactly(app: &App, name: &str) -> Option<InstalledApp> {
    app.pages.apps.rows().iter().find(|r| r.app.name.eq_ignore_ascii_case(name)).map(|r| r.app.clone())
}

/// The program a reinstall closes, and keeps the data of.
fn installed(app: &App, name: &str) -> Option<InstalledApp> {
    let longer = || app.pages.apps.rows().iter().find(|r| strip_prefix_ignore_case(&r.app.name, name).is_some());
    exactly(app, name).or_else(|| longer().map(|r| r.app.clone()))
}

/// Updates every row that is wanted, the way the prefix says.
fn run(app: &mut App, cx: &mut Cx, wanted: impl Fn(&Row) -> bool, prefix: &'static str) {
    let item =
        |row: &Row| Item { update: row.update.clone(), refused: row.cannot, program: exactly(app, &row.update.name) };
    let queue = app.pages.app_updates.rows.iter().filter(|r| wanted(r)).map(item).collect();
    start(app, cx, queue, prefix, None);
}

fn start(app: &mut App, cx: &mut Cx, queue: Vec<Item>, prefix: &'static str, replace: Option<Replace>) {
    let machine = programs::machine(app);
    let state = &app.pages.app_updates;
    if queue.is_empty() || state.checking || state.run.is_some() {
        return;
    }
    let (total, steps) = (queue.len(), if replace.is_some() { STEPS } else { queue.len() });
    let caption = match total {
        _ if replace.is_some() => tf!("appupdates.activity.reinstall", &queue[0].update.name),
        1 => t("appupdates.activity.one").into(),
        _ => tf!("appupdates.activity.many", total),
    };
    let task = app.begin(cx, caption, Begin::reading(Tab::Apps));
    let (stop, ids) = (Cancel::new(), queue.iter().map(|i| i.update.id.clone()).collect::<Vec<_>>());
    let state = &mut app.pages.app_updates;
    (state.error, state.notice, state.asking) = (None, None, None);
    state.run = Some(Run { task, stop: stop.clone(), total, position: 0, doing: Doing::Starting });

    let job = Job { machine, queue, prefix, replace, stop };
    cx.spawn_progress(
        move |sender| job.work(&|told| sender.send(told)),
        move |app, _, told| tell(app, told, steps),
        move |app, cx, ended| finish(app, cx, &ids, ended),
    );
}

/// Shows one step, in the row and in the strip at the top.
fn tell(app: &mut App, told: Told, steps: usize) {
    let state = &mut app.pages.app_updates;
    let Some(run) = &mut state.run else { return };
    let rows = &mut state.rows;
    // The one program of a reinstall is its third step.
    let is_one_step = steps != run.total;
    let done = match told {
        Told::Doing(done, doing) => {
            run.doing = doing;
            done
        }
        Told::Started(id) => {
            run.position += 1;
            if let Some(row) = find(rows, &id) {
                row.progress = Progress::Working;
                run.doing = Doing::Updating(row.update.name.clone());
            }
            if is_one_step { 2 } else { run.position - 1 }
        }
        Told::Finished(id, progress, log) => {
            if let Some(row) = find(rows, &id) {
                row.finish(progress, log);
            }
            if is_one_step { 2 } else { run.position }
        }
    };
    let (task, words) = (run.task, run.words());
    app.report_progress(task, done, steps, words);
}

fn finish(app: &mut App, cx: &mut Cx, ids: &[String], ended: Ended) {
    let state = &mut app.pages.app_updates;
    if let Some(run) = state.run.take() {
        app.end(cx, run.task);
    }
    let state = &mut app.pages.app_updates;
    for (id, progress) in ended.corrected {
        if let Some(row) = find(&mut state.rows, &id) {
            row.progress = progress;
        }
    }
    for (id, version) in ended.current {
        if let Some(row) = find(&mut state.rows, &id) {
            row.files_version = Some(version);
        }
    }
    if ended.nothing_ran {
        return;
    }

    let of_run = || state.rows.iter().filter(|r| ids.contains(&r.update.id));
    let done = of_run().filter(|r| r.progress.is_done()).count();
    let failed = of_run().filter(|r| r.progress.failure().is_some()).count();
    let restart = of_run().any(|r| r.progress == Progress::NeedsRestart);
    if done + failed > 0 {
        state.notice = Some(Box::new(move || match (done, failed) {
            (_, 0) if restart => tf!("appupdates.done.restart", done),
            (_, 0) => tf!("appupdates.done", done),
            (0, _) => tf!("appupdates.done.none", failed),
            _ => tf!("appupdates.done.some", done, failed),
        }));
    }
    let folders = |sides: &[SetAside], of: fn(&SetAside) -> &str| sides.iter().map(of).collect::<Vec<_>>().join(", ");
    if !ended.stuck.is_empty() {
        let saved = folders(&ended.stuck, |s| &s.saved);
        state.error = Some(Box::new(move || tf!("appupdates.back.failed", &saved)));
    } else if !ended.moved.is_empty() {
        let name = of_run().next().map(|r| r.update.name.clone()).unwrap_or_default();
        let back = folders(&ended.moved, |s| &s.original);
        state.notice = Some(Box::new(move || tf!("appupdates.back.done", &name, &back)));
    }
    programs::changed(app, cx);
}

// --------------------------------------------------------------- one program

fn row_mut<'a>(app: &'a mut App, id: &str) -> Option<&'a mut Row> {
    find(&mut app.pages.app_updates.rows, id)
}

/// Removing a program is asked twice, with what it costs in between.
fn ask_to_replace(app: &mut App, cx: &mut Cx, id: &str) {
    let Some(row) = row_mut(app, id).filter(|r| r.can_replace) else { return };
    let (id, name) = (id.to_string(), row.update.name.clone());
    let (machine, program) = (programs::machine(app), installed(app, &name));
    cx.spawn(
        move || program.map(|p| machine.data_folders(&p)).unwrap_or_default(),
        move |app, _, folders| {
            if let Some(row) = row_mut(app, &id) {
                row.replacing = Some(folders);
            }
        },
    );
}

fn replace(app: &mut App, cx: &mut Cx, id: &str) {
    if app.pages.app_updates.run.is_some() {
        return;
    }
    let Some(row) = row_mut(app, id) else { return };
    let Some(folders) = row.replacing.take() else { return };
    // Removing it again would fail, and then nothing would be installed.
    let (mut update, refused, gone) = (row.update.clone(), row.cannot, row.gone);
    update.for_everyone |= gone && refused;
    let replace = Replace { program: installed(app, &update.name), folders };
    let queue = vec![Item { program: exactly(app, &update.name), update, refused }];
    start(app, cx, queue, if gone { INSTALL_PREFIX } else { REPLACE_PREFIX }, Some(replace));
}

fn open_log(app: &App, cx: &mut Cx, log: String) {
    let machine = programs::machine(app);
    if log.to_ascii_lowercase().ends_with(".log") {
        cx.spawn(move || machine.open(&log, ""), |_, _, ()| {});
    }
}

// ------------------------------------------------------------------ the view

fn centred(words: El<'_>) -> El<'_> {
    words.wrapped().text_align(Align::Center).max_w(560.0)
}

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.app_updates;
    let hero = || card().pad_xy(28.0, 40.0).gap(14.0).align(Align::Center);
    let page = col()
        .gap(12.0)
        .pad_ltrb(4.0, 0.0, 4.0, 4.0)
        .with(state.error.as_ref(), |words| programs::note(Tone::Bad, words()))
        .with(state.notice.as_ref(), |words| programs::note(Tone::Info, words()))
        .with(state.asking.as_ref(), how_long)
        .when(app.settings_unsaved, || {
            let file = paths::settings_path().display().to_string();
            programs::note(Tone::Warn, tf!("settings.saveproblem", file))
        });
    if state.no_winget {
        page.child(hero().child(centred(muted(t("appupdates.nowinget")))))
    } else if state.checking {
        page.child(hero().child(ring(22.0)).child(centred(muted(t("appupdates.checking")))))
    } else if state.checked {
        page.child(results(app).grow())
    } else {
        // Before the first check, the button is the page.
        let button = accent(t("appupdates.check")).pad_xy(34.0, 14.0).size(FONT_LEAD).margin(0.0, 8.0, 0.0, 0.0);
        let excluded = || {
            let card = card().pad_xy(18.0, 14.0);
            card.child(lines(app, excluded_lines(app)))
        };
        page.child(
            hero()
                .child(centred(text(t("appupdates.hero.title")).size(FONT_LEAD).semibold()))
                .child(centred(muted(t("appupdates.hero.text")).line_height(21.0)))
                .child(button.on_click(check)),
        )
        .when(!app.settings.excluded_updates.is_empty(), excluded)
    }
}

fn results(app: &App) -> El<'_> {
    let state = &app.pages.app_updates;
    let open = state.rows.iter().filter(|r| r.can_select()).count();
    let picked = state.rows.iter().filter(|r| r.selected && r.can_select()).count();
    let summary = match open {
        0 => t("appupdates.uptodate").into(),
        1 => t("appupdates.available.one").into(),
        n => tf!("appupdates.available.many", n),
    };
    let head = row().gap(10.0).grow().child(section(t("appupdates.heading"))).child(chip(summary, Tone::Neutral));
    let again = ghost(t("appupdates.check.again")).enabled(state.run.is_none()).on_click(check);
    let buttons = row().gap(8.0).child(again);
    let buttons = match &state.run {
        Some(run) => {
            buttons.child(danger(t("appupdates.stop")).enabled(!run.stop.is_cancelled()).on_click(|app, _| {
                if let Some(run) = &app.pages.app_updates.run {
                    run.stop.cancel();
                }
            }))
        }
        None => buttons
            .child(
                button(tf!("appupdates.update.selected", picked))
                    .enabled(picked > 0)
                    .on_click(|app, cx| run(app, cx, |r| r.selected && r.can_select(), "")),
            )
            .child(
                accent(t("appupdates.update.all"))
                    .enabled(open > 0)
                    .on_click(|app, cx| run(app, cx, Row::can_select, "")),
            ),
    };
    // Said before anything starts, when a prompt is coming.
    let may_ask = !state.elevated && state.rows.iter().any(|r| r.update.for_everyone && r.can_select());
    let select = |key, all| {
        compact(ghost(t(key))).on_click(move |app, _| {
            app.pages.app_updates.rows.iter_mut().filter(|r| r.can_select()).for_each(|r| r.selected = all);
        })
    };
    let head = col()
        .gap(10.0)
        .child(row().gap(12.0).child(head).child(buttons))
        .when(may_ask, || programs::note(Tone::Info, t("appupdates.mayask")))
        .with(state.run.as_ref().and_then(Run::words), |words| {
            col().gap(6.0).child(progress(None).h(3.0)).child(muted(words).wrapped())
        });
    let card = card().pad_xy(18.0, 14.0).gap(6.0);
    let offered: Vec<_> = state.rows.iter().filter(|r| !r.excluded).map(Line::Update).collect();
    let card = if offered.is_empty() {
        let none = if state.rows.is_empty() { "appupdates.none" } else { "appupdates.excluded.none" };
        let none = muted(t(none)).text_align(Align::Center).margin(0.0, 10.0, 0.0, 10.0);
        card.child(head).child(none)
    } else {
        let picked = with_periods(
            opens(tf!("appupdates.exclude.selected", picked)).enabled(picked > 0 && state.run.is_none()),
            None,
            |app| {
                let picked = app.pages.app_updates.rows.iter().filter(|r| r.selected && r.can_select());
                picked.map(|r| named(&r.update)).collect()
            },
        );
        // They are below every update, which can be a long way down.
        let excluded = app.settings.excluded_updates.len();
        let show_excluded = || {
            let words = compact(ghost(tf!("appupdates.excluded.count", excluded)));
            words.on_click(|app, cx| {
                if let Some(last) = app.settings.excluded_updates.last() {
                    cx.reveal(LIST, key_of_excluded(last));
                }
            })
        };
        let picks = row()
            .gap(4.0)
            .child(select("appupdates.selectall", true))
            .child(select("appupdates.selectnone", false))
            .child(picked)
            .child(stack().grow())
            .when(excluded > 0, show_excluded);
        card.child(head.child(picks))
    };
    let shown: Vec<_> = offered.into_iter().chain(excluded_lines(app)).collect();
    if shown.is_empty() { card } else { card.child(lines(app, shown).grow()) }
}

const LIST: &str = "app-updates";

fn key_of_excluded(program: &ExcludedUpdate) -> u64 {
    hash(("excluded", &program.id))
}

/// What the list is made of: the updates, then what is left out of them.
enum Line<'a> {
    Update(&'a Row),
    /// Above the excluded ones, of which there are so many.
    Excluded(usize),
    Program(&'a ExcludedUpdate),
}

fn excluded_lines(app: &App) -> Vec<Line<'_>> {
    let excluded = &app.settings.excluded_updates;
    let heading = (!excluded.is_empty()).then_some(Line::Excluded(excluded.len()));
    heading.into_iter().chain(excluded.iter().map(Line::Program)).collect()
}

fn lines<'a>(app: &'a App, lines: Vec<Line<'a>>) -> El<'a> {
    let key = |line: &Line| match line {
        Line::Update(row) => hash(&row.update.id),
        Line::Excluded(_) => hash("excluded"),
        Line::Program(program) => key_of_excluded(program),
    };
    let keys: Vec<_> = lines.iter().map(key).collect();
    list(
        LIST,
        lines.len(),
        52.0,
        move |i| keys[i],
        move |i| match lines[i] {
            Line::Update(row) => app_row(app, row),
            Line::Excluded(count) => excluded_heading(count),
            Line::Program(program) => excluded_row(app, program),
        },
    )
}

fn app_row<'a>(app: &'a App, item: &'a Row) -> El<'a> {
    let update = &item.update;
    let id = update.id.clone();
    let tick = check_of(col(), item.selected && item.can_select())
        .label(update.name.as_str())
        .enabled(item.can_select())
        .on_click(move |app, _| {
            if let Some(row) = row_mut(app, &id) {
                row.selected = !row.selected;
            }
        });
    let words = col()
        .gap(1.0)
        .child(text(update.name.as_str()).semibold())
        .child(faint(update.id.as_str()))
        .with(item.files_version.as_ref(), |files| {
            faint(tf!("appupdates.note.recordstale", files, winget::version(&update.version))).wrapped()
        })
        .with(item.problem(), |failure| problem(&app.pages.app_updates, item, failure));
    let icon = app.pages.apps.by_name(&update.name).and_then(|p| p.icon.as_ref());
    let (key, color) = match &item.progress {
        Progress::Waiting => ("", MUTED),
        Progress::Working => ("appupdates.state.updating", MUTED),
        Progress::Done => ("appupdates.state.updated", SUCCESS),
        Progress::NeedsRestart => ("appupdates.state.restart", SUCCESS),
        Progress::Failed(_) => ("appupdates.state.failed", DANGER_TEXT),
    };
    let how = row()
        .gap(8.0)
        .min_w(130.0)
        .justify(Align::End)
        .when(item.progress == Progress::Working, || ring(16.0))
        .when(!key.is_empty(), || programs::state_text(t(key), color))
        .when(item.progress.can_start(), || {
            let (words, who) = (t("appupdates.exclude"), named(update));
            let button = opens(words).label(of(words, &update.name)).enabled(app.pages.app_updates.run.is_none());
            with_periods(button, None, move |_| vec![who.clone()])
        });
    row()
        .gap(12.0)
        .pad_xy(0.0, 5.0)
        .child(tick)
        .child(programs::tile(icon, &update.name, 24.0, 24.0))
        .child(words.grow())
        .child(versions(update))
        .child(how)
}

fn versions(update: &AppUpdate) -> El<'_> {
    row()
        .gap(6.0)
        .child(muted(winget::version(&update.version)).size(FONT_DETAIL))
        .child(faint("→"))
        .child(text(update.available.as_str()).size(FONT_DETAIL).semibold())
}

fn named(update: &AppUpdate) -> Named {
    (update.id.clone(), update.name.clone())
}

/// A button's words with the program it is for, for a screen reader: every row has the same ones.
fn of(words: &str, name: &str) -> String {
    format!("{words} ({name})")
}

/// A small button that opens a list of choices.
fn opens<'a>(words: impl Into<Cow<'a, str>>) -> El<'a> {
    let arrow = icon(icons::CHEVRON_DOWN, 8.0);
    compact(button_of(Look::Ghost, row().gap(7.0).child(text(words)).child(arrow)))
}

/// Offers how long to leave these out, below `button`.
fn with_periods<'a>(button: El<'a>, chosen: Option<usize>, who: impl Fn(&App) -> Vec<Named> + 'static) -> El<'a> {
    let periods = PERIODS.iter().map(|(words, _)| *words).chain(["appupdates.exclude.other"]);
    button.choices(periods.map(|words| t(words).into()).collect(), chosen, move |app, cx, i| {
        let who = who(app);
        if let Some((_, days)) = PERIODS.get(i) {
            exclude(app, who, *days);
        } else {
            app.pages.app_updates.asking = Some(Asking { who, typed: String::new() });
            cx.focus("appupdates-days");
        }
    })
}

/// "Until Friday 8 January", with the year once it is another one.
fn until(at: Timestamp) -> String {
    let (at, now) = (at.local(), Timestamp::now().local());
    tf!("appupdates.excluded.until", date_text(at, at.year != now.year))
}

fn how_long(asking: &Asking) -> El<'_> {
    let question = match asking.who.as_slice() {
        [(_, name)] => tf!("appupdates.exclude.ask.one", name),
        who => tf!("appupdates.exclude.ask.many", who.len()),
    };
    let typed = input("appupdates-days", &asking.typed, "", |app, _, typed| {
        if let Some(asking) = &mut app.pages.app_updates.asking {
            asking.typed = typed;
        }
    });
    let typed = field().w(90.0).pad_xy(12.0, 6.0).child(typed.label(question.clone()).on_submit(exclude_typed).grow());
    let days = asking.days();
    let answer = days.map_or_else(|| tf!("appupdates.exclude.range", MOST_DAYS), |days| until(after(days)));
    let cancel = ghost(t("appupdates.replace.cancel")).on_click(|app, _| app.pages.app_updates.asking = None);
    let answers = row()
        .gap(10.0)
        .child(typed)
        .child(text(t("appupdates.exclude.days")))
        .child(muted(answer).margin(6.0, 0.0, 6.0, 0.0))
        .child(compact(accent(t("appupdates.exclude"))).enabled(days.is_some()).on_click(exclude_typed))
        .child(compact(cancel));
    let asked = col().gap(8.0).grow().child(text(question).semibold().wrapped()).child(answers);
    banner(Tone::Info).margin(0.0, 0.0, 0.0, 0.0).child(asked)
}

fn excluded_heading<'a>(count: usize) -> El<'a> {
    let words = col()
        .gap(4.0)
        .grow()
        .child(section(t("appupdates.excluded.heading")))
        .child(faint(t("appupdates.excluded.note")).wrapped());
    let all = || compact(ghost(t("appupdates.include.all"))).on_click(|app, _| include(app, |_| true));
    row().gap(12.0).pad_xy(0.0, 10.0).child(words).when(count > 1, all)
}

fn excluded_row<'a>(app: &'a App, program: &'a ExcludedUpdate) -> El<'a> {
    let (id, name) = (&program.id, program.name.as_str());
    let update = app.pages.app_updates.rows.iter().map(|r| &r.update).find(|u| program.is(&u.id));
    let icon = app.pages.apps.by_name(name).and_then(|p| p.icon.as_ref());
    let chosen = PERIODS.iter().position(|(_, days)| days.is_none() && program.until_utc.is_none());
    fit(move |width| {
        let how_long = program.until_utc.map_or_else(|| t(FOR_GOOD).into(), until);
        let label = of(&how_long, name);
        let period = combo(how_long).w(225.0).pad_xy(12.0, 6.0).size(FONT_DETAIL).label(label);
        let (id, who) = (id.clone(), (id.clone(), program.name.clone()));
        let again = t("appupdates.include");
        let again = compact(ghost(again)).label(of(again, name)).on_click(move |app, _| include(app, |e| e.is(&id)));
        row()
            .gap(12.0)
            .pad_xy(0.0, 5.0)
            .child(programs::tile(icon, name, 24.0, 24.0))
            .child(col().gap(1.0).grow().child(text(name).semibold().color(MUTED)).child(faint(program.id.as_str())))
            // In a small window the name needs the room.
            .with(update.filter(|_| width > 760.0), versions)
            .child(with_periods(period, chosen, move |_| vec![who.clone()]))
            .child(again)
    })
}

/// Why it did not or cannot update, once: in red when it just failed, quietly when it is a refusal
/// remembered from before. And what can still be done about it, right there.
fn problem<'a>(state: &State, item: &'a Row, failure: &Failure) -> El<'a> {
    let failed = item.progress.failure().is_some();
    let (id, name) = (&item.update.id, &item.update.name);
    let act = |button: El<'a>, act: fn(&mut App, &mut Cx, &str)| {
        let id = id.clone();
        compact(button).enabled(state.run.is_none()).on_click(move |app, cx| act(app, cx, &id))
    };
    let words = text(failure.words()).size(FONT_DETAIL).wrapped().color(if failed { DANGER_TEXT } else { MUTED });
    let page = col().gap(4.0).child(words);
    // Another edition is replaced, and one winget has nothing for is reinstalled for every user.
    let pick = |replace: &'static str, reinstall: &'static str| if item.cannot { reinstall } else { replace };

    let Some(folders) = &item.replacing else {
        let replace = || act(button(t(pick("appupdates.replace", "appupdates.reinstall"))), ask_to_replace);
        let with_window = || {
            let again = |app: &mut App, cx: &mut Cx, id: &str| run(app, cx, |r| r.update.id == id, WINDOW_PREFIX);
            act(button(t("appupdates.withwindow")), again).tip(t("appupdates.withwindow.tip"))
        };
        return page.child(
            wrap()
                .gap(6.0)
                .when(item.can_replace, replace)
                .when(!item.can_replace && !item.cannot, with_window)
                .with(item.log.clone(), |log| {
                    compact(ghost(t("appupdates.openlog"))).on_click(move |app, cx| open_log(app, cx, log.clone()))
                }),
        );
    };
    let version = &item.update.available;
    let warning = if folders.is_empty() {
        tf!(pick("appupdates.replace.nodata", "appupdates.reinstall.nodata"), name, version)
    } else {
        tf!(pick("appupdates.replace.keeps", "appupdates.reinstall.keeps"), name, version, folders.join(", "))
    };
    let now = act(danger(t(pick("appupdates.replace.now", "appupdates.reinstall.now"))), replace);
    let id = id.clone();
    let cancel = compact(ghost(t("appupdates.replace.cancel"))).on_click(move |app, _| {
        if let Some(row) = row_mut(app, &id) {
            row.replacing = None;
        }
    });
    let asked = col().gap(8.0).grow().child(muted(warning).wrapped()).child(row().gap(8.0).child(now).child(cancel));
    page.child(banner(Tone::Warn).margin(0.0, 4.0, 0.0, 0.0).child(asked))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::super::apps;
    use super::super::programs::fake::{Fake, Made, failed, update};
    use super::*;

    const GIT: &str = "Maker.Git";
    const BLENDER: &str = "Maker.Blender";

    /// Git for this account, Blender for everyone, and Discord, which updates itself.
    fn three() -> Vec<AppUpdate> {
        vec![
            update("Git", "2.55", "2.56"),
            AppUpdate { for_everyone: true, ..update("Blender", "5.2", "5.3") },
            AppUpdate { explicit_only: true, ..update("Discord", "1.0", "1.1") },
        ]
    }

    /// Checked, with nothing left to update when asked again.
    fn checked(made: Made) -> (App, Cx, Fake) {
        let updates = if made.updates.is_empty() { vec![Ok(three()), Ok(vec![])] } else { made.updates };
        let (mut app, mut cx, fake) = App::on_machine(Made { updates, ..made });
        app.pages.apps = apps::State::with_programs(&[("Git", r"C:\Git"), ("Blender", r"C:\Blender")]);
        opened(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(fake.calls().is_empty() && !app.pages.app_updates.checked, "nothing is asked until the button");
        check(&mut app, &mut cx);
        cx.settle(&mut app);
        fake.calls();
        (app, cx, fake)
    }

    fn all(app: &mut App, cx: &mut Cx) {
        run(app, cx, Row::can_select, "");
        cx.settle(app);
    }

    fn row<'a>(app: &'a App, id: &str) -> &'a Row {
        app.pages.app_updates.rows.iter().find(|r| r.update.id == id).unwrap()
    }

    fn said(words: &Option<Words>) -> String {
        words.as_ref().map(|w| w()).unwrap_or_default()
    }

    fn one_result(id: &'static str, message: &str) -> Made {
        Made { results: HashMap::from([(id, failed(id, message))]), ..Default::default() }
    }

    #[test]
    fn a_check_lists_by_name_and_leaves_out_what_updates_itself() {
        let (app, _, _) = checked(Made::default());
        let state = &app.pages.app_updates;
        assert_eq!(state.rows.iter().map(|r| r.update.name.as_str()).collect::<Vec<_>>(), ["Blender", "Git"]);
        assert!(state.rows.iter().all(|r| r.selected) && !state.checking);
    }

    #[test]
    fn a_check_that_fails_says_so_and_keeps_what_was_there() {
        let no_network = nostos_core::Error::other("no network");
        let (mut app, mut cx, _) = checked(Made { updates: vec![Ok(three()), Err(no_network)], ..Default::default() });
        check(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(said(&app.pages.app_updates.error), "Could not check for updates: no network");
        assert_eq!(app.pages.app_updates.rows.len(), 2);
    }

    #[test]
    fn only_what_is_ticked_is_updated_and_each_goes_into_history() {
        let (mut app, mut cx, fake) = checked(Made::default());
        find(&mut app.pages.app_updates.rows, BLENDER).unwrap().selected = false;
        run(&mut app, &mut cx, |r| r.selected && r.can_select(), "");
        check(&mut app, &mut cx);
        assert!(!app.pages.app_updates.checking, "not while something is being updated");
        cx.settle(&mut app);
        assert_eq!(fake.calls(), [GIT, "list"]);
        assert_eq!(fake.made().recorded, ["app-update Maker.Git Git 2.56"]);
        assert_eq!((&row(&app, GIT).progress, row(&app, GIT).selected), (&Progress::Done, false));
        assert_eq!(said(&app.pages.app_updates.notice), "Done: 1 updated.");
        assert!(app.pages.app_updates.run.is_none() && row(&app, BLENDER).can_select());
    }

    #[test]
    fn a_failure_stays_ticked_and_can_be_tried_with_the_installers_window() {
        let (mut app, mut cx, fake) = checked(one_result(GIT, "in use:tail.exe"));
        all(&mut app, &mut cx);
        assert_eq!(fake.calls(), [format!("apart {BLENDER}").as_str(), GIT, "list"]);
        let git = row(&app, GIT);
        assert_eq!(git.problem(), Some(&Failure::InUse("tail.exe".into())));
        assert!(git.selected && git.can_select() && !git.can_replace);
        let notice = said(&app.pages.app_updates.notice);
        assert_eq!(notice, "1 updated, 1 failed. The reason is under each one that failed.");

        fake.made().results.clear();
        run(&mut app, &mut cx, |r| r.update.id == GIT, WINDOW_PREFIX);
        cx.settle(&mut app);
        assert_eq!(fake.calls()[0], "window:Maker.Git");
        assert_eq!(row(&app, GIT).progress, Progress::Done);
    }

    #[test]
    fn what_winget_refuses_is_remembered_and_only_offered_to_be_reinstalled() {
        let updates = vec![Ok(three()), Ok(three())];
        let made = Made { updates, folders: vec![r"C:\Data\Git"], ..one_result(GIT, "notapplicable") };
        let (mut app, mut cx, fake) = checked(made);
        all(&mut app, &mut cx);
        assert!(fake.made().refused.contains(&"Maker.Git@2.56".to_string()));

        check(&mut app, &mut cx);
        cx.settle(&mut app);
        let git = row(&app, GIT);
        assert!(git.cannot && git.can_replace && !git.selected && !git.can_select());
        assert_eq!((git.problem(), &git.progress), (Some(&Failure::NotApplicable), &Progress::Waiting));

        // Asked twice: the first click only shows what it costs.
        fake.calls();
        fake.made().results.clear();
        fake.made().updates = vec![Ok(vec![])];
        replace(&mut app, &mut cx, GIT);
        ask_to_replace(&mut app, &mut cx, GIT);
        cx.settle(&mut app);
        assert_eq!(row(&app, GIT).replacing.as_deref(), Some([r"C:\Data\Git".to_string()].as_slice()));
        assert!(fake.calls().is_empty());
        replace(&mut app, &mut cx, GIT);
        cx.settle(&mut app);
        assert_eq!(
            fake.calls(),
            ["close Git", r"aside C:\Data\Git", "replace:Maker.Git", "close Git", "back 1", "list"]
        );
        assert_eq!(said(&app.pages.app_updates.notice), r"Git: your data is back where it was (C:\Data\Git).");
        assert!(!fake.made().refused.contains(&"Maker.Git@2.56".to_string()), "solved, so forgotten");
    }

    #[test]
    fn data_in_use_stops_a_reinstall_before_anything_is_removed() {
        for (locked, stuck) in [(true, false), (false, true)] {
            let made = Made { folders: vec![r"C:\Data"], locked, stuck, ..one_result(GIT, "technology") };
            let (mut app, mut cx, fake) = checked(made);
            all(&mut app, &mut cx);
            fake.calls();
            fake.made().results.clear();
            ask_to_replace(&mut app, &mut cx, GIT);
            cx.settle(&mut app);
            replace(&mut app, &mut cx, GIT);
            cx.settle(&mut app);
            let state = &app.pages.app_updates;
            if locked {
                assert_eq!(fake.calls(), ["close Git", r"aside C:\Data"]);
                assert_eq!(row(&app, GIT).problem(), Some(&Failure::FolderInUse(r"C:\Data".into())));
                assert!(row(&app, GIT).can_replace && state.run.is_none());
            } else {
                assert!(
                    said(&state.error)
                        .starts_with(r"Some data could not be put back yet and is safe here: C:\Data.saved")
                );
            }
        }
    }

    #[test]
    fn after_the_old_version_is_gone_trying_again_only_installs() {
        let (mut app, mut cx, fake) = checked(one_result(GIT, "notapplicable"));
        all(&mut app, &mut cx);
        let steps = [
            ("removed:busy", "replace:Maker.Git", Failure::Removed(Box::new(Failure::Busy))),
            ("busy", "apart install:Maker.Git", Failure::Busy),
            ("busy", "apart install:Maker.Git", Failure::Busy),
        ];
        for (message, expected, failure) in steps {
            fake.calls();
            fake.made().results.insert(GIT, failed(GIT, message));
            ask_to_replace(&mut app, &mut cx, GIT);
            cx.settle(&mut app);
            replace(&mut app, &mut cx, GIT);
            cx.settle(&mut app);
            assert!(fake.calls().contains(&expected.to_string()), "{expected}");
            assert_eq!(row(&app, GIT).problem(), Some(&failure));
            assert!(!row(&app, GIT).can_select(), "an update would find nothing to update");
        }
    }

    #[test]
    fn an_update_that_changed_nothing_failed_unless_the_files_are_already_that_new() {
        for files in [None, Some("2.56.0")] {
            let made = Made { updates: vec![Ok(three()), Ok(three())], files, ..Default::default() };
            let (mut app, mut cx, fake) = checked(made);
            run(&mut app, &mut cx, |r| r.update.id == GIT, "");
            cx.settle(&mut app);
            let git = row(&app, GIT);
            assert_eq!(git.files_version.as_deref(), files);
            let recorded = fake.made().recorded[0].clone();
            if files.is_none() {
                assert_eq!(git.problem(), Some(&Failure::NoChange("2.55".into())));
                assert!(recorded.contains("still version 2.55"), "History does not call it done: {recorded}");
                continue;
            }
            assert_eq!((&git.progress, recorded.as_str()), (&Progress::Done, "app-update Maker.Git Git 2.56"));
            check(&mut app, &mut cx);
            cx.settle(&mut app);
            assert!(app.pages.app_updates.rows.iter().all(|r| r.update.id != GIT), "not offered again");
        }
    }

    fn who(ids: &[&str]) -> Vec<Named> {
        ids.iter().map(|id| (id.to_string(), id.replace("Maker.", ""))).collect()
    }

    fn excluded(app: &App) -> Vec<(&str, bool)> {
        app.settings.excluded_updates.iter().map(|e| (e.name.as_str(), e.until_utc.is_none())).collect()
    }

    #[test]
    fn what_is_excluded_is_not_updated_with_the_rest_until_it_is_included_again() {
        let (mut app, mut cx, fake) = checked(Made::default());
        exclude(&mut app, who(&["maker.GIT"]), Some(7));
        let week = app.settings.excluded_updates[0].until_utc.unwrap().since(Timestamp::now()).as_secs();
        assert!((604_700..=604_800).contains(&week), "{week}");
        assert!(row(&app, GIT).excluded && !row(&app, GIT).can_select());
        all(&mut app, &mut cx);
        assert_eq!(fake.calls(), [format!("apart {BLENDER}").as_str(), "list"]);

        include(&mut app, |e| e.is(GIT));
        assert!(row(&app, GIT).can_select() && row(&app, GIT).selected && excluded(&app).is_empty());
        all(&mut app, &mut cx);
        assert_eq!(fake.calls(), [GIT, "list"]);
    }

    #[test]
    fn several_are_excluded_at_once_and_a_new_check_leaves_them_out() {
        let (mut app, mut cx, _) = checked(Made { updates: vec![Ok(three())], ..Default::default() });
        exclude(&mut app, who(&[GIT, BLENDER]), None);
        assert_eq!(excluded(&app), [("Blender", true), ("Git", true)]);
        // Another length of time takes the place of the first.
        exclude(&mut app, who(&[GIT]), Some(1));
        assert_eq!(excluded(&app), [("Blender", true), ("Git", false)]);
        check(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(app.pages.app_updates.rows.iter().all(|r| r.excluded && !r.can_select()));
        include(&mut app, |_| true);
        assert!(app.pages.app_updates.rows.iter().all(Row::can_select));
    }

    #[test]
    fn an_exclusion_whose_time_is_up_is_forgotten() {
        let (mut app, mut cx, _) = checked(Made::default());
        exclude(&mut app, who(&[GIT, BLENDER]), Some(1));
        app.settings.excluded_updates[1].until_utc = Some(Timestamp::now());
        assert!(row(&app, GIT).excluded);
        opened(&mut app, &mut cx);
        assert_eq!(excluded(&app), [("Blender", false)]);
        assert!(row(&app, GIT).can_select() && row(&app, BLENDER).excluded);
    }

    #[test]
    fn any_number_of_days_can_be_typed() {
        let (mut app, mut cx, _) = checked(Made::default());
        for (typed, days) in
            [("45", Some(45)), (" 1 ", Some(1)), ("", None), ("0", None), ("-3", None), ("3651", None), ("soon", None)]
        {
            let asking = Asking { who: who(&[GIT]), typed: typed.into() };
            assert_eq!(asking.days(), days, "{typed}");
            app.pages.app_updates.asking = Some(asking);
            exclude_typed(&mut app, &mut cx);
            assert_eq!(app.pages.app_updates.asking.is_none(), days.is_some(), "still asking after {typed}");
            assert_eq!(excluded(&app).len(), usize::from(days.is_some()), "{typed}");
            include(&mut app, |_| true);
        }
    }

    #[test]
    fn data_left_aside_by_a_crash_is_put_back_and_said() {
        let (app, _, _) = checked(Made { recovered: vec![r"C:\Data"], ..Default::default() });
        let notice = said(&app.pages.app_updates.notice);
        assert_eq!(notice, r"Put back data from a reinstall that did not finish: C:\Data");
    }

    #[test]
    fn a_reinstall_closes_the_program_meant_and_not_one_named_a_little_like_it() {
        let (mut app, _, _) = App::on_machine(Made::default());
        app.pages.apps = apps::State::with_programs(&[("Steam", ""), ("Git version 2.55", "")]);
        for (name, found) in [("steam", Some("Steam")), ("SteamVR", None), ("Git", Some("Git version 2.55"))] {
            assert_eq!(installed(&app, name).map(|a| a.name).as_deref(), found, "{name}");
        }
        assert_eq!(exactly(&app, "Git"), None);
    }
}
