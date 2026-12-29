//! A small window that belongs to the mouse: the tip for whatever it rests on,
//! or the icon it is dragging.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use crate_common::layout::{popup_rect, scale, Rect};
use crate_common::settings::Edge;
use crate_win::draw::{Align, Font, Image, Painter};
use crate_win::monitor::Monitor;
use crate_win::window::{self, Handler, Kind, Message, OwnedWindow, Window};
use crate_win::Result;

use crate::app::App;

const PAD: i32 = 9;
const GAP: i32 = 8;
const ICON: i32 = 20;

enum Content {
    Tip(String),
    Icon(Option<Rc<Image>>),
}

pub struct Bubble {
    app: Weak<App>,
    window: OnceCell<OwnedWindow>,
    painter: Painter,
    content: RefCell<Option<Content>>,
    dpi: Cell<u32>,
}

impl Bubble {
    pub fn new(app: &Rc<App>) -> Result<Rc<Self>> {
        let bubble = Rc::new(Self {
            app: Rc::downgrade(app),
            window: OnceCell::new(),
            painter: Painter::default(),
            content: RefCell::default(),
            dpi: Cell::new(96),
        });
        let window = window::create(
            "Crate.Bubble",
            Kind::Toast,
            Rect::default(),
            app.factory.composited(),
            Rc::new(BubbleHandler(Rc::downgrade(&bubble))),
        )?;
        let _ = bubble.window.set(window);
        Ok(bubble)
    }

    /// Show some text next to `anchor`, given in screen pixels.
    pub fn tip(&self, text: &str, anchor: Rect, m: Monitor) {
        let (Some(window), Some(app)) = (self.window.get(), self.app.upgrade()) else {
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            return self.hide();
        }
        let Ok((width, height)) = app.factory.measure(text, Font::Small, m.dpi) else {
            return;
        };
        let px = |v| scale(v, m.dpi);
        let most = m.area.width() - 2 * px(GAP);
        let size = ((width + 2 * px(PAD)).min(most), height + px(PAD));
        let edge = app.settings.get().bar_edge;
        self.dpi.set(m.dpi);
        self.content.replace(Some(Content::Tip(text.to_string())));
        window.show_at(popup_rect(anchor, size, m.area, edge, px(GAP)));
    }

    /// Carry an icon along next to the mouse, away from the bar, so that it
    /// never hides the mark that shows where it would land.
    pub fn carry(&self, image: Option<Rc<Image>>, at: (i32, i32), dpi: u32, edge: Edge) {
        let Some(window) = self.window.get() else {
            return;
        };
        let half = scale(ICON, dpi) * 3 / 4;
        let off = half + scale(14, dpi);
        let (x, y) = match edge {
            Edge::Bottom => (at.0, at.1 - off),
            Edge::Top => (at.0, at.1 + off),
            Edge::Left => (at.0 + off, at.1),
            Edge::Right => (at.0 - off, at.1),
        };
        self.dpi.set(dpi);
        self.content.replace(Some(Content::Icon(image)));
        window.show_at(Rect {
            left: x - half,
            top: y - half,
            right: x + half,
            bottom: y + half,
        });
    }

    pub fn hide(&self) {
        if self.content.take().is_some() {
            if let Some(window) = self.window.get() {
                window.hide();
            }
            self.painter.release();
        }
    }

    fn paint(&self, window: &Window, app: &App) {
        let theme = app.theme.get();
        let dpi = self.dpi.get();
        let px = |v| scale(v, dpi);
        let (width, height) = window.client_size();
        let all = Rect {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        let content = self.content.borrow();
        let result = self.painter.paint(
            &app.factory,
            window,
            dpi,
            theme.panel,
            |c| match &*content {
                Some(Content::Tip(text)) => {
                    let area = Rect {
                        left: px(PAD),
                        right: width - px(PAD) / 2,
                        ..all
                    };
                    c.text(text, area, Align::Left, Font::Small, theme.text);
                }
                Some(Content::Icon(image)) => {
                    c.outline(all, px(6) as f32, px(1) as f32, theme.accent);
                    let area = all.inset((width - px(ICON)) / 2);
                    match image {
                        Some(image) => c.image(image, area, 1.0),
                        None => c.fill(area.inset(px(5)), px(4) as f32, theme.muted),
                    }
                }
                None => {}
            },
        );
        if let Err(e) = result {
            app.log(&format!("tip frame failed: {e}"));
        }
    }
}

struct BubbleHandler(Weak<Bubble>);

impl Handler for BubbleHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let bubble = self.0.upgrade()?;
        let app = bubble.app.upgrade()?;
        match message {
            Message::Paint => bubble.paint(window, &app),
            _ => return None,
        }
        Some(0)
    }
}
