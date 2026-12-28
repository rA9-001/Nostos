//! A small widget toolkit on Direct2D and DirectWrite, both of which come with Windows.
//!
//! The window is a function of the program's state: `view(&state)` describes it as a tree of
//! [`El`]s, which is laid out, painted and thrown away. Nothing runs between events: a frame is
//! drawn when something changed or an animation is on screen, and at no other time.
#![cfg(windows)]

pub mod access;
mod cx;
pub mod el;
pub mod file_dialog;
pub mod geometry;
mod layout;
mod paint;
pub mod stage;
pub mod style;
pub mod theme;
mod window;

pub use cx::{Cx, Progress};
pub use el::{
    El, col, fit, grid, image, input, list, path, progress, ring, row, scroll, select_text, stack, text, wrap,
};
pub use geometry::{Rect, Size};
pub use paint::Image;
pub use stage::Stage;
pub use style::{Align, Color, Fill, Paint, rgb, rgba};
pub use window::{Viewport, WindowOptions, run};
