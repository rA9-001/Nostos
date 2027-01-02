//! Nostos' look: every colour, size and shape the window uses, named once, and the handful of
//! pieces its pages are built from.
//!
//! The surfaces are quiet and the meaning is loud: the only saturated things on screen carry
//! information. Sizes come from one scale and corners from four radii, picked by what a thing
//! is, never by how it looks in one place.

use std::borrow::Cow;

use crate::el::{El, Role, col, path, row, stack, text};
use crate::style::{Align, Color, Direction, Fill, Paint, rgb, rgba};

pub const WINDOW: Fill = Fill::gradient(rgb(0x0B0E17), rgb(0x080A11), Direction::Down);
pub const GLOW_VIOLET: Fill = Fill::gradient(rgba(0x207C_6CFF), rgba(0x007C_6CFF), Direction::Radial);
pub const GLOW_CYAN: Fill = Fill::gradient(rgba(0x1822_D3EE), rgba(0x0022_D3EE), Direction::Radial);
pub const SURFACE: Fill = Fill::gradient(rgb(0x181E2D), rgb(0x141926), Direction::Down);
pub const SURFACE_FLAT: Color = rgb(0x161B29);
/// Recessed: quoted values, fields, the tab strip.
pub const SURFACE_INSET: Color = rgb(0x0C0F18);
pub const SURFACE_HOVER: Color = rgba(0x14FF_FFFF);
pub const SURFACE_PRESSED: Color = rgba(0x0AFF_FFFF);
pub const STROKE: Color = rgb(0x22283A);
pub const STROKE_SOFT: Color = rgb(0x1A2030);
pub const STROKE_STRONG: Color = rgb(0x333D57);

pub const TEXT: Color = rgb(0xE9EDF7);
pub const MUTED: Color = rgb(0x93A0B8);
pub const FAINT: Color = rgb(0x66738C);
pub const WHITE: Color = rgb(0xFFFFFF);

pub const ACCENT: Color = rgb(0x8B7BFF);
pub const ACCENT_BRIGHT: Color = rgb(0xA99BFF);
pub const ACCENT_CYAN: Color = rgb(0x3ED9F0);
/// Marks the selected page and the one button that is the obvious next thing to press.
pub const ACCENT_FILL: Fill = Fill::gradient(rgb(0x7C6CFF), rgb(0x4F8CFF), Direction::Diagonal);
pub const ACCENT_FILL_HOVER: Fill = Fill::gradient(rgb(0x9083FF), rgb(0x649BFF), Direction::Diagonal);
pub const WORDMARK: Fill = Fill::gradient(rgb(0xFFFFFF), rgb(0x9FD0F2), Direction::Right);
pub const ACCENT_TINT: Color = rgba(0x2E7C_6CFF);
pub const ACCENT_TINT_SOFT: Color = rgba(0x1A7C_6CFF);

pub const SUCCESS: Color = rgb(0x3DDC97);
pub const SUCCESS_TINT: Color = rgba(0x243D_DC97);
pub const WARNING: Color = rgb(0xFFC24B);
pub const WARNING_TEXT: Color = rgb(0xFFD79A);
pub const WARNING_TINT: Color = rgba(0x1CFF_9A2E);
pub const WARNING_STROKE: Color = rgba(0x40FF_C24B);
pub const DANGER: Color = rgb(0xFF6B81);
pub const DANGER_TEXT: Color = rgb(0xFFB3BE);
pub const DANGER_TINT: Color = rgba(0x1FFF_6B81);
pub const DANGER_STROKE: Color = rgba(0x4DFF_6B81);
pub const INFO_TEXT: Color = rgb(0xB9C6FF);
pub const INFO_TINT: Color = rgba(0x1F6C_8CFF);
pub const INFO_STROKE: Color = rgba(0x4D6C_8CFF);
pub const SCRIM: Color = rgba(0xE60A_0C13);

/// Chips, small-capital labels.
pub const FONT_LABEL: f32 = 12.0;
/// Paths, ids, counts, annotations.
pub const FONT_DETAIL: f32 = 13.0;
pub const FONT_SECONDARY: f32 = 14.0;
pub const FONT_BODY: f32 = 15.0;
/// A row's own name.
pub const FONT_LEAD: f32 = 16.0;
pub const FONT_TITLE: f32 = 17.0;
pub const FONT_HEADING: f32 = 19.0;
pub const FONT_DIALOG: f32 = 21.0;
pub const FONT_DISPLAY: f32 = 24.0;

pub const CORNER_PANEL: f32 = 16.0;
pub const CORNER_CARD: f32 = 12.0;
pub const CORNER_CONTROL: f32 = 10.0;
pub const PILL: f32 = 999.0;

/// The colour a view model names, and the wash behind a chip in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Good,
    Warn,
    Bad,
    Info,
    Accent,
    Faint,
}

impl Tone {
    pub fn color(self) -> Color {
        match self {
            Self::Neutral => MUTED,
            Self::Good => SUCCESS,
            Self::Warn => WARNING,
            Self::Bad => DANGER,
            Self::Info => INFO_TEXT,
            Self::Accent => ACCENT_BRIGHT,
            Self::Faint => FAINT,
        }
    }

    pub fn tint(self) -> Color {
        match self {
            Self::Neutral | Self::Faint => SURFACE_HOVER,
            Self::Good => SUCCESS_TINT,
            Self::Warn => rgba(0x24FF_C24B),
            Self::Bad => rgba(0x24FF_6B81),
            Self::Info => INFO_TINT,
            Self::Accent => ACCENT_TINT,
        }
    }
}

pub mod icons {
    pub const GEAR: &str = "F0 M9.99,0.98 A11.20,11.20 0 0 1 14.01,0.98 L14.20,3.69 A8.60,8.60 0 0 1 16.32,4.56 L18.37,2.79 A11.20,11.20 0 0 1 21.21,5.63 L19.44,7.68 A8.60,8.60 0 0 1 20.31,9.80 L23.02,9.99 A11.20,11.20 0 0 1 23.02,14.01 L20.31,14.20 A8.60,8.60 0 0 1 19.44,16.32 L21.21,18.37 A11.20,11.20 0 0 1 18.37,21.21 L16.32,19.44 A8.60,8.60 0 0 1 14.20,20.31 L14.01,23.02 A11.20,11.20 0 0 1 9.99,23.02 L9.80,20.31 A8.60,8.60 0 0 1 7.68,19.44 L5.63,21.21 A11.20,11.20 0 0 1 2.79,18.37 L4.56,16.32 A8.60,8.60 0 0 1 3.69,14.20 L0.98,14.01 A11.20,11.20 0 0 1 0.98,9.99 L3.69,9.80 A8.60,8.60 0 0 1 4.56,7.68 L2.79,5.63 A11.20,11.20 0 0 1 5.63,2.79 L7.68,4.56 A8.60,8.60 0 0 1 9.80,3.69 Z M12.00,8.40 A3.60,3.60 0 0 0 12.00,15.60 A3.60,3.60 0 0 0 12.00,8.40 Z";
    pub const SEARCH: &str = "F0 M10.5,2.5 A8,8 0 1 1 10.5,18.5 A8,8 0 1 1 10.5,2.5 Z M10.5,4.5 A6,6 0 1 0 10.5,16.5 A6,6 0 1 0 10.5,4.5 Z M16.16,14.75 L21.4,19.99 L19.99,21.4 L14.75,16.16 Z";
    pub const FOLDER: &str = "F0 M2,5 L2,19.5 A1.5,1.5 0 0 0 3.5,21 L20.5,21 A1.5,1.5 0 0 0 22,19.5 L22,8 A1.5,1.5 0 0 0 20.5,6.5 L11.5,6.5 L9.5,3.5 L3.5,3.5 A1.5,1.5 0 0 0 2,5 Z M4,5.5 L8.6,5.5 L10.6,8.5 L20,8.5 L20,19 L4,19 Z";
    pub const FILE: &str = "F0 M5,2 L14,2 L19,7 L19,22 L5,22 Z M7,4 L7,20 L17,20 L17,8.5 L12.5,8.5 L12.5,4 Z";
    pub const MARK: &str = "F1 M2.39,10.49 L10.99,1.89 L12.61,3.51 L4.01,12.11 Z M11.81,1.89 L18.81,8.89 L17.19,10.51 L10.19,3.51 Z M5.15,10.5 L5.15,22.1 L2.85,22.1 L2.85,10.5 Z M3,19.85 L16,19.85 L16,22.15 L3,22.15 Z M10.5,13.85 L22.5,13.85 L22.5,16.15 L10.5,16.15 Z M9.19,14.69 L13.19,10.69 L14.81,12.31 L10.81,16.31 Z M10.81,13.69 L14.81,17.69 L13.19,19.31 L9.19,15.31 Z";
    pub const CHEVRON_DOWN: &str = "F1 M0.9,3.2 L1.9,2.2 L5,5.3 L8.1,2.2 L9.1,3.2 L5,7.3 Z";
    pub const CHEVRON_UP: &str = "F1 M0.9,6.8 L1.9,7.8 L5,4.7 L8.1,7.8 L9.1,6.8 L5,2.7 Z";
    pub const MINIMISE: &str = "F1 M0,0 L10,0 L10,1.2 L0,1.2 Z";
    pub const MAXIMISE: &str = "F0 M0,0 L10,0 L10,10 L0,10 Z M1.1,1.1 L1.1,8.9 L8.9,8.9 L8.9,1.1 Z";
    pub const RESTORE: &str = "F0 M0,2.6 L7.4,2.6 L7.4,10 L0,10 Z M1.1,3.7 L1.1,8.9 L6.3,8.9 L6.3,3.7 Z M2.6,0 L10,0 L10,7.4 L8.9,7.4 L8.9,1.1 L2.6,1.1 Z";
    pub const CLOSE: &str =
        "F1 M0.8,0 L5,4.2 L9.2,0 L10,0.8 L5.8,5 L10,9.2 L9.2,10 L5,5.8 L0.8,10 L0,9.2 L4.2,5 L0,0.8 Z";
    pub const CHECK: &str = "F1 M20.3,5.7 L9.1,16.9 L3.7,11.5 L5.5,9.7 L9.1,13.3 L18.5,3.9 Z";
}

type Text<'a> = Cow<'a, str>;

// ------------------------------------------------------------------ surfaces

pub fn panel<'a, S>() -> El<'a, S> {
    col().bg(SURFACE).border(STROKE).radius(CORNER_PANEL)
}

pub fn card<'a, S>() -> El<'a, S> {
    col().bg(SURFACE_FLAT).border(STROKE_SOFT).radius(CORNER_CARD)
}

/// Recessed: anything quoted back from the machine.
pub fn inset<'a, S>() -> El<'a, S> {
    col().bg(SURFACE_INSET).border(STROKE_SOFT).radius(CORNER_CONTROL).pad_xy(12.0, 10.0)
}

/// The frame around a search box or other bare input.
pub fn field<'a, S>() -> El<'a, S> {
    let base = Paint::default().bg(SURFACE_INSET).border(STROKE);
    row().paint(base).hover(base.border(STROKE_STRONG)).radius(CORNER_CONTROL).pad_xy(12.0, 9.0)
}

/// A strip of coloured light with something to say: a bar, words, and room for buttons.
pub fn banner<'a, S>(tone: Tone) -> El<'a, S> {
    let (tint, stroke) = match tone {
        Tone::Warn => (WARNING_TINT, WARNING_STROKE),
        Tone::Bad => (DANGER_TINT, DANGER_STROKE),
        _ => (INFO_TINT, INFO_STROKE),
    };
    row().bg(tint).border(stroke).radius(CORNER_CARD).pad_xy(14.0, 12.0).margin(0.0, 0.0, 0.0, 10.0)
}

/// The colour of a banner's title and of the bar at its left edge.
pub fn banner_text(tone: Tone) -> Color {
    match tone {
        Tone::Warn => WARNING_TEXT,
        Tone::Bad => DANGER_TEXT,
        _ => INFO_TEXT,
    }
}

// ---------------------------------------------------------------------- text

pub fn title<'a, S>(s: impl Into<Text<'a>>) -> El<'a, S> {
    text(s).size(FONT_TITLE).semibold()
}

pub fn muted<'a, S>(s: impl Into<Text<'a>>) -> El<'a, S> {
    text(s).size(FONT_SECONDARY).color(MUTED)
}

pub fn faint<'a, S>(s: impl Into<Text<'a>>) -> El<'a, S> {
    text(s).size(FONT_DETAIL).color(FAINT)
}

/// The small capitals that label a group of things.
pub fn section<'a, S>(s: impl Into<Text<'a>>) -> El<'a, S> {
    text(s).size(FONT_LABEL).bold().spacing(1.2).color(FAINT)
}

/// Quoted verbatim from the machine.
pub fn mono<'a, S>(s: impl Into<Text<'a>>) -> El<'a, S> {
    text(s).mono().size(FONT_DETAIL).color(MUTED)
}

/// A fact about one row, at the end of it.
pub fn chip<'a, S>(s: impl Into<Text<'a>>, tone: Tone) -> El<'a, S> {
    let label = text(s).size(FONT_LABEL).bold().spacing(0.4).color(tone.color());
    row().bg(tone.tint()).radius(PILL).pad_xy(10.0, 4.0).child(label)
}

/// An icon that takes the colour of the text around it.
pub fn icon<'a, S>(data: &'static str, size: f32) -> El<'a, S> {
    path(data, size, size)
}

// ------------------------------------------------------------------- buttons

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Plain,
    Accent,
    Danger,
    Ghost,
}

/// A button's shape and colours around content of its own. Follow with `on_click`.
pub fn button_of<'a, S>(look: Look, content: El<'a, S>) -> El<'a, S> {
    let p = Paint::default();
    let (base, hover, press) = match look {
        Look::Plain => (
            p.bg(SURFACE_FLAT).border(STROKE).fg(TEXT),
            p.bg(SURFACE_HOVER).border(STROKE_STRONG).fg(TEXT),
            p.bg(SURFACE_PRESSED).border(STROKE_STRONG).fg(TEXT),
        ),
        Look::Accent => (p.bg(ACCENT_FILL).fg(WHITE), p.bg(ACCENT_FILL_HOVER).fg(WHITE), p.bg(ACCENT_FILL).fg(WHITE)),
        Look::Danger => (
            p.bg(DANGER_TINT).border(DANGER_STROKE).fg(DANGER_TEXT),
            p.bg(DANGER_TINT).border(DANGER).fg(WHITE),
            p.bg(DANGER_TINT).border(DANGER_STROKE).fg(WHITE),
        ),
        Look::Ghost => (p.fg(MUTED), p.bg(SURFACE_HOVER).fg(TEXT), p.bg(SURFACE_PRESSED).fg(TEXT)),
    };
    let el = row().justify(Align::Center).paint(base).hover(hover).press(press);
    let el = el.radius(CORNER_CONTROL).pad_xy(16.0, 9.0).size(FONT_BODY).semibold().child(content);
    el.apply_if(look == Look::Accent, |el| el.shadow(5.0, 10.0, rgba(0x407C_6CFF)))
}

pub fn button<'a, S>(label: impl Into<Text<'a>>) -> El<'a, S> {
    button_of(Look::Plain, text(label))
}

pub fn accent<'a, S>(label: impl Into<Text<'a>>) -> El<'a, S> {
    button_of(Look::Accent, text(label))
}

pub fn danger<'a, S>(label: impl Into<Text<'a>>) -> El<'a, S> {
    button_of(Look::Danger, text(label))
}

pub fn ghost<'a, S>(label: impl Into<Text<'a>>) -> El<'a, S> {
    button_of(Look::Ghost, text(label))
}

/// Makes any of the buttons above smaller.
pub fn compact<S>(button: El<'_, S>) -> El<'_, S> {
    button.pad_xy(11.0, 5.0).size(FONT_DETAIL)
}

/// A square button with nothing but an icon in it. Give it a `label` and a `tip`.
pub fn icon_button<'a, S>(data: &'static str, size: f32) -> El<'a, S> {
    let glyph = path(data, size, size).rotate_on_hover(if data == icons::GEAR { 45.0 } else { 0.0 });
    let b = button_of(Look::Ghost, glyph).pad(0.0).w(38.0).h(38.0).radius(CORNER_CARD);
    let hover = Paint::default().bg(SURFACE_HOVER).fg(ACCENT_BRIGHT);
    b.hover(hover)
}

/// One of two or three buttons in a pill; the selected one is the view on screen.
pub fn mode_tab<'a, S>(label: impl Into<Text<'a>>, selected: bool) -> El<'a, S> {
    let p = Paint::default();
    let (base, hover) = if selected {
        (p.bg(ACCENT_FILL).fg(WHITE), p.bg(ACCENT_FILL).fg(WHITE))
    } else {
        (p.fg(MUTED), p.bg(SURFACE_HOVER).fg(TEXT))
    };
    let el = row().justify(Align::Center).paint(base).hover(hover).radius(PILL).pad_xy(12.0, 5.0);
    el.size(FONT_BODY).semibold().role(Role::Tab(selected)).child(text(label))
}

/// A page's own sub-tabs: larger, on an inset track (see [`sub_track`]).
pub fn sub_tab<'a, S>(label: impl Into<Text<'a>>, selected: bool) -> El<'a, S> {
    let el = mode_tab(label, selected).pad_xy(22.0, 9.0).size(FONT_LEAD).min_w(130.0);
    el.color(if selected { WHITE } else { TEXT })
}

pub fn sub_track<'a, S>() -> El<'a, S> {
    row().bg(SURFACE_INSET).border(STROKE_STRONG).radius(PILL).pad(4.0).gap(4.0)
}

// ------------------------------------------------------------------- choices

pub fn check<'a, S>(label: impl Into<Text<'a>>, checked: bool) -> El<'a, S> {
    check_of(text(label), checked)
}

pub fn check_of<'a, S>(label: El<'a, S>, checked: bool) -> El<'a, S> {
    let p = Paint::default();
    let paint = if checked { p.bg(ACCENT_FILL) } else { p.bg(SURFACE_INSET).border(STROKE_STRONG) };
    let tick = path(icons::CHECK, 12.0, 12.0).color(if checked { WHITE } else { Color::NONE });
    let mark = stack().w(20.0).h(20.0).radius(6.0).paint(paint).pad(4.0).child(tick);
    row().gap(11.0).role(Role::Check(checked)).child(mark).child(label)
}

pub fn radio<'a, S>(label: El<'a, S>, chosen: bool) -> El<'a, S> {
    let dot = stack().radius(5.0).bg(if chosen { ACCENT_BRIGHT } else { Color::NONE });
    let ring = stack().w(20.0).h(20.0).radius(10.0).bg(SURFACE_INSET).pad(5.0);
    let ring = ring.border(if chosen { ACCENT } else { STROKE_STRONG }).child(dot);
    row().gap(11.0).role(Role::Radio(chosen)).child(ring).child(label)
}

/// The closed face of a combo box. Follow with `choices`.
pub fn combo<'a, S>(shown: impl Into<Text<'a>>) -> El<'a, S> {
    let base = Paint::default().bg(SURFACE_INSET).border(STROKE).fg(TEXT);
    let el = row().gap(10.0).paint(base).hover(base.border(STROKE_STRONG)).radius(CORNER_CONTROL).pad_xy(12.0, 9.0);
    el.child(text(shown).grow()).child(path(icons::CHEVRON_DOWN, 10.0, 10.0).color(MUTED))
}

// ------------------------------------------------------------------- dialogs

/// Darkens the window and puts `body` in its middle. Nothing behind it can be reached.
pub fn dialog<'a, S>(body: El<'a, S>) -> El<'a, S> {
    let body = body.bg(SURFACE).border(STROKE_STRONG).radius(18.0).shadow(20.0, 34.0, rgba(0xA000_0000)).appear();
    col().bg(SCRIM).blocks().justify(Align::Center).align(Align::Center).pad_xy(0.0, 26.0).child(body)
}

/// A dot in a colour that says how something is.
pub fn dot<'a, S>(size: f32, color: Color) -> El<'a, S> {
    stack().w(size).h(size).radius(size / 2.0).bg(color)
}

pub fn divider<'a, S>() -> El<'a, S> {
    stack().h(1.0).bg(STROKE)
}
