//! Everything that may take long, on threads of its own. Results come back as
//! events, which the control window hands to whoever still wants them.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::os::windows::process::CommandExt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};

use crate_common::files::entry::{can_extract, Entry, Extra, Kind, READ_ONLY, SYSTEM};
use crate_common::files::filter::{Context, Filter};
use crate_common::files::place::Place;
use crate_common::files::zip;
use crate_win::com::Com;
use crate_win::draw::Image;
use crate_win::files::{self, Change, Operation};
use crate_win::folders::{self, Contents};
use crate_win::icons;
use crate_win::network;
use crate_win::window::Poster;

use crate::preview::{self, Content};

/// The control window drains the events when this arrives.
pub const POST_EVENTS: usize = usize::MAX;

pub enum Event {
    /// What is in a folder: all of it, or the start while it is still read.
    Listed {
        pane: u64,
        run: u64,
        entries: Vec<Entry>,
        last: bool,
    },
    Failed {
        pane: u64,
        run: u64,
        problem: String,
    },
    /// More search results.
    Found {
        pane: u64,
        run: u64,
        entries: Vec<Entry>,
        last: bool,
    },
    Icon(IconKey, Option<Image>),
    Size {
        path: String,
        modified: u64,
        contents: Contents,
    },
    Drives(Vec<Entry>),
    /// The folders inside a folder, for the tree at the side.
    Branches(String, Vec<String>),
    Done {
        job: u64,
        changes: Vec<Change>,
        problem: Option<String>,
    },
    Preview {
        run: u64,
        content: Content,
    },
}

/// Sends events from any thread.
#[derive(Clone)]
pub struct Post {
    pub events: Sender<Event>,
    pub poster: Poster,
    /// Set while a wake-up is on its way, so that there is only ever one.
    pub awake: Arc<AtomicBool>,
}

impl Post {
    pub fn send(&self, event: Event) {
        if self.events.send(event).is_ok() && !self.awake.swap(true, Ordering::AcqRel) {
            self.poster.post(POST_EVENTS);
        }
    }
}

/// What the file system said, in words.
fn explain(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    // What Windows says when nobody answers: no such name, path or route.
    if let Some(51 | 53 | 64 | 67 | 1203 | 1222 | 1231 | 1232) = e.raw_os_error() {
        return "This cannot be reached on the network. Is the computer on, and is the name right?"
            .into();
    }
    match e.kind() {
        K::NotFound => "This folder is not there any more".into(),
        K::PermissionDenied => "You do not have permission to open this folder".into(),
        K::InvalidData => "This archive cannot be read".into(),
        _ => match e.raw_os_error() {
            Some(1326 | 86) => "The name or password was not right".into(),
            Some(21) => "The drive is not ready. Is there a disk in it?".into(),
            _ => format!("This folder cannot be opened. {e}"),
        },
    }
}

/// What a listing needs besides the place.
pub struct Wish {
    pub pane: u64,
    pub run: u64,
    pub place: Place,
    pub stop: Arc<AtomicBool>,
    pub pins: Vec<String>,
    pub recent: bool,
    /// The files with the tag that is shown.
    pub tagged: Vec<String>,
}

const RECENT: usize = 18;

pub fn list(post: &Post, wish: Wish) {
    let post = post.clone();
    std::thread::spawn(move || {
        let Wish { pane, run, .. } = wish;
        let send = |entries, last| {
            post.send(Event::Listed {
                pane,
                run,
                entries,
                last,
            });
        };
        let fail = |e: std::io::Error| {
            post.send(Event::Failed {
                pane,
                run,
                problem: explain(&e),
            });
        };
        match &wish.place {
            Place::Home => home(&wish, send),
            Place::Network => {
                let _com = Com::for_shell();
                let mut told = 0;
                let all = network::computers(|known| {
                    if known.len() > told {
                        told = known.len();
                        send(known.to_vec(), false);
                    }
                    !wish.stop.load(Ordering::Relaxed)
                });
                send(all, true);
            }
            Place::Folder(path) => {
                let partly = |entries: &[Entry]| {
                    send(entries.to_vec(), false);
                    !wish.stop.load(Ordering::Relaxed)
                };
                let read = match folders::read(path, partly) {
                    Err(e) if network::wants_sign_in(path, &e) && network::sign_in(path) => {
                        folders::read(path, partly)
                    }
                    read => read,
                };
                match read {
                    Ok(entries) => send(entries, true),
                    Err(e) => fail(e),
                }
            }
            Place::RecycleBin => send(folders::recycle_bin(), true),
            Place::Tag(_) => send(folders::describe(&wish.tagged), true),
            Place::Zip { file, inside } => match folders::read_zip(file) {
                Ok(items) => send(zip::folder(&items, inside), true),
                Err(e) => fail(e),
            },
            Place::Search { root, query } => search(&post, &wish, root, query),
        }
    });
}

fn home(wish: &Wish, send: impl Fn(Vec<Entry>, bool)) {
    let grouped = |paths: &[String], group: &'static str| {
        let mut entries = folders::describe(paths);
        entries
            .iter_mut()
            .for_each(|e| e.extra = Some(Box::new(Extra::Group(group))));
        entries
    };
    let mut all = grouped(&wish.pins, "Quick access");
    all.extend(folders::drives());
    if wish.recent {
        // Following shortcuts takes a moment. The rest need not wait for it.
        send(all.clone(), false);
        if let Ok(_com) = Com::for_shell() {
            all.extend(grouped(&folders::recent(RECENT), "Recent files"));
        }
    }
    send(all, true);
}

/// How often search results are shown, in milliseconds.
const SHOW_EVERY: u128 = 120;

fn search(post: &Post, wish: &Wish, root: &str, query: &str) {
    let filter = Filter::parse(query);
    let now = folders::now();
    let waiting = Mutex::new((Vec::new(), std::time::Instant::now()));
    let send = |entries, last| {
        post.send(Event::Found {
            pane: wish.pane,
            run: wish.run,
            entries,
            last,
        });
    };
    folders::search(
        root,
        &wish.stop,
        |e| filter.matches(e, &Context { now, tag: None }),
        |entries| {
            let Ok(mut waiting) = waiting.lock() else {
                return;
            };
            waiting.0.extend(entries);
            if waiting.1.elapsed().as_millis() > SHOW_EVERY {
                waiting.1 = std::time::Instant::now();
                send(std::mem::take(&mut waiting.0), false);
            }
        },
    );
    let rest = waiting.into_inner().map(|w| w.0).unwrap_or_default();
    send(rest, true);
}

/// Read which folders are inside a folder.
pub fn branches(post: &Post, path: String) {
    let post = post.clone();
    std::thread::spawn(move || {
        let mut names: Vec<String> = folders::read(&path, |_| true)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.is_folder() && !e.is_hidden() && !e.is_system())
            .map(|e| e.name)
            .collect();
        names.sort_by(|a, b| crate_common::files::sort::natural(a, b));
        post.send(Event::Branches(path, names));
    });
}

pub fn preview(post: &Post, run: u64, entry: Entry, path: String, room: (u32, u32)) {
    let post = post.clone();
    std::thread::spawn(move || {
        let _com = Com::for_shell();
        let content = preview::load(&entry, &path, room);
        post.send(Event::Preview { run, content });
    });
}

/// A picture for a file. Most files share the one of their type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IconKey {
    Type {
        ending: String,
        folder: bool,
        size: i32,
    },
    Network {
        computer: bool,
        size: i32,
    },
    File {
        path: String,
        modified: u64,
        size: i32,
    },
}

impl IconKey {
    pub fn of_type(entry: &Entry, size: i32) -> IconKey {
        if let Some(kind) = entry.network_kind() {
            let computer = kind == "Computer";
            return IconKey::Network { computer, size };
        }
        IconKey::Type {
            ending: entry.extension(),
            folder: entry.is_folder(),
            size,
        }
    }

    /// The key for a picture of this very file, if it can have one.
    pub fn own(entry: &Entry, path: impl FnOnce() -> String, size: i32) -> Option<IconKey> {
        // Asking a computer for its picture could take seconds.
        if entry.network_kind().is_some() {
            return None;
        }
        let large = size >= 40;
        let own = if entry.is_folder() {
            // Folders with a picture of their own are marked like this.
            large || entry.is_drive() || entry.attributes & (READ_ONLY | SYSTEM) != 0
        } else {
            let ending = entry.extension();
            let has_icon = matches!(
                ending.as_str(),
                "exe" | "lnk" | "url" | "ico" | "cur" | "msc" | "scr" | "appref-ms"
            );
            let has_picture = !can_extract(&ending)
                && !matches!(
                    Kind::of(&ending),
                    Kind::Code | Kind::Archive | Kind::Program
                );
            has_icon || (large && has_picture)
        };
        own.then(|| IconKey::File {
            path: path(),
            modified: entry.modified,
            size,
        })
    }

    fn load(&self) -> Option<Image> {
        match self {
            IconKey::Type {
                ending,
                folder,
                size,
            } => icons::for_type(ending, *folder, *size),
            IconKey::Network { computer, size } => icons::for_network(*computer, *size),
            IconKey::File { path, size, .. } => icons::from_path(path, *size, *size >= 40),
        }
    }
}

type Waiting = Arc<(Mutex<VecDeque<IconKey>>, Condvar)>;

/// Loads icons on a few threads, the ones asked for last first: those are the
/// ones on the screen.
pub struct Icons {
    waiting: Waiting,
    /// `None` while it is being loaded, or if there is none.
    known: RefCell<HashMap<IconKey, Option<Rc<Image>>>>,
    bytes: std::cell::Cell<usize>,
}

const ICON_THREADS: usize = 4;
/// Requests beyond this many are for files that scrolled past long ago.
const MOST_WAITING: usize = 400;
const MOST_BYTES: usize = 160 << 20;

impl Icons {
    pub fn new(post: &Post) -> Icons {
        let waiting = Waiting::default();
        for _ in 0..ICON_THREADS {
            let (waiting, post) = (waiting.clone(), post.clone());
            std::thread::spawn(move || {
                let _com = Com::for_shell();
                loop {
                    let key = {
                        let Ok(mut keys) = waiting.0.lock() else {
                            return;
                        };
                        loop {
                            if let Some(key) = keys.pop_back() {
                                break key;
                            }
                            keys = match waiting.1.wait(keys) {
                                Ok(keys) => keys,
                                Err(_) => return,
                            };
                        }
                    };
                    let image = key.load();
                    post.send(Event::Icon(key, image));
                }
            });
        }
        Icons {
            waiting,
            known: RefCell::default(),
            bytes: Default::default(),
        }
    }

    /// The picture for a key, or `None` until it is there.
    fn ask(&self, key: IconKey) -> Option<Rc<Image>> {
        let mut known = self.known.borrow_mut();
        if let Some(image) = known.get(&key) {
            return image.clone();
        }
        if let Ok(mut keys) = self.waiting.0.lock() {
            if keys.len() >= MOST_WAITING {
                if let Some(old) = keys.pop_front() {
                    known.remove(&old);
                }
            }
            keys.push_back(key.clone());
            self.waiting.1.notify_one();
        }
        known.insert(key, None);
        None
    }

    /// The best picture there is right now. Better ones cause an event later.
    pub fn get(
        &self,
        entry: &Entry,
        path: impl FnOnce() -> String,
        size: i32,
    ) -> Option<Rc<Image>> {
        let own = IconKey::own(entry, path, size).and_then(|key| self.ask(key));
        own.or_else(|| self.ask(IconKey::of_type(entry, size)))
    }

    pub fn put(&self, key: IconKey, image: Option<Image>) {
        let mut known = self.known.borrow_mut();
        let Some(image) = image else {
            // Stays `None`, so nobody asks again.
            known.insert(key, None);
            return;
        };
        let bytes = self.bytes.get() + (image.width * image.height * 4) as usize;
        if bytes > MOST_BYTES {
            known.retain(|key, _| !matches!(key, IconKey::File { .. }));
            self.bytes.set(0);
        } else {
            self.bytes.set(bytes);
        }
        known.insert(key, Some(Rc::new(image)));
    }
}

/// A folder to measure, and what stops it.
struct Measure {
    path: String,
    modified: u64,
    stop: Arc<AtomicBool>,
}

/// Adds up folder sizes, one folder after the other.
pub struct Sizes {
    waiting: Arc<(Mutex<VecDeque<Measure>>, Condvar)>,
    /// By path in lower case, with the date the folder had then.
    known: RefCell<HashMap<String, (u64, Contents)>>,
}

impl Sizes {
    pub fn new(post: &Post) -> Sizes {
        let waiting = Arc::<(Mutex<VecDeque<Measure>>, Condvar)>::default();
        let (queue, post) = (waiting.clone(), post.clone());
        std::thread::spawn(move || loop {
            let next = {
                let Ok(mut all) = queue.0.lock() else {
                    return;
                };
                loop {
                    if let Some(next) = all.pop_front() {
                        break next;
                    }
                    all = match queue.1.wait(all) {
                        Ok(all) => all,
                        Err(_) => return,
                    };
                }
            };
            if let Some(contents) = folders::measure(&next.path, &next.stop) {
                post.send(Event::Size {
                    path: next.path,
                    modified: next.modified,
                    contents,
                });
            }
        });
        Sizes {
            waiting,
            known: RefCell::default(),
        }
    }

    pub fn known(&self, path: &str, modified: u64) -> Option<Contents> {
        let known = self.known.borrow();
        let (when, contents) = known.get(&path.to_lowercase())?;
        (*when == modified).then_some(*contents)
    }

    pub fn put(&self, path: &str, modified: u64, contents: Contents) {
        let mut known = self.known.borrow_mut();
        if known.len() > 50_000 {
            known.clear();
        }
        known.insert(path.to_lowercase(), (modified, contents));
    }

    /// Measure everything again the next time.
    pub fn clear(&self) {
        self.known.borrow_mut().clear();
    }

    pub fn ask(&self, folders: Vec<(String, u64)>, stop: &Arc<AtomicBool>) {
        let Ok(mut waiting) = self.waiting.0.lock() else {
            return;
        };
        waiting.retain(|m| !m.stop.load(Ordering::Relaxed));
        // The folder the user looks at now comes first.
        for (path, modified) in folders.into_iter().rev() {
            waiting.push_front(Measure {
                path,
                modified,
                stop: stop.clone(),
            });
        }
        self.waiting.1.notify_one();
    }
}

/// Something that changes files.
#[derive(Debug, Clone)]
pub enum Work {
    Files(Operation),
    /// Bring files back from the recycle bin.
    Restore(Vec<(String, String)>),
    EmptyBin,
    /// Unpack into a folder, which is made if needed. `only` is one file.
    Extract {
        archive: String,
        to: String,
        only: Option<String>,
    },
    /// Pack files from one folder.
    Compress {
        folder: String,
        names: Vec<String>,
        archive: String,
    },
    Link {
        files: Vec<String>,
        folder: String,
    },
}

pub fn work(post: &Post, job: u64, work: Work) {
    let post = post.clone();
    std::thread::spawn(move || {
        let _com = Com::for_shell();
        let (changes, problem) = match run(&work) {
            Ok(changes) => (changes, None),
            Err(problem) => (Vec::new(), Some(problem)),
        };
        post.send(Event::Done {
            job,
            changes,
            problem,
        });
    });
}

/// Windows says this when the user stopped the operation. That is no problem.
const CANCELLED: [i32; 2] = [0x8007_04C7_u32 as i32, 0x8027_0000_u32 as i32];

fn run(work: &Work) -> Result<Vec<Change>, String> {
    let told = |result: crate_win::Result<Vec<Change>>| match result {
        Err(e) if CANCELLED.contains(&e.code().0) => Ok(Vec::new()),
        other => other.map_err(|e| e.message()),
    };
    let made = |to: &str| {
        vec![Change {
            from: String::new(),
            to: to.into(),
        }]
    };
    match work {
        Work::Files(operation) => told(files::run(operation)),
        Work::Restore(bin) => told(files::restore(bin)),
        Work::EmptyBin => told(files::empty_recycle_bin().map(|()| Vec::new())),
        Work::Extract { archive, to, only } => {
            let new = !std::path::Path::new(to).exists();
            std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
            // `-k` never replaces a file that is there already.
            let mut arguments = vec!["-xkf", archive, "-C", to];
            if let Some(only) = only {
                arguments.push(only);
            }
            let result = tar(&arguments, None);
            if result.is_err() && new {
                // Only succeeds if nothing came out at all.
                let _ = std::fs::remove_dir(to);
            }
            pass_on_origin(archive, to);
            result.map(|()| if new { made(to) } else { Vec::new() })
        }
        Work::Compress {
            folder,
            names,
            archive,
        } => {
            let mut arguments = vec!["-a", "-cf", archive];
            // `--` ends the options, so a name may start with a dash. An @
            // would mean "the contents of this archive".
            arguments.push("--");
            let safe: Vec<String> = names
                .iter()
                .map(|n| {
                    if n.starts_with('@') {
                        format!("./{n}")
                    } else {
                        n.clone()
                    }
                })
                .collect();
            arguments.extend(safe.iter().map(String::as_str));
            let result = tar(&arguments, Some(folder));
            if result.is_err() {
                let _ = std::fs::remove_file(archive);
            }
            result.map(|()| made(archive))
        }
        Work::Link { files, folder } => {
            let mut changes = Vec::new();
            for file in files {
                let name = crate_common::files::place::leaf(file).trim_end_matches(':');
                let name = format!("{name} - Shortcut.lnk");
                let taken = |n: &str| std::path::Path::new(folder).join(n).exists();
                let name = crate_common::files::entry::free_name(&name, false, taken);
                let at = crate_common::files::entry::join(folder, &name);
                folders::make_link(file, &at).map_err(|e| e.message())?;
                changes.extend(made(&at));
            }
            Ok(changes)
        }
    }
}

/// Windows notes on a file that it came from the internet, and warns before
/// running it. What is unpacked from such a file gets the same note.
fn pass_on_origin(archive: &str, to: &str) {
    const NOTE: &str = ":Zone.Identifier";
    let Ok(note) = std::fs::read(format!("{archive}{NOTE}")) else {
        return;
    };
    let mut folders = vec![std::path::PathBuf::from(to)];
    while let Some(folder) = folders.pop() {
        for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => folders.push(e.path()),
                Ok(t) if t.is_file() => {
                    let mut path = e.path().into_os_string();
                    path.push(NOTE);
                    let _ = std::fs::write(path, &note);
                }
                _ => {}
            }
        }
    }
}

/// Run the archive program that comes with Windows.
fn tar(arguments: &[&str], folder: Option<&str>) -> Result<(), String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut command = std::process::Command::new(format!(r"{root}\System32\tar.exe"));
    command.args(arguments).creation_flags(CREATE_NO_WINDOW);
    command.stdin(std::process::Stdio::null());
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let first = text.lines().next().unwrap_or("The archive program failed");
    Err(first.trim_start_matches("tar.exe: ").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks_awkward_names() {
        let base = std::env::temp_dir().join(format!("crate-tar-{}", std::process::id()));
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        std::fs::create_dir_all(base.join("in")).unwrap();
        for name in ["-x.txt", "@y.txt", "Grüße.txt"] {
            std::fs::write(base.join("in").join(name), name).unwrap();
        }
        let archive = text(&base.join("all.zip"));
        let names = ["-x.txt", "@y.txt", "Grüße.txt"].map(String::from).to_vec();
        let pack = Work::Compress {
            folder: text(&base.join("in")),
            names: names.clone(),
            archive: archive.clone(),
        };
        run(&pack).unwrap();
        std::fs::write(format!("{archive}:Zone.Identifier"), "ZoneId=3").unwrap();
        let unpack = Work::Extract {
            archive,
            to: text(&base.join("out")),
            only: None,
        };
        let changes = run(&unpack);
        let found = names
            .iter()
            .filter(|n| {
                std::fs::read_to_string(base.join("out").join(n))
                    .ok()
                    .as_ref()
                    == Some(n)
            })
            .count();
        let note = base.join("out").join("Grüße.txt:Zone.Identifier");
        let note = std::fs::read_to_string(note);
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(note.unwrap(), "ZoneId=3");
        assert_eq!(changes.unwrap().len(), 1);
        assert_eq!(found, 3);
    }
}
