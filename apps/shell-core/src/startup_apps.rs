//! Launches what Explorer would have launched at sign-in: the `Run` keys and
//! the two Startup folders. `RunOnce` is left alone for now, because running
//! those entries wrongly could break a half-finished installation.

use std::path::PathBuf;

use crate_common::log::Log;
use crate_common::startup::{is_approved, is_launchable_file};
use crate_win::registry::{self, Hive};
use crate_win::text::expand_env;
use crate_win::{process, shell};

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
