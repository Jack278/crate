//! Opens the account menu in Start and follows it into Windows settings.
//!
//! This opens windows and takes the focus, so it does not run by default:
//!
//! ```text
//! cargo test -p crate-launcher --test menus -- --ignored
//! ```

#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

use crate_common::names::OPEN_START_MESSAGE;
use crate_ui::menu::{click_item, MENU_CLASS};
use crate_win::driver::{click, wait_for, windows};
use crate_win::window::{broadcast, registered_message, Window};

const SOON: Duration = Duration::from_secs(8);

/// Ends the program and takes its settings away, whatever happens.
struct Running(Child, PathBuf);

impl Running {
    fn start() -> Running {
        let data = std::env::temp_dir().join(format!("crate-launcher-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let program = Command::new(env!("CARGO_BIN_EXE_crate-launcher"))
            .arg("--alongside")
            .env("LOCALAPPDATA", &data)
            .spawn();
        Running(program.unwrap(), data)
    }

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

/// The windows of Store apps, of which Settings is one.
fn store_windows() -> Vec<Window> {
    let running = crate_win::process::list();
    let hosts = running
        .iter()
        .filter(|p| p.1.eq_ignore_ascii_case("ApplicationFrameHost.exe"));
    hosts
        .flat_map(|p| windows(p.0, "ApplicationFrameWindow"))
        .collect()
}

#[test]
#[ignore = "takes the focus; see the top of this file"]
fn account_settings_opens_from_start() {
    let before = store_windows();
    let start = Running::start();
    // It answers once it has loaded, so ask until it does.
    let mut asked = 0;
    let window = wait_for(SOON, || {
        let found = start.window("Crate.Launcher");
        if found.is_none() && asked % 60 == 40 {
            broadcast(registered_message(OPEN_START_MESSAGE));
        }
        asked += 1;
        found
    });
    let window = window.expect("Start did not open");
    std::thread::sleep(Duration::from_millis(500));

    let px = |v: i32| v * window.dpi() as i32 / 96;
    click(&window, px(60), window.area().height() - px(28), false);
    let menu = wait_for(SOON, || start.window(MENU_CLASS)).expect("no account menu");
    std::thread::sleep(Duration::from_millis(300));
    assert!(click_item(&menu, "Account settings"));

    let opened = wait_for(SOON, || {
        store_windows().into_iter().find(|w| !before.contains(w))
    });
    let opened = opened.expect("Windows settings did not open");
    opened.close();
    // Windows may use the same window again for whoever asks next.
    wait_for(SOON, || (!store_windows().contains(&opened)).then_some(()));
}
