//! Dates as the stores write them, turned into seconds since 1970.
//!
//! Steam writes those seconds outright. Heroic writes ISO 8601 in UTC
//! (JavaScript's `toISOString`). Lutris prints the local clock's reading
//! with no zone at all, so that one needs the machine's own time zone.

/// A date and a time of day as read off a clock, with no zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Civil {
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
}

impl Civil {
    /// Seconds since 1970 if this clock stood in UTC.
    fn as_utc(&self) -> i64 {
        let days = days_from_civil(self.year, self.month, self.day);
        days * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }
}

/// A run of ASCII digits as a number (`parse` alone would take "+5" too).
fn digits(text: &str) -> Option<i32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a date of the Gregorian calendar (Howard
/// Hinnant's `days_from_civil`: years counted from March, so the leap day
/// is the last day of its year).
fn days_from_civil(year: i32, month: i32, day: i32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// `YYYY-MM-DD`, a `T` or a space, `HH:MM:SS` at the start of `text`, and
/// what follows them. `None` unless it is a real date and time.
fn civil(text: &str) -> Option<(Civil, &str)> {
    let head = text.get(..19)?;
    let bytes = head.as_bytes();
    let marks = bytes[4] == b'-' && bytes[7] == b'-' && bytes[13] == b':' && bytes[16] == b':';
    if !marks || !matches!(bytes[10], b'T' | b't' | b' ') {
        return None;
    }
    let field = |from: usize, to: usize| head.get(from..to).and_then(digits);
    let civil = Civil {
        year: field(0, 4)?,
        month: field(5, 7)?,
        day: field(8, 10)?,
        hour: field(11, 13)?,
        minute: field(14, 16)?,
        second: field(17, 19)?,
    };
    let real = (1..=12).contains(&civil.month)
        && (1..=days_in_month(civil.year, civil.month)).contains(&civil.day)
        && civil.hour <= 23
        && civil.minute <= 59
        && civil.second <= 60; // a leap second is written as :60
    real.then_some((civil, &text[19..]))
}

/// What a zone designator adds to UTC, in seconds: `Z`, `+02:00`, `-0430`, `+01`.
fn zone_offset(zone: &str) -> Option<i64> {
    if zone.eq_ignore_ascii_case("z") {
        return Some(0);
    }
    let (sign, rest) = match zone.split_at_checked(1)? {
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let (hours, minutes) = match rest.len() {
        2 => (rest, "00"),
        4 => (rest.get(..2)?, rest.get(2..)?),
        5 => (rest.get(..2)?, rest.get(2..)?.strip_prefix(':')?),
        _ => return None,
    };
    let (hours, minutes) = (digits(hours)?, digits(minutes)?);
    (hours <= 23 && minutes <= 59)
        .then_some(sign * (i64::from(hours) * 3_600 + i64::from(minutes) * 60))
}

/// An ISO 8601 instant as seconds since 1970: `2024-05-01T20:15:30.123Z`.
/// Fractions of a second are dropped. With no zone written it is read as
/// UTC, which is what Heroic writes.
pub(crate) fn iso8601_to_unix(text: &str) -> Option<u64> {
    let (civil, rest) = civil(text.trim())?;
    let rest = match rest.strip_prefix(['.', ',']) {
        Some(fraction) => fraction.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => rest,
    };
    let offset = if rest.is_empty() {
        0
    } else {
        zone_offset(rest)?
    };
    u64::try_from(civil.as_utc() - offset).ok()
}

/// A local clock's reading (`2024-05-01 20:15:30`, as Python prints a
/// `datetime`) as seconds since 1970, by this machine's own time zone.
///
/// The text names no zone, so the answer is right when it was printed on
/// this machine under the zone it has now. That is the case it is for: the
/// list of games Lutris printed here a moment ago.
pub(crate) fn local_to_unix(text: &str) -> Option<u64> {
    let (civil, _) = civil(text.trim())?;
    // SAFETY: `tm` is a plain C struct of integers and one pointer (the
    // zone's name, which `mktime` does not read); all zeros is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = civil.year - 1900;
    tm.tm_mon = civil.month - 1;
    tm.tm_mday = civil.day;
    tm.tm_hour = civil.hour;
    tm.tm_min = civil.minute;
    tm.tm_sec = civil.second;
    // Summer time or not is for the zone's own rules to say.
    tm.tm_isdst = -1;
    // SAFETY: `mktime` reads the `tm` we own and writes its normalised form
    // back into it; it keeps no pointer to it.
    let seconds = unsafe { libc::mktime(&mut tm) };
    // -1 is its "cannot be represented"; no game was played before 1970.
    u64::try_from(seconds).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_days_across_leap_years_and_centuries() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(2000, 2, 29), 11_016);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2024, 5, 1), 19_844);
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2023, 2), 28);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }

    #[test]
    fn reads_the_dates_heroic_writes() {
        // JavaScript's `toISOString`.
        assert_eq!(
            iso8601_to_unix("2025-03-10T18:30:00.000Z"),
            Some(1_741_631_400)
        );
        assert_eq!(
            iso8601_to_unix("2023-01-15T09:00:00.000Z"),
            Some(1_673_773_200)
        );
        assert_eq!(iso8601_to_unix("1970-01-01T00:00:00Z"), Some(0));
        // No fraction, no zone, a space for the T, an offset: all one instant.
        assert_eq!(iso8601_to_unix("2024-05-01T20:15:30"), Some(1_714_594_530));
        assert_eq!(
            iso8601_to_unix(" 2024-05-01 20:15:30 "),
            Some(1_714_594_530)
        );
        assert_eq!(
            iso8601_to_unix("2024-05-01T22:15:30+02:00"),
            Some(1_714_594_530)
        );
        assert_eq!(
            iso8601_to_unix("2024-05-01T16:15:30.5-0400"),
            Some(1_714_594_530)
        );
        assert_eq!(
            iso8601_to_unix("2024-05-01T21:15:30+01"),
            Some(1_714_594_530)
        );
    }

    #[test]
    fn refuses_what_is_not_a_date() {
        for text in [
            "",
            "yesterday",
            "2024-05-01",
            "2024-13-01T00:00:00Z",
            "2023-02-29T00:00:00Z",
            "2024-05-01T24:00:00Z",
            "2024-05-01T20:15:30 UTC",
            "2024-05-01T20:15:30+2",
            "2024-05-01T20:15:30+99:00",
            "+024-05-01T20:15:30Z",
            "2024-05-01T20:15:3éZ",
            "1969-12-31T23:59:59Z",
        ] {
            assert_eq!(iso8601_to_unix(text), None, "{text:?}");
        }
        assert_eq!(local_to_unix("None"), None);
        assert_eq!(local_to_unix("2024-02-30 10:00:00"), None);
    }

    /// The local reading of an instant, as Lutris prints it.
    fn printed_here(seconds: i64) -> String {
        let seconds: libc::time_t = seconds;
        // SAFETY: all zeros is a valid `tm`; `localtime_r` fills the one we own.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to values we own for the whole call.
        let filled = unsafe { libc::localtime_r(&seconds, &mut tm) };
        assert!(!filled.is_null());
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }

    /// Whatever zone the tests run in, a time printed here reads back as
    /// the instant it was (mid-week instants, away from any clock change).
    #[test]
    fn a_local_time_printed_here_reads_back_as_its_instant() {
        for instant in [
            1_700_000_000_i64,
            1_714_594_530,
            1_689_170_000,
            86_400 * 365,
        ] {
            let text = printed_here(instant);
            assert_eq!(local_to_unix(&text), u64::try_from(instant).ok(), "{text}");
            // Python prints a fraction when the stamp had one.
            assert_eq!(
                local_to_unix(&format!("{text}.250000")),
                u64::try_from(instant).ok()
            );
        }
    }
}
