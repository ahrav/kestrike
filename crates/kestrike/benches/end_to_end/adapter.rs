//! The adapter: the measuring driver's client interface over the hosted client's handle.
//!
//! The adapter holds each request the driver's call left with it in a slot, under the request's
//! first deadline: the clock at the driver's call plus the wait of its kind. The clock is read
//! once for a call, behind the check for room and ahead of the copy of a put's content into
//! its slot, so the time of that copy is a part of the put's wait. It owns no thread.
//! The driver's thread calls its turn, which takes each open ticket once, without waiting, then
//! submits again each held request whose time has come, and returns.
//!
//! In a run whose settings file names a `page_command` the adapter holds the program's two
//! children and answers the driver's ask of the volume's statistics page through the child of
//! the asked bound, on the seam's clock; `page.rs` states the children, the wait of an ask
//! and the form an answer is held to. With no children it answers none, as the interface's
//! provided body does.
//!
//! The adapter answers the driver's ask of a stop, which stands ahead of each turn, with the
//! name of the signal that asked the program to stop: the record of the library's guard of
//! the stop signals, which the program holds around its client. The record is the process's
//! and no call of a cache, so it stands outside the seam.
//!
//! Invariants owned by this module:
//!
//! - DECIDED ONCE: every request the adapter admitted is handed to the driver once. A slot's
//!   request ends at the latest at the turn behind its first deadline: a take at or behind a
//!   deadline answers with a terminal, and a held request is refused there, as is a request
//!   whose submit the handle refuses because its own reading of the clock has reached that
//!   deadline. So the driver hears `Busy` only while every slot holds a request with a
//!   deadline, which is room that returns.
//! - NO REPLAY: a request is submitted again only where it is known unsent: the table refused
//!   the submit for want of an entry, or the request ended `OwnerUnavailable`, or as a put
//!   `NotStarted`. A put that ended `Unknown` or `Expired` is handed over as failed and never
//!   submitted again, and so is every request a submit of which was refused `Stopped` or
//!   `Contained`.
//! - TIMELY HIT: a hit is the bytes of a completion taken ahead of the request's first
//!   deadline, by a reading of the clock behind the take. A completion taken at or behind that
//!   deadline is no hit, whatever its own instants read. The adapter keeps no stamp and no
//!   figure of a request.
//! - COPIES: a hit costs one copy, from the completion into the driver's decision, beside the
//!   runtime's own into the entry. A put costs one copy into its slot, at the driver's call,
//!   which a second submit of a put known unsent needs, and the loan's write at each submit.
//! - NEVER A STALE COUNT: at a phase's bound the port's six counts are handed over only from a
//!   snapshot whose read of the port stands at or behind the bound's own reading of the clock,
//!   and each count is missing otherwise.
//! - THE THREAD IS READ AT A BOUND, AND NO BOUND'S WAIT IS IN A PHASE: the runtime's polling
//!   thread turns the client's poll, and the adapter's thread turns none of it. At a phase's
//!   bound the adapter reads that thread's CPU time through the seam, from the thread's own
//!   clock, once: behind an opening bound's last snapshot and ahead of a closing bound's
//!   first, so what the thread runs while a bound waits for a read of the port is in no
//!   phase. THE COUNT AND THE LONGEST TURN SPEAK OF ONE RANGE: each snapshot of a phase's
//!   begin opens a span of turns at its own count, so the span stands open at the count that
//!   the opening line states, and the closing line states the count of one snapshot, the
//!   bound's first, whatever a later snapshot of the bound counts, and a longest turn of
//!   that count alone. Where the first snapshot counts a turn above the opening line's count
//!   and the runtime states no longest turn, which a seam that gives no such member does
//!   not, the last turn it counts has not published its length, and the bound waits for it:
//!   while less than `port_wait_us` has passed since its reading of the clock it starts a
//!   further snapshot, and the line states the longest turn of the first one that counts
//!   the same turns and whose last counted turn has. A snapshot that counts a further turn
//!   ahead of that length states its longest turn over a turn of the bound's wait, so
//!   behind it no snapshot states the longest turn of the first count: the closing line
//!   then states the first snapshot's count and no longest turn, as it does where that time
//!   ends first. A closing line of `load`, `steady` or `saturation` that states a CPU time,
//!   a count above its opening line's and no longest turn is one at which `measure-pair`
//!   refuses the driver's file, so a run in which such a bound closed one of those phases
//!   gives no record. A reading the seam did not give is absent from the answer and never a
//!   zero.
//! - AN OPEN IS ANSWERED OR STOPS: in a run with children the adapter returns from the ask of
//!   the saturation's open behind the end of that edge's command alone: with the command's
//!   answer in the form, or with no line, which stops the run ahead of the span, since a
//!   request that a command still running placed later could be served inside the span. No
//!   answer at the close stops nothing: the span has ended, and the file states that reading
//!   as unanswered. The adapter holds the command's end and its answer's form and nothing of
//!   what the command left under way: that a command which ends at status 0 at the open
//!   leaves no work of the open for the span is the command's duty, which `program.rs` states
//!   and no code checks.

use std::collections::BTreeMap;
use std::mem;

use kestrike::native::hosted::{Outcome, Refusal, Ticket};

use super::client::{Admission, Bound, Client, Counters, Decided, Decision, Poll, Port, Readings};
use super::page::Children;
use super::samples::Phase;

/// The cache version every put carries.
const VERSION: u64 = 1;

/// The wire statuses of a failed put that the adapter hands over as refused; a failed put with
/// another status, or with none, is handed over as failed. The list is the adapter's own
/// reading of the wire's list and no claim of a cause.
const PUT_REFUSED: std::ops::RangeInclusive<u16> = 3..=10;

/// The header's statement of [`PUT_REFUSED`]: the sum of two to the power of each such status,
/// which is 2,040.
const PUT_REFUSED_STATUSES: u64 = (1 << 11) - (1 << 3);

/// The header's statement of the copies of a put's content into the adapter's slot: one, at
/// the driver's call, beside the loan's write at each submit.
const PUT_STAGING_COPIES: u64 = 1;

/// What a take of a ticket found, as the handle's take answers.
pub(crate) enum Taken<D> {
    Pending,
    Done(D),
    Gone,
}

/// The calls the adapter and the program make of a hosted client, each as the handle answers
/// it: the clock, a get, a loan with its write and its put, a take, the counters with a span
/// of turns opened or without, and the polling thread's CPU time, each one call of the handle;
/// the peer rows, which are a reading of those counters; and the host's
/// wall clock for the header. The handle and the cases' double implement it. The seam holds no
/// wait, no cancel and no invalidate.
pub(crate) trait Hosted {
    type Loan: Loan;
    type Done: Done;

    /// The runtime's monotonic clock, in microseconds.
    fn now_us(&self) -> u64;

    /// The wall clock, in microseconds since the Unix epoch.
    fn unix_us(&self) -> u64;

    fn get(&self, key: [u8; 32], intended_us: u64, deadline_us: u64) -> Result<Ticket, Refusal>;

    fn lend(&self) -> Result<Self::Loan, Refusal>;

    fn take(&self, ticket: Ticket) -> Taken<Self::Done>;

    /// Whether a peer row of the counters shows an active session, and `None` where the
    /// counters hold no peer row.
    fn active(&self) -> Option<bool>;

    fn snapshot(&self) -> Snapshot;

    /// [`Hosted::snapshot`] whose read also opens a span of the polling thread's turns at the
    /// snapshot's own count: from this call on a snapshot states the longest turn among the
    /// turns counted above that count.
    fn opening(&self) -> Snapshot;

    /// The CPU time of the runtime's polling thread, in microseconds, cumulative, read at the
    /// call from that thread's own CPU-time clock; `None` where the read gave none.
    fn poll_cpu_us(&self) -> Option<u64>;
}

/// One entry's buffer on loan, written through a call that copies.
pub(crate) trait Loan {
    /// Copies `bytes` behind what the loan holds, and returns false, with nothing copied,
    /// where they pass the room left.
    fn write(&mut self, bytes: &[u8]) -> bool;

    /// Submits the bytes written as the object of `key`: `lengths` are the metadata's and the
    /// body's.
    fn put(
        self,
        key: [u8; 32],
        version: u64,
        lengths: (u32, u32),
        ttl_ms: u32,
        intended_us: u64,
        deadline_us: u64,
    ) -> Result<Ticket, Refusal>;
}

/// One request's completion.
pub(crate) trait Done {
    fn outcome(&self) -> Outcome;

    /// The owner's wire status, where the completion carries one.
    fn status(&self) -> Option<u16>;

    /// The index of the endpoint whose reply decided the request.
    fn endpoint(&self) -> Option<u32>;

    /// The instant at which the client's engine admitted the request.
    fn admitted_us(&self) -> Option<u64>;

    fn metadata_len(&self) -> u32;

    /// A complete get's bytes, metadata then body.
    fn bytes(&self) -> &[u8];
}

/// One read of the handle's counters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// The handle's counters, each under its field path. A counter the handle does not have
    /// is absent.
    pub(crate) counters: BTreeMap<String, u64>,
    /// The six counts of the port as its last read left them.
    pub(crate) port: Port,
    /// The instant of that read on the runtime's clock, and `None` where no read of the port
    /// stands: none was made yet, or the port's counts are withdrawn for the runtime's life.
    pub(crate) port_read_us: Option<u64>,
    /// The cumulative count of the polling thread's turns.
    pub(crate) turns: Option<u64>,
    /// What the runtime states of the longest turn of the span that the last opening snapshot
    /// began, in microseconds: `None` where the seam gives no such member, `Some(None)` where
    /// the runtime states none, and else the longest turn among the turns counted in the span.
    pub(crate) longest_us: Option<Option<u64>>,
}

/// The adapter's settings, each a value of the settings file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tuning {
    /// The most requests the adapter holds at once.
    pub(crate) slots: usize,
    /// The wait of a get and of a put, from the driver's call to the request's first deadline.
    pub(crate) get_wait_us: u64,
    pub(crate) put_wait_us: u64,
    /// The life of a put's object.
    pub(crate) put_ttl_ms: u32,
    /// The time a request known unsent waits ahead of its next submit.
    pub(crate) pause_us: u64,
    /// The time from a bound's reading of the clock inside which the adapter starts a further
    /// snapshot: at a phase's bound for a read of the port that reaches the bound, and at a
    /// closing bound for the length of the last turn its first snapshot counts.
    pub(crate) port_wait_us: u64,
}

#[derive(Clone, Copy)]
enum State {
    /// The handle holds the request under this ticket.
    Open(Ticket),
    /// The request is known unsent, and is submitted again once the clock reads the instant.
    Held(u64),
}

/// One request the adapter holds.
struct Slot {
    token: u64,
    key: [u8; 32],
    /// A put's content, metadata then body, with the metadata's length; `None` for a get.
    put: Option<(Vec<u8>, usize)>,
    /// The request's first deadline, which every submit of it carries.
    deadline_us: u64,
    state: State,
}

/// What a submit or a taken completion leaves of a request: the slot's next state, or the
/// request's end as the driver hears it, with the owner's index and the instant of the engine's
/// admission where a completion gave them.
enum Left {
    Kept(State),
    Ended(Decision, Option<u64>, Option<u64>),
}

/// The counts of the failed puts of one phase, by wire status, `None` for a put with none.
pub(crate) type Statuses = BTreeMap<Option<u16>, u64>;

/// The measuring driver's client over `H`.
pub(crate) struct Adapter<H> {
    hosted: H,
    tuning: Tuning,
    members: BTreeMap<String, u64>,
    slots: Vec<Slot>,
    /// The requests that ended at the driver's call, for the next turn to hand over.
    ended: Vec<Decided>,
    /// Each measured phase the driver named at its begin, in order, with its failed puts.
    statuses: Vec<(Phase, Statuses)>,
    /// The children that answer the driver's asks of the volume's page, in a run that has
    /// them.
    children: Option<Children>,
    /// Why the open of the saturation's span got no answer, where it got none.
    unopened: Option<&'static str>,
    /// The count of the polling thread's turns that the last opening bound's answer stated:
    /// the count at which the span of the phase's longest turn stands open.
    opened_turns: Option<u64>,
}

/// Applies `left` to `slot`: keeps the slot in its next state and returns true, or appends the
/// request's end to `decided` and returns false.
fn settle(slot: &mut Slot, left: Left, decided: &mut Vec<Decided>) -> bool {
    match left {
        Left::Kept(state) => {
            slot.state = state;
            true
        }
        Left::Ended(decision, owner, engine_us) => {
            decided.push(Decided {
                token: slot.token,
                decision,
                owner,
                engine_us,
            });
            false
        }
    }
}

impl<H: Hosted> Adapter<H> {
    /// An adapter over `hosted` that holds no request. `members` are the settings read as whole
    /// numbers, under their names, which the header states beside the adapter's own two:
    /// `put_refused_statuses` and `put_staging_copies`.
    pub(crate) fn new(hosted: H, tuning: Tuning, mut members: BTreeMap<String, u64>) -> Self {
        members.insert("put_refused_statuses".to_owned(), PUT_REFUSED_STATUSES);
        members.insert("put_staging_copies".to_owned(), PUT_STAGING_COPIES);
        Adapter {
            hosted,
            tuning,
            members,
            slots: Vec::new(),
            ended: Vec::new(),
            statuses: Vec::new(),
            children: None,
            unopened: None,
            opened_turns: None,
        }
    }

    /// The adapter with the run's `children`, which answer the driver's asks of the volume's
    /// page from here on. They end with the adapter, at the run's end.
    pub(crate) fn asking(mut self, children: Option<Children>) -> Self {
        self.children = children;
        self
    }

    /// AN OPEN IS ANSWERED OR STOPS: why the open of the saturation's span got no answer, and
    /// `None` where it was answered or not asked.
    pub(crate) fn unopened(&self) -> Option<&'static str> {
        self.unopened
    }

    /// Each measured phase the driver named at its begin, in the run's order, with the count
    /// of its failed puts, counted ahead of the word the adapter gives the put: a put whose
    /// completion read failed, under its wire status or under `None` where it has none, and
    /// under `None` as well a put whose submit found admission closed for good. A put that
    /// ends otherwise is counted nowhere. A phase with no entry was not reached, which is no
    /// count of zero.
    pub(crate) fn statuses(&self) -> &[(Phase, Statuses)] {
        &self.statuses
    }

    /// Counts a failed put under the phase the driver named last.
    fn count(&mut self, status: Option<u16>) {
        if let Some((_, counts)) = self.statuses.last_mut() {
            *counts.entry(status).or_default() += 1;
        }
    }

    /// Submits `slot`'s request under its first deadline, at the clock's reading `now_us`.
    fn submit(&mut self, slot: &Slot, now_us: u64) -> Left {
        let submitted = match &slot.put {
            None => self.hosted.get(slot.key, now_us, slot.deadline_us),
            Some((content, metadata)) => self.hosted.lend().and_then(|mut loan| {
                let body = u32::try_from(content.len() - metadata).ok();
                match u32::try_from(*metadata).ok().zip(body) {
                    Some(lengths) if loan.write(content) => {
                        let (ttl_ms, deadline_us) = (self.tuning.put_ttl_ms, slot.deadline_us);
                        loan.put(slot.key, VERSION, lengths, ttl_ms, now_us, deadline_us)
                    }
                    // Bytes past the entry's room are no request the handle takes.
                    _ => Err(Refusal::Invalid),
                }
            }),
        };
        match submitted {
            Ok(ticket) => Left::Kept(State::Open(ticket)),
            // The table holds no free entry: the request is kept for the next turn's submit.
            Err(Refusal::Busy) => Left::Kept(State::Held(now_us)),
            // The handle reads its own clock behind `now_us`, and a put's copies stand between
            // the two: at the driver's call the one into its slot, and at each submit the
            // loan's write. A request it finds at its first deadline was not sent inside it,
            // which is the deadline's refusal; ahead of the deadline the refusal is a fault of
            // the request's form, which no later submit can serve.
            Err(Refusal::Invalid) => match self.hosted.now_us() >= slot.deadline_us {
                true => Left::Ended(Decision::Refused, None, None),
                false => Left::Ended(Decision::Failed, None, None),
            },
            // Admission is closed for good, by a stop or by a containment, so no later submit
            // can serve the request. A put that ends so is counted as a failed put with no
            // status.
            Err(Refusal::Stopped | Refusal::Contained) => {
                if slot.put.is_some() {
                    self.count(None);
                }
                Left::Ended(Decision::Failed, None, None)
            }
        }
    }

    /// What the completion `done` leaves of `slot`'s request, by the row of its outcome.
    fn read(&mut self, slot: &Slot, done: &H::Done) -> Left {
        let (owner, engine_us) = (done.endpoint().map(u64::from), done.admitted_us());
        let ended = |decision| Left::Ended(decision, owner, engine_us);
        match (done.outcome(), slot.put.is_some()) {
            (Outcome::Complete, false) => {
                // The clock is read behind the take: a completion taken late is no hit.
                let timely = self.hosted.now_us() < slot.deadline_us;
                let parts = (done.bytes()).split_at_checked(done.metadata_len() as usize);
                match parts.filter(|_| timely) {
                    Some((metadata, body)) => ended(Decision::Hit {
                        metadata: metadata.to_vec(),
                        body: body.to_vec(),
                    }),
                    None => ended(Decision::Failed),
                }
            }
            (Outcome::Missing, false) => ended(Decision::Miss),
            (Outcome::Pressure, false) => ended(Decision::Refused),
            (Outcome::Published, true) => ended(Decision::Published),
            (Outcome::Failed, true) => {
                let status = done.status();
                self.count(status);
                match status.is_some_and(|status| PUT_REFUSED.contains(&status)) {
                    true => ended(Decision::Refused),
                    false => ended(Decision::Failed),
                }
            }
            // Nothing of the request was sent: it keeps its slot inside its first deadline.
            (Outcome::OwnerUnavailable, _) | (Outcome::NotStarted, true) => {
                let now_us = self.hosted.now_us();
                match now_us < slot.deadline_us {
                    true => Left::Kept(State::Held(now_us.saturating_add(self.tuning.pause_us))),
                    false => Left::Ended(Decision::Refused, None, None),
                }
            }
            (Outcome::Failed, false)
            | (
                Outcome::Unknown
                | Outcome::Expired
                | Outcome::Cancelled
                | Outcome::Stopped
                | Outcome::Contained,
                _,
            ) => ended(Decision::Failed),
            // An outcome of another operation than the request's.
            (Outcome::Complete | Outcome::Missing | Outcome::Pressure, true)
            | (Outcome::Published | Outcome::NotStarted, false)
            | (Outcome::Acknowledged, _) => ended(Decision::Failed),
        }
    }

    /// What a turn leaves of `slot`'s request: an open ticket is taken once, without waiting,
    /// and a held request is refused at its first deadline or submitted again once its time
    /// has come.
    fn turn(&mut self, slot: &Slot) -> Left {
        match slot.state {
            State::Open(ticket) => match self.hosted.take(ticket) {
                Taken::Pending => Left::Kept(State::Open(ticket)),
                Taken::Done(done) => self.read(slot, &done),
                // The adapter takes a ticket once to its completion and cancels none.
                Taken::Gone => Left::Ended(Decision::Failed, None, None),
            },
            State::Held(again_us) => match self.hosted.now_us() {
                now_us if now_us >= slot.deadline_us => Left::Ended(Decision::Refused, None, None),
                now_us if now_us >= again_us => self.submit(slot, now_us),
                _ => Left::Kept(State::Held(again_us)),
            },
        }
    }

    /// Whether every slot holds a request, each of which ends by its first deadline.
    fn full(&self) -> bool {
        self.slots.len() >= self.tuning.slots
    }

    /// Takes the driver's call into a slot, with its first deadline `wait_us` behind `called_us`,
    /// the clock's reading at the call, and submits it as intended at that reading. The caller
    /// reads the clock ahead of what it stages for the request, and this path reads none for the
    /// deadline: a request whose wait passed while it was staged gets no new wait, and the
    /// handle's refusal of it ends it as the deadline's refusal. `put` is a put's content with
    /// its metadata's length. A request that ends at this submit is handed over by the next turn
    /// and holds no slot.
    pub(super) fn admit(
        &mut self,
        token: u64,
        key: u64,
        put: Option<(Vec<u8>, usize)>,
        called_us: u64,
        wait_us: u64,
    ) -> Admission {
        // A key is the tape's number in the first eight bytes, least first, then zeros.
        let mut named = [0; 32];
        named[..8].copy_from_slice(&key.to_le_bytes());
        let mut slot = Slot {
            token,
            key: named,
            put,
            deadline_us: called_us.saturating_add(wait_us),
            state: State::Held(called_us),
        };
        let left = self.submit(&slot, called_us);
        if settle(&mut slot, left, &mut self.ended) {
            self.slots.push(slot);
        }
        Admission::Admitted
    }
}

impl<H: Hosted> Client for Adapter<H> {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        if self.full() {
            return Admission::Busy;
        }
        let called_us = self.hosted.now_us();
        self.admit(token, key, None, called_us, self.tuning.get_wait_us)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        if self.full() {
            return Admission::Busy;
        }
        // The reading stands ahead of the copy, whose time grows with the object.
        let called_us = self.hosted.now_us();
        let content = [metadata, body].concat();
        let put = Some((content, metadata.len()));
        self.admit(token, key, put, called_us, self.tuning.put_wait_us)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        decided.append(&mut self.ended);
        // Every open ticket is taken ahead of a held request's submit, which can then have the
        // entry that a taken completion returned.
        for held in [false, true] {
            let mut slots = mem::take(&mut self.slots);
            slots.retain_mut(|slot| {
                if matches!(slot.state, State::Held(_)) != held {
                    return true;
                }
                let left = self.turn(slot);
                settle(slot, left, decided)
            });
            self.slots = slots;
        }
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.members.clone()
    }

    fn now_us(&self) -> u64 {
        self.hosted.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.hosted.unix_us()
    }

    /// Answers a phase's bound with the handle's counters by name, its runtime's thread as the
    /// one that turns the poll with the runtime's count of that thread's turns, and the port's
    /// six counts as NEVER A STALE COUNT holds them: the clock is read, then snapshots are
    /// taken with no turn between them until one holds a read of the port at or behind that
    /// reading or `port_wait_us` has passed. A snapshot that holds no read of the port ends the
    /// wait for the port at once.
    ///
    /// THE THREAD IS READ AT A BOUND, AND NO BOUND'S WAIT IS IN A PHASE: the answer takes the
    /// polling thread's CPU time from that thread's own clock, one read whatever the count of
    /// the snapshots. An opening bound reads it behind its last snapshot and a closing bound
    /// ahead of its first, so what the thread runs while a bound waits for a read of the port
    /// stands in no phase.
    ///
    /// THE COUNT AND THE LONGEST TURN SPEAK OF ONE RANGE: at a begin each snapshot opens a
    /// span of turns at its own count, and the answer states the count of the last and no
    /// longest turn. At an end the answer states the count of the bound's first snapshot,
    /// whatever a later snapshot of the same wait counts: the turns that later snapshots
    /// count ran while the bound waited, and are in no phase. The longest turn is stated for
    /// that count alone. The first snapshot gives it. Where that one counts a turn above the
    /// opening answer's count and the runtime states no longest turn, which a seam that
    /// gives no such member does not, the last turn it counts has not published its length,
    /// and the bound waits for it: it starts a further snapshot while less than
    /// `port_wait_us` has passed since its reading of the clock, and the first later
    /// snapshot that counts the same turns and whose last counted turn has published gives
    /// the longest turn. A later snapshot that counts a further turn ahead of that length
    /// states its longest turn over that turn, so the bound waits for the turn no longer,
    /// and the answer states the first snapshot's count and no longest turn, as it does
    /// where that time ends first. The reader of a driver's file, `measure-pair`, refuses a
    /// file at a closing line of `load`, `steady` or `saturation` that states a CPU time, a
    /// count above its opening line's and no longest turn: a run in which such a bound
    /// closed one of those phases gives no record.
    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        if bound == Bound::Begin && phase != Phase::ReadBack {
            self.statuses.push((phase, Statuses::new()));
        }
        let (opens, opened_turns) = (bound == Bound::Begin, self.opened_turns);
        let at_us = self.hosted.now_us();
        let closed_cpu_us = (!opens).then(|| self.hosted.poll_cpu_us());
        let taken = |hosted: &H| match opens {
            true => hosted.opening(),
            false => hosted.snapshot(),
        };
        let stale = |snapshot: &Snapshot| snapshot.port_read_us.is_some_and(|read| read < at_us);
        // The runtime states the longest turn or its absence, a turn stands counted in the
        // span, and none is stated: the last counted turn has not published its length.
        let under_way = |snapshot: &Snapshot| {
            let counted = (snapshot.turns).zip(opened_turns);
            !opens
                && snapshot.longest_us == Some(None)
                && counted.is_some_and(|(now, then)| now > then)
        };
        // The longest turn that a closing snapshot states for its own count.
        let settled =
            |snapshot: &Snapshot| (!under_way(snapshot)).then(|| snapshot.longest_us.flatten());
        let mut snapshot = taken(&self.hosted);
        // A closing bound states the count of its first snapshot, and a longest turn of that
        // count alone.
        let first_turns = snapshot.turns;
        let mut closed = settled(&snapshot);
        // Whether the bound still waits for the last turn that its first snapshot counts.
        let mut awaited = closed.is_none();
        while (stale(&snapshot) || awaited)
            && self.hosted.now_us().saturating_sub(at_us) < self.tuning.port_wait_us
        {
            snapshot = taken(&self.hosted);
            if awaited {
                // A snapshot of another count states its longest turn over a further turn,
                // which ran inside this wait: behind it no snapshot states the longest turn
                // of the first count.
                let same = snapshot.turns == first_turns;
                closed = settled(&snapshot).filter(|_| same);
                awaited = same && closed.is_none();
            }
        }
        if opens {
            self.opened_turns = snapshot.turns;
        }
        let read = snapshot.port_read_us.is_some_and(|read| read >= at_us);
        let (turns, longest_us) = match opens {
            true => (snapshot.turns, None),
            false => (first_turns, closed.flatten()),
        };
        Counters {
            port: if read { snapshot.port } else { Port::default() },
            handle: snapshot.counters,
            poll: Poll::Runtime(Readings {
                turns,
                cpu_us: closed_cpu_us.unwrap_or_else(|| self.hosted.poll_cpu_us()),
                longest_us,
            }),
        }
    }

    /// Answers the driver's ask of the volume's page through the child of `bound`, on the
    /// seam's clock, and answers `None` in a run with no children. An answer in the form is
    /// handed over as its lines, at either bound. AN OPEN IS ANSWERED OR STOPS: an open with
    /// no answer is handed over as no line, which the interface states as a stop, and its
    /// reason is kept. A close with no answer is handed over as the one line of a reading
    /// that gave none, of the state `unanswered`, with the reason.
    fn page(&mut self, bound: Bound) -> Option<Vec<String>> {
        let (children, hosted) = (self.children.as_mut()?, &self.hosted);
        let lines = match (children.ask(bound, || hosted.now_us()), bound) {
            (Ok(lines), _) => lines,
            (Err(reason), Bound::Begin) => {
                self.unopened = Some(reason);
                Vec::new()
            }
            (Err(reason), Bound::End) => {
                let state = "{\"page\":\"close\",\"state\":\"unanswered\"";
                vec![format!("{state},\"failed\":\"{reason}\"}}")]
            }
        };
        Some(lines)
    }

    /// Answers the driver's ask of a stop with the name of the signal that asked the program
    /// to stop, as the library's guard of the stop signals recorded it, and `None` while none
    /// did, as in a process that holds no such guard.
    fn asked_to_stop(&self) -> Option<&'static str> {
        kestrike::native::StopRequest::asked()
    }
}
