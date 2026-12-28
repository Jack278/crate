//! State shared by every bar, and the hidden window that feeds it.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use crate_common::clock::ms_until_next_minute;
use crate_common::layout::{bar_rect, Rect};
use crate_common::log::Log;
use crate_common::names::*;
use crate_common::tray::{self, TrayModel};
use crate_common::windows_list::merge_order;
use crate_win::draw::Factory;
use crate_win::monitor::{self, Monitor};
use crate_win::shell::{self, AppWindow};
use crate_win::sync::Event;
use crate_win::text::local_now;
use crate_win::window::{self, Handler, Kind, Message, OwnedWindow, Window};
use crate_win::{session, Result};

use crate::bar::Bar;
use crate::theme::Theme;

const TIMER_CLOCK: usize = 1;
const TIMER_WINDOWS: usize = 2;
const TIMER_REBUILD: usize = 3;
/// Window events come in bursts. One refresh this long after the first is
/// enough, and still feels immediate.
const BURST_MS: u32 = 30;

pub struct Button {
    pub window: AppWindow,
    pub title: String,
}

pub struct App {
    pub mode: Mode,
    pub factory: Factory,
    pub theme: Cell<Theme>,
    pub buttons: RefCell<Vec<Button>>,
    pub active: Cell<Option<AppWindow>>,
    pub tray: RefCell<TrayModel>,
    pub clock: RefCell<(String, String)>,
    bars: RefCell<Vec<OwnedWindow>>,
    control: OnceCell<Window>,
    window_event: Cell<u32>,
    refresh_pending: Cell<bool>,
    ready: Cell<bool>,
    log: Log,
}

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
    let mode = Mode::from_args(std::env::args()).unwrap_or(Mode::Alongside);
    let app = Rc::new(App {
        mode,
        factory: Factory::new()?,
        theme: Cell::new(Theme::current()),
        buttons: RefCell::default(),
        active: Cell::new(None),
        tray: RefCell::default(),
        clock: RefCell::default(),
        bars: RefCell::default(),
        control: OnceCell::new(),
        window_event: Cell::new(0),
        refresh_pending: Cell::new(false),
        ready: Cell::new(false),
        log,
    });

    // Only claim the tray when Explorer is not there to own it.
    let class = match mode {
        Mode::Shell => TRAY_CLASS,
        Mode::Alongside => "Crate.Taskbar",
    };
    let control = window::create(
        class,
        Kind::Hidden,
        Rect::default(),
        Rc::new(Control(app.clone())),
    )?;
    let _ = app.control.set(*control);

    match shell::watch_windows(&control) {
        Ok(id) => app.window_event.set(id),
        Err(e) => app.log.write(&format!("no window events: {e}")),
    }
    app.tick_clock();
    app.refresh_windows();
    app.rebuild_bars();

    if mode == Mode::Shell {
        if let Err(e) = shell::hide_minimised_windows() {
            app.log
                .write(&format!("minimised windows stay visible: {e}"));
        }
        // Documented signal for apps to add their tray icons again.
        window::broadcast(window::registered_message("TaskbarCreated"));
    }
    window::run()
}

impl App {
    /// Drop every bar and make one for each monitor connected now.
    fn rebuild_bars(self: &Rc<Self>) {
        self.bars.take();
        let mut bars = Vec::new();
        for m in monitor::all() {
            match self.create_bar(m) {
                Ok(bar) => bars.push(bar),
                Err(e) => self.log.write(&format!("no bar on a monitor: {e}")),
            }
        }
        self.log.write(&format!("bars={}", bars.len()));
        self.bars.replace(bars);
    }

    fn create_bar(self: &Rc<Self>, m: Monitor) -> Result<OwnedWindow> {
        let area = match self.mode {
            Mode::Shell => {
                let bar = bar_rect(m.area, m.dpi);
                monitor::set_work_area(Rect {
                    bottom: bar.top,
                    ..m.area
                })?;
                bar
            }
            // Sit on top of Explorer's taskbar space, not over it.
            Mode::Alongside => bar_rect(m.work, m.dpi),
        };
        window::create(
            "Crate.Bar",
            Kind::Bar,
            area,
            Rc::new(Bar::new(self.clone(), m)),
        )
    }

    pub fn redraw(&self) {
        for bar in self.bars.borrow().iter() {
            bar.redraw();
        }
    }

    fn start_timer(&self, id: usize, ms: u32, slack: u32) {
        if let Some(control) = self.control.get() {
            control.start_timer(id, ms, slack);
        }
    }

    /// Rebuild soon. Never do it inside a bar's own message handler.
    pub fn schedule_rebuild(&self) {
        self.start_timer(TIMER_REBUILD, 100, 0);
    }

    fn schedule_refresh(&self) {
        if !self.refresh_pending.replace(true) {
            self.start_timer(TIMER_WINDOWS, BURST_MS, 0);
        }
    }

    fn refresh_windows(&self) {
        self.refresh_pending.set(false);
        let previous: Vec<AppWindow> = self.buttons.borrow().iter().map(|b| b.window).collect();
        let current = shell::app_windows();
        let buttons = merge_order(&previous, &current)
            .into_iter()
            .map(|window| Button {
                window,
                title: window.title(),
            })
            .collect();
        self.buttons.replace(buttons);
        let front = shell::foreground();
        // Keep the last app highlighted while our own menu has the focus.
        if front.is_none_or(|w| current.contains(&w)) {
            self.active.set(front);
        }
        self.tray.borrow_mut().retain_owners(shell::window_exists);
        self.redraw();
    }

    fn tick_clock(&self) {
        let now = local_now();
        self.start_timer(
            TIMER_CLOCK,
            ms_until_next_minute(now.second, now.millisecond),
            50,
        );
        self.clock.replace((now.time, now.date));
        self.redraw();
    }

    /// Called after each frame. The first one tells the watchdog we are up.
    pub fn frame_drawn(&self) {
        if !self.ready.replace(true) {
            self.log.write("trace first_frame");
            Event::signal_existing(TASKBAR_READY_EVENT);
        }
    }

    pub fn log(&self, message: &str) {
        self.log.write(message);
    }
}

/// The hidden window. In shell mode it has the class name apps look for when
/// they add tray icons.
struct Control(Rc<App>);

impl Handler for Control {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let app = &self.0;
        match message {
            Message::Timer(id) => {
                window.stop_timer(id);
                match id {
                    TIMER_CLOCK => app.tick_clock(),
                    TIMER_WINDOWS => app.refresh_windows(),
                    TIMER_REBUILD => app.rebuild_bars(),
                    _ => {}
                }
                Some(0)
            }
            Message::CopyData { kind, bytes } if kind == tray::COPYDATA_TRAY => {
                let accepted = match tray::parse(bytes) {
                    Some(m) => app.tray.borrow_mut().apply(m),
                    None => false,
                };
                if accepted {
                    app.redraw();
                }
                Some(isize::from(accepted))
            }
            Message::DisplayChange => {
                app.schedule_rebuild();
                None
            }
            Message::SettingChange => {
                let theme = Theme::current();
                if app.theme.replace(theme) != theme {
                    app.redraw();
                }
                None
            }
            Message::Other { id, .. } if id != 0 && id == app.window_event.get() => {
                app.schedule_refresh();
                Some(0)
            }
            _ => None,
        }
    }
}
