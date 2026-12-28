//! `overwritten` returns `Ok(true)` when every drive settles over the last `WINDOW_RUNS` runs, at
//! least `limits.runs_least` runs have completed, and elapsed time is at most `limits.most`. After a
//! full window, it returns `Ok(false)` if another `OVERWRITE_S` seconds would exceed that limit.

use std::time::Duration;

pub(super) const WINDOW_RUNS: usize = 5;
pub(super) const OVERWRITE_S: u64 = 75;
/// The fifth consecutive overwrite run starts at least five minutes after the first.
const _: () = assert!((WINDOW_RUNS as u64 - 1) * OVERWRITE_S >= 300);

#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub(super) runs_least: usize,
    pub(super) most: Duration,
}

/// `start` and `end` count from the start of the first run. `rates` holds each drive's bytes a
/// second.
pub(super) struct Overwrite {
    pub(super) start: Duration,
    pub(super) end: Duration,
    pub(super) rates: Vec<u64>,
}

/// `settled` accepts a window when the rate range is at most 20 percent of the mean rate and the
/// absolute change along the least-squares line from first run to last is at most 10 percent of the
/// mean rate.
pub(super) fn settled(rates: &[u64; WINDOW_RUNS]) -> bool {
    let wide = rates.map(i128::from);
    let sum: i128 = wide.iter().sum();
    let range = wide.iter().max().zip(wide.iter().min());
    let range = range.map_or(0, |(most, least)| most - least);
    // The line's slope is `lean / 10` a run, so it moves by `4 * lean / 10` over the five.
    let lean: i128 = (-2..).zip(wide).map(|(place, rate)| place * rate).sum();
    25 * range <= sum && 20 * lean.abs() <= sum
}

pub(super) fn overwritten<E>(
    limits: Limits,
    runs: &mut Vec<Overwrite>,
    mut run: impl FnMut() -> Result<Overwrite, E>,
) -> Result<bool, E> {
    loop {
        runs.push(run()?);
        let Some(last) = runs.last_chunk::<WINDOW_RUNS>() else {
            continue;
        };
        let took = last[WINDOW_RUNS - 1].end;
        let mut drives = 0..last[0].rates.len();
        let flat = drives.all(|at| settled(&last.each_ref().map(|run| run.rates[at])));
        if flat && runs.len() >= limits.runs_least && took <= limits.most {
            return Ok(true);
        }
        if took + Duration::from_secs(OVERWRITE_S) > limits.most {
            return Ok(false);
        }
    }
}

#[cfg(test)]
#[path = "settle_tests.rs"]
mod tests;
