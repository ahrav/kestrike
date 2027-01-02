//! The journal that an owner's log writes on each device kind, read back by a start: a lost block with a later
//! checked block behind it is damage, and every removal that decodes whole counts.

use super::capture::CaptureEntry;
use super::delta::{Cause, Identity, Record, UNIT_LEN, identity_of};
use super::delta_replay::Hole;
use super::delta_replay_oracle::{SuffixLoad, replay};
use super::delta_tests::{SESSION, remove, shard, wide};
use super::suffix_tests::{kind_log, layout, take};
use crate::bind::DeviceKind::{self, Ebs, Hdd, Nvme};
use crate::failover::records::Suffix;
use crate::storage::record::Crc32c;

const REGION: u64 = 1 << 10;

/// The journal from LSN 0 that the log of an owner on `kind` writes for `records`, a block each, all sealed ahead of
/// the first write. Each command's completion is posted ahead of the next command.
fn journal(kind: DeviceKind, records: &[Record]) -> Vec<Box<[u8; UNIT_LEN]>> {
    let mut log = kind_log(kind, 0, REGION);
    for record in records {
        log.append(5, record).expect("premise: the queue has room");
        log.seal();
    }
    let mut blocks = Vec::new();
    while let Some((lsn, unit)) = take(&mut log) {
        assert_eq!(lsn, blocks.len() as u64, "premise: {kind}: the LSN order");
        blocks.push(unit);
        log.written(lsn);
    }
    assert_eq!(
        (blocks.len(), log.durable(), log.idle()),
        (records.len(), records.len() as u64, true),
        "premise: {kind}: each block is durable"
    );
    blocks
}

/// A start over `base` and `blocks`, where the units of `lost` hold no byte.
fn start(base: &[CaptureEntry], blocks: &[Box<[u8; UNIT_LEN]>], lost: u64) -> SuffixLoad {
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 64,
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    let bounds = (&layout(REGION), &super::delta_replay_tests::limits());
    let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
        *unit = match blocks.get(lsn as usize) {
            Some(block) if lsn != lost => **block,
            _ => [0; UNIT_LEN],
        };
        true
    };
    replay(reader, bounds, base.to_vec(), 0, &[own], read).unwrap()
}

fn lsns(holes: &[Hole]) -> Vec<u64> {
    holes.iter().map(|hole| hole.lsn).collect()
}

/// Five blocks, each durable: three removals and two replacements of the checkpoint's five entries. The device then
/// loses one. A writer that sends two of them in one command leaves the loss of the first of the two reading as an
/// ordinary tear, which installs and keeps entries whose whole removals stand behind it.
#[test]
fn on_every_kind_a_block_lost_behind_its_completed_write_is_damage_under_any_later_block_and_each_whole_removal_counts()
 {
    let base: Vec<CaptureEntry> = (0..5).map(|slot| wide(slot, 8 * slot as u64, 1)).collect();
    let replaced = |at: usize| Record::Replace {
        old: identity_of(&base[at]),
        cause: Cause::Evict,
        new: wide(10 + at, 100 + 8 * at as u64, 1),
    };
    let removed = |at: usize| remove(&base[at], Cause::Evict);
    let records = [removed(0), removed(1), replaced(2), removed(3), replaced(4)];
    for kind in [Ebs, Nvme, Hdd] {
        let blocks = journal(kind, &records);
        for lost in 0..5_usize {
            let load = start(&base, &blocks, lost as u64);
            let row = format!("{kind}: block {lost} of 5 lost");
            let (damage, tails) = match lost {
                4 => (vec![], vec![4]),
                _ => (vec![lost as u64], vec![]),
            };
            assert_eq!(
                (lsns(&load.report.damage), lsns(&load.report.tails)),
                (damage, tails),
                "a lost block is the tail where no checked block stands behind it, and damage elsewhere: {row}"
            );
            assert_eq!(load.installable(), lost == 4, "{row}");
            let whole: Vec<Identity> = (base.iter().enumerate())
                .filter(|(at, _)| *at != lost)
                .map(|(_, entry)| identity_of(entry))
                .collect();
            assert_eq!(
                load.report.excluded, whole,
                "each removal of a whole block counts, a replacement's among them: {row}"
            );
            assert!(load.report.behind.is_empty(), "{row}");
        }
    }
}
