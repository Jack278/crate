//! The Win key on its own, which only a low-level keyboard hook can see.

use std::cell::Cell;
use std::mem::size_of;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::window::{run, Poster};
use crate::Result;

/// A key code that no keyboard has and no app reacts to.
const UNUSED: u32 = 0xE8;

struct Watch {
    poster: Cell<Option<(Poster, usize)>>,
    /// Win went down and nothing else has been pressed since.
    alone: Cell<bool>,
}

// Clippy misfires on this for the GNU target, although it is const already.
#[allow(clippy::missing_const_for_thread_local)]
mod watch {
    use super::*;
    thread_local! {
    pub static WATCH: Watch = const { Watch { poster: Cell::new(None), alone: Cell::new(false) } };
    }
}
use watch::WATCH;

/// Post `value` whenever the Win key is tapped by itself. The hook gets its
/// own thread, because Windows delays every key press until a hook answers.
pub fn watch_win_key(poster: Poster, value: usize) {
    std::thread::spawn(move || -> Result<()> {
        WATCH.with(|w| w.poster.set(Some((poster, value))));
        // SAFETY: the callback has the right signature and this thread runs a
        // message loop, as low-level hooks require. The hook ends with it.
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) }?;
        run()
    });
}

unsafe extern "system" fn on_key(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points at a KBDLLHOOKSTRUCT that is
        // valid until this function returns.
        let key = unsafe { (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode };
        let down = matches!(w.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let win = key == u32::from(VK_LWIN.0) || key == u32::from(VK_RWIN.0);
        WATCH.with(|watch| {
            if key == UNUSED {
            } else if down {
                // Holding Win repeats its key-down, which changes nothing.
                watch
                    .alone
                    .set(win && (watch.alone.get() || !any_modifier()));
            } else if win && watch.alone.replace(false) {
                if let Some((poster, value)) = watch.poster.get() {
                    poster.post(value);
                }
            }
        });
    }
    // SAFETY: passes the original arguments on. We never swallow a key.
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn any_modifier() -> bool {
    // SAFETY: takes plain values.
    [VK_CONTROL, VK_MENU, VK_SHIFT]
        .iter()
        .any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0)
}

/// Press and release a key that does nothing. See `Window::focus`.
pub(crate) fn send_unused_key() {
    let event = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(UNUSED as u16),
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let keys = [event(KEYBD_EVENT_FLAGS(0)), event(KEYEVENTF_KEYUP)];
    // SAFETY: the array is live and passed with its element size.
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}
