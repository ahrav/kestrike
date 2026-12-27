//! A UTC calendar second as POSIX seconds, for the ISO times of an operator file, a record's
//! `LaunchTime` and a stop's transition reason. A second is admitted when `time.strptime` admits it:
//! a year from 1 to 9999, a month from 1 to 12, a day of that month, an hour to 23, a minute to 59
//! and a second to 61.
//!
//! [`days_from_civil`] and [`civil_from_days`] convert between proleptic Gregorian dates and signed
//! day offsets from the Unix epoch.

/// `posix_seconds` is the POSIX seconds of the calendar second that `text` spells as
/// `YYYY-MM-DD?HH:MM:SS`, one ASCII character standing at `?` that the caller's own pattern checks, or
/// `None` for a second the calendar lacks or a text off that layout.
pub fn posix_seconds(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let laid_out = bytes.len() == 19
        && [(4, b'-'), (7, b'-'), (13, b':'), (16, b':')]
            .iter()
            .all(|&(at, separator)| bytes[at] == separator);
    if !laid_out {
        return None;
    }
    let number = |at: usize, digits: usize| -> Option<i64> {
        let part = text.get(at..at + digits)?;
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then_some(())?;
        part.parse().ok()
    };
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    let ranged = (1..=9999).contains(&year)
        && (1..=days_in(year, month)?).contains(&day)
        && hour <= 23
        && minute <= 59
        && second <= 61;
    if !ranged {
        return None;
    }
    Some(days_from_civil(year, month, day)? * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// The days of `month` in `year`, or `None` for a month outside 1 to 12.
pub(crate) fn days_in(year: i64, month: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 if leap => Some(29),
        2 => Some(28),
        _ => None,
    }
}

/// `days_from_civil` counts days since the Unix epoch using 400-year Gregorian eras that start on 1
/// March (Hinnant, *chrono-Compatible Low-Level Date Algorithms*, `days_from_civil`). `month` runs
/// from 1 to 12 and `day` from 1 through the last day of that month. Dates before the Unix epoch
/// yield negative offsets. `days_from_civil` computes the offset in `i128`, so every `i64` year
/// converts without overflow, and returns `None` where the offset lies outside `i64`, beyond about
/// 2.5 * 10^16 years from the epoch.
pub(crate) const fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let (year, month, day) = (year as i128, month as i128, day as i128);
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    if days < i64::MIN as i128 || days > i64::MAX as i128 {
        return None;
    }
    Some(days as i64)
}

/// `civil_from_days` gives the `(year, month, day)` that lies `days` days from the Unix epoch, the
/// inverse of [`days_from_civil`] (Hinnant, `civil_from_days`). `civil_from_days` computes the date
/// in `i128`, so every `i64` offset converts, and its year, below 2.6 * 10^16 in magnitude, fits
/// `i64`.
pub(crate) const fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days as i128 + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    (year as i64, month as i64, day as i64)
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
