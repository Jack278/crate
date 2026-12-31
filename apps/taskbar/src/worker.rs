//! Slow questions about apps and windows, answered on one background thread.

use std::sync::mpsc::{channel, Sender};
use std::time::Duration;

use crate_common::battery::Battery;
use crate_win::apps::{self, App};
use crate_win::audio;
use crate_win::bluetooth;
use crate_win::com::Com;
use crate_win::draw::Image;
use crate_win::ethernet;
use crate_win::explorer::{self, FolderWindow};
use crate_win::icons;
use crate_win::mailbox::Mail;
use crate_win::process;
use crate_win::shell::AppWindow;
use crate_win::toasts::Toast;
use crate_win::wlan;

use crate::calendars;

pub enum Job {
    LoadApps,
    /// Which app does this window belong to?
    Identify(AppWindow),
    /// The icon for an app. The window is asked if the app has none.
    Icon(String, Option<AppWindow>),
    /// Files recently opened with an app, for its menu.
    Recent(String),
}

pub enum Update {
    Apps(Vec<App>),
    Identified(AppWindow, String),
    Icon(String, Option<Image>),
    Recent(String, Vec<String>),
    Audio(audio::State),
    Wifi(wlan::State),
    Ethernet(ethernet::State),
    /// Whether flight mode is on. `None` if it cannot be switched.
    Flight(Option<bool>),
    Bluetooth(bluetooth::State),
    Batteries(Vec<Battery>),
    Toast(Toast),
    Calendars(Vec<calendars::Feed>),
}

pub fn start(mail: Mail<Update>, icon_size: i32) -> Sender<Job> {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let Ok(_com) = Com::for_shell() else { return };
        let mut installed: Vec<App> = Vec::new();
        while let Ok(job) = receive.recv() {
            mail.send(match job {
                Job::LoadApps => {
                    installed = apps::installed();
                    Update::Apps(installed.clone())
                }
                Job::Identify(window) => match apps::identify(window, &installed) {
                    Some(key) => Update::Identified(window, key),
                    // The window has already gone.
                    None => continue,
                },
                Job::Icon(key, window) => {
                    let image = icons::from_path(&apps::address(&key), icon_size, false)
                        .or_else(|| window.and_then(icons::from_window));
                    Update::Icon(key, image)
                }
                Job::Recent(key) => {
                    let files = apps::recent_files(&key, 10);
                    Update::Recent(key, files)
                }
            });
        }
    });
    send
}

/// Another program opened a folder in File Explorer. Show it in Crate instead.
/// Places that are no real folder, such as Control Panel, stay as they are.
pub fn take_folder(window: AppWindow) -> crate_win::Result<()> {
    let find = || -> crate_win::Result<Option<FolderWindow>> {
        let all = explorer::folder_windows()?;
        Ok(all.into_iter().find(|w| w.window == window.key()))
    };
    let wait = || std::thread::sleep(Duration::from_millis(50));
    // Explorer fills in its new window bit by bit, and the selection last.
    let mut found = None;
    for _ in 0..60 {
        found = find()?;
        if found.is_some() || !window.exists() {
            break;
        }
        wait();
    }
    for _ in 0..6 {
        match &found {
            Some(f) if f.selected.is_none() => wait(),
            _ => break,
        }
        found = find()?;
    }
    let Some(found) = found else { return Ok(()) };
    match &found.selected {
        Some(file) => process::open_files(&["--select", file])?,
        None => process::open_files(&[&found.folder])?,
    }
    window.close();
    Ok(())
}

/// Run something that may block or show its own windows.
pub fn detached(work: impl FnOnce() -> crate_win::Result<()> + Send + 'static) {
    std::thread::spawn(move || {
        if let Ok(_com) = Com::for_shell() {
            if let Err(e) = work() {
                let folder = crate_win::session::log_dir();
                crate_common::log::Log::open(folder.as_deref(), "taskbar")
                    .write(&format!("could not open: {e}"));
            }
        }
    });
}
