//! The launcher window: state, input and drawing.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

use crate_common::edit::{Move, TextField};
use crate_common::layout::Rect;
use crate_common::log::Log;
use crate_common::names::{Mode, OPEN_START_MESSAGE, PINS_MESSAGE, STOP_EVENT, TASKBAR_PINS};
use crate_common::store::Store;
use crate_win::apps::{self, App};
use crate_win::com::Com;
use crate_win::draw::{glyph, Align, Canvas, Factory, Font, Image, Painter};
use crate_win::mailbox::mailbox;
use crate_win::sync::Event;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, Window};
use crate_win::{clipboard, keyboard, monitor, power, session, shell, Result};

use crate::search::{self, Action, Command, Item};
use crate::view::{View, COLUMNS};
use crate::workers::{self, Query, ShellJob, Update};

const POST_WIN_KEY: usize = 1;
const POST_MAIL: usize = 2;
const HOTKEY_SEARCH: i32 = 1;
const HOTKEY_FILES: i32 = 2;
const HOTKEY_RUN: i32 = 3;
/// How far the mouse moves before a click becomes a drag, at 96 DPI.
const DRAG_DISTANCE: i32 = 6;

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
    pins: RefCell<Vec<String>>,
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
    let pin_store = Store::new(session::data_dir(), "start-pins");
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
        pins: RefCell::new(pin_store.load()),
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
        let (width, height) = view.size();
        let left = m.area.left + (m.area.width() - width) / 2;
        let top = m.area.top + (m.area.height() - height).max(0) / 4;
        self.field.replace(TextField::default());
        self.changed(window);
        window.show_at(Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        });
        window.focus();
    }

    fn close(&self, window: &Window) {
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
        let number = self.query_number.get() + 1;
        self.query_number.set(number);
        let _ = self.files.send(Query {
            number,
            text: text.to_string(),
        });
    }

    /// The text changed: search again.
    fn changed(&self, window: &Window) {
        if self.timing.since.get().is_none() {
            self.timing.since.set(Some(Instant::now()));
        }
        let text = self.query();
        self.items
            .replace(search::instant(&text, &self.apps.borrow()));
        self.selected.set(0);
        self.confirming.set(false);
        self.search_files(&text);
        window.redraw();
    }

    /// Pinned apps that are still installed, in order.
    fn pinned(&self) -> Vec<App> {
        let apps = self.apps.borrow();
        let most = self.view.get().tiles();
        self.pins
            .borrow()
            .iter()
            .filter_map(|id| apps.iter().find(|a| &a.id == id).cloned())
            .take(most)
            .collect()
    }

    fn save_pins(&self) {
        if let Err(e) = self.pin_store.save(&self.pins.borrow()) {
            self.log.write(&format!("could not save pins: {e}"));
        }
    }

    fn receive(&self, window: &Window) {
        for update in self.updates.try_iter() {
            match update {
                Update::Apps(apps) => {
                    self.log.write(&format!("apps={}", apps.len()));
                    if !self.pin_store.exists() {
                        self.pins.replace(first_pins(&apps));
                    }
                    self.apps.replace(apps);
                }
                Update::Icon(address, image) => {
                    self.icons.borrow_mut().insert(address, image.map(Rc::new));
                }
                Update::Files(number, found) => {
                    if number == self.query_number.get() {
                        let text = self.query();
                        let items = search::instant(&text, &self.apps.borrow());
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
            if let Some(app) = self.pinned().get(index).cloned() {
                self.close(window);
                workers::detached(move || apps::launch(&app, &[]));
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

    fn item_menu(&self, window: &Window, app: Option<App>, path: Option<String>) {
        let pinned = app
            .as_ref()
            .is_some_and(|a| self.pins.borrow().contains(&a.id));
        let mut entries: Vec<(&str, u8)> = Vec::new();
        if app.is_some() {
            let pin = if pinned {
                "Unpin from Start"
            } else {
                "Pin to Start"
            };
            entries.extend([(pin, 0), ("Pin to taskbar", 1)]);
        }
        let program = app.as_ref().and_then(|a| a.program.clone());
        if program.is_some() {
            entries.push(("Run as administrator", 2));
        }
        let location = path.or(program.clone());
        if location.is_some() {
            entries.push(("Open file location", 3));
        }
        let labels: Vec<Option<&str>> = entries.iter().map(|e| Some(e.0)).collect();
        let Some(chosen) = window.popup_menu(&labels).and_then(|i| entries.get(i)) else {
            return;
        };
        match (chosen.1, app) {
            (0, Some(app)) => {
                let mut pins = self.pins.borrow_mut();
                if pinned {
                    pins.retain(|p| p != &app.id);
                } else {
                    pins.push(app.id);
                }
                drop(pins);
                self.save_pins();
                window.redraw();
            }
            (1, Some(app)) => {
                let store = Store::new(session::data_dir(), TASKBAR_PINS);
                let mut pins = store.load();
                if !pins.contains(&app.id) {
                    pins.push(app.id);
                    if store.save(&pins).is_ok() {
                        window::broadcast(window::registered_message(PINS_MESSAGE));
                    }
                }
            }
            (2, _) => {
                if let Some(program) = program {
                    self.close(window);
                    workers::detached(move || shell::open_as_administrator(&program));
                }
            }
            (3, _) => {
                if let Some(path) = location {
                    self.close(window);
                    workers::detached(move || {
                        shell::open_with("explorer.exe", &format!("/select,\"{path}\""))
                    });
                }
            }
            _ => {}
        }
    }

    fn count(&self) -> usize {
        if self.field.borrow().is_empty() {
            self.pinned().len()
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

    fn key(&self, window: &Window, key: Key, ctrl: bool, shift: bool) -> Option<isize> {
        let grid = self.field.borrow().is_empty();
        match key {
            Key::Escape if !grid => {
                self.field.replace(TextField::default());
                self.changed(window);
            }
            Key::Escape => self.close(window),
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
            let app = self.pinned().get(index).cloned();
            if app.is_some() {
                self.item_menu(window, app, None);
            }
            return;
        }
        let action = self.items.borrow().get(index).map(|i| i.action.clone());
        match action {
            Some(Action::Launch(app)) => self.item_menu(window, Some(app), None),
            Some(Action::OpenFile(path)) => self.item_menu(window, None, Some(path)),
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

    fn drop_tile(&self, window: &Window, x: i32, y: i32) {
        let Some(drag) = self.drag.take() else { return };
        window.release_mouse();
        if !drag.moving {
            return self.activate(window, drag.from);
        }
        let shown = self.pinned();
        if let (Some(moved), Some(target)) = (shown.get(drag.from), self.at(x, y)) {
            let mut pins = self.pins.borrow_mut();
            let to = pins.iter().position(|p| p == &shown[target].id);
            let from = pins.iter().position(|p| p == &moved.id);
            if let (Some(from), Some(to)) = (from, to) {
                let id = pins.remove(from);
                pins.insert(to, id);
            }
            drop(pins);
            self.save_pins();
        }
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
            self.draw_pins(c, view, theme);
        } else {
            self.draw_items(c, view, theme);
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

    fn draw_pins(&self, c: &Canvas, view: &View, theme: &Theme) {
        let px = |v| view.px(v);
        let pins = self.pinned();
        let heading = if self.apps.borrow().is_empty() {
            "Loading apps"
        } else if pins.is_empty() {
            "Right-click an app in the results to pin it here"
        } else {
            "Pinned"
        };
        c.text(
            heading,
            view.heading(),
            Align::Left,
            Font::Strong,
            theme.text,
        );

        let drag = self.drag.borrow();
        let moving = drag.as_ref().filter(|d| d.moving);
        let tile = |app: &App, area: Rect, opacity: f32| {
            let size = px(32);
            let left = area.left + (area.width() - size) / 2;
            let icon = Rect {
                left,
                right: left + size,
                top: area.top + px(16),
                bottom: area.top + px(16) + size,
            };
            match self.icon(&apps::address(&app.id)) {
                Some(image) => c.image(&image, icon, opacity),
                None => c.text(glyph::APP, icon, Align::Centre, Font::Icon, theme.muted),
            }
            let label = Rect {
                left: area.left + px(6),
                right: area.right - px(6),
                top: icon.bottom + px(6),
                bottom: area.bottom - px(8),
            };
            let colour = theme.text.fade(opacity);
            c.text(&app.name, label, Align::Centre, Font::Small, colour);
        };
        let target = moving.and_then(|d| view.tile_at(d.at.0, d.at.1, pins.len()));
        for (i, app) in pins.iter().enumerate() {
            let area = view.tile(i);
            if target == Some(i) || (moving.is_none() && i == self.selected.get()) {
                c.fill(area.inset(px(3)), px(6) as f32, theme.active);
            }
            let lifted = moving.is_some_and(|d| d.from == i);
            tile(app, area, if lifted { 0.25 } else { 1.0 });
        }
        if let Some((d, app)) = moving.and_then(|d| Some((d, pins.get(d.from)?))) {
            let home = view.tile(d.from);
            let (dx, dy) = (d.at.0 - d.start.0, d.at.1 - d.start.1);
            let area = Rect {
                left: home.left + dx,
                right: home.right + dx,
                top: home.top + dy,
                bottom: home.bottom + dy,
            };
            tile(app, area, 0.9);
        }
    }

    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Paint => self.paint(window),
            Message::Posted(POST_WIN_KEY) | Message::Hotkey(HOTKEY_SEARCH | HOTKEY_RUN) => {
                self.toggle(window);
            }
            Message::Hotkey(HOTKEY_FILES) => workers::detached(|| shell::open("explorer.exe")),
            Message::Posted(POST_MAIL) => self.receive(window),
            Message::Other { id, .. } if id == self.open_message => self.toggle(window),
            Message::Active(false) => {
                if window.is_visible() {
                    self.close(window);
                }
            }
            Message::KeyDown { key, ctrl, shift } => return self.key(window, key, ctrl, shift),
            Message::Char(c) => {
                return self.edit(window, |f| f.insert(c.encode_utf8(&mut [0; 4])));
            }
            Message::LeftDown { x, y } => {
                if let Some(from) = self.at(x, y) {
                    if self.field.borrow().is_empty() {
                        self.drag.replace(Some(Drag {
                            from,
                            start: (x, y),
                            at: (x, y),
                            moving: false,
                        }));
                        window.capture_mouse();
                    }
                }
            }
            Message::MouseMove { x, y } => {
                if self.drag.borrow().is_some() {
                    self.drag_to(window, x, y);
                } else if let Some(i) = self.at(x, y) {
                    self.select(window, i);
                }
            }
            Message::LeftUp { x, y } => {
                if self.drag.borrow().is_some() {
                    self.drop_tile(window, x, y);
                } else if !self.field.borrow().is_empty() {
                    if let Some(i) = self.at(x, y) {
                        self.activate(window, i);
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
                self.theme.set(Theme::current());
                return None;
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
