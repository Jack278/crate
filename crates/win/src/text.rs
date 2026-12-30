//! UTF-16 helpers and local time formatting.

use crate_common::calendar::{ymd, DAY};
use crate_common::files::date::days;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, DATE_LONGDATE, DATE_SHORTDATE,
    ENUM_DATE_FORMATS_FLAGS, LOCALE_IFIRSTDAYOFWEEK, TIME_FORMAT_FLAGS, TIME_NOSECONDS,
};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTimeEx;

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
    Now {
        time: format_time(&t, TIME_NOSECONDS),
        date: format_date(&t, DATE_SHORTDATE, None),
        second: t.wSecond,
        millisecond: t.wMilliseconds,
    }
}

/// The time to the second, for a clock that is being looked at.
pub struct LocalClock {
    /// With seconds, in the user's own format.
    pub time: String,
    /// With the weekday and the month as words.
    pub date: String,
    /// Counted from 1601.
    pub day: i64,
    pub millisecond: u16,
}

pub fn local_clock() -> LocalClock {
    // SAFETY: no arguments; returns a plain value.
    let t = unsafe { GetLocalTime() };
    LocalClock {
        time: format_time(&t, TIME_FORMAT_FLAGS(0)),
        date: format_date(&t, DATE_LONGDATE, None),
        day: seconds(&t).div_euclid(DAY),
        millisecond: t.wMilliseconds,
    }
}

fn format_time(t: &SYSTEMTIME, flags: TIME_FORMAT_FLAGS) -> String {
    let mut buffer = [0u16; 80];
    // SAFETY: a null locale means the user default. `t` and the buffer are
    // live, and the buffer's length travels with it.
    unsafe {
        GetTimeFormatEx(
            PCWSTR::null(),
            flags,
            Some(t),
            PCWSTR::null(),
            Some(&mut buffer),
        );
    }
    from_wide(&buffer)
}

fn format_date(t: &SYSTEMTIME, flags: ENUM_DATE_FORMATS_FLAGS, pattern: Option<&str>) -> String {
    let pattern = pattern.map(Wide::new);
    let mut buffer = [0u16; 160];
    // SAFETY: as above. The pattern is null or NUL-terminated.
    unsafe {
        GetDateFormatEx(
            PCWSTR::null(),
            flags,
            Some(t),
            pattern.as_ref().map_or(PCWSTR::null(), Wide::ptr),
            Some(&mut buffer),
            PCWSTR::null(),
        );
    }
    from_wide(&buffer)
}

/// Seconds since 1601 as Windows writes them.
fn system_time(at: i64) -> SYSTEMTIME {
    let (year, month, day) = ymd(at.div_euclid(DAY));
    let second = at.rem_euclid(DAY);
    SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDay: day as u16,
        wHour: (second / 3600) as u16,
        wMinute: (second / 60 % 60) as u16,
        wSecond: (second % 60) as u16,
        ..Default::default()
    }
}

fn seconds(t: &SYSTEMTIME) -> i64 {
    let day = days(i64::from(t.wYear), u32::from(t.wMonth), u32::from(t.wDay));
    day * DAY + i64::from(t.wHour) * 3600 + i64::from(t.wMinute) * 60 + i64::from(t.wSecond)
}

/// Seconds since 1601 in UTC, as this computer's time zone has them. Follows
/// the summer time of that date, not of today.
pub fn to_local(utc: i64) -> i64 {
    let mut local = SYSTEMTIME::default();
    // SAFETY: both structures are live locals. No zone means the current one.
    let known =
        unsafe { SystemTimeToTzSpecificLocalTimeEx(None, &system_time(utc), &mut local) }.is_ok();
    if known {
        seconds(&local)
    } else {
        utc
    }
}

/// The time of day in the user's own format, without seconds.
pub fn time_of(at: i64) -> String {
    format_time(&system_time(at), TIME_NOSECONDS)
}

/// A day counted from 1601, in the user's language. The pattern is one of
/// Windows, such as `MMMM yyyy`.
pub fn date_of(day: i64, pattern: &str) -> String {
    let t = system_time(day * DAY);
    format_date(&t, ENUM_DATE_FORMATS_FLAGS(0), Some(pattern))
}

/// The day that weeks start on in this region. Zero is Monday.
pub fn first_weekday() -> i64 {
    let mut buffer = [0u16; 4];
    // SAFETY: the buffer's length travels with it.
    unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buffer)) };
    let day = from_wide(&buffer).parse().unwrap_or(0);
    if (0..7).contains(&day) {
        day
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_survive_the_way_through_windows() {
        let now = 425_700 * DAY / 3 + 12_345;
        assert_eq!(seconds(&system_time(now)), now);
        // No time zone is further away than this.
        assert!((to_local(now) - now).abs() <= 14 * 3600);
        let clock = local_clock();
        assert!(!clock.time.is_empty() && !clock.date.is_empty());
        assert!(date_of(clock.day, "yyyy").starts_with("2"));
        assert!((0..7).contains(&first_weekday()));
    }
}
