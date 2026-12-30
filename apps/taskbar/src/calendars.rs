//! A thread that downloads the linked calendars now and then.
//!
//! Without a linked calendar, or with the calendar switched off, it sleeps and
//! never uses the network. The events are only kept in memory.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate_common::ical::Calendar;
use crate_win::calendars;

const OFTEN: Duration = Duration::from_secs(15 * 60);
/// After a failure, such as at sign-in before the network is up.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// Opening the panel updates calendars that are older than this.
const STALE: Duration = Duration::from_secs(5 * 60);

pub enum Command {
    /// The settings changed. Says whether the calendar is switched on.
    Reload(bool),
    /// Somebody is looking.
    Opened,
}

/// The events of one calendar.
#[derive(Clone, Default)]
pub struct Feed {
    pub calendar: Option<Arc<Calendar>>,
    /// The last download failed.
    pub failed: bool,
}

struct Entry {
    address: String,
    feed: Feed,
}

struct Worker {
    entries: Vec<Entry>,
    tried: Instant,
}

/// Does nothing until the first `Reload`.
pub fn start(report: impl Fn(Vec<Feed>) + Send + 'static) -> Sender<Command> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut worker = Worker {
            entries: Vec::new(),
            tried: Instant::now(),
        };
        worker.run(&receive, &report);
    });
    send
}

impl Worker {
    fn run(&mut self, commands: &Receiver<Command>, report: &dyn Fn(Vec<Feed>)) {
        loop {
            let command = if self.entries.is_empty() {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                let failed = self.entries.iter().any(|e| e.feed.failed);
                let wait = if failed { RETRY } else { OFTEN };
                commands.recv_timeout(wait.saturating_sub(self.tried.elapsed()))
            };
            match command {
                Ok(Command::Reload(on)) => {
                    if self.reload(on) {
                        report(self.feeds());
                        self.download(true);
                        report(self.feeds());
                    }
                }
                Ok(Command::Opened) if self.entries.is_empty() || self.tried.elapsed() < STALE => {}
                Ok(Command::Opened) | Err(RecvTimeoutError::Timeout) => {
                    self.download(false);
                    self.tried = Instant::now();
                    report(self.feeds());
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn feeds(&self) -> Vec<Feed> {
        self.entries.iter().map(|e| e.feed.clone()).collect()
    }

    /// Read the list again, and keep the events that are here already. Returns
    /// whether the list is another one.
    fn reload(&mut self, on: bool) -> bool {
        let linked = if on { calendars::load() } else { Vec::new() };
        let same = linked.len() == self.entries.len()
            && linked
                .iter()
                .zip(&self.entries)
                .all(|(l, e)| l.address == e.address);
        if same {
            return false;
        }
        if self.entries.is_empty() {
            self.tried = Instant::now();
        }
        let mut old = std::mem::take(&mut self.entries);
        for l in linked {
            let known = old.iter().position(|e| e.address == l.address);
            self.entries.push(match known {
                Some(at) => old.swap_remove(at),
                None => Entry {
                    address: l.address,
                    feed: Feed::default(),
                },
            });
        }
        true
    }

    fn download(&mut self, only_new: bool) {
        for e in &mut self.entries {
            if only_new && e.feed.calendar.is_some() {
                continue;
            }
            match calendars::download(&e.address) {
                Ok(calendar) => {
                    e.feed = Feed {
                        calendar: Some(Arc::new(calendar)),
                        failed: false,
                    };
                }
                // Old events are better than none.
                Err(_) => e.feed.failed = true,
            }
        }
    }
}
