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
    /// The two figures a report prints, in whole milliseconds, which its `span:` line is judged on: the longest
    /// span cut down, which keeps it a lower bound on a time with no start, and the window `ran / WINDOWS`
    /// raised, which keeps it an upper bound on a window's mean length. A reader of the report finds the line
    /// by the two numbers it prints.
    fn figures(&self, ran: Duration) -> (u128, u128) {
        let window = ran.as_nanos().div_ceil(u128::from(WINDOWS) * 1_000_000);
        (self.longest.as_millis(), window)
    }

    #[must_use]
    pub fn span(&self, ran: Duration) -> Span {
        let (longest, window) = self.figures(ran);
        if longest >= window.saturating_mul(2) {
            Span::Twice
        } else if longest < window {
            Span::Below
        } else {
            Span::Between
        }
    }

    #[must_use]
    pub fn report(&self, ran: Duration) -> String {
        let span = match self.span(ran) {
            Span::Twice => "at twice the window or above",
            Span::Below => "below the window",
            Span::Between => "between the window and twice the window",
        };
        let (longest, window) = self.figures(ran);
        format!(
            "series: {} readings over {} ms, {} starts\n\
             longest span with no start: {longest} ms\n\
             window: {window} ms, the {} ms the command ran over {WINDOWS}\n\
             span: {span}\n",
            self.readings,
            self.elapsed.as_millis(),
            self.starts,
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
