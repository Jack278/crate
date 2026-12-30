//! The settings window: state, mouse and keyboard.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate_common::layout::{scale, Rect};
use crate_common::log::Log;
use crate_common::names::{
    SETTINGS_CLASS, SETTINGS_MESSAGE, SETTINGS_PAGE, SETTINGS_SINGLETON, SETUP_EXE,
};
use crate_common::settings::Settings;
use crate_ui::Element;
use crate_win::com::Com;
use crate_win::draw::{Factory, Painter};
use crate_win::sync::Singleton;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, Window};
use crate_win::{explorer, files, monitor, process, session, shell, Result};

use crate::pages::{build, Action, Around, Page, HEIGHT, MOST_FOLDERS, WIDTH};

struct Panel {
    factory: Factory,
    painter: Painter,
    page: Cell<Page>,
    settings: Cell<Settings>,
    theme: Cell<Theme>,
    dpi: Cell<u32>,
    elements: RefCell<Vec<Element<Action>>>,
    hover: Cell<Option<usize>>,
    /// The control that the keyboard is on, once a key has been used.
    focus: Cell<Option<usize>>,
    /// Whether the question about uninstalling is on the page.
    removing: Cell<bool>,
    settings_message: u32,
    log: Log,
}

pub fn main() {
    let log = Log::open(session::log_dir().as_deref(), "settings");
    if let Err(e) = run(log) {
        Log::open(session::log_dir().as_deref(), "settings").write(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

fn run(log: Log) -> Result<()> {
    let word = std::env::args().nth(1).unwrap_or_default();
    let Some(_only) = Singleton::acquire(SETTINGS_SINGLETON)? else {
        window::send_to(SETTINGS_CLASS, SETTINGS_PAGE, word.as_bytes());
        window::show_existing(SETTINGS_CLASS);
        return Ok(());
    };
    monitor::enable_per_monitor_dpi();
    let _com = Com::for_windows()?;
    let page = Page::from_word(&word);
    let settings = session::settings();
    let factory = Factory::new()?;
    let composited = factory.composited();
    let panel = Rc::new(Panel {
        factory,
        painter: Painter::default(),
        page: Cell::new(page.unwrap_or(Page::Home)),
        settings: Cell::new(settings),
        theme: Cell::new(Theme::of(&settings)),
        dpi: Cell::new(96),
        elements: RefCell::default(),
        hover: Cell::new(None),
        focus: Cell::new(None),
        removing: Cell::new(false),
        settings_message: window::registered_message(SETTINGS_MESSAGE),
        log,
    });

    // Open on the monitor that the mouse is on.
    let (x, y) = window::cursor();
    let monitors = monitor::all();
    let m = monitors.iter().find(|m| m.area.contains(x, y));
    let work = m.or(monitors.first()).map(|m| m.work).unwrap_or_default();
    let start = Rect {
        right: work.left + 1,
        bottom: work.top + 1,
        ..work
    };
    let window = window::create(SETTINGS_CLASS, Kind::App, start, composited, panel.clone())?;
    window.set_title("Crate Settings");
    window.dark_title_bar(panel.theme.get().dark);
    panel.fit(&window, work);
    window.focus();
    window::run()
}

impl Panel {
    /// Give the window its size for the monitor it is on.
    fn fit(&self, window: &Window, area: Rect) {
        let dpi = window.dpi();
        self.dpi.set(dpi);
        self.update(window);
        window.open_centred((scale(WIDTH, dpi), scale(HEIGHT, dpi)), area);
    }

    fn update(&self, window: &Window) {
        let (settings, theme) = (self.settings.get(), self.theme.get());
        let around = Around {
            monitors: monitor::all().iter().map(|m| m.number).collect(),
            folders: session::search_folders(),
            removing: self.removing.get(),
        };
        self.elements.replace(build(
            self.page.get(),
            &settings,
            &around,
            &theme,
            self.dpi.get(),
        ));
        window.redraw();
    }

    fn reload_theme(&self, window: &Window) {
        let theme = Theme::of(&self.settings.get());
        if self.theme.replace(theme) != theme {
            window.dark_title_bar(theme.dark);
        }
        self.update(window);
    }

    fn act(&self, window: &Window, action: Action) {
        match action {
            Action::Go(page) => {
                self.page.set(page);
                self.removing.set(false);
                self.hover.set(None);
                self.update(window);
            }
            Action::Use(settings) => {
                let before = self.settings.replace(settings);
                if before.files.take_folders != settings.files.take_folders {
                    self.report(explorer::use_folders(settings.files.take_folders));
                }
                if let Err(e) = session::save_settings(&settings) {
                    self.log.write(&format!("could not save: {e}"));
                }
                self.reload_theme(window);
            }
            Action::AddFolder => {
                if let Some(folder) = files::choose_folder(window) {
                    let mut folders = session::search_folders();
                    if folders.len() < MOST_FOLDERS && !folders.contains(&folder) {
                        folders.push(folder);
                        self.save_folders(window, &folders);
                    }
                }
            }
            Action::RemoveFolder(folder) => {
                let mut folders = session::search_folders();
                folders.retain(|f| *f != folder);
                self.save_folders(window, &folders);
            }
            Action::AskToRemove(asking) => {
                self.removing.set(asking);
                self.hover.set(None);
                // The keyboard must not land on the button that uninstalls.
                self.focus.set(None);
                self.update(window);
            }
            // This window's program is deleted too, so it has to end.
            Action::Remove => match start_removal() {
                Ok(()) => window::quit(),
                Err(e) => self.log.write(&format!("could not uninstall: {e}")),
            },
            Action::Open(page) => {
                std::thread::spawn(move || {
                    let Ok(_com) = Com::for_shell() else { return };
                    if let Err(e) = shell::open(page) {
                        Log::open(session::log_dir().as_deref(), "settings")
                            .write(&format!("could not open {page}: {e}"));
                    }
                });
            }
        }
    }

    fn save_folders(&self, window: &Window, folders: &[String]) {
        if let Err(e) = session::save_search_folders(folders) {
            self.log.write(&format!("could not save the folders: {e}"));
        }
        // What was under the mouse or the keyboard may have moved.
        self.hover.set(None);
        self.focus.set(None);
        self.update(window);
    }

    fn report(&self, result: Result<()>) {
        if let Err(e) = result {
            self.log.write(&format!("could not change that: {e}"));
        }
    }

    fn act_on(&self, window: &Window, at: Option<usize>) {
        let action = at.and_then(|i| self.elements.borrow().get(i)?.action.clone());
        if let Some(action) = action {
            self.act(window, action);
        }
    }

    /// Move the keyboard to the next or the previous control.
    fn step(&self, window: &Window, back: bool) {
        let elements = self.elements.borrow();
        let controls: Vec<usize> = (0..elements.len())
            .filter(|&i| elements[i].action.is_some())
            .collect();
        let count = controls.len();
        if count == 0 {
            return;
        }
        let at = controls.iter().position(|&i| Some(i) == self.focus.get());
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => (at + count - 1) % count,
        };
        self.focus.set(Some(controls[next]));
        window.redraw();
    }

    fn paint(&self, window: &Window) {
        let (theme, dpi) = (self.theme.get(), self.dpi.get());
        let elements = self.elements.borrow();
        let result = self
            .painter
            .paint(&self.factory, window, dpi, theme.panel, |c| {
                crate_ui::draw(c, &theme, dpi, &elements, self.hover.get());
                if let Some(e) = self.focus.get().and_then(|i| elements.get(i)) {
                    let ring = e.area.inset(-scale(3, dpi));
                    c.outline(ring, scale(8, dpi) as f32, scale(2, dpi) as f32, theme.text);
                }
            });
        if let Err(e) = result {
            self.log.write(&format!("frame failed: {e}"));
        }
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        crate_ui::hit(&self.elements.borrow(), x, y)
    }
}

/// Hand over to the setup program, which outlives everything else.
fn start_removal() -> std::result::Result<(), String> {
    let setup = process::sibling(SETUP_EXE).map_err(|e| e.to_string())?;
    process::launch_hidden(&format!("\"{}\" remove", setup.display()))
        .map(drop)
        .map_err(|e| e.to_string())
}

impl Handler for Panel {
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Paint => self.paint(window),
            Message::MouseMove { x, y } => {
                let hit = self.at(x, y);
                if self.hover.replace(hit) != hit {
                    window.redraw();
                }
            }
            Message::MouseLeave => {
                if self.hover.take().is_some() {
                    window.redraw();
                }
            }
            Message::LeftDown { x, y } | Message::DoubleClick { x, y } => {
                self.focus.set(None);
                self.act_on(window, self.at(x, y));
            }
            Message::KeyDown { key, shift, .. } => match key {
                Key::Tab => self.step(window, shift),
                Key::Down | Key::Right => self.step(window, false),
                Key::Up | Key::Left => self.step(window, true),
                Key::Enter | Key::Space => self.act_on(window, self.focus.get()),
                Key::Escape => window::quit(),
                _ => return None,
            },
            Message::DpiChange => {
                let area = window.area();
                self.fit(window, area);
            }
            Message::SettingChange => {
                self.reload_theme(window);
                return None;
            }
            // Our own changes come back here too, and are then the same.
            Message::Other { id, .. } if id == self.settings_message => {
                self.settings.set(session::settings());
                self.reload_theme(window);
            }
            Message::CopyData { kind, bytes } if kind == SETTINGS_PAGE => {
                let page = std::str::from_utf8(bytes).ok().and_then(Page::from_word);
                if let Some(page) = page {
                    self.focus.set(None);
                    self.act(window, Action::Go(page));
                }
                return Some(1);
            }
            Message::Close => window::quit(),
            _ => return None,
        }
        Some(0)
    }
}
