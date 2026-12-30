//! `climbed` returns `Bound::Drive` only when the doubled-depth and doubled-queue trials each measure
//! less than 102 percent of the base rung's rate.

use std::cmp::Reverse;

use super::asked::DEPTH_MAX;

const RISE_PERCENT: u128 = 102;
const PLATEAU_PERCENT: u128 = 98;
const REPEATS_MAX: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tools) enum Bound {
    /// The last rate that `climbed` read is the ceiling.
    Drive,
    Unsettled(&'static str),
    Cut,
}

impl Bound {
    /// The free 2 MiB pages ran out below a plateau, so the climb's rate is a lower bound of its road.
    pub(in crate::tools) const PAGES: Bound = Bound::Unsettled("memory");

    pub(super) fn name(self) -> &'static str {
        match self {
            Bound::Drive => "drive",
            Bound::Unsettled(_) => "unsettled",
            Bound::Cut => "cut",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ClimbLimits {
    pub(super) depth: u64,
    pub(super) queues: u64,
    /// What bounds `queues`: alone, and together with the depth.
    pub(super) ran_out: [&'static str; 2],
}

impl From<u64> for ClimbLimits {
    fn from(processors: u64) -> ClimbLimits {
        ClimbLimits {
            depth: DEPTH_MAX,
            queues: processors,
            ran_out: ["processors", "processors and depth"],
        }
    }
}

pub(super) fn rises(from: u64, to: u64) -> bool {
    u128::from(to) * 100 >= u128::from(from) * RISE_PERCENT
}

pub(super) fn doubled(most: u64) -> u64 {
    most.checked_ilog2().map_or(0, |power| 1 << power)
}

pub(super) fn climbed<E>(
    limits: impl Into<ClimbLimits>,
    whole: impl Fn(u64, u64) -> bool,
    adds: impl Fn(u64, u64) -> bool,
    mut rung: impl FnMut(u64, u64) -> Result<u64, E>,
) -> Result<Bound, E> {
    let limits = limits.into();
    let reached = doubled(limits.queues);
    let (mut depth, mut queues, mut repeats, mut halved) = (1, 1, 0, 0);
    let mut rate = rung(depth, queues)?;
    'climb: loop {
        let mut most = 0;
        if depth < limits.depth {
            most = rung(2 * depth, queues)?;
            if rises(rate, most) {
                (depth, rate) = (2 * depth, most);
                continue;
            }
        }
        let (mut more, mut last, mut flat) = (queues, rate, 0);
        loop {
            more *= 2;
            if more > reached {
                let [alone, with_depth] = limits.ran_out;
                return Ok(Bound::Unsettled(match depth < limits.depth {
                    true => alone,
                    false => with_depth,
                }));
            }
            let wider = rung(depth, more)?;
            if rises(rate, wider) {
                (queues, rate) = (more, wider);
                if depth == limits.depth {
                    let half = rung(limits.depth / 2, queues)?;
                    if !rises(half, rate) {
                        (depth, rate) = (limits.depth / 2, half);
                    }
                }
                continue 'climb;
            }
            flat = if rises(last, wider) { 0 } else { flat + 1 };
            (most, last) = (most.max(wider), wider);
            let tried = adds(queues, more) || !adds(queues, reached);
            let settled = whole(more / 2, more) && flat > 0;
            if settled || (flat >= 2 && tried && !whole(more, limits.queues)) {
                break;
            }
        }
        let held = rung(depth, queues)?;
        if rises(held, most) || rises(rate, held) {
            if repeats == REPEATS_MAX {
                return Ok(Bound::Unsettled("repeats"));
            }
            (rate, repeats) = (held, repeats + 1);
            continue;
        }
        if depth < limits.depth {
            return Ok(Bound::Drive);
        }
        if halved < queues {
            halved = queues;
            let half = rung(limits.depth / 2, queues)?;
            if !rises(half, held) {
                (depth, rate) = (limits.depth / 2, half);
                continue;
            }
        }
        let traded = rung(limits.depth / 2, 2 * queues)?;
        if rises(traded, held) {
            return Ok(Bound::Unsettled("depth"));
        }
        (depth, queues, rate) = (limits.depth / 2, 2 * queues, traded);
    }
}

pub(super) fn reaches(ceiling: u64, rate: u64) -> bool {
    u128::from(rate) * 100 >= u128::from(ceiling) * PLATEAU_PERCENT
}

/// `p99_ns` is `None` for a p99 in fio's last latency bin, which holds every longer request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::tools) struct Reached {
    pub(in crate::tools) bound: Bound,
    pub(in crate::tools) bytes_per_s: u64,
    pub(in crate::tools) p99_ns: Option<u64>,
}

/// Among `Bound::Drive` roads within 2 percent of the highest `bytes_per_s` across all roads,
/// `better` treats a `p99_ns` of `None` as `u64::MAX` and returns the index with the lowest resulting
/// value, of equal ones the first with the highest `bytes_per_s`. It returns `None` if the candidate
/// set is empty or any road has `Bound::Cut` or `Bound::PAGES`: the rate of such a road can stand below
/// the drive's and below the road's own.
pub(in crate::tools) fn better(roads: &[Reached]) -> Option<usize> {
    let short = [Bound::Cut, Bound::PAGES];
    if roads.iter().any(|road| short.contains(&road.bound)) {
        return None;
    }
    let most = roads.iter().map(|road| road.bytes_per_s).max()?;
    let near = roads
        .iter()
        .enumerate()
        .filter(|(_, road)| road.bound == Bound::Drive && reaches(most, road.bytes_per_s));
    near.min_by_key(|(_, road)| (road.p99_ns.unwrap_or(u64::MAX), Reverse(road.bytes_per_s)))
        .map(|(at, _)| at)
}

#[cfg(test)]
#[path = "climb_tests.rs"]
mod tests;
