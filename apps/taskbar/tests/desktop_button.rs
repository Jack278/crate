//! Clicks the strip at the end of the taskbar and waits for what it sends.
//!
//! This opens a second taskbar for a moment, and a launcher of this version
//! that is running would hide every window, so it does not run by default:
//!
//! ```text
//! cargo test -p crate-taskbar --test desktop_button -- --ignored
//! ```

#![cfg(windows)]

use std::cell::Cell;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::rc::Rc;
use std::time::Duration;

use crate_common::layout::Rect;
use crate_common::names::SHOW_DESKTOP_MESSAGE;
use crate_win::driver::{click, wait_for, windows};
use crate_win::window::{self, Handler, Kind, Message, Window};

/// Ends the program and takes its settings away, whatever happens.
struct Running(Child, PathBuf);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

/// Stands in for the launcher.
struct Listener {
    wanted: u32,
    heard: Cell<bool>,
}

impl Handler for Listener {
    fn message(&self, _: &Window, message: Message<'_>) -> Option<isize> {
        match message {
            Message::Other { id, .. } if id == self.wanted => self.heard.set(true),
            Message::Timer(_) => {}
            _ => return None,
        }
        window::quit();
        Some(0)
    }
}

#[test]
#[ignore = "opens a taskbar; see the top of this file"]
fn the_very_corner_asks_for_the_desktop() {
    let listener = Rc::new(Listener {
        wanted: window::registered_message(SHOW_DESKTOP_MESSAGE),
        heard: Cell::new(false),
    });
    let kind = Kind::Hidden;
    let ear = window::create("Crate.Test", kind, Rect::default(), false, listener.clone());
    let ear = ear.unwrap();

    let data = std::env::temp_dir().join(format!("crate-desktop-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let program = Command::new(env!("CARGO_BIN_EXE_crate-taskbar"))
        .arg("--alongside")
        .env("LOCALAPPDATA", &data)
        .spawn();
    let taskbar = Running(program.unwrap(), data);
    let bar = wait_for(Duration::from_secs(8), || {
        windows(taskbar.0.id(), "Crate.Bar").first().copied()
    });
    let bar = bar.expect("no taskbar");
    std::thread::sleep(Duration::from_millis(500));

    let area = bar.area();
    click(&bar, area.width() - 1, area.height() - 1, false);
    ear.start_timer(1, 5_000, 0);
    window::run().unwrap();
    assert!(listener.heard.get(), "the button did nothing");
}
