//! Links a public calendar of Google by hand, as a person would.
//!
//! This opens windows, takes the focus and needs the internet, so it does not
//! run by default:
//!
//! ```text
//! cargo test -p crate-taskbar --test calendar -- --ignored
//! ```

#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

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
    let program = Command::new(env!("CARGO_BIN_EXE_crate-taskbar"))
        .arg("--alongside")
        .env("LOCALAPPDATA", &data)
        .spawn();
    let taskbar = Running(program.unwrap(), data.clone());
    let bar = wait_for(SOON, || taskbar.window("Crate.Bar")).expect("no taskbar");
    std::thread::sleep(Duration::from_millis(1000));

    let px = |v: i32| v * bar.dpi() as i32 / 96;
    let area = bar.area();
    click(&bar, area.width() - px(40), area.height() / 2, false);
    let panel = wait_for(SOON, || taskbar.window("Crate.Flyout")).expect("no panel");
    std::thread::sleep(Duration::from_millis(300));

    // The button for the calendars, then the one that links Google's.
    click(&panel, px(330), px(224), false);
    std::thread::sleep(Duration::from_millis(300));
    click(&panel, px(180), px(267), false);
    std::thread::sleep(Duration::from_millis(300));
    letters(&panel, HOLIDAYS);
    key(&panel, 0x0D);

    let file = data.join("Crate").join("calendars.txt");
    let saved = wait_for(SOON, || std::fs::read_to_string(&file).ok()).expect("not linked");
    assert!(!saved.contains("google"), "the address is readable");
    let (sealed, name) = saved.trim().split_once('|').unwrap();
    assert_eq!(crate_win::secret::reveal(sealed).as_deref(), Some(HOLIDAYS));
    assert!(!name.is_empty());
}
