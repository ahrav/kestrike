//! The front that plays a tape's rows through the client of a tenure's owner: one step of a timed loop for each serving
//! turn, on the owner's thread, since the serving loop and the cell's timed loop each own theirs.
//!
//! Invariants:
//!
//! - AT-INTENDED: a front of an open tape starts a row at the first step that reads its clock at or past the row's
//!   intended time, the span's begin and the row's offset, and finds a flight free. The row's sample holds that intended
//!   time whatever its start. A get that misses is answered by a fill of its object, which starts ahead of the tape's
//!   next row and whose sample holds the get's intended time.
//! - FLIGHTS-BOUNDED: no step starts a flight beside as many as the front was given. A row that is due then waits, and
//!   the wait stands inside its sample.
//! - ENDS-AT-READ: a sample's end is a reading of the front's clock directly behind the client's read of the request's
//!   end.
//! - LOAD-UNSAMPLED: a load hands out no sample.

use std::collections::VecDeque;

use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::Cut;
use super::super::cell::timed::{Row, Sample};
use super::super::io2::tenure::Counted;
use super::client::{Flight, Objects, TapeClient};

/// The request that a front sends behind `request`, which ended as `outcome`: a load's refused fill again, and a fill of
/// the object that a tape's get missed. A tape's refused or failed request is sent once.
///
/// # Errors
///
/// The cut names a load's request that ended neither acknowledged nor refused, since its object may be resident or not.
pub(super) fn answered(
    load: bool,
    request: Request,
    outcome: Outcome,
) -> Result<Option<Request>, Cut> {
    match (load, request.op, outcome) {
        (true, _, Outcome::Acked) => Ok(None),
        (true, _, Outcome::Refused) => Ok(Some(request)),
        (true, op, _) => {
            let (op, key, end) = (op.word(), request.key, outcome.word());
            Err(Cut::new(format!("load: the {op} of key {key} {end}")))
        }
        (false, Op::Get, Outcome::Miss) => Ok(Some(Request {
            op: Op::Fill,
            ..request
        })),
        (false, ..) => Ok(None),
    }
}

pub(super) struct Front<'r> {
    rows: &'r [Row],
    objects: Objects<'r>,
    /// The most flights that stand at once.
    flights: usize,
    /// The span's begin of an open tape, and none for a load, whose rows start as flights come free.
    begin_us: Option<u64>,
    next: usize,
    /// Fills to start ahead of the next row, each with its intended time: of the gets that missed, and of a load's fills
    /// that the owner refused.
    owed: VecDeque<(u64, Request)>,
    counts: Counted,
}

impl<'r> Front<'r> {
    /// A load: `rows` are the tape's load rows, each a fill, in a closed loop of `flights` flights. A fill that the owner
    /// refused is sent again, ahead of the next row, until the owner acknowledges it. The owner refuses each fill that
    /// ends between a cold tenure's first Publish and the opening of its log, a stretch that a load meets, and it refuses
    /// a fill past the blocks that the log's last step made room for. A load of more than the owner can hold therefore
    /// does not end, and its caller bounds it.
    pub(super) fn load(rows: &'r [Row], objects: Objects<'r>, flights: usize) -> Self {
        Self {
            rows,
            objects,
            flights,
            begin_us: None,
            next: 0,
            owed: VecDeque::new(),
            counts: Counted::default(),
        }
    }

    /// The open-loop tape: each of `rows` is due its offset behind `begin_us`, a reading of the clock that the steps take.
    pub(super) fn tape(
        (rows, begin_us): (&'r [Row], u64),
        objects: Objects<'r>,
        flights: usize,
    ) -> Self {
        Self {
            begin_us: Some(begin_us),
            ..Self::load(rows, objects, flights)
        }
    }

    /// The requests that ended so far, counted as the io2 module counts a span's rows. A load's refused fills are counted
    /// each time.
    pub(super) fn counts(&self) -> Counted {
        self.counts
    }

    /// One step: starts what is due while a flight is free, turns `client` once, and hands `take` the sample of each
    /// request of an open tape that ended. Returns whether the last request has ended. Ahead of the client's session a
    /// step turns the client alone, and a row that is due by then waits for the session inside its sample.
    ///
    /// # Errors
    ///
    /// The cut names a clock that does not read, a row that states no time in an open tape, or a load's fill that failed,
    /// or it is the client's or `take`'s own.
    pub(super) fn step(
        &mut self,
        client: &mut TapeClient<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        take: &mut dyn FnMut(Sample) -> Result<(), Cut>,
    ) -> Result<bool, Cut> {
        let mut now = || clock().ok_or_else(|| Cut::new("clock"));
        while client.ready() && client.in_flight() < self.flights {
            let start_us = now()?;
            let Some((intended_us, request)) = self.due(start_us)? else {
                break;
            };
            client.start((intended_us, start_us), request, self.objects)?;
        }
        client.turn(now()?, &mut |flight, outcome| {
            let end_us = now()?;
            match self.ended(&flight, outcome, end_us)? {
                Some(sample) => take(sample),
                None => Ok(()),
            }
        })?;
        Ok(self.next == self.rows.len() && self.owed.is_empty() && client.in_flight() == 0)
    }

    /// Counts `flight`, whose end the client read as `outcome` and the clock at `end_us`, owes the fill that the end asks
    /// for, and returns the sample of an open tape's request.
    fn ended(
        &mut self,
        flight: &Flight,
        outcome: Outcome,
        end_us: u64,
    ) -> Result<Option<Sample>, Cut> {
        let (intended_us, request) = (flight.intended_us, flight.request);
        let load = self.begin_us.is_none();
        self.counts.row(request.op, outcome);
        let next = answered(load, request, outcome)?;
        self.owed.extend(next.map(|next| (intended_us, next)));
        Ok((!load).then_some(Sample {
            intended_us,
            start_us: flight.start_us,
            end_us,
            op: request.op,
            key: request.key,
            bytes: flight.class.body as u64,
            outcome,
        }))
    }

    /// The request to start at `at`, with its intended time.
    fn due(&mut self, at: u64) -> Result<Option<(u64, Request)>, Cut> {
        if let Some(owed) = self.owed.pop_front() {
            return Ok(Some(owed));
        }
        let Some(row) = self.rows.get(self.next) else {
            return Ok(None);
        };
        let intended_us = match self.begin_us {
            None => at,
            Some(begin_us) => (row.offset_us)
                .and_then(|offset_us| begin_us.checked_add(offset_us))
                .ok_or_else(|| Cut::new("a row past the clock"))?,
        };
        if intended_us > at {
            return Ok(None);
        }
        self.next += 1;
        Ok(Some((intended_us, row.request)))
    }
}
