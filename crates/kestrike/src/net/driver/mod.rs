//! The request driver: one engine client for one owner endpoint, turned by its caller, which serves get, miss, put and invalidate over any [`Datagrams`] transport and ends every operation once.
//!
//! Invariants owned by this module:
//!
//! - CALLER-DRIVEN: the driver reads no clock, starts no thread and touches no device. The caller passes the time to every call that needs one, the boot-nonce source and the key function at construction, and calls [`Driver::turn`] in its own loop.
//! - BOUNDED: the table's entries and its queues are allocated at construction and charged to the caller's budget with the client's request table and the client; a refused construction leaves the budget unchanged. A submit, a cancel, a take and a turn allocate nothing, and a full table refuses a submit.
//! - EVERY OPERATION ENDS ONCE: a submitted operation gets exactly one [`Terminal`], written by the first turn at or after its deadline at the latest, and a terminal stays as written. [`Counters::late_results`] counts the results dropped behind one.
//! - A put is begun with the engine at most once. One a send call was offered a frame of ends `Expired` or in the outcome the engine settled, `Unknown` where no reply settled it.
//! - An invalidate ends `Acknowledged` only on the INVALIDATED that names the request field its own engine call returned, taken while the session generation of that call stands.
//! - The session generation counts the activating READYs the engine accepted. The engine's state leaves `Active` only where the session policy opens a session and returns to it only where an activating READY is accepted, which answers a CONFIRM a poll sent after its receive batch, so each activation shows as a turn whose poll began in another state and ended `Active`.
//! - ONLY THE POLICY OPENS: the driver calls the engine's `session` and `abandon_opening` nowhere but for an action of [`policy::decide`], whose record it keeps for the one peer. A turn gives the policy what its poll showed, then what each operation's ending and each refusal showed, and the passed time last, so what the poll read is weighed ahead of a deadline of the same turn.
//!
//! An operation waits in its entry until a turn's engine call admits it. The engine's `RequestPressure` and `ReceivePressure` leave it waiting; `NoSession` and `Unrouted` end it [`Outcome::OwnerUnavailable`]; one still waiting at its deadline never starts.
//!
//! # Sessions
//!
//! The driver opens a session at its first turn, and again on the engine's state `Failed`, on a `NoSession` refusal or a request ended by its session while the session stood, on an `Unrouted` refusal, and when the owner stays silent, each inside the bounds of [`SessionPolicy`]; the policy's module states the rule and the condition under which the client serves again.
//!
//! # Slots
//!
//! Every submit routes its key through the key function to a slot. This driver serves one slot of one endpoint; an index at or above the slot count names no slot, and its operation ends `OwnerUnavailable` with nothing sent.

use std::collections::VecDeque;

use crate::storage::EngineBudget;

use super::auth::{EntropyError, KeyEntry};
use super::client::{AdmissionRefusals, Client, ClientMemory, SessionState};
use super::datagram::Datagrams;
use super::fetch::FetchReport;

mod config;
mod operation;
mod policy;

pub use config::{DriverConfig, DriverError, DriverMemory, KeyFunction};
use operation::{Entry, Operation, Turn};
pub use operation::{
    Limits, Object, OperationId, Outcome, Refusal, Refused, Request, Submit, Taken, Terminal,
};
#[cfg(test)]
pub(super) use operation::{PLANT, Plant};
pub use policy::SessionPolicy;
pub(super) use policy::{Action, Bounds, Record, Signal};
#[cfg(test)]
pub(super) use policy::{Standing, decide};

/// Slots this driver serves.
const SLOTS: u32 = 1;

/// The index of the one endpoint, as a terminal names it.
const ENDPOINT: u32 = 0;

/// One owned snapshot of the driver's counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// The engine's fetch counters over the client's life.
    pub fetch: FetchReport,
    /// The engine's refusals of a GET at admission; a get that waits for engine room counts once a turn.
    pub refusals: AdmissionRefusals,
    /// Entries that hold an operation: pending, ended and untaken, or taken with its engine request still retiring.
    pub entries_in_use: u32,
    /// Results dropped behind a terminal: each result the owner decided that the engine held in the turn whose deadline or cancel wrote the terminal, and each INVALIDATED that named no pending invalidate. The driver reads no reply that arrives for a get or a put after that turn, and the engine drops a get's reply in the poll of its deadline's turn; neither is counted here.
    pub late_results: u64,
}

/// A request driver over transport `D`, borrowing its client's receive pool and release board for `'m`.
pub struct Driver<'m, D> {
    client: Client<'m, D>,
    limits: Limits,
    key_function: KeyFunction,
    entries: Box<[Entry]>,
    /// The free entries; a submit takes the last.
    free: Vec<u32>,
    /// The entries whose operations wait for the engine to admit them, in submit order. A turn's last pass over it keeps exactly those, so it never holds an entry twice and never grows past the table.
    waiting: VecDeque<u32>,
    bounds: Bounds,
    /// The session policy's record of the one peer, which holds the session generation.
    record: Record,
    /// Datagrams the client's polls received so far, by which the policy tells whether the owner was heard since a request's admission.
    received: u64,
    late_results: u64,
}

impl<'m, D: Datagrams<'m>> Driver<'m, D> {
    /// Builds the client's request table from `memory.endpoint`, the client over `transport` with its boot nonce filled by `nonce`, and a table of `config.entries` operations, charging all three to `budget`.
    ///
    /// # Errors
    ///
    /// `Entries` for a table of no entry, `Slots` for any slots but one slot that holds endpoint 0 alone, `BackoffCeiling` and `SilenceFloor` as the policy's two values stand against the client's timing, `Budget` when the table's bytes or the request table's do not fit, and `Client` as [`Client::initialize`] refuses; `budget` is unchanged on every error, and `nonce` runs only where the client's own checks reach it.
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
        let bounds = Bounds::new(config.policy, &config.client)?;
        let entries = config.entries as usize;
        let mut staged = *budget;
        // Each entry, with its place in the free list and in the waiting queue.
        let table = entries.saturating_mul(size_of::<Entry>() + 2 * size_of::<u32>());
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
            entries: (0..entries).map(|_| Entry::default()).collect(),
            free: (0..config.entries).rev().collect(),
            waiting: VecDeque::with_capacity(entries),
            bounds,
            record: Record::START,
            received: 0,
            late_results: 0,
        })
    }

    /// The activating READYs the engine accepted so far: 0 until the first session is active, and one more for each session that became active since.
    pub fn session_generation(&self) -> u64 {
        self.record.generation
    }

    /// Takes `submit` into a free entry at `now_us`, the time of the caller's call, to wait there until a turn's engine call admits it.
    ///
    /// # Errors
    ///
    /// `Invalid` as [`Limits::admits`] judges the submit at `now_us`, then `Busy` for a full table. A refusal changes nothing, allocates nothing and returns the submit whole.
    pub fn submit(&mut self, submit: Submit, now_us: u64) -> Result<OperationId, Refused> {
        let cause = if !self.limits.admits(&submit, now_us) {
            Refusal::Invalid
        } else if let Some(at) = self.free.pop() {
            let slot = (self.key_function)(&submit.key, SLOTS);
            let entry = &mut self.entries[at as usize];
            entry.operation = Some(Operation::new(submit, slot));
            self.waiting.push_back(at);
            return Ok(OperationId {
                entry: at,
                generation: entry.generation,
            });
        } else {
            Refusal::Busy
        };
        Err(Refused { cause, submit })
    }

    /// Cancels operation `id` and returns whether this call did: true for an operation with no terminal that no earlier call cancelled. The next turn acts on it, after its poll and behind its deadline: at or after the deadline the operation ends `Expired`; else a get or an invalidate ends `Cancelled`, a put the engine has not admitted ends `NotStarted`, and a put the engine holds, whose BEGIN that poll may still send, ends in the outcome the engine settles once its cancel left, or `Expired` at its deadline.
    pub fn cancel(&mut self, id: OperationId) -> bool {
        self.operation(id).is_some_and(Operation::cancel)
    }

    /// Reads and removes the terminal of operation `id`. The entry takes another operation once the terminal was taken and the engine's request retired, which a later turn may complete.
    pub fn take(&mut self, id: OperationId) -> Taken {
        let Some(operation) = self.operation(id) else {
            return Taken::Gone;
        };
        let taken = operation.take();
        if operation.released() {
            self.release(id.entry);
        }
        taken
    }

    /// One turn at `now_us`, which is at or after the time of every earlier call: polls the client; gives the session policy what the poll showed, a received datagram, then an activating READY, which starts the next session generation, or the engine's state `Failed` or `Opening`; steps every operation in entry order (its deadline, a cancel, the engine's progress and outcome, what its ended engine request shows the policy, the retirement of that request); matches the INVALIDATED frames the poll received; offers each waiting operation to the engine in submit order; and gives the policy the passed time last, so a datagram or a READY the poll read is weighed ahead of a deadline that came in the same turn. A session the policy opens in a turn sends its HELLO in the next turn's poll.
    ///
    /// Returns the earliest time a turn has work that no arriving datagram brings, where a time at or before `now_us`, the engine's 0 among them, means at once: the engine's own deadline, which is 0 while a HELLO waits to leave; the deadline of each operation with no terminal; the policy's next-open time, the abandonment of its opening in flight or its silence deadline; and `now_us` while an ended request waits to retire or an INVALIDATE waits for the transport to take it. `None` when only an arriving datagram or a submit gives the driver work.
    pub fn turn(&mut self, now_us: u64) -> Option<u64> {
        let began = self.client.state();
        let received = self.client.poll(now_us).received;
        self.received += u64::from(received);
        if received > 0 {
            self.signal(Signal::Heard, now_us);
        }
        let shown = match self.client.state() {
            SessionState::Active if began != SessionState::Active => Some(Signal::Activated),
            SessionState::Failed => Some(Signal::Failed),
            SessionState::Opening => Some(Signal::Reopened),
            SessionState::Active | SessionState::Idle => None,
        };
        if let Some(shown) = shown {
            self.signal(shown, now_us);
        }
        let turn = Turn {
            now_us,
            generation: self.record.generation,
            received: self.received,
        };
        for at in 0..self.entries.len() {
            let Some(operation) = &mut self.entries[at].operation else {
                continue;
            };
            let (dropped, shown) = operation.advance(&mut self.client, turn);
            self.late_results += u64::from(dropped);
            if operation.released() {
                self.release(at as u32);
            }
            if let Some(shown) = shown {
                self.signal(shown, now_us);
            }
        }
        self.acknowledge(now_us);
        // One the engine has no room for keeps its place; an entry whose operation no longer waits leaves the queue.
        self.waiting.retain(|&at| {
            let Some(operation) = self.entries[at as usize].operation.as_mut() else {
                return false;
            };
            let (waits, shown) = operation.offer(&mut self.client, self.limits, turn);
            if let Some(shown) = shown {
                signal(
                    &self.bounds,
                    &mut self.record,
                    &mut self.client,
                    shown,
                    now_us,
                );
            }
            waits
        });
        self.signal(Signal::Tick, now_us);
        let wakes = self
            .operations()
            .filter_map(|operation| operation.wake_us(now_us));
        self.client
            .next_deadline_us()
            .into_iter()
            .chain(self.record.wake_us(&self.bounds))
            .chain(wakes)
            .min()
    }

    /// Gives the session policy `shown` at `now_us`.
    fn signal(&mut self, shown: Signal, now_us: u64) {
        signal(
            &self.bounds,
            &mut self.record,
            &mut self.client,
            shown,
            now_us,
        );
    }

    /// Shows the session policy a lost session at `now_us`, as a request ended by its session does, so a case replaces a session through the policy's own opening.
    #[cfg(test)]
    pub(super) fn lose_session(&mut self, now_us: u64) {
        self.signal(Signal::Lost, now_us);
    }

    /// The session policy's record of the peer.
    #[cfg(test)]
    pub(super) fn record(&self) -> Record {
        self.record
    }

    /// An owned snapshot of the counters as the last turn left them.
    pub fn counters(&self) -> Counters {
        Counters {
            fetch: self.client.fetch_report(),
            refusals: self.client.refusals(),
            entries_in_use: (self.entries.len() - self.free.len()) as u32,
            late_results: self.late_results,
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

    fn operations(&self) -> impl Iterator<Item = &Operation> {
        self.entries
            .iter()
            .filter_map(|entry| entry.operation.as_ref())
    }

    /// The operation `id` names, while its entry still holds it.
    fn operation(&mut self, id: OperationId) -> Option<&mut Operation> {
        let entry = self.entries.get_mut(id.entry as usize)?;
        (entry.generation == id.generation)
            .then_some(entry.operation.as_mut())
            .flatten()
    }

    /// Frees entry `at`, so its next operation carries the next generation.
    fn release(&mut self, at: u32) {
        let entry = &mut self.entries[at as usize];
        entry.operation = None;
        entry.generation += 1;
        self.free.push(at);
    }

    /// Ends `Acknowledged` each pending invalidate whose own request field an INVALIDATED the client received names. Every pending invalidate was sent under the standing session generation, since the turn's step ended the others first. An INVALIDATED that names no pending invalidate is dropped and counted.
    fn acknowledge(&mut self, now_us: u64) {
        while let Some(invalidated) = self.client.take_invalidated() {
            let request = invalidated.request;
            #[cfg(test)]
            let request = (operation::planted(Plant::OldestAcknowledged))
                .then(|| self.operations().filter_map(Operation::invalidation).min())
                .flatten()
                .unwrap_or(request);
            let named = (self.entries.iter_mut())
                .filter_map(|entry| entry.operation.as_mut())
                .find(|operation| operation.invalidation() == Some(request));
            match named {
                Some(operation) => operation.acknowledge(now_us),
                None => self.late_results += 1,
            }
        }
    }
}

/// Gives the session policy `shown` at `now_us`, keeps the record it returns, and carries its action out on `client`: the one place the driver opens a session or ends an opening.
fn signal<'m, D: Datagrams<'m>>(
    bounds: &Bounds,
    record: &mut Record,
    client: &mut Client<'m, D>,
    shown: Signal,
    now_us: u64,
) {
    let (next, action) = policy::decide(bounds, *record, shown, now_us);
    *record = next;
    match action {
        Some(Action::Open) => client.session(now_us),
        Some(Action::Abandon) => client.abandon_opening(),
        None => {}
    }
}
