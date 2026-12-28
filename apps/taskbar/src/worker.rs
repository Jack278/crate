//! Slow questions about apps and windows, answered on one background thread.

use std::sync::mpsc::{channel, Sender};

use crate_win::apps::{self, App};
use crate_win::audio;
use crate_win::com::Com;
use crate_win::draw::Image;
use crate_win::icons;
use crate_win::mailbox::Mail;
use crate_win::shell::AppWindow;
use crate_win::toasts::Toast;
use crate_win::wlan;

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
    Toast(Toast),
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
