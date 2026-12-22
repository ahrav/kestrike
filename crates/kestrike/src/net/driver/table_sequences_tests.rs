//! For each initial generation in [`GENERATIONS`], the cases cover every sequence of [`DEPTH`] calls over a closed argument set on a completion table with [`ENTRIES`] entries.
//!
//! The alphabet is [`Call`]. The walk offers calls that consume caller- or poller-held resources once per held resource. It offers `Call::Admitted` and `Call::Retired` for every entry in every state, including idle entries, under the key of the request the polling side holds for the entry or, where it holds none, under the last key a turn minted for the entry, which names no request any more. Every historical request remains eligible for `Call::Cancel` and for `Call::Take` at both [`EARLY_US`] and [`DEADLINE_US`], so the walk exercises stale tickets and stale keys.
//!
//! [`LIMITS`] keeps every buffer empty throughout the walk. A take or a turn at [`EARLY_US`] precedes every request's deadline; at [`DEADLINE_US`], any pending request is due.
//!
//! After each call, the walk checks three invariants. BOUNDED: the entry count stays at or below [`ENTRIES`] and equals [`State::in_use`], the model's count. The `Busy` and late counts match the model's; a refusal issues no ticket and changes no request, generation or late count, and a refused put returns its lent entry. GENERATIONS: a take returns the terminal written for the ticket's request. A stale ticket reads `Gone`, and cancellation returns false even after entry reuse. Each successive ticket for an entry advances its generation by one. A ticket at `u64::MAX` identifies the entry's final request. WORKING SET: each ticket names an entry below [`State::peak`], the most entries the model has counted in use at once together with those that retired at their last generation.
//!
//! The walk covers 15,742,569 sequences in 16,921,098 calls, which [`SEQUENCES`] and [`CALLS`] pin, and shows each outcome of [`OUTCOMES`] at least once. The negative control walks a table that ignores the generation a ticket names and fails the GENERATIONS check.
//!
//! Bounds: the walk covers call histories of length [`DEPTH`] over concrete arguments. The Kani harness initializes the table and every caller-held entry with the same symbolic generation.

use std::mem::replace;

use super::operation::{Limits, Outcome, Refusal, Request, Submit, Terminal};
use super::table::{Done, Lent, Started, Table, Taken, Ticket, Work};

const ENTRIES: usize = 2;
const DEPTH: usize = 6;
const GENERATIONS: [u64; 3] = [0, 1 << 32, u64::MAX];
const LIMITS: Limits = Limits {
    metadata_cap: 0,
    body_cap: 0,
};
const KEY: [u8; 32] = [9; 32];
const EARLY_US: u64 = 10;
const DEADLINE_US: u64 = 20;
const UNSHAPED: Request = Request::Invalidate { low: 1, high: 0 };
const PUT: Request = Request::Put {
    version: crate::storage::CacheVersion(1),
    metadata_len: 0,
    body_len: 0,
    ttl_ms: 1,
};

const MOST_CALLS: usize = 40;

const REACHED: &str = "a ticket reached a request other than its own";

#[derive(Clone, Copy, Debug)]
enum Asking {
    Get,
    Unshaped,
    Put,
}

/// `Cancel` and `Take` can target any historical request, including one with a stale ticket. `Admitted` and `Retired` can target any entry, including an idle entry.
#[derive(Clone, Copy, Debug)]
enum Call {
    Submit(Asking),
    Lend,
    Unlend { slot: usize },
    Put { slot: usize, valid: bool },
    Cancel { request: usize },
    Take { request: usize, now_us: u64 },
    Release { slot: usize },
    Next { now_us: u64 },
    Admitted { entry: usize },
    Publish { entry: usize, outcome: Outcome },
    Retired { entry: usize },
    Close,
    Stop,
}

#[derive(Clone, Copy)]
enum Seen {
    LendTaken,
    LendBusy,
    LendStopped,
    PutTaken,
    PutInvalid,
    PutStopped,
    SubmitTaken,
    SubmitBusy,
    SubmitInvalid,
    SubmitStopped,
    TakePending,
    TakePublished,
    TakeExpiring,
    TakeUnstarted,
    TakeStopped,
    TakeGone,
    CancelQueued,
    CancelDriven,
    CancelEnded,
    CancelFalse,
    NextStart,
    NextCancel,
    NextExpiry,
    NextNothing,
    PublishKept,
    PublishDropped,
    LateResult,
    Reused,
    Retired,
    StopEnded,
    Admission,
}

const OUTCOMES: [(Seen, &str); 31] = [
    (Seen::LendTaken, "a lend taken"),
    (Seen::LendBusy, "a lend refused busy"),
    (Seen::LendStopped, "a lend refused stopped"),
    (Seen::PutTaken, "a put taken"),
    (Seen::PutInvalid, "a put refused invalid"),
    (Seen::PutStopped, "a put refused stopped"),
    (Seen::SubmitTaken, "a submit taken"),
    (Seen::SubmitBusy, "a submit refused busy"),
    (Seen::SubmitInvalid, "a submit refused invalid"),
    (Seen::SubmitStopped, "a submit refused stopped"),
    (Seen::TakePending, "a take that reads pending"),
    (Seen::TakePublished, "a take of a published terminal"),
    (Seen::TakeExpiring, "a take that writes an expiry"),
    (Seen::TakeUnstarted, "a take of the expiry a turn wrote"),
    (Seen::TakeStopped, "a take of a stopped terminal"),
    (Seen::TakeGone, "a take that reads gone"),
    (Seen::CancelQueued, "a cancel of a queued request"),
    (Seen::CancelDriven, "a cancel of a driven request"),
    (Seen::CancelEnded, "a cancel of an unread terminal"),
    (Seen::CancelFalse, "a cancel that finds nothing"),
    (Seen::NextStart, "a turn that starts a request"),
    (Seen::NextCancel, "a turn that takes a cancel"),
    (Seen::NextExpiry, "a turn that expires a queued request"),
    (Seen::NextNothing, "a turn with no work"),
    (Seen::PublishKept, "a published terminal kept"),
    (Seen::PublishDropped, "a published terminal dropped"),
    (Seen::LateResult, "a late result counted"),
    (Seen::Reused, "an entry used again at the next generation"),
    (Seen::Retired, "an entry retired at the last generation"),
    (Seen::StopEnded, "a stop that ends a request"),
    (
        Seen::Admission,
        "a taken terminal that carries its admission",
    ),
];

#[derive(Default)]
struct Tally {
    seen: [u64; OUTCOMES.len()],
    sequences: u64,
    calls: u64,
}

impl Tally {
    fn note(&mut self, seen: Seen) {
        self.seen[seen as usize] += 1;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Ending {
    outcome: Outcome,
    decided_us: u64,
    end_us: u64,
    admitted_us: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Writer {
    Polling,
    Turn,
    Stop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Standing {
    Queued,
    Driven,
    /// `Writer` identifies who produced the unread terminal; `Ending` records what a take returns.
    Ended(Writer, Ending),
    Taken,
    Cancelled,
}

/// `Asked` tracks an accepted request from both the caller's and the polling side's perspectives.
#[derive(Clone, Copy)]
struct Asked {
    ticket: Ticket,
    standing: Standing,
    /// The admission the polling side reported while the request was driven.
    admitted_us: Option<u64>,
    /// The polling side started the request and has yet to report it retired.
    owed: bool,
    /// The caller still holds the terminal returned by a take.
    read: bool,
}

impl Asked {
    fn live(&self) -> bool {
        matches!(
            self.standing,
            Standing::Queued | Standing::Driven | Standing::Ended(..)
        )
    }

    /// Whether the request keeps its entry in use.
    fn outstanding(&self) -> bool {
        self.live() || self.owed || self.read
    }
}

const UNASKED: Asked = Asked {
    ticket: Ticket {
        entry: 0,
        generation: 0,
    },
    standing: Standing::Cancelled,
    admitted_us: None,
    owed: false,
    read: false,
};

/// The polling side retains the request's `Submit` until it publishes the terminal, and the key its start carried until the request retires.
#[derive(Clone)]
enum Polled {
    Nothing,
    Started(usize, Started, Submit),
    Published(usize, Started),
}

/// `State` pairs the table with a model of caller and polling-side holdings.
#[derive(Clone)]
struct State {
    table: Table,
    /// The generation both entries started at.
    generation: u64,
    asked: [Asked; DEPTH],
    count: usize,
    lents: [Option<Lent>; ENTRIES],
    dones: [Option<(usize, Done)>; ENTRIES],
    polled: [Polled; ENTRIES],
    /// The last key a turn minted for each entry.
    keys: [Option<Started>; ENTRIES],
    /// `cancels` stores entry indices for pending cancellation notices.
    cancels: [Option<usize>; ENTRIES],
    closed: bool,
    busy: u64,
    late: u64,
    history: [Call; DEPTH],
    len: usize,
    /// The most that [`State::in_use`] and [`State::spent`] have counted together behind a lend or a ticket.
    peak: usize,
}

fn vacant<T>(slots: &[Option<T>; ENTRIES]) -> usize {
    let vacant = slots.iter().position(Option::is_none);
    vacant.expect("each entry has at most one buffer, terminal or cancel out")
}

fn mark(request: usize) -> u64 {
    request as u64 + 1
}

impl State {
    fn new(table: Table, generation: u64) -> Self {
        Self {
            table,
            generation,
            asked: [UNASKED; DEPTH],
            count: 0,
            lents: [None, None],
            dones: [None, None],
            polled: [Polled::Nothing, Polled::Nothing],
            keys: [None; ENTRIES],
            cancels: [None; ENTRIES],
            closed: false,
            busy: 0,
            late: 0,
            history: [Call::Close; DEPTH],
            len: 0,
            peak: 0,
        }
    }

    #[track_caller]
    fn hold(&self, held: bool, broken: &str) {
        let history = &self.history[..self.len];
        assert!(held, "{broken}, behind the calls {history:?}");
    }

    fn requests(&self) -> &[Asked] {
        &self.asked[..self.count]
    }

    fn in_use(&self) -> usize {
        let lent = self.lents.iter().flatten().count();
        let outstanding = |asked: &&Asked| asked.outstanding();
        lent + self.requests().iter().filter(outstanding).count()
    }

    fn spent(&self) -> usize {
        let last = |asked: &&Asked| asked.ticket.generation == u64::MAX && !asked.outstanding();
        self.requests().iter().filter(last).count()
    }

    fn refused(&mut self) -> Option<Refusal> {
        if self.closed {
            return Some(Refusal::Stopped);
        }
        if self.in_use() + self.spent() < ENTRIES {
            return None;
        }
        self.busy += 1;
        Some(Refusal::Busy)
    }

    fn lend(&mut self, tally: &mut Tally) {
        let expected = self.refused();
        let lent = self.table.lend(EARLY_US);
        let agreed = lent.as_ref().err() == expected.as_ref();
        self.hold(agreed, "a lend answered other than the model expects");
        match lent {
            Ok(lent) => {
                let stamped = lent.attempted_us() == EARLY_US;
                self.hold(
                    stamped,
                    "a lent buffer carries another time than its lend's",
                );
                let slot = vacant(&self.lents);
                self.lents[slot] = Some(lent);
                self.peak = self.peak.max(self.in_use() + self.spent());
                tally.note(Seen::LendTaken);
            }
            Err(Refusal::Busy) => tally.note(Seen::LendBusy),
            Err(_) => tally.note(Seen::LendStopped),
        }
    }

    fn put(&mut self, slot: usize, valid: bool, tally: &mut Tally) {
        let lent = self.lents[slot]
            .take()
            .expect("the call names a lent buffer");
        let (request, unshaped) = match valid {
            true => (Request::Get, None),
            false => (UNSHAPED, Some(Refusal::Invalid)),
        };
        let expected = if self.closed {
            Some(Refusal::Stopped)
        } else {
            unshaped
        };
        let intended_us = mark(self.count);
        let queued = (self.table).put(lent, KEY, request, intended_us, DEADLINE_US, EARLY_US);
        let agreed = queued.err() == expected;
        self.hold(agreed, "a put answered other than the model expects");
        match queued {
            Ok(ticket) => {
                self.issue(ticket, tally);
                tally.note(Seen::PutTaken);
            }
            Err(Refusal::Invalid) => tally.note(Seen::PutInvalid),
            Err(_) => tally.note(Seen::PutStopped),
        }
    }

    fn submit(&mut self, asking: Asking, tally: &mut Tally) {
        let (request, expected) = match asking {
            Asking::Get => (Request::Get, self.refused()),
            Asking::Unshaped => (UNSHAPED, self.refused().or(Some(Refusal::Invalid))),
            Asking::Put => (PUT, self.refused().or(Some(Refusal::Invalid))),
        };
        let intended_us = mark(self.count);
        let queued = (self.table).submit(KEY, request, intended_us, DEADLINE_US, EARLY_US);
        let agreed = queued.err() == expected;
        self.hold(agreed, "a submit answered other than the model expects");
        match queued {
            Ok(ticket) => {
                self.issue(ticket, tally);
                tally.note(Seen::SubmitTaken);
            }
            Err(Refusal::Busy) => tally.note(Seen::SubmitBusy),
            Err(Refusal::Invalid) => tally.note(Seen::SubmitInvalid),
            Err(Refusal::Stopped) => tally.note(Seen::SubmitStopped),
        }
    }

    fn issue(&mut self, ticket: Ticket, tally: &mut Tally) {
        let within = (ticket.entry as usize) < ENTRIES;
        self.hold(within, "a ticket names an entry past the table");
        let same = |asked: &&Asked| asked.ticket.entry == ticket.entry;
        let expected = match self.requests().iter().rev().find(same) {
            Some(last) => {
                let returned = !last.outstanding();
                self.hold(
                    returned,
                    "an entry took a request while its last one kept it",
                );
                tally.note(Seen::Reused);
                last.ticket.generation.checked_add(1)
            }
            None => Some(self.generation),
        };
        let next = Some(ticket.generation) == expected;
        self.hold(
            next,
            "a ticket names another generation than its entry's next",
        );
        self.asked[self.count] = Asked {
            ticket,
            standing: Standing::Queued,
            ..UNASKED
        };
        self.count += 1;
        self.peak = self.peak.max(self.in_use() + self.spent());
        let low = (ticket.entry as usize) < self.peak;
        self.hold(
            low,
            "a ticket names an entry at or above the most the table held in use at once",
        );
    }

    fn take(&mut self, request: usize, now_us: u64, tally: &mut Tally) {
        let asked = self.asked[request];
        let taken = self.table.take(asked.ticket, now_us);
        let (expected, seen) = match asked.standing {
            Standing::Queued | Standing::Driven if now_us >= DEADLINE_US => {
                let ending = Ending {
                    outcome: Outcome::Expired,
                    decided_us: now_us,
                    end_us: now_us,
                    admitted_us: asked.admitted_us,
                };
                (Some(ending), Seen::TakeExpiring)
            }
            Standing::Queued | Standing::Driven => (None, Seen::TakePending),
            Standing::Ended(Writer::Polling, ending) => (Some(ending), Seen::TakePublished),
            Standing::Ended(Writer::Turn, ending) => (Some(ending), Seen::TakeUnstarted),
            Standing::Ended(Writer::Stop, ending) => (Some(ending), Seen::TakeStopped),
            Standing::Taken | Standing::Cancelled => (None, Seen::TakeGone),
        };
        match taken {
            Taken::Gone => self.hold(!asked.live(), "a take found no unread request"),
            Taken::Pending { deadline_us } => {
                self.hold(asked.live(), REACHED);
                let early = expected.is_none() && deadline_us == DEADLINE_US;
                self.hold(early, "a take read pending where a terminal was due");
            }
            Taken::Done(done) => {
                let terminal = done.terminal();
                let own = asked.live() && terminal.intended_us == mark(request);
                self.hold(own, REACHED);
                let read = Ending {
                    outcome: terminal.outcome,
                    decided_us: terminal.decided_us,
                    end_us: done.end_us(),
                    admitted_us: terminal.admitted_us,
                };
                let written = Some(read) == expected && terminal.attempted_us == EARLY_US;
                self.hold(written, "a take read another terminal than its request's");
                if read.admitted_us.is_some() {
                    tally.note(Seen::Admission);
                }
                let slot = vacant(&self.dones);
                self.dones[slot] = Some((request, done));
                self.asked[request].standing = Standing::Taken;
                self.asked[request].read = true;
            }
        }
        tally.note(seen);
    }

    fn cancel(&mut self, request: usize, tally: &mut Tally) {
        let asked = self.asked[request];
        let cancelled = self.table.cancel(asked.ticket);
        if !asked.live() {
            self.hold(!cancelled, REACHED);
            return tally.note(Seen::CancelFalse);
        }
        self.hold(cancelled, "a cancel found no unread request");
        tally.note(match asked.standing {
            Standing::Queued => Seen::CancelQueued,
            Standing::Driven => Seen::CancelDriven,
            _ => Seen::CancelEnded,
        });
        if asked.standing == Standing::Driven {
            let slot = vacant(&self.cancels);
            self.cancels[slot] = Some(asked.ticket.entry as usize);
        }
        self.asked[request].standing = Standing::Cancelled;
    }

    fn next(&mut self, now_us: u64, tally: &mut Tally) {
        let work = self.table.next(now_us);
        if let Some(entry) = self.cancels[0] {
            self.cancels = [self.cancels[1], None];
            let told =
                matches!(work, Some(Work::Cancel { started }) if started.entry as usize == entry);
            self.hold(told, "a turn took other than the oldest cancel first");
            return tally.note(Seen::NextCancel);
        }
        let queued = |asked: &Asked| asked.standing == Standing::Queued;
        let head = match self.closed {
            true => None,
            false => self.requests().iter().position(queued),
        };
        let due = now_us >= DEADLINE_US;
        match (head, work) {
            (None, None) => tally.note(Seen::NextNothing),
            (Some(request), Some(Work::Expired { entry })) => {
                let oldest = due && entry == self.asked[request].ticket.entry;
                self.hold(
                    oldest,
                    "a turn expired other than the oldest queued request",
                );
                let ending = Ending {
                    outcome: Outcome::Expired,
                    decided_us: now_us,
                    end_us: now_us,
                    admitted_us: None,
                };
                self.asked[request].standing = Standing::Ended(Writer::Turn, ending);
                tally.note(Seen::NextExpiry);
            }
            (Some(request), Some(Work::Start { started, submit })) => {
                let (entry, ticket) = (started.entry, self.asked[request].ticket);
                let oldest = !due
                    && (entry, started.generation) == (ticket.entry, ticket.generation)
                    && submit.intended_us == mark(request);
                self.hold(
                    oldest,
                    "a turn started other than the oldest queued request",
                );
                let whole = (submit.attempted_us, submit.deadline_us) == (EARLY_US, DEADLINE_US)
                    && (submit.request, submit.key) == (Request::Get, KEY);
                self.hold(whole, "a turn started a request other than as submitted");
                let free = matches!(self.polled[entry as usize], Polled::Nothing);
                self.hold(free, "a turn started a request for an entry still polled");
                self.asked[request].standing = Standing::Driven;
                self.asked[request].owed = true;
                self.polled[entry as usize] = Polled::Started(request, started, submit);
                self.keys[entry as usize] = Some(started);
                tally.note(Seen::NextStart);
            }
            _ => self.hold(false, "a turn handed out other than the model expects"),
        }
    }

    /// The key a polling call for `entry` carries: the one of the request the polling side holds for it, else the last one a turn minted for it, else one at the table's first generation. The last two name no request the polling side owes anything for.
    fn key(&self, entry: usize) -> Started {
        let first = Started {
            entry: entry as u32,
            generation: self.generation,
        };
        match &self.polled[entry] {
            Polled::Started(_, started, _) | Polled::Published(_, started) => *started,
            Polled::Nothing => self.keys[entry].unwrap_or(first),
        }
    }

    fn admitted(&mut self, entry: usize) {
        self.table.admitted(self.key(entry), EARLY_US);
        if let Polled::Started(request, ..) = &self.polled[entry] {
            let asked = &mut self.asked[*request];
            if asked.standing == Standing::Driven {
                asked.admitted_us = Some(EARLY_US);
            }
        }
    }

    fn publish(&mut self, entry: usize, outcome: Outcome, tally: &mut Tally) {
        let polled = replace(&mut self.polled[entry], Polled::Nothing);
        let Polled::Started(request, started, submit) = polled else {
            panic!("the call names a started request");
        };
        let terminal = Terminal::of(submit, outcome, EARLY_US);
        let kept = self.table.publish(started, terminal, DEADLINE_US);
        let driven = self.asked[request].standing == Standing::Driven;
        self.hold(
            kept == Ok(driven),
            "a publish answered other than the model expects",
        );
        if driven {
            let ending = Ending {
                outcome,
                decided_us: EARLY_US,
                end_us: DEADLINE_US,
                admitted_us: None,
            };
            self.asked[request].standing = Standing::Ended(Writer::Polling, ending);
            tally.note(Seen::PublishKept);
        } else {
            tally.note(Seen::PublishDropped);
            if outcome == Outcome::Complete {
                self.late += 1;
                tally.note(Seen::LateResult);
            }
        }
        self.polled[entry] = Polled::Published(request, started);
    }

    fn retired(&mut self, entry: usize) {
        let applied = self.table.retired(self.key(entry));
        let Polled::Published(request, _) = self.polled[entry] else {
            self.hold(
                !applied,
                "a retirement applied for an entry with no published request",
            );
            return;
        };
        self.hold(applied, "a published request's retirement did not apply");
        self.polled[entry] = Polled::Nothing;
        self.asked[request].owed = false;
        // Retirement discards any pending cancel for `entry`.
        let kept = self.cancels.map(|told| told.filter(|at| *at != entry));
        self.cancels = match kept {
            [None, later] => [later, None],
            kept => kept,
        };
    }

    fn stop(&mut self, tally: &mut Tally) {
        self.table.stop(DEADLINE_US);
        (self.closed, self.cancels) = (true, [None; ENTRIES]);
        let mut ended = false;
        for asked in &mut self.asked[..self.count] {
            if matches!(asked.standing, Standing::Queued | Standing::Driven) {
                let ending = Ending {
                    outcome: Outcome::Stopped,
                    decided_us: DEADLINE_US,
                    end_us: DEADLINE_US,
                    admitted_us: asked.admitted_us,
                };
                asked.standing = Standing::Ended(Writer::Stop, ending);
                ended = true;
            }
        }
        if ended {
            tally.note(Seen::StopEnded);
        }
    }

    /// After each `call`, `apply` checks the table's counters and flags against the model.
    fn apply(&mut self, call: Call, tally: &mut Tally) {
        self.history[self.len] = call;
        self.len += 1;
        let spent = self.spent();
        match call {
            Call::Submit(asking) => self.submit(asking, tally),
            Call::Lend => self.lend(tally),
            Call::Unlend { slot } => {
                let lent = self.lents[slot]
                    .take()
                    .expect("the call names a lent buffer");
                self.table.unlend(lent);
            }
            Call::Put { slot, valid } => self.put(slot, valid, tally),
            Call::Cancel { request } => self.cancel(request, tally),
            Call::Take { request, now_us } => self.take(request, now_us, tally),
            Call::Release { slot } => {
                let taken = self.dones[slot].take();
                let (request, done) = taken.expect("the call names a taken terminal");
                self.table.release(done);
                self.asked[request].read = false;
            }
            Call::Next { now_us } => self.next(now_us, tally),
            Call::Admitted { entry } => self.admitted(entry),
            Call::Publish { entry, outcome } => self.publish(entry, outcome, tally),
            Call::Retired { entry } => self.retired(entry),
            Call::Close => {
                self.table.close();
                self.closed = true;
            }
            Call::Stop => self.stop(tally),
        }
        let counters = self.table.counters();
        let in_use = counters.entries_in_use as usize;
        let bounded = in_use <= ENTRIES && in_use == self.in_use();
        self.hold(
            bounded,
            "the entries in use are past the table's or other than the model's",
        );
        let counted = (counters.busy, counters.late_results) == (self.busy, self.late);
        self.hold(counted, "the busy or late count is other than the model's");
        let queued = |asked: &Asked| asked.standing == Standing::Queued;
        let waiting =
            self.closed || self.cancels[0].is_some() || self.requests().iter().any(queued);
        let flagged = (self.table.closed(), self.table.waiting()) == (self.closed, waiting);
        self.hold(
            flagged,
            "the table is closed or waiting where the model is not",
        );
        if self.spent() > spent {
            tally.note(Seen::Retired);
        }
    }

    fn offered(&self) -> Offered {
        let mut offered = Offered {
            calls: [Call::Close; MOST_CALLS],
            count: 0,
        };
        offered.push(Call::Lend);
        for slot in 0..ENTRIES {
            if self.lents[slot].is_some() {
                offered.push(Call::Unlend { slot });
                offered.push(Call::Put { slot, valid: true });
                offered.push(Call::Put { slot, valid: false });
            }
        }
        for asking in [Asking::Get, Asking::Unshaped, Asking::Put] {
            offered.push(Call::Submit(asking));
        }
        for request in 0..self.count {
            offered.push(Call::Cancel { request });
            for now_us in [EARLY_US, DEADLINE_US] {
                offered.push(Call::Take { request, now_us });
            }
        }
        for slot in 0..ENTRIES {
            if self.dones[slot].is_some() {
                offered.push(Call::Release { slot });
            }
        }
        for now_us in [EARLY_US, DEADLINE_US] {
            offered.push(Call::Next { now_us });
        }
        for entry in 0..ENTRIES {
            offered.push(Call::Admitted { entry });
            if matches!(self.polled[entry], Polled::Started(..)) {
                for outcome in [Outcome::Complete, Outcome::Expired] {
                    offered.push(Call::Publish { entry, outcome });
                }
            }
            offered.push(Call::Retired { entry });
        }
        offered.push(Call::Close);
        offered.push(Call::Stop);
        offered
    }
}

struct Offered {
    calls: [Call; MOST_CALLS],
    count: usize,
}

impl Offered {
    fn push(&mut self, call: Call) {
        self.calls[self.count] = call;
        self.count += 1;
    }
}

fn walk(state: &State, tally: &mut Tally) {
    let offered = state.offered();
    for &call in &offered.calls[..offered.count] {
        let mut next = state.clone();
        next.apply(call, tally);
        tally.calls += 1;
        if next.len == DEPTH {
            tally.sequences += 1;
        } else {
            walk(&next, tally);
        }
    }
}

fn enumerate(build: impl Fn(u64) -> Table) -> Tally {
    let mut tally = Tally::default();
    for generation in GENERATIONS {
        walk(&State::new(build(generation), generation), &mut tally);
    }
    tally
}

const SEQUENCES: u64 = 15_742_569;
const CALLS: u64 = 16_921_098;

#[test]
fn every_sequence_of_six_calls_keeps_the_table_bounded_and_each_ticket_to_its_own_request() {
    let tally = enumerate(|generation| Table::starting_at(ENTRIES as u32, LIMITS, generation));
    eprintln!(
        "{} sequences of six calls, {} calls",
        tally.sequences, tally.calls
    );
    for (seen, outcome) in OUTCOMES {
        assert!(
            tally.seen[seen as usize] > 0,
            "no sequence showed {outcome}"
        );
    }
    assert_eq!(
        (tally.sequences, tally.calls),
        (SEQUENCES, CALLS),
        "the walk covers another count of sequences or calls than the module states"
    );
}

#[test]
#[should_panic(expected = "a ticket reached a request other than its own")]
fn negative_control_a_table_that_forgets_generations_lets_a_ticket_reach_another_request() {
    enumerate(|generation| {
        Table::starting_at(ENTRIES as u32, LIMITS, generation).forgetting_generations()
    });
}
