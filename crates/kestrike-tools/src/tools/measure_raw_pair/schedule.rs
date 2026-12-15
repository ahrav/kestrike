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
#[derive(Clone, Copy)]
enum Section {
    Load,
    Open,
    Saturation,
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
    /// If the tape `measure::tape::write` printed holds a line of another form than a tape's: a section of
    /// another name, a row that is no array of five members, a member that is no number where a tape holds one,
    /// or a class above `u8::MAX`. A workload holds 64 classes at most, so `write` prints the classes 0 to 63.
    pub fn of(workload: &Workload, seed: u64) -> Result<Schedule, Unbuilt> {
        Self::of_within(workload, seed, COUNT_MAX)
    }

    /// [`of`](Self::of) with `cap` as the most rows a part holds.
    fn of_within(workload: &Workload, seed: u64, cap: u64) -> Result<Schedule, Unbuilt> {
        if !workload.seeds().contains(&seed) {
            return Err(Unbuilt::Tape(TapeError::Seed));
        }
        open_rows_within(workload, cap)?;
        let steady_us = workload.steady_s() * 1_000_000;
        let population = workload.population_objects();
        let mut schedule = Schedule {
            workload_sha256: workload.sha256().to_owned(),
            seed,
            open: Vec::new(),
            load: Vec::new(),
            saturation: Vec::new(),
        };
        let mut section = None;
        let take = |line: &str| {
            if let Some(rest) = line.strip_prefix("{\"section\":\"") {
                section = Some(match rest.split('"').next() {
                    Some("load") => Section::Load,
                    Some("open") => Section::Open,
                    Some("saturation") => Section::Saturation,
                    _ => panic!("a tape holds the sections load, open and saturation"),
                });
                return;
            }
            // The tape's header stands ahead of its first section.
            let Some(section) = section else {
                return;
            };
            let inner = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'));
            let mut fields = inner.expect("a tape row is an array").split(',');
            let mut field = || fields.next().expect("a tape row holds five members");
            let (offset, _, key, class) = (field(), field(), field(), field());
            let number = |text: &str| text.parse::<u64>().expect("a tape row holds numbers");
            let class = u8::try_from(number(class)).expect("a class fits a byte");
            match section {
                Section::Load => schedule.load.push(class),
                Section::Saturation => schedule.saturation.push(class),
                Section::Open => {
                    let offset_us = number(offset);
                    if offset_us < steady_us {
                        schedule.open.push(Entry {
                            offset_us,
                            above: number(key) >= population,
                            class,
                        });
                    }
                }
            }
        };
        let mut sink = ByLine {
            line: Vec::new(),
            take,
        };
        tape::write(workload, seed, &mut sink).map_err(Unbuilt::Tape)?;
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
