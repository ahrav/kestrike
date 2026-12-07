//! `Day` represents a proleptic Gregorian date in years 1 through 9999. `Day::parse` and `Display` use the
//! ten-byte ASCII format `YYYY-MM-DD`.

use std::fmt;

use crate::text::{Piece, Text};

/// `Day` is a day of the proleptic Gregorian calendar from the first day of year 1 through [`Day::LAST`],
/// which [`Day::parse`] reads from and `Display` writes as the ten ASCII bytes `YYYY-MM-DD`. The derived
/// order compares the year, then the month, then the day, which is the order of the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    year: u16,
    month: u8,
    day: u8,
}

/// `BEFORE_MONTH` counts the days before each month in a common year.
const BEFORE_MONTH: [u16; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

impl Day {
    pub const LAST: Self = Self {
        year: 9999,
        month: 12,
        day: 31,
    };

    /// `parse` returns `None` if `text` violates the ten-byte ASCII `YYYY-MM-DD` format, specifies year 0,
    /// or gives an invalid month or day.
    pub fn parse(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let number = |digits: &[u8]| {
            digits.iter().try_fold(0u16, |sum, &digit| {
                digit
                    .is_ascii_digit()
                    .then(|| sum * 10 + u16::from(digit - b'0'))
            })
        };
        let (year, month, day) = (
            number(&bytes[0..4])?,
            number(&bytes[5..7])?,
            number(&bytes[8..10])?,
        );
        let month = u8::try_from(month)
            .ok()
            .filter(|month| (1..=12).contains(month))?;
        let day = u8::try_from(day).ok()?;
        (year >= 1 && day >= 1 && day <= days_in_month(year, month)).then_some(Self {
            year,
            month,
            day,
        })
    }

    /// `ordinal` counts the first day of year 1 as day 1.
    pub fn ordinal(self) -> u32 {
        let before = u32::from(self.year) - 1;
        let leap_day = u32::from(self.month > 2 && leap(self.year));
        before * 365 + before / 4 - before / 100
            + before / 400
            + u32::from(BEFORE_MONTH[usize::from(self.month) - 1])
            + leap_day
            + u32::from(self.day)
    }
}

fn leap(year: u16) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl Piece for Day {
    fn push_to(&self, text: &mut Text) {
        text.push_str(&self.to_string());
    }
}
