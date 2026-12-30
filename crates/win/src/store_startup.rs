//! Startup tasks of Store apps, such as the Xbox app's. Windows only has a
//! documented way for an app to ask about its own.
//!
//! UNDOCUMENTED: these are the calls that `explorer.exe` and
//! `ShellAppRuntime.exe` make at sign-in, read from build 26300. If the layout
//! ever changes, a call here could crash, so shell-core makes them in a
//! process of their own.

// The macro makes traits whose methods carry the safety rules of the call.
#![allow(clippy::missing_safety_doc)]

use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{h, interface, IUnknown, Interface, HRESULT, HSTRING};
use windows::Win32::Foundation::{ERROR_TIMEOUT, E_POINTER, E_UNEXPECTED};
use windows::Win32::System::WinRT::{RoActivateInstance, RoGetActivationFactory};

use crate::{Error, Result};

/// Windows answers from a list it keeps, so this is generous.
const PATIENCE: Duration = Duration::from_secs(10);

// The first three methods of each are those of IInspectable.

#[interface("9a3392ce-bb67-4d5d-a130-59b6ca9ee5a3")]
unsafe trait ITasks: IUnknown {
    unsafe fn iids(&self) -> HRESULT;
    unsafe fn class_name(&self) -> HRESULT;
    unsafe fn trust(&self) -> HRESULT;
    unsafe fn other(&self) -> HRESULT;
    /// The tasks that are switched on.
    unsafe fn enabled(&self, operation: *mut *mut c_void) -> HRESULT;
}

#[interface("104ba70f-4eed-4a8e-a5b5-cf4a5b86c218")]
unsafe trait IActivator: IUnknown {
    unsafe fn iids(&self) -> HRESULT;
    unsafe fn class_name(&self) -> HRESULT;
    unsafe fn trust(&self) -> HRESULT;
    unsafe fn activate(&self, task: *mut c_void, pid: *mut u32) -> HRESULT;
}

#[interface("00000036-0000-0000-c000-000000000046")]
unsafe trait IAsyncState: IUnknown {
    unsafe fn iids(&self) -> HRESULT;
    unsafe fn class_name(&self) -> HRESULT;
    unsafe fn trust(&self) -> HRESULT;
    unsafe fn id(&self, id: *mut u32) -> HRESULT;
    unsafe fn status(&self, status: *mut i32) -> HRESULT;
    unsafe fn error(&self, error: *mut HRESULT) -> HRESULT;
}

// Objects are never asked for these three by id, so the ids are made up.

#[interface("c7a7e000-0000-0000-0000-000000000001")]
unsafe trait IOperation: IUnknown {
    unsafe fn iids(&self) -> HRESULT;
    unsafe fn class_name(&self) -> HRESULT;
    unsafe fn trust(&self) -> HRESULT;
    unsafe fn set_completed(&self) -> HRESULT;
    unsafe fn completed(&self) -> HRESULT;
    unsafe fn results(&self, list: *mut *mut c_void) -> HRESULT;
}

#[interface("c7a7e000-0000-0000-0000-000000000002")]
unsafe trait IList: IUnknown {
    unsafe fn iids(&self) -> HRESULT;
    unsafe fn class_name(&self) -> HRESULT;
    unsafe fn trust(&self) -> HRESULT;
    unsafe fn at(&self, index: u32, item: *mut *mut c_void) -> HRESULT;
    unsafe fn size(&self, size: *mut u32) -> HRESULT;
}

#[interface("c7a7e000-0000-0000-0000-000000000003")]
unsafe trait ITask: IUnknown {
    unsafe fn iids(&self) -> HRESULT;
    unsafe fn class_name(&self) -> HRESULT;
    unsafe fn trust(&self) -> HRESULT;
    unsafe fn unknown_1(&self) -> HRESULT;
    unsafe fn unknown_2(&self) -> HRESULT;
    unsafe fn unknown_3(&self) -> HRESULT;
    unsafe fn unknown_4(&self) -> HRESULT;
    unsafe fn unknown_5(&self) -> HRESULT;
    unsafe fn unknown_6(&self) -> HRESULT;
    unsafe fn program(&self, path: *mut HSTRING) -> HRESULT;
}

/// Take over an object that a call has just handed out.
///
/// # Safety
/// `raw` must be null, or an owned pointer to an object laid out like `T`.
unsafe fn own<T: Interface>(raw: *mut c_void) -> Result<T> {
    if raw.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: promised by the caller.
    Ok(unsafe { T::from_raw(raw) })
}

/// A startup task that the user has left switched on.
pub struct StoreTask {
    pub program: String,
    task: ITask,
}

/// Every Store app that wants to start at sign-in and may. Needs COM.
pub fn enabled() -> Result<Vec<StoreTask>> {
    let class = h!("Windows.ApplicationModel.Internal.StartupTaskInternal");
    // SAFETY: the calls and their order are the ones Explorer uses. Every out
    // pointer is a live local, and `own` takes over what comes back.
    unsafe {
        let tasks: ITasks = RoGetActivationFactory(class)?;
        let mut raw = std::ptr::null_mut();
        tasks.enabled(&mut raw).ok()?;
        let operation: IOperation = own(raw)?;
        wait(&operation.cast()?)?;
        let mut raw = std::ptr::null_mut();
        operation.results(&mut raw).ok()?;
        let list: IList = own(raw)?;
        let mut size = 0;
        list.size(&mut size).ok()?;
        (0..size)
            .map(|i| {
                let mut raw = std::ptr::null_mut();
                list.at(i, &mut raw).ok()?;
                let task: ITask = own(raw)?;
                let mut program = HSTRING::new();
                task.program(&mut program).ok()?;
                Ok(StoreTask {
                    program: program.to_string_lossy(),
                    task,
                })
            })
            .collect()
    }
}

fn wait(operation: &IAsyncState) -> Result<()> {
    const STARTED: i32 = 0;
    const COMPLETED: i32 = 1;
    let since = Instant::now();
    loop {
        let mut status = STARTED;
        // SAFETY: `status` is a live local. IAsyncInfo is documented.
        unsafe { operation.status(&mut status) }.ok()?;
        match status {
            COMPLETED => return Ok(()),
            STARTED if since.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(10));
            }
            STARTED => return Err(Error::from_hresult(ERROR_TIMEOUT.to_hresult())),
            _ => {
                let mut error = E_UNEXPECTED;
                // SAFETY: as above.
                unsafe { operation.error(&mut error) }.ok()?;
                error.ok()?;
                return Err(E_UNEXPECTED.into());
            }
        }
    }
}

impl StoreTask {
    /// Start it the way signing in does. Returns the id of its process.
    pub fn start(&self) -> Result<u32> {
        let class = h!("Windows.ApplicationModel.Internal.StartupTaskActivator");
        let mut pid = 0;
        // SAFETY: `task` came from `enabled`, and `pid` is a live local.
        unsafe {
            let activator: IActivator = RoActivateInstance(class)?.cast()?;
            activator.activate(self.task.as_raw(), &mut pid).ok()?;
        }
        Ok(pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// cargo test -p crate-win store_startup -- --ignored --nocapture
    #[test]
    #[ignore = "depends on the build of Windows"]
    fn enabled_tasks_are_listed() {
        let _com = crate::com::Com::for_background().unwrap();
        for task in enabled().unwrap() {
            println!("{}", task.program);
            assert!(task.program.contains(".exe"));
        }
    }
}
