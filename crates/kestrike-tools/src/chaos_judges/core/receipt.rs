//! Run and receipt timestamps use whole seconds in UTC.

use std::time::{SystemTime, UNIX_EPOCH};

/// `stamp_at` formats `seconds` since the Unix epoch as a UTC timestamp using the proleptic
/// Gregorian calendar (Hinnant, *chrono-Compatible Low-Level Date Algorithms*, `civil_from_days`).
pub fn stamp_at(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3_600, rest % 3_600 / 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

pub fn stamp_now() -> String {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    stamp_at(elapsed.map_or(0, |elapsed| elapsed.as_secs()))
}
