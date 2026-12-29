//! The pages of checks: what is wrong or worth a look, why it matters and what helps. One page
//! over five sets of rules.

mod repair;
pub mod watch;

use std::collections::VecDeque;
use std::ops::{Index, IndexMut};

use nostos_apps::backup_probe;
use nostos_checks::date::DateOnly;
use nostos_checks::system_check::health_history::HealthHistory;
use nostos_checks::system_check::network_checks::{self, SpeedTestResult};
use nostos_checks::system_check::problem_checks::{self, RepairReport};
use nostos_checks::system_check::system_checks::{
    self, ALLOWED_SETTINGS, CheckAction, CheckActionKind, CheckResult, CheckStatus,
};
use nostos_checks::system_check::system_facts::{DriveFacts, SystemFacts};
use nostos_checks::system_check::{privacy_checks, security_checks};
use nostos_core::{Cancel, Result, Timestamp, localization, paths};
use nostos_machine::system_check::system_probe;
use nostos_net::network::{network_probe, speed_test};
use nostos_sys::process;

use crate::activity::Begin;
use crate::app::{App, Tab};
use crate::backends::Backend;
use crate::changes::Change;
use crate::kit::*;
use crate::startup::watch_control;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckPage {
    System,
    Problems,
    Network,
    Security,
    Privacy,
}

impl CheckPage {
    /// What the keys of its texts begin with.
    fn prefix(self) -> &'static str {
        match self {
            Self::System => "check",
            Self::Problems => "problems",
            Self::Network => "network",
            Self::Security => "security",
            Self::Privacy => "privacy",
        }
    }

    fn text(self, name: &str) -> String {
        t(&format!("{}.{name}", self.prefix())).to_string()
    }

    fn failure_text(self, why: &str) -> String {
        tf!(&format!("{}.test.failed", self.prefix()), why)
    }

    fn tab(self) -> Tab {
        match self {
            Self::System => Tab::SystemCheck,
            Self::Problems => Tab::Problems,
            Self::Network => Tab::Network,
            Self::Security => Tab::Security,
            Self::Privacy => Tab::Privacy,
        }
    }

    fn evaluate(self, facts: &SystemFacts) -> Vec<CheckResult> {
        let today = DateOnly::today();
        match self {
            Self::System => system_checks::evaluate(facts, today),
            Self::Problems => problem_checks::evaluate(facts, today),
            Self::Network => network_checks::evaluate(facts, today),
            Self::Security => security_checks::evaluate(facts, today),
            Self::Privacy => privacy_checks::evaluate(facts, today),
        }
    }

    /// The tweak a row's button applies right here. On the System check and Security pages, and
    /// for a tweak with more to it, the button only leads to the tweak.
    fn applies(self, row: &Row) -> Option<&'static str> {
        let action = row.result.action.filter(|a| a.kind == CheckActionKind::ShowTweak)?;
        let here = matches!(action.label_key, "check.action.turnoff" | "check.action.fix");
        (here && !matches!(self, Self::System | Self::Security)).then_some(action.target)
    }
}

#[derive(Default)]
pub struct States {
    pages: [State; 5],
    /// What the System check read last.
    system: SystemFacts,
    speed: Option<SpeedTestResult>,
    repair: Option<RepairReport>,
    pub watch: watch::State,
}

impl States {
    pub fn system_drive(&self) -> Option<&DriveFacts> {
        self.system.drives.as_ref()?.iter().find(|d| d.is_system)
    }
}

impl Index<CheckPage> for States {
    type Output = State;

    fn index(&self, page: CheckPage) -> &State {
        &self.pages[page as usize]
    }
}

impl IndexMut<CheckPage> for States {
    fn index_mut(&mut self, page: CheckPage) -> &mut State {
        &mut self.pages[page as usize]
    }
}

#[derive(Default)]
pub struct State {
    pub rows: Vec<Row>,
    /// When all of it was last read. Rows can be there before that.
    checked_at: Option<Timestamp>,
    work: Option<Work>,
    /// Why the last test did not finish.
    failure: Option<String>,
}

pub struct Row {
    pub result: CheckResult,
    /// Names what the row is about, so that it is found again after the next check.
    key: u64,
    open: bool,
}

/// What a page is busy with.
enum Work {
    Reading,
    /// A test, with the key of the step it is at.
    Testing(Option<String>),
    Applying(&'static str),
}

impl State {
    pub fn has_checked(&self) -> bool {
        self.checked_at.is_some()
    }

    pub fn is_working(&self) -> bool {
        self.work.is_some()
    }

    pub fn count(&self, status: CheckStatus) -> usize {
        self.rows.iter().filter(|r| r.result.status == status).count()
    }

    fn row_mut(&mut self, key: u64) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.key == key)
    }
}

impl Row {
    pub fn title(&self) -> String {
        t(&self.result.title_key()).to_string()
    }
}

// ------------------------------------------------------------------- reading

pub fn opened(app: &mut App, cx: &mut Cx, page: CheckPage) {
    ensure_checked(app, cx, page);
    if page == CheckPage::Problems {
        watch::look(app, cx);
    }
}

/// Reads the page when that has not been done yet.
pub fn ensure_checked(app: &mut App, cx: &mut Cx, page: CheckPage) {
    if !app.pages.checks[page].has_checked() {
        check(app, cx, page);
    }
}

fn check(app: &mut App, cx: &mut Cx, page: CheckPage) {
    let (live, may_write, watching) = (app.live, app.may_write(), app.settings.watch_enabled());
    let checks = &mut app.pages.checks;
    if checks[page].work.is_some() {
        return;
    }
    checks[page].work = Some(Work::Reading);
    checks[page].failure = None;
    let (speed, repair) = (checks.speed, checks.repair.clone());
    let caption = tf!("check.activity", page.text("heading"));
    let task = app.begin(cx, caption, Begin::reading(page.tab()));
    cx.spawn_progress(
        move |progress| match page {
            _ if !live => SystemFacts::default(),
            CheckPage::System => read_system(may_write, |early| progress.send(early.clone())),
            CheckPage::Problems => SystemFacts { problems: Some(watch::read(watching, repair)), ..Default::default() },
            CheckPage::Network => SystemFacts { network: Some(network_probe::read(speed)), ..Default::default() },
            CheckPage::Security => system_probe::read_security(),
            CheckPage::Privacy => system_probe::read_privacy(),
        },
        |app, _, early| show_early(app, early),
        move |app, cx, facts| {
            app.end(cx, task);
            loaded(app, cx, page, facts);
        },
    );
}

fn read_system(may_write: bool, early: impl FnOnce(&SystemFacts)) -> SystemFacts {
    let mut facts = system_probe::read(|| Some(backup_probe::read()), early);
    let today = DateOnly::today();
    let drives = facts.drive_health.as_deref().unwrap_or_default();
    let batteries = facts.batteries.as_deref().unwrap_or_default();
    let add = |h: HealthHistory| h.with_drives(today, drives).with_batteries(today, batteries);
    let path = paths::health_history_path();
    let history = if may_write { HealthHistory::update(&path, add) } else { add(HealthHistory::read(&path)) };
    facts.history = Some(history);
    facts
}

/// Everything but the drives' health, which takes longest. What was known of it stays until the
/// new answer is there, so nothing comes and goes in between.
fn show_early(app: &mut App, mut facts: SystemFacts) {
    let last = &mut app.pages.checks.system;
    facts.drive_health = last.drive_health.take();
    facts.history = last.history.take();
    let mut results = CheckPage::System.evaluate(&facts);
    if facts.drive_health.is_none() {
        results.retain(|r| r.id != "storage.health");
    }
    app.pages.checks[CheckPage::System].show(results);
    app.pages.checks.system = facts;
}

fn loaded(app: &mut App, cx: &mut Cx, page: CheckPage, facts: SystemFacts) {
    let checks = &mut app.pages.checks;
    let state = &mut checks[page];
    state.work = None;
    state.checked_at = Some(Timestamp::now());
    state.show(page.evaluate(&facts));
    match page {
        CheckPage::System => checks.system = facts,
        CheckPage::Problems => watch::loaded(app, cx, facts.problems),
        _ => {}
    }
}

impl State {
    /// A row keeps being open or closed, but what has become a problem opens.
    fn show(&mut self, results: Vec<CheckResult>) {
        let old = std::mem::take(&mut self.rows);
        for result in results {
            let mut key = hash(format!("{} {:?} {:?}", result.id, result.args.get(3), result.args.first()));
            while self.rows.iter().any(|r| r.key == key) {
                key = key.wrapping_add(1);
            }
            let is_problem = result.status == CheckStatus::Problem;
            let open = match old.iter().find(|r| r.key == key) {
                Some(old) => old.open || (is_problem && old.result.status != CheckStatus::Problem),
                None => is_problem,
            };
            self.rows.push(Row { result, key, open });
        }
    }
}

// ------------------------------------------------------- what the buttons do

fn act(app: &mut App, cx: &mut Cx, page: CheckPage, key: u64) {
    let Some(row) = app.pages.checks[page].rows.iter().find(|r| r.key == key) else { return };
    if let Some(tweak) = page.applies(row) {
        return apply(app, cx, page, [tweak].into());
    }
    let Some(action) = row.result.action else { return };
    match action.kind {
        CheckActionKind::ShowTweak => app.show_tweak(cx, action.target),
        CheckActionKind::RunTest => {
            if let Some(test) = Test::of(action.target) {
                run_test(app, cx, test);
            }
        }
        CheckActionKind::OpenPage => {
            if let Some(tab) = page_of(action.target) {
                app.open(cx, tab);
            }
        }
        CheckActionKind::OpenSettings | CheckActionKind::OpenWeb => {
            if app.live && may_open(&action) {
                cx.spawn(move || process::open(action.target), |_, _, _| {});
            }
        }
    }
}

/// Only what a check can name on purpose, whatever else ends up in a target.
fn may_open(action: &CheckAction) -> bool {
    match action.kind {
        CheckActionKind::OpenSettings => ALLOWED_SETTINGS.contains(&action.target),
        CheckActionKind::OpenWeb => action.target.starts_with("https://"),
        _ => false,
    }
}

fn page_of(target: &str) -> Option<Tab> {
    use problem_checks::pages;
    Some(match target {
        pages::CLEANUP => Tab::Cleanup,
        pages::CHECK => Tab::SystemCheck,
        pages::STARTUP => Tab::Startup,
        pages::UPDATES => Tab::Updates,
        pages::NETWORK => Tab::Network,
        _ => return None,
    })
}

/// Every tweak a row of the page would apply, once.
fn applicable(page: CheckPage, state: &State) -> VecDeque<&'static str> {
    let mut tweaks = VecDeque::new();
    for tweak in state.rows.iter().filter_map(|r| page.applies(r)) {
        if !tweaks.contains(&tweak) {
            tweaks.push_back(tweak);
        }
    }
    tweaks
}

/// Applies them one after another, as if each had been switched on on its own page, and then looks
/// at what has become of it.
fn apply(app: &mut App, cx: &mut Cx, page: CheckPage, tweaks: VecDeque<&'static str>) {
    if app.pages.checks[page].work.is_none() {
        apply_next(app, cx, page, tweaks);
    }
}

fn apply_next(app: &mut App, cx: &mut Cx, page: CheckPage, mut tweaks: VecDeque<&'static str>) {
    let Some(tweak) = tweaks.pop_front() else {
        app.pages.checks[page].work = None;
        return check(app, cx, page);
    };
    app.pages.checks[page].work = Some(Work::Applying(tweak));
    app.change_tweak_then(cx, tweak, Change::Apply, move |app, cx| apply_next(app, cx, page, tweaks));
}

/// What only runs when asked for, because it takes long or changes something.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Test {
    Speed,
    Repair,
    /// Installs the watcher or takes it away.
    Watcher(bool),
}

/// What a test leaves behind for the next reading of its page.
#[derive(Default)]
struct Findings {
    speed: Option<SpeedTestResult>,
    repair: Option<RepairReport>,
}

impl Test {
    fn of(target: &str) -> Option<Self> {
        match target {
            "speed" => Some(Self::Speed),
            "repair" => Some(Self::Repair),
            _ => None,
        }
    }

    fn page(self) -> CheckPage {
        if self == Self::Speed { CheckPage::Network } else { CheckPage::Problems }
    }

    fn run(self, backend: Option<&dyn Backend>, say: &dyn Fn(String)) -> Result<Findings> {
        let mut found = Findings::default();
        match self {
            Self::Speed => {
                let step = |step| say(format!("network.test.{}", format!("{step:?}").to_lowercase()));
                found.speed = Some(speed_test::run(&step, &Cancel::new())?);
            }
            Self::Repair => found.repair = Some(repair::run(backend, say)),
            Self::Watcher(true) => watch::install()?,
            Self::Watcher(false) => {
                watch_control::remove();
            }
        }
        Ok(found)
    }
}

/// Installs the watcher or takes it away.
pub fn set_watcher(app: &mut App, cx: &mut Cx, on: bool) {
    run_test(app, cx, Test::Watcher(on));
}

/// Runs it, and reads the page again afterwards.
fn run_test(app: &mut App, cx: &mut Cx, test: Test) {
    let page = test.page();
    let state = &mut app.pages.checks[page];
    if state.work.is_some() {
        return;
    }
    state.work = Some(Work::Testing(None));
    state.failure = None;
    let task = app.begin(cx, page.text("test.activity"), Begin::reading(page.tab()));
    let (live, backend) = (app.live, app.backend.clone());
    cx.spawn_progress(
        move |progress| match live {
            true => test.run(backend.as_deref(), &|step| progress.send(step)),
            false => Ok(Findings::default()),
        },
        move |app, _, step| app.pages.checks[page].work = Some(Work::Testing(Some(step))),
        move |app, cx, result| {
            app.end(cx, task);
            tested(app, cx, test, result);
        },
    );
}

fn tested(app: &mut App, cx: &mut Cx, test: Test, result: Result<Findings>) {
    let page = test.page();
    let checks = &mut app.pages.checks;
    checks[page].work = None;
    let found = match result {
        Ok(found) => found,
        Err(e) => {
            let why = e.to_string();
            checks[page].failure = Some(why.clone());
            // Started from another page, or left since: that one does not show it.
            if app.tab != page.tab() {
                app.say_problem(page.failure_text(&why));
            }
            return;
        }
    };
    if found.speed.is_some() {
        checks.speed = found.speed;
    }
    if let Some(report) = found.repair {
        let switched = report.steps.iter().any(|(step, _)| step == repair::SWITCH_DNS);
        checks.repair = Some(report);
        if switched {
            app.reload_or_say(cx, |_, _| {});
        }
    }
    if let Test::Watcher(on) = test {
        app.settings.watch_in_background = Some(on);
        app.save_settings();
    }
    check(app, cx, page);
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App, page: CheckPage) -> El<'_> {
    let state = &app.pages.checks[page];
    let has_panel = page == CheckPage::Problems && app.pages.checks.watch.status().is_some();
    let body = if state.rows.is_empty() && !has_panel {
        let busy = state.work.as_ref().map(|work| {
            row().gap(12.0).justify(Align::Center).child(ring(22.0)).child(muted(work_text(app, page, work)))
        });
        col().grow().margin(0.0, 40.0, 0.0, 0.0).each(busy)
    } else {
        let first = usize::from(has_panel);
        let key = move |i: usize| if i < first { 0 } else { state.rows[i - first].key };
        let build = move |i: usize| match i < first {
            true => watch::view(app).margin(0.0, 0.0, 0.0, 8.0),
            false => row_view(page, state, &state.rows[i - first]),
        };
        let name = format!("check.{}", page.prefix());
        list(&name, state.rows.len() + first, 84.0, key, build).margin(4.0, 0.0, 4.0, 4.0).grow()
    };
    panel()
        .pad_ltrb(10.0, 14.0, 10.0, 10.0)
        .child(head(app, page, state))
        .with(state.failure.as_ref(), |why| {
            let words = text(page.failure_text(why));
            banner(Tone::Bad).margin(14.0, 0.0, 14.0, 12.0).child(words.wrapped().color(DANGER_TEXT).grow())
        })
        .child(body)
}

fn work_text(app: &App, page: CheckPage, work: &Work) -> String {
    match work {
        Work::Reading | Work::Testing(None) => {
            localization::get_or(&format!("{}.checking", page.prefix()), t("check.checking")).to_string()
        }
        Work::Testing(Some(step)) => format!("{}…", t(step).trim_end_matches('…')),
        Work::Applying(id) => tf!("activity.applying", app.tweak(id).map_or(*id, |row| row.title())),
    }
}

fn head<'a>(app: &'a App, page: CheckPage, state: &'a State) -> El<'a> {
    let (problems, considers) = (state.count(CheckStatus::Problem), state.count(CheckStatus::Consider));
    let summary = || match problems + considers {
        0 => tf!("check.allgood", state.rows.len()),
        _ => tf!("check.summary", problems, considers, state.count(CheckStatus::Good)),
    };
    // Said beside the name, so that nothing below it moves when a check begins or ends.
    let name = row().gap(10.0).min_h(26.0).child(title(page.text("heading")));
    let name = match &state.work {
        Some(work) if !state.rows.is_empty() => name.child(ring(16.0)).child(muted(work_text(app, page, work))),
        None if state.has_checked() => name.child(chip(summary(), Tone::Neutral)),
        _ => name,
    };
    let words = col().gap(4.0).max_w(940.0).grow().child(name);
    let words = words.child(muted(page.text("blurb")).wrapped().line_height(22.0));

    let idle = state.work.is_none();
    let tweaks = applicable(page, state);
    let every = format!("{}.fixall", page.prefix());
    let every = if localization::get_or(&every, "").is_empty() { "check.turnoffall".into() } else { every };
    let large = |button: El<'a>, side: f32| button.pad_xy(side, 11.0).size(FONT_LEAD);
    let buttons = row()
        .gap(8.0)
        .justify(Align::End)
        .when(state.has_checked() && !tweaks.is_empty(), || {
            large(button(tf!(&every, tweaks.len())), 18.0)
                .enabled(idle)
                .on_click(move |app, cx| apply(app, cx, page, applicable(page, &app.pages.checks[page])))
        })
        .child(
            large(accent(t(if state.has_checked() { "check.again" } else { "check.run" })), 24.0)
                .enabled(idle)
                .on_click(move |app, cx| check(app, cx, page)),
        );
    let checked = state.checked_at.map(|at| tf!("check.lastchecked", localization::regional(at.local(), "t")));
    let side = col().gap(6.0).child(buttons).child(faint(checked.unwrap_or_default()).align_self(Align::End));
    row()
        .align(Align::Start)
        .gap(20.0)
        .margin(14.0, 2.0, 14.0, 16.0)
        .child(row().align(Align::Start).grow().child(words))
        .child(side)
}

fn row_view<'a>(page: CheckPage, state: &'a State, line: &'a Row) -> El<'a> {
    let (result, key) = (&line.result, line.key);
    let (word, tint, edge, color) = match result.status {
        CheckStatus::Problem => ("check.status.problem", DANGER_TINT, DANGER_STROKE, DANGER_TEXT),
        CheckStatus::Consider => ("check.status.consider", WARNING_TINT, WARNING_STROKE, WARNING_TEXT),
        CheckStatus::Good => ("check.status.good", SUCCESS_TINT, Color::NONE, SUCCESS),
        CheckStatus::Unknown => ("check.status.unknown", SURFACE_HOVER, Color::NONE, MUTED),
    };
    let word = text(t(word)).size(FONT_LABEL).bold().color(color).text_align(Align::Center);
    let status = stack().min_w(92.0).pad_xy(10.0, 3.0).radius(PILL).bg(tint).border(edge).margin(0.0, 2.0, 0.0, 0.0);

    let args = result.words();
    let words = col()
        .gap(3.0)
        .grow()
        .child(text(line.title()).size(FONT_LEAD).semibold().wrapped())
        .child(muted(localization::format(&result.finding_key(), &args)).wrapped().line_height(21.0));
    let toggle = ghost(t(if line.open { "check.less" } else { "check.more" })).min_w(112.0).on_click(move |app, _| {
        if let Some(row) = app.pages.checks[page].row_mut(key) {
            row.open = !row.open;
        }
    });
    let changes = page.applies(line).is_some() || result.action.is_some_and(|a| a.kind == CheckActionKind::RunTest);
    let buttons = row()
        .gap(6.0)
        .with(result.action, |action| {
            button(t(action.label_key))
                .enabled(state.work.is_none() || !changes)
                .on_click(move |app, cx| act(app, cx, page, key))
        })
        .child(toggle);

    let part = |name: &'static str, words: String| {
        col().gap(3.0).child(section(t(name))).child(text(words).wrapped().line_height(22.0))
    };
    let fix = result.fix_key();
    let fix = (!localization::get_or(&fix, "").is_empty()).then(|| localization::format(&fix, &args));
    let body = col().grow().child(row().gap(16.0).child(words).child(buttons)).when(line.open, || {
        inset()
            .gap(10.0)
            .margin(0.0, 12.0, 0.0, 0.0)
            .child(part("check.why.label", t(&result.why_key()).to_string()))
            .with(fix, |fix| part("check.fix.label", fix))
    });
    let edge = if matches!(result.status, CheckStatus::Problem | CheckStatus::Consider) { edge } else { STROKE_SOFT };
    let line = row().align(Align::Start).gap(16.0).child(status.child(word)).child(body);
    card().pad_xy(16.0, 14.0).border(edge).margin(0.0, 0.0, 0.0, 8.0).child(line)
}

#[cfg(test)]
impl States {
    /// As if the page had been read with these results.
    pub fn made_up(&mut self, page: CheckPage, results: Vec<CheckResult>) {
        self[page].checked_at = Some(Timestamp::now());
        self[page].show(results);
    }
}

#[cfg(test)]
mod tests {
    use nostos_checks::system_check::network_checks::{NetworkFacts, TcpStackFacts};
    use nostos_checks::system_check::problem_checks::{ProblemFacts, WatchStatus};
    use nostos_checks::system_check::system_facts::DriveHealth;
    use nostos_checks::watch::problems::{Problem, problem_kinds};

    use super::*;
    use crate::testing::tweak;

    fn result(id: &str, status: CheckStatus) -> CheckResult {
        CheckResult { id: id.into(), status, outcome: "x".into(), args: vec![], action: None }
    }

    fn open_rows(state: &State) -> Vec<&str> {
        state.rows.iter().filter(|r| r.open).map(|r| r.result.id.as_str()).collect()
    }

    fn key_of(app: &App, page: CheckPage, id: &str) -> u64 {
        app.pages.checks[page].rows.iter().find(|r| r.result.id == id).unwrap().key
    }

    fn network(auto_tuning: &str, congestion: &str) -> SystemFacts {
        let tcp = TcpStackFacts {
            auto_tuning: Some(auto_tuning.into()),
            congestion_provider: Some(congestion.into()),
            rss: Some(true),
            ..Default::default()
        };
        SystemFacts { network: Some(NetworkFacts { tcp: Some(tcp), ..Default::default() }), ..Default::default() }
    }

    #[test]
    fn a_page_is_read_when_it_is_first_opened_and_then_only_when_asked() {
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        app.open(&mut cx, Tab::Security);
        assert!(!app.pages.checks[CheckPage::Security].has_checked());
        cx.settle(&mut app);
        let checked = app.pages.checks[CheckPage::Security].checked_at;
        assert!(checked.is_some() && !app.activity.is_running());

        app.open(&mut cx, Tab::Home);
        app.open(&mut cx, Tab::Security);
        assert!(app.pages.checks[CheckPage::Security].work.is_none());
        check(&mut app, &mut cx, CheckPage::Security);
        assert!(app.pages.checks[CheckPage::Security].work.is_some());
        cx.settle(&mut app);
        assert!(app.pages.checks[CheckPage::Security].checked_at > checked);
    }

    #[test]
    fn problems_open_by_themselves_and_every_other_row_stays_as_it_was_left() {
        use CheckStatus::*;
        let mut state = State::default();
        state.show(vec![result("a", Problem), result("b", Good), result("c", Consider)]);
        assert_eq!(open_rows(&state), ["a"]);
        state.rows[0].open = false;
        state.rows[1].open = true;
        state.show(vec![result("c", Problem), result("a", Problem), result("b", Good)]);
        assert_eq!(open_rows(&state), ["c", "b"], "c has only now become a problem");
    }

    #[test]
    fn rows_about_different_things_are_told_apart() {
        let about = |drive: &str| {
            let args = vec!["x".into(), 1.into(), 2.into(), drive.into()];
            CheckResult { args, ..result("storage.health", CheckStatus::Good) }
        };
        let mut state = State::default();
        state.show(vec![about("C:"), about("D:"), about("D:")]);
        state.rows[1].open = true;
        state.show(vec![about("D:"), about("C:"), about("D:")]);
        let open: Vec<_> = state.rows.iter().map(|r| r.open).collect();
        assert_eq!(open, [true, false, false]);
    }

    #[test]
    fn everything_but_the_drives_health_shows_early_and_what_was_known_of_it_stays() {
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        let health = |app: &App| {
            let rows = &app.pages.checks[CheckPage::System].rows;
            rows.iter().filter(|r| r.result.id == "storage.health").count()
        };
        show_early(&mut app, SystemFacts::default());
        assert!(!app.pages.checks[CheckPage::System].rows.is_empty());
        assert_eq!(health(&app), 0, "not a row that says it cannot be read");
        assert!(!app.pages.checks[CheckPage::System].has_checked());

        let drives = vec![DriveHealth { letters: "C:".into(), ..Default::default() }; 2];
        let facts = SystemFacts { drive_health: Some(drives), ..Default::default() };
        loaded(&mut app, &mut cx, CheckPage::System, facts);
        assert_eq!(health(&app), 2);
        show_early(&mut app, SystemFacts::default());
        assert_eq!(health(&app), 2);
    }

    #[test]
    fn one_button_applies_every_fix_as_a_tweak_and_looks_again() {
        const FIXES: [&str; 2] = ["network.tcp-autotuning-normal", "network.congestion-cubic"];
        let page = CheckPage::Network;
        let (mut app, mut cx, fake) = App::with_tweaks(FIXES.map(tweak).into());
        loaded(&mut app, &mut cx, page, network("restricted", "ctcp"));
        assert_eq!(applicable(page, &app.pages.checks[page]), FIXES);
        let tweaks = applicable(page, &app.pages.checks[page]);
        apply(&mut app, &mut cx, page, tweaks.clone());
        apply(&mut app, &mut cx, page, tweaks);
        cx.settle(&mut app);
        let applied: Vec<_> = fake.made().calls.iter().filter(|c| c.starts_with("apply")).cloned().collect();
        assert_eq!(applied, FIXES.map(|id| format!("apply {id}")));
        assert!(app.pages.checks[page].work.is_none());
        assert!(applicable(page, &app.pages.checks[page]).is_empty(), "the page has been read again");
    }

    #[test]
    fn a_button_leads_to_the_page_or_the_tweak_it_is_about() {
        let (mut app, mut cx, fake) = App::with_tweaks(vec![tweak("shell.game-mode")]);
        let low = Problem::new(problem_kinds::DISK_LOW, Timestamp::now(), None, ["C:", "12"]);
        let facts = ProblemFacts { problems: vec![low], ..Default::default() };
        loaded(&mut app, &mut cx, CheckPage::Problems, SystemFacts { problems: Some(facts), ..Default::default() });
        let key = key_of(&app, CheckPage::Problems, "problem.disk.low");
        act(&mut app, &mut cx, CheckPage::Problems, key);
        assert_eq!(app.tab, Tab::Cleanup);

        let action =
            CheckAction { kind: CheckActionKind::ShowTweak, target: "shell.game-mode", label_key: "check.action.fix" };
        let row = CheckResult { action: Some(action), ..result("windows.gamemode", CheckStatus::Consider) };
        app.pages.checks.made_up(CheckPage::System, vec![row]);
        let key = key_of(&app, CheckPage::System, "windows.gamemode");
        act(&mut app, &mut cx, CheckPage::System, key);
        assert_eq!(app.tab, Tab::Tweaks);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["scan"], "the cleanup page looks, and nothing is changed");
    }

    #[test]
    fn only_known_settings_pages_and_secure_addresses_are_opened() {
        let action = |kind, target| CheckAction { kind, target, label_key: "" };
        let settings = CheckActionKind::OpenSettings;
        assert!(may_open(&action(settings, "ms-settings:storagesense")));
        assert!(!may_open(&action(settings, "calc.exe")));
        assert!(may_open(&action(CheckActionKind::OpenWeb, "https://www.nvidia.com")));
        assert!(!may_open(&action(CheckActionKind::OpenWeb, "http://www.nvidia.com")));
        assert!(!may_open(&action(CheckActionKind::ShowTweak, "https://www.nvidia.com")));
    }

    #[test]
    fn a_result_is_kept_for_the_next_reading_and_a_failure_is_told_beside_the_old_rows() {
        let page = CheckPage::Network;
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        loaded(&mut app, &mut cx, page, network("normal", "cubic"));
        run_test(&mut app, &mut cx, Test::Speed);
        check(&mut app, &mut cx, page);
        assert!(matches!(app.pages.checks[page].work, Some(Work::Testing(None))), "one thing at a time");

        tested(&mut app, &mut cx, Test::Speed, Err(nostos_core::Error::other("offline")));
        let state = &app.pages.checks[page];
        assert_eq!(state.failure.as_deref(), Some("offline"));
        assert!(state.work.is_none() && !state.rows.is_empty());
        assert!(app.status().unwrap().is_problem, "another page is on screen, so it is told there too");

        let speed = SpeedTestResult { down_mbps: 268.0, ..Default::default() };
        tested(&mut app, &mut cx, Test::Speed, Ok(Findings { speed: Some(speed), repair: None }));
        assert_eq!(app.pages.checks.speed, Some(speed));
        assert!(app.pages.checks[page].failure.is_none() && app.pages.checks[page].work.is_some());
    }

    #[test]
    fn installing_or_removing_the_watcher_is_remembered_once_it_is_done() {
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        set_watcher(&mut app, &mut cx, true);
        set_watcher(&mut app, &mut cx, false);
        assert_eq!(app.settings.watch_in_background, None);
        cx.settle(&mut app);
        assert_eq!(app.settings.watch_in_background, Some(true));
        assert!(app.pages.checks[CheckPage::Problems].has_checked());
        set_watcher(&mut app, &mut cx, false);
        cx.settle(&mut app);
        assert_eq!(app.settings.watch_in_background, Some(false));
    }

    #[test]
    fn the_watchers_figures_are_read_again_only_while_somebody_looks() {
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        let facts = ProblemFacts { watch: WatchStatus::On, ..Default::default() };
        app.tab = Tab::Problems;
        loaded(&mut app, &mut cx, CheckPage::Problems, SystemFacts { problems: Some(facts), ..Default::default() });
        let waits = |app: &App| app.pages.checks.watch.is_waiting();
        cx.fire_timers(&mut app);
        assert!(waits(&app));
        app.tab = Tab::Home;
        cx.fire_timers(&mut app);
        assert!(!waits(&app));
        app.open(&mut cx, Tab::Problems);
        assert!(waits(&app));
    }
}
