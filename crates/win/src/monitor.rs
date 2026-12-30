//! Displays and the space the taskbar reserves on them.

use std::mem::size_of;

use crate_common::layout::Rect;
use crate_common::settings::Screen;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, MONITORINFOF_PRIMARY, SPIF_SENDCHANGE, SPI_SETWORKAREA,
};

use crate::text::from_wide;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitor {
    pub area: Rect,
    /// `area` minus space other taskbars have reserved.
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
    /// The number in its Windows name, `\\.\DISPLAY1`.
    pub number: u16,
}

impl Monitor {
    /// The size of the work area in units of 96 DPI.
    pub fn room(&self) -> (i32, i32) {
        let units = |v: i32| (i64::from(v) * 96 / i64::from(self.dpi.max(1))) as i32;
        (units(self.work.width()), units(self.work.height()))
    }
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// Call once, before creating any window.
pub fn enable_per_monitor_dpi() {
    // SAFETY: takes a constant. It fails harmlessly if already set.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// All connected displays, primary first.
pub fn all() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let (mut dpi, mut dpi_y) = (96, 96);
        // SAFETY: `out` is the `found` vector below, which outlives the
        // enumeration and is not used by anyone else while it runs. The other
        // pointers are live locals.
        unsafe {
            if GetMonitorInfoW(m, (&raw mut info).cast()).as_bool() {
                let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
                (*(out.0 as *mut Vec<Monitor>)).push(Monitor {
                    area: rect(info.monitorInfo.rcMonitor),
                    work: rect(info.monitorInfo.rcWork),
                    dpi,
                    primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                    number: number(&from_wide(&info.szDevice)),
                });
            }
        }
        true.into()
    }
    let mut found: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only runs during this call and `found` outlives it.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    found.sort_by_key(|m| !m.primary);
    found
}

fn number(device: &str) -> u16 {
    let digits = device
        .trim_end_matches('\0')
        .trim_start_matches(|c: char| !c.is_ascii_digit());
    digits.parse().unwrap_or(0)
}

/// All connected displays, the one with the main taskbar first. It counts as
/// the primary one here, whatever Windows says.
pub fn with_main(main: Screen) -> Vec<Monitor> {
    let mut monitors = all();
    if let Screen::Number(wanted) = main {
        if monitors.iter().any(|m| m.number == wanted) {
            for m in &mut monitors {
                m.primary = m.number == wanted;
            }
            monitors.sort_by_key(|m| !m.primary);
        }
    }
    monitors
}

/// Names an arrangement of monitors, so window positions can be kept for each.
pub fn arrangement(monitors: &[Monitor]) -> String {
    let mut parts: Vec<String> = monitors
        .iter()
        .map(|m| {
            let a = m.area;
            format!("{},{},{},{}@{}", a.left, a.top, a.right, a.bottom, m.dpi)
        })
        .collect();
    parts.sort();
    parts.join(";")
}

/// Tell Windows where maximised windows may go. The rectangle picks the monitor.
pub fn set_work_area(area: Rect) -> Result<()> {
    let mut r = RECT {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: area.bottom,
    };
    // SAFETY: SPI_SETWORKAREA reads one RECT, which is a live local.
    unsafe {
        SystemParametersInfoW(
            SPI_SETWORKAREA,
            0,
            Some((&raw mut r).cast()),
            SPIF_SENDCHANGE,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_from_the_device_name() {
        assert_eq!(number(r"\\.\DISPLAY12"), 12);
        assert_eq!(number("odd"), 0);
    }

    #[test]
    fn any_monitor_can_be_the_main_one() {
        let monitors = all();
        for m in &monitors {
            let changed = with_main(Screen::Number(m.number));
            assert_eq!(changed[0].area, m.area);
            assert_eq!(changed.iter().filter(|m| m.primary).count(), 1);
            assert_eq!(changed.len(), monitors.len());
        }
        assert_eq!(with_main(Screen::Number(999)), monitors);
        assert_eq!(with_main(Screen::Main), monitors);
    }
}
