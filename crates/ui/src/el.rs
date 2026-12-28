//! The description of one thing on screen.

use std::borrow::Cow;
use std::rc::Rc;

use crate::cx::Cx;
use crate::geometry::{Edges, Rect};
use crate::paint::Image;
use crate::style::{Align, Color, Fill, Font, Paint};

pub(crate) type Handler<S> = Rc<dyn Fn(&mut S, &mut Cx<S>)>;
pub(crate) type TextHandler<S> = Rc<dyn Fn(&mut S, &mut Cx<S>, String)>;
pub(crate) type IndexHandler<S> = Rc<dyn Fn(&mut S, &mut Cx<S>, usize)>;
pub(crate) type RowBuilder<'a, S> = Box<dyn Fn(usize) -> El<'a, S> + 'a>;
pub(crate) type FitBuilder<'a, S> = Box<dyn Fn(f32) -> El<'a, S> + 'a>;

pub(crate) enum Kind<'a, S> {
    Row,
    Col,
    /// Children on top of each other, the last one in front.
    Stack,
    Wrap,
    Grid(usize),
    /// Built once the width is known.
    Fit(FitBuilder<'a, S>),
    Text(Cow<'a, str>),
    Input {
        value: &'a str,
        hint: Cow<'a, str>,
        change: TextHandler<S>,
        submit: Option<Handler<S>>,
    },
    Scroll,
    List {
        count: usize,
        estimate: f32,
        key: Box<dyn Fn(usize) -> u64 + 'a>,
        build: RowBuilder<'a, S>,
    },
    Path(&'static str),
    Image(Image),
    Progress(Option<f32>),
    Ring,
}

/// What an element is to a screen reader, and to the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    Check(bool),
    Radio(bool),
    Tab(bool),
}

pub struct El<'a, S> {
    pub(crate) kind: Kind<'a, S>,
    pub(crate) children: Vec<El<'a, S>>,
    pub(crate) key: Option<u64>,

    pub(crate) pad: Edges,
    pub(crate) margin: Edges,
    pub(crate) w: Option<f32>,
    pub(crate) h: Option<f32>,
    pub(crate) min_w: f32,
    pub(crate) min_h: f32,
    pub(crate) max_w: f32,
    pub(crate) max_h: f32,
    pub(crate) grow: f32,
    pub(crate) gap: f32,
    pub(crate) align: Option<Align>,
    pub(crate) justify: Align,
    pub(crate) align_self: Option<Align>,

    pub(crate) paint: Paint,
    pub(crate) hover: Option<Paint>,
    pub(crate) press: Option<Paint>,
    pub(crate) radius: f32,
    pub(crate) opacity: f32,
    pub(crate) shadow: Option<(f32, f32, Color)>,
    pub(crate) clip: bool,
    pub(crate) rotate_on_hover: f32,
    pub(crate) appear: bool,

    pub(crate) font: Font,
    pub(crate) wrap_text: bool,
    pub(crate) selectable: bool,
    pub(crate) text_align: Align,

    pub(crate) click: Option<Handler<S>>,
    pub(crate) double: Option<Handler<S>>,
    pub(crate) role: Role,
    pub(crate) label: Option<Cow<'a, str>>,
    pub(crate) live: bool,
    pub(crate) enabled: bool,
    pub(crate) blocks: bool,
    pub(crate) drag_window: bool,
    pub(crate) tip: Option<Cow<'a, str>>,
    pub(crate) popup: Option<Popup<S>>,

    /// Where it ended up: relative to its parent's box after layout.
    pub(crate) rect: Rect,
    /// Total height of what a scroll area holds.
    pub(crate) content_h: f32,
}

/// The list a combo box opens.
pub(crate) struct Popup<S> {
    pub items: Vec<String>,
    pub selected: Option<usize>,
    pub choose: IndexHandler<S>,
}

pub fn row<'a, S>() -> El<'a, S> {
    El::new(Kind::Row)
}

pub fn col<'a, S>() -> El<'a, S> {
    El::new(Kind::Col)
}

pub fn stack<'a, S>() -> El<'a, S> {
    El::new(Kind::Stack)
}

/// Children side by side, starting a new line when the width runs out.
pub fn wrap<'a, S>() -> El<'a, S> {
    El::new(Kind::Wrap)
}

/// Equal columns; every row as tall as its tallest cell.
pub fn grid<'a, S>(columns: usize) -> El<'a, S> {
    El::new(Kind::Grid(columns.max(1)))
}

/// Content that is arranged by the width it gets: `fit(|width| if width < 600.0 { .. } else { .. })`.
pub fn fit<'a, S>(build: impl Fn(f32) -> El<'a, S> + 'a) -> El<'a, S> {
    El::new(Kind::Fit(Box::new(build)))
}

/// One line, cut off with an ellipsis where it does not fit; see [`El::wrapped`].
pub fn text<'a, S>(text: impl Into<Cow<'a, str>>) -> El<'a, S> {
    El::new(Kind::Text(text.into()))
}

/// Text that can be selected and copied.
pub fn select_text<'a, S>(key: &str, content: impl Into<Cow<'a, str>>) -> El<'a, S> {
    let mut el = text(content).key(key).wrapped();
    el.selectable = true;
    el
}

pub fn input<'a, S>(
    key: &str,
    value: &'a str,
    hint: impl Into<Cow<'a, str>>,
    change: impl Fn(&mut S, &mut Cx<S>, String) + 'static,
) -> El<'a, S> {
    El::new(Kind::Input { value, hint: hint.into(), change: Rc::new(change), submit: None }).key(key)
}

/// A vertically scrolling area around one child. Needs a bounded height: `grow`, `h` or `max_h`.
/// A child that grows and has a `min_h` fills it, and scrolls only when it is lower than that.
pub fn scroll<'a, S>(key: &str, child: El<'a, S>) -> El<'a, S> {
    El::new(Kind::Scroll).key(key).child(child)
}

/// A scrolling list that only builds the rows on screen. `estimate` is the usual height of a row
/// with its margin; `key` names a row for good, so its state follows it when the list changes.
pub fn list<'a, S>(
    name: &str,
    count: usize,
    estimate: f32,
    key: impl Fn(usize) -> u64 + 'a,
    build: impl Fn(usize) -> El<'a, S> + 'a,
) -> El<'a, S> {
    El::new(Kind::List { count, estimate, key: Box::new(key), build: Box::new(build) }).key(name)
}

/// An icon from SVG path data (`F0`/`F1`, `M`, `L`, `H`, `V`, `A`, `C`, `Z`, absolute), fitted into its box.
pub fn path<'a, S>(data: &'static str, w: f32, h: f32) -> El<'a, S> {
    El::new(Kind::Path(data)).w(w).h(h)
}

pub fn image<'a, S>(image: &Image, w: f32, h: f32) -> El<'a, S> {
    El::new(Kind::Image(image.clone())).w(w).h(h)
}

/// A bar filled to `value` (0 to 1), or moving back and forth when it is `None`.
pub fn progress<'a, S>(value: Option<f32>) -> El<'a, S> {
    El::new(Kind::Progress(value)).h(4.0)
}

/// The turning ring that says something is being worked on.
pub fn ring<'a, S>(size: f32) -> El<'a, S> {
    El::new(Kind::Ring).w(size).h(size)
}

/// A stable number for a name, for keys.
pub fn hash(value: impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

impl<'a, S> El<'a, S> {
    pub(crate) fn new(kind: Kind<'a, S>) -> Self {
        Self {
            kind,
            children: Vec::new(),
            key: None,
            pad: Edges::default(),
            margin: Edges::default(),
            w: None,
            h: None,
            min_w: 0.0,
            min_h: 0.0,
            max_w: f32::INFINITY,
            max_h: f32::INFINITY,
            grow: 0.0,
            gap: 0.0,
            align: None,
            justify: Align::Start,
            align_self: None,
            paint: Paint::default(),
            hover: None,
            press: None,
            radius: 0.0,
            opacity: 1.0,
            shadow: None,
            clip: false,
            rotate_on_hover: 0.0,
            appear: false,
            font: Font::default(),
            wrap_text: false,
            selectable: false,
            text_align: Align::Start,
            click: None,
            double: None,
            role: Role::Button,
            label: None,
            live: false,
            enabled: true,
            blocks: false,
            drag_window: false,
            tip: None,
            popup: None,
            rect: Rect::default(),
            content_h: 0.0,
        }
    }

    // ------------------------------------------------------------------ content

    pub fn child(mut self, child: Self) -> Self {
        self.children.push(child);
        self
    }

    /// Adds the child only when `show` is true.
    pub fn when(mut self, show: bool, child: impl FnOnce() -> Self) -> Self {
        if show {
            self.children.push(child());
        }
        self
    }

    /// Adds a child made from a value, when there is one.
    pub fn with<T>(mut self, value: Option<T>, child: impl FnOnce(T) -> Self) -> Self {
        if let Some(v) = value {
            self.children.push(child(v));
        }
        self
    }

    pub fn each(mut self, children: impl IntoIterator<Item = Self>) -> Self {
        self.children.extend(children);
        self
    }

    /// Names this element, so its scroll position, fades and focus survive changes around it.
    pub fn key(mut self, key: impl std::hash::Hash) -> Self {
        self.key = Some(hash(key));
        self
    }

    /// Applies a change only when `yes`.
    pub fn apply_if(self, yes: bool, change: impl FnOnce(Self) -> Self) -> Self {
        if yes { change(self) } else { self }
    }

    // ------------------------------------------------------------------- layout

    pub fn pad(mut self, all: f32) -> Self {
        self.pad = Edges { t: all, r: all, b: all, l: all };
        self
    }

    /// Left and right, then top and bottom.
    pub fn pad_xy(mut self, x: f32, y: f32) -> Self {
        self.pad = Edges { t: y, r: x, b: y, l: x };
        self
    }

    /// Left, top, right, bottom.
    pub fn pad_ltrb(mut self, l: f32, t: f32, r: f32, b: f32) -> Self {
        self.pad = Edges { t, r, b, l };
        self
    }

    /// Left, top, right, bottom.
    pub fn margin(mut self, l: f32, t: f32, r: f32, b: f32) -> Self {
        self.margin = Edges { t, r, b, l };
        self
    }

    pub fn w(mut self, w: f32) -> Self {
        self.w = Some(w);
        self
    }

    pub fn h(mut self, h: f32) -> Self {
        self.h = Some(h);
        self
    }

    pub fn min_w(mut self, w: f32) -> Self {
        self.min_w = w;
        self
    }

    pub fn min_h(mut self, h: f32) -> Self {
        self.min_h = h;
        self
    }

    pub fn max_w(mut self, w: f32) -> Self {
        self.max_w = w;
        self
    }

    pub fn max_h(mut self, h: f32) -> Self {
        self.max_h = h;
        self
    }

    /// Takes the space the others leave, in the direction of the row or column around it.
    pub fn grow(self) -> Self {
        self.grow_by(1.0)
    }

    /// The same, shared by weight. Zero or less takes no part.
    pub fn grow_by(mut self, weight: f32) -> Self {
        self.grow = weight.max(0.0);
        self
    }

    /// Space between children.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// Children across the direction they run in. Rows centre by default, columns stretch.
    pub fn align(mut self, align: Align) -> Self {
        self.align = Some(align);
        self
    }

    /// Children along the direction they run in, when there is room to spare.
    pub fn justify(mut self, align: Align) -> Self {
        self.justify = align;
        self
    }

    /// Overrides the parent's `align` for this child. In a stack it sets the horizontal place.
    pub fn align_self(mut self, align: Align) -> Self {
        self.align_self = Some(align);
        self
    }

    // --------------------------------------------------------------------- look

    pub fn bg(mut self, fill: impl Into<Fill>) -> Self {
        self.paint.bg = fill.into();
        self
    }

    pub fn border(mut self, color: Color) -> Self {
        self.paint.border = color;
        self
    }

    /// Colour of this text, or of all text and icons inside that set none of their own.
    pub fn color(mut self, fill: impl Into<Fill>) -> Self {
        self.paint.fg = Some(fill.into());
        self
    }

    pub fn paint(mut self, paint: Paint) -> Self {
        self.paint = paint;
        self
    }

    pub fn hover(mut self, paint: Paint) -> Self {
        self.hover = Some(paint);
        self
    }

    pub fn press(mut self, paint: Paint) -> Self {
        self.press = Some(paint);
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// A soft shadow `y` below, `blur` wide.
    pub fn shadow(mut self, y: f32, blur: f32, color: Color) -> Self {
        self.shadow = Some((y, blur, color));
        self
    }

    /// Cuts children off at this element's edges.
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// Fades and slides in when it first appears.
    pub fn appear(mut self) -> Self {
        self.appear = true;
        self
    }

    /// Turns an icon by this many degrees while the button around it is under the pointer.
    pub fn rotate_on_hover(mut self, degrees: f32) -> Self {
        self.rotate_on_hover = degrees;
        self
    }

    // --------------------------------------------------------------------- text

    pub fn size(mut self, size: f32) -> Self {
        self.font.size = Some(size);
        self
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.font.weight = Some(weight);
        self
    }

    pub fn semibold(self) -> Self {
        self.weight(600)
    }

    pub fn bold(self) -> Self {
        self.weight(700)
    }

    pub fn mono(mut self) -> Self {
        self.font.mono = true;
        self
    }

    pub fn spacing(mut self, spacing: f32) -> Self {
        self.font.spacing = spacing;
        self
    }

    pub fn line_height(mut self, height: f32) -> Self {
        self.font.line_height = height;
        self
    }

    /// Breaks lines instead of cutting them off.
    pub fn wrapped(mut self) -> Self {
        self.wrap_text = true;
        self
    }

    pub fn text_align(mut self, align: Align) -> Self {
        self.text_align = align;
        self
    }

    // ----------------------------------------------------------------- behaviour

    pub fn on_click(mut self, f: impl Fn(&mut S, &mut Cx<S>) + 'static) -> Self {
        self.click = Some(Rc::new(f));
        self
    }

    pub fn on_double_click(mut self, f: impl Fn(&mut S, &mut Cx<S>) + 'static) -> Self {
        self.double = Some(Rc::new(f));
        self
    }

    /// Enter in an input.
    pub fn on_submit(mut self, f: impl Fn(&mut S, &mut Cx<S>) + 'static) -> Self {
        if let Kind::Input { submit, .. } = &mut self.kind {
            *submit = Some(Rc::new(f));
        }
        self
    }

    /// Opens a list of choices below this element when it is clicked.
    pub fn choices(
        mut self,
        items: Vec<String>,
        selected: Option<usize>,
        choose: impl Fn(&mut S, &mut Cx<S>, usize) + 'static,
    ) -> Self {
        self.popup = Some(Popup { items, selected, choose: Rc::new(choose) });
        self
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// The name a screen reader says, where the text inside is not enough: icon buttons.
    pub fn label(mut self, label: impl Into<Cow<'a, str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A screen reader reads this text out whenever it changes.
    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }

    /// Keeps the pointer from reaching anything behind this.
    pub fn blocks(mut self) -> Self {
        self.blocks = true;
        self
    }

    /// Dragging it moves the window, a double click maximises it.
    pub fn drags_window(mut self) -> Self {
        self.drag_window = true;
        self
    }

    pub fn tip(mut self, tip: impl Into<Cow<'a, str>>) -> Self {
        let tip = tip.into();
        self.tip = (!tip.is_empty()).then_some(tip);
        self
    }
}
