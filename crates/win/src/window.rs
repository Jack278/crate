//! Window classes, messages and timers behind a safe interface.
//!
//! A handler gets `&self`, not `&mut self`, because Windows can call a window
//! procedure again while it is still handling an earlier message.

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;

use crate_common::layout::Rect;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient, ValidateRect};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::Wide;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    F2,
    F5,
    Space,
    /// The key that opens a context menu.
    Menu,
    /// A to Z and 0 to 9, for shortcuts.
    Letter(char),
}

fn key(code: usize) -> Option<Key> {
    Some(match VIRTUAL_KEY(code as u16) {
        VK_RETURN => Key::Enter,
        VK_ESCAPE => Key::Escape,
        VK_TAB => Key::Tab,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_F2 => Key::F2,
        VK_F5 => Key::F5,
        VK_SPACE => Key::Space,
        VK_APPS => Key::Menu,
        // Letter and digit key codes are their ASCII capitals.
        _ => match u8::try_from(code) {
            Ok(c) if c.is_ascii_uppercase() || c.is_ascii_digit() => Key::Letter(char::from(c)),
            _ => return None,
        },
    })
}

#[derive(Debug)]
#[rustfmt::skip]
pub enum Message<'a> {
    Paint,
    MouseMove { x: i32, y: i32 },
    MouseLeave,
    LeftDown { x: i32, y: i32 },
    LeftUp { x: i32, y: i32 },
    DoubleClick { x: i32, y: i32 },
    RightUp { x: i32, y: i32 },
    MiddleUp { x: i32, y: i32 },
    /// Positive is up. One notch is 120.
    Wheel { delta: i32, x: i32, y: i32 },
    /// Another window took the mouse during a drag. Abandon the drag.
    CaptureLost,
    KeyDown { key: Key, ctrl: bool, shift: bool },
    Char(char),
    /// The window became, or stopped being, the active one.
    Active(bool),
    Timer(usize),
    Hotkey(i32),
    /// Raw bytes from another process. Treat them as untrusted.
    CopyData { kind: usize, bytes: &'a [u8] },
    /// Sent by a `Poster`, usually from another thread.
    Posted(usize),
    DisplayChange,
    SettingChange,
    DpiChange,
    /// The user closed the window. Answer it to keep the window.
    Close,
    /// Everything else, including registered messages.
    Other { id: u32, wparam: usize, lparam: isize },
}

pub trait Handler {
    /// Return `Some` to answer the message, `None` for default handling.
    fn message(&self, window: &Window, message: Message<'_>) -> Option<isize>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Never shown. Receives broadcasts, unlike a message-only window.
    Hidden,
    /// Always on top, never takes focus, absent from Alt+Tab. Shown at once.
    Bar,
    /// Always on top and takes focus. Starts hidden.
    Panel,
    /// Always on top and never takes focus. Starts hidden.
    Toast,
    /// Below every other window. Shown at once.
    Desktop,
    /// An ordinary window with a title bar and a taskbar button. Starts hidden.
    App,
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

/// Wakes a window from any thread.
#[derive(Debug, Clone, Copy)]
pub struct Poster(isize);

const WM_POSTED: u32 = WM_APP + 1;

impl Poster {
    /// The window receives `Message::Posted(value)`.
    pub fn post(&self, value: usize) {
        // SAFETY: posting is allowed from any thread and carries no pointers.
        // A stale handle makes it fail, nothing worse.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.0 as *mut _)),
                WM_POSTED,
                WPARAM(value),
                LPARAM(0),
            )
        };
    }
}

/// What GWLP_USERDATA points at, from WM_NCCREATE to WM_NCDESTROY.
struct State {
    handler: Rc<dyn Handler>,
    tracking_mouse: Cell<bool>,
    /// The first half of a character that arrives as two WM_CHAR messages.
    surrogate: Cell<u16>,
    /// Never let this window come above another, even when it has the focus.
    bottom: bool,
}

fn held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: takes a plain value.
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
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
        // Direct2D paints everything. Erasing first would only flicker.
        WM_ERASEBKGND => return LRESULT(1),
        WM_WINDOWPOSCHANGING if state.bottom => {
            // SAFETY: Windows passes a WINDOWPOS that we may change until we
            // return.
            unsafe {
                let place = &mut *(l.0 as *mut WINDOWPOS);
                place.hwndInsertAfter = HWND_BOTTOM;
                place.flags &= !SWP_NOZORDER;
            }
            return LRESULT(0);
        }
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
        WM_LBUTTONDOWN => Message::LeftDown { x, y },
        WM_LBUTTONUP => Message::LeftUp { x, y },
        WM_LBUTTONDBLCLK => Message::DoubleClick { x, y },
        WM_RBUTTONUP => Message::RightUp { x, y },
        WM_MBUTTONUP => Message::MiddleUp { x, y },
        WM_MOUSEWHEEL => {
            // Unlike every other mouse message, this one has screen positions.
            let (x, y) = Window(hwnd).to_client(x, y);
            Message::Wheel {
                delta: i32::from((w.0 >> 16) as u16 as i16),
                x,
                y,
            }
        }
        WM_CAPTURECHANGED => Message::CaptureLost,
        WM_KEYDOWN | WM_SYSKEYDOWN => match key(w.0) {
            Some(key) => Message::KeyDown {
                key,
                ctrl: held(VK_CONTROL),
                shift: held(VK_SHIFT),
            },
            None => Message::Other {
                id,
                wparam: w.0,
                lparam: l.0,
            },
        },
        WM_CHAR => {
            let unit = w.0 as u16;
            if (0xD800..0xDC00).contains(&unit) {
                state.surrogate.set(unit);
                return LRESULT(0);
            }
            let first = state.surrogate.take();
            let units = [first, unit];
            let units = if first == 0 { &units[1..] } else { &units[..] };
            match char::decode_utf16(units.iter().copied()).next() {
                Some(Ok(c)) if !c.is_control() => Message::Char(c),
                _ => return LRESULT(0),
            }
        }
        WM_ACTIVATE => Message::Active(w.0 as u16 != 0),
        WM_POSTED => Message::Posted(w.0),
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
        WM_CLOSE => Message::Close,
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
/// `composited` windows are drawn by DirectComposition and by nothing else.
pub fn create(
    class: &str,
    kind: Kind,
    area: Rect,
    composited: bool,
    handler: Rc<dyn Handler>,
) -> Result<OwnedWindow> {
    let class = Wide::new(class);
    // SAFETY: a null name returns this module, which is never unloaded.
    let instance: windows::Win32::Foundation::HINSTANCE = unsafe { GetModuleHandleW(None) }?.into();
    let definition = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(procedure),
        hInstance: instance,
        // SAFETY: loads a shared system cursor that needs no cleanup.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
        // The program's own icon, from its resources. Crate's build scripts
        // give it the number 1.
        // SAFETY: a number in place of a name, as MAKEINTRESOURCE does.
        hIcon: unsafe { LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1))) }
            .unwrap_or_default(),
        lpszClassName: class.ptr(),
        ..Default::default()
    };
    // SAFETY: `definition` and the name it points at are live. If the class is
    // already registered this fails harmlessly; a real failure shows up below.
    unsafe { RegisterClassExW(&definition) };

    let mut ex_style = match kind {
        Kind::Hidden => WS_EX_TOOLWINDOW,
        Kind::Bar | Kind::Toast => WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        Kind::Panel => WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        Kind::Desktop => WS_EX_TOOLWINDOW,
        Kind::App => WS_EX_APPWINDOW,
    };
    let style = match kind {
        Kind::App => WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        _ => WS_POPUP,
    };
    if composited && kind != Kind::Hidden {
        ex_style |= WS_EX_NOREDIRECTIONBITMAP;
    }
    let state = Rc::into_raw(Rc::new(State {
        handler,
        tracking_mouse: Cell::new(false),
        surrogate: Cell::new(0),
        bottom: kind == Kind::Desktop,
    }));
    // SAFETY: `state` is handed to the window procedure, which releases it at
    // WM_NCDESTROY. If creation fails before WM_NCCREATE it leaks, which is
    // safe and only happens when the process is about to give up anyway.
    let hwnd = unsafe {
        CreateWindowExW(
            ex_style,
            class.ptr(),
            PCWSTR::null(),
            style,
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
    // SAFETY: we own this window, and the corner preference is a live local.
    unsafe {
        match kind {
            Kind::Bar => {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            Kind::Desktop => {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
                let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
            }
            Kind::Panel | Kind::Toast => {
                // Fails on Windows 10, where square corners are normal.
                let round = DWMWCP_ROUND;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    (&raw const round).cast(),
                    size_of_val(&round) as u32,
                );
            }
            Kind::Hidden | Kind::App => {}
        }
    }
    Ok(window)
}

impl Window {
    pub fn poster(&self) -> Poster {
        Poster(self.0 .0 as isize)
    }

    pub(crate) fn is_composited(&self) -> bool {
        // SAFETY: takes plain values.
        let style = unsafe { GetWindowLongPtrW(self.0, GWL_EXSTYLE) } as u32;
        WINDOW_EX_STYLE(style).contains(WS_EX_NOREDIRECTIONBITMAP)
    }

    /// The window's position on the screen.
    pub fn area(&self) -> Rect {
        let mut r = RECT::default();
        // SAFETY: `r` is a live local.
        let _ = unsafe { GetWindowRect(self.0, &mut r) };
        Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }

    pub fn to_screen(&self, x: i32, y: i32) -> (i32, i32) {
        let mut p = POINT { x, y };
        // SAFETY: `p` is a live local.
        let _ = unsafe { ClientToScreen(self.0, &mut p) };
        (p.x, p.y)
    }

    pub fn rect_to_screen(&self, area: Rect) -> Rect {
        let (left, top) = self.to_screen(area.left, area.top);
        Rect {
            left,
            top,
            right: left + area.width(),
            bottom: top + area.height(),
        }
    }

    pub fn to_client(&self, x: i32, y: i32) -> (i32, i32) {
        let mut p = POINT { x, y };
        // SAFETY: `p` is a live local.
        let _ = unsafe { ScreenToClient(self.0, &mut p) };
        (p.x, p.y)
    }

    pub fn set_title(&self, title: &str) {
        let title = Wide::new(title);
        // SAFETY: `title` is live and NUL-terminated.
        let _ = unsafe { SetWindowTextW(self.0, title.ptr()) };
    }

    /// Match the title bar to the colours inside the window.
    pub fn dark_title_bar(&self, dark: bool) {
        let dark = BOOL::from(dark);
        // SAFETY: the pointer and size describe a live local.
        let _ = unsafe {
            DwmSetWindowAttribute(
                self.0,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                size_of_val(&dark) as u32,
            )
        };
    }

    pub fn dpi(&self) -> u32 {
        // SAFETY: takes a plain value.
        match unsafe { GetDpiForWindow(self.0) } {
            0 => 96,
            dpi => dpi,
        }
    }

    /// Show an ordinary window in the middle of `area`, with this much room
    /// inside its frame.
    pub fn open_centred(&self, (width, height): (i32, i32), area: Rect) {
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: `frame` is a live local and the rest are plain values.
        unsafe {
            let style = WINDOW_STYLE(GetWindowLongPtrW(self.0, GWL_STYLE) as u32);
            let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(self.0, GWL_EXSTYLE) as u32);
            let _ = AdjustWindowRectExForDpi(&mut frame, style, false, ex, self.dpi());
            let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
            let left = area.left + (area.width() - w) / 2;
            let top = (area.top + (area.height() - h) / 2).max(area.top);
            let _ = SetWindowPos(self.0, None, left, top, w, h, SWP_NOZORDER | SWP_SHOWWINDOW);
        }
        self.redraw();
    }

    /// Move a window without showing it.
    pub fn set_area(&self, area: Rect) {
        // SAFETY: takes plain values.
        let _ = unsafe {
            SetWindowPos(
                self.0,
                None,
                area.left,
                area.top,
                area.width(),
                area.height(),
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        };
    }

    pub fn is_visible(&self) -> bool {
        // SAFETY: takes a plain value.
        unsafe { IsWindowVisible(self.0) }.as_bool()
    }

    /// Move and show without taking the focus.
    pub fn show_at(&self, area: Rect) {
        // SAFETY: takes plain values.
        let _ = unsafe {
            SetWindowPos(
                self.0,
                Some(HWND_TOPMOST),
                area.left,
                area.top,
                area.width(),
                area.height(),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        self.redraw();
    }

    /// Take the keyboard focus.
    ///
    /// Windows only lets a process do this if it received the last input, and
    /// a low-level keyboard hook does not count. Sending one unused key press
    /// first makes us eligible. PowerToys Run relies on the same thing.
    pub fn focus(&self) {
        // SAFETY: takes plain values.
        unsafe {
            if !SetForegroundWindow(self.0).as_bool() {
                crate::keyboard::send_unused_key();
                let _ = SetForegroundWindow(self.0);
            }
            let _ = SetFocus(Some(self.0));
        }
    }

    pub fn hide(&self) {
        // SAFETY: takes plain values.
        let _ = unsafe { ShowWindow(self.0, SW_HIDE) };
    }

    /// Stay above other windows, or step behind a full-screen one.
    pub fn set_topmost(&self, topmost: bool) {
        let after = if topmost { HWND_TOPMOST } else { HWND_BOTTOM };
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        // SAFETY: takes plain values.
        let _ = unsafe { SetWindowPos(self.0, Some(after), 0, 0, 0, 0, flags) };
    }

    /// Whether the window really is above all ordinary ones. On Windows 11 it
    /// can end up below some of them and still be marked as topmost, so this
    /// looks at the order itself.
    pub fn is_topmost(&self) -> bool {
        // SAFETY: takes plain values. Stale handles give zero or an error.
        let marked = |hwnd| unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            WINDOW_EX_STYLE(style).contains(WS_EX_TOPMOST)
        };
        // SAFETY: as above.
        let above = |hwnd: &HWND| unsafe { GetWindow(*hwnd, GW_HWNDPREV) }.ok();
        // SAFETY: as above.
        let visible = |hwnd| unsafe { IsWindowVisible(hwnd) }.as_bool();
        // The limit is for the rare case that the order changes meanwhile.
        let mut higher = std::iter::successors(above(&self.0), above).take(2000);
        marked(self.0) && !higher.any(|hwnd| visible(hwnd) && !marked(hwnd))
    }

    /// Keep receiving mouse messages while a button is held, wherever it goes.
    pub fn capture_mouse(&self) {
        // SAFETY: takes a plain value.
        unsafe { SetCapture(self.0) };
    }

    pub fn release_mouse(&self) {
        // SAFETY: takes no arguments.
        let _ = unsafe { ReleaseCapture() };
    }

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
        self.hotkey(id, MOD_CONTROL | MOD_ALT | MOD_SHIFT, key)
    }

    /// Claim Win+`key`. Fails while Explorer owns it.
    pub fn register_win_hotkey(&self, id: i32, key: char) -> Result<()> {
        self.hotkey(id, MOD_WIN, key)
    }

    /// Claim Alt+Space, as PowerToys Run does.
    pub fn register_alt_space(&self, id: i32) -> Result<()> {
        self.hotkey(id, MOD_ALT, ' ')
    }

    fn hotkey(&self, id: i32, modifiers: HOT_KEY_MODIFIERS, key: char) -> Result<()> {
        let key = u32::from(key.to_ascii_uppercase());
        // SAFETY: takes plain values; the hotkey goes when the window does.
        unsafe { RegisterHotKey(Some(self.0), id, modifiers | MOD_NOREPEAT, key) }
    }

    /// Show a menu at the mouse and return what was chosen. `None` entries
    /// become separators.
    pub fn choose<T>(&self, mut rows: Vec<Option<(String, T)>>) -> Option<T> {
        let labels: Vec<Option<&str>> = rows
            .iter()
            .map(|row| row.as_ref().map(|(text, _)| text.as_str()))
            .collect();
        let chosen = self.popup_menu(&labels)?;
        Some(rows.swap_remove(chosen)?.1)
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
                    // A lone "&" would otherwise underline the next letter.
                    Some(text) => {
                        let text = Wide::new(&text.replace('&', "&&"));
                        AppendMenuW(menu, MF_STRING, i + 1, text.ptr())
                    }
                    None => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                };
            }
            let (x, y) = cursor();
            // Without this the menu stays open when the user clicks elsewhere.
            let _ = SetForegroundWindow(self.0);
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN;
            let chosen = TrackPopupMenu(menu, flags, x, y, None, self.0, None).0;
            let _ = DestroyMenu(menu);
            usize::try_from(chosen).ok()?.checked_sub(1)
        }
    }
}

/// Bring forward a window that another Crate process has open.
pub fn show_existing(class: &str) -> bool {
    let class = Wide::new(class);
    // SAFETY: `class` is live and NUL-terminated; the rest are plain values.
    unsafe {
        let Ok(hwnd) = FindWindowW(class.ptr(), PCWSTR::null()) else {
            return false;
        };
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd).as_bool()
    }
}

/// Draw this process's menus dark or light.
///
/// UNDOCUMENTED: Windows has dark menus but no public way to ask for them.
/// These two functions have had the same numbers in uxtheme.dll since Windows
/// 10 1903, and many programs use them. If they go, menus are simply light.
pub fn dark_menus(dark: bool) {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const FLUSH_MENU_THEMES: usize = 136;
    const FORCE_DARK: i32 = 2;
    const FORCE_LIGHT: i32 = 3;
    let name = Wide::new("uxtheme.dll");
    // SAFETY: the library is part of Windows, loaded from its own folder and
    // never unloaded. A number in place of a name is how GetProcAddress takes
    // ordinals. The signatures are the ones other programs use.
    unsafe {
        let Ok(library) = LoadLibraryExW(name.ptr(), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return;
        };
        let find =
            |number: usize| GetProcAddress(library, windows::core::PCSTR(number as *const u8));
        if let (Some(set), Some(flush)) = (find(SET_PREFERRED_APP_MODE), find(FLUSH_MENU_THEMES)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            set(if dark { FORCE_DARK } else { FORCE_LIGHT });
            flush();
        }
    }
}

/// Where the mouse is on the screen.
pub fn cursor() -> (i32, i32) {
    let mut at = POINT::default();
    // SAFETY: `at` is a live local.
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

pub fn ctrl_held() -> bool {
    held(VK_CONTROL)
}

pub fn shift_held() -> bool {
    held(VK_SHIFT)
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
