//! Safe wrappers around the Windows calls Crate needs.
//!
//! This is the only crate in the workspace allowed to contain `unsafe`. Each
//! module covers one area, and every block says why it is sound.

#![cfg(windows)]

pub mod draw;
pub mod monitor;
pub mod probe;
pub mod process;
pub mod registry;
pub mod session;
pub mod shell;
pub mod sync;
pub mod text;
pub mod window;

pub use windows::core::{Error, Result};
