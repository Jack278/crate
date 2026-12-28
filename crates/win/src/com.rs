//! Setting up COM, which must happen once on every thread that uses it.

use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

use crate::text::from_wide_ptr;
use crate::Result;

/// Keeps COM ready on this thread. Not Send, because COM is per thread.
pub struct Com {
    ole: bool,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl Com {
    fn made(ole: bool) -> Self {
        Self {
            ole,
            _not_send: std::marker::PhantomData,
        }
    }

    /// For threads with windows. Drag and drop needs this one.
    pub fn for_windows() -> Result<Self> {
        // SAFETY: balanced by the drop below.
        unsafe { OleInitialize(None) }?;
        Ok(Self::made(true))
    }

    /// For threads that talk to shell objects but have no windows.
    pub fn for_shell() -> Result<Self> {
        // SAFETY: balanced by the drop below.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
        Ok(Self::made(false))
    }

    /// For background threads that only wait and call.
    pub fn for_background() -> Result<Self> {
        // SAFETY: balanced by the drop below.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self::made(false))
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: matches the initialise call that made this value, on the
        // same thread.
        unsafe {
            if self.ole {
                OleUninitialize();
            } else {
                CoUninitialize();
            }
        }
    }
}

/// Copy a string that COM allocated, then free it.
pub(crate) fn take_string(raw: windows::core::PWSTR) -> String {
    // SAFETY: callers pass a string they have just been given ownership of.
    unsafe {
        let text = from_wide_ptr(raw.0);
        CoTaskMemFree(Some(raw.0.cast()));
        text
    }
}

/// A value that only its own thread can reach, for COM objects that Windows
/// promises to call on the thread that made them. The promise is checked, not
/// trusted: other threads get `None`.
pub(crate) struct ThreadBound<T> {
    owner: std::thread::ThreadId,
    value: std::mem::ManuallyDrop<T>,
}

// SAFETY: `value` is only reachable, and only dropped, on the owning thread.
unsafe impl<T> Send for ThreadBound<T> {}
// SAFETY: as above. Two threads can never both hold a reference to `value`.
unsafe impl<T> Sync for ThreadBound<T> {}

impl<T> ThreadBound<T> {
    pub fn new(value: T) -> Self {
        Self {
            owner: std::thread::current().id(),
            value: std::mem::ManuallyDrop::new(value),
        }
    }

    pub fn get(&self) -> Option<&T> {
        (std::thread::current().id() == self.owner).then(|| &*self.value)
    }
}

impl<T> Drop for ThreadBound<T> {
    fn drop(&mut self) {
        // On any other thread, leaking is the only sound choice.
        if std::thread::current().id() == self.owner {
            // SAFETY: dropped once, here, on its own thread.
            unsafe { std::mem::ManuallyDrop::drop(&mut self.value) };
        }
    }
}
