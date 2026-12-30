//! One bar per monitor, the tray, flyouts and notifications.
//!
//! Everything here is driven by events. When nothing changes, the process
//! wakes once a minute to update the clock. Linked calendars, if there are any,
//! are downloaded every 15 minutes.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod bar;
#[cfg(windows)]
mod bubble;
#[cfg(windows)]
mod calendars;
#[cfg(windows)]
mod flyout;
#[cfg(windows)]
mod planner;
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
