//! At both row strides, compact checkpoint slots load the same entries as their form-0 twins.

use super::GuardedLoad;
use super::capture::CaptureEntry;
use super::checkpoint::{
    Counted, SlotLoad, UNIT_LEN, UnitDamage, encode_counted, key, layout, sectored_key, units,
};
use super::checkpoint_tests::{
    Fed, SESSION, canonical, checkpoint, damaged, entries as varied, whole,
};
use super::sector::{WriteId, spread, stamp};
use crate::storage::device::BlockWrite;
use crate::storage::extent::ExtentLocator;
use crate::storage::record::{Crc32c, ExtentPosition, RecordIdentity, encode_header};

const CAPTURE: u32 = 5;

/// Field widths in mask-bit order: session, cache version, deadline, lifetime, tail, extent index, extent count.
const WIDTHS: [usize; 7] = [8, 8, 8, 4, 2, 2, 2];
const ALL: u8 = 0x7f;
/// `SHAPE` stores `tail` per row and the six shared fields once per unit.
const SHAPE: u8 = ALL & !(1 << 4);
const BOTH: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];

fn room(write: BlockWrite) -> usize {
    match write {
        BlockWrite::Atomic => 4096 - 128,
        BlockWrite::Sealed => 4096 - 128 - 7 * 16,
    }
}

fn stated(mask: u8) -> usize {
    (0..7)
        .filter(|bit| mask >> bit & 1 == 1)
        .map(|bit| WIDTHS[bit])
        .sum()
}

fn row_len(mask: u8) -> usize {
    48 + stated(!mask & ALL)
}

fn capacity(write: BlockWrite, mask: u8) -> usize {
    (room(write) - 8 - stated(mask)) / row_len(mask)
}

/// Each `Row` represents one extent; `fields[bit]` corresponds to mask bit `bit`.
#[derive(Debug, Clone, Copy)]
struct Row {
    key: [u8; 32],
    allocation: u64,
    locator: u64,
    fields: [u64; 7],
}

fn rows_of(entries: &[CaptureEntry]) -> Vec<Row> {
    let rows = entries.iter().flat_map(|entry| {
        let count = entry.extents.len() as u64;
        (entry.extents.iter().enumerate()).map(move |(index, &locator)| Row {
            key: entry.key,
            allocation: entry.allocation,
            locator,
            fields: [
                entry.session,
                entry.version,
                entry.deadline_ns,
                u64::from(entry.lifetime_ms),
                u64::from(entry.tail),
                index as u64,
                count,
            ],
        })
    });
    rows.collect()
}

fn fixed(write: BlockWrite, rows: usize, mask: u8) -> Vec<(u8, usize)> {
    let full = capacity(write, mask);
    let mut plan = vec![(mask, full); rows / full];
    plan.extend(Some((mask, rows % full)).filter(|(_, rest)| *rest > 0));
    plan
}

/// A set mask bit marks a field that all rows in the unit share. A unit seals where one more row would pass the
/// capacity of the mask shared by the existing rows and the candidate row.
fn widened(write: BlockWrite, rows: &[Row]) -> Vec<(u8, usize)> {
    let (mut plan, mut at) = (Vec::new(), 0);
    while at < rows.len() {
        let (first, mut mask, mut held) = (rows[at], ALL, 0);
        while let Some(row) = rows.get(at + held) {
            let differs = (0..7).filter(|&bit| row.fields[bit] != first.fields[bit]);
            let wider = differs.fold(mask, |mask, bit| mask & !(1 << bit));
            if capacity(write, wider) < held + 1 {
                break;
            }
            (mask, held) = (wider, held + 1);
        }
        plan.push((mask, held));
        at += held;
    }
    plan
}

fn data_payload(rows: &[Row], mask: u8) -> Vec<u8> {
    let first = rows[0];
    for row in rows {
        let shared = (0..7).filter(|bit| mask >> bit & 1 == 1);
        assert!(
            shared
                .into_iter()
                .all(|bit| row.fields[bit] == first.fields[bit])
        );
    }
    let mut payload = (rows.len() as u32).to_le_bytes().to_vec();
    payload.extend([1, mask, 0, 0]);
    let put = |payload: &mut Vec<u8>, row: &Row, bits: u8| {
        for (bit, &width) in WIDTHS.iter().enumerate() {
            if bits >> bit & 1 == 1 {
                payload.extend_from_slice(&row.fields[bit].to_le_bytes()[..width]);
            }
        }
    };
    put(&mut payload, &first, mask);
    for row in rows {
        payload.extend_from_slice(&row.key);
        payload.extend_from_slice(&row.allocation.to_le_bytes());
        payload.extend_from_slice(&row.locator.to_le_bytes());
        put(&mut payload, row, !mask & ALL);
    }
    payload
}

fn unit_0(rows: usize, entries: usize, units: usize) -> Vec<u8> {
    let mut payload = (rows as u64).to_le_bytes().to_vec();
    payload.extend_from_slice(&(entries as u64).to_le_bytes());
    payload.extend_from_slice(&(units as u32).to_le_bytes());
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload
}

fn sealed(write: BlockWrite, capture: u32, at: usize, payload: &[u8]) -> Box<[u8; UNIT_LEN]> {
    let (_, layout) = layout();
    let start = layout.header_bytes();
    assert!(payload.len() <= room(write), "the payload fits its unit");
    let mut unit = Box::new([0; UNIT_LEN]);
    unit[start..start + payload.len()].copy_from_slice(payload);
    let allocation = u64::from(capture) << 32 | at as u64;
    let shard = checkpoint(capture).shard;
    let key = match write {
        BlockWrite::Atomic => key(shard),
        BlockWrite::Sealed => {
            spread(&mut unit);
            let write = WriteId {
                session: SESSION,
                sequence: allocation,
            };
            stamp(&mut unit[..], write);
            sectored_key(shard)
        }
    };
    let identity = RecordIdentity {
        key,
        allocation,
        session: SESSION,
        version: u64::from(capture),
    };
    let first = ExtentPosition::FIRST;
    encode_header(Crc32c::detect(), &layout, &identity, first, &mut unit[..]).unwrap();
    unit
}

type Units = Vec<Box<[u8; UNIT_LEN]>>;

/// A hand-built compact slot: its units and the rows each data unit holds, from unit 1.
struct Slot {
    write: BlockWrite,
    capture: u32,
    units: Units,
    spans: Vec<std::ops::Range<usize>>,
    entries: Vec<CaptureEntry>,
}

impl Slot {
    /// `change` receives every unit's payload, including unit 0's, before sealing.
    fn of(
        (write, capture): (BlockWrite, u32),
        entries: &[CaptureEntry],
        plan: &[(u8, usize)],
        change: impl Fn(usize, &mut Vec<u8>),
    ) -> Self {
        let rows = rows_of(entries);
        assert_eq!(plan.iter().map(|(_, held)| held).sum::<usize>(), rows.len());
        let mut payloads = vec![unit_0(rows.len(), entries.len(), plan.len() + 1)];
        let (mut spans, mut at) = (Vec::new(), 0);
        for &(mask, held) in plan {
            assert!(
                held <= capacity(write, mask),
                "{held} rows under {mask:#04x}"
            );
            payloads.push(data_payload(&rows[at..at + held], mask));
            spans.push(at..at + held);
            at += held;
        }
        let units = (payloads.into_iter().enumerate()).map(|(at, mut payload)| {
            change(at, &mut payload);
            sealed(write, capture, at, &payload)
        });
        Self {
            write,
            capture,
            units: units.collect(),
            spans,
            entries: entries.to_vec(),
        }
    }

    fn whole(write: BlockWrite, entries: &[CaptureEntry], plan: &[(u8, usize)]) -> Self {
        Self::of((write, CAPTURE), entries, plan, |_, _| ())
    }

    fn read(&self, units: &[Option<&[u8]>]) -> SlotLoad {
        self.read_in(units_of_rows(&self.entries), units)
    }

    fn read_in(&self, slot_units: u32, units: &[Option<&[u8]>]) -> SlotLoad {
        let place = (units.len(), slot_units);
        let mut fed = Fed::in_slot(self.write, place, (READER, self.capture));
        for (at, unit) in units.iter().enumerate() {
            if let Some(bytes) = unit {
                fed.land(at, bytes);
            }
        }
        fed.finish()
    }

    fn load(&self) -> SlotLoad {
        let units: Vec<Option<&[u8]>> = self.units.iter().map(|unit| Some(&unit[..])).collect();
        self.read(&units)
    }

    /// `outside` keeps entries whose row spans are disjoint from data unit `unit`'s span.
    fn outside(&self, unit: usize) -> Vec<CaptureEntry> {
        let Some(span) = unit.checked_sub(1).map(|at| &self.spans[at]) else {
            return canonical(self.entries.clone());
        };
        let mut first = 0;
        let mut kept = Vec::new();
        for entry in &self.entries {
            let rows = first..first + entry.extents.len();
            if rows.end <= span.start || span.end <= rows.start {
                kept.push(entry.clone());
            }
            first = rows.end;
        }
        canonical(kept)
    }
}

fn twin(write: BlockWrite, entries: &[CaptureEntry]) -> Units {
    let members = (entries, Counted::of(entries));
    let crc = (Crc32c::detect(), write);
    encode_counted(crc, checkpoint(CAPTURE), members, u32::MAX, &mut Vec::new()).unwrap()
}

fn twin_load(write: BlockWrite, entries: &[CaptureEntry], units: &Units) -> SlotLoad {
    let slot = units_of_rows(entries);
    let mut fed = Fed::in_slot(write, (units.len(), slot), (READER, CAPTURE));
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    fed.finish()
}

fn units_of_rows(entries: &[CaptureEntry]) -> u32 {
    units(rows_of(entries).len() as u64) as u32
}

const TENURES: [u64; 3] = [(3 << 32) | 2, (3 << 32) | 4, (3 << 32) | 6];
const READER: u64 = TENURES[2];

fn entry(at: usize, session: u64, lifetime_ms: u32, tail: u16) -> CaptureEntry {
    let mut key = [0xa5; 32];
    key[..8].copy_from_slice(&(at as u64 + 1).to_le_bytes());
    CaptureEntry {
        key,
        allocation: (at as u64) << 32 | 2,
        session,
        version: 9,
        deadline_ns: 7_000_000_123,
        lifetime_ms,
        tail,
        extents: vec![ExtentLocator::new(8 * at as u64, 1).unwrap().bits()],
    }
}

fn sized(at: usize) -> u16 {
    1024 + (at * 37 % 3000) as u16
}

fn one_tenure(count: usize, tail: fn(usize) -> u16) -> Vec<CaptureEntry> {
    (0..count)
        .map(|at| entry(at, SESSION, 60_000, tail(at)))
        .collect()
}

fn three_tenures(count: usize, run: usize) -> Vec<CaptureEntry> {
    let tenure = |at: usize| at / run % 3;
    let entries = (0..count).map(|at| {
        let lifetime = 1_000 * (1 + tenure(at) as u32);
        entry(at, TENURES[tenure(at)], lifetime, sized(at))
    });
    entries.collect()
}

#[test]
fn a_compact_unit_holds_48_to_81_rows_and_46_to_79_behind_the_sector_tags() {
    let both = |mask| BOTH.map(|write| capacity(write, mask));
    assert_eq!(
        (both(0), both(SHAPE), both(ALL)),
        ([48, 46], [78, 76], [81, 79])
    );
    for mask in 0..=ALL {
        for write in BOTH {
            let held = capacity(write, mask);
            assert!(both(0).contains(&held) || held > 41, "{mask:#04x}");
        }
    }
}

/// For each stride, the form-0 twin serves as the load oracle for fixed masks `SHAPE`, `ALL`, and `0` and for the
/// per-unit masks selected by `widened` over three tenures of different lifetimes.
#[test]
fn compact_slots_of_both_strides_load_their_form_0_twins_entries() {
    for write in BOTH {
        let shape = one_tenure(2 * capacity(write, SHAPE) + 9, sized);
        let all = one_tenure(2 * capacity(write, ALL) + 3, |_| 2048);
        let none = varied(66);
        let (long, short) = (three_tenures(450, 150), three_tenures(450, 20));
        let plan = |entries: &[CaptureEntry], mask| fixed(write, rows_of(entries).len(), mask);
        for (case, entries, plan, full) in [
            (
                "the shape's mask",
                &shape,
                plan(&shape, SHAPE),
                capacity(write, SHAPE),
            ),
            (
                "every field stated",
                &all,
                plan(&all, ALL),
                capacity(write, ALL),
            ),
            ("mask 0", &none, plan(&none, 0), capacity(write, 0)),
            (
                "three tenures, long runs",
                &long,
                widened(write, &rows_of(&long)),
                0,
            ),
            (
                "three tenures, short runs",
                &short,
                widened(write, &rows_of(&short)),
                0,
            ),
        ] {
            let case = format!("{write:?}, {case}");
            let present = twin(write, entries);
            let twin = whole(twin_load(write, entries, &present));
            assert_eq!(
                twin,
                GuardedLoad::Warm(canonical(entries.clone())),
                "{case}"
            );
            let slot = Slot::whole(write, entries, &plan);
            assert_eq!(whole(slot.load()), twin, "{case}");
            assert!(slot.units.len() <= present.len(), "{case}");
            let before_last = &plan[..plan.len() - 1];
            assert!(
                before_last
                    .iter()
                    .all(|&(_, held)| held >= full.max(capacity(write, 0)))
            );
            let sessions = plan.iter().filter(|&&(mask, _)| mask & 1 == 1).count();
            match full {
                0 if entries == &long => assert_eq!(sessions, plan.len(), "{case}: {plan:?}"),
                0 => assert!(sessions < plan.len(), "{case}: {plan:?}"),
                _ => {}
            }
        }
    }
}

fn cold(load: &GuardedLoad) -> bool {
    let stale = super::LoadRefusal::StaleWrite;
    matches!(load, GuardedLoad::Cold { refusal, .. } if *refusal == stale)
}

type Change = (&'static str, fn(&mut Vec<u8>));

/// Under [`SHAPE`], the stated index follows the form word, session, cache version, deadline and lifetime, and the
/// stated count follows the index.
const INDEX: usize = 8 + 8 + 8 + 8 + 4;

const DATA: [Change; 12] = [
    ("form 2", |payload| payload[4] = 2),
    ("form 255", |payload| payload[4] = 255),
    ("mask bit 7", |payload| payload[5] |= 0x80),
    ("byte 6", |payload| payload[6] = 1),
    ("byte 7", |payload| payload[7] = 0x80),
    ("zero rows", |payload| payload[..4].fill(0)),
    ("one row above the capacity", |payload| payload[0] += 1),
    ("u32::MAX rows", |payload| payload[..4].fill(0xff)),
    ("one row below its rows", |payload| payload[0] -= 1),
    ("a byte after the rows", |payload| payload.push(1)),
    ("the stated index at the count", |payload| {
        payload[INDEX] = 1
    }),
    ("a stated count of zero", |payload| payload[INDEX + 2] = 0),
];

/// For each mutation in `DATA` and a nonzero last byte of the room, under a reseal that keeps the unit's identity,
/// crc and sector stamps valid, the slot loads warm with exactly the other units' entries.
#[test]
fn a_compact_data_unit_that_fails_its_form_or_content_checks_adds_no_row() {
    for write in BOTH {
        let entries = one_tenure(3 * capacity(write, SHAPE) + 9, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        assert_eq!(
            loaded_len(&Slot::whole(write, &entries, &plan)),
            entries.len()
        );
        let last: &dyn Fn(&mut Vec<u8>) = &|payload: &mut Vec<u8>| {
            payload.resize(room(write), 0);
            *payload.last_mut().unwrap() = 1;
        };
        let changes = DATA
            .iter()
            .map(|(case, change)| (*case, change as &dyn Fn(&mut Vec<u8>)));
        for (case, change) in changes.chain([("the room's last byte", last)]) {
            let case = format!("{write:?}, {case}");
            let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
                if at == 2 {
                    assert_eq!(&payload[INDEX..INDEX + 4], [0, 0, 1, 0], "index 0 of 1");
                    change(payload);
                }
            });
            let (damage, load) = damaged(slot.load());
            assert_eq!(damage.first, UnitDamage::Content { unit: 2 }, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![2], vec![]), "{case}");
            assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{case}");
        }
    }
}

fn loaded_len(slot: &Slot) -> usize {
    let GuardedLoad::Warm(entries) = whole(slot.load()) else {
        panic!("the intact slot loads warm");
    };
    entries.len()
}

fn set(payload: &mut [u8], at: usize, word: u64) {
    payload[at..at + 8].copy_from_slice(&word.to_le_bytes());
}

fn word(payload: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(payload[at..at + 8].try_into().unwrap())
}

const UNIT_0: [Change; 5] = [
    ("form 2", |payload| payload[20] = 2),
    ("a form word above 1", |payload| payload[23] = 1),
    ("a byte after the form", |payload| payload.push(1)),
    ("rows that need more units", |payload| set(payload, 0, 163)),
    ("rows that span fewer units", |payload| {
        set(payload, 0, 41);
        set(payload, 8, 41);
    }),
];

#[test]
fn a_compact_unit_0_of_another_form_or_counts_out_of_range_loads_the_slot_cold() {
    for write in BOTH {
        let entries = one_tenure(capacity(write, SHAPE) + 5, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        assert_eq!(plan.len(), 2);
        let room = u64::from(units_of_rows(&entries) - 1) * 41;
        let entries_past: &dyn Fn(&mut Vec<u8>) = &|payload: &mut Vec<u8>| {
            let rows = word(payload, 0);
            set(payload, 8, rows + 1);
        };
        let room_past: &dyn Fn(&mut Vec<u8>) = &|payload: &mut Vec<u8>| set(payload, 0, room + 1);
        let changes = UNIT_0
            .iter()
            .map(|(case, change)| (*case, change as &dyn Fn(&mut Vec<u8>)));
        let more = [
            ("more entries than rows", entries_past),
            ("rows past the slot's room", room_past),
        ];
        for (case, change) in changes.chain(more) {
            let case = format!("{write:?}, {case}");
            let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
                if at == 0 {
                    change(payload);
                }
            });
            let (damage, load) = damaged(slot.load());
            assert_eq!(damage.first, UnitDamage::Content { unit: 0 }, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![0], vec![]), "{case}");
            assert!(cold(&load), "{case}: {load:?}");
        }
    }
}

fn every(units: &Units) -> Vec<Option<&[u8]>> {
    units.iter().map(|unit| Some(&unit[..])).collect()
}

#[test]
fn compact_units_that_contradict_each_other_or_unit_0_load_the_slot_cold() {
    for write in BOTH {
        let (full, least) = (capacity(write, SHAPE), capacity(write, 0));
        let entries = one_tenure(2 * full + 9, sized);
        let rows = entries.len();
        let plan = fixed(write, rows, SHAPE);
        let slot = Slot::whole(write, &entries, &plan);
        let present = twin(write, &entries);
        let last = plan.len() as u32;
        let mut cases: Vec<(&str, SlotLoad, UnitDamage, Vec<u32>)> = Vec::new();
        let content = |unit| UnitDamage::Content { unit };
        let mut mixed = slot.units.clone();
        mixed[1] = present[1].clone();
        cases.push((
            "a form-0 data unit",
            slot.read(&every(&mixed)),
            content(1),
            vec![],
        ));
        let mut mixed = slot.units.clone();
        mixed[2] = present[2].clone();
        let mut fed = every(&mixed);
        fed[0] = None;
        let load = slot.read(&fed);
        cases.push((
            "two forms beside an unread unit 0",
            load,
            content(2),
            vec![0],
        ));
        let short = [
            (SHAPE, least - 1),
            (SHAPE, full),
            (SHAPE, rows - least + 1 - full),
        ];
        let short = Slot::whole(write, &entries, &short);
        cases.push((
            "a short unit before the last",
            short.load(),
            content(1),
            vec![],
        ));
        for (case, more) in [
            ("rows above unit 0's count", false),
            ("rows below it", true),
        ] {
            let counted = if more { rows + 1 } else { rows - 1 } as u64;
            let changed = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
                if at == 0 {
                    set(payload, 0, counted);
                    set(payload, 8, counted.min(rows as u64));
                }
            });
            cases.push((case, changed.load(), content(last), vec![]));
        }
        let mut fed = every(&slot.units);
        fed[0] = None;
        let past = slot.read_in(2, &fed);
        cases.push(("rows past the slot's room", past, content(last), vec![0]));
        for (case, load, first, unread) in cases {
            let case = format!("{write:?}, {case}");
            let (damage, load) = damaged(load);
            assert_eq!(damage.first, first, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![], unread), "{case}");
            assert!(cold(&load), "{case}: {load:?}");
        }
    }
}

#[test]
fn a_compact_unit_of_another_capture_or_with_a_changed_byte_fails_before_its_rows() {
    for write in BOTH {
        let entries = one_tenure(2 * capacity(write, SHAPE) + 9, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        let slot = Slot::whole(write, &entries, &plan);
        let other = Slot::of((write, CAPTURE + 1), &entries, &plan, |_, _| ());
        let mut foreign = slot.units.clone();
        foreign[2] = other.units[2].clone();
        let mut flipped = slot.units.clone();
        flipped[2][UNIT_LEN / 2] ^= 1;
        for (case, units) in [("another capture", foreign), ("a changed byte", flipped)] {
            let case = format!("{write:?}, {case}");
            let (damage, load) = damaged(slot.read(&every(&units)));
            let failed = match damage.first {
                UnitDamage::Header { unit, .. } => unit == 2 && case.ends_with("capture"),
                UnitDamage::Chunk { unit } => unit == 2 && case.ends_with("byte"),
                _ => false,
            };
            assert!(failed, "{case}: {damage:?}");
            assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{case}");
        }
    }
}

fn torn_images() -> [Slot; 2] {
    let write = BlockWrite::Sealed;
    let new = one_tenure(13, sized);
    let old: Vec<CaptureEntry> = (new.iter().cloned())
        .map(|entry| CaptureEntry {
            version: 2,
            ..entry
        })
        .collect();
    let plan = fixed(write, new.len(), SHAPE);
    let image =
        |capture, entries: &[CaptureEntry]| Slot::of((write, capture), entries, &plan, |_, _| ());
    [image(5, &old), image(6, &new)]
}

#[test]
fn every_torn_landing_of_a_compact_unit_reads_old_new_or_unit_header_or_unit_chunk() {
    use super::sealed_tests::{LANDINGS, landings};
    let images = torn_images();
    for unit in 0..2 {
        let mut seen = [0u32; 2];
        for (mix, torn) in landings(&images[0].units[unit][..], &images[1].units[unit][..]) {
            for image in &images {
                let mut fed = every(&image.units);
                fed[unit] = Some(&torn);
                let slot = image.read(&fed);
                let (damage, load) = (slot.damage.clone(), slot.load());
                let case = format!("unit {unit}, landing {mix}, capture {}", image.capture);
                let whole = torn == image.units[unit][..];
                match damage {
                    None if whole => {
                        assert_eq!(load, GuardedLoad::Warm(image.outside(0)), "{case}")
                    }
                    Some(damage) if !whole => {
                        let first = matches!(
                            damage.first,
                            UnitDamage::Header { unit: at, .. } | UnitDamage::Chunk { unit: at }
                                if at as usize == unit
                        );
                        assert!(
                            first && damage.failed == [unit as u32],
                            "{case}: {damage:?}"
                        );
                        assert_eq!(load, GuardedLoad::Warm(image.outside(unit)), "{case}");
                    }
                    other => panic!("{case}: {other:?}"),
                }
                seen[usize::from(!whole)] += 1;
            }
        }
        assert_eq!(seen.iter().sum::<u32>(), 2 * LANDINGS);
        assert!(seen.iter().all(|&count| count > 0), "unit {unit}: {seen:?}");
    }
}

#[test]
fn a_whole_sector_mix_of_two_compact_units_reads_unit_chunk() {
    let images = torn_images();
    for unit in 0..2 {
        for split in 1..UNIT_LEN / 512 {
            let mut mix = images[0].units[unit].clone();
            mix[split * 512..].copy_from_slice(&images[1].units[unit][split * 512..]);
            let mut fed = every(&images[0].units);
            fed[unit] = Some(&mix[..]);
            let (damage, load) = damaged(images[0].read(&fed));
            let chunk = UnitDamage::Chunk { unit: unit as u32 };
            assert_eq!(
                (damage.first, damage.failed),
                (chunk, vec![unit as u32]),
                "{split}"
            );
            assert_eq!(load, GuardedLoad::Warm(images[0].outside(unit)), "{split}");
        }
    }
}

#[test]
fn a_form_0_slot_names_form_0_in_each_unit_and_loads_warm_at_both_strides() {
    let start = layout().1.header_bytes();
    for write in BOTH {
        let entries = varied(100);
        let units = twin(write, &entries);
        for (at, unit) in units.iter().enumerate() {
            let mut logical = unit.clone();
            if write == BlockWrite::Sealed {
                super::sector::gather(&mut logical);
            }
            let form = if at == 0 { 20..24 } else { 4..8 };
            assert_eq!(logical[start..][form], [0; 4], "{write:?}, unit {at}");
        }
        let load = whole(twin_load(write, &entries, &units));
        assert_eq!(load, GuardedLoad::Warm(canonical(entries)), "{write:?}");
    }
}

#[test]
fn a_torn_or_unread_compact_unit_loses_only_the_entries_with_a_row_on_it() {
    for write in BOTH {
        let mut entries = varied(60);
        let mut long = varied(61).pop().unwrap();
        long.extents = (0..150)
            .map(|at| ExtentLocator::new(100_000 + 8 * at, 1).unwrap().bits())
            .collect();
        entries.insert(30, long);
        let plan = widened(write, &rows_of(&entries));
        let slot = Slot::whole(write, &entries, &plan);
        assert!(slot.spans.len() >= 4, "{write:?}: {plan:?}");
        assert_eq!(loaded_len(&slot), entries.len());
        for unit in 1..slot.units.len() {
            let mut torn = slot.units.clone();
            torn[unit][UNIT_LEN - 1] ^= 1;
            let mut unread = every(&slot.units);
            unread[unit] = None;
            let chunk = UnitDamage::Chunk { unit: unit as u32 };
            let read = UnitDamage::Unread { unit: unit as u32 };
            for (case, load, first) in [
                ("torn", slot.read(&every(&torn)), chunk),
                ("unread", slot.read(&unread), read),
            ] {
                let case = format!("{write:?}, unit {unit} {case}");
                let (damage, load) = damaged(load);
                assert_eq!(damage.first, first, "{case}");
                assert_eq!(load, GuardedLoad::Warm(slot.outside(unit)), "{case}");
            }
        }
    }
}
