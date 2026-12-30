//! Reads what the user pinned and arranged in Windows. Changes nothing there.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate_common::grid::{Cell, Grid};
use crate_common::import::{self, StartPin};
use crate_common::import_icons;
use crate_common::settings::{Place, ICON_SIZES};
use crate_common::tray;
use windows::core::GUID;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    IShellItem2, SHCreateItemFromIDList, SHCreateItemFromParsingName, SHGetKnownFolderPath,
    KF_FLAG_DEFAULT, SIGDN_DESKTOPABSOLUTEPARSING,
};

use crate::apps::{App, APP_ID};
use crate::com::take_string;
use crate::folders::link_target;
use crate::monitor;
use crate::registry::{self, Hive};
use crate::text::Wide;
use crate::{process, Error, Result};

const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer";
const TRAY_ICONS: &str = r"Control Panel\NotifyIconSettings";
/// The app that is File Explorer in the Start menu.
const FILE_EXPLORER: &str = "Microsoft.Windows.Explorer";

/// Something pinned: where it is, and the app it says it belongs to.
struct Pinned {
    path: String,
    id: Option<String>,
}

fn describe(item: &IShellItem2) -> Option<Pinned> {
    // SAFETY: COM is ready on this thread, and `take_string` frees the texts.
    unsafe {
        let path = take_string(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?);
        let id = item.GetString(&APP_ID).ok().map(take_string);
        Some(Pinned {
            path,
            id: id.filter(|id| !id.is_empty()),
        })
    }
}

fn from_list(list: &[u8]) -> Option<Pinned> {
    // Items are read as numbers of two bytes, so give them a place that suits.
    let mut aligned = vec![0u64; list.len().div_ceil(8)];
    for (to, from) in aligned.iter_mut().zip(list.chunks(8)) {
        let mut bytes = [0; 8];
        bytes[..from.len()].copy_from_slice(from);
        *to = u64::from_ne_bytes(bytes);
    }
    // SAFETY: `taskbar_items` made sure that the list ends inside the buffer,
    // which outlives the call.
    let item: IShellItem2 =
        unsafe { SHCreateItemFromIDList(aligned.as_ptr().cast::<ITEMIDLIST>()) }.ok()?;
    describe(&item)
}

fn from_path(path: &str) -> Option<Pinned> {
    let path = Wide::new(path);
    // SAFETY: `path` outlives the call.
    let item: IShellItem2 = unsafe { SHCreateItemFromParsingName(path.ptr(), None) }.ok()?;
    describe(&item)
}

/// The app that something pinned stands for, by the id Crate knows it by.
fn app_of(pinned: &Pinned, apps: &[App]) -> Option<String> {
    let by_id = |id: &str| apps.iter().find(|a| a.id.eq_ignore_ascii_case(id));
    let last = pinned.path.rsplit('\\').next().unwrap_or_default();
    if let Some(app) = pinned.id.as_deref().and_then(by_id).or(by_id(last)) {
        return Some(app.id.clone());
    }
    let name = last.strip_suffix(".lnk")?;
    let target = link_target(&pinned.path);
    let same_name = |a: &&App| a.name.eq_ignore_ascii_case(name);
    let same_program = |a: &&App| match (&a.program, &target) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    };
    let known = apps
        .iter()
        .find(|a| same_name(a) && same_program(a))
        .or_else(|| apps.iter().find(same_program))
        .or_else(|| apps.iter().find(same_name));
    if let Some(app) = known {
        return Some(app.id.clone());
    }
    // Not in the Start menu. Its own path works as well, if it is still there.
    let is_program = |t: &String| t.to_ascii_lowercase().ends_with(".exe");
    match target.filter(is_program) {
        Some(program) => Path::new(&program).is_file().then_some(program),
        None => Path::new(&pinned.path)
            .is_file()
            .then(|| pinned.path.clone()),
    }
}

/// What is pinned to the taskbar, in order. File Explorer becomes `files` if
/// that is given. Needs `Com::for_shell`.
pub fn taskbar_pins(apps: &[App], files: Option<&Path>) -> Vec<String> {
    let band = format!(r"{EXPLORER}\Taskband");
    let saved = registry::read_binary(Hive::CurrentUser, &band, "Favorites").unwrap_or_default();
    let ids = import::taskbar_items(&saved)
        .into_iter()
        .filter_map(from_list)
        .filter_map(|pinned| app_of(&pinned, apps))
        .map(|id| match files {
            Some(files) if id.eq_ignore_ascii_case(FILE_EXPLORER) => files.display().to_string(),
            _ => id,
        });
    import::once(ids)
}

/// What is pinned in Start, in order. Needs `Com::for_shell`.
pub fn start_pins(apps: &[App]) -> Result<Vec<String>> {
    let ids = import::start_pins(&start_layout()?)
        .into_iter()
        .filter_map(|pin| match pin {
            StartPin::App(id) => apps
                .iter()
                .find(|a| a.id.eq_ignore_ascii_case(&id))
                .map(|a| a.id.clone()),
            StartPin::Link(path) => {
                let path = import::expand(&path, |name| std::env::var(name).ok());
                app_of(&from_path(&path)?, apps)
            }
        })
        // Start only shows apps that are installed.
        .filter(|id| apps.iter().any(|a| &a.id == id));
    Ok(import::once(ids))
}

/// Windows keeps the pins of Start in a form of its own. This command, which
/// is part of Windows, is the documented way to get at them.
fn start_layout() -> Result<String> {
    const PATIENCE: Duration = Duration::from_secs(20);
    let file = std::env::temp_dir().join(format!("crate-start-{}.json", std::process::id()));
    let powershell = process::system_folder().join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg("Export-StartLayout -Path $env:CRATE_START_LAYOUT")
        .env("CRATE_START_LAYOUT", &file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let since = Instant::now();
    while child.try_wait()?.is_none() {
        if since.elapsed() > PATIENCE {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let text = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    text.map_err(Error::from)
}

/// Which icons next to the clock are shown and which are tucked away, as the
/// taskbar saves them.
pub fn tray_icons() -> Vec<String> {
    let user = Hive::CurrentUser;
    let order = registry::read_binary(user, TRAY_ICONS, "UIOrderList").unwrap_or_default();
    let icons = import::in_saved_order(registry::key_names(user, TRAY_ICONS), &order);
    let own = process::explorer_path().display().to_string();
    let line = |name: String| {
        let key = format!(r"{TRAY_ICONS}\{name}");
        let program = full_path(&registry::read_string(user, &key, "ExecutablePath")?)?;
        // Crate has symbols of its own for what Explorer shows.
        if program.eq_ignore_ascii_case(&own) {
            return None;
        }
        let guid = registry::read_string(user, &key, "IconGuid");
        let id = match guid.as_deref().and_then(import::guid_bytes) {
            Some(guid) => tray::guid_id(&guid),
            None => tray::window_id(&program, registry::read_u32(user, &key, "UID")?),
        };
        let shown = registry::read_u32(user, &key, "IsPromoted") == Some(1);
        Some(format!("{}{id}", if shown { '+' } else { '-' }))
    };
    import::once(icons.into_iter().filter_map(line))
}

/// Windows writes `{id of Program Files}\App\app.exe`.
fn full_path(saved: &str) -> Option<String> {
    let Some((id, rest)) = import::split_known_folder(saved) else {
        return Some(saved.into());
    };
    let id = GUID::try_from(id.trim_matches(['{', '}'])).ok()?;
    // SAFETY: `id` is a live local, and `take_string` frees the result.
    let folder = unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None) }.ok()?;
    Some(format!(r"{}\{rest}", take_string(folder)))
}

/// Where the buttons sit on the taskbar. Windows 11 centres them by default.
pub fn taskbar_alignment() -> Place {
    let advanced = format!(r"{EXPLORER}\Advanced");
    match registry::read_u32(Hive::CurrentUser, &advanced, "TaskbarAl") {
        Some(0) => Place::Start,
        _ => Place::Centre,
    }
}

/// Where Explorer keeps what it knows about the desktop.
const DESKTOP: &str = r"Software\Microsoft\Windows\Shell\Bags\1\Desktop";

/// How large the icons on the desktop are.
pub fn desktop_icon_size() -> Option<u16> {
    let size = registry::read_u32(Hive::CurrentUser, DESKTOP, "IconSize")?;
    u16::try_from(size).ok().filter(|s| ICON_SIZES.contains(s))
}

/// Where the icons on the desktop are, for the monitors connected now. `icon`
/// is their size. Call `monitor::enable_per_monitor_dpi` first.
pub fn desktop_places(icon: u16) -> Vec<(String, Cell)> {
    let saved = registry::read_binary(Hive::CurrentUser, DESKTOP, "IconLayouts");
    let all = import_icons::arrangements(&saved.unwrap_or_default());
    let mut monitors = monitor::all();
    monitors.sort_by_key(|m| m.number);
    let grids: Vec<(u32, u32)> = monitors
        .iter()
        .map(|m| {
            let grid = Grid::fitting(m.number, m.room(), icon.into());
            (grid.columns.into(), grid.rows.into())
        })
        .collect();
    let screens = import_icons::best(all, &grids).unwrap_or_default();
    // Explorer counts the monitors, so the order is what matters.
    screens
        .into_iter()
        .zip(&monitors)
        .flat_map(|(screen, m)| {
            screen.icons.into_iter().map(|(name, column, row)| {
                let screen = m.number;
                (
                    name,
                    Cell {
                        screen,
                        column,
                        row,
                    },
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_find_their_app() {
        let app = |name: &str, id: &str, program: Option<&str>| App {
            name: name.into(),
            id: id.into(),
            program: program.map(String::from),
        };
        let apps = [
            app("Mail", "Maker.Mail_x!App", None),
            app("Paint", "Paint.Id", None),
        ];
        let find = |path: &str, id: Option<&str>| {
            let id = id.map(String::from);
            app_of(
                &Pinned {
                    path: path.into(),
                    id,
                },
                &apps,
            )
        };
        let mail = Some("Maker.Mail_x!App".to_string());
        assert_eq!(find("odd", Some("maker.mail_X!app")), mail);
        assert_eq!(find(r"::{1}\Maker.Mail_x!App", None), mail);
        assert_eq!(
            find(r"C:\no\paint.lnk", Some("Gone")),
            Some("Paint.Id".into())
        );
        assert_eq!(find(r"C:\no\gone.lnk", None), None);
    }

    #[test]
    fn known_folders_are_written_out() {
        let windows = full_path(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\explorer.exe").unwrap();
        assert!(windows.eq_ignore_ascii_case(&process::explorer_path().display().to_string()));
        assert_eq!(full_path(r"C:\a.exe").as_deref(), Some(r"C:\a.exe"));
    }

    /// cargo test -p crate-win desktop_places -- --ignored --nocapture
    #[test]
    #[ignore = "needs a desktop that Explorer has arranged"]
    fn desktop_places_are_found() {
        monitor::enable_per_monitor_dpi();
        let size = desktop_icon_size().unwrap();
        let places = desktop_places(size);
        println!("icons of {size}");
        for (name, cell) in &places {
            println!("{cell:?} {name}");
        }
        assert!(!places.is_empty());
    }
}
