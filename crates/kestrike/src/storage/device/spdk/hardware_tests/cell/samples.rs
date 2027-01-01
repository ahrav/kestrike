//! The writer starts the file with one header line. [`Samples::begin`] writes a phase's opening line. [`Samples::rows`] writes staged rows and leaves the phase open. [`Samples::end`] or [`Samples::end_compared`] writes the closing line. If the run cuts an open phase, the file ends with that phase's opening line and any rows already written, and [`Samples::whole`] returns `false`.

use std::fmt::Write as _;

use serde_json::Value;

use super::ops::{Compared, Op, Outcome};
use super::owner::Cut;
use super::tape::Header;
use super::timed::Sample;

const SAMPLES_FORM: u64 = 1;

/// `FILE_LIMIT` counts all bytes in a samples file, including line feeds.
pub(crate) const FILE_LIMIT: u64 = 8 << 30;

/// `LINE_LIMIT` bounds the bytes of a line before its line feed.
pub(crate) const LINE_LIMIT: usize = 4096;

/// `ROW_MAX` allows 20 digits for each timestamp, key, and byte count, the longest `Op` and `Outcome` words, and 13 bytes for punctuation and the line feed.
const ROW_MAX: usize = 5 * 20 + "invalidate".len() + "mismatched".len() + 13;
const _: () = assert!(ROW_MAX <= LINE_LIMIT);

const OPENING_MAX: usize =
    "{\"phase\":\"saturation\",\"begin_us\":,\"command_us\":}\n".len() + 2 * 20;

/// `Samples` bounds the output to `limit` bytes, including line feeds.
pub(crate) struct Samples {
    text: String,
    open: Option<&'static str>,
    staged: Vec<Sample>,
    bytes: u64,
    limit: u64,
    begun: Begun,
    flushed: Vec<u64>,
    keys_lost: bool,
    spans: Vec<Spanned>,
    compare_ns: Option<u64>,
    mismatched: u64,
    /// The runner gave the store of staged rows its room for the phase that is open or opens next.
    roomed: bool,
    /// The growths of the store inside the open phase, behind the room it was given.
    grown: u64,
    /// Each closed phase whose store grew behind its room, with the count of its growths, in execution order.
    grew: Vec<(&'static str, u64)>,
    /// Each phase that began behind a room, with the rows its store held room for at its begin.
    #[cfg(test)]
    rooms: Vec<(&'static str, usize)>,
}

#[derive(Default)]
struct Begun {
    begin_us: u64,
    hit_bytes: u64,
}

/// For get hits in the phase, `hit_bytes` sums `sample.bytes`, saturating at `u64::MAX`. [`Samples::end_compared`] sets `compared_bytes` to `Some(total)` only when every flush of the phase retained its hit keys, every get hit supplies a size, and the sum of those sizes fits `u64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Spanned {
    pub(crate) phase: &'static str,
    pub(crate) begin_us: u64,
    pub(crate) end_us: u64,
    pub(crate) hit_bytes: u64,
    pub(crate) compared_bytes: Option<u64>,
}

/// `HitSize` returns the byte count the read path compares on a hit for the given key, or `None` if the size is unknown.
pub(crate) type HitSize<'s> = &'s dyn Fn(u64) -> Option<u64>;

enum Hits<'s> {
    Kept,
    Sized(HitSize<'s>),
    Passed,
}

/// The rows the samples form holds: a get of `steady`, `saturation` or `restart` that ended `hit`, `miss`, `refused`, `error` or `mismatched`, and a fill of any phase that ended `acked`, `refused` or `error`.
fn listed(phase: Option<&str>, op: Op, outcome: Outcome) -> bool {
    use Outcome::{Acked, Error, Hit, Mismatched, Miss, Refused};
    match (phase, op, outcome) {
        (None, ..) | (Some("load" | "refill"), Op::Get, _) => false,
        (_, Op::Get, Hit | Miss | Refused | Error | Mismatched) => true,
        (_, Op::Fill, Acked | Refused | Error) => true,
        _ => false,
    }
}

pub(crate) fn header_line(header: &Header, run: &str) -> String {
    format!(
        "{{\"form\":{SAMPLES_FORM},\"kind\":{},\"seed\":{},\"workload_sha256\":{},\"run\":{}}}",
        Value::from(header.kind.as_str()),
        header.seed,
        Value::from(header.workload_sha256.as_str()),
        Value::from(run)
    )
}

pub(crate) fn unwritten(cut: Cut, written: Result<(), Cut>) -> Cut {
    match written {
        Ok(()) => cut,
        Err(rows) => Cut {
            what: format!("{}; {}", cut.what, rows.what),
            unproven: cut.unproven || rows.unproven,
        },
    }
}

fn digits(value: u64) -> u64 {
    u64::from(value.checked_ilog10().unwrap_or(0)) + 1
}

/// `row_bytes` includes the terminating line feed.
pub(crate) fn row_bytes(sample: &Sample) -> u64 {
    let numbers = [
        sample.intended_us,
        sample.start_us,
        sample.end_us,
        sample.key,
        sample.bytes,
    ];
    let words = sample.op.word().len() + sample.outcome.word().len();
    numbers.into_iter().map(digits).sum::<u64>() + words as u64 + 13
}

impl Samples {
    pub(crate) fn bounded(limit: u64) -> Self {
        Self {
            text: String::new(),
            open: None,
            staged: Vec::new(),
            bytes: 0,
            limit,
            begun: Begun::default(),
            flushed: Vec::new(),
            keys_lost: false,
            spans: Vec::new(),
            compare_ns: None,
            mismatched: 0,
            roomed: false,
            grown: 0,
            grew: Vec::new(),
            #[cfg(test)]
            rooms: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn rooms(&self) -> &[(&'static str, usize)] {
        &self.rooms
    }

    /// `roomed` gives the store of staged rows room for the `rows` rows of the next phase, ahead of the phase's span. Inside the span a growth of the store copies every staged row on the owner's thread, and the owner stands still for that copy. Where the room cannot be reserved the phase runs on, and each growth inside it counts as behind a room that was given.
    pub(crate) fn roomed(&mut self, rows: u64) {
        let rows = usize::try_from(rows).unwrap_or(usize::MAX);
        let _ = (self.staged).try_reserve_exact(rows.saturating_sub(self.staged.len()));
        self.roomed = true;
    }

    /// The phases whose store of staged rows grew inside their span behind the room that [`Samples::roomed`] gave, each with the count of its growths, in execution order. A phase that no room was given counts none.
    pub(crate) fn grown(&self) -> Vec<(&'static str, u64)> {
        let open = (self.open.filter(|_| self.grown > 0)).map(|phase| (phase, self.grown));
        self.grew.iter().copied().chain(open).collect()
    }

    /// `shed` frees the text and the rows of a whole run and keeps what a record reads of its samples behind that: the phases whose store grew.
    pub(crate) fn shed(&self) -> Self {
        Self {
            grew: self.grown(),
            ..Self::bounded(0)
        }
    }

    fn fits(&self, bytes: u64) -> Result<u64, Cut> {
        match self.bytes.checked_add(bytes) {
            Some(total) if total <= self.limit => Ok(total),
            _ => Err(Cut::new(format!(
                "samples: the file would pass {} bytes",
                self.limit
            ))),
        }
    }

    fn room(&self, line: usize) -> Result<u64, Cut> {
        if line > LINE_LIMIT {
            return Err(Cut::new(format!(
                "samples: a line above {LINE_LIMIT} bytes"
            )));
        }
        self.fits(line as u64 + 1)
    }

    fn line(&mut self, line: &str) -> Result<(), Cut> {
        let total = self.room(line.len())?;
        let short = |_| Cut::new("samples: no memory for a line");
        self.text.try_reserve(line.len() + 1).map_err(short)?;
        self.bytes = total;
        self.text.push_str(line);
        self.text.push('\n');
        Ok(())
    }

    /// `header` writes line 1 and leaves the text empty on `Err`.
    pub(crate) fn header(&mut self, header: &Header, run: &str) -> Result<(), Cut> {
        debug_assert!(self.text.is_empty());
        if self.limit > FILE_LIMIT {
            return Err(Cut::new(format!(
                "samples: a limit above {FILE_LIMIT} bytes"
            )));
        }
        if run.len() > LINE_LIMIT {
            return Err(Cut::new(format!(
                "samples: a line above {LINE_LIMIT} bytes"
            )));
        }
        self.line(&header_line(header, run))
    }

    /// The caller must keep at most one phase open at a time.
    pub(crate) fn begin(
        &mut self,
        phase: &'static str,
        begin_us: u64,
        command_us: Option<u64>,
    ) -> Result<(), Cut> {
        debug_assert!(self.open.is_none());
        let mut line = format!("{{\"phase\":\"{phase}\",\"begin_us\":{begin_us}");
        if let Some(command_us) = command_us {
            let _ = write!(line, ",\"command_us\":{command_us}");
        }
        line.push('}');
        self.line(&line)?;
        self.open = Some(phase);
        self.grown = 0;
        #[cfg(test)]
        if self.roomed {
            self.rooms.push((phase, self.staged.capacity()));
        }
        self.flushed.clear();
        self.keys_lost = false;
        self.begun = Begun {
            begin_us,
            hit_bytes: 0,
        };
        Ok(())
    }

    pub(crate) fn take(&mut self, sample: Sample) -> Result<(), Cut> {
        let (op, outcome) = (sample.op, sample.outcome);
        if !listed(self.open, op, outcome) {
            let (op, outcome) = (op.word(), outcome.word());
            let phase = self.open.unwrap_or("no phase");
            return Err(Cut::new(format!(
                "samples: a row of {op} {outcome} under {phase}"
            )));
        }
        let total = self.fits(row_bytes(&sample))?;
        let short = |_| Cut::new("samples: no memory for a row");
        if self.roomed && self.staged.len() == self.staged.capacity() {
            self.grown = self.grown.saturating_add(1);
        }
        self.staged.try_reserve(1).map_err(short)?;
        self.bytes = total;
        self.staged.push(sample);
        self.mismatched += u64::from(outcome == Outcome::Mismatched);
        Ok(())
    }

    pub(crate) fn mismatched(&self) -> u64 {
        self.mismatched
    }

    #[cfg(test)]
    pub(crate) fn text_capacity(&self) -> usize {
        self.text.capacity()
    }

    #[cfg(test)]
    pub(crate) fn staged_bytes(&self) -> usize {
        self.staged.capacity() * std::mem::size_of::<Sample>()
    }

    #[cfg(test)]
    pub(crate) fn kept_keys_capacity(&self) -> usize {
        self.flushed.capacity()
    }

    pub(crate) fn rows(&mut self) -> Result<(), Cut> {
        let hits = match self.open {
            Some(_) => Hits::Kept,
            None => Hits::Passed,
        };
        self.rows_and(0, hits).map(drop)
    }

    fn rows_and(&mut self, closing: usize, hits: Hits<'_>) -> Result<Option<u64>, Cut> {
        let owed = (self.bytes as usize).saturating_sub(self.text.len());
        let short = |_| Cut::new("samples: no memory for the rows");
        let reserved = owed.saturating_add(closing);
        self.text.try_reserve(reserved).map_err(short)?;
        let hit = |sample: &Sample| (sample.op, sample.outcome) == (Op::Get, Outcome::Hit);
        let sum = |sum: Option<u64>, size: Option<u64>| sum?.checked_add(size?);
        let mut compared = match hits {
            Hits::Sized(size) if !self.keys_lost => {
                (self.flushed.iter()).try_fold(0u64, |all, &key| all.checked_add(size(key)?))
            }
            Hits::Sized(_) | Hits::Kept | Hits::Passed => None,
        };
        let staged = std::mem::take(&mut self.staged);
        for sample in &staged {
            if hit(sample) {
                self.begun.hit_bytes = self.begun.hit_bytes.saturating_add(sample.bytes);
                if let Hits::Sized(size) = hits {
                    compared = sum(compared, size(sample.key));
                }
            }
            let _ = writeln!(
                self.text,
                "[{},{},{},\"{}\",{},{},\"{}\"]",
                sample.intended_us,
                sample.start_us,
                sample.end_us,
                sample.op.word(),
                sample.key,
                sample.bytes,
                sample.outcome.word()
            );
        }
        debug_assert_eq!(self.text.len() as u64, self.bytes);
        if matches!(hits, Hits::Kept) {
            let keys = staged.iter().filter(|sample| hit(sample));
            match self.flushed.try_reserve(keys.clone().count()) {
                Ok(()) => self.flushed.extend(keys.map(|sample| sample.key)),
                Err(_) => self.keys_lost = true,
            }
        }
        Ok(compared)
    }

    pub(crate) fn end(&mut self, end_us: u64) -> Result<(), Cut> {
        self.ended(end_us, None)
    }

    /// `end_compared` pushes a [`Spanned`] only when it successfully closes an open phase. Under the conditions [`Spanned`] specifies, `compared_bytes` is `Some` of the sum of `size(key)` over all get hits in that phase, including staged hits and hits [`Samples::rows`] wrote during the phase. Otherwise, `compared_bytes` is `None`. Between phases, `end_compared` flushes staged rows through [`Samples::rows`].
    pub(crate) fn end_compared(&mut self, end_us: u64, size: HitSize<'_>) -> Result<(), Cut> {
        self.ended(end_us, Some(size))
    }

    fn ended(&mut self, end_us: u64, size: Option<HitSize<'_>>) -> Result<(), Cut> {
        let Some(phase) = self.open else {
            return self.rows();
        };
        let line = format!("{{\"phase\":\"{phase}\",\"end_us\":{end_us}}}");
        let fitting = self.fits(line.len() as u64 + 1);
        if let Err(cut) = fitting.and_then(|_| self.room(line.len())) {
            return Err(unwritten(cut, self.rows()));
        }
        let hits = size.map_or(Hits::Passed, Hits::Sized);
        let compared_bytes = self.rows_and(line.len() + 1 + OPENING_MAX, hits)?;
        self.line(&line)?;
        self.open = None;
        if self.grown > 0 {
            self.grew.push((phase, self.grown));
        }
        (self.roomed, self.grown) = (false, 0);
        self.flushed.clear();
        self.keys_lost = false;
        self.spans.push(Spanned {
            phase,
            begin_us: self.begun.begin_us,
            end_us,
            hit_bytes: self.begun.hit_bytes,
            compared_bytes,
        });
        Ok(())
    }

    pub(crate) fn end_counted(&mut self, end_us: u64, compared: Compared) -> Result<(), Cut> {
        if self.open != Some("saturation") {
            return Err(Cut::new("samples: a counted close outside the saturation"));
        }
        self.ended(end_us, None)?;
        if let Some(span) = self.spans.last_mut() {
            span.compared_bytes = Some(compared.bytes);
            self.compare_ns = compared.ns;
        }
        Ok(())
    }

    pub(crate) fn compare_ns(&self) -> Option<u64> {
        self.compare_ns
    }

    pub(crate) fn spanned(&self, phase: &str) -> Option<&Spanned> {
        self.spans.iter().find(|span| span.phase == phase)
    }

    pub(crate) fn whole(&self) -> bool {
        self.open.is_none()
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn taken_text(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}
