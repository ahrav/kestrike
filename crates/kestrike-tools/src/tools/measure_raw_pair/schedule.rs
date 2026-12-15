//! [`Schedule::of`] builds the tape of a workload and seed again with `measure::tape::write` and keeps what a raw
//! samples file is held to: the open section's rows for the steady span, and the classes of the load and the
//! saturation sections in the tape's order.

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

/// The rows a raw samples file follows. `open` holds the open section's first `rate * steady_s` rows; `load` and
/// `saturation` hold each row's class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub open: Vec<Entry>,
    pub load: Vec<u8>,
    pub saturation: Vec<u8>,
}

impl Schedule {
    /// # Errors
    ///
    /// [`TapeError::Seed`] where `seed` is none of the workload's seeds.
    ///
    /// # Panics
    ///
    /// If the tape `measure::tape::write` printed holds a line of another form than a tape's, a class above the
    /// workload's 64 among them.
    pub fn of(workload: &Workload, seed: u64) -> Result<Schedule, TapeError> {
        let mut bytes = Vec::new();
        tape::write(workload, seed, &mut bytes)?;
        let text = std::str::from_utf8(&bytes).expect("a tape is UTF-8");
        let steady_us = u128::from(workload.steady_s()) * 1_000_000;
        let population = workload.population_objects();
        let mut schedule = Schedule {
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
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
