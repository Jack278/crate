//! Direct2D and DirectWrite drawing, shown through DirectComposition.
//!
//! If the machine cannot do composition, windows fall back to a plain
//! Direct2D window target. Everything above this module looks the same.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate_common::layout::Rect;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HMODULE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

use crate::window::Window;
use crate::Result;

/// Red, green, blue as `0xRRGGBB`, plus opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colour(pub u32, pub f32);

impl Colour {
    fn d2d(self) -> D2D1_COLOR_F {
        let channel = |shift: u32| ((self.0 >> shift) & 0xff) as f32 / 255.0;
        D2D1_COLOR_F {
            r: channel(16),
            g: channel(8),
            b: channel(0),
            a: self.1,
        }
    }

    pub fn fade(self, opacity: f32) -> Self {
        Self(self.0, self.1 * opacity)
    }
}

/// A picture in memory: rows of blue, green, red, alpha, premultiplied.
#[derive(Debug)]
pub struct Image {
    id: u64,
    pub width: u32,
    pub height: u32,
    pixels: Vec<u8>,
}

impl Image {
    /// `None` if the size and the data do not agree.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let expected = width as usize * height as usize * 4;
        (expected > 0 && pixels.len() == expected).then(|| Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            pixels,
        })
    }

    pub(crate) fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Centre,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Font {
    Small,
    Normal,
    Strong,
    Large,
    /// The name of a page.
    Title,
    /// Program text, where every character is equally wide.
    Mono,
    /// Symbols the size of small text.
    SmallIcon,
    /// Windows 11's own symbol font. Use the constants in `glyph`.
    Icon,
}

/// How part of a `Canvas::rich` text differs from the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Bold,
    Italic,
    Mono,
    Underline,
}

/// Characters in Segoe Fluent Icons, from Microsoft's published list.
pub mod glyph {
    pub const SEARCH: &str = "\u{E721}";
    pub const WIFI: &str = "\u{E701}";
    pub const NO_NETWORK: &str = "\u{EB55}";
    pub const ETHERNET: &str = "\u{E839}";
    pub const FLIGHT: &str = "\u{E709}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const UP: &str = "\u{E70E}";
    pub const LOCK: &str = "\u{E72E}";
    pub const TICK: &str = "\u{E73E}";
    pub const CLOSE: &str = "\u{E711}";
    pub const BELL: &str = "\u{EA8F}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const FILE: &str = "\u{E8A5}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const POWER: &str = "\u{E7E8}";
    pub const CALCULATOR: &str = "\u{E8EF}";
    pub const APP: &str = "\u{E737}";
    pub const BACK: &str = "\u{E72B}";
    pub const RENAME: &str = "\u{E8AC}";
    pub const USER: &str = "\u{E77B}";
    pub const COLOUR: &str = "\u{E790}";
    pub const TASKBAR: &str = "\u{E90E}";
    pub const START: &str = "\u{ECA5}";
    pub const SYSTEM: &str = "\u{E770}";
    pub const CALENDAR: &str = "\u{E787}";
    pub const CLOCK: &str = "\u{E823}";
    pub const UPDATE: &str = "\u{E895}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const NEXT: &str = "\u{E76C}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const UPWARD: &str = "\u{E74A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const DOWN: &str = "\u{E70D}";
    pub const ADD: &str = "\u{E710}";
    pub const CUT: &str = "\u{E8C6}";
    pub const COPY: &str = "\u{E8C8}";
    pub const PASTE: &str = "\u{E77F}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SORT: &str = "\u{E8CB}";
    pub const VIEW: &str = "\u{E8A9}";
    pub const LIST: &str = "\u{E8FD}";
    pub const SELECT: &str = "\u{E762}";
    pub const FILTER: &str = "\u{E71C}";
    pub const TWO_PANES: &str = "\u{E89A}";
    pub const PREVIEW: &str = "\u{E90D}";
    pub const EYE: &str = "\u{E890}";
    pub const MORE: &str = "\u{E712}";
    pub const HOME: &str = "\u{E80F}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const TAG: &str = "\u{E8EC}";
    pub const PIN: &str = "\u{E718}";
    pub const UNPIN: &str = "\u{E77A}";
    pub const ARCHIVE: &str = "\u{F012}";
    pub const TERMINAL: &str = "\u{E756}";
    pub const INFO: &str = "\u{E946}";
    pub const OPEN_WITH: &str = "\u{E7AC}";
    pub const NEW_WINDOW: &str = "\u{E78B}";
    pub const NEW_FOLDER: &str = "\u{E8F4}";
    pub const LINK: &str = "\u{E71B}";
    pub const SHIELD: &str = "\u{E83D}";
    pub const RESTART: &str = "\u{E777}";
    pub const SLEEP: &str = "\u{E708}";
    pub const SIGN_OUT: &str = "\u{F3B1}";
    pub const EJECT: &str = "\u{F847}";
    pub const MINIMISE: &str = "\u{E921}";
    pub const MAXIMISE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const SHUT: &str = "\u{E8BB}";
    pub const SORT_UP: &str = "\u{E96D}";
    pub const SORT_DOWN: &str = "\u{E96E}";
    pub const TASKS: &str = "\u{E9D9}";
    pub const REDO: &str = "\u{E7A6}";
    pub const NETWORK: &str = "\u{E968}";
    pub const RULES: &str = "\u{E9F5}";
    pub const BATTERY: &str = "\u{E83F}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const MOUSE: &str = "\u{E962}";
    pub const KEYBOARD: &str = "\u{E92E}";
    pub const HEADPHONES: &str = "\u{E7F6}";
    pub const GAMEPAD: &str = "\u{E7FC}";
    pub const PERSON: &str = "\u{E77B}";
    pub const PICTURE: &str = "\u{E91B}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const SCREEN: &str = "\u{E7F4}";
    pub const BLUETOOTH: &str = "\u{E702}";
    pub const BRUSH: &str = "\u{E771}";
    pub const GAMES: &str = "\u{E7FC}";
    pub const ACCESS: &str = "\u{E776}";
}

/// The graphics card, shared by every window in the process.
struct Gpu {
    device: ID2D1Device,
    dxgi: IDXGIDevice,
    composition: IDCompositionDevice,
}

impl Gpu {
    fn new(factory: &ID2D1Factory1) -> Result<Self> {
        // SAFETY: every out pointer is a live local, and the interfaces that
        // come back are reference counted by their wrappers.
        unsafe {
            let mut found: Option<ID3D11Device> = None;
            let mut result = Ok(());
            // Software rendering keeps the shell usable without a driver.
            for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                result = D3D11CreateDevice(
                    None,
                    kind,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut found),
                    None,
                    None,
                );
                if result.is_ok() {
                    break;
                }
            }
            result?;
            let dxgi: IDXGIDevice = found.ok_or_else(crate::Error::from_thread)?.cast()?;
            Ok(Self {
                device: factory.CreateDevice(&dxgi)?,
                composition: DCompositionCreateDevice(&dxgi)?,
                dxgi,
            })
        }
    }
}

/// Shared by every window in a process. Clones are the same factory.
#[derive(Clone)]
pub struct Factory(Rc<Parts>);

struct Parts {
    d2d: ID2D1Factory1,
    text: IDWriteFactory,
    gpu: RefCell<Option<Gpu>>,
    composited: bool,
    formats: RefCell<HashMap<u32, Rc<Formats>>>,
}

impl Factory {
    pub fn new() -> Result<Self> {
        // SAFETY: the requested interfaces match the factory types. The
        // single-threaded factory stays on this thread, as it is not Send.
        let (d2d, text): (ID2D1Factory1, IDWriteFactory) = unsafe {
            (
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            )
        };
        let gpu = Gpu::new(&d2d).ok();
        Ok(Self(Rc::new(Parts {
            composited: gpu.is_some(),
            gpu: RefCell::new(gpu),
            d2d,
            text,
            formats: RefCell::default(),
        })))
    }

    /// The fonts for a screen of this sharpness, made once.
    fn formats(&self, dpi: u32) -> Result<Rc<Formats>> {
        if let Some(known) = self.0.formats.borrow().get(&dpi) {
            return Ok(known.clone());
        }
        let made = Rc::new(Formats::new(&self.0.text, dpi as f32 / 96.0)?);
        self.0.formats.borrow_mut().insert(dpi, made.clone());
        Ok(made)
    }

    /// Whether windows should be created for DirectComposition.
    pub fn composited(&self) -> bool {
        self.0.composited
    }

    /// How large some text is, in pixels. Slower than `Canvas::width`, but works
    /// before there is a window to draw in.
    pub fn measure(&self, text: &str, font: Font, dpi: u32) -> Result<(i32, i32)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let formats = self.formats(dpi)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the string is passed with its length and `metrics` is live.
        unsafe {
            self.0
                .text
                .CreateTextLayout(&units, formats.get(font), 100_000.0, 10_000.0)?
                .GetMetrics(&mut metrics)?;
        }
        Ok((
            metrics.widthIncludingTrailingWhitespace.ceil() as i32,
            metrics.height.ceil() as i32,
        ))
    }

    /// Forget the graphics device after it was lost, so the next canvas makes
    /// a new one.
    fn lose_device(&self) {
        self.0.gpu.take();
    }
}

enum Output {
    /// The render target in `Canvas` draws to the window by itself.
    Window,
    Composition {
        chain: IDXGISwapChain1,
        // Dropping these would take the picture off the screen.
        _target: IDCompositionTarget,
        _visual: IDCompositionVisual,
    },
}

struct Formats {
    small: IDWriteTextFormat,
    normal: IDWriteTextFormat,
    strong: IDWriteTextFormat,
    large: IDWriteTextFormat,
    title: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    mono: IDWriteTextFormat,
    small_icon: IDWriteTextFormat,
}

impl Formats {
    fn new(factory: &IDWriteFactory, scale: f32) -> Result<Self> {
        let make = |family: PCWSTR, weight, size: f32| -> Result<IDWriteTextFormat> {
            // SAFETY: the names are static strings, and the trimming options
            // are a live local that DirectWrite copies.
            unsafe {
                let f = factory.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * scale,
                    w!(""),
                )?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let dots = factory.CreateEllipsisTrimmingSign(&f)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                f.SetTrimming(&trim, &dots)?;
                Ok(f)
            }
        };
        let ui = w!("Segoe UI");
        Ok(Self {
            small: make(ui, DWRITE_FONT_WEIGHT_NORMAL, 12.0)?,
            normal: make(ui, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?,
            strong: make(ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0)?,
            large: make(ui, DWRITE_FONT_WEIGHT_NORMAL, 20.0)?,
            title: make(ui, DWRITE_FONT_WEIGHT_SEMI_BOLD, 26.0)?,
            icon: make(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 16.0)?,
            mono: make(w!("Consolas"), DWRITE_FONT_WEIGHT_NORMAL, 13.0)?,
            small_icon: make(w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 10.0)?,
        })
    }

    fn get(&self, font: Font) -> &IDWriteTextFormat {
        match font {
            Font::Small => &self.small,
            Font::Normal => &self.normal,
            Font::Strong => &self.strong,
            Font::Large => &self.large,
            Font::Title => &self.title,
            Font::Icon => &self.icon,
            Font::Mono => &self.mono,
            Font::SmallIcon => &self.small_icon,
        }
    }
}

/// Draws one window. All coordinates are physical pixels.
pub struct Canvas {
    target: ID2D1RenderTarget,
    output: Output,
    size: Cell<(i32, i32)>,
    window: Window,
    brush: ID2D1SolidColorBrush,
    formats: Rc<Formats>,
    text: IDWriteFactory,
    images: RefCell<HashMap<u64, ID2D1Bitmap>>,
    /// The one bitmap that moving pictures are drawn with, and its size.
    film: RefCell<Option<(ID2D1Bitmap, u32, u32)>>,
}

fn rectangle(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}

const PIXELS: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT {
    format: DXGI_FORMAT_B8G8R8A8_UNORM,
    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
};

/// The picture that a swap chain shows, as something to draw on.
fn bitmap_for(context: &ID2D1DeviceContext, surface: &IDXGISurface) -> Result<ID2D1Bitmap1> {
    let properties = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: PIXELS,
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        ..Default::default()
    };
    // SAFETY: `properties` is a live local and both objects share a device.
    unsafe { context.CreateBitmapFromDxgiSurface(surface, Some(&properties)) }
}

impl Canvas {
    pub fn new(factory: &Factory, window: &Window, dpi: u32) -> Result<Self> {
        let size = window.client_size();
        let (target, output) = if window.is_composited() {
            let made = Self::composition(factory, window, size);
            if made.is_err() {
                factory.lose_device();
            }
            made?
        } else {
            Self::plain(factory, window, size)?
        };
        // SAFETY: the colour is a live local.
        let brush = unsafe { target.CreateSolidColorBrush(&Colour(0, 1.0).d2d(), None) }?;
        Ok(Self {
            target,
            output,
            size: Cell::new(size),
            window: *window,
            brush,
            formats: factory.formats(dpi)?,
            text: factory.0.text.clone(),
            images: RefCell::default(),
            film: RefCell::default(),
        })
    }

    fn plain(
        factory: &Factory,
        window: &Window,
        (width, height): (i32, i32),
    ) -> Result<(ID2D1RenderTarget, Output)> {
        // SAFETY: both structures are live locals.
        let target = unsafe {
            factory.0.d2d.CreateHwndRenderTarget(
                // 96 DPI makes one Direct2D unit equal one pixel.
                &D2D1_RENDER_TARGET_PROPERTIES {
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: window.0,
                    pixelSize: D2D_SIZE_U {
                        width: width.max(1) as u32,
                        height: height.max(1) as u32,
                    },
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                },
            )
        }?;
        Ok((target.cast()?, Output::Window))
    }

    fn composition(
        factory: &Factory,
        window: &Window,
        (width, height): (i32, i32),
    ) -> Result<(ID2D1RenderTarget, Output)> {
        let mut gpu = factory.0.gpu.borrow_mut();
        if gpu.is_none() {
            *gpu = Some(Gpu::new(&factory.0.d2d)?);
        }
        let Some(gpu) = gpu.as_ref() else {
            return Err(crate::Error::from_thread());
        };
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: width.max(1) as u32,
            Height: height.max(1) as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        // SAFETY: all pointers are to live locals, every interface comes from
        // the same device, and the window belongs to this thread.
        unsafe {
            let adapter: IDXGIAdapter = gpu.dxgi.GetAdapter()?;
            let dxgi: IDXGIFactory2 = adapter.GetParent()?;
            let chain = dxgi.CreateSwapChainForComposition(&gpu.dxgi, &description, None)?;
            let context = gpu
                .device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let surface: IDXGISurface = chain.GetBuffer(0)?;
            context.SetTarget(&bitmap_for(&context, &surface)?);
            context.SetDpi(96.0, 96.0);
            // ClearType needs an opaque surface, which this is not.
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let target = gpu.composition.CreateTargetForHwnd(window.0, true)?;
            let visual = gpu.composition.CreateVisual()?;
            visual.SetContent(&chain)?;
            target.SetRoot(&visual)?;
            gpu.composition.Commit()?;
            Ok((
                context.cast()?,
                Output::Composition {
                    chain,
                    _target: target,
                    _visual: visual,
                },
            ))
        }
    }

    /// Fit the window's new size.
    fn resize(&self, (width, height): (i32, i32)) -> Result<()> {
        let (width, height) = (width.max(1) as u32, height.max(1) as u32);
        // SAFETY: nothing is being drawn. The old bitmap is let go before the
        // buffers behind it change, as DXGI requires.
        unsafe {
            match &self.output {
                Output::Window => {
                    let target: ID2D1HwndRenderTarget = self.target.cast()?;
                    target.Resize(&D2D_SIZE_U { width, height })
                }
                Output::Composition { chain, .. } => {
                    let context: ID2D1DeviceContext = self.target.cast()?;
                    context.SetTarget(None);
                    let flags = DXGI_SWAP_CHAIN_FLAG(0);
                    chain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, flags)?;
                    let surface: IDXGISurface = chain.GetBuffer(0)?;
                    context.SetTarget(&bitmap_for(&context, &surface)?);
                    Ok(())
                }
            }
        }
    }

    /// Draw one frame. `Ok(false)` means this canvas no longer fits the window
    /// or lost its graphics device: throw it out, make a new one, draw again.
    pub fn frame(
        &self,
        factory: &Factory,
        background: Colour,
        draw: impl FnOnce(&Self),
    ) -> Result<bool> {
        let size = self.window.client_size();
        if size != self.size.get() {
            // Keeping the canvas keeps its pictures, so dragging the edge of a
            // window stays smooth.
            if self.resize(size).is_err() {
                return Ok(false);
            }
            self.size.set(size);
        }
        // SAFETY: BeginDraw and EndDraw are always paired, and `draw` can only
        // reach the drawing methods below.
        let result = unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&background.d2d()));
            draw(self);
            self.target.EndDraw(None, None)
        };
        match result {
            Err(e) if e.code() == D2DERR_RECREATE_TARGET => {
                factory.lose_device();
                return Ok(false);
            }
            other => other?,
        }
        if let Output::Composition { chain, .. } = &self.output {
            // SAFETY: the frame is finished and nothing else uses the chain.
            let shown = unsafe { chain.Present(1, DXGI_PRESENT(0)) };
            if shown == DXGI_ERROR_DEVICE_REMOVED || shown == DXGI_ERROR_DEVICE_RESET {
                factory.lose_device();
                return Ok(false);
            }
            shown.ok()?;
        }
        Ok(true)
    }

    pub fn fill(&self, area: Rect, radius: f32, colour: Colour) {
        let shape = D2D1_ROUNDED_RECT {
            rect: rectangle(area),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: only reachable between BeginDraw and EndDraw; `shape` is live.
        unsafe {
            self.brush.SetColor(&colour.d2d());
            self.target.FillRoundedRectangle(&shape, &self.brush);
        }
    }

    /// The outline of a rectangle, drawn just inside its edge.
    pub fn outline(&self, area: Rect, radius: f32, width: f32, colour: Colour) {
        let mut rect = rectangle(area);
        rect.left += width / 2.0;
        rect.top += width / 2.0;
        rect.right -= width / 2.0;
        rect.bottom -= width / 2.0;
        let shape = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: as in `fill`.
        unsafe {
            self.brush.SetColor(&colour.d2d());
            self.target
                .DrawRoundedRectangle(&shape, &self.brush, width, None);
        }
    }

    /// A straight line from the top left to the bottom right corner of `area`.
    pub fn diagonal(&self, area: Rect, width: f32, colour: Colour) {
        let r = rectangle(area);
        let corner = |x, y| windows_numerics::Vector2 { x, y };
        // SAFETY: as in `fill`.
        unsafe {
            self.brush.SetColor(&colour.d2d());
            self.target.DrawLine(
                corner(r.left, r.top),
                corner(r.right, r.bottom),
                &self.brush,
                width,
                None,
            );
        }
    }

    /// Run `draw` with everything outside `area` cut off.
    pub fn clip(&self, area: Rect, draw: impl FnOnce()) {
        // SAFETY: the push and the pop are always paired.
        unsafe {
            self.target
                .PushAxisAlignedClip(&rectangle(area), D2D1_ANTIALIAS_MODE_ALIASED);
            draw();
            self.target.PopAxisAlignedClip();
        }
    }

    /// Draw a picture, stretched to `area`.
    pub fn image(&self, image: &Image, area: Rect, opacity: f32) {
        let mut images = self.images.borrow_mut();
        if images.len() > 512 {
            images.clear();
        }
        let bitmap = match images.get(&image.id) {
            Some(b) => b.clone(),
            None => {
                let Some(bitmap) = self.upload(image) else {
                    return;
                };
                images.insert(image.id, bitmap.clone());
                bitmap
            }
        };
        self.stamp(&bitmap, area, opacity);
    }

    /// Draw one picture of a film. Unlike with `image`, it is not kept, since
    /// the next one takes its place right away.
    pub fn film(&self, image: &Image, area: Rect) {
        let mut film = self.film.borrow_mut();
        let fits = |f: &&(ID2D1Bitmap, u32, u32)| (f.1, f.2) == (image.width, image.height);
        let bitmap = match film.as_ref().filter(fits) {
            Some((bitmap, ..)) => {
                // SAFETY: the bitmap has the size of `image`, whose data is as
                // long as that size and pitch say.
                let copied = unsafe {
                    bitmap.CopyFromMemory(None, image.pixels.as_ptr().cast(), image.width * 4)
                };
                copied.is_ok().then(|| bitmap.clone())
            }
            None => self.upload(image),
        };
        if let Some(bitmap) = &bitmap {
            self.stamp(bitmap, area, 1.0);
        }
        *film = bitmap.map(|b| (b, image.width, image.height));
    }

    /// Copy a picture to the graphics card.
    fn upload(&self, image: &Image) -> Option<ID2D1Bitmap> {
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: PIXELS,
            dpiX: 96.0,
            dpiY: 96.0,
        };
        // SAFETY: `Image` guarantees width * height * 4 bytes, which is what
        // this size and pitch describe. The data is copied.
        unsafe {
            self.target.CreateBitmap(
                D2D_SIZE_U {
                    width: image.width,
                    height: image.height,
                },
                Some(image.pixels.as_ptr().cast()),
                image.width * 4,
                &properties,
            )
        }
        .ok()
    }

    fn stamp(&self, bitmap: &ID2D1Bitmap, area: Rect, opacity: f32) {
        // SAFETY: only reachable between BeginDraw and EndDraw.
        unsafe {
            self.target.DrawBitmap(
                bitmap,
                Some(&rectangle(area)),
                opacity,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    pub fn text(&self, text: &str, area: Rect, align: Align, font: Font, colour: Colour) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let format = self.formats.get(font);
        let alignment = match align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Centre => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        // SAFETY: only reachable between BeginDraw and EndDraw, and the string
        // is passed with its length.
        unsafe {
            let _ = format.SetTextAlignment(alignment);
            self.brush.SetColor(&colour.d2d());
            self.target.DrawText(
                &units,
                format,
                &rectangle(area),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Text that wraps, cut off with dots after `lines` lines.
    pub fn paragraph(&self, text: &str, area: Rect, align: Align, font: Font, colour: Colour) {
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: only reachable between BeginDraw and EndDraw. The layout is
        // private to this call, so changing it affects nothing else.
        unsafe {
            let Ok(layout) = self.text.CreateTextLayout(
                &units,
                self.formats.get(font),
                area.width() as f32,
                area.height() as f32,
            ) else {
                return;
            };
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = layout.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Centre => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            self.brush.SetColor(&colour.d2d());
            self.target.DrawTextLayout(
                windows_numerics::Vector2 {
                    x: area.left as f32,
                    y: area.top as f32,
                },
                &layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
    }

    /// Wrapped text with some parts in another style. Ranges count UTF-16
    /// units. Returns the height, and draws nothing if `colour` is `None`.
    pub fn rich(
        &self,
        text: &str,
        styles: &[(Range<usize>, Style)],
        (left, top, width): (i32, i32, i32),
        font: Font,
        colour: Option<Colour>,
    ) -> i32 {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: only reachable between BeginDraw and EndDraw. The layout is
        // private to this call, and the strings and `metrics` are live.
        unsafe {
            let Ok(layout) = self.text.CreateTextLayout(
                &units,
                self.formats.get(font),
                width.max(1) as f32,
                1_000_000.0,
            ) else {
                return 0;
            };
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK);
            let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            for (range, style) in styles {
                let range = DWRITE_TEXT_RANGE {
                    startPosition: range.start as u32,
                    length: range.len() as u32,
                };
                let _ = match style {
                    Style::Bold => layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range),
                    Style::Italic => layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range),
                    Style::Mono => layout.SetFontFamilyName(w!("Consolas"), range),
                    Style::Underline => layout.SetUnderline(true, range),
                };
            }
            let _ = layout.GetMetrics(&mut metrics);
            if let Some(colour) = colour {
                self.brush.SetColor(&colour.d2d());
                self.target.DrawTextLayout(
                    windows_numerics::Vector2 {
                        x: left as f32,
                        y: top as f32,
                    },
                    &layout,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
        }
        metrics.height.ceil() as i32
    }

    /// How wide `text` is, counting spaces at the end.
    pub fn width(&self, text: &str, font: Font) -> i32 {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the string is passed with its length and `metrics` is live.
        unsafe {
            if let Ok(layout) =
                self.text
                    .CreateTextLayout(&units, self.formats.get(font), 100_000.0, 1_000.0)
            {
                let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let _ = layout.GetMetrics(&mut metrics);
            }
        }
        metrics.widthIncludingTrailingWhitespace.ceil() as i32
    }
}

/// Keeps a canvas for a window and replaces it when it goes stale.
#[derive(Default)]
pub struct Painter {
    canvas: RefCell<Option<Canvas>>,
}

impl Painter {
    /// Draw the window. An error is returned rather than retried for ever.
    pub fn paint(
        &self,
        factory: &Factory,
        window: &Window,
        dpi: u32,
        background: Colour,
        draw: impl Fn(&Canvas),
    ) -> Result<()> {
        let mut slot = self.canvas.borrow_mut();
        // The second try is for a resized window or a lost graphics device.
        for _ in 0..3 {
            if slot.is_none() {
                *slot = Some(Canvas::new(factory, window, dpi)?);
            }
            let Some(canvas) = slot.as_ref() else { break };
            match canvas.frame(factory, background, &draw) {
                Ok(true) => return Ok(()),
                Ok(false) => *slot = None,
                Err(e) => {
                    *slot = None;
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Free the graphics memory of a window that is hidden.
    pub fn release(&self) {
        self.canvas.take();
    }
}
