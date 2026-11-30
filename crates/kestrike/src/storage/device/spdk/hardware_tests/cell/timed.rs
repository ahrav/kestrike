//! The timed loop: tape rows issued against [`Ops`] under a clock value, closed or open, into [`Sample`]s.

use std::collections::VecDeque;

use super::ops::{Class, Op, Ops, Outcome, Request};
use super::owner::Cut;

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
/// At most `concurrency` operations in flight; no start once the clock reaches `until_us`; `Err` under the name `cut` once it reaches `cut_us`.
pub(crate) struct Bounds {
    pub(crate) concurrency: usize,
    pub(crate) until_us: Option<u64>,
    pub(crate) cut_us: u64,
    pub(crate) cut: &'static str,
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

/// Issues `rows` until none is left to start and none is in flight. A get that misses is answered by a fill of its key at version 1 that starts ahead of `until_us` only: under the missed request's intended time in `Open`, under its own start in `Closed`.
pub(crate) fn run(
    ops: &mut impl Ops,
    clock: &mut impl FnMut() -> Option<u64>,
    (rows, classes): (&[Row], &[Class]),
    mode: Mode,
    bounds: Bounds,
    samples: &mut Vec<Sample>,
) -> Result<(), Cut> {
    let mut now = || clock().ok_or_else(|| Cut::new("clock"));
    let body = |request: &Request| {
        classes
            .get(request.class)
            .map_or(0, |class| class.body as u64)
    };
    let open = matches!(mode, Mode::Open { .. });
    let (mut next, mut ids) = (0usize, 0u64);
    let mut answers: VecDeque<(u64, Request)> = VecDeque::new();
    let mut flights: Vec<Flight> = Vec::with_capacity(bounds.concurrency);
    let mut ended = Vec::with_capacity(bounds.concurrency);
    let mut finish = |flight: Flight, outcome: Outcome, end_us: u64, answers: &mut VecDeque<_>| {
        let Request { op, key, .. } = flight.request;
        if (op, outcome) == (Op::Get, Outcome::Miss) {
            let fill = Request {
                op: Op::Fill,
                version: 1,
                ..flight.request
            };
            answers.push_back((flight.intended_us, fill));
        }
        samples.push(Sample {
            intended_us: flight.intended_us,
            start_us: flight.start_us,
            end_us,
            op,
            key,
            bytes: body(&flight.request),
            outcome,
        });
    };
    loop {
        if now()? >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
        let (mut issuing, mut started) = (true, 0);
        while flights.len() < bounds.concurrency && started < bounds.concurrency {
            let at = now()?;
            if at >= bounds.cut_us {
                return Err(Cut::new(bounds.cut));
            }
            issuing = bounds.until_us.is_none_or(|until| at < until);
            if !issuing {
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
                (open.then_some(intended), fill)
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
                    let end_us = now()?;
                    finish(flight, outcome, end_us, &mut answers);
                    if end_us >= bounds.cut_us {
                        return Err(Cut::new(bounds.cut));
                    }
                }
                None => flights.push(flight),
            }
        }
        let unissued = row_at(mode, rows, next).is_some();
        if flights.is_empty() && !(issuing && (unissued || !answers.is_empty())) {
            return Ok(());
        }
        ops.step(&mut ended);
        let end_us = now()?;
        for (id, outcome) in ended.drain(..) {
            let Some(at) = flights.iter().position(|flight| flight.id == id) else {
                return Err(Cut::new("an unknown operation ended"));
            };
            finish(flights.swap_remove(at), outcome, end_us, &mut answers);
        }
        if end_us >= bounds.cut_us {
            return Err(Cut::new(bounds.cut));
        }
    }
}
