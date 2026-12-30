//! Locking, sleeping, restarting and shutting down.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, LUID, WIN32_ERROR};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, InitiateShutdownW, LockWorkStation, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT,
    EXIT_WINDOWS_FLAGS, SHTDN_REASON_FLAG_PLANNED, SHUTDOWN_FLAGS, SHUTDOWN_INSTALL_UPDATES,
    SHUTDOWN_POWEROFF, SHUTDOWN_RESTART,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::System::UpdateAgent::{ISystemInformation, SystemInformation};

use crate::sync::Handle;
use crate::Result;

pub fn lock() -> Result<()> {
    // SAFETY: takes no arguments.
    unsafe { LockWorkStation() }
}

/// Ask Windows to sign the user out. Apps can still ask about unsaved work.
pub fn sign_out() -> Result<()> {
    // SAFETY: takes plain values. Signing out needs no special privilege.
    unsafe { ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED) }
}

pub fn sleep() -> Result<()> {
    allow_shutdown()?;
    // SAFETY: takes plain values.
    unsafe { SetSuspendState(0, 0, 0) };
    Ok(())
}

pub fn restart() -> Result<()> {
    end(EWX_REBOOT)
}

pub fn shut_down() -> Result<()> {
    end(EWX_POWEROFF)
}

/// Whether Windows Update has something to finish at the next restart. Can take
/// a while, so keep it off user interface threads. Needs COM.
pub fn updates_waiting() -> Result<bool> {
    // SAFETY: COM is ready on this thread, and the interface is the documented
    // one for this class.
    unsafe {
        let info: ISystemInformation =
            CoCreateInstance(&SystemInformation, None, CLSCTX_INPROC_SERVER)?;
        Ok(info.RebootRequired()?.as_bool())
    }
}

pub fn update_and_shut_down() -> Result<()> {
    update_and(SHUTDOWN_POWEROFF)
}

pub fn update_and_restart() -> Result<()> {
    update_and(SHUTDOWN_RESTART)
}

fn update_and(then: SHUTDOWN_FLAGS) -> Result<()> {
    allow_shutdown()?;
    // SAFETY: null names mean this computer and no message. Without a force
    // flag, apps can still object.
    let status = unsafe {
        InitiateShutdownW(
            PCWSTR::null(),
            PCWSTR::null(),
            0,
            then | SHUTDOWN_INSTALL_UPDATES,
            SHTDN_REASON_FLAG_PLANNED,
        )
    };
    WIN32_ERROR(status).ok()
}

fn end(how: EXIT_WINDOWS_FLAGS) -> Result<()> {
    allow_shutdown()?;
    // SAFETY: takes plain values. Without a force flag, apps can still object.
    unsafe { ExitWindowsEx(how, SHTDN_REASON_FLAG_PLANNED) }
}

/// Every user has the shutdown privilege, but it is off until asked for.
fn allow_shutdown() -> Result<()> {
    let mut token = HANDLE::default();
    let mut id = LUID::default();
    // SAFETY: out pointers are live locals, and the structure describes exactly
    // one privilege.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )?;
        let token = Handle::own(token);
        LookupPrivilegeValueW(None, w!("SeShutdownPrivilege"), &mut id)?;
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: id,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        AdjustTokenPrivileges(token.raw(), false, Some(&privileges), 0, None, None)
    }
}
