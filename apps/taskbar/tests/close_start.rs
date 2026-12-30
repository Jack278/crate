//! Clicks the taskbar and waits for it to tell Start to close.
//!
//! This opens a second taskbar for a moment, and closes the Start of a Crate
//! that is running, so it does not run by default:
//!
//! ```text
//! cargo test -p crate-taskbar --test close_start -- --ignored
//! ```

#![cfg(windows)]

use std::cell::Cell;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::rc::Rc;
use std::time::Duration;

use crate_common::layout::Rect;
use crate_common::names::CLOSE_START_MESSAGE;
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
fn a_click_on_the_taskbar_closes_start() {
    let listener = Rc::new(Listener {
        wanted: window::registered_message(CLOSE_START_MESSAGE),
        heard: Cell::new(false),
    });
    let kind = Kind::Hidden;
    let ear = window::create("Crate.Test", kind, Rect::default(), false, listener.clone());
    let ear = ear.unwrap();

    let data = std::env::temp_dir().join(format!("crate-close-start-{}", std::process::id()));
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
    let clock = area.width() - 60 * bar.dpi() as i32 / 96;
    click(&bar, clock, area.height() / 2, false);
    ear.start_timer(1, 5_000, 0);
    window::run().unwrap();
    assert!(listener.heard.get(), "Start was not told");
}
