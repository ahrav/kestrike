//! For each initial generation in [`GENERATIONS`], the cases cover every sequence of [`DEPTH`] calls over a closed argument set on a completion table with [`ENTRIES`] entries.
//!
//! The alphabet is [`Call`]. The walk offers calls that consume caller- or poller-held resources once per held resource. It offers `Call::Admitted` and `Call::Retired` for every entry in every state, including idle entries, under the key of the start the polling side holds for the entry or, where it holds none, under the last key a turn minted for the entry, which names no start any more. Every historical request remains eligible for `Call::Cancel` and for `Call::Take` at both [`EARLY_US`] and [`DEADLINE_US`], so the walk exercises stale tickets and stale keys. A start the polling side holds goes back through `Call::Unstarted`, under its own key and with its own buffer. Three calls offer the table what is not its own: `Call::Swapped` returns one start with the other start's buffer, `Call::Crossed` publishes one start's terminal under the other start's key, and `Call::Foreign` returns, for a lent entry, the loan another table of the same build made of that entry.
//!
//! [`LIMITS`] gives every buffer one byte, so each entry's buffer stands at an address of its own. A take or a turn at [`EARLY_US`] precedes every request's deadline; at [`DEADLINE_US`], any pending request is due.
//!
//! After each call, the walk checks four invariants. BOUNDED: the entry count stays at or below [`ENTRIES`] and equals [`State::in_use`], the model's count. The `Busy` and late counts match the model's; a refusal issues no ticket and changes no request, generation or late count, and a refused put returns its lent entry. GENERATIONS: a take returns the terminal written for the ticket's request. A stale ticket reads `Gone`, and cancellation returns false even after entry reuse. Each successive ticket for an entry advances its generation by one. A ticket at `u64::MAX` identifies the entry's final request. Each start bears a higher dispatch number than every start before it, and a cancel carries the key of the start that is out. ONE BUFFER: each entry's buffer stands in exactly one place, in its entry, with a `Lent`, with the polling side, in its unread terminal or in a `Done`, and at its own address there; a buffer that is not the entry's own comes back refused. ONE TERMINAL: a take reads the terminal first written for its request, a publication behind that terminal or behind a cancel is dropped, and a start whose admission was reported does not go back, so no start is answered twice. A sequence can end with a start still out, which the walk does not hold to an answer.
//!
//! A state holds real buffers, which a copy of it would hold at other addresses, so the walk copies no state: it builds each one by its calls, from a new table. It covers 17,287,412 sequences in 18,541,622 calls, which [`SEQUENCES`] and [`CALLS`] pin, and shows each outcome of [`OUTCOMES`] at least once. Four negative controls each walk a table with one planted defect and fail the check of one invariant: a table that ignores the generation a ticket names fails GENERATIONS; one that leaves in use the entry of a start returned behind its request's end fails BOUNDED; one that does not hold a returning loan to the place its buffer left from fails ONE BUFFER; and one that stamps an admission only while its request is driven fails ONE TERMINAL.
//!
//! Bounds: the walk covers call histories of length [`DEPTH`] over concrete arguments. It makes no call of `Table::discharge`, the stop's discharge of what the polling side owes, which the cases of `net::driver::table_tests` hold by example and no walk checks. The Kani harness initializes the table and every caller-held entry with the same symbolic generation.

use std::cmp::Reverse;
use std::mem::{replace, swap};

use super::operation::{Limits, Outcome, Refusal, Request, Submit, Terminal, place_of};
use super::table::{Done, Lent, Plant, Started, Table, Taken, Ticket, Work};

const ENTRIES: usize = 2;
const DEPTH: usize = 6;
const GENERATIONS: [u64; 3] = [0, 1 << 32, u64::MAX];
const LIMITS: Limits = Limits {
    metadata_cap: 0,
    body_cap: 1,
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

const MOST_CALLS: usize = 48;

const REACHED: &str = "a ticket reached a request other than its own";
const UNBOUNDED: &str = "the entries in use are past the table's or other than the model's";
const STRAYED: &str = "a buffer stands in another place than its entry's one";
const REANSWERED: &str = "a terminal was written twice or a start answered twice";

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
    Unlend {
        slot: usize,
    },
    Put {
        slot: usize,
        valid: bool,
    },
    Cancel {
        request: usize,
    },
    Take {
        request: usize,
        now_us: u64,
    },
    Release {
        slot: usize,
    },
    Next {
        now_us: u64,
    },
    Admitted {
        entry: usize,
    },
    Publish {
        entry: usize,
        outcome: Outcome,
    },
    Retired {
        entry: usize,
    },
    /// The start the polling side holds for `entry` goes back, under its own key and with its own buffer.
    Unstarted {
        entry: usize,
    },
    /// Entry 0's start goes back with entry 1's buffer.
    Swapped,
    /// Entry 1's terminal is published under entry 0's key.
    Crossed,
    /// The loan another table made of the entry of the lent buffer in `slot` is returned to this table.
    Foreign {
        slot: usize,
    },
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
    ReturnQueued,
    ReturnEnded,
    ReturnRefused,
    Restarted,
    SwapRefused,
    CrossRefused,
    ForeignRefused,
}

const OUTCOMES: [(Seen, &str); 38] = [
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
    (
        Seen::ReturnQueued,
        "a returned start that waits in its entry again",
    ),
    (
        Seen::ReturnEnded,
        "a start returned behind its request's end",
    ),
    (
        Seen::ReturnRefused,
        "a return refused behind a reported admission",
    ),
    (
        Seen::Restarted,
        "a returned start started again under another dispatch number",
    ),
    (
        Seen::SwapRefused,
        "a start refused with another start's buffer",
    ),
    (
        Seen::CrossRefused,
        "a terminal refused under another start's key",
    ),
    (Seen::ForeignRefused, "a loan of another table handed back"),
];

struct Tally {
    seen: [u64; OUTCOMES.len()],
    sequences: u64,
    calls: u64,
}

impl Default for Tally {
    fn default() -> Self {
        Self {
            seen: [0; OUTCOMES.len()],
            sequences: 0,
            calls: 0,
        }
    }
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
    /// The polling side reported an admission under the key of the request's start, in any standing: the start is the driver's.
    reported: bool,
    /// The count of the walk's calls at the request's last return unstarted; zero for a request that did not go back or started again since.
    back: usize,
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
    reported: false,
    back: 0,
    owed: false,
    read: false,
};

/// The polling side retains the request's `Submit` until it publishes the terminal, and the key its start carried until the request retires.
enum Polled {
    Nothing,
    Started(usize, Started, Submit),
    Published(usize, Started),
}

/// `State` pairs the table with a model of caller and polling-side holdings.
struct State {
    table: Table,
    /// The generation both entries started at.
    generation: u64,
    /// The place of each entry's buffer, as the new table held it.
    homes: [(usize, usize); ENTRIES],
    /// The highest dispatch number a start bore.
    dispatched: u64,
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
        let home = |at| table.kept(at).expect("a new table holds every buffer");
        Self {
            homes: [home(0), home(1)],
            dispatched: 0,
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
        let queued = queued.expect("the table takes a loan of its own");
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
            // No sequence of this model contains its table.
            Err(Refusal::Contained) => self.hold(
                false,
                "a table no call contained refused a submit as contained",
            ),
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
            let told = matches!(work, Some(Work::Cancel { started }) if started == self.key(entry));
            self.hold(
                told,
                "a turn took other than the oldest cancel first, under its start's key",
            );
            return tally.note(Seen::NextCancel);
        }
        // A returned start stands ahead of the others, the last returned first; the others stand in submit order.
        let queued = |(_, asked): &(usize, &Asked)| asked.standing == Standing::Queued;
        let first = |(request, asked): &(usize, &Asked)| (Reverse(asked.back), *request);
        let listed = self.requests().iter().enumerate().filter(queued);
        let head = match self.closed {
            true => None,
            false => listed.min_by_key(first).map(|(request, _)| request),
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
                let numbered = started.dispatch > self.dispatched;
                self.hold(numbered, "two starts bear one dispatch number");
                self.dispatched = started.dispatch;
                if replace(&mut self.asked[request].back, 0) > 0 {
                    tally.note(Seen::Restarted);
                }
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
            dispatch: 0,
        };
        match &self.polled[entry] {
            Polled::Started(_, started, _) | Polled::Published(_, started) => *started,
            Polled::Nothing => self.keys[entry].unwrap_or(first),
        }
    }

    fn admitted(&mut self, entry: usize) {
        let applied = self.table.admitted(self.key(entry), EARLY_US);
        let Polled::Started(request, ..) = self.polled[entry] else {
            return self.hold(
                !applied,
                "an admission applied for an entry with no start out",
            );
        };
        self.hold(
            applied,
            "the admission of a start that is out did not apply",
        );
        let asked = &mut self.asked[request];
        asked.reported = true;
        if asked.standing == Standing::Driven {
            asked.admitted_us = Some(EARLY_US);
        }
    }

    /// The cancel notice of `entry` goes with its request's retirement, and with the return of its start.
    fn unnotice(&mut self, entry: usize) {
        let kept = self.cancels.map(|told| told.filter(|at| *at != entry));
        self.cancels = match kept {
            [None, later] => [later, None],
            kept => kept,
        };
    }

    /// ONE TERMINAL: a start whose admission was reported is the driver's and is answered by its terminal alone, so its return is refused; any other start goes back whole.
    fn unstarted(&mut self, entry: usize, tally: &mut Tally) {
        let polled = replace(&mut self.polled[entry], Polled::Nothing);
        let Polled::Started(request, started, submit) = polled else {
            panic!("the call names a started request");
        };
        let reported = self.asked[request].reported;
        match self.table.unstarted(started, submit) {
            Ok(()) => {
                self.hold(!reported, REANSWERED);
                self.asked[request].owed = false;
                if self.asked[request].standing == Standing::Driven {
                    self.asked[request].standing = Standing::Queued;
                    self.asked[request].back = self.len;
                    tally.note(Seen::ReturnQueued);
                } else {
                    self.unnotice(entry);
                    tally.note(Seen::ReturnEnded);
                }
            }
            Err(submit) => {
                self.hold(
                    reported,
                    "a start with no admission reported did not go back",
                );
                self.polled[entry] = Polled::Started(request, started, submit);
                tally.note(Seen::ReturnRefused);
            }
        }
    }

    /// The starts the polling side holds for both entries, taken out of the model.
    fn both(&mut self) -> [(usize, Started, Submit); ENTRIES] {
        [0, 1].map(
            |entry| match replace(&mut self.polled[entry], Polled::Nothing) {
                Polled::Started(request, started, submit) => (request, started, submit),
                _ => panic!("the call names two started requests"),
            },
        )
    }

    /// ONE BUFFER: entry 0's start goes back with entry 1's buffer, and comes back refused.
    fn swapped(&mut self, tally: &mut Tally) {
        let [(first, key, mut crossed), (second, other, mut submit)] = self.both();
        swap(&mut crossed.buffer, &mut submit.buffer);
        match self.table.unstarted(key, crossed) {
            Ok(()) => self.asked[first].owed = false,
            Err(mut back) => {
                swap(&mut back.buffer, &mut submit.buffer);
                self.polled[0] = Polled::Started(first, key, back);
                tally.note(Seen::SwapRefused);
            }
        }
        self.polled[1] = Polled::Started(second, other, submit);
    }

    /// ONE BUFFER: entry 1's terminal is published under entry 0's key, and comes back refused.
    fn crossed(&mut self, tally: &mut Tally) {
        let [(first, key, kept), (second, other, submit)] = self.both();
        let (intended_us, attempted_us) = (submit.intended_us, submit.attempted_us);
        let terminal = Terminal::of(submit, Outcome::Complete, EARLY_US);
        let Err(terminal) = self.table.publish(key, terminal, DEADLINE_US) else {
            return self.hold(false, STRAYED);
        };
        let submit = Submit {
            key: KEY,
            request: Request::Get,
            intended_us,
            attempted_us,
            deadline_us: DEADLINE_US,
            buffer: terminal.into_buffer(),
        };
        self.polled = [
            Polled::Started(first, key, kept),
            Polled::Started(second, other, submit),
        ];
        tally.note(Seen::CrossRefused);
    }

    /// ONE BUFFER: a table of the same build lends the entry that the lent buffer in `slot` is of, and that loan, offered to this table, comes back whole: the table that lent it takes it.
    fn foreign(&mut self, slot: usize, tally: &mut Tally) {
        let own = self.lents[slot].as_mut();
        let place = place_of(own.expect("the call names a lent buffer").buffer());
        let entry = self.homes.iter().position(|home| *home == place);
        let Some(entry) = entry else {
            return self.hold(false, STRAYED);
        };
        let mut twin = Table::starting_at(ENTRIES as u32, LIMITS, self.generation);
        let mut lend = || twin.lend(EARLY_US).expect("a new table lends each entry");
        let (first, second) = (lend(), lend());
        let theirs = if entry == 0 { first } else { second };
        // A loan this table takes stands in its entry beside the entry's own, which the check of the buffers behind this call reads.
        if let Err(back) = self.table.unlend(theirs) {
            tally.note(Seen::ForeignRefused);
            self.hold(twin.unlend(back).is_ok(), STRAYED);
        }
    }

    /// ONE BUFFER: each entry's buffer stands in one place and at its own address there. The entry's own slot shows it at home or with a queued request, and the model's holdings show it with a `Lent`, with the polling side, in the unread terminal a publication wrote, or in a `Done`.
    fn buffers(&mut self) {
        for entry in 0..ENTRIES {
            let home = self.homes[entry];
            let kept = self.table.kept(entry as u32);
            self.hold(kept.is_none_or(|place| place == home), STRAYED);
            let lent = |lent: &mut Lent| usize::from(place_of(lent.buffer()) == home);
            let lent: usize = self.lents.iter_mut().flatten().map(lent).sum();
            let polled = |polled: &&Polled| matches!(polled, Polled::Started(_, _, submit) if place_of(&submit.buffer) == home);
            let polled = self.polled.iter().filter(polled).count();
            let taken = |(_, done): &&(usize, Done)| done.terminal().stands_at(home);
            let taken = self.dones.iter().flatten().filter(taken).count();
            let unread = |asked: &&Asked| {
                asked.ticket.entry as usize == entry
                    && matches!(asked.standing, Standing::Ended(Writer::Polling, _))
            };
            let unread = self.requests().iter().filter(unread).count();
            let places = usize::from(kept.is_some()) + lent + polled + taken + unread;
            self.hold(places == 1, STRAYED);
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
            kept.is_ok(),
            "a publish answered other than the model expects",
        );
        self.hold(kept != Ok(true) || driven, REANSWERED);
        self.hold(
            kept != Ok(false) || !driven,
            "a publication was dropped ahead of any terminal or cancel",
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
        self.unnotice(entry);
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
                self.table.unlend(lent).unwrap();
            }
            Call::Put { slot, valid } => self.put(slot, valid, tally),
            Call::Cancel { request } => self.cancel(request, tally),
            Call::Take { request, now_us } => self.take(request, now_us, tally),
            Call::Release { slot } => {
                let taken = self.dones[slot].take();
                let (request, done) = taken.expect("the call names a taken terminal");
                self.table.release(done).unwrap();
                self.asked[request].read = false;
            }
            Call::Next { now_us } => self.next(now_us, tally),
            Call::Admitted { entry } => self.admitted(entry),
            Call::Publish { entry, outcome } => self.publish(entry, outcome, tally),
            Call::Retired { entry } => self.retired(entry),
            Call::Unstarted { entry } => self.unstarted(entry, tally),
            Call::Swapped => self.swapped(tally),
            Call::Crossed => self.crossed(tally),
            Call::Foreign { slot } => self.foreign(slot, tally),
            Call::Close => {
                self.table.close();
                self.closed = true;
            }
            Call::Stop => self.stop(tally),
        }
        self.buffers();
        let counters = self.table.counters();
        let in_use = counters.entries_in_use as usize;
        let bounded = in_use <= ENTRIES && in_use == self.in_use();
        self.hold(bounded, UNBOUNDED);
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
        for (slot, lent) in self.lents.iter().enumerate() {
            if lent.is_some() {
                offered.push(Call::Unlend { slot });
                offered.push(Call::Put { slot, valid: true });
                offered.push(Call::Put { slot, valid: false });
                offered.push(Call::Foreign { slot });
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
        for (slot, done) in self.dones.iter().enumerate() {
            if done.is_some() {
                offered.push(Call::Release { slot });
            }
        }
        for now_us in [EARLY_US, DEADLINE_US] {
            offered.push(Call::Next { now_us });
        }
        for (entry, polled) in self.polled.iter().enumerate() {
            offered.push(Call::Admitted { entry });
            if matches!(polled, Polled::Started(..)) {
                for outcome in [Outcome::Complete, Outcome::Expired] {
                    offered.push(Call::Publish { entry, outcome });
                }
                offered.push(Call::Unstarted { entry });
            }
            offered.push(Call::Retired { entry });
        }
        if (self.polled.iter()).all(|polled| matches!(polled, Polled::Started(..))) {
            offered.push(Call::Swapped);
            offered.push(Call::Crossed);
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

/// Walks every call `state` offers. A state's buffers stand at their own addresses, which a copy would not keep, so each next state is built by its calls from a new table.
fn walk(state: &State, build: &impl Fn(u64) -> Table, tally: &mut Tally) {
    let offered = state.offered();
    for &call in &offered.calls[..offered.count] {
        let mut next = State::new(build(state.generation), state.generation);
        for &past in &state.history[..state.len] {
            next.apply(past, tally);
        }
        next.apply(call, tally);
        tally.calls += 1;
        if next.len == DEPTH {
            tally.sequences += 1;
        } else {
            walk(&next, build, tally);
        }
    }
}

fn enumerate(build: impl Fn(u64) -> Table) -> Tally {
    let mut tally = Tally::default();
    for generation in GENERATIONS {
        walk(
            &State::new(build(generation), generation),
            &build,
            &mut tally,
        );
    }
    tally
}

const SEQUENCES: u64 = 17_287_412;
const CALLS: u64 = 18_541_622;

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

/// The walk over `plant`, a planted defect of the table.
fn planted(plant: Plant) {
    enumerate(|generation| Table::starting_at(ENTRIES as u32, LIMITS, generation).planted(plant));
}

#[test]
#[should_panic(expected = "the entries in use are past the table's or other than the model's")]
fn negative_control_a_returned_start_s_entry_left_in_use_breaks_the_bound() {
    planted(Plant::ReturnKept);
}

#[test]
#[should_panic(expected = "a buffer stands in another place than its entry's one")]
fn negative_control_a_loan_not_held_to_its_place_brings_another_table_s_buffer_home() {
    planted(Plant::LoanUnplaced);
}

#[test]
#[should_panic(expected = "a terminal was written twice or a start answered twice")]
fn negative_control_an_admission_stamped_while_driven_alone_lets_an_admitted_start_go_back() {
    planted(Plant::StampDrivenAlone);
}
