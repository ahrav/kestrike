//! The sweep cuts power at the start of each round of one serving tenure and checks what a same-host restart serves.
//!
//! The tenure runs the composed host over the warm fixture volume: `recover`, `bring_up`, `serve` and the capture
//! duties. The seed determines the tenure's FILL publications and INVALIDATEs. The tenure's capture pass writes
//! checkpoint units and publishes the checkpoint's name to the store, and the tenure's suffix log writes delta
//! blocks. At the start of round `r` the writes that the owner submitted in the previous turn wait on the simulated
//! device. The cut lands each waiting qualified write whole or keeps the old bytes of the write's range, as the
//! cut's seed decides, and drops every command. The sweep copies the media bytes and the store's records at that
//! instant and runs the restart over the copies.
//!
//! The oracle is the tenure's ledger of acknowledged mutations, in acknowledgment order:
//!
//! - PREFIX: the restart serves exactly the objects that stand after some prefix of the ledger.
//! - DURABLE: that prefix is at least as long as the ledger was when the suffix log last read idle.
//! - BYTES: each served object holds exactly the bytes that the object's FILL wrote.
//! - OPENS: the restart reaches `Live`, or the fallback drops the checkpoint and the next restart reaches `Live`.
//!
//! The limit cases restart the owner over each cut, and over the tenure's clean stop, under a storage that differs
//! from the tenure's storage in one limit. [`LIMITS`] and [`WIDE_LIMITS`] name each such storage with the ends its
//! restarts reach: the load takes the saved state, the load refuses with the cause `Limit` and the next restart
//! opens cold behind the fallback's drop, three restarts in a row end short of `Live`, or the load opens warm and
//! the GET of each installed object ends in an error.

use std::collections::{BTreeMap, VecDeque};

use super::*;
use crate::failover::evidence::Registrant;
use crate::host::fallback::{Fallback, fall_back};
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{
    TRUSTED, staged_fresh, staged_over_on, staged_reading_on, staged_restart_as, staged_single,
};
use crate::storage::device::Operation;
use crate::storage::device::sim::Captured;
use crate::storage::gate_fixture::Control;
use crate::storage::{IO_UNIT, SECTOR};

#[path = "duties_fresh_cut_tests.rs"]
mod fresh_cut_tests;
#[path = "duties_full_volume_tests.rs"]
mod full_volume_tests;
#[path = "duties_single_reach_tests.rs"]
mod single_reach_tests;

#[path = "duties_generation_tests.rs"]
mod generation_tests;
#[path = "duties_handoff_cut_tests.rs"]
mod handoff_cut_tests;
#[path = "duties_roll_cut_tests.rs"]
mod roll_cut_tests;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mutation {
    Fill(u8, Vec<u8>),
    Invalidate(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Got {
    Bytes(Vec<u8>),
    Missing,
    Other(String),
}

/// The state a tenure left at its cut, or at its clean stop when it ran uncut.
struct Left {
    store: Shared,
    media: Media,
    /// The acknowledged mutations before the cut, in order.
    acked: Vec<Mutation>,
    /// The FILL awaiting publication at the cut.
    pending: Option<(u8, Vec<u8>)>,
    /// The ledger's length at the last turn that found the suffix log idle under a store record that holds the
    /// tenure's suffix.
    durable: usize,
    /// The ledger's length at the last idle turn whose store record certified the log's durable end.
    certified: usize,
    /// The first device unit and the unit count of each write waiting at the cut, in acceptance order.
    waiting: Vec<(u64, u64)>,
    /// The device units the cut changed.
    landed: Vec<u64>,
    /// The media bytes of the waiting writes' ranges after the cut.
    image: Vec<u8>,
    /// The cut's round, or the last round of an uncut tenure.
    rounds: u64,
    /// The first round of the serving loop.
    first: u64,
    /// The checkpoint publications the duties counted before the cut.
    publications: u64,
    record: ShardRecord,
    /// The keys whose covered INVALIDATE the tenure issued, in order.
    covers: Vec<u8>,
    /// The length of `covers` at the last turn that found no INVALIDATE held toward its acknowledgment.
    covers_acked: usize,
    /// The reservation table's registrants and reservation type.
    table: (Vec<Registrant>, u8),
    /// The FILL publishes and INVALIDATEs the suffix log refused `History`.
    refused: u64,
    /// Whether the tenure ended at a cut; a tenure that stopped before its cut's round ended at its clean stop.
    cut: bool,
    /// The exit of a tenure that ended before its cut's round.
    ended: String,
    /// The serving turn of the tenure's first acknowledged mutation.
    first_ack: Option<u64>,
    /// The start of the tenure's suffix in the store's record and the log's durable end, once the record holds
    /// the suffix.
    own: Option<(u64, u64)>,
    /// `live` holds the tenure owner's answer to a GET of each key, read from the round `Press::probe` sets.
    live: Option<BTreeMap<u8, Got>>,
    /// The capture starts the tenure's duties refused, and whether a checkpoint slot stood free, both at the last
    /// serving turn.
    stuck: (u64, bool),
    /// `pressed` counts, for a tenure under a [`Press`]: `[0]` INVALIDATEs that removed nothing, `[1]` FILLs whose
    /// reservation was refused, `[2]` FILLs of a key the ledger held, and at the last serving turn `[3]` resident
    /// slots, `[4]` retired slots and `[5]` free units.
    pressed: [u64; 6],
    /// The first rounds at which a tenure under [`ROLL`] read its roll due, its owner draining and its authority
    /// withdrawn.
    rolled: [Option<u64>; 3],
    /// The store writes the tenure's duties had issued when the roll first read due, and at the tenure's end.
    stores: (Option<u64>, u64),
    /// The number, counted from zero, of the duties' first store write that names another owner, once issued.
    transfer: Option<u64>,
    /// The device writes the tenure had submitted at the end of the turn that issued that store write, and at the
    /// tenure's end.
    emitted: Option<(usize, usize)>,
    pool: Pooled,
}

/// The pool's slot ledger over a tenure's serving rounds, read at the start and at the end of each turn of the
/// tenure's duties.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Pooled {
    /// The most retired slots at one reading, and the retired slots at the last reading.
    retired: (u64, u64),
    /// The fewest free slots at one reading.
    free: Option<u64>,
    /// The falls of the retired count, summed.
    returned: u64,
    /// The rounds the returned slots stood retired, summed, and the longest.
    waited: (u64, u64),
    /// The round at which each slot still retired was first read retired, oldest first.
    since: VecDeque<u64>,
    /// The FILL publications refused `History`, and the sum of their payload lengths.
    refused: (u64, u64),
    /// The refused reservations, by the refusal's name.
    reserves: BTreeMap<String, u64>,
    /// The first round at which a FILL publication was refused `History`, and the last round read.
    span: (Option<u64>, u64),
    /// The mutations acknowledged behind the end of the tenure's [`OUTAGE`].
    resumed: u64,
}

impl Pooled {
    /// Takes the ledger's `retired` and `free` slot counts read at round `turn`. A fall of the retired count is
    /// counted against the slots read retired earliest.
    fn read(&mut self, turn: u64, retired: u64, free: u64) {
        let standing = self.since.len() as u64;
        for _ in retired..standing {
            if let Some(since) = self.since.pop_front() {
                let waited = turn - since;
                self.returned += 1;
                self.waited = (self.waited.0 + waited, self.waited.1.max(waited));
            }
        }
        for _ in standing..retired {
            self.since.push_back(turn);
        }
        self.retired = (self.retired.0.max(retired), retired);
        self.free = Some(self.free.map_or(free, |least| least.min(free)));
        self.span.1 = turn;
    }
}

/// `Press` sets the keys, the length and the flush interval of a tenure whose storage evicts.
#[derive(Clone, Copy, Debug)]
struct Press {
    /// The keys in play are `1..=keys`.
    keys: u8,
    /// `span` limits the number of acknowledged mutations in a tenure.
    span: usize,
    replace: bool,
    /// Starting in serving round `probe`, the tenure owner answers a GET for every key.
    probe: Option<u64>,
    /// `flush_ns` replaces the suffix log's flush interval.
    flush_ns: Option<u64>,
}

thread_local! {
    /// While set to `(lost, refusals)`, a tenure's store loses its first `lost` Publishes, each with an unknown
    /// reply and no commit, and the tenure stops mutating once its suffix log refused `refusals` FILL publications
    /// and INVALIDATEs.
    static STANDSTILL: Cell<Option<(u32, u64)>> = const { Cell::new(None) };
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
    /// While set, the full-volume sweeps run over a device one host reaches, of `Attached` reach where the value is
    /// true and of `Instance` reach otherwise.
    static SINGLE: Cell<Option<bool>> = const { Cell::new(None) };
    /// While set to `(refusals, ceiling)`, a tenure's duties roll at its bound under a capture policy whose time
    /// ceiling is `ceiling` nanoseconds, the tenure mutates until it exits, and it stops mutating once its suffix
    /// log refused `refusals` FILL publications and INVALIDATEs.
    static ROLL: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    /// While set to `(nth, commits)`, the tenure's process ends at the duties' `nth` store write, counted from
    /// zero: behind the write's commit where `commits` holds, and with the write unsent otherwise.
    static HALT: Cell<Option<(u64, bool)>> = const { Cell::new(None) };
    /// While set, a rolling tenure whose roll reads due withdraws and exits in the turn of its next acknowledged
    /// mutation, before that mutation's block seals and with no certify.
    static ABRUPT: Cell<bool> = const { Cell::new(false) };
    /// While set to `refusals`, a tenure under a [`Press`] mutates past its suffix log's bound until the log refused
    /// `refusals` FILL publications and INVALIDATEs.
    static LONG: Cell<Option<u64>> = const { Cell::new(None) };
    /// While set to `(from, rounds)`, each store request of a tenure's duties goes unanswered from the tenure's
    /// serving round `from` for `rounds` rounds: a read returns no value, and a write is unknown and does not apply.
    static OUTAGE: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
    /// The first serving round of the tenure that runs and its current round.
    static ROUNDS: Cell<(u64, u64)> = const { Cell::new((u64::MAX, 0)) };
    /// While set, each FILL of a tenure publishes with this live deadline, in ticks of the storage's clock.
    static EXPIRES: Cell<Option<u64>> = const { Cell::new(None) };
    /// The refused reservations of the tenure that runs, by the refusal's name.
    static RESERVES: RefCell<BTreeMap<String, u64>> = const { RefCell::new(BTreeMap::new()) };
    /// The FILL publications refused `Superseded` since the map was last taken, by object.
    static SUPERSEDED: RefCell<BTreeMap<u8, u64>> = const { RefCell::new(BTreeMap::new()) };
    /// While set, a tenure's duties take authenticated requests, the tenure delivers the one request the value
    /// names and mutates on through the request's drain.
    static HANDOFF: Cell<Option<Handoff>> = const { Cell::new(None) };
    /// While set, the write [`HALT`] names is parked in the store with its reply lost, and the process ends there:
    /// the write applies, under its version condition, when the store's parked writes are released.
    static PARK: Cell<bool> = const { Cell::new(false) };
}

/// The planned request a tenure under [`HANDOFF`] receives.
#[derive(Clone, Copy, Debug)]
struct Handoff {
    /// The acknowledged mutations after which the request is delivered; at zero it arrives in the tenure's first
    /// serving turn, whatever its open has reached.
    at: usize,
    /// The serving rounds after which the request is delivered whatever the tenure acknowledged.
    by: u64,
    /// Whether the request asks for a same-host restart; otherwise it asks for a transfer to the standby the
    /// tenure's record names.
    restart: bool,
    /// The mutations past the delivery after which a tenure that has not exited stops mutating.
    span: usize,
    /// Whether a transfer request names C where the tenure's record names no standby.
    foreign: bool,
}

/// Runs `body` with [`HANDOFF`] set to `handoff`.
fn handing<R>(handoff: Handoff, body: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            HANDOFF.set(None);
        }
    }
    let _reset = Reset;
    HANDOFF.set(Some(handoff));
    body()
}

/// Runs `body` with [`PARK`] set.
fn parking<R>(body: impl FnOnce() -> R) -> R {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            PARK.set(false);
        }
    }
    let _reset = Reset;
    PARK.set(true);
    body()
}

/// Runs `body` with [`HALT`] set to `halt`.
fn halting<R>(halt: (u64, bool), body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            HALT.set(None);
        }
    }
    let _cleared = Cleared;
    HALT.set(Some(halt));
    body()
}

/// Runs `body` with [`ROLL`] set to `roll`.
fn rolling<R>(roll: (u64, u64), body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            ROLL.set(None);
        }
    }
    let _cleared = Cleared;
    ROLL.set(Some(roll));
    body()
}

fn pressed<R>(press: Press, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PRESS.set(None);
        }
    }
    let _cleared = Cleared;
    PRESS.set(Some(press));
    body()
}

/// Runs `body` with [`EXPIRES`] set to `ticks`.
fn expiring<R>(ticks: u64, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            EXPIRES.set(None);
        }
    }
    let _cleared = Cleared;
    EXPIRES.set(Some(ticks));
    body()
}

/// Runs `body` with [`OUTAGE`] set to `outage`.
fn unanswered<R>(outage: (u64, u64), body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            OUTAGE.set(None);
        }
    }
    let _cleared = Cleared;
    OUTAGE.set(Some(outage));
    body()
}

/// Whether the store of the tenure that runs is inside its [`OUTAGE`].
fn out() -> bool {
    let (first, now) = ROUNDS.get();
    OUTAGE.get().is_some_and(|(from, rounds)| {
        now >= first.saturating_add(from) && now - first - from < rounds
    })
}

/// Runs `body` with [`LONG`] set to `refusals`.
fn long<R>(refusals: u64, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            LONG.set(None);
        }
    }
    let _cleared = Cleared;
    LONG.set(Some(refusals));
    body()
}

/// A defect a control plants behind a cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Planted {
    /// The judging restart replays the suffix under this planted defect of the replay.
    Replay(crate::storage::warm_sim::ReplayPlant),
    /// The cut's copy of the media loses the last durable block of the tenure's suffix.
    DurableBlock,
    /// The cut's copy of the media holds flipped bytes in the first sector of every payload unit.
    Payload,
    /// The cut's copy of the store holds each coverage page at the page's first version.
    Pages,
    /// A parked store write applies at the record's stored version, whatever version it expected.
    Unconditional,
}

thread_local! {
    static PLANTED: Cell<Option<Planted>> = const { Cell::new(None) };
}

/// A function that builds a storage.
type Make = fn() -> Storage<TestPlatform>;

thread_local! {
    /// The storage an owner's tenure runs under in place of the tenure's own.
    static MADE: Cell<Option<Make>> = const { Cell::new(None) };
}

/// Runs `body` with each owner's tenure under the storage `make` builds.
fn made<R>(make: Make, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            MADE.set(None);
        }
    }
    let _cleared = Cleared;
    MADE.set(Some(make));
    body()
}

/// Runs `body` with `planted` set and clears the plant when `body` returns or unwinds.
fn planted<R>(planted: Planted, body: impl FnOnce() -> R) -> R {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PLANTED.set(None);
        }
    }
    let _cleared = Cleared;
    PLANTED.set(Some(planted));
    body()
}

/// Applies the planted media damage to the copies `left` holds.
fn damage(left: &Left) {
    let mut media = left.media.borrow_mut();
    match PLANTED.get() {
        Some(Planted::DurableBlock) => {
            if let Some((start, durable)) = left.own
                && durable > start
            {
                let unit = crate::storage::warm_sim::block_unit(durable - 1) as usize;
                media[unit * IO_UNIT..(unit + 1) * IO_UNIT].fill(0);
            }
        }
        Some(Planted::Payload) => {
            let first = layout().units as usize;
            for unit in first..media.len() / IO_UNIT {
                for byte in &mut media[unit * IO_UNIT..unit * IO_UNIT + SECTOR] {
                    *byte ^= 0x5a;
                }
            }
        }
        Some(Planted::Pages) => {
            use crate::storage::store::Store;
            use crate::storage::store::sim::SimStore;
            let held = left.store.0.borrow().clone();
            let mut rebuilt = SimStore::new();
            rebuilt.namespace = held.namespace;
            for key in held.keys() {
                let versions = held.versions(key);
                let item = match key {
                    Key::Page(..) => versions.first(),
                    _ => versions.last(),
                };
                let value = item
                    .expect("a key of the store holds a version")
                    .value
                    .clone();
                let _ = rebuilt.write(key, &crate::storage::store::Write::Create(value));
            }
            *left.store.0.borrow_mut() = rebuilt;
        }
        Some(Planted::Replay(_) | Planted::Unconditional) | None => {}
    }
}

/// Runs a judging restart under the planted replay defect, if one is set.
fn replaying<R>(restart: impl FnOnce() -> R) -> R {
    use crate::storage::warm_sim::REPLAY_PLANT;
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            REPLAY_PLANT.with(|cell| cell.set(None));
        }
    }
    let _cleared = Cleared;
    if let Some(Planted::Replay(plant)) = PLANTED.get() {
        REPLAY_PLANT.with(|cell| cell.set(Some(plant)));
    }
    restart()
}

/// How a tenure acquires its volume.
#[derive(Clone, Debug)]
enum Start {
    /// A same-host restart of the restart fixtures' owner, which holds the reservation.
    Owner,
    /// A fresh first acquisition, which formats blank media.
    Fresh,
    /// A same-host restart over the reservation table an earlier tenure of the volume left.
    Table(Vec<Registrant>, u8),
    /// A tenure over a device one host reaches: the single-reach fresh sequence while the shard record stands at
    /// `E = 0`, and the single-reach restart above it.
    Single,
    /// A restart of the restart fixtures' owner, or of the named standby where the flag is set, over the
    /// reservation table an earlier tenure of the volume left.
    Host(bool, Vec<Registrant>, u8),
}

fn table_of(registry: &Control) -> (Vec<Registrant>, u8) {
    let registry = registry.borrow();
    (registry.entries.clone(), registry.rtype)
}

fn registry_of(start: &Start) -> Control {
    match start {
        Start::Owner | Start::Fresh | Start::Single => crate::host::recover_tests::own_holds(),
        Start::Table(entries, rtype) | Start::Host(_, entries, rtype) => {
            let registry = crate::storage::gate_fixture::registry();
            registry.borrow_mut().entries = entries.clone();
            registry.borrow_mut().rtype = *rtype;
            registry
        }
    }
}

fn plain_storage() -> Storage<TestPlatform> {
    crate::storage::warm_sim::storage(1)
}

/// The shape of a tenure's mutations.
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// The body bytes of each FILL.
    body: usize,
    /// Whether each INVALIDATE holds a coverage entry and waits for its page write, as a client's INVALIDATE does.
    cover: bool,
    /// Whether the named standby takes the volume over behind each cut; otherwise the owner's host restarts.
    takeover: bool,
    /// Whether the displaced owner's host restarts behind the standby's takeover, and the standby restarts behind
    /// the owner's return.
    returned: bool,
    /// The seed of the store's fault schedule: about one serving turn in six arms the store's next request with an
    /// unknown reply, a refusal or a held write. `None` leaves every request to pass.
    faults: Option<u64>,
}

impl Shape {
    /// Whether the tenure and its restarts run over the storage whose body cap admits a body of several units.
    fn wide(self) -> bool {
        self.body > 200
    }
}

const PLAIN: Shape = Shape {
    body: 40,
    cover: false,
    takeover: false,
    returned: false,
    faults: None,
};

fn sized(n: u8, fill: u64, body: usize) -> Vec<u8> {
    let mut bytes = vec![0xa5; body];
    bytes[1..9].copy_from_slice(&fill.to_le_bytes());
    for (at, byte) in bytes.iter_mut().enumerate().skip(9) {
        *byte = (at as u8) ^ n ^ (fill as u8);
    }
    [&object_key(n)[..4], &bytes[..]].concat()
}

fn fill_sized<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (n, payload): (u8, &[u8]),
) -> Option<Result<(), FillPublishError>> {
    if filling.is_none() {
        let reserved = reserve_named(storage, &object_key(n), 4, payload.len() - 4);
        let fill = match reserved {
            Ok(fill) => fill,
            Err(refusal) => {
                RESERVES.with_borrow_mut(|refused| *refused.entry(refusal).or_default() += 1);
                return None;
            }
        };
        *filling = Some((fill, 0));
    }
    let (fill, taken) = filling.as_mut()?;
    if !owner.fill_progress(fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if *taken < payload.len() {
            match owner.receive_fill(fill, &payload[*taken..], &mut budget) {
                Ok(more) => *taken += more,
                Err(crate::storage::ReceiveError::Revoked) => {
                    let (fill, _) = filling.take()?;
                    fill.abort();
                    return Some(Err(FillPublishError::Superseded));
                }
                Err(_) => {}
            }
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    let expires = EXPIRES.get().unwrap_or(u64::MAX);
    Some(owner.publish_fill(fill, expires, 2, &mut budget).map(drop))
}

fn state_after(start: &Held, acked: &[Mutation], prefix: usize) -> Held {
    let mut held = start.clone();
    for mutation in &acked[..prefix] {
        match mutation {
            Mutation::Fill(n, payload) => {
                held.insert(*n, payload.clone());
            }
            Mutation::Invalidate(n) => {
                held.remove(n);
            }
        }
    }
    held
}

fn copied_store(store: &Shared) -> Shared {
    Shared(Rc::new(RefCell::new(store.0.borrow().clone())))
}

/// The shard record of the store's newest committed version. The read takes none of the store's scheduled arms.
fn stored_record(store: &Shared) -> ShardRecord {
    use crate::failover::records::Record;
    let store = store.0.borrow();
    let item = (store.current(&Key::Shard(shard()))).expect("the store holds the shard record");
    ShardRecord::decode(&item.value).expect("the shard record decodes")
}

/// The duties' store handle: it arms about one request in six of the wrapped store, as the fault schedule
/// draws, and passes every request with no schedule. A write takes an unknown reply, with or without its commit, a
/// refusal or a held write; a read takes a refusal.
struct Faulty {
    inner: Shared,
    arms: Option<Choices>,
    /// The Publishes still to lose: each write that names another checkpoint than the store's shard record takes an
    /// unknown reply and commits nothing while the count is above zero.
    lost_publishes: u32,
    /// The writes the handle issued.
    writes: Rc<Cell<u64>>,
    /// The process ends at the write whose number, counted from zero, [`HALT`] names: `halted` takes the store's
    /// records and the media bytes of that instant, behind the write's commit where `HALT` says so and ahead of
    /// the write otherwise.
    halted: Rc<RefCell<Option<(Shared, Media)>>>,
    media: Media,
    /// The number of the first write that names another owner than the stored shard record.
    transfer: Rc<Cell<Option<u64>>>,
}

impl Faulty {
    /// Whether `write` on `key` is a shard-record write that names another owner than the stored record.
    fn transfers(&self, key: &Key, write: &crate::storage::store::Write) -> bool {
        use crate::failover::records::Record;
        let (crate::storage::store::Write::Exact { value, .. }, Key::Shard(_)) = (write, key)
        else {
            return false;
        };
        let stored = self
            .inner
            .0
            .borrow()
            .current(key)
            .map(|item| item.value.clone());
        let owner = |bytes: &[u8]| ShardRecord::decode(bytes).ok().map(|record| record.owner);
        match (owner(value), stored.and_then(|bytes| owner(&bytes))) {
            (Some(next), Some(before)) => next != before,
            _ => false,
        }
    }

    /// Whether `write` on `key` is a shard-record write that names another checkpoint than the stored record.
    fn publishes(&self, key: &Key, write: &crate::storage::store::Write) -> bool {
        let crate::storage::store::Write::Exact { value, .. } = write else {
            return false;
        };
        let Key::Shard(_) = key else {
            return false;
        };
        use crate::failover::records::Record;
        let named = ShardRecord::decode(value)
            .ok()
            .map(|record| record.checkpoint);
        let stored = self
            .inner
            .0
            .borrow()
            .current(key)
            .map(|item| item.value.clone());
        let before = stored
            .and_then(|bytes| ShardRecord::decode(&bytes).ok())
            .map(|record| record.checkpoint);
        matches!((named, before), (Some(Some(next)), Some(prior)) if Some(next) != prior)
    }
}

impl crate::storage::store::Store for Faulty {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        if let Some(arms) = self.arms.as_mut()
            && arms.next(6) == 0
        {
            self.inner
                .schedule([Arm::Unavailable, Arm::Unsent][arms.next(2) as usize]);
        }
        if out() {
            self.inner.schedule(Arm::Unavailable);
        }
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        if let Some(arms) = self.arms.as_mut()
            && arms.next(6) == 0
        {
            let arm = [
                Arm::Timeout { commit: true },
                Arm::Timeout { commit: false },
                Arm::Failure { commit: true },
                Arm::Failure { commit: false },
                Arm::Unavailable,
                Arm::Unsent,
                Arm::Delay,
                Arm::Hold,
                Arm::Duplicate,
            ][arms.next(9) as usize];
            self.inner.schedule(arm);
        }
        if out() {
            self.inner.schedule(Arm::Unavailable);
        }
        if self.lost_publishes > 0 && self.publishes(key, write) {
            self.lost_publishes -= 1;
            self.inner.schedule(Arm::Timeout { commit: false });
        }
        let nth = self.writes.get();
        self.writes.set(nth + 1);
        if self.transfer.get().is_none() && self.transfers(key, write) {
            self.transfer.set(Some(nth));
        }
        let halt = HALT
            .get()
            .filter(|(at, _)| *at == nth && self.halted.borrow().is_none());
        let outcome = match halt {
            Some(_) if PARK.get() => {
                self.inner.schedule(Arm::Hold);
                self.inner.write(key, write)
            }
            Some((_, false)) => crate::storage::store::Outcome::Unknown,
            Some((_, true)) | None => self.inner.write(key, write),
        };
        if halt.is_some() {
            let taken = (copied_store(&self.inner), copied_media(&self.media));
            *self.halted.borrow_mut() = Some(taken);
        }
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

fn image_of(media: &Media, ranges: &[(u64, u64)]) -> Vec<u8> {
    let media = media.borrow();
    (ranges.iter())
        .flat_map(|&(unit, count)| {
            let start = unit as usize * IO_UNIT;
            media[start..start + count as usize * IO_UNIT]
                .iter()
                .copied()
        })
        .collect()
}

fn copied_media(media: &Media) -> Media {
    Rc::new(RefCell::new(media.borrow().clone()))
}

fn region_of(unit: u64) -> String {
    use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT, ROOT_UNITS};
    let layout = layout();
    let (slots, slot_units) = (u64::from(layout.slots), u64::from(layout.slot_units));
    let slots_end = FIRST_SLOT_UNIT + slots * slot_units;
    let prefix = layout.units;
    if unit < ROOT_UNITS {
        format!("root:{unit}")
    } else if unit == ACTIVATION_UNIT {
        "activation".to_owned()
    } else if unit < slots_end {
        let at = unit - FIRST_SLOT_UNIT;
        format!("slot{}.unit{}", at / slot_units, at % slot_units)
    } else if unit < prefix {
        format!("delta:{}", unit - slots_end)
    } else {
        format!("payload:{}", unit - prefix)
    }
}

/// Runs one tenure over `volume`. With `cut` set to a round offset and a seed, the tenure's device loses power at the
/// start of the serving loop's round of that offset, and the returned copies hold the media and the store as the
/// cut left them. A tenure that stops before that round returns the state of its clean stop.
fn tenure(
    volume: (Shared, Media),
    start: &Held,
    choices: &mut Choices,
    fills: &mut u64,
    shape: Shape,
    acquire: &Start,
    cut: Option<(u64, u64)>,
) -> Result<Left, String> {
    let identity = match acquire {
        Start::Host(true, ..) => crate::host::recover_tests::Identity::standby(),
        _ => crate::host::recover_tests::Identity::owner(),
    };
    let registry = registry_of(acquire);
    let left = Rc::new(RefCell::new(None::<Left>));
    let taken = Rc::clone(&left);
    let ran = crate::sim::unwind::caught(|| {
        let served = |mut stage: Stage<'_>| {
            let standstill = STANDSTILL.get();
            let faulty = Faulty {
                inner: stage.store.clone(),
                arms: shape.faults.map(Choices::of),
                lost_publishes: standstill.map_or(0, |(lost, _)| lost),
                writes: Rc::new(Cell::new(0)),
                halted: Rc::new(RefCell::new(None)),
                media: stage.media.clone(),
                transfer: Rc::new(Cell::new(None)),
            };
            let (writes, halted) = (Rc::clone(&faulty.writes), Rc::clone(&faulty.halted));
            let transfer = Rc::clone(&faulty.transfer);
            let stores_due = Cell::new(None::<u64>);
            let stuck = Cell::new((0u64, true));
            let mut bounds = wide();
            if let Some(flush_ns) = PRESS.get().and_then(|press| press.flush_ns) {
                bounds.limits.flush_ns = flush_ns;
            }
            let roll = ROLL.get();
            let policy = Some(policy_every(roll.map_or(1_000_000, |(_, ceiling)| ceiling)));
            let mut duties = step_duties_bounded(&stage, faulty, policy, (STEP_US, bounds));
            if let Some(volume) = crate::host::recover_reach_tests::succeeding() {
                duties.records.holder.volume = volume;
            }
            let handoff = HANDOFF.get();
            if roll.is_some() || handoff.is_some() {
                duties = duties.rolling(super::super::roll_tests::deadline());
            }
            if handoff.is_some() {
                duties = duties.requesting(
                    super::super::transfer_tests::key(),
                    super::super::roll_tests::deadline(),
                );
            }
            let leaves = roll.is_some() || handoff.is_some();
            let mut delivered = None::<usize>;
            let phases = Cell::new([None::<u64>; 3]);
            if matches!(acquire, Start::Owner | Start::Host(..)) {
                duties.records = crate::host::duties::tests::records_for(identity.host);
            }
            let published = |duties: &Duties<'_, Faulty, MemLog, TestPlatform>| {
                duties
                    .capture
                    .as_ref()
                    .map_or(0, |capture| capture.published)
            };
            let table = stage.registry.clone();
            let storage = stage.storage;
            let (store, media) = (stage.store.clone(), stage.media.clone());
            let press = PRESS.get();
            let keys: Vec<u8> = press.map_or(KEYS, |press| 1..=press.keys).collect();
            let mut replacing = false;
            let counted = Cell::new([0u64; 6]);
            let (probing, probed) = (Cell::new(false), Cell::new(false));
            let live = RefCell::new(BTreeMap::<u8, Got>::new());
            let mut asked: Option<(u8, RequestId, Vec<u8>)> = None;
            let mut held = start.clone();
            let failure = RefCell::new(None::<String>);
            let (mut mutations, mut published_at) = (0, None);
            let mut filling: Filling<'_> = None;
            let mut target = None::<(u8, Vec<u8>)>;
            let (ended, dead) = (Cell::new(false), Cell::new(false));
            let acked = RefCell::new(Vec::<Mutation>::new());
            let pending = RefCell::new(None::<(u8, Vec<u8>)>);
            let floors = Cell::new((0, 0));
            let publications = Cell::new(0);
            let covers = RefCell::new(Vec::<u8>::new());
            let last = RefCell::new(String::new());
            let histories = Cell::new(0);
            let own = Cell::new(None::<(u64, u64)>);
            let first_ack = Cell::new(None::<u64>);
            let covers_acked = Cell::new(0);
            let adopted = RefCell::new(Vec::<[u8; 32]>::new());
            let span = Cell::new((u64::MAX, 0));
            ROUNDS.set(span.get());
            let disturbed = shape.faults.is_some() || OUTAGE.get().is_some();
            let mut turns = 0;
            RESERVES.with_borrow_mut(BTreeMap::clear);
            let pool = RefCell::new(Pooled::default());
            let read_pool = |turn: u64| {
                if let Some(ledger) = storage.pool_report().and_then(|report| report.ledger) {
                    let (retired, free) = (ledger.slots.retired as u64, ledger.slots.free as u64);
                    pool.borrow_mut().read(turn, retired, free);
                }
            };
            let pooled = || Pooled {
                reserves: RESERVES.with_borrow(BTreeMap::clone),
                ..pool.borrow().clone()
            };
            let control = stage.rounds.control.clone();
            let submitted = || control.accepted(Operation::Write);
            let emitted = Cell::new(None::<usize>);
            let emitted_of = || emitted.get().map(|at| (at, submitted()));
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    span.set((span.get().0.min(turn), turn));
                    ROUNDS.set(span.get());
                    if let Some(offset) = press.and_then(|press| press.probe)
                        && turn >= span.get().0 + offset
                    {
                        probing.set(true);
                    }
                    if probing.get() && !probed.get() {
                        let active = rounds.client.borrow().state() == SessionState::Active;
                        let answered = live.borrow().len();
                        if active && asked.is_none() && answered < keys.len() {
                            let n = keys[answered];
                            asked = Some((n, rounds.get(n), Vec::new()));
                        }
                        if let Some((n, id, bytes)) = asked.as_mut()
                            && let Some(outcome) = rounds.fetched(*id, bytes)
                        {
                            let got = match outcome {
                                Fetched::Complete => Got::Bytes(std::mem::take(bytes)),
                                Fetched::Missing => Got::Missing,
                                other => Got::Other(format!("{other:?}")),
                            };
                            live.borrow_mut().insert(*n, got);
                            asked = None;
                        }
                        probed.set(live.borrow().len() == keys.len());
                    }
                    if let Some((offset, seed)) = cut
                        && turn == span.get().0 + offset
                        && !dead.get()
                    {
                        let waiting = waiting_on(&rounds.control);
                        let landed = rounds.control.cut(seed);
                        let mut units: Vec<u64> = (landed.sectors.iter())
                            .map(|sector| sector / IO_UNIT as u64)
                            .collect();
                        units.dedup();
                        let (durable, certified) = floors.get();
                        let image = image_of(&media, &waiting);
                        let kept = copied_store(&store);
                        kept.0.borrow_mut().unschedule();
                        if seed & 1 == 1 {
                            kept.release();
                        }
                        *taken.borrow_mut() = Some(Left {
                            store: kept,
                            media: copied_media(&media),
                            image,
                            acked: acked.borrow().clone(),
                            pending: pending.borrow().clone(),
                            durable,
                            certified,
                            waiting,
                            landed: units,
                            rounds: turn,
                            first: span.get().0,
                            publications: publications.get(),
                            record: stored_record(&store),
                            covers: covers.borrow().clone(),
                            covers_acked: covers_acked.get(),
                            table: table_of(&table),
                            refused: histories.get(),
                            cut: true,
                            ended: String::new(),
                            first_ack: first_ack.get(),
                            own: own.get(),
                            live: None,
                            pressed: counted.get(),
                            stuck: stuck.get(),
                            rolled: phases.get(),
                            stores: (stores_due.get(), writes.get()),
                            transfer: transfer.get(),
                            emitted: emitted_of(),
                            pool: pooled(),
                        });
                        dead.set(true);
                    }
                    if dead.get() || ended.get() || probed.get() || failure.borrow().is_some() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    if dead.get() {
                        return None;
                    }
                    let exit = duties.turn(owner, now);
                    turns += 1;
                    read_pool(span.get().1);
                    if let Some((kept, image)) = halted.borrow_mut().take() {
                        kept.0.borrow_mut().unschedule();
                        let (durable, certified) = floors.get();
                        *taken.borrow_mut() = Some(Left {
                            record: stored_record(&kept),
                            store: kept,
                            media: image,
                            image: Vec::new(),
                            acked: acked.borrow().clone(),
                            pending: pending.borrow().clone(),
                            durable,
                            certified,
                            waiting: Vec::new(),
                            landed: Vec::new(),
                            rounds: span.get().1,
                            first: span.get().0,
                            publications: publications.get(),
                            covers: covers.borrow().clone(),
                            covers_acked: covers_acked.get(),
                            table: table_of(&table),
                            refused: histories.get(),
                            cut: true,
                            ended: String::new(),
                            first_ack: first_ack.get(),
                            own: own.get(),
                            live: None,
                            pressed: counted.get(),
                            stuck: stuck.get(),
                            rolled: phases.get(),
                            stores: (stores_due.get(), writes.get()),
                            transfer: transfer.get(),
                            emitted: emitted_of(),
                            pool: pooled(),
                        });
                        dead.set(true);
                        return None;
                    }
                    if transfer.get().is_some() && emitted.get().is_none() {
                        emitted.set(Some(submitted()));
                    }
                    if leaves {
                        let due = match handoff {
                            Some(_) => delivered.is_some(),
                            None => duties.roll_due(),
                        };
                        if stores_due.get().is_none() && due {
                            stores_due.set(Some(writes.get()));
                        }
                        let round = span.get().1;
                        let mut seen = phases.get();
                        let reads = [
                            due,
                            owner.draining().is_some(),
                            owner.authority_report().state != State::Serving,
                        ];
                        for (first, read) in seen.iter_mut().zip(reads) {
                            if first.is_none() && read {
                                *first = Some(round);
                            }
                        }
                        phases.set(seen);
                    }
                    if turns > CYCLE_TURNS {
                        let log = storage.with_suffix(|log| {
                            (log.idle(), log.head(), log.durable(), log.capacity())
                        });
                        let pass = duties.capture.as_ref().map(|capture| {
                            let pass = format!("{:?}", capture.pass);
                            pass.chars().take(60).collect::<String>()
                        });
                        failure.replace(Some(format!(
                            "the tenure stalled past {CYCLE_TURNS} turns at {mutations} mutations: {}; publications {} History {} counts {:?} log {log:?} open {:?} pass {pass:?} unsettled {} writing {} stepping {} viewed {} read {:?} authority {:?} draining {:?} roll due {}",
                            last.borrow(),
                            published(&duties),
                            histories.get(),
                            counted.get(),
                            duties.open,
                            duties.unsettled.is_some(),
                            duties.writing,
                            duties.stepping,
                            duties.viewed_tenure,
                            duties.read.as_ref().map(|read| (read.value().attempts, read.value().checkpoint.is_some(), read.value().ancestry.as_slice().len())),
                            owner.authority_report().state,
                            owner.draining(),
                            duties.roll_due(),
                        )));
                    }
                    set_clock(storage, &[Some(nanos(now))]);
                    for shard in 0..2 {
                        let mut budget = WorkBudget::new(1 << 12);
                        let _ = storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
                    }
                    publications.set(published(&duties));
                    stuck.set((
                        duties.capture.as_ref().map_or(0, |capture| capture.refused),
                        match &duties.possible {
                            crate::host::duties::Set::Here(possible) => possible.free_slot().is_some(),
                            _ => stuck.get().1,
                        },
                    ));
                    // A drain of the mutations drops each held INVALIDATE unacknowledged, so a rolling tenure counts the
                    // entries its duties adopted as acknowledged.
                    match leaves.then_some(()) {
                        Some(_) => {
                            let mut adopted = adopted.borrow_mut();
                            adopted.extend(duties.acknowledged().iter().map(|entry| entry.0));
                            let covers = covers.borrow();
                            let acknowledged =
                                (covers.iter()).take_while(|n| adopted.contains(&object_key(**n)));
                            covers_acked.set(acknowledged.count());
                        }
                        None if owner.held_invalidations() == 0 => {
                            covers_acked.set(covers.borrow().len());
                        }
                        None => {}
                    }
                    let position = storage.with_suffix(|log| (log.idle(), log.durable()));
                    let record = stored_record(&store);
                    let session = owner.tenure().get();
                    let recorded = (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == session);
                    if let (Ok((_, durable)), Some(recorded)) = (position, recorded) {
                        own.set(Some((recorded.start, durable)));
                    }
                    if let (Ok((true, durable)), Some(own)) = (position, recorded) {
                        let done = acked.borrow().len();
                        let before = floors.get().1;
                        floors.set((done, if own.certified == durable { done } else { before }));
                    }
                    // A request due at no mutation arrives in the tenure's first serving turn, sealed for the
                    // store's record, whatever the open has reached.
                    let sealed_for = match handoff {
                        Some(Handoff { at: 0, .. }) => Some(stored_record(&store)),
                        _ => duties.read.as_ref().map(|read| *read.value()),
                    };
                    if let Some(handoff) = handoff
                        && delivered.is_none()
                        && (handoff.at == 0 || duties.open == Open::Opened)
                        && !ended.get()
                        && (mutations >= handoff.at
                            || span.get().1 >= span.get().0.saturating_add(handoff.by))
                        && let Some(record) = sealed_for
                    {
                        use crate::failover::planned::Kind;
                        let kind = match (handoff.restart, record.standby) {
                            (true, _) => Some(Kind::Restart),
                            (false, Some(target)) => Some(Kind::Transfer { target }),
                            (false, None) if handoff.foreign => {
                                let target = crate::failover::takeover::tests::c_host();
                                Some(Kind::Transfer { target })
                            }
                            (false, None) => None,
                        };
                        if let Some(kind) = kind {
                            let bytes = super::super::transfer_tests::sealed(&record, kind, 1);
                            duties.deliver(&bytes);
                            delivered = Some(mutations);
                        }
                    }
                    if duties.open != Open::Opened || ended.get() {
                        return exit;
                    }
                    if published_at.is_none() && mutations >= 4 && published(&duties) > 0 {
                        published_at = Some(mutations);
                    }
                    let mutating = match press {
                        Some(press) => {
                            let bound = storage
                                .with_suffix(|log| log.tenure().is_some() && log.head() >= log.bound());
                            let long = LONG.get().is_some_and(|refusals| histories.get() < refusals);
                            mutations < press.span && !probing.get() && (bound != Ok(true) || long)
                        }
                        None => published_at.is_none_or(|at| mutations < at + 3),
                    };
                    let mutating = mutating
                        && !standstill.is_some_and(|(_, refusals)| histories.get() >= refusals);
                    let mutating = match (roll, handoff) {
                        (Some((refusals, _)), _) => histories.get() < refusals,
                        (None, Some(handoff)) => {
                            delivered.is_none_or(|at| mutations < at + handoff.span)
                        }
                        (None, None) => mutating,
                    };
                    let leaving = leaves
                        && (owner.draining().is_some()
                            || owner.authority_report().state != State::Serving);
                    if let (Some(_), Some(ledger)) =
                        (press, storage.pool_report().and_then(|report| report.ledger))
                    {
                        let mut counts = counted.get();
                        counts[3] = ledger.slots.resident as u64;
                        counts[4] = ledger.slots.retired as u64;
                        counts[5] = ledger.raw.free as u64 / IO_UNIT as u64;
                        counted.set(counts);
                    }
                    let count = |at: usize| {
                        let mut counts = counted.get();
                        counts[at] += 1;
                        counted.set(counts);
                    };
                    let before = acked.borrow().len();
                    if mutating {
                        if target.is_none() {
                            let n = keys[choices.next(keys.len() as u64) as usize];
                            replacing = press.is_some_and(|press| press.replace)
                                && held.contains_key(&n)
                                && choices.next(3) != 0;
                            target = Some((n, sized(n, *fills, shape.body)));
                        }
                        let (n, payload) = target.as_mut().expect("a chosen target");
                        let n = *n;
                        match held.entry(n) {
                            Entry::Occupied(object) if !replacing => {
                                let mut budget = WorkBudget::new(1 << 20);
                                let removed = match shape.cover {
                                    false => owner.invalidate(&object_key(n), 4, &mut budget),
                                    true => {
                                        let interval = Interval::new(CacheVersion(0), CacheVersion(5))
                                            .expect("an ordered interval");
                                        let held = owner.invalidate_interval(&object_key(n), interval, 4, &mut budget);
                                        match held {
                                            Ok(Some(removal)) => {
                                                covers.borrow_mut().push(n);
                                                Ok(removal)
                                            }
                                            Ok(None) => Err(InvalidateError::Contended),
                                            Err(refusal) => {
                                                last.replace(format!("cover of {n}: {refusal:?}"));
                                                Err(refusal)
                                            }
                                        }
                                    }
                                };
                                match removed {
                                    Ok(removal) if removal.removed.is_some() => {
                                        object.remove();
                                        acked.borrow_mut().push(Mutation::Invalidate(n));
                                        mutations += 1;
                                    }
                                    Ok(_) if press.is_some() => {
                                        object.remove();
                                        acked.borrow_mut().push(Mutation::Invalidate(n));
                                        mutations += 1;
                                        count(0);
                                    }
                                    Ok(_) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the INVALIDATE of a held object removed nothing"
                                        )));
                                    }
                                    Err(InvalidateError::History) => histories.set(histories.get() + 1),
                                    Err(InvalidateError::Contended) => {}
                                    Err(InvalidateError::Closed | InvalidateError::Withdrawn)
                                        if disturbed || leaving => {}
                                    Err(other) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the INVALIDATE refused {other:?}"
                                        )));
                                    }
                                }
                                target = None;
                            }
                            object => {
                                let filled = fill_sized(owner, storage, &mut filling, (n, payload));
                                pending.replace(filling.is_some().then(|| (n, payload.clone())));
                                match filled {
                                    None if filling.is_none() => {
                                        count(1);
                                        target = None;
                                    }
                                    None => {}
                                    Some(Ok(())) => {
                                        if replacing {
                                            count(2);
                                        }
                                        object.insert_entry(payload.clone());
                                        acked.borrow_mut().push(Mutation::Fill(n, payload.clone()));
                                        *fills += 1;
                                        mutations += 1;
                                        target = None;
                                    }
                                    Some(Err(
                                        refusal @ (FillPublishError::History | FillPublishError::Superseded),
                                    )) => {
                                        last.replace(format!("fill of {n}: {refusal:?}"));
                                        if refusal == FillPublishError::Superseded {
                                            SUPERSEDED.with_borrow_mut(|refused| *refused.entry(n).or_default() += 1);
                                        }
                                        if refusal == FillPublishError::History {
                                            histories.set(histories.get() + 1);
                                            let mut pool = pool.borrow_mut();
                                            pool.refused.0 += 1;
                                            pool.refused.1 += payload.len() as u64;
                                            pool.span.0.get_or_insert(span.get().1);
                                        }
                                        target = None;
                                    }
                                    Some(Err(FillPublishError::Closed))
                                        if disturbed || leaving =>
                                    {
                                        target = None;
                                    }
                                    Some(Err(other)) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the FILL refused {other:?}"
                                        )));
                                        target = None;
                                    }
                                }
                            }
                        }
                    }
                    if first_ack.get().is_none() && !acked.borrow().is_empty() {
                        first_ack.set(Some(turns));
                    }
                    let (first, round) = span.get();
                    if acked.borrow().len() != before
                        && OUTAGE.get().is_some_and(|(from, rounds)| round >= first + from + rounds)
                    {
                        pool.borrow_mut().resumed += 1;
                    }
                    if ABRUPT.get() && duties.roll_due() && acked.borrow().len() != before {
                        owner.authority_event(Event::Withdraw(Cause::Planned), now);
                        return Some(Exit::Rerun(crate::host::Rerun::Planned));
                    }
                    // The planted abrupt transfer names the standby owner in the turn of an acknowledged mutation,
                    // before that mutation's block seals and with no certify.
                    if ABRUPT.get() && delivered.is_some() && acked.borrow().len() != before {
                        crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
                            owner: record.standby.unwrap_or(record.owner),
                            standby: None,
                            attempts: record.attempts + 1,
                            ..record
                        });
                        owner.authority_event(Event::Withdraw(Cause::Planned), now);
                        return Some(Exit::Stopped);
                    }
                    let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                    ended.set(!mutating && idle && !probing.get());
                    read_pool(span.get().1);
                    exit
                },
            );
            if let Some(failure) = failure.take() {
                return Err(failure);
            }
            if dead.get() {
                return Ok(None);
            }
            let planned = (roll.is_some()
                && served.exit == Exit::Rerun(crate::host::Rerun::Planned))
                || handoff.is_some();
            if served.exit != Exit::Stopped && !disturbed && !planned {
                return Err(format!("the tenure ended {:?}", served.exit));
            }
            stage.store.0.borrow_mut().unschedule();
            let (durable, certified) = floors.get();
            Ok(Some(Left {
                store: stage.store.clone(),
                media: stage.media.clone(),
                acked: acked.take(),
                pending: None,
                durable,
                certified,
                waiting: Vec::new(),
                landed: Vec::new(),
                image: Vec::new(),
                rounds: span.get().1,
                first: span.get().0,
                publications: publications.get(),
                record: stored_record(&stage.store),
                covers: covers.take(),
                covers_acked: covers_acked.get(),
                table: table_of(&stage.registry),
                refused: histories.get(),
                cut: false,
                ended: format!("{:?}", served.exit),
                first_ack: first_ack.get(),
                own: own.get(),
                live: probed.get().then(|| live.take()),
                pressed: counted.get(),
                stuck: stuck.get(),
                rolled: phases.get(),
                stores: (stores_due.get(), writes.get()),
                transfer: transfer.get(),
                emitted: emitted_of(),
                pool: pooled(),
            }))
        };
        match (acquire, shape.wide()) {
            (Start::Owner, _) if MADE.get().is_some() => {
                let make = MADE.get().expect("a storage to make");
                staged_over_on(volume, registry, make, served)
            }
            (Start::Owner | Start::Host(..), false) => {
                staged_restart_as(identity, (volume, registry), served)
            }
            (Start::Host(..), true) => unreachable!("a handoff tenure runs on the plain storage"),
            (Start::Owner, true) => staged_over_on(
                volume,
                registry,
                crate::storage::warm_sim::wide_storage,
                served,
            ),
            (Start::Fresh, _) => staged_fresh(volume.0, served),
            (Start::Table(..), _) => staged_over_on(
                volume,
                registry,
                MADE.get().unwrap_or(plain_storage),
                served,
            ),
            (Start::Single, _) => {
                staged_single(volume, MADE.get().unwrap_or(plain_storage), move |staged| {
                    match staged {
                        Ok(stage) => {
                            let mut served = served;
                            served(stage)
                        }
                        Err((exit, outcome)) => {
                            Err(format!("the bring-up ended {exit:?} with {outcome:?}"))
                        }
                    }
                })
            }
        }
    });
    let cut_left = left.borrow_mut().take();
    match (ran, cut_left) {
        (_, Some(left)) => Ok(left),
        (Ok(Ok(Some(left))), None) => Ok(left),
        (Ok(Ok(None)), None) => Err("the tenure ended before the cut's round".to_owned()),
        (Ok(Err(failure)), None) => Err(failure),
        (Err(panic), None) => Err(format!("panicked at {panic}")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Opened {
    Live {
        reason: String,
        installed: String,
        served: BTreeMap<u8, Got>,
    },
    Short {
        exit: String,
        outcome: String,
    },
    Panicked(String),
}

fn read_keys(mut stage: Stage<'_>) -> Opened {
    let owner = stage.owner.as_ref().expect("a Live stage holds its owner");
    let reason = owner.open_reason().to_string();
    let installed = format!("{:?}", owner.recovery_report().warm.installed);
    let keys: Vec<u8> = (PRESS.get()).map_or(KEYS, |press| 1..=press.keys).collect();
    let mut served = BTreeMap::new();
    let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
    stage.serve_until(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if active && pending.is_none() && served.len() < keys.len() {
                let n = keys[served.len()];
                pending = Some((n, rounds.get(n), Vec::new()));
            }
            if let Some((n, id, bytes)) = pending.as_mut()
                && let Some(outcome) = rounds.fetched(*id, bytes)
            {
                let got = match outcome {
                    Fetched::Complete => Got::Bytes(std::mem::take(bytes)),
                    Fetched::Missing => Got::Missing,
                    other => Got::Other(format!("{other:?}")),
                };
                served.insert(*n, got);
                pending = None;
            }
            if served.len() == keys.len() {
                stop.store(true, Ordering::Release);
            }
        },
        |_, _| None,
    );
    Opened::Live {
        reason,
        installed,
        served,
    }
}

fn restart(store: &Shared, media: &Media) -> Opened {
    restart_over(store, media, false, &Start::Owner)
}

fn restart_over(store: &Shared, media: &Media, wide: bool, acquire: &Start) -> Opened {
    let registry = registry_of(acquire);
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        replaying(|| match (acquire, wide) {
            (Start::Owner, true) => staged_over_on(
                volume,
                registry,
                crate::storage::warm_sim::wide_storage,
                read_keys,
            ),
            (Start::Owner, false) => {
                staged_reading_on(volume, registry, TRUSTED, |staged| match staged {
                    Err((exit, outcome)) => Opened::Short {
                        exit: format!("{exit:?}"),
                        outcome: format!("{outcome:?}"),
                    },
                    Ok(stage) => read_keys(stage),
                })
            }
            (Start::Fresh | Start::Table(..), _) => staged_over_on(
                volume,
                registry,
                MADE.get().unwrap_or(plain_storage),
                read_keys,
            ),
            (Start::Host(standby, ..), _) => {
                let identity = match standby {
                    true => crate::host::recover_tests::Identity::standby(),
                    false => crate::host::recover_tests::Identity::owner(),
                };
                staged_restart_as(identity, (volume, registry), read_keys)
            }
            (Start::Single, _) => staged_single(
                volume,
                MADE.get().unwrap_or(plain_storage),
                |staged| match staged {
                    Err((exit, outcome)) => Opened::Short {
                        exit: format!("{exit:?}"),
                        outcome: format!("{outcome:?}"),
                    },
                    Ok(stage) => read_keys(stage),
                },
            ),
        })
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// The named standby's takeover of the volume and its tenure's answers to a GET of every key.
fn taken_over(store: &Shared, media: &Media) -> Opened {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::take_over;
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        replaying(|| staged_restart_as(Identity::standby(), (volume, registry), read_keys))
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// The commits the store holds, summed over its keys.
fn commits(store: &Shared) -> usize {
    let store = store.0.borrow();
    store.keys().map(|key| store.versions(key).len()).sum()
}

/// The named standby's takeover and first tenure, then the displaced owner's restart, then the standby's restart,
/// all over one reservation table. The marks name each breach: the displaced owner reached `Live`, its restart
/// committed a store write or changed the media, or the standby's second tenure served another set than its first.
fn returned(store: &Shared, media: &Media) -> (Opened, Vec<String>) {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::take_over;
    let registry = crate::host::recover_tests::own_holds();
    let volume = || (store.clone(), media.clone());
    let first = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        replaying(|| {
            staged_restart_as(Identity::standby(), (volume(), registry.clone()), read_keys)
        })
    })
    .unwrap_or_else(Opened::Panicked);
    let before = (commits(store), media.borrow().clone());
    let owner = crate::sim::unwind::caught(|| {
        staged_restart_as(Identity::owner(), (volume(), registry.clone()), read_keys)
    })
    .unwrap_or_else(Opened::Panicked);
    let mut marks = Vec::new();
    if let Opened::Live { served, .. } = &owner {
        let shown = served.values().filter(|got| **got != Got::Missing).count();
        marks.push(format!(
            "RETURNED: the displaced owner reached Live and answered {shown} GETs with bytes"
        ));
    }
    if commits(store) != before.0 {
        let committed = commits(store) - before.0;
        marks.push(format!(
            "WROTE: the displaced owner's restart committed {committed} store writes"
        ));
    }
    if *media.borrow() != before.1 {
        marks.push("WROTE: the displaced owner's restart changed the media".to_owned());
    }
    let second = crate::sim::unwind::caught(|| {
        replaying(|| {
            staged_restart_as(Identity::standby(), (volume(), registry.clone()), read_keys)
        })
    })
    .unwrap_or_else(Opened::Panicked);
    let served = |opened: &Opened| match opened {
        Opened::Live { served, .. } => Some(served.clone()),
        Opened::Short { .. } | Opened::Panicked(_) => None,
    };
    if served(&first).is_none() || served(&first) != served(&second) {
        marks.push(format!(
            "SECOND: the standby's second tenure ended {second:?}"
        ));
    }
    RETURNS.with(|returns| returns.borrow_mut().push(format!("{owner:?}")));
    (first, marks)
}

thread_local! {
    /// How each displaced owner's restart ended, in the order of the cuts, for the sweeps that return the owner.
    static RETURNS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn fallen(store: &Shared, media: &Media) -> String {
    let registry = crate::host::recover_tests::own_holds();
    let ran = crate::sim::unwind::caught(|| {
        let world = (store, &registry, media);
        crate::host::fallback::tests::incarnation(world, |brought, _, _| match brought {
            Ok(_) => "Live".to_owned(),
            Err(unbrought) => {
                let reason = match &unbrought.custody {
                    Custody::Owner(owner) => owner.open_reason().to_string(),
                    Custody::Driver { .. } | Custody::Volume { .. } => "no owner".to_owned(),
                };
                let fallen = fall_back(
                    &HostGate::qualified(),
                    unbrought,
                    &mut crate::storage::store_tests::client(store),
                    &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
                );
                let answer = match fallen {
                    Fallback::Dropped(_) => "Dropped".to_owned(),
                    other => format!("{other:?}"),
                };
                format!("{answer} after {reason}")
            }
        })
    });
    ran.unwrap_or_else(|panic| format!("panicked at {panic}"))
}

fn judged(left: &Left, start: &Held, served: &BTreeMap<u8, Got>) -> (Option<usize>, Vec<String>) {
    let mut marks = Vec::new();
    let mut shown = Held::new();
    for (n, got) in served {
        match got {
            Got::Missing => {}
            Got::Other(outcome) => marks.push(format!("GET: object {n} ended {outcome}")),
            Got::Bytes(bytes) => {
                let wrote = |mutation: &Mutation| matches!(mutation, Mutation::Fill(of, payload) if of == n && payload == bytes);
                let pending = (left.pending.as_ref())
                    .is_some_and(|(of, payload)| of == n && payload == bytes);
                if start.get(n) != Some(bytes) && !left.acked.iter().any(wrote) && !pending {
                    marks.push(format!("BYTES: object {n} serves bytes no FILL wrote"));
                }
                shown.insert(*n, bytes.clone());
            }
        }
    }
    for n in &left.covers[..left.covers_acked] {
        if shown.contains_key(n) {
            marks.push(format!(
                "COVERED: object {n} is served behind an acknowledged INVALIDATE"
            ));
        }
    }
    let uncovered = |held: Held| -> Held {
        (held.into_iter())
            .filter(|(n, _)| !left.covers.contains(n))
            .collect()
    };
    let shown = uncovered(shown);
    let state_after = |start: &Held, acked: &[Mutation], prefix: usize| {
        uncovered(state_after(start, acked, prefix))
    };
    let prefix = (0..=left.acked.len())
        .rev()
        .find(|&prefix| state_after(start, &left.acked, prefix) == shown);
    match prefix {
        Some(prefix) if prefix < left.durable => marks.push(format!(
            "DURABLE: the served prefix {prefix} is below the durable prefix {}",
            left.durable
        )),
        Some(_) => {}
        None => {
            let mut whole = state_after(start, &left.acked, left.acked.len());
            if let Some((n, payload)) = &left.pending {
                whole.insert(*n, payload.clone());
            }
            if whole == shown {
                marks.push(
                    "PENDING: the restart serves the FILL that awaited publication".to_owned(),
                );
            } else {
                let last = state_after(start, &left.acked, left.acked.len());
                let differs: Vec<u8> = (KEYS.clone())
                    .filter(|n| last.get(n) != shown.get(n))
                    .collect();
                marks.push(format!(
                    "PREFIX: the served set equals no prefix; objects {differs:?} differ from the whole ledger"
                ));
            }
        }
    }
    (prefix, marks)
}

/// One cut of a sweep and the judgment of the restart over the cut's copies.
#[derive(Debug)]
struct Row {
    /// The regions of the writes that waited at the cut.
    waiting: String,
    /// The regions the cut changed.
    landed: String,
    /// Whether the store's record named a checkpoint at the cut.
    named: bool,
    ledger: usize,
    /// The longest prefix of the ledger the restart's served set equals.
    prefix: Option<usize>,
    /// The INVALIDATEs acknowledged behind their coverage page before the cut.
    covered: usize,
    marks: Vec<String>,
}

struct Swept {
    lines: Vec<String>,
    rows: Vec<Row>,
    cuts: usize,
    marked: usize,
}

impl Swept {
    /// The rows whose waiting writes name `waiting` and whose landing names `landed`; an empty `landed` selects the
    /// rows whose cut changed no unit.
    fn reached(&self, waiting: &str, landed: &str) -> usize {
        let landed = |row: &&Row| match landed {
            "" => row.landed.is_empty(),
            region => row.landed.contains(region),
        };
        (self.rows.iter())
            .filter(|row| row.waiting.contains(waiting))
            .filter(landed)
            .count()
    }

    fn marked(&self, kind: &str) -> usize {
        let of_kind = |row: &&Row| row.marks.iter().any(|mark| mark.starts_with(kind));
        self.rows.iter().filter(of_kind).count()
    }
}

fn regions(units: &[(u64, u64)]) -> String {
    let named: Vec<String> = (units.iter())
        .map(|&(unit, count)| match count {
            1 => region_of(unit),
            _ => format!("{}x{count}", region_of(unit)),
        })
        .collect();
    named.join(",")
}

/// The volume a sweep's tenures run over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    /// The warm fixture volume, whose record names a checkpoint of four objects.
    Warm,
    /// The warm fixture volume behind a refused warm load and the fallback's drop, so the next restart opens cold.
    Dropped,
    /// A volume a fresh first acquisition formatted over a device of one-sector atomic writes, whose metadata area
    /// is sealed.
    Sealed,
    /// A volume the single-reach fresh sequence enrolled and formatted, of `Attached` reach where `attached` is set
    /// and of `Instance` reach otherwise, over a sealed metadata area where `sealed` is set. With `fresh` the swept
    /// tenure is that first tenure, on blank media.
    Single {
        sealed: bool,
        attached: bool,
        fresh: bool,
    },
}

fn sweep(
    seed: u64,
    prior: usize,
    cut_seeds: u64,
    shape: Shape,
    over: Base,
) -> Result<Swept, String> {
    let sealed = matches!(over, Base::Sealed | Base::Single { sealed: true, .. });
    let single = match over {
        Base::Single {
            attached, fresh, ..
        } => Some((single_reach_tests::reach_of(attached), fresh)),
        Base::Warm | Base::Dropped | Base::Sealed => None,
    };
    let _facts = sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    });
    let mut choices = Choices::of(seed);
    let mut reached = Reached::default();
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let (base, held, acquire) = match sealed || single.is_some() {
        false => {
            let (mut base, mut held) = match over {
                Base::Dropped => {
                    let (store, media, _) = crate::host::serve::tests::warm_volume_with(true);
                    let refused = restart(&store, &media);
                    let answer = fallen(&store, &media);
                    if !matches!(refused, Opened::Short { .. }) || !answer.starts_with("Dropped") {
                        return Err(format!("the damaged volume: {refused:?}, then {answer}"));
                    }
                    ((store, media), Held::new())
                }
                Base::Warm | Base::Sealed | Base::Single { .. } => {
                    (warm_volume_certified(0), warm_objects())
                }
            };
            for at in 0..prior {
                (base, _, _) = contained((seed, at), || {
                    cycle(base, &mut held, &mut choices, &mut reached)
                })?;
            }
            (base, held, Start::Owner)
        }
        true if matches!(single, Some((_, true))) => {
            let blank = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
            let (reach, _) = single.expect("a single-reach base");
            let store = single_reach_tests::single_store(reach);
            ((store, blank), Held::new(), Start::Single)
        }
        true => {
            let blank = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
            let (store, start) = match single {
                Some((reach, _)) => (single_reach_tests::single_store(reach), Start::Single),
                None => (
                    crate::host::duties::capture_tests::fresh_store(),
                    Start::Fresh,
                ),
            };
            let fills = &mut reached.fills;
            let earlier = Shape {
                cover: false,
                ..shape
            };
            let first = tenure(
                (store, blank),
                &Held::new(),
                &mut choices,
                fills,
                earlier,
                &start,
                None,
            )
            .map_err(|failure| format!("the fresh tenure: {failure}"))?;
            let mut held = state_after(&Held::new(), &first.acked, first.acked.len());
            let mut base = (first.store, first.media);
            let acquire = match single {
                Some(_) => Start::Single,
                None => Start::Table(first.table.0, first.table.1),
            };
            for at in 0..prior {
                let next = tenure(
                    from(&base),
                    &held,
                    &mut choices,
                    fills,
                    earlier,
                    &acquire,
                    None,
                )
                .map_err(|failure| format!("prior tenure {at}: {failure}"))?;
                held = state_after(&held, &next.acked, next.acked.len());
                base = (next.store, next.media);
            }
            (base, held, acquire)
        }
    };
    let whole = tenure(
        from(&base),
        &held,
        &mut Choices(choices.0),
        &mut { reached.fills },
        shape,
        &acquire,
        None,
    )?;
    let mut lines = vec![format!(
        "sweep seed {seed} prior {prior}: rounds {}..={} ledger {} publications {} start {:?}",
        whole.first,
        whole.rounds,
        whole.acked.len(),
        whole.publications,
        held.keys()
    )];
    let (mut cuts, mut marked) = (0, 0);
    let mut rows = Vec::new();
    for round in whole.first..=whole.rounds {
        let mut seen = Vec::new();
        for cut_seed in 0..cut_seeds {
            let cut = Some((round - whole.first, cut_seed));
            let left = tenure(
                from(&base),
                &held,
                &mut Choices(choices.0),
                &mut { reached.fills },
                shape,
                &acquire,
                cut,
            )
            .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            if seen.contains(&left.image) {
                continue;
            }
            seen.push(left.image.clone());
            cuts += 1;
            damage(&left);
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let mut line = format!(
                "round {round} seed {cut_seed}: waiting [{}] landed [{}] ledger {} durable {} certified {} named {:?} cut {} pubs {} covers {}/{}",
                regions(&left.waiting),
                regions(&landed),
                left.acked.len(),
                left.durable,
                left.certified,
                left.record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
                { left.record.cut },
                left.publications,
                left.covers_acked,
                left.covers.len(),
            );
            let mut marks = Vec::new();
            let mut served_prefix = None;
            let again = match &acquire {
                Start::Owner => Start::Owner,
                Start::Fresh | Start::Table(..) => Start::Table(left.table.0.clone(), left.table.1),
                Start::Host(standby, ..) => {
                    Start::Host(*standby, left.table.0.clone(), left.table.1)
                }
                Start::Single => Start::Single,
            };
            let (opened, behind) = match (shape.returned, shape.takeover) {
                (true, _) => returned(&left.store, &left.media),
                (false, true) => (taken_over(&left.store, &left.media), Vec::new()),
                (false, false) if single.is_some() => {
                    let substituted = single_reach_tests::substituted(&left.store);
                    line.push_str(&substituted.0);
                    let (opened, history, incarnations) =
                        single_reach_tests::restarts(&left.store, &left.media);
                    line.push_str(&history);
                    let mut behind = substituted.1;
                    if incarnations > 1 {
                        behind.push(format!(
                            "OPENS: {} starts ended short of Live",
                            incarnations - 1
                        ));
                    }
                    (opened, behind)
                }
                (false, false) => {
                    let opened = restart_over(&left.store, &left.media, shape.wide(), &again);
                    (opened, Vec::new())
                }
            };
            match opened {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    let (prefix, judged) = judged(&left, &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    marks = judged;
                    served_prefix = prefix;
                }
                Opened::Short { exit, outcome } if single.is_some() => {
                    line.push_str(&format!(" -> Short {exit} {outcome}"));
                    marks.push("HELD: three starts in a row ended short of Live".to_owned());
                }
                Opened::Short { exit, outcome } => {
                    let answer = fallen(&left.store, &left.media);
                    line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer}"));
                    marks.push("OPENS: the restart ended short of Live".to_owned());
                    match restart_over(&left.store, &left.media, shape.wide(), &again) {
                        Opened::Live { reason, served, .. } => {
                            let shown = served.values().filter(|got| **got != Got::Missing).count();
                            line.push_str(&format!("; next Live {reason} serving {shown}"));
                        }
                        other => {
                            line.push_str(&format!("; next {other:?}"));
                            marks.push("HELD: the next restart ended short of Live".to_owned());
                        }
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            marks.extend(behind);
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&left.waiting),
                landed: regions(&landed),
                named: left.record.checkpoint.is_some(),
                ledger: left.acked.len(),
                prefix: served_prefix,
                covered: left.covers_acked,
                marks,
            });
        }
    }
    Ok(Swept {
        lines,
        rows,
        cuts,
        marked,
    })
}

fn waiting_on(control: &crate::storage::device::sim::SimControl) -> Vec<(u64, u64)> {
    let events = control.capture().events;
    let range = |ordinal: u64| {
        events.iter().find_map(|event| match event {
            Captured::Submitted {
                device,
                ordinal: at,
                ..
            } if *at == ordinal => Some((
                device.start() / IO_UNIT as u64,
                u64::from(device.byte_len()).div_ceil(IO_UNIT as u64),
            )),
            _ => None,
        })
    };
    (control.held().iter())
        .filter(|held| held.operation == Operation::Write && !held.moved)
        .filter_map(|held| range(held.ordinal))
        .collect()
}

struct CutOpen {
    store: Shared,
    media: Media,
    waiting: Vec<(u64, u64)>,
    landed: Vec<u64>,
    writes: usize,
}

/// Runs one restart over copies of `base` whose device loses power at the start of round `round`. `None` when the
/// restart ended before that round.
fn restart_cut(base: &(Shared, Media), round: u64, seed: u64) -> Option<CutOpen> {
    use crate::host::serve::loop_tests::ROUND_START;
    let (store, media) = (copied_store(&base.0), copied_media(&base.1));
    let taken = Rc::new(RefCell::new(None::<CutOpen>));
    let (slot, at_store, at_media) = (Rc::clone(&taken), store.clone(), media.clone());
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |turn, control| {
            if turn != round || slot.borrow().is_some() {
                return;
            }
            let waiting = waiting_on(control);
            let writes = control.accepted(Operation::Write);
            let cut = control.cut(seed);
            let mut landed: Vec<u64> = cut
                .sectors
                .iter()
                .map(|sector| sector / IO_UNIT as u64)
                .collect();
            landed.dedup();
            slot.replace(Some(CutOpen {
                store: copied_store(&at_store),
                media: copied_media(&at_media),
                waiting,
                landed,
                writes,
            }));
        })));
    });
    let registry = crate::host::recover_tests::own_holds();
    let _ = crate::sim::unwind::caught(|| {
        staged_reading_on((store, media), registry, TRUSTED, |staged| drop(staged));
    });
    ROUND_START.with(|observer| observer.replace(None));
    taken.take()
}

/// Cuts power at every round of a restart over `base` and restarts over each cut's copies. `expected` holds the
/// objects a restart over `base` serves.
fn sweep_open(name: &str, base: &(Shared, Media), expected: &Held, draws: u64) -> Swept {
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    for round in 0.. {
        let mut seen = Vec::new();
        let mut ended = false;
        for seed in 0..draws {
            let Some(left) = restart_cut(base, round, seed) else {
                ended = true;
                break;
            };
            if seen.contains(&left.landed) {
                continue;
            }
            seen.push(left.landed.clone());
            cuts += 1;
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let record = stored_record(&left.store);
            let mut line = format!(
                "{name} round {round} seed {seed}: writes {} waiting [{}] landed [{}] named {:?} attempts {}",
                left.writes,
                regions(&left.waiting),
                regions(&landed),
                record.checkpoint.map(|named| (named.capture, named.slot)),
                { record.attempts },
            );
            let mut marks = Vec::new();
            let mut tries = 0;
            loop {
                tries += 1;
                match restart(&left.store, &left.media) {
                    Opened::Live {
                        reason,
                        installed,
                        served,
                    } => {
                        let shown: Held = (served.iter())
                            .filter_map(|(n, got)| match got {
                                Got::Bytes(bytes) => Some((*n, bytes.clone())),
                                Got::Missing | Got::Other(_) => None,
                            })
                            .collect();
                        let odd = served.values().any(|got| matches!(got, Got::Other(_)));
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} serving {}",
                            shown.len()
                        ));
                        if odd || shown != *expected {
                            marks.push(format!("SERVED: the restart serves {:?}", shown.keys()));
                        }
                        break;
                    }
                    Opened::Short { exit, outcome } => {
                        let answer = fallen(&left.store, &left.media);
                        line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                        marks.push("OPENS: a restart ended short of Live".to_owned());
                        if tries == 3 {
                            marks.push("HELD: three restarts ended short of Live".to_owned());
                            break;
                        }
                    }
                    Opened::Panicked(panic) => {
                        line.push_str(&format!(" -> panicked at {panic}"));
                        marks.push("PANIC: the restart panicked".to_owned());
                        break;
                    }
                }
            }
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&left.waiting),
                landed: regions(&landed),
                named: record.checkpoint.is_some(),
                ledger: 0,
                prefix: None,
                covered: 0,
                marks,
            });
        }
        if ended {
            break;
        }
    }
    Swept {
        lines,
        rows,
        cuts,
        marked,
    }
}

/// Runs `depth` tenures in a row over one volume, each cut at a round and landing the seed draws, each starting from
/// the copies the cut before it left. A restart over further copies judges each cut.
fn chain(seed: u64, depth: usize, shape: Shape, span: u64) -> Swept {
    let mut choices = Choices::of(seed);
    let mut draws = Choices::of(seed ^ 0x5eed_c0de);
    let mut fills = 0;
    let mut held = warm_objects();
    let mut base = warm_volume_certified(0);
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let (mut cuts, mut marked) = (0, 0);
    for step in 0..depth {
        let round = draws.next(span);
        let cut_seed = draws.next(1 << 16);
        let shape = Shape {
            faults: shape.faults.map(|_| seed * 1000 + step as u64),
            ..shape
        };
        let ran = tenure(
            base,
            &held,
            &mut choices,
            &mut fills,
            shape,
            &Start::Owner,
            Some((round, cut_seed)),
        );
        let left = match ran {
            Ok(left) => left,
            Err(failure) => {
                lines.push(format!(
                    "chain seed {seed} step {step} round {round}: ENDED {failure}"
                ));
                marked += 1;
                rows.push(Row {
                    waiting: String::new(),
                    landed: String::new(),
                    named: false,
                    ledger: 0,
                    prefix: None,
                    covered: 0,
                    marks: vec![format!("ENDED: {failure}")],
                });
                break;
            }
        };
        cuts += usize::from(left.cut);
        let record = left.record;
        let mut line = format!(
            "chain seed {seed} step {step} {} round {}+{round}: waiting [{}] ledger {} refused {} first ack {:?} durable {} named {:?} cut {} ancestry {} attempts {}",
            match left.cut {
                true => "cut",
                false => left.ended.as_str(),
            },
            left.first,
            regions(&left.waiting),
            left.acked.len(),
            left.refused,
            left.first_ack,
            left.durable,
            record.checkpoint.map(|named| (named.capture, named.slot)),
            { record.cut },
            record.ancestry.as_slice().len(),
            { record.attempts },
        );
        let probe = (copied_store(&left.store), copied_media(&left.media));
        let (waiting, ledger) = (regions(&left.waiting), left.acked.len());
        let mut served_prefix = None;
        let mut marks = Vec::new();
        match restart_over(&probe.0, &probe.1, shape.wide(), &Start::Owner) {
            Opened::Live {
                reason,
                installed,
                served,
            } => {
                let (prefix, judged) = judged(&left, &held, &served);
                line.push_str(&format!(
                    " -> Live {reason} installed {installed} prefix {prefix:?}"
                ));
                marks = judged;
                served_prefix = prefix;
                held = (served.into_iter())
                    .filter_map(|(n, got)| match got {
                        Got::Bytes(bytes) => Some((n, bytes)),
                        Got::Missing | Got::Other(_) => None,
                    })
                    .collect();
                base = (left.store, left.media);
            }
            Opened::Short { exit, outcome } => {
                let answer = fallen(&left.store, &left.media);
                line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer}"));
                marks.push("OPENS: the restart ended short of Live".to_owned());
                held = Held::new();
                base = (left.store, left.media);
            }
            Opened::Panicked(panic) => {
                line.push_str(&format!(" -> panicked at {panic}"));
                marks.push("PANIC: the restart panicked".to_owned());
                held = Held::new();
                base = (left.store, left.media);
            }
        }
        if !marks.is_empty() {
            marked += 1;
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        lines.push(line);
        rows.push(Row {
            waiting,
            landed: String::new(),
            named: record.checkpoint.is_some(),
            ledger,
            prefix: served_prefix,
            covered: 0,
            marks,
        });
    }
    Swept {
        lines,
        rows,
        cuts,
        marked,
    }
}

/// Pairs the store's copy of each cut of one warm tenure with the media copy of the cut `gap` rounds earlier, for
/// each gap, and judges a restart over each pair whose media differ. The pair is a volume that came back with an
/// older image under the store's newer record. A restart that reaches `Live` must serve a prefix of the ledger no
/// shorter than the prefix the store's record had certified at the later cut.
fn sweep_stale(seed: u64, prior: usize, gaps: &[usize]) -> Result<Swept, String> {
    let mut choices = Choices::of(seed);
    let mut held = warm_objects();
    let mut reached = Reached::default();
    let mut base = warm_volume_certified(0);
    for at in 0..prior {
        (base, _, _) = contained((seed, at), || {
            cycle(base, &mut held, &mut choices, &mut reached)
        })?;
    }
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let run = |cut| {
        let (choices, fills) = (&mut Choices(choices.0), &mut { reached.fills });
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            PLAIN,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let lefts = (0..=whole.rounds - whole.first)
        .map(|offset| run(Some((offset, offset))))
        .collect::<Result<Vec<Left>, String>>()?;
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    let (mut cuts, mut marked) = (0, 0);
    for (at, newer) in lefts.iter().enumerate() {
        for &gap in gaps.iter().filter(|&&gap| gap <= at) {
            let older = &lefts[at - gap];
            if *older.media.borrow() == *newer.media.borrow() {
                continue;
            }
            cuts += 1;
            let (store, media) = (copied_store(&newer.store), copied_media(&older.media));
            let mut line = format!(
                "stale seed {seed} round {at} image {gap} back: ledger {} certified {} image ledger {} named {:?}",
                newer.acked.len(),
                newer.certified,
                older.acked.len(),
                newer
                    .record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
            );
            let (mut marks, mut served_prefix, mut tries) = (Vec::new(), None, 0);
            loop {
                tries += 1;
                match restart(&store, &media) {
                    Opened::Live {
                        reason,
                        installed,
                        served,
                    } => {
                        let (prefix, judged) = judged(newer, &held, &served);
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} prefix {prefix:?}"
                        ));
                        let shown = served.values().filter(|got| **got != Got::Missing).count();
                        if tries == 1 {
                            marks.extend(
                                judged
                                    .into_iter()
                                    .filter(|mark| !mark.starts_with("DURABLE")),
                            );
                            if prefix.is_some_and(|prefix| prefix < newer.certified) {
                                marks.push(format!(
                                    "STALE: the restart serves prefix {prefix:?} below the certified prefix {}",
                                    newer.certified
                                ));
                            }
                        } else if shown > 0 {
                            marks.push(format!(
                                "COLD: the restart behind the drop answers {shown} GETs"
                            ));
                        }
                        served_prefix = prefix;
                        break;
                    }
                    Opened::Short { exit, outcome } => {
                        let answer = fallen(&store, &media);
                        line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                        if tries == 3 {
                            marks.push("HELD: three restarts ended short of Live".to_owned());
                            break;
                        }
                    }
                    Opened::Panicked(panic) => {
                        line.push_str(&format!(" -> panicked at {panic}"));
                        marks.push("PANIC: the restart panicked".to_owned());
                        break;
                    }
                }
            }
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&newer.waiting),
                landed: String::new(),
                named: newer.record.checkpoint.is_some(),
                ledger: newer.acked.len(),
                prefix: served_prefix,
                covered: 0,
                marks,
            });
        }
    }
    Ok(Swept {
        lines,
        rows,
        cuts,
        marked,
    })
}

/// Pairs the store's copy of each cut of one warm tenure with the media as each earlier tenure of the volume found
/// them at its start, and with the media the cut tenure found at its own start, and judges a restart over each
/// pair. A restart that reaches `Live` at once must serve a certified prefix of the cut tenure's ledger. A served
/// set that equals a state of an earlier tenure is marked OLDER, and any other set PREFIX.
fn sweep_stale_tenures(seed: u64, prior: usize) -> Result<Swept, String> {
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let mut held = warm_objects();
    let mut base = warm_volume_certified(0);
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let mut history = vec![held.clone()];
    let mut images = Vec::new();
    for at in 0..prior {
        images.push(copied_media(&base.1));
        let earlier = tenure(
            from(&base),
            &held,
            &mut choices,
            &mut fills,
            PLAIN,
            &Start::Owner,
            None,
        )
        .map_err(|failure| format!("earlier tenure {at}: {failure}"))?;
        history.extend(
            (1..=earlier.acked.len()).map(|prefix| state_after(&held, &earlier.acked, prefix)),
        );
        held = state_after(&held, &earlier.acked, earlier.acked.len());
        base = (earlier.store, earlier.media);
    }
    images.push(copied_media(&base.1));
    let run = |cut| {
        let (choices, fills) = (&mut Choices(choices.0), &mut { fills });
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            PLAIN,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    let (mut cuts, mut marked) = (0, 0);
    for offset in 0..=whole.rounds - whole.first {
        let newer = run(Some((offset, offset)))?;
        for (back, image) in images.iter().rev().enumerate() {
            if *image.borrow() == *newer.media.borrow() {
                continue;
            }
            cuts += 1;
            let (store, media) = (copied_store(&newer.store), copied_media(image));
            let mut line = format!(
                "older seed {seed} round {offset} image of {back} tenures back: ledger {} certified {} named {:?}",
                newer.acked.len(),
                newer.certified,
                newer
                    .record
                    .checkpoint
                    .map(|named| (named.capture, named.slot)),
            );
            let (mut marks, mut served_prefix, mut tries) = (Vec::new(), None, 0);
            loop {
                tries += 1;
                match restart(&store, &media) {
                    Opened::Live {
                        reason,
                        installed,
                        served,
                    } => {
                        let (prefix, judged) = judged(&newer, &held, &served);
                        line.push_str(&format!(
                            " -> Live {reason} installed {installed} prefix {prefix:?}"
                        ));
                        let shown: Held = (served.iter())
                            .filter_map(|(n, got)| match got {
                                Got::Bytes(bytes) => Some((*n, bytes.clone())),
                                Got::Missing | Got::Other(_) => None,
                            })
                            .collect();
                        if tries > 1 {
                            if !shown.is_empty() {
                                marks.push(format!(
                                    "COLD: the restart behind the drop answers {} GETs",
                                    shown.len()
                                ));
                            }
                        } else if prefix.is_none() && history.contains(&shown) {
                            let at = history.iter().position(|state| *state == shown);
                            marks.push(format!(
                                "OLDER: the restart serves state {at:?} of {} earlier states",
                                history.len()
                            ));
                        } else {
                            marks.extend(
                                judged
                                    .into_iter()
                                    .filter(|mark| !mark.starts_with("DURABLE")),
                            );
                            if prefix.is_some_and(|prefix| prefix < newer.certified) {
                                marks.push(format!(
                                    "STALE: prefix {prefix:?} below certified {}",
                                    newer.certified
                                ));
                            }
                        }
                        served_prefix = prefix;
                        break;
                    }
                    Opened::Short { exit, outcome } => {
                        let answer = fallen(&store, &media);
                        line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                        if tries == 3 {
                            marks.push("HELD: three restarts ended short of Live".to_owned());
                            break;
                        }
                    }
                    Opened::Panicked(panic) => {
                        line.push_str(&format!(" -> panicked at {panic}"));
                        marks.push("PANIC: the restart panicked".to_owned());
                        break;
                    }
                }
            }
            if !marks.is_empty() {
                marked += 1;
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                waiting: regions(&newer.waiting),
                landed: String::new(),
                named: newer.record.checkpoint.is_some(),
                ledger: newer.acked.len(),
                prefix: served_prefix,
                covered: 0,
                marks,
            });
        }
    }
    Ok(Swept {
        lines,
        rows,
        cuts,
        marked,
    })
}

fn swept(seed: u64, prior: usize, draws: u64, shape: Shape, over: Base) -> Swept {
    crate::host::serve::tests::inline(|| sweep(seed, prior, draws, shape, over))
        .unwrap_or_else(|failure| panic!("seed {seed} prior {prior} {shape:?} {over:?}: {failure}"))
}

fn unmarked(name: &str, swept: &Swept) {
    let marked: Vec<&String> = (swept.lines.iter())
        .filter(|line| line.contains("MARKS") || line.contains("ENDED"))
        .collect();
    assert!(marked.is_empty(), "{name}: {marked:#?}");
    assert_eq!(swept.marked, 0, "{name}");
    assert!(swept.cuts > 0, "{name}: the sweep cut no tenure");
}

#[test]
fn a_cut_at_every_round_of_a_warm_tenure_restarts_on_a_durable_prefix_of_the_ledger() {
    for (seed, prior) in [(1, 0), (2, 0), (1, 1), (3, 2)] {
        let swept = swept(seed, prior, 4, PLAIN, Base::Warm);
        unmarked("warm", &swept);
        for region in ["payload", "delta", "slot"] {
            assert!(swept.reached(region, region) > 0, "{region} landed");
            assert!(swept.reached(region, "") > 0, "{region} kept its old bytes");
        }
        let short = |row: &&Row| row.prefix.is_some_and(|prefix| prefix < row.ledger);
        assert!(swept.rows.iter().any(|row| short(&row)), "seed {seed}");
    }
}

#[test]
fn a_cut_at_every_round_over_a_sealed_metadata_area_restarts_on_a_durable_prefix_of_the_ledger() {
    let swept = swept(1, 1, 8, PLAIN, Base::Sealed);
    unmarked("sealed", &swept);
    for region in ["payload", "delta", "slot"] {
        assert!(swept.reached(region, region) > 0, "{region}");
    }
}

#[test]
fn a_cut_at_every_round_of_a_tenure_of_two_unit_bodies_restarts_on_a_durable_prefix_of_the_ledger()
{
    let shape = Shape {
        body: 6000,
        ..PLAIN
    };
    let swept = swept(1, 1, 8, shape, Base::Warm);
    unmarked("two-unit bodies", &swept);
    assert!(swept.reached("x2", "payload") > 0);
}

#[test]
fn a_cut_at_every_round_keeps_each_acknowledged_covered_invalidate() {
    let shape = Shape {
        cover: true,
        ..PLAIN
    };
    for seed in [1, 2] {
        let swept = swept(seed, 0, 4, shape, Base::Warm);
        unmarked("covered", &swept);
        assert!(swept.rows.iter().any(|row| row.covered > 0), "seed {seed}");
    }
}

#[test]
fn a_cut_before_a_cold_tenure_s_first_named_checkpoint_restarts_cold_and_a_later_cut_on_a_durable_prefix()
 {
    let swept = swept(1, 0, 4, PLAIN, Base::Dropped);
    unmarked("dropped", &swept);
    let unnamed: Vec<&Row> = swept.rows.iter().filter(|row| !row.named).collect();
    assert!(unnamed.iter().any(|row| row.ledger > 0));
    assert!(
        unnamed.iter().all(|row| row.prefix == Some(0)),
        "{unnamed:#?}"
    );
}

#[test]
fn a_cut_at_every_round_taken_over_by_the_standby_serves_a_durable_prefix_of_the_ledger() {
    let shape = Shape {
        takeover: true,
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1)] {
        unmarked("takeover", &swept(seed, prior, 4, shape, Base::Warm));
    }
}

#[test]
fn a_cut_at_every_round_under_store_faults_restarts_on_a_durable_prefix_of_the_ledger() {
    let shape = Shape {
        faults: Some(7),
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1)] {
        unmarked("store faults", &swept(seed, prior, 4, shape, Base::Warm));
    }
}

#[test]
fn a_cut_at_every_round_of_a_warm_restart_and_of_a_cold_open_leaves_a_volume_that_opens() {
    use crate::host::serve::tests::{inline, warm_volume_with};
    inline(|| {
        let warm = sweep_open("warm", &warm_volume_certified(0), &warm_objects(), 4);
        unmarked("warm restart", &warm);
        assert_eq!(
            warm.reached("", ""),
            warm.rows.len(),
            "a warm restart writes nothing"
        );
        let (store, media, _) = warm_volume_with(true);
        assert!(matches!(restart(&store, &media), Opened::Short { .. }));
        assert!(fallen(&store, &media).starts_with("Dropped"));
        let cold = sweep_open("cold", &(store, media), &Held::new(), 4);
        unmarked("cold open", &cold);
        for root in ["root:0", "root:1"] {
            assert!(cold.reached(root, root) > 0, "{root} landed");
            assert!(cold.reached(root, "") > 0, "{root} kept its old bytes");
        }
    });
}

#[test]
fn chains_of_cut_tenures_restart_on_a_durable_prefix_of_each_ledger() {
    let faulted = Shape {
        faults: Some(0),
        ..PLAIN
    };
    for shape in [PLAIN, faulted] {
        for seed in 1..=12 {
            let swept = crate::host::serve::tests::inline(|| chain(seed, 8, shape, 40));
            unmarked("chain", &swept);
        }
    }
}

#[test]
fn control_each_planted_defect_behind_a_cut_is_marked() {
    use crate::storage::warm_sim::ReplayPlant;
    let under = |plant: Planted| planted(plant, || swept(1, 0, 4, PLAIN, Base::Warm));
    let dropped = under(Planted::Replay(ReplayPlant::DropInserts));
    assert_eq!(dropped.marked("PREFIX"), dropped.rows.len());
    let unexcluded = under(Planted::Replay(ReplayPlant::NoExclusion));
    assert!(unexcluded.marked("PREFIX") > 0 && unexcluded.marked("DURABLE") > 0);
    let lost = under(Planted::DurableBlock);
    assert!(lost.marked("DURABLE") > 0 && lost.marked("OPENS") > 0);
    let flipped = under(Planted::Payload);
    assert_eq!(flipped.marked("GET"), flipped.rows.len());
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    let paged = planted(Planted::Pages, || swept(1, 0, 4, covering, Base::Warm));
    assert!(paged.marked("COVERED") > 0);
    assert_eq!(
        swept(1, 0, 4, PLAIN, Base::Warm).marked,
        0,
        "the plants are cleared"
    );
}

#[test]
fn a_displaced_owner_s_restart_behind_a_takeover_behind_each_cut_ends_deposed_and_writes_nothing() {
    let shape = Shape {
        returned: true,
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1)] {
        RETURNS.with(|returns| returns.borrow_mut().clear());
        let swept = swept(seed, prior, 4, shape, Base::Warm);
        unmarked("returned", &swept);
        let ends = RETURNS.with(|returns| returns.take());
        assert_eq!(ends.len(), swept.rows.len());
        let deposed = |end: &String| end.contains("the sequence ended Deposed");
        assert!(ends.iter().all(deposed), "{ends:#?}");
    }
}

#[test]
fn a_restart_over_an_older_image_under_a_newer_record_serves_a_certified_prefix_or_drops_and_opens_cold()
 {
    for (seed, prior) in [(1, 0), (2, 1)] {
        let swept = crate::host::serve::tests::inline(|| sweep_stale(seed, prior, &[1, 3, 8, 21]))
            .unwrap_or_else(|failure| panic!("seed {seed} prior {prior}: {failure}"));
        unmarked("older image", &swept);
        let warm = |line: &&String| !line.contains("Short") && line.contains("-> Live");
        let dropped =
            |line: &&String| line.contains("fallback Dropped") && line.contains("installed 0");
        assert!(
            swept.lines.iter().any(|line| warm(&line)),
            "seed {seed}: no warm open"
        );
        assert!(
            swept.lines.iter().any(|line| dropped(&line)),
            "seed {seed}: no drop"
        );
    }
}

#[test]
fn a_restart_over_an_earlier_tenure_s_image_under_a_later_record_drops_and_opens_cold() {
    let swept = crate::host::serve::tests::inline(|| sweep_stale_tenures(1, 2))
        .unwrap_or_else(|failure| panic!("{failure}"));
    unmarked("earlier tenure's image", &swept);
    let earlier: Vec<&String> = (swept.lines.iter())
        .filter(|line| !line.contains("image of 0 tenures back"))
        .collect();
    assert!(!earlier.is_empty());
    let dropped =
        |line: &&&String| line.contains("fallback Dropped") && line.contains("installed 0");
    assert_eq!(
        earlier.iter().filter(dropped).count(),
        earlier.len(),
        "{earlier:#?}"
    );
}

/// How the incarnations over one cut ended under a changed limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum End {
    /// The first restart reached `Live` over the saved state and served a durable prefix of the ledger.
    Warm,
    /// The first restart reached `Live` over the saved state, and the GET of each object the load installed ended
    /// in an error.
    Unreadable,
    /// A restart behind the fallback's drop reached `Live` and served nothing.
    Cold,
    /// Three restarts in a row ended short of `Live`.
    Held,
    /// A restart panicked.
    Panicked,
}

/// An end with a part of its trail: the first restart's exit where it left no owner, its metadata outcome and the
/// fallback's answer with the open's reason.
type Stated = (End, &'static str);

/// A storage that differs from the tenure's storage in one limit, with the ends its restarts reach.
struct Limit {
    name: &'static str,
    make: Make,
    ends: &'static [Stated],
}

/// The changed limit takes the saved state.
const TAKES: &[Stated] = &[(End::Warm, "")];
/// The saved state does not fit the changed limit: the load refuses with the cause `Limit`, the fallback drops the
/// checkpoint and the next restart opens cold.
const COLD: &[Stated] = &[(End::Cold, "cause=Limit")];
/// [`COLD`] for the cuts whose saved state does not fit, and [`TAKES`] for the others.
const COLD_OR_TAKES: &[Stated] = &[(End::Warm, ""), (End::Cold, "cause=Limit")];
/// The load opens warm and no installed object reads.
const UNREADABLE: &[Stated] = &[(End::Unreadable, "")];

fn changed(change: fn(&mut crate::storage::StorageConfig)) -> Storage<TestPlatform> {
    crate::storage::warm_sim::storage_changed(change)
}

fn wide_changed(change: fn(&mut crate::storage::StorageConfig)) -> Storage<TestPlatform> {
    crate::storage::warm_sim::wide_storage_changed(change)
}

/// The bytes of a volume of `payload` payload units behind a metadata prefix of `prefix` units.
const fn raw(payload: usize, prefix: usize) -> usize {
    (payload + prefix) * IO_UNIT
}

/// An allocator work limit above the work bound of every storage here.
const SEARCH: usize = 1 << 16;

const fn limit(name: &'static str, make: Make, ends: &'static [Stated]) -> Limit {
    Limit { name, make, ends }
}

/// The tenure's storage, then one storage for each changed limit, with the ends [`sweep_limit`] reaches under it
/// for seed 5 behind one earlier tenure. The tenure's storage holds 65 payload units behind a prefix of 40 units,
/// 64 slots, index shards of 32 keys, a body cap of 200 bytes, a metadata cap of 16 bytes and records of
/// 8192-byte chunks. A storage whose attach the fixture's arena, command table, clock provider or records layout
/// refuses ends each restart with that refusal and no owner.
const LIMITS: &[Limit] = &[
    limit("same", plain_storage, TAKES),
    limit(
        "payload 65 to 33",
        || changed(|config| config.volume.raw_bytes = raw(33, 40)),
        TAKES,
    ),
    limit(
        "payload 65 to 9",
        || changed(|config| config.volume.raw_bytes = raw(9, 40)),
        COLD_OR_TAKES,
    ),
    limit(
        "payload 65 to 5",
        || changed(|config| config.volume.raw_bytes = raw(5, 40)),
        COLD,
    ),
    limit(
        "payload 65 to 129",
        || {
            changed(|config| {
                config.volume.raw_bytes = raw(129, 40);
                config.volume.alloc_search_words = SEARCH;
            })
        },
        TAKES,
    ),
    limit(
        "slots 64 to 128",
        || {
            changed(|config| {
                config.volume.slot_count = 128;
                config.volume.alloc_search_words = SEARCH;
            })
        },
        TAKES,
    ),
    limit(
        "slots 64 to 32, index shards 32 to 16",
        || crate::storage::warm_sim::storage_of(32, [16, 16]),
        COLD,
    ),
    limit(
        "slots 64 to 8, index shards 32 to 4",
        || crate::storage::warm_sim::storage_of(8, [4, 4]),
        COLD,
    ),
    limit(
        "index shards 32 to 8",
        || crate::storage::warm_sim::storage_of(64, [8, 8]),
        TAKES,
    ),
    limit(
        "index shards 32 to 4",
        || crate::storage::warm_sim::storage_of(64, [4, 4]),
        &[
            (End::Warm, ""),
            (End::Held, "fallback Held(Cause) after LoadRefusal::Limits"),
        ],
    ),
    limit(
        "body cap 200 to 20",
        || changed(|config| config.body_cap = 20),
        TAKES,
    ),
    limit(
        "body cap 200 to 4096",
        || changed(|config| config.body_cap = 4096),
        TAKES,
    ),
    limit(
        "metadata cap 16 to 3",
        || changed(|config| config.metadata_cap = Some(3)),
        TAKES,
    ),
    limit(
        "metadata cap 16 to 64",
        || changed(|config| config.metadata_cap = Some(64)),
        TAKES,
    ),
    limit(
        "reserve 1 to 32",
        || changed(|config| config.volume.reserve_units = 32),
        TAKES,
    ),
    limit(
        "reserve 1 to 60",
        || changed(|config| config.volume.reserve_units = 60),
        COLD_OR_TAKES,
    ),
    limit(
        "reserve 1 to 63",
        || changed(|config| config.volume.reserve_units = 63),
        COLD,
    ),
    limit(
        "block roots 0 to 1",
        || {
            changed(|config| {
                config.volume.block_roots = 1;
                config.volume.alloc_search_words = SEARCH;
            })
        },
        TAKES,
    ),
    limit(
        "chunk 8192 to 4096",
        || changed(|config| config.volume.record.chunk_len = 4096),
        UNREADABLE,
    ),
    limit(
        "chunk 8192 to 16384",
        || changed(|config| config.volume.record.chunk_len = 16384),
        UNREADABLE,
    ),
    limit(
        "clock scale smeared to stepped",
        || {
            changed(|config| {
                config.volume.clock.scale = crate::storage::portable::ClockScale::UtcStepped;
            })
        },
        &[(End::Held, "volume attach: ClockScale")],
    ),
    limit(
        "clock width 4 ms to 1 ms",
        || changed(|config| config.volume.clock.max_uncertainty_ns = 1_000_000),
        &[(
            End::Held,
            "cause=Clock reason=Contract sub_reason=WidthExceeded",
        )],
    ),
    limit(
        "clock width 4 ms to 8 ms",
        || changed(|config| config.volume.clock.max_uncertainty_ns = 8_000_000),
        TAKES,
    ),
    limit(
        "clock rate error 0 to 1000 ppb",
        || changed(|config| config.volume.clock.rate_error_ppb = 1000),
        TAKES,
    ),
    limit(
        "clock provenance 1 to 2",
        || changed(|config| config.volume.clock.provenance = 2),
        TAKES,
    ),
    limit(
        "feed authority",
        || changed(|config| config.volume.feed.authority = [0xfd; 16]),
        TAKES,
    ),
    limit(
        "feed contract 1 to 2",
        || changed(|config| config.volume.feed.contract = 2),
        TAKES,
    ),
    limit(
        "recovery helpers 2 to 1",
        || changed(|config| config.volume.recovery.helpers = 1),
        TAKES,
    ),
    limit(
        "recovery helpers 2 to 4",
        || changed(|config| config.volume.recovery.helpers = 4),
        TAKES,
    ),
    limit(
        "recovery jobs to 1",
        || changed(|config| config.volume.recovery.jobs = 1),
        &[(End::Held, "volume attach: RecoveryLimits")],
    ),
    limit(
        "recovery adopt to 1",
        || changed(|config| config.volume.recovery.adopt = 1),
        TAKES,
    ),
    limit(
        "recovery input 16384 to 4096",
        || changed(|config| config.volume.recovery.input_bytes = 4096),
        TAKES,
    ),
    limit(
        "recovery output to a quarter",
        || changed(|config| config.volume.recovery.output_bytes /= 4),
        TAKES,
    ),
    limit(
        "recovery share to 4096 bytes a tick",
        || changed(|config| config.volume.recovery.io.bytes = 4096),
        &[(End::Held, "volume attach: RecoveryLimits")],
    ),
    limit(
        "metadata commands 1 to 2",
        || changed(|config| config.volume.metadata_commands = 2),
        &[(End::Held, "volume attach: MaintenanceShort")],
    ),
    limit(
        "metadata retries 2 to 0",
        || changed(|config| config.volume.metadata_retries = 0),
        &[(End::Held, "volume attach: ZeroMetadataField")],
    ),
    limit(
        "read operations 4 to 8",
        || changed(|config| (config.volume.read_ops, config.volume.read_commands) = (8, 8)),
        &[(End::Held, "volume attach: ReadCommandsOutOfRange")],
    ),
    limit(
        "read ahead 0 to 1",
        || changed(|config| config.volume.read_ahead = 1),
        TAKES,
    ),
    limit(
        "lease limit 16 to 4",
        || changed(|config| config.lease_limit = 4),
        TAKES,
    ),
    limit(
        "object rights 8 to 2",
        || changed(|config| config.object_rights = 2),
        TAKES,
    ),
    limit(
        "engine budget to a quarter",
        || changed(|config| config.engine_budget /= 4),
        TAKES,
    ),
    limit(
        "prefix 40 to 48",
        || {
            changed(|config| {
                config.volume.metadata_units = 48;
                config.volume.raw_bytes = raw(65, 48);
            })
        },
        &[(End::Held, "volume attach: NamedSlot")],
    ),
    limit(
        "prefix 40 to 36",
        || {
            changed(|config| {
                config.volume.metadata_units = 36;
                config.volume.raw_bytes = raw(65, 36);
            })
        },
        &[(End::Held, "volume attach: NamedSlot")],
    ),
    limit(
        "maintenance on",
        || {
            changed(|config| {
                config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
                    low_units: 8,
                    min_free_slots: 4,
                    retired_units: 2,
                });
            })
        },
        TAKES,
    ),
];

/// The storage of a tenure of two-unit bodies, then one storage for each changed limit, with the ends
/// [`sweep_limit`] reaches under it for seed 1 behind two earlier tenures. That storage holds 256 payload units
/// and a body cap one unit past one extent's payload.
const WIDE_LIMITS: &[Limit] = &[
    limit("wide same", crate::storage::warm_sim::wide_storage, TAKES),
    limit(
        "wide payload 256 to 65, body cap to 200",
        plain_storage,
        COLD_OR_TAKES,
    ),
    limit(
        "wide body cap to 200",
        || wide_changed(|config| config.body_cap = 200),
        COLD_OR_TAKES,
    ),
    limit(
        "wide body cap to 4096",
        || wide_changed(|config| config.body_cap = 4096),
        TAKES,
    ),
    limit(
        "wide chunk 8192 to 4096",
        || wide_changed(|config| config.volume.record.chunk_len = 4096),
        UNREADABLE,
    ),
    limit(
        "wide chunk 8192 to 16384",
        || wide_changed(|config| config.volume.record.chunk_len = 16384),
        UNREADABLE,
    ),
    limit(
        "wide block roots 0 to 1",
        || {
            wide_changed(|config| {
                config.volume.block_roots = 1;
                config.volume.alloc_search_words = SEARCH;
            })
        },
        TAKES,
    ),
];

/// The owner's restart over `store` and `media` under the storage `make` builds, and its answers to a GET of every
/// key.
fn restart_made(store: &Shared, media: &Media, make: Make) -> Opened {
    use crate::host::serve::loop_tests::staged_made_on;
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        staged_made_on(volume, registry, make, |staged| match staged {
            Err((exit, outcome)) => Opened::Short {
                exit: format!("{exit:?}"),
                outcome: format!("{outcome:?}"),
            },
            Ok(stage) => read_keys(stage),
        })
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// The fallback's answer behind a bring-up under the storage `make` builds, with the open's reason.
fn fallen_made(store: &Shared, media: &Media, make: Make) -> String {
    let registry = crate::host::recover_tests::own_holds();
    let ran = crate::sim::unwind::caught(|| {
        let world = (store, &registry, media);
        crate::host::fallback::tests::incarnation_made(world, make, |brought, _, _| match brought {
            Ok(_) => "Live".to_owned(),
            Err(unbrought) => {
                let reason = match &unbrought.custody {
                    Custody::Owner(owner) => owner.open_reason().to_string(),
                    Custody::Driver { .. } | Custody::Volume { .. } => "no owner".to_owned(),
                };
                let fallen = fall_back(
                    &HostGate::qualified(),
                    unbrought,
                    &mut crate::storage::store_tests::client(store),
                    &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
                );
                let answer = match fallen {
                    Fallback::Dropped(_) => "Dropped".to_owned(),
                    other => format!("{other:?}"),
                };
                format!("{answer} after {reason}")
            }
        })
    });
    ran.unwrap_or_else(|panic| format!("panicked at {panic}"))
}

/// How the GETs of one restart ended against the objects `state` holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Answers {
    /// GETs that returned the bytes the state holds for the key.
    hits: usize,
    /// GETs that returned other bytes, or bytes for a key the state does not hold.
    wrong: usize,
    /// GETs that missed an object the state holds.
    lost: usize,
    /// GETs that ended in an error.
    failed: usize,
    /// GETs that missed a key the state does not hold.
    absent: usize,
}

fn answers(served: &BTreeMap<u8, Got>, state: &Held) -> Answers {
    let mut answers = Answers::default();
    for (n, got) in served {
        match (got, state.get(n)) {
            (Got::Bytes(bytes), Some(held)) if bytes == held => answers.hits += 1,
            (Got::Bytes(_), _) => answers.wrong += 1,
            (Got::Missing, Some(_)) => answers.lost += 1,
            (Got::Missing, None) => answers.absent += 1,
            (Got::Other(_), _) => answers.failed += 1,
        }
    }
    answers
}

/// What [`sweep_limit`] found under one storage.
struct Limited {
    swept: Swept,
    /// For each end and trail, the count of cuts.
    ends: BTreeMap<(End, String), usize>,
    /// For each cut that ended [`End::Unreadable`]: the objects the load installed and the GETs' answers against
    /// the state behind the whole ledger.
    unreadable: Vec<(usize, Answers)>,
}

/// Cuts one warm tenure under the tenure's storage at every round, adds the tenure's clean stop, and judges the
/// owner's restart over each under the storage `make` builds. A restart that ends short of `Live` runs the
/// fallback under the same storage and restarts again, three incarnations at most. A first restart that reaches
/// `Live` must serve a durable prefix of the ledger, unless the GET of each object it installed ends in an error;
/// a `Live` behind a drop must serve nothing.
fn sweep_limit(seed: u64, prior: usize, shape: Shape, make: Make) -> Result<Limited, String> {
    let mut choices = Choices::of(seed);
    let mut held = warm_objects();
    let mut reached = Reached::default();
    let mut base = warm_volume_certified(0);
    for at in 0..prior {
        (base, _, _) = contained((seed, at), || {
            cycle(base, &mut held, &mut choices, &mut reached)
        })?;
    }
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let run = |cut| {
        let (choices, fills) = (&mut Choices(choices.0), &mut { reached.fills });
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            shape,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let mut lefts = (0..=whole.rounds - whole.first)
        .map(|offset| run(Some((offset, offset))))
        .collect::<Result<Vec<Left>, String>>()?;
    lefts.push(whole);
    let (mut lines, mut rows, mut ends) = (Vec::new(), Vec::new(), BTreeMap::new());
    let (mut marked, mut unreadable) = (0, Vec::new());
    for (at, left) in lefts.iter().enumerate() {
        let (store, media) = (copied_store(&left.store), copied_media(&left.media));
        let mut line = format!(
            "limit seed {seed} prior {prior} round {at} cut {}: ledger {} durable {}",
            left.cut,
            left.acked.len(),
            left.durable,
        );
        let (mut marks, mut served_prefix, mut tries) = (Vec::new(), None, 0);
        let mut trail = String::new();
        let end = loop {
            tries += 1;
            match restart_made(&store, &media, make) {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    let (prefix, judged) = judged(left, &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    served_prefix = prefix;
                    let state = state_after(&held, &left.acked, left.acked.len());
                    let read = answers(&served, &state);
                    let shown = read.hits + read.wrong;
                    if tries > 1 {
                        if shown > 0 {
                            marks.push(format!(
                                "COLD: the restart behind the drop answers {shown} GETs"
                            ));
                        }
                        break End::Cold;
                    }
                    let installed = installed.parse::<usize>().unwrap_or(usize::MAX);
                    if read.failed > 0 && read.failed == installed && shown == 0 {
                        line.push_str(&format!(" unreadable {installed} of {installed}"));
                        unreadable.push((installed, read));
                        break End::Unreadable;
                    }
                    marks.extend(judged);
                    break End::Warm;
                }
                Opened::Short { exit, outcome } => {
                    let answer = fallen_made(&store, &media, make);
                    line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer};"));
                    if tries == 1 {
                        trail = match outcome.as_str() {
                            "None" => format!("{exit} {outcome}; fallback {answer}"),
                            _ => format!("{outcome}; fallback {answer}"),
                        };
                    }
                    if tries == 3 {
                        break End::Held;
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                    break End::Panicked;
                }
            }
        };
        *ends.entry((end, trail)).or_default() += 1;
        if !marks.is_empty() {
            marked += 1;
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        lines.push(line);
        rows.push(Row {
            waiting: regions(&left.waiting),
            landed: String::new(),
            named: left.record.checkpoint.is_some(),
            ledger: left.acked.len(),
            prefix: served_prefix,
            covered: 0,
            marks,
        });
    }
    let cuts = lefts.len();
    let swept = Swept {
        lines,
        rows,
        cuts,
        marked,
    };
    Ok(Limited {
        swept,
        ends,
        unreadable,
    })
}

/// What two tenures under two storages left, as [`second`] read it.
struct Second {
    /// The objects that stood at the first tenure's stop.
    first: usize,
    /// The restart over the first tenure's stop under the second storage, then under the first.
    over_first: (Answers, Answers),
    /// The checkpoints the second tenure published.
    publications: u64,
    /// The objects that stood at the second tenure's stop, and those of them the second tenure did not write.
    next: (usize, usize),
    /// The restart over the second tenure's stop under the second storage, then under the first.
    over_next: (Answers, Answers),
}

/// One tenure under the tenure's storage to its clean stop, then a second tenure over what it left under the
/// storage `make` builds, to its clean stop behind a published checkpoint. A restart under each of the two
/// storages reads every key over each stop.
fn second(seed: u64, make: Make) -> Result<Second, String> {
    let mut choices = Choices::of(seed);
    let held = warm_objects();
    let mut fills = 0;
    let base = warm_volume_certified(0);
    let first = tenure(
        (copied_store(&base.0), copied_media(&base.1)),
        &held,
        &mut choices,
        &mut fills,
        PLAIN,
        &Start::Owner,
        None,
    )?;
    let after_first = state_after(&held, &first.acked, first.acked.len());
    let read = |left: &Left, make, state: &Held| match restart_made(&left.store, &left.media, make)
    {
        Opened::Live { served, .. } => Ok(answers(&served, state)),
        other => Err(format!("the restart ended {other:?}")),
    };
    let over_first = (
        read(&first, make, &after_first)?,
        read(&first, plain_storage, &after_first)?,
    );
    let next = made(make, || {
        tenure(
            (copied_store(&first.store), copied_media(&first.media)),
            &after_first,
            &mut choices,
            &mut fills,
            PLAIN,
            &Start::Owner,
            None,
        )
    })?;
    let after_next = state_after(&after_first, &next.acked, next.acked.len());
    let written = |n: &u8| {
        let names = |mutation: &Mutation| match mutation {
            Mutation::Fill(of, _) | Mutation::Invalidate(of) => of == n,
        };
        next.acked.iter().any(names)
    };
    let kept = after_next.keys().filter(|n| !written(n)).count();
    let over_next = (
        read(&next, make, &after_next)?,
        read(&next, plain_storage, &after_next)?,
    );
    Ok(Second {
        first: after_first.len(),
        over_first,
        publications: next.publications,
        next: (after_next.len(), kept),
        over_next,
    })
}

/// Sweeps `limit` and asserts that every cut ended as one of the limit's stated ends, that each stated end was
/// reached, and that no cut was marked.
fn stated(limit: &Limit, shape: Shape, (seed, prior): (u64, usize)) -> Limited {
    let name = limit.name;
    let limited = sweep_limit(seed, prior, shape, limit.make)
        .unwrap_or_else(|failure| panic!("{name}: {failure}"));
    let lines = || limited.swept.lines.join("\n");
    for ((end, trail), count) in &limited.ends {
        let listed =
            (limit.ends.iter()).any(|(stated, part)| stated == end && trail.contains(part));
        assert!(
            listed,
            "{name}: {count} cuts ended {end:?} behind {trail:?}\n{}",
            lines()
        );
    }
    for (stated, part) in limit.ends {
        let reached =
            (limited.ends.keys()).any(|(end, trail)| end == stated && trail.contains(part));
        assert!(
            reached,
            "{name}: no cut ended {stated:?} behind {part:?}\n{}",
            lines()
        );
    }
    unmarked(name, &limited.swept);
    limited
}

#[test]
fn a_restart_under_each_changed_limit_ends_as_the_limit_s_row_states() {
    for limit in LIMITS {
        stated(limit, PLAIN, (5, 1));
    }
    let wide = Shape {
        body: 6000,
        ..PLAIN
    };
    for limit in WIDE_LIMITS {
        stated(limit, wide, (1, 2));
    }
}

#[test]
fn a_restart_under_another_chunk_length_opens_warm_and_no_installed_object_reads() {
    let chunked = |limit: &&Limit| limit.name.contains("chunk");
    let (mut cuts, mut objects) = (0, 0);
    for limit in LIMITS.iter().filter(chunked) {
        for seed in 1..=3 {
            let limited = stated(limit, PLAIN, (seed, 1));
            assert_eq!(
                limited.unreadable.len(),
                limited.swept.cuts,
                "{}: every cut opens warm with no object that reads",
                limit.name
            );
            for (installed, read) in &limited.unreadable {
                assert!(
                    *installed > 0,
                    "{}: the load installed no object",
                    limit.name
                );
                assert_eq!(
                    (read.failed, read.hits, read.wrong),
                    (*installed, 0, 0),
                    "{}: {read:?}",
                    limit.name
                );
                objects += installed;
            }
            cuts += limited.swept.cuts;
        }
    }
    assert!(
        cuts >= 200 && objects >= 1000,
        "{cuts} cuts, {objects} objects"
    );
}

#[test]
fn objects_of_two_chunk_lengths_stand_in_one_checkpoint_and_each_restart_reads_those_of_its_own() {
    let limit = (LIMITS.iter())
        .find(|limit| limit.name == "chunk 8192 to 4096")
        .expect("the limit's row");
    for seed in 1..=3 {
        let second =
            second(seed, limit.make).unwrap_or_else(|failure| panic!("seed {seed}: {failure}"));
        let none = Answers::default();
        let (changed, same) = second.over_first;
        let absent = KEYS.count() - second.first;
        assert_eq!(
            changed,
            Answers {
                failed: second.first,
                absent,
                ..none
            },
            "seed {seed}: under the other chunk length no object of the first tenure reads"
        );
        assert_eq!(
            same,
            Answers {
                hits: second.first,
                absent,
                ..none
            },
            "seed {seed}: under its own chunk length each object of the first tenure reads"
        );
        assert!(
            second.publications > 0,
            "seed {seed}: the second tenure published no checkpoint"
        );
        let (stood, kept) = second.next;
        assert!(
            kept > 0 && kept < stood,
            "seed {seed}: {kept} of {stood} objects are the first tenure's"
        );
        let absent = KEYS.count() - stood;
        let (changed, same) = second.over_next;
        assert_eq!(
            changed,
            Answers {
                hits: stood - kept,
                failed: kept,
                absent,
                ..none
            },
            "seed {seed}: the second tenure's chunk length reads its own objects and no kept one"
        );
        assert_eq!(
            same,
            Answers {
                hits: kept,
                failed: stood - kept,
                absent,
                ..none
            },
            "seed {seed}: the first tenure's chunk length reads the kept objects and no later one"
        );
    }
}

#[test]
fn control_a_fallback_that_reads_the_refusal_variant_reopens_cold_under_a_narrower_clock_width() {
    use crate::host::fallback::{PLANT, Plant};
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PLANT.with(|cell| cell.set(None));
        }
    }
    let limit = (LIMITS.iter())
        .find(|limit| limit.name == "clock width 4 ms to 1 ms")
        .expect("the limit's row");
    let held = stated(limit, PLAIN, (5, 1));
    let _cleared = Cleared;
    PLANT.with(|cell| cell.set(Some(Plant::ReadsVariant)));
    let planted = sweep_limit(5, 1, PLAIN, limit.make).expect("the planted sweep");
    let cold = |end: &(End, String)| end.0 == End::Cold;
    assert!(
        planted.ends.keys().all(cold) && planted.swept.cuts == held.swept.cuts,
        "{:?}",
        planted.ends
    );
}

/// A storage of the tenure's shape whose two index shards hold six keys each, under the fixture's index key pair.
fn tight() -> Storage<TestPlatform> {
    crate::storage::warm_sim::storage_of(64, [6, 6])
}

/// [`tight`] under another index key pair, as a process has that draws its own pair at its start.
fn tight_rekeyed() -> Storage<TestPlatform> {
    let mut storage = tight();
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(
        0x9e37_79b9_7f4a_7c03,
        0x0000_1600_0000_2563,
    ));
    storage
}

#[test]
fn a_restart_under_the_same_limits_and_another_index_key_pair_holds_where_a_shard_overfills() {
    let same = made(tight, || sweep_limit(6, 0, PLAIN, tight)).expect("the sweep under one pair");
    let warm = (End::Warm, String::new());
    assert_eq!(
        same.ends.get(&warm),
        Some(&same.swept.cuts),
        "under the tenure's own pair every cut opens warm: {:?}",
        same.ends
    );
    unmarked("one pair", &same.swept);
    let rekeyed = made(tight, || sweep_limit(6, 0, PLAIN, tight_rekeyed))
        .expect("the sweep under another pair");
    let held = |(end, trail): &(End, String)| {
        *end == End::Held && trail.contains("fallback Held(Cause) after LoadRefusal::Limits")
    };
    let holds: usize = (rekeyed.ends.iter())
        .filter(|(end, _)| held(end))
        .map(|(_, count)| count)
        .sum();
    let warms = rekeyed.ends.get(&warm).copied().unwrap_or(0);
    assert!(
        holds > 0 && warms > 0 && holds + warms == rekeyed.swept.cuts,
        "{holds} cuts held and {warms} opened warm of {}: {:?}",
        rekeyed.swept.cuts,
        rekeyed.ends
    );
    assert_eq!(rekeyed.swept.cuts, same.swept.cuts);
    unmarked("another pair", &rekeyed.swept);
}

/// The named standby's takeover of the volume, its tenure under the storage `make` builds, and that tenure's
/// answers to a GET of every key.
fn taken_over_made(store: &Shared, media: &Media, make: Make) -> Opened {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::{staged_restart_made_as, take_over};
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        staged_restart_made_as(Identity::standby(), (volume, registry), make, read_keys)
    });
    ran.unwrap_or_else(Opened::Panicked)
}

/// Cuts one warm tenure under the tenure's storage at every round and has the named standby take the volume over
/// behind each cut under the storage `make` builds. For each cut: the objects the standby's load installed and its
/// GETs' answers against the state behind the whole ledger, in which a hit of an object of an earlier prefix
/// counts as other bytes.
fn sweep_takeover(seed: u64, make: Make) -> Result<Vec<(usize, Answers)>, String> {
    let held = warm_objects();
    let base = warm_volume_certified(0);
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let run = |cut| {
        let (choices, fills) = (&mut Choices::of(seed), &mut 0);
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            PLAIN,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let mut reads = Vec::new();
    for offset in 0..=whole.rounds - whole.first {
        let left = run(Some((offset, offset)))?;
        let state = state_after(&held, &left.acked, left.acked.len());
        match taken_over_made(&left.store, &left.media, make) {
            Opened::Live {
                installed, served, ..
            } => {
                let installed = installed
                    .parse::<usize>()
                    .map_err(|_| format!("round {offset}: installed {installed}"))?;
                reads.push((installed, answers(&served, &state)));
            }
            other => return Err(format!("round {offset}: the takeover ended {other:?}")),
        }
    }
    Ok(reads)
}

#[test]
fn a_takeover_under_another_chunk_length_opens_warm_and_no_installed_object_reads() {
    let row = |name: &str| {
        let limit = LIMITS.iter().find(|limit| limit.name == name);
        limit.expect("the limit's row").make
    };
    let (mut cuts, mut objects) = (0, 0);
    for seed in 1..=3 {
        let same = sweep_takeover(seed, plain_storage)
            .unwrap_or_else(|failure| panic!("seed {seed}: {failure}"));
        let read = |(installed, read): &(usize, Answers)| {
            *installed > 0 && (read.hits + read.wrong, read.failed) == (*installed, 0)
        };
        assert!(
            !same.is_empty() && same.iter().all(read),
            "seed {seed}: under the tenure's chunk length the standby returns each installed object's bytes: {same:?}"
        );
        for name in ["chunk 8192 to 4096", "chunk 8192 to 16384"] {
            let other = sweep_takeover(seed, row(name))
                .unwrap_or_else(|failure| panic!("{name}: seed {seed}: {failure}"));
            let failed = |(installed, read): &(usize, Answers)| {
                *installed > 0 && (read.hits + read.wrong, read.failed) == (0, *installed)
            };
            assert!(
                other.len() == same.len() && other.iter().all(failed),
                "{name}: seed {seed}: the standby reads no installed object: {other:?}"
            );
            cuts += other.len();
            objects += other.iter().map(|(installed, _)| installed).sum::<usize>();
        }
    }
    assert!(
        cuts >= 200 && objects >= 800,
        "{cuts} cuts, {objects} objects"
    );
}
