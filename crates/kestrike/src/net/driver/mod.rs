//! The request driver: one engine client for one owner endpoint, turned by its caller, which serves get, miss, put and invalidate over any [`Datagrams`] transport and ends every operation once.
//!
//! Invariants owned by this module:
//!
//! - CALLER-DRIVEN: the driver reads no clock, starts no thread and touches no device. The caller passes the time to every call that needs one, the boot-nonce source and the key function at construction, and calls [`Driver::turn`] in its own loop.
//! - BOUNDED: the table's entries, its waiting queue and its index of sent invalidates are allocated at construction and charged to the caller's budget with the client's request table and the client; a refused construction leaves the budget unchanged. A submit, a cancel, a take and a turn allocate nothing, and a full table refuses a submit. An entry whose count of operations reached its last value retires with its operation and takes no other.
//! - EVERY OPERATION ENDS ONCE: a submitted operation gets exactly one [`Terminal`], written by the first turn at or after its deadline at the latest, and a terminal stays as written. [`Counters::late_results`] counts the results dropped behind one.
//! - A put is begun with the engine at most once. One a send call was offered a frame of ends `Expired` or in the outcome the engine settled, `Unknown` where no reply settled it.
//! - An invalidate ends `Acknowledged` only on the INVALIDATED that names the request field its own engine call returned with the key and the interval it sent, taken no later than the turn that takes the next session's activating READY, which under CONFIRM UNCHALLENGED, the premise below, ends every invalidate sent before it. The engine's INVALIDATED names no session, so within that one turn the tie to the session of the call rests on the owner, which seals each INVALIDATED under the session of its INVALIDATE, and on the engine's request fields, which never repeat over the client's life.
//! - CONFIRM UNCHALLENGED, a premise apart from the two on an acknowledgment's session: the engine takes no CHALLENGE that echoes a CONFIRM, which rests on an owner that answers a CONFIRM with a READY alone and on a client boot nonce that no earlier client bore. Under it the engine's state leaves `Active` only where this driver opens a session and returns to it only where an activating READY is accepted, which answers a CONFIRM a poll sent after its receive batch, so the driver sees each activation the engine accepted as a turn that began in another engine state and ended `Active`. Where the engine takes one, a poll's receive batch can hold an activation that the turn's two reads of the state do not show: a READY with the CHALLENGE behind it, which leaves the state outside `Active` at both ends, or the CHALLENGE with, behind it, the READY that echoes the number the engine took for its next CONFIRM, which leaves the state `Active` at both ends. The driver then sees no activation in that turn: it counts no generation and leaves the invalidates sent before that READY pending, to end `Failed` in the turn of the next activation it sees, else by their deadline or a cancel. The session generation counts the activations the driver saw, up to its last value, where it stands. The count is a reading for the caller and for the session policy, which counts the ending of a get or a put only under the generation of its admission and counts none admitted at the last value: what ties an acknowledgment to the session of its invalidate is the order of a turn's passes, not this number. A session the engine ends with no activating READY behind it, one whose send sequence is spent, changes neither the engine's state nor this count: its invalidates end by their deadline or a cancel, unless a later activation comes first.
//! - Every INVALIDATED the engine admitted reaches a turn's match: the engine keeps 64 of them between two reads and drops the next, a turn reads all it kept once, behind its one receive, and a build refuses a client whose one receive could bring more than the engine keeps.
//! - ONLY THE POLICY OPENS: the driver calls the engine's `session` and `abandon_opening` nowhere but for an action of `policy::decide`, whose record it keeps for the one peer. A turn gives the policy what its poll showed, then what each operation's ending and each refusal showed, an invalidate's refusal only in a turn that offers it, and the passed time last, so what the poll read is weighed ahead of a deadline of the same turn. An abandonment takes the engine's state from `Opening` to `Failed`, never from or to `Active`, so it shows no activation and hides none. The READY that replaces a session ends what the session before it held unsettled: the engine fails its gets and ends its puts `Unknown`, or `NotStarted` where no send call was offered a frame of one, and, under CONFIRM UNCHALLENGED, the turn whose poll takes that READY ends `Failed` each invalidate sent before it that is still pending behind that turn's step and its acknowledgments: one at or past its deadline ends `Expired` there, a cancelled one `Cancelled`, and one an INVALIDATED of that poll names `Acknowledged`. An invalidate no engine call had sent is not ended: that turn offers it under the new session. A session whose send sequence is spent shows the policy its end as the `NoSession` refusal of the next offer, and the session that refusal opens is the later activation its invalidates then meet where its READY comes ahead of their deadline.
//!
//! An operation waits in its entry until a turn's engine call admits it. The engine's `RequestPressure` and `ReceivePressure` leave it waiting; `NoSession` and `Unrouted` end it [`Outcome::OwnerUnavailable`]; one still waiting at its deadline never starts. An invalidate is not offered while a sent invalidate of its key and interval is pending: the owner holds one asker for a key and an interval under a session and answers the INVALIDATE of the highest sequence alone, so of two such invalidates out at once the earlier would never be acknowledged. The driver sends them one behind the other, each in the turn that ends the one before it, and each gets its own INVALIDATED.
//!
//! # Sessions
//!
//! The driver opens a session at its first turn, and again on the engine's state `Failed`, on a `NoSession` refusal or a get its session ended while the session stood, on an `Unrouted` refusal, and when the owner stays silent, each inside the bounds of [`SessionPolicy`]; the policy's module states the rule and the condition under which the client serves again. A put its session ended shows no lost session: it ends `Unknown`, or `NotStarted` where no send call was offered a frame of it, and an `Unknown` one shows silence where the client's poll accepted no datagram since its admission and nothing else. The next request then ends `OwnerUnavailable` with nothing sent, and its refusal opens: at once behind `NoSession`, which a spent send sequence leaves, and one opening time later behind `Unrouted`, which a withdrawn route leaves. A client that submits nothing more opens nothing where the put showed no silence and no get was in flight: an `Unknown` put that showed silence opens at its silence deadline, and a get in flight that its session ended opens at once.
//!
//! The owner is heard only in a datagram the client's poll accepted. The driver reads the poll report's `accepted`, the third item of the engine's client the policy rests on beside `first_taken` and `abandon_opening`: it sums that field as its count of the peer's datagrams, which an admission keeps and a request's ending compares, and shows the policy a heard owner where a poll accepted one. A datagram the client dropped, whoever sent it, clears no silence deadline and keeps no request from showing silence. Three limits stand, which the policy's module states in full: a copy of the standing session's READY and an ownership frame that the shard routes take count with no sequence check and still clear the deadline; a healthy owner all of whose datagrams since a request's admission the client dropped reads as silent and is opened again, once a floor, and at that opening's READY the gets in flight end `Failed` and the puts `Unknown`, or `NotStarted` where no send call was offered a frame of one, and a request at or past its deadline in that turn `Expired`; and a turn weighs one receive, so a silence deadline that comes due in a turn whose receive returned a full batch of dropped datagrams, or fewer on a transport whose receive refuses frames itself, opens a session though a datagram of the owner stands unread behind them.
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
use super::linear_probe::{find, probe, table_len};

mod config;
mod operation;
mod policy;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the table's polling side has no caller in this crate but its cases until the runtime's polling thread calls it"
    )
)]
pub(crate) mod table;
#[cfg(kani)]
mod table_kani;
#[cfg(test)]
mod table_sequences_tests;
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
use operation::{Operation, Turn};
pub use policy::SessionPolicy;
pub(super) use policy::{Action, Bounds, Record, Signal};
#[cfg(test)]
pub(super) use policy::{Standing, decide};

/// Slots this driver serves.
const SLOTS: u32 = 1;

/// The index of the one endpoint, as a terminal names it.
const ENDPOINT: u32 = 0;

/// The most datagrams a client of this driver receives in one poll: the INVALIDATED frames the engine keeps until [`Client::take_invalidated`] takes them. The engine drops the INVALIDATED that arrives while it holds this many, and a turn empties them once, behind its poll, so a larger batch could bring acknowledgments the turn never reads. The number is the engine client's own bound, which its case `an_inbox_filled_to_its_bound_drops_nothing` pins at 64; the driver's case `a_batch_at_the_inbox_bound_acknowledges_every_invalidate_of_one_receive` fails where the engine keeps fewer than this. The hosted start reads the same constant, so it refuses a client's batch above it ahead of any native step and this build's refusal stays the driver's own.
pub(crate) const INVALIDATED_INBOX: u32 = 64;

/// A slot of the index of sent invalidates that holds no entry. No entry bears the number: a table holds at most `u32::MAX` entries, numbered from zero.
const VACANT: u32 = u32::MAX;

/// Puts entry `at` into `index` at the first vacant slot in probe order from `hash`. The index has at least twice as many slots as the entries its caller puts into it, each once, so a vacant slot stands.
fn place(index: &mut [u32], hash: usize, at: u32) {
    let (Ok(slot) | Err(slot)) = probe(index, hash, |seen| seen == VACANT, |_| false);
    index[slot] = at;
}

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
    /// The index of sent invalidates: the entries whose sent invalidate is pending, each at the hash of its key and interval, in [`table_len`] slots for the table's entries. It is valid inside one turn's offer pass alone: the pass fills it at its first waiting invalidate that a sent one could defer, from every entry, and adds each invalidate it sends behind that, so a waiting invalidate finds the one that defers it by one probe from its own hash.
    outstanding: Box<[u32]>,
    bounds: Bounds,
    /// The session policy's record of the one peer, which holds the session generation.
    record: Record,
    /// The count of the peer's datagrams so far: the datagrams the client's polls accepted, `PollReport::accepted` summed, each from the owner, authenticated and taken by the engine. A datagram the client dropped is not among them, whoever sent it. The policy reads no datagram of the peer since a request's admission where the count stands as it stood at that admission.
    accepted: u64,
    late_results: u64,
    failed_polls: u64,
    last_failure: Option<Option<i32>>,
}

impl<'m, D: Datagrams<'m>> Driver<'m, D> {
    /// Builds the client's request table from `memory.endpoint`, the client over `transport` with its boot nonce filled by `nonce`, and a table of `config.entries` operations, charging all three to `budget`. The boot nonce `nonce` fills must differ from that of every earlier client of this principal the owner has seen; a fixed fill serves a simulation whose owner starts with it.
    ///
    /// # Errors
    ///
    /// `Entries` for a table of no entry, `Slots` for any slots but one slot that holds endpoint 0 alone, `Batch` for a client batch above the 64 INVALIDATED frames the engine keeps between two turns, `BackoffCeiling` and `SilenceFloor` as the policy's two values stand against the client's timing, `Budget` when the table's bytes or the request table's do not fit, and `Client` as [`Client::initialize`] refuses; `budget` is unchanged on every error, `nonce` runs only where the client's own checks reach it, and a refused build drops `transport`, as the client's own does.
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
        let bounds = Bounds::new(config.policy, &config.client)?;
        let entries = config.entries as usize;
        let mut staged = *budget;
        // The table, each entry's place in the waiting queue, and the slots of the index of sent invalidates.
        let table = Records::<Operation>::metadata_bytes(config.entries)
            .saturating_add(entries.saturating_mul(size_of::<u32>()))
            .saturating_add(table_len(entries).saturating_mul(size_of::<u32>()));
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
            outstanding: vec![VACANT; table_len(entries)].into(),
            bounds,
            record: Record::START,
            accepted: 0,
            late_results: 0,
            failed_polls: 0,
            last_failure: None,
        })
    }

    /// The activations the driver saw so far, each a turn that began outside `Active` and ended `Active`: 0 until the first session is active, and one more for each session the driver saw become active since; a session that ends with no activating READY behind it changes nothing here. Under CONFIRM UNCHALLENGED of the module's invariants the count equals the engine's count of the activating READYs it accepted. At `u64::MAX`, its last value, the count stands, and every session that becomes active from then on reads that one value. Invalidates end there as below it: no rule on an operation's terminal reads this count. The session policy alone reads it, to count the ending of a get or a put only under the generation of its admission, and it counts none admitted at the last value.
    pub fn session_generation(&self) -> u64 {
        self.record.generation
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
        self.waiting.push_back(entry);
        Ok(OperationId { entry, generation })
    }

    /// Cancels operation `id`, a handle of this driver, and returns whether this call did: true for an operation with no terminal that no earlier call cancelled. The next turn acts on it, after its poll and behind its deadline: at or after the deadline the operation ends `Expired`; else a get or an invalidate ends `Cancelled`, where an invalidate the engine had sent may have applied, a put the engine has not admitted ends `NotStarted`, and a put the engine holds, whose BEGIN that poll may still send, ends in the outcome the engine settles, or `Expired` at its deadline. The engine sends a PUT CANCEL only for a put it has not settled and a send call was offered a frame of: a put it had settled keeps that outcome, one no send call was offered a frame of ends `NotStarted` at once, and any other ends as a reply of the owner settles it, or `Unknown` where none does, whether or not the transport took its PUT CANCEL.
    pub fn cancel(&mut self, id: OperationId) -> bool {
        (self.operations.get_mut(id.entry, id.generation)).is_some_and(Operation::cancel)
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

    /// One turn at `now_us`, which is at or after the time of every earlier call: polls the client; gives the session policy what the poll showed, a datagram it accepted, then an activating READY, which starts the next session generation, or the engine's state `Failed` or `Opening`; steps every operation in entry order (its deadline, a cancel, the engine's progress and outcome, what its ended engine request shows the policy, the retirement of that request); matches the INVALIDATED frames the poll received; ends `Failed`, under CONFIRM UNCHALLENGED of the module's invariants, the invalidates sent before the activating READY the poll took that none of its INVALIDATEDs acknowledged; offers each waiting operation to the engine in submit order, an invalidate only while no sent invalidate of its key and interval is pending, and gives the policy what each refusal shows; where an INVALIDATE stays unsent behind its offer, reads every operation's engine outcome once more, and what an ending decided there shows the policy; and gives the policy the passed time last, so a datagram the poll accepted or a READY it took is weighed ahead of a deadline that came in the same turn. A session the policy opens in a turn has its HELLO offered to the transport in the next turn's poll, where the engine queued one: an opening the session table refuses, at a retired peer or a spent bootstrap sequence, queues no HELLO and leaves the engine's state `Failed`.
    ///
    /// Returns the earliest time the driver knows a turn has work that no arriving datagram brings, where a time at or before `now_us`, the engine's 0 among them, means at once: the engine's own deadline, which is 0 while a HELLO waits to leave behind a poll whose transport refused no send, and else the retry time of the refused send; the deadline of each operation with no terminal; the policy's next-open time, the abandonment of its opening in flight or its silence deadline; and `now_us` while an ended request waits to retire, where an INVALIDATE this turn offered stayed unsent, in a turn in which the policy opened a session, whatever retry time a send that the poll's transport refused left in the engine, and behind a poll that received a datagram, whether or not the client accepted it, since one poll makes one receive call and the transport may hold more than that call returned. An invalidate that waits behind a pending one of its key and interval asks for no turn of its own: the turn that ends the pending one offers it. `None` when the driver knows of no such time. The returned time is no bound on the caller's sleep. The driver sees no datagram that stands behind a receive that returned none, which a receive that failed, would block or dropped every frame it took does; it sees no return by the device of a source slot a put waits for or of a receive buffer a get waits for; and it sees no change another holder makes to the shard routes its client shares, which ends the session's gets and puts at the next poll once the route stops admitting the session's tenure. A level-triggered readiness read of the transport shows the first of the three and neither of the others, so the caller keeps that read and, where its device returns capacity with no datagram or another holder can change its shard routes, also turns again within a period of its own. A submit or a cancel behind the turn gives the next turn work at once, whatever time this one returned.
    pub fn turn(&mut self, now_us: u64) -> Option<u64> {
        let began = self.client.state();
        let report = self.client.poll(now_us);
        if report.failed.is_some() {
            self.failed_polls += 1;
            self.last_failure = report.failed;
        }
        self.accepted += u64::from(report.accepted);
        // Whether a decision of this turn opened a session, whose HELLO then waits for the next turn's poll.
        let mut opened = false;
        // The peer was heard where the poll accepted a datagram: one the client dropped, whoever sent it, is no word of the owner's.
        if report.accepted > 0 {
            opened |= self.signal(Signal::Heard, now_us);
        }
        let activated =
            began != SessionState::Active && self.client.state() == SessionState::Active;
        let shown = match self.client.state() {
            SessionState::Active if activated => Some(Signal::Activated),
            SessionState::Failed => Some(Signal::Failed),
            SessionState::Opening => Some(Signal::Reopened),
            SessionState::Active | SessionState::Idle => None,
        };
        if let Some(shown) = shown {
            opened |= self.signal(shown, now_us);
        }
        let turn = Turn {
            now_us,
            generation: self.record.generation,
            accepted: self.accepted,
        };
        // Every entry at or above the table's high-water mark has always been free.
        let high = self.operations.high_water();
        // Whether a sent invalidate is pending, read behind each step and each offer, and whether an INVALIDATE this turn offered stayed unsent.
        let (mut sent, mut unsent) = (false, false);
        for at in 0..high {
            let Some((_, operation)) = self.operations.slot_mut(at) else {
                continue;
            };
            let (dropped, shown) = operation.advance(&mut self.client, turn);
            self.late_results += u64::from(dropped);
            sent |= operation.invalidation().is_some();
            if operation.released() {
                self.operations.remove(at);
            }
            if let Some(shown) = shown {
                opened |= self.signal(shown, now_us);
            }
        }
        self.acknowledge(now_us);
        // The acknowledgments come first, the offers last: every invalidate still sent and pending here went out before the READY this poll took, and no INVALIDATED the engine admitted ahead of that READY named it.
        if activated {
            for at in 0..high {
                if let Some((_, operation)) = self.operations.slot_mut(at) {
                    operation.outlive(now_us);
                }
            }
        }
        // One the engine has no room for keeps its place; an entry whose operation no longer waits leaves the queue. An invalidate keeps its place unoffered while a sent invalidate of its key and interval is pending, one this pass sent among them, so each such invalidate leaves behind the ending of the one before it. The pass finds that sent invalidate in the index, which it fills once, at the first waiting invalidate it weighs so, with every sent invalidate that is pending there.
        let mut indexed = false;
        // The index's slots this pass uses: the entries it holds lie below the high-water mark, so the slots for that many entries hold them with a vacant slot left.
        let index = &mut self.outstanding[..table_len(high as usize)];
        self.waiting.retain(|&at| {
            let live = |at| self.operations.get(at, self.operations.generation_of(at)?);
            let deferred = sent
                && live(at).is_some_and(|new| {
                    new.unsent() && {
                        if !indexed {
                            indexed = true;
                            index.fill(VACANT);
                            for out in 0..high {
                                let pending = live(out).filter(|out| out.invalidation().is_some());
                                if let Some(pending) = pending {
                                    place(index, pending.pair(), out);
                                }
                            }
                        }
                        let defers = |out| live(out).is_some_and(|out| out.defers(new));
                        find(index, new.pair(), |out| out == VACANT, defers).is_some()
                    }
                });
            deferred
                || (self.operations.slot_mut(at)).is_some_and(|(_, operation)| {
                    // An invalidate this offer sends joins a filled index. It waits unsent ahead of the offer, so the fill did not hold its entry, and the index holds an entry once.
                    let joins = indexed && operation.unsent();
                    let (waits, shown) = operation.offer(&mut self.client, self.limits, turn);
                    unsent |= operation.unsent();
                    let left = operation.invalidation().is_some();
                    if joins && left {
                        place(index, operation.pair(), at);
                    }
                    sent |= left;
                    if let Some(shown) = shown {
                        opened |= signal(
                            &self.bounds,
                            &mut self.record,
                            &mut self.client,
                            shown,
                            now_us,
                        );
                    }
                    waits
                })
        });
        // An INVALIDATE the engine did not send may have spent the session's send sequence, which ends the session's gets and puts inside the engine behind this turn's step: each is read once more, and what its ending shows the session policy with it.
        if unsent {
            for at in 0..high {
                let shown = (self.operations.slot_mut(at))
                    .and_then(|(_, operation)| operation.settle(&mut self.client, turn));
                if let Some(shown) = shown {
                    opened |= self.signal(shown, now_us);
                }
            }
        }
        // The passed time comes last, behind everything the turn read.
        opened |= self.signal(Signal::Tick, now_us);
        let wakes = self
            .each()
            .filter_map(|operation| operation.wake_us(now_us));
        // One poll makes one receive call, and a transport promises no empty queue behind a call that returned datagrams, whether or not the client accepted any of them. One that returned none proves no empty queue either, and that wait is the caller's to bound.
        let more = (report.received > 0).then_some(now_us);
        self.client
            .next_deadline_us()
            .into_iter()
            .chain(more)
            .chain(unsent.then_some(now_us))
            // The engine names no turn at once for a HELLO that waits behind a send its poll's transport refused; the turn that opened does.
            .chain(opened.then_some(now_us))
            .chain(self.record.wake_us(&self.bounds))
            .chain(wakes)
            .min()
    }

    /// Gives the session policy `shown` at `now_us`, and returns whether its decision opened a session.
    fn signal(&mut self, shown: Signal, now_us: u64) -> bool {
        signal(
            &self.bounds,
            &mut self.record,
            &mut self.client,
            shown,
            now_us,
        )
    }

    /// Shows the session policy a lost session at `now_us`, as a get ended by its session does, so a case replaces a session through the policy's own opening.
    #[cfg(test)]
    pub(super) fn lose_session(&mut self, now_us: u64) {
        self.signal(Signal::Lost, now_us);
    }

    /// The session policy's record of the peer.
    #[cfg(test)]
    pub(super) fn record(&self) -> Record {
        self.record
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

    /// Sets the session generation, so a test reaches the count's last value.
    #[cfg(test)]
    pub(super) fn start_generation_at(&mut self, generation: u64) {
        self.record.generation = generation;
    }

    /// Starts free entry `entry` at `generation`, so a test reaches an entry's last generation.
    #[cfg(test)]
    pub(super) fn start_entry_at(&mut self, entry: u32, generation: u64) {
        self.operations.start_slot_at(entry, generation);
    }

    /// The operations in entry order.
    fn each(&self) -> impl Iterator<Item = &Operation> {
        (0..self.operations.high_water()).filter_map(|at| {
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
            let named = (0..self.operations.high_water()).find_map(|at| {
                let generation = self.operations.generation_of(at)?;
                let operation = self.operations.get(at, generation)?;
                (operation.acknowledged_by(&invalidated)).then_some((at, generation))
            });
            match named.and_then(|(at, generation)| self.operations.get_mut(at, generation)) {
                Some(operation) => operation.acknowledge(now_us),
                None => self.late_results += 1,
            }
        }
    }
}

/// Gives the session policy `shown` at `now_us`, keeps the record it returns, and carries its action out on `client`: the one place the driver opens a session or ends an opening. Returns whether the decision opened a session.
fn signal<'m, D: Datagrams<'m>>(
    bounds: &Bounds,
    record: &mut Record,
    client: &mut Client<'m, D>,
    shown: Signal,
    now_us: u64,
) -> bool {
    let (next, action) = policy::decide(bounds, *record, shown, now_us);
    *record = next;
    match action {
        Some(Action::Open) => client.session(now_us),
        Some(Action::Abandon) => client.abandon_opening(),
        None => {}
    }
    action == Some(Action::Open)
}
