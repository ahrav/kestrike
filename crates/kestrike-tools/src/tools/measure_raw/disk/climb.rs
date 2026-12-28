//! `climbed` returns `Bound::Drive` only when the doubled-depth and doubled-queue trials each measure
//! less than 102 percent of the base rung's rate.

use std::time::Duration;

use super::asked::DEPTH_MAX;

const RISE_PERCENT: u128 = 102;
const PLATEAU_PERCENT: u128 = 98;

pub(super) const WINDOW_RUNS: usize = 5;
pub(super) const OVERWRITE_S: u64 = 75;
const OVERWRITES_MAX: Duration = Duration::from_secs(5_400);
/// The fifth consecutive overwrite run starts at least five minutes after the first.
const _: () = assert!((WINDOW_RUNS as u64 - 1) * OVERWRITE_S >= 300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bound {
    Drive,
    /// The limit that kept the climb from a doubling: the processors, the depth or both.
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
    let (mut depth, mut queues) = (1, 1);
    let mut rate = rung(depth, queues)?;
    'climb: loop {
        if depth < DEPTH_MAX {
            let deeper = rung(2 * depth, queues)?;
            if rises(rate, deeper) {
                (depth, rate) = (2 * depth, deeper);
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
                (queues, rate) = (more, wider);
                continue 'climb;
            }
        }
        if depth < DEPTH_MAX {
            return Ok(Bound::Drive);
        }
        let traded = rung(DEPTH_MAX / 2, 2 * queues)?;
        if rises(traded, rate) {
            return Ok(Bound::Unsettled("depth"));
        }
        (depth, queues, rate) = (DEPTH_MAX / 2, 2 * queues, traded);
    }
}

/// Each item of `rungs` is a rung's requests in flight and its rate. `plateau` returns the index of
/// the last rung with the maximum rate and the smallest in-flight count among rungs reaching at
/// least 98 percent of that rate.
pub(super) fn plateau(rungs: &[(u64, u64)]) -> Option<(usize, u64)> {
    let (best, &(_, most)) = rungs.iter().enumerate().max_by_key(|(_, rung)| rung.1)?;
    let holds = |rate: u64| u128::from(rate) * 100 >= u128::from(most) * PLATEAU_PERCENT;
    let near = rungs.iter().filter(|(_, rate)| holds(*rate));
    Some((best, near.map(|(flight, _)| *flight).min()?))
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

/// `overwritten` repeats `run` until `least` has passed and the last five runs settle on every
/// drive, or until `OVERWRITES_MAX` has passed.
pub(super) fn overwritten<E>(
    least: Duration,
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
        if settled || took >= OVERWRITES_MAX {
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
