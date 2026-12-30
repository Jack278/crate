//! Months, days and the addresses of linked calendars. Days are counted from
//! 1 January 1601, which was a Monday.

use crate::files::date::{self, civil, days};

/// Seconds in a day.
pub const DAY: i64 = 86_400;

/// Zero is Monday.
pub fn weekday(day: i64) -> i64 {
    day.rem_euclid(7)
}

pub fn ymd(day: i64) -> (i64, u32, u32) {
    // Far beyond any date that anybody looks at.
    civil(day.clamp(0, 10_000_000) as u64 * date::DAY)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
    pub year: i64,
    pub month: u32,
}

/// Windows can format these years in every language.
const YEARS: std::ops::RangeInclusive<i64> = 1900..=2200;
/// Six weeks, so that the panel does not change its size between months.
pub const SHOWN: i64 = 42;

impl Month {
    pub fn of(day: i64) -> Self {
        let (year, month, _) = ymd(day);
        Self { year, month }
    }

    pub fn first(self) -> i64 {
        days(self.year, self.month, 1)
    }

    /// Whether the calendar goes that far.
    pub fn is_shown(self) -> bool {
        YEARS.contains(&self.year)
    }

    /// Some months later, or earlier if negative.
    pub fn step(self, by: i64) -> Self {
        let index = self.year * 12 + i64::from(self.month) - 1 + by;
        let next = Self {
            year: index.div_euclid(12),
            month: index.rem_euclid(12) as u32 + 1,
        };
        match next.is_shown() {
            true => next,
            false => self,
        }
    }

    /// The first of the `SHOWN` days, for weeks that start on this weekday.
    pub fn first_shown(self, week_start: i64) -> i64 {
        self.first() - (self.first() - week_start).rem_euclid(7)
    }

    /// The same date in this month, or its last day.
    pub fn same_date(self, day: i64) -> i64 {
        let (_, _, date) = ymd(day);
        let next = match self.month {
            12 => days(self.year + 1, 1, 1),
            m => days(self.year, m + 1, 1),
        };
        (self.first() + i64::from(date) - 1).min(next - 1)
    }
}

/// Where to download a calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Address {
    /// Only encrypted addresses, because the link works like a password.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (scheme, rest) = text.split_once("://")?;
        let known = ["https", "webcal", "webcals"];
        if !known.iter().any(|s| scheme.eq_ignore_ascii_case(s)) {
            return None;
        }
        if rest.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\') {
            return None;
        }
        let rest = rest.split('#').next()?;
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (host, path) = rest.split_at(end);
        let (host, port) = match host.split_once(':') {
            Some((host, port)) => (host, port.parse().ok()?),
            None => (host, 443),
        };
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
        if host.is_empty() || !host.chars().all(allowed) {
            return None;
        }
        let path = match path.starts_with('/') {
            true => path.to_string(),
            false => format!("/{path}"),
        };
        Some(Self {
            host: host.to_ascii_lowercase(),
            port,
            path,
        })
    }

    /// What to call a calendar that does not say its own name.
    pub fn service(&self) -> &'static str {
        let is = |domain: &str| {
            let rest = self.host.strip_suffix(domain);
            rest.is_some_and(|r| r.is_empty() || r.ends_with('.'))
        };
        if is("google.com") {
            "Google Calendar"
        } else if is("live.com") || is("office365.com") || is("office.com") {
            "Outlook calendar"
        } else {
            "Calendar"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_start_in_the_right_column() {
        let day = days(2026, 12, 30);
        assert_eq!(weekday(day), 2);
        let month = Month::of(day);
        // 1 December 2026 is a Tuesday.
        assert_eq!(month.first_shown(0), days(2026, 11, 30));
        assert_eq!(month.first_shown(6), days(2026, 11, 29));
        let next = month.step(2);
        assert_eq!((next.year, next.month), (2027, 2));
        assert_eq!(next.same_date(day), days(2027, 2, 28));
        assert_eq!(
            month.step(-12),
            Month {
                year: 2025,
                month: 12
            }
        );
        let end = Month {
            year: 2200,
            month: 12,
        };
        assert_eq!(end.step(1), end);
    }

    #[test]
    fn only_encrypted_addresses_are_taken() {
        let a = Address::parse(
            " webcal://Calendar.Google.com/calendar/ical/x%40y/private-1/basic.ics\n",
        );
        let a = a.unwrap();
        assert_eq!((a.host.as_str(), a.port), ("calendar.google.com", 443));
        assert_eq!(a.path, "/calendar/ical/x%40y/private-1/basic.ics");
        assert_eq!(a.service(), "Google Calendar");
        let b = Address::parse("https://outlook.office365.com:444?a=b#c").unwrap();
        assert_eq!((b.port, b.path.as_str()), (444, "/?a=b"));
        assert_eq!(b.service(), "Outlook calendar");
        let other = Address::parse("https://notgoogle.com/x").unwrap();
        assert_eq!(other.service(), "Calendar");
        for bad in [
            "",
            "http://a.com/x",
            "file:///c:/x",
            "https://",
            "https://user:pass@a.com/",
            "https://a.com/x y",
            "calendar.google.com",
        ] {
            assert_eq!(Address::parse(bad), None, "{bad}");
        }
    }
}
