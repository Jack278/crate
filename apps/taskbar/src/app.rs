//! State shared by every bar and flyout, and the hidden window that feeds it.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};

use crate_common::battery::{Battery, Warnings};
use crate_common::clock::ms_until_next_minute;
use crate_common::groups::{Group, Order};
use crate_common::layout::{bar_rect, beside_bar, scale, Rect};
use crate_common::log::Log;
use crate_common::names::*;
use crate_common::notify::Notifications;
use crate_common::placement::Placements;
use crate_common::settings::Settings;
use crate_common::status::{self, Status};
use crate_common::store::Store;
use crate_common::tray::{self, Area, Click, Command, IconKey, Part, TrayModel, TrayOrder};
use crate_common::windows_list::merge_order;
use crate_ui::menu::{self, At, Entry};
use crate_win::apps::{self, App as InstalledApp};
use crate_win::com::Com;
use crate_win::draw::{Factory, Image};
use crate_win::mailbox::mailbox;
use crate_win::monitor::{self, Monitor};
use crate_win::shell::{self, AppWindow, Placement};
use crate_win::sync::Event;
use crate_win::text::local_now;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Kind, Message, OwnedWindow, Window};
use crate_win::{
    audio, battery, bluetooth, dragdrop, ethernet, explorer, flight, icons, session, toasts, wlan,
    Result,
};

use crate::bar::{Bar, BarDrop, HOTKEY_NOTIFICATIONS};
use crate::bubble::Bubble;
use crate::calendars;
use crate::flyout::{Content, Flyout};
use crate::preview::Preview;
use crate::toast::Toasts;
use crate::worker::{self, Job, Update};

const TIMER_CLOCK: usize = 1;
const TIMER_WINDOWS: usize = 2;
const TIMER_REBUILD: usize = 3;
const TIMER_RESTORE: usize = 4;
const POST_MAIL: usize = 1;
const POST_MOVED: usize = 2;
/// Window events come in bursts. One refresh this long after the first is
/// enough, and still feels immediate.
const BURST_MS: u32 = 30;
/// Monitors settle one by one after docking. Restore windows after the last.
const SETTLE_MS: u32 = 1_500;

pub struct TrayIcon {
    pub id: String,
    pub image: Option<Rc<Image>>,
    pub icon: tray::TrayIcon,
}

struct TrayPicture {
    key: IconKey,
    id: String,
    image: Option<Rc<Image>>,
}

struct BarWindow {
    /// Declared first, so that it is dropped before its window.
    _drop: Option<dragdrop::Registration>,
    window: OwnedWindow,
    monitor: Monitor,
    topmost: Cell<bool>,
}

/// Where a dragged tray icon would land, and the icon it would go in front of.
type TrayTarget = (Area, Option<String>);

pub struct App {
    pub mode: Mode,
    pub settings: Cell<Settings>,
    pub factory: Factory,
    pub theme: Cell<Theme>,
    pub groups: RefCell<Vec<Group<AppWindow>>>,
    pub active: Cell<Option<AppWindow>>,
    /// Windows asking for attention, by `AppWindow::key`.
    pub flashing: RefCell<HashSet<isize>>,
    pub clock: RefCell<(String, String)>,
    pub audio: RefCell<audio::State>,
    pub wifi: RefCell<wlan::State>,
    pub ethernet: Cell<ethernet::State>,
    /// Whether flight mode is on. `None` if it cannot be switched.
    pub flight: Cell<Option<bool>>,
    pub bluetooth: RefCell<bluetooth::State>,
    /// The wireless devices whose battery is known.
    pub batteries: RefCell<Vec<Battery>>,
    battery_warnings: RefCell<Warnings>,
    pub notifications: RefCell<Notifications>,
    pub calendars: RefCell<Vec<calendars::Feed>>,
    pub flyout: OnceCell<Rc<Flyout>>,
    pub preview: OnceCell<Rc<Preview>>,
    pub toasts: OnceCell<Rc<Toasts>>,
    pub bubble: OnceCell<Rc<Bubble>>,
    /// Set while a tray icon is being dragged over somewhere it can go.
    pub tray_target: RefCell<Option<TrayTarget>>,
    installed: RefCell<Vec<InstalledApp>>,
    order: RefCell<Order>,
    windows: RefCell<Vec<AppWindow>>,
    identities: RefCell<HashMap<isize, String>>,
    icons: RefCell<HashMap<String, Option<Rc<Image>>>>,
    recent: RefCell<HashMap<String, Vec<String>>>,
    tray: RefCell<TrayModel>,
    tray_pictures: RefCell<Vec<TrayPicture>>,
    tray_order: RefCell<TrayOrder>,
    placements: RefCell<Placements<AppWindow, Placement>>,
    bars: RefCell<Vec<BarWindow>>,
    control: Window,
    pin_store: Store,
    tray_store: Store,
    dnd_store: Store,
    jobs: Sender<Job>,
    audio_commands: Sender<audio::Command>,
    wifi_commands: Sender<wlan::Command>,
    bluetooth_commands: Sender<bluetooth::Command>,
    battery_commands: Sender<battery::Command>,
    flight_commands: Sender<flight::Command>,
    calendar_commands: Sender<calendars::Command>,
    updates: Receiver<Update>,
    window_event: Cell<u32>,
    pins_message: u32,
    settings_message: u32,
    refresh_pending: Cell<bool>,
    /// Whether the optional source of window events works here.
    hook_seen: Cell<bool>,
    ready: Cell<bool>,
    log: Log,
}

/// The hidden window. It has to exist before the state that its messages need.
#[derive(Default)]
struct Control(OnceCell<Rc<App>>);

pub fn main() {
    let log = Log::open(session::log_dir().as_deref(), "taskbar");
    if let Err(e) = run(log) {
        let log = Log::open(session::log_dir().as_deref(), "taskbar");
        log.write(&format!("fatal: {e}"));
        // A failing exit code tells the watchdog this was not intentional.
        std::process::exit(1);
    }
}

fn run(log: Log) -> Result<()> {
    monitor::enable_per_monitor_dpi();
    let _com = Com::for_windows()?;
    let mode = Mode::from_args(std::env::args()).unwrap_or(Mode::Alongside);
    // Only claim the tray when Explorer is not there to own it.
    let class = match mode {
        Mode::Shell => TRAY_CLASS,
        Mode::Alongside => "Crate.Taskbar",
    };
    let handler = Rc::new(Control::default());
    let control = window::create(class, Kind::Hidden, Rect::default(), false, handler.clone())?;

    let monitors = monitor::all();
    let sharpest = monitors.iter().map(|m| m.dpi).max().unwrap_or(96);
    let (mail, updates) = mailbox(control.poster(), POST_MAIL);
    let store = |name| Store::new(session::data_dir(), name);
    let (pin_store, tray_store) = (store(TASKBAR_PINS), store(TRAY));
    let dnd_store = store("do-not-disturb");
    let (audio_mail, wifi_mail, toast_mail) = (mail.clone(), mail.clone(), mail.clone());
    let (bluetooth_mail, calendar_mail) = (mail.clone(), mail.clone());
    let (ethernet_mail, flight_mail) = (mail.clone(), mail.clone());
    let battery_mail = mail.clone();

    let app = Rc::new(App {
        mode,
        settings: Cell::new(session::settings()),
        factory: Factory::new()?,
        theme: Cell::new(Theme::current()),
        groups: RefCell::default(),
        active: Cell::new(None),
        flashing: RefCell::default(),
        clock: RefCell::default(),
        audio: RefCell::default(),
        wifi: RefCell::default(),
        ethernet: Cell::default(),
        flight: Cell::default(),
        bluetooth: RefCell::default(),
        batteries: RefCell::default(),
        battery_warnings: RefCell::default(),
        notifications: RefCell::new(Notifications::new(
            dnd_store.load().first().is_some_and(|l| l == "on"),
        )),
        calendars: RefCell::default(),
        flyout: OnceCell::new(),
        preview: OnceCell::new(),
        toasts: OnceCell::new(),
        bubble: OnceCell::new(),
        tray_target: RefCell::default(),
        installed: RefCell::default(),
        order: RefCell::new(Order::new(pin_store.load())),
        windows: RefCell::default(),
        identities: RefCell::default(),
        icons: RefCell::default(),
        recent: RefCell::default(),
        tray: RefCell::default(),
        tray_pictures: RefCell::default(),
        tray_order: RefCell::new(TrayOrder::from_lines(&tray_store.load())),
        placements: RefCell::new(Placements::new(monitor::arrangement(&monitors))),
        bars: RefCell::default(),
        control: *control,
        pin_store,
        tray_store,
        dnd_store,
        jobs: worker::start(mail, scale(24, sharpest)),
        audio_commands: audio::start(move |s| audio_mail.send(Update::Audio(s))),
        wifi_commands: wlan::start(move |s| wifi_mail.send(Update::Wifi(s))),
        bluetooth_commands: bluetooth::start(
            move |s| bluetooth_mail.send(Update::Bluetooth(s)),
            |problem| Log::open(session::log_dir().as_deref(), "taskbar").write(problem),
        ),
        battery_commands: battery::start(move |b| battery_mail.send(Update::Batteries(b))),
        flight_commands: flight::start(
            move |s| flight_mail.send(Update::Flight(s)),
            |problem| Log::open(session::log_dir().as_deref(), "taskbar").write(problem),
        ),
        calendar_commands: calendars::start(move |feeds| {
            calendar_mail.send(Update::Calendars(feeds))
        }),
        updates,
        window_event: Cell::new(0),
        pins_message: window::registered_message(PINS_MESSAGE),
        settings_message: window::registered_message(SETTINGS_MESSAGE),
        refresh_pending: Cell::new(false),
        hook_seen: Cell::new(false),
        ready: Cell::new(false),
        log,
    });
    let _ = handler.0.set(app.clone());
    ethernet::start(move |s| ethernet_mail.send(Update::Ethernet(s)));
    window::dark_menus(app.theme.get().dark);

    match shell::watch_windows(&control) {
        Ok(id) => app.window_event.set(id),
        Err(e) => app.log(&format!("no window events: {e}")),
    }
    shell::watch_moves(control.poster(), POST_MOVED);
    app.job(Job::LoadApps);
    app.calendar(calendars::Command::Reload(app.settings.get().calendar));
    app.watch_batteries();
    app.tick_clock();
    app.refresh_windows();
    app.rebuild_bars();

    let _ = app.flyout.set(Flyout::new(&app)?);
    let _ = app.preview.set(Preview::new(&app)?);
    let _ = app.toasts.set(Toasts::new(&app)?);
    let _ = app.bubble.set(Bubble::new(&app)?);

    if mode == Mode::Shell {
        if let Err(e) = shell::hide_minimised_windows(&app.control) {
            app.log(&format!("minimised windows stay visible: {e}"));
        }
        // Documented signal for apps to add their tray icons again.
        window::broadcast(window::registered_message("TaskbarCreated"));
        // Explorer still shows notifications itself when it is running.
        toasts::listen(
            move |t| toast_mail.send(Update::Toast(t)),
            |message| {
                Log::open(session::log_dir().as_deref(), "notifications").write(message);
            },
        );
    }
    window::run()
}

/// Bars, and room for full-screen windows.
impl App {
    pub fn log(&self, message: &str) {
        self.log.write(message);
    }

    /// Drop every bar and make one for each monitor connected now.
    fn rebuild_bars(self: &Rc<Self>) {
        self.bars.take();
        let mut bars = Vec::new();
        for m in self.monitors() {
            match self.create_bar(m) {
                Ok(bar) => bars.push(bar),
                Err(e) => self.log(&format!("no bar on a monitor: {e}")),
            }
        }
        self.log(&format!("bars={}", bars.len()));
        self.bars.replace(bars);
    }

    /// Every monitor. The primary one is the one that has the main taskbar.
    pub fn monitors(&self) -> Vec<Monitor> {
        monitor::with_main(self.settings.get().bar_main)
    }

    /// The strip that the bar covers on a monitor.
    pub fn bar_area(&self, m: &Monitor) -> Rect {
        let area = match self.mode {
            Mode::Shell => m.area,
            // Sit next to Explorer's taskbar, not over it.
            Mode::Alongside => m.work,
        };
        bar_rect(area, m.dpi, &self.settings.get())
    }

    /// The part of a monitor that the bar leaves free.
    pub fn free_area(&self, m: &Monitor) -> Rect {
        beside_bar(m.area, self.bar_area(m), self.settings.get().bar_edge)
    }

    /// Crate Settings saved something.
    fn reload_settings(&self) {
        let new = session::settings();
        let old = self.settings.replace(new);
        self.calendar(calendars::Command::Reload(new.calendar));
        self.watch_batteries();
        self.reload_theme();
        // New windows flicker, so only make them if they go somewhere else.
        let place = |s: &Settings| (s.bar_edge, s.bar_size, s.bar_main);
        if place(&old) == place(&new) {
            self.redraw();
        } else {
            self.schedule_rebuild();
        }
    }

    /// Change what is in the group with the clock, and remember it.
    pub fn change_status(&self, change: impl Fn(Status) -> Status) {
        self.change_settings(|s| s.bar_status = change(s.bar_status));
        self.watch_batteries();
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = session::settings();
        change(&mut settings);
        self.settings.set(settings);
        if let Err(e) = session::save_settings(&settings) {
            self.log(&format!("could not save settings: {e}"));
        }
        self.redraw();
    }

    fn reload_theme(&self) {
        let theme = Theme::current();
        if self.theme.replace(theme) != theme {
            window::dark_menus(theme.dark);
            self.redraw();
        }
    }

    fn create_bar(self: &Rc<Self>, m: Monitor) -> Result<BarWindow> {
        let area = self.bar_area(&m);
        if self.mode == Mode::Shell {
            if let Err(e) = monitor::set_work_area(self.free_area(&m)) {
                self.log(&format!("could not reserve space: {e}"));
            }
            if m.primary {
                // Some apps look at this window to find out where the bar is.
                self.control.set_area(area);
            }
        }
        let bar = Rc::new(Bar::new(self.clone(), m));
        let window = window::create(
            "Crate.Bar",
            Kind::Bar,
            area,
            self.factory.composited(),
            bar.clone(),
        )?;
        if m.primary && self.mode == Mode::Shell {
            // The hotkey belongs to the window, so it goes when that does.
            if let Err(e) = window.register_win_hotkey(HOTKEY_NOTIFICATIONS, 'N') {
                self.log(&format!("Win+N unavailable: {e}"));
            }
        }
        let accept = dragdrop::accept(&window, Rc::new(BarDrop::new(bar, *window)));
        if let Err(e) = &accept {
            self.log(&format!("files cannot be dropped on the bar: {e}"));
        }
        Ok(BarWindow {
            _drop: accept.ok(),
            window,
            monitor: m,
            topmost: Cell::new(true),
        })
    }

    /// Show a menu at the mouse and wait for a choice.
    pub fn menu<T: 'static>(&self, window: &Window, rows: Vec<Entry<T>>) -> Option<T> {
        menu::show(&self.factory, self.theme.get(), window, At::Mouse, rows)
    }

    pub fn redraw(&self) {
        for bar in self.bars.borrow().iter() {
            bar.window.redraw();
        }
    }

    /// The bar window under a point on the screen, for drags between windows.
    pub fn bar_at(&self, x: i32, y: i32) -> Option<(Window, Monitor)> {
        self.bars
            .borrow()
            .iter()
            .find(|b| b.window.area().contains(x, y))
            .map(|b| (*b.window, b.monitor))
    }

    /// Rebuild soon. Never do it inside a bar's own message handler.
    pub fn schedule_rebuild(&self) {
        self.control.start_timer(TIMER_REBUILD, 100, 0);
        self.control.start_timer(TIMER_RESTORE, SETTLE_MS, 0);
    }

    /// Step behind full-screen windows, and come back afterwards.
    fn make_way(&self) {
        let front = shell::foreground().filter(|w| self.windows.borrow().contains(w));
        for bar in self.bars.borrow().iter() {
            let covered = front.is_some_and(|w| w.covers(bar.monitor.area));
            let above = bar.window.is_topmost();
            let expected = bar.topmost.replace(!covered);
            if above != expected {
                self.log(&format!("the bar changed place, above={above}"));
            }
            if above == covered {
                let title = front.map(AppWindow::title).unwrap_or_default();
                self.log(&format!("bar above={} for [{title}]", !covered));
                bar.window.set_topmost(!covered);
            }
        }
    }

    /// Called after each frame. The first one tells the watchdog we are up.
    pub fn frame_drawn(&self) {
        if !self.ready.replace(true) {
            self.log("trace first_frame");
            Event::signal_existing(TASKBAR_READY_EVENT);
        }
    }

    fn tick_clock(&self) {
        let now = local_now();
        let wait = ms_until_next_minute(now.second, now.millisecond);
        self.control.start_timer(TIMER_CLOCK, wait, 50);
        self.clock.replace((now.time, now.date));
        self.redraw();
    }
}

/// Windows, the apps they belong to, and where they are.
impl App {
    pub fn job(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    fn schedule_refresh(&self) {
        if !self.refresh_pending.replace(true) {
            self.control.start_timer(TIMER_WINDOWS, BURST_MS, 0);
        }
    }

    fn refresh_windows(&self) {
        self.refresh_pending.set(false);
        let current = shell::app_windows();
        let previous = self.windows.take();
        let take = self.mode == Mode::Shell && self.settings.get().files.take_folders;
        for w in current.iter().filter(|w| !previous.contains(w)) {
            self.job(Job::Identify(*w));
            if take && explorer::is_folder_window(*w) {
                let w = *w;
                worker::detached(move || worker::take_folder(w));
            }
        }
        let merged = merge_order(&previous, &current);
        if merged != previous {
            self.remember_placements(&merged);
        }
        self.windows.replace(merged);

        let alive: HashSet<isize> = current.iter().map(|w| w.key()).collect();
        self.identities
            .borrow_mut()
            .retain(|k, _| alive.contains(k));
        self.flashing.borrow_mut().retain(|k| alive.contains(k));
        let front = shell::foreground();
        // Keep the last app highlighted while our own menu has the focus.
        if front.is_none_or(|w| current.contains(&w)) {
            self.active.set(front);
            if let Some(w) = front {
                self.flashing.borrow_mut().remove(&w.key());
            }
        }
        let gone = self.tray.borrow_mut().retain_owners(shell::window_exists);
        if gone {
            self.tidy_tray();
        }
        self.regroup();
        self.make_way();
    }

    /// Work the buttons out again from the windows whose apps are known.
    fn regroup(&self) {
        let known: Vec<(AppWindow, String)> = {
            let identities = self.identities.borrow();
            let windows = self.windows.borrow();
            windows
                .iter()
                .filter_map(|w| Some((*w, identities.get(&w.key())?.clone())))
                .collect()
        };
        self.groups.replace(self.order.borrow_mut().group(&known));
        self.redraw();
    }

    /// End every program behind a taskbar button.
    pub fn end_task(&self, group: &Group<AppWindow>) {
        let mut failed = None;
        for window in &group.windows {
            // Ending one program can take several windows with it.
            if window.exists() {
                failed = window
                    .end_task()
                    .err()
                    .filter(|_| window.exists())
                    .or(failed);
            }
        }
        if let Some(e) = failed {
            let name = self.app(&group.key).name;
            self.log(&format!("could not end {name}: {e}"));
            self.notify(
                "Crate",
                &format!("{name} is still running"),
                "It may run as administrator. Try ending it in Task Manager.",
            );
        }
    }

    pub fn app(&self, key: &str) -> InstalledApp {
        let lower = key.to_ascii_lowercase();
        let own = [(SETTINGS_EXE, "Crate Settings"), (FILES_EXE, "Files")];
        if let Some((_, name)) = own.iter().find(|(exe, _)| lower.ends_with(exe)) {
            return InstalledApp {
                name: name.to_string(),
                id: key.to_string(),
                program: Some(key.to_string()),
            };
        }
        self.installed
            .borrow()
            .iter()
            .find(|a| a.id.eq_ignore_ascii_case(key))
            .cloned()
            .unwrap_or_else(|| InstalledApp {
                name: apps::fallback_name(key),
                id: key.to_string(),
                program: apps::is_path(key).then(|| key.to_string()),
            })
    }

    /// An app's icon, or `None` while it loads.
    pub fn icon(&self, key: &str, window: Option<AppWindow>) -> Option<Rc<Image>> {
        if let Some(known) = self.icons.borrow().get(key) {
            return known.clone();
        }
        self.icons.borrow_mut().insert(key.to_string(), None);
        self.job(Job::Icon(key.to_string(), window));
        None
    }

    pub fn recent_files(&self, key: &str) -> Vec<String> {
        // Ask again for next time. The menu cannot wait for the answer.
        self.job(Job::Recent(key.to_string()));
        self.recent.borrow().get(key).cloned().unwrap_or_default()
    }

    pub fn launch(&self, key: &str, files: Vec<String>) {
        let app = self.app(key);
        worker::detached(move || apps::launch(&app, &files));
    }

    pub fn set_pinned(&self, key: &str, pinned: bool) {
        self.order.borrow_mut().set_pinned(key, pinned);
        self.save_pins();
        self.regroup();
    }

    pub fn reorder(&self, from: usize, to: usize) {
        self.order.borrow_mut().reorder(from, to);
        self.save_pins();
        self.regroup();
    }

    /// Put a divider in front of an app button.
    pub fn divide(&self, at: usize) {
        self.order.borrow_mut().divide(at);
        self.save_pins();
        self.regroup();
    }

    fn save_pins(&self) {
        if let Err(e) = self.pin_store.save(&self.order.borrow().pins()) {
            self.log(&format!("could not save pins: {e}"));
        }
    }

    /// The launcher added a pin.
    fn reload_pins(&self) {
        for pin in self.pin_store.load() {
            self.order.borrow_mut().set_pinned(&pin, true);
        }
        self.regroup();
    }

    fn remember_placements(&self, windows: &[AppWindow]) {
        let arrangement = monitor::arrangement(&monitor::all());
        let mut placements = self.placements.borrow_mut();
        placements.forget(AppWindow::exists);
        for w in windows {
            if let Some(place) = w.placement() {
                placements.record(&arrangement, *w, place);
            }
        }
    }

    fn restore_placements(&self) {
        let arrangement = monitor::arrangement(&monitor::all());
        let known = self.placements.borrow_mut().switch(arrangement);
        if !known.is_empty() {
            self.log(&format!(
                "monitors changed; restoring {} windows",
                known.len()
            ));
        }
        for (window, place) in known {
            window.restore_placement(&place);
        }
    }
}

/// The tray.
impl App {
    /// Apps ask this so that their panels open next to their icon.
    fn tray_position(&self, bytes: &[u8]) -> Option<isize> {
        let (key, part) = tray::parse_where(bytes)?;
        let at = |area| self.tray_icons(area).iter().position(|i| i.icon.key == key);
        let slot = at(Area::Visible);
        if slot.is_none() && at(Area::Overflow).is_none() {
            return None;
        }
        let bars = self.bars.borrow();
        let bar = bars.iter().find(|b| b.monitor.primary)?;
        let layout = crate::bar::layout_of(self, &bar.window, &bar.monitor);
        let area = slot
            .and_then(|i| layout.tray.get(i).copied())
            .or(Some(layout.overflow))
            .filter(|area| *area != Rect::default())?;
        let (x, y) = match part {
            Part::TopLeft => bar.window.to_screen(area.left, area.top),
            Part::Size => (area.width(), area.height()),
        };
        Some(tray::pack_point(x, y))
    }

    fn tray_message(&self, bytes: &[u8]) -> bool {
        let Some(message) = tray::parse(bytes) else {
            return false;
        };
        let (key, owner, uid) = (message.key, message.hwnd, message.id);
        let (icon, balloon, command) = (message.icon, message.balloon.clone(), message.command);
        if !self.tray.borrow_mut().apply(message) {
            return false;
        }
        if command == Command::Delete {
            self.tidy_tray();
        } else {
            self.keep_picture(key, owner, uid, icon);
        }
        if let Some((title, body)) = balloon {
            let app = shell::tray_owner_program(owner)
                .map_or_else(|| "Notification".into(), |p| self.app(&p).name);
            self.notify(&app, &title, &body);
        }
        self.tray_changed();
        true
    }

    /// The app may destroy its icon as soon as we answer, so copy it now.
    fn keep_picture(&self, key: IconKey, owner: u32, uid: u32, icon: Option<u32>) {
        let image = icon.map(|i| icons::from_tray(i).map(Rc::new));
        let mut pictures = self.tray_pictures.borrow_mut();
        if let Some(known) = pictures.iter_mut().find(|p| p.key == key) {
            if let Some(image) = image {
                known.image = image;
            }
            return;
        }
        let id = match key {
            IconKey::Guid(g) => tray::guid_id(&g),
            IconKey::Window { .. } => {
                let program = shell::tray_owner_program(owner).unwrap_or_default();
                tray::window_id(&program, uid)
            }
        };
        pictures.push(TrayPicture {
            key,
            id,
            image: image.flatten(),
        });
    }

    /// Forget pictures of icons that have gone.
    fn tidy_tray(&self) {
        let tray = self.tray.borrow();
        self.tray_pictures
            .borrow_mut()
            .retain(|p| tray.contains(&p.key));
    }

    fn tray_changed(&self) {
        self.redraw();
        if let Some(flyout) = self.flyout.get() {
            flyout.refresh(Content::Overflow);
        }
    }

    /// Icons for the bar or for the overflow, in order.
    pub fn tray_icons(&self, area: Area) -> Vec<TrayIcon> {
        let pictures = self.tray_pictures.borrow();
        let tray = self.tray.borrow();
        let icons: Vec<TrayIcon> = tray
            .visible()
            .filter_map(|icon| {
                let picture = pictures.iter().find(|p| p.key == icon.key)?;
                Some(TrayIcon {
                    id: picture.id.clone(),
                    image: picture.image.clone(),
                    icon: icon.clone(),
                })
            })
            .collect();
        let ids: Vec<String> = icons.iter().map(|i| i.id.clone()).collect();
        let (bar, overflow) = self.tray_order.borrow_mut().split(&ids);
        let wanted = match area {
            Area::Visible => bar,
            Area::Overflow => overflow,
        };
        let mut icons: Vec<Option<TrayIcon>> = icons.into_iter().map(Some).collect();
        wanted.into_iter().filter_map(|i| icons[i].take()).collect()
    }

    /// Put a dragged icon somewhere else and remember it.
    pub fn place_tray_icon(&self, id: &str, area: Area, before: Option<&str>) {
        self.tray_order.borrow_mut().place(id, area, before);
        if let Err(e) = self.tray_store.save(&self.tray_order.borrow().to_lines()) {
            self.log(&format!("could not save the tray layout: {e}"));
        }
        self.tray_changed();
    }

    /// Where something let go at a point on the screen would land.
    fn tray_target_at(&self, sx: i32, sy: i32) -> Option<TrayTarget> {
        let flyout = self.flyout.get();
        if let Some(before) = flyout.and_then(|f| f.overflow_position(sx, sy)) {
            return Some((Area::Overflow, before));
        }
        let (bar, monitor) = self.bar_at(sx, sy).filter(|(_, m)| m.primary)?;
        let (x, y) = bar.to_client(sx, sy);
        let at = crate::bar::layout_of(self, &bar, &monitor).tray_position(x, y);
        let icons = self.tray_icons(Area::Visible);
        Some((Area::Visible, icons.get(at).map(|i| i.id.clone())))
    }

    fn set_tray_target(&self, target: Option<TrayTarget>) {
        if *self.tray_target.borrow() != target {
            self.tray_target.replace(target);
            self.redraw();
            if let Some(flyout) = self.flyout.get() {
                flyout.redraw();
            }
        }
    }

    /// Show a tray icon under the mouse, and mark where it would land.
    pub fn drag_tray(&self, icon: &TrayIcon, at: (i32, i32), dpi: u32) {
        self.set_tray_target(self.tray_target_at(at.0, at.1));
        if let Some(bubble) = self.bubble.get() {
            let edge = self.settings.get().bar_edge;
            bubble.carry(icon.image.clone(), at, dpi, edge);
        }
    }

    /// Stop dragging. Returns where the icon should go, if anywhere.
    pub fn stop_tray_drag(&self) -> Option<TrayTarget> {
        let target = self.tray_target.borrow().clone();
        self.set_tray_target(None);
        self.hide_tip();
        if let Some(flyout) = self.flyout.get() {
            flyout.drag_ended();
        }
        target
    }

    /// The mouse rests on a tray icon: let its app know, and say what it is.
    pub fn rest_on_tray(&self, icon: &tray::TrayIcon, anchor: Rect, m: Monitor) {
        self.hover_tray(icon, true);
        if !icon.own_popup() {
            self.tip(&icon.tip, anchor, m);
        }
    }

    pub fn hover_tray(&self, icon: &tray::TrayIcon, over: bool) {
        let (x, y) = window::cursor();
        let messages = tray::hover_messages(icon, over, x, y);
        shell::send_tray_hover(icon.hwnd, icon.callback, &messages);
    }

    pub fn tip(&self, text: &str, anchor: Rect, m: Monitor) {
        if let Some(bubble) = self.bubble.get() {
            bubble.tip(text, anchor, m);
        }
    }

    pub fn hide_tip(&self) {
        if let Some(bubble) = self.bubble.get() {
            bubble.hide();
        }
    }

    pub fn click_tray(&self, icon: &tray::TrayIcon, click: Click) {
        let (x, y) = window::cursor();
        let messages = tray::click_messages(icon, click, x, y);
        shell::send_tray_click(icon.hwnd, icon.callback, &messages);
    }
}

/// Notifications, volume, Wi-Fi and everything else that arrives by message.
impl App {
    pub fn audio(&self, command: audio::Command) {
        let _ = self.audio_commands.send(command);
    }

    pub fn wifi(&self, command: wlan::Command) {
        let _ = self.wifi_commands.send(command);
    }

    pub fn flight(&self, command: flight::Command) {
        let _ = self.flight_commands.send(command);
    }

    pub fn bluetooth(&self, command: bluetooth::Command) {
        let _ = self.bluetooth_commands.send(command);
    }

    pub fn battery(&self, command: battery::Command) {
        let _ = self.battery_commands.send(command);
    }

    /// Only ask devices about their batteries if somebody wants to know.
    fn watch_batteries(&self) {
        let on = self.settings.get().bar_status.shows(status::Part::Battery);
        self.battery(battery::Command::Watch(on));
    }

    pub fn calendar(&self, command: calendars::Command) {
        let _ = self.calendar_commands.send(command);
    }

    pub fn notify(&self, app: &str, title: &str, body: &str) {
        let time = local_now().time;
        let shown = self
            .notifications
            .borrow_mut()
            .push(app, title, body, &time);
        if let (Some(item), Some(toasts)) = (shown, self.toasts.get()) {
            toasts.show(item);
        }
        self.notifications_changed();
    }

    pub fn notifications_changed(&self) {
        self.redraw();
        if let Some(flyout) = self.flyout.get() {
            flyout.refresh(Content::Notifications);
        }
    }

    pub fn toggle_do_not_disturb(&self) {
        let on = {
            let mut n = self.notifications.borrow_mut();
            n.do_not_disturb = !n.do_not_disturb;
            n.do_not_disturb
        };
        let state = if on { "on" } else { "off" };
        let _ = self.dnd_store.save(&[state.to_string()]);
        self.notifications_changed();
    }

    fn receive(&self) {
        let mut regroup = false;
        let refresh = |content| {
            self.redraw();
            if let Some(flyout) = self.flyout.get() {
                flyout.refresh(content);
            }
        };
        for update in self.updates.try_iter() {
            match update {
                Update::Apps(list) => {
                    self.log(&format!("apps={}", list.len()));
                    self.installed.replace(list);
                    // Windows found before this may now have a better identity.
                    for w in self.windows.borrow().iter() {
                        self.job(Job::Identify(*w));
                    }
                }
                Update::Identified(window, key) => {
                    self.identities.borrow_mut().insert(window.key(), key);
                    regroup = true;
                }
                Update::Icon(key, image) => {
                    self.icons.borrow_mut().insert(key, image.map(Rc::new));
                    self.redraw();
                }
                Update::Recent(key, files) => {
                    self.recent.borrow_mut().insert(key, files);
                }
                Update::Audio(state) => {
                    self.audio.replace(state);
                    refresh(Content::Volume);
                }
                Update::Wifi(state) => {
                    self.wifi.replace(state);
                    refresh(Content::Wifi);
                }
                Update::Ethernet(state) => {
                    self.ethernet.set(state);
                    refresh(Content::Wifi);
                }
                Update::Flight(state) => {
                    self.flight.set(state);
                    refresh(Content::Wifi);
                }
                Update::Bluetooth(state) => {
                    self.bluetooth.replace(state);
                    refresh(Content::Bluetooth);
                    self.battery(battery::Command::Refresh);
                }
                Update::Batteries(all) => {
                    for b in self.battery_warnings.borrow_mut().check(&all) {
                        let body = format!("{}% left. Charge it soon.", b.percent);
                        self.notify("Battery low", &b.name, &body);
                    }
                    self.batteries.replace(all);
                    refresh(Content::Battery);
                }
                Update::Calendars(feeds) => {
                    self.calendars.replace(feeds);
                    if let Some(flyout) = self.flyout.get() {
                        flyout.calendars_changed();
                    }
                }
                Update::Toast(t) => self.notify(&t.app, &t.title, &t.body),
            }
        }
        if regroup {
            self.regroup();
        }
    }

    fn window_event(&self, code: usize, detail: isize) {
        if code != 0 && !self.hook_seen.replace(true) {
            self.log("shell hook messages arrive");
        }
        // Codes from RegisterShellHookWindow. The WinEvent hooks send zero.
        const APP_COMMAND: usize = 12;
        const FLASH: usize = 0x8006;
        match code {
            // Volume keys arrive here when no app has used them.
            APP_COMMAND => match (detail >> 16) & 0xfff {
                8 => self.audio(audio::Command::ToggleMute),
                9 => self.audio(audio::Command::Change(-2)),
                10 => self.audio(audio::Command::Change(2)),
                _ => {}
            },
            FLASH => {
                self.flashing.borrow_mut().insert(detail);
                self.schedule_refresh();
            }
            _ => self.schedule_refresh(),
        }
    }
}

impl Handler for Control {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let app = self.0.get()?;
        match message {
            Message::Timer(id) => {
                window.stop_timer(id);
                match id {
                    TIMER_CLOCK => app.tick_clock(),
                    TIMER_WINDOWS => app.refresh_windows(),
                    TIMER_REBUILD => app.rebuild_bars(),
                    TIMER_RESTORE => app.restore_placements(),
                    _ => {}
                }
                Some(0)
            }
            Message::Posted(POST_MAIL) => {
                app.receive();
                Some(0)
            }
            Message::Posted(POST_MOVED) => {
                let windows = app.windows.borrow().clone();
                app.remember_placements(&windows);
                app.make_way();
                Some(0)
            }
            Message::CopyData { kind, bytes } if kind == tray::COPYDATA_TRAY => {
                Some(isize::from(app.tray_message(bytes)))
            }
            Message::CopyData { kind, bytes } if kind == tray::COPYDATA_WHERE => {
                Some(app.tray_position(bytes).unwrap_or(0))
            }
            Message::DisplayChange => {
                app.schedule_rebuild();
                None
            }
            Message::SettingChange => {
                app.reload_theme();
                None
            }
            Message::Other { id, .. } if id == app.pins_message => {
                app.reload_pins();
                Some(0)
            }
            Message::Other { id, .. } if id == app.settings_message => {
                app.reload_settings();
                Some(0)
            }
            Message::Other { id, wparam, lparam } if id != 0 && id == app.window_event.get() => {
                app.window_event(wparam, lparam);
                Some(0)
            }
            _ => None,
        }
    }
}
