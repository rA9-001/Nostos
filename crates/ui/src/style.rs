//! Colours and the look of one element.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// `0xRRGGBB`, opaque.
pub const fn rgb(v: u32) -> Color {
    rgba(0xFF00_0000 | v)
}

/// `0xAARRGGBB`.
pub const fn rgba(v: u32) -> Color {
    Color {
        r: ((v >> 16) & 255) as f32 / 255.0,
        g: ((v >> 8) & 255) as f32 / 255.0,
        b: (v & 255) as f32 / 255.0,
        a: (v >> 24) as f32 / 255.0,
    }
}

impl Color {
    pub const NONE: Self = rgba(0);

    pub fn lerp(self, to: Self, t: f32) -> Self {
        let f = |a: f32, b: f32| a + (b - a) * t;
        // A transparent end has no colour of its own; fading through black would show.
        let (from, to) = match (self.a == 0.0, to.a == 0.0) {
            (true, false) => (Self { a: 0.0, ..to }, to),
            (false, true) => (self, Self { a: 0.0, ..self }),
            _ => (self, to),
        };
        Self { r: f(from.r, to.r), g: f(from.g, to.g), b: f(from.b, to.b), a: f(from.a, to.a) }
    }
}

/// What a surface is filled with: always two stops, equal ones for a flat colour, so any fill
/// can fade into any other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub from: Color,
    pub to: Color,
    pub direction: Direction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Down,
    Right,
    Diagonal,
    /// From the middle outwards, to nothing at the edge.
    Radial,
}

impl From<Color> for Fill {
    fn from(c: Color) -> Self {
        Self { from: c, to: c, direction: Direction::Down }
    }
}

impl Fill {
    pub const fn gradient(from: Color, to: Color, direction: Direction) -> Self {
        Self { from, to, direction }
    }

    pub fn is_none(&self) -> bool {
        self.from.a == 0.0 && self.to.a == 0.0
    }

    pub fn is_flat(&self) -> bool {
        self.from == self.to
    }

    fn lerp(self, to: Self, t: f32) -> Self {
        let direction = if self.is_flat() { to.direction } else { self.direction };
        Self { from: self.from.lerp(to.from, t), to: self.to.lerp(to.to, t), direction }
    }
}

/// The parts of an element's look that change with the pointer, and fade when they do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub bg: Fill,
    pub border: Color,
    /// Colour of the text and icons inside, unless they set their own. `None` inherits.
    pub fg: Option<Fill>,
}

impl Default for Paint {
    fn default() -> Self {
        Self { bg: Color::NONE.into(), border: Color::NONE, fg: None }
    }
}

impl Paint {
    pub fn bg(mut self, fill: impl Into<Fill>) -> Self {
        self.bg = fill.into();
        self
    }

    pub fn border(mut self, color: Color) -> Self {
        self.border = color;
        self
    }

    pub fn fg(mut self, fill: impl Into<Fill>) -> Self {
        self.fg = Some(fill.into());
        self
    }

    pub(crate) fn lerp(self, to: Self, t: f32) -> Self {
        let fg = match (self.fg, to.fg) {
            (Some(a), Some(b)) => Some(a.lerp(b, t)),
            (_, b) => b,
        };
        Self { bg: self.bg.lerp(to.bg, t), border: self.border.lerp(to.border, t), fg }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

/// How text is set. Unset parts come from the element around it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Font {
    pub size: Option<f32>,
    pub weight: Option<u16>,
    pub mono: bool,
    pub spacing: f32,
    pub line_height: f32,
}
