//! Logic shared by every Crate process.
//!
//! Nothing here touches the Windows API, so all of it can be unit tested on
//! any operating system. Windows calls live in `crate-win`.

#![forbid(unsafe_code)]

pub mod clock;
pub mod layout;
pub mod log;
pub mod names;
pub mod startup;
pub mod supervisor;
pub mod tray;
pub mod vm;
pub mod windows_list;
