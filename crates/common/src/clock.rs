//! The taskbar clock wakes once a minute, on the minute, and never polls.

/// Milliseconds until the next minute starts. Always between 1 and 60,000.
pub fn ms_until_next_minute(second: u16, millisecond: u16) -> u32 {
    let elapsed = u32::from(second.min(59)) * 1_000 + u32::from(millisecond.min(999));
    60_000 - elapsed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lands_on_the_minute() {
        assert_eq!(ms_until_next_minute(0, 0), 60_000);
        assert_eq!(ms_until_next_minute(59, 999), 1);
        assert_eq!(ms_until_next_minute(30, 500), 29_500);
    }

    #[test]
    fn leap_second_does_not_underflow() {
        assert_eq!(ms_until_next_minute(60, 0), 1_000);
    }
}
