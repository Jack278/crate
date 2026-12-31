//! Logic shared by every Crate process.
//!
//! Nothing here touches the Windows API, so all of it can be unit tested on
//! any operating system. Windows calls live in `crate-win`.

#![forbid(unsafe_code)]

pub mod battery;
pub mod bluetooth;
pub mod calc;
pub mod calendar;
pub mod clock;
pub mod convert;
pub mod edit;
pub mod files;
pub mod grid;
pub mod groups;
pub mod ical;
pub mod import;
pub mod import_icons;
pub mod index;
pub mod layout;
pub mod log;
pub mod names;
pub mod notify;
pub mod placement;
pub mod protocol;
pub mod rank;
pub mod settings;
pub mod settings_pages;
pub mod spotlight;
pub mod startup;
pub mod status;
pub mod store;
pub mod supervisor;
pub mod tiles;
pub mod tray;
pub mod vm;
pub mod wifi;
pub mod windows_list;
