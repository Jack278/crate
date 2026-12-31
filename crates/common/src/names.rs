//! Names shared between processes. Keep them in one place so they cannot drift.

pub const SHELL_CORE_EXE: &str = "crate-shell-core.exe";
pub const TASKBAR_EXE: &str = "crate-taskbar.exe";
pub const LAUNCHER_EXE: &str = "crate-launcher.exe";
pub const DESKTOP_EXE: &str = "crate-desktop.exe";
pub const INDEXER_EXE: &str = "crate-indexer.exe";
pub const SETTINGS_EXE: &str = "crate-settings.exe";
pub const FILES_EXE: &str = "crate-files.exe";
pub const SETUP_EXE: &str = "crate-setup.exe";
pub const PROBE_EXE: &str = "crate-probe.exe";

/// Every executable that makes up an installation.
pub const ALL_EXES: [&str; 9] = [
    SHELL_CORE_EXE,
    TASKBAR_EXE,
    LAUNCHER_EXE,
    DESKTOP_EXE,
    INDEXER_EXE,
    SETTINGS_EXE,
    FILES_EXE,
    SETUP_EXE,
    PROBE_EXE,
];

pub const INDEXER_SERVICE: &str = "CrateIndexer";
pub const INDEXER_TITLE: &str = "Crate file name index";

/// Broadcast when Start should open, for example from the taskbar button.
pub const OPEN_START_MESSAGE: &str = "Crate.OpenStart";
/// Broadcast after a click on the taskbar, which never takes the focus, so Start
/// would not notice that the user went elsewhere.
pub const CLOSE_START_MESSAGE: &str = "Crate.CloseStart";
/// Broadcast when the desktop should show, or the windows come back. The
/// launcher does it, because it has Win+D and knows which windows it hid.
pub const SHOW_DESKTOP_MESSAGE: &str = "Crate.ShowDesktop";
/// Broadcast after another process changed the taskbar's pinned apps.
pub const PINS_MESSAGE: &str = "Crate.PinsChanged";
/// Broadcast after Crate Settings saved a change.
pub const SETTINGS_MESSAGE: &str = "Crate.SettingsChanged";
/// Settings files shared between processes.
pub const SETTINGS: &str = "settings";
pub const TASKBAR_PINS: &str = "taskbar-pins";
pub const START_PINS: &str = "start-pins";
pub const TRAY: &str = "tray";
/// The addresses of linked calendars, encrypted, and their names.
pub const CALENDARS: &str = "calendars";
pub const DESKTOP_PLACES: &str = "desktop-places";
/// The pictures of Windows Spotlight, and the folder that they are in.
pub const SPOTLIGHT: &str = "spotlight";
/// The folders that search is limited to. Empty means everywhere.
pub const SEARCH_FOLDERS: &str = "search-folders";

/// Set by the taskbar once its first frame is on screen.
pub const TASKBAR_READY_EVENT: &str = r"Local\Crate.Taskbar.Ready";
/// Signalled to end Crate. In shell mode this hands the session to Explorer.
pub const STOP_EVENT: &str = r"Local\Crate.Stop";
/// Only one shell-core may run per session.
pub const CORE_SINGLETON: &str = r"Local\Crate.ShellCore";

/// Only one settings window may be open per session.
pub const SETTINGS_SINGLETON: &str = r"Local\Crate.Settings";
pub const SETTINGS_CLASS: &str = "Crate.Settings";
/// Show this page in the settings window that is open already.
pub const SETTINGS_PAGE: usize = 0x4352_5331;

/// The file manager runs once per session and opens every window itself.
pub const FILES_SINGLETON: &str = r"Local\Crate.Files";
/// Its hidden window, which takes requests from later copies.
pub const FILES_CONTROL_CLASS: &str = "Crate.FilesControl";
/// Marks a request to the file manager: its arguments, one per line.
pub const FILES_REQUEST: usize = 0x4352_4631;

/// The per-user key that Winlogon reads to decide which shell to start.
pub const WINLOGON_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
pub const WINLOGON_SHELL_VALUE: &str = "Shell";

/// Crate's own per-user settings.
pub const CRATE_KEY: &str = r"Software\Crate";
pub const PREVIOUS_SHELL_VALUE: &str = "PreviousShell";
pub const FAILED_STARTS_VALUE: &str = "FailedStarts";
/// Volatile key: Windows drops it at sign-out, so it marks "this session".
pub const SESSION_KEY: &str = r"Software\Crate\Session";

/// Windows makes one key in here for every session, named after its number.
pub const SESSION_INFO_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo";
/// Whichever shell makes this key first runs the startup apps of the session.
pub const STARTUP_LATCH: &str = "RunStuffHasBeenRun";
/// Makes shell-core start the startup tasks of Store apps, and nothing else.
pub const STORE_STARTUP_ARG: &str = "--store-startup";

/// Lists Crate under Installed apps in Settings.
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Crate";

/// Class name that applications look up when they add a tray icon.
pub const TRAY_CLASS: &str = "Shell_TrayWnd";

/// How the shell is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Crate is the shell for this session.
    Shell,
    /// Explorer is still the shell; Crate runs next to it for development.
    Alongside,
}

impl Mode {
    pub fn as_arg(self) -> &'static str {
        match self {
            Mode::Shell => "--shell",
            Mode::Alongside => "--alongside",
        }
    }

    pub fn from_args<I: IntoIterator<Item = String>>(args: I) -> Option<Mode> {
        args.into_iter().find_map(|a| match a.as_str() {
            "--shell" => Some(Mode::Shell),
            "--alongside" => Some(Mode::Alongside),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_round_trips_through_arguments() {
        for mode in [Mode::Shell, Mode::Alongside] {
            let args = vec!["exe".to_string(), mode.as_arg().to_string()];
            assert_eq!(Mode::from_args(args), Some(mode));
        }
        assert_eq!(Mode::from_args(vec!["exe".to_string()]), None);
    }
}
