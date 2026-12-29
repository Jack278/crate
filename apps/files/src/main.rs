//! Crate Files, the file manager. One process has every window, so another
//! window only costs what is in it.
//!
//! The window never waits for a disk: reading folders, icons, sizes, searches
//! and file operations all happen on other threads.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod chrome;
#[cfg(windows)]
mod command;
#[cfg(windows)]
mod drop;
#[cfg(windows)]
mod frame;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod menus;
#[cfg(windows)]
mod paint;
#[cfg(windows)]
mod pane;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod properties;
#[cfg(windows)]
mod sheets;
#[cfg(windows)]
mod workers;

#[cfg(windows)]
fn main() {
    app::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
