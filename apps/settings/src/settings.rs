//! The settings window: state, mouse and keyboard.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::Receiver;

use crate_common::edit::TextField;
use crate_common::layout::{scale, Rect};
use crate_common::log::Log;
use crate_common::names::{
    SETTINGS_CLASS, SETTINGS_MESSAGE, SETTINGS_PAGE, SETTINGS_SINGLETON, SETUP_EXE,
};
use crate_common::settings::Settings;
use crate_ui::typing::{self, Typed};
use crate_ui::Element;
use crate_win::calendars::{self, Linked};
use crate_win::com::Com;
use crate_win::draw::{Factory, Painter};
use crate_win::mailbox::{mailbox, Mail};
use crate_win::sync::Singleton;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Key, Kind, Message, Window};
use crate_win::{explorer, files, monitor, process, session, shell, Result};

use crate::pages::{
    build, Action, Around, Linking, Page, HEIGHT, MOST_CALENDARS, MOST_FOLDERS, WIDTH,
};

const POST_MAIL: usize = 1;

/// How an attempt to link a calendar went, and which one it was.
type Answer = (u32, std::result::Result<Linked, &'static str>);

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
    calendars: RefCell<Vec<Linked>>,
    linking: RefCell<Option<Linking>>,
    /// Counts the attempts, so that the answer to an abandoned one is ignored.
    attempt: Cell<u32>,
    answers: OnceCell<(Mail<Answer>, Receiver<Answer>)>,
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
        calendars: RefCell::new(calendars::load()),
        linking: RefCell::default(),
        attempt: Cell::new(0),
        answers: OnceCell::new(),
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
    let _ = panel.answers.set(mailbox(window.poster(), POST_MAIL));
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
            calendars: self
                .calendars
                .borrow()
                .iter()
                .map(|c| c.name.clone())
                .collect(),
            linking: self.linking.borrow().clone(),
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
            Action::StartLinking(service) => {
                self.linking.replace(Some(Linking {
                    service,
                    address: TextField::default(),
                    busy: false,
                    problem: None,
                }));
                self.moved(window);
            }
            Action::StopLinking => self.stop_linking(window),
            Action::Address => {}
            Action::Link => self.link(window),
            Action::Unlink(at) => {
                let mut all = self.calendars.borrow().clone();
                if at < all.len() {
                    all.remove(at);
                    self.save_calendars(window, all);
                }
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

    fn stop_linking(&self, window: &Window) {
        self.linking.take();
        self.attempt.set(self.attempt.get() + 1);
        self.moved(window);
    }

    /// Try the address on another thread. The answer comes by mail.
    fn link(&self, window: &Window) {
        if let (Some(linking), Some((mail, _))) =
            (self.linking.borrow_mut().as_mut(), self.answers.get())
        {
            let address = linking.address.text().trim().to_string();
            if linking.busy || address.is_empty() {
                return;
            }
            if self.calendars.borrow().iter().any(|c| c.address == address) {
                linking.problem = Some("This calendar is linked already.");
            } else {
                linking.busy = true;
                let attempt = self.attempt.get() + 1;
                self.attempt.set(attempt);
                let mail = mail.clone();
                std::thread::spawn(move || mail.send((attempt, calendars::look_up(&address))));
            }
        }
        self.moved(window);
    }

    fn receive(&self, window: &Window) {
        let Some((_, answers)) = self.answers.get() else {
            return;
        };
        for (attempt, answer) in answers.try_iter() {
            if attempt != self.attempt.get() {
                continue;
            }
            match answer {
                Ok(linked) => {
                    self.linking.take();
                    let mut all = self.calendars.borrow().clone();
                    if all.len() < MOST_CALENDARS {
                        all.push(linked);
                    }
                    self.save_calendars(window, all);
                }
                Err(problem) => {
                    if let Some(linking) = self.linking.borrow_mut().as_mut() {
                        linking.busy = false;
                        linking.problem = Some(problem);
                    }
                    self.moved(window);
                }
            }
        }
    }

    fn save_calendars(&self, window: &Window, all: Vec<Linked>) {
        match calendars::save(&all) {
            Ok(()) => drop(self.calendars.replace(all)),
            Err(e) => self
                .log
                .write(&format!("could not save the calendars: {e}")),
        }
        self.moved(window);
    }

    /// Whether keys go to the field for the address.
    fn typing(&self) -> bool {
        let on_field = self.focus.get().is_none_or(|i| {
            let elements = self.elements.borrow();
            elements.get(i).and_then(|e| e.action.as_ref()) == Some(&Action::Address)
        });
        on_field
            && self.page.get() == Page::Calendar
            && self.settings.get().calendar
            && self.linking.borrow().as_ref().is_some_and(|l| !l.busy)
    }

    /// Returns whether the key has been used.
    fn type_key(&self, window: &Window, key: Key, ctrl: bool, shift: bool) -> bool {
        let here = self.page.get() == Page::Calendar && self.settings.get().calendar;
        if key == Key::Escape && here && self.linking.borrow().is_some() {
            self.stop_linking(window);
            return true;
        }
        if !self.typing() {
            return false;
        }
        if key == Key::Enter {
            self.link(window);
            return true;
        }
        let typed = match self.linking.borrow_mut().as_mut() {
            Some(l) => typing::key(window, &mut l.address, key, ctrl, shift),
            None => Typed::Nothing,
        };
        if typed != Typed::Nothing {
            self.update(window);
        }
        typed != Typed::Nothing
    }

    /// What was under the mouse or the keyboard may be somewhere else now.
    fn moved(&self, window: &Window) {
        self.hover.set(None);
        self.focus.set(None);
        self.update(window);
    }

    fn save_folders(&self, window: &Window, folders: &[String]) {
        if let Err(e) = session::save_search_folders(folders) {
            self.log.write(&format!("could not save the folders: {e}"));
        }
        self.moved(window);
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
            Message::Posted(POST_MAIL) => self.receive(window),
            Message::Char(c) if self.typing() => {
                if let Some(linking) = self.linking.borrow_mut().as_mut() {
                    linking.address.insert(c.encode_utf8(&mut [0; 4]));
                }
                self.update(window);
            }
            Message::KeyDown { key, ctrl, shift } if self.type_key(window, key, ctrl, shift) => {}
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
                self.calendars.replace(calendars::load());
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
