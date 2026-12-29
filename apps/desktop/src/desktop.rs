//! The desktop windows: one per monitor, with icons on the main one.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

use crate_common::edit::{Move, TextField};
use crate_common::files::entry;
use crate_common::grid::{from_line, to_line, Cell as Slot, Grid};
use crate_common::layout::{scale, Rect};
use crate_common::log::Log;
use crate_common::names::SETTINGS_MESSAGE;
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

use crate::wallpaper::{place, Wallpaper};

const POST_MAIL: usize = 1;
const POST_FILES: usize = 2;
const TIMER_REBUILD: usize = 1;
const TIMER_LIST: usize = 2;

const CELL_WIDTH: i32 = 92;
const CELL_HEIGHT: i32 = 100;
const ICON: i32 = 48;
const MARGIN: i32 = 8;
const DRAG_DISTANCE: i32 = 5;
const RECYCLE_BIN: &str = "shell:RecycleBinFolder";

enum Job {
    List,
    Icon(String),
    Wallpaper(String, u32, u32),
}

enum Update {
    Files(Vec<File>),
    Icon(String, Option<Image>),
    Wallpaper(Option<Image>),
}

fn worker(mail: Mail<Update>, icon_size: i32) -> Sender<Job> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_shell() else { return };
        while let Ok(job) = receive.recv() {
            mail.send(match job {
                Job::List => Update::Files(list()),
                Job::Icon(path) => {
                    let image = icons::from_path(&path, icon_size, true);
                    Update::Icon(path, image)
                }
                Job::Wallpaper(path, w, h) => Update::Wallpaper(icons::from_picture(&path, w, h)),
            });
        }
    });
    send
}

fn list() -> Vec<File> {
    let mut entries = vec![File {
        name: "Recycle Bin".into(),
        path: RECYCLE_BIN.into(),
        directory: false,
    }];
    for folder in files::desktop_folders() {
        entries.extend(files::list(&folder));
    }
    entries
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
    items: RefCell<Vec<Icon>>,
    slots: RefCell<Vec<Slot>>,
    saved: RefCell<HashMap<String, Slot>>,
    selected: RefCell<BTreeSet<usize>>,
    icons: RefCell<HashMap<String, Option<Rc<Image>>>>,
    press: RefCell<Option<Press>>,
    band: RefCell<Option<Band>>,
    renaming: RefCell<Option<(usize, TextField)>>,
    /// Where our own drag started. Set while files are being dragged out.
    dragging: Cell<Option<(i32, i32)>>,
    /// Where the dragged icons would land.
    landing: RefCell<Vec<Slot>>,
    /// How far the first icon is from the corner of the main monitor. Not zero
    /// when the taskbar is at the top or on the left.
    origin: Cell<(i32, i32)>,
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
    let main_dpi = monitor::all().first().map_or(96, |m| m.dpi);
    let (mail, updates) = mailbox(control.poster(), POST_MAIL);
    let store = Store::new(session::data_dir(), "desktop-icons");
    let desktop = Rc::new(Desktop {
        factory: Factory::new()?,
        theme: Cell::new(Theme::current()),
        wallpaper: RefCell::new(Wallpaper::current()),
        picture: RefCell::default(),
        items: RefCell::default(),
        slots: RefCell::default(),
        saved: RefCell::new(store.load().iter().filter_map(|l| from_line(l)).collect()),
        selected: RefCell::default(),
        icons: RefCell::default(),
        press: RefCell::default(),
        band: RefCell::default(),
        renaming: RefCell::default(),
        dragging: Cell::new(None),
        landing: RefCell::default(),
        origin: Cell::new((0, 0)),
        settings_message: window::registered_message(SETTINGS_MESSAGE),
        target: Cell::new(None),
        screens: RefCell::default(),
        control: *control,
        store,
        jobs: worker(mail, scale(ICON, main_dpi)),
        updates,
        log,
    });
    let _ = handler.0.set(desktop.clone());
    desktop.reload_theme();
    desktop.rebuild();
    let _ = desktop.jobs.send(Job::List);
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

    fn load_wallpaper(&self) {
        let wallpaper = Wallpaper::current();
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

    fn main_monitor(&self) -> Option<Monitor> {
        let screens = self.screens.borrow();
        screens.iter().map(|s| s.monitor).find(|m| m.primary)
    }

    fn work(m: &Monitor) -> Rect {
        // Read again rather than kept: the taskbar changes it after we start.
        monitor::all()
            .into_iter()
            .find(|n| n.area == m.area)
            .map_or(m.work, |n| n.work)
    }

    fn grid(m: &Monitor) -> Grid {
        let px = |v| scale(v, m.dpi);
        let work = Self::work(m);
        Grid::new(
            (work.width() - 2 * px(MARGIN)) / px(CELL_WIDTH),
            (work.height() - 2 * px(MARGIN)) / px(CELL_HEIGHT),
        )
    }

    fn cell_area(&self, m: &Monitor, (column, row): Slot) -> Rect {
        let px = |v| scale(v, m.dpi);
        let origin = self.origin.get();
        let left = origin.0 + px(MARGIN) + px(CELL_WIDTH) * i32::from(column);
        let top = origin.1 + px(MARGIN) + px(CELL_HEIGHT) * i32::from(row);
        Rect {
            left,
            top,
            right: left + px(CELL_WIDTH),
            bottom: top + px(CELL_HEIGHT),
        }
    }

    /// Give every icon its place. Saved places win.
    fn arrange(&self) {
        let Some(m) = self.main_monitor() else { return };
        let names: Vec<String> = self
            .items
            .borrow()
            .iter()
            .map(|i| i.entry.name.clone())
            .collect();
        let work = Self::work(&m);
        self.origin
            .set((work.left - m.area.left, work.top - m.area.top));
        let slots = Self::grid(&m).arrange(&names, &self.saved.borrow());
        self.slots.replace(slots);
        self.redraw();
    }

    fn save_places(&self) {
        let lines: Vec<String> = {
            let (items, slots) = (self.items.borrow(), self.slots.borrow());
            let mut saved = self.saved.borrow_mut();
            for (item, slot) in items.iter().zip(slots.iter()) {
                saved.insert(item.entry.name.clone(), *slot);
            }
            // Names of files that have gone are not worth keeping.
            saved.retain(|name, _| items.iter().any(|i| i.entry.name == *name));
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
                    self.renaming.take();
                    self.items.replace(items);
                    self.arrange();
                }
                Update::Icon(path, image) => {
                    self.icons.borrow_mut().insert(path, image.map(Rc::new));
                }
                Update::Wallpaper(image) => {
                    self.picture.replace(image);
                }
            }
        }
        self.redraw();
    }

    fn icon(&self, path: &str) -> Option<Rc<Image>> {
        if let Some(known) = self.icons.borrow().get(path) {
            return known.clone();
        }
        self.icons.borrow_mut().insert(path.to_string(), None);
        let _ = self.jobs.send(Job::Icon(path.to_string()));
        None
    }

    fn item_at(&self, m: &Monitor, x: i32, y: i32) -> Option<usize> {
        if !m.primary {
            return None;
        }
        self.slots
            .borrow()
            .iter()
            .rposition(|s| self.cell_area(m, *s).inset(scale(4, m.dpi)).contains(x, y))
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
        paths.retain(|p| p != RECYCLE_BIN);
        paths
    }

    fn open_selected(&self) {
        self.selected_paths().into_iter().for_each(open);
    }

    fn start_renaming(&self) {
        let selected = self.selected.borrow();
        let (Some(&i), 1) = (selected.first(), selected.len()) else {
            return;
        };
        let items = self.items.borrow();
        if let Some(item) = items.get(i).filter(|i| i.entry.path != RECYCLE_BIN) {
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
            Properties,
            Shell(u32),
        }
        let paths = self.selected_paths();
        let Some(first) = paths.first().cloned() else {
            return;
        };
        let bin = first == RECYCLE_BIN;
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
        }
        let row = |text: &str, glyph, choice| -> Entry<Choice> {
            Item::new(text, choice).glyph(glyph).into()
        };
        let rows = vec![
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
                if let Err(e) = process::open_settings("appearance") {
                    self.log.write(&format!("no settings: {e}"));
                }
            }
            None => {}
        }
    }

    fn reload(&self) {
        self.icons.take();
        let _ = self.jobs.send(Job::List);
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
            if m.primary {
                for (i, slot) in self.slots.borrow().iter().enumerate() {
                    let c = self.cell_area(m, *slot).inset(scale(12, m.dpi));
                    let apart = c.right < area.left
                        || c.left > area.right
                        || c.bottom < area.top
                        || c.top > area.bottom;
                    if !apart {
                        selected.insert(i);
                    }
                }
            }
            self.selected.replace(selected);
            window.redraw();
            return;
        }
        let start = {
            let press = self.press.borrow();
            let Some(p) = press.as_ref() else { return };
            let far = scale(DRAG_DISTANCE, m.dpi);
            if (x - p.at.0).abs() <= far && (y - p.at.1).abs() <= far {
                return;
            }
            p.at
        };
        self.press.take();
        window.release_mouse();
        let paths = self.selected_files();
        if paths.is_empty() {
            return;
        }
        // From here on this is an ordinary Windows drag, so the icons can go
        // to any program. Dropping them back on the desktop moves them there.
        self.dragging.set(Some(start));
        if let Err(e) = dragdrop::drag_out(&paths) {
            self.log.write(&format!("drag failed: {e}"));
        }
        self.dragging.set(None);
    }

    fn mouse_up(&self, window: &Window) {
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
                .filter_map(|(i, s)| {
                    let dc = i32::from(s.0) - i32::from(from.0);
                    let dr = i32::from(s.1) - i32::from(from.1);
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
        if m.primary {
            for slot in self.landing.borrow().iter() {
                let cell = self.cell_area(m, *slot).inset(px(3));
                c.fill(cell, px(6) as f32, theme.accent.fade(0.25));
                c.outline(cell, px(6) as f32, px(2) as f32, theme.accent);
            }
            let (items, slots) = (self.items.borrow(), self.slots.borrow());
            let selected = self.selected.borrow();
            let renaming = self.renaming.borrow();
            for (i, (item, slot)) in items.iter().zip(slots.iter()).enumerate() {
                let cell = self.cell_area(m, *slot).inset(px(3));
                if self.target.get() == Some(i) {
                    c.fill(cell, px(4) as f32, theme.accent.fade(0.45));
                } else if selected.contains(&i) {
                    c.fill(cell, px(4) as f32, Colour(0xFFFFFF, 0.22));
                    c.outline(cell, px(4) as f32, 1.0, Colour(0xFFFFFF, 0.35));
                }
                let size = px(ICON);
                let left = cell.left + (cell.width() - size) / 2;
                let icon = Rect {
                    left,
                    right: left + size,
                    top: cell.top + px(4),
                    bottom: cell.top + px(4) + size,
                };
                match self.icon(&item.entry.path) {
                    Some(image) => {
                        c.image(&image, centred_in(icon, image.width, image.height), 1.0);
                    }
                    None => {
                        let symbol = if item.entry.directory {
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
            Message::LeftUp { .. } => d.mouse_up(window),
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
                    TIMER_LIST => {
                        let _ = d.jobs.send(Job::List);
                    }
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
                d.redraw();
            }
            Message::SettingChange => {
                d.reload_theme();
                if Wallpaper::current() != *d.wallpaper.borrow() {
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
        if !self.monitor.primary {
            return Vec::new();
        }
        match d.dragging.get() {
            Some(start) => {
                let mut slots = d.slots.borrow().clone();
                self.move_selected(&mut slots, start, (x, y));
                let selected = d.selected.borrow();
                selected
                    .iter()
                    .filter_map(|&i| slots.get(i).copied())
                    .collect()
            }
            None => vec![self.cell_at(x, y)],
        }
    }

    fn move_selected(&self, slots: &mut [Slot], from: (i32, i32), to: (i32, i32)) {
        let px = |v| scale(v, self.monitor.dpi);
        let cells = |by: i32, size: i32| (f64::from(by) / f64::from(size)).round() as i32;
        let selected: Vec<usize> = self.desktop.selected.borrow().iter().copied().collect();
        Desktop::grid(&self.monitor).move_by(
            slots,
            &selected,
            cells(to.0 - from.0, px(CELL_WIDTH)),
            cells(to.1 - from.1, px(CELL_HEIGHT)),
        );
    }

    fn cell_at(&self, x: i32, y: i32) -> Slot {
        let px = |v| scale(v, self.monitor.dpi);
        let origin = self.desktop.origin.get();
        let column = (x - origin.0 - px(MARGIN)).max(0) / px(CELL_WIDTH);
        let row = (y - origin.1 - px(MARGIN)).max(0) / px(CELL_HEIGHT);
        let grid = Desktop::grid(&self.monitor);
        (
            (column as u16).min(grid.columns - 1),
            (row as u16).min(grid.rows - 1),
        )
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
                Some(from) if self.monitor.primary => {
                    self.move_selected(&mut d.slots.borrow_mut(), from, (x, y));
                    d.save_places();
                    d.redraw();
                }
                Some(_) => {}
                None => {
                    if let Some(folder) = files::desktop_folders().first() {
                        // New files appear where they were dropped.
                        if self.monitor.primary {
                            let cell = self.cell_at(x, y);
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
