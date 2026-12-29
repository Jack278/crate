//! The launcher window: state, input and drawing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use crate_common::edit::{Move, TextField};
use crate_common::layout::{bar_rect, beside_bar, placed, Rect};
use crate_common::log::Log;
use crate_common::names::{
    Mode, OPEN_START_MESSAGE, PINS_MESSAGE, SETTINGS_MESSAGE, START_PINS, STOP_EVENT, TASKBAR_PINS,
};
use crate_common::settings::Settings;
use crate_common::store::Store;
use crate_common::tiles::{Tile, Tiles};
use crate_ui::menu::{self, At, Entry, Item as Row};
use crate_win::apps::{self, App};
use crate_win::com::Com;
use crate_win::draw::{glyph, Align, Canvas, Factory, Font, Image, Painter};
use crate_win::mailbox::{mailbox, Mail};
use crate_win::sync::Event;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, Window};
use crate_win::{clipboard, keyboard, monitor, power, process, session, shell, Result};

use crate::search::{self, Action, Command, Item};
use crate::view::{Drop, View, COLUMNS};
use crate::workers::{self, Query, ShellJob, Update};

const POST_WIN_KEY: usize = 1;
const POST_MAIL: usize = 2;
const HOTKEY_SEARCH: i32 = 1;
const HOTKEY_FILES: i32 = 2;
const HOTKEY_RUN: i32 = 3;
/// How far the mouse moves before a click becomes a drag, at 96 DPI.
const DRAG_DISTANCE: i32 = 6;
/// Asking Windows Update more often than this would be a waste.
const UPDATES_EVERY: Duration = Duration::from_secs(600);

/// Something in the window that can be clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    /// A tile or a search result.
    Item(usize),
    Back,
    Rename,
    User,
    Settings,
    Power,
}

/// A tile that can be shown, and where it is in the saved list. Apps that are
/// no longer installed stay in the list but are not shown.
#[derive(Clone)]
struct Shown {
    at: usize,
    what: What,
}

#[derive(Clone)]
enum What {
    App(App),
    Folder(String, Vec<App>),
}

struct Drag {
    from: usize,
    start: (i32, i32),
    at: (i32, i32),
    moving: bool,
}

/// How quickly typing turned into pixels, for the performance budget.
#[derive(Default)]
struct Timing {
    since: Cell<Option<Instant>>,
    frames: Cell<u32>,
    worst_ms: Cell<f64>,
    opening: Cell<bool>,
}

struct Launcher {
    factory: Factory,
    painter: Painter,
    theme: Cell<Theme>,
    view: Cell<View>,
    field: RefCell<TextField>,
    items: RefCell<Vec<Item>>,
    selected: Cell<usize>,
    /// A dangerous command waiting for its second Enter.
    confirming: Cell<bool>,
    apps: RefCell<Vec<App>>,
    pins: RefCell<Tiles>,
    /// The folder that is open, as a place in `pins`.
    folder: Cell<Option<usize>>,
    /// The new name for the open folder, while it is being typed.
    naming: RefCell<Option<TextField>>,
    hover: Cell<Option<Spot>>,
    mode: Mode,
    settings: Cell<Settings>,
    settings_message: u32,
    user: String,
    mail: Mail<Update>,
    updates_waiting: Cell<bool>,
    updates_checked: Cell<Option<Instant>>,
    pin_store: Store,
    icons: RefCell<HashMap<String, Option<Rc<Image>>>>,
    drag: RefCell<Option<Drag>>,
    files: Sender<Query>,
    shell: Sender<ShellJob>,
    updates: Receiver<Update>,
    query_number: Cell<u64>,
    open_message: u32,
    timing: Timing,
    log: Log,
}

pub fn main() {
    let log = Log::open(session::log_dir().as_deref(), "launcher");
    if let Err(e) = run(log) {
        Log::open(session::log_dir().as_deref(), "launcher").write(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

/// Passes messages on to a launcher that can only be built once its window
/// exists, because the worker threads need the window's address.
#[derive(Default)]
struct Forward(std::cell::OnceCell<Rc<Launcher>>);

impl Handler for Forward {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        self.0.get()?.message(window, message)
    }
}

fn run(log: Log) -> Result<()> {
    monitor::enable_per_monitor_dpi();
    let _com = Com::for_windows()?;
    let mode = Mode::from_args(std::env::args()).unwrap_or(Mode::Alongside);
    let factory = Factory::new()?;
    let composited = factory.composited();
    let forward = Rc::new(Forward::default());
    let window = window::create(
        "Crate.Launcher",
        Kind::Panel,
        Rect::default(),
        composited,
        forward.clone(),
    )?;

    // Icons are loaded once, at the size the sharpest monitor needs.
    let sharpest = monitor::all().iter().map(|m| m.dpi).max().unwrap_or(96);
    let (mail, updates) = mailbox(window.poster(), POST_MAIL);
    let pin_store = Store::new(session::data_dir(), START_PINS);
    let launcher = Rc::new(Launcher {
        factory,
        painter: Painter::default(),
        theme: Cell::new(Theme::current()),
        view: Cell::new(View { dpi: 96 }),
        field: RefCell::default(),
        items: RefCell::default(),
        selected: Cell::new(0),
        confirming: Cell::new(false),
        apps: RefCell::default(),
        pins: RefCell::new(Tiles::from_lines(&pin_store.load())),
        folder: Cell::new(None),
        naming: RefCell::default(),
        hover: Cell::new(None),
        mode,
        settings: Cell::new(session::settings()),
        settings_message: window::registered_message(SETTINGS_MESSAGE),
        user: std::env::var("USERNAME").unwrap_or_else(|_| "Account".into()),
        mail: mail.clone(),
        updates_waiting: Cell::new(false),
        updates_checked: Cell::new(None),
        pin_store,
        icons: RefCell::default(),
        drag: RefCell::default(),
        files: workers::files(mail.clone()),
        shell: workers::shell(mail, View { dpi: sharpest }.px(32)),
        updates,
        query_number: Cell::new(0),
        open_message: window::registered_message(OPEN_START_MESSAGE),
        timing: Timing::default(),
        log,
    });
    let _ = forward.0.set(launcher.clone());
    window::dark_menus(launcher.theme.get().dark);
    let _ = launcher.shell.send(ShellJob::LoadApps);
    launcher.search_files("");

    match mode {
        Mode::Shell => {
            keyboard::watch_win_key(window.poster(), POST_WIN_KEY);
            for (id, key) in [(HOTKEY_FILES, 'E'), (HOTKEY_RUN, 'R')] {
                if let Err(e) = window.register_win_hotkey(id, key) {
                    launcher.log.write(&format!("Win+{key} unavailable: {e}"));
                }
            }
        }
        // Explorer has the Win key, so use the PowerToys Run shortcut.
        Mode::Alongside => {}
    }
    if let Err(e) = window.register_alt_space(HOTKEY_SEARCH) {
        launcher.log.write(&format!("Alt+Space unavailable: {e}"));
    }
    launcher.log.write("trace launcher_warm");
    window::run()
}

impl Launcher {
    fn toggle(&self, window: &Window) {
        if window.is_visible() {
            self.close(window);
        } else {
            self.open(window);
        }
    }

    fn open(&self, window: &Window) {
        self.timing.since.set(Some(Instant::now()));
        self.timing.opening.set(true);
        let (x, y) = window::cursor();
        let monitors = monitor::all();
        let Some(m) = monitors
            .iter()
            .find(|m| m.area.contains(x, y))
            .or(monitors.first())
        else {
            return;
        };
        let view = View { dpi: m.dpi };
        self.view.set(view);
        // Next to the bar, never under it.
        let settings = self.settings.get();
        let free = match self.mode {
            Mode::Shell => m.work,
            Mode::Alongside => {
                let bar = bar_rect(m.work, m.dpi, &settings);
                beside_bar(m.work, bar, settings.bar_edge)
            }
        };
        self.field.replace(TextField::default());
        self.folder.set(None);
        self.hover.set(None);
        self.changed(window);
        window.show_at(placed(free, view.size(), settings.start, view.px(12)));
        window.focus();
        let checked = self.updates_checked.get();
        if checked.is_none_or(|t| t.elapsed() > UPDATES_EVERY) {
            self.updates_checked.set(Some(Instant::now()));
            workers::check_updates(self.mail.clone());
        }
    }

    fn close(&self, window: &Window) {
        self.finish_naming(true);
        self.drag.take();
        window.hide();
        if self.timing.frames.get() > 0 {
            self.log.write(&format!(
                "trace typing frames={} worst={:.1}ms",
                self.timing.frames.take(),
                self.timing.worst_ms.take()
            ));
        }
    }

    fn query(&self) -> String {
        self.field.borrow().text()
    }

    fn search_files(&self, text: &str) {
        let s = self.settings.get();
        if !text.is_empty() && !s.search_files && !s.search_folders {
            return;
        }
        let number = self.query_number.get() + 1;
        self.query_number.set(number);
        // Ask for more when some of the answers will be left out.
        let all = s.search_files && s.search_folders;
        let _ = self.files.send(Query {
            number,
            text: text.to_string(),
            most: if all { search::MOST } else { search::MOST * 4 },
        });
    }

    fn instant(&self, text: &str) -> Vec<Item> {
        search::instant(text, &self.apps.borrow(), self.updates_waiting.get())
    }

    /// The text changed: search again.
    fn changed(&self, window: &Window) {
        if self.timing.since.get().is_none() {
            self.timing.since.set(Some(Instant::now()));
        }
        let text = self.query();
        self.items.replace(self.instant(&text));
        self.selected.set(0);
        self.confirming.set(false);
        self.search_files(&text);
        window.redraw();
    }

    /// The tiles on screen: everything pinned, or what is in the open folder.
    fn shown(&self) -> Vec<Shown> {
        let apps = self.apps.borrow();
        let pins = self.pins.borrow();
        let find = |id: &String| apps.iter().find(|a| &a.id == id).cloned();
        let one = |(at, id)| {
            let what = What::App(find(id)?);
            Some(Shown { at, what })
        };
        let most = self.view.get().tiles();
        match self.folder.get().and_then(|f| pins.folder(f)) {
            Some((_, inside)) => inside
                .iter()
                .enumerate()
                .filter_map(one)
                .take(most)
                .collect(),
            None => pins
                .list()
                .iter()
                .enumerate()
                .filter_map(|(at, tile)| match tile {
                    Tile::App(id) => one((at, id)),
                    Tile::Folder { name, apps } => {
                        let inside = apps.iter().filter_map(find).collect();
                        let what = What::Folder(name.clone(), inside);
                        Some(Shown { at, what })
                    }
                })
                .take(most)
                .collect(),
        }
    }

    fn open_folder(&self, window: &Window, folder: Option<usize>) {
        self.finish_naming(true);
        self.folder.set(folder);
        self.selected.set(0);
        window.redraw();
    }

    fn start_naming(&self, window: &Window) {
        let name = self.folder.get().and_then(|f| {
            let pins = self.pins.borrow();
            pins.folder(f).map(|(name, _)| name.to_string())
        });
        if let Some(name) = name {
            let mut field = TextField::new(&name);
            field.select_all();
            self.naming.replace(Some(field));
            window.redraw();
        }
    }

    fn finish_naming(&self, keep: bool) {
        let field = self.naming.take();
        if let (Some(field), Some(folder), true) = (field, self.folder.get(), keep) {
            self.pins.borrow_mut().rename(folder, &field.text());
            self.save_pins();
        }
    }

    fn save_pins(&self) {
        if let Err(e) = self.pin_store.save(&self.pins.borrow().to_lines()) {
            self.log.write(&format!("could not save pins: {e}"));
        }
    }

    fn receive(&self, window: &Window) {
        for update in self.updates.try_iter() {
            match update {
                Update::Apps(apps) => {
                    self.log.write(&format!("apps={}", apps.len()));
                    if !self.pin_store.exists() {
                        self.pins.replace(Tiles::from_lines(&first_pins(&apps)));
                    }
                    self.apps.replace(apps);
                }
                Update::Icon(address, image) => {
                    self.icons.borrow_mut().insert(address, image.map(Rc::new));
                }
                Update::Waiting(waiting) => self.updates_waiting.set(waiting),
                Update::Files(number, mut found) => {
                    if number == self.query_number.get() {
                        let text = self.query();
                        let s = self.settings.get();
                        found.retain(|f| {
                            if f.directory {
                                s.search_folders
                            } else {
                                s.search_files
                            }
                        });
                        let items = self.instant(&text);
                        let items = search::with_files(items, found);
                        // Keep the same item selected if the user has moved.
                        let selected = self.items.borrow().get(self.selected.get()).cloned();
                        let at = items
                            .iter()
                            .position(|i| Some(&i.action) == selected.as_ref().map(|s| &s.action));
                        if self.selected.get() > 0 {
                            self.selected.set(at.unwrap_or(0));
                        }
                        self.items.replace(items);
                    }
                }
            }
        }
        if window.is_visible() {
            window.redraw();
        }
    }

    /// The icon at an address, or `None` while it loads.
    fn icon(&self, address: &str) -> Option<Rc<Image>> {
        if let Some(known) = self.icons.borrow().get(address) {
            return known.clone();
        }
        // Remember that it was asked for, so that it is only asked for once.
        let mut icons = self.icons.borrow_mut();
        if icons.len() > 2_000 {
            icons.clear();
        }
        icons.insert(address.to_string(), None);
        let _ = self.shell.send(ShellJob::Icon(address.to_string()));
        None
    }

    fn activate(&self, window: &Window, index: usize) {
        if self.field.borrow().is_empty() {
            match self.shown().get(index).cloned() {
                Some(Shown {
                    what: What::App(app),
                    ..
                }) => {
                    self.close(window);
                    workers::detached(move || apps::launch(&app, &[]));
                }
                Some(folder) => self.open_folder(window, Some(folder.at)),
                None => {}
            }
            return;
        }
        let Some(item) = self.items.borrow().get(index).cloned() else {
            return;
        };
        if let Action::Run(command) = &item.action {
            if command.needs_confirming() && !self.confirming.replace(true) {
                self.selected.set(index);
                return window.redraw();
            }
        }
        self.close(window);
        match item.action {
            Action::Launch(app) => workers::detached(move || apps::launch(&app, &[])),
            Action::OpenFile(path) => workers::detached(move || shell::open(&path)),
            Action::OpenPage(page) => workers::detached(move || shell::open(page)),
            Action::Copy(text) => {
                let _ = clipboard::write(window, &text);
            }
            Action::Run(command) => self.run_command(command),
        }
    }

    fn run_command(&self, command: Command) {
        let result = match command {
            Command::Lock => power::lock(),
            Command::Sleep => power::sleep(),
            Command::SignOut => power::sign_out(),
            Command::Restart => power::restart(),
            Command::ShutDown => power::shut_down(),
            Command::UpdateAndRestart => power::update_and_restart(),
            Command::UpdateAndShutDown => power::update_and_shut_down(),
            Command::CrateSettings => {
                workers::detached(|| process::open_settings("appearance"));
                Ok(())
            }
            Command::TaskManager => {
                workers::detached(|| shell::open("taskmgr.exe"));
                Ok(())
            }
            Command::LeaveCrate => {
                Event::signal_existing(STOP_EVENT);
                Ok(())
            }
        };
        if let Err(e) = result {
            self.log.write(&format!("{command:?} failed: {e}"));
        }
    }

    /// The menu for an app or a file. `tile` is set for something pinned.
    fn item_menu(
        &self,
        window: &Window,
        tile: Option<usize>,
        app: Option<App>,
        path: Option<String>,
    ) {
        enum Choice {
            Pin(String),
            Unpin(String),
            PinToTaskbar(String),
            NewFolder(usize),
            Join(usize, usize),
            TakeOut(usize, usize),
            Administrator(String),
            Location(String),
        }
        let row = |text: &str, glyph, choice| -> Entry<Choice> {
            Row::new(text, choice).glyph(glyph).into()
        };
        let mut rows = Vec::new();
        match (tile, self.folder.get()) {
            (Some(at), Some(folder)) => {
                rows.push(row(
                    "Move out of folder",
                    glyph::UPWARD,
                    Choice::TakeOut(folder, at),
                ));
                rows.push(Entry::Line);
            }
            (Some(at), None) => {
                rows.push(row("New folder", glyph::NEW_FOLDER, Choice::NewFolder(at)));
                for (i, tile) in self.pins.borrow().list().iter().enumerate() {
                    if let Tile::Folder { name, .. } = tile {
                        rows.push(row(
                            &format!("Move to {name}"),
                            glyph::FOLDER,
                            Choice::Join(at, i),
                        ));
                    }
                }
                rows.push(Entry::Line);
            }
            (None, _) => {}
        }
        if let Some(app) = &app {
            let id = app.id.clone();
            rows.push(if self.pins.borrow().contains(&id) {
                row("Unpin from Start", glyph::UNPIN, Choice::Unpin(id.clone()))
            } else {
                row("Pin to Start", glyph::PIN, Choice::Pin(id.clone()))
            });
            rows.push(row(
                "Pin to taskbar",
                glyph::TASKBAR,
                Choice::PinToTaskbar(id),
            ));
        }
        let program = app.and_then(|a| a.program);
        if let Some(program) = &program {
            let choice = Choice::Administrator(program.clone());
            rows.push(row("Run as administrator", glyph::SHIELD, choice));
        }
        if let Some(path) = path.or(program) {
            rows.push(row(
                "Open file location",
                glyph::FOLDER,
                Choice::Location(path),
            ));
        }
        let Some(choice) = self.menu(window, rows) else {
            return;
        };
        match choice {
            Choice::Pin(id) => self.pins.borrow_mut().pin(&id),
            Choice::Unpin(id) => {
                let before = self.pins.borrow().list().len();
                self.pins.borrow_mut().unpin(&id);
                // The open folder went with its last app.
                if self.pins.borrow().list().len() != before {
                    self.folder.set(None);
                }
            }
            Choice::NewFolder(at) => {
                self.pins.borrow_mut().wrap(at);
                self.open_folder(window, Some(at));
                self.start_naming(window);
            }
            Choice::Join(at, folder) => {
                self.pins.borrow_mut().combine(at, folder);
            }
            Choice::TakeOut(folder, at) => {
                if !self.pins.borrow_mut().take_out(folder, at) {
                    self.folder.set(None);
                }
            }
            Choice::PinToTaskbar(id) => {
                let store = Store::new(session::data_dir(), TASKBAR_PINS);
                let mut pins = store.load();
                if !pins.contains(&id) {
                    pins.push(id);
                    if store.save(&pins).is_ok() {
                        window::broadcast(window::registered_message(PINS_MESSAGE));
                    }
                }
                return;
            }
            Choice::Administrator(program) => {
                self.close(window);
                return workers::detached(move || shell::open_as_administrator(&program));
            }
            Choice::Location(path) => {
                self.close(window);
                return workers::detached(move || process::open_files(&["--select", &path]));
            }
        }
        self.save_pins();
        window.redraw();
    }

    fn folder_menu(&self, window: &Window, at: usize) {
        enum Choice {
            Open,
            Rename,
            Ungroup,
        }
        let row = |text: &str, glyph, choice| -> Entry<Choice> {
            Row::new(text, choice).glyph(glyph).into()
        };
        let rows = vec![
            row("Open", glyph::FOLDER, Choice::Open),
            row("Rename", glyph::RENAME, Choice::Rename),
            Entry::Line,
            row("Ungroup", glyph::VIEW, Choice::Ungroup),
        ];
        match self.menu(window, rows) {
            Some(Choice::Open) => self.open_folder(window, Some(at)),
            Some(Choice::Rename) => {
                self.open_folder(window, Some(at));
                self.start_naming(window);
            }
            Some(Choice::Ungroup) => {
                self.pins.borrow_mut().ungroup(at);
                self.save_pins();
                window.redraw();
            }
            None => {}
        }
    }

    fn menu<T: 'static>(&self, window: &Window, rows: Vec<Entry<T>>) -> Option<T> {
        menu::show(&self.factory, self.theme.get(), window, At::Mouse, rows)
    }

    fn user_menu(&self, window: &Window) {
        enum Choice {
            Run(Command),
            Account,
        }
        let row = |text: &str, glyph, choice| -> Entry<Choice> {
            Row::new(text, choice).glyph(glyph).into()
        };
        let rows = vec![
            row("Account settings", glyph::USER, Choice::Account),
            Entry::Line,
            row("Lock", glyph::LOCK, Choice::Run(Command::Lock)),
            row("Sign out", glyph::SIGN_OUT, Choice::Run(Command::SignOut)),
        ];
        if let Some(choice) = self.menu(window, rows) {
            self.close(window);
            match choice {
                Choice::Run(command) => self.run_command(command),
                Choice::Account => workers::detached(|| shell::open("ms-settings:yourinfo")),
            }
        }
    }

    fn power_menu(&self, window: &Window) {
        let row = |text: &str, glyph, command| -> Entry<Command> {
            Row::new(text, command).glyph(glyph).into()
        };
        let mut rows = vec![
            row("Lock", glyph::LOCK, Command::Lock),
            row("Sleep", glyph::SLEEP, Command::Sleep),
            row("Sign out", glyph::SIGN_OUT, Command::SignOut),
            Entry::Line,
        ];
        if self.updates_waiting.get() {
            rows.push(row(
                "Update and shut down",
                glyph::UPDATE,
                Command::UpdateAndShutDown,
            ));
            rows.push(row(
                "Update and restart",
                glyph::UPDATE,
                Command::UpdateAndRestart,
            ));
        }
        rows.push(row("Shut down", glyph::POWER, Command::ShutDown));
        rows.push(row("Restart", glyph::RESTART, Command::Restart));
        if let Some(command) = self.menu(window, rows) {
            self.close(window);
            self.run_command(command);
        }
    }

    fn count(&self) -> usize {
        if self.field.borrow().is_empty() {
            self.shown().len()
        } else {
            self.items.borrow().len()
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let view = self.view.get();
        if self.field.borrow().is_empty() {
            view.tile_at(x, y, self.count())
        } else {
            view.row_at(x, y, self.count())
        }
    }

    fn spot(&self, x: i32, y: i32) -> Option<Spot> {
        let view = self.view.get();
        let folder = self.field.borrow().is_empty() && self.folder.get().is_some();
        let fixed = [
            (view.user(), Spot::User, true),
            (view.settings(), Spot::Settings, true),
            (view.power(), Spot::Power, true),
            (view.back(), Spot::Back, folder),
            (view.rename(), Spot::Rename, folder),
            (view.folder_name(), Spot::Rename, folder),
        ];
        fixed
            .iter()
            .find(|(area, _, there)| *there && area.contains(x, y))
            .map(|(_, spot, _)| *spot)
            .or_else(|| self.at(x, y).map(Spot::Item))
    }

    fn click(&self, window: &Window, spot: Spot) {
        match spot {
            Spot::Item(i) => self.activate(window, i),
            Spot::Back => self.open_folder(window, None),
            Spot::Rename => self.start_naming(window),
            Spot::User => self.user_menu(window),
            Spot::Power => self.power_menu(window),
            Spot::Settings => {
                self.close(window);
                self.run_command(Command::CrateSettings);
            }
        }
    }

    fn select(&self, window: &Window, index: usize) {
        if self.selected.replace(index) != index {
            self.confirming.set(false);
            window.redraw();
        }
    }

    fn step(&self, window: &Window, by: isize) {
        let count = self.count();
        if count > 0 {
            let at = self.selected.get() as isize + by;
            self.select(window, at.clamp(0, count as isize - 1) as usize);
        }
    }

    /// Keys while a folder is being named.
    fn naming_key(&self, window: &Window, key: Key, ctrl: bool, shift: bool) -> Option<isize> {
        match key {
            Key::Enter => self.finish_naming(true),
            Key::Escape => self.finish_naming(false),
            _ => {
                let mut naming = self.naming.borrow_mut();
                let field = naming.as_mut()?;
                match key {
                    Key::Backspace => field.backspace(ctrl),
                    Key::Delete => field.delete(ctrl),
                    Key::Left if ctrl => field.go(Move::WordLeft, shift),
                    Key::Left => field.go(Move::Left, shift),
                    Key::Right if ctrl => field.go(Move::WordRight, shift),
                    Key::Right => field.go(Move::Right, shift),
                    Key::Home => field.go(Move::Home, shift),
                    Key::End => field.go(Move::End, shift),
                    Key::Letter('A') if ctrl => field.select_all(),
                    _ => return None,
                }
            }
        }
        window.redraw();
        Some(0)
    }

    fn key(&self, window: &Window, key: Key, ctrl: bool, shift: bool) -> Option<isize> {
        if self.naming.borrow().is_some() {
            return self.naming_key(window, key, ctrl, shift);
        }
        let grid = self.field.borrow().is_empty();
        match key {
            Key::Escape if !grid => {
                self.field.replace(TextField::default());
                self.changed(window);
            }
            Key::Escape if self.folder.get().is_some() => self.open_folder(window, None),
            Key::Escape => self.close(window),
            Key::F2 if grid => self.start_naming(window),
            Key::Enter => self.activate(window, self.selected.get()),
            Key::Down if grid => self.step(window, COLUMNS as isize),
            Key::Up if grid => self.step(window, -(COLUMNS as isize)),
            Key::Left if grid => self.step(window, -1),
            Key::Right if grid => self.step(window, 1),
            Key::Down => self.step(window, 1),
            Key::Up => self.step(window, -1),
            Key::Tab => self.step(window, if shift { -1 } else { 1 }),
            Key::Backspace => return self.edit(window, |f| f.backspace(ctrl)),
            Key::Delete => return self.edit(window, |f| f.delete(ctrl)),
            Key::Left | Key::Right | Key::Home | Key::End => {
                let to = match (key, ctrl) {
                    (Key::Left, false) => Move::Left,
                    (Key::Left, true) => Move::WordLeft,
                    (Key::Right, false) => Move::Right,
                    (Key::Right, true) => Move::WordRight,
                    (Key::Home, _) => Move::Home,
                    _ => Move::End,
                };
                self.field.borrow_mut().go(to, shift);
                window.redraw();
            }
            Key::Menu => {
                let index = self.selected.get();
                self.menu_for(window, index);
            }
            Key::Letter('A') if ctrl => {
                self.field.borrow_mut().select_all();
                window.redraw();
            }
            Key::Letter(c @ ('C' | 'X')) if ctrl => {
                let selected = self.field.borrow().selected();
                if !selected.is_empty() {
                    let _ = clipboard::write(window, &selected);
                    if c == 'X' {
                        return self.edit(window, |f| f.insert(""));
                    }
                }
            }
            Key::Letter('V') if ctrl => {
                if let Some(text) = clipboard::read(window) {
                    // Nobody searches for a whole document.
                    let text: String = text.chars().take(300).collect();
                    return self.edit(window, |f| f.insert(&text));
                }
            }
            _ => return None,
        }
        Some(0)
    }

    fn edit(&self, window: &Window, change: impl FnOnce(&mut TextField)) -> Option<isize> {
        change(&mut self.field.borrow_mut());
        self.changed(window);
        Some(0)
    }

    fn menu_for(&self, window: &Window, index: usize) {
        if self.field.borrow().is_empty() {
            match self.shown().get(index).cloned() {
                Some(Shown {
                    at,
                    what: What::App(app),
                }) => self.item_menu(window, Some(at), Some(app), None),
                Some(folder) => self.folder_menu(window, folder.at),
                None => {}
            }
            return;
        }
        let action = self.items.borrow().get(index).map(|i| i.action.clone());
        match action {
            Some(Action::Launch(app)) => self.item_menu(window, None, Some(app), None),
            Some(Action::OpenFile(path)) => self.item_menu(window, None, None, Some(path)),
            _ => {}
        }
    }

    fn drag_to(&self, window: &Window, x: i32, y: i32) {
        let mut drag = self.drag.borrow_mut();
        let Some(d) = drag.as_mut() else { return };
        let far = self.view.get().px(DRAG_DISTANCE);
        d.moving |= (x - d.start.0).abs() > far || (y - d.start.1).abs() > far;
        d.at = (x, y);
        if d.moving {
            window.redraw();
        }
    }

    /// What letting go here would do. Folders do not go inside folders.
    fn landing(&self, shown: &[Shown], drag: &Drag, (x, y): (i32, i32)) -> Option<Drop> {
        let is_app = matches!(shown.get(drag.from)?.what, What::App(_));
        let join = is_app && self.folder.get().is_none();
        let landing = self.view.get().drop_at(x, y, shown.len(), join)?;
        (landing != Drop::Onto(drag.from)).then_some(landing)
    }

    fn drop_tile(&self, window: &Window, x: i32, y: i32) {
        let Some(drag) = self.drag.take() else { return };
        window.release_mouse();
        if !drag.moving {
            return self.activate(window, drag.from);
        }
        let shown = self.shown();
        let Some(moved) = shown.get(drag.from) else {
            return;
        };
        let folder = self.folder.get();
        if folder.is_some() && self.view.get().folder_bar().contains(x, y) {
            let stays = folder.is_some_and(|f| self.pins.borrow_mut().take_out(f, moved.at));
            if !stays {
                self.folder.set(None);
            }
            self.save_pins();
            return window.redraw();
        }
        match self.landing(&shown, &drag, (x, y)) {
            Some(Drop::Gap(gap)) => {
                // Gaps count what is shown, the list counts what is saved.
                let last = shown.last().map_or(0, |s| s.at + 1);
                let gap = shown.get(gap).map_or(last, |s| s.at);
                let mut pins = self.pins.borrow_mut();
                match folder {
                    Some(f) => pins.shift_inside(f, moved.at, gap),
                    None => pins.shift(moved.at, gap),
                }
            }
            Some(Drop::Onto(onto)) => {
                let onto = shown[onto].at;
                let made = self.pins.borrow_mut().combine(moved.at, onto);
                if let Some((folder, true)) = made {
                    // Something just made needs a name.
                    self.open_folder(window, Some(folder));
                    self.start_naming(window);
                }
            }
            None => {}
        }
        self.save_pins();
        window.redraw();
    }

    fn paint(&self, window: &Window) {
        let theme = self.theme.get();
        let view = self.view.get();
        let result = self
            .painter
            .paint(&self.factory, window, view.dpi, theme.panel, |c| {
                self.draw(c, &view, &theme);
            });
        if let Err(e) = result {
            return self.log.write(&format!("frame failed: {e}"));
        }
        if let Some(since) = self.timing.since.take() {
            let ms = since.elapsed().as_secs_f64() * 1e3;
            if self.timing.opening.replace(false) {
                self.log.write(&format!("trace launcher_shown {ms:.1}ms"));
            } else {
                self.timing.frames.set(self.timing.frames.get() + 1);
                self.timing.worst_ms.set(self.timing.worst_ms.get().max(ms));
            }
        }
    }

    fn draw(&self, c: &Canvas, view: &View, theme: &Theme) {
        let px = |v| view.px(v);
        let radius = px(6) as f32;
        let input = view.input();
        c.fill(input, radius, theme.field);
        let icon = Rect {
            right: input.left + px(48),
            ..input
        };
        c.text(glyph::SEARCH, icon, Align::Centre, Font::Icon, theme.muted);

        let field = self.field.borrow();
        let text = Rect {
            left: input.left + px(48),
            right: input.right - px(12),
            ..input
        };
        let caret = c.width(&field.before(field.cursor()), Font::Large);
        // Long text scrolls so that the caret stays in view.
        let shift = (caret - text.width() + px(2)).max(0);
        c.clip(text, || {
            let line = Rect {
                left: text.left - shift,
                right: text.left - shift + px(8_000),
                ..text
            };
            let selection = field.selection();
            if !selection.is_empty() {
                let from = c.width(&field.before(selection.start), Font::Large);
                let to = c.width(&field.before(selection.end), Font::Large);
                let area = Rect {
                    left: line.left + from,
                    right: line.left + to,
                    top: line.top + px(14),
                    bottom: line.bottom - px(14),
                };
                c.fill(area, 0.0, theme.accent.fade(0.45));
            }
            if field.is_empty() {
                let hint = "Search apps, files and settings";
                c.text(hint, line, Align::Left, Font::Large, theme.muted);
            } else {
                c.text(&field.text(), line, Align::Left, Font::Large, theme.text);
            }
            let caret = Rect {
                left: line.left + caret,
                right: line.left + caret + px(2).max(1),
                top: line.top + px(14),
                bottom: line.bottom - px(14),
            };
            c.fill(caret, 0.0, theme.accent);
        });

        if field.is_empty() {
            self.draw_tiles(c, view, theme);
        } else {
            self.draw_items(c, view, theme);
        }
        self.draw_footer(c, view, theme);
    }

    fn draw_footer(&self, c: &Canvas, view: &View, theme: &Theme) {
        let px = |v| view.px(v);
        let footer = view.footer();
        c.fill(footer, 0.0, theme.hover);
        let button = |area: Rect, spot| {
            if self.hover.get() == Some(spot) {
                c.fill(area, px(6) as f32, theme.active);
            }
        };
        let user = view.user();
        button(user, Spot::User);
        let icon = Rect {
            right: user.left + px(40),
            ..user
        };
        c.text(glyph::USER, icon, Align::Centre, Font::Icon, theme.text);
        let name = Rect {
            left: icon.right + px(4),
            right: user.right - px(8),
            ..user
        };
        c.text(&self.user, name, Align::Left, Font::Normal, theme.text);
        for (area, spot, symbol) in [
            (view.settings(), Spot::Settings, glyph::SETTINGS),
            (view.power(), Spot::Power, glyph::POWER),
        ] {
            button(area, spot);
            c.text(symbol, area, Align::Centre, Font::Icon, theme.text);
        }
        if self.updates_waiting.get() {
            let power = view.power();
            let dot = Rect {
                left: power.right - px(13),
                right: power.right - px(6),
                top: power.top + px(6),
                bottom: power.top + px(13),
            };
            c.fill(dot, px(4) as f32, theme.accent);
        }
    }

    fn draw_items(&self, c: &Canvas, view: &View, theme: &Theme) {
        let px = |v| view.px(v);
        for (i, item) in self.items.borrow().iter().enumerate() {
            let row = view.row(i);
            let selected = i == self.selected.get();
            if selected {
                c.fill(row, px(6) as f32, theme.active);
                let mark = Rect {
                    left: row.left,
                    right: row.left + px(3),
                    top: row.top + px(16),
                    bottom: row.bottom - px(16),
                };
                c.fill(mark, px(1) as f32, theme.accent);
            }
            let size = px(32);
            let icon = Rect {
                left: row.left + px(12),
                right: row.left + px(12) + size,
                top: row.top + (row.height() - size) / 2,
                bottom: row.top + (row.height() + size) / 2,
            };
            match item.icon.as_deref().and_then(|a| self.icon(a)) {
                Some(image) => c.image(&image, icon, 1.0),
                None => c.text(item.glyph, icon, Align::Centre, Font::Icon, theme.muted),
            }
            let middle = row.top + row.height() / 2;
            let text = Rect {
                left: icon.right + px(14),
                right: row.right - px(12),
                ..row
            };
            let title = Rect {
                top: row.top + px(6),
                bottom: middle + px(2),
                ..text
            };
            let detail = Rect {
                top: middle,
                bottom: row.bottom - px(6),
                ..text
            };
            c.text(&item.title, title, Align::Left, Font::Normal, theme.text);
            let (words, colour) = if selected && self.confirming.get() {
                ("Press Enter again to confirm", theme.accent)
            } else {
                (item.detail.as_str(), theme.muted)
            };
            c.text(words, detail, Align::Left, Font::Small, colour);
        }
    }

    /// The row above the tiles: a heading, or the open folder's name.
    fn draw_heading(&self, c: &Canvas, view: &View, theme: &Theme, empty: bool, dragging: bool) {
        let px = |v| view.px(v);
        let pins = self.pins.borrow();
        let Some((name, _)) = self.folder.get().and_then(|f| pins.folder(f)) else {
            let heading = if self.apps.borrow().is_empty() {
                "Loading apps"
            } else if empty {
                "Right-click an app in the results to pin it here"
            } else {
                "Pinned"
            };
            let area = view.heading();
            return c.text(heading, area, Align::Left, Font::Strong, theme.text);
        };
        if dragging {
            let bar = view.folder_bar();
            let at = self.drag.borrow().as_ref().map_or((0, 0), |d| d.at);
            let over = bar.contains(at.0, at.1);
            let fill = theme.accent.fade(if over { 0.35 } else { 0.15 });
            c.fill(bar, px(6) as f32, fill);
            c.outline(bar, px(6) as f32, px(1) as f32, theme.accent);
            let words = "Drop here to move out of the folder";
            return c.text(words, bar, Align::Centre, Font::Normal, theme.text);
        }
        for (area, spot, symbol) in [
            (view.back(), Spot::Back, glyph::BACK),
            (view.rename(), Spot::Rename, glyph::RENAME),
        ] {
            if self.hover.get() == Some(spot) {
                c.fill(area, px(6) as f32, theme.active);
            }
            c.text(symbol, area, Align::Centre, Font::Icon, theme.text);
        }
        let area = view.folder_name();
        match &*self.naming.borrow() {
            None => c.text(name, area, Align::Left, Font::Strong, theme.text),
            Some(field) => {
                c.fill(area, px(6) as f32, theme.field);
                c.outline(area, px(6) as f32, px(1) as f32, theme.accent);
                let words = Rect {
                    left: area.left + px(8),
                    right: area.right - px(8),
                    ..area
                };
                let x = |at| words.left + c.width(&field.before(at), Font::Strong);
                c.clip(words, || {
                    let bar = |left: i32, right: i32| Rect {
                        left,
                        right,
                        top: area.top + px(7),
                        bottom: area.bottom - px(7),
                    };
                    let selection = field.selection();
                    if !selection.is_empty() {
                        let area = bar(x(selection.start), x(selection.end));
                        c.fill(area, 0.0, theme.accent.fade(0.45));
                    }
                    c.text(&field.text(), words, Align::Left, Font::Strong, theme.text);
                    let caret = x(field.cursor());
                    c.fill(bar(caret, caret + px(1).max(1)), 0.0, theme.accent);
                });
            }
        }
    }

    fn draw_app_icon(&self, c: &Canvas, theme: &Theme, app: &App, area: Rect, opacity: f32) {
        match self.icon(&apps::address(&app.id)) {
            Some(image) => c.image(&image, area, opacity),
            None => c.text(glyph::APP, area, Align::Centre, Font::Icon, theme.muted),
        }
    }

    fn draw_tile(
        &self,
        c: &Canvas,
        view: &View,
        what: &What,
        area: Rect,
        opacity: f32,
        names: bool,
    ) {
        let theme = &self.theme.get();
        let px = |v| view.px(v);
        // Without names the icons sit in the middle.
        let middle = !self.settings.get().start_names;
        let top = area.top + px(if middle { 28 } else { 14 });
        let square = |size: i32, top: i32| {
            let left = area.left + (area.width() - size) / 2;
            Rect {
                left,
                top,
                right: left + size,
                bottom: top + size,
            }
        };
        let name = match what {
            What::App(app) => {
                self.draw_app_icon(c, theme, app, square(px(32), top + px(4)), opacity);
                &app.name
            }
            What::Folder(name, apps) => {
                // The first four apps, small, on a plate of their own.
                let plate = square(px(42), top);
                c.fill(plate, px(8) as f32, theme.field.fade(opacity));
                for (i, app) in apps.iter().take(4).enumerate() {
                    let (column, row) = ((i % 2) as i32, (i / 2) as i32);
                    let left = plate.left + px(5) + column * px(17);
                    let top = plate.top + px(5) + row * px(17);
                    let icon = Rect {
                        left,
                        top,
                        right: left + px(15),
                        bottom: top + px(15),
                    };
                    self.draw_app_icon(c, theme, app, icon, opacity);
                }
                name
            }
        };
        if names {
            let label = Rect {
                left: area.left + px(6),
                right: area.right - px(6),
                top: top + px(44),
                bottom: area.bottom - px(8),
            };
            let colour = theme.text.fade(opacity);
            c.text(name, label, Align::Centre, Font::Small, colour);
        }
    }

    fn draw_tiles(&self, c: &Canvas, view: &View, theme: &Theme) {
        let px = |v| view.px(v);
        let shown = self.shown();
        let drag = self.drag.borrow();
        let moving = drag.as_ref().filter(|d| d.moving);
        self.draw_heading(c, view, theme, shown.is_empty(), moving.is_some());

        let landing = moving.and_then(|d| self.landing(&shown, d, d.at));
        let names = self.settings.get().start_names;
        for (i, tile) in shown.iter().enumerate() {
            let area = view.tile(i);
            let plate = area.inset(px(3));
            if landing == Some(Drop::Onto(i)) {
                c.fill(plate, px(6) as f32, theme.accent.fade(0.2));
                c.outline(plate, px(6) as f32, px(2) as f32, theme.accent);
            } else if moving.is_none() && i == self.selected.get() {
                c.fill(plate, px(6) as f32, theme.active);
            }
            let lifted = moving.is_some_and(|d| d.from == i);
            let opacity = if lifted { 0.25 } else { 1.0 };
            self.draw_tile(c, view, &tile.what, area, opacity, names);
        }
        if let Some(Drop::Gap(gap)) = landing {
            let line = view.gap(gap, shown.len());
            c.fill(line, px(1) as f32, theme.accent);
        }
        if let Some((d, tile)) = moving.and_then(|d| Some((d, shown.get(d.from)?))) {
            let home = view.tile(d.from);
            let (dx, dy) = (d.at.0 - d.start.0, d.at.1 - d.start.1);
            let area = Rect {
                left: home.left + dx,
                right: home.right + dx,
                top: home.top + dy,
                bottom: home.bottom + dy,
            };
            // The name would only cover the names underneath.
            self.draw_tile(c, view, &tile.what, area, 0.9, false);
        }
    }

    fn reload_theme(&self) {
        let theme = Theme::current();
        if self.theme.replace(theme) != theme {
            window::dark_menus(theme.dark);
        }
    }

    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Paint => self.paint(window),
            Message::Posted(POST_WIN_KEY) | Message::Hotkey(HOTKEY_SEARCH | HOTKEY_RUN) => {
                self.toggle(window);
            }
            Message::Hotkey(HOTKEY_FILES) => workers::detached(|| process::open_files(&[])),
            Message::Posted(POST_MAIL) => self.receive(window),
            Message::Other { id, .. } if id == self.open_message => self.toggle(window),
            Message::Active(false) => {
                if window.is_visible() {
                    self.close(window);
                }
            }
            Message::KeyDown { key, ctrl, shift } => return self.key(window, key, ctrl, shift),
            Message::Char(c) if self.naming.borrow().is_some() => {
                if let Some(field) = self.naming.borrow_mut().as_mut() {
                    field.insert(c.encode_utf8(&mut [0; 4]));
                }
                window.redraw();
            }
            Message::Char(c) => {
                return self.edit(window, |f| f.insert(c.encode_utf8(&mut [0; 4])));
            }
            Message::LeftDown { x, y } | Message::DoubleClick { x, y } => {
                let spot = self.spot(x, y);
                if spot != Some(Spot::Rename) {
                    self.finish_naming(true);
                    window.redraw();
                }
                if let (Some(Spot::Item(from)), true) = (spot, self.field.borrow().is_empty()) {
                    self.drag.replace(Some(Drag {
                        from,
                        start: (x, y),
                        at: (x, y),
                        moving: false,
                    }));
                    window.capture_mouse();
                }
            }
            Message::MouseMove { x, y } => {
                if self.drag.borrow().is_some() {
                    self.drag_to(window, x, y);
                } else {
                    let spot = self.spot(x, y);
                    if self.hover.replace(spot) != spot {
                        window.redraw();
                    }
                    if let Some(Spot::Item(i)) = spot {
                        self.select(window, i);
                    }
                }
            }
            Message::MouseLeave => {
                self.hover.set(None);
                window.redraw();
            }
            Message::LeftUp { x, y } => {
                if self.drag.borrow().is_some() {
                    self.drop_tile(window, x, y);
                } else if let Some(spot) = self.spot(x, y) {
                    // Tiles are handled by the drag above, even without moving.
                    let tile = matches!(spot, Spot::Item(_)) && self.field.borrow().is_empty();
                    if !tile {
                        self.click(window, spot);
                    }
                }
            }
            Message::CaptureLost => {
                if self.drag.take().is_some_and(|d| d.moving) {
                    window.redraw();
                }
            }
            Message::RightUp { x, y } => {
                if let Some(i) = self.at(x, y) {
                    self.menu_for(window, i);
                }
            }
            Message::SettingChange => {
                self.reload_theme();
                return None;
            }
            Message::Other { id, .. } if id == self.settings_message => {
                self.settings.set(session::settings());
                self.reload_theme();
            }
            _ => return None,
        }
        Some(0)
    }
}

/// Something sensible to start with, from what is installed.
fn first_pins(apps: &[App]) -> Vec<String> {
    let wanted = [
        "File Explorer",
        "Microsoft Edge",
        "Settings",
        "Terminal",
        "Notepad",
        "Calculator",
        "Visual Studio Code",
        "Google Chrome",
        "Firefox",
        "Outlook",
        "Word",
        "Excel",
    ];
    wanted
        .iter()
        .filter_map(|name| apps.iter().find(|a| a.name == *name))
        .map(|a| a.id.clone())
        .collect()
}
