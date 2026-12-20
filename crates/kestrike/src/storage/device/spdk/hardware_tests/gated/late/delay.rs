//! The cell's record of its delay on the volume, as the commands of the exercise read it.
//!
//! Invariants:
//!
//! - ONE-LINE: the record is one line `DELAY` with one JSON object of three members; text of any other shape is
//!   refused, and no member is defaulted.
//! - UTC-INSTANT: an instant is UTC text that ends in `Z`, read to the microsecond since the Unix epoch; text
//!   with an offset, with a field out of its range or of another form is refused.

use std::path::Path;

use serde::Deserialize;

use super::super::super::cell::inputs::Base;
use super::super::super::cell::state;

/// The cell's record of its delay on the volume, `cell-delay.<run>.<cycle>` of the state directory. The cell's
/// act writes its one line, `DELAY {"start": "<instant>", "latency_ms": N, "end": "<instant>"}`: each instant
/// is UTC text of the form `YYYY-MM-DDTHH:MM:SS`, an optional fraction of one to nine digits behind a point, and
/// `Z`. The instants are the delaying service's statement of its action; the commands read them against the
/// host's wall clock, and nothing holds the two clocks to each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Delayed {
    /// The stated start and end, in microseconds since the Unix epoch.
    pub(crate) start_us: u64,
    pub(crate) end_us: u64,
    pub(crate) latency_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stated {
    start: String,
    latency_ms: u64,
    end: String,
}

/// `instant_us` reads a UTC instant of the record's form into microseconds since the Unix epoch; digits of the
/// fraction past the sixth are dropped. `None` for text of another form, for a field out of its range and for a
/// year ahead of 1970.
pub(crate) fn instant_us(text: &str) -> Option<u64> {
    let stamp = text.strip_suffix('Z')?;
    let (whole, fraction) = match stamp.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (stamp, None),
    };
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let marks = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    let marked = |(at, mark): &(usize, u8)| whole.as_bytes().get(*at) == Some(mark);
    if whole.len() != 19 || !marks.iter().all(marked) {
        return None;
    }
    let number = |from: usize, to: usize| {
        let part = whole.get(from..to).filter(|part| digits(part))?;
        part.parse::<u64>().ok()
    };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let micros = match fraction {
        None => 0,
        Some(fraction) if digits(fraction) && fraction.len() <= 9 => {
            let six: String = fraction.chars().chain("000000".chars()).take(6).collect();
            six.parse::<u64>().ok()?
        }
        Some(_) => return None,
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let length = match month {
        2 => 28 + u64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if year < 1970 || !(1..=length).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // The days from 1970-01-01 to the date, counted in years that begin with March, so that a leap day ends one.
    let years = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (years / 400, years % 400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(seconds * 1_000_000 + micros)
}

impl Delayed {
    pub(crate) fn name(base: &Base) -> String {
        format!("cell-delay.{}.{}", base.run, base.cycle)
    }

    /// `parse` reads the record's text: one line of the form the cell writes, with empty lines around it passed
    /// over. `None` for a second line that is not empty, for a line that does not start `DELAY ` with one JSON
    /// object behind it, for an object with another member than the three or with one of another type, for an
    /// instant [`instant_us`] refuses, and for an end ahead of the start.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().filter(|line| !line.is_empty());
        let (line, None) = (lines.next()?, lines.next()) else {
            return None;
        };
        let object = line
            .strip_prefix("DELAY ")
            .filter(|object| object.starts_with('{'))?;
        let stated: Stated = serde_json::from_str(object).ok()?;
        let (start_us, end_us) = (instant_us(&stated.start)?, instant_us(&stated.end)?);
        (end_us >= start_us).then_some(Self {
            start_us,
            end_us,
            latency_ms: stated.latency_ms,
        })
    }

    /// `read` returns the delay's record of `base`'s run and cycle.
    ///
    /// # Errors
    ///
    /// `read` names the record where it is absent, where it cannot be read and where [`Delayed::parse`] refuses
    /// its text.
    pub(crate) fn read(dir: &Path, base: &Base) -> Result<Self, String> {
        let name = Self::name(base);
        let text =
            state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
        let text = text.ok_or_else(|| format!("{name} is absent: the cell's delay writes it"))?;
        Self::parse(&text).ok_or_else(|| format!("{name} is no record of a delay"))
    }

    /// The end plus the latency: the instant from which the delay's own statement holds no command. A command
    /// that waits for it reads the host's wall clock against it and observes no completion. `None` where the
    /// sum passes `u64`.
    pub(crate) fn quiet_us(&self) -> Option<u64> {
        self.end_us.checked_add(self.latency_ms.checked_mul(1_000)?)
    }
}
