use std::collections::BTreeMap;

use super::capture::CaptureEntry;
use super::delta::{
    Cause, Change, INSERT_FIXED, Packer, Record, SHORT_LEN, UNIT_LEN, identity_of, replace_len,
};
use super::delta_replay::{Fate, Seek};
use super::delta_replay_oracle::alike;
use super::delta_replay_tests::limits;
use super::delta_tests::{SESSION, remove, shard, short_body, wide};
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::suffix_tests::{layout, opened, take};
use crate::failover::records::Suffix;
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;

const CAUSES: [Cause; 3] = [Cause::Evict, Cause::Invalidate, Cause::Expire];
const SLOTS: usize = 48;
const BLOCKS: u64 = 256;
const LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 100_000_000,
    queue_blocks: 8,
    oldest_ns: 1_000_000_000,
    uncertified: 1 << 40,
    rest_ns: 50_000_000,
};

type Unit = Box<[u8; UNIT_LEN]>;

fn earlier(entry: CaptureEntry) -> CaptureEntry {
    CaptureEntry {
        session: SESSION - 2,
        ..entry
    }
}

#[test]
fn a_change_in_the_short_form_is_the_body_laid_out_by_hand_and_shorter_than_its_long_form() {
    let old = wide(5, 40, 1);
    for (old, saved) in [(old.clone(), 48), (earlier(old), 40)] {
        for (cause, extents) in CAUSES.into_iter().flat_map(|cause| {
            let brought = [None, Some(1), Some(3), Some(600)];
            brought.map(|extents| (cause, extents))
        }) {
            let new = extents.map(|extents| wide(6, 48, extents));
            let gone = identity_of(&old);
            let change = Change {
                removed: Some((&gone, cause)),
                inserted: new.as_ref(),
                place: None,
            };
            let written = |short: Option<u64>| {
                let mut body = Vec::new();
                let frame = change.frame(short, &mut Vec::new()).expect("a change");
                change.write(short, &mut body);
                let (kind, len) = frame.parts();
                assert_eq!(len, body.len(), "the frame states the body's length");
                (kind, body)
            };
            let brought = new.as_ref().map(|new| (new, None));
            let expected = short_body(&old, cause, SESSION, brought);
            let short = written(Some(SESSION));
            assert_eq!(short, expected, "{cause:?} {extents:?}");
            assert_eq!(written(None).1.len() - short.1.len(), saved);
        }
    }
    let new = wide(6, 48, 1);
    let insert = Change {
        removed: None,
        inserted: Some(&new),
        place: None,
    };
    let frame = |short| insert.frame(short, &mut Vec::new());
    assert_eq!(frame(Some(SESSION)), frame(None));
}

fn log(write: BlockWrite, short: bool, end: u64) -> SuffixLog {
    let mut log = SuffixLog::under(short);
    log.seals(write);
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end,
    };
    let reader = (Crc32c::detect(), shard());
    assert!(log.open(reader, (LIMITS, &layout(BLOCKS)), suffix, 0));
    log
}

fn written(write: BlockWrite, short: bool, history: &[Record]) -> Vec<Unit> {
    let (mut log, mut units) = (log(write, short, BLOCKS), Vec::new());
    let drain = |log: &mut SuffixLog, units: &mut Vec<Unit>| {
        while let Some((lsn, unit)) = take(log) {
            assert_eq!(lsn, units.len() as u64);
            units.push(unit);
            log.written(lsn);
        }
    };
    for record in history {
        log.append(0, record).expect("the log admits the change");
        drain(&mut log, &mut units);
    }
    log.flush_due(u64::MAX);
    drain(&mut log, &mut units);
    units
}

fn drawn(seed: u64) -> (Vec<CaptureEntry>, Vec<Record>, Vec<CaptureEntry>) {
    let mut rng = SplitMix64::new(seed);
    let mut incarnations = [2_u64; SLOTS];
    let mut entry = |slot: usize, extents: usize| {
        incarnations[slot] += 1;
        CaptureEntry {
            allocation: (slot as u64) << 32 | incarnations[slot],
            version: incarnations[slot],
            ..wide(slot, 8 * slot as u64, extents)
        }
    };
    let base: Vec<_> = (0..SLOTS / 2).map(|slot| earlier(entry(slot, 1))).collect();
    let mut standing: BTreeMap<usize, CaptureEntry> = base
        .iter()
        .cloned()
        .map(|held| (held.slot(), held))
        .collect();
    let mut free: Vec<usize> = (SLOTS / 2..SLOTS).collect();
    let mut history = Vec::new();
    for _ in 0..1_500 {
        let gone = standing
            .keys()
            .nth(rng.below(SLOTS as u64) as usize)
            .copied();
        let old = gone.and_then(|slot| standing.remove(&slot));
        let cause = CAUSES[rng.below(3) as usize];
        let brings = old.is_none() || rng.below(3) > 0;
        let at = rng.below(free.len().max(1) as u64) as usize;
        let new = (brings && !free.is_empty()).then(|| {
            let slot = free.swap_remove(at);
            entry(slot, 1 + rng.below(4) as usize)
        });
        if let Some(new) = &new {
            standing.insert(new.slot(), new.clone());
        }
        free.extend(old.as_ref().map(CaptureEntry::slot));
        history.extend(match (old, new) {
            (Some(old), Some(new)) => Some(Record::Replace {
                old: identity_of(&old),
                cause,
                new,
            }),
            (Some(old), None) => Some(remove(&old, cause)),
            (None, new) => new.map(Record::Insert),
        });
    }
    (base, history, standing.into_values().collect())
}

fn left(write: BlockWrite, units: &[Unit], base: &[CaptureEntry]) -> Vec<CaptureEntry> {
    let end = units.len() as u64;
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: end,
        end,
    };
    let arrived = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
        unit.copy_from_slice(&units[lsn as usize][..]);
        true
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    let (layout, limits) = (layout(BLOCKS), limits());
    let bounds = (&layout, &limits, None);
    let (live, report, patch, _) = alike(write, reader, bounds, 0, &[suffix], arrived).unwrap();
    assert!(report.installable(), "{report:?}");
    let mut seek = Seek::default();
    let kept = base
        .iter()
        .filter(|entry| patch.fate(&mut seek, &identity_of(entry), &entry.extents) == Fate::Kept);
    let mut left: Vec<_> = kept.cloned().chain(live).collect();
    left.sort_by_key(CaptureEntry::slot);
    left
}

#[test]
fn a_log_that_writes_its_removals_short_leaves_the_table_of_its_changes_in_fewer_blocks() {
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        for seed in 0..40 {
            let (base, history, standing) = drawn(seed);
            let [long, short] = [false, true].map(|short| written(write, short, &history));
            for units in [&long, &short] {
                assert_eq!(
                    left(write, units, &base),
                    standing,
                    "{write:?}, seed {seed}"
                );
            }
            assert!(
                4 * short.len() <= 3 * long.len(),
                "{write:?}, seed {seed}: {} blocks short, {} long",
                short.len(),
                long.len()
            );
        }
    }
}

#[test]
fn a_log_made_to_write_its_removals_short_does_and_admits_each_fill_as_wide_as_the_long_form() {
    for (write, extents) in [(BlockWrite::Atomic, 480), (BlockWrite::Sealed, 466)] {
        let blocks = |len| Packer::plan(write, 0, len).map(|(last, _)| last + 1);
        let short_len = SHORT_LEN + size_of::<u64>() + INSERT_FIXED + 8 * extents;
        let spans = (blocks(short_len), blocks(replace_len(extents)));
        assert_eq!(spans, (Some(1), Some(2)), "premise: the forms part here");
        for short in [false, true] {
            assert_eq!(
                log(write, short, 1).admits_fill(extents),
                Err(SuffixRefusal::Reserved),
                "{write:?}, short {short}: a log that asks for its short body, or for the room of a block with no tag \
                 in its sectors, admits this FILL to one block"
            );
        }
    }
    let mut log = log(BlockWrite::Atomic, true, BLOCKS);
    let long = opened((LIMITS, BLOCKS), (0, BLOCKS), 0);
    for extents in [1, 400, 2_115] {
        assert_eq!(log.admits_fill(extents), long.admits_fill(extents));
    }
    let old = wide(0, 0, 1);
    log.append(0, &remove(&old, Cause::Evict)).unwrap();
    log.flush_due(u64::MAX);
    let (_, unit) = take(&mut log).expect("a block");
    let (kind, body) = short_body(&old, Cause::Evict, SESSION, None);
    let mut part = vec![kind, 0, body.len() as u8, 0];
    part.extend([0; 12 - 2]);
    part.extend([1, 0]);
    part.extend(&body);
    let held = unit.windows(part.len()).filter(|held| *held == part);
    assert_eq!(held.count(), 1, "one part of kind {kind}, the first record");
}
