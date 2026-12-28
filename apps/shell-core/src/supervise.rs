//! The watchdog loop.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate_common::layout::Rect;
use crate_common::log::Log;
use crate_common::names::*;
use crate_common::supervisor::{should_recover, Decision, RestartPolicy};
use crate_win::process::{self, Child, Job};
use crate_win::sync::{wait, Event, Singleton, Waitable, Wake};
use crate_win::window::{self, Handler, Kind, Message, Window};
use crate_win::{registry, session, shell, Result};

use crate::startup_apps;

const RECOVERY_HOTKEY: i32 = 1;
/// The taskbar must stay up this long for a start to count as healthy.
const HEALTHY_AFTER: Duration = Duration::from_secs(30);
/// A taskbar that has not drawn anything by now is treated as broken.
const READY_DEADLINE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// Asked to stop by the user.
    Stop,
    /// The taskbar would not stay up.
    Broken,
}

struct Hotkeys {
    recover: Cell<bool>,
}

impl Handler for Hotkeys {
    fn message(&self, _: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Hotkey(RECOVERY_HOTKEY) => {
                self.recover.set(true);
                Some(0)
            }
            _ => None,
        }
    }
}

pub fn main() {
    let log = Log::open(session::log_dir().as_deref(), "shell-core");
    let _only = match Singleton::acquire(CORE_SINGLETON) {
        Ok(Some(guard)) => guard,
        _ => return log.write("another shell-core is running; exiting"),
    };
    // Crate is the shell only if Winlogon was told so and no taskbar exists.
    let mode = Mode::from_args(std::env::args()).unwrap_or_else(|| {
        if session::crate_is_user_shell() && shell::taskbar_owner().is_none() {
            Mode::Shell
        } else {
            Mode::Alongside
        }
    });
    log.write(&format!("start mode={mode:?}"));
    if process::is_elevated().unwrap_or(false) {
        log.write("WARNING: running as administrator; every app will be too");
    }

    if mode == Mode::Shell {
        let failed = session::failed_starts();
        if should_recover(failed) {
            log.write(&format!("{failed} failed starts in a row; recovering"));
            return recover(&log);
        }
        let _ = session::set_failed_starts(failed + 1);
    }

    let outcome = supervise(&log, mode).unwrap_or_else(|e| {
        log.write(&format!("supervisor failed: {e}"));
        Outcome::Broken
    });
    log.write(&format!("finished outcome={outcome:?}"));
    // `supervise` has dropped its job by now, so our taskbar is gone and
    // Explorer will find the desktop free.
    if mode == Mode::Shell {
        recover(&log);
    }
}

/// Put Explorer back, both for future sign-ins and right now.
fn recover(log: &Log) {
    if let Err(e) = session::restore_shell() {
        log.write(&format!("could not restore the shell setting: {e}"));
    }
    match session::start_explorer() {
        Ok(pid) => log.write(&format!("Explorer started pid={pid}")),
        Err(e) => log.write(&format!("could not start Explorer: {e}")),
    }
}

fn supervise(log: &Log, mode: Mode) -> Result<Outcome> {
    let hotkeys = Rc::new(Hotkeys {
        recover: Cell::new(false),
    });
    let control = window::create("Crate.Core", Kind::Hidden, Rect::default(), hotkeys.clone())?;
    if let Err(e) = control.register_recovery_hotkey(RECOVERY_HOTKEY, 'E') {
        log.write(&format!("recovery hotkey unavailable: {e}"));
    }

    let stop = Event::create(STOP_EVENT)?;
    let ready = Event::create(TASKBAR_READY_EVENT)?;
    let job = Job::new()?;
    let clock = Instant::now();
    let mut policy = RestartPolicy::default();

    let mut taskbar: Option<Child> = None;
    let mut start_at = Some(Instant::now());
    let mut ready_by: Option<Instant> = None;
    let mut healthy_at: Option<Instant> = None;
    let mut started_apps = false;

    loop {
        let now = Instant::now();
        let mut crashed = false;

        if start_at.is_some_and(|t| t <= now) {
            start_at = None;
            ready.reset()?;
            let exe = process::sibling(TASKBAR_EXE).map_err(|_| crate_win::Error::from_thread())?;
            match job.spawn(&exe, &[mode.as_arg()]) {
                Ok(child) => {
                    log.write(&format!("taskbar started pid={}", child.pid));
                    taskbar = Some(child);
                    ready_by = Some(now + READY_DEADLINE);
                }
                Err(e) => {
                    log.write(&format!("taskbar did not start: {e}"));
                    crashed = true;
                }
            }
        }
        if ready_by.is_some_and(|t| t <= now) {
            log.write("taskbar drew nothing before the deadline");
            return Ok(Outcome::Broken);
        }
        if healthy_at.is_some_and(|t| t <= now) {
            healthy_at = None;
            log.write("healthy");
            if mode == Mode::Shell {
                let _ = session::reset_failed_starts();
            }
        }

        if !crashed {
            let mut objects: Vec<&dyn Waitable> = vec![&stop];
            let mut names = vec!["stop"];
            if let Some(child) = &taskbar {
                objects.push(child);
                names.push("exit");
            }
            if ready_by.is_some() {
                objects.push(&ready);
                names.push("ready");
            }
            // With no deadline pending this sleeps until something happens.
            let next = [start_at, ready_by, healthy_at].into_iter().flatten().min();
            let timeout = next.map(|t| t.saturating_duration_since(Instant::now()));
            match wait(&objects, timeout)? {
                Wake::Timeout => {}
                Wake::Messages => {
                    if !window::pump() || hotkeys.recover.get() {
                        log.write("recovery hotkey pressed");
                        return Ok(Outcome::Stop);
                    }
                }
                Wake::Object(i) => match names[i] {
                    "stop" => return Ok(Outcome::Stop),
                    "exit" => crashed = true,
                    _ => {
                        ready_by = None;
                        healthy_at = Some(Instant::now() + HEALTHY_AFTER);
                        log.write("trace taskbar_ready");
                        if mode == Mode::Shell && !started_apps {
                            started_apps = true;
                            run_startup_apps_once(log);
                        }
                    }
                },
            }
        }

        if crashed {
            let code = taskbar.take().and_then(|c| c.exit_code());
            ready_by = None;
            healthy_at = None;
            let decision = policy.on_crash(clock.elapsed().as_millis() as u64);
            log.write(&format!(
                "taskbar ended code={code:x?} decision={decision:?}"
            ));
            match decision {
                Decision::RestartAfter(ms) => {
                    start_at = Some(Instant::now() + Duration::from_millis(ms));
                }
                Decision::GiveUp => return Ok(Outcome::Broken),
            }
        }
    }
}

/// Winlogon may restart us mid-session. Startup apps must not run twice.
fn run_startup_apps_once(log: &Log) {
    match registry::create_session_latch(SESSION_KEY) {
        Ok(true) => {
            // Launching can block on disk and COM, so keep it off this thread.
            std::thread::spawn(|| {
                let log = Log::open(session::log_dir().as_deref(), "startup-apps");
                startup_apps::run(&log);
            });
        }
        Ok(false) => log.write("startup apps already ran this session"),
        Err(e) => log.write(&format!("startup apps skipped: {e}")),
    }
}
