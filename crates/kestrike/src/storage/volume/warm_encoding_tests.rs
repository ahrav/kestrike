//! Warm recovery checks the block-write encoding of the suffix blocks at or above the certified end, and records
//! `Limit` for a checkpoint whose units verify under the other encoding.

use crate::failover::records::ShardRecord;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, stored_c, takeover_of,
};
use crate::storage::device::sim::{Captured, Fault, SimControl};
use crate::storage::device::{BlockWrite, DeviceStatus, Operation};
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::readiness::State;
use crate::storage::recovery::delta::Record;
use crate::storage::recovery::{LoadRefusal, Slot, session_at};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::{OneBlock, attach_under};
use crate::storage::warm_sim::{
    Successor, append_suffix_as, append_suffix_to, attach_successor, block_unit, object_key,
    removal_of, row_unit, shard_store, storage, tenure_a_with, tick,
};
use crate::storage::{IO_UNIT, MetadataOutcome, Readiness, ServingAuthority};

use super::bootstrap_tests::{run, submitted, writes};
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;
use super::sealed_sim_tests::{CANDIDATES, beside_valid, wide_root};

const COUNT: u8 = 4;
const REMOVED: u8 = 2;
const ROOT_BYTES: u64 = crate::failover::records::ROOT_UNITS * IO_UNIT as u64;
const POLLS_BEHIND_REFUSAL: usize = 16;

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    Own,
    Other,
    Neither,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failed {
    Unit,
    Block,
    Candidate,
    ShortCandidate,
    SilentCandidate,
}

impl Failed {
    fn reads(self, start: u64) -> bool {
        let unit = start / IO_UNIT as u64;
        match self {
            Failed::Unit => start >= ROOT_BYTES && unit < u64::from(block_unit(0)),
            Failed::Block => unit == u64::from(block_unit(1)),
            Failed::Candidate | Failed::ShortCandidate | Failed::SilentCandidate => {
                start == CANDIDATES[0]
            }
        }
    }
}

/// One warm load: tenure A writes under `writer`'s verdict, the successor attaches under `reader`'s, and the suffix
/// at the certified end holds `tail` relative to `writer`.
#[derive(Debug, Clone, Copy)]
struct Case {
    writer: BlockWrite,
    reader: BlockWrite,
    tail: Tail,
    certified: bool,
    objects: u8,
    insert: bool,
    failed: Option<Failed>,
    wide: Option<(u64, bool)>,
    hole: Option<u64>,
}

impl Case {
    fn of(area: BlockWrite, tail: Tail) -> Self {
        Self {
            writer: area,
            reader: area,
            tail,
            certified: false,
            objects: COUNT,
            insert: false,
            failed: None,
            wide: None,
            hole: None,
        }
    }
}

#[derive(Debug)]
struct Seen {
    warm: MetadataOutcome,
    reason: String,
    readiness: State,
    removed: Option<Result<(), LookupError>>,
    found: usize,
    root_reads: Vec<(u64, u32)>,
    slot_reads: usize,
    root_order: Vec<bool>,
    wrote: Vec<u64>,
    record_kept: bool,
    faulted: Option<u64>,
    forced_cold: MetadataOutcome,
    written: Written,
    cold_root: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Written {
    roots: [u16; 2],
    unit_key: [u8; 8],
    block_key: [u8; 8],
}

fn other(write: BlockWrite) -> BlockWrite {
    match write {
        BlockWrite::Atomic => BlockWrite::Sealed,
        BlockWrite::Sealed => BlockWrite::Atomic,
    }
}

fn root_reads(control: &SimControl) -> Vec<(u64, u32)> {
    (control.capture().events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } if device.start() < ROOT_BYTES => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

fn shard_record(records: &Shared) -> ShardRecord {
    let mut store = client(records);
    *store
        .read::<ShardRecord>(Key::Shard(shard()))
        .expect("the shard record")
        .value()
}

fn recovered(area: BlockWrite, tail: Tail) -> Seen {
    recovered_by(Case::of(area, tail))
}

fn recovered_as(area: BlockWrite, tail: Tail, certified: bool) -> Seen {
    recovered_by(Case {
        certified,
        ..Case::of(area, tail)
    })
}

fn recovered_by(case: Case) -> Seen {
    let donor = case
        .insert
        .then(|| tenure_a_with(1, content).entries[0].clone());
    let facts = (case.writer == BlockWrite::Sealed).then(|| OneBlock::hold(case.writer));
    let a = tenure_a_with(case.objects, content);
    drop(facts);
    let records = shard_store(a.named, false);
    let held = |at: usize, range: std::ops::Range<usize>| {
        a.media.borrow()[at + range.start..at + range.end].to_vec()
    };
    let version = |at: usize| u16::from_le_bytes(held(at, 8..10).try_into().unwrap());
    let roots = [version(0), version(IO_UNIT)];
    let unit_key = held(row_unit(a.named, 0) as usize * IO_UNIT, 16..24);
    let mut suffix = match donor {
        Some(entry) => vec![Record::Insert(entry)],
        None => {
            let entry = (a.entries.iter())
                .find(|entry| entry.key == object_key(REMOVED))
                .expect("premise: the checkpoint holds the removed object");
            vec![removal_of(entry)]
        }
    };
    if case.failed == Some(Failed::Block) || case.hole.is_some() {
        let entry = (a.entries.iter())
            .find(|entry| entry.key == object_key(COUNT))
            .expect("premise: the checkpoint holds the last object");
        suffix.push(removal_of(entry));
    }
    let write = match case.tail {
        Tail::Other => other(case.writer),
        Tail::Own | Tail::Neither => case.writer,
    };
    let appended = match case.hole {
        Some(blocks) => {
            let certified = (blocks > 0).then_some(blocks);
            append_suffix_to(&records, (0, write), &suffix, certified)
        }
        None => append_suffix_as(&records, (0, write), &suffix, case.certified),
    };
    assert!(
        appended.unreserved.is_none(),
        "premise: the suffix reserves"
    );
    assert_eq!(
        appended.blocks.len(),
        suffix.len(),
        "premise: one sealed block a record"
    );
    for (lsn, bytes) in &appended.blocks {
        let at = block_unit(*lsn) as usize * IO_UNIT;
        let mut bytes = bytes.clone();
        if case.tail == Tail::Neither || (case.hole.is_some() && *lsn == 0) {
            bytes.iter_mut().for_each(|byte| *byte = !*byte);
        }
        a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&bytes);
    }
    if let Some((at, other_version)) = case.wide {
        let whole = wide_root(u32::try_from(at).unwrap(), other_version, Slot::B);
        a.media.borrow_mut()[at as usize..2 * at as usize].copy_from_slice(&whole);
    }
    let block_key = appended.blocks[0].1[16..24].try_into().unwrap();
    let written = Written {
        roots,
        unit_key: unit_key.try_into().unwrap(),
        block_key,
    };
    let _facts = (case.reader == BlockWrite::Sealed).then(|| OneBlock::hold(case.reader));
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let before = shard_record(&records);
    let media = a.media.borrow().clone();
    let (
        (warm, reason, cold_root),
        readiness,
        removed,
        found,
        (reads, slot_reads, root_order),
        wrote,
        faulted,
    ) = {
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let (mut volume, control, _) =
            attach_successor(&storage, &buffers, &a.media, authority, own);
        PARK.with(|park| park.set(true));
        let mut faulted = None;
        for _ in 0..128 {
            if !volume.readiness().initializing() {
                break;
            }
            if faulted.is_none()
                && let Some(failed) = case.failed
                && let Some(&(token, start)) = (submitted(&control, Operation::Read).iter())
                    .find(|(_, start)| failed.reads(*start))
            {
                let fault = match failed {
                    Failed::ShortCandidate => Fault::Short { units: 0 },
                    Failed::SilentCandidate => Fault::DropCompletion,
                    _ => Fault::Status(DeviceStatus::Kernel(-5)),
                };
                control.fault(token, fault);
                faulted = Some(start);
            }
            if let (Some(Failed::Unit | Failed::Block), Some(start)) = (case.failed, faulted) {
                let failed = Fault::Status(DeviceStatus::Kernel(-5));
                for (token, _) in (submitted(&control, Operation::Read).into_iter())
                    .filter(|(_, at)| *at == start)
                {
                    let _ = control.try_fault(token, failed);
                }
            }
            tick(&mut volume, &control);
        }
        assert!(
            !volume.readiness().initializing()
                && volume.metadata_outcome() != MetadataOutcome::Bootstrapping,
            "the warm load decides within 128 polls: {:?}",
            volume.metadata_outcome()
        );
        let resident = || {
            let pool = storage.live_pool().expect("the pool");
            let mut access = pool.lock().expect("the pool gate");
            let resident = access.tables().state.ledger.resident;
            access.release();
            resident
        };
        let state = |volume: &Successor<'_, '_>| {
            (
                volume.metadata_outcome(),
                volume.readiness(),
                volume.open_reason().to_string(),
                volume.recovery_report().warm,
                root_reads(&control),
                resident(),
            )
        };
        let decided = state(&volume);
        let order: Vec<bool> = submitted(&control, Operation::Read)
            .iter()
            .map(|(_, start)| *start < ROOT_BYTES)
            .collect();
        let beyond = order.iter().filter(|root| !**root).count();
        if decided.0 != MetadataOutcome::Open {
            for poll in 1..=POLLS_BEHIND_REFUSAL {
                tick(&mut volume, &control);
                assert_eq!(
                    state(&volume),
                    decided,
                    "the warm load's state at its decision holds at poll {poll} behind it"
                );
            }
        }
        let (warm, readiness, reason, report, reads, _) = decided;
        let cold_root = report.cold_root;
        let wrote = writes(&control);
        let live = warm == MetadataOutcome::Open
            && match volume.begin_replay(storage.feed_contract(), 0) {
                Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
                began => began == Ok(Readiness::Live),
            };
        let removed = live.then(|| {
            let mut reader = storage.register().expect("a registration");
            lookup(&mut reader, &object_key(REMOVED), 4).map(drop)
        });
        let found = resident();
        PARK.with(|park| park.set(false));
        (
            (warm, reason, cold_root),
            readiness,
            removed,
            found,
            (reads, beyond, order),
            wrote,
            faulted,
        )
    };
    let record_kept = shard_record(&records) == before && *a.media.borrow() == media;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let next = ServingAuthority::fixture_under(session_at(9, 0));
    let before_cold = a.media.borrow().clone();
    let (mut volume, control) =
        attach_under(&storage, &buffers, &a.media, next).expect("the cold attach admits");
    let forced_cold = run(&mut volume, &control);
    if forced_cold != MetadataOutcome::Open {
        let decided = (forced_cold, volume.readiness());
        assert!(
            forced_cold == MetadataOutcome::Unformatted || decided.1 == State::Withheld,
            "a cold attach that ends {decided:?} withholds"
        );
        for poll in 1..=POLLS_BEHIND_REFUSAL {
            tick(&mut volume, &control);
            assert_eq!(
                (volume.metadata_outcome(), volume.readiness()),
                decided,
                "the cold attach's outcome and readiness hold at poll {poll} behind it"
            );
        }
        assert_eq!(
            (writes(&control), control.accepted(Operation::Write)),
            (vec![], 0),
            "a cold attach that ends {forced_cold:?} writes nothing"
        );
        assert!(
            *a.media.borrow() == before_cold,
            "a cold attach that ends {forced_cold:?} leaves the media as it was"
        );
    }
    Seen {
        warm,
        reason,
        readiness,
        removed,
        found,
        root_reads: reads,
        slot_reads,
        root_order,
        wrote,
        record_kept,
        faulted,
        forced_cold,
        written,
        cold_root,
    }
}

fn root_reads_of(_: BlockWrite) -> Vec<(u64, u32)> {
    [0, IO_UNIT as u64]
        .map(|start| (start, IO_UNIT as u32))
        .into()
}

fn root_reads_behind_a_refusal(area: BlockWrite) -> Vec<(u64, u32)> {
    let pair = [0, IO_UNIT as u64];
    let cold = [&pair[..], &CANDIDATES[..]].concat();
    let starts = match area {
        BlockWrite::Atomic => pair.to_vec(),
        BlockWrite::Sealed => [&pair[..], &cold[..], &pair[..1]].concat(),
    };
    (starts.into_iter())
        .map(|start| (start, IO_UNIT as u32))
        .collect()
}

fn held_with_nothing_written(seen: &Seen, refusal: LoadRefusal, case: &str) {
    refused_with_nothing_written(seen, MetadataOutcome::Unloadable(refusal), case);
}

fn refused_with_nothing_written(seen: &Seen, outcome: MetadataOutcome, case: &str) {
    assert_eq!(seen.warm, outcome, "{case}: {seen:?}");
    assert_eq!(seen.readiness, State::Withheld, "{case}: {seen:?}");
    assert_eq!(seen.found, 0, "{case}: the refused load installs nothing");
    assert_eq!(
        seen.wrote, [0u64; 0],
        "{case}: the refused load writes nothing"
    );
    assert!(
        seen.record_kept,
        "{case}: the shard record and the media are unchanged"
    );
}

#[test]
fn a_warm_load_over_a_suffix_block_of_the_other_encoding_refuses_and_holds_with_nothing_written() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let seen = recovered(area, Tail::Other);
        held_with_nothing_written(&seen, LoadRefusal::OtherEncoding, &format!("{area:?}"));
        assert_eq!(
            seen.reason, "LoadRefusal::OtherEncoding cause=Limit",
            "{area:?}"
        );
        assert_eq!(
            seen.forced_cold,
            MetadataOutcome::Open,
            "{area:?}: the control, a cold attach the test forces, opens: {seen:?}"
        );
    }
}

#[test]
fn a_failed_read_beside_a_suffix_block_of_the_other_encoding_refuses_the_load_as_unreadable() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        for failed in [Failed::Unit, Failed::Block] {
            let seen = recovered_by(Case {
                failed: Some(failed),
                ..Case::of(area, Tail::Other)
            });
            let case = format!("{area:?} {failed:?}");
            assert!(
                seen.faulted.is_some(),
                "{case}: the read was failed: {seen:?}"
            );
            held_with_nothing_written(&seen, LoadRefusal::Unreadable, &case);
            assert_eq!(
                (seen.root_reads, seen.cold_root),
                (root_reads_of(area), area == BlockWrite::Atomic),
                "{case}: a load with an unread unit or block reads no cold root, and an atomic area keeps its gate pair's answer"
            );
        }
    }
}

#[test]
fn a_warm_load_over_a_suffix_block_of_its_own_encoding_opens_and_applies_the_remove() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let seen = recovered(area, Tail::Own);
        let written = match area {
            BlockWrite::Sealed => Written {
                roots: [0x8005; 2],
                unit_key: *b"IMGCKCS1",
                block_key: *b"IMGCKDS1",
            },
            BlockWrite::Atomic => Written {
                roots: [0x8004; 2],
                unit_key: *b"IMGCKCK1",
                block_key: *b"IMGCKDL1",
            },
        };
        assert_eq!(seen.written, written, "{area:?}: the writers' encodings");
        assert_eq!(seen.warm, MetadataOutcome::Open, "{area:?}: {seen:?}");
        assert_eq!(seen.root_reads, root_reads_of(area), "{area:?}");
        assert_eq!(
            seen.wrote, [0u64; 0],
            "{area:?}: the warm attach writes no metadata"
        );
        assert_eq!(seen.found, usize::from(COUNT) - 1, "{area:?}: {seen:?}");
        assert_eq!(
            seen.removed,
            Some(Err(LookupError::Missing)),
            "{area:?}: {seen:?}"
        );
    }
}

#[test]
fn a_warm_load_over_a_tail_block_of_neither_encoding_keeps_the_rule_for_a_tail_hole() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let seen = recovered(area, Tail::Neither);
        assert_eq!(seen.warm, MetadataOutcome::Open, "{area:?}: {seen:?}");
        assert_eq!(seen.removed, Some(Ok(())), "{area:?}: {seen:?}");
    }
}

#[test]
fn a_block_of_the_other_encoding_below_the_certified_end_keeps_the_stale_write_refusal() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let seen = recovered_as(area, Tail::Other, true);
        held_with_nothing_written(&seen, LoadRefusal::StaleWrite, &format!("{area:?}"));
        assert_eq!(
            seen.reason, "LoadRefusal::StaleWrite cause=Limit",
            "{area:?}"
        );
    }
}

#[test]
fn a_warm_load_of_an_atomic_tenure_on_an_area_admitted_sealed_refuses_its_suffix_block_as_the_other_encoding()
 {
    for (objects, insert) in [(0, true), (COUNT, false)] {
        let seen = recovered_by(Case {
            reader: BlockWrite::Sealed,
            objects,
            insert,
            ..Case::of(BlockWrite::Atomic, Tail::Own)
        });
        let case = format!("objects {objects}, insert {insert}");
        assert_eq!(seen.written.roots, [0x8004; 2], "{case}: atomic roots");
        assert_eq!(
            seen.written.block_key, *b"IMGCKDL1",
            "{case}: an atomic block"
        );
        held_with_nothing_written(&seen, LoadRefusal::OtherEncoding, &case);
    }
}

#[test]
fn an_atomic_checkpoint_on_an_area_admitted_sealed_refuses_stale_write_with_cause_limit() {
    let atomic = Case::of(BlockWrite::Atomic, Tail::Neither);
    let seen = recovered_by(Case {
        reader: BlockWrite::Sealed,
        ..atomic
    });
    assert_eq!(seen.written.roots, [0x8004; 2], "atomic roots");
    assert_eq!(seen.written.unit_key, *b"IMGCKCK1", "atomic units");
    held_with_nothing_written(&seen, LoadRefusal::StaleWrite, "the sealed reader");
    assert_eq!(seen.reason, "LoadRefusal::StaleWrite cause=Limit");
    let control = recovered_by(atomic);
    assert_eq!(
        control.warm,
        MetadataOutcome::Open,
        "the atomic reader loads the same checkpoint: {control:?}"
    );
}

#[test]
fn a_warm_load_of_a_sealed_tenure_on_an_area_admitted_atomic_refuses_its_sealed_root_as_a_foreign_format()
 {
    for (objects, insert) in [(0, true), (COUNT, false)] {
        let seen = recovered_by(Case {
            reader: BlockWrite::Atomic,
            objects,
            insert,
            ..Case::of(BlockWrite::Sealed, Tail::Own)
        });
        let case = format!("objects {objects}, insert {insert}");
        assert_eq!(seen.written.roots, [0x8005; 2], "{case}: sealed roots");
        let foreign = MetadataOutcome::ForeignFormat {
            slot: Slot::A,
            version: 0x8005,
        };
        refused_with_nothing_written(&seen, foreign, &case);
        assert_eq!(
            seen.forced_cold, foreign,
            "{case}: a later tenure's cold attach reads the sealed roots as the same foreign format"
        );
    }
}

#[test]
fn a_sealed_refused_load_holds_behind_a_failed_or_a_short_completion_of_a_cold_candidate_read() {
    let through = root_reads_behind_a_refusal(BlockWrite::Sealed);
    let ended = through
        .iter()
        .position(|(start, _)| *start == CANDIDATES[0]);
    let ended = ended.expect("the first candidate is a root read");
    for failed in [Failed::Candidate, Failed::ShortCandidate] {
        let case = format!("{failed:?}");
        let seen = recovered_by(Case {
            failed: Some(failed),
            ..Case::of(BlockWrite::Sealed, Tail::Other)
        });
        assert_eq!(seen.faulted, Some(CANDIDATES[0]), "{case}: {seen:?}");
        held_with_nothing_written(&seen, LoadRefusal::OtherEncoding, &case);
        assert!(!seen.cold_root, "{case}: {seen:?}");
        assert_eq!(
            seen.root_reads,
            through[..=ended],
            "{case}: the faulted candidate ends the root reads"
        );
        let opened = recovered_by(Case {
            failed: Some(failed),
            ..Case::of(BlockWrite::Sealed, Tail::Own)
        });
        assert_eq!(opened.warm, MetadataOutcome::Open, "{case}: {opened:?}");
        assert_eq!(
            opened.faulted, None,
            "{case}: a load that opens reads no candidate"
        );
        assert_eq!(
            opened.root_reads,
            root_reads_of(BlockWrite::Sealed),
            "{case}"
        );
        assert_eq!(opened.found, usize::from(COUNT) - 1, "{case}: {opened:?}");
    }
}

#[test]
fn a_candidate_read_whose_completion_never_arrives_is_not_issued_by_a_load_that_opens() {
    let seen = recovered_by(Case {
        failed: Some(Failed::SilentCandidate),
        ..Case::of(BlockWrite::Sealed, Tail::Own)
    });
    assert_eq!(
        seen.faulted, None,
        "the read at byte {} is not issued: {seen:?}",
        CANDIDATES[0]
    );
    assert_eq!(seen.root_reads, root_reads_of(BlockWrite::Sealed));
    assert!(
        seen.slot_reads > 0,
        "the checkpoint's reads start: {seen:?}"
    );
    assert_eq!(seen.warm, MetadataOutcome::Open, "{seen:?}");
    assert_eq!(
        seen.removed,
        Some(Err(LookupError::Missing)),
        "the same saved state reaches Live: {seen:?}"
    );
}

#[test]
fn a_sealed_warm_load_stores_the_cold_root_answer_over_every_read_of_the_cold_bootstrap() {
    let refused = Case::of(BlockWrite::Sealed, Tail::Other);
    let seen = recovered_by(refused);
    held_with_nothing_written(&seen, LoadRefusal::OtherEncoding, "no longer root");
    assert_eq!(
        seen.root_reads,
        root_reads_behind_a_refusal(BlockWrite::Sealed),
        "the gate's two root reads, then the cold decision's five and the confirming read behind the refusal"
    );
    let loaded = seen.root_order.len() - 8;
    assert!(loaded > 0, "premise: the load reads its units: {seen:?}");
    let order = [vec![true; 2], vec![false; loaded], vec![true; 6]].concat();
    assert_eq!(
        seen.root_order, order,
        "two root reads before the load's reads and six behind them"
    );
    assert_eq!(
        (seen.cold_root, seen.forced_cold),
        (true, MetadataOutcome::Open),
        "{seen:?}"
    );
    for at in CANDIDATES {
        for other_version in [false, true] {
            let case = format!("a whole root at byte {at}, another version {other_version}");
            let seen = recovered_by(Case {
                wide: Some((at, other_version)),
                ..refused
            });
            held_with_nothing_written(&seen, LoadRefusal::OtherEncoding, &case);
            assert_eq!(
                seen.reason, "LoadRefusal::OtherEncoding cause=Limit",
                "{case}"
            );
            assert_eq!(
                (seen.cold_root, seen.forced_cold),
                (false, beside_valid(other_version)),
                "{case}: {seen:?}"
            );
        }
    }
    let seen = recovered_by(Case {
        failed: Some(Failed::Candidate),
        ..refused
    });
    assert_eq!(seen.faulted, Some(CANDIDATES[0]), "{seen:?}");
    held_with_nothing_written(&seen, LoadRefusal::OtherEncoding, "a failed candidate read");
    assert!(!seen.cold_root, "a failed candidate read: {seen:?}");
    let opened = recovered_by(Case {
        wide: Some((CANDIDATES[0], false)),
        ..Case::of(BlockWrite::Sealed, Tail::Own)
    });
    assert_eq!(opened.warm, MetadataOutcome::Open, "{opened:?}");
    assert_eq!(opened.forced_cold, beside_valid(false), "{opened:?}");
    assert!(!opened.cold_root, "{opened:?}");
    assert_eq!(
        opened.root_reads,
        root_reads_of(BlockWrite::Sealed),
        "a load that opens makes the gate's two root reads"
    );
    assert_eq!(
        opened.root_order[..2],
        [true; 2],
        "both ahead of the load's reads"
    );
    assert!(
        opened.root_order[2..].iter().all(|root| !root) && opened.root_order.len() > 2,
        "no root read behind the load's reads: {opened:?}"
    );
    assert!(opened.wrote.is_empty() && opened.record_kept, "{opened:?}");
    let atomic = recovered_by(Case {
        wide: Some((CANDIDATES[0], false)),
        ..Case::of(BlockWrite::Atomic, Tail::Other)
    });
    held_with_nothing_written(&atomic, LoadRefusal::OtherEncoding, "an atomic area");
    assert_eq!(
        atomic.root_reads,
        root_reads_behind_a_refusal(BlockWrite::Atomic)
    );
    assert!(atomic.cold_root, "{atomic:?}");
}

#[test]
fn a_hole_below_the_certified_end_beside_a_block_of_the_other_encoding_refuses_as_the_other_encoding()
 {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let both = recovered_by(Case {
            hole: Some(1),
            ..Case::of(area, Tail::Other)
        });
        held_with_nothing_written(&both, LoadRefusal::OtherEncoding, &format!("{area:?}"));
        let alone = recovered_by(Case {
            hole: Some(1),
            ..Case::of(area, Tail::Own)
        });
        let case = format!("{area:?}, the hole with a block of its own encoding behind it");
        held_with_nothing_written(&alone, LoadRefusal::StaleWrite, &case);
    }
}

#[test]
fn a_block_of_the_other_encoding_above_a_hole_at_the_certified_end_refuses_as_the_other_encoding() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let above = recovered_by(Case {
            hole: Some(0),
            ..Case::of(area, Tail::Other)
        });
        held_with_nothing_written(&above, LoadRefusal::OtherEncoding, &format!("{area:?}"));
        let own = recovered_by(Case {
            hole: Some(0),
            ..Case::of(area, Tail::Own)
        });
        let case = format!("{area:?}, the hole with a block of its own encoding above it");
        held_with_nothing_written(&own, LoadRefusal::StaleWrite, &case);
    }
}

#[test]
fn a_host_restart_over_a_suffix_block_of_the_other_encoding_holds_with_the_same_checkpoint_named() {
    use crate::failover::restart::tests::shard_now;
    use crate::host::Exit;
    use crate::host::serve::tests::{SuffixEncoder, restart_over, warm_volume_from};
    use crate::storage::warm_sim::{region, sealed_suffix_block, suffix_block};
    for reader in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let ((own, own_key), (other, other_key)): ((SuffixEncoder, _), (SuffixEncoder, _)) =
            match reader {
                BlockWrite::Atomic => (
                    (suffix_block, *b"IMGCKDL1"),
                    (sealed_suffix_block, *b"IMGCKDS1"),
                ),
                BlockWrite::Sealed => (
                    (sealed_suffix_block, *b"IMGCKDS1"),
                    (suffix_block, *b"IMGCKDL1"),
                ),
            };
        let (stacked, alone) = ([own, other], [other]);
        let arms = [
            ("above", &stacked[..], vec![own_key, other_key]),
            ("at", &alone[..], vec![other_key]),
        ];
        for (place, blocks, encoded) in arms {
            let case = format!("{reader:?}, the other encoding {place} the certified end");
            let _facts = (reader == BlockWrite::Sealed).then(|| OneBlock::hold(reader));
            let (store, media, _) = warm_volume_from(0, blocks);
            let keys: Vec<[u8; 8]> = (region()..)
                .take(blocks.len())
                .map(|lsn| {
                    let at = block_unit(lsn) as usize * IO_UNIT;
                    media.borrow()[at + 16..at + 24].try_into().unwrap()
                })
                .collect();
            assert_eq!(
                keys, encoded,
                "{case}: each suffix block holds its encoding from the certified end"
            );
            let roots = [0, IO_UNIT].map(|at| {
                let version = media.borrow()[at + 8..at + 10].try_into().unwrap();
                u16::from_le_bytes(version)
            });
            let written = match reader {
                BlockWrite::Atomic => 0x8004,
                BlockWrite::Sealed => 0x8005,
            };
            assert_eq!(roots, [written; 2], "{case}: the tenure's own roots");
            let recorded = shard_now(&store);
            let placed: Vec<_> = (recorded.ancestry.as_slice().iter())
                .map(|suffix| (suffix.start, suffix.certified, suffix.end))
                .collect();
            let (start, end) = (region(), region() + blocks.len() as u64);
            assert_eq!(
                (recorded.cut, placed),
                (start, vec![(start, start, end)]),
                "{case}: the record's cut and its one suffix, certified at its start, end behind its last block"
            );
            let named = recorded.checkpoint;
            assert!(named.is_some(), "{case}: the record names a checkpoint");
            let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
            let committed = commits();
            let before = media.borrow().clone();
            let (exit, target, outcome, writes) = restart_over(&store, &media);
            assert_eq!(
                outcome,
                Some(MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding)),
                "{case}"
            );
            assert_eq!(exit, Exit::Held { recovery: target }, "{case}");
            assert_eq!(writes, 0, "{case}: the attach writes nothing");
            assert!(*media.borrow() == before, "{case}: the media is unchanged");
            let bumped = ShardRecord {
                attempts: recorded.attempts + 1,
                ..recorded
            };
            assert_eq!(
                shard_now(&store),
                bumped,
                "{case}: the record holds the restart's bump and the same named checkpoint"
            );
            assert_eq!(
                commits(),
                committed + 1,
                "{case}: the restart's bump is the shard record's one commit"
            );
        }
    }
}
