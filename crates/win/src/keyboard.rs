//! The keys that open Start, which only a low-level keyboard hook can see.

use std::cell::Cell;
use std::mem::size_of;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::window::{run, Poster};
use crate::Result;

/// A key code that no keyboard has and no app reacts to.
const UNUSED: u32 = 0xE8;

/// What to do with a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Pass,
    /// Win was tapped on its own: open Start, and hide the tap from Windows.
    Tapped,
    /// Ctrl+Esc: open Start, and let nobody else see the key.
    Taken,
}

/// Decide about one event. `alone` says that Win went down and that nothing
/// else has been pressed since.
fn answer(alone: &Cell<bool>, key: u32, down: bool, held: impl Fn(VIRTUAL_KEY) -> bool) -> Answer {
    let win = key == u32::from(VK_LWIN.0) || key == u32::from(VK_RWIN.0);
    if key == UNUSED {
        return Answer::Pass;
    }
    if !down {
        return match win && alone.replace(false) {
            true => Answer::Tapped,
            false => Answer::Pass,
        };
    }
    let others = held(VK_MENU) || held(VK_SHIFT);
    // Holding Win repeats its key-down, which changes nothing.
    alone.set(win && (alone.get() || !(others || held(VK_CONTROL))));
    let escape = key == u32::from(VK_ESCAPE.0) && held(VK_CONTROL);
    if escape && !others && !held(VK_LWIN) && !held(VK_RWIN) {
        return Answer::Taken;
    }
    Answer::Pass
}

struct Watch {
    poster: Cell<Option<(Poster, usize)>>,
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

/// Post `value` whenever the Win key is tapped by itself or Ctrl+Esc is
/// pressed. Windows then does not open its own Start. The hook gets its own
/// thread, because Windows delays every key press until a hook answers.
pub fn watch_start_keys(poster: Poster, value: usize) {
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
        let swallow = WATCH.with(|watch| {
            let answer = answer(&watch.alone, key, down, is_held);
            if answer != Answer::Pass {
                if let Some((poster, value)) = watch.poster.get() {
                    poster.post(value);
                }
            }
            match answer {
                Answer::Pass => false,
                Answer::Tapped => release_quietly(key as u16),
                Answer::Taken => true,
            }
        });
        if swallow {
            return LRESULT(1);
        }
    }
    // SAFETY: passes the original arguments on.
    unsafe { CallNextHookEx(None, code, w, l) }
}

fn is_held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: takes a plain value.
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

/// Release Win with an unused key pressed just before, so that Windows sees a
/// shortcut that nobody has rather than a tap that opens its Start. True if
/// the real release must be swallowed, because this one stands in for it.
fn release_quietly(win: u16) -> bool {
    let sent = send(&[
        (UNUSED as u16, KEYBD_EVENT_FLAGS(0)),
        (UNUSED as u16, KEYEVENTF_KEYUP),
        (win, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY),
    ]);
    // Without the last one, Win would stay down for ever.
    sent == 3
}

/// Press and release a key that does nothing. See `Window::focus`.
pub(crate) fn send_unused_key() {
    send(&[
        (UNUSED as u16, KEYBD_EVENT_FLAGS(0)),
        (UNUSED as u16, KEYEVENTF_KEYUP),
    ]);
}

/// Press and release Escape in whatever window has the keyboard.
pub fn press_escape() {
    send(&[
        (VK_ESCAPE.0, KEYBD_EVENT_FLAGS(0)),
        (VK_ESCAPE.0, KEYEVENTF_KEYUP),
    ]);
}

/// Returns how many of the events were sent.
fn send(keys: &[(u16, KEYBD_EVENT_FLAGS)]) -> u32 {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|&(key, flags)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(key),
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        })
        .collect();
    // SAFETY: the array is live and passed with its element size.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: VIRTUAL_KEY = VK_LWIN;
    const E: VIRTUAL_KEY = VIRTUAL_KEY(b'E' as u16);

    /// Feed events to a fresh watch, keeping track of what is held.
    fn answers(events: &[(VIRTUAL_KEY, bool)]) -> Vec<Answer> {
        let alone = Cell::new(false);
        let mut held: Vec<VIRTUAL_KEY> = Vec::new();
        events
            .iter()
            .map(|&(key, down)| {
                let result = answer(&alone, u32::from(key.0), down, |k| held.contains(&k));
                held.retain(|k| *k != key);
                if down {
                    held.push(key);
                }
                result
            })
            .collect()
    }

    #[test]
    fn a_tap_of_win_opens_start_once() {
        use Answer::*;
        let unused = VIRTUAL_KEY(UNUSED as u16);
        // The second release is the one that we send ourselves.
        let events = [
            (WIN, true),
            (WIN, true),
            (WIN, false),
            (unused, true),
            (unused, false),
            (WIN, false),
        ];
        assert_eq!(answers(&events), [Pass, Pass, Tapped, Pass, Pass, Pass]);
        assert_eq!(answers(&[(VK_RWIN, true), (VK_RWIN, false)])[1], Tapped);
    }

    #[test]
    fn shortcuts_with_win_do_not_open_start() {
        let chord = [(WIN, true), (E, true), (E, false), (WIN, false)];
        assert!(answers(&chord).iter().all(|a| *a == Answer::Pass));
        let later = [(VK_CONTROL, true), (WIN, true), (WIN, false)];
        assert!(answers(&later).iter().all(|a| *a == Answer::Pass));
    }

    #[test]
    fn ctrl_esc_opens_start_but_task_manager_keeps_its_keys() {
        let plain = [(VK_CONTROL, true), (VK_ESCAPE, true)];
        assert_eq!(answers(&plain)[1], Answer::Taken);
        for other in [VK_SHIFT, VK_MENU, WIN] {
            let more = [(VK_CONTROL, true), (other, true), (VK_ESCAPE, true)];
            assert_eq!(answers(&more)[2], Answer::Pass);
        }
        assert_eq!(answers(&[(VK_ESCAPE, true)]), [Answer::Pass]);
    }
}
