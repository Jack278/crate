//! Start and search. The window is made once and kept in memory, so opening
//! it only means drawing one frame.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod launcher;
#[cfg(windows)]
mod search;
#[cfg(windows)]
mod view;
#[cfg(windows)]
mod workers;

#[cfg(windows)]
fn main() {
    launcher::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
