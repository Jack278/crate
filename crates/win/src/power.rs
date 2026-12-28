//! Locking, sleeping, restarting and shutting down.

use windows::core::w;
use windows::Win32::Foundation::{HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EXIT_WINDOWS_FLAGS,
    SHTDN_REASON_FLAG_PLANNED,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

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
