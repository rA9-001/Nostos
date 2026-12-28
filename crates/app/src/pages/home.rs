//! The start page: how this PC is doing, from what the other pages found, and where to go next.

use nostos_checks::system_check::health_score::{self, HealthPage};
use nostos_checks::system_check::problem_checks::WatchStatus;
use nostos_checks::system_check::system_checks::CheckStatus;
use nostos_ui::rgb;

use super::check::{self, CheckPage, Row, set_watcher};
use super::startup;
use crate::app::{App, Tab};
use crate::kit::*;

#[derive(Default)]
pub struct State {}

/// How many of the things that would raise the score are named.
const NAMED: usize = 3;

pub fn opened(app: &mut App, cx: &mut Cx) {
    for page in [CheckPage::System, CheckPage::Security, CheckPage::Problems] {
        check::ensure_checked(app, cx, page);
    }
}

// ------------------------------------------------------------ what it says

/// A tile: something about this PC, and the page with more of it.
#[derive(Debug, PartialEq)]
struct Tile {
    name: &'static str,
    tab: Tab,
    status: String,
    detail: String,
    color: Color,
}

impl Tile {
    fn new(name: &'static str, tab: Tab, status: impl Into<String>, detail: String, color: Color) -> Self {
        Self { name, tab, status: status.into(), detail, color }
    }

    /// Something that cannot be told yet, or not at all.
    fn unread(name: &'static str, tab: Tab, why: &str) -> Self {
        Self::new(name, tab, t(why), String::new(), MUTED)
    }
}

/// Each title once, in order.
fn titles<'a>(rows: impl Iterator<Item = &'a Row>) -> Vec<String> {
    let mut titles = Vec::new();
    for title in rows.map(Row::title) {
        if !titles.contains(&title) {
            titles.push(title);
        }
    }
    titles
}

fn check_tile(app: &App, name: &'static str, tab: Tab, page: CheckPage) -> Tile {
    let check = &app.pages.checks[page];
    if !check.has_checked() {
        return Tile::unread(name, tab, "check.checking");
    }
    let named = |status| titles(check.rows.iter().filter(|r| r.result.status == status)).join(", ");
    let (problems, considers) = (check.count(CheckStatus::Problem), check.count(CheckStatus::Consider));
    if problems > 0 {
        Tile::new(name, tab, tf!("welcome.fix", problems), named(CheckStatus::Problem), DANGER)
    } else if considers > 0 {
        Tile::new(name, tab, tf!("welcome.consider", considers), named(CheckStatus::Consider), WARNING)
    } else {
        let good = check.count(CheckStatus::Good);
        Tile::new(name, tab, t("welcome.good"), tf!("welcome.good.detail", good), SUCCESS)
    }
}

fn space_tile(app: &App) -> Tile {
    let (name, tab) = ("welcome.card.space", Tab::Cleanup);
    let check = &app.pages.checks[CheckPage::System];
    let Some(drive) = app.pages.checks.system_drive() else {
        return Tile::unread(name, tab, if check.has_checked() { "welcome.unread" } else { "check.checking" });
    };
    let color = match check.rows.iter().find(|r| r.result.id == "storage.free").map(|r| r.result.status) {
        Some(CheckStatus::Problem) => DANGER,
        Some(CheckStatus::Consider) => WARNING,
        _ => SUCCESS,
    };
    let of = tf!("welcome.space.detail", drive.root.trim_end_matches('\\'), size_text(drive.total_bytes));
    Tile::new(name, tab, tf!("welcome.space", size_text(drive.free_bytes)), of, color)
}

fn startup_tile(app: &App) -> Tile {
    let (name, tab) = ("welcome.card.startup", Tab::Startup);
    let (on, off) = startup::counts(app);
    if on + off == 0 && !app.is_live() {
        return Tile::unread(name, tab, "check.checking");
    }
    let status = if on == 1 { t("welcome.startup.one").into() } else { tf!("welcome.startup.many", on) };
    Tile::new(name, tab, status, tf!("welcome.startup.detail", off), TEXT)
}

/// What went wrong, as against a row that says nothing did or tells of a repair.
fn incidents(app: &App) -> impl Iterator<Item = &Row> {
    let told = ["problem.none", "problem.repair", "problem.autofix"];
    app.pages.checks[CheckPage::Problems].rows.iter().filter(move |r| !told.contains(&r.result.id.as_str()))
}

fn problems_tile(app: &App) -> Tile {
    let (name, tab) = ("welcome.card.problems", Tab::Problems);
    if !app.pages.checks[CheckPage::Problems].has_checked() {
        return Tile::unread(name, tab, "check.checking");
    }
    let mut named = titles(incidents(app));
    named.truncate(4);
    let status = match incidents(app).count() {
        0 => {
            let watched = app.pages.checks.watch.status() != Some(WatchStatus::Off);
            let detail = if watched { "welcome.problems.none.detail" } else { "welcome.problems.none.nowatch" };
            return Tile::new(name, tab, t("welcome.problems.none"), t(detail).into(), SUCCESS);
        }
        1 => t("welcome.problems.one").into(),
        n => tf!("welcome.problems.many", n),
    };
    let bad = incidents(app).any(|r| r.result.status == CheckStatus::Problem);
    Tile::new(name, tab, status, named.join(", "), if bad { DANGER } else { WARNING })
}

/// The one number, and what would raise it: a title, the name of its page and the page.
#[derive(Debug, PartialEq)]
struct Health {
    score: i32,
    named: Vec<(String, &'static str, Tab)>,
}

/// `None` until all three pages behind it have been read: a number that still falls would worry
/// people for nothing.
fn health(app: &App) -> Option<Health> {
    let checks = &app.pages.checks;
    let pages = [CheckPage::System, CheckPage::Security, CheckPage::Problems];
    if !pages.iter().all(|p| checks[*p].has_checked()) {
        return None;
    }
    let scored = |rows: &mut dyn Iterator<Item = &'_ Row>| -> Vec<(String, CheckStatus)> {
        rows.filter(|r| matches!(r.result.status, CheckStatus::Problem | CheckStatus::Consider))
            .filter(|r| health_score::counts(&r.result.id))
            .map(|r| (r.title(), r.result.status))
            .collect()
    };
    let system = scored(&mut checks[CheckPage::System].rows.iter());
    let security = scored(&mut checks[CheckPage::Security].rows.iter());
    let watcher = scored(&mut incidents(app));

    let page = |rows: &[(String, CheckStatus)]| {
        let problems = rows.iter().filter(|r| r.1 == CheckStatus::Problem).count() as i32;
        HealthPage::new(problems, rows.len() as i32 - problems)
    };
    let watched = HealthPage { cap: health_score::WATCHER_CAP, ..page(&watcher) };
    let score = health_score::from(&[page(&system), page(&security), watched]);

    let places = [
        (system, "tab.check", Tab::SystemCheck),
        (security, "tab.security", Tab::Security),
        (watcher, "tab.problems", Tab::Problems),
    ];
    let mut named: Vec<(String, &'static str, Tab)> = Vec::new();
    for wanted in [CheckStatus::Problem, CheckStatus::Consider] {
        for (rows, place, tab) in &places {
            for (title, _) in rows.iter().filter(|r| r.1 == wanted) {
                if named.len() < NAMED && !named.iter().any(|n| n.0 == *title) {
                    named.push((title.clone(), place, *tab));
                }
            }
        }
    }
    Some(Health { score, named })
}

/// Asked once, on the first start: whether something should watch in the background.
fn offers_watcher(app: &App) -> bool {
    app.settings.watch_in_background.is_none()
        && app.pages.checks[CheckPage::Problems].has_checked()
        && app.pages.checks.watch.status() == Some(WatchStatus::Off)
}

fn decline_watcher(app: &mut App) {
    app.settings.watch_in_background = Some(false);
    app.save_settings();
}

// ---------------------------------------------------------------------- view

pub fn view(app: &App) -> El<'_> {
    let head = col()
        .gap(4.0)
        .margin(0.0, 0.0, 0.0, 6.0)
        .child(text(t("welcome.heading")).size(FONT_DISPLAY).bold())
        .child(muted(t("welcome.blurb")).size(FONT_BODY).wrapped());
    let cards = [
        check_tile(app, "welcome.card.system", Tab::SystemCheck, CheckPage::System),
        check_tile(app, "welcome.card.security", Tab::Security, CheckPage::Security),
        space_tile(app),
        startup_tile(app),
    ];
    let actions = [
        ("welcome.do.faster", Tab::Profiles),
        ("welcome.do.remove", Tab::Apps),
        ("welcome.do.updates", Tab::Updates),
        ("welcome.do.games", Tab::Games),
    ];
    let body = col()
        .gap(14.0)
        .margin(0.0, 0.0, 12.0, 0.0)
        .child(head)
        .when(offers_watcher(app), || offer(!app.pages.checks[CheckPage::Problems].is_working()))
        .child(health_card(health(app)))
        .child(tile_view(problems_tile(app)))
        .child(grid(2).gap(12.0).each(cards.map(tile_view)))
        .child(title(t("welcome.do")).margin(0.0, 14.0, 0.0, 0.0))
        .child(grid(2).gap(12.0).each(actions.map(|(name, tab)| action(name, tab))));
    panel().pad_ltrb(24.0, 22.0, 12.0, 22.0).child(scroll("home", body).grow())
}

fn offer<'a>(idle: bool) -> El<'a> {
    let words = col()
        .gap(4.0)
        .grow()
        .child(text(t("welcome.watch.title")).size(FONT_LEAD).semibold().wrapped())
        .child(muted(t("welcome.watch.text")).wrapped().line_height(21.0));
    let buttons = row()
        .gap(8.0)
        .child(accent(t("watch.install.button")).enabled(idle).on_click(|app, cx| set_watcher(app, cx, true)))
        .child(ghost(t("welcome.watch.skip")).enabled(idle).on_click(|app, _| decline_watcher(app)));
    card().pad_xy(20.0, 16.0).child(row().gap(20.0).child(words).child(buttons))
}

/// As tall from the start as it will be, so that nothing below it moves once the score is there.
fn health_card<'a>(health: Option<Health>) -> El<'a> {
    let (score, color, grade) = match &health {
        Some(h) => {
            let grade = health_score::grade(h.score);
            let color = match grade {
                "good" => SUCCESS,
                "fair" => WARNING,
                _ => DANGER,
            };
            (h.score.to_string(), color, t(&format!("welcome.health.{grade}")).to_string())
        }
        None => ("–".into(), MUTED, t("check.checking").into()),
    };
    let number = row()
        .gap(4.0)
        .align(Align::End)
        .child(text(score).size(44.0).bold())
        .child(muted("/ 100").size(FONT_LEAD).margin(0.0, 0.0, 0.0, 9.0));
    let number = col()
        .gap(2.0)
        .w(190.0)
        .child(muted(t("welcome.health.title")))
        .child(number)
        .child(row().gap(7.0).child(dot(9.0, color)).child(text(grade).semibold()));
    let named = |(title, place, tab): (String, &'static str, Tab)| {
        let name = title.clone();
        let line = row().gap(12.0).grow().child(text(title).grow()).child(muted(format!("{} ›", t(place))));
        button_of(Look::Ghost, line).pad_xy(8.0, 5.0).weight(400).label(name).on_click(move |app, cx| app.open(cx, tab))
    };
    // In line with the names, which are buttons and so have room around them.
    let edge = |words: El<'a>| words.margin(8.0, 0.0, 8.0, 0.0);
    let words = col().gap(6.0).grow().child(edge(muted(t("welcome.health.text")).wrapped()));
    let words = match health {
        Some(h) if h.named.is_empty() => words.child(edge(text(t("welcome.health.none")).semibold())),
        Some(h) => words.child(col().each(h.named.into_iter().map(named))),
        None => words,
    };
    card().pad_xy(20.0, 16.0).child(row().align(Align::Start).gap(20.0).min_h(118.0).child(number).child(words))
}

fn tile_look<'a>() -> El<'a> {
    let base = Paint::default().bg(SURFACE_FLAT).border(STROKE_SOFT);
    row()
        .gap(16.0)
        .pad_xy(18.0, 15.0)
        .radius(CORNER_CARD)
        .paint(base)
        .hover(base.bg(rgb(0x1E2537)).border(STROKE_STRONG))
        .press(base.bg(rgb(0x252E44)).border(STROKE_STRONG))
}

fn onwards<'a>() -> El<'a> {
    muted("›").size(FONT_DIALOG)
}

fn tile_view<'a>(tile: Tile) -> El<'a> {
    let tab = tile.tab;
    let words = col()
        .gap(3.0)
        .grow()
        .child(muted(t(tile.name)))
        .child(text(tile.status).size(FONT_DIALOG).semibold().color(tile.color))
        // A space keeps its line while there is nothing to say yet.
        .child(faint(if tile.detail.is_empty() { " ".into() } else { tile.detail }));
    tile_look()
        .key(tile.name)
        .label(t(tile.name))
        .on_click(move |app, cx| app.open(cx, tab))
        .child(stack().w(3.0).radius(2.0).bg(tile.color).align_self(Align::Stretch))
        .child(words)
        .child(onwards())
}

fn action<'a>(name: &'static str, tab: Tab) -> El<'a> {
    let detail = t(&format!("{name}.text")).to_string();
    let words = col().gap(3.0).grow().child(text(t(name)).size(FONT_LEAD).semibold()).child(muted(detail).wrapped());
    tile_look().label(t(name)).on_click(move |app, cx| app.open(cx, tab)).child(words).child(onwards())
}

#[cfg(test)]
mod tests {
    use nostos_checks::system_check::problem_checks::ProblemFacts;
    use nostos_checks::system_check::system_checks::CheckResult;

    use super::*;

    fn result(id: &str, status: CheckStatus) -> CheckResult {
        CheckResult { id: id.into(), status, outcome: "x".into(), args: vec![], action: None }
    }

    fn all_read(system: Vec<CheckResult>, security: Vec<CheckResult>, problems: Vec<CheckResult>) -> App {
        let mut app = App::for_test();
        for (page, results) in
            [(CheckPage::System, system), (CheckPage::Security, security), (CheckPage::Problems, problems)]
        {
            app.pages.checks.made_up(page, results);
        }
        app
    }

    #[test]
    fn it_reads_the_three_pages_it_sums_up_and_not_again() {
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        opened(&mut app, &mut cx);
        assert_eq!(problems_tile(&app).status, t("check.checking"));
        assert_eq!(health(&app), None);
        cx.settle(&mut app);
        assert!(health(&app).is_some());
        opened(&mut app, &mut cx);
        assert!(!app.activity.is_visible());
        assert_eq!(space_tile(&app).status, t("welcome.unread"), "read, and there was no drive");
    }

    #[test]
    fn a_tile_names_what_is_worst_and_how_many() {
        use CheckStatus::*;
        let system =
            vec![result("memory.speed", Problem), result("power.plan", Consider), result("storage.free", Good)];
        let app = all_read(system, vec![result("security.antivirus", Good)], vec![]);
        let tile = |page| check_tile(&app, "x", Tab::Home, page);
        let system = tile(CheckPage::System);
        assert_eq!((system.status, system.color), (tf!("welcome.fix", 1), DANGER));
        assert_eq!(system.detail, t("check.memory.speed.title"));
        let security = tile(CheckPage::Security);
        assert_eq!((security.status.as_str(), security.color), (t("welcome.good"), SUCCESS));
        assert_eq!(problems_tile(&app).status, t("welcome.problems.none"));
    }

    #[test]
    fn only_what_went_wrong_counts_as_a_problem() {
        use CheckStatus::*;
        let rows = [("problem.repair", Good), ("problem.autofix", Consider), ("problem.app.crash", Consider)];
        let app = all_read(vec![], vec![], rows.map(|(id, status)| result(id, status)).into());
        let tile = problems_tile(&app);
        assert_eq!((tile.status.as_str(), tile.color), (t("welcome.problems.one"), WARNING));
        assert_eq!(tile.detail, t("check.problem.app.crash.title"));
    }

    #[test]
    fn the_score_names_what_would_raise_it_with_problems_first() {
        use CheckStatus::*;
        let system = vec![
            result("storage.free", Consider),
            result("windows.gamemode", Consider),
            result("memory.speed", Problem),
        ];
        let security = vec![result("security.antivirus", Problem), result("security.firewall", Problem)];
        let app = all_read(system, security, vec![result("problem.app.crash", Consider)]);
        let health = health(&app).unwrap();
        assert_eq!(health.score, 100 - 3 * 12 - 2 * 4, "Game Mode is a matter of taste");
        let named: Vec<_> = health.named.iter().map(|(title, _, tab)| (title.as_str(), *tab)).collect();
        assert_eq!(
            named,
            [
                (t("check.memory.speed.title"), Tab::SystemCheck),
                (t("check.security.antivirus.title"), Tab::Security),
                (t("check.security.firewall.title"), Tab::Security),
            ]
        );
    }

    #[test]
    fn the_watcher_is_offered_until_it_is_answered() {
        let (mut app, mut cx) = (App::for_test(), Cx::default());
        let status = |app: &mut App, cx: &mut Cx, watch| {
            check::watch::loaded(app, cx, Some(ProblemFacts { watch, ..Default::default() }));
        };
        status(&mut app, &mut cx, WatchStatus::Off);
        assert!(!offers_watcher(&app), "nothing read yet");
        app.pages.checks.made_up(CheckPage::Problems, vec![]);
        assert!(offers_watcher(&app));
        for other in [WatchStatus::Unavailable, WatchStatus::On, WatchStatus::Stopped] {
            status(&mut app, &mut cx, other);
            assert!(!offers_watcher(&app));
        }
        status(&mut app, &mut cx, WatchStatus::Off);
        decline_watcher(&mut app);
        assert!(!offers_watcher(&app));
        assert_eq!(app.settings.watch_in_background, Some(false));
    }
}
