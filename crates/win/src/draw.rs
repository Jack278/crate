//! Direct2D and DirectWrite drawing.
//!
//! Milestone 1 draws straight to the window. The brief calls for
//! DirectComposition, which arrives with the full taskbar in milestone 3.

use crate_common::layout::Rect;
use windows::core::w;
use windows::Win32::Foundation::D2DERR_RECREATE_TARGET;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Centre,
    Right,
}

/// Shared by every window in a process.
pub struct Factory {
    d2d: ID2D1Factory,
    text: IDWriteFactory,
}

impl Factory {
    pub fn new() -> Result<Self> {
        // SAFETY: the requested interfaces match the factory types. The
        // single-threaded factory stays on this thread, as it is not Send.
        unsafe {
            Ok(Self {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                text: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            })
        }
    }
}

/// Draws one window. All coordinates are physical pixels.
pub struct Canvas {
    target: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
    small: IDWriteTextFormat,
    normal: IDWriteTextFormat,
}

fn rectangle(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left as f32,
        top: r.top as f32,
        right: r.right as f32,
        bottom: r.bottom as f32,
    }
}

impl Canvas {
    pub fn new(factory: &Factory, window: &Window, dpi: u32) -> Result<Self> {
        let (width, height) = window.client_size();
        let scale = dpi as f32 / 96.0;
        // SAFETY: every pointer is to a live local, and all COM interfaces are
        // reference counted by the wrappers that hold them.
        unsafe {
            let target = factory.d2d.CreateHwndRenderTarget(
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
            )?;
            let brush = target.CreateSolidColorBrush(&Colour(0, 1.0).d2d(), None)?;
            let format = |size: f32| -> Result<IDWriteTextFormat> {
                let f = factory.text.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * scale,
                    w!(""),
                )?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let dots = factory.text.CreateEllipsisTrimmingSign(&f)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                f.SetTrimming(&trim, &dots)?;
                Ok(f)
            };
            Ok(Self {
                small: format(11.5)?,
                normal: format(12.5)?,
                target,
                brush,
            })
        }
    }

    /// Draw one frame. `Ok(false)` means the graphics device went away: throw
    /// this canvas out, make a new one and draw again.
    pub fn frame(&self, background: Colour, draw: impl FnOnce(&Self)) -> Result<bool> {
        // SAFETY: BeginDraw and EndDraw are always paired, and `draw` can only
        // reach the drawing methods below.
        let result = unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&background.d2d()));
            draw(self);
            self.target.EndDraw(None, None)
        };
        match result {
            Err(e) if e.code() == D2DERR_RECREATE_TARGET => Ok(false),
            other => other.map(|()| true),
        }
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

    pub fn text(&self, text: &str, area: Rect, align: Align, small: bool, colour: Colour) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let format = if small { &self.small } else { &self.normal };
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
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}
