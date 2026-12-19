//! The request driver: one engine client for one owner endpoint, turned by its caller, which serves get, miss, put and invalidate over any [`Datagrams`] transport and ends every operation once.
//!
//! Invariants owned by this module:
//!
//! - CALLER-DRIVEN: the driver reads no clock, starts no thread and touches no device. The caller passes the time to every call that needs one, the boot-nonce source and the key function at construction, and calls [`Driver::turn`] in its own loop.
//! - BOUNDED: construction allocates the table's entries, its waiting queue, its active set and its deadline index and charges them to the caller's budget with the client's request table and the client; a refused construction leaves the budget unchanged. A submit, a cancel, a take and a turn allocate nothing, and a full table refuses a submit. An entry whose count of operations reached its last value retires with its operation and takes no other.
//! - EVERY OPERATION ENDS ONCE: a submitted operation gets exactly one [`Terminal`], written by the first turn at or after its deadline at the latest, and a terminal stays as written. [`Counters::late_results`] counts the results dropped behind one.
//! - A put is begun with the engine at most once. One a send call was offered a frame of ends `Expired` or in the outcome the engine settled, `Unknown` where no reply settled it.
//! - An invalidate ends `Acknowledged` only on the INVALIDATED that names the request field its own engine call returned with the key and the interval it sent, taken no later than the turn that takes the next session's activating READY, which under CONFIRM UNCHALLENGED, the premise below, ends every invalidate sent before it. The engine's INVALIDATED names no session, so within that one turn the tie to the session of the call rests on the owner, which seals each INVALIDATED under the session of its INVALIDATE, and on the engine's request fields, which never repeat over the client's life.
//! - CONFIRM UNCHALLENGED, a premise apart from the two on an acknowledgment's session: the engine takes no CHALLENGE that echoes a CONFIRM, which rests on an owner that answers a CONFIRM with a READY alone and on a client boot nonce that no earlier client bore. Under it the engine's state leaves `Active` only where this driver opens a session and returns to it only where an activating READY is accepted, which answers a CONFIRM a poll sent after its receive batch, so the driver sees each activation the engine accepted as a turn that began in another engine state and ended `Active`. Where the engine takes one, a poll's receive batch can hold an activation that the turn's two reads of the state do not show: a READY with the CHALLENGE behind it, which leaves the state outside `Active` at both ends, or the CHALLENGE with, behind it, the READY that echoes the number the engine took for its next CONFIRM, which leaves the state `Active` at both ends. The driver then sees no activation in that turn: it counts no generation and leaves the invalidates sent before that READY pending, to end `Failed` in the turn of the next activation it sees, else by their deadline or a cancel. The session generation counts the activations the driver saw, up to its last value, where it stands. The count is a reading for the caller: what ties an acknowledgment to the session of its invalidate is the order of a turn's passes, not this number. A session the engine ends with no activating READY behind it, one whose send sequence is spent, changes neither the engine's state nor this count: its invalidates end by their deadline or a cancel, unless a later activation comes first.
//! - Every INVALIDATED the engine admitted reaches a turn's match: the engine keeps 64 of them between two reads and drops the next, a turn reads all it kept once, behind its one receive, and a build refuses a client whose one receive could bring more than the engine keeps.
//!
//! An operation waits in its entry until a turn's engine call admits it. The engine's `RequestPressure` and `ReceivePressure` leave it waiting; `NoSession` and `Unrouted` end it [`Outcome::OwnerUnavailable`]; one still waiting at its deadline never starts. An invalidate is not offered while a sent invalidate of its key and interval is pending: the owner holds one asker for a key and an interval under a session and answers the INVALIDATE of the highest sequence alone, so of two such invalidates out at once the earlier would never be acknowledged. The driver sends them one behind the other, each in the turn that ends the one before it, and each gets its own INVALIDATED.
//!
//! # Slots
//!
//! Every submit routes its key through the key function to a slot. This driver serves one slot of one endpoint; an index at or above the slot count names no slot, and its operation ends `OwnerUnavailable` with nothing sent.

use std::collections::VecDeque;

use crate::records::Records;
use crate::storage::EngineBudget;

use super::auth::{EntropyError, KeyEntry};
use super::client::{AdmissionRefusals, Client, ClientMemory, SessionState};
use super::datagram::Datagrams;
use super::fetch::FetchReport;
use super::slot_index::Timers;

mod config;
mod operation;
pub mod table;
#[cfg(test)]
mod table_tests;

#[cfg(test)]
use super::client::Invalidated;
#[cfg(test)]
use super::driver_tests::{Plant, planted};
pub use config::{DriverConfig, DriverError, DriverMemory, KeyFunction};
pub use operation::{
    Limits, Object, OperationId, Outcome, Refusal, Refused, Request, Submit, Taken, Terminal,
};
use operation::{Offer, Operation};

/// Slots this driver serves.
const SLOTS: u32 = 1;

/// The index of the one endpoint, as a terminal names it.
const ENDPOINT: u32 = 0;

/// The most datagrams a client of this driver receives in one poll: the INVALIDATED frames the engine keeps until [`Client::take_invalidated`] takes them. The engine drops the INVALIDATED that arrives while it holds this many, and a turn empties them once, behind its poll, so a larger batch could bring acknowledgments the turn never reads. The number is the engine client's own bound, which its case `an_inbox_filled_to_its_bound_drops_nothing` pins at 64; the driver's case `a_batch_at_the_inbox_bound_acknowledges_every_invalidate_of_one_receive` fails where the engine keeps fewer than this.
const INVALIDATED_INBOX: u32 = 64;

/// One owned snapshot of the driver's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// The engine's fetch counters over the client's life.
    pub fetch: FetchReport,
    /// The engine's refusals of a GET at admission; a get that waits for engine room counts once a turn.
    pub refusals: AdmissionRefusals,
    /// Entries that hold an operation: pending, ended and untaken, or taken with its engine request still retiring. A retired entry holds none.
    pub entries_in_use: u32,
    /// Results dropped behind a terminal: each result the owner decided that the engine held in the turn whose deadline or cancel wrote the terminal, and each INVALIDATED the client handed on that acknowledged no pending invalidate, naming none by its request field, key and interval. Not counted: a reply that arrives for a get or a put after that turn, which the driver no longer reads; a get's reply in the poll of its deadline's turn, which the engine drops; an owner's PUT ERROR that said the outcome is unknown, which the engine's outcome does not tell from no reply; and an INVALIDATED the engine dropped at its full inbox, which the client hands on to no one and no count of the driver holds.
    pub late_results: u64,
    /// Polls in which the transport failed a receive or a send, or a frame failed to encode or tag, at least once. The poll's other receives and sends stand, its turn does everything else a turn does, and the returned time takes no account of the failure: an operation can still end by its owner's reply in it, and where the failure lasts, operations end as under a silent owner, so this count and [`last_failure`](Self::last_failure) are what show it. An INVALIDATE the transport fails at its offer is no poll's failure: the engine reports it as no room, and the next turn offers it again.
    pub failed_polls: u64,
    /// What the last failed poll's report named, the last where one poll failed more than once: `None` while no poll failed; `Some(None)` for a closed transport, a failure with no error number and a frame that failed to encode or tag alike; else the transport's error number. The value stays behind later polls that the transport served, so a rise of [`failed_polls`](Self::failed_polls) between two snapshots is what shows a new failure.
    pub last_failure: Option<Option<i32>>,
}

/// A request driver over transport `D`, borrowing its client's receive pool and release board for `'m`.
pub struct Driver<'m, D> {
    client: Client<'m, D>,
    limits: Limits,
    key_function: KeyFunction,
    /// The table: each operation under its entry and the count of the entry's earlier operations, which its handle carries.
    operations: Records<Operation>,
    /// The entries whose operations wait for the engine to admit them, in submit order. A turn's last pass over it keeps exactly those, so it never holds an entry twice and never grows past the table.
    waiting: VecDeque<u32>,
    /// The active set, one bit for each entry. A submit sets the entry's bit, the offer that admits an operation sets it, a cancel sets it, and a turn at or after the deadline of an operation that waits sets it. The first step that finds the entry free or the engine holding nothing of its operation clears the bit. The step, the acknowledgments and the passes behind an activation and behind an unsent INVALIDATE visit the active entries in entry order.
    active: Box<[u64]>,
    /// The deadline of each operation that an offers pass left waiting, under its entry, from that pass until the operation's terminal is written.
    deadlines: Timers,
    /// `others` counts queued operations for which `Operation::plain_get` returns `false`.
    others: u32,
    /// The operations the last turn stepped.
    #[cfg(test)]
    stepped: u64,
    generation: u64,
    late_results: u64,
    failed_polls: u64,
    last_failure: Option<Option<i32>>,
}

impl<'m, D: Datagrams<'m>> Driver<'m, D> {
    /// Builds the client's request table from `memory.endpoint`, the client over `transport` with its boot nonce filled by `nonce`, and a table of `config.entries` operations, charging all three to `budget`. The boot nonce `nonce` fills must differ from that of every earlier client of this principal the owner has seen; a fixed fill serves a simulation whose owner starts with it.
    ///
    /// # Errors
    ///
    /// `Entries` for a table of no entry, `Slots` for any slots but one slot that holds endpoint 0 alone, `Batch` for a client batch above the 64 INVALIDATED frames the engine keeps between two turns, `Budget` when the table's bytes or the request table's do not fit, and `Client` as [`Client::initialize`] refuses; `budget` is unchanged on every error, `nonce` runs only where the client's own checks reach it, and a refused build drops `transport`, as the client's own does.
    pub fn new(
        config: DriverConfig<'_>,
        memory: DriverMemory<'m>,
        transport: D,
        keys: &[KeyEntry<'_>],
        key_epoch: u32,
        budget: &mut EngineBudget,
        nonce: impl FnOnce(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<Self, DriverError> {
        if config.entries == 0 {
            return Err(DriverError::Entries);
        }
        if !matches!(config.slots, [[ENDPOINT]]) {
            return Err(DriverError::Slots);
        }
        if config.client.batch > INVALIDATED_INBOX {
            return Err(DriverError::Batch);
        }
        let entries = config.entries as usize;
        let mut staged = *budget;
        let table = Records::<Operation>::metadata_bytes(config.entries)
            .saturating_add(entries.saturating_mul(size_of::<u32>()))
            .saturating_add(entries.div_ceil(64).saturating_mul(size_of::<u64>()))
            .saturating_add(Timers::charge(config.entries));
        staged.charge(table).map_err(DriverError::Budget)?;
        let requests = (memory.endpoint.request_table(&mut staged)).map_err(DriverError::Budget)?;
        let memory = ClientMemory {
            receive: memory.receive,
            releases: memory.releases,
            requests,
            sources: memory.sources,
            routes: memory.routes,
        };
        let client = Client::initialize_with_nonce(
            config.client,
            memory,
            transport,
            keys,
            key_epoch,
            &mut staged,
            nonce,
        )
        .map_err(DriverError::Client)?;
        *budget = staged;
        Ok(Self {
            client,
            limits: config.limits,
            key_function: config.key_function,
            operations: Records::new(config.entries),
            waiting: VecDeque::with_capacity(entries),
            active: vec![0; entries.div_ceil(64)].into_boxed_slice(),
            deadlines: Timers::new(config.entries),
            others: 0,
            #[cfg(test)]
            stepped: 0,
            generation: 0,
            late_results: 0,
            failed_polls: 0,
            last_failure: None,
        })
    }

    /// Opens a session at `now_us`, or a fresh one beside the active session, which a READY then replaces; the next turn sends its HELLO. The first turn opens the first session itself unless this call came before it. The READY that replaces a session ends what the session before it held unsettled: the engine fails its gets and ends its puts `Unknown`, or `NotStarted` where no send call was offered a frame of one, and, under CONFIRM UNCHALLENGED of the module's invariants, the turn whose poll takes that READY ends `Failed` each invalidate sent before it that is still pending behind that turn's step and its acknowledgments: one at or past its deadline ends `Expired` there, a cancelled one `Cancelled`, and one an INVALIDATED of that poll names `Acknowledged`. An invalidate no engine call had sent is not ended: that turn offers it under the new session.
    pub fn open_session(&mut self, now_us: u64) {
        self.client.session(now_us);
    }

    /// The activations the driver saw so far, each a turn that began outside `Active` and ended `Active`: 0 until the first session is active, and one more for each session the driver saw become active since; a session that ends with no activating READY behind it changes nothing here. Under CONFIRM UNCHALLENGED of the module's invariants the count equals the engine's count of the activating READYs it accepted. At `u64::MAX`, its last value, the count stands, and every session that becomes active from then on reads that one value. Invalidates end there as below it: no rule of the driver reads this count.
    pub fn session_generation(&self) -> u64 {
        self.generation
    }

    /// Takes `submit` into a free entry at `now_us`, the time of the caller's call, to wait there until a turn's engine call admits it.
    ///
    /// # Errors
    ///
    /// `Invalid` as [`Limits::admits`] judges the submit at `now_us`, then `Busy` for a table with no free entry, a retired entry among those gone. A refusal changes nothing, allocates nothing and returns the submit whole.
    pub fn submit(&mut self, submit: Submit, now_us: u64) -> Result<OperationId, Refused> {
        let cause = if !self.limits.admits(&submit, now_us) {
            Some(Refusal::Invalid)
        } else if !self.operations.has_free() {
            Some(Refusal::Busy)
        } else {
            None
        };
        if let Some(cause) = cause {
            return Err(Refused { cause, submit });
        }
        // The key function runs ahead of the entry's take, so a function that fails leaves the table as it was.
        let slot = (self.key_function)(&submit.key, SLOTS);
        let Ok((entry, generation)) = self.operations.insert(Operation::new(submit, slot)) else {
            unreachable!("a free entry takes the operation")
        };
        self.active[entry as usize / 64] |= 1 << (entry % 64);
        let plain = (self.operations.get(entry, generation)).is_some_and(Operation::plain_get);
        self.others = self.others.saturating_add(u32::from(!plain));
        self.waiting.push_back(entry);
        Ok(OperationId { entry, generation })
    }

    /// Cancels operation `id`, a handle of this driver, and returns whether this call did: true for an operation with no terminal that no earlier call cancelled. The next turn acts on it, after its poll and behind its deadline: at or after the deadline the operation ends `Expired`; else a get or an invalidate ends `Cancelled`, where an invalidate the engine had sent may have applied, a put the engine has not admitted ends `NotStarted`, and a put the engine holds, whose BEGIN that poll may still send, ends in the outcome the engine settles, or `Expired` at its deadline. The engine sends a PUT CANCEL only for a put it has not settled and a send call was offered a frame of: a put it had settled keeps that outcome, one no send call was offered a frame of ends `NotStarted` at once, and any other ends as a reply of the owner settles it, or `Unknown` where none does, whether or not the transport took its PUT CANCEL.
    pub fn cancel(&mut self, id: OperationId) -> bool {
        let marked =
            (self.operations.get_mut(id.entry, id.generation)).is_some_and(Operation::cancel);
        if marked {
            self.active[id.entry as usize / 64] |= 1 << (id.entry % 64);
        }
        marked
    }

    /// Reads and removes the terminal of operation `id`, a handle of this driver: the handle of another driver is read as one of this driver's own. The entry takes another operation once the terminal was taken and the engine's request retired, which a later turn may complete; an entry whose count of operations stands at its last value takes none and retires.
    pub fn take(&mut self, id: OperationId) -> Taken {
        let Some(operation) = self.operations.get_mut(id.entry, id.generation) else {
            return Taken::Gone;
        };
        let taken = operation.take();
        if operation.released() {
            self.operations.remove(id.entry);
        }
        taken
    }

    /// One turn at `now_us`, which is at or after the time of every earlier call: opens the first session, polls the client, counts a session generation, steps every operation of the active set in entry order (its deadline, a cancel, the engine's progress and outcome, the retirement of an ended request), matches the INVALIDATED frames the poll received, ends `Failed`, under CONFIRM UNCHALLENGED of the module's invariants, the invalidates sent before the activating READY the poll took that none of its INVALIDATEDs acknowledged, offers the waiting operations to the engine in submit order, an invalidate only while no sent invalidate of its key and interval is pending, where the queue holds gets of the served slot alone counts the refusal of each get behind the first one the engine refused for room in place of an engine call for it, and, where an INVALIDATE stays unsent behind its offer, reads every operation's engine outcome once more.
    ///
    /// Returns the earliest time the driver knows a turn has work that no arriving datagram brings, where a time at or before `now_us`, the engine's 0 among them, means at once: the engine's own deadline; the deadline of each operation with no terminal; and `now_us` while an ended request waits to retire, where an INVALIDATE this turn offered stayed unsent, and behind a poll that received a datagram, since one poll makes one receive call and the transport may hold more than that call returned. An invalidate that waits behind a pending one of its key and interval asks for no turn of its own: the turn that ends the pending one offers it. `None` when the driver knows of no such time. The returned time is no bound on the caller's sleep. The driver sees no datagram that stands behind a receive that returned none, which a receive that failed, would block or dropped every frame it took does; it sees no return by the device of a source slot a put waits for or of a receive buffer a get waits for; and it sees no change another holder makes to the shard routes its client shares, which ends the session's gets and puts at the next poll once the route stops admitting the session's tenure. A level-triggered readiness read of the transport shows the first of the three and neither of the others, so the caller keeps that read and, where its device returns capacity with no datagram or another holder can change its shard routes, also turns again within a period of its own. A submit, a cancel or an opened session behind the turn gives the next turn work at once, whatever time this one returned.
    pub fn turn(&mut self, now_us: u64) -> Option<u64> {
        // The engine is idle only until a session is first asked for.
        if self.client.state() == SessionState::Idle {
            self.open_session(now_us);
        }
        let began = self.client.state();
        let report = self.client.poll(now_us);
        if report.failed.is_some() {
            self.failed_polls += 1;
            self.last_failure = report.failed;
        }
        let activated =
            began != SessionState::Active && self.client.state() == SessionState::Active;
        // At its last value the count stands.
        if activated && let Some(next) = self.generation.checked_add(1) {
            self.generation = next;
        }
        // Every entry at or above the table's high-water mark has always been free, so the active set's words from `words` on are zero.
        let high = self.operations.high_water();
        let words = (high as usize).div_ceil(64);
        // Whether a sent invalidate is pending, read behind each step and each offer, and whether an INVALIDATE this turn offered stayed unsent.
        let (mut sent, mut unsent) = (false, false);
        #[cfg(test)]
        {
            self.stepped = 0;
        }
        // A due deadline schedules the operation for `advance` in the same turn.
        let mut from = 0;
        while let Some(entry) = self.deadlines.next_due(from, high as usize, now_us) {
            self.active[entry / 64] |= 1 << (entry % 64);
            from = entry + 1;
        }
        // `stale` records whether any operation that was waiting stopped being pending during this step.
        let mut stale = false;
        for word in 0..words {
            let mut bits = self.active[word];
            while bits != 0 {
                let bit = bits.isolate_lowest_one();
                bits ^= bit;
                let at = word as u32 * 64 + bit.trailing_zeros();
                // If `take` frees an entry after its last step, the active bit stays set until a step finds the slot free.
                let held = match self.operations.slot_mut(at) {
                    Some((_, operation)) => {
                        #[cfg(test)]
                        {
                            self.stepped += 1;
                        }
                        let (pending, waited) = (operation.pending(), operation.waiting());
                        let dropped = operation.advance(&mut self.client, now_us);
                        self.late_results += u64::from(dropped);
                        sent |= operation.invalidation().is_some();
                        if pending && !operation.pending() {
                            if self.deadlines.get(at as usize).is_some() {
                                self.deadlines.set(at as usize, None);
                            }
                            stale |= waited;
                        }
                        let held = operation.held();
                        if operation.released() {
                            self.operations.remove(at);
                        }
                        held
                    }
                    None => false,
                };
                #[cfg(test)]
                let held = held || planted(Plant::RestingStepped);
                if !held {
                    self.active[word] &= !bit;
                }
            }
        }
        self.acknowledge(now_us);
        // The acknowledgments come first, the offers last: every invalidate still sent and pending here went out before the READY this poll took, and no INVALIDATED the engine admitted ahead of that READY named it.
        if activated {
            for at in entries_of(&self.active[..words]) {
                if let Some((_, operation)) = self.operations.slot_mut(at) {
                    let pending = operation.pending();
                    operation.outlive(now_us);
                    if pending && !operation.pending() {
                        self.deadlines.set(at as usize, None);
                    }
                }
            }
        }
        if stale || self.others > 0 {
            // One the engine has no room for keeps its place; an entry whose operation no longer waits leaves the queue. An invalidate keeps its place unoffered while a sent invalidate of its key and interval is pending, one this pass sent among them, so each such invalidate leaves behind the ending of the one before it.
            let mut others = 0;
            self.waiting.retain(|&at| {
                let live = |at| self.operations.get(at, self.operations.generation_of(at)?);
                let deferred = sent
                    && live(at).is_some_and(|new| {
                        new.unsent()
                            && entries_of(&self.active[..words])
                                .filter_map(live)
                                .any(|out| out.defers(new))
                    });
                let waits = deferred
                    || (self.operations.slot_mut(at)).is_some_and(|(_, operation)| {
                        let waited = operation.waiting();
                        let offer = operation.offer(&mut self.client, self.limits, now_us);
                        unsent |= operation.unsent();
                        sent |= operation.invalidation().is_some();
                        if waited && offer == Offer::Settled {
                            if operation.pending() {
                                self.active[at as usize / 64] |= 1 << (at % 64);
                            } else {
                                self.deadlines.set(at as usize, None);
                            }
                        }
                        offer != Offer::Settled
                    });
                if waits {
                    let live = (self.operations.generation_of(at))
                        .and_then(|generation| self.operations.get(at, generation));
                    if self.deadlines.get(at as usize).is_none() {
                        self.deadlines
                            .set(at as usize, live.map(Operation::deadline_us));
                    }
                    others += u32::from(!live.is_some_and(Operation::plain_get));
                }
                waits
            });
            self.others = others;
        } else {
            // Every queued operation is a get of a served slot that waits. The engine refuses a get for room on its own state alone, and a refused admission changes that state in its refusal count alone, so each get behind the first one refused for room would be refused under the same cause: their refusals are added in one step and the queue stands as it is.
            while let Some(&at) = self.waiting.front() {
                let Some((_, operation)) = self.operations.slot_mut(at) else {
                    self.waiting.pop_front();
                    continue;
                };
                match operation.offer(&mut self.client, self.limits, now_us) {
                    Offer::Settled => {
                        if operation.pending() {
                            self.active[at as usize / 64] |= 1 << (at % 64);
                        } else {
                            self.deadlines.set(at as usize, None);
                        }
                        self.waiting.pop_front();
                    }
                    Offer::Waits(refused) => {
                        // A get of a served slot waits behind an engine refusal alone, and its offer returns that refusal.
                        let Some(cause) = refused else {
                            unreachable!("the engine names the refusal of a get that waits")
                        };
                        let behind = (self.waiting.len() as u64).saturating_sub(1);
                        #[cfg(test)]
                        let behind = if planted(Plant::WaitingUncounted) {
                            0
                        } else {
                            behind
                        };
                        self.client.count_refused(cause, behind);
                        // The operations submitted since the last offers stand at the queue's end with no deadline in the index.
                        for &queued in self.waiting.iter().rev() {
                            if self.deadlines.get(queued as usize).is_some() {
                                break;
                            }
                            let deadline_us = (self.operations.generation_of(queued))
                                .and_then(|generation| self.operations.get(queued, generation))
                                .map(Operation::deadline_us);
                            self.deadlines.set(queued as usize, deadline_us);
                        }
                        break;
                    }
                }
            }
        }
        // An INVALIDATE the engine did not send may have spent the session's send sequence, which ends the session's gets and puts inside the engine behind this turn's step: each is read once more.
        if unsent {
            for at in entries_of(&self.active[..words]) {
                if let Some((_, operation)) = self.operations.slot_mut(at) {
                    let pending = operation.pending();
                    operation.settle(&mut self.client, now_us);
                    if pending && !operation.pending() {
                        self.deadlines.set(at as usize, None);
                    }
                }
            }
        }
        // The index holds the deadline of each operation the offers left waiting, and the active set holds every other operation with no terminal and each ended one whose engine request waits to retire.
        let mut wakes = self.deadlines.least(high as usize);
        for word in 0..words {
            let mut bits = self.active[word];
            while bits != 0 {
                let at = word as u32 * 64 + bits.trailing_zeros();
                bits &= bits - 1;
                let wake = (self.operations.generation_of(at))
                    .and_then(|generation| self.operations.get(at, generation))
                    .and_then(|operation| operation.wake_us(now_us));
                wakes = match (wakes, wake) {
                    (Some(index), Some(active)) => Some(index.min(active)),
                    (index, active) => index.or(active),
                };
            }
        }
        // One poll makes one receive call, and a transport promises no empty queue behind a call that returned datagrams. One that returned none proves no empty queue either, and that wait is the caller's to bound.
        let more = (report.received > 0).then_some(now_us);
        self.client
            .next_deadline_us()
            .into_iter()
            .chain(more)
            .chain(unsent.then_some(now_us))
            .chain(wakes)
            .min()
    }

    /// An owned snapshot of the counters: the engine's, the late results and the failed polls with the last failure as the last turn left them, and the entries in use at this call, which a submit and a take change between turns.
    pub fn counters(&self) -> Counters {
        Counters {
            fetch: self.client.fetch_report(),
            refusals: self.client.refusals(),
            entries_in_use: self.operations.live(),
            late_results: self.late_results,
            failed_polls: self.failed_polls,
            last_failure: self.last_failure,
        }
    }

    /// The engine client, for a test's reading of its session and its requests.
    #[cfg(test)]
    pub(super) fn client(&self) -> &Client<'m, D> {
        &self.client
    }

    /// The engine client, for a test that spends its session's send sequence.
    #[cfg(test)]
    pub(super) fn client_mut(&mut self) -> &mut Client<'m, D> {
        &mut self.client
    }

    /// The operations the last turn stepped, for a test of the active set.
    #[cfg(test)]
    pub(super) fn stepped(&self) -> u64 {
        self.stepped
    }

    /// Sets the session generation, so a test reaches the count's last value.
    #[cfg(test)]
    pub(super) fn start_generation_at(&mut self, generation: u64) {
        self.generation = generation;
    }

    /// Starts free entry `entry` at `generation`, so a test reaches an entry's last generation.
    #[cfg(test)]
    pub(super) fn start_entry_at(&mut self, entry: u32, generation: u64) {
        self.operations.start_slot_at(entry, generation);
    }

    /// Yields the active set's operations in entry order. The set holds every operation the engine holds a request of, every pending sent invalidate, every operation a cancel marked and every operation submitted since the last step, each until the first step that finds the engine holding nothing of it.
    #[cfg(test)]
    fn each(&self) -> impl Iterator<Item = &Operation> {
        let words = (self.operations.high_water() as usize).div_ceil(64);
        entries_of(&self.active[..words]).filter_map(|at| {
            let generation = self.operations.generation_of(at)?;
            self.operations.get(at, generation)
        })
    }

    /// Ends `Acknowledged` each pending invalidate whose own request field, key and interval an INVALIDATED the client received names. An invalidate sent before the READY this turn's poll took is still pending here, so an INVALIDATED the engine admitted ahead of that READY, under the invalidate's own session, acknowledges it. The engine's INVALIDATED names no session, so one admitted behind that READY would acknowledge too; an owner that seals each INVALIDATED under the session of its INVALIDATE sends none, and the engine's request fields never repeat, so no later invalidate bears the field an earlier one bore. Under CONFIRM UNCHALLENGED of the module's invariants the turn ends the invalidates left `Failed` behind this call. An INVALIDATED that acknowledges no pending invalidate so is dropped and counted.
    fn acknowledge(&mut self, now_us: u64) {
        while let Some(invalidated) = self.client.take_invalidated() {
            #[cfg(test)]
            let invalidated = Invalidated {
                request: (planted(Plant::OldestAcknowledged))
                    .then(|| self.each().filter_map(Operation::invalidation).min())
                    .flatten()
                    .unwrap_or(invalidated.request),
                ..invalidated
            };
            let words = (self.operations.high_water() as usize).div_ceil(64);
            let named = entries_of(&self.active[..words]).find_map(|at| {
                let generation = self.operations.generation_of(at)?;
                let operation = self.operations.get(at, generation)?;
                (operation.acknowledged_by(&invalidated)).then_some((at, generation))
            });
            let ended = named.and_then(|(at, generation)| {
                self.operations.get_mut(at, generation)?.acknowledge(now_us);
                Some(at)
            });
            match ended {
                Some(at) => self.deadlines.set(at as usize, None),
                None => self.late_results += 1,
            }
        }
    }
}

/// Yields the entries whose bits `words` sets, in entry order.
fn entries_of(words: &[u64]) -> impl Iterator<Item = u32> + '_ {
    words.iter().enumerate().flat_map(|(word, &bits)| {
        std::iter::successors((bits != 0).then_some(bits), |bits| {
            let rest = bits & (bits - 1);
            (rest != 0).then_some(rest)
        })
        .map(move |bits| word as u32 * 64 + bits.trailing_zeros())
    })
}
