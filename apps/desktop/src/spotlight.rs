//! A thread that changes the Windows Spotlight picture once a day.
//!
//! Unless Spotlight is chosen in Windows settings, it only looks whether that
//! has changed and never uses the network.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate_common::calendar::Address;
use crate_common::log::Log;
use crate_common::names::{Mode, SPOTLIGHT};
use crate_common::spotlight::{is_on, offers, Picture, State, FEED};
use crate_common::store::Store;
use crate_win::registry::{read_u32, Hive};
use crate_win::text::local_clock;
use crate_win::{http, session};

use crate::wallpaper::Wallpaper;

/// How long after midnight the picture may change.
const OFTEN: Duration = Duration::from_secs(15 * 60);
/// After a failure, such as at sign-in before the network is up.
const RETRY: Duration = Duration::from_secs(2 * 60);

const MOST_FEED: usize = 1024 * 1024;
const MOST_PICTURE: usize = 32 * 1024 * 1024;

pub enum Command {
    /// Something changed in Windows settings, perhaps the wallpaper.
    Look,
    /// The user wants another picture now.
    Next,
    /// The user wants this picture of the set.
    Choose(String),
}

/// The pictures to choose from while Spotlight is on.
#[derive(Clone, PartialEq)]
pub struct Shown {
    pub pictures: Vec<Picture>,
    /// Which of them is on the desktop. `None` is the picture that Windows has
    /// saved.
    pub chosen: Option<usize>,
}

impl Shown {
    pub fn picture(&self) -> Option<&Picture> {
        self.pictures.get(self.chosen?)
    }
}

/// The wallpaper of Windows, if it comes from Spotlight and nobody else
/// changes it. Explorer does when it is the shell. Whether there is a shell
/// window does not tell, because the host of Store apps makes one too.
fn windows_picture() -> Option<String> {
    if Mode::from_args(std::env::args()) != Some(Mode::Shell) {
        return None;
    }
    let key = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers";
    let kind = read_u32(Hive::CurrentUser, key, "BackgroundType");
    let path = Wallpaper::current().path?;
    is_on(kind, &path).then_some(path)
}

fn store() -> Store {
    Store::new(session::data_dir(), SPOTLIGHT)
}

fn on_desktop(state: &State) -> Shown {
    let chosen = state.pictures.get(state.chosen);
    Shown {
        chosen: chosen
            .filter(|p| Path::new(&p.path).exists())
            .map(|_| state.chosen),
        pictures: state.pictures.clone(),
    }
}

/// What to show before the thread has looked, so that the picture of
/// yesterday does not flash up at sign-in.
pub fn shown() -> Option<Shown> {
    let path = windows_picture()?;
    let mut state = State::from_lines(&store().load());
    state.follow(&path, 0);
    Some(on_desktop(&state))
}

/// Reports `None` while Spotlight is off.
pub fn start(report: impl Fn(Option<Shown>) + Send + 'static) -> Sender<Command> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut worker = Worker {
            store: store(),
            failed: None,
        };
        worker.run(&receive, &report);
    });
    send
}

struct Worker {
    store: Store,
    /// When the last download failed, unless one has worked since.
    failed: Option<Instant>,
}

impl Worker {
    fn run(&mut self, commands: &Receiver<Command>, report: &dyn Fn(Option<Shown>)) {
        let mut command = Command::Look;
        let mut last = None;
        loop {
            let shown = self.look(&command);
            if last.as_ref() != Some(&shown) {
                report(shown.clone());
                last = Some(shown);
            }
            let wait = if self.failed.is_some() { RETRY } else { OFTEN };
            command = match commands.recv_timeout(wait) {
                Ok(command) => command,
                Err(RecvTimeoutError::Timeout) => Command::Look,
                Err(RecvTimeoutError::Disconnected) => return,
            };
        }
    }

    fn look(&mut self, command: &Command) -> Option<Shown> {
        let Some(windows) = windows_picture() else {
            self.failed = None;
            return None;
        };
        let today = local_clock().day;
        let mut state = State::from_lines(&self.store.load());
        let mut changed = state.follow(&windows, today);
        if let Command::Choose(path) = command {
            changed |= state.choose(path, today);
        }
        let next = matches!(command, Command::Next);
        // Windows reports many changes of settings, so do not try every time.
        let may_try = next || self.failed.is_none_or(|at| at.elapsed() >= RETRY);
        if next || (state.is_due(today) && may_try) {
            let new = if state.is_last() {
                self.download(&state)
            } else {
                Some(Vec::new())
            };
            // Without new pictures the old one stays.
            if let Some(new) = new {
                state.advance(new, today);
                changed = true;
            }
        }
        if changed {
            if let Err(e) = self.store.save(&state.to_lines()) {
                log(&format!("could not save the Spotlight pictures: {e}"));
            }
            tidy(&state);
        }
        Some(on_desktop(&state))
    }

    fn download(&mut self, state: &State) -> Option<Vec<Picture>> {
        match download(state) {
            Ok(pictures) => {
                self.failed = None;
                Some(pictures)
            }
            Err(e) => {
                // Once is enough while the computer is offline.
                if self.failed.replace(Instant::now()).is_none() {
                    log(&format!("no new Spotlight pictures: {e}"));
                }
                None
            }
        }
    }
}

fn log(text: &str) {
    Log::open(session::log_dir().as_deref(), "desktop").write(text);
}

fn folder() -> Option<PathBuf> {
    Some(session::data_dir()?.join(SPOTLIGHT))
}

fn get(address: &str, most: usize) -> Result<Vec<u8>, String> {
    let address = Address::parse(address).ok_or("not an address")?;
    match http::get(&address, most) {
        Ok((200, body)) => Ok(body),
        Ok((status, _)) => Err(format!("status {status}")),
        Err(e) => Err(e.to_string()),
    }
}

/// Never returns an empty list.
fn download(state: &State) -> Result<Vec<Picture>, String> {
    let folder = folder().ok_or("no profile")?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let feed = get(FEED, MOST_FEED)?;
    let mut pictures: Vec<Picture> = Vec::new();
    let mut problem = "nothing new in the feed".to_string();
    for offer in offers(&String::from_utf8_lossy(&feed)) {
        let Some(name) = offer.file_name() else {
            continue;
        };
        let file = folder.join(name);
        let path = file.to_string_lossy().into_owned();
        // The feed may offer the picture that is on the desktop already.
        if state
            .pictures
            .iter()
            .chain(&pictures)
            .any(|p| p.path == path)
        {
            continue;
        }
        let saved = get(&offer.address, MOST_PICTURE).and_then(|body| {
            if !body.starts_with(&[0xFF, 0xD8, 0xFF]) {
                return Err("not a JPEG".into());
            }
            std::fs::write(&file, body).map_err(|e| e.to_string())
        });
        match saved {
            Ok(()) => pictures.push(Picture {
                path,
                link: offer.link,
                title: offer.title,
            }),
            Err(e) => problem = e,
        }
    }
    if pictures.is_empty() {
        Err(problem)
    } else {
        Ok(pictures)
    }
}

/// Delete the pictures that have had their day.
fn tidy(state: &State) {
    let files = folder().and_then(|f| std::fs::read_dir(f).ok());
    for file in files.into_iter().flatten().flatten() {
        let path = file.path();
        if !state.pictures.iter().any(|p| Path::new(&p.path) == path) {
            let _ = std::fs::remove_file(path);
        }
    }
}
