//! Displays and the space the taskbar reserves on them.

use std::mem::size_of;

use crate_common::layout::Rect;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, MONITORINFOF_PRIMARY, SPIF_SENDCHANGE, SPI_SETWORKAREA,
};

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitor {
    pub area: Rect,
    /// `area` minus space other taskbars have reserved.
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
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
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut dpi_y) = (96, 96);
        // SAFETY: `out` is the `found` vector below, which outlives the
        // enumeration and is not used by anyone else while it runs. The other
        // pointers are live locals.
        unsafe {
            if GetMonitorInfoW(m, &mut info).as_bool() {
                let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
                (*(out.0 as *mut Vec<Monitor>)).push(Monitor {
                    area: rect(info.rcMonitor),
                    work: rect(info.rcWork),
                    dpi,
                    primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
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
