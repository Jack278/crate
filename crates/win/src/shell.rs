//! What a shell needs to know about, and do to, other programs' windows.

use std::cell::Cell;
use std::mem::size_of;
use std::time::{Duration, Instant};

use crate_common::layout::Rect;
use crate_common::names::{SHOW_DESKTOP_MESSAGE, TRAY_CLASS};
use crate_common::settings_pages::classic_page;
use crate_common::windows_list::{wants_button, WindowFacts};
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::text::{from_wide, Wide};
use crate::window::{registered_message, Poster, Window};
use crate::{Error, Result};

/// Another program's top-level window. It may vanish at any moment, so every
/// method copes with a stale handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppWindow(isize);

impl AppWindow {
    pub(crate) fn of(window: &Window) -> Self {
        Self(window.0 .0 as isize)
    }

    /// Stands for no window at all. Every call on it does nothing.
    pub fn none() -> Self {
        Self(0)
    }

    pub(crate) fn hwnd(self) -> HWND {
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

    /// A plain number for this window, for use as a map key.
    pub fn key(self) -> isize {
        self.0
    }

    /// The id of the process that owns the window, or 0 if it has gone.
    pub fn process(self) -> u32 {
        let mut pid = 0;
        // SAFETY: `pid` is a live local.
        unsafe { GetWindowThreadProcessId(self.hwnd(), Some(&mut pid)) };
        pid
    }

    pub fn is_minimised(self) -> bool {
        // SAFETY: takes a plain value.
        unsafe { IsIconic(self.hwnd()) }.as_bool()
    }

    pub fn exists(self) -> bool {
        // SAFETY: IsWindow accepts any value.
        unsafe { IsWindow(Some(self.hwnd())) }.as_bool()
    }

    /// Where the window is, including where it would restore to.
    pub fn placement(self) -> Option<Placement> {
        let mut p = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `p` is a live local with its length set.
        unsafe { GetWindowPlacement(self.hwnd(), &mut p) }.ok()?;
        Some(Placement(p))
    }

    /// Put the window back. Never waits for the app that owns it.
    pub fn restore_placement(self, place: &Placement) {
        let mut p = place.0;
        p.flags = WPF_ASYNCWINDOWPLACEMENT;
        // SAFETY: `p` is a live local with its length set.
        let _ = unsafe { SetWindowPlacement(self.hwnd(), &p) };
    }

    /// Whether the window covers all of `area` with no title bar, like a game
    /// or a video. The desktop itself does not count.
    pub fn covers(self, area: Rect) -> bool {
        let mut r = RECT::default();
        // SAFETY: `r` is a live local and the rest are plain values.
        unsafe {
            let style = WINDOW_STYLE(GetWindowLongPtrW(self.hwnd(), GWL_STYLE) as u32);
            GetWindowRect(self.hwnd(), &mut r).is_ok()
                && !style.contains(WS_CAPTION)
                && r.left <= area.left
                && r.top <= area.top
                && r.right >= area.right
                && r.bottom >= area.bottom
        }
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

    /// End the program behind this window, like End task in Windows. Anything
    /// it has not saved is lost.
    pub fn end_task(self) -> Result<()> {
        let mut pid = self.process();
        let name = crate::process::image_path(pid)
            .and_then(|p| Some(p.file_name()?.to_string_lossy().to_ascii_lowercase()))
            .unwrap_or_default();
        if name == "explorer.exe" {
            // This may be the desktop as well, so only close the window.
            self.close();
            return Ok(());
        }
        if name == "applicationframehost.exe" {
            // One process draws the frame around every Store app. The app
            // itself owns the window inside the frame.
            // SAFETY: the class name is a static string.
            let inside = unsafe {
                FindWindowExW(
                    Some(self.hwnd()),
                    None,
                    windows::core::w!("Windows.UI.Core.CoreWindow"),
                    PCWSTR::null(),
                )
            }?;
            pid = AppWindow(inside.0 as isize).process();
        }
        crate::process::end(pid)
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

#[derive(Debug, Clone)]
pub struct Placement(WINDOWPLACEMENT);

/// A live picture of another window, drawn by Windows itself.
pub struct Thumbnail(isize);

impl Thumbnail {
    pub fn new(on: &Window, of: AppWindow) -> Result<Self> {
        // SAFETY: `on` belongs to this process; a stale source just fails.
        unsafe { DwmRegisterThumbnail(on.0, of.hwnd()) }.map(Self)
    }

    /// Show it centred in `area`, as large as its shape allows.
    pub fn show(&self, area: Rect) {
        // SAFETY: the thumbnail is registered, and `properties` is live.
        unsafe {
            let Ok(size) = DwmQueryThumbnailSourceSize(self.0) else {
                return;
            };
            if size.cx <= 0 || size.cy <= 0 {
                return;
            }
            let scale = (f64::from(area.width()) / f64::from(size.cx))
                .min(f64::from(area.height()) / f64::from(size.cy))
                .min(1.0);
            let (w, h) = (
                (f64::from(size.cx) * scale) as i32,
                (f64::from(size.cy) * scale) as i32,
            );
            let left = area.left + (area.width() - w) / 2;
            let top = area.top + (area.height() - h) / 2;
            let properties = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
                rcDestination: RECT {
                    left,
                    top,
                    right: left + w,
                    bottom: top + h,
                },
                fVisible: true.into(),
                ..Default::default()
            };
            let _ = DwmUpdateThumbnailProperties(self.0, &properties);
        }
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: registered by `new` and released once.
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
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

/// Send a tray icon's owner the messages it expects after a click.
pub fn send_tray_click(owner: u32, callback: u32, messages: &[(usize, isize)]) {
    let hwnd = HWND(owner as i32 as isize as *mut _);
    let mut pid = 0;
    // SAFETY: `pid` is a live local and posted messages carry no pointers. The
    // app needs our permission to bring its own menu to the front.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        for (w, l) in messages {
            let _ = PostMessageW(Some(hwnd), callback, WPARAM(*w), LPARAM(*l));
        }
    }
}

/// Tell a tray icon's owner about the mouse, without letting it take the focus.
pub fn send_tray_hover(owner: u32, callback: u32, messages: &[(usize, isize)]) {
    let hwnd = HWND(owner as i32 as isize as *mut _);
    for (w, l) in messages {
        // SAFETY: posted messages carry no pointers.
        let _ = unsafe { PostMessageW(Some(hwnd), callback, WPARAM(*w), LPARAM(*l)) };
    }
}

/// The program that owns a tray icon, used to remember where the icon goes.
pub fn tray_owner_program(owner: u32) -> Option<String> {
    let pid = AppWindow(owner as i32 as isize).process();
    let path = crate::process::image_path(pid)?;
    Some(path.to_string_lossy().into_owned())
}

/// Ask Windows to report windows opening, closing and activating. Returns the
/// message id the reports arrive on. Call it once per thread.
///
/// Two sources share that message id. The WinEvent hooks are what the taskbar
/// relies on, and they send a code of zero. `RegisterShellHookWindow` adds
/// flashing windows and unused volume keys. On Windows 11 it reports success
/// but sends nothing while Explorer is not the shell, so it is only an extra.
pub fn watch_windows(window: &Window) -> Result<u32> {
    let id = registered_message("SHELLHOOK");
    // SAFETY: `window` is one of ours.
    let _ = unsafe { RegisterShellHookWindow(window.0) };
    EVENT_TARGET.set(Some((window.0, id)));
    for (first, last) in [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
        // Store apps hide their windows by cloaking them.
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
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
        pub static MOVE_TARGET: Cell<Option<(Poster, usize)>> = const { Cell::new(None) };
        pub static START_TARGET: Cell<Option<(Poster, usize)>> = const { Cell::new(None) };
    }
}
use event_target::{EVENT_TARGET, MOVE_TARGET, START_TARGET};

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

/// Post `value` whenever the user finishes moving or resizing any window.
/// Call it once per thread.
pub fn watch_moves(poster: Poster, value: usize) {
    MOVE_TARGET.set(Some((poster, value)));
    // SAFETY: as in `watch_windows`.
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_MOVESIZEEND,
            EVENT_SYSTEM_MOVESIZEEND,
            None,
            Some(on_move_end),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
}

unsafe extern "system" fn on_move_end(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if let Some((poster, value)) = MOVE_TARGET.get() {
        poster.post(value);
    }
}

/// Post `value` whenever Windows' own Start or search takes the focus. That
/// still happens when the Windows key is pressed in a program that runs as
/// administrator, because keyboard hooks do not see its keys. Call it once per
/// thread.
pub fn watch_windows_start(poster: Poster, value: usize) {
    START_TARGET.set(Some((poster, value)));
    // SAFETY: as in `watch_windows`.
    unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
}

unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if is_windows_start(AppWindow(hwnd.0 as isize)) {
        if let Some((poster, value)) = START_TARGET.get() {
            poster.post(value);
        }
    }
}

fn is_windows_start(window: AppWindow) -> bool {
    const HOSTS: [&str; 2] = ["StartMenuExperienceHost.exe", "SearchHost.exe"];
    let program = crate::process::image_path(window.process());
    let name = program.as_deref().and_then(|p| p.file_name());
    name.is_some_and(|n| HOSTS.iter().any(|h| n.eq_ignore_ascii_case(h)))
}

/// Whether Windows' own Start or search has the focus now.
pub fn windows_start_is_in_front() -> bool {
    foreground().is_some_and(is_windows_start)
}

/// Whether the owner of a tray icon is showing a menu. Many programs draw
/// their own, so a small window of theirs in front counts as one too. An
/// ordinary window, with a taskbar button, does not.
pub fn tray_menu_is_open(owner: u32) -> bool {
    let owner = AppWindow(owner as i32 as isize);
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live local with its size set, and a stale handle
    // gives thread 0, which is ruled out because it means the front one.
    let menu = unsafe {
        let thread = GetWindowThreadProcessId(owner.hwnd(), None);
        thread != 0
            && GetGUIThreadInfo(thread, &mut info).is_ok()
            && info.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0) != 0
    };
    menu || foreground().is_some_and(|w| {
        let facts = w.facts();
        w.process() != 0
            && w.process() == owner.process()
            && facts.visible
            && !facts.cloaked
            && !wants_button(&facts)
    })
}

/// Ask the launcher to call `show_desktop`. Call it after a click.
pub fn ask_for_desktop() {
    // SAFETY: takes a plain value. The click gave us the right to bring windows
    // to the front, and the launcher needs it to put them back in order.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    crate::window::broadcast(registered_message(SHOW_DESKTOP_MESSAGE));
}

/// Minimise every window, or bring back the ones in `hidden` if nothing has
/// been opened since. Returns what the next call needs.
pub fn show_desktop(hidden: &[AppWindow]) -> Vec<AppWindow> {
    let open: Vec<_> = app_windows()
        .into_iter()
        .filter(|w| !w.is_minimised())
        .collect();
    if open.is_empty() {
        let hidden = hidden.to_vec();
        std::thread::spawn(move || {
            // They are listed from the top, so this puts the top one back
            // last. Each needs a moment, or they would overlap differently.
            for w in hidden.iter().rev().filter(|w| w.is_minimised()) {
                w.toggle(false);
                let since = Instant::now();
                while w.is_minimised() && since.elapsed() < Duration::from_millis(250) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                w.toggle(false);
            }
        });
        return Vec::new();
    }
    for w in &open {
        w.toggle(true);
    }
    open
}

/// Make minimised windows disappear rather than turn into small title bars at
/// the bottom of the screen. Explorer normally sets this at sign-in.
///
/// The setting is documented, but on Windows 11 it does nothing until some
/// window is registered as the taskbar. `SetTaskmanWindow` does that. It is
/// UNDOCUMENTED, so it is looked up by name and skipped if it is missing.
pub fn hide_minimised_windows(taskbar: &Window) -> Result<()> {
    // SAFETY: user32 is always loaded here and never unloaded. The signature
    // is the one other replacement shells use: it takes a window, returns BOOL.
    unsafe {
        let user32 = GetModuleHandleW(windows::core::w!("user32.dll"))?;
        if let Some(found) = GetProcAddress(user32, windows::core::s!("SetTaskmanWindow")) {
            let set: unsafe extern "system" fn(HWND) -> BOOL = std::mem::transmute(found);
            let _ = set(taskbar.0);
        }
    }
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

/// Whether some process has registered the window behind all others, as the
/// program that hosts Store apps and Explorer both do.
pub fn has_shell_window() -> bool {
    // SAFETY: takes no arguments.
    !unsafe { GetShellWindow() }.is_invalid()
}

/// Open a file, folder, shortcut or URI the way a double click would.
/// This can block on disk or COM, so never call it from a UI thread.
pub fn open(target: &str) -> Result<()> {
    if let Some(arguments) = for_file_manager(target) {
        if crate::process::open_files(&arguments).is_ok() {
            return Ok(());
        }
    }
    execute(None, target, None).or_else(|e| match without_explorer(target) {
        Some((program, arguments)) => execute(None, &program, arguments),
        None => Err(e),
    })
}

/// What to ask of Crate's file manager, if `target` is something it shows.
fn for_file_manager(target: &str) -> Option<Vec<&str>> {
    let lower = target.to_ascii_lowercase();
    if lower == "explorer.exe" || lower.ends_with(r"\microsoft.windows.explorer") {
        return Some(Vec::new());
    }
    if lower == "shell:recyclebinfolder" {
        return Some(vec!["recycle-bin"]);
    }
    let path = std::path::Path::new(target);
    (path.is_absolute() && path.is_dir()).then(|| vec![target])
}

/// Open a file with its own folder as the working folder, as a double click
/// does. Never call it from a UI thread.
pub fn open_file(path: &str) -> Result<()> {
    let folder = crate_common::files::place::parent(path);
    execute_in(None, path, None, folder.as_deref())
}

/// Another way to open something that Windows 11 refuses to start while
/// Explorer is not the shell. Settings pages have an old Control Panel
/// relative. Desktop apps from the Store have a command-line name. Apps that
/// only exist as Store apps, such as Calculator, have neither.
fn without_explorer(target: &str) -> Option<(String, Option<&'static str>)> {
    if target.starts_with("ms-settings:") {
        return Some(("control.exe".into(), classic_page(target)));
    }
    let package = target
        .strip_prefix(r"shell:AppsFolder\")?
        .split('!')
        .next()?;
    let names = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join(r"Microsoft\WindowsApps")
        .join(package);
    let program = std::fs::read_dir(names).ok()?.flatten().find(|f| {
        let path = f.path();
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    })?;
    Some((program.path().to_string_lossy().into_owned(), None))
}

/// Start a program with arguments.
pub fn open_with(program: &str, arguments: &str) -> Result<()> {
    execute(None, program, Some(arguments))
}

/// Start a program as administrator. Windows asks the user first.
pub fn open_as_administrator(program: &str) -> Result<()> {
    execute(Some("runas"), program, None)
}

/// The same, with arguments.
pub fn open_as_administrator_with(program: &str, arguments: &str) -> Result<()> {
    execute(Some("runas"), program, Some(arguments))
}

fn execute(verb: Option<&str>, target: &str, arguments: Option<&str>) -> Result<()> {
    execute_in(verb, target, arguments, None)
}

fn execute_in(
    verb: Option<&str>,
    target: &str,
    arguments: Option<&str>,
    folder: Option<&str>,
) -> Result<()> {
    let folder = folder.map(Wide::new);
    let verb = verb.map(Wide::new);
    let arguments = arguments.map(Wide::new);
    let target = Wide::new(target);
    // SAFETY: every string is null or live and NUL-terminated.
    let result = unsafe {
        ShellExecuteW(
            None,
            verb.as_ref().map_or(PCWSTR::null(), Wide::ptr),
            target.ptr(),
            arguments.as_ref().map_or(PCWSTR::null(), Wide::ptr),
            folder.as_ref().map_or(PCWSTR::null(), Wide::ptr),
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
