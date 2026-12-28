//! One bar on one monitor: drawing and mouse input.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::layout::{scale, BarLayout, Hit, Rect};
use crate_common::names::{Mode, STOP_EVENT};
use crate_win::draw::{Align, Canvas};
use crate_win::monitor::Monitor;
use crate_win::sync::Event;
use crate_win::window::{self, Handler, Message, Window};
use crate_win::{process, session, shell};

use crate::app::App;

pub struct Bar {
    app: Rc<App>,
    monitor: Monitor,
    canvas: RefCell<Option<Canvas>>,
    hover: Cell<Option<Hit>>,
}

impl Bar {
    pub fn new(app: Rc<App>, monitor: Monitor) -> Self {
        Self {
            app,
            monitor,
            canvas: RefCell::new(None),
            hover: Cell::new(None),
        }
    }

    fn layout(&self, window: &Window) -> BarLayout {
        let (width, height) = window.client_size();
        // Tray icons and overflow belong to the main monitor only.
        let tray = if self.monitor.primary {
            self.app.tray.borrow().visible().count()
        } else {
            0
        };
        BarLayout::new(
            width,
            height,
            self.monitor.dpi,
            self.app.buttons.borrow().len(),
            tray,
        )
    }

    fn paint(&self, window: &Window) {
        let mut slot = self.canvas.borrow_mut();
        // Two tries: a lost graphics device needs one fresh canvas.
        for _ in 0..2 {
            if slot.is_none() {
                match Canvas::new(&self.app.factory, window, self.monitor.dpi) {
                    Ok(canvas) => *slot = Some(canvas),
                    Err(e) => return self.app.log(&format!("no canvas: {e}")),
                }
            }
            let Some(canvas) = slot.as_ref() else { return };
            let layout = self.layout(window);
            match canvas.frame(self.app.theme.get().background, |c| self.draw(c, &layout)) {
                Ok(true) => return self.app.frame_drawn(),
                Ok(false) => *slot = None,
                Err(e) => {
                    *slot = None;
                    return self.app.log(&format!("frame failed: {e}"));
                }
            }
        }
    }

    fn draw(&self, c: &Canvas, layout: &BarLayout) {
        let theme = self.app.theme.get();
        let px = |v: i32| scale(v, self.monitor.dpi);
        let radius = px(6) as f32;
        let hovered = |hit: Hit| self.hover.get() == Some(hit);

        // Menu button: a small crate, three slats in a frame.
        if hovered(Hit::Menu) {
            c.fill(layout.menu.inset(px(4)), radius, theme.hover);
        }
        let size = px(18);
        let left = layout.menu.left + (layout.menu.width() - size) / 2;
        let top = (layout.menu.height() - size) / 2;
        let slat = (size - 2 * px(2)) / 3;
        for i in 0..3 {
            let y = top + i * (slat + px(2));
            c.fill(
                Rect {
                    left,
                    top: y,
                    right: left + size,
                    bottom: y + slat,
                },
                px(1) as f32,
                theme.accent,
            );
        }

        let active = self.app.active.get();
        for (i, (button, slot)) in self
            .app
            .buttons
            .borrow()
            .iter()
            .zip(&layout.windows)
            .enumerate()
        {
            let is_active = active == Some(button.window);
            let body = Rect {
                left: slot.left + px(2),
                right: slot.right - px(2),
                top: slot.top + px(4),
                bottom: slot.bottom - px(4),
            };
            if is_active {
                c.fill(body, radius, theme.active);
                let middle = (body.left + body.right) / 2;
                c.fill(
                    Rect {
                        left: middle - px(8),
                        right: middle + px(8),
                        top: body.bottom - px(3),
                        bottom: body.bottom,
                    },
                    px(1) as f32,
                    theme.accent,
                );
            } else if hovered(Hit::Window(i)) {
                c.fill(body, radius, theme.hover);
            }
            let label = Rect {
                left: body.left + px(10),
                right: body.right - px(10),
                ..body
            };
            let colour = if is_active { theme.text } else { theme.muted };
            c.text(&button.title, label, Align::Left, false, colour);
        }

        // Placeholder for real icons: the first letter of the tooltip.
        for (i, (icon, slot)) in self
            .app
            .tray
            .borrow()
            .visible()
            .zip(&layout.tray)
            .enumerate()
        {
            if hovered(Hit::Tray(i)) {
                c.fill(slot.inset(px(2)), radius, theme.hover);
            }
            let letter: String = icon.tip.chars().take(1).collect();
            let letter = if letter.is_empty() { "•" } else { &letter };
            c.text(letter, *slot, Align::Centre, true, theme.text);
        }

        let (time, date) = &*self.app.clock.borrow();
        let half = layout.clock.height() / 2;
        let line = |top: i32, bottom: i32| Rect {
            top,
            bottom,
            right: layout.clock.right - px(12),
            ..layout.clock
        };
        c.text(
            time,
            line(px(4), half + px(1)),
            Align::Right,
            true,
            theme.text,
        );
        c.text(
            date,
            line(half - px(1), layout.clock.height() - px(4)),
            Align::Right,
            true,
            theme.muted,
        );
    }

    fn click(&self, window: &Window, x: i32, y: i32) {
        match self.layout(window).hit(x, y) {
            Some(Hit::Menu) => self.main_menu(window),
            Some(Hit::Window(i)) => {
                // Copy out first: activating a window can call back into us.
                let target = self.app.buttons.borrow().get(i).map(|b| b.window);
                if let Some(target) = target {
                    target.toggle(self.app.active.get() == Some(target));
                }
            }
            _ => {}
        }
    }

    fn main_menu(&self, window: &Window) {
        let end = match self.app.mode {
            Mode::Shell => "Switch back to Explorer",
            Mode::Alongside => "Close Crate",
        };
        let items = [
            Some("Files"),
            Some("Terminal"),
            Some("Settings"),
            Some("Task Manager"),
            None,
            Some(end),
            Some("Sign out"),
        ];
        match window.popup_menu(&items) {
            Some(0) => open_later(process::explorer_path().to_string_lossy().into_owned()),
            Some(1) => open_later("wt.exe".into()),
            Some(2) => open_later("ms-settings:".into()),
            Some(3) => open_later("taskmgr.exe".into()),
            Some(5) => {
                // Without a watchdog there is nobody to tell, so just leave.
                if !Event::signal_existing(STOP_EVENT) {
                    window::quit();
                }
            }
            Some(6) => {
                if let Err(e) = session::sign_out() {
                    self.app.log(&format!("sign out failed: {e}"));
                }
            }
            _ => {}
        }
    }

    fn window_menu(&self, window: &Window, x: i32, y: i32) {
        let Some(Hit::Window(i)) = self.layout(window).hit(x, y) else {
            return;
        };
        let target = self.app.buttons.borrow().get(i).map(|b| b.window);
        if let (Some(target), Some(0)) = (target, window.popup_menu(&[Some("Close window")])) {
            target.close();
        }
    }
}

/// Opening things can block on disk and COM, so it never happens on the UI thread.
fn open_later(target: String) {
    std::thread::spawn(move || {
        let _ = shell::open(&target);
    });
}

impl Handler for Bar {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Paint => self.paint(window),
            Message::MouseMove { x, y } => {
                let hit = self.layout(window).hit(x, y);
                if self.hover.replace(hit) != hit {
                    window.redraw();
                }
            }
            Message::MouseLeave => {
                if self.hover.take().is_some() {
                    window.redraw();
                }
            }
            Message::LeftUp { x, y } => self.click(window, x, y),
            Message::RightUp { x, y } => self.window_menu(window, x, y),
            Message::DpiChange => self.app.schedule_rebuild(),
            _ => return None,
        }
        Some(0)
    }
}
