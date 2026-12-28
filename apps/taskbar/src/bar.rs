//! One bar on one monitor: drawing, mouse input and files dropped on it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::layout::{scale, BarLayout, Hit, Rect};
use crate_common::names::{Mode, OPEN_START_MESSAGE, STOP_EVENT};
use crate_common::tray::{Area, Click};
use crate_win::dragdrop::{DropTarget, Effect};
use crate_win::draw::{glyph, Align, Canvas, Font, Painter};
use crate_win::monitor::Monitor;
use crate_win::sync::Event;
use crate_win::window::{self, Handler, Message, Window};
use crate_win::{audio, power, process, shell, wlan};

use crate::app::App;
use crate::flyout::Content;
use crate::worker::detached;

const TIMER_PREVIEW: usize = 1;
const TIMER_SPRING: usize = 2;
const PREVIEW_DELAY_MS: u32 = 350;
/// Holding files over a button this long brings its window forward.
const SPRING_MS: u32 = 600;
pub const DRAG_DISTANCE: i32 = 6;

struct Drag {
    hit: Hit,
    start: (i32, i32),
    at: (i32, i32),
    moving: bool,
}

pub struct Bar {
    app: Rc<App>,
    monitor: Monitor,
    painter: Painter,
    hover: Cell<Option<Hit>>,
    drag: RefCell<Option<Drag>>,
}

/// The layout of a bar window. Tray icons belong to the main monitor only.
pub fn layout_of(app: &App, window: &Window, monitor: &Monitor) -> BarLayout {
    let (width, height) = window.client_size();
    let tray = monitor.primary.then(|| app.tray_icons(Area::Visible).len());
    let apps = app.groups.borrow().len();
    BarLayout::new(width, height, monitor.dpi, apps, tray)
}

/// The tray icon that something dropped at `x` should go in front of.
pub fn tray_position(app: &App, layout: &BarLayout, x: i32) -> Option<String> {
    let icons = app.tray_icons(Area::Visible);
    layout
        .tray
        .iter()
        .zip(&icons)
        .find(|(slot, _)| x < (slot.left + slot.right) / 2)
        .map(|(_, icon)| icon.id.clone())
}

fn centred(area: Rect, size: i32) -> Rect {
    let left = area.left + (area.width() - size) / 2;
    let top = area.top + (area.height() - size) / 2;
    Rect {
        left,
        top,
        right: left + size,
        bottom: top + size,
    }
}

impl Bar {
    pub fn new(app: Rc<App>, monitor: Monitor) -> Self {
        Self {
            app,
            monitor,
            painter: Painter::default(),
            hover: Cell::new(None),
            drag: RefCell::default(),
        }
    }

    fn px(&self, v: i32) -> i32 {
        scale(v, self.monitor.dpi)
    }

    fn layout(&self, window: &Window) -> BarLayout {
        layout_of(&self.app, window, &self.monitor)
    }

    fn paint(&self, window: &Window) {
        let layout = self.layout(window);
        let background = self.app.theme.get().background;
        let result = self.painter.paint(
            &self.app.factory,
            window,
            self.monitor.dpi,
            background,
            |c| self.draw(c, &layout),
        );
        match result {
            Ok(()) => self.app.frame_drawn(),
            Err(e) => self.app.log(&format!("frame failed: {e}")),
        }
    }

    fn draw(&self, c: &Canvas, layout: &BarLayout) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let hot = |hit: Hit, area: Rect| {
            if self.hover.get() == Some(hit) {
                c.fill(area.inset(px(4)), px(6) as f32, theme.hover);
            }
        };

        // Start button: a small crate, three slats.
        hot(Hit::Start, layout.start);
        let mark = centred(layout.start, px(18));
        let slat = (px(18) - 2 * px(2)) / 3;
        for i in 0..3 {
            let top = mark.top + i * (slat + px(2));
            let area = Rect {
                top,
                bottom: top + slat,
                ..mark
            };
            c.fill(area, px(1) as f32, theme.accent);
        }

        self.draw_apps(c, layout);
        if self.monitor.primary {
            self.draw_tray(c, layout, &hot);
        }

        hot(Hit::Clock, layout.clock);
        let (time, date) = &*self.app.clock.borrow();
        let half = layout.clock.height() / 2;
        let line = |top: i32, bottom: i32| Rect {
            top,
            bottom,
            right: layout.clock.right - px(14),
            ..layout.clock
        };
        let (upper, lower) = (
            line(px(5), half + px(1)),
            line(half - px(1), layout.clock.height() - px(5)),
        );
        c.text(time, upper, Align::Right, Font::Small, theme.text);
        c.text(date, lower, Align::Right, Font::Small, theme.muted);
        if self.app.notifications.borrow().unread > 0 {
            let dot = Rect {
                left: layout.clock.right - px(9),
                right: layout.clock.right - px(3),
                top: half - px(3),
                bottom: half + px(3),
            };
            c.fill(dot, px(3) as f32, theme.accent);
        }
    }

    fn draw_tray(&self, c: &Canvas, layout: &BarLayout, hot: &dyn Fn(Hit, Rect)) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let symbol = |text: &str, area: Rect, colour| {
            c.text(text, area, Align::Centre, Font::Icon, colour);
        };
        hot(Hit::Overflow, layout.overflow);
        symbol(glyph::UP, layout.overflow, theme.muted);

        let drag = self.drag.borrow();
        let icons = self.app.tray_icons(Area::Visible);
        for (i, (icon, slot)) in icons.iter().zip(&layout.tray).enumerate() {
            hot(Hit::Tray(i), *slot);
            let lifted = drag
                .as_ref()
                .is_some_and(|d| d.moving && d.hit == Hit::Tray(i));
            let area = centred(*slot, px(16));
            match &icon.image {
                Some(image) => c.image(image, area, if lifted { 0.3 } else { 1.0 }),
                None => c.fill(area.inset(px(4)), px(4) as f32, theme.muted),
            }
        }

        hot(Hit::Wifi, layout.wifi);
        match self.app.wifi.borrow().connected() {
            Some(_) => symbol(glyph::WIFI, layout.wifi, theme.text),
            None => symbol(glyph::NO_NETWORK, layout.wifi, theme.muted),
        }
        hot(Hit::Volume, layout.volume);
        let audio = self.app.audio.borrow();
        let silent = audio.muted || audio.volume.is_none_or(|v| v == 0);
        let speaker = if silent { glyph::MUTE } else { glyph::VOLUME };
        symbol(speaker, layout.volume, theme.text);
    }

    fn draw_apps(&self, c: &Canvas, layout: &BarLayout) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let active = self.app.active.get();
        let flashing = self.app.flashing.borrow();
        let drag = self.drag.borrow();
        let groups = self.app.groups.borrow();
        for (i, (group, slot)) in groups.iter().zip(&layout.apps).enumerate() {
            let mut slot = *slot;
            let lifted = drag.as_ref().filter(|d| d.moving && d.hit == Hit::App(i));
            if let Some(d) = lifted {
                let by = d.at.0 - d.start.0;
                slot.left += by;
                slot.right += by;
            }
            let body = slot.inset(px(4));
            let is_active = active.is_some_and(|w| group.windows.contains(&w));
            let calls = group.windows.iter().any(|w| flashing.contains(&w.key()));
            let radius = px(6) as f32;
            if calls {
                c.fill(body, radius, theme.accent.fade(0.35));
            } else if is_active {
                c.fill(body, radius, theme.active);
            } else if self.hover.get() == Some(Hit::App(i)) || lifted.is_some() {
                c.fill(body, radius, theme.hover);
            }
            let icon = centred(slot, px(24).min(slot.width()));
            match self.app.icon(&group.key, group.windows.first().copied()) {
                Some(image) => c.image(&image, icon, 1.0),
                None => {
                    let name = self.app.app(&group.key).name;
                    let first: String = name.chars().take(1).collect();
                    c.fill(icon, px(4) as f32, theme.field);
                    c.text(&first, icon, Align::Centre, Font::Strong, theme.text);
                }
            }
            // Wide for the active app, a pair of dots for several windows.
            let middle = (slot.left + slot.right) / 2;
            let mark = |left: i32, right: i32, colour| {
                let area = Rect {
                    left: middle + px(left),
                    right: middle + px(right),
                    top: slot.bottom - px(5),
                    bottom: slot.bottom - px(2),
                };
                c.fill(area, px(1) as f32, colour);
            };
            match (is_active, group.windows.len()) {
                (_, 0) => {}
                (true, _) => mark(-8, 8, theme.accent),
                (false, 1) => mark(-3, 3, theme.muted),
                (false, _) => {
                    mark(-7, -1, theme.muted);
                    mark(1, 7, theme.muted);
                }
            }
        }
    }

    fn on_screen(&self, window: &Window, area: Rect) -> Rect {
        let (left, top) = window.to_screen(area.left, area.top);
        Rect {
            left,
            top,
            right: left + area.width(),
            bottom: top + area.height(),
        }
    }

    fn click(&self, window: &Window, hit: Hit) {
        self.hide_preview();
        let layout = self.layout(window);
        let open = |content, area| {
            if let Some(flyout) = self.app.flyout.get() {
                flyout.toggle(content, self.on_screen(window, area), self.monitor);
            }
        };
        match hit {
            Hit::Start => window::broadcast(window::registered_message(OPEN_START_MESSAGE)),
            Hit::App(i) => self.click_app(window, i),
            Hit::Tray(i) => self.click_tray(i, Click::Left),
            Hit::Overflow => open(Content::Overflow, layout.overflow),
            Hit::Wifi => {
                self.app.wifi(wlan::Command::Scan);
                open(Content::Wifi, layout.wifi);
            }
            Hit::Volume => open(Content::Volume, layout.volume),
            Hit::Clock => {
                self.app.notifications.borrow_mut().unread = 0;
                if let Some(toasts) = self.app.toasts.get() {
                    toasts.clear();
                }
                open(Content::Notifications, layout.clock);
            }
        }
    }

    fn click_tray(&self, i: usize, click: Click) {
        if let Some(icon) = self.app.tray_icons(Area::Visible).get(i) {
            self.app.click_tray(&icon.icon, click);
        }
    }

    fn click_app(&self, window: &Window, i: usize) {
        // Copy out first: activating a window can call back into us.
        let Some(group) = self.app.groups.borrow().get(i).cloned() else {
            return;
        };
        match group.windows[..] {
            [] => self.app.launch(&group.key, Vec::new()),
            [only] => only.toggle(self.app.active.get() == Some(only)),
            _ => self.show_preview(window, i),
        }
    }

    fn show_preview(&self, window: &Window, i: usize) {
        let group = self.app.groups.borrow().get(i).cloned();
        let slot = self.layout(window).apps.get(i).copied();
        if let (Some(group), Some(slot), Some(preview)) = (group, slot, self.app.preview.get()) {
            if group.windows.is_empty() {
                preview.hide();
            } else {
                preview.show(&group.windows, self.on_screen(window, slot), self.monitor);
            }
        }
    }

    fn hide_preview(&self) {
        if let Some(preview) = self.app.preview.get() {
            preview.hide();
        }
    }

    fn start_menu(&self, window: &Window) {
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
        // Opening things can block on disk and COM, so never do it here.
        let open = |target: String| detached(move || shell::open(&target));
        match window.popup_menu(&items) {
            Some(0) => open(process::explorer_path().to_string_lossy().into_owned()),
            Some(1) => open("wt.exe".into()),
            Some(2) => open("ms-settings:".into()),
            Some(3) => open("taskmgr.exe".into()),
            Some(5) => {
                // Without a watchdog there is nobody to tell, so just leave.
                if !Event::signal_existing(STOP_EVENT) {
                    window::quit();
                }
            }
            Some(6) => {
                if let Err(e) = power::sign_out() {
                    self.app.log(&format!("sign out failed: {e}"));
                }
            }
            _ => {}
        }
    }

    /// The menu for an app button: recent files, then what to do with the app.
    fn app_menu(&self, window: &Window, i: usize) {
        enum Choice {
            File(String),
            New,
            Pin,
            Close,
        }
        let Some(group) = self.app.groups.borrow().get(i).cloned() else {
            return;
        };
        // Moving the mouse over the open menu must not bring the preview back.
        window.stop_timer(TIMER_PREVIEW);
        self.hide_preview();
        let mut rows: Vec<Option<(String, Choice)>> = Vec::new();
        for file in self.app.recent_files(&group.key) {
            let title = file.rsplit('\\').next().unwrap_or(&file).to_string();
            rows.push(Some((title, Choice::File(file))));
        }
        if !rows.is_empty() {
            rows.push(None);
        }
        rows.push(Some((self.app.app(&group.key).name, Choice::New)));
        let pin = if group.pinned {
            "Unpin from taskbar"
        } else {
            "Pin to taskbar"
        };
        rows.push(Some((pin.into(), Choice::Pin)));
        match group.windows.len() {
            0 => {}
            1 => rows.push(Some(("Close window".into(), Choice::Close))),
            _ => rows.push(Some(("Close all windows".into(), Choice::Close))),
        }
        let labels: Vec<Option<&str>> = rows
            .iter()
            .map(|r| r.as_ref().map(|(text, _)| text.as_str()))
            .collect();
        let chosen = window.popup_menu(&labels);
        match chosen.and_then(|i| rows.swap_remove(i)) {
            Some((_, Choice::File(file))) => self.app.launch(&group.key, vec![file]),
            Some((_, Choice::New)) => self.app.launch(&group.key, Vec::new()),
            Some((_, Choice::Pin)) => self.app.set_pinned(&group.key, !group.pinned),
            Some((_, Choice::Close)) => group.windows.iter().for_each(|w| w.close()),
            None => {}
        }
    }

    fn hovered(&self, window: &Window, hit: Option<Hit>) {
        if self.hover.replace(hit) == hit {
            return;
        }
        window.redraw();
        window.stop_timer(TIMER_PREVIEW);
        let Some(preview) = self.app.preview.get() else {
            return;
        };
        match hit {
            // Moving along the bar with a preview open switches straight away.
            Some(Hit::App(i)) if preview.is_open() => self.show_preview(window, i),
            Some(Hit::App(_)) => window.start_timer(TIMER_PREVIEW, PREVIEW_DELAY_MS, 0),
            _ => preview.leave(),
        }
    }

    fn drag_to(&self, window: &Window, x: i32, y: i32) {
        let (started, tray) = {
            let mut drag = self.drag.borrow_mut();
            let Some(d) = drag.as_mut() else { return };
            let far = self.px(DRAG_DISTANCE);
            let away = (x - d.start.0).abs() > far || (y - d.start.1).abs() > far;
            let started = !d.moving && away;
            d.moving |= started;
            d.at = (x, y);
            (started, matches!(d.hit, Hit::Tray(_)))
        };
        if started {
            window.stop_timer(TIMER_PREVIEW);
            self.hide_preview();
            if tray {
                // Somewhere to drop icons that should be hidden.
                let area = self.on_screen(window, self.layout(window).overflow);
                if let Some(flyout) = self.app.flyout.get() {
                    flyout.show_for_drag(area, self.monitor);
                }
            }
        }
        window.redraw();
    }

    fn finish_drag(&self, window: &Window, x: i32, y: i32) {
        let Some(drag) = self.drag.take() else { return };
        window.release_mouse();
        if !drag.moving {
            return self.click(window, drag.hit);
        }
        match drag.hit {
            Hit::App(from) => {
                let to = self.layout(window).app_position(x);
                self.app.reorder(from, to);
            }
            Hit::Tray(from) => {
                let icons = self.app.tray_icons(Area::Visible);
                if let Some(icon) = icons.get(from) {
                    self.drop_tray_icon(window, &icon.id, window.to_screen(x, y));
                }
            }
            _ => {}
        }
        window.redraw();
    }

    /// Put a tray icon down at a point on the screen.
    fn drop_tray_icon(&self, window: &Window, id: &str, (sx, sy): (i32, i32)) {
        let flyout = self.app.flyout.get();
        if let Some(before) = flyout.and_then(|f| f.overflow_position(sx, sy)) {
            self.app
                .place_tray_icon(id, Area::Overflow, before.as_deref());
        } else if window.area().contains(sx, sy) {
            let (x, _) = window.to_client(sx, sy);
            let before = tray_position(&self.app, &self.layout(window), x);
            self.app
                .place_tray_icon(id, Area::Visible, before.as_deref());
        }
    }

    fn hovered_app(&self) -> Option<usize> {
        match self.hover.get() {
            Some(Hit::App(i)) => Some(i),
            _ => None,
        }
    }

    fn press(&self, window: &Window, x: i32, y: i32, double: bool) {
        match self.layout(window).hit(x, y) {
            Some(Hit::Tray(i)) if double => self.click_tray(i, Click::Double),
            Some(hit) => {
                self.drag.replace(Some(Drag {
                    hit,
                    start: (x, y),
                    at: (x, y),
                    moving: false,
                }));
                window.capture_mouse();
            }
            None => {}
        }
    }
}

impl Handler for Bar {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Paint => self.paint(window),
            Message::MouseMove { x, y } => {
                if self.drag.borrow().is_some() {
                    self.drag_to(window, x, y);
                } else {
                    self.hovered(window, self.layout(window).hit(x, y));
                }
            }
            Message::MouseLeave => self.hovered(window, None),
            Message::LeftDown { x, y } => self.press(window, x, y, false),
            Message::DoubleClick { x, y } => self.press(window, x, y, true),
            Message::LeftUp { x, y } => self.finish_drag(window, x, y),
            Message::CaptureLost => {
                if self.drag.take().is_some_and(|d| d.moving) {
                    window.redraw();
                }
            }
            Message::MiddleUp { x, y } => {
                if let Some(Hit::App(i)) = self.layout(window).hit(x, y) {
                    let key = self.app.groups.borrow().get(i).map(|g| g.key.clone());
                    if let Some(key) = key {
                        self.app.launch(&key, Vec::new());
                    }
                }
            }
            Message::RightUp { x, y } => match self.layout(window).hit(x, y) {
                Some(Hit::Start) => self.start_menu(window),
                Some(Hit::App(i)) => self.app_menu(window, i),
                Some(Hit::Tray(i)) => self.click_tray(i, Click::Right),
                _ => {}
            },
            Message::Wheel { delta, x, y } => {
                if self.layout(window).hit(x, y) == Some(Hit::Volume) {
                    self.app.audio(audio::Command::Change(delta / 60));
                }
            }
            Message::Timer(TIMER_PREVIEW) => {
                window.stop_timer(TIMER_PREVIEW);
                if let Some(i) = self.hovered_app() {
                    self.show_preview(window, i);
                }
            }
            Message::Timer(TIMER_SPRING) => {
                window.stop_timer(TIMER_SPRING);
                let front = self.hovered_app().and_then(|i| {
                    let groups = self.app.groups.borrow();
                    groups.get(i)?.windows.first().copied()
                });
                if let Some(w) = front {
                    w.toggle(false);
                }
            }
            Message::DpiChange => self.app.schedule_rebuild(),
            _ => return None,
        }
        Some(0)
    }
}

/// Files dragged onto the bar from other programs.
pub struct BarDrop {
    bar: Rc<Bar>,
    window: Window,
}

impl BarDrop {
    pub fn new(bar: Rc<Bar>, window: Window) -> Self {
        Self { bar, window }
    }
}

fn is_program(file: &str) -> bool {
    let file = file.to_ascii_lowercase();
    file.ends_with(".exe") || file.ends_with(".lnk")
}

impl DropTarget for BarDrop {
    fn over(&self, x: i32, y: i32, files: &[String], _: Option<Effect>) -> Effect {
        let hit = self.bar.layout(&self.window).hit(x, y);
        if self.bar.hover.replace(hit) != hit {
            self.window.redraw();
            self.window.stop_timer(TIMER_SPRING);
            if let Some(Hit::App(_)) = hit {
                self.window.start_timer(TIMER_SPRING, SPRING_MS, 0);
            }
        }
        match hit {
            Some(Hit::App(_)) => Effect::Open,
            None if files.iter().any(|f| is_program(f)) => Effect::Open,
            _ => Effect::None,
        }
    }

    fn left(&self) {
        self.window.stop_timer(TIMER_SPRING);
        self.bar.hover.set(None);
        self.window.redraw();
    }

    fn dropped(&self, x: i32, y: i32, files: Vec<String>, _: Effect) {
        let app = &self.bar.app;
        match self.bar.layout(&self.window).hit(x, y) {
            Some(Hit::App(i)) => {
                let key = app.groups.borrow().get(i).map(|g| g.key.clone());
                if let Some(key) = key {
                    app.launch(&key, files);
                }
            }
            None => {
                for file in files.iter().filter(|f| is_program(f)) {
                    app.set_pinned(file, true);
                }
            }
            _ => {}
        }
    }
}
