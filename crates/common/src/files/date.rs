//! Dates as Windows stores them: 100 ns ticks since 1 January 1601.

pub const SECOND: u64 = 10_000_000;
pub const DAY: u64 = 86_400 * SECOND;
/// Days from 1601 to 1970.
const TO_UNIX: i64 = 134_774;

/// Days since 1601 for a date.
pub fn days(year: i64, month: u32, day: u32) -> i64 {
    // Howard Hinnant's days_from_civil, with years that start in March.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((i64::from(month) + 9) % 12) + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468 + TO_UNIX
}

/// Year, month and day for some ticks.
pub fn civil(ticks: u64) -> (i64, u32, u32) {
    let z = (ticks / DAY) as i64 - TO_UNIX + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = (of_year - (153 * month + 2) / 5 + 1) as u32;
    let month = (if month < 10 { month + 3 } else { month - 9 }) as u32;
    (year + era * 400 + i64::from(month <= 2), month, day)
}

/// `2026-01-31` for some ticks.
pub fn iso(ticks: u64) -> String {
    let (year, month, day) = civil(ticks);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Read `2026-01-31`, or only a year, or a year and a month.
pub fn parse_iso(text: &str) -> Option<u64> {
    let mut parts = text.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next().map_or(Some(1), |m| m.parse().ok())?;
    let day: u32 = parts.next().map_or(Some(1), |d| d.parse().ok())?;
    let sensible = (1601..9999).contains(&year) && (1..=12).contains(&month);
    if !sensible || !(1..=31).contains(&day) || parts.next().is_some() {
        return None;
    }
    Some(days(year, month, day) as u64 * DAY)
}

/// How long ago something happened, in the groups that people think in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Age {
    Today,
    Yesterday,
    Week,
    Month,
    Year,
    Older,
    Unknown,
}

impl Age {
    /// Both times are local.
    pub fn of(time: u64, now: u64) -> Age {
        if time == 0 {
            return Age::Unknown;
        }
        match (now / DAY).saturating_sub(time / DAY) {
            0 => Age::Today,
            1 => Age::Yesterday,
            2..=6 => Age::Week,
            7..=30 => Age::Month,
            31..=365 => Age::Year,
            _ => Age::Older,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Age::Today => "Today",
            Age::Yesterday => "Yesterday",
            Age::Week => "Earlier this week",
            Age::Month => "In the last month",
            Age::Year => "In the last year",
            Age::Older => "Longer ago",
            Age::Unknown => "No date",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_match_known_values() {
        assert_eq!(days(1601, 1, 1), 0);
        assert_eq!(days(1970, 1, 1), 134_774);
        for text in ["1601-01-01", "2000-02-29", "2024-12-31", "2026-03-01"] {
            assert_eq!(iso(parse_iso(text).unwrap()), text);
        }
        assert_eq!(parse_iso("2026"), parse_iso("2026-01-01"));
        for bad in ["", "x", "2026-13-01", "2026-01-32", "2026-1-1-1"] {
            assert_eq!(parse_iso(bad), None, "{bad}");
        }
    }

    #[test]
    fn ages_count_calendar_days() {
        let now = parse_iso("2026-12-29").unwrap() + 60 * SECOND;
        let at = |text| Age::of(parse_iso(text).unwrap() + DAY - 1, now);
        assert_eq!(at("2026-12-28"), Age::Yesterday);
        assert_eq!(at("2026-12-24"), Age::Week);
        assert_eq!(at("2026-12-01"), Age::Month);
        assert_eq!(at("2020-01-01"), Age::Older);
        assert_eq!(Age::of(0, now), Age::Unknown);
    }
}
