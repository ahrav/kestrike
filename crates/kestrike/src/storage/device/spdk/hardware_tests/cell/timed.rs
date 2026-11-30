//! The timed loop: tape rows issued against [`Ops`] under a clock value, closed or open, into [`Sample`]s.

use std::collections::VecDeque;

use super::ops::{Class, Op, Ops, Outcome, Request};
use super::owner::Cut;

/// `offset_us` is `Some` for a row of the open section and `None` for a row of a closed section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) offset_us: Option<u64>,
    pub(crate) request: Request,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// `Closed` starts the next row whenever a slot is free, again from the first row with `cycle`; `Open` starts a row once the clock reaches `begin_us` plus its offset.
pub(crate) enum Mode {
    Closed { cycle: bool },
    Open { begin_us: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// The loop keeps at most `concurrency` operations in flight. When `until_us` is set, operations start only before that deadline. When the clock reaches `cut_us`, the loop returns `Err` with `cut`. When `filling` is true, the first fill with an outcome other than `Acked` ends the loop with `Err`.
pub(crate) struct Bounds {
    pub(crate) concurrency: usize,
    pub(crate) until_us: Option<u64>,
    pub(crate) cut_us: u64,
    pub(crate) cut: &'static str,
    pub(crate) filling: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) intended_us: u64,
    pub(crate) start_us: u64,
    pub(crate) end_us: u64,
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) bytes: u64,
    pub(crate) outcome: Outcome,
}

struct Flight {
    id: u64,
    intended_us: u64,
    start_us: u64,
    request: Request,
}

fn row_at(mode: Mode, rows: &[Row], next: usize) -> Option<Row> {
    match mode {
        Mode::Closed { cycle: true } if !rows.is_empty() => Some(rows[next % rows.len()]),
        Mode::Closed { .. } | Mode::Open { .. } => rows.get(next).copied(),
    }
}

const BARREN_US: u64 = 1_000_000;

/// `run` issues `rows` while a row or a queued fill is left to start or an operation is in flight, hands each ended operation to `take`, and returns the clock reading at which it found all three exhausted. A get that misses queues a fill of its key at version 1 under the missed request's intended time; the fill starts only before `until_us`. An `Err` from `take` ends the loop with that cut.
pub(crate) fn run(
    ops: &mut impl Ops,
    clock: &mut impl FnMut() -> Option<u64>,
    (rows, classes): (&[Row], &[Class]),
    mode: Mode,
    bounds: Bounds,
    take: &mut impl FnMut(Sample) -> Result<(), Cut>,
) -> Result<u64, Cut> {
    let mut now = || clock().ok_or_else(|| Cut::new("clock"));
    let body = |request: &Request| {
        classes
            .get(request.class)
            .map_or(0, |class| class.body as u64)
    };
    let cycle = mode == Mode::Closed { cycle: true };
    let (mut next, mut ids, mut barren) = (0usize, 0u64, None);
    let mut answers: VecDeque<(u64, Request)> = VecDeque::new();
    let mut flights: Vec<Flight> = Vec::with_capacity(bounds.concurrency);
    let mut ended = Vec::with_capacity(bounds.concurrency);
    let mut finish = |flight: Flight, outcome: Outcome, end_us: u64, answers: &mut VecDeque<_>| {
        let Request { op, key, .. } = flight.request;
        take(Sample {
            intended_us: flight.intended_us,
            start_us: flight.start_us,
            end_us,
            op,
            key,
            bytes: body(&flight.request),
            outcome,
        })?;
        if (op, outcome) == (Op::Get, Outcome::Miss) {
            let fill = Request {
                op: Op::Fill,
                version: 1,
                ..flight.request
            };
            answers.push_back((flight.intended_us, fill));
        }
        let unfilled = bounds.filling && op == Op::Fill && outcome != Outcome::Acked;
        Ok(unfilled.then(|| Cut::new(format!("fill {}", outcome.word()))))
    };
    let left = |at: u64, next: usize, answers: &VecDeque<(u64, Request)>| {
        bounds.until_us.is_none_or(|until| at < until)
            && (row_at(mode, rows, next).is_some() || !answers.is_empty())
    };
    let mut at = now()?;
    loop {
        if at >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
        let (mut started, mut served) = (0, false);
        while flights.len() < bounds.concurrency && started < bounds.concurrency {
            at = now()?;
            if at >= bounds.cut_us {
                return Err(Cut::new(bounds.cut));
            }
            if bounds.until_us.is_some_and(|until| at >= until) {
                break;
            }
            let row = row_at(mode, rows, next);
            if let (Mode::Open { begin_us }, Some(row)) = (mode, row)
                && (row
                    .offset_us
                    .and_then(|offset| begin_us.checked_add(offset)))
                .is_none()
            {
                return Err(Cut::new("a row past the clock"));
            }
            let due = |row: &Row| match mode {
                Mode::Closed { .. } => Some(None),
                Mode::Open { begin_us } => begin_us
                    .checked_add(row.offset_us?)
                    .filter(|&due| due <= at)
                    .map(Some),
            };
            let (intended, request) = if let Some((intended, fill)) = answers.pop_front() {
                (Some(intended), fill)
            } else if let Some((due, row)) = row.and_then(|row| Some((due(&row)?, row))) {
                next += 1;
                (due, row.request)
            } else {
                break;
            };
            let (id, start_us) = (ids, at);
            let flight = Flight {
                id,
                intended_us: intended.unwrap_or(start_us),
                start_us,
                request,
            };
            ids += 1;
            started += 1;
            match ops.start(id, request) {
                Some(outcome) => {
                    at = now()?;
                    served |= !matches!(outcome, Outcome::Refused | Outcome::Error);
                    let unfilled = finish(flight, outcome, at, &mut answers)?;
                    if at >= bounds.cut_us {
                        return Err(Cut::new(bounds.cut));
                    }
                    if let Some(cut) = unfilled {
                        return Err(cut);
                    }
                }
                None => flights.push(flight),
            }
        }
        if flights.is_empty() && !left(at, next, &answers) {
            return Ok(at);
        }
        barren = match cycle && flights.is_empty() && started > 0 && !served {
            true => barren.or(Some(at)),
            false => None,
        };
        if barren.is_some_and(|since| at - since >= BARREN_US) {
            return Err(Cut::new("starts-refused"));
        }
        at = now()?;
        if at >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
        ops.step(&mut ended);
        let end_us = now()?;
        let mut unfilled = None;
        for (id, outcome) in ended.drain(..) {
            let Some(at) = flights.iter().position(|flight| flight.id == id) else {
                return Err(Cut::new("an unknown operation ended"));
            };
            let cut = finish(flights.swap_remove(at), outcome, end_us, &mut answers)?;
            unfilled = unfilled.or(cut);
        }
        if end_us >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
        if let Some(cut) = unfilled {
            return Err(cut);
        }
        if flights.is_empty() && !left(end_us, next, &answers) {
            return Ok(end_us);
        }
        at = end_us;
    }
}
