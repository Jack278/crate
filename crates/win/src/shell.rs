//! What a shell needs to know about, and do to, other programs' windows.

use std::cell::Cell;
use std::mem::size_of;

use crate_common::names::TRAY_CLASS;
use crate_common::windows_list::{wants_button, WindowFacts};
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::{from_wide, Wide};
use crate::window::{registered_message, Window};
use crate::{Error, Result};

/// Another program's top-level window. It may vanish at any moment, so every
/// method copes with a stale handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppWindow(isize);

impl AppWindow {
    fn hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    /// The caption. Reading another process's caption this way uses a copy the
    /// window manager keeps, so a hung app cannot block us.
    pub fn title(self) -> String {
        let mut buffer = [0u16; 256];
        // SAFETY: the buffer's length travels with it.
        let len = unsafe { GetWindowTextW(self.hwnd(), &mut buffer) };
        from_wide(&buffer[..len.max(0) as usize])
    }

    fn facts(self) -> WindowFacts {
        let hwnd = self.hwnd();
        let mut cloaked = 0u32;
        // SAFETY: only plain values and one correctly sized live local are
        // passed. Stale handles make these calls fail or return zero.
        unsafe {
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32);
            WindowFacts {
                visible: IsWindowVisible(hwnd).as_bool(),
                has_owner: GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()),
                tool_window: ex.contains(WS_EX_TOOLWINDOW),
                app_window: ex.contains(WS_EX_APPWINDOW),
                no_activate: ex.contains(WS_EX_NOACTIVATE),
                cloaked: cloaked != 0,
                has_title: GetWindowTextLengthW(hwnd) > 0,
            }
        }
    }

    /// Bring the window forward, or minimise it if it was already in front.
    pub fn toggle(self, was_active: bool) {
        let hwnd = self.hwnd();
        // SAFETY: plain values only. ShowWindowAsync never waits for the app.
        unsafe {
            if was_active && !IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
                return;
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Ask the window to close, as its own close button would.
    pub fn close(self) {
        // SAFETY: a posted message with no pointers.
        let _ = unsafe {
            PostMessageW(
                Some(self.hwnd()),
                WM_SYSCOMMAND,
                WPARAM(SC_CLOSE as usize),
                LPARAM(0),
            )
        };
    }
}

/// Every window that should have a taskbar button.
pub fn app_windows() -> Vec<AppWindow> {
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
        let window = AppWindow(hwnd.0 as isize);
        if wants_button(&window.facts()) {
            // SAFETY: `out` is the `found` vector below, which outlives the
            // enumeration and is not touched by anyone else while it runs.
            unsafe { (*(out.0 as *mut Vec<AppWindow>)).push(window) };
        }
        true.into()
    }
    let mut found = Vec::new();
    // SAFETY: the callback only runs during this call and `found` outlives it.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found
}

pub fn foreground() -> Option<AppWindow> {
    // SAFETY: takes no arguments.
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_invalid()).then_some(AppWindow(hwnd.0 as isize))
}

/// Is this (32-bit) window handle, as sent by a tray icon owner, still alive?
pub fn window_exists(handle: u32) -> bool {
    // SAFETY: IsWindow accepts any value.
    unsafe { IsWindow(Some(HWND(handle as i32 as isize as *mut _))) }.as_bool()
}

/// Ask Windows to report windows opening, closing and activating. Returns the
/// message id the reports arrive on. Call it once per thread.
///
/// UNCERTAIN: `RegisterShellHookWindow` is documented but marked "not intended
/// for general use". It is tried first because it wakes us least. If it is
/// refused, the fully documented WinEvent hooks do the same job.
pub fn watch_windows(window: &Window) -> Result<u32> {
    // SAFETY: `window` is one of ours.
    if unsafe { RegisterShellHookWindow(window.0) }.as_bool() {
        return Ok(registered_message("SHELLHOOK"));
    }
    let id = registered_message("Crate.WindowEvent");
    EVENT_TARGET.set(Some((window.0, id)));
    for (first, last) in [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
        (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
    ] {
        // SAFETY: an out-of-context hook calls back on this thread's message
        // loop. It is removed by the system when the thread ends.
        let hook = unsafe {
            SetWinEventHook(
                first,
                last,
                None,
                Some(on_window_event),
                0,
                0,
                // Our own process is included on purpose: activating a window
                // from the taskbar counts as our event.
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            return Err(Error::from_thread());
        }
    }
    Ok(id)
}

// Clippy misfires on this for the GNU target, although it is const already.
#[allow(clippy::missing_const_for_thread_local)]
mod event_target {
    use super::*;
    thread_local! {
        pub static EVENT_TARGET: Cell<Option<(HWND, u32)>> = const { Cell::new(None) };
    }
}
use event_target::EVENT_TARGET;

unsafe extern "system" fn on_window_event(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // Events also cover carets, scroll bars and menu items. Only whole windows
    // matter here.
    if object != OBJID_WINDOW.0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    if let Some((target, id)) = EVENT_TARGET.get() {
        // SAFETY: a posted message with no pointers.
        let _ = unsafe { PostMessageW(Some(target), id, WPARAM(0), LPARAM(0)) };
    }
}

/// Make minimised windows disappear rather than turn into small title bars at
/// the bottom of the screen. Explorer normally sets this at sign-in.
pub fn hide_minimised_windows() -> Result<()> {
    let mut metrics = MINIMIZEDMETRICS {
        cbSize: size_of::<MINIMIZEDMETRICS>() as u32,
        ..Default::default()
    };
    // SAFETY: the pointer and size describe `metrics`, which outlives the calls.
    unsafe {
        SystemParametersInfoW(
            SPI_GETMINIMIZEDMETRICS,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        metrics.iArrange = MINIMIZEDMETRICS_ARRANGE(metrics.iArrange.0 | ARW_HIDE);
        SystemParametersInfoW(
            SPI_SETMINIMIZEDMETRICS,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
}

/// The process that owns the current taskbar, if there is one.
pub fn taskbar_owner() -> Option<u32> {
    let class = Wide::new(TRAY_CLASS);
    // SAFETY: `class` is live and NUL-terminated; `pid` is a live local.
    unsafe {
        let hwnd = FindWindowW(class.ptr(), PCWSTR::null()).ok()?;
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

/// Open a file, folder, shortcut or URI the way a double click would.
/// This can block on disk or COM, so never call it from a UI thread.
pub fn open(target: &str) -> Result<()> {
    let target = Wide::new(target);
    // SAFETY: `target` is live and NUL-terminated; the rest are null.
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            target.ptr(),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Documented: values above 32 mean success.
    if result.0 as usize > 32 {
        Ok(())
    } else {
        Err(Error::from_thread())
    }
}
