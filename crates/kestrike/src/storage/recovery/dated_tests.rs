use super::GuardedLoad;
use super::capture::CaptureEntry;
use super::checkpoint::{
    Checkpoint, Counted, Reread, SlotDecode, SlotLoad, UNIT_LEN, UnitDamage, encode_counted,
};
use super::checkpoint_tests::{
    Fed, SESSION, canonical, checkpoint, damaged, limits, no_suffix, routing, settle, whole,
};
use super::compact_unit_tests::{
    BOTH, CAPTURE, READER, Units, cold, every, logical, one_tenure, read, sealed_under, sized,
    units_of_rows,
};
use super::delta::{Block, BlockHole, Packer, Record, seal_under};
use super::delta_tests::{push, shard};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
use crate::storage::device::BlockWrite;
use crate::storage::portable::boot_tests::{BOOT, HOST, here, witness};
use crate::storage::portable::{BootRule, BootStamp, STAMP_LEN};
use crate::storage::record::Crc32c;

const LIVE: u32 = 4_242;

type Change = (&'static str, fn(&mut Vec<u8>));
type Body = (u8, Vec<u8>);

fn stride(write: BlockWrite) -> usize {
    match write {
        BlockWrite::Atomic => 96,
        BlockWrite::Sealed => 88,
    }
}

pub(crate) fn stamped(since: u64) -> BootStamp {
    BootStamp::of(&here(), since)
}

/// When `deadline_ns == 0` and `lifetime_ms != 0`, form 2 stores `lifetime_ms` in bytes `76..80` of each row and leaves bytes `56..68` zero. `change` receives each unit's index and mutable payload before sealing.
pub(crate) fn dated_slot_with(
    write: BlockWrite,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    stamp: Option<&BootStamp>,
    change: impl Fn(usize, &mut Vec<u8>),
) -> Units {
    let members = (entries, Counted::of(entries));
    let seal = (Crc32c::detect(), write);
    let rows = encode_counted(seal, checkpoint, members, u32::MAX, &mut Vec::new()).unwrap();
    let mut seconds = entries.iter().flat_map(|entry| {
        let live_s = match entry.deadline_ns {
            0 => entry.lifetime_ms,
            _ => 0,
        };
        std::iter::repeat_n(live_s, entry.extents.len())
    });
    let units = rows.iter().enumerate().map(|(at, unit)| {
        let mut payload = logical(write, unit);
        if at == 0 {
            payload[20..24].copy_from_slice(&2u32.to_le_bytes());
            if let Some(stamp) = stamp {
                payload[24..24 + STAMP_LEN].copy_from_slice(&stamp.encode());
            }
        } else {
            payload[4] = 2;
            let filled = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
            for row in 0..filled {
                let base = 8 + row * stride(write);
                let live_s = seconds.next().expect("a row of an entry");
                assert!(live_s == 0 || payload[base + 56..base + 68] == [0; 12]);
                payload[base + 76..base + 80].copy_from_slice(&live_s.to_le_bytes());
            }
        }
        change(at, &mut payload);
        sealed_under(write, checkpoint, at, &payload)
    });
    units.collect()
}

pub(crate) fn dated_slot(
    write: BlockWrite,
    checkpoint: Checkpoint,
    entries: &[CaptureEntry],
    stamp: Option<&BootStamp>,
) -> Units {
    dated_slot_with(write, checkpoint, entries, stamp, |_, _| ())
}

fn mixed(count: usize) -> Vec<CaptureEntry> {
    let mut entries = one_tenure(count, sized);
    for (at, entry) in entries.iter_mut().enumerate() {
        match at % 3 {
            0 => (entry.deadline_ns, entry.lifetime_ms) = (0, LIVE + at as u32),
            1 => (entry.deadline_ns, entry.lifetime_ms) = (0, 0),
            _ => {}
        }
    }
    entries
}

fn load(write: BlockWrite, entries: &[CaptureEntry], units: &Units) -> SlotLoad {
    read(write, (CAPTURE, units_of_rows(entries)), &every(units), 1)
}

fn restores(slot: &SlotLoad, session: u64) -> bool {
    BootRule::of(READER, Some(&here()), &slot.writers).restores(session)
}

#[test]
fn a_dated_slot_loads_each_entry_s_pair_or_live_second_under_its_stamp_at_both_strides() {
    for write in BOTH {
        let entries = mixed(123);
        let stamp = stamped(SESSION);
        let units = dated_slot(write, checkpoint(CAPTURE), &entries, Some(&stamp));
        assert_eq!(units.len(), 4, "{write:?}: unit 0 and three data units");
        let slot = load(write, &entries, &units);
        assert!(restores(&slot, SESSION), "{write:?}");
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(canonical(entries.clone())),
            "{write:?}"
        );
    }
}

fn zero_each_deadline_of_one(write: BlockWrite, units: &mut Units) {
    for (at, unit) in units.iter_mut().enumerate().skip(1) {
        let mut payload = logical(write, unit);
        let filled = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
        for row in 0..filled {
            let deadline = 8 + row * stride(write) + 56;
            if payload[deadline..deadline + 8] == 1u64.to_le_bytes() {
                payload[deadline] = 0;
            }
        }
        *unit = sealed_under(write, checkpoint(CAPTURE), at, &payload);
    }
}

#[test]
fn a_row_of_form_0_or_1_whose_pair_has_a_zero_deadline_and_a_lifetime_loads_as_a_malformed_pair() {
    for write in BOTH {
        let entries = mixed(60);
        let folded = entries.iter().cloned().map(|mut entry| {
            if entry.deadline_ns == 0 && entry.lifetime_ms != 0 {
                entry.deadline_ns = 1;
            }
            entry
        });
        let folded: Vec<_> = folded.collect();
        assert_ne!(folded, entries);
        let seal = (Crc32c::detect(), write);
        let members = (&folded[..], Counted::of(&folded));
        let mut units = encode_counted(
            seal,
            checkpoint(CAPTURE),
            members,
            u32::MAX,
            &mut Vec::new(),
        )
        .unwrap();
        zero_each_deadline_of_one(write, &mut units);
        let slot = load(write, &entries, &units);
        assert!(
            !restores(&slot, SESSION),
            "{write:?}: form 0 holds no stamp"
        );
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(canonical(folded)),
            "{write:?}"
        );
    }
}

#[test]
fn the_undated_encoders_write_an_entry_that_holds_a_live_second_with_the_absent_pair() {
    let (kind, body) = dated_insert(&live_entry(3, SESSION, LIVE));
    let Some(Record::Insert(live)) = Record::decode(kind, &body) else {
        panic!("the dated insert decodes");
    };
    assert_eq!((live.deadline_ns, live.lifetime_ms), (0, LIVE));
    let absent = live_entry(3, SESSION, 0);
    let (kind, body) = Record::Insert(live.clone()).body().unwrap();
    assert_eq!(kind, 1);
    assert_eq!(
        Record::decode(kind, &body),
        Some(Record::Insert(absent.clone()))
    );
    let replace = |new: &CaptureEntry| Record::Replace {
        old: super::delta::identity_of(&live),
        cause: super::delta::Cause::Evict,
        new: new.clone(),
    };
    let (kind, body) = replace(&live).body().unwrap();
    assert_eq!(kind, 3);
    assert_eq!(Record::decode(kind, &body), Some(replace(&absent)));
    for write in BOTH {
        let entries = [live.clone()];
        let seal = (Crc32c::detect(), write);
        let members = (&entries[..], Counted::of(&entries));
        let units = encode_counted(
            seal,
            checkpoint(CAPTURE),
            members,
            u32::MAX,
            &mut Vec::new(),
        )
        .unwrap();
        let slot = load(write, &entries, &units);
        let loaded = GuardedLoad::Warm(vec![absent.clone()]);
        assert_eq!(whole(slot), loaded, "{write:?}");
    }
}

#[test]
fn a_dated_row_that_carries_a_pair_and_a_second_loads_its_pair() {
    for write in BOTH {
        let entries = one_tenure(41, sized);
        let both = |at: usize, payload: &mut Vec<u8>| {
            if at > 0 {
                payload[8 + 76..8 + 80].copy_from_slice(&LIVE.to_le_bytes());
            }
        };
        let stamp = stamped(SESSION);
        let units = dated_slot_with(write, checkpoint(CAPTURE), &entries, Some(&stamp), both);
        let slot = load(write, &entries, &units);
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
    }
}

#[test]
fn a_dated_row_with_a_byte_in_74_or_75_adds_no_row_of_its_unit() {
    for write in BOTH {
        for byte in [74, 75] {
            let entries = mixed(82);
            let reserved = |at: usize, payload: &mut Vec<u8>| {
                if at == 2 {
                    payload[8 + byte] = 1;
                }
            };
            let units = dated_slot_with(write, checkpoint(CAPTURE), &entries, None, reserved);
            let (damage, loaded) = damaged(load(write, &entries, &units));
            let case = format!("{write:?}, byte {byte}");
            assert_eq!(damage.first, UnitDamage::Content { unit: 2 }, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![2], vec![]), "{case}");
            let kept = canonical(entries[..41].to_vec());
            assert_eq!(loaded, GuardedLoad::Warm(kept), "{case}");
        }
    }
}

#[test]
fn a_dated_unit_0_with_a_malformed_stamp_or_a_byte_behind_its_stamp_loads_the_slot_cold() {
    let at = 24 + STAMP_LEN;
    let cases: [Change; 5] = [
        ("a host that opens with a zero byte", |payload| {
            payload[24] = 0
        }),
        ("a zero boot", |payload| payload[24 + 32..24 + 48].fill(0)),
        ("a since above the checkpoint's session", |payload| {
            payload[24 + STAMP_LEN - 8] += 2
        }),
        ("a byte behind the stamp", |payload| {
            payload[24 + STAMP_LEN] = 1
        }),
        ("the room's last byte", |payload| {
            *payload.last_mut().unwrap() = 1
        }),
    ];
    assert!(
        at < 4096 - 128 - 7 * 16,
        "the stamp lies inside unit 0's room"
    );
    for write in BOTH {
        for (case, change) in cases {
            let entries = mixed(60);
            let stamp = stamped(SESSION);
            let changed = |at: usize, payload: &mut Vec<u8>| {
                if at == 0 {
                    change(payload);
                }
            };
            let units =
                dated_slot_with(write, checkpoint(CAPTURE), &entries, Some(&stamp), changed);
            let slot = load(write, &entries, &units);
            let case = format!("{write:?}, {case}");
            assert!(!restores(&slot, SESSION), "{case}");
            let (damage, loaded) = damaged(slot);
            assert_eq!(damage.first, UnitDamage::Content { unit: 0 }, "{case}");
            assert_eq!((damage.failed, damage.unread), (vec![0], vec![]), "{case}");
            assert!(cold(&loaded), "{case}: {loaded:?}");
        }
    }
}

#[test]
fn a_dated_slot_without_a_stamp_loads_warm_and_gives_its_session_no_stamp() {
    for write in BOTH {
        let entries = mixed(60);
        let units = dated_slot(write, checkpoint(CAPTURE), &entries, None);
        let slot = load(write, &entries, &units);
        assert!(!restores(&slot, SESSION), "{write:?}");
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(canonical(entries)),
            "{write:?}"
        );
    }
}

#[test]
fn a_slot_whose_units_name_forms_0_and_2_loads_cold() {
    for write in BOTH {
        for dated in [0, 2] {
            let entries = mixed(82);
            let stamp = stamped(SESSION);
            let other = |at: usize, payload: &mut Vec<u8>| match (at == dated, at) {
                (false, 0) => payload[20..24 + STAMP_LEN].fill(0),
                (false, _) => payload[4] = 0,
                (true, _) => {}
            };
            let entries: Vec<CaptureEntry> = (entries.into_iter())
                .map(|mut entry| {
                    (entry.deadline_ns, entry.lifetime_ms) = (0, 0);
                    entry
                })
                .collect();
            let units = dated_slot_with(write, checkpoint(CAPTURE), &entries, Some(&stamp), other);
            let slot = load(write, &entries, &units);
            let case = format!("{write:?}, unit {dated} alone names form 2");
            assert_eq!(slot.verdict, Err(super::LoadRefusal::StaleWrite), "{case}");
            assert_eq!(slot.cause, Some(super::LoadCause::Saved), "{case}");
            let damage = slot.damage.expect("mixed forms are damage");
            let unit = dated.max(1) as u32;
            assert_eq!(damage.first, UnitDamage::Content { unit }, "{case}");
        }
    }
}

/// Kind 4 extends the kind 1 layout with a little-endian `u32` at bytes `72..76`. When `deadline_ns == 0`, the pair field is zero and the added field holds `lifetime_ms`; otherwise the pair retains its values and the added field is zero.
pub(crate) fn dated_insert(entry: &CaptureEntry) -> (u8, Vec<u8>) {
    let live = (entry.deadline_ns == 0).then_some(entry.lifetime_ms);
    let paired = CaptureEntry {
        lifetime_ms: live.map_or(entry.lifetime_ms, |_| 0),
        ..entry.clone()
    };
    let (_, mut body) = Record::Insert(paired).body().unwrap();
    body.splice(72..72, live.unwrap_or(0).to_le_bytes());
    (4, body)
}

pub(crate) fn dated_replace(old: &Record, new: &CaptureEntry) -> (u8, Vec<u8>) {
    let (_, mut body) = old.body().unwrap();
    body.extend(dated_insert(new).1);
    (5, body)
}

pub(crate) fn stamp_record(stamp: &BootStamp) -> (u8, Vec<u8>) {
    (6, stamp.encode().to_vec())
}

pub(crate) fn plain(record: &Record) -> (u8, Vec<u8>) {
    record.body().unwrap()
}

pub(crate) fn packed_bodies(
    write: BlockWrite,
    first: Block,
    bodies: &[(u8, Vec<u8>)],
) -> Vec<Box<[u8; UNIT_LEN]>> {
    let mut packer = Packer::under(write);
    for (seq, (kind, body)) in (0..).zip(bodies) {
        push(&mut packer, seq, (*kind, body));
    }
    packer.seal();
    let mut units = Vec::new();
    while let Some(payload) = packer.sealed.pop_front() {
        let block = Block {
            lsn: first.lsn + units.len() as u64,
            ..first
        };
        let mut unit = Box::new([0; UNIT_LEN]);
        seal_under(Crc32c::detect(), write, block, &payload, &mut unit);
        units.push(unit);
    }
    units
}

fn live_entry(slot: usize, session: u64, live_s: u32) -> CaptureEntry {
    CaptureEntry {
        session,
        deadline_ns: 0,
        lifetime_ms: live_s,
        ..super::capture_tests::entry(slot, 2, 64 * slot as u64)
    }
}

#[test]
fn a_dated_insert_and_a_dated_replace_decode_to_the_entry_s_pair_or_live_second() {
    let live = live_entry(3, SESSION, LIVE);
    let paired = CaptureEntry {
        deadline_ns: 7_000_000_123,
        lifetime_ms: 60_000,
        ..live.clone()
    };
    let neither = live_entry(3, SESSION, 0);
    for entry in [&live, &paired, &neither] {
        let (kind, body) = dated_insert(entry);
        assert_eq!(body.len(), 76 + 8 * entry.extents.len());
        assert_eq!(
            Record::decode(kind, &body),
            Some(Record::Insert(entry.clone()))
        );
        assert_eq!(Record::decode(kind, &body[..body.len() - 1]), None);
        assert_eq!(Record::decode(1, &body), None, "kind 1 is 72 fixed bytes");
        let old = super::delta_tests::remove(&paired, super::delta::Cause::Evict);
        let (kind, body) = dated_replace(&old, entry);
        let Some(Record::Replace { new, .. }) = Record::decode(kind, &body) else {
            panic!("the dated replace decodes");
        };
        assert_eq!(&new, entry);
        assert_eq!(Record::decode(3, &body), None, "kind 3 is 72 fixed bytes");
    }
    let (kind, mut both) = dated_insert(&paired);
    both[72..76].copy_from_slice(&LIVE.to_le_bytes());
    assert_eq!(Record::decode(kind, &both), Some(Record::Insert(paired)));
    let (kind, mut halved) = dated_insert(&live);
    halved[64..68].copy_from_slice(&5u32.to_le_bytes());
    let Some(Record::Insert(folded)) = Record::decode(kind, &halved) else {
        panic!("the insert decodes");
    };
    assert_eq!((folded.deadline_ns, folded.lifetime_ms), (1, 5));
    let stamp = stamped(SESSION).encode();
    assert_eq!(Record::decode(6, &stamp), Some(Record::Stamp(stamp)));
    assert_eq!(Record::decode(6, &stamp[1..]), None);
    assert_eq!(Record::decode(7, &stamp), None);
}

fn replayed(
    write: BlockWrite,
    units: &Units,
    (session, bodies): (u64, &[(u8, Vec<u8>)]),
) -> SlotLoad {
    let first = Block {
        shard: shard(),
        session,
        lsn: 0,
    };
    let blocks = packed_bodies(write, first, bodies);
    let count = blocks.len() as u64;
    let prefix = Layout {
        units: FIRST_SLOT_UNIT + count,
        ..no_suffix()
    };
    let ancestry = [Suffix {
        session,
        start: 0,
        certified: count,
        end: count,
    }];
    let mut decode = SlotDecode::new(
        (Crc32c::detect(), write),
        checkpoint(CAPTURE),
        units.len() as u32,
        READER,
        limits(),
        routing(4),
        (prefix, 0, &ancestry),
    )
    .unwrap();
    let bytes = blocks.iter().flat_map(|unit| unit.iter().copied());
    decode.blocks(0, count, bytes.collect());
    finished(decode, units, 0, Some(&blocks))
}

fn suffix_entries() -> [CaptureEntry; 3] {
    let paired = CaptureEntry {
        deadline_ns: 7_000_000_123,
        lifetime_ms: 60_000,
        ..live_entry(701, SESSION, 0)
    };
    [
        live_entry(700, SESSION, LIVE),
        paired,
        live_entry(702, SESSION, 0),
    ]
}

#[test]
fn a_suffix_s_stamp_and_its_dated_inserts_reach_the_load_at_both_block_writes() {
    for write in BOTH {
        let rows = mixed(41);
        let stamp = stamped(SESSION);
        let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
        let inserts = suffix_entries();
        let mut bodies = vec![stamp_record(&stamp)];
        bodies.extend(inserts.iter().map(dated_insert));
        let slot = replayed(write, &units, (SESSION, &bodies));
        assert!(slot.suffix.installable(), "{write:?}: {:?}", slot.suffix);
        assert!(restores(&slot, SESSION), "{write:?}");
        let mut all = rows.clone();
        all.extend(inserts);
        assert_eq!(whole(slot), GuardedLoad::Warm(canonical(all)), "{write:?}");
    }
}

#[test]
fn a_suffix_with_no_stamp_or_another_stamp_than_its_checkpoint_s_gives_the_session_no_stamp() {
    let write = BlockWrite::Atomic;
    let rows = mixed(41);
    let stamp = stamped(SESSION);
    let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
    let inserts = suffix_entries();
    let dated: Vec<_> = inserts.iter().map(dated_insert).collect();
    let other = BootStamp::of(&witness(HOST, BOOT, 8, (100, 200)), SESSION);
    let mut moved = vec![stamp_record(&other)];
    moved.extend(dated.iter().cloned());
    for (what, bodies) in [("no stamp", &dated), ("another marker", &moved)] {
        let slot = replayed(write, &units, (SESSION, bodies));
        assert!(slot.suffix.installable(), "{what}: {:?}", slot.suffix);
        assert!(!restores(&slot, SESSION), "{what}");
        assert_eq!(slot.verdict, Ok(()), "{what}");
    }
}

#[test]
fn a_stamp_record_that_is_malformed_or_stands_behind_another_record_is_a_hole() {
    let write = BlockWrite::Atomic;
    let rows = mixed(41);
    let stamp = stamped(SESSION);
    let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
    let [live, paired, neither] = suffix_entries();
    let late = stamped(SESSION + 2);
    let filler = |count: usize| -> Vec<(u8, Vec<u8>)> {
        let entries = (0..count).map(|at| live_entry(800 + at, SESSION, LIVE));
        entries.map(|entry| dated_insert(&entry)).collect()
    };
    let mut second_block = vec![stamp_record(&stamp)];
    second_block.extend(filler(60));
    let behind = second_block.len();
    second_block.push(stamp_record(&stamp));
    let cases: [(&str, Vec<Body>); 4] = [
        (
            "a stamp behind an insert",
            vec![dated_insert(&live), stamp_record(&stamp)],
        ),
        (
            "a second stamp",
            vec![stamp_record(&stamp), stamp_record(&stamp)],
        ),
        (
            "a stamp whose since lies above its session",
            vec![stamp_record(&late), dated_insert(&paired)],
        ),
        ("a stamp in the suffix's second block", second_block),
    ];
    for (what, bodies) in cases {
        let blocks = packed_bodies(write, super::delta_tests::block(0), &bodies);
        assert!(
            what != "a stamp in the suffix's second block" || blocks.len() == 2 && behind > 40,
            "{what}: {} blocks",
            blocks.len()
        );
        let slot = replayed(write, &units, (SESSION, &bodies));
        assert!(!slot.suffix.installable(), "{what}: {:?}", slot.suffix);
        assert_eq!(slot.suffix.damage.len(), 1, "{what}");
    }
    let whole = vec![stamp_record(&stamp), dated_insert(&neither)];
    assert!(
        replayed(write, &units, (SESSION, &whole))
            .suffix
            .installable()
    );
}

#[test]
fn a_dated_insert_of_another_session_than_its_suffix_s_loads_without_its_live_second() {
    let write = BlockWrite::Atomic;
    let rows = mixed(41);
    let stamp = stamped(SESSION);
    let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
    let earlier = live_entry(700, SESSION - 2, LIVE);
    let own = live_entry(701, SESSION, LIVE);
    let bodies = vec![
        stamp_record(&stamp),
        dated_insert(&earlier),
        dated_insert(&own),
    ];
    let slot = replayed(write, &units, (SESSION, &bodies));
    assert!(slot.suffix.installable(), "{:?}", slot.suffix);
    let loaded = super::checkpoint_tests::loaded(whole(slot));
    let pair_of = |slot: usize| {
        let entry = loaded.iter().find(|entry| entry.slot() == slot).unwrap();
        (entry.deadline_ns, entry.lifetime_ms)
    };
    assert_eq!(pair_of(700), (0, 0));
    assert_eq!(pair_of(701), (0, LIVE));
}

#[test]
fn the_encoders_write_form_0_and_the_kinds_1_to_3_with_no_byte_of_the_dated_forms() {
    assert_eq!(super::checkpoint::WRITTEN_FORM, 0);
    assert_eq!(super::delta::WRITTEN_KINDS, (1, 3));
    for write in BOTH {
        let entries = one_tenure(82, sized);
        let seal = (Crc32c::detect(), write);
        let members = (&entries[..], Counted::of(&entries));
        let units = encode_counted(
            seal,
            checkpoint(CAPTURE),
            members,
            u32::MAX,
            &mut Vec::new(),
        )
        .unwrap();
        let first = logical(write, &units[0]);
        assert!(first[20..].iter().all(|&byte| byte == 0), "{write:?}");
        for unit in &units[1..] {
            let payload = logical(write, unit);
            assert_eq!(payload[4], 0, "{write:?}");
            let filled = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
            for row in 0..filled {
                let base = 8 + row * stride(write);
                let free = &payload[base + 74..base + 80];
                assert!(free.iter().all(|&byte| byte == 0), "{write:?}");
            }
        }
    }
    let entry = one_tenure(1, sized).remove(0);
    let removal = super::delta_tests::remove(&entry, super::delta::Cause::Evict);
    let identity = super::delta::identity_of(&entry);
    let replace = Record::Replace {
        old: identity,
        cause: super::delta::Cause::Evict,
        new: entry.clone(),
    };
    let bodies = [Record::Insert(entry), removal, replace].map(|record| {
        let (kind, body) = record.body().unwrap();
        (kind, body.len())
    });
    assert_eq!(bodies, [(1, 72 + 8), (2, 57), (3, 57 + 72 + 8)]);
}

#[test]
fn the_estimates_of_a_full_slot_and_a_full_suffix_are_those_of_the_undated_forms() {
    let windows = (
        crate::storage::checkpoint::WINDOWS,
        crate::storage::checkpoint::READ_LEN as usize,
    );
    let slot = |destinations| SlotDecode::bytes((26, 26), &limits(), destinations, windows);
    assert_eq!((slot(1), slot(4)), (Some(13_190_433), Some(13_263_865)));
    let suffix = super::delta_replay::bytes;
    assert_eq!(
        (suffix(1), suffix(64), suffix(4096)),
        (Some(111_556), Some(7_139_584), Some(456_933_376))
    );
}

type Blocks = Vec<Box<[u8; UNIT_LEN]>>;

fn decoding(
    write: BlockWrite,
    slot: (Checkpoint, usize),
    reader: u64,
    replay: &[Suffix],
) -> SlotDecode {
    let end = replay.iter().map(|suffix| suffix.end).max().unwrap_or(0);
    let prefix = Layout {
        units: FIRST_SLOT_UNIT + end,
        ..no_suffix()
    };
    SlotDecode::new(
        (Crc32c::detect(), write),
        slot.0,
        slot.1 as u32,
        reader,
        limits(),
        routing(4),
        (prefix, 0, replay),
    )
    .unwrap()
}

fn feed(decode: &mut SlotDecode, lsn: u64, blocks: &Blocks) {
    let bytes = blocks.iter().flat_map(|unit| unit.iter().copied());
    decode.blocks(lsn, blocks.len() as u64, bytes.collect());
}

fn bytes_of(units: &[Box<[u8; UNIT_LEN]>]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.iter().copied()).collect()
}

fn confirm(decode: &mut SlotDecode, units: &Units, fed: Option<&Blocks>) {
    while let Some(reread) = decode.take_reread(|_, _| true) {
        let job = match reread {
            Reread::Units { first, count } => {
                let (from, to) = (first as usize, (first + count) as usize);
                Some(decode.window(first, count, bytes_of(&units[from..to])))
            }
            Reread::Blocks { lsn, count } => {
                let blocks = fed.expect("a suffix reread follows a fed suffix");
                let (from, to) = (lsn as usize, (lsn + count) as usize);
                decode.blocks(lsn, count, bytes_of(&blocks[from..to]));
                None
            }
        };
        settle(decode, job);
    }
}

fn finished(mut decode: SlotDecode, units: &Units, from: usize, fed: Option<&Blocks>) -> SlotLoad {
    for (at, unit) in units.iter().enumerate().skip(from) {
        let job = decode.window(at as u32, 1, unit.to_vec());
        settle(&mut decode, Some(job));
    }
    settle(&mut decode, None);
    confirm(&mut decode, units, fed);
    decode.finish().expect("no helper failed")
}

#[test]
fn a_dated_row_of_a_session_above_its_checkpoint_s_loads_without_its_live_second_and_with_its_pair()
{
    for write in BOTH {
        let rows = mixed(41);
        let below = Checkpoint {
            session: SESSION - 2,
            ..checkpoint(CAPTURE)
        };
        let stamp = stamped(SESSION - 2);
        let units = dated_slot(write, below, &rows, Some(&stamp));
        let decode = decoding(write, (below, units.len()), READER, &[]);
        let slot = finished(decode, &units, 0, None);
        let cleared = rows.iter().cloned().map(|mut entry| {
            if entry.deadline_ns == 0 {
                entry.lifetime_ms = 0;
            }
            entry
        });
        let cleared: Vec<_> = cleared.collect();
        assert!(
            rows.iter().any(|row| row.deadline_ns != 0),
            "a row with a pair"
        );
        assert_ne!(cleared, rows, "a row with a live second");
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(canonical(cleared)),
            "{write:?}"
        );
    }
}

#[test]
fn a_replayed_suffix_of_a_session_below_its_checkpoint_s_leaves_the_load_no_rule() {
    let write = BlockWrite::Atomic;
    let rows = mixed(41);
    let stamp = stamped(SESSION);
    let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
    let elsewhere = witness(HOST, "11111111-2222-4333-8444-555555555555", 7, (100, 200));
    for (what, session, restored) in [
        ("the checkpoint's session", SESSION, true),
        ("a session below the checkpoint's", SESSION - 2, false),
    ] {
        let own = match restored {
            true => stamp,
            false => BootStamp::of(&elsewhere, session),
        };
        let bodies = [
            stamp_record(&own),
            dated_insert(&live_entry(700, session, LIVE)),
        ];
        let first = Block {
            shard: shard(),
            session,
            lsn: 0,
        };
        let blocks = packed_bodies(write, first, &bodies);
        let suffix = Suffix {
            session,
            start: 0,
            certified: blocks.len() as u64,
            end: blocks.len() as u64,
        };
        let mut decode = decoding(write, (checkpoint(CAPTURE), units.len()), READER, &[suffix]);
        feed(&mut decode, 0, &blocks);
        let slot = finished(decode, &units, 0, Some(&blocks));
        assert!(slot.suffix.installable(), "{what}: {:?}", slot.suffix);
        assert_eq!(restores(&slot, session), restored, "{what}");
        assert_eq!(restores(&slot, SESSION), restored, "{what}");
    }
}

#[test]
fn a_suffix_of_the_checkpoint_s_session_with_no_block_written_leaves_the_checkpoint_s_stamp() {
    for write in BOTH {
        let rows = mixed(41);
        let stamp = stamped(SESSION);
        let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
        let blank: Blocks = vec![Box::new([0; UNIT_LEN]); 3];
        let reserved = Suffix {
            session: SESSION,
            start: 0,
            certified: 0,
            end: 3,
        };
        let mut decode = decoding(
            write,
            (checkpoint(CAPTURE), units.len()),
            READER,
            &[reserved],
        );
        feed(&mut decode, 0, &blank);
        let slot = finished(decode, &units, 0, Some(&blank));
        assert!(slot.suffix.installable(), "{write:?}: {:?}", slot.suffix);
        let tails: Vec<u64> = slot.suffix.tails.iter().map(|hole| hole.lsn).collect();
        assert_eq!(tails, [0], "{write:?}");
        assert!(restores(&slot, SESSION), "{write:?}");
        let later = Suffix {
            session: READER,
            ..reserved
        };
        let mut decode = decoding(
            write,
            (checkpoint(CAPTURE), units.len()),
            READER + 2,
            &[later],
        );
        feed(&mut decode, 0, &blank);
        let slot = finished(decode, &units, 0, Some(&blank));
        let rule = BootRule::of(READER + 2, Some(&here()), &slot.writers);
        assert!(
            !rule.restores(SESSION),
            "{write:?}: an unwritten direct predecessor"
        );
    }
}

#[test]
fn a_closed_suffix_gives_its_session_a_stamp_only_where_the_replay_reads_its_first_block() {
    let write = BlockWrite::Atomic;
    let rows = mixed(41);
    let stamp = stamped(SESSION);
    let units = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&stamp));
    let (closed, last, own) = (READER, READER + 2, READER + 4);
    let insert = |slot: usize, session: u64| live_entry(slot, session, LIVE);
    let written = |session: u64, lsn: u64, slot: usize| {
        let bodies = [stamp_record(&stamp), dated_insert(&insert(slot, session))];
        let first = Block {
            shard: shard(),
            session,
            lsn,
        };
        packed_bodies(write, first, &bodies)
    };
    let mut blocks = written(closed, 0, 700);
    let end = blocks.len() as u64;
    let followed = written(last, end, 701);
    blocks.extend(followed.iter().cloned());
    let total = blocks.len() as u64;
    for (what, certified) in [("closed at its start", 0), ("closed above its blocks", end)] {
        let ancestry = [
            Suffix {
                session: closed,
                start: 0,
                certified,
                end,
            },
            Suffix {
                session: last,
                start: end,
                certified: total,
                end: total,
            },
        ];
        let mut decode = decoding(write, (checkpoint(CAPTURE), units.len()), own, &ancestry);
        let read = certified == end;
        if read {
            let below: Blocks = blocks[..end as usize].to_vec();
            feed(&mut decode, 0, &below);
        }
        feed(&mut decode, end, &followed);
        let slot = finished(decode, &units, 0, Some(&blocks));
        assert!(slot.suffix.installable(), "{what}: {:?}", slot.suffix);
        let stops: Vec<u64> = (slot.suffix.tails.iter())
            .filter(|hole| hole.cause == BlockHole::Closed)
            .map(|hole| hole.lsn)
            .collect();
        let expected: &[u64] = if read { &[] } else { &[0] };
        assert_eq!(stops, expected, "{what}");
        let rule = BootRule::of(own, Some(&here()), &slot.writers);
        assert!(rule.covers(&slot.writers), "{what}");
        assert_eq!(
            [SESSION, closed, last].map(|session| rule.restores(session)),
            [true, read, true],
            "{what}"
        );
        let mut all = rows.clone();
        all.extend(read.then(|| insert(700, closed)));
        all.push(insert(701, last));
        assert_eq!(whole(slot), GuardedLoad::Warm(canonical(all)), "{what}");
    }
}

#[test]
fn a_second_read_of_unit_0_or_of_a_suffix_s_first_block_that_gives_another_stamp_leaves_the_session_no_stamp()
 {
    let write = BlockWrite::Atomic;
    let rows = mixed(41);
    let one = stamped(SESSION);
    let two = BootStamp::of(&witness(HOST, BOOT, 7, (100, 300)), SESSION);
    let first = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&one));
    let second = dated_slot(write, checkpoint(CAPTURE), &rows, Some(&two));
    let mut torn = first[0].clone();
    torn[UNIT_LEN - 1] ^= 1;
    let copies = [
        ("the same stamp", &first[0], &first[0], true),
        (
            "another stamp behind the adopted one",
            &first[0],
            &second[0],
            false,
        ),
        (
            "another stamp ahead of the adopted one",
            &second[0],
            &first[0],
            false,
        ),
        (
            "a torn copy behind the adopted one",
            &first[0],
            &torn,
            false,
        ),
    ];
    for (what, adopted, dropped, restored) in copies {
        let mut decode = decoding(write, (checkpoint(CAPTURE), first.len()), READER, &[]);
        let lands = decode.window(0, 1, adopted.to_vec());
        let late = decode.window(0, 1, dropped.to_vec());
        settle(&mut decode, Some(lands));
        settle(&mut decode, Some(late));
        let slot = finished(decode, &first, 1, None);
        assert_eq!(restores(&slot, SESSION), restored, "{what}");
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(canonical(rows.clone())),
            "{what}"
        );
    }
    let record = |stamp: &BootStamp| {
        let bodies = [
            stamp_record(stamp),
            dated_insert(&live_entry(700, SESSION, LIVE)),
        ];
        packed_bodies(write, super::delta_tests::block(0), &bodies)
    };
    for (what, late, restored) in [
        ("the same stamp", &one, true),
        ("another stamp", &two, false),
    ] {
        let blocks = record(&one);
        let suffix = Suffix {
            session: SESSION,
            start: 0,
            certified: blocks.len() as u64,
            end: blocks.len() as u64,
        };
        let mut decode = decoding(write, (checkpoint(CAPTURE), first.len()), READER, &[suffix]);
        feed(&mut decode, 0, &blocks);
        settle(&mut decode, None);
        feed(&mut decode, 0, &record(late));
        let slot = finished(decode, &first, 0, Some(&blocks));
        assert!(slot.suffix.installable(), "{what}: {:?}", slot.suffix);
        assert_eq!(restores(&slot, SESSION), restored, "{what}");
    }
}

#[test]
fn rows_of_one_entry_that_store_a_zero_deadline_and_a_deadline_of_one_beside_one_lifetime_load_the_slot_cold()
 {
    let two_rows = |deadline_ns: u64| {
        let mut entries = one_tenure(3, sized);
        entries[1].deadline_ns = deadline_ns;
        let second = super::capture_tests::entry(0, 2, 800).extents[0];
        entries[1].extents.push(second);
        entries
    };
    for write in BOTH {
        let first_row = 8 + stride(write) + 56;
        let zeroed = |at: usize, payload: &mut Vec<u8>| {
            if at == 1 {
                assert_eq!(payload[first_row..first_row + 8], 1u64.to_le_bytes());
                payload[first_row] = 0;
            }
        };
        let entries = two_rows(1);
        let seal = (Crc32c::detect(), write);
        let encoded = |entries: &[CaptureEntry]| {
            let members = (entries, Counted::of(entries));
            encode_counted(
                seal,
                checkpoint(CAPTURE),
                members,
                u32::MAX,
                &mut Vec::new(),
            )
            .unwrap()
        };
        let agreeing = encoded(&entries);
        let mut differing = agreeing.clone();
        let mut payload = logical(write, &differing[1]);
        zeroed(1, &mut payload);
        differing[1] = sealed_under(write, checkpoint(CAPTURE), 1, &payload);
        let dated = |change: &dyn Fn(usize, &mut Vec<u8>)| {
            dated_slot_with(write, checkpoint(CAPTURE), &entries, None, change)
        };
        for (form, agreeing, differing) in [
            (0, agreeing, differing),
            (2, dated(&|_, _| ()), dated(&zeroed)),
        ] {
            let case = format!("{write:?}, form {form}");
            let slot = load(write, &entries, &agreeing);
            assert_eq!(whole(slot), GuardedLoad::Warm(entries.clone()), "{case}");
            let slot = load(write, &entries, &differing);
            assert_eq!(slot.verdict, Err(super::LoadRefusal::StaleWrite), "{case}");
            assert!(cold(&slot.load()), "{case}");
        }
        let mut both_zero = encoded(&entries);
        zero_each_deadline_of_one(write, &mut both_zero);
        let slot = load(write, &entries, &both_zero);
        assert_eq!(
            whole(slot),
            GuardedLoad::Warm(two_rows(1)),
            "{write:?}: both rows fold"
        );
    }
}
