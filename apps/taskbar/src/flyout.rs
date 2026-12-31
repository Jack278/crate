//! The panel above the bar: volume, Wi-Fi, hidden icons, and notifications with
//! the clock and calendar below them.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use crate_common::battery::Battery;
use crate_common::edit::TextField;
use crate_common::layout::{popup_rect, scale, Rect};
use crate_common::settings::Edge;
use crate_common::tray::{Area, Click};
use crate_common::wifi::{password_ok, Network};
use crate_ui::{self as ui, Element, Stack, Widget, PAD};
use crate_win::audio;
use crate_win::draw::{glyph, Font, Painter};
use crate_win::monitor::Monitor;
use crate_win::text::local_clock;
use crate_win::window::{self, Handler, Key, Kind, Message, OwnedWindow, Window};
use crate_win::{bluetooth, clipboard, ethernet, flight, process, shell, wlan, Result};

use crate::app::App;
use crate::bar::{kind_glyph, DRAG_DISTANCE, TIP_MS};
use crate::calendars;
use crate::planner::{self, Planner};
use crate::worker::detached;

const TIMER_TIP: usize = 1;
const TIMER_MENU: usize = 2;
const TIMER_CLOCK: usize = 3;
const MENU_LOOK_MS: u32 = 100;
/// How long a program may take to show the menu of its icon.
const MENU_PATIENCE: Duration = Duration::from_millis(700);
const GAP: i32 = 8;
/// Between the rows of a list, so that two marked ones do not run together.
const ROW_GAP: i32 = 4;
/// The notifications scroll by themselves if at least this much of them fits
/// above the calendar.
const LIST_MIN: i32 = 140;
const ICON_COLUMNS: usize = 5;
const ICON_CELL: i32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Overflow,
    Volume,
    Wifi,
    Bluetooth,
    Battery,
    Notifications,
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    /// The value comes from where the mouse is.
    Volume,
    ToggleMute,
    UseDevice(String),
    ChooseNetwork(Network),
    Join,
    Disconnect,
    Bluetooth(bool),
    Flight(bool),
    OpenPage(&'static str),
    ClearAll,
    ToggleDoNotDisturb,
    Dismiss(u64),
    DismissApp(String),
    TrayIcon(usize),
    Planner(planner::Action),
}

struct Drag {
    icon: usize,
    start: (i32, i32),
    moving: bool,
}

pub struct Flyout {
    app: Weak<App>,
    window: OnceCell<OwnedWindow>,
    painter: Painter,
    content: Cell<Option<Content>>,
    elements: RefCell<Vec<Element<Action>>>,
    hover: Cell<Option<usize>>,
    /// Where the button is that opened it, on the screen.
    anchor: Cell<Rect>,
    monitor: Cell<Option<Monitor>>,
    scroll: Cell<i32>,
    /// The slider follows the mouse while this is set.
    sliding: Cell<Option<Rect>>,
    /// The network whose password is being typed.
    joining: RefCell<Option<Network>>,
    password: RefCell<TextField>,
    drag: RefCell<Option<Drag>>,
    /// Only open while an icon is dragged from the bar.
    for_drag: Cell<bool>,
    /// What was open when the panel last lost the focus, and when. Clicking
    /// the same button again should close it, not open it once more.
    closed: Cell<Option<(Content, Instant)>>,
    /// The owner of the hidden icon that was right-clicked, and when. The
    /// panel stays while that menu is open, although it lost the focus.
    menu_of: Cell<Option<(u32, Instant)>>,
    planner: RefCell<Planner>,
    /// The first element that does not scroll, and how far down it and those
    /// after it begin.
    pinned: Cell<Option<(usize, i32)>>,
}

impl Flyout {
    pub fn new(app: &Rc<App>) -> Result<Rc<Self>> {
        let flyout = Rc::new(Self {
            app: Rc::downgrade(app),
            window: OnceCell::new(),
            painter: Painter::default(),
            content: Cell::new(None),
            elements: RefCell::default(),
            hover: Cell::new(None),
            anchor: Cell::default(),
            monitor: Cell::new(None),
            scroll: Cell::new(0),
            sliding: Cell::new(None),
            joining: RefCell::default(),
            password: RefCell::default(),
            drag: RefCell::default(),
            for_drag: Cell::new(false),
            closed: Cell::new(None),
            menu_of: Cell::new(None),
            planner: RefCell::default(),
            pinned: Cell::new(None),
        });
        let window = window::create(
            "Crate.Flyout",
            Kind::Panel,
            Rect::default(),
            app.factory.composited(),
            Rc::new(FlyoutHandler(Rc::downgrade(&flyout))),
        )?;
        let _ = flyout.window.set(window);
        Ok(flyout)
    }

    pub fn toggle(&self, content: Content, anchor: Rect, monitor: Monitor) {
        let just_closed = self
            .closed
            .take()
            .is_some_and(|(c, at)| c == content && at.elapsed().as_millis() < 300);
        if just_closed || self.content.get() == Some(content) {
            return self.close();
        }
        self.open(content, anchor, monitor);
        if let Some(window) = self.window.get() {
            window.focus();
        }
    }

    /// Show the hidden icons while one is being dragged, without taking the
    /// focus, because that would end the drag.
    pub fn show_for_drag(&self, anchor: Rect, monitor: Monitor) {
        self.open(Content::Overflow, anchor, monitor);
        self.for_drag.set(true);
    }

    pub fn drag_ended(&self) {
        if self.for_drag.get() {
            self.close();
        }
    }

    fn open(&self, content: Content, anchor: Rect, monitor: Monitor) {
        self.content.set(Some(content));
        self.anchor.set(anchor);
        self.monitor.set(Some(monitor));
        self.scroll.set(0);
        self.hover.set(None);
        self.joining.take();
        self.password.take();
        if self.shows_calendar() {
            if let Some(app) = self.app.upgrade() {
                let mut planner = self.planner.borrow_mut();
                *planner = Planner::default();
                planner.load(&app.calendars.borrow());
                app.calendar(calendars::Command::Opened);
            }
            self.tick();
        }
        self.update();
    }

    fn shows_calendar(&self) -> bool {
        let on = |app: Rc<App>| app.settings.get().calendar;
        self.content.get() == Some(Content::Notifications) && self.app.upgrade().is_some_and(on)
    }

    /// Wake up when the next second starts. Only while the clock is on show.
    fn tick(&self) {
        if let Some(window) = self.window.get() {
            let wait = 1_000 - u32::from(local_clock().millisecond.min(999));
            window.start_timer(TIMER_CLOCK, wait, 0);
        }
    }

    fn close(&self) {
        self.content.set(None);
        self.for_drag.set(false);
        self.forget_menu();
        self.stop_tip();
        self.joining.take();
        // Do not keep a typed password in memory longer than needed.
        self.password.take();
        self.sliding.set(None);
        self.drag.take();
        if let Some(window) = self.window.get() {
            window.stop_timer(TIMER_CLOCK);
            window.hide();
        }
        self.painter.release();
    }

    fn forget_menu(&self) {
        self.menu_of.set(None);
        if let Some(window) = self.window.get() {
            window.stop_timer(TIMER_MENU);
        }
    }

    /// Close because the user went somewhere else.
    fn left(&self) {
        if let Some(content) = self.content.get() {
            self.closed.set(Some((content, Instant::now())));
            self.close();
        }
    }

    /// Close together with the menu of a hidden icon.
    fn look_after_menu(&self, window: &Window) {
        let Some((owner, since)) = self.menu_of.get() else {
            return window.stop_timer(TIMER_MENU);
        };
        if since.elapsed() < MENU_PATIENCE || shell::tray_menu_is_open(owner) {
            return;
        }
        if window.is_foreground() {
            self.forget_menu();
        } else {
            self.left();
        }
    }

    pub fn redraw(&self) {
        if let Some(window) = self.window.get().filter(|_| self.content.get().is_some()) {
            window.redraw();
        }
    }

    fn stop_tip(&self) {
        if let Some(window) = self.window.get() {
            window.stop_timer(TIMER_TIP);
        }
        if let Some(app) = self.app.upgrade() {
            app.hide_tip();
        }
    }

    /// The mouse has rested on a hidden icon for a moment.
    fn show_tip(&self, window: &Window, app: &App) {
        let Some(m) = self.monitor.get() else { return };
        let elements = self.elements.borrow();
        let Some(e) = self.hover.get().and_then(|i| elements.get(i)) else {
            return;
        };
        if let Some(Action::TrayIcon(i)) = e.action {
            if let Some(icon) = app.tray_icons(Area::Overflow).get(i) {
                app.rest_on_tray(&icon.icon, window.rect_to_screen(e.area), m);
            }
        }
    }

    /// Something changed. Only matters if that is what is showing.
    pub fn refresh(&self, content: Content) {
        if self.content.get() == Some(content) {
            self.update();
        }
    }

    /// There are new events.
    pub fn calendars_changed(&self) {
        if let Some(app) = self.app.upgrade() {
            self.planner.borrow_mut().load(&app.calendars.borrow());
        }
        self.refresh(Content::Notifications);
    }

    /// What is under the mouse. Notifications that have scrolled away behind
    /// the calendar do not count.
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        let elements = self.elements.borrow();
        match self.pinned.get() {
            Some((first, top)) if y >= top => ui::hit(&elements[first..], x, y).map(|i| i + first),
            Some((first, _)) => ui::hit(&elements[..first], x, y),
            None => ui::hit(&elements, x, y),
        }
    }

    /// Work out the elements again and fit the window to them.
    fn update(&self) {
        let (Some(app), Some(window), Some(content), Some(m)) = (
            self.app.upgrade(),
            self.window.get(),
            self.content.get(),
            self.monitor.get(),
        ) else {
            return;
        };
        let mut stack = match content {
            Content::Overflow => overflow(&app, m.dpi),
            Content::Volume => volume(&app.audio.borrow(), m.dpi),
            Content::Wifi => wifi(
                &app.wifi.borrow(),
                app.ethernet.get(),
                app.flight.get(),
                self.joining.borrow().as_ref(),
                &self.password.borrow(),
                m.dpi,
            ),
            Content::Bluetooth => bluetooth(&app.bluetooth.borrow(), m.dpi),
            Content::Battery => batteries(&app.batteries.borrow(), m.dpi),
            Content::Notifications => notifications(&app, m.dpi),
        };
        let px = |v| scale(v, m.dpi);
        let (width, mut full) = stack.size();
        let list = (stack.elements.len(), full);
        let calendar = self.shows_calendar();
        if calendar {
            let planner = self.planner.borrow();
            let below = planner.build(&app.calendars.borrow(), &app.theme.get(), m.dpi);
            full += below.size().1;
            stack
                .elements
                .extend(below.elements.into_iter().map(|e| Element {
                    area: Rect {
                        top: e.area.top + list.1,
                        bottom: e.area.bottom + list.1,
                        ..e.area
                    },
                    widget: e.widget,
                    action: e.action.map(Action::Planner),
                }));
        }
        let anchor = self.anchor.get();
        let edge = app.settings.get().bar_edge;
        let room = match edge {
            Edge::Bottom => anchor.top - m.area.top,
            Edge::Top => m.area.bottom - anchor.bottom,
            Edge::Left | Edge::Right => m.area.height(),
        };
        let height = full.min(room - px(2 * GAP));
        let scroll = self.scroll.get().clamp(0, full - height);
        self.scroll.set(scroll);
        // How much of the notifications is in sight if the calendar stays put.
        let seen = height - (full - list.1);
        let pinned = calendar && seen >= list.1.min(px(LIST_MIN));
        self.pinned.set(pinned.then_some((list.0, seen)));
        for (i, e) in stack.elements.iter_mut().enumerate() {
            let by = match pinned && i >= list.0 {
                true => full - height,
                false => scroll,
            };
            e.area.top -= by;
            e.area.bottom -= by;
        }
        self.elements.replace(stack.elements);

        window.show_at(popup_rect(anchor, (width, height), m.area, edge, px(GAP)));
    }

    /// Whether a point on the screen is over the hidden icons, and if so which
    /// icon something dropped there should go in front of.
    pub fn overflow_position(&self, sx: i32, sy: i32) -> Option<Option<String>> {
        let window = self.window.get()?;
        if self.content.get() != Some(Content::Overflow) || !window.area().contains(sx, sy) {
            return None;
        }
        let (x, y) = window.to_client(sx, sy);
        let icons = self.app.upgrade()?.tray_icons(Area::Overflow);
        let before = self.elements.borrow().iter().find_map(|e| match e.action {
            Some(Action::TrayIcon(i))
                if e.area.bottom > y && (e.area.left + e.area.right) / 2 > x =>
            {
                icons.get(i).map(|i| i.id.clone())
            }
            _ => None,
        });
        Some(before)
    }

    fn act(&self, app: &App, action: Action) {
        match action {
            Action::Volume | Action::TrayIcon(_) => {}
            Action::ToggleMute => app.audio(audio::Command::ToggleMute),
            Action::UseDevice(id) => app.audio(audio::Command::Use(id)),
            Action::ChooseNetwork(n) if n.connected => {}
            Action::ChooseNetwork(n) if n.profile.is_some() || !n.secured => {
                app.wifi(wlan::Command::Connect(n, None));
            }
            Action::ChooseNetwork(n) if n.password_kind.is_some() => {
                self.joining.replace(Some(n));
                self.password.take();
                self.scroll.set(0);
                self.update();
            }
            // Work and school sign-ins need more than a password.
            Action::ChooseNetwork(_) => self.open_page("ms-settings:network-wifi"),
            Action::Join => {
                let password = self.password.borrow().text();
                if password_ok(&password) {
                    if let Some(network) = self.joining.take() {
                        app.wifi(wlan::Command::Connect(network, Some(password)));
                    }
                    self.password.take();
                    self.update();
                }
            }
            Action::Disconnect => app.wifi(wlan::Command::Disconnect),
            Action::Bluetooth(on) => app.bluetooth(bluetooth::Command::Turn(on)),
            Action::Flight(on) => app.flight(flight::Command::Turn(on)),
            Action::OpenPage(page) => self.open_page(page),
            Action::ClearAll => {
                app.notifications.borrow_mut().clear();
                app.notifications_changed();
            }
            Action::ToggleDoNotDisturb => app.toggle_do_not_disturb(),
            Action::Dismiss(id) => {
                app.notifications.borrow_mut().dismiss(id);
                app.notifications_changed();
            }
            Action::Planner(action) => self.plan(app, action),
            Action::DismissApp(name) => {
                app.notifications.borrow_mut().dismiss_app(&name);
                app.notifications_changed();
            }
        }
    }

    fn plan(&self, app: &App, action: planner::Action) {
        use planner::Action as Plan;
        {
            let feeds = app.calendars.borrow();
            let mut planner = self.planner.borrow_mut();
            match action {
                Plan::Day(day) => planner.select(day, &feeds),
                Plan::Step(by) => planner.step(by, &feeds),
                Plan::Today => planner.today(&feeds),
                Plan::AllEvents => planner.show_all(),
                Plan::Settings => {
                    self.close();
                    return detached(|| process::open_settings("calendar"));
                }
            }
        }
        // Something else may be under the mouse now.
        self.hover.set(None);
        self.update();
    }

    fn planner_key(&self, app: &App, key: Key) -> bool {
        use planner::Action as Plan;
        let days = |by| {
            let mut planner = self.planner.borrow_mut();
            planner.move_days(by, &app.calendars.borrow());
        };
        match key {
            Key::Left => days(-1),
            Key::Right => days(1),
            Key::Up => days(-7),
            Key::Down => days(7),
            Key::PageUp => self.plan(app, Plan::Step(-1)),
            Key::PageDown => self.plan(app, Plan::Step(1)),
            Key::Home => self.plan(app, Plan::Today),
            _ => return false,
        }
        self.update();
        true
    }

    fn open_page(&self, page: &'static str) {
        self.close();
        detached(move || shell::open(page));
    }

    fn paint(&self, window: &Window, app: &App) {
        let Some(m) = self.monitor.get() else { return };
        let theme = app.theme.get();
        let elements = self.elements.borrow();
        let result = self
            .painter
            .paint(&app.factory, window, m.dpi, theme.panel, |c| {
                let hover = self.hover.get();
                match self.pinned.get() {
                    Some((first, top)) => {
                        let (width, height) = window.client_size();
                        let area = |top, bottom| Rect {
                            left: 0,
                            right: width,
                            top,
                            bottom,
                        };
                        let (list, below) = elements.split_at(first);
                        c.clip(area(0, top), || ui::draw(c, &theme, m.dpi, list, hover));
                        let hover = hover.and_then(|i| i.checked_sub(first));
                        c.clip(area(top, height), || {
                            ui::draw(c, &theme, m.dpi, below, hover);
                        });
                    }
                    None => ui::draw(c, &theme, m.dpi, &elements, hover),
                }
                let target = app.tray_target.borrow();
                if let Some((Area::Overflow, before)) = &*target {
                    let mark = drop_mark(app, &elements, before.as_deref(), m.dpi);
                    c.fill(mark, scale(1, m.dpi) as f32, theme.accent);
                }
            });
        if let Err(e) = result {
            app.log(&format!("flyout frame failed: {e}"));
        }
    }

    fn slide(&self, app: &App, track: Rect, x: i32) {
        let value = ui::slider_value(track, x);
        if app.audio.borrow().volume != Some(value) {
            app.audio(audio::Command::Set(value));
        }
    }

    fn mouse_down(&self, window: &Window, app: &App, x: i32, y: i32) {
        // Back in the panel, so whatever menu there was has closed.
        self.forget_menu();
        let elements = self.elements.borrow();
        let Some(e) = self.hit(x, y).map(|i| &elements[i]) else {
            return;
        };
        match e.action {
            Some(Action::Volume) => {
                self.sliding.set(Some(e.area));
                window.capture_mouse();
                self.slide(app, e.area, x);
            }
            Some(Action::TrayIcon(icon)) => {
                self.drag.replace(Some(Drag {
                    icon,
                    start: (x, y),
                    moving: false,
                }));
                window.capture_mouse();
            }
            _ => {}
        }
    }

    fn mouse_up(&self, window: &Window, app: &App, x: i32, y: i32) {
        if self.sliding.take().is_some() {
            return window.release_mouse();
        }
        if let Some(drag) = self.drag.take() {
            window.release_mouse();
            let icons = app.tray_icons(Area::Overflow);
            let Some(icon) = icons.get(drag.icon) else {
                return;
            };
            if !drag.moving {
                app.click_tray(&icon.icon, Click::Left);
                return;
            }
            if let Some((area, before)) = app.stop_tray_drag() {
                app.place_tray_icon(&icon.id, area, before.as_deref());
            }
            return;
        }
        let action = {
            let elements = self.elements.borrow();
            self.hit(x, y).and_then(|i| elements[i].action.clone())
        };
        if let Some(action) = action {
            self.act(app, action);
        }
    }

    fn key(&self, window: &Window, app: &App, key: Key, ctrl: bool) -> Option<isize> {
        if self.shows_calendar() && self.planner_key(app, key) {
            return Some(0);
        }
        let typing = self.joining.borrow().is_some();
        match key {
            Key::Escape if typing => {
                self.joining.take();
                self.password.take();
                self.update();
            }
            Key::Escape => self.close(),
            Key::Enter if typing => self.act(app, Action::Join),
            Key::Backspace if typing => {
                self.password.borrow_mut().backspace(ctrl);
                self.update();
            }
            Key::Letter('V') if ctrl && typing => {
                if let Some(text) = clipboard::read(window) {
                    let text: String = text.chars().take(64).collect();
                    self.password.borrow_mut().insert(&text);
                    self.update();
                }
            }
            Key::Left | Key::Right if self.content.get() == Some(Content::Volume) => {
                let by = if key == Key::Left { -2 } else { 2 };
                app.audio(audio::Command::Change(by));
            }
            _ => return None,
        }
        Some(0)
    }
}

struct FlyoutHandler(Weak<Flyout>);

impl Handler for FlyoutHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let f = self.0.upgrade()?;
        let app = f.app.upgrade()?;
        match message {
            Message::Paint => f.paint(window, &app),
            Message::MouseMove { x, y } => {
                if let Some(track) = f.sliding.get() {
                    f.slide(&app, track, x);
                    return Some(0);
                }
                let dpi = f.monitor.get().map_or(96, |m| m.dpi);
                let dragged = f.drag.borrow_mut().as_mut().map(|d| {
                    let far = scale(DRAG_DISTANCE, dpi);
                    d.moving |= (x - d.start.0).abs() > far || (y - d.start.1).abs() > far;
                    (d.icon, d.moving)
                });
                if let Some((icon, moving)) = dragged {
                    let icons = app.tray_icons(Area::Overflow);
                    if let Some(icon) = icons.get(icon).filter(|_| moving) {
                        window.stop_timer(TIMER_TIP);
                        app.drag_tray(icon, window.to_screen(x, y), dpi);
                    }
                    return Some(0);
                }
                let hit = f.hit(x, y);
                if f.hover.replace(hit) != hit {
                    window.redraw();
                    f.stop_tip();
                    if f.content.get() == Some(Content::Overflow) {
                        window.start_timer(TIMER_TIP, TIP_MS, 0);
                    }
                }
            }
            Message::Timer(TIMER_TIP) => {
                window.stop_timer(TIMER_TIP);
                f.show_tip(window, &app);
            }
            Message::MouseLeave => {
                if f.drag.borrow().is_none() {
                    f.stop_tip();
                }
                if f.hover.take().is_some() {
                    window.redraw();
                }
            }
            Message::LeftDown { x, y } | Message::DoubleClick { x, y } => {
                f.mouse_down(window, &app, x, y);
            }
            Message::LeftUp { x, y } => f.mouse_up(window, &app, x, y),
            Message::RightUp { x, y } => {
                f.stop_tip();
                let hit = f.hit(x, y);
                let action = hit.and_then(|i| f.elements.borrow()[i].action.clone());
                if let Some(Action::TrayIcon(i)) = action {
                    if let Some(icon) = app.tray_icons(Area::Overflow).get(i) {
                        f.menu_of.set(Some((icon.icon.hwnd, Instant::now())));
                        window.start_timer(TIMER_MENU, MENU_LOOK_MS, 0);
                        app.click_tray(&icon.icon, Click::Right);
                    }
                }
            }
            Message::Wheel { delta, .. } => {
                if f.content.get() == Some(Content::Volume) {
                    app.audio(audio::Command::Change(delta / 60));
                } else {
                    f.scroll.set(f.scroll.get() - delta);
                    f.update();
                }
            }
            Message::CaptureLost => {
                f.sliding.set(None);
                if f.drag.take().is_some() {
                    app.stop_tray_drag();
                }
            }
            Message::KeyDown { key, ctrl, .. } => return f.key(window, &app, key, ctrl),
            Message::Char(c) => {
                if f.joining.borrow().is_some() {
                    f.password.borrow_mut().insert(c.encode_utf8(&mut [0; 4]));
                    f.update();
                }
            }
            Message::Timer(TIMER_CLOCK) => {
                f.tick();
                f.update();
            }
            Message::Timer(TIMER_MENU) => f.look_after_menu(window),
            Message::Active(false) => {
                if f.menu_of.get().is_none() {
                    f.left();
                }
            }
            _ => return None,
        }
        Some(0)
    }
}

// ---- What each panel contains -------------------------------------------

/// A line where a dragged icon would go in, or a frame if there are none yet.
fn drop_mark(app: &App, elements: &[Element<Action>], before: Option<&str>, dpi: u32) -> Rect {
    let icons = app.tray_icons(Area::Overflow);
    let cell = |at: usize| {
        let found = elements
            .iter()
            .find(|e| e.action == Some(Action::TrayIcon(at)));
        found.map(|e| e.area).unwrap_or_default()
    };
    let px = |v| scale(v, dpi);
    let at = before.and_then(|b| icons.iter().position(|i| i.id == b));
    let (area, x) = match (at, icons.len()) {
        (Some(at), _) => (cell(at), cell(at).left),
        (None, 0) => {
            // Under the words that say what the empty panel is for.
            let area = elements.first().map(|e| e.area).unwrap_or_default();
            return Rect {
                top: area.bottom - px(3),
                ..area
            };
        }
        (None, count) => (cell(count - 1), cell(count - 1).right),
    };
    Rect {
        left: x - px(1),
        right: x + px(2),
        top: area.top + px(8),
        bottom: area.bottom - px(8),
    }
}

fn overflow(app: &App, dpi: u32) -> Stack<Action> {
    let icons = app.tray_icons(Area::Overflow);
    let width = 2 * PAD + ICON_CELL * ICON_COLUMNS as i32;
    let mut s = Stack::new(dpi, width);
    if icons.is_empty() {
        s.note(44, "Drag icons here to hide them");
        return s;
    }
    let top = s.y();
    for (i, icon) in icons.into_iter().enumerate() {
        let (column, row) = ((i % ICON_COLUMNS) as i32, (i / ICON_COLUMNS) as i32);
        let area = s.rect(
            PAD + column * ICON_CELL,
            top + row * ICON_CELL,
            ICON_CELL,
            ICON_CELL,
        );
        s.place(area, Widget::Picture(icon.image), Some(Action::TrayIcon(i)));
        if column == 0 {
            s.skip(ICON_CELL);
        }
    }
    s
}

fn volume(state: &audio::State, dpi: u32) -> Stack<Action> {
    let mut s = Stack::new(dpi, 340);
    let Some(level) = state.volume else {
        s.note(24, "No sound output found");
        s.button(
            "Sound settings",
            false,
            Action::OpenPage("ms-settings:sound"),
        );
        return s;
    };
    let y = s.y();
    let silent = state.muted || level == 0;
    let mute = s.rect(PAD, y, 36, 36);
    let symbol = if silent { glyph::MUTE } else { glyph::VOLUME };
    s.place(mute, Widget::Symbol(symbol), Some(Action::ToggleMute));
    let track = s.rect(PAD + 48, y, 340 - 2 * PAD - 48 - 44, 36);
    s.place(track, Widget::Slider(level), Some(Action::Volume));
    let number = s.rect(340 - PAD - 30, y, 30, 36);
    let text = Widget::Text {
        text: level.to_string(),
        font: Font::Normal,
        muted: state.muted,
    };
    s.place(number, text, None);
    s.skip(44);
    s.heading("Output");
    for (i, d) in state.devices.iter().enumerate() {
        if i > 0 {
            s.skip(ROW_GAP);
        }
        s.add(
            40,
            Widget::Row {
                glyph: glyph::VOLUME,
                title: d.name.clone(),
                detail: String::new(),
                mark: if d.default { glyph::TICK } else { "" },
                on: d.default,
            },
            Some(Action::UseDevice(d.id.clone())),
        );
    }
    s
}

fn wifi(
    state: &wlan::State,
    ethernet: ethernet::State,
    flight: Option<bool>,
    joining: Option<&Network>,
    password: &TextField,
    dpi: u32,
) -> Stack<Action> {
    let mut s = Stack::new(dpi, 340);
    let settings = Action::OpenPage("ms-settings:network-wifi");
    if let Some(network) = joining {
        s.heading(&network.name());
        s.add(
            38,
            Widget::Field {
                shown: "•".repeat(password.text().chars().count()),
                hint: "Password",
                caret: password.cursor(),
            },
            None,
        );
        s.skip(6);
        s.note(24, "At least 8 characters");
        s.button("Connect", true, Action::Join);
        return s;
    }
    s.heading("Network");
    if let Some(on) = flight {
        let row = Widget::Row {
            glyph: glyph::FLIGHT,
            title: "Flight mode".into(),
            detail: String::new(),
            mark: if on { glyph::TICK } else { "" },
            on,
        };
        s.add(40, row, Some(Action::Flight(!on)));
        s.skip(4);
    }
    if ethernet == ethernet::State::Connected {
        let row = Widget::Row {
            glyph: glyph::ETHERNET,
            title: "Ethernet".into(),
            detail: "Connected".into(),
            mark: glyph::TICK,
            on: true,
        };
        s.add(48, row, None);
        s.skip(4);
    }
    match state {
        wlan::State::Unavailable => {
            s.note(24, "Wi-Fi is not available");
            s.button("Network settings", false, settings);
        }
        wlan::State::NoAdapter => s.note(24, "This computer has no Wi-Fi adapter"),
        wlan::State::Off => {
            s.note(24, "Wi-Fi is off");
            s.button("Network settings", false, settings);
        }
        wlan::State::NeedsLocation => {
            s.note(
                62,
                "Windows only lists networks when location access is on for desktop apps.",
            );
            let page = Action::OpenPage("ms-settings:privacy-location");
            s.button("Open location settings", true, page);
        }
        wlan::State::Networks(list) => {
            if list.is_empty() {
                s.note(24, "No networks found");
            }
            for (i, n) in list.iter().take(20).enumerate() {
                // The button below a connected one has a gap of its own.
                if i > 0 && !list[i - 1].connected {
                    s.skip(ROW_GAP);
                }
                let detail = match (n.connected, n.profile.is_some()) {
                    (true, _) => "Connected",
                    (false, true) => "Saved",
                    (false, false) if n.secured => "Secured",
                    _ => "Open",
                };
                let mark = match (n.connected, n.secured) {
                    (true, _) => glyph::TICK,
                    (false, true) => glyph::LOCK,
                    _ => "",
                };
                let row = Widget::Row {
                    glyph: glyph::WIFI,
                    title: n.name(),
                    detail: format!("{detail}, signal {}%", n.signal),
                    mark,
                    on: n.connected,
                };
                s.add(48, row, Some(Action::ChooseNetwork(n.clone())));
                if n.connected {
                    s.button("Disconnect", false, Action::Disconnect);
                }
            }
        }
    }
    s
}

fn bluetooth(state: &bluetooth::State, dpi: u32) -> Stack<Action> {
    const WIDTH: i32 = 340;
    let mut s = Stack::new(dpi, WIDTH);
    let y = s.y();
    s.heading("Bluetooth");
    if *state != bluetooth::State::Unavailable {
        let on = matches!(state, bluetooth::State::On(_));
        let switch = s.rect(WIDTH - PAD - 44, y + 2, 44, 24);
        s.place(switch, Widget::Switch(on), Some(Action::Bluetooth(!on)));
        // The switch is nearly as tall as the heading, so keep the list off it.
        s.skip(6);
    }
    // Windows has no way for other programs to connect every kind of device,
    // so its own settings do that.
    let page = Action::OpenPage("ms-settings:bluetooth");
    match state {
        bluetooth::State::Unavailable => s.note(24, "This computer has no Bluetooth"),
        bluetooth::State::Off => s.note(24, "Bluetooth is off"),
        bluetooth::State::On(devices) => {
            if devices.is_empty() {
                s.note(24, "No devices added yet");
            }
            for (i, d) in devices.iter().take(20).enumerate() {
                if i > 0 {
                    s.skip(ROW_GAP);
                }
                let detail = match d.connected {
                    true => "Connected",
                    false => "Not connected",
                };
                let row = Widget::Row {
                    glyph: glyph::BLUETOOTH,
                    title: d.name.clone(),
                    detail: detail.into(),
                    mark: if d.connected { glyph::TICK } else { "" },
                    on: d.connected,
                };
                s.add(48, row, Some(page.clone()));
            }
        }
    }
    s.button("Connect or add a device", false, page);
    s
}

fn batteries(all: &[Battery], dpi: u32) -> Stack<Action> {
    let mut s = Stack::new(dpi, 340);
    s.heading("Batteries");
    if all.is_empty() {
        s.note(24, "No device reports its battery");
    }
    for (i, b) in all.iter().take(20).enumerate() {
        if i > 0 {
            s.skip(ROW_GAP);
        }
        let row = Widget::Row {
            glyph: kind_glyph(b.kind),
            title: b.name.clone(),
            detail: b.detail(),
            mark: if b.is_low() { glyph::WARNING } else { "" },
            on: false,
        };
        s.add(48, row, None);
    }
    let page = Action::OpenPage("ms-settings:bluetooth");
    s.button("Bluetooth settings", false, page);
    s
}

fn notifications(app: &App, dpi: u32) -> Stack<Action> {
    const WIDTH: i32 = planner::WIDTH;
    let n = app.notifications.borrow();
    let mut s = Stack::new(dpi, WIDTH);
    let y = s.y();
    s.heading("Notifications");
    if !n.is_empty() {
        let clear = s.rect(WIDTH - PAD - 80, y, 80, 28);
        let button = Widget::Button {
            text: "Clear all".into(),
            strong: false,
        };
        s.place(clear, button, Some(Action::ClearAll));
    }
    s.skip(4);
    s.add(
        40,
        Widget::Row {
            glyph: glyph::BELL,
            title: "Do not disturb".into(),
            detail: String::new(),
            mark: if n.do_not_disturb { glyph::TICK } else { "" },
            on: n.do_not_disturb,
        },
        Some(Action::ToggleDoNotDisturb),
    );
    s.skip(8);
    if n.is_empty() {
        s.note(28, "Nothing new");
        return s;
    }
    for (name, items) in n.groups() {
        let y = s.y();
        s.add(
            26,
            Widget::Text {
                text: name.to_string(),
                font: Font::Small,
                muted: true,
            },
            None,
        );
        let close = s.rect(WIDTH - PAD - 26, y, 26, 26);
        let dismiss = Action::DismissApp(name.to_string());
        s.place(close, Widget::Symbol(glyph::CLOSE), Some(dismiss));
        for item in items {
            let height = if item.body.is_empty() { 34 } else { 72 };
            let y = s.y();
            s.add(height, Widget::Card, Some(Action::Dismiss(item.id)));
            let title = s.rect(PAD + 10, y + 6, WIDTH - 2 * PAD - 80, 22);
            let text = Widget::Text {
                text: item.title.clone(),
                font: Font::Strong,
                muted: false,
            };
            s.place(title, text, None);
            let time = s.rect(WIDTH - PAD - 62, y + 6, 58, 22);
            let text = Widget::Text {
                text: item.time.clone(),
                font: Font::Small,
                muted: true,
            };
            s.place(time, text, None);
            if !item.body.is_empty() {
                let body = s.rect(PAD + 10, y + 28, WIDTH - 2 * PAD - 20, 40);
                s.place(body, Widget::Paragraph(item.body.clone()), None);
            }
            s.skip(6);
        }
    }
    s
}
