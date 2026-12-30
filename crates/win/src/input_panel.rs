//! The panel with emoji, symbols and the clipboard's history. It is a part of
//! Windows that runs without Explorer, but Explorer has the keys that open it.
//!
//! UNDOCUMENTED: this is the call that `explorer.exe` makes for Win+. and
//! Win+V, read from build 26300. It goes to another process, so a layout that
//! has changed gives an error here and nothing worse.

// The macro makes traits whose methods carry the safety rules of the call.
#![allow(clippy::missing_safety_doc)]

use windows::core::{interface, IUnknown, Interface, GUID, HRESULT};
use windows::Win32::System::Com::{CoCreateInstance, IServiceProvider, CLSCTX_LOCAL_SERVER};

use crate::Result;

const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);

#[interface("9516d866-ca0f-40ca-8997-efa618b50f99")]
unsafe trait IKeyboardManager: IUnknown {
    unsafe fn is_input_app(&self, id: *const u16, answer: *mut i32) -> HRESULT;
    unsafe fn on_shell_hotkey(&self, which: u32) -> HRESULT;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Emoji = 1,
    Clipboard = 3,
}

/// Show the panel at the text cursor of whatever has the focus. Needs COM, and
/// may wait for another process.
pub fn show(panel: Panel) -> Result<()> {
    // SAFETY: the calls and their order are the ones Explorer uses. All values
    // are owned locals.
    unsafe {
        let shell: IServiceProvider =
            CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)?;
        let manager: IKeyboardManager = shell.QueryService(&IKeyboardManager::IID)?;
        manager.on_shell_hotkey(panel as u32).ok()
    }
}
