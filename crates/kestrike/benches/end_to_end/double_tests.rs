//! The cases' double of the hosted handle: a table of requests behind the adapter's seam, with a
//! clock that a case steps by hand or that steps at each reading, and that a case can hold
//! still, a store that answers a get
//! with what a put published, and a script that ends a key's next submit otherwise. It logs
//! each call of the seam, so a case reads the calls' order and their count. As a client that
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
    /// The place of one snapshot among the snapshots, and the reading the clock is set to as
    /// that snapshot is taken.
    pub(super) set: Option<(u64, u64)>,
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
    fn snapshots(&self) -> u64 {
        let snapshots = self.calls.iter().filter(|call| **call == Call::Snapshot);
        snapshots.count() as u64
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
            (_, Step::Pend(_) | Step::Refuse(_), _) => return Taken::Pending,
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
        rows
    }

    fn snapshot(&self) -> Snapshot {
        let mut table = self.0.borrow_mut();
        let call = table.snapshots();
        table.calls.push(Call::Snapshot);
        if let Some((_, now_us)) = table.set.filter(|(at, _)| *at == call) {
            table.now_us = now_us;
        }
        let mut snapshot = match table.snapshots.len() {
            0 | 1 => table.snapshots.front().cloned().unwrap_or_default(),
            _ => table.snapshots.pop_front().unwrap_or_default(),
        };
        if let Some(turns) = table.turns {
            snapshot.turns = turns(call);
        }
        snapshot
    }
}
