//! The process Winlogon starts instead of Explorer.
//!
//! It draws nothing. It starts the taskbar, restarts it if it crashes, runs
//! startup apps, and gives the session back to Explorer when asked or when
//! things keep going wrong.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod startup_apps;
#[cfg(windows)]
mod supervise;

#[cfg(windows)]
fn main() {
    supervise::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
