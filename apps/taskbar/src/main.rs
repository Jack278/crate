//! One bar per monitor, the tray, flyouts and notifications.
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
mod bubble;
#[cfg(windows)]
mod flyout;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod toast;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
fn main() {
    app::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
