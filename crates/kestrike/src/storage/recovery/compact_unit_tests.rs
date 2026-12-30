//! At both row strides, compact checkpoint slots load the same entries as their form-0 twins.

use super::GuardedLoad;
use super::capture::CaptureEntry;
use super::checkpoint::{
    Checkpoint, Counted, Reread, SlotDecode, SlotLoad, UNIT_LEN, UnitDamage, Work, encode_counted,
    key, layout, rows_bound, run, sectored_key, units,
};
use super::checkpoint_tests::{
    Fed, SESSION, canonical, checkpoint, damaged, entries as varied, limits, settle, whole,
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

pub(crate) fn capacity(write: BlockWrite, mask: u8) -> usize {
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

/// The rows a decode charges for each named data unit.
const CHARGED: usize = 41;

/// The decoder's charge fixes the unit count at `ceil(rows / CHARGED)`. Each nonfinal unit holds the compact-unit
/// minimum of `capacity(write, 0)` rows.
fn charged(write: BlockWrite, rows: usize) -> Vec<usize> {
    let (units, least) = (rows.div_ceil(CHARGED), capacity(write, 0));
    let before = least * (units - 1);
    assert!(
        before < rows,
        "{rows} rows fill {units} units inside the charge"
    );
    let mut plan = vec![least; units - 1];
    plan.push(rows - before);
    plan
}

fn fixed(write: BlockWrite, rows: usize, mask: u8) -> Vec<(u8, usize)> {
    let plan = charged(write, rows).into_iter();
    plan.map(|held| (mask, held)).collect()
}

fn widened(write: BlockWrite, rows: &[Row]) -> Vec<(u8, usize)> {
    let mut at = 0;
    let plan = charged(write, rows.len()).into_iter().map(|held| {
        let (first, unit) = (rows[at], &rows[at..at + held]);
        let differs =
            (0..7).filter(|&bit| unit.iter().any(|row| row.fields[bit] != first.fields[bit]));
        at += held;
        (differs.fold(ALL, |mask, bit| mask & !(1 << bit)), held)
    });
    plan.collect()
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

pub(crate) fn unit_0(form: u32, rows: usize, entries: usize, units: usize) -> Vec<u8> {
    let mut payload = (rows as u64).to_le_bytes().to_vec();
    payload.extend_from_slice(&(entries as u64).to_le_bytes());
    payload.extend_from_slice(&(units as u32).to_le_bytes());
    payload.extend_from_slice(&form.to_le_bytes());
    payload
}

fn sealed(write: BlockWrite, capture: u32, at: usize, payload: &[u8]) -> Box<[u8; UNIT_LEN]> {
    sealed_under(write, checkpoint(capture), at, payload)
}

pub(crate) fn sealed_under(
    write: BlockWrite,
    checkpoint: Checkpoint,
    at: usize,
    payload: &[u8],
) -> Box<[u8; UNIT_LEN]> {
    let (_, layout) = layout();
    let start = layout.header_bytes();
    assert!(payload.len() <= room(write), "the payload fits its unit");
    let mut unit = Box::new([0; UNIT_LEN]);
    unit[start..start + payload.len()].copy_from_slice(payload);
    let allocation = u64::from(checkpoint.capture) << 32 | at as u64;
    let shard = checkpoint.shard;
    let key = match write {
        BlockWrite::Atomic => key(shard),
        BlockWrite::Sealed => {
            spread(&mut unit);
            let write = WriteId {
                session: checkpoint.session,
                sequence: allocation,
            };
            stamp(&mut unit[..], write);
            sectored_key(shard)
        }
    };
    let identity = RecordIdentity {
        key,
        allocation,
        session: checkpoint.session,
        version: u64::from(checkpoint.capture),
    };
    let first = ExtentPosition::FIRST;
    encode_header(Crc32c::detect(), &layout, &identity, first, &mut unit[..]).unwrap();
    unit
}

/// Unit 0 records the row, entry, and unit counts. Each `(mask, held)` in `plan` assigns the next `held` rows from
/// `entries` to one data unit with that mask.
fn payloads(
    write: BlockWrite,
    entries: &[CaptureEntry],
    plan: &[(u8, usize)],
) -> (Vec<Vec<u8>>, Vec<std::ops::Range<usize>>) {
    let rows = rows_of(entries);
    assert_eq!(plan.iter().map(|(_, held)| held).sum::<usize>(), rows.len());
    let mut payloads = vec![unit_0(1, rows.len(), entries.len(), plan.len() + 1)];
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
    (payloads, spans)
}

pub(crate) fn compact_slot(
    write: BlockWrite,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    plan: &[(u8, usize)],
) -> Units {
    let (payloads, _) = payloads(write, entries, plan);
    let units = payloads.iter().enumerate();
    units
        .map(|(at, payload)| sealed_under(write, checkpoint, at, payload))
        .collect()
}

pub(crate) type Units = Vec<Box<[u8; UNIT_LEN]>>;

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
        let (payloads, spans) = payloads(write, entries, plan);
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
        read(self.write, (self.capture, slot_units), units, 1)
    }

    fn load(&self) -> SlotLoad {
        self.read(&every(&self.units))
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

pub(crate) fn twin(write: BlockWrite, entries: &[CaptureEntry]) -> Units {
    let members = (entries, Counted::of(entries));
    let crc = (Crc32c::detect(), write);
    encode_counted(crc, checkpoint(CAPTURE), members, u32::MAX, &mut Vec::new()).unwrap()
}

fn twin_load(write: BlockWrite, entries: &[CaptureEntry], units: &Units) -> SlotLoad {
    read(write, (CAPTURE, units_of_rows(entries)), &every(units), 1)
}

pub(crate) fn read(
    write: BlockWrite,
    (capture, slot_units): (u32, u32),
    units: &[Option<&[u8]>],
    window: usize,
) -> SlotLoad {
    let mut fed = Fed::in_slot(write, (units.len(), slot_units), (READER, capture));
    let mut at = 0;
    while at < units.len() {
        let run = (units[at..].iter().take(window)).take_while(|unit| unit.is_some());
        let run: Units = run
            .map(|unit| Box::new(unit.unwrap().try_into().unwrap()))
            .collect();
        match run.len() {
            0 => fed.land(at, &[]),
            held => fed.land_window(at, &run[..held]),
        }
        at += run.len().max(1);
    }
    fed.finish()
}

pub(crate) fn logical(write: BlockWrite, unit: &[u8; UNIT_LEN]) -> Vec<u8> {
    let mut whole = Box::new(*unit);
    if write == BlockWrite::Sealed {
        super::sector::gather(&mut whole);
    }
    let start = layout().1.header_bytes();
    whole[start..start + room(write)].to_vec()
}

fn units_of_rows(entries: &[CaptureEntry]) -> u32 {
    units(rows_of(entries).len() as u64) as u32
}

fn every(units: &Units) -> Vec<Option<&[u8]>> {
    units.iter().map(|unit| Some(&unit[..])).collect()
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

fn distinct(count: usize, extents: u64) -> Vec<CaptureEntry> {
    let mut entries: Vec<CaptureEntry> = (0..count)
        .map(|at| {
            let wide = at as u64;
            let mut entry = entry(
                at,
                TENURES[at % 3],
                0x0001_0000 + 0x0101 * at as u32,
                sized(at),
            );
            entry.version = 0x1122_3344_5566_7700 + wide;
            entry.deadline_ns = 0x0102_0304_0506_0708 + wide * 0x0001_0000_0001;
            entry.extents = (0..1 + wide % 3)
                .map(|extent| {
                    ExtentLocator::new(64 * wide + 8 * extent, 1)
                        .unwrap()
                        .bits()
                })
                .collect();
            entry
        })
        .collect();
    let mut long = entry(count, SESSION, 0x00ab_cdef, 3000);
    long.extents = (0..extents)
        .map(|extent| ExtentLocator::new(200_000 + 8 * extent, 1).unwrap().bits())
        .collect();
    entries.insert(count / 2, long);
    entries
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
    for write in BOTH {
        for mask in 0..=ALL {
            let held = capacity(write, mask);
            let case = format!("{write:?}, mask {mask:#04x}");
            assert!(
                capacity(write, 0) <= held && held <= capacity(write, ALL),
                "{case}"
            );
            let entries = one_tenure(held + 1, |_| 2048);
            let plan = [(mask, held), (mask, 1)];
            let slot = Slot::whole(write, &entries, &plan);
            let load = whole(slot.load());
            assert_eq!(
                load,
                GuardedLoad::Warm(canonical(entries.clone())),
                "{case}"
            );
            let above = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
                if at == 1 {
                    payload[..4].copy_from_slice(&(held as u32 + 1).to_le_bytes());
                }
            });
            let (damage, _) = damaged(above.load());
            let content = UnitDamage::Content { unit: 1 };
            assert_eq!((damage.first, damage.failed), (content, vec![1]), "{case}");
        }
    }
}

/// For each stride, the form-0 twin serves as the load oracle for fixed masks `SHAPE`, `ALL`, and `0` and for the
/// per-unit masks selected by `widened` over three tenures of different lifetimes.
#[test]
fn compact_slots_of_both_strides_load_their_form_0_twins_entries() {
    enum Sessions {
        EveryUnit,
        FewerThanUnits,
        Any,
    }
    for write in BOTH {
        let least = capacity(write, 0);
        let shape = one_tenure(200, sized);
        let all = one_tenure(200, |_| 2048);
        let (none, wide) = (varied(100), distinct(40, 40));
        let (long, short) = (three_tenures(200, least), three_tenures(200, 20));
        let fixed = |entries: &[CaptureEntry], mask| fixed(write, rows_of(entries).len(), mask);
        let widened = |entries: &[CaptureEntry]| widened(write, &rows_of(entries));
        for (case, entries, plan, sessions) in [
            (
                "the shape's mask",
                &shape,
                fixed(&shape, SHAPE),
                Sessions::Any,
            ),
            ("every field stated", &all, fixed(&all, ALL), Sessions::Any),
            ("mask 0", &none, fixed(&none, 0), Sessions::Any),
            (
                "distinct fields, mask 0",
                &wide,
                fixed(&wide, 0),
                Sessions::Any,
            ),
            (
                "distinct fields",
                &wide,
                widened(&wide),
                Sessions::FewerThanUnits,
            ),
            (
                "three tenures, long runs",
                &long,
                widened(&long),
                Sessions::EveryUnit,
            ),
            (
                "three tenures, short runs",
                &short,
                widened(&short),
                Sessions::FewerThanUnits,
            ),
        ] {
            let case = format!("{write:?}, {case}");
            let present = twin(write, entries);
            let twin = whole(twin_load(write, entries, &present));
            let expected = GuardedLoad::Warm(canonical(entries.clone()));
            assert_eq!(twin, expected, "{case}");
            let slot = Slot::whole(write, entries, &plan);
            assert_eq!(whole(slot.load()), twin, "{case}");
            assert_eq!(slot.units.len(), present.len(), "{case}");
            let before_last = &plan[..plan.len() - 1];
            let held = before_last.iter().all(|&(_, held)| held == least);
            assert!(held, "{case}: {plan:?}");
            let stated = plan.iter().filter(|&&(mask, _)| mask & 1 == 1).count();
            match sessions {
                Sessions::EveryUnit => assert_eq!(stated, plan.len(), "{case}: {plan:?}"),
                Sessions::FewerThanUnits => assert!(stated < plan.len(), "{case}: {plan:?}"),
                Sessions::Any => {}
            }
        }
    }
}

fn cold(load: &GuardedLoad) -> bool {
    let stale = super::LoadRefusal::StaleWrite;
    matches!(load, GuardedLoad::Cold { refusal, .. } if *refusal == stale)
}

type Change = (&'static str, fn(&mut Vec<u8>));

type Plant<'a> = (&'a str, &'a dyn Fn(&mut Vec<u8>), u32);

/// Under [`SHAPE`], the stated index follows the form word, session, cache version, deadline and lifetime, and the
/// stated count follows the index.
const INDEX: usize = 8 + 8 + 8 + 8 + 4;

const DATA: [Change; 13] = [
    ("form 2", |payload| payload[4] = 2),
    ("form 255", |payload| payload[4] = 255),
    ("mask bit 7", |payload| payload[5] |= 0x80),
    ("byte 6", |payload| payload[6] = 1),
    ("byte 7", |payload| payload[7] = 0x80),
    ("zero rows", |payload| payload[..4].fill(0)),
    ("zero rows and none held", |payload| {
        payload[..4].fill(0);
        payload.truncate(INDEX + 4);
    }),
    ("a row count above every capacity", |payload| {
        payload[..4].copy_from_slice(&82u32.to_le_bytes())
    }),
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
        let entries = one_tenure(243, sized);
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

const UNIT_0: [Change; 11] = [
    ("form 2", |payload| payload[20] = 2),
    ("a form word above 1", |payload| payload[23] = 1),
    ("a stated-parts word above 3", |payload| payload.push(4)),
    ("a byte after a zero key pair word", |payload| {
        payload.resize(32, 0);
        payload.push(1);
    }),
    ("a byte after the key pair", |payload| {
        payload.push(1);
        payload.resize(48, 0);
        payload.push(1);
    }),
    ("a hand's session behind a clear hand bit", |payload| {
        payload.push(1);
        payload.resize(56, 0);
        payload.push(1);
    }),
    ("a hand's slot past 32 bits", |payload| {
        payload.push(2);
        payload.resize(52, 0);
        payload.push(1);
    }),
    ("a byte after the hand", |payload| {
        payload.push(3);
        payload.resize(64, 0);
        payload.push(1);
    }),
    ("rows that need more units", |payload| set(payload, 0, 163)),
    ("rows that span fewer units", |payload| {
        set(payload, 0, 41);
        set(payload, 8, 41);
    }),
    ("more entries than rows", |payload| {
        let rows = word(payload, 0);
        set(payload, 8, rows + 1);
    }),
];

#[test]
fn a_compact_unit_0_of_another_form_or_counts_out_of_range_loads_the_slot_cold() {
    for write in BOTH {
        let entries = one_tenure(82, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        assert_eq!(plan.len(), 2);
        let slot_units = units_of_rows(&entries);
        let room = u64::from(slot_units - 1) * 41;
        let room_past: &dyn Fn(&mut Vec<u8>) = &|payload: &mut Vec<u8>| set(payload, 0, room + 1);
        let sealed_span: &dyn Fn(&mut Vec<u8>) = &|payload: &mut Vec<u8>| set(payload, 0, 159);
        let mut changes: Vec<Plant> = (UNIT_0.iter())
            .map(|(case, change)| (*case, change as &dyn Fn(&mut Vec<u8>), 4 * slot_units))
            .collect();
        let mut more: Vec<Plant> = vec![("rows past the slot's room", room_past, slot_units)];
        if write == BlockWrite::Sealed {
            more.push((
                "rows that need more units behind the tags",
                sealed_span,
                4 * slot_units,
            ));
        }
        changes.append(&mut more);
        for (case, change, slot_units) in changes {
            let case = format!("{write:?}, {case}");
            let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
                if at == 0 {
                    change(payload);
                }
            });
            let (damage, load) = damaged(slot.read_in(slot_units, &every(&slot.units)));
            assert_eq!(damage.first, UnitDamage::Content { unit: 0 }, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![0], vec![]), "{case}");
            assert!(cold(&load), "{case}: {load:?}");
        }
        let counted = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 0 {
                payload[16] += 1;
                payload[20] = 2;
            }
        });
        let (damage, load) = damaged(counted.load());
        let (recorded, named) = (4, 3);
        assert_eq!(
            damage.first,
            UnitDamage::Units { recorded, named },
            "{write:?}"
        );
        assert!(cold(&load), "{write:?}: {load:?}");
    }
}

#[test]
fn a_compact_slot_whose_unit_0_states_a_key_pair_routes_every_entry_under_that_pair() {
    use super::key_pair_tests::{hasher_of, routed_by, writer};
    for write in BOTH {
        let entries = one_tenure(82, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        let [k0, k1] = writer().words();
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 0 {
                payload.extend_from_slice(&1u64.to_le_bytes());
                payload.extend_from_slice(&k0.to_le_bytes());
                payload.extend_from_slice(&k1.to_le_bytes());
            }
        });
        let load = slot.load();
        assert_eq!(load.damage, None, "{write:?}");
        assert_eq!(
            (load.pair, load.verdict),
            (Some(writer()), Ok(())),
            "{write:?}"
        );
        assert_eq!(
            routed_by(&load, &hasher_of(writer())),
            canonical(entries),
            "{write:?}"
        );
    }
}

#[test]
fn compact_units_that_contradict_each_other_or_unit_0_load_the_slot_cold() {
    for write in BOTH {
        let (full, least) = (capacity(write, SHAPE), capacity(write, 0));
        let entries = one_tenure(200, sized);
        let rows = entries.len();
        let plan = fixed(write, rows, SHAPE);
        let slot = Slot::whole(write, &entries, &plan);
        let present = twin(write, &entries);
        assert_eq!(slot.units.len(), present.len());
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
        let rest = rows - 4 * least;
        let short = [
            (SHAPE, least - 1),
            (SHAPE, least + 1),
            (SHAPE, least),
            (SHAPE, least),
            (SHAPE, rest),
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
        let dense = [(SHAPE, full), (SHAPE, full), (SHAPE, rows - 2 * full)];
        let dense = Slot::whole(write, &entries, &dense);
        let mut fed = every(&dense.units);
        fed[0] = None;
        let past = dense.read(&fed);
        cases.push(("rows past the charge", past, content(3), vec![0]));
        fed[3] = None;
        let past = dense.read(&fed);
        cases.push((
            "rows past the charge beside an unread last unit",
            past,
            content(2),
            vec![0, 3],
        ));
        let mut compact = present.clone();
        compact[1] = slot.units[1].clone();
        cases.push((
            "a compact unit in a form-0 slot",
            twin_load(write, &entries, &compact),
            content(1),
            vec![],
        ));
        let mut named = present.clone();
        let mut payload = logical(write, &present[0]);
        payload[20] = 1;
        named[0] = sealed(write, CAPTURE, 0, &payload);
        let shorts = [([least + 1, least - 1], 1), ([least - 1, least + 1], 2)];
        for (lead, form_0) in shorts {
            let plan = (lead.into_iter().chain([least, least, rest])).map(|held| (SHAPE, held));
            let mut units = Slot::whole(write, &entries, &plan.collect::<Vec<_>>()).units;
            units[form_0] = present[form_0].clone();
            cases.push((
                "a short unit beside a form-0 unit",
                twin_load(write, &entries, &units),
                content(1),
                vec![],
            ));
        }
        cases.push((
            "a form-0 slot whose unit 0 names form 1",
            twin_load(write, &entries, &named),
            content(1),
            vec![],
        ));
        for (case, load, first, unread) in cases {
            let case = format!("{write:?}, {case}");
            assert_eq!(load.cause, Some(super::LoadCause::Saved), "{case}");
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
        let entries = one_tenure(200, sized);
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
    torn_landings_read_old_new_or_unit_header_or_unit_chunk(&torn_images(), 0..2);
}

fn torn_landings_read_old_new_or_unit_header_or_unit_chunk(
    images: &[Slot; 2],
    units: std::ops::Range<usize>,
) {
    use super::sealed_tests::{LANDINGS, landings};
    for unit in units {
        let mut seen = [0u32; 2];
        for (mix, torn) in landings(&images[0].units[unit][..], &images[1].units[unit][..]) {
            for image in images {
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
    for write in BOTH {
        let entries = varied(100);
        let units = twin(write, &entries);
        for (at, unit) in units.iter().enumerate() {
            let written = crate::storage::CHECKPOINT_WRITTEN_FORM.to_le_bytes();
            let form = if at == 0 { 20..24 } else { 4..8 };
            assert_eq!(logical(write, unit)[form], written, "{write:?}, unit {at}");
        }
        let load = whole(twin_load(write, &entries, &units));
        assert_eq!(load, GuardedLoad::Warm(canonical(entries)), "{write:?}");
    }
}

#[test]
fn a_torn_or_unread_compact_unit_loses_only_the_entries_with_a_row_on_it() {
    for write in BOTH {
        let mut entries = varied(40);
        let mut long = varied(41).pop().unwrap();
        long.extents = (0..75)
            .map(|at| ExtentLocator::new(100_000 + 8 * at, 1).unwrap().bits())
            .collect();
        entries.insert(20, long);
        let plan = widened(write, &rows_of(&entries));
        let slot = Slot::whole(write, &entries, &plan);
        let units = slot.units.len();
        assert!(slot.spans.len() >= 4, "{write:?}: {plan:?}");
        assert_eq!(loaded_len(&slot), entries.len());
        let place = (CAPTURE, units_of_rows(&entries));
        for unit in 1..units {
            let mut torn = slot.units.clone();
            torn[unit][UNIT_LEN - 1] ^= 1;
            let chunk = UnitDamage::Chunk { unit: unit as u32 };
            for window in [1, 2, 3, units] {
                let case = format!("{write:?}, unit {unit} torn in windows of {window}");
                let (damage, load) = damaged(read(write, place, &every(&torn), window));
                assert_eq!(damage.first, chunk, "{case}");
                assert_eq!(
                    (&damage.failed, &damage.unread),
                    (&vec![unit as u32], &vec![]),
                    "{case}"
                );
                assert_eq!(load, GuardedLoad::Warm(slot.outside(unit)), "{case}");
            }
            for gap in [1, 2].into_iter().filter(|gap| unit + gap <= units) {
                let lost = unit as u32..(unit + gap) as u32;
                let mut unread = every(&slot.units);
                unread[unit..unit + gap].fill(None);
                let case = format!("{write:?}, units {lost:?} unread");
                let (damage, load) = damaged(slot.read(&unread));
                assert_eq!(
                    damage.first,
                    UnitDamage::Unread { unit: unit as u32 },
                    "{case}"
                );
                assert_eq!(
                    (damage.failed, damage.unread),
                    (vec![], lost.clone().collect()),
                    "{case}"
                );
                let kept = (slot.outside(unit).into_iter()).filter(|entry| {
                    lost.clone()
                        .all(|at| slot.outside(at as usize).contains(entry))
                });
                assert_eq!(load, GuardedLoad::Warm(kept.collect()), "{case}");
            }
        }
    }
}

#[test]
fn a_cut_entry_resuming_outside_the_rows_an_unread_compact_unit_holds_loads_cold() {
    const LONG: usize = 190;
    for write in BOTH {
        let (least, run) = (capacity(write, 0), capacity(write, ALL & !(1 << 5)));
        let mut entries = one_tenure(10, sized);
        let mut long = entry(10, SESSION, 60_000, 2048);
        long.extents = (0..LONG as u64)
            .map(|at| ExtentLocator::new(100_000 + 8 * at, 1).unwrap().bits())
            .collect();
        entries.push(long);
        let plan = fixed(write, rows_of(&entries).len(), 0);
        assert!(plan.len() > 3 && plan[..3].iter().all(|&(_, held)| held == least));
        let resumed = |gap: usize| {
            let shift = |index: u16| (index as isize + gap as isize - least as isize) as u16;
            let count = shift(LONG as u16);
            Slot::of((write, CAPTURE), &entries, &plan, move |at, payload| {
                let (from, shifted) = match at {
                    0 | 2 => return,
                    1 => (10, false),
                    _ => (0, true),
                };
                let held = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
                for row in from..held {
                    let at = 8 + row * row_len(0) + 78;
                    let index = u16::from_le_bytes([payload[at], payload[at + 1]]);
                    let index = if shifted { shift(index) } else { index };
                    payload[at..at + 2].copy_from_slice(&index.to_le_bytes());
                    payload[at + 2..at + 4].copy_from_slice(&count.to_le_bytes());
                }
            })
        };
        for gap in [
            least - 1,
            least,
            least + 1,
            least + 5,
            least + 6,
            run,
            run + 1,
        ] {
            let slot = resumed(gap);
            let mut fed = every(&slot.units);
            (fed[0], fed[2]) = (None, None);
            let mut torn = slot.units.clone();
            torn[0][UNIT_LEN - 1] ^= 1;
            torn[2][UNIT_LEN - 1] ^= 1;
            let mut counted = slot.units.clone();
            counted[2][UNIT_LEN - 1] ^= 1;
            let place = (CAPTURE, units_of_rows(&entries));
            let whole_window = slot.units.len();
            let charged = (least..=least + 5).contains(&gap);
            for (how, load, lost, warm) in [
                ("unread", slot.read(&fed), (vec![], vec![0, 2]), charged),
                (
                    "torn in windows of 1",
                    read(write, place, &every(&torn), 1),
                    (vec![0, 2], vec![]),
                    charged,
                ),
                (
                    "torn in one window",
                    read(write, place, &every(&torn), whole_window),
                    (vec![0, 2], vec![]),
                    charged,
                ),
                (
                    "torn beside an intact unit 0",
                    read(write, place, &every(&counted), 1),
                    (vec![2], vec![]),
                    gap == least,
                ),
                (
                    "torn beside an intact unit 0 in one window",
                    read(write, place, &every(&counted), whole_window),
                    (vec![2], vec![]),
                    gap == least,
                ),
            ] {
                let case = format!("{write:?}, resumed {gap} rows past the cut, {how}");
                let (damage, load) = damaged(load);
                assert_eq!((damage.failed, damage.unread), lost, "{case}");
                match warm {
                    true => assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{case}"),
                    false => assert!(cold(&load), "{case}: {load:?}"),
                }
            }
        }
    }
}

#[test]
fn a_row_resuming_a_cut_entry_one_entry_s_run_on_loads_warm_at_the_charge_and_cold_past_it() {
    let write = BlockWrite::Sealed;
    let shared = ALL & !(1 << 5);
    let (least, run) = (capacity(write, 0), capacity(write, shared));
    assert_eq!(least + run + 1, 3 * CHARGED);
    for (tail, warm) in [(1, true), (2, false)] {
        let entries = long_entries(&[1, least - 1 + run + tail]);
        let plan = [(0, least), (shared, run), (shared, tail)];
        let slot = Slot::whole(write, &entries, &plan);
        assert_eq!(slot.units.len(), 4);
        let mut fed = every(&slot.units);
        (fed[0], fed[2]) = (None, None);
        let case = format!("{} rows proven", least + run + tail);
        let (damage, load) = damaged(slot.read_in(4, &fed));
        assert_eq!(
            (damage.failed, damage.unread),
            (vec![], vec![0, 2]),
            "{case}"
        );
        match warm {
            true => assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{case}"),
            false => {
                assert_eq!(damage.first, UnitDamage::Content { unit: 3 }, "{case}");
                assert!(cold(&load), "{case}: {load:?}");
            }
        }
    }
}

#[test]
fn a_row_after_an_unread_compact_unit_past_one_entry_s_rows_there_loads_cold() {
    for write in BOTH {
        let (run, shared) = (capacity(write, ALL & !(1 << 5)), ALL & !(1 << 5));
        let mut long = entry(0, SESSION, 60_000, 2048);
        long.extents = (0..run as u64 + 2)
            .map(|at| ExtentLocator::new(100_000 + 8 * at, 1).unwrap().bits())
            .collect();
        let entries = vec![long, entry(1, SESSION, 60_000, 2048)];
        let plan = [(shared, run), (0, 3)];
        let place = (CAPTURE, units_of_rows(&entries));
        assert_eq!(place.1, 3, "{write:?}");
        for (past, warm) in [(0, true), (1, false)] {
            let slot = Slot::of((write, CAPTURE), &entries, &plan, move |at, payload| {
                if at != 2 {
                    return;
                }
                for row in 0..2 {
                    let at = 8 + row * row_len(0) + 78;
                    let index = u16::from_le_bytes([payload[at], payload[at + 1]]) + past;
                    payload[at..at + 2].copy_from_slice(&index.to_le_bytes());
                    let count = run as u16 + 2 + past;
                    payload[at + 2..at + 4].copy_from_slice(&count.to_le_bytes());
                }
            });
            let mut unread = every(&slot.units);
            (unread[0], unread[1]) = (None, None);
            let mut torn = slot.units.clone();
            torn[1][UNIT_LEN - 1] ^= 1;
            let mut beside = every(&torn);
            beside[0] = None;
            for (how, load, lost) in [
                (
                    "units 0 and 1 unread",
                    slot.read(&unread),
                    (vec![], vec![0, 1]),
                ),
                (
                    "unit 1 torn, unit 0 unread",
                    read(write, place, &beside, 1),
                    (vec![1], vec![0]),
                ),
                (
                    "unit 1 torn",
                    read(write, place, &every(&torn), 1),
                    (vec![1], vec![]),
                ),
                (
                    "unit 1 torn, one window",
                    read(write, place, &every(&torn), 3),
                    (vec![1], vec![]),
                ),
            ] {
                let case = format!("{write:?}, {past} rows past the run, {how}");
                let (damage, load) = damaged(load);
                assert_eq!((damage.failed, damage.unread), lost, "{case}");
                match warm {
                    true => assert_eq!(load, GuardedLoad::Warm(slot.outside(1)), "{case}"),
                    false => assert!(cold(&load), "{case}: {load:?}"),
                }
            }
        }
    }
}

#[test]
fn an_entry_cut_before_an_unread_last_compact_unit_counts_its_rest_toward_the_charge() {
    for write in BOTH {
        let least = capacity(write, 0);
        let room = 2 * CHARGED - least;
        for (rest, warm) in [(room, true), (room + 1, false)] {
            let mut entries = one_tenure(least - 1, sized);
            let mut long = entry(least - 1, SESSION, 60_000, 2048);
            long.extents = (0..rest as u64 + 1)
                .map(|at| ExtentLocator::new(100_000 + 8 * at, 1).unwrap().bits())
                .collect();
            entries.push(long);
            let slot = Slot::whole(write, &entries, &[(0, least), (0, rest)]);
            let mut unread = every(&slot.units);
            (unread[0], unread[2]) = (None, None);
            let case = format!("{write:?}, {rest} rows after the cut");
            let (damage, load) = damaged(slot.read(&unread));
            assert_eq!(
                (damage.failed, damage.unread),
                (vec![], vec![0, 2]),
                "{case}"
            );
            match warm {
                true => assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{case}"),
                false => assert!(cold(&load), "{case}: {load:?}"),
            }
        }
    }
}

#[test]
fn a_compact_row_whose_own_index_reaches_its_count_adds_no_row() {
    for write in BOTH {
        let entries = distinct(40, 40);
        let plan = fixed(write, rows_of(&entries).len(), 0);
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 2 {
                let count = [payload[8 + 80], payload[8 + 81]];
                payload[8 + 78..8 + 80].copy_from_slice(&count);
            }
        });
        let (damage, load) = damaged(slot.load());
        let content = UnitDamage::Content { unit: 2 };
        assert_eq!(
            (damage.first, damage.failed),
            (content, vec![2]),
            "{write:?}"
        );
        assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{write:?}");
    }
}

#[test]
fn a_compact_slot_read_under_the_other_block_write_fails_every_unit_as_the_other_encoding() {
    for (write, other) in [
        (BlockWrite::Sealed, BlockWrite::Atomic),
        (BlockWrite::Atomic, BlockWrite::Sealed),
    ] {
        let entries = one_tenure(200, sized);
        let slot = Slot::whole(write, &entries, &fixed(write, entries.len(), SHAPE));
        let load = read(
            other,
            (CAPTURE, units_of_rows(&entries)),
            &every(&slot.units),
            1,
        );
        let (damage, _) = damaged(load);
        let every_unit: Vec<u32> = (0..slot.units.len() as u32).collect();
        assert_eq!(damage.failed, every_unit, "{write:?}");
        assert!(damage.other, "{write:?}: {damage:?}");
        assert_eq!(damage.cause(), super::LoadCause::Limit, "{write:?}");
    }
}

#[test]
fn a_compact_slot_past_its_room_decodes_within_its_charged_bytes() {
    assert_eq!(
        (rows_bound(3, 10), rows_bound(10, 10), rows_bound(10, 3)),
        (82, 369, 82)
    );
    let write = BlockWrite::Atomic;
    let units = 1001;
    let entries = one_tenure((units - 1) * capacity(write, ALL), |_| 2048);
    let full = vec![(ALL, capacity(write, ALL)); units - 1];
    let slot = Slot::whole(write, &entries, &full);
    assert_eq!(slot.units.len(), units, "every data unit full");
    let named = units as u32;
    let charged = SlotDecode::bytes((named, named), &limits(), 4, (1, UNIT_LEN)).unwrap();
    for unread in [false, true] {
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        let mut fed = Fed::in_slot(write, (units, named), (READER, CAPTURE));
        for at in 0..units {
            match at == 0 && unread {
                true => fed.land(at, &[]),
                false => fed.land(at, &slot.units[at][..]),
            }
            assert_eq!(fed.decode.released(), at + 1, "unread {unread}, unit {at}");
        }
        let load = fed.finish();
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        let (_, load) = damaged(load);
        assert!(cold(&load), "unread {unread}");
        assert!(
            peak <= charged,
            "unread {unread}: {peak} heap bytes at the peak beside {charged} charged"
        );
    }
}

#[test]
fn a_compact_slot_at_its_charge_held_whole_decodes_within_its_charged_bytes() {
    let write = BlockWrite::Atomic;
    let (units, slot_units) = (6, 1000);
    let entries = one_tenure(205, |_| 2048);
    let slot = Slot::whole(write, &entries, &fixed(write, entries.len(), ALL));
    assert_eq!(
        slot.units.len(),
        units,
        "the slot names the units its rows need at 41 a unit"
    );
    let count = entries.len();
    let limits = super::LoadLimits {
        payload_end: 8 * count as u64 + 8,
        slot_count: count + 1,
        n_max: count + 1,
        ..limits()
    };
    let named = units as u32;
    assert_eq!(rows_bound(named, slot_units), count as u128);
    let charged = SlotDecode::bytes((named, slot_units), &limits, 4, (units, UNIT_LEN)).unwrap();
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let mut fed = Fed::in_slot_under(write, (units, slot_units), (READER, CAPTURE), limits);
    for at in std::iter::once(0).chain((1..units).rev()) {
        fed.land(at, &slot.units[at][..]);
    }
    let load = fed.finish();
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    assert_eq!(whole(load), GuardedLoad::Warm(canonical(entries)));
    assert!(
        peak <= charged,
        "{peak} heap bytes at the peak beside {charged} charged"
    );
}

#[test]
fn a_compact_unit_0_count_past_what_a_torn_unit_can_hold_loads_cold() {
    for write in BOTH {
        let least = capacity(write, 0);
        let entries = one_tenure(200, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        let decoded = (entries.len() - plan[1].1) as u64;
        for (counted, warm) in [
            (200, true),
            (205, true),
            (decoded + least as u64 - 1, false),
        ] {
            let case = format!("{write:?}, unit 0 counts {counted} rows");
            let mut slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
                if at == 0 {
                    set(payload, 0, counted);
                    set(payload, 8, counted);
                }
            });
            slot.units[2][UNIT_LEN - 1] ^= 1;
            let (damage, load) = damaged(slot.load());
            assert_eq!(damage.first, UnitDamage::Chunk { unit: 2 }, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![2], vec![]), "{case}");
            match warm {
                true => assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{case}"),
                false => assert!(cold(&load), "{case}: {load:?}"),
            }
        }
    }
}

#[test]
fn a_compact_unit_whose_last_row_is_malformed_adds_none_of_its_rows() {
    for write in BOTH {
        let entries = one_tenure(200, sized);
        let plan = fixed(write, entries.len(), 0);
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 2 {
                let last = 8 + (plan[1].1 - 1) * row_len(0) + 80;
                payload[last..last + 2].fill(0);
            }
        });
        let (damage, load) = damaged(slot.load());
        let content = UnitDamage::Content { unit: 2 };
        assert_eq!(
            (damage.first, damage.failed),
            (content, vec![2]),
            "{write:?}"
        );
        assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{write:?}");
    }
}

#[test]
fn a_compact_slot_at_its_charge_loads_warm_and_one_row_past_it_loads_cold() {
    for write in BOTH {
        let full = capacity(write, SHAPE);
        let at_charge = one_tenure(2 * CHARGED, sized);
        let slot = Slot::whole(write, &at_charge, &fixed(write, at_charge.len(), SHAPE));
        assert_eq!(slot.units.len(), 3, "{write:?}");
        assert_eq!(slot.load().damage, None, "{write:?}");
        assert_eq!(
            whole(slot.load()),
            GuardedLoad::Warm(canonical(at_charge)),
            "{write:?}"
        );
        let past = one_tenure(2 * CHARGED + 1, sized);
        let plan = [(SHAPE, full), (SHAPE, past.len() - full)];
        let slot = Slot::whole(write, &past, &plan);
        let (damage, load) = damaged(slot.load());
        assert_eq!(damage.first, UnitDamage::Content { unit: 0 }, "{write:?}");
        assert!(cold(&load), "{write:?}: {load:?}");
        let mut fed = every(&slot.units);
        fed[0] = None;
        let (damage, load) = damaged(slot.read(&fed));
        assert_eq!(damage.first, UnitDamage::Content { unit: 2 }, "{write:?}");
        assert_eq!(damage.unread, [0], "{write:?}");
        assert!(cold(&load), "{write:?}: {load:?}");
    }
}

#[test]
fn a_compact_slot_whose_decoded_rows_pass_its_charge_keeps_no_entry_of_a_window_joined_past_it() {
    use super::checkpoint::split_reads;
    use super::checkpoint_tests::loaded;
    for write in BOTH {
        let one = one_tenure(CHARGED + 1, sized);
        let slot = Slot::whole(write, &one, &[(SHAPE, one.len())]);
        assert_eq!(slot.units.len(), 2, "{write:?}");
        let (_, load) = damaged(slot.load());
        assert!(cold(&load), "{write:?}: {load:?}");
        assert_eq!(
            loaded(load),
            [],
            "{write:?}: the one data unit's 42 rows pass the 41 charged"
        );
        let least = capacity(write, 0);
        let two = one_tenure(2 * CHARGED + 1, sized);
        let plan = [(SHAPE, least), (SHAPE, two.len() - least)];
        let slot = Slot::whole(write, &two, &plan);
        assert_eq!(slot.units.len(), 3, "{write:?}");
        assert_eq!(
            split_reads(3, units_of_rows(&two), 2),
            1,
            "{write:?}: the count of three named units leaves the slot within its charge"
        );
        let (_, load) = damaged(slot.load());
        assert!(cold(&load), "{write:?}: {load:?}");
        assert_eq!(
            loaded(load),
            slot.outside(2),
            "{write:?}: the first data unit's windows keep their entries, and the second takes the rows to 83, past the 82 charged"
        );
    }
}

#[test]
fn an_empty_compact_slot_loads_warm_with_no_entry() {
    for write in BOTH {
        let slot = Slot::whole(write, &[], &[]);
        assert_eq!(slot.units.len(), 1);
        let load = slot.load();
        assert_eq!(load.damage, None, "{write:?}");
        assert_eq!(whole(load), GuardedLoad::Warm(Vec::new()), "{write:?}");
    }
}

#[test]
fn a_one_unit_checkpoint_charges_one_held_window_s_rows_and_a_spare_its_bytes() {
    let limits = limits();
    let len = 4 * UNIT_LEN;
    let at = |units: u32, windows| {
        SlotDecode::bytes((units, units), &limits, 4, (windows, len)).unwrap()
    };
    let buffer = at(1, 2) - at(1, 1);
    assert_eq!(
        at(1, 32) - at(1, 1),
        31 * buffer,
        "the windows past a unit's own hold no rows"
    );
    let rows = at(1000, 2) - at(1000, 1) - buffer;
    assert!(rows > 0, "each window of a wide checkpoint holds rows");
    let window = |units: u32| at(units, 1) - at(units, 0);
    assert_eq!(
        window(4),
        buffer + rows,
        "a window of four named units holds a full window's rows"
    );
    let unit = window(2) - window(1);
    assert!(unit > 0, "each named unit of a window holds rows");
    assert_eq!(
        window(4) - window(1),
        3 * unit,
        "the window a one-unit checkpoint lies in holds that one unit's rows"
    );
    let spare = |len| SlotDecode::bytes((1, 1), &limits, 4, (0, len)).unwrap();
    assert_eq!(
        spare(2 * UNIT_LEN) - spare(UNIT_LEN),
        super::checkpoint::SPARES * UNIT_LEN
    );
}

#[test]
fn a_compact_slot_with_a_data_unit_naming_form_0_that_fails_its_checks_loads_cold() {
    for (write, reserved) in BOTH
        .into_iter()
        .flat_map(|write| [(write, 5), (write, 6), (write, 7)])
    {
        let entries = one_tenure(200, sized);
        let plan = fixed(write, entries.len(), SHAPE);
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 2 {
                payload[4] = 0;
                payload[reserved] |= 1;
            }
        });
        let write = format!("{write:?}, byte {reserved} set");
        let load = slot.load();
        assert_eq!(load.cause, Some(super::LoadCause::Saved), "{write:?}");
        let (damage, load) = damaged(load);
        assert_eq!(damage.first, UnitDamage::Content { unit: 2 }, "{write:?}");
        assert_eq!(
            (damage.failed, damage.unread),
            (vec![2], vec![]),
            "{write:?}"
        );
        assert!(cold(&load), "{write:?}: {load:?}");
    }
}

#[test]
fn a_torn_compact_unit_whose_fewest_rows_pass_the_charge_loads_cold_beside_an_unread_unit_0() {
    for write in BOTH {
        let full = capacity(write, SHAPE);
        let entries = one_tenure(2 * full + 40, sized);
        let plan = [(SHAPE, full), (SHAPE, full), (SHAPE, 40)];
        let slot = Slot::whole(write, &entries, &plan);
        let charged = (slot.units.len() - 1) * CHARGED;
        assert!(full + 40 <= charged && full + 40 + capacity(write, 0) > charged);
        let mut torn = every(&slot.units);
        torn[0] = None;
        let mut tear = slot.units[1].clone();
        tear[UNIT_LEN - 1] ^= 1;
        torn[1] = Some(&tear[..]);
        let (damage, load) = damaged(slot.read(&torn));
        assert_eq!(
            (damage.failed, damage.unread),
            (vec![1], vec![0]),
            "{write:?}"
        );
        assert!(cold(&load), "{write:?}: {load:?}");
    }
}

fn in_order(load: &SlotLoad) -> Vec<Vec<CaptureEntry>> {
    let shards = load.shards.iter().map(|chunks| {
        let entries = chunks.iter().flat_map(super::checkpoint::Chunk::captured);
        entries.map(|(entry, _)| entry).collect()
    });
    shards.collect()
}

fn held_windows(slot: &Slot, units: &[Option<&[u8]>]) -> (SlotLoad, Vec<(u32, usize, usize)>) {
    super::checkpoint::HELD.set(Some(Vec::new()));
    let load = slot.read(units);
    (load, super::checkpoint::HELD.take().unwrap())
}

#[test]
fn a_compact_unit_of_81_rows_decodes_in_order_across_two_windows_and_loads_its_twin_s_entries() {
    for write in BOTH {
        let full = capacity(write, ALL);
        let entries = one_tenure(full + 1, |_| 2048);
        let slot = Slot::whole(write, &entries, &[(ALL, full), (ALL, 1)]);
        assert_eq!(slot.units.len(), 3, "{write:?}");
        let (load, held) = held_windows(&slot, &every(&slot.units));
        let split = [(1, 0, CHARGED), (1, CHARGED, full - CHARGED)];
        assert_eq!(
            held,
            [&[(0, 0, 0)][..], &split, &[(2, 0, 1)]].concat(),
            "{write:?}"
        );
        let present = twin(write, &entries);
        let twin = twin_load(write, &entries, &present);
        assert_eq!(twin.damage, None, "{write:?}");
        assert_eq!(in_order(&load), in_order(&twin), "{write:?}");
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
    }
}

#[test]
fn a_compact_unit_past_a_window_s_room_whose_42nd_row_is_malformed_adds_none_of_its_rows() {
    // Each row under `mask` holds its extent's index and count.
    let mask = ALL & !(1 << 5) & !(1 << 6);
    for write in BOTH {
        let full = capacity(write, mask);
        assert!(full > CHARGED, "{write:?}");
        let entries = one_tenure(full + 1, |_| 2048);
        let plan = [(mask, full), (mask, 1)];
        let fine = Slot::whole(write, &entries, &plan);
        let (load, held) = held_windows(&fine, &every(&fine.units));
        assert_eq!(
            held[1..3],
            [(1, 0, CHARGED), (1, CHARGED, full - CHARGED)],
            "{write:?}"
        );
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries.clone())),
            "{write:?}"
        );
        let slot = Slot::of((write, CAPTURE), &entries, &plan, |at, payload| {
            if at == 1 {
                let row = 8 + stated(mask) + CHARGED * row_len(mask);
                payload[row + 48..row + 50].copy_from_slice(&1u16.to_le_bytes());
            }
        });
        let (load, held) = held_windows(&slot, &every(&slot.units));
        assert_eq!(
            held,
            [(0, 0, 0), (1, 0, 0), (1, 0, 0), (2, 0, 1)],
            "{write:?}: each of the unit's two reads holds none of its rows"
        );
        let (damage, load) = damaged(load);
        let content = UnitDamage::Content { unit: 1 };
        assert_eq!(
            (damage.first, damage.failed),
            (content, vec![1]),
            "{write:?}"
        );
        assert_eq!(load, GuardedLoad::Warm(slot.outside(1)), "{write:?}");
    }
}

/// Entry `i` has `counts[i]` extents. All entries share one tenure, and extent locators remain consecutive across entry
/// boundaries.
pub(crate) fn long_entries(counts: &[usize]) -> Vec<CaptureEntry> {
    let mut row = 0;
    let entries = counts.iter().enumerate().map(|(at, &count)| {
        let mut entry = entry(at, SESSION, 60_000, 2048);
        entry.extents = (row..row + count)
            .map(|at| ExtentLocator::new(8 * at as u64, 1).unwrap().bits())
            .collect();
        row += count;
        entry
    });
    entries.collect()
}

type Window = (u32, usize, usize);

fn opened_windows(slot: &Slot, units: &[Option<&[u8]>]) -> (SlotLoad, Vec<Window>, Vec<Window>) {
    super::checkpoint::OPENED.set(Some(Vec::new()));
    let (load, held) = held_windows(slot, units);
    (load, held, super::checkpoint::OPENED.take().unwrap())
}

#[test]
fn reads_landed_out_of_order_over_many_destinations_queue_one_set_of_facts_within_the_estimate() {
    let write = BlockWrite::Atomic;
    let named = 12;
    let rows = rows_of(&one_tenure(2, sized));
    let units: Units = (1..=2)
        .map(|at| sealed(write, CAPTURE, at, &data_payload(&rows[at - 1..at], ALL)))
        .collect();
    let charged = |destinations: usize, held: usize| {
        SlotDecode::bytes((named, named), &limits(), destinations, (held, UNIT_LEN)).unwrap()
    };
    let fed = |destinations: usize| {
        let slot = (limits(), named);
        Fed::reading_under(write, named as usize, slot, destinations, (READER, CAPTURE))
    };
    let queued = |destinations: usize| {
        let mut fed = fed(destinations);
        fed.land(0, &[]);
        let live = crate::instrument::live_bytes();
        fed.land_unapplied(1, &units[..1]);
        crate::instrument::live_bytes().wrapping_sub(live)
    };
    let (few, many) = (64, 1024);
    let window = |destinations: usize| charged(destinations, 1) - charged(destinations, 0);
    let (live, room) = (queued(many) - queued(few), window(many) - window(few));
    assert!(
        live <= room,
        "one queued window holds {live} heap bytes for {} destinations beside {room} charged",
        many - few
    );
    let live = crate::instrument::live_bytes();
    crate::instrument::reset_peak();
    let mut fed = fed(many);
    fed.land(0, &[]);
    fed.land(2, &units[1][..]);
    fed.land(1, &units[0][..]);
    let load = fed.finish();
    let peak = crate::instrument::peak_bytes().wrapping_sub(live);
    assert!(cold(&load.load()), "the slot of twelve named units");
    let charged = charged(many, 2);
    assert!(
        peak <= charged,
        "{peak} heap bytes at the peak beside {charged} charged"
    );
}

/// For an entry left open, the window reserves one extent per row from the entry's opening row through the window's
/// end. The slot and its twin load the same entries in the same order.
#[test]
fn a_window_reserves_an_entry_it_leaves_open_the_rows_it_holds_and_the_entry_grows_in_the_next_window()
 {
    let mask = ALL & !(1 << 5) & !(1 << 6);
    for write in BOTH {
        let full = capacity(write, mask);
        let (first, rows) = (45, 2 * CHARGED);
        let entries = long_entries(&[first, rows - first]);
        let slot = Slot::whole(write, &entries, &[(mask, full), (mask, rows - full)]);
        let (load, held, opened) = opened_windows(&slot, &every(&slot.units));
        let windows = [(1, 0, CHARGED), (1, CHARGED, full - CHARGED)];
        assert_eq!(held[1..3], windows, "{write:?}");
        assert_eq!(
            opened,
            [
                (0, 0, 0),
                (1, 0, CHARGED),
                (1, CHARGED, full - first),
                (2, 0, 0)
            ],
            "{write:?}: each open entry reserves the rows its window holds from its opening row"
        );
        let present = twin(write, &entries);
        assert_eq!(
            in_order(&load),
            in_order(&twin_load(write, &entries, &present)),
            "{write:?}"
        );
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
    }
}

#[test]
fn a_window_of_two_units_reserves_an_entry_it_leaves_open_the_rows_through_the_window_s_end() {
    let mask = ALL & !(1 << 5) & !(1 << 6);
    for write in BOTH {
        let least = capacity(write, 0);
        let (first, rows) = (45, 3 * CHARGED);
        let entries = long_entries(&[first, rows - first]);
        let plan = [(mask, least), (mask, least), (mask, rows - 2 * least)];
        let slot = Slot::whole(write, &entries, &plan);
        let place = (slot.units.len(), units_of_rows(&entries));
        super::checkpoint::OPENED.set(Some(Vec::new()));
        super::checkpoint::HELD.set(Some(Vec::new()));
        let mut fed = Fed::in_slot(write, place, (READER, CAPTURE));
        fed.land(0, &slot.units[0][..]);
        fed.land_window(1, &slot.units[1..3]);
        fed.land(3, &slot.units[3][..]);
        let load = fed.finish();
        let held = super::checkpoint::HELD.take().unwrap();
        let opened = super::checkpoint::OPENED.take().unwrap();
        let room = 2 * CHARGED;
        assert_eq!(
            held,
            [
                (0, 0, 0),
                (1, 0, room),
                (2, room - least, 2 * least - room),
                (3, 0, rows - 2 * least)
            ],
            "{write:?}"
        );
        assert_eq!(
            opened,
            [
                (0, 0, 0),
                (1, 0, room - first),
                (2, room - least, 0),
                (3, 0, 0)
            ],
            "{write:?}: the entry open at the end of the two-unit window reserves its rows in both units"
        );
        let present = twin(write, &entries);
        assert_eq!(
            in_order(&load),
            in_order(&twin_load(write, &entries, &present)),
            "{write:?}"
        );
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
    }
}

#[test]
fn an_entry_that_resumes_in_a_window_s_lead_reserves_the_rows_of_that_lead() {
    let mask = ALL & !(1 << 5) & !(1 << 6);
    for write in BOTH {
        let least = capacity(write, 0);
        let (singles, rows) = (10, 5 * CHARGED);
        let mut counts = vec![1; singles];
        counts.push(rows - singles - 5);
        counts.extend([1; 5]);
        let entries = long_entries(&counts);
        let mut plan = vec![(mask, least); 4];
        plan.push((mask, rows - 4 * least));
        let mut slot = Slot::whole(write, &entries, &plan);
        slot.units[2][UNIT_LEN - 1] ^= 1;
        let place = (slot.units.len(), units_of_rows(&entries));
        let mut fed = Fed::in_slot(write, place, (READER, CAPTURE));
        for at in 0..3 {
            fed.land(at, &slot.units[at][..]);
        }
        assert_eq!(
            fed.decode.open_capacity(),
            0,
            "{write:?}: unit 2 cut the entry"
        );
        fed.land_unapplied(3, &slot.units[3..5]);
        assert_eq!(
            fed.decode.open_capacity(),
            2 * CHARGED,
            "{write:?}: the resumed entry reserves the lead rows of units 3 and 4"
        );
        settle(&mut fed.decode, None);
        fed.land(5, &slot.units[5][..]);
        let (damage, load) = damaged(fed.finish());
        assert_eq!(damage.first, UnitDamage::Chunk { unit: 2 }, "{write:?}");
        assert_eq!(load, GuardedLoad::Warm(slot.outside(2)), "{write:?}");
    }
}

#[test]
fn the_decode_s_estimate_counts_a_second_window_for_each_read_split_reads_counts() {
    use super::checkpoint::{Chunk, chunk_bytes};
    let limits = limits();
    let slot_units = 1000;
    let chunk = 4 * size_of::<Chunk>() + 4 * size_of::<usize>() + 2 * size_of::<[u64; 4]>() + 32;
    assert_eq!(chunk, 384, "one window's chunk state at one destination");
    // Each window adds one `Arc` block of two counts and two vectors for the chunk the owner stitches.
    let stitched = (2 * size_of::<usize>() + 2 * size_of::<Vec<u64>>()) as i128;
    for (destinations, window) in [(1, 384 + stitched), (4, 1536 + stitched)] {
        let at = |units: u32| {
            let held = (1, UNIT_LEN);
            SlotDecode::bytes((units, slot_units), &limits, destinations, held).unwrap() as i128
        };
        let step = |units: u32| at(units + 1) - at(units);
        assert_eq!(
            step(7) - step(12),
            window,
            "{destinations} destinations: an eighth named unit adds a split read, a thirteenth adds none"
        );
        assert_eq!(
            step(10) - step(12),
            -8 * window,
            "{destinations} destinations: ten named units count eight split reads, eleven count none"
        );
        assert_eq!(
            (step(2) - step(12), step(1) - step(12)),
            (window, 1),
            "{destinations} destinations: a third named unit adds the first split read, a second adds a mask byte alone"
        );
        let at = |units: u32| {
            let held = (1, 4 * UNIT_LEN);
            SlotDecode::bytes((units, slot_units), &limits, destinations, held).unwrap() as i128
        };
        let step = |units: u32| at(units + 1) - at(units);
        assert_eq!(
            step(10) - step(14),
            -4 * window,
            "{destinations} destinations: ten named units in four-unit windows count the four reads they touch"
        );
        let wide = (UNIT_LEN as u128) << 64;
        assert_eq!(
            chunk_bytes((8, 8), destinations, wide) as i128,
            4 * window,
            "{destinations} destinations: two touched windows of eight named units and a split for each"
        );
    }
    use super::checkpoint::split_reads;
    assert_eq!(
        [(2, 9), (3, 9), (10, 9), (10, 3), (11, 9)]
            .map(|(units, reads)| split_reads(units, 1000, reads)),
        [0, 1, 8, 3, 0]
    );
}

#[test]
fn the_chunk_state_charge_covers_every_window_a_slot_touches_from_any_start() {
    use super::checkpoint::chunk_bytes;
    let window = chunk_bytes((1, 1), 1, UNIT_LEN as u128);
    for per in 1..=64u32 {
        for units in 1..=4096u32 {
            let charged = chunk_bytes((units, units), 1, u128::from(per) * UNIT_LEN as u128);
            let touched = (0..per).map(|start| (start + units).div_ceil(per)).max();
            let touched = u128::from(touched.unwrap());
            assert!(
                charged >= touched * window,
                "{units} units in windows of {per} touch {touched} and are charged {}",
                charged / window
            );
        }
    }
}

#[test]
fn a_form_0_slot_beside_a_unit_of_form_1_finds_the_same_entries_under_any_read() {
    for write in BOTH {
        let entries = one_tenure(10 * CHARGED, sized);
        let whole = twin(write, &entries);
        assert_eq!(whole.len(), 11, "{write:?}");
        let place = (CAPTURE, units_of_rows(&entries));
        let marked = |at: usize| {
            let mut units = whole.clone();
            let mut payload = logical(write, &units[at]);
            (payload[4], payload[6]) = (1, 1);
            units[at] = sealed(write, CAPTURE, at, &payload);
            units
        };
        let mut decoded = whole.clone();
        let last = rows_of(&entries[9 * CHARGED..9 * CHARGED + 1]);
        decoded[10] = sealed(write, CAPTURE, 10, &data_payload(&last, ALL));
        let kept = 9 * CHARGED;
        let inputs = [
            (
                "the last unit names form 1 and fails",
                marked(10),
                kept,
                Some(10),
            ),
            ("unit 2 names form 1 and fails", marked(2), kept, Some(2)),
            ("the last unit decodes as form 1", decoded, kept + 1, None),
        ];
        for (input, units, found, failed) in inputs {
            for (how, window) in [("one read", units.len()), ("one-unit reads", 1)] {
                let case = format!("{write:?}, {input}, {how}");
                let load = read(write, place, &every(&units), window);
                assert_eq!(load.slot_found, found as u64, "{case}");
                assert_eq!(
                    (load.verdict, load.cause),
                    (
                        Err(super::LoadRefusal::StaleWrite),
                        Some(super::LoadCause::Saved)
                    ),
                    "{case}"
                );
                if let Some(unit) = failed {
                    assert_eq!(in_order(&load).concat().len(), kept, "{case}");
                    let (damage, _) = damaged(load);
                    assert_eq!(damage.first, UnitDamage::Content { unit }, "{case}");
                    assert_eq!(
                        (damage.failed, damage.unread),
                        (vec![unit], vec![]),
                        "{case}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_window_cleared_past_its_charge_queues_no_more_heap_than_the_same_window_kept() {
    let write = BlockWrite::Atomic;
    let destinations = 32;
    let unit = sealed(
        write,
        CAPTURE,
        1,
        &data_payload(&rows_of(&one_tenure(1, sized)), ALL),
    );
    let queued = |named: usize| {
        let slot = (limits(), named as u32);
        let mut fed = Fed::reading_under(write, named, slot, destinations, (READER, CAPTURE));
        fed.land(0, &[]);
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        fed.land_unapplied(1, std::slice::from_ref(&unit));
        let queued = crate::instrument::live_bytes().wrapping_sub(live);
        let load = fed.finish();
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        (queued, peak, load)
    };
    let (kept, _, load) = queued(3);
    assert_eq!(
        load.slot_found, 1,
        "a slot of three named units keeps the window"
    );
    let (cleared, peak, load) = queued(12);
    assert_eq!(in_order(&load).concat(), [], "twelve named units clear it");
    assert!(
        cleared <= kept,
        "{cleared} heap bytes queued for the cleared window beside {kept} for the same window kept"
    );
    let charged = SlotDecode::bytes((12, 12), &limits(), destinations, (1, UNIT_LEN)).unwrap();
    assert!(
        peak <= charged,
        "{peak} heap bytes at the peak beside {charged} charged"
    );
}

#[test]
fn a_window_whose_rows_take_a_slot_of_three_named_units_past_its_charge_is_cleared_alone() {
    let write = BlockWrite::Atomic;
    let full = capacity(write, ALL);
    let entries = one_tenure(2 * full, |_| 2048);
    assert_eq!((full, rows_bound(3, units_of_rows(&entries))), (81, 82));
    let slot = Slot::whole(write, &entries, &[(ALL, full); 2]);
    assert_eq!(slot.units.len(), 3);
    let load = slot.load();
    assert_eq!(
        canonical(in_order(&load).concat()),
        canonical(entries[..full].to_vec()),
        "the load keeps the first data unit's rows and none of the second's"
    );
    let (_, load) = damaged(load);
    assert!(cold(&load), "{load:?}");
}

/// The result gives each entry's extent count in row order over `total` rows. `pairs` must name nonoverlapping two-row
/// spans within `0..total`; each listed row starts a two-extent entry, and every other entry holds one or two extents.
fn crossing(total: usize, pairs: &[usize]) -> Vec<usize> {
    let (mut counts, mut at) = (Vec::new(), 0);
    while at < total {
        let pair = pairs.contains(&at) || (at + 2 <= total && !pairs.contains(&(at + 1)));
        let count = if pair { 2 } else { 1 };
        counts.push(count);
        at += count;
    }
    counts
}

/// A slot whose every read of a data unit before the last splits, with an entry across each split and each boundary
/// between two reads, peaks within [`SlotDecode::bytes`].
#[test]
fn a_compact_slot_whose_every_read_splits_beside_entries_crossing_both_cuts_peaks_within_its_charge()
 {
    let mask = ALL & !(1 << 5) & !(1 << 6);
    for write in BOTH {
        let least = capacity(write, 0);
        let data = (2..)
            .take_while(|&d| (d - 1) * least < d * CHARGED)
            .last()
            .unwrap();
        let rows = data * CHARGED;
        let mut plan = vec![(mask, least); data - 1];
        plan.push((mask, rows - (data - 1) * least));
        let starts = (0..data - 1).map(|unit| unit * least);
        let pairs: Vec<usize> = starts
            .flat_map(|start| [start + CHARGED - 1, start + least - 1])
            .collect();
        let entries = long_entries(&crossing(rows, &pairs));
        let slot = Slot::whole(write, &entries, &plan);
        let units = slot.units.len();
        let named = units as u32;
        assert_eq!(rows_bound(named, named), rows as u128, "{write:?}");
        let charged = SlotDecode::bytes((named, named), &limits(), 1, (1, UNIT_LEN)).unwrap();
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        super::checkpoint::HELD.set(Some(Vec::with_capacity(2 * units)));
        let mut fed = Fed::reading_under(write, units, (limits(), named), 1, (READER, CAPTURE));
        let replay = fed.decode.work().unwrap();
        assert!(matches!(replay, Work::Replay(_)), "{write:?}");
        for (at, unit) in slot.units.iter().enumerate() {
            fed.land(at, &unit[..]);
        }
        let held = super::checkpoint::HELD.take().unwrap();
        let continued: Vec<_> = held.iter().filter(|&&(_, skip, _)| skip > 0).collect();
        let expected: Vec<_> = (1..data as u32)
            .map(|unit| (unit, CHARGED, least - CHARGED))
            .collect();
        assert_eq!(
            continued,
            expected.iter().collect::<Vec<_>>(),
            "{write:?}: every read of a data unit before the last splits"
        );
        let state = fed.decode.chunk_state();
        fed.decode.landed(run(replay));
        settle(&mut fed.decode, None);
        let sealed = fed.decode.chunk_state();
        let load = fed.finish();
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        assert_eq!(
            whole(load),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
        assert!(
            peak <= charged,
            "{write:?}, {data} data units: {peak} heap bytes at the peak beside {charged} charged"
        );
        let windows = super::checkpoint::chunk_bytes((named, named), 1, UNIT_LEN as u128);
        assert!(
            state > sealed && state as u128 <= windows,
            "{write:?}, {data} data units: {state} bytes of chunk state ahead of the seal and {sealed} behind it beside {windows} charged"
        );
    }
}

#[test]
fn a_compact_slot_that_ends_cold_whose_every_read_splits_peaks_within_its_charge() {
    let mask = ALL & !(1 << 5) & !(1 << 6);
    let write = BlockWrite::Sealed;
    let least = capacity(write, 0);
    let (decoded, unread) = (410, 50);
    let units = 1 + decoded + unread;
    let named = units as u32;
    let rows = decoded * least;
    assert_eq!(rows_bound(named, named), rows as u128);
    let pairs = |at: usize| at % least == CHARGED - 1 || (at % least == least - 1 && at + 1 < rows);
    let (mut counts, mut at) = (Vec::new(), 0);
    while at < rows {
        let count = if pairs(at) { 2 } else { 1 };
        counts.push(count);
        at += count;
    }
    let entries = long_entries(&counts);
    let mut slot = Slot::whole(write, &entries, &vec![(mask, least); decoded]);
    slot.units[0][UNIT_LEN - 1] ^= 1;
    let mut landed = every(&slot.units);
    landed.resize(units, None);
    super::checkpoint::HELD.set(Some(Vec::new()));
    let traced = read(write, (CAPTURE, named), &landed, 1);
    let held = super::checkpoint::HELD.take().unwrap();
    assert!(cold(&traced.load()), "the traced read");
    let continued: Vec<_> = held.iter().filter(|&&(_, skip, _)| skip > 0).collect();
    let expected: Vec<_> = (1..=decoded as u32)
        .map(|unit| (unit, CHARGED, least - CHARGED))
        .collect();
    assert_eq!(
        continued,
        expected.iter().collect::<Vec<_>>(),
        "each decoded unit's read continues from row 41 with its other rows"
    );
    for destinations in [1, 4] {
        let case = format!("{destinations} destinations");
        let charged =
            SlotDecode::bytes((named, named), &limits(), destinations, (1, UNIT_LEN)).unwrap();
        let windows =
            super::checkpoint::chunk_bytes((named, named), destinations, UNIT_LEN as u128);
        let live = crate::instrument::live_bytes();
        crate::instrument::reset_peak();
        let reader = (READER, CAPTURE);
        let mut fed = Fed::reading_under(write, units, (limits(), named), destinations, reader);
        let replay = fed.decode.work().unwrap();
        assert!(matches!(replay, Work::Replay(_)), "{case}");
        for at in 0..units {
            match slot.units.get(at) {
                Some(unit) => fed.land(at, &unit[..]),
                None => fed.land(at, &[]),
            }
        }
        let state = fed.decode.chunk_state();
        fed.decode.landed(run(replay));
        settle(&mut fed.decode, None);
        let load = fed.finish();
        let peak = crate::instrument::peak_bytes().wrapping_sub(live);
        assert_eq!(
            in_order(&load).concat(),
            [],
            "{case}: the cold slot retains no entry"
        );
        let (damage, load) = damaged(load);
        assert_eq!(damage.failed, [0], "{case}");
        assert_eq!(damage.unread.len(), unread, "{case}");
        assert!(cold(&load), "{case}: {load:?}");
        assert!(
            state as u128 <= windows,
            "{case}: {state} bytes of chunk state beside {windows} charged"
        );
        assert!(
            peak <= charged,
            "{case}: {peak} heap bytes at the peak beside {charged} charged"
        );
    }
}

/// `parts` records the one-based stitch position of each split read's first window.
#[derive(Default)]
struct Listed {
    landed: std::collections::BTreeSet<usize>,
    next: usize,
    stitched: usize,
    queued: usize,
    applied: usize,
    parts: Vec<usize>,
    rest: Option<usize>,
    failed: bool,
}

impl Listed {
    /// `splits[unit]` is true when the read of `unit` holds more rows than one window.
    fn stitch(&mut self, splits: &[bool]) {
        loop {
            match self.rest {
                Some(after) if self.applied >= after && !self.failed => self.rest = None,
                Some(_) => return,
                None if !self.landed.remove(&self.next) => return,
                None => {
                    self.next += 1;
                    if splits[self.next - 1] {
                        self.parts.push(self.stitched + 1);
                        self.rest = Some(self.stitched + 1);
                    }
                }
            }
            self.stitched += 1;
            self.queued += 1;
        }
    }

    fn released(&self) -> usize {
        self.applied - self.parts.partition_point(|&part| part <= self.applied)
    }

    /// `land` compares the decoder's released-read count with the model's immediately after `unit` lands and after
    /// each job completes.
    fn land(&mut self, fed: &mut Fed, (slot, splits): (&Slot, &[bool]), unit: usize, case: &str) {
        fed.land_unapplied(unit, &slot.units[unit..=unit]);
        // The load reads a window again where its first read failed a unit's check.
        if fed.decode.take_reread(|_, _| true).is_some() {
            fed.land_unapplied(unit, &slot.units[unit..=unit]);
        }
        while let Some(job) = fed.decode.resume() {
            fed.decode.landed(run(job));
            if let Some(Reread::Units { first, .. }) = fed.decode.take_reread(|_, _| true) {
                let first = first as usize;
                fed.land_unapplied(first, &slot.units[first..=first]);
            }
        }
        self.landed.insert(unit);
        self.stitch(splits);
        assert_eq!(
            fed.decode.released(),
            self.released(),
            "{case}: unit {unit} landed"
        );
        while let Some(job) = fed.decode.work() {
            let taken = std::mem::take(&mut self.queued);
            fed.decode.landed(run(job));
            self.applied += taken;
            self.stitch(splits);
            assert_eq!(
                fed.decode.released(),
                self.released(),
                "{case}: a job applied {taken} windows behind unit {unit}"
            );
        }
    }
}

#[test]
fn released_reads_agree_with_a_list_of_the_split_windows_at_every_step() {
    let write = BlockWrite::Atomic;
    let least = capacity(write, 0);
    let started = |units: usize| {
        let slot = (limits(), units as u32);
        let mut fed = Fed::reading_under(write, units, slot, 1, (READER, CAPTURE));
        let replay = fed.decode.work().unwrap();
        assert!(matches!(replay, Work::Replay(_)));
        fed.decode.landed(run(replay));
        fed
    };
    let plans: [&[usize]; 3] = [&[CHARGED, CHARGED, 5], &[least, 5], &[least; 6]];
    for plan in plans {
        let entries = one_tenure(plan.iter().sum(), sized);
        let masked: Vec<(u8, usize)> = plan.iter().map(|&held| (SHAPE, held)).collect();
        let slot = Slot::whole(write, &entries, &masked);
        let units = slot.units.len();
        let splits: Vec<bool> = std::iter::once(false)
            .chain(plan.iter().map(|&held| held > CHARGED))
            .collect();
        let count = splits.iter().filter(|&&split| split).count();
        let odds_first = (1..units).step_by(2).chain((0..units).step_by(2));
        let orders: [Vec<usize>; 3] = [
            (0..units).collect(),
            (0..units).rev().collect(),
            odds_first.collect(),
        ];
        for order in orders {
            let case = format!("{count} split reads, units landed in the order {order:?}");
            let (mut fed, mut listed) = (started(units), Listed::default());
            for &unit in &order {
                listed.land(&mut fed, (&slot, &splits), unit, &case);
            }
            assert_eq!(
                (listed.parts.len(), fed.decode.released()),
                (count, units),
                "{case}"
            );
        }
        if count != 1 {
            continue;
        }
        let case = "a helper fails while a job holds the window that split";
        let (mut fed, mut listed) = (started(units), Listed::default());
        listed.land(&mut fed, (&slot, &splits), 0, case);
        fed.land_unapplied(1, &slot.units[1..2]);
        listed.landed.insert(1);
        listed.stitch(&splits);
        let job = fed.decode.work().unwrap();
        let taken = std::mem::take(&mut listed.queued);
        fed.decode.fail();
        listed.failed = true;
        fed.decode.landed(run(job));
        listed.applied += taken;
        listed.stitch(&splits);
        assert_eq!(
            (listed.rest, listed.applied, listed.released()),
            (Some(2), 2, 1),
            "{case}: the second window stays undecoded behind both applied windows"
        );
        assert_eq!(fed.decode.released(), 1, "{case}");
    }
}

fn wide_images() -> [Slot; 2] {
    let write = BlockWrite::Sealed;
    let full = capacity(write, ALL);
    let new = one_tenure(full + 1, |_| 2048);
    let old: Vec<CaptureEntry> = (new.iter().cloned())
        .map(|entry| CaptureEntry {
            version: 2,
            ..entry
        })
        .collect();
    let plan = [(ALL, full), (ALL, 1)];
    let image =
        |capture, entries: &[CaptureEntry]| Slot::of((write, capture), entries, &plan, |_, _| ());
    [image(5, &old), image(6, &new)]
}

#[test]
fn every_torn_landing_of_a_compact_unit_across_a_window_s_room_reads_old_new_or_its_damage() {
    let images = wide_images();
    for image in &images {
        let (load, held) = held_windows(image, &every(&image.units));
        assert_eq!(held.len(), 4, "capture {}: {held:?}", image.capture);
        assert_eq!(whole(load), GuardedLoad::Warm(image.outside(0)));
    }
    torn_landings_read_old_new_or_unit_header_or_unit_chunk(&images, 1..2);
}

/// The decoder classifies units in `2..named` as failed when `failed` is true and as unread otherwise.
fn read_tail(slot: &Slot, named: usize, failed: bool, one: bool) -> SlotLoad {
    let mut fed = Fed::in_slot(slot.write, (named, named as u32), (READER, CAPTURE));
    let unit = |at: usize| match at {
        0 | 1 => slot.units[at].clone(),
        _ => {
            let mut torn = sealed(slot.write, slot.capture, at, &unit_0(1, 0, 0, named));
            torn[UNIT_LEN - 1] ^= 1;
            torn
        }
    };
    match (failed, one) {
        (true, true) => fed.land_window(0, &(0..named).map(unit).collect::<Units>()),
        (false, true) => fed.land_short(0, named, &slot.units[..2]),
        (true, false) => (0..named).for_each(|at| fed.land(at, &unit(at)[..])),
        (false, false) => (0..2).for_each(|at| fed.land(at, &slot.units[at][..])),
    }
    fed.finish()
}

#[test]
fn an_entry_cut_before_failed_or_unread_trailing_compact_units_counts_its_rest_toward_the_charge() {
    for write in BOTH {
        let (least, run) = (capacity(write, 0), capacity(write, ALL & !(1 << 5)));
        let arms = [1, 2].into_iter().flat_map(|hidden| {
            let gaps = [false, true]
                .into_iter()
                .flat_map(move |failed| [false, true].map(|one| (hidden, failed, one)));
            let room = (1 + hidden) * CHARGED - least;
            let rests = [(room, true), (room + 1, false), (hidden * run + 1, false)];
            let arms = gaps.flat_map(move |arm| rests.map(|rest| (arm, rest)));
            arms.flat_map(|arm| [None, Some(0), Some(1)].map(|short| (arm, short)))
        });
        for (((hidden, failed, one), (rest, fits)), short) in arms {
            let (counted, warm) = (short.is_some(), fits && short != Some(1));
            let case = format!(
                "{write:?}, a rest of {rest} rows over {hidden} {} units in {}, unit 0 {}",
                if failed { "failed" } else { "unread" },
                if one {
                    "one window"
                } else {
                    "one-unit windows"
                },
                match short {
                    None => "torn",
                    Some(0) => "whole",
                    Some(_) => "whole and one row short of the charge",
                }
            );
            let named = 2 + hidden;
            let stated = (least + rest).min((1 + hidden) * CHARGED) - short.unwrap_or(0);
            let entries = one_tenure(least, sized);
            let mut slot = Slot::of((write, CAPTURE), &entries, &[(0, least)], |at, payload| {
                if at == 0 {
                    *payload = unit_0(1, stated, least, named);
                } else {
                    let count = 8 + (least - 1) * row_len(0) + 80;
                    payload[count..count + 2].copy_from_slice(&(rest as u16 + 1).to_le_bytes());
                }
            });
            if !counted {
                slot.units[0][UNIT_LEN - 1] ^= 1;
            }
            let (damage, load) = damaged(read_tail(&slot, named, failed, one));
            let tail = 2..named as u32;
            let head = if counted { vec![] } else { vec![0] };
            let lost: (Vec<u32>, Vec<u32>) = match failed {
                true => (head.into_iter().chain(tail).collect(), vec![]),
                false => (head, tail.collect()),
            };
            assert_eq!((damage.failed, damage.unread), lost, "{case}");
            let first = match (counted, failed, warm) {
                (false, ..) => UnitDamage::Chunk { unit: 0 },
                (true, true, _) => UnitDamage::Chunk { unit: 2 },
                (true, false, true) => UnitDamage::Unread { unit: 2 },
                (true, false, false) => UnitDamage::Content { unit: 1 },
            };
            assert_eq!(damage.first, first, "{case}");
            match warm {
                true => assert_eq!(
                    load,
                    GuardedLoad::Warm(canonical(entries[..least - 1].to_vec())),
                    "{case}"
                ),
                false => assert!(cold(&load), "{case}: {load:?}"),
            }
        }
    }
}

#[unit_test_attribute::left_out_of(failover_unit, sim_worker)]
mod second_read;
