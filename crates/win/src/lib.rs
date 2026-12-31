//! Safe wrappers around the Windows calls Crate needs.
//!
//! This is the only crate in the workspace allowed to contain `unsafe`. Each
//! module covers one area, and every block says why it is sound.

#![cfg(windows)]

pub mod apps;
pub mod audio;
pub mod battery;
pub mod bluetooth;
pub mod calendars;
pub mod clipboard;
pub mod com;
pub mod dragdrop;
pub mod draw;
pub mod driver;
pub mod ethernet;
pub mod explorer;
pub mod files;
pub mod flight;
pub mod folders;
pub mod http;
pub mod icons;
pub mod import;
pub mod input_panel;
pub mod keyboard;
pub mod mailbox;
pub mod media;
pub mod monitor;
pub mod network;
pub mod ntfs;
pub mod pipe;
pub mod power;
pub mod probe;
pub mod process;
pub mod registry;
pub mod secret;
pub mod service;
pub mod session;
pub mod shell;
pub mod shell_menu;
pub mod store_startup;
pub mod sync;
pub mod text;
pub mod theme;
pub mod toasts;
pub mod window;
pub mod wlan;

pub use windows::core::{Error, Result};
