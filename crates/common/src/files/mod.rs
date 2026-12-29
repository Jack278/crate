//! The file manager's logic: what a file is, how lists are sorted, filtered,
//! laid out and renamed. No Windows calls, so all of it runs in tests.

pub mod date;
pub mod entry;
pub mod filter;
pub mod flow;
pub mod markdown;
pub mod place;
pub mod recycle;
pub mod rename;
pub mod rules;
pub mod sort;
pub mod tags;
pub mod views;
pub mod zip;
