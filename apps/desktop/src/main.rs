//! Wallpaper, desktop icons, selection, and drag and drop.
//!
//! A process of its own: the Windows menu for a file loads other companies'
//! code, and a crash in there must not take the taskbar with it.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod picker;
#[cfg(windows)]
mod spotlight;
#[cfg(windows)]
mod wallpaper;

#[cfg(windows)]
fn main() {
    desktop::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
