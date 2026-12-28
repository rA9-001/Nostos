//! Every piece of the toolkit in one window, for looking at while changing it.
#![windows_subsystem = "windows"]

use nostos_ui::theme::{self, Look, Tone, icons};
use nostos_ui::*;

struct State {
    clicks: u32,
    search: String,
    page: usize,
    checked: bool,
    choice: usize,
    dialog: bool,
    busy: Option<f32>,
}

type E<'a> = El<'a, State>;

fn main() {
    let state =
        State { clicks: 0, search: String::new(), page: 0, checked: true, choice: 2, dialog: false, busy: Some(0.3) };
    let options = WindowOptions {
        title: "Nostos UI gallery",
        size: (1260.0, 840.0),
        min_size: (1024.0, 690.0),
        maximised: false,
        view,
        start: |_, _| {},
        escape: |s, _| s.dialog = false,
    };
    // `gallery <folder>` draws pictures instead of opening a window.
    let shown = match std::env::args().nth(1) {
        Some(folder) => pictures(state, options, &folder),
        None => run(state, options).map(drop),
    };
    if let Err(e) = shown {
        eprintln!("{e}");
    }
}

fn pictures(state: State, options: WindowOptions<State>, to: &str) -> windows::core::Result<()> {
    let mut s = Stage::new(state, options, 1.0)?;
    s.save_png(&format!("{to}/gallery-1.png"))?;
    s.click_on("Search");
    s.type_text("hello");
    s.click_on("Choice 2");
    s.save_png(&format!("{to}/gallery-2.png"))?;
    s.click_on("Choice 4");
    s.wheel(700.0, 700.0, -5.0);
    s.click_on("Settings");
    s.save_png(&format!("{to}/gallery-3.png"))
}

fn view(s: &State, v: Viewport) -> E<'_> {
    let glow = |f| stack().w(700.0).h(700.0).bg(f);
    let body = col()
        .pad(24.0)
        .gap(16.0)
        .child(header(s, v))
        .child(row().align(Align::Stretch).gap(16.0).grow().child(sidebar(s)).child(content(s).grow()));
    stack()
        .child(
            stack()
                .clip()
                .align(Align::Start)
                .child(glow(theme::GLOW_VIOLET).align_self(Align::Start))
                .child(glow(theme::GLOW_CYAN).align_self(Align::End)),
        )
        .child(body)
        .when(s.dialog, || {
            theme::dialog(
                col()
                    .w(480.0)
                    .pad(26.0)
                    .gap(14.0)
                    .child(text("Sure?").size(theme::FONT_DIALOG).semibold())
                    .child(theme::muted("Nothing behind this can be clicked or reached with Tab.").wrapped())
                    .child(
                        row()
                            .justify(Align::End)
                            .gap(10.0)
                            .child(theme::ghost("Cancel").on_click(|s: &mut State, _| s.dialog = false))
                            .child(theme::accent("Do it").on_click(|s: &mut State, _| {
                                s.dialog = false;
                                s.clicks += 100;
                            })),
                    ),
            )
        })
}

fn header(s: &State, v: Viewport) -> E<'_> {
    row()
        .gap(12.0)
        .drags_window()
        .child(path(icons::MARK, 22.0, 22.0).color(theme::ACCENT_FILL))
        .child(text("Nostos").size(theme::FONT_DISPLAY).bold().color(theme::WORDMARK))
        .child(theme::chip("Service connected", Tone::Good))
        .child(stack().grow())
        .child(theme::button(format!("Clicked {}", s.clicks)).on_click(|s: &mut State, _| s.clicks += 1))
        .child(
            theme::icon_button(icons::GEAR, 18.0)
                .label("Settings")
                .tip("Settings")
                .on_click(|s: &mut State, _| s.dialog = true),
        )
        .child(theme::icon_button(icons::MINIMISE, 10.0).label("Minimise").on_click(|_, cx| cx.minimise()))
        .child(
            theme::icon_button(if v.maximised { icons::RESTORE } else { icons::MAXIMISE }, 10.0)
                .label("Maximise")
                .on_click(|_, cx| cx.toggle_maximise()),
        )
        .child(theme::icon_button(icons::CLOSE, 10.0).label("Close").on_click(|_, cx| cx.close()))
}

fn sidebar(s: &State) -> E<'_> {
    theme::panel().w(196.0).pad(10.0).gap(4.0).child(theme::section("OVERVIEW").margin(8.0, 6.0, 0.0, 6.0)).each(
        ["Home", "Watcher", "Tweaks", "Games"].into_iter().enumerate().map(|(i, name)| {
            let base = Paint::default().fg(theme::MUTED);
            let el = if s.page == i {
                row().paint(base.bg(theme::ACCENT_FILL).fg(theme::WHITE))
            } else {
                row().paint(base).hover(base.bg(theme::SURFACE_HOVER).fg(theme::TEXT))
            };
            el.pad_xy(12.0, 9.0)
                .radius(theme::CORNER_CONTROL)
                .semibold()
                .child(text(name))
                .on_click(move |s: &mut State, _| s.page = i)
        }),
    )
}

fn content(s: &State) -> E<'_> {
    let top = theme::panel().pad(18.0).gap(14.0)
        .child(theme::title("Pieces"))
        .child(theme::muted("A longer paragraph that wraps when the window gets too narrow to hold it on one line, which this one is long enough to show at most sizes of the window.").wrapped())
        .child(row().gap(10.0)
            .child(theme::accent("Accent").on_click(|s: &mut State, cx| {
                s.busy = None;
                cx.after(std::time::Duration::from_secs(2), |s: &mut State, _| s.busy = Some(0.8));
            }))
            .child(theme::button("Plain").on_click(|s: &mut State, _| s.busy = Some(0.1)))
            .child(theme::danger("Danger").on_click(|_, _| {}))
            .child(theme::ghost("Ghost").on_click(|_, _| {}))
            .child(theme::compact(theme::button_of(Look::Plain, text("Disabled"))).enabled(false).on_click(|_, _| {}))
            .child(theme::check("Checked", s.checked).on_click(|s: &mut State, _| s.checked ^= true))
            .child(ring(18.0)))
        .child(row().gap(10.0)
            .child(theme::field().grow().child(input("search", &s.search, "Search…", |s: &mut State, _, v| s.search = v).grow()))
            .child(theme::combo(format!("Choice {}", s.choice)).w(180.0).choices((0..20).map(|i| format!("Choice {i}")).collect(), Some(s.choice), |s: &mut State, _, i| s.choice = i)))
        .child(progress(s.busy))
        .child(row().gap(8.0).each([Tone::Good, Tone::Warn, Tone::Bad, Tone::Info, Tone::Accent, Tone::Neutral].map(|t| theme::chip(format!("{t:?}"), t))))
        .child(theme::inset().child(select_text("quote", "HKLM\\SOFTWARE\\Nostos = 1").mono()));
    let rows = list(
        "rows",
        10_000,
        64.0,
        |i| i as u64,
        |i| {
            let base = Paint::default().bg(theme::SURFACE_FLAT).border(theme::STROKE_SOFT);
            row()
                .paint(base)
                .hover(base.border(theme::STROKE_STRONG))
                .radius(theme::CORNER_CARD)
                .pad(12.0)
                .gap(12.0)
                .margin(0.0, 0.0, 0.0, 8.0)
                .child(theme::dot(8.0, if i % 3 == 0 { theme::SUCCESS } else { theme::FAINT }))
                .child(
                    col()
                        .grow()
                        .gap(2.0)
                        .child(text(format!("Row {i}")).size(theme::FONT_LEAD).semibold())
                        .child(theme::faint("Something about it")),
                )
                .child(theme::compact(theme::button("Open")).on_click(move |s: &mut State, _| s.clicks = i as u32))
        },
    );
    col().gap(12.0).child(top).child(rows.grow())
}
