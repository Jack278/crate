//! Window classes, messages and timers behind a safe interface.
//!
//! A handler gets `&self`, not `&mut self`, because Windows can call a window
//! procedure again while it is still handling an earlier message.

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;

use crate_common::layout::Rect;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, TrackMouseEvent, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::Wide;
use crate::{Error, Result};

#[derive(Debug)]
pub enum Message<'a> {
    Paint,
    MouseMove {
        x: i32,
        y: i32,
    },
    MouseLeave,
    LeftUp {
        x: i32,
        y: i32,
    },
    RightUp {
        x: i32,
        y: i32,
    },
    Timer(usize),
    Hotkey(i32),
    /// Raw bytes from another process. Treat them as untrusted.
    CopyData {
        kind: usize,
        bytes: &'a [u8],
    },
    DisplayChange,
    SettingChange,
    DpiChange,
    /// Everything else, including registered messages.
    Other {
        id: u32,
        wparam: usize,
        lparam: isize,
    },
}

pub trait Handler {
    /// Return `Some` to answer the message, `None` for default handling.
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Never shown. Receives broadcasts, unlike a message-only window.
    Hidden,
    /// Always on top, never takes focus, absent from Alt+Tab.
    Bar,
}

/// A window handle that does not own the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window(pub(crate) HWND);

/// Destroys its window when dropped.
pub struct OwnedWindow(Window);

impl std::ops::Deref for OwnedWindow {
    type Target = Window;
    fn deref(&self) -> &Window {
        &self.0
    }
}

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        // SAFETY: created by this thread, which is also dropping it, because
        // the type is not Send (HWND holds a raw pointer).
        let _ = unsafe { DestroyWindow(self.0 .0) };
    }
}

/// What GWLP_USERDATA points at, from WM_NCCREATE to WM_NCDESTROY.
struct State {
    handler: Rc<dyn Handler>,
    tracking_mouse: Cell<bool>,
}

fn point(l: LPARAM) -> (i32, i32) {
    (
        i32::from(l.0 as u16 as i16),
        i32::from((l.0 >> 16) as u16 as i16),
    )
}

unsafe extern "system" fn procedure(hwnd: HWND, id: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: `lpCreateParams` is the `Rc<State>` pointer passed by `create`.
    // It is stored once and released once, at WM_NCDESTROY, after which
    // GWLP_USERDATA is null. A clone keeps the state alive for the whole call
    // even if the handler destroys its own window.
    let state = unsafe {
        if id == WM_NCCREATE {
            let create = &*(l.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        if raw.is_null() {
            return DefWindowProcW(hwnd, id, w, l);
        }
        if id == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Rc::from_raw(raw));
            return DefWindowProcW(hwnd, id, w, l);
        }
        Rc::increment_strong_count(raw);
        Rc::from_raw(raw)
    };

    let (x, y) = point(l);
    let message = match id {
        WM_PAINT => Message::Paint,
        WM_MOUSEMOVE => {
            if !state.tracking_mouse.replace(true) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: `track` is a live, fully initialised local.
                let _ = unsafe { TrackMouseEvent(&mut track) };
            }
            Message::MouseMove { x, y }
        }
        WM_MOUSELEAVE => {
            state.tracking_mouse.set(false);
            Message::MouseLeave
        }
        WM_LBUTTONUP => Message::LeftUp { x, y },
        WM_RBUTTONUP => Message::RightUp { x, y },
        WM_TIMER => Message::Timer(w.0),
        WM_HOTKEY => Message::Hotkey(w.0 as i32),
        WM_COPYDATA => {
            // SAFETY: for WM_COPYDATA the system passes a COPYDATASTRUCT whose
            // buffer it has already copied into this process. Both are valid
            // until this call returns, and `Message` cannot outlive it.
            unsafe {
                let data = &*(l.0 as *const COPYDATASTRUCT);
                let bytes = if data.lpData.is_null() {
                    &[]
                } else {
                    std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize)
                };
                Message::CopyData {
                    kind: data.dwData,
                    bytes,
                }
            }
        }
        WM_DISPLAYCHANGE => Message::DisplayChange,
        WM_SETTINGCHANGE => Message::SettingChange,
        WM_DPICHANGED => Message::DpiChange,
        _ => Message::Other {
            id,
            wparam: w.0,
            lparam: l.0,
        },
    };
    let painting = matches!(message, Message::Paint);
    match state.handler.message(&Window(hwnd), message) {
        Some(answer) => {
            if painting {
                // SAFETY: `hwnd` is the window being painted. Direct2D does not
                // validate it, and WM_PAINT would repeat for ever otherwise.
                let _ = unsafe { ValidateRect(Some(hwnd), None) };
            }
            LRESULT(answer)
        }
        // SAFETY: passes the original arguments straight through.
        None => unsafe { DefWindowProcW(hwnd, id, w, l) },
    }
}

/// Create a window of the named class. The class is registered on first use.
pub fn create(
    class: &str,
    kind: Kind,
    area: Rect,
    handler: Rc<dyn Handler>,
) -> Result<OwnedWindow> {
    let class = Wide::new(class);
    // SAFETY: a null name returns this module, which is never unloaded.
    let instance = unsafe { GetModuleHandleW(None) }?.into();
    let definition = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        // SAFETY: loads a shared system cursor that needs no cleanup.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
        lpszClassName: class.ptr(),
        ..Default::default()
    };
    // SAFETY: `definition` and the name it points at are live. If the class is
    // already registered this fails harmlessly; a real failure shows up below.
    unsafe { RegisterClassExW(&definition) };

    let ex_style = match kind {
        Kind::Hidden => WS_EX_TOOLWINDOW,
        Kind::Bar => WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
    };
    let state = Rc::into_raw(Rc::new(State {
        handler,
        tracking_mouse: Cell::new(false),
    }));
    // SAFETY: `state` is handed to the window procedure, which releases it at
    // WM_NCDESTROY. If creation fails before WM_NCCREATE it leaks, which is
    // safe and only happens when the process is about to give up anyway.
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class.ptr(),
            PCWSTR::null(),
            WS_POPUP,
            area.left,
            area.top,
            area.width(),
            area.height(),
            None,
            None,
            Some(instance),
            Some(state.cast()),
        )
    }?;
    let window = OwnedWindow(Window(hwnd));
    if kind == Kind::Bar {
        // SAFETY: we own this window.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
    }
    Ok(window)
}

impl Window {
    pub fn redraw(&self) {
        // SAFETY: a stale handle makes the call fail, nothing worse.
        let _ = unsafe { InvalidateRect(Some(self.0), None, false) };
    }

    pub fn client_size(&self) -> (i32, i32) {
        let mut r = RECT::default();
        // SAFETY: `r` is a live local.
        let _ = unsafe { GetClientRect(self.0, &mut r) };
        (r.right, r.bottom)
    }

    /// Fire `Message::Timer(id)` once `ms` has passed. Call `stop_timer` when
    /// it arrives, or it repeats. `slack_ms` lets Windows batch wake-ups.
    pub fn start_timer(&self, id: usize, ms: u32, slack_ms: u32) {
        // SAFETY: no callback is passed, so the timer only posts messages.
        unsafe { SetCoalescableTimer(Some(self.0), id, ms, None, slack_ms) };
    }

    pub fn stop_timer(&self, id: usize) {
        // SAFETY: takes plain values.
        let _ = unsafe { KillTimer(Some(self.0), id) };
    }

    /// Claim Ctrl+Alt+Shift+`key` for the whole session.
    pub fn register_recovery_hotkey(&self, id: i32, key: char) -> Result<()> {
        let modifiers: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
        let key = u32::from(key.to_ascii_uppercase());
        // SAFETY: takes plain values; the hotkey goes when the window does.
        unsafe { RegisterHotKey(Some(self.0), id, modifiers, key) }
    }

    /// Show a menu at the mouse and return the chosen item's index.
    /// `None` entries become separators.
    pub fn popup_menu(&self, items: &[Option<&str>]) -> Option<usize> {
        // SAFETY: the menu is owned here and destroyed before returning. Item
        // text is copied by AppendMenuW, so it only has to live for the call.
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            for (i, item) in items.iter().enumerate() {
                let _ = match item {
                    Some(text) => AppendMenuW(menu, MF_STRING, i + 1, Wide::new(text).ptr()),
                    None => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                };
            }
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            // Without this the menu stays open when the user clicks elsewhere.
            let _ = SetForegroundWindow(self.0);
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN | TPM_LEFTALIGN;
            let chosen = TrackPopupMenu(menu, flags, at.x, at.y, None, self.0, None).0;
            let _ = DestroyMenu(menu);
            usize::try_from(chosen).ok()?.checked_sub(1)
        }
    }
}

/// The id Windows gives a named message in this session.
pub fn registered_message(name: &str) -> u32 {
    let name = Wide::new(name);
    // SAFETY: `name` is live and NUL-terminated.
    unsafe { RegisterWindowMessageW(name.ptr()) }
}

/// Post a registered message to every top-level window.
pub fn broadcast(id: u32) {
    // SAFETY: posting carries no pointers, so nothing can dangle.
    let _ = unsafe { PostMessageW(Some(HWND_BROADCAST), id, WPARAM(0), LPARAM(0)) };
}

/// Run until `quit` is called.
pub fn run() -> Result<()> {
    let mut m = MSG::default();
    loop {
        // SAFETY: `m` is a live local.
        match unsafe { GetMessageW(&mut m, None, 0, 0) }.0 {
            0 => return Ok(()),
            -1 => return Err(Error::from_thread()),
            _ => dispatch(&m),
        }
    }
}

/// Handle everything already queued. False once `quit` has been called.
pub fn pump() -> bool {
    let mut m = MSG::default();
    // SAFETY: `m` is a live local.
    while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
        if m.message == WM_QUIT {
            return false;
        }
        dispatch(&m);
    }
    true
}

fn dispatch(m: &MSG) {
    // SAFETY: `m` was just filled in by GetMessageW or PeekMessageW.
    unsafe {
        let _ = TranslateMessage(m);
        DispatchMessageW(m);
    }
}

pub fn quit() {
    // SAFETY: takes a plain value.
    unsafe { PostQuitMessage(0) };
}
