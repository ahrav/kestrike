//! [`Schedule::of`] builds the tape of a workload and seed again with `measure::tape::write` and keeps what a raw
//! samples file is held to: the open section's rows for the steady span, and the classes of the load and the
//! saturation sections in the tape's order, with the workload's digest and the seed the tape is built from.
//!
//! A part of a raw samples file holds at most `bounds::COUNT_MAX` rows, and its open part holds
//! `requests_per_second * steady_s` rows: [`open_rows`] refuses a workload above that count, and
//! [`Schedule::of`] refuses it before it builds the tape.

use std::fmt;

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

impl Schedule {
    /// # Errors
    ///
    /// [`Unbuilt::Rows`] for a workload whose open part holds more rows than a part may, ahead of the tape, and
    /// [`Unbuilt::Tape`] where `seed` is none of the workload's seeds.
    ///
    /// # Panics
    ///
    /// If the tape `measure::tape::write` printed holds a line of another form than a tape's, a class above the
    /// workload's 64 among them.
    pub fn of(workload: &Workload, seed: u64) -> Result<Schedule, Unbuilt> {
        open_rows(workload)?;
        let mut bytes = Vec::new();
        tape::write(workload, seed, &mut bytes).map_err(Unbuilt::Tape)?;
        let text = std::str::from_utf8(&bytes).expect("a tape is UTF-8");
        let steady_us = u128::from(workload.steady_s()) * 1_000_000;
        let population = workload.population_objects();
        let mut schedule = Schedule {
            workload_sha256: workload.sha256().to_owned(),
            seed,
            open: Vec::new(),
            load: Vec::new(),
            saturation: Vec::new(),
        };
        let mut section = "";
        for line in text.lines().skip(1) {
            if let Some(rest) = line.strip_prefix("{\"section\":\"") {
                section = rest.split('"').next().expect("a section has a name");
                continue;
            }
            let inner = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'));
            let fields: Vec<&str> = inner.expect("a tape row is an array").split(',').collect();
            let number = |at: usize| fields[at].parse::<u64>().expect("a tape row holds numbers");
            let class = u8::try_from(number(3)).expect("a class stands below the workload's 64");
            let key = number(2);
            match section {
                "load" => schedule.load.push(class),
                "saturation" => schedule.saturation.push(class),
                "open" if u128::from(number(0)) < steady_us => schedule.open.push(Entry {
                    offset_us: number(0),
                    above: key >= population,
                    class,
                }),
                _ => {}
            }
        }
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
