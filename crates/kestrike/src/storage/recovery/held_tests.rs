use std::collections::{BTreeMap, VecDeque};

use super::capture::CaptureEntry;
use super::checkpoint::{Reread, SlotDecode, SlotLoad, encode, run};
use super::checkpoint_tests::{canonical, checkpoint, loaded, no_suffix, routing};
use super::delta::*;
use super::delta_replay::{Fate, Fold, PLANT, Plant, Seek};
use super::delta_replay_oracle::{Report, bytes, judged, oracle_patch};
use super::delta_tests::{SESSION, block, packed_at, packed_in, push, remove, short_body, wide};
use super::held::{Bound, Placed, Table};
use super::load_guard::LoadLimits;
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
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
            deadline_ns: if paired { 9_000_000_001 } else { 0 },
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
    for run in super::delta_replay::reads(&ancestry, 0, &layout) {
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
        tails: false,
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
        tails: false,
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
            (&layout, &limits, None),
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
                (&layout, &limits(), None),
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

const JOURNAL: SuffixLimits = SuffixLimits {
    flush_ns: 100_000_000,
    queue_blocks: 4,
    oldest_ns: 1_000_000_000,
    uncertified: 1 << 40,
    rest_ns: 50_000_000,
};
const SPARE: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Insert,
    Remove,
    Replace,
}

/// What an owner makes of its journal: `levels` tenures share `blocks` blocks, and each writes its changes in the
/// order of `acts` until its suffix is full.
#[derive(Debug, Clone, Copy)]
struct Mix {
    blocks: u64,
    levels: u64,
    slots: usize,
    extents: usize,
    checkpoint: usize,
    live_only: u64,
    scattered: bool,
    short: bool,
    acts: [Act; 4],
}

#[derive(Debug, Clone, Copy)]
struct Member {
    identity: Identity,
    live_only: bool,
    logged: bool,
}

/// The tenures of one pool, whose records the log's own appender writes. A member leaves through a REMOVE or a
/// REPLACE alone, its slot is filled again behind the durable block of that record, and a start leaves out the
/// live-only members with no record.
struct Owner {
    mix: Mix,
    rng: SplitMix64,
    serial: u32,
    members: Vec<Option<Member>>,
    oldest: VecDeque<(usize, u64)>,
    free: VecDeque<(usize, u64)>,
    standing: Vec<u8>,
    removed: u64,
}

impl Owner {
    fn new(mix: Mix, seed: u64) -> Self {
        let mut owner = Self {
            mix,
            rng: SplitMix64::new(seed),
            serial: 0,
            members: vec![None; mix.slots],
            oldest: VecDeque::new(),
            free: (0..mix.slots).map(|slot| (slot, 0)).collect(),
            standing: vec![0; mix.slots],
            removed: 0,
        };
        for slot in 0..mix.checkpoint {
            let entry = owner.entry(slot, SESSION - 1);
            owner.joins(&entry, false);
            owner.free.pop_front();
        }
        owner
    }

    fn entry(&mut self, slot: usize, session: u64) -> CaptureEntry {
        self.serial += 1;
        let live_only = self.rng.below(100) < self.mix.live_only;
        CaptureEntry {
            key: wide(self.serial as usize, 0, 1).key,
            allocation: (slot as u64) << 32 | u64::from(self.serial),
            session,
            version: u64::from(self.serial),
            deadline_ns: if live_only { 0 } else { 1 << 50 },
            lifetime_ms: if live_only { 0 } else { 9_000 },
            ..wide(slot, (slot * self.mix.extents) as u64, self.mix.extents)
        }
    }

    fn joins(&mut self, entry: &CaptureEntry, logged: bool) {
        let slot = entry.slot();
        self.members[slot] = Some(Member {
            identity: identity_of(entry),
            live_only: entry.lifetime_ms == 0,
            logged,
        });
        self.oldest.push_back((slot, entry.version));
        self.standing[slot] += u8::from(logged);
    }

    fn leaves(&mut self, slot: usize, lsn: u64) {
        let member = self.members[slot].take().expect("a member leaves once");
        self.standing[slot] -= u8::from(member.logged);
        self.free.push_back((slot, lsn));
        self.removed += 1;
    }

    fn starts(&mut self) {
        for (slot, member) in self.members.iter_mut().enumerate() {
            if member.take_if(|member| member.live_only).is_some() {
                self.free.push_back((slot, 0));
            }
        }
        self.free.iter_mut().for_each(|free| free.1 = 0);
    }

    fn victim(&mut self) -> Option<usize> {
        if self.mix.scattered {
            let slot = self.rng.below(self.mix.slots as u64) as usize;
            if self.members[slot].is_some() {
                return Some(slot);
            }
        }
        while let Some(&(slot, version)) = self.oldest.front() {
            if self.members[slot].is_some_and(|member| member.identity.version == version) {
                return Some(slot);
            }
            self.oldest.pop_front();
        }
        None
    }

    fn chooses(&mut self, act: Act, durable: u64) -> (Option<usize>, Option<usize>) {
        let ready = self.free.front().filter(|free| free.1 <= durable);
        let ready = ready.map(|free| free.0);
        let victim = match (act, ready) {
            (Act::Insert, Some(_)) => None,
            _ => self.victim(),
        };
        let slot = ready.filter(|_| act != Act::Remove || victim.is_none());
        (victim, slot)
    }

    fn record(&mut self, (victim, slot): (Option<usize>, Option<usize>), session: u64) -> Record {
        let old = victim.and_then(|slot| self.members[slot]);
        let new = slot.map(|slot| self.entry(slot, session));
        let cause = Cause::Evict;
        match (old.map(|old| old.identity), new) {
            (Some(old), Some(new)) => Record::Replace { old, cause, new },
            (Some(identity), None) => Record::Remove { identity, cause },
            (None, Some(new)) => Record::Insert(new),
            (None, None) => unreachable!("a slot is a member's or free"),
        }
    }

    fn fills_short(&mut self, level: Suffix, replay: &mut Replay) {
        let (mut packer, mut lsn, mut seq) = (Packer::default(), level.start, 0);
        for turn in 0.. {
            let acts = self.mix.acts;
            let chosen = self.chooses(acts[turn % acts.len()], lsn);
            if chosen == (None, None) {
                packer.seal();
                replay.lands(&mut packer, &mut lsn, level.session);
                continue;
            }
            let record = self.record(chosen, level.session);
            let (new, body) = match &record {
                Record::Insert(new) => (Some(new), record.body().expect("a shaped entry")),
                Record::Replace { old, new, .. } => {
                    (Some(new), short_name(old, level.session, Some(new)))
                }
                Record::Remove { identity, .. } => {
                    (None, short_name(identity, level.session, None))
                }
                _ => unreachable!("an owner's record"),
            };
            let planned = Packer::plan(BlockWrite::Atomic, packer.open.len(), body.1.len());
            let ends = lsn + planned.expect("a body of a few parts").0 as u64;
            if ends >= level.end {
                break;
            }
            push(&mut packer, seq, (body.0, &body.1));
            seq += 1;
            if let Some(slot) = chosen.0 {
                self.leaves(slot, ends + 1);
            }
            if let Some(new) = new {
                self.free.pop_front();
                self.joins(new, true);
            }
            replay.lands(&mut packer, &mut lsn, level.session);
        }
        packer.seal();
        replay.lands(&mut packer, &mut lsn, level.session);
        assert_eq!(lsn, level.end, "{:?}", self.mix);
    }

    fn fills(&mut self, level: Suffix, layout: &Layout, replay: &mut Replay) {
        if self.mix.short {
            return self.fills_short(level, replay);
        }
        let mut log = SuffixLog::default();
        let (shard, crc) = (block(0).shard, Crc32c::detect());
        let own = Suffix {
            certified: level.start,
            ..level
        };
        assert!(log.open((crc, shard), (JOURNAL, layout), own, level.start));
        for turn in 0.. {
            let acts = self.mix.acts;
            let chosen = self.chooses(acts[turn % acts.len()], log.durable());
            if chosen == (None, None) {
                log.seal();
                replay.drains(&mut log);
                continue;
            }
            let record = self.record(chosen, level.session);
            match log.append(0, &record) {
                Ok(_) => replay.takes(&record),
                Err(SuffixRefusal::Reserved | SuffixRefusal::Exhausted) => break,
                Err(refusal) => panic!("{refusal:?}: {:?}", self.mix),
            }
            if let Some(slot) = chosen.0 {
                self.leaves(slot, log.head() + 1);
            }
            if let Record::Insert(new) | Record::Replace { new, .. } = &record {
                self.free.pop_front();
                self.joins(new, true);
            }
            replay.drains(&mut log);
        }
        log.seal();
        replay.drains(&mut log);
        assert_eq!(log.durable(), level.end, "{:?}", self.mix);
    }
}

fn short_name(old: &Identity, own: u64, new: Option<&CaptureEntry>) -> (u8, Vec<u8>) {
    let old = CaptureEntry {
        allocation: old.allocation,
        session: old.session,
        ..CaptureEntry::default()
    };
    short_body(&old, Cause::Evict, own, new.map(|new| (new, None)))
}

type Short = (&'static str, fn(Bound) -> Bound);

struct Replay {
    fold: Fold,
    short: Vec<(&'static str, Option<Table>)>,
    unit: Box<[u8; UNIT_LEN]>,
}

impl Replay {
    fn takes(&mut self, record: &Record) {
        let (kind, body) = record.body().expect("the owner's record is well formed");
        let (removed, inserted) = halves(kind, &body, 0).expect("the body decodes");
        for (_, short) in &mut self.short {
            let fits = short.as_mut().is_none_or(|table| {
                removed.is_none_or(|(gone, _)| table.exclude(&gone, &mut 0))
                    && inserted.is_none_or(|new| table.insert(&new, None) != Placed::Past)
            });
            if !fits {
                *short = None;
            }
        }
    }

    fn lands(&mut self, packer: &mut Packer, lsn: &mut u64, session: u64) {
        for payload in packer.sealed.drain(..) {
            let block = Block {
                session,
                ..block(*lsn)
            };
            seal_into(Crc32c::detect(), block, &payload, &mut self.unit);
            self.fold.take(*lsn, 1, &mut self.unit[..]);
            *lsn += 1;
        }
    }

    fn drains(&mut self, log: &mut SuffixLog) {
        while let Some(lsn) = log.take(&mut self.unit) {
            self.fold.take(lsn, 1, &mut self.unit[..]);
            log.written(lsn);
        }
    }
}

const NO_LIVE: Short = ("the standing inserts", |bound| Bound { slots: 0, ..bound });
const NO_LATER: Short = ("the earlier suffixes", |bound| Bound { levels: 1, ..bound });
const NO_GONE: Short = ("the exclusions", |bound| Bound {
    entries: 0,
    ..bound
});
const ONE_EXTENT: Short = ("the extents", |bound| Bound {
    extents: 1,
    ..bound
});

/// Replays the log of `mix`, asserts that its table stays below the bound, and returns the names of the bounds of
/// `short` that the same records pass.
fn crowded(mix: Mix, seed: u64, short: &[Short]) -> Vec<&'static str> {
    let limits = LoadLimits {
        payload_end: (mix.slots * mix.extents) as u64 + 1,
        slot_count: mix.slots,
        n_max: mix.slots,
        extents: mix.extents,
        ..limits()
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + mix.blocks,
        ..no_suffix()
    };
    let ancestry: Vec<Suffix> = (0..mix.levels)
        .map(|level| {
            let at = |level: u64| level * mix.blocks / mix.levels;
            Suffix {
                session: SESSION + 2 * level,
                start: at(level),
                certified: at(level + 1),
                end: at(level + 1),
            }
        })
        .collect();
    let bound = Bound::of(&ancestry, 0, &layout, &limits).expect("the bound fits");
    let fold = Fold::new(
        (Crc32c::detect(), BlockWrite::Atomic),
        (block(0).shard, READER),
        (&layout, &limits),
        (0, &ancestry),
    );
    let mut replay = Replay {
        fold: fold.expect("the limits are valid"),
        short: (short.iter())
            .map(|(name, cut)| (*name, Table::new(&cut(bound))))
            .collect(),
        unit: Box::new([0; UNIT_LEN]),
    };
    let mut owner = Owner::new(mix, seed);
    for (at, level) in ancestry.iter().enumerate() {
        if at > 0 {
            owner.starts();
        }
        owner.fills(*level, &layout, &mut replay);
    }
    let (live, report, ..) = replay.fold.finish();
    let what = format!("{mix:?}, seed {seed}");
    assert_eq!(report.crowded, None, "{what}");
    assert!(report.installable(), "{what}: {report:?}");
    let standing: u64 = owner.standing.iter().map(|&count| u64::from(count)).sum();
    let slots = owner.standing.iter().filter(|&&count| count > 0).count();
    assert_eq!(
        (
            live.len(),
            report.superseded,
            report.withheld,
            report.excluded
        ),
        (slots, standing - slots as u64, 0, owner.removed),
        "{what}"
    );
    let crowds = replay.short.iter().filter(|short| short.1.is_none());
    crowds.map(|short| short.0).collect()
}

const FILL: Mix = Mix {
    blocks: 16_384,
    levels: 1,
    slots: 700_000,
    extents: 1,
    checkpoint: 0,
    live_only: 0,
    scattered: false,
    short: false,
    acts: [Act::Insert; 4],
};

const fn replaced(slots: usize) -> Mix {
    Mix {
        slots,
        checkpoint: slots - SPARE,
        acts: [Act::Replace; 4],
        ..FILL
    }
}

const DEAREST: [(Mix, &[Short]); 6] = [
    (FILL, &[NO_LIVE]),
    (replaced(400_000), &[NO_LIVE, NO_GONE]),
    (replaced(120_000), &[NO_LIVE, NO_GONE]),
    (
        Mix {
            acts: [Act::Remove, Act::Remove, Act::Insert, Act::Insert],
            ..replaced(120_000)
        },
        &[NO_LIVE, NO_GONE],
    ),
    (
        Mix {
            levels: 4,
            live_only: 100,
            acts: [Act::Insert; 4],
            ..replaced(94_000)
        },
        &[NO_LIVE, NO_LATER, NO_GONE],
    ),
    (
        Mix {
            slots: 580_000,
            extents: 3,
            ..FILL
        },
        &[NO_LIVE, ONE_EXTENT],
    ),
];

#[test]
fn the_dearest_logs_an_owner_can_write_stay_below_the_bound_and_pass_one_that_is_short_by_a_kind() {
    for (mix, short) in DEAREST {
        let names: Vec<&str> = short.iter().map(|short| short.0).collect();
        assert_eq!(crowded(mix, 0x695, short), names, "{mix:?}");
    }
}

#[test]
fn an_owner_s_logs_of_short_removals_stay_below_the_bound() {
    let removes = Mix {
        blocks: 4_096,
        acts: [Act::Remove; 4],
        ..replaced(660_000)
    };
    let churned = Mix {
        levels: 4,
        live_only: 50,
        scattered: true,
        acts: [Act::Remove, Act::Replace, Act::Insert, Act::Insert],
        ..replaced(94_000)
    };
    for mix in [replaced(625_000), replaced(300_000), removes, churned] {
        crowded(Mix { short: true, ..mix }, 0x695, &[]);
    }
}

/// The ranges a replay reads of a chain, those at and above each closed end among them, lie apart from one another
/// above the cut. A chain that fills one region therefore counts each block above the cut once and no more than
/// the region's blocks, and its charge is at most the charge of the region's blocks under `MAX_CHAIN` suffixes
/// that are read whole. The region is the largest that the bound's cases size, 262,144 blocks, and the chains put
/// each certified end at its suffix's start, in its middle and at its end, under a cut in each of those places.
#[test]
fn a_chain_s_blocks_with_those_above_each_closed_end_fit_one_region_at_262_144_blocks() {
    use crate::failover::records::MAX_CHAIN;
    const REGION: u64 = 262_144;
    let layout = Layout {
        units: FIRST_SLOT_UNIT + REGION,
        ..no_suffix()
    };
    assert_eq!(blocks(&layout), REGION, "premise: the region");
    let limits = LoadLimits {
        slot_count: 1_834_944,
        n_max: 1_834_944,
        ..limits()
    };
    let quarter = REGION / MAX_CHAIN as u64;
    let whole: Vec<Suffix> = (0..MAX_CHAIN as u64)
        .map(|at| Suffix {
            session: SESSION + 2 * at,
            start: at * quarter,
            certified: (at + 1) * quarter,
            end: (at + 1) * quarter,
        })
        .collect();
    let full = Bound::of(&whole, 0, &layout, &limits).expect("premise: the bound");
    assert_eq!(
        (full.blocks, full.levels),
        (REGION, MAX_CHAIN),
        "premise: four suffixes that fill the region and are read whole"
    );
    let most = full.bytes(READ_LEN).expect("premise: the charge fits");
    for certified in [0, 1, quarter / 2, quarter - 1, quarter] {
        for cut in [
            0,
            1,
            quarter / 2,
            quarter - 1,
            quarter,
            quarter + quarter / 2,
        ] {
            let what = format!("certified ends {certified} above each start, the cut at {cut}");
            let chain: Vec<Suffix> = (whole.iter())
                .map(|suffix| Suffix {
                    certified: suffix.start + certified,
                    ..*suffix
                })
                .collect();
            let runs = super::delta_replay::reads(&chain, cut, &layout);
            let runs: Vec<_> = runs.filter(|run| !run.is_empty()).collect();
            assert!(
                runs.windows(2).all(|pair| pair[0].end <= pair[1].start),
                "{what}: the ranges lie apart and rise: {runs:?}"
            );
            let read: u64 = runs.iter().map(|run| run.end - run.start).sum();
            assert_eq!(
                read,
                REGION - cut,
                "{what}: the replay reads each block above the cut once"
            );
            let bound = Bound::of(&chain, cut, &layout, &limits).expect("the bound");
            assert_eq!(bound.blocks, read, "{what}: the bound counts those blocks");
            let charge = bound.bytes(READ_LEN).expect("the charge fits");
            assert!(
                bound.levels <= MAX_CHAIN && charge <= most,
                "{what}: {charge} bytes under {} suffixes, within the full region's {most}",
                bound.levels
            );
        }
    }
}

/// `records` counts how many records of `len` bytes, part header included, fit in `blocks` blocks.
fn records(blocks: u64, len: usize) -> usize {
    blocks as usize * room() / len
}

#[test]
fn a_full_region_of_short_removals_stays_below_the_bound_at_65_536_and_at_262_144_blocks() {
    for blocks in [16_384, 65_536, 262_144] {
        for entries in [120_000, 1_000_000, 1_834_944, 6_000_000, 12_000_000] {
            for tails in [false, true] {
                let bound = Bound {
                    blocks,
                    levels: 1,
                    slots: entries,
                    entries,
                    extents: 1,
                    tails,
                };
                let what = format!("{blocks} blocks, {entries} entries, tails {tails}");
                let fills = records(blocks, 105).min(entries);
                assert!(Table::admits(&bound, fills, fills), "{what}: fills");
                let gone = records(blocks, 25).min(entries);
                assert!(Table::admits(&bound, 0, gone), "{what}: removals alone");
                for filled in (0..=8).map(|part| entries * part / 8) {
                    let left = (blocks as usize * room()).checked_sub(filled * 105);
                    let Some(left) = left else { continue };
                    let gone = (filled + left / 25).min(entries);
                    assert!(
                        Table::admits(&bound, filled, gone),
                        "{what}: {filled} fills"
                    );
                }
            }
        }
    }
}

fn mixed(seed: u64) -> Mix {
    let mut rng = SplitMix64::new(seed);
    let (levels, blocks) = (1 + rng.below(4), 8_192 + rng.below(16_384));
    let extents = 1 + rng.below(3);
    let full = blocks * 3_970 / (73 + levels * (88 + 8 * extents));
    let slots = (full * (4 + rng.below(9)) / 8) as usize;
    Mix {
        blocks,
        levels,
        slots,
        extents: extents as usize,
        checkpoint: (slots - SPARE) / (1 + rng.below(3) as usize),
        live_only: [0, 50, 100][rng.below(3) as usize],
        scattered: rng.below(2) == 0,
        short: false,
        acts: [(); 4]
            .map(|()| [Act::Insert, Act::Insert, Act::Replace, Act::Remove][rng.below(4) as usize]),
    }
}

#[test]
fn random_logs_of_an_owner_stay_below_the_bound_and_some_pass_one_that_is_short_by_a_kind() {
    let short = [NO_LIVE, NO_LATER, NO_GONE, ONE_EXTENT];
    let mut passed = BTreeMap::new();
    for seed in 10..22 {
        let mix = mixed(seed);
        for name in crowded(mix, seed, &short) {
            *passed.entry(name).or_insert(0) += 1;
        }
        crowded(Mix { short: true, ..mix }, seed, &[]);
    }
    assert_eq!(passed.len(), short.len(), "{passed:?}");
}
