//! A warm start over a predecessor's suffix `[0, 4)` certified to [`END`], with one block of it whole, unreadable,
//! or returned with two different images, by what the shard record holds behind that suffix.
//!
//! Block 0 stands below the end and holds the REMOVE of [`BELOW`]. One block at or above the end holds the REMOVE of
//! [`INVALIDATED`], whose INVALIDATE the owner acknowledged on its coverage page, an eviction's REMOVE, a REPLACE
//! and an INSERT. The two blocks beside it hold an eviction's REMOVE each.
//!
//! | The block | Behind the suffix | The start | Case |
//! |---|---|---|---|
//! | at the end or two above it, in each state | another session's suffix, opened warm | opens, applies nothing of it | [`another_sessions_suffix_closes_its_predecessors_end`] |
//! | at the end, in each state | another session's suffix, opened cold, or with no block | opens, applies nothing of it | [`another_sessions_suffix_closes_its_predecessors_end`] |
//! | just below the end, unreadable or disputed | another session's suffix | holds | [`a_block_below_a_closed_end_holds`] |
//! | at the end, unreadable | the same session's extension, a held start, a start with no suffix | holds | [`an_end_no_other_sessions_suffix_follows_stays_open`] |
//! | at the end, unwritten or disputed | nothing | the unwritten tail opens behind its second read, the disputed block holds | [`the_last_suffix_keeps_its_unwritten_tail_and_its_second_read`] |
//!
//! Behind a warm successor the blocks at and above the end land after the successor's load, as a deposed owner's
//! late writes do, so the arms that find such a block whole are the late write's. The cases of [`pair_alone`] run the
//! owner's restart alone, each start under a physical clock of its own.
//!
//! Each case runs the owner's restart and the standby's takeover on a volume of shared reach, and the owner's
//! restart on `Reach::Instance`. Three rows do not arise:
//!
//! - A takeover of a shard of single reach: `ShardRecord`'s decoder refuses a standby beside such a reach, and
//!   `Takeover::run` refuses a record that names no standby.
//! - A second suffix of one session: the record's decoder and `Ancestry::extends` admit rising sessions alone, so a
//!   tenure's later blocks extend its one suffix.
//! - A cold start that keeps the ancestry, in production: a record that names a checkpoint gives its start a warm
//!   source. The cold arms drop that source.

use crate::failover::evidence::Pair;
use crate::failover::records::{
    FIRST_SLOT_UNIT, NamedCheckpoint, ShardRecord, Suffix, VolumeRecord,
};
use crate::failover::restart::tests as restart_tests;
use crate::failover::restart::tests::{Stored, shard_now};
use crate::failover::retire::Target;
use crate::failover::serving::Machine;
use crate::failover::single_reach::tests::{Script, instance, restart_for, single};
use crate::failover::takeover::tests::{
    Card, Reservation, a_holds_c_registered, c_host, c_pair, d_host, designate_fresh_host,
    fence_owner, rewrite, stored_c, takeover_of,
};
use crate::host::renewal::Renewal;
use crate::storage::checkpoint::tests::{
    open_loaded_under_refused_bounds, open_suffix_under_refused_bounds,
};
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, WriteRefused, certify,
    reserve_unbound,
};
use crate::storage::device::sim::{Captured, Fault, Media, SimControl};
use crate::storage::device::{BlockWrite, DeviceStatus, Disk, Operation};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::Crc32c;
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::delta::{Block, Record};
use crate::storage::recovery::delta_tests::packed_at;
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{MAINTENANCE_LEN, attach_under, read_back, writes};
use crate::storage::warm_sim::{
    Manifest, acknowledged_invalidation, attach_successor, block_unit, fill_beside,
    invalidation_of, layout, manifest, object_key, payload_unit, removal_of, shard_store, storage,
    suffix_idle, tenure_replacing, tick,
};
use crate::storage::{
    EngineBudget, IO_UNIT, LoadRefusal, LoadedEnds, MetadataOutcome, ReadStatus, Readiness,
    ServingAuthority, Session, Storage,
};

use super::Volume;
use super::fence::Fenced;
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::report::WarmReport;
use super::warm_sim::{SUFFIX_LIMITS, predecessor_session};

mod pair_alone;

/// `START` is the first LSN of the owner's suffix and the record's cut.
const START: u64 = 0;
/// `END` is the certified end of the owner's suffix, and `BLOCKS` its reserved end.
const END: u64 = 1;
const BLOCKS: u64 = 4;

const EVICTED: u8 = 1;
const REPLACED: u8 = 2;
const INVALIDATED: u8 = 3;
const BELOW: u8 = 5;
/// `BESIDE` names the objects whose REMOVE the two other blocks at or above the end hold.
const BESIDE: [u8; 2] = [4, 6];
/// `FILLED` is the object the owner published behind its checkpoint, and `CAPTURED` counts the objects in it.
const FILLED: u8 = CAPTURED + 1;
const CAPTURED: u8 = 7;
/// `LATER_FILL` is the object the successor publishes.
const LATER_FILL: u8 = FILLED + 1;

/// `Path` names how each start behind the owner's loss takes its tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Path {
    /// The owner restarts on its volume of shared reach.
    Restart,
    /// C takes the volume over, and then the fresh host D.
    Takeover,
    /// The owner restarts on its device of `Reach::Instance`.
    InstanceRestart,
}

const PATHS: [Path; 3] = [Path::Restart, Path::Takeover, Path::InstanceRestart];

/// `State` names what the reads of one block return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Whole,
    /// The device fails every command that covers the block.
    Unreadable,
    /// The first read returns every byte XORed with `0x5A`, and a later read the block's bytes.
    Disputed,
    /// The block and those behind it hold the bytes they had ahead of the owner's suffix.
    Unwritten,
}

/// `Behind` names what the start ahead of the judged one leaves in the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// It loads warm, certifies the owner's suffix to `END`, records its suffix and publishes a fill.
    Warm,
    /// It attaches cold, records its suffix and publishes a fill.
    Cold,
    /// It loads warm, certifies the owner's suffix to `END` and records a suffix it writes no block of.
    Empty,
    /// No start ran, and the owner extended its suffix by two whole blocks.
    SameSession,
    /// Its load held on the unreadable block at `END`.
    Held,
    /// It loads warm and records no suffix.
    NoSuffix,
    /// No start ran.
    Nothing,
}

/// One arm: the block at `at` reads as `state` at the judged start, whose reads span `buffer` bytes at least.
#[derive(Debug, Clone, Copy)]
struct Arm {
    path: Path,
    behind: Behind,
    at: u64,
    state: State,
    buffer: u32,
}

/// The volume of the case: its media, the shard's store and the hosts' reservation, with the owner's entries.
struct Stage {
    path: Path,
    media: Media,
    records: Shared,
    reservation: std::rc::Rc<std::cell::RefCell<Reservation>>,
    named: NamedCheckpoint,
    entries: Vec<CaptureEntry>,
    replacement: Record,
    owner: u64,
}

/// What a start does once its load ends open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Answers,
    Records,
    RecordsAndFills,
    /// It records its suffix and publishes the evicted and the replaced key again ([`pair_alone::refills`]).
    RecordsAndRefills,
}

/// What one start shows.
#[derive(Debug)]
struct Shown {
    outcome: MetadataOutcome,
    warm: WarmReport,
    /// `droppable` is the volume's rule for a refusal whose checkpoint the host drops.
    droppable: bool,
    /// The certified ends the load hands to the suffix's open.
    ends: Vec<(u64, u64)>,
    /// The read submissions that held the block at `END`.
    issues: usize,
    /// The read submissions that held a block of the owner's suffix in `END..BLOCKS`.
    above: usize,
    /// The device's write commands and the store's write requests behind the start's own tenure.
    wrote: (usize, u64),
    media_kept: bool,
    /// The record's manifest once the start took its tenure, and behind the load.
    manifests: [Manifest; 2],
    answers: Vec<(u8, Answer)>,
    /// The slot and the device unit of the start's own fill.
    filled: Option<(usize, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Bytes(Vec<u8>),
    Missing,
    Other(String),
}

/// Object `n`'s first publication: four metadata bytes, then the body.
fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

fn replaced() -> Vec<u8> {
    [&object_key(REPLACED)[..4], &[!REPLACED; 40][..]].concat()
}

fn unit_range(unit: usize) -> std::ops::Range<usize> {
    unit * IO_UNIT..(unit + 1) * IO_UNIT
}

fn block_range(lsn: u64) -> std::ops::Range<usize> {
    unit_range(block_unit(lsn) as usize)
}

/// The record of `store`'s shard with the possibly named set of the tenure it names.
fn tenured(store: &Shared) -> (crate::storage::store::Read<ShardRecord>, PossiblyNamed) {
    let read = client(store).read::<ShardRecord>(Key::Shard(shard()));
    let read = read.expect("premise: the shard's record reads");
    let record = read.value();
    let session =
        crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
    let possible = PossiblyNamed::new((shard(), session), layout(), record.checkpoint);
    (read, possible)
}

impl Stage {
    /// The owner publishes objects 1 to `FILLED` and a second version of `REPLACED`. Its record names a checkpoint
    /// of objects 1 to `CAPTURED`, and it acknowledges the INVALIDATE of `INVALIDATED`.
    fn new(path: Path) -> Self {
        let replacing = Some((REPLACED, replaced()));
        let (a, replacement) = tenure_replacing(predecessor_session(), FILLED, content, replacing);
        let captured: Vec<CaptureEntry> = (a.entries.iter())
            .filter(|entry| entry.key != object_key(FILLED))
            .cloned()
            .collect();
        let mut possible = PossiblyNamed::new((shard(), a.named.session), layout(), None);
        let checkpoint = Checkpoint {
            shard: shard(),
            session: a.named.session,
            capture: a.named.capture,
        };
        let staged = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            &mut possible,
            (checkpoint, &captured),
            &EngineBudget::unlimited(),
        );
        let staged = staged.expect("premise: the checkpoint of the captured objects encodes");
        let named = staged.named();
        let slot = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units);
        for (unit, bytes) in (slot as usize..).zip(staged.units()) {
            a.media.borrow_mut()[unit_range(unit)].copy_from_slice(&bytes[..]);
        }
        let records = match path {
            Path::Restart | Path::Takeover => shard_store(named, false),
            Path::InstanceRestart => {
                let shard = ShardRecord {
                    checkpoint: Some(named),
                    ..restart_tests::shard_record(4)
                };
                let volume = VolumeRecord {
                    layout: layout(),
                    ..restart_tests::volume_record()
                };
                let records = restart_tests::store(shard, volume);
                rewrite(&records, |record| single(record, instance()));
                records
            }
        };
        acknowledged_invalidation(&records, object_key(INVALIDATED));
        Self {
            path,
            media: a.media,
            records,
            reservation: a_holds_c_registered(),
            named,
            entries: a.entries,
            replacement: replacement.expect("premise: the replacement's record"),
            owner: a.named.session,
        }
    }

    fn entry(&self, n: u8) -> &CaptureEntry {
        let entry = self.entries.iter().find(|entry| entry.key == object_key(n));
        entry.expect("premise: the owner published the object")
    }

    /// The owner reserves its suffix up to `end`: its first call records the suffix and a later one extends it.
    fn reserves(&self, end: u64) {
        let (read, mut possible) = tenured(&self.records);
        let suffix = Suffix {
            session: self.owner,
            start: START,
            certified: START,
            end,
        };
        let own = Target::of(read.value());
        let mut client = client(&self.records);
        let reserved = reserve_unbound(&mut client, &mut possible, (&read, own), suffix);
        reserved.expect("premise: the owner reserves its suffix");
    }

    fn certifies(&self) {
        let (read, mut possible) = tenured(&self.records);
        let own = Target::of(read.value());
        let mut client = client(&self.records);
        let certified = certify(&mut client, &mut possible, (&read, own), END);
        certified.expect("premise: the owner certifies its suffix");
    }

    /// The owner's blocks from LSN 0 to `end`, the one at `changes` holding the four changes the module names.
    fn blocks(&self, changes: u64, end: u64) -> Vec<Vec<u8>> {
        let four = vec![
            invalidation_of(self.entry(INVALIDATED)),
            removal_of(self.entry(EVICTED)),
            self.replacement.clone(),
            Record::Insert(self.entry(FILLED).clone()),
        ];
        let mut beside = BESIDE.iter().map(|n| vec![removal_of(self.entry(*n))]);
        let mut sequence = 0..;
        (START..end)
            .map(|lsn| {
                let records = match lsn {
                    START => vec![removal_of(self.entry(BELOW))],
                    _ if lsn == changes => four.clone(),
                    _ => (beside.next()).unwrap_or_else(|| vec![removal_of(self.entry(BELOW))]),
                };
                let block = Block {
                    shard: shard(),
                    session: self.owner,
                    lsn,
                };
                let packed = packed_at(block, sequence.by_ref().zip(&records).take(records.len()));
                assert_eq!(packed.len(), 1, "premise: the records fill one block");
                packed[0].to_vec()
            })
            .collect()
    }

    fn land(&self, from: u64, blocks: &[Vec<u8>]) {
        for (lsn, bytes) in (from..).zip(blocks) {
            self.media.borrow_mut()[block_range(lsn)].copy_from_slice(bytes);
        }
    }

    /// Takes the next tenure by the case's path, and returns its authority with the pair it holds the volume under.
    fn tenure(&self) -> (ServingAuthority, Pair) {
        let records = &mut client(&self.records);
        let bounds = bounds_of(limits());
        let own = restart_tests::own();
        let taken = match self.path {
            Path::Restart => {
                let mut card = Card::new(own, &self.reservation);
                restart_tests::restart()
                    .run(records, &restart_tests::sample(), &mut card)
                    .unwrap_or_else(|refused| panic!("premise: the restart: {refused:?}"))
            }
            Path::Takeover => {
                let first = shard_now(&self.records).standby == Some(c_host());
                let (host, pair, local) = if first {
                    (c_host(), c_pair(), stored_c())
                } else {
                    let fresh = designate_fresh_host(&self.records);
                    (d_host(), fresh.pair(), Stored(Ok(fresh)))
                };
                let mut card = Card::new(pair, &self.reservation);
                fence_owner(&self.records);
                takeover_of(&self.records, host)
                    .run(records, &local, &mut card)
                    .unwrap_or_else(|refused| panic!("premise: the takeover: {refused:?}"))
            }
            Path::InstanceRestart => {
                let holder = restart_tests::restart().holder;
                let run = restart_for(holder, instance()).run(
                    records,
                    &restart_tests::sample(),
                    &mut Script::new(own),
                );
                let (restarted, _) =
                    run.unwrap_or_else(|refused| panic!("premise: the restart: {refused:?}"));
                // The sequence hands its result to the host's bring-up alone, so the authority is built from the
                // pair and the warm source that result holds, under the session an equal bump activates.
                let prior = restarted.session().target().attempts - 1;
                let shard = restart_tests::shard_record(prior);
                let twin = restart_tests::store(shard, restart_tests::volume_record());
                let bumped = client(&twin).bump(&tenured(&twin).0);
                let bumped = bumped.expect("premise: the equal record takes the bump");
                let session = Session::activate(bumped).expect("premise: a session");
                assert_eq!(&session, restarted.session());
                let machine = Machine::new(bounds, &session);
                let mut authority =
                    ServingAuthority::new(bounds, machine, Box::new(ZeroClock), session)
                        .laid_out(layout());
                authority.pending_fence = Some(Fenced::assumed_record_for(own));
                authority.warm = restarted.warm().cloned().map(Box::new);
                return (authority, own);
            }
        };
        let own = taken.fenced().own();
        let (authority, _) = ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
        (authority, own)
    }
}

/// The read submissions of `control` whose range holds the block at `lsn`.
fn reads_of(control: &SimControl, lsn: u64) -> usize {
    let at = block_range(lsn).start as u64;
    let covers = |event: &&Captured| match event {
        Captured::Submitted {
            operation: Operation::Read,
            device,
            ..
        } => device.start() <= at && at < device.end(),
        _ => false,
    };
    control.capture().events.iter().filter(covers).count()
}

/// The bytes and the command statuses a start's reads of the owner's blocks return.
struct Reads {
    at: u64,
    state: State,
    rest: Vec<u8>,
    /// The count of the device's captured events whose reads already took their fault.
    faulted: usize,
}

impl Reads {
    fn of(stage: &Stage, at: u64, state: State) -> Self {
        Self {
            at,
            state,
            rest: stage.media.borrow()[block_range(at)].to_vec(),
            faulted: 0,
        }
    }

    /// Sets what the submitted reads of the block return, ahead of the device's next step.
    fn arm(&mut self, media: &Media, control: &SimControl) {
        match self.state {
            State::Whole | State::Unwritten => {}
            State::Unreadable => {
                let unit = block_range(self.at).start as u64;
                let events = control.capture().events;
                for event in &events[self.faulted..] {
                    let Captured::Submitted {
                        token,
                        operation: Operation::Read,
                        device,
                        ..
                    } = event
                    else {
                        continue;
                    };
                    if device.start() <= unit && unit < device.end() {
                        control.fault(*token, Fault::Status(DeviceStatus::Kernel(-5)));
                    }
                }
                self.faulted = events.len();
            }
            State::Disputed => {
                let first = reads_of(control, self.at) <= 1;
                let read = |byte: &u8| if first { byte ^ 0x5A } else { *byte };
                let image: Vec<u8> = self.rest.iter().map(read).collect();
                media.borrow_mut()[block_range(self.at)].copy_from_slice(&image);
            }
        }
    }

    fn rest(&self, media: &Media) {
        media.borrow_mut()[block_range(self.at)].copy_from_slice(&self.rest);
    }
}

impl Stage {
    /// The next start by the case's path over the stage's media, whose maintenance buffers hold `buffer` bytes at
    /// least. `warm` states whether its authority keeps its warm source.
    fn start(&self, warm: bool, (at, state): (u64, State), buffer: u32, then: Then) -> Shown {
        let (mut authority, own) = self.tenure();
        if !warm {
            drop(authority.take_warm());
        }
        let reads = Reads::of(self, at, state);
        let storage = storage(1);
        MAINTENANCE_LEN.with(|len| len.set(buffer));
        let buffers = arena_with(4, 9);
        MAINTENANCE_LEN.with(|len| len.set(0));
        if self.path == Path::InstanceRestart {
            let _gated = super::gated();
            let attached = attach_under(&storage, &buffers, &self.media, authority);
            let (mut volume, control) = attached.expect("premise: the device attaches");
            control.state_single_reach(own, instance());
            self.shown(&storage, (&mut volume, &control), reads, then)
        } else {
            let (mut volume, control, _) =
                attach_successor(&storage, &buffers, &self.media, authority, own);
            self.shown(&storage, (&mut volume, &control), reads, then)
        }
    }

    fn shown<'s, D: Disk>(
        &self,
        storage: &'s Storage<TestPlatform>,
        (volume, control): (&mut Volume<'s, '_, TestPlatform, D>, &SimControl),
        mut reads: Reads,
        then: Then,
    ) -> Shown {
        let before = self.media.borrow().clone();
        let requests = restart_tests::writes(&self.records);
        let taken = manifest(&self.records);
        let mut records = client(&self.records);
        let mut naming = Renewal::new(&mut records);
        PARK.with(|park| park.set(true));
        for _ in 0..256 {
            if !volume.readiness().initializing() {
                break;
            }
            // A tenure on the record's basis reads the record behind its gate and ahead of its first probe.
            if naming.due(volume, 0) {
                let read = naming.read(volume, 0);
                read.expect("premise: the record names the tenure");
            }
            reads.arm(&self.media, control);
            tick(volume, control);
        }
        reads.rest(&self.media);
        let certified = volume.certified();
        let mut shown = Shown {
            outcome: volume.metadata_outcome(),
            warm: volume.recovery_report().warm,
            droppable: volume.recovery.warm_droppable(),
            ends: (certified.as_ref()).map_or(Vec::new(), |ends| ends.as_slice().to_vec()),
            issues: reads_of(control, END),
            above: (END..BLOCKS).map(|lsn| reads_of(control, lsn)).sum(),
            wrote: (
                writes(control),
                restart_tests::writes(&self.records) - requests,
            ),
            media_kept: *self.media.borrow() == before,
            manifests: [taken, manifest(&self.records)],
            answers: Vec::new(),
            filled: None,
        };
        if shown.outcome == MetadataOutcome::Open {
            live(storage, volume);
            if then != Then::Answers {
                let ends = certified.expect("premise: an open volume holds its load's ends");
                self.records_suffix(storage, &ends);
            }
            if then == Then::RecordsAndFills {
                shown.filled = Some(filled(storage, volume, control));
            }
            if then == Then::RecordsAndRefills {
                pair_alone::refills(storage, volume, control);
            }
            shown.answers = answers(storage, volume, control);
        }
        PARK.with(|park| park.set(false));
        shown
    }

    /// The tenure certifies `ends`, records a suffix of two blocks and opens its log.
    fn records_suffix(&self, storage: &Storage<TestPlatform>, ends: &LoadedEnds) {
        let bounds = SuffixBounds {
            limits: SUFFIX_LIMITS,
            step: 2,
            margin: 1,
        };
        let (read, mut possible) = tenured(&self.records);
        let own = Target::of(read.value());
        let mut client = client(&self.records);
        let mut loaded = |read| {
            let log = (storage, ends);
            open_loaded_under_refused_bounds(&mut client, &mut possible, (read, own), log, bounds)
        };
        let opened = match ends.of_warm_load() {
            true => loaded(read),
            false => {
                let refused = loaded(read.clone());
                assert!(
                    matches!(refused, (Err(WriteRefused::Tenure), false)),
                    "a cold start records no suffix behind an inherited one: {refused:?}"
                );
                let (held, log) = ((read, own), (storage, &[][..]));
                open_suffix_under_refused_bounds(&mut client, &mut possible, held, log, bounds)
            }
        };
        assert!(
            matches!(opened, (Ok((_, true)), false)),
            "premise: the start records its suffix and opens its log: {opened:?}"
        );
    }
}

fn live<D: Disk>(storage: &Storage<TestPlatform>, volume: &mut Volume<'_, '_, TestPlatform, D>) {
    let live = match volume.begin_replay(storage.feed_contract(), 0) {
        Ok(Readiness::Replaying) => volume.complete_replay(),
        began => began,
    };
    assert_eq!(live, Ok(Readiness::Live), "premise: an open load goes live");
}

/// Steps the device until every record of the tenure's suffix has landed.
fn lands<D: Disk>(
    storage: &Storage<TestPlatform>,
    volume: &mut Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
) {
    for _ in 0..256 {
        if suffix_idle(storage) && volume.metadata.delta.is_none() {
            break;
        }
        tick(volume, control);
    }
    assert!(
        suffix_idle(storage) && volume.metadata.delta.is_none(),
        "premise: the fill's record lands"
    );
}

/// The tenure publishes `LATER_FILL` and lands its record. Returns the fill's slot and device unit.
fn filled<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
) -> (usize, u64) {
    let key = object_key(LATER_FILL);
    let (_, filled) = fill_beside(storage, volume, control, &key, (&key, &[LATER_FILL; 40]));
    assert_eq!(filled, Ok(()), "premise: the start publishes its fill");
    lands(storage, volume, control);
    let (mut facts, own) = (Vec::new(), volume.session());
    (storage.slot_facts_into(&mut facts)).expect("premise: a live pool");
    let mut slots = facts.iter().enumerate();
    let slot = slots.find(|(_, fact)| fact.resident && fact.session == own);
    let (slot, fact) = slot.expect("premise: the fill is resident");
    (slot, fact.device_unit)
}

fn answers<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
) -> Vec<(u8, Answer)> {
    let mut reader = storage.register().expect("a registration");
    (1..=LATER_FILL)
        .map(|n| {
            let answer = match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(volume, control, &lease);
                    match delivered.status {
                        ReadStatus::Complete => Answer::Bytes(delivered.bytes),
                        other => Answer::Other(format!("{other:?}")),
                    }
                }
                Err(LookupError::Missing) => Answer::Missing,
                Err(other) => Answer::Other(format!("{other:?}")),
            };
            (n, answer)
        })
        .collect()
}

const TWO_BLOCKS: u32 = 2 * IO_UNIT as u32;

impl Arm {
    /// The record's ancestry the judged start reads, as `(certified, end)` of each suffix.
    fn recorded(self) -> &'static [(u64, u64)] {
        match self.behind {
            Behind::Warm | Behind::Cold | Behind::Empty => &[(END, BLOCKS), (BLOCKS, BLOCKS + 2)],
            Behind::SameSession => &[(END, BLOCKS + 2)],
            Behind::Held | Behind::NoSuffix | Behind::Nothing => &[(END, BLOCKS)],
        }
    }

    /// Stages the arm's history and runs its judged start. Returns the start with the objects of the checkpoint
    /// whose slot or payload unit the successor's fill took.
    fn judged(self) -> (Stage, Shown, Vec<u8>) {
        use Behind::{Cold, Empty, Held, NoSuffix, Nothing, SameSession, Warm};
        let stage = Stage::new(self.path);
        let end = self.recorded()[0].1;
        let blocks = stage.blocks(self.at.max(END), end);
        let (below, rest) = blocks.split_at(END as usize);
        stage.reserves(BLOCKS);
        stage.land(START, below);
        if !matches!(self.behind, Warm | Empty) {
            stage.certifies();
            stage.land(END, rest);
        }
        let ahead = match self.behind {
            Warm => Some((true, State::Unwritten, Then::RecordsAndFills)),
            Empty => Some((true, State::Unwritten, Then::Records)),
            Cold => Some((false, State::Whole, Then::RecordsAndFills)),
            Held => Some((true, State::Unreadable, Then::Answers)),
            NoSuffix => Some((true, State::Whole, Then::Answers)),
            SameSession => {
                stage.reserves(end);
                None
            }
            Nothing => None,
        };
        let ahead = ahead.map(|(warm, state, then)| stage.start(warm, (END, state), 0, then));
        if let Some(ahead) = &ahead {
            let (outcome, ends) = match self.behind {
                Warm | Empty => (MetadataOutcome::Open, vec![(stage.owner, END)]),
                NoSuffix => (MetadataOutcome::Open, vec![(stage.owner, BLOCKS)]),
                Held => (
                    MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
                    Vec::new(),
                ),
                _ => (MetadataOutcome::Open, Vec::new()),
            };
            assert!(
                (ahead.outcome, &ahead.ends) == (outcome, &ends),
                "premise, {self:?}: the start ahead of the judged one: {ahead:?}"
            );
        }
        let unwritten = vec![vec![0; IO_UNIT]; rest.len()];
        let rest = match self.state {
            State::Unwritten => &unwritten[..],
            _ => rest,
        };
        stage.land(END, rest);
        let shown = stage.start(true, (self.at, self.state), self.buffer, Then::Answers);
        let ancestry = shown.manifests[0].4;
        let recorded: Vec<(u64, u64)> = (ancestry.as_slice().iter())
            .map(|suffix| (suffix.certified, suffix.end))
            .collect();
        assert_eq!(
            recorded,
            self.recorded(),
            "premise, {self:?}: the suffixes the judged start reads"
        );
        let taken = ahead.and_then(|ahead| ahead.filled);
        let displaced = (1..=CAPTURED).filter(|n| {
            let entry = stage.entry(*n);
            taken.is_some_and(|(slot, unit)| {
                entry.slot() == slot || u64::from(payload_unit(entry)) == unit
            })
        });
        let displaced = displaced.collect();
        (stage, shown, displaced)
    }

    /// Whether the judged start opened warm without a record of the blocks at or above the end, with `tails` tails
    /// and `closed` closed suffixes in its report. With no suffix behind the owner's, the tail stands on a second
    /// read of the block at `END`. Closing the owner's suffix requires zero read submissions for its blocks in
    /// `END..BLOCKS`.
    fn opens_without_them(self, (tails, closed): (u32, u32)) -> Result<(), String> {
        let (stage, shown, displaced) = self.judged();
        let publishes = matches!(self.behind, Behind::Warm | Behind::Cold);
        let answers: Vec<(u8, Answer)> = (1..=LATER_FILL)
            .map(|n| match n {
                BELOW | INVALIDATED | FILLED => (n, Answer::Missing),
                LATER_FILL if !publishes => (n, Answer::Missing),
                _ if displaced.contains(&n) => (n, Answer::Missing),
                _ => (n, Answer::Bytes(content(n))),
            })
            .collect();
        let hits = answers
            .iter()
            .filter(|(_, answer)| *answer != Answer::Missing);
        let omitted = u64::from(!displaced.contains(&INVALIDATED));
        let warm = shown.warm;
        let passes = shown.outcome == MetadataOutcome::Open
            && (warm.suffix_tails, warm.suffix_closed, warm.suffix_damage) == (tails, closed, 0)
            && (warm.suffix_unread, warm.suffix_missed, warm.disputed_blocks) == (0, 0, 0)
            && (warm.omitted, warm.installed) == (omitted, hits.count() as u64)
            && shown
                .ends
                .iter()
                .all(|(session, _)| *session != stage.owner)
            && shown.manifests[0] == shown.manifests[1]
            && shown.media_kept
            && (self.behind != Behind::Nothing || shown.issues == 2)
            && (closed == 0 || shown.above == 0)
            && shown.answers == answers;
        let told = || format!("{self:?}, displaced {displaced:?}: {shown:?}");
        passes.then_some(()).ok_or_else(told)
    }

    /// Whether the judged start held on unread blocks of one command: its refusal is no verdict on the saved state,
    /// the record keeps the checkpoint it names, and neither the device nor the store took a write.
    fn holds(self) -> Result<(), String> {
        let (stage, shown, _) = self.judged();
        let warm = shown.warm;
        let disputed = u64::from(self.state == State::Disputed);
        let (unread, blocks) = (warm.suffix_unread, 1.max(self.buffer / IO_UNIT as u32));
        let passes = shown.outcome == MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
            && (1..=u64::from(blocks)).contains(&unread)
            && (warm.suffix_missed, warm.disputed_blocks) == (unread, disputed)
            && (warm.cause, shown.droppable) == (None, false)
            && (warm.omitted, warm.installed) == (0, 0)
            && shown.manifests[0] == shown.manifests[1]
            && shown.manifests[1].2 == Some(stage.named)
            && shown.wrote == (0, 0)
            && shown.media_kept
            && shown.answers.is_empty();
        passes
            .then_some(())
            .ok_or_else(|| format!("{self:?}: {shown:?}"))
    }
}

/// Runs `judge` over each arm on each path and fails with every arm that `judge` refuses.
fn each(arms: &[(Behind, u64, State, u32)], judge: impl Fn(Arm) -> Result<(), String>) {
    let mut failures = Vec::new();
    for path in PATHS {
        for &(behind, at, state, buffer) in arms {
            let arm = Arm {
                path,
                behind,
                at,
                state,
                buffer,
            };
            failures.extend(judge(arm).err());
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The successor's own suffix ends in one block it never wrote, so each load counts that tail beside the closed
/// suffix of the owner.
#[test]
fn another_sessions_suffix_closes_its_predecessors_end() {
    let mut arms = Vec::new();
    for state in [State::Unreadable, State::Whole, State::Disputed] {
        for (behind, at) in [
            (Behind::Warm, END),
            (Behind::Warm, END + 2),
            (Behind::Cold, END),
            (Behind::Empty, END),
        ] {
            arms.push((behind, at, state, 0));
        }
    }
    arms.push((Behind::Warm, END + 2, State::Unreadable, TWO_BLOCKS));
    arms.push((Behind::Warm, END, State::Unreadable, TWO_BLOCKS));
    each(&arms, |arm| arm.opens_without_them((1, 1)));
}

#[test]
fn a_block_below_a_closed_end_holds() {
    let arms = [State::Unreadable, State::Disputed].map(|state| (Behind::Warm, END - 1, state, 0));
    each(&arms, Arm::holds);
}

#[test]
fn a_failed_command_that_ends_at_a_closed_end_holds() {
    let below = (Behind::Warm, END - 1, State::Unreadable, TWO_BLOCKS);
    each(&[below], Arm::holds);
}

#[test]
fn an_end_no_other_sessions_suffix_follows_stays_open() {
    let arms = [Behind::SameSession, Behind::Held, Behind::NoSuffix]
        .map(|behind| (behind, END, State::Unreadable, 0));
    each(&arms, Arm::holds);
}

#[test]
fn the_last_suffix_keeps_its_unwritten_tail_and_its_second_read() {
    let unwritten = (Behind::Nothing, END, State::Unwritten, 0);
    each(&[unwritten], |arm| arm.opens_without_them((1, 0)));
    let disputed = (Behind::Nothing, END, State::Disputed, 0);
    each(&[disputed], Arm::holds);
}
