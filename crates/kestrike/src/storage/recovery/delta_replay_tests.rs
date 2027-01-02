//! Replay of mutation suffixes over a checkpoint: the tombstone frontier excludes with or without holes, inserts
//! stop at their suffix's first hole, and those behind it, each in a whole record that passes its own checks, are
//! named as dropped, the halves of a record apply only once the record decodes whole, a REPLACE that decoded whole
//! excludes its old identity also where its new entry fails the reader's check, which leaves a content hole in place
//! of the insert, a stale, damaged or malformed block is a hole classified as damage or tail, and one owner per unit
//! and slot remains. A block the device could not read lists its LSN as unread, which bars the report from installing.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::HashMap;

use super::capture::CaptureEntry;
use super::checkpoint::{Checkpoint, Counted, encode_counted};
use super::delta::*;
use super::delta_replay::*;
use super::delta_replay_oracle::{Report, SuffixLoad, alike, bytes, replay};
use super::delta_tests::{
    SESSION, TAIL_UNIT, block, move_body, packed, packed_as, packed_at, packed_in, packed_sectored,
    placed, placed_body, push, remove, renamed, shard, wide,
};
use super::load_guard::{LoadCause, LoadLimits};
use super::unwritten_tests::{armed, hole as unwritten_hole, led_unit, seed};
use crate::failover::records::{Layout, Suffix};
use crate::index::Key;
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::record::{Crc32c, HeaderMismatch};
use crate::storage::seeded::SplitMix64;
use crate::storage::tail_page::{ReadPlaces, TailPlace};

impl Patch {
    /// The fate of the checkpoint entry `entry`.
    pub(crate) fn fate_of(&self, entry: &CaptureEntry) -> Fate {
        self.fate(&mut Seek::default(), &identity_of(entry), &entry.extents)
    }
}

/// Blocks on the medium by LSN, as a replay reads them.
#[derive(Default)]
struct Medium {
    units: HashMap<u64, Box<[u8; UNIT_LEN]>>,
}

impl Medium {
    fn damage(&mut self, lsn: u64) {
        self.units.get_mut(&lsn).unwrap()[UNIT_LEN / 2] ^= 0xFF;
    }

    fn write(&mut self, first: u64, units: Vec<Box<[u8; UNIT_LEN]>>) -> u64 {
        for (at, unit) in units.into_iter().enumerate() {
            self.units.insert(first + at as u64, unit);
        }
        self.units.keys().max().map_or(first, |max| max + 1)
    }

    fn replay(&self, base: &[CaptureEntry], cut: u64, ancestry: &[Suffix]) -> SuffixLoad {
        self.replay_in(1 << 20, base, cut, ancestry, |_| true)
    }

    fn replay_in(
        &self,
        blocks: u64,
        base: &[CaptureEntry],
        cut: u64,
        ancestry: &[Suffix],
        mut readable: impl FnMut(u64) -> bool,
    ) -> SuffixLoad {
        let layout = Layout {
            units: crate::failover::records::FIRST_SLOT_UNIT + blocks,
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let reader = (Crc32c::detect(), shard(), SESSION);
        replay(
            reader,
            (&layout, &limits()),
            base.to_vec(),
            cut,
            ancestry,
            |lsn, unit| {
                *unit = self.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
                readable(lsn)
            },
        )
        .unwrap()
    }
}

pub(crate) fn limits() -> LoadLimits {
    LoadLimits {
        payload_start: 0,
        payload_end: 1 << 30,
        reserve_units: 0,
        slot_count: 64,
        n_max: 1 << 20,
        record_chunk_len: 8192,
        extents: crate::storage::geometry::EXTENT_LIMIT as usize,
        tails: false,
    }
}

impl Medium {
    /// The suffix-only replay of `ancestry` from `cut`, as [`Medium::replay`] reads it.
    fn patch(&self, cut: u64, ancestry: &[Suffix]) -> (Vec<CaptureEntry>, Report, Patch) {
        let (live, report, patch, _) = self.patched(cut, ancestry, None);
        (live, report, patch)
    }

    fn checked(&self, cut: u64, ancestry: &[Suffix]) -> (Report, Checked) {
        let (_, report, _, checked) = self.patched(cut, ancestry, None);
        (report, checked)
    }

    fn patched(
        &self,
        cut: u64,
        ancestry: &[Suffix],
        places: Option<&ReadPlaces>,
    ) -> (Vec<CaptureEntry>, Report, Patch, Checked) {
        let layout = Layout {
            units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let tails = places.is_some();
        let limits = LoadLimits { tails, ..limits() };
        alike(
            crate::storage::device::BlockWrite::Atomic,
            (Crc32c::detect(), shard(), SESSION),
            (&layout, &limits, places),
            cut,
            ancestry,
            |lsn, unit| {
                *unit = self.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
                true
            },
        )
        .unwrap()
    }
}

pub(super) fn suffix(start: u64, certified: u64, end: u64) -> Suffix {
    Suffix {
        session: SESSION,
        start,
        certified,
        end,
    }
}

fn ids(entries: &[CaptureEntry]) -> Vec<Identity> {
    entries.iter().map(identity_of).collect()
}

fn planted<T>(plant: Plant, run: impl FnOnce() -> T) -> T {
    PLANT.with(|cell| cell.set(Some(plant)));
    let out = run();
    PLANT.with(|cell| cell.set(None));
    out
}

#[test]
fn a_remove_that_never_reached_the_medium_keeps_its_entry() {
    let (x, y) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut medium = Medium::default();
    let head = medium.write(10, packed(10, &[Record::Insert(y.clone())]));
    // The REMOVE of `x` was appended at the head and never written: the block is a hole at the certified end.
    let load = medium.replay(std::slice::from_ref(&x), 10, &[suffix(10, head, head + 2)]);
    assert_eq!(
        load.entries,
        vec![x, y.clone()],
        "a lost tombstone leaves its entry eligible"
    );
    assert_eq!(load.report.tails.len(), 1);
    assert_eq!(load.report.tails[0].lsn, head);
    assert!(load.report.damage.is_empty() && load.report.excluded.is_empty());
    assert!(load.installable(), "a load with only a tail installs");
    // Over a region of 4 blocks, a suffix recorded 6 long reads LSNs 0..4 and lists the region's end as unread; a
    // read the device fails is an unread hole that keeps the load from installing.
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(y)]));
    let mut asked = Vec::new();
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 6, 6)], |lsn| {
        asked.push(lsn);
        lsn != 1
    });
    assert_eq!(asked, vec![0, 1, 2, 3]);
    assert_eq!(load.report.unread, vec![4, 1]);
    assert_eq!(
        load.report.damage,
        vec![Hole {
            lsn: 1,
            cause: BlockHole::Unread
        }]
    );
    assert!(!load.installable());
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 4, 4)], |_| true);
    assert!(load.report.unread.is_empty());
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 1, 4)], |lsn| lsn != 1);
    assert!(load.report.damage.is_empty());
    assert_eq!(
        load.report.tails,
        [Hole {
            lsn: 1,
            cause: BlockHole::Unread
        }],
        "an unread first hole at the certified end with no passed block after it is the tail"
    );
    assert_eq!(load.report.unread, vec![1]);
    assert!(!load.installable(), "an unread block alone holds the load");
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 1, 6)], |_| true);
    assert!(load.report.damage.is_empty());
    assert_eq!(load.report.unread, vec![4]);
    assert!(
        !load.installable(),
        "a suffix past its region alone holds the load"
    );
    let healed = medium.replay_in(4, &[], 0, &[suffix(0, 1, 4)], |_| true);
    assert!(healed.installable());
}

/// A failed read at any position of a suffix certified to its end makes that block's LSN the one unread LSN and the
/// suffix's damage hole, and holds the load from installing. An unread first block at the certified end, before a block
/// that passed its checks, is damage as well.
#[test]
fn a_failed_read_at_each_position_of_a_suffix_lists_its_lsn_unread_and_holds_the_load() {
    let inserts: Vec<CaptureEntry> = (0..3).map(|at| wide(at, 4096 * at as u64, 484)).collect();
    let records: Vec<Record> = inserts.iter().cloned().map(Record::Insert).collect();
    let units = packed(5, &records);
    for (at, record) in records.iter().enumerate() {
        let alone = packed_at(block(5 + at as u64), [(at as u64, record)]);
        assert!(
            alone.len() == 1 && alone[0] == units[at],
            "block {at} holds insert {at} alone"
        );
    }
    let mut medium = Medium::default();
    let head = medium.write(5, units);
    assert_eq!(head, 8, "each insert fills one block");
    let ancestry = [suffix(5, head, head)];
    let run = |fault: Option<usize>| {
        let (mut reads, mut failed) = (Vec::new(), Vec::new());
        let load = medium.replay_in(3, &[], 5, &ancestry, |lsn| {
            reads.push(lsn);
            let fails = Some(reads.len()) == fault;
            failed.extend(fails.then_some(lsn));
            !fails
        });
        (reads, failed, load)
    };
    let (clean, _, load) = run(None);
    assert_eq!(clean, [5, 6, 7], "the clean replay reads each block once");
    assert_eq!(load.entries, inserts);
    assert!(load.installable());
    let mut unread = Vec::new();
    for n in 1..=clean.len() {
        let (reads, failed, load) = run(Some(n));
        let [lsn] = failed[..] else {
            panic!("read {n} alone fails: {failed:?}");
        };
        assert_eq!(reads, clean, "read {n}: every block is read once");
        assert_eq!(load.report.unread, [lsn], "read {n}");
        let hole = Hole {
            lsn,
            cause: BlockHole::Unread,
        };
        assert_eq!(load.report.damage, [hole], "read {n}");
        assert!(
            load.report.tails.is_empty(),
            "read {n}: the hole is damage alone"
        );
        assert_eq!(
            load.entries,
            inserts[..n - 1],
            "read {n}: the inserts before the hole apply"
        );
        assert_eq!(
            load.report.dropped,
            ids(&inserts[n..]),
            "read {n}: the inserts behind the hole are dropped"
        );
        assert!(!load.installable(), "read {n}");
        unread.extend(load.report.unread);
    }
    assert_eq!(
        unread, clean,
        "the replay reports each read of the clean replay unread once"
    );
    let load = medium.replay_in(3, &[], 5, &[suffix(5, 5, 8)], |lsn| lsn != 5);
    let hole = Hole {
        lsn: 5,
        cause: BlockHole::Unread,
    };
    assert_eq!(
        (load.report.damage, load.report.tails, load.report.unread),
        (vec![hole], vec![], vec![5]),
        "an unread first hole at the certified end before a passed block is damage"
    );
}

#[test]
fn a_removal_after_the_cut_excludes_a_snapshot_member_through_the_suffix() {
    let (x, y) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut medium = Medium::default();
    // The cut is sealed at head 10; the removal of snapshot member `x` lands at or above it.
    let head = medium.write(10, packed(10, &[remove(&x, Cause::Evict)]));
    let load = medium.replay(&[x.clone(), y.clone()], 10, &[suffix(10, head, head)]);
    assert_eq!(load.entries, vec![y]);
    assert_eq!(load.report.excluded, ids(&[x]));
    assert!(load.report.tails.is_empty() && load.report.damage.is_empty());
}

#[test]
fn a_replace_on_another_extent_excludes_the_old_identity_and_installs_the_new_or_neither() {
    let old = wide(0, 0, 1);
    let mut new = wide(0, 8, 600);
    new.allocation += 1;
    let mut new_short = wide(0, 8, 1);
    new_short.allocation += 1;
    let replace = |new: &CaptureEntry| Record::Replace {
        old: identity_of(&old),
        cause: Cause::Evict,
        new: new.clone(),
    };
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &[replace(&new_short)]));
    let load = medium.replay(std::slice::from_ref(&old), 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![new_short.clone()]);
    assert_eq!(load.report.excluded, ids(std::slice::from_ref(&old)));
    // The replacement torn across two blocks: its second block never landed, so the old entry stays and the new
    // one is lost; the key never has two identities.
    let mut torn = Medium::default();
    let units = packed(0, &[replace(&new)]);
    assert!(units.len() >= 2);
    let head = units.len() as u64;
    torn.write(0, units[..1].to_vec());
    let load = torn.replay(std::slice::from_ref(&old), 0, &[suffix(0, 1, head)]);
    assert_eq!(load.entries, vec![old.clone()]);
    assert!(
        load.report.excluded.is_empty(),
        "a torn record excludes nothing"
    );
    assert_eq!(load.report.tails.len(), 1);
    assert_eq!(
        load.report.damage[..],
        [],
        "the torn block is above the certified end"
    );
    let open = torn.replay(std::slice::from_ref(&old), 0, &[suffix(0, 1, 1)]);
    assert_eq!(open.entries, vec![old.clone()]);
    assert_eq!(
        open.report.damage,
        vec![Hole {
            lsn: 0,
            cause: BlockHole::Content
        }],
        "a record still open at the end of its suffix is damage"
    );
    let partial = planted(Plant::PartialRecord, || {
        torn.replay(std::slice::from_ref(&old), 0, &[suffix(0, 1, head)])
    });
    assert_eq!(
        partial.report.excluded,
        ids(&[old]),
        "PartialRecord: the cut REPLACE excludes its old identity and installs nothing"
    );
    assert_eq!(partial.entries, vec![]);
}

#[test]
fn a_damaged_remove_block_stops_inserts_and_leaves_one_owner_per_unit() {
    let x = wide(0, 0, 1);
    let y = wide(1, 0, 1);
    let mut medium = Medium::default();
    let mut units = packed(0, &[remove(&x, Cause::Evict)]);
    // Resealed at LSN 1 as the second block of the chain: the sequence continues from the removal.
    let crc = Crc32c::detect();
    let mut packer = Packer::default();
    let (kind, body) = Record::Insert(y.clone()).body().unwrap();
    push(&mut packer, 1, (kind, &body));
    packer.seal();
    let second = seal(crc, block(1), &packer.sealed.pop_front().unwrap());
    units.push(second);
    let head = medium.write(0, units);
    let whole = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, head, head)]);
    assert_eq!(
        whole.entries,
        vec![y.clone()],
        "intact: X leaves, Y owns the unit"
    );
    // The REMOVE's block is damaged after it was certified.
    medium.damage(0);
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, head, head)]);
    assert_eq!(
        load.entries,
        vec![x.clone()],
        "Y is behind the hole and does not apply"
    );
    assert_eq!(
        load.report.damage.len(),
        1,
        "the hole below the certified end is damage"
    );
    assert_eq!(load.report.damage[0].lsn, 0);
    assert!(
        whole.installable() && !load.installable(),
        "damage keeps the load from installing"
    );
    assert!(load.report.withheld.is_empty(), "one owner of the unit");
    assert_eq!(
        load.report.dropped,
        ids(std::slice::from_ref(&y)),
        "the dropped insert is named"
    );
    // The skip-holes control applies Y behind the hole, and Y's later level supersedes X on unit 0.
    let skipped = planted(Plant::SkipHoles, || {
        medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, head, head)])
    });
    assert_eq!(
        skipped.entries,
        vec![y],
        "SkipHoles applies the insert behind the hole"
    );
    assert_eq!(skipped.report.superseded, ids(&[x]));
}

#[test]
fn a_record_missing_its_last_part_applies_nothing_and_earlier_records_apply() {
    let (a, wide_b, c) = (wide(0, 0, 1), wide(1, 8, 700), wide(2, 800, 1));
    let units = packed(
        0,
        &[
            Record::Insert(a.clone()),
            Record::Insert(wide_b.clone()),
            Record::Insert(c.clone()),
        ],
    );
    assert!(units.len() >= 2);
    let head = units.len() as u64;
    let mut medium = Medium::default();
    medium.write(0, units[..units.len() - 1].to_vec());
    let load = medium.replay(&[], 0, &[suffix(0, 0, head)]);
    assert_eq!(
        load.entries,
        vec![a.clone()],
        "A applies, cut B and later C do not"
    );
    assert_eq!(
        load.report.tails.len(),
        1,
        "the missing block holds B's tail and C"
    );
}

#[test]
fn replay_starts_at_the_cut_inside_a_kept_suffix_and_a_later_suffix_starts_fresh() {
    let (a, b, c) = (wide(0, 0, 1), wide(1, 8, 1), wide(2, 16, 1));
    let mut medium = Medium::default();
    let mut head = medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    head = medium.write(head, packed(head, &[Record::Insert(b.clone())]));
    let cut = head;
    head = medium.write(head, packed(head, &[remove(&b, Cause::Expire)]));
    let first = Suffix {
        session: SESSION,
        start: 0,
        certified: head,
        end: head + 1,
    };
    // Tenure B's suffix after A's reserved end; A's unwritten block is A's tail, and B's insert still applies.
    let next = Suffix {
        session: SESSION,
        start: head + 1,
        certified: head + 2,
        end: head + 2,
    };
    medium.write(head + 1, packed(head + 1, &[Record::Insert(c.clone())]));
    let load = medium.replay(&[a.clone(), b.clone()], cut, &[first, next]);
    assert_eq!(
        load.entries,
        vec![a, c],
        "records below the cut are not replayed"
    );
    assert_eq!(load.report.excluded, ids(&[b]));
    assert_eq!(load.report.tails.len(), 1);
    assert_eq!(load.report.tails[0].lsn, head);
}

#[test]
fn a_hole_is_damage_below_the_certified_end_or_before_a_passed_block_and_otherwise_the_tail() {
    let (a, b) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    // LSN 1's unit holds a block of LSN 5 from an earlier ring cycle.
    medium.write(1, packed(5, &[Record::Insert(b.clone())]));
    let load = medium.replay(&[], 0, &[suffix(0, 2, 2)]);
    assert_eq!(load.entries, vec![a.clone()]);
    assert_eq!(load.report.damage.len(), 1);
    assert!(matches!(load.report.damage[0].cause, BlockHole::Header(_)));
    // A block whose sequence does not continue the block before it.
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    let mut packer = Packer::default();
    let (kind, body) = Record::Insert(b.clone()).body().unwrap();
    push(&mut packer, 5, (kind, &body));
    packer.seal();
    medium.units.insert(
        1,
        seal(
            Crc32c::detect(),
            block(1),
            &packer.sealed.pop_front().unwrap(),
        ),
    );
    let load = medium.replay(&[], 0, &[suffix(0, 1, 2)]);
    assert_eq!(load.entries, vec![a]);
    assert!(load.report.tails.is_empty());
    assert_eq!(
        load.report.damage,
        vec![Hole {
            lsn: 1,
            cause: BlockHole::Content
        }],
        "a block of its identity and crc that breaks the sequence was written whole, so its hole is damage"
    );
    // Above the certified end, a stale block with nothing valid after it is the tail; a flipped block followed by an
    // intact block of its suffix is damage.
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(b.clone())]));
    medium.write(1, packed(9, &[Record::Insert(wide(2, 16, 1))]));
    let load = medium.replay(&[], 0, &[suffix(0, 1, 3)]);
    assert!(load.report.damage.is_empty() && load.installable());
    assert_eq!(load.report.tails.len(), 1);
    assert!(matches!(load.report.tails[0].cause, BlockHole::Header(_)));
    let mut medium = Medium::default();
    let head = medium.write(
        0,
        packed(0, &[Record::Insert(b), Record::Insert(wide(2, 16, 700))]),
    );
    medium.damage(0);
    let load = medium.replay(&[], 0, &[suffix(0, 0, head)]);
    assert_eq!(load.report.damage.len(), 1);
    assert_eq!(load.report.damage[0].lsn, 0);
    assert!(load.report.tails.is_empty());
}

fn paired(mut entry: CaptureEntry) -> CaptureEntry {
    (entry.deadline_ns, entry.lifetime_ms) = (5_000_000_000, 1_000);
    entry
}

#[test]
fn a_replay_that_names_a_dropped_insert_holds_damage_and_is_not_installable() {
    let (a, b) = (wide(0, 0, 1), paired(wide(1, 8, 1)));
    for certified in 0..=2 {
        let mut medium = Medium::default();
        medium.write(0, packed(0, &[Record::Insert(a.clone())]));
        let head = medium.write(1, packed(1, &[Record::Insert(b.clone())]));
        assert_eq!(head, 2, "premise: one block an insert");
        medium.damage(0);
        let load = medium.replay(&[], 0, &[suffix(0, certified, head)]);
        assert_eq!(load.report.dropped, ids(std::slice::from_ref(&b)));
        assert_eq!(
            (load.report.damage.len(), load.report.tails.len()),
            (1, 0),
            "certified to {certified}: the block behind the hole passed, so the hole is damage"
        );
        assert!(!load.installable(), "certified to {certified}");
        let mut medium = Medium::default();
        medium.write(0, packed(0, &[Record::Insert(a.clone())]));
        medium.write(1, packed(1, &[Record::Insert(b.clone())]));
        medium.damage(1);
        let load = medium.replay(&[], 0, &[suffix(0, certified.min(1), head)]);
        assert_eq!(load.entries, std::slice::from_ref(&a));
        assert_eq!(
            (load.report.dropped.len(), load.report.tails.len()),
            (0, 1),
            "certified to {certified}: a tail names no dropped insert"
        );
        assert!(load.installable(), "certified to {certified}");
    }
}

#[test]
fn the_replay_counts_each_discarded_insert_that_stores_a_present_pair() {
    let replayed = |records: &[Record]| {
        let mut medium = Medium::default();
        let head = medium.write(0, packed(0, records));
        let (live, report, _) = medium.patch(0, &[suffix(0, head, head)]);
        assert!(report.installable(), "premise: the suffix replays whole");
        (live, report)
    };
    let insert = |entry: &CaptureEntry| Record::Insert(entry.clone());
    let (x, y) = (wide(0, 0, 1), wide(1, 8, 1));
    let rekeyed = |entry: &CaptureEntry| CaptureEntry {
        key: x.key,
        ..entry.clone()
    };
    let shared = |entry: &CaptureEntry| CaptureEntry {
        extents: x.extents.clone(),
        ..entry.clone()
    };

    let (live, report) = replayed(&[insert(&paired(x.clone())), insert(&y)]);
    assert_eq!((live.len(), report.paired), (2, 0), "a kept insert");

    let removed = paired(x.clone());
    let records = [insert(&removed), remove(&removed, Cause::Evict), insert(&y)];
    let (live, report) = replayed(&records);
    assert_eq!(
        (live, report.paired),
        (vec![y.clone()], 1),
        "an excluded insert"
    );
    let (_, report) = replayed(&[insert(&x), remove(&x, Cause::Evict)]);
    assert_eq!(report.paired, 0, "an excluded insert of the absent pair");

    let later = rekeyed(&y);
    let (live, report) = replayed(&[insert(&paired(x.clone())), insert(&later)]);
    assert_eq!(report.superseded, ids(std::slice::from_ref(&x)));
    assert_eq!(
        (live, report.paired),
        (vec![later.clone()], 1),
        "a superseded insert"
    );
    let later = paired(later);
    let (live, report) = replayed(&[insert(&x), insert(&later)]);
    assert_eq!(
        (live, report.paired),
        (vec![later], 0),
        "the insert that supersedes"
    );

    let peer = shared(&y);
    let (live, report) = replayed(&[insert(&paired(x.clone())), insert(&paired(peer.clone()))]);
    assert_eq!(report.withheld.len(), 2);
    assert_eq!((live.len(), report.paired), (0, 2), "two withheld inserts");
    let (_, report) = replayed(&[insert(&paired(x.clone())), insert(&peer)]);
    assert_eq!(report.paired, 1, "one of two withheld inserts");

    let row = paired(x.clone());
    let removal = [remove(&row, Cause::Evict)];
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &removal));
    let load = medium.replay(std::slice::from_ref(&row), 0, &[suffix(0, head, head)]);
    assert_eq!(
        load.entries.len(),
        0,
        "the record removes the checkpoint's row"
    );
    assert_eq!(
        load.report.paired, 0,
        "a removed checkpoint row is no suffix insert"
    );
}

const UNWRITTEN: u64 = 0x00DE_17A5_EED0_0003;

type Shown = (Vec<CaptureEntry>, Vec<(u64, bool)>, Vec<(u64, bool)>, bool);

fn shown(load: &SuffixLoad) -> Shown {
    let headers = |holes: &[Hole]| {
        let header = |hole: &Hole| (hole.lsn, matches!(hole.cause, BlockHole::Header(_)));
        holes.iter().map(header).collect()
    };
    let report = &load.report;
    (
        load.entries.clone(),
        headers(&report.damage),
        headers(&report.tails),
        load.installable(),
    )
}

fn seeded_units() -> [Box<[u8; UNIT_LEN]>; 2] {
    let mut words = SplitMix64::new(UNWRITTEN);
    let mut plain = Box::new([0; UNIT_LEN]);
    seed(&mut words, &mut plain[..]);
    [led_unit(&mut words), plain]
}

fn never_written(units: Option<[Box<[u8; UNIT_LEN]>; 2]>) -> [Shown; 2] {
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(wide(0, 0, 1))]));
    for (lsn, unit) in (1..).zip(units.into_iter().flatten()) {
        medium.units.insert(lsn, unit);
    }
    let tail = medium.replay(&[], 0, &[suffix(0, 1, 3)]);
    let hole = medium.replay(&[], 0, &[suffix(0, 2, 3)]);
    [shown(&tail), shown(&hole)]
}

fn seeded_lsns_read_as_over_zeros() {
    let a = wide(0, 0, 1);
    let zeros = never_written(None);
    let tail = (vec![a.clone()], vec![], vec![(1, true)], true);
    let hole = (vec![a], vec![(1, true)], vec![], false);
    assert_eq!(zeros, [tail, hole], "LSNs 1 and 2 hold zeros");
    let [led, plain] = seeded_units();
    for unit in [&led, &plain] {
        assert!(
            unit.iter().any(|&byte| byte != 0),
            "seed {UNWRITTEN:#x}: a never-written unit holds nonzero bytes"
        );
    }
    assert_eq!(
        never_written(Some(seeded_units())),
        zeros,
        "seed {UNWRITTEN:#x}: never-written LSNs of seeded bytes read as the tail and the hole they read over zeros (Plant::MagicAlone fails here)"
    );
    let past_magic = Some(BlockHole::Header(HeaderMismatch::Version {
        found: u32::from_le_bytes(led[8..12].try_into().unwrap()),
    }));
    assert_eq!(unwritten_hole(block(1), &led), past_magic);
    let found = u64::from_le_bytes(plain[..8].try_into().unwrap());
    let at_magic = Some(BlockHole::Header(HeaderMismatch::Magic { found }));
    assert_eq!(unwritten_hole(block(2), &plain), at_magic);
}

/// With `armed`, the seeded unit carrying the record magic at LSN 1 fails the comparison with the replay over zeros.
#[test]
fn never_written_lsns_of_seeded_bytes_read_as_the_tail_and_the_hole_they_read_over_zeros() {
    seeded_lsns_read_as_over_zeros();
    let failed = armed(seeded_lsns_read_as_over_zeros);
    assert!(
        failed.contains(
            "read as the tail and the hole they read over zeros (Plant::MagicAlone fails here)"
        ),
        "{failed}"
    );
}

#[test]
fn a_later_insert_of_a_key_supersedes_the_checkpoints_identity_and_every_earlier_one() {
    let first = wide(0, 0, 1);
    let mut second = wide(3, 8, 1);
    second.key = first.key;
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &[Record::Insert(second.clone())]));
    let load = medium.replay(std::slice::from_ref(&first), 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![second]);
    assert_eq!(load.report.superseded, ids(&[first]));
}

#[test]
fn an_exclusion_applies_whatever_its_order_against_a_hole() {
    let (x, y) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut medium = Medium::default();
    let mut head = medium.write(0, packed(0, &[Record::Insert(y.clone())]));
    head += 1;
    head = medium.write(head, packed(head, &[remove(&x, Cause::Invalidate)]));
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![y]);
    assert_eq!(
        load.report.excluded,
        ids(std::slice::from_ref(&x)),
        "the tombstone after the hole still excludes"
    );
    assert_eq!(load.report.damage.len(), 1);
    // A split INSERT and a REMOVE of X pack into two blocks; the first is damaged, so the second's continuation
    // part drops and its whole REMOVE still excludes X.
    let split = wide(2, 16, 700);
    let units = packed(0, &[Record::Insert(split), remove(&x, Cause::Evict)]);
    assert_eq!(units.len(), 2);
    let mut medium = Medium::default();
    let head = medium.write(0, units);
    medium.damage(0);
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![]);
    assert_eq!(load.report.excluded, ids(&[x]));
    assert!(
        load.report.dropped.is_empty(),
        "the torn insert never completes"
    );
    assert_eq!(load.report.damage.len(), 1);
    assert_eq!(load.report.damage[0].lsn, 0);
}

fn owner(slot: usize, extents: &[(u64, u32)]) -> CaptureEntry {
    let mut entry = wide(slot, 0, 1);
    entry.key[8] = extents[0].0 as u8;
    entry.extents = extents
        .iter()
        .map(|&(start, len)| {
            crate::storage::extent::ExtentLocator::new(start, len)
                .unwrap()
                .bits()
        })
        .collect();
    entry
}

/// Within one level, adjacent spans keep both owners, while a partial overlap of multi-unit extents, an overlap on an
/// entry's second extent and a shared slot withhold both entries and leave the others loaded.
#[test]
fn entries_of_one_level_sharing_a_unit_or_slot_are_both_withheld_and_adjacent_spans_are_kept() {
    let adjacent = [owner(0, &[(0, 2)]), owner(1, &[(2, 1)])];
    let second_extent = [owner(2, &[(10, 1), (20, 2)]), owner(3, &[(21, 1)])];
    let partial = [owner(4, &[(30, 1)]), owner(5, &[(30, 2)])];
    let slot = [owner(6, &[(50, 1)]), owner(6, &[(60, 1)])];
    let alone = owner(7, &[(40, 1)]);
    let base: Vec<CaptureEntry> = [
        &adjacent[..],
        &second_extent,
        &partial,
        &slot,
        std::slice::from_ref(&alone),
    ]
    .concat();
    let load = Medium::default().replay(&base, 0, &[]);
    let mut kept = adjacent.to_vec();
    kept.push(alone);
    assert_eq!(load.entries, kept);
    let mut withheld = ids(&[&second_extent[..], &partial, &slot].concat());
    let mut found = load.report.withheld.clone();
    withheld.sort_by_key(|id| id.key);
    found.sort_by_key(|id| id.key);
    assert_eq!(found, withheld);
}

/// A predecessor's certified REMOVE of X is damaged after the successor reused X's unit and slot for Y: Y's later
/// level supersedes the resurrected X, the damage is accounted, and the load guard admits the result. An entry
/// sharing only a slot with a later level's entry is superseded the same way.
#[test]
fn a_later_level_owner_supersedes_an_earlier_entry_on_its_unit_or_slot_and_the_guard_admits_the_load()
 {
    let x = owner(0, &[(0, 1)]);
    let mut y = owner(0, &[(0, 1)]);
    y.key[9] = 1;
    y.allocation += 1;
    let slot_only = owner(1, &[(5, 1)]);
    let mut successor = owner(1, &[(6, 1)]);
    successor.key[9] = 1;
    successor.allocation += 1;
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[remove(&x, Cause::Evict)]));
    medium.write(
        1,
        packed(
            1,
            &[Record::Insert(y.clone()), Record::Insert(successor.clone())],
        ),
    );
    medium.damage(0);
    let chain = [suffix(0, 1, 1), suffix(1, 2, 2)];
    let load = medium.replay(&[x.clone(), slot_only.clone()], 0, &chain);
    assert_eq!(load.entries, vec![y, successor]);
    assert_eq!(load.report.superseded, ids(&[x, slot_only]));
    assert_eq!(load.report.damage.len(), 1);
    assert!(!load.installable(), "the damaged load is held");
    assert!(load.report.withheld.is_empty());
    let limits = super::capture_tests::limits();
    let budget = crate::storage::ledger::EngineBudget::unlimited();
    assert_eq!(super::load_guard(&load.entries, limits, &budget), Ok(()));
}

/// A crc-valid block whose record does not decode as its kind is a hole: the inserts behind it are named as dropped,
/// and the block, written whole, makes it damage below a certified end that does not cover it. A block that opens
/// with a part of a record no earlier block opened is damage too.
#[test]
fn a_malformed_record_or_an_unopened_continuation_is_a_hole_that_names_the_inserts_it_drops() {
    let (a, b) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut packer = Packer::default();
    let (kind, body) = Record::Insert(a.clone()).body().unwrap();
    push(&mut packer, 0, (kind, &body));
    let (_, removal) = remove(&b, Cause::Evict).body().unwrap();
    push(&mut packer, 1, (kind, &removal));
    packer.seal();
    let mut medium = Medium::default();
    medium.units.insert(
        0,
        seal(
            Crc32c::detect(),
            block(0),
            &packer.sealed.pop_front().unwrap(),
        ),
    );
    let mut later = packed(1, &[Record::Insert(wide(2, 16, 1))]);
    let mut payload = later[0][super::checkpoint::layout().1.header_bytes()..].to_vec();
    payload[..8].copy_from_slice(&2u64.to_le_bytes());
    payload[14..22].copy_from_slice(&2u64.to_le_bytes());
    later[0] = seal(Crc32c::detect(), block(1), &payload);
    medium.write(1, later);
    let load = medium.replay(&[], 0, &[suffix(0, 0, 2)]);
    assert_eq!(load.entries, vec![a.clone()]);
    assert_eq!(
        load.report.damage,
        vec![Hole {
            lsn: 0,
            cause: BlockHole::Content
        }]
    );
    assert_eq!(load.report.dropped, ids(&[wide(2, 16, 1)]));
    // Block 1 opens with the second part of a record no earlier block opened.
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    let split = packed(0, &[Record::Insert(wide(3, 24, 700))]);
    let mut payload = split[1][super::checkpoint::layout().1.header_bytes()..].to_vec();
    payload[..8].copy_from_slice(&1u64.to_le_bytes());
    payload[14..22].copy_from_slice(&1u64.to_le_bytes());
    medium
        .units
        .insert(1, seal(Crc32c::detect(), block(1), &payload));
    let load = medium.replay(&[], 0, &[suffix(0, 0, 2)]);
    assert_eq!(load.entries, vec![a]);
    assert_eq!(
        load.report.damage,
        vec![Hole {
            lsn: 1,
            cause: BlockHole::Content
        }]
    );
}

/// A suffix's first replayed block must open a record: the writer starts every suffix and every cut on a fresh
/// record, so a first part with a nonzero index is a hole and its tail, which may hold a REMOVE, is not lost silently.
#[test]
fn a_suffix_whose_first_block_continues_an_unseen_record_is_a_hole() {
    let split = packed(0, &[Record::Insert(wide(3, 24, 700))]);
    let header = super::checkpoint::layout().1.header_bytes();
    let mut payload = split[1][header..].to_vec();
    payload[..8].copy_from_slice(&0u64.to_le_bytes());
    let mut medium = Medium::default();
    medium
        .units
        .insert(0, seal(Crc32c::detect(), block(0), &payload));
    let load = medium.replay(&[], 0, &[suffix(0, 1, 1)]);
    assert_eq!(
        load.report.damage,
        vec![Hole {
            lsn: 0,
            cause: BlockHole::Content
        }]
    );
}

/// Block 0 holds one insert and the first part of a second, and block 1 holds that insert's last part and a third
/// insert.
#[test]
fn a_failed_record_check_names_the_blocks_it_read_and_a_block_that_classes_a_hole_as_damage_names_itself()
 {
    let (a, wide_b, c) = (wide(0, 0, 1), wide(1, 8, 700), wide(2, 800, 1));
    let past = wide(limits().slot_count, 900, 1);
    let wide_past = wide(limits().slot_count, 8, 700);
    let blocks = |middle: &CaptureEntry, last: &CaptureEntry| {
        let records = [a.clone(), middle.clone(), last.clone()].map(Record::Insert);
        let units = packed(0, &records);
        assert_eq!(units.len(), 2, "the wide insert spans both blocks");
        units
    };
    let chain = [suffix(0, 0, 2)];
    let content = |lsn: u64| Hole {
        lsn,
        cause: BlockHole::Content,
    };
    let chunk = Hole {
        lsn: 0,
        cause: BlockHole::Chunk,
    };

    let mut medium = Medium::default();
    medium.write(0, blocks(&wide_b, &c));
    medium.damage(0);
    let (report, checked) = medium.checked(0, &chain);
    assert_eq!(
        (&report.damage[..], &report.dropped[..]),
        (&[chunk][..], &ids(std::slice::from_ref(&c))[..]),
        "block 1 passes its checks behind the hole, and its whole insert is dropped"
    );
    assert_eq!(
        checked,
        [(1, 1)],
        "block 1 classes the hole in block 0 as damage"
    );
    let (report, checked) = medium.checked(0, &[suffix(0, 1, 2)]);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[chunk][..], &[][..]),
        "a hole below the certified end is damage by its place"
    );

    let mut medium = Medium::default();
    medium.write(0, blocks(&wide_b, &past));
    let (report, checked) = medium.checked(0, &chain);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[content(1)][..], &[(1, 1)][..]),
        "block 1 holds every part of the insert that names a slot past the limits"
    );
    medium.damage(0);
    let (report, checked) = medium.checked(0, &chain);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[chunk][..], &[(1, 1)][..]),
        "behind the hole in block 0, block 1 fails its record check and classes the hole as damage"
    );

    let mut medium = Medium::default();
    medium.write(0, blocks(&wide_past, &c));
    let (report, checked) = medium.checked(0, &chain);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[content(1)][..], &[(0, 1)][..]),
        "the insert past the limits has its first part in block 0 and completes in block 1"
    );
    medium.write(2, packed_at(block(2), [(3, &remove(&a, Cause::Evict))]));
    let (report, checked) = medium.checked(0, &[suffix(0, 0, 3)]);
    assert_eq!(
        (&report.damage[..], &checked[..], &report.excluded[..]),
        (
            &[content(1)][..],
            &[(0, 1)][..],
            &ids(std::slice::from_ref(&a))[..]
        ),
        "block 2 opens behind the failed record check, whose blocks stay named"
    );

    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    medium.write(1, packed_at(block(1), [(7, &Record::Insert(c.clone()))]));
    let (report, checked) = medium.checked(0, &chain);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[content(1)][..], &[(0, 1)][..]),
        "block 1 opens with sequence 7 behind sequence 0 in block 0"
    );

    let mut medium = Medium::default();
    medium.write(0, blocks(&wide_b, &c)[..1].to_vec());
    let (report, checked) = medium.checked(0, &[suffix(0, 0, 1)]);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[content(0)][..], &[(0, 0)][..]),
        "the suffix ends with the wide insert open"
    );
}

/// A withheld entry bars its units and slot: an earlier level's entry on a unit only the withheld entry also owns is
/// superseded, so no unit is left to an entry whose bytes belong to another.
#[test]
fn a_withheld_entry_bars_its_units_from_earlier_levels() {
    let x = owner(0, &[(2, 1)]);
    let mut y = owner(1, &[(1, 1), (2, 1)]);
    y.key[9] = 1;
    let mut z = owner(2, &[(1, 1)]);
    z.key[9] = 2;
    let mut medium = Medium::default();
    medium.write(
        0,
        packed(0, &[Record::Insert(y.clone()), Record::Insert(z.clone())]),
    );
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, 1, 1)]);
    assert_eq!(load.entries, vec![]);
    assert_eq!(load.report.superseded, ids(&[x]));
    let mut withheld = load.report.withheld.clone();
    withheld.sort_by_key(|id| id.key);
    assert_eq!(withheld, ids(&[y, z]));
}

/// A key replaced 300 times loads only its last identity and excludes every earlier one, whether the first identity
/// comes from the checkpoint or from the suffix; a later insert of the key without a removal supersedes that last
/// identity.
#[test]
fn a_key_replaced_many_times_loads_its_last_identity() {
    let version = |at: usize| {
        let mut entry = wide(at % 60, 8 * at as u64, 1);
        (entry.key, entry.version) = ([7; 32], at as u64);
        entry.allocation = (at as u64 % 60) << 32 | (1 + at as u64 / 60);
        entry
    };
    let versions: Vec<CaptureEntry> = (0..=300).map(version).collect();
    let replace = |pair: &[CaptureEntry]| Record::Replace {
        old: identity_of(&pair[0]),
        cause: Cause::Evict,
        new: pair[1].clone(),
    };
    let replaces: Vec<Record> = versions.windows(2).map(replace).collect();
    for from_checkpoint in [false, true] {
        let first = Record::Insert(versions[0].clone());
        let records: Vec<Record> = (!from_checkpoint)
            .then_some(first)
            .into_iter()
            .chain(replaces.clone())
            .collect();
        let base = &versions[..usize::from(from_checkpoint)];
        let mut medium = Medium::default();
        let head = medium.write(0, packed(0, &records));
        let load = medium.replay(base, 0, &[suffix(0, head, head)]);
        assert_eq!(load.entries, versions[300..]);
        assert_eq!(load.report.excluded, ids(&versions[..300]));
        assert_eq!(
            (
                load.report.superseded.len(),
                load.report.withheld.len(),
                load.report.dropped.len()
            ),
            (0, 0, 0)
        );
        assert!(load.installable());
    }
    let mut again = wide(61, 4000, 1);
    (again.key, again.version) = ([7; 32], 301);
    let records: Vec<Record> = [Record::Insert(versions[0].clone())]
        .into_iter()
        .chain(replaces)
        .chain([Record::Insert(again.clone())])
        .collect();
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &records));
    let load = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![again]);
    assert_eq!(load.report.superseded, ids(&versions[300..]));
}

/// Two keys of one fingerprint are two keys: neither supersedes the other, and a removal that names one identity
/// under the other's key is recorded in `excluded` and drops neither entry.
#[test]
fn keys_of_one_fingerprint_are_settled_by_full_key() {
    let (mut a, mut b) = (wide(0, 0, 1), wide(1, 8, 1));
    let word = |key: &mut [u8; 32], at: usize, value: u64| {
        key[8 * at..8 * at + 8].copy_from_slice(&value.to_le_bytes())
    };
    (a.key, b.key) = ([0; 32], [0; 32]);
    word(&mut a.key, 0, 0x0123_4567_89ab_cdef);
    word(
        &mut b.key,
        0,
        0x0123_4567_89ab_cdef ^ 0x5555u64.rotate_left(16),
    );
    word(&mut b.key, 1, 0x5555);
    assert_eq!(
        super::load_guard::fingerprint(&a.key),
        super::load_guard::fingerprint(&b.key)
    );
    let mut crossed = a.clone();
    crossed.key = b.key;
    let records = [
        Record::Insert(a.clone()),
        Record::Insert(b.clone()),
        remove(&crossed, Cause::Evict),
    ];
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &records));
    let load = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![a.clone(), b.clone()]);
    assert_eq!(load.report.excluded, ids(&[crossed]));
    assert_eq!(
        (load.report.superseded.len(), load.report.withheld.len()),
        (0, 0)
    );
    let load = Medium::default().replay(&[b.clone(), a.clone()], 0, &[]);
    assert_eq!(load.entries, vec![b, a]);
}

/// Forty entries of one level that claim one unit are all withheld, and an entry of a later level on that unit
/// supersedes each of them and loads.
#[test]
fn many_entries_claiming_one_unit_are_withheld_together_or_superseded_by_a_later_level() {
    let claim = |slot: usize| {
        let mut entry = owner(slot, &[(100, 1)]);
        entry.key[9] = slot as u8;
        entry
    };
    let base: Vec<CaptureEntry> = (0..40).map(claim).collect();
    let load = Medium::default().replay(&base, 0, &[]);
    assert_eq!(load.entries, vec![]);
    assert_eq!(load.report.withheld, ids(&base));
    let later = claim(41);
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &[Record::Insert(later.clone())]));
    let load = medium.replay(&base, 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![later]);
    assert_eq!(
        (load.report.superseded, load.report.withheld.len()),
        (ids(&base), 0)
    );
}

/// An entry a later key or owner superseded still bars its units and slot: an earlier level's entry on them is
/// superseded too, since that level allocated them only after excluding the earlier owner, and the superseded entry
/// is never flipped to withheld by a same-level neighbour.
#[test]
fn a_superseded_entry_bars_its_units_and_slot_from_earlier_levels() {
    let x = owner(0, &[(2, 1)]);
    let mut y = owner(1, &[(2, 1), (3, 1)]);
    y.key[9] = 1;
    let mut later_y = owner(1, &[(5, 1)]);
    later_y.key = y.key;
    later_y.allocation += 1;
    let mut medium = Medium::default();
    let units = packed(
        0,
        &[Record::Insert(y.clone()), Record::Insert(later_y.clone())],
    );
    let head = medium.write(0, units);
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![later_y]);
    let mut superseded = load.report.superseded.clone();
    superseded.sort_by_key(|id| id.key);
    assert_eq!(superseded, ids(&[x, y]));
    assert!(load.report.withheld.is_empty());
    // The checkpoint entry shares only the slot of a key-superseded later-level entry whose successor moved to
    // another slot, and that slot bar alone supersedes it.
    let slot_only = owner(5, &[(20, 1)]);
    let mut moved = owner(5, &[(30, 1)]);
    moved.key[9] = 4;
    let mut successor = owner(6, &[(31, 1)]);
    successor.key = moved.key;
    successor.allocation += 1;
    let mut medium = Medium::default();
    let head = medium.write(
        0,
        packed(
            0,
            &[
                Record::Insert(moved.clone()),
                Record::Insert(successor.clone()),
            ],
        ),
    );
    let load = medium.replay(
        std::slice::from_ref(&slot_only),
        0,
        &[suffix(0, head, head)],
    );
    assert_eq!(load.entries, vec![successor.clone()]);
    let mut superseded = load.report.superseded.clone();
    superseded.sort_by_key(|id| id.key);
    assert_eq!(superseded, ids(&[slot_only, moved.clone()]));
    let mut neighbour = owner(7, &[(30, 1)]);
    neighbour.key[9] = 5;
    let mut medium = Medium::default();
    let head = medium.write(
        0,
        packed(
            0,
            &[
                Record::Insert(neighbour.clone()),
                Record::Insert(moved.clone()),
                Record::Insert(successor.clone()),
            ],
        ),
    );
    let load = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert_eq!(load.entries, vec![successor]);
    assert_eq!(load.report.withheld, ids(&[neighbour]));
    assert_eq!(load.report.superseded, ids(&[moved]));
}

/// A record whose body fails to decode resets the assembler at that record alone: a REPLACE opened later in the
/// same block, and completed in the next, still excludes its old identity, and its new one is dropped behind the hole.
#[test]
fn a_malformed_record_does_not_discard_a_record_opened_after_it_in_the_same_block() {
    let (a, old) = (wide(0, 0, 1), wide(1, 8, 1));
    let replace = Record::Replace {
        old: identity_of(&old),
        cause: Cause::Evict,
        new: wide(2, 16, 700),
    };
    let mut packer = Packer::default();
    // A REMOVE body under the INSERT kind byte is malformed.
    let (kind, _) = Record::Insert(a).body().unwrap();
    let (_, removal) = remove(&old, Cause::Evict).body().unwrap();
    push(&mut packer, 0, (kind, &removal));
    let (kind, body) = replace.body().unwrap();
    push(&mut packer, 1, (kind, &body));
    packer.seal();
    let mut medium = Medium::default();
    let mut lsn = 0;
    while let Some(payload) = packer.sealed.pop_front() {
        medium
            .units
            .insert(lsn, seal(Crc32c::detect(), block(lsn), &payload));
        lsn += 1;
    }
    assert!(lsn >= 2);
    let load = medium.replay(std::slice::from_ref(&old), 0, &[suffix(0, lsn, lsn)]);
    assert_eq!(load.entries, vec![]);
    assert_eq!(load.report.excluded, ids(&[old]));
    assert_eq!(load.report.dropped, ids(&[wide(2, 16, 700)]));
    assert_eq!(load.report.damage.len(), 1);
}

/// A body of a REPLACE whose part chain declares more bytes than the widest body is refused at the part that passes
/// the bound, before the rest is buffered, and an INSERT with overlapping or empty extents decodes as no record.
#[test]
fn an_oversized_or_misshapen_record_is_a_content_hole() {
    let mut assembler = Assembler::default();
    let zeros = [0; 4000];
    let part = |index: u16, len: usize| {
        let head = Head {
            kind: 3,
            seq: 0,
            index,
            count: u16::MAX,
        };
        (head, &zeros[..len])
    };
    assert_eq!(assembler.feed(part(0, 4000)), Ok(None));
    let mut fed = 4000;
    let refused = (1..).find_map(|index| {
        fed += 4000;
        assembler
            .feed(part(index, 4000))
            .err()
            .map(|hole| (hole, fed))
    });
    let (refusal, fed) = refused.unwrap();
    assert_eq!(refusal, BlockHole::Content);
    assert!(
        fed <= 57 + 72 + 8 * 2115 + 4000,
        "refused once the body passed the widest"
    );
    let mut overlapping = wide(0, 0, 2);
    overlapping.extents[1] = overlapping.extents[0];
    let mut empty = wide(1, 8, 1);
    empty.extents[0] = ExtentLocator::new(8, 0).unwrap().bits();
    for entry in [overlapping, empty] {
        assert_eq!(
            Record::Insert(entry).body(),
            None,
            "a misshapen entry has no body"
        );
    }
    let valid = wide(2, 16, 2);
    let (kind, mut body) = Record::Insert(valid.clone()).body().unwrap();
    let second = body[80..88].to_vec();
    body[72..80].copy_from_slice(&second);
    let mut medium = Medium::default();
    let mut packer = Packer::default();
    push(&mut packer, 0, (kind, &body));
    packer.seal();
    medium.units.insert(
        0,
        seal(
            Crc32c::detect(),
            block(0),
            &packer.sealed.pop_front().unwrap(),
        ),
    );
    let load = medium.replay(&[], 0, &[suffix(0, 1, 1)]);
    assert_eq!(load.entries, vec![]);
    assert_eq!(
        load.report.damage.len(),
        1,
        "a decoded entry with overlapping extents is a hole"
    );
    // A crc-valid INSERT of a slot past the pool's is a content hole that applies nothing, so it supersedes no valid
    // entry.
    let x = owner(0, &[(2, 1)]);
    let mut past_slot = owner(64, &[(2, 1)]);
    past_slot.key[9] = 1;
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(past_slot)]));
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, 1, 1)]);
    assert_eq!(load.entries, vec![x.clone()]);
    assert!(load.report.excluded.is_empty() && load.report.superseded.is_empty());
    assert_eq!(load.report.damage, hole(0));
    // A REPLACE whose body fails its decode, its new entry's two extents made one, is no whole record: it is a content
    // hole that applies neither half, so it excludes nothing and the old entry stays.
    let replace = Record::Replace {
        old: identity_of(&x),
        cause: Cause::Evict,
        new: wide(2, 16, 2),
    };
    let (kind, mut body) = replace.body().unwrap();
    // The REMOVE half is the body's first 57 bytes, and the new entry's extents follow its 72 fixed bytes.
    let extents = 57 + 72;
    let second = body[extents + 8..extents + 16].to_vec();
    body[extents..extents + 8].copy_from_slice(&second);
    assert_eq!(Record::decode(kind, &body), None, "premise: no decode");
    let mut packer = Packer::default();
    push(&mut packer, 0, (kind, &body));
    packer.seal();
    let unit = seal(
        Crc32c::detect(),
        block(0),
        &packer.sealed.pop_front().unwrap(),
    );
    // The block passes its own checks and yields the body whole, so the record's decode is what fails.
    let parts = decode(Crc32c::detect(), block(0), SESSION, &unit[..], Vec::new()).unwrap();
    let mut assembler = Assembler::default();
    assert_eq!((assembler.admit(&parts), parts.len()), (Ok(()), 1));
    let whole = assembler.feed(parts[0]).unwrap();
    assert_eq!(whole.as_deref(), Some(&body[..]), "premise: a whole body");
    let mut medium = Medium::default();
    medium.units.insert(0, unit);
    let load = medium.replay(std::slice::from_ref(&x), 0, &[suffix(0, 1, 1)]);
    assert_eq!(load.entries, vec![x]);
    assert!(
        load.report.excluded.is_empty(),
        "a REPLACE whose body fails its decode excludes nothing"
    );
    assert_eq!(load.report.damage, hole(0));
    // A base entry whose own extents overlap is withheld, so it claims no unit another entry owns.
    let overlapping = owner(2, &[(10, 3), (11, 1)]);
    let mut neighbour = owner(3, &[(12, 1)]);
    neighbour.key[9] = 3;
    let load = Medium::default().replay(&[neighbour.clone(), overlapping.clone()], 0, &[]);
    assert_eq!(load.entries, vec![neighbour.clone()]);
    assert_eq!(load.report.withheld, ids(&[overlapping]));
    let mut tail_past_record = owner(4, &[(40, 1)]);
    tail_past_record.key[9] = 4;
    tail_past_record.tail = 1;
    let mut second_past_payload = owner(5, &[(50, 1), ((1 << 30) - 1, 2)]);
    second_past_payload.key[9] = 5;
    let mut base_past_slot = owner(64, &[(60, 1)]);
    base_past_slot.key[9] = 6;
    let mut foreign_session = owner(6, &[(70, 1)]);
    foreign_session.key[9] = 7;
    foreign_session.session = (4 << 32) | 2;
    let mut future_epoch = owner(7, &[(80, 1)]);
    future_epoch.key[9] = 8;
    future_epoch.session = SESSION + 2;
    for misfit in [
        tail_past_record,
        second_past_payload,
        base_past_slot,
        foreign_session,
        future_epoch,
    ] {
        let load = Medium::default().replay(&[neighbour.clone(), misfit.clone()], 0, &[]);
        assert_eq!(load.entries, vec![neighbour.clone()], "{misfit:?}");
        assert_eq!(load.report.withheld, ids(std::slice::from_ref(&misfit)));
        let mut successor = misfit.clone();
        successor.key = neighbour.key;
        let mut medium = Medium::default();
        medium.write(0, packed(0, &[Record::Insert(successor)]));
        let load = medium.replay(std::slice::from_ref(&neighbour), 0, &[suffix(0, 1, 1)]);
        assert_eq!(load.entries, vec![neighbour.clone()], "{misfit:?}");
        assert_eq!(load.report.damage.len(), 1);
    }
    for invalid in [
        LoadLimits {
            record_chunk_len: 0,
            ..limits()
        },
        LoadLimits {
            reserve_units: 1 << 31,
            ..limits()
        },
    ] {
        let layout = Layout {
            units: 1 << 10,
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let refused = replay(
            (Crc32c::detect(), shard(), SESSION),
            (&layout, &invalid),
            vec![neighbour.clone()],
            0,
            &[],
            |_, _| true,
        );
        assert_eq!(refused, Err(super::load_guard::LoadRefusal::Limits));
    }
}

/// Over checkpoints of pairwise disjoint entries and one to three suffix levels of random INSERTs, REMOVEs and
/// REPLACEs that reuse checkpoint keys, slots and units, the suffix-only replay plus each checkpoint entry's patch fate
/// equals the batch replay over checkpoint and suffix: the same live entries in the same order, the same report for the
/// suffix's own entries, and the checkpoint entries it names excluded or superseded. A patch blind to shared units
/// keeps an entry the batch replay supersedes.
#[test]
fn the_patch_fate_of_a_base_entry_equals_its_batch_resolve_fate() {
    let mut rng = crate::storage::seeded::SplitMix64::new(0x1445B);
    let (mut fates, mut span_blind) = ([0; 3], false);
    for _ in 0..1000 {
        let count = 1 + rng.below(40) as usize;
        let base: Vec<CaptureEntry> = (0..count)
            .map(|at| wide(at, 4 * at as u64, 1 + rng.below(3) as usize))
            .collect();
        let (mut medium, mut chain, mut serial) = (Medium::default(), Vec::new(), 0);
        for _ in 0..1 + rng.below(3) {
            let records: Vec<Record> = (0..rng.below(8))
                .map(|_| {
                    serial += 1;
                    let of = &base[rng.below(count as u64) as usize];
                    let mut made = wide(count + serial, 4 * (count + serial) as u64, 1);
                    match rng.below(5) {
                        0 => made.allocation = of.allocation + 1,
                        1 => made.extents = vec![of.extents[of.extents.len() - 1]],
                        2 => made.key = of.key,
                        _ => {}
                    }
                    match rng.below(4) {
                        0 => remove(of, Cause::Evict),
                        1 => Record::Replace {
                            old: identity_of(of),
                            cause: Cause::Invalidate,
                            new: made,
                        },
                        _ => Record::Insert(made),
                    }
                })
                .collect();
            let start = medium.units.keys().max().map_or(0, |max| max + 1);
            let head = medium.write(start, packed(start, &records));
            chain.push(suffix(start, head, head));
        }
        let batch = medium.replay(&base, 0, &chain);
        let (live, report, patch) = medium.patch(0, &chain);
        let fate: Vec<Fate> = base.iter().map(|entry| patch.fate_of(entry)).collect();
        let kept = (base.iter().zip(&fate))
            .filter(|(_, fate)| **fate == Fate::Kept)
            .map(|(entry, _)| entry.clone());
        assert_eq!(kept.chain(live).collect::<Vec<_>>(), batch.entries);
        let named = |of: Fate| -> Vec<Identity> {
            (base.iter().zip(&fate))
                .filter(|(_, fate)| **fate == of)
                .map(|(entry, _)| identity_of(entry))
                .collect()
        };
        let mut own = batch.report.clone();
        own.superseded.retain(|id| !ids(&base).contains(id));
        assert_eq!(report, own);
        let superseded = batch
            .report
            .superseded
            .iter()
            .filter(|id| ids(&base).contains(id));
        assert_eq!(
            superseded.copied().collect::<Vec<_>>(),
            named(Fate::Superseded)
        );
        let excluded = named(Fate::Excluded);
        assert!(excluded.iter().all(|id| batch.report.excluded.contains(id)));
        for (at, of) in [Fate::Kept, Fate::Excluded, Fate::Superseded]
            .into_iter()
            .enumerate()
        {
            fates[at] += usize::from(fate.contains(&of));
        }
        span_blind |= planted(Plant::SpanBlind, || {
            base.iter()
                .zip(&fate)
                .any(|(entry, fate)| patch.fate_of(entry) != *fate)
        });
    }
    assert!(
        fates.iter().all(|&count| count > 0),
        "every fate is reached: {fates:?}"
    );
    assert!(
        span_blind,
        "control: a patch blind to shared units keeps an entry the batch replay supersedes"
    );
}

/// A later level that reinserts every key of an earlier level onto the same units supersedes every earlier entry, over
/// `2^14` such pairs.
#[test]
fn a_level_that_reuses_every_unit_of_an_earlier_level_supersedes_each_entry() {
    let count = 1 << 14;
    let earlier: Vec<CaptureEntry> = (0..count).map(|at| wide(at, 4 * at as u64, 1)).collect();
    let later: Vec<CaptureEntry> = (0..count)
        .map(|at| {
            let mut entry = wide(at, 4 * at as u64, 1);
            entry.allocation += 1;
            entry.key[20] = 1;
            entry
        })
        .collect();
    let first: Vec<Record> = earlier.iter().cloned().map(Record::Insert).collect();
    let second: Vec<Record> = later.iter().cloned().map(Record::Insert).collect();
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &first));
    let end = medium.write(head, packed(head, &second));
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let wide_limits = LoadLimits {
        slot_count: 2 * count,
        ..limits()
    };
    let load = replay(
        (Crc32c::detect(), shard(), SESSION),
        (&layout, &wide_limits),
        Vec::new(),
        0,
        &[suffix(0, head, head), suffix(head, end, end)],
        |lsn, unit| {
            *unit = medium.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
            true
        },
    )
    .unwrap();
    assert_eq!(load.entries, later);
    assert_eq!(load.report.superseded, ids(&earlier));
}

/// A barred span that starts below an earlier entry's extent still bars it: a later level's withheld pair, one spanning
/// units 20..30 and one on unit 29, supersedes a checkpoint entry on unit 25 and one on unit 163 that a span of
/// `DIRECT_UNITS` units from 100 covers at its last unit, and keeps the entry on unit 30 beside them. The suffix-only
/// patch gives each checkpoint entry the same fate.
#[test]
fn a_bar_starting_before_an_earlier_extent_supersedes_it_and_its_neighbour_stays() {
    let wide_span = crate::storage::geometry::DIRECT_UNITS;
    let inside = owner(0, &[(25, 1)]);
    let neighbour = owner(1, &[(30, 1)]);
    let last_unit = owner(2, &[(163, 1)]);
    let spanning = owner(3, &[(20, 10)]);
    let sharing = owner(4, &[(29, 1)]);
    let far = owner(5, &[(100, wide_span)]);
    let mut far_pair = owner(6, &[(120, 1)]);
    far_pair.key[9] = 1;
    let mut medium = Medium::default();
    let records = [
        spanning.clone(),
        sharing.clone(),
        far.clone(),
        far_pair.clone(),
    ]
    .map(Record::Insert);
    let end = medium.write(0, packed(0, &records));
    let chain = [suffix(0, end, end)];
    let base = [inside.clone(), neighbour.clone(), last_unit.clone()];
    let load = medium.replay(&base, 0, &chain);
    assert_eq!(load.entries, vec![neighbour.clone()]);
    assert_eq!(
        load.report.superseded,
        ids(&[inside.clone(), last_unit.clone()])
    );
    let mut withheld = load.report.withheld.clone();
    withheld.sort_by_key(|id| id.key);
    let mut expected = ids(&[spanning, sharing, far, far_pair]);
    expected.sort_by_key(|id| id.key);
    assert_eq!(withheld, expected);
    let (_, _, patch) = medium.patch(0, &chain);
    let fates = base.map(|entry| patch.fate_of(&entry));
    assert_eq!(fates, [Fate::Superseded, Fate::Kept, Fate::Superseded]);
}

/// A checkpoint entry meets a live suffix entry on part of a multi-unit extent, or only in the second 64-unit block of
/// an extent that crosses a block edge, and is superseded; one that ends where the suffix entry starts is kept.
#[test]
fn the_patch_supersedes_a_partial_or_second_block_overlap_and_keeps_an_adjacent_extent() {
    let patch_of = |live: &[CaptureEntry]| {
        let mut medium = Medium::default();
        let records: Vec<Record> = live.iter().cloned().map(Record::Insert).collect();
        let end = medium.write(0, packed(0, &records));
        let (entries, _, patch) = medium.patch(0, &[suffix(0, end, end)]);
        assert_eq!(entries, live.to_vec());
        patch
    };
    // Two abutting suffix spans merge into one, units 80 to 84, so an entry on unit 83 meets the merged span's end.
    let merged = patch_of(&[owner(12, &[(80, 2)]), owner(13, &[(82, 2)])]);
    assert_eq!(merged.fate_of(&owner(24, &[(83, 1)])), Fate::Superseded);
    assert_eq!(merged.fate_of(&owner(25, &[(84, 1)])), Fate::Kept);
    let partial_patch = patch_of(&[owner(10, &[(42, 1)])]);
    assert_eq!(
        partial_patch.fate_of(&owner(20, &[(40, 4)])),
        Fate::Superseded
    );
    assert_eq!(partial_patch.fate_of(&owner(22, &[(38, 4)])), Fate::Kept);
    // The patch's only span lies in the 64-unit block from unit 64, so only the probe of the extent's second block
    // reaches the span search.
    let second_patch = patch_of(&[owner(11, &[(66, 1)])]);
    assert_eq!(
        second_patch.fate_of(&owner(21, &[(60, 10)])),
        Fate::Superseded
    );
    assert_eq!(second_patch.fate_of(&owner(23, &[(60, 4)])), Fate::Kept);
}

/// A patch of more spans than a few sampled runs hold supersedes an entry on the last unit of any span, the spans at
/// each run's edges included, and keeps an entry in the gap after it, before the first span and past the last. The
/// suffix entries reuse the limits' 64 slots, and the entries of one slot share a key: the replay supersedes all but
/// the last of each slot, and the patch holds the span of every entry.
#[test]
fn a_patch_of_many_spans_supersedes_on_each_span_and_keeps_each_gap() {
    let start = |at: u64| 1000 + 8 * at;
    let live: Vec<CaptureEntry> = (0..300)
        .map(|at| owner((at % 64) as usize, &[(start(at), 2)]))
        .collect();
    let mut medium = Medium::default();
    let records: Vec<Record> = live.iter().cloned().map(Record::Insert).collect();
    let end = medium.write(0, packed(0, &records));
    let (_, report, patch) = medium.patch(0, &[suffix(0, end, end)]);
    assert!(report.installable() && report.excluded.is_empty());
    for at in 0..300 {
        let on = owner(1000 + at as usize, &[(start(at) + 1, 1)]);
        let after = owner(2000 + at as usize, &[(start(at) + 2, 6)]);
        assert_eq!(patch.fate_of(&on), Fate::Superseded, "span {at}");
        assert_eq!(patch.fate_of(&after), Fate::Kept, "the gap after span {at}");
    }
    assert_eq!(patch.fate_of(&owner(3000, &[(990, 10)])), Fate::Kept);
    assert_eq!(patch.fate_of(&owner(3001, &[(start(300), 4)])), Fate::Kept);
}

/// A patch of more keys and excluded identities than a few buckets hold excludes an entry of an excluded identity,
/// keeps an entry that shares only an excluded identity's key, supersedes an entry with a suffix entry's key, and
/// keeps an entry of any other key. The same records in the reverse order replay to an equal patch.
#[test]
fn a_patch_of_many_keys_finds_each_key_and_each_excluded_identity() {
    let keyed = |slot: usize, unit: u64, tag: u8, at: u16| {
        let mut entry = owner(slot, &[(unit, 1)]);
        entry.key[16] = tag;
        entry.key[24..26].copy_from_slice(&at.to_le_bytes());
        entry
    };
    // Suffix entries on slots 0 to 31 and units from 1000; removed identities that no suffix entry names.
    let live: Vec<CaptureEntry> = (0..300)
        .map(|at| keyed(usize::from(at % 32), 1000 + 8 * u64::from(at), 1, at))
        .collect();
    let gone: Vec<CaptureEntry> = (0..200)
        .map(|at| keyed(40, 20_000 + 8 * u64::from(at), 2, at))
        .collect();
    let inserts = live.iter().cloned().map(Record::Insert);
    let removes = gone.iter().map(|entry| remove(entry, Cause::Evict));
    let records: Vec<Record> = inserts.chain(removes).collect();
    let patch_of = |records: &[Record]| {
        let mut medium = Medium::default();
        let end = medium.write(0, packed(0, records));
        let (_, report, patch) = medium.patch(0, &[suffix(0, end, end)]);
        assert!(report.installable());
        patch
    };
    let patch = patch_of(&records);
    for (at, entry) in live.iter().enumerate() {
        // On a slot and a unit no suffix entry holds, so only the key decides.
        let free = owner(50, &[(40_000 + 8 * at as u64, 1)]);
        let mut shares = free.clone();
        shares.key = entry.key;
        let mut other = shares.clone();
        other.key[16] = 3;
        assert_eq!(patch.fate_of(&shares), Fate::Superseded, "key {at}");
        assert_eq!(patch.fate_of(&other), Fate::Kept, "beside key {at}");
    }
    for (at, entry) in gone.iter().enumerate() {
        let mut later = entry.clone();
        later.version += 1;
        assert_eq!(patch.fate_of(entry), Fate::Excluded, "identity {at}");
        assert_eq!(patch.fate_of(&later), Fate::Kept, "beside identity {at}");
    }
    let reversed: Vec<Record> = records.into_iter().rev().collect();
    assert_eq!(patch_of(&reversed), patch);
}

thread_local! {
    static COMPARED: Cell<usize> = const { Cell::new(0) };
}

#[derive(Debug, Clone, Copy, Default)]
struct Probe(Key);

impl PartialEq for Probe {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Probe {}

impl PartialOrd for Probe {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Probe {
    fn cmp(&self, other: &Self) -> Ordering {
        COMPARED.set(COMPARED.get() + 1);
        self.0.cmp(&other.0)
    }
}

/// The keys share a zero wordwise xor, so the test exercises lookups within one collision bucket.
#[test]
fn keys_of_one_wordwise_xor_are_searched_in_a_logarithmic_count_of_comparisons() {
    const HELD: u64 = 1 << 12;
    // Two equal words and two zero words xor to zero.
    let key = |at: u64| {
        let mut key = [0; 32];
        key[..8].copy_from_slice(&at.to_le_bytes());
        key[8..16].copy_from_slice(&at.to_le_bytes());
        Probe(key)
    };
    let held = Bucketed::new(HELD as usize, (0..HELD).map(|at| key(2 * at)), |probe| {
        &probe.0
    });
    let most = 2 * (HELD.ilog2() as usize + 1);
    for at in 0..2 * HELD {
        let probe = key(at);
        COMPARED.set(0);
        assert_eq!(held.holds(&probe, &probe.0), at % 2 == 0, "key {at}");
        let compared = COMPARED.get();
        assert!(compared <= most, "key {at} took {compared} comparisons");
    }
}

/// Entries passed with one seek get the fates they get alone, whether their slots ascend, repeat or fall back below
/// an earlier one: an entry on a suffix entry's slot is superseded, and any other is kept.
#[test]
fn a_seek_over_entries_in_any_slot_order_gives_each_its_own_fate() {
    let held = [3, 7, 20, 41];
    let live: Vec<CaptureEntry> = (held.iter().zip(0..))
        .map(|(&slot, at)| owner(slot, &[(5000 + 8 * at, 1)]))
        .collect();
    let mut medium = Medium::default();
    let gone = owner(30, &[(6000, 1)]);
    let mut records: Vec<Record> = live.iter().cloned().map(Record::Insert).collect();
    records.push(remove(&gone, Cause::Evict));
    let end = medium.write(0, packed(0, &records));
    let (_, _, patch) = medium.patch(0, &[suffix(0, end, end)]);
    let mut seek = Seek::default();
    let twice = [(); 2].map(|()| patch.fate(&mut seek, &identity_of(&gone), &gone.extents));
    assert_eq!(twice, [Fate::Excluded; 2], "a removed entry asked twice");
    for (at, slot) in [1, 3, 5, 7, 7, 60, 41, 20, 2, 3, 63, 41]
        .into_iter()
        .enumerate()
    {
        // A key and a unit no suffix entry holds, so only the slot decides.
        let mut entry = owner(slot, &[(100 + 8 * at as u64, 1)]);
        entry.key[16] = 1 + at as u8;
        let expected = match held.contains(&slot) {
            true => Fate::Superseded,
            false => Fate::Kept,
        };
        let fate = patch.fate(&mut seek, &identity_of(&entry), &entry.extents);
        assert_eq!(
            (fate, patch.fate_of(&entry)),
            (expected, expected),
            "slot {slot} at {at}"
        );
    }
}

fn over_slots(slots: Vec<u64>) -> Patch {
    let keys = Bucketed::new(0, std::iter::empty(), |key| key);
    Patch::new((Exclusions::default(), keys), slots, Vec::new())
}

fn on_slot(patch: &Patch, seek: &mut Seek, slot: u64) -> bool {
    let identity = identity_of(&owner(slot as usize, &[(0, 1)]));
    patch.fate(seek, &identity, &[]) == Fate::Superseded
}

#[test]
fn a_seek_answers_every_order_of_slots_over_lists_of_every_length_as_a_search_of_the_whole_list() {
    let mut drawn = SplitMix64::new(0x5107);
    for (len, apart) in (0..=66).flat_map(|len| [1, 2, 7].map(|apart| (len, apart))) {
        let twice =
            |at: u64| std::iter::repeat_n(3 + apart * at, 1 + usize::from(at.is_multiple_of(5)));
        let slots: Vec<u64> = (0..len).flat_map(twice).collect();
        let patch = over_slots(slots.clone());
        let end = 3 + apart * len + 3;
        let mut orders = [
            (0..end).collect(),
            (0..end).rev().collect(),
            (0..end).flat_map(|slot| [slot, slot]).collect(),
            Vec::from_iter((0..4 * end).map(|_| drawn.below(end))),
        ];
        for order in &mut orders {
            let mut seek = Seek::default();
            for (at, &slot) in order.iter().enumerate() {
                let found = on_slot(&patch, &mut seek, slot);
                assert_eq!(
                    found,
                    slots.contains(&slot),
                    "slot {slot} at {at} of {order:?} over {slots:?}"
                );
            }
        }
    }
}

#[test]
fn the_loads_of_a_slot_search_follow_the_slots_asked_and_not_the_slots_that_a_run_passes_over() {
    const TABLE: u64 = 12_000_000;
    const WINDOW: u64 = 64 * 41;
    for held in [65_536, 262_144, 3_000_000] {
        let apart = TABLE / held;
        let patch = over_slots((0..held).map(|at| apart * at).collect());
        let search = 2 * u64::from(held.ilog2() + 1) + 2;
        let loads = |order: &mut dyn Iterator<Item = u64>| {
            let mut seek = Seek::default();
            LOADS.set(0);
            for slot in order {
                let named = slot % apart == 0 && slot / apart < held;
                assert_eq!(on_slot(&patch, &mut seek, slot), named, "slot {slot}");
            }
            LOADS.get()
        };
        for first in (0..TABLE - WINDOW).step_by(400_000) {
            let near = loads(&mut (first..first + WINDOW));
            let most = search + 4 * WINDOW;
            assert!(
                near <= most,
                "{held} held: {near} loads from slot {first}, at most {most}"
            );
        }
        let spread = loads(&mut (0..WINDOW).map(|at| at * (TABLE / WINDOW)));
        let mut drawn = SplitMix64::new(0x51DE);
        let far = loads(&mut (0..WINDOW).map(|_| drawn.below(TABLE)));
        let most = search * WINDOW;
        assert!(
            spread.max(far) <= most,
            "{held} held: {spread} loads for {WINDOW} slots spread over the table and {far} for as many drawn, \
             at most {most}"
        );
    }
}

/// An extent far longer than any valid one, which the load guard refuses as out of bounds, gets its exact fate: it
/// meets the suffix's span and is superseded, or lies past it and is kept.
#[test]
fn a_patch_gives_an_overlong_extent_its_exact_fate() {
    let live = owner(10, &[(5000, 1)]);
    let mut medium = Medium::default();
    let end = medium.write(0, packed(0, &[Record::Insert(live)]));
    let (_, _, patch) = medium.patch(0, &[suffix(0, end, end)]);
    let meeting = owner(20, &[(0, 1 << 20)]);
    let past = owner(21, &[(6000, 1 << 20)]);
    assert_eq!(patch.fate_of(&meeting), Fate::Superseded);
    assert_eq!(patch.fate_of(&past), Fate::Kept);
}

/// The patch of a replay that found nothing keeps every entry.
#[test]
fn an_empty_patch_keeps_every_entry() {
    let patch = Patch::empty();
    assert!(patch.is_empty());
    assert_eq!(patch.fate_of(&owner(0, &[(3, 2)])), Fate::Kept);
}

fn hole(lsn: u64) -> Vec<Hole> {
    vec![Hole {
        lsn,
        cause: BlockHole::Content,
    }]
}

#[test]
fn a_hole_of_an_insert_past_only_the_limits_is_counted_limited_and_every_other_damage_is_not() {
    let past = || Record::Insert(wide(limits().slot_count, 0, 1));
    let foreign = || {
        let mut foreign = wide(1, 8, 1);
        foreign.session += 1 << 32;
        Record::Insert(foreign)
    };
    let both = || {
        let mut both = wide(limits().slot_count, 0, 1);
        both.session += 1 << 32;
        Record::Insert(both)
    };
    let paired = |deadline_ns, lifetime_ms| {
        let mut paired = wide(limits().slot_count, 0, 1);
        (paired.deadline_ns, paired.lifetime_ms) = (deadline_ns, lifetime_ms);
        Record::Insert(paired)
    };
    let unissued = || {
        let mut unissued = wide(limits().slot_count, 0, 1);
        unissued.allocation &= !0xFFFF_FFFF;
        Record::Insert(unissued)
    };
    let cases = [
        (vec![past()], 1),
        (vec![unissued()], 0),
        (vec![foreign()], 0),
        (vec![past(), foreign()], 1),
        (vec![foreign(), past()], 0),
        (vec![both()], 0),
        (vec![paired(5_000_000_000, 0)], 0),
        (vec![paired(1_000_000, 1)], 0),
        (vec![paired(5_000_000_000, 1_000)], 1),
        (vec![paired(0, 0)], 1),
    ];
    for (at, (records, limited)) in cases.into_iter().enumerate() {
        let mut medium = Medium::default();
        let head = medium.write(3, packed_as(block(3), &records));
        let load = medium.replay(&[], 0, &[suffix(3, head, head)]);
        assert_eq!(load.report.damage, hole(3), "case {at}");
        assert_eq!(load.report.limited.len(), limited, "case {at}");
        let cause = [LoadCause::Saved, LoadCause::Limit][limited];
        assert_eq!(load.report.damage_cause(), Some(cause), "case {at}");
    }
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &[Record::Insert(wide(2, 16, 1))]));
    medium.damage(0);
    let load = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert_eq!(load.report.damage.len(), 1);
    assert_eq!(load.report.limited.len(), 0, "a failed crc is no limit");
    assert_eq!(load.report.damage_cause(), Some(LoadCause::Saved));
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(wide(2, 16, 1))]));
    let head = medium.write(1, packed_at(block(1), [(1, &past())]));
    medium.damage(0);
    let load = medium.replay(&[], 0, &[suffix(0, head, head)]);
    let first = vec![Hole {
        lsn: 0,
        cause: BlockHole::Chunk,
    }];
    assert_eq!(load.report.damage, first);
    assert_eq!(
        load.report.limited.len(),
        0,
        "the suffix's first hole keeps its class"
    );
}

#[test]
fn an_insert_or_a_new_entry_that_no_writer_makes_is_a_saved_hole_and_supersedes_no_entry() {
    // P holds slot 2 under a key of its own; each insert below takes slot 2 on another unit.
    let p = owner(2, &[(40, 1)]);
    let made = |incarnation: u64, pair: (u64, u32)| {
        let mut entry = wide(2, 16, 1);
        entry.allocation = 2 << 32 | incarnation;
        (entry.deadline_ns, entry.lifetime_ms) = pair;
        entry
    };
    assert_ne!(
        p.key,
        made(1, (0, 0)).key,
        "premise: P and the insert differ in their key"
    );
    let loaded = |record: Record| {
        let mut medium = Medium::default();
        let head = medium.write(0, packed(0, &[record]));
        medium.replay(std::slice::from_ref(&p), 0, &[suffix(0, head, head)])
    };
    let refused = [
        ("the incarnation 0 with the absent pair", made(0, (0, 0))),
        (
            "the incarnation 0 with a well-formed pair",
            made(0, (5_000_000_000, 1_000)),
        ),
        (
            "a lifetime of 0 under a deadline",
            made(1, (5_000_000_000, 0)),
        ),
        ("a deadline of 0 under a lifetime", made(1, (0, 1_000))),
        ("a deadline at its lifetime's span", made(1, (1_000_000, 1))),
    ];
    for (case, new) in refused {
        let load = loaded(Record::Insert(new.clone()));
        assert_eq!(
            load.entries,
            std::slice::from_ref(&p),
            "{case}: the insert takes no slot from P"
        );
        let holed = Report {
            damage: hole(0),
            ..Report::default()
        };
        assert_eq!(
            load.report, holed,
            "{case}: the insert leaves one content hole and no other trace"
        );
        assert_eq!(
            (load.report.damage_cause(), load.installable()),
            (Some(LoadCause::Saved), false),
            "{case}: the hole is saved damage"
        );
        let replace = Record::Replace {
            old: identity_of(&p),
            cause: Cause::Evict,
            new,
        };
        let load = loaded(replace);
        let holed = Report {
            excluded: ids(std::slice::from_ref(&p)),
            ..holed
        };
        assert_eq!(
            (load.entries, load.report),
            (vec![], holed),
            "{case}: a REPLACE excludes its old identity and installs no new entry"
        );
    }
    let admitted = [
        ("the absent pair", made(1, (0, 0))),
        ("a well-formed pair", made(1, (5_000_000_000, 1_000))),
        (
            "a deadline one nanosecond past its lifetime's span",
            made(1, (1_000_001, 1)),
        ),
    ];
    for (case, new) in admitted {
        let load = loaded(Record::Insert(new.clone()));
        assert_eq!(load.entries, [new], "{case}: the insert takes P's slot");
        assert_eq!(
            (load.report.damage_cause(), load.installable()),
            (None, true),
            "{case}"
        );
    }
    // A REMOVE names its identity under any incarnation.
    let mut named = identity_of(&p);
    named.allocation = 2 << 32;
    let removal = Record::Remove {
        identity: named,
        cause: Cause::Evict,
    };
    let load = loaded(removal.clone());
    let excluding = Report {
        excluded: vec![named],
        ..Report::default()
    };
    assert_eq!(
        (load.entries, &load.report),
        (vec![p.clone()], &excluding),
        "a REMOVE of the incarnation 0 leaves no hole, and P, of another incarnation, stays"
    );
    let mut target = p.clone();
    target.allocation = named.allocation;
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &[removal]));
    let (live, report, patch) = medium.patch(0, &[suffix(0, head, head)]);
    assert_eq!((live, report), (vec![], excluding));
    assert_eq!(
        (patch.fate_of(&target), patch.fate_of(&p)),
        (Fate::Excluded, Fate::Kept),
        "the suffix-only replay excludes the row of the incarnation 0 that the REMOVE names, and keeps P"
    );
}

/// FRONTIER at a REPLACE that decoded whole and whose new entry fails the reader's check, on the limits or on a
/// session the reader does not admit: the block is a content hole at that record, which is damage below the certified
/// end and at it, the report is not installable, the new entry is admitted nowhere, and the record still excludes its
/// old identity, so the batch replay drops the checkpoint's entry and the suffix-only replay gives it the excluded
/// fate, while its patch keeps a checkpoint entry that shares only the key, the slot or a unit of the rejected entry.
/// The limited mark counts the hole of the limits case alone. Under `Plant::NoExclusion` the limits case passes the
/// first three judgments and fails the exclusion's.
#[test]
fn a_replace_whose_new_entry_fails_the_limits_excludes_its_old_identity_and_its_hole_is_damage() {
    const UNEXCLUDED: &str = "the old identity of a whole REPLACE is not among the exclusions";
    let old = owner(0, &[(2, 1)]);
    let mut past_payload = owner(1, &[(8, 1), (1 << 30, 1)]);
    past_payload.key[9] = 2;
    let mut foreign = owner(1, &[(8, 1)]);
    foreign.key[9] = 3;
    foreign.session += 1 << 32;
    let mut unissued = owner(1, &[(8, 1)]);
    unissued.key[9] = 4;
    unissued.allocation &= !0xFFFF_FFFF;
    let mut unpaired = owner(1, &[(8, 1)]);
    unpaired.key[9] = 5;
    (unpaired.deadline_ns, unpaired.lifetime_ms) = (5_000_000_000, 0);
    // One block with the one REPLACE, certified or standing at the certified end, replayed over a checkpoint that
    // holds the old entry and alone for its patch.
    let replayed = |new: &CaptureEntry, certified: bool| {
        let replace = Record::Replace {
            old: identity_of(&old),
            cause: Cause::Evict,
            new: new.clone(),
        };
        let mut medium = Medium::default();
        let head = medium.write(0, packed(0, &[replace]));
        let history = [suffix(0, if certified { head } else { 0 }, head)];
        let load = medium.replay(std::slice::from_ref(&old), 0, &history);
        (load, medium.patch(0, &history))
    };
    let judged = |load: &SuffixLoad, new: &CaptureEntry| {
        let report = &load.report;
        let named = [&report.dropped, &report.superseded, &report.withheld];
        let admitted = |ids: &&Vec<Identity>| ids.contains(&identity_of(new));
        if report.damage != hole(0) {
            Err("the record leaves no content hole in the damage")
        } else if load.installable() {
            Err("the report is installable")
        } else if load.entries.contains(new) || named.iter().any(admitted) {
            Err("the new entry is admitted")
        } else if report.excluded != ids(std::slice::from_ref(&old)) {
            Err(UNEXCLUDED)
        } else {
            Ok(())
        }
    };
    let cases = [
        ("limits", &past_payload, 1, LoadCause::Limit),
        ("session", &foreign, 0, LoadCause::Saved),
        ("incarnation", &unissued, 0, LoadCause::Saved),
        ("pair", &unpaired, 0, LoadCause::Saved),
    ];
    for (case, new, limited, cause) in cases {
        // Valid checkpoint entries that share only the rejected entry's key, its slot or its unit inside the limits.
        let mut keyed = owner(5, &[(40, 1)]);
        keyed.key = new.key;
        let mut slotted = owner(new.slot(), &[(41, 1)]);
        slotted.key[9] = 9;
        let mut placed = owner(6, &[(8, 1)]);
        placed.key[9] = 10;
        for certified in [true, false] {
            let (load, (live, report, patch)) = replayed(new, certified);
            let arm = format!("the {case} case, certified {certified}");
            assert_eq!(judged(&load, new), Ok(()), "{arm}");
            assert_eq!(load.report.tails, vec![], "{arm}: the hole is no tail");
            assert_eq!(
                (&load.report.unread, &load.report.other, load.report.missed),
                (&vec![], &vec![], 0),
                "{arm}: no unread LSN, no LSN of the other encoding and no missed read"
            );
            assert_eq!(load.entries, vec![], "{arm}: the old entry leaves the cut");
            assert_eq!(
                (load.report.limited.len(), load.report.damage_cause()),
                (limited, Some(cause)),
                "{arm}: the limited mark counts the hole of the limits case alone"
            );
            assert_eq!((live, &report), (vec![], &load.report), "{arm}");
            assert_eq!(patch.fate_of(&old), Fate::Excluded, "{arm}");
            for (shares, probe) in [("key", &keyed), ("slot", &slotted), ("unit", &placed)] {
                let kept = patch.fate_of(probe);
                assert_eq!(
                    kept,
                    Fate::Kept,
                    "{arm}: the rejected entry claims no {shares}"
                );
            }
        }
    }
    let (unexcluded, _) = planted(Plant::NoExclusion, || replayed(&past_payload, true));
    assert_eq!(
        judged(&unexcluded, &past_payload),
        Err(UNEXCLUDED),
        "NoExclusion fails the exclusion judgment and no judgment before it"
    );
    assert_eq!(unexcluded.entries, vec![old]);
}

/// FRONTIER at a rejected REPLACE, one that decoded whole and whose new entry fails the reader's limits, beside other
/// records and holes. One that names a suffix entry excludes it, so that entry supersedes nothing and the checkpoint
/// entry whose unit it took stays. One followed by a valid REPLACE in its block leaves the loop reading: both old
/// identities are excluded and the later new entry is named dropped. One behind a failed record of its block, or
/// behind its suffix's first hole, still excludes, and the hole keeps the place and the class of the first failure;
/// behind the suffix's first hole it does so with the suffix certified through its head and with the certified end at
/// 0, where the REPLACE's block, which passed its checks, makes that hole damage.
/// Under `Plant::NoExclusion` the suffix entry stays live and supersedes the checkpoint's.
#[test]
fn a_rejected_replace_excludes_a_suffix_entry_and_beside_other_records_and_holes() {
    const UNEXCLUDED: &str =
        "the suffix entry a rejected REPLACE names is not among the exclusions";
    let (a, mut b) = (owner(0, &[(2, 1)]), owner(1, &[(4, 1)]));
    b.key[9] = 1;
    let mut rejected = owner(2, &[(1 << 30, 1)]);
    rejected.key[9] = 2;
    let replace = |old: &CaptureEntry, new: &CaptureEntry| Record::Replace {
        old: identity_of(old),
        cause: Cause::Evict,
        new: new.clone(),
    };
    let one_block = |records: &[Record]| {
        let mut medium = Medium::default();
        assert_eq!(medium.write(0, packed(0, records)), 1, "premise: one block");
        medium
    };
    let history = [suffix(0, 1, 1)];
    // The old identity is a suffix entry: N took the unit of the checkpoint's A, and the REPLACE of N is rejected.
    let mut n = owner(3, &[(2, 1)]);
    n.key[9] = 3;
    let medium = one_block(&[Record::Insert(n.clone()), replace(&n, &rejected)]);
    let both = || {
        let load = medium.replay(std::slice::from_ref(&a), 0, &history);
        (load, medium.patch(0, &history))
    };
    // The arm's judgments in order: the judge returns the first that fails, and the two ahead of the exclusion's hold
    // under `Plant::NoExclusion` as well.
    let judged = |load: &SuffixLoad| {
        let report = &load.report;
        if report.damage != hole(0) {
            Err("the record leaves no content hole in the damage")
        } else if load.installable() {
            Err("the report is installable")
        } else if report.excluded != ids(std::slice::from_ref(&n)) {
            Err(UNEXCLUDED)
        } else if load.entries != [a.clone()] {
            Err("the checkpoint entry is not the replay's one entry")
        } else if !report.superseded.is_empty() {
            Err("the report names a superseded entry")
        } else {
            Ok(())
        }
    };
    let (load, (live, report, patch)) = both();
    // The reverse direction of the exclusion order, held at the replay: N leaves the cut and supersedes nothing, so
    // the checkpoint's A returns to the entries of a load that holds the hole and installs nothing. A later change of
    // what a load installs has to change this case knowingly. What a load that installs around a hole would do with
    // an entry that returns this way is not decided here.
    assert_eq!(judged(&load), Ok(()), "the rejected REPLACE of N");
    assert_eq!((live, &report), (vec![], &load.report));
    assert_eq!(patch.fate_of(&a), Fate::Kept);
    let (kept, (live, _, patch)) = planted(Plant::NoExclusion, both);
    assert_eq!(
        judged(&kept),
        Err(UNEXCLUDED),
        "NoExclusion fails the exclusion judgment and no judgment before it"
    );
    assert_eq!(
        kept.entries,
        vec![n.clone()],
        "NoExclusion: the replaced suffix entry stays live"
    );
    assert_eq!(kept.report.superseded, ids(std::slice::from_ref(&a)));
    assert_eq!((live, patch.fate_of(&a)), (vec![n], Fate::Superseded));
    // A valid REPLACE behind the rejected one in its block: the loop reads on, so both old identities are excluded
    // and the valid new entry, behind the block's failure, is named dropped.
    let mut valid = owner(4, &[(6, 1)]);
    valid.key[9] = 4;
    let medium = one_block(&[replace(&a, &rejected), replace(&b, &valid)]);
    let load = medium.replay(&[a.clone(), b.clone()], 0, &history);
    assert!(!load.installable());
    assert_eq!(load.entries, vec![]);
    let gone = ids(&[a.clone(), b.clone()]);
    assert_eq!(load.report.excluded, gone, "both REPLACEs exclude");
    let behind = ids(&[valid]);
    assert_eq!(
        load.report.dropped, behind,
        "the later new entry is dropped"
    );
    assert_eq!(
        (load.report.damage, load.report.limited.len()),
        (hole(0), 1)
    );
    // An INSERT of a session the reader does not admit ahead of the rejected REPLACE in one block: the hole keeps
    // the class of the block's first failure, and the REPLACE still excludes.
    let mut foreign = owner(5, &[(8, 1)]);
    foreign.key[9] = 5;
    foreign.session += 1 << 32;
    let medium = one_block(&[Record::Insert(foreign), replace(&a, &rejected)]);
    let load = medium.replay(std::slice::from_ref(&a), 0, &history);
    assert!(!load.installable());
    assert_eq!(
        (load.report.limited.len(), load.report.damage_cause()),
        (0, Some(LoadCause::Saved)),
        "the hole has the class of the block's first failure"
    );
    assert_eq!(load.report.damage, hole(0));
    let gone = ids(std::slice::from_ref(&a));
    assert_eq!(load.report.excluded, gone, "behind a failed record");
    assert_eq!((load.entries, load.report.dropped), (vec![], vec![]));
    // Behind its suffix's first hole, a damaged block: the hole stays that block's, and the REPLACE of the next
    // block still excludes. Certified through the head, the hole is damage by lying below the certified end; with the
    // certified end at 0 it is damage because the REPLACE's block, which passed its identity and crc checks, stands
    // behind it.
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(b)]));
    let head = medium.write(1, packed_at(block(1), [(1, &replace(&a, &rejected))]));
    medium.damage(0);
    for certified in [head, 0] {
        let load = medium.replay(std::slice::from_ref(&a), 0, &[suffix(0, certified, head)]);
        let arm = format!("the certified end at {certified}");
        assert!(!load.installable(), "{arm}");
        let first = vec![Hole {
            lsn: 0,
            cause: BlockHole::Chunk,
        }];
        assert_eq!(
            (load.report.damage, load.report.limited.len()),
            (first, 0),
            "{arm}"
        );
        let gone = ids(std::slice::from_ref(&a));
        assert_eq!(load.report.excluded, gone, "{arm}: behind the first hole");
        assert_eq!(
            (load.entries, load.report.dropped),
            (vec![], vec![]),
            "{arm}"
        );
    }
}

/// The reverse direction of the exclusion order beside a pair of one level that the replay leaves as it finds it. The
/// second suffix's N took the unit of the checkpoint's R and the unit that the first suffix's A and B share, and its C
/// took A's slot; the REPLACE of N decoded whole, and its new entry fails the reader's limits. N is excluded and
/// supersedes nothing, so R and B return. A stays superseded by C's later level, and the pair of A and B, of one level
/// with its earlier entry superseded, withholds neither: B is live and no entry is withheld, in the batch form and in
/// the suffix-only form, whose patch keeps R. The block is a content hole and the report is not installable. Under
/// `Plant::NoExclusion` N stays live and supersedes R, A and B.
#[test]
fn a_suffix_entry_that_returns_behind_a_rejected_replace_stays_live_beside_a_superseded_peer_of_its_level()
 {
    const UNEXCLUDED: &str =
        "the suffix entry a rejected REPLACE names is not among the exclusions";
    let r = owner(5, &[(11, 1)]);
    let (a, b) = (owner(0, &[(10, 1)]), owner(1, &[(10, 1)]));
    let (c, n) = (owner(0, &[(20, 1)]), owner(2, &[(10, 2)]));
    let rejected = owner(3, &[(1 << 30, 1)]);
    let keys = [&r, &a, &b, &c, &n, &rejected].map(|entry| entry.key);
    let distinct = std::collections::HashSet::from(keys).len();
    assert_eq!(distinct, keys.len(), "premise: the keys are distinct");
    let replace = Record::Replace {
        old: identity_of(&n),
        cause: Cause::Evict,
        new: rejected,
    };
    let first = [Record::Insert(a.clone()), Record::Insert(b.clone())];
    let second = [
        Record::Insert(c.clone()),
        Record::Insert(n.clone()),
        replace,
    ];
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &first));
    assert_eq!(head, 1, "premise: the first suffix is one block");
    let head = medium.write(1, packed(1, &second));
    assert_eq!(head, 2, "premise: the second suffix is one block");
    // Both suffixes are certified through their heads.
    let chain = [suffix(0, 1, 1), suffix(1, 2, 2)];
    let both = || {
        let load = medium.replay(std::slice::from_ref(&r), 0, &chain);
        (load, medium.patch(0, &chain))
    };
    // The case's judgments in order: the judge returns the first that fails, and the two ahead of the exclusion's hold
    // under `Plant::NoExclusion` as well.
    let judged = |load: &SuffixLoad| {
        let report = &load.report;
        if report.damage != hole(1) {
            Err("the record leaves no content hole in the damage")
        } else if load.installable() {
            Err("the report is installable")
        } else if report.excluded != ids(std::slice::from_ref(&n)) {
            Err(UNEXCLUDED)
        } else if load.entries != [r.clone(), b.clone(), c.clone()] {
            Err("the replay's entries are not R, B and C")
        } else if report.superseded != ids(std::slice::from_ref(&a)) {
            Err("A is not the one superseded entry")
        } else if !report.withheld.is_empty() {
            Err("the report names a withheld entry")
        } else if !report.dropped.is_empty() {
            Err("the report names a dropped entry")
        } else {
            Ok(())
        }
    };
    let (load, (live, report, patch)) = both();
    assert_eq!(judged(&load), Ok(()), "the rejected REPLACE of N");
    assert_eq!(
        (live, &report),
        (vec![b.clone(), c.clone()], &load.report),
        "the suffix-only form returns B and C live and the same report"
    );
    assert_eq!(patch.fate_of(&r), Fate::Kept);
    let (kept, (live, _, patch)) = planted(Plant::NoExclusion, both);
    assert_eq!(
        judged(&kept),
        Err(UNEXCLUDED),
        "NoExclusion fails the exclusion judgment and no judgment before it"
    );
    assert_eq!(
        kept.entries,
        vec![c.clone(), n.clone()],
        "NoExclusion: N stays live, and neither R nor B returns"
    );
    assert_eq!(kept.report.superseded, ids(&[r.clone(), a, b]));
    assert_eq!((live, patch.fate_of(&r)), (vec![c, n], Fate::Superseded));
}

#[test]
fn the_damage_cause_is_limit_only_when_every_damage_hole_is_counted_limited() {
    let past = Record::Insert(wide(limits().slot_count, 0, 1));
    let mut medium = Medium::default();
    medium.write(0, packed(0, std::slice::from_ref(&past)));
    medium.write(4, packed_as(block(4), &[past]));
    let limited = medium.replay(&[], 0, &[suffix(0, 1, 1), suffix(4, 5, 5)]);
    assert_eq!(limited.report.damage.len(), 2);
    assert_eq!(limited.report.limited.len(), 2);
    assert_eq!(limited.report.damage_cause(), Some(LoadCause::Limit));
    medium.damage(4);
    let mixed = medium.replay(&[], 0, &[suffix(0, 1, 1), suffix(4, 5, 5)]);
    assert_eq!(mixed.report.damage.len(), 2);
    assert_eq!(mixed.report.limited.len(), 1);
    assert_eq!(mixed.report.damage_cause(), Some(LoadCause::Saved));
    let mut medium = Medium::default();
    let head = medium.write(0, packed(0, &[Record::Insert(wide(2, 16, 1))]));
    let whole = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert!(whole.installable());
    assert_eq!(whole.report.damage_cause(), None);
    medium.write(1, packed(9, &[Record::Insert(wide(3, 24, 1))]));
    let tail = medium.replay(&[], 0, &[suffix(0, 1, 2)]);
    assert_eq!(tail.report.tails.len(), 1);
    assert_eq!(tail.report.damage_cause(), None);
}

#[test]
fn a_withheld_damage_hole_leaves_the_limited_holes_and_the_unread_lsns_stay_sorted() {
    let past = Record::Insert(wide(limits().slot_count, 0, 1));
    let ahead = Record::Insert(wide(2, 16, 1));
    let behind = Record::Insert(wide(3, 24, 1));
    let mut medium = Medium::default();
    medium.write(0, packed(0, std::slice::from_ref(&past)));
    medium.write(3, packed_at(block(3), [(0, &ahead)]));
    medium.write(4, packed_at(block(4), [(1, &past)]));
    medium.write(5, packed_at(block(5), [(2, &behind)]));
    let chain = [suffix(0, 1, 1), suffix(3, 6, 6)];
    let mut both = medium.replay(&[], 0, &chain).report;
    assert_eq!(
        (&both.limited, both.damage_cause()),
        (&vec![0, 4], Some(LoadCause::Limit))
    );
    both.withhold([(4, true)]);
    assert_eq!(
        (&both.limited, both.damage_cause()),
        (&vec![0], Some(LoadCause::Limit)),
        "the hole at 0 is the one damage hole that was read, and it is limited"
    );
    medium.damage(4);
    let mut mixed = medium.replay(&[], 0, &chain).report;
    assert_eq!(
        (&mixed.limited, mixed.damage_cause()),
        (&vec![0], Some(LoadCause::Saved))
    );
    let chunk = mixed.damage[1];
    assert_eq!((chunk.lsn, chunk.cause), (4, BlockHole::Chunk));
    mixed.withhold([(7, false), (0, true), (5, true)]);
    assert_eq!(
        (&mixed.limited, mixed.damage_cause()),
        (&vec![], Some(LoadCause::Saved)),
        "the chunk hole at 4 is the one damage hole that was read"
    );
    assert_eq!(
        (&mixed.unread, &mixed.disputed, mixed.missed),
        (&vec![0, 5, 7], &vec![0, 5], 3)
    );
    let other = Report {
        damage: vec![chunk],
        limited: vec![0],
        ..Report::default()
    };
    assert_eq!(
        other.damage_cause(),
        Some(LoadCause::Saved),
        "the list names one LSN, and it is another than the read hole's"
    );
    let unread = Report {
        damage: mixed.damage[..1].to_vec(),
        limited: vec![9],
        ..Report::default()
    };
    assert_eq!(
        (unread.damage[0].cause, unread.damage_cause()),
        (BlockHole::Unread, None)
    );
}

#[test]
fn a_block_of_the_other_encoding_below_the_certified_end_is_a_damage_hole_counted_limited() {
    let records = [Record::Insert(wide(2, 16, 1))];
    let mut medium = Medium::default();
    let head = medium.write(0, packed_sectored(0, &records));
    let below = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert_eq!(below.report.damage.len(), 1);
    assert!(matches!(below.report.damage[0].cause, BlockHole::Header(_)));
    assert_eq!(
        (below.report.limited.len(), below.report.other.len()),
        (1, 0)
    );
    assert_eq!(below.report.damage_cause(), Some(LoadCause::Limit));
    let above = medium.replay(&[], 0, &[suffix(0, 0, head)]);
    assert_eq!(above.report.other, vec![0]);
    assert_eq!(above.report.limited.len(), 0);
    medium.damage(0);
    let damaged = medium.replay(&[], 0, &[suffix(0, head, head)]);
    assert_eq!(damaged.report.damage.len(), 1);
    assert_eq!(
        damaged.report.limited.len(),
        0,
        "a block of neither encoding"
    );
    assert_eq!(damaged.report.damage_cause(), Some(LoadCause::Saved));
}

#[test]
fn a_suffix_past_its_region_is_counted_overlong_and_a_failed_read_is_counted_missed() {
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(wide(0, 0, 1))]));
    let counts = |load: &SuffixLoad| {
        let report = &load.report;
        (report.unread.clone(), report.overlong, report.missed)
    };
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 1, 6)], |_| true);
    assert_eq!(counts(&load), (vec![4], 1, 0));
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 1, 6)], |lsn| lsn != 2);
    assert_eq!(counts(&load), (vec![4, 2], 1, 1));
    let load = medium.replay_in(4, &[], 0, &[suffix(0, 1, 4)], |lsn| lsn != 0);
    assert_eq!(counts(&load), (vec![0], 0, 1));
    let both = [suffix(0, 1, 6), suffix(0, 1, 7)];
    let load = medium.replay_in(4, &[], 0, &both, |_| true);
    assert_eq!(counts(&load), (vec![4, 4], 2, 0));
}

#[test]
fn a_block_whose_header_verifies_and_whose_chunk_crc_fails_is_the_tail_above_the_certified_end() {
    let (a, b) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    medium.write(1, packed(1, &[Record::Insert(b)]));
    medium.damage(1);
    let unit = &medium.units[&1];
    assert_eq!(
        decode(Crc32c::detect(), block(1), SESSION, &unit[..], Vec::new()),
        Err(BlockHole::Chunk),
        "the header verifies and the chunk crc fails"
    );
    let load = medium.replay(&[], 0, &[suffix(0, 1, 2)]);
    assert_eq!(load.entries, vec![a.clone()]);
    assert!(load.report.damage.is_empty() && load.installable());
    assert_eq!(
        load.report.tails,
        vec![Hole {
            lsn: 1,
            cause: BlockHole::Chunk
        }]
    );
    let load = medium.replay(&[], 0, &[suffix(0, 2, 2)]);
    assert_eq!(load.entries, vec![a]);
    assert!(load.report.tails.is_empty() && !load.installable());
    assert_eq!(
        load.report.damage,
        vec![Hole {
            lsn: 1,
            cause: BlockHole::Chunk
        }]
    );
}

#[test]
fn a_malformed_body_and_an_insert_past_only_the_limits_in_one_block_keep_the_class_of_the_first() {
    let past = Record::Insert(wide(limits().slot_count, 0, 1));
    let (kind, insert) = past.body().unwrap();
    let (_, removal) = remove(&wide(1, 8, 1), Cause::Evict).body().unwrap();
    let cases = [
        ([&insert, &removal], 1, LoadCause::Limit),
        ([&removal, &insert], 0, LoadCause::Saved),
    ];
    for (at, (bodies, limited, cause)) in cases.into_iter().enumerate() {
        let mut packer = Packer::default();
        for (seq, body) in (0..).zip(bodies) {
            push(&mut packer, seq, (kind, body));
        }
        packer.seal();
        let payload = packer.sealed.pop_front().unwrap();
        assert!(packer.sealed.is_empty(), "case {at}: one block");
        let mut medium = Medium::default();
        let unit = seal(Crc32c::detect(), block(3), &payload);
        medium.units.insert(3, unit);
        let load = medium.replay(&[], 0, &[suffix(3, 4, 4)]);
        assert_eq!(load.report.damage, hole(3), "case {at}");
        assert_eq!(load.report.limited.len(), limited, "case {at}");
        assert_eq!(load.report.damage_cause(), Some(cause), "case {at}");
    }
}

#[test]
fn each_failed_read_inside_a_suffix_past_its_region_is_counted_missed() {
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(wide(0, 0, 1))]));
    let overlong = [suffix(0, 1, 6)];
    let load = medium.replay_in(4, &[], 0, &overlong, |lsn| lsn != 2 && lsn != 3);
    let report = &load.report;
    assert_eq!(report.unread, vec![4, 2, 3]);
    assert_eq!((report.overlong, report.missed), (1, 2));
}

fn written_by(session: u64, lsn: u64, slot: usize) -> (Suffix, Vec<Box<[u8; UNIT_LEN]>>) {
    let mut insert = wide(slot, 0, 1);
    insert.session = session;
    let first = Block {
        session,
        ..block(lsn)
    };
    let suffix = Suffix {
        session,
        ..suffix(lsn, lsn + 1, lsn + 1)
    };
    (suffix, packed_as(first, &[Record::Insert(insert)]))
}

#[test]
fn the_counts_accumulate_across_suffixes_of_two_sessions() {
    let older = SESSION - 2;
    let past = limits().slot_count;
    let mut medium = Medium::default();
    let (first, units) = written_by(older, 0, past);
    medium.write(0, units);
    let (second, units) = written_by(SESSION, 4, past);
    medium.write(4, units);
    let limited = medium.replay(&[], 0, &[first, second]);
    assert_eq!(limited.report.damage, [hole(0), hole(4)].concat());
    assert_eq!(limited.report.limited.len(), 2);
    assert_eq!(limited.report.damage_cause(), Some(LoadCause::Limit));
    medium.damage(4);
    let mixed = medium.replay(&[], 0, &[first, second]);
    assert_eq!(mixed.report.damage.len(), 2);
    assert_eq!(mixed.report.limited.len(), 1);
    assert_eq!(mixed.report.damage_cause(), Some(LoadCause::Saved));
    let (mut early, units) = written_by(older, 0, 0);
    let mut medium = Medium::default();
    medium.write(0, units);
    let (mut late, units) = written_by(SESSION, 6, 1);
    medium.write(6, units);
    (early.end, late.end) = (6, 13);
    let load = medium.replay_in(4, &[], 0, &[early, late], |_| true);
    let report = &load.report;
    assert_eq!(report.unread, vec![4, 10]);
    assert_eq!((report.overlong, report.missed), (2, 0));
}

fn closed_tail(
    sessions: (u64, u64),
    ancestry: impl Fn([Suffix; 2]) -> Vec<Suffix>,
    readable: impl Fn(u64) -> bool,
) -> (SuffixLoad, Vec<u64>, [CaptureEntry; 4]) {
    closed_tail_from(0, sessions, ancestry, readable)
}

fn closed_tail_from(
    cut: u64,
    sessions: (u64, u64),
    ancestry: impl Fn([Suffix; 2]) -> Vec<Suffix>,
    readable: impl Fn(u64) -> bool,
) -> (SuffixLoad, Vec<u64>, [CaptureEntry; 4]) {
    let (a, b) = sessions;
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    let p = of(a, owner(0, &[(2, 1)]));
    let y = of(a, owner(1, &[(4, 1)]));
    let x = of(a, owner(2, &[(6, 1)]));
    let z = of(b, owner(3, &[(8, 1)]));
    let records = [
        Record::Insert(y.clone()),
        Record::Insert(x.clone()),
        remove(&p, Cause::Evict),
    ];
    let mut medium = Medium::default();
    for (lsn, record) in (0..).zip(&records) {
        let first = Block {
            session: a,
            ..block(lsn)
        };
        medium.write(lsn, packed_at(first, [(lsn, record)]));
    }
    let first = Block {
        session: b,
        ..block(3)
    };
    medium.write(3, packed_as(first, &[Record::Insert(z.clone())]));
    let suffixes = [
        Suffix {
            session: a,
            ..suffix(0, 1, 3)
        },
        Suffix {
            session: b,
            ..suffix(3, 4, 4)
        },
    ];
    let mut asked = Vec::new();
    let load = medium.replay_in(
        1 << 20,
        std::slice::from_ref(&p),
        cut,
        &ancestry(suffixes),
        |lsn| {
            asked.push(lsn);
            readable(lsn)
        },
    );
    (load, asked, [p, y, x, z])
}

#[test]
fn a_replay_from_a_cut_past_a_closed_end_counts_the_removal_at_the_cut() {
    let sessions = (SESSION - 2, SESSION);
    let (load, asked, [p, _, _, z]) = closed_tail_from(2, sessions, Vec::from, |_| true);
    assert_eq!(
        (&load.entries, &load.report.excluded),
        (&vec![z], &ids(&[p])),
        "the REMOVE of P at the cut, above A's certified end, excludes P"
    );
    assert_eq!(
        asked,
        [2, 3],
        "the replay asks for A's block at the cut and for B's block"
    );
    let stop = Hole {
        lsn: 2,
        cause: BlockHole::Closed,
    };
    assert_eq!(
        (&load.report.tails, &load.report.damage, &load.report.unread),
        (&vec![stop], &vec![], &vec![]),
        "the stop stands at the cut"
    );
    assert!(load.report.installable());
}

/// A cut at or above the recorded end of A's closed suffix leaves every block of it outside the replay: the REMOVE
/// of P above A's certified end is not read, and P, which the checkpoint of that cut holds, stays.
#[test]
fn a_cut_past_a_closed_suffix_leaves_its_blocks_unread_and_its_removal_uncounted() {
    let sessions = (SESSION - 2, SESSION);
    let (load, asked, [p, _, _, z]) = closed_tail_from(3, sessions, Vec::from, |_| true);
    assert_eq!(load.entries, vec![p, z]);
    assert_eq!(asked, [3], "the replay asks for B's block alone");
    assert_eq!(load.report, Report::default());
}

/// The failure `case` ends in under the replay's planted `OpenTail`, as its location and its message with each
/// line break escaped. The plant is cleared when `case` ends, by its failure as by its return.
///
/// # Panics
///
/// When `case` returns.
pub(crate) fn open_tail(case: impl FnOnce()) -> String {
    let ended = crate::sim::unwind::caught(|| with_open_tail(case));
    ended.expect_err("the case passes under a replay that reads a followed suffix over its range")
}

pub(crate) fn with_open_tail<R>(history: impl FnOnce() -> R) -> R {
    struct Clears;
    impl Drop for Clears {
        fn drop(&mut self) {
            PLANT.with(|cell| cell.set(None));
        }
    }
    let _clears = Clears;
    PLANT.with(|cell| cell.set(Some(Plant::OpenTail)));
    history()
}

fn counted_above_the_certified_end() -> (SuffixLoad, Vec<u64>, CaptureEntry) {
    let (load, asked, [p, y, _, z]) = closed_tail((SESSION - 2, SESSION), Vec::from, |_| true);
    assert_eq!(
        load.entries,
        vec![y, z],
        "above A's certified end the REMOVE of P excludes P and the INSERT of X is not applied \
         (Plant::OpenTail fails here)"
    );
    (load, asked, p)
}

#[test]
fn a_suffix_another_sessions_suffix_follows_counts_the_removals_alone_at_and_above_its_certified_end()
 {
    let older = SESSION - 2;
    let (load, asked, p) = counted_above_the_certified_end();
    let failed = open_tail(|| _ = counted_above_the_certified_end());
    assert!(
        failed.contains("the INSERT of X is not applied (Plant::OpenTail fails here)"),
        "{failed}"
    );
    assert_eq!(
        asked,
        vec![0, 1, 2, 3],
        "the replay reads A's suffix to its recorded end"
    );
    let stop = Hole {
        lsn: 1,
        cause: BlockHole::Closed,
    };
    let closed = Report {
        excluded: ids(std::slice::from_ref(&p)),
        tails: vec![stop],
        ..Report::default()
    };
    assert_eq!(
        load.report, closed,
        "the stop and the exclusion are the report's findings"
    );
    assert!(load.installable(), "a load with the stop's tail installs");

    let above = |lsn: u64| lsn != 1 && lsn != 2;
    let (unreadable, asked, [p, y, _, z]) = closed_tail((older, SESSION), Vec::from, above);
    let unwritten = Report {
        tails: vec![stop],
        ..Report::default()
    };
    assert_eq!(
        (&unreadable.entries, &unreadable.report, asked),
        (&vec![p, y, z], &unwritten, vec![0, 1, 2, 3]),
        "unreadable blocks above A's certified end are its unwritten end: they stand in no count of the report"
    );
    assert!(unreadable.installable());
    let (held, asked, [p, _, _, z]) = closed_tail((older, SESSION), Vec::from, |lsn| lsn != 0);
    assert_eq!(asked, vec![0, 1, 2, 3]);
    assert_eq!(held.entries, vec![z]);
    let unread = Hole {
        lsn: 0,
        cause: BlockHole::Unread,
    };
    assert_eq!(
        (&held.report.unread, &held.report.damage, held.report.missed),
        (&vec![0], &vec![unread], 1),
        "an unreadable block below A's certified end is unread damage"
    );
    assert_eq!(held.report.excluded, ids(&[p]));
    assert!(held.report.tails.is_empty() && !held.installable());

    let (load, asked, [p, y, x, z]) = closed_tail((SESSION, SESSION), Vec::from, |_| true);
    assert_eq!(load.entries, vec![y.clone(), x.clone(), z]);
    assert_eq!(asked, vec![0, 1, 2, 3]);
    let whole = Report {
        excluded: ids(std::slice::from_ref(&p)),
        ..Report::default()
    };
    assert_eq!(
        load.report, whole,
        "a later suffix of A's session stops none"
    );

    let (load, asked, [p, y, x, _]) = closed_tail((older, SESSION), |[a, _]| vec![a], |_| true);
    assert_eq!(load.entries, vec![y, x]);
    assert_eq!(asked, vec![0, 1, 2]);
    let whole = Report {
        excluded: ids(std::slice::from_ref(&p)),
        ..Report::default()
    };
    assert_eq!(
        load.report, whole,
        "A's suffix, the ancestry's last, reads whole"
    );
}

#[test]
fn a_suffix_is_closed_by_a_suffix_of_another_session_at_any_distance_behind_it() {
    let (a, b) = (SESSION - 2, SESSION);
    let rows: [([u64; 3], [bool; 3]); 3] = [
        ([a, a, b], [true, true, false]),
        ([a, b, b], [true, false, false]),
        ([a, a, a], [false, false, false]),
    ];
    for (sessions, expected) in rows {
        let chain: Vec<Suffix> = (0u64..)
            .zip(sessions)
            .map(|(at, session)| Suffix {
                session,
                start: 2 * at,
                certified: 2 * at,
                end: 2 * at + 2,
            })
            .collect();
        let found: Vec<bool> = (0..chain.len())
            .map(|level| closed(&chain, level))
            .collect();
        assert_eq!(
            found, expected,
            "sessions {sessions:?}: a suffix is closed exactly where a later suffix is of another session"
        );
    }
}

/// A REPLACE whose parts lie in the last block below A's certified end and in the block at that end. With both
/// blocks whole the record is whole: its old entry is excluded and its new entry is not inserted. With the block at
/// the end unread the record is cut: nothing is excluded, and the load stands as it does for a block that was never
/// written.
#[test]
fn a_replace_that_spans_a_closed_end_excludes_its_old_entry_once_both_blocks_read_whole() {
    let (a, b) = (SESSION - 2, SESSION);
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    let old = of(a, wide(0, 0, 1));
    let mut new = of(a, wide(0, 8, 600));
    new.allocation += 1;
    let z = of(b, owner(3, &[(2000, 1)]));
    let replace = Record::Replace {
        old: identity_of(&old),
        cause: Cause::Evict,
        new,
    };
    let first = Block {
        session: a,
        ..block(0)
    };
    let units = packed_at(first, [(0, &replace)]);
    assert_eq!(units.len(), 2, "premise: the REPLACE spans two blocks");
    let mut medium = Medium::default();
    medium.write(0, units);
    let first = Block {
        session: b,
        ..block(2)
    };
    medium.write(2, packed_as(first, &[Record::Insert(z.clone())]));
    let chain = [
        Suffix {
            session: a,
            ..suffix(0, 1, 2)
        },
        Suffix {
            session: b,
            ..suffix(2, 3, 3)
        },
    ];
    let stop = Hole {
        lsn: 1,
        cause: BlockHole::Closed,
    };
    let base = std::slice::from_ref(&old);
    let load = medium.replay(base, 0, &chain);
    assert_eq!(
        (&load.entries, &load.report.excluded),
        (&vec![z.clone()], &ids(base)),
        "the whole REPLACE excludes its old entry and inserts nothing"
    );
    assert_eq!(
        (&load.report.tails, &load.report.damage, &load.report.unread),
        (&vec![stop], &vec![], &vec![]),
    );
    assert!(load.installable());
    let cut = medium.replay_in(1 << 20, base, 0, &chain, |lsn| lsn != 1);
    assert_eq!(
        (&cut.entries, &cut.report.excluded),
        (&vec![old.clone(), z], &vec![]),
        "the REPLACE whose second block no read returns excludes nothing"
    );
    assert_eq!(
        (&cut.report.tails, &cut.report.damage, &cut.report.unread),
        (&vec![stop], &vec![], &vec![]),
    );
    assert_eq!((cut.report.missed, cut.installable()), (0, true));
}

/// A's REMOVE of P stands above A's certified end. B, the session behind A, restored P and wrote an entry of its
/// own on P's key and P's unit: on P's slot under the next incarnation, or under P's whole allocation word. The
/// REMOVE names P by A's session, so it excludes P and takes B's entry out in neither case.
#[test]
fn a_removal_above_a_closed_end_takes_out_no_entry_of_a_later_session() {
    let (a, b) = (SESSION - 2, SESSION);
    for next_incarnation in [true, false] {
        let mut p = owner(0, &[(2, 1)]);
        p.session = a;
        let mut q = p.clone();
        q.session = b;
        q.allocation += u64::from(next_incarnation);
        let mut medium = Medium::default();
        let first = Block {
            session: a,
            ..block(1)
        };
        medium.write(1, packed_at(first, [(0, &remove(&p, Cause::Evict))]));
        let first = Block {
            session: b,
            ..block(3)
        };
        medium.write(3, packed_as(first, &[Record::Insert(q.clone())]));
        let chain = [
            Suffix {
                session: a,
                ..suffix(1, 1, 3)
            },
            Suffix {
                session: b,
                ..suffix(3, 4, 4)
            },
        ];
        let load = medium.replay(std::slice::from_ref(&p), 0, &chain);
        assert_eq!(
            load.entries,
            vec![q],
            "next incarnation {next_incarnation}: B's entry stays"
        );
        assert_eq!(
            load.report.excluded,
            ids(&[p]),
            "next incarnation {next_incarnation}: the REMOVE above A's end excludes P"
        );
        assert!(load.installable(), "next incarnation {next_incarnation}");
    }
}

/// The checkpoint holds X0 under a key. Below A's certified end A's suffix puts X1 on another unit under that key,
/// and above the end it removes X1, which then supersedes nothing (ONE-OWNER). Where a REPLACE of X0 put X1 there,
/// the REPLACE excluded X0 and the key holds no entry. Where an INSERT alone did, no record of the ancestry removes
/// X0, and the replay gives X0 back as it does for the same records below an end: a writer appends such an INSERT
/// only behind the REMOVE of X0 in its own suffix or over an entry that its coverage page leaves out.
#[test]
fn an_entry_that_a_removal_above_a_closed_end_takes_out_supersedes_nothing() {
    let (a, b) = (SESSION - 2, SESSION);
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    for replaces in [true, false] {
        let x0 = of(a, owner(0, &[(2, 1)]));
        let mut x1 = of(a, owner(1, &[(4, 1)]));
        x1.key = x0.key;
        let z = of(b, owner(3, &[(8, 1)]));
        let put = match replaces {
            true => Record::Replace {
                old: identity_of(&x0),
                cause: Cause::Evict,
                new: x1.clone(),
            },
            false => Record::Insert(x1.clone()),
        };
        let mut medium = Medium::default();
        for (lsn, record) in [(0, &put), (1, &remove(&x1, Cause::Evict))] {
            let first = Block {
                session: a,
                ..block(lsn)
            };
            medium.write(lsn, packed_at(first, [(lsn, record)]));
        }
        let first = Block {
            session: b,
            ..block(2)
        };
        medium.write(2, packed_as(first, &[Record::Insert(z.clone())]));
        let chain = [
            Suffix {
                session: a,
                ..suffix(0, 1, 2)
            },
            Suffix {
                session: b,
                ..suffix(2, 3, 3)
            },
        ];
        let load = medium.replay(std::slice::from_ref(&x0), 0, &chain);
        let live = match replaces {
            true => vec![z],
            false => vec![x0, z],
        };
        assert_eq!(load.entries, live, "a REPLACE {replaces}");
        assert!(
            !load.entries.contains(&x1) && load.installable(),
            "a REPLACE {replaces}: X1 is out"
        );
    }
}

/// A chain of three sessions closes A's suffix and B's; the third suffix holds no block. Each of the two holds a
/// REMOVE in a block above its own certified end: A's names the checkpoint's P, and B's names Y, which B inserted
/// below its end. Both are excluded, and each suffix keeps its own stop.
#[test]
fn each_closed_suffix_of_a_chain_counts_the_removals_above_its_own_end() {
    let (a, b, c) = (SESSION - 2, SESSION, SESSION + 2);
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    let p = of(a, owner(0, &[(2, 1)]));
    let y = of(b, owner(1, &[(4, 1)]));
    let blocks = [
        (a, 1, 0, remove(&p, Cause::Evict)),
        (b, 2, 0, Record::Insert(y.clone())),
        (b, 3, 1, remove(&y, Cause::Evict)),
    ];
    let mut medium = Medium::default();
    for (session, lsn, sequence, record) in &blocks {
        let first = Block {
            session: *session,
            ..block(*lsn)
        };
        medium.write(*lsn, packed_at(first, [(*sequence, record)]));
    }
    let chain = [
        Suffix {
            session: a,
            ..suffix(1, 1, 2)
        },
        Suffix {
            session: b,
            ..suffix(2, 3, 4)
        },
        Suffix {
            session: c,
            ..suffix(4, 4, 4)
        },
    ];
    let load = medium.replay(std::slice::from_ref(&p), 0, &chain);
    assert_eq!(load.entries, vec![]);
    assert_eq!(load.report.excluded, ids(&[p, y]));
    let stops = [1, 3].map(|lsn| Hole {
        lsn,
        cause: BlockHole::Closed,
    });
    assert_eq!(
        (&load.report.tails[..], &load.report.damage[..]),
        (&stops[..], &[][..])
    );
    assert!(load.installable());
}

/// Pins what the replay does with a whole REMOVE that no correct writer produces: one in an earlier tenure's suffix
/// whose identity carries a later tenure's session. Tenure A's suffix holds the REMOVE of X, whose identity carries the
/// session of tenure B, the reader's; B's suffix holds the INSERT of X, whose expiry pair is present and well-formed;
/// each suffix is one block that passes its identity and checksum checks and is certified to its end. The replay
/// applies the REMOVE: the checkpoint's P is the one live entry, so B's intact insert is absent, X's identity is the
/// report's one exclusion, and the report gives no damage cause, reads installable and otherwise equals a default
/// report. P fits the reader's limits and carries A's session, which the reader admits; the batch replay withholds a
/// checkpoint entry that fails either check and names it in the report. A replay that refuses such a record changes
/// the test with it. In the control the REMOVE names X's key, allocation and version under A's own session: X is live
/// beside P, that identity is the one exclusion, and the judge fails by its first reading.
#[test]
fn pins_that_the_replay_today_applies_a_removal_that_names_a_later_tenures_identity_and_names_no_damage()
 {
    const LIVE: &str = "the live entries are not the checkpoint entry alone";
    let earlier = SESSION - 2;
    let (mut p, mut x) = (owner(0, &[(2, 1)]), owner(1, &[(4, 1)]));
    p.session = earlier;
    // X's pair is present and well-formed: a warm load omits an entry with the absent pair as a live-only binding,
    // whatever the replay returns for it.
    (x.deadline_ns, x.lifetime_ms) = (5_000_000_000, 1_000);
    assert!(
        !crate::storage::portable::recovery::malformed((x.deadline_ns, x.lifetime_ms)),
        "premise: X's pair is present and well-formed"
    );
    // A's suffix at LSN 0 holds the REMOVE of `named` and B's at LSN 1 the INSERT of X, over the checkpoint's P.
    let replayed = |named: Identity| {
        let records = [Record::Remove {
            identity: named,
            cause: Cause::Evict,
        }];
        let block_a = Block {
            session: earlier,
            ..block(0)
        };
        let mut medium = Medium::default();
        let head = medium.write(0, packed_as(block_a, &records));
        assert_eq!(head, 1, "premise: A's suffix is one block");
        let head = medium.write(1, packed(1, &[Record::Insert(x.clone())]));
        assert_eq!(head, 2, "premise: B's suffix is one block");
        let suffix_a = Suffix {
            session: earlier,
            ..suffix(0, 1, 1)
        };
        medium.replay(std::slice::from_ref(&p), 0, &[suffix_a, suffix(1, 2, 2)])
    };
    // The pinned reading: the judge returns the first reading that fails.
    let judged = |load: &SuffixLoad| {
        let report = &load.report;
        let rest = Report {
            excluded: Vec::new(),
            paired: 0,
            ..report.clone()
        };
        if load.entries != [p.clone()] {
            Err(LIVE)
        } else if report.excluded != ids(std::slice::from_ref(&x)) {
            Err("the later tenure's identity is not the report's one exclusion")
        } else if report.damage_cause().is_some() {
            Err("the report gives a damage cause")
        } else if !load.installable() {
            Err("the report is not installable")
        } else if report.paired != 1 {
            Err("the report does not count the excluded insert's present pair")
        } else if rest != Report::default() {
            Err("the report differs from a default report beside its exclusion")
        } else {
            Ok(())
        }
    };
    assert_eq!(judged(&replayed(identity_of(&x))), Ok(()));
    let own = Identity {
        session: earlier,
        ..identity_of(&x)
    };
    let control = replayed(own);
    assert_eq!(judged(&control), Err(LIVE), "the control's first reading");
    let live = SuffixLoad {
        entries: vec![p, x],
        report: Report {
            excluded: vec![own],
            ..Report::default()
        },
    };
    assert_eq!(control, live, "the control's whole load: X is live");
}

#[test]
fn the_replay_applies_an_earlier_tenures_block_behind_the_later_tenures_last_block_under_a_session_given_out_twice()
 {
    use crate::storage::portable::recovery::{absent, malformed};
    const LIVE: &str = "the live entries are not B's insert and A's insert behind B's tail";
    let [p, q, w, x] =
        [(0, 2), (1, 4), (2, 6), (3, 8)].map(|(slot, unit)| owner(slot, &[(unit, 1)]));
    let loaded = |a_bumps_from: u32| {
        let (a, b) = (
            super::session_at(3, a_bumps_from).get(),
            super::session_at(3, 1).get(),
        );
        assert_eq!(b, SESSION, "premise: B's session is the reader's");
        let under = |session: u64, entry: &CaptureEntry| CaptureEntry {
            session,
            ..entry.clone()
        };
        let (mut p, q, w, mut x) = (under(b - 2, &p), under(b, &q), under(a, &w), under(a, &x));
        for installed in [&mut p, &mut x] {
            (installed.deadline_ns, installed.lifetime_ms) = (5_000_000_000, 1_000);
            let pair = (installed.deadline_ns, installed.lifetime_ms);
            assert!(
                !absent(pair) && !malformed(pair),
                "premise: the pairs of P, which A evicts, and of X are present and well-formed, as a warm load installs an entry"
            );
        }
        let at = |session: u64, lsn: u64| Block {
            session,
            ..block(lsn)
        };
        let removal = remove(&p, Cause::Evict);
        let (first, fill) = (Record::Insert(w), Record::Insert(x.clone()));
        let own = Record::Insert(q.clone());
        let writes = [
            (at(a, 10), vec![(0, &first)], "A's first block", vec![]),
            (
                at(a, 11),
                vec![(1, &removal), (2, &fill)],
                "A's second block",
                vec![10],
            ),
            (
                at(b, 10),
                vec![(0, &own)],
                "B's block, at the LSN of A's first",
                vec![10, 11],
            ),
        ];
        let mut medium = Medium::default();
        for (block, records, write, ahead) in writes {
            let units = packed_at(block, records);
            assert_eq!(units.len(), 1, "premise: {write} is one unit");
            let mut held: Vec<u64> = medium.units.keys().copied().collect();
            held.sort_unstable();
            assert_eq!(
                held, ahead,
                "premise: the LSNs the medium holds ahead of {write}"
            );
            medium.write(block.lsn, units);
        }
        let load = medium.replay(std::slice::from_ref(&p), 10, &[suffix(10, 11, 13)]);
        (a, [p, q, x], load)
    };
    let first_failed_reading = |[p, q, x]: &[CaptureEntry; 3], load: &SuffixLoad| {
        let report = &load.report;
        let rest = Report {
            excluded: Vec::new(),
            tails: Vec::new(),
            ..report.clone()
        };
        if load.entries != [q.clone(), x.clone()] {
            Err(LIVE)
        } else if report.excluded != ids(std::slice::from_ref(p)) {
            Err("the checkpoint entry A removed is not the report's one exclusion")
        } else if report.tails.iter().map(|hole| hole.lsn).ne([12]) {
            Err("the tail is not the unwritten block behind A's")
        } else if !load.installable() {
            Err("the report is not installable")
        } else if rest != Report::default() {
            Err("the report differs from a default report beside its exclusion and its tail")
        } else {
            Ok(())
        }
    };
    let (a, entries, load) = loaded(1);
    assert_eq!(
        a, SESSION,
        "the record taken back by one bump gives A's session out again"
    );
    assert_eq!(first_failed_reading(&entries, &load), Ok(()));

    let (a, entries, control) = loaded(0);
    assert_eq!(
        a,
        SESSION - 2,
        "the record that keeps A's bump gives B the session above A's"
    );
    assert_eq!(
        first_failed_reading(&entries, &control),
        Err(LIVE),
        "the control"
    );
    let [p, q, _] = entries;
    assert_eq!(control.entries, [p, q], "the control's live entries");
    let [tail] = control.report.tails[..] else {
        panic!("the control's one tail: {:?}", control.report.tails);
    };
    assert!(
        tail.lsn == 11
            && matches!(
                tail.cause,
                BlockHole::Header(HeaderMismatch::Session { .. })
            ),
        "A's block fails the session check of its header: {tail:?}"
    );
    let rest = Report {
        tails: Vec::new(),
        ..control.report.clone()
    };
    assert_eq!(
        rest,
        Report::default(),
        "the control's report holds its tail alone"
    );
}

#[test]
fn a_replace_with_a_malformed_pair_that_a_later_remove_names_leaves_a_saved_hole() {
    const LIVE: &str = "the replay returns a live entry";
    const UNHOLED: &str = "the REPLACE leaves no content hole at its block";
    let malformed = crate::storage::portable::recovery::malformed;
    let (pair, formed) = ((5_000_000_000, 0), (5_000_000_000, 1_000));
    assert!(malformed(pair), "premise: the present pair is malformed");
    assert!(!malformed(formed), "premise: the other pair is well-formed");
    let o = owner(1, &[(8, 1)]);
    // N has O's key and another allocation and carries the malformed pair; its twin carries the well-formed pair.
    let mut n = owner(2, &[(16, 1)]);
    n.key = o.key;
    (n.deadline_ns, n.lifetime_ms) = pair;
    let mut twin = n.clone();
    (twin.deadline_ns, twin.lifetime_ms) = formed;
    // The REPLACE of O by `entry` and behind it the REMOVE of `entry`.
    let history = |entry: &CaptureEntry| {
        let replace = Record::Replace {
            old: identity_of(&o),
            cause: Cause::Evict,
            new: entry.clone(),
        };
        [replace, remove(entry, Cause::Evict)]
    };
    // One suffix from LSN 0 over the checkpoint's O, certified to its end: a block for each record, whose sequence
    // number is its place among `records` and which decodes to that record.
    let replayed = |records: &[Record]| {
        let mut medium = Medium::default();
        for (at, record) in (0..).zip(records) {
            let units = packed_at(block(at), [(at, record)]);
            let decoded = super::delta_tests::unpacked(at, &units);
            assert_eq!(
                decoded,
                [(0, record.clone())],
                "premise: the block decodes to its record"
            );
            let head = medium.write(at, units);
            assert_eq!(head, at + 1, "premise: one block a record");
        }
        let head = records.len() as u64;
        medium.replay(std::slice::from_ref(&o), 0, &[suffix(0, head, head)])
    };
    let gone = ids(&[o.clone(), n.clone()]);
    // The judge returns the first reading that fails.
    let judged = |load: &SuffixLoad| {
        let report = &load.report;
        let rest = Report {
            excluded: Vec::new(),
            damage: Vec::new(),
            ..report.clone()
        };
        if !load.entries.is_empty() {
            Err(LIVE)
        } else if report.excluded != gone {
            Err("the exclusions are not the old identity and then the new")
        } else if report.damage != hole(0) {
            Err(UNHOLED)
        } else if report.damage_cause() != Some(LoadCause::Saved) {
            Err("the hole is not saved damage")
        } else if load.installable() {
            Err("the report is installable")
        } else if rest != Report::default() {
            Err("the report differs from a default report beside its exclusions and its hole")
        } else {
            Ok(())
        }
    };
    assert_eq!(judged(&replayed(&history(&n))), Ok(()));
    let control = replayed(&history(&n)[1..]);
    assert_eq!(judged(&control), Err(LIVE), "the first control's reading");
    let live = SuffixLoad {
        entries: vec![o.clone()],
        report: Report {
            excluded: gone[1..].to_vec(),
            ..Report::default()
        },
    };
    assert_eq!(control, live, "the first control's whole load: O is live");
    let control = replayed(&history(&twin));
    assert_eq!(
        judged(&control),
        Err(UNHOLED),
        "the second control's reading"
    );
    let whole = SuffixLoad {
        entries: Vec::new(),
        report: Report {
            excluded: gone.clone(),
            paired: 1,
            ..Report::default()
        },
    };
    assert_eq!(
        control, whole,
        "the second control's whole load: the well-formed pair leaves no hole"
    );
}

#[test]
fn a_damage_hole_of_a_failed_read_gives_no_damage_cause() {
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(wide(2, 16, 1))]));
    let unread = vec![Hole {
        lsn: 0,
        cause: BlockHole::Unread,
    }];
    let load = medium.replay_in(1 << 20, &[], 0, &[suffix(0, 1, 1)], |_| false);
    assert_eq!(load.report.damage, unread);
    assert_eq!(
        (load.report.unread.clone(), load.report.missed),
        (vec![0], 1)
    );
    assert_eq!(load.report.damage_cause(), None);
    assert!(!load.installable());
    let past = Record::Insert(wide(limits().slot_count, 0, 1));
    medium.write(4, packed_as(block(4), std::slice::from_ref(&past)));
    let both = [suffix(0, 1, 1), suffix(4, 5, 5)];
    let load = medium.replay_in(1 << 20, &[], 0, &both, |lsn| lsn != 0);
    assert_eq!(load.report.damage, [unread, hole(4)].concat());
    assert_eq!(load.report.damage_cause(), Some(LoadCause::Limit));
    medium.damage(4);
    let load = medium.replay_in(1 << 20, &[], 0, &both, |lsn| lsn != 0);
    assert_eq!(load.report.damage.len(), 2);
    assert_eq!(load.report.damage_cause(), Some(LoadCause::Saved));
}

#[test]
fn a_block_of_the_other_encoding_at_the_certified_end_that_a_later_block_promotes_is_counted_limited()
 {
    let mut medium = Medium::default();
    medium.write(0, packed_sectored(0, &[Record::Insert(wide(2, 16, 1))]));
    let later = Record::Insert(wide(3, 24, 1));
    medium.write(1, packed_at(block(1), [(1, &later)]));
    let load = medium.replay(&[], 0, &[suffix(0, 0, 2)]);
    assert_eq!(load.report.other, vec![0]);
    assert_eq!(load.report.damage.len(), 1);
    assert!(matches!(load.report.damage[0].cause, BlockHole::Header(_)));
    assert_eq!(load.report.limited.len(), 1);
    assert_eq!(load.report.damage_cause(), Some(LoadCause::Limit));
    let tail = medium.replay(&[], 0, &[suffix(0, 0, 1)]);
    assert_eq!((tail.report.tails.len(), tail.report.limited.len()), (1, 0));
    assert_eq!(tail.report.damage_cause(), None);
}

#[test]
fn the_other_encoding_is_verified_once_per_suffix_below_the_certified_end_and_at_no_block_that_opens()
 {
    let records: Vec<Record> = (0..3)
        .map(|at| Record::Insert(wide(at, 8 * at as u64, 1)))
        .collect();
    let probed = |medium: &Medium, certified: u64| {
        PROBES.with(|probes| probes.set(0));
        let load = medium.replay(&[], 0, &[suffix(0, certified, 3)]);
        (load, PROBES.with(Cell::get))
    };
    let mut sealed = Medium::default();
    for (lsn, record) in (0..).zip(&records) {
        let units =
            super::delta_tests::packed_sectored_from(lsn, lsn, std::slice::from_ref(record));
        assert_eq!(sealed.write(lsn, units), lsn + 1, "one block a record");
    }
    let (below, probes) = probed(&sealed, 3);
    assert_eq!(probes, 1, "the suffix's first hole alone");
    assert_eq!(below.report.damage.len(), 1);
    assert_eq!(below.report.damage[0].lsn, 0);
    assert_eq!(below.report.damage_cause(), Some(LoadCause::Limit));
    let (above, probes) = probed(&sealed, 0);
    assert_eq!(probes, 3, "each block at or above the certified end");
    assert_eq!(above.report.other, vec![0, 1, 2]);
    let mut atomic = Medium::default();
    for (lsn, record) in (0..).zip(&records) {
        let units = packed_at(block(lsn), [(lsn, record)]);
        assert_eq!(atomic.write(lsn, units), lsn + 1, "one block a record");
    }
    atomic.damage(2);
    let (whole, probes) = probed(&atomic, 0);
    assert_eq!(probes, 0, "no block that opens or fails its chunk crc");
    assert!(whole.report.other.is_empty() && whole.installable());
    assert_eq!(whole.report.tails.len(), 1);
}

/// The form of a hole of the replay table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// The block fails its chunk crc.
    Check,
    /// The block's read fails.
    Read,
}

/// What the tombstone in a hole of the replay table stood for. It selects the record the arm packs: a REMOVE with
/// that cause, or a REPLACE. Among the REMOVEs the cause is a label of the table's reference alone: the replay takes
/// a record's effect from its kind and identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Eviction,
    Expiry,
    Invalidation,
    Replacement,
}

/// One arm of the replay table: block `at` of the chain is the hole, in `form`, and it held the tombstone `held` of
/// the checkpoint's first entry.
#[derive(Debug, Clone, Copy)]
struct Arm {
    at: usize,
    form: Form,
    held: Held,
}

/// The blocks of an arm's chain: the four records every arm holds and the arm's tombstone, a hole position each.
const BLOCKS: usize = 5;

/// What an arm's packed records give under its hole. The table's untouched set is not the attach table's: here the
/// entry whose tombstone the hole held is untouched and an insert behind the hole is dropped, where the attach table
/// counts that entry as damage and such an insert as untouched.
struct Reference {
    /// The untouched set, in the replay's order: each entry of the checkpoint and each insert before the hole that
    /// no whole record removes. A tombstone behind the hole still removes its entry.
    untouched: Vec<CaptureEntry>,
    /// The possibly removed set: the untouched entries whose tombstone the hole held.
    possibly: Vec<Identity>,
    /// The inserts of whole records behind the hole, which the replay drops and names. An insert the hole itself
    /// held is in no set.
    dropped: Vec<Identity>,
}

impl Reference {
    /// The reference of `chain`, one record a block from LSN 0, over the checkpoint `base` under a hole at block
    /// `hole`, or of the whole chain.
    fn of(base: &[CaptureEntry], chain: &[Record], hole: Option<usize>) -> Self {
        let mut untouched = base.to_vec();
        let (mut possibly, mut dropped) = (Vec::new(), Vec::new());
        let mut excluded = Vec::new();
        for (lsn, record) in chain.iter().enumerate() {
            let (removed, inserted) = super::suffix_tests::effects(record);
            let side = hole.map_or(Ordering::Less, |hole| lsn.cmp(&hole));
            if side == Ordering::Equal {
                possibly.extend(removed);
                continue;
            }
            excluded.extend(removed);
            match inserted {
                Some(entry) if side == Ordering::Less => untouched.push(entry.clone()),
                Some(entry) => dropped.push(identity_of(entry)),
                None => {}
            }
        }
        untouched.retain(|entry| !excluded.contains(&identity_of(entry)));
        possibly.retain(|gone| untouched.iter().any(|entry| identity_of(entry) == *gone));
        Self {
            untouched,
            possibly,
            dropped,
        }
    }
}

impl Arm {
    /// The arm's chain: an insert, the invalidation of the checkpoint's second entry and two more inserts, with the
    /// arm's tombstone of the checkpoint's first entry as block `at`. A replacement's new entry takes the same key
    /// and slot at the next incarnation, on a unit of its own.
    fn chain(self, base: &[CaptureEntry]) -> Vec<Record> {
        let inserted = |slot: usize| Record::Insert(wide(slot, 8 * slot as u64, 1));
        let invalidated = remove(&base[1], Cause::Invalidate);
        let mut chain = vec![inserted(10), invalidated, inserted(11), inserted(12)];
        let tombstone = match self.held {
            Held::Eviction => remove(&base[0], Cause::Evict),
            Held::Expiry => remove(&base[0], Cause::Expire),
            Held::Invalidation => remove(&base[0], Cause::Invalidate),
            Held::Replacement => {
                let mut new = wide(0, 200, 1);
                new.allocation += 1;
                Record::Replace {
                    old: identity_of(&base[0]),
                    cause: Cause::Evict,
                    new,
                }
            }
        };
        chain.insert(self.at, tombstone);
        assert_eq!(chain.len(), BLOCKS, "a block for each hole position");
        chain
    }

    /// Replays the arm's chain of one-record blocks, certified to its end, over a checkpoint of three entries: whole
    /// first, where the replay excludes the identities the chain's two tombstones name and so removes the arm's
    /// entry, then under the arm's hole. Neither replay reports a tail. Returns three counts: the entries the
    /// replay kept under the hole, the possibly removed entries among them, and the inserts it dropped. The second
    /// count is 1 in every `Ok`: there the kept entries equal the untouched set and the possibly removed set is the
    /// checkpoint's first entry alone, so that count repeats those two checks.
    ///
    /// # Errors
    ///
    /// The kept entries differ from the reference's untouched set in members or order: an untouched entry, the
    /// possibly removed one included, is not kept, or an entry a whole record removes, an insert the hole lost or
    /// one that lies behind it is kept. Then: the inserts the report names as dropped are not the reference's.
    fn kept(self) -> Result<[usize; 3], String> {
        self.kept_under(None)
    }

    /// [`Self::kept`] with the replay under the hole run under `plant`; the whole chain replays under no plant.
    fn kept_under(self, plant: Option<Plant>) -> Result<[usize; 3], String> {
        let base: Vec<CaptureEntry> = (0..3).map(|slot| wide(slot, 8 * slot as u64, 1)).collect();
        let chain = self.chain(&base);
        let mut medium = Medium::default();
        for (lsn, record) in (0..).zip(&chain) {
            let units = packed_at(block(lsn), [(lsn, record)]);
            assert_eq!(medium.write(lsn, units), lsn + 1, "one block a record");
        }
        let (hole, end) = (self.at as u64, chain.len() as u64);
        let ancestry = [suffix(0, end, end)];
        let whole = medium.replay(&base, 0, &ancestry);
        assert_eq!(whole.entries, Reference::of(&base, &chain, None).untouched);
        let named = chain
            .iter()
            .filter_map(|record| super::suffix_tests::effects(record).0);
        assert_eq!(
            whole.report.excluded,
            named.collect::<Vec<Identity>>(),
            "whole, the replay excludes the identity each tombstone names"
        );
        assert!(
            !whole.entries.contains(&base[0]) && whole.installable(),
            "whole, the tombstone removes its entry"
        );
        assert!(whole.report.tails.is_empty(), "whole, no hole and no tail");
        let (cause, unread) = match self.form {
            Form::Check => {
                medium.damage(hole);
                (BlockHole::Chunk, vec![])
            }
            Form::Read => (BlockHole::Unread, vec![hole]),
        };
        let readable = |lsn| !unread.contains(&lsn);
        let replay = || medium.replay_in(1 << 20, &base, 0, &ancestry, readable);
        let load = match plant {
            Some(plant) => planted(plant, replay),
            None => replay(),
        };
        let reference = Reference::of(&base, &chain, Some(self.at));
        if load.entries != reference.untouched {
            let allocations = |entries: &[CaptureEntry]| -> Vec<u64> {
                entries.iter().map(|entry| entry.allocation).collect()
            };
            return Err(format!(
                "the kept entries differ from the reference: {} kept, {} untouched, by allocation {:x?} and {:x?}",
                load.entries.len(),
                reference.untouched.len(),
                allocations(&load.entries),
                allocations(&reference.untouched)
            ));
        }
        assert_eq!(load.report.damage, [Hole { lsn: hole, cause }]);
        assert!(
            load.report.tails.is_empty(),
            "a hole below the certified end"
        );
        assert!(!load.installable(), "a load under a damage hole");
        assert_eq!(load.report.unread, unread);
        if load.report.dropped != reference.dropped {
            return Err(format!(
                "the report names other dropped inserts than the reference: {} named, {} dropped behind the hole",
                load.report.dropped.len(),
                reference.dropped.len()
            ));
        }
        assert_eq!(reference.possibly, [identity_of(&base[0])]);
        let possibly = |entry: &&CaptureEntry| reference.possibly.contains(&identity_of(entry));
        Ok([
            load.entries.len(),
            load.entries.iter().filter(possibly).count(),
            load.report.dropped.len(),
        ])
    }
}

/// The replay table: under a hole at each position of a chain of one-record blocks, in each form and with each
/// cause of a tombstone in the hole, the replay keeps exactly the untouched set its packed records give. Every
/// untouched entry outside the possibly removed set is kept, the entry whose tombstone the hole held is kept, and
/// no insert the hole lost or that lies behind it is kept. Each arm's counts are those of its hole's position, in
/// both forms and for each cause: the entries kept, the possibly removed entries among them, and the inserts
/// dropped behind the hole. The count of possibly removed entries is 1 in every arm and repeats two checks of the
/// arm: the kept entries equal the untouched set, and the reference's possibly removed set is the checkpoint's
/// first entry alone. The test prints one line an arm; the cause on that line is the arm's own label of the
/// tombstone it packed, and no reading of the replay.
#[test]
fn a_hole_at_each_position_of_a_suffix_keeps_the_untouched_set_and_the_entry_its_tombstone_named() {
    let held = [
        Held::Eviction,
        Held::Expiry,
        Held::Invalidation,
        Held::Replacement,
    ];
    let counts: [[usize; 3]; BLOCKS] = [[2, 1, 3], [3, 1, 2], [3, 1, 2], [4, 1, 1], [5, 1, 0]];
    for (at, counts) in counts.into_iter().enumerate() {
        for form in [Form::Check, Form::Read] {
            for held in held {
                let arm = Arm { at, form, held };
                assert_eq!(arm.kept(), Ok(counts), "{arm:?}");
                let [kept, possibly, dropped] = counts;
                println!(
                    "hole at block {at}, {form:?}, holding the {held:?}: kept {kept}, of them possibly removed \
                     {possibly} ({held:?}), inserts dropped behind the hole {dropped}"
                );
            }
        }
    }
}

/// Control of the replay table: under `Plant::SkipHoles` an insert behind a hole applies, so an arm whose hole lies
/// ahead of two inserts keeps them beside its untouched set and fails the kept-set comparison. The plant covers the
/// replay under the hole alone.
#[test]
fn control_inserts_applied_behind_a_hole_fail_the_replay_table_s_kept_set_comparison() {
    let arm = Arm {
        at: 1,
        form: Form::Check,
        held: Held::Eviction,
    };
    assert_eq!(arm.kept(), Ok([3, 1, 2]), "the arm with no plant");
    let refused = arm.kept_under(Some(Plant::SkipHoles));
    let refused = refused.expect_err("the comparison fails");
    assert!(
        refused.starts_with("the kept entries differ from the reference: 5 kept, 3 untouched"),
        "{refused}"
    );
}

/// Control of the replay table's reading of the dropped inserts: under `Plant::DropInserts` an insert leaves the
/// replay before it applies and is named nowhere. The arm whose hole is the chain's first block has every insert
/// behind its hole, so under the plant it keeps its untouched set, which holds no insert, and fails by the inserts
/// its report names as dropped. The plant covers the replay under the hole alone.
#[test]
fn control_inserts_dropped_behind_a_hole_and_not_named_fail_the_replay_table_s_dropped_inserts() {
    let arm = Arm {
        at: 0,
        form: Form::Check,
        held: Held::Eviction,
    };
    assert_eq!(arm.kept(), Ok([2, 1, 3]), "the arm with no plant");
    let refused = arm.kept_under(Some(Plant::DropInserts));
    assert_eq!(
        refused.expect_err("the dropped inserts differ"),
        "the report names other dropped inserts than the reference: 0 named, 3 dropped behind the hole"
    );
}

#[test]
fn a_record_of_three_blocks_that_fails_its_check_names_each_of_its_blocks() {
    let past = wide(limits().slot_count, 8, 1400);
    let units = packed(0, &[Record::Insert(past)]);
    assert_eq!(units.len(), 3, "the insert spans three blocks");
    let content = |lsn: u64| Hole {
        lsn,
        cause: BlockHole::Content,
    };
    let mut medium = Medium::default();
    medium.write(0, units.clone());
    let (report, checked) = medium.checked(0, &[suffix(0, 0, 3)]);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[content(2)][..], &[(0, 2)][..]),
        "the insert past the limits completes in block 2 and opened in block 0"
    );

    let mut medium = Medium::default();
    medium.write(0, units[..2].to_vec());
    let (report, checked) = medium.checked(0, &[suffix(0, 0, 2)]);
    assert_eq!(
        (&report.damage[..], &checked[..]),
        (&[content(1)][..], &[(0, 1)][..]),
        "the suffix ends with the insert open behind its second part"
    );
}

#[test]
fn the_report_keeps_the_lowest_lsn_whose_read_failed_and_no_end_of_an_overlong_suffix_s_region() {
    let region = 4;
    let inserts = |slots: std::ops::Range<usize>| -> Vec<Record> {
        let wide = slots.map(|at| wide(at, 4096 * at as u64, 484));
        wide.map(Record::Insert).collect()
    };
    let mut medium = Medium::default();
    assert_eq!(medium.write(0, packed(0, &inserts(0..4))), 4);
    assert_eq!(medium.write(6, packed(6, &inserts(4..6))), 8);
    let chain = [suffix(0, 4, 6), suffix(6, 8, 8)];
    for (failed, cut, first) in [
        (&[][..], 0, None),
        (&[7][..], 0, Some(7)),
        (&[7, 1][..], 0, Some(1)),
        (&[7, 1][..], 2, Some(7)),
    ] {
        let read = |lsn: u64| !failed.contains(&lsn);
        let report = medium.replay_in(region, &[], cut, &chain, read).report;
        let mut unread: Vec<u64> = failed.iter().copied().filter(|lsn| *lsn >= cut).collect();
        let missed = unread.len() as u64;
        unread.push(region);
        unread.sort_unstable();
        let mut listed = report.unread.clone();
        listed.sort_unstable();
        assert_eq!(
            (listed, report.overlong),
            (unread, 1),
            "reads of {failed:?} fail from cut {cut}: the unread list holds them beside the region's end"
        );
        assert_eq!(
            (report.missed, report.first_missed),
            (missed, first),
            "reads of {failed:?} fail from cut {cut}"
        );
    }
}

/// The charge of a block, worked by hand. A record holds 865 bytes: two entries of 96 and 104 bytes twice over, four
/// identities of 56, a key of 32 and a word twice over, a slot pair twice over, four sort words, a fate, a filter
/// word of 16, two bucket ends and 64. An extent holds 120. An INSERT of `e` extents takes `88 + 8 * e` payload
/// bytes, so a block's 3,980 payload bytes hold `3,980 * (865 + 120 * e) / (88 + 8 * e)` bytes, rounded up. A
/// block's parts are at most 249, each of 32 bytes, counted twice and once a suffix.
#[test]
fn a_suffix_s_charge_counts_every_block_at_the_rate_of_an_insert_of_the_reader_s_most_extents() {
    const PARTS: usize = 2 * 249 * 32;
    assert_eq!(bytes(0, 1), Some(0));
    assert_eq!(bytes(1, 1), Some(4_096 + PARTS + 40_837));
    assert_eq!(bytes(1, 4), Some(4_096 + PARTS + 44_610));
    assert_eq!(bytes(1, 2_115), Some(4_096 + PARTS + 59_594));
    // The region of a sizing of 64 keys, and of 4,096 keys or more: no block is charged less than another.
    assert_eq!(bytes(259, 1), Some(259 * 4_096 + PARTS + 10_576_643));
    let region = bytes(16_387, 1).unwrap();
    assert_eq!(region, 16_387 * 4_096 + PARTS + 669_187_043);
    assert_eq!(bytes(1_027, 1), Some(1_027 * 4_096 + PARTS + 41_939_043));
    assert!(region - bytes(1_027, 1).unwrap() > 15_360 * 44_932);
    assert_eq!(bytes(u64::MAX, 1), None);
    assert_eq!(bytes(1, usize::MAX), None);
}

/// Replay skips an INSERT whose extent count exceeds the reader's limit and continues through the suffix.
/// The REMOVE half of a REPLACE excludes the old identity even when its INSERT exceeds the extent limit.
/// Replay continues to the INSERT of `late` after skipping the over-limit INSERT.
#[test]
fn an_insert_of_more_extents_than_the_reader_s_limit_leaves_the_records_around_it_standing() {
    let narrow = LoadLimits {
        extents: 2,
        ..limits()
    };
    let (first, kept, late) = (wide(0, 0, 1), wide(1, 8, 2), wide(3, 64, 1));
    // The key's three entries in turn: `first`, then `wider` of four extents, then `last` of two.
    let version = |entry: &CaptureEntry, allocation: u64| CaptureEntry {
        key: first.key,
        allocation: first.allocation + allocation,
        ..entry.clone()
    };
    let wider = version(&wide(0, 16, 4), 1);
    let last = version(&wide(0, 32, 2), 2);
    let replace = |old: &CaptureEntry, new: &CaptureEntry| Record::Replace {
        old: identity_of(old),
        cause: Cause::Evict,
        new: new.clone(),
    };
    let records = [
        Record::Insert(first.clone()),
        Record::Insert(kept.clone()),
        replace(&first, &wider),
        Record::Insert(wide(2, 48, 3)),
        replace(&wider, &last),
        Record::Insert(late.clone()),
    ];
    let mut medium = Medium::default();
    for (lsn, record) in (0..).zip(&records) {
        medium.write(lsn, packed_at(block(lsn), [(lsn, record)]));
    }
    let end = records.len() as u64;
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let replayed = |limits: &LoadLimits| {
        replay(
            (Crc32c::detect(), shard(), SESSION),
            (&layout, limits),
            Vec::new(),
            0,
            &[suffix(0, end, end)],
            |lsn, unit| {
                *unit = medium.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
                true
            },
        )
        .unwrap()
    };
    let load = replayed(&narrow);
    assert_eq!(load.entries, vec![kept.clone(), last.clone(), late.clone()]);
    assert_eq!(
        load.report.wide, 1,
        "the plain INSERT; the next REPLACE excludes the INSERT of `wider`, which a count of decoded INSERTs adds"
    );
    assert!(load.installable(), "{:?}", load.report);
    let holes = (&load.report.damage, &load.report.tails);
    assert!(holes.0.is_empty() && holes.1.is_empty(), "{holes:?}");
    assert!(load.report.dropped.is_empty(), "{:?}", load.report.dropped);
    assert_eq!(
        load.report.excluded,
        ids(&[first, wider.clone()]),
        "each REPLACE excludes its old identity, the one whose own INSERT was not kept among them"
    );
    // Under a limit that holds the four extents every INSERT stands and none is counted.
    let all = replayed(&limits());
    assert_eq!(all.entries, vec![kept, wide(2, 48, 3), last, late]);
    assert_eq!(all.report.wide, 0);
}

/// With a two-extent limit, replay applies a three-extent INSERT's key, slot, and unit conflicts before filtering
/// the INSERT from live entries.
#[test]
fn an_insert_of_more_extents_than_the_reader_s_limit_supersedes_by_key_slot_and_unit_and_is_no_live_entry()
 {
    let narrow = LoadLimits {
        extents: 2,
        ..limits()
    };
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let written = |levels: &[Vec<Record>]| {
        let mut medium = Medium::default();
        let mut ancestry = Vec::new();
        for (lsn, records) in (0..).zip(levels) {
            medium.write(lsn, packed(lsn, records));
            ancestry.push(suffix(lsn, lsn + 1, lsn + 1));
        }
        (medium, ancestry)
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    let replayed = |base: &[CaptureEntry], levels: &[Vec<Record>], limits: &LoadLimits| {
        let (medium, ancestry) = written(levels);
        replay(
            reader,
            (&layout, limits),
            base.to_vec(),
            0,
            &ancestry,
            |lsn, unit| {
                *unit = medium.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
                true
            },
        )
        .unwrap()
    };
    let patched = |levels: &[Vec<Record>]| {
        let (medium, ancestry) = written(levels);
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = medium.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
            true
        };
        let limits = (&layout, &narrow, None);
        let write = crate::storage::device::BlockWrite::Atomic;
        patch(write, reader, limits, 0, &ancestry, read).unwrap()
    };
    let insert = |entry: &CaptureEntry| Record::Insert(entry.clone());
    type Row = (
        &'static str,
        Vec<CaptureEntry>,
        Vec<Vec<Record>>,
        CaptureEntry,
        Vec<CaptureEntry>,
        Vec<CaptureEntry>,
        u64,
    );
    let rows: Vec<Row> = {
        let on_unit = (wide(0, 0, 1), wide(1, 0, 3));
        let of_key = wide(2, 4096, 1);
        let rekeyed = CaptureEntry {
            key: of_key.key,
            ..wide(3, 8192, 3)
        };
        let in_slot = wide(4, 64, 1);
        let reslotted = CaptureEntry {
            allocation: in_slot.allocation + 1,
            ..wide(5, 128, 3)
        };
        let (beside, removed) = (wide(6, 257, 1), wide(7, 256, 3));
        let again = CaptureEntry {
            allocation: removed.allocation + 1,
            ..wide(7, 256, 1)
        };
        let (under, taken, taker) = (wide(8, 514, 1), wide(9, 512, 3), wide(10, 513, 1));
        vec![
            (
                "a checkpoint entry on a unit of the INSERT, under another key and slot",
                vec![on_unit.0.clone()],
                vec![vec![insert(&on_unit.1)]],
                on_unit.1,
                vec![],
                vec![on_unit.0],
                1,
            ),
            (
                "a checkpoint entry of the INSERT's key, in another slot and on other units",
                vec![of_key.clone()],
                vec![vec![insert(&rekeyed)]],
                rekeyed,
                vec![],
                vec![of_key],
                1,
            ),
            (
                "a checkpoint entry in the INSERT's slot, under another key and on other units",
                vec![in_slot.clone()],
                vec![vec![insert(&reslotted)]],
                reslotted,
                vec![],
                vec![in_slot],
                1,
            ),
            (
                "the INSERT removed behind it, and its key, slot and first unit taken again in its suffix",
                vec![beside.clone()],
                vec![vec![
                    insert(&removed),
                    remove(&removed, Cause::Evict),
                    insert(&again),
                ]],
                removed,
                vec![beside, again],
                vec![],
                0,
            ),
            (
                "the INSERT superseded by a later suffix's entry on one of its units",
                vec![under.clone()],
                vec![vec![insert(&taken)], vec![insert(&taker)]],
                taken.clone(),
                vec![taker],
                vec![under, taken],
                0,
            ),
        ]
    };
    for (name, base, levels, skipped, live, superseded, left_out) in rows {
        let load = replayed(&base, &levels, &narrow);
        assert_eq!(load.entries, live, "{name}");
        assert_eq!(load.report.superseded, ids(&superseded), "{name}");
        assert_eq!(
            load.report.wide, left_out,
            "{name}: the INSERT counts where no record excludes it and no entry supersedes it"
        );
        assert!(load.report.withheld.is_empty(), "{name}: {:?}", load.report);
        assert!(load.installable(), "{name}: {:?}", load.report);
        let holes = (&load.report.damage, &load.report.tails);
        assert!(
            holes.0.is_empty() && holes.1.is_empty(),
            "{name}: {holes:?}"
        );
        let all = replayed(&base, &levels, &limits());
        let kept: Vec<CaptureEntry> = (all.entries.iter())
            .filter(|entry| **entry != skipped)
            .cloned()
            .collect();
        assert_eq!(
            load.entries, kept,
            "{name}: the entries under a limit that holds the INSERT, without it"
        );
        let counted = Report {
            wide: left_out,
            ..all.report
        };
        assert_eq!(
            load.report, counted,
            "{name}: the report under a limit that holds the INSERT"
        );
        let (suffix_live, _, patch, _) = patched(&levels);
        for entry in &base {
            let fate = match superseded.contains(entry) {
                true => Fate::Superseded,
                false => Fate::Kept,
            };
            assert_eq!(
                patch.fate_of(entry),
                fate,
                "{name}: the checkpoint entry under the patch"
            );
        }
        let kept = live.iter().filter(|entry| !base.contains(entry));
        assert_eq!(
            suffix_live.iter().collect::<Vec<_>>(),
            kept.collect::<Vec<_>>(),
            "{name}"
        );
    }
}

/// With one block per command, the hole at LSN 1 is damage and `dropped` names the three-extent INSERT behind it.
/// With two blocks per command, the hole is the tail, which cuts the INSERT.
#[test]
fn an_insert_of_more_extents_than_the_reader_s_limit_behind_a_hole_is_dropped_or_cut_and_never_counted()
 {
    let narrow = LoadLimits {
        extents: 2,
        ..limits()
    };
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let (ahead, behind) = (wide(0, 0, 1), wide(1, 8, 3));
    let records = [
        (0, Record::Insert(ahead.clone())),
        (2, Record::Insert(behind.clone())),
    ];
    let replayed = |command: fn(u64) -> u64| {
        let medium = one_a_block_in(SESSION, command, &records);
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = medium.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
            true
        };
        let reader = (Crc32c::detect(), shard(), SESSION);
        let ancestry = [suffix(0, 0, 3)];
        replay(reader, (&layout, &narrow), Vec::new(), 0, &ancestry, read).unwrap()
    };
    let damaged = replayed(|lsn| lsn);
    assert_eq!(lsns(&damaged.report.damage), [1]);
    assert_eq!(damaged.report.dropped, ids(std::slice::from_ref(&behind)));
    assert_eq!(damaged.report.wide, 0, "`dropped` names the INSERT");
    assert!(!damaged.installable());
    let tail = replayed(|lsn| lsn.min(1));
    assert_eq!(lsns(&tail.report.tails), [1]);
    assert_eq!(tail.report.behind, [(1, 1)]);
    assert!(tail.report.dropped.is_empty() && tail.installable());
    assert_eq!(tail.report.wide, 0, "the tail cuts the INSERT");
    for load in [damaged, tail] {
        assert_eq!(load.entries, std::slice::from_ref(&ahead));
    }
}

#[test]
fn a_block_of_the_turn_before_on_its_unit_is_a_hole_under_a_suffix_that_starts_at_its_cut() {
    const J: u64 = 4;
    let (a, b, c) = (wide(0, 0, 1), wide(1, 8, 1), wide(2, 16, 1));
    let turned = |certified: u64| {
        let mut medium = Medium::default();
        medium.write(4, packed(4, &[Record::Insert(a.clone())]));
        // LSN 5 takes the unit of LSN 1, which still holds the same session's block of the turn before.
        medium.write(5, packed(5 - J, &[Record::Insert(b.clone())]));
        medium.write(6, packed(6 - J, &[Record::Insert(c.clone())]));
        medium.replay_in(J, &[], 4, &[suffix(4, certified, 4 + J)], |_| true)
    };
    let above = turned(5);
    assert_eq!(above.entries, vec![a.clone()]);
    assert!(above.report.damage.is_empty() && above.installable());
    assert_eq!(above.report.tails.len(), 1);
    assert_eq!(above.report.tails[0].lsn, 5);
    assert!(matches!(above.report.tails[0].cause, BlockHole::Header(_)));
    let below = turned(6);
    assert_eq!(below.entries, vec![a]);
    assert!(below.report.tails.is_empty() && !below.installable());
    assert_eq!(below.report.damage.len(), 1);
    assert_eq!(below.report.damage[0].lsn, 5);
    assert!(matches!(below.report.damage[0].cause, BlockHole::Header(_)));
}

#[test]
fn a_suffix_that_starts_at_its_cut_is_read_to_an_end_past_the_region_s_blocks_from_its_old_start() {
    const J: u64 = 4;
    let entries: Vec<CaptureEntry> = (6..9).map(|lsn| wide(lsn as usize, 8 * lsn, 1)).collect();
    let mut medium = Medium::default();
    for (lsn, entry) in (6..9).zip(&entries) {
        let record = Record::Insert(entry.clone());
        medium.write(lsn, packed_at(block(lsn), [(lsn - 6, &record)]));
    }
    // LSN 9 takes the unit of LSN 5, which still holds the block of the turn before.
    medium.write(9, packed(9 - J, &[Record::Insert(wide(20, 160, 1))]));
    let load = medium.replay_in(J, &[], 6, &[suffix(6, 9, 10)], |_| true);
    assert_eq!(load.entries, entries);
    assert!(load.installable() && load.report.overlong == 0);
    assert_eq!(load.report.tails.len(), 1);
    assert_eq!(load.report.tails[0].lsn, 9);
    // The same blocks under a suffix that kept a start of 2: its region ends at 2 + J, the cut.
    let kept = medium.replay_in(J, &[], 6, &[suffix(2, 9, 10)], |_| true);
    assert_eq!(kept.entries, Vec::new());
    assert_eq!(
        (kept.report.overlong, kept.report.unread.as_slice()),
        (1, &[6][..])
    );
    assert!(!kept.installable());
}

impl Medium {
    fn replay_all(
        &self,
        base: &[CaptureEntry],
        ancestry: &[Suffix],
        mut readable: impl FnMut(u64) -> bool,
    ) -> SuffixLoad {
        let layout = Layout {
            units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let reader = (Crc32c::detect(), shard(), SESSION);
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = self.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
            readable(lsn)
        };
        let bounds = (&layout, &limits());
        replay(reader, bounds, base.to_vec(), 0, ancestry, read).unwrap()
    }
}

fn lsns(holes: &[Hole]) -> Vec<u64> {
    holes.iter().map(|hole| hole.lsn).collect()
}

fn one_a_block_in(session: u64, command: impl Fn(u64) -> u64, records: &[(u64, Record)]) -> Medium {
    let mut medium = Medium::default();
    for (seq, (lsn, record)) in (0..).zip(records) {
        let first = Block {
            session,
            ..block(*lsn)
        };
        medium.write(*lsn, packed_in(command(*lsn), first, [(seq, record)]));
    }
    medium
}

fn one_command(session: u64, records: &[(u64, Record)]) -> Medium {
    let first = records.first().map_or(0, |(lsn, _)| *lsn);
    one_a_block_in(session, |_| first, records)
}

#[test]
fn ebs_and_nvme_carry_16_suffix_blocks_a_command_with_no_wait_and_hdd_256_behind_its_wait() {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    use crate::storage::device::AttachShape;
    assert_eq!([Ebs, Nvme, Hdd].map(AttachShape::suffix_run), [16, 16, 256]);
    assert_eq!(
        [Ebs, Nvme, Hdd].map(AttachShape::suffix_wait_ns),
        [0, 0, 215_000_000]
    );
    assert_eq!(
        [Ebs, Nvme, Hdd].map(AttachShape::suffix_gathered),
        [1, 1, 256],
        "the blocks a command waits to gather, which the plan's queue over a smaller region and its retired \
         allowance count"
    );
    assert_eq!(COMMAND_BLOCKS, 256);
}

#[test]
fn a_first_hole_is_the_tail_while_no_checked_block_of_a_later_command_stands_behind_it() {
    let x = owner(9, &[(72, 1)]);
    let v = owner(8, &[(64, 1)]);
    let [a, b, c, d] = [0, 1, 2, 3].map(|slot| owner(slot, &[(8 * slot as u64, 1)]));
    let base = [x.clone(), v.clone()];
    let landed = |whole: &[u64], command: &dyn Fn(u64) -> u64| {
        let records = [
            (0, Record::Insert(a.clone())),
            (1, Record::Insert(b.clone())),
            (2, Record::Insert(c.clone())),
            (5, remove(&x, Cause::Evict)),
            (63, remove(&v, Cause::Invalidate)),
            (64, Record::Insert(d.clone())),
            (65, Record::Insert(d.clone())),
        ];
        let kept = records.into_iter().filter(|(lsn, _)| whole.contains(lsn));
        one_a_block_in(SESSION, command, &kept.collect::<Vec<_>>())
    };
    let in_64: &dyn Fn(u64) -> u64 = &|lsn| lsn / 64 * 64;
    let torn = |whole: &[u64]| landed(whole, in_64);
    let own = [suffix(0, 0, 70)];
    let whole = |load: &SuffixLoad| {
        (
            load.entries.clone(),
            ids(&[]) == load.report.excluded,
            load.report.dropped.len(),
        )
    };

    let prefix = torn(&[0, 1]).replay_all(&base, &own, |_| true);
    assert_eq!(
        whole(&prefix),
        (vec![x.clone(), v.clone(), a.clone(), b.clone()], true, 0)
    );
    assert_eq!(lsns(&prefix.report.tails), [2]);
    assert!(prefix.report.behind.is_empty() && prefix.installable());

    let scattered = torn(&[0, 2, 5, 63]).replay_all(&base, &own, |_| true);
    assert_eq!(
        whole(&scattered),
        (vec![x.clone(), v.clone(), a.clone()], true, 0),
        "the eviction of X and the invalidation of V behind the hole name no removal, and C is no dropped insert"
    );
    assert_eq!(lsns(&scattered.report.tails), [1]);
    assert_eq!(scattered.report.behind, [(1, 3)]);
    assert!(scattered.report.damage.is_empty() && scattered.installable());

    let at_63 = torn(&[63]).replay_all(&base, &own, |_| true);
    assert_eq!(lsns(&at_63.report.tails), [0]);
    assert_eq!(at_63.report.behind, [(0, 1)]);
    assert!(at_63.installable() && at_63.report.excluded.is_empty());
    let at_64 = torn(&[64]).replay_all(&base, &own, |_| true);
    assert_eq!(lsns(&at_64.report.damage), [0]);
    assert!(at_64.report.tails.is_empty() && at_64.report.behind.is_empty());
    assert!(!at_64.installable());
    let later = torn(&[0, 2, 5, 65]).replay_all(&base, &own, |_| true);
    assert_eq!(lsns(&later.report.damage), [1]);
    assert_eq!(later.report.excluded, ids(std::slice::from_ref(&x)));
    assert_eq!(later.report.dropped, ids(&[c.clone(), d.clone()]));
    assert!(!later.installable());

    let at_the_end = [suffix(0, 1, 70)];
    let above = torn(&[0, 2, 5]).replay_all(&base, &at_the_end, |_| true);
    assert_eq!(
        lsns(&above.report.tails),
        [1],
        "the certified end excludes LSN 1"
    );
    assert!(above.installable());
    let past_the_end = [suffix(0, 2, 70)];
    let below = torn(&[0, 2, 5]).replay_all(&base, &past_the_end, |_| true);
    assert_eq!(lsns(&below.report.damage), [1]);
    assert!(below.report.tails.is_empty() && !below.installable());

    let unread = torn(&[0, 1, 2, 5]).replay_all(&base, &own, |lsn| lsn != 1);
    assert_eq!(
        unread.report.tails,
        [Hole {
            lsn: 1,
            cause: BlockHole::Unread
        }]
    );
    assert_eq!(unread.report.unread, [1]);
    assert!(!unread.installable(), "an unread block holds the load");
    let unread = torn(&[0, 1, 2, 65]).replay_all(&base, &own, |lsn| lsn != 1);
    assert_eq!(lsns(&unread.report.damage), [1]);
    assert_eq!(unread.report.unread, [1]);

    let of_one: &dyn Fn(u64) -> u64 = &|lsn| lsn;
    let of_two: &dyn Fn(u64) -> u64 = &|lsn| lsn / 2 * 2;
    for (named, command) in [("of one block", of_one), ("of two blocks", of_two)] {
        let one = landed(&[0, 2, 5], command).replay_all(&base, &own, |_| true);
        assert_eq!(lsns(&one.report.damage), [1], "commands {named}");
        assert_eq!(one.report.excluded, ids(std::slice::from_ref(&x)));
        assert!(one.report.tails.is_empty() && !one.installable());
    }
    let from_one: &dyn Fn(u64) -> u64 = &|lsn| (lsn.max(1) - 1) / 2 * 2 + lsn.min(1);
    let two = landed(&[0, 2], from_one).replay_all(&base, &own, |_| true);
    assert_eq!(
        lsns(&two.report.tails),
        [1],
        "block 2 names the command of blocks 1 and 2"
    );
}

#[test]
fn a_hole_whose_own_block_passed_its_identity_and_crc_is_damage_inside_its_command() {
    let (a, b) = (wide(0, 0, 1), wide(1, 8, 1));
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(a.clone())]));
    let mut packer = Packer::default();
    let (kind, body) = Record::Insert(b).body().unwrap();
    push(&mut packer, 5, (kind, &body));
    packer.seal();
    let payload = packer.sealed.pop_front().unwrap();
    medium
        .units
        .insert(1, seal(Crc32c::detect(), block(1), &payload));
    let load = medium.replay_all(&[], &[suffix(0, 0, 2)], |_| true);
    assert_eq!(load.entries, vec![a]);
    assert_eq!(
        load.report.damage,
        [Hole {
            lsn: 1,
            cause: BlockHole::Content
        }]
    );
    assert!(load.report.tails.is_empty() && !load.installable());
}

#[test]
fn an_entry_that_a_block_behind_a_tail_hole_removed_is_named_by_the_next_tenure_s_records_and_stays_out()
 {
    let (first, second) = (SESSION - 2, SESSION);
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    let x = of(first, owner(0, &[(2, 1)]));
    let w = of(first, owner(1, &[(4, 1)]));
    let base = std::slice::from_ref(&x);
    let torn = [
        (0, Record::Insert(w.clone())),
        (2, remove(&x, Cause::Evict)),
    ];
    let a = Suffix {
        session: first,
        ..suffix(0, 0, 8)
    };

    let mut medium = one_command(first, &torn);
    let at_b = medium.replay_all(base, &[a], |_| true);
    assert_eq!(
        at_b.entries,
        vec![x.clone(), w.clone()],
        "the second start keeps X, whose removal stood behind the hole"
    );
    assert!(at_b.report.excluded.is_empty() && at_b.installable());
    assert_eq!(
        (lsns(&at_b.report.tails), &at_b.report.behind),
        (vec![1], &vec![(1, 1)])
    );
    let read = Suffix { certified: 1, ..a };

    let mut x2 = of(second, owner(2, &[(6, 1)]));
    (x2.key, x2.version) = (x.key, x.version + 1);
    let replaced = Record::Replace {
        old: identity_of(&x),
        cause: Cause::Evict,
        new: x2.clone(),
    };
    let at = |lsn: u64| Block {
        session: second,
        ..block(lsn)
    };
    medium.write(8, packed_at(at(8), [(0, &replaced)]));
    medium.write(9, packed_at(at(9), [(1, &remove(&x2, Cause::Evict))]));
    let b = Suffix {
        session: second,
        ..suffix(8, 10, 10)
    };
    let at_c = medium.replay_all(base, &[read, b], |_| true);
    assert_eq!(
        at_c.entries,
        vec![w.clone()],
        "the third start reads A's suffix to its certified end and B's records, which name X"
    );
    assert!(at_c.installable());

    let mut medium = one_command(first, &torn);
    medium.write(8, packed_at(at(8), [(0, &remove(&x, Cause::Evict))]));
    let b = Suffix {
        session: second,
        ..suffix(8, 9, 10)
    };
    let at_c = medium.replay_all(base, &[read, b], |_| true);
    assert_eq!(
        at_c.entries,
        vec![w],
        "B evicted X for a fill whose INSERT at LSN 9 was lost: no entry holds X's units"
    );
    assert_eq!(lsns(&at_c.report.tails), [1, 9]);
    assert!(at_c.installable());
}

#[test]
fn a_later_suffix_of_the_same_session_replays_behind_a_tail_whose_blocks_behind_it_named_no_removal()
 {
    let x = owner(9, &[(72, 1)]);
    let [a, b] = [0, 1].map(|slot| owner(slot, &[(8 * slot as u64, 1)]));
    let base = std::slice::from_ref(&x);
    let mut medium = one_command(
        SESSION,
        &[
            (0, Record::Insert(a.clone())),
            (2, remove(&x, Cause::Evict)),
        ],
    );
    medium.write(8, packed(8, &[Record::Insert(b.clone())]));
    let ancestry = [suffix(0, 0, 8), suffix(8, 8, 12)];
    let load = medium.replay_all(base, &ancestry, |_| true);
    assert_eq!(load.entries, vec![x, a, b]);
    assert!(load.report.excluded.is_empty());
    assert_eq!(lsns(&load.report.tails), [1, 9]);
    assert_eq!(load.report.behind, [(1, 1)]);
    assert!(load.installable());
}

/// The entry of serial `number` under the key of `place.0` in slot `place.1`, on `extents` one-unit extents from unit
/// `start`.
fn numbered(number: u32, place: (usize, usize), start: u64, extents: usize) -> CaptureEntry {
    CaptureEntry {
        key: wide(place.0, 0, 1).key,
        allocation: (place.1 as u64) << 32 | u64::from(number),
        ..wide(place.1, start, extents)
    }
}

struct Drawn {
    base: Vec<CaptureEntry>,
    made: Vec<CaptureEntry>,
    medium: Medium,
    ancestry: Vec<Suffix>,
}

fn drawn(seed: u64, holes: bool) -> Drawn {
    let mut rng = SplitMix64::new(seed);
    let mut incarnation = 0_u32;
    let mut entry = |key: usize, slot: usize, start: u64, extents: usize| {
        incarnation += 1;
        numbered(incarnation, (key, slot), start, extents)
    };
    let base: Vec<CaptureEntry> = (0..rng.below(4) as usize)
        .map(|at| entry(at, at, 3 * at as u64, 1 + rng.below(2) as usize))
        .collect();
    let mut made = base.clone();
    let mut medium = Medium::default();
    let (mut lsn, mut ancestry) = (0_u64, Vec::new());
    for _ in 0..1 + rng.below(3) {
        let start = lsn;
        for _ in 0..1 + rng.below(4) {
            let kind = if made.is_empty() { 0 } else { rng.below(4) };
            let old = (kind >= 2).then(|| made[rng.below(made.len() as u64) as usize].clone());
            let new = (kind != 2).then(|| {
                let (key, slot) = (rng.below(4) as usize, rng.below(6) as usize);
                entry(key, slot, rng.below(10), 1 + rng.below(3) as usize)
            });
            made.extend(new.clone());
            let record = match (old, new) {
                (None, Some(new)) => Record::Insert(new),
                (Some(old), None) => remove(&old, Cause::Evict),
                (Some(old), Some(new)) => Record::Replace {
                    old: identity_of(&old),
                    cause: Cause::Evict,
                    new,
                },
                (None, None) => unreachable!("kind 2 names an earlier entry"),
            };
            if !holes || rng.below(8) != 0 {
                medium.write(lsn, packed_at(block(lsn), [(lsn, &record)]));
            }
            lsn += 1;
        }
        let certified = match holes {
            true => start + rng.below(lsn - start + 1),
            false => lsn,
        };
        ancestry.push(suffix(start, certified, lsn));
    }
    Drawn {
        base,
        made,
        medium,
        ancestry,
    }
}

/// Under the two-extent limit, the checkpoint entries `patch` keeps followed by its live entries match `replay`'s
/// entries, and those entries are a subset of the entries of at most two extents that `replay` returns under a limit
/// holding every INSERT. The two limits return the same entries of at most two extents and the same report apart
/// from `wide` and `paired`, also where two standing INSERTs of more than two extents share a unit.
#[test]
fn seeded_histories_replay_alike_under_a_two_extent_limit_and_under_one_that_holds_every_insert() {
    let narrow = LoadLimits {
        extents: 2,
        ..limits()
    };
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    let (mut skipped, mut lapped) = (0, 0);
    for seed in 0..4_000 {
        let history = drawn(seed / 2, seed % 2 == 1);
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = (history.medium.units.get(&lsn)).map_or([0; UNIT_LEN], |unit| **unit);
            true
        };
        let replayed = |limits: &LoadLimits| {
            let base = history.base.clone();
            replay(reader, (&layout, limits), base, 0, &history.ancestry, read).unwrap()
        };
        let (all, under) = (replayed(&limits()), replayed(&narrow));
        let past = |entry: &CaptureEntry| entry.extents.len() > 2;
        let within: Vec<CaptureEntry> = (all.entries.iter())
            .filter(|entry| !past(entry))
            .cloned()
            .collect();
        assert!(
            under.entries.iter().all(|entry| within.contains(entry)),
            "seed {seed}: the two-extent limit keeps an entry the other limit does not"
        );
        let write = crate::storage::device::BlockWrite::Atomic;
        let (live, _, patch, _) = patch(
            write,
            reader,
            (&layout, &narrow, None),
            0,
            &history.ancestry,
            read,
        )
        .unwrap();
        let kept = (history.base.iter()).filter(|entry| patch.fate_of(entry) == Fate::Kept);
        let joined: Vec<CaptureEntry> = kept.chain(&live).cloned().collect();
        assert_eq!(joined, under.entries, "seed {seed}: patch against replay");
        let gone = |entry: &&CaptureEntry| {
            let id = identity_of(entry);
            all.report.excluded.contains(&id) || all.report.dropped.contains(&id)
        };
        let standing: Vec<&CaptureEntry> = (history.made.iter())
            .filter(|entry| past(entry) && !gone(entry))
            .collect();
        skipped += usize::from(under.report.wide > 0);
        let units = |entry: &CaptureEntry| -> Vec<(u64, u64)> {
            entry.extents.iter().map(|&bits| span(bits)).collect()
        };
        let shares = |a: &CaptureEntry, b: &CaptureEntry| {
            let (a, b) = (units(a), units(b));
            a.iter().any(|x| b.iter().any(|y| x.0 < y.1 && y.0 < x.1))
        };
        let pairs = || (0..standing.len()).flat_map(|a| (0..a).map(move |b| (a, b)));
        lapped += usize::from(pairs().any(|(a, b)| shares(standing[a], standing[b])));
        assert_eq!(under.entries, within, "seed {seed}");
        let left_out = all.entries.iter().filter(|entry| past(entry)).count();
        assert_eq!(
            under.report.wide, left_out as u64,
            "seed {seed}: `wide` is the count of the entries that only the wider limit keeps"
        );
        let counted = Report {
            wide: under.report.wide,
            paired: under.report.paired,
            ..all.report
        };
        assert_eq!(under.report, counted, "seed {seed}");
    }
    assert!(
        skipped >= 1_000 && lapped >= 300,
        "the draw holds {skipped} histories with an INSERT of three extents and {lapped} where two share a unit"
    );
}

/// One written history: its entries by serial from 1 as `(key and slot, first unit, extents)`, the count of them
/// that the checkpoint holds, its suffixes of records as `(old, new)` serials with 0 for none, and the serials of
/// the entries a two-extent limit keeps, of those a limit holding every INSERT keeps, and of the superseded ones.
type Written = (
    &'static [((usize, usize), u64, usize)],
    usize,
    &'static [&'static [(usize, usize)]],
    [&'static [usize]; 3],
);

/// In each history an INSERT of three extents stands beside an entry of its suffix in its slot or on one of its
/// units, and an INSERT of three extents of a later suffix shares a unit with it and neither its key nor its slot.
const WRITTEN: [Written; 4] = [
    (
        &[
            ((0, 0), 0, 1),
            ((1, 1), 3, 2),
            ((1, 5), 0, 3),
            ((0, 4), 2, 3),
            ((1, 2), 0, 1),
            ((3, 0), 4, 2),
            ((2, 3), 0, 3),
        ],
        2,
        &[&[(0, 3), (2, 0)], &[(0, 4), (2, 5), (0, 6)], &[(0, 7)]],
        [&[6], &[6, 7], &[1, 3, 4, 5]],
    ),
    (
        &[
            ((0, 0), 0, 2),
            ((2, 0), 2, 2),
            ((2, 1), 0, 3),
            ((0, 1), 0, 2),
            ((3, 0), 5, 2),
            ((3, 4), 2, 3),
            ((1, 4), 8, 1),
            ((3, 0), 3, 3),
        ],
        1,
        &[
            &[(1, 2), (1, 0)],
            &[(0, 3), (1, 4), (0, 5), (5, 0)],
            &[(0, 6), (0, 7), (0, 8)],
        ],
        [&[4, 7], &[4, 7, 8], &[2, 3, 6]],
    ),
    (
        &[
            ((0, 0), 0, 1),
            ((1, 1), 3, 1),
            ((2, 0), 7, 2),
            ((3, 4), 7, 1),
            ((1, 2), 4, 2),
            ((1, 5), 9, 3),
            ((2, 0), 1, 3),
            ((2, 5), 5, 1),
            ((3, 3), 7, 3),
        ],
        2,
        &[
            &[(2, 3), (0, 4), (0, 5)],
            &[(2, 6), (0, 7), (2, 8)],
            &[(3, 9)],
        ],
        [&[8], &[8, 9], &[1, 4, 5, 6, 7]],
    ),
    (
        &[
            ((0, 0), 0, 1),
            ((1, 1), 3, 1),
            ((2, 2), 6, 1),
            ((2, 1), 5, 2),
            ((0, 0), 6, 3),
            ((1, 0), 7, 1),
            ((3, 2), 4, 3),
            ((3, 5), 1, 2),
        ],
        3,
        &[&[(0, 4), (3, 5), (1, 6)], &[(0, 7), (0, 8), (3, 0)]],
        [&[6, 8], &[6, 8], &[2, 4, 5, 7]],
    ),
];

/// Under a two-extent limit, the later of two INSERTs of three extents on one unit supersedes the earlier, so the
/// earlier one withholds no entry of its suffix: each history of [`WRITTEN`] keeps the entries of at most two extents
/// that a limit holding every INSERT keeps, with the same report apart from `wide` and `paired`.
#[test]
fn the_later_of_two_inserts_past_the_reader_s_limit_on_one_unit_supersedes_the_earlier_in_four_histories()
 {
    let narrow = LoadLimits {
        extents: 2,
        ..limits()
    };
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let reader = (Crc32c::detect(), shard(), SESSION);
    for (row, (specs, base, levels, [kept, whole, superseded])) in WRITTEN.into_iter().enumerate() {
        let made = |(number, &(place, start, extents))| numbered(number, place, start, extents);
        let entries: Vec<CaptureEntry> = (1..).zip(specs).map(made).collect();
        let of = |serials: &[usize]| -> Vec<CaptureEntry> {
            serials.iter().map(|&at| entries[at - 1].clone()).collect()
        };
        let mut medium = Medium::default();
        let (mut lsn, mut ancestry) = (0_u64, Vec::new());
        for level in levels {
            let start = lsn;
            for &(old, new) in *level {
                let record = match (old, new) {
                    (0, new) => Record::Insert(entries[new - 1].clone()),
                    (old, 0) => remove(&entries[old - 1], Cause::Evict),
                    (old, new) => Record::Replace {
                        old: identity_of(&entries[old - 1]),
                        cause: Cause::Evict,
                        new: entries[new - 1].clone(),
                    },
                };
                medium.write(lsn, packed_at(block(lsn), [(lsn, &record)]));
                lsn += 1;
            }
            ancestry.push(suffix(start, lsn, lsn));
        }
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = medium.units.get(&lsn).map_or([0; UNIT_LEN], |unit| **unit);
            true
        };
        let replayed = |limits: &LoadLimits| {
            let base = entries[..base].to_vec();
            replay(reader, (&layout, limits), base, 0, &ancestry, read).unwrap()
        };
        let (all, under) = (replayed(&limits()), replayed(&narrow));
        assert_eq!(all.entries, of(whole), "history {row}: every INSERT held");
        assert_eq!(under.entries, of(kept), "history {row}");
        assert_eq!(
            under.report.superseded,
            ids(&of(superseded)),
            "history {row}"
        );
        assert!(
            under.report.withheld.is_empty(),
            "history {row}: {:?}",
            under.report
        );
        let counted = Report {
            wide: under.report.wide,
            paired: under.report.paired,
            ..all.report
        };
        assert_eq!(under.report, counted, "history {row}");
        assert_eq!(
            under.report.wide,
            (all.entries.len() - under.entries.len()) as u64,
            "history {row}: `wide` is the count of the entries that only the wider limit keeps"
        );
        assert!(under.installable(), "history {row}: {:?}", under.report);
        let write = crate::storage::device::BlockWrite::Atomic;
        let (live, _, patch, _) =
            patch(write, reader, (&layout, &narrow, None), 0, &ancestry, read).unwrap();
        let standing = (entries[..base].iter()).filter(|entry| patch.fate_of(entry) == Fate::Kept);
        let joined: Vec<CaptureEntry> = standing.chain(&live).cloned().collect();
        assert_eq!(joined, of(kept), "history {row}: the patch's entries");
    }
}

#[test]
fn an_unread_block_behind_a_tail_hole_inside_the_command_s_length_holds_the_load() {
    let x = owner(9, &[(72, 1)]);
    let [a, b] = [0, 1].map(|slot| owner(slot, &[(8 * slot as u64, 1)]));
    let base = [x.clone()];
    let records = [
        (0, Record::Insert(a.clone())),
        (2, remove(&x, Cause::Evict)),
        (3, Record::Insert(b)),
    ];
    let medium = one_command(SESSION, &records);
    let own = [suffix(0, 0, 70)];
    let read = medium.replay_all(&base, &own, |_| true);
    assert_eq!(lsns(&read.report.tails), [1]);
    assert_eq!(read.report.behind, [(1, 2)]);
    assert!(read.installable() && read.report.unread.is_empty());
    assert_eq!(read.entries, vec![x.clone(), a.clone()]);
    let unread = medium.replay_all(&base, &own, |lsn| lsn != 2);
    assert_eq!(
        lsns(&unread.report.tails),
        [1],
        "the class follows the commands that the read blocks name"
    );
    assert_eq!(
        unread.report.behind,
        [(1, 1)],
        "block 3 alone passed its checks"
    );
    assert!(unread.report.damage.is_empty() && unread.report.excluded.is_empty());
    assert_eq!(unread.report.unread, [2]);
    assert!(!unread.installable(), "an unread block holds the load");
    assert_eq!(unread.entries, vec![x, a]);
}

const COMMAND: u64 = 64;
const LONG: u64 = COMMAND_BLOCKS_READ;

struct Commands {
    layout: Layout,
    base: Vec<CaptureEntry>,
    blocks: u64,
    limits: LoadLimits,
}

impl Commands {
    fn new(region: u64) -> Self {
        Self::of(COMMAND, region, limits())
    }

    fn long(region: u64) -> Self {
        let limits = LoadLimits {
            slot_count: 1 << 10,
            ..limits()
        };
        Self::of(LONG, region, limits)
    }

    fn of(blocks: u64, region: u64, limits: LoadLimits) -> Self {
        let layout = Layout {
            units: crate::failover::records::FIRST_SLOT_UNIT + region,
            slots: 0,
            slot_units: 0,
            entries: 0,
        };
        let base = (0..blocks as usize).map(|slot| owner(slot, &[(8 * slot as u64, 1)]));
        Self {
            layout,
            base: base.collect(),
            blocks,
            limits,
        }
    }

    fn command(&self, first: u64) -> Vec<Box<[u8; UNIT_LEN]>> {
        self.command_of(first, |at| remove(&self.base[at as usize], Cause::Evict))
    }

    /// The blocks of one command from LSN `first`: the block at distance `at` holds `record(at)` as sequence `at`.
    fn command_of(&self, first: u64, record: impl Fn(u64) -> Record) -> Vec<Box<[u8; UNIT_LEN]>> {
        let blocks = (0..self.blocks)
            .map(|at| packed_in(first, block(first + at), [(at, &record(at))]).remove(0));
        blocks.collect()
    }

    fn replay(
        &self,
        own: Suffix,
        read: impl FnMut(u64, &mut [u8; UNIT_LEN]) -> bool,
    ) -> SuffixLoad {
        let reader = (Crc32c::detect(), shard(), SESSION);
        let bounds = (&self.layout, &self.limits);
        replay(reader, bounds, self.base.clone(), own.start, &[own], read).unwrap()
    }
}

#[test]
fn a_torn_command_of_two_to_64_blocks_is_the_tail_at_every_landing_in_a_first_lap_and_in_a_turned_one()
 {
    const J: u64 = 128;
    let commands = Commands::new(J);
    let base = &commands.base;
    let mut replays = 0;
    for first in [0, J] {
        let blocks = commands.command(first);
        let under: Vec<Box<[u8; UNIT_LEN]>> = match first {
            0 => vec![Box::new([0; UNIT_LEN]); COMMAND as usize],
            _ => commands.command(0),
        };
        for n in 2..=COMMAND as u32 {
            let low = |bits: u32| (1u128 << bits) - 1;
            let landings: Vec<u128> = match n {
                2..=8 => (0..low(n)).collect(),
                _ => (0..n)
                    .flat_map(|hole| {
                        let behind = low(n) & !low(hole + 1);
                        let last = 1u128 << (n - 1) & behind;
                        [behind, 0, behind & (low(n) / 3), last].map(|behind| low(hole) | behind)
                    })
                    .collect(),
            };
            for landed in landings {
                let hole = landed.trailing_ones();
                let behind = u64::from((landed >> (hole + 1)).count_ones());
                let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
                    let at = (lsn - first) as usize;
                    *unit = match landed >> at & 1 {
                        1 => *blocks[at],
                        _ => *under[at],
                    };
                    true
                };
                let own = suffix(first, first, first + u64::from(n));
                let load = commands.replay(own, read);
                replays += 1;
                let row = format!("a command of {n} blocks from LSN {first}, landed {landed:#x}");
                let at = first + u64::from(hole);
                assert_eq!(lsns(&load.report.tails), [at], "{row}");
                assert!(load.report.damage.is_empty() && load.installable(), "{row}");
                assert_eq!(load.report.excluded, ids(&base[..hole as usize]), "{row}");
                assert_eq!(load.entries, base[hole as usize..], "{row}");
                let counted: Vec<(u64, u64)> =
                    (behind > 0).then_some((at, behind)).into_iter().collect();
                assert_eq!(load.report.behind, counted, "{row}");
            }
        }
    }
    assert_eq!(
        replays,
        2 * (501 + 8176),
        "every landing of 2 to 8 blocks, and four landings behind each first hole of 9 to 64 blocks"
    );
}

#[test]
fn a_block_lost_in_a_completed_command_is_damage_under_a_later_command_and_the_tail_under_its_own_command_alone()
 {
    let commands = Commands::new(1 << 10);
    let base = &commands.base;
    let blocks = commands.command(0);
    let bystander = owner(0, &[(1001, 1)]);
    let other = packed(200, &[remove(&bystander, Cause::Evict)]).remove(0);
    let flipped = |at: usize| {
        let mut unit = blocks[at].clone();
        unit[UNIT_LEN / 2] ^= 0xFF;
        unit
    };
    let mut replays = 0;
    for n in 2..=COMMAND as usize {
        let later = packed_in(
            n as u64,
            block(n as u64),
            [(n as u64, &remove(&bystander, Cause::Evict))],
        );
        for lost in 0..n {
            let gone = [Box::new([0; UNIT_LEN]), flipped(lost), other.clone()];
            for (change, gone) in ["zeroed", "flipped", "a block of another LSN"]
                .iter()
                .zip(&gone)
            {
                for followed in [true, false] {
                    let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
                        *unit = match lsn as usize {
                            at if at == lost => **gone,
                            at if at == n => *later[0],
                            at => *blocks[at],
                        };
                        true
                    };
                    let end = n as u64 + u64::from(followed);
                    let load = commands.replay(suffix(0, 0, end), read);
                    replays += 1;
                    let row =
                        format!("{n} blocks, block {lost} {change}, a later command {followed}");
                    let ahead = ids(&base[..lost]);
                    if followed {
                        assert_eq!(lsns(&load.report.damage), [lost as u64], "{row}");
                        assert!(load.report.tails.is_empty() && !load.installable(), "{row}");
                        let mut excluded = ahead;
                        excluded.extend(ids(&base[lost + 1..n]));
                        excluded.push(identity_of(&bystander));
                        assert_eq!(load.report.excluded, excluded, "{row}");
                    } else {
                        assert_eq!(lsns(&load.report.tails), [lost as u64], "{row}");
                        assert!(load.report.damage.is_empty() && load.installable(), "{row}");
                        assert_eq!(load.report.excluded, ahead, "{row}");
                        assert_eq!(
                            load.entries,
                            base[lost..],
                            "the removals of the lost block and of the {} written blocks behind it are gone, {row}",
                            n - 1 - lost
                        );
                        let behind = (n - 1 - lost) as u64;
                        let counted: Vec<(u64, u64)> = (behind > 0)
                            .then_some((lost as u64, behind))
                            .into_iter()
                            .collect();
                        assert_eq!(load.report.behind, counted, "{row}");
                    }
                }
            }
        }
    }
    assert_eq!(
        replays,
        6 * 2079,
        "each block of each command, three changes, with and without a later command"
    );
}

type Units<'a> = &'a [Box<[u8; UNIT_LEN]>];

impl Commands {
    fn landing(
        &self,
        first: u64,
        (blocks, under): (Units, Units),
        landed: &dyn Fn(u64) -> bool,
    ) -> SuffixLoad {
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            let at = lsn - first;
            *unit = match landed(at) {
                true => *blocks[at as usize],
                false => *under[at as usize],
            };
            true
        };
        self.replay(suffix(first, first, first + self.blocks), read)
    }

    /// A torn [`command`](Self::command) reads as the tail at its lowest missing block: the removals below it apply,
    /// the entries from that block on stay, and `behind` counts the landed blocks above it. A whole command applies
    /// every removal.
    fn reads_torn(&self, first: u64, landed: &dyn Fn(u64) -> bool, load: &SuffixLoad, row: &str) {
        let base = &self.base;
        assert!(load.report.damage.is_empty() && load.installable(), "{row}");
        assert!(load.report.dropped.is_empty(), "{row}");
        let Some(hole) = (0..self.blocks).find(|&at| !landed(at)) else {
            assert!(
                load.report.tails.is_empty() && load.report.behind.is_empty(),
                "{row}"
            );
            assert_eq!(load.report.excluded, ids(base), "{row}");
            assert_eq!(load.entries, Vec::new(), "{row}");
            return;
        };
        let behind = (hole + 1..self.blocks).filter(|&at| landed(at)).count() as u64;
        assert_eq!(lsns(&load.report.tails), [first + hole], "{row}");
        assert_eq!(load.report.excluded, ids(&base[..hole as usize]), "{row}");
        assert_eq!(load.entries, base[hole as usize..], "{row}");
        let counted: Vec<(u64, u64)> = (behind > 0)
            .then_some((first + hole, behind))
            .into_iter()
            .collect();
        assert_eq!(load.report.behind, counted, "{row}");
    }
}

fn zeros(blocks: u64) -> Vec<Box<[u8; UNIT_LEN]>> {
    vec![Box::new([0; UNIT_LEN]); blocks as usize]
}

const EDGES: [u64; 11] = [0, 1, 63, 64, 65, 127, 128, 191, 192, 254, 255];

#[test]
fn a_command_of_256_blocks_reads_whole_and_reads_as_the_tail_at_its_lowest_missing_block_under_each_loss_and_tear()
 {
    let commands = Commands::long(1 << 10);
    let (blocks, under) = (commands.command(0), zeros(LONG));
    let mut replays = 0;
    let mut reads = |landed: &dyn Fn(u64) -> bool, row: String| {
        let load = commands.landing(0, (&blocks, &under), landed);
        commands.reads_torn(0, landed, &load, &row);
        replays += 1;
    };
    reads(&|_| true, "the command landed whole".to_owned());
    for lost in 0..LONG {
        reads(&|at| at != lost, format!("block {lost} alone is missing"));
    }
    for (place, &one) in EDGES.iter().enumerate() {
        for &other in &EDGES[place + 1..] {
            let landed = |at: u64| at != one && at != other;
            reads(&landed, format!("blocks {one} and {other} are missing"));
        }
    }
    for quarters in 0..16u64 {
        for torn in 0..4u64 {
            for kept in [0, 1, 31, 63] {
                let landed = |at: u64| {
                    let quarter = at / COMMAND;
                    quarters >> quarter & 1 == 1 && (quarter != torn || at % COMMAND < kept)
                };
                let row = format!(
                    "the quarters {quarters:#06b} landed, quarter {torn} torn behind {kept} blocks"
                );
                reads(&landed, row);
            }
        }
    }
    for seed in 0..256 {
        let mut draw = SplitMix64::new(seed);
        let words: [u64; 4] = std::array::from_fn(|_| draw.next_u64() | draw.next_u64());
        let whole = draw.below(LONG);
        let landed = |at: u64| at < whole || words[(at / 64) as usize] >> (at % 64) & 1 == 1;
        let row = format!("seed {seed}: {whole} blocks whole, then the blocks of {words:x?}");
        reads(&landed, row);
    }
    assert_eq!(
        replays,
        1 + 256 + 55 + 256 + 256,
        "whole, each single block, each pair of 11 places, each set of quarters with one torn, 256 seeded sets"
    );
}

#[test]
fn four_parts_of_64_blocks_that_land_in_each_of_their_24_orders_read_alike_behind_a_crash_after_each_landing()
 {
    let commands = Commands::long(1 << 10);
    let (blocks, under) = (commands.command(0), zeros(LONG));
    let places = || (0..4u64).flat_map(|a| (0..4u64).map(move |b| (a, b)));
    let orders: Vec<[u64; 4]> = places()
        .flat_map(|(a, b)| places().map(move |(c, d)| [a, b, c, d]))
        .filter(|order| order.iter().fold(0, |set, part| set | 1 << part) == 15)
        .collect();
    assert_eq!(orders.len(), 24);
    let mut sets = std::collections::BTreeSet::new();
    for order in &orders {
        for crash in 0..=4 {
            let set = order[..crash]
                .iter()
                .fold(0u64, |set, part| set | 1 << part);
            sets.insert(set);
            let landed = |at: u64| set >> (at / COMMAND) & 1 == 1;
            let load = commands.landing(0, (&blocks, &under), &landed);
            let row =
                format!("the parts land in the order {order:?}, the crash behind {crash} of them");
            commands.reads_torn(0, &landed, &load, &row);
        }
    }
    assert_eq!(
        sets.len(),
        16,
        "the crashes leave each set of the four parts"
    );
}

#[test]
fn an_insert_an_eviction_and_an_invalidation_in_a_landed_part_behind_a_missing_part_name_no_change()
{
    let commands = Commands::long(1 << 10);
    let base = &commands.base;
    let fresh = owner(300, &[(2400, 1)]);
    let (insert, evict, invalidate) = (2 * COMMAND, 2 * COMMAND + 1, 2 * COMMAND + 2);
    let record = |at: u64| match at {
        at if at == insert => Record::Insert(fresh.clone()),
        at if at == invalidate => remove(&base[at as usize], Cause::Invalidate),
        at => remove(&base[at as usize], Cause::Evict),
    };
    let (blocks, under) = (commands.command_of(0, record), zeros(LONG));
    let (x, v) = (&base[evict as usize], &base[invalidate as usize]);
    for last in [false, true] {
        let landed = |at: u64| match at / COMMAND {
            0 | 2 => true,
            3 => last,
            _ => false,
        };
        let load = commands.landing(0, (&blocks, &under), &landed);
        let row =
            format!("the second part is missing and the third landed; the fourth landed: {last}");
        assert_eq!(lsns(&load.report.tails), [COMMAND], "{row}");
        assert!(load.report.damage.is_empty() && load.installable(), "{row}");
        assert_eq!(
            load.report.excluded,
            ids(&base[..COMMAND as usize]),
            "the eviction of X and the invalidation of V behind the hole name no removal, {row}"
        );
        assert!(
            load.report.dropped.is_empty(),
            "the insert behind the hole is no dropped insert, {row}"
        );
        assert_eq!(load.entries, base[COMMAND as usize..], "{row}");
        assert!(
            load.entries.contains(x) && load.entries.contains(v),
            "{row}"
        );
        assert!(!load.entries.contains(&fresh), "{row}");
        let behind = COMMAND * (1 + u64::from(last));
        assert_eq!(load.report.behind, [(COMMAND, behind)], "{row}");
    }
    let whole = commands.landing(0, (&blocks, &under), &|_| true);
    let mut removed = ids(&base[..insert as usize]);
    removed.extend(ids(&base[insert as usize + 1..]));
    assert_eq!(
        whole.report.excluded, removed,
        "the command landed whole: its eviction of X and its invalidation of V apply"
    );
    assert_eq!(whole.entries, vec![base[insert as usize].clone(), fresh]);
    assert!(whole.report.tails.is_empty() && whole.installable());
}

#[test]
fn a_hole_in_a_command_of_256_blocks_is_damage_below_the_certified_end_and_under_a_block_of_the_next_command()
 {
    let commands = Commands::long(1 << 10);
    let base = &commands.base;
    let blocks = commands.command(0);
    let bystander = owner(300, &[(2400, 1)]);
    let gone = remove(&bystander, Cause::Evict);
    let next: Vec<Box<[u8; UNIT_LEN]>> = (LONG..LONG + 2)
        .map(|lsn| packed_in(LONG, block(lsn), [(lsn, &gone)]).remove(0))
        .collect();
    for lost in 0..LONG {
        for stands in 0..4u64 {
            let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
                let later = lsn.checked_sub(LONG);
                *unit = match later {
                    _ if lsn == lost => [0; UNIT_LEN],
                    None => *blocks[lsn as usize],
                    Some(at) if stands >> at & 1 == 1 => *next[at as usize],
                    Some(_) => [0; UNIT_LEN],
                };
                true
            };
            let load = commands.replay(suffix(0, 0, LONG + 2), read);
            let row = format!("block {lost} lost, the next command's blocks {stands:#04b} stand");
            let ahead = ids(&base[..lost as usize]);
            if stands == 0 {
                assert_eq!(lsns(&load.report.tails), [lost], "{row}");
                assert!(load.report.damage.is_empty() && load.installable(), "{row}");
                assert_eq!(load.report.excluded, ahead, "{row}");
                continue;
            }
            assert_eq!(lsns(&load.report.damage), [lost], "{row}");
            assert!(load.report.tails.is_empty() && !load.installable(), "{row}");
            let mut excluded = ahead;
            excluded.extend(ids(&base[lost as usize + 1..]));
            excluded.extend(vec![identity_of(&bystander); stands.count_ones() as usize]);
            assert_eq!(load.report.excluded, excluded, "{row}");
        }
    }
    for lost in EDGES {
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = match lsn == lost {
                true => [0; UNIT_LEN],
                false => *blocks[lsn as usize],
            };
            true
        };
        let below = commands.replay(suffix(0, lost + 1, LONG), read);
        assert_eq!(
            lsns(&below.report.damage),
            [lost],
            "the certified end lies above the hole"
        );
        assert!(below.report.tails.is_empty() && !below.installable());
        let at_the_end = commands.replay(suffix(0, lost, LONG), read);
        assert_eq!(
            lsns(&at_the_end.report.tails),
            [lost],
            "the certified end is the hole"
        );
        assert!(at_the_end.installable());
    }
}

#[test]
fn a_block_of_a_command_of_256_blocks_that_cannot_be_read_stands_unread_and_holds_the_load_at_the_hole_and_behind_it()
 {
    let commands = Commands::long(1 << 10);
    let base = &commands.base;
    let blocks = commands.command(0);
    for failed in EDGES {
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = *blocks[lsn as usize];
            lsn != failed
        };
        let load = commands.replay(suffix(0, 0, LONG), read);
        let row = format!("every block landed and the read of block {failed} fails");
        assert_eq!(load.report.unread, [failed], "{row}");
        assert_eq!(
            (load.report.missed, load.report.first_missed),
            (1, Some(failed)),
            "{row}"
        );
        assert!(
            !load.installable(),
            "a block that cannot be read holds the load, {row}"
        );
        assert!(load.report.damage.is_empty(), "{row}");
        assert_eq!(load.report.excluded, ids(&base[..failed as usize]), "{row}");
    }
    for failed in [2 * COMMAND, 3 * COMMAND - 1, 3 * COMMAND, LONG - 1] {
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = match lsn / COMMAND {
                1 => [0; UNIT_LEN],
                _ => *blocks[lsn as usize],
            };
            lsn != failed
        };
        let load = commands.replay(suffix(0, 0, LONG), read);
        let row = format!("the second part never landed and the read of block {failed} fails");
        assert_eq!(lsns(&load.report.tails), [COMMAND], "{row}");
        assert_eq!(load.report.unread, [failed], "{row}");
        assert!(
            !load.installable(),
            "a block behind the hole that cannot be read holds the load, {row}"
        );
        assert_eq!(load.report.behind, [(COMMAND, 2 * COMMAND - 1)], "{row}");
        assert_eq!(
            load.report.excluded,
            ids(&base[..COMMAND as usize]),
            "{row}"
        );
    }
}

#[test]
fn the_257th_block_of_a_run_names_a_later_command_under_each_distance_its_byte_states() {
    let commands = Commands::long(1 << 10);
    let gone = remove(&owner(300, &[(2400, 1)]), Cause::Evict);
    let landed = |stood: u64, unit: &[u8; UNIT_LEN], end: u64| {
        let read = |lsn: u64, read: &mut [u8; UNIT_LEN]| {
            *read = match lsn == stood {
                true => *unit,
                false => [0; UNIT_LEN],
            };
            true
        };
        commands.replay(suffix(0, 0, end), read)
    };
    for distance in 0..LONG {
        let last = packed_in(LONG - distance, block(LONG), [(LONG, &gone)]).remove(0);
        let load = landed(LONG, &last, LONG + 1);
        let row = format!("block 256 of a run from LSN 0 states the distance {distance}");
        assert_eq!(lsns(&load.report.damage), [0], "{row}");
        assert!(load.report.tails.is_empty() && !load.installable(), "{row}");
    }
    let last = packed_in(0, block(LONG - 1), [(LONG - 1, &gone)]).remove(0);
    let load = landed(LONG - 1, &last, LONG);
    assert_eq!(
        lsns(&load.report.tails),
        [0],
        "block 255 names the command of the hole at the distance 255"
    );
    assert_eq!(load.report.behind, [(0, 1)]);
    assert!(load.report.damage.is_empty() && load.installable());
}

#[test]
fn a_command_of_256_blocks_reads_alike_in_a_turned_lap_and_the_next_lap_s_first_block_makes_its_hole_damage()
 {
    const J: u64 = 2 * LONG;
    let commands = Commands::long(J);
    let (blocks, under) = (commands.command(J), commands.command(0));
    for seed in 0..64 {
        let mut draw = SplitMix64::new(seed);
        let words: [u64; 4] = std::array::from_fn(|_| draw.next_u64() | draw.next_u64());
        let quarters = draw.below(16);
        let whole = draw.below(LONG);
        let landed = |at: u64| match seed % 2 {
            0 => quarters >> (at / COMMAND) & 1 == 1,
            _ => at < whole || words[(at / 64) as usize] >> (at % 64) & 1 == 1,
        };
        let load = commands.landing(J, (&blocks, &under), &landed);
        let row = format!("seed {seed}: a command from LSN {J} over the blocks of the lap before");
        commands.reads_torn(J, &landed, &load, &row);
    }

    let first = J - LONG;
    let last = commands.command(first);
    let gone = remove(&owner(300, &[(2400, 1)]), Cause::Evict);
    let next = packed_in(J, block(J), [(LONG, &gone)]).remove(0);
    for lost in EDGES {
        for followed in [true, false] {
            let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
                *unit = match lsn {
                    lsn if lsn == first + lost => [0; UNIT_LEN],
                    J if followed => *next,
                    J => *under[0],
                    lsn => *last[(lsn - first) as usize],
                };
                true
            };
            let load = commands.replay(suffix(first, first, J + 1), read);
            let row = format!(
                "block {lost} of the lap's last command lost, the next lap's first block {followed}"
            );
            let (damage, tails) = match followed {
                true => (vec![first + lost], vec![]),
                false => (vec![], vec![first + lost]),
            };
            assert_eq!(lsns(&load.report.damage), damage, "{row}");
            assert_eq!(lsns(&load.report.tails), tails, "{row}");
            assert_eq!(load.installable(), !followed, "{row}");
        }
    }

    let hole = J - 2;
    for (distance, damaged) in [
        (3, true),
        (4, true),
        (5, false),
        (10, false),
        (63, false),
        (64, false),
        (255, false),
    ] {
        let behind = packed_in(J + 3 - distance, block(J + 3), [(LONG, &gone)]).remove(0);
        let read = |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = match lsn {
                lsn if lsn == J + 3 => *behind,
                lsn if lsn >= hole => [0; UNIT_LEN],
                lsn => *last[(lsn - first) as usize],
            };
            true
        };
        let load = commands.replay(suffix(first, first, J + 4), read);
        let row = format!(
            "a hole at LSN {hole} and block {} behind it, which names LSN {}",
            J + 3,
            J + 3 - distance
        );
        assert_eq!(
            !load.report.damage.is_empty(),
            damaged,
            "a block classes the hole by the start it names, in either lap: {row}"
        );
        assert_eq!(load.installable(), !damaged, "{row}");
        let (damage, tails) = match damaged {
            true => (vec![hole], vec![]),
            false => (vec![], vec![hole]),
        };
        assert_eq!(
            (lsns(&load.report.damage), lsns(&load.report.tails)),
            (damage, tails),
            "{row}"
        );
    }
}

#[test]
fn a_part_of_a_failed_command_of_256_blocks_behind_a_shorter_retry_leaves_the_next_command_s_hole_the_tail()
 {
    let commands = Commands::long(1 << 10);
    let base = &commands.base;
    let long = commands.command(0);
    let from = |start: u64| -> Vec<Box<[u8; UNIT_LEN]>> {
        (start..start + COMMAND)
            .map(|lsn| renamed(block(lsn), start, &long[lsn as usize][..]))
            .collect()
    };
    let (next, later) = (from(COMMAND), from(2 * COMMAND));
    let (long, next, later) = (&long, &next, &later);
    let medium = |hole: Option<u64>, late: bool| {
        move |lsn: u64, unit: &mut [u8; UNIT_LEN]| {
            *unit = match lsn / COMMAND {
                _ if hole == Some(lsn) => [0; UNIT_LEN],
                0 => *long[lsn as usize],
                1 => *next[(lsn - COMMAND) as usize],
                2 if late => *long[lsn as usize],
                2 => *later[(lsn - 2 * COMMAND) as usize],
                _ => [0; UNIT_LEN],
            };
            true
        }
    };
    for hole in [COMMAND, COMMAND + 6, 2 * COMMAND - 1] {
        let load = commands.replay(suffix(0, 0, LONG), medium(Some(hole), true));
        let row = format!(
            "the failed command's third part stands behind the retry of 64 blocks and the next command, torn at {hole}"
        );
        assert_eq!(lsns(&load.report.tails), [hole], "{row}");
        assert!(load.report.damage.is_empty() && load.installable(), "{row}");
        assert_eq!(load.report.excluded, ids(&base[..hole as usize]), "{row}");
        assert_eq!(load.entries, base[hole as usize..], "{row}");
        let behind = 2 * COMMAND - 1 - hole + COMMAND;
        assert_eq!(load.report.behind, [(hole, behind)], "{row}");

        let control = commands.replay(suffix(0, 0, LONG), medium(Some(hole), false));
        assert_eq!(
            lsns(&control.report.damage),
            [hole],
            "blocks of a command that started at LSN 128 stand behind the hole at {hole}"
        );
        assert!(control.report.tails.is_empty() && !control.installable());
    }
    let whole = commands.replay(suffix(0, 0, LONG), medium(None, true));
    assert_eq!(
        lsns(&whole.report.tails),
        [3 * COMMAND],
        "the next command landed whole"
    );
    assert_eq!(
        whole.report.excluded,
        ids(&base[..3 * COMMAND as usize]),
        "the failed command's part holds the records of its LSNs, which apply in LSN order"
    );
    assert!(whole.report.behind.is_empty() && whole.installable());
}

#[test]
fn a_successor_reads_a_torn_command_of_256_blocks_as_its_tail_and_the_start_behind_it_reads_the_landed_part_for_its_removals()
 {
    let (first, second) = (SESSION - 2, SESSION);
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    let x = of(first, owner(0, &[(2, 1)]));
    let w = of(first, owner(1, &[(4, 1)]));
    let record = |at: u64| match at {
        0 => Record::Insert(w.clone()),
        at if at == 2 * COMMAND => remove(&x, Cause::Evict),
        at => remove(
            &of(first, owner(8 + at as usize, &[(64 + 8 * at, 1)])),
            Cause::Evict,
        ),
    };
    let mut medium = Medium::default();
    for at in (0..COMMAND).chain(2 * COMMAND..3 * COMMAND) {
        let block = Block {
            session: first,
            ..block(at)
        };
        medium.write(at, packed_in(0, block, [(at, &record(at))]));
    }
    let a = Suffix {
        session: first,
        ..suffix(0, 0, LONG)
    };
    let base = std::slice::from_ref(&x);
    let at_b = medium.replay_all(base, &[a], |_| true);
    assert_eq!(
        at_b.entries,
        vec![x.clone(), w.clone()],
        "the successor keeps X, whose removal stands in the landed part behind the missing one"
    );
    assert!(at_b.installable() && !at_b.report.excluded.contains(&identity_of(&x)));
    assert_eq!(
        (lsns(&at_b.report.tails), &at_b.report.behind),
        (vec![COMMAND], &vec![(COMMAND, COMMAND)])
    );

    let read = Suffix {
        certified: COMMAND,
        ..a
    };
    let mut x2 = of(second, owner(2, &[(6, 1)]));
    (x2.key, x2.version) = (x.key, x.version + 1);
    let replaced = Record::Replace {
        old: identity_of(&x),
        cause: Cause::Evict,
        new: x2.clone(),
    };
    let at = |lsn: u64| Block {
        session: second,
        ..block(lsn)
    };
    medium.write(LONG, packed_at(at(LONG), [(0, &replaced)]));
    let gone = remove(&x2, Cause::Evict);
    medium.write(LONG + 1, packed_at(at(LONG + 1), [(1, &gone)]));
    let b = Suffix {
        session: second,
        ..suffix(LONG, LONG + 2, LONG + 2)
    };
    let mut issued = Vec::new();
    let at_c = medium.replay_all(base, &[read, b], |lsn| {
        issued.push(lsn);
        true
    });
    assert_eq!(
        at_c.entries,
        vec![w],
        "the third start reads the successor's records, which name X"
    );
    assert!(at_c.installable());
    let expected: Vec<u64> = (0..LONG).chain([LONG, LONG + 1]).collect();
    assert_eq!(
        issued, expected,
        "the third start reads the first suffix to its recorded end, the landed part behind its certified end \
         among it, and each block once"
    );
}

/// A lost owner's command of 16 blocks lands behind the preempt, whole or in part. The successor's load read the owner's
/// suffix to LSN 1 and certified that end. Ahead of the successor's own suffix in the record, a further start still reads
/// the owner's suffix past that end and takes what landed up to the first hole. Behind it each start reads each block
/// of the command once: its INSERTs change nothing, and its REMOVE of X, where its block landed, excludes X.
#[test]
fn a_displaced_owner_s_command_that_lands_behind_the_preempt_counts_for_its_removal_alone_behind_the_successor_s_suffix()
 {
    let (first, second) = (SESSION - 2, SESSION);
    let of = |session: u64, mut entry: CaptureEntry| {
        entry.session = session;
        entry
    };
    let x = of(first, owner(0, &[(2, 1)]));
    let base = std::slice::from_ref(&x);
    let made: Vec<_> = (1..=16_u64)
        .map(|lsn| of(first, owner(lsn as usize, &[(8 * lsn, 1)])))
        .collect();
    let a = Suffix {
        session: first,
        ..suffix(0, 1, 32)
    };
    let b = Suffix {
        session: second,
        ..suffix(32, 33, 40)
    };
    let y = of(second, owner(20, &[(400, 1)]));
    for landed in [
        0_u16,
        0b1,
        0b11,
        0b1111_1110,
        0b1000_0000_0000_0000,
        u16::MAX,
    ] {
        let ahead = remove(&of(first, owner(30, &[(500, 1)])), Cause::Evict);
        let mut medium = one_a_block_in(first, |lsn| lsn, &[(0, ahead)]);
        for (at, entry) in made
            .iter()
            .enumerate()
            .filter(|(at, _)| landed >> at & 1 == 1)
        {
            let lsn = 1 + at as u64;
            let record = match at {
                1 => remove(&x, Cause::Evict),
                _ => Record::Insert(entry.clone()),
            };
            let block = Block {
                session: first,
                ..block(lsn)
            };
            medium.write(lsn, packed_in(1, block, [(lsn, &record)]));
        }
        let own = Block {
            session: second,
            ..block(32)
        };
        medium.write(32, packed_at(own, [(0, &Record::Insert(y.clone()))]));

        let hole = landed.trailing_ones() as usize;
        let early = medium.replay_all(base, &[a], |_| true);
        let taken = (0..hole).filter(|at| *at != 1).map(|at| made[at].clone());
        let kept = base.iter().filter(|_| hole < 2).cloned();
        assert_eq!(
            early.entries,
            Vec::from_iter(kept.chain(taken)),
            "ahead of B's suffix, {landed:#018b}"
        );
        assert!(early.installable());

        let mut issued = Vec::new();
        let late = medium.replay_all(base, &[a, b], |lsn| {
            issued.push(lsn);
            true
        });
        let removed = landed >> 1 & 1 == 1;
        let live = base.iter().filter(|_| !removed).chain([&y]).cloned();
        assert_eq!(
            late.entries,
            Vec::from_iter(live),
            "behind B's suffix, {landed:#018b}"
        );
        assert!(late.installable() && late.report.excluded.len() == 1 + usize::from(removed));
        assert_eq!(
            issued,
            Vec::from_iter(0..40),
            "{landed:#018b}: each block of both suffixes once"
        );
    }
}

fn padded(lsn: u64, command: u64) -> Vec<Box<[u8; UNIT_LEN]>> {
    use super::delta_tests::pad_unit;
    let atomic = crate::storage::device::BlockWrite::Atomic;
    vec![pad_unit(atomic, block(lsn), lsn - command, |_| {})]
}

#[test]
fn a_pad_adds_no_record_and_the_records_on_both_sides_of_it_apply_and_an_empty_block_with_no_mark_is_damage()
 {
    use super::delta_tests::pad_unit;
    let x = owner(9, &[(72, 1)]);
    let [a, b, c] = [0, 1, 2].map(|slot| owner(slot, &[(8 * slot as u64, 1)]));
    let base = [x.clone()];
    let own = [suffix(0, 0, 70)];
    let mut medium = Medium::default();
    medium.write(0, packed_in(0, block(0), [(0, &Record::Insert(a.clone()))]));
    medium.write(1, padded(1, 0));
    medium.write(2, packed_in(2, block(2), [(1, &Record::Insert(b.clone()))]));
    medium.write(3, padded(3, 2));
    medium.write(4, padded(4, 2));
    medium.write(5, packed_in(5, block(5), [(2, &Record::Insert(c.clone()))]));
    let load = medium.replay_all(&base, &own, |_| true);
    assert_eq!(
        load.entries,
        [x.clone(), a.clone(), b.clone(), c.clone()],
        "the records of blocks 0, 2 and 5, in order, and none of a pad"
    );
    assert_eq!(lsns(&load.report.tails), [6]);
    assert!(load.report.damage.is_empty() && load.installable());
    assert!(load.report.excluded.is_empty() && load.report.dropped.is_empty());
    assert!(load.report.behind.is_empty());

    let atomic = crate::storage::device::BlockWrite::Atomic;
    let unmarked = pad_unit(atomic, block(1), 1, |payload| payload[..8].fill(0));
    medium.write(1, vec![unmarked]);
    let load = medium.replay_all(&base, &own, |_| true);
    assert_eq!(
        lsns(&load.report.damage),
        [1],
        "an empty block with no mark"
    );
    assert!(load.report.tails.is_empty() && !load.installable());
    assert_eq!(load.entries, [x, a]);
    assert_eq!(load.report.dropped, ids(&[b, c]));
}

#[test]
fn a_pad_behind_a_hole_classes_it_as_any_checked_block_does_and_a_pad_inside_an_open_record_is_damage()
 {
    let x = owner(9, &[(72, 1)]);
    let a = owner(0, &[(0, 1)]);
    let base = [x.clone()];
    let behind_a_hole = |command: u64| {
        let mut medium = Medium::default();
        medium.write(0, packed_in(0, block(0), [(0, &Record::Insert(a.clone()))]));
        medium.write(2, padded(2, command));
        medium
    };
    let later = behind_a_hole(2).replay_all(&base, &[suffix(0, 0, 70)], |_| true);
    assert_eq!(
        lsns(&later.report.damage),
        [1],
        "a pad that names a command above the hole shows a completed write of the hole's block"
    );
    assert!(later.report.tails.is_empty() && !later.installable());
    for command in [1, 0] {
        let own = behind_a_hole(command).replay_all(&base, &[suffix(0, 0, 70)], |_| true);
        assert_eq!(lsns(&own.report.tails), [1], "command {command}");
        assert_eq!(own.report.behind, [(1, 1)], "command {command}");
        assert!(
            own.report.damage.is_empty() && own.installable(),
            "{command}"
        );
        assert_eq!(own.entries, [x.clone(), a.clone()], "command {command}");
        let certified = behind_a_hole(command).replay_all(&base, &[suffix(0, 3, 70)], |_| true);
        assert_eq!(
            lsns(&certified.report.damage),
            [1],
            "below the certified end a pad behind the hole leaves it damage, command {command}"
        );
        assert!(!certified.installable());
    }

    let long = Record::Insert(wide(1, 100, 600));
    let spanning = packed_in(0, block(0), [(0, &long)]);
    assert_eq!(spanning.len(), 2, "premise: the insert spans two blocks");
    let mut medium = Medium::default();
    medium.write(0, spanning);
    let whole = medium.replay_all(&base, &[suffix(0, 0, 70)], |_| true);
    assert!(whole.installable() && whole.entries.len() == 2);
    medium.write(1, padded(1, 0));
    let cut = medium.replay_all(&base, &[suffix(0, 0, 70)], |_| true);
    assert_eq!(
        lsns(&cut.report.damage),
        [1],
        "a pad in the place of a record's second block"
    );
    assert!(!cut.installable());
    assert_eq!(cut.entries, [x]);
}

/// A block of one REMOVE of `gone` and one record of `kind` with an INSERT body, the last block of a suffix
/// behind one of an INSERT, at the header version `version`.
fn beside_a_later_kind(gone: &CaptureEntry, kind: u8, version: u32) -> Medium {
    let mut medium = Medium::default();
    medium.write(0, packed(0, &[Record::Insert(wide(0, 0, 1))]));
    let mut packer = Packer::default();
    let (code, body) = remove(gone, Cause::Invalidate).body().unwrap();
    push(&mut packer, 1, (code, &body));
    let (_, body) = Record::Insert(wide(2, 16, 1)).body().unwrap();
    push(&mut packer, 2, (kind, &body));
    packer.seal();
    let mut unit = seal(
        Crc32c::detect(),
        block(1),
        &packer.sealed.pop_front().unwrap(),
    );
    unit[8..12].copy_from_slice(&version.to_le_bytes());
    medium.units.insert(1, unit);
    medium
}

#[test]
fn a_block_that_holds_a_later_kind_is_damage_at_any_lsn_and_installs_nothing() {
    let gone = wide(1, 8, 1);
    for (kind, reads) in [(1, true), (9, false), (10, false), (0, false), (255, false)] {
        for certified in 0..=2 {
            let medium = beside_a_later_kind(&gone, kind, 3);
            let load = medium.replay(std::slice::from_ref(&gone), 0, &[suffix(0, certified, 2)]);
            assert_eq!(
                load.installable(),
                reads,
                "kind {kind} certified {certified}"
            );
            if !reads {
                let hole = Hole {
                    lsn: 1,
                    cause: BlockHole::Content,
                };
                assert_eq!(load.report.damage, vec![hole]);
                assert_eq!(load.report.damage_cause(), Some(LoadCause::Saved));
            }
        }
    }
}

#[test]
fn a_block_of_a_later_header_version_at_or_above_the_certified_end_is_the_tail_and_the_rest_installs()
 {
    let gone = wide(1, 8, 1);
    for certified in 0..=2 {
        let medium = beside_a_later_kind(&gone, 1, 5);
        let load = medium.replay(std::slice::from_ref(&gone), 0, &[suffix(0, certified, 2)]);
        assert_eq!(load.installable(), certified < 2, "certified {certified}");
        if certified < 2 {
            assert!(load.entries.contains(&gone), "the removed entry is back");
            assert_eq!(load.report.tails.len(), 1);
        }
    }
}

#[test]
fn a_journal_block_and_a_checkpoint_unit_state_record_header_version_3_in_both_encodings() {
    let crc = Crc32c::detect();
    let entry = wide(0, 0, 1);
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 1,
    };
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let mut packer = Packer::under(write);
        let (kind, body) = Record::Insert(entry.clone()).body().unwrap();
        push(&mut packer, 0, (kind, &body));
        packer.seal();
        let mut journal = Box::new([0; UNIT_LEN]);
        let payload = packer.sealed.pop_front().unwrap();
        seal_under(crc, write, block(0), &payload, &mut journal);
        let members = std::slice::from_ref(&entry);
        let counted = (members, Counted::of(members));
        let mut units =
            encode_counted((crc, write), checkpoint, counted, 2, &mut Vec::new()).unwrap();
        units.push(journal);
        let versions: Vec<[u8; 4]> = (units.iter())
            .map(|unit| unit[8..12].try_into().unwrap())
            .collect();
        assert_eq!(versions, [[3, 0, 0, 0]; 3], "{write:?}");
    }
}

fn placed_beside_a_removal(x: &CaptureEntry, member: &CaptureEntry, place: u64) -> Medium {
    let mut packer = Packer::default();
    push(&mut packer, 0, (4, &placed_body(member, place)));
    let (kind, body) = remove(x, Cause::Invalidate).body().unwrap();
    push(&mut packer, 1, (kind, &body));
    packer.seal();
    let payload = packer.sealed.pop_front().unwrap();
    let mut medium = Medium::default();
    let unit = seal(Crc32c::detect(), block(10), &payload);
    medium.units.insert(10, unit);
    medium
}

#[test]
fn a_removal_in_a_block_beside_an_insert_with_a_place_excludes_its_entry() {
    let (x, member) = (wide(0, 0, 1), placed(3, 24));
    let medium = placed_beside_a_removal(&x, &member, TAIL_UNIT);
    let load = medium.replay(std::slice::from_ref(&x), 10, &[suffix(10, 10, 11)]);
    assert_eq!(load.report.excluded, ids(std::slice::from_ref(&x)));
    assert_eq!(load.entries, vec![member]);
    assert!(load.report.tails.is_empty() && load.report.damage.is_empty());
    assert!(load.installable());
}

#[test]
fn negative_control_a_reader_of_kinds_1_to_3_misses_the_removal_and_names_the_block_as_damage() {
    let (x, member) = (wide(0, 0, 1), placed(3, 24));
    let medium = placed_beside_a_removal(&x, &member, TAIL_UNIT);
    KINDS_READ.with(|kinds| kinds.set(3));
    let load = medium.replay(std::slice::from_ref(&x), 10, &[suffix(10, 10, 11)]);
    KINDS_READ.with(|kinds| kinds.set(8));
    assert_eq!(load.entries, vec![x]);
    assert!(load.report.excluded.is_empty());
    assert_eq!(
        (load.report.tails.len(), lsns(&load.report.damage)),
        (0, vec![10])
    );
    assert!(!load.installable(), "a load with damage installs nothing");
}

#[test]
fn an_insert_whose_place_lies_outside_the_payload_is_no_live_entry_and_its_block_s_removal_applies()
{
    let (x, member) = (wide(0, 0, 1), placed(3, 24));
    let medium = placed_beside_a_removal(&x, &member, limits().payload_end);
    let load = medium.replay(std::slice::from_ref(&x), 10, &[suffix(10, 10, 11)]);
    assert_eq!(load.report.excluded, ids(std::slice::from_ref(&x)));
    assert_eq!(load.entries, vec![]);
    assert_eq!(lsns(&load.report.damage), vec![10]);
}

fn bodies(lsn: u64, seq: u64, bodies: &[(u8, Vec<u8>)]) -> Box<[u8; UNIT_LEN]> {
    let mut packer = Packer::default();
    for (seq, (kind, body)) in (seq..).zip(bodies) {
        push(&mut packer, seq, (*kind, body));
    }
    packer.seal();
    seal(
        Crc32c::detect(),
        block(lsn),
        &packer.sealed.pop_front().unwrap(),
    )
}

fn places_with(member: &CaptureEntry, unit: u64) -> ReadPlaces {
    let places = ReadPlaces::new(limits().slot_count);
    places.row(member.allocation, TailPlace::new(unit).unwrap());
    places
}

fn unit_of(places: &ReadPlaces, member: &CaptureEntry) -> Option<u64> {
    places.of(&identity_of(member)).map(TailPlace::unit)
}

#[test]
fn a_move_that_matches_no_live_member_is_skipped_alone_and_the_removal_behind_it_applies() {
    let (x, member) = (wide(0, 0, 1), placed(3, 24));
    let (_, gone) = remove(&x, Cause::Invalidate).body().unwrap();
    let moves = [
        (6, move_body(&member, TAIL_UNIT + 1, TAIL_UNIT + 2)),
        (6, move_body(&placed(9, 72), TAIL_UNIT, TAIL_UNIT + 2)),
        (2, gone),
        (6, move_body(&member, TAIL_UNIT, TAIL_UNIT + 5)),
    ];
    let mut medium = Medium::default();
    medium.units.insert(10, bodies(10, 0, &moves));
    let read = || {
        let places = places_with(&member, TAIL_UNIT);
        let (_, report, ..) = medium.patched(10, &[suffix(10, 11, 11)], Some(&places));
        (unit_of(&places, &member), report)
    };
    let (unit, report) = read();
    assert_eq!(report.excluded, ids(std::slice::from_ref(&x)));
    assert!(report.installable() && report.tails.is_empty());
    assert_eq!(unit, Some(TAIL_UNIT + 5));

    KINDS_READ.with(|kinds| kinds.set(3));
    let (unit, report) = read();
    KINDS_READ.with(|kinds| kinds.set(8));
    assert_eq!(lsns(&report.damage), [10], "a reader without the kind");
    assert!(report.excluded.is_empty(), "it misses the removal");
    assert_eq!(unit, Some(TAIL_UNIT));
}

#[test]
fn the_last_move_of_a_whole_identity_gives_its_unit_and_an_insert_s_member_leaves_only_the_unit_it_has()
 {
    let member = placed(3, 24);
    let of = |edit: fn(&mut CaptureEntry)| {
        let mut other = member.clone();
        edit(&mut other);
        (6, move_body(&other, 900, 901))
    };
    let shift = |from, to| (6, move_body(&member, from, to));
    let insert = || (4, placed_body(&member, 900));
    let rows = [
        (vec![shift(900, 901)], 901),
        (vec![shift(900, 901), shift(901, 902)], 902),
        (vec![shift(901, 902), shift(900, 901)], 901),
        (vec![shift(900, 901), shift(900, 902)], 902),
        (vec![shift(899, 900), shift(900, 901)], 901),
        (vec![shift(900, 901), shift(900, 901)], 901),
        (vec![shift(900, 901), shift(901, 900)], 900),
        (vec![shift(900, 900)], 900),
        (vec![of(|entry| entry.key[31] ^= 1)], 900),
        (vec![of(|entry| entry.version += 1)], 900),
        (vec![of(|entry| entry.session -= 1)], 900),
        (vec![of(|entry| entry.allocation += 1)], 900),
        (vec![insert(), shift(900, 901)], 901),
        (vec![shift(900, 901), insert()], 900),
        (vec![shift(900, 901), insert(), shift(900, 902)], 902),
        (vec![insert(), shift(901, 902)], 900),
        (vec![insert(), shift(900, 901), shift(900, 902)], 901),
    ];
    for (at, (parts, expected)) in rows.iter().enumerate() {
        let mut medium = Medium::default();
        medium.units.insert(0, bodies(0, 0, parts));
        let places = places_with(&member, 900);
        let (_, report, ..) = medium.patched(0, &[suffix(0, 1, 1)], Some(&places));
        assert!(report.installable(), "row {at}");
        assert_eq!(unit_of(&places, &member), Some(*expected), "row {at}");
    }
}

#[test]
fn a_move_behind_its_suffix_s_first_hole_or_to_a_unit_outside_the_payload_moves_no_member() {
    let member = placed(3, 24);
    let shift = |from, to| [(6, move_body(&member, from, to))];
    let mut medium = Medium::default();
    medium.units.insert(0, bodies(0, 0, &shift(900, 901)));
    medium.units.insert(2, bodies(2, 1, &shift(901, 902)));
    let places = places_with(&member, 900);
    let (_, report, ..) = medium.patched(0, &[suffix(0, 1, 3)], Some(&places));
    assert_eq!(unit_of(&places, &member), Some(901));
    let holes = [&report.damage[..], &report.tails[..]].concat();
    assert_eq!(lsns(&holes), [1]);

    let outside = shift(900, limits().payload_end);
    medium.units.insert(0, bodies(0, 0, &outside));
    let places = places_with(&member, 900);
    let (_, report, ..) = medium.patched(0, &[suffix(0, 1, 1)], Some(&places));
    assert_eq!((lsns(&report.damage), report.limited), (vec![0], vec![0]));
    assert_eq!(unit_of(&places, &member), Some(900));
}

fn folded(units: &[Box<[u8; UNIT_LEN]>], windows: &[usize], places: &ReadPlaces) -> SuffixReport {
    let tails = true;
    let limits = LoadLimits { tails, ..limits() };
    folded_in(&limits, units, windows, places).1
}

fn folded_in(
    limits: &LoadLimits,
    units: &[Box<[u8; UNIT_LEN]>],
    windows: &[usize],
    places: &ReadPlaces,
) -> (usize, SuffixReport) {
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let end = units.len() as u64;
    let seal = (Crc32c::detect(), BlockWrite::Atomic);
    let ancestry = [suffix(0, end, end)];
    let fold = Fold::new(seal, (shard(), SESSION), (&layout, limits), (0, &ancestry));
    let (mut fold, mut at) = (fold.unwrap(), 0);
    for &count in windows {
        let read = units[at..at + count].iter();
        let mut bytes: Vec<u8> = read.flat_map(|unit| unit.iter().copied()).collect();
        fold.take(at as u64, count as u64, &mut bytes);
        at += count;
    }
    assert_eq!(at, units.len(), "premise: the windows cover the suffix");
    let (live, report, ..) = fold.finish();
    places.replayed(&live);
    (live.len(), report)
}

fn sealed(records: &[(u8, Vec<u8>)]) -> Vec<Box<[u8; UNIT_LEN]>> {
    let mut packer = Packer::default();
    for (seq, (kind, body)) in (0..).zip(records) {
        push(&mut packer, seq, (*kind, body));
    }
    packer.seal();
    let blocks = (0..).zip(packer.sealed.drain(..));
    blocks
        .map(|(lsn, payload)| seal(Crc32c::detect(), block(lsn), &payload))
        .collect()
}

#[test]
fn two_skipped_moves_and_a_removal_apply_alike_with_a_window_s_edge_inside_each_of_them() {
    let (x, member) = (wide(0, 0, 1), placed(3, 24));
    let (_, gone) = remove(&x, Cause::Invalidate).body().unwrap();
    let ends = [
        (6, move_body(&member, TAIL_UNIT + 1, TAIL_UNIT + 2)),
        (6, move_body(&placed(9, 72), TAIL_UNIT, TAIL_UNIT + 2)),
        (2, gone),
        (6, move_body(&member, TAIL_UNIT, TAIL_UNIT + 5)),
    ];
    let mut cut = [false; 4];
    for extents in 440..500 {
        let (kind, body) = Record::Insert(wide(5, 4_096, extents)).body().unwrap();
        let mut records = vec![(kind, body)];
        records.extend(ends.iter().cloned());
        let units = sealed(&records);
        if units.len() != 2 {
            continue;
        }
        let first = &units[1][UNIT_LEN - room()..];
        let seq = u64::from_le_bytes(first[14..22].try_into().unwrap());
        let index = first[22];
        if index == 0 || seq == 0 {
            continue;
        }
        cut[seq as usize - 1] = true;
        for windows in [&[1, 1][..], &[2]] {
            let places = places_with(&member, TAIL_UNIT);
            let report = folded(&units, windows, &places);
            assert!(report.installable(), "{extents} {windows:?}: {report:?}");
            assert_eq!(report.excluded, 1, "{extents} {windows:?}");
            let ended = Some(TAIL_UNIT + 5);
            assert_eq!(unit_of(&places, &member), ended, "{extents} {windows:?}");
        }
    }
    assert_eq!(cut, [true; 4], "an edge inside each of the four records");
}

#[test]
fn drawn_histories_leave_each_member_at_the_unit_that_a_list_of_its_changes_gives() {
    let mut rng = SplitMix64::new(0x0006_D07E);
    let (mut moved, mut kept) = (0, 0);
    for history in 0..400 {
        let mut members: Vec<(CaptureEntry, Option<u64>, bool)> = Vec::new();
        for slot in 0..8 {
            let unit = 900 + rng.below(5);
            members.push((placed(slot, 8 * slot as u64), Some(unit), true));
        }
        let rows: Vec<(CaptureEntry, u64)> = (members.iter())
            .map(|(entry, unit, _)| (entry.clone(), unit.unwrap()))
            .collect();
        let mut records = Vec::new();
        for _ in 0..40 {
            let at = rng.below(members.len() as u64) as usize;
            let (from, to) = (900 + rng.below(5), 900 + rng.below(5));
            match rng.below(8) {
                0 if members.len() < 40 => {
                    let slot = members.len();
                    let new = placed(slot, 8 * slot as u64);
                    records.push((4, placed_body(&new, to)));
                    members.push((new, Some(to), false));
                }
                1 => {
                    let (entry, unit, _) = &mut members[at];
                    records.push((2, remove(entry, Cause::Evict).body().unwrap().1));
                    *unit = None;
                }
                _ => {
                    let (entry, unit, row) = &mut members[at];
                    records.push((6, move_body(entry, from, to)));
                    if unit.is_some() && (*row || *unit == Some(from)) {
                        *unit = Some(to);
                        moved += 1;
                        kept += usize::from(*row);
                    }
                }
            }
        }
        let units = sealed(&records);
        let places = ReadPlaces::new(limits().slot_count);
        for (entry, unit) in &rows {
            places.row(entry.allocation, TailPlace::new(*unit).unwrap());
        }
        let report = folded(&units, &vec![1; units.len()], &places);
        assert!(report.installable(), "history {history}: {report:?}");
        for (entry, unit, _) in members.iter().filter(|member| member.1.is_some()) {
            let slot = entry.slot();
            assert_eq!(unit_of(&places, entry), *unit, "{history}: slot {slot}");
        }
    }
    assert!(moved > 1_000 && kept > 400, "premise: {moved} {kept}");
}

#[test]
fn one_node_a_moved_member_fills_the_bound_and_one_member_more_is_refused_with_no_entry() {
    const BLOCKS: usize = 2_010;
    const SLOTS: usize = 2_048;
    let limits = LoadLimits {
        slot_count: SLOTS,
        n_max: SLOTS,
        extents: 1,
        tails: true,
        ..limits()
    };
    // The bound in bytes, worked by hand: 48 an extent up to 2^18 of them, 348 a slot's INSERT, and 152 an identity
    // that a REMOVE or a MOVE names. The INSERT of the log takes 300.
    let pool = 48 * (1 << 18) + SLOTS * (348 + 152);
    let fill = (pool - 300) / 152;
    let of = |at: usize| CaptureEntry {
        version: 100 + at as u64,
        ..placed(3, 24)
    };
    let shift = |at, to| (6, move_body(&of(at), 900, to));
    let gone = |at| (2, remove(&of(at), Cause::Evict).body().unwrap().1);
    let read = |ends: &[(u8, Vec<u8>)]| {
        let mut records = vec![Record::Insert(wide(5, 4_096, 1)).body().unwrap()];
        records.extend((0..fill).map(|at| shift(at, 901)));
        records.extend(ends.iter().cloned());
        let further = (0..).map(|at| shift(at % 3, 902 + at as u64 % 50));
        records.extend(further.take(BLOCKS * 45 - 60 - records.len()));
        let units = sealed(&records);
        assert_eq!(units.len(), BLOCKS - 1, "premise: one count of blocks");
        let places = ReadPlaces::new(SLOTS);
        folded_in(&limits, &units, &vec![1; units.len()], &places)
    };
    for (what, ends) in [
        ("further moves of the same members", vec![]),
        ("removals of moved members", vec![gone(7), gone(8), gone(9)]),
    ] {
        let (live, report) = read(&ends);
        assert!(report.installable() && live == 1, "{what}: {report:?}");
    }
    for (what, ends) in [
        ("a move of one member more", vec![shift(fill, 901)]),
        ("a removal of one more", vec![gone(fill)]),
    ] {
        let (live, report) = read(&ends);
        assert!(report.crowded.is_some(), "{what}: {report:?}");
        assert!(!report.installable() && live == 0, "{what}");
    }
}
