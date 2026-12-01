//! The timed loop: tape rows issued against [`Ops`] under a clock value, closed or open, into [`Sample`]s.

use std::collections::VecDeque;
use std::num::NonZeroUsize;

use super::ops::{Class, Op, Ops, Outcome, Request};
use super::owner::Cut;

/// `offset_us` is `Some` for a row of the open section and `None` for a row of a closed section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) offset_us: Option<u64>,
    pub(crate) request: Request,
}

/// `Closed` starts each row once as slots become free. `Cycle` wraps to the first row and starts rows only before `until_us`. `Open` starts each row at or after `begin_us` plus the row's offset and, when `until_us` is set, strictly before `until_us`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Closed,
    Cycle {
        until_us: u64,
    },
    Open {
        begin_us: u64,
        until_us: Option<u64>,
    },
}

impl Mode {
    fn until_us(self) -> Option<u64> {
        match self {
            Self::Closed => None,
            Self::Cycle { until_us } => Some(until_us),
            Self::Open { until_us, .. } => until_us,
        }
    }
}

/// The loop keeps at most `concurrency` operations in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub(crate) concurrency: NonZeroUsize,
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
        Mode::Cycle { .. } if !rows.is_empty() => Some(rows[next % rows.len()]),
        Mode::Closed | Mode::Cycle { .. } | Mode::Open { .. } => rows.get(next).copied(),
    }
}

const BARREN_US: u64 = 1_000_000;

/// `run` issues `rows` while a row or a queued fill is left to start or an operation is in flight, hands each ended operation to `take`, and returns the latest `end_us` among the operations it handed to `take`, or its last clock reading when it handed over none. A get that misses queues a fill of its key at version 1 under the missed request's intended time; the fill starts only before `until_us`. An `Err` from `take` ends the loop with that cut. The loop reads `start_us` after `Ops::prepare`. An outcome that `Ops::start` returns carries the reading taken after that call. An operation that ends in `Ops::settle` carries the reading between `Ops::poll` and `Ops::settle` when it is a get, and the reading after `Ops::settle` when it is a fill or an invalidation.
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
    let cycle = matches!(mode, Mode::Cycle { .. });
    let (slots, until_us) = (bounds.concurrency.get(), mode.until_us());
    let (mut next, mut ids, mut barren) = (0usize, 0u64, None);
    let mut last: Option<u64> = None;
    let mut answers: VecDeque<(u64, Request)> = VecDeque::new();
    let mut flights: Vec<Flight> = Vec::with_capacity(slots);
    let mut ended = Vec::with_capacity(slots);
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
    let startable = |next: usize| {
        row_at(mode, rows, next).is_some_and(|row| match mode {
            Mode::Open {
                begin_us,
                until_us: Some(until),
            } => (row.offset_us)
                .and_then(|offset| begin_us.checked_add(offset))
                .is_none_or(|due| due < until),
            Mode::Closed | Mode::Cycle { .. } | Mode::Open { .. } => true,
        })
    };
    let left = |at: u64, next: usize, answers: &VecDeque<(u64, Request)>| {
        until_us.is_none_or(|until| at < until) && (startable(next) || !answers.is_empty())
    };
    let mut at = now()?;
    loop {
        if at >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
        let (mut started, mut served) = (0, false);
        while flights.len() < slots && started < slots {
            if answers.is_empty() && !startable(next) {
                break;
            }
            at = now()?;
            if at >= bounds.cut_us {
                return Err(Cut::new(bounds.cut));
            }
            if until_us.is_some_and(|until| at >= until) {
                break;
            }
            let row = row_at(mode, rows, next);
            if let (Mode::Open { begin_us, .. }, Some(row)) = (mode, row)
                && (row
                    .offset_us
                    .and_then(|offset| begin_us.checked_add(offset)))
                .is_none()
            {
                return Err(Cut::new("a row past the clock"));
            }
            let due = |row: &Row| match mode {
                Mode::Closed | Mode::Cycle { .. } => Some(at),
                Mode::Open { begin_us, .. } => begin_us
                    .checked_add(row.offset_us?)
                    .filter(|&due| due <= at),
            };
            let (intended_us, request, tied) = if let Some((due, fill)) = answers.pop_front() {
                (due, fill, false)
            } else if let Some((due, row)) = row.and_then(|row| Some((due(&row)?, row))) {
                next += 1;
                (due, row.request, !matches!(mode, Mode::Open { .. }))
            } else {
                break;
            };
            ops.prepare(request);
            let (id, start_us) = (ids, now()?);
            at = start_us;
            if start_us >= bounds.cut_us {
                return Err(Cut::new(bounds.cut));
            }
            if until_us.is_some_and(|until| start_us >= until) {
                break;
            }
            let flight = Flight {
                id,
                intended_us: if tied { start_us } else { intended_us },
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
                    last = last.max(Some(at));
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
            return Ok(last.unwrap_or(at));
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
        ops.poll();
        let polled_us = now()?;
        ops.settle(&mut ended);
        let read = |id: u64| {
            flights
                .iter()
                .any(|flight| flight.id == id && flight.request.op == Op::Get)
        };
        let end_us = match ended.iter().all(|&(id, _)| read(id)) {
            true => polled_us,
            false => now()?,
        };
        let mut unfilled = None;
        for (id, outcome) in ended.drain(..) {
            let Some(at) = flights.iter().position(|flight| flight.id == id) else {
                return Err(Cut::new("an unknown operation ended"));
            };
            let flight = flights.swap_remove(at);
            let ended_us = match flight.request.op {
                Op::Get => polled_us,
                Op::Fill | Op::Invalidate => end_us,
            };
            let cut = finish(flight, outcome, ended_us, &mut answers)?;
            last = last.max(Some(ended_us));
            unfilled = unfilled.or(cut);
        }
        if end_us >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
        if let Some(cut) = unfilled {
            return Err(cut);
        }
        if flights.is_empty() && !left(end_us, next, &answers) {
            return Ok(last.unwrap_or(end_us));
        }
        at = end_us;
    }
}
