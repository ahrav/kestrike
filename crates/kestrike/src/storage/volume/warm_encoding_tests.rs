//! Warm recovery checks the block-write encoding of the suffix blocks at or above the certified end.

use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, stored_c, takeover_of,
};
use crate::storage::device::BlockWrite;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::recovery::{LoadRefusal, session_at};
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{OneBlock, attach_under};
use crate::storage::warm_sim::{
    append_suffix_as, attach_successor, block_unit, object_key, removal_of, row_unit, shard_store,
    storage, tenure_a_with, tick,
};
use crate::storage::{IO_UNIT, MetadataOutcome, Readiness, ServingAuthority};

use super::bootstrap_tests::run;
use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

const COUNT: u8 = 4;
const REMOVED: u8 = 2;

fn content(n: u8) -> Vec<u8> {
    [&object_key(n)[..4], &[n; 40][..]].concat()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tail {
    Own,
    Other,
    Neither,
}

#[derive(Debug)]
struct Seen {
    warm: MetadataOutcome,
    removed: Option<Result<(), LookupError>>,
    found: usize,
    cold: MetadataOutcome,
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

fn recovered(area: BlockWrite, tail: Tail) -> Seen {
    recovered_as(area, tail, false)
}

fn recovered_as(area: BlockWrite, tail: Tail, certified: bool) -> Seen {
    let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
    let a = tenure_a_with(COUNT, content);
    let records = shard_store(a.named, false);
    let held = |at: usize, range: std::ops::Range<usize>| {
        a.media.borrow()[at + range.start..at + range.end].to_vec()
    };
    let version = |at: usize| u16::from_le_bytes(held(at, 8..10).try_into().unwrap());
    let roots = [version(0), version(IO_UNIT)];
    let unit_key = held(row_unit(a.named, 0) as usize * IO_UNIT, 16..24);
    let entry = (a.entries.iter())
        .find(|entry| entry.key == object_key(REMOVED))
        .expect("premise: the checkpoint holds the removed object");
    let write = match tail {
        Tail::Other => other(area),
        Tail::Own | Tail::Neither => area,
    };
    let appended = append_suffix_as(&records, (0, write), &[removal_of(entry)], certified);
    assert!(
        appended.unreserved.is_none(),
        "premise: the suffix reserves"
    );
    assert_eq!(appended.blocks.len(), 1, "premise: one sealed block");
    for (lsn, bytes) in &appended.blocks {
        let at = block_unit(*lsn) as usize * IO_UNIT;
        let mut bytes = bytes.clone();
        if tail == Tail::Neither {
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
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let (warm, removed, found) = {
        let storage = storage(1);
        let buffers = arena_with(4, 9);
        let (mut volume, control, _) =
            attach_successor(&storage, &buffers, &a.media, authority, own);
        PARK.with(|park| park.set(true));
        for _ in 0..128 {
            if !volume.readiness().initializing() {
                break;
            }
            tick(&mut volume, &control);
        }
        let warm = volume.metadata_outcome();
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
        (warm, removed, found)
    };
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let next = ServingAuthority::fixture_under(session_at(9, 0));
    let (mut volume, control) =
        attach_under(&storage, &buffers, &a.media, next).expect("the cold attach admits");
    let cold = run(&mut volume, &control);
    Seen {
        warm,
        removed,
        found,
        cold,
        written,
    }
}

#[test]
fn a_warm_load_over_a_suffix_block_of_the_other_encoding_refuses_and_the_next_attach_opens_cold() {
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let seen = recovered(area, Tail::Other);
        assert_eq!(
            seen.warm,
            MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding),
            "{area:?}: {seen:?}"
        );
        assert_eq!(seen.found, 0, "{area:?}: the refused load installs nothing");
        assert_eq!(seen.cold, MetadataOutcome::Open, "{area:?}: {seen:?}");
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
        assert_eq!(
            seen.warm,
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
            "{area:?}: {seen:?}"
        );
        assert_eq!(seen.found, 0, "{area:?}: {seen:?}");
    }
}
