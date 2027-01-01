//! The possibly-named set under Publish and Confirm outcomes over the store double, its reservation and quarantine, the staged checkpoint's verified Publish, and the named-slot reader's command shape, streamed guard and fault-local damage outcomes over prefix byte images.

use super::*;
use crate::failover::records::{Host, Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::retire::Target;
use crate::index::{KeyHasher, ValidatedIndex};
use crate::net::ownership::ShardGeneration;
use crate::storage::LoadedEnds;
use crate::storage::device::{BlockWrite, DeviceStatus};
use crate::storage::extent::ExtentLocator;
use crate::storage::recovery::capture_tests::{drain, limits, observed_completed};
use crate::storage::recovery::checkpoint::{Checkpoint, encode, rows, units};
use crate::storage::recovery::checkpoint::{PER_WINDOW, run};
use crate::storage::recovery::checkpoint_tests::{
    canon, canonical, colliding, damaged, loaded, outside, routing, settle, whole,
};
use crate::storage::recovery::delta::Record;
use crate::storage::recovery::key_pair_tests::{keyed, writer};
use crate::storage::recovery::{Capture, CutIntact, LSN_SHIFT, SideCap};
use crate::storage::recovery::{CaptureEntry, GuardedLoad, LoadRefusal, guarded_load};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Key, Outcome, Refusal, Store};
use crate::storage::store_tests::{OWNER, client, record, shard, stored};

/// The tenure session `g·2^32 + 2E` of the seeded record, `g = 3` and `E = 1`.
pub(crate) const SESSION: u64 = (3 << 32) | 2;
/// The end of a read the device failed with the kernel result -5.
pub(crate) const FAILED_READ: ReadEnd = ReadEnd::Status(DeviceStatus::Kernel(-5));
/// The end of a read in the NVMe status Unrecovered Read Error: status code type 2, status code 0x81.
pub(crate) const UNRECOVERED_READ: ReadEnd =
    ReadEnd::Status(DeviceStatus::Nvme((2 << 9) | (0x81 << 1)));
/// The end that a case gives a failed read of one unit alone: [`UNRECOVERED_READ`] with the do-not-retry bit, and in
/// the retry delay, bits 13:12, the number of that unit's failed reads alone ahead of it, at most 3.
const fn unrecovered_alone(ahead: u16) -> ReadEnd {
    ReadEnd::Status(DeviceStatus::Nvme(
        (1 << 15) | (ahead << 12) | (2 << 9) | (0x81 << 1),
    ))
}

pub(crate) fn tenure_of(possible: &PossiblyNamed) -> (Shard, u64) {
    possible.tenure
}

/// [`super::open_suffix`] for a case that reads no count of lost tries, which this call drops.
pub(crate) fn open_suffix<S: Store, L: WatermarkLog, P: crate::storage::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    log: (&crate::storage::Storage<P>, &[(u64, u64)]),
    bounds: SuffixBounds,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let lost = &mut LostTries::default();
    open_counting(client, possible, held, log, bounds, lost)
}

pub(crate) fn open_counting<S: Store, L: WatermarkLog, P: crate::storage::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    (storage, ends): (&crate::storage::Storage<P>, &[(u64, u64)]),
    bounds: SuffixBounds,
    lost: &mut LostTries,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let loaded = LoadedEnds::assumed(possible.tenure, held.0.value().active, ends);
    super::open_suffix(client, possible, held, (storage, &loaded), bounds, lost)
}

pub(crate) fn open_loaded<S: Store, L: WatermarkLog, P: crate::storage::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    log: (&crate::storage::Storage<P>, &LoadedEnds),
    bounds: SuffixBounds,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let lost = &mut LostTries::default();
    super::open_suffix(client, possible, held, log, bounds, lost)
}

/// Raises a predecessor's certified end for a case that builds a history, with no load behind it.
pub(crate) fn certify_predecessor<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    end: (u64, u64),
) -> Result<Read<ShardRecord>, WriteRefused> {
    super::certify_suffixes(client, possible, held, &[end])
}

/// [`super::suffix_step`] for a case that reads no count of lost tries, which this call drops.
pub(crate) fn suffix_step<S: Store, L: WatermarkLog, P: crate::storage::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    storage: &crate::storage::Storage<P>,
    bounds: SuffixBounds,
) -> (Result<Read<ShardRecord>, WriteRefused>, Option<SuffixDue>) {
    let lost = &mut LostTries::default();
    super::suffix_step(client, possible, held, storage, bounds, lost)
}

pub(crate) fn open_suffix_under_refused_bounds<
    S: Store,
    L: WatermarkLog,
    P: crate::storage::Platform,
>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    log: (&crate::storage::Storage<P>, &[(u64, u64)]),
    bounds: SuffixBounds,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let lost = &mut LostTries::default();
    open_counting_under_refused_bounds(client, possible, held, log, bounds, lost)
}

pub(crate) fn open_counting_under_refused_bounds<
    S: Store,
    L: WatermarkLog,
    P: crate::storage::Platform,
>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    (storage, ends): (&crate::storage::Storage<P>, &[(u64, u64)]),
    bounds: SuffixBounds,
    lost: &mut LostTries,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let loaded = LoadedEnds::assumed(possible.tenure, held.0.value().active, ends);
    let log = (storage, &loaded);
    super::open_suffix_under_refused_bounds(client, possible, held, log, bounds, lost)
}

pub(crate) fn open_loaded_under_refused_bounds<
    S: Store,
    L: WatermarkLog,
    P: crate::storage::Platform,
>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    log: (&crate::storage::Storage<P>, &LoadedEnds),
    bounds: SuffixBounds,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let lost = &mut LostTries::default();
    super::open_suffix_under_refused_bounds(client, possible, held, log, bounds, lost)
}

pub(crate) fn suffix_step_under_refused_bounds<
    S: Store,
    L: WatermarkLog,
    P: crate::storage::Platform,
>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    storage: &crate::storage::Storage<P>,
    bounds: SuffixBounds,
) -> (Result<Read<ShardRecord>, WriteRefused>, Option<SuffixDue>) {
    let lost = &mut LostTries::default();
    super::suffix_step_under_refused_bounds(client, possible, held, storage, bounds, lost)
}

/// `LostTries::add` adds each count to the count of its own kind, and a count stops at its ceiling apart from the
/// others: of six counts near the ceiling, the one at it stays, three cross it and stop there, one reaches it
/// exactly, and one stays below it at its exact sum.
#[test]
fn lost_tries_add_each_kind_to_its_own_and_saturate() {
    let more = LostTries {
        sample: 1,
        continuation: 2,
        certification: 3,
        extension: 4,
        placement: 5,
        open: 6,
    };
    let mut sum = LostTries {
        sample: 10,
        continuation: 20,
        certification: 30,
        extension: 40,
        placement: 50,
        open: 60,
    };
    sum.add(more);
    let added = LostTries {
        sample: 11,
        continuation: 22,
        certification: 33,
        extension: 44,
        placement: 55,
        open: 66,
    };
    assert_eq!(sum, added);
    let mut near = LostTries {
        sample: u64::MAX,
        continuation: u64::MAX - 1,
        certification: u64::MAX - 2,
        extension: u64::MAX - 3,
        placement: u64::MAX - 5,
        open: u64::MAX - 7,
    };
    near.add(more);
    let stopped = LostTries {
        sample: u64::MAX,
        continuation: u64::MAX,
        certification: u64::MAX,
        extension: u64::MAX,
        placement: u64::MAX,
        open: u64::MAX - 1,
    };
    assert_eq!(near, stopped);
}

/// A reader whose decode jobs run inline as each read completes.
pub(crate) trait Inline {
    fn complete(&mut self, range: DeviceRange, bytes: &[u8]);
    fn end_read(&mut self, range: DeviceRange, end: ReadEnd);
    fn fail_read(&mut self, range: DeviceRange) {
        self.end_read(range, FAILED_READ);
    }
    fn unread(&mut self, range: DeviceRange) {
        self.end_read(range, UNRECOVERED_READ);
    }
    fn load(self) -> SlotLoad;
}

impl Inline for SlotReader {
    fn complete(&mut self, range: DeviceRange, bytes: &[u8]) {
        let job = self.completed(range, bytes.to_vec()).job();
        settle(self.decode(), job);
        while let Some(job) = self.resume() {
            settle(self.decode(), Some(job));
        }
    }

    fn end_read(&mut self, range: DeviceRange, end: ReadEnd) {
        let taken = match end {
            ReadEnd::Status(status) if status.unrecovered_read() => self.unreadable(range, end),
            _ => self.failed(range, end),
        };
        let job = taken.job();
        settle(self.decode(), job);
        while let Some(job) = self.resume() {
            settle(self.decode(), Some(job));
        }
    }

    fn load(self) -> SlotLoad {
        assert!(self.done(), "every job ran");
        self.finish().expect("no helper failed")
    }
}

pub(crate) fn own() -> Target {
    Target {
        generation: ShardGeneration::new(3).unwrap(),
        owner: Host::new(OWNER).unwrap(),
        attempts: 1,
    }
}

/// A store holding the shard record of the tenure [`own`] names.
pub(crate) fn seeded() -> Shared {
    let store = Shared::new();
    client(&store)
        .create_shard(ShardRecord {
            attempts: own().attempts,
            ..record()
        })
        .unwrap();
    store
}

fn named(slot: u32, capture: u32) -> NamedCheckpoint {
    NamedCheckpoint {
        slot,
        session: SESSION,
        capture,
        units: 1,
    }
}

fn set(named: Option<NamedCheckpoint>) -> PossiblyNamed {
    PossiblyNamed::new((shard(), SESSION), layout(4), named)
}

/// A stage of `ck` holding the reservation for its slot, with every unit read back, for tests of the set's and the
/// Publish's arithmetic.
pub(crate) fn staged(possible: &mut PossiblyNamed, ck: NamedCheckpoint) -> StagedCheckpoint {
    let checkpoint = Checkpoint {
        shard: shard(),
        session: ck.session,
        capture: ck.capture,
    };
    let units = vec![Box::new([0; UNIT_LEN]); ck.units as usize];
    let mut stage = StagedCheckpoint::reserved_at(possible, checkpoint, ck.slot, units);
    for unit in 0..ck.units {
        stage.wrote(unit);
        stage.read_back((ck.slot, unit), &[0; UNIT_LEN]);
    }
    stage
}

/// Publishes `ck` through a fresh stage of it.
fn publish_named(
    host: &mut Client<Shared, MemLog>,
    possible: &mut PossiblyNamed,
    read: &Read<ShardRecord>,
    own: Target,
    known: Option<NamedCheckpoint>,
    ck: NamedCheckpoint,
) -> Result<Read<ShardRecord>, WriteRefused> {
    let mut stage = staged(possible, ck);
    publish(
        host,
        possible,
        read,
        (own, known),
        (&cut(stage.named().capture), CaptureEpoch::default()),
        &mut stage,
    )
}

/// Returns proof that one-slot pass `counter` completed under `(shard(), SESSION)`.
pub(crate) fn cut(counter: u32) -> CutIntact {
    cut_under((shard(), SESSION), counter)
}

/// Returns proof that one-slot pass `counter` completed under `tenure`.
fn cut_under(tenure: (crate::net::ownership::Shard, u64), counter: u32) -> CutIntact {
    let mut capture = Capture::at_counter(u64::from(counter) - 1);
    let cap = SideCap {
        entries: 1,
        words: 1,
    };
    capture
        .start((1, CaptureEpoch::default()), 1, 0, 1, true, cap)
        .unwrap();
    capture.advance(1).unwrap();
    capture.intact(tenure, CaptureEpoch::default()).unwrap()
}

pub(crate) fn read(client: &mut Client<impl Store, MemLog>) -> Read<ShardRecord> {
    client.read::<ShardRecord>(Key::Shard(shard())).unwrap()
}

#[test]
fn delayed_publish_after_confirm() {
    // The client maps a timeout and a failure reply to one `StoreError::Unknown`, so one held Publish covers both.
    {
        let reply = "unknown";
        let store = seeded();
        let mut host = client(&store);
        let mut possible = set(None);
        let first = read(&mut host);
        store.schedule(Arm::Hold);
        assert_eq!(
            publish_named(&mut host, &mut possible, &first, own(), None, named(0, 1)).map(|_| ()),
            Err(WriteRefused::Store(StoreError::Unknown)),
            "{reply}: the Publish is delayed and its reply is unknown"
        );
        assert!(
            possible.contains(0),
            "{reply}: an unknown Publish keeps its slot"
        );
        assert_eq!(possible.slots(), vec![0]);
        let current = read(&mut host);
        confirm(&mut host, &mut possible, &current, own()).unwrap();
        assert!(
            !possible.contains(0),
            "{reply}: the Confirm settles every earlier write"
        );
        assert_eq!(
            possible.quarantined(),
            [0],
            "{reply}: the unknown Publish's slot leaves the set for quarantine, not for reuse"
        );
        assert_eq!(possible.free_slot(), Some(1));
        assert_eq!(
            store.release(),
            vec![Outcome::NotCommitted(Refusal::Condition)],
            "{reply}: the delayed Publish fails on the record version"
        );
        assert_eq!(stored(&store).1.checkpoint, None, "{reply}");
    }

    for arm in crate::storage::store_tests::UNKNOWN {
        let store = seeded();
        let mut host = client(&store);
        let mut possible = set(None);
        let first = read(&mut host);
        store.schedule(arm);
        assert_eq!(
            publish_named(&mut host, &mut possible, &first, own(), None, named(1, 1)).map(|_| ()),
            Err(WriteRefused::Store(StoreError::Unknown)),
            "{arm:?}"
        );
        assert_eq!(
            possible.slots(),
            vec![1],
            "{arm:?}: an unknown Publish keeps its slot"
        );
        let committed = stored(&store).1.checkpoint;
        let (Arm::Timeout { commit } | Arm::Failure { commit }) = arm else {
            unreachable!("every unknown arm is a timeout or a failure reply");
        };
        assert_eq!(committed, commit.then(|| named(1, 1)), "{arm:?}");
        let current = read(&mut host);
        let confirmed = confirm(&mut host, &mut possible, &current, own()).unwrap();
        assert_eq!(confirmed.value().checkpoint, committed, "{arm:?}");
        assert_eq!(
            possible.slots(),
            committed.map(|ck| ck.slot).into_iter().collect::<Vec<_>>(),
            "{arm:?}: after the Confirm the set is the slot the store names"
        );
    }

    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(None);
    let first = read(&mut host);
    store.schedule(Arm::Hold);
    let _ = publish_named(&mut host, &mut possible, &first, own(), None, named(2, 1));
    let current = read(&mut host);
    confirm(&mut host, &mut possible, &current, own()).unwrap();
    store.release();
    let mut late = client(&store);
    let stale = read(&mut late);
    store.schedule(Arm::DoubleWin);
    let field_scoped = ShardRecord {
        checkpoint: Some(named(2, 1)),
        ..*stale.value()
    };
    let _ = late.replace(&first, field_scoped);
    let landed = stored(&store).1.checkpoint.map(|ck| ck.slot);
    assert_eq!(landed, Some(2));
    assert!(
        !possible.contains(2),
        "field-scoped control: the store names slot 2 outside the possibly-named set"
    );
}

#[test]
fn a_success_settles_the_set_only_after_every_earlier_write() {
    let version = |at: u64| crate::storage::store::Version::new(at).unwrap();
    let mut possible = set(Some(named(0, 1)));
    let a = possible.submit(Some(1));
    let b = possible.submit(Some(2));
    possible.succeeded(a, Some(named(1, 2)), version(2));
    assert_eq!(
        possible.slots(),
        vec![0, 1, 2],
        "a success with a later write unresolved keeps every slot"
    );
    possible.succeeded(b, Some(named(2, 3)), version(3));
    assert_eq!(possible.slots(), vec![2]);
    assert_eq!(
        possible.quarantined(),
        [1],
        "the slots this tenure wrote that the settling success dropped are quarantined"
    );
    assert_eq!(
        possible.free_slot(),
        Some(0),
        "the slot named at the tenure's start, which no attempt of the tenure reached, goes free"
    );

    let mut possible = set(None);
    let newer = possible.submit(Some(1));
    possible.succeeded(newer, Some(named(1, 2)), version(3));
    let older = possible.submit(Some(0));
    possible.succeeded(older, Some(named(0, 1)), version(2));
    assert_eq!(
        possible.slots(),
        vec![1, 0],
        "a success below the settled version keeps the settled slot"
    );
}

pub(crate) fn layout(slot_units: u32) -> Layout {
    Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * u64::from(slot_units),
        slots: 3,
        slot_units,
        entries: (slot_units - 1) * crate::failover::records::UNIT_ENTRIES as u32,
    }
}

/// The capture tests' entry of `slot`, `incarnation` and first unit `start`, under the session the slot tests' readers
/// admit, since a slot load withholds an entry of a session its reader does not admit.
pub(crate) fn entry(slot: usize, incarnation: u32, start: u64) -> CaptureEntry {
    CaptureEntry {
        session: SESSION,
        ..crate::storage::recovery::capture_tests::entry(slot, incarnation, start)
    }
}

/// `count` entries of distinct keys, slots and units.
pub(crate) fn entries(count: usize) -> Vec<CaptureEntry> {
    (0..count).map(|at| entry(at, 2, 8 * at as u64)).collect()
}

pub(crate) fn load_limits(count: usize) -> LoadLimits {
    LoadLimits {
        payload_end: 8 * count as u64 + 8,
        slot_count: count + 1,
        n_max: count + 1,
        ..limits()
    }
}

pub(crate) fn prefix(layout: &Layout, slot: u32, units: &[Box<[u8; UNIT_LEN]>]) -> Vec<u8> {
    let mut bytes = vec![0xEE; layout.units as usize * IO_UNIT];
    let start = (crate::failover::records::FIRST_SLOT_UNIT as usize
        + slot as usize * layout.slot_units as usize)
        * IO_UNIT;
    for (at, unit) in units.iter().enumerate() {
        bytes[start + at * IO_UNIT..start + (at + 1) * IO_UNIT].copy_from_slice(&unit[..]);
    }
    bytes
}

/// Over 16 KiB windows of a slot whose first unit is not window-aligned, so the first read is three units and every
/// later one a full window, a reader that copies each read into a spare buffer of a landed window
/// ([`SlotReader::completed_copy`]) reuses spares, never holds a buffer past one window (the reader's debug check),
/// and loads the same slot as one handed a fresh buffer per read.
#[test]
fn a_read_copied_into_a_spare_buffer_decodes_the_same_slot() {
    let read_len = 4 * IO_UNIT as u64;
    let entries = entries(41 * 377);
    let (layout, ck, bytes) = slot_image(&entries, false);
    let first = layout.prefix_unit(ck.slot, 0).unwrap() * IO_UNIT as u64;
    assert_eq!(
        first % read_len,
        IO_UNIT as u64,
        "the slot starts one unit past a window edge"
    );
    let reader = || {
        SlotReader::with_read_len(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &layout,
            shard(),
            (ck, 0, &[]),
            SESSION,
            (load_limits(entries.len()), &EngineBudget::unlimited()),
            routing(4),
            (read_len, WINDOWS),
        )
        .unwrap()
    };
    let mut loads = Vec::new();
    for copied in [false, true] {
        let mut reader = reader();
        let (mut lens, mut spares) = (Vec::new(), 0);
        while let Some(range) = reader.next_read() {
            let read = &bytes[range.start() as usize..range.end() as usize];
            lens.push(range.byte_len());
            let job = if copied {
                spares += usize::from(!reader.decode().spares_is_empty());
                reader.completed_copy(range, read).job()
            } else {
                reader.completed(range, read.to_vec()).job()
            };
            if let Some(job) = job {
                reader.decode().landed(run(job));
            }
            while let Some(job) = reader.decode().work() {
                reader.decode().landed(run(job));
            }
        }
        assert_eq!(
            lens[..2],
            [3 * IO_UNIT as u32, read_len as u32],
            "a short read, then a window"
        );
        assert!(!copied || spares > 0, "spare buffers were reused");
        assert!(reader.done());
        loads.push(reader.finish().unwrap());
    }
    let held: usize = loads[0].shards.iter().flatten().map(Chunk::len).sum();
    assert_eq!(
        (loads[0].verdict, held, loads[0].damage.is_none()),
        (Ok(()), entries.len(), true),
        "the fresh-buffer load holds every entry undamaged"
    );
    assert_eq!(loads[0], loads[1]);
}

/// Issues every read the reader admits, completes the read `pick` names, and runs decode jobs inline in the order
/// `pick` names, at times deferring them past the next completion, until the reader is done.
pub(crate) fn drive(
    reader: &mut SlotReader,
    bytes: &[u8],
    mut pick: impl FnMut(usize) -> usize,
) -> Vec<(DeviceRange, usize)> {
    let (mut issued, mut flight, mut jobs) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        while let Some(range) = reader.next_read() {
            flight.push(range);
            issued.push((range, flight.len()));
        }
        if flight.is_empty() && jobs.is_empty() {
            break;
        }
        if !flight.is_empty() {
            let range = flight.remove(pick(flight.len()));
            let start = range.start() as usize;
            jobs.extend(
                reader
                    .completed(
                        range,
                        bytes[start..start + range.byte_len() as usize].to_vec(),
                    )
                    .job(),
            );
        }
        loop {
            jobs.extend(std::iter::from_fn(|| reader.resume()));
            jobs.extend(std::iter::from_fn(|| reader.decode().work()));
            let at = pick(jobs.len() + 1);
            if jobs.is_empty() || (at == jobs.len() && !flight.is_empty()) {
                break;
            }
            let job = jobs.swap_remove(at.min(jobs.len() - 1));
            reader.decode().landed(run(job));
        }
    }
    assert!(reader.done());
    issued
}

/// The reader shape the obligation states, in literals: every read lies in one 256 KiB-aligned window of the slot,
/// every read but the first and last is a whole window, and at least 16 are outstanding while 16 or more remain.
fn shape(issued: &[(DeviceRange, usize)], slot: (u64, u64)) -> Result<(), String> {
    const WINDOW: u64 = 256 * 1024;
    const DEPTH: usize = 16;
    let mut at = slot.0;
    for (index, (range, flight)) in issued.iter().enumerate() {
        let (start, end) = (range.start(), range.start() + u64::from(range.byte_len()));
        if start != at || end > slot.1 || start / WINDOW != (end - 1) / WINDOW {
            return Err(format!(
                "read {index} at {start}..{end} leaves its window or the slot"
            ));
        }
        let first_or_last = index == 0 || end == slot.1;
        if !first_or_last && (!start.is_multiple_of(WINDOW) || end - start != WINDOW) {
            return Err(format!("read {index} is not a whole window"));
        }
        let remaining = issued.len() - index;
        if remaining >= DEPTH && index >= DEPTH - 1 && *flight < DEPTH {
            return Err(format!("read {index} issued with {flight} outstanding"));
        }
        at = end;
    }
    (at == slot.1)
        .then_some(())
        .ok_or_else(|| "the reads do not cover the slot".to_string())
}

/// Completes every read the reader issues and lands its window inline, and runs destination jobs only once the reader
/// issues no read, so the decode holds as many windows as its cap admits; returns whether the cap was reached.
fn drive_to_the_cap(reader: &mut SlotReader, bytes: &[u8]) -> bool {
    let (mut landed, mut capped) = (0, false);
    while !reader.done() {
        while let Some(range) = reader.next_read() {
            let start = range.start() as usize;
            let job = reader
                .completed(
                    range,
                    bytes[start..start + range.byte_len() as usize].to_vec(),
                )
                .job();
            if let Some(job) = job {
                reader.decode().landed(run(job));
            }
            landed += 1;
        }
        capped |= landed - reader.decode().released() == WINDOWS;
        while let Some(job) = reader.decode().work() {
            reader.decode().landed(run(job));
        }
    }
    capped
}

fn drive_torn(reader: &mut SlotReader, bytes: &[u8], block: usize) -> usize {
    let mut issues = 0;
    while !reader.done() {
        let mut moved = false;
        while let Some(range) = reader.next_read() {
            let start = range.start() as usize;
            let mut read = bytes[start..start + range.byte_len() as usize].to_vec();
            if (start..start + read.len()).contains(&block) {
                issues += 1;
                read[block - start + IO_UNIT - issues] ^= 1;
            }
            if let Some(job) = reader.completed(range, read).job() {
                reader.decode().landed(run(job));
            }
            moved = true;
        }
        while let Some(job) = reader.decode().work() {
            reader.decode().landed(run(job));
            moved = true;
        }
        assert!(
            moved,
            "the reader issues a read or holds a job until it is done"
        );
    }
    issues
}

/// The estimate charges the guards' buffers the bound every routing of a slot's rows keeps them within, which
/// `recovery::checkpoint_tests::a_slot_routed_to_one_destination_holds_its_guard_buffers_within_the_charge` measures:
/// three words a row and, per destination, its bitmaps and four key words, for an empty slot, a slot of one data
/// unit and a slot of 2000 data units over 1, 9 and 69 destinations. Over windows of no bytes the limits reach
/// `SlotDecode::bytes` through that charge alone, so the estimate under these limits exceeds the estimate under the
/// limits of a one-slot pool by the difference of the two bounds.
#[test]
fn the_estimate_charges_the_guards_buffers_the_bound_every_routing_keeps() {
    use crate::storage::recovery::checkpoint::guard_buffers;
    use crate::storage::recovery::checkpoint_tests::guard_bound;
    let limits = load_limits(41 * 2000);
    let small = load_limits(0);
    for units in [1, 2, 2001] {
        for destinations in [1, 9, 69] {
            assert_eq!(
                guard_buffers((units as u32, units as u32), &limits, destinations),
                guard_bound(units, &limits, destinations),
                "{units} units over {destinations} destinations"
            );
            let estimate = |limits: &LoadLimits| {
                SlotDecode::bytes((units as u32, units as u32), limits, destinations, (0, 0))
                    .unwrap() as u128
            };
            assert_eq!(
                estimate(&limits) - estimate(&small),
                guard_bound(units, &limits, destinations)
                    - guard_bound(units, &small, destinations),
                "{units} units over {destinations} destinations, through the estimate"
            );
        }
    }
}

/// A full slot's decode holds every entry in window storage reserved for exactly the window's openers, never more than
/// the slot's rows, and peaks within the bytes the reader charges while it streams and while it seals, with distinct
/// fingerprints, with every fingerprint colliding, where each seal compares every key, and with every key shared,
/// whether destination jobs run as soon as they exist or wait until the decode holds its window cap.
#[test]
fn a_full_slot_decode_holds_exact_chunks_within_the_charge() {
    let count = 41 * 64 * (WINDOWS + 4);
    let distinct = entries(count);
    let mut shared = distinct.clone();
    for entry in &mut shared {
        entry.key = distinct[0].key;
    }
    let limits = load_limits(count);
    let colliding = colliding(&distinct);
    for (entries, hold) in [
        (&distinct, false),
        (&colliding, false),
        (&distinct, true),
        (&shared, false),
    ] {
        let (layout, ck, bytes) = slot_image(entries, false);
        let charge = |windows| {
            SlotDecode::bytes(
                (ck.units, layout.slot_units),
                &limits,
                4,
                (windows, READ_LEN as usize),
            )
            .unwrap()
        };
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        let mut reader = SlotReader::new(
            Crc32c::detect(),
            &layout,
            shard(),
            (ck, 0, &[]),
            SESSION,
            (limits, &EngineBudget::unlimited()),
            routing(4),
        )
        .unwrap();
        if hold {
            assert!(
                drive_to_the_cap(&mut reader, &bytes),
                "the decode holds its window cap"
            );
        } else {
            drive(&mut reader, &bytes, |_| 0);
        }
        let driven = crate::instrument::peak_bytes().wrapping_sub(live);
        crate::instrument::reset_peak();
        let slot = reader.finish().unwrap();
        let verdict = crate::instrument::peak_bytes().wrapping_sub(live);
        let refused = std::ptr::eq(entries, &shared);
        let held: usize = slot.shards.iter().flatten().map(Chunk::len).sum();
        let storage: std::collections::BTreeMap<usize, usize> =
            (slot.shards.iter().flatten().map(Chunk::storage)).collect();
        let reserved: usize = storage.values().sum();
        let expected = if refused {
            Err(LoadRefusal::Key)
        } else {
            Ok(())
        };
        assert_eq!(
            (slot.verdict, held),
            (expected, count),
            "a whole slot loads every entry, refused Key when every key is shared"
        );
        assert!(
            reserved <= (ck.units as usize - 1) * 41,
            "the windows reserve {reserved}"
        );
        let peak = driven.max(verdict);
        assert!(
            peak <= charge(WINDOWS),
            "peak {peak} within {}",
            charge(WINDOWS)
        );
        assert!(
            verdict <= charge(0),
            "verdict {verdict} within {}",
            charge(0)
        );
    }
}

#[test]
fn a_decode_whose_extents_reach_every_destination_holds_its_cap_within_the_charge() {
    let count = 41 * 64 * (WINDOWS + 4);
    let mut entries = entries(count);
    for entry in &mut entries {
        entry.extents = vec![ExtentLocator::new(0, 64).unwrap().bits()];
    }
    let limits = LoadLimits {
        payload_end: 64,
        ..load_limits(count)
    };
    let (layout, ck, bytes) = slot_image(&entries, false);
    let charge = SlotDecode::bytes(
        (ck.units, layout.slot_units),
        &limits,
        64,
        (WINDOWS, READ_LEN as usize),
    )
    .unwrap();
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        &layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (limits, &EngineBudget::unlimited()),
        routing(64),
    )
    .unwrap();
    assert!(
        drive_to_the_cap(&mut reader, &bytes),
        "the decode holds its window cap"
    );
    let load = reader.finish().unwrap();
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    assert!(load.verdict.is_err(), "{:?}", load.verdict);
    assert!(peak <= charge, "peak {peak} within the charge {charge}");
}

#[test]
fn slot_reader_command_shape() {
    let count = 41 * 2200;
    let entries = entries(count);
    let crc = Crc32c::detect();
    let slot_units = units(rows(&entries)) as u32;
    let layout = layout(slot_units);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 4,
    };
    let encoded = encode(crc, checkpoint, &entries, u32::MAX).unwrap();
    let bytes = prefix(&layout, 1, &encoded);
    let ck = NamedCheckpoint {
        slot: 1,
        session: SESSION,
        capture: 4,
        units: slot_units,
    };
    let mut reader = SlotReader::new(
        crc,
        &layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (load_limits(count), &EngineBudget::unlimited()),
        routing(4),
    )
    .unwrap();
    let issued = drive(&mut reader, &bytes, |_| 0);
    let start =
        (crate::failover::records::FIRST_SLOT_UNIT + u64::from(slot_units)) * IO_UNIT as u64;
    let slot = (start, start + u64::from(slot_units) * IO_UNIT as u64);
    assert!(issued.len() > 2 * READ_DEPTH, "{} reads", issued.len());
    assert_eq!(shape(&issued, slot), Ok(()));
    assert_eq!(whole(reader.load()), GuardedLoad::Warm(entries));

    let serial: Vec<(DeviceRange, usize)> = (slot.0..slot.1)
        .step_by(IO_UNIT)
        .map(|at| (DeviceRange::new(at, IO_UNIT as u32).unwrap(), 1))
        .collect();
    assert_eq!(
        shape(&serial, slot),
        Err("read 1 is not a whole window".to_string()),
        "control: 4 KiB reads at queue depth 1 fail the shape check"
    );
    let shallow: Vec<(DeviceRange, usize)> = issued.iter().map(|(range, _)| (*range, 1)).collect();
    assert_eq!(
        shape(&shallow, slot),
        Err("read 15 issued with 1 outstanding".to_string()),
        "control: whole windows at queue depth 1 fail the depth clause"
    );
}

/// A checkpoint of up to 3000 entries of one to three extents each, with each of an overlap, an extent outside the
/// payload area, a zero-length last extent, a tail past one unit, a last record too short for its header, a shared
/// key, a shared slot, a capacity the extents overrun, an entry cap below the count and invalid limits planted at
/// random.
pub(crate) fn generated(rng: &mut SplitMix64) -> (Vec<CaptureEntry>, LoadLimits) {
    let count = 1 + rng.next_u64() as usize % 3000;
    let mut entries = entries(count);
    for (at, entry) in entries.iter_mut().enumerate() {
        entry.extents = (0..1 + rng.next_u64() % 3)
            .map(|extent| {
                ExtentLocator::new(8 * at as u64 + extent, 1)
                    .unwrap()
                    .bits()
            })
            .collect();
    }
    let pair = |rng: &mut SplitMix64| {
        let (a, b) = (
            rng.next_u64() as usize % count,
            rng.next_u64() as usize % count,
        );
        (a != b).then_some((a, b))
    };
    if rng.next_u64().is_multiple_of(2)
        && let Some((a, b)) = pair(rng)
    {
        entries[b].extents[0] = entries[a].extents[0];
    }
    if rng.next_u64().is_multiple_of(4) {
        let at = rng.next_u64() as usize % count;
        entries[at].extents[0] = ExtentLocator::new(1 << 20, 1).unwrap().bits();
    }
    if rng.next_u64().is_multiple_of(8) {
        let at = rng.next_u64() as usize % count;
        let last = entries[at].extents.len() - 1;
        entries[at].extents[last] = ExtentLocator::new(8 * at as u64 + 6, 0).unwrap().bits();
    }
    if rng.next_u64().is_multiple_of(8) {
        entries[rng.next_u64() as usize % count].tail = IO_UNIT as u16;
    }
    if rng.next_u64().is_multiple_of(8) {
        entries[rng.next_u64() as usize % count].tail = 1;
    }
    if rng.next_u64().is_multiple_of(4) {
        // An extent across the range edge of a destination at four or sixteen destinations, and at times a second
        // extent overlapping it in part.
        let shards = [4, 16][rng.next_u64() as usize % 2];
        let edge = (8 * count as u64 + 8).div_ceil(shards) * (1 + rng.next_u64() % (shards - 1));
        let (at, len) = (
            (edge.saturating_sub(4) / 8) as usize,
            2 + rng.next_u64() % 15,
        );
        if at < count && edge > len / 2 {
            let start = edge - len / 2;
            entries[at].extents = vec![ExtentLocator::new(start, len as u32).unwrap().bits()];
            if rng.next_u64().is_multiple_of(2)
                && let Some((_, b)) = pair(rng).filter(|&(_, b)| b != at)
            {
                entries[b].extents[0] = ExtentLocator::new(start + 1, len as u32).unwrap().bits();
            }
        }
    }
    if rng.next_u64().is_multiple_of(6)
        && let Some((a, b)) = pair(rng)
    {
        entries[b].key = entries[a].key;
    }
    if rng.next_u64().is_multiple_of(6)
        && let Some((a, b)) = pair(rng)
    {
        entries[b].allocation = entries[a].allocation;
    }
    let mut limits = load_limits(count);
    if rng.next_u64().is_multiple_of(4) {
        let total = rows(&entries);
        limits.reserve_units = limits.payload_end - total / 2;
    }
    if count > 1 && rng.next_u64().is_multiple_of(10) {
        limits.n_max = count - 1;
    }
    if rng.next_u64().is_multiple_of(12) {
        limits.reserve_units = limits.payload_end + 1;
    }
    (entries, limits)
}

/// `entries` encoded into slot 2 under capture 9, torn in the last unit when `tear`: the layout, the named checkpoint
/// and the prefix image.
pub(crate) fn slot_image(
    entries: &[CaptureEntry],
    tear: bool,
) -> (Layout, NamedCheckpoint, Vec<u8>) {
    slot_image_under(entries, tear, SESSION)
}

/// [`slot_image`] written by the session `session`.
pub(crate) fn slot_image_under(
    entries: &[CaptureEntry],
    tear: bool,
    session: u64,
) -> (Layout, NamedCheckpoint, Vec<u8>) {
    let slot_units = units(rows(entries)) as u32;
    let layout = layout(slot_units.max(2));
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut encoded = encode(Crc32c::detect(), checkpoint, entries, layout.slot_units).unwrap();
    if tear {
        encoded.last_mut().unwrap()[IO_UNIT - 1] ^= 1;
    }
    let ck = NamedCheckpoint {
        slot: 2,
        session,
        capture: 9,
        units: slot_units,
    };
    (layout, ck, prefix(&layout, 2, &encoded))
}

/// A reader of `ck` under `layout` and `limits` over `shards` destinations.
pub(crate) fn slot_reader(
    layout: &Layout,
    ck: NamedCheckpoint,
    limits: LoadLimits,
    shards: usize,
) -> SlotReader {
    let unlimited = EngineBudget::unlimited();
    SlotReader::new(
        Crc32c::detect(),
        layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (limits, &unlimited),
        routing(shards),
    )
    .unwrap()
}

/// The entries of the checkpoint `named` as the slot reader loads them from `image`, the bytes of a volume from its
/// first, with no suffix behind them; `None` where the slot does not decode whole, the reader withholds an entry for
/// its session or the load's guard refuses them. The reader is [`slot_reader`]'s: session [`SESSION`] of [`shard`] over
/// blocks written `Atomic`, so a whole checkpoint of a later session, another shard or sealed blocks gives `None` as
/// well. `checkpoint_entries` of the warm load's simulation tests decodes the units with no slot reader, under a
/// storage's geometry and as the capturing session.
pub(crate) fn whole_entries(
    layout: &Layout,
    named: NamedCheckpoint,
    limits: LoadLimits,
    image: &[u8],
) -> Option<Vec<CaptureEntry>> {
    let mut reader = slot_reader(layout, named, limits, 1);
    while let Some(range) = reader.next_read() {
        let start = range.start() as usize;
        reader.complete(range, &image[start..start + range.byte_len() as usize]);
    }
    let load = reader.load();
    if load.damage.is_some() || load.slot_withheld != 0 {
        return None;
    }
    match load.load() {
        GuardedLoad::Warm(entries) => Some(entries),
        GuardedLoad::Cold { .. } => None,
    }
}

/// The load of `entries`, torn in the last unit when `tear`, through a reader over one, four or sixteen destinations
/// whose reads complete and jobs run in random orders.
fn streamed(
    entries: &[CaptureEntry],
    limits: LoadLimits,
    rng: &mut SplitMix64,
    tear: bool,
) -> SlotLoad {
    let shards = [1, 4, 16][rng.next_u64() as usize % 3];
    streamed_over(entries, limits, rng, tear, shards)
}

/// The load of `entries` through a reader over `shards` destinations, as [`streamed`] states.
fn streamed_over(
    entries: &[CaptureEntry],
    limits: LoadLimits,
    rng: &mut SplitMix64,
    tear: bool,
    shards: usize,
) -> SlotLoad {
    let (layout, ck, bytes) = slot_image(entries, tear);
    let mut reader = slot_reader(&layout, ck, limits, shards);
    drive(&mut reader, &bytes, |len| rng.next_u64() as usize % len);
    reader.load()
}

/// Whether an in-bounds extent of `entries` spans the edge of two destination ranges among `shards` destinations,
/// whose ranges each hold `ceil(payload / shards)` units.
fn spans_an_edge(entries: &[CaptureEntry], limits: LoadLimits, shards: u64) -> bool {
    let per = (limits.payload_end - limits.payload_start).div_ceil(shards);
    entries
        .iter()
        .flat_map(|entry| &entry.extents)
        .any(|&bits| {
            let locator = ExtentLocator::from_bits(bits);
            let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
            let end = start + len;
            len > 0
                && start >= limits.payload_start
                && end <= limits.payload_end
                && (start - limits.payload_start) / per != (end - 1 - limits.payload_start) / per
        })
}

fn planted<T>(plant: Plant, run: impl FnOnce() -> T) -> T {
    PLANT.with(|cell| cell.set(Some(plant)));
    let load = run();
    PLANT.with(|cell| cell.set(None));
    load
}

#[test]
fn streamed_guard_equals_batch_guard() {
    let mut rng = SplitMix64::new(0x1294);
    let (mut per_window, mut all_or_nothing, mut guarded_torn, mut split) = (false, false, 0, 0);
    let mut verdicts = Vec::new();
    let mut across = entries(3000);
    across[2900].extents = across[0].extents.clone();
    for case in 0..120 {
        let (entries, limits) = if case == 0 {
            (across.clone(), load_limits(3000))
        } else {
            generated(&mut rng)
        };
        let batch = canon(guarded_load(
            entries.clone(),
            limits,
            &EngineBudget::unlimited(),
        ));
        verdicts.push(match batch {
            GuardedLoad::Warm(_) => None,
            GuardedLoad::Cold { refusal, .. } => Some(refusal),
        });
        assert_eq!(
            whole(streamed(&entries, limits, &mut rng, false)),
            batch,
            "case {case}"
        );
        for shards in [4, 16] {
            if spans_an_edge(&entries, limits, shards) {
                split += 1;
                assert_eq!(
                    whole(streamed_over(
                        &entries,
                        limits,
                        &mut rng,
                        false,
                        shards as usize
                    )),
                    batch,
                    "case {case}: a span split over {shards} destinations"
                );
            }
        }
        let last = units(rows(&entries)) as usize - 1;
        let kept = canonical(outside(&entries, last));
        let (damage, load) = damaged(streamed(&entries, limits, &mut rng, true));
        assert_eq!(damage.failed, [last as u32], "case {case}");
        assert_eq!(damage.alarm(), LoadRefusal::StaleWrite, "case {case}");
        assert_eq!(
            loaded(load.clone()),
            kept,
            "case {case}: a torn last unit loses only its own entries"
        );
        // When no entry's rows cross into the torn unit, the guard saw exactly the kept entries' rows, so its verdict
        // is the batch guard's over them.
        let uncut = rows(&kept) == (last as u64 - 1) * crate::failover::records::UNIT_ENTRIES;
        if uncut {
            assert_eq!(
                load,
                canon(guarded_load(
                    kept.clone(),
                    limits,
                    &EngineBudget::unlimited()
                )),
                "case {case}: the intact entries get the batch guard's verdict"
            );
            guarded_torn += usize::from(matches!(load, GuardedLoad::Cold { .. }));
        }
        let passes = matches!(batch, GuardedLoad::Warm(_));
        if passes {
            assert_eq!(
                load,
                GuardedLoad::Warm(kept.clone()),
                "case {case}: the intact entries of a slot that passes whole pass"
            );
        }
        PER_WINDOW.with(|cell| cell.set(true));
        per_window |= whole(streamed(&entries, limits, &mut rng, false)) != batch;
        PER_WINDOW.with(|cell| cell.set(false));
        all_or_nothing |= passes
            && !kept.is_empty()
            && planted(Plant::AllOrNothing, || {
                streamed(&entries, limits, &mut rng, true)
            })
            .load()
                != GuardedLoad::Warm(kept);
    }
    assert!(
        guarded_torn > 0,
        "some torn slot's intact entries are refused by the guard"
    );
    assert!(split > 0, "some case splits a span at a destination edge");
    for verdict in [
        None,
        Some(LoadRefusal::Limits),
        Some(LoadRefusal::Entries),
        Some(LoadRefusal::Overlap),
        Some(LoadRefusal::Bounds),
        Some(LoadRefusal::Key),
        Some(LoadRefusal::Slot),
        Some(LoadRefusal::Units),
    ] {
        assert!(
            verdicts.contains(&verdict),
            "no generated case yields {verdict:?}"
        );
    }
    assert!(
        per_window,
        "control: a guard checking overlap per window only returns another verdict than the batch guard"
    );
    assert!(
        all_or_nothing,
        "control: a reader that loads nothing from a damaged slot loses entries no damaged unit holds"
    );
}

#[test]
fn a_pass_s_hold_and_its_proof_each_publish_that_the_log_awaits_its_open() {
    use crate::storage::publish_tests::{TRIES, budget, index_config, key, storage};
    for proved in [false, true] {
        let s = storage(4, &index_config(&[4], (1, 1), 2));
        let bound = crate::storage::volume_fixture::prefix_layout(&s);
        s.set_attached_layout(bound).unwrap();
        (s.set_block_write(crate::storage::device::BlockWrite::Atomic)).unwrap();
        let (bound, _) = observed_completed(&s, key(1));
        bound.publish(TRIES, &mut budget()).unwrap();
        let counter = s.start_capture(4, true, 4).unwrap();
        assert!(!s.awaits_open(), "premise: the tenure requires no log yet");
        if proved {
            drain(&s);
            s.cut_intact((shard(), SESSION), counter).unwrap();
        } else {
            s.hold_capture(counter).unwrap();
        }
        assert!(s.awaits_open(), "proved {proved}");
    }
}

/// A member of an in-progress capture is removed after `t0` and its unit is reused by another key while the cut
/// still names the member on that unit. The capture's publication proof refuses `Released`, so no Publish names the
/// reused unit; a pass in which no member left before the proof publishes the same snapshot and loads it warm. The
/// proof requires the tenure's suffix, so a removal after the proof and before the Publish refuses `History` while
/// the log is unopened and the pass stays intact, and a stale counter refuses `Superseded`.
#[test]
fn evict_reuse_during_capture() {
    use crate::storage::publish_tests::{TRIES, budget, index_config, key, storage};
    use crate::storage::recovery::CaptureError;
    use crate::storage::remove::RemoveError;
    let crc = Crc32c::detect();
    let layout = layout(2);
    let staged = |captured: &[CaptureEntry], possible: &mut PossiblyNamed, bytes: &mut [u8]| {
        let checkpoint = Checkpoint {
            shard: shard(),
            session: SESSION,
            capture: 1,
        };
        let mut stage = StagedCheckpoint::new(
            (crc, crate::storage::device::BlockWrite::Atomic),
            possible,
            (checkpoint, captured),
            &EngineBudget::unlimited(),
        )
        .unwrap();
        land(&layout, &mut stage, bytes);
        stage
    };
    for removed in [true, false] {
        let s = storage(4, &index_config(&[4], (1, 1), 2));
        let bound = crate::storage::volume_fixture::prefix_layout(&s);
        s.set_attached_layout(bound).unwrap();
        (s.set_block_write(crate::storage::device::BlockWrite::Atomic)).unwrap();
        let (bound, kept) = observed_completed(&s, key(3));
        bound.publish(TRIES, &mut budget()).unwrap();
        let (bound, before) = observed_completed(&s, key(1));
        let a = bound.publish(TRIES, &mut budget()).unwrap();
        let counter = s.start_capture(4, true, 4).unwrap();
        if removed {
            s.remove(&key(1), a, TRIES, &mut budget()).unwrap();
            let _ = s.certify(&mut budget()).unwrap();
            for _ in 0..4 {
                s.service(&mut budget()).unwrap();
            }
            let (bound, after) = observed_completed(&s, key(2));
            bound.publish(TRIES, &mut budget()).unwrap();
            assert_eq!(
                before.extents, after.extents,
                "the evicted entry's unit is reused"
            );
        }
        let mut captured = drain(&s);
        captured.sort_by_key(CaptureEntry::slot);
        let mut expected = vec![before, kept];
        expected.sort_by_key(CaptureEntry::slot);
        assert_eq!(captured, expected, "the cut is the t0 snapshot");
        // The tenure's reader admits only its own generation's sessions, which the test storage's do not share.
        for entry in captured.iter_mut().chain(&mut expected) {
            entry.session = SESSION;
        }
        let store = seeded();
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
        let mut bytes = vec![0; layout.units as usize * IO_UNIT];
        let mut stage = staged(&captured, &mut possible, &mut bytes);
        let current = read(&mut host);
        assert_eq!(
            s.cut_intact((shard(), SESSION), counter + 1),
            Err(CaptureError::Superseded),
            "a proof names only the current pass"
        );
        let published = s.cut_intact((shard(), SESSION), counter).map(|cut| {
            if !removed {
                assert_eq!(
                    s.remove(&key(1), a, TRIES, &mut budget()).err(),
                    Some(RemoveError::History),
                    "the proof requires the suffix, whose unopened log records no removal"
                );
            }
            publish(
                &mut host,
                &mut possible,
                &current,
                (own(), None),
                (&cut, s.capture_epoch()),
                &mut stage,
            )
        });
        if removed {
            assert_eq!(
                published.map(|_| ()),
                Err(CaptureError::Released),
                "a cut naming a released member's unit does not publish"
            );
            assert_eq!(
                stored(&store).1.checkpoint,
                None,
                "no Publish reached the store"
            );
            assert_eq!(possible.slots(), Vec::<u32>::new());
            assert!(
                !s.pool().capture_lock().unwrap().suffix.required(),
                "a refused proof requires no suffix"
            );
            continue;
        }
        published.unwrap().unwrap();
        assert!(
            s.cut_intact((shard(), SESSION), counter).is_ok(),
            "the refused removal left the pass intact"
        );
        let mut reader = SlotReader::new(
            crc,
            &layout,
            shard(),
            (stage.named(), 0, &[]),
            SESSION,
            (limits(), &EngineBudget::unlimited()),
            routing(4),
        )
        .unwrap();
        drive(&mut reader, &bytes, |_| 0);
        assert_eq!(whole(reader.load()), GuardedLoad::Warm(expected));
    }
}

/// Stages `captured` as capture `proof.counter()` of `(shard(), SESSION)` over a fresh seeded store, lands and reads
/// back every unit, and publishes it under `proof` and the storage epoch `epoch`; returns the Publish's outcome and the
/// checkpoint the store then names.
pub(crate) fn published_capture(
    captured: &[CaptureEntry],
    (proof, epoch): (&CutIntact, CaptureEpoch),
) -> (Result<(), WriteRefused>, Option<NamedCheckpoint>) {
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout(2), None);
    let current = read(&mut host);
    let published = published_over(
        (&mut host, &mut possible),
        (&current, own(), None),
        (proof, epoch),
        captured,
    );
    (published.map(|_| ()), stored(&store).1.checkpoint)
}

/// Stages `captured` as the checkpoint of `proof`'s pass, lands and reads back every unit, then publishes it over
/// `read`, which shows `own` and the `known` checkpoint.
pub(crate) fn published_over(
    (host, possible): (&mut Client<Shared, MemLog>, &mut PossiblyNamed),
    (read, own, known): (&Read<ShardRecord>, Target, Option<NamedCheckpoint>),
    (proof, epoch): (&CutIntact, CaptureEpoch),
    captured: &[CaptureEntry],
) -> Result<Read<ShardRecord>, WriteRefused> {
    let layout = *possible.layout();
    let (shard, session) = proof.tenure();
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: proof.counter(),
    };
    let budget = EngineBudget::unlimited();
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        possible,
        (checkpoint, captured),
        &budget,
    )
    .unwrap();
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    land(&layout, &mut stage, &mut bytes);
    publish(
        host,
        possible,
        read,
        (own, known),
        (proof, epoch),
        &mut stage,
    )
}

/// Writes every unit of `stage` into the prefix image `bytes` and takes each unit's read-back of the image.
pub(crate) fn land(layout: &Layout, stage: &mut StagedCheckpoint, bytes: &mut [u8]) {
    let start = (crate::failover::records::FIRST_SLOT_UNIT as usize
        + stage.slot() as usize * layout.slot_units as usize)
        * IO_UNIT;
    for unit in 0..stage.units().len() {
        let at = start + unit * IO_UNIT;
        stage.wrote(unit as u32);
        bytes[at..at + IO_UNIT].copy_from_slice(&stage.units()[unit][..]);
        let read: [u8; UNIT_LEN] = bytes[at..at + IO_UNIT].try_into().unwrap();
        stage.read_back((stage.slot(), unit as u32), &read);
    }
}

fn published_image(
    (store, arm): (&Shared, Option<Arm>),
    host: &mut Client<Shared, MemLog>,
    possible: &mut PossiblyNamed,
    layout: &Layout,
    bytes: &mut [u8],
    capture: u32,
) -> (NamedCheckpoint, Vec<CaptureEntry>, Result<(), WriteRefused>) {
    let (mut stage, entries) = landed(possible, layout, bytes, capture);
    let current = read(host);
    let known = current.value().checkpoint;
    if let Some(arm) = arm {
        store.schedule(arm);
    }
    let published = publish(
        host,
        possible,
        &current,
        (own(), known),
        (&cut(stage.named().capture), CaptureEpoch::default()),
        &mut stage,
    )
    .map(|_| ());
    (stage.named(), entries, published)
}

fn recovered(
    store: &Shared,
    layout: &Layout,
    bytes: &[u8],
) -> (Option<NamedCheckpoint>, GuardedLoad) {
    let mut host = client(store);
    let mut possible = set(None);
    let current = read(&mut host);
    let confirmed = confirm(&mut host, &mut possible, &current, own()).unwrap();
    let named = confirmed.value().checkpoint;
    assert_eq!(
        possible.slots(),
        named.map(|ck| ck.slot).into_iter().collect::<Vec<_>>(),
        "the Confirm proves which slot is named"
    );
    let Some(ck) = named else {
        return (None, GuardedLoad::Warm(Vec::new()));
    };
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (load_limits(50), &EngineBudget::unlimited()),
        routing(4),
    )
    .unwrap();
    drive(&mut reader, bytes, |_| 0);
    (named, whole(reader.load()))
}

#[test]
fn checkpoint_unit_inflight() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (first, entries, published) = published_image(
        (&store, None),
        &mut host,
        &mut possible,
        &layout,
        &mut bytes,
        1,
    );
    assert_eq!(published, Ok(()));
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 2,
    };
    let mut next = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert_ne!(next.slot(), first.slot);
    for unit in 0..next.units().len() {
        next.wrote(unit as u32);
        let at = (crate::failover::records::FIRST_SLOT_UNIT as usize
            + next.slot() as usize * layout.slot_units as usize
            + unit)
            * IO_UNIT;
        bytes[at..at + 512].fill(0x5A);
    }
    let exposed = next.slot();
    next.abandon(&mut possible);
    assert_eq!(
        possible.quarantined(),
        [exposed],
        "the slot a unit write reached is quarantined for the rest of the tenure"
    );
    assert_ne!(possible.free_slot(), Some(exposed));
    drop(host);
    let (named, load) = recovered(&store, &layout, &bytes);
    assert_eq!(
        named,
        Some(first),
        "a crash with a unit in flight leaves the earlier checkpoint named"
    );
    assert_eq!(load, GuardedLoad::Warm(entries));
}

#[test]
fn publish_unacknowledged() {
    for applied in [true, false] {
        let layout = layout(4);
        let store = seeded();
        let mut host = client(&store);
        let mut possible = set(None);
        let mut bytes = vec![0; layout.units as usize * IO_UNIT];
        let (first, first_entries, published) = published_image(
            (&store, None),
            &mut host,
            &mut possible,
            &layout,
            &mut bytes,
            1,
        );
        assert_eq!(published, Ok(()));
        let (_, second_entries, unknown) = published_image(
            (&store, Some(Arm::Hold)),
            &mut host,
            &mut possible,
            &layout,
            &mut bytes,
            2,
        );
        assert_eq!(
            unknown,
            Err(WriteRefused::Store(StoreError::Unknown)),
            "the second Publish's reply is unknown"
        );
        drop(host);
        if applied {
            store.release();
        }
        let (named, load) = recovered(&store, &layout, &bytes);
        let late = store.release();
        if applied {
            assert_eq!(late, Vec::new(), "the applied Publish left nothing held");
            let second = named.expect("the applied Publish names the second checkpoint");
            assert_eq!(second.capture, 2);
            assert_eq!(load, GuardedLoad::Warm(second_entries));
        } else {
            assert_eq!(
                late,
                vec![Outcome::NotCommitted(Refusal::Condition)],
                "the Publish applied after the Confirm fails on the record version"
            );
            assert_eq!(stored(&store).1.checkpoint, Some(first));
            assert_eq!(named, Some(first));
            assert_eq!(load, GuardedLoad::Warm(first_entries));
        }
    }
}

/// A damaged unit of the named slot loses only the entries with a row on it: the load keeps every other entry, names
/// the damaged unit, and raises the stale-write alarm for a failed check and the unreadable alarm for a failed read.
#[test]
fn a_torn_unit_loses_only_its_entries_and_raises_the_stale_write_alarm() {
    let count = 200;
    let entries = entries(count);
    let crc = Crc32c::detect();
    let slot_units = units(rows(&entries)) as u32;
    let layout = layout(slot_units);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 6,
    };
    let encoded = encode(crc, checkpoint, &entries, u32::MAX).unwrap();
    let ck = NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 6,
        units: slot_units,
    };
    let reader = || {
        SlotReader::new(
            crc,
            &layout,
            shard(),
            (ck, 0, &[]),
            SESSION,
            (load_limits(count), &EngineBudget::unlimited()),
            routing(4),
        )
        .unwrap()
    };
    for torn in 1..slot_units as usize {
        let mut torn_units = encoded.clone();
        torn_units[torn][IO_UNIT - 1] ^= 1;
        let bytes = prefix(&layout, 0, &torn_units);
        let mut slot = reader();
        drive(&mut slot, &bytes, |_| 0);
        let (damage, load) = damaged(slot.load());
        let lost = 41 * (torn - 1)..41 * torn;
        let kept: Vec<CaptureEntry> = entries
            .iter()
            .enumerate()
            .filter(|(at, _)| !lost.contains(at))
            .map(|(_, entry)| entry.clone())
            .collect();
        assert_eq!(damage.failed, [torn as u32], "unit {torn} torn");
        assert_eq!(damage.alarm(), LoadRefusal::StaleWrite, "unit {torn} torn");
        assert_eq!(load.events().count(), 0, "no intact entry is evicted");
        assert_eq!(
            load,
            GuardedLoad::Warm(kept),
            "unit {torn} torn: every entry of the intact units loads"
        );
    }
    let bytes = prefix(&layout, 0, &encoded);
    let mut slot = reader();
    let first = slot.next_read().unwrap();
    slot.fail_read(first);
    while let Some(range) = slot.next_read() {
        let start = range.start() as usize;
        slot.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    let (unread, _) = damaged(slot.load());
    assert_eq!(unread.alarm(), LoadRefusal::Unreadable);
    assert_eq!(unread.unread, (0..slot_units).collect::<Vec<_>>());
}

/// A two-window slot of 41 * 70 single-extent entries under capture 6, its layout and its units.
fn two_windows() -> (
    Vec<CaptureEntry>,
    Layout,
    NamedCheckpoint,
    Vec<Box<[u8; UNIT_LEN]>>,
) {
    let entries = entries(41 * 70);
    let slot_units = units(rows(&entries)) as u32;
    let layout = layout(slot_units);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 6,
    };
    let encoded = encode(Crc32c::detect(), checkpoint, &entries, slot_units).unwrap();
    let ck = NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 6,
        units: slot_units,
    };
    (entries, layout, ck, encoded)
}

fn two_window_reader(layout: &Layout, ck: NamedCheckpoint, count: usize) -> SlotReader {
    SlotReader::new(
        Crc32c::detect(),
        layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (load_limits(count), &EngineBudget::unlimited()),
        routing(4),
    )
    .unwrap()
}

#[test]
fn a_reader_keeps_at_most_read_depth_reads_outstanding() {
    let entries = entries(41 * 64 * (READ_DEPTH + 4));
    let (layout, ck, bytes) = slot_image(&entries, false);
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let issued: Vec<DeviceRange> = std::iter::from_fn(|| reader.next_read()).collect();
    assert_eq!(issued.len(), READ_DEPTH);
    let start = issued[0].start() as usize;
    let job = reader.completed(
        issued[0],
        bytes[start..start + issued[0].byte_len() as usize].to_vec(),
    );
    drop(job);
    assert!(
        reader.next_read().is_some(),
        "a settled read admits one more"
    );
    assert_eq!(reader.next_read(), None);
}

#[test]
fn a_reader_stops_reads_and_jobs_after_a_helper_failure() {
    let entries = entries(41 * 64 * 4);
    let (layout, ck, bytes) = slot_image(&entries, false);
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let range = reader.next_read().unwrap();
    let start = range.start() as usize;
    let job = reader
        .completed(
            range,
            bytes[start..start + range.byte_len() as usize].to_vec(),
        )
        .job();
    reader.decode().landed(run(job.expect("a slot read")));
    let control = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    assert!(!control.done(), "control: a fresh reader is not done");
    reader.decode().fail();
    assert_eq!(reader.next_read(), None, "no read after the failure");
    assert!(
        reader.decode().work().is_none(),
        "no destination job after the failure"
    );
    assert!(reader.done());
    assert!(reader.finish().is_none(), "a helper failure yields no load");
}

#[test]
fn a_completion_the_reader_did_not_issue_panics_before_it_decodes() {
    let (entries, layout, ck, _) = two_windows();
    let mut both = two_window_reader(&layout, ck, entries.len());
    let (first, second) = (both.next_read().unwrap(), both.next_read().unwrap());
    let unit = IO_UNIT as u32;
    let foreign = [
        (second, "a read not yet issued"),
        (
            DeviceRange::new(first.start() + u64::from(unit), first.byte_len() - unit).unwrap(),
            "the tail of the issued read",
        ),
        (
            DeviceRange::new(first.start() - u64::from(unit), unit).unwrap(),
            "a unit below the slot",
        ),
        (
            DeviceRange::new(first.start(), unit).unwrap(),
            "a short read",
        ),
        (first, "a second completion of the issued read"),
    ];
    for (range, case) in foreign {
        let mut reader = two_window_reader(&layout, ck, entries.len());
        let issued = reader.next_read().unwrap();
        if range == first {
            let _ = reader.completed(issued, Vec::new());
        }
        let completed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = reader.completed(range, Vec::new());
        }));
        assert!(completed.is_err(), "{case}");
        if range != first {
            assert!(!reader.done(), "{case}: the issued read stays outstanding");
            let _ = reader.completed(issued, Vec::new());
        }
        assert_eq!(reader.next_read(), Some(second), "{case}");
    }
}

#[test]
fn a_failed_read_loses_only_its_units_and_a_failed_check_outranks_it() {
    let (entries, layout, ck, encoded) = two_windows();
    let bytes = prefix(&layout, 0, &encoded);
    let mut reader = two_window_reader(&layout, ck, entries.len());
    let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
    assert_eq!(reader.next_read(), None, "the slot spans two windows");
    let at = first.start() as usize;
    reader.complete(first, &bytes[at..at + first.byte_len() as usize]);
    reader.fail_read(second);
    let decoded = first.byte_len() / IO_UNIT as u32;
    let whole = (decoded as usize - 1) * 41;
    let (unread, load) = damaged(reader.load());
    assert_eq!(unread.alarm(), LoadRefusal::Unreadable);
    assert_eq!(unread.unread, (decoded..ck.units).collect::<Vec<_>>());
    assert_eq!(load, GuardedLoad::Warm(entries[..whole].to_vec()));

    let mut torn = encoded.clone();
    torn[5][IO_UNIT - 1] ^= 1;
    let bytes = prefix(&layout, 0, &torn);
    for failed_first in [false, true] {
        let mut reader = two_window_reader(&layout, ck, entries.len());
        let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
        let at = first.start() as usize;
        if failed_first {
            reader.fail_read(second);
        }
        reader.complete(first, &bytes[at..at + first.byte_len() as usize]);
        assert_eq!(
            reader.next_read(),
            Some(first),
            "failed first {failed_first}: the read that held the stale unit is issued once more"
        );
        reader.complete(first, &bytes[at..at + first.byte_len() as usize]);
        if !failed_first {
            reader.fail_read(second);
        }
        let decoded = first.byte_len() / IO_UNIT as u32;
        let (damage, load) = damaged(reader.load());
        assert_eq!(
            damage.alarm(),
            LoadRefusal::StaleWrite,
            "a stale unit raises the stale-write alarm whether the failed read completes first or last"
        );
        assert_eq!(damage.failed, [5], "failed first {failed_first}");
        assert_eq!(
            damage.unread,
            (decoded..ck.units).collect::<Vec<_>>(),
            "failed first {failed_first}: the unread window may load on a later read"
        );
        let read = &entries[..(decoded as usize - 1) * 41];
        assert_eq!(
            load,
            GuardedLoad::Warm(outside(read, 5)),
            "failed first {failed_first}: the read window's intact entries load"
        );
    }
}

/// An entry whose rows straddle a failed read has a row on an unread unit, so it is lost with that read, as
/// unreadable damage; the whole entries after it load.
#[test]
fn an_entry_straddling_a_failed_read_is_lost_as_unreadable() {
    let mut entries = entries(41 * 70);
    // The data units of slot 0 that the first read window holds past the slot's unit 0.
    let first_window =
        (super::READ_LEN / IO_UNIT as u64 - crate::failover::records::FIRST_SLOT_UNIT - 1) as usize;
    let straddling = 41 * first_window - 1;
    let at = straddling;
    entries[at].extents = vec![
        ExtentLocator::new(8 * at as u64, 1).unwrap().bits(),
        ExtentLocator::new(8 * at as u64 + 1, 1).unwrap().bits(),
    ];
    let slot_units = units(rows(&entries)) as u32;
    let layout = layout(slot_units);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 6,
    };
    let encoded = encode(Crc32c::detect(), checkpoint, &entries, slot_units).unwrap();
    let ck = NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 6,
        units: slot_units,
    };
    let bytes = prefix(&layout, 0, &encoded);
    let mut reader = two_window_reader(&layout, ck, entries.len());
    let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
    reader.fail_read(first);
    let at = second.start() as usize;
    reader.complete(second, &bytes[at..at + second.byte_len() as usize]);
    let (unread, load) = damaged(reader.load());
    assert_eq!(
        unread.alarm(),
        LoadRefusal::Unreadable,
        "the continuation row after the unread window is the read failure's, not a stale write's"
    );
    assert_eq!(
        load,
        GuardedLoad::Warm(entries[straddling + 1..].to_vec()),
        "the straddling entry is lost and every whole entry of the read window loads"
    );
}

#[test]
fn a_short_completion_counts_its_missing_units_as_unread() {
    let (entries, layout, ck, encoded) = two_windows();
    let bytes = prefix(&layout, 0, &encoded);
    for kept in [0, IO_UNIT, IO_UNIT + 512] {
        let mut reader = two_window_reader(&layout, ck, entries.len());
        let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
        let at = first.start() as usize;
        reader.complete(first, &bytes[at..at + first.byte_len() as usize]);
        let at = second.start() as usize;
        reader.complete(second, &bytes[at..at + kept]);
        let slot = reader.load();
        assert!(!slot.installable(), "{kept}");
        let (short, load) = damaged(slot);
        assert_eq!(
            short.alarm(),
            LoadRefusal::Unreadable,
            "a completion holding {kept} of the read's bytes"
        );
        let held = (second.start() / IO_UNIT as u64 - crate::failover::records::FIRST_SLOT_UNIT)
            as u32
            + (kept / IO_UNIT) as u32;
        assert_eq!(short.unread, (held..ck.units).collect::<Vec<_>>(), "{kept}");
        assert_eq!(
            load,
            GuardedLoad::Warm(
                entries[..(held as usize - 1) * crate::failover::records::UNIT_ENTRIES as usize]
                    .to_vec()
            ),
            "{kept}: the whole entries of the units before the first unread unit load"
        );
    }
}

#[test]
fn a_later_tenure_reads_the_checkpoint_and_another_generation_does_not() {
    let (entries, layout, ck, encoded) = two_windows();
    let bytes = prefix(&layout, 0, &encoded);
    let read_as = |reader: u64| {
        let mut slot = SlotReader::new(
            Crc32c::detect(),
            &layout,
            shard(),
            (ck, 0, &[]),
            reader,
            (load_limits(entries.len()), &EngineBudget::unlimited()),
            routing(4),
        )
        .unwrap();
        drive(&mut slot, &bytes, |_| 0);
        slot.load()
    };
    assert_eq!(
        whole(read_as((3 << 32) | 4)),
        GuardedLoad::Warm(entries.clone()),
        "a later tenure of the writer's generation"
    );
    let (foreign, load) = damaged(read_as((4 << 32) | 2));
    assert_eq!(
        (foreign.alarm(), foreign.failed.len(), load),
        (
            LoadRefusal::StaleWrite,
            ck.units as usize,
            GuardedLoad::Warm(Vec::new())
        ),
        "control: a reader of another generation refuses the writer's session"
    );
}

#[test]
fn the_reader_refuses_a_slot_outside_the_layout_or_past_the_budget() {
    let (entries, layout, ck, _) = two_windows();
    let reader = |layout: &Layout, ck: NamedCheckpoint, budget: &EngineBudget| {
        SlotReader::new(
            Crc32c::detect(),
            layout,
            shard(),
            (ck, 0, &[]),
            SESSION,
            (load_limits(entries.len()), budget),
            routing(4),
        )
        .map(|_| ())
    };
    let unlimited = EngineBudget::unlimited();
    let last = NamedCheckpoint {
        slot: layout.slots - 1,
        ..ck
    };
    assert_eq!(
        reader(&layout, last, &unlimited),
        Ok(()),
        "the last slot at its full units"
    );
    for (named, case) in [
        (
            NamedCheckpoint {
                slot: layout.slots,
                ..ck
            },
            "a slot past the layout",
        ),
        (NamedCheckpoint { units: 0, ..ck }, "zero units"),
        (
            NamedCheckpoint {
                units: layout.slot_units + 1,
                ..ck
            },
            "more units than the slot",
        ),
    ] {
        assert_eq!(
            reader(&layout, named, &unlimited),
            Err(ReaderRefusal::Slot),
            "{case}"
        );
    }
    let below = Layout {
        units: layout.units - 1,
        ..layout
    };
    assert_eq!(
        reader(&below, ck, &unlimited),
        Err(ReaderRefusal::Slot),
        "a layout below its floor"
    );
    for (windows, built) in [(0, false), (1, true), (32, true), (33, false)] {
        let counted = SlotReader::with_read_len(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &layout,
            shard(),
            (ck, 0, &[]),
            SESSION,
            (load_limits(entries.len()), &unlimited),
            routing(4),
            (READ_LEN, windows),
        );
        assert_eq!(
            counted.map(|_| ()).err(),
            (!built).then_some(ReaderRefusal::Slot),
            "a reader of {windows} windows"
        );
    }
    // A suffix LSN count past `u64` is refused, and so is a layout whose bytes overflow `u64`, before the budget.
    // The layout's bytes fit `u64`, so only the suffix LSN count of 2^14 region-long suffixes overflows.
    let vast = Layout {
        units: 1 << 51,
        ..layout
    };
    let long = |start| Suffix {
        session: SESSION,
        start,
        certified: u64::MAX,
        end: u64::MAX,
    };
    let overflowing: Vec<_> = (0..1 << 14).map(long).collect();
    let suffix_reader = |layout: &Layout, ancestry: &[Suffix], budget: &EngineBudget| {
        SlotReader::new(
            Crc32c::detect(),
            layout,
            shard(),
            (ck, 0, ancestry),
            SESSION,
            (load_limits(entries.len()), budget),
            routing(4),
        )
        .map(|_| ())
    };
    assert_eq!(
        suffix_reader(&vast, &overflowing, &unlimited),
        Err(ReaderRefusal::Slot),
        "a suffix LSN count past u64"
    );
    let wide = Layout {
        units: 1 << 52,
        ..layout
    };
    assert_eq!(
        suffix_reader(&wide, &[], &EngineBudget::new(0)),
        Err(ReaderRefusal::Slot),
        "a layout whose bytes pass u64, before the budget"
    );
    let bytes = SlotDecode::bytes(
        (ck.units, layout.slot_units),
        &load_limits(entries.len()),
        4,
        (WINDOWS, READ_LEN as usize),
    )
    .unwrap();
    let limits = load_limits(entries.len());
    let past = SlotDecode::bytes(
        (ck.units, layout.slot_units),
        &limits,
        4,
        (usize::MAX, usize::MAX),
    );
    assert_eq!(past, None, "an estimate past u128 is refused");
    assert_eq!(reader(&layout, ck, &EngineBudget::new(bytes)), Ok(()));
    assert_eq!(
        reader(&layout, ck, &EngineBudget::new(bytes - 1)),
        Err(ReaderRefusal::Memory),
        "a budget one byte short of the decode"
    );
    let narrow = NamedCheckpoint { units: 2, ..ck };
    assert!(layout.slot_units >= 2 * narrow.units, "{layout:?}");
    let estimate = |slot_units| {
        let windows = (WINDOWS, READ_LEN as usize);
        SlotDecode::bytes((narrow.units, slot_units), &limits, 4, windows).unwrap()
    };
    let wide = estimate(layout.slot_units);
    assert_eq!(
        wide,
        estimate(narrow.units),
        "a narrow checkpoint is charged the rows it names, whatever rows its slot holds"
    );
    assert_eq!(
        crate::storage::recovery::checkpoint::rows_bound(narrow.units, layout.slot_units),
        u128::from(narrow.units - 1) * 41,
        "the base's 41 rows a named data unit"
    );
    assert_eq!(reader(&layout, narrow, &EngineBudget::new(wide)), Ok(()));
    assert_eq!(
        reader(&layout, narrow, &EngineBudget::new(wide - 1)),
        Err(ReaderRefusal::Memory),
        "a narrow checkpoint is charged the rows it names"
    );
    let refused = SlotReader::new(
        Crc32c::detect(),
        &layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (load_limits(entries.len()), &unlimited),
        routing(0),
    );
    assert_eq!(
        refused.map(|_| ()),
        Err(ReaderRefusal::Slot),
        "zero destinations"
    );
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: ck.capture,
    };
    let limits = load_limits(entries.len());
    let decode = SlotDecode::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        checkpoint,
        ck.units,
        SESSION,
        limits,
        routing(0),
        (
            crate::storage::recovery::checkpoint_tests::no_suffix(),
            0,
            &[],
        ),
    );
    assert!(decode.is_none(), "a decode needs a destination");
}

#[test]
fn publish_and_confirm_refuse_another_tenure_or_checkpoint_before_any_request() {
    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(Some(named(0, 1)));
    let current = read(&mut host);
    let before = stored(&store);
    let deposed = Target {
        attempts: own().attempts + 1,
        ..own()
    };
    let mut stage = staged(&mut possible, named(1, 2));
    let other = (1..)
        .filter_map(crate::net::ownership::Shard::new)
        .find(|other| *other != shard())
        .unwrap();
    let foreign = |set: &mut PossiblyNamed, shard, session| {
        let mut stage = StagedCheckpoint::reserved_at(
            set,
            Checkpoint {
                shard,
                session,
                capture: 2,
            },
            1,
            vec![Box::new([0; UNIT_LEN])],
        );
        stage.wrote(0);
        stage.read_back((1, 0), &[0; UNIT_LEN]);
        stage
    };
    for (target, known, epoch, expected) in [
        (deposed, None, CaptureEpoch::default(), WriteRefused::Tenure),
        (
            own(),
            Some(named(2, 1)),
            CaptureEpoch::default(),
            WriteRefused::Known,
        ),
        (own(), None, CaptureEpoch(1), WriteRefused::Replaced),
    ] {
        let case = format!("{expected:?}");
        let units = stage.units().to_vec();
        let refused = publish(
            &mut host,
            &mut possible,
            &current,
            (target, known),
            (&cut(2), epoch),
            &mut stage,
        );
        assert_eq!(refused.map(|_| ()), Err(expected), "{case}");
        assert_eq!(stage.units(), units, "{case}: the stage keeps its bytes");
        assert!(
            possible.admits(&stage),
            "{case}: the stage keeps its reservation"
        );
        assert_eq!(
            possible.free_slot(),
            None,
            "{case}: the reserved slot stays unavailable"
        );
    }
    for (stage_shard, session, case) in [
        (other, SESSION, "a stage of another shard"),
        (shard(), SESSION + 2, "a stage of a later session"),
        (shard(), SESSION - 2, "a stage of an earlier session"),
        (
            shard(),
            SESSION + (1 << 32),
            "a stage of another generation",
        ),
    ] {
        let mut other_set = set(Some(named(0, 1)));
        let mut stage = foreign(&mut other_set, stage_shard, session);
        assert_eq!(
            publish(
                &mut host,
                &mut other_set,
                &current,
                (own(), None),
                (
                    &cut_under((stage_shard, session), 2),
                    CaptureEpoch::default()
                ),
                &mut stage
            )
            .map(|_| ()),
            Err(WriteRefused::Tenure),
            "{case} publishes nothing over this tenure's record"
        );
        assert!(other_set.admits(&stage), "{case}");
    }
    assert_eq!(
        confirm(&mut host, &mut possible, &current, deposed).map(|_| ()),
        Err(WriteRefused::Tenure)
    );
    assert_eq!(stored(&store), before, "no refused write reached the store");
    assert_eq!(
        possible.slots(),
        vec![0],
        "no refused write entered the set"
    );
    stage.abandon(&mut possible);
    assert_eq!(
        possible.quarantined(),
        [1],
        "the written slot of the abandoned stage"
    );
}

/// Publish and Confirm write only a record of the set's tenure: another shard's record under the same
/// `(generation, owner, E)` and a record with no activated `E` refuse before any request, and a tenure of another
/// generation and `E` publishes under the session `g·2^32 + 2E` that record derives.
#[test]
fn publish_and_confirm_refuse_a_record_outside_the_sets_tenure() {
    let other = (1..)
        .filter_map(crate::net::ownership::Shard::new)
        .find(|other| *other != shard())
        .unwrap();
    let store = seeded();
    let mut host = client(&store);
    let seeded_record = *read(&mut host).value();
    host.create_shard(ShardRecord {
        shard: other,
        ..seeded_record
    })
    .unwrap();
    let foreign = host.read::<ShardRecord>(Key::Shard(other)).unwrap();
    let mut possible = set(None);
    let mut stage = staged(&mut possible, named(1, 2));
    assert_eq!(
        confirm(&mut host, &mut possible, &foreign, own()).map(|_| ()),
        Err(WriteRefused::Tenure),
        "a Confirm of another shard's record"
    );
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &foreign,
            (own(), None),
            (&cut(2), CaptureEpoch::default()),
            &mut stage
        )
        .map(|_| ()),
        Err(WriteRefused::Tenure),
        "a Publish over another shard's record"
    );
    assert!(possible.admits(&stage));
    assert_eq!(
        host.read::<ShardRecord>(Key::Shard(other)).unwrap().value(),
        foreign.value()
    );
    for (generation, attempts, refused) in [(3, 0, true), (4, 2, false)] {
        let store = Shared::new();
        let mut host = client(&store);
        host.create_shard(ShardRecord {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts,
            ..record()
        })
        .unwrap();
        let session = crate::net::ownership::session_of(generation as u32, 2 * attempts);
        let tenure = Target {
            generation: ShardGeneration::new(generation).unwrap(),
            attempts,
            ..own()
        };
        let mut possible = PossiblyNamed::new((shard(), session), layout(4), None);
        let mut stage = StagedCheckpoint::reserved_at(
            &mut possible,
            Checkpoint {
                shard: shard(),
                session,
                capture: 1,
            },
            0,
            vec![Box::new([0; UNIT_LEN])],
        );
        stage.wrote(0);
        stage.read_back((0, 0), &[0; UNIT_LEN]);
        let current = read(&mut host);
        let published = publish(
            &mut host,
            &mut possible,
            &current,
            (tenure, None),
            (&cut_under((shard(), session), 1), CaptureEpoch::default()),
            &mut stage,
        );
        if refused {
            assert_eq!(
                published.map(|_| ()),
                Err(WriteRefused::Tenure),
                "E = 0 has no activated session"
            );
            assert_eq!(stored(&store).1.checkpoint, None);
        } else {
            published.unwrap();
            assert_eq!(stored(&store).1.checkpoint, Some(stage.named()));
        }
    }
}

#[test]
fn a_write_whose_log_fails_after_its_commit_keeps_its_slot_and_withdraws_the_client() {
    for confirming in [false, true] {
        let store = seeded();
        let log = MemLog::default();
        let mut host = Client::open(store.clone(), log.clone()).unwrap();
        let mut possible = set(None);
        if confirming {
            let first = read(&mut host);
            publish_named(&mut host, &mut possible, &first, own(), None, named(1, 1)).unwrap();
        }
        let current = read(&mut host);
        log.fail.set(true);
        let written = if confirming {
            confirm(&mut host, &mut possible, &current, own())
        } else {
            publish_named(&mut host, &mut possible, &current, own(), None, named(1, 1))
        };
        assert_eq!(
            written.map(|_| ()),
            Err(WriteRefused::Store(StoreError::Log))
        );
        assert!(stored(&store).0 > current.version(), "the write committed");
        let expected = vec![1];
        assert_eq!(
            possible.slots(),
            expected,
            "a write that may have committed keeps its slot"
        );
        log.fail.set(false);
        assert_eq!(
            publish_named(
                &mut host,
                &mut possible,
                &current,
                own(),
                current.value().checkpoint,
                named(2, 1)
            )
            .map(|_| ()),
            Err(WriteRefused::Store(StoreError::Withdrawn)),
            "the client withdrew"
        );
        assert_eq!(
            possible.slots(),
            expected,
            "a write refused before any request leaves the set as it was"
        );
    }
}

#[test]
fn a_publish_the_store_refuses_keeps_its_slot() {
    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(None);
    let stale = read(&mut host);
    publish_named(&mut host, &mut possible, &stale, own(), None, named(0, 1)).unwrap();
    assert_eq!(
        publish_named(&mut host, &mut possible, &stale, own(), None, named(1, 2)).map(|_| ()),
        Err(WriteRefused::Store(StoreError::Refused(Refusal::Condition))),
        "a Publish on a stale version fails on the record version"
    );
    assert_eq!(
        possible.slots(),
        vec![0, 1],
        "a refusal after a request keeps the write's slot"
    );
}

#[test]
fn the_test_constructor_refuses_a_later_unit_of_another_encoding_and_leaves_the_set_unreserved() {
    use crate::storage::device::BlockWrite;
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 2,
    };
    let members = entries(60);
    let encoded = |write| {
        let counted = Counted::of(&members);
        let crc = (Crc32c::detect(), write);
        encode_counted(crc, checkpoint, (&members[..], counted), 4, &mut Vec::new())
            .expect("the entries encode")
    };
    let sealed = encoded(BlockWrite::Sealed);
    let atomic = encoded(BlockWrite::Atomic);
    let unkeyed: Units = vec![Box::new([0x5A; UNIT_LEN]); 3];
    assert_eq!(
        (sealed.len(), atomic.len()),
        (3, 3),
        "unit 0 and two data units"
    );
    for (units, write) in [
        (&sealed, BlockWrite::Sealed),
        (&atomic, BlockWrite::Atomic),
        (&unkeyed, BlockWrite::Atomic),
    ] {
        let mut possible = set(None);
        let stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, 1, units.clone());
        assert_eq!(stage.block_write(), write, "units of one encoding");
        assert!(possible.admits(&stage), "the stage holds the reservation");
    }
    for (first, later, case) in [
        (&sealed, &atomic, "an atomic unit behind a sealed unit 0"),
        (&atomic, &sealed, "a sealed unit behind an atomic unit 0"),
        (&sealed, &unkeyed, "an unkeyed unit behind a sealed unit 0"),
        (&unkeyed, &sealed, "a sealed unit behind an unkeyed unit 0"),
    ] {
        for at in 1..first.len() {
            let mut units = first.clone();
            units[at] = later[at].clone();
            let mut possible = set(None);
            let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                StagedCheckpoint::reserved_at(&mut possible, checkpoint, 1, units).block_write()
            }));
            assert_eq!(
                built.ok(),
                None,
                "{case}, at unit {at}: the constructor built a stage of this verdict"
            );
            assert_eq!(possible.reserved, None, "{case}, at unit {at}");
        }
    }
}

/// Unit 0 holds only counts, so a torn unit 0 loses no entry: every entry of the data units loads.
#[test]
fn a_torn_unit_zero_loses_no_entry_and_raises_the_stale_write_alarm() {
    let (entries, layout, ck, encoded) = two_windows();
    let mut torn = encoded.clone();
    torn[0][IO_UNIT - 1] ^= 1;
    let bytes = prefix(&layout, 0, &torn);
    let mut reader = two_window_reader(&layout, ck, entries.len());
    drive(&mut reader, &bytes, |_| 0);
    let (damage, load) = damaged(reader.load());
    assert_eq!(
        (damage.alarm(), damage.failed, load),
        (LoadRefusal::StaleWrite, vec![0], GuardedLoad::Warm(entries))
    );
}

#[test]
fn a_write_refused_before_any_request_leaves_the_set() {
    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(None);
    let first = read(&mut host);
    let published =
        publish_named(&mut host, &mut possible, &first, own(), None, named(0, 5)).unwrap();
    let regressed = publish_named(
        &mut host,
        &mut possible,
        &published,
        own(),
        Some(named(0, 5)),
        named(1, 3),
    );
    assert!(
        matches!(
            regressed,
            Err(WriteRefused::Store(StoreError::Successor(_)))
        ),
        "{regressed:?}"
    );
    assert_eq!(
        possible.slots(),
        vec![0],
        "a Publish the client refused before sending keeps no slot"
    );
    store.schedule(Arm::Timeout { commit: false });
    let unknown = publish_named(
        &mut host,
        &mut possible,
        &published,
        own(),
        Some(named(0, 5)),
        named(2, 6),
    );
    assert_eq!(
        unknown.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown))
    );
    assert_eq!(
        possible.slots(),
        vec![0, 2],
        "an unknown Publish keeps its slot"
    );
}

/// A Publish over a read taken before the store's namespace changed refuses before any request: the client returns
/// `Namespace`, the set keeps only the named slot, and the scheduled arm is left for the next request.
#[test]
fn a_publish_refused_for_another_namespace_leaves_the_set() {
    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(None);
    let first = read(&mut host);
    let published =
        publish_named(&mut host, &mut possible, &first, own(), None, named(0, 5)).unwrap();
    store.0.borrow_mut().namespace = crate::failover::records::Namespace::new([0x22; 16]).unwrap();
    store.schedule(Arm::Unavailable);
    let refused = publish_named(
        &mut host,
        &mut possible,
        &published,
        own(),
        Some(named(0, 5)),
        named(1, 6),
    );
    assert_eq!(
        refused.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Namespace))
    );
    assert_eq!(
        possible.slots(),
        vec![0],
        "a Publish the client refused before sending keeps no slot"
    );
    assert_eq!(
        store.clone().read(&Key::Shard(shard())),
        Err(crate::storage::store::Unavailable),
        "a request consumed the scheduled arm"
    );
}

/// Set arithmetic over stages reserved directly on one slot: a later Publish of that slot that the client refuses
/// before sending keeps the slot an earlier sent Publish may name. An exact retry of one stage is
/// `an_exact_publish_retry_after_an_unknown_outcome_settles_on_the_stage`.
#[test]
fn a_retry_refused_before_sending_keeps_the_slot_an_earlier_sent_write_may_name() {
    let store = seeded();
    let mut host = client(&store);
    let mut possible = set(None);
    let first = read(&mut host);
    let published =
        publish_named(&mut host, &mut possible, &first, own(), None, named(0, 5)).unwrap();
    store.schedule(Arm::Timeout { commit: false });
    let known = Some(named(0, 5));
    let unknown = publish_named(
        &mut host,
        &mut possible,
        &published,
        own(),
        known,
        named(1, 6),
    );
    assert_eq!(
        unknown.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown))
    );
    let regressed = publish_named(
        &mut host,
        &mut possible,
        &published,
        own(),
        known,
        named(1, 3),
    );
    assert!(
        matches!(
            regressed,
            Err(WriteRefused::Store(StoreError::Successor(_)))
        ),
        "{regressed:?}"
    );
    assert_eq!(
        possible.slots(),
        vec![0, 1],
        "the earlier sent Publish still holds its slot"
    );
    store.schedule(Arm::Timeout { commit: false });
    let _ = publish_named(
        &mut host,
        &mut possible,
        &published,
        own(),
        known,
        named(1, 7),
    );
    assert_eq!(possible.slots(), vec![0, 1]);
}

/// A stage of capture `capture`'s 50 entries, landed into `bytes` and read back.
fn landed(
    possible: &mut PossiblyNamed,
    layout: &Layout,
    bytes: &mut [u8],
    capture: u32,
) -> (StagedCheckpoint, Vec<CaptureEntry>) {
    let entries: Vec<CaptureEntry> = (0..50)
        .map(|at| entry(at, capture, 8 * at as u64))
        .collect();
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    land(layout, &mut stage, bytes);
    (stage, entries)
}

/// The terms a step leaves admit the stage of the reservation they were taken over, and no stage of an earlier capture
/// in the same slot.
#[test]
fn the_terms_a_step_leaves_admit_the_reserved_capture_alone() {
    let layout = layout(2);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(named(0, 1)));
    let staged = |possible: &mut PossiblyNamed, capture| {
        let checkpoint = Checkpoint {
            shard: shard(),
            session: SESSION,
            capture,
        };
        StagedCheckpoint::reserved_at(possible, checkpoint, 1, vec![Box::new([0; UNIT_LEN])])
    };
    let earlier = staged(&mut possible, 2);
    let before = UnitTerms::from(&possible);
    let later = staged(&mut possible, 3);
    let terms = UnitTerms::from(&possible);
    assert_eq!(
        (before.admits(&earlier), before.admits(&later)),
        (true, false)
    );
    assert_eq!(
        (terms.admits(&earlier), terms.admits(&later)),
        (false, true)
    );
    assert_eq!(terms.layout(), &layout);
}

/// The owner thread copies up to 262,144 bytes under the capture mutex while a step runs beside it. A step whose
/// sample took one try would lose each of these; the bound of half leaves room for a holder that the host's
/// scheduler keeps off its CPU for longer than the step waits.
#[test]
fn a_step_loses_no_sample_behind_a_holder_of_the_capture_mutex_for_a_copy_s_time() {
    const STEPS: u64 = 20;
    const COPY: std::time::Duration = std::time::Duration::from_micros(100);
    let attached = attached_as(BlockWrite::Atomic, Some((shard(), SESSION)));
    let store = opened_record(shard(), 1);
    let mut host = client(&store);
    let loaded = *suffix_set(1).layout();
    let mut lost = LostTries::default();
    for _ in 0..STEPS {
        let current = read(&mut host);
        let mut possible = PossiblyNamed::new((shard(), SESSION), loaded, Some(prior()));
        let (held, holding) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let hold = || {
                attached.with_suffix(|_| {
                    held.send(()).unwrap();
                    std::thread::sleep(COPY);
                })
            };
            scope.spawn(hold);
            holding.recv().unwrap();
            let tenure = (current, own());
            let bounds = SuffixBounds {
                step: 6,
                margin: 5,
                ..open_bounds()
            };
            let (stepped, _) = super::suffix_step(
                &mut host,
                &mut possible,
                tenure,
                &attached,
                bounds,
                &mut lost,
            );
            assert!(stepped.is_ok(), "{stepped:?}");
        });
    }
    assert!(lost.sample <= STEPS / 2, "{lost:?} of {STEPS} steps");
}

/// A Publish whose reply is unknown is superseded by a later Publish that commits and is acknowledged: the earlier
/// slot leaves the set for quarantine, the next placement skips it, and the delayed Publish fails on the version.
#[test]
fn a_superseded_publish_quarantines_its_slot() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut first, _) = landed(&mut possible, &layout, &mut bytes, 1);
    let current = read(&mut host);
    store.schedule(Arm::Hold);
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(first.named().capture), CaptureEpoch::default()),
            &mut first
        )
        .map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown))
    );
    let (mut second, _) = landed(&mut possible, &layout, &mut bytes, 2);
    assert_ne!(second.slot(), first.slot());
    let current = read(&mut host);
    publish(
        &mut host,
        &mut possible,
        &current,
        (own(), None),
        (&cut(second.named().capture), CaptureEpoch::default()),
        &mut second,
    )
    .unwrap();
    assert_eq!(possible.slots(), vec![second.slot()]);
    assert_eq!(
        possible.quarantined(),
        [first.slot()],
        "the superseded Publish's slot is quarantined, not freed"
    );
    assert_eq!(
        crate::storage::volume::place(&layout, &possible.slots(), 50),
        Ok(first.slot()),
        "control: placement over the set alone would reuse the superseded slot"
    );
    let third = possible.free_slot().expect("one slot stays free");
    assert!(third != first.slot() && third != second.slot());
    assert_eq!(
        store.release(),
        vec![Outcome::NotCommitted(Refusal::Condition)],
        "the delayed Publish fails on the record version"
    );
    assert_eq!(stored(&store).1.checkpoint, Some(second.named()));
    let current = read(&mut host);
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), Some(second.named())),
            (&cut(first.named().capture), CaptureEpoch::default()),
            &mut first
        )
        .map(|_| ()),
        Err(WriteRefused::Superseded),
        "a retry of a stage whose slot left the set refuses before any request"
    );
}

/// A tenure that starts with a named checkpoint in a three-slot layout settles three captures, the first freeing the
/// start's slot for the second, and then every slot is named or quarantined: a capture start refuses `NoFreeCheckpointSlot` before its pass begins, the reservation
/// refuses, and neither the record nor any slot changes.
#[test]
fn a_capture_with_no_free_slot_refuses_before_any_unit() {
    use crate::storage::recovery::{CaptureError, SideCap};
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut earlier = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut named, _) = landed(&mut earlier, &layout, &mut bytes, 1);
    let current = read(&mut host);
    publish(
        &mut host,
        &mut earlier,
        &current,
        (own(), None),
        (&cut(named.named().capture), CaptureEpoch::default()),
        &mut named,
    )
    .unwrap();
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, stored(&store).1.checkpoint);
    for capture in [2, 3, 4] {
        let (mut stage, _) = landed(&mut possible, &layout, &mut bytes, capture);
        let current = read(&mut host);
        let known = current.value().checkpoint;
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), known),
            (&cut(stage.named().capture), CaptureEpoch::default()),
            &mut stage,
        )
        .unwrap();
    }
    assert_eq!(possible.free_slot(), None);
    let before = (stored(&store), bytes.clone());
    let set_before = (
        possible.highest,
        possible.reserved,
        possible.quarantined().to_vec(),
        possible.slots(),
    );
    let mut capture = crate::storage::recovery::Capture::default();
    let cap = SideCap {
        entries: 4,
        words: 4,
    };
    assert_eq!(
        capture.start(
            (1, CaptureEpoch::default()),
            8,
            2,
            8,
            possible.free_slot().is_some(),
            cap
        ),
        Err(CaptureError::NoFreeCheckpointSlot)
    );
    assert_eq!(capture.check_counter(0), Err(CaptureError::Idle));
    let entries: Vec<CaptureEntry> = (0..50).map(|at| entry(at, 5, 8 * at as u64)).collect();
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 5,
    };
    assert_eq!(
        StagedCheckpoint::new(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &mut possible,
            (checkpoint, &entries),
            &EngineBudget::unlimited()
        )
        .map(|_| ()),
        Err(StageRefusal::Reserve(ReserveRefusal::Placement(
            crate::storage::volume::PlacementRefusal::NoFreeSlot
        )))
    );
    assert_eq!(
        (stored(&store), bytes),
        before,
        "the refusal changes neither the record nor the slots"
    );
    assert_eq!(
        (
            possible.highest,
            possible.reserved,
            possible.quarantined().to_vec(),
            possible.slots(),
        ),
        set_before,
        "the refusal reserves nothing and burns no capture number"
    );
}

/// Each `(session, capture)` is reserved at most once and only above the named one, so a unit identity has one
/// encoding; a refusal reserves nothing.
#[test]
fn a_reservation_at_or_below_the_highest_capture_refuses() {
    let checkpoint = |session, capture| Checkpoint {
        shard: shard(),
        session,
        capture,
    };
    let mut possible = set(Some(named(0, 5)));
    for (ck, expected, case) in [
        (
            checkpoint(SESSION, 5),
            ReserveRefusal::Capture,
            "the named capture",
        ),
        (
            checkpoint(SESSION, 4),
            ReserveRefusal::Capture,
            "a capture below it",
        ),
        (
            checkpoint(SESSION - 2, 9),
            ReserveRefusal::Tenure,
            "an earlier session",
        ),
        (
            checkpoint(SESSION + 2, 9),
            ReserveRefusal::Tenure,
            "a later session",
        ),
    ] {
        assert_eq!(possible.reserve(ck, 1), Err(expected), "{case}");
        assert_eq!(possible.free_slot(), Some(1), "{case}: nothing reserved");
    }
    assert_eq!(possible.reserve(checkpoint(SESSION, 6), 1), Ok(1));
    assert_eq!(
        possible.reserve(checkpoint(SESSION, 7), 1),
        Err(ReserveRefusal::Busy)
    );
    possible.reserved = None;
    assert_eq!(
        possible.reserve(checkpoint(SESSION, 6), 1),
        Err(ReserveRefusal::Capture),
        "a released reservation's capture is not reserved again"
    );
}

/// A Publish names a stage only once every unit read back equal: a stage with a unit that never read back, or that
/// read back other bytes, refuses before any request.
#[test]
fn a_publish_of_an_unverified_stage_refuses_before_any_request() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut stage, _) = landed(&mut possible, &layout, &mut bytes, 1);
    let before = stored(&store);
    let current = read(&mut host);
    stage.wrote(1);
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(stage.named().capture), CaptureEpoch::default()),
            &mut stage
        )
        .map(|_| ()),
        Err(WriteRefused::Unverified),
        "a rewritten unit awaits its read-back"
    );
    let unit = stage.units()[1].clone();
    stage.read_back((stage.slot(), 1), &unit);
    assert!(stage.verified(), "the staged bytes read back");
    stage.read_back((stage.slot(), 1), &[0x5A; UNIT_LEN]);
    assert!(
        !stage.verified(),
        "a later read-back of other bytes unverifies the unit"
    );
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(stage.named().capture), CaptureEpoch::default()),
            &mut stage
        )
        .map(|_| ()),
        Err(WriteRefused::Unverified),
        "a read-back of other bytes"
    );
    assert_eq!(stored(&store), before);
    assert_eq!(possible.slots(), Vec::<u32>::new());
    stage.read_back((stage.slot(), 1), &unit);
    publish(
        &mut host,
        &mut possible,
        &current,
        (own(), None),
        (&cut(stage.named().capture), CaptureEpoch::default()),
        &mut stage,
    )
    .unwrap();
    assert_eq!(stored(&store).1.checkpoint, Some(stage.named()));
}

/// The named slot and a slot an unknown Publish may name are both damaged, one by a flipped bit and the other by a
/// delayed landing of another capture's unit. Whether the unknown Publish committed or not, recovery reads only the
/// slot the store names, loses only the entries with a row on that slot's damaged unit, lists that unit as failed,
/// and the record keeps naming the damaged checkpoint.
#[test]
fn both_possibly_named_slots_damaged_lose_only_their_damaged_units() {
    let layout = layout(4);
    let crc = Crc32c::detect();
    let stale = encode(
        crc,
        Checkpoint {
            shard: shard(),
            session: SESSION - 2,
            capture: 9,
        },
        &entries(50),
        u32::MAX,
    )
    .unwrap();
    for commit in [false, true] {
        let store = seeded();
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
        let mut bytes = vec![0; layout.units as usize * IO_UNIT];
        let (mut first, first_entries) = landed(&mut possible, &layout, &mut bytes, 1);
        let current = read(&mut host);
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(first.named().capture), CaptureEpoch::default()),
            &mut first,
        )
        .unwrap();
        let (mut second, second_entries) = landed(&mut possible, &layout, &mut bytes, 2);
        let current = read(&mut host);
        store.schedule(Arm::Timeout { commit });
        let known = (own(), Some(first.named()));
        let _ = publish(
            &mut host,
            &mut possible,
            &current,
            known,
            (&cut(second.named().capture), CaptureEpoch::default()),
            &mut second,
        );
        assert_eq!(possible.slots(), vec![first.slot(), second.slot()]);
        let unit_at = |slot: u32, unit: usize| {
            (crate::failover::records::FIRST_SLOT_UNIT as usize
                + slot as usize * layout.slot_units as usize
                + unit)
                * IO_UNIT
        };
        bytes[unit_at(first.slot(), 2) + IO_UNIT - 1] ^= 1;
        let at = unit_at(second.slot(), 1);
        bytes[at..at + IO_UNIT].copy_from_slice(&stale[1][..]);
        drop(host);
        let mut host = client(&store);
        let current = read(&mut host);
        let confirmed = confirm(&mut host, &mut set(None), &current, own()).unwrap();
        let named = confirmed.value().checkpoint.expect("a checkpoint is named");
        let (expected, entries, torn) = if commit {
            (second.named(), &second_entries, 1)
        } else {
            (first.named(), &first_entries, 2)
        };
        assert_eq!(named, expected, "commit {commit}");
        let mut reader = SlotReader::new(
            crc,
            &layout,
            shard(),
            (named, 0, &[]),
            SESSION,
            (load_limits(50), &EngineBudget::unlimited()),
            routing(4),
        )
        .unwrap();
        drive(&mut reader, &bytes, |_| 0);
        let (damage, load) = damaged(reader.load());
        assert_eq!(damage.failed, [torn as u32], "commit {commit}");
        assert_eq!(damage.alarm(), LoadRefusal::StaleWrite, "commit {commit}");
        assert_eq!(
            load,
            GuardedLoad::Warm(outside(entries, torn)),
            "commit {commit}: every entry of the intact units loads"
        );
        assert_eq!(
            stored(&store).1.checkpoint,
            Some(named),
            "the record keeps naming the damaged checkpoint"
        );
    }
}

/// A named slot the device cannot read loses its entries for that read alone: the record keeps naming the
/// checkpoint, no successor may clear it, and a later read of the same slot loads every entry.
#[test]
fn an_unreadable_named_slot_keeps_the_record_and_a_later_read_loads_it() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut stage, entries) = landed(&mut possible, &layout, &mut bytes, 1);
    let current = read(&mut host);
    publish(
        &mut host,
        &mut possible,
        &current,
        (own(), None),
        (&cut(stage.named().capture), CaptureEpoch::default()),
        &mut stage,
    )
    .unwrap();
    let reader = || {
        SlotReader::new(
            Crc32c::detect(),
            &layout,
            shard(),
            (stage.named(), 0, &[]),
            SESSION,
            (load_limits(50), &EngineBudget::unlimited()),
            routing(4),
        )
        .unwrap()
    };
    let mut unread = reader();
    while let Some(range) = unread.next_read() {
        unread.fail_read(range);
    }
    let slot = unread.load();
    assert!(
        !slot.installable(),
        "a slot with unread units is reread before any entry is installed"
    );
    let (failed, load) = damaged(slot);
    assert_eq!(
        (failed.alarm(), failed.unread.len(), load),
        (
            LoadRefusal::Unreadable,
            stage.named().units as usize,
            GuardedLoad::Warm(Vec::new())
        )
    );
    let current = read(&mut host);
    let cleared = ShardRecord {
        checkpoint: None,
        ..*current.value()
    };
    assert!(
        matches!(
            host.replace(&current, cleared),
            Err(StoreError::Successor(_))
        ),
        "no record write clears the named checkpoint"
    );
    assert_eq!(stored(&store).1.checkpoint, Some(stage.named()));
    let mut again = reader();
    drive(&mut again, &bytes, |_| 0);
    let again = again.load();
    assert!(again.installable());
    assert_eq!(whole(again), GuardedLoad::Warm(entries));
}

/// Two entries on intact units overlap and a later unit is torn: the guard still judges the intact units' entries
/// and refuses them, so a damaged slot never loads an entry set the guard would refuse.
#[test]
fn a_damaged_slot_loads_its_intact_entries_only_through_the_guard() {
    let count = 41 * 3;
    let mut entries = entries(count);
    entries[1].extents = entries[0].extents.clone();
    let crc = Crc32c::detect();
    let slot_units = units(rows(&entries)) as u32;
    let layout = layout(slot_units);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 6,
    };
    let mut encoded = encode(crc, checkpoint, &entries, u32::MAX).unwrap();
    encoded[3][IO_UNIT - 1] ^= 1;
    let bytes = prefix(&layout, 0, &encoded);
    let ck = NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 6,
        units: slot_units,
    };
    let mut reader = SlotReader::new(
        crc,
        &layout,
        shard(),
        (ck, 0, &[]),
        SESSION,
        (load_limits(count), &EngineBudget::unlimited()),
        routing(4),
    )
    .unwrap();
    drive(&mut reader, &bytes, |_| 0);
    let (damage, load) = damaged(reader.load());
    assert_eq!(damage.failed, [3]);
    assert_eq!(
        load,
        GuardedLoad::Cold {
            entries: outside(&entries, 3),
            refusal: LoadRefusal::Overlap
        },
        "the overlap on the intact units is refused"
    );
}

/// A set that takes a slot again stops once a stage ends with a unit write whose result the stage never took.
#[test]
fn a_stage_that_ends_with_a_unit_write_out_leaves_each_slot_one_stage_and_one_that_took_its_result_does_not()
 {
    for out in [false, true] {
        let mut possible = set(None).drained(true);
        let slot = possible.free_slot().expect("a fresh set has a free slot");
        let checkpoint = Checkpoint {
            shard: shard(),
            session: SESSION,
            capture: 1,
        };
        let units = vec![Box::new([0; UNIT_LEN])];
        let mut stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, slot, units);
        stage.wrote(0);
        if !out {
            stage.returned();
        }
        stage.abandon(&mut possible);
        assert_eq!(possible.quarantined(), [slot], "{out}");
        assert_eq!(possible.reuses(), !out, "{out}");
        assert_eq!(
            possible.free_slot() == Some(slot),
            !out,
            "{out}: the slot the ended stage wrote is free again only where no write of it is out"
        );
        assert!(
            possible.free_slot().is_some(),
            "{out}: another slot is free"
        );
    }
}

#[test]
fn a_checkpoint_slot_gets_no_second_use_behind_one_bad_end_though_each_write_of_it_returned() {
    let mut possible = set(None).drained(true);
    let slot = possible.free_slot().expect("a fresh set has a free slot");
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 1,
    };
    let units = vec![Box::new([0; UNIT_LEN])];
    let mut stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, slot, units);
    stage.wrote(0);
    stage.returned();
    stage.abandon(&mut possible);
    assert_eq!(
        (possible.quarantined(), possible.free_slot()),
        (&[slot][..], Some(slot)),
        "premise: the slot's one write returned, and the set takes the slot again"
    );
    possible.stray();
    assert!(!possible.reuses());
    let left = possible.free_slot();
    assert!(
        left.is_some() && left != Some(slot),
        "behind the stray the set takes a slot it never wrote and leaves the written one: {left:?}"
    );
    assert_eq!(
        possible.unresolved(),
        (1, u64::from(possible.layout().slots))
    );
}

#[test]
fn a_step_behind_a_stage_that_ended_with_a_unit_write_out_ends_the_log_s_ring_at_its_first_region()
{
    use crate::storage::LSN_LIMIT;
    let loaded = *suffix_set(1).layout();
    let bounds = SuffixBounds {
        step: 6,
        margin: 5,
        ..open_bounds()
    };
    assert_eq!(delta_blocks(&loaded), 16, "premise: the region's blocks");
    for out in [false, true] {
        let attached = attached_as(BlockWrite::Atomic, Some((shard(), SESSION)));
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let current = read(&mut host);
        let set = PossiblyNamed::new((shard(), SESSION), loaded, Some(prior()));
        let mut possible = set.drained(true);
        let held = (current, own());
        let opened = open_suffix(&mut host, &mut possible, held, (&attached, &[]), bounds).0;
        let Ok((committed, true)) = opened else {
            panic!("{out}: the log opens: {opened:?}")
        };
        let ring = || attached.with_suffix(|log| (log.turning(), log.bound()));
        assert_eq!(
            ring(),
            Ok((Some(40), LSN_LIMIT + 1)),
            "premise: {out}: the open turns the log over the record's cut of 40"
        );
        let slot = possible.free_slot().expect("a slot beside the named one");
        let checkpoint = Checkpoint {
            shard: shard(),
            session: SESSION,
            capture: 1,
        };
        let units = vec![Box::new([0; UNIT_LEN])];
        let mut stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, slot, units);
        stage.wrote(0);
        if !out {
            stage.returned();
        }
        stage.abandon(&mut possible);
        let held = (committed, own());
        let (stepped, _) = suffix_step(&mut host, &mut possible, held, &attached, bounds);
        assert!(stepped.is_ok(), "{out}: {stepped:?}");
        let left = match out {
            true => (None, 40 + 16),
            false => (Some(40), LSN_LIMIT + 1),
        };
        assert_eq!(
            ring(),
            Ok(left),
            "{out}: a write left out ends the ring at the start's 40 and the region's 16"
        );
    }
}

#[test]
fn a_checkpoint_slot_in_its_second_use_is_not_published_behind_a_bad_end() {
    for bad in [false, true] {
        let layout = layout(4);
        let store = seeded();
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None).drained(true);
        let mut bytes = vec![0; layout.units as usize * IO_UNIT];
        let slot = possible.free_slot().expect("a fresh set has a free slot");
        let checkpoint = Checkpoint {
            shard: shard(),
            session: SESSION,
            capture: 1,
        };
        let units = vec![Box::new([0; UNIT_LEN])];
        let mut first = StagedCheckpoint::reserved_at(&mut possible, checkpoint, slot, units);
        first.wrote(0);
        first.returned();
        first.abandon(&mut possible);
        let (mut second, _) = landed(&mut possible, &layout, &mut bytes, 2);
        assert_eq!(
            second.slot(),
            slot,
            "premise: {bad}: the set takes the written slot again"
        );
        if bad {
            possible.stray();
        }
        let current = read(&mut host);
        let published = publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(second.named().capture), CaptureEpoch::default()),
            &mut second,
        )
        .map(|_| ());
        let expected = match bad {
            true => Err(WriteRefused::Superseded),
            false => Ok(()),
        };
        assert_eq!(published, expected, "{bad}");
    }
}

/// A Publish the client refuses before sending removes the stage's slot from the set, and the slot the stage wrote
/// is quarantined: the next reservation skips it, and a retry of the stage refuses `Superseded`.
#[test]
fn a_publish_refused_before_sending_quarantines_the_written_slot() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut first, _) = landed(&mut possible, &layout, &mut bytes, 1);
    let current = read(&mut host);
    let published = publish(
        &mut host,
        &mut possible,
        &current,
        (own(), None),
        (&cut(first.named().capture), CaptureEpoch::default()),
        &mut first,
    )
    .unwrap();
    let (mut second, _) = landed(&mut possible, &layout, &mut bytes, 2);
    store.0.borrow_mut().namespace = crate::failover::records::Namespace::new([0x22; 16]).unwrap();
    let known = (own(), Some(first.named()));
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &published,
            known,
            (&cut(second.named().capture), CaptureEpoch::default()),
            &mut second
        )
        .map(|_| ()),
        Err(WriteRefused::Store(StoreError::Namespace))
    );
    assert_eq!(possible.slots(), vec![first.slot()]);
    assert_eq!(possible.quarantined(), [second.slot()]);
    let free = possible.free_slot().expect("one slot stays free");
    assert!(free != first.slot() && free != second.slot());
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &published,
            known,
            (&cut(second.named().capture), CaptureEpoch::default()),
            &mut second
        )
        .map(|_| ()),
        Err(WriteRefused::Superseded)
    );
}

/// An exact retry of a stage after an unknown Publish converges: when the first attempt did not apply, the retry
/// commits the same checkpoint and the held attempt then fails on the version; when it committed, the retry finds
/// the record naming the stage and settles the set with a compare-and-swap of that value. Either way the set holds
/// only the stage's slot and nothing is quarantined.
#[test]
fn an_exact_publish_retry_after_an_unknown_outcome_settles_on_the_stage() {
    for arm in [Arm::Hold, Arm::Timeout { commit: true }] {
        let layout = layout(4);
        let store = seeded();
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
        let mut bytes = vec![0; layout.units as usize * IO_UNIT];
        let (mut stage, _) = landed(&mut possible, &layout, &mut bytes, 1);
        let current = read(&mut host);
        store.schedule(arm);
        assert_eq!(
            publish(
                &mut host,
                &mut possible,
                &current,
                (own(), None),
                (&cut(stage.named().capture), CaptureEpoch::default()),
                &mut stage
            )
            .map(|_| ()),
            Err(WriteRefused::Store(StoreError::Unknown)),
            "{arm:?}"
        );
        let current = read(&mut host);
        let retried = publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(stage.named().capture), CaptureEpoch::default()),
            &mut stage,
        )
        .unwrap_or_else(|refusal| panic!("{arm:?}: {refusal:?}"));
        assert_eq!(retried.value().checkpoint, Some(stage.named()), "{arm:?}");
        assert_eq!(possible.slots(), vec![stage.slot()], "{arm:?}");
        assert!(possible.quarantined().is_empty(), "{arm:?}");
        if arm == Arm::Hold {
            assert_eq!(
                store.release(),
                vec![Outcome::NotCommitted(Refusal::Condition)],
                "the held attempt fails on the version"
            );
        }
        assert_eq!(stored(&store).1.checkpoint, Some(stage.named()), "{arm:?}");
    }
}

/// A read-back verifies a unit only from the stage's own slot: equal bytes read from another slot leave it
/// unverified.
#[test]
fn a_read_back_of_another_slot_verifies_nothing() {
    let layout = layout(4);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut stage, _) = landed(&mut possible, &layout, &mut bytes, 1);
    stage.wrote(0);
    let unit = stage.units()[0].clone();
    stage.read_back((stage.slot() + 1, 0), &unit);
    assert!(!stage.verified(), "another slot's bytes verify nothing");
    stage.read_back((stage.slot(), 0), &unit);
    assert!(stage.verified());
}

/// The stage's units are charged to the engine budget before they are encoded: a budget one byte short of them
/// refuses `Memory` and reserves nothing.
#[test]
fn a_stage_the_engine_budget_cannot_hold_refuses_before_any_reservation() {
    let layout = layout(4);
    let entries: Vec<CaptureEntry> = (0..50).map(|at| entry(at, 1, 8 * at as u64)).collect();
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 1,
    };
    let bytes = units(rows(&entries)) as usize * (UNIT_LEN + size_of::<Box<[u8; UNIT_LEN]>>() + 1);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    assert_eq!(
        StagedCheckpoint::new(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &mut possible,
            (checkpoint, &entries),
            &EngineBudget::new(bytes - 1)
        )
        .map(|_| ()),
        Err(StageRefusal::Memory)
    );
    assert_eq!(possible.free_slot(), Some(0), "nothing is reserved");
    let stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::new(bytes),
    )
    .unwrap();
    assert_eq!(stage.units().len(), units(rows(&entries)) as usize);
}

/// A cut whose extent rows exceed the slot's rows refuses its reservation, so a published slot never names a subset
/// of its cut; an entry the encoder refuses reserves nothing either, and both leave the capture number reservable.
#[test]
fn a_stage_of_a_cut_the_slot_cannot_hold_or_encode_reserves_nothing() {
    let layout = layout(4);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 1,
    };
    let mut wide = entry(0, 1, 0);
    wide.extents = (0..u64::from(layout.entries) + 1)
        .map(|at| ExtentLocator::new(8 * at, 1).unwrap().bits())
        .collect();
    let mut empty = entry(0, 1, 0);
    empty.extents.clear();
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    for (cut, expected) in [
        (
            vec![wide],
            StageRefusal::Reserve(ReserveRefusal::Placement(PlacementRefusal::Entries {
                entries: u64::from(layout.entries) + 1,
                cap: layout.entries,
            })),
        ),
        (
            vec![empty],
            StageRefusal::Encode(EncodeRefusal::Extents {
                allocation: entry(0, 1, 0).allocation,
            }),
        ),
    ] {
        assert_eq!(
            StagedCheckpoint::new(
                (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
                &mut possible,
                (checkpoint, &cut),
                &EngineBudget::unlimited()
            )
            .map(|_| ()),
            Err(expected)
        );
        assert_eq!(
            (possible.highest, possible.reserved, possible.free_slot()),
            (None, None, Some(0)),
            "{expected:?} reserves nothing"
        );
    }
    let stage = StagedCheckpoint::new(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &mut possible,
        (checkpoint, &[entry(0, 1, 0)]),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert_eq!(stage.slot(), 0);
    stage.abandon(&mut possible);
}

/// A retry of a stage whose Publish reply was lost runs after a later stage reserved and wrote its slot: the retry
/// leaves that reservation in place, so abandoning the later stage still quarantines the slot it exposed. The first
/// submission released the retried stage's unit bytes and the checkpoint it names keeps its unit count.
#[test]
fn a_publish_retry_keeps_a_later_stages_reservation() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut first, _) = landed(&mut possible, &layout, &mut bytes, 1);
    let named = first.named();
    let current = read(&mut host);
    store.schedule(Arm::Timeout { commit: false });
    assert!(
        publish(
            &mut host,
            &mut possible,
            &current,
            (own(), None),
            (&cut(1), CaptureEpoch::default()),
            &mut first
        )
        .is_err()
    );
    assert!(first.units().is_empty());
    assert_eq!(first.named(), named);
    let (later, _) = landed(&mut possible, &layout, &mut bytes, 2);
    assert!(possible.admits(&later));
    let current = read(&mut host);
    let known = current.value().checkpoint;
    publish(
        &mut host,
        &mut possible,
        &current,
        (own(), known),
        (&cut(1), CaptureEpoch::default()),
        &mut first,
    )
    .unwrap();
    assert_eq!(stored(&store).1.checkpoint, Some(named));
    assert!(
        possible.admits(&later),
        "the retry left the later stage's reservation"
    );
    let slot = later.slot();
    later.abandon(&mut possible);
    assert!(
        possible.quarantined().contains(&slot),
        "the exposed slot is quarantined"
    );
}

/// Random schedules of stages, unit writes, Publishes under every reply arm, Confirms, releases of held writes and
/// abandoned stages, half of them in a tenure that starts with a named checkpoint, keep the retained set: the
/// quarantine only grows and equals the slots this tenure wrote that are neither in the set nor reserved, the free
/// slot lies outside the set, the quarantine and the reservation, a slot a write exposed is never reserved again, and
/// the store names a slot in the set.
#[test]
fn random_schedules_never_reserve_an_exposed_slot() {
    let mut rng = SplitMix64::new(0x1443);
    let arms = [
        None,
        Some(Arm::Hold),
        Some(Arm::Timeout { commit: false }),
        Some(Arm::Timeout { commit: true }),
    ];
    let (mut quarantining, mut refused) = (0, 0);
    for schedule in 0..200 {
        let layout = layout(4);
        let store = seeded();
        let mut host = client(&store);
        let mut bytes = vec![0; layout.units as usize * IO_UNIT];
        let mut capture = 0u32;
        if schedule % 2 == 1 {
            let mut earlier = PossiblyNamed::new((shard(), SESSION), layout, None);
            let (mut named, _) = landed(&mut earlier, &layout, &mut bytes, 1);
            let current = read(&mut host);
            publish(
                &mut host,
                &mut earlier,
                &current,
                (own(), None),
                (&cut(1), CaptureEpoch::default()),
                &mut named,
            )
            .unwrap();
            capture = 1;
        }
        let mut possible =
            PossiblyNamed::new((shard(), SESSION), layout, stored(&store).1.checkpoint);
        let mut stage = None::<StagedCheckpoint>;
        let mut exposed: Vec<u32> = Vec::new();
        for step in 0..30 {
            let before = possible.quarantined().to_vec();
            match (rng.next_u64() % 6, stage.take()) {
                (0, None) => {
                    capture += 1;
                    let entries: Vec<CaptureEntry> =
                        (0..4).map(|at| entry(at, capture, 8 * at as u64)).collect();
                    let checkpoint = Checkpoint {
                        shard: shard(),
                        session: SESSION,
                        capture,
                    };
                    let fresh = StagedCheckpoint::new(
                        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
                        &mut possible,
                        (checkpoint, &entries),
                        &EngineBudget::unlimited(),
                    );
                    refused += usize::from(fresh.is_err());
                    if let Ok(fresh) = fresh {
                        assert!(
                            !exposed.contains(&fresh.slot()),
                            "schedule {schedule} step {step}: exposed slot {} reserved again",
                            fresh.slot()
                        );
                        stage = Some(fresh);
                    }
                }
                (1, Some(mut held)) => {
                    if possible.admits(&held) {
                        land(&layout, &mut held, &mut bytes);
                        exposed.push(held.slot());
                    }
                    stage = Some(held);
                }
                (2, Some(mut held)) => {
                    let current = read(&mut host);
                    let known = current.value().checkpoint;
                    let sends = held.verified()
                        && (possible.admits(&held)
                            || held.published && possible.contains(held.slot));
                    if let Some(arm) = arms[rng.next_u64() as usize % arms.len()].filter(|_| sends)
                    {
                        store.schedule(arm);
                    }
                    let _ = publish(
                        &mut host,
                        &mut possible,
                        &current,
                        (own(), known),
                        (&cut(held.named().capture), CaptureEpoch::default()),
                        &mut held,
                    );
                    stage = Some(held);
                }
                (3, held) => {
                    let current = read(&mut host);
                    let _ = confirm(&mut host, &mut possible, &current, own());
                    stage = held;
                }
                (4, held) => {
                    store.release();
                    stage = held;
                }
                (5, Some(held)) => held.abandon(&mut possible),
                (_, held) => stage = held,
            }
            let quarantined = possible.quarantined();
            assert!(
                before.iter().all(|slot| quarantined.contains(slot)),
                "schedule {schedule} step {step}: the quarantine shrank"
            );
            let reserved = stage
                .as_ref()
                .filter(|held| possible.admits(held))
                .map(StagedCheckpoint::slot);
            let mut model: Vec<u32> = exposed
                .iter()
                .copied()
                .filter(|&slot| !possible.contains(slot) && reserved != Some(slot))
                .collect();
            model.sort_unstable();
            model.dedup();
            let mut actual = quarantined.to_vec();
            actual.sort_unstable();
            assert_eq!(
                actual, model,
                "schedule {schedule} step {step}: the quarantine is the written slots that left the set"
            );
            let mut unavailable = possible.slots();
            unavailable.extend(quarantined);
            unavailable.extend(reserved);
            assert!(
                possible
                    .free_slot()
                    .is_none_or(|free| !unavailable.contains(&free)),
                "schedule {schedule} step {step}"
            );
            if let Some(named) = stored(&store).1.checkpoint {
                assert!(
                    possible.contains(named.slot),
                    "schedule {schedule} step {step}: the store names slot {} outside the set",
                    named.slot
                );
            }
        }
        quarantining += usize::from(!possible.quarantined().is_empty());
        if let Some(held) = stage {
            held.abandon(&mut possible);
        }
    }
    assert!(
        quarantining > 20 && refused > 0,
        "{quarantining} schedules quarantined, {refused} reservations refused"
    );
}

/// A Publish takes only the proof of the pass whose counter the stage encodes as its capture number: a proof of
/// another pass refuses `OtherPass` before any request.
#[test]
fn a_publish_under_another_pass_proof_refuses() {
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut stage, _) = landed(&mut possible, &layout, &mut bytes, 1);
    let current = read(&mut host);
    for other in [2, 3] {
        assert_eq!(
            publish(
                &mut host,
                &mut possible,
                &current,
                (own(), None),
                (&cut(other), CaptureEpoch::default()),
                &mut stage
            )
            .map(|_| ()),
            Err(WriteRefused::OtherPass)
        );
    }
    assert_eq!(stored(&store).1.checkpoint, None);
    assert!(possible.admits(&stage), "the refusal keeps the reservation");
    publish(
        &mut host,
        &mut possible,
        &current,
        (own(), None),
        (&cut(1), CaptureEpoch::default()),
        &mut stage,
    )
    .unwrap();
}

/// A tenure of `attempts` attempts over a fresh store holding `chain` beside the checkpoint [`prior`] names, so the
/// record's current session is `3·2^32 + 2·attempts`.
pub(crate) fn tenure(
    attempts: u32,
    chain: &[crate::failover::records::Suffix],
) -> (Shared, Client<Shared, MemLog>, Target) {
    let store = Shared::new();
    let record = ShardRecord {
        attempts,
        checkpoint: Some(prior()),
        ancestry: crate::failover::records::Ancestry::new(chain).unwrap(),
        ..crate::storage::store_tests::record()
    };
    crate::storage::store_tests::seed_shard(&store, record);
    let own = Target { attempts, ..own() };
    let host = client(&store);
    (store, host, own)
}

/// The set at a tenure's start over a layout of four-unit slots and a 16-block delta region.
fn suffix_set(attempts: u32) -> PossiblyNamed {
    let layout = layout(4);
    PossiblyNamed::new(
        (shard(), (3 << 32) | (2 * u64::from(attempts))),
        Layout {
            units: layout.units + 16,
            ..layout
        },
        None,
    )
}

/// A storage of four slots whose metadata prefix holds the units of [`suffix_set`]'s layout and whose shared words
/// hold that layout as the one an attach bound, so the storage admits it for its suffix once a case stores the
/// block-write verdict.
fn suffix_storage() -> crate::storage::Storage<crate::storage::test_platform::TestPlatform> {
    suffix_storage_binding(Some(*suffix_set(1).layout()))
}

/// [`suffix_storage`] whose shared words hold `bound` as the layout an attach bound, or none.
fn suffix_storage_binding(
    bound: Option<Layout>,
) -> crate::storage::Storage<crate::storage::test_platform::TestPlatform> {
    use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
    let mut config = storage_config(4);
    let units = suffix_set(1).layout().units;
    crate::storage::owner_fixture::grow_prefix(&mut config.volume, units);
    let platform = crate::storage::test_platform::TestPlatform::heap(PAGE);
    let storage = storage_from(&config, &index_config(&[4], (1, 1), 2), platform);
    if let Some(layout) = bound {
        storage.set_attached_layout(layout).unwrap();
    }
    storage
}

/// The checkpoint a [`tenure`] record names at slot 0, below every capture a test stages.
fn prior() -> NamedCheckpoint {
    named(0, 0)
}

fn suffix(session: u64, start: u64, certified: u64, end: u64) -> crate::failover::records::Suffix {
    crate::failover::records::Suffix {
        session,
        start,
        certified,
        end,
    }
}

/// A publish writes the proof's cut and keeps every suffix ending above it; once the publish settles the set, the
/// floor it names is the cut, and a publish whose cut reaches a suffix's end drops the suffix. A proof cut below the
/// publishing tenure's first suffix LSN refuses.
#[test]
fn a_publish_writes_the_cut_and_keeps_every_suffix_a_replay_from_it_needs() {
    let (store, mut host, own) = tenure(1, &[]);
    let session = SESSION;
    let mut possible = suffix_set(1);
    let current = read(&mut host);
    reserve_unbound(
        &mut host,
        &mut possible,
        (&current, own),
        suffix(session, 0, 0, 10),
    )
    .unwrap();
    let current = read(&mut host);
    reserve_unbound(
        &mut host,
        &mut possible,
        (&current, own),
        suffix(session, 0, 0, 14),
    )
    .unwrap();
    let current = read(&mut host);
    certify(&mut host, &mut possible, (&current, own), 6).unwrap();
    assert_eq!(
        stored(&store).1.ancestry.as_slice(),
        &[suffix(session, 0, 6, 14)],
        "reserve_unbound extends the tenure's own last suffix and certify raises its certified end"
    );
    let mut proof = walked_at(1);
    proof.cut_at(8);
    let current = read(&mut host);
    let mut stage = staged(&mut possible, named(1, 1));
    let committed = publish(
        &mut host,
        &mut possible,
        &current,
        (own, Some(prior())),
        (
            &proof
                .intact((shard(), SESSION), CaptureEpoch::default())
                .unwrap(),
            CaptureEpoch::default(),
        ),
        &mut stage,
    )
    .unwrap();
    let record = stored(&store).1;
    assert_eq!(record.cut, 8);
    assert_eq!(
        record.ancestry.as_slice(),
        &[suffix(session, 0, 6, 14)],
        "a suffix ending above the cut is kept"
    );
    assert_eq!((suffix_start(&record), suffix_floor(&record)), (14, 8));
    assert_eq!(settled_floor(&possible, committed.value()), Some(8));
    let other_shard = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    for other in [
        ShardRecord {
            shard: other_shard,
            ..*committed.value()
        },
        ShardRecord {
            attempts: committed.value().attempts + 1,
            ..*committed.value()
        },
    ] {
        assert_eq!(
            settled_floor(&possible, &other),
            None,
            "a record of another shard or session names no floor of the set's tenure"
        );
    }
    let mut proof = walked_at(2);
    proof.cut_at(14);
    let current = read(&mut host);
    let mut stage = staged(&mut possible, named(2, 2));
    publish(
        &mut host,
        &mut possible,
        &current,
        (own, Some(named(1, 1))),
        (
            &proof
                .intact((shard(), SESSION), CaptureEpoch::default())
                .unwrap(),
            CaptureEpoch::default(),
        ),
        &mut stage,
    )
    .unwrap();
    let record = stored(&store).1;
    assert_eq!((record.cut, record.ancestry.as_slice()), (14, &[][..]));
    assert_eq!((suffix_start(&record), suffix_floor(&record)), (14, 14));
    // Over a covered predecessor suffix and the publishing tenure's own, the publish keeps exactly its own suffix.
    let (covered, needed) = (
        suffix((3 << 32) | 2, 0, 5, 5),
        suffix((3 << 32) | 4, 5, 5, 12),
    );
    let publish_at = |(attempts, session): (u32, u64), cut: u64| {
        let (chain_store, mut chain_host, chain_own) = tenure(attempts, &[covered, needed]);
        let mut chain_possible = suffix_set(attempts);
        let mut proof = walked_at(1);
        proof.cut_at(cut);
        let current = read(&mut chain_host);
        let ck = NamedCheckpoint {
            session,
            ..named(1, 1)
        };
        let mut stage = staged(&mut chain_possible, ck);
        let published = publish(
            &mut chain_host,
            &mut chain_possible,
            &current,
            (chain_own, Some(prior())),
            (
                &proof
                    .intact((shard(), ck.session), CaptureEpoch::default())
                    .unwrap(),
                CaptureEpoch::default(),
            ),
            &mut stage,
        );
        (published.map(|_| ()), stored(&chain_store).1)
    };
    // A successor's proof cut below the end of every recorded suffix was sealed before its log opened, over a
    // snapshot that already reflects those records, so it refuses before any request.
    let (refused, record) = publish_at((3, (3 << 32) | 6), 8);
    assert_eq!(refused, Err(WriteRefused::Chain));
    assert_eq!(
        record.checkpoint,
        Some(prior()),
        "the refused publish names nothing new"
    );
    // The publishing tenure's own suffix starts at 5, so a proof cut at 3 was sealed before its log opened.
    let (refused, record) = publish_at((2, (3 << 32) | 4), 3);
    assert_eq!(refused, Err(WriteRefused::Chain));
    assert_eq!(record.checkpoint, Some(prior()));
    let (published, record) = publish_at((2, (3 << 32) | 4), 8);
    assert_eq!(published, Ok(()));
    assert_eq!((record.cut, record.ancestry.as_slice()), (8, &[needed][..]));
    assert_eq!((suffix_start(&record), suffix_floor(&record)), (12, 8));
    // A proof whose cut is below the record's refuses before any request, with the stage and its reservation kept.
    let mut proof = walked_at(3);
    proof.cut_at(13);
    let current = read(&mut host);
    let mut stage = staged(&mut possible, named(3, 3));
    let slots = possible.slots();
    assert_eq!(
        publish(
            &mut host,
            &mut possible,
            &current,
            (own, Some(named(2, 2))),
            (
                &proof
                    .intact((shard(), SESSION), CaptureEpoch::default())
                    .unwrap(),
                CaptureEpoch::default()
            ),
            &mut stage,
        )
        .map(|_| ()),
        Err(WriteRefused::Chain)
    );
    assert_eq!(possible.slots(), slots, "the reservation is kept");
    assert!(possible.admits(&stage), "the stage is kept");
    assert_eq!(stored(&store).1.cut, 14);
}

/// A floor is settled only while the set holds the committed checkpoint alone: an unknown Publish of another slot
/// keeps a lower cut possibly named.
#[test]
fn an_unknown_publish_keeps_the_floor_unsettled() {
    let (store, mut host, own) = tenure(1, &[]);
    let mut possible = set(Some(prior()));
    let mut proof = walked_at(1);
    proof.cut_at(3);
    let current = read(&mut host);
    assert_eq!(
        settled_floor(&possible, current.value()),
        Some(0),
        "the floor is settled before the held Publish"
    );
    store.schedule(Arm::Hold);
    let mut stage = staged(&mut possible, named(1, 1));
    let unknown = publish(
        &mut host,
        &mut possible,
        &current,
        (own, Some(prior())),
        (
            &proof
                .intact((shard(), SESSION), CaptureEpoch::default())
                .unwrap(),
            CaptureEpoch::default(),
        ),
        &mut stage,
    );
    assert_eq!(
        unknown.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown))
    );
    let current = read(&mut host);
    assert_eq!(settled_floor(&possible, current.value()), None);
    store.release();
}

/// A capture pass with its cut recorded at `counter`, walked with no member leaving.
fn walked_at(counter: u32) -> Capture {
    let mut capture = Capture::at_counter(u64::from(counter) - 1);
    let cap = SideCap {
        entries: 1,
        words: 1,
    };
    capture
        .start((1, CaptureEpoch::default()), 1, 0, 1, true, cap)
        .unwrap();
    capture.advance(1).unwrap();
    capture
}

/// A full chain refuses a fifth suffix before any request, as does a record naming no checkpoint, certify raises a
/// predecessor's certified end, a store outage keeps the chain while the write is held, and a successor's suffix
/// starts after every recorded suffix.
#[test]
fn a_full_chain_or_store_outage_refuses_the_suffix_write_and_keeps_history() {
    let predecessors: Vec<_> = [(2u64, 0u64), (4, 10), (6, 20)]
        .map(|(epoch, start)| suffix((3 << 32) | epoch, start, start, start + 10))
        .to_vec();
    let (store, mut host, own) = tenure(4, &predecessors);
    // A region of 64 blocks holds the predecessors' 30 blocks of history above the floor and the tenure's suffix.
    let narrow = *suffix_set(4).layout();
    let wide = Layout {
        units: narrow.units + 48,
        ..narrow
    };
    let mut possible = PossiblyNamed::new((shard(), (3 << 32) | 8), wide, None);
    let current = read(&mut host);
    let fifth = suffix((3 << 32) | 10, 40, 40, 50);
    let (before, asked) = (stored(&store), store.0.borrow().asked());
    assert_eq!(
        reserve_unbound(&mut host, &mut possible, (&current, own), fifth).map(|_| ()),
        Err(WriteRefused::Chain),
        "a suffix of another session than the set's tenure refuses below the cap, before any request"
    );
    assert_eq!((stored(&store), store.0.borrow().asked()), (before, asked));
    // A record naming no checkpoint, which restart and takeover refuse beside a suffix, gets no suffix.
    let bare = Shared::new();
    let record = ShardRecord {
        attempts: 1,
        ..crate::storage::store_tests::record()
    };
    client(&bare).create_shard(record).unwrap();
    let mut bare_host = client(&bare);
    let bare_read = read(&mut bare_host);
    let (bare_before, bare_asked) = (stored(&bare), bare.0.borrow().asked());
    assert_eq!(
        reserve_unbound(
            &mut bare_host,
            &mut suffix_set(1),
            (&bare_read, Target::of(bare_read.value())),
            suffix(SESSION, 0, 0, 10)
        )
        .map(|_| ()),
        Err(WriteRefused::Chain),
        "a record naming no checkpoint refuses a suffix before any request"
    );
    assert_eq!(
        (stored(&bare), bare.0.borrow().asked()),
        (bare_before, bare_asked)
    );
    let own_suffix = suffix((3 << 32) | 8, 30, 33, 40);
    reserve_unbound(&mut host, &mut possible, (&current, own), own_suffix).unwrap();
    assert_eq!(
        stored(&store).1.ancestry.as_slice()[3],
        suffix((3 << 32) | 8, 30, 30, 40),
        "an appended suffix's certified end is its start"
    );
    let current = read(&mut host);
    let four: Vec<_> = predecessors
        .iter()
        .copied()
        .chain([suffix((3 << 32) | 8, 30, 30, 40)])
        .collect();
    let (full_store, mut full_host, full_own) = tenure(5, &four);
    let full = read(&mut full_host);
    let full_asked = full_store.0.borrow().asked();
    assert_eq!(
        reserve_unbound(&mut full_host, &mut suffix_set(5), (&full, full_own), fifth).map(|_| ()),
        Err(WriteRefused::Chain),
        "a full chain refuses the tenure's own suffix before any request"
    );
    assert_eq!(stored(&full_store).1.ancestry.as_slice(), &four[..]);
    assert_eq!(full_store.0.borrow().asked(), full_asked);
    assert_eq!(
        raise_certified(
            &mut host,
            &mut possible,
            (&current, own),
            ((3 << 32) | 12, 1)
        )
        .map(|_| ()),
        Err(WriteRefused::Chain),
        "a session the chain does not hold is refused"
    );
    let before = stored(&store);
    let other_shard = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let other_tenure = Target {
        attempts: own.attempts + 1,
        ..own
    };
    let mut foreign = PossiblyNamed::new((other_shard, (3 << 32) | 8), *possible.layout(), None);
    for (possible, tenure, write) in [
        (&mut foreign, (&current, own), "another shard"),
        (&mut possible, (&current, other_tenure), "another tenure"),
    ] {
        assert_eq!(
            reserve_unbound(&mut host, possible, tenure, fifth).map(|_| ()),
            Err(WriteRefused::Tenure),
            "{write}"
        );
        assert_eq!(
            certify(&mut host, possible, tenure, 25).map(|_| ()),
            Err(WriteRefused::Tenure),
            "{write}"
        );
    }
    assert_eq!(stored(&store), before, "a tenure refusal changes nothing");
    assert_eq!(
        reserve_unbound(
            &mut host,
            &mut possible,
            (&current, own),
            suffix((3 << 32) | 8, 30, 30, 30 + 65)
        )
        .map(|_| ()),
        Err(WriteRefused::Chain),
        "a suffix longer than the delta region refuses"
    );
    assert_eq!(
        reserve_unbound(
            &mut host,
            &mut possible,
            (&current, own),
            suffix((3 << 32) | 8, 30, 30, 65)
        )
        .map(|_| ()),
        Err(WriteRefused::Chain),
        "a suffix ending past the floor plus the delta region refuses"
    );
    let (exact_store, mut exact_host, exact_own) = tenure(1, &[]);
    let exact = read(&mut exact_host);
    reserve_unbound(
        &mut exact_host,
        &mut suffix_set(1),
        (&exact, exact_own),
        suffix(SESSION, 0, 0, 16),
    )
    .unwrap();
    assert_eq!(
        stored(&exact_store).1.ancestry.as_slice(),
        &[suffix(SESSION, 0, 0, 16)],
        "a suffix of exactly the delta region's blocks is recorded"
    );
    let predecessor = suffix((3 << 32) | 2, 0, 4, 10);
    let (behind_store, mut behind_host, behind_own) = tenure(2, &[predecessor]);
    let mut behind = suffix_set(2);
    let own_session = (3 << 32) | 4;
    for end in [12, 15] {
        let current = read(&mut behind_host);
        reserve_unbound(
            &mut behind_host,
            &mut behind,
            (&current, behind_own),
            suffix(own_session, 10, end, end),
        )
        .unwrap();
    }
    assert_eq!(
        stored(&behind_store).1.ancestry.as_slice(),
        &[predecessor, suffix(own_session, 10, 10, 15)],
        "an extension raises only the end of the tenure's own suffix"
    );
    let (followed, asked) = (stored(&store), store.0.borrow().asked());
    let raised = raise_certified(
        &mut host,
        &mut possible,
        (&current, own),
        ((3 << 32) | 6, 25),
    );
    assert_eq!(
        raised.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Successor(
            crate::failover::records::SuccessorRule::Ancestry
        ))),
        "a predecessor's certified end stays once the tenure's own suffix follows it"
    );
    assert_eq!(
        (stored(&store), store.0.borrow().asked()),
        (followed, asked),
        "the refused certification sends the store no request and leaves the record as it stood"
    );
    let current = read(&mut host);
    let before = stored(&store);
    store.schedule(Arm::Hold);
    assert_eq!(
        certify(&mut host, &mut possible, (&current, own), 35).map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown)),
        "a store outage leaves the write unknown"
    );
    assert_eq!(
        stored(&store),
        before,
        "the chain is unchanged while the write is held"
    );
    store.release();
    let record = stored(&store).1;
    assert_eq!((suffix_start(&record), suffix_floor(&record)), (40, 0));
}

fn open_bounds() -> SuffixBounds {
    SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 0,
            queue_blocks: 8,
            oldest_ns: 1 << 40,
            uncertified: 16,
            rest_ns: 50_000_000,
        },
        step: 4,
        margin: 1,
    }
}

#[test]
fn a_tenure_over_a_full_chain_publishes_past_it_and_then_opens_its_suffix() {
    use crate::storage::publish_tests::{TRIES, budget, key};
    let s = suffix_storage();
    let atomic = crate::storage::device::BlockWrite::Atomic;
    s.set_attached_pair((shard(), (3 << 32) | 10)).unwrap();
    s.set_block_write(atomic).unwrap();
    let (bound, _) = observed_completed(&s, key(1));
    bound.publish(TRIES, &mut budget()).unwrap();
    let four: Vec<_> = [(2u64, 0u64), (4, 10), (6, 20), (8, 30)]
        .map(|(epoch, start)| suffix((3 << 32) | epoch, start, start, start + 10))
        .to_vec();
    let (store, mut host, own) = tenure(5, &four);
    let session = (3 << 32) | 10;
    let layout = *suffix_set(5).layout();
    let mut possible = PossiblyNamed::new((shard(), session), layout, Some(prior()));
    let current = read(&mut host);
    assert_eq!(
        open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current, own),
            (&s, &[]),
            open_bounds()
        )
        .0
        .map(|_| ()),
        Err(WriteRefused::Chain),
        "a full chain refuses the tenure's own suffix"
    );
    assert_eq!(stored(&store).1.ancestry.as_slice(), &four[..]);
    assert_eq!(s.with_suffix(|log| log.is_open()), Ok(false));
    let counter = s.start_capture(4, true, 4).unwrap();
    let captured = drain(&s);
    assert_eq!(captured.len(), 1);
    let proof = s.cut_intact((shard(), session), counter).unwrap();
    let current = read(&mut host);
    let published = published_over(
        (&mut host, &mut possible),
        (&current, own, Some(prior())),
        (&proof, s.capture_epoch()),
        &captured,
    )
    .expect("a pass of the unopened log seals its cut at the end of every recorded suffix");
    assert_eq!(
        (published.value().cut, published.value().ancestry.as_slice()),
        (40, &[][..]),
        "the Publish at the chain's end drops every predecessor suffix"
    );
    let (reserved, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (published, own),
        (&s, &[]),
        open_bounds(),
    )
    .0
    .unwrap();
    assert!(opened, "the emptied chain admits the tenure's suffix");
    let mine = suffix(session, 40, 40, 44);
    assert_eq!(reserved.value().ancestry.as_slice(), &[mine]);
    assert_eq!(s.with_suffix(|log| log.recorded()), Ok(mine));
}

#[test]
fn open_suffix_reserves_up_to_the_last_lsn() {
    use crate::storage::LSN_LIMIT;
    let s = suffix_storage();
    let atomic = crate::storage::device::BlockWrite::Atomic;
    s.set_attached_pair((shard(), SESSION)).unwrap();
    s.set_block_write(atomic).unwrap();
    let store = Shared::new();
    let cut = LSN_LIMIT - 1;
    crate::storage::store_tests::seed_shard(
        &store,
        ShardRecord {
            attempts: 1,
            checkpoint: Some(prior()),
            cut,
            ..record()
        },
    );
    let mut host = client(&store);
    let layout = *suffix_set(1).layout();
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
    let current = read(&mut host);
    let (reserved, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (current, own()),
        (&s, &[]),
        open_bounds(),
    )
    .0
    .expect("a reservation step past the last LSN is cut to the end the record admits");
    assert!(opened);
    let mine = suffix(SESSION, cut, cut, LSN_LIMIT + 1);
    assert_eq!(reserved.value().ancestry.as_slice(), &[mine]);
    assert_eq!(s.with_suffix(|log| log.recorded()), Ok(mine));
}

#[test]
fn a_successor_behind_a_chain_that_ends_at_the_last_lsn_opens_no_suffix() {
    use crate::storage::{LSN_LIMIT, SuffixRefusal};
    let atomic = crate::storage::device::BlockWrite::Atomic;
    let bounds = open_bounds();
    for left in 0..=bounds.step {
        let spent = LSN_LIMIT + 1 - left;
        let predecessor = suffix(SESSION, spent - 4, spent, spent);
        let session = SESSION + 2;
        let s = suffix_storage();
        s.set_attached_pair((shard(), session)).unwrap();
        s.set_block_write(atomic).unwrap();
        let (store, mut host, own) = tenure(2, &[predecessor]);
        let layout = *suffix_set(2).layout();
        let mut possible = PossiblyNamed::new((shard(), session), layout, Some(prior()));
        let current = read(&mut host);
        let requests = store.0.borrow().requests(&Key::Shard(shard()));
        let opened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current, own),
            (&s, &[]),
            bounds,
        )
        .0;
        let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
        let sent = store.0.borrow().requests(&Key::Shard(shard())) - requests;
        let head = s.with_suffix(|log| log.head());
        let appended = s.probe_append(0);
        if left == 0 {
            assert_eq!(opened, Err(WriteRefused::Spent));
            assert_eq!(
                (sent, head),
                (0, Ok(0)),
                "no store request, and the log stays unplaced"
            );
            assert_eq!(appended, Some(Err(SuffixRefusal::Closed)));
        } else {
            let mine = suffix(session, spent, spent, LSN_LIMIT + 1);
            let chain = crate::failover::records::Ancestry::new(&[predecessor, mine]).unwrap();
            assert_eq!(opened, Ok((chain, true)), "{left} left");
            assert_eq!(head, Ok(spent), "{left} left");
            assert!(matches!(appended, Some(Ok(_))), "{left} left: {appended:?}");
            let due = s.with_suffix(|log| (log.handoff_due(left), log.handoff_due(left - 1)));
            assert_eq!(due, Ok((true, false)), "{left} left");
        }
    }
}

/// Tuple fields, in order: the opening's result, the shard-record request count, the stored ancestry if the opening
/// changed the record's version, and the log's head.
type SpentOpen = (
    Result<(crate::failover::records::Ancestry, bool), WriteRefused>,
    u64,
    Option<crate::failover::records::Ancestry>,
    Option<u64>,
);

fn spent_open(
    record: ShardRecord,
    (attached, layout): (u64, Layout),
    ends: &[(u64, u64)],
) -> SpentOpen {
    let session = SESSION + 2;
    let s = suffix_storage();
    s.set_attached_pair((shard(), attached)).unwrap();
    s.set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    let store = Shared::new();
    crate::storage::store_tests::seed_shard(&store, record);
    let own = Target {
        attempts: record.attempts,
        ..own()
    };
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), session), layout, record.checkpoint);
    let current = read(&mut host);
    let version = current.version();
    let requests = store.0.borrow().requests(&Key::Shard(shard()));
    let bounds = open_bounds();
    let opened = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (current, own),
        (&s, ends),
        bounds,
    )
    .0;
    let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
    let sent = store.0.borrow().requests(&Key::Shard(shard())) - requests;
    let stored = read(&mut client(&store));
    let moved = (stored.version() != version).then(|| stored.value().ancestry);
    (opened, sent, moved, s.with_suffix(|log| log.head()).ok())
}

#[test]
fn the_spent_check_reads_the_cut_and_follows_the_tenure_check_and_the_certification() {
    use crate::failover::records::Ancestry;
    use crate::storage::LSN_LIMIT;
    let session = SESSION + 2;
    let end = LSN_LIMIT + 1;
    let uncertified = suffix(SESSION, end - 4, end - 2, end);
    let behind = ShardRecord {
        attempts: 2,
        checkpoint: Some(prior()),
        cut: end - 4,
        ancestry: Ancestry::new(&[uncertified]).unwrap(),
        ..record()
    };
    let spent = Err(WriteRefused::Spent);
    let loaded = *suffix_set(2).layout();
    let refused = spent_open(behind, (session, loaded), &[(SESSION, end)]);
    let certified = Ancestry::new(&[suffix(SESSION, end - 4, end, end)]).unwrap();
    assert_eq!(
        refused,
        (spent, 1, Some(certified), Some(0)),
        "the one request certifies the predecessor's suffix to the given end, and the log stays unplaced"
    );
    let settled = ShardRecord {
        ancestry: certified,
        ..behind
    };
    let again = spent_open(settled, (session, loaded), &[]);
    assert_eq!(
        again,
        (spent, 0, None, Some(0)),
        "an opening with no end to certify sends no request"
    );
    let wider = Layout {
        units: loaded.units + 1,
        ..loaded
    };
    let past = ShardRecord {
        checkpoint: Some(named(loaded.slots, 0)),
        ..behind
    };
    // One block more than the 16 of the set's delta region. This row reaches the chain's check behind a bounds
    // judgment that it is handed; the case below holds both sides of the bound through the public entry.
    let long = suffix(SESSION, end - 17, end - 2, end);
    let overlong = ShardRecord {
        ancestry: Ancestry::new(&[long]).unwrap(),
        ..behind
    };
    for (record, layout, refusal) in [
        (behind, wider, WriteRefused::Layout),
        (past, loaded, WriteRefused::Manifest),
        (overlong, loaded, WriteRefused::Manifest),
    ] {
        let opened = spent_open(record, (session, layout), &[(SESSION, end)]);
        assert_eq!(
            opened,
            (Err(refusal), 0, None, Some(0)),
            "{refusal:?} comes ahead of the certification and of Spent"
        );
    }
    let tenure = spent_open(behind, (session + 2, loaded), &[(SESSION, end)]);
    assert_eq!(
        tenure.0,
        Err(WriteRefused::Tenure),
        "the tenure check comes first"
    );
    let cut_at = |cut| ShardRecord {
        attempts: 2,
        checkpoint: Some(prior()),
        cut,
        ..record()
    };
    let at_end = spent_open(cut_at(end), (session, loaded), &[]);
    assert_eq!(
        at_end,
        (spent, 0, None, Some(0)),
        "a cut at the end leaves no LSN"
    );
    let mine = suffix(session, LSN_LIMIT, LSN_LIMIT, end);
    let one_left = spent_open(cut_at(LSN_LIMIT), (session, loaded), &[]);
    let chain = Ancestry::new(&[mine]).unwrap();
    assert_eq!(
        (one_left.0, one_left.3),
        (Ok((chain, true)), Some(LSN_LIMIT))
    );
}

/// What an opening through the public entry leaves: its result with the ancestry of the read it returns, its spent
/// decision, the shard-record requests it sent, the stored ancestry if the stored version moved, and the log's head.
type PublicOpen = (
    Result<(crate::failover::records::Ancestry, bool), WriteRefused>,
    bool,
    u64,
    Option<crate::failover::records::Ancestry>,
    Option<u64>,
);

/// The opening of the tenure at `E = 4` over `record` through [`super::open_suffix`], the entry that the duties
/// call, which judges the bounds itself. The storage holds [`suffix_set`]'s layout as the one its attach bound, the
/// tenure's pair and a block-write verdict; `ends` are the ends that the tenure's warm load raised; and the bounds
/// are ones that the entry's rule admits over the 16 blocks of that layout's region.
fn public_open(record: ShardRecord, ends: &[(u64, u64)]) -> PublicOpen {
    let session = (3 << 32) | 8;
    let bounds = SuffixBounds {
        step: 6,
        margin: 5,
        ..open_bounds()
    };
    let s = suffix_storage();
    s.set_attached_pair((shard(), session)).unwrap();
    s.set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    let store = Shared::new();
    crate::storage::store_tests::seed_shard(&store, record);
    let own = Target {
        attempts: record.attempts,
        ..own()
    };
    let mut host = client(&store);
    let layout = *suffix_set(4).layout();
    let mut possible = PossiblyNamed::new((shard(), session), layout, record.checkpoint);
    let current = read(&mut host);
    let version = current.version();
    let requests = store.0.borrow().requests(&Key::Shard(shard()));
    let held = (current, own);
    let (opened, spent) = open_suffix(&mut host, &mut possible, held, (&s, ends), bounds);
    let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
    let sent = store.0.borrow().requests(&Key::Shard(shard())) - requests;
    let stored = read(&mut client(&store));
    let moved = (stored.version() != version).then(|| stored.value().ancestry);
    let head = s.with_suffix(|log| log.head()).ok();
    (opened, spent, sent, moved, head)
}

/// The public opening holds every suffix of the chain it is handed to the delta region of the set's layout: the
/// tenure's own, a first predecessor's and one between two others. The bound is written here from the fixture's own
/// figures and read from no function of the product: [`suffix_set`]'s layout holds 9 units ahead of its slots, three
/// slots of four units and 16 units behind them, so a suffix of 16 blocks fits and one of 17 does not.
///
/// A chain with a suffix of 17 blocks refuses `Manifest` with the spent decision unset, ahead of every request: the
/// stored record keeps its version and the log stays unplaced. That holds where the chain ends at the last LSN and
/// the load raised an end that the record still owes, so neither the certification nor the spent decision comes
/// first. The same chains with 16 blocks pass the check: at the last LSN the one request certifies the owed end and
/// the opening answers `Spent` with the decision set; the tenure's own suffix of 16 blocks is reused and its log
/// opens; and a chain of three sessions with room behind it takes the tenure's reservation of one step.
#[test]
fn the_public_opening_holds_each_suffix_of_its_chain_to_the_sixteen_blocks_of_the_sets_region() {
    use crate::failover::records::Ancestry;
    use crate::storage::LSN_LIMIT;
    let loaded = *suffix_set(4).layout();
    assert_eq!(
        (loaded.units, loaded.slots, loaded.slot_units),
        (9 + 3 * 4 + 16, 3, 4),
        "premise: 16 units behind the slots"
    );
    let (first, second, third, own) = (SESSION, SESSION + 2, SESSION + 4, SESSION + 6);
    let end = LSN_LIMIT + 1;
    let record_of = |cut, chain: &[crate::failover::records::Suffix]| ShardRecord {
        attempts: 4,
        checkpoint: Some(prior()),
        cut,
        ancestry: Ancestry::new(chain).unwrap(),
        ..record()
    };
    let refused = (Err(WriteRefused::Manifest), false, 0, None, Some(0));
    // A first predecessor's suffix that ends at the last LSN, with an end that the load raised and the record owes.
    let long = record_of(end - 17, &[suffix(first, end - 17, end - 2, end)]);
    assert_eq!(public_open(long, &[(first, end)]), refused, "17 blocks");
    let fits = record_of(end - 16, &[suffix(first, end - 16, end - 2, end)]);
    let certified = Ancestry::new(&[suffix(first, end - 16, end, end)]).unwrap();
    assert_eq!(
        public_open(fits, &[(first, end)]),
        (Err(WriteRefused::Spent), true, 1, Some(certified), Some(0)),
        "16 blocks: the owed end is certified, and no LSN is left"
    );
    // Three sessions of one block, `middle` blocks and one block, which end at the last LSN.
    let three = |middle: u64| {
        let from = end - middle - 2;
        [
            suffix(first, from, from + 1, from + 1),
            suffix(second, from + 1, end - 1, end - 1),
            suffix(third, end - 1, end - 1, end),
        ]
    };
    let long = record_of(end - 19, &three(17));
    assert_eq!(
        public_open(long, &[(third, end)]),
        refused,
        "17 blocks between two of one block"
    );
    let chain = three(16);
    let fits = record_of(end - 18, &chain);
    let certified = Ancestry::new(&[chain[0], chain[1], suffix(third, end - 1, end, end)]);
    assert_eq!(
        public_open(fits, &[(third, end)]),
        (Err(WriteRefused::Spent), true, 1, certified, Some(0)),
        "16 blocks between two of one block"
    );
    // The tenure's own suffix, recorded by an earlier opening of the tenure.
    let long = record_of(40, &[suffix(own, 40, 40, 57)]);
    assert_eq!(public_open(long, &[]), refused, "its own 17 blocks");
    let mine = Ancestry::new(&[suffix(own, 40, 40, 56)]).unwrap();
    let fits = record_of(40, mine.as_slice());
    assert_eq!(
        public_open(fits, &[]),
        (Ok((mine, true)), false, 0, None, Some(40)),
        "its own 16 blocks are reused"
    );
    // Room behind a chain of three sessions: the reservation starts at the chain's end, 104, and asks the step of
    // 6 blocks, which ends below the floor of 100 plus the region's 16.
    let short = [
        suffix(first, 100, 101, 101),
        suffix(second, 101, 103, 103),
        suffix(third, 103, 104, 104),
    ];
    let reserved = suffix(own, 104, 104, 110);
    let chain = Ancestry::new(&[short[0], short[1], short[2], reserved]).unwrap();
    assert_eq!(
        public_open(record_of(100, &short), &[]),
        (Ok((chain, true)), false, 1, Some(chain), Some(104)),
        "a chain with room takes the tenure's reservation"
    );
}

#[test]
fn an_opening_with_the_ends_of_another_attach_is_refused_with_the_record_and_the_log_unchanged() {
    use crate::failover::records::{Ancestry, VolumeId};
    let session = SESSION + 2;
    let predecessor = suffix(SESSION, 0, 0, 3);
    let raised: &[(u64, u64)] = &[(SESSION, 2)];
    let (volume, spare) = (record().active, VolumeId::new("vol-0b").unwrap());
    let other = Shard::new(shard().get() + 1).unwrap();
    let ends = [
        ("another tenure's", (shard(), SESSION), volume),
        ("a later tenure's", (shard(), session + 2), volume),
        ("another shard's", (other, session), volume),
        ("another volume's", (shard(), session), spare),
        ("its own", (shard(), session), volume),
    ];
    for (whose, tenure_of_load, loaded) in ends {
        for held in [raised, &[]] {
            let row = format!("{whose}, raising {held:?}");
            let s = suffix_storage();
            s.set_attached_pair((shard(), session)).unwrap();
            s.set_block_write(crate::storage::device::BlockWrite::Atomic)
                .unwrap();
            let (store, mut host, own) = tenure(2, &[predecessor]);
            let layout = *suffix_set(2).layout();
            let mut possible = PossiblyNamed::new((shard(), session), layout, Some(prior()));
            let current = read(&mut host);
            let state = || (stored(&store), store.0.borrow().asked());
            let before = state();
            let of_load = LoadedEnds::assumed(tenure_of_load, loaded, held);
            let (opened, spent) = open_loaded_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, own),
                (&s, &of_load),
                open_bounds(),
            );
            let head = s.with_suffix(|log| (log.head(), log.is_open()));
            if whose == "its own" {
                let certified = held.first().map_or(0, |&(_, end)| end);
                let chain = [
                    Suffix {
                        certified,
                        ..predecessor
                    },
                    suffix(session, 3, 3, 7),
                ];
                let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
                assert_eq!(opened, Ok((Ancestry::new(&chain).unwrap(), true)), "{row}");
                assert_eq!(head, Ok((3, true)), "{row}");
                continue;
            }
            assert_eq!(opened.map(drop), Err(WriteRefused::Tenure), "{row}");
            assert_eq!((spent, state()), (false, before), "{row}: no request");
            assert_eq!(head, Ok((0, false)), "{row}: the log stays unplaced");
        }
    }
}

/// One opening as [`spent_open`] runs it, whose first store request, the certification write where `ends` names an
/// end to raise, meets `arm`: the result with its read dropped, the opening's decision, and the stored ancestry if
/// the record's version moved.
fn spent_decision(
    record: ShardRecord,
    (attached, layout): (u64, Layout),
    (ends, arm): (&[(u64, u64)], Option<crate::storage::store::sim::Arm>),
) -> (
    Result<bool, WriteRefused>,
    bool,
    Option<crate::failover::records::Ancestry>,
) {
    let s = suffix_storage();
    s.set_attached_pair((shard(), attached)).unwrap();
    s.set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    let store = Shared::new();
    crate::storage::store_tests::seed_shard(&store, record);
    let own = Target {
        attempts: record.attempts,
        ..own()
    };
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION + 2), layout, record.checkpoint);
    let current = read(&mut host);
    let version = current.version();
    if let Some(arm) = arm {
        store.schedule(arm);
    }
    let (opened, spent) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (current, own),
        (&s, ends),
        open_bounds(),
    );
    let stored = read(&mut client(&store));
    let moved = (stored.version() != version).then(|| stored.value().ancestry);
    (opened.map(|(_, opened)| opened), spent, moved)
}

/// The opening returns its decision that the record leaves no LSN for a suffix of the tenure beside its result. The
/// decision reads `true` beside `Spent` and beside a certification write that the store refused or left
/// unanswered, with or without the commit. It reads `false` beside a tenure, a layout and a manifest refusal over
/// the same exhausted record, and beside an opening over a record with one LSN left.
#[test]
fn the_opening_returns_its_spent_decision_beside_a_failed_certification_and_false_ahead_of_its_checks()
 {
    use crate::failover::records::Ancestry;
    use crate::storage::LSN_LIMIT;
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Refusal, StoreError};
    let session = SESSION + 2;
    let end = LSN_LIMIT + 1;
    let uncertified = Ancestry::new(&[suffix(SESSION, end - 4, end - 2, end)]).unwrap();
    let certified = Ancestry::new(&[suffix(SESSION, end - 4, end, end)]).unwrap();
    let behind = ShardRecord {
        attempts: 2,
        checkpoint: Some(prior()),
        cut: end - 4,
        ancestry: uncertified,
        ..record()
    };
    let loaded = *suffix_set(2).layout();
    let ends = [(SESSION, end)];
    let unsent = WriteRefused::Store(StoreError::Refused(Refusal::Unsent));
    let unknown = WriteRefused::Store(StoreError::Unknown);
    for (arm, result, moved) in [
        (None, WriteRefused::Spent, Some(certified)),
        (Some(Arm::Unsent), unsent, None),
        (
            Some(Arm::Timeout { commit: true }),
            unknown,
            Some(certified),
        ),
        (Some(Arm::Timeout { commit: false }), unknown, None),
    ] {
        let opened = spent_decision(behind, (session, loaded), (&ends, arm));
        assert_eq!(
            opened,
            (Err(result), true, moved),
            "{arm:?}: the decision stands beside the certification's result"
        );
    }
    let wider = Layout {
        units: loaded.units + 1,
        ..loaded
    };
    let past = ShardRecord {
        checkpoint: Some(named(loaded.slots, 0)),
        ..behind
    };
    for (record, tenure, refusal) in [
        (behind, (session + 2, loaded), WriteRefused::Tenure),
        (behind, (session, wider), WriteRefused::Layout),
        (past, (session, loaded), WriteRefused::Manifest),
    ] {
        let opened = spent_decision(record, tenure, (&ends, None));
        assert_eq!(
            opened,
            (Err(refusal), false, None),
            "{refusal:?}: a record that failed a check gives no decision"
        );
    }
    let one_left = ShardRecord {
        cut: LSN_LIMIT,
        ancestry: Ancestry::new(&[]).unwrap(),
        ..behind
    };
    let opened = spent_decision(one_left, (session, loaded), (&[], None));
    assert_eq!((opened.0, opened.1), (Ok(true), false), "one LSN left");
}

#[test]
fn an_own_suffix_that_ends_at_the_last_lsn_opens_past_the_spent_check() {
    use crate::storage::LSN_LIMIT;
    let atomic = crate::storage::device::BlockWrite::Atomic;
    let session = SESSION + 2;
    let layout = *suffix_set(2).layout();
    let mine = suffix(session, LSN_LIMIT - 3, LSN_LIMIT - 3, LSN_LIMIT + 1);
    let s = suffix_storage();
    s.set_attached_pair((shard(), session)).unwrap();
    s.set_block_write(atomic).unwrap();
    let (store, mut host, own) = tenure(2, &[mine]);
    let mut possible = PossiblyNamed::new((shard(), session), layout, Some(prior()));
    let current = read(&mut host);
    let requests = store.0.borrow().requests(&Key::Shard(shard()));
    let opened = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (current, own),
        (&s, &[]),
        open_bounds(),
    )
    .0;
    let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
    let sent = store.0.borrow().requests(&Key::Shard(shard())) - requests;
    let chain = crate::failover::records::Ancestry::new(&[mine]).unwrap();
    assert_eq!((opened, sent), (Ok((chain, true)), 0));
    assert_eq!(s.with_suffix(|log| log.recorded()), Ok(mine));
}

#[test]
fn open_suffix_over_a_storage_with_no_verdict_sends_no_request_and_leaves_the_record_and_the_log() {
    let atomic = crate::storage::device::BlockWrite::Atomic;
    let predecessor = suffix(SESSION, 0, 0, 10);
    let session = SESSION + 2;
    for verdict in [None, Some(atomic)] {
        let s = suffix_storage();
        s.set_attached_pair((shard(), session)).unwrap();
        if let Some(write) = verdict {
            s.set_block_write(write).unwrap();
        }
        assert_eq!(s.block_write(), verdict);
        let (store, mut host, own) = tenure(2, &[predecessor]);
        let layout = *suffix_set(2).layout();
        let mut possible = PossiblyNamed::new((shard(), session), layout, Some(prior()));
        let current = read(&mut host);
        let before = (
            *current.value(),
            store.0.borrow().requests(&Key::Shard(shard())),
        );
        let (returned, opened) = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current, own),
            (&s, &[(predecessor.session, 4)]),
            open_bounds(),
        )
        .0
        .expect("the open returns a read under either verdict");
        let requests = store.0.borrow().requests(&Key::Shard(shard()));
        let recorded = s.with_suffix(|log| log.recorded());
        if verdict.is_none() {
            assert!(!opened);
            assert_eq!(*returned.value(), before.0);
            assert_eq!(requests, before.1, "no certify and no reserve request");
            assert_eq!(
                *read(&mut host).value(),
                before.0,
                "the record is unchanged"
            );
            assert_eq!(recorded, Ok(suffix(0, 0, 0, 0)));
        } else {
            assert!(opened, "with a verdict stored the same call opens the log");
            let mine = suffix(session, 10, 10, 14);
            assert_eq!(
                returned.value().ancestry.as_slice(),
                &[suffix(SESSION, 0, 4, 10), mine],
                "the call certifies the earlier attempt's suffix and reserves its own"
            );
            assert_ne!(
                requests, before.1,
                "the certify and the reserve reach the store"
            );
            assert_eq!(recorded, Ok(mine));
        }
    }
}

/// A reader holds at most `WINDOWS` windows from a read's issue until every destination applied the window: with
/// every window decoded but no destination job run, it issues no read even with none outstanding, and it resumes once
/// the destination jobs ran.
#[test]
fn a_reader_issues_no_read_while_it_holds_its_window_cap() {
    let entries = entries(41 * 64 * (WINDOWS + 4));
    let (layout, ck, bytes) = slot_image(&entries, false);
    let mut reader = slot_reader(&layout, ck, load_limits(entries.len()), 4);
    let mut issued = 0;
    while let Some(range) = reader.next_read() {
        issued += 1;
        let start = range.start() as usize;
        let job = reader
            .completed(
                range,
                bytes[start..start + range.byte_len() as usize].to_vec(),
            )
            .job();
        reader.decode().landed(run(job.expect("a slot read")));
    }
    assert_eq!(issued, WINDOWS, "the cap stops reads with none outstanding");
    assert!(!reader.done());
    settle(reader.decode(), None);
    assert!(
        reader.next_read().is_some(),
        "reads resume once the windows are applied"
    );
}

/// The reader session of the suffix cases: generation 3, above every suffix session `(3 << 32) | 2·level`.
pub(crate) const SUFFIX_READER: u64 = (3 << 32) | 8;

/// A slot of `entries` beside an ancestry of suffixes, level `k` writing `levels[k]` from the previous level's end
/// under session `(3 << 32) | 2·(k + 1)`, on one prefix image whose delta region holds two spare blocks: the layout,
/// the named checkpoint, the cut, the ancestry and the image. A block of `torn` LSNs has its last payload byte flipped,
/// and the last level certifies only its start when `uncertified`.
pub(crate) fn suffix_image(
    entries: &[CaptureEntry],
    levels: &[Vec<Record>],
    holes: (&[u64], bool),
) -> (Layout, NamedCheckpoint, Vec<Suffix>, Vec<u8>) {
    suffix_image_at(entries, levels, holes, (0, false))
}

/// [`suffix_image`] with the first level starting at LSN `from`, so the blocks wrap the region when `from` is near its
/// end, and with the slot torn in its last unit when `slot_tear`. A torn block LSN counts from `from`.
pub(crate) fn suffix_image_at(
    entries: &[CaptureEntry],
    levels: &[Vec<Record>],
    (torn, uncertified): (&[u64], bool),
    (from, slot_tear): (u64, bool),
) -> (Layout, NamedCheckpoint, Vec<Suffix>, Vec<u8>) {
    use crate::storage::recovery::delta::Block;
    let (mut blocks, mut ancestry) = (Vec::new(), Vec::new());
    for (level, records) in levels.iter().enumerate() {
        let session = (3 << 32) | (2 * level as u64 + 2);
        let start = from + blocks.len() as u64;
        let first = Block {
            shard: shard(),
            session,
            lsn: start,
        };
        blocks.extend(crate::storage::recovery::delta_tests::packed_as(
            first, records,
        ));
        let end = from + blocks.len() as u64;
        let last = uncertified && level + 1 == levels.len();
        ancestry.push(Suffix {
            session,
            start,
            certified: if last { start } else { end },
            end,
        });
    }
    let (slot_image_layout, ck, slot_bytes) = slot_image(entries, slot_tear);
    let region = blocks.len() as u64 + 2;
    let layout = Layout {
        units: slot_image_layout.units + region,
        ..slot_image_layout
    };
    let mut bytes = slot_bytes;
    bytes.resize(layout.units as usize * IO_UNIT, 0xEE);
    for (lsn, block) in (from..).zip(blocks.iter_mut()) {
        if torn.contains(&(lsn - from)) {
            block[UNIT_LEN - 1] ^= 1;
        }
        let at = (slot_image_layout.units + lsn % region) as usize * IO_UNIT;
        bytes[at..at + IO_UNIT].copy_from_slice(&block[..]);
    }
    (layout, ck, ancestry, bytes)
}

/// A suffix entry of serial `serial` over a checkpoint of `count` entries built by [`entries`]: a fresh key, slot
/// and unit past the checkpoint's, or by `kind` a checkpoint entry `of`'s slot, unit or key, a slot past the count of
/// `limits` or a unit past its payload area.
pub(crate) fn suffix_entry(
    serial: usize,
    count: usize,
    kind: u64,
    of: usize,
    limits: &LoadLimits,
) -> CaptureEntry {
    let fresh = count + serial;
    let mut made = entry(fresh, 4, 8 * fresh as u64);
    made.key[16..24].copy_from_slice(&(serial as u64).to_le_bytes());
    let base = entry(of, 2, 8 * of as u64);
    match kind {
        0 => made.allocation = (of as u64) << 32 | 4,
        1 => made.extents = base.extents,
        2 => made.key = base.key,
        3 => made.allocation = (limits.slot_count as u64 + 3) << 32 | 4,
        4 => {
            made.extents = vec![
                ExtentLocator::new(limits.payload_end + 1, 1)
                    .unwrap()
                    .bits(),
            ]
        }
        _ => {}
    }
    made
}

/// Random suffix levels over a checkpoint of `count` entries: inserts of fresh entries and of entries that reuse a
/// checkpoint entry's slot, unit or key, or that leave the limits, REMOVEs and REPLACEs of checkpoint entries and of
/// earlier inserts, and pairs of one level's inserts on one unit.
pub(crate) fn suffix_levels(
    rng: &mut SplitMix64,
    count: usize,
    limits: &LoadLimits,
) -> Vec<Vec<Record>> {
    use crate::storage::recovery::delta::{Cause, identity_of};
    let mut serial = 0;
    let mut inserted: Vec<CaptureEntry> = Vec::new();
    (0..1 + rng.below(3))
        .map(|_| {
            (0..rng.below(24))
                .map(|_| {
                    serial += 1;
                    let of = rng.below(count as u64) as usize;
                    let kind = rng.below(12);
                    let made = suffix_entry(serial, count, kind, of, limits);
                    let record = match rng.below(6) {
                        0 => Record::Remove {
                            identity: identity_of(&entry(of, 2, 8 * of as u64)),
                            cause: Cause::Evict,
                        },
                        1 if !inserted.is_empty() => Record::Remove {
                            identity: identity_of(
                                &inserted[rng.below(inserted.len() as u64) as usize],
                            ),
                            cause: Cause::Invalidate,
                        },
                        2 => Record::Replace {
                            old: identity_of(&entry(of, 2, 8 * of as u64)),
                            cause: Cause::Invalidate,
                            new: suffix_entry(serial, count, 1, of, limits),
                        },
                        3 if !inserted.is_empty() => {
                            let mut twin = made.clone();
                            twin.extents = inserted[inserted.len() - 1].extents.clone();
                            Record::Insert(twin)
                        }
                        _ => Record::Insert(made),
                    };
                    if let Record::Insert(entry) | Record::Replace { new: entry, .. } = &record {
                        inserted.push(entry.clone());
                    }
                    record
                })
                .collect()
        })
        .collect()
}

/// The batch replay of the suffixes on `bytes` over `entries`, as the reader names them.
pub(crate) fn batch_replay(
    limits: (&Layout, &LoadLimits),
    entries: &[CaptureEntry],
    ancestry: &[Suffix],
    bytes: &[u8],
) -> crate::storage::recovery::delta_replay_oracle::SuffixLoad {
    batch_replay_from(limits, entries, (0, ancestry), bytes)
}

/// [`batch_replay`] from the cut `cut`.
pub(crate) fn batch_replay_from(
    (layout, limits): (&Layout, &LoadLimits),
    entries: &[CaptureEntry],
    (cut, ancestry): (u64, &[Suffix]),
    bytes: &[u8],
) -> crate::storage::recovery::delta_replay_oracle::SuffixLoad {
    let region = crate::storage::recovery::delta::blocks(layout);
    let first = layout.units - region;
    crate::storage::recovery::delta_replay_oracle::replay(
        (Crc32c::detect(), shard(), SUFFIX_READER),
        (layout, limits),
        entries.to_vec(),
        cut,
        ancestry,
        |lsn, unit| {
            let at = (first + lsn % region) as usize * IO_UNIT;
            unit.copy_from_slice(&bytes[at..at + IO_UNIT]);
            true
        },
    )
    .expect("valid limits")
}

/// A reader of `ck` and `ancestry` from cut 0 under `layout` and `limits` over `shards` destinations, for the suffix
/// reader session.
pub(crate) fn suffix_reader(
    layout: &Layout,
    (ck, ancestry): (NamedCheckpoint, &[Suffix]),
    limits: LoadLimits,
    routing: (KeyHasher, usize),
) -> SlotReader {
    suffix_reader_from(layout, (ck, 0, ancestry), limits, routing)
}

/// [`suffix_reader`] from the cut `cut`.
pub(crate) fn suffix_reader_from(
    layout: &Layout,
    (ck, cut, ancestry): (NamedCheckpoint, u64, &[Suffix]),
    limits: LoadLimits,
    routing: (KeyHasher, usize),
) -> SlotReader {
    SlotReader::new(
        Crc32c::detect(),
        layout,
        shard(),
        (ck, cut, ancestry),
        SUFFIX_READER,
        (limits, &EngineBudget::unlimited()),
        routing,
    )
    .unwrap()
}

/// Whether `range` lies inside one `READ_LEN`-aligned window.
fn in_one_window(range: DeviceRange) -> bool {
    range.start() / READ_LEN == (range.start() + u64::from(range.byte_len()) - 1) / READ_LEN
}

/// A slot and an ancestry of one to three suffixes, loaded through a reader over one, four or sixteen destinations in
/// random read and job orders, get the verdict of the guard over the checkpoint and, once it passes, of the batch
/// replay of the suffixes over the checkpoint followed by the batch guard over its live entries: the same final
/// entries, the same report of the suffix's entries, and the counts of checkpoint entries the suffix superseded and of
/// checkpoint entries both paths withhold for a session the reader does not admit. The cases reach such entries,
/// exclusion and supersession of checkpoint entries, withheld pairs, damage and tails, every rule the final set can
/// fail, a slot torn in its last unit beside a suffix that changes its kept entries, suffixes that wrap the delta region
/// and a cut inside a suffix. The reader issues its suffix reads first, each inside one window and the delta region.
#[test]
fn a_slot_and_suffix_stream_equals_batch_replay_and_guard() {
    use crate::storage::recovery::checkpoint::KEEP_SUPERSEDED;
    let mut rng = SplitMix64::new(0x1445B);
    let (mut refusals, mut reach, mut keep_superseded) =
        (std::collections::BTreeSet::new(), [0; 10], false);
    for case in 0..300 {
        let (mut entries, mut limits) = match case % 3 {
            0 => generated(&mut rng),
            _ => {
                let count = 1 + rng.below(1500) as usize;
                (entries(count), load_limits(count))
            }
        };
        if case % 5 == 0 {
            // A checkpoint entry of generation 0, which the suffix reader does not admit.
            let at = case as usize % entries.len();
            entries[at].session = 2;
        }
        let count = entries.len();
        limits.slot_count = 2 * count + 1200;
        limits.payload_end = 8 * limits.slot_count as u64;
        match rng.below(4) {
            0 => limits.n_max = count + rng.below(4) as usize,
            1 => {
                limits.reserve_units = limits.payload_end - rows(&entries) - rng.below(8);
                limits.n_max = limits.slot_count;
            }
            _ => limits.n_max = limits.slot_count,
        }
        let mut levels = suffix_levels(&mut rng, count, &limits);
        if case % 4 == 2 {
            // A level of several blocks, so a cut can fall inside it.
            let fresh = (1000..1080).map(|serial| suffix_entry(serial, count, 5, 0, &limits));
            levels[0].extend(fresh.map(Record::Insert));
        }
        let blocks: usize = levels.iter().map(Vec::len).sum::<usize>().div_ceil(20);
        let mut torn: Vec<u64> = (0..rng.below(2))
            .map(|_| rng.below(blocks.max(1) as u64))
            .collect();
        let uncertified = rng.below(4) == 0;
        torn.extend(uncertified.then(|| blocks.saturating_sub(1) as u64));
        let (from, slot_tear) = (rng.below(64), case % 7 == 3);
        let (layout, ck, ancestry, bytes) =
            suffix_image_at(&entries, &levels, (&torn, uncertified), (from, slot_tear));
        let end = ancestry.last().map_or(from, |suffix| suffix.end);
        let cut = match rng.below(2) {
            0 => from + rng.below(end - from + 1),
            _ => 0,
        };
        let region = crate::storage::recovery::delta::blocks(&layout);
        let shards = [1, 4, 16][rng.below(3) as usize];
        let mut reader = suffix_reader_from(&layout, (ck, cut, &ancestry), limits, routing(shards));
        let mut picks = SplitMix64::new(case);
        let issued = drive(&mut reader, &bytes, |len| picks.below(len as u64) as usize);
        let delta =
            (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
        let mut first_issues: Vec<DeviceRange> = Vec::new();
        for (range, _) in &issued {
            if !first_issues.contains(range) {
                first_issues.push(*range);
            }
        }
        let suffix_reads = first_issues
            .iter()
            .take_while(|range| range.start() >= delta)
            .count();
        assert!(
            issued.iter().all(|(range, _)| in_one_window(*range))
                && first_issues[suffix_reads..]
                    .iter()
                    .all(|range| range.start() < delta),
            "case {case}: the first issue of each suffix read leads and every read lies in one window"
        );
        let slot = reader.finish().expect("no helper failed");
        // A torn last unit loses only its own entries; when no entry's rows cross into it, the decoded rows are exactly
        // the kept entries' and the oracle runs over them.
        let last = units(rows(&entries)) as usize - 1;
        let entries = match slot_tear {
            true => outside(&entries, last),
            false => entries,
        };
        match slot_tear {
            true => assert_eq!(
                slot.damage.as_ref().map(|damage| &damage.failed[..]),
                Some(&[last as u32][..])
            ),
            false => assert_eq!(slot.damage, None, "case {case}"),
        }
        if slot_tear && rows(&entries) != (last as u64 - 1) * crate::failover::records::UNIT_ENTRIES
        {
            continue;
        }
        let base = guarded_load(entries.clone(), limits, &EngineBudget::unlimited());
        if let GuardedLoad::Cold { refusal, .. } = base {
            assert_eq!(
                slot.verdict,
                Err(refusal),
                "case {case}: the checkpoint's refusal leads"
            );
            continue;
        }
        let batch = batch_replay_from((&layout, &limits), &entries, (cut, &ancestry), &bytes);
        let guarded = guarded_load(batch.entries.clone(), limits, &EngineBudget::unlimited());
        let expected = canon(match guarded {
            GuardedLoad::Cold {
                entries,
                refusal: LoadRefusal::Units,
            } => {
                refusals.insert("Units".to_string());
                GuardedLoad::Warm(entries)
            }
            guarded => guarded,
        });
        if let GuardedLoad::Cold { refusal, .. } = &expected {
            refusals.insert(format!("{refusal:?}"));
        }
        assert_eq!(slot.load(), expected, "case {case}");
        let identities: Vec<_> = entries
            .iter()
            .map(crate::storage::recovery::delta::identity_of)
            .collect();
        let mut report = batch.report.clone();
        report.superseded.retain(|id| !identities.contains(id));
        report.withheld.retain(|id| !identities.contains(id));
        let superseded = batch.report.superseded.len() - report.superseded.len();
        let withheld = batch.report.withheld.len() - report.withheld.len();
        assert_eq!(
            (&slot.suffix, slot.slot_superseded, slot.slot_withheld),
            (&report.counted(), superseded as u64, withheld as u64),
            "case {case}"
        );
        let excluded = identities
            .iter()
            .filter(|id| report.excluded.contains(id))
            .count();
        for (at, reached) in [
            withheld > 0,
            superseded > 0,
            excluded > 0,
            !report.withheld.is_empty(),
            !report.damage.is_empty(),
            !report.tails.is_empty(),
            matches!(expected, GuardedLoad::Warm(_)) && !levels.iter().all(Vec::is_empty),
            slot_tear && superseded + excluded > 0,
            from % region + (end - from) > region,
            ancestry
                .iter()
                .any(|suffix| suffix.start < cut && cut < suffix.end),
        ]
        .into_iter()
        .enumerate()
        {
            reach[at] += usize::from(reached);
        }
        if superseded > 0 && !keep_superseded {
            KEEP_SUPERSEDED.with(|cell| cell.set(true));
            let mut reader =
                suffix_reader_from(&layout, (ck, cut, &ancestry), limits, routing(shards));
            drive(&mut reader, &bytes, |_| 0);
            keep_superseded = reader.finish().unwrap().load() != expected;
            KEEP_SUPERSEDED.with(|cell| cell.set(false));
        }
    }
    assert!(
        reach.iter().all(|&count| count > 0),
        "every case kind is reached: {reach:?}"
    );
    for refusal in ["Entries", "Units"] {
        assert!(
            refusals.contains(refusal),
            "no final set fails the batch guard's {refusal}: {refusals:?}"
        );
    }
    assert!(
        keep_superseded,
        "control: a seal that keeps superseded checkpoint entries loads another set than the batch replay"
    );
}

/// An index of `shards` enabled shards, whose key routes a load's destinations follow.
fn index_of(shards: usize) -> ValidatedIndex {
    let storage = crate::storage::StorageConfig {
        page_size: 4096,
        engine_budget: usize::MAX,
        body_cap: 3000,
        metadata_cap: Some(64),
        lease_limit: 8,
        object_rights: 8,
        reader_limit: 2,
        volume: crate::storage::test_volume(2 * 4096, 8),
    }
    .validate()
    .unwrap();
    let (limits, fills) = (vec![8; shards], vec![0; shards]);
    crate::index::IndexConfig {
        shards: crate::index::ShardLimits::Explicit(&limits),
        load: crate::index::Ratio {
            numerator: 1,
            denominator: 2,
        },
        overflow: crate::index::Ratio {
            numerator: 1,
            denominator: 4,
        },
        depth: 1,
        batch_max: 4,
        fills: &fills,
    }
    .validate(&storage)
    .unwrap()
}

/// Each destination of a slot and suffix load holds exactly the entries whose fingerprint the index routes to its
/// shard, the slot's in unit order and then the suffix's, and every read and job order gives the same destinations.
#[test]
fn entries_reach_their_shard_in_unit_order_whatever_the_job_order() {
    let count = 41 * 64 * 3;
    // One to three extents per entry inside its 8-unit stride, so some entries cross a unit and a window edge and reach
    // their destination as stitched chunks.
    let mut entries = entries(count);
    for (at, entry) in entries.iter_mut().enumerate() {
        entry.extents = (0..1 + at as u64 % 3)
            .map(|extent| {
                ExtentLocator::new(8 * at as u64 + extent, 1)
                    .unwrap()
                    .bits()
            })
            .collect();
    }
    let mut limits = load_limits(count);
    limits.slot_count = 2 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let inserts: Vec<Record> = (1..200)
        .map(|serial| Record::Insert(suffix_entry(serial, count, 5, 0, &limits)))
        .collect();
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &[inserts], (&[], false));
    let (hasher, index) = (routing(4).0, index_of(4));
    let mut first = None;
    for seed in 0..8 {
        let mut rng = SplitMix64::new(seed);
        let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
        drive(&mut reader, &bytes, |len| rng.below(len as u64) as usize);
        let slot = reader.finish().unwrap();
        assert_eq!(slot.verdict, Ok(()));
        for (dest, chunks) in slot.shards.iter().enumerate() {
            let mut words = [0; crate::index::LANES];
            let held: Vec<(CaptureEntry, u64)> = chunks.iter().flat_map(Chunk::captured).collect();
            for (entry, print) in &held {
                hasher.fingerprints(std::slice::from_ref(&entry.key), &mut words);
                let routed = hasher
                    .reroute_unpaid(*print, &index)
                    .map(|route| route.position());
                assert_eq!(
                    (words[0], routed),
                    (*print, Some(dest)),
                    "an entry reaches its own shard"
                );
            }
            assert!(
                held.windows(2)
                    .all(|pair| pair[0].0.allocation < pair[1].0.allocation),
                "destination {dest} holds the slot's entries in unit order, then the suffix's"
            );
        }
        let held: usize = slot.shards.iter().flatten().map(Chunk::len).sum();
        assert_eq!(held, count + 199);
        let shards = first.get_or_insert_with(|| slot.shards.clone());
        assert_eq!(&slot.shards, shards, "seed {seed}");
    }
}

/// Densest-record suffixes of one-extent INSERTs, of REMOVEs and of wide INSERTs: the dense suffix fills its blocks
/// with one level of records over `count` fresh slots.
pub(crate) fn dense_levels(kind: u64, count: usize, limits: &LoadLimits) -> Vec<Vec<Record>> {
    use crate::storage::recovery::delta::{Cause, identity_of};
    let records = (1..1 + 2 * count)
        .map(|serial| {
            let mut made = suffix_entry(serial, count, 5, 0, limits);
            match kind {
                0 => Record::Insert(made),
                1 => Record::Remove {
                    identity: identity_of(&made),
                    cause: Cause::Evict,
                },
                _ => {
                    let start = 8 * (count + serial) as u64;
                    made.extents = (0..7)
                        .map(|at| ExtentLocator::new(start + at, 1).unwrap().bits())
                        .collect();
                    Record::Insert(made)
                }
            }
        })
        .collect();
    vec![records]
}

/// A slot and a suffix of the densest records, one-extent INSERTs, REMOVEs or wide INSERTs, load within the bytes the
/// reader charges for the decode and the replay, and a budget one byte below that charge refuses the reader `Memory`.
#[test]
fn the_suffix_charge_covers_a_dense_suffix_and_a_short_budget_refuses_memory() {
    let count = 41 * 64 * 2;
    let mut entries = entries(count);
    // An entry the reader does not admit, so seals withhold it beside the patch's drops.
    entries[count / 2].session = 2;
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let mut rng = SplitMix64::new(0x1445B);
    for (kind, shards) in (0..3).flat_map(|kind| [(kind, 4), (kind, 64)]) {
        let levels = dense_levels(kind, count, &limits);
        let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
        let blocks = ancestry[0].end;
        let charge = SlotDecode::bytes(
            (ck.units, layout.slot_units),
            &limits,
            shards,
            (WINDOWS, READ_LEN as usize),
        )
        .unwrap()
            + replayed_bytes(blocks, 1, &limits);
        let reader = |budget: &EngineBudget| {
            SlotReader::new(
                Crc32c::detect(),
                &layout,
                shard(),
                (ck, 0, &ancestry),
                SUFFIX_READER,
                (limits, budget),
                routing(shards),
            )
        };
        assert!(
            matches!(
                reader(&EngineBudget::new(charge - 1)),
                Err(ReaderRefusal::Memory)
            ),
            "kind {kind}: a budget one byte short of the decode and replay"
        );
        // The peak is compared with the charge of only the slot windows the slot spans, so the unreached windows of
        // the reader's charge leave no room for a replay undercharge.
        let first = layout.prefix_unit(ck.slot, 0).unwrap() * IO_UNIT as u64;
        let end = first + u64::from(ck.units) * IO_UNIT as u64;
        let held = ((end - 1) / READ_LEN - first / READ_LEN + 1) as usize;
        assert!(held < WINDOWS, "the slot spans {held} windows");
        let reached = SlotDecode::bytes(
            (ck.units, layout.slot_units),
            &limits,
            shards,
            (held, READ_LEN as usize),
        )
        .unwrap()
            + replayed_bytes(blocks, 1, &limits);
        // In order, the replay lands before any slot window; at random, between them; with destination jobs held
        // until every read landed, after every slot window, which then reach their seals unclassified.
        // Schedule 3 flips another byte of the suffix's last block on each issue of its read.
        let region = crate::storage::recovery::delta::blocks(&layout);
        let last = ancestry[0].end - 1;
        let torn = ((layout.units - region + last % region) * IO_UNIT as u64) as usize;
        let mut capped = 0;
        let bare = {
            let live = crate::instrument::live_bytes();
            crate::instrument::reset_peak();
            let mut reader = suffix_reader(&layout, (ck, &[]), limits, routing(shards));
            drive_to_the_cap(&mut reader, &bytes);
            drop(reader.finish().unwrap());
            crate::instrument::peak_bytes().wrapping_sub(live)
        };
        for schedule in 0..4 {
            let live = crate::instrument::live_bytes();
            crate::instrument::reset_peak();
            let mut reader = reader(&EngineBudget::new(charge)).unwrap();
            let mut issues = 0;
            match schedule {
                0 => drop(drive(&mut reader, &bytes, |_| 0)),
                1 => drop(drive(&mut reader, &bytes, |len| {
                    rng.below(len as u64) as usize
                })),
                2 => drop(drive_to_the_cap(&mut reader, &bytes)),
                _ => issues = drive_torn(&mut reader, &bytes, torn),
            }
            let slot = reader.finish().unwrap();
            let peak = crate::instrument::peak_bytes().wrapping_sub(live);
            let what = format!("kind {kind}, {shards} shards, schedule {schedule}");
            assert_eq!(
                (slot.verdict, slot.damage, slot.slot_withheld),
                (Ok(()), None, 1),
                "{what}"
            );
            let unread = match schedule {
                3 => vec![last],
                _ => Vec::new(),
            };
            assert_eq!(
                (issues, slot.suffix.missed as usize, slot.suffix.unread),
                (2 * unread.len(), unread.len(), unread),
                "{what}"
            );
            assert!(
                peak <= reached,
                "{what}: peak {peak} within the charge {reached} of the windows the slot spans"
            );
            assert!(
                peak <= bare + replayed_bytes(blocks, 1, &limits),
                "{what}: peak {peak} within the replay's charge above the slot's own peak {bare}"
            );
            match schedule {
                2 => capped = peak,
                3 => assert!(
                    peak <= capped + 2 * READ_LEN as usize,
                    "{what}: peak {peak} within the peak {capped} of the whole suffix and two issues of the torn read"
                ),
                _ => {}
            }
        }
    }
}

/// A suffix that spans more reads than the reader keeps outstanding never takes it past [`READ_DEPTH`] reads, suffix
/// and slot reads together.
#[test]
fn a_reader_keeps_its_read_depth_across_suffix_and_slot_reads() {
    let count = 41 * 64 * 10;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(0, count, &limits);
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let issued = drive(&mut reader, &bytes, |len| len - 1);
    let suffix_reads = issued
        .iter()
        .filter(|(range, _)| range.start() >= delta)
        .count();
    assert!(
        suffix_reads > READ_DEPTH,
        "the suffix spans {suffix_reads} reads"
    );
    assert!(
        issued
            .iter()
            .all(|&(_, outstanding)| outstanding <= READ_DEPTH),
        "at most {READ_DEPTH} reads are outstanding"
    );
    assert!(
        issued.iter().all(|(range, _)| in_one_window(*range)),
        "every suffix and slot read lies in one window"
    );
    assert_eq!(reader.finish().unwrap().verdict, Ok(()));
}

/// A suffix read that completes short holds one whole block and half of the next: the whole block replays, and every
/// later block of that read is unread, so the load is not installable.
#[test]
fn a_short_suffix_read_leaves_the_blocks_past_its_whole_units_unread() {
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(0, count, &limits);
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let first = reader.next_read().expect("the first suffix read");
    let blocks = u64::from(first.byte_len()) / IO_UNIT as u64;
    assert!(blocks > 1, "the first suffix read spans {blocks} blocks");
    let start = first.start() as usize;
    reader.complete(first, &bytes[start..start + IO_UNIT + IO_UNIT / 2]);
    while let Some(range) = reader.next_read() {
        let start = range.start() as usize;
        reader.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    let slot = reader.load();
    let lsn = ancestry[0].start;
    assert_eq!(
        slot.suffix.unread,
        (lsn + 1..lsn + blocks).collect::<Vec<_>>()
    );
    assert!(!slot.installable());
}

/// The delta region's wrap can map two suffixes' LSNs to one device range, and a terminal names its read by range.
/// The later suffix's read of a pending range waits for the earlier read's terminal, so each terminal lands on the
/// LSNs of its own read.
#[test]
fn a_suffix_read_of_a_pending_read_s_range_waits_for_that_read_s_terminal() {
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(0, count, &limits);
    let (layout, ck, mut ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let (unit, region) = (
        IO_UNIT as u64,
        crate::storage::recovery::delta::blocks(&layout),
    );
    let delta = (layout.units - region) * unit;
    let mut probe = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let mut last = None;
    while let Some(range) = probe.next_read().filter(|range| range.start() >= delta) {
        last = Some(range);
        let start = range.start() as usize;
        probe.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    let last = last.expect("the suffix issues a read");
    let blocks = u64::from(last.byte_len()) / unit;
    let earlier = *ancestry.last().expect("one suffix");
    let lsn = earlier.end - blocks;
    assert_eq!(
        (last.start() - delta) / unit,
        lsn % region,
        "the last read ends the suffix"
    );
    // Shifting the last read's LSNs by `region` makes the later suffix read the same device range.
    ancestry.push(Suffix {
        session: earlier.session + 2,
        start: lsn + region,
        certified: lsn + region,
        end: lsn + region + blocks,
    });
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    loop {
        let range = reader.next_read().expect("the earlier suffix's reads");
        if range == last {
            break;
        }
        let start = range.start() as usize;
        reader.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    for _ in 0..WINDOWS {
        assert_eq!(
            reader.next_read(),
            None,
            "the later suffix's read of {last:?} waits while the earlier read of it is pending"
        );
    }
    reader.fail_read(last);
    assert_eq!(
        reader.next_read(),
        Some(last),
        "the later suffix reads the range once the earlier read ended"
    );
    let beside = reader.next_read();
    let beside = beside.expect(
        "the waits held no window, so a further read issues beside the later suffix's read",
    );
    for range in [last, beside] {
        let start = range.start() as usize;
        reader.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    while let Some(range) = reader.next_read() {
        let start = range.start() as usize;
        reader.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    let slot = reader.load();
    assert_eq!(
        slot.suffix.unread,
        (lsn..earlier.end).collect::<Vec<_>>(),
        "the failed terminal lands on the earlier suffix's LSNs"
    );
    assert!(!slot.installable());
}

#[test]
fn a_suffix_read_of_a_pending_range_waits_through_the_terminals_of_every_other_pending_suffix_read()
{
    let count = 600;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let mut levels = dense_levels(0, count, &limits);
    let half = levels[0].len() / 2;
    let second = levels[0].split_off(half);
    levels.push(second);
    let (layout, ck, mut ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let (unit, region) = (
        IO_UNIT as u64,
        crate::storage::recovery::delta::blocks(&layout),
    );
    let delta = (layout.units - region) * unit;
    let read = |range: DeviceRange| {
        let start = range.start() as usize;
        &bytes[start..start + range.byte_len() as usize]
    };
    let mut probe = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let mut issued = Vec::new();
    while let Some(range) = probe.next_read().filter(|range| range.start() >= delta) {
        issued.push(range);
        probe.complete(range, read(range));
    }
    assert!(
        (2..READ_DEPTH).contains(&issued.len()),
        "premise: the two suffixes issue two reads or more and fewer than the depth: {issued:?}"
    );
    let last = *ancestry.last().unwrap();
    let aliased = *issued.last().unwrap();
    let blocks = u64::from(aliased.byte_len()) / unit;
    let lsn = last.end - blocks;
    assert_eq!((aliased.start() - delta) / unit, lsn % region);
    ancestry.push(Suffix {
        session: last.session + 2,
        start: lsn + region,
        certified: lsn + region,
        end: lsn + region + blocks,
    });
    let mut late_alias = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    assert!(issued.len() >= 3, "premise: three pending reads");
    for &range in &issued {
        assert_eq!(late_alias.next_read(), Some(range));
    }
    assert_eq!(late_alias.next_read(), None, "the match is last");
    late_alias.complete(issued[0], read(issued[0]));
    assert_eq!(late_alias.next_read(), None, "the match moved to the front");
    late_alias.complete(aliased, read(aliased));
    assert_eq!(
        late_alias.next_read(),
        Some(aliased),
        "another read is pending"
    );
    ancestry.pop();

    let aliased = issued[1];
    let blocks = u64::from(aliased.byte_len()) / unit;
    let block = (aliased.start() - delta) / unit;
    let lsn = (ancestry[0].start..last.end)
        .find(|lsn| lsn % region == block)
        .expect("premise: the middle read starts at an LSN of the two suffixes");
    ancestry.push(Suffix {
        session: last.session + 2,
        start: lsn + region,
        certified: lsn + region,
        end: lsn + region + blocks,
    });
    let mut amid = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    for &range in &issued {
        assert_eq!(amid.next_read(), Some(range));
    }
    assert_eq!(
        amid.next_read(),
        None,
        "the later suffix's read of {aliased:?} waits behind the middle pending read"
    );
    for (_, &other) in issued.iter().enumerate().filter(|(at, _)| *at != 1) {
        amid.complete(other, read(other));
        assert_eq!(amid.next_read(), None, "behind the terminal of {other:?}");
    }
    amid.complete(aliased, read(aliased));
    assert_eq!(
        amid.next_read(),
        Some(aliased),
        "the later suffix reads the range once the middle read ended"
    );
    ancestry.pop();

    let aliased = issued[0];
    let blocks = u64::from(aliased.byte_len()) / unit;
    let first = ancestry[0];
    assert_eq!(
        (aliased.start() - delta) / unit,
        first.start % region,
        "premise: the first read starts the first suffix"
    );
    // Shifting the first read's LSNs by `region` makes a later suffix read the same device range.
    let last = *ancestry.last().expect("two suffixes");
    ancestry.push(Suffix {
        session: last.session + 2,
        start: first.start + region,
        certified: first.start + region,
        end: first.start + region + blocks,
    });
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let pending: Vec<DeviceRange> = (0..issued.len())
        .map(|_| reader.next_read().expect("the earlier suffixes' reads"))
        .collect();
    assert_eq!(
        pending, issued,
        "premise: every read of the earlier suffixes is pending, the read of {aliased:?} issued first"
    );
    assert_eq!(
        reader.next_read(),
        None,
        "the later suffix's read of {aliased:?} waits behind {} pending reads",
        pending.len()
    );
    // Each other pending read's terminal lands, the last issued first, and the wait stands behind each.
    for &other in pending[1..].iter().rev() {
        reader.complete(other, read(other));
        assert_eq!(
            reader.next_read(),
            None,
            "behind the terminal of {other:?} the read of {aliased:?} waits for its own range's terminal"
        );
    }
    reader.fail_read(aliased);
    assert_eq!(
        reader.next_read(),
        Some(aliased),
        "the later suffix reads the range once the earlier read of it ended"
    );
    reader.complete(aliased, read(aliased));
    while let Some(range) = reader.next_read() {
        reader.complete(range, read(range));
    }
    let slot = reader.load();
    assert_eq!(
        slot.suffix.unread,
        (first.start..first.start + blocks).collect::<Vec<_>>(),
        "the failed terminal lands on the first suffix's LSNs"
    );
    assert!(!slot.installable());
}

#[test]
fn a_tail_s_later_reads_are_issued_twice_behind_the_region_s_wrap_and_one_that_differs_is_unread() {
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(0, count, &limits);
    let (_, _, probe, _) = suffix_image(&entries, &levels, (&[], true));
    let blocks = probe[0].end;
    let (region, hole) = (blocks + 2, blocks / 4);
    let from = region - blocks / 2;
    assert!(blocks >= 8 && from + hole + 1 < region, "{blocks} blocks");
    for last_whole in [false, true] {
        let torn: Vec<u64> = (hole..blocks - u64::from(last_whole)).collect();
        let (layout, ck, ancestry, bytes) =
            suffix_image_at(&entries, &levels, (&torn, true), (from, false));
        let first = layout.units - region;
        let unit_of = |place: u64| first + (from + place) % region;
        let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
        let mut issues = vec![0; blocks as usize];
        loop {
            let reads: Vec<DeviceRange> = std::iter::from_fn(|| reader.next_read()).collect();
            let jobs: Vec<_> = std::iter::from_fn(|| reader.decode().work()).collect();
            if reads.is_empty() && jobs.is_empty() {
                break;
            }
            for range in reads {
                let (start, end) = (range.start() as usize, range.end() as usize);
                let mut read = bytes[start..end].to_vec();
                for place in 0..blocks {
                    let at = unit_of(place) as usize * IO_UNIT;
                    if !(start..end).contains(&at) {
                        continue;
                    }
                    issues[place as usize] += 1;
                    if last_whole && place == blocks - 1 && issues[place as usize] == 1 {
                        read[at - start..][..IO_UNIT].fill(0x11);
                    }
                }
                if let Some(job) = reader.completed(range, read).job() {
                    reader.decode().landed(run(job));
                }
            }
            for job in jobs {
                reader.decode().landed(run(job));
            }
        }
        assert!(reader.done());
        let load = reader.finish().expect("no helper failed");
        let what = format!("last block whole {last_whole}: {issues:?}");
        let twice = issues.iter().position(|count| *count == 2);
        let twice = twice.expect("the tail's read is issued twice") as u64;
        assert!(
            twice <= hole && hole - twice < READ_LEN / IO_UNIT as u64,
            "{what}"
        );
        assert!(
            issues[..twice as usize].iter().all(|count| *count == 1),
            "{what}"
        );
        assert!(
            issues[twice as usize..].iter().all(|count| *count == 2),
            "{what}"
        );
        let holes = |holes: &[crate::storage::recovery::delta_replay::Hole]| -> Vec<u64> {
            holes.iter().map(|hole| hole.lsn - from).collect()
        };
        assert_eq!(
            (holes(&load.suffix.damage), holes(&load.suffix.tails)),
            (vec![], vec![hole]),
            "{what}"
        );
        let unread: Vec<u64> = last_whole
            .then_some(from + blocks - 1)
            .into_iter()
            .collect();
        assert_eq!(
            (&load.suffix.unread, &load.suffix.disputed),
            (&unread, &unread),
            "{what}: the last block's two reads differ where the first misread it"
        );
        assert_eq!(load.suffix.installable(), !last_whole, "{what}");
    }
}

#[test]
fn a_reread_of_a_pending_read_s_range_stays_queued_until_that_read_s_terminal() {
    use crate::storage::recovery::checkpoint::Reread;
    use crate::storage::recovery::delta::BlockHole;
    use crate::storage::recovery::delta_replay::Hole;
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(0, count, &limits);
    let (_, _, whole, _) = suffix_image(&entries, &levels, (&[], false));
    let torn = whole[0].end - 1;
    let (layout, ck, mut ancestry, bytes) = suffix_image(&entries, &levels, (&[torn], false));
    let (unit, region) = (
        IO_UNIT as u64,
        crate::storage::recovery::delta::blocks(&layout),
    );
    let delta = (layout.units - region) * unit;
    let read = |range: DeviceRange| &bytes[range.start() as usize..range.end() as usize];
    let mut probe = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let mut last = None;
    while probe.decode().pending_reread().is_none() {
        let range = probe.next_read().expect("a first read");
        last = Some(range).filter(|range| range.start() >= delta).or(last);
        probe.complete(range, read(range));
    }
    let last = last.expect("the suffix issues a read");
    let blocks = u64::from(last.byte_len()) / unit;
    let earlier = *ancestry.last().expect("one suffix");
    let lsn = earlier.end - blocks;
    assert_eq!(
        (last.start() - delta) / unit,
        lsn % region,
        "the last read ends the suffix and holds the block that fails its chunk check"
    );
    let above = lsn + region;
    ancestry.push(Suffix {
        session: earlier.session + 2,
        start: above,
        certified: above,
        end: above + blocks,
    });
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    while reader.decode().pending_reread().is_none() {
        let range = reader.next_read().expect("a first read");
        reader.complete(range, read(range));
    }
    assert_eq!(
        reader.next_read(),
        Some(last),
        "the earlier suffix's read is issued again"
    );
    let waiting = Reread::Blocks {
        lsn: above,
        count: blocks,
    };
    for _ in 0..WINDOWS {
        assert_eq!(
            reader.next_read(),
            None,
            "the later suffix's reread of {last:?}, one region above, waits while the earlier reread of it is pending"
        );
        assert_eq!(reader.decode().pending_reread(), Some(waiting));
    }
    assert!(!reader.done(), "a queued reread holds the load open");
    reader.complete(last, read(last));
    assert_eq!(
        reader.next_read(),
        Some(last),
        "the later suffix's reread is issued once the earlier reread ended"
    );
    assert_eq!(reader.decode().pending_reread(), None);
    reader.fail_read(last);
    let mut failed = 1;
    while let Some(range) = reader.next_read() {
        match range == last {
            true => {
                reader.fail_read(range);
                failed += 1;
            }
            false => reader.complete(range, read(range)),
        }
    }
    assert_eq!(
        failed, 1,
        "the later suffix's range fails on its second issue, and a range that an issue left without bytes is not issued again"
    );
    let slot = reader.load();
    let damage = Hole {
        lsn: torn,
        cause: BlockHole::Chunk,
    };
    assert_eq!(
        slot.suffix.damage,
        [damage],
        "the earlier suffix's damage stays at its LSN"
    );
    let tails: Vec<u64> = slot.suffix.tails.iter().map(|hole| hole.lsn).collect();
    let unread: Vec<u64> = (above..above + blocks).collect();
    assert_eq!(
        (tails, &slot.suffix.unread[..], slot.suffix.missed),
        (vec![above], &unread[..], blocks),
        "each failed terminal lands on the later suffix's LSNs alone"
    );
    assert!(!slot.installable());
}

/// A suffix block the device could not read is unread, so the load is not installable until a later read loads it;
/// with every block read the same load is installable.
#[test]
fn an_unread_suffix_block_leaves_the_load_uninstallable() {
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = dense_levels(0, count, &limits);
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    for fail in [true, false] {
        let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
        let mut failed = 0;
        while let Some(range) = reader.next_read() {
            let start = range.start() as usize;
            if fail && failed == 0 && range.start() >= delta {
                failed += 1;
                reader.fail_read(range);
            } else {
                reader.complete(range, &bytes[start..start + range.byte_len() as usize]);
            }
        }
        let slot = reader.load();
        assert_eq!(slot.damage, None);
        assert_eq!(slot.installable(), !fail, "a failed suffix read: {fail}");
        assert_eq!(slot.suffix.unread.is_empty(), !fail);
    }
}

/// Suffix reads lead and release their windows as they land, so a reader holding every slot window it may hold has
/// issued its suffix reads and exactly [`WINDOWS`] slot reads, issues none while no destination job ran, and resumes
/// once they ran.
#[test]
fn a_reader_holds_its_window_cap_across_suffix_and_slot_reads() {
    let count = 41 * 64 * (WINDOWS + 4);
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 2 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = vec![dense_levels(0, count, &limits)[0][..8000].to_vec()];
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let (mut suffix_reads, mut slot_reads) = (0, 0);
    while let Some(range) = reader.next_read() {
        let start = range.start() as usize;
        match reader
            .completed(
                range,
                bytes[start..start + range.byte_len() as usize].to_vec(),
            )
            .job()
        {
            Some(job) => {
                slot_reads += 1;
                reader.decode().landed(run(job));
            }
            None => {
                assert_eq!(slot_reads, 0, "suffix reads lead");
                assert!(range.start() >= delta);
                suffix_reads += 1;
                while let Some(job) = reader.decode().work() {
                    reader.decode().landed(run(job));
                }
            }
        }
    }
    assert!(suffix_reads > 1, "the suffix spans several reads");
    assert_eq!(
        slot_reads, WINDOWS,
        "the cap stops slot reads with none outstanding"
    );
    assert!(!reader.done());
    settle(reader.decode(), None);
    assert!(
        reader.next_read().is_some(),
        "reads resume once the windows are applied"
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Lagging {
    /// The slot read returns the device's bytes.
    Whole,
    /// The slot read returns bytes that fail the last unit's chunk check.
    Misread,
    /// The slot read fails with an unrecovered read error; each single-unit read returns the unit's bytes.
    Unreadable,
}

/// The slot spans more than [`WINDOWS`] windows, and the replay requests a reread of the suffix's last block. The
/// lagging slot read ends while all `WINDOWS` windows are occupied. The helper returns `None` if the reader exhausts
/// its reads and decode jobs before finishing.
fn load_with_a_lagging_window_at_the_cap(replay_first: bool, lagging: Lagging) -> Option<SlotLoad> {
    use crate::storage::recovery::checkpoint::Work;
    let fault = lagging;
    let count = 41 * 64 * (WINDOWS + 4);
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 2 * count + 1200;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let fresh = (1000..1080).map(|serial| suffix_entry(serial, count, 5, 0, &limits));
    let levels = vec![fresh.map(Record::Insert).collect::<Vec<_>>()];
    let (_, _, whole, _) = suffix_image(&entries, &levels, (&[], true));
    let last = whole[0].end - 1;
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[last], true));
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    let read = |range: DeviceRange| bytes[range.start() as usize..range.end() as usize].to_vec();
    let mut reader =
        suffix_reader(&layout, (ck, &ancestry), limits, routing(4)).reading_units(4, u64::MAX);
    let issued: Vec<DeviceRange> = std::iter::from_fn(|| reader.next_read()).collect();
    let (suffix, mut flight): (Vec<_>, Vec<_>) =
        issued.into_iter().partition(|range| range.start() >= delta);
    for range in suffix {
        assert!(reader.completed(range, read(range)).job().is_none());
    }
    let replay = reader.decode().work().expect("every suffix block landed");
    assert!(matches!(replay, Work::Replay(_)));
    let head = flight.remove(0);
    let job = reader
        .completed(head, read(head))
        .job()
        .expect("a slot read");
    reader.decode().landed(run(job));
    let lagging = flight[0];
    let mut slot_reads = flight.len() + 1;
    loop {
        while let Some(range) = reader.next_read() {
            assert!(range.start() < delta, "the replay requested no read");
            flight.push(range);
            slot_reads += 1;
        }
        let Some(at) = flight.iter().position(|range| *range != lagging) else {
            break;
        };
        let range = flight.swap_remove(at);
        let job = reader
            .completed(range, read(range))
            .job()
            .expect("a slot read");
        reader.decode().landed(run(job));
    }
    assert_eq!(
        slot_reads, WINDOWS,
        "the lagging window holds the reader at its cap"
    );
    let mut misread = read(lagging);
    if fault == Lagging::Misread {
        *misread.last_mut().unwrap() ^= 1;
    }
    let mut window = match fault {
        Lagging::Whole | Lagging::Misread => reader.completed(lagging, misread).job(),
        Lagging::Unreadable => None,
    };
    assert_eq!(
        window.is_some(),
        fault != Lagging::Unreadable,
        "a slot read"
    );
    let mut end = |reader: &mut SlotReader| match window.take() {
        Some(window) => reader.decode().landed(run(window)),
        None => assert!(
            matches!(reader.unreadable(lagging, UNRECOVERED_READ), Taken::Split),
            "the reads of the window's units alone are due"
        ),
    };
    match replay_first {
        true => {
            reader.decode().landed(run(replay));
            end(&mut reader);
        }
        false => {
            end(&mut reader);
            reader.decode().landed(run(replay));
        }
    }
    let mut reads: Vec<DeviceRange> = std::iter::from_fn(|| reader.next_read()).collect();
    let expected: Vec<DeviceRange> = match fault {
        Lagging::Whole => Vec::new(),
        Lagging::Misread => vec![lagging],
        Lagging::Unreadable => (0..READ_DEPTH as u64)
            .map(|unit| lagging.start() + unit * IO_UNIT as u64)
            .map(|start| DeviceRange::new(start, IO_UNIT as u32).expect("one unit"))
            .collect(),
    };
    assert_eq!(
        (reads.clone(), reader.issued - reader.decode.released()),
        (expected, WINDOWS),
        "at its window cap the reader issues the slot reread alone, or the split window's units each alone, and \
         takes no window"
    );
    loop {
        let jobs: Vec<_> = std::iter::from_fn(|| reader.decode().work()).collect();
        if reads.is_empty() && jobs.is_empty() {
            break;
        }
        for range in std::mem::take(&mut reads) {
            if let Some(job) = reader.completed(range, read(range)).job() {
                reader.decode().landed(run(job));
            }
        }
        for job in jobs {
            reader.decode().landed(run(job));
        }
        reads = std::iter::from_fn(|| reader.next_read()).collect();
    }
    reader
        .done()
        .then(|| reader.finish().expect("no helper failed"))
}

/// A slot reread reuses the window that the slot's first read holds. The reader can issue the slot reread even when
/// an earlier suffix reread is waiting for a free window. Both request orders give the same load.
#[test]
fn a_slot_reread_is_issued_while_a_suffix_reread_ahead_of_it_waits_for_a_window() {
    let slot_first = load_with_a_lagging_window_at_the_cap(false, Lagging::Misread)
        .expect("control: the slot reread requested first is issued at the cap");
    let damage = slot_first.damage.as_ref().expect("the misread unit");
    assert_eq!(
        (damage.failed.len(), damage.unread.len()),
        (0, 1),
        "control: the misread unit's two reads differ"
    );
    assert_eq!(slot_first.suffix.tails.len(), 1, "one suffix tail");
    let suffix_first = load_with_a_lagging_window_at_the_cap(true, Lagging::Misread)
        .expect("the slot reread behind a waiting suffix reread is issued, and the load ends");
    assert_eq!(suffix_first, slot_first);
}

/// Each single-unit read reuses the split slot read's window. The reader issues those reads while a suffix reread
/// waits for a free window, in both orders of the replay and the failed read, and the load equals the load of the
/// same image read with `Lagging::Whole`.
#[test]
fn unit_reads_of_a_split_window_are_issued_while_a_suffix_reread_waits_for_a_window() {
    let whole = load_with_a_lagging_window_at_the_cap(false, Lagging::Whole)
        .expect("control: the load ends where the lagging read returns its bytes");
    assert_eq!(whole.damage, None, "control: the image holds no damage");
    assert_eq!(whole.suffix.tails.len(), 1, "one suffix tail");
    let splits = [false, true].map(|replay_first| {
        load_with_a_lagging_window_at_the_cap(replay_first, Lagging::Unreadable)
    });
    assert_eq!(
        splits.each_ref().map(Option::is_some),
        [true, true],
        "the unit reads are issued ahead of the waiting suffix reread, and the load ends, with the failed read first and with the replay first"
    );
    for split in splits.into_iter().flatten() {
        assert!(split.lost.is_empty(), "each unit read alone returned bytes");
        assert_eq!(split, whole);
    }
}

fn unit_reads_that_fail(reader: &mut SlotReader) -> usize {
    let mut reads = 0;
    while let Some(range) = reader.next_read() {
        assert_eq!(range.byte_len() as usize, IO_UNIT, "a read of one unit");
        reads += 1;
        let job = reader.unreadable(range, UNRECOVERED_READ).job();
        settle(reader.decode(), job);
    }
    reads
}

#[test]
fn a_load_that_can_only_hold_splits_no_further_read_and_reads_no_further_unit_alone() {
    let (entries, layout, ck, _) = two_windows();
    let retries = 4;
    let reader = || two_window_reader(&layout, ck, entries.len()).reading_units(retries, u64::MAX);
    let all: Vec<u32> = (0..ck.units).collect();

    let mut unread = reader();
    let (first, second) = (unread.next_read().unwrap(), unread.next_read().unwrap());
    unread.fail_read(first);
    let job = unread.unreadable(second, UNRECOVERED_READ).job();
    assert!(
        job.is_some(),
        "behind an unread unit a slot read that ends in an unrecovered read error is not split"
    );
    settle(unread.decode(), job);
    assert_eq!(unit_reads_that_fail(&mut unread), 0);
    let slot = unread.load();
    assert!(!slot.installable() && slot.lost.is_empty());
    assert_eq!(
        slot.first_unit_read,
        Some(FAILED_READ),
        "the load names the end of the read that spans unit 0, and not of the later read of the other window"
    );
    assert_eq!(slot.damage.expect("the unread units").unread, all);

    let mut counts = reader();
    let (first, second) = (counts.next_read().unwrap(), counts.next_read().unwrap());
    assert!(
        matches!(counts.unreadable(first, UNRECOVERED_READ), Taken::Split),
        "the first window splits"
    );
    assert_eq!(
        unit_reads_that_fail(&mut counts),
        1 + retries as usize,
        "unit 0 takes its budget of reads, and no other unit of the window is read behind its loss"
    );
    let job = counts.unreadable(second, UNRECOVERED_READ).job();
    assert!(
        job.is_some(),
        "behind the loss of unit 0 a slot read that ends in an unrecovered read error is not split"
    );
    settle(counts.decode(), job);
    let slot = counts.load();
    assert!(!slot.installable() && slot.lost.is_empty());
    assert_eq!(slot.damage.expect("the unread units").unread, all);

    let mut other = reader();
    let (first, second) = (other.next_read().unwrap(), other.next_read().unwrap());
    assert!(
        matches!(other.unreadable(second, UNRECOVERED_READ), Taken::Split),
        "the second window splits"
    );
    let unit = other.next_read().expect("a unit of the split window");
    assert_eq!(unit.byte_len() as usize, IO_UNIT, "a read of one unit");
    other.fail_read(unit);
    assert_eq!(
        unit_reads_that_fail(&mut other),
        0,
        "behind a unit read that ended another way neither that unit nor a later one is read alone"
    );
    let job = other.unreadable(first, UNRECOVERED_READ).job();
    assert!(
        job.is_some(),
        "behind a unit read that ended another way a slot read that ends in an unrecovered read error is not split"
    );
    settle(other.decode(), job);
    while let Some(job) = other.resume() {
        settle(other.decode(), Some(job));
    }
    let slot = other.load();
    assert!(!slot.installable() && slot.lost.is_empty());
    assert_eq!(slot.damage.expect("the unread units").unread, all);
}

#[test]
fn a_confirming_read_of_several_units_that_fails_is_followed_by_no_read_and_holds() {
    let (entries, layout, ck, mut encoded) = two_windows();
    encoded[5][IO_UNIT - 1] ^= 1;
    let bytes = prefix(&layout, 0, &encoded);
    let mut reader = two_window_reader(&layout, ck, entries.len()).reading_units(4, u64::MAX);
    let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
    let at = first.start() as usize;
    reader.complete(first, &bytes[at..at + first.byte_len() as usize]);
    assert_eq!(
        reader.next_read(),
        Some(first),
        "premise: the read that held the unit that failed its check is issued once more"
    );
    let at = second.start() as usize;
    reader.complete(second, &bytes[at..at + second.byte_len() as usize]);
    reader.unread(first);
    assert_eq!(reader.next_read(), None, "no unit of it is read alone");
    assert!(reader.done() && reader.read_alone().is_empty());
    let slot = reader.load();
    assert!(!slot.installable() && slot.lost.is_empty());
    assert_eq!(slot.first_unit_read, Some(UNRECOVERED_READ));
    let decoded = first.byte_len() / IO_UNIT as u32;
    assert_eq!(
        slot.damage.expect("the unread units").unread,
        (0..decoded).collect::<Vec<_>>(),
        "each unit of the read is unread"
    );
}

#[test]
fn an_earlier_checkpoint_s_unit_read_alone_fails_its_identity_and_none_of_its_rows_installs() {
    let (entries, layout, ck, encoded) = two_windows();
    let on = |at: usize| 1 + (at / 41) as u32;
    let predecessor = SESSION - (1 << 32);
    for (session, capture) in [(SESSION, 5), (predecessor, 6)] {
        let checkpoint = Checkpoint {
            shard: shard(),
            session,
            capture,
        };
        let pair = writer();
        let earlier = keyed(BlockWrite::Atomic, checkpoint, &entries, pair);
        let named = NamedCheckpoint {
            session,
            capture,
            ..ck
        };
        let own = SlotReader::new(
            Crc32c::detect(),
            &layout,
            shard(),
            (named, 0, &[]),
            session,
            (load_limits(entries.len()), &EngineBudget::unlimited()),
            routing(4),
        );
        let own = own.expect("a reader of the earlier checkpoint");
        assert_eq!(
            own.decode.stated(&earlier[0][..]),
            Some(pair),
            "premise: the earlier unit 0 is whole and states a pair under its own name"
        );
        for (unit, reissue_is_right) in (0..8).flat_map(|unit| [(unit, false), (unit, true)]) {
            let what = format!("session {session} capture {capture} unit {unit}");
            let mut stale = encoded.clone();
            stale[unit as usize] = earlier[unit as usize].clone();
            let (right, stale) = (prefix(&layout, 0, &encoded), prefix(&layout, 0, &stale));
            let mut reader =
                two_window_reader(&layout, ck, entries.len()).reading_units(4, u64::MAX);
            let first = reader.next_read().expect("the first window");
            assert!(first.byte_len() as usize >= 8 * IO_UNIT, "premise");
            reader.unread(first);
            let mut again = Vec::new();
            let mut alone_before = std::collections::BTreeSet::new();
            while let Some(range) = reader.next_read() {
                let alone = range.byte_len() as usize == IO_UNIT;
                let second = !alone_before.insert(range.start());
                again.extend(second.then_some((range.start(), range.byte_len())));
                let image = if second && reissue_is_right {
                    &right
                } else {
                    &stale
                };
                let at = range.start() as usize;
                let bytes = &image[at..at + range.byte_len() as usize];
                if unit == 0 && range.start() == first.start() && alone && !second {
                    assert_eq!(reader.stated_in(range, bytes), None, "{what}");
                }
                reader.complete(range, bytes);
            }
            let at = first.start() + u64::from(unit) * IO_UNIT as u64;
            assert_eq!(
                again,
                [(at, IO_UNIT as u32)],
                "{what}: the unit that failed its check is read again by a command over it alone, and no other is"
            );
            let slot = reader.load();
            let damage = slot.damage.as_ref().expect("the earlier image");
            if !reissue_is_right {
                assert!(
                    matches!(damage.first, UnitDamage::Header { unit: at, .. } if at == unit),
                    "{what}: the image fails on the name its header holds: {:?}",
                    damage.first
                );
            }
            let (failed, unread) = match reissue_is_right {
                true => (vec![], vec![unit]),
                false => (vec![unit], vec![]),
            };
            assert_eq!(
                (&damage.failed, &damage.unread),
                (&failed, &unread),
                "{what}"
            );
            assert_eq!(slot.installable(), !reissue_is_right, "{what}");
            if !reissue_is_right {
                let kept = (entries.iter().enumerate())
                    .filter(|(at, _)| on(*at) != unit)
                    .map(|(_, entry)| entry.clone());
                assert_eq!(slot.load(), GuardedLoad::Warm(kept.collect()), "{what}");
            }
        }
    }
}

/// `second_window_load` reads the first window in full and returns the slot load, the second window's reads as their
/// first unit and count, and that window's first unit in the slot. The units of `fails` and `misread` count from it.
/// A read that covers unit `fails.0` fails where `fails.1` holds of the number of earlier reads that covered it: in
/// [`unrecovered_alone`] where it reads that unit alone, and in [`UNRECOVERED_READ`] otherwise. Each of the first
/// `misread.1` reads that return unit `misread.0` fails that unit's check.
fn second_window_load(
    retries: u32,
    fails: (u32, fn(usize) -> bool),
    misread: (u32, usize),
) -> (SlotLoad, Vec<(u32, u32)>, u32) {
    let (entries, layout, ck, encoded) = two_windows();
    let mut reader = two_window_reader(&layout, ck, entries.len()).reading_units(retries, u64::MAX);
    let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
    let base = first.byte_len() / IO_UNIT as u32;
    assert!(
        second.byte_len() as usize >= 5 * IO_UNIT,
        "premise: the second window holds five units"
    );
    let bytes = prefix(&layout, 0, &encoded);
    let mut torn = encoded.clone();
    torn[(base + misread.0) as usize][IO_UNIT - 1] ^= 1;
    let wrong = prefix(&layout, 0, &torn);
    let at = first.start() as usize;
    reader.complete(first, &bytes[at..at + first.byte_len() as usize]);
    let covers = |range: DeviceRange, unit: u32| {
        let at = first.start() + u64::from(base + unit) * IO_UNIT as u64;
        (range.start()..range.end()).contains(&at)
    };
    let (mut reads, mut covered, mut returned, mut alone) = (Vec::new(), 0, 0, 0);
    let mut next = Some(second);
    while let Some(range) = next {
        let place = (range.start() - second.start()) / IO_UNIT as u64;
        reads.push((place as u32, range.byte_len() / IO_UNIT as u32));
        let ends = covers(range, fails.0) && (fails.1)(covered);
        covered += usize::from(covers(range, fails.0));
        if ends && range.byte_len() as usize == IO_UNIT {
            reader.end_read(range, unrecovered_alone(alone));
            alone += 1;
        } else if ends {
            reader.unread(range);
        } else {
            let misreads = covers(range, misread.0) && returned < misread.1;
            returned += usize::from(covers(range, misread.0));
            let image = if misreads { &wrong } else { &bytes };
            let at = range.start() as usize;
            reader.complete(range, &image[at..at + range.byte_len() as usize]);
        }
        next = reader.next_read().or_else(|| {
            while let Some(job) = reader.resume() {
                settle(reader.decode(), Some(job));
            }
            reader.next_read()
        });
    }
    (reader.load(), reads, base)
}

#[test]
fn a_unit_whose_first_read_was_of_it_alone_is_confirmed_alone_and_a_range_read_whole_is_confirmed_whole()
 {
    let (_, _, ck, _) = two_windows();
    let retries = 2;
    let (lost, checked) = (2, 4);
    type Row = (
        &'static str,
        (u32, fn(usize) -> bool),
        usize,
        Option<[&'static [u32]; 3]>,
    );
    let rows: [Row; 5] = [
        (
            "a lost unit beside a unit that fails its check alike twice",
            (lost, |_| true),
            usize::MAX,
            Some([&[2], &[4], &[]]),
        ),
        (
            "a lost unit beside a unit that fails its check once",
            (lost, |_| true),
            1,
            Some([&[2], &[], &[4]]),
        ),
        (
            "a confirming command of the one unit fails",
            (checked, |read| read == 0 || read == 2),
            usize::MAX,
            Some([&[], &[], &[4]]),
        ),
        (
            "a range that was read whole is confirmed whole",
            (lost, |_| false),
            usize::MAX,
            Some([&[], &[4], &[]]),
        ),
        (
            "a confirming command of the whole range fails",
            (lost, |read| read == 1),
            usize::MAX,
            None,
        ),
    ];
    for (row, fails, misreads, ends) in rows {
        let (load, reads, base) = second_window_load(retries, fails, (checked, misreads));
        let whole = (0, ck.units - base);
        let alone: Vec<(u32, u32)> = (reads.iter().copied())
            .filter(|read| *read != whole)
            .collect();
        let of = |unit: u32| alone.iter().filter(|read| **read == (unit, 1)).count();
        assert_eq!(reads[0], whole, "{row}");
        if fails.1(0) {
            assert_eq!(reads.last(), Some(&(checked, 1)), "{row}");
            let own = if fails.0 == lost {
                1 + retries as usize
            } else {
                1
            };
            assert_eq!((of(lost), of(checked)), (own, 2), "{row}: {reads:?}");
            assert_eq!(alone.len(), reads.len() - 1, "{row}: {reads:?}");
            let others = (0..whole.1).filter(|unit| ![lost, checked].contains(unit));
            assert!(others.into_iter().all(|unit| of(unit) == 1), "{row}");
        } else {
            assert_eq!(reads, [whole, whole], "{row}");
        }
        let damage = load.damage.as_ref().expect("the damage");
        let at = |units: &[u32]| units.iter().map(|unit| base + unit).collect::<Vec<_>>();
        let every: Vec<u32> = (0..whole.1).collect();
        let [gone, failed, unread] = ends.unwrap_or([&[], &[], &every]);
        assert_eq!(
            (&load.lost, &damage.failed, &damage.unread),
            (&at(gone), &at(failed), &at(unread)),
            "{row}"
        );
        assert_eq!(load.installable(), unread.is_empty(), "{row}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Whole,
    Unreadable,
    Failed,
}

fn ended_out_of_order(
    seed: u64,
    retries: u32,
    second_window: End,
    ends: fn(u32, usize) -> End,
    late: Option<usize>,
) -> (SlotLoad, usize, Option<usize>) {
    const UNTIL: u64 = 600;
    let (entries, layout, ck, encoded) = two_windows();
    let bytes = prefix(&layout, 0, &encoded);
    let mut order = SplitMix64::new(seed);
    let mut reader = two_window_reader(&layout, ck, entries.len()).reading_units(retries, UNTIL);
    let of_one = |read: &&DeviceRange| read.byte_len() as usize == IO_UNIT;
    let start = layout.prefix_unit(0, 0).unwrap() * IO_UNIT as u64;
    let mut read_before = std::collections::BTreeMap::<u32, usize>::new();
    let mut failing = std::collections::BTreeSet::new();
    let (mut under_way, mut alone, mut behind, mut both_split) = (Vec::new(), 0, None, 0);
    loop {
        let passed = late.is_some_and(|turn| both_split > turn);
        reader.expire(UNTIL + u64::from(passed));
        if passed && behind.is_none() {
            behind = Some(under_way.iter().filter(of_one).count());
        }
        while let Some(range) = reader.next_read() {
            let one = range.byte_len() as usize == IO_UNIT;
            assert!(
                !one || behind.is_none(),
                "seed {seed}: {range:?} is issued behind the first unread unit"
            );
            alone += usize::from(one);
            under_way.push(range);
        }
        if under_way.is_empty() {
            return (reader.load(), alone, behind);
        }
        let range = under_way.swap_remove(order.below(under_way.len() as u64) as usize);
        let unit = ((range.start() - start) / IO_UNIT as u64) as u32;
        let one = range.byte_len() as usize == IO_UNIT;
        let earlier = *read_before.get(&unit).unwrap_or(&0);
        let end = match (one, unit) {
            (true, _) => ends(unit, earlier),
            (false, 0) => End::Unreadable,
            (false, _) => second_window,
        };
        let mut unread = end == End::Failed;
        if one {
            read_before.insert(unit, earlier + 1);
            if end == End::Unreadable {
                failing.insert(unit);
            }
            unread |= failing.len() > 4 || (end == End::Whole && earlier > 0);
        }
        if unread && behind.is_none() {
            behind = Some(under_way.iter().filter(of_one).count());
        }
        let at = range.start() as usize;
        match end {
            End::Whole => reader.complete(range, &bytes[at..at + range.byte_len() as usize]),
            End::Unreadable => reader.unread(range),
            End::Failed => reader.fail_read(range),
        }
        both_split += usize::from(reader.splits.len() == 2);
    }
}

#[test]
fn past_their_deadline_no_unit_of_either_split_window_is_read_alone_whatever_the_order_of_the_ends()
{
    let units = two_windows().2.units as usize;
    let whole = |_, _| End::Whole;
    let (mut passed, mut drained) = (0, 0);
    for seed in 0..64 {
        let late = Some(seed as usize % 8);
        let (load, alone, under_way) = ended_out_of_order(seed, 4, End::Unreadable, whole, late);
        let unread = (load.damage.as_ref()).map_or(0, |damage| damage.unread.len());
        let Some(under_way) = under_way else {
            assert!(load.installable(), "seed {seed}");
            assert_eq!((alone, unread), (units, 0), "seed {seed}");
            continue;
        };
        assert!(!load.installable(), "seed {seed}");
        assert_eq!(
            unread,
            units - (alone - under_way),
            "seed {seed}: each unit whose read alone had not ended is unread, in both windows"
        );
        (passed, drained) = (passed + 1, drained.max(under_way));
    }
    assert!(
        passed > 32 && drained > 1,
        "premise: the deadline passes over two split windows with reads under way: {passed}, {drained}"
    );
}

#[test]
fn no_unit_is_read_alone_behind_the_first_unread_unit_whatever_the_order_of_the_ends() {
    let (_, _, ck, _) = two_windows();
    let retries = 4;
    let bound = ck.units as usize + 4 * retries as usize;
    let whole = |_, _| End::Whole;
    type Row = (&'static str, End, fn(u32, usize) -> End);
    let rows: [Row; 4] = [
        (
            "a fifth unit whose own read fails",
            End::Unreadable,
            |unit, _| match unit {
                3 | 9 | 27 | 40 | 66 => End::Unreadable,
                _ => End::Whole,
            },
        ),
        (
            "sixteen units that fail",
            End::Unreadable,
            |unit, _| match unit {
                8..24 => End::Unreadable,
                _ => End::Whole,
            },
        ),
        (
            "the other window's command ends in another status",
            End::Failed,
            whole,
        ),
        (
            "a unit that fails once alone and then reads",
            End::Unreadable,
            |unit, earlier| match (unit, earlier) {
                (5, 0) => End::Unreadable,
                _ => End::Whole,
            },
        ),
    ];
    for (row, second_window, ends) in rows {
        let mut drained = 0;
        for seed in 0..64 {
            let (load, alone, under_way) =
                ended_out_of_order(seed, retries, second_window, ends, None);
            let under_way = under_way.expect("premise: a unit is unread");
            assert!(alone <= bound, "{row}, seed {seed}: {alone} over {bound}");
            assert!(!load.installable(), "{row}, seed {seed}");
            let damage = load.damage.expect("the unread units");
            assert!(!damage.unread.is_empty(), "{row}, seed {seed}");
            drained = drained.max(under_way);
        }
        assert!(
            drained > 1,
            "premise: {row}: reads of units alone are under way behind the first unread unit: {drained}"
        );
    }
}

#[test]
fn past_their_deadline_no_unit_is_read_alone_and_a_read_under_way_leaves_its_unit_unread() {
    const UNTIL: u64 = 600;
    let (entries, layout, ck, mut encoded) = two_windows();
    let bytes = prefix(&layout, 0, &encoded);
    encoded[5][IO_UNIT - 1] ^= 1;
    let damaged = prefix(&layout, 0, &encoded);
    let every = ck.units as usize;
    let window = {
        let mut reader = two_window_reader(&layout, ck, entries.len());
        let first = reader.next_read().expect("the first window");
        first.byte_len() as usize / IO_UNIT
    };
    // Each row's end is what the load names for its lowest unread unit, and the second read to end is unit 0's alone.
    let late = Some(ReadEnd::Late);
    let rows = [
        (
            "ahead of the failed command's end",
            (0, 1),
            &bytes,
            Some(UNRECOVERED_READ),
        ),
        ("with every read alone due", (1, 1), &bytes, late),
        (
            "with unit 0 read alone again behind its failed read",
            (2, 2),
            &bytes,
            Some(unrecovered_alone(0)),
        ),
        (
            "with the last read alone under way",
            (window, 1),
            &bytes,
            late,
        ),
        ("behind the last read alone", (window + 1, 1), &bytes, None),
        (
            "with the confirming command under way",
            (window + 1, 1),
            &damaged,
            late,
        ),
        (
            "behind the confirming command",
            (window + 2, 1),
            &damaged,
            None,
        ),
    ];
    for (row, (behind, failed), image, end) in rows {
        let opens = end.is_none();
        let mut reader = two_window_reader(&layout, ck, entries.len()).reading_units(4, UNTIL);
        let (first, second) = (reader.next_read().unwrap(), reader.next_read().unwrap());
        let at = second.start() as usize;
        reader.complete(second, &image[at..at + second.byte_len() as usize]);
        let (mut under_way, mut ended) = (vec![first], 0);
        while !under_way.is_empty() {
            let late = ended >= behind;
            reader.expire(UNTIL + u64::from(late));
            let range = under_way.remove(0);
            let at = range.start() as usize;
            match ended {
                0 => reader.unread(range),
                _ if ended < failed => reader.end_read(range, unrecovered_alone(0)),
                _ => reader.complete(range, &image[at..at + range.byte_len() as usize]),
            }
            ended += 1;
            let issued = under_way.len();
            under_way.extend(std::iter::from_fn(|| reader.next_read()));
            assert!(!late || under_way.len() == issued, "{row}: {under_way:?}");
        }
        let load = reader.load();
        assert_eq!(load.installable(), opens, "{row}");
        let unread = (load.damage.as_ref()).map_or(0, |damage| damage.unread.len());
        assert_eq!(unread == 0, opens, "{row}: {unread} of {every}");
        assert_eq!(load.first_unit_read, end, "{row}");
    }
}

/// The load names what left its lowest unread unit unread, and nothing for a unit whose two completed reads differ.
/// Each row names the wrong form it rejects.
#[test]
fn a_load_names_the_end_of_the_read_that_left_its_lowest_unread_unit_and_none_where_two_reads_differ()
 {
    type Row = (
        &'static str,
        (u32, (u32, fn(usize) -> bool), (u32, usize)),
        (u32, u32, &'static [u32], Option<ReadEnd>),
    );
    let rows: [Row; 7] = [
        (
            "the failed command of the window, for a unit whose two reads alone differ, another unit lost",
            (2, (4, |_| true), (2, 1)),
            (2, 1, &[4], None),
        ),
        (
            "the failed command of the window, for a unit whose two reads alone differ, no unit lost",
            (2, (4, |read| read == 0), (2, 1)),
            (2, 1, &[], None),
        ),
        (
            "no end for a unit of a window whose confirming command failed",
            (2, (4, |read| read == 1), (2, 1)),
            (0, 0, &[], Some(UNRECOVERED_READ)),
        ),
        (
            "the failed command of the window, for a unit that its own reads lost",
            (2, (2, |_| true), (4, 1)),
            (2, 1, &[2], Some(unrecovered_alone(2))),
        ),
        (
            "no end for a unit whose read alone failed once and then returned",
            (2, (2, |read| read < 2), (4, 1)),
            (2, 0, &[], Some(unrecovered_alone(0))),
        ),
        (
            "the first failed read of a unit alone, where the second spends the budget",
            (1, (2, |_| true), (4, 1)),
            (2, 1, &[2], Some(unrecovered_alone(1))),
        ),
        (
            "the word of two reads that differ, for a unit that failed its check and is read no second time",
            (2, (4, |read| read < 2), (2, 1)),
            (2, 0, &[], Some(ReadEnd::Unconfirmed)),
        ),
    ];
    let mut taken = Vec::new();
    for (rejects, (retries, fails, misread), (first, disputed, gone, end)) in rows {
        let (load, _, base) = second_window_load(retries, fails, misread);
        let lost: Vec<u32> = load.lost.iter().map(|unit| unit - base).collect();
        assert_eq!(
            (load.first_unread_unit(), load.disputed_units, &lost[..]),
            (Some(base + first), disputed, gone),
            "premise of the row that rejects: {rejects}"
        );
        if load.first_unit_read != end {
            taken.push((rejects, load.first_unit_read));
        }
    }
    assert_eq!(taken, [], "the wrong forms that the load takes");
}

/// A reader each of whose reads fails, under a budget of its own estimate, holds the same bytes for either count of
/// retries and stays within the estimate, so no record of the failed reads grows with their number.
#[test]
fn a_reader_whose_every_read_fails_holds_the_same_bytes_for_either_count_of_retries() {
    let count = 41 * 4 * 6;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 2 * count + 1200;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let fresh = (1000..1400).map(|serial| suffix_entry(serial, count, 5, 0, &limits));
    let levels = vec![fresh.map(Record::Insert).collect::<Vec<_>>()];
    let (layout, ck, ancestry, _) = suffix_image_at(&entries, &levels, (&[], false), (0, false));
    let shape = (4 * IO_UNIT as u64, 2);
    let estimate = SlotReader::estimate(&layout, (ck, 0, &ancestry), (&limits, 4), shape).unwrap();
    let failing = |retries: u32| {
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        let mut reader = SlotReader::with_read_len(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &layout,
            shard(),
            (ck, 0, &ancestry),
            SUFFIX_READER,
            (limits, &EngineBudget::new(estimate)),
            routing(4),
            shape,
        )
        .expect("the budget holds the estimate")
        .reading_units(retries, u64::MAX);
        let mut reads = 0;
        while !reader.done() {
            if let Some(range) = reader.next_read() {
                reads += 1;
                let job = reader.unreadable(range, UNRECOVERED_READ).job();
                settle(reader.decode(), job);
            } else {
                let job = reader.resume().or_else(|| reader.decode().work());
                settle(reader.decode(), Some(job.expect("a read or a job is due")));
            }
        }
        let held = crate::instrument::live_bytes().wrapping_sub(live);
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        let load = reader.finish().expect("no helper failed");
        let named = (load.first_unread_unit(), load.suffix.first_missed);
        assert_eq!(named, (Some(0), Some(0)), "each unit and block is unread");
        let ended = Some(UNRECOVERED_READ);
        assert_eq!((load.first_unit_read, load.first_lsn_read), (ended, ended));
        (reads, held, peak)
    };
    let (few, many) = (failing(1), failing(200));
    assert_eq!(
        many.0 - few.0,
        199,
        "premise: unit 0 takes each further retry"
    );
    assert_eq!(
        (many.1, many.2),
        (few.1, few.2),
        "the bytes held and their peak"
    );
    assert!(many.2 <= estimate, "peak {} within {estimate}", many.2);
}

struct Windowed {
    load: SlotLoad,
    estimate: usize,
    peak: usize,
    held: usize,
    slot_again: usize,
    suffix_again: usize,
}

fn windowed_load(windows: usize) -> Windowed {
    let read_len = 4 * IO_UNIT as u64;
    let count = 41 * 4 * 6;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 2 * count + 1200;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let fresh = (1000..1400).map(|serial| suffix_entry(serial, count, 5, 0, &limits));
    let levels = vec![fresh.map(Record::Insert).collect::<Vec<_>>()];
    let torn_slot = (0, true);
    let (layout, ck, mut ancestry, mut bytes) =
        suffix_image_at(&entries, &levels, (&[], false), torn_slot);
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    bytes[delta as usize + IO_UNIT..].fill(0xEE);
    ancestry[0].certified = 1;
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let mut reader = SlotReader::with_read_len(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &layout,
        shard(),
        (ck, 0, &ancestry),
        SUFFIX_READER,
        (limits, &EngineBudget::unlimited()),
        routing(4),
        (read_len, windows),
    )
    .unwrap();
    let estimate = reader.bytes();
    let (mut held, mut slot_again, mut suffix_again) = (0, 0, 0);
    let mut seen = std::collections::BTreeSet::new();
    while !reader.done() {
        let mut moved = false;
        while let Some(range) = reader.next_read() {
            moved = true;
            if !seen.insert(range.start()) {
                match range.start() < delta {
                    true => slot_again += 1,
                    false => suffix_again += 1,
                }
            }
            let read = &bytes[range.start() as usize..range.end() as usize];
            let job = reader.completed_copy(range, read).job();
            held = held.max(reader.held());
            if let Some(job) = job {
                reader.decode().landed(run(job));
            }
        }
        while let Some(job) = reader.resume().or_else(|| reader.decode().work()) {
            moved = true;
            reader.decode().landed(run(job));
        }
        assert!(
            moved,
            "{windows} windows: the reader issues a read or holds a job until it is done"
        );
    }
    let load = reader.finish().expect("no helper failed");
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    Windowed {
        load,
        estimate,
        peak,
        held,
        slot_again,
        suffix_again,
    }
}

/// With one window, the reader completes both slot and suffix rereads while holding at most one issued read at a
/// time.
#[test]
fn a_reader_of_one_window_reads_a_torn_window_and_a_suffix_behind_a_tail_twice_within_its_estimate()
{
    let one = windowed_load(1);
    assert_eq!(one.held, 1, "one window behind each issued read");
    assert_eq!(one.slot_again, 1, "the torn window's second read");
    assert!(
        one.suffix_again > 1,
        "{} suffix reads behind the tail issued twice",
        one.suffix_again
    );
    let damage = one.load.damage.as_ref().expect("the torn unit");
    assert_eq!((damage.failed.len(), damage.unread.len()), (1, 0));
    assert_eq!(one.load.suffix.tails.len(), 1, "one suffix tail");
    assert!(
        one.peak <= one.estimate,
        "peak {} within the estimate {}",
        one.peak,
        one.estimate
    );
    let many = windowed_load(WINDOWS);
    assert!(many.held > 1, "control: {} windows held", many.held);
    assert_eq!(one.load, many.load);
    let two = windowed_load(2);
    assert_eq!(two.held, 2);
    assert!(
        two.estimate - one.estimate >= 4 * IO_UNIT,
        "a second window adds its buffer to the estimate: {} over {}",
        two.estimate,
        one.estimate
    );
    assert!(two.peak <= two.estimate, "{} {}", two.peak, two.estimate);
}

/// A matching capture number identifies a pass only within its shard and session.
#[test]
fn a_publish_under_the_same_counters_proof_of_another_tenure_refuses() {
    let other = (1..)
        .filter_map(crate::net::ownership::Shard::new)
        .find(|other| *other != shard())
        .unwrap();
    let layout = layout(4);
    let store = seeded();
    let mut host = client(&store);
    let mut possible = PossiblyNamed::new((shard(), SESSION), layout, None);
    let mut bytes = vec![0; layout.units as usize * IO_UNIT];
    let (mut stage, _) = landed(&mut possible, &layout, &mut bytes, 1);
    let current = read(&mut host);
    for (tenure, case) in [
        ((other, SESSION), "another shard's storage"),
        (
            (shard(), SESSION - (1 << 32)),
            "the shard's earlier generation",
        ),
        ((shard(), SESSION + 2), "the generation's next activation"),
        (
            (shard(), SESSION + (1 << 32)),
            "the shard's next generation",
        ),
    ] {
        assert_eq!(
            publish(
                &mut host,
                &mut possible,
                &current,
                (own(), None),
                (&cut_under(tenure, 1), CaptureEpoch::default()),
                &mut stage
            )
            .map(|_| ()),
            Err(WriteRefused::OtherPass),
            "{case}"
        );
        assert_eq!(stored(&store).1.checkpoint, None, "{case}");
        assert!(
            possible.admits(&stage),
            "{case}: the refusal keeps the reservation"
        );
    }
    publish(
        &mut host,
        &mut possible,
        &current,
        (own(), None),
        (&cut_under((shard(), SESSION), 1), CaptureEpoch::default()),
        &mut stage,
    )
    .unwrap();
    assert_eq!(stored(&store).1.checkpoint, Some(stage.named()));
}

/// `certify_suffixes` writes each end in order over the record the previous write committed, skips an end whose
/// session the chain no longer holds, and returns the first other refusal with the earlier writes committed.
#[test]
fn certify_suffixes_writes_in_order_skips_a_missing_suffix_and_stops_at_a_refusal() {
    let (a, b) = ((3 << 32) | 2, (3 << 32) | 4);
    let chain = [suffix(a, 0, 0, 10), suffix(b, 10, 10, 20)];
    let (store, mut host, own) = tenure(3, &chain);
    let mut possible = suffix_set(3);
    let current = read(&mut host);
    let committed = certify_suffixes(
        &mut host,
        &mut possible,
        (current, own),
        &[(b, 13), ((3 << 32) | 12, 9), (b, 15)],
    )
    .unwrap();
    assert_eq!(
        committed.value().ancestry.as_slice(),
        &[suffix(a, 0, 0, 10), suffix(b, 10, 15, 20)],
        "the last suffix rises at each of its ends; the missing one is skipped"
    );
    assert_eq!(stored(&store).1.ancestry, committed.value().ancestry);
    let current = read(&mut host);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Hold);
    let refused = certify_suffixes(
        &mut host,
        &mut possible,
        (current, own),
        &[(b, 17), (b, 18)],
    );
    assert_eq!(
        refused.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Unknown)),
        "the held write's refusal returns"
    );
    assert_eq!(
        stored(&store).1.ancestry.as_slice(),
        &[suffix(a, 0, 0, 10), suffix(b, 10, 17, 20)],
        "the first write committed and the held one did not"
    );
    store.release();
    let current = read(&mut host);
    let before = stored(&store);
    let closed = certify_suffixes(&mut host, &mut possible, (current, own), &[(a, 6), (b, 19)]);
    assert_eq!(
        closed.map(|_| ()),
        Err(WriteRefused::Store(StoreError::Successor(
            crate::failover::records::SuccessorRule::Ancestry
        ))),
        "a suffix that another session's suffix follows keeps its certified end above the cut"
    );
    assert_eq!(
        stored(&store),
        before,
        "the refusal reaches no store request, and no later end is written"
    );
}

/// `slot_found` counts the slot's own whole entries, never the suffix's: beside a live suffix INSERT an intact slot of
/// 41 entries reports 41 with 42 loaded, and the same slot with every unit torn reports 0 while the load still holds
/// the suffix's entry, so a warm stage can tell a lost slot from a suffix-only load.
#[test]
fn slot_found_counts_the_slots_entries_beside_a_live_suffix_insert() {
    let count = 41;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let levels = vec![vec![Record::Insert(suffix_entry(0, count, 5, 0, &limits))]];
    let (layout, ck, ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let delta = (layout.units - crate::storage::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
    for torn in [false, true] {
        let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
        while let Some(range) = reader.next_read() {
            let start = range.start() as usize;
            let mut read = bytes[start..start + range.byte_len() as usize].to_vec();
            if torn && range.start() < delta {
                read.iter_mut().for_each(|byte| *byte ^= 0x5a);
            }
            reader.complete(range, &read);
        }
        let slot = reader.load();
        let held: usize = slot.shards.iter().flatten().map(Chunk::len).sum();
        let expected = if torn {
            (0, 1)
        } else {
            (count as u64, count + 1)
        };
        assert_eq!((slot.slot_found, held), expected, "torn {torn}");
        assert_eq!(slot.damage.is_some(), torn);
    }
}

#[path = "saturation_tests.rs"]
mod saturation;

#[path = "replay_bound_tests.rs"]
mod replay_bound;

/// `WriteRefused::Superseded`: "a later success or a refusal before sending moved its slot out, and the stage can
/// never publish." The tenure starts with slot 0 named. A Publish of slot 1 frees slot 0, a stage reserves it, and
/// its Publish's outcome is unknown. A Confirm's success then settles the set without slot 0 and quarantines it, so
/// the stage can never publish. A Confirm on the tenure's first read, which still names slot 0, fails on the record
/// version before the retry; the retry must still refuse `Superseded`.
#[test]
fn a_superseded_stage_stays_superseded_after_a_refused_stale_confirm() {
    for stale_confirm in [false, true] {
        let store = seeded();
        let mut host = client(&store);
        let first = read(&mut host);
        publish_named(&mut host, &mut set(None), &first, own(), None, named(0, 1)).unwrap();

        let mut possible = set(Some(named(0, 1)));
        let start = read(&mut host);
        let published = publish_named(
            &mut host,
            &mut possible,
            &start,
            own(),
            Some(named(0, 1)),
            named(1, 2),
        )
        .unwrap();
        assert_eq!(
            possible.free_slot(),
            Some(0),
            "premise: the start slot goes free"
        );

        let mut stage = staged(&mut possible, named(0, 3));
        let proof = (&cut(3), CaptureEpoch::default());
        let known = (own(), Some(named(1, 2)));
        store.schedule(Arm::Timeout { commit: false });
        assert_eq!(
            publish(
                &mut host,
                &mut possible,
                &published,
                known,
                proof,
                &mut stage
            )
            .map(|_| ()),
            Err(WriteRefused::Store(StoreError::Unknown))
        );
        let current = read(&mut host);
        confirm(&mut host, &mut possible, &current, own()).unwrap();
        assert_eq!(
            (possible.slots(), possible.quarantined()),
            (vec![1], &[0u32][..]),
            "premise: the settling success drops and quarantines the stage's slot"
        );

        if stale_confirm {
            assert_eq!(
                confirm(&mut host, &mut possible, &start, own()).map(|_| ()),
                Err(WriteRefused::Store(StoreError::Refused(Refusal::Condition))),
                "premise: a Confirm on the first read fails on the record version"
            );
        }
        let current = read(&mut host);
        let retry = publish(&mut host, &mut possible, &current, known, proof, &mut stage);
        assert_eq!(
            (
                retry.map(|_| ()),
                stored(&store).1.checkpoint,
                possible.quarantined()
            ),
            (
                Err(WriteRefused::Superseded),
                Some(named(1, 2)),
                &[0u32][..]
            ),
            "stale confirm {stale_confirm}: the superseded stage publishes nothing"
        );
    }
}

/// Obligation `checkpoint-publication-reserved-quarantined`: "an exact retry after an unknown Publish converges on
/// the stage whether or not the first attempt committed". The tenure starts with slot 0 named, a Publish of slot 1
/// frees it, and a stage reserves it. A Confirm on the tenure's first read, which still names slot 0, fails on the
/// record version, and a Confirm on a fresh read settles the set, both before the stage's first Publish. That Publish's
/// outcome is unknown, and its slot never leaves the set afterwards, so the exact retry converges on the stage, and
/// the reserved slot is never quarantined.
#[test]
fn an_exact_retry_converges_after_a_refused_stale_confirm_named_the_reserved_slot() {
    for (stale_confirm, commit) in [(false, false), (false, true), (true, false), (true, true)] {
        let arm = format!("stale confirm {stale_confirm}, commit {commit}");
        let store = seeded();
        let mut host = client(&store);
        let first = read(&mut host);
        publish_named(&mut host, &mut set(None), &first, own(), None, named(0, 1)).unwrap();

        let mut possible = set(Some(named(0, 1)));
        let start = read(&mut host);
        let known = Some(named(0, 1));
        publish_named(&mut host, &mut possible, &start, own(), known, named(1, 2)).unwrap();
        let mut stage = staged(&mut possible, named(0, 3));
        assert_eq!(
            stage.slot(),
            0,
            "premise: the stage reserves the freed slot"
        );

        if stale_confirm {
            assert_eq!(
                confirm(&mut host, &mut possible, &start, own()).map(|_| ()),
                Err(WriteRefused::Store(StoreError::Refused(Refusal::Condition))),
                "premise: a Confirm on the first read fails on the record version"
            );
        }
        let current = read(&mut host);
        let settled = confirm(&mut host, &mut possible, &current, own()).unwrap();
        assert!(possible.admits(&stage), "{arm}: the stage keeps its slot");
        assert_eq!(
            (possible.slots(), possible.quarantined()),
            (vec![1], &[][..]),
            "{arm}: the settling success drops no slot this tenure wrote"
        );

        let proof = (&cut(3), CaptureEpoch::default());
        let known = (own(), Some(named(1, 2)));
        store.schedule(Arm::Timeout { commit });
        assert_eq!(
            publish(&mut host, &mut possible, &settled, known, proof, &mut stage).map(|_| ()),
            Err(WriteRefused::Store(StoreError::Unknown)),
            "premise: the first Publish's outcome is unknown"
        );
        let current = read(&mut host);
        let retry = publish(&mut host, &mut possible, &current, known, proof, &mut stage);
        assert_eq!(
            (
                retry.map(|_| ()),
                stored(&store).1.checkpoint,
                possible.slots(),
                possible.quarantined()
            ),
            (Ok(()), Some(named(0, 3)), vec![0], &[1u32][..]),
            "{arm}: the exact retry converges on the stage"
        );
    }
}

/// `ReservedBeforeWrite`, `UniqueCapture`: given a reservation and the cut's copy, [`StagedCheckpoint::encode`]
/// produces a stage with the same slot, units and name as [`StagedCheckpoint::new`] over the set and the copied
/// entries, and the set admits the encoded stage's unit writes. While a reservation holds the set's one free slot,
/// a second reservation attempt returns `Busy`. A refused encode returns its reservation; the set's release of that
/// reservation frees the slot, leaves the quarantine empty and keeps the capture number spent.
#[test]
fn a_reserved_stage_encodes_off_the_set_as_one_built_over_it() {
    let crc = Crc32c::detect();
    let entries = crate::storage::recovery::checkpoint_tests::entries(40);
    let mut cut = Cut::new();
    for entry in &entries {
        cut.push(entry, &EngineBudget::unlimited()).unwrap();
    }
    cut.save(Vec::new().into());
    let checkpoint = |capture| Checkpoint {
        shard: shard(),
        session: SESSION,
        capture,
    };
    let mut over = set(Some(named(0, 1)));
    let built = StagedCheckpoint::new(
        (crc, crate::storage::device::BlockWrite::Atomic),
        &mut over,
        (checkpoint(2), &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();

    let mut possible = set(Some(named(0, 1)));
    let reservation = possible.reserve_stage(checkpoint(2), &cut).unwrap();
    assert_eq!(possible.free_slot(), None, "the set holds one reservation");
    assert_eq!(
        possible.reserve_stage(checkpoint(3), &cut).err(),
        Some(ReserveRefusal::Busy)
    );
    let staged = StagedCheckpoint::encode(
        (crc, crate::storage::device::BlockWrite::Atomic),
        reservation,
        (&cut, &mut Vec::new()),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert!(possible.admits(&staged));
    assert_eq!(staged.slot(), built.slot());
    assert_eq!(staged.named(), built.named());
    assert!(staged.units() == built.units());
    staged.abandon(&mut possible);
    assert_eq!(
        possible.free_slot(),
        Some(1),
        "an unexposed stage frees its slot"
    );

    let reservation = possible.reserve_stage(checkpoint(3), &cut).unwrap();
    let (refusal, reservation) = StagedCheckpoint::encode(
        (crc, crate::storage::device::BlockWrite::Atomic),
        reservation,
        (&cut, &mut Vec::new()),
        &EngineBudget::new(UNIT_LEN),
    )
    .expect_err("the budget holds one unit");
    assert_eq!(refusal, StageRefusal::Memory);
    assert_eq!(
        possible.free_slot(),
        None,
        "a refused encode keeps the reservation"
    );
    possible.release(reservation);
    assert_eq!(possible.free_slot(), Some(1));
    assert!(possible.quarantined().is_empty());
    assert_eq!(
        possible.reserve_stage(checkpoint(3), &cut).err(),
        Some(ReserveRefusal::Capture),
        "a released reservation's capture number stays spent"
    );
    let _ = possible.reserve_stage(checkpoint(4), &cut).unwrap();

    // A refused reservation leaves the set as it was.
    let mut full = set(Some(named(0, 1)));
    for slot in 1..full.layout().slots {
        full.submit(Some(slot));
    }
    let before = (full.slots(), full.free_slot());
    assert_eq!(
        full.reserve_stage(checkpoint(2), &cut).err(),
        Some(ReserveRefusal::Placement(PlacementRefusal::NoFreeSlot))
    );
    assert_eq!((full.slots(), full.free_slot()), before);
}

/// A reserved stage over `cut` in a fresh set, encoded into `kept` under `budget`.
fn staged_into(
    cut: &Cut,
    kept: &mut Units,
    budget: EngineBudget,
) -> Result<StagedCheckpoint, StageRefusal> {
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 2,
    };
    let mut possible = set(Some(named(0, 1)));
    let reservation = possible.reserve_stage(checkpoint, cut).unwrap();
    StagedCheckpoint::encode(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        reservation,
        (cut, kept),
        &budget,
    )
    .map_err(|(refusal, _)| refusal)
}

/// A stage takes its units from the kept unit buffers in order and keeps the rest, and the budget counts the kept
/// buffers with the stage's units, [`PER_UNIT`] bytes each: a budget of twice the stage's units keeps a second
/// stage's worth of buffers, a budget of the stage's units alone frees the buffers past them, and one byte less
/// refuses the stage. Kept buffers that number more than twice the stage's units are freed down to the stage's units
/// under any budget, so the stage leaves none. Each stage holds the units of a stage built in fresh buffers.
#[test]
fn a_stage_takes_its_units_from_the_kept_buffers_under_the_budget_with_them() {
    let entries = crate::storage::recovery::checkpoint_tests::entries(40);
    let mut cut = Cut::new();
    for entry in &entries {
        cut.push(entry, &EngineBudget::unlimited()).unwrap();
    }
    cut.save(Vec::new().into());
    let fresh = staged_into(&cut, &mut Vec::new(), EngineBudget::unlimited()).unwrap();
    let needed = fresh.units().len();
    assert!(needed > 1);
    let scrambled =
        |count: usize| -> Units { (0..count).map(|_| Box::new([0xA5; UNIT_LEN])).collect() };
    let pointers = |units: &[Box<[u8; UNIT_LEN]>]| -> Vec<*const u8> {
        units.iter().map(|unit| unit.as_ptr()).collect()
    };
    for (kept_count, budget, left) in [
        (2 * needed, usize::MAX, needed),
        (2 * needed, 2 * needed * PER_UNIT, needed),
        (2 * needed, 2 * needed * PER_UNIT - 1, 0),
        (2 * needed, needed * PER_UNIT, 0),
        (2 * needed + 1, usize::MAX, 0),
        (needed - 1, needed * PER_UNIT, 0),
    ] {
        let mut kept = scrambled(kept_count);
        let before = pointers(&kept);
        let staged = staged_into(&cut, &mut kept, EngineBudget::new(budget)).unwrap();
        assert!(
            staged.units() == fresh.units(),
            "{kept_count} kept, budget {budget}"
        );
        assert_eq!(kept.len(), left, "{kept_count} kept, budget {budget}");
        let reused = needed.min(kept_count);
        assert_eq!(pointers(staged.units())[..reused], before[..reused]);
        if left > 0 {
            assert_eq!(pointers(&kept), before[needed..needed + left]);
        }
    }
    let mut kept = scrambled(2 * needed);
    assert_eq!(
        staged_into(&cut, &mut kept, EngineBudget::new(needed * PER_UNIT - 1)).err(),
        Some(StageRefusal::Memory)
    );
}

/// `LATER` identifies the session for attempt 2 of generation 3.
const LATER: u64 = (3 << 32) | 4;

fn attached_as(
    write: BlockWrite,
    pair: Option<(Shard, u64)>,
) -> crate::storage::Storage<crate::storage::test_platform::TestPlatform> {
    let s = suffix_storage();
    if let Some(pair) = pair {
        s.set_attached_pair(pair).unwrap();
    }
    s.set_block_write(write).unwrap();
    s
}

fn opened_record(shard: Shard, attempts: u32) -> Shared {
    let store = Shared::new();
    let seeded = ShardRecord {
        shard,
        attempts,
        checkpoint: Some(prior()),
        cut: 40,
        ..record()
    };
    client(&store).create_shard(seeded).unwrap();
    store
}

fn record_state(store: &Shared, shard: Shard) -> (Version, u64) {
    let store = store.0.borrow();
    let key = Key::Shard(shard);
    (store.current(&key).unwrap().version, store.requests(&key))
}

fn log_state(
    s: &crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
) -> (bool, Suffix) {
    s.with_suffix(|log| (log.is_open(), log.recorded()))
        .unwrap()
}

#[test]
fn an_opening_over_an_earlier_tenures_read_and_set_is_refused_on_a_later_tenures_storage() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let earlier = attached_as(write, Some((shard(), SESSION)));
        let current = (read(&mut host), own());
        let opened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&earlier, &[]),
            open_bounds(),
        )
        .0;
        let (retained, opened) = opened.expect("premise: the earlier tenure opens its suffix");
        assert!(opened, "premise: the earlier tenure's log opens");
        let mine = suffix(SESSION, 40, 40, 44);
        assert_eq!(retained.value().ancestry.as_slice(), &[mine], "premise");
        let later = attached_as(write, Some((shard(), LATER)));
        let before = record_state(&store, shard());
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained.clone(), own()),
            (&later, &[]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        assert_eq!(log_state(&later), (false, suffix(0, 0, 0, 0)), "{write:?}");
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained.clone(), own()),
            (&later, &[(SESSION, 42)]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        assert_eq!(log_state(&later), (false, suffix(0, 0, 0, 0)), "{write:?}");
        let generation = (4 << 32) | (SESSION & u64::from(u32::MAX));
        let elsewhere = attached_as(write, Some((shard(), generation)));
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained.clone(), own()),
            (&elsewhere, &[]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        assert_eq!(
            log_state(&elsewhere),
            (false, suffix(0, 0, 0, 0)),
            "{write:?}"
        );
        later.set_attached_pair((shard(), SESSION)).unwrap();
        let control = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained, own()),
            (&later, &[]),
            open_bounds(),
        )
        .0;
        assert!(control.expect("the control opens").1, "{write:?}");
        assert_eq!(log_state(&later), (true, mine), "{write:?}");
    }
}

#[test]
fn a_later_storage_that_publishes_the_earlier_pair_opens_the_earlier_tenures_read_and_set() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let earlier = attached_as(write, Some((shard(), SESSION)));
        let current = (read(&mut host), own());
        let opened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&earlier, &[]),
            open_bounds(),
        )
        .0;
        let (retained, _) = opened.expect("premise: the earlier tenure opens its suffix");
        let later = attached_as(write, Some((shard(), SESSION)));
        let before = record_state(&store, shard());
        let reopened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained, own()),
            (&later, &[]),
            open_bounds(),
        )
        .0;
        let opened = reopened.expect("the earlier pair admits the open").1;
        assert!(opened, "{write:?}: the earlier pair opens the log");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        let reopened = (true, suffix(SESSION, 40, 40, 44));
        assert_eq!(
            log_state(&later),
            reopened,
            "{write:?}: under the earlier session"
        );
    }
}

#[test]
fn an_opening_with_a_set_and_a_record_of_another_shard_is_refused() {
    let other = Shard::new(shard().get() + 1).unwrap();
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(other, 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((other, SESSION), layout, Some(prior()));
        let current = host.read::<ShardRecord>(Key::Shard(other)).unwrap();
        let attached = attached_as(write, Some((shard(), SESSION)));
        let before = record_state(&store, other);
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current.clone(), own()),
            (&attached, &[]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(record_state(&store, other), before, "{write:?}");
        assert_eq!(
            log_state(&attached),
            (false, suffix(0, 0, 0, 0)),
            "{write:?}"
        );
        let matching = attached_as(write, Some((other, SESSION)));
        let control = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current, own()),
            (&matching, &[]),
            open_bounds(),
        )
        .0;
        assert!(control.expect("the control opens").1, "{write:?}");
        assert_eq!(
            log_state(&matching),
            (true, suffix(SESSION, 40, 40, 44)),
            "{write:?}"
        );
    }
}

#[test]
fn an_opening_under_the_attached_pair_over_a_read_its_set_does_not_hold_is_refused_unplaced() {
    let other = Shard::new(shard().get() + 1).unwrap();
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(other, 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let foreign = host.read::<ShardRecord>(Key::Shard(other)).unwrap();
        let attached = attached_as(write, Some((shard(), SESSION)));
        let before = record_state(&store, other);
        let set = format!("{possible:?}");
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (foreign, own()),
            (&attached, &[]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(format!("{possible:?}"), set, "{write:?}: the set stays");
        assert_eq!(record_state(&store, other), before, "{write:?}");
        assert_eq!(
            log_state(&attached),
            (false, suffix(0, 0, 0, 0)),
            "{write:?}: the log stays unplaced"
        );
    }
}

#[test]
fn an_opening_under_the_attached_pair_over_its_own_suffix_under_another_owners_target_is_refused_unchanged()
 {
    let other_owner = Target {
        owner: Host::new(OWNER + 1).unwrap(),
        ..own()
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let earlier = attached_as(write, Some((shard(), SESSION)));
        let current = (read(&mut host), own());
        let opened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&earlier, &[]),
            open_bounds(),
        )
        .0;
        let (retained, _) = opened.expect("premise: the tenure reserves its suffix");
        let mine = suffix(SESSION, 40, 40, 44);
        assert_eq!(retained.value().ancestry.as_slice(), &[mine], "premise");
        assert_ne!(Target::of(retained.value()), other_owner, "premise");
        let unused = attached_as(write, Some((shard(), SESSION)));
        let before = record_state(&store, shard());
        let set = format!("{possible:?}");
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained.clone(), other_owner),
            (&unused, &[]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(format!("{possible:?}"), set, "{write:?}: the set stays");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        assert_eq!(
            log_state(&unused),
            (false, suffix(0, 0, 0, 0)),
            "{write:?}: the log stays unplaced"
        );
        let control = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained, own()),
            (&unused, &[]),
            open_bounds(),
        )
        .0;
        assert!(control.expect("the control opens").1, "{write:?}");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        assert_eq!(log_state(&unused), (true, mine), "{write:?}");
    }
}

#[test]
fn an_opening_on_a_storage_with_a_verdict_and_no_attached_pair_is_refused() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let current = read(&mut host);
        let bare = attached_as(write, None);
        assert_eq!(bare.attached_pair(), None, "premise: no pair is published");
        let before = record_state(&store, shard());
        let refused = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current.clone(), own()),
            (&bare, &[]),
            open_bounds(),
        )
        .0;
        assert_eq!(refused.map(|_| ()), Err(WriteRefused::Tenure), "{write:?}");
        assert_eq!(record_state(&store, shard()), before, "{write:?}");
        assert_eq!(log_state(&bare), (false, suffix(0, 0, 0, 0)), "{write:?}");
        bare.set_attached_pair((shard(), SESSION)).unwrap();
        let control = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current, own()),
            (&bare, &[]),
            open_bounds(),
        )
        .0;
        assert!(control.expect("the control opens").1, "{write:?}");
    }
}

#[test]
fn an_opening_over_a_later_tenures_read_and_set_is_refused_on_an_earlier_tenures_storage() {
    let generation = (2 << 32) | (LATER & u64::from(u32::MAX));
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 2);
        let mut host = client(&store);
        let second = Target {
            attempts: 2,
            ..own()
        };
        let layout = *suffix_set(2).layout();
        let mut possible = PossiblyNamed::new((shard(), LATER), layout, Some(prior()));
        let current = read(&mut host);
        assert_eq!(
            suffix_start(current.value()),
            40,
            "premise: a placed log reads 40"
        );
        let before = record_state(&store, shard());
        for earlier in [SESSION, generation] {
            assert!(earlier < LATER, "premise: the storage's session precedes");
            let attached = attached_as(write, Some((shard(), earlier)));
            let refused = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current.clone(), second),
                (&attached, &[]),
                open_bounds(),
            )
            .0;
            let refused = refused.map(|_| ());
            assert_eq!(refused, Err(WriteRefused::Tenure), "{write:?} {earlier:#x}");
            let after = record_state(&store, shard());
            assert_eq!(after, before, "{write:?} {earlier:#x}");
            let log = log_state(&attached);
            assert_eq!(log, (false, suffix(0, 0, 0, 0)), "{write:?} {earlier:#x}");
        }
        let matching = attached_as(write, Some((shard(), LATER)));
        let control = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (current, second),
            (&matching, &[]),
            open_bounds(),
        )
        .0;
        assert!(control.expect("the control opens").1, "{write:?}");
        assert_eq!(
            log_state(&matching),
            (true, suffix(LATER, 40, 40, 44)),
            "{write:?}"
        );
    }
}

#[test]
fn an_opening_over_the_log_its_tenure_opened_returns_unopened_with_no_request() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let attached = attached_as(write, Some((shard(), SESSION)));
        let current = (read(&mut host), own());
        let first = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&attached, &[]),
            open_bounds(),
        )
        .0;
        let (retained, opened) = first.expect("premise: the tenure opens its suffix");
        assert!(opened, "premise: the log opens");
        let before = (record_state(&store, shard()), log_state(&attached));
        assert_eq!(before.1, (true, suffix(SESSION, 40, 40, 44)), "premise");
        let again = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (retained, own()),
            (&attached, &[]),
            open_bounds(),
        )
        .0;
        let (_, opened) = again.expect("the open over the tenure's open log is unrefused");
        assert!(!opened, "{write:?}: the call opens nothing");
        let after = (record_state(&store, shard()), log_state(&attached));
        assert_eq!(after, before, "{write:?}");
    }
}

/// A log that never opened opens only at a suffix that starts at or above `suffix_floor` of the record. Over a
/// settled set, an own suffix starting below the floor yields `Err(WriteRefused::Manifest)` and one starting at it
/// opens. While another slot stays possibly named the set names no floor, and the opening returns the read with
/// `false` at either start. No row sends a request, and each unopened log stays unplaced.
#[test]
fn an_opening_over_an_own_suffix_that_starts_below_the_cut_is_refused_with_the_log_unopened() {
    let rows = [(false, 39), (false, 40), (true, 39), (true, 40)];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (busy, start) in rows {
            let recorded = suffix(SESSION, start, start, 44);
            let store = Shared::new();
            let seeded = ShardRecord {
                attempts: 1,
                checkpoint: Some(prior()),
                cut: 40,
                ancestry: crate::failover::records::Ancestry::new(&[recorded]).unwrap(),
                ..record()
            };
            client(&store).create_shard(seeded).unwrap();
            let mut host = client(&store);
            let layout = *suffix_set(1).layout();
            let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
            if busy {
                // A write naming slot 1 whose outcome is unknown keeps that slot possibly named.
                let _ = possible.submit(Some(1));
            }
            let attached = attached_as(write, Some((shard(), SESSION)));
            let current = read(&mut host);
            assert_eq!(
                settled_floor(&possible, current.value()),
                (!busy).then_some(40),
                "premise: a settled set names the record's floor, its cut, and a busy set names none"
            );
            let before = record_state(&store, shard());
            let opened = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, own()),
                (&attached, &[]),
                open_bounds(),
            )
            .0;
            let opened = opened.map(|(_, opened)| opened);
            let after = (record_state(&store, shard()), log_state(&attached));
            let case = format!("{write:?}, busy {busy}, start {start}");
            let unopened = (false, suffix(0, 0, 0, 0));
            match (busy, start) {
                (true, _) => {
                    assert_eq!(opened, Ok(false), "{case}: the busy set opens no log");
                    assert_eq!(after, (before, unopened), "{case}: no request, no log");
                }
                (false, 40) => {
                    assert_eq!(opened, Ok(true), "{case}: the control opens at the cut");
                    assert_eq!(after, (before, (true, recorded)), "{case}");
                }
                (false, _) => {
                    assert_eq!(opened, Err(WriteRefused::Manifest), "{case}");
                    assert_eq!(after, (before, unopened), "{case}: no request, no log");
                }
            }
        }
    }
}

/// The opening's layout refusal and its coordinate refusal precede the certification of a predecessor's suffix. The
/// record is a successor's whose chain holds the predecessor's suffix, certified to its start, and the opening is
/// given that suffix's end, so a certification is due. A refused opening sends no request and leaves the log
/// unplaced. The layout refusals cover differing prefix sizes, differing slot widths at the same prefix size, and
/// a bound layout that fails its floor. Certification commits when storage admits the layout and the named
/// checkpoint fits its slot.
#[test]
fn an_opening_refused_for_its_layout_or_its_checkpoints_coordinates_certifies_no_predecessor() {
    let loaded = *suffix_set(2).layout();
    let wider = Layout {
        units: loaded.units + 1,
        ..loaded
    };
    assert_eq!(wider.check_floor(), Ok(()));
    // One entry more than the slots hold: the layout keeps the storage's units and fails its floor.
    let unfloored = Layout {
        entries: loaded.entries + 1,
        ..loaded
    };
    assert!(unfloored.check_floor().is_err());
    let (fitting, past) = (prior(), named(loaded.slots, 0));
    assert!(
        named_slot(&unfloored, &fitting).is_some(),
        "premise: the named slot fits the layout that fails its floor"
    );
    let other_shape = Layout {
        units: loaded.units,
        ..layout(loaded.slot_units + 1)
    };
    assert_eq!(other_shape.check_floor(), Ok(()));
    assert!(named_slot(&other_shape, &fitting).is_some());
    let bad_units = [0, loaded.slot_units + 1].map(|units| NamedCheckpoint { units, ..fitting });
    assert!(loaded.prefix_unit(fitting.slot, 0).is_some());
    assert!(
        bad_units
            .iter()
            .all(|named| named_slot(&loaded, named).is_none())
    );
    let layout_refused = Some(WriteRefused::Layout);
    let coordinates_refused = Some(WriteRefused::Manifest);
    let rows = [
        ("unadmitted", (loaded, wider), fitting, layout_refused),
        (
            "different slot width",
            (loaded, other_shape),
            fitting,
            layout_refused,
        ),
        (
            "zero units",
            (loaded, loaded),
            bad_units[0],
            coordinates_refused,
        ),
        (
            "units past the slot",
            (loaded, loaded),
            bad_units[1],
            coordinates_refused,
        ),
        (
            "below its floor",
            (unfloored, unfloored),
            fitting,
            layout_refused,
        ),
        (
            "past the slots",
            (loaded, loaded),
            past,
            Some(WriteRefused::Manifest),
        ),
        ("control", (loaded, loaded), fitting, None),
    ];
    let predecessor = suffix(SESSION, 40, 40, 44);
    let ends = [(SESSION, 42)];
    let second = Target {
        attempts: 2,
        ..own()
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (row, (bound, layout), checkpoint, refused) in rows {
            let store = Shared::new();
            let seeded = ShardRecord {
                attempts: 2,
                checkpoint: Some(checkpoint),
                cut: 40,
                ancestry: crate::failover::records::Ancestry::new(&[predecessor]).unwrap(),
                ..record()
            };
            client(&store).create_shard(seeded).unwrap();
            let mut host = client(&store);
            let mut possible = PossiblyNamed::new((shard(), LATER), layout, Some(checkpoint));
            let attached = suffix_storage_binding(Some(bound));
            attached.set_attached_pair((shard(), LATER)).unwrap();
            attached.set_block_write(write).unwrap();
            assert_eq!(
                attached.admits_layout(&layout),
                bound == layout,
                "premise: {write:?}, {row}: the storage admits the layout the attach bound"
            );
            let current = read(&mut host);
            let before = record_state(&store, shard());
            let opened = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, second),
                (&attached, &ends),
                open_bounds(),
            )
            .0;
            let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
            let after = (record_state(&store, shard()), log_state(&attached));
            let case = format!("{write:?}, {row}, {refused:?}");
            match refused {
                Some(refusal) => {
                    assert_eq!(opened, Err(refusal), "{case}");
                    let unopened = (false, suffix(0, 0, 0, 0));
                    assert_eq!(after, (before, unopened), "{case}: no request, no log");
                }
                None => {
                    let own_suffix = suffix(LATER, 44, 44, 48);
                    let chain = [suffix(SESSION, 40, 42, 44), own_suffix];
                    let chain = crate::failover::records::Ancestry::new(&chain).unwrap();
                    assert_eq!(opened, Ok((chain, true)), "{case}: the control certifies");
                    assert_eq!(after.1, (true, own_suffix), "{case}: the control's log");
                    // One request certifies the predecessor's suffix and one reserves the tenure's.
                    assert_eq!(after.0.1, before.1 + 2, "{case}: the control's requests");
                }
            }
        }
    }
}

/// `open_suffix` requires a named checkpoint with `slot < layout.slots` and `units` in `1..=layout.slot_units`
/// before it reserves a suffix.
#[test]
fn an_opening_over_a_checkpoint_whose_coordinates_do_not_fit_the_layout_reserves_nothing() {
    let layout = *suffix_set(1).layout();
    let fitting = named(layout.slots - 1, 0);
    let past = named(layout.slots, 0);
    let wide = NamedCheckpoint {
        units: layout.slot_units + 1,
        ..fitting
    };
    let cases = [
        (past, Some("one unit in a slot past the layout's slots")),
        (wide, Some("more units than a slot holds")),
        (fitting, None),
    ];
    let own_suffix = suffix(SESSION, 40, 40, 44);
    let chains = [&[][..], &[own_suffix][..]];
    let writes = [BlockWrite::Atomic, BlockWrite::Sealed];
    for (write, chain) in writes
        .into_iter()
        .flat_map(|write| chains.map(|c| (write, c)))
    {
        for (checkpoint, refused) in cases {
            let store = Shared::new();
            let seeded = ShardRecord {
                attempts: 1,
                checkpoint: Some(checkpoint),
                cut: 40,
                ancestry: crate::failover::records::Ancestry::new(chain).unwrap(),
                ..record()
            };
            client(&store).create_shard(seeded).unwrap();
            let mut host = client(&store);
            let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(checkpoint));
            let attached = attached_as(write, Some((shard(), SESSION)));
            let current = read(&mut host);
            let before = record_state(&store, shard());
            let opened = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, own()),
                (&attached, &[]),
                open_bounds(),
            )
            .0;
            let opened = opened.map(|(_, opened)| opened);
            let after = (record_state(&store, shard()), log_state(&attached));
            let reserved = chain.len();
            if let Some(why) = refused {
                let refusal = Err(WriteRefused::Manifest);
                assert_eq!(opened, refusal, "{write:?} {reserved}: {why}");
                let unopened = (false, suffix(0, 0, 0, 0));
                let unchanged = (before, unopened);
                assert_eq!(after, unchanged, "{write:?} {reserved}: {why}: no request");
            } else {
                assert_eq!(opened, Ok(true), "{write:?} {reserved}: the control opens");
                assert_eq!(after.1, (true, own_suffix), "{write:?} {reserved}: its log");
                // The control reserves its suffix by one write where the record holds none.
                assert_eq!(after.0 == before, reserved == 1, "{write:?} {reserved}");
            }
        }
    }
}

/// The log maps each block to a prefix unit by the set's layout, so it opens only over the layout the storage's
/// attach bound, equal in every field, and only where that layout passes its floor. Each row binds one layout, or
/// none, and opens under another: three four-unit slots bound and three two-unit slots over the same metadata
/// units offered, whose delta region starts six units lower; the same with one more metadata unit offered; a
/// layout that fails its floor bound and offered, which the floor check alone refuses; and no layout bound, under
/// which the storage admits no suffix work, the layout over its own metadata units included. The named
/// checkpoint's slot and unit count fit every offered layout, so the layout alone decides.
#[test]
fn an_opening_under_a_layout_the_attached_volume_does_not_admit_is_refused_before_any_request() {
    let loaded = *suffix_set(1).layout();
    let narrow = Layout {
        slot_units: 2,
        entries: crate::failover::records::UNIT_ENTRIES as u32,
        ..loaded
    };
    let wider = Layout {
        units: loaded.units + 1,
        ..loaded
    };
    assert_eq!(
        (narrow.check_floor(), wider.check_floor()),
        (Ok(()), Ok(()))
    );
    assert_eq!(
        (narrow.units, narrow.slots),
        (loaded.units, loaded.slots),
        "premise: the narrow layout keeps the metadata units and the slot count"
    );
    // One entry more than the slots hold: the layout keeps the storage's units and fails its floor.
    let unfloored = Layout {
        entries: loaded.entries + 1,
        ..loaded
    };
    assert!(unfloored.check_floor().is_err());
    for layout in [loaded, narrow, wider, unfloored] {
        let fits = named_slot(&layout, &prior());
        assert!(fits.is_some(), "premise: slot 0 fits {layout:?}");
    }
    let rows = [
        ("another slot width", Some(loaded), narrow),
        ("another unit count", Some(loaded), wider),
        ("below its floor", Some(unfloored), unfloored),
        ("none bound", None, loaded),
    ];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (row, bound, refused) in rows {
            let attached = suffix_storage_binding(bound);
            attached.set_attached_pair((shard(), SESSION)).unwrap();
            attached.set_block_write(write).unwrap();
            let store = opened_record(shard(), 1);
            let mut host = client(&store);
            let current = read(&mut host);
            let before = record_state(&store, shard());
            let mut possible = PossiblyNamed::new((shard(), SESSION), refused, Some(prior()));
            let opened = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current.clone(), own()),
                (&attached, &[]),
                open_bounds(),
            )
            .0;
            let opened = opened.map(|(_, opened)| opened);
            assert_eq!(opened, Err(WriteRefused::Layout), "{write:?} {row}");
            let after = (record_state(&store, shard()), log_state(&attached));
            let unopened = (false, suffix(0, 0, 0, 0));
            assert_eq!(
                after,
                (before, unopened),
                "{write:?} {row}: no request, no log"
            );
            // The same record opens on a storage whose attach bound the layout the set offers.
            let admitting = suffix_storage_binding(Some(loaded));
            admitting.set_attached_pair((shard(), SESSION)).unwrap();
            admitting.set_block_write(write).unwrap();
            let mut possible = PossiblyNamed::new((shard(), SESSION), loaded, Some(prior()));
            let control = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, own()),
                (&admitting, &[]),
                open_bounds(),
            )
            .0;
            let control = control.map(|(_, opened)| opened);
            assert_eq!(control, Ok(true), "{write:?} {row}: the control opens");
        }
    }
}

#[test]
fn an_opening_and_a_step_under_bounds_the_rule_refuses_return_the_refusal_before_any_request() {
    let loaded = *suffix_set(1).layout();
    let region = delta_blocks(&loaded);
    let admitted = SuffixBounds {
        step: 6,
        margin: 5,
        ..open_bounds()
    };
    assert_eq!((region, admitted.admitted_over(region)), (16, Ok(())));
    let unqueued = SuffixLimits {
        queue_blocks: 0,
        ..admitted.limits
    };
    let rows = [
        (
            SuffixBounds {
                limits: unqueued,
                ..admitted
            },
            BoundsRefusal::Limits,
        ),
        (
            SuffixBounds {
                margin: 4,
                ..admitted
            },
            BoundsRefusal::Margin { margin: 4, span: 5 },
        ),
        (
            SuffixBounds {
                step: 5,
                ..admitted
            },
            BoundsRefusal::Step { step: 5, span: 5 },
        ),
        (
            SuffixBounds {
                step: 17,
                ..admitted
            },
            BoundsRefusal::Region {
                step: 17,
                margin: 5,
                region: 16,
            },
        ),
        (
            SuffixBounds {
                step: 16,
                margin: 16,
                ..admitted
            },
            BoundsRefusal::Region {
                step: 16,
                margin: 16,
                region: 16,
            },
        ),
    ];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (bounds, refusal) in rows {
            let row = format!("{write:?}, {refusal:?}");
            let refused = WriteRefused::Bounds(refusal);
            let attached = attached_as(write, Some((shard(), SESSION)));
            let store = opened_record(shard(), 1);
            let mut host = client(&store);
            let current = read(&mut host);
            let before = record_state(&store, shard());
            let mut possible = PossiblyNamed::new((shard(), SESSION), loaded, Some(prior()));
            let tenure = (current.clone(), own());
            let (opened, spent) =
                open_suffix(&mut host, &mut possible, tenure, (&attached, &[]), bounds);
            let opened = opened.map(|(_, opened)| opened);
            assert_eq!((opened, spent), (Err(refused), false), "{row}: the opening");
            let tenure = (current.clone(), own());
            let (stepped, due) = suffix_step(&mut host, &mut possible, tenure, &attached, bounds);
            let stepped = stepped.err();
            assert_eq!((stepped, due), (Some(refused), None), "{row}: the step");
            let after = (record_state(&store, shard()), log_state(&attached));
            let unopened = (false, suffix(0, 0, 0, 0));
            assert_eq!(after, (before, unopened), "{row}: no request, no log");
            let tenure = (current, own());
            let control =
                open_suffix(&mut host, &mut possible, tenure, (&attached, &[]), admitted).0;
            let Ok((committed, true)) = control else {
                panic!("{row}: the control opens: {control:?}")
            };
            let reserved = suffix(SESSION, 40, 40, 46);
            assert_eq!(log_state(&attached), (true, reserved), "{row}: the control");
            let tenure = (committed, own());
            let (stepped, due) = suffix_step(&mut host, &mut possible, tenure, &attached, admitted);
            assert_eq!(due, Some(SuffixDue::default()), "{row}: the control's step");
            let held =
                stepped.unwrap_or_else(|refused| panic!("{row}: the control's step: {refused:?}"));
            let cursors = attached.with_suffix(|log| {
                let mut unit = Box::new([0; crate::storage::recovery::delta::UNIT_LEN]);
                for at in 0..2 {
                    let insert = Record::Insert(entry(at, 1, 8 * at as u64));
                    log.append(0, &insert).expect("premise: a reserved block");
                    log.seal_cut();
                    let lsn = log.take(&mut unit).expect("premise: the sealed block");
                    log.written(lsn);
                }
                let uncertified = log.durable() > log.recorded().certified;
                let extends = log.needs_extension(bounds.margin);
                (log.head(), log.durable(), uncertified && extends)
            });
            let due = Ok((42, 42, true));
            assert_eq!(
                cursors, due,
                "premise: {row}: a certification and an extension are due"
            );
            let before = (record_state(&store, shard()), log_state(&attached));
            let tenure = (held.clone(), own());
            let (stepped, due) = suffix_step(&mut host, &mut possible, tenure, &attached, bounds);
            let stepped = stepped.err();
            assert_eq!(
                (stepped, due),
                (Some(refused), None),
                "{row}: the opened log's step"
            );
            let after = (record_state(&store, shard()), log_state(&attached));
            assert_eq!(after, before, "{row}: no certification, no reservation");
            let tenure = (held, own());
            let (stepped, _) = suffix_step(&mut host, &mut possible, tenure, &attached, admitted);
            let chain = stepped.map(|read| read.value().ancestry.as_slice().to_vec());
            let raised = suffix(SESSION, 40, 42, 48);
            assert_eq!(
                chain,
                Ok(vec![raised]),
                "{row}: the control certifies and extends"
            );
            let requests = record_state(&store, shard()).1 - before.0.1;
            let control = (requests, log_state(&attached));
            assert_eq!(
                control,
                (1, (true, raised)),
                "{row}: the control's one write of both ends"
            );
        }
    }
}

#[test]
fn a_reservation_under_a_layout_that_fails_its_floor_is_refused_before_any_request() {
    use crate::failover::records::LayoutRefusal;
    let floored = *suffix_set(1).layout();
    let few = Layout {
        slots: floored.slots - 1,
        ..floored
    };
    let wide = Layout {
        entries: floored.entries + 1,
        ..floored
    };
    let short = Layout {
        units: layout(floored.slot_units).units - 1,
        ..floored
    };
    assert_eq!(floored.check_floor(), Ok(()));
    let refusals = [few, wide, short].map(|layout| layout.check_floor().unwrap_err());
    assert!(
        matches!(
            refusals,
            [
                LayoutRefusal::TooFewSlots { .. },
                LayoutRefusal::SlotUnits { .. },
                LayoutRefusal::BelowFloor { .. }
            ]
        ),
        "{refusals:?}"
    );
    let (first, longer) = (suffix(SESSION, 0, 0, 4), suffix(SESSION, 0, 0, 8));
    // Each reservation: the chain its record holds, whether the record names a checkpoint, whether the caller's
    // target is the record's own, and the suffix asked for.
    let reservations = [
        ("append", &[][..], true, true, first),
        ("extension", &[first][..], true, true, longer),
        ("another target", &[][..], true, false, first),
        ("no checkpoint", &[][..], false, true, first),
    ];
    let layouts = [
        ("two slots", few),
        ("entry cap past the slot width", wide),
        ("prefix short of the slots", short),
        ("floored", floored),
    ];
    let mut observed = Vec::new();
    for (row, layout) in layouts {
        for (kind, chain, named, held, reserved) in reservations {
            let store = Shared::new();
            let seeded = ShardRecord {
                attempts: 1,
                checkpoint: named.then(prior),
                ancestry: crate::failover::records::Ancestry::new(chain).unwrap(),
                ..record()
            };
            client(&store).create_shard(seeded).unwrap();
            let mut host = client(&store);
            let target = Target {
                attempts: if held { 1 } else { 2 },
                ..own()
            };
            let mut possible = PossiblyNamed::new((shard(), SESSION), layout, named.then(prior));
            let current = read(&mut host);
            let before = record_state(&store, shard());
            let outcome = reserve_unbound(&mut host, &mut possible, (&current, target), reserved)
                .map(|read| read.value().ancestry.as_slice().to_vec());
            let after = record_state(&store, shard());
            observed.push((row, kind, outcome, after.0 == before.0, after.1 - before.1));
        }
    }
    // A target other than the record's is refused `Tenure` and a record that names no checkpoint `Chain`, each
    // ahead of the layout's floor, so those two rows read the same under every layout.
    let refused = |row, kind, refusal| (row, kind, Err(refusal), true, 0);
    let unfloored = |row| {
        [
            refused(row, "append", WriteRefused::Layout),
            refused(row, "extension", WriteRefused::Layout),
            refused(row, "another target", WriteRefused::Tenure),
            refused(row, "no checkpoint", WriteRefused::Chain),
        ]
    };
    let expected = [
        unfloored("two slots").to_vec(),
        unfloored("entry cap past the slot width").to_vec(),
        unfloored("prefix short of the slots").to_vec(),
        vec![
            ("floored", "append", Ok(vec![first]), false, 1),
            ("floored", "extension", Ok(vec![longer]), false, 1),
            refused("floored", "another target", WriteRefused::Tenure),
            refused("floored", "no checkpoint", WriteRefused::Chain),
        ],
    ]
    .concat();
    assert_eq!(
        observed, expected,
        "each row: the outcome, whether the record's version stayed, and the store requests sent"
    );
}

/// The tenure opens its log, writes two blocks through it, publishes at the cut a pass of its own storage sealed
/// behind them, and opens again. The cut is the attached log's head, inside its open suffix, so the Publish raises
/// the record's floor past the suffix's start with the log at that floor. The second opening leaves the open log as
/// it is and returns the read with `false` and no request: the floor refusal is for a log that never opened.
#[test]
fn an_opening_over_the_tenures_open_log_is_unrefused_once_the_cut_passed_its_suffixs_start() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let attached = attached_as(write, Some((shard(), SESSION)));
        let layout = *suffix_set(1).layout();
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let current = (read(&mut host), own());
        let first = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&attached, &[]),
            open_bounds(),
        )
        .0;
        let (retained, opened) = first.expect("premise: the tenure opens its suffix");
        assert!(opened, "premise: the log opens");
        let own_suffix = suffix(SESSION, 40, 40, 44);
        assert_eq!(log_state(&attached), (true, own_suffix), "premise");
        let write_blocks = |blocks: std::ops::Range<u64>| {
            attached.with_suffix(|log| {
                let mut unit = Box::new([0; crate::storage::recovery::delta::UNIT_LEN]);
                for at in blocks {
                    let insert = Record::Insert(entry(at as usize, 1, 8 * at));
                    log.append(0, &insert).expect("premise: a reserved block");
                    log.seal_cut();
                    let lsn = log.take(&mut unit).expect("premise: the sealed block");
                    log.written(lsn);
                }
                (log.head(), log.durable())
            })
        };
        assert_eq!(
            write_blocks(0..2),
            Ok((42, 42)),
            "premise: {write:?}: the attached log wrote two blocks"
        );
        let counter = attached
            .start_capture(4, true, 4)
            .expect("premise: the storage's own pass starts");
        assert!(drain(&attached).is_empty(), "premise: no member to capture");
        let proof = attached
            .cut_intact((shard(), SESSION), counter)
            .expect("premise: the pass walked every slot");
        assert_eq!(
            (proof.cut(), log_state(&attached)),
            (42, (true, own_suffix)),
            "premise: {write:?}: the pass sealed its cut at the attached log's head"
        );
        let mut stage = staged(&mut possible, named(1, counter));
        let published = publish(
            &mut host,
            &mut possible,
            &retained,
            (own(), Some(prior())),
            (&proof, attached.capture_epoch()),
            &mut stage,
        )
        .expect("premise: the tenure's Publish at a cut inside its suffix commits");
        assert_eq!(
            (published.value().cut, published.value().ancestry.as_slice()),
            (42, &[own_suffix][..]),
            "premise: the Publish raises the cut and keeps the suffix"
        );
        assert_eq!(
            settled_floor(&possible, published.value()),
            Some(42),
            "premise: the floor passed the suffix's start"
        );
        for (head, durable) in [(42, 42), (43, 43), (44, 43)] {
            let case = format!("{write:?}, head {head}, durable {durable}, floor 42");
            if (head, durable) == (43, 43) {
                write_blocks(2..3).unwrap();
            }
            if head > durable {
                let sealed = attached.with_suffix(|log| {
                    let insert = Record::Insert(entry(3, 1, 24));
                    log.append(0, &insert).expect("premise: a reserved block");
                    log.seal_cut()
                });
                assert_eq!(
                    sealed,
                    Ok(head),
                    "premise: {case}: a block sealed and unwritten"
                );
            }
            let queued = (usize::from(head > durable), 0);
            let cursors = || attached.with_suffix(|log| (log.head(), log.durable(), log.queued()));
            assert_eq!(cursors(), Ok((head, durable, queued)), "premise: {case}");
            let before = record_state(&store, shard());
            let again = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (published.clone(), own()),
                (&attached, &[]),
                open_bounds(),
            )
            .0;
            assert_eq!(
                cursors(),
                Ok((head, durable, queued)),
                "{case}: reopen preserves both cursors and the queued block"
            );
            assert_eq!(again.map(|(_, opened)| opened), Ok(false), "{case}");
            let after = (record_state(&store, shard()), log_state(&attached));
            assert_eq!(after, (before, (true, own_suffix)), "{case}");
        }
    }
}

/// The tenure publishes at its reserved end after writing every reserved block, so the Publish drops its suffix from
/// the record. A second opening on the same storage returns the published read with `false` and preserves the record
/// and the log. The 16-block reservation places the cut at the log's bound: the tenure's store step returns the
/// handoff signal and the unchanged chain, and an append returns `Exhausted`. After the four-block reservation the
/// step records a four-block suffix from the cut, and an append returns a position in the cut's block. The
/// successor's opening then returns `true` with its suffix recorded behind that chain.
#[test]
fn a_second_opening_after_a_publish_at_the_reserved_end_reserves_nothing_and_the_successor_opens() {
    use crate::storage::recovery::suffix::SuffixRefusal;
    let layout = *suffix_set(1).layout();
    let region = crate::storage::recovery::delta::blocks(&layout);
    assert_eq!(region, 16, "premise: the delta region holds 16 blocks");
    // An unwritten last block leaves `durable` one block behind `head`.
    let rows = [BlockWrite::Atomic, BlockWrite::Sealed]
        .map(|write| [(write, region, false), (write, 4, false), (write, 4, true)]);
    for (write, step, unwritten) in rows.into_iter().flatten() {
        let case = format!("{write:?}, a reservation of {step} blocks, unwritten {unwritten}");
        let bounds = SuffixBounds {
            step,
            ..open_bounds()
        };
        let attached = attached_as(write, Some((shard(), SESSION)));
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let current = (read(&mut host), own());
        let first = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&attached, &[]),
            bounds,
        )
        .0;
        let (retained, opened) = first.expect("premise: the tenure opens its suffix");
        let end = 40 + step;
        assert!(opened, "premise: {case}: the log opens");
        let reserved = (true, suffix(SESSION, 40, 40, end));
        assert_eq!(log_state(&attached), reserved, "premise: {case}");
        let cut = attached.with_suffix(|log| {
            let mut unit = Box::new([0; crate::storage::recovery::delta::UNIT_LEN]);
            for at in 0..step {
                let insert = Record::Insert(entry(at as usize, 1, 8 * at));
                log.append(0, &insert).expect("premise: a reserved block");
                log.seal_cut();
                if unwritten && at + 1 == step {
                    break;
                }
                let lsn = log.take(&mut unit).expect("premise: the sealed block");
                log.written(lsn);
            }
            log.seal_cut()
        });
        assert_eq!(
            cut,
            Ok(end),
            "premise: {case}: the head at the reserved end"
        );
        let mut proof = walked_at(1);
        proof.cut_at(end);
        let intact = proof.intact((shard(), SESSION), CaptureEpoch::default());
        let mut stage = staged(&mut possible, named(1, 1));
        let published = publish(
            &mut host,
            &mut possible,
            &retained,
            (own(), Some(prior())),
            (&intact.unwrap(), CaptureEpoch::default()),
            &mut stage,
        )
        .expect("premise: the tenure's Publish at its reserved end commits");
        assert_eq!(
            (published.value().cut, published.value().ancestry.as_slice()),
            (end, &[][..]),
            "premise: {case}: the Publish at the reserved end drops the tenure's suffix"
        );
        let before = (record_state(&store, shard()), log_state(&attached));
        let queued = (usize::from(unwritten), 0);
        let cursors = || attached.with_suffix(|log| (log.head(), log.durable(), log.queued()));
        let durable = end - u64::from(unwritten);
        assert_eq!(cursors(), Ok((end, durable, queued)), "premise: {case}");
        let again = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (published.clone(), own()),
            (&attached, &[]),
            bounds,
        )
        .0;
        assert_eq!(
            cursors(),
            Ok((end, durable, queued)),
            "{case}: reopen preserves both cursors and the queued block"
        );
        let second = again.map(|(read, opened)| (*read.value(), opened));
        let after = (record_state(&store, shard()), log_state(&attached));
        let (stepped, due) = suffix_step_under_refused_bounds(
            &mut host,
            &mut possible,
            (published.clone(), own()),
            &attached,
            bounds,
        );
        let continued = stepped.map(|read| read.value().ancestry.as_slice().to_vec());
        let insert = Record::Insert(entry(99, 1, 800));
        let wrote = attached.with_suffix(|log| log.append(0, &insert).map(|at| at >> LSN_SHIFT));
        let mut successor = client(&store);
        let viewed = read(&mut successor);
        let started = successor
            .bump(&viewed)
            .expect("premise: the successor's bump");
        let started = started.committed().clone();
        let later = attached_as(write, Some((shard(), LATER)));
        let mut set = PossiblyNamed::new((shard(), LATER), layout, started.value().checkpoint);
        let target = Target {
            attempts: 2,
            ..own()
        };
        let opening = open_suffix_under_refused_bounds(
            &mut successor,
            &mut set,
            (started, target),
            (&later, &[]),
            bounds,
        )
        .0;
        let opening =
            opening.map(|(read, opened)| (read.value().ancestry.as_slice().to_vec(), opened));
        let (kept, handoff, admitted, mine) = if step == region {
            // The 16-block reservation places the cut at the log's bound; the four-block reservation leaves 12
            // blocks past the cut.
            let exhausted = Err(SuffixRefusal::Exhausted);
            (vec![], true, exhausted, suffix(LATER, end, end, end + step))
        } else {
            let continuation = suffix(SESSION, end, end, end + step);
            let behind = suffix(LATER, end + step, end + step, end + 2 * step);
            (vec![continuation], false, Ok(end), behind)
        };
        let signals = SuffixDue {
            handoff,
            publication: false,
        };
        let chain: Vec<_> = kept.iter().copied().chain([mine]).collect();
        assert_eq!(
            (second, after, opening),
            (Ok((*published.value(), false)), before, Ok((chain, true))),
            "{case}: the second opening's result, the record's version and requests with the log after it, and \
             the successor's opening"
        );
        assert_eq!(
            (continued, due, wrote),
            (Ok(kept), Some(signals), Ok(admitted)),
            "{case}: the chain the tenure's step leaves, its signals, and the live log's next append"
        );
        assert_eq!(log_state(&later), (true, mine), "{case}");
    }
}

#[test]
fn a_second_opening_after_a_publish_at_the_last_cut_refuses_spent_and_keeps_the_record_and_the_open_log()
 {
    use crate::storage::LSN_LIMIT;
    let layout = *suffix_set(1).layout();
    let bounds = open_bounds();
    let end = LSN_LIMIT + 1;
    let start = end - bounds.step;
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let attached = attached_as(write, Some((shard(), SESSION)));
        let store = Shared::new();
        let seeded = ShardRecord {
            attempts: 1,
            checkpoint: Some(prior()),
            cut: start,
            ..record()
        };
        crate::storage::store_tests::seed_shard(&store, seeded);
        let mut host = client(&store);
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let current = (read(&mut host), own());
        let (first, decided) = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&attached, &[]),
            bounds,
        );
        let (retained, opened) = first.expect("premise: the tenure opens its suffix");
        assert!(opened && !decided, "premise: {write:?}: the log opens");
        let reserved = (true, suffix(SESSION, start, start, end));
        assert_eq!(log_state(&attached), reserved, "premise: {write:?}");
        let cut = attached.with_suffix(|log| {
            let mut unit = Box::new([0; crate::storage::recovery::delta::UNIT_LEN]);
            for at in 0..bounds.step {
                let insert = Record::Insert(entry(at as usize, 1, 8 * at));
                log.append(0, &insert).expect("premise: a reserved block");
                log.seal_cut();
                let lsn = log.take(&mut unit).expect("premise: the sealed block");
                log.written(lsn);
            }
            log.seal_cut()
        });
        assert_eq!(cut, Ok(end), "premise: {write:?}: the head at the end");
        let mut proof = walked_at(1);
        proof.cut_at(end);
        let intact = proof.intact((shard(), SESSION), CaptureEpoch::default());
        let mut stage = staged(&mut possible, named(1, 1));
        let published = publish(
            &mut host,
            &mut possible,
            &retained,
            (own(), Some(prior())),
            (&intact.unwrap(), CaptureEpoch::default()),
            &mut stage,
        )
        .expect("premise: the tenure's Publish at the last cut commits");
        assert_eq!(
            (published.value().cut, published.value().ancestry.as_slice()),
            (end, &[][..]),
            "premise: {write:?}: the Publish drops the tenure's suffix"
        );
        let state = || {
            let head = attached.with_suffix(|log| log.head());
            (record_state(&store, shard()), log_state(&attached), head)
        };
        let before = state();
        let (again, decided) = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            (published, own()),
            (&attached, &[]),
            bounds,
        );
        assert_eq!(
            (again.map(|_| ()), decided),
            (Err(WriteRefused::Spent), true),
            "{write:?}: the second opening"
        );
        assert_eq!(state(), before, "{write:?}: the record and the open log");
        assert_eq!(
            before.1, reserved,
            "{write:?}: the log stands as its tenure opened it"
        );
    }
}

#[test]
fn a_replay_reads_disjoint_ranges_over_each_chain_the_record_admits_and_a_takeover_starts_at_or_behind_the_old_end()
 {
    use crate::failover::records::{Ancestry, Record as _};
    use crate::storage::recovery::delta::blocks;
    use crate::storage::recovery::delta_replay::lsns;
    let shared = |ranges: &[std::ops::Range<u64>]| {
        let pairs = (0..ranges.len()).flat_map(|at| (0..at).map(move |below| (below, at)));
        pairs
            .filter(|&(a, b)| {
                ranges[a].start.max(ranges[b].start) < ranges[a].end.min(ranges[b].end)
            })
            .count()
    };
    let regions = [1, 2, 4, 16].map(|region| {
        let layout = Layout {
            units: layout(4).units + region,
            ..layout(4)
        };
        assert_eq!(blocks(&layout), region);
        layout
    });
    let read_ranges = |chain: &[Suffix], cut: u64, layout: &Layout| -> Vec<_> {
        chain
            .iter()
            .map(|suffix| lsns(suffix, cut, layout))
            .collect()
    };
    let ends: Vec<(u64, u64)> = (0..6)
        .flat_map(|start| (0..6).map(move |end| (start, end)))
        .collect();
    let (mut admitted, mut refused_sharing) = (0u64, 0u64);
    for cut in [0, 2] {
        let mut judge = |chain: &[Suffix]| {
            let record = ShardRecord {
                attempts: 3,
                checkpoint: Some(prior()),
                cut,
                ancestry: Ancestry::new(chain).unwrap(),
                ..record()
            };
            let decoded = ShardRecord::decode(&record.encode());
            for layout in &regions {
                let sharing = shared(&read_ranges(chain, cut, layout));
                match &decoded {
                    Ok(decoded) => {
                        assert_eq!(decoded.ancestry.as_slice(), chain);
                        assert_eq!(
                            sharing,
                            0,
                            "{chain:?} from the cut {cut} over {} blocks",
                            blocks(layout)
                        );
                    }
                    Err(_) => refused_sharing += u64::from(sharing > 0),
                }
            }
            admitted += u64::from(decoded.is_ok());
        };
        let level =
            |at: u64, (start, end): (u64, u64)| suffix((3 << 32) | (2 * at + 2), start, start, end);
        for &first in &ends {
            for &second in &ends {
                judge(&[level(0, first), level(1, second)]);
                for &third in &ends {
                    judge(&[level(0, first), level(1, second), level(2, third)]);
                }
            }
        }
    }
    assert!(
        admitted > 0 && refused_sharing > 0,
        "the record admits {admitted} chains, and {refused_sharing} readings of the chains it refuses share an LSN"
    );

    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let store = opened_record(shard(), 1);
        let mut host = client(&store);
        let layout = *suffix_set(1).layout();
        let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
        let earlier = attached_as(write, Some((shard(), SESSION)));
        let current = (read(&mut host), own());
        let opened = open_suffix_under_refused_bounds(
            &mut host,
            &mut possible,
            current,
            (&earlier, &[]),
            open_bounds(),
        );
        let (retained, opened) = opened.0.expect("the earlier tenure opens its suffix");
        assert!(opened, "{write:?}");
        let old = suffix(SESSION, 40, 40, 44);
        assert_eq!(retained.value().ancestry.as_slice(), &[old], "{write:?}");
        let insert = Record::Insert(entry(99, 1, 800));
        let tail = earlier.with_suffix(|log| log.append(0, &insert).map(|_| log.recorded()));
        assert_eq!(
            tail,
            Ok(Ok(old)),
            "{write:?}: the earlier tenure takes a record above its certified end"
        );

        let mut successor = client(&store);
        let viewed = read(&mut successor);
        let started = successor.bump(&viewed).expect("the takeover's bump");
        let started = started.committed().clone();
        assert_eq!(suffix_start(started.value()), old.end, "{write:?}");
        let later = attached_as(write, Some((shard(), LATER)));
        let mut set = PossiblyNamed::new((shard(), LATER), layout, started.value().checkpoint);
        let target = Target {
            attempts: 2,
            ..own()
        };
        let bumped = started.clone();
        let opening = open_suffix_under_refused_bounds(
            &mut successor,
            &mut set,
            (started, target),
            (&later, &[]),
            open_bounds(),
        );
        let (committed, opened) = opening.0.expect("the successor opens its suffix");
        assert!(opened, "{write:?}");
        let before = record_state(&store, shard());
        let (stale, _) = suffix_step_under_refused_bounds(
            &mut successor,
            &mut set,
            (bumped, target),
            &later,
            open_bounds(),
        );
        let stale = stale.map(|read| read.value().ancestry);
        assert!(
            matches!(stale, Err(WriteRefused::Store(StoreError::Successor(_)))),
            "{write:?}: a step over the read ahead of the successor's reservation continues at the cut, inside \
             the old suffix's range, and the successor rule refuses the chain: {stale:?}"
        );
        assert_eq!(
            record_state(&store, shard()),
            before,
            "{write:?}: the refusal precedes every store request"
        );
        let stored = read(&mut successor);
        let chain = stored.value().ancestry.as_slice();
        assert_eq!(chain, committed.value().ancestry.as_slice(), "{write:?}");
        assert_eq!(chain.len(), 2, "{write:?}");
        assert_eq!(chain[0], old, "{write:?}: the earlier suffix keeps its end");
        assert!(
            chain[1].start >= old.end,
            "{write:?}: the takeover's suffix {:?} starts at or behind the old end",
            chain[1]
        );
        let ranges = read_ranges(chain, stored.value().cut, &layout);
        assert_eq!(shared(&ranges), 0, "{write:?}: {ranges:?}");
    }
}

/// `open_suffix` reuses the tenure's recorded suffix only where it ends within the `J` blocks of the layout's delta
/// region from its start, the length a replay reads. A suffix one block longer is refused `Manifest` before any
/// request, a due certification included, and with the log unplaced. A suffix of `J` blocks is reused with no
/// reservation, and the same certification over it commits.
///
/// The bound counts from the suffix's start, also under a cut above that start. With the cut two blocks above the
/// start, a suffix one block past `start + J` ends within `cut + J` and is refused the same way: ahead of a due
/// certification, and over a busy set, which names no floor. Under that cut a suffix of `J` blocks passes the
/// bound: the due certification commits ahead of the floor refusal of the unopened log, and the busy set returns
/// the read with `false`.
#[test]
fn an_opening_over_an_own_suffix_longer_than_the_delta_region_is_refused_before_any_request() {
    use crate::failover::records::Ancestry;
    let layout = *suffix_set(1).layout();
    let region = crate::storage::recovery::delta::blocks(&layout);
    assert_eq!(region, 16, "premise: the delta region holds 16 blocks");
    let due = [(SESSION, 41)];
    let past_cut = [(SESSION, 43)];
    // Each row: the record's cut under a suffix that starts at 40, the blocks the suffix ends past `start + J`,
    // the ends to certify, and whether another slot stays possibly named.
    let rows = [
        (40, 1, &[][..], false),
        (40, 1, &due[..], false),
        (40, 0, &[][..], false),
        (40, 0, &due[..], false),
        (42, 1, &due[..], false),
        (42, 1, &[][..], true),
        (42, 0, &due[..], false),
        (42, 0, &past_cut[..], false),
        (42, 0, &[][..], false),
        (42, 0, &[][..], true),
    ];
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for (cut, over, ends, busy) in rows {
            let recorded = suffix(SESSION, 40, 40, 40 + region + over);
            assert!(
                recorded.end <= cut + region || cut == 40,
                "premise: under the higher cut the suffix ends within `cut + J`"
            );
            let store = Shared::new();
            let seeded = ShardRecord {
                attempts: 1,
                checkpoint: Some(prior()),
                cut,
                ancestry: Ancestry::new(&[recorded]).unwrap(),
                ..record()
            };
            client(&store).create_shard(seeded).unwrap();
            let mut host = client(&store);
            let mut possible = PossiblyNamed::new((shard(), SESSION), layout, Some(prior()));
            if busy {
                // A write naming slot 1 whose outcome is unknown keeps that slot possibly named.
                let _ = possible.submit(Some(1));
            }
            let attached = attached_as(write, Some((shard(), SESSION)));
            let current = read(&mut host);
            assert_eq!(
                settled_floor(&possible, current.value()),
                (!busy).then_some(cut),
                "premise: a settled set names the record's floor, its cut, and a busy set names none"
            );
            let before = record_state(&store, shard());
            let (opened, spent) = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, own()),
                (&attached, ends),
                open_bounds(),
            );
            let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
            let after = (record_state(&store, shard()), log_state(&attached));
            let case =
                format!("{write:?}, cut {cut}, {over} past the region, ends {ends:?}, busy {busy}");
            assert!(!spent, "{case}: the opening found a spent tenure");
            let unplaced = (false, suffix(0, 0, 0, 0));
            let kept = Ancestry::new(&[recorded]).unwrap();
            let below_floor = recorded.start < cut;
            match (over, ends.is_empty(), busy, below_floor) {
                (1, _, _, _) => {
                    assert_eq!(opened, Err(WriteRefused::Manifest), "{case}");
                    assert_eq!(after, (before, unplaced), "{case}: no request, no log");
                }
                (0, true, _, _) => {
                    let (expected, log) = match (busy, below_floor) {
                        (true, _) => (Ok((kept, false)), unplaced),
                        (false, true) => (Err(WriteRefused::Manifest), unplaced),
                        (false, false) => (Ok((kept, true)), (true, recorded)),
                    };
                    assert_eq!(
                        (opened, after),
                        (expected, (before, log)),
                        "{case}: no request"
                    );
                }
                (0, false, false, false) => {
                    let certified = suffix(SESSION, 40, 41, 40 + region);
                    let chain = Ancestry::new(&[certified]).unwrap();
                    assert_eq!(
                        opened,
                        Ok((chain, false)),
                        "{case}: the certification commits"
                    );
                    assert_eq!(after.0.1, before.1 + 1, "{case}: one request");
                    assert_ne!(after.0.0, before.0, "{case}: the record's version");
                }
                (0, false, false, true) => {
                    // The suffix passes the length bound, so the certification commits, and the log that never
                    // opened would start below the floor the cut names.
                    assert_eq!(opened, Err(WriteRefused::Manifest), "{case}");
                    assert_eq!(
                        (after.0.1, after.1),
                        (before.1 + 1, unplaced),
                        "{case}: the certification's one request, no log"
                    );
                    assert_ne!(after.0.0, before.0, "{case}: the record's version");
                    let certified = Suffix {
                        certified: ends[0].1,
                        ..recorded
                    };
                    assert_eq!(
                        stored(&store).1,
                        ShardRecord {
                            ancestry: Ancestry::new(&[certified]).unwrap(),
                            ..seeded
                        },
                        "{case}: only the certified end advances"
                    );
                    let current = read(&mut host);
                    let before = record_state(&store, shard());
                    let (retry, spent) = open_suffix_under_refused_bounds(
                        &mut host,
                        &mut possible,
                        (current, own()),
                        (&attached, &[]),
                        open_bounds(),
                    );
                    assert_eq!(
                        (retry.map(|(_, opened)| opened), spent),
                        (Err(WriteRefused::Manifest), false),
                        "{case}: retry"
                    );
                    assert_eq!(
                        (record_state(&store, shard()), log_state(&attached)),
                        (before, unplaced),
                        "{case}: retry"
                    );
                }
                row => unreachable!("{case}: no expectation for {row:?}"),
            }
        }
        let predecessor = suffix(SESSION, 40, 40, 44);
        let second = Target {
            attempts: 2,
            ..own()
        };
        let cut = 42;
        for over in [1, 0] {
            let recorded = suffix(LATER, 44, 44, 44 + region + over);
            let store = Shared::new();
            let seeded = ShardRecord {
                attempts: 2,
                checkpoint: Some(prior()),
                cut,
                ancestry: Ancestry::new(&[predecessor, recorded]).unwrap(),
                ..record()
            };
            client(&store).create_shard(seeded).unwrap();
            let mut host = client(&store);
            let mut possible = PossiblyNamed::new((shard(), LATER), layout, Some(prior()));
            let attached = attached_as(write, Some((shard(), LATER)));
            let current = read(&mut host);
            let before = record_state(&store, shard());
            let (opened, spent) = open_suffix_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, second),
                (&attached, &[(SESSION, cut)]),
                open_bounds(),
            );
            let opened = opened.map(|(read, opened)| (read.value().ancestry, opened));
            let after = (record_state(&store, shard()), log_state(&attached));
            let case = format!("{write:?}, a predecessor's suffix, {over} past the region");
            assert!(!spent, "{case}: the opening found a spent tenure");
            if over == 1 {
                assert_eq!(opened, Err(WriteRefused::Manifest), "{case}");
                let unplaced = (false, suffix(0, 0, 0, 0));
                assert_eq!(after, (before, unplaced), "{case}: no request, no log");
            } else {
                let certified = suffix(SESSION, 40, cut, 44);
                let chain = Ancestry::new(&[certified, recorded]).unwrap();
                assert_eq!(
                    opened,
                    Ok((chain, true)),
                    "{case}: the control certifies the predecessor's end at the record's cut"
                );
                let admitted = suffix(LATER, 44, 44, cut + region);
                assert_eq!(
                    after.1,
                    (true, admitted),
                    "{case}: the control's log, reserved to the capacity `floor + J`"
                );
                assert_eq!(after.0.1, before.1 + 1, "{case}: the control's one request");
            }
        }
    }
}

#[test]
fn a_reader_issues_no_command_over_a_block_at_or_above_a_closed_end() {
    use crate::storage::recovery::delta::BlockHole;
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let mut levels = dense_levels(0, count, &limits);
    levels.push(Vec::new());
    let (layout, ck, mut ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let first = ancestry[0];
    assert!(
        first.end > first.start + 2
            && ancestry.len() == 2
            && ancestry[1].session != first.session
            && ancestry[1].start == ancestry[1].end,
        "premise: a suffix of several blocks that an empty suffix of another session follows: {ancestry:?}"
    );
    let whole = suffix_reader(&layout, (ck, &ancestry), limits, routing(4)).bytes();
    ancestry[0].certified = first.start + 1;
    let (unit, region) = (
        IO_UNIT as u64,
        crate::storage::recovery::delta::blocks(&layout),
    );
    let delta = (layout.units - region) * unit;
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    let slot = SlotDecode::bytes(
        (ck.units, layout.slot_units),
        &limits,
        4,
        (WINDOWS, READ_LEN as usize),
    );
    let slot = slot.expect("premise: the slot's charge fits");
    let charge = |blocks: u64| slot + replayed_bytes(blocks, 1, &limits);
    assert_eq!(
        (whole, reader.bytes()),
        (charge(first.end - first.start), charge(1)),
        "the estimate of the open suffix charges each of its blocks, and the estimate of the closed one the \
         one block below the certified end, where the empty suffix behind it holds none"
    );
    let issued = drive(&mut reader, &bytes, |len| len - 1);
    let blocks: Vec<u64> = (issued.iter())
        .filter(|(range, _)| range.start() >= delta)
        .flat_map(|(range, _)| {
            let at = (range.start() - delta) / unit;
            at..at + u64::from(range.byte_len()) / unit
        })
        .collect();
    assert_eq!(
        blocks,
        [first.start % region],
        "the reader's one suffix command covers the one block below the certified end"
    );
    let slot = reader.load();
    let stops: Vec<(u64, BlockHole)> = (slot.suffix.tails.iter())
        .map(|hole| (hole.lsn, hole.cause))
        .collect();
    assert_eq!(stops, [(first.start + 1, BlockHole::Closed)]);
    assert_eq!(slot.suffix.unread, Vec::<u64>::new());
    assert!(slot.installable(), "{:?}", slot.suffix);
}

#[test]
fn a_second_read_below_a_closed_end_covers_the_blocks_of_its_first_read_alone() {
    let count = 300;
    let entries = entries(count);
    let mut limits = load_limits(count);
    limits.slot_count = 8 * count + 64;
    (limits.payload_end, limits.n_max) = (8 * limits.slot_count as u64, limits.slot_count);
    let mut levels = dense_levels(0, count, &limits);
    levels.push(Vec::new());
    let (layout, ck, mut ancestry, bytes) = suffix_image(&entries, &levels, (&[], false));
    let first = ancestry[0];
    ancestry[0].certified = first.start + 2;
    let (unit, region) = (
        IO_UNIT as u64,
        crate::storage::recovery::delta::blocks(&layout),
    );
    let delta = (layout.units - region) * unit;
    let below = DeviceRange::new(delta + first.start % region * unit, 2 * unit as u32).unwrap();
    let mut reader = suffix_reader(&layout, (ck, &ancestry), limits, routing(4));
    const ROUNDS: usize = 64;
    let (mut issued, mut rounds) = (Vec::new(), 0);
    while !reader.done() {
        assert!(
            rounds < ROUNDS,
            "stalled: the reader is not done after {ROUNDS} rounds of its reads and decode jobs, with {} \
             suffix reads issued",
            issued.len()
        );
        rounds += 1;
        while let Some(range) = reader.next_read() {
            let start = range.start() as usize;
            let mut read = bytes[start..start + range.byte_len() as usize].to_vec();
            if range.start() >= delta {
                if issued.is_empty() {
                    read[IO_UNIT - 1] ^= 1;
                }
                issued.push(range);
            }
            if let Some(job) = reader.completed(range, read).job() {
                reader.decode().landed(run(job));
            }
        }
        while let Some(job) = reader.decode().work() {
            reader.decode().landed(run(job));
        }
    }
    assert_eq!(
        issued,
        [below, below],
        "the first read and its second read cover the two blocks below the certified end and no other"
    );
    let slot = reader.load();
    assert_eq!(
        (
            &slot.suffix.unread,
            &slot.suffix.disputed,
            slot.suffix.missed
        ),
        (&vec![first.start], &vec![first.start], 1),
        "the block whose two reads differ is the one unread block"
    );
    assert!(!slot.installable(), "{:?}", slot.suffix);
}

#[test]
fn a_certification_raises_a_suffix_s_end_and_never_lowers_it() {
    let a = (3 << 32) | 2;
    let (store, mut host, own) = tenure(3, &[suffix(a, 0, 0, 10)]);
    let mut possible = suffix_set(3);
    for (end, stored_end) in [(5, 5), (7, 7), (6, 7)] {
        let current = read(&mut host);
        let committed =
            raise_certified(&mut host, &mut possible, (&current, own), (a, end)).unwrap();
        assert_eq!(
            committed.value().ancestry.as_slice(),
            &[suffix(a, 0, stored_end, 10)],
            "certified to {end}"
        );
        assert_eq!(stored(&store).1.ancestry, committed.value().ancestry);
    }
}

/// The load of a tenure established end 2 of its predecessor's suffix. A certification to 3 by that tenure, ahead of
/// its opening, is refused with no request while the record holds no suffix of the tenure, so the opening closes the
/// predecessor at 2. Behind the opening the same call raises the tenure's own suffix and leaves the predecessor's
/// end as it was.
#[test]
fn a_certification_raises_the_tenure_s_own_suffix_and_never_a_predecessor_s_past_its_load() {
    let predecessor = suffix(SESSION, 0, 0, 3);
    let session = SESSION + 2;
    let (store, mut host, own) = tenure(2, &[predecessor]);
    let mut possible =
        PossiblyNamed::new((shard(), session), *suffix_set(2).layout(), Some(prior()));
    let current = read(&mut host);
    let state = || (stored(&store), store.0.borrow().asked());
    let before = state();
    let early = certify(&mut host, &mut possible, (&current, own), 3);
    assert_eq!(early.map(drop), Err(WriteRefused::Chain));
    assert_eq!(state(), before, "the refusal sends no request");
    let s = suffix_storage();
    s.set_attached_pair((shard(), session)).unwrap();
    s.set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    let loaded: &[(u64, u64)] = &[(SESSION, 2)];
    let (opened, spent) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (current, own),
        (&s, loaded),
        open_bounds(),
    );
    let (current, opened) = opened.expect("the tenure opens its suffix");
    assert!(opened && !spent);
    let closed = Suffix {
        certified: 2,
        ..predecessor
    };
    let chain = |read: &Read<ShardRecord>| read.value().ancestry.as_slice().to_vec();
    assert_eq!(chain(&current), [closed, suffix(session, 3, 3, 7)]);
    let raised = certify(&mut host, &mut possible, (&current, own), 5).unwrap();
    assert_eq!(chain(&raised), [closed, suffix(session, 3, 5, 7)]);
}

/// A cold attach reads no predecessor's suffix. An opening on its value is refused with no request and no placement
/// over a record that names a suffix or a checkpoint of another session, and goes on over a record that holds none.
/// The value of a warm load that raised no end opens over each of the three records.
#[test]
fn an_opening_on_a_cold_attach_s_ends_is_refused_over_inherited_history_and_one_on_a_warm_load_s_opens()
 {
    let session = SESSION + 2;
    let own_name = NamedCheckpoint { session, ..prior() };
    let rows: [(&str, NamedCheckpoint, &[Suffix], bool); 3] = [
        (
            "another session's suffix",
            own_name,
            &[suffix(SESSION, 0, 0, 3)],
            true,
        ),
        ("another session's checkpoint", prior(), &[], true),
        ("its own checkpoint alone", own_name, &[], false),
    ];
    for (row, named, chain, inherits) in rows {
        for warm in [false, true] {
            let s = suffix_storage();
            s.set_attached_pair((shard(), session)).unwrap();
            s.set_block_write(crate::storage::device::BlockWrite::Atomic)
                .unwrap();
            let store = Shared::new();
            let record = ShardRecord {
                attempts: 2,
                checkpoint: Some(named),
                ancestry: Ancestry::new(chain).unwrap(),
                ..record()
            };
            crate::storage::store_tests::seed_shard(&store, record);
            let mut host = client(&store);
            let own = Target {
                attempts: 2,
                ..own()
            };
            let layout = *suffix_set(2).layout();
            let mut possible = PossiblyNamed::new((shard(), session), layout, Some(named));
            let current = read(&mut host);
            let state = || (stored(&store), store.0.borrow().asked());
            let before = state();
            let ends = match warm {
                true => LoadedEnds::assumed((shard(), session), record.active, &[]),
                false => LoadedEnds::cold((shard(), session), record.active),
            };
            let (opened, spent) = open_loaded_under_refused_bounds(
                &mut host,
                &mut possible,
                (current, own),
                (&s, &ends),
                open_bounds(),
            );
            let is_open = s.with_suffix(|log| log.is_open()).unwrap();
            let row = format!("{row}, warm {warm}");
            if inherits && !warm {
                assert_eq!(opened.map(drop), Err(WriteRefused::Tenure), "{row}");
                assert_eq!((spent, state()), (false, before), "{row}: no request");
                assert!(!is_open, "{row}: the log stays closed");
            } else {
                assert_eq!(opened.map(|(_, opened)| opened), Ok(true), "{row}");
                assert!(is_open, "{row}");
            }
        }
    }
}

#[test]
fn the_certain_end_is_the_larger_of_the_cut_and_the_own_first_suffix_s_certified_end() {
    let other = SESSION + 2;
    let rows: [(&[crate::failover::records::Suffix], u64, u64); 5] = [
        (&[], 9, 9),
        (&[suffix(SESSION, 4, 7, 20)], 9, 9),
        (&[suffix(SESSION, 4, 12, 20)], 9, 12),
        (&[suffix(other, 0, 30, 40)], 9, 9),
        (
            &[suffix(other, 0, 30, 40), suffix(SESSION, 40, 44, 60)],
            41,
            44,
        ),
    ];
    for (chain, cut, end) in rows {
        let stored = ShardRecord {
            cut,
            ancestry: Ancestry::new(chain).unwrap(),
            ..record()
        };
        assert_eq!(
            crate::storage::checkpoint::certain_end(&stored, SESSION),
            end,
            "{chain:?} at the cut {cut}"
        );
    }
}

fn replayed_bytes(blocks: u64, levels: usize, limits: &LoadLimits) -> usize {
    let bound = crate::storage::recovery::held::Bound {
        blocks,
        levels,
        slots: limits.slot_count,
        entries: limits.n_max,
        extents: limits.extents,
        tails: limits.tails,
    };
    bound.bytes(READ_LEN).expect("the replay's charge fits")
}
