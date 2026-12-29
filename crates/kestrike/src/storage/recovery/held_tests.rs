use std::collections::BTreeMap;

use super::capture::CaptureEntry;
use super::checkpoint::{Reread, SlotDecode, SlotLoad, encode, run};
use super::checkpoint_tests::{canonical, checkpoint, loaded, no_suffix, routing};
use super::delta::*;
use super::delta_replay::{Fate, PLANT, Plant, Seek};
use super::delta_replay_oracle::{Report, bytes, judged, oracle_patch};
use super::delta_tests::{SESSION, block, packed_at, packed_in, remove, wide};
use super::held::Bound;
use super::load_guard::LoadLimits;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::checkpoint::READ_LEN;
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::seeded::SplitMix64;

const BASE: usize = 12;
const SLOTS: usize = 40;
const READER: u64 = SESSION + 8;

type Image = Option<Vec<u8>>;

struct History {
    base: Vec<CaptureEntry>,
    first: Vec<Image>,
    second: Vec<Image>,
    ancestry: Vec<Suffix>,
    reads: Vec<(u64, u64)>,
    layout: Layout,
}

#[derive(Debug, Default)]
struct Reach {
    tails: usize,
    damage: usize,
    disputed: usize,
    excluded: usize,
    superseded: usize,
    withheld: usize,
    closed: usize,
}

fn limits() -> LoadLimits {
    LoadLimits {
        payload_end: 1 << 16,
        slot_count: SLOTS,
        n_max: SLOTS,
        extents: 700,
        ..super::checkpoint_tests::limits()
    }
}

struct Writer {
    rng: SplitMix64,
    serial: u32,
    standing: Vec<CaptureEntry>,
}

impl Writer {
    fn entry(&mut self, key: usize, slot: usize, session: u64) -> CaptureEntry {
        self.serial += 1;
        let extents = match self.rng.below(12) {
            0 => 300 + self.rng.below(300) as usize,
            1 => 2 + self.rng.below(9) as usize,
            _ => 1,
        };
        let start = match self.rng.below(5) {
            0 => 24 + self.rng.below(24),
            _ => 64 + 700 * u64::from(self.serial % 90),
        };
        let paired = self.rng.below(3) == 0;
        CaptureEntry {
            key: wide(key, 0, 1).key,
            allocation: (slot as u64) << 32 | u64::from(self.serial),
            session,
            version: u64::from(self.serial),
            deadline_ns: if paired { 9_000_000_000 } else { 0 },
            lifetime_ms: if paired { 9_000 } else { 0 },
            ..wide(slot, start, extents)
        }
    }

    fn fresh(&mut self, session: u64) -> CaptureEntry {
        let taken: Vec<usize> = self.standing.iter().map(CaptureEntry::slot).collect();
        let free: Vec<usize> = (0..SLOTS).filter(|slot| !taken.contains(slot)).collect();
        let slot = match free.is_empty() || self.rng.below(6) == 0 {
            true => self.rng.below(SLOTS as u64) as usize,
            false => free[self.rng.below(free.len() as u64) as usize],
        };
        let key = self.rng.below(30) as usize;
        let entry = self.entry(key, slot, session);
        self.standing.push(entry.clone());
        entry
    }

    fn leaves(&mut self) -> Option<CaptureEntry> {
        let count = self.standing.len() as u64;
        let at = (count > 0).then(|| self.rng.below(count) as usize)?;
        Some(self.standing.swap_remove(at))
    }

    fn record(&mut self, session: u64) -> Record {
        match self.rng.below(8) {
            0..3 => Record::Insert(self.fresh(session)),
            3..5 => match self.leaves() {
                Some(old) => remove(&old, Cause::Invalidate),
                None => Record::Insert(self.fresh(session)),
            },
            _ => {
                let old = self.leaves();
                let new = self.fresh(session);
                match old {
                    Some(old) => Record::Replace {
                        old: identity_of(&old),
                        cause: Cause::Evict,
                        new,
                    },
                    None => Record::Insert(new),
                }
            }
        }
    }
}

fn torn(rng: &mut SplitMix64, unit: &[u8; UNIT_LEN]) -> Image {
    let mut bytes = unit.to_vec();
    match rng.below(4) {
        0 => return None,
        1 => bytes.fill(0),
        2 => bytes[UNIT_LEN / 2] ^= 1,
        _ => bytes[20] ^= 1,
    }
    Some(bytes)
}

fn history(seed: u64) -> History {
    let mut rng = SplitMix64::new(seed);
    let mut writer = Writer {
        rng: SplitMix64::new(seed ^ 0x695),
        serial: 0,
        standing: Vec::new(),
    };
    let base: Vec<CaptureEntry> = (0..BASE)
        .map(|at| {
            writer.serial += 1;
            CaptureEntry {
                allocation: (at as u64) << 32 | u64::from(writer.serial),
                version: u64::from(writer.serial),
                ..wide(at, 2 * at as u64, 1)
            }
        })
        .collect();
    writer.standing.clone_from(&base);
    let levels = 1 + rng.below(4);
    let (mut units, mut ancestry, mut session) = (Vec::new(), Vec::new(), SESSION);
    for level in 0..levels {
        let start = units.len() as u64;
        let count = rng.below(90);
        let records: Vec<Record> = (0..count).map(|_| writer.record(session)).collect();
        let first = Block {
            session,
            ..block(start)
        };
        let whole = packed_in(start, first, (0..).zip(&records));
        let mut command = start;
        for (lsn, unit) in (start..).zip(&whole) {
            if rng.below(3) == 0 {
                command = lsn;
            }
            let block = Block { lsn, ..first };
            units.push(super::delta_tests::renamed(block, command, &unit[..]));
        }
        let end = units.len() as u64;
        let certified = match rng.below(3) {
            0 => end,
            _ => start + rng.below(end - start + 1),
        };
        ancestry.push(Suffix {
            session,
            start,
            certified,
            end,
        });
        if level + 1 < levels && rng.below(2) == 0 {
            session += 2;
        }
    }
    let holes = rng.below(3);
    let mut first: Vec<Image> = units.iter().map(|unit| Some(unit.to_vec())).collect();
    for _ in 0..holes.min(units.len() as u64) {
        let at = rng.below(units.len() as u64) as usize;
        first[at] = torn(&mut rng, &units[at]);
    }
    let mut second = first.clone();
    if rng.below(3) == 0 && !units.is_empty() {
        let at = rng.below(units.len() as u64) as usize;
        second[at] = match rng.below(2) {
            0 => Some(units[at].to_vec()),
            _ => torn(&mut rng, &units[at]),
        };
    }
    let mut reads = Vec::new();
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 256,
        ..no_suffix()
    };
    for run in super::delta_replay::replayed(&ancestry, 0, &layout) {
        let mut lsn = run.start;
        while lsn < run.end {
            let count = (1 + rng.below(5)).min(run.end - lsn);
            reads.push((lsn, count));
            lsn += count;
        }
    }
    History {
        base,
        first,
        second,
        ancestry,
        reads,
        layout,
    }
}

fn image((lsn, count): (u64, u64), blocks: &[Image]) -> Vec<u8> {
    let run = &blocks[lsn as usize..(lsn + count) as usize];
    match run.iter().all(Option::is_some) {
        true => run.iter().flatten().flatten().copied().collect(),
        false => Vec::new(),
    }
}

fn today(history: &History, reach: &mut Reach) -> (Vec<CaptureEntry>, Report) {
    let blocks: BTreeMap<u64, (u64, Vec<u8>)> = (history.reads.iter())
        .map(|&read| (read.0, (read.1, image(read, &history.first))))
        .collect();
    let held = |lsn: u64, into: &mut [u8; UNIT_LEN]| {
        let (first, (_, bytes)) = blocks.range(..=lsn).next_back().expect("a read of the LSN");
        let at = (lsn - first) as usize * UNIT_LEN;
        let unit = bytes.get(at..at + UNIT_LEN);
        unit.map(|unit| into.copy_from_slice(unit)).is_some()
    };
    let reader = (Crc32c::detect(), block(0).shard, READER);
    let bounds = (&history.layout, &limits());
    let replayed = oracle_patch(
        BlockWrite::Atomic,
        reader,
        bounds,
        0,
        &history.ancestry,
        held,
    );
    let (live, mut report, patch, checked) = replayed.expect("the limits are valid");
    let again = judged(
        (&blocks, &report, &checked),
        (&history.ancestry, 0, &history.layout),
    );
    for read in history.reads.iter().filter(|read| again.contains(&read.0)) {
        let (first, second) = (&blocks[&read.0].1, image(*read, &history.second));
        let differing = (0..read.1).filter_map(|place| {
            let at = place as usize * UNIT_LEN;
            let (first, second) = (first.get(at..at + UNIT_LEN), second.get(at..at + UNIT_LEN));
            (first.is_none() || first != second)
                .then_some((read.0 + place, first.is_some() && second.is_some()))
        });
        report.withhold(differing.collect::<Vec<_>>());
    }
    let fate = |entry: &CaptureEntry| {
        patch.fate(&mut Seek::default(), &identity_of(entry), &entry.extents)
    };
    let kept = history
        .base
        .iter()
        .filter(|entry| fate(entry) == Fate::Kept);
    let whole = kept.cloned().chain(live).collect();
    reach.tails += report.tails.len();
    reach.damage += report.damage.len();
    reach.disputed += report.disputed.len();
    reach.excluded += report.excluded.len();
    reach.superseded += report.superseded.len();
    reach.withheld += report.withheld.len();
    let closed = report
        .tails
        .iter()
        .filter(|hole| hole.cause == BlockHole::Closed);
    reach.closed += closed.count();
    (canonical(whole), report)
}

fn folded(history: &History, seed: u64) -> SlotLoad {
    let mut rng = SplitMix64::new(seed ^ 0xF01D);
    let units =
        encode(Crc32c::detect(), checkpoint(5), &history.base, 2).expect("the slot encodes");
    let mut decode = SlotDecode::new(
        (Crc32c::detect(), BlockWrite::Atomic),
        checkpoint(5),
        units.len() as u32,
        READER,
        limits(),
        routing(4),
        (history.layout, 0, &history.ancestry),
    )
    .expect("the decode's shape is valid");
    decode.batched(1 + rng.below(4) as usize);
    let mut flight: Vec<(u64, u64)> = history.reads.iter().rev().copied().collect();
    let mut out: Vec<(u64, u64)> = Vec::new();
    while !flight.is_empty() || !out.is_empty() {
        while out.len() < 4 && !flight.is_empty() {
            out.extend(flight.pop());
        }
        let read = out.swap_remove(rng.below(out.len() as u64) as usize);
        decode.blocks(read.0, read.1, image(read, &history.first));
        while rng.below(4) != 0
            && let Some(job) = decode.work()
        {
            decode.landed(run(job));
        }
    }
    let settle = |decode: &mut SlotDecode| {
        while let Some(job) = decode.resume().or_else(|| decode.work()) {
            decode.landed(run(job));
        }
    };
    settle(&mut decode);
    let slot: Vec<u8> = units.iter().flat_map(|unit| unit.iter().copied()).collect();
    if let Some(job) = decode.window(0, units.len() as u32, slot) {
        decode.landed(run(job));
    }
    settle(&mut decode);
    while let Some(again) = decode.take_reread(|_, _| true) {
        let Reread::Blocks { lsn, count } = again else {
            panic!("the slot's units all open: {again:?}");
        };
        decode.blocks(lsn, count, image((lsn, count), &history.second));
        settle(&mut decode);
    }
    decode.finish().expect("no helper failed")
}

fn differs(seed: u64, reach: &mut Reach) -> Option<String> {
    let history = history(seed);
    let (table, report) = today(&history, reach);
    let load = folded(&history, seed);
    let found = load.suffix.clone();
    if found != report.counted() {
        return Some(format!("seed {seed}: {found:?} for {:?}", report.counted()));
    }
    let entries = canonical(loaded(load.load()));
    (entries != table).then(|| format!("seed {seed}: {entries:?} for {table:?}"))
}

const HISTORIES: u64 = 1_500;

#[test]
fn a_fold_over_windows_gives_the_table_the_fates_and_the_refusals_of_the_replay_of_every_record() {
    let mut reach = Reach::default();
    for seed in 0..HISTORIES {
        assert_eq!(differs(seed, &mut reach), None);
    }
    let Reach {
        tails,
        damage,
        disputed,
        excluded,
        superseded,
        withheld,
        closed,
        ..
    } = reach;
    let reached = [
        tails, damage, disputed, excluded, superseded, withheld, closed,
    ];
    assert!(reached.iter().all(|&count| count > 30), "{reached:?}");
}

fn caught(plant: Plant) -> usize {
    PLANT.with(|armed| armed.set(Some(plant)));
    let found = (0..HISTORIES).filter(|&seed| differs(seed, &mut Reach::default()).is_some());
    let found = found.count();
    PLANT.with(|armed| armed.set(None));
    found
}

#[test]
fn control_a_fold_that_drops_a_key_s_earlier_insert_at_its_later_one_loses_an_entry() {
    let found = caught(Plant::DropEarlier);
    assert!(
        found > 40,
        "control: a fold that drops a key's earlier insert at its later one loses the earlier entry once the later one is removed: {found}"
    );
}

#[test]
fn control_a_fold_that_applies_an_exclusion_behind_the_first_hole_differs() {
    let found = caught(Plant::ExcludeBehindHole);
    assert!(
        found > 10,
        "control: a fold that applies an exclusion behind the first hole at once excludes an entry whose removal lies in the tail: {found}"
    );
}

fn bound(blocks: u64, levels: usize, slots: usize, extents: usize) -> usize {
    let bound = Bound {
        blocks,
        levels,
        slots,
        entries: slots,
        extents,
    };
    bound.bytes(READ_LEN).expect("the bound fits")
}

#[test]
fn the_charge_is_at_most_the_region_s_and_rises_with_the_blocks_the_levels_and_the_slots() {
    let sizes = [1, 2, 3, 41, 64, 256, 257, 1_027, 16_387, 65_539, 1 << 20];
    for (blocks, extents) in sizes
        .iter()
        .flat_map(|&blocks| [1, 2, 7, 700, 2_115].map(|e| (blocks, e)))
    {
        for slots in [1, 41, 1_000, 487_080, 1_842_024, 1 << 26] {
            let what = format!("{blocks} blocks, {slots} slots, {extents} extents");
            let charges = [1, 2, 4].map(|levels| bound(blocks, levels, slots, extents));
            assert!(charges.is_sorted(), "{what}: {charges:?}");
            let region = bytes(blocks, extents).expect("the region's charge fits");
            assert!(charges[2] <= region, "{what}: {charges:?} within {region}");
            assert!(charges[0] <= bound(blocks + 1, 1, slots, extents), "{what}");
            assert!(charges[0] <= bound(blocks, 1, slots + 1, extents), "{what}");
        }
    }
    let none = Bound {
        blocks: 0,
        levels: 0,
        slots: 1,
        entries: 1,
        extents: 1,
    };
    assert_eq!(none.bytes(READ_LEN), Some(0));
    let past = Bound {
        blocks: u64::MAX,
        ..none
    };
    assert_eq!(past.bytes(READ_LEN), None);
}

fn owned(slots: usize, tenures: u64, changes: usize, removes: bool) -> (Vec<Suffix>, Vec<Image>) {
    let mut rng = SplitMix64::new(0x695);
    let mut standing: Vec<Option<CaptureEntry>> = vec![None; slots];
    let (mut units, mut ancestry, mut serial) = (Vec::new(), Vec::new(), 0u32);
    for tenure in 0..tenures {
        let (start, session) = (units.len() as u64, SESSION + 2 * tenure);
        let mut records = Vec::new();
        for slot in (0..changes).map(|at| {
            if at < slots {
                at
            } else {
                rng.below(slots as u64) as usize
            }
        }) {
            serial += 1;
            let new = CaptureEntry {
                key: wide(serial as usize, 0, 1).key,
                allocation: (slot as u64) << 32 | u64::from(serial),
                session,
                version: u64::from(serial),
                ..wide(slot, slot as u64, 1)
            };
            let old = standing[slot].replace(new.clone()).filter(|_| removes);
            if let Some(old) = old {
                records.push(remove(&old, Cause::Evict));
            }
            records.push(Record::Insert(new));
        }
        let first = Block {
            session,
            ..block(start)
        };
        let packed = packed_at(first, (0..).zip(&records));
        units.extend(packed.iter().map(|unit| Some(unit.to_vec())));
        let end = units.len() as u64;
        ancestry.push(Suffix {
            session,
            start,
            certified: end,
            end,
        });
        standing.fill(None);
    }
    (ancestry, units)
}

#[test]
fn an_owner_s_log_of_four_tenures_that_each_fill_every_slot_stays_below_the_bound_and_one_with_no_remove_passes_it()
 {
    let slots = 60;
    let limits = LoadLimits {
        slot_count: slots,
        n_max: slots,
        extents: 1,
        ..limits()
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 4_096,
        ..no_suffix()
    };
    let reader = (Crc32c::detect(), block(0).shard, READER);
    for (tenures, changes, removes) in [(1, 9_000, true), (4, 9_000, true), (1, 80_000, false)] {
        let (ancestry, units) = owned(slots, tenures, changes, removes);
        let read = |lsn: u64, into: &mut [u8; UNIT_LEN]| {
            let unit = units[lsn as usize].as_ref().expect("every block landed");
            into.copy_from_slice(unit);
            true
        };
        let what = format!("{tenures} tenures, removes {removes}");
        let folded = super::delta_replay::patch(
            BlockWrite::Atomic,
            reader,
            (&layout, &limits),
            0,
            &ancestry,
            read,
        );
        let (live, report, ..) = folded.expect("the limits are valid");
        assert!(
            report.damage.is_empty() && report.unread.is_empty(),
            "{what}: {report:?}"
        );
        if !removes {
            assert!(
                live.is_empty() && report.crowded.is_some(),
                "{what}: {report:?}"
            );
            assert!(!report.installable(), "{what}");
            continue;
        }
        let replayed = oracle_patch(
            BlockWrite::Atomic,
            reader,
            (&layout, &limits),
            0,
            &ancestry,
            read,
        );
        let (today, listed, ..) = replayed.expect("the limits are valid");
        assert_eq!((live, report), (today, listed.counted()), "{what}");
    }
}

#[test]
fn an_identity_inserted_again_behind_its_remove_stands_again_unless_the_remove_named_a_checkpoint_entry()
 {
    let entry = CaptureEntry {
        session: SESSION,
        ..wide(3, 8, 1)
    };
    let (insert, gone) = (
        || Record::Insert(entry.clone()),
        || remove(&entry, Cause::Evict),
    );
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 256,
        ..no_suffix()
    };
    let reader = (Crc32c::detect(), block(0).shard, READER);
    let rows = [
        (
            vec![insert(), gone(), insert()],
            vec![entry.clone()],
            Fate::Superseded,
        ),
        (vec![insert(), gone(), insert(), gone()], vec![], Fate::Kept),
        (vec![gone(), insert()], vec![], Fate::Excluded),
    ];
    for (records, stands, fate) in rows {
        for apart in [false, true] {
            let mut units: Vec<Box<[u8; UNIT_LEN]>> = Vec::new();
            match apart {
                true => (0..).zip(&records).for_each(|(at, record)| {
                    units.extend(packed_at(block(at), [(at, record)]));
                }),
                false => units.extend(packed_at(block(0), (0..).zip(&records))),
            }
            let end = units.len() as u64;
            let suffix = Suffix {
                session: SESSION,
                start: 0,
                certified: end,
                end,
            };
            let folded = super::delta_replay::patch(
                BlockWrite::Atomic,
                reader,
                (&layout, &limits()),
                0,
                &[suffix],
                |lsn, into| {
                    into.copy_from_slice(&units[lsn as usize][..]);
                    true
                },
            );
            let (live, report, patch, _) = folded.expect("the limits are valid");
            let what = format!("{records:?}, apart {apart}");
            assert!(report.installable(), "{what}: {report:?}");
            assert_eq!(live, stands, "{what}");
            let found = patch.fate(&mut Seek::default(), &identity_of(&entry), &entry.extents);
            assert_eq!(found, fate, "{what}");
        }
    }
}
