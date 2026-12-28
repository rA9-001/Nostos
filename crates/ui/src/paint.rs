//! Direct2D and DirectWrite: text, fills, icons, pictures, and what each element remembers
//! between frames.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, GENERIC_WRITE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{Interface, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::el::{El, Handler, Kind, Popup, Role, TextHandler};
use crate::geometry::{Rect, Size};
use crate::layout::{BAR, Inherited, mix};
use crate::style::{Align, Color, Direction, Fill, Paint};
use crate::theme;

// ---------------------------------------------------------------------- text

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub mono: bool,
    pub spacing: f32,
    pub line_height: f32,
    pub wrap: bool,
    pub align: Align,
}

struct Shaped {
    layout: IDWriteTextLayout,
    natural: Size,
    /// The width the layout is set to right now.
    width: f32,
    /// Sizes at the widths asked for lately, so an unchanged frame measures nothing.
    at: [(f32, Size); 3],
    next: usize,
    used: u64,
}

/// Shaped text, kept while it is on screen.
pub(crate) struct Texts {
    factory: IDWriteFactory,
    sans: PCWSTR,
    mono: PCWSTR,
    formats: HashMap<(u32, u16, bool), IDWriteTextFormat>,
    shaped: HashMap<u64, Shaped>,
    frame: u64,
}

const WIDE: f32 = 1.0e6;

impl Texts {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            factory.GetSystemFontCollection(&mut fonts, false)?;
            let has = |name: PCWSTR| {
                let (mut index, mut found) = (0, Default::default());
                fonts
                    .as_ref()
                    .is_some_and(|f| f.FindFamilyName(name, &mut index, &mut found).is_ok() && found.as_bool())
            };
            let pick = |first: PCWSTR, second: PCWSTR| if has(first) { first } else { second };
            let sans = pick(w!("Segoe UI Variable Text"), w!("Segoe UI"));
            let mono = pick(w!("Cascadia Mono"), w!("Consolas"));
            Ok(Self { factory, sans, mono, formats: HashMap::new(), shaped: HashMap::new(), frame: 0 })
        }
    }

    pub fn measure(&mut self, text: &str, style: TextStyle, max_w: f32) -> Size {
        let Some(s) = self.shape(text, style) else {
            return Size::default();
        };
        if s.natural.w <= max_w {
            return s.natural;
        }
        if !style.wrap {
            return Size { w: max_w, h: s.natural.h };
        }
        if let Some((_, size)) = s.at.iter().find(|(w, _)| *w == max_w) {
            return *size;
        }
        s.set_width(max_w);
        let size = s.metrics();
        s.at[s.next] = (max_w, size);
        s.next = (s.next + 1) % s.at.len();
        size
    }

    /// The layout, set to `width`, for painting and for finding places in it.
    fn at_width(&mut self, text: &str, style: TextStyle, width: f32) -> Option<&IDWriteTextLayout> {
        let s = self.shape(text, style)?;
        s.set_width(width);
        Some(&s.layout)
    }

    fn shape(&mut self, text: &str, style: TextStyle) -> Option<&mut Shaped> {
        let key = crate::el::hash((
            text,
            style.size.to_bits(),
            style.weight,
            style.mono,
            style.spacing.to_bits(),
            style.line_height.to_bits(),
            style.wrap,
            style.align as u8,
        ));
        let frame = self.frame;
        if !self.shaped.contains_key(&key) {
            let shaped = self.create(text, style).ok()?;
            self.shaped.insert(key, shaped);
        }
        let s = self.shaped.get_mut(&key)?;
        s.used = frame;
        Some(s)
    }

    fn create(&mut self, text: &str, style: TextStyle) -> Result<Shaped> {
        unsafe {
            let id = (style.size.to_bits(), style.weight, style.mono);
            if !self.formats.contains_key(&id) {
                let format = self.factory.CreateTextFormat(
                    if style.mono { self.mono } else { self.sans },
                    None,
                    DWRITE_FONT_WEIGHT(style.weight.into()),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    style.size,
                    w!(""),
                )?;
                self.formats.insert(id, format);
            }
            let units: Vec<u16> = text.encode_utf16().collect();
            let layout = self.factory.CreateTextLayout(&units, &self.formats[&id], WIDE, WIDE)?;
            if style.wrap {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            } else {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let sign = self.factory.CreateEllipsisTrimmingSign(&layout)?;
                let trimming =
                    DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                layout.SetTrimming(&trimming, &sign)?;
            }
            layout.SetTextAlignment(match style.align {
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
                _ => DWRITE_TEXT_ALIGNMENT_LEADING,
            })?;
            if style.line_height > 0.0 {
                let h = style.line_height;
                layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, h, h * 0.76)?;
            }
            if style.spacing != 0.0 {
                let all = DWRITE_TEXT_RANGE { startPosition: 0, length: units.len() as u32 };
                layout.cast::<IDWriteTextLayout1>()?.SetCharacterSpacing(0.0, style.spacing, 0.0, all)?;
            }
            let mut s = Shaped {
                layout,
                natural: Size::default(),
                width: WIDE,
                at: [(-1.0, Size::default()); 3],
                next: 0,
                used: 0,
            };
            s.natural = s.metrics();
            Ok(s)
        }
    }

    fn end_frame(&mut self) {
        self.frame += 1;
        if self.frame.is_multiple_of(64) {
            let old = self.frame.saturating_sub(64);
            self.shaped.retain(|_, s| s.used >= old);
        }
    }
}

impl Shaped {
    fn set_width(&mut self, w: f32) {
        // A hair more than measured: rounding must not break a line that just fits.
        let w = w + 0.5;
        if self.width != w {
            let _ = unsafe { self.layout.SetMaxWidth(w) };
            self.width = w;
        }
    }

    fn metrics(&self) -> Size {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout.GetMetrics(&mut m) };
        Size { w: m.widthIncludingTrailingWhitespace.ceil(), h: m.height.ceil() }
    }
}

// ------------------------------------------------------------------ pictures

/// A picture, cheap to clone. Can be made on any thread.
#[derive(Clone)]
pub struct Image(Arc<ImageData>);

struct ImageData {
    id: u64,
    width: u32,
    height: u32,
    /// Premultiplied BGRA.
    pixels: Vec<u8>,
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.0.width, self.0.height)
    }
}

impl Image {
    /// From premultiplied BGRA, four bytes a pixel.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let fits = width > 0 && height > 0 && pixels.len() == width as usize * height as usize * 4;
        fits.then(|| Self(Arc::new(ImageData { id: NEXT.fetch_add(1, Ordering::Relaxed), width, height, pixels })))
    }

    /// Decodes a picture file, scaled down to fit `max` pixels. COM must be up on this thread.
    pub fn decode(bytes: &[u8], max: u32) -> Option<Self> {
        unsafe {
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder =
                wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h).ok()?;
            let longest = w.max(h).max(1);
            let (tw, th) =
                if longest > max { ((w * max / longest).max(1), (h * max / longest).max(1)) } else { (w, h) };
            let converter = wic.CreateFormatConverter().ok()?;
            let (kind, none) = (WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom);
            converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, kind, None, 0.0, none).ok()?;
            let scaler = wic.CreateBitmapScaler().ok()?;
            scaler.Initialize(&converter, tw, th, WICBitmapInterpolationModeFant).ok()?;
            let mut pixels = vec![0u8; tw as usize * th as usize * 4];
            scaler.CopyPixels(std::ptr::null(), tw * 4, &mut pixels).ok()?;
            Self::from_pixels(tw, th, pixels)
        }
    }
}

// -------------------------------------------------------------------- memory

#[derive(Default)]
pub(crate) struct Scroll {
    pub offset: f32,
    pub target: f32,
    pub content: f32,
    pub view: f32,
    pub overflows: bool,
    /// Row heights of a list, by the row's key.
    pub heights: HashMap<u64, f32>,
    /// A row of the list to scroll to at the next layout.
    pub reveal: Option<u64>,
}

impl Scroll {
    pub fn settle(&mut self, content: f32, view: f32) {
        (self.content, self.view) = (content, view);
        self.overflows = content > view + 0.5;
        let max = (content - view).max(0.0);
        self.target = self.target.clamp(0.0, max);
        self.offset = self.offset.clamp(0.0, max);
    }
}

/// Caret and selection, counted in UTF-16 units as DirectWrite does.
#[derive(Default, Clone)]
pub(crate) struct Editing {
    pub caret: usize,
    pub anchor: usize,
    pub scroll: f32,
    pub undo: Vec<(String, usize)>,
}

impl Editing {
    pub fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

struct Fade {
    from: Paint,
    to: Paint,
    start: Instant,
    used: u64,
}

/// Everything elements keep from one frame to the next, by id.
#[derive(Default)]
pub(crate) struct Memory {
    scrolls: HashMap<u64, Scroll>,
    fades: HashMap<u64, Fade>,
    turns: HashMap<u64, (f32, u64)>,
    born: HashMap<u64, (Instant, u64)>,
    pub edits: HashMap<u64, Editing>,
    pub focus: Option<u64>,
    /// Only the keyboard shows where the focus is.
    pub focus_shown: bool,
    /// The element under the pointer and everything it is in.
    pub hover: Vec<u64>,
    pub pressed: Option<u64>,
    pub open: Option<u64>,
    pub caret_on: bool,
    pub grabbed_bar: Option<u64>,
    /// How much of a remaining distance something gliding covers this frame.
    pub step: f32,
    /// A screen reader is there, so frames note the words they show.
    pub reads: bool,
}

const FADE: Duration = Duration::from_millis(160);
const APPEAR: Duration = Duration::from_millis(240);

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl Memory {
    pub fn scroll(&mut self, id: u64) -> &mut Scroll {
        self.scrolls.entry(id).or_default()
    }
}

// ---------------------------------------------------------------------- hits

pub(crate) struct Edit<S> {
    pub text: String,
    pub style: TextStyle,
    /// The box the text itself is in.
    pub rect: Rect,
    /// `None` for text that can only be selected.
    pub change: Option<TextHandler<S>>,
    pub submit: Option<Handler<S>>,
}

/// What the pointer and the keyboard can reach, in painting order.
pub(crate) struct Hit<S> {
    pub id: u64,
    pub rect: Rect,
    pub clip: Rect,
    pub parent: Option<usize>,
    pub click: Option<Handler<S>>,
    pub double: Option<Handler<S>>,
    pub role: Role,
    pub label: String,
    pub enabled: bool,
    pub tip: Option<String>,
    pub popup: Option<Rc<Popup<S>>>,
    pub edit: Option<Edit<S>>,
    pub scrolls: bool,
    pub drag_window: bool,
    pub blocks: bool,
}

impl<S> Hit<S> {
    pub fn new(id: u64, rect: Rect, clip: Rect, parent: Option<usize>) -> Self {
        Self {
            id,
            rect,
            clip,
            parent,
            click: None,
            double: None,
            role: Role::Button,
            label: String::new(),
            enabled: true,
            tip: None,
            popup: None,
            edit: None,
            scrolls: false,
            drag_window: false,
            blocks: false,
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.rect.contains(x, y) && self.clip.contains(x, y)
    }

    pub fn focusable(&self) -> bool {
        self.enabled
            && (self.click.is_some() || self.popup.is_some() || self.edit.as_ref().is_some_and(|e| e.change.is_some()))
    }
}

/// Words that are not the name of something else, for screen readers.
pub(crate) struct Words {
    pub id: u64,
    pub text: String,
    pub rect: Rect,
    pub clip: Rect,
    pub live: bool,
    /// How many hits came before it.
    pub after: usize,
}

/// What a frame leaves behind.
pub(crate) struct Frame<S> {
    pub hits: Vec<Hit<S>>,
    pub words: Vec<Words>,
    /// Another frame is wanted right away: something is fading or scrolling.
    pub moving: bool,
    /// Something turns for as long as it is shown. Drawn at half the rate.
    pub turning: bool,
}

/// The outermost element.
pub(crate) const ROOT: u64 = 1;
/// An open combo box: its rows are clickable under ids derived from this.
pub(crate) const POPUP: u64 = 0x504F_5055_5000_0001;

// ------------------------------------------------------------------ renderer

pub(crate) struct Renderer {
    factory: ID2D1Factory,
    pub texts: Texts,
    target: Option<Target>,
    paths: HashMap<*const u8, (ID2D1PathGeometry, Rect)>,
    dashes: ID2D1StrokeStyle,
    /// Drawn into instead of a window: tests, and pictures of the program.
    bitmap: Option<IWICBitmap>,
}

struct Target {
    /// What a frame begins and ends on; for a window that is also what shows it.
    base: ID2D1RenderTarget,
    hwnd: Option<ID2D1HwndRenderTarget>,
    dc: ID2D1DeviceContext,
    solid: ID2D1SolidColorBrush,
    linear: HashMap<[u32; 8], ID2D1LinearGradientBrush>,
    radial: HashMap<[u32; 8], ID2D1RadialGradientBrush>,
    bitmaps: HashMap<u64, (ID2D1Bitmap, u64)>,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let round = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                dashStyle: D2D1_DASH_STYLE_CUSTOM,
                ..Default::default()
            };
            let dashes = factory.CreateStrokeStyle(&round, Some(&[3.2, 2.2]))?;
            Ok(Self { factory, texts: Texts::new()?, target: None, paths: HashMap::new(), dashes, bitmap: None })
        }
    }

    /// From here on frames go into a picture of this many pixels.
    pub fn draw_into_bitmap(&mut self, width: u32, height: u32) -> Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let kind = &GUID_WICPixelFormat32bppPBGRA;
            self.bitmap = Some(wic.CreateBitmap(width, height, kind, WICBitmapCacheOnLoad)?);
        }
        self.target = None;
        Ok(())
    }

    pub fn bitmap_size(&self) -> Option<(u32, u32)> {
        let (mut w, mut h) = (0, 0);
        unsafe { self.bitmap.as_ref()?.GetSize(&mut w, &mut h).ok()? };
        Some((w, h))
    }

    /// The last frame, when it went into a bitmap.
    pub fn save_png(&self, path: &str) -> Result<()> {
        let Some(bitmap) = &self.bitmap else { return Ok(()) };
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromFilename(&windows::core::HSTRING::from(path), GENERIC_WRITE.0)?;
            let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let Some(frame) = frame else { return Err(windows::core::Error::empty()) };
            frame.Initialize(None)?;
            let mut kind = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut kind)?;
            frame.WriteSource(bitmap, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()
        }
    }

    fn target(&mut self, hwnd: HWND, width: u32, height: u32, dpi: f32) -> Result<()> {
        let size = D2D_SIZE_U { width: width.max(1), height: height.max(1) };
        unsafe {
            if let Some(t) = &self.target {
                if let Some(window) = &t.hwnd {
                    let now = window.GetPixelSize();
                    if (now.width, now.height) != (size.width, size.height) {
                        window.Resize(&size)?;
                    }
                }
                t.base.SetDpi(dpi, dpi);
                return Ok(());
            }
            let look = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let (base, window): (ID2D1RenderTarget, _) = if let Some(bitmap) = &self.bitmap {
                let premultiplied = D2D1_PIXEL_FORMAT { alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED, ..look.pixelFormat };
                let look = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: premultiplied, ..look };
                (self.factory.CreateWicBitmapRenderTarget(bitmap, &look)?, None)
            } else {
                let place = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: size,
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                };
                let window = self.factory.CreateHwndRenderTarget(&look, &place)?;
                (window.cast()?, Some(window))
            };
            base.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let solid = base.CreateSolidColorBrush(&color(theme::TEXT), None)?;
            self.target = Some(Target {
                dc: base.cast()?,
                base,
                hwnd: window,
                solid,
                linear: HashMap::new(),
                radial: HashMap::new(),
                bitmaps: HashMap::new(),
            });
        }
        Ok(())
    }

    /// Paints a laid-out tree over the whole window.
    pub fn paint<S: 'static>(
        &mut self,
        hwnd: HWND,
        pixels: (u32, u32),
        scale: f32,
        root: &mut El<S>,
        memory: &mut Memory,
        tip: Option<(&str, f32, f32)>,
    ) -> Result<Frame<S>> {
        self.target(hwnd, pixels.0, pixels.1, 96.0 * scale)?;
        let Self { texts, target, paths, dashes, factory, .. } = self;
        let Some(target) = target.as_mut() else {
            return Err(windows::core::Error::empty());
        };
        let window = Rect::new(0.0, 0.0, pixels.0 as f32 / scale, pixels.1 as f32 / scale);
        let frame = texts.frame;
        let mut p = Painter {
            texts,
            target,
            paths,
            dashes,
            factory,
            memory,
            scale,
            window,
            now: Instant::now(),
            frame: Frame { hits: Vec::with_capacity(128), words: Vec::new(), moving: false, turning: false },
            number: frame,
        };
        unsafe {
            p.target.base.BeginDraw();
            p.fill(window, 0.0, theme::WINDOW, 1.0);
        }
        let ctx = Context {
            clip: window,
            opacity: 1.0,
            fg: theme::TEXT.into(),
            font: Inherited { size: theme::FONT_BODY, weight: 400, mono: false },
            parent: None,
            hovered: false,
            enabled: true,
            named: false,
        };
        p.draw(root, ROOT, 0.0, 0.0, ctx);
        p.popup();
        if let Some((text, x, y)) = tip {
            p.tooltip(text, x, y);
        }
        let result = p.frame;
        let ended = unsafe { target.base.EndDraw(None, None) };

        texts.end_frame();
        memory.fades.retain(|_, f| f.used == frame);
        memory.turns.retain(|_, t| t.1 == frame);
        memory.born.retain(|_, b| b.1 == frame);
        if target.bitmaps.len() > 256 {
            target.bitmaps.retain(|_, b| b.1 + 120 >= frame);
        }
        if let Err(e) = ended {
            self.target = None;
            if e.code() != D2DERR_RECREATE_TARGET {
                return Err(e);
            }
            return Ok(Frame { moving: true, ..result });
        }
        Ok(result)
    }

    /// The UTF-16 position nearest to a point in an input or selectable text.
    pub fn position_at<S>(&mut self, edit: &Edit<S>, scroll: f32, x: f32, y: f32) -> usize {
        let (mut trailing, mut inside) = Default::default();
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let width = if edit.style.wrap { edit.rect.w } else { WIDE };
        let Some(layout) = self.texts.at_width(&edit.text, edit.style, width) else {
            return 0;
        };
        let (x, y) = (x - edit.rect.x + scroll, y - edit.rect.y);
        match unsafe { layout.HitTestPoint(x, y, &mut trailing, &mut inside, &mut m) } {
            Ok(()) => m.textPosition as usize + if trailing.as_bool() { m.length as usize } else { 0 },
            Err(_) => 0,
        }
    }
}

fn color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

fn rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }
}

const IDENTITY: Matrix3x2 = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 };

/// Turns by `degrees` around a point.
fn turn(degrees: f32, cx: f32, cy: f32) -> Matrix3x2 {
    let (s, c) = degrees.to_radians().sin_cos();
    Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: cx - cx * c + cy * s, M32: cy - cx * s - cy * c }
}

#[derive(Clone, Copy)]
struct Context {
    clip: Rect,
    opacity: f32,
    fg: Fill,
    font: Inherited,
    parent: Option<usize>,
    /// Whether the button around this is under the pointer.
    hovered: bool,
    enabled: bool,
    /// The words in here are the name of what is around them.
    named: bool,
}

struct Painter<'r, S> {
    texts: &'r mut Texts,
    target: &'r mut Target,
    paths: &'r mut HashMap<*const u8, (ID2D1PathGeometry, Rect)>,
    dashes: &'r ID2D1StrokeStyle,
    factory: &'r ID2D1Factory,
    memory: &'r mut Memory,
    scale: f32,
    window: Rect,
    now: Instant,
    frame: Frame<S>,
    number: u64,
}

impl<S: 'static> Painter<'_, S> {
    /// Edges on whole pixels, so hairlines stay hairlines at 125 %.
    fn snap(&self, r: Rect) -> Rect {
        let s = |v: f32| (v * self.scale).round() / self.scale;
        let (x, y) = (s(r.x), s(r.y));
        Rect::new(x, y, s(r.right()) - x, s(r.bottom()) - y)
    }

    fn draw(&mut self, el: &mut El<S>, id: u64, ox: f32, oy: f32, outer: Context) {
        let mut ctx = outer;
        let mut at = Rect::new(ox + el.rect.x, oy + el.rect.y, el.rect.w, el.rect.h);
        ctx.font = outer.font.with(el);
        ctx.opacity *= el.opacity;
        if !el.enabled {
            ctx.enabled = false;
            ctx.opacity *= 0.4;
        }
        if el.appear {
            let now = self.now;
            let born = self.memory.born.entry(id).or_insert((now, 0));
            born.1 = self.number;
            let t = now.duration_since(born.0).as_secs_f32() / APPEAR.as_secs_f32();
            if t < 1.0 {
                self.frame.moving = true;
                ctx.opacity *= ease(t);
                at.y += 14.0 * (1.0 - ease(t));
            }
        }

        let interactive = el.click.is_some() || el.popup.is_some();
        let selects = el.selectable || matches!(el.kind, Kind::Input { .. });
        let scrolls = matches!(el.kind, Kind::Scroll | Kind::List { .. });
        let reacts = interactive || el.hover.is_some();
        let hovered = reacts && ctx.enabled && self.memory.hover.contains(&id);
        let pressed = hovered && self.memory.pressed == Some(id);
        if interactive {
            ctx.hovered = hovered;
        }

        if reacts || selects || scrolls || el.blocks || el.drag_window || el.tip.is_some() {
            let mut hit = Hit::new(id, at, ctx.clip, ctx.parent);
            hit.click = el.click.take();
            hit.double = el.double.take();
            hit.role = el.role;
            hit.enabled = ctx.enabled;
            hit.tip = el.tip.take().map(|t| t.into_owned());
            hit.popup = el.popup.take().map(Rc::new);
            hit.scrolls = scrolls;
            hit.drag_window = el.drag_window;
            hit.blocks = el.blocks;
            if let Some(label) = el.label.take() {
                hit.label = label.into_owned();
                // What a closed list shows is its value.
                ctx.named |= hit.popup.is_some();
            } else if interactive {
                gather(el, &mut hit.label);
                ctx.named = true;
            }
            self.frame.hits.push(hit);
            ctx.parent = Some(self.frame.hits.len() - 1);
        }

        let mut paint = match (pressed, hovered) {
            (true, _) => el.press.or(el.hover).unwrap_or(el.paint),
            (_, true) => el.hover.unwrap_or(el.paint),
            _ => el.paint,
        };
        if hovered && paint.fg.is_none() {
            paint.fg = el.paint.fg;
        }
        // Text keeps its colour out of this: it changes with what is around it.
        if reacts || (!paint.bg.is_none() && el.radius > 0.0) {
            paint = self.faded(id, paint);
        }
        if let Some(fg) = paint.fg {
            ctx.fg = fg;
        }

        let seen = at.intersect(&ctx.clip);
        let visible = !seen.is_empty() && ctx.opacity > 0.003;
        if visible {
            if let Some((y, blur, c)) = el.shadow {
                self.shadow(at, el.radius, y, blur, c, ctx.opacity);
            }
            if !paint.bg.is_none() {
                let r = self.snap(at);
                self.fill(r, el.radius, paint.bg, ctx.opacity);
            }
            if paint.border.a > 0.0 {
                self.outline(at, el.radius, paint.border, ctx.opacity);
            }
            if self.memory.focus == Some(id) && self.memory.focus_shown {
                let ring = Rect::new(at.x - 2.0, at.y - 2.0, at.w + 4.0, at.h + 4.0);
                self.outline(ring, el.radius + 2.0, theme::ACCENT_BRIGHT, ctx.opacity);
            }
        }

        let inner = Rect::new(
            at.x + el.pad.l,
            at.y + el.pad.t,
            (at.w - el.pad.across()).max(0.0),
            (at.h - el.pad.down()).max(0.0),
        );
        match &mut el.kind {
            Kind::Text(text) => {
                if self.memory.reads && !ctx.named && !el.selectable && !text.is_empty() {
                    let after = self.frame.hits.len();
                    let words = Words { id, text: text.to_string(), rect: at, clip: ctx.clip, live: el.live, after };
                    self.frame.words.push(words);
                }
                let style = ctx.font.style_of(el.font.spacing, el.font.line_height, el.wrap_text, el.text_align);
                if el.selectable {
                    self.edit(id, text, "", style, inner, ctx, None, None, visible);
                } else if visible {
                    let layout = self.texts.at_width(text, style, inner.w).cloned();
                    self.text(layout, inner, inner.x, ctx.fg, ctx.opacity);
                }
                return;
            }
            Kind::Input { value, hint, change, submit } => {
                let style = ctx.font.style_of(0.0, 0.0, false, Align::Start);
                let (change, submit) = (change.clone(), submit.clone());
                self.edit(id, value, hint, style, inner, ctx, Some(change), submit, visible);
                return;
            }
            Kind::Path(data) => {
                if visible {
                    let data = *data;
                    let degrees = self.turned(id, if ctx.hovered { el.rotate_on_hover } else { 0.0 });
                    self.icon(data, inner, degrees, ctx.fg, ctx.opacity);
                }
                return;
            }
            Kind::Image(image) => {
                if visible {
                    let image = image.clone();
                    self.image(&image, inner, ctx.opacity);
                }
                return;
            }
            Kind::Progress(value) => {
                if visible {
                    let value = *value;
                    self.progress(id, value, at, paint.fg.unwrap_or(theme::ACCENT.into()), ctx.opacity);
                }
                return;
            }
            Kind::Ring => {
                if visible {
                    self.ring(at, ctx.opacity);
                }
                return;
            }
            _ => {}
        }

        let clips = el.clip || scrolls;
        if clips {
            ctx.clip = at.intersect(&ctx.clip);
            if visible {
                let r = self.snap(ctx.clip);
                unsafe { self.target.dc.PushAxisAlignedClip(&rect(r), D2D1_ANTIALIAS_MODE_ALIASED) };
            }
        }
        let mut down = 0.0;
        if scrolls {
            let step = self.memory.step;
            let s = self.memory.scroll(id);
            let distance = s.target - s.offset;
            if distance.abs() > 0.5 {
                s.offset += distance * step;
                self.frame.moving = true;
            } else {
                s.offset = s.target;
            }
            down = (self.memory.scroll(id).offset * self.scale).round() / self.scale;
        }
        for (i, c) in el.children.iter_mut().enumerate() {
            let cid = c.key.unwrap_or_else(|| mix(id, i as u64 + 1));
            self.draw(c, cid, at.x, at.y - down, ctx);
        }
        if clips && visible {
            unsafe { self.target.dc.PopAxisAlignedClip() };
        }
        if scrolls && visible {
            self.bar(id, at);
        }
    }

    // ------------------------------------------------------------- movement

    fn faded(&mut self, id: u64, to: Paint) -> Paint {
        let (now, number) = (self.now, self.number);
        let f = self.memory.fades.entry(id).or_insert(Fade { from: to, to, start: now - FADE, used: number });
        f.used = number;
        let at = |f: &Fade| f.from.lerp(f.to, ease(now.duration_since(f.start).as_secs_f32() / FADE.as_secs_f32()));
        if f.to != to {
            f.from = at(f);
            f.to = to;
            f.start = now;
        }
        if now.duration_since(f.start) >= FADE {
            return to;
        }
        self.frame.moving = true;
        at(f)
    }

    fn turned(&mut self, id: u64, to: f32) -> f32 {
        if to == 0.0 && !self.memory.turns.contains_key(&id) {
            return 0.0;
        }
        let step = self.memory.step;
        let t = self.memory.turns.entry(id).or_insert((0.0, 0));
        t.0 += (to - t.0) * step;
        t.1 = self.number;
        if (to - t.0).abs() < 0.3 {
            t.0 = to;
        } else {
            self.frame.moving = true;
        }
        let at = t.0;
        if at == 0.0 {
            self.memory.turns.remove(&id);
        }
        at
    }

    // -------------------------------------------------------------- drawing

    fn brush(&mut self, fill: Fill, r: Rect, opacity: f32) -> Option<ID2D1Brush> {
        unsafe {
            if fill.is_flat() {
                self.target.solid.SetColor(&color(Color { a: fill.from.a * opacity, ..fill.from }));
                return self.target.solid.cast().ok();
            }
            let (a, b) = (fill.from, fill.to);
            let key = [a.r, a.g, a.b, a.a, b.r, b.g, b.b, b.a].map(f32::to_bits);
            let stops = |dc: &ID2D1DeviceContext| {
                let stops = [
                    D2D1_GRADIENT_STOP { position: 0.0, color: color(a) },
                    D2D1_GRADIENT_STOP { position: 1.0, color: color(b) },
                ];
                let target: &ID2D1RenderTarget = dc;
                target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            };
            if fill.direction == Direction::Radial {
                if !self.target.radial.contains_key(&key) {
                    let made = stops(&self.target.dc)
                        .and_then(|s| self.target.dc.CreateRadialGradientBrush(&Default::default(), None, &s));
                    self.target.radial.insert(key, made.ok()?);
                }
                let brush = &self.target.radial[&key];
                brush.SetCenter(Vector2 { X: r.x + r.w / 2.0, Y: r.y + r.h / 2.0 });
                brush.SetRadiusX(r.w / 2.0);
                brush.SetRadiusY(r.h / 2.0);
                brush.SetOpacity(opacity);
                return brush.cast().ok();
            }
            // Colours on their way from one gradient to another would fill the cache.
            if self.target.linear.len() > 64 {
                self.target.linear.clear();
            }
            if !self.target.linear.contains_key(&key) {
                let made = stops(&self.target.dc)
                    .and_then(|s| self.target.dc.CreateLinearGradientBrush(&Default::default(), None, &s));
                self.target.linear.insert(key, made.ok()?);
            }
            let brush = &self.target.linear[&key];
            let (dx, dy) = match fill.direction {
                Direction::Right => (r.w, 0.0),
                Direction::Diagonal => (r.w, r.h),
                _ => (0.0, r.h),
            };
            brush.SetStartPoint(Vector2 { X: r.x, Y: r.y });
            brush.SetEndPoint(Vector2 { X: r.x + dx, Y: r.y + dy });
            brush.SetOpacity(opacity);
            brush.cast().ok()
        }
    }

    fn fill(&mut self, r: Rect, radius: f32, fill: Fill, opacity: f32) {
        let Some(brush) = self.brush(fill, r, opacity) else {
            return;
        };
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        unsafe {
            if radius <= 0.0 {
                self.target.dc.FillRectangle(&rect(r), &brush);
            } else {
                let shape = D2D1_ROUNDED_RECT { rect: rect(r), radiusX: radius, radiusY: radius };
                self.target.dc.FillRoundedRectangle(&shape, &brush);
            }
        }
    }

    /// One physical pixel inside the edge.
    fn outline(&mut self, r: Rect, radius: f32, c: Color, opacity: f32) {
        let line = self.scale.round().max(1.0) / self.scale;
        let r = self.snap(r).inset(line / 2.0);
        let radius = (radius - line / 2.0).min(r.w / 2.0).min(r.h / 2.0).max(0.0);
        let Some(brush) = self.brush(c.into(), r, opacity) else {
            return;
        };
        let shape = D2D1_ROUNDED_RECT { rect: rect(r), radiusX: radius, radiusY: radius };
        unsafe { self.target.dc.DrawRoundedRectangle(&shape, &brush, line, None) };
    }

    /// A stack of ever larger, ever fainter shapes: a blur without an effect graph.
    fn shadow(&mut self, r: Rect, radius: f32, y: f32, blur: f32, c: Color, opacity: f32) {
        const STEPS: i32 = 8;
        for i in 0..STEPS {
            let out = blur * (i as f32 / (STEPS - 1) as f32 - 0.35);
            let shape = Rect::new(r.x, r.y + y, r.w, r.h).inset(-out);
            let c = Color { a: c.a / STEPS as f32, ..c };
            self.fill(shape, radius.min(r.h / 2.0) + out.max(0.0), c.into(), opacity);
        }
    }

    fn text(&mut self, layout: Option<IDWriteTextLayout>, r: Rect, x: f32, fill: Fill, opacity: f32) {
        let (Some(layout), Some(brush)) = (layout, self.brush(fill, r, opacity)) else {
            return;
        };
        let y = (r.y * self.scale).round() / self.scale;
        let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
        unsafe { self.target.dc.DrawTextLayout(Vector2 { X: x, Y: y }, &layout, &brush, options) };
    }

    #[allow(clippy::too_many_arguments)]
    fn edit(
        &mut self,
        id: u64,
        text: &str,
        hint: &str,
        style: TextStyle,
        r: Rect,
        ctx: Context,
        change: Option<TextHandler<S>>,
        submit: Option<Handler<S>>,
        visible: bool,
    ) {
        let editable = change.is_some();
        if let Some(hit) = self.frame.hits.last_mut().filter(|h| h.id == id) {
            hit.edit = Some(Edit { text: text.to_string(), style, rect: r, change, submit });
            if hit.label.is_empty() {
                hit.label = hint.to_string();
            }
        }
        if !visible {
            return;
        }
        let focused = self.memory.focus == Some(id);
        let width = if style.wrap { r.w } else { WIDE };
        let Some(layout) = self.texts.at_width(text, style, width).cloned() else {
            return;
        };
        let mut state = self.memory.edits.get(&id).cloned().unwrap_or_default();
        let end = text.encode_utf16().count();
        state.caret = state.caret.min(end);
        state.anchor = state.anchor.min(end);

        let caret_x = |at: usize| unsafe {
            let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
            let _ = layout.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut m);
            x
        };
        let caret = if editable && focused { caret_x(state.caret) } else { 0.0 };
        if editable && focused {
            state.scroll = state.scroll.min(caret).max(caret - r.w + 2.0).max(0.0);
        } else {
            state.scroll = 0.0;
        }

        let clip = self.snap(Rect::new(r.x - 1.0, r.y - 2.0, r.w + 2.0, r.h + 4.0));
        unsafe { self.target.dc.PushAxisAlignedClip(&rect(clip), D2D1_ANTIALIAS_MODE_ALIASED) };
        let (from, to) = state.range();
        if focused && from < to {
            let mut boxes = vec![DWRITE_HIT_TEST_METRICS::default(); 64];
            let mut count = 0;
            let (start, length) = (from as u32, (to - from) as u32);
            let x = r.x - state.scroll;
            if unsafe { layout.HitTestTextRange(start, length, x, r.y, Some(&mut boxes), &mut count) }.is_ok() {
                for b in &boxes[..(count as usize).min(64)] {
                    self.fill(Rect::new(b.left, b.top, b.width, b.height), 0.0, theme::ACCENT_TINT.into(), 2.0);
                }
            }
        }
        if text.is_empty() && !hint.is_empty() {
            let layout = self.texts.at_width(hint, style, r.w).cloned();
            self.text(layout, r, r.x, theme::FAINT.into(), ctx.opacity);
        } else {
            self.text(Some(layout.clone()), r, r.x - state.scroll, ctx.fg, ctx.opacity);
        }
        if editable && focused && self.memory.caret_on {
            let line = Rect::new(r.x + caret - state.scroll, r.y + 1.0, 1.5, r.h - 2.0);
            self.fill(line, 0.0, theme::ACCENT_BRIGHT.into(), 1.0);
        }
        unsafe { self.target.dc.PopAxisAlignedClip() };
        if focused {
            self.memory.edits.insert(id, state);
        }
    }

    fn icon(&mut self, data: &'static str, r: Rect, degrees: f32, fill: Fill, opacity: f32) {
        if !self.paths.contains_key(&data.as_ptr()) {
            let Ok(made) = geometry(self.factory, data) else {
                return;
            };
            self.paths.insert(data.as_ptr(), made);
        }
        let (shape, bounds) = self.paths[&data.as_ptr()].clone();
        let scale = (r.w / bounds.w.max(0.01)).min(r.h / bounds.h.max(0.01));
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (bx, by) = (bounds.x + bounds.w / 2.0, bounds.y + bounds.h / 2.0);
        let (s, c) = degrees.to_radians().sin_cos();
        let (s, c) = (s * scale, c * scale);
        // The brush would be drawn through the same matrix; icons are one colour or close to it.
        let Some(brush) = self.brush(fill, bounds, opacity) else {
            return;
        };
        let place = Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: cx - bx * c + by * s, M32: cy - bx * s - by * c };
        unsafe {
            self.target.dc.SetTransform(&place);
            self.target.dc.FillGeometry(&shape, &brush, None);
            self.target.dc.SetTransform(&IDENTITY);
        }
    }

    fn image(&mut self, image: &Image, r: Rect, opacity: f32) {
        let data = &image.0;
        if !self.target.bitmaps.contains_key(&data.id) {
            let look = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let size = D2D_SIZE_U { width: data.width, height: data.height };
            let made = unsafe {
                let target: &ID2D1RenderTarget = &self.target.dc;
                target.CreateBitmap(size, Some(data.pixels.as_ptr().cast()), data.width * 4, &look)
            };
            let Ok(bitmap) = made else { return };
            self.target.bitmaps.insert(data.id, (bitmap, 0));
        }
        let Some(entry) = self.target.bitmaps.get_mut(&data.id) else {
            return;
        };
        entry.1 = self.number;
        let bitmap = entry.0.clone();
        let k = (r.w / data.width as f32).min(r.h / data.height as f32);
        let (w, h) = (data.width as f32 * k, data.height as f32 * k);
        let to = self.snap(Rect::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h));
        let smooth = D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC;
        unsafe { self.target.dc.DrawBitmap(&bitmap, Some(&rect(to)), opacity, smooth, None, None) };
    }

    fn progress(&mut self, id: u64, value: Option<f32>, r: Rect, fill: Fill, opacity: f32) {
        self.fill(r, theme::PILL, theme::SURFACE_INSET.into(), opacity);
        let part = match value {
            Some(v) => {
                // Moves to a new value instead of jumping, forwards only.
                let v = v.clamp(0.0, 1.0);
                let (number, step) = (self.number, self.memory.step);
                let t = self.memory.turns.entry(id).or_insert((v, 0));
                t.1 = number;
                t.0 = if v < t.0 || v - t.0 < 0.002 { v } else { t.0 + (v - t.0) * step };
                self.frame.moving |= t.0 != v;
                Rect::new(r.x, r.y, r.w * t.0, r.h)
            }
            None => {
                self.frame.turning = true;
                let t = self.seconds() % 1.6 / 1.6;
                let (from, to) = (r.w * (t * 1.4 - 0.4), r.w * (t * 1.4));
                Rect::new(r.x + from, r.y, to - from, r.h).intersect(&r)
            }
        };
        if part.w > 0.5 {
            self.fill(part, theme::PILL, fill, opacity);
        }
    }

    fn seconds(&self) -> f32 {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        (self.now.duration_since(*START.get_or_init(|| self.now)).as_secs_f64() % 3600.0) as f32
    }

    fn ring(&mut self, r: Rect, opacity: f32) {
        self.frame.turning = true;
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let Some(brush) = self.brush(theme::ACCENT_BRIGHT.into(), r, opacity) else {
            return;
        };
        let circle =
            D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r.w / 2.0 - 1.0, radiusY: r.h / 2.0 - 1.0 };
        unsafe {
            self.target.dc.SetTransform(&turn(self.seconds() / 0.9 * 360.0 % 360.0, cx, cy));
            self.target.dc.DrawEllipse(&circle, &brush, 2.0, self.dashes);
            self.target.dc.SetTransform(&IDENTITY);
        }
    }

    fn bar(&mut self, id: u64, area: Rect) {
        let hot = self.memory.grabbed_bar == Some(id) || self.memory.hover.contains(&bar_id(id));
        let Some((track, thumb)) = bar_rects(self.memory.scroll(id), area) else {
            return;
        };
        let mut hit = Hit::new(bar_id(id), track, area, self.frame.hits.iter().rposition(|h| h.id == id));
        hit.enabled = false;
        self.frame.hits.push(hit);
        let c = if hot { crate::rgba(0x59FF_FFFF) } else { crate::rgba(0x2EFF_FFFF) };
        self.fill(thumb, theme::PILL, c.into(), 1.0);
    }

    // ------------------------------------------------------------- overlays

    /// The open combo box, over everything else.
    fn popup(&mut self) {
        let Some(open) = self.memory.open else { return };
        let owner = self.frame.hits.iter().find(|h| h.id == open && h.enabled).map(|h| (h.rect, h.popup.clone()));
        let Some((anchor, Some(popup))) = owner else {
            self.memory.open = None;
            return;
        };
        const ROW: f32 = 36.0;
        let window = self.window;
        let font = Inherited { size: theme::FONT_BODY, weight: 400, mono: false };
        let style = font.style_of(0.0, 0.0, false, Align::Start);
        let widest = popup.items.iter().map(|i| self.texts.measure(i, style, 520.0).w).fold(0.0, f32::max);
        let w = (widest + 28.0 + BAR).max(anchor.w).min(window.w - 16.0);
        let content = popup.items.len() as f32 * ROW;
        let below = window.bottom() - anchor.bottom() - 14.0;
        let above = anchor.y - 14.0;
        let up = below < content.min(200.0) && above > below;
        let h = (content + 8.0).min(if up { above } else { below }).clamp(ROW, 380.0);
        let x = anchor.x.min(window.w - w - 8.0).max(8.0);
        let area = Rect::new(x, if up { anchor.y - h - 6.0 } else { anchor.bottom() + 6.0 }, w, h);

        let mut behind = Hit::new(POPUP, window, window, None);
        behind.blocks = true;
        self.frame.hits.push(behind);
        self.shadow(area, theme::CORNER_CONTROL, 8.0, 18.0, crate::rgba(0x8000_0000), 1.0);
        self.fill(area, theme::CORNER_CONTROL, theme::SURFACE_FLAT.into(), 1.0);
        self.outline(area, theme::CORNER_CONTROL, theme::STROKE_STRONG, 1.0);

        let list = area.inset(4.0);
        let sid = mix(open, POPUP);
        let mut holder = Hit::new(sid, list, list, None);
        holder.scrolls = true;
        self.frame.hits.push(holder);
        let parent = Some(self.frame.hits.len() - 1);
        let s = self.memory.scroll(sid);
        s.settle(content, list.h);
        s.offset = s.target;
        let offset = s.offset;
        unsafe { self.target.dc.PushAxisAlignedClip(&rect(list), D2D1_ANTIALIAS_MODE_ALIASED) };
        for (i, item) in popup.items.iter().enumerate() {
            let r = Rect::new(list.x, list.y + i as f32 * ROW - offset, list.w, ROW);
            if r.intersect(&list).is_empty() {
                continue;
            }
            let id = mix(sid, i as u64);
            let mut hit = Hit::new(id, r, list, parent);
            let choose = popup.choose.clone();
            hit.click = Some(Rc::new(move |s, cx| choose(s, cx, i)));
            hit.label = item.clone();
            self.frame.hits.push(hit);
            if popup.selected == Some(i) {
                self.fill(r.inset(1.0), 7.0, theme::ACCENT_TINT.into(), 1.0);
            } else if self.memory.hover.contains(&id) || self.memory.focus == Some(id) {
                self.fill(r.inset(1.0), 7.0, theme::SURFACE_HOVER.into(), 1.0);
            }
            let h = self.texts.measure(item, style, f32::INFINITY).h;
            let t = Rect::new(r.x + 10.0, r.y + (ROW - h) / 2.0, r.w - 20.0, h);
            let layout = self.texts.at_width(item, style, t.w).cloned();
            self.text(layout, t, t.x, theme::TEXT.into(), 1.0);
        }
        unsafe { self.target.dc.PopAxisAlignedClip() };
        self.bar(sid, list);
    }

    fn tooltip(&mut self, text: &str, x: f32, y: f32) {
        let style =
            Inherited { size: theme::FONT_DETAIL, weight: 400, mono: false }.style_of(0.0, 0.0, true, Align::Start);
        let size = self.texts.measure(text, style, 380.0);
        let (w, h) = (size.w + 22.0, size.h + 14.0);
        let left = (x + 10.0).min(self.window.w - w - 6.0).max(6.0);
        let top = if y + 22.0 + h > self.window.h { y - h - 8.0 } else { y + 22.0 };
        let r = Rect::new(left, top, w, h);
        self.shadow(r, 8.0, 5.0, 12.0, crate::rgba(0x8000_0000), 1.0);
        self.fill(r, 8.0, crate::rgb(0x20273A).into(), 1.0);
        self.outline(r, 8.0, theme::STROKE_STRONG, 1.0);
        let inner = Rect::new(r.x + 11.0, r.y + 7.0, size.w, size.h);
        let layout = self.texts.at_width(text, style, inner.w).cloned();
        self.text(layout, inner, inner.x, theme::TEXT.into(), 1.0);
    }
}

pub(crate) fn bar_id(scroll: u64) -> u64 {
    mix(scroll, 0xBA5)
}

/// The scroll bar's strip and its thumb, when there is anything to scroll.
pub(crate) fn bar_rects(s: &Scroll, area: Rect) -> Option<(Rect, Rect)> {
    if !s.overflows {
        return None;
    }
    let track = Rect::new(area.right() - 10.0, area.y + 2.0, 10.0, area.h - 4.0);
    let h = (track.h * s.view / s.content).max(28.0).min(track.h);
    let y = track.y + (track.h - h) * (s.offset / (s.content - s.view)).clamp(0.0, 1.0);
    Some((track, Rect::new(track.x + 3.0, y, 5.0, h)))
}

impl Inherited {
    fn style_of(self, spacing: f32, line_height: f32, wrap: bool, align: Align) -> TextStyle {
        TextStyle { size: self.size, weight: self.weight, mono: self.mono, spacing, line_height, wrap, align }
    }
}

/// The words inside an element, which are its name to a screen reader.
fn gather<S>(el: &El<S>, out: &mut String) {
    if let Kind::Text(t) = &el.kind {
        if !out.is_empty() {
            out.push_str(", ");
        }
        out.push_str(t);
    }
    for c in &el.children {
        gather(c, out);
    }
}

/// Absolute SVG path commands to a shape and its bounds.
fn geometry(factory: &ID2D1Factory, data: &str) -> Result<(ID2D1PathGeometry, Rect)> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    for ch in data.chars() {
        if ch.is_ascii_alphabetic() || ch == ',' || ch.is_whitespace() {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            if ch.is_ascii_alphabetic() {
                word.push(ch);
                if ch != 'F' {
                    tokens.push(std::mem::take(&mut word));
                }
            }
        } else {
            word.push(ch);
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }

    unsafe {
        let shape = factory.CreatePathGeometry()?;
        let sink = shape.Open()?;
        sink.SetFillMode(if data.starts_with("F1") { D2D1_FILL_MODE_WINDING } else { D2D1_FILL_MODE_ALTERNATE });
        let mut it = tokens.iter().skip(usize::from(data.starts_with('F'))).peekable();
        let (mut open, mut at, mut command) = (false, Vector2 { X: 0.0, Y: 0.0 }, 'M');
        while let Some(t) = it.peek() {
            if t.len() == 1 && t.as_bytes()[0].is_ascii_alphabetic() {
                command = t.chars().next().unwrap_or('Z');
                it.next();
                if command == 'Z' {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    continue;
                }
            }
            let mut n = || it.next().and_then(|t| t.parse::<f32>().ok()).unwrap_or(0.0);
            match command {
                'M' => {
                    at = Vector2 { X: n(), Y: n() };
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(at, D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                    command = 'L';
                }
                'L' | 'H' | 'V' => {
                    at = match command {
                        'H' => Vector2 { X: n(), ..at },
                        'V' => Vector2 { Y: n(), ..at },
                        _ => Vector2 { X: n(), Y: n() },
                    };
                    sink.AddLine(at);
                }
                'C' => {
                    let (a, b) = (Vector2 { X: n(), Y: n() }, Vector2 { X: n(), Y: n() });
                    at = Vector2 { X: n(), Y: n() };
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: a, point2: b, point3: at });
                }
                'A' => {
                    let size = D2D_SIZE_F { width: n(), height: n() };
                    let angle = n();
                    let large = if n() != 0.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL };
                    let sweep = if n() != 0.0 {
                        D2D1_SWEEP_DIRECTION_CLOCKWISE
                    } else {
                        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                    };
                    at = Vector2 { X: n(), Y: n() };
                    let arc = D2D1_ARC_SEGMENT {
                        point: at,
                        size,
                        rotationAngle: angle,
                        sweepDirection: sweep,
                        arcSize: large,
                    };
                    sink.AddArc(&arc);
                }
                _ => break,
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
        let b = shape.GetBounds(None)?;
        Ok((shape, Rect::new(b.left, b.top, b.right - b.left, b.bottom - b.top)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses_to_its_own_bounds() {
        use crate::theme::icons::*;
        let factory: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }.unwrap();
        for data in
            [GEAR, SEARCH, FOLDER, FILE, MARK, CHEVRON_DOWN, CHEVRON_UP, MINIMISE, MAXIMISE, RESTORE, CLOSE, CHECK]
        {
            let (_, b) = geometry(&factory, data).unwrap();
            assert!(b.w > 1.0 && b.h > 1.0 && b.right() < 25.0 && b.bottom() < 25.0, "{data}: {b:?}");
        }
    }

    #[test]
    fn a_scroll_offset_stays_inside_its_content() {
        let mut s = Scroll { target: 500.0, offset: 500.0, ..Default::default() };
        s.settle(300.0, 100.0);
        assert_eq!((s.offset, s.overflows), (200.0, true));
        s.settle(50.0, 100.0);
        assert_eq!((s.offset, s.overflows), (0.0, false));
    }
}
