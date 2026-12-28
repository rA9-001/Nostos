//! Nostos's own alert: a small card in the corner of the screen. Drawn here rather than handed to
//! Windows, so it appears even with notifications switched off, which one of the tweaks does.
//!
//! It never takes the keyboard. It fades in, stays (longer while the mouse is on it) and fades
//! out; a click asks for Nostos, a right-click dismisses it. Callers wait for
//! `notification_state::accepts_now` first.

use std::cell::Cell;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use nostos_checks::watch::watch_alerts::{AlertTone, WatchAlert};
use nostos_sys::{Handle, from_wide, wide};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Owned, PCWSTR, w};

pub const SHOWN: Duration = Duration::from_secs(10);

const CLASS_NAME: PCWSTR = w!("NostosAlert");
const FADE_TIMER: usize = 1;
const LIFE_TIMER: usize = 2;
const LIFE_STEP: Duration = Duration::from_millis(250);

// Sizes in pixels at 100 %.
const WIDTH: f32 = 400.0;
const PAD: f32 = 16.0;
const ICON_BOX: f32 = 36.0;
const TEXT_LEFT: f32 = PAD + ICON_BOX + 14.0;

// The app's palette, as COLORREF: 0x00BBGGRR.
const BACKGROUND: u32 = 0x0029_1B16; // #161B29
const BORDER: u32 = 0x0057_3D33; // #333D57
const ACCENT: u32 = 0x00FF_7B8B; // #8B7BFF
const DANGER: u32 = 0x0081_6BFF; // #FF6B81
const WARNING: u32 = 0x004B_C2FF; // #FFC24B
const TITLE_COLOR: u32 = 0x00F7_EDE9; // #E9EDF7
const TEXT_COLOR: u32 = 0x00B8_A093; // #93A0B8
const CAPTION_COLOR: u32 = 0x008C_7366; // #66738C

/// Everything the window procedure needs. Reached through the window's user data, and shared:
/// Windows calls the procedure again from inside calls it makes, so what changes is in cells.
struct Popup<'a> {
    alert: &'a WatchAlert,
    caption: &'a str,
    action: &'a str,
    scale: f32,
    text_height: i32,
    caption_font: Owned<HFONT>,
    title_font: Owned<HFONT>,
    text_font: Owned<HFONT>,
    action_font: Owned<HFONT>,
    icon_font: Owned<HFONT>,
    clicked: Cell<bool>,
    closing: Cell<bool>,
    alpha: Cell<u8>,
    shown: Cell<Duration>,
}

/// Shows one alert and returns when it is gone: true if it was clicked. Blocks, so callers run it
/// on a thread of its own. One at a time.
pub fn show(alert: &WatchAlert, caption: &str, action: &str) -> bool {
    static GATE: Mutex<()> = Mutex::new(());
    let _one = GATE.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        // Sharp text on every monitor.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None).unwrap_or_default().into();
        // Fails harmlessly when it is already registered.
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        });
        let title = wide(&alert.title);
        let Ok(window) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            CLASS_NAME,
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            return false;
        };

        let dc = GetDC(Some(window));
        let popup = Popup::new(alert, caption, action, GetDpiForWindow(window) as f32 / 96.0, dc);
        ReleaseDC(Some(window), dc);
        SetWindowLongPtrW(window, GWLP_USERDATA, &raw const popup as isize);

        let (width, height) = popup.size();
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), Default::default());
        let _ = SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_ALPHA);
        // Rounded corners on Windows 11; ignored by Windows 10.
        let round = DWMWCP_ROUND;
        let size = size_of_val(&round) as u32;
        let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size);
        let gap = popup.px(16.0);
        let (x, y) = (area.right - width - gap, area.bottom - height - gap);
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetTimer(Some(window), FADE_TIMER, 15, None);
        SetTimer(Some(window), LIFE_TIMER, LIFE_STEP.as_millis() as u32, None);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if IsWindow(Some(window)).as_bool() {
            let _ = DestroyWindow(window);
        }
        popup.clicked.get()
    }
}

/// Brings the open Nostos window forward, or starts `app_path` with `argument` when none is
/// open. For a click on the popup.
pub fn open_app(app_path: Option<&Path>, argument: &str) {
    if let Some(window) = main_window(&processes_named("Nostos.exe")) {
        unsafe {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
        return;
    }
    if let Some(path) = app_path.filter(|p| p.is_file()) {
        let _ = std::process::Command::new(path).arg(argument).spawn();
    }
}

fn processes_named(name: &str) -> Vec<u32> {
    let mut found = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map(Handle) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot.get(), &mut entry);
        while more.is_ok() {
            if from_wide(&entry.szExeFile).eq_ignore_ascii_case(name) {
                found.push(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot.get(), &mut entry);
        }
    }
    found
}

/// The first visible window without an owner that belongs to one of these processes.
fn main_window(processes: &[u32]) -> Option<HWND> {
    struct Search<'a>(&'a [u32], Option<HWND>);

    unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> BOOL {
        unsafe {
            let search = &mut *(search.0 as *mut Search);
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            let main = search.0.contains(&process)
                && IsWindowVisible(window).as_bool()
                && GetWindow(window, GW_OWNER).is_err();
            if main {
                search.1 = Some(window);
            }
            (!main).into()
        }
    }

    let mut search = Search(processes, None);
    if !processes.is_empty() {
        let _ = unsafe { EnumWindows(Some(visit), LPARAM(&raw mut search as isize)) };
    }
    search.1
}

impl<'a> Popup<'a> {
    /// `dc` is only measured with.
    fn new(alert: &'a WatchAlert, caption: &'a str, action: &'a str, scale: f32, dc: HDC) -> Self {
        let font = |size: f32, weight: FONT_WEIGHT, face: PCWSTR| unsafe {
            Owned::new(CreateFontW(
                -scaled(size, scale),
                0,
                0,
                0,
                weight.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                face,
            ))
        };
        let text = w!("Segoe UI");
        let fluent = nostos_sys::paths::windows().join(r"Fonts\SegoeIcons.ttf").is_file();
        let icons = if fluent { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") };
        let mut popup = Self {
            alert,
            caption,
            action,
            scale,
            text_height: 0,
            caption_font: font(11.5, FW_NORMAL, text),
            title_font: font(15.0, FW_SEMIBOLD, text),
            text_font: font(13.0, FW_NORMAL, text),
            action_font: font(12.5, FW_SEMIBOLD, text),
            icon_font: font(18.0, FW_NORMAL, icons),
            clicked: Cell::new(false),
            closing: Cell::new(false),
            alpha: Cell::new(0),
            shown: Cell::new(Duration::ZERO),
        };
        let width = popup.px(WIDTH) - popup.px(TEXT_LEFT) - popup.px(PAD + 6.0);
        let mut bounds = RECT { right: width, ..Default::default() };
        popup.text(dc, &popup.text_font, TEXT_COLOR, &alert.text, &mut bounds, DT_WORDBREAK | DT_CALCRECT);
        popup.text_height = bounds.bottom.min(popup.px(92.0));
        popup
    }

    fn px(&self, value: f32) -> i32 {
        scaled(value, self.scale)
    }

    fn size(&self) -> (i32, i32) {
        (self.px(WIDTH), self.px(60.0) + self.text_height + self.px(10.0 + 18.0 + 14.0))
    }

    fn tone(&self) -> u32 {
        match self.alert.tone {
            AlertTone::Problem => DANGER,
            AlertTone::Warning => WARNING,
            AlertTone::Info => ACCENT,
        }
    }

    fn paint(&self, dc: HDC, client: RECT) {
        let tone = self.tone();
        unsafe {
            fill(dc, client, BACKGROUND);
            let edge = Owned::new(CreateSolidBrush(COLORREF(BORDER)));
            FrameRect(dc, &client, *edge);
            fill(dc, RECT { left: 0, top: 0, right: self.px(3.0), bottom: client.bottom }, tone);

            // The icon, on a tile of its own colour.
            let (near, far) = (self.px(PAD), self.px(PAD + ICON_BOX));
            let mut tile = RECT { left: near, top: near, right: far, bottom: far };
            let brush = Owned::new(CreateSolidBrush(COLORREF(tint(tone))));
            let old_brush = SelectObject(dc, (*brush).into());
            let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
            let _ = RoundRect(dc, near, near, far + 1, far + 1, self.px(10.0), self.px(10.0));
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);

            SetBkMode(dc, TRANSPARENT);
            self.text(
                dc,
                &self.icon_font,
                tone,
                &self.alert.icon.to_string(),
                &mut tile,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        let left = self.px(TEXT_LEFT);
        let right = client.right - self.px(PAD);
        let line = |font: &HFONT, color, text: &str, left, top, right, bottom| {
            let mut bounds = RECT { left, top, right, bottom };
            self.text(dc, font, color, text, &mut bounds, DT_SINGLELINE | DT_END_ELLIPSIS);
        };
        let (top, bottom) = (self.px(13.0), self.px(30.0));
        line(&self.caption_font, CAPTION_COLOR, self.caption, left, top, right - self.px(22.0), bottom);
        line(&self.caption_font, CAPTION_COLOR, "✕", right - self.px(14.0), top, right, bottom);
        line(&self.title_font, TITLE_COLOR, &self.alert.title, left, self.px(31.0), right, self.px(55.0));

        let top = self.px(58.0);
        let bottom = top + self.text_height;
        let mut bounds = RECT { left, top, right: right - self.px(6.0), bottom };
        self.text(dc, &self.text_font, TEXT_COLOR, &self.alert.text, &mut bounds, DT_WORDBREAK | DT_END_ELLIPSIS);

        let top = bottom + self.px(10.0);
        line(&self.action_font, ACCENT, self.action, left, top, right, top + self.px(18.0));
    }

    fn text(&self, dc: HDC, font: &HFONT, color: u32, text: &str, bounds: &mut RECT, format: DRAW_TEXT_FORMAT) {
        let mut text: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let old = SelectObject(dc, (*font).into());
            SetTextColor(dc, COLORREF(color));
            DrawTextW(dc, &mut text, bounds, format | DT_NOPREFIX);
            SelectObject(dc, old);
        }
    }
}

fn scaled(value: f32, scale: f32) -> i32 {
    (value * scale).round_ties_even() as i32
}

fn fill(dc: HDC, bounds: RECT, color: u32) {
    unsafe {
        let brush = Owned::new(CreateSolidBrush(COLORREF(color)));
        FillRect(dc, &bounds, *brush);
    }
}

/// The colour, a fifth of the way from the background: the icon's tile.
fn tint(color: u32) -> u32 {
    let mix = |shift: u32| ((((BACKGROUND >> shift) & 0xFF) * 4 + ((color >> shift) & 0xFF)) / 5) << shift;
    mix(0) | mix(8) | mix(16)
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let popup = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Popup).as_ref();
        let Some(popup) = popup else {
            return DefWindowProcW(window, message, wparam, lparam);
        };
        match (message, wparam.0) {
            (WM_PAINT, _) => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                let mut client = RECT::default();
                let _ = GetClientRect(window, &mut client);
                popup.paint(dc, client);
                let _ = EndPaint(window, &paint);
            }
            (WM_MOUSEACTIVATE, _) => return LRESULT(MA_NOACTIVATE as isize),
            (WM_LBUTTONUP, _) => {
                popup.clicked.set(true);
                let _ = DestroyWindow(window);
            }
            (WM_RBUTTONUP, _) => popup.closing.set(true),
            (WM_TIMER, FADE_TIMER) => {
                // In to almost opaque, or out to nothing and gone.
                let (closing, alpha) = (popup.closing.get(), popup.alpha.get());
                let alpha = if closing { alpha.saturating_sub(32) } else { alpha.saturating_add(32).min(250) };
                popup.alpha.set(alpha);
                let _ = SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA);
                if closing && alpha == 0 {
                    let _ = DestroyWindow(window);
                }
            }
            (WM_TIMER, LIFE_TIMER) => {
                // Stays while the mouse is on it, so it can be read to the end.
                let (mut bounds, mut cursor) = (RECT::default(), POINT::default());
                let _ = GetWindowRect(window, &mut bounds);
                let _ = GetCursorPos(&mut cursor);
                let over = PtInRect(&bounds, cursor).as_bool();
                popup.shown.set(if over { Duration::ZERO } else { popup.shown.get() + LIFE_STEP });
                if popup.shown.get() >= SHOWN {
                    popup.closing.set(true);
                }
            }
            (WM_DESTROY, _) => PostQuitMessage(0),
            _ => return DefWindowProcW(window, message, wparam, lparam),
        }
        LRESULT(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws a card into memory, never onto the screen.
    fn draw(tone: AlertTone, text: &str, scale: f32) -> (i32, i32, Vec<u32>) {
        let alert = WatchAlert {
            kind: "x".into(),
            title: "The internet is down".into(),
            text: text.into(),
            tone,
            icon: '\u{E783}',
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let popup = Popup::new(&alert, "NOSTOS WATCHER", "Open the Watcher tab", scale, dc);
            let (width, height) = popup.size();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = Owned::new(CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap());
            let old = SelectObject(dc, (*bitmap).into());
            popup.paint(dc, RECT { left: 0, top: 0, right: width, bottom: height });
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (width * height) as usize).to_vec();
            SelectObject(dc, old);
            let _ = DeleteDC(dc);
            (width, height, pixels)
        }
    }

    #[test]
    fn a_card_is_as_tall_as_its_text_and_wears_its_colour() {
        let (width, short, pixels) = draw(AlertTone::Problem, "Restart the router.", 1.0);
        assert_eq!(width, 400);
        let at = |x: i32, y: i32| pixels[(y * width + x) as usize] & 0x00FF_FFFF;
        assert_eq!(at(1, short / 2), 0xFF6B81); // the bar in the alert's colour
        assert_eq!(at(width - 1, short / 2), 0x333D57); // the border
        assert_eq!(at(width / 2, short - 3), 0x161B29); // the background
        assert_eq!(at(20, 34), 0x442B3A); // the icon's tile
        for color in [0xFF6B81, 0x8B7BFF] {
            assert!(pixels.iter().any(|p| p & 0x00FF_FFFF == color), "{color:06X}");
        }

        let (_, tall, _) = draw(AlertTone::Info, &"Restart the router. ".repeat(12), 1.0);
        let (_, capped, _) = draw(AlertTone::Info, &"Restart the router. ".repeat(200), 1.0);
        assert!(short < tall && tall < capped);
        assert_eq!(capped, 60 + 92 + 42);
        assert_eq!(draw(AlertTone::Warning, "x", 1.5).0, 600);
    }

    /// On a desktop of its own, which is never on the screen.
    #[test]
    fn a_click_is_reported_and_a_right_click_only_dismisses() {
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicBool, Ordering};
        windows::core::link!("user32.dll" "system" fn CreateDesktopW(name: PCWSTR, device: *const c_void, mode: *const c_void, flags: u32, access: u32, security: *const c_void) -> isize);
        windows::core::link!("user32.dll" "system" fn SetThreadDesktop(desktop: isize) -> BOOL);
        windows::core::link!("user32.dll" "system" fn CloseDesktop(desktop: isize) -> BOOL);
        const GENERIC_ALL: u32 = 0x1000_0000;

        let name = wide(format!("nostos-tests-{}", std::process::id()));
        let none = std::ptr::null();
        let desktop = unsafe { CreateDesktopW(PCWSTR(name.as_ptr()), none, none, 0, GENERIC_ALL, none) };
        assert_ne!(desktop, 0);
        let alert = WatchAlert {
            kind: "x".into(),
            title: "Title".into(),
            text: "Text".into(),
            tone: AlertTone::Info,
            icon: 'x',
        };
        for (button, clicked) in [(WM_LBUTTONUP, true), (WM_RBUTTONUP, false)] {
            let gone = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let shown = scope.spawn(|| {
                    assert!(unsafe { SetThreadDesktop(desktop) }.as_bool());
                    show(&alert, "caption", "action")
                });
                scope.spawn(|| unsafe {
                    assert!(SetThreadDesktop(desktop).as_bool());
                    while !gone.load(Ordering::Relaxed) {
                        if let Ok(window) = FindWindowW(CLASS_NAME, None) {
                            let _ = PostMessageW(Some(window), button, WPARAM(0), LPARAM(0));
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                });
                let result = shown.join();
                gone.store(true, Ordering::Relaxed);
                assert_eq!(result.unwrap(), clicked);
            });
        }
        let _ = unsafe { CloseDesktop(desktop) };
    }

    #[test]
    fn a_window_is_only_looked_for_when_the_program_runs() {
        assert!(processes_named("NostosTestsNoSuchProgram.exe").is_empty());
        assert_eq!(main_window(&[]), None);
        let me = std::env::current_exe().unwrap();
        assert!(processes_named(me.file_name().unwrap().to_str().unwrap()).contains(&std::process::id()));
    }
}
