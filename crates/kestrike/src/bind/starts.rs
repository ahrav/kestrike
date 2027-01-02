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
    /// `span` holds the longest span against `ran` over [`WINDOWS`] and against twice that by products of whole
    /// nanoseconds, so a span short of a bound by any part of one stands below it.
    #[must_use]
    pub fn span(&self, ran: Duration) -> Span {
        let windows = self.longest.as_nanos() * u128::from(WINDOWS);
        if windows >= ran.as_nanos() * 2 {
            Span::Twice
        } else if windows < ran.as_nanos() {
            Span::Below
        } else {
            Span::Between
        }
    }

    /// The time of the series is rounded up to whole milliseconds and the longest span down, so the printed time holds
    /// every start that the line counts and the printed span holds none.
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
            self.elapsed.as_nanos().div_ceil(1_000_000),
            self.starts,
            self.longest.as_millis(),
            (ran / WINDOWS).as_millis(),
            ran.as_millis(),
        )
    }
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
    // `opened` is the instant ahead of the first count, for the reported time alone: every start that the series
    // counts lies behind it. No span takes it, since a start between it and that count moves no later reading.
    let opened = elapsed();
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
        elapsed: answered.saturating_sub(opened),
        starts,
        longest,
    })
}
