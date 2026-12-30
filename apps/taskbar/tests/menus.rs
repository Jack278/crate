//! Opens the menu of the Start button and follows it into Windows settings.
//!
//! This opens windows and takes the focus, so it does not run by default:
//!
//! ```text
//! cargo test -p crate-taskbar --test menus -- --ignored
//! ```

#![cfg(windows)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Duration;

use crate_ui::menu::{click_item, MENU_CLASS};
use crate_win::driver::{click, is_above, wait_for, windows};
use crate_win::window::Window;

const SOON: Duration = Duration::from_secs(8);

/// Ends the program and takes its settings away, whatever happens.
struct Running(Child, PathBuf);

impl Running {
    fn start() -> Running {
        let data = std::env::temp_dir().join(format!("crate-taskbar-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let program = Command::new(env!("CARGO_BIN_EXE_crate-taskbar"))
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
fn windows_settings_opens_from_the_start_button() {
    let before = store_windows();
    let taskbar = Running::start();
    let bar = wait_for(SOON, || taskbar.window("Crate.Bar")).expect("no taskbar");
    std::thread::sleep(Duration::from_millis(1000));

    // More than once, because the menu used to open behind the bar sometimes.
    let px = |v: i32| v * bar.dpi() as i32 / 96;
    let open = || {
        click(&bar, px(24), bar.area().height() / 2, true);
        let menu = wait_for(SOON, || taskbar.window(MENU_CLASS)).expect("no menu");
        std::thread::sleep(Duration::from_millis(200));
        assert!(is_above(&menu, &bar), "the menu is behind the bar");
        menu
    };
    for _ in 0..5 {
        open();
        crate_win::driver::key(&bar, 0x1B);
        wait_for(SOON, || taskbar.window(MENU_CLASS).is_none().then_some(()))
            .expect("Escape did not close the menu");
    }
    assert!(click_item(&open(), "Windows settings"));

    let opened = wait_for(SOON, || {
        store_windows().into_iter().find(|w| !before.contains(w))
    });
    let opened = opened.expect("Windows settings did not open");
    opened.close();
    // Windows may use the same window again for whoever asks next.
    wait_for(SOON, || (!store_windows().contains(&opened)).then_some(()));
}
