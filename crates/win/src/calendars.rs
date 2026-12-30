//! The linked calendars. Crate Settings changes the list and the taskbar shows
//! the events.
//!
//! The addresses work like passwords, so they are saved encrypted, and must
//! never be logged or shown.

use crate_common::calendar::Address;
use crate_common::ical::Calendar;
use crate_common::names::{CALENDARS, SETTINGS_MESSAGE};
use crate_common::store::Store;

use crate::{http, secret, session, window};

const MOST_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    pub address: String,
    pub name: String,
}

fn store() -> Store {
    Store::new(session::data_dir(), CALENDARS)
}

/// Leaves out what this user cannot decrypt, such as after a new password was
/// forced on the account.
pub fn load() -> Vec<Linked> {
    let read = |line: &String| {
        let (sealed, name) = line.split_once('|')?;
        Some(Linked {
            address: secret::reveal(sealed)?,
            name: name.to_string(),
        })
    };
    store().load().iter().filter_map(read).collect()
}

/// Save the list and tell every part of Crate about it.
pub fn save(all: &[Linked]) -> Result<(), String> {
    let line = |l: &Linked| {
        let sealed = secret::protect(&l.address).map_err(|e| e.to_string())?;
        Ok(format!("{sealed}|{}", l.name))
    };
    let lines = all.iter().map(line).collect::<Result<Vec<_>, String>>()?;
    store().save(&lines).map_err(|e| e.to_string())?;
    window::broadcast(window::registered_message(SETTINGS_MESSAGE));
    Ok(())
}

/// Blocks, so never call it from a UI thread. The error is for the user.
pub fn download(address: &str) -> Result<Calendar, &'static str> {
    let address = Address::parse(address).ok_or("Paste the whole link. It starts with https://")?;
    let (status, body) =
        http::get(&address, MOST_BYTES).map_err(|_| "The calendar could not be reached.")?;
    match status {
        200 => {}
        401 | 403 | 404 | 410 => return Err("The link was refused. Copy it again."),
        _ => return Err("The calendar service has a problem. Try again later."),
    }
    Calendar::parse(&String::from_utf8_lossy(&body))
        .ok_or("This link is no calendar. The right one ends in .ics")
}

/// Check that an address works, and find out what the calendar is called.
pub fn look_up(address: &str) -> Result<Linked, &'static str> {
    let address = address.trim();
    let service = Address::parse(address).map_or("Calendar", |a| a.service());
    let name = download(address)?.name.unwrap_or_else(|| service.into());
    Ok(Linked {
        address: address.to_string(),
        name,
    })
}
