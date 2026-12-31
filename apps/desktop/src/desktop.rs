//! The desktop windows: one per monitor, with icons on each.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use crate_common::edit::{Move, TextField};
use crate_common::files::entry;
use crate_common::files::sort::natural;
use crate_common::grid::{from_line, to_line, Cell as Slot, Grid, Grids};
use crate_common::import_icons::RECYCLE_BIN_NAME;
use crate_common::layout::{scale, Rect};
use crate_common::log::Log;
use crate_common::names::{DESKTOP_PLACES, SETTINGS_MESSAGE};
use crate_common::settings::{next_icon_size, Settings};
use crate_common::store::Store;
use crate_ui::menu::{self, At, Entry, Item};
use crate_ui::shell_rows;
use crate_win::com::Com;
use crate_win::dragdrop::{self, DropTarget, Effect};
use crate_win::draw::{glyph, Align, Canvas, Colour, Factory, Font, Image, Painter};
use crate_win::files::{self, Entry as File, Operation};
use crate_win::mailbox::{mailbox, Mail};
use crate_win::monitor::{self, Monitor};
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, OwnedWindow, Window};
use crate_win::{clipboard, icons, process, session, shell, Result};

use crate::picker::Picker;
use crate::spotlight::{self, Command, Shown};
use crate::wallpaper::{place, Wallpaper};

const POST_MAIL: usize = 1;
const POST_FILES: usize = 2;
const TIMER_REBUILD: usize = 1;
const TIMER_LIST: usize = 2;

const DRAG_DISTANCE: i32 = 5;
const RECYCLE_BIN: &str = "shell:RecycleBinFolder";
/// The icon that opens the pictures of Windows Spotlight. Not a real path.
const SPOTLIGHT: &str = "crate:spotlight";
const SPOTLIGHT_NAME: &str = "Windows Spotlight";

/// One notch of the mouse wheel.
const NOTCH: i32 = 120;

enum Job {
    /// Whether to include the Recycle Bin, and the icon of Spotlight.
    List(bool, bool),
    /// The path, and the size in pixels.
    Icon(String, i32),
    Wallpaper(String, u32, u32),
    /// A picture for the panel of Spotlight.
    Sample(String, u32, u32),
}

enum Update {
    Files(Vec<File>),
    Icon(String, i32, Option<Image>),
    Wallpaper(Option<Image>),
    Sample(String, Option<Image>),
    /// `None` while Windows is not set to Spotlight.
    Spotlight(Option<Shown>),
}

/// Icons are only loaded while `size` is still the size that is wanted.
fn worker(mail: Mail<Update>, wanted: Arc<AtomicI32>) -> Sender<Job> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_shell() else { return };
        while let Ok(job) = receive.recv() {
            mail.send(match job {
                Job::List(bin, spotlight) => Update::Files(list(bin, spotlight)),
                Job::Icon(_, size) if size != wanted.load(Ordering::Relaxed) => continue,
                Job::Icon(path, size) => {
                    let image = icons::from_path(&path, size, true);
                    Update::Icon(path, size, image)
                }
                Job::Sample(path, w, h) => {
                    let image = icons::from_picture(&path, w, h);
                    Update::Sample(path, image)
                }
                Job::Wallpaper(path, w, h) => Update::Wallpaper(icons::from_picture(&path, w, h)),
            });
        }
    });
    send
}

/// Icons that Crate makes up. There is no file to move, rename or delete.
fn is_made_up(path: &str) -> bool {
    path == RECYCLE_BIN || path == SPOTLIGHT
}

fn list(bin: bool, spotlight: bool) -> Vec<File> {
    let mut entries = Vec::new();
    if bin {
        entries.push(File {
            name: RECYCLE_BIN_NAME.into(),
            path: RECYCLE_BIN.into(),
            directory: false,
        });
    }
    if spotlight {
        entries.push(File {
            name: SPOTLIGHT_NAME.into(),
            path: SPOTLIGHT.into(),
            directory: false,
        });
    }
    for folder in files::desktop_folders() {
        entries.extend(files::list(&folder));
    }
    entries
}

#[derive(Clone, Copy, PartialEq)]
enum SortBy {
    Name,
    Type,
    Date,
    Size,
}

/// The order of the icons after sorting, as places in `items`. The Recycle Bin
/// and Spotlight come first, then folders. The newest and the largest files are on top.
fn sorted(items: &[Icon], by: SortBy) -> Vec<usize> {
    let mut keyed: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let e = &item.entry;
            let about = || std::fs::metadata(&e.path).ok();
            let number = match by {
                SortBy::Date => about()
                    .and_then(|m| {
                        m.modified()
                            .ok()?
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()
                    })
                    .map_or(0, |d| d.as_secs()),
                SortBy::Size if !e.directory => about().map_or(0, |m| m.len()),
                _ => 0,
            };
            let kind = match by {
                SortBy::Type => entry::extension(&e.name).to_lowercase(),
                _ => String::new(),
            };
            let first = (e.path != RECYCLE_BIN, e.path != SPOTLIGHT, !e.directory);
            ((first, std::cmp::Reverse(number), kind), i)
        })
        .collect();
    keyed.sort_by(|(a, i), (b, j)| {
        let names = || natural(&items[*i].label, &items[*j].label);
        a.cmp(b).then_with(names)
    });
    keyed.into_iter().map(|(_, i)| i).collect()
}

struct Icon {
    entry: File,
    /// The name without the parts that only programs care about.
    label: String,
}

fn label(entry: &File) -> String {
    let name = &entry.name;
    [".lnk", ".url"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name)
        .to_string()
}

/// The part of a monitor that icons can be in.
#[derive(Clone, Copy)]
struct Room {
    /// Free of the taskbar, measured from the corner of the monitor.
    area: Rect,
    grid: Grid,
}

impl Room {
    /// Cells share all the space there is, as in Explorer.
    fn cell(&self, slot: Slot) -> Rect {
        let part = |from: i32, size: i32, at: u16, of: u16| {
            from + (i64::from(size) * i64::from(at) / i64::from(of)) as i32
        };
        let (a, g) = (self.area, self.grid);
        Rect {
            left: part(a.left, a.width(), slot.column, g.columns),
            top: part(a.top, a.height(), slot.row, g.rows),
            right: part(a.left, a.width(), slot.column + 1, g.columns),
            bottom: part(a.top, a.height(), slot.row + 1, g.rows),
        }
    }

    fn at(&self, x: i32, y: i32) -> Slot {
        let part = |at: i32, size: i32, of: u16| {
            (i64::from(at) * i64::from(of)).div_euclid(i64::from(size.max(1))) as i32
        };
        let (a, g) = (self.area, self.grid);
        g.clamp(
            part(x - a.left, a.width(), g.columns),
            part(y - a.top, a.height(), g.rows),
        )
    }
}

struct Press {
    item: usize,
    at: (i32, i32),
    /// Clicking one of several selected icons only selects it alone once the
    /// button comes up, so that dragging them all still works.
    select_on_release: bool,
}

struct Band {
    from: (i32, i32),
    to: (i32, i32),
    keep: BTreeSet<usize>,
}

impl Band {
    fn area(&self) -> Rect {
        Rect {
            left: self.from.0.min(self.to.0),
            top: self.from.1.min(self.to.1),
            right: self.from.0.max(self.to.0),
            bottom: self.from.1.max(self.to.1),
        }
    }
}

struct Desktop {
    factory: Factory,
    theme: Cell<Theme>,
    wallpaper: RefCell<Wallpaper>,
    picture: RefCell<Option<Image>>,
    spotlight: RefCell<Option<Shown>>,
    changer: Sender<Command>,
    /// Made when it is first opened.
    picker: OnceCell<Rc<Picker>>,
    items: RefCell<Vec<Icon>>,
    slots: RefCell<Vec<Slot>>,
    saved: RefCell<HashMap<String, Slot>>,
    selected: RefCell<BTreeSet<usize>>,
    icons: RefCell<HashMap<String, Option<Rc<Image>>>>,
    /// Icons of the size before, to show until the new ones have loaded.
    old_icons: RefCell<HashMap<String, Rc<Image>>>,
    press: RefCell<Option<Press>>,
    band: RefCell<Option<Band>>,
    renaming: RefCell<Option<(usize, TextField)>>,
    /// The icon that our own drag started on. Set while files are being dragged
    /// out.
    dragging: Cell<Option<usize>>,
    /// The icon that is being moved without a file behind it. Windows cannot
    /// drag those, so they only move on the desktop.
    carrying: Cell<Option<usize>>,
    /// Where the dragged icons would land.
    landing: RefCell<Vec<Slot>>,
    /// By the number of the monitor.
    rooms: RefCell<HashMap<u16, Room>>,
    settings: Cell<Settings>,
    /// The size the worker should load icons in, in pixels.
    wanted: Arc<AtomicI32>,
    /// How far the wheel has turned since the last change of size.
    wheel: Cell<i32>,
    settings_message: u32,
    /// The folder icon that a drag is over.
    target: Cell<Option<usize>>,
    screens: RefCell<Vec<Screen>>,
    control: Window,
    store: Store,
    jobs: Sender<Job>,
    updates: Receiver<Update>,
    log: Log,
}

struct Screen {
    /// Declared first, so that it is dropped before its window.
    _drop: Option<dragdrop::Registration>,
    window: OwnedWindow,
    monitor: Monitor,
}

#[derive(Default)]
struct Control(OnceCell<Rc<Desktop>>);

pub fn main() {
    let log = Log::open(session::log_dir().as_deref(), "desktop");
    if let Err(e) = run(log) {
        Log::open(session::log_dir().as_deref(), "desktop").write(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

fn run(log: Log) -> Result<()> {
    monitor::enable_per_monitor_dpi();
    let _com = Com::for_windows()?;
    let handler = Rc::new(Control::default());
    let control = window::create(
        "Crate.DesktopControl",
        Kind::Hidden,
        Rect::default(),
        false,
        handler.clone(),
    )?;
    let (mail, updates) = mailbox(control.poster(), POST_MAIL);
    let store = Store::new(session::data_dir(), DESKTOP_PLACES);
    let wanted = Arc::new(AtomicI32::new(0));
    let spotlight = spotlight::shown();
    let changer = spotlight::start({
        let mail = mail.clone();
        move |shown| mail.send(Update::Spotlight(shown))
    });
    let desktop = Rc::new(Desktop {
        factory: Factory::new()?,
        theme: Cell::new(Theme::current()),
        wallpaper: RefCell::new(Wallpaper::current()),
        picture: RefCell::default(),
        spotlight: RefCell::new(spotlight),
        changer,
        picker: OnceCell::new(),
        items: RefCell::default(),
        slots: RefCell::default(),
        saved: RefCell::new(store.load().iter().filter_map(|l| from_line(l)).collect()),
        selected: RefCell::default(),
        icons: RefCell::default(),
        old_icons: RefCell::default(),
        press: RefCell::default(),
        band: RefCell::default(),
        renaming: RefCell::default(),
        dragging: Cell::new(None),
        carrying: Cell::new(None),
        landing: RefCell::default(),
        rooms: RefCell::default(),
        settings: Cell::new(session::settings()),
        wanted: wanted.clone(),
        wheel: Cell::new(0),
        settings_message: window::registered_message(SETTINGS_MESSAGE),
        target: Cell::new(None),
        screens: RefCell::default(),
        control: *control,
        store,
        jobs: worker(mail, wanted),
        updates,
        log,
    });
    let _ = handler.0.set(desktop.clone());
    desktop.reload_theme();
    desktop.rebuild();
    desktop.list();
    for folder in files::desktop_folders() {
        files::watch(&folder, control.poster(), POST_FILES);
    }
    window::run()
}

/// Run a file operation where its progress window cannot block us.
fn operate(operation: Operation) {
    std::thread::spawn(move || {
        if let Ok(_com) = Com::for_shell() {
            if let Err(e) = files::run(&operation) {
                Log::open(session::log_dir().as_deref(), "desktop")
                    .write(&format!("file operation failed: {e}"));
            }
        }
    });
}

fn open(path: String) {
    std::thread::spawn(move || {
        if let Ok(_com) = Com::for_shell() {
            let _ = shell::open(&path);
        }
    });
}

impl Desktop {
    /// Make a window for every monitor connected now.
    fn rebuild(self: &Rc<Self>) {
        self.screens.take();
        self.press.take();
        self.band.take();
        let mut screens = Vec::new();
        for m in monitor::all() {
            let handler = Rc::new(ScreenHandler {
                desktop: self.clone(),
                monitor: m,
                painter: Painter::default(),
            });
            let made = window::create(
                "Crate.Desktop",
                Kind::Desktop,
                m.area,
                self.factory.composited(),
                handler,
            );
            let window = match made {
                Ok(window) => window,
                Err(e) => {
                    self.log.write(&format!("no desktop on a monitor: {e}"));
                    continue;
                }
            };
            let target = Rc::new(DesktopDrop {
                desktop: self.clone(),
                monitor: m,
            });
            screens.push(Screen {
                _drop: dragdrop::accept(&window, target).ok(),
                window,
                monitor: m,
            });
        }
        self.log.write(&format!("screens={}", screens.len()));
        self.screens.replace(screens);
        self.load_wallpaper();
        self.arrange();
    }

    fn reload_theme(&self) {
        let theme = Theme::current();
        self.theme.set(theme);
        window::dark_menus(theme.dark);
    }

    /// What Windows has saved, or today's picture of Spotlight.
    fn current_wallpaper(&self) -> Wallpaper {
        let mut wallpaper = Wallpaper::current();
        if let Some(p) = self.spotlight.borrow().as_ref().and_then(Shown::picture) {
            wallpaper.path = Some(p.path.clone());
        }
        wallpaper
    }

    fn load_wallpaper(&self) {
        let wallpaper = self.current_wallpaper();
        // One picture serves every monitor, at the size of the largest.
        let screens = self.screens.borrow();
        let width = screens.iter().map(|s| s.monitor.area.width()).max();
        let height = screens.iter().map(|s| s.monitor.area.height()).max();
        match (&wallpaper.path, width, height) {
            (Some(path), Some(w), Some(h)) => {
                let _ = self
                    .jobs
                    .send(Job::Wallpaper(path.clone(), w as u32, h as u32));
            }
            _ => {
                self.picture.take();
            }
        }
        drop(screens);
        self.wallpaper.replace(wallpaper);
        self.redraw();
    }

    fn redraw(&self) {
        for s in self.screens.borrow().iter() {
            s.window.redraw();
        }
    }

    fn work(m: &Monitor) -> Rect {
        // Read again rather than kept: the taskbar changes it after we start.
        monitor::all()
            .into_iter()
            .find(|n| n.area == m.area)
            .map_or(m.work, |n| n.work)
    }

    /// Where a cell is on its monitor. `None` if it is on another one.
    fn cell_area(&self, m: &Monitor, slot: Slot) -> Option<Rect> {
        let rooms = self.rooms.borrow();
        let room = rooms.get(&m.number).filter(|_| slot.screen == m.number)?;
        Some(room.cell(slot))
    }

    /// The cells of every monitor, the main one first.
    fn grids(&self) -> Grids {
        let rooms = self.rooms.borrow();
        let screens = self.screens.borrow();
        let numbers = screens.iter().map(|s| s.monitor.number);
        Grids(numbers.filter_map(|n| Some(rooms.get(&n)?.grid)).collect())
    }

    /// In units of 96 DPI.
    fn icon_size(&self) -> i32 {
        self.settings.get().desktop_icon.into()
    }

    /// The size of an icon in pixels, as sharp as any monitor needs.
    fn sharpest(&self) -> i32 {
        let screens = self.screens.borrow();
        let dpi = screens.iter().map(|s| s.monitor.dpi).max().unwrap_or(96);
        scale(self.icon_size(), dpi)
    }

    /// Give every icon its place. Saved places win.
    fn arrange(&self) {
        let screens: Vec<Monitor> = self.screens.borrow().iter().map(|s| s.monitor).collect();
        let rooms = screens.iter().map(|m| {
            let now = Monitor {
                work: Self::work(m),
                ..*m
            };
            let room = Room {
                area: Rect {
                    left: now.work.left - m.area.left,
                    top: now.work.top - m.area.top,
                    right: now.work.right - m.area.left,
                    bottom: now.work.bottom - m.area.top,
                },
                grid: Grid::fitting(m.number, now.room(), self.icon_size()),
            };
            (m.number, room)
        });
        self.rooms.replace(rooms.collect());
        let names: Vec<String> = self
            .items
            .borrow()
            .iter()
            .map(|i| i.entry.name.clone())
            .collect();
        let slots = self.grids().arrange(&names, &self.saved.borrow());
        self.slots.replace(slots);
        self.redraw();
    }

    /// Remember where the moved icons are now, and those that had no place.
    /// The others may only be where they are until a monitor comes back.
    fn save_places(&self, moved: impl Fn(usize) -> bool) {
        let lines: Vec<String> = {
            let (items, slots) = (self.items.borrow(), self.slots.borrow());
            let mut saved = self.saved.borrow_mut();
            for (i, (item, slot)) in items.iter().zip(slots.iter()).enumerate() {
                let name = &item.entry.name;
                if moved(i) || !saved.contains_key(name) {
                    saved.insert(name.clone(), *slot);
                }
            }
            // Names of files that have gone are not worth keeping. The
            // Recycle Bin and Spotlight may only be hidden.
            saved.retain(|name, _| {
                [RECYCLE_BIN_NAME, SPOTLIGHT_NAME].contains(&name.as_str())
                    || items.iter().any(|i| i.entry.name == *name)
            });
            saved.iter().map(|(n, s)| to_line(n, *s)).collect()
        };
        if let Err(e) = self.store.save(&lines) {
            self.log.write(&format!("could not save icon places: {e}"));
        }
    }

    fn receive(&self) {
        for update in self.updates.try_iter() {
            match update {
                Update::Files(entries) => {
                    // They may have been hidden since we asked.
                    if self.settings.get().desktop_icons {
                        self.show_files(entries);
                    }
                }
                Update::Icon(path, size, image) => {
                    // Not if the size has changed since it was asked for.
                    if size == self.sharpest() {
                        self.old_icons.borrow_mut().remove(&path);
                        self.icons.borrow_mut().insert(path, image.map(Rc::new));
                    }
                }
                Update::Wallpaper(image) => {
                    self.picture.replace(image);
                }
                Update::Sample(path, image) => {
                    if let Some(picker) = self.picker.get() {
                        picker.receive(path, image);
                    }
                }
                Update::Spotlight(shown) => {
                    let on = shown.is_some();
                    if let Some(picker) = self.picker.get() {
                        match &shown {
                            Some(shown) => picker.update(shown),
                            None => picker.close(),
                        }
                    }
                    let was_on = self.spotlight.replace(shown).is_some();
                    if on != was_on {
                        self.list();
                    }
                    if self.current_wallpaper() != *self.wallpaper.borrow() {
                        self.load_wallpaper();
                    }
                }
            }
        }
        self.redraw();
    }

    fn icon(&self, path: &str) -> Option<Rc<Image>> {
        let old = || self.old_icons.borrow().get(path).cloned();
        if let Some(known) = self.icons.borrow().get(path) {
            return known.clone().or_else(old);
        }
        self.icons.borrow_mut().insert(path.to_string(), None);
        let size = self.sharpest();
        self.wanted.store(size, Ordering::Relaxed);
        let _ = self.jobs.send(Job::Icon(path.to_string(), size));
        old()
    }

    /// Read the files on the desktop again.
    fn list(&self) {
        let s = self.settings.get();
        if s.desktop_icons {
            let spotlight = self.spotlight.borrow().is_some();
            let _ = self.jobs.send(Job::List(s.desktop_bin, spotlight));
        }
    }

    fn use_settings(&self, new: Settings) {
        let old = self.settings.replace(new);
        if old.desktop_icon != new.desktop_icon {
            let loaded = self.icons.take().into_iter();
            let loaded = loaded.filter_map(|(path, image)| Some((path, image?)));
            self.old_icons.borrow_mut().extend(loaded);
            self.arrange();
        }
        if !new.desktop_icons {
            self.show_files(Vec::new());
        } else if (old.desktop_icons, old.desktop_bin) != (true, new.desktop_bin) {
            self.list();
        }
        self.redraw();
    }

    /// Change a setting for good. Every part of Crate hears about it.
    fn change(&self, new: Settings) {
        self.use_settings(new);
        if let Err(e) = session::save_settings(&new) {
            self.log.write(&format!("could not save settings: {e}"));
        }
    }

    /// Make the icons larger or smaller, with Ctrl and the wheel.
    fn turn_wheel(&self, delta: i32) {
        let turned = self.wheel.get() + delta;
        self.wheel.set(turned % NOTCH);
        let s = session::settings();
        let size = (0..(turned / NOTCH).abs())
            .fold(s.desktop_icon, |size, _| next_icon_size(size, turned > 0));
        if size != s.desktop_icon && s.desktop_icons {
            self.change(Settings {
                desktop_icon: size,
                ..s
            });
        }
    }

    fn sort(&self, by: SortBy) {
        let order = sorted(&self.items.borrow(), by);
        self.grids().line_up(&mut self.slots.borrow_mut(), &order);
        self.save_places(|_| true);
        self.redraw();
    }

    fn show_files(&self, entries: Vec<File>) {
        // Selection follows the files, not their positions.
        let chosen = self.selected_paths();
        let items: Vec<Icon> = entries
            .into_iter()
            .map(|entry| Icon {
                label: label(&entry),
                entry,
            })
            .collect();
        self.selected.replace(
            (0..items.len())
                .filter(|&i| chosen.contains(&items[i].entry.path))
                .collect(),
        );
        self.press.take();
        self.stop_carrying();
        self.renaming.take();
        self.items.replace(items);
        self.arrange();
    }

    fn item_at(&self, m: &Monitor, x: i32, y: i32) -> Option<usize> {
        self.slots.borrow().iter().rposition(|s| {
            let area = self.cell_area(m, *s);
            area.is_some_and(|a| a.inset(scale(4, m.dpi)).contains(x, y))
        })
    }

    fn paths(&self, which: impl Iterator<Item = usize>) -> Vec<String> {
        let items = self.items.borrow();
        which
            .filter_map(|i| items.get(i).map(|i| i.entry.path.clone()))
            .collect()
    }

    fn selected_paths(&self) -> Vec<String> {
        self.paths(self.selected.borrow().iter().copied())
    }

    /// Selected files that can be moved or deleted.
    fn selected_files(&self) -> Vec<String> {
        let mut paths = self.selected_paths();
        paths.retain(|p| !is_made_up(p));
        paths
    }

    fn open_selected(&self) {
        for path in self.selected_paths() {
            if path == SPOTLIGHT {
                self.open_picker();
            } else {
                open(path);
            }
        }
    }

    /// Show the pictures of Spotlight next to its icon.
    fn open_picker(&self) {
        let slot = {
            let items = self.items.borrow();
            let at = items.iter().position(|i| i.entry.path == SPOTLIGHT);
            at.and_then(|i| self.slots.borrow().get(i).copied())
        };
        let screens: Vec<Monitor> = self.screens.borrow().iter().map(|s| s.monitor).collect();
        let found = screens.iter().find_map(|m| {
            let cell = self.cell_area(m, slot?)?;
            let icon = Rect {
                left: cell.left + m.area.left,
                top: cell.top + m.area.top,
                right: cell.right + m.area.left,
                bottom: cell.bottom + m.area.top,
            };
            let work = Self::work(m);
            Some((Monitor { work, ..*m }, icon))
        });
        let (Some((monitor, icon)), Some(shown)) = (found, self.spotlight.borrow().clone()) else {
            return;
        };
        if self.picker.get().is_none() {
            let (jobs, changer) = (self.jobs.clone(), self.changer.clone());
            let load = move |path, w, h| {
                let _ = jobs.send(Job::Sample(path, w, h));
            };
            let choose = move |path| {
                let _ = changer.send(Command::Choose(path));
            };
            match Picker::new(self.factory.clone(), load, choose, open) {
                Ok(picker) => {
                    let _ = self.picker.set(picker);
                }
                Err(e) => self.log.write(&format!("no Spotlight panel: {e}")),
            }
        }
        if let Some(picker) = self.picker.get() {
            picker.open(&shown, icon, monitor, self.theme.get());
        }
    }

    fn start_renaming(&self) {
        let selected = self.selected.borrow();
        let (Some(&i), 1) = (selected.first(), selected.len()) else {
            return;
        };
        let items = self.items.borrow();
        if let Some(item) = items.get(i).filter(|i| !is_made_up(&i.entry.path)) {
            let mut field = TextField::new(&item.label);
            if item.entry.directory {
                field.select_all();
            } else {
                field.select_stem();
            }
            self.renaming.replace(Some((i, field)));
            self.redraw();
        }
    }

    fn finish_renaming(&self, keep: bool) {
        let Some((i, field)) = self.renaming.take() else {
            return;
        };
        self.redraw();
        let items = self.items.borrow();
        let Some(item) = items.get(i).filter(|_| keep) else {
            return;
        };
        let typed = field.text().trim().to_string();
        if typed == item.label || entry::name_problem(&typed).is_some() {
            return;
        }
        // Put back the ending that the label leaves out.
        let ending = &item.entry.name[item.label.len()..];
        let name = format!("{typed}{ending}");
        // The icon stays put under its new name.
        if let Some(slot) = self.slots.borrow().get(i) {
            self.saved.borrow_mut().insert(name.clone(), *slot);
        }
        operate(Operation::Rename {
            file: item.entry.path.clone(),
            name,
        });
    }

    fn item_menu(&self, window: &Window) {
        #[derive(Clone)]
        enum Choice {
            Open,
            With(usize),
            ChooseProgram,
            Location,
            Cut,
            Copy,
            CopyPath,
            Rename,
            Delete,
            EmptyBin,
            NextPicture,
            About(String),
            Properties,
            Shell(u32),
        }
        let mut paths = self.selected_paths();
        let Some(first) = paths.first().cloned() else {
            return;
        };
        let bin = first == RECYCLE_BIN;
        // Other programs would not know what this is.
        paths.retain(|p| p != SPOTLIGHT);
        let single = paths.len() == 1;
        // Other programs can take seconds to load, so only ask them once
        // somebody wants to see what they offer.
        let shell_menu: Rc<OnceCell<Option<Rc<files::ShellMenu>>>> = Rc::default();
        let more = {
            let (made, window, paths) = (shell_menu.clone(), *window, paths.clone());
            Item::sub("More options", move || {
                let menu =
                    made.get_or_init(|| files::ShellMenu::new(&window, &paths).ok().map(Rc::new));
                match menu {
                    Some(menu) => shell_rows::shell(menu, None, Choice::Shell),
                    None => Vec::new(),
                }
            })
            .glyph(glyph::MORE)
        };
        let openers = Rc::new(OnceCell::new());
        let rows = if bin {
            vec![
                Item::new("Open", Choice::Open).glyph(glyph::FOLDER).into(),
                Item::new("Empty Recycle Bin", Choice::EmptyBin)
                    .glyph(glyph::DELETE)
                    .danger()
                    .into(),
                Entry::Line,
                more.into(),
            ]
        } else if first == SPOTLIGHT {
            let mut rows = vec![
                Item::new("Choose a picture", Choice::Open)
                    .glyph(glyph::PICTURE)
                    .into(),
                Item::new("Next picture", Choice::NextPicture)
                    .glyph(glyph::NEXT)
                    .into(),
            ];
            let shown = self.spotlight.borrow();
            let link = shown.as_ref().and_then(Shown::picture).map(|p| &p.link);
            if let Some(link) = link.filter(|l| !l.is_empty()) {
                let about = Choice::About(link.clone());
                rows.push(Entry::Line);
                rows.push(
                    Item::new("About this picture", about)
                        .glyph(glyph::INFO)
                        .into(),
                );
            }
            rows
        } else {
            let folder = {
                let items = self.items.borrow();
                let item = items.iter().find(|i| i.entry.path == first);
                item.is_some_and(|i| i.entry.directory)
            };
            let extension = entry::extension(&first).to_lowercase();
            let (found, size) = (openers.clone(), scale(16, window.dpi()));
            let with = Item::sub("Open with", move || {
                let list = found.get_or_init(|| files::openers(&extension));
                let mut rows = shell_rows::openers(list, size, Choice::With);
                rows.push(Entry::Line);
                rows.push(Item::new("Choose another app", Choice::ChooseProgram).into());
                rows
            });
            let mut rows = vec![
                Entry::Strip(vec![
                    Item::new("Cut", Choice::Cut).glyph(glyph::CUT),
                    Item::new("Copy", Choice::Copy).glyph(glyph::COPY),
                    Item::new("Rename", Choice::Rename)
                        .glyph(glyph::RENAME)
                        .enabled(single),
                    Item::new("Delete", Choice::Delete)
                        .glyph(glyph::DELETE)
                        .danger(),
                ]),
                Entry::Line,
                Item::new("Open", Choice::Open)
                    .glyph(if folder { glyph::FOLDER } else { glyph::FILE })
                    .keys("Enter")
                    .into(),
            ];
            if single && !folder {
                rows.push(with.glyph(glyph::OPEN_WITH).into());
            }
            rows.push(
                Item::new("Open file location", Choice::Location)
                    .glyph(glyph::NEW_WINDOW)
                    .into(),
            );
            rows.push(
                Item::new("Copy path", Choice::CopyPath)
                    .glyph(glyph::LINK)
                    .into(),
            );
            rows.push(Entry::Line);
            rows.push(
                Item::new("Properties", Choice::Properties)
                    .glyph(glyph::INFO)
                    .into(),
            );
            rows.push(more.into());
            rows
        };
        let theme = self.theme.get();
        let Some(choice) = menu::show(&self.factory, theme, window, At::Mouse, rows) else {
            return;
        };
        let report = |result: Result<()>| {
            if let Err(e) = result {
                self.log.write(&format!("menu command failed: {e}"));
            }
        };
        match choice {
            Choice::Open => self.open_selected(),
            Choice::With(i) => {
                if let Some(opener) = openers.get().and_then(|o| o.get(i)) {
                    report(opener.open(&paths));
                }
            }
            Choice::ChooseProgram => files::choose_program(window, &first),
            Choice::Location => report(process::open_files(&["--select", &first])),
            Choice::Cut | Choice::Copy => report(clipboard::write_files(&clipboard::Files {
                cut: matches!(choice, Choice::Cut),
                paths,
            })),
            Choice::CopyPath => report(clipboard::write(window, &paths.join("\r\n"))),
            Choice::Rename => self.start_renaming(),
            Choice::Delete => operate(Operation::Delete { files: paths }),
            Choice::NextPicture => {
                let _ = self.changer.send(Command::Next);
            }
            Choice::About(link) => open(link),
            Choice::EmptyBin => report(process::open_files(&["--empty-bin"])),
            Choice::Properties => {
                let mut arguments = vec!["--properties"];
                arguments.extend(paths.iter().map(String::as_str));
                report(process::open_files(&arguments));
            }
            Choice::Shell(id) => {
                if let Some(menu) = shell_menu.get().cloned().flatten() {
                    report(menu.run(id));
                }
            }
        }
    }

    fn paste(&self) {
        let (Some(files), Some(folder)) = (
            clipboard::read_files(),
            files::desktop_folders().into_iter().next(),
        ) else {
            return;
        };
        let to = folder.to_string_lossy().into_owned();
        let files_to_go = files.paths;
        operate(if files.cut {
            Operation::Move {
                files: files_to_go,
                to,
            }
        } else {
            Operation::Copy {
                files: files_to_go,
                to,
            }
        });
    }

    fn background_menu(&self, window: &Window) {
        enum Choice {
            NewFolder,
            NewText,
            Refresh,
            Paste,
            Open(&'static str),
            Settings,
            NextPicture,
            Use(Settings),
            Sort(SortBy),
        }
        let s = session::settings();
        let view = Item::sub("View", move || {
            let size = |text: &str, desktop_icon| -> Entry<Choice> {
                let changed = Settings { desktop_icon, ..s };
                Item::new(text, Choice::Use(changed))
                    .tick(s.desktop_icon == desktop_icon)
                    .into()
            };
            let switch = |text: &str, on, changed| -> Entry<Choice> {
                Item::new(text, Choice::Use(changed)).tick(on).into()
            };
            vec![
                size("Small icons", 32),
                size("Medium icons", 48),
                size("Large icons", 96),
                size("Extra large icons", 128),
                Entry::Line,
                switch(
                    "Show icons",
                    s.desktop_icons,
                    Settings {
                        desktop_icons: !s.desktop_icons,
                        ..s
                    },
                ),
                switch(
                    "Show names",
                    s.desktop_names,
                    Settings {
                        desktop_names: !s.desktop_names,
                        ..s
                    },
                ),
                switch(
                    "Show Recycle Bin",
                    s.desktop_bin,
                    Settings {
                        desktop_bin: !s.desktop_bin,
                        ..s
                    },
                ),
            ]
        });
        let sort = Item::sub("Sort by", || {
            [
                ("Name", SortBy::Name),
                ("Type", SortBy::Type),
                ("Date changed", SortBy::Date),
                ("Size", SortBy::Size),
            ]
            .map(|(text, by)| Item::new(text, Choice::Sort(by)).into())
            .into()
        });
        let row = |text: &str, glyph, choice| -> Entry<Choice> {
            Item::new(text, choice).glyph(glyph).into()
        };
        let mut rows = vec![
            view.glyph(glyph::VIEW).into(),
            sort.glyph(glyph::SORT).enabled(s.desktop_icons).into(),
            Entry::Line,
            row("New folder", glyph::NEW_FOLDER, Choice::NewFolder),
            row("New text file", glyph::FILE, Choice::NewText),
            Item::new("Paste", Choice::Paste)
                .glyph(glyph::PASTE)
                .keys("Ctrl+V")
                .enabled(clipboard::has_files())
                .into(),
            Entry::Line,
            Item::new("Refresh", Choice::Refresh)
                .glyph(glyph::REFRESH)
                .keys("F5")
                .into(),
            row("Open Terminal", glyph::TERMINAL, Choice::Open("wt.exe")),
            Entry::Line,
            row(
                "Display settings",
                glyph::SCREEN,
                Choice::Open("ms-settings:display"),
            ),
            row(
                "Personalise",
                glyph::COLOUR,
                Choice::Open("ms-settings:personalization"),
            ),
            row("Crate settings", glyph::SETTINGS, Choice::Settings),
        ];
        if self.spotlight.borrow().is_some() {
            let next = row(
                "Next background picture",
                glyph::PICTURE,
                Choice::NextPicture,
            );
            rows.insert(rows.len() - 3, next);
        }
        let theme = self.theme.get();
        let make = |folder: bool, name: &str| {
            if let Some(desktop) = files::desktop_folders().first() {
                let inside = desktop.to_string_lossy().into_owned();
                let name = entry::free_name(name, folder, |n| desktop.join(n).exists());
                operate(if folder {
                    Operation::NewFolder { inside, name }
                } else {
                    Operation::NewFile { inside, name }
                });
            }
        };
        match menu::show(&self.factory, theme, window, At::Mouse, rows) {
            Some(Choice::NewFolder) => make(true, "New folder"),
            Some(Choice::NewText) => make(false, "New text file.txt"),
            Some(Choice::Refresh) => self.reload(),
            Some(Choice::Paste) => self.paste(),
            Some(Choice::Open(target)) => open(target.into()),
            Some(Choice::Settings) => {
                if let Err(e) = process::open_settings("desktop") {
                    self.log.write(&format!("no settings: {e}"));
                }
            }
            Some(Choice::NextPicture) => {
                let _ = self.changer.send(Command::Next);
            }
            Some(Choice::Use(settings)) => self.change(settings),
            Some(Choice::Sort(by)) => self.sort(by),
            None => {}
        }
    }

    fn reload(&self) {
        self.icons.take();
        self.list();
    }

    fn mouse_down(&self, window: &Window, m: &Monitor, x: i32, y: i32) {
        self.finish_renaming(true);
        window.focus();
        let ctrl = window::ctrl_held();
        let hit = self.item_at(m, x, y);
        let mut selected = self.selected.borrow_mut();
        match hit {
            Some(i) => {
                let already = selected.contains(&i);
                if ctrl && already {
                    selected.remove(&i);
                } else if ctrl {
                    selected.insert(i);
                } else if !already {
                    *selected = BTreeSet::from([i]);
                }
                self.press.replace(Some(Press {
                    item: i,
                    at: (x, y),
                    select_on_release: already && !ctrl,
                }));
            }
            None => {
                if !ctrl {
                    selected.clear();
                }
                self.band.replace(Some(Band {
                    from: (x, y),
                    to: (x, y),
                    keep: selected.clone(),
                }));
            }
        }
        drop(selected);
        window.capture_mouse();
        self.redraw();
    }

    fn mouse_move(&self, window: &Window, m: &Monitor, x: i32, y: i32) {
        if let Some(band) = self.band.borrow_mut().as_mut() {
            band.to = (x, y);
            let area = band.area();
            let mut selected = band.keep.clone();
            for (i, slot) in self.slots.borrow().iter().enumerate() {
                let Some(c) = self.cell_area(m, *slot) else {
                    continue;
                };
                let c = c.inset(scale(12, m.dpi));
                let apart = c.right < area.left
                    || c.left > area.right
                    || c.bottom < area.top
                    || c.top > area.bottom;
                if !apart {
                    selected.insert(i);
                }
            }
            self.selected.replace(selected);
            window.redraw();
            return;
        }
        if let Some(lead) = self.carrying.get() {
            let landing = match self.slot_under(m, x, y) {
                Some(to) => {
                    let mut slots = self.slots.borrow().clone();
                    self.move_selected(&mut slots, lead, to);
                    let selected = self.selected.borrow();
                    let places = selected.iter().filter_map(|&i| slots.get(i));
                    places.copied().collect()
                }
                None => Vec::new(),
            };
            if *self.landing.borrow() != landing {
                self.landing.replace(landing);
                self.redraw();
            }
            return;
        }
        let lead = {
            let press = self.press.borrow();
            let Some(p) = press.as_ref() else { return };
            let far = scale(DRAG_DISTANCE, m.dpi);
            if (x - p.at.0).abs() <= far && (y - p.at.1).abs() <= far {
                return;
            }
            p.item
        };
        self.press.take();
        let paths = self.selected_files();
        if paths.is_empty() {
            // The mouse stays ours until the button comes up.
            self.carrying.set(Some(lead));
            return;
        }
        window.release_mouse();
        // From here on this is an ordinary Windows drag, so the icons can go
        // to any program. Dropping them back on the desktop moves them there.
        self.dragging.set(Some(lead));
        if let Err(e) = dragdrop::drag_out(&paths) {
            self.log.write(&format!("drag failed: {e}"));
        }
        self.dragging.set(None);
    }

    fn move_selected(&self, slots: &mut [Slot], lead: usize, to: Slot) {
        let selected: Vec<usize> = self.selected.borrow().iter().copied().collect();
        self.grids().move_to(slots, &selected, lead, to);
    }

    /// The cell at a place in the window of `m`, which may be on another
    /// monitor while the mouse is held.
    fn slot_under(&self, m: &Monitor, x: i32, y: i32) -> Option<Slot> {
        let (x, y) = (x + m.area.left, y + m.area.top);
        let screens = self.screens.borrow();
        let over = screens.iter().map(|s| s.monitor.area);
        let over = over.zip(screens.iter().map(|s| s.monitor.number));
        let (area, number) = over.into_iter().find(|(a, _)| a.contains(x, y))?;
        let rooms = self.rooms.borrow();
        Some(rooms.get(&number)?.at(x - area.left, y - area.top))
    }

    fn stop_carrying(&self) {
        if self.carrying.take().is_some() {
            self.landing.take();
            self.redraw();
        }
    }

    fn mouse_up(&self, window: &Window, m: &Monitor, x: i32, y: i32) {
        if let Some(lead) = self.carrying.get() {
            if let Some(to) = self.slot_under(m, x, y) {
                self.move_selected(&mut self.slots.borrow_mut(), lead, to);
                let selected = self.selected.borrow().clone();
                self.save_places(|i| selected.contains(&i));
            }
            self.stop_carrying();
        }
        self.band.take();
        if let Some(p) = self.press.take() {
            if p.select_on_release {
                self.selected.replace(BTreeSet::from([p.item]));
            }
        }
        window.release_mouse();
        self.redraw();
    }

    fn key(&self, window: &Window, key: Key, ctrl: bool, shift: bool) -> Option<isize> {
        if let Some((_, field)) = self.renaming.borrow_mut().as_mut() {
            match key {
                Key::Enter | Key::Escape => {}
                Key::Backspace => field.backspace(ctrl),
                Key::Delete => field.delete(ctrl),
                Key::Left => field.go(if ctrl { Move::WordLeft } else { Move::Left }, shift),
                Key::Right => field.go(if ctrl { Move::WordRight } else { Move::Right }, shift),
                Key::Home => field.go(Move::Home, shift),
                Key::End => field.go(Move::End, shift),
                Key::Letter('A') if ctrl => field.select_all(),
                _ => return None,
            }
            window.redraw();
            if !matches!(key, Key::Enter | Key::Escape) {
                return Some(0);
            }
        }
        if self.renaming.borrow().is_some() {
            self.finish_renaming(key == Key::Enter);
            return Some(0);
        }
        match key {
            Key::Enter => self.open_selected(),
            Key::F2 => self.start_renaming(),
            Key::F5 => self.reload(),
            Key::Delete => {
                let files = self.selected_files();
                if !files.is_empty() {
                    operate(Operation::Delete { files });
                }
            }
            Key::Escape if self.carrying.get().is_some() => self.stop_carrying(),
            Key::Escape => {
                self.selected.take();
            }
            Key::Letter(c @ ('C' | 'X')) if ctrl => {
                let paths = self.selected_files();
                if !paths.is_empty() {
                    let cut = c == 'X';
                    let _ = clipboard::write_files(&clipboard::Files { paths, cut });
                }
            }
            Key::Letter('V') if ctrl => self.paste(),
            Key::Letter('A') if ctrl => {
                let all = (0..self.items.borrow().len()).collect();
                self.selected.replace(all);
            }
            Key::Menu => self.item_menu(window),
            Key::Left => self.step(-1, 0),
            Key::Right => self.step(1, 0),
            Key::Up => self.step(0, -1),
            Key::Down => self.step(0, 1),
            _ => return None,
        }
        self.redraw();
        Some(0)
    }

    /// Select the nearest icon in a direction.
    fn step(&self, columns: i32, rows: i32) {
        let slots = self.slots.borrow();
        let from = self
            .selected
            .borrow()
            .first()
            .and_then(|&i| slots.get(i).copied());
        let next = match from {
            None => (!slots.is_empty()).then_some(0),
            Some(from) => slots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.screen == from.screen)
                .filter_map(|(i, s)| {
                    let dc = i32::from(s.column) - i32::from(from.column);
                    let dr = i32::from(s.row) - i32::from(from.row);
                    let along = dc * columns + dr * rows;
                    let across = (dc * rows).abs() + (dr * columns).abs();
                    (along > 0).then_some((along + across * 3, i))
                })
                .min()
                .map(|(_, i)| i),
        };
        drop(slots);
        if let Some(i) = next {
            self.selected.replace(BTreeSet::from([i]));
        }
    }

    fn draw(&self, c: &Canvas, m: &Monitor) {
        let px = |v| scale(v, m.dpi);
        let theme = self.theme.get();
        if let Some(picture) = self.picture.borrow().as_ref() {
            let fit = self.wallpaper.borrow().fit;
            let size = (m.area.width(), m.area.height());
            let area = place(fit, (picture.width, picture.height), size);
            c.image(picture, area, 1.0);
        }
        for slot in self.landing.borrow().iter() {
            let Some(cell) = self.cell_area(m, *slot) else {
                continue;
            };
            let cell = cell.inset(px(3));
            c.fill(cell, px(6) as f32, theme.accent.fade(0.25));
            c.outline(cell, px(6) as f32, px(2) as f32, theme.accent);
        }
        let (items, slots) = (self.items.borrow(), self.slots.borrow());
        let selected = self.selected.borrow();
        let renaming = self.renaming.borrow();
        for (i, (item, slot)) in items.iter().zip(slots.iter()).enumerate() {
            let Some(cell) = self.cell_area(m, *slot) else {
                continue;
            };
            let cell = cell.inset(px(3));
            if self.target.get() == Some(i) {
                c.fill(cell, px(4) as f32, theme.accent.fade(0.45));
            } else if selected.contains(&i) {
                c.fill(cell, px(4) as f32, Colour(0xFFFFFF, 0.22));
                c.outline(cell, px(4) as f32, 1.0, Colour(0xFFFFFF, 0.35));
            }
            let size = px(self.icon_size());
            let left = cell.left + (cell.width() - size) / 2;
            let icon = Rect {
                left,
                right: left + size,
                top: cell.top + px(4),
                bottom: cell.top + px(4) + size,
            };
            // Spotlight looks like a print of the picture behind it.
            let spotlight = item.entry.path == SPOTLIGHT;
            let wallpaper = self.wallpaper.borrow();
            let path = match &wallpaper.path {
                Some(path) if spotlight => path,
                _ => &item.entry.path,
            };
            match self.icon(path) {
                Some(image) if spotlight => {
                    let print = centred_in(icon, image.width, image.height);
                    c.fill(print, px(3) as f32, Colour(0xFFFFFF, 1.0));
                    c.image(&image, print.inset(px(2)), 1.0);
                }
                Some(image) => {
                    c.image(&image, centred_in(icon, image.width, image.height), 1.0);
                }
                None => {
                    let symbol = if spotlight {
                        glyph::PICTURE
                    } else if item.entry.directory {
                        glyph::FOLDER
                    } else {
                        glyph::FILE
                    };
                    let white = Colour(0xFFFFFF, 0.8);
                    c.text(symbol, icon, Align::Centre, Font::Icon, white);
                }
            }
            let text = Rect {
                left: cell.left + px(2),
                right: cell.right - px(2),
                top: icon.bottom + px(3),
                bottom: cell.bottom,
            };
            match renaming.as_ref().filter(|(r, _)| *r == i) {
                Some((_, field)) => draw_field(c, field, text, &theme, px(1).max(1)),
                None if !self.settings.get().desktop_names => {}
                None => {
                    // White with a dark edge stays readable on any picture.
                    for (dx, dy) in [(1, 1), (0, 1), (-1, 1)] {
                        let shade = Rect {
                            left: text.left + dx,
                            right: text.right + dx,
                            top: text.top + dy,
                            bottom: text.bottom + dy,
                        };
                        let black = Colour(0x000000, 0.55);
                        c.paragraph(&item.label, shade, Align::Centre, Font::Small, black);
                    }
                    let white = Colour(0xFFFFFF, 1.0);
                    c.paragraph(&item.label, text, Align::Centre, Font::Small, white);
                }
            }
        }
        if let Some(band) = self.band.borrow().as_ref() {
            let area = band.area();
            c.fill(area, 0.0, theme.accent.fade(0.18));
            c.outline(area, 0.0, 1.0, theme.accent.fade(0.8));
        }
    }
}

/// Keep the shape of tall and wide thumbnails.
fn centred_in(area: Rect, width: u32, height: u32) -> Rect {
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let scale = (f64::from(area.width()) / w).min(f64::from(area.height()) / h);
    let (w, h) = ((w * scale) as i32, (h * scale) as i32);
    let left = area.left + (area.width() - w) / 2;
    let top = area.top + (area.height() - h) / 2;
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn draw_field(c: &Canvas, field: &TextField, area: Rect, theme: &Theme, line: i32) {
    let area = Rect {
        bottom: area.top + (area.height() * 2 / 3),
        ..area
    };
    c.fill(area, 2.0, theme.panel);
    c.outline(area, 2.0, line as f32, theme.accent);
    let inner = area.inset(line * 3);
    c.clip(inner, || {
        let caret = c.width(&field.before(field.cursor()), Font::Small);
        let shift = (caret - inner.width() + line * 2).max(0);
        let words = Rect {
            left: inner.left - shift,
            right: inner.left - shift + 100_000,
            ..inner
        };
        let selection = field.selection();
        if !selection.is_empty() {
            let from = c.width(&field.before(selection.start), Font::Small);
            let to = c.width(&field.before(selection.end), Font::Small);
            let chosen = Rect {
                left: words.left + from,
                right: words.left + to,
                ..inner
            };
            c.fill(chosen, 0.0, theme.accent.fade(0.45));
        }
        c.text(&field.text(), words, Align::Left, Font::Small, theme.text);
        let bar = Rect {
            left: words.left + caret,
            right: words.left + caret + line,
            ..inner
        };
        c.fill(bar, 0.0, theme.accent);
    });
}

struct ScreenHandler {
    desktop: Rc<Desktop>,
    monitor: Monitor,
    painter: Painter,
}

impl Handler for ScreenHandler {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let d = &self.desktop;
        let m = &self.monitor;
        match message {
            Message::Paint => {
                let background = d.wallpaper.borrow().background;
                let result = self
                    .painter
                    .paint(&d.factory, window, m.dpi, background, |c| d.draw(c, m));
                if let Err(e) = result {
                    d.log.write(&format!("frame failed: {e}"));
                }
            }
            Message::LeftDown { x, y } => d.mouse_down(window, m, x, y),
            Message::MouseMove { x, y } => d.mouse_move(window, m, x, y),
            Message::LeftUp { x, y } => d.mouse_up(window, m, x, y),
            Message::DoubleClick { x, y } => {
                if d.item_at(m, x, y).is_some() {
                    d.open_selected();
                }
            }
            Message::RightUp { x, y } => {
                d.finish_renaming(true);
                match d.item_at(m, x, y) {
                    Some(i) => {
                        if !d.selected.borrow().contains(&i) {
                            d.selected.replace(BTreeSet::from([i]));
                            d.redraw();
                        }
                        d.item_menu(window);
                    }
                    None => {
                        d.selected.take();
                        d.redraw();
                        d.background_menu(window);
                    }
                }
            }
            Message::CaptureLost => {
                d.press.take();
                d.stop_carrying();
                if d.band.take().is_some() {
                    window.redraw();
                }
            }
            Message::KeyDown { key, ctrl, shift } => return d.key(window, key, ctrl, shift),
            Message::Char(c) => {
                if let Some((_, field)) = d.renaming.borrow_mut().as_mut() {
                    field.insert(c.encode_utf8(&mut [0; 4]));
                    window.redraw();
                }
            }
            Message::Wheel { delta, .. } if window::ctrl_held() => d.turn_wheel(delta),
            Message::Active(false) => d.finish_renaming(true),
            Message::DpiChange => d.control.start_timer(TIMER_REBUILD, 100, 0),
            _ => return None,
        }
        Some(0)
    }
}

impl Handler for Control {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        let d = self.0.get()?;
        match message {
            Message::Posted(POST_MAIL) => d.receive(),
            // Copying many files reports many changes. Look once they settle.
            Message::Posted(POST_FILES) => window.start_timer(TIMER_LIST, 150, 0),
            Message::Timer(id) => {
                window.stop_timer(id);
                match id {
                    TIMER_LIST => d.list(),
                    TIMER_REBUILD => d.rebuild(),
                    _ => {}
                }
            }
            Message::DisplayChange => {
                window.start_timer(TIMER_REBUILD, 100, 0);
                return None;
            }
            Message::Other { id, .. } if id == d.settings_message => {
                d.reload_theme();
                d.use_settings(session::settings());
            }
            Message::SettingChange => {
                d.reload_theme();
                let _ = d.changer.send(Command::Look);
                if d.current_wallpaper() != *d.wallpaper.borrow() {
                    d.load_wallpaper();
                }
                // The taskbar may have just reserved its space.
                d.arrange();
                return None;
            }
            _ => return None,
        }
        Some(0)
    }
}

/// Files dropped on the desktop, from other programs or from itself.
struct DesktopDrop {
    desktop: Rc<Desktop>,
    monitor: Monitor,
}

/// Moving within a drive and copying between drives is what Windows does.
fn usual_effect(files: &[String], to: &str) -> Effect {
    let drive = |p: &str| p.get(..2).map(str::to_ascii_uppercase);
    let same = files.iter().all(|f| drive(f) == drive(to));
    if same {
        Effect::Move
    } else {
        Effect::Copy
    }
}

impl DesktopDrop {
    /// The free cells that whatever is being dragged would end up in.
    fn landing(&self, x: i32, y: i32) -> Vec<Slot> {
        let d = &self.desktop;
        let Some(cell) = self.cell_at(x, y) else {
            return Vec::new();
        };
        match d.dragging.get() {
            Some(lead) => {
                let mut slots = d.slots.borrow().clone();
                d.move_selected(&mut slots, lead, cell);
                let selected = d.selected.borrow();
                selected
                    .iter()
                    .filter_map(|&i| slots.get(i).copied())
                    .collect()
            }
            None => vec![cell],
        }
    }

    fn cell_at(&self, x: i32, y: i32) -> Option<Slot> {
        let rooms = self.desktop.rooms.borrow();
        Some(rooms.get(&self.monitor.number)?.at(x, y))
    }

    fn set_landing(&self, landing: Vec<Slot>) {
        let d = &self.desktop;
        if *d.landing.borrow() != landing {
            d.landing.replace(landing);
            d.redraw();
        }
    }

    /// The icon that would take the files, if they were dropped here.
    fn receiver(&self, x: i32, y: i32, files: &[String]) -> Option<(usize, File)> {
        let i = self.desktop.item_at(&self.monitor, x, y)?;
        let entry = self.desktop.items.borrow().get(i)?.entry.clone();
        let program = entry.name.to_ascii_lowercase().ends_with(".exe");
        let takes = entry.directory || entry.path == RECYCLE_BIN || program;
        (takes && !files.contains(&entry.path)).then_some((i, entry))
    }
}

impl DropTarget for DesktopDrop {
    fn over(&self, x: i32, y: i32, files: &[String], forced: Option<Effect>) -> Effect {
        let d = &self.desktop;
        let receiver = self.receiver(x, y, files);
        let target = receiver.as_ref().map(|(i, _)| *i);
        if d.target.replace(target) != target {
            d.redraw();
        }
        self.set_landing(match target {
            Some(_) => Vec::new(),
            None => self.landing(x, y),
        });
        match receiver {
            Some((_, e)) if e.path == RECYCLE_BIN => Effect::Move,
            Some((_, e)) if e.directory => forced.unwrap_or_else(|| usual_effect(files, &e.path)),
            Some(_) => Effect::Open,
            None if d.dragging.get().is_some() => Effect::Move,
            None => forced.unwrap_or_else(|| {
                files::desktop_folders().first().map_or(Effect::None, |to| {
                    usual_effect(files, &to.to_string_lossy())
                })
            }),
        }
    }

    fn left(&self) {
        self.set_landing(Vec::new());
        if self.desktop.target.take().is_some() {
            self.desktop.redraw();
        }
    }

    fn dropped(&self, x: i32, y: i32, files: Vec<String>, effect: Effect) {
        let d = &self.desktop;
        self.set_landing(Vec::new());
        let send_to = |to: String| {
            operate(match effect {
                Effect::Copy => Operation::Copy {
                    files: files.clone(),
                    to,
                },
                _ => Operation::Move {
                    files: files.clone(),
                    to,
                },
            });
        };
        match self.receiver(x, y, &files) {
            Some((_, e)) if e.path == RECYCLE_BIN => operate(Operation::Delete { files }),
            Some((_, e)) if e.directory => send_to(e.path),
            Some((_, e)) => {
                let arguments: Vec<String> = files.iter().map(|f| format!("\"{f}\"")).collect();
                std::thread::spawn(move || {
                    if let Ok(_com) = Com::for_shell() {
                        let _ = shell::open_with(&e.path, &arguments.join(" "));
                    }
                });
            }
            None => match d.dragging.get() {
                // Our own icons: put them where they were let go.
                Some(lead) => {
                    if let Some(cell) = self.cell_at(x, y) {
                        d.move_selected(&mut d.slots.borrow_mut(), lead, cell);
                        let selected = d.selected.borrow().clone();
                        d.save_places(|i| selected.contains(&i));
                        d.redraw();
                    }
                }
                None => {
                    if let Some(folder) = files::desktop_folders().first() {
                        // New files appear where they were dropped.
                        if let Some(cell) = self.cell_at(x, y) {
                            let name = files.first().and_then(|f| Path::new(f).file_name());
                            if let Some(name) = name {
                                let name = name.to_string_lossy().into_owned();
                                d.saved.borrow_mut().insert(name, cell);
                            }
                        }
                        send_to(folder.to_string_lossy().into_owned());
                    }
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorting_puts_the_bin_and_folders_first() {
        let folder = std::env::temp_dir().join(format!("crate-sort-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("z")).unwrap();
        for (name, size) in [("file 10.txt", 5), ("file 2.txt", 9), ("a.zip", 7)] {
            std::fs::write(folder.join(name), vec![0; size]).unwrap();
        }
        let mut entries = files::list(&folder);
        entries.push(File {
            name: RECYCLE_BIN_NAME.into(),
            path: RECYCLE_BIN.into(),
            directory: false,
        });
        let items: Vec<Icon> = entries
            .into_iter()
            .map(|entry| Icon {
                label: label(&entry),
                entry,
            })
            .collect();
        let names = |by| -> Vec<String> {
            let order = sorted(&items, by).into_iter();
            order.map(|i| items[i].label.clone()).collect()
        };
        let (name, kind, size) = (
            names(SortBy::Name),
            names(SortBy::Type),
            names(SortBy::Size),
        );
        std::fs::remove_dir_all(&folder).unwrap();
        for all in [&name, &kind, &size] {
            assert_eq!(all[..2], [RECYCLE_BIN_NAME, "z"]);
        }
        assert_eq!(name[2..], ["a.zip", "file 2.txt", "file 10.txt"]);
        assert_eq!(kind[2..], ["file 2.txt", "file 10.txt", "a.zip"]);
        assert_eq!(size[2..], ["file 2.txt", "a.zip", "file 10.txt"]);
    }
}
