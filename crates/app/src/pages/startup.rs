//! What starts with Windows, and how starting has gone. The list is what is on the machine, not
//! a catalog: whether a program should run before it was asked for only its user can say.

use std::borrow::Cow;
use std::collections::HashSet;

use nostos_checks::system_check::health_history::HealthHistory;
use nostos_checks::system_check::startup_trend::{self, StartupTrend};
use nostos_core::ipc::StartupSetResult;
use nostos_core::time::{Civil, TICKS_PER_SECOND};
use nostos_core::{Result, Timestamp, localization, paths};
use nostos_machine::services::boot_times::{self, BootKind, BootRecord, BootTimeline};
use nostos_machine::services::running_programs::{self, RunningProgram};
use nostos_machine::services::startup_items::{self, StartupItem, StartupSource};
use nostos_machine::services::{delayed_start, file_icons, shortcut_target, startup_wire};

use crate::app::App;
use crate::kit::*;
use crate::texts::admin;

#[derive(Default)]
pub struct State {
    /// What starts first, then what does not, both by name.
    rows: Vec<Row>,
    /// `None` shows every kind.
    kind: Option<Kind>,
    boot: BootTimeline,
    trend: StartupTrend,
    error: Option<Words>,
    /// The last look at the machine that was begun, and whether it is still going on.
    look: u64,
    looking: bool,
}

struct Row {
    item: StartupItem,
    icon: Option<Image>,
    running: Option<RunningProgram>,
    /// Started a minute after sign-in by a task of ours, instead of with it.
    delayed: bool,
    busy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Program,
    Task,
    Service,
}

/// Something running this much later was opened by hand, and whoever signed in this much later was
/// not waiting for the PC.
const AT_SIGN_IN: f64 = startup_trend::PLAUSIBLE_SECONDS;

/// Starts that say what is usual.
const RECENT: usize = 10;

impl Row {
    fn kind(&self) -> Kind {
        match self.item.source {
            StartupSource::TaskAtSignIn | StartupSource::TaskAtStart => Kind::Task,
            StartupSource::Service => Kind::Service,
            _ => Kind::Program,
        }
    }

    fn can_start_later(&self) -> bool {
        delayed_start::can_delay(&self.item) && (self.item.is_enabled || self.delayed)
    }

    /// Below zero for what was there before anyone signed in, `None` for what came long after.
    fn seconds_after(&self, sign_in: Option<Timestamp>) -> Option<f64> {
        let seconds = seconds_between(sign_in?, self.running.as_ref()?.start_utc?);
        (seconds < AT_SIGN_IN).then_some(seconds)
    }

    /// What it costs right now, or for one that is off where it would start from.
    fn detail(&self, sign_in: Option<Timestamp>) -> Cow<'_, str> {
        if self.delayed {
            return t("startup.later.detail").into();
        }
        if !self.item.is_enabled {
            return self.item.executable_path.as_deref().unwrap_or(&self.item.command).into();
        }
        let Some(running) = &self.running else { return t("startup.runtime.notrunning").into() };
        let memory = memory(running.memory_bytes);
        match self.seconds_after(sign_in) {
            Some(s) if s < 0.0 => tf!("startup.runtime.beforesignin", memory),
            Some(s) => tf!("startup.runtime.after", seconds(s), memory),
            None => tf!("startup.runtime.memory", memory),
        }
        .into()
    }
}

fn seconds_between(from: Timestamp, to: Timestamp) -> f64 {
    (to.0 - from.0) as f64 / TICKS_PER_SECOND as f64
}

fn seconds(value: f64) -> String {
    format!("{:.1} s", (value * 10.0).round() / 10.0)
}

fn memory(bytes: i64) -> String {
    size_text(bytes.max(1 << 20))
}

fn date_and_time(at: Civil) -> String {
    format!("{}, {:02}:{:02}", localization::date_text(at, false), at.hour, at.minute)
}

fn put_in_order(rows: &mut [Row]) {
    rows.sort_by_cached_key(|r| (!r.item.is_enabled, r.item.name.to_lowercase(), r.item.id.to_lowercase()));
}

/// How many programs start with Windows, and how many are switched off.
pub fn counts(app: &App) -> (usize, usize) {
    let rows = &app.pages.startup.rows;
    let on = rows.iter().filter(|r| r.item.is_enabled).count();
    (on, rows.len() - on)
}

// ------------------------------------------------------- reading and switching

struct Read {
    rows: Vec<Row>,
    boot: BootTimeline,
    trend: StartupTrend,
}

fn read() -> Read {
    let running = running_programs::snapshot();
    let items = startup_items::list(true);
    let mut boot = boot_times::read(40);
    let mut seen = HashSet::new();
    let programs = items.iter().filter(|i| i.is_enabled && !i.is_task_or_service()).map(|i| i.name.clone());
    let programs = programs.filter(|name| seen.insert(name.clone())).collect();
    let samples = boot_times::samples(&boot, Some(programs));
    let history = HealthHistory::update(&paths::health_history_path(), |h| h.with_boots(samples));
    boot.boots.truncate(RECENT);

    let delayed = delayed_start::delayed();
    let row = |item: StartupItem| {
        let program = match item.source {
            StartupSource::UserStartupFolder | StartupSource::MachineStartupFolder => {
                shortcut_target::read(&item.command)
            }
            _ => item.executable_path.clone(),
        };
        let icon = item.executable_path.as_deref().and_then(file_icons::try_read);
        Row {
            icon: icon.and_then(|i| Image::from_pixels(i.width, i.height, i.pixels)),
            running: running.find(program.as_deref()).cloned(),
            delayed: delayed.contains(&item.id),
            busy: false,
            item,
        }
    };
    Read {
        rows: items.into_iter().map(row).collect(),
        boot,
        trend: startup_trend::from(&history.boots, Timestamp::now()),
    }
}

pub fn reload(app: &mut App, cx: &mut Cx) {
    if !app.live {
        return;
    }
    let state = &mut app.pages.startup;
    state.look += 1;
    state.looking = true;
    let look = state.look;
    cx.spawn(read, move |app, _, read| {
        if app.pages.startup.look == look {
            loaded(app, read);
        }
    });
}

fn loaded(app: &mut App, read: Read) {
    let state = &mut app.pages.startup;
    let busy: Vec<_> = state.rows.drain(..).filter(|r| r.busy).map(|r| r.item.id).collect();
    (state.rows, state.boot, state.trend, state.looking) = (read.rows, read.boot, read.trend, false);
    for row in &mut state.rows {
        row.busy = busy.contains(&row.item.id);
    }
    put_in_order(&mut state.rows);
}

/// Switches an entry the other way. One that starts later goes back to starting at sign-in.
fn toggle(app: &mut App, cx: &mut Cx, id: &str) {
    let (backend, live, machine_scope) = (app.backend.clone(), app.live, app.machine_scope);
    let state = &mut app.pages.startup;
    let Some(row) = state.rows.iter_mut().find(|r| r.item.id == id).filter(|r| !r.busy) else { return };
    state.error = None;
    if row.delayed {
        return start_later(app, cx, id);
    }
    let Some(backend) = backend else {
        state.error = Some(Box::new(|| t("startup.error.nobackend").into()));
        return;
    };
    if row.item.is_machine_wide() && !machine_scope {
        state.error = Some(Box::new(admin::explain_machine_wide));
        return;
    }
    row.busy = true;
    let (id, enable) = (id.to_string(), !row.item.is_enabled);
    cx.spawn(
        move || {
            let answer = backend.set_startup_enabled(&id, enable);
            let now = if live { startup_wire::find(&id) } else { None };
            (id, answer, now)
        },
        |app, cx, (id, answer, now)| switched(app, cx, &id, answer, now),
    );
}

/// Shows what the machine says now, which is not always what it was asked for.
fn switched(app: &mut App, cx: &mut Cx, id: &str, answer: Result<StartupSetResult>, now: Option<StartupItem>) {
    let state = &mut app.pages.startup;
    let refusal = match answer {
        Ok(result) => (!result.ok).then_some(result.message),
        Err(e) => Some(e.to_string()),
    };
    if let Some(words) = refusal {
        state.error = Some(Box::new(move || words.clone()));
    }
    match now {
        Some(item) => {
            if let Some(row) = state.rows.iter_mut().find(|r| r.item.id == id) {
                (row.item, row.busy) = (item, false);
            }
            put_in_order(&mut state.rows);
        }
        None => state.rows.retain(|r| r.item.id != id),
    }
    if state.looking {
        // It may have looked before the switch.
        reload(app, cx);
    }
    app.reload_history(cx);
}

/// Moves a program to a minute after sign-in, or back.
fn start_later(app: &mut App, cx: &mut Cx, id: &str) {
    let live = app.live;
    let state = &mut app.pages.startup;
    let Some(row) = state.rows.iter_mut().find(|r| r.item.id == id).filter(|r| !r.busy) else { return };
    state.error = None;
    row.busy = true;
    let (id, undo) = (id.to_string(), row.delayed);
    cx.spawn(
        move || {
            let done = live
                && startup_wire::find(&id).is_some_and(|item| match undo {
                    true => delayed_start::undo(&item).unwrap_or(false),
                    false => delayed_start::start(&item),
                });
            (id, done)
        },
        |app, cx, (id, done)| {
            let state = &mut app.pages.startup;
            if let Some(row) = state.rows.iter_mut().find(|r| r.item.id == id) {
                row.busy = false;
            }
            if !done {
                state.error = Some(Box::new(|| t("startup.later.failed").into()));
            }
            reload(app, cx);
        },
    );
}

// ----------------------------------------------------- how the last start went

/// Seconds from Windows starting to signing in, unless whoever it was had walked away.
fn to_sign_in(boot: &BootRecord) -> Option<f64> {
    let seconds = boot.to_sign_in()?.as_secs_f64();
    (seconds > 0.0 && seconds < AT_SIGN_IN).then_some(seconds)
}

/// One figure of the card: what it is, the value, and what there is to know about it.
type Figure = (&'static str, String, String);

fn figures(state: &State) -> Vec<Figure> {
    let mut figures = Vec::new();
    let Some(last) = state.boot.last() else { return figures };
    if let Some(firmware) = state.boot.firmware_seconds.filter(|&s| s > 0.0 && last.kind != BootKind::Resume) {
        figures.push((t("boot.firmware"), seconds(firmware), t("boot.firmware.note").into()));
    }
    if let Some(sign_in) = to_sign_in(last) {
        figures.push((t("boot.signin"), seconds(sign_in), t("boot.signin.note").into()));
    }
    figures.push(after_sign_in(&state.rows, last));
    let times: Vec<_> = state.boot.boots.iter().filter_map(to_sign_in).collect();
    if times.len() >= 2 {
        let average = seconds(times.iter().sum::<f64>() / times.len() as f64);
        let fastest = seconds(times.iter().copied().fold(f64::INFINITY, f64::min));
        figures.push((t("boot.usual"), average.clone(), tf!("boot.average", times.len(), average, fastest)));
    }
    figures
}

fn after_sign_in(rows: &[Row], last: &BootRecord) -> Figure {
    let running: Vec<_> = rows.iter().filter(|r| r.item.is_enabled && r.running.is_some()).collect();
    let count = tf!("boot.programs.value", running.len());
    if running.is_empty() {
        return (t("boot.programs"), count, t("boot.programs.none").into());
    }
    let memory = memory(running.iter().flat_map(|r| &r.running).map(|p| p.memory_bytes).sum());
    let started = running.iter().filter_map(|r| r.seconds_after(last.sign_in_utc)).filter(|&s| s >= 0.0);
    let more = match started.max_by(f64::total_cmp) {
        Some(latest) => tf!("boot.programs.detail", memory.as_str(), seconds(latest)),
        None => tf!("boot.programs.memory", memory.as_str()),
    };
    (t("boot.programs"), format!("{count} · {memory}"), more)
}

/// This week against the weeks before, and what was added since when that is known.
fn trend_text(trend: &StartupTrend) -> Option<String> {
    let now = trend.this_week?;
    let text = match trend.before {
        None => tf!("boot.trend.week", seconds(now)),
        Some(then) if trend.slower() => tf!("boot.trend.slower", seconds(now), seconds(now - then)),
        Some(then) if trend.faster() => tf!("boot.trend.faster", seconds(now), seconds(then - now)),
        Some(_) => tf!("boot.trend.same", seconds(now)),
    };
    let new = trend.slower() && !trend.new_programs.is_empty();
    Some(if new { format!("{text} {}", tf!("boot.trend.new", trend.new_programs.join(", "))) } else { text })
}

/// What the last change to this list did, when it measurably helped.
fn proof_text(trend: &StartupTrend) -> Option<String> {
    let p = trend.proof.as_ref()?;
    let day = localization::date_text(p.changed_utc.local(), false);
    let (saved, before, after) = (seconds(p.before - p.after), seconds(p.before), seconds(p.after));
    Some(tf!("boot.proof", p.removed.join(", "), day, saved, before, after))
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let state = &app.pages.startup;
    let shown: Vec<_> = state.rows.iter().filter(|r| state.kind.is_none_or(|k| r.kind() == k)).collect();
    // Everything above the rows scrolls away with them: it is read once, the list is what is used.
    let keys: Vec<_> = std::iter::once(0).chain(shown.iter().map(|r| hash(&r.item.id))).collect();
    let build = move |i: usize| match i.checked_sub(1) {
        None => above(state),
        Some(i) => line(shown[i], state.boot.last().and_then(|b| b.sign_in_utc), app.machine_scope),
    };
    panel().pad_ltrb(14.0, 14.0, 10.0, 10.0).child(list("startup", keys.len(), 70.0, move |i| keys[i], build).grow())
}

fn above(state: &State) -> El<'_> {
    let on = state.rows.iter().filter(|r| r.item.is_enabled).count();
    let heading = row()
        .gap(10.0)
        .child(title(t("startup.heading")))
        .child(chip(tf!("startup.summary", on, state.rows.len()), Tone::Neutral));
    let blurb = muted(t("startup.blurb")).wrapped().tip(t("startup.blurb.more"));
    let refresh = ghost(t("startup.refresh")).on_click(|app, cx| {
        app.pages.startup.error = None;
        reload(app, cx);
    });
    let count = |kind| state.rows.iter().filter(|r| r.kind() == kind).count();
    let tabs = [
        (None, "startup.filter.all", state.rows.len()),
        (Some(Kind::Program), "startup.filter.programs", count(Kind::Program)),
        (Some(Kind::Task), "startup.filter.tasks", count(Kind::Task)),
        (Some(Kind::Service), "startup.filter.services", count(Kind::Service)),
    ];
    let tabs = tabs.map(|(kind, key, count)| {
        mode_tab(tf!(key, count), state.kind == kind).on_click(move |app, _| app.pages.startup.kind = kind)
    });
    col()
        .gap(12.0)
        .margin(0.0, 0.0, 0.0, 10.0)
        .child(
            row()
                .align(Align::Start)
                .gap(20.0)
                .margin(10.0, 2.0, 4.0, 0.0)
                .child(col().gap(4.0).grow().child(heading).child(blurb))
                .child(refresh),
        )
        .with(state.boot.last(), |last| boot_card(state, last))
        .child(wrap().gap(6.0).margin(4.0, 0.0, 4.0, 0.0).each(tabs))
        .with(state.error.as_ref(), |e| notice(Tone::Bad, e(), []).margin(0.0, 0.0, 0.0, 0.0))
        .when(state.rows.is_empty() && !state.looking, || {
            muted(t("startup.empty")).text_align(Align::Center).margin(0.0, 20.0, 0.0, 0.0)
        })
}

fn boot_card<'a>(state: &'a State, last: &BootRecord) -> El<'a> {
    let kind = match last.kind {
        BootKind::Full => "boot.kind.full",
        BootKind::FastStartup => "boot.kind.fast",
        BootKind::Resume => "boot.kind.resume",
    };
    let when = tf!("boot.last", date_and_time(last.windows_start_utc.local()), t(kind));
    let columns = move |width: f32| {
        let cells = figures(state).into_iter().map(|(what, value, tip)| {
            col().gap(1.0).tip(tip).child(faint(what)).child(text(value).size(FONT_TITLE).semibold())
        });
        if width < 720.0 { wrap().gap(24.0).each(cells) } else { grid(4).gap(16.0).each(cells) }
    };
    card()
        .pad_xy(18.0, 12.0)
        .gap(8.0)
        .child(row().gap(16.0).child(section(t("boot.heading")).grow()).child(faint(when)))
        .child(fit(columns))
        .when(last.kind == BootKind::FastStartup, || muted(t("boot.faststartup")).size(FONT_DETAIL).wrapped())
        .when(state.trend.points.len() >= 3, || trend_chart(&state.trend))
}

/// One bar for every start, the oldest at the left, with its figure in the tip.
fn trend_chart(trend: &StartupTrend) -> El<'_> {
    const HEIGHT: f64 = 44.0;
    let slowest = trend.points.iter().map(|p| p.seconds).fold(0.0, f64::max);
    let bars = trend.points.iter().map(|p| {
        let height = (HEIGHT * p.seconds / slowest).max(3.0) as f32;
        let bar = stack().w(8.0).h(height).radius(3.0).bg(ACCENT).align_self(Align::Start);
        let tip = tf!("boot.trend.bar", date_and_time(p.start_utc.local()), seconds(p.seconds));
        col().w(12.0).h(HEIGHT as f32).justify(Align::End).tip(tip).child(bar)
    });
    let (heading, note) = if trend.uses_ready {
        ("boot.trend.ready", "boot.trend.ready.note")
    } else {
        ("boot.trend.signin", "boot.trend.signin.note")
    };
    let said = |marked: Option<Color>, words: String| {
        let mark = marked.map(|color| dot(8.0, color).margin(0.0, 5.0, 0.0, 0.0));
        let words = muted(words).size(FONT_DETAIL).wrapped().grow();
        row().align(Align::Start).gap(6.0).each(mark).child(words)
    };
    col()
        .gap(6.0)
        .margin(0.0, 4.0, 0.0, 0.0)
        .child(stack().h(1.0).bg(STROKE_SOFT).margin(0.0, 0.0, 0.0, 4.0))
        .child(faint(tf!(heading, trend.points.len())).tip(t(note)))
        .child(row().gap(2.0).each(bars))
        .with(trend_text(trend), |words| said(trend.slower().then_some(WARNING), words))
        .with(proof_text(trend), |words| said(Some(SUCCESS), words))
}

/// The whole row is the switch.
fn line<'a>(r: &'a Row, sign_in: Option<Timestamp>, machine_scope: bool) -> El<'a> {
    let item = &r.item;
    let on = item.is_enabled;
    let dim = if on { 1.0 } else { 0.45 };
    let kind = match r.kind() {
        Kind::Program => "startup.kind.program",
        Kind::Task => "startup.kind.task",
        Kind::Service => "startup.kind.service",
    };
    let whose = t(if item.is_machine_wide() { "startup.allusers" } else { "startup.you" });
    let hint = tf!(if on { "startup.hint.turnoff" } else { "startup.hint.turnon" }, item.name.as_str());
    let words = col()
        .gap(3.0)
        .grow()
        .opacity(dim)
        .child(text(item.name.as_str()).semibold().size(FONT_LEAD))
        .child(muted(r.detail(sign_in)).size(FONT_DETAIL));
    let facts = col()
        .gap(4.0)
        .align(Align::End)
        .opacity(dim)
        .child(faint(format!("{} · {whose}", t(kind))))
        .when(item.is_machine_wide() && !machine_scope, || chip(admin::badge(), Tone::Warn));
    let picture = stack().w(32.0).h(32.0).pad(2.0).opacity(dim);
    let control = stack().w(58.0).h(32.0).justify(Align::Center).margin(6.0, 0.0, 2.0, 0.0);
    let control = control.child(if r.busy { ring(20.0).align_self(Align::Center) } else { switch(on, 58.0, 32.0) });

    let p = Paint::default();
    let id = item.id.clone();
    let later_id = item.id.clone();
    row()
        .paint(p.bg(SURFACE_FLAT))
        .hover(p.bg(nostos_ui::rgb(0x1E2537)).border(STROKE_STRONG))
        .press(p.bg(nostos_ui::rgb(0x252E44)).border(STROKE_STRONG))
        .radius(CORNER_CARD)
        .pad_xy(14.0, 12.0)
        .margin(0.0, 2.0, 0.0, 2.0)
        .gap(14.0)
        .role(Role::Check(on))
        .label(format!("{}, {}", item.name, t(kind)))
        .tip(format!("{hint}\n\n{}\n{}", item.command, item.location))
        .on_click(move |app, cx| toggle(app, cx, &id))
        .child(stack().w(3.0).h(36.0).radius(2.0).bg(if on { SUCCESS } else { Color::NONE }))
        .child(picture.each(r.icon.as_ref().map(|i| image(i, 28.0, 28.0))))
        .child(words)
        .when(r.can_start_later(), || {
            let label = t(if r.delayed { "startup.later.undo" } else { "startup.later" });
            let button = compact(ghost(label)).tip(t("startup.later.tip")).enabled(!r.busy);
            button.on_click(move |app, cx| start_later(app, cx, &later_id))
        })
        .child(facts)
        .child(control)
}

#[cfg(test)]
mod tests {
    use nostos_checks::system_check::startup_trend::StartupProof;

    use super::*;
    use crate::testing::FakeBackend;

    fn entry(name: &str, source: StartupSource, is_enabled: bool) -> StartupItem {
        StartupItem {
            id: format!("{source}:{name}"),
            name: name.into(),
            source,
            command: format!(r"C:\Games\{name}.exe -silent"),
            executable_path: Some(format!(r"C:\Games\{name}.exe")),
            is_enabled,
            location: r"HKCU\...\CurrentVersion\Run".into(),
        }
    }

    fn row(item: StartupItem) -> Row {
        Row { item, icon: None, running: None, delayed: false, busy: false }
    }

    fn steam(is_enabled: bool) -> Row {
        row(entry("Steam", StartupSource::UserRun, is_enabled))
    }

    fn signed_in() -> Timestamp {
        Timestamp::parse("2026-12-16T11:01:49Z").unwrap()
    }

    fn after(seconds: f64) -> Timestamp {
        Timestamp(signed_in().0 + (seconds * TICKS_PER_SECOND as f64) as i64)
    }

    fn running(mut row: Row, seconds_after_sign_in: Option<f64>, megabytes: i64) -> Row {
        row.running = Some(RunningProgram {
            path: row.item.executable_path.clone().unwrap_or_default(),
            start_utc: seconds_after_sign_in.map(after),
            memory_bytes: megabytes << 20,
            processes: 1,
        });
        row
    }

    fn show(app: &mut App, rows: Vec<Row>) {
        loaded(app, Read { rows, boot: BootTimeline::default(), trend: StartupTrend::default() });
    }

    fn connected(rows: Vec<Row>) -> (App, Cx, FakeBackend) {
        let (mut app, cx, fake) = App::with_tweaks(Vec::new());
        show(&mut app, rows);
        (app, cx, fake)
    }

    fn error(app: &App) -> Option<String> {
        app.pages.startup.error.as_ref().map(|e| e())
    }

    #[test]
    fn what_starts_comes_first_and_both_halves_are_by_name() {
        let of = |(name, on)| row(entry(name, StartupSource::UserRun, on));
        let rows = [("Zoom", true), ("adobe", false), ("Steam", false), ("discord", true), ("Argus", true)].map(of);
        let (app, ..) = connected(rows.into());
        let names: Vec<_> = app.pages.startup.rows.iter().map(|r| r.item.name.as_str()).collect();
        assert_eq!(names, ["Argus", "discord", "Zoom", "adobe", "Steam"]);
        assert_eq!(counts(&app), (3, 2));
    }

    #[test]
    fn a_row_says_what_it_costs_now_or_where_it_would_start_from() {
        let says = |row: Row| row.detail(Some(signed_in())).into_owned();
        assert_eq!(says(running(steam(true), Some(4.2), 212)), "Started 4.2 s after sign-in · 212 MB in use now");
        assert_eq!(says(running(steam(true), Some(-3.0), 41)), "Started before sign-in · 41 MB in use now");
        assert_eq!(says(running(steam(true), Some(3600.0), 168)), "Running · 168 MB in use now", "opened by hand");
        assert_eq!(says(running(steam(true), None, 0)), "Running · 1 MB in use now", "a service seen only by name");
        assert_eq!(says(steam(true)), "Not running right now");
        assert_eq!(says(running(steam(false), Some(4.2), 212)), r"C:\Games\Steam.exe");
        assert_eq!(says(Row { delayed: true, ..steam(false) }), "Starts a minute after sign-in");

        let mut unresolved = steam(false);
        unresolved.item.executable_path = None;
        assert_eq!(says(unresolved), r"C:\Games\Steam.exe -silent");
    }

    #[test]
    fn only_an_accounts_own_programs_can_start_later() {
        assert!(steam(true).can_start_later());
        assert!(!steam(false).can_start_later());
        assert!(Row { delayed: true, ..steam(false) }.can_start_later());
        assert!(!row(entry("x", StartupSource::MachineRun, true)).can_start_later());
        assert!(!row(entry("x", StartupSource::Service, true)).can_start_later());
    }

    #[test]
    fn a_switch_asks_once_for_the_opposite_and_shows_what_the_machine_says() {
        let (mut app, mut cx, fake) = connected(vec![steam(true)]);
        let id = app.pages.startup.rows[0].item.id.clone();
        toggle(&mut app, &mut cx, &id);
        toggle(&mut app, &mut cx, &id);
        assert!(app.pages.startup.rows[0].busy);
        // A look at the machine that ends meanwhile does not free the row.
        show(&mut app, vec![steam(true)]);
        assert!(app.pages.startup.rows[0].busy);
        cx.settle(&mut app);
        assert_eq!(fake.made().calls, [format!("startup {id} false")]);

        show(&mut app, vec![steam(true), row(entry("Zoom", StartupSource::UserRun, true))]);
        let ok = |ok, message: &str| Ok(StartupSetResult { id: String::new(), ok, message: message.into() });
        switched(&mut app, &mut cx, &id, ok(true, ""), Some(steam(false).item));
        assert_eq!(app.pages.startup.rows[1].item.id, id, "it moved to those that are off");
        assert_eq!(error(&app), None);

        switched(&mut app, &mut cx, &id, ok(false, "refused"), Some(steam(false).item));
        assert!(!app.pages.startup.rows[1].item.is_enabled);
        assert_eq!(error(&app).as_deref(), Some("refused"));
        switched(&mut app, &mut cx, &id, Err(nostos_core::Error::other("the pipe broke")), None);
        assert_eq!(app.pages.startup.rows.len(), 1, "it is no longer on the machine");
        assert_eq!(error(&app).as_deref(), Some("the pipe broke"));
    }

    #[test]
    fn what_cannot_work_is_said_without_trying() {
        let everyone = entry("Everyone", StartupSource::MachineRun, true);
        let (mut app, mut cx, fake) = connected(vec![row(everyone.clone()), steam(true)]);
        app.machine_scope = false;
        toggle(&mut app, &mut cx, &everyone.id);
        assert_eq!(error(&app), Some(admin::explain_machine_wide()));
        let own = steam(true).item.id;
        app.backend = None;
        toggle(&mut app, &mut cx, &own);
        assert_eq!(error(&app).as_deref(), Some(t("startup.error.nobackend")));
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty() && app.pages.startup.rows.iter().all(|r| !r.busy));
    }

    #[test]
    fn a_program_that_starts_later_goes_back_without_the_backend_and_a_failure_stays_on_screen() {
        let later = Row { delayed: true, ..steam(false) };
        let id = later.item.id.clone();
        let (mut app, mut cx, fake) = connected(vec![later]);
        toggle(&mut app, &mut cx, &id);
        assert!(app.pages.startup.rows[0].busy);
        cx.settle(&mut app);
        assert!(fake.made().calls.is_empty());
        assert!(!app.pages.startup.rows[0].busy);
        assert_eq!(error(&app).as_deref(), Some(t("startup.later.failed")));
    }

    fn boot(start: Timestamp, to_sign_in: f64) -> BootRecord {
        let sign_in_utc = Some(Timestamp(start.0 + (to_sign_in * TICKS_PER_SECOND as f64) as i64));
        BootRecord { windows_start_utc: start, sign_in_utc, kind: BootKind::Full }
    }

    #[test]
    fn the_card_adds_up_what_the_last_start_cost() {
        let task = row(entry("RTSS", StartupSource::TaskAtSignIn, true));
        let off = row(entry("Zoom", StartupSource::UserRun, false));
        let mut state = State {
            rows: vec![running(steam(true), Some(9.9), 100), running(off, Some(2.0), 500), running(task, Some(0.3), 4)],
            boot: BootTimeline {
                boots: vec![
                    boot(after(-16.5), 16.5),
                    boot(after(-86_400.0), 10.0),
                    boot(after(-172_800.0), 7200.0), // Walked away.
                ],
                firmware_seconds: Some(9.079),
            },
            ..Default::default()
        };
        let values = |state: &State| figures(state).into_iter().map(|(_, value, _)| value).collect::<Vec<_>>();
        assert_eq!(values(&state), ["9.1 s", "16.5 s", "2 running · 104 MB", "13.3 s"]);
        let tips: Vec<_> = figures(&state).into_iter().map(|(.., tip)| tip).collect();
        assert_eq!(tips[2], "104 MB in use; the last started 9.9 s after sign-in.");
        assert_eq!(tips[3], "Over the last 2 starts: 13.3 s to sign-in on average, 10.0 s at the fastest.");

        state.rows.clear();
        state.boot.boots.truncate(1);
        state.boot.boots[0].kind = BootKind::Resume;
        assert_eq!(values(&state), ["16.5 s", "0 running"]);
        state.boot.boots.clear();
        assert!(figures(&state).is_empty());
    }

    #[test]
    fn the_trend_is_a_sentence_about_this_week() {
        let mut trend = StartupTrend { this_week: Some(41.0), ..Default::default() };
        assert_eq!(trend_text(&trend).unwrap(), "A typical start this week: 41.0 s.");
        trend.new_programs = vec!["Discord".into(), "Razer Synapse".into()];
        trend.before = Some(25.0);
        let slower = "A typical start this week: 41.0 s, 16.0 s slower than the weeks before. \
                      New at startup since then: Discord, Razer Synapse.";
        assert_eq!(trend_text(&trend).unwrap(), slower);
        trend.before = Some(60.0);
        assert_eq!(
            trend_text(&trend).unwrap(),
            "A typical start this week: 41.0 s, 19.0 s faster than the weeks before."
        );
        trend.this_week = None;
        assert_eq!((trend_text(&trend), proof_text(&trend)), (None, None));

        let removed = vec!["Teams".into(), "Steam".into()];
        trend.proof = Some(StartupProof { changed_utc: signed_in(), removed, before: 41.0, after: 25.5 });
        let day = localization::date_text(signed_in().local(), false);
        let proof =
            format!("Since Teams, Steam stopped starting at sign-in on {day}: ready 15.5 s sooner (41.0 s → 25.5 s).");
        assert_eq!(proof_text(&trend), Some(proof));
    }
}
