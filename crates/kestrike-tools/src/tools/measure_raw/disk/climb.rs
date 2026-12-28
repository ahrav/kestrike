//! `climbed` returns `Bound::Drive` only when the doubled-depth and doubled-queue trials each measure
//! less than 102 percent of the base rung's rate.

use std::time::Duration;

use super::asked::DEPTH_MAX;

const RISE_PERCENT: u128 = 102;
const PLATEAU_PERCENT: u128 = 98;
const REPEATS_MAX: u32 = 2;

pub(super) const WINDOW_RUNS: usize = 5;
pub(super) const OVERWRITE_S: u64 = 75;
/// The fifth consecutive overwrite run starts at least five minutes after the first.
const _: () = assert!((WINDOW_RUNS as u64 - 1) * OVERWRITE_S >= 300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bound {
    Drive,
    /// The limit that prevented the climb from establishing a plateau: `processors`, `depth`, both
    /// or `repeats`.
    Unsettled(&'static str),
    Cut,
}

fn rises(from: u64, to: u64) -> bool {
    u128::from(to) * 100 >= u128::from(from) * RISE_PERCENT
}

pub(super) fn climbed<E>(
    queues_max: u64,
    both_halves: impl Fn(u64) -> bool,
    mut rung: impl FnMut(u64, u64) -> Result<u64, E>,
) -> Result<Bound, E> {
    let (mut depth, mut queues, mut repeats) = (1, 1, 0);
    let mut rate = rung(depth, queues)?;
    'climb: loop {
        let mut most = 0;
        if depth < DEPTH_MAX {
            most = rung(2 * depth, queues)?;
            if rises(rate, most) {
                (depth, rate, repeats) = (2 * depth, most, 0);
                continue;
            }
        }
        let trials = if both_halves(2 * queues) { 1 } else { 2 };
        for trial in 1..=trials {
            let more = queues << trial;
            if more > queues_max {
                return Ok(Bound::Unsettled(match depth < DEPTH_MAX {
                    true => "processors",
                    false => "processors and depth",
                }));
            }
            let wider = rung(depth, more)?;
            if rises(rate, wider) {
                (queues, rate, repeats) = (more, wider, 0);
                continue 'climb;
            }
            most = most.max(wider);
        }
        let held = rung(depth, queues)?;
        if rises(held, most) {
            if repeats == REPEATS_MAX {
                return Ok(Bound::Unsettled("repeats"));
            }
            (rate, repeats) = (held, repeats + 1);
            continue;
        }
        if depth < DEPTH_MAX {
            return Ok(Bound::Drive);
        }
        let traded = rung(DEPTH_MAX / 2, 2 * queues)?;
        if rises(traded, held) {
            return Ok(Bound::Unsettled("depth"));
        }
        (depth, queues, rate, repeats) = (DEPTH_MAX / 2, 2 * queues, traded, 0);
    }
}

pub(super) fn least_in_flight(rungs: &[(u64, u64)], rate: u64) -> Option<u64> {
    let holds =
        |(_, each): &&(u64, u64)| u128::from(*each) * 100 >= u128::from(rate) * PLATEAU_PERCENT;
    rungs.iter().filter(holds).map(|(flight, _)| *flight).min()
}

/// `settled` tests the steady state of the SNIA Solid State Storage Performance Test Specification
/// 2.0.1, 2.1.24: the range of the rates is at most 20 percent of their mean, and the least-squares
/// line through them moves by at most 10 percent of it from the first to the last.
pub(super) fn settled(rates: &[u64; WINDOW_RUNS]) -> bool {
    let wide = rates.map(i128::from);
    let sum: i128 = wide.iter().sum();
    let range = wide.iter().max().zip(wide.iter().min());
    let range = range.map_or(0, |(most, least)| most - least);
    // The line's slope is `lean / 10` a run, so it moves by `4 * lean / 10` over the five.
    let lean: i128 = (-2..).zip(wide).map(|(place, rate)| place * rate).sum();
    25 * range <= sum && 20 * lean.abs() <= sum
}

/// `start` and `end` count from the start of the first run. `rates` holds each drive's bytes a
/// second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Overwrite {
    pub(super) start: Duration,
    pub(super) end: Duration,
    pub(super) rates: Vec<u64>,
}

/// `window` is the time between the first and the fifth start of the last five runs. `rates` holds
/// each drive's rates in those runs, the oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Settling {
    pub(super) settled: bool,
    pub(super) runs: usize,
    pub(super) window: Duration,
    pub(super) took: Duration,
    pub(super) rates: Vec<[u64; WINDOW_RUNS]>,
}

pub(super) fn overwritten<E>(
    (least, most): (Duration, Duration),
    mut run: impl FnMut() -> Result<Overwrite, E>,
) -> Result<Settling, E> {
    let mut runs = Vec::new();
    loop {
        runs.push(run()?);
        let Some(last) = runs.last_chunk::<WINDOW_RUNS>() else {
            continue;
        };
        let took = last[WINDOW_RUNS - 1].end;
        let drives = 0..last[0].rates.len();
        let rates: Vec<_> = drives
            .map(|at| last.each_ref().map(|run| run.rates[at]))
            .collect();
        let settled = took >= least && rates.iter().all(settled);
        if settled || took >= most {
            return Ok(Settling {
                settled,
                runs: runs.len(),
                window: last[WINDOW_RUNS - 1].start.saturating_sub(last[0].start),
                took,
                rates,
            });
        }
    }
}

#[cfg(test)]
#[path = "climb_tests.rs"]
mod tests;
