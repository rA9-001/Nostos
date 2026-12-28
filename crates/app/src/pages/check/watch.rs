//! The watcher's part of its page: putting it in place, what it sees right now, how the week
//! went, and what it may do on its own.

use std::time::Duration;

use nostos_checks::system_check::problem_checks::{self, ProblemFacts, RepairReport, WatchStatus};
use nostos_checks::watch::problems::{WatchLog, WatchNow, WatchRules};
use nostos_checks::watch::watch_alerts;
use nostos_checks::watch::watch_fixes::{FixLevel, WatchSettings};
use nostos_checks::watch::weekly_summary::WeeklySummary;
use nostos_core::{Result, Timestamp, localization, paths};
use nostos_net::watch::{event_log_problems, watch_registration};
use nostos_system::notifications::popup_alert;

use super::{CheckPage, set_watcher};
use crate::app::{App, Tab};
use crate::kit::*;
use crate::startup::watch_control;

/// How often the figures are read again while somebody looks at them. The watcher itself looks
/// once a minute.
const LOOK_EVERY: Duration = Duration::from_secs(20);

#[derive(Default)]
pub struct State {
    /// `None` until the page has been read.
    facts: Option<ProblemFacts>,
    week: Option<WeeklySummary>,
    /// Read once. Only this program writes them.
    pub settings: Option<WatchSettings>,
    /// Whether the settings are unfolded.
    choosing: bool,
    next_look: Option<u64>,
}

impl State {
    pub fn status(&self) -> Option<WatchStatus> {
        self.facts.as_ref().map(|f| f.watch)
    }
}

#[cfg(test)]
impl State {
    pub fn is_waiting(&self) -> bool {
        self.next_look.is_some()
    }
}

// --------------------------------------------- on a worker thread, on this PC

pub fn read(watching: bool, last_repair: Option<RepairReport>) -> ProblemFacts {
    let log = WatchLog::read(&paths::watch_log_path());
    let watch = if watching && watch_control::is_installed() {
        if watch_registration::is_running() { WatchStatus::On } else { WatchStatus::Stopped }
    } else if watch_control::is_carried() {
        WatchStatus::Off
    } else {
        WatchStatus::Unavailable
    };
    let mut problems = log.problems;
    problems.extend(event_log_problems::read());
    ProblemFacts {
        problems,
        watch,
        watching_since_utc: log.last_sample_utc,
        last_repair,
        now: log.now.filter(|_| watch == WatchStatus::On),
        fixes: log.fixes,
        days: log.days,
    }
}

pub fn install() -> Result<()> {
    watch_control::install()?;
    watch_control::sync_language();
    // Until it shows up among the running programs.
    std::thread::sleep(Duration::from_millis(500));
    Ok(())
}

// ------------------------------------------------------------------- figures

pub fn loaded(app: &mut App, cx: &mut Cx, facts: Option<ProblemFacts>) {
    let facts = facts.unwrap_or_default();
    let live = app.live;
    let state = &mut app.pages.checks.watch;
    state.settings.get_or_insert_with(|| if live { watch_control::settings() } else { Default::default() });
    state.week = Some(WeeklySummary::build(&facts.problems, &facts.days, &facts.fixes, Timestamp::now()));
    state.facts = Some(facts);
    look_again_later(app, cx);
}

/// Reads the current figures, now and then every few seconds until the page is left.
pub fn look(app: &mut App, cx: &mut Cx) {
    let watches = app.pages.checks.watch.status() == Some(WatchStatus::On);
    if app.tab != Tab::Problems || !watches {
        return;
    }
    if app.live && !cx.is_minimised() {
        cx.spawn(
            || WatchLog::read(&paths::watch_log_path()).now,
            |app, _, now| {
                if let Some(facts) = app.pages.checks.watch.facts.as_mut().filter(|f| f.watch == WatchStatus::On)
                    && now.is_some()
                {
                    facts.now = now;
                }
            },
        );
    }
    look_again_later(app, cx);
}

fn look_again_later(app: &mut App, cx: &mut Cx) {
    let next = cx.after(LOOK_EVERY, |app, cx| {
        app.pages.checks.watch.next_look = None;
        look(app, cx);
    });
    if let Some(before) = app.pages.checks.watch.next_look.replace(next) {
        cx.cancel_timer(before);
    }
}

/// Every choice counts at once: the watcher reads the file on each of its looks.
fn choose(app: &mut App, change: impl FnOnce(&mut WatchSettings)) {
    let may_write = app.may_write();
    let Some(settings) = &mut app.pages.checks.watch.settings else { return };
    let before = settings.clone();
    change(settings);
    settings.language = Some(localization::code_of(localization::language()).into());
    if may_write && *settings != before {
        watch_control::write_settings(settings);
    }
}

/// Takes over what was chosen on another PC.
pub fn use_settings(app: &mut App, settings: WatchSettings) {
    app.pages.checks.watch.settings.get_or_insert_default();
    choose(app, |s| *s = settings);
}

fn show_example(app: &mut App, cx: &mut Cx) {
    if app.live {
        let work = || {
            if popup_alert::show(&watch_alerts::example(), watch_alerts::caption(), watch_alerts::action()) {
                popup_alert::open_app(Some(&nostos_sys::paths::current_exe()), watch_alerts::OPEN_ARGUMENT);
            }
        };
        cx.spawn(work, |_, _, ()| {});
    }
}

/// A figure with its name above and what to make of it below.
#[derive(Debug, PartialEq)]
struct Tile {
    label: String,
    value: String,
    detail: String,
    tone: Tone,
}

/// To one decimal, and none when that is a zero.
fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn tiles(now: &WatchNow) -> Vec<Tile> {
    let judge = |bad: bool, warn: bool| match (bad, warn) {
        (true, _) => Tone::Bad,
        (_, true) => Tone::Warn,
        _ => Tone::Neutral,
    };
    let tile = |label: &str, value: String, detail: String, tone| Tile { label: t(label).into(), value, detail, tone };
    let mut tiles = Vec::new();
    if let Some(layer) = &now.down {
        let detail = t(&format!("problem.layer.{layer}")).into();
        tiles.push(tile("watch.tile.ping", t("watch.tile.ping.down").into(), detail, Tone::Bad));
    } else if let Some(ms) = now.ping_ms {
        let slow = now.normal_ms.is_some_and(|normal| ms > normal * 2.0 + 30.0);
        let detail = match now.normal_ms {
            Some(normal) => tf!("watch.tile.ping.normal", format!("{normal:.0}")),
            None => t("watch.tile.ping.learning").into(),
        };
        tiles.push(tile("watch.tile.ping", format!("{ms:.0} ms"), detail, judge(false, slow)));
    }
    if let Some(loss) = now.loss_percent {
        let tone = judge(loss >= WatchRules::LOSS_OPEN_PERCENT, loss >= WatchRules::LOSS_CLOSE_PERCENT);
        tiles.push(tile("watch.tile.loss", format!("{} %", tenths(loss)), t("watch.tile.loss.detail").into(), tone));
    }
    if now.memory_percent > 0 {
        let used = now.memory_percent;
        let tone = judge(used >= WatchRules::MEMORY_HIGH_PERCENT, used >= WatchRules::MEMORY_CLEAR_PERCENT);
        tiles.push(tile("watch.tile.memory", format!("{used} %"), t("watch.tile.memory.detail").into(), tone));
    }
    if now.total_gb > 0.0 {
        let free = now.free_gb;
        let total = match now.total_gb {
            gb if gb >= 1000.0 => format!("{} TB", tenths(gb / 1000.0)),
            gb => format!("{gb:.0} GB"),
        };
        tiles.push(Tile {
            label: tf!("watch.tile.drive", &now.drive),
            value: if free < 100.0 { format!("{} GB", tenths(free)) } else { format!("{free:.0} GB") },
            detail: tf!("watch.tile.drive.detail", total),
            tone: judge(free < WatchRules::DISK_LOW_GB, free < WatchRules::DISK_LOW_GB + 5.0),
        });
    }
    tiles
}

const BAR_HEIGHT: f32 = 56.0;

/// How tall the bar of each ping is; `None` for one that was never answered. The slowest fills
/// the height, but on a line that is always quick a few milliseconds more do not look like much.
fn bars(now: &WatchNow) -> Vec<Option<f32>> {
    let slowest = now.pings.iter().flatten().copied().fold(0.0, f64::max);
    let top = slowest.max(now.normal_ms.unwrap_or(0.0) * 2.0).max(20.0);
    now.pings.iter().map(|ping| ping.map(|ms| ((ms / top) as f32 * BAR_HEIGHT).max(3.0))).collect()
}

/// A figure of this week beside last week's.
#[derive(Debug, PartialEq)]
struct WeekTile {
    label: &'static str,
    value: String,
    /// Last week's, when there is one to compare with.
    before: Option<String>,
    /// Whether it got better; `None` when it stayed about the same or that means nothing.
    better: Option<bool>,
}

fn week_tiles(week: &WeeklySummary) -> Vec<WeekTile> {
    let (now, last) = (&week.this_week, &week.last_week);
    let trend = |now: f64, last: f64, slack: f64| ((now - last).abs() > slack).then_some(now < last);
    // Windows recorded crashes before there was a watcher, so those always compare.
    let count = |label, now: i32, last: i32, comparable: bool| WeekTile {
        label,
        value: now.to_string(),
        before: comparable.then(|| last.to_string()),
        better: trend(now.into(), last.into(), 0.0).filter(|_| comparable),
    };
    let span = |d: Duration| if d.is_zero() { "0 min".into() } else { problem_checks::duration(d) };
    let minutes = |d: Duration| d.as_secs_f64() / 60.0;

    let mut tiles = vec![count("watch.week.crashes", now.crashes, last.crashes, true)];
    if now.blue_screens > 0 || last.blue_screens > 0 {
        tiles.push(count("watch.week.bluescreens", now.blue_screens, last.blue_screens, true));
    }
    tiles.push(count("watch.week.dropouts", now.dropouts, last.dropouts, week.has_last_week));
    tiles.push(WeekTile {
        label: "watch.week.offline",
        value: span(now.offline),
        before: week.has_last_week.then(|| span(last.offline)),
        better: trend(minutes(now.offline), minutes(last.offline), 1.0).filter(|_| week.has_last_week),
    });
    if let Some(ping) = now.average_ping_ms {
        let before = last.average_ping_ms.filter(|_| week.has_last_week);
        tiles.push(WeekTile {
            label: "watch.week.ping",
            value: format!("{ping:.0} ms"),
            before: before.map(|b| format!("{b:.0} ms")),
            better: before.and_then(|b| trend(ping, b, (b * 0.1).max(2.0))),
        });
    }
    // More of them is neither good nor bad.
    tiles.push(WeekTile { better: None, ..count("watch.week.fixed", now.fixed, last.fixed, week.has_last_week) });
    tiles
}

// ---------------------------------------------------------------------- view

pub fn view<'a>(app: &'a App) -> El<'a> {
    let state = &app.pages.checks.watch;
    let Some(facts) = &state.facts else { return col() };
    let idle = app.pages.checks[CheckPage::Problems].work.is_none();
    let set = |button: El<'a>, on| button.enabled(idle).on_click(move |app, cx| set_watcher(app, cx, on));
    let remove = || set(ghost(t("watch.remove")), false);
    let panel = col().gap(8.0);
    let panel = match facts.watch {
        WatchStatus::Off => panel.child(install_card(set(accent(t("watch.install.button")), true))),
        WatchStatus::Unavailable => panel.child(
            words("watch.unavailable.title", "watch.unavailable.text")
                .pad_xy(22.0, 16.0)
                .bg(SURFACE_FLAT)
                .border(STROKE_SOFT)
                .radius(CORNER_CARD),
        ),
        WatchStatus::Stopped => {
            let line = row().gap(16.0).child(words("watch.stopped.title", "watch.stopped.text").grow());
            let buttons = row().gap(6.0).child(set(accent(t("watch.stopped.button")), true)).child(remove());
            panel.child(card().pad_xy(22.0, 16.0).border(WARNING_STROKE).child(line.child(buttons)))
        }
        WatchStatus::On => panel
            .child(running_card(facts.now.as_ref(), remove()))
            .with(state.week.as_ref(), week_card)
            .with(state.settings.as_ref(), |s| settings_card(s, state.choosing)),
    };
    let heading = if facts.watch == WatchStatus::On { "watch.list.all" } else { "watch.list.windows" };
    panel.child(section(t(heading)).margin(6.0, 10.0, 0.0, 0.0))
}

fn words<'a>(title: &'static str, detail: &'static str) -> El<'a> {
    let title = text(t(title)).size(FONT_LEAD).semibold().wrapped();
    col().gap(4.0).child(title).child(muted(t(detail)).wrapped().line_height(21.0))
}

fn install_card<'a>(button: El<'a>) -> El<'a> {
    let line = |words: El<'a>| words.wrapped().line_height(21.0);
    let points = ["watch.install.point1", "watch.install.point2", "watch.install.point3"];
    let words = col()
        .gap(10.0)
        .grow()
        .max_w(760.0)
        .child(text(t("watch.install.title")).size(FONT_HEADING).semibold().wrapped())
        .child(line(muted(t("watch.install.lead"))))
        .child(col().gap(4.0).margin(0.0, 2.0, 0.0, 0.0).each(points.map(|p| line(text(t(p))))))
        .child(line(faint(t("watch.install.cost"))));
    let button = button.pad_xy(24.0, 11.0).size(FONT_LEAD);
    let words = row().align(Align::Start).grow().child(words);
    card().pad_xy(22.0, 20.0).child(row().align(Align::Start).gap(24.0).child(words).child(button))
}

fn tile<'a>(label: impl Into<std::borrow::Cow<'a, str>>, value: String, min_w: f32) -> El<'a> {
    let tile = col().gap(2.0).bg(SURFACE_INSET).border(STROKE_SOFT).radius(CORNER_CARD).pad_xy(16.0, 12.0).min_w(min_w);
    tile.child(faint(label).size(FONT_LABEL)).child(text(value).size(FONT_HEADING).semibold())
}

fn running_card<'a>(now: Option<&WatchNow>, remove: El<'a>) -> El<'a> {
    let running = match now {
        Some(now) => tf!("watch.running", localization::regional(now.utc.local(), "t")),
        None => t("watch.running.first").into(),
    };
    let head = row().gap(10.0).child(dot(9.0, SUCCESS)).child(text(running).semibold().grow()).child(remove);
    let figure = |f: Tile| {
        let look = tile(f.label, f.value, 190.0).child(muted(f.detail).size(FONT_DETAIL).wrapped().max_w(220.0));
        match f.tone {
            Tone::Bad => look.bg(DANGER_TINT).border(DANGER_STROKE),
            Tone::Warn => look.border(WARNING_STROKE),
            _ => look,
        }
    };
    let bar = |(height, ping): (Option<f32>, &Option<f64>)| {
        let tip = ping.map_or_else(|| t("watch.bars.lost").into(), |ms| format!("{ms:.0} ms"));
        let color = if ping.is_some() { ACCENT } else { DANGER };
        let bar = stack().h(height.unwrap_or(BAR_HEIGHT)).radius(2.0).bg(color);
        col().justify(Align::End).w(7.0).h(BAR_HEIGHT).tip(tip).child(bar)
    };
    card()
        .pad_xy(20.0, 14.0)
        .gap(12.0)
        .child(head)
        .with(now.map(tiles).filter(|t| !t.is_empty()), |tiles| wrap().gap(8.0).each(tiles.into_iter().map(figure)))
        .with(now.filter(|n| n.pings.len() > 1), |now| {
            let bars = bars(now).into_iter().zip(&now.pings).map(bar);
            col().gap(6.0).child(section(t("watch.bars.title"))).child(row().gap(2.0).each(bars))
        })
}

fn week_card(week: &WeeklySummary) -> El<'_> {
    let note = if week.has_last_week { "watch.week.note" } else { "watch.week.note.first" };
    let head = col().gap(2.0).child(section(t("watch.week.title"))).child(muted(t(note)).size(FONT_DETAIL).wrapped());
    let figure = |f: WeekTile| {
        let compared = f.before.map_or_else(|| t("watch.week.nolast").into(), |last| tf!("watch.week.last", last));
        let line = row().gap(6.0);
        let line = match f.better {
            Some(better) => line
                .child(dot(7.0, if better { SUCCESS } else { WARNING }))
                .child(text(t(if better { "watch.week.better" } else { "watch.week.worse" })).size(FONT_DETAIL)),
            None => line,
        };
        tile(t(f.label), f.value, 160.0).child(line.child(muted(compared).size(FONT_DETAIL)))
    };
    let tiles = wrap().gap(8.0).each(week_tiles(week).into_iter().map(figure));
    card().pad_xy(20.0, 14.0).gap(10.0).child(head).child(tiles)
}

fn settings_card(s: &WatchSettings, open: bool) -> El<'_> {
    let either =
        |on: bool, name: &str| t(&format!("watch.settings.{name}.{}", if on { "on" } else { "off" })).to_string();
    let level = match s.fixes {
        FixLevel::Off => "watch.settings.fix.off",
        FixLevel::Quick => "watch.settings.fix.quick",
        FixLevel::Deeper => "watch.settings.fix.deeper",
    };
    let summary = || [t(level).to_string(), either(s.alerts, "alerts"), either(s.clean_weekly, "clean")].join(" · ");
    let head = col()
        .gap(2.0)
        .grow()
        .child(section(t("watch.settings.title")))
        .when(!open, || muted(summary()).size(FONT_DETAIL));
    let fold = ghost(t(if open { "watch.settings.done" } else { "watch.settings.change" }));
    let fold = fold.on_click(|app, _| app.pages.checks.watch.choosing = !app.pages.checks.watch.choosing);
    let card = card().pad_xy(20.0, 14.0).gap(12.0).child(row().child(head).child(fold));
    if !open {
        return card;
    }

    let words = |title: &'static str, detail: &'static str| {
        let detail = muted(t(detail)).size(FONT_DETAIL).wrapped().line_height(20.0);
        col().gap(1.0).grow().child(text(t(title))).child(detail)
    };
    let level = |level: FixLevel, title, detail| {
        let choice = radio(words(title, detail), s.fixes == level).align(Align::Start).label(t(title));
        choice.margin(0.0, 4.0, 0.0, 4.0).on_click(move |app, _| choose(app, |s| s.fixes = level))
    };
    let tick = |on: bool, title, detail| check_of(words(title, detail), on).align(Align::Start).label(t(title));
    let dns = tick(s.switch_dns, "watch.fix.dns", "watch.fix.dns.text")
        .margin(31.0, 0.0, 0.0, 6.0)
        .enabled(s.fixes == FixLevel::Deeper)
        .on_click(|app, _| choose(app, |s| s.switch_dns = !s.switch_dns));
    let clean = tick(s.clean_weekly, "watch.clean.title", "watch.clean.text")
        .on_click(|app, _| choose(app, |s| s.clean_weekly = !s.clean_weekly));
    let alerts = tick(s.alerts, "watch.alerts.title", "watch.alerts.text")
        .grow()
        .on_click(|app, _| choose(app, |s| s.alerts = !s.alerts));
    let example = ghost(t("watch.alerts.test")).on_click(show_example);
    card.child(
        col()
            .gap(4.0)
            .child(text(t("watch.fix.title")).semibold())
            .child(level(FixLevel::Quick, "watch.fix.quick", "watch.fix.quick.text"))
            .child(level(FixLevel::Deeper, "watch.fix.deeper", "watch.fix.deeper.text"))
            .child(dns)
            .child(level(FixLevel::Off, "watch.fix.off", "watch.fix.off.text")),
    )
    .child(clean)
    .child(row().align(Align::Start).gap(16.0).child(alerts).child(example))
}

#[cfg(test)]
mod tests {
    use nostos_checks::watch::weekly_summary::WeekFigures;

    use super::*;

    fn healthy() -> WatchNow {
        WatchNow {
            ping_ms: Some(12.0),
            normal_ms: Some(11.0),
            loss_percent: Some(0.0),
            memory_percent: 61,
            drive: "C:".into(),
            free_gb: 46.24,
            total_gb: 1000.0,
            pings: vec![Some(11.0), Some(12.0), None, Some(40.0)],
            ..Default::default()
        }
    }

    #[test]
    fn figures_past_the_watchers_own_lines_are_marked() {
        let shown = |now: &WatchNow| tiles(now).into_iter().map(|t| (t.value, t.tone)).collect::<Vec<_>>();
        let fine = ["12 ms", "0 %", "61 %", "46.2 GB"].map(|v| (v.to_string(), Tone::Neutral));
        assert_eq!(shown(&healthy()), fine);

        let bad = WatchNow { loss_percent: Some(12.0), memory_percent: 96, free_gb: 9.0, ..healthy() };
        assert_eq!(
            shown(&bad).iter().map(|t| t.1).collect::<Vec<_>>(),
            [Tone::Neutral, Tone::Bad, Tone::Bad, Tone::Bad]
        );
        let slow = WatchNow { ping_ms: Some(53.0), loss_percent: Some(3.0), ..healthy() };
        assert_eq!(shown(&slow)[..2], [("53 ms".into(), Tone::Warn), ("3 %".into(), Tone::Warn)]);
    }

    #[test]
    fn a_connection_that_is_down_says_where_it_broke() {
        let down = WatchNow { down: Some("router".into()), ping_ms: None, ..healthy() };
        let tile = &tiles(&down)[0];
        assert_eq!((tile.value.as_str(), tile.tone), (t("watch.tile.ping.down"), Tone::Bad));
        assert_eq!(tile.detail, t("problem.layer.router"));
    }

    #[test]
    fn the_slowest_ping_fills_the_height_and_a_lost_one_has_none() {
        let bars = bars(&healthy());
        assert_eq!((bars[2], bars[3]), (None, Some(BAR_HEIGHT)));
        assert!(bars[0] < bars[1] && bars[1] < bars[3]);
    }

    #[test]
    fn the_week_says_which_way_it_went_where_there_is_something_to_compare() {
        let figures = |crashes, minutes: u64, ping| WeekFigures {
            crashes,
            offline: Duration::from_secs(minutes * 60),
            average_ping_ms: Some(ping),
            ..Default::default()
        };
        let mut week =
            WeeklySummary { this_week: figures(1, 10, 30.0), last_week: figures(4, 9, 20.0), has_last_week: true };
        let told = |week: &WeeklySummary| {
            week_tiles(week).into_iter().map(|t| (t.value, t.before, t.better)).collect::<Vec<_>>()
        };
        let line = |now: &str, before: Option<&str>, better| (now.to_string(), before.map(str::to_string), better);
        assert_eq!(
            told(&week),
            [
                line("1", Some("4"), Some(true)),
                line("0", Some("0"), None),
                // A minute more is no trend.
                line("10 min", Some("9 min"), None),
                line("30 ms", Some("20 ms"), Some(false)),
                line("0", Some("0"), None),
            ]
        );

        week.has_last_week = false;
        let first = told(&week);
        assert_eq!(first[0], line("1", Some("4"), Some(true)), "Windows recorded crashes all along");
        assert!(first[1..].iter().all(|t| t.1.is_none() && t.2.is_none()));
    }

    #[test]
    fn each_choice_holds_at_once_and_in_the_language_of_the_window() {
        let mut app = App::for_test();
        let mut cx = Cx::default();
        loaded(&mut app, &mut cx, None);
        choose(&mut app, |s| s.fixes = FixLevel::Deeper);
        choose(&mut app, |s| s.switch_dns = false);
        let chosen = app.pages.checks.watch.settings.clone().unwrap();
        let language = Some(localization::code_of(localization::language()).to_string());
        let expected = WatchSettings { fixes: FixLevel::Deeper, switch_dns: false, language, ..Default::default() };
        assert_eq!(chosen, expected);
    }
}
