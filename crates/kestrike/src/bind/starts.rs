use std::io;
use std::time::Duration;

use super::host::Host;
use super::walk::{CLOSINGS, ENTRY, entered, slept};

pub const WINDOWS: u32 = 300;

const _: () = assert!(WINDOWS as usize == CLOSINGS);

pub const PERIOD: Duration = Duration::from_millis(10);

pub const LEAST_RAN: Duration = ENTRY.saturating_mul(WINDOWS);

pub const STAT_BYTES: u64 = 16 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Series {
    pub readings: u64,
    pub elapsed: Duration,
    pub starts: u64,
    pub longest: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Span {
    Twice,
    Below,
    Between,
}

#[derive(Debug)]
pub enum Lost {
    /// The initial count lookup failed.
    Unread,
    /// A later count lookup failed. The payload counts successful readings after the initial lookup.
    Count(u64),
    /// The wait before a reading failed. The payload is its error.
    Pause(io::Error),
}

impl Series {
    #[must_use]
    pub fn span(&self, ran: Duration) -> Span {
        let window = ran / WINDOWS;
        if self.longest >= window.saturating_mul(2) {
            Span::Twice
        } else if self.longest < window {
            Span::Below
        } else {
            Span::Between
        }
    }

    /// The series' four lines. The longest span, the window and the time
    /// the command ran print in milliseconds as [`span`](Self::span)
    /// compares them: the whole milliseconds and, where the value holds a
    /// part of one, a point and that part to its last digit that is not 0
    /// (`millis`). So the span and the window that stand in the report
    /// decide its `span:` line, and the window is the printed time over
    /// [`WINDOWS`], cut to a whole nanosecond. The series' length is
    /// compared with nothing and prints in whole milliseconds.
    #[must_use]
    pub fn report(&self, ran: Duration) -> String {
        let span = match self.span(ran) {
            Span::Twice => "at twice the window or above",
            Span::Below => "below the window",
            Span::Between => "between the window and twice the window",
        };
        format!(
            "series: {} readings over {} ms, {} starts\n\
             longest span with no start: {} ms\n\
             window: {} ms, the {} ms the command ran over {WINDOWS}\n\
             span: {span}\n",
            self.readings,
            self.elapsed.as_millis(),
            self.starts,
            millis(self.longest),
            millis(ran / WINDOWS),
            millis(ran),
        )
    }
}

/// `span` in milliseconds with no digit dropped: its whole milliseconds
/// and, where it holds a part of one, a point and that part's nanoseconds
/// as six digits less the zeros at their end. A `Duration` counts whole
/// nanoseconds, so two spans print the same number only where they are
/// equal, and a span of whole milliseconds prints those alone.
fn millis(span: Duration) -> String {
    let part = span.subsec_nanos() % 1_000_000;
    if part == 0 {
        return span.as_millis().to_string();
    }
    let part = format!("{part:06}");
    format!("{}.{}", span.as_millis(), part.trim_end_matches('0'))
}

pub fn pause(span: Duration) -> io::Result<()> {
    slept(span)
}

/// # Errors
///
/// `series` returns [`Lost::Unread`] if the initial count lookup fails and [`Lost::Count`] if a later lookup
/// fails. It returns [`Lost::Pause`] if `pause` fails.
pub fn series(
    host: &Host,
    span: Duration,
    mut elapsed: impl FnMut() -> Duration,
    mut pause: impl FnMut(Duration) -> io::Result<()>,
) -> Result<Series, Lost> {
    let stat = host.proc.join("stat");
    let count = || {
        let stat = host.kernel(&stat).ok()?;
        entered(&Host::read_within(stat, STAT_BYTES)?)
    };
    let mut last = count().ok_or(Lost::Unread)?;
    let begin = elapsed();
    // `quiet` is the instant after the reading that first returned `last`. A span ends at `asked`, the instant
    // before a later reading that returned `last` again. The span includes time spent on intervening readings.
    let (mut quiet, mut asked, mut answered) = (begin, begin, begin);
    let (mut readings, mut starts, mut longest) = (0_u64, 0_u64, Duration::ZERO);
    while asked.saturating_sub(begin) < span {
        pause(PERIOD).map_err(Lost::Pause)?;
        asked = elapsed();
        let read = count().ok_or(Lost::Count(readings))?;
        answered = elapsed();
        readings = readings.saturating_add(1);
        if read == last {
            longest = longest.max(asked.saturating_sub(quiet));
        } else {
            starts = starts.saturating_add(read.saturating_sub(last));
            last = read;
            quiet = answered;
        }
    }
    Ok(Series {
        readings,
        elapsed: answered.saturating_sub(begin),
        starts,
        longest,
    })
}
