//! The cluster's logical clients: one request driver each, whose endpoint
//! `i` is owner `i`, turned by the cluster's controller.
//!
//! A logical client holds no engine of its own. Its driver opens every
//! session, routes each key by the key function the run declares and ends
//! every operation once; the partitions submit, cancel and collect through
//! this module, and one candidate for each client turns its driver.
//!
//! - A HANDLE STAYS BESIDE ITS DRIVER: a [`Handle`] names the logical
//!   client whose driver issued it. A driver reads another driver's handle
//!   as one of its own, so every call here that takes a handle also takes
//!   the client it is used for and refuses a handle of another client.
//! - A TERMINAL IS TAKEN IN THE TURN THAT WROTE IT and kept here until a
//!   partition collects it, so a driver's entry is free again as soon as
//!   its engine request retires, whenever the collection is selected.
//! - What an engine handed a get that did not complete is read from the
//!   driver's record of its own takes, which the clients arm for their
//!   life: a terminal other than `Complete` carries none of those bytes.

use std::cell::RefCell;
use std::rc::Rc;

use crate::sim::choice::Candidate;
use crate::storage::CacheVersion;

use super::super::super::client::SessionState;
use super::super::super::driver::{
    self, Driver, Exposed, OperationId, Outcome, Refused, Request, Submit, Taken, Terminal,
};
use super::super::super::fetch::{FragmentLease, Outcome as Fetched};
use super::super::super::link::Net;
use super::super::super::owner_tests::Mux;
use super::super::super::requests::RequestId;
use super::super::{LINK_TURN_US, WAIT_US};
use super::{CLIENT_POLL, CLIENTS, candidate};

/// One operation of a logical client: the client whose driver issued it and
/// the driver's own handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Handle {
    client: usize,
    id: OperationId,
}

/// A collected operation: its terminal, whether a step of a get took a
/// fragment from its endpoint's engine, by the driver's mark, the endpoint
/// whose engine handed every such fragment out, by that mark, which names
/// none where two takes named two endpoints, what that
/// engine handed the get, by the driver's record of the bytes, and the
/// outcome the engine gave the get, by the driver's record of what its
/// step read from the engine ahead of the terminal: `None` for a get that
/// its driver ended with no outcome of an engine, and for a put and an
/// invalidate. `unallocated` is the driver's record, made at the same
/// step, of whether a fragment's manifest of the get named allocation
/// zero. `taken_us` is the time of the clients' turn that took the terminal
/// from its driver, which is the turn that wrote it: the clients' own
/// reading of when the operation ended, apart from the time the terminal
/// states.
pub(super) struct Decided {
    pub(super) terminal: Terminal,
    pub(super) handed: bool,
    pub(super) handing: Option<u32>,
    pub(super) exposed: Option<Exposed>,
    pub(super) engine: Option<Fetched>,
    pub(super) unallocated: bool,
    pub(super) taken_us: u64,
}

/// What the cluster's controller asks of the logical clients, with their
/// drivers' lifetimes erased as [`Cell`](super::Cell) erases a partition's.
pub(super) trait Logical {
    /// Pushes the turn candidate of each client whose driver has work at
    /// `now`: a datagram or a returned transmit reference on one of its
    /// links, or a time its last turn named.
    fn runnable(&self, now: u64, out: &mut Vec<Candidate>);
    /// The earliest time past `now` that a driver's last turn named.
    fn next_due(&self, now: u64) -> Option<u64>;
    /// Turns `client`'s driver at `now` and takes each terminal the turn
    /// wrote; the datagrams the turn's receive took off the client's links,
    /// and above bit 32 the datagrams the links took from its sends, which
    /// leaves out a datagram that a link refused.
    fn turn(&mut self, client: usize, now: u64) -> u64;
    /// Drops the lease the kept-lease plant holds behind a request its
    /// engine retired, and returns what that engine held around the drop;
    /// `None` where the plant holds no such lease. The default, for a
    /// world with no logical client, holds none.
    fn release_kept(&mut self) -> Option<Released> {
        None
    }
    /// Whether the kept-lease plant holds, at an engine of `owner`, a
    /// fragment's lease behind a request that the engine retired. The
    /// default, for a world with no logical client, holds none.
    fn holds_lease(&self, _owner: u8) -> bool {
        false
    }

    /// Whether the kept-lease plant's own GET stands at an engine of
    /// `owner` as a request that the plant has neither turned into a held
    /// lease nor retired. Until then the request is the fixture's own and
    /// no work of the owner. The default, for a world with no logical
    /// client, asks for none.
    fn asking(&self, _owner: u8) -> bool {
        false
    }
}

/// What an engine held around the drop of the kept-lease plant's lease.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Released {
    /// The engine's live requests, active and draining, with the lease
    /// held.
    pub(crate) live: u32,
    /// Its receive reservations with the lease held.
    pub(crate) reserved: u32,
    /// Its receive reservations once the lease dropped.
    pub(crate) returned: u32,
}

/// The kept-lease plant's hold, by its steps.
enum Kept<'m> {
    /// The plant asked for nothing.
    Nothing,
    /// A GET the plant began at `client`'s engine of `owner`, under the
    /// driver, stands with no fragment taken.
    Asked {
        client: usize,
        owner: u8,
        id: RequestId,
    },
    /// The plant holds the GET's first fragment and cancelled the GET,
    /// whose request the engine has not retired.
    Closing {
        client: usize,
        owner: u8,
        id: RequestId,
        lease: FragmentLease<'m>,
    },
    /// The GET ended with no fragment taken, so the plant holds no lease
    /// and never will, and its request waits for the engine to retire it.
    Ending {
        client: usize,
        owner: u8,
        id: RequestId,
    },
    /// The engine retired the request, and the lease holds its receive
    /// box.
    Held {
        client: usize,
        owner: u8,
        lease: FragmentLease<'m>,
    },
}

/// A world of stand-in partitions holds no logical client.
impl Logical for () {
    fn runnable(&self, _: u64, _: &mut Vec<Candidate>) {}

    fn next_due(&self, _: u64) -> Option<u64> {
        None
    }

    fn turn(&mut self, client: usize, _: u64) -> u64 {
        unreachable!("a world with no logical client proposes no turn of client {client}")
    }
}

/// The two logical clients of one cluster world.
pub(super) struct Clients<'m> {
    drivers: [Driver<'m, Mux<'m>>; CLIENTS],
    /// Each client's link to each owner, in owner order.
    nets: [Vec<Rc<RefCell<Net<'m>>>>; CLIENTS],
    /// The time each driver's last turn named for its next; 0, which is at
    /// once, before the first turn.
    due: [Option<u64>; CLIENTS],
    /// The time of each driver's last turn.
    turned: [Option<u64>; CLIENTS],
    /// The operations each driver holds with no terminal taken, in submit
    /// order.
    pending: [Vec<OperationId>; CLIENTS],
    /// The terminals taken from the drivers that no partition has
    /// collected, in the order the turns wrote them, each with the outcome
    /// an engine gave its operation and whether a fragment's manifest of
    /// it named allocation zero, both read from the driver ahead of the
    /// take, and the time of the turn that took it.
    decided: Vec<(Handle, Terminal, Option<Fetched>, bool, u64)>,
    /// The driver's marks of the gets whose steps take a fragment, armed
    /// while the clients live, with its record of the fragments' bytes
    /// unless a control planted that record's absence.
    _exposing: driver::Exposing,
    /// What the kept-lease plant holds.
    kept: Kept<'m>,
    /// The receive boxes that the kept-lease plant's own get reserved at
    /// its engine where the plant asked: the get's initial grant.
    asked_boxes: u32,
}

thread_local! {
    /// A negative control's planted defect: the clients arm no record of
    /// the bytes of the engines' fragments, so no GET's exposed bytes reach
    /// the checker, while the marks still say which GETs took a fragment.
    static UNARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A case's planted defect: the clients take no terminal of an
    /// operation of this kind from a driver, so a partition collects none.
    /// For the partitions that is a driver that never ends an accepted
    /// operation of the kind.
    static ENDLESS: std::cell::Cell<Option<Unended>> = const { std::cell::Cell::new(None) };
    /// A case's planted defect: each terminal that the clients hand a
    /// partition names this endpoint, in the place of the one its driver
    /// wrote.
    static NAMING: std::cell::Cell<Option<Option<u32>>> = const { std::cell::Cell::new(None) };
    /// A case's planted defect: the driver returns the terminal of the
    /// first invalidate it accepts and never frees that invalidate's entry
    /// of its table. `Some(None)` while the plant waits for that
    /// invalidate, and then its handle.
    static KEEPING: std::cell::Cell<Option<Option<Handle>>> = const { std::cell::Cell::new(None) };
    /// A case's planted defect: each terminal that the clients hand a
    /// partition with the first outcome reads the second in its place, and
    /// where the second is `Failed` it carries the integrity status and no
    /// object, as the driver's refusal of a manifest does. For the
    /// partitions that is a driver that reports another ending of an
    /// operation than the one its steps reached.
    static REPORTING: std::cell::Cell<Option<(Outcome, Outcome)>> =
        const { std::cell::Cell::new(None) };
    /// A case's planted defect: the record of a get's bytes that the
    /// clients hand a partition holds its entry with no byte in it, while
    /// the driver's mark still says that a step of the get took a
    /// fragment.
    static EMPTIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A case's planted defect: the record of a get's bytes that the
    /// clients hand a partition holds its first byte changed, so the bytes
    /// are a prefix of no upload.
    static GARBLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Narrows the two planted defects of a get's record above to the
    /// gets that an engine ended incomplete, by the driver's record of the
    /// engine's outcome: the record of every other get is handed out as
    /// the driver kept it.
    static INCOMPLETE_ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// One terminal the clients handed a partition: its outcome and the
/// endpoint it names.
type HandedOut = (Outcome, Option<u32>);

/// One entry of a case's record of the terminals handed out: the terminal
/// beside the outcome an engine gave its operation, and the time of the
/// turn that admitted the operation, where its terminal holds one.
type Witnessed = (HandedOut, Option<Fetched>, Option<u64>);

thread_local! {
    /// A case's record of each terminal the clients hand a partition, in
    /// the order handed, once a case has asked for it, each beside the
    /// outcome an engine gave its operation.
    static HANDED_OUT: RefCell<Option<Vec<Witnessed>>> = const { RefCell::new(None) };
}

/// A case's record of the terminals handed out, which ends where this
/// drops.
pub(super) struct Witnessing;

impl Drop for Witnessing {
    fn drop(&mut self) {
        HANDED_OUT.set(None);
    }
}

/// Starts, for the clients that run on this thread while the returned
/// guard lives, the record [`witnessed`] reads: the outcome and the
/// endpoint of each terminal the clients hand a partition, as the driver
/// wrote them.
pub(super) fn witnessing() -> Witnessing {
    HANDED_OUT.set(Some(Vec::new()));
    Witnessing
}

/// The record [`witnessing`] started, so far.
pub(super) fn witnessed() -> Vec<HandedOut> {
    HANDED_OUT.with_borrow(|record| {
        let handed = record.iter().flatten();
        handed.map(|(terminal, ..)| *terminal).collect()
    })
}

/// The outcome an engine gave the operation of each terminal that
/// [`witnessed`] lists, in the same order: `None` for an operation that
/// its driver ended with no outcome of an engine.
pub(super) fn witnessed_engines() -> Vec<Option<Fetched>> {
    HANDED_OUT.with_borrow(|record| {
        let handed = record.iter().flatten();
        handed.map(|(_, engine, _)| *engine).collect()
    })
}

/// Whether each terminal that [`witnessed`] lists holds an admission, in
/// the same order: for an invalidate, that a turn's transport took its
/// INVALIDATE, and for a get or a put, that an engine admitted it.
pub(super) fn witnessed_admissions() -> Vec<bool> {
    HANDED_OUT.with_borrow(|record| {
        let handed = record.iter().flatten();
        handed.map(|(.., admitted)| admitted.is_some()).collect()
    })
}

/// The planted defect of [`naming`], taken out again where this drops.
pub(super) struct Naming;

impl Drop for Naming {
    fn drop(&mut self) {
        NAMING.set(None);
    }
}

/// Plants, for the clients that run on this thread while the returned
/// guard lives, terminals that name `endpoint` as the endpoint whose reply
/// decided them, whatever their outcome.
pub(super) fn naming(endpoint: Option<u32>) -> Naming {
    NAMING.set(Some(endpoint));
    Naming
}

/// The planted defect of [`emptied`], taken out again where this drops.
pub(super) struct Emptied;

impl Drop for Emptied {
    fn drop(&mut self) {
        EMPTIED.set(false);
    }
}

/// Plants, for the clients that run on this thread while the returned
/// guard lives, a record of the engines' fragments that keeps an entry
/// for each get whose step took one and none of the entry's bytes.
pub(super) fn emptied() -> Emptied {
    EMPTIED.set(true);
    Emptied
}

/// The planted defect of [`garbled`], taken out again where this drops.
pub(super) struct Garbled;

impl Drop for Garbled {
    fn drop(&mut self) {
        GARBLED.set(false);
    }
}

/// Plants, for the clients that run on this thread while the returned
/// guard lives, a record of the engines' fragments whose entry for a get
/// holds another first byte than the engine handed out.
pub(super) fn garbled() -> Garbled {
    GARBLED.set(true);
    Garbled
}

/// The narrowing of [`incomplete_alone`], taken out again where this
/// drops.
pub(super) struct IncompleteAlone;

impl Drop for IncompleteAlone {
    fn drop(&mut self) {
        INCOMPLETE_ALONE.set(false);
    }
}

/// Narrows, for the clients that run on this thread while the returned
/// guard lives, the planted defects of [`emptied`] and [`garbled`] to the
/// gets that an engine ended incomplete: a get that its driver ended
/// alone behind a fragment keeps the record of its bytes.
pub(super) fn incomplete_alone() -> IncompleteAlone {
    INCOMPLETE_ALONE.set(true);
    IncompleteAlone
}

/// The planted defect of [`reporting`], taken out again where this drops.
pub(super) struct Reporting;

impl Drop for Reporting {
    fn drop(&mut self) {
        REPORTING.set(None);
    }
}

/// Plants, for the clients that run on this thread while the returned
/// guard lives, a driver that reports the outcome `to` for each operation
/// it ended `from`: the terminal a partition collects names that outcome,
/// with the integrity status and no object where `to` is `Failed`, and
/// its times, its endpoint, the driver's mark of a take, its record of
/// the bytes and its record of the engine's outcome stay as the
/// operation's steps left them.
pub(super) fn reporting(from: Outcome, to: Outcome) -> Reporting {
    REPORTING.set(Some((from, to)));
    Reporting
}

/// [`reporting`] `OwnerUnavailable` for each operation the driver ended
/// `Cancelled`: a driver that reports a get it ended behind an admission
/// as one that no endpoint admitted.
pub(super) fn unadmitting() -> Reporting {
    reporting(Outcome::Cancelled, Outcome::OwnerUnavailable)
}

/// The planted defect of [`keeping`], taken out again where this drops.
pub(super) struct Keeping;

impl Drop for Keeping {
    fn drop(&mut self) {
        KEEPING.set(None);
    }
}

/// Plants, for the clients that run on this thread while the returned
/// guard lives, a driver that keeps the table entry of the first
/// invalidate it accepts: [`Clients::submit`] notes that invalidate, its
/// terminal is taken and collected as any other, and [`Clients::retired`]
/// answers no for it.
pub(super) fn keeping() -> Keeping {
    KEEPING.set(Some(None));
    Keeping
}

/// The kind of operation that the planted defect of [`never_ending`]
/// leaves with no terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unended {
    Gets,
    Uploads,
    Invalidates,
}

/// The planted defect of [`never_ending`], taken out again where this
/// drops.
pub(super) struct Endless;

impl Drop for Endless {
    fn drop(&mut self) {
        ENDLESS.set(None);
    }
}

/// Plants, for the clients that run on this thread while the returned
/// guard lives, a driver that never ends an accepted operation of `kind`.
pub(super) fn never_ending(kind: Unended) -> Endless {
    ENDLESS.set(Some(kind));
    Endless
}

/// [`never_ending`] for an accepted invalidate.
pub(super) fn endless() -> Endless {
    never_ending(Unended::Invalidates)
}

/// The planted defect of [`unarmed`], taken out again where this drops.
pub(super) struct Unarmed;

impl Drop for Unarmed {
    fn drop(&mut self) {
        UNARMED.set(false);
    }
}

/// Plants, for the clients built on this thread while the returned guard
/// lives, clients that arm no record of the bytes of the engines'
/// fragments.
pub(super) fn unarmed() -> Unarmed {
    UNARMED.set(true);
    Unarmed
}

impl<'m> Clients<'m> {
    /// The clients over `drivers`, whose links to the owners are `nets`.
    /// They arm the driver's marks of the gets whose steps take a fragment
    /// and its record of the fragments' bytes, for their life.
    pub(super) fn new(
        drivers: [Driver<'m, Mux<'m>>; CLIENTS],
        nets: [Vec<Rc<RefCell<Net<'m>>>>; CLIENTS],
    ) -> Self {
        Self {
            drivers,
            nets,
            due: [Some(0); CLIENTS],
            turned: [None; CLIENTS],
            pending: [Vec::new(), Vec::new()],
            decided: Vec::new(),
            _exposing: if UNARMED.get() {
                driver::mark()
            } else {
                driver::expose()
            },
            kept: Kept::Nothing,
            asked_boxes: 0,
        }
    }

    /// The owners the clients hold a link to, which is the count of slots
    /// the drivers' key function is given.
    pub(super) fn owners(&self) -> u32 {
        self.nets[0].len() as u32
    }

    /// Submits `submit` to `client`'s driver at `now` and turns the driver
    /// there: the driver names a turn at once behind a submit, and its
    /// caller takes that turn as it returns from the call, so an engine
    /// admits the operation at the time of its submit, where its session
    /// and its room allow. That turn's offer sends an invalidate's
    /// INVALIDATE itself, where the transport takes it and no sent
    /// invalidate of its key and interval is pending; a later turn sends
    /// the first frame of a get or a put.
    pub(super) fn submit(
        &mut self,
        client: usize,
        submit: Submit,
        now: u64,
    ) -> Result<Handle, Refused> {
        let invalidate = matches!(submit.request, Request::Invalidate { .. });
        let kind = match submit.request {
            Request::Get => Unended::Gets,
            Request::Put { .. } => Unended::Uploads,
            Request::Invalidate { .. } => Unended::Invalidates,
        };
        let id = self.drivers[client].submit(submit, now)?;
        // Under the planted defect the first accepted invalidate keeps its
        // entry.
        if invalidate && KEEPING.get() == Some(None) {
            KEEPING.set(Some(Some(Handle { client, id })));
        }
        // Under the planted defect no turn takes a terminal of an
        // operation of its kind.
        if ENDLESS.get() != Some(kind) {
            self.pending[client].push(id);
        }
        self.called(client, now);
        Ok(Handle { client, id })
    }

    /// Cancels `handle` at `client`'s driver at `now` and turns the driver
    /// there, as behind a submit, so the cancel takes effect at its own
    /// time; false, with no turn, for a handle another client's driver
    /// issued, which reaches no driver, and for an operation that has its
    /// terminal or was cancelled before.
    pub(super) fn cancel(&mut self, client: usize, handle: Handle, now: u64) -> bool {
        let cancelled = handle.client == client && self.drivers[client].cancel(handle.id);
        if cancelled {
            self.called(client, now);
        }
        cancelled
    }

    /// The turn of `client`'s driver right behind a submit or a cancel at
    /// `now`. The call gave the driver work, so this turn counts as the
    /// first of its instant, whatever turn stood there before it.
    fn called(&mut self, client: usize, now: u64) {
        self.turned[client] = None;
        self.turn(client, now);
    }

    /// Whether `client`'s operation `handle` has a terminal no partition
    /// collected; false for a handle another client's driver issued.
    pub(super) fn decided(&self, client: usize, handle: Handle) -> bool {
        handle.client == client && self.decided.iter().any(|(held, ..)| *held == handle)
    }

    /// Collects the terminal of `client`'s operation `handle` with what an
    /// engine handed it; `None` while it has none, and for a handle another
    /// client's driver issued.
    pub(super) fn collect(&mut self, client: usize, handle: Handle) -> Option<Decided> {
        if handle.client != client {
            return None;
        }
        let at = self.decided.iter().position(|(held, ..)| *held == handle)?;
        let (_, mut terminal, engine, unallocated, taken_us) = self.decided.remove(at);
        HANDED_OUT.with_borrow_mut(|record| {
            if let Some(record) = record {
                let handed = (terminal.outcome, terminal.endpoint);
                record.push((handed, engine, terminal.admitted_us));
            }
        });
        if let Some(named) = NAMING.get() {
            terminal.endpoint = named;
        }
        if let Some((_, to)) = REPORTING
            .get()
            .filter(|(from, _)| terminal.outcome == *from)
        {
            terminal.outcome = to;
            if to == Outcome::Failed {
                terminal.status = Some(super::Status::IntegrityError);
                terminal.object = None;
            }
        }
        let mark = driver::take_handed(&terminal);
        let (handed, handing) = (mark.is_some(), mark.flatten());
        let mut exposed = driver::take_exposed(&terminal);
        let planted = !INCOMPLETE_ALONE.get() || matches!(engine, Some(Fetched::Incomplete(_)));
        if let Some(exposed) = exposed.as_mut().filter(|_| planted && EMPTIED.get()) {
            exposed.bytes.clear();
        }
        if let Some(first) = (exposed.as_mut().filter(|_| planted && GARBLED.get()))
            .and_then(|exposed| exposed.bytes.first_mut())
        {
            *first ^= 1;
        }
        Some(Decided {
            terminal,
            handed,
            handing,
            exposed,
            engine,
            unallocated,
            taken_us,
        })
    }

    /// Whether `client`'s collected operation `handle` has left its
    /// driver's table, which it does once its engine request retired.
    /// Under the planted defect of [`keeping`] the invalidate it noted
    /// never has.
    pub(super) fn retired(&self, client: usize, handle: Handle) -> bool {
        handle.client == client
            && KEEPING.get() != Some(Some(handle))
            && self.drivers[client].retired(handle.id)
    }

    /// Whether `client`'s session with `owner` is active.
    pub(super) fn active(&self, client: usize, owner: u8) -> bool {
        let engine = self.drivers[client].client_of(usize::from(owner));
        engine.state() == SessionState::Active
    }

    /// Whether the engines at `owner` hold nothing of finished work: each
    /// client's engine there holds no live request, active or draining,
    /// and no receive reservation, and client 0's holds no live upload and
    /// no source slot that holds a piece or a device reference. A driver's
    /// table says of an operation that its entry is gone, and these reads
    /// ask the engines themselves. The kept-lease plant's own get, while
    /// the plant has neither turned it into a held lease nor retired it
    /// ([`Logical::asking`]), is a request of the fixture and no work of
    /// the owner. It is left out of its engine's count, and nothing else
    /// is: that engine then has to hold the plant's get as its one live
    /// request, and the boxes that get reserved where the plant asked as
    /// its only receive reservation. An engine closes a request only where
    /// its holder retires it, and the plant retires its get by leaving
    /// that state, so one live request at that engine is the plant's own.
    /// A second request, a further
    /// reservation, an upload or a source slot at the owner reads as kept
    /// while the plant asks as it does at any other time.
    pub(super) fn reclaimed(&self, owner: u8) -> bool {
        let asked = match self.kept {
            Kept::Asked {
                client, owner: at, ..
            }
            | Kept::Closing {
                client, owner: at, ..
            }
            | Kept::Ending {
                client, owner: at, ..
            } if at == owner => Some(client),
            _ => None,
        };
        let released = self.drivers.iter().enumerate().all(|(client, driver)| {
            let engine = driver.client_of(usize::from(owner));
            let (census, _) = engine.admission_state();
            let held = (census.active + census.draining, engine.reserved());
            match asked {
                Some(asking) if asking == client => held == (1, self.asked_boxes),
                _ => held == (0, 0),
            }
        });
        let engine = self.drivers[0].client_of(usize::from(owner));
        let idle = |slot: &crate::net::upload::SourceSlot<'_>| {
            slot.piece().is_none() && !slot.device_held()
        };
        released && engine.live_uploads() == 0 && engine.sources().iter().all(idle)
    }

    /// The leak plant: begins an upload of `key` at client 0's engine of
    /// owner 0, under the driver, cancels it before any frame of it left,
    /// so the engine decides it not started, and never retires it. Whether
    /// the engine took the upload; one it refuses plants nothing.
    pub(super) fn leak(&mut self, key: [u8; 32], now: u64) -> bool {
        let engine = self.drivers[0].client_mut();
        let Ok(id) = engine.put(key, CacheVersion(0), now, WAIT_US) else {
            return false;
        };
        engine.cancel(id);
        true
    }

    /// The kept-slot plant: begins a get of `key` at `client`'s engine of
    /// `owner`, under the driver, and cancels it before any frame of it
    /// left, so the engine holds a decided request, with its receive
    /// reservation, that no entry of the driver's table holds and nothing
    /// retires: what a driver leaves that releases a get's entry and keeps
    /// the engine's slot. Whether the engine took the get; one it refuses
    /// plants nothing.
    pub(super) fn keep(&mut self, client: usize, owner: u8, key: [u8; 32], now: u64) -> bool {
        let engine = self.drivers[client].client_of_mut(usize::from(owner));
        let Ok(id) = engine.get(key, 0, super::BODY_CAP, now, WAIT_US) else {
            return false;
        };
        engine.cancel(id);
        true
    }

    /// The kept-lease plant's first step: begins a get of `key` at
    /// `client`'s engine of `owner`, under the driver, and turns the driver
    /// there, as behind a submit. Whether the engine took the get; the
    /// plant asks once, and a get the engine refuses plants nothing.
    pub(super) fn ask(&mut self, client: usize, owner: u8, key: [u8; 32], now: u64) -> bool {
        if !matches!(self.kept, Kept::Nothing) {
            return false;
        }
        let engine = self.drivers[client].client_of_mut(usize::from(owner));
        let reserved = engine.reserved();
        let Ok(id) = engine.get(key, 0, super::BODY_CAP, now, WAIT_US) else {
            return false;
        };
        self.asked_boxes = engine.reserved() - reserved;
        self.kept = Kept::Asked { client, owner, id };
        self.called(client, now);
        true
    }

    /// The kept-lease plant's next step behind a turn of `client`'s
    /// driver, whose poll moved the engine: takes the first fragment of the
    /// plant's get once the engine holds it and cancels the get, then
    /// retires the get's request once the engine sent its CANCEL, and
    /// keeps the fragment's lease. A get that ended with no fragment, as
    /// one whose object went before it was served or whose owner stayed
    /// silent to its deadline, gives the plant no lease: the plant retires
    /// that request, once the engine sent the CANCEL it owes, and holds
    /// nothing. Whether the plant waits for a further
    /// turn of that driver, which no datagram brings.
    fn pin(&mut self, client: usize) -> bool {
        let kept = std::mem::replace(&mut self.kept, Kept::Nothing);
        let (kept, waits) = match kept {
            Kept::Asked {
                client: asked,
                owner,
                id,
            } if asked == client => {
                let engine = self.drivers[client].client_of_mut(usize::from(owner));
                match engine.take(id) {
                    Some(lease) => {
                        engine.cancel(id);
                        let closing = Kept::Closing {
                            client,
                            owner,
                            id,
                            lease,
                        };
                        (closing, true)
                    }
                    None => {
                        let ended = engine.terminal(id).is_some();
                        if ended {
                            (Kept::Ending { client, owner, id }, true)
                        } else {
                            (Kept::Asked { client, owner, id }, false)
                        }
                    }
                }
            }
            Kept::Ending {
                client: ending,
                owner,
                id,
            } if ending == client => {
                let engine = self.drivers[client].client_of_mut(usize::from(owner));
                if engine.retire(id) {
                    (Kept::Nothing, false)
                } else {
                    (Kept::Ending { client, owner, id }, true)
                }
            }
            Kept::Closing {
                client: closing,
                owner,
                id,
                lease,
            } if closing == client => {
                let engine = self.drivers[client].client_of_mut(usize::from(owner));
                if engine.retire(id) {
                    let held = Kept::Held {
                        client,
                        owner,
                        lease,
                    };
                    (held, false)
                } else {
                    let closing = Kept::Closing {
                        client,
                        owner,
                        id,
                        lease,
                    };
                    (closing, true)
                }
            }
            kept => (kept, false),
        };
        self.kept = kept;
        waits
    }

    /// The datagrams the links have delivered toward `client`, and the
    /// datagrams they have taken from the sends of its driver, whose end of
    /// each link is end 0. The count is the engines' count of the sends
    /// their transport took: a datagram that a link's bound refused is
    /// not in it.
    fn traffic(&self, client: usize) -> (u64, u64) {
        self.nets[client]
            .iter()
            .fold((0, 0), |(delivered, taken), net| {
                let net = net.borrow();
                (delivered + net.report(0).delivered, taken + net.taken(0))
            })
    }

    /// Turns `client`'s driver at `now`, takes each terminal the turn wrote
    /// and keeps the time the driver named for its next turn. A driver
    /// that names its turn's own time has work that no datagram brings, a
    /// frame to send or a request to retire, and its caller turns it again
    /// at once. A second turn of one instant that names that instant again
    /// found what the first left, and no link moves inside an instant, so
    /// its next turn is due at the links' next turn, when a link can have
    /// returned a reference or delivered a reply.
    fn turn(&mut self, client: usize, now: u64) -> u64 {
        let (delivered, taken) = self.traffic(client);
        let again = self.turned[client].replace(now) == Some(now);
        let driver = &mut self.drivers[client];
        let named = driver.turn(now);
        let next = (now / LINK_TURN_US + 1) * LINK_TURN_US;
        self.due[client] = match named {
            Some(due) if due <= now && again => Some(next),
            named => named,
        };
        let decided = &mut self.decided;
        self.pending[client].retain(|&id| {
            let engine = driver.engine_outcome(id);
            let unallocated = driver.named_no_allocation(id);
            match driver.take(id) {
                Taken::Pending => true,
                Taken::Done(terminal) => {
                    decided.push((Handle { client, id }, terminal, engine, unallocated, now));
                    false
                }
                Taken::Gone => unreachable!("only this module takes a terminal of its drivers"),
            }
        });
        // The kept-lease plant's step waits for a turn that no datagram
        // brings: the links' next turn, unless the driver named one sooner.
        if self.pin(client) {
            let due = self.due[client].map_or(next, |due| due.min(next));
            self.due[client] = Some(due);
        }
        let (received, sent) = self.traffic(client);
        (received - delivered) | (sent - taken) << 32
    }
}

impl Logical for Rc<RefCell<Clients<'_>>> {
    fn runnable(&self, now: u64, out: &mut Vec<Candidate>) {
        let clients = self.borrow();
        for client in 0..CLIENTS {
            let inbound = clients.nets[client].iter().any(|net| {
                let net = net.borrow();
                net.receivable(0) > 0 || net.reclaimable(0) > 0
            });
            if inbound || clients.due[client].is_some_and(|due| due <= now) {
                out.push(candidate(CLIENT_POLL, 0, client, 0, 0, 0));
            }
        }
    }

    fn next_due(&self, now: u64) -> Option<u64> {
        let due = self.borrow().due;
        due.into_iter().flatten().filter(|&due| due > now).min()
    }

    fn turn(&mut self, client: usize, now: u64) -> u64 {
        self.borrow_mut().turn(client, now)
    }

    fn release_kept(&mut self) -> Option<Released> {
        let mut clients = self.borrow_mut();
        let kept = std::mem::replace(&mut clients.kept, Kept::Nothing);
        let Kept::Held {
            client,
            owner,
            lease,
        } = kept
        else {
            clients.kept = kept;
            return None;
        };
        let engine = clients.drivers[client].client_of(usize::from(owner));
        let (census, _) = engine.admission_state();
        let (live, reserved) = (census.active + census.draining, engine.reserved());
        drop(lease);
        Some(Released {
            live,
            reserved,
            returned: engine.reserved(),
        })
    }

    fn holds_lease(&self, owner: u8) -> bool {
        matches!(self.borrow().kept, Kept::Held { owner: held, .. } if held == owner)
    }

    fn asking(&self, owner: u8) -> bool {
        match self.borrow().kept {
            Kept::Asked { owner: at, .. }
            | Kept::Closing { owner: at, .. }
            | Kept::Ending { owner: at, .. } => at == owner,
            Kept::Nothing | Kept::Held { .. } => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::net::driver::{KEY_NUMBER_BASE, Request};
    use crate::net::geometry::FRAGMENT_LEN;
    use crate::net::link::LinkLimits;
    use crate::net::owner_tests::{OWNER, PRINCIPALS, key};
    use crate::net::put_tests::{TWO_CELLS, stands_drawn, two_declared_cells};
    use crate::sim::choice::Chooser;

    use super::*;

    /// A get of the key that both drivers route to cell 0, submitted at
    /// `now` with the cluster's wait.
    fn get(now: u64) -> Submit {
        Submit {
            key: key(KEY_NUMBER_BASE),
            request: Request::Get,
            intended_us: now,
            attempted_us: now,
            deadline_us: now + WAIT_US,
            buffer: vec![0; FRAGMENT_LEN as usize].into(),
        }
    }

    /// A handle stays beside the driver that issued it. Both drivers give
    /// their first operation one id, so a driver handed the other's handle
    /// would read it as its own operation: here client 0 is handed client
    /// 1's handle, the cancel, the collection and the two reads refuse it,
    /// and client 0's own get stands uncancelled behind them, as its own
    /// cancel then shows. Clients that passed the handle's id on to
    /// `client`'s driver would cancel client 0's get at the first call.
    #[test]
    fn a_handle_of_another_clients_driver_reaches_no_driver() {
        let draws = Rc::new(RefCell::new(Chooser::record(1, &[])));
        let cells = two_declared_cells(&draws);
        stands_drawn(
            cells,
            (OWNER, &PRINCIPALS),
            TWO_CELLS,
            |mut stands, drivers| {
                let nets = [0, 1].map(|client| -> Vec<_> {
                    (stands.iter())
                        .map(|stand| Rc::clone(&stand.nets[client]))
                        .collect()
                });
                let mut clients = Clients::new(drivers, nets);
                let mut turn = 0;
                while !(clients.active(0, 0) && clients.active(1, 0)) {
                    assert!(turn < 5_000, "both clients hold a session with owner 0");
                    let now = turn * LINK_TURN_US;
                    for stand in &mut stands {
                        stand
                            .nets
                            .iter()
                            .for_each(|net| net.borrow_mut().advance(turn));
                        stand.control.tick(64);
                        stand.owner.poll(now);
                    }
                    clients.turn(0, now);
                    clients.turn(1, now);
                    turn += 1;
                }
                let now = turn * LINK_TURN_US;
                let own = clients
                    .submit(0, get(now), now)
                    .expect("client 0's table takes a get");
                let other = clients
                    .submit(1, get(now), now)
                    .expect("client 1's table takes a get");
                assert_eq!(
                    own.id, other.id,
                    "each driver numbers its first operation alike"
                );
                assert!(!clients.cancel(0, other, now));
                assert!(!clients.decided(0, other) && !clients.retired(0, other));
                assert!(clients.collect(0, other).is_none());
                assert!(
                    clients.cancel(0, own, now),
                    "client 0's get stood uncancelled"
                );
                assert!(
                    clients.cancel(1, other, now),
                    "client 1's get stood uncancelled"
                );
            },
        );
    }

    /// The judgment of reclaimed work reads each client's engine at the
    /// probed owner for its request census, apart from its receive
    /// reservations. The witness is a request that the census alone holds:
    /// an upload begun at client 1's engine of owner 0, under the driver,
    /// and cancelled before any frame of it left. The engine decides it
    /// not started and nothing retires it, so it keeps a slot of the
    /// census and, being no get, no receive reservation; and client 1's
    /// engine takes no part in the reads of uploads and source slots,
    /// which are client 0's. With both sessions standing and no operation
    /// issued, owner 0 reads reclaimed. Behind the plant client 1's engine
    /// holds one request and no reservation, client 0's engine holds no
    /// request, no reservation, no upload and no source slot in use, and
    /// owner 0 reads unreclaimed, which ends a healed probe of it under
    /// the resource rule. A judgment that read the reservations and left
    /// the census out would read owner 0 reclaimed: a get that an engine
    /// keeps holds a reservation as well, so the kept get's case cannot
    /// tell that judgment from this one.
    #[test]
    fn a_request_that_an_engines_census_alone_holds_leaves_its_owner_unreclaimed() {
        let draws = Rc::new(RefCell::new(Chooser::record(1, &[])));
        let cells = two_declared_cells(&draws);
        stands_drawn(
            cells,
            (OWNER, &PRINCIPALS),
            TWO_CELLS,
            |mut stands, drivers| {
                let nets = [0, 1].map(|client| -> Vec<_> {
                    (stands.iter())
                        .map(|stand| Rc::clone(&stand.nets[client]))
                        .collect()
                });
                let mut clients = Clients::new(drivers, nets);
                let mut turn = 0;
                while !(clients.active(0, 0) && clients.active(1, 0)) {
                    assert!(turn < 5_000, "both clients hold a session with owner 0");
                    let now = turn * LINK_TURN_US;
                    for stand in &mut stands {
                        stand
                            .nets
                            .iter()
                            .for_each(|net| net.borrow_mut().advance(turn));
                        stand.control.tick(64);
                        stand.owner.poll(now);
                    }
                    clients.turn(0, now);
                    clients.turn(1, now);
                    turn += 1;
                }
                let now = turn * LINK_TURN_US;
                assert!(
                    clients.reclaimed(0),
                    "the premise: owner 0 holds nothing of finished work ahead of the plant"
                );
                let engine = clients.drivers[1].client_of_mut(0);
                let id = engine
                    .put(key(KEY_NUMBER_BASE), CacheVersion(0), now, WAIT_US)
                    .expect("client 1's engine takes the upload");
                engine.cancel(id);
                let held = |clients: &Clients<'_>, client: usize| {
                    let engine = clients.drivers[client].client_of(0);
                    let (census, _) = engine.admission_state();
                    (census.active + census.draining, engine.reserved())
                };
                assert_eq!(
                    held(&clients, 1),
                    (1, 0),
                    "the premise: client 1's engine holds one request and no receive reservation"
                );
                let uploader = clients.drivers[0].client_of(0);
                let unused = (uploader.sources().iter())
                    .all(|slot| slot.piece().is_none() && !slot.device_held());
                assert!(
                    held(&clients, 0) == (0, 0) && uploader.live_uploads() == 0 && unused,
                    "the premise: client 0's engine holds no request, no reservation, no upload and no source slot in use"
                );
                assert!(
                    !clients.reclaimed(0),
                    "a request that the census alone holds leaves owner 0 unreclaimed"
                );
            },
        );
    }

    /// A client turn counts the datagrams the links took from its driver's
    /// sends and none that a link refused. Client 0's links are bound to no
    /// copied byte, so each refuses the HELLO that its engine offers, as the
    /// links' counts of full refusals toward the owners show, and its turns
    /// report no datagram sent. Client 1's links take its HELLOs: with no
    /// owner polled and no fault drawn they stand queued toward the owners,
    /// and its turns count exactly those. A count read from the links'
    /// carried ordinal, which a refused datagram takes too, reports client
    /// 0's refused HELLOs as sent.
    #[test]
    fn a_turn_counts_the_sends_its_links_took_and_none_they_refused() {
        let draws = Rc::new(RefCell::new(Chooser::record(1, &[])));
        let cells = two_declared_cells(&draws);
        stands_drawn(cells, (OWNER, &PRINCIPALS), TWO_CELLS, |stands, drivers| {
            let nets = [0, 1].map(|client| -> Vec<_> {
                (stands.iter())
                    .map(|stand| Rc::clone(&stand.nets[client]))
                    .collect()
            });
            for net in &nets[0] {
                net.borrow_mut().set_limits(LinkLimits {
                    copy_bytes: 0,
                    tx_slots: usize::MAX,
                });
            }
            let mut clients = Clients::new(drivers, nets);
            let toward_owners = |clients: &Clients<'_>, client: usize| -> (u64, u64) {
                let nets = clients.nets[client].iter().map(|net| net.borrow());
                nets.fold((0, 0), |(full, queued), net| {
                    (full + net.report(1).full, queued + net.pending(1) as u64)
                })
            };
            let mut sent = [0, 0];
            for _ in 0..4 {
                for (client, sent) in sent.iter_mut().enumerate() {
                    *sent += clients.turn(client, 0) >> 32;
                }
            }
            let (refused, queued) = toward_owners(&clients, 0);
            assert!(
                refused > 0 && queued == 0,
                "the premise: client 0's links refused each datagram its engines offered: {refused} refused, {queued} queued"
            );
            assert_eq!(sent[0], 0, "client 0's turns count no send a link refused");
            let (refused, queued) = toward_owners(&clients, 1);
            assert!(
                refused == 0 && queued > 0,
                "the premise: client 1's links took each datagram its engines offered: {refused} refused, {queued} queued"
            );
            assert_eq!(
                sent[1], queued,
                "client 1's turns count each send a link took"
            );
        });
    }
}
