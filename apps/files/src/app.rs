//! What all windows share: settings, tags, icons, running operations, undo and
//! the requests of other programs.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use crate_common::files::entry::Entry;
use crate_common::files::place::{is_server, leaf, parent, tidy, Place};
use crate_common::files::rules::{self, Tidy};
use crate_common::files::sort::SortBy;
use crate_common::files::tags::Tags;
use crate_common::files::views::Views;
use crate_common::layout::Rect;
use crate_common::log::Log;
use crate_common::names::{FILES_CONTROL_CLASS, FILES_REQUEST, FILES_SINGLETON, SETTINGS_MESSAGE};
use crate_common::settings::{Opening, Settings};
use crate_common::store::Store;
use crate_ui::form;
use crate_win::com::Com;
use crate_win::draw::Factory;
use crate_win::files::{Change, Operation};
use crate_win::sync::Singleton;
use crate_win::theme::Theme;
use crate_win::window::{self, Handler, Kind, Message, OwnedWindow, Window};
use crate_win::{folders, icons, monitor, session, shell, shell_menu, Result};

use crate::frame::Frame;
use crate::properties;
use crate::sheets;
use crate::workers::{self, Event, Icons, Post, Sizes, Work, POST_EVENTS};

const TIMER_QUIT: usize = 1;
const STAY_READY_MS: u32 = 10 * 60 * 1_000;

/// What another program, or the command line, asks for.
#[derive(Debug, Clone, PartialEq)]
enum Request {
    Open(Place),
    /// Show a file in its folder.
    Select(String),
    Properties(Vec<String>),
    EmptyBin,
    NewWindow,
    /// End now if no window is open, so that the program can be replaced.
    Quit,
}

fn requests(arguments: &[String]) -> Vec<Request> {
    let paths = |from: usize| arguments[from..].iter().filter_map(|a| tidy(a)).collect();
    match arguments.first().map(String::as_str) {
        None => vec![Request::NewWindow],
        Some("--properties") => vec![Request::Properties(paths(1))],
        Some("--empty-bin") => vec![Request::EmptyBin],
        Some("--quit") => vec![Request::Quit],
        Some("--select") => paths(1).into_iter().map(Request::Select).collect(),
        Some(_) => {
            let places = arguments.iter().filter_map(|a| Place::from_line(a));
            let mut all: Vec<Request> = places.map(Request::Open).collect();
            if all.is_empty() {
                all.push(Request::NewWindow);
            }
            all
        }
    }
}

/// What to do in a pane once an operation is done.
#[derive(Debug, Clone, Default)]
pub struct After {
    pub pane: Option<u64>,
    /// Select the files that came out.
    pub select: bool,
    pub rename: bool,
    /// Open this file.
    pub open: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    New,
    Undo,
    Redo,
    /// Not something the user would want to take back.
    Aside,
}

struct Job {
    work: Work,
    way: Way,
    after: After,
}

pub struct App {
    pub factory: Factory,
    pub log: Log,
    pub post: Post,
    events: Receiver<Event>,
    control: OwnedWindow,
    pub settings: Cell<Settings>,
    pub theme: Cell<Theme>,
    pub tags: RefCell<Tags>,
    pub views: RefCell<Views>,
    pub tidies: RefCell<Vec<Tidy>>,
    pub pins: RefCell<Vec<String>>,
    pub drives: RefCell<Vec<Entry>>,
    /// The folders inside the folders that are open in the tree.
    pub branches: RefCell<HashMap<String, Vec<String>>>,
    /// Columns of the details view: width, and whether it is shown.
    pub columns: RefCell<Vec<(SortBy, i32, bool)>>,
    pub side: Cell<i32>,
    pub preview: Cell<bool>,
    pub preview_width: Cell<i32>,
    /// No sound from previews.
    pub muted: Cell<bool>,
    pub icons: Icons,
    pub sizes: Sizes,
    kinds: RefCell<HashMap<String, Rc<str>>>,
    next: Cell<u64>,
    jobs: RefCell<HashMap<u64, Job>>,
    undo: RefCell<Vec<Work>>,
    redo: RefCell<Vec<Work>>,
    pub frames: RefCell<Vec<Rc<Frame>>>,
    settings_message: u32,
}

struct Control(OnceCell<Weak<App>>);

impl Handler for Control {
    fn message(&self, _: &Window, message: Message<'_>) -> Option<isize> {
        let app = self.0.get()?.upgrade()?;
        app.message(message)
    }
}

fn store(name: &str) -> Store {
    Store::new(session::data_dir(), name)
}

pub fn main() {
    if std::env::args().nth(1).as_deref() == Some(shell_menu::HOST_ARGUMENT) {
        if let Err(e) = shell_menu::host() {
            let log = Log::open(session::log_dir().as_deref(), "files");
            log.write(&format!("menu of other programs failed: {e}"));
        }
        // Not a return, because threads of other programs may never end.
        std::process::exit(0);
    }
    let log = Log::open(session::log_dir().as_deref(), "files");
    if let Err(e) = run(log) {
        Log::open(session::log_dir().as_deref(), "files").write(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

fn run(log: Log) -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let Some(_only) = Singleton::acquire(FILES_SINGLETON)? else {
        let bytes = arguments.join("\n");
        // The other copy may still be starting.
        for _ in 0..40 {
            if window::send_to(FILES_CONTROL_CLASS, FILES_REQUEST, bytes.as_bytes()) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        log.write("the running copy does not answer");
        return Ok(());
    };
    monitor::enable_per_monitor_dpi();
    let _com = Com::for_windows()?;
    let app = App::new(log)?;
    window::dark_menus(app.theme.get().dark);
    app.start(requests(&arguments));
    app.quit_if_idle();
    window::run()
}

const COLUMNS: [(SortBy, i32, bool); 6] = [
    (SortBy::Place, 230, false),
    (SortBy::Modified, 150, true),
    (SortBy::Type, 150, true),
    (SortBy::Size, 90, true),
    (SortBy::Created, 150, false),
    (SortBy::Tag, 100, false),
];

impl App {
    fn new(log: Log) -> Result<Rc<App>> {
        let control = Rc::new(Control(OnceCell::new()));
        let window = window::create(
            FILES_CONTROL_CLASS,
            Kind::Hidden,
            Rect::default(),
            false,
            control.clone(),
        )?;
        let (sender, events) = channel();
        let post = Post {
            events: sender,
            poster: window.poster(),
            awake: Default::default(),
        };
        let settings = session::settings();
        let pins = store("files-pins");
        let pins = if pins.exists() {
            pins.load()
        } else {
            folders::main_folders()
        };
        let factory = Factory::new()?;
        let app = Rc::new(App {
            factory,
            log,
            icons: Icons::new(&post),
            sizes: Sizes::new(&post),
            post,
            events,
            control: window,
            settings: Cell::new(settings),
            theme: Cell::new(Theme::of(&settings)),
            tags: RefCell::new(Tags::from_lines(&store("files-tags").load())),
            views: RefCell::new(Views::from_lines(&store("files-views").load())),
            tidies: RefCell::new(rules::from_lines(&store("files-rules").load())),
            pins: RefCell::new(pins),
            drives: RefCell::default(),
            branches: RefCell::default(),
            columns: RefCell::new(COLUMNS.to_vec()),
            side: Cell::new(212),
            preview: Cell::new(false),
            preview_width: Cell::new(300),
            muted: Cell::new(false),
            kinds: RefCell::default(),
            next: Cell::new(1),
            jobs: RefCell::default(),
            undo: RefCell::default(),
            redo: RefCell::default(),
            frames: RefCell::default(),
            settings_message: window::registered_message(SETTINGS_MESSAGE),
        });
        let _ = control.0.set(Rc::downgrade(&app));
        app.look_for_drives();
        Ok(app)
    }

    fn look_for_drives(&self) {
        let post = self.post.clone();
        // A sleeping network drive can take many seconds to answer.
        std::thread::spawn(move || post.send(Event::Drives(folders::drives())));
    }

    pub fn number(&self) -> u64 {
        self.next.replace(self.next.get() + 1)
    }

    pub fn control(&self) -> &Window {
        &self.control
    }

    /// The window the user is in, or was in last.
    fn front(&self) -> Option<Rc<Frame>> {
        let frames = self.frames.borrow();
        let active = frames.iter().find(|f| f.window().is_foreground());
        active.or(frames.last()).cloned()
    }

    fn start(self: &Rc<Self>, requests: Vec<Request>) {
        for request in requests {
            match request {
                Request::NewWindow => {
                    let tabs = match self.settings.get().files.opening {
                        Opening::LastTabs if self.frames.borrow().is_empty() => self.last_tabs(),
                        _ => vec![vec![self.first_place()]],
                    };
                    self.open_window(tabs, None);
                }
                Request::Open(place) => {
                    self.bring(place, Vec::new());
                }
                Request::Select(path) => {
                    let path = folders::long_path(&path);
                    let place = parent(&path).map_or(Place::Home, Place::Folder);
                    self.bring(place, vec![leaf(&path).to_string()]);
                }
                Request::Properties(paths) => {
                    let paths = paths.iter().map(|p| folders::long_path(p)).collect();
                    let owner = self.front().map_or(Window::none(), |f| f.window());
                    properties::open(self, &owner, paths);
                }
                Request::Quit => {
                    if self.idle() {
                        window::quit();
                    }
                }
                Request::EmptyBin => {
                    let owner = self.front().map_or(Window::none(), |f| f.window());
                    sheets::ask_to_empty_bin(self, &owner);
                }
            }
        }
    }

    /// Show a place for another program: in the current window or a new one.
    fn bring(self: &Rc<Self>, place: Place, names: Vec<String>) {
        let place = written_out(place);
        // A path to a file means that file in its folder.
        let (place, names) = match place {
            Place::Folder(path) if !is_server(&path) && Path::new(&path).is_file() => (
                parent(&path).map_or(Place::Home, Place::Folder),
                vec![leaf(&path).to_string()],
            ),
            place => (place, names),
        };
        let front = self.front().filter(|_| self.settings.get().files.in_tabs);
        let frame = match front {
            Some(frame) => {
                if !frame.shows(&place) {
                    frame.open_tab(place, true);
                }
                frame
            }
            None => match self.open_window(vec![vec![place]], None) {
                Some(frame) => frame,
                None => return,
            },
        };
        frame.want(names);
        frame.window().bring_forward();
    }

    pub fn first_place(&self) -> Place {
        let folder = |at: usize| folders::main_folders().get(at).cloned().map(Place::Folder);
        let place = match self.settings.get().files.opening {
            Opening::Downloads => folder(1),
            Opening::Documents => folder(2),
            Opening::Home | Opening::LastTabs => None,
        };
        place.unwrap_or(Place::Home)
    }

    fn last_tabs(&self) -> Vec<Vec<Place>> {
        let tabs: Vec<Vec<Place>> = store("files-session")
            .load()
            .iter()
            .filter_map(|l| l.strip_prefix("tab\t"))
            .map(|l| l.split('\t').filter_map(Place::from_line).take(2).collect())
            .filter(|panes: &Vec<Place>| !panes.is_empty())
            .collect();
        if tabs.is_empty() {
            vec![vec![Place::Home]]
        } else {
            tabs
        }
    }

    /// Where a new window goes, and whether it fills the screen.
    fn window_area(&self) -> (Rect, bool) {
        let monitors = monitor::all();
        let (x, y) = window::cursor();
        let here = monitors.iter().find(|m| m.area.contains(x, y));
        let here = here.or(monitors.first());
        let (work, dpi) = here.map_or((Rect::default(), 96), |m| (m.work, m.dpi));
        let px = |v| crate_common::layout::scale(v, dpi);
        if let Some(front) = self.front() {
            // A step down and to the right, so that both can be seen.
            let a = front.window().normal_area();
            let by = px(32);
            let moved = Rect {
                left: a.left + by,
                top: a.top + by,
                right: a.right + by,
                bottom: a.bottom + by,
            };
            if monitors.iter().any(|m| {
                m.work.contains(moved.left, moved.top) && moved.bottom <= m.work.bottom + by
            }) {
                return (moved, false);
            }
        }
        let saved = store("files-session").load();
        let saved = saved.iter().find_map(|l| {
            let mut n = l
                .strip_prefix("window\t")?
                .split('\t')
                .map(str::parse::<i32>);
            let mut next = || n.next()?.ok();
            let area = Rect {
                left: next()?,
                top: next()?,
                right: next()?,
                bottom: next()?,
            };
            Some((area, next()? == 1))
        });
        if let Some((a, maximised)) = saved {
            // The monitor it was on may be gone.
            let middle = ((a.left + a.right) / 2, a.top + 10);
            let sensible = a.width() > 300 && a.height() > 200;
            if sensible && monitors.iter().any(|m| m.work.contains(middle.0, middle.1)) {
                return (a, maximised);
            }
        }
        let (w, h) = (px(1180).min(work.width()), px(740).min(work.height()));
        let left = work.left + (work.width() - w) / 2;
        let top = work.top + (work.height() - h) / 2;
        let area = Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        (area, false)
    }

    pub fn open_window(
        self: &Rc<Self>,
        tabs: Vec<Vec<Place>>,
        area: Option<Rect>,
    ) -> Option<Rc<Frame>> {
        if self.frames.borrow().is_empty() {
            self.load_widths();
            // Free space may have changed since the last window.
            self.look_for_drives();
        }
        let (area, maximised) = area.map_or_else(|| self.window_area(), |a| (a, false));
        match Frame::open(self, area, maximised) {
            Ok(frame) => {
                self.frames.borrow_mut().push(frame.clone());
                for panes in tabs {
                    frame.add_tab(panes);
                }
                frame.show(maximised);
                Some(frame)
            }
            Err(e) => {
                self.log.write(&format!("no window: {e}"));
                None
            }
        }
    }

    fn load_widths(&self) {
        let mut columns: Vec<(SortBy, i32, bool)> = Vec::new();
        for line in store("files-session").load() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[..] {
                ["side", width] => {
                    let width = width.parse().unwrap_or(212);
                    self.side.set(width.clamp(0, 600));
                }
                ["preview", on, width] => {
                    self.preview.set(on == "on");
                    let width = width.parse().unwrap_or(300);
                    self.preview_width.set(width.clamp(160, 1200));
                }
                ["column", name, width, on] => {
                    if let (Some(by), Ok(width)) = (SortBy::from_word(name), width.parse::<i32>()) {
                        columns.push((by, width.clamp(50, 800), on == "on"));
                    }
                }
                _ => {}
            }
        }
        for column in COLUMNS {
            if !columns.iter().any(|c| c.0 == column.0) {
                columns.push(column);
            }
        }
        self.columns.replace(columns);
    }

    /// A window closes. The last one says how the next one looks.
    pub fn closed(&self, frame: &Rc<Frame>, places: Vec<Vec<Place>>) {
        let window = frame.window();
        let (a, maximised) = (window.normal_area(), window.is_maximised());
        let mut lines = vec![
            format!(
                "window\t{}\t{}\t{}\t{}\t{}",
                a.left,
                a.top,
                a.right,
                a.bottom,
                i32::from(maximised)
            ),
            format!("side\t{}", self.side.get()),
            format!(
                "preview\t{}\t{}",
                if self.preview.get() { "on" } else { "off" },
                self.preview_width.get()
            ),
        ];
        for (by, width, on) in self.columns.borrow().iter() {
            let on = if *on { "on" } else { "off" };
            lines.push(format!("column\t{}\t{width}\t{on}", by.word()));
        }
        for panes in places {
            let places: Vec<String> = panes.iter().map(Place::to_line).collect();
            lines.push(format!("tab\t{}", places.join("\t")));
        }
        self.keep("files-session", lines);
        self.frames.borrow_mut().retain(|f| !Rc::ptr_eq(f, frame));
    }

    fn idle(&self) -> bool {
        let busy = !self.jobs.borrow().is_empty() || form::count() > 0;
        self.frames.borrow().is_empty() && !busy
    }

    /// End some time after the last window closed. Starting takes much longer
    /// than opening a window, so whoever comes back soon should not wait again.
    pub fn quit_if_idle(&self) {
        if self.idle() {
            self.control.start_timer(TIMER_QUIT, STAY_READY_MS, 10_000);
        }
    }

    /// Save a list, without making the window wait for the disk.
    fn keep(&self, name: &'static str, lines: Vec<String>) {
        if let Err(e) = store(name).save(&lines) {
            self.log.write(&format!("could not save {name}: {e}"));
        }
    }

    pub fn save_tags(&self) {
        self.keep("files-tags", self.tags.borrow().to_lines());
    }

    pub fn save_views(&self) {
        self.keep("files-views", self.views.borrow().to_lines());
    }

    pub fn save_rules(&self) {
        self.keep("files-rules", rules::to_lines(&self.tidies.borrow()));
    }

    pub fn set_pins(&self, pins: Vec<String>) {
        self.keep("files-pins", pins.clone());
        self.pins.replace(pins);
        self.each(|f| f.side_changed());
    }

    pub fn each(&self, act: impl Fn(&Rc<Frame>)) {
        let frames = self.frames.borrow().clone();
        frames.iter().for_each(act);
    }

    pub fn use_settings(&self, settings: Settings) {
        self.settings.set(settings);
        if let Err(e) = session::save_settings(&settings) {
            self.log.write(&format!("could not save settings: {e}"));
        }
        self.apply_settings();
    }

    fn apply_settings(&self) {
        let theme = Theme::of(&self.settings.get());
        if self.theme.replace(theme) != theme {
            window::dark_menus(theme.dark);
        }
        self.each(|f| f.settings_changed());
    }

    /// `Text Document` and so on. Asking Windows every time would be slow.
    pub fn kind(&self, entry: &Entry) -> Rc<str> {
        if let Some(kind) = entry.network_kind() {
            return kind.into();
        }
        let key = if entry.is_folder() {
            "\\".to_string()
        } else {
            entry.extension()
        };
        let mut kinds = self.kinds.borrow_mut();
        let make = || icons::type_name(&entry.extension(), entry.is_folder()).into();
        kinds.entry(key).or_insert_with(make).clone()
    }

    /// Whether adding up folders on this drive is quick and bothers nobody.
    pub fn is_local(&self, path: &str) -> bool {
        use crate_common::files::entry::Extra;
        self.drives.borrow().iter().any(|d| {
            let same = d.path.as_deref().is_some_and(|root| path.starts_with(root));
            let local = matches!(
                d.extra.as_deref(),
                Some(Extra::Drive {
                    kind: "Local disk",
                    ..
                })
            );
            same && local
        })
    }

    pub fn open_file(&self, path: &str) {
        let (post, path) = (self.post.clone(), path.to_string());
        std::thread::spawn(move || {
            let _com = Com::for_shell();
            if let Err(e) = shell::open_file(&path) {
                post.send(Event::Done {
                    job: 0,
                    changes: Vec::new(),
                    problem: Some(e.message()),
                });
            }
        });
    }

    // ---- Operations ----

    pub fn work(&self, work: Work, after: After) {
        self.begin(work, Way::New, after);
    }

    /// Work that does not show up under Undo.
    pub fn work_aside(&self, work: Work, after: After) {
        self.begin(work, Way::Aside, after);
    }

    fn begin(&self, work: Work, way: Way, after: After) {
        // Windows does not let anybody move or delete a file that plays.
        if !matches!(
            work,
            Work::Files(Operation::Copy { .. }) | Work::Compress { .. }
        ) {
            self.each(|f| f.stop_media());
        }
        let number = self.number();
        workers::work(&self.post, number, work.clone());
        let job = Job { work, way, after };
        self.jobs.borrow_mut().insert(number, job);
        self.each(|f| f.redraw());
    }

    pub fn running(&self) -> usize {
        self.jobs.borrow().len()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.borrow().is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.borrow().is_empty()
    }

    pub fn undo(&self, back: bool) {
        let (from, way) = if back {
            (&self.undo, Way::Undo)
        } else {
            (&self.redo, Way::Redo)
        };
        let work = from.borrow_mut().pop();
        if let Some(work) = work {
            self.begin(work, way, After::default());
        }
    }

    fn done(self: &Rc<Self>, number: u64, changes: Vec<Change>, problem: Option<String>) {
        let job = self.jobs.borrow_mut().remove(&number);
        if let Some(problem) = &problem {
            self.log.write(&format!("operation failed: {problem}"));
            let pane = job.as_ref().and_then(|j| j.after.pane);
            let frame = pane.and_then(|p| self.frame_of(p)).or_else(|| self.front());
            if let Some(frame) = frame {
                frame.say(problem);
            }
        }
        let Some(job) = job else { return };
        let copied = matches!(job.work, Work::Files(Operation::Copy { .. }));
        if !copied {
            self.follow(&changes);
        }
        let back = inverse(&job.work, &changes).filter(|_| job.way != Way::Aside);
        if let Some(back) = back {
            let to = match job.way {
                Way::Undo => &self.redo,
                _ => &self.undo,
            };
            let mut to = to.borrow_mut();
            to.push(back);
            if to.len() > 100 {
                to.remove(0);
            }
            if job.way == Way::New {
                self.redo.borrow_mut().clear();
            }
        }
        if let Some(frame) = job.after.pane.and_then(|p| self.frame_of(p)) {
            let names = changes.iter().map(|c| leaf(&c.to).to_string()).collect();
            if job.after.select {
                frame.select_later(job.after.pane, names, job.after.rename);
            }
        }
        if let (Some(path), None) = (&job.after.open, &problem) {
            self.open_file(path);
        }
        self.each(|f| f.files_changed(&changes));
        self.quit_if_idle();
    }

    /// Tags and pins go along with files that moved.
    fn follow(&self, changes: &[Change]) {
        let mut tagged = false;
        let mut pins = self.pins.borrow().clone();
        for c in changes.iter().filter(|c| !c.from.is_empty()) {
            tagged |= self.tags.borrow_mut().moved(&c.from, &c.to);
            for pin in &mut pins {
                if pin.eq_ignore_ascii_case(&c.from) {
                    pin.clone_from(&c.to);
                }
            }
        }
        if tagged {
            self.save_tags();
        }
        if pins != *self.pins.borrow() {
            // A pin to the recycle bin would be of no use.
            pins.retain(|p| !p.to_lowercase().contains(r"\$recycle.bin\"));
            self.set_pins(pins);
        }
    }

    fn frame_of(&self, pane: u64) -> Option<Rc<Frame>> {
        self.frames.borrow().iter().find(|f| f.has(pane)).cloned()
    }

    // ---- Messages ----

    fn event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Listed {
                pane,
                run,
                entries,
                last,
            } => {
                if let Some(frame) = self.frame_of(pane) {
                    frame.listed(pane, run, entries, last);
                }
            }
            Event::Failed { pane, run, problem } => {
                if let Some(frame) = self.frame_of(pane) {
                    frame.failed(pane, run, problem);
                }
            }
            Event::Found {
                pane,
                run,
                entries,
                last,
            } => {
                if let Some(frame) = self.frame_of(pane) {
                    frame.found(pane, run, entries, last);
                }
            }
            Event::Icon(key, image) => {
                self.icons.put(key, image);
                self.each(|f| f.redraw());
            }
            Event::Size {
                path,
                modified,
                contents,
            } => {
                self.sizes.put(&path, modified, contents);
                self.each(|f| f.measured(&path, contents));
            }
            Event::Branches(path, names) => {
                self.branches
                    .borrow_mut()
                    .insert(path.to_lowercase(), names);
                self.each(|f| f.side_changed());
            }
            Event::Drives(drives) => {
                self.drives.replace(drives);
                self.each(|f| f.drives_changed());
            }
            Event::Done {
                job,
                changes,
                problem,
            } => self.done(job, changes, problem),
            Event::Preview { run, content } => {
                // Only one pane can still be waiting for this run.
                let content = Cell::new(Some(content));
                self.each(|f| f.previewed(run, &content));
            }
        }
    }

    fn message(self: &Rc<Self>, message: Message<'_>) -> Option<isize> {
        const WM_DEVICECHANGE: u32 = 0x0219;
        match message {
            Message::Timer(TIMER_QUIT) => {
                self.control.stop_timer(TIMER_QUIT);
                if self.idle() {
                    window::quit();
                }
            }
            Message::Posted(POST_EVENTS) => {
                let awake = &self.post.awake;
                awake.store(false, std::sync::atomic::Ordering::Release);
                while let Ok(event) = self.events.try_recv() {
                    self.event(event);
                }
            }
            // A watched folder changed. The value is the pane that shows it.
            Message::Posted(pane) => {
                if let Some(frame) = self.frame_of(pane as u64) {
                    frame.folder_changed(pane as u64);
                }
            }
            Message::CopyData { kind, bytes } if kind == FILES_REQUEST => {
                let text = String::from_utf8_lossy(bytes).into_owned();
                let arguments: Vec<String> =
                    text.lines().take(10_000).map(str::to_string).collect();
                self.start(requests(&arguments));
                self.quit_if_idle();
                return Some(1);
            }
            Message::Other { id, .. } if id == self.settings_message => {
                let settings = session::settings();
                if self.settings.replace(settings) != settings {
                    self.apply_settings();
                }
            }
            Message::Other {
                id: WM_DEVICECHANGE,
                ..
            } => self.look_for_drives(),
            Message::SettingChange => {
                self.apply_settings();
                return None;
            }
            _ => return None,
        }
        Some(0)
    }
}

/// The same place, without short names in its path.
pub fn written_out(place: Place) -> Place {
    match place {
        Place::Folder(path) => Place::Folder(folders::long_path(&path)),
        Place::Zip { file, inside } => Place::Zip {
            file: folders::long_path(&file),
            inside,
        },
        place => place,
    }
}

/// What takes an operation back.
fn inverse(work: &Work, changes: &[Change]) -> Option<Work> {
    if changes.is_empty() {
        return None;
    }
    let results = || changes.iter().map(|c| c.to.clone()).collect();
    let back = || {
        let pairs = changes.iter().rev();
        pairs.map(|c| (c.to.clone(), c.from.clone())).collect()
    };
    Some(match work {
        Work::Files(Operation::Delete { .. }) => Work::Restore(back()),
        Work::Files(Operation::Move { .. } | Operation::Rename { .. } | Operation::Put(_)) => {
            Work::Files(Operation::Put(back()))
        }
        Work::Files(Operation::Erase { .. }) | Work::EmptyBin => return None,
        Work::Files(
            Operation::Copy { .. } | Operation::NewFolder { .. } | Operation::NewFile { .. },
        )
        | Work::Restore(_)
        | Work::Extract { .. }
        | Work::Compress { .. }
        | Work::Link { .. } => Work::Files(Operation::Delete { files: results() }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(all: &[&str]) -> Vec<String> {
        all.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn understands_what_other_programs_ask_for() {
        assert_eq!(requests(&[]), [Request::NewWindow]);
        let folder = |p: &str| Request::Open(Place::Folder(p.into()));
        assert_eq!(requests(&words(&["C:"])), [folder(r"C:\")]);
        assert_eq!(
            requests(&words(&["D:/a/", "E:\\b"])),
            [folder(r"D:\a"), folder(r"E:\b")]
        );
        assert_eq!(
            requests(&words(&["recycle-bin"])),
            [Request::Open(Place::RecycleBin)]
        );
        let select = Request::Select(r"C:\a\b.txt".into());
        assert_eq!(requests(&words(&["--select", r"C:\a\b.txt"])), [select]);
        assert_eq!(requests(&words(&["nonsense"])), [Request::NewWindow]);
    }

    #[test]
    fn every_operation_knows_the_way_back() {
        let change = Change {
            from: "a".into(),
            to: "b".into(),
        };
        let one = std::slice::from_ref(&change);
        let put = inverse(
            &Work::Files(Operation::Rename {
                file: "a".into(),
                name: "b".into(),
            }),
            one,
        );
        let expected = |w: Option<Work>, f: &str| format!("{w:?}").contains(f);
        assert!(expected(put, r#"Put([("b", "a")])"#));
        let delete = Work::Files(Operation::Delete {
            files: words(&["a"]),
        });
        assert!(expected(inverse(&delete, one), r#"Restore([("b", "a")])"#));
        assert!(expected(inverse(&Work::Restore(Vec::new()), one), "Delete"));
        assert!(inverse(&Work::EmptyBin, one).is_none());
        assert!(inverse(&delete, &[]).is_none());
    }
}
