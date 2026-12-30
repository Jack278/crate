//! Plays the part of a person and of Windows, for tests that drive a real
//! window. Nothing in Crate itself uses this.
//!
//! Messages go to one window only, so the real mouse and keyboard stay free.

use std::time::{Duration, Instant};

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::shell::AppWindow;
use crate::text::from_wide;
use crate::window::Window;

/// How long a person holds the button down in an ordinary click.
const HELD: Duration = Duration::from_millis(120);

/// The visible windows of a class that belong to a process, front to back.
pub fn windows(pid: u32, class: &str) -> Vec<Window> {
    unsafe extern "system" fn each(hwnd: HWND, all: LPARAM) -> BOOL {
        // SAFETY: `all` is the list below, which outlives the enumeration.
        unsafe { &mut *(all.0 as *mut Vec<HWND>) }.push(hwnd);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    // SAFETY: the callback has the right signature and only uses `all`.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    let wanted = |hwnd: &HWND| {
        let mut buffer = [0u16; 128];
        let mut owner = 0;
        // SAFETY: the buffer's length travels with it and `owner` is live.
        let (length, visible) = unsafe {
            GetWindowThreadProcessId(*hwnd, Some(&mut owner));
            (
                GetClassNameW(*hwnd, &mut buffer),
                IsWindowVisible(*hwnd).as_bool(),
            )
        };
        visible && owner == pid && from_wide(&buffer[..length.max(0) as usize]) == class
    };
    all.into_iter().filter(wanted).map(Window).collect()
}

/// Try until there is an answer, for at most this long.
pub fn wait_for<T>(most: Duration, mut look: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if start.elapsed() > most {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// Ask a window something. `None` if it does not answer.
pub fn ask(window: &Window, id: u32, wparam: usize, lparam: isize) -> Option<isize> {
    let mut answer = 0usize;
    // SAFETY: plain values, and `answer` is a live local.
    let sent = unsafe {
        SendMessageTimeoutW(
            window.0,
            id,
            WPARAM(wparam),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            2_000,
            Some(&mut answer),
        )
    };
    (sent.0 != 0).then_some(answer as isize)
}

fn post(window: &Window, id: u32, wparam: usize, lparam: isize) {
    // SAFETY: a posted message with no pointers.
    let _ = unsafe { PostMessageW(Some(window.0), id, WPARAM(wparam), LPARAM(lparam)) };
}

/// Whether a click would make this window the active one.
pub fn click_activates(window: &Window) -> bool {
    let about = HTCLIENT as isize | (WM_LBUTTONDOWN as isize) << 16;
    let answer = ask(window, WM_MOUSEACTIVATE, window.0 .0 as usize, about);
    !matches!(answer, Some(a) if a == MA_NOACTIVATE as isize || a == MA_NOACTIVATEANDEAT as isize)
}

/// A click as Windows delivers it: first it asks whether the window wants to
/// become active, then the button goes down, and some time later up again.
pub fn click(window: &Window, x: i32, y: i32, right: bool) {
    if click_activates(window) && !window.is_foreground() {
        window.come_forward();
    }
    let at = ((y as isize) << 16) | (x as isize & 0xffff);
    let (down, up) = match right {
        true => (WM_RBUTTONDOWN, WM_RBUTTONUP),
        false => (WM_LBUTTONDOWN, WM_LBUTTONUP),
    };
    post(window, WM_MOUSEMOVE, 0, at);
    post(window, down, 1, at);
    std::thread::sleep(HELD);
    post(window, up, 0, at);
}

pub fn key(window: &Window, code: u16) {
    post(window, WM_KEYDOWN, usize::from(code), 0);
}

pub fn letters(window: &Window, text: &str) {
    for unit in text.encode_utf16() {
        post(window, WM_CHAR, usize::from(unit), 0);
    }
}

pub fn title(window: &Window) -> String {
    AppWindow::of(window).title()
}

/// Whether one window is in front of another.
pub fn is_above(window: &Window, other: &Window) -> bool {
    // SAFETY: plain values. A stale handle ends the walk.
    let next = |hwnd: &HWND| unsafe { GetWindow(*hwnd, GW_HWNDNEXT) }.ok();
    std::iter::successors(Some(window.0), next)
        .take(5000)
        .any(|hwnd| hwnd == other.0 && window != other)
}
