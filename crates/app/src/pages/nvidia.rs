//! The NVIDIA driver's profiles: what each stores, where every value comes from, and the few
//! settings worth suggesting. Every change is written down before the driver is touched, and is
//! undone here, from the history or with everything else.

mod driver;
mod settings;
mod suggestions;
mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nostos_core::engine::Outcome;
use nostos_core::ipc::ChangeResult;
use nostos_core::journal::Outstanding;
use nostos_core::tweak::Options;
use nostos_core::{Error, Result};
use nostos_games::nvidia::driver_profiles::{BASE_PROFILE_NAME, DriverProfile};
use nostos_games::nvidia::driver_setting_labels as labels;
use nostos_tweaks::native::driver_app_tweak::{DriverAppTweak, NameProblem};
use nostos_tweaks::native::driver_setting_tweak::DriverSettingTweak;

use super::app_made::{self, Said};
use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::backends::Backend;
use crate::kit::*;
use driver::{Driver, Game, Installed};
use settings::{Known, Row, Show};
use suggestions::{InForce, Suggestion};

pub use view::view;

#[derive(Default)]
pub struct State {
    /// `None` until there is a reason to ask it.
    driver: Option<Arc<dyn Driver>>,
    /// Why this PC has no such page. Found out soon after the start.
    unavailable: Option<String>,
    /// There is no driver on this PC at all.
    missing: bool,
    loaded: bool,
    loading: bool,
    said: Option<Said>,

    profiles: Vec<ProfileRow>,
    filter: String,
    /// Also those for games this PC does not have.
    shows_all: bool,
    /// Places in `profiles` of those in the list.
    shown: Vec<usize>,
    selected: Option<usize>,
    /// A profile, or a program of one, to go to as soon as the profiles are known.
    wanted: Option<String>,
    creating: Option<NewProfile>,
    /// Typed, to be attached to the selected profile.
    program: String,

    known: Arc<Known>,
    outstanding: Outstanding,
    refresh_rate: Option<u32>,
    /// Counts the questions about the selected profile: only the last one's answer is shown.
    asked: u64,
    reading: bool,

    shows_settings: bool,
    editor: Editor,
    /// For the settings that are suggested, on the selected profile.
    in_force: Option<InForce>,
    frame_cap: String,
}

struct ProfileRow {
    profile: DriverProfile,
    key: u64,
    /// Its name and its programs, in lower case. A search goes through eight thousand of these.
    haystack: String,
    is_for_a_game_here: bool,
}

#[derive(Default)]
struct NewProfile {
    name: String,
    program: String,
}

/// The selected profile's settings, and the one that is open.
#[derive(Default)]
struct Editor {
    show: Show,
    filter: String,
    rows: Vec<Row>,
    shown: Vec<usize>,
    open: Option<u32>,
    value: Option<u32>,
    /// Counts instead of `value` when there is any.
    typed: String,
}

impl ProfileRow {
    fn new(profile: DriverProfile, is_for_a_game_here: bool) -> Self {
        let mut haystack = profile.name.to_lowercase();
        for program in &profile.applications {
            haystack.push('\n');
            haystack.push_str(&program.to_lowercase());
        }
        Self { key: hash(("profile", &profile.name)), profile, haystack, is_for_a_game_here }
    }

    /// Whether it is listed without being asked for. NVIDIA ships thousands for games this PC has
    /// never seen.
    fn is_relevant(&self) -> bool {
        let p = &self.profile;
        p.is_global || p.is_base || p.changed_count > 0 || !p.is_predefined || self.is_for_a_game_here
    }
}

impl State {
    fn profile(&self) -> Option<&DriverProfile> {
        self.selected.map(|i| &self.profiles[i].profile)
    }

    fn find(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        self.profiles.iter().position(|p| p.profile.name.to_lowercase() == name)
    }

    /// The profile a program belongs to. The driver allows only one.
    fn owner_of(&self, program: &str) -> Option<usize> {
        let program = program.to_lowercase();
        let has = |p: &ProfileRow| p.haystack.lines().skip(1).any(|a| a == program);
        self.profiles.iter().position(has)
    }

    fn filter_profiles(&mut self) {
        let filter = self.filter.trim().to_lowercase();
        let is_shown = |p: &ProfileRow| {
            if filter.is_empty() {
                return self.shows_all || p.is_relevant();
            }
            let is_named = || p.profile.is_global && display_name(&p.profile).to_lowercase().contains(&filter);
            p.haystack.contains(&filter) || is_named()
        };
        self.shown = self.profiles.iter().enumerate().filter(|(_, p)| is_shown(p)).map(|(i, _)| i).collect();
    }

    /// The programs of the selected profile that Nostos attached.
    fn own_programs(&self) -> impl Iterator<Item = &str> {
        let programs = self.profile().into_iter().flat_map(|p| p.applications.iter().map(move |a| (p, a)));
        let is_own =
            |(p, a): &(&DriverProfile, &String)| self.outstanding.contains(&DriverAppTweak::id_for(&p.name, a));
        programs.filter(is_own).map(|(_, a)| a.as_str())
    }

    /// Everything inherits from those two, and a program there would be matched against every game.
    fn can_attach(&self) -> bool {
        self.profile().is_some_and(|p| !p.is_global && !p.is_base)
    }

    fn is_by_nostos(&self, suggestion: &Suggestion) -> bool {
        self.profile().is_some_and(|p| {
            suggestion
                .settings
                .iter()
                .any(|(id, _)| self.outstanding.contains(&DriverSettingTweak::id_for(&p.name, *id)))
        })
    }
}

impl Editor {
    fn apply_filter(&mut self) {
        let filter = self.filter.trim();
        let rows = self.rows.iter().enumerate().filter(|(_, r)| filter.is_empty() || r.matches(filter));
        self.shown = rows.map(|(i, _)| i).collect();
        if !self.shown.iter().any(|i| Some(self.rows[*i].id()) == self.open) {
            self.go_to(None);
        }
    }

    fn row(&self) -> Option<&Row> {
        self.rows.iter().find(|r| Some(r.id()) == self.open)
    }

    fn go_to(&mut self, setting: Option<u32>) {
        self.open = setting;
        self.value = self.row().and_then(|r| r.setting.dword);
        self.typed.clear();
    }
}

fn display_name(p: &DriverProfile) -> String {
    match (p.is_global, p.is_base) {
        (true, true) => t("nvidia.profile.global").into(),
        (true, false) => tf!("nvidia.profile.globalnamed", &p.name),
        _ => p.name.clone(),
    }
}

// ------------------------------------------------------------------ reading

/// The driver to ask. Tests bring their own, or do without.
fn driver(app: &mut App) -> Option<Arc<dyn Driver>> {
    let state = &mut app.pages.nvidia;
    if app.live && state.driver.is_none() {
        state.driver = Some(Arc::new(Installed));
    }
    state.driver.clone()
}

/// Finds out whether there is a driver to show. Asked once, at the start; whether it also answers
/// is found out by asking it something.
pub fn probe(app: &mut App) {
    if let Some(driver) = driver(app) {
        app.pages.nvidia.missing = !driver.is_installed();
    }
}

/// Whether the page has anything to show on this PC.
pub fn is_available(app: &App) -> bool {
    !app.pages.nvidia.missing && app.pages.nvidia.unavailable.is_none()
}

pub fn opened(app: &mut App, cx: &mut Cx) {
    if !app.pages.nvidia.loaded && !app.pages.nvidia.loading {
        load(app, cx, |_, _| {});
    }
}

/// Goes to the NVIDIA page with one profile open: by its name, or by the file name of a program it
/// is for.
pub fn show_profile(app: &mut App, cx: &mut Cx, name: &str) {
    app.open(cx, Tab::Nvidia);
    let state = &mut app.pages.nvidia;
    state.filter = name.into();
    if state.loading || !state.loaded {
        state.wanted = Some(name.into());
    } else {
        state.filter_profiles();
        if let Some(i) = state.find(name).or_else(|| state.owner_of(name)) {
            select(app, cx, i);
            reveal_selected(&app.pages.nvidia, cx);
        }
    }
}

/// After "revert everything".
pub fn reverted(app: &mut App, cx: &mut Cx) {
    if app.pages.nvidia.loaded && is_available(app) {
        refresh(app, cx);
    }
}

fn refresh(app: &mut App, cx: &mut Cx) {
    app.pages.nvidia.said = None;
    load(app, cx, |_, _| {});
}

enum Found {
    Nothing { reason: String },
    Profiles { rows: Vec<ProfileRow>, known: Known, refresh_rate: Option<u32> },
}

/// Reads all profiles, then the selected one.
fn load(app: &mut App, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
    let Some(driver) = driver(app) else { return then(app, cx) };
    app.pages.nvidia.loading = true;
    let added = app.settings.added_games.clone();
    let task = app.begin(cx, t("nvidia.activity"), Begin::reading(Tab::Nvidia));
    cx.spawn(
        move || find(&*driver, &added),
        move |app, cx, found| {
            let state = &mut app.pages.nvidia;
            state.loading = false;
            match found {
                Ok(found) => {
                    if state.show(found) {
                        reveal_selected(state, cx);
                    }
                }
                Err(e) => state.said = Some(Said::failure(e)),
            }
            read_selected(app, cx, move |app, cx| {
                app.end(cx, task);
                then(app, cx);
            });
        },
    );
}

fn find(driver: &dyn Driver, added: &[String]) -> Result<Found> {
    if let Some(reason) = driver.unavailable() {
        return Ok(Found::Nothing { reason });
    }
    let (profiles, known, games) = std::thread::scope(|s| {
        let games = s.spawn(|| driver.games(added));
        (driver.profiles(), driver.known_settings(), games.join().unwrap_or_default())
    });
    let profiles = profiles?;
    let simple = |name: &str| name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let file = |path: &str| path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase();
    let names: HashSet<String> = games.iter().map(|g: &Game| simple(&g.name)).collect();
    // In how many profiles each of their programs is. launcher.exe is in twenty, and says nothing.
    let mut programs: HashMap<_, _> = games.iter().flat_map(|g| &g.programs).map(|p| (file(p), 0)).collect();
    for program in profiles.iter().flat_map(|p| &p.applications) {
        programs.entry(file(program)).and_modify(|n| *n += 1);
    }
    let is_here = |p: &DriverProfile| {
        names.contains(&simple(&p.name)) || p.applications.iter().any(|a| programs.get(&file(a)) == Some(&1))
    };
    let rows = profiles.into_iter().map(|p| (is_here(&p), p)).map(|(here, p)| ProfileRow::new(p, here)).collect();
    Ok(Found::Profiles { rows, known: Known::new(known?), refresh_rate: driver.refresh_rate() })
}

impl State {
    /// Returns whether another profile is selected than before.
    fn show(&mut self, found: Found) -> bool {
        self.loaded = true;
        let (rows, known, refresh_rate) = match found {
            Found::Nothing { reason } => {
                self.unavailable = Some(reason);
                return false;
            }
            Found::Profiles { rows, known, refresh_rate } => (rows, known, refresh_rate),
        };
        let before = self.profile().map(|p| p.name.clone());
        (self.profiles, self.known, self.unavailable) = (rows, Arc::new(known), None);
        if self.refresh_rate != refresh_rate || self.frame_cap.is_empty() {
            self.refresh_rate = refresh_rate;
            self.frame_cap = suggestions::usual_cap(refresh_rate);
        }
        let wanted = self.wanted.take().and_then(|name| self.find(&name).or_else(|| self.owner_of(&name)));
        let kept = || before.as_deref().and_then(|name| self.find(name));
        let global = || self.profiles.iter().position(|p| p.profile.is_global);
        self.selected = wanted.or_else(kept).or_else(global).or((!self.profiles.is_empty()).then_some(0));
        let is_another = self.profile().map(|p| &p.name) != before.as_ref();
        if is_another {
            self.program.clear();
            self.editor.go_to(None);
        }
        self.filter_profiles();
        is_another
    }
}

fn reveal_selected(state: &State, cx: &mut Cx) {
    if let Some(i) = state.selected {
        cx.reveal("nvidia-profiles", state.profiles[i].key);
    }
}

fn select(app: &mut App, cx: &mut Cx, i: usize) {
    let state = &mut app.pages.nvidia;
    if state.selected == Some(i) {
        return;
    }
    state.selected = Some(i);
    state.program.clear();
    state.editor.go_to(None);
    cx.scroll_to_top("nvidia-settings");
    read_selected(app, cx, |_, _| {});
}

/// What the driver says about the selected profile.
struct Answer {
    profile: DriverProfile,
    settings: Vec<Row>,
    in_force: InForce,
    outstanding: Outstanding,
}

fn read_selected(app: &mut App, cx: &mut Cx, then: impl FnOnce(&mut App, &mut Cx) + 'static) {
    let state = &mut app.pages.nvidia;
    let (Some(driver), Some(profile)) = (state.driver.clone(), state.profile()) else { return then(app, cx) };
    let name = profile.name.clone();
    let global = state.profiles.iter().find(|p| p.profile.is_global);
    let global = global.map_or(BASE_PROFILE_NAME, |p| &p.profile.name).to_string();
    let (show, known) = (state.editor.show, state.known.clone());
    state.asked += 1;
    state.reading = true;
    let asked = state.asked;
    cx.spawn(
        move || ask(&*driver, &name, &global, show, &known),
        move |app, cx, answer| {
            let state = &mut app.pages.nvidia;
            if state.asked == asked {
                state.reading = false;
                match answer {
                    Ok(answer) => state.show_answer(answer),
                    Err(e) => {
                        // What is there may be another profile's.
                        (state.in_force, state.editor.rows) = (None, Vec::new());
                        state.editor.apply_filter();
                        state.said = Some(Said::failure(e));
                    }
                }
            }
            then(app, cx);
        },
    );
}

fn ask(driver: &dyn Driver, name: &str, global: &str, show: Show, known: &Known) -> Result<Answer> {
    let gone = || Error::not_found(format!("The driver has no profile named '{name}' any more."));
    let profile = driver.profile(name)?.ok_or_else(gone)?;
    let outstanding = driver.outstanding();
    let settings = settings::read(driver, &profile, global, show, known, &outstanding)?;
    let ids: Vec<_> = suggestions::ALL.iter().flat_map(|s| s.settings).map(|(id, _)| *id).collect();
    let resolved = driver.resolved(name, &ids)?.into_iter();
    let in_force = resolved.map(|(id, s)| (id, s.and_then(|s| s.dword).or_else(|| known.default_of(id)))).collect();
    Ok(Answer { profile, settings, in_force, outstanding })
}

impl State {
    fn show_answer(&mut self, answer: Answer) {
        if let Some(row) = self.selected.map(|i| &mut self.profiles[i]) {
            *row = ProfileRow::new(answer.profile, row.is_for_a_game_here);
        }
        self.in_force = Some(answer.in_force);
        self.outstanding = answer.outstanding;
        self.editor.rows = answer.settings;
        self.editor.apply_filter();
        self.editor.go_to(self.editor.open);
    }
}

// ----------------------------------------------------------------- changing

enum Step {
    Apply(String, Options),
    Revert(String),
}

impl Step {
    fn set(profile: &str, setting: u32, value: String) -> Self {
        let option = (DriverSettingTweak::VALUE_OPTION.to_string(), value);
        Self::Apply(DriverSettingTweak::id_for(profile, setting), [option].into())
    }

    fn undo(profile: &str, setting: u32) -> Self {
        Self::Revert(DriverSettingTweak::id_for(profile, setting))
    }
}

/// One after the other, until one does not work.
fn take(steps: Vec<Step>, backend: &dyn Backend) -> Result<Vec<ChangeResult>> {
    let mut results = Vec::new();
    for step in steps {
        results.extend(match step {
            Step::Apply(id, options) => backend.apply(&id, &options, false),
            Step::Revert(id) => backend.revert(&id),
        }?);
        if results.last().is_none_or(|r| app_made::stops(r.outcome)) {
            break;
        }
    }
    Ok(results)
}

struct Change {
    caption: String,
    steps: Vec<Step>,
    /// Whether it makes or removes a profile, or a program on one.
    changes_profiles: bool,
    /// What to say when it worked.
    done: Box<dyn Fn() -> String>,
}

impl Change {
    fn new(caption: String, steps: Vec<Step>, done: impl Fn() -> String + 'static) -> Self {
        Self { caption, steps, changes_profiles: false, done: Box::new(done) }
    }
}

/// `worked` runs when everything is as it was wanted, before it is read again.
fn make(app: &mut App, cx: &mut Cx, change: Change, worked: impl FnOnce(&mut State) + 'static) {
    app.pages.nvidia.said = None;
    if app.backend.is_none() {
        app.pages.nvidia.said = Some(Said::error(|| t("nvidia.error.nobackend").into()));
        return;
    }
    let Change { caption, steps, changes_profiles, done } = change;
    let then = move |app: &mut App, cx: &mut Cx, task, results| {
        let all = |results: &[ChangeResult], outcome| results.iter().all(|r| r.outcome == outcome);
        let (said, is_done) = match app_made::check(results, "nvidia.error.nothing") {
            Err(error) => (error, false),
            Ok(r) if all(&r, Outcome::AlreadyApplied) => (Said::notice(|| t("nvidia.already").into()), true),
            Ok(r) if all(&r, Outcome::NothingToRevert) => (Said::notice(|| t("nvidia.nothingtoundo").into()), false),
            Ok(_) => (Said::notice(done), true),
        };
        app.pages.nvidia.said = Some(said);
        if is_done {
            worked(&mut app.pages.nvidia);
        }
        app.reload_history(cx);
        let finish = move |app: &mut App, cx: &mut Cx| app.finish(cx, task);
        if changes_profiles { load(app, cx, finish) } else { read_selected(app, cx, finish) }
    };
    app.run_alone(cx, caption, move |backend| Ok(take(steps, &**backend)), then);
}

/// Whether a change could be meant for something that is no longer, or not yet, on screen.
fn is_waiting(app: &App) -> bool {
    app.busy || app.pages.nvidia.reading || app.pages.nvidia.loading
}

/// Sets the open setting to what was typed or picked.
fn apply(app: &mut App, cx: &mut Cx) {
    if is_waiting(app) {
        return;
    }
    let state = &mut app.pages.nvidia;
    let (Some(profile), Some(row)) = (state.profile(), state.editor.row().filter(|r| r.is_editable())) else { return };
    let (id, name) = (row.id(), row.setting.name.clone());
    let typed = state.editor.typed.trim().to_string();
    let value = if typed.is_empty() { state.editor.value } else { DriverSettingTweak::parse_value(&typed) };
    let range = labels::range_of(id).filter(|_| value.is_some_and(|v| !labels::is_known_value(id, v)));
    let problem = match (value, range) {
        (None, _) if typed.is_empty() => Some(Said::error(|| t("nvidia.editor.nochoice").into())),
        (None, _) => Some(Said::error(move || tf!("nvidia.editor.badvalue", &typed))),
        (Some(v), Some((min, max))) => Some(Said::error(move || tf!("nvidia.editor.outofrange", v, min, max))),
        _ => None,
    };
    let (Some(value), None) = (value, &problem) else {
        state.said = problem;
        return;
    };
    let steps = vec![Step::set(&profile.name, id, format!("0x{value:08X}"))];
    let caption = tf!("activity.applying.one", &name);
    let done = move || tf!("nvidia.applied", &name, labels::describe(id, value));
    make(app, cx, Change::new(caption, steps, done), |_| {});
}

/// Puts back what NVIDIA has for the open setting. A change like any other: it can be undone.
fn reset(app: &mut App, cx: &mut Cx) {
    let state = &app.pages.nvidia;
    let (Some(profile), Some(row)) = (state.profile(), state.editor.row().filter(|r| r.can_reset())) else { return };
    if !is_waiting(app) {
        let steps = vec![Step::set(&profile.name, row.id(), DriverSettingTweak::RESET_VALUE.into())];
        let name = row.setting.name.clone();
        let caption = tf!("activity.applying.one", &name);
        make(app, cx, Change::new(caption, steps, move || tf!("nvidia.reset.done", &name)), |_| {});
    }
}

fn undo(app: &mut App, cx: &mut Cx) {
    let state = &app.pages.nvidia;
    let (Some(profile), Some(row)) = (state.profile(), state.editor.row()) else { return };
    if !is_waiting(app) {
        let steps = vec![Step::undo(&profile.name, row.id())];
        let name = row.setting.name.clone();
        let caption = tf!("activity.reverting.one", &name);
        make(app, cx, Change::new(caption, steps, move || tf!("nvidia.undone", &name)), |_| {});
    }
}

fn apply_suggestion(app: &mut App, cx: &mut Cx, suggestion: &'static Suggestion) {
    if is_waiting(app) {
        return;
    }
    let state = &mut app.pages.nvidia;
    let (Some(profile), Some(now)) = (state.profile(), &state.in_force) else { return };
    let cap = match suggestion.takes_cap().then(|| suggestions::read_cap(&state.frame_cap, state.refresh_rate)) {
        Some(Err(problem)) => {
            state.said = Some(problem);
            return;
        }
        cap => cap.and_then(|cap| cap.ok()),
    };
    let missing = suggestion.missing(now, cap).into_iter();
    let steps: Vec<_> = missing.map(|(id, value)| Step::set(&profile.name, id, format!("0x{value:08X}"))).collect();
    if steps.is_empty() {
        state.said = Some(Said::notice(|| t("nvidia.already").into()));
        return;
    }
    let profile = profile.clone();
    let caption = tf!("activity.applying.one", suggestion.text("title"));
    let done = move || tf!("nvidia.suggest.applied", suggestion.text("title"), display_name(&profile));
    make(app, cx, Change::new(caption, steps, done), |_| {});
}

/// Puts back those of its settings that Nostos changed; the others are somebody's own.
fn undo_suggestion(app: &mut App, cx: &mut Cx, suggestion: &'static Suggestion) {
    if is_waiting(app) {
        return;
    }
    let state = &mut app.pages.nvidia;
    let Some(profile) = state.profile() else { return };
    let own = |id: &u32| state.outstanding.contains(&DriverSettingTweak::id_for(&profile.name, *id));
    let own = suggestion.settings.iter().map(|(id, _)| *id).filter(own);
    let steps: Vec<_> = own.map(|id| Step::undo(&profile.name, id)).collect();
    if steps.is_empty() {
        state.said = Some(Said::notice(|| t("nvidia.suggest.nothingtoundo").into()));
        return;
    }
    let caption = tf!("activity.reverting.one", suggestion.text("title"));
    let done = move || tf!("nvidia.suggest.undone", suggestion.text("title"));
    make(app, cx, Change::new(caption, steps, done), |_| {});
}

fn name_problem(problem: Option<NameProblem>, name: &str) -> Option<Said> {
    let (key, name) = (format!("nvidia.name.{}", problem?.key), name.to_string());
    Some(Said::error(move || tf!(&key, &name)))
}

/// Makes the profile that was typed in, for its program.
fn create(app: &mut App, cx: &mut Cx) {
    if is_waiting(app) {
        return;
    }
    let state = &mut app.pages.nvidia;
    let Some(new) = &state.creating else { return };
    let (name, program) = (new.name.trim().to_string(), new.program.trim().to_string());
    let clash = || {
        let other = state.profiles[state.find(&name)?].profile.name.clone();
        Some(Said::error(move || tf!("nvidia.create.exists", &other)))
    };
    let problem = name_problem(DriverAppTweak::check_profile(&name), &name)
        .or_else(|| name_problem(DriverAppTweak::check_application(&program), &program))
        .or_else(clash)
        .or_else(|| state.owner_of(&program).map(|owner| state.is_taken(&program, owner)));
    if problem.is_some() {
        state.said = problem;
        return;
    }
    let option = (DriverAppTweak::CREATE_OPTION.to_string(), "true".to_string());
    let steps = vec![Step::Apply(DriverAppTweak::id_for(&name, &program), [option].into())];
    let (caption, created) = (tf!("activity.applying.one", &name), name.clone());
    let done = move || tf!("nvidia.create.done", &name, &program);
    let change = Change { changes_profiles: true, ..Change::new(caption, steps, done) };
    make(app, cx, change, |state| {
        state.creating = None;
        state.filter.clear();
        state.wanted = Some(created);
    });
}

/// Attaches the program that was typed in to the selected profile.
fn attach(app: &mut App, cx: &mut Cx) {
    if is_waiting(app) || !app.pages.nvidia.can_attach() {
        return;
    }
    let state = &mut app.pages.nvidia;
    let Some(profile) = state.profile().cloned() else { return };
    let program = state.program.trim().to_string();
    let owner = state.owner_of(&program);
    let problem = name_problem(DriverAppTweak::check_application(&program), &program).or_else(|| {
        let already = || Said::notice(|| t("nvidia.already").into());
        owner.map(|owner| if state.selected == Some(owner) { already() } else { state.is_taken(&program, owner) })
    });
    if problem.is_some() {
        state.said = problem;
        return;
    }
    let steps = vec![Step::Apply(DriverAppTweak::id_for(&profile.name, &program), Options::new())];
    let caption = tf!("activity.applying.one", &program);
    let done = move || tf!("nvidia.app.added", &program, display_name(&profile));
    make(app, cx, Change::new(caption, steps, done), |state| state.program.clear());
}

/// Takes a program off the selected profile again. When that is the one the profile was made for,
/// the others go first: undoing it removes the profile, which cannot be done while they are on it.
fn detach(app: &mut App, cx: &mut Cx, program: &str) {
    if is_waiting(app) {
        return;
    }
    let state = &app.pages.nvidia;
    let Some(profile) = state.profile().cloned() else { return };
    let id = DriverAppTweak::id_for(&profile.name, program);
    let made_the_profile = state.outstanding.get(&id).is_some_and(|s| s.data["profileExisted"] == false);
    let others = state.own_programs().filter(|p| made_the_profile && !p.eq_ignore_ascii_case(program));
    let mut steps: Vec<_> = others.map(|p| Step::Revert(DriverAppTweak::id_for(&profile.name, p))).collect();
    steps.push(Step::Revert(id));
    let key = if steps.len() > 1 { "nvidia.app.removedall" } else { "nvidia.app.removed" };
    let program = program.to_string();
    let caption = tf!("activity.reverting.one", &program);
    let done = move || tf!(key, &program, display_name(&profile));
    make(app, cx, Change { changes_profiles: true, ..Change::new(caption, steps, done) }, |_| {});
}

impl State {
    fn is_taken(&self, program: &str, owner: usize) -> Said {
        let (program, owner) = (program.to_string(), self.profiles[owner].profile.clone());
        Said::error(move || tf!("nvidia.app.taken", &program, display_name(&owner)))
    }
}
