//! Running as, installing and removing a Windows service.

use std::path::Path;
use std::sync::OnceLock;

use windows::core::PWSTR;
use windows::Win32::Foundation::{
    ERROR_CALL_NOT_IMPLEMENTED, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS, NO_ERROR,
};
use windows::Win32::System::Services::*;

use crate::sync::{wait, Event, Waitable};
use crate::text::Wide;
use crate::Result;

type Start = Box<dyn Fn() + Send + Sync>;

struct Running {
    name: String,
    start: Start,
    stop: Event,
}

static RUNNING: OnceLock<Running> = OnceLock::new();

/// Hand this process to the service manager. Calls `start`, which must return
/// quickly, and then sleeps until Windows asks the service to stop.
pub fn run(name: &str, start: impl Fn() + Send + Sync + 'static) -> Result<()> {
    let _ = RUNNING.set(Running {
        name: name.to_string(),
        start: Box::new(start),
        stop: Event::unnamed()?,
    });
    let mut name = Wide::new(name);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry and outlives the call, which
    // only returns once the service has stopped.
    unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }
}

fn status(state: SERVICE_STATUS_CURRENT_STATE) -> SERVICE_STATUS {
    SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        ..Default::default()
    }
}

unsafe extern "system" fn service_main(_: u32, _: *mut PWSTR) {
    let Some(running) = RUNNING.get() else { return };
    let name = Wide::new(&running.name);
    // SAFETY: the handler has the right signature and uses no context. The
    // status structures are live temporaries.
    unsafe {
        let Ok(handle) = RegisterServiceCtrlHandlerExW(name.ptr(), Some(on_control), None) else {
            return;
        };
        let _ = SetServiceStatus(handle, &status(SERVICE_RUNNING));
        (running.start)();
        let stop: &dyn Waitable = &running.stop;
        let _ = wait(&[stop], None);
        let _ = SetServiceStatus(handle, &status(SERVICE_STOPPED));
    }
}

unsafe extern "system" fn on_control(
    control: u32,
    _: u32,
    _: *mut core::ffi::c_void,
    _: *mut core::ffi::c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            if let Some(running) = RUNNING.get() {
                let _ = running.stop.set();
            }
            NO_ERROR.0
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
        _ => ERROR_CALL_NOT_IMPLEMENTED.0,
    }
}

struct ServiceHandle(SC_HANDLE);

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        // SAFETY: we own the handle and this is its last use.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager(access: u32) -> Result<ServiceHandle> {
    // SAFETY: null names mean this computer and the active database.
    unsafe { OpenSCManagerW(None, None, access) }.map(ServiceHandle)
}

/// Install a service that starts with Windows, and start it now. Needs
/// administrator rights. `program` must be somewhere only administrators can
/// write, because the service runs with full rights.
pub fn install(name: &str, title: &str, program: &Path) -> Result<()> {
    let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
    let (name, title) = (Wide::new(name), Wide::new(title));
    // The quotes matter: without them a path with spaces is ambiguous.
    let command = Wide::new(&format!("\"{}\" service", program.display()));
    let access = SERVICE_START | SERVICE_CHANGE_CONFIG;
    // SAFETY: all strings are live, and handles are owned by guards.
    unsafe {
        let service = match CreateServiceW(
            manager.0,
            name.ptr(),
            title.ptr(),
            access,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            command.ptr(),
            None,
            None,
            None,
            None,
            None,
        ) {
            Err(e) if e.code() == ERROR_SERVICE_EXISTS.to_hresult() => {
                OpenServiceW(manager.0, name.ptr(), access)
            }
            other => other,
        }?;
        let service = ServiceHandle(service);
        // Waiting until after sign-in keeps the scan out of the way.
        let delayed = SERVICE_DELAYED_AUTO_START_INFO {
            fDelayedAutostart: true.into(),
        };
        let _ = ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DELAYED_AUTO_START_INFO,
            Some((&raw const delayed).cast()),
        );
        StartServiceW(service.0, None)
    }
}

/// Whether a service is installed. Needs no special rights.
pub fn exists(name: &str) -> bool {
    let name = Wide::new(name);
    // SAFETY: `name` is live and the handles are owned by guards.
    manager(SC_MANAGER_CONNECT).is_ok_and(|m| unsafe {
        OpenServiceW(m.0, name.ptr(), SERVICE_QUERY_STATUS)
            .map(ServiceHandle)
            .is_ok()
    })
}

/// Stop and remove a service. A missing one counts as success.
pub fn uninstall(name: &str) -> Result<()> {
    const DELETE: u32 = 0x0001_0000;
    let manager = manager(SC_MANAGER_CONNECT)?;
    let name = Wide::new(name);
    // SAFETY: `name` is live and handles are owned by guards.
    unsafe {
        let service = match OpenServiceW(manager.0, name.ptr(), SERVICE_STOP | DELETE) {
            Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => return Ok(()),
            other => ServiceHandle(other?),
        };
        let mut status = SERVICE_STATUS::default();
        let _ = ControlService(service.0, SERVICE_CONTROL_STOP, &mut status);
        DeleteService(service.0)
    }
}
