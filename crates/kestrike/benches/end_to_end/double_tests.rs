//! The cases' double of the hosted handle: a table of requests behind the adapter's seam, with a
//! clock that a case steps by hand or that steps at each reading, and that a case can hold
//! still, a store that answers a get
//! with what a put published, and a script that ends a key's next submit otherwise. It logs
//! each call of the seam, so a case reads the calls' order and their count, and runs a case's
//! hook at each answer that leaves the program waiting. As a client that
//! started, it is its own handle, and its stop closes its admission and reports a release
//! that ran whole.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use kestrike::native::ReleaseReport;
use kestrike::native::hosted::{Outcome, Refusal, StopReport, Ticket};

use super::adapter::{Done, Hosted, Loan, Snapshot, Taken};
use super::program::Running;

/// How a completion reads: its outcome, the owner's status, the deciding endpoint and the
/// instant of the engine's admission.
pub(super) type Ending = (Outcome, Option<u16>, Option<u32>, Option<u64>);

/// What the script makes of one submit of a key.
#[derive(Clone, Copy, Debug)]
pub(super) enum Step {
    /// The store's own answer: a put is published, and a get hits what its key holds.
    Store,
    /// The submit is refused.
    Refuse(Refusal),
    /// The request is taken and its completion reads so at the next take.
    End(Ending),
    /// The request is taken and stays pending; a take at or behind its deadline reads the
    /// outcome.
    Pend(Outcome),
}

/// One call of the seam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Call {
    Active(Option<bool>),
    Get(u64),
    Lend,
    Put(u64),
    Take(u32),
    Snapshot,
}

/// A put as the table took it: its bytes, its metadata's and its body's length, its version
/// and its life in milliseconds.
pub(super) type Put = (Vec<u8>, (u32, u32), u64, u32);

/// One request the table took.
pub(super) struct Request {
    /// The key as the seam's call named it, and the tape's number it holds.
    pub(super) name: [u8; 32],
    pub(super) key: u64,
    /// `None` for a get.
    pub(super) put: Option<Put>,
    pub(super) deadline_us: u64,
    step: Step,
    taken: bool,
}

#[derive(Default)]
pub(super) struct Table {
    pub(super) now_us: u64,
    /// What each reading of the clock adds to it.
    pub(super) tick_us: u64,
    /// Holds the clock: a reading adds nothing to it while this answers true for the count
    /// of the snapshots taken so far.
    pub(super) held: Option<Box<dyn Fn(u64) -> bool>>,
    /// The entries of the table, each held by a loan or by a request until its take.
    pub(super) entries: usize,
    /// The bytes an entry's buffer holds.
    pub(super) room: usize,
    pub(super) stopped: bool,
    /// Each key's object as its last published put left it: the bytes and the metadata's
    /// length.
    pub(super) store: BTreeMap<u64, (Vec<u8>, u32)>,
    /// The steps of each key's next submits, in order; a key with none takes `Step::Store`.
    pub(super) script: BTreeMap<u64, VecDeque<Step>>,
    /// What each read of the peer rows answers, in order; the last one stays.
    pub(super) active: VecDeque<Option<bool>>,
    /// What each read of the counters answers, in order; the last one stays.
    pub(super) snapshots: VecDeque<Snapshot>,
    /// The count of the poll's turns that the snapshot of each call states, by the call's
    /// place among the snapshots.
    pub(super) turns: Option<fn(u64) -> Option<u64>>,
    /// The polling thread's CPU time that each read of its clock answers, by the read's place
    /// among those reads and the count of the snapshots taken ahead of it, and no reading
    /// where this is `None`.
    pub(super) cpu_us: Option<fn(u64, u64) -> Option<u64>>,
    /// The count of the reads of the polling thread's clock.
    pub(super) cpu_reads: u64,
    /// The made turns of the polling thread, in the order of their count: each turn's length
    /// in microseconds, and `None` for a turn that is counted and has not returned from its
    /// call. A double with `None` here states no longest turn, as a seam that gives none; one
    /// with made turns states the longest turn as the hosted handle does: of the span that
    /// the last opening snapshot began, where a turn is counted in it and the last counted
    /// turn has returned.
    pub(super) made: Option<Vec<Option<u64>>>,
    /// The count of made turns at the last opening snapshot, and `None` while none was taken.
    pub(super) opened: Option<usize>,
    /// Whether a read that opens no span is a closing one, which ends the open span as the
    /// hosted handle's closing call does. Where this is false such a read ends nothing and
    /// states every made turn, as the handle's plain read does.
    pub(super) closes: bool,
    /// The count of made turns at which a closing read ended the span that the last opening
    /// snapshot began, and `None` while that span stands open or none was opened.
    pub(super) ended: Option<usize>,
    /// The length of one turn that the polling thread makes and returns ahead of each
    /// snapshot's own read, by the snapshot's place among the snapshots.
    pub(super) turn_us: Option<fn(u64) -> u64>,
    /// The place of one snapshot among the snapshots, and the length with which the last made
    /// turn returns ahead of that snapshot's read.
    pub(super) returns: Option<(u64, u64)>,
    /// The place of one snapshot among the snapshots, and the length of one turn that is
    /// counted and returns ahead of that snapshot's read, behind what `returns` makes there.
    pub(super) follows: Option<(u64, u64)>,
    /// The place of one snapshot among the snapshots, and the reading the clock is set to as
    /// that snapshot is taken.
    pub(super) set: Option<(u64, u64)>,
    /// What a case runs at each answer that leaves the program waiting: a read of the peer
    /// rows that shows no active session, and a take of a request that stays pending. It
    /// runs inside the call, ahead of its answer, and reads nothing of the table.
    pub(super) waits: Option<Box<dyn Fn()>>,
    pub(super) requests: Vec<Request>,
    pub(super) calls: Vec<Call>,
    loans: usize,
}

/// A handle to one table, as the hosted handle is one to its runtime's.
#[derive(Clone, Default)]
pub(super) struct Double(pub(super) Rc<RefCell<Table>>);

/// The tape's number that a request's key names.
fn numbered(key: [u8; 32]) -> u64 {
    u64::from_le_bytes(key[..8].try_into().expect("eight bytes"))
}

impl Table {
    /// The count of the snapshots taken so far.
    pub(super) fn snapshots(&self) -> u64 {
        let snapshots = self.calls.iter().filter(|call| **call == Call::Snapshot);
        snapshots.count() as u64
    }

    /// One read of the counters, which opens a span of the made turns at its own count where
    /// `opens`. Either read is one snapshot of the seam's log. A read that opens no span states
    /// every made turn, as the hosted handle's plain read does, unless the table `closes`:
    /// then it states the made turns as the handle's closing call does. The first such read
    /// of an open span ends it at its own count, each such read of an ended span states that
    /// count, and the longest turn is of the span's turns up to it. An opening read states
    /// every made turn, and the longest turn among the turns made above the count of the last
    /// opening read, those above a span's end among them, as the handle's opening call does.
    fn read(&mut self, opens: bool) -> Snapshot {
        let call = self.snapshots();
        self.calls.push(Call::Snapshot);
        if let Some((_, now_us)) = self.set.filter(|(at, _)| *at == call) {
            self.now_us = now_us;
        }
        let mut snapshot = match self.snapshots.len() {
            0 | 1 => self.snapshots.front().cloned().unwrap_or_default(),
            _ => self.snapshots.pop_front().unwrap_or_default(),
        };
        if let Some(turns) = self.turns {
            snapshot.turns = turns(call);
        }
        if let Some(turn_us) = self.turn_us {
            self.made.get_or_insert_default().push(Some(turn_us(call)));
        }
        let Some(made) = self.made.as_mut() else {
            return snapshot;
        };
        if let (Some((_, us)), Some(last)) =
            (self.returns.filter(|(at, _)| *at == call), made.last_mut())
        {
            *last = Some(us);
        }
        if let Some((_, us)) = self.follows.filter(|(at, _)| *at == call) {
            made.push(Some(us));
        }
        if !opens && self.closes && self.opened.is_some() {
            self.ended.get_or_insert(made.len());
        }
        // A closing read states the count at which the span ended, and every other read each
        // made turn. Either states the longest turn of the turns from the first one of the
        // span to the count that it states.
        let stated = match opens {
            true => made.len(),
            false => self.ended.unwrap_or(made.len()),
        };
        let span = self.opened.map_or(&[][..], |from| &made[from..stated]);
        // The longest turn is stated where the last turn of that range has returned.
        let longest = match span.last() {
            Some(Some(_)) => span.iter().flatten().copied().max(),
            _ => None,
        };
        snapshot.longest_us = Some(longest);
        if self.turns.is_none() {
            snapshot.turns = Some(stated as u64);
        }
        if opens {
            (self.opened, self.ended) = (Some(made.len()), None);
        }
        snapshot
    }

    fn free(&self) -> bool {
        let held = self.requests.iter().filter(|request| !request.taken);
        held.count() + self.loans < self.entries
    }

    /// Takes a request into the table under the next step of its key's script.
    fn submit(&mut self, mut request: Request) -> Result<Ticket, Refusal> {
        let script = self.script.get_mut(&request.key);
        request.step = script.and_then(VecDeque::pop_front).unwrap_or(Step::Store);
        match request.step {
            Step::Refuse(cause) => return Err(cause),
            _ if self.stopped => return Err(Refusal::Stopped),
            _ if request.deadline_us <= self.now_us => return Err(Refusal::Invalid),
            _ => {}
        }
        if let (Step::Store, Some((bytes, lengths, ..))) = (request.step, &request.put) {
            self.store.insert(request.key, (bytes.clone(), lengths.0));
        }
        self.requests.push(request);
        Ok(Ticket {
            entry: self.requests.len() as u32 - 1,
            generation: 1,
        })
    }
}

/// A completion of the double: how it reads, and a complete get's bytes with the metadata's
/// length.
pub(super) struct Read(Ending, Vec<u8>, u32);

impl Done for Read {
    fn outcome(&self) -> Outcome {
        self.0.0
    }

    fn status(&self) -> Option<u16> {
        self.0.1
    }

    fn endpoint(&self) -> Option<u32> {
        self.0.2
    }

    fn admitted_us(&self) -> Option<u64> {
        self.0.3
    }

    fn metadata_len(&self) -> u32 {
        self.2
    }

    fn bytes(&self) -> &[u8] {
        &self.1
    }
}

/// A loan of the double: one entry, held until its put or its drop, and the bytes written.
pub(super) struct Lent(Double, Vec<u8>);

impl Loan for Lent {
    fn write(&mut self, bytes: &[u8]) -> bool {
        let fits = self.1.len() + bytes.len() <= self.0.0.borrow().room;
        if fits {
            self.1.extend_from_slice(bytes);
        }
        fits
    }

    fn put(
        mut self,
        key: [u8; 32],
        version: u64,
        lengths: (u32, u32),
        ttl_ms: u32,
        _intended_us: u64,
        deadline_us: u64,
    ) -> Result<Ticket, Refusal> {
        let (name, bytes) = (key, std::mem::take(&mut self.1));
        let key = numbered(name);
        let mut table = self.0.0.borrow_mut();
        table.calls.push(Call::Put(key));
        if (lengths.0 + lengths.1) as usize != bytes.len() || ttl_ms == 0 {
            return Err(Refusal::Invalid);
        }
        table.submit(Request {
            name,
            key,
            put: Some((bytes, lengths, version, ttl_ms)),
            deadline_us,
            step: Step::Store,
            taken: false,
        })
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        self.0.0.borrow_mut().loans -= 1;
    }
}

impl Running for Double {
    type Handle = Double;

    fn handle(&self) -> Double {
        self.clone()
    }

    fn stop(self) -> StopReport {
        self.0.borrow_mut().stopped = true;
        StopReport {
            outcome: Outcome::Stopped,
            release: Some(Ok(ReleaseReport::default())),
        }
    }
}

impl Hosted for Double {
    type Loan = Lent;
    type Done = Read;

    fn now_us(&self) -> u64 {
        let mut table = self.0.borrow_mut();
        let held = table.held.as_ref();
        if !held.is_some_and(|held| held(table.snapshots())) {
            table.now_us += table.tick_us;
        }
        table.now_us
    }

    fn unix_us(&self) -> u64 {
        1_766_000_000_000_000
    }

    fn get(&self, key: [u8; 32], _intended_us: u64, deadline_us: u64) -> Result<Ticket, Refusal> {
        let mut table = self.0.borrow_mut();
        table.calls.push(Call::Get(numbered(key)));
        if !table.stopped && !table.free() {
            return Err(Refusal::Busy);
        }
        table.submit(Request {
            name: key,
            key: numbered(key),
            put: None,
            deadline_us,
            step: Step::Store,
            taken: false,
        })
    }

    fn lend(&self) -> Result<Lent, Refusal> {
        let mut table = self.0.borrow_mut();
        table.calls.push(Call::Lend);
        match (table.stopped, table.free()) {
            (true, _) => Err(Refusal::Stopped),
            (false, false) => Err(Refusal::Busy),
            (false, true) => {
                table.loans += 1;
                Ok(Lent(self.clone(), Vec::new()))
            }
        }
    }

    fn take(&self, ticket: Ticket) -> Taken<Read> {
        let mut table = self.0.borrow_mut();
        table.calls.push(Call::Take(ticket.entry));
        let (now_us, at) = (table.now_us, ticket.entry as usize);
        let stored = |table: &Table, key| table.store.get(&key).cloned();
        let request = &table.requests[at];
        let (late, key) = (now_us >= request.deadline_us, request.key);
        let ending = match (request.taken, request.step, request.put.is_some()) {
            (true, ..) => return Taken::Gone,
            (_, Step::Store, true) => (Outcome::Published, None, Some(0), Some(now_us)),
            (_, Step::Store, false) => match stored(&table, key) {
                Some(_) => (Outcome::Complete, None, Some(0), Some(now_us)),
                None => (Outcome::Missing, None, Some(0), Some(now_us)),
            },
            (_, Step::End(ending), _) => ending,
            (_, Step::Pend(outcome), _) if late => (outcome, None, None, None),
            (_, Step::Pend(_) | Step::Refuse(_), _) => {
                if let Some(waits) = &table.waits {
                    waits();
                }
                return Taken::Pending;
            }
        };
        table.requests[at].taken = true;
        let object = stored(&table, key).filter(|_| ending.0 == Outcome::Complete);
        let (bytes, metadata_len) = object.unwrap_or_default();
        Taken::Done(Read(ending, bytes, metadata_len))
    }

    fn active(&self) -> Option<bool> {
        let mut table = self.0.borrow_mut();
        let rows = match table.active.len() {
            0 | 1 => table.active.front().copied().flatten(),
            _ => table.active.pop_front().flatten(),
        };
        table.calls.push(Call::Active(rows));
        if let Some(waits) = table.waits.as_ref().filter(|_| rows != Some(true)) {
            waits();
        }
        rows
    }

    fn opening(&self) -> Snapshot {
        self.0.borrow_mut().read(true)
    }

    fn closing(&self) -> Snapshot {
        self.0.borrow_mut().read(false)
    }

    /// Answers the made reading of this read's place, and counts the read. The call is no
    /// call of a cache and stands in no log of the seam's calls.
    fn poll_cpu_us(&self) -> Option<u64> {
        let mut table = self.0.borrow_mut();
        let (read, snapshots) = (table.cpu_reads, table.snapshots());
        table.cpu_reads += 1;
        table.cpu_us.and_then(|cpu_us| cpu_us(read, snapshots))
    }
}
