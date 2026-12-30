//! The watchdog loop.

use std::cell::Cell;
use std::path::PathBuf;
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
    // `supervise` has dropped its job by now, so our windows are gone and
    // Explorer will find the desktop free.
    if mode == Mode::Shell {
        recover(&log);
    }
}

/// How long to wait for the host of Store apps to come and go. It is part of
/// Windows, but signing in must not depend on it.
const HOST_DEADLINE: Duration = Duration::from_secs(5);

/// Wait until there is a shell window, or none. False if it took too long.
fn wait_for_shell_window(there: bool) -> bool {
    let start = Instant::now();
    while shell::has_shell_window() != there {
        if start.elapsed() > HOST_DEADLINE {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Put Explorer back, both for future sign-ins and right now.
fn recover(log: &Log) {
    if let Err(e) = session::restore_shell() {
        log.write(&format!("could not restore the shell setting: {e}"));
    }
    // Nobody has run the startup apps yet, so let Explorer do it.
    if !registry::key_names(registry::Hive::CurrentUser, CRATE_KEY)
        .iter()
        .any(|k| SESSION_KEY.ends_with(k.as_str()))
    {
        let _ = session::release_startup_apps();
    }
    // Explorer only opens a folder while something else has the shell window.
    // The job has ended the host of Store apps, but that takes a moment.
    if !wait_for_shell_window(false) {
        log.write("something still has the shell window");
    }
    match session::start_explorer() {
        Ok(pid) => log.write(&format!("Explorer started pid={pid}")),
        Err(e) => log.write(&format!("could not start Explorer: {e}")),
    }
}

/// One supervised process.
struct Part {
    exe: &'static str,
    /// Where it is, if it is not one of ours.
    path: Option<PathBuf>,
    /// Without a taskbar there is no way to get around, so losing it for good
    /// means going back to Explorer. The other parts are only given up on.
    essential: bool,
    policy: RestartPolicy,
    child: Option<Child>,
    start_at: Option<Instant>,
}

impl Part {
    fn new(exe: &'static str, essential: bool) -> Self {
        Self {
            exe,
            path: None,
            essential,
            policy: RestartPolicy::default(),
            child: None,
            start_at: Some(Instant::now()),
        }
    }

    /// Windows' own host of Store apps. Without it they get no window.
    fn store_apps(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            ..Self::new("ShellAppRuntime.exe", false)
        }
    }

    fn start(&mut self, job: &Job, mode: Mode, log: &Log) -> bool {
        self.start_at = None;
        let started = match &self.path {
            Some(path) => job.spawn(path, &[]).map_err(|e| e.to_string()),
            None => process::sibling(self.exe)
                .map_err(|e| e.to_string())
                .and_then(|exe| job.spawn(&exe, &[mode.as_arg()]).map_err(|e| e.to_string())),
        };
        match started {
            Ok(child) => {
                log.write(&format!("{} started pid={}", self.exe, child.pid));
                self.child = Some(child);
                true
            }
            Err(e) => {
                log.write(&format!("{} did not start: {e}", self.exe));
                false
            }
        }
    }

    /// Decide what to do after a crash. False if this part has been given up.
    fn crashed(&mut self, now_ms: u64, log: &Log) -> bool {
        let code = self.child.take().and_then(|c| c.exit_code());
        let decision = self.policy.on_crash(now_ms);
        log.write(&format!(
            "{} ended code={code:x?} decision={decision:?}",
            self.exe
        ));
        match decision {
            Decision::RestartAfter(ms) => {
                self.start_at = Some(Instant::now() + Duration::from_millis(ms));
                true
            }
            Decision::GiveUp => false,
        }
    }
}

enum Waiting {
    Stop,
    Ready,
    Exit(usize),
}

fn supervise(log: &Log, mode: Mode) -> Result<Outcome> {
    let hotkeys = Rc::new(Hotkeys {
        recover: Cell::new(false),
    });
    let control = window::create(
        "Crate.Core",
        Kind::Hidden,
        Rect::default(),
        false,
        hotkeys.clone(),
    )?;
    if let Err(e) = control.register_recovery_hotkey(RECOVERY_HOTKEY, 'E') {
        log.write(&format!("recovery hotkey unavailable: {e}"));
    }

    let stop = Event::create(STOP_EVENT)?;
    let ready = Event::create(TASKBAR_READY_EVENT)?;
    let job = Job::new()?;
    let clock = Instant::now();

    let mut parts = vec![Part::new(TASKBAR_EXE, true), Part::new(LAUNCHER_EXE, false)];
    if mode == Mode::Shell {
        // Next to Explorer there is a desktop already.
        parts.push(Part::new(DESKTOP_EXE, false));
        // Before their host starts, because it would launch them as well.
        if let Err(e) = session::claim_startup_apps() {
            log.write(&format!("startup apps may start twice: {e}"));
        }
        // First of all: Windows sets Store apps up for the shell it finds, and
        // they stay blank if their host only comes later.
        match process::store_app_host() {
            Some(host) if !shell::has_shell_window() => parts.insert(0, Part::store_apps(host)),
            Some(_) => log.write("something has the shell window already"),
            None => log.write("this Windows has no host for Store apps"),
        }
    }
    let mut ready_by: Option<Instant> = None;
    let mut healthy_at: Option<Instant> = None;
    let mut started_apps = false;

    loop {
        let now = Instant::now();
        let mut crashed = Vec::new();
        for (i, part) in parts.iter_mut().enumerate() {
            if part.start_at.is_none_or(|t| t > now) {
                continue;
            }
            if part.essential {
                ready.reset()?;
                healthy_at = None;
            }
            if !part.start(&job, mode, log) {
                crashed.push(i);
            } else if part.essential {
                ready_by = Some(Instant::now() + READY_DEADLINE);
            } else if part.path.is_some() && !wait_for_shell_window(true) {
                log.write("the host of Store apps made no shell window");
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

        if crashed.is_empty() {
            let mut objects: Vec<&dyn Waitable> = vec![&stop];
            let mut meaning = vec![Waiting::Stop];
            if ready_by.is_some() {
                objects.push(&ready);
                meaning.push(Waiting::Ready);
            }
            for (i, part) in parts.iter().enumerate() {
                if let Some(child) = &part.child {
                    objects.push(child);
                    meaning.push(Waiting::Exit(i));
                }
            }
            // With no deadline pending this sleeps until something happens.
            let next = parts
                .iter()
                .map(|p| p.start_at)
                .chain([ready_by, healthy_at])
                .flatten()
                .min();
            let timeout = next.map(|t| t.saturating_duration_since(Instant::now()));
            match wait(&objects, timeout)? {
                Wake::Timeout => {}
                Wake::Messages => {
                    if !window::pump() || hotkeys.recover.get() {
                        log.write("recovery hotkey pressed");
                        return Ok(Outcome::Stop);
                    }
                }
                Wake::Object(at) => match meaning[at] {
                    Waiting::Stop => return Ok(Outcome::Stop),
                    Waiting::Exit(i) => crashed.push(i),
                    Waiting::Ready => {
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

        for i in crashed {
            let part = &mut parts[i];
            if part.essential {
                ready_by = None;
                healthy_at = None;
            }
            let keep = part.crashed(clock.elapsed().as_millis() as u64, log);
            if !keep && part.essential {
                return Ok(Outcome::Broken);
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
                let log = startup_apps::log();
                startup_apps::run(&log);
                startup_apps::launch_store_apps(&log);
            });
        }
        Ok(false) => log.write("startup apps already ran this session"),
        Err(e) => log.write(&format!("startup apps skipped: {e}")),
    }
}
