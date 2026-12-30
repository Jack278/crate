//! UTF-16 helpers and local time formatting.

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Globalization::{
    GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::SystemInformation::GetLocalTime;

/// A NUL-terminated UTF-16 string that lives as long as the call using it.
pub(crate) struct Wide(Vec<u16>);

impl Wide {
    pub fn new(s: &str) -> Self {
        Self(s.encode_utf16().chain(Some(0)).collect())
    }

    pub fn ptr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }

    /// For the few calls that may write to their input, like CreateProcessW.
    pub fn mut_ptr(&mut self) -> PWSTR {
        PWSTR(self.0.as_mut_ptr())
    }

    /// Size in bytes, terminator included, as the registry wants it.
    pub fn byte_len(&self) -> u32 {
        (self.0.len() * 2) as u32
    }
}

pub(crate) fn from_wide(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Copy a NUL-terminated string.
///
/// # Safety
/// `raw` must be null or point at a NUL-terminated string.
pub(crate) unsafe fn from_wide_ptr(raw: *const u16) -> String {
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: promised by the caller.
    unsafe { PCWSTR(raw).to_string() }.unwrap_or_default()
}

/// Expand `%NAME%` references.
pub fn expand_env(s: &str) -> String {
    let source = Wide::new(s);
    // SAFETY: `source` is NUL-terminated and outlives both calls.
    let needed = unsafe { ExpandEnvironmentStringsW(source.ptr(), None) };
    if needed == 0 {
        return s.to_string();
    }
    let mut buffer = vec![0u16; needed as usize];
    // SAFETY: the buffer's real length is passed with it.
    let written = unsafe { ExpandEnvironmentStringsW(source.ptr(), Some(&mut buffer)) };
    if written == 0 || written > needed {
        return s.to_string();
    }
    from_wide(&buffer)
}

pub struct Now {
    pub time: String,
    pub date: String,
    pub second: u16,
    pub millisecond: u16,
}

/// The current time and date in the user's own format.
pub fn local_now() -> Now {
    // SAFETY: no arguments; returns a plain value.
    let t = unsafe { GetLocalTime() };
    let mut time = [0u16; 64];
    let mut date = [0u16; 64];
    // SAFETY: a null locale means the user default. `t` and both buffers are
    // live locals, and each buffer's length travels with it.
    unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            TIME_NOSECONDS,
            Some(&t),
            PCWSTR::null(),
            Some(&mut time),
        );
        GetDateFormatEx(
            PCWSTR::null(),
            DATE_SHORTDATE,
            Some(&t),
            PCWSTR::null(),
            Some(&mut date),
            PCWSTR::null(),
        );
    }
    Now {
        time: from_wide(&time),
        date: from_wide(&date),
        second: t.wSecond,
        millisecond: t.wMilliseconds,
    }
}
