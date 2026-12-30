//! Crate Settings. It only edits the settings file and tells the other parts,
//! which then change straight away. It is not running unless it is open.

#![forbid(unsafe_code)]
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod pages;
#[cfg(windows)]
mod settings;

#[cfg(windows)]
fn main() {
    settings::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Crate only runs on Windows.");
}
