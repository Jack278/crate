//! Background threads: file search, and icons plus the list of apps.

use std::path::PathBuf;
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

pub enum FileJob {
    /// Only search in these folders, or everywhere if there are none.
    Folders(Vec<String>),
    Find(Query),
}

/// Searches files. Only the newest query is ever answered.
pub fn files(mail: Mail<Update>) -> Sender<FileJob> {
    let (send, receive) = channel();
    std::thread::spawn(move || search_loop(&receive, &mail));
    send
}

fn search_loop(jobs: &Receiver<FileJob>, mail: &Mail<Update>) {
    let mut service: Option<Client> = None;
    let mut local = Local::default();
    while let Ok(first) = jobs.recv() {
        let mut query = None;
        for job in std::iter::once(first).chain(jobs.try_iter()) {
            match job {
                FileJob::Folders(folders) => local.search_in(folders),
                FileJob::Find(newer) => query = Some(newer),
            }
        }
        let Some(query) = query else { continue };
        // The service knows every folder, so it is no help with only some.
        if local.is_limited() {
            service = None;
        } else if service.is_none() {
            service = Client::connect(protocol::PIPE).ok();
        }
        // An empty query means the launcher just opened: get ready.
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

/// Without the indexer service, or for the folders that the user chose, keep an
/// index here. No special rights needed, but it is slower to notice changes.
#[derive(Default)]
struct Local {
    /// Empty for the user's own folder.
    folders: Vec<String>,
    /// One for each folder.
    indexes: Vec<Index>,
    made: Option<Instant>,
}

impl Local {
    const MAX_FILES: u64 = 300_000;
    const FRESH_FOR: Duration = Duration::from_secs(300);

    fn search_in(&mut self, folders: Vec<String>) {
        if self.folders != folders {
            *self = Self {
                folders,
                ..Self::default()
            };
        }
    }

    fn is_limited(&self) -> bool {
        !self.folders.is_empty()
    }

    fn refresh(&mut self) {
        if self.made.is_some_and(|t| t.elapsed() < Self::FRESH_FOR) {
            return;
        }
        let folders = if self.is_limited() {
            outermost(&self.folders)
        } else {
            std::env::var("USERPROFILE").into_iter().collect()
        };
        let mut room = Self::MAX_FILES;
        self.indexes = folders
            .iter()
            .map(|folder| index_folder(folder, &mut room))
            .collect();
        self.made = Some(Instant::now());
    }

    fn search(&mut self, text: &str, most: usize) -> Vec<Found> {
        if self.made.is_none() {
            self.refresh();
        }
        let mut found: Vec<Found> = self
            .indexes
            .iter()
            .flat_map(|i| i.search(text, most))
            .collect();
        found.sort_by_key(|f| std::cmp::Reverse(f.score));
        found.truncate(most);
        found
    }
}

/// Everything in a folder. `room` is how many files may still be added.
fn index_folder(folder: &str, room: &mut u64) -> Index {
    const ROOT: u64 = 1;
    let mut index = Index::new(folder.trim_end_matches('\\'), ROOT);
    let mut next = ROOT;
    let mut folders = std::collections::VecDeque::from([(PathBuf::from(folder), ROOT)]);
    // Nearest folders first, so the limit cuts off the deepest ones.
    while let (Some((folder, id)), true) = (folders.pop_front(), *room > 0) {
        for entry in crate_win::files::list(&folder) {
            next += 1;
            *room = room.saturating_sub(1);
            index.insert(next, id, &entry.name, entry.directory);
            let skip = ["node_modules", "target", ".git"].contains(&entry.name.as_str());
            if entry.directory && !skip {
                folders.push_back((entry.path.into(), next));
            }
        }
    }
    index.shrink();
    index
}

/// Leave out folders that are inside another one, or their files would be found
/// twice.
fn outermost(folders: &[String]) -> Vec<String> {
    let plain = |f: &String| format!("{}\\", f.trim_end_matches('\\').to_lowercase());
    let mut kept: Vec<String> = Vec::new();
    for (i, folder) in folders.iter().enumerate() {
        let own = plain(folder);
        let covered = folders.iter().enumerate().any(|(j, other)| {
            let other = plain(other);
            own.starts_with(&other) && (own != other || j < i)
        });
        if !covered {
            kept.push(folder.clone());
        }
    }
    kept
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_inside_others_are_left_out() {
        let folders = [r"C:\a\b", r"C:\A", r"C:\ab", r"D:\", r"d:\x", r"C:\a\"].map(String::from);
        assert_eq!(outermost(&folders), [r"C:\A", r"C:\ab", r"D:\"]);
    }

    #[test]
    fn only_chosen_folders_are_searched() {
        let base = std::env::temp_dir().join(format!("crate-search-{}", std::process::id()));
        for (folder, file) in [("one/deep", "report a.txt"), ("two", "report b.txt")] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
            std::fs::write(base.join(folder).join(file), "").unwrap();
        }
        let path = |p: &str| base.join(p).to_string_lossy().into_owned();
        let mut local = Local::default();
        local.search_in(vec![path("one")]);
        let found = local.search("report", 8);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, path(r"one\deep\report a.txt"));
        local.search_in(vec![path("one"), path("two"), path(r"one\deep")]);
        assert_eq!(local.search("report", 8).len(), 2);
        assert_eq!(local.search("report", 1).len(), 1);
        local.search_in(vec![path("gone")]);
        assert!(local.is_limited() && local.search("report", 8).is_empty());
        std::fs::remove_dir_all(base).unwrap();
    }
}
