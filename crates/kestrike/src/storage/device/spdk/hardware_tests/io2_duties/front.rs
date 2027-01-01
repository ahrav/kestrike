//! The front that plays a tape's rows through the client of a tenure's owner: one step of a timed loop for each call of
//! the tenure's watch, two in a serving turn, on the owner's thread, since the serving loop and the cell's timed loop each
//! own theirs.
//!
//! Invariants:
//!
//! - AT-INTENDED: a front of an open tape starts a row at the first step that reads its clock at or past the row's
//!   intended time, the span's begin and the row's offset, and finds a flight free. While one is free a step looks for such
//!   a row behind each of its turns of the client, so its last look stands behind every other reading of it. The row's
//!   sample holds that intended
//!   time whatever its start. The rows start in their order, so a tape is refused where a row is due ahead of the one before
//!   it: that row's sample would hold a wait that no owner caused. [`Tape::checked`] walks the rows for that. A caller runs
//!   it ahead of the reading that the span begins at, so that no sample holds the walk, and nothing here holds it to that.
//!   The begin is a reading of the client's clock, held to the one ahead of it where the tape is armed: a begin below that
//!   would give each row an intended time that the clock had passed, and no later step would show it. Nothing here bounds
//!   the time from the begin to the first step: what a caller does between the two stands in the samples of
//!   the rows that are due by then. A get that misses is answered by a fill of its object, which is started ahead of the
//!   tape's next row and whose sample holds the get's intended time. That is the order of the starts. Where a flight is free
//!   for the row as well, one turn sends both, and the product's client puts a get's frame ahead of a fill's.
//! - FLIGHTS-BOUNDED: no step starts a flight beside as many as the front's limit, which is one at the least and the
//!   most flights that the client has places for at the owner. A row that is due then waits, and the wait stands inside its
//!   sample.
//! - LIMIT-IS-LOAD: a front takes its limit from the load of the plan that it is made for, and a record takes its load from
//!   a front ([`Plan::stated`]), so none is stated without one. Over the front that played the record's rows, which its
//!   caller hands over, the two are one count, also where a case gave that front another limit ([`Front::limited`]).
//! - ENDS-AT-READ: a sample's end is the reading of the front's clock that stands directly behind the client's poll in
//!   which it read the request's end. One reading ends each request of that poll, and each start of a step has a reading of
//!   its own directly ahead of it. Where the front is stepped in both calls of the watch, a request is timed from its
//!   intended time to the client's first read behind the owner's send of its reply. A duties' turn that the request waits
//!   out ahead of its service stands inside that interval, as it does for a caller on another machine. A duties' turn
//!   behind the send does not. The rest of the poll that sent the reply does, and so does what the watch's caller does on
//!   the thread between that poll and the front's step, a reading of the owner's report among it. A request that ends at
//!   its deadline with no reply has no such send.
//! - CLIENT-INSIDE: the client works on the owner's thread, so its own work stands inside a sample too, where a caller on
//!   another machine has it on a processor of its own. Two intervals end at the reading that ends a request. The first
//!   begins at its flight's construction, at the reading that the step takes directly ahead of it, and the request's
//!   deadline counts from there. The second begins at the start that is written to the sample, which is the reading of the
//!   turn in which the product's client took the request. A fill's bytes are generated in the construction, so the first
//!   interval holds their generation and the second does not. A request that the product's client never took has the
//!   construction's reading written as its start, so its sample holds the first. A latency counted from the intended time
//!   holds the generation always. Both intervals hold the client's sends and its polls, with the checks of the frames that
//!   they take, and the copies of a fill's bytes. A get's bytes are compared with the object's as they come, those of its
//!   last poll behind the reading that ends it and those of an earlier one ahead of it. The same work for each other request
//!   that stands meanwhile is inside the sample as well, and so is the generation of a fill that is started meanwhile.
//! - LOAD-UNSAMPLED: a load hands out no sample.
//! - FILLS-AS-PLANNED: a front starts a fill of a class only where the plan that it is made for has the same class at that
//!   index, so no object is filled that the owner was not planned for. A get can name another class, for an end that is no
//!   hit. Where such a get misses, the fill that would answer it is the cut.
//! - ONE-FRONT: a front counts each flight that ends in a step of it, and one of an open tape samples it. It is cut where
//!   the client holds another number of flights than the front has standing. The comparison shows that the numbers agree and
//!   not whose the flights are, so a client goes from one front to the next once the first has answered that it is done, and
//!   a front that its caller left is stepped no more. The first cut ends a front: each later step answers it again and does
//!   nothing else. In the step that cuts it the front withdraws the flights that stand ([`TapeClient::withdraw`]), so a
//!   caller that turns the client on until it holds no flight sends no request that had not left. A caller that leaves a
//!   front ahead of its end with no cut withdraws them itself where it wants the same.

use std::collections::VecDeque;

use super::super::cell::ops::{Class, Op, Outcome, Request};
use super::super::cell::owner::Cut;
use super::super::cell::timed::{Row, Sample};
use super::super::io2::tenure::Counted;
use super::client::{Flight, Objects, TapeClient};
use super::sizing::Plan;

/// The request that a front sends behind `request`, which ended as `outcome`: a load's refused fill again, and a fill of
/// the object that a tape's get missed. A tape's refused or failed request is sent once. A refusal is one that can pass
/// ([`uploaded`](super::client::uploaded)), so a load ends at a fill that the owner refuses for good.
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

/// A tape's rows, each held to a time and to its place in their order, for [`Front::tape`] to arm at a reading of the clock.
#[derive(Clone, Copy)]
pub(super) struct Tape<'r> {
    rows: &'r [Row],
    /// The largest offset of the rows, which is the last one's, and 0 where there is no row.
    last_us: u64,
}

impl<'r> Tape<'r> {
    /// Walks `rows` once. A caller does so ahead of the reading that they are armed at, since the rows that are due by the
    /// walk's end would hold it in their latency.
    ///
    /// # Errors
    ///
    /// The cut names the first row, counted from 0, that states no time or that is due ahead of the row before it.
    pub(super) fn checked(rows: &'r [Row]) -> Result<Self, Cut> {
        let mut last_us = 0;
        for (nth, row) in rows.iter().enumerate() {
            let cut = |why: &str| Cut::new(format!("front: row {nth} {why}"));
            let offset_us = row.offset_us.ok_or_else(|| cut("states no time"))?;
            if offset_us < last_us {
                return Err(cut("is due ahead of the row before it"));
            }
            last_us = offset_us;
        }
        Ok(Self { rows, last_us })
    }
}

pub(super) struct Front<'r> {
    rows: &'r [Row],
    objects: Objects<'r>,
    /// The classes of the plan, which a fill's class is held to.
    planned: Vec<Class>,
    /// The most flights that stand at once.
    flights: u32,
    /// The span's begin of an open tape, and none for a load, whose rows start as flights come free.
    begin_us: Option<u64>,
    next: usize,
    /// Fills to start ahead of the next row, each with its intended time: of the gets that missed, and of a load's fills
    /// that the owner refused.
    owed: VecDeque<(u64, Request)>,
    counts: Counted,
    /// The flights that this front started and whose end it has not read.
    standing: usize,
    /// The cut that ended this front.
    cut: Option<Cut>,
}

impl<'r> Front<'r> {
    /// A load: `rows` are the tape's load rows, each a fill, in a closed loop of as many flights as the load of `plan`. A
    /// fill that the owner refused is sent again, ahead of the next row, until the owner acknowledges it. The owner refuses
    /// a fill that comes to its publication while the storage asks a log record of it and the log is not open, a stretch
    /// that a load meets in a cold tenure, around the first Publish. A load whose fills stay refused does not end, and its
    /// caller bounds it: over a device that fails each write the owner's status is one that can pass. A load that ended had
    /// each row acknowledged once. That says nothing of a key that the owner evicted since, to make room for a later one.
    pub(super) fn load(rows: &'r [Row], objects: Objects<'r>, plan: &Plan) -> Self {
        Self {
            rows,
            objects,
            planned: plan.shape().classes.clone(),
            flights: plan.shape().concurrency,
            begin_us: None,
            next: 0,
            owed: VecDeque::new(),
            counts: Counted::default(),
            standing: 0,
            cut: None,
        }
    }

    /// The open-loop tape: each row of `tape` is due its offset behind `begin_us`, a reading of the clock that the turns of
    /// `client` take, over as many flights as the load of `plan`. The work of this call between that reading and the first
    /// step does not grow with the tape. The begin counts as the client's last reading, so no step's reading stands ahead of
    /// it, or it is a cut. A caller can turn the client on between this call and the first step.
    ///
    /// # Errors
    ///
    /// The cut says that the last row is due past the clock's end, or that the clock went back: `begin_us` stands below the
    /// client's last reading.
    pub(super) fn tape(
        (tape, begin_us): (Tape<'r>, u64),
        objects: Objects<'r>,
        plan: &Plan,
        client: &mut TapeClient<'_>,
    ) -> Result<Self, Cut> {
        if begin_us.checked_add(tape.last_us).is_none() {
            return Err(Cut::new("front: the last row is due past the clock's end"));
        }
        client.read(&mut || Some(begin_us))?;
        Ok(Self {
            begin_us: Some(begin_us),
            ..Self::load(tape.rows, objects, plan)
        })
    }

    /// This front over `flights` flights in the place of its plan's load, for a case. A measure plays no such front, and a
    /// record of its rows states `flights`.
    ///
    /// # Panics
    ///
    /// Where the front took a row to start, also one that it was then cut at and that has no flight, since the rows behind
    /// it would run under another limit.
    pub(super) fn limited(self, flights: u32) -> Self {
        assert!(self.next == 0, "a front that took a row keeps its limit");
        Self { flights, ..self }
    }

    /// The most flights that this front lets stand at once, which a record of its rows states as the load.
    pub(super) fn flights(&self) -> u32 {
        self.flights
    }

    /// The requests that ended so far, counted as the io2 module counts a span's rows. A load's refused fills are counted
    /// each time.
    pub(super) fn counts(&self) -> Counted {
        self.counts
    }

    /// One step: turns `client` and hands `take` the sample of each request of an open tape that ended, then starts what
    /// is due while a flight is free. Where it started something it does both again, so what it started is offered in this
    /// step already, and a row that came due meanwhile starts in it too. Returns whether the last request has ended. Ahead
    /// of the client's session a step turns the client alone, and a row that is due by then waits for the session inside its
    /// sample.
    ///
    /// # Errors
    ///
    /// The cut names a clock that does not read or goes back, also behind the span's begin, a load's fill that failed, a
    /// fill of a class that is not the plan's, a client that holds another number of flights than the front has standing,
    /// or a count of flights that is none or passes those that the client has places for at the owner. Or it is the client's
    /// or `take`'s own. A cut front answers the same cut from then on, and has withdrawn the client's flights.
    pub(super) fn step(
        &mut self,
        client: &mut TapeClient<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        take: &mut dyn FnMut(Sample) -> Result<(), Cut>,
    ) -> Result<bool, Cut> {
        if let Some(cut) = &self.cut {
            return Err(cut.clone());
        }
        let stepped = self.stepped(client, clock, take);
        if let Err(cut) = &stepped {
            self.cut = Some(cut.clone());
            client.withdraw();
        }
        stepped
    }

    fn stepped(
        &mut self,
        client: &mut TapeClient<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        take: &mut dyn FnMut(Sample) -> Result<(), Cut>,
    ) -> Result<bool, Cut> {
        let (flights, places) = (self.flights, client.places);
        if !(1..=places).contains(&flights) {
            let why = format!(
                "front: {flights} flights over the {places} that the client has places for"
            );
            return Err(Cut::new(why));
        }
        let (held, standing) = (client.in_flight(), self.standing);
        if held != standing {
            let why = format!(
                "front: the client's count of flights is {held} and the front's {standing}"
            );
            return Err(Cut::new(why));
        }
        loop {
            self.turned(client, clock, take)?;
            let standing = self.standing;
            while client.ready() && client.in_flight() < flights as usize {
                let start_us = client.read(clock)?;
                let Some((intended_us, request)) = self.due(start_us) else {
                    break;
                };
                self.as_planned(request)?;
                client.start((intended_us, start_us), request, self.objects)?;
                self.standing += 1;
            }
            if self.standing == standing {
                break;
            }
        }
        Ok(self.next == self.rows.len() && self.owed.is_empty() && self.standing == 0)
    }

    /// Holds a fill to the plan: the class of its object is the one that the plan has at the same index.
    ///
    /// # Errors
    ///
    /// The cut names the key.
    fn as_planned(&self, request: Request) -> Result<(), Cut> {
        let asked = self.objects.classes.get(request.class);
        if request.op == Op::Fill && asked != self.planned.get(request.class) {
            let key = request.key;
            return Err(Cut::new(format!(
                "front: the class of key {key} is not the plan's"
            )));
        }
        Ok(())
    }

    /// Turns `client` once, and hands `take` the sample of each request of an open tape that ended.
    fn turned(
        &mut self,
        client: &mut TapeClient<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        take: &mut dyn FnMut(Sample) -> Result<(), Cut>,
    ) -> Result<(), Cut> {
        client.turn(clock, &mut |flight, outcome, end_us| {
            self.standing -= 1;
            match self.ended(&flight, outcome, end_us)? {
                Some(sample) => take(sample),
                None => Ok(()),
            }
        })
    }

    /// Counts `flight`, whose end the client read as `outcome` in the poll behind which the clock read `end_us`, owes the
    /// fill that the end asks for, and returns the sample of an open tape's request. The start of that sample is the
    /// reading of the turn in which the product's client took the request, behind the generation of a fill's bytes. For a
    /// request that it never took it is the flight's construction.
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

    /// The request to start at `at`, with its intended time. A load's row is due whenever a flight is free.
    fn due(&mut self, at: u64) -> Option<(u64, Request)> {
        if let Some(owed) = self.owed.pop_front() {
            return Some(owed);
        }
        let row = self.rows.get(self.next)?;
        // `Tape::checked` took the time of each row, and `tape` the sum of the largest with the begin.
        let timed = self.begin_us.zip(row.offset_us);
        let intended_us = timed.map_or(at, |(begin_us, offset_us)| begin_us + offset_us);
        if intended_us > at {
            return None;
        }
        self.next += 1;
        Some((intended_us, row.request))
    }
}
