//! Which shell this user gets, and how to give Explorer back.

use std::path::{Path, PathBuf};

use crate_common::names::*;
use windows::Win32::System::Shutdown::{ExitWindowsEx, EWX_LOGOFF, SHUTDOWN_REASON};

use crate::registry::{self, Hive};
use crate::{process, Result};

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

/// `%LOCALAPPDATA%\Crate\logs`
pub fn log_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Crate\logs"))
}

/// Ask Windows to sign the user out. Apps still get to prompt about unsaved work.
pub fn sign_out() -> Result<()> {
    // SAFETY: takes plain values. EWX_LOGOFF needs no special privilege.
    unsafe { ExitWindowsEx(EWX_LOGOFF, SHUTDOWN_REASON(0)) }
}
