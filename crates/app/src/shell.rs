//! The frame around every page: title bar, connection, what is going on, the way to the pages,
//! and the two dialogs.

use nostos_core::paths;
use nostos_core::updates::current_version;
use nostos_ui::Viewport;

use crate::app::{App, Tab};
use crate::kit::*;
use crate::startup::StartupStep;
use crate::{pages, start, updating};

pub const TITLE: &str = "Nostos";

pub fn view(app: &App, window: Viewport) -> El<'_> {
    let glow = |size: f32, fill, side: Align| stack().w(size).h(size).bg(fill).align_self(side);
    let light = stack()
        .clip()
        .align(Align::Start)
        .child(glow(1700.0, GLOW_VIOLET, Align::Start).margin(-720.0, -1000.0, 0.0, 0.0))
        .child(glow(1500.0, GLOW_CYAN, Align::End).margin(0.0, -1020.0, -560.0, 0.0));
    let body = col()
        .pad_ltrb(22.0, 46.0, 22.0, 18.0)
        .child(header(app))
        .child(activity(app))
        .with(app.update.as_ref(), |release| update_banner(app, release))
        .when(shows_setup_banner(app), || setup_banner(app))
        .child(row().align(Align::Stretch).gap(14.0).grow().child(sidebar(app)).child(page(app).grow()));
    stack()
        .child(light)
        .child(body)
        .with(app.setup.as_ref(), |steps| setup(steps))
        .when(app.show_settings, || settings(app, window))
        .child(title_bar(window))
}

// ------------------------------------------------------------------- the top

fn title_bar<'a>(window: Viewport) -> El<'a> {
    let caption = |data, w: f32, h: f32, key: &'static str| {
        let glyph = path(data, w, h);
        button_of(Look::Ghost, glyph).pad(0.0).w(38.0).h(30.0).radius(9.0).label(t(key)).tip(t(key))
    };
    let red = Paint::default().bg(DANGER).fg(WHITE);
    let (size_icon, size_key) =
        if window.maximised { (icons::RESTORE, "window.restore") } else { (icons::MAXIMISE, "window.maximise") };
    let mark = stack().w(22.0).h(22.0).radius(7.0).bg(ACCENT_FILL).pad(3.5);
    let bar = row()
        .h(40.0)
        .pad_ltrb(16.0, 0.0, 8.0, 0.0)
        .drags_window()
        .child(mark.child(path(icons::MARK, 15.0, 15.0).color(WHITE)))
        .child(text(TITLE).bold().color(WORDMARK).margin(10.0, 0.0, 0.0, 0.0))
        .child(stack().grow())
        .child(caption(icons::MINIMISE, 10.0, 1.2, "window.minimise").on_click(|_, cx| cx.minimise()))
        .child(caption(size_icon, 10.0, 10.0, size_key).on_click(|_, cx| cx.toggle_maximise()))
        .child(caption(icons::CLOSE, 10.0, 10.0, "window.close").hover(red).on_click(|_, cx| cx.close()));
    col().child(bar)
}

/// Who makes the changes, or that nobody can yet.
fn connection(app: &App) -> String {
    match &app.backend {
        Some(backend) => backend.description(),
        None if app.detached => t("connection.removed").into(),
        None => t("connection.connecting").into(),
    }
}

fn header(app: &App) -> El<'_> {
    let fact = |words: String| {
        let words = text(words).size(FONT_DETAIL).color(MUTED);
        row().bg(SURFACE_HOVER).radius(PILL).pad_xy(10.0, 4.0).child(words)
    };
    let managed = match app.outstanding() {
        1 => t("app.managed.one").into(),
        n => tf!("app.managed.many", n),
    };
    let update = app.update.as_ref().map(|u| u.version);
    let p = Paint::default();
    let base = if update.is_some() { p.bg(INFO_TINT).fg(INFO_TEXT) } else { p.bg(SURFACE_HOVER).fg(MUTED) };
    let version = row()
        .paint(base)
        .hover(p.bg(ACCENT_TINT).fg(ACCENT_BRIGHT))
        .radius(PILL)
        .pad_xy(10.0, 4.0)
        .child(text(updating::describe_version(current_version(), update)).size(FONT_DETAIL))
        .tip(tf!("app.version.tip", nostos_sys::paths::current_exe().display().to_string()))
        .on_click(open_settings);
    let history = if app.tab == Tab::History { accent(t("tab.history")) } else { button(t("tab.history")) };
    row()
        .margin(2.0, 0.0, 2.0, 14.0)
        .gap(7.0)
        .child(fact(connection(app)))
        .child(fact(managed))
        .child(version)
        .child(stack().grow())
        .child(button(t("app.refresh")).enabled(!app.busy && !app.detached).on_click(|app, cx| app.refresh(cx)))
        .child(history.on_click(|app, cx| app.open(cx, Tab::History)))
        .child(
            icon_button(icons::GEAR, 18.0)
                .label(t("settings.title"))
                .tip(t("app.settings.tip"))
                .on_click(open_settings),
        )
}

fn activity(app: &App) -> El<'_> {
    let a = &app.activity;
    let working = a.is_visible();
    let status = app.status().filter(|s| !s.headline.trim().is_empty());
    let (title, detail, is_problem) = if working {
        let step = a
            .step()
            .unwrap_or_else(|| t(if a.page().is_none() { "activity.saved.first" } else { "activity.working.detail" }));
        let step = match a.others() {
            0 => step.to_string(),
            n => format!("{step}  ·  {}", tf!("activity.others", n)),
        };
        (a.caption().unwrap_or_else(|| t("activity.working")).to_string(), step, false)
    } else {
        let status =
            status.unwrap_or_else(|| crate::change_summary::ChangeSummary::new(t("activity.ready"), None, false));
        let detail = status.detail.filter(|d| !d.trim().is_empty()).unwrap_or_else(|| match app.outstanding() {
            0 => t("activity.changes.none").into(),
            1 => t("activity.changes.one").into(),
            n => tf!("activity.changes.many", n),
        });
        (status.headline, detail, status.is_problem)
    };
    let lamp = stack().w(22.0).h(22.0).margin(0.0, 0.0, 14.0, 0.0);
    let lamp = if working { lamp.child(ring(22.0)) } else { lamp.pad(6.5).child(dot(9.0, SUCCESS)) };
    let words = col()
        .gap(3.0)
        .grow()
        .child(text(title).live().size(FONT_LEAD).semibold().color(if is_problem { DANGER_TEXT } else { TEXT }))
        .child(muted(detail.clone()).tip(detail))
        .child(progress(a.fraction()).h(4.0).margin(0.0, 5.0, 0.0, 0.0).opacity(if working { 1.0 } else { 0.0 }));
    panel().pad_xy(16.0, 13.0).margin(0.0, 0.0, 0.0, 12.0).child(
        row()
            .child(lamp)
            .child(words)
            .with(a.fraction().filter(|_| working), |f| {
                let percent = format!("{} %", (f * 100.0).round() as i32);
                text(percent).size(FONT_LEAD).semibold().color(ACCENT_BRIGHT).margin(14.0, 0.0, 0.0, 0.0)
            })
            .with(a.page().filter(|p| working && *p != app.tab), |page| {
                compact(button(t("activity.show")))
                    .margin(12.0, 0.0, 0.0, 0.0)
                    .on_click(move |app, cx| app.open(cx, page))
            })
            .when(app.is_live(), || {
                let ago = faint(app.last_updated_text());
                row().bg(SURFACE_HOVER).radius(PILL).pad_xy(10.0, 4.0).margin(14.0, 0.0, 0.0, 0.0).child(ago)
            }),
    )
}

// ------------------------------------------------------------------- banners

fn update_banner<'a>(app: &App, release: &'a nostos_core::updates::ReleaseInfo) -> El<'a> {
    let detail = tf!("update.available.detail", current_version().to_string());
    notice(Tone::Info, tf!("update.available.title", release.version.to_string()), [muted(detail).wrapped()]).child(
        accent(t("banner.update.install"))
            .enabled(app.can_install_update())
            .on_click(|app, cx| app.install_update(cx, false)),
    )
}

fn shows_setup_banner(app: &App) -> bool {
    app.setup.is_none()
        && !app.detached
        && app.backend.is_some()
        && (!app.machine_scope || !app.service_ready || app.notice.is_some())
}

fn setup_banner(app: &App) -> El<'_> {
    let portable = app.live && paths::is_portable();
    let title = match (app.service_ready, app.service_needs_repair) {
        (false, _) => "banner.service.missing",
        (true, true) => "banner.service.broken",
        (true, false) => "banner.service.known",
    };
    let explain = (!app.service_ready && !portable).then(|| muted(t("banner.service.explain")).wrapped());
    let words = explain.into_iter().chain(app.notice.as_deref().map(|n| muted(n).wrapped()));
    let action = if app.service_ready { "banner.service.repair" } else { "banner.service.enable" };
    notice(Tone::Warn, t(title), words).when(!portable, || {
        button(t(action))
            .enabled(!app.busy && (!app.service_ready || app.service_needs_repair))
            .on_click(|app, cx| start::connect(app, cx, true))
    })
}

// --------------------------------------------------------------- finding pages

/// The pages reached from one entry of the sidebar, the first one from the entry itself.
struct Entry {
    label: &'static str,
    pages: &'static [(Tab, &'static str)],
}

const SIDEBAR: [(&str, &[Entry]); 3] = [
    (
        "nav.overview",
        &[
            Entry { label: "tab.home", pages: &[(Tab::Home, "tab.welcome"), (Tab::SystemCheck, "tab.check")] },
            Entry { label: "tab.problems", pages: &[(Tab::Problems, "tab.problems")] },
        ],
    ),
    (
        "nav.optimize",
        &[
            Entry { label: "tab.tweaks", pages: &[(Tab::Tweaks, "tab.tweaks"), (Tab::Profiles, "tab.profiles")] },
            Entry { label: "tab.startup", pages: &[(Tab::Startup, "tab.startup")] },
            Entry { label: "tab.network", pages: &[(Tab::Network, "tab.network")] },
            Entry {
                label: "tab.securityprivacy",
                pages: &[(Tab::Security, "tab.security"), (Tab::Privacy, "tab.privacy")],
            },
            Entry { label: "tab.games", pages: &[(Tab::Games, "tab.games"), (Tab::Nvidia, "tab.nvidia")] },
        ],
    ),
    (
        "nav.system",
        &[
            Entry { label: "tab.updates", pages: &[(Tab::Updates, "tab.updates")] },
            Entry { label: "tab.appsstorage", pages: &[(Tab::Apps, "tab.apps"), (Tab::Cleanup, "tab.cleanup")] },
        ],
    ),
];

impl Entry {
    fn holds(&self, tab: Tab) -> bool {
        self.pages.iter().any(|p| p.0 == tab)
    }
}

fn sidebar(app: &App) -> El<'_> {
    let entry = |e: &'static Entry| {
        let p = Paint::default();
        let selected = e.holds(app.tab);
        let (base, hover) = if selected {
            (p.bg(ACCENT_FILL).fg(WHITE), p.bg(ACCENT_FILL).fg(WHITE))
        } else {
            (p.fg(MUTED), p.bg(SURFACE_HOVER).fg(TEXT))
        };
        row()
            .paint(base)
            .hover(hover)
            .radius(9.0)
            .pad_xy(12.0, 8.0)
            .semibold()
            .role(Role::Tab(selected))
            .child(text(t(e.label)))
            .on_click(move |app, cx| app.open(cx, e.pages[0].0))
    };
    panel().w(212.0).pad(8.0).gap(2.0).each(SIDEBAR.iter().enumerate().flat_map(move |(i, (group, entries))| {
        let above = if i == 0 { 6.0 } else { 16.0 };
        let head = section(t(group).to_uppercase()).margin(12.0, above, 0.0, 6.0);
        std::iter::once(head).chain(entries.iter().map(entry))
    }))
}

fn page(app: &App) -> El<'_> {
    let entries = SIDEBAR.iter().flat_map(|(_, entries)| *entries);
    let pages = entries.filter(|e| e.holds(app.tab)).flat_map(|e| e.pages);
    let shown = pages.filter(|(tab, _)| *tab != Tab::Nvidia || pages::nvidia::is_available(app));
    let shown: Vec<_> = shown.collect();
    col()
        .when(shown.len() > 1, || {
            sub_track().align_self(Align::Start).margin(0.0, 0.0, 0.0, 12.0).each(
                shown
                    .iter()
                    .map(|&&(tab, label)| sub_tab(t(label), tab == app.tab).on_click(move |app, cx| app.open(cx, tab))),
            )
        })
        .child(pages::view(app).key(app.tab).grow())
}

// ------------------------------------------------------------------- dialogs

fn setup(steps: &[StartupStep; 4]) -> El<'_> {
    let words = col()
        .gap(5.0)
        .child(text(t("setup.title")).size(FONT_DISPLAY).bold())
        .child(muted(t("setup.detail")).wrapped());
    let steps = col().gap(10.0).each(steps.iter().map(|step| {
        let glyph = text(step.glyph()).size(FONT_LEAD).color(step.tone().color()).w(30.0);
        let words = col().gap(2.0).grow().child(text(step.title()));
        row().child(glyph).child(words.when(!step.detail.is_empty(), || faint(step.detail.as_str()).wrapped()))
    }));
    dialog(col().w(508.0).pad(30.0).gap(18.0).child(words).child(steps).child(progress(None).h(3.0)))
}

pub fn open_settings(app: &mut App, cx: &mut Cx) {
    app.show_settings = true;
    pages::settings::opened(app, cx);
}

fn close_settings(app: &mut App, _: &mut Cx) {
    app.show_settings = false;
}

fn settings(app: &App, window: Viewport) -> El<'_> {
    let tile = stack().w(34.0).h(34.0).radius(11.0).bg(ACCENT_TINT).pad(8.5);
    let tile = tile.margin(0.0, 0.0, 13.0, 0.0).child(icon(icons::GEAR, 17.0).color(ACCENT_BRIGHT));
    let close = icon_button(icons::CLOSE, 11.0).label(t("window.close")).on_click(close_settings);
    let head = row()
        .pad_ltrb(24.0, 20.0, 16.0, 14.0)
        .child(tile)
        .child(text(t("settings.title")).size(FONT_DIALOG).bold().grow())
        .child(close);
    dialog(
        col()
            .w(752.0)
            .max_h((window.height - 52.0).min(800.0))
            .clip()
            .child(head)
            .child(divider())
            .child(scroll("settings", pages::settings::view(app)).grow()),
    )
}

/// Escape closes what lies on top.
pub fn escape(app: &mut App, cx: &mut Cx) {
    if app.show_settings {
        close_settings(app, cx);
    }
}
