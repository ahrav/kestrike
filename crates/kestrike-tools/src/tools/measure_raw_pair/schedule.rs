//! [`Schedule::of`] builds the tape of a workload and seed again with `measure::tape::write` and keeps what a raw
//! samples file is held to: the open section's rows for the steady span, and the classes of the load and the
//! saturation sections in the tape's order, with the workload's digest and the seed the tape is built from.
//!
//! A part of a raw samples file holds at most `bounds::COUNT_MAX` rows, and its open part holds
//! `requests_per_second * steady_s` rows: [`open_rows`] refuses a workload above that count, and
//! [`Schedule::of`] refuses it before it builds the tape.
//!
//! A schedule holds 16 bytes for each open row of the steady span, and a byte for each object of the population
//! in each of the two other sections. The tape's text is held a line at a time, and a row of the open section
//! behind the steady span is read and dropped.

use std::fmt;
use std::io::{self, Write};

use crate::measure::bounds::COUNT_MAX;
use crate::measure::tape::{self, TapeError};
use crate::measure::workload::Workload;

/// One row of the open section: its offset from the part's begin, whether its key stands above the population
/// (a write on the volume, a fill on the wire) and its class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub offset_us: u64,
    pub above: bool,
    pub class: u8,
}

/// The rows a raw samples file follows, with the digest of their workload and the seed of their tape. `open`
/// holds the open section's first `rate * steady_s` rows; `load` and `saturation` hold each row's class, one row
/// for each object of the population, so neither is empty. [`Schedule::of`] alone builds one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    workload_sha256: String,
    seed: u64,
    open: Vec<Entry>,
    load: Vec<u8>,
    saturation: Vec<u8>,
}

/// Why no schedule is built.
#[derive(Debug)]
pub enum Unbuilt {
    /// The workload's open part holds this many rows, more than the `bounds::COUNT_MAX` of a part.
    Rows(u64),
    /// What `measure::tape::write` returned: [`TapeError::Seed`] for a seed that is none of the workload's.
    Tape(TapeError),
}

impl fmt::Display for Unbuilt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unbuilt::Rows(rows) => write!(
                f,
                "the open part holds {rows} rows, requests_per_second times steady_s, and a part of a raw \
                 samples file holds at most {COUNT_MAX}"
            ),
            Unbuilt::Tape(TapeError::Seed) => write!(f, "the seed is none of the workload's seeds"),
            Unbuilt::Tape(TapeError::Write(error)) => write!(f, "the tape is not written: {error}"),
        }
    }
}

/// The rows of the open part of `workload`: `requests_per_second * steady_s`, which the workload reader's
/// bounds keep inside `u64`.
///
/// # Errors
///
/// [`Unbuilt::Rows`] where a part of a raw samples file holds fewer rows than that.
pub fn open_rows(workload: &Workload) -> Result<u64, Unbuilt> {
    open_rows_within(workload, COUNT_MAX)
}

/// [`open_rows`] with `cap` as the most rows a part holds.
fn open_rows_within(workload: &Workload, cap: u64) -> Result<u64, Unbuilt> {
    let rows = workload.requests_per_second() * workload.steady_s();
    match rows <= cap {
        true => Ok(rows),
        false => Err(Unbuilt::Rows(rows)),
    }
}

/// A section of a tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Load,
    Open,
    Saturation,
}

/// One row of a tape: its offset, which a row of the open section alone holds, its key and its class.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    offset_us: Option<u64>,
    key: u64,
    class: u8,
}

/// What a line of a tape behind its header is: the opening of a section, or a row.
#[derive(Debug, PartialEq, Eq)]
enum Line {
    Opens(Section),
    Row(Row),
}

/// Reads `text`, one line of a tape behind its header, where `within` is the section the lines before it
/// opened. The line opens a section, or is a row of `within` in the tape's form: `[null,"fill",key,class,1]` in
/// `load`, `[offset,"get",key,class,1]` in `open` and `[null,"get",key,class,1]` in `saturation`, each number
/// in digits alone.
///
/// # Errors
///
/// What the line holds where it has another form: a section of another name; a row ahead of the first section;
/// a line that is no array; fewer or more members than five; an offset, a key or a class that is no number
/// where a tape holds one; an offset in another section than `open`; another operation than the section's; a
/// class above `u8::MAX`; and another last member than 1.
fn line(text: &str, within: Option<Section>) -> Result<Line, String> {
    if let Some(rest) = text.strip_prefix("{\"section\":\"") {
        return match rest.split('"').next() {
            Some("load") => Ok(Line::Opens(Section::Load)),
            Some("open") => Ok(Line::Opens(Section::Open)),
            Some("saturation") => Ok(Line::Opens(Section::Saturation)),
            _ => Err("opens a section of another name than load, open and saturation".to_owned()),
        };
    }
    let section = within.ok_or("stands ahead of the tape's first section")?;
    let inner = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'));
    let mut fields = inner.ok_or("is no row of a tape")?.split(',');
    let mut field = || fields.next().ok_or("holds fewer members than a row's five");
    let (offset, op, key, class, last) = (field()?, field()?, field()?, field()?, field()?);
    if fields.next().is_some() {
        return Err("holds more members than a row's five".to_owned());
    }
    let number = |text: &str, what: &str| {
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        let read = digits.then(|| text.parse::<u64>().ok()).flatten();
        read.ok_or(format!("holds {what} that is no number"))
    };
    let (offset_us, operation) = match section {
        Section::Open => (Some(number(offset, "an offset")?), "\"get\""),
        Section::Load if offset == "null" => (None, "\"fill\""),
        Section::Saturation if offset == "null" => (None, "\"get\""),
        _ => return Err("holds an offset outside the open section".to_owned()),
    };
    if op != operation {
        return Err(format!(
            "holds another operation than its section's {operation}"
        ));
    }
    let (key, class) = (number(key, "a key")?, number(class, "a class")?);
    let class =
        u8::try_from(class).map_err(|_| format!("holds the class {class}, above {}", u8::MAX))?;
    if last != "1" {
        return Err("holds another last member than 1".to_owned());
    }
    Ok(Line::Row(Row {
        offset_us,
        key,
        class,
    }))
}

/// A writer that hands `take` each line written to it, without its line feed. A line may arrive over several
/// writes, and one write may hold several lines; the writer holds one line at a time.
struct ByLine<F: FnMut(&str)> {
    line: Vec<u8>,
    take: F,
}

impl<F: FnMut(&str)> Write for ByLine<F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.line.extend_from_slice(piece);
            if self.line.last() == Some(&b'\n') {
                self.line.pop();
                (self.take)(std::str::from_utf8(&self.line).expect("a tape is UTF-8"));
                self.line.clear();
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Schedule {
    /// Builds the schedule as `measure::tape::write` prints the tape, a line at a time: it holds the rows it
    /// keeps and one line of the tape's text.
    ///
    /// # Errors
    ///
    /// [`Unbuilt::Tape`] with [`TapeError::Seed`] where `seed` is none of the workload's seeds, whatever the
    /// workload's count of rows, and [`Unbuilt::Rows`] for a workload whose open part holds more rows than a
    /// part may. Both stand ahead of the tape: no line of it is printed.
    ///
    /// # Panics
    ///
    /// If the tape `measure::tape::write` printed holds, behind its header, a line of another form than a
    /// tape's: a section of another name, a row that is no array of five members, a member that is no number
    /// where a tape holds one, or a class above `u8::MAX`. A workload holds 64 classes at most, so `write`
    /// prints the classes 0 to 63.
    pub fn of(workload: &Workload, seed: u64) -> Result<Schedule, Unbuilt> {
        Self::of_within(workload, seed, COUNT_MAX)
    }

    /// [`of`](Self::of) with `cap` as the most rows a part holds.
    fn of_within(workload: &Workload, seed: u64, cap: u64) -> Result<Schedule, Unbuilt> {
        if !workload.seeds().contains(&seed) {
            return Err(Unbuilt::Tape(TapeError::Seed));
        }
        open_rows_within(workload, cap)?;
        Self::printed(workload, seed, |mut out| {
            tape::write(workload, seed, &mut out)
        })
    }

    /// Builds the schedule of `workload` and `seed` from the tape `print` writes, a line at a time. The tape's
    /// first line is its header, which names what `workload` and `seed` name, and is not read.
    ///
    /// # Errors
    ///
    /// What `print` returns.
    ///
    /// # Panics
    ///
    /// If a line behind the header has another form than a tape's, with what [`line`] says of it.
    fn printed(
        workload: &Workload,
        seed: u64,
        print: impl FnOnce(&mut dyn Write) -> Result<(), TapeError>,
    ) -> Result<Schedule, Unbuilt> {
        let steady_us = workload.steady_s() * 1_000_000;
        let population = workload.population_objects();
        let mut schedule = Schedule {
            workload_sha256: workload.sha256().to_owned(),
            seed,
            open: Vec::new(),
            load: Vec::new(),
            saturation: Vec::new(),
        };
        let (mut header, mut within) = (true, None);
        let take = |text: &str| {
            if std::mem::take(&mut header) {
                return;
            }
            match line(text, within) {
                Ok(Line::Opens(section)) => within = Some(section),
                Ok(Line::Row(row)) => match (within, row.offset_us) {
                    (Some(Section::Load), _) => schedule.load.push(row.class),
                    (Some(Section::Saturation), _) => schedule.saturation.push(row.class),
                    (_, Some(offset_us)) if offset_us < steady_us => schedule.open.push(Entry {
                        offset_us,
                        above: row.key >= population,
                        class: row.class,
                    }),
                    _ => {}
                },
                Err(fault) => panic!("a line of the tape {fault}: {text}"),
            }
        };
        let mut sink = ByLine {
            line: Vec::new(),
            take,
        };
        print(&mut sink).map_err(Unbuilt::Tape)?;
        Ok(schedule)
    }

    pub fn workload_sha256(&self) -> &str {
        &self.workload_sha256
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn open(&self) -> &[Entry] {
        &self.open
    }

    pub fn load(&self) -> &[u8] {
        &self.load
    }

    pub fn saturation(&self) -> &[u8] {
        &self.saturation
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
