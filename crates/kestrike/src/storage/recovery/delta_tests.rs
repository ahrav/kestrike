//! The delta block codec: records round-trip through packed blocks whatever the split, a damaged, truncated or
//! foreign block decodes as a hole, and the region arithmetic places LSNs after the slots.

use super::capture::CaptureEntry;
use super::capture_tests::entry;
use super::delta::*;
use crate::failover::records::Layout;
use crate::net::ownership::Shard;
use crate::storage::extent::ExtentLocator;
use crate::storage::record::{Crc32c, HeaderMismatch};
use crate::storage::seeded::SplitMix64;

pub(crate) const SESSION: u64 = (3 << 32) | 4;
const ATOMIC: crate::storage::device::BlockWrite = crate::storage::device::BlockWrite::Atomic;

pub(crate) fn shard() -> Shard {
    Shard::new(7).unwrap()
}

pub(crate) fn block(lsn: u64) -> Block {
    Block {
        shard: shard(),
        session: SESSION,
        lsn,
    }
}

pub(crate) fn wide(slot: usize, start: u64, extents: usize) -> CaptureEntry {
    let mut entry = entry(slot, 2, start);
    entry.session = SESSION;
    entry.extents = (0..extents as u64)
        .map(|at| ExtentLocator::new(start + at, 1).unwrap().bits())
        .collect();
    entry
}

pub(crate) fn remove(entry: &CaptureEntry, cause: Cause) -> Record {
    Record::Remove {
        identity: identity_of(entry),
        cause,
    }
}

pub(crate) fn keep_removed() {
    SHORTENED.with_borrow_mut(|held| {
        held.get_or_insert_default();
    });
}

pub(crate) fn whole(record: Record, own: u64) -> Record {
    let Record::Short { old, cause, new } = record else {
        return record;
    };
    let name = old.removed(own).name;
    let identity = SHORTENED.with_borrow(|held| held.as_ref()?.get(&name).copied());
    let identity = identity.unwrap_or_else(|| panic!("no removal of {name:?} was written"));
    match new {
        Some(new) => Record::Replace {
            old: identity,
            cause,
            new,
        },
        None => Record::Remove { identity, cause },
    }
}

/// The kind and the body, laid by hand, of `record` in a log of session `own` that writes its removals short.
pub(crate) fn written_body(record: &Record, own: u64) -> (u8, Vec<u8>) {
    let (old, cause, new) = match record {
        Record::Remove { identity, cause } => (identity, *cause, None),
        Record::Replace { old, cause, new } => (old, *cause, Some((new, None))),
        _ => return record.body().unwrap(),
    };
    let old = CaptureEntry {
        allocation: old.allocation,
        session: old.session,
        ..CaptureEntry::default()
    };
    short_body(&old, cause, own, new)
}

/// Feeds `part` and decodes the record it completes, as replay does.
pub(crate) fn fed(assembler: &mut Assembler, part: Part) -> Result<Option<Record>, BlockHole> {
    let Some(body) = assembler.feed(part)? else {
        return Ok(None);
    };
    Record::decode(part.0.kind, &body)
        .map(Some)
        .ok_or(BlockHole::Content)
}

/// Pushes a record of kind byte `kind` whose body is `body`.
pub(crate) fn push(packer: &mut Packer, seq: u64, (kind, body): (u8, &[u8])) {
    packer.push(seq, (kind, body.len()), |out| out.extend_from_slice(body));
}

/// The block `block` of `bodies`, in the form of the calling thread's device.
pub(crate) fn sealed_bodies(block: Block, bodies: &[(u8, Vec<u8>)]) -> Box<[u8; UNIT_LEN]> {
    let write = crate::storage::volume_fixture::block_write();
    let mut packer = Packer::under(write);
    for (seq, (kind, body)) in (0..).zip(bodies) {
        push(&mut packer, seq, (*kind, body));
    }
    packer.seal();
    assert_eq!(packer.sealed.len(), 1, "the bodies fit one block");
    let mut unit = Box::new([0; UNIT_LEN]);
    let payload = &packer.sealed[0];
    super::delta::seal_under(Crc32c::detect(), write, block, payload, &mut unit);
    unit
}

pub(crate) fn packed(first: u64, records: &[Record]) -> Vec<Box<[u8; UNIT_LEN]>> {
    packed_as(block(first), records)
}

/// `records` packed into the blocks of `first`'s shard and session from `first`'s LSN on.
pub(crate) fn packed_as(first: Block, records: &[Record]) -> Vec<Box<[u8; UNIT_LEN]>> {
    packed_at(first, (0..).zip(records))
}

/// `packed_at` packs each record with its supplied sequence number. Output blocks use `first.shard` and
/// `first.session` and have consecutive LSNs starting at `first.lsn`.
pub(crate) fn packed_at<'a>(
    first: Block,
    records: impl IntoIterator<Item = (u64, &'a Record)>,
) -> Vec<Box<[u8; UNIT_LEN]>> {
    let records = records.into_iter();
    packed_bodies(
        ATOMIC,
        first,
        records.map(|(seq, record)| (seq, record.body().unwrap())),
    )
}

pub(crate) fn packed_bodies(
    write: crate::storage::device::BlockWrite,
    first: Block,
    bodies: impl IntoIterator<Item = (u64, (u8, Vec<u8>))>,
) -> Vec<Box<[u8; UNIT_LEN]>> {
    let mut packer = Packer::under(write);
    for (seq, (kind, body)) in bodies {
        push(&mut packer, seq, (kind, &body));
    }
    packer.seal();
    let mut units = Vec::new();
    while let Some(payload) = packer.sealed.pop_front() {
        let lsn = first.lsn + units.len() as u64;
        let mut unit = Box::new([0; UNIT_LEN]);
        let block = Block { lsn, ..first };
        seal_under(Crc32c::detect(), write, block, &payload, &mut unit);
        units.push(unit);
    }
    units
}

pub(crate) fn packed_in<'a>(
    command: u64,
    first: Block,
    records: impl IntoIterator<Item = (u64, &'a Record)>,
) -> Vec<Box<[u8; UNIT_LEN]>> {
    let crc = Crc32c::detect();
    let mut packer = Packer::default();
    for (seq, record) in records {
        let (kind, body) = record.body().unwrap();
        push(&mut packer, seq, (kind, &body));
    }
    packer.seal();
    let mut units = Vec::new();
    while let Some(mut payload) = packer.sealed.pop_front() {
        let lsn = first.lsn + units.len() as u64;
        restate(&mut payload, lsn - command);
        units.push(seal(crc, Block { lsn, ..first }, &payload));
    }
    units
}

pub(crate) fn renamed(block: Block, command: u64, unit: &[u8]) -> Box<[u8; UNIT_LEN]> {
    let mut payload = unit[UNIT_LEN - room()..].to_vec();
    name(&mut payload, block.lsn - command);
    seal(Crc32c::detect(), block, &payload)
}

pub(crate) fn packed_sectored(first: u64, records: &[Record]) -> Vec<Box<[u8; UNIT_LEN]>> {
    packed_sectored_from(first, 0, records)
}

pub(crate) fn packed_sectored_from(
    first: u64,
    seq: u64,
    records: &[Record],
) -> Vec<Box<[u8; UNIT_LEN]>> {
    packed_sectored_at(block(first), seq, records)
}

pub(crate) fn packed_sectored_at(
    first: Block,
    seq: u64,
    records: &[Record],
) -> Vec<Box<[u8; UNIT_LEN]>> {
    let crc = Crc32c::detect();
    let sealed = crate::storage::device::BlockWrite::Sealed;
    let mut packer = Packer::under(sealed);
    for (seq, record) in (seq..).zip(records) {
        let (kind, body) = record.body().unwrap();
        push(&mut packer, seq, (kind, &body));
    }
    packer.seal();
    let mut units = Vec::new();
    while let Some(payload) = packer.sealed.pop_front() {
        let block = Block {
            lsn: first.lsn + units.len() as u64,
            ..first
        };
        let mut unit = Box::new([0; UNIT_LEN]);
        seal_under(crc, sealed, block, &payload, &mut unit);
        units.push(unit);
    }
    units
}

pub(crate) fn unpacked(first: u64, units: &[Box<[u8; UNIT_LEN]>]) -> Vec<(u64, Record)> {
    let crc = Crc32c::detect();
    let mut assembler = Assembler::default();
    let mut records = Vec::new();
    for (at, unit) in units.iter().enumerate() {
        let decoded = decode(
            crc,
            block(first + at as u64),
            SESSION,
            &unit[..],
            Vec::new(),
        )
        .unwrap();
        assembler.admit(&decoded).unwrap();
        for part in decoded {
            if let Some(record) = fed(&mut assembler, part).unwrap() {
                records.push((records.len() as u64, whole(record, SESSION)));
            }
        }
    }
    records
}

fn random_record(rng: &mut SplitMix64, at: usize) -> Record {
    let extents = 1 + rng.below(4) as usize * rng.below(700) as usize;
    let entry = wide(at, 8 * at as u64, extents);
    match rng.below(3) {
        0 => Record::Insert(entry),
        1 => remove(&entry, Cause::Invalidate),
        _ => Record::Replace {
            old: identity_of(&entry),
            cause: Cause::Evict,
            new: wide(at + 1, 8 * at as u64 + 4, 1 + rng.below(3) as usize),
        },
    }
}

#[test]
fn records_round_trip_through_packed_blocks_in_any_split() {
    let mut rng = SplitMix64::new(0x1444);
    for round in 0..40 {
        let count = 1 + rng.below(12) as usize;
        let records: Vec<Record> = (0..count).map(|at| random_record(&mut rng, at)).collect();
        let units = packed(round, &records);
        let decoded = unpacked(round, &units);
        let expected: Vec<(u64, Record)> = records
            .iter()
            .cloned()
            .enumerate()
            .map(|(seq, record)| (seq as u64, record))
            .collect();
        assert_eq!(decoded, expected, "round {round}: {} units", units.len());
        let bodies: usize = records.iter().map(|r| r.body().unwrap().1.len()).sum();
        assert!(
            units.len() >= bodies.div_ceil(room()),
            "round {round}: the parts fill the blocks"
        );
    }
    let mut timed = wide(3, 40, 2);
    (timed.deadline_ns, timed.lifetime_ms, timed.tail) = (0x0102_0304_0506_0708, 0x0A0B_0C0D, 4095);
    let records = [
        Record::Insert(timed.clone()),
        remove(&timed, Cause::Expire),
        Record::Replace {
            old: identity_of(&timed),
            cause: Cause::Expire,
            new: timed,
        },
    ];
    let decoded = unpacked(0, &packed(0, &records));
    assert_eq!(decoded.len(), records.len());
    for ((_, decoded), record) in decoded.iter().zip(&records) {
        assert_eq!(decoded, record);
    }
}

/// The packer's payload room is the payload of the block's record layout, so a sealed payload and its header fill
/// one unit exactly.
#[test]
fn a_payload_and_its_header_fill_one_unit() {
    let (_, layout) = super::checkpoint::layout();
    assert_eq!(layout.body_len() as usize, room());
    assert_eq!(layout.header_bytes() + room(), UNIT_LEN);
    assert_eq!(layout.chunk_count(), 1);
}

#[test]
fn a_record_wider_than_a_block_spans_consecutive_blocks_and_its_placement_names_its_last_block() {
    let widest = Record::Replace {
        old: identity_of(&wide(0, 0, 1)),
        cause: Cause::Evict,
        new: wide(1, 100, 2115),
    };
    assert_eq!(widest.body().unwrap().1.len(), 57 + 72 + 8 * 2115);
    assert_eq!(
        unpacked(0, &packed(0, std::slice::from_ref(&widest))),
        vec![(0, widest)]
    );
    let record = Record::Insert(wide(1, 100, 2115));
    let (kind, body) = record.body().unwrap();
    assert!(
        body.len() > 4 * room(),
        "the widest entry spans many blocks"
    );
    let mut packer = Packer::default();
    let short = Record::Insert(wide(0, 0, 1));
    let (short_kind, short_body) = short.body().unwrap();
    assert_eq!(Packer::plan(ATOMIC, 0, short_body.len()), Some((0, 1)));
    push(&mut packer, 0, (short_kind, &short_body));
    let placed = Packer::plan(ATOMIC, packer.open.len(), body.len()).unwrap();
    assert!(placed.0 >= 4 && placed.1 >= 5);
    push(&mut packer, 1, (kind, &body));
    packer.seal();
    let mut units = Vec::new();
    while let Some(payload) = packer.sealed.pop_front() {
        units.push(seal(Crc32c::detect(), block(units.len() as u64), &payload));
    }
    assert_eq!(units.len(), placed.0 + 1);
    let decoded = unpacked(0, &units);
    assert_eq!(decoded, vec![(0, short), (1, record)]);
}

#[test]
fn an_entry_with_no_extent_or_too_many_has_no_body() {
    let mut none = wide(0, 0, 1);
    none.extents.clear();
    assert_eq!(Record::Insert(none).body(), None);
    let many = wide(0, 0, usize::from(u16::MAX) + 1);
    assert_eq!(Record::Insert(many).body(), None);
    let past_limit = wide(0, 0, 2116);
    let mut whole_unit_tail = wide(0, 0, 1);
    whole_unit_tail.tail = 4096;
    let mut long = wide(0, 0, 1);
    long.extents[0] = ExtentLocator::new(0, 65).unwrap().bits();
    for entry in [past_limit, whole_unit_tail, long] {
        assert_eq!(Record::Insert(entry).body(), None);
    }
}

#[test]
fn the_overlap_check_ignores_what_its_buffer_held_and_leaves_it_empty() {
    let mut descending = wide(0, 8, 3);
    descending.extents.reverse();
    let mut overlapping = descending.clone();
    overlapping.extents[2] = overlapping.extents[0];
    // Two equal words read as overlapping spans, so a check that kept them would refuse the disjoint entry.
    let mut sorted = vec![u64::MAX; 2];
    let capacity = sorted.capacity();
    assert!(shaped_in(&descending, &mut sorted));
    assert!(sorted.is_empty());
    assert!(!shaped_in(&overlapping, &mut sorted));
    assert!(sorted.is_empty());
    assert!(sorted.capacity() >= capacity);
}

#[test]
fn a_block_of_another_lsn_session_or_shard_fails_identity_before_its_payload() {
    let crc = Crc32c::detect();
    let units = packed(5, &[Record::Insert(wide(0, 0, 1))]);
    let header = |block| match decode(crc, block, SESSION, &units[0][..], Vec::new()) {
        Err(BlockHole::Header(mismatch)) => mismatch,
        other => panic!("identity must fail first: {other:?}"),
    };
    assert!(matches!(
        header(block(5 + 3)),
        HeaderMismatch::Allocation {
            expected: 8,
            found: 5
        }
    ));
    assert!(matches!(
        header(Block {
            session: SESSION + 2,
            ..block(5)
        }),
        HeaderMismatch::Session { .. }
    ));
    assert!(matches!(
        header(Block {
            shard: Shard::new(8).unwrap(),
            ..block(5)
        }),
        HeaderMismatch::Key
    ));
    assert!(decode(crc, block(5), SESSION, &units[0][..], Vec::new()).is_ok());
}

#[test]
fn a_flipped_or_truncated_block_is_a_hole_and_never_another_decode() {
    let crc = Crc32c::detect();
    let records = [
        Record::Insert(wide(0, 0, 3)),
        remove(&wide(1, 8, 1), Cause::Expire),
    ];
    let units = packed(9, &records);
    let good = decode(crc, block(9), SESSION, &units[0][..], Vec::new()).unwrap();
    let used = {
        let (_, layout) = super::checkpoint::layout();
        let payload = &units[0][layout.header_bytes()..];
        layout.header_bytes() + payload.iter().rposition(|&b| b != 0).unwrap() + 1
    };
    let mut rng = SplitMix64::new(9);
    for _ in 0..400 {
        let mut torn = units[0].clone();
        let at = rng.below(used as u64) as usize;
        torn[at] ^= 1 << rng.below(8);
        let outcome = decode(crc, block(9), SESSION, &torn[..], Vec::new());
        assert!(outcome.is_err(), "byte {at}: a flipped block is a hole");
        assert_ne!(outcome.ok(), Some(good.clone()));
    }
    assert_eq!(
        decode(
            crc,
            block(9),
            SESSION,
            &units[0][..UNIT_LEN - 1],
            Vec::new()
        ),
        Err(BlockHole::Unread),
        "a short read is an unread unit, not checked content"
    );
    let mut dirty = units[0].clone();
    dirty[UNIT_LEN - 1] = 1;
    assert!(
        matches!(
            decode(crc, block(9), SESSION, &dirty[..], Vec::new()),
            Err(BlockHole::Chunk)
        ),
        "a nonzero trailing byte breaks the chunk crc"
    );
}

#[test]
fn a_block_whose_parts_do_not_chain_or_hold_a_malformed_body_is_a_hole() {
    let crc = Crc32c::detect();
    let (_, layout) = super::checkpoint::layout();
    let start = layout.header_bytes();
    let entry = wide(0, 0, 1);
    let units = packed(2, &[Record::Insert(entry.clone())]);
    // A block whose first part's sequence is not the block's first sequence.
    let mut payload = units[0][start..].to_vec();
    payload[..8].copy_from_slice(&7u64.to_le_bytes());
    let resealed = seal(crc, block(2), &payload[..payload.len()]);
    assert_eq!(
        decode(crc, block(2), SESSION, &resealed[..], Vec::new()),
        Err(BlockHole::Content)
    );
    // A part shortened by one byte leaves its last byte, the nonzero cause of an expiry, past the parts.
    let mut payload = packed(2, &[remove(&entry, Cause::Expire)])[0][start..].to_vec();
    let len = u16::from_le_bytes([payload[12], payload[13]]);
    payload[12..14].copy_from_slice(&(len - 1).to_le_bytes());
    let short = seal(crc, block(2), &payload);
    let decoded = decode(crc, block(2), SESSION, &short[..], Vec::new());
    assert!(
        matches!(decoded, Err(BlockHole::Content)),
        "the trailing body byte is nonzero past the part: {decoded:?}"
    );
    // A part shortened by a whole extent decodes, and its record is not one body of its kind.
    let mut payload = units[0][start..].to_vec();
    let len = u16::from_le_bytes([payload[12], payload[13]]);
    let body_end = 10 + PART_HEADER + usize::from(len);
    payload[12..14].copy_from_slice(&(len - 8).to_le_bytes());
    payload[body_end - 8..body_end].fill(0);
    let short = seal(crc, block(2), &payload);
    let decoded = decode(crc, block(2), SESSION, &short[..], Vec::new()).unwrap();
    let mut assembler = Assembler::default();
    assert_eq!(
        fed(&mut assembler, decoded[0]),
        Err(BlockHole::Content),
        "a body short of its extents is malformed"
    );
    let one = packed(2, &[remove(&entry, Cause::Expire)])[0][start..].to_vec();
    let two = packed(
        2,
        &[remove(&entry, Cause::Expire), remove(&entry, Cause::Evict)],
    )[0][start..]
        .to_vec();
    let patch = |payload: &[u8], at: usize, bytes: &[u8]| {
        let mut payload = payload.to_vec();
        payload[at..at + bytes.len()].copy_from_slice(bytes);
        seal(crc, block(2), &payload)
    };
    for (unit, case) in [
        (patch(&one, 11, &[1]), "a nonzero pad byte"),
        (patch(&one, 10, &[9]), "a kind past 8"),
        (
            patch(&one, 22, &1u16.to_le_bytes()),
            "an index at its count",
        ),
        (patch(&one, 12, &0u16.to_le_bytes()), "an empty part"),
        (patch(&one, 8, &0u16.to_le_bytes()), "no part"),
        (patch(&two, 87, &2u64.to_le_bytes()), "a sequence gap"),
        (
            patch(&one, 24, &2u16.to_le_bytes()),
            "an unfinished part short of the block",
        ),
    ] {
        assert_eq!(
            decode(crc, block(2), SESSION, &unit[..], Vec::new()),
            Err(BlockHole::Content),
            "{case}"
        );
    }
    let mut same_record = two.clone();
    same_record[24..26].copy_from_slice(&2u16.to_le_bytes());
    same_record[87..95].copy_from_slice(&2u64.to_le_bytes());
    let unit = patch(&same_record, 87, &[0; 8]);
    let unit = patch(&unit[start..], 95, &1u16.to_le_bytes());
    let unit = patch(&unit[start..], 97, &2u16.to_le_bytes());
    assert_eq!(
        decode(crc, block(2), SESSION, &unit[..], Vec::new()),
        Err(BlockHole::Content),
        "a part after an unfinished part of its block"
    );
    let unit = patch(&one, 82, &[3]);
    let decoded = decode(crc, block(2), SESSION, &unit[..], Vec::new()).unwrap();
    assert_eq!(
        fed(&mut Assembler::default(), decoded[0]),
        Err(BlockHole::Content),
        "a cause byte past Expire"
    );
}

#[test]
fn the_delta_region_is_the_prefix_units_after_the_slots() {
    let layout = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * 4 + 5,
        slots: 3,
        slot_units: 4,
        entries: 1,
    };
    assert_eq!(blocks(&layout), 5);
    let tight = Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * 4,
        ..layout
    };
    assert_eq!(
        blocks(&tight),
        0,
        "a layout with no unit past the slots has no delta block"
    );
}

#[test]
fn a_part_that_continues_no_open_record_is_dropped_and_a_cut_record_never_completes() {
    let records = [
        Record::Insert(wide(0, 0, 700)),
        Record::Insert(wide(1, 800, 1)),
    ];
    let units = packed(0, &records);
    assert!(units.len() >= 2);
    let crc = Crc32c::detect();
    // Block 0 is skipped: block 1 opens with a continuation part, which the assembler drops with no open record.
    let mut assembler = Assembler::default();
    let decoded = decode(crc, block(1), SESSION, &units[1][..], Vec::new()).unwrap();
    assert!(decoded[0].0.index > 0);
    let completed: Vec<_> = decoded
        .into_iter()
        .filter_map(|part| fed(&mut assembler, part).unwrap())
        .collect();
    assert_eq!(
        completed,
        vec![records[1].clone()],
        "only the whole record completes"
    );
}

#[test]
fn seal_under_encodes_a_payload_of_its_room_and_panics_one_byte_past_it() {
    use crate::storage::device::BlockWrite;
    let crc = Crc32c::detect();
    let start = UNIT_LEN - room();
    for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
        let limit = room_under(write);
        let mut payload = vec![0u8; limit + 1];
        payload[limit - 1] = 0xA5;
        let mut unit = Box::new([0; UNIT_LEN]);
        seal_under(crc, write, block(9), &payload[..limit], &mut unit);
        let opened = open(crc, write, block(9), SESSION, &mut unit[..], Vec::new()).map(|_| ());
        assert_eq!(opened, Err(BlockHole::Content), "{write:?}");
        assert_eq!(unit[start..start + limit], payload[..limit], "{write:?}");
        let over = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut unit = Box::new([0; UNIT_LEN]);
            seal_under(crc, write, block(9), &payload, &mut unit);
        }));
        assert!(over.is_err(), "{write:?}: a payload one byte past the room");
    }
}

#[test]
fn the_sealed_opener_reads_a_slice_of_another_length_than_one_unit_as_unread() {
    use crate::storage::device::BlockWrite;
    let crc = Crc32c::detect();
    let mut unit = Box::new([0; UNIT_LEN]);
    seal_under(crc, BlockWrite::Sealed, block(9), &[], &mut unit);
    let read = |bytes: &mut [u8]| {
        open(
            crc,
            BlockWrite::Sealed,
            block(9),
            SESSION,
            bytes,
            Vec::new(),
        )
        .map(|_| ())
    };
    let mut longer = unit.to_vec();
    longer.push(0);
    assert_eq!(
        read(&mut longer),
        Err(BlockHole::Unread),
        "a unit and one byte"
    );
    let mut double = unit.to_vec();
    double.extend_from_slice(&unit[..]);
    assert_eq!(
        read(&mut double),
        Err(BlockHole::Unread),
        "two whole units, the first as sealed"
    );
    assert_eq!(
        read(&mut unit[..UNIT_LEN - 1]),
        Err(BlockHole::Unread),
        "a unit less one byte"
    );
    assert_eq!(
        read(&mut unit[..]),
        Err(BlockHole::Content),
        "a whole unit that holds no part"
    );
}

pub(crate) fn earlier_parts(payload: &[u8]) -> Result<usize, BlockHole> {
    let u16_at = |at: usize| u16::from_le_bytes([payload[at], payload[at + 1]]);
    let u64_at = |at: usize| u64::from_le_bytes(payload[at..at + 8].try_into().unwrap());
    let (total, mut at, mut open) = (usize::from(u16_at(8)), 10, false);
    let mut last = None::<u64>;
    for _ in 0..total {
        if at + 16 > payload.len() {
            return Err(BlockHole::Content);
        }
        let (kind, zero, len) = (payload[at], payload[at + 1], usize::from(u16_at(at + 2)));
        let (seq, index, count) = (u64_at(at + 4), u16_at(at + 12), u16_at(at + 14));
        if at + 16 + len > payload.len() {
            return Err(BlockHole::Content);
        }
        let framed = zero == 0 && (1..=3).contains(&kind) && index < count && len != 0;
        let continues = match last {
            Some(last) => index == 0 && last.checked_add(1) == Some(seq),
            None => seq == u64_at(0),
        };
        if open || !framed || !continues {
            return Err(BlockHole::Content);
        }
        (open, last) = (index + 1 < count, Some(seq));
        at += 16 + len;
    }
    let short = last.is_none() || open && at != payload.len();
    if short || payload[at..].iter().any(|&byte| byte != 0) {
        return Err(BlockHole::Content);
    }
    Ok(total)
}

#[test]
fn a_reader_of_run_forms_0_to_1_refuses_a_block_at_a_distance_above_0_on_every_kind_and_in_both_encodings()
 {
    use crate::storage::device::BlockWrite::{Atomic, Sealed};
    let crc = Crc32c::detect();
    let block = block(300);
    let earlier_damage = |below: bool, passed: bool, behind: Option<u64>, run: u64| {
        below || passed || behind.is_some_and(|apart| apart >= run)
    };
    for write in [Atomic, Sealed] {
        let mut packer = Packer::under(write);
        for (seq, slot) in (0..).zip([1, 2, 3]) {
            let (kind, body) = Record::Insert(wide(slot, 8 * slot as u64, 1))
                .body()
                .unwrap();
            push(&mut packer, seq, (kind, &body));
        }
        packer.seal();
        let payload = packer.sealed.pop_front().unwrap();
        let mut today = [0; UNIT_LEN];
        seal_under(crc, write, block, &payload, &mut today);
        for distance in 0..COMMAND_BLOCKS {
            let mut named = payload.clone();
            name(&mut named, distance);
            let mut unit = [0; UNIT_LEN];
            seal_under(crc, write, block, &named, &mut unit);
            assert_eq!(
                unit == today,
                distance == 0,
                "{write:?}, distance {distance}"
            );
            assert_eq!(command(block.lsn, &unit), block.lsn - distance, "{write:?}");
            assert!(
                verifies(crc, write, block, SESSION, &unit),
                "{write:?}, {distance}"
            );
            let mut opened = unit;
            let parts = open(crc, write, block, SESSION, &mut opened, Vec::new());
            assert_eq!(
                parts.map(|parts| parts.len()),
                Ok(3),
                "{write:?}, {distance}"
            );
            let read = &opened[UNIT_LEN - room()..][..room_under(write)];
            let earlier = earlier_parts(read);
            match distance {
                0 => assert_eq!(earlier, Ok(3), "{write:?}: a block of today's form"),
                _ => {
                    assert_eq!(earlier, Err(BlockHole::Content), "{write:?}, {distance}");
                    for (kind, run) in [("ebs", 1), ("nvme", 1), ("hdd", 256)] {
                        assert!(
                            earlier_damage(false, true, None, run),
                            "{kind}: a hole in a block that passed its identity and crc checks is damage"
                        );
                    }
                }
            }
        }
        for (lsn, stated) in [(70, 71), (70, 255), (3, 4), (0, 1)] {
            let mut past = payload.clone();
            past[9] = stated as u8;
            let at = Block { lsn, ..block };
            let mut unit = [0; UNIT_LEN];
            seal_under(crc, write, at, &past, &mut unit);
            assert!(verifies(crc, write, at, SESSION, &unit));
            let parts = open(crc, write, at, SESSION, &mut unit, Vec::new());
            assert_eq!(
                parts.map(|parts| parts.len()),
                Err(BlockHole::Content),
                "{write:?}: a distance of {stated} at LSN {lsn}"
            );
        }
    }
}

#[test]
#[should_panic(expected = "a command holds its blocks")]
fn a_distance_of_256_blocks_is_named_by_no_writer() {
    let mut payload = vec![0; room()];
    name(&mut payload, COMMAND_BLOCKS);
}

#[test]
#[should_panic(expected = "a decode admits the distance")]
fn a_distance_of_256_blocks_is_sealed_into_no_block() {
    let mut payload = vec![0; room()];
    restate(&mut payload, COMMAND_BLOCKS_READ);
}

#[test]
fn a_reader_takes_each_distance_up_to_255_at_an_lsn_that_reaches_it_and_refuses_it_above_the_lsn_in_both_encodings()
 {
    use crate::storage::device::BlockWrite::{Atomic, Sealed};
    assert_eq!(
        (COMMAND_BLOCKS, COMMAND_BLOCKS_READ),
        (256, 256),
        "a writer states 0 to 255 and a reader takes 0 to 255, each value of the distance byte"
    );
    let crc = Crc32c::detect();
    for write in [Atomic, Sealed] {
        let mut packer = Packer::under(write);
        for (seq, slot) in (0..).zip([1, 2, 3]) {
            let (kind, body) = Record::Insert(wide(slot, 8 * slot as u64, 1))
                .body()
                .unwrap();
            push(&mut packer, seq, (kind, &body));
        }
        packer.seal();
        let payload = packer.sealed.pop_front().unwrap();
        let opened = |lsn: u64, distance: u64| {
            let mut stated = payload.clone();
            restate(&mut stated, distance);
            let at = Block { lsn, ..block(0) };
            let mut unit = [0; UNIT_LEN];
            seal_under(crc, write, at, &stated, &mut unit);
            assert!(
                verifies(crc, write, at, SESSION, &unit),
                "{write:?}: the block of LSN {lsn} at distance {distance} passes its identity and crc checks"
            );
            let named = command(lsn, &unit);
            let parts = open(crc, write, at, SESSION, &mut unit, Vec::new());
            (parts.map(|parts| parts.len()), named)
        };
        for distance in 0..COMMAND_BLOCKS_READ {
            for lsn in [distance, distance + 1, 4 * COMMAND_BLOCKS_READ + 7] {
                assert_eq!(
                    opened(lsn, distance),
                    (Ok(3), lsn - distance),
                    "{write:?}: distance {distance} at LSN {lsn}"
                );
            }
            for lsn in [0, distance / 2, distance.saturating_sub(1)] {
                if lsn < distance {
                    assert_eq!(
                        opened(lsn, distance).0,
                        Err(BlockHole::Content),
                        "{write:?}: distance {distance} names a block below LSN 0 at LSN {lsn}"
                    );
                }
            }
        }
    }
}

/// A pad of `block` under `write` at `distance` from its command's first LSN, with `edit` applied to its payload
/// ahead of the seal.
pub(crate) fn pad_unit(
    write: crate::storage::device::BlockWrite,
    block: Block,
    distance: u64,
    edit: impl FnOnce(&mut [u8]),
) -> Box<[u8; UNIT_LEN]> {
    let mut payload = vec![0; room_under(write)];
    payload[..8].copy_from_slice(&PAD_MARK);
    restate(&mut payload, distance);
    edit(&mut payload);
    let mut unit = Box::new([0xa5; UNIT_LEN]);
    seal_under(Crc32c::detect(), write, block, &payload, &mut unit);
    unit
}

#[test]
fn a_block_of_no_part_decodes_as_a_pad_under_its_mark_alone_at_each_distance_and_in_both_encodings()
{
    use crate::storage::device::BlockWrite::{Atomic, Sealed};
    let crc = Crc32c::detect();
    let block = block(70);
    assert_eq!(PAD_MARK, *b"IMGCKPAD");
    for write in [Atomic, Sealed] {
        let read = |unit: &[u8; UNIT_LEN]| {
            let mut opened = *unit;
            open(crc, write, block, SESSION, &mut opened, Vec::new()).map(|parts| parts.len())
        };
        for distance in [0, 1, 15, 63, 70] {
            let pad = pad_unit(write, block, distance, |_| {});
            assert!(verifies(crc, write, block, SESSION, &pad[..]), "{write:?}");
            assert_eq!(command(block.lsn, &pad[..]), block.lsn - distance);
            assert_eq!(read(&pad), Ok(0), "{write:?}, distance {distance}");
        }
        let content = Err(BlockHole::Content);
        let unmarked = pad_unit(write, block, 0, |payload| payload[..8].fill(0));
        assert!(verifies(crc, write, block, SESSION, &unmarked[..]));
        assert_eq!(read(&unmarked), content, "{write:?}: an empty block");
        for at in 0..8 {
            let near = pad_unit(write, block, 0, |payload| payload[at] ^= 1);
            assert_eq!(read(&near), content, "{write:?}: mark byte {at}");
        }
        let last = room_under(write) - 1;
        for at in [10, 11, 26, last] {
            let filled = pad_unit(write, block, 0, |payload| payload[at] = 1);
            assert_eq!(read(&filled), content, "{write:?}: payload byte {at}");
        }
        let counted = pad_unit(write, block, 0, |payload| payload[8] = 1);
        assert_eq!(read(&counted), content, "{write:?}: a count of one");
        let past = pad_unit(write, block, 71, |_| {});
        assert_eq!(read(&past), content, "{write:?}: a distance above the LSN");
    }
}

pub(crate) const TAIL_UNIT: u64 = 900;

pub(crate) fn placed(slot: usize, start: u64) -> CaptureEntry {
    let mut entry = wide(slot, start, 1);
    entry.tail = 4096 + 88;
    entry
}

pub(crate) fn placed_body(entry: &CaptureEntry, place: u64) -> Vec<u8> {
    let mut body = entry.key.to_vec();
    let words = [
        entry.allocation,
        entry.session,
        entry.version,
        entry.deadline_ns,
    ];
    body.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    body.extend(entry.lifetime_ms.to_le_bytes());
    body.extend(entry.tail.to_le_bytes());
    body.extend((entry.extents.len() as u16).to_le_bytes());
    body.extend(entry.extents.iter().flat_map(|word| word.to_le_bytes()));
    body.extend(place.to_le_bytes());
    body
}

const PLACED_BODY: &str = "0300000000000000000000000000000000000000000000000000000000000000\
    0200000003000000040000000300000001000000000000000000000000000000\
    00000000581001001800000000010000\
    8403000000000000";

fn written(
    short: Option<u64>,
    removed: Option<(&Identity, Cause)>,
    entry: &CaptureEntry,
    place: Option<u64>,
) -> Option<(u8, String)> {
    let change = Change {
        removed,
        inserted: Some(entry),
        place,
    };
    let (kind, len) = change.frame(short, &mut Vec::new())?.parts();
    let mut body = Vec::new();
    change.write(short, &mut body);
    assert_eq!(body.len(), len, "the frame's length is the body's");
    Some((
        kind,
        body.iter().map(|byte| format!("{byte:02x}")).collect(),
    ))
}

#[test]
fn a_change_with_a_place_writes_the_body_laid_out_by_hand_and_needs_its_place() {
    let entry = placed(3, 24);
    let insert = written(None, None, &entry, Some(TAIL_UNIT));
    assert_eq!(insert, Some((4, PLACED_BODY.to_owned())));
    let old = identity_of(&wide(0, 0, 1));
    let gone = Some((&old, Cause::Evict));
    let replace = written(None, gone, &entry, Some(TAIL_UNIT));
    let (kind, removal) = Record::Remove {
        identity: old,
        cause: Cause::Evict,
    }
    .body()
    .unwrap();
    assert_eq!((kind, removal.len()), (2, 57), "premise: a REMOVE's body");
    let removal: String = removal.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(replace, Some((5, removal + PLACED_BODY)));
    let own = wide(5, 40, 1);
    let earlier = CaptureEntry {
        session: SESSION - 2,
        ..own.clone()
    };
    for (old, name) in [
        (own, "020000000500000040"),
        (earlier, "0200000005000000c00200000003000000"),
    ] {
        let gone = identity_of(&old);
        let gone = Some((&gone, Cause::Evict));
        let short = written(Some(SESSION), gone, &entry, Some(TAIL_UNIT));
        assert_eq!(short, Some((8, name.to_owned() + PLACED_BODY)));
    }
    for place in [None, Some(0), Some(24), Some(1 << 37)] {
        assert_eq!(written(None, None, &entry, place), None, "{place:?}");
    }
    assert_eq!(written(None, None, &wide(3, 24, 1), Some(TAIL_UNIT)), None);
}

#[test]
fn an_insert_and_a_replace_with_a_place_decode_from_bodies_laid_out_by_hand() {
    let entry = placed(3, 24);
    let body = placed_body(&entry, TAIL_UNIT);
    let hex: String = body.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!((hex.as_str(), body.len()), (PLACED_BODY, 88));
    assert_eq!(
        Record::decode(4, &body),
        Some(Record::Insert(entry.clone()))
    );
    assert_eq!(place_of(4, &body), Some(TAIL_UNIT));
    let old = wide(5, 40, 1);
    let (_, mut replace) = remove(&old, Cause::Invalidate).body().unwrap();
    replace.extend_from_slice(&body);
    assert_eq!(replace.len(), 145);
    assert_eq!(place_of(5, &replace), Some(TAIL_UNIT));
    assert_eq!(
        (place_of(1, &body[..80]), place_of(3, &replace[..137])),
        (None, None)
    );
    assert_eq!(
        Record::decode(5, &replace),
        Some(Record::Replace {
            old: identity_of(&old),
            cause: Cause::Invalidate,
            new: entry,
        })
    );
}

#[test]
fn a_body_with_a_place_that_names_no_row_of_a_tail_page_decodes_as_no_record() {
    let entry = placed(3, 24);
    assert!(Record::decode(4, &placed_body(&entry, TAIL_UNIT)).is_some());
    let refused = |change: fn(&mut CaptureEntry), place: u64| {
        let mut entry = placed(3, 24);
        change(&mut entry);
        Record::decode(4, &placed_body(&entry, place))
    };
    assert_eq!(refused(|entry| entry.tail = 4096, TAIL_UNIT), None);
    assert_eq!(refused(|entry| entry.tail = 88, TAIL_UNIT), None);
    assert_eq!(refused(|entry| entry.tail = 4096 + 129, TAIL_UNIT), None);
    assert_eq!(refused(|_| {}, 0), None);
    assert_eq!(refused(|_| {}, 1 << 37), None);
    assert_eq!(refused(|_| {}, 24), None);
    let second = |entry: &mut CaptureEntry| {
        entry
            .extents
            .push(ExtentLocator::new(32, 1).unwrap().bits())
    };
    assert_eq!(refused(second, TAIL_UNIT), None);
    assert_eq!(refused(|entry| entry.extents.clear(), TAIL_UNIT), None);
    let body = placed_body(&entry, TAIL_UNIT);
    assert_eq!(Record::decode(4, &body[..80]), None);
    assert_eq!(Record::decode(4, &[&body[..], &[0; 8]].concat()), None);
    assert_eq!(Record::decode(1, &body), None);
    assert_eq!(Record::decode(1, &body[..80]), None);
    assert_eq!(Record::decode(3, &body), None);
    assert_eq!(Record::decode(9, &body), None);
}

#[test]
fn a_block_that_holds_a_record_with_a_place_gives_its_other_records_too() {
    let (entry, other) = (placed(3, 24), wide(5, 40, 1));
    let mut packer = Packer::default();
    push(&mut packer, 0, (4, &placed_body(&entry, TAIL_UNIT)));
    let (kind, body) = remove(&other, Cause::Invalidate).body().unwrap();
    push(&mut packer, 1, (kind, &body));
    packer.seal();
    let payload = packer.sealed.pop_front().unwrap();
    let units = vec![seal(Crc32c::detect(), block(0), &payload)];
    assert_eq!(
        unpacked(0, &units),
        vec![
            (0, Record::Insert(entry)),
            (1, remove(&other, Cause::Invalidate))
        ]
    );
}

pub(crate) fn move_body(entry: &CaptureEntry, from: u64, to: u64) -> Vec<u8> {
    let mut body = entry.key.to_vec();
    let words = [entry.allocation, entry.session, entry.version, from, to];
    body.extend(words.iter().flat_map(|word| word.to_le_bytes()));
    body
}

const MOVE_BODY: &str = "0300000000000000000000000000000000000000000000000000000000000000\
     020000000300000004000000030000000100000000000000\
     8403000000000000ffffffff1f000000";

#[test]
fn a_move_decodes_from_a_body_laid_out_by_hand_and_from_no_other_length_or_unit() {
    let entry = placed(3, 24);
    let last = (1 << 37) - 1;
    let body = move_body(&entry, TAIL_UNIT, last);
    let hex: String = body.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!((hex.as_str(), body.len()), (MOVE_BODY, 72));
    let expected = super::delta::Move {
        identity: identity_of(&entry),
        from: TAIL_UNIT,
        to: last,
    };
    assert_eq!(Record::decode(6, &body), Some(Record::Move(expected)));
    assert_eq!(place_of(6, &body), None, "a MOVE brings no entry");
    let refused = [(0, 1), (1, 0), (1 << 37, 1), (1, 1 << 37)];
    for (from, to) in refused {
        let body = move_body(&entry, from, to);
        assert_eq!(Record::decode(6, &body), None, "{from} to {to}");
    }
    assert_eq!(Record::decode(6, &body[..71]), None);
    assert_eq!(Record::decode(6, &[&body[..], &[0]].concat()), None);
}

pub(crate) type Joins<'a> = (&'a CaptureEntry, Option<u64>);

pub(crate) fn short_body(
    old: &CaptureEntry,
    cause: Cause,
    own: u64,
    new: Option<Joins<'_>>,
) -> (u8, Vec<u8>) {
    let (earlier, placed) = (
        old.session != own,
        new.is_some_and(|(_, place)| place.is_some()),
    );
    let mut body = old.allocation.to_le_bytes().to_vec();
    body.push(cause as u8 | u8::from(earlier) << 7 | u8::from(placed) << 6);
    if earlier {
        body.extend(old.session.to_le_bytes());
    }
    let Some((new, place)) = new else {
        return (7, body);
    };
    body.extend(match place {
        Some(unit) => placed_body(new, unit),
        None => Record::Insert(new.clone()).body().unwrap().1,
    });
    (8, body)
}

#[test]
fn a_short_removal_decodes_from_bodies_laid_out_by_hand_and_from_no_other_length_cause_or_bit() {
    let short = |session, cause, new| {
        let allocation = 5 << 32 | 9;
        let old = Short {
            allocation,
            session,
        };
        Some(Record::Short { old, cause, new })
    };
    let own = [9, 0, 0, 0, 5, 0, 0, 0, 1];
    let earlier = [9, 0, 0, 0, 5, 0, 0, 0, 0x82, 7, 0, 0, 0, 3, 0, 0, 0];
    let session = Some(3 << 32 | 7);
    assert_eq!(
        Record::decode(7, &own),
        short(None, Cause::Invalidate, None)
    );
    assert_eq!(
        Record::decode(7, &earlier),
        short(session, Cause::Expire, None)
    );
    let (joined, alone) = (placed(3, 24), wide(3, 24, 1));
    let (_, plain) = Record::Insert(alone.clone()).body().unwrap();
    let place = placed_body(&joined, TAIL_UNIT);
    let marked = |body: &[u8], bit: u8| {
        let mut body = body.to_vec();
        body[8] |= bit;
        body
    };
    let brings = |session, cause, new: &CaptureEntry| short(session, cause, Some(new.clone()));
    let with = |head: &[u8], new: &[u8]| [head, new].concat();
    for (body, expected, unit) in [
        (
            with(&own, &plain),
            brings(None, Cause::Invalidate, &alone),
            None,
        ),
        (
            with(&earlier, &plain),
            brings(session, Cause::Expire, &alone),
            None,
        ),
        (
            with(&marked(&own, 0x40), &place),
            brings(None, Cause::Invalidate, &joined),
            Some(TAIL_UNIT),
        ),
        (
            with(&marked(&earlier, 0x40), &place),
            brings(session, Cause::Expire, &joined),
            Some(TAIL_UNIT),
        ),
    ] {
        assert_eq!(Record::decode(8, &body), expected);
        assert_eq!(place_of(8, &body), unit);
        assert_eq!(
            Record::decode(7, &body),
            None,
            "a removal that brings an entry"
        );
        assert_eq!(Record::decode(8, &marked(&body, 0x20)), None);
        assert_eq!(Record::decode(8, &body[..body.len() - 1]), None);
        assert_eq!(Record::decode(8, &[&body[..], &[0]].concat()), None);
        let mut other = body.clone();
        other[8] ^= 0x40;
        assert_eq!(Record::decode(8, &other), None, "a place and its bit apart");
    }
    for bits in [0, 0x40, 0x80, 0xC0] {
        for cause in 0..0x40 {
            let head = with(&own[..8], &[bits | cause]);
            let session = if bits & 0x80 == 0 { &[][..] } else { &[7; 8] };
            let new = if bits & 0x40 == 0 { &plain } else { &place };
            let body = [&head, session].concat();
            let known = cause <= 2;
            let removes = Record::decode(7, &body).is_some();
            assert_eq!(removes, known && bits & 0x40 == 0, "{bits:#x} {cause}");
            let brings = Record::decode(8, &with(&body, new)).is_some();
            assert_eq!(brings, known, "{bits:#x} {cause}");
        }
    }
    for (body, why) in [
        (marked(&own, 0x40), "a place with no entry"),
        (marked(&own, 0x02), "cause 3"),
        (marked(&own, 0x04), "cause 5"),
        (marked(&own, 0x80), "a session that is missing"),
        (own[..8].to_vec(), "no cause"),
        (earlier[..16].to_vec(), "a session cut short"),
        ([&own[..], &[0]].concat(), "a byte behind the cause"),
        ([&earlier[..], &[0]].concat(), "a byte behind the session"),
        (Vec::new(), "nothing"),
    ] {
        assert_eq!(Record::decode(7, &body), None, "{why}");
        assert_eq!(Record::decode(8, &body), None, "{why}");
    }
}
