//! The whole program without a window: the same state, frames and input handling, drawn into a
//! picture. For tests, and for the screenshots in the documentation.

use std::time::{Duration, Instant};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;
use windows::core::Result;

use crate::cx::Cx;
use crate::window::{Window, WindowOptions};

pub struct Stage<S: 'static>(Window<S>);

impl<S: 'static> Stage<S> {
    /// Starts the program at a size, in units of its layout, and draws its first frame.
    pub fn new(state: S, options: WindowOptions<S>, scale: f32) -> Result<Self> {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mut w = Window::new(state, options)?;
        w.scale = scale;
        let (width, height) = w.options.size;
        w.renderer.draw_into_bitmap((width * scale) as u32, (height * scale) as u32)?;
        (w.options.start)(&mut w.state, &mut w.cx);
        w.after_event();
        let mut stage = Self(w);
        stage.rest();
        Ok(stage)
    }

    /// Does something the way a click would.
    pub fn act(&mut self, action: impl FnOnce(&mut S, &mut Cx<S>)) {
        action(&mut self.0.state, &mut self.0.cx);
        self.0.after_event();
        self.rest();
    }

    /// Draws until nothing moves any more.
    pub fn rest(&mut self) {
        let end = Instant::now() + Duration::from_secs(5);
        self.0.paint();
        while (self.0.dirty || self.0.moving) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(4));
            self.0.paint();
        }
    }

    /// Waits for background work to finish, and for everything it set in motion.
    pub fn settle(&mut self) {
        let w = &mut self.0;
        w.cx.settle(&mut w.state);
        w.after_event();
        self.rest();
    }

    pub fn point_at(&mut self, x: f32, y: f32) {
        self.0.pointer = Some((x, y));
        self.0.pointer_moved(x, y);
        self.rest();
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.point_at(x, y);
        self.0.press(x, y, false);
        self.0.release();
        self.rest();
    }

    /// Clicks the first button, tab, box or input whose name contains `label`.
    /// False when nothing of that name can be reached.
    pub fn click_on(&mut self, label: &str) -> bool {
        let Some((x, y)) = self.find(label) else { return false };
        self.click(x, y);
        true
    }

    fn find(&self, label: &str) -> Option<(f32, f32)> {
        let from = self.0.hits.iter().rposition(|h| h.blocks).unwrap_or(0);
        let reachable = self.0.hits[from..].iter().filter(|h| h.focusable() && !h.rect.intersect(&h.clip).is_empty());
        let exact = reachable.clone().find(|h| h.label == label);
        let r = exact.or_else(|| reachable.clone().find(|h| h.label.contains(label)))?;
        let r = r.rect.intersect(&r.clip);
        Some((r.x + r.w / 2.0, r.y + r.h / 2.0))
    }

    /// The names of everything that can be clicked or typed into, in order.
    pub fn labels(&self) -> Vec<&str> {
        self.0.hits.iter().filter(|h| h.focusable()).map(|h| h.label.as_str()).collect()
    }

    pub fn wheel(&mut self, x: f32, y: f32, notches: f32) {
        self.point_at(x, y);
        self.0.wheel(notches);
        self.rest();
    }

    pub fn key(&mut self, key: u16) {
        self.0.key(VIRTUAL_KEY(key));
        self.rest();
    }

    pub fn type_text(&mut self, text: &str) {
        for unit in text.encode_utf16() {
            self.0.character(unit);
        }
        self.rest();
    }

    pub fn save_png(&self, path: &str) -> Result<()> {
        self.0.renderer.save_png(path)
    }
}
