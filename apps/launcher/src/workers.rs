//! Background threads: file search, and icons plus the list of apps.

use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use crate_common::index::{Found, Index};
use crate_common::protocol;
use crate_win::apps::{self, App};
use crate_win::com::Com;
use crate_win::draw::Image;
use crate_win::icons;
use crate_win::mailbox::Mail;
use crate_win::pipe::Client;

pub enum Update {
    Apps(Vec<App>),
    Icon(String, Option<Image>),
    /// Results for the search with this number.
    Files(u64, Vec<Found>),
    /// Whether Windows has updates that are waiting for a restart.
    Waiting(bool),
}

pub struct Query {
    pub number: u64,
    pub text: String,
    pub most: usize,
}

/// Searches files. Only the newest query is ever answered.
pub fn files(mail: Mail<Update>) -> Sender<Query> {
    let (send, receive) = channel();
    std::thread::spawn(move || search_loop(&receive, &mail));
    send
}

fn search_loop(queries: &Receiver<Query>, mail: &Mail<Update>) {
    let mut service: Option<Client> = None;
    let mut local = Local::default();
    while let Ok(mut query) = queries.recv() {
        while let Ok(newer) = queries.try_recv() {
            query = newer;
        }
        // An empty query means the launcher just opened: get ready.
        if service.is_none() {
            service = Client::connect(protocol::PIPE).ok();
        }
        if query.text.trim().is_empty() {
            if service.is_none() {
                local.refresh();
            }
            continue;
        }
        let request = protocol::encode_query(&query.text, query.most);
        let answer = service.as_ref().and_then(|s| {
            let reply = s.ask(&request, protocol::MAX_REPLY).ok()?;
            protocol::decode_reply(&reply)
        });
        let found = match answer {
            Some((true, found)) => found,
            // Still scanning. Its partial answer is worse than none.
            Some((false, _)) => local.search(&query.text, query.most),
            None => {
                service = None;
                local.search(&query.text, query.most)
            }
        };
        mail.send(Update::Files(query.number, found));
    }
}

/// Without the indexer service, search the user's own folders. No special
/// rights needed, but it is slower to notice changes.
#[derive(Default)]
struct Local {
    index: Option<Index>,
    made: Option<Instant>,
}

impl Local {
    const MAX_FILES: u64 = 300_000;
    const FRESH_FOR: Duration = Duration::from_secs(300);

    fn refresh(&mut self) {
        if self.made.is_some_and(|t| t.elapsed() < Self::FRESH_FOR) {
            return;
        }
        let Some(home) = std::env::var_os("USERPROFILE") else {
            return;
        };
        const ROOT: u64 = 1;
        let home = Path::new(&home);
        let mut index = Index::new(&home.to_string_lossy(), ROOT);
        let mut next = ROOT;
        let mut folders = std::collections::VecDeque::from([(home.to_path_buf(), ROOT)]);
        // Nearest folders first, so the limit cuts off the deepest ones.
        while let Some((folder, id)) = folders.pop_front() {
            for entry in crate_win::files::list(&folder) {
                next += 1;
                index.insert(next, id, &entry.name, entry.directory);
                let skip = ["node_modules", "target", ".git"].contains(&entry.name.as_str());
                if entry.directory && !skip {
                    folders.push_back((entry.path.into(), next));
                }
            }
            if next > Self::MAX_FILES {
                break;
            }
        }
        index.shrink();
        self.index = Some(index);
        self.made = Some(Instant::now());
    }

    fn search(&mut self, text: &str, most: usize) -> Vec<Found> {
        if self.index.is_none() {
            self.refresh();
        }
        self.index
            .as_ref()
            .map(|i| i.search(text, most))
            .unwrap_or_default()
    }
}

pub enum ShellJob {
    LoadApps,
    /// Load the icon at this address.
    Icon(String),
}

/// Loads apps and icons, one at a time, off the user interface thread.
pub fn shell(mail: Mail<Update>, icon_size: i32) -> Sender<ShellJob> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_shell() else { return };
        while let Ok(job) = receive.recv() {
            mail.send(match job {
                ShellJob::LoadApps => Update::Apps(apps::installed()),
                ShellJob::Icon(address) => {
                    let image = icons::from_path(&address, icon_size, false);
                    Update::Icon(address, image)
                }
            });
        }
    });
    send
}

/// Ask Windows Update whether a restart is due. Slow, so it has its own thread.
pub fn check_updates(mail: Mail<Update>) {
    std::thread::spawn(move || {
        if let Ok(_com) = Com::for_shell() {
            if let Ok(waiting) = crate_win::power::updates_waiting() {
                mail.send(Update::Waiting(waiting));
            }
        }
    });
}

/// Run something that may block or show its own windows.
pub fn detached(work: impl FnOnce() -> crate_win::Result<()> + Send + 'static) {
    std::thread::spawn(move || {
        if let Ok(_com) = Com::for_shell() {
            let result = work();
            if let Err(e) = result {
                let folder = crate_win::session::log_dir();
                crate_common::log::Log::open(folder.as_deref(), "launcher")
                    .write(&format!("could not open: {e}"));
            }
        }
    });
}
