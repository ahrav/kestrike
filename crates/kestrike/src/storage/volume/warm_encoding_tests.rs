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
    append_suffix_as, append_suffix_to, attach_successor, block_unit, object_key, removal_of,
    row_unit, shard_store, storage, tenure_a_with, tick,
};
use crate::storage::{IO_UNIT, MetadataOutcome, Readiness, ServingAuthority};

use super::bootstrap_tests::{run, submitted, writes};
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

const COUNT: u8 = 4;
const REMOVED: u8 = 2;
const ROOT_BYTES: u64 = crate::failover::records::ROOT_UNITS * IO_UNIT as u64;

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
}

impl Failed {
    fn reads(self, start: u64) -> bool {
        let unit = start / IO_UNIT as u64;
        match self {
            Failed::Unit => start >= ROOT_BYTES && unit < u64::from(block_unit(0)),
            Failed::Block => unit == u64::from(block_unit(1)),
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
    wrote: Vec<u64>,
    record_kept: bool,
    faulted: Option<u64>,
    forced_cold: MetadataOutcome,
    written: Written,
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
    let ((warm, reason), readiness, removed, found, reads, wrote, faulted) = {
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
                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                faulted = Some(start);
            }
            tick(&mut volume, &control);
        }
        let warm = volume.metadata_outcome();
        let reason = volume.open_reason().to_string();
        let readiness = volume.readiness();
        let reads = root_reads(&control);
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
        let found = {
            let pool = storage.live_pool().expect("the pool");
            let mut access = pool.lock().expect("the pool gate");
            let resident = access.tables().state.ledger.resident;
            access.release();
            resident
        };
        PARK.with(|park| park.set(false));
        (
            (warm, reason),
            readiness,
            removed,
            found,
            reads,
            wrote,
            faulted,
        )
    };
    let record_kept = shard_record(&records) == before && *a.media.borrow() == media;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let next = ServingAuthority::fixture_under(session_at(9, 0));
    let (mut volume, control) =
        attach_under(&storage, &buffers, &a.media, next).expect("the cold attach admits");
    let forced_cold = run(&mut volume, &control);
    Seen {
        warm,
        reason,
        readiness,
        removed,
        found,
        root_reads: reads,
        wrote,
        record_kept,
        faulted,
        forced_cold,
        written,
    }
}

fn held_with_nothing_written(seen: &Seen, refusal: LoadRefusal, case: &str) {
    assert_eq!(
        seen.warm,
        MetadataOutcome::Unloadable(refusal),
        "{case}: {seen:?}"
    );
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
        assert_eq!(
            seen.root_reads,
            [(0, IO_UNIT as u32), (IO_UNIT as u64, IO_UNIT as u32)],
            "{area:?}: one read of each root slot"
        );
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
        assert_eq!(
            seen.warm,
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: 0x8005
            },
            "{case}: {seen:?}"
        );
        assert_eq!(seen.readiness, State::Withheld, "{case}: {seen:?}");
        assert_eq!(seen.found, 0, "{case}: the refused attach installs nothing");
        assert_eq!(
            seen.wrote, [0u64; 0],
            "{case}: the refused attach writes nothing"
        );
        assert!(
            seen.record_kept,
            "{case}: the shard record and the media are unchanged"
        );
    }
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
    use crate::host::serve::tests::{restart_over, warm_volume_from};
    use crate::storage::warm_sim::{sealed_suffix_block, suffix_block};
    for reader in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let _facts = (reader == BlockWrite::Sealed).then(|| OneBlock::hold(reader));
        let (store, media, _) = match reader {
            BlockWrite::Atomic => warm_volume_from(0, sealed_suffix_block),
            BlockWrite::Sealed => warm_volume_from(0, suffix_block),
        };
        let roots = [0, IO_UNIT].map(|at| {
            let version = media.borrow()[at + 8..at + 10].try_into().unwrap();
            u16::from_le_bytes(version)
        });
        let written = match reader {
            BlockWrite::Atomic => 0x8004,
            BlockWrite::Sealed => 0x8005,
        };
        assert_eq!(roots, [written; 2], "{reader:?}: the tenure's own roots");
        let recorded = shard_now(&store);
        let named = recorded.checkpoint;
        assert!(named.is_some(), "{reader:?}: the record names a checkpoint");
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let committed = commits();
        let before = media.borrow().clone();
        let (exit, target, outcome, writes) = restart_over(&store, &media);
        assert_eq!(
            outcome,
            Some(MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding)),
            "{reader:?}"
        );
        assert_eq!(exit, Exit::Held { recovery: target }, "{reader:?}");
        assert_eq!(writes, 0, "{reader:?}: the attach writes nothing");
        assert!(
            *media.borrow() == before,
            "{reader:?}: the media is unchanged"
        );
        let bumped = ShardRecord {
            attempts: recorded.attempts + 1,
            ..recorded
        };
        assert_eq!(
            shard_now(&store),
            bumped,
            "{reader:?}: the record holds the restart's bump and the same named checkpoint"
        );
        assert_eq!(
            commits(),
            committed + 1,
            "{reader:?}: the restart's bump is the shard record's one commit"
        );
    }
}
