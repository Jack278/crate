//! Launches what Explorer would have launched at sign-in: the `Run` keys and
//! the two Startup folders. `RunOnce` is left alone for now, because running
//! those entries wrongly could break a half-finished installation.
//!
//! The host of Store apps would launch them as well, without looking at what is
//! switched off in Task Manager. `session::claim_startup_apps` stops it, which
//! also leaves the startup tasks of Store apps to Crate.

use std::path::PathBuf;

use crate_common::log::Log;
use crate_common::names::{SHELL_CORE_EXE, STORE_STARTUP_ARG};
use crate_common::startup::{is_approved, is_launchable_file};
use crate_win::com::Com;
use crate_win::registry::{self, Hive};
use crate_win::text::expand_env;
use crate_win::{process, session, shell, store_startup};

/// How this part writes to its log, whichever process it runs in.
pub fn log() -> Log {
    Log::open(session::log_dir().as_deref(), "startup-apps")
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

pub fn run(log: &Log) {
    for (hive, key, approved) in [
        (Hive::LocalMachine, RUN, "Run"),
        (Hive::LocalMachine, RUN_32, "Run32"),
        (Hive::CurrentUser, RUN, "Run"),
    ] {
        for name in registry::value_names(hive, key) {
            if !approved_by_user(hive, approved, &name) {
                continue;
            }
            let Some(command) = registry::read_string(hive, key, &name) else {
                continue;
            };
            let command = expand_env(&command);
            // Most entries are command lines; a few are bare documents.
            let result = process::launch(&command)
                .map(drop)
                .or_else(|_| shell::open(command.trim_matches('"')));
            report(log, &name, result);
        }
    }

    for (hive, base) in [
        (Hive::LocalMachine, "ProgramData"),
        (Hive::CurrentUser, "APPDATA"),
    ] {
        let Some(base) = std::env::var_os(base) else {
            continue;
        };
        let folder = PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_launchable_file(&name) && approved_by_user(hive, "StartupFolder", &name) {
                report(log, &name, shell::open(&entry.path().to_string_lossy()));
            }
        }
    }
}

/// Start the startup tasks of Store apps, from a process that does only this.
/// The way to do so is undocumented, and a crash must not take the shell along.
pub fn launch_store_apps(log: &Log) {
    let started = process::sibling(SHELL_CORE_EXE)
        .map_err(|e| e.to_string())
        .and_then(|exe| {
            process::launch(&format!("\"{}\" {STORE_STARTUP_ARG}", exe.display()))
                .map_err(|e| e.to_string())
        });
    if let Err(e) = started {
        log.write(&format!("Store apps will not start: {e}"));
    }
}

/// What that process does.
pub fn run_store_apps() {
    let log = log();
    let Ok(_com) = Com::for_background() else {
        return;
    };
    match store_startup::enabled() {
        Ok(tasks) => {
            for task in tasks {
                report(&log, &task.program, task.start().map(drop));
            }
        }
        Err(e) => log.write(&format!("could not ask for the Store's startup apps: {e}")),
    }
}

fn approved_by_user(hive: Hive, list: &str, name: &str) -> bool {
    let blob = registry::read_binary(hive, &format!(r"{APPROVED}\{list}"), name);
    is_approved(blob.as_deref())
}

fn report(log: &Log, name: &str, result: crate_win::Result<()>) {
    match result {
        Ok(()) => log.write(&format!("started {name}")),
        Err(e) => log.write(&format!("could not start {name}: {e}")),
    }
}
