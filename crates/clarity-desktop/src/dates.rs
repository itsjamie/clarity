//! Dates and times the way people say them, in this computer's time zone.
use time::{Date, OffsetDateTime, UtcOffset};

/// A server time in local time, or in UTC when the zone is unknown. None
/// when no calendar holds it.
pub fn local(seconds: u64) -> Option<OffsetDateTime> {
    let utc = OffsetDateTime::from_unix_timestamp(i64::try_from(seconds).ok()?).ok()?;
    let offset = UtcOffset::local_offset_at(utc).unwrap_or(UtcOffset::UTC);
    Some(utc.checked_to_offset(offset).unwrap_or(utc))
}

pub fn now() -> OffsetDateTime {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    local(seconds).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// "Today", "Yesterday", else "Monday, December 21". The year only when it
/// is not this one.
pub fn day(date: Date, today: Date) -> String {
    match (date - today).whole_days() {
        0 => return "Today".into(),
        -1 => return "Yesterday".into(),
        1 => return "Tomorrow".into(),
        _ => {}
    }
    let label = format!("{}, {} {}", date.weekday(), date.month(), date.day());
    if date.year() == today.year() {
        label
    } else {
        format!("{label}, {}", date.year())
    }
}

/// "14:05"
pub fn clock(stamp: OffsetDateTime) -> String {
    let zone = if stamp.offset().is_utc() { " UTC" } else { "" };
    format!("{:02}:{:02}{zone}", stamp.hour(), stamp.minute())
}

/// For the middle of a sentence: "yesterday at 14:05". None for a time no
/// calendar holds.
pub fn moment(seconds: u64) -> Option<String> {
    Some(moment_from(local(seconds)?, now().date()))
}

fn moment_from(stamp: OffsetDateTime, today: Date) -> String {
    let mut day = day(stamp.date(), today);
    // Weekdays keep their capital.
    if !day.contains(' ') {
        day.make_ascii_lowercase();
    }
    format!("{day} at {}", clock(stamp))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::{date, datetime};

    #[test]
    fn days_are_named_like_people_name_them() {
        let today = date!(2026 - 12 - 24);
        for (date, label) in [
            (today, "Today"),
            (date!(2026 - 12 - 23), "Yesterday"),
            (date!(2026 - 12 - 25), "Tomorrow"),
            (date!(2026 - 12 - 21), "Monday, December 21"),
            (date!(2025 - 12 - 24), "Wednesday, December 24, 2025"),
        ] {
            assert_eq!(day(date, today), label);
        }
        // Midnight, not 24 hours, makes it yesterday.
        assert_eq!(
            day(date!(2025 - 12 - 31), date!(2026 - 01 - 01)),
            "Yesterday"
        );
    }

    #[test]
    fn a_clock_without_a_known_zone_says_so() {
        assert_eq!(clock(datetime!(2026-12-24 9:05 UTC)), "09:05 UTC");
        assert_eq!(clock(datetime!(2026-12-24 21:05 -4)), "21:05");
    }

    #[test]
    fn a_time_no_calendar_holds_is_no_time() {
        assert!(local(u64::MAX).is_none());
        assert!(moment(u64::MAX).is_none());
        assert_eq!(local(60).unwrap().unix_timestamp(), 60);
    }

    #[test]
    fn a_moment_fits_in_a_sentence() {
        let at = datetime!(2026-12-24 9:05 -4);
        assert_eq!(moment_from(at, date!(2026 - 12 - 24)), "today at 09:05");
        assert_eq!(
            moment_from(at, date!(2026 - 12 - 30)),
            "Thursday, December 24 at 09:05"
        );
    }
}
