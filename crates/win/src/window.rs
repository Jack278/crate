//! Window classes, messages and timers behind a safe interface.
//!
//! A handler gets `&self`, not `&mut self`, because Windows can call a window
//! procedure again while it is still handling an earlier message.

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;

use crate_common::layout::{scale, Rect};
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
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi,
};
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
    F3,
    F5,
    F6,
    F11,
    F4,
    Plus,
    Minus,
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
        VK_F3 => Key::F3,
        VK_F5 => Key::F5,
        VK_F6 => Key::F6,
        VK_F11 => Key::F11,
        VK_F4 => Key::F4,
        VK_OEM_PLUS | VK_ADD => Key::Plus,
        VK_OEM_MINUS | VK_SUBTRACT => Key::Minus,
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
    /// The extra buttons on the side of a mouse: back, or forward.
    SideUp { back: bool },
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
    /// Which part of a `Kind::Frame` window is here? Answer with a `Zone`.
    Zone { x: i32, y: i32 },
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
    /// Like `App`, but it can be resized and draws its own title bar. It says
    /// where that is by answering `Message::Zone`. Starts hidden.
    Frame,
}

/// What a point in a `Kind::Frame` window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(isize)]
pub enum Zone {
    Client = HTCLIENT as isize,
    /// Moves the window, like a title bar.
    Caption = HTCAPTION as isize,
    /// The maximise button. Windows shows its snap layouts over it.
    Maximise = HTMAXBUTTON as isize,
}

/// The shape of the mouse pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pointer {
    #[default]
    Arrow,
    Text,
    /// For dragging a vertical edge.
    Resize,
}

// Clippy misfires on this for the GNU target, although it is const already.
#[allow(clippy::missing_const_for_thread_local)]
mod pointer {
    use super::*;
    thread_local! {
        pub static POINTER: Cell<Pointer> = const { Cell::new(Pointer::Arrow) };
    }
}

/// Change the pointer for this thread's windows, until the next call.
pub fn set_pointer(shape: Pointer) {
    pointer::POINTER.set(shape);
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
    kind: Kind,
}

/// The smallest size of a `Kind::Frame` window, at 96 DPI.
const FRAME_LEAST: (i32, i32) = (520, 340);

/// Messages that only windows with their own title bar treat specially.
/// `None` means the message is not one of them.
///
/// # Safety
/// The arguments must be the ones Windows passed to the window procedure.
unsafe fn frame_message(
    state: &State,
    hwnd: HWND,
    id: u32,
    w: WPARAM,
    l: LPARAM,
) -> Option<LRESULT> {
    let window = Window(hwnd);
    let on_maximise = w.0 == HTMAXBUTTON as usize;
    let here = || {
        let (x, y) = point(l);
        window.to_client(x, y)
    };
    match id {
        WM_NCCALCSIZE if w.0 != 0 => {
            // Keep the thin borders at the sides, which Windows needs for
            // resizing, and give the height of the title bar to us.
            // SAFETY: for this message `l` points at the parameters, which we
            // may change until we return.
            unsafe {
                let sizes = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                let top = sizes.rgrc[0].top;
                let result = DefWindowProcW(hwnd, id, w, l);
                // A maximised window hangs over the edges of the screen.
                let over = if IsZoomed(hwnd).as_bool() {
                    window.border()
                } else {
                    0
                };
                sizes.rgrc[0].top = top + over;
                Some(result)
            }
        }
        WM_NCHITTEST => {
            // SAFETY: passes the original arguments straight through.
            let usual = unsafe { DefWindowProcW(hwnd, id, w, l) };
            if usual.0 != HTCLIENT as isize {
                return Some(usual);
            }
            let (x, y) = here();
            if y < window.border() / 2 && !window.is_maximised() {
                return Some(LRESULT(HTTOP as isize));
            }
            let zone = state.handler.message(&window, Message::Zone { x, y });
            Some(LRESULT(zone.unwrap_or(HTCLIENT as isize)))
        }
        // The maximise button is not part of the client area, so that Windows
        // can show snap layouts. To the handler it is a button like any other.
        WM_NCMOUSEMOVE if on_maximise => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE | TME_NONCLIENT,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: `track` is a live, fully initialised local.
            let _ = unsafe { TrackMouseEvent(&mut track) };
            let (x, y) = here();
            state.handler.message(&window, Message::MouseMove { x, y });
            None
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
            state.handler.message(&window, Message::MouseLeave);
            None
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_maximise => {
            let (x, y) = here();
            state.handler.message(&window, Message::LeftDown { x, y });
            Some(LRESULT(0))
        }
        WM_NCLBUTTONUP if on_maximise => {
            let (x, y) = here();
            state.handler.message(&window, Message::LeftUp { x, y });
            Some(LRESULT(0))
        }
        WM_GETMINMAXINFO => {
            // SAFETY: for this message `l` points at a structure to fill in.
            unsafe {
                let limits = &mut *(l.0 as *mut MINMAXINFO);
                let dpi = window.dpi();
                limits.ptMinTrackSize.x = scale(FRAME_LEAST.0, dpi);
                limits.ptMinTrackSize.y = scale(FRAME_LEAST.1, dpi);
            }
            Some(LRESULT(0))
        }
        WM_DPICHANGED => {
            // SAFETY: for this message `l` points at the size Windows suggests.
            let r = unsafe { *(l.0 as *const RECT) };
            window.set_area(Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            });
            None
        }
        _ => None,
    }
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
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as _);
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

    if state.kind == Kind::Frame {
        // SAFETY: these are the arguments of this call.
        if let Some(answer) = unsafe { frame_message(&state, hwnd, id, w, l) } {
            return answer;
        }
    }
    let (x, y) = point(l);
    let message = match id {
        WM_PAINT => Message::Paint,
        // Direct2D paints everything. Erasing first would only flicker.
        WM_ERASEBKGND => return LRESULT(1),
        WM_WINDOWPOSCHANGING if state.kind == Kind::Desktop => {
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
        // Without this a click would still activate the window whenever this
        // program has the focus already, in spite of WS_EX_NOACTIVATE. A menu
        // would then take the focus from the window it belongs to.
        WM_MOUSEACTIVATE if matches!(state.kind, Kind::Bar | Kind::Toast) => {
            return LRESULT(MA_NOACTIVATE as isize);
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
        WM_XBUTTONUP => Message::SideUp {
            back: (w.0 >> 16) as u16 == XBUTTON1,
        },
        WM_SETCURSOR
            if (l.0 as u16) == HTCLIENT as u16 && pointer::POINTER.get() != Pointer::Arrow =>
        {
            let shape = match pointer::POINTER.get() {
                Pointer::Text => IDC_IBEAM,
                _ => IDC_SIZEWE,
            };
            // SAFETY: loads a shared system cursor that needs no cleanup.
            unsafe {
                if let Ok(cursor) = LoadCursorW(None, shape) {
                    SetCursor(Some(cursor));
                }
            }
            return LRESULT(1);
        }
        // Alt+Enter is a shortcut of ours. Windows would only beep.
        WM_SYSCHAR if w.0 == 13 => return LRESULT(0),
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
        Kind::App | Kind::Frame => WS_EX_APPWINDOW,
    };
    let style = match kind {
        Kind::App => WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        Kind::Frame => WS_OVERLAPPEDWINDOW,
        _ => WS_POPUP,
    };
    if composited && kind != Kind::Hidden {
        ex_style |= WS_EX_NOREDIRECTIONBITMAP;
    }
    let state = Rc::into_raw(Rc::new(State {
        handler,
        tracking_mouse: Cell::new(false),
        surrogate: Cell::new(0),
        kind,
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
            Kind::Frame => {
                // Ask for the client area again, now that we answer for it.
                let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
                let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, flags | SWP_NOACTIVATE);
            }
            Kind::Hidden | Kind::App => {}
        }
    }
    Ok(window)
}

impl Window {
    /// Stands for no window at all. Every call on it does nothing.
    pub fn none() -> Window {
        Window(HWND::default())
    }

    /// Stay above another window, and close along with it.
    pub fn set_owner(&self, owner: &Window) {
        // SAFETY: takes plain values. For a window that is not a child this
        // sets the owner, whatever the constant is called.
        unsafe { SetWindowLongPtrW(self.0, GWLP_HWNDPARENT, owner.0 .0 as _) };
    }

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

    /// How thick the part of the frame is that resizes the window.
    fn border(&self) -> i32 {
        let dpi = self.dpi();
        // SAFETY: takes plain values.
        unsafe {
            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
        }
    }

    pub fn is_maximised(&self) -> bool {
        // SAFETY: takes a plain value.
        unsafe { IsZoomed(self.0) }.as_bool()
    }

    /// Show an ordinary window where it is.
    pub fn show(&self, maximised: bool) {
        let how = if maximised {
            SW_SHOWMAXIMIZED
        } else {
            SW_SHOWNORMAL
        };
        // SAFETY: takes plain values.
        let _ = unsafe { ShowWindow(self.0, how) };
    }

    pub fn toggle_maximised(&self) {
        let how = if self.is_maximised() {
            SW_RESTORE
        } else {
            SW_MAXIMIZE
        };
        // SAFETY: takes plain values.
        let _ = unsafe { ShowWindow(self.0, how) };
    }

    pub fn minimise(&self) {
        // SAFETY: takes plain values.
        let _ = unsafe { ShowWindow(self.0, SW_MINIMIZE) };
    }

    /// Bring the window back if it is minimised, then to the front.
    pub fn bring_forward(&self) {
        // SAFETY: takes plain values.
        unsafe {
            if IsIconic(self.0).as_bool() {
                let _ = ShowWindow(self.0, SW_RESTORE);
            }
        }
        self.focus();
    }

    /// Where the window is when it is neither maximised nor minimised.
    pub fn normal_area(&self) -> Rect {
        let mut p = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `p` is a live local with its length set.
        if unsafe { GetWindowPlacement(self.0, &mut p) }.is_err() {
            return self.area();
        }
        let r = p.rcNormalPosition;
        // Placements leave the taskbar out of the picture, so shift them back.
        let shift = crate::monitor::all()
            .iter()
            .find(|m| {
                m.area
                    .contains(r.left.max(m.area.left), r.top.max(m.area.top))
            })
            .map_or((0, 0), |m| {
                (m.work.left - m.area.left, m.work.top - m.area.top)
            });
        Rect {
            left: r.left + shift.0,
            top: r.top + shift.1,
            right: r.right + shift.0,
            bottom: r.bottom + shift.1,
        }
    }

    /// Let the user move the window with the button they are already holding.
    /// Returns when they let go.
    pub fn drag_with_mouse(&self) {
        // SAFETY: plain values. Windows runs its own message loop meanwhile.
        unsafe {
            let _ = ReleaseCapture();
            SendMessageW(
                self.0,
                WM_NCLBUTTONDOWN,
                Some(WPARAM(HTCAPTION as usize)),
                Some(LPARAM(0)),
            );
        }
    }

    /// Close the window from its own thread, as its close button would.
    pub fn close(&self) {
        // SAFETY: a posted message with no pointers.
        let _ = unsafe { PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    /// Whether this window is the one the user is working in.
    pub fn is_foreground(&self) -> bool {
        // SAFETY: takes no arguments.
        unsafe { GetForegroundWindow() == self.0 }
    }

    pub fn is_visible(&self) -> bool {
        // SAFETY: takes a plain value.
        unsafe { IsWindowVisible(self.0) }.as_bool()
    }

    /// Show a window where it was created, without taking the focus.
    pub fn show_at_its_place(&self) {
        // SAFETY: takes plain values.
        let _ = unsafe { ShowWindow(self.0, SW_SHOWNOACTIVATE) };
    }

    /// Become the active window without touching the keyboard focus inside.
    pub(crate) fn come_forward(&self) {
        // SAFETY: takes plain values.
        unsafe {
            if !SetForegroundWindow(self.0).as_bool() {
                crate::keyboard::send_unused_key();
                let _ = SetForegroundWindow(self.0);
            }
        }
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

    /// Claim Win+Shift+`key`. Fails while Explorer owns it.
    pub fn register_win_shift_hotkey(&self, id: i32, key: char) -> Result<()> {
        self.hotkey(id, MOD_WIN | MOD_SHIFT, key)
    }

    /// Claim the Print Screen key, without any other key held.
    pub fn register_print_screen(&self, id: i32) -> Result<()> {
        // SAFETY: takes plain values; the hotkey goes when the window does.
        unsafe { RegisterHotKey(Some(self.0), id, MOD_NOREPEAT, VK_SNAPSHOT.0.into()) }
    }

    /// Claim Alt+Space, as PowerToys Run does.
    pub fn register_alt_space(&self, id: i32) -> Result<()> {
        self.hotkey(id, MOD_ALT, ' ')
    }

    fn hotkey(&self, id: i32, modifiers: HOT_KEY_MODIFIERS, key: char) -> Result<()> {
        // Letters, digits and Space are their own key codes. The others have
        // the code of the key that has them on most keyboards.
        let key = match key {
            '.' => VK_OEM_PERIOD.0.into(),
            ';' => VK_OEM_1.0.into(),
            _ => u32::from(key.to_ascii_uppercase()),
        };
        // SAFETY: takes plain values; the hotkey goes when the window does.
        unsafe { RegisterHotKey(Some(self.0), id, modifiers | MOD_NOREPEAT, key) }
    }
}

/// What happens while a menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modal {
    Key(Key),
    /// Sent about 30 times a second.
    Tick,
    /// The user clicked somewhere else or went to another program.
    Left,
}

/// What the user is doing while a menu is open.
#[derive(Debug, Clone, Copy)]
struct Attention {
    /// The menu, or the window it belongs to, is the active one.
    active: bool,
    /// A mouse button is down.
    pressed: bool,
    /// It has been down since before the menu opened.
    opening: bool,
    over_menu: bool,
}

impl Default for Attention {
    fn default() -> Self {
        Self {
            active: true,
            pressed: false,
            opening: false,
            over_menu: true,
        }
    }
}

impl Attention {
    fn is_elsewhere(self) -> bool {
        !self.active || (self.pressed && !self.opening && !self.over_menu)
    }
}

const MODAL_TICK_MS: u32 = 33;

/// Run a small message loop for a menu, like the one Windows has for its own.
///
/// `owner` must have the keyboard focus and keeps it, so the menu's windows
/// never need it. All keys go to `each`, which returns false to end the loop. `ours` says which
/// windows belong to the menu.
pub fn run_modal(
    owner: &Window,
    ours: impl Fn(&Window) -> bool,
    mut each: impl FnMut(Modal) -> bool,
) {
    // SAFETY: a timer without a window or callback only posts to this thread.
    let timer = unsafe { SetTimer(None, 0, MODAL_TICK_MS, None) };
    let pressed = || {
        // SAFETY: takes plain values.
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .iter()
            .any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0)
    };
    // The click that opened the menu may still be going on.
    let mut released = false;
    let mut m = MSG::default();
    loop {
        // SAFETY: `m` is a live local.
        if unsafe { GetMessageW(&mut m, None, 0, 0) }.0 <= 0 {
            // Quitting. Pass it on to the loop outside this one.
            quit();
            break;
        }
        let go_on = match m.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => match key(m.wParam.0) {
                Some(key) => each(Modal::Key(key)),
                None => true,
            },
            WM_CHAR | WM_SYSCHAR | WM_KEYUP | WM_SYSKEYUP => true,
            WM_TIMER if m.hwnd.is_invalid() && m.wParam.0 == timer => {
                let down = pressed();
                released |= !down;
                let (x, y) = cursor();
                // SAFETY: takes a plain value.
                let over = Window(unsafe { WindowFromPoint(POINT { x, y }) });
                // SAFETY: takes no arguments.
                let front = Window(unsafe { GetForegroundWindow() });
                // Some windows, such as a taskbar, are clicked without ever
                // becoming active, and another process does not tell us.
                let now = Attention {
                    active: front == *owner || ours(&front),
                    pressed: down,
                    opening: !released,
                    over_menu: ours(&over),
                };
                each(if now.is_elsewhere() {
                    Modal::Left
                } else {
                    Modal::Tick
                })
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN
            | WM_NCRBUTTONDOWN
                if !ours(&Window(m.hwnd)) =>
            {
                each(Modal::Left);
                // A right click elsewhere opens the menu there instead.
                if m.message == WM_RBUTTONDOWN {
                    dispatch(&m);
                }
                false
            }
            _ => {
                dispatch(&m);
                true
            }
        };
        if !go_on {
            break;
        }
    }
    // SAFETY: the timer was made above, on this thread.
    let _ = unsafe { KillTimer(None, timer) };
}

/// Hand some bytes to a window of the named class in another Crate process,
/// and let that process come to the front. False if there is no such window.
pub fn send_to(class: &str, kind: usize, bytes: &[u8]) -> bool {
    let class = Wide::new(class);
    let data = COPYDATASTRUCT {
        dwData: kind,
        cbData: bytes.len() as u32,
        lpData: bytes.as_ptr() as *mut _,
    };
    // SAFETY: `class` and `data` outlive the calls, and Windows copies the
    // bytes for the other process.
    unsafe {
        let Ok(hwnd) = FindWindowW(class.ptr(), PCWSTR::null()) else {
            return false;
        };
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let mut answer = 0usize;
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&raw const data as isize),
            SMTO_ABORTIFHUNG,
            3_000,
            Some(&mut answer),
        );
        answer != 0
    }
}

/// Show a short message with an OK button and wait until it is read.
pub fn tell(title: &str, text: &str) {
    let (title, text) = (Wide::new(title), Wide::new(text));
    let style = MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND;
    // SAFETY: both strings are live and NUL-terminated.
    unsafe { MessageBoxW(None, text.ptr(), title.ptr(), style) };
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

pub fn alt_held() -> bool {
    held(VK_MENU)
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;

    impl Handler for Quiet {
        fn message(&self, _: &Window, _: Message<'_>) -> Option<isize> {
            None
        }
    }

    #[test]
    fn a_click_only_activates_windows_that_take_the_focus() {
        for (kind, activates) in [
            (Kind::Toast, false),
            (Kind::Bar, false),
            (Kind::Panel, true),
            (Kind::Frame, true),
            (Kind::App, true),
        ] {
            let area = Rect::default();
            let window = create("Crate.ClickTest", kind, area, false, Rc::new(Quiet)).unwrap();
            let clicked = crate::driver::click_activates(&window);
            assert_eq!(clicked, activates, "{kind:?}");
        }
    }

    #[test]
    fn a_menu_only_closes_when_the_user_really_left() {
        let open = Attention::default();
        assert!(!open.is_elsewhere());
        // Another program came to the front.
        let away = Attention {
            active: false,
            ..open
        };
        assert!(away.is_elsewhere());
        // Pressing a button on the menu is not leaving. Pressing it anywhere
        // else is, once the click that opened the menu is over.
        let pressed = Attention {
            pressed: true,
            ..open
        };
        assert!(!pressed.is_elsewhere());
        let beside = Attention {
            over_menu: false,
            ..pressed
        };
        assert!(beside.is_elsewhere());
        assert!(!Attention {
            opening: true,
            ..beside
        }
        .is_elsewhere());
    }
}
