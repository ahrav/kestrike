//! Run owners share a measurement window for rows that end in it.
//!
//! A phase's window starts `lead_us` after the latest begin among its spans and ends at the earliest end.
//! Owner timestamps must share a time base for `Window::shared` to compare them. A row counts where its end
//! lies in the window.

use super::super::cell::ops::{Op, Outcome};

/// A `Span` covers one phase for one owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) begin_us: u64,
    pub(crate) end_us: u64,
}

/// The half-open interval `[begin_us, end_us)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    begin_us: u64,
    end_us: u64,
}

impl Window {
    /// Returns `None` for no spans, a begin past `u64::MAX`, or an empty window.
    pub(crate) fn shared(spans: &[Span], lead_us: u64) -> Option<Self> {
        let latest = spans.iter().map(|span| span.begin_us).max()?;
        let begin_us = latest.checked_add(lead_us)?;
        let end_us = spans.iter().map(|span| span.end_us).min()?;
        (begin_us < end_us).then_some(Self { begin_us, end_us })
    }

    fn holds(self, at_us: u64) -> bool {
        self.begin_us <= at_us && at_us < self.end_us
    }

    pub(crate) fn span_us(self) -> u64 {
        self.end_us - self.begin_us
    }

    pub(crate) fn bounds(self) -> (u64, u64) {
        (self.begin_us, self.end_us)
    }
}

/// A latency rank is `None` when no row counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Figures {
    pub(crate) count: u64,
    /// Whole rows a second, rounded down.
    pub(crate) per_second: u64,
    pub(crate) p50_us: Option<u64>,
    pub(crate) p90_us: Option<u64>,
    pub(crate) p99_us: Option<u64>,
}

/// Nearest rank: the value at rank `ceil(n * percent / 100)`, counted from 1.
fn ranked(sorted: &[u64], percent: u64) -> Option<u64> {
    let rank = (sorted.len() as u128 * u128::from(percent)).div_ceil(100);
    sorted
        .get(usize::try_from(rank).ok()?.checked_sub(1)?)
        .copied()
}

impl Figures {
    pub(crate) fn of(latencies_us: &mut [u64], window: Window) -> Self {
        latencies_us.sort_unstable();
        let count = latencies_us.len() as u64;
        let rate = u128::from(count) * 1_000_000 / u128::from(window.span_us());
        Self {
            count,
            per_second: u64::try_from(rate).unwrap_or(u64::MAX),
            p50_us: ranked(latencies_us, 50),
            p90_us: ranked(latencies_us, 90),
            p99_us: ranked(latencies_us, 99),
        }
    }
}

/// Latencies run from a row's intended time to its end. `other` counts rows with outcome `Miss`, `Refused`,
/// `Error`, or `Mismatched`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) hits_us: Vec<u64>,
    /// Hit latencies for rows of the largest size.
    pub(crate) largest_us: Vec<u64>,
    pub(crate) fills_us: Vec<u64>,
    pub(crate) other: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Read {
    pub(crate) hits: Figures,
    pub(crate) largest: Figures,
    pub(crate) fills: Figures,
    pub(crate) other: u64,
}

type Line<'l> = (u64, u64, u64, &'l str, u64, u64, &'l str);

fn word<T: Copy>(all: &[T], word: &str, of: fn(T) -> &'static str) -> Option<T> {
    all.iter().copied().find(|&one| of(one) == word)
}

impl Tally {
    /// Reads the row lines of a samples text: `[intended_us, start_us, end_us, op, key, bytes, outcome]`.
    ///
    /// # Errors
    ///
    /// `Tally::over` skips lines beginning with `{`, then reports the 1-based line number of the first invalid
    /// row. A valid row matches the row format, satisfies `end_us >= intended_us`, and is a `get` that ended
    /// `hit`, `miss`, `refused`, `error` or `mismatched`, or a `fill` that ended `acked`, `refused` or `error`.
    pub(crate) fn over(text: &str, window: Window, largest: u64) -> Result<Self, String> {
        const OPS: [Op; 2] = [Op::Get, Op::Fill];
        const OUTCOMES: [Outcome; 6] = [
            Outcome::Hit,
            Outcome::Miss,
            Outcome::Acked,
            Outcome::Refused,
            Outcome::Error,
            Outcome::Mismatched,
        ];
        let mut tally = Self::default();
        for (at, line) in text.lines().enumerate() {
            if line.starts_with('{') {
                continue;
            }
            let malformed = || format!("samples: line {} is no row", at + 1);
            let (intended_us, _, end_us, op, _, bytes, outcome): Line<'_> =
                serde_json::from_str(line).map_err(|_| malformed())?;
            let op = word(&OPS, op, Op::word).ok_or_else(malformed)?;
            let outcome = word(&OUTCOMES, outcome, Outcome::word).ok_or_else(malformed)?;
            let latency_us = end_us.checked_sub(intended_us).ok_or_else(malformed)?;
            let unserved = matches!(
                (op, outcome),
                (
                    Op::Get,
                    Outcome::Miss | Outcome::Refused | Outcome::Error | Outcome::Mismatched
                ) | (Op::Fill, Outcome::Refused | Outcome::Error)
            );
            let served = matches!(
                (op, outcome),
                (Op::Get, Outcome::Hit) | (Op::Fill, Outcome::Acked)
            );
            if !served && !unserved {
                return Err(malformed());
            }
            if !window.holds(end_us) {
                continue;
            }
            match (op, outcome) {
                (Op::Get, Outcome::Hit) => {
                    tally.hits_us.push(latency_us);
                    if bytes == largest {
                        tally.largest_us.push(latency_us);
                    }
                }
                (Op::Fill, Outcome::Acked) => tally.fills_us.push(latency_us),
                _ => tally.other += 1,
            }
        }
        Ok(tally)
    }

    pub(crate) fn joined(parts: &[Self]) -> Self {
        let mut all = Self::default();
        for part in parts {
            all.hits_us.extend_from_slice(&part.hits_us);
            all.largest_us.extend_from_slice(&part.largest_us);
            all.fills_us.extend_from_slice(&part.fills_us);
            all.other += part.other;
        }
        all
    }

    pub(crate) fn read(&mut self, window: Window) -> Read {
        Read {
            hits: Figures::of(&mut self.hits_us, window),
            largest: Figures::of(&mut self.largest_us, window),
            fills: Figures::of(&mut self.fills_us, window),
            other: self.other,
        }
    }
}
