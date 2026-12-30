//! Copying and pasting text and files.

use std::mem::size_of;

use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{
    OleFlushClipboard, OleGetClipboard, OleSetClipboard, ReleaseStgMedium, CF_HDROP,
    CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
};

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

/// Files waiting to be pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    pub paths: Vec<String>,
    /// Move them instead of copying.
    pub cut: bool,
}

/// How programs say whether files were cut or copied.
fn effect_format() -> FORMATETC {
    // SAFETY: the name is a static string.
    let id = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
    FORMATETC {
        cfFormat: id as u16,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

/// Copy or cut files, so that any program can paste them. Needs
/// `Com::for_windows` on this thread.
pub fn write_files(files: &Files) -> Result<()> {
    let data = crate::files::data_object(&files.paths)?;
    let effect = if files.cut {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY | DROPEFFECT_LINK
    };
    // SAFETY: the block holds exactly one number. The data object takes it
    // over when SetData is told to release it and succeeds.
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of::<u32>())?;
        let place = GlobalLock(memory).cast::<u32>();
        if !place.is_null() {
            place.write_unaligned(effect.0);
            let _ = GlobalUnlock(memory);
        }
        let medium = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: memory },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        };
        if let Err(e) = data.SetData(&effect_format(), &medium, true) {
            let _ = GlobalFree(Some(memory));
            return Err(e);
        }
        OleSetClipboard(&data)?;
        // Keep the files there after this process ends.
        OleFlushClipboard()
    }
}

/// The files on the clipboard, if that is what it holds.
pub fn read_files() -> Option<Files> {
    // SAFETY: COM is ready on this thread. The medium is released after use
    // and read no further than its size.
    unsafe {
        let data = OleGetClipboard().ok()?;
        let paths = crate::dragdrop::read_files(&data);
        if paths.is_empty() {
            return None;
        }
        let mut cut = false;
        if let Ok(mut medium) = data.GetData(&effect_format()) {
            let memory = medium.u.hGlobal;
            let place = GlobalLock(memory).cast::<u32>();
            if !place.is_null() {
                if GlobalSize(memory) >= size_of::<u32>() {
                    cut = place.read_unaligned() & DROPEFFECT_MOVE.0 != 0;
                }
                let _ = GlobalUnlock(memory);
            }
            ReleaseStgMedium(&mut medium);
        }
        Some(Files { paths, cut })
    }
}

/// Whether there are files to paste. Cheap enough for every menu.
pub fn has_files() -> bool {
    // SAFETY: takes a plain value.
    unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_ok()
}

/// Changes whenever anything is copied.
pub fn version() -> u32 {
    // SAFETY: takes no arguments.
    unsafe { GetClipboardSequenceNumber() }
}

pub fn clear(window: &Window) {
    if let Ok(_open) = Open::new(window) {
        // SAFETY: the clipboard is open.
        let _ = unsafe { EmptyClipboard() };
    }
}
