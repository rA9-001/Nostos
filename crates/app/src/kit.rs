//! What a page is written with: the toolkit's pieces, fixed to this program's state so handlers
//! need no type annotations, and the texts of the current language.

use std::borrow::Cow;

use nostos_core::localization;
use nostos_ui::theme as th;

pub use nostos_core::localization::Arg;
pub use nostos_ui::el::{Role, hash};
pub use nostos_ui::theme::*;
pub use nostos_ui::{Align, Color, Fill, Image, Paint};

use crate::app::App;

pub type El<'a> = nostos_ui::El<'a, App>;
pub type Cx = nostos_ui::Cx<App>;
type Text<'a> = Cow<'a, str>;

/// The text for a key, in the current language.
pub fn t(key: &str) -> &str {
    localization::get(key)
}

/// A text with its places filled in: `tf!("setup.profiles.existing", count)`.
#[macro_export]
macro_rules! tf {
    ($key:expr $(, $arg:expr)+ $(,)?) => {
        nostos_core::localization::format($key, &[$(nostos_core::localization::Arg::from($arg)),+])
    };
}
pub use crate::tf;

/// Something to say that is looked up each time it is shown, so it follows the language.
pub type Words = Box<dyn Fn() -> String>;

macro_rules! pieces {
    ($($from:path => $name:ident($($arg:ident: $ty:ty),*);)*) => {$(
        pub fn $name<'a>($($arg: $ty),*) -> El<'a> {
            $from($($arg),*)
        }
    )*};
}

pieces! {
    nostos_ui::row => row();
    nostos_ui::col => col();
    nostos_ui::stack => stack();
    nostos_ui::wrap => wrap();
    nostos_ui::grid => grid(columns: usize);
    nostos_ui::text => text(s: impl Into<Text<'a>>);
    nostos_ui::select_text => select_text(key: &str, s: impl Into<Text<'a>>);
    nostos_ui::scroll => scroll(key: &str, child: El<'a>);
    nostos_ui::path => path(data: &'static str, w: f32, h: f32);
    nostos_ui::image => image(picture: &Image, w: f32, h: f32);
    nostos_ui::progress => progress(value: Option<f32>);
    nostos_ui::ring => ring(size: f32);
    th::panel => panel();
    th::card => card();
    th::inset => inset();
    th::field => field();
    th::title => title(s: impl Into<Text<'a>>);
    th::muted => muted(s: impl Into<Text<'a>>);
    th::faint => faint(s: impl Into<Text<'a>>);
    th::section => section(s: impl Into<Text<'a>>);
    th::mono => mono(s: impl Into<Text<'a>>);
    th::chip => chip(s: impl Into<Text<'a>>, tone: Tone);
    th::icon => icon(data: &'static str, size: f32);
    th::button_of => button_of(look: Look, content: El<'a>);
    th::button => button(s: impl Into<Text<'a>>);
    th::accent => accent(s: impl Into<Text<'a>>);
    th::danger => danger(s: impl Into<Text<'a>>);
    th::ghost => ghost(s: impl Into<Text<'a>>);
    th::compact => compact(button: El<'a>);
    th::icon_button => icon_button(data: &'static str, size: f32);
    th::mode_tab => mode_tab(s: impl Into<Text<'a>>, selected: bool);
    th::sub_tab => sub_tab(s: impl Into<Text<'a>>, selected: bool);
    th::sub_track => sub_track();
    th::check => check(s: impl Into<Text<'a>>, checked: bool);
    th::check_of => check_of(label: El<'a>, checked: bool);
    th::radio => radio(label: El<'a>, chosen: bool);
    th::combo => combo(shown: impl Into<Text<'a>>);
    th::dialog => dialog(body: El<'a>);
    th::dot => dot(size: f32, color: Color);
    th::divider => divider();
}

pub fn input<'a>(
    key: &str,
    value: &'a str,
    hint: impl Into<Text<'a>>,
    change: impl Fn(&mut App, &mut Cx, String) + 'static,
) -> El<'a> {
    nostos_ui::input(key, value, hint, change)
}

/// See [`nostos_ui::fit`]: arranged by the width there is.
pub fn fit<'a>(build: impl Fn(f32) -> El<'a> + 'a) -> El<'a> {
    nostos_ui::fit(build)
}

/// See [`nostos_ui::list`]: only the rows on screen are built.
pub fn list<'a>(
    name: &str,
    count: usize,
    estimate: f32,
    key: impl Fn(usize) -> u64 + 'a,
    build: impl Fn(usize) -> El<'a> + 'a,
) -> El<'a> {
    nostos_ui::list(name, count, estimate, key, build)
}

// ------------------------------------------------------- pieces several pages share

/// A strip of coloured light with a title, words and maybe a button at its end.
pub fn notice<'a>(tone: Tone, title: impl Into<Text<'a>>, body: impl IntoIterator<Item = El<'a>>) -> El<'a> {
    let words = text(title).semibold().wrapped().color(banner_text(tone));
    let bar = stack().w(3.0).radius(2.0).bg(banner_text(tone)).margin(0.0, 1.0, 0.0, 1.0).align_self(Align::Stretch);
    let words = col().gap(3.0).grow().child(words).each(body);
    th::banner(tone).gap(15.0).child(bar).child(words)
}

/// A search box: the glass, then a bare input.
pub fn search<'a>(
    key: &str,
    value: &'a str,
    hint: impl Into<Text<'a>>,
    change: impl Fn(&mut App, &mut Cx, String) + 'static,
) -> El<'a> {
    field().gap(10.0).child(icon(icons::SEARCH, 14.0).color(FAINT)).child(input(key, value, hint, change).grow())
}

/// Takes the room there is, and keeps lines no longer than is comfortable to read.
pub fn readable(words: El<'_>) -> El<'_> {
    row().align(Align::Start).grow().child(words.grow().max_w(980.0))
}

/// The quiet picture and sentence where a list would be.
pub fn empty<'a>(glyph: &'static str, color: Color, words: impl Into<Text<'a>>) -> El<'a> {
    let tile = stack().w(52.0).h(52.0).radius(CORNER_PANEL).bg(SURFACE_INSET).border(STROKE_SOFT).pad(15.0);
    let tile = tile.align_self(Align::Center).child(icon(glyph, 20.0).color(color));
    col().gap(12.0).child(tile).child(muted(words).wrapped().text_align(Align::Center))
}

/// The look of a row in a list: nothing until the pointer is on it, or it is the chosen one.
pub fn row_look<'a>(selected: bool) -> El<'a> {
    let p = Paint::default();
    let (base, hover) = if selected {
        (p.bg(ACCENT_TINT).border(ACCENT), p.bg(ACCENT_TINT).border(ACCENT))
    } else {
        (p, p.bg(SURFACE_HOVER).border(STROKE_SOFT))
    };
    row().paint(base).hover(hover).radius(CORNER_CARD).pad_xy(13.0, 11.0)
}

/// An on/off switch. It only shows: the click belongs on it or on the row around it. Both knobs
/// are always there and one of them is invisible, so a change fades over.
pub fn switch<'a>(on: bool, w: f32, h: f32) -> El<'a> {
    let inset = (h / 6.5).round();
    let knob = |color| dot(h - 2.0 * inset, color);
    let (left, right) = if on { (Color::NONE, SUCCESS) } else { (MUTED, Color::NONE) };
    let track = row().w(w).h(h).pad(inset).radius(h / 2.0).justify(Align::Center);
    let track = track.child(knob(left)).child(stack().grow()).child(knob(right));
    if on { track.bg(SUCCESS_TINT).border(SUCCESS) } else { track.bg(SURFACE_INSET).border(STROKE) }
}

/// A size on disk: "3.2 GB", "340 MB", "12 KB". Nothing for nothing.
pub fn size_text(bytes: i64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    match bytes {
        ..=0 => String::new(),
        _ if b >= KB * KB * KB => tf!("{0} GB", (b / (KB * KB * KB) * 10.0).round() / 10.0),
        _ if b >= KB * KB => tf!("{0} MB", (b / (KB * KB)).round()),
        _ => tf!("{0} KB", (b / KB).round()),
    }
}
