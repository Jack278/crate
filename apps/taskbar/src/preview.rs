//! Live window thumbnails above an app button.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate_common::layout::{scale, Rect};
use crate_win::draw::{glyph, Align, Font, Painter};
use crate_win::monitor::Monitor;
use crate_win::shell::{AppWindow, Thumbnail};
use crate_win::window::{self, Handler, Kind, Message, OwnedWindow, Window};
use crate_win::Result;

use crate::app::App;

const TIMER_HIDE: usize = 1;
/// Time to move the mouse from the button to the thumbnails.
const HIDE_MS: u32 = 300;
const CARD: i32 = 220;
const TITLE: i32 = 34;
const PICTURE: i32 = 130;
const PAD: i32 = 8;

struct Shown {
    window: AppWindow,
    title: String,
    // Kept alive for as long as the picture should be on screen.
    _picture: Option<Thumbnail>,
}

pub struct Preview {
    app: Weak<App>,
    window: std::cell::OnceCell<OwnedWindow>,
    painter: Painter,
    shown: RefCell<Vec<Shown>>,
    hover: Cell<Option<usize>>,
    dpi: Cell<u32>,
}

impl Preview {
    pub fn new(app: &Rc<App>) -> Result<Rc<Self>> {
        let preview = Rc::new(Self {
            app: Rc::downgrade(app),
            window: Default::default(),
            painter: Painter::default(),
            shown: RefCell::default(),
            hover: Cell::new(None),
            dpi: Cell::new(96),
        });
        // Windows draws thumbnails on the ordinary window surface, which a
        // DirectComposition window does not have.
        let window = window::create(
            "Crate.Preview",
            Kind::Toast,
            Rect::default(),
            false,
            Rc::new(PreviewHandler(Rc::downgrade(&preview))),
        )?;
        let _ = preview.window.set(window);
        Ok(preview)
    }

    pub fn is_open(&self) -> bool {
        self.window.get().is_some_and(|w| w.is_visible())
    }

    fn card(&self, i: usize) -> Rect {
        let px = |v| scale(v, self.dpi.get());
        let left = px(PAD) + (px(CARD) + px(PAD)) * i as i32;
        Rect {
            left,
            right: left + px(CARD),
            top: px(PAD),
            bottom: px(PAD + TITLE + PICTURE),
        }
    }

    fn close_button(&self, i: usize) -> Rect {
        let card = self.card(i);
        let size = scale(TITLE, self.dpi.get());
        Rect {
            left: card.right - size,
            bottom: card.top + size,
            ..card
        }
    }

    /// Show the windows of one app above `button`, given in screen pixels.
    pub fn show(&self, windows: &[AppWindow], button: Rect, monitor: Monitor) {
        let Some(own) = self.window.get() else { return };
        own.stop_timer(TIMER_HIDE);
        self.dpi.set(monitor.dpi);
        let px = |v| scale(v, monitor.dpi);
        let fit = (monitor.area.width() - px(PAD)) / px(CARD + PAD);
        let windows = &windows[..windows.len().min(fit.max(1) as usize)];
        let count = windows.len() as i32;
        let width = px(PAD) + count * px(CARD + PAD);
        let height = px(PAD + TITLE + PICTURE + PAD);
        let middle = (button.left + button.right) / 2;
        let left = (middle - width / 2)
            .min(monitor.area.right - width - px(PAD))
            .max(monitor.area.left + px(PAD));
        let bottom = button.top - px(PAD);
        // The old pictures must go before the new layout is shown.
        self.shown.take();
        self.hover.set(None);
        let shown = windows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let picture = Thumbnail::new(own, *w).ok();
                if let Some(p) = &picture {
                    let card = self.card(i);
                    p.show(
                        Rect {
                            top: card.top + px(TITLE),
                            ..card
                        }
                        .inset(px(6)),
                    );
                }
                Shown {
                    window: *w,
                    title: w.title(),
                    _picture: picture,
                }
            })
            .collect();
        self.shown.replace(shown);
        own.show_at(Rect {
            left,
            top: bottom - height,
            right: left + width,
            bottom,
        });
    }

    /// The mouse left the button. Close unless it arrives here soon.
    pub fn leave(&self) {
        if let Some(own) = self.window.get().filter(|w| w.is_visible()) {
            own.start_timer(TIMER_HIDE, HIDE_MS, 0);
        }
    }

    pub fn hide(&self) {
        if let Some(own) = self.window.get().filter(|w| w.is_visible()) {
            own.hide();
            self.shown.take();
            self.painter.release();
        }
    }

    fn paint(&self, window: &Window, app: &App) {
        let theme = app.theme.get();
        let px = |v| scale(v, self.dpi.get());
        let shown = self.shown.borrow();
        let result = self
            .painter
            .paint(&app.factory, window, self.dpi.get(), theme.panel, |c| {
                for (i, s) in shown.iter().enumerate() {
                    let card = self.card(i);
                    let hot = self.hover.get() == Some(i);
                    if hot {
                        c.fill(card, px(6) as f32, theme.hover);
                    }
                    let title = Rect {
                        left: card.left + px(10),
                        right: card.right - px(TITLE),
                        bottom: card.top + px(TITLE),
                        ..card
                    };
                    c.text(&s.title, title, Align::Left, Font::Small, theme.text);
                    if hot {
                        let close = self.close_button(i);
                        c.text(glyph::CLOSE, close, Align::Centre, Font::Icon, theme.text);
                    }
                }
            });
        if let Err(e) = result {
            app.log(&format!("preview frame failed: {e}"));
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.shown.borrow().len()).find(|&i| self.card(i).contains(x, y))
    }
}

struct PreviewHandler(Weak<Preview>);

impl Handler for PreviewHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let p = self.0.upgrade()?;
        let app = p.app.upgrade()?;
        match message {
            Message::Paint => p.paint(window, &app),
            Message::MouseMove { x, y } => {
                window.stop_timer(TIMER_HIDE);
                let hit = p.at(x, y);
                if p.hover.replace(hit) != hit {
                    window.redraw();
                }
            }
            Message::MouseLeave => {
                p.hover.set(None);
                window.redraw();
                p.leave();
            }
            Message::LeftUp { x, y } => {
                if let Some(i) = p.at(x, y) {
                    let target = p.shown.borrow().get(i).map(|s| s.window);
                    let close = p.close_button(i).contains(x, y);
                    p.hide();
                    if let Some(w) = target {
                        if close {
                            w.close();
                        } else {
                            w.toggle(false);
                        }
                    }
                }
            }
            Message::Timer(TIMER_HIDE) => {
                window.stop_timer(TIMER_HIDE);
                p.hide();
            }
            _ => return None,
        }
        Some(0)
    }
}
