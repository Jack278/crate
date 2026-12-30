//! Links a public calendar of Google by hand, as a person would.
//!
//! This opens windows, takes the focus and needs the internet, so it does not
//! run by default:
//!
//! ```text
//! cargo test -p crate-settings --test calendar -- --ignored
//! ```

#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

use crate_common::names::SETTINGS_CLASS;
use crate_win::driver::{click, key, letters, wait_for, windows};
use crate_win::window::Window;

const SOON: Duration = Duration::from_secs(20);
const HOLIDAYS: &str = "https://calendar.google.com/calendar/ical/\
    en.uk%23holiday%40group.v.calendar.google.com/public/basic.ics";

/// Ends the program and takes its settings away, whatever happens.
struct Running(Child, PathBuf);

impl Running {
    fn window(&self, class: &str) -> Option<Window> {
        windows(self.0.id(), class).first().copied()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

#[test]
#[ignore = "takes the focus and needs the internet; see the top of this file"]
fn a_calendar_can_be_linked() {
    let data = std::env::temp_dir().join(format!("crate-calendar-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let program = Command::new(env!("CARGO_BIN_EXE_crate-settings"))
        .arg("calendar")
        .env("LOCALAPPDATA", &data)
        .spawn();
    let settings = Running(program.unwrap(), data.clone());
    // There is only one settings window, so close yours before this runs.
    let window = wait_for(SOON, || settings.window(SETTINGS_CLASS)).expect("no window");
    std::thread::sleep(Duration::from_millis(500));

    let px = |v: i32| v * window.dpi() as i32 / 96;
    click(&window, px(500), px(227), false);
    std::thread::sleep(Duration::from_millis(300));
    letters(&window, HOLIDAYS);
    key(&window, 0x0D);

    let file = data.join("Crate").join("calendars.txt");
    let saved = wait_for(SOON, || std::fs::read_to_string(&file).ok()).expect("not linked");
    assert!(!saved.contains("google"), "the address is readable");
    let (sealed, name) = saved.trim().split_once('|').unwrap();
    assert_eq!(crate_win::secret::reveal(sealed).as_deref(), Some(HOLIDAYS));
    assert!(!name.is_empty());
}
