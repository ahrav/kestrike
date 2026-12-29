//! `climbed` returns `Bound::Drive` only when the doubled-depth and doubled-queue trials each measure
//! less than 102 percent of the base rung's rate.

use super::asked::DEPTH_MAX;

const RISE_PERCENT: u128 = 102;
const PLATEAU_PERCENT: u128 = 98;
const REPEATS_MAX: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bound {
    /// The last rate that `climbed` read is the ceiling.
    Drive,
    /// The limit that prevented the climb from establishing a plateau: `processors`, `depth`, both
    /// or `repeats`.
    Unsettled(&'static str),
    Cut,
}

pub(super) fn rises(from: u64, to: u64) -> bool {
    u128::from(to) * 100 >= u128::from(from) * RISE_PERCENT
}

pub(super) fn doubled(most: u64) -> u64 {
    most.checked_ilog2().map_or(0, |power| 1 << power)
}

pub(super) fn climbed<E>(
    listed: u64,
    whole: impl Fn(u64, u64) -> bool,
    adds: impl Fn(u64, u64) -> bool,
    mut rung: impl FnMut(u64, u64) -> Result<u64, E>,
) -> Result<Bound, E> {
    let reached = doubled(listed);
    let (mut depth, mut queues, mut repeats, mut halved) = (1, 1, 0, 0);
    let mut rate = rung(depth, queues)?;
    'climb: loop {
        let mut most = 0;
        if depth < DEPTH_MAX {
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
                return Ok(Bound::Unsettled(match depth < DEPTH_MAX {
                    true => "processors",
                    false => "processors and depth",
                }));
            }
            let wider = rung(depth, more)?;
            if rises(rate, wider) {
                (queues, rate) = (more, wider);
                if depth == DEPTH_MAX {
                    let half = rung(DEPTH_MAX / 2, queues)?;
                    if !rises(half, rate) {
                        (depth, rate) = (DEPTH_MAX / 2, half);
                    }
                }
                continue 'climb;
            }
            flat = if rises(last, wider) { 0 } else { flat + 1 };
            (most, last) = (most.max(wider), wider);
            let tried = adds(queues, more) || !adds(queues, reached);
            let settled = whole(more / 2, more) && flat > 0;
            if settled || (flat >= 2 && tried && !whole(queues, listed)) {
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
        if depth < DEPTH_MAX {
            return Ok(Bound::Drive);
        }
        if halved < queues {
            halved = queues;
            let half = rung(DEPTH_MAX / 2, queues)?;
            if !rises(half, held) {
                (depth, rate) = (DEPTH_MAX / 2, half);
                continue;
            }
        }
        let traded = rung(DEPTH_MAX / 2, 2 * queues)?;
        if rises(traded, held) {
            return Ok(Bound::Unsettled("depth"));
        }
        (depth, queues, rate) = (DEPTH_MAX / 2, 2 * queues, traded);
    }
}

pub(super) fn reaches(ceiling: u64, rate: u64) -> bool {
    u128::from(rate) * 100 >= u128::from(ceiling) * PLATEAU_PERCENT
}

#[cfg(test)]
#[path = "climb_tests.rs"]
mod tests;
