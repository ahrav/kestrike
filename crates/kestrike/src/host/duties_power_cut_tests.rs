//! A sweep cuts power at the start of each round of one serving tenure and judges what a restart behind the cut
//! serves against the tenure's ledger of acknowledged mutations. A cut's line carries the name of each rule its
//! tenure or its restart breaks:
//!
//! - PREFIX: the restart serves exactly the objects that stand after some prefix of the ledger.
//! - PENDING: the restart serves only FILLs published by the cut.
//! - DURABLE: that prefix is at least as long as the ledger was at the last turn that found the suffix log idle
//!   under a store record that holds the tenure's suffix.
//! - BYTES: each served object holds exactly the bytes that the object's FILL wrote.
//! - GET: each GET completes, or answers missing with zero bytes.
//! - COVERED: an object whose INVALIDATE the tenure acknowledged behind its coverage page reads missing.
//! - OPENS: the restart reaches `Live`.
//! - FELL: the fallback that runs on a restart short of `Live` drops the checkpoint.
//! - HELD: behind that drop the next restart reaches `Live`.
//! - PATH: a restart that reaches `Live` reads the store's shard record, and opens warm where that record names a
//!   checkpoint and cold where its `checkpoint` is `None`.
//! - PANIC: each restart runs to its return.
//! - SERVED: behind a cut inside a warm restart the next restart serves the volume's objects with their bytes, and
//!   behind a cut inside a cold open it answers every GET missing.
//! - ENDED: each tenure of a chain runs to its cut, or to its clean stop ahead of the cut's round.
//! - RETURNED: a displaced owner's restart behind a takeover ends short of `Live`.
//! - UNDEPOSED: that restart ends `Deposed`.
//! - WROTE: that restart leaves the store's commits, the media bytes, the reservation table and the count of
//!   reservation commands as it found them.
//! - SECOND: the standby's tenure behind the displaced owner's restart serves the set its first tenure served.
//! - STALE: a restart over an older image of the media serves at least the certified prefix, the ledger's length at
//!   the last idle turn whose store record certified the log's durable end.
//! - COLD: a restart behind the fallback's drop answers every GET missing.
//! - KEPT: a restart behind the fallback's drop reads a shard record whose `checkpoint` is `None`.
//! - OLDER: a restart over an earlier tenure's image serves a prefix of the cut tenure's ledger.
//! - THIRD: if the restart reaches `Live`, a third start from its resulting image serves exactly the objects the
//!   restart served.

use std::collections::BTreeMap;

use super::*;
use crate::failover::evidence::Registrant;
use crate::failover::records::Reach;
use crate::host::fallback::{Fallback, fall_back};
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{
    TRUSTED, staged_fresh, staged_over_on, staged_reading_on, staged_restart_as,
    staged_restart_as_on, staged_short_on, staged_single_reach,
};
use crate::storage::device::BlockWrite;
use crate::storage::device::Operation;
use crate::storage::device::sim::Captured;
use crate::storage::gate_fixture::Control;
use crate::storage::volume_fixture::{MAINTENANCE_LEN, OneBlock, Unit};
use crate::storage::warm_sim::{ReplayPlant, on_case_threads};
use crate::storage::{IO_UNIT, LoadRefusal, OpenReason, SECTOR};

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

/// How many changes of the ledger the tenure's journal blocks hold at a cut. A change counts where each of its blocks
/// lies below the count's end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct InBlocks {
    /// Below the log's durable end as the tenure last read it.
    read: usize,
    /// Below the first block, from that durable end on, that does not stand whole on the medium of the cut. A restart
    /// owes these changes, whether or not the tenure saw their blocks complete.
    whole: usize,
    /// Whether `whole` counts a change that `read` does not, and the last such change is an INVALIDATE whose block the
    /// cut itself landed: a block that stood on the medium ahead of the cut is no credit of the cut's.
    removed: bool,
}

/// The state a tenure left at its cut, or at its clean stop when it ran uncut.
struct Left {
    store: Shared,
    media: Media,
    acked: Vec<Mutation>,
    passes: PassNotes,
    pending: Option<(u8, Vec<u8>)>,
    durable: usize,
    /// The changes that blocks of the log hold, also where the log was not idle. A cut over an empty ledger gives counts
    /// of 0, also ahead of the first reading of the log. `None` where the last reading of the log or the log's end
    /// behind a change is missing, and for a tenure that no cut ended.
    held: Option<InBlocks>,
    certified: usize,
    waiting: Vec<(u64, u64)>,
    landed: Vec<u64>,
    image: Vec<u8>,
    rounds: u64,
    first: u64,
    window: u64,
    released: usize,
    publications: u64,
    record: ShardRecord,
    publishes: Vec<Asked>,
    /// The reads that the device held and that had moved no byte, each by its first byte and its length.
    reads: Vec<(u64, u64)>,
    /// What the turn had done ahead of a cut inside it.
    within: Within,
    covers: Vec<u8>,
    covers_acked: Vec<u8>,
    paged: Vec<u8>,
    queued: usize,
    table: (Vec<Registrant>, u8),
    refused: u64,
    cut: bool,
    ended: Option<Exit>,
    first_ack: Option<u64>,
    own: Option<(u64, u64)>,
    notes: later_walk_tests::Notes,
}

/// A defect a control plants behind a cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Planted {
    Replay(ReplayPlant),
    Restart(crate::failover::restart::tests::Plant),
    Probe(usize),
    Write,
    Table,
    Capture,
    Delayed,
    Prompt,
    Kept,
    Unreadable,
    Overflow,
    Ends(u64),
    DurableBlock,
    Payload,
    Pages,
    Unenrolled,
    Pending,
    Unnamed,
    Named,
    Relabelled,
    Reached,
    Unread,
    Incomplete,
    Hasty,
    Impatient,
    Unheld,
    Stopped,
    Blocked,
    Unwound,
    Turn,
}

thread_local! {
    static PLANTED: Cell<Option<Planted>> = const { Cell::new(None) };
}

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

fn harm_media(media: &Media, own: Option<(u64, u64)>) {
    let mut media = media.borrow_mut();
    match PLANTED.get() {
        Some(Planted::DurableBlock) => {
            if let Some((start, durable)) = own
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
        _ => {}
    }
}

fn damage(left: &Left) {
    match PLANTED.get() {
        Some(Planted::DurableBlock | Planted::Payload) => harm_media(&left.media, left.own),
        Some(plant @ (Planted::Delayed | Planted::Prompt)) => {
            use crate::failover::records::Record;
            use crate::storage::store::{Store, Write};
            let key = Key::Shard(shard());
            let item = (left.store.0.borrow().current(&key).cloned())
                .expect("the store holds the shard record");
            let record = ShardRecord::decode(&item.value).expect("the shard record decodes");
            let dropped = ShardRecord {
                checkpoint: None,
                cut: 0,
                ancestry: Default::default(),
                ..record
            };
            if plant == Planted::Delayed {
                left.store.schedule(Arm::Delay);
            }
            let write = Write::Exact {
                expect: item.version,
                value: dropped.encode(),
            };
            let _ = left.store.clone().write(&key, &write);
            assert!(
                stored_record(&left.store).checkpoint.is_some(),
                "the delayed drop committed ahead of the restart"
            );
        }
        Some(Planted::Pages) => first_pages(&left.store),
        Some(
            Planted::Replay(_)
            | Planted::Restart(_)
            | Planted::Probe(_)
            | Planted::Write
            | Planted::Table
            | Planted::Capture
            | Planted::Kept
            | Planted::Unreadable
            | Planted::Overflow
            | Planted::Ends(_)
            | Planted::Unenrolled
            | Planted::Pending
            | Planted::Unnamed
            | Planted::Named
            | Planted::Relabelled
            | Planted::Reached
            | Planted::Unread
            | Planted::Incomplete
            | Planted::Hasty
            | Planted::Impatient
            | Planted::Unheld
            | Planted::Stopped
            | Planted::Blocked
            | Planted::Unwound
            | Planted::Turn,
        )
        | None => {}
    }
}

fn first_pages(store: &Shared) {
    use crate::storage::store::Store;
    use crate::storage::store::sim::SimStore;
    let held = store.0.borrow().clone();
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
    *store.0.borrow_mut() = rebuilt;
}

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

#[derive(Clone, Debug)]
enum Start {
    Owner,
    Fresh,
    Table(Vec<Registrant>, u8),
    Single(Kind),
}

fn table_of(registry: &Control) -> (Vec<Registrant>, u8) {
    let registry = registry.borrow();
    (registry.entries.clone(), registry.rtype)
}

fn registry_of(start: &Start) -> Control {
    match start {
        Start::Owner | Start::Fresh | Start::Single(_) => crate::host::recover_tests::own_holds(),
        Start::Table(entries, rtype) => {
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

type Make = fn() -> Storage<TestPlatform>;

thread_local! {
    static MADE: Cell<Option<(Make, Make)>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wrote {
    Earlier,
    Adopted,
    Writer,
    Returned,
}

fn made<R>((tenure, restart): (Make, Make), wrote: Wrote, body: impl FnOnce() -> R) -> R {
    use crate::storage::READER_CAPTURE;
    use crate::storage::warm_sim::STATES_PAIR;
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            MADE.set(None);
            STATES_PAIR.set(false);
            READER_CAPTURE.set(false);
        }
    }
    let _cleared = Cleared;
    MADE.set(Some((tenure, restart)));
    STATES_PAIR.set(matches!(wrote, Wrote::Writer | Wrote::Returned));
    READER_CAPTURE.set(matches!(wrote, Wrote::Earlier | Wrote::Returned));
    body()
}

fn storage_of(wide: bool) -> fn() -> Storage<TestPlatform> {
    match wide {
        true => crate::storage::warm_sim::wide_storage,
        false => plain_storage,
    }
}

#[derive(Clone, Copy, Debug)]
struct Shape {
    body: usize,
    cover: bool,
    takeover: bool,
    returned: bool,
    faults: Option<u64>,
    replace: bool,
    least: usize,
    flush_ns: Option<u64>,
    window: Option<(usize, u64)>,
    closing: bool,
    periodic: bool,
    ahead: bool,
    once: bool,
    late: Option<u64>,
    sealing: bool,
    blocks: bool,
    thrice: bool,
    /// `Some(slots)` has a pass of the tenure visit `slots` slots a turn and fills [`Left::notes`].
    walk: Option<u32>,
    /// A covered tenure removes under no coverage page until its Publish of this number.
    paged_from: u64,
    /// `Some` moves the cut from the start of its round to this place inside the duties' turn of the round. A turn that
    /// does not come to the place leaves the tenure uncut.
    instant: Option<Instant>,
}

impl Shape {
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
    replace: false,
    least: 0,
    flush_ns: None,
    window: None,
    closing: false,
    periodic: false,
    ahead: false,
    once: false,
    late: None,
    sealing: false,
    blocks: false,
    thrice: false,
    walk: None,
    paged_from: 0,
    instant: None,
};

const GROWN: Shape = Shape {
    replace: true,
    least: 64,
    flush_ns: Some(8_000_000),
    window: Some((60, 8)),
    once: true,
    ..PLAIN
};

const GROWN_SEED: u64 = 6;

const GROWN_DRAWS: u64 = 8;

fn sized(n: u8, fill: u64, body: usize) -> Vec<u8> {
    let mut bytes = vec![0xa5; body];
    bytes[1..9].copy_from_slice(&fill.to_le_bytes());
    for (at, byte) in bytes.iter_mut().enumerate().skip(9) {
        *byte = (at as u8) ^ n ^ (fill as u8);
    }
    [&object_key(n)[..4], &bytes[..]].concat()
}

fn fill_sized<'w, D: crate::storage::Disk>(
    owner: &mut TestOwner<'w, D>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (n, payload): (u8, &[u8]),
) -> Option<Result<(), FillPublishError>> {
    if filling.is_none() {
        let fill = try_reserve_at(storage, &object_key(n), 4, payload.len() - 4)?;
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
    Some(owner.publish_fill(fill, u64::MAX, 2, &mut budget).map(drop))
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

pub(in crate::host::duties) fn copied_store(store: &Shared) -> Shared {
    Shared(Rc::new(RefCell::new(store.0.borrow().clone())))
}

fn stored_record(store: &Shared) -> ShardRecord {
    use crate::failover::records::Record;
    let store = store.0.borrow();
    let item = (store.current(&Key::Shard(shard()))).expect("the store holds the shard record");
    ShardRecord::decode(&item.value).expect("the shard record decodes")
}

fn object_under(key: &[u8; 32]) -> Option<u8> {
    let mut keys = KEYS;
    keys.find(|n| object_key(*n) == *key)
}

fn covered_by(acknowledged: &[crate::storage::page_coverage::Entry]) -> Vec<u8> {
    let objects = acknowledged.iter().map(|(key, _)| object_under(key));
    objects.flatten().collect()
}

/// `paged_in` returns the objects with an entry in `store`'s coverage pages and every object of a saturated page.
fn paged_in(store: &Shared) -> Vec<u8> {
    use crate::failover::records::{CoveragePage, Record};
    use crate::storage::page_coverage::{decode_entries, page_of};
    let pages = stored_record(store).pages;
    let store = store.0.borrow();
    let page_at = |at: u16| {
        let item = store.current(&Key::Page(shard(), at))?;
        Some(CoveragePage::decode(&item.value).expect("a stored coverage page decodes"))
    };
    let mut paged = Vec::new();
    for (at, page) in (0..pages.get()).filter_map(|at| page_at(at).map(|page| (at, page))) {
        let entries = decode_entries(&page.entries).expect("a stored page's entries decode");
        paged.extend(covered_by(&entries));
        let on_page = |n: &u8| page.saturated && page_of(&object_key(*n), pages) == at;
        paged.extend(KEYS.filter(on_page));
    }
    paged
}

/// A write of the shard record that names another checkpoint than the record did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    from: Option<NamedCheckpoint>,
    to: NamedCheckpoint,
    /// The arm that the store was given for the write.
    arm: Option<Arm>,
    /// The record's version ahead of the write and behind it.
    versions: (Version, Version),
    /// Whether a version of the record is this request's own write.
    took: bool,
    answer: Option<crate::storage::store::Outcome>,
}

impl Asked {
    /// Whether the store answered nothing known, by the timeout that was drawn, and the write had the effect that `commit`
    /// says: the record's version rose by one and is this request's own, or it stayed and the request committed none.
    fn timed_out(&self, commit: bool) -> bool {
        let (ahead, behind) = self.versions;
        let expected = match commit {
            true => ahead.next(),
            false => Some(ahead),
        };
        self.arm == Some(Arm::Timeout { commit })
            && self.answer == Some(crate::storage::store::Outcome::Unknown)
            && expected == Some(behind)
            && self.took == commit
    }
}

fn stored_version(store: &Shared) -> Version {
    let store = store.0.borrow();
    let item = store.current(&Key::Shard(shard()));
    item.expect("the store holds the shard record").version
}

/// Whether the last request that `store` received wrote a version of the shard record.
fn last_request_took(store: &Shared) -> bool {
    let store = store.0.borrow();
    let mut writers = (0..).map_while(|at| store.writer(&Key::Shard(shard()), at));
    writers.any(|serial| serial == store.received())
}

/// The shard record that stands in `store` and the one that `write` puts in its place, where it writes that record and
/// not another shard's.
fn rewrites(
    store: &Shared,
    key: &Key,
    write: &crate::storage::store::Write,
) -> Option<(ShardRecord, ShardRecord)> {
    use crate::failover::records::Record;
    use crate::storage::store::Write;
    let Write::Exact { value, .. } = write else {
        return None;
    };
    (*key == Key::Shard(shard())).then(|| {
        let next = ShardRecord::decode(value).expect("a written shard record decodes");
        (stored_record(store), next)
    })
}

/// Whether `next` keeps the record's last suffix and its checkpoint and moves that suffix's certified or reserved end.
fn moves_an_end(stood: &ShardRecord, next: &ShardRecord) -> bool {
    let last = |record: &ShardRecord| record.ancestry.as_slice().last().copied();
    let moved = last(stood).zip(last(next)).is_some_and(|(from, to)| {
        from.session == to.session && (from.certified, from.end) != (to.certified, to.end)
    });
    moved && stood.checkpoint == next.checkpoint
}

struct Faulty {
    inner: Shared,
    arms: Option<Choices>,
    publishes: Rc<RefCell<Vec<Asked>>>,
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
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let mut drawn = None;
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
            drawn = Some(arm);
            self.inner.schedule(arm);
        }
        let Some((stood, next)) = rewrites(&self.inner, key, write) else {
            return self.inner.write(key, write);
        };
        let Some(to) = (next.checkpoint).filter(|to| stood.checkpoint != Some(*to)) else {
            let outcome = self.inner.write(key, write);
            let committed = matches!(outcome, crate::storage::store::Outcome::Committed(_));
            if committed && moves_an_end(&stood, &next) {
                stepping();
            }
            return outcome;
        };
        let version = stored_version(&self.inner);
        self.publishes.borrow_mut().push(Asked {
            from: stood.checkpoint,
            to,
            arm: drawn,
            versions: (version, version),
            took: false,
            answer: None,
        });
        // The two sides of this call are the two instants at a Publish. The inline lane runs the Publish inside the turn
        // that submits it. `Inline::defer` is not used: a deferred Publish runs between two turns.
        reached(Instant::AheadOfPublish);
        let outcome = self.inner.write(key, write);
        if let Some(asked) = self.publishes.borrow_mut().last_mut() {
            asked.versions.1 = stored_version(&self.inner);
            asked.took = last_request_took(&self.inner);
            asked.answer = Some(outcome);
        }
        reached(Instant::BehindPublish);
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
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

pub(in crate::host::duties) fn copied_media(media: &Media) -> Media {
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

struct Run<'r> {
    start: &'r Held,
    choices: &'r mut Choices,
    fills: &'r mut u64,
    shape: Shape,
    acquire: &'r Start,
    cut: Option<(u64, u64)>,
    taken: Rc<RefCell<Option<Left>>>,
}

thread_local! {
    static POOL: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static AHEAD: Cell<u32> = const { Cell::new(0) };
}

fn pooled<R>(run: impl FnOnce() -> R) -> (R, (u64, u64)) {
    POOL.set((0, 0));
    let ran = run();
    (ran, POOL.get())
}

fn slow_journal(control: &crate::storage::device::sim::SimControl, now: u64, late_us: u64) {
    use crate::host::serve::loop_tests::journal_units;
    use crate::storage::device::sim::Stage as Ready;
    control.advance_to(now);
    let journal = journal_units(&layout());
    let ready = control.ready(Ready::Execute);
    let candidates = control.candidates(Ready::Execute);
    for (token, candidate) in ready.into_iter().zip(candidates) {
        let [.., write, _, _, high, mid, low] = candidate.0;
        let unit = u64::from(u32::from_be_bytes([0, high, mid, low]));
        if write == 1 && journal.contains(&unit) {
            let _ = control.try_delay(token, now + late_us);
        }
    }
}

fn landed_by_blocks(
    control: &crate::storage::device::sim::SimControl,
    media: &Media,
    waiting: &[(u64, u64)],
    (seed, turn): (u64, u64),
    due: u64,
) -> Vec<u64> {
    use crate::storage::seeded::SplitMix64;
    let before = copied_media(media);
    control.advance_to(due);
    for _ in 0..8 {
        control.tick(64);
    }
    let unmoved = |held: &crate::storage::device::sim::HeldCommand| {
        held.operation == Operation::Write && !held.moved
    };
    assert!(
        !control.held().iter().any(unmoved),
        "premise: each waiting write moved its bytes ahead of the cut"
    );
    let mut landed = Vec::new();
    {
        let (old, mut new) = (before.borrow(), media.borrow_mut());
        for &(unit, units) in waiting {
            for at in unit..unit + units {
                let span = at as usize * IO_UNIT..(at as usize + 1) * IO_UNIT;
                let drawn = seed ^ turn.rotate_left(17) ^ at.wrapping_mul(0x9e37_79b9_7f4a_7c15);
                if SplitMix64::new(drawn).below(2) == 0 {
                    new[span.clone()].copy_from_slice(&old[span]);
                } else if new[span.clone()] != old[span] {
                    landed.push(at);
                }
            }
        }
    }
    let _ = control.cut(seed);
    landed.sort_unstable();
    landed
}

/// Whether the last of the changes `gained` is an INVALIDATE whose block is one of the units that a cut `landed`. `ends`
/// holds the log's end behind each of the changes.
fn landed_removal(gained: &[Mutation], ends: &[u64], landed: &[u64]) -> bool {
    let (Some(Mutation::Invalidate(_)), Some(end)) = (gained.last(), ends.last()) else {
        return false;
    };
    let unit = crate::storage::warm_sim::block_unit(end - 1);
    landed.contains(&u64::from(unit))
}

/// What a power cut leaves in the store and on the device.
struct CutVolume {
    store: Shared,
    media: Media,
    /// The Publishes that the store was asked for by the cut. One whose write the cut stands ahead of has no reply.
    publishes: Vec<Asked>,
    image: Vec<u8>,
    waiting: Vec<(u64, u64)>,
    landed: Vec<u64>,
    reads: Vec<(u64, u64)>,
    released: usize,
}

/// Cuts the power in round `turn`. The draw `seed` says which waiting writes land, and an odd one releases the writes
/// that the store parked.
fn cut_power(
    (store, media): (&Shared, &Media),
    publishes: &RefCell<Vec<Asked>>,
    control: &crate::storage::device::sim::SimControl,
    shape: Shape,
    (turn, seed): (u64, u64),
) -> Result<CutVolume, String> {
    let waiting = waiting_on(control)?;
    let events = control.capture().events;
    let reads = (control.held().iter())
        .filter(|held| held.operation == Operation::Read && !held.moved)
        .map(|held| {
            let lost = || {
                format!(
                    "the capture holds no submit of the held read {}",
                    held.ordinal
                )
            };
            submitted_bytes(&events, held.ordinal).ok_or_else(lost)
        })
        .collect::<Result<_, _>>()?;
    let mut landed: Vec<u64> = match shape.blocks {
        true => {
            let due = turn * ROUND_US + shape.late.unwrap_or(0) + 1;
            landed_by_blocks(control, media, &waiting, (seed, turn), due)
        }
        false => (control.cut(seed).sectors.iter())
            .map(|sector| sector / IO_UNIT as u64)
            .collect(),
    };
    landed.dedup();
    let kept = copied_store(store);
    kept.0.borrow_mut().unschedule();
    let released = match seed & 1 {
        1 => kept.release().len(),
        _ => 0,
    };
    Ok(CutVolume {
        store: kept,
        media: copied_media(media),
        publishes: publishes.borrow().clone(),
        image: image_of(media, &waiting),
        waiting,
        landed,
        reads,
        released,
    })
}

fn rewritten(control: &crate::storage::device::sim::SimControl) -> u64 {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every write");
    let payload = layout().units * IO_UNIT as u64;
    let mut starts: Vec<u64> =
        crate::storage::owner_fixture::captured_writes_from(&capture, payload)
            .map(|(_, device)| device.start())
            .collect();
    let writes = starts.len();
    starts.sort_unstable();
    starts.dedup();
    (writes - starts.len()) as u64
}

fn tenure(
    volume: (Shared, Media),
    start: &Held,
    choices: &mut Choices,
    fills: &mut u64,
    shape: Shape,
    acquire: &Start,
    cut: Option<(u64, u64)>,
) -> Result<Left, String> {
    tenure_or_cut(volume, start, choices, fills, shape, acquire, cut)
        .map_err(|(failure, _)| failure)
}

fn tenure_or_cut(
    volume: (Shared, Media),
    start: &Held,
    choices: &mut Choices,
    fills: &mut u64,
    shape: Shape,
    acquire: &Start,
    cut: Option<(u64, u64)>,
) -> Result<Left, (String, bool)> {
    let identity = crate::host::recover_tests::Identity::owner();
    let registry = registry_of(acquire);
    let left = Rc::new(RefCell::new(None::<Left>));
    let taken = Rc::clone(&left);
    let before = stored_record(&volume.0);
    let run = Run {
        start,
        choices,
        fills,
        shape,
        acquire,
        cut,
        taken,
    };
    let _reserve = super::plan_reserve_in_small();
    let ran = crate::sim::unwind::caught(|| {
        fn served<D: crate::storage::Disk>(
            mut stage: Stage<'_, D>,
            run: Run<'_>,
        ) -> Result<Option<Left>, String> {
            let Run {
                start,
                choices,
                fills,
                shape,
                acquire,
                cut,
                taken,
            } = run;
            let identity = crate::host::recover_tests::Identity::owner();
            if shape.once {
                stage.rounds.write_once(&layout());
            }
            if PLANTED.get() == Some(Planted::Overflow) {
                stage.rounds.control.set_capture_bound(0);
            }
            let publishes = Rc::<RefCell<Vec<Asked>>>::default();
            let faulty = Faulty {
                inner: stage.store.clone(),
                arms: shape.faults.map(Choices::of),
                publishes: Rc::clone(&publishes),
            };
            let policy = policy_every(1_000_000);
            let policy = match shape.walk {
                Some(slots) => policy.walking(slots).expect("a walk of one slot or more"),
                None => policy,
            };
            let mut duties = step_duties_on(&stage, faulty, Some(policy), STEP_US);
            duties.periods = crate::host::duties::tests::brisk_periods()
                .with_step(NonZeroU64::new(STEP_US).unwrap());
            if matches!(acquire, Start::Owner) {
                duties.records = crate::host::duties::tests::records_for(identity.host);
            }
            if matches!(acquire, Start::Single(_)) {
                duties.records.instance = &crate::host::serve::record_tests::no_instance;
            }
            if let Some(flush_ns) = shape.flush_ns {
                duties.bounds.limits.flush_ns =
                    u32::try_from(flush_ns).expect("the interval fits 32 bits");
            }
            (duties.period_only, duties.margin_only) = (shape.periodic, !shape.ahead);
            let published = |duties: &Duties<'_, Faulty, MemLog, TestPlatform>| {
                duties
                    .capture
                    .as_ref()
                    .map_or(0, |capture| capture.published)
            };
            let table = stage.registry.clone();
            let storage = stage.storage;
            let (store, media) = (stage.store.clone(), stage.media.clone());
            let keys: Vec<u8> = KEYS.collect();
            let mut held = start.clone();
            let failure = RefCell::new(None::<String>);
            let (mut mutations, mut published_at) = (0, None);
            let mut filling: Filling<'_> = None;
            let mut target = None::<(u8, Vec<u8>, bool)>;
            let (ended, dead) = (Cell::new(false), Cell::new(false));
            let acked = RefCell::new(Vec::<Mutation>::new());
            let passes = RefCell::new(PassNotes::default());
            let pending = RefCell::new(None::<(u8, Vec<u8>)>);
            let floors = Cell::new((0, 0));
            // The log's end behind each change of the ledger: a block below it holds each record of the change.
            let ends = RefCell::new(Vec::<Option<u64>>::new());
            let publications = Cell::new(0);
            let covers = RefCell::new(Vec::<u8>::new());
            let last = RefCell::new(String::new());
            let histories = Cell::new(0);
            let own = Cell::new(None::<(u64, u64)>);
            let notes = RefCell::new(later_walk_tests::Notes::default());
            let first_ack = Cell::new(None::<u64>);
            let covers_acked = RefCell::new(Vec::<u8>::new());
            let queued = Cell::new(0);
            let span = Cell::new((u64::MAX, 0));
            let turned = Cell::new(None::<u64>);
            let windowed = Cell::new(None::<u64>);
            let mut turns = 0;
            let mut retired = 0;
            let blocked = PLANTED.get() == Some(Planted::Blocked) && cut.is_none();
            if blocked {
                stage.patience = 0;
            }
            let readable = Cell::new(None::<u8>);
            let mut asked = None::<RequestId>;
            let control = stage.rounds.control.clone();
            // The tenure's session and its log's durable end as `noted` last read it, where that reading succeeded.
            let read = Cell::new(None::<(u64, u64)>);
            // Notes the own suffix, and the durable floor where the log is idle, and gives the record that it read.
            let noted = |session: u64| {
                let position = storage.with_suffix(|log| (log.idle(), log.durable()));
                let record = stored_record(&store);
                let recorded =
                    (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == session);
                read.set(position.ok().map(|(_, durable)| (session, durable)));
                if let (Ok((idle, durable)), Some(recorded)) = (position, recorded) {
                    own.set(Some((recorded.start, durable)));
                    if idle {
                        let done = acked.borrow().len();
                        let certified = recorded.certified == durable;
                        floors.set((done, if certified { done } else { floors.get().1 }));
                    }
                }
                record
            };
            let held_by_blocks = |kept: &CutVolume| {
                let acked = acked.borrow();
                if acked.is_empty() {
                    return Some(InBlocks::default());
                }
                let (session, durable) = read.get()?;
                let ends: Vec<u64> = ends.borrow().iter().copied().collect::<Option<_>>()?;
                let below = |hole: u64| ends.iter().take_while(|end| **end <= hole).count();
                let hole = later_walk_tests::first_hole(&kept.media, session, durable);
                let (read, whole) = (below(durable), below(hole));
                let gained = read..whole;
                Some(InBlocks {
                    read,
                    whole,
                    removed: landed_removal(&acked[gained.clone()], &ends[gained], &kept.landed),
                })
            };
            let left_by = |kept: CutVolume, within: Within, turn: u64| {
                let ((durable, certified), held) = (floors.get(), held_by_blocks(&kept));
                Left {
                    record: stored_record(&kept.store),
                    paged: paged_in(&kept.store),
                    store: kept.store,
                    media: kept.media,
                    image: kept.image,
                    acked: acked.borrow().clone(),
                    passes: passes.borrow().clone(),
                    pending: pending.borrow().clone(),
                    durable,
                    held,
                    certified,
                    waiting: kept.waiting,
                    landed: kept.landed,
                    rounds: turn,
                    first: span.get().0,
                    window: windowed.get().unwrap_or(turn),
                    released: kept.released,
                    publications: publications.get(),
                    publishes: kept.publishes,
                    reads: kept.reads,
                    within,
                    covers: covers.borrow().clone(),
                    covers_acked: covers_acked.borrow().clone(),
                    queued: queued.get(),
                    table: table_of(&table),
                    refused: histories.get(),
                    cut: true,
                    ended: None,
                    first_ack: first_ack.get(),
                    own: own.get(),
                    notes: notes.take(),
                }
            };
            let ends_by = |kept: Result<CutVolume, String>, within: Within, turn: u64| match kept {
                Ok(kept) => {
                    taken.replace(Some(left_by(kept, within, turn)));
                    dead.set(true);
                }
                Err(lost) => {
                    failure.replace(Some(lost));
                }
            };
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    span.set((span.get().0.min(turn), turn));
                    if let Some(late_us) = shape.late
                        && !dead.get()
                    {
                        slow_journal(&rounds.control, turn * ROUND_US, late_us);
                    }
                    let count = shape.window.map_or(0, |(count, _)| count);
                    if windowed.get().is_none() && acked.borrow().len() >= count {
                        windowed.set(Some(turn));
                    }
                    if let Some((offset, seed)) = cut.filter(|_| shape.instant.is_none())
                        && turn == span.get().0 + offset
                        && !dead.get()
                        && failure.borrow().is_none()
                    {
                        let volume = (&store, &media);
                        let kept = cut_power(volume, &publishes, &rounds.control, shape, (turn, seed));
                        ends_by(kept, Within::default(), turn);
                    }
                    if blocked && ended.get() && failure.borrow().is_none() {
                        rounds.frozen.set(true);
                        asked = asked.or_else(|| rounds.try_get(readable.get()?).ok());
                        if asked.is_none() {
                            let held = readable.get();
                            failure.replace(Some(format!("the GET of object {held:?} was refused")));
                        } else if rounds.control.pending() == 0 {
                            return;
                        }
                    }
                    if dead.get() || ended.get() || failure.borrow().is_some() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    turned.set(Some(span.get().1));
                    if dead.get() {
                        return None;
                    }
                    let owed = |duties: &Duties<'_, Faulty, MemLog, TestPlatform>| {
                        (duties.capture.as_ref()).is_some_and(|capture| capture.publish_due)
                    };
                    let room = storage.with_suffix(|log| log.headroom()).ok().flatten();
                    let within = room.is_none_or(|(left, _)| left <= duties.bounds.margin);
                    let owed_before = owed(&duties) || within || owner.replacing();
                    let turn = span.get().1;
                    let armed = (shape.instant.zip(cut))
                        .filter(|(_, (offset, _))| turn == span.get().0 + offset);
                    let exit = match armed {
                        None => duties.turn(owner, now),
                        Some((at, (_, seed))) => {
                            // The duties' turn makes no change of the ledger, so what is noted here holds at the cut.
                            let named = noted(owner.tenure().get()).checkpoint;
                            let (volume, control) = ((store.clone(), media.clone()), control.clone());
                            let asked = Rc::clone(&publishes);
                            let cuts = move || {
                                let volume = (&volume.0, &volume.1);
                                cut_power(volume, &asked, &control, shape, (turn, seed))
                            };
                            let (exit, cut) = struck(at, cuts, || duties.turn(owner, now));
                            if let Some((kept, mut ahead)) = cut {
                                ahead.named = named;
                                ends_by(kept, ahead, turn);
                                return None;
                            }
                            exit
                        }
                    };
                    if !owed_before && owed(&duties) {
                        AHEAD.set(AHEAD.get() + 1);
                    }
                    let exit = match (PLANTED.get(), cut) {
                        (Some(Planted::Ends(ahead)), Some((offset, _)))
                            if span.get().1 + ahead == span.get().0 + offset =>
                        {
                            Some(Exit::Deposed)
                        }
                        _ => exit,
                    };
                    turns += 1;
                    if turns > CYCLE_TURNS {
                        failure.replace(Some(format!(
                            "the tenure stalled past {CYCLE_TURNS} turns at {mutations} mutations: {}",
                            last.borrow()
                        )));
                        return exit;
                    }
                    let ledger = storage.pool_report().and_then(|report| report.ledger);
                    let now_retired = ledger.map_or(retired, |ledger| ledger.slots.retired);
                    let (returned, again) = POOL.get();
                    POOL.set((returned + retired.saturating_sub(now_retired) as u64, again));
                    retired = now_retired;
                    tick_fills(storage, now);
                    publications.set(published(&duties));
                    covers_acked
                        .borrow_mut()
                        .extend(covered_by(duties.acknowledged()));
                    queued.set(owner.held_invalidations());
                    let session = owner.tenure().get();
                    let record = noted(session);
                    // `Notes::turned` states why it stands ahead of the turn's mutation.
                    if shape.walk.is_some()
                        && duties.open == Open::Opened
                        && let Err(hole) = notes.borrow_mut().turned(storage, (&record, session), &media)
                    {
                        failure.replace(Some(hole));
                        return exit;
                    }
                    let pass = duties.capture.as_ref().map(|capture| &capture.pass);
                    passes.borrow_mut().turned(storage, pass, (session, turn), acked.borrow().len());
                    if duties.open != Open::Opened || ended.get() {
                        return exit;
                    }
                    if published_at.is_none() && mutations >= 4 && published(&duties) > 0 {
                        published_at = Some(mutations);
                    }
                    let mutating =
                        mutations < shape.least || published_at.is_none_or(|at| mutations < at + 3);
                    // A FILL on a covered key can return Superseded and stall the tenure.
                    let covered = |n: &u8| covers.borrow().contains(n);
                    let spent = shape.cover && held.is_empty() && keys.iter().all(covered);
                    let mutating = mutating && !spent;
                    if mutating {
                        let (n, payload, fill) = target.get_or_insert_with(|| {
                            let n = keys[choices.next(keys.len() as u64) as usize];
                            let fill = !held.contains_key(&n)
                                || (shape.replace && choices.next(2) == 0);
                            (n, sized(n, *fills, shape.body), fill)
                        });
                        let n = *n;
                        match *fill {
                            false => {
                                let mut budget = WorkBudget::new(1 << 20);
                                let paged = shape.cover && published(&duties) >= shape.paged_from;
                                let removed = match paged {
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
                                        held.remove(&n);
                                        acked.borrow_mut().push(Mutation::Invalidate(n));
                                        mutations += 1;
                                    }
                                    Ok(_) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the INVALIDATE of a held object removed nothing"
                                        )));
                                    }
                                    Err(InvalidateError::History) => histories.set(histories.get() + 1),
                                    Err(InvalidateError::Contended) => {}
                                    Err(InvalidateError::Closed | InvalidateError::Withdrawn)
                                        if shape.faults.is_some() => {}
                                    Err(other) => {
                                        failure.replace(Some(format!(
                                            "object {n}: the INVALIDATE refused {other:?}"
                                        )));
                                    }
                                }
                                target = None;
                            }
                            true => {
                                let filled = fill_sized(owner, storage, &mut filling, (n, payload));
                                pending.replace(filling.is_some().then(|| (n, payload.clone())));
                                if matches!(filled, Some(Err(_))) {
                                    passes.borrow_mut().refused = acked.borrow().len();
                                }
                                match filled {
                                    None if filling.is_none() => target = None,
                                    None => {}
                                    Some(Ok(())) => {
                                        held.insert(n, payload.clone());
                                        acked.borrow_mut().push(Mutation::Fill(n, payload.clone()));
                                        *fills += 1;
                                        mutations += 1;
                                        target = None;
                                    }
                                    Some(Err(
                                        refusal @ (FillPublishError::History(_) | FillPublishError::Superseded),
                                    )) => {
                                        last.replace(format!("fill of {n}: {refusal:?}"));
                                        if matches!(refusal, FillPublishError::History(_)) {
                                            histories.set(histories.get() + 1);
                                        }
                                        target = None;
                                    }
                                    Some(Err(FillPublishError::Closed)) if shape.faults.is_some() => {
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
                    if ends.borrow().len() < acked.borrow().len() {
                        let end = storage.with_suffix(|log| log.blocks_from(0)).ok().flatten();
                        ends.borrow_mut().push(end);
                    }
                    if shape.walk.is_some() {
                        notes.borrow_mut().changed(storage, &acked.borrow());
                        passes.borrow_mut().changed(storage, &acked.borrow());
                    }
                    if first_ack.get().is_none() && !acked.borrow().is_empty() {
                        first_ack.set(Some(turns));
                    }
                    if shape.sealing {
                        let sealed = storage.with_suffix(|log| {
                            if log.queued().1 > 0 {
                                log.seal();
                            }
                            log.queued().1 == 0
                        });
                        // A tenure that ends, or a store fault, can have closed the log.
                        match sealed {
                            Ok(true) => {}
                            Err(crate::storage::CaptureError::Closed)
                                if exit.is_some() || shape.faults.is_some() => {}
                            _ => {
                                failure.replace(Some(format!(
                                    "the log did not seal its open block: {sealed:?}"
                                )));
                            }
                        }
                    }
                    queued.set(owner.held_invalidations());
                    let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                    readable.set(held.keys().next().copied());
                    let closed = !shape.closing
                        || duties.roll_due()
                        || published(&duties) > 0
                            && matches!(
                                storage.with_suffix(|log| log.blocks_from(record.cut)),
                                Ok(Some(0))
                            );
                    ended.set(!mutating && idle && closed);
                    exit
                },
            );
            if PLANTED.get() != Some(Planted::Overflow) {
                let (returned, again) = POOL.get();
                POOL.set((returned, again + rewritten(&stage.rounds.control)));
            }
            if let Some(failure) = failure.take() {
                return Err(failure);
            }
            // An unwound turn or lane job is no store fault, so this exit fails the run also where faults are drawn.
            if served.exit == Exit::Rerun(Rerun::Unwound) {
                return Err(format!("the tenure unwound and ended {:?}", served.exit));
            }
            if dead.get() {
                assert!(
                    PLANTED.get() != Some(Planted::Unwound),
                    "the tenure unwound"
                );
                if let Some(left) = taken.borrow_mut().as_mut()
                    && turned.get() != Some(left.rounds)
                {
                    left.ended = Some(served.exit);
                }
                return Ok(None);
            }
            if served.exit != Exit::Stopped && shape.faults.is_none() {
                return Err(format!("the tenure ended {:?}", served.exit));
            }
            if served.teardown.is_err() {
                return Err(format!(
                    "the tenure ended {:?} and its teardown kept the owner",
                    served.exit
                ));
            }
            stage.store.0.borrow_mut().unschedule();
            let (durable, certified) = floors.get();
            Ok(Some(Left {
                store: stage.store.clone(),
                media: stage.media.clone(),
                acked: acked.take(),
                passes: passes.take(),
                pending: None,
                durable,
                held: None,
                certified,
                waiting: Vec::new(),
                landed: Vec::new(),
                image: Vec::new(),
                rounds: span.get().1,
                first: span.get().0,
                window: windowed.get().unwrap_or(span.get().1),
                released: 0,
                publications: publications.get(),
                record: stored_record(&stage.store),
                publishes: publishes.take(),
                reads: Vec::new(),
                within: Within::default(),
                covers: covers.take(),
                covers_acked: covers_acked.take(),
                paged: paged_in(&stage.store),
                queued: queued.get(),
                table: table_of(&stage.registry),
                refused: histories.get(),
                cut: false,
                ended: Some(served.exit),
                first_ack: first_ack.get(),
                own: own.get(),
                notes: notes.take(),
            }))
        }
        match (acquire, shape.wide()) {
            (Start::Owner, false) => match MADE.get() {
                Some((make, _)) => {
                    staged_restart_as_on(identity, (volume, registry), make, |stage| {
                        served(stage, run)
                    })
                }
                None => staged_restart_as(identity, (volume, registry), |stage| served(stage, run)),
            },
            (Start::Owner, true) => staged_over_on(
                volume,
                registry,
                crate::storage::warm_sim::wide_storage,
                |stage| served(stage, run),
            ),
            (Start::Fresh, _) => staged_fresh(volume.0, |stage| served(stage, run)),
            (Start::Table(..), _) => {
                staged_over_on(volume, registry, plain_storage, |stage| served(stage, run))
            }
            (Start::Single(kind), _) => staged_single_reach(
                volume,
                storage_of(shape.wide()),
                |store, media, arena, serving| single_tenure((store, media), arena, serving),
                |staged| match staged {
                    Err((exit, outcome)) => {
                        Err(format!("the bring-up ended {exit:?} with {outcome:?}"))
                    }
                    Ok(stage) => match other_kind(&stage, *kind, &before) {
                        Some(premise) => Err(premise),
                        None => served(stage, run),
                    },
                },
            ),
        }
    });
    let cut_left = left.borrow_mut().take();
    match (ran, cut_left) {
        (Err(panic), Some(left)) => Err((format!("panicked at {panic} behind its cut"), left.cut)),
        (Ok(Err(failure)), Some(left)) => Err((format!("{failure}, with its cut taken"), left.cut)),
        (_, Some(left)) => Ok(left),
        (Ok(Ok(Some(left))), None) => Ok(left),
        (Ok(Ok(None)), None) => Err(("the tenure ended before the cut's round".to_owned(), false)),
        (Ok(Err(failure)), None) => Err((failure, false)),
        (Err(panic), None) => Err((format!("panicked at {panic}"), false)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Named {
    Unread,
    Nothing,
    Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Opened {
    Live {
        reason: String,
        warm: bool,
        named: Named,
        installed: String,
        served: BTreeMap<u8, Got>,
    },
    Short {
        exit: String,
        outcome: String,
    },
    Panicked(String),
}

fn read_keys<D: crate::storage::Disk>(stage: Stage<'_, D>) -> Opened {
    read_keys_then(stage, None)
}

type After<'f, 'w, D> = &'f mut dyn FnMut(&mut TestOwner<'w, D>, u64) -> bool;

fn read_keys_then<'w, D: crate::storage::Disk>(
    mut stage: Stage<'w, D>,
    mut after: Option<After<'_, 'w, D>>,
) -> Opened {
    let owner = stage.owner.as_mut().expect("a Live stage holds its owner");
    let warm = owner.warm_committed();
    if PLANTED.get() == Some(Planted::Unnamed) {
        let _ = crate::host::serve::take_named(owner);
    }
    let named = match crate::host::serve::named_read(owner) {
        None => Named::Unread,
        Some(read) if read.value().checkpoint.is_some() => Named::Checkpoint,
        Some(_) => Named::Nothing,
    };
    let reason = format!("{} {}", owner.open_reason(), path_of(warm));
    let installed = format!("{:?}", owner.recovery_report().warm.installed);
    let keys: Vec<u8> = KEYS.collect();
    let mut served = BTreeMap::new();
    let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
    let ending = match PLANTED.get() {
        Some(Planted::Probe(gets)) => Some(gets),
        _ => None,
    };
    let answered = Cell::new(0);
    let done = Cell::new(after.is_none());
    let (ended, _) = stage.serve_until(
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
                    Fetched::Missing if bytes.is_empty() => Got::Missing,
                    Fetched::Missing => Got::Other(format!("Missing after {} bytes", bytes.len())),
                    other => Got::Other(format!("{other:?}")),
                };
                served.insert(*n, got);
                pending = None;
            }
            answered.set(served.len());
            if served.len() == keys.len() && done.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            if let Some(after) = after.as_mut()
                && answered.get() == keys.len()
                && !done.get()
            {
                done.set(after(owner, now));
            }
            assert!(
                PLANTED.get() != Some(Planted::Turn) || answered.get() < keys.len(),
                "a serving turn that unwinds"
            );
            ending
                .filter(|gets| answered.get() >= *gets)
                .map(|_| Exit::Deposed)
        },
    );
    if ended.exit == Exit::Rerun(Rerun::Unwound) {
        return Opened::Panicked(format!(
            "the restart's tenure unwound in a serving turn behind {} answered GETs",
            answered.get()
        ));
    }
    for n in keys {
        let unanswered = || Got::Other(format!("unanswered: the tenure ended {:?}", ended.exit));
        served.entry(n).or_insert_with(unanswered);
    }
    Opened::Live {
        reason,
        warm,
        named,
        installed,
        served,
    }
}

fn probed<D: crate::storage::Disk>(
    staged: Result<Stage<'_, D>, crate::host::serve::loop_tests::Short>,
) -> Opened {
    match staged {
        Err((exit, outcome)) => Opened::Short {
            exit: format!("{exit:?}"),
            outcome: format!("{outcome:?}"),
        },
        Ok(stage) => read_keys(stage),
    }
}

const KIND: &str = "KIND: the single-reach tenure's";

fn enrolled_under(
    before: &ShardRecord,
    left: &ShardRecord,
) -> Option<crate::failover::records::Label> {
    use crate::failover::records::LabelState;
    let committed =
        |record: &ShardRecord| (record.label).filter(|label| label.state == LabelState::Committed);
    committed(before).or_else(|| committed(left))
}

fn other_kind(
    stage: &Stage<'_, crate::storage::device::sim::SimDisk>,
    kind: Kind,
    before: &ShardRecord,
) -> Option<String> {
    use crate::failover::records::{Label, LabelState};
    use crate::storage::Labeled;
    let owner = stage.owner.as_ref().expect("a Live stage holds its owner");
    let blocks = match kind.1 {
        BlockWrite::Sealed => 1,
        BlockWrite::Atomic => u64::from(ATOMIC_UNIT) / SECTOR as u64,
    };
    let unit = stage.rounds.control.profile().map(|profile| profile.unit());
    let stood = match before.label {
        None => Labeled::Unlabeled,
        Some(Label {
            state: LabelState::Pending,
            id,
        }) => Labeled::Pending(id),
        Some(Label { id, .. }) => Labeled::Committed(id),
    };
    let committed = stored_record(&stage.store);
    let enrolled = enrolled_under(before, &committed);
    if committed.reach != kind.0 {
        Some(format!("{KIND} record states {:?}", committed.reach))
    } else if owner.window_basis() != Some(crate::storage::Basis::Record) {
        Some(format!("{KIND} basis reads {:?}", owner.window_basis()))
    } else if owner.volume_label() != stood {
        let label = owner.volume_label();
        Some(format!(
            "{KIND} label reads {label:?} where the record held {stood:?}"
        ))
    } else if owner.volume_format_id() != enrolled.map(|label| label.id) {
        let format = owner.volume_format_id();
        Some(format!(
            "{KIND} device holds format {format:?} under the record's {enrolled:?}"
        ))
    } else if unit != Some(blocks) {
        Some(format!(
            "{KIND} device states an atomic unit of {unit:?} blocks"
        ))
    } else {
        None
    }
}

fn single_tenure<'a>(
    (store, media): (&Shared, &Media),
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    serving: crate::host::serve::loop_tests::ServingClock,
) -> (
    crate::host::Tenure<'a, TestPlatform, crate::storage::device::sim::SimDisk>,
    crate::storage::device::sim::SimControl,
) {
    use crate::host::recover_reach_tests::{local_for, recovered_under, tenure};
    let log = crate::failover::fresh::tests::Log::default();
    let inputs = crate::host::recover_tests::inputs();
    let sources = (&inputs, |role| local_for(role, store, &log));
    let (recovery, control) = recovered_under(store, (media, true), (arena, serving), sources);
    (tenure(recovery), control)
}

fn restart_over(store: &Shared, media: &Media, wide: bool, acquire: &Start) -> Opened {
    let mut before = stored_record(store);
    if PLANTED.get() == Some(Planted::Pending) {
        let pending = crate::failover::records::LabelState::Pending;
        before.label = (before.label).map(|label| crate::failover::records::Label {
            state: pending,
            ..label
        });
    }
    let registry = registry_of(acquire);
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        replaying(|| match (acquire, wide) {
            (Start::Owner, wide) => {
                let make = MADE.get().map_or(storage_of(wide), |(_, make)| make);
                staged_short_on(volume, registry, make, probed)
            }
            (Start::Fresh | Start::Table(..), _) => {
                staged_short_on(volume, registry, plain_storage, probed)
            }
            (Start::Single(kind), _) => staged_single_reach(
                volume,
                storage_of(wide),
                |store, media, arena, serving| {
                    let (mut tenure, control) = single_tenure((store, media), arena, serving);
                    match PLANTED.get() {
                        Some(Planted::Unenrolled) => tenure.enrolled = None,
                        Some(Planted::Unnamed) => {
                            drop(tenure.authority.take_warm());
                            tenure.named = None;
                        }
                        _ => {}
                    }
                    (tenure, control)
                },
                |staged| {
                    let premise =
                        (staged.as_ref().ok()).and_then(|stage| other_kind(stage, *kind, &before));
                    premise.map_or_else(|| probed(staged), Opened::Panicked)
                },
            ),
        })
    });
    ran.unwrap_or_else(Opened::Panicked)
}

fn taken_over(store: &Shared, media: &Media) -> Opened {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::take_over;
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let ran = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        replaying(|| match MADE.get() {
            Some((_, make)) => {
                let world = (volume, registry);
                staged_restart_as_on(Identity::standby(), world, make, read_keys)
            }
            None => staged_restart_as(Identity::standby(), (volume, registry), read_keys),
        })
    });
    ran.unwrap_or_else(Opened::Panicked)
}

fn path_of(warm: bool) -> &'static str {
    if warm { "warm" } else { "cold" }
}

fn path_mark(warm: bool, named: Named) -> Option<String> {
    let named = match named {
        Named::Unread => return Some("PATH: the restart was handed no record read".to_owned()),
        Named::Nothing => false,
        Named::Checkpoint => true,
    };
    (warm != named).then(|| {
        format!(
            "PATH: the restart opened {} where the record it read asks a {} open",
            path_of(warm),
            path_of(named)
        )
    })
}

fn hits(served: &BTreeMap<u8, Got>) -> usize {
    (served.values())
        .filter(|got| matches!(got, Got::Bytes(_)))
        .count()
}

fn cut_path_mark(named: Named, cut: &ShardRecord) -> Option<String> {
    let left = cut.checkpoint.is_some();
    let named = match named {
        Named::Unread => return None,
        Named::Nothing => false,
        Named::Checkpoint => true,
    };
    (named != left).then(|| {
        format!(
            "PATH: the restart read a record that names {} checkpoint where the cut left one that names {}",
            if named { "a" } else { "no" },
            if left { "one" } else { "none" }
        )
    })
}

fn cold_mark(served: &BTreeMap<u8, Got>) -> Option<String> {
    let unclean = served.values().filter(|got| **got != Got::Missing).count();
    (unclean > 0).then(|| {
        format!("COLD: the restart behind the drop leaves {unclean} keys without a clean Missing")
    })
}

fn reservations(registry: &Control) -> ((Vec<Registrant>, u8), usize) {
    (table_of(registry), registry.borrow().log.len())
}

fn commits(store: &Shared) -> usize {
    let store = store.0.borrow();
    store.keys().map(|key| store.versions(key).len()).sum()
}

fn returned(store: &Shared, media: &Media) -> (Opened, Vec<String>) {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::{take_over, take_over_unfenced};
    let registry = crate::host::recover_tests::own_holds();
    let volume = || (store.clone(), media.clone());
    let first = crate::sim::unwind::caught(|| {
        match PLANTED.get() {
            Some(Planted::Restart(_)) => take_over_unfenced(&registry, media, store),
            _ => take_over(&registry, media, store),
        }
        replaying(|| {
            staged_restart_as(Identity::standby(), (volume(), registry.clone()), read_keys)
        })
    })
    .unwrap_or_else(Opened::Panicked);
    let before = (commits(store), media.borrow().clone());
    let (table, commands) = reservations(&registry);
    let returning = || {
        crate::sim::unwind::caught(|| {
            staged_restart_as(Identity::owner(), (volume(), registry.clone()), read_keys)
        })
    };
    let owner = match PLANTED.get() {
        Some(Planted::Restart(plant)) => {
            crate::failover::restart::tests::with_plant(plant, returning)
        }
        _ => returning(),
    }
    .unwrap_or_else(Opened::Panicked);
    let mut marks = Vec::new();
    match &owner {
        Opened::Live { served, .. } => {
            let shown = (served.values())
                .filter(|got| matches!(got, Got::Bytes(_)))
                .count();
            marks.push(format!(
                "RETURNED: the displaced owner reached Live and answered {shown} GETs with bytes"
            ));
        }
        Opened::Panicked(end) if end.ends_with("the sequence ended Deposed") => {}
        other => marks.push(format!(
            "UNDEPOSED: the displaced owner's restart ended {other:?}"
        )),
    }
    let committed = commits(store);
    if committed != before.0 {
        marks.push(format!(
            "WROTE: the displaced owner's restart committed store writes: {} versions, then {committed}",
            before.0
        ));
    }
    if *media.borrow() != before.1 {
        marks.push("WROTE: the displaced owner's restart changed the media".to_owned());
    }
    if PLANTED.get() == Some(Planted::Table) {
        registry.borrow_mut().rtype ^= 1;
    }
    let (table_behind, commands_behind) = reservations(&registry);
    if commands_behind != commands {
        marks.push(format!(
            "WROTE: the displaced owner's restart issued a reservation command: {commands} commands, then {commands_behind}"
        ));
    }
    if table_behind != table {
        marks.push("WROTE: the displaced owner's restart changed the reservation table".to_owned());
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
    (first, marks)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Fell {
    refusal: Option<OpenReason>,
    attempt: usize,
    answer: Fallback,
}

impl std::fmt::Display for Fell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let refusal = (self.refusal.as_ref()).map_or("no owner".to_owned(), OpenReason::to_string);
        match &self.answer {
            Fallback::Dropped(_) => write!(f, "Dropped after {refusal}"),
            other => write!(f, "{other:?} after {refusal}"),
        }
    }
}

fn keeping<R>(keeps: bool, fall: impl FnOnce() -> R) -> R {
    use crate::failover::flip::plant::{BREAK, Break};
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            BREAK.with(|plant| plant.set(None));
        }
    }
    let _cleared = keeps.then(|| {
        BREAK.with(|plant| plant.set(Some(Break::KeepsCheckpoint)));
        Cleared
    });
    fall()
}

fn restart_falling(
    store: &Shared,
    media: &Media,
    (wide, acquire): (bool, &Start),
    attempt: usize,
) -> (Opened, Option<Fell>) {
    use crate::host::serve::loop_tests::REFUSED;
    struct Unobserved;
    impl Drop for Unobserved {
        fn drop(&mut self) {
            REFUSED.with(|observer| observer.replace(None));
        }
    }
    let _unobserved = Unobserved;
    let fell = Rc::new(RefCell::new(None::<Fell>));
    let (slot, falling) = (Rc::clone(&fell), store.clone());
    let keeps = attempt == 1 && PLANTED.get() == Some(Planted::Kept);
    let unreadable = PLANTED.get() == Some(Planted::Unreadable);
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, given| {
            let refusal = match &unbrought.custody {
                Custody::Owner(owner) => Some(owner.open_reason()),
                Custody::Driver { .. } | Custody::Volume { .. } => None,
            };
            let refusal = match unreadable {
                true => refusal.map(|_| UNREADABLE),
                false => refusal,
            };
            let mut client = crate::storage::store_tests::client(&falling);
            let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
            let gate = HostGate::qualified();
            let fall = move || fall_back(&gate, unbrought, &mut client, given, &mut status);
            let answer = keeping(keeps, fall);
            slot.replace(Some(Fell {
                refusal,
                attempt,
                answer,
            }));
        })));
    });
    let opened = restart_over(store, media, wide, acquire);
    (opened, fell.take())
}

/// `refusal` is `Fell::refusal` of the first restart: `Owner::open_reason` of a bring-up that returned
/// `Opened::Short` with an owner in custody, and `None` otherwise.
struct Reopened {
    opened: Opened,
    refused: bool,
    dropped: bool,
    refusal: Option<OpenReason>,
    text: String,
    marks: Vec<String>,
}

fn reopened(store: &Shared, media: &Media, over: (bool, &Start)) -> Reopened {
    let (first, fell) = restart_falling(store, media, over, 1);
    let Opened::Short { exit, outcome } = &first else {
        return Reopened {
            opened: first,
            refused: false,
            dropped: false,
            refusal: None,
            text: String::new(),
            marks: Vec::new(),
        };
    };
    let dropped = matches!(&fell, Some(fell) if matches!(fell.answer, Fallback::Dropped(_)));
    let refusal = fell.as_ref().and_then(|fell| fell.refusal.clone());
    let answer = fell.map_or("none".to_owned(), |fell| fell.to_string());
    let text = format!(" -> Short {exit} {outcome}; fallback {answer};");
    if !dropped {
        let mark = format!("FELL: the fallback of the refused restart answered {answer}");
        let marks = match over.1 {
            Start::Single(_) => Vec::new(),
            _ => vec![mark],
        };
        return Reopened {
            opened: first,
            refused: true,
            dropped: false,
            refusal,
            text,
            marks,
        };
    }
    let mut marks = Vec::new();
    if stored_record(store).checkpoint.is_some() {
        marks.push(
            "KEPT: the store's record names a checkpoint behind the fallback's drop".to_owned(),
        );
    }
    let (next, _) = restart_falling(store, media, over, 2);
    marks.extend(behind_drop(&next));
    Reopened {
        opened: next,
        refused: true,
        dropped: true,
        refusal,
        text,
        marks,
    }
}

fn behind_drop(next: &Opened) -> Vec<String> {
    match next {
        Opened::Short { .. } => {
            vec!["HELD: the restart behind the drop ended short of Live".to_owned()]
        }
        Opened::Live { warm, named, .. } => {
            let kept = (*named == Named::Checkpoint).then(|| {
                "KEPT: the restart behind the drop read a record that names a checkpoint".to_owned()
            });
            kept.into_iter().chain(path_mark(*warm, *named)).collect()
        }
        Opened::Panicked(_) => Vec::new(),
    }
}

const UNREADABLE: OpenReason =
    OpenReason::Caused(LoadRefusal::Unreadable, crate::storage::LoadCause::Saved);

fn refusal_mark(refusal: Option<&OpenReason>) -> Option<String> {
    let stale = matches!(
        refusal,
        Some(
            OpenReason::Load(LoadRefusal::StaleWrite)
                | OpenReason::Caused(LoadRefusal::StaleWrite, _)
                | OpenReason::Clocked(LoadRefusal::StaleWrite, _, _)
        )
    );
    (!stale).then(|| {
        format!(
            "REFUSED: the fallback dropped behind {refusal:?}, which is no load refused as StaleWrite"
        )
    })
}

fn dropped_volume() -> Result<(Shared, Media), String> {
    let (store, media, _) = crate::host::serve::tests::warm_volume_with(true);
    match restart_falling(&store, &media, (false, &Start::Owner), 1) {
        (Opened::Short { .. }, Some(fell)) if matches!(fell.answer, Fallback::Dropped(_)) => {
            Ok((store, media))
        }
        (refused, fell) => Err(format!("the damaged volume: {refused:?}, then {fell:?}")),
    }
}

struct Ledger<'l> {
    acked: &'l [Mutation],
    pending: Option<&'l (u8, Vec<u8>)>,
    durable: usize,
    covers: &'l [u8],
    paged: &'l [u8],
    acknowledged: &'l [u8],
}

impl Left {
    fn ledger(&self) -> Ledger<'_> {
        Ledger {
            acked: &self.acked,
            pending: self.pending.as_ref(),
            durable: self.durable,
            covers: &self.covers,
            paged: &self.paged,
            acknowledged: &self.covers_acked,
        }
    }
}

fn prefix_and_marks(
    left: &Ledger<'_>,
    start: &Held,
    served: &BTreeMap<u8, Got>,
) -> (Option<usize>, Vec<String>) {
    let mut marks = Vec::new();
    let mut shown = Held::new();
    for (n, got) in served {
        match got {
            Got::Missing => {}
            Got::Other(outcome) => marks.push(format!("GET: object {n} ended {outcome}")),
            Got::Bytes(bytes) => {
                let wrote = |mutation: &Mutation| matches!(mutation, Mutation::Fill(of, payload) if of == n && payload == bytes);
                let pending =
                    (left.pending).is_some_and(|(of, payload)| of == n && payload == bytes);
                if start.get(n) != Some(bytes) && !left.acked.iter().any(wrote) && !pending {
                    marks.push(format!("BYTES: object {n} serves bytes no FILL wrote"));
                }
                shown.insert(*n, bytes.clone());
            }
        }
    }
    for n in left.acknowledged {
        if shown.contains_key(n) {
            marks.push(format!(
                "COVERED: object {n} is served behind an acknowledged INVALIDATE"
            ));
        }
    }
    // For an object in both `left.covers` and `left.paged`, the stored coverage justifies its absence at every log
    // prefix. The served prefix must account for every other removal.
    let excused = |n: &u8| left.covers.contains(n) && left.paged.contains(n);
    let uncovered =
        |held: Held| -> Held { (held.into_iter()).filter(|(n, _)| !excused(n)).collect() };
    let unacknowledged: Held = (shown.iter())
        .filter(|(n, _)| excused(n) && !left.acknowledged.contains(n))
        .map(|(n, bytes)| (*n, bytes.clone()))
        .collect();
    let shown = uncovered(shown);
    let disagrees = |state: &Held, n: &u8| {
        (unacknowledged.get(n)).is_some_and(|bytes| state.get(n) != Some(bytes))
    };
    let fits = |prefix: usize| {
        let state = state_after(start, left.acked, prefix);
        !KEYS.clone().any(|n| disagrees(&state, &n)) && uncovered(state) == shown
    };
    let prefix = (0..=left.acked.len()).rev().find(|&prefix| fits(prefix));
    match prefix {
        Some(prefix) if prefix < left.durable => marks.push(format!(
            "DURABLE: the served prefix {prefix} is below the durable prefix {}",
            left.durable
        )),
        Some(_) => {}
        None => {
            let last = state_after(start, left.acked, left.acked.len());
            let awaited = (left.pending).filter(|_| !KEYS.clone().any(|n| disagrees(&last, &n)));
            let mut whole = uncovered(last.clone());
            if let Some((n, payload)) = awaited {
                whole.insert(*n, payload.clone());
            }
            if awaited.is_some() && whole == shown {
                marks.push(
                    "PENDING: the restart serves the FILL that awaited publication".to_owned(),
                );
            } else {
                let differs: Vec<u8> = (KEYS.clone())
                    .filter(|n| disagrees(&last, n) || (!excused(n) && last.get(n) != shown.get(n)))
                    .collect();
                marks.push(format!(
                    "PREFIX: the served set equals no prefix; objects {differs:?} differ from the whole ledger"
                ));
            }
        }
    }
    (prefix, marks)
}

/// `dropped` is `Reopened::dropped` and `refusal` is `Reopened::refusal` of the row's restart. `pass` is
/// `pass_at` of the cut. `witnesses` counts the rows of `left_to_their_removes` in a shape that states its walk.
#[derive(Debug, Default, PartialEq, Eq)]
struct Row {
    round: u64,
    draw: u64,
    waits: Vec<(u64, u64)>,
    changed: Vec<u64>,
    waiting: String,
    landed: String,
    named: bool,
    pass: Option<AtCut>,
    witnesses: usize,
    ledger: usize,
    prefix: Option<usize>,
    covered: usize,
    queued: (usize, usize),
    shown: usize,
    durable: usize,
    held: Option<InBlocks>,
    certified: usize,
    cut: bool,
    ended: Option<Exit>,
    dropped: bool,
    refusal: Option<OpenReason>,
    marks: Vec<String>,
}

impl Row {
    fn gets(&self, n: u8) -> Vec<&str> {
        let opening = format!("GET: object {n} ended ");
        (self.marks.iter())
            .filter_map(|mark| mark.strip_prefix(opening.as_str()))
            .collect()
    }
}

const UNANSWERED: &str = "unanswered: the tenure ended Deposed";

#[derive(Debug)]
struct Swept {
    lines: Vec<String>,
    rows: Vec<Row>,
    cuts: usize,
}

impl Swept {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Base {
    Warm,
    Dropped,
    Sealed,
    Single(Kind),
    Blank(Kind),
}

pub(crate) type Kind = (Reach, BlockWrite);

pub(crate) const INSTANCE: Kind = (Reach::Instance, BlockWrite::Sealed);

pub(crate) const ATTACHED: Kind = (Reach::Attached, BlockWrite::Atomic);

const ATOMIC_UNIT: u32 = 16_384;

struct Facts {
    _block: Option<OneBlock>,
    _unit: Option<Unit>,
    maintenance: u32,
}

impl Drop for Facts {
    fn drop(&mut self) {
        MAINTENANCE_LEN.set(self.maintenance);
    }
}

fn facts_of(write: BlockWrite) -> Facts {
    match write {
        BlockWrite::Sealed => Facts {
            _block: Some(OneBlock::hold(BlockWrite::Sealed)),
            _unit: None,
            maintenance: MAINTENANCE_LEN.get(),
        },
        BlockWrite::Atomic => Facts {
            _block: None,
            _unit: Some(Unit::hold(ATOMIC_UNIT)),
            maintenance: MAINTENANCE_LEN.replace(ATOMIC_UNIT),
        },
    }
}

impl Base {
    fn kind(self) -> Option<Kind> {
        match self {
            Self::Single(kind) | Self::Blank(kind) => Some(kind),
            Self::Warm | Self::Dropped | Self::Sealed => None,
        }
    }

    fn facts(self) -> Option<Facts> {
        match self {
            Self::Sealed => Some(facts_of(BlockWrite::Sealed)),
            Self::Single(kind) | Self::Blank(kind) => Some(facts_of(kind.1)),
            Self::Warm | Self::Dropped => None,
        }
    }
}

type Based = ((Shared, Media), Held, Start);

fn labeled(record: &ShardRecord, reach: Reach) -> bool {
    use crate::failover::records::LabelState;
    let committed = |label: crate::failover::records::Label| label.state == LabelState::Committed;
    record.reach == reach && record.label.is_some_and(committed)
}

fn single_store(reach: Reach) -> Shared {
    use crate::failover::fresh::tests as fresh;
    use crate::failover::single_reach::tests::{created, first_generation, single};
    let volume = crate::failover::records::VolumeRecord {
        layout: layout(),
        ..fresh::volume_record()
    };
    let record = first_generation(single(fresh::shard_record(0), reach));
    created(record, |shared| fresh::store(shared, volume))
}

pub(crate) fn on_a_blank_single_volume<R>(
    kind: Kind,
    body: impl for<'w> FnOnce(Stage<'w, crate::storage::device::sim::SimDisk>) -> R,
) -> R {
    let _facts = facts_of(kind.1);
    staged_single_reach(
        (
            single_store(kind.0),
            crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA),
        ),
        plain_storage,
        |store, media, arena, serving| single_tenure((store, media), arena, serving),
        |staged| match staged {
            Ok(stage) => body(stage),
            Err(short) => panic!("{kind:?}: the bring-up ended {short:?}"),
        },
    )
}

fn sealed_base(
    over: Base,
    prior: usize,
    shape: Shape,
    choices: &mut Choices,
    fills: &mut u64,
) -> Result<Based, String> {
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let blank = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
    let (store, fresh) = match over {
        Base::Single(kind) | Base::Blank(kind) => (single_store(kind.0), Start::Single(kind)),
        Base::Sealed => (
            crate::host::duties::capture_tests::fresh_store(),
            Start::Fresh,
        ),
        Base::Warm | Base::Dropped => return Err(format!("no sealed base stands under {over:?}")),
    };
    if matches!(over, Base::Blank(_)) {
        return match prior {
            0 => Ok(((store, blank), Held::new(), fresh)),
            _ => Err(format!(
                "{over:?} runs no tenure ahead of its sweep, where {prior} were asked"
            )),
        };
    }
    let earlier = Shape {
        cover: false,
        ..shape
    };
    let first = tenure(
        (store, blank),
        &Held::new(),
        choices,
        fills,
        earlier,
        &fresh,
        None,
    )
    .map_err(|failure| format!("the fresh tenure: {failure}"))?;
    let mut held = state_after(&Held::new(), &first.acked, first.acked.len());
    let mut base = (first.store, first.media);
    let acquire = match fresh {
        Start::Single(kind) => Start::Single(kind),
        _ => Start::Table(first.table.0, first.table.1),
    };
    for at in 0..prior {
        let next = tenure(from(&base), &held, choices, fills, earlier, &acquire, None)
            .map_err(|failure| format!("prior tenure {at}: {failure}"))?;
        held = state_after(&held, &next.acked, next.acked.len());
        base = (next.store, next.media);
    }
    Ok((base, held, acquire))
}

fn sweep(
    seed: u64,
    prior: usize,
    cut_seeds: u64,
    shape: Shape,
    over: Base,
) -> Result<Swept, String> {
    let sealed = !matches!(over, Base::Warm | Base::Dropped);
    let _facts = over.facts();
    let _run = crate::storage::device::sim::Run::hold(seed);
    let mut choices = Choices::of(seed);
    let mut reached = Reached::default();
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let (base, held, acquire) = match sealed {
        false => {
            let (mut base, mut held) = match over {
                Base::Dropped => (dropped_volume()?, Held::new()),
                Base::Warm => (warm_volume_certified(0), warm_objects()),
                Base::Sealed | Base::Single(_) | Base::Blank(_) => {
                    unreachable!("{over:?} is a sealed base")
                }
            };
            for at in 0..prior {
                (base, _, _) = contained((seed, at), || {
                    cycle(base, &mut held, &mut choices, &mut reached)
                })?;
            }
            (base, held, Start::Owner)
        }
        true => {
            let ahead = Shape {
                closing: false,
                ..shape
            };
            sealed_base(over, prior, ahead, &mut choices, &mut reached.fills)?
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
    let last = match shape.window {
        Some((count, _)) if whole.acked.len() < count => {
            return Err(format!(
                "the tenure acknowledged {} mutations, short of the window's {count}",
                whole.acked.len()
            ));
        }
        Some((_, rounds)) => whole.rounds.min(whole.window + rounds.saturating_sub(1)),
        None => whole.rounds,
    };
    let mut cuts = 0;
    let mut rows = Vec::new();
    for round in whole.window..=last {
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
            if !left.cut {
                return Err(format!(
                    "round {round} cut seed {cut_seed}: the tenure ended {:?} ahead of its cut",
                    left.ended
                ));
            }
            if over
                .kind()
                .is_some_and(|kind| !labeled(&left.record, kind.0))
            {
                return Err(format!(
                    "round {round} cut seed {cut_seed}: the cut's record states {:?} under {:?}",
                    left.record.reach, left.record.label
                ));
            }
            let drawn = (left.image.clone(), left.released);
            if seen.contains(&drawn) {
                continue;
            }
            seen.push(drawn);
            cuts += 1;
            damage(&left);
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let mut line = format!(
                "round {round} seed {cut_seed}: waiting [{}] landed [{}] ledger {} durable {} certified {} named {:?} cut {} pubs {} covers {}/{} released {}",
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
                left.covers_acked.len(),
                left.covers.len(),
                left.released,
            );
            let mut marks = Vec::new();
            let mut served_prefix = None;
            let mut shown = 0;
            let (mut dropped, mut refusal) = (false, None);
            let again = match &acquire {
                Start::Owner => Start::Owner,
                Start::Fresh | Start::Table(..) => Start::Table(left.table.0.clone(), left.table.1),
                Start::Single(kind) => Start::Single(*kind),
            };
            let (opened, behind) = match (shape.returned, shape.takeover) {
                (true, _) => returned(&left.store, &left.media),
                (false, true) => (taken_over(&left.store, &left.media), Vec::new()),
                (false, false) => {
                    let again = reopened(&left.store, &left.media, (shape.wide(), &again));
                    line.push_str(&again.text);
                    (dropped, refusal) = (again.dropped, again.refusal);
                    if again.refused {
                        marks.push("OPENS: the restart ended short of Live".to_owned());
                    }
                    (again.opened, again.marks)
                }
            };
            match opened {
                Opened::Live { reason, served, .. } if dropped => {
                    let shown = served.values().filter(|got| **got != Got::Missing).count();
                    line.push_str(&format!(" next Live {reason} serving {shown}"));
                }
                Opened::Live {
                    reason,
                    warm,
                    named,
                    installed,
                    served,
                } => {
                    let (prefix, judged) = prefix_and_marks(&left.ledger(), &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    marks.extend(judged);
                    marks.extend(path_mark(warm, named));
                    if over.kind().is_some() {
                        marks.extend(cut_path_mark(named, &left.record));
                    }
                    if shape.thrice {
                        let third = restart_over(&left.store, &left.media, shape.wide(), &again);
                        match third {
                            Opened::Live { served: third, .. } if third == served => {}
                            Opened::Live { .. } => marks.push(
                                "THIRD: the third start serves another set than the second"
                                    .to_owned(),
                            ),
                            Opened::Short { .. } | Opened::Panicked(_) => {
                                marks.push("THIRD: the third start ended short of Live".to_owned())
                            }
                        }
                    }
                    served_prefix = prefix;
                    shown = hits(&served);
                }
                Opened::Short { exit, outcome } => {
                    if dropped {
                        line.push_str(&format!(" next Short {exit} {outcome}"));
                    }
                }
                Opened::Panicked(premise) if premise.starts_with(KIND) => {
                    return Err(format!("round {round} cut seed {cut_seed}: {premise}"));
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            marks.extend(behind);
            if !marks.is_empty() {
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            let witnesses = (shape.walk).map_or(0, |_| left_to_their_removes(&left).len());
            let pass = pass_at(&left);
            rows.push(Row {
                round,
                draw: cut_seed,
                waiting: regions(&left.waiting),
                landed: regions(&landed),
                waits: left.waiting,
                changed: left.landed,
                named: left.record.checkpoint.is_some(),
                pass,
                witnesses,
                ledger: left.acked.len(),
                prefix: served_prefix,
                covered: left.covers_acked.len(),
                queued: (left.covers.len(), left.queued),
                shown,
                durable: left.durable,
                held: left.held,
                certified: left.certified,
                cut: true,
                ended: left.ended,
                dropped,
                refusal,
                marks,
            });
        }
    }
    Ok(Swept { lines, rows, cuts })
}

/// The first byte and the length of the command that the device accepted at `ordinal`.
fn submitted_bytes(events: &[Captured], ordinal: u64) -> Option<(u64, u64)> {
    events.iter().find_map(|event| match event {
        Captured::Submitted {
            device,
            ordinal: at,
            ..
        } if *at == ordinal => Some((device.start(), u64::from(device.byte_len()))),
        _ => None,
    })
}

fn waiting_on(
    control: &crate::storage::device::sim::SimControl,
) -> Result<Vec<(u64, u64)>, String> {
    if PLANTED.get() == Some(Planted::Capture) {
        control.clear_capture();
    }
    let capture = control.capture();
    if capture.overflow {
        return Err(format!(
            "the capture overflowed behind its {} events",
            capture.events.len()
        ));
    }
    let events = capture.events;
    (control.held().iter())
        .filter(|held| held.operation == Operation::Write && !held.moved)
        .map(|held| {
            let bytes = submitted_bytes(&events, held.ordinal);
            let units =
                bytes.map(|(start, len)| (start / IO_UNIT as u64, len.div_ceil(IO_UNIT as u64)));
            units.ok_or_else(|| {
                format!(
                    "the capture holds no submit of the waiting write {}",
                    held.ordinal
                )
            })
        })
        .collect()
}

struct CutOpen {
    store: Shared,
    media: Media,
    waiting: Vec<(u64, u64)>,
    landed: Vec<u64>,
    writes: usize,
}

enum OpenCut {
    Cut(CutOpen),
    Live,
    Failed(String),
}

struct Unobserved;

impl Drop for Unobserved {
    fn drop(&mut self) {
        use crate::host::serve::loop_tests::{REFUSED, ROUND_START};
        ROUND_START.with(|observer| observer.replace(None));
        REFUSED.with(|observer| observer.replace(None));
    }
}

fn restart_cut(base: &(Shared, Media), round: u64, seed: u64) -> OpenCut {
    use crate::host::serve::loop_tests::{REFUSED, ROUND_START};
    let (store, media) = (copied_store(&base.0), copied_media(&base.1));
    let taken = Rc::new(RefCell::new(None::<Result<CutOpen, String>>));
    let (slot, at_store, at_media) = (Rc::clone(&taken), store.clone(), media.clone());
    let refused = Rc::new(Cell::new(false));
    let short = Rc::clone(&refused);
    let _unobserved = Unobserved;
    REFUSED.with(|observer| observer.replace(Some(Box::new(move |_, _| short.set(true)))));
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |turn, control| {
            if turn != round || slot.borrow().is_some() || refused.get() {
                return;
            }
            let waiting = match waiting_on(control) {
                Ok(waiting) => waiting,
                Err(lost) => {
                    slot.replace(Some(Err(lost)));
                    return;
                }
            };
            let writes = control.accepted(Operation::Write);
            let cut = control.cut(seed);
            let mut landed: Vec<u64> = cut
                .sectors
                .iter()
                .map(|sector| sector / IO_UNIT as u64)
                .collect();
            landed.dedup();
            slot.replace(Some(Ok(CutOpen {
                store: copied_store(&at_store),
                media: copied_media(&at_media),
                waiting,
                landed,
                writes,
            })));
        })));
    });
    let registry = crate::host::recover_tests::own_holds();
    let ended = crate::sim::unwind::caught(|| {
        staged_reading_on((store, media), registry, TRUSTED, |staged| match staged {
            Ok(_) => None,
            Err((exit, outcome)) => Some(format!("the bring-up ended {exit:?} with {outcome:?}")),
        })
    });
    match (taken.take(), ended) {
        (Some(Ok(cut)), _) => OpenCut::Cut(cut),
        (Some(Err(lost)), _) => OpenCut::Failed(lost),
        (None, Ok(None)) => OpenCut::Live,
        (None, Ok(Some(short))) => OpenCut::Failed(format!("{short} ahead of the cut")),
        (None, Err(panic)) => {
            OpenCut::Failed(format!("the bring-up panicked at {panic} ahead of the cut"))
        }
    }
}

fn rounds_to_refusal(base: &(Shared, Media)) -> Option<u64> {
    use crate::host::serve::loop_tests::{REFUSED, ROUND_START};
    let started = Rc::new(Cell::new(0));
    let refused = Rc::new(Cell::new(None));
    let (count, slot) = (Rc::clone(&started), Rc::clone(&refused));
    let _unobserved = Unobserved;
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |turn, _| started.set(turn + 1))));
    });
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |_, _| slot.set(Some(count.get())))));
    });
    let volume = (copied_store(&base.0), copied_media(&base.1));
    let registry = crate::host::recover_tests::own_holds();
    let ran = crate::sim::unwind::caught(|| {
        staged_reading_on(volume, registry, TRUSTED, |staged| staged.is_ok())
    });
    refused.get().filter(|_| ran == Ok(false))
}

fn writes_to_live(base: &(Shared, Media)) -> Result<usize, String> {
    let volume = (copied_store(&base.0), copied_media(&base.1));
    let registry = crate::host::recover_tests::own_holds();
    let ran = crate::sim::unwind::caught(|| {
        staged_reading_on(volume, registry, TRUSTED, |staged| {
            let mut stage = staged.map_err(|(exit, outcome)| {
                format!("the uncut restart ended {exit:?} with {outcome:?}")
            })?;
            if PLANTED.get() == Some(Planted::Write) {
                let owner = stage.owner.as_mut().expect("a Live stage holds its owner");
                owner.replaced();
                let mut filling: Filling<'_> = None;
                let _ = fill_sized(owner, stage.storage, &mut filling, (12, &sized(12, 0, 40)));
                owner.poll(stage.rounds.round());
                if let Some((fill, _)) = filling.take() {
                    fill.abort();
                }
            }
            Ok(stage.rounds.control.accepted(Operation::Write))
        })
    });
    ran.unwrap_or_else(|panic| Err(format!("the uncut restart panicked at {panic}")))
}

fn quiet(base: &(Shared, Media), swept: &Swept) -> Result<(), String> {
    let loud: Vec<&String> = (swept.lines.iter())
        .filter(|line| !line.contains(" writes 0 waiting [] landed [] "))
        .collect();
    if !loud.is_empty() {
        return Err(format!("a cut found a write of the restart: {loud:#?}"));
    }
    match writes_to_live(base)? {
        0 => Ok(()),
        writes => Err(format!(
            "the uncut restart reached Live behind {writes} accepted write commands"
        )),
    }
}

fn sweep_open(
    name: &str,
    base: &(Shared, Media),
    expected: &Held,
    draws: u64,
) -> Result<Swept, String> {
    if draws == 0 {
        return Err(format!("{name}: a sweep of zero draws cuts no bring-up"));
    }
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut cuts = 0;
    for round in 0.. {
        let mut seen = Vec::new();
        let mut ended = false;
        for seed in 0..draws {
            let left = match restart_cut(base, round, seed) {
                OpenCut::Cut(left) => left,
                OpenCut::Live => {
                    ended = true;
                    break;
                }
                OpenCut::Failed(failure) => {
                    return Err(format!("{name} round {round} seed {seed}: {failure}"));
                }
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
            let again = reopened(&left.store, &left.media, (false, &Start::Owner));
            line.push_str(&again.text);
            let dropped = again.dropped;
            let mut marks = again.marks;
            if again.refused {
                marks.push("OPENS: a restart ended short of Live".to_owned());
            }
            match again.opened {
                Opened::Live {
                    reason,
                    warm,
                    named,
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
                    if !dropped {
                        marks.extend(path_mark(warm, named));
                    }
                }
                Opened::Short { exit, outcome } => {
                    if dropped {
                        line.push_str(&format!(" next Short {exit} {outcome}"));
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            if !marks.is_empty() {
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                round,
                draw: seed,
                waiting: regions(&left.waiting),
                landed: regions(&landed),
                waits: left.waiting,
                changed: left.landed,
                named: record.checkpoint.is_some(),
                cut: true,
                dropped,
                refusal: again.refusal,
                marks,
                ..Row::default()
            });
        }
        if ended {
            break;
        }
    }
    Ok(Swept { lines, rows, cuts })
}

fn swept_open(name: &str, base: &(Shared, Media), expected: &Held) -> Swept {
    sweep_open(name, base, expected, 4).unwrap_or_else(|failure| panic!("{failure}"))
}

fn chain(seed: u64, depth: usize, shape: Shape, span: u64, over: Base) -> Swept {
    let _run = crate::storage::device::sim::Run::hold(seed);
    let mut choices = Choices::of(seed);
    let mut draws = Choices::of(seed ^ 0x5eed_c0de);
    let mut fills = 0;
    let _facts = over.facts();
    let (mut base, mut held, acquire) = match over {
        Base::Single(_) => sealed_base(over, 0, shape, &mut choices, &mut fills)
            .unwrap_or_else(|failure| panic!("chain seed {seed}: {failure}")),
        Base::Warm => (warm_volume_certified(0), warm_objects(), Start::Owner),
        Base::Dropped | Base::Sealed | Base::Blank(_) => panic!("no chain runs over {over:?}"),
    };
    let mut lines = Vec::new();
    let mut rows = Vec::new();
    let mut cuts = 0;
    for step in 0..depth {
        let round = draws.next(span);
        let cut_seed = draws.next(1 << 16);
        let shape = Shape {
            faults: shape.faults.map(|_| seed * 1000 + step as u64),
            ..shape
        };
        let ran = tenure_or_cut(
            base,
            &held,
            &mut choices,
            &mut fills,
            shape,
            &acquire,
            Some((round, cut_seed)),
        );
        let ran = ran.map_err(|(failure, cut)| (failure, cut, None));
        let ran = ran.and_then(|left| match &left.ended {
            Some(exit) if *exit != Exit::Stopped => Err((
                format!("the tenure ended {exit:?} ahead of its drawn round"),
                left.cut,
                left.ended,
            )),
            Some(_) | None => Ok(left),
        });
        if let (Some(kind), Ok(left)) = (over.kind(), &ran) {
            assert!(
                labeled(&left.record, kind.0),
                "chain seed {seed} step {step}: {KIND} record states {:?} under {:?}",
                left.record.reach,
                left.record.label
            );
        }
        let left = match ran {
            Ok(left) => left,
            Err((failure, cut, ended)) => {
                let marks = vec![format!("ENDED: {failure}")];
                lines.push(format!(
                    "chain seed {seed} step {step} round {round}: MARKS {marks:?}"
                ));
                rows.push(Row {
                    round,
                    draw: cut_seed,
                    cut,
                    ended,
                    marks,
                    ..Row::default()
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
                false => "Stopped",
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
        let waits = left.waiting.clone();
        let (was_cut, floor, certified) = (left.cut, left.durable, left.certified);
        let ended = left.ended.clone();
        let mut served_prefix = None;
        let again = reopened(&probe.0, &probe.1, (shape.wide(), &acquire));
        line.push_str(&again.text);
        let dropped = again.dropped;
        let mut marks = again.marks;
        if again.refused {
            marks.push("OPENS: the restart ended short of Live".to_owned());
        }
        match again.opened {
            Opened::Live {
                reason,
                warm,
                named,
                installed,
                served,
            } if !again.refused => {
                let (prefix, judged) = prefix_and_marks(&left.ledger(), &held, &served);
                line.push_str(&format!(
                    " -> Live {reason} installed {installed} prefix {prefix:?}"
                ));
                marks.extend(judged);
                marks.extend(path_mark(warm, named));
                if over.kind().is_some() {
                    marks.extend(cut_path_mark(named, &record));
                }
                served_prefix = prefix;
                held = (served.into_iter())
                    .filter_map(|(n, got)| match got {
                        Got::Bytes(bytes) => Some((n, bytes)),
                        Got::Missing | Got::Other(_) => None,
                    })
                    .collect();
                base = (left.store, left.media);
            }
            Opened::Live { .. } | Opened::Short { .. } => {
                held = Held::new();
                base = probe;
            }
            Opened::Panicked(premise) if premise.starts_with(KIND) => {
                panic!("chain seed {seed} step {step}: {premise}");
            }
            Opened::Panicked(panic) => {
                line.push_str(&format!(" -> panicked at {panic}"));
                marks.push("PANIC: the restart panicked".to_owned());
                held = Held::new();
                base = (left.store, left.media);
            }
        }
        if !marks.is_empty() {
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        lines.push(line);
        rows.push(Row {
            round,
            draw: cut_seed,
            waits,
            waiting,
            named: record.checkpoint.is_some(),
            ledger,
            prefix: served_prefix,
            durable: floor,
            certified,
            cut: was_cut,
            ended,
            dropped,
            refusal: again.refusal,
            marks,
            ..Row::default()
        });
    }
    Swept { lines, rows, cuts }
}

fn sweep_stale(seed: u64, prior: usize, gaps: &[usize]) -> Result<Swept, String> {
    let _run = crate::storage::device::sim::Run::hold(seed);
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
    let periodic = Shape {
        periodic: true,
        ..PLAIN
    };
    let run = |cut| {
        let (choices, fills) = (&mut Choices(choices.0), &mut { reached.fills });
        tenure(
            from(&base),
            &held,
            choices,
            fills,
            periodic,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let lefts = (0..=whole.rounds - whole.first)
        .map(|offset| run(Some((offset, offset))))
        .collect::<Result<Vec<Left>, String>>()?;
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    let mut cuts = 0;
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
            let again = reopened(&store, &media, (false, &Start::Owner));
            line.push_str(&again.text);
            let dropped = again.dropped;
            let (mut marks, mut served_prefix) = (again.marks, None);
            if dropped {
                marks.extend(refusal_mark(again.refusal.as_ref()));
            }
            match again.opened {
                Opened::Live {
                    reason,
                    warm,
                    named,
                    installed,
                    served,
                } => {
                    let (prefix, judged) = prefix_and_marks(&newer.ledger(), &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    if dropped {
                        marks.extend(cold_mark(&served));
                    } else {
                        marks.extend(path_mark(warm, named));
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
                    }
                    served_prefix = prefix;
                }
                Opened::Short { exit, outcome } => {
                    if dropped {
                        line.push_str(&format!(" next Short {exit} {outcome}"));
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            if !marks.is_empty() {
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                round: at as u64,
                draw: gap as u64,
                waits: newer.waiting.clone(),
                waiting: regions(&newer.waiting),
                named: newer.record.checkpoint.is_some(),
                ledger: newer.acked.len(),
                prefix: served_prefix,
                certified: newer.certified,
                cut: true,
                dropped,
                refusal: again.refusal,
                marks,
                ..Row::default()
            });
        }
    }
    Ok(Swept { lines, rows, cuts })
}

fn sweep_stale_tenures(seed: u64, prior: usize) -> Result<Swept, String> {
    let _run = crate::storage::device::sim::Run::hold(seed);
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
    let mut cuts = 0;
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
            let again = reopened(&store, &media, (false, &Start::Owner));
            line.push_str(&again.text);
            let dropped = again.dropped;
            let (mut marks, mut served_prefix) = (again.marks, None);
            if dropped {
                marks.extend(refusal_mark(again.refusal.as_ref()));
            }
            match again.opened {
                Opened::Live {
                    reason,
                    warm,
                    named,
                    installed,
                    served,
                } => {
                    let (prefix, judged) = prefix_and_marks(&newer.ledger(), &held, &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} prefix {prefix:?}"
                    ));
                    if !dropped {
                        marks.extend(path_mark(warm, named));
                    }
                    let shown: Held = (served.iter())
                        .filter_map(|(n, got)| match got {
                            Got::Bytes(bytes) => Some((*n, bytes.clone())),
                            Got::Missing | Got::Other(_) => None,
                        })
                        .collect();
                    if dropped {
                        marks.extend(cold_mark(&served));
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
                }
                Opened::Short { exit, outcome } => {
                    if dropped {
                        line.push_str(&format!(" next Short {exit} {outcome}"));
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            if !marks.is_empty() {
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            lines.push(line);
            rows.push(Row {
                round: offset,
                draw: back as u64,
                waits: newer.waiting.clone(),
                waiting: regions(&newer.waiting),
                named: newer.record.checkpoint.is_some(),
                ledger: newer.acked.len(),
                prefix: served_prefix,
                certified: newer.certified,
                cut: true,
                dropped,
                refusal: again.refusal,
                marks,
                ..Row::default()
            });
        }
    }
    Ok(Swept { lines, rows, cuts })
}

fn swept(seed: u64, prior: usize, draws: u64, shape: Shape, over: Base) -> Swept {
    crate::host::serve::tests::inline(|| sweep(seed, prior, draws, shape, over))
        .unwrap_or_else(|failure| panic!("seed {seed} prior {prior} {shape:?} {over:?}: {failure}"))
}

fn clean(name: &str, swept: &Swept) -> Result<(), String> {
    let lines: Vec<&String> = (swept.lines.iter())
        .filter(|line| line.contains("MARKS") || line.contains("ENDED"))
        .collect();
    let marked = (swept.rows.iter())
        .filter(|row| !row.marks.is_empty())
        .count();
    if !lines.is_empty() || marked != 0 {
        return Err(format!("{name}: {marked} cuts marked: {lines:#?}"));
    }
    match swept.cuts {
        0 => Err(format!("{name}: the sweep cut no tenure")),
        _ => Ok(()),
    }
}

fn unmarked(name: &str, swept: &Swept) {
    if let Err(failure) = clean(name, swept) {
        panic!("{failure}");
    }
}

fn failure_of(name: &str, swept: &Swept) -> String {
    clean(name, swept).expect_err("the planted defect fails the case's judgment")
}

/// The blocks of a FILL and of the INVALIDATE behind it both stand whole at each of four cuts. The cut adds the REMOVE
/// where it landed the INVALIDATE's own block, alone or behind the FILL's, and not where it landed no block or the FILL's
/// alone. Where the FILL is the last change, a cut that landed the FILL's block adds no REMOVE, alone or behind the
/// INVALIDATE's.
#[test]
fn a_cut_credits_its_last_invalidate_only_where_it_landed_that_change_s_block() {
    let gained = [Mutation::Fill(1, vec![1]), Mutation::Invalidate(1)];
    let [fill, removal] = [6, 7].map(|lsn| u64::from(crate::storage::warm_sim::block_unit(lsn)));
    let landed = [&[][..], &[fill], &[removal], &[fill, removal]];
    let added = landed.map(|own| landed_removal(&gained, &[7, 8], own));
    assert_eq!(added, [false, false, true, true]);
    let [filled, removed] = gained;
    let (gained, [ahead, last]) = ([removed, filled], [fill, removal]);
    let added = [&[last][..], &[ahead, last]].map(|own| landed_removal(&gained, &[7, 8], own));
    assert_eq!(added, [false, false], "the last change is a FILL");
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
        (unnamed.iter()).all(|row| row.prefix.is_some() && row.shown == 0),
        "{unnamed:#?}"
    );
}

#[test]
fn a_cut_at_every_round_taken_over_by_the_standby_serves_a_durable_prefix_of_the_ledger() {
    let shape = Shape {
        takeover: true,
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1), (1, 3)] {
        unmarked("takeover", &swept(seed, prior, 4, shape, Base::Warm));
    }
}

#[test]
fn a_cut_at_every_round_under_store_faults_restarts_on_a_durable_prefix_of_the_ledger() {
    let shape = Shape {
        faults: Some(7),
        ..PLAIN
    };
    for (seed, prior) in [(1, 0), (2, 1), (1, 3)] {
        unmarked("store faults", &swept(seed, prior, 4, shape, Base::Warm));
    }
}

#[test]
fn a_cut_at_every_round_of_a_warm_restart_and_of_a_cold_open_leaves_a_volume_that_opens() {
    use crate::host::serve::tests::inline;
    inline(|| {
        let base = warm_volume_certified(0);
        const DRAWS: u64 = 8;
        let warm = swept_open("warm", &base, &warm_objects());
        unmarked("warm restart", &warm);
        assert_eq!(quiet(&base, &warm), Ok(()), "{:#?}", warm.lines);
        let base = dropped_volume().unwrap_or_else(|failure| panic!("{failure}"));
        assert_eq!(writes_to_live(&base), Ok(2), "the two roots");
        let cold = sweep_open("cold", &base, &Held::new(), DRAWS)
            .unwrap_or_else(|failure| panic!("{failure}"));
        unmarked("cold open", &cold);
        for root in ["root:0", "root:1"] {
            assert!(
                cold.reached(root, root) > 0,
                "{root} landed in none of {DRAWS} draws a round: a draw folds its write's ordinal, which the second reading of the delta region moves by the count of its reads, so the sweep draws eight where it drew four"
            );
            assert!(cold.reached(root, "") > 0, "{root} kept its old bytes");
        }
    });
}

#[test]
fn control_a_bring_up_that_ends_short_of_live_ahead_of_a_cut_fails_the_open_sweep() {
    use crate::host::serve::tests::{inline, warm_volume_with};
    inline(|| {
        let (store, media, _) = warm_volume_with(true);
        let base = (store, media);
        let reached = rounds_to_refusal(&base).expect("a bring-up that ends short of Live");
        let failure = sweep_open("damaged", &base, &Held::new(), 4)
            .expect_err("a bring-up that ends short of Live reaches no later cut");
        let opening = format!("damaged round {reached} seed 0: the bring-up ended Held");
        assert!(failure.starts_with(&opening), "{failure}");
        assert!(failure.ends_with("ahead of the cut"), "{failure}");
    });
}

#[test]
fn control_an_open_sweep_of_zero_draws_is_refused_ahead_of_its_first_round() {
    crate::host::serve::tests::inline(|| {
        let base = warm_volume_certified(0);
        let swept = sweep_open("warm", &base, &warm_objects(), 0);
        assert_eq!(
            swept.map(|swept| swept.cuts),
            Err("warm: a sweep of zero draws cuts no bring-up".to_owned())
        );
    });
}

#[test]
fn control_a_write_behind_the_last_round_s_sample_fails_the_quiet_restart() {
    crate::host::serve::tests::inline(|| {
        let base = warm_volume_certified(0);
        let warm = swept_open("warm", &base, &warm_objects());
        assert_eq!(quiet(&base, &warm), Ok(()));
        let failure = planted(Planted::Write, || quiet(&base, &warm))
            .expect_err("the planted write fails the quiet restart's judgment");
        assert!(
            failure.contains("the uncut restart reached Live behind 1 accepted write commands"),
            "{failure}"
        );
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
            let swept = crate::host::serve::tests::inline(|| chain(seed, 8, shape, 40, Base::Warm));
            unmarked("chain", &swept);
        }
    }
    for ahead in [false, true] {
        let shape = Shape { ahead, ..PLAIN };
        AHEAD.set(0);
        let swept = crate::host::serve::tests::inline(|| chain(1, 8, shape, 40, Base::Warm));
        unmarked("chain", &swept);
        assert_eq!(
            AHEAD.get() > 0,
            ahead,
            "the turns of seed 1 on which a publication came due with more than the margin left to the capacity"
        );
    }
}

fn ended_chain(ahead: u64, shape: Shape, ended: &str) -> (bool, Option<Exit>) {
    let swept = planted(Planted::Ends(ahead), || {
        crate::host::serve::tests::inline(|| chain(1, 8, shape, 40, Base::Warm))
    });
    let failure = failure_of("chain", &swept);
    assert!(failure.contains(ended), "{failure}");
    let [row] = &swept.rows[..] else {
        panic!("the chain runs on behind its first tenure: {failure}");
    };
    assert_eq!(row.marks, [ended], "{failure}");
    (row.cut, row.ended.clone())
}

const FAULTED: Shape = Shape {
    faults: Some(0),
    ..PLAIN
};

#[test]
fn control_a_tenure_that_ends_deposed_one_round_ahead_of_its_drawn_cut_fails_the_chain() {
    let ended = "ENDED: the tenure ended Deposed ahead of its drawn round";
    for shape in [PLAIN, FAULTED] {
        assert_eq!(ended_chain(1, shape, ended), (true, Some(Exit::Deposed)));
    }
}

#[test]
fn control_a_faulted_tenure_that_ends_deposed_with_its_teardown_ahead_of_its_drawn_cut_fails_the_chain()
 {
    let ended = "ENDED: the tenure ended Deposed ahead of its drawn round";
    assert_eq!(
        ended_chain(11, FAULTED, ended),
        (false, Some(Exit::Deposed))
    );
}

#[test]
fn control_a_tenure_that_unwinds_behind_its_cut_fails_its_sweep_and_its_chain() {
    use crate::host::serve::tests::inline;
    let unwound = |text: &str, opening: &str| {
        text.starts_with(opening) && text.ends_with(": the tenure unwound behind its cut")
    };
    let warm = planted(Planted::Unwound, || {
        inline(|| sweep(1, 0, 1, PLAIN, Base::Warm))
    });
    let failure = warm.expect_err("the first cut tenure unwinds");
    assert!(
        unwound(&failure, "round 15 cut seed 0: panicked at "),
        "{failure}"
    );
    let swept = planted(Planted::Unwound, || {
        inline(|| chain(1, 8, PLAIN, 40, Base::Warm))
    });
    let failure = failure_of("chain", &swept);
    let [row] = &swept.rows[..] else {
        panic!("the chain runs on behind its first tenure: {failure}");
    };
    let [mark] = &row.marks[..] else {
        panic!("the row holds another count of marks than one: {row:?}");
    };
    assert!(unwound(mark, "ENDED: panicked at "), "{mark}");
    assert_eq!((row.cut, row.ended.clone()), (true, None), "{row:?}");
}

#[test]
fn control_an_uncut_tenure_whose_teardown_keeps_the_owner_fails_its_sweep() {
    let kept = planted(Planted::Blocked, || {
        crate::host::serve::tests::inline(|| sweep(1, 0, 1, PLAIN, Base::Warm))
    });
    let failure = kept.expect_err("the teardown of the uncut tenure keeps the owner");
    assert_eq!(
        failure,
        "the tenure ended Stopped and its teardown kept the owner"
    );
}

fn block_pairs(rows: &[Row]) -> Result<Vec<(&Row, &Row)>, String> {
    let lands = |row: &Row, (unit, count): (u64, u64)| {
        (unit..unit + count).any(|unit| row.changed.contains(&unit))
    };
    let block_of = |row: &Row| {
        (row.waits.iter().copied()).find(|&(unit, _)| region_of(unit).starts_with("delta"))
    };
    let mut pairs = Vec::new();
    for landed in rows {
        let Some(block) = block_of(landed).filter(|&block| lands(landed, block)) else {
            continue;
        };
        let beside = |row: &Row| -> Vec<u64> {
            let mut units: Vec<u64> = (row.changed.iter().copied())
                .filter(|unit| !(block.0..block.0 + block.1).contains(unit))
                .collect();
            units.sort_unstable();
            units
        };
        let kept = |row: &&Row| {
            row.round == landed.round
                && row.waits == landed.waits
                && !lands(row, block)
                && beside(row) == beside(landed)
        };
        let paired = pairs.len();
        for kept in rows.iter().filter(kept) {
            match (landed.prefix, kept.prefix) {
                (Some(longer), Some(shorter)) if longer > shorter => pairs.push((landed, kept)),
                (Some(_), Some(_)) => {
                    return Err(format!(
                        "the landed block serves prefix {:?}, no longer than the kept block's {:?}: {landed:?} against {kept:?}",
                        landed.prefix, kept.prefix
                    ));
                }
                (None, _) | (_, None) => {
                    return Err(format!(
                        "a draw of the pair served no prefix: {landed:?} against {kept:?}"
                    ));
                }
            }
        }
        if pairs.len() == paired {
            return Err(format!(
                "round {} draw {}: the landed block has no kept draw that changed the same units beside it",
                landed.round, landed.draw
            ));
        }
    }
    Ok(pairs)
}

/// A record from [`GROWN_SEED`] spans two delta blocks.
#[test]
fn a_cut_between_the_two_blocks_of_a_record_restarts_on_a_prefix_that_ends_ahead_of_the_record() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the seed's two-block record lands its full block in a round of a tenure that reuses no slot",
    );
    let swept = swept(GROWN_SEED, 0, GROWN_DRAWS, GROWN, Base::Warm);
    unmarked("grown", &swept);
    let pairs = block_pairs(&swept.rows).unwrap_or_else(|failure| panic!("{failure}"));
    let last = (pairs.iter().map(|(landed, _)| landed.round).max())
        .expect("a round whose full block landed in one draw and kept its old bytes in another");
    let behind: Vec<&Row> = (swept.rows.iter())
        .filter(|row| row.round > last && !row.waiting.contains("delta"))
        .collect();
    assert!(!behind.is_empty(), "cuts behind the full block's write");
    let at_the_record = |row: &&&Row| {
        pairs.iter().all(|(landed, _)| row.prefix == landed.prefix)
            && row.prefix.is_some_and(|prefix| prefix < row.ledger)
    };
    assert_eq!(
        behind.iter().filter(at_the_record).count(),
        behind.len(),
        "{behind:#?}"
    );
}

#[test]
fn control_a_landed_block_that_serves_no_longer_prefix_than_its_kept_draw_fails_its_pairing() {
    let block = (0..layout().units)
        .find(|&unit| region_of(unit).starts_with("delta"))
        .expect("a delta unit");
    let payload = layout().units;
    let row = |round, draw, changed: &[u64], prefix| Row {
        round,
        draw,
        waits: vec![(block, 1), (payload, 2)],
        changed: changed.to_vec(),
        named: true,
        ledger: 12,
        prefix,
        cut: true,
        ..Row::default()
    };
    let whole = [block, payload, payload + 1];
    let both = [row(5, 0, &whole, Some(9)), row(5, 1, &whole[1..], Some(5))];
    assert_eq!(block_pairs(&both).map(|pairs| pairs.len()), Ok(1));
    let alone = [row(5, 2, &[block], Some(4)), row(5, 3, &[], Some(4))];
    let rows: Vec<Row> = both.into_iter().chain(alone).collect();
    let failure = block_pairs(&rows).expect_err("the second pair's landed block serves prefix 4");
    assert!(
        failure.contains("no longer than the kept block's Some(4)"),
        "{failure}"
    );
    let unserved = [row(5, 0, &[block], Some(9)), row(5, 1, &[], None)];
    let failure = block_pairs(&unserved).expect_err("the kept draw served no prefix");
    assert!(
        failure.contains("a draw of the pair served no prefix"),
        "{failure}"
    );
    let unpaired =
        "round 5 draw 0: the landed block has no kept draw that changed the same units beside it";
    for (name, kept) in [
        (
            "the payload write kept its old bytes",
            row(5, 1, &[], Some(4)),
        ),
        (
            "one unit of the payload write changed",
            row(5, 1, &whole[2..], Some(4)),
        ),
        ("a draw of another round", row(6, 1, &whole[1..], Some(4))),
    ] {
        let rows = [row(5, 0, &whole, Some(9)), kept];
        assert_eq!(
            block_pairs(&rows).map(|pairs| pairs.len()),
            Err(unpaired.to_owned()),
            "{name}"
        );
    }
}

fn under(plant: Planted, shape: Shape) -> Swept {
    planted(plant, || swept(1, 0, 4, shape, Base::Warm))
}

#[test]
fn control_a_replay_that_drops_every_insert_fails_the_warm_sweep_at_every_cut() {
    let dropped = under(Planted::Replay(ReplayPlant::DropInserts), PLAIN);
    let failure = failure_of("warm", &dropped);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
    assert_eq!(dropped.marked("PREFIX"), dropped.rows.len());
}

#[test]
fn a_delayed_drop_that_lands_on_the_restart_s_first_read_is_judged_by_the_record_the_restart_read()
{
    let swept = under(Planted::Delayed, PLAIN);
    assert!(!swept.rows.is_empty());
    assert!(swept.rows.iter().all(|row| row.named), "{:#?}", swept.lines);
    let cold = |line: &&String| line.contains(" cold installed ");
    assert_eq!(
        swept.lines.iter().filter(cold).count(),
        swept.rows.len(),
        "{:#?}",
        swept.lines
    );
    assert_eq!(swept.marked("PATH"), 0, "{:#?}", swept.lines);
    let prompt = crate::sim::unwind::caught(|| under(Planted::Prompt, PLAIN));
    let panic = prompt.expect_err("the drop commits in the store ahead of the first restart");
    assert!(
        panic.ends_with(": the delayed drop committed ahead of the restart"),
        "{panic}"
    );
}

#[test]
fn control_a_replay_that_excludes_nothing_fails_the_warm_sweep() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the planted replay restores a removed entry over units that no later object took",
    );
    for prior in [0, 1] {
        unmarked("warm", &swept(1, prior, 4, PLAIN, Base::Warm));
    }
    let plant = Planted::Replay(ReplayPlant::NoExclusion);
    let unexcluded = under(plant, PLAIN);
    let failure = failure_of("warm", &unexcluded);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
    assert!(failure.contains("DURABLE: the served prefix"), "{failure}");
    let later = planted(plant, || swept(1, 1, 4, PLAIN, Base::Warm));
    let failure = failure_of("warm behind a tenure", &later);
    assert!(failure.contains("BYTES: object"), "{failure}");
}

#[test]
fn control_a_replay_that_drops_intact_inserts_fails_the_warm_sweep() {
    let dropped = under(Planted::Replay(ReplayPlant::DropIntact), PLAIN);
    let failure = failure_of("warm", &dropped);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
}

#[test]
fn control_a_lost_durable_delta_block_fails_the_warm_sweep() {
    let lost = under(Planted::DurableBlock, PLAIN);
    let failure = failure_of("warm", &lost);
    assert!(failure.contains("DURABLE: the served prefix"), "{failure}");
    assert!(
        failure.contains("OPENS: the restart ended short of Live"),
        "{failure}"
    );
}

#[test]
fn control_a_lost_durable_delta_block_ends_a_wide_and_a_saved_table_restart_short_of_live() {
    let wide = planted(Planted::DurableBlock, || {
        swept(1, 1, 8, TWO_UNITS, Base::Warm)
    });
    let sealed = planted(Planted::DurableBlock, || {
        swept(1, 1, 8, PLAIN, Base::Sealed)
    });
    for (name, swept) in [("two-unit bodies", &wide), ("sealed", &sealed)] {
        let failure = failure_of(name, swept);
        assert!(
            failure.contains("OPENS: the restart ended short of Live"),
            "{failure}"
        );
        assert_eq!(swept.marked("PANIC"), 0, "{failure}");
        let dropped = swept.rows.iter().filter(|row| row.dropped).count();
        assert_eq!(dropped, swept.marked("OPENS"), "{failure}");
    }
}

#[test]
fn control_flipped_payload_bytes_fail_the_warm_sweep_at_every_cut() {
    let flipped = under(Planted::Payload, PLAIN);
    let failure = failure_of("warm", &flipped);
    assert!(failure.contains("GET: object"), "{failure}");
    assert_eq!(flipped.marked("GET"), flipped.rows.len());
}

#[test]
fn control_coverage_pages_rolled_back_behind_a_cut_fail_the_covered_sweep() {
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    let paged = under(Planted::Pages, covering);
    let failure = failure_of("covered", &paged);
    assert!(failure.contains("COVERED: object"), "{failure}");
}

#[test]
fn control_a_replace_excluded_by_its_first_block_alone_fails_the_grown_sweep() {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the planted partial record changes the served set of a tenure that reuses no slot",
    );
    unmarked(
        "grown",
        &swept(GROWN_SEED, 0, GROWN_DRAWS, GROWN, Base::Warm),
    );
    let plant = Planted::Replay(ReplayPlant::PartialRecord);
    let partial = planted(plant, || {
        swept(GROWN_SEED, 0, GROWN_DRAWS, GROWN, Base::Warm)
    });
    let failure = failure_of("grown", &partial);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
}

#[test]
fn the_grown_sweep_reaches_no_state_the_hole_skipping_or_the_span_blind_replay_changes() {
    let run = || swept(GROWN_SEED, 0, GROWN_DRAWS, GROWN, Base::Warm);
    let unplanted = run();
    unmarked("grown", &unplanted);
    for plant in [ReplayPlant::SkipHoles, ReplayPlant::SpanBlind] {
        let swept = planted(Planted::Replay(plant), run);
        assert_eq!(
            swept.rows, unplanted.rows,
            "{plant:?} changes a restart of the grown sweep"
        );
        assert_eq!(clean("grown", &swept), Ok(()), "{plant:?}");
    }
}

#[test]
fn a_plant_is_cleared_when_its_body_returns_and_when_it_unwinds() {
    let plant = Planted::Replay(ReplayPlant::DropInserts);
    let set = || crate::storage::warm_sim::REPLAY_PLANT.with(Cell::get);
    assert_eq!(
        planted(plant, || replaying(set)),
        Some(ReplayPlant::DropInserts)
    );
    assert_eq!((PLANTED.get(), set()), (None, None));
    let unwinding = || {
        planted(plant, || {
            replaying(|| -> () { panic!("a body that unwinds") })
        })
    };
    assert!(crate::sim::unwind::caught(unwinding).is_err());
    assert_eq!((PLANTED.get(), set()), (None, None));
}

fn displaced(seed: u64, prior: usize) -> Swept {
    let shape = Shape {
        returned: true,
        ..PLAIN
    };
    swept(seed, prior, 4, shape, Base::Warm)
}

#[test]
fn a_displaced_owner_s_restart_behind_a_takeover_behind_each_cut_ends_deposed_and_writes_nothing() {
    for (seed, prior) in [(1, 0), (2, 1), (1, 3)] {
        unmarked("returned", &displaced(seed, prior));
    }
}

#[test]
fn control_a_restart_that_accepts_another_owner_s_record_fails_the_displaced_owner_s_sweep_at_every_cut()
 {
    use crate::failover::restart::tests::Plant;
    let swept = planted(Planted::Restart(Plant::NoDeposition), || displaced(1, 0));
    let failure = failure_of("returned", &swept);
    assert!(
        failure.contains("RETURNED: the displaced owner reached Live"),
        "{failure}"
    );
    assert!(
        failure.contains("WROTE: the displaced owner's restart committed"),
        "{failure}"
    );
    assert!(
        failure.contains("WROTE: the displaced owner's restart issued a reservation command"),
        "{failure}"
    );
    assert_eq!(swept.marked("RETURNED"), swept.rows.len());
    for wrote in [
        "WROTE: the displaced owner's restart committed store writes",
        "WROTE: the displaced owner's restart issued a reservation command",
        "WROTE: the displaced owner's restart changed the reservation table",
    ] {
        assert_eq!(swept.marked(wrote), swept.rows.len(), "{wrote}");
    }
}

#[test]
fn control_a_reservation_table_changed_with_no_command_is_marked_as_the_table_s_change() {
    let swept = planted(Planted::Table, || displaced(1, 0));
    let table = "WROTE: the displaced owner's restart changed the reservation table";
    let failure = failure_of("returned", &swept);
    assert!(failure.contains(table), "{failure}");
    assert_eq!(swept.marked(table), swept.rows.len());
    let command = "WROTE: the displaced owner's restart issued a reservation command";
    assert_eq!(swept.marked(command), 0, "{failure}");
}

#[test]
fn control_a_probe_whose_tenure_ends_ahead_of_its_last_get_fails_each_sweep_that_reads_it() {
    use crate::host::serve::tests::inline;
    let ended = under(Planted::Probe(4), PLAIN);
    let failure = failure_of("warm", &ended);
    assert!(
        failure.contains("GET: object 12 ended unanswered: the tenure ended Deposed"),
        "{failure}"
    );
    for row in &ended.rows {
        for n in KEYS {
            let marked: &[&str] = if n > 4 { &[UNANSWERED] } else { &[] };
            assert_eq!(row.gets(n), marked, "object {n} of {row:?}");
        }
    }
    inline(|| {
        let base = dropped_volume().unwrap_or_else(|failure| panic!("{failure}"));
        let probe = || swept_open("cold", &base, &Held::new());
        let cold = planted(Planted::Probe(0), probe);
        let failure = failure_of("cold open", &cold);
        assert!(failure.contains("SERVED: the restart serves"), "{failure}");
        assert_eq!(cold.marked("SERVED"), cold.rows.len());
    });
    let earlier = planted(Planted::Probe(0), || {
        inline(|| sweep_stale_tenures(1, 2)).unwrap_or_else(|failure| panic!("{failure}"))
    });
    let failure = failure_of("earlier tenure's image", &earlier);
    let cold = "COLD: the restart behind the drop leaves 12 keys without a clean Missing";
    assert!(failure.contains(cold), "{failure}");
    let (dropped, opened): (Vec<&Row>, Vec<&Row>) =
        earlier.rows.iter().partition(|row| row.dropped);
    assert!(!dropped.is_empty() && !opened.is_empty());
    for row in dropped {
        assert!(row.marks.iter().any(|mark| mark == cold), "{row:?}");
    }
    for row in opened {
        for n in KEYS {
            assert_eq!(row.gets(n), [UNANSWERED], "object {n} of {row:?}");
        }
    }
}

#[test]
fn control_a_probe_whose_last_serving_turn_unwinds_fails_the_warm_sweep_at_every_cut() {
    let unwound = under(Planted::Turn, PLAIN);
    let failure = failure_of("warm", &unwound);
    let turn = "the restart's tenure unwound in a serving turn behind 12 answered GETs";
    assert!(failure.contains(turn), "{failure}");
    for row in &unwound.rows {
        assert_eq!(row.marks, ["PANIC: the restart panicked"], "{row:?}");
    }
}

#[test]
fn control_a_capture_that_overflowed_fails_the_sweep_at_the_first_cut_that_finds_a_write_waiting() {
    use crate::host::serve::tests::inline;
    const WAITING: u64 = 19;
    let base = warm_volume_certified(0);
    let cut_at = |offset| {
        let volume = (copied_store(&base.0), copied_media(&base.1));
        let (mut choices, mut fills) = (Choices::of(1), 0);
        let (held, cut) = (warm_objects(), Some((offset, 0)));
        inline(|| {
            tenure(
                volume,
                &held,
                &mut choices,
                &mut fills,
                PLAIN,
                &Start::Owner,
                cut,
            )
        })
        .unwrap_or_else(|failure| panic!("a cut {offset} rounds in: {failure}"))
    };
    let first = (0..)
        .map(cut_at)
        .map_while(|left| left.cut.then_some(left))
        .find(|left| !left.waiting.is_empty())
        .expect("a cut ahead of the clean stop of seed 1's tenure that finds a write waiting");
    assert!(first.rounds > first.first, "cuts ahead of the first write");
    assert_eq!(
        first.rounds, WAITING,
        "the round of the first cut, taken round by round from the tenure's first, that finds a write waiting"
    );
    let warm = planted(Planted::Overflow, || {
        inline(|| sweep(1, 0, 1, PLAIN, Base::Warm))
    });
    let failure = warm.expect_err("the capture of the planted tenure overflows");
    let opening = format!("round {WAITING} cut seed 0: the capture overflowed");
    assert!(failure.starts_with(&opening), "{failure}");
}

#[test]
fn control_a_capture_that_lost_a_waiting_write_s_submit_fails_each_sweep_that_reads_it() {
    use crate::host::serve::tests::inline;
    const LOST: &str = "the capture holds no submit of the waiting write";
    let warm = planted(Planted::Capture, || {
        inline(|| sweep(1, 0, 1, PLAIN, Base::Warm))
    });
    let failure = warm.expect_err("a cut of the warm tenure finds a write waiting");
    assert!(failure.contains(LOST), "{failure}");
    inline(|| {
        let base = dropped_volume().unwrap_or_else(|failure| panic!("{failure}"));
        let open = || sweep_open("cold", &base, &Held::new(), 1);
        let cold = planted(Planted::Capture, open);
        let failure = cold.expect_err("a cut of the cold open finds a write waiting");
        assert!(failure.contains(LOST), "{failure}");
    });
}

fn older_image(seed: u64, prior: usize) -> Swept {
    crate::host::serve::tests::inline(|| sweep_stale(seed, prior, &[1, 3, 8, 21]))
        .unwrap_or_else(|failure| panic!("seed {seed} prior {prior}: {failure}"))
}

#[test]
fn a_restart_over_an_older_image_under_a_newer_record_serves_a_certified_prefix_or_drops_and_opens_cold()
 {
    let mut floors = 0;
    for (seed, prior) in [(1, 0), (2, 1), (1, 3)] {
        let swept = older_image(seed, prior);
        unmarked("older image", &swept);
        let (dropped, opened): (Vec<&Row>, Vec<&Row>) =
            swept.rows.iter().partition(|row| row.dropped);
        assert!(!opened.is_empty(), "seed {seed}: no warm open");
        assert!(!dropped.is_empty(), "seed {seed}: no refused restart");
        let cold = |line: &&String| line.contains("-> Short") && line.contains("installed 0");
        assert_eq!(
            swept.lines.iter().filter(cold).count(),
            dropped.len(),
            "seed {seed}: a refused restart without a cold open behind its drop: {:#?}",
            swept.lines
        );
        floors += opened.iter().filter(|row| row.certified > 0).count();
    }
    assert!(
        floors > 0,
        "no warm open over a certified prefix above zero: behind three prior tenures the record's certified end \
         stands above zero at six cuts that open warm; behind none and behind one a publication comes ahead \
         of the step that certifies"
    );
}

#[test]
fn control_a_drop_behind_another_refusal_than_a_stale_write_fails_the_judgment_of_the_stale_sweeps()
{
    use crate::host::serve::tests::inline;
    let refused = |refusal: Option<&OpenReason>| {
        format!(
            "REFUSED: the fallback dropped behind {refusal:?}, which is no load refused as StaleWrite"
        )
    };
    for stale in [
        OpenReason::Load(LoadRefusal::StaleWrite),
        OpenReason::Caused(LoadRefusal::StaleWrite, crate::storage::LoadCause::Saved),
    ] {
        assert_eq!(refusal_mark(Some(&stale)), None, "{stale:?}");
    }
    for other in [Some(UNREADABLE), Some(OpenReason::OpenedCold), None] {
        let mark = refusal_mark(other.as_ref());
        assert_eq!(mark, Some(refused(other.as_ref())), "{other:?}");
    }
    let older = planted(Planted::Unreadable, || older_image(1, 0));
    let earlier = planted(Planted::Unreadable, || {
        inline(|| sweep_stale_tenures(1, 2)).unwrap_or_else(|failure| panic!("{failure}"))
    });
    let mark = refused(Some(&UNREADABLE));
    for (name, swept) in [
        ("older image", &older),
        ("earlier tenure's image", &earlier),
    ] {
        let failure = failure_of(name, swept);
        assert!(failure.contains(&mark), "{failure}");
        let (dropped, opened): (Vec<&Row>, Vec<&Row>) =
            swept.rows.iter().partition(|row| row.dropped);
        assert!(!dropped.is_empty(), "{name}: no refused restart");
        for row in dropped {
            assert_eq!(row.marks, [mark.as_str()], "{name}: {row:?}");
        }
        for row in opened {
            assert!(row.marks.is_empty(), "{name}: {row:?}");
        }
    }
}

#[test]
fn control_a_replay_that_drops_every_insert_fails_the_older_image_sweep() {
    let plant = Planted::Replay(ReplayPlant::DropInserts);
    let swept = planted(plant, || older_image(1, 0));
    let failure = failure_of("older image", &swept);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
}

#[test]
fn control_a_fallback_that_keeps_the_checkpoint_on_the_first_refusal_fails_each_stale_row_behind_it()
 {
    let kept = "KEPT: the store's record names a checkpoint behind the fallback's drop";
    let older = planted(Planted::Kept, || older_image(1, 0));
    let earlier = planted(Planted::Kept, || {
        crate::host::serve::tests::inline(|| sweep_stale_tenures(1, 2))
            .unwrap_or_else(|failure| panic!("{failure}"))
    });
    for (name, swept) in [
        ("older image", &older),
        ("earlier tenure's image", &earlier),
    ] {
        let failure = failure_of(name, swept);
        assert!(failure.contains(kept), "{failure}");
        let dropped: Vec<&Row> = swept.rows.iter().filter(|row| row.dropped).collect();
        assert!(!dropped.is_empty(), "{name}");
        let read = "KEPT: the restart behind the drop read a record that names a checkpoint";
        let held = "HELD: the restart behind the drop ended short of Live";
        let mut live = 0;
        for row in dropped {
            assert!(row.marks.iter().any(|mark| mark == kept), "{row:?}");
            let short = row.marks.iter().any(|mark| mark == held);
            let named = row.marks.iter().any(|mark| mark == read);
            assert_ne!(short, named, "{row:?}");
            live += usize::from(named);
        }
        assert!(
            live > 0,
            "{name}: no restart behind a kept checkpoint reached Live"
        );
    }
}

#[test]
fn control_a_restart_behind_a_drop_that_read_a_named_record_is_marked_whatever_it_serves() {
    let live = |warm, named| Opened::Live {
        reason: String::new(),
        warm,
        named,
        installed: String::new(),
        served: KEYS.map(|n| (n, Got::Missing)).collect(),
    };
    let kept = "KEPT: the restart behind the drop read a record that names a checkpoint";
    let cold = "PATH: the restart opened cold where the record it read asks a warm open";
    let warm = "PATH: the restart opened warm where the record it read asks a cold open";
    for (next, marks) in [
        (live(false, Named::Nothing), vec![]),
        (live(true, Named::Checkpoint), vec![kept]),
        (live(false, Named::Checkpoint), vec![kept, cold]),
        (live(true, Named::Nothing), vec![warm]),
    ] {
        assert_eq!(behind_drop(&next), marks, "{next:?}");
    }
}

#[test]
fn a_restart_over_an_earlier_tenure_s_image_under_a_later_record_drops_and_opens_cold() {
    let swept = crate::host::serve::tests::inline(|| sweep_stale_tenures(1, 2))
        .unwrap_or_else(|failure| panic!("{failure}"));
    unmarked("earlier tenure's image", &swept);
    let earlier: Vec<&Row> = swept.rows.iter().filter(|row| row.draw > 0).collect();
    assert!(!earlier.is_empty());
    let kept: Vec<&&Row> = earlier.iter().filter(|row| !row.dropped).collect();
    assert!(
        kept.is_empty(),
        "a restart over an earlier tenure's image without a drop: {kept:#?}"
    );
    let own = swept.rows.len() - earlier.len();
    let drops = swept.rows.iter().filter(|row| row.dropped).count();
    assert!(
        drops > earlier.len() && drops < earlier.len() + own,
        "{drops} drops of {} pairs over an earlier tenure's image and {own} over the cut tenure's",
        earlier.len()
    );
    let cold = |line: &&String| line.contains("-> Short") && line.contains("installed 0");
    assert_eq!(
        swept.lines.iter().filter(cold).count(),
        drops,
        "{:#?}",
        swept.lines
    );
}

const TWO_UNITS: Shape = Shape {
    body: 6000,
    ..PLAIN
};

const COVERING: Shape = Shape {
    cover: true,
    ..PLAIN
};

const CLOSING: Shape = Shape {
    closing: true,
    ..PLAIN
};

const CLOSING_TWO_UNITS: Shape = Shape {
    closing: true,
    ..TWO_UNITS
};

struct SingleReach {
    plain: Swept,
    wide: Swept,
    covered: Swept,
    cold: Swept,
    chained: Swept,
}

fn single_reach(kind: Kind, seed: u64) -> Result<SingleReach, String> {
    use crate::host::serve::tests::inline;
    let swept = |name: &str, prior, shape, over| {
        inline(|| sweep(seed, prior, 4, shape, over))
            .map_err(|failure| format!("seed {seed} {name}: {failure}"))
    };
    Ok(SingleReach {
        plain: swept("plain", 1, CLOSING, Base::Single(kind))?,
        wide: swept("two-unit", 1, CLOSING_TWO_UNITS, Base::Single(kind))?,
        covered: swept("covered", 0, COVERING, Base::Single(kind))?,
        cold: swept("cold", 0, CLOSING, Base::Blank(kind))?,
        chained: inline(|| chain(seed, 8, PLAIN, 40, Base::Single(kind))),
    })
}

impl SingleReach {
    fn each(&self) -> [(&'static str, &Swept); 5] {
        [
            ("plain", &self.plain),
            ("two-unit", &self.wide),
            ("covered", &self.covered),
            ("cold", &self.cold),
            ("chain", &self.chained),
        ]
    }

    fn line(&self, seed: u64) -> Result<(String, [usize; 2]), String> {
        for (name, swept) in self.each() {
            clean(name, swept).map_err(|failure| format!("seed {seed}: {failure}"))?;
        }
        let count = |swept: &Swept, of: fn(&&Row) -> bool| swept.rows.iter().filter(of).count();
        let short = count(&self.plain, |row| {
            row.prefix.is_some_and(|prefix| prefix < row.ledger)
        });
        let floored = count(&self.plain, |row| row.durable > 0);
        let double = count(&self.wide, |row| {
            let changed = |&(unit, units): &(u64, u64)| {
                let under = |at: &u64| (unit..unit + units).contains(at);
                units == 2
                    && region_of(unit).starts_with("payload")
                    && row.changed.iter().any(under)
            };
            row.waits.iter().any(changed)
        });
        let covers = count(&self.covered, |row| row.covered > 0);
        let ahead = count(&self.cold, |row| !row.named);
        let acknowledged = count(&self.cold, |row| !row.named && row.ledger > 0);
        let unserved = count(&self.cold, |row| !row.named && row.shown == 0);
        let behind = count(&self.cold, |row| row.named && row.shown > 0);
        let ledgers = count(&self.chained, |row| row.cut && row.ledger > 0);
        if unserved != ahead {
            return Err(format!(
                "seed {seed} cold: {} cuts ahead of the first named checkpoint serve an object",
                ahead - unserved
            ));
        }
        if acknowledged == 0 {
            return Err(format!(
                "seed {seed} cold: no cut ahead of the first named checkpoint holds an acknowledged mutation"
            ));
        }
        let mut identity = 0xcbf2_9ce4_8422_2325_u64;
        let lines = self.each().into_iter().flat_map(|(_, swept)| &swept.lines);
        for byte in lines.flat_map(|line| line.bytes()) {
            identity = (identity ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
        let cuts = self.each().map(|(_, swept)| swept.cuts);
        let line = format!(
            "single-reach cuts: seed {seed}: every restart served a durable prefix; plain {} cuts, {short} short of \
             the ledger and {floored} over a durable floor; two-unit {} cuts, {double} that changed payload bytes \
             under a waiting two-unit write; covered {} cuts, {covers} behind an acknowledged cover; cold {} cuts, \
             {ahead} ahead of the first named checkpoint and {behind} behind it over a served object; chain {} \
             cuts, {ledgers} over a ledger; identity {identity:016x}",
            cuts[0], cuts[1], cuts[2], cuts[3], cuts[4],
        );
        Ok((line, [cuts.iter().sum(), ledgers]))
    }
}

fn named(kind: Kind) -> &'static str {
    match kind.0 {
        Reach::Instance => "",
        Reach::Attached => "Attached ",
        Reach::Shared => panic!("a single-reach history runs no record of shared reach"),
    }
}

pub(crate) fn single_reach_cuts(
    kind: Kind,
    seeds: std::ops::RangeInclusive<u64>,
) -> Result<Vec<String>, String> {
    let named = named(kind);
    let mut lines = Vec::new();
    let (mut total, mut chained) = (0, 0);
    for seed in seeds.clone() {
        let (line, [cuts, ledgers]) = single_reach(kind, seed)?.line(seed)?;
        lines.push(line.replacen("seed ", &format!("{named}seed "), 1));
        total += cuts;
        chained += ledgers;
    }
    if chained == 0 {
        return Err(format!(
            "{named}chain: no chained cut of {seeds:?} fell over a ledger"
        ));
    }
    lines.push(format!(
        "single-reach cuts: {named}{} seeds; {total} cuts, {chained} chained cuts over a ledger, each restart on a \
         durable prefix of its ledger",
        seeds.count()
    ));
    Ok(lines)
}

#[test]
fn a_maintained_single_reach_sweep_reaches_each_count_of_the_unmaintained_one_and_takes_a_returned_unit_again()
 {
    let swept = |kind| {
        let (line, pool) = pooled(|| {
            let cuts = single_reach(kind, 1).unwrap_or_else(|failure| panic!("{failure}"));
            let (line, _) = cuts.line(1).unwrap_or_else(|failure| panic!("{failure}"));
            line
        });
        let counts = line
            .rsplit_once("; identity ")
            .map(|(counts, _)| counts.to_owned());
        (counts.expect("the line ends in its identity"), pool)
    };
    let kinds = [INSTANCE, ATTACHED];
    on_case_threads(kinds.len(), |at| {
        let kind = kinds[at];
        let name = named(kind);
        let (maintained, (returned, again)) = swept(kind);
        let (unmaintained, idle) = {
            let _never = crate::storage::warm_sim::caller_never_maintains(
                "the half of the comparison whose owner makes no maintenance call",
            );
            swept(kind)
        };
        assert_eq!(
            maintained, unmaintained,
            "{name}the counts of the two halves"
        );
        assert!(
            returned > 0 && again > 0,
            "{name}maintained: {returned} slots returned, {again} payload units written again"
        );
        assert_eq!(
            idle,
            (0, 0),
            "{name}unmaintained: slots returned, units written again"
        );
    });
}

/// The counts of cuts that the sweep case of a reach pins for seed 1, in the order in which the `invariant` of the
/// catalog's record of the two cases states them: short of the ledger, over a durable floor, with payload bytes
/// changed under a waiting two-unit write, behind an acknowledged cover, ahead of the first named checkpoint and
/// behind it over a served object.
const INSTANCE_COUNTS: [usize; 6] = [32, 55, 12, 76, 74, 59];
const ATTACHED_COUNTS: [usize; 6] = [15, 38, 3, 48, 46, 42];

/// The parts of a line of [`SingleReach::line`] that state these counts.
fn stated([short, floored, double, covers, ahead, behind]: [usize; 6]) -> [String; 4] {
    [
        format!(" {short} short of the ledger and {floored} over a durable floor;"),
        format!(" {double} that changed payload bytes under a waiting two-unit write;"),
        format!(" {covers} behind an acknowledged cover;"),
        format!(
            " {ahead} ahead of the first named checkpoint and {behind} behind it over a served object;"
        ),
    ]
}

/// The chain's cuts and its cuts over a ledger, which the sweep case of each reach pins for seed 1 and the record
/// states once for both reaches.
const CHAIN_COUNTS: [usize; 2] = [8, 4];

/// The end of a line of [`SingleReach::line`]: the chain's counts and the identity of the lines.
fn chained([cuts, ledgers]: [usize; 2], identity: &str) -> String {
    format!(" chain {cuts} cuts, {ledgers} over a ledger; identity {identity}")
}

#[test]
fn a_cut_at_every_round_of_an_instance_reach_tenure_over_a_sealed_area_restarts_on_a_durable_prefix_of_the_ledger()
 {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the pinned identity folds every cut's line, which names the payload units its writes take",
    );
    let cuts = single_reach(INSTANCE, 1).unwrap_or_else(|failure| panic!("{failure}"));
    let (line, _) = cuts.line(1).unwrap_or_else(|failure| panic!("{failure}"));
    for region in ["payload", "delta", "slot"] {
        assert!(cuts.plain.reached(region, region) > 0, "{region} landed");
    }
    let chain = chained(CHAIN_COUNTS, "7cee8b740057d7c9");
    for reached in stated(INSTANCE_COUNTS).into_iter().chain([chain]) {
        assert!(
            line.contains(&reached),
            "{reached}: {line}: a tenure behind an earlier suffix takes its first fill once its log opens, and a due suffix step and a due page leave in one lane job. A checkpoint-unit command goes out beside a journal block, which moves the rounds of a pass's commands; the identity folds each line's round"
        );
    }
}

#[test]
fn a_cut_at_every_round_of_an_attached_reach_tenure_over_an_atomic_area_restarts_on_a_durable_prefix_of_the_ledger()
 {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the pinned identity folds every cut's line, which names the payload units its writes take",
    );
    let cuts = single_reach(ATTACHED, 1).unwrap_or_else(|failure| panic!("{failure}"));
    let (line, _) = cuts.line(1).unwrap_or_else(|failure| panic!("{failure}"));
    for region in ["payload", "delta", "slot"] {
        assert!(cuts.plain.reached(region, region) > 0, "{region} landed");
    }
    let chain = chained(CHAIN_COUNTS, "cd1e5827e7c09ccd");
    for reached in stated(ATTACHED_COUNTS).into_iter().chain([chain]) {
        assert!(
            line.contains(&reached),
            "{reached}: {line}: a tenure behind an earlier suffix takes its first fill once its log opens, and a due suffix step and a due page leave in one lane job. A checkpoint-unit command goes out beside a journal block, which moves the rounds of a pass's commands; the identity folds each line's round"
        );
    }
}

/// The `invariant` of the catalog's record of the two sweep cases repeats their counts, Instance reach first and the
/// chain's two counts once for both reaches. This holds the numbers and their order, and not the words around them.
#[test]
fn the_served_set_s_record_repeats_the_counts_that_the_sweep_case_of_each_reach_pins() {
    use crate::net::terminal_tests::{OBLIGATIONS, record};
    let record = record(
        &OBLIGATIONS,
        "single-reach-power-cuts-check-the-restart-s-served-set",
    );
    let invariant = record["invariant"]
        .as_str()
        .expect("the record's invariant");
    let (instance, rest) = invariant
        .split_once("the counts the case pins: on Instance reach")
        .and_then(|(_, clause)| clause.split_once(" and on Attached reach"))
        .expect("the invariant states the counts of each reach");
    let (attached, rest) = rest
        .split_once(" of the same,")
        .expect("the invariant states the counts of Attached reach");
    let chain = rest
        .split_once("each with a chain of ")
        .and_then(|(_, clause)| Some(clause.split_once(" over a ledger")?.0))
        .expect("the invariant states the chain's counts");
    let counts = |clause: &str| -> Vec<usize> {
        clause
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|digits| digits.parse().ok())
            .collect()
    };
    assert_eq!(counts(instance), INSTANCE_COUNTS, "Instance reach");
    assert_eq!(counts(attached), ATTACHED_COUNTS, "Attached reach");
    assert_eq!(counts(chain), CHAIN_COUNTS, "the chain of each reach");
}

#[test]
fn control_a_replay_that_excludes_nothing_fails_the_prefix_of_the_attached_reach_sweep() {
    let plant = Planted::Replay(ReplayPlant::NoExclusion);
    let unexcluded = planted(plant, || swept(1, 2, 4, PLAIN, Base::Single(ATTACHED)));
    let failure = failure_of("plain", &unexcluded);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
    assert!(unexcluded.marked("PREFIX") > 0);
}

fn single_reach_under(plant: Planted, prior: usize, shape: Shape) -> Swept {
    planted(plant, || swept(1, prior, 4, shape, Base::Single(INSTANCE)))
}

#[test]
fn control_a_replay_that_excludes_nothing_serves_an_invalidated_version_behind_a_cut_of_the_instance_reach_sweep()
 {
    let _never = crate::storage::warm_sim::caller_never_maintains(
        "the planted replay restores a removed entry over units that no later object took",
    );
    unmarked("plain", &swept(1, 1, 4, PLAIN, Base::Single(INSTANCE)));
    let plant = Planted::Replay(ReplayPlant::NoExclusion);
    let unexcluded = single_reach_under(plant, 1, PLAIN);
    let failure = failure_of("plain", &unexcluded);
    assert!(failure.contains("BYTES: object"), "{failure}");
    assert!(unexcluded.marked("BYTES") > 0);
    assert!(
        failure.contains("PREFIX: the served set equals no prefix"),
        "{failure}"
    );
    assert!(unexcluded.marked("PREFIX") > 0);
}

#[test]
fn control_coverage_pages_rolled_back_behind_a_cut_fail_the_instance_reach_covered_sweep() {
    let paged = single_reach_under(Planted::Pages, 0, COVERING);
    let failure = failure_of("covered", &paged);
    assert!(failure.contains("COVERED: object"), "{failure}");
    assert!(paged.marked("COVERED") > 0);
}

#[test]
fn control_a_restart_handed_no_enrolled_read_fails_the_instance_reach_sweep_at_every_cut() {
    let held = single_reach_under(Planted::Unenrolled, 1, PLAIN);
    let failure = failure_of("plain", &held);
    assert!(
        failure.contains("OPENS: the restart ended short of Live"),
        "{failure}"
    );
    assert_eq!(held.marked("OPENS"), held.rows.len());
    assert!(
        held.lines
            .iter()
            .skip(1)
            .all(|line| line.contains("-> Short Held")),
        "{:#?}",
        held.lines
    );
}

#[test]
fn a_cut_of_a_covered_sweep_counts_each_cover_whose_page_was_acknowledged_while_a_later_cover_is_held()
 {
    let mut overlapping = 0;
    for over in [Base::Warm, Base::Single(INSTANCE)] {
        let swept = swept(1, 0, 4, COVERING, over);
        for row in &swept.rows {
            let (held, queued) = row.queued;
            assert_eq!(held - row.covered, queued, "{over:?}: {row:?}");
            overlapping += usize::from(row.covered > 0 && queued > 0);
        }
    }
    assert!(
        overlapping > 0,
        "no cut behind an acknowledged cover finds another held"
    );
}

#[test]
fn a_key_under_an_unacknowledged_cover_restarts_missing_or_at_the_value_of_the_served_prefix() {
    let (n, m) = (1_u8, 5_u8);
    let (kept, filled) = (sized(n, 0, 40), sized(m, 1, 40));
    let start: Held = [(n, kept.clone())].into();
    let acked = [Mutation::Invalidate(n), Mutation::Fill(m, filled.clone())];
    let served = |shown: &[(u8, &Vec<u8>)]| -> BTreeMap<u8, Got> {
        let got = |key| {
            let bytes = shown.iter().find(|(of, _)| *of == key);
            bytes.map_or(Got::Missing, |(_, bytes)| Got::Bytes((*bytes).clone()))
        };
        KEYS.map(|key| (key, got(key))).collect()
    };
    let judged = |acknowledged: &[u8], shown: &[(u8, &Vec<u8>)]| {
        let ledger = Ledger {
            acked: &acked,
            pending: None,
            durable: 0,
            covers: &[n],
            paged: acknowledged,
            acknowledged,
        };
        prefix_and_marks(&ledger, &start, &served(shown))
    };
    assert_eq!(judged(&[], &[(m, &filled)]), (Some(2), Vec::new()));
    assert_eq!(judged(&[], &[]), (Some(1), Vec::new()));
    assert_eq!(judged(&[], &[(n, &kept)]), (Some(0), Vec::new()));
    let (prefix, marks) = judged(&[], &[(n, &kept), (m, &filled)]);
    assert_eq!(
        prefix, None,
        "the old bytes of object 1 beside the FILL behind its INVALIDATE"
    );
    assert!(
        marks
            .iter()
            .any(|mark| mark.starts_with("PREFIX: the served set equals no prefix")),
        "{marks:?}"
    );
    let (_, marks) = judged(&[n], &[(n, &kept)]);
    assert_eq!(
        marks,
        ["COVERED: object 1 is served behind an acknowledged INVALIDATE"]
    );
    let k = 9_u8;
    let other = sized(k, 2, 40);
    let start: Held = [(n, kept.clone()), (k, other.clone())].into();
    let acked = [
        Mutation::Invalidate(n),
        Mutation::Invalidate(k),
        Mutation::Fill(m, filled.clone()),
    ];
    let beside = |durable: usize, shown: &[(u8, &Vec<u8>)]| {
        let ledger = Ledger {
            acked: &acked,
            pending: None,
            durable,
            covers: &[n, k],
            paged: &[n],
            acknowledged: &[n],
        };
        prefix_and_marks(&ledger, &start, &served(shown))
    };
    assert_eq!(
        beside(0, &[(n, &kept), (k, &other)]),
        (
            Some(1),
            vec!["COVERED: object 1 is served behind an acknowledged INVALIDATE".to_owned()]
        )
    );
    assert_eq!(
        beside(2, &[(k, &other)]),
        (
            Some(1),
            vec!["DURABLE: the served prefix 1 is below the durable prefix 2".to_owned()]
        )
    );
    let acked = [
        Mutation::Fill(n, kept.clone()),
        Mutation::Fill(m, filled.clone()),
        Mutation::Invalidate(n),
    ];
    let behind = |paged: &[u8], shown: &[(u8, &Vec<u8>)]| {
        let ledger = Ledger {
            acked: &acked,
            pending: None,
            durable: 1,
            covers: &[n],
            paged,
            acknowledged: &[],
        };
        prefix_and_marks(&ledger, &Held::new(), &served(shown))
    };
    assert_eq!(behind(&[n], &[]), (Some(1), Vec::new()));
    assert_eq!(behind(&[], &[(m, &filled)]), (Some(3), Vec::new()));
    let lost = "DURABLE: the served prefix 0 is below the durable prefix 1";
    assert_eq!(behind(&[], &[]), (Some(0), vec![lost.to_owned()]));
}

/// A key whose covered INVALIDATE a page completion acknowledged stands outside the prefix comparison. So the GET mark
/// alone shows that its GET ended otherwise than with bytes or a miss, and the BYTES mark alone that no FILL wrote
/// the bytes it serves.
#[test]
fn a_key_under_an_acknowledged_cover_is_judged_by_the_get_and_bytes_marks_as_every_key_is() {
    let n = 1_u8;
    let [held, filled, unwritten] = [0, 1, 2].map(|fill| sized(n, fill, 40));
    let start: Held = [(n, held)].into();
    let acked = [Mutation::Fill(n, filled), Mutation::Invalidate(n)];
    let ledger = Ledger {
        acked: &acked,
        pending: None,
        durable: 0,
        covers: &[n],
        paged: &[n],
        acknowledged: &[n],
    };
    let marks = |got: Got| {
        let mut served: BTreeMap<u8, Got> = KEYS.map(|key| (key, Got::Missing)).collect();
        served.insert(n, got);
        prefix_and_marks(&ledger, &start, &served).1
    };
    let unanswered = marks(Got::Other(UNANSWERED.to_owned()));
    let foreign = marks(Got::Bytes(unwritten));
    let marked = |marks: &[String], mark: &str| marks.iter().any(|of| of.starts_with(mark));
    assert_eq!(
        [
            marked(&unanswered, "GET: object 1 "),
            marked(&foreign, "BYTES: object 1 "),
        ],
        [true, true],
        "GET over {unanswered:?}, BYTES over {foreign:?}"
    );
}

#[test]
fn control_a_cut_record_read_as_pending_fails_the_label_premise_of_the_instance_reach_sweep() {
    use crate::host::serve::tests::inline;
    let sweep = || sweep(1, 0, 4, PLAIN, Base::Single(INSTANCE));
    let failure = planted(Planted::Pending, || inline(sweep)).map(|swept| swept.lines);
    let failure = failure.expect_err("the planted label fails the kind's premise");
    assert!(
        failure.contains("KIND: the single-reach tenure's label reads Committed("),
        "{failure}"
    );
    assert!(
        failure.contains("where the record held Pending("),
        "{failure}"
    );
}

#[test]
fn a_tenure_s_format_is_held_to_the_label_its_record_held_ahead_of_the_acquisition() {
    use crate::failover::records::{Label, LabelState};
    use crate::storage::FormatId;
    let stood = stored_record(&single_store(Reach::Instance));
    let record = |label| ShardRecord { label, ..stood };
    let label = |state, byte| Label {
        state,
        id: FormatId([byte; 16]),
    };
    let (held, other) = (
        label(LabelState::Committed, 1),
        label(LabelState::Committed, 2),
    );
    let pending = label(LabelState::Pending, 1);
    for (before, left, enrolled) in [
        (Some(held), Some(other), Some(held)),
        (Some(held), None, Some(held)),
        (Some(pending), Some(other), Some(other)),
        (None, Some(other), Some(other)),
        (None, Some(pending), None),
        (None, None, None),
    ] {
        assert_eq!(
            enrolled_under(&record(before), &record(left)),
            enrolled,
            "{before:?} ahead of the acquisition and {left:?} behind it"
        );
    }
}

#[test]
fn control_a_restart_handed_neither_the_warm_source_nor_the_named_read_fails_the_path_of_the_instance_reach_sweep()
 {
    let unnamed = single_reach_under(Planted::Unnamed, 1, PLAIN);
    let failure = failure_of("plain", &unnamed);
    let mark = "PATH: the restart was handed no record read";
    assert!(failure.contains(mark), "{failure}");
    assert_eq!(unnamed.marked(mark), unnamed.rows.len());
}

#[test]
fn control_a_restart_that_holds_no_record_read_fails_the_path_of_the_warm_sweep_at_every_cut() {
    let unnamed = under(Planted::Unnamed, PLAIN);
    let failure = failure_of("warm", &unnamed);
    let unread = "PATH: the restart was handed no record read";
    assert!(failure.contains(unread), "{failure}");
    for row in &unnamed.rows {
        let paths: Vec<&String> = (row.marks.iter())
            .filter(|mark| mark.starts_with("PATH"))
            .collect();
        assert_eq!(paths, [unread], "{row:?}");
    }
}

#[test]
fn control_a_restart_handed_no_record_read_fails_the_path_of_the_instance_reach_cold_sweep_at_every_cut()
 {
    let unnamed = planted(Planted::Unnamed, || {
        swept(1, 0, 4, PLAIN, Base::Blank(INSTANCE))
    });
    let ahead: Vec<&Row> = unnamed.rows.iter().filter(|row| !row.named).collect();
    assert!(!ahead.is_empty(), "premise");
    let unread = "PATH: the restart was handed no record read";
    let unmarked = (ahead.iter())
        .filter(|row| !row.marks.iter().any(|mark| mark == unread))
        .count();
    assert_eq!(
        unmarked,
        0,
        "of {} cuts whose record names no checkpoint",
        ahead.len()
    );
}

#[test]
fn a_cold_cut_behind_a_fill_and_its_invalidate_passes_where_its_restart_serves_nothing() {
    let cuts = single_reach(INSTANCE, 20).unwrap_or_else(|failure| panic!("{failure}"));
    let emptied = |row: &&Row| !row.named && row.ledger == 2 && row.prefix == Some(2);
    assert!(cuts.cold.rows.iter().any(|row| emptied(&row)), "premise");
    let line = cuts.line(20).map(|(line, _)| line);
    assert!(line.is_ok(), "{line:?}");
}

fn tight() -> Storage<TestPlatform> {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            crate::index::BELOW_ROOM.set(false);
        }
    }
    let _cleared = Cleared;
    crate::index::BELOW_ROOM.set(true);
    crate::storage::warm_sim::storage_of(64, [6, 6])
}

fn tight_under(k0: u64, k1: u64) -> Storage<TestPlatform> {
    let mut storage = tight();
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(k0, k1));
    storage
}

fn tight_rekeyed() -> Storage<TestPlatform> {
    tight_under(0x9e37_79b9_7f4a_7c03, 0x0000_1600_0000_2563)
}

fn tight_third() -> Storage<TestPlatform> {
    tight_under(0x1234_5678_9abc_def1, 0x0fed_cba9_8765_4321)
}

fn warm_cuts(swept: &Swept) -> usize {
    let warm = |row: &&Row| row.named && !row.dropped && row.prefix.is_some();
    swept.rows.iter().filter(warm).count()
}

const HELD: [&str; 2] = [
    "OPENS: the restart ended short of Live",
    "FELL: the fallback of the refused restart answered Held(Cause) after LoadRefusal::Limits",
];

fn held_cuts(swept: &Swept) -> usize {
    swept.rows.iter().filter(|row| row.marks == HELD).count()
}

fn marked_cuts(swept: &Swept) -> usize {
    (swept.rows.iter())
        .filter(|row| !row.marks.is_empty())
        .count()
}

fn held_rounds(swept: &Swept) -> Vec<u64> {
    let held = swept.rows.iter().filter(|row| row.marks == HELD);
    held.map(|row| row.round).collect()
}

fn tight_sweep(shape: Shape) -> Swept {
    swept(6, 0, 1, shape, Base::Warm)
}

#[test]
fn a_restart_under_the_same_limits_and_another_index_key_pair_opens_warm_at_every_cut() {
    let same = made((tight, tight), Wrote::Writer, || tight_sweep(PLAIN));
    unmarked("one pair", &same);
    assert_eq!((warm_cuts(&same), same.cuts), (37, 37), "one pair");
    let rekeyed = made((tight, tight_rekeyed), Wrote::Writer, || tight_sweep(PLAIN));
    unmarked("another pair", &rekeyed);
    assert_eq!(
        (warm_cuts(&rekeyed), rekeyed.cuts),
        (37, 37),
        "another pair"
    );
    let writing = |row: &&Row| row.waiting.contains("slot1.unit");
    let writing: Vec<u64> = (rekeyed.rows.iter().filter(writing))
        .map(|row| row.round)
        .collect();
    assert_eq!(writing, [30, 38], "premise: cuts inside a checkpoint write");
}

#[test]
fn a_tenure_that_opened_from_a_stated_pair_states_it_again_and_a_restart_under_a_third_pair_opens_warm()
 {
    let taken = Shape {
        takeover: true,
        ..PLAIN
    };
    for (what, wrote, shape) in [
        ("a reader behind the writer", Wrote::Returned, PLAIN),
        (
            "a reader behind the writer, taken over",
            Wrote::Returned,
            taken,
        ),
        ("the writer behind the writer", Wrote::Writer, PLAIN),
    ] {
        let returned = made((tight_third, tight_rekeyed), wrote, || tight_sweep(shape));
        unmarked(what, &returned);
        assert_eq!((warm_cuts(&returned), returned.cuts), (37, 37), "{what}");
        let publications = "publications 1";
        assert!(
            returned.lines[0].contains(publications),
            "premise: the tenure captured again: {what}: {}",
            returned.lines[0]
        );
    }
}

#[test]
fn a_tenure_of_this_build_over_a_slot_that_states_no_pair_holds_only_ahead_of_the_checkpoint_it_writes()
 {
    let adopted = made((tight, tight_rekeyed), Wrote::Adopted, || {
        tight_sweep(PLAIN)
    });
    let failure = failure_of("an earlier build's slot", &adopted);
    assert!(failure.contains("Some(Unloadable(Limits))"), "{failure}");
    assert_eq!(held_rounds(&adopted), Vec::from_iter(36..=42), "{failure}");
    assert_eq!(
        (marked_cuts(&adopted), warm_cuts(&adopted), adopted.cuts),
        (7, 30, 37),
        "{failure}"
    );
}

#[test]
fn a_takeover_under_the_same_limits_and_another_index_key_pair_opens_warm_at_every_cut() {
    let shape = Shape {
        takeover: true,
        ..PLAIN
    };
    let taken = made((tight, tight_rekeyed), Wrote::Writer, || tight_sweep(shape));
    unmarked("the standby's pair", &taken);
    assert_eq!((warm_cuts(&taken), taken.cuts), (37, 37));
}

#[test]
fn a_restart_over_a_slot_that_states_no_pair_under_another_index_key_pair_holds_where_a_shard_overfills()
 {
    let unstated = made((tight, tight_rekeyed), Wrote::Earlier, || {
        tight_sweep(PLAIN)
    });
    let failure = failure_of("no stated pair", &unstated);
    let holds = held_cuts(&unstated);
    assert!(failure.contains("Some(Unloadable(Limits))"), "{failure}");
    assert_eq!(held_rounds(&unstated), Vec::from_iter(36..=42), "{failure}");
    assert_eq!(
        (
            holds,
            marked_cuts(&unstated),
            warm_cuts(&unstated),
            unstated.cuts
        ),
        (7, 7, 30, 37),
        "{failure}"
    );
}

#[test]
fn control_a_load_routed_under_the_restarting_process_s_pair_holds_where_a_shard_overfills() {
    use crate::storage::RECOVERY_OWN_PAIR;
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            RECOVERY_OWN_PAIR.set(false);
        }
    }
    let own = made((tight, tight_rekeyed), Wrote::Writer, || {
        let _cleared = Cleared;
        RECOVERY_OWN_PAIR.set(true);
        tight_sweep(PLAIN)
    });
    assert!(!RECOVERY_OWN_PAIR.get(), "the plant is cleared");
    let failure = failure_of("own pair", &own);
    let marks = [
        "OPENS: the restart ended short of Live",
        "FELL: the fallback of the refused restart answered Held(Cause) after LoadRefusal::Limits",
    ];
    assert_eq!(marks, HELD);
    assert!(failure.contains("Some(Unloadable(Limits))"), "{failure}");
    assert_eq!(
        (
            held_cuts(&own),
            marked_cuts(&own),
            warm_cuts(&own),
            own.cuts
        ),
        (7, 7, 30, 37),
        "{failure}"
    );
}

#[test]
fn a_tenure_cut_past_two_to_the_32_less_one_restarts_and_is_taken_over_with_each_acknowledged_removal()
 {
    const NARROW_END: u64 = 0xFFFF_FFFF;
    let shape = Shape {
        cover: true,
        ..PLAIN
    };
    let from = |base: &(Shared, Media)| (copied_store(&base.0), copied_media(&base.1));
    let last_end = |record: &ShardRecord| {
        let last = record.ancestry.as_slice().last();
        last.map(|suffix| suffix.end)
    };
    let ran = crate::host::serve::tests::inline(|| -> Result<(usize, usize), String> {
        let (store, media, _) =
            crate::host::serve::tests::warm_volume_at(NARROW_END - 2, (0, 1), |replace, _| {
                vec![replace]
            });
        let base = (store, media);
        let before = stored_record(&base.0);
        assert_eq!(
            (before.version(), last_end(&before)),
            (3, Some(NARROW_END - 1)),
            "premise: the record's chain ends one LSN below 2^32 - 1 under format 3"
        );
        let held = warm_objects();
        let choices = Choices::of(1);
        let own = Start::Owner;
        let run = |cut| {
            let mut drawn = Choices(choices.0);
            tenure(from(&base), &held, &mut drawn, &mut 0, shape, &own, cut)
        };
        let whole = run(None)?;
        let (mut past, mut removals) = (0, 0);
        for round in whole.window..=whole.rounds {
            let left = run(Some((round - whole.first, 0)))
                .map_err(|failure| format!("round {round}: {failure}"))?;
            if !left.cut {
                return Err(format!(
                    "round {round}: the tenure ended {:?} ahead of its cut",
                    left.ended
                ));
            }
            let crossed = (left.own).is_some_and(|(_, durable)| durable > NARROW_END + 1);
            if crossed {
                past += 1;
                removals += left.covers_acked.len();
            } else if left.record.version() != 6 {
                continue;
            }
            if left.record.version() != 6 || last_end(&left.record) <= Some(NARROW_END) {
                return Err(format!(
                    "round {round}: the cut's record reads format {} and ends at {:?}",
                    left.record.version(),
                    last_end(&left.record)
                ));
            }
            damage(&left);
            let again = reopened(&left.store, &left.media, (shape.wide(), &own));
            let Opened::Live { served, .. } = again.opened else {
                return Err(format!(
                    "round {round}: the owner's restart ended short of Live{}",
                    again.text
                ));
            };
            let (_, marks) = prefix_and_marks(&left.ledger(), &held, &served);
            if !marks.is_empty() || !again.marks.is_empty() {
                return Err(format!(
                    "round {round}: the owner's restart: {marks:?} {:?}",
                    again.marks
                ));
            }
            let Opened::Live { served: second, .. } = taken_over(&left.store, &left.media) else {
                return Err(format!(
                    "round {round}: the standby's tenure ended short of Live"
                ));
            };
            let (_, marks) = prefix_and_marks(&left.ledger(), &held, &second);
            if !marks.is_empty() || second != served {
                return Err(format!(
                    "round {round}: the standby serves {second:?} behind {served:?}: {marks:?}"
                ));
            }
            let taken = stored_record(&left.store);
            let named = (taken.owner, taken.standby, taken.version());
            let c = crate::failover::takeover::tests::c_host();
            if named != (c, None, 5) || last_end(&taken) <= Some(NARROW_END) {
                return Err(format!(
                    "round {round}: the takeover left {named:?} ending at {:?}",
                    last_end(&taken)
                ));
            }
        }
        Ok((past, removals))
    });
    let (past, removals) = ran.unwrap_or_else(|failure| panic!("{failure}"));
    assert!(past > 0, "a cut behind a durable block past 2^32 - 1");
    assert!(
        removals > 0,
        "an acknowledged covered INVALIDATE ahead of such a cut"
    );
}

fn taken_falling(store: &Shared, media: &Media) -> (Opened, Vec<String>) {
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::{REFUSED, take_over};
    struct Unobserved;
    impl Drop for Unobserved {
        fn drop(&mut self) {
            REFUSED.with(|observer| observer.replace(None));
        }
    }
    let _unobserved = Unobserved;
    let fell = Rc::new(RefCell::new(Vec::<String>::new()));
    let (slot, falling) = (Rc::clone(&fell), store.clone());
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, given| {
            let (refusal, entry) = match &unbrought.custody {
                Custody::Owner(owner) => (Some(owner.open_reason()), owner.refused_load()),
                Custody::Driver { .. } | Custody::Volume { .. } => (None, None),
            };
            let entry = entry.map(|load| (load.refusal, load.cause));
            let mut client = crate::storage::store_tests::client(&falling);
            let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
            let gate = HostGate::qualified();
            let answer = fall_back(&gate, unbrought, &mut client, given, &mut status);
            let attempt = slot.borrow().len() + 1;
            let told = Fell {
                refusal,
                attempt,
                answer,
            };
            let told = format!("attempt {attempt}: {told}; entry {entry:?}");
            slot.borrow_mut().push(told);
        })));
    });
    let registry = crate::host::recover_tests::own_holds();
    let volume = (store.clone(), media.clone());
    let first = crate::sim::unwind::caught(|| {
        take_over(&registry, media, store);
        replaying(|| staged_restart_as(Identity::standby(), (volume, registry), read_keys))
    })
    .unwrap_or_else(Opened::Panicked);
    let told = fell.borrow().clone();
    (first, told)
}

fn later(store: &Shared, media: &Media) {
    let record = stored_record(store);
    let named = record.checkpoint.expect("the fixture names a checkpoint");
    let layout = crate::storage::warm_sim::layout();
    let unit = layout.prefix_unit(named.slot, 0).expect("unit 0") as usize;
    let at = unit * IO_UNIT;
    crate::storage::later_unit_0(
        record.shard,
        (named.session, named.capture),
        &mut media.borrow_mut()[at..at + IO_UNIT],
    );
}

#[test]
fn a_restart_over_a_slot_of_a_later_version_keeps_its_checkpoint() {
    crate::storage::warm_sim::STATES_PAIR.set(true);
    crate::host::serve::tests::inline(|| {
        let (store, media) = crate::host::serve::tests::warm_volume();
        later(&store, &media);
        let again = reopened(&store, &media, (false, &Start::Owner));
        assert!(
            again.refused,
            "this build refuses a unit 0 whose word at byte 24 states a part above its range"
        );
        assert!(
            !again.dropped && stored_record(&store).checkpoint.is_some(),
            "the cold fallback dropped a whole checkpoint of a later version:{}",
            again.text
        );
        assert!(
            again.text.contains("LoadRefusal::StaleWrite cause=Later;"),
            "the refusal names its cause:{}",
            again.text
        );
    });
}

#[test]
fn a_takeover_over_a_slot_of_a_later_version_keeps_its_checkpoint() {
    crate::storage::warm_sim::STATES_PAIR.set(true);
    crate::host::serve::tests::inline(|| {
        let (store, media) = crate::host::serve::tests::warm_volume();
        later(&store, &media);
        let (first, fell) = taken_falling(&store, &media);
        assert!(
            !matches!(first, Opened::Live { .. }),
            "the standby refuses a unit 0 whose word at byte 24 states a part above its range"
        );
        assert!(
            stored_record(&store).checkpoint.is_some(),
            "the cold fallback behind a takeover dropped a whole checkpoint of a later version: {fell:?}"
        );
        let entry = "entry Some((Some(StaleWrite), None))";
        let held =
            format!("attempt 1: Held(Cause) after LoadRefusal::StaleWrite cause=Later; {entry}");
        assert_eq!(fell, [held]);
    });
}

#[test]
fn a_slot_of_a_later_version_keeps_its_checkpoint_beside_a_journal_whose_damage_drops_one_of_this_version()
 {
    use crate::storage::warm_sim::SuffixRecord;
    crate::storage::warm_sim::STATES_PAIR.set(true);
    for ahead in [false, true] {
        crate::host::serve::tests::inline(|| {
            let malformed = |replace, _: &[_]| {
                let SuffixRecord::Replace {
                    old,
                    cause,
                    mut new,
                } = replace
                else {
                    panic!("{replace:?}");
                };
                (new.deadline_ns, new.lifetime_ms) = (1, 0);
                vec![SuffixRecord::Replace { old, cause, new }]
            };
            let (store, media, _) =
                crate::host::serve::tests::warm_volume_holding((1, 1), false, malformed);
            if ahead {
                later(&store, &media);
            }
            let before = media.borrow().clone();
            let again = reopened(&store, &media, (false, &Start::Owner));
            let cause = if ahead { "Later" } else { "Saved" };
            let named = format!("LoadRefusal::StaleWrite cause={cause};");
            assert!(
                again.refused && again.text.contains(&named),
                "{}",
                again.text
            );
            assert_eq!(again.dropped, !ahead, "{}", again.text);
            if ahead {
                assert!(stored_record(&store).checkpoint.is_some());
                assert!(*media.borrow() == before, "a held start wrote the volume");
            }
        });
    }
}

#[path = "duties_replacement_tests.rs"]
mod replacement_tests;

#[path = "duties_later_walk_tests.rs"]
mod later_walk_tests;
use later_walk_tests::walk_removal_tests::{
    AtCut, Instant, PassNotes, Within, left_to_their_removes, pass_at, reached, stepping, struck,
};

pub(crate) use replacement_tests::single_reach_replacements;

/// A tenure of `Shared` reach whose second use is open runs 30 mutations behind acknowledged INVALIDATEs, so that
/// it writes the unit of its first block again, publishes into the slot of its first publication again and fills a
/// payload place again. Each older image comes from a power cut of the same tenure at an earlier round, so it is
/// whole and valid under its own LSN or publication. One is planted over the later one at a time, and the standby
/// then takes the volume over.
#[test]
fn an_older_block_unit_and_payload_planted_over_the_later_one_on_a_shared_volume_are_refused_behind_a_takeover()
 {
    let _memory = crate::host::plan::tests::holding_mib(660);
    // The draws of this seed end with the later block certified, which about one seed in twelve gives.
    older_images_planted(35, true, 31);
    older_images_planted(30, false, 3);
}

fn older_images_planted(least: usize, journal: bool, seed: u64) {
    use crate::failover::records::FIRST_SLOT_UNIT;
    use crate::storage::warm_sim::block_unit;
    let shape = Shape {
        cover: true,
        replace: true,
        ahead: true,
        least,
        ..PLAIN
    };
    let run = |cut: Option<(u64, u64)>| {
        crate::host::serve::tests::inline(|| {
            let base = warm_volume_certified(0);
            let volume = (copied_store(&base.0), copied_media(&base.1));
            let (mut choices, mut fills) = (Choices::of(seed), 0);
            let (held, start) = (warm_objects(), Start::Owner);
            tenure(volume, &held, &mut choices, &mut fills, shape, &start, cut)
        })
    };
    let whole = run(None).expect("the whole tenure");
    let layout = layout();
    let named = whole.record.checkpoint.expect("the tenure published");
    let own = |record: &ShardRecord| {
        let last = *(record.ancestry.as_slice().last()).expect("a suffix");
        (last.session == named.session).then_some(last)
    };
    let suffix = own(&whole.record).expect("the tenure's suffix");
    assert_eq!(whole.record.reach, Reach::Shared, "premise");
    assert!(
        !whole.covers_acked.is_empty(),
        "premise: acknowledged INVALIDATEs"
    );
    let unit_of = |media: &Media, unit: u64| {
        let start = unit as usize * IO_UNIT;
        media.borrow()[start..start + IO_UNIT].to_vec()
    };
    let earlier: Vec<Left> = (1..whole.rounds - whole.first)
        .filter_map(|round| run(Some((round, 0))).ok())
        .collect();
    let first = (earlier.iter().filter_map(|cut| own(&cut.record)))
        .map(|suffix| suffix.start)
        .min()
        .expect("premise: a cut behind the tenure's open");
    let again = first + region();
    let block_at = u64::from(block_unit(again));
    assert_eq!(block_at, u64::from(block_unit(first)));
    let block = (earlier.iter())
        .find(|cut| own(&cut.record).is_some_and(|suffix| suffix.certified > first))
        .map(|cut| unit_of(&cut.media, block_at))
        .expect("premise: a cut behind the tenure's first certified block");
    assert!(
        !journal
            || ((suffix.start..suffix.certified).contains(&again)
                && block != unit_of(&whole.media, block_at)),
        "premise: the tenure wrote the unit of its block {first} again as block {again}, above its cut and under \
         its certified end, so that the block is no tail: {suffix:?}"
    );
    let slot_at = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout.slot_units);
    let older = (earlier.iter()).find(|cut| {
        (cut.record.checkpoint).is_some_and(|older| {
            (older.session, older.slot) == (named.session, named.slot)
                && older.capture < named.capture
        })
    });
    let taken = |planted: Option<(u64, &[u8])>| {
        let media = copied_media(&whole.media);
        if let Some((unit, bytes)) = planted {
            let start = unit as usize * IO_UNIT;
            media.borrow_mut()[start..start + IO_UNIT].copy_from_slice(bytes);
        }
        taken_over(&copied_store(&whole.store), &media)
    };
    let judged = |what: &str, opened: Opened| {
        let Opened::Live { served, .. } = opened else {
            panic!("{what}: the takeover is not Live");
        };
        let (prefix, marks) = prefix_and_marks(&whole.ledger(), &warm_objects(), &served);
        let wrong = |mark: &&String| {
            !mark.starts_with("PREFIX:")
                && !mark.starts_with("DURABLE:")
                && !(what.starts_with("payload unit")
                    && mark.ends_with("ended Failed(IntegrityError)"))
        };
        assert_eq!(
            marks.iter().find(wrong),
            None,
            "{what}: no object serves bytes that no FILL of the ledger wrote, and none is served behind an \
             acknowledged INVALIDATE"
        );
        (served, prefix)
    };
    let refused = |what: &str, opened: Opened| {
        let Opened::Panicked(ended) = opened else {
            panic!("{what}: the takeover's bring-up went on");
        };
        assert!(
            ended.contains("the bring-up ended Held")
                && ended.contains("Some(Unloadable(StaleWrite))"),
            "{what}: {ended}"
        );
    };
    let (clean, whole_prefix) = judged("no plant", taken(None));
    assert_eq!(whole_prefix, Some(whole.acked.len()), "premise");
    if journal {
        let older = older.expect("premise: an earlier publication of the tenure in the named slot");
        let units = [0, 1].map(|unit| unit_of(&older.media, slot_at + unit));
        for (unit, older) in units.iter().enumerate() {
            let later = unit_of(&whole.media, slot_at + unit as u64);
            assert_ne!(*older, later, "premise: unit {unit} of the slot");
        }
        refused("the older block", taken(Some((block_at, &block))));
        refused(
            "the older unit of the rows",
            taken(Some((slot_at + 1, &units[1]))),
        );
        let (counted, _) = judged(
            "the older unit of the counts",
            taken(Some((slot_at, &units[0]))),
        );
        assert!(
            counted == clean,
            "the load keeps the rows of the later publication's own unit"
        );
        return;
    }
    assert!(hits(&clean) > 0, "premise: the takeover serves objects");
    let end = whole.media.borrow().len() as u64 / IO_UNIT as u64;
    let mut missed = 0;
    for at in layout.units..end {
        let now = unit_of(&whole.media, at);
        let then = (earlier.iter().rev())
            .map(|cut| unit_of(&cut.media, at))
            .find(|then| *then != now && then.iter().any(|byte| *byte != 0));
        let Some(then) = then else { continue };
        let (served, _) = judged(&format!("payload unit {at}"), taken(Some((at, &then))));
        let lost: Vec<u8> = (clean.keys().copied())
            .filter(|n| served.get(n) != clean.get(n))
            .collect();
        assert!(
            lost.iter()
                .all(|n| !matches!(served.get(n), None | Some(Got::Bytes(_)))),
            "payload unit {at}: an object over the planted place hands out no byte. It reads missing where the \
             older record names another key, and ends IntegrityError where the record names an earlier version of \
             the object's own key: {lost:?}"
        );
        missed += lost.len();
    }
    assert!(
        missed > 0,
        "premise: an older payload over a place that a served object was written to again"
    );
}

#[test]
fn a_takeover_behind_a_cut_at_every_round_of_a_shared_tenure_that_turns_serves_a_durable_prefix_of_the_ledger()
 {
    let shape = Shape {
        cover: true,
        replace: true,
        ahead: true,
        least: 30,
        takeover: true,
        ..PLAIN
    };
    let taken = swept(3, 0, 4, shape, Base::Warm);
    assert!(
        taken.lines[0].contains("ledger 30 publications 3"),
        "premise: the tenure published a third time, into the slot of its first: {}",
        taken.lines[0]
    );
    unmarked("a takeover over a turned region", &taken);
}

#[test]
fn unit_0_of_an_earlier_publication_planted_in_the_named_slot_changes_nothing_that_a_load_of_each_kind_installs()
 {
    use crate::failover::records::FIRST_SLOT_UNIT;
    use crate::storage::checkpoint_unit_payload as logical;
    let shape = Shape {
        cover: true,
        replace: true,
        ahead: true,
        least: 30,
        ..PLAIN
    };
    for over in [Base::Warm, Base::Single(INSTANCE), Base::Single(ATTACHED)] {
        crate::host::serve::tests::inline(|| {
            let _facts = over.facts();
            let write = over.kind().map_or(BlockWrite::Atomic, |kind| kind.1);
            let (mut choices, mut fills) = (Choices::of(12), 0);
            let (base, held, acquire) = match over {
                Base::Warm => (warm_volume_certified(0), warm_objects(), Start::Owner),
                _ => sealed_base(over, 1, shape, &mut choices, &mut fills)
                    .unwrap_or_else(|failure| panic!("{over:?}: {failure}")),
            };
            let run = |cut: Option<(u64, u64)>| {
                let volume = (copied_store(&base.0), copied_media(&base.1));
                let (mut choices, mut fills) = (Choices(choices.0), fills);
                tenure(
                    volume,
                    &held,
                    &mut choices,
                    &mut fills,
                    shape,
                    &acquire,
                    cut,
                )
            };
            let whole = run(None).unwrap_or_else(|failure| panic!("{over:?}: {failure}"));
            let named = whole.record.checkpoint.expect("the tenure published");
            let slot = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units);
            let place = slot as usize * IO_UNIT..(slot as usize + 1) * IO_UNIT;
            let unit_0 = |media: &Media| -> [u8; IO_UNIT] {
                media.borrow()[place.clone()].try_into().expect("one unit")
            };
            let counts = |unit: &[u8; IO_UNIT]| {
                let payload = logical(write, unit);
                let word = |at: usize| u64::from_le_bytes(payload[at..at + 8].try_into().unwrap());
                (word(0), word(8))
            };
            let later = counts(&unit_0(&whole.media));
            let earlier = (1..whole.rounds - whole.first)
                .filter_map(|round| run(Some((round, 0))).ok())
                .filter(|cut| {
                    (cut.record.checkpoint).is_some_and(|earlier| {
                        (earlier.session, earlier.slot) == (named.session, named.slot)
                            && earlier.capture < named.capture
                    })
                })
                .map(|cut| unit_0(&cut.media))
                .find(|earlier| counts(earlier) != later)
                .unwrap_or_else(|| {
                    panic!(
                        "{over:?} premise: an earlier publication of the tenure in the named slot that states \
                         other counts than {later:?}"
                    )
                });
            let loaded = |planted: Option<&[u8; IO_UNIT]>| {
                let media = copied_media(&whole.media);
                if let Some(unit) = planted {
                    media.borrow_mut()[place.clone()].copy_from_slice(unit);
                }
                let store = copied_store(&whole.store);
                let opened = match over {
                    Base::Warm => taken_over(&store, &media),
                    _ => restart_over(&store, &media, shape.wide(), &acquire),
                };
                match opened {
                    Opened::Live {
                        warm,
                        installed,
                        served,
                        ..
                    } => (warm, installed, served),
                    Opened::Short { exit, outcome } => {
                        panic!("{over:?}: the load ended {exit} with {outcome}")
                    }
                    Opened::Panicked(ended) => panic!("{over:?}: {ended}"),
                }
            };
            let clean = loaded(None);
            assert!(
                clean.0 && hits(&clean.2) > 0,
                "{over:?} premise: the clean load is warm and serves objects"
            );
            let planted = loaded(Some(&earlier));
            assert!(
                planted == clean,
                "{over:?}: over unit 0 of an earlier publication that states {:?} for {later:?}, the load \
                 installed {} entries warm {} where the clean load installed {} warm {}",
                counts(&earlier),
                planted.1,
                planted.0,
                clean.1,
                clean.0
            );
        });
    }
}

/// Judges a start behind a cut restart by the ledger of the tenure `left`, and returns the prefix it serves with
/// its marks.
fn judge_third(left: &Left, held: &Held, again: Reopened) -> (Option<usize>, Vec<String>) {
    let mut marks = again.marks;
    let (warm, named, served) = match again.opened {
        Opened::Live {
            warm,
            named,
            served,
            ..
        } => (warm, named, served),
        Opened::Short { exit, outcome } => {
            marks.push(format!("OPENS: the third start ended {exit} {outcome}"));
            return (None, marks);
        }
        Opened::Panicked(panic) => {
            marks.push(format!("PANIC: the third start panicked at {panic}"));
            return (None, marks);
        }
    };
    let (prefix, judged) = prefix_and_marks(&left.ledger(), held, &served);
    marks.extend(judged);
    if let Some(prefix) = prefix.filter(|prefix| *prefix < left.certified) {
        marks.push(format!(
            "STALE: the third start serves prefix {prefix} below the certified prefix {}",
            left.certified
        ));
    }
    if !again.dropped {
        marks.extend(path_mark(warm, named));
    }
    (prefix, marks)
}

/// Cuts one warm tenure at each round of its window, cuts the restart behind each of those cuts at each of its
/// own rounds, and starts once more over what the second cut left, for at most `pairs` pairs.
fn sweep_pairs(pairs: usize) -> Result<Swept, String> {
    let (base, held, choices) = (warm_volume_certified(0), warm_objects(), Choices::of(1));
    let run = |cut| {
        tenure(
            (copied_store(&base.0), copied_media(&base.1)),
            &held,
            &mut Choices(choices.0),
            &mut 0,
            PLAIN,
            &Start::Owner,
            cut,
        )
    };
    let whole = run(None)?;
    let (mut lines, mut rows) = (Vec::new(), Vec::new());
    for round in whole.window..=whole.rounds {
        let left = run(Some((round - whole.first, 0)))
            .map_err(|failure| format!("round {round}: {failure}"))?;
        if !left.cut {
            return Err(format!(
                "round {round}: the tenure ended {:?} ahead of its cut",
                left.ended
            ));
        }
        let image = (copied_store(&left.store), copied_media(&left.media));
        for restart in 0.. {
            if rows.len() == pairs {
                let cuts = rows.len();
                return Ok(Swept { lines, rows, cuts });
            }
            let cut = match restart_cut(&image, restart, 0) {
                OpenCut::Cut(cut) => cut,
                OpenCut::Live => break,
                OpenCut::Failed(failure) => {
                    return Err(format!("round {round} restart {restart}: {failure}"));
                }
            };
            harm_media(&cut.media, None);
            let again = reopened(&cut.store, &cut.media, (false, &Start::Owner));
            let (prefix, marks) = judge_third(&left, &held, again);
            let row = Row {
                round,
                draw: restart,
                ledger: left.acked.len(),
                prefix,
                certified: left.certified,
                cut: true,
                marks,
                ..Row::default()
            };
            if !row.marks.is_empty() {
                lines.push(format!("restart {restart}: MARKS {row:?}"));
            }
            rows.push(row);
        }
    }
    let cuts = rows.len();
    Ok(Swept { lines, rows, cuts })
}

fn cut_pairs(pairs: usize) -> Swept {
    crate::host::serve::tests::inline(|| sweep_pairs(pairs))
        .unwrap_or_else(|failure| panic!("{failure}"))
}

#[test]
fn a_restart_cut_at_every_round_behind_a_cut_tenure_leaves_a_volume_that_serves_a_certified_prefix()
{
    let swept = cut_pairs(usize::MAX);
    unmarked("third start", &swept);
    let rounds: std::collections::BTreeSet<u64> = swept.rows.iter().map(|row| row.round).collect();
    assert!(
        swept.cuts > 8 * rounds.len(),
        "{} pairs over {} cuts of the tenure",
        swept.cuts,
        rounds.len()
    );
}

#[test]
fn control_flipped_payload_bytes_fail_the_third_start_behind_a_cut_restart() {
    let swept = planted(Planted::Payload, || cut_pairs(1));
    let failure = failure_of("third start", &swept);
    assert!(
        failure.contains("GET: object 1 ended Failed(IntegrityError)"),
        "{failure}"
    );
    assert!(failure.contains("PREFIX:"), "{failure}");
}

const RUNS: Shape = Shape {
    least: 40,
    closing: true,
    sealing: true,
    thrice: true,
    ..PLAIN
};

/// `Commands` groups journal writes pending at each power cut by which blocks reached the device.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Commands {
    cuts: usize,
    several: usize,
    longest: u64,
    unlanded: usize,
    whole: usize,
    front: usize,
    holed: usize,
    at_wrap: usize,
    lost: usize,
}

fn commands_of(swept: &Swept) -> Commands {
    let journal = crate::host::serve::loop_tests::journal_units(&layout());
    let mut commands = Commands {
        cuts: swept.cuts,
        ..Commands::default()
    };
    for row in &swept.rows {
        let waits = (row.waits.iter()).filter(|(unit, _)| journal.contains(unit));
        for &(unit, units) in waits {
            assert!(
                unit + units <= journal.end,
                "a journal command passes the region's last unit: {row:?}"
            );
            commands.longest = commands.longest.max(units);
            commands.at_wrap += usize::from(unit + units == journal.end);
            if units == 1 {
                continue;
            }
            let landed: Vec<bool> = (unit..unit + units)
                .map(|at| row.changed.contains(&at))
                .collect();
            let count = landed.iter().filter(|landed| **landed).count();
            let ahead = landed.iter().take_while(|landed| **landed).count();
            commands.several += 1;
            match (count, ahead) {
                (0, _) => commands.unlanded += 1,
                (count, _) if count == landed.len() => commands.whole += 1,
                (count, ahead) if count == ahead => commands.front += 1,
                _ => commands.holed += 1,
            }
        }
        if let Some(prefix) = row.prefix {
            commands.lost = commands.lost.max(row.ledger.saturating_sub(prefix));
        }
    }
    commands
}

struct Maintained(u32);

impl Drop for Maintained {
    fn drop(&mut self) {
        MAINTENANCE_LEN.set(self.0);
    }
}

fn runs_swept(shape: Shape, (prior, draws): (usize, u64), plant: Option<Planted>) -> Swept {
    use crate::bind::DeviceKind;
    use crate::storage::volume_fixture::OfKind;
    let _kind = OfKind::hold(|facts| facts.kind = DeviceKind::Nvme);
    let _maintained = Maintained(MAINTENANCE_LEN.replace(ATOMIC_UNIT));
    let run = || swept(1, prior, draws, shape, Base::Single(INSTANCE));
    match plant {
        Some(plant) => planted(plant, run),
        None => run(),
    }
}

fn run_of_nvme() -> u64 {
    let fixture = u64::from(ATOMIC_UNIT) / IO_UNIT as u64;
    crate::storage::AttachShape::suffix_run(crate::bind::DeviceKind::Nvme).min(fixture)
}

fn timed_cuts(late: u64, arms: &[(bool, usize)], draws: u64) {
    let run = run_of_nvme();
    on_case_threads(arms.len(), |at| {
        let (blocks, prior) = arms[at];
        let shape = Shape {
            late: Some(late),
            blocks,
            ..RUNS
        };
        let name = format!("a write of {late} us, block landings {blocks}, prior {prior}");
        let swept = runs_swept(shape, (prior, draws), None);
        unmarked(&name, &swept);
        let commands = commands_of(&swept);
        println!("timed cuts: {name}: {commands:?}");
        assert!(commands.cuts >= 40, "{name}: {commands:?}");
        assert_eq!(commands.longest, run, "{name}: {commands:?}");
        assert_eq!(commands.several > 0, run > 1, "{name}: {commands:?}");
        assert!(commands.at_wrap > 0, "{name}: {commands:?}");
        if blocks && run > 1 {
            let shapes = [
                commands.unlanded,
                commands.whole,
                commands.front,
                commands.holed,
            ];
            assert!(
                shapes.iter().all(|cuts| *cuts > 0),
                "{name}: each shape of a torn command is reached: {commands:?}"
            );
        }
    });
}

const OWNERS: [(bool, usize); 3] = [(false, 1), (true, 1), (true, 0)];

#[test]
fn a_cut_at_every_round_of_an_nvme_tenure_whose_journal_write_takes_400_us_restarts_on_a_durable_prefix_and_a_third_start_serves_the_same()
 {
    timed_cuts(400, &OWNERS, 4);
}

#[test]
fn a_cut_at_every_round_of_an_nvme_tenure_whose_journal_write_takes_1_ms_restarts_on_a_durable_prefix_and_a_third_start_serves_the_same()
 {
    timed_cuts(1_000, &OWNERS, 4);
}

#[test]
fn a_cut_at_every_round_of_an_nvme_tenure_whose_journal_write_takes_2_1_ms_restarts_on_a_durable_prefix_and_a_third_start_serves_the_same()
 {
    timed_cuts(2_100, &[(true, 1)], 2);
}

#[test]
fn a_cut_at_every_round_of_an_nvme_tenure_whose_journal_write_takes_4_1_ms_restarts_on_a_durable_prefix_and_a_third_start_serves_the_same()
 {
    timed_cuts(4_100, &[(true, 1)], 2);
}

#[test]
fn an_acknowledged_cover_keeps_its_object_missing_behind_a_cut_of_an_nvme_tenure_whose_journal_write_is_slow()
 {
    let run = run_of_nvme();
    let shape = Shape {
        late: Some(1_000),
        blocks: true,
        cover: true,
        closing: false,
        least: 0,
        ..RUNS
    };
    let covered = runs_swept(shape, (0, 4), None);
    unmarked("covered", &covered);
    let commands = commands_of(&covered);
    println!("timed cuts: covered: {commands:?}");
    let behind = (covered.rows.iter()).filter(|row| row.covered > 0).count();
    assert!(behind > 0, "no cut fell behind an acknowledged cover");
    assert_eq!(commands.longest, run, "{commands:?}");
    let paged = runs_swept(shape, (0, 4), Some(Planted::Pages));
    let failure = failure_of("covered", &paged);
    assert!(failure.contains("COVERED: object"), "{failure}");
}

#[test]
fn control_a_replay_that_reads_on_behind_a_hole_fails_the_cuts_that_tear_a_journal_command_of_several_blocks()
 {
    let shape = Shape {
        late: Some(1_000),
        blocks: true,
        ..RUNS
    };
    let plant = Planted::Replay(ReplayPlant::SkipHoles);
    let skipping = runs_swept(shape, (1, 4), Some(plant));
    match run_of_nvme() {
        1 => unmarked("one block a command", &skipping),
        _ => {
            let failure = failure_of("several blocks a command", &skipping);
            assert!(failure.contains("PREFIX:"), "{failure}");
            assert!(skipping.marked("PREFIX") > 0);
        }
    }
}
