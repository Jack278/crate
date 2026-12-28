//! Copying and pasting plain text.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

use crate::text::from_wide;
use crate::window::Window;
use crate::Result;

/// Closes the clipboard again, whatever happens.
struct Open;

impl Open {
    fn new(window: &Window) -> Result<Self> {
        // SAFETY: the window belongs to this thread.
        unsafe { OpenClipboard(Some(window.0)) }?;
        Ok(Self)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: matches the open above.
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn read(window: &Window) -> Option<String> {
    let _open = Open::new(window).ok()?;
    // SAFETY: the memory belongs to the clipboard and stays valid while it is
    // open. We read no further than the size Windows reports.
    unsafe {
        let memory = HGLOBAL(GetClipboardData(u32::from(CF_UNICODETEXT.0)).ok()?.0);
        let data = GlobalLock(memory).cast::<u16>();
        if data.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(data, GlobalSize(memory) / 2);
        let text = from_wide(units);
        let _ = GlobalUnlock(memory);
        Some(text)
    }
}

pub fn write(window: &Window, text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let _open = Open::new(window)?;
    // SAFETY: the block is as large as the text copied into it. Once
    // SetClipboardData succeeds, Windows owns the block; until then we do.
    unsafe {
        EmptyClipboard()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2)?;
        let data = GlobalLock(memory).cast::<u16>();
        if !data.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), data, units.len());
            let _ = GlobalUnlock(memory);
        }
        if let Err(e) = SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0))) {
            let _ = GlobalFree(Some(memory));
            return Err(e);
        }
    }
    Ok(())
}
