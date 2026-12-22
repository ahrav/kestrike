use std::time::Duration;

use super::host::Host;
use super::walk::entered;

pub const WINDOWS: u32 = 300;

pub const PERIOD: Duration = Duration::from_millis(10);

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
            self.longest.as_millis(),
            (ran / WINDOWS).as_millis(),
            ran.as_millis(),
        )
    }
}

pub fn series(
    host: &Host,
    span: Duration,
    mut elapsed: impl FnMut() -> Duration,
    mut pause: impl FnMut(Duration),
) -> Option<Series> {
    let count = || Host::read(&host.proc.join("stat")).and_then(|stat| entered(&stat));
    let mut last = count()?;
    let begin = elapsed();
    let (mut quiet, mut previous) = (begin, begin);
    let (mut readings, mut starts, mut longest) = (0_u64, 0_u64, Duration::ZERO);
    while previous.saturating_sub(begin) < span {
        pause(PERIOD);
        let read = count()?;
        let now = elapsed();
        readings = readings.saturating_add(1);
        if read != last {
            longest = longest.max(previous.saturating_sub(quiet));
            starts = starts.saturating_add(read.saturating_sub(last));
            last = read;
            quiet = now;
        }
        previous = now;
    }
    Some(Series {
        readings,
        elapsed: previous.saturating_sub(begin),
        starts,
        longest: longest.max(previous.saturating_sub(quiet)),
    })
}
