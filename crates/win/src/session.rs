//! Which shell this user gets, and how to give Explorer back.

use std::path::{Path, PathBuf};

use crate_common::names::*;
use crate_common::settings::Settings;
use crate_common::store::Store;

use crate::registry::{self, Hive};
use crate::{process, Result};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;

/// The current per-user shell override, if there is one.
pub fn user_shell() -> Option<String> {
    registry::read_string(Hive::CurrentUser, WINLOGON_KEY, WINLOGON_SHELL_VALUE)
}

fn is_crate(shell: &str) -> bool {
    shell.to_ascii_lowercase().contains(SHELL_CORE_EXE)
}

/// True when the next sign-in will start Crate.
pub fn crate_is_user_shell() -> bool {
    user_shell().is_some_and(|s| is_crate(&s))
}

/// Make Crate this user's shell from the next sign-in. Any other custom shell
/// is remembered so that it can be put back.
pub fn set_crate_shell(exe: &Path) -> Result<()> {
    match user_shell() {
        Some(previous) if !is_crate(&previous) => {
            registry::write_user_string(CRATE_KEY, PREVIOUS_SHELL_VALUE, &previous)?;
        }
        Some(_) => {}
        None => registry::delete_user_value(CRATE_KEY, PREVIOUS_SHELL_VALUE)?,
    }
    reset_failed_starts()?;
    registry::write_user_string(
        WINLOGON_KEY,
        WINLOGON_SHELL_VALUE,
        &format!("\"{}\"", exe.display()),
    )
}

/// Undo `set_crate_shell`. Without a remembered shell the override is removed,
/// and Windows falls back to Explorer. Leaves other custom shells alone.
pub fn restore_shell() -> Result<()> {
    if crate_is_user_shell() {
        match registry::read_string(Hive::CurrentUser, CRATE_KEY, PREVIOUS_SHELL_VALUE) {
            Some(previous) => {
                registry::write_user_string(WINLOGON_KEY, WINLOGON_SHELL_VALUE, &previous)?;
            }
            None => registry::delete_user_value(WINLOGON_KEY, WINLOGON_SHELL_VALUE)?,
        }
    }
    registry::delete_user_value(CRATE_KEY, PREVIOUS_SHELL_VALUE)?;
    reset_failed_starts()
}

/// The key that says whether this session's startup apps have run. Explorer
/// and the host of Store apps both look at it.
fn startup_latch() -> Result<String> {
    let mut session = 0;
    // SAFETY: `session` is a live local.
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }?;
    Ok(format!(r"{SESSION_INFO_KEY}\{session}\{STARTUP_LATCH}"))
}

/// Tell the rest of Windows that Crate runs the startup apps. The host of Store
/// apps would run them too otherwise, even those that are switched off in Task
/// Manager. Returns false if somebody has claimed them before.
pub fn claim_startup_apps() -> Result<bool> {
    registry::create_session_latch(&startup_latch()?)
}

/// Undo `claim_startup_apps`, so that Explorer runs them after all.
pub fn release_startup_apps() -> Result<()> {
    registry::delete_user_key(&startup_latch()?)
}

/// Whether the Print Screen key takes a snip. Windows 11 does so by default.
pub fn print_screen_snips() -> bool {
    let key = r"Control Panel\Keyboard";
    registry::read_u32(Hive::CurrentUser, key, "PrintScreenKeyForSnippingEnabled") != Some(0)
}

/// Start Explorer. It becomes the full shell only if `restore_shell` ran first
/// and no other taskbar exists; otherwise it just opens a folder window.
pub fn start_explorer() -> Result<u32> {
    process::launch(&format!("\"{}\"", process::explorer_path().display()))
}

pub fn failed_starts() -> u32 {
    registry::read_u32(Hive::CurrentUser, CRATE_KEY, FAILED_STARTS_VALUE).unwrap_or(0)
}

pub fn set_failed_starts(count: u32) -> Result<()> {
    registry::write_user_u32(CRATE_KEY, FAILED_STARTS_VALUE, count)
}

pub fn reset_failed_starts() -> Result<()> {
    registry::delete_user_value(CRATE_KEY, FAILED_STARTS_VALUE)
}

/// `%LOCALAPPDATA%\Crate`, where settings and logs live.
pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Crate"))
}

pub fn log_dir() -> Option<PathBuf> {
    Some(data_dir()?.join("logs"))
}

fn settings_store() -> Store {
    Store::new(data_dir(), SETTINGS)
}

fn search_folder_store() -> Store {
    Store::new(data_dir(), SEARCH_FOLDERS)
}

/// The folders that search is limited to. Empty means everywhere.
pub fn search_folders() -> Vec<String> {
    search_folder_store().load()
}

/// Save the folders and tell every part of Crate about it.
pub fn save_search_folders(folders: &[String]) -> std::io::Result<()> {
    search_folder_store().save(folders)?;
    crate::window::broadcast(crate::window::registered_message(SETTINGS_MESSAGE));
    Ok(())
}

/// What the user chose in Crate Settings.
pub fn settings() -> Settings {
    Settings::from_lines(&settings_store().load())
}

/// Save a change and tell every part of Crate about it.
pub fn save_settings(settings: &Settings) -> std::io::Result<()> {
    settings_store().save(&settings.to_lines())?;
    crate::window::broadcast(crate::window::registered_message(SETTINGS_MESSAGE));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads only. If Windows ever renames the key, this is how to find out.
    #[test]
    #[ignore = "needs a session that Windows has signed in to"]
    fn windows_uses_the_same_latch() {
        let latch = startup_latch().unwrap();
        let (session, name) = latch.rsplit_once('\\').unwrap();
        let keys = registry::key_names(Hive::CurrentUser, session);
        assert!(keys.iter().any(|k| k == name), "{latch}");
    }
}
