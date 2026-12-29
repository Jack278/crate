//! Notifications that slide away by themselves.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use crate_common::layout::{placed, scale, Rect};
use crate_common::notify::Notification;
use crate_common::settings::{Edge, Place};
use crate_win::draw::{glyph, Align, Font, Painter};
use crate_win::monitor;
use crate_win::window::{self, Handler, Kind, Message, OwnedWindow, Window};
use crate_win::Result;

use crate::app::App;

const TIMER_NEXT: usize = 1;
const SHOW_MS: u32 = 6_000;
const WIDTH: i32 = 360;
const HEIGHT: i32 = 104;
const GAP: i32 = 12;
/// More than this and the rest are only in the list.
const MOST_WAITING: usize = 5;

pub struct Toasts {
    app: Weak<App>,
    window: std::cell::OnceCell<OwnedWindow>,
    painter: Painter,
    /// The first one is on screen. The others are waiting.
    queue: RefCell<Vec<Notification>>,
    dpi: Cell<u32>,
}

impl Toasts {
    pub fn new(app: &Rc<App>) -> Result<Rc<Self>> {
        let toasts = Rc::new(Self {
            app: Rc::downgrade(app),
            window: Default::default(),
            painter: Painter::default(),
            queue: RefCell::default(),
            dpi: Cell::new(96),
        });
        let window = window::create(
            "Crate.Toast",
            Kind::Toast,
            Rect::default(),
            app.factory.composited(),
            Rc::new(ToastHandler(Rc::downgrade(&toasts))),
        )?;
        let _ = toasts.window.set(window);
        Ok(toasts)
    }

    pub fn show(&self, item: Notification) {
        let first = {
            let mut queue = self.queue.borrow_mut();
            if queue.len() < MOST_WAITING {
                queue.push(item);
            }
            queue.len() == 1
        };
        if first {
            self.present();
        }
    }

    /// Take them all away, because the full list is being shown.
    pub fn clear(&self) {
        self.queue.borrow_mut().clear();
        self.next();
    }

    fn present(&self) {
        let (Some(window), Some(app)) = (self.window.get(), self.app.upgrade()) else {
            return;
        };
        let monitors = monitor::all();
        let Some(m) = monitors.first() else { return };
        self.dpi.set(m.dpi);
        let px = |v| scale(v, m.dpi);
        // In the corner nearest to the clock.
        let corner = match app.settings.get().bar_edge {
            Edge::Top => (Place::End, Place::Start),
            Edge::Left => (Place::Start, Place::End),
            Edge::Bottom | Edge::Right => (Place::End, Place::End),
        };
        let size = (px(WIDTH), px(HEIGHT));
        window.show_at(placed(app.free_area(m), size, corner, px(GAP)));
        window.start_timer(TIMER_NEXT, SHOW_MS, 200);
    }

    /// Take the current one away and show the next, if there is one.
    fn next(&self) {
        let more = {
            let mut queue = self.queue.borrow_mut();
            if !queue.is_empty() {
                queue.remove(0);
            }
            !queue.is_empty()
        };
        if more {
            self.present();
        } else if let Some(window) = self.window.get() {
            window.stop_timer(TIMER_NEXT);
            window.hide();
            self.painter.release();
        }
    }

    fn paint(&self, window: &Window, app: &App) {
        let theme = app.theme.get();
        let px = |v| scale(v, self.dpi.get());
        let item = self.queue.borrow().first().cloned();
        let result = self
            .painter
            .paint(&app.factory, window, self.dpi.get(), theme.panel, |c| {
                let Some(item) = &item else { return };
                let line = |top: i32, height: i32| Rect {
                    left: px(16),
                    right: px(WIDTH - 40),
                    top: px(top),
                    bottom: px(top + height),
                };
                c.text(
                    &item.app,
                    line(10, 20),
                    Align::Left,
                    Font::Small,
                    theme.muted,
                );
                c.text(
                    &item.title,
                    line(30, 24),
                    Align::Left,
                    Font::Strong,
                    theme.text,
                );
                let body = line(54, 42);
                c.paragraph(&item.body, body, Align::Left, Font::Normal, theme.text);
                let close = Rect {
                    left: px(WIDTH - 36),
                    right: px(WIDTH - 8),
                    top: px(8),
                    bottom: px(36),
                };
                c.text(glyph::CLOSE, close, Align::Centre, Font::Icon, theme.muted);
            });
        if let Err(e) = result {
            app.log(&format!("notification frame failed: {e}"));
        }
    }
}

struct ToastHandler(Weak<Toasts>);

impl Handler for ToastHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let t = self.0.upgrade()?;
        let app = t.app.upgrade()?;
        match message {
            Message::Paint => t.paint(window, &app),
            // Reading it. Do not take it away.
            Message::MouseMove { .. } => window.stop_timer(TIMER_NEXT),
            Message::MouseLeave => window.start_timer(TIMER_NEXT, SHOW_MS / 2, 200),
            Message::LeftUp { .. } => {
                let id = t.queue.borrow().first().map(|i| i.id);
                if let Some(id) = id {
                    app.notifications.borrow_mut().dismiss(id);
                    app.notifications_changed();
                }
                t.next();
            }
            Message::Timer(TIMER_NEXT) => t.next(),
            _ => return None,
        }
        Some(0)
    }
}
