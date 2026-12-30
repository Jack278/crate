//! The linked calendars: a thread that downloads them now and then.
//!
//! Without a linked calendar it sleeps and never uses the network. The events
//! are only kept in memory. The addresses work like passwords, so they are
//! saved encrypted, and never logged or shown.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate_common::calendar::Address;
use crate_common::ical::Calendar;
use crate_common::store::Store;
use crate_win::text::local_now;
use crate_win::{http, secret};

const OFTEN: Duration = Duration::from_secs(15 * 60);
/// After a failure, such as at sign-in before the network is up.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// Opening the panel updates calendars that are older than this.
const STALE: Duration = Duration::from_secs(5 * 60);
const MOST_BYTES: usize = 32 * 1024 * 1024;

pub enum Command {
    Link(String),
    Unlink(u64),
    Refresh,
    /// Somebody is looking.
    Opened,
}

#[derive(Clone)]
pub struct Linked {
    pub id: u64,
    pub name: String,
    /// The time of the last successful download.
    pub updated: Option<String>,
    pub problem: Option<&'static str>,
    pub calendar: Option<Arc<Calendar>>,
}

#[derive(Clone, Default)]
pub struct State {
    pub calendars: Vec<Linked>,
    /// How the last attempt to link a calendar went, sent once.
    pub answer: Option<Result<(), &'static str>>,
}

struct Entry {
    address: String,
    shown: Linked,
}

struct Worker {
    store: Store,
    entries: Vec<Entry>,
    next: u64,
    tried: Instant,
}

pub fn start(
    store: Store,
    report: impl Fn(State) + Send + 'static,
    log: impl Fn(&str) + Send + 'static,
) -> Sender<Command> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut worker = Worker {
            store,
            entries: Vec::new(),
            next: 1,
            tried: Instant::now(),
        };
        worker.load(&log);
        worker.run(&receive, &report, &log);
    });
    send
}

impl Worker {
    fn load(&mut self, log: &dyn Fn(&str)) {
        for line in self.store.load() {
            let (sealed, name) = line.split_once('|').unwrap_or((&line, "Calendar"));
            match secret::reveal(sealed) {
                Some(address) => self.add(address, name.to_string(), None),
                None => log("a linked calendar cannot be read; link it again"),
            }
        }
    }

    fn save(&self, log: &dyn Fn(&str)) {
        let mut lines = Vec::new();
        for e in &self.entries {
            match secret::protect(&e.address) {
                Ok(sealed) => lines.push(format!("{sealed}|{}", e.shown.name)),
                Err(e) => return log(&format!("could not encrypt a calendar link: {e}")),
            }
        }
        if let Err(e) = self.store.save(&lines) {
            log(&format!("could not save the calendars: {e}"));
        }
    }

    fn add(&mut self, address: String, name: String, calendar: Option<Arc<Calendar>>) {
        self.entries.push(Entry {
            address,
            shown: Linked {
                id: self.next,
                name,
                updated: calendar.is_some().then(|| local_now().time),
                problem: None,
                calendar,
            },
        });
        self.next += 1;
    }

    fn state(&self) -> State {
        State {
            calendars: self.entries.iter().map(|e| e.shown.clone()).collect(),
            answer: None,
        }
    }

    fn run(&mut self, commands: &Receiver<Command>, report: &dyn Fn(State), log: &dyn Fn(&str)) {
        if !self.entries.is_empty() {
            report(self.state());
            self.refresh(report);
        }
        loop {
            let command = if self.entries.is_empty() {
                commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                let failed = self.entries.iter().any(|e| e.shown.problem.is_some());
                let wait = if failed { RETRY } else { OFTEN };
                commands.recv_timeout(wait.saturating_sub(self.tried.elapsed()))
            };
            match command {
                Ok(Command::Link(address)) => {
                    let answer = self.link(&address);
                    if answer.is_ok() {
                        self.save(log);
                    }
                    report(State {
                        answer: Some(answer),
                        ..self.state()
                    });
                }
                Ok(Command::Unlink(id)) => {
                    self.entries.retain(|e| e.shown.id != id);
                    self.save(log);
                    report(self.state());
                }
                Ok(Command::Opened) if self.tried.elapsed() < STALE => {}
                Ok(Command::Opened | Command::Refresh) | Err(RecvTimeoutError::Timeout) => {
                    self.refresh(report);
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn refresh(&mut self, report: &dyn Fn(State)) {
        for e in &mut self.entries {
            match download(&e.address) {
                Ok(calendar) => {
                    e.shown.calendar = Some(Arc::new(calendar));
                    e.shown.updated = Some(local_now().time);
                    e.shown.problem = None;
                }
                // Old events are better than none.
                Err(problem) => e.shown.problem = Some(problem),
            }
        }
        self.tried = Instant::now();
        report(self.state());
    }

    fn link(&mut self, address: &str) -> Result<(), &'static str> {
        let address = address.trim();
        if self.entries.iter().any(|e| e.address == address) {
            return Err("This calendar is linked already.");
        }
        let calendar = download(address)?;
        let service = Address::parse(address).map_or("Calendar", |a| a.service());
        let name = calendar.name.clone().unwrap_or_else(|| service.into());
        self.add(address.to_string(), name, Some(Arc::new(calendar)));
        Ok(())
    }
}

fn download(address: &str) -> Result<Calendar, &'static str> {
    let address = Address::parse(address).ok_or("Paste the whole link. It starts with https://")?;
    let (status, body) =
        http::get(&address, MOST_BYTES).map_err(|_| "The calendar could not be reached.")?;
    match status {
        200 => {}
        401 | 403 | 404 | 410 => return Err("The link was refused. Copy it again."),
        _ => return Err("The calendar service has a problem. Try again later."),
    }
    Calendar::parse(&String::from_utf8_lossy(&body))
        .ok_or("This link is no calendar. The right one ends in .ics")
}
