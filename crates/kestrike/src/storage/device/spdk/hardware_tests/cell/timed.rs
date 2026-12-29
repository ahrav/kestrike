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
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the composed measure, a module of the test build, alone constructs it"
        )
    )]
    Fresh {
        first: u64,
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
            Self::Cycle { until_us } | Self::Fresh { until_us, .. } => Some(until_us),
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
    pub(crate) phase: &'static str,
    pub(crate) filling: bool,
    pub(crate) ends: Ends,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ends {
    AtPoll,
    BehindSettle,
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

/// `Turns` counts the turns of one [`counted`] loop. A turn runs from the loop's clock reading ahead of one `Ops::poll` to its reading ahead of the next, or to the loop's last reading. A turn is busy where [`Ops::found`] answers `true` behind that poll, and idle otherwise.
///
/// A turn is at work where it is busy, where the loop started or ended a request in it, or where [`Ops::worked`] answers for it: the operations took bytes of a fill, or their maintenance or store step did work. A turn at work counts under gets where its poll found a read event or a get started or ended in it, and under fills for every other work; a turn of both counts under both.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Turns {
    /// `busy_us` sums the busy turns' lengths in the clock's unit and saturates at `u64::MAX`.
    pub(crate) busy_us: u64,
    pub(crate) busy: u64,
    pub(crate) idle: u64,
    /// `hits` counts the gets handed to `take` with `Outcome::Hit`.
    pub(crate) hits: u64,
    /// `work_us` sums the lengths of the turns at work, and `work` counts them.
    pub(crate) work_us: u64,
    pub(crate) work: u64,
    /// `get_us` and `fill_us` sum the lengths of the turns at work for gets and for fills.
    pub(crate) get_us: u64,
    pub(crate) fill_us: u64,
}

/// `Open` holds the reading ahead of a busy turn's poll until the next reading ends that turn, and for every turn the reading ahead of its poll with the work seen in it so far.
#[derive(Default)]
struct Open {
    busy: Option<u64>,
    from: Option<u64>,
    /// The turn held work of a get, and of a fill.
    work: [bool; 2],
}

impl Open {
    fn end(&mut self, at: u64, turns: &mut Turns) {
        if let Some(from) = self.busy.take() {
            turns.busy_us = turns.busy_us.saturating_add(at.saturating_sub(from));
        }
        let Some(from) = self.from.take() else {
            return;
        };
        let [get, fill] = std::mem::take(&mut self.work);
        if !(get || fill) {
            return;
        }
        let us = at.saturating_sub(from);
        turns.work = turns.work.saturating_add(1);
        turns.work_us = turns.work_us.saturating_add(us);
        turns.get_us = (turns.get_us).saturating_add(if get { us } else { 0 });
        turns.fill_us = (turns.fill_us).saturating_add(if fill { us } else { 0 });
    }

    fn polled(&mut self, at: u64, found: bool, turns: &mut Turns) {
        (self.from, self.work) = (Some(at), [found, false]);
        let count = match found {
            true => {
                self.busy = Some(at);
                &mut turns.busy
            }
            false => &mut turns.idle,
        };
        *count = count.saturating_add(1);
    }

    /// `did` marks the open turn at work for a request of `op` that started or ended in it.
    fn did(&mut self, op: Op) {
        self.work[usize::from(op != Op::Get)] = true;
    }

    /// `worked` marks the open turn with what the operations report of their own work in it.
    fn worked(&mut self, [get, fill]: [bool; 2]) {
        self.work = [self.work[0] || get, self.work[1] || fill];
    }
}

/// `Mode::Fresh` cycles through nonempty `rows` but assigns a distinct key (`first + next`) to each `next`. `row_at` returns `None` if the sum exceeds `u64::MAX`.
fn row_at(mode: Mode, rows: &[Row], next: usize) -> Option<Row> {
    match mode {
        Mode::Cycle { .. } if !rows.is_empty() => Some(rows[next % rows.len()]),
        Mode::Fresh { first, .. } if !rows.is_empty() => {
            let row = rows[next % rows.len()];
            let key = first.checked_add(u64::try_from(next).ok()?)?;
            let request = Request { key, ..row.request };
            Some(Row { request, ..row })
        }
        Mode::Closed | Mode::Cycle { .. } | Mode::Fresh { .. } | Mode::Open { .. } => {
            rows.get(next).copied()
        }
    }
}

const BARREN_US: u64 = 1_000_000;

fn due(begin_us: u64, row: &Row) -> Option<u64> {
    (row.offset_us).and_then(|offset| begin_us.checked_add(offset))
}

/// The returned clock yields `None` for a reading below the last reading it yielded.
pub(crate) fn forward(mut clock: impl FnMut() -> Option<u64>) -> impl FnMut() -> Option<u64> {
    let mut latest = 0;
    move || {
        let at = clock().filter(|&at| at >= latest)?;
        latest = at;
        Some(at)
    }
}

/// `run` issues `rows` while a row or a queued fill is left to start or an operation is in flight, hands each ended operation to `take`, and returns the latest `end_us` among the operations it handed to `take`, or its last clock reading when it handed over none. A get that misses queues a fill of its key at version 1 under the missed request's intended time; the fill starts only before `until_us`. An `Err` from `take` ends the loop with that cut. The loop reads `start_us` after `Ops::prepare`. An outcome that `Ops::start` returns carries the reading taken after that call. Under `Ends::AtPoll`, a get that ends in `Ops::settle` carries the reading between `Ops::poll` and `Ops::settle`, and a fill or an invalidation carries the reading after `Ops::settle`. Under `Ends::BehindSettle`, every operation that ends in `Ops::settle` carries the reading after `Ops::settle`. A clock reading below the one before it ends the loop with the `clock` cut. A cycle whose starts all end at once unserved for one second with nothing in flight, or that ends with a start and none accepted, ends with the `starts-refused` cut. A replay that reaches its cutoff with an unstarted row due its slack or more before the cutoff ends with the `replay-behind` cut; the slack is the smaller of one second and a tenth of the span from `begin_us` to the cutoff. A cycle that closes at a reading at or past its cutoff returns the later of that `end_us` and the cutoff. An open row whose offset is `None` or passes `u64` ends the loop with `a row past the clock`, and an id from `Ops::settle` that names no operation in flight with `an unknown operation ended`. A reading at or past `bounds.cut_us` ends the loop with the cut `bounds.cut`; with `bounds.filling`, the first fill that does not end `Acked` ends it with a cut that names the phase, the key and the outcome.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the batch run, a module of the test build, alone calls it"
    )
)]
pub(crate) fn run(
    ops: &mut impl Ops,
    clock: &mut impl FnMut() -> Option<u64>,
    tape: (&[Row], &[Class]),
    mode: Mode,
    bounds: Bounds,
    take: &mut impl FnMut(Sample) -> Result<(), Cut>,
) -> Result<u64, Cut> {
    counted(ops, clock, tape, mode, bounds, take).map(|(end_us, _)| end_us)
}

/// `counted` runs the loop that [`run`] documents and returns its [`Turns`] beside the `end_us`. The loop calls `Ops::found` once per turn, between `Ops::poll` and `Ops::settle`. A busy turn's time holds that poll, the settle behind it and the starts that follow, up to the next reading ahead of a poll or the loop's last reading. The first turn begins at the reading ahead of the loop's first poll, behind the starts that precede it.
pub(crate) fn counted(
    ops: &mut impl Ops,
    clock: &mut impl FnMut() -> Option<u64>,
    (rows, classes): (&[Row], &[Class]),
    mode: Mode,
    bounds: Bounds,
    take: &mut impl FnMut(Sample) -> Result<(), Cut>,
) -> Result<(u64, Turns), Cut> {
    let mut clock = forward(clock);
    let mut now = || clock().ok_or_else(|| Cut::new("clock"));
    let body = |request: &Request| {
        classes
            .get(request.class)
            .map_or(0, |class| class.body as u64)
    };
    let cycle = matches!(mode, Mode::Cycle { .. } | Mode::Fresh { .. });
    let origin = match mode {
        Mode::Open { begin_us, .. } => Some(begin_us),
        Mode::Closed | Mode::Cycle { .. } | Mode::Fresh { .. } => None,
    };
    let timely = |at: u64| match at >= bounds.cut_us {
        true => Err(Cut::new(bounds.cut)),
        false => Ok(at),
    };
    let ranked = |at: u64, unfilled: Option<Cut>| match (timely(at), unfilled) {
        (Ok(_), Some(cut)) => Err(cut),
        (timed, _) => timed,
    };
    let (slots, until_us) = (bounds.concurrency.get(), mode.until_us());
    let (mut next, mut ids, mut barren) = (0usize, 0u64, None::<u64>);
    let (mut accepted, mut writes) = (false, 0usize);
    let mut last: Option<u64> = None;
    let mut answers: VecDeque<(u64, Request)> = VecDeque::new();
    let mut flights: Vec<Flight> = Vec::with_capacity(slots);
    let mut ended = Vec::with_capacity(slots);
    let (mut turns, mut open, mut hits) = (Turns::default(), Open::default(), 0u64);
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
        if (op, outcome) == (Op::Get, Outcome::Hit) {
            hits = hits.saturating_add(1);
        }
        if (op, outcome) == (Op::Get, Outcome::Miss) {
            let fill = Request {
                op: Op::Fill,
                version: 1,
                ..flight.request
            };
            answers.push_back((flight.intended_us, fill));
        }
        let unfilled = (bounds.filling && op == Op::Fill && outcome != Outcome::Acked).then(|| {
            let phase = bounds.phase;
            Cut::new(format!("{phase}: fill of key {key} {}", outcome.word()))
        });
        Ok::<_, Cut>(unfilled)
    };
    let startable = |next: usize| {
        row_at(mode, rows, next).is_some_and(|row| match (origin, until_us) {
            (Some(begin_us), Some(until)) => due(begin_us, &row).is_none_or(|due| due < until),
            _ => true,
        })
    };
    let left = |at: u64, next: usize, answers: &VecDeque<(u64, Request)>| {
        until_us.is_none_or(|until| at < until) && (startable(next) || !answers.is_empty())
    };
    let drained = |at: u64, next: usize, answers: &VecDeque<(u64, Request)>, flights: &[Flight]| {
        flights.is_empty() && !left(at, next, answers)
    };
    let unspent =
        |at: u64, barren: Option<u64>| match barren.and_then(|since| at.checked_sub(since)) {
            Some(streak_us) if streak_us >= BARREN_US => Err(Cut::new("starts-refused")),
            _ => Ok(at),
        };
    let behind = |at: u64, next: usize| match (origin, until_us) {
        (Some(begin_us), Some(until)) if at >= until => {
            let unstarted = rows.get(next..).unwrap_or_default().iter();
            let due = unstarted.map_while(|row| due(begin_us, row).filter(|&due| due < until));
            let slack = BARREN_US.min(until.saturating_sub(begin_us) / 10);
            let overdue = |due: &u64| due.checked_add(slack).is_some_and(|edge| edge <= until);
            Some((until, slack, due.filter(overdue).count())).filter(|&(.., rows)| rows > 0)
        }
        _ => None,
    };
    let closed = |at: u64, last: Option<u64>, (ids, next): (u64, usize), accepted: bool| {
        if cycle && ids > 0 && !accepted {
            return Err(Cut::new("starts-refused"));
        }
        let end_us = last.unwrap_or(at);
        match (behind(at, next), mode) {
            (Some((until, slack, rows)), _) => Err(Cut::new(format!(
                "replay-behind: {} reached its cutoff {until} with {rows} rows unstarted that were due {slack} us or more before it",
                bounds.phase
            ))),
            (None, Mode::Cycle { until_us } | Mode::Fresh { until_us, .. }) if at >= until_us => {
                Ok(end_us.max(until_us))
            }
            (None, _) => Ok(end_us),
        }
    };
    let mut at = timely(now()?)?;
    loop {
        let mut started = 0;
        while flights.len() < slots && started < slots {
            if !left(at, next, &answers) {
                break;
            }
            at = unspent(timely(now()?)?, barren)?;
            if until_us.is_some_and(|until| at >= until) {
                break;
            }
            let (intended_us, request, taped) = if let Some((due, fill)) = answers.pop_front() {
                (due, fill, false)
            } else if let Some(row) = row_at(mode, rows, next) {
                let due_us = match origin {
                    Some(begin_us) => {
                        due(begin_us, &row).ok_or_else(|| Cut::new("a row past the clock"))?
                    }
                    None => at,
                };
                if due_us > at {
                    break;
                }
                (due_us, row.request, true)
            } else {
                break;
            };
            ops.prepare(request);
            let (id, start_us) = (ids, unspent(timely(now()?)?, barren)?);
            at = start_us;
            if until_us.is_some_and(|until| start_us >= until) {
                break;
            }
            next += usize::from(taped);
            let flight = Flight {
                id,
                intended_us: match taped && origin.is_none() {
                    true => start_us,
                    false => intended_us,
                },
                start_us,
                request,
            };
            ids += 1;
            started += 1;
            open.did(request.op);
            match ops.start(id, request) {
                Some(outcome) => {
                    at = now()?;
                    let served = matches!(outcome, Outcome::Hit | Outcome::Acked);
                    let unfilled = finish(flight, outcome, at, &mut answers)?;
                    last = last.max(Some(at));
                    ranked(at, unfilled)?;
                    accepted |= served;
                    barren = match cycle && flights.is_empty() && !served {
                        true => barren.or(Some(at)),
                        false => None,
                    };
                    unspent(at, barren)?;
                }
                None => {
                    (accepted, barren) = (true, None);
                    writes += usize::from(request.op != Op::Get);
                    flights.push(flight);
                }
            }
        }
        open.worked(ops.worked());
        if drained(at, next, &answers, &flights) {
            open.end(at, &mut turns);
            let end_us = closed(at, last, (ids, next), accepted)?;
            return Ok((end_us, Turns { hits, ..turns }));
        }
        at = unspent(timely(now()?)?, barren)?;
        open.end(at, &mut turns);
        if drained(at, next, &answers, &flights) {
            let end_us = closed(at, last, (ids, next), accepted)?;
            return Ok((end_us, Turns { hits, ..turns }));
        }
        ops.poll();
        open.polled(at, ops.found(), &mut turns);
        if let Some(failure) = ops.failed() {
            return Err(Cut::new(format!("read-step {failure}")));
        }
        let polled_us = timely(now()?)?;
        ops.settle(&mut ended);
        let behind = bounds.ends == Ends::BehindSettle;
        let settled = match (behind || writes > 0) && !ended.is_empty() {
            true => now(),
            false => Ok(polled_us),
        };
        let mut unfilled = None;
        for (id, outcome) in ended.drain(..) {
            let Some(slot) = flights.iter().position(|flight| flight.id == id) else {
                return Err(Cut::new("an unknown operation ended"));
            };
            let flight = flights.swap_remove(slot);
            open.did(flight.request.op);
            writes -= usize::from(flight.request.op != Op::Get);
            let ended_us = match (flight.request.op, &settled) {
                (Op::Get, _) if !behind => polled_us,
                (_, Ok(end_us)) => *end_us,
                (_, Err(_)) => continue,
            };
            let cut = finish(flight, outcome, ended_us, &mut answers)?;
            last = last.max(Some(ended_us));
            unfilled = unfilled.or(cut);
        }
        if let Some(ended) = ops.ended() {
            return Err(Cut::new(ended));
        }
        at = unspent(ranked(settled?, unfilled)?, barren)?;
    }
}
