//! One bar on one monitor: drawing, mouse input and files dropped on it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::battery::{self, Battery};
use crate_common::groups::Group;
use crate_common::layout::{scale, BarLayout, Button, Hit, Rect};
use crate_common::names::{Mode, CLOSE_START_MESSAGE, OPEN_START_MESSAGE, STOP_EVENT};
use crate_common::settings::{Edge, Settings};
use crate_common::status::Part;
use crate_common::tray::{self, Area, Click};
use crate_ui::menu::{Entry, Item};
use crate_win::dragdrop::{DropTarget, Effect};
use crate_win::draw::{glyph, Align, Canvas, Font, Painter};
use crate_win::monitor::Monitor;
use crate_win::shell::AppWindow;
use crate_win::sync::Event;
use crate_win::window::{self, Handler, Message, Window};
use crate_win::{audio, bluetooth, ethernet, flight, power, process, shell, wlan};

use crate::app::App;
use crate::flyout::Content;
use crate::worker::detached;

const TIMER_PREVIEW: usize = 1;
const TIMER_SPRING: usize = 2;
const TIMER_TIP: usize = 3;
const PREVIEW_DELAY_MS: u32 = 350;
/// Holding files over a button this long brings its window forward.
const SPRING_MS: u32 = 600;
/// The mouse has to rest this long before a tip appears.
pub const TIP_MS: u32 = 450;
pub const DRAG_DISTANCE: i32 = 6;

struct Drag {
    hit: Hit,
    start: (i32, i32),
    at: (i32, i32),
    moving: bool,
}

/// Win+N, which the main bar has.
pub const HOTKEY_NOTIFICATIONS: i32 = 1;

pub struct Bar {
    app: Rc<App>,
    monitor: Monitor,
    painter: Painter,
    hover: Cell<Option<Hit>>,
    drag: RefCell<Option<Drag>>,
    /// The tray icon whose app was told that the mouse is on it.
    resting: RefCell<Option<tray::TrayIcon>>,
    /// A program is being dragged over the bar and would be pinned.
    pinning: Cell<bool>,
}

/// The layout of a bar window. Tray icons belong to the main monitor only.
pub fn layout_of(app: &App, window: &Window, monitor: &Monitor) -> BarLayout {
    let buttons: Vec<Button> = app.groups.borrow().iter().map(button).collect();
    layout_with(app, window, monitor, &app.settings.get(), &buttons)
}

fn button(group: &Group<AppWindow>) -> Button {
    match group.is_divider() {
        true => Button::Divider,
        false => Button::App,
    }
}

fn layout_with(
    app: &App,
    window: &Window,
    monitor: &Monitor,
    settings: &Settings,
    buttons: &[Button],
) -> BarLayout {
    let tray = monitor.primary.then(|| app.tray_icons(Area::Visible).len());
    let has_bluetooth = *app.bluetooth.borrow() != bluetooth::State::Unavailable;
    BarLayout::new(
        window.client_size(),
        monitor.dpi,
        settings,
        buttons,
        tray,
        has_bluetooth,
        app.batteries.borrow().len(),
    )
}

/// What the network button shows.
#[derive(Debug, PartialEq, Eq)]
enum Link {
    Ethernet,
    Wifi(String),
    /// Wi-Fi is on, but not connected to anything.
    Waiting,
    WifiOff,
    EthernetOff,
}

impl Link {
    fn of(ethernet: ethernet::State, wifi: &wlan::State) -> Self {
        use ethernet::State::{Connected, NoAdapter};
        match (ethernet, wifi) {
            // Windows prefers the cable when it has both.
            (Connected, _) => Self::Ethernet,
            (_, wifi) if wifi.connected().is_some() => {
                Self::Wifi(wifi.connected().map(|n| n.name()).unwrap_or_default())
            }
            (_, wlan::State::Networks(_) | wlan::State::NeedsLocation) => Self::Waiting,
            (_, wlan::State::Off) | (NoAdapter, _) => Self::WifiOff,
            // No Wi-Fi in this computer, or its adapter is switched off.
            _ => Self::EthernetOff,
        }
    }

    fn tip(self) -> String {
        match self {
            Self::Ethernet => "Ethernet: connected".into(),
            Self::Wifi(name) => name,
            Self::Waiting => "Not connected".into(),
            Self::WifiOff => "Wi-Fi is off".into(),
            Self::EthernetOff => "Ethernet is not connected".into(),
        }
    }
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

pub fn kind_glyph(kind: battery::Kind) -> &'static str {
    match kind {
        battery::Kind::Mouse => glyph::MOUSE,
        battery::Kind::Keyboard => glyph::KEYBOARD,
        battery::Kind::Headphones => glyph::HEADPHONES,
        battery::Kind::Gamepad => glyph::GAMEPAD,
        battery::Kind::Other => glyph::BLUETOOTH,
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
            resting: RefCell::default(),
            pinning: Cell::new(false),
        }
    }

    fn px(&self, v: i32) -> i32 {
        scale(v, self.monitor.dpi)
    }

    fn link(&self) -> Link {
        Link::of(self.app.ethernet.get(), &self.app.wifi.borrow())
    }

    fn layout(&self, window: &Window) -> BarLayout {
        layout_of(&self.app, window, &self.monitor)
    }

    fn paint(&self, window: &Window) {
        let layout = self.layout(window);
        let (shown, mark) = self.while_dragging(window, &layout);
        let background = self.app.theme.get().background;
        let result = self.painter.paint(
            &self.app.factory,
            window,
            self.monitor.dpi,
            background,
            |c| self.draw(c, &layout, &shown, mark),
        );
        match result {
            Ok(()) => self.app.frame_drawn(),
            Err(e) => self.app.log(&format!("frame failed: {e}")),
        }
    }

    /// Everything where it would be after dropping what is being dragged, and
    /// the place that it would take. A part of the group with the clock is
    /// already under the mouse. An app is drawn there separately.
    fn while_dragging(&self, window: &Window, layout: &BarLayout) -> (BarLayout, Option<Rect>) {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref().filter(|d| d.moving) else {
            return (layout.clone(), None);
        };
        let mut settings = self.app.settings.get();
        let mut buttons: Vec<Button> = self.app.groups.borrow().iter().map(button).collect();
        if let Hit::App(from) | Hit::AppDivider(from) = d.hit {
            let to = layout.app_position(d.at.0, d.at.1);
            if from < buttons.len() && to < buttons.len() {
                let moved = buttons.remove(from);
                buttons.insert(to, moved);
            }
            let shown = layout_with(&self.app, window, &self.monitor, &settings, &buttons);
            let mark = shown.apps.get(to).copied();
            return (shown, mark);
        }
        let from = layout.status_part(d.hit);
        let to = layout.status_position(d.at.0, d.at.1);
        let (Some(from), Some(to)) = (from, to) else {
            return (layout.clone(), None);
        };
        settings.bar_status = settings.bar_status.moved(from, to);
        let mut shown = layout_with(&self.app, window, &self.monitor, &settings, &buttons);
        let place = |l: &BarLayout, part| {
            let found = l.status.iter().find(|(i, _, _)| *i == part);
            found.map(|(_, _, area)| *area)
        };
        let mark = place(&shown, to);
        if let (Some(old), Some(new)) = (place(layout, from), mark) {
            let by = layout.along(d.at.0 - d.start.0, d.at.1 - d.start.1);
            shown.carry(to, layout.span(&old).0 + by - shown.span(&new).0);
        }
        (shown, mark)
    }

    /// `base` is where everything is, and `layout` where it would be after
    /// dropping what is being dragged.
    fn draw(&self, c: &Canvas, base: &BarLayout, layout: &BarLayout, mark: Option<Rect>) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let hot = |hit: Hit, area: Rect| {
            if self.hover.get() == Some(hit) {
                c.fill(area.inset(px(4)), px(6) as f32, theme.hover);
            }
        };

        // Where something dragged is going to be.
        if let Some(slot) = mark {
            let area = slot.inset(px(4));
            c.fill(area, px(6) as f32, theme.accent.fade(0.18));
            c.outline(area, px(6) as f32, px(2) as f32, theme.accent);
        }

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

        self.draw_apps(c, base, layout);
        for (i, part, area) in &layout.status {
            if *part == Part::Divider {
                let hot = self.hover.get() == Some(Hit::Divider(*i));
                self.draw_divider(c, *area, hot);
            }
        }
        if self.monitor.primary {
            self.draw_tray(c, layout, &hot);
        }
        if layout.clock != Rect::default() {
            hot(Hit::Clock, layout.clock);
            self.draw_clock(c, layout);
        }

        // Show desktop: a thin line, and the whole strip under the mouse.
        let strip = layout.desktop;
        if self.hover.get() == Some(Hit::Desktop) {
            c.fill(strip, 0.0, theme.active);
        }
        let thin = px(1).max(1);
        let line = if layout.vertical {
            Rect {
                left: strip.left + px(16),
                right: strip.right - px(16),
                bottom: strip.top + thin,
                ..strip
            }
        } else {
            Rect {
                top: strip.top + px(12),
                bottom: strip.bottom - px(12),
                right: strip.left + thin,
                ..strip
            }
        };
        c.fill(line, 0.0, theme.muted.fade(0.5));
    }

    /// A thin line across the bar, in the middle of its place.
    fn draw_divider(&self, c: &Canvas, slot: Rect, hot: bool) {
        let theme = self.app.theme.get();
        let thin = self.px(2);
        let line = if self.app.settings.get().bar_edge.is_side() {
            let top = (slot.top + slot.bottom - thin) / 2;
            Rect {
                left: slot.left + self.px(16),
                right: slot.right - self.px(16),
                top,
                bottom: top + thin,
            }
        } else {
            let left = (slot.left + slot.right - thin) / 2;
            Rect {
                left,
                right: left + thin,
                top: slot.top + self.px(12),
                bottom: slot.bottom - self.px(12),
            }
        };
        let colour = theme.muted.fade(if hot { 1.0 } else { 0.5 });
        c.fill(line, thin as f32 / 2.0, colour);
    }

    fn draw_clock(&self, c: &Canvas, layout: &BarLayout) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let (time, date) = &*self.app.clock.borrow();
        let half = (layout.clock.top + layout.clock.bottom) / 2;
        let (align, edge) = if layout.vertical {
            (Align::Centre, 0)
        } else {
            (Align::Right, px(14))
        };
        // Two lines that meet in the middle, whatever the size of the bar.
        let line = |top: i32| Rect {
            top,
            bottom: top + px(18),
            right: layout.clock.right - edge,
            ..layout.clock
        };
        c.text(time, line(half - px(18)), align, Font::Small, theme.text);
        c.text(date, line(half - px(1)), align, Font::Small, theme.muted);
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
        // A line through it, with a gap around the line to keep it readable.
        let crossed = |text: &str, area: Rect| {
            symbol(text, area, theme.muted);
            let line = centred(area, px(14));
            c.diagonal(line, px(4) as f32, theme.background);
            c.diagonal(line, px(3) as f32 / 2.0, theme.text);
        };
        let hidden = |area: Rect| area == Rect::default();
        if !hidden(layout.overflow) {
            hot(Hit::Overflow, layout.overflow);
            symbol(glyph::UP, layout.overflow, theme.muted);
        }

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

        if let Some((Area::Visible, before)) = &*self.app.tray_target.borrow() {
            let at = before
                .as_ref()
                .and_then(|b| icons.iter().position(|i| i.id == *b))
                .unwrap_or(icons.len());
            let line = layout.tray_gap(at, px(3));
            let line = if layout.vertical {
                Rect {
                    left: line.left + px(12),
                    right: line.right - px(12),
                    ..line
                }
            } else {
                Rect {
                    top: line.top + px(8),
                    bottom: line.bottom - px(8),
                    ..line
                }
            };
            c.fill(line, px(1) as f32, theme.accent);
        }

        if let (Some(first), Some(last)) = (layout.batteries.first(), layout.batteries.last()) {
            let all = Rect {
                right: last.right,
                bottom: last.bottom,
                ..*first
            };
            hot(Hit::Battery, all);
            let batteries = self.app.batteries.borrow();
            for (battery, slot) in battery::shown(&batteries).iter().zip(&layout.batteries) {
                self.draw_battery(c, battery, *slot);
            }
        }
        if !hidden(layout.bluetooth) {
            hot(Hit::Bluetooth, layout.bluetooth);
            match &*self.app.bluetooth.borrow() {
                bluetooth::State::Unavailable => {}
                bluetooth::State::Off => crossed(glyph::BLUETOOTH, layout.bluetooth),
                bluetooth::State::On(_) => symbol(glyph::BLUETOOTH, layout.bluetooth, theme.text),
            }
        }
        if !hidden(layout.wifi) {
            hot(Hit::Wifi, layout.wifi);
            match self.link() {
                Link::Ethernet => symbol(glyph::ETHERNET, layout.wifi, theme.text),
                Link::Wifi(_) => symbol(glyph::WIFI, layout.wifi, theme.text),
                Link::Waiting => symbol(glyph::NO_NETWORK, layout.wifi, theme.muted),
                Link::WifiOff => crossed(glyph::WIFI, layout.wifi),
                Link::EthernetOff => crossed(glyph::ETHERNET, layout.wifi),
            }
        }
        if hidden(layout.volume) {
            return;
        }
        hot(Hit::Volume, layout.volume);
        let audio = self.app.audio.borrow();
        let silent = audio.muted || audio.volume.is_none_or(|v| v == 0);
        let speaker = if silent { glyph::MUTE } else { glyph::VOLUME };
        symbol(speaker, layout.volume, theme.text);
    }

    /// What the device is, how full it is as a picture, and the number. A low
    /// one is red with an exclamation mark.
    fn draw_battery(&self, c: &Canvas, battery: &Battery, slot: Rect) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let settings = self.app.settings.get();
        let vertical = settings.bar_edge.is_side();
        let place = |area: Rect, left: i32, width: i32, height: i32| {
            let top = (area.top + area.bottom - px(height)) / 2;
            Rect {
                left: area.left + px(left),
                right: area.left + px(left + width),
                top,
                bottom: top + px(height),
            }
        };
        // On a bar at the side the number is below the rest.
        let row = match vertical {
            true => Rect {
                left: (slot.left + slot.right - px(52)) / 2,
                bottom: slot.top + px(32),
                ..slot
            },
            false => slot,
        };
        let symbol = place(row, 5, 18, 18);
        let kind = kind_glyph(battery.kind);
        c.text(kind, symbol, Align::Centre, Font::Icon, theme.text);

        let low = battery.is_low();
        let colour = if low { theme.danger } else { theme.text };
        let body = place(row, 26, 20, 12);
        c.outline(body, px(3) as f32, px(1).max(1) as f32, colour);
        c.fill(place(row, 47, 2, 4), px(1) as f32, colour);
        let inside = body.inset(px(2));
        let full = inside.width() * i32::from(battery.percent) / 100;
        let level = Rect {
            right: inside.left + full.max(px(1)),
            ..inside
        };
        let filled = if battery.charging {
            theme.accent
        } else {
            colour
        };
        c.fill(level, px(1) as f32, filled);
        if low {
            let left = (body.left + body.right - px(2)) / 2;
            let part = |top: i32, height: i32| Rect {
                left,
                right: left + px(2),
                top: body.top + px(top),
                bottom: body.top + px(top + height),
            };
            c.fill(part(2, 5), 0.0, colour);
            c.fill(part(8, 2), 0.0, colour);
        }

        if !settings.battery_percent {
            return;
        }
        let number = match vertical {
            true => Rect {
                top: slot.top + px(27),
                bottom: slot.top + px(45),
                ..slot
            },
            false => Rect {
                left: slot.left + px(50),
                ..slot
            },
        };
        let text = format!("{}%", battery.percent);
        c.text(&text, number, Align::Centre, Font::Small, colour);
    }

    fn draw_apps(&self, c: &Canvas, base: &BarLayout, layout: &BarLayout) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let drag = self.drag.borrow();
        let groups = self.app.groups.borrow();
        let lifted = drag
            .as_ref()
            .filter(|d| d.moving)
            .and_then(|d| match d.hit {
                Hit::App(from) | Hit::AppDivider(from) => {
                    Some((from, base.app_position(d.at.0, d.at.1), d))
                }
                _ => None,
            });
        // Where a new pin is going to be.
        let mark = |slot: Rect| {
            let area = slot.inset(px(4));
            c.fill(area, px(6) as f32, theme.accent.fade(0.18));
            c.outline(area, px(6) as f32, px(2) as f32, theme.accent);
        };
        for (i, group) in groups.iter().enumerate().take(layout.apps.len()) {
            // The other buttons make room, as they will be after the drop.
            let at = match lifted {
                Some((from, _, _)) if i == from => continue,
                Some((from, to, _)) => {
                    let rest = i - usize::from(i > from);
                    rest + usize::from(rest >= to)
                }
                None => i,
            };
            if let Some(slot) = layout.apps.get(at) {
                let hit = self.hover.get().filter(|_| lifted.is_none());
                if group.is_divider() {
                    self.draw_divider(c, *slot, hit == Some(Hit::AppDivider(i)));
                } else {
                    self.draw_app(c, group, *slot, hit == Some(Hit::App(i)));
                }
            }
        }
        if let Some((from, _, d)) = lifted {
            if let (Some(group), Some(slot)) = (groups.get(from), base.apps.get(from)) {
                let by = layout.along(d.at.0 - d.start.0, d.at.1 - d.start.1);
                let slot = if layout.vertical {
                    Rect {
                        top: slot.top + by,
                        bottom: slot.bottom + by,
                        ..*slot
                    }
                } else {
                    Rect {
                        left: slot.left + by,
                        right: slot.right + by,
                        ..*slot
                    }
                };
                if group.is_divider() {
                    self.draw_divider(c, slot, true);
                } else {
                    self.draw_app(c, group, slot, true);
                }
            }
        }
        if self.pinning.get() {
            let last = *layout.apps.last().unwrap_or(&layout.start);
            mark(if layout.vertical {
                Rect {
                    top: last.bottom,
                    bottom: last.bottom + layout.start.height(),
                    ..last
                }
            } else {
                Rect {
                    left: last.right,
                    right: last.right + layout.start.width(),
                    ..last
                }
            });
        }
    }

    fn draw_app(&self, c: &Canvas, group: &Group<AppWindow>, slot: Rect, hot: bool) {
        let theme = self.app.theme.get();
        let px = |v: i32| self.px(v);
        let active = self.app.active.get();
        let flashing = self.app.flashing.borrow();
        let is_active = active.is_some_and(|w| group.windows.contains(&w));
        let calls = group.windows.iter().any(|w| flashing.contains(&w.key()));
        let body = slot.inset(px(4));
        let radius = px(6) as f32;
        if calls {
            c.fill(body, radius, theme.accent.fade(0.35));
        } else if is_active {
            c.fill(body, radius, theme.active);
        } else if hot {
            c.fill(body, radius, theme.hover);
        }
        let icon = centred(slot, px(24).min(slot.width()).min(slot.height()));
        match self.app.icon(&group.key, group.windows.first().copied()) {
            Some(image) => c.image(&image, icon, 1.0),
            None => {
                let name = self.app.app(&group.key).name;
                let first: String = name.chars().take(1).collect();
                c.fill(icon, px(4) as f32, theme.field);
                c.text(&first, icon, Align::Centre, Font::Strong, theme.text);
            }
        }
        // Wide for the active app, a pair of dots for several windows. They
        // sit on the side of the button nearest to the edge of the screen.
        let (x, y) = ((slot.left + slot.right) / 2, (slot.top + slot.bottom) / 2);
        let mark = |from: i32, to: i32, colour| {
            let (near, far) = (px(2), px(5));
            let along = |middle: i32| (middle + px(from), middle + px(to));
            let ((left, right), (top, bottom)) = match self.app.settings.get().bar_edge {
                Edge::Bottom => (along(x), (slot.bottom - far, slot.bottom - near)),
                Edge::Top => (along(x), (slot.top + near, slot.top + far)),
                Edge::Left => ((slot.left + near, slot.left + far), along(y)),
                Edge::Right => ((slot.right - far, slot.right - near), along(y)),
            };
            let area = Rect {
                left,
                top,
                right,
                bottom,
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

    fn click(&self, window: &Window, hit: Hit) {
        self.hide_preview();
        self.stop_tip(window);
        let layout = self.layout(window);
        let open = |content, area| {
            // Win+N also works while the clock is hidden.
            let area = match area == Rect::default() {
                true => layout.desktop,
                false => area,
            };
            if let Some(flyout) = self.app.flyout.get() {
                flyout.toggle(content, window.rect_to_screen(area), self.monitor);
            }
        };
        match hit {
            Hit::Start => window::broadcast(window::registered_message(OPEN_START_MESSAGE)),
            Hit::App(i) => self.click_app(window, i),
            Hit::AppDivider(_) | Hit::Divider(_) => {}
            Hit::Tray(i) => self.click_tray(i, Click::Left),
            Hit::Overflow => open(Content::Overflow, layout.overflow),
            Hit::Battery => {
                self.app.battery(crate_win::battery::Command::Refresh);
                let area = layout.batteries.first().copied();
                open(Content::Battery, area.unwrap_or_default());
            }
            Hit::Bluetooth => {
                self.app.bluetooth(bluetooth::Command::Refresh);
                open(Content::Bluetooth, layout.bluetooth);
            }
            Hit::Wifi => {
                self.app.wifi(wlan::Command::Scan);
                self.app.flight(flight::Command::Refresh);
                open(Content::Wifi, layout.wifi);
            }
            Hit::Volume => open(Content::Volume, layout.volume),
            Hit::Desktop => shell::ask_for_desktop(),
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
            [only] => only.toggle(shell::foreground() == Some(only)),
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
                preview.show(&group.windows, window.rect_to_screen(slot), self.monitor);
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
        enum Choice {
            Open(String),
            Files,
            Settings,
            Leave,
            SignOut,
        }
        let open = |text: &str, glyph, target: &str| {
            Item::new(text, Choice::Open(target.to_string())).glyph(glyph)
        };
        let rows = vec![
            Item::new("Files", Choice::Files)
                .glyph(glyph::FOLDER)
                .keys("Win+E")
                .into(),
            open("Terminal", glyph::TERMINAL, "wt.exe").into(),
            open("Task Manager", glyph::TASKS, "taskmgr.exe").into(),
            Entry::Line,
            open("Windows settings", glyph::SYSTEM, "ms-settings:").into(),
            Item::new("Crate settings", Choice::Settings)
                .glyph(glyph::SETTINGS)
                .into(),
            Entry::Line,
            Item::new(end, Choice::Leave).glyph(glyph::UNDO).into(),
            Item::new("Sign out", Choice::SignOut)
                .glyph(glyph::SIGN_OUT)
                .into(),
        ];
        match self.app.menu(window, rows) {
            // Opening things can block on disk and COM, so never do it here.
            Some(Choice::Open(target)) => detached(move || shell::open(&target)),
            Some(Choice::Files) => detached(|| process::open_files(&[])),
            Some(Choice::Settings) => detached(|| process::open_settings("home")),
            Some(Choice::Leave) => {
                // Without a watchdog there is nobody to tell, so just leave.
                if !Event::signal_existing(STOP_EVENT) {
                    window::quit();
                }
            }
            Some(Choice::SignOut) => {
                if let Err(e) = power::sign_out() {
                    self.app.log(&format!("sign out failed: {e}"));
                }
            }
            None => {}
        }
    }

    /// The menu for an app button: recent files, then what to do with the app.
    fn app_menu(&self, window: &Window, i: usize) {
        enum Choice {
            File(String),
            New,
            Pin,
            Divide,
            EndTask,
            Close,
        }
        let Some(group) = self.app.groups.borrow().get(i).cloned() else {
            return;
        };
        // Moving the mouse over the open menu must not bring the preview back.
        window.stop_timer(TIMER_PREVIEW);
        self.hide_preview();
        let mut rows: Vec<Entry<Choice>> = Vec::new();
        for file in self.app.recent_files(&group.key) {
            let title = file.rsplit('\\').next().unwrap_or(&file).to_string();
            let item = Item::new(title, Choice::File(file)).glyph(glyph::FILE);
            rows.push(item.into());
        }
        if !rows.is_empty() {
            rows.insert(0, Entry::Heading("Recent".into()));
            rows.push(Entry::Line);
        }
        let name = self.app.app(&group.key).name;
        let icon = self.app.icon(&group.key, group.windows.first().copied());
        rows.push(Item::new(name, Choice::New).icon(icon).into());
        let (pin, symbol) = if group.pinned {
            ("Unpin from taskbar", glyph::UNPIN)
        } else {
            ("Pin to taskbar", glyph::PIN)
        };
        rows.push(Item::new(pin, Choice::Pin).glyph(symbol).into());
        let divide = Item::new("Add divider before", Choice::Divide);
        rows.push(divide.glyph(glyph::ADD).into());
        if !group.windows.is_empty() {
            let close = match group.windows.len() {
                1 => "Close window",
                _ => "Close all windows",
            };
            let end = Item::new("End task", Choice::EndTask);
            rows.push(Entry::Line);
            rows.push(end.glyph(glyph::TASKS).danger().into());
            rows.push(Item::new(close, Choice::Close).glyph(glyph::CLOSE).into());
        }
        match self.app.menu(window, rows) {
            Some(Choice::File(file)) => self.app.launch(&group.key, vec![file]),
            Some(Choice::New) => self.app.launch(&group.key, Vec::new()),
            Some(Choice::Pin) => self.app.set_pinned(&group.key, !group.pinned),
            Some(Choice::Divide) => self.app.divide(i),
            Some(Choice::EndTask) => self.app.end_task(&group),
            Some(Choice::Close) => group.windows.iter().for_each(|w| w.close()),
            None => {}
        }
    }

    /// The menu for everything on the bar that is not an app or a tray icon.
    fn bar_menu(&self, window: &Window, hit: Option<Hit>) {
        enum Choice {
            Open(&'static str),
            Settings(&'static str),
            DoNotDisturb,
            Bluetooth(bool),
            BatteryPercent,
            /// Take away a divider between apps.
            JoinApps(String),
            /// Change the part with this place in the group with the clock.
            Join(usize),
            Divide(usize),
            Hide(usize),
        }
        self.hide_preview();
        let part = hit.and_then(|hit| self.layout(window).status_part(hit));
        let join = |choice| -> Entry<Choice> {
            let item = Item::new("Remove divider", choice);
            item.glyph(glyph::DELETE).into()
        };
        let open = |text: &str, glyph, target| -> Entry<Choice> {
            Item::new(text, Choice::Open(target)).glyph(glyph).into()
        };
        let settings = |text: &str, page| -> Entry<Choice> {
            Item::new(text, Choice::Settings(page))
                .glyph(glyph::SETTINGS)
                .into()
        };
        let mut rows = match hit {
            Some(Hit::Divider(i)) => vec![join(Choice::Join(i))],
            Some(Hit::AppDivider(i)) => {
                let groups = self.app.groups.borrow();
                let key = groups.get(i).map(|g| g.key.clone());
                vec![join(Choice::JoinApps(key.unwrap_or_default()))]
            }
            Some(Hit::Clock) => {
                let quiet = self.app.notifications.borrow().do_not_disturb;
                vec![
                    Item::new("Do not disturb", Choice::DoNotDisturb)
                        .glyph(glyph::BELL)
                        .tick(quiet)
                        .into(),
                    open(
                        "Adjust date and time",
                        glyph::CLOCK,
                        "ms-settings:dateandtime",
                    ),
                    Entry::Line,
                    settings("Crate settings", "home"),
                ]
            }
            Some(Hit::Battery) => {
                let on = self.app.settings.get().battery_percent;
                let percent = Item::new("Show percentage", Choice::BatteryPercent);
                vec![
                    percent.glyph(glyph::BATTERY).tick(on).into(),
                    open(
                        "Bluetooth settings",
                        glyph::SETTINGS,
                        "ms-settings:bluetooth",
                    ),
                ]
            }
            Some(Hit::Bluetooth) => {
                let on = matches!(*self.app.bluetooth.borrow(), bluetooth::State::On(_));
                let text = if on {
                    "Turn Bluetooth off"
                } else {
                    "Turn Bluetooth on"
                };
                vec![
                    Item::new(text, Choice::Bluetooth(!on))
                        .glyph(glyph::BLUETOOTH)
                        .into(),
                    open(
                        "Bluetooth settings",
                        glyph::SETTINGS,
                        "ms-settings:bluetooth",
                    ),
                ]
            }
            Some(Hit::Wifi) => vec![open("Network settings", glyph::WIFI, "ms-settings:network")],
            Some(Hit::Volume) => {
                vec![open("Sound settings", glyph::VOLUME, "ms-settings:sound")]
            }
            _ => vec![
                open("Task Manager", glyph::TASKS, "taskmgr.exe"),
                Entry::Line,
                settings("Taskbar settings", "taskbar"),
            ],
        };
        if let Some(i) = part.filter(|_| !matches!(hit, Some(Hit::Divider(_)))) {
            let status = self.app.settings.get().bar_status;
            let divide = Item::new("Add divider before", Choice::Divide(i));
            let hide = Item::new("Hide from taskbar", Choice::Hide(i));
            rows.push(Entry::Line);
            rows.push(divide.glyph(glyph::ADD).enabled(status.can_divide()).into());
            rows.push(hide.glyph(glyph::CLOSE).into());
            rows.push(settings("Arrange these items", "taskbar-items"));
        }
        match self.app.menu(window, rows) {
            Some(Choice::Open(target)) => detached(move || shell::open(target)),
            Some(Choice::Settings(page)) => detached(move || process::open_settings(page)),
            Some(Choice::DoNotDisturb) => self.app.toggle_do_not_disturb(),
            Some(Choice::JoinApps(key)) => self.app.set_pinned(&key, false),
            Some(Choice::Join(i)) => self.app.change_status(|s| s.joined(i)),
            Some(Choice::Divide(i)) => self.app.change_status(|s| s.divided(i)),
            Some(Choice::Hide(i)) => self.app.change_status(|s| s.toggled(i)),
            Some(Choice::BatteryPercent) => {
                let change = |s: &mut Settings| s.battery_percent = !s.battery_percent;
                self.app.change_settings(change);
            }
            Some(Choice::Bluetooth(on)) => self.app.bluetooth(bluetooth::Command::Turn(on)),
            None => {}
        }
    }

    /// Take the tip away, and tell the tray icon that had it.
    fn stop_tip(&self, window: &Window) {
        window.stop_timer(TIMER_TIP);
        self.app.hide_tip();
        if let Some(icon) = self.resting.take() {
            self.app.hover_tray(&icon, false);
        }
    }

    /// The mouse has rested on something for a moment.
    fn show_tip(&self, window: &Window) {
        let layout = self.layout(window);
        let (text, area) = match self.hover.get() {
            Some(Hit::Tray(i)) => {
                let icons = self.app.tray_icons(Area::Visible);
                if let (Some(icon), Some(slot)) = (icons.get(i), layout.tray.get(i)) {
                    self.resting.replace(Some(icon.icon.clone()));
                    let anchor = window.rect_to_screen(*slot);
                    self.app.rest_on_tray(&icon.icon, anchor, self.monitor);
                }
                return;
            }
            // Apps with windows show those instead.
            Some(Hit::App(i)) => {
                let groups = self.app.groups.borrow();
                let group = groups.get(i).filter(|g| g.windows.is_empty());
                match (group, layout.apps.get(i)) {
                    (Some(group), Some(slot)) => (self.app.app(&group.key).name, *slot),
                    _ => return,
                }
            }
            Some(Hit::Battery) => {
                let batteries = self.app.batteries.borrow();
                let one = |b: &Battery| format!("{}: {}", b.name, b.detail());
                let all: Vec<_> = batteries.iter().map(one).collect();
                let area = layout.batteries.first().copied();
                (all.join("\n"), area.unwrap_or_default())
            }
            Some(Hit::Bluetooth) => {
                let text = match &*self.app.bluetooth.borrow() {
                    bluetooth::State::On(all) => {
                        let connected = all.iter().filter(|d| d.connected);
                        let names: Vec<_> = connected.map(|d| d.name.as_str()).collect();
                        match names.is_empty() {
                            true => "Bluetooth: nothing connected".into(),
                            false => format!("Bluetooth: {}", names.join(", ")),
                        }
                    }
                    _ => "Bluetooth is off".into(),
                };
                (text, layout.bluetooth)
            }
            Some(Hit::Wifi) => (self.link().tip(), layout.wifi),
            Some(Hit::Volume) => {
                let audio = self.app.audio.borrow();
                let text = match audio.volume {
                    None => "No sound output".into(),
                    Some(_) if audio.muted => "Muted".into(),
                    Some(level) => format!("Volume: {level}%"),
                };
                (text, layout.volume)
            }
            Some(Hit::Desktop) => ("Show desktop".into(), layout.desktop),
            Some(Hit::Overflow) => ("Hidden icons".into(), layout.overflow),
            _ => return,
        };
        self.app
            .tip(&text, window.rect_to_screen(area), self.monitor);
    }

    fn hovered(&self, window: &Window, hit: Option<Hit>) {
        if self.hover.replace(hit) == hit {
            return;
        }
        window.redraw();
        self.stop_tip(window);
        if hit.is_some() {
            window.start_timer(TIMER_TIP, TIP_MS, 0);
        }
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
            (started, matches!(d.hit, Hit::Tray(_)).then_some(d.hit))
        };
        if started {
            window.stop_timer(TIMER_PREVIEW);
            self.hide_preview();
            self.stop_tip(window);
            if let Some(Hit::Tray(i)) = tray {
                // Somewhere to drop icons that should be hidden.
                let layout = self.layout(window);
                let area = match layout.tray.get(i) {
                    Some(icon) if layout.overflow == Rect::default() => *icon,
                    _ => layout.overflow,
                };
                let area = window.rect_to_screen(area);
                if let Some(flyout) = self.app.flyout.get() {
                    flyout.show_for_drag(area, self.monitor);
                }
            }
        }
        let moving = self.drag.borrow().as_ref().is_some_and(|d| d.moving);
        if let Some(Hit::Tray(i)) = tray.filter(|_| moving) {
            if let Some(icon) = self.app.tray_icons(Area::Visible).get(i) {
                self.app
                    .drag_tray(icon, window.to_screen(x, y), self.monitor.dpi);
            }
        }
        window.redraw();
    }

    fn finish_drag(&self, window: &Window, x: i32, y: i32) {
        let Some(drag) = self.drag.take() else { return };
        window.release_mouse();
        if !drag.moving {
            self.click(window, drag.hit);
            // The Start button closes it by itself.
            if drag.hit != Hit::Start {
                close_start();
            }
            return;
        }
        close_start();
        let layout = self.layout(window);
        if let (Some(from), Some(to)) = (layout.status_part(drag.hit), layout.status_position(x, y))
        {
            self.app.change_status(|s| s.moved(from, to));
        }
        match drag.hit {
            Hit::App(from) | Hit::AppDivider(from) => {
                self.app.reorder(from, layout.app_position(x, y));
            }
            Hit::Tray(from) => {
                let icons = self.app.tray_icons(Area::Visible);
                let target = self.app.stop_tray_drag();
                if let (Some(icon), Some((area, before))) = (icons.get(from), target) {
                    self.app.place_tray_icon(&icon.id, area, before.as_deref());
                }
            }
            _ => {}
        }
        window.redraw();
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
            None => close_start(),
        }
    }
}

/// Close Start after a click. Do it last: once Start has gone, Windows brings
/// the window before it forward, and a click on its button would minimise it.
fn close_start() {
    window::broadcast(window::registered_message(CLOSE_START_MESSAGE));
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
                    self.app.stop_tray_drag();
                    window.redraw();
                }
            }
            Message::MiddleUp { x, y } => {
                close_start();
                if let Some(Hit::App(i)) = self.layout(window).hit(x, y) {
                    let key = self.app.groups.borrow().get(i).map(|g| g.key.clone());
                    if let Some(key) = key {
                        self.app.launch(&key, Vec::new());
                    }
                }
            }
            Message::RightUp { x, y } => {
                close_start();
                match self.layout(window).hit(x, y) {
                    Some(Hit::Start) => self.start_menu(window),
                    Some(Hit::App(i)) => self.app_menu(window, i),
                    Some(Hit::Tray(i)) => {
                        self.stop_tip(window);
                        self.click_tray(i, Click::Right);
                    }
                    hit => self.bar_menu(window, hit),
                }
            }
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
            Message::Timer(TIMER_TIP) => {
                window.stop_timer(TIMER_TIP);
                self.show_tip(window);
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
            Message::Hotkey(HOTKEY_NOTIFICATIONS) => self.click(window, Hit::Clock),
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
        let pinning = hit.is_none() && files.iter().any(|f| is_program(f));
        if self.bar.pinning.replace(pinning) != pinning {
            self.window.redraw();
        }
        if self.bar.hover.replace(hit) != hit {
            self.window.redraw();
            self.window.stop_timer(TIMER_SPRING);
            if let Some(Hit::App(_)) = hit {
                self.window.start_timer(TIMER_SPRING, SPRING_MS, 0);
            }
        }
        match hit {
            Some(Hit::App(_)) => Effect::Open,
            None if pinning => Effect::Open,
            _ => Effect::None,
        }
    }

    fn left(&self) {
        self.window.stop_timer(TIMER_SPRING);
        self.bar.hover.set(None);
        self.bar.pinning.set(false);
        self.window.redraw();
    }

    fn dropped(&self, x: i32, y: i32, files: Vec<String>, _: Effect) {
        let app = &self.bar.app;
        self.bar.pinning.set(false);
        self.window.redraw();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate_common::wifi::Network;

    #[test]
    fn the_network_button_tells_off_from_not_connected() {
        use ethernet::State::{Connected, NoAdapter, Unplugged};
        let network = |connected| Network {
            ssid: b"Home".to_vec(),
            profile: None,
            signal: 80,
            secured: true,
            password_kind: None,
            connected,
        };
        let joined = wlan::State::Networks(vec![network(false), network(true)]);
        let apart = wlan::State::Networks(vec![network(false)]);

        assert_eq!(Link::of(Connected, &joined), Link::Ethernet);
        assert_eq!(Link::of(Connected, &wlan::State::Off), Link::Ethernet);
        assert_eq!(Link::of(Unplugged, &joined), Link::Wifi("Home".into()));
        assert_eq!(Link::of(Unplugged, &apart), Link::Waiting);
        assert_eq!(Link::of(Unplugged, &wlan::State::Off), Link::WifiOff);
        let none = wlan::State::NoAdapter;
        assert_eq!(Link::of(Unplugged, &none), Link::EthernetOff);
        assert_eq!(Link::of(NoAdapter, &none), Link::WifiOff);
    }
}
