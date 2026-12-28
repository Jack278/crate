//! One bar per monitor, a clock, window buttons and the tray host.
//!
//! Everything here is driven by events. When nothing changes, the process
//! wakes once a minute to update the clock.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod bar;
#[cfg(windows)]
mod theme;

#[cfg(windows)]
fn main() {
    app::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
