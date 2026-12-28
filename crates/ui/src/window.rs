//! The window: its frame, its messages, and the loop that sleeps until there is something to do.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Accessibility::UiaRootObjectId;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::access::{Access, Request, nodes};
use crate::cx::{Command, Cx, WM_WAKE};
use crate::el::{El, Handler, hash};
use crate::layout::{Inherited, Layout, Limits, mix};
use crate::paint::{Edit, Frame, Hit, Memory, POPUP, ROOT, Renderer, bar_id, bar_rects};
use crate::theme;

/// What a view may want to know about the window it is drawn in.
#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub maximised: bool,
}

pub struct WindowOptions<S> {
    pub title: &'static str,
    pub size: (f32, f32),
    pub min_size: (f32, f32),
    pub maximised: bool,
    pub view: for<'a> fn(&'a S, Viewport) -> El<'a, S>,
    /// Runs once, before the first frame.
    pub start: fn(&mut S, &mut Cx<S>),
    /// Escape, when no list was open to close.
    pub escape: fn(&mut S, &mut Cx<S>),
}

const CLASS: PCWSTR = w!("NostosWindow");
const TIP_AFTER: Duration = Duration::from_millis(500);
const TICK: usize = 1;

/// Shows the window and returns when it is closed.
pub fn run<S: 'static>(state: S, options: WindowOptions<S>) -> Result<S> {
    let show = if options.maximised { SW_SHOWMAXIMIZED } else { SW_SHOW };
    let (window, hwnd) = open(state, options)?;
    let _ = unsafe { ShowWindow(hwnd, show) };
    Ok(run_until_closed(window))
}

/// Everything but showing it.
pub(crate) fn open<S: 'static>(state: S, options: WindowOptions<S>) -> Result<(Box<RefCell<Window<S>>>, HWND)> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(procedure::<S>),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), PCWSTR(1 as _)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: CreateSolidBrush(COLORREF(0x0017_0E0B)),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);

        let window = Box::new(RefCell::new(Window::new(state, options)?));
        let (title, size) = {
            let w = window.borrow();
            (HSTRING::from(w.options.title), w.options.size)
        };
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            &title,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance),
            None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &raw const *window as isize);
        dress(hwnd);
        place(hwnd, size);

        {
            let mut w = window.borrow_mut();
            w.hwnd = hwnd;
            w.scale = GetDpiForWindow(hwnd) as f32 / 96.0;
            w.cx.attach(hwnd);
            let Window { state, cx, options, .. } = &mut *w;
            (options.start)(state, cx);
            w.after_event();
        }
        Ok((window, hwnd))
    }
}

/// Sleeps until there is something to do, does it, and ends with the window.
#[expect(clippy::boxed_local, reason = "the window keeps its address, which Windows holds")]
pub(crate) fn run_until_closed<S: 'static>(window: Box<RefCell<Window<S>>>) -> S {
    unsafe {
        let mut msg = MSG::default();
        'run: loop {
            let wait = window.borrow_mut().tick();
            let ms = wait.map_or(INFINITE_WAIT, |d| d.as_micros().div_ceil(1000) as u32);
            MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    window.into_inner().state
}

const INFINITE_WAIT: u32 = u32::MAX;

/// Dark, with the system's shadow and rounded corners although the frame is drawn here.
fn dress(hwnd: HWND) {
    unsafe {
        let on = 1i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const on).cast(), 4);
        let edge = 0x003A_2822u32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, (&raw const edge).cast(), 4);
        let shadow = MARGINS { cyBottomHeight: 1, ..Default::default() };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &shadow);
    }
}

/// In the middle of its screen, no larger than the room there is.
fn place(hwnd: HWND, size: (f32, f32)) {
    unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut info);
        let (scale, r) = (GetDpiForWindow(hwnd) as f32 / 96.0, info.rcWork);
        let w = ((size.0 * scale) as i32).min(r.right - r.left);
        let h = ((size.1 * scale) as i32).min(r.bottom - r.top);
        let (x, y) = (r.left + (r.right - r.left - w) / 2, r.top + (r.bottom - r.top - h) / 2);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        let _ = SetWindowPos(hwnd, None, x, y, w, h, flags);
    }
}

extern "system" fn procedure<S: 'static>(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let data = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<Window<S>>;
    let default = || unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    match msg {
        WM_NCCALCSIZE if wp.0 != 0 => {
            unsafe { client_area(hwnd, &mut *(lp.0 as *mut NCCALCSIZE_PARAMS)) };
            return LRESULT(0);
        }
        // The default would paint a caption that is not there.
        WM_NCACTIVATE => return unsafe { DefWindowProcW(hwnd, msg, wp, LPARAM(-1)) },
        WM_ERASEBKGND => return LRESULT(1),
        WM_DESTROY => {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    if data.is_null() {
        return default();
    }
    // A handler can end up in a message loop of the system's. What arrives then waits its turn.
    let Ok(mut window) = (unsafe { &*data }).try_borrow_mut() else {
        return default();
    };
    let handled = window.message(msg, wp, lp);
    drop(window);
    match handled {
        Some(result) => LRESULT(result),
        None => default(),
    }
}

/// The whole window is client area. A maximised one hangs over the edges of its screen by the
/// width of the frame, which is taken off again.
unsafe fn client_area(hwnd: HWND, p: &mut NCCALCSIZE_PARAMS) {
    unsafe {
        if !IsZoomed(hwnd).as_bool() {
            return;
        }
        let dpi = GetDpiForWindow(hwnd);
        let edge = |i| GetSystemMetricsForDpi(i, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        let r = &mut p.rgrc[0];
        let (x, y) = (edge(SM_CXFRAME), edge(SM_CYFRAME));
        (r.left, r.right, r.top, r.bottom) = (r.left + x, r.right - x, r.top + y, r.bottom - y);
        // An auto-hidden taskbar only comes up where a pixel is left for the pointer to reach it.
        let mut bar = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
        if SHAppBarMessage(ABM_GETSTATE, &mut bar) as u32 & ABS_AUTOHIDE != 0 {
            r.bottom -= 1;
        }
    }
}

pub(crate) struct Window<S: 'static> {
    hwnd: HWND,
    pub state: S,
    pub cx: Cx<S>,
    pub options: WindowOptions<S>,
    pub renderer: Renderer,
    memory: Memory,
    pub hits: Vec<Hit<S>>,
    /// There once a screen reader has asked for it.
    access: Option<Access>,
    pub scale: f32,
    pub pointer: Option<(f32, f32)>,
    /// The element whose tooltip is waiting or shown, and since when.
    tip: Option<(u64, Instant)>,
    /// The text a selection is being dragged in.
    selecting: Option<u64>,
    /// Where on the scroll bar's thumb it was taken hold of.
    bar_grip: f32,
    pub dirty: bool,
    pub moving: bool,
    turning: bool,
    painted: Instant,
    blink: Instant,
    /// The first half of a character that takes two messages.
    high: Option<u16>,
}

impl<S: 'static> Window<S> {
    pub fn new(state: S, options: WindowOptions<S>) -> Result<Self> {
        Ok(Self {
            hwnd: HWND::default(),
            state,
            cx: Cx::default(),
            options,
            renderer: Renderer::new()?,
            memory: Memory::default(),
            hits: Vec::new(),
            access: None,
            scale: 1.0,
            pointer: None,
            tip: None,
            selecting: None,
            bar_grip: 0.0,
            dirty: true,
            moving: false,
            turning: false,
            painted: Instant::now(),
            blink: Instant::now(),
            high: None,
        })
    }

    // ---------------------------------------------------------------- frames

    /// Does what is due and says how long nothing else will be.
    pub fn tick(&mut self) -> Option<Duration> {
        if self.cx.pump(&mut self.state) {
            self.after_event();
        }
        let now = Instant::now();
        let mut next = self.cx.next_timer();
        let mut at = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if unsafe { IsIconic(self.hwnd) }.as_bool() {
            return next.map(|t| t.saturating_duration_since(now));
        }

        if let Some(since) = self.tip.map(|t| t.1) {
            let due = since + TIP_AFTER;
            // Painted once more when it is due; from then on it is part of every frame.
            if now < due {
                at(due);
            } else if self.painted < due {
                self.dirty = true;
            }
        }
        if self.editing().is_some() {
            let blink = Duration::from_millis(unsafe { GetCaretBlinkTime() }.clamp(200, 1200).into());
            let on = (now.duration_since(self.blink).as_millis() / blink.as_millis()).is_multiple_of(2);
            if on != self.memory.caret_on {
                self.memory.caret_on = on;
                self.dirty = true;
            }
            at(now + blink / 2);
        }
        if self.turning {
            let due = self.painted + Duration::from_millis(33);
            self.dirty |= now >= due;
            at(due);
        }
        if self.moving {
            // Presenting waits for the screen. Where it does not, this keeps the rate sane.
            let due = self.painted + Duration::from_millis(3);
            self.dirty |= now >= due;
            at(due);
        }
        if self.dirty {
            self.paint();
            return Some(if self.dirty { Duration::ZERO } else { self.rest() });
        }
        next.map(|t| t.saturating_duration_since(now))
    }

    /// The wait right after a frame, before the next look at what is due.
    fn rest(&self) -> Duration {
        match (self.moving, self.turning) {
            (true, _) => Duration::from_millis(1),
            (_, true) => Duration::from_millis(30),
            _ => Duration::ZERO,
        }
    }

    pub fn paint(&mut self) {
        let pixels = self.renderer.bitmap_size().unwrap_or_else(|| {
            let mut r = RECT::default();
            let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
            ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32)
        });
        if pixels.0 == 0 || pixels.1 == 0 {
            self.dirty = false;
            return;
        }
        let now = Instant::now();
        let since = now.duration_since(self.painted).as_secs_f32();
        self.memory.step = 1.0 - (-since.min(0.034) * 24.0).exp();

        let Self { state, renderer, memory, options, scale, cx, .. } = self;
        let (w, h) = (pixels.0 as f32 / *scale, pixels.1 as f32 / *scale);
        cx.maximised = unsafe { IsZoomed(self.hwnd) }.as_bool();
        let mut root = (options.view)(state, Viewport { width: w, height: h, maximised: cx.maximised });
        let font = Inherited { size: theme::FONT_BODY, weight: 400, mono: false };
        Layout { texts: &mut renderer.texts, memory }.run(&mut root, ROOT, Limits::tight(w, h), font);

        let tip = self.tip.filter(|t| now.duration_since(t.1) >= TIP_AFTER).and_then(|t| {
            let text = self.hits.iter().rev().find(|h| h.id == t.0)?.tip.clone()?;
            Some((text, self.pointer?))
        });
        let tip = tip.as_ref().map(|(text, at)| (text.as_str(), at.0, at.1));
        let frame = renderer.paint(self.hwnd, pixels, *scale, &mut root, memory, tip);
        drop(root);
        self.painted = Instant::now();
        self.dirty = false;
        match frame {
            Ok(Frame { hits, words, moving, turning }) => {
                (self.hits, self.moving, self.turning) = (hits, moving, turning);
                if let Some(access) = &self.access {
                    access.update(nodes(&self.hits, &words, &self.memory, self.scale), self.memory.focus);
                }
                // What is under a resting pointer may have moved away from it.
                if self.find_hover() {
                    self.dirty = true;
                }
            }
            // The device is gone for now. Trying again is all there is to do.
            Err(_) => self.moving = true,
        }
    }

    // -------------------------------------------------------------- messages

    /// `None` hands the message to the system.
    fn message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<isize> {
        let point = || {
            let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
            (x / self.scale, y / self.scale)
        };
        match msg {
            WM_GETOBJECT if lp.0 as i32 == UiaRootObjectId => {
                if self.access.is_none() {
                    self.access = Some(Access::new(self.hwnd, self.options.title));
                    self.memory.reads = true;
                    self.paint();
                }
                return self.access.as_ref().map(|a| a.answer(wp, lp).0);
            }
            WM_WAKE => {
                self.serve();
                self.tick();
            }
            WM_PAINT => {
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
                self.paint();
            }
            WM_SIZE => {
                self.dirty = true;
                self.cx.minimised = wp.0 as u32 == SIZE_MINIMIZED;
                if !self.cx.minimised {
                    self.paint();
                }
            }
            // The system runs its own loop while a window is dragged or resized.
            WM_ENTERSIZEMOVE => unsafe {
                SetTimer(Some(self.hwnd), TICK, 15, None);
            },
            WM_EXITSIZEMOVE => unsafe {
                let _ = KillTimer(Some(self.hwnd), TICK);
            },
            WM_TIMER => {
                self.tick();
            }
            WM_DPICHANGED => {
                self.scale = (wp.0 & 0xFFFF) as f32 / 96.0;
                self.dirty = true;
                let r = unsafe { *(lp.0 as *const RECT) };
                // Moving the window sends messages, which have to find this free.
                let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
                let _ =
                    unsafe { SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, flags) };
            }
            WM_GETMINMAXINFO => {
                let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                let (w, h) = self.options.min_size;
                info.ptMinTrackSize = POINT { x: (w * self.scale) as i32, y: (h * self.scale) as i32 };
            }
            WM_NCHITTEST => return Some(self.frame_part(lp) as isize),
            WM_MOUSEMOVE => {
                let (x, y) = point();
                if self.pointer.is_none() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                if self.pointer != Some((x, y)) {
                    self.pointer = Some((x, y));
                    self.pointer_moved(x, y);
                }
            }
            WM_MOUSELEAVE | WM_NCMOUSEMOVE => {
                self.pointer = None;
                self.dirty |= self.find_hover();
                if msg == WM_NCMOUSEMOVE {
                    return None;
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = point();
                self.pointer = Some((x, y));
                self.find_hover();
                self.press(x, y, msg == WM_LBUTTONDBLCLK);
            }
            WM_LBUTTONUP => {
                let _ = unsafe { ReleaseCapture() };
                self.release();
            }
            WM_CAPTURECHANGED => {
                self.selecting = None;
                self.dirty |= self.memory.pressed.take().is_some() | self.memory.grabbed_bar.take().is_some();
            }
            WM_MOUSEWHEEL => self.wheel(((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0),
            WM_KEYDOWN => {
                if !self.key(VIRTUAL_KEY(wp.0 as u16)) {
                    return None;
                }
            }
            WM_CHAR => self.character(wp.0 as u16),
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
                let _ = unsafe { SetCursor(LoadCursorW(None, self.cursor()).ok()) };
                return Some(1);
            }
            WM_KILLFOCUS => {
                self.memory.open = None;
                self.dirty = true;
                return None;
            }
            WM_SETFOCUS | WM_SETTINGCHANGE => {
                self.dirty = true;
                return None;
            }
            _ => return None,
        }
        Some(0)
    }

    /// Does what a screen reader asked for.
    fn serve(&mut self) {
        for request in self.access.as_ref().map(Access::requests).unwrap_or_default() {
            match request {
                Request::Press(id) => self.activate(id),
                Request::Focus(id) => self.focus_on(id),
                Request::Write(id, text) => self.change(id, text),
            }
            self.dirty = true;
        }
    }

    /// Runs a handler and does what it asked for.
    fn call(&mut self, handler: &Handler<S>) {
        handler(&mut self.state, &mut self.cx);
        self.after_event();
    }

    pub fn after_event(&mut self) {
        self.dirty = true;
        for c in std::mem::take(&mut self.cx.commands) {
            // Posted, so that it happens once this window is no longer busy with an event.
            let (msg, wp) = match c {
                Command::Minimise => (WM_SYSCOMMAND, SC_MINIMIZE),
                Command::ToggleMaximise if unsafe { IsZoomed(self.hwnd) }.as_bool() => (WM_SYSCOMMAND, SC_RESTORE),
                Command::ToggleMaximise => (WM_SYSCOMMAND, SC_MAXIMIZE),
                Command::Close => (WM_CLOSE, 0),
            };
            let _ = unsafe { PostMessageW(Some(self.hwnd), msg, WPARAM(wp as usize), LPARAM(0)) };
        }
        if let Some(text) = self.cx.clipboard.take() {
            copy(self.hwnd, &text);
        }
        if let Some(key) = self.cx.focus.take() {
            self.memory.focus = Some(hash(key.as_str()));
            self.blink = Instant::now();
        }
        for key in std::mem::take(&mut self.cx.scroll_top) {
            let s = self.memory.scroll(hash(key.as_str()));
            (s.offset, s.target) = (0.0, 0.0);
        }
        if let Some((list, row)) = self.cx.reveal.take() {
            self.memory.scroll(hash(list.as_str())).reveal = Some(row);
        }
    }

    fn frame_part(&self, lp: LPARAM) -> u32 {
        let mut p = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
        let mut r = RECT::default();
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut p);
            let _ = GetClientRect(self.hwnd, &mut r);
            if !IsZoomed(self.hwnd).as_bool() {
                let edge = (6.0 * self.scale) as i32;
                let corner = edge * 2;
                let (left, right) = (p.x < edge, p.x >= r.right - edge);
                let (top, bottom) = (p.y < edge, p.y >= r.bottom - edge);
                let (near_left, near_right) = (p.x < corner, p.x >= r.right - corner);
                match (top, bottom, left, right) {
                    (true, ..) if near_left => return HTTOPLEFT,
                    (true, ..) if near_right => return HTTOPRIGHT,
                    (_, true, ..) if near_left => return HTBOTTOMLEFT,
                    (_, true, ..) if near_right => return HTBOTTOMRIGHT,
                    (true, ..) => return HTTOP,
                    (_, true, ..) => return HTBOTTOM,
                    (_, _, true, _) => return HTLEFT,
                    (_, _, _, true) => return HTRIGHT,
                    _ => {}
                }
            }
        }
        let (x, y) = (p.x as f32 / self.scale, p.y as f32 / self.scale);
        for i in self.chain(x, y) {
            let h = &self.hits[i];
            if h.drag_window {
                return HTCAPTION;
            }
            if h.takes_click() || h.blocks {
                break;
            }
        }
        HTCLIENT
    }

    fn cursor(&self) -> PCWSTR {
        for id in &self.memory.hover {
            let Some(h) = self.hits.iter().rev().find(|h| h.id == *id) else {
                continue;
            };
            if h.edit.is_some() {
                return IDC_IBEAM;
            }
            if h.takes_click() {
                return if h.enabled { IDC_HAND } else { IDC_ARROW };
            }
        }
        IDC_ARROW
    }

    // --------------------------------------------------------------- pointer

    /// The frontmost thing at a point, then everything it is in, up to a dialog's edge.
    fn chain(&self, x: f32, y: f32) -> impl Iterator<Item = usize> + '_ {
        let mut at = self.hits.iter().rposition(|h| h.contains(x, y));
        std::iter::from_fn(move || {
            let i = at?;
            at = if self.hits[i].blocks { None } else { self.hits[i].parent };
            Some(i)
        })
    }

    /// True when something else is under the pointer now.
    pub fn find_hover(&mut self) -> bool {
        let chain: Vec<u64> = match self.pointer {
            Some((x, y)) => self.chain(x, y).map(|i| self.hits[i].id).collect(),
            None => Vec::new(),
        };
        if chain == self.memory.hover {
            return false;
        }
        let tip =
            chain.iter().find(|id| self.hits.iter().rev().find(|h| h.id == **id).is_some_and(|h| h.tip.is_some()));
        if self.tip.map(|t| t.0) != tip.copied() {
            self.tip = tip.map(|id| (*id, Instant::now()));
        }
        self.memory.hover = chain;
        true
    }

    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        if let Some(id) = self.memory.grabbed_bar {
            self.drag_bar(id, y);
            return;
        }
        if let Some(id) = self.selecting {
            self.place_caret(id, x, y, true);
            return;
        }
        self.dirty |= self.find_hover();
    }

    pub fn press(&mut self, x: f32, y: f32, double: bool) {
        self.dirty = true;
        self.tip = None;
        self.memory.focus_shown = false;
        unsafe { SetCapture(self.hwnd) };
        let chain: Vec<usize> = self.chain(x, y).collect();

        if self.memory.open.is_some() && chain.first().is_some_and(|i| self.hits[*i].id == POPUP) {
            self.memory.open = None;
            return;
        }
        if let Some(bar) = chain.first().map(|i| self.hits[*i].id)
            && let Some(area) = self.hits.iter().find(|h| h.scrolls && bar_id(h.id) == bar)
        {
            let (id, rect) = (area.id, area.rect);
            if let Some((_, thumb)) = bar_rects(self.memory.scroll(id), rect) {
                self.bar_grip = if y >= thumb.y && y < thumb.bottom() { y - thumb.y } else { thumb.h / 2.0 };
                self.memory.grabbed_bar = Some(id);
                self.drag_bar(id, y);
            }
            return;
        }

        let Some(i) = chain.into_iter().find(|i| self.hits[*i].takes_click() || self.hits[*i].edit.is_some()) else {
            self.memory.focus = None;
            return;
        };
        let hit = &self.hits[i];
        let id = hit.id;
        if !hit.enabled {
            return;
        }
        if hit.edit.is_some() {
            self.memory.focus = Some(id);
            let extend = pressed(VK_SHIFT);
            self.place_caret(id, x, y, extend);
            if double {
                self.select_word(id);
            } else {
                self.selecting = Some(id);
            }
            return;
        }
        // Clicking around in a list must not take the caret out of the search box above it.
        if self.editing().is_some() {
            self.memory.focus = None;
        }
        if double && let Some(f) = hit.double.clone() {
            self.call(&f);
            return;
        }
        self.memory.pressed = Some(id);
    }

    pub fn release(&mut self) {
        self.selecting = None;
        self.dirty = true;
        self.memory.grabbed_bar = None;
        let Some(id) = self.memory.pressed.take() else {
            return;
        };
        if self.memory.hover.contains(&id) {
            self.activate(id);
        }
    }

    /// What a click on it does, whoever clicks.
    pub fn activate(&mut self, id: u64) {
        let Some(hit) = self.hits.iter().rev().find(|h| h.id == id && h.enabled) else {
            return;
        };
        if let Some(popup) = &hit.popup {
            let (now, rows) = (popup.selected, popup.items.len());
            self.memory.open = (self.memory.open != Some(id) && rows > 0).then_some(id);
            if let Some(i) = now {
                let s = self.memory.scroll(mix(id, POPUP));
                s.target = (i as f32 - 4.0).max(0.0) * 36.0;
            }
            self.dirty = true;
        } else if let Some(f) = hit.click.clone() {
            // A choice from an open list closes it.
            if self.memory.open.take().is_some() {
                self.memory.focus = None;
            }
            self.call(&f);
        }
    }

    pub fn wheel(&mut self, notches: f32) {
        let Some((x, y)) = self.pointer else { return };
        let mut lines = 3u32;
        let _ = unsafe {
            SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut lines).cast()), Default::default())
        };
        let ids: Vec<u64> = self.chain(x, y).filter(|i| self.hits[*i].scrolls).map(|i| self.hits[i].id).collect();
        for id in ids {
            let s = self.memory.scroll(id);
            let step = if lines == u32::MAX { s.view * 0.9 } else { lines as f32 * 34.0 };
            let to = (s.target - notches * step).clamp(0.0, (s.content - s.view).max(0.0));
            if to != s.target {
                s.target = to;
                self.tip = None;
                self.dirty = true;
                return;
            }
        }
    }

    fn drag_bar(&mut self, id: u64, y: f32) {
        let Some(area) = self.hits.iter().find(|h| h.id == id).map(|h| h.rect) else {
            return;
        };
        let grip = self.bar_grip;
        let s = self.memory.scroll(id);
        let Some((track, thumb)) = bar_rects(s, area) else {
            return;
        };
        let room = (track.h - thumb.h).max(1.0);
        s.target = ((y - grip - track.y) / room).clamp(0.0, 1.0) * (s.content - s.view);
        s.offset = s.target;
        self.dirty = true;
    }

    // -------------------------------------------------------------- keyboard

    pub fn key(&mut self, key: VIRTUAL_KEY) -> bool {
        self.dirty = true;
        self.tip = None;
        if self.memory.open.is_some() && self.key_in_popup(key) {
            return true;
        }
        if self.editing().is_some() && self.key_in_text(key) {
            return true;
        }
        match key {
            VK_ESCAPE => {
                (self.options.escape)(&mut self.state, &mut self.cx);
                self.after_event();
            }
            VK_TAB => self.move_focus(pressed(VK_SHIFT)),
            VK_RETURN | VK_SPACE => {
                let Some(id) = self.memory.focus else {
                    return false;
                };
                self.memory.focus_shown = true;
                self.activate(id);
            }
            VK_UP => self.scroll_by(|_| -48.0),
            VK_DOWN => self.scroll_by(|_| 48.0),
            VK_PRIOR => self.scroll_by(|view| -view * 0.9),
            VK_NEXT => self.scroll_by(|view| view * 0.9),
            VK_HOME => self.scroll_by(|_| f32::MIN),
            VK_END => self.scroll_by(|_| f32::MAX),
            _ => return false,
        }
        true
    }

    fn key_in_popup(&mut self, key: VIRTUAL_KEY) -> bool {
        let Some(open) = self.memory.open else {
            return false;
        };
        let Some(popup) = self.hits.iter().find(|h| h.id == open).and_then(|h| h.popup.clone()) else {
            return false;
        };
        let sid = mix(open, POPUP);
        let last = popup.items.len().saturating_sub(1);
        let now = (0..=last).find(|i| self.memory.focus == Some(mix(sid, *i as u64))).or(popup.selected);
        let to = match key {
            VK_ESCAPE | VK_TAB => {
                self.memory.open = None;
                self.memory.focus = Some(open);
                return true;
            }
            VK_RETURN | VK_SPACE => {
                self.memory.open = None;
                self.memory.focus = Some(open);
                if let Some(i) = now {
                    (popup.choose)(&mut self.state, &mut self.cx, i);
                    self.after_event();
                }
                return true;
            }
            VK_UP => now.map_or(last, |i| i.saturating_sub(1)),
            VK_DOWN => now.map_or(0, |i| (i + 1).min(last)),
            VK_HOME => 0,
            VK_END => last,
            _ => return true,
        };
        self.memory.focus = Some(mix(sid, to as u64));
        let s = self.memory.scroll(sid);
        let (top, bottom) = (to as f32 * 36.0, (to + 1) as f32 * 36.0);
        s.target = s.target.min(top).max(bottom - s.view);
        true
    }

    fn move_focus(&mut self, back: bool) {
        // Behind a dialog nothing can be reached.
        let from = self.hits.iter().rposition(|h| h.blocks).unwrap_or(0);
        let ids: Vec<u64> = self.hits[from..].iter().filter(|h| h.focusable()).map(|h| h.id).collect();
        if ids.is_empty() {
            return;
        }
        let now = self.memory.focus.and_then(|f| ids.iter().position(|id| *id == f));
        let to = match (now, back) {
            (Some(i), false) => (i + 1) % ids.len(),
            (Some(i), true) => (i + ids.len() - 1) % ids.len(),
            (None, false) => 0,
            (None, true) => ids.len() - 1,
        };
        self.focus_on(ids[to]);
    }

    fn focus_on(&mut self, id: u64) {
        self.memory.focus = Some(id);
        self.memory.focus_shown = true;
        self.blink = Instant::now();
        self.bring_into_view(id);
        if let Some(e) = self.editing() {
            let end = e.text.encode_utf16().count();
            let state = self.memory.edits.entry(id).or_default();
            (state.anchor, state.caret) = (0, end);
        }
    }

    fn bring_into_view(&mut self, id: u64) {
        let Some(i) = self.hits.iter().rposition(|h| h.id == id) else {
            return;
        };
        let (rect, mut at) = (self.hits[i].rect, self.hits[i].parent);
        while let Some(p) = at {
            let h = &self.hits[p];
            if h.scrolls {
                let (area, s) = (h.rect, self.memory.scroll(h.id));
                if rect.y < area.y + 8.0 {
                    s.target -= area.y + 8.0 - rect.y;
                } else if rect.bottom() > area.bottom() - 8.0 {
                    s.target += rect.bottom() - area.bottom() + 8.0;
                }
                s.target = s.target.clamp(0.0, (s.content - s.view).max(0.0));
                return;
            }
            at = h.parent;
        }
    }

    /// The area around the focus or the pointer, or else the largest one in reach.
    fn scroll_by(&mut self, by: impl Fn(f32) -> f32) {
        let from = self.hits.iter().rposition(|h| h.blocks).unwrap_or(0);
        let mut at = self.memory.focus.and_then(|id| self.hits.iter().rposition(|h| h.id == id));
        while let Some(i) = at.filter(|i| !self.hits[*i].scrolls) {
            at = self.hits[i].parent;
        }
        let under = self.memory.hover.iter().find(|id| self.hits.iter().any(|h| h.id == **id && h.scrolls)).copied();
        let largest = || {
            let areas = self.hits[from..].iter().filter(|h| h.scrolls);
            areas.max_by(|a, b| (a.rect.w * a.rect.h).total_cmp(&(b.rect.w * b.rect.h))).map(|h| h.id)
        };
        let Some(id) = at.map(|i| self.hits[i].id).or(under).or_else(largest) else {
            return;
        };
        let s = self.memory.scroll(id);
        s.target = (s.target + by(s.view)).clamp(0.0, (s.content - s.view).max(0.0));
    }

    // ------------------------------------------------------------------ text

    /// The input that has the caret.
    fn editing(&self) -> Option<&Edit<S>> {
        let id = self.memory.focus?;
        self.hits.iter().rev().find(|h| h.id == id)?.edit.as_ref().filter(|e| e.change.is_some())
    }

    fn edit_of(&self, id: u64) -> Option<&Edit<S>> {
        self.hits.iter().rev().find(|h| h.id == id)?.edit.as_ref()
    }

    fn place_caret(&mut self, id: u64, x: f32, y: f32, extend: bool) {
        let scroll = self.memory.edits.get(&id).map_or(0.0, |e| e.scroll);
        let Some(edit) = self.hits.iter().rev().find(|h| h.id == id).and_then(|h| h.edit.as_ref()) else {
            return;
        };
        let at = self.renderer.position_at(edit, scroll, x, y);
        let state = self.memory.edits.entry(id).or_default();
        state.caret = at;
        if !extend {
            state.anchor = at;
        }
        self.blink = Instant::now();
        self.dirty = true;
    }

    fn select_word(&mut self, id: u64) {
        let Some(units) = self.edit_of(id).map(|e| e.text.encode_utf16().collect::<Vec<_>>()) else {
            return;
        };
        let state = self.memory.edits.entry(id).or_default();
        let at = state.caret.min(units.len());
        (state.anchor, state.caret) = (word_start(&units, at), word_end(&units, at));
    }

    fn key_in_text(&mut self, key: VIRTUAL_KEY) -> bool {
        let (Some(id), Some(edit)) = (self.memory.focus, self.editing()) else {
            return false;
        };
        let units: Vec<u16> = edit.text.encode_utf16().collect();
        let (shift, ctrl) = (pressed(VK_SHIFT), pressed(VK_CONTROL));
        let submit = edit.submit.clone();
        self.blink = Instant::now();
        let state = self.memory.edits.entry(id).or_default();
        state.caret = state.caret.min(units.len());
        state.anchor = state.anchor.min(units.len());
        let (from, to) = state.range();
        let caret = state.caret;

        let to_caret = match key {
            VK_LEFT if from < to && !shift => from,
            VK_RIGHT if from < to && !shift => to,
            VK_LEFT if ctrl => word_start(&units, caret.saturating_sub(1)),
            VK_RIGHT if ctrl => word_end(&units, (caret + 1).min(units.len())),
            VK_LEFT => before(&units, caret),
            VK_RIGHT => after(&units, caret),
            VK_HOME => 0,
            VK_END => units.len(),
            VK_BACK | VK_DELETE => {
                let (a, b) = match (from < to, key == VK_BACK, ctrl) {
                    (true, ..) => (from, to),
                    (_, true, false) => (before(&units, caret), caret),
                    (_, true, true) => (word_start(&units, caret.saturating_sub(1)), caret),
                    (_, false, false) => (caret, after(&units, caret)),
                    (_, false, true) => (caret, word_end(&units, (caret + 1).min(units.len()))),
                };
                if a < b {
                    self.replace(id, a, b, &[]);
                }
                return true;
            }
            VK_RETURN => {
                if let Some(f) = submit {
                    self.call(&f);
                }
                return true;
            }
            VK_A if ctrl => {
                (state.anchor, state.caret) = (0, units.len());
                return true;
            }
            VK_C | VK_X if ctrl => {
                if from < to {
                    copy(self.hwnd, &String::from_utf16_lossy(&units[from..to]));
                    if key == VK_X {
                        self.replace(id, from, to, &[]);
                    }
                }
                return true;
            }
            VK_V if ctrl => {
                if let Some(text) = paste(self.hwnd) {
                    let clean: Vec<u16> = text.encode_utf16().filter(|c| *c >= 32).collect();
                    self.replace(id, from, to, &clean);
                }
                return true;
            }
            VK_Z if ctrl => {
                if let Some((text, caret)) = state.undo.pop() {
                    (state.caret, state.anchor) = (caret, caret);
                    self.change(id, text);
                }
                return true;
            }
            // Written by WM_CHAR.
            VK_SPACE => return true,
            _ => return false,
        };
        state.caret = to_caret;
        if !shift {
            state.anchor = to_caret;
        }
        true
    }

    pub fn character(&mut self, unit: u16) {
        if self.editing().is_none() {
            // Selected text that cannot be edited can still be copied.
            if unit == 3
                && let Some(id) = self.memory.focus
                && let Some(text) = self.edit_of(id).map(|e| e.text.encode_utf16().collect::<Vec<_>>())
                && let Some((a, b)) = self.memory.edits.get(&id).map(|e| e.range())
                && a < b.min(text.len())
            {
                copy(self.hwnd, &String::from_utf16_lossy(&text[a..b.min(text.len())]));
            }
            return;
        }
        if unit < 32 || unit == 127 {
            return;
        }
        let Some(id) = self.memory.focus else { return };
        let typed = match (unit, self.high.take()) {
            (0xD800..=0xDBFF, _) => {
                self.high = Some(unit);
                return;
            }
            (0xDC00..=0xDFFF, Some(high)) => vec![high, unit],
            _ => vec![unit],
        };
        let (from, to) = self.memory.edits.entry(id).or_default().range();
        self.replace(id, from, to, &typed);
    }

    fn replace(&mut self, id: u64, from: usize, to: usize, with: &[u16]) {
        let Some(edit) = self.edit_of(id) else { return };
        let old = edit.text.clone();
        let mut units: Vec<u16> = old.encode_utf16().collect();
        let (from, to) = (from.min(units.len()), to.min(units.len()));
        units.splice(from..to, with.iter().copied());
        let state = self.memory.edits.entry(id).or_default();
        if state.undo.len() == 100 {
            state.undo.remove(0);
        }
        state.undo.push((old, state.caret));
        let caret = from + with.len();
        (state.caret, state.anchor) = (caret, caret);
        self.change(id, String::from_utf16_lossy(&units));
    }

    fn change(&mut self, id: u64, text: String) {
        let Some(edit) = self.hits.iter_mut().rev().find(|h| h.id == id).and_then(|h| h.edit.as_mut()) else {
            return;
        };
        // The next key may arrive before the next frame.
        edit.text.clone_from(&text);
        let Some(f) = edit.change.clone() else { return };
        f(&mut self.state, &mut self.cx, text);
        self.after_event();
    }
}

fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0.into()) < 0 }
}

// One step back or forth never lands inside a character that takes two units.
fn before(units: &[u16], at: usize) -> usize {
    let i = at.saturating_sub(1);
    if i > 0 && (0xDC00..0xE000).contains(&units[i]) { i - 1 } else { i }
}

fn after(units: &[u16], at: usize) -> usize {
    match units.get(at) {
        Some(0xD800..=0xDBFF) => (at + 2).min(units.len()),
        Some(_) => at + 1,
        None => at,
    }
}

fn is_word(unit: u16) -> bool {
    unit > 127 || (unit as u8).is_ascii_alphanumeric() || unit == u16::from(b'_')
}

fn word_start(units: &[u16], mut at: usize) -> usize {
    while at > 0 && !units.get(at).is_some_and(|u| is_word(*u)) {
        at -= 1;
    }
    while at > 0 && is_word(units[at - 1]) {
        at -= 1;
    }
    at
}

fn word_end(units: &[u16], mut at: usize) -> usize {
    while at < units.len() && is_word(units[at]) {
        at += 1;
    }
    at
}

const CF_UNICODETEXT: u32 = 13;

fn copy(hwnd: HWND, text: &str) {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) {
            let to = GlobalLock(memory).cast::<u16>();
            if !to.is_null() {
                to.copy_from_nonoverlapping(units.as_ptr(), units.len());
                let _ = GlobalUnlock(memory);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn paste(hwnd: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
            let memory = HGLOBAL(h.0);
            let from = GlobalLock(memory).cast::<u16>();
            if from.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(from, GlobalSize(memory) / 2);
            let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(memory);
            Some(text)
        });
        let _ = CloseClipboard();
        text
    }
}

impl<S> Hit<S> {
    fn takes_click(&self) -> bool {
        self.click.is_some() || self.popup.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_wide_characters_are_stepped_over_whole() {
        let u: Vec<u16> = "old game 😀x".encode_utf16().collect();
        assert_eq!((word_start(&u, 6), word_end(&u, 6)), (4, 8));
        assert_eq!(word_start(&u, 3), 0);
        assert_eq!(after(&u, 9), 11);
        assert_eq!(before(&u, 11), 9);
    }
}
