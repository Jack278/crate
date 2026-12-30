//! Owned kernel handles, named events and waiting without polling.

use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, ResetEvent, SetEvent, EVENT_MODIFY_STATE, INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, QS_ALLINPUT};

use crate::text::Wide;
use crate::Result;

/// A kernel handle that closes itself.
#[derive(Debug)]
pub struct Handle(HANDLE);

impl Handle {
    /// Takes ownership: the caller must not close `raw` or use it again.
    pub(crate) fn own(raw: HANDLE) -> Self {
        Self(raw)
    }

    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: we own the handle and this is its last use.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Anything `wait` can wait for.
pub trait Waitable {
    fn handle(&self) -> &Handle;
}

/// A named, manual-reset event.
pub struct Event(Handle);

// SAFETY: kernel handles work from any thread, and `Handle` has no other state.
unsafe impl Send for Handle {}
// SAFETY: every call made through a shared handle is safe to make at once.
unsafe impl Sync for Handle {}

impl Event {
    pub(crate) fn raw(&self) -> HANDLE {
        self.0.raw()
    }

    pub fn unnamed() -> Result<Self> {
        // SAFETY: takes no pointers.
        let raw = unsafe { CreateEventW(None, true, false, None) }?;
        Ok(Self(Handle::own(raw)))
    }

    pub fn set(&self) -> Result<()> {
        // SAFETY: the handle is owned and open.
        unsafe { SetEvent(self.0.raw()) }
    }

    pub fn create(name: &str) -> Result<Self> {
        let name = Wide::new(name);
        // SAFETY: `name` is live and NUL-terminated.
        let raw = unsafe { CreateEventW(None, true, false, name.ptr()) }?;
        Ok(Self(Handle::own(raw)))
    }

    pub fn reset(&self) -> Result<()> {
        // SAFETY: the handle is owned and open.
        unsafe { ResetEvent(self.0.raw()) }
    }

    /// Signal an event another process created. False if nobody is listening.
    pub fn signal_existing(name: &str) -> bool {
        let name = Wide::new(name);
        // SAFETY: `name` is live and NUL-terminated.
        let Ok(raw) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, name.ptr()) }) else {
            return false;
        };
        let handle = Handle::own(raw);
        // SAFETY: the handle is owned and was opened with modify rights.
        unsafe { SetEvent(handle.raw()) }.is_ok()
    }
}

impl Waitable for Event {
    fn handle(&self) -> &Handle {
        &self.0
    }
}

/// Held for as long as this process is the only one of its kind.
pub struct Singleton(#[allow(dead_code)] Handle);

impl Singleton {
    /// `None` when another process already holds the name.
    pub fn acquire(name: &str) -> Result<Option<Self>> {
        let name = Wide::new(name);
        // SAFETY: `name` is live and NUL-terminated.
        let raw = unsafe { CreateMutexW(None, false, name.ptr()) }?;
        // SAFETY: reads the thread's last error, set by the call above.
        let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let handle = Handle::own(raw);
        Ok((!existed).then_some(Self(handle)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wake {
    /// The object at this index was signalled.
    Object(usize),
    /// Window messages are waiting.
    Messages,
    Timeout,
}

/// Sleep until an object is signalled, a message arrives or time runs out.
/// `None` waits for ever, so an idle process uses no CPU at all.
pub fn wait(objects: &[&dyn Waitable], timeout: Option<Duration>) -> Result<Wake> {
    let handles: Vec<HANDLE> = objects.iter().map(|o| o.handle().raw()).collect();
    let ms = timeout.map_or(INFINITE, |t| {
        t.as_millis().min(u128::from(INFINITE - 1)) as u32
    });
    // SAFETY: every handle is borrowed from an owner that outlives the call.
    let result = unsafe { MsgWaitForMultipleObjects(Some(&handles), false, ms, QS_ALLINPUT) };
    if result == WAIT_TIMEOUT {
        return Ok(Wake::Timeout);
    }
    match result.0.wrapping_sub(WAIT_OBJECT_0.0) as usize {
        i if i < handles.len() => Ok(Wake::Object(i)),
        i if i == handles.len() => Ok(Wake::Messages),
        _ => Err(windows::core::Error::from_thread()),
    }
}
