//! Windows Update: what it has for this PC, installed from here, and how it goes about things.

use nostos_core::engine::Outcome;
use nostos_core::ipc::WindowsUpdateInstallResult;
use nostos_core::localization::{self, get_or};
use nostos_core::{Error, Result, Timestamp};
use nostos_sys::{process, tool};
use nostos_system::windows_update::windows_update_client::{self, WindowsUpdateInfo, WindowsUpdateSearch};

use crate::activity::{Begin, Task};
use crate::app::{App, Tab};
use crate::change_summary::ChangeSummary;
use crate::kit::*;
use crate::texts::catalog;
use crate::tweak_row::TweakRow;

#[derive(Default)]
pub struct State {
    /// How Windows goes about updates is on screen, rather than the updates.
    behaviour: bool,
    /// What Windows Update offered, drivers last.
    offers: Vec<Offer>,
    checked: Option<Timestamp>,
    checking: bool,
    run: Option<Run>,
    restart_pending: bool,
    /// Asked for a restart, and asked back whether that is meant.
    restart_armed: bool,
    error: Option<Words>,
    notice: Option<Words>,

    /// The single settings are shown under the cards.
    settings: bool,
    /// Those for people who know what they are doing, too.
    advanced: bool,
    /// The settings whose details are open, by tweak.
    open: Vec<String>,
}

struct Offer {
    info: WindowsUpdateInfo,
    ticked: bool,
    standing: Standing,
}

#[derive(Debug, PartialEq)]
enum Standing {
    Waiting,
    Installing,
    Installed,
    NeedsRestart,
    Failed(String),
}

/// Updates being installed, one after the other.
#[derive(Default)]
struct Run {
    count: usize,
    /// Which one it is at, and its title.
    at: usize,
    title: String,
    installed: usize,
    failed: usize,
    restart: bool,
}

impl Offer {
    /// What was installed, or is being, is nothing to tick any more.
    fn can_be_ticked(&self) -> bool {
        matches!(self.standing, Standing::Waiting | Standing::Failed(_))
    }

    /// "KB5048685 · Security Updates · Critical", without what is not known.
    fn facts(&self) -> String {
        let parts = [&self.info.kb_article, &self.info.classification, &self.info.severity];
        let known: Vec<_> = parts.into_iter().flatten().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        known.join(" · ")
    }
}

impl State {
    fn is_working(&self) -> bool {
        self.checking || self.run.is_some()
    }

    fn ticked(&self) -> impl Iterator<Item = &Offer> {
        self.offers.iter().filter(|o| o.ticked && o.can_be_ticked())
    }

    fn summary(&self) -> String {
        // One that failed is still missing.
        let missing = |o: &&Offer| !matches!(o.standing, Standing::Installed | Standing::NeedsRestart);
        let waiting = |driver| self.offers.iter().filter(missing).filter(|o| o.info.is_driver == driver).count() as i64;
        match (waiting(false), waiting(true)) {
            _ if self.checking => t("wu.checking").into(),
            _ if self.checked.is_none() => t("wu.notchecked").into(),
            (0, 0) => t("wu.uptodate").into(),
            (0, drivers) => tf!("wu.onlydrivers", drivers),
            (updates, _) => localization::plural("wu.available", updates),
        }
    }
}

// --------------------------------------------------------- searching and installing

/// Only ever on request: it contacts Microsoft and can take a minute.
fn check(app: &mut App, cx: &mut Cx) {
    let live = app.live;
    let state = &mut app.pages.updates;
    if state.is_working() {
        return;
    }
    (state.error, state.notice, state.checking) = (None, None, true);
    let task = app.begin(cx, t("wu.activity.checking"), Begin::reading(Tab::Updates));
    cx.spawn(
        move || if live { windows_update_client::search() } else { Ok(Default::default()) },
        move |app, cx, found| {
            checked(&mut app.pages.updates, found);
            app.end(cx, task);
        },
    );
}

/// Drivers are not ticked, the way Windows lists them: one from Windows Update is not always newer
/// than what the maker's own tool installed.
fn checked(state: &mut State, found: Result<WindowsUpdateSearch>) {
    state.checking = false;
    match found {
        Ok(found) => {
            let offer = |info: WindowsUpdateInfo| Offer { ticked: !info.is_driver, info, standing: Standing::Waiting };
            state.offers = found.updates.into_iter().map(offer).collect();
            state.offers.sort_by_key(|o| o.info.is_driver);
            state.restart_pending = found.reboot_pending;
            state.checked = Some(Timestamp::now());
        }
        Err(e) => state.error = Some(Box::new(move || tf!("wu.checkfailed", e.to_string()))),
    }
}

/// The service can install, and so can this program when it was started as administrator.
fn can_install(app: &App) -> bool {
    app.backend.is_some() && app.machine_scope
}

enum Step {
    Begun(usize, String),
    Done(WindowsUpdateInstallResult),
}

fn install(app: &mut App, cx: &mut Cx) {
    let Some(backend) = app.backend.clone().filter(|_| can_install(app)) else { return };
    let state = &mut app.pages.updates;
    let queue: Vec<_> = state.ticked().map(|o| (o.info.update_id.clone(), o.info.title.clone())).collect();
    if state.is_working() || queue.is_empty() {
        return;
    }
    (state.error, state.notice, state.restart_armed) = (None, None, false);
    let count = queue.len();
    state.run = Some(Run { count, title: queue[0].1.clone(), ..Default::default() });
    let task = app.begin(cx, tf!("wu.activity.installing", count), Begin::reading(Tab::Updates));
    cx.spawn_progress(
        move |progress| {
            for (i, (id, _)) in queue.into_iter().enumerate() {
                progress.send(Step::Begun(i, id.clone()));
                let result = backend.install_windows_update(&id).unwrap_or_else(|e| WindowsUpdateInstallResult {
                    update_id: id,
                    message: e.to_string(),
                    ..Default::default()
                });
                // The others would fail the same way.
                let hopeless = result.service_too_old || result.needs_administrator;
                progress.send(Step::Done(result));
                if hopeless {
                    break;
                }
            }
        },
        move |app, _, step| took_a_step(app, task, step),
        move |app, cx, ()| {
            installed(&mut app.pages.updates);
            app.end(cx, task);
            app.reload_history(cx);
        },
    );
}

fn took_a_step(app: &mut App, task: Task, step: Step) {
    let state = &mut app.pages.updates;
    let Some(run) = &mut state.run else { return };
    let id = match &step {
        Step::Begun(_, id) => id,
        Step::Done(result) => &result.update_id,
    };
    let Some(offer) = state.offers.iter_mut().find(|o| o.info.update_id == *id) else { return };
    match step {
        Step::Begun(at, _) => {
            (run.at, run.title) = (at, offer.info.title.clone());
            offer.standing = Standing::Installing;
            let words = progress_text(run);
            let count = run.count;
            app.report_progress(task, at, count, Some(words));
        }
        Step::Done(result) if result.succeeded => {
            run.installed += 1;
            run.restart |= result.reboot_required;
            offer.ticked = false;
            offer.standing = if result.reboot_required { Standing::NeedsRestart } else { Standing::Installed };
        }
        Step::Done(result) => {
            run.failed += 1;
            offer.standing = Standing::Failed(result.message);
            if result.service_too_old {
                state.error = Some(Box::new(|| t("wu.servicetooold").into()));
            } else if result.needs_administrator {
                state.error = Some(Box::new(|| t("wu.needsadmin").into()));
            }
        }
    }
}

fn installed(state: &mut State) {
    let Some(run) = state.run.take() else { return };
    state.restart_pending |= run.restart;
    if state.error.is_none() {
        state.notice = Some(Box::new(move || match (run.installed, run.failed) {
            (n, 0) if run.restart => tf!("wu.done.restart", n),
            (n, 0) => tf!("wu.done", n),
            (0, failed) => tf!("wu.done.nonefailed", failed),
            (n, failed) => tf!("wu.done.some", n, failed),
        }));
    }
}

fn progress_text(run: &Run) -> String {
    tf!("wu.progress", run.at + 1, run.count, run.title.as_str())
}

/// With a countdown and a word about who asked for it.
fn restart(app: &mut App, cx: &mut Cx) {
    app.pages.updates.restart_armed = false;
    if !app.live {
        return;
    }
    let restart = || {
        let why = "Nostos: restarting to finish installing Windows updates.";
        match tool::run_default("shutdown.exe", &["/r", "/t", "10", "/c", why]) {
            Some(result) if result.ok() => Ok(()),
            Some(result) => Err(Error::other(result.error.trim())),
            None => Err(Error::other("shutdown.exe")),
        }
    };
    cx.spawn(restart, |app, _, done| {
        if let Err(e) = done {
            app.pages.updates.error = Some(Box::new(move || tf!("wu.restartfailed", e.to_string())));
        }
    });
}

fn open_windows_settings(app: &mut App, cx: &mut Cx) {
    if app.live {
        cx.spawn(|| process::open("ms-settings:windowsupdate"), |_, _, _| {});
    }
}

// ------------------------------------------------------- how Windows goes about it

/// How much somebody needs to know before switching a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    /// Good for nearly every PC, with next to nothing given up.
    Recommended,
    /// For somebody the thing bothers, and harmless otherwise.
    Optional,
    /// Can leave a PC without updates or drivers it needed, or does nothing on most PCs.
    Advanced,
}

impl Level {
    const ALL: [Self; 3] = [Self::Recommended, Self::Optional, Self::Advanced];

    /// A tweak nobody has placed is an advanced one.
    fn of(id: &str) -> Self {
        match id {
            "update.no-auto-restart" | "update.delivery-optimization-off" => Self::Recommended,
            "update.delay-feature-updates"
            | "update.active-hours"
            | "update.store-auto-download-off"
            | "update.no-restart-notifications" => Self::Optional,
            _ => Self::Advanced,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Recommended => "updates.group.recommended",
            Self::Optional => "updates.group.optional",
            Self::Advanced => "updates.group.advanced",
        }
    }
}

/// A whole set of settings as one choice. There is none for turning updates off, and none for
/// security fixes alone: Windows ships those in one monthly update with the ordinary fixes, which
/// the third keeps while it holds back the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Default,
    Recommended,
    SecurityOnly,
}

impl Mode {
    const ALL: [Self; 3] = [Self::Default, Self::Recommended, Self::SecurityOnly];

    fn key(self) -> &'static str {
        match self {
            Self::Default => "updates.mode.default",
            Self::Recommended => "updates.mode.recommended",
            Self::SecurityOnly => "updates.mode.securityonly",
        }
    }

    /// Whether a setting is on in this mode, or `None` when that is left to the user.
    fn wants(self, id: &str) -> Option<bool> {
        match id {
            _ if self == Self::Default => Some(false),
            "update.no-auto-restart" | "update.delivery-optimization-off" => Some(true),
            "update.delay-feature-updates" | "update.delay-monthly-updates" | "stability.driver-search-off" => {
                Some(self == Self::SecurityOnly)
            }
            _ => None,
        }
    }

    /// The delays need Windows Pro. Without them the third would change drivers and little else
    /// while promising much more.
    fn is_possible(self, tweaks: &[&TweakRow]) -> bool {
        self != Self::SecurityOnly || tweaks.iter().all(|t| !t.is("update.delay-feature-updates") || t.is_applicable())
    }

    /// What would have to be switched for it.
    fn differences<'a>(self, tweaks: &[&'a TweakRow]) -> impl Iterator<Item = (&'a TweakRow, bool)> {
        let wanted = move |t: &&'a TweakRow| Some((*t, self.wants(t.id())?));
        let possible = tweaks.iter().filter(|t| t.is_applicable());
        possible.filter_map(wanted).filter(|(t, on)| *on != t.status.is_applied)
    }

    /// The one this PC is set to, if it is any of them.
    fn current(tweaks: &[&TweakRow]) -> Option<Self> {
        let fits = |m: &Self| !tweaks.is_empty() && m.is_possible(tweaks) && m.differences(tweaks).next().is_none();
        Self::ALL.into_iter().find(fits)
    }
}

/// The tweaks about Windows Update, the safest first. They are filed under several categories,
/// and are the same rows the tweaks page shows.
fn settings(app: &App) -> Vec<&TweakRow> {
    let mut tweaks: Vec<_> = app.tweaks.iter().filter(|t| t.is_windows_update() && !t.is_retired()).collect();
    tweaks.sort_by_key(|t| (t.risk(), t.id().to_lowercase()));
    tweaks
}

fn needs_admin(tweaks: &[&TweakRow]) -> bool {
    tweaks.iter().any(|t| t.needs_admin())
}

fn use_mode(app: &mut App, cx: &mut Cx, mode: Mode) {
    let tweaks = settings(app);
    if !mode.is_possible(&tweaks) || needs_admin(&tweaks) {
        return;
    }
    let changes: Vec<_> = mode.differences(&tweaks).map(|(t, on)| (t.id().to_string(), t.options(), on)).collect();
    app.run_alone(
        cx,
        tf!("activity.applying", t(mode.key())),
        move |backend| {
            let mut results = Vec::new();
            for (id, options, on) in &changes {
                results.extend(if *on { backend.apply(id, options, false)? } else { backend.revert(id)? });
            }
            Ok(results)
        },
        move |app, cx, task, results| {
            let count = |wanted: &[Outcome]| results.iter().filter(|r| wanted.contains(&r.outcome)).count();
            let kept = count(&[Outcome::NothingToRevert]);
            let failed = count(&[Outcome::Failed, Outcome::RolledBack, Outcome::Unverified]);
            app.report(move || {
                if kept > 0 && failed == 0 {
                    let why = t("updates.mode.kept.detail").to_string();
                    ChangeSummary::new(tf!("updates.mode.kept", kept), Some(why), false)
                } else {
                    ChangeSummary::for_many(&results, t(mode.key()))
                }
            });
            app.reload_or_say(cx, move |app, cx| app.finish(cx, task));
        },
    );
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.updates;
    let tab = |key, behaviour| {
        sub_tab(t(key), state.behaviour == behaviour).on_click(move |app, _| app.pages.updates.behaviour = behaviour)
    };
    let tabs = sub_track().child(tab("wu.tab.updates", false)).child(tab("wu.tab.behaviour", true));
    let head = col()
        .gap(4.0)
        .margin(14.0, 2.0, 14.0, 18.0)
        .child(title(t("updates.heading")))
        .child(muted(t("updates.blurb")).wrapped().line_height(22.0))
        .child(row().margin(0.0, 12.0, 0.0, 0.0).child(tabs));
    let body = if state.behaviour {
        scroll("updates.behaviour", behaviour(app))
    } else {
        scroll("updates.list", updates(app))
    };
    panel().pad_ltrb(10.0, 14.0, 10.0, 10.0).child(head).child(body.grow())
}

/// A strip with a sentence in it, and room for buttons.
fn strip<'a>(tone: Tone, words: impl Into<std::borrow::Cow<'a, str>>) -> El<'a> {
    let words = muted(words).wrapped().color(TEXT).grow();
    nostos_ui::theme::banner(tone).margin(0.0, 0.0, 0.0, 0.0).gap(12.0).child(words)
}

fn updates(app: &App) -> El<'_> {
    let state = &app.pages.updates;
    let body = if state.checking {
        let words = muted(t("wu.checking.long")).wrapped().text_align(Align::Center);
        hero().child(ring(30.0).align_self(Align::Center)).child(words)
    } else if let Some(at) = state.checked {
        results(app, at)
    } else {
        let check = accent(t("wu.check")).pad_xy(34.0, 14.0).size(FONT_LEAD).on_click(check);
        let settings = ghost(t("wu.opensettings")).on_click(open_windows_settings);
        hero()
            .child(text(t("wu.hero.title")).size(FONT_LEAD).semibold().wrapped().text_align(Align::Center))
            .child(muted(t("wu.hero.text")).wrapped().line_height(21.0).text_align(Align::Center))
            .child(check.align_self(Align::Center).margin(0.0, 8.0, 0.0, 0.0))
            .child(settings.align_self(Align::Center))
    };
    col()
        .gap(12.0)
        .margin(4.0, 0.0, 4.0, 4.0)
        .with(state.error.as_ref(), |words| strip(Tone::Bad, words()))
        .with(state.notice.as_ref(), |words| strip(Tone::Info, words()))
        .child(body)
}

/// A card that is all there is to see, with its words in the middle.
fn hero<'a>() -> El<'a> {
    card().pad_xy(28.0, 40.0).gap(14.0)
}

/// What was found and when, and the buttons, which go below that where it is narrow.
fn results_head(app: &App, checked: Timestamp, narrow: bool) -> El<'_> {
    let state = &app.pages.updates;
    let at = checked.local();
    let at = tf!("wu.checked", format!("{:02}:{:02}", at.hour, at.minute));
    let heading = row().gap(10.0).child(section(t("wu.heading"))).child(chip(state.summary(), Tone::Neutral));
    let (idle, count) = (!state.is_working(), state.ticked().count());
    let buttons = row()
        .gap(8.0)
        .child(ghost(t("wu.opensettings")).on_click(open_windows_settings))
        .child(button(t("wu.check.again")).enabled(idle).on_click(check))
        .when(!state.offers.is_empty(), || {
            accent(tf!("wu.install", count)).enabled(idle && count > 0 && can_install(app)).on_click(install)
        });
    let head = if narrow { col() } else { row() };
    head.gap(12.0).child(col().gap(3.0).grow().child(heading).child(faint(at))).child(buttons)
}

fn results(app: &App, checked: Timestamp) -> El<'_> {
    let state = &app.pages.updates;
    let rows = |drivers: bool| {
        let offers = state.offers.iter().filter(move |o| o.info.is_driver == drivers);
        offers.map(offer).collect::<Vec<_>>()
    };
    let drivers = rows(true);
    card()
        .pad_xy(18.0, 14.0)
        .gap(10.0)
        .child(fit(move |width| results_head(app, checked, width < 760.0)))
        .with(state.run.as_ref(), |run| {
            let done = run.at as f32 / run.count as f32;
            let bar = progress((run.count > 1).then_some(done)).h(3.0);
            col().gap(6.0).child(bar).child(muted(progress_text(run)).wrapped())
        })
        .when(app.backend.is_some() && !app.machine_scope && !state.offers.is_empty(), || {
            strip(Tone::Warn, t("wu.needsadmin"))
        })
        .when(state.restart_pending, || restart_strip(state))
        .child(col().each(rows(false)))
        .when(!drivers.is_empty(), || {
            col()
                .gap(4.0)
                .child(section(t("wu.drivers.heading")).margin(0.0, 6.0, 0.0, 0.0))
                .child(faint(t("wu.drivers.note")).wrapped())
                .each(drivers)
        })
}

/// In two steps: a restart closes every other program, which no stray click should do.
fn restart_strip(state: &State) -> El<'_> {
    let arm = |armed| move |app: &mut App, _: &mut Cx| app.pages.updates.restart_armed = armed;
    if state.restart_armed {
        strip(Tone::Warn, t("wu.restart.confirm"))
            .child(danger(t("wu.restart.now")).on_click(restart))
            .child(ghost(t("wu.restart.cancel")).on_click(arm(false)))
    } else {
        let ask = ghost(t("wu.restart")).enabled(!state.is_working()).on_click(arm(true));
        strip(Tone::Warn, t("wu.restart.pending")).child(ask)
    }
}

fn offer(o: &Offer) -> El<'_> {
    let state = match &o.standing {
        Standing::Waiting => None,
        Standing::Installing => Some(("wu.state.installing", Tone::Accent)),
        Standing::Installed => Some(("wu.state.installed", Tone::Good)),
        Standing::NeedsRestart => Some(("wu.state.restart", Tone::Warn)),
        Standing::Failed(_) => Some(("wu.state.failed", Tone::Bad)),
    };
    let facts = o.facts();
    let failure = if let Standing::Failed(why) = &o.standing { Some(why) } else { None };
    let words = col()
        .gap(2.0)
        .grow()
        .child(text(o.info.title.as_str()).wrapped())
        // Every driver would only say that it is one.
        .when(!facts.is_empty() && !o.info.is_driver, || faint(facts))
        .with(failure, |why| faint(why).wrapped().color(DANGER_TEXT));
    let line = if o.can_be_ticked() {
        let id = o.info.update_id.clone();
        check_of(words, o.ticked).on_click(move |app, _| {
            if let Some(o) = app.pages.updates.offers.iter_mut().find(|o| o.info.update_id == id) {
                o.ticked = !o.ticked;
            }
        })
    } else {
        let mark =
            if o.standing == Standing::Installing { ring(18.0) } else { icon(icons::CHECK, 14.0).color(SUCCESS) };
        let mark = stack().w(20.0).h(20.0).justify(Align::Center).child(mark.align_self(Align::Center));
        row().gap(11.0).child(mark).child(words)
    };
    let hover = Paint::default().bg(SURFACE_HOVER);
    line.align(Align::Start)
        .key(&o.info.update_id)
        .pad_xy(8.0, 7.0)
        .margin(-8.0, 0.0, -8.0, 0.0)
        .radius(CORNER_CONTROL)
        .hover(if o.can_be_ticked() { hover } else { Paint::default() })
        .tip(o.info.description.as_str())
        .with(state, |(key, tone)| chip(t(key), tone))
}

fn behaviour(app: &App) -> El<'_> {
    let state = &app.pages.updates;
    let tweaks = settings(app);
    let page = col().gap(18.0).margin(4.0, 0.0, 4.0, 4.0);
    let stance = faint(t("updates.stance")).wrapped().margin(10.0, 0.0, 10.0, 0.0);
    if tweaks.is_empty() {
        return page.child(muted(t("updates.empty")).text_align(Align::Center)).child(stance);
    }
    let blocked = needs_admin(&tweaks);
    let current = Mode::current(&tweaks);
    let note = match current {
        None => Some(t("updates.mode.custom").into()),
        Some(_) => {
            let own = |t: &&&TweakRow| t.shows_as_applied() && Mode::Recommended.wants(t.id()).is_none();
            let extra = tweaks.iter().filter(own).count();
            (extra > 0).then(|| tf!("updates.mode.extra", extra))
        }
    };
    let cards = Mode::ALL.map(|m| mode_card(m, current == Some(m), m.is_possible(&tweaks), !blocked && !app.busy));
    let fold = ghost(t(if state.settings { "updates.fold.hide" } else { "updates.switches.show" }))
        .align_self(Align::Start)
        .on_click(|app, _| app.pages.updates.settings ^= true);
    page.when(blocked, || strip(Tone::Warn, t("updates.needsadmin")))
        .child(grid(3).gap(12.0).each(cards))
        .with(note, |note: String| muted(note).wrapped().margin(10.0, 0.0, 10.0, 0.0))
        .child(row().child(fold))
        .when(state.settings, || {
            let groups = Level::ALL.into_iter().filter_map(|level| {
                let rows: Vec<_> = tweaks.iter().copied().filter(|t| Level::of(t.id()) == level).collect();
                (!rows.is_empty()).then(|| group(state, level, rows))
            });
            col().gap(22.0).each(groups)
        })
        .child(stance)
}

fn mode_card<'a>(mode: Mode, current: bool, possible: bool, ready: bool) -> El<'a> {
    let key = mode.key();
    let own = |part: &str| localization::get_or(&format!("{key}.{part}"), "").to_string();
    let points = ["1", "2", "3"].map(|n| {
        let words = text(own(n)).wrapped().line_height(20.0).grow();
        row().align(Align::Start).margin(0.0, 3.0, 0.0, 3.0).child(muted("•").w(16.0)).child(words)
    });
    let words = col()
        .gap(6.0)
        .grow()
        .child(
            wrap()
                .gap(8.0)
                .child(title(t(key)).wrapped())
                .when(mode == Mode::Recommended, || chip(t("updates.mode.suggested"), Tone::Good)),
        )
        .child(muted(own("line")).wrapped().line_height(21.0))
        .child(col().margin(0.0, 8.0, 0.0, 0.0).each(points));
    let state = |words: &'a str| text(words).semibold().text_align(Align::Center);
    let end = if current {
        state(t("updates.mode.current")).color(SUCCESS)
    } else if possible {
        accent(t("updates.mode.use")).h(40.0).enabled(ready).on_click(move |app, cx| use_mode(app, cx, mode))
    } else {
        state(t("updates.mode.needspro")).color(MUTED).wrapped()
    };
    let end = stack().h(40.0).justify(Align::Center).margin(0.0, 18.0, 0.0, 0.0).child(end);
    card().pad_xy(18.0, 16.0).apply_if(current, |c| c.border(SUCCESS)).child(words).child(end)
}

fn group<'a>(state: &'a State, level: Level, rows: Vec<&'a TweakRow>) -> El<'a> {
    let key = level.key();
    let folds = level == Level::Advanced;
    let shown = !folds || state.advanced;
    let words = col()
        .gap(3.0)
        .grow()
        .child(text(t(key)).size(FONT_LEAD).semibold())
        .child(muted(get_or(&format!("{key}.note"), "")).wrapped());
    let head = row().gap(16.0).margin(10.0, 0.0, 10.0, 0.0).child(words).when(folds, || {
        let label = if shown { t("updates.fold.hide").into() } else { tf!("updates.fold.show", rows.len()) };
        ghost(label).on_click(|app, _| app.pages.updates.advanced ^= true)
    });
    let rows = rows.into_iter().filter(|_| shown).map(|t| setting(t, state.open.iter().any(|id| t.is(id))));
    col().gap(8.0).child(head).child(col().gap(6.0).each(rows))
}

/// This page's own words for a tweak. The catalog's are for comparing mechanisms; here the reader
/// wants to know what they get and what it costs.
fn said<'a>(tweak: &TweakRow, part: &str, otherwise: &'a str) -> &'a str {
    get_or(&format!("updates.set.{}.{part}", tweak.id()), otherwise)
}

fn setting(tweak: &TweakRow, open: bool) -> El<'_> {
    let name = said(tweak, "title", tweak.title());
    let words = col()
        .gap(3.0)
        .grow()
        .child(text(name).semibold().wrapped())
        .child(muted(said(tweak, "line", tweak.summary())).wrapped().line_height(20.0))
        .with(tweak.why_not_applicable().filter(|_| !tweak.is_applicable()), |why| muted(why).wrapped().color(WARNING));
    let id = tweak.id().to_string();
    // A fixed width, so the switch stays where it is when the label changes.
    let more = ghost(t(if open { "check.less" } else { "check.more" })).min_w(112.0).on_click(move |app, _| {
        let open = &mut app.pages.updates.open;
        match open.iter().position(|o| *o == id) {
            Some(i) => drop(open.remove(i)),
            None => open.push(id.clone()),
        }
    });
    let on = tweak.shows_as_applied();
    let hint = tf!(if on { "updates.hint.off" } else { "updates.hint.on" }, tweak.title());
    let id = tweak.id().to_string();
    // Only the switch switches: these change how the PC gets its updates, and a row that can be
    // read and opened should not also be one big button that does that.
    let control = if tweak.busy {
        stack().w(46.0).h(24.0).justify(Align::Center).child(ring(20.0).align_self(Align::Center))
    } else {
        switch(on, 46.0, 24.0)
    };
    let control = row()
        .pad(8.0)
        .radius(CORNER_CONTROL)
        .hover(Paint::default().bg(SURFACE_HOVER))
        .role(Role::Check(on))
        .label(name)
        .tip(hint)
        .enabled(tweak.is_interactive() || tweak.busy)
        .child(control)
        .on_click(move |app, cx| app.toggle_tweak(cx, &id));
    card()
        .key(tweak.id())
        .pad_ltrb(16.0, 12.0, 10.0, 12.0)
        .child(row().gap(10.0).child(words).child(more).child(control))
        .when(open, || details(tweak).margin(0.0, 12.0, 6.0, 0.0))
}

fn details<'a>(tweak: &'a TweakRow) -> El<'a> {
    let cost = said(tweak, "cost", "");
    let chosen = tweak.status.tweak.choices.iter().zip(&tweak.chosen).filter_map(|(c, &i)| {
        let o = c.options.get(i)?;
        Some(catalog::option_title(tweak.id(), &c.id, &o.id, &o.title))
    });
    let chosen = chosen.collect::<Vec<_>>().join(", ");
    let labelled = |label, words: El<'a>| col().gap(3.0).child(section(t(label))).child(words.wrapped());
    let (risk, evidence) = (catalog::risk(tweak.risk()), catalog::evidence(tweak.status.tweak.evidence));
    let id = tweak.id().to_string();
    let all = compact(button(t("updates.openintweaks"))).on_click(move |app, cx| app.show_tweak(cx, &id));
    inset()
        .gap(10.0)
        .when(!cost.is_empty(), || labelled("updates.cost.label", text(cost).line_height(22.0)))
        .when(!chosen.is_empty(), || labelled("updates.choice.label", text(chosen)))
        .child(
            row()
                .gap(12.0)
                .child(faint(tf!("updates.rating", tweak.title(), risk, evidence)).wrapped().grow())
                .child(all),
        )
}

#[cfg(test)]
mod tests {
    use nostos_core::engine::Outcome;
    use nostos_core::ipc::{ChangeResult, TweakStatusSummary};
    use nostos_core::localization::Language;
    use nostos_core::tweak::Risk;

    use super::*;
    use crate::testing::{FakeBackend, choice, tweak};

    fn info(id: &str, is_driver: bool) -> WindowsUpdateInfo {
        WindowsUpdateInfo {
            update_id: id.into(),
            title: format!("Update {id}"),
            kb_article: Some(format!("KB{id}")),
            classification: Some("Security Updates".into()),
            severity: Some(" ".into()),
            is_driver,
            ..Default::default()
        }
    }

    /// A PC that was offered these: the ones that begin with "d" are drivers.
    fn offered(ids: &[&str]) -> (App, Cx, FakeBackend) {
        let (mut app, cx, fake) = App::with_tweaks(Vec::new());
        let updates = ids.iter().map(|id| info(id, id.starts_with('d'))).collect();
        checked(&mut app.pages.updates, Ok(WindowsUpdateSearch { updates, reboot_pending: false }));
        (app, cx, fake)
    }

    fn answer(id: &str) -> WindowsUpdateInstallResult {
        WindowsUpdateInstallResult { update_id: id.into(), message: "refused".into(), ..Default::default() }
    }

    fn say(words: &Option<Words>) -> Option<String> {
        words.as_ref().map(|w| w())
    }

    #[test]
    fn nothing_is_asked_of_windows_update_until_the_button_is_pressed() {
        let (mut app, mut cx, _) = App::with_tweaks(Vec::new());
        app.open(&mut cx, Tab::Updates);
        assert!(!app.pages.updates.checking && !app.activity.is_running());
        assert_eq!(app.pages.updates.summary(), t("wu.notchecked"));
        check(&mut app, &mut cx);
        assert_eq!(app.pages.updates.summary(), t("wu.checking"));
        cx.settle(&mut app);
        assert!(!app.pages.updates.checking && app.pages.updates.checked.is_some());
        assert_eq!(app.pages.updates.summary(), t("wu.uptodate"));
    }

    #[test]
    fn updates_are_ticked_and_drivers_are_listed_last_and_are_not() {
        let (app, ..) = offered(&["d1", "2", "3"]);
        let state = &app.pages.updates;
        let got: Vec<_> = state.offers.iter().map(|o| (o.info.update_id.as_str(), o.ticked)).collect();
        assert_eq!(got, [("2", true), ("3", true), ("d1", false)]);
        assert_eq!(state.summary(), tf!("wu.available.many", 2));
        assert_eq!(state.offers[0].facts(), "KB2 · Security Updates");
        assert_eq!(offered(&["d1"]).0.pages.updates.summary(), tf!("wu.onlydrivers", 1));
        assert_eq!(offered(&["1"]).0.pages.updates.summary(), t("wu.available.one"));
    }

    #[test]
    fn a_search_that_fails_says_why_and_keeps_what_was_there() {
        let (mut app, mut cx, _) = offered(&["1"]);
        checked(&mut app.pages.updates, Err(Error::other("no network")));
        assert_eq!(say(&app.pages.updates.error), Some(tf!("wu.checkfailed", "no network")));
        assert_eq!(app.pages.updates.offers.len(), 1);
        check(&mut app, &mut cx);
        assert!(app.pages.updates.error.is_none());

        let mut never = State::default();
        checked(&mut never, Err(Error::other("no network")));
        assert!(never.checked.is_none(), "the page is still the button");
    }

    #[test]
    fn what_is_ticked_is_installed_one_at_a_time_and_told_apart() {
        let (mut app, mut cx, fake) = offered(&["1", "2", "3", "d4"]);
        fake.made().installs =
            vec![answer("1"), WindowsUpdateInstallResult { succeeded: true, reboot_required: true, ..answer("2") }];
        app.pages.updates.offers[2].ticked = false;
        app.pages.updates.offers[3].ticked = true;
        install(&mut app, &mut cx);
        install(&mut app, &mut cx);
        check(&mut app, &mut cx);
        assert!(!app.pages.updates.checking, "not while installing");
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, ["windows update 1", "windows update 2", "windows update d4"]);
        let state = &app.pages.updates;
        assert_eq!(state.summary(), tf!("wu.available.many", 2), "the failed one is still missing");
        let got: Vec<_> = state.offers.iter().map(|o| (&o.standing, o.ticked)).collect();
        let failed = Standing::Failed("refused".into());
        assert_eq!(
            got,
            [
                (&failed, true),
                (&Standing::NeedsRestart, false),
                (&Standing::Waiting, false),
                (&Standing::Installed, false),
            ]
        );
        assert_eq!(say(&state.notice), Some(tf!("wu.done.some", 2, 1)));
        assert!(state.restart_pending && state.run.is_none() && !app.activity.is_running());

        // What failed can be tried again.
        fake.made().installs.clear();
        install(&mut app, &mut cx);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls[3..], ["windows update 1"]);
        assert_eq!(say(&app.pages.updates.notice), Some(tf!("wu.done", 1)));
    }

    #[test]
    fn the_end_of_a_run_says_what_happened() {
        for (installed_, failed, restart, words) in [
            (2, 0, false, tf!("wu.done", 2)),
            (2, 0, true, tf!("wu.done.restart", 2)),
            (0, 2, false, tf!("wu.done.nonefailed", 2)),
            (1, 2, true, tf!("wu.done.some", 1, 2)),
        ] {
            let run = Some(Run { installed: installed_, failed, restart, ..Default::default() });
            let mut state = State { run, ..Default::default() };
            installed(&mut state);
            assert_eq!(say(&state.notice), Some(words));
        }
    }

    #[test]
    fn a_failure_the_others_would_share_ends_the_run() {
        for (result, key) in [
            (WindowsUpdateInstallResult { service_too_old: true, ..answer("1") }, "wu.servicetooold"),
            (WindowsUpdateInstallResult { needs_administrator: true, ..answer("1") }, "wu.needsadmin"),
        ] {
            let (mut app, mut cx, fake) = offered(&["1", "2"]);
            fake.made().installs = vec![result];
            install(&mut app, &mut cx);
            cx.settle(&mut app);
            assert_eq!(fake.made().calls, ["windows update 1"]);
            let state = &app.pages.updates;
            assert_eq!(say(&state.error).as_deref(), Some(t(key)));
            assert!(state.notice.is_none() && state.offers[1].standing == Standing::Waiting);
        }
    }

    #[test]
    fn a_broken_connection_is_a_failure_of_each_update() {
        let (mut app, mut cx, fake) = offered(&["1", "2"]);
        fake.made().failure = Some("the pipe broke".into());
        install(&mut app, &mut cx);
        cx.settle(&mut app);
        let state = &app.pages.updates;
        assert!(state.offers.iter().all(|o| o.standing == Standing::Failed("the pipe broke".into())));
        assert_eq!(say(&state.notice), Some(tf!("wu.done.nonefailed", 2)));
    }

    #[test]
    fn nothing_is_installed_without_the_rights_or_without_a_tick() {
        let (mut app, mut cx, fake) = offered(&["1"]);
        app.machine_scope = false;
        install(&mut app, &mut cx);
        app.machine_scope = true;
        app.pages.updates.offers[0].ticked = false;
        install(&mut app, &mut cx);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty() && app.pages.updates.run.is_none());
    }

    // ------------------------------------------------------------- the settings

    fn tagged(id: &str, risk: Risk) -> TweakStatusSummary {
        let mut status = tweak(id);
        status.tweak.tags = vec!["windows-update".into()];
        status.tweak.risk = risk;
        status
    }

    /// The settings on this page as the real catalog has them, all off.
    fn real() -> Vec<TweakStatusSummary> {
        let catalog = nostos_tweaks::catalog_factory::create_all().unwrap();
        let tagged = catalog.iter().filter(|t| t.metadata().tags.iter().any(|t| *t == "windows-update"));
        tagged
            .map(|t| {
                let m = t.metadata();
                let mut status = tweak(&m.id);
                status.tweak.title = m.title.to_string();
                status.tweak.risk = m.risk;
                status.tweak.tags = m.tags.iter().map(|t| t.to_string()).collect();
                status
            })
            .collect()
    }

    fn set(app: &mut App, on: &[&str]) {
        for t in &mut app.tweaks {
            t.status.is_applied = on.contains(&t.status.tweak.id.as_str());
        }
    }

    /// One that no card covers.
    const OWN: &str = "update.active-hours";
    const CALM: [&str; 2] = ["update.delivery-optimization-off", "update.no-auto-restart"];
    const HELD_BACK: [&str; 3] =
        ["stability.driver-search-off", "update.delay-feature-updates", "update.delay-monthly-updates"];

    fn current(app: &App) -> Option<Mode> {
        Mode::current(&settings(app))
    }

    /// What picking a card asks for, sorted.
    fn asked(app: &mut App, cx: &mut Cx, fake: &FakeBackend, mode: Mode) -> Vec<String> {
        fake.made().calls.clear();
        use_mode(app, cx, mode);
        cx.settle(app);
        assert!(!app.busy);
        let mut calls: Vec<_> = fake.made().calls.iter().filter(|c| *c != "status").cloned().collect();
        calls.sort();
        calls
    }

    #[test]
    fn only_tweaks_about_windows_update_are_here_the_safest_first() {
        let mut old = tagged("old", Risk::Safe);
        old.tweak.retired = true;
        let made = vec![tagged("z", Risk::Safe), tweak("x"), tagged("a", Risk::Risky), tagged("B", Risk::Safe), old];
        let (app, ..) = App::with_tweaks(made);
        assert_eq!(settings(&app).iter().map(|t| t.id()).collect::<Vec<_>>(), ["B", "z", "a"]);
    }

    #[test]
    fn every_setting_has_words_of_its_own_and_only_safe_ones_are_outside_advanced() {
        let (app, ..) = App::with_tweaks(real());
        let tweaks = settings(&app);
        assert!(tweaks.len() >= CALM.len() + HELD_BACK.len());
        for tweak in tweaks {
            for part in ["title", "line", "cost"] {
                let key = format!("updates.set.{}.{part}", tweak.id());
                for language in Language::ALL {
                    assert!(localization::keys(language).any(|k| k == key), "{key} in {language:?}");
                }
            }
            if Level::of(tweak.id()) != Level::Advanced {
                assert_eq!(tweak.risk(), Risk::Safe, "{}", tweak.id());
            }
        }
    }

    #[test]
    fn a_card_switches_what_it_is_about_and_leaves_the_rest() {
        let (mut app, mut cx, fake) = App::with_tweaks([real(), vec![tagged(OWN, Risk::Safe)]].concat());
        assert_eq!(current(&app), Some(Mode::Default));
        let mut wanted: Vec<_> = CALM.iter().map(|id| format!("apply {id}")).collect();
        assert_eq!(asked(&mut app, &mut cx, &fake, Mode::Recommended), wanted);
        wanted.extend(HELD_BACK.iter().map(|id| format!("apply {id}")));
        wanted.sort();
        assert_eq!(asked(&mut app, &mut cx, &fake, Mode::SecurityOnly), wanted);

        set(&mut app, &[CALM[0], CALM[1], HELD_BACK[2], OWN]);
        assert_eq!(current(&app), None, "a mix of its own");
        assert_eq!(asked(&mut app, &mut cx, &fake, Mode::Recommended), [format!("revert {}", HELD_BACK[2])]);
        set(&mut app, &[CALM[0], OWN]);
        let everything = [OWN, CALM[0]].map(|id| format!("revert {id}"));
        assert_eq!(asked(&mut app, &mut cx, &fake, Mode::Default), everything);
    }

    #[test]
    fn the_card_in_use_is_the_one_the_pc_matches() {
        let (mut app, ..) = App::with_tweaks([real(), vec![tagged(OWN, Risk::Safe)]].concat());
        set(&mut app, &[CALM[0], CALM[1], OWN]);
        assert_eq!(current(&app), Some(Mode::Recommended), "what a card has no opinion on is left out");
        set(&mut app, &[&CALM[..], &HELD_BACK[..]].concat());
        assert_eq!(current(&app), Some(Mode::SecurityOnly));
        assert_eq!(Mode::current(&[]), None);
    }

    #[test]
    fn without_windows_pro_the_third_card_cannot_be_used() {
        let (mut app, mut cx, fake) = App::with_tweaks(real());
        app.tweak_mut("update.delay-feature-updates").unwrap().status.is_applicable = false;
        assert!(!Mode::SecurityOnly.is_possible(&settings(&app)));
        assert!(asked(&mut app, &mut cx, &fake, Mode::SecurityOnly).is_empty());
        set(&mut app, &[&CALM[..], &HELD_BACK[..]].concat());
        assert_eq!(current(&app), None);
    }

    #[test]
    fn a_card_sends_the_picked_options_and_needs_the_rights() {
        let mut statuses = real();
        let days = statuses.iter_mut().find(|s| s.tweak.id == CALM[0]).unwrap();
        days.tweak.choices = vec![choice("level", &["lan", "none"])];
        let (mut app, mut cx, fake) = App::with_tweaks(statuses);
        app.tweak_mut(CALM[0]).unwrap().chosen[0] = 1;
        let calls = asked(&mut app, &mut cx, &fake, Mode::Recommended);
        assert!(calls.contains(&format!("apply {} level=none", CALM[0])), "{calls:?}");
        app.tweaks.iter_mut().for_each(|t| t.machine_scope = false);
        assert!(asked(&mut app, &mut cx, &fake, Mode::Recommended).is_empty());
    }

    #[test]
    fn what_something_else_switched_on_is_said_to_have_stayed() {
        let (mut app, mut cx, fake) = App::with_tweaks(real());
        set(&mut app, &CALM);
        fake.made().results = vec![ChangeResult::new(CALM[0], Outcome::NothingToRevert, "nothing")];
        asked(&mut app, &mut cx, &fake, Mode::Default);
        assert_eq!(app.status().unwrap().headline, tf!("updates.mode.kept", 1));
        set(&mut app, &CALM);
        fake.made().results.push(ChangeResult::new(CALM[1], Outcome::Failed, "refused"));
        asked(&mut app, &mut cx, &fake, Mode::Default);
        assert!(app.status().unwrap().is_problem);
    }
}
