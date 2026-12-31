//! Divides, hides and drags what is on a real taskbar, and reads what it saved.
//!
//! This opens a second taskbar for a moment and takes the focus, so it does not
//! run by default:
//!
//! ```text
//! cargo test -p crate-taskbar --test arrange -- --ignored
//! ```

#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

use crate_common::layout::scale;
use crate_ui::menu::{click_item, MENU_CLASS};
use crate_win::driver::{click, wait_for, windows};
use crate_win::window::Window;

const SOON: Duration = Duration::from_secs(8);
const NOTEPAD: &str = r"C:\Windows\System32\notepad.exe";

/// Ends the program and takes its settings away, whatever happens.
struct Running(Child, PathBuf);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

impl Running {
    fn start() -> Self {
        let data = std::env::temp_dir().join(format!("crate-arrange-{}", std::process::id()));
        let folder = data.join("Crate");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("taskbar-pins.txt"), NOTEPAD).unwrap();
        // The clock alone at the left end, where it is easy to find.
        let settings = "bar-icons=end\nbar-status-place=start\nbar-status=clock,volume";
        std::fs::write(folder.join("settings.txt"), settings).unwrap();
        let program = Command::new(env!("CARGO_BIN_EXE_crate-taskbar"))
            .arg("--alongside")
            .env("LOCALAPPDATA", &data)
            .spawn();
        Self(program.unwrap(), data)
    }

    /// Right-click a place on the bar and choose something.
    fn choose(&self, bar: &Window, x: i32, name: &str) {
        let menu = || windows(self.0.id(), MENU_CLASS).first().copied();
        click(bar, x, bar.area().height() / 2, true);
        let menu = wait_for(SOON, menu).expect("no menu");
        std::thread::sleep(Duration::from_millis(200));
        assert!(click_item(&menu, name), "{name} is not in the menu");
    }

    /// Wait until a file has a line that starts like this.
    fn saved(&self, file: &str, line: &str) {
        let path = self.1.join("Crate").join(file);
        let found = wait_for(SOON, || {
            let text = std::fs::read_to_string(&path).ok()?;
            text.lines().any(|l| l.starts_with(line)).then_some(())
        });
        let text = std::fs::read_to_string(&path);
        assert!(found.is_some(), "no {line} in {text:?}");
    }
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn parts_are_divided_and_hidden_from_their_menus() {
    let taskbar = Running::start();
    let bars = || {
        let all = windows(taskbar.0.id(), "Crate.Bar");
        // The first one is on the main monitor.
        all.into_iter().max_by_key(|b| b.area().left == 0)
    };
    let bar = wait_for(SOON, bars).expect("no taskbar");
    std::thread::sleep(Duration::from_millis(1000));
    let px = |v| scale(v, bar.dpi());

    taskbar.choose(&bar, px(40), "Add divider before");
    taskbar.saved("settings.txt", "bar-status=divider,clock,volume");
    taskbar.choose(&bar, px(8), "Remove divider");
    taskbar.saved("settings.txt", "bar-status=clock,volume");
    taskbar.choose(&bar, px(40), "Hide from taskbar");
    taskbar.saved("settings.txt", "bar-status=-clock,volume");
}
