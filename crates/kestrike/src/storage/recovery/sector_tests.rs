//! Constructed images model a landing that holds whole sectors of two writes of a sealed metadata block.

use super::super::device::identify_fixture::{Fields, NVME_CD01, facts};
use super::super::device::{BlockWrite, PersistenceProfile};
use super::super::record::{Crc32c, HeaderMismatch};
use super::block::{Layout, Undecodable};
use super::capture::CaptureEntry;
use super::checkpoint::{Counted, UNIT_LEN, UnitDamage, encode_counted};
use super::checkpoint_tests::{Fed, checkpoint};
use super::delta::{BlockHole, Head, Packer, Record, decode, open, room, room_under};
use super::delta_replay::{Hole, patch};
use super::delta_tests::{SESSION, block, packed, packed_sectored, wide};
use super::layout::Slot;
use super::persisted::Area;
use super::root::{Probe, Root, encode, encode_in, probe};
use super::sector::{SECTOR, TAG, WriteId, gather, spread, stamp, stamped};
use super::{FormatId, GuardedLoad};
use crate::failover::records::UNIT_ENTRIES;

const LAYOUT: Layout = Layout {
    unit: 4096,
    metadata_units: 16,
};
const FORMAT: FormatId = FormatId([7; 16]);
const HEADER: usize = UNIT_LEN - room();
const SEALED: BlockWrite = BlockWrite::Sealed;

fn area(write: BlockWrite) -> Area {
    let awupf = match write {
        BlockWrite::Sealed => 0,
        BlockWrite::Atomic => 7,
    };
    let profile = PersistenceProfile::derive(&facts(Fields { awupf, ..NVME_CD01 }))
        .expect("the fixture derives a profile");
    Area::new(profile, LAYOUT.metadata_units, write).expect("the area admits the prefix")
}

fn reset(generation: u64) -> Root {
    Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    )
}

fn root_block(write: BlockWrite, root: &Root) -> Vec<u8> {
    let mut bytes = vec![0; UNIT_LEN];
    encode_in(
        Crc32c::detect(),
        &area(write),
        FORMAT,
        root,
        Slot::A,
        &mut bytes,
    );
    bytes
}

fn read_root(write: BlockWrite, bytes: &[u8]) -> Result<(FormatId, Root), Undecodable> {
    match probe(Crc32c::detect(), &area(write), bytes, Slot::A, true) {
        Probe::Decoded(decoded) => decoded,
        Probe::Read(wide) => panic!("a wider read was asked for: {wide:?}"),
    }
}

type Parts = Vec<(Head, Vec<u8>)>;

fn read_block(write: BlockWrite, lsn: u64, bytes: &[u8]) -> Result<Parts, BlockHole> {
    let mut bytes = bytes.to_vec();
    let crc = Crc32c::detect();
    let parts = open(crc, write, block(lsn), SESSION, &mut bytes, Vec::new())?;
    Ok(parts
        .into_iter()
        .map(|(head, body)| (head, body.to_vec()))
        .collect())
}

fn slot(capture: u32, entries: &[CaptureEntry], write: BlockWrite) -> Vec<Box<[u8; UNIT_LEN]>> {
    let members = (entries, Counted::of(entries));
    let crc = (Crc32c::detect(), write);
    encode_counted(crc, checkpoint(capture), members, u32::MAX, &mut Vec::new()).unwrap()
}

fn single(count: usize, version: u64) -> Vec<CaptureEntry> {
    (0..count)
        .map(|at| CaptureEntry {
            version,
            ..wide(at, 8 * at as u64, 1)
        })
        .collect()
}

fn forced(eval: impl Fn(u32) -> u32, target: u32) -> u32 {
    let base = eval(0);
    let mut rows: Vec<(u32, u32)> = (0..32)
        .map(|bit| (eval(1 << bit) ^ base, 1 << bit))
        .collect();
    let (mut want, mut input) = (target ^ base, 0);
    for bit in 0..32 {
        let mask = 1u32 << bit;
        let pivot = (rows.iter().position(|(image, _)| image & mask != 0))
            .expect("the crc is a bijection of four message bytes");
        let (image, source) = rows.swap_remove(pivot);
        for row in &mut rows {
            if row.0 & mask != 0 {
                *row = (row.0 ^ image, row.1 ^ source);
            }
        }
        if want & mask != 0 {
            (want, input) = (want ^ image, input ^ source);
        }
    }
    assert_eq!(eval(input), target);
    input
}

fn stored(block: &[u8]) -> u32 {
    u32::from_le_bytes(block[64..68].try_into().unwrap())
}

fn computed(block: &[u8]) -> u32 {
    let mut block = block.to_vec();
    block[64..68].fill(0);
    Crc32c::detect().checksum(&block)
}

fn chunk(unit: &[u8]) -> (u32, u32) {
    let stored = u32::from_le_bytes(unit[HEADER - 8..HEADER - 4].try_into().unwrap());
    (stored, Crc32c::detect().checksum(&unit[HEADER..]))
}

fn mixed(new: &[u8], old: &[u8], sector: usize) -> Vec<u8> {
    let mut bytes = new.to_vec();
    let range = sector * SECTOR..(sector + 1) * SECTOR;
    bytes[range.clone()].copy_from_slice(&old[range]);
    bytes
}

fn root_collision() -> Result<(), String> {
    const OLD: u64 = u64::MAX - 1;
    let older = |high: u32| Root {
        history: u64::from(high) << 32 | 1,
        incarnation: 1,
        ..reset(OLD)
    };
    let later = Root {
        sequence: 7,
        ..reset(OLD)
    };
    let new = root_block(SEALED, &later);
    let landing = |high: u32| mixed(&root_block(SEALED, &older(high)), &new, 7);
    let target = computed(&landing(0));
    let high = forced(|high| stored(&root_block(SEALED, &older(high))), target);
    let (old, torn) = (root_block(SEALED, &older(high)), landing(high));
    assert_eq!(read_root(SEALED, &old), Ok((FORMAT, older(high))));
    assert_eq!(read_root(SEALED, &new), Ok((FORMAT, later)));
    assert_eq!(tags(&old)[6], (OLD, 0));
    assert_eq!(
        tags(&torn)[6],
        (OLD, 7),
        "the identities differ in the sequence"
    );
    assert!(torn != old && torn != new);
    assert_eq!(stored(&torn), computed(&torn), "the mix keeps the crc");
    match read_root(SEALED, &torn) {
        Err(Undecodable::Invalid) => Ok(()),
        other => Err(format!(
            "a whole-sector mix of two roots was read: {other:?}"
        )),
    }
}

fn inserts(first: u64, fifth: u64) -> Vec<Record> {
    (0..5)
        .map(|at| {
            let version = [first, 2, 2, 2, fifth][at];
            Record::Insert(CaptureEntry {
                version,
                ..wide(at, 8 * at as u64, 1)
            })
        })
        .collect()
}

fn delta_images() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let older = |high: u32| packed_sectored(1, &inserts(2, u64::from(high) << 32 | 2))[0].to_vec();
    let new = packed_sectored(9, &inserts(5, 2))[0].to_vec();
    let differ = (older(0).iter().zip(&older(1))).rposition(|(a, b)| a != b);
    assert!(differ.is_some_and(|at| (SECTOR + TAG..2 * SECTOR).contains(&at)));
    let landing = |high: u32| mixed(&new, &older(high), 1);
    let high = forced(|high| chunk(&landing(high)).1, chunk(&new).0);
    (older(high), new.clone(), landing(high))
}

fn delta_collision() -> Result<(), String> {
    let (old, new, torn) = delta_images();
    let (was, now) = (read_block(SEALED, 1, &old), read_block(SEALED, 9, &new));
    assert!(was.is_ok() && now.is_ok() && was != now);
    assert!(torn != old && torn != new);
    assert_eq!(chunk(&torn).0, chunk(&torn).1, "the mix keeps the crc");
    match read_block(SEALED, 9, &torn) {
        Err(BlockHole::Chunk) => Ok(()),
        other => Err(format!(
            "a whole-sector mix of two delta blocks was read: {}",
            other.is_ok_and(|parts| Ok(parts) != now)
        )),
    }
}

fn unit_collision() -> Result<(), String> {
    let older = |high: u32| {
        let mut entries = single(13, 2);
        entries[6].version = u64::from(high) << 32 | 2;
        slot(5, &entries, SEALED)
    };
    let entries = single(13, 3);
    let new = slot(6, &entries, SEALED);
    let differ = (older(0)[1].iter().zip(&older(1)[1][..])).rposition(|(a, b)| a != b);
    assert!(differ.is_some_and(|at| (SECTOR + TAG..2 * SECTOR).contains(&at)));
    let landing = |high: u32| mixed(&new[1][..], &older(high)[1][..], 1);
    let high = forced(|high| chunk(&landing(high)).1, chunk(&new[1][..]).0);
    let torn = landing(high);
    assert!(torn != new[1][..] && torn != older(high)[1][..]);
    assert_eq!(chunk(&torn).0, chunk(&torn).1, "the mix keeps the crc");
    assert_eq!(
        unit_load(&new[0][..], &new[1][..]),
        (None, GuardedLoad::Warm(entries))
    );
    match unit_load(&new[0][..], &torn) {
        (Some(UnitDamage::Chunk { unit: 1 }), GuardedLoad::Warm(kept)) if kept.is_empty() => Ok(()),
        other => Err(format!(
            "a whole-sector mix of two checkpoint units was read: {other:?}"
        )),
    }
}

#[test]
fn a_whole_sector_mix_of_two_roots_that_keeps_the_crc_reads_root_invalid() {
    root_collision().unwrap();
}

#[test]
fn a_whole_sector_mix_of_two_delta_blocks_that_keeps_the_crc_reads_block_chunk() {
    delta_collision().unwrap();
}

#[test]
fn a_whole_sector_mix_of_two_checkpoint_units_that_keeps_the_crc_reads_unit_chunk() {
    unit_collision().unwrap();
}

#[test]
fn a_reader_that_skips_the_sector_identity_reads_each_mix_that_keeps_the_crc() {
    let _planted = super::sealed_tests::skips_identity();
    for (collision, message) in [
        (root_collision as fn() -> Result<(), String>, "two roots"),
        (delta_collision, "two delta blocks"),
        (unit_collision, "two checkpoint units"),
    ] {
        let failed = collision().unwrap_err();
        let expected = format!("a whole-sector mix of {message} was read");
        assert!(failed.starts_with(&expected), "{failed}");
        let read = ["Ok((FormatId(", ": true", "(None, Warm([CaptureEntry"];
        assert!(read.iter().any(|read| failed.contains(read)), "{failed}");
    }
}

fn tags(block: &[u8]) -> Vec<(u64, u64)> {
    let word = |at: usize| u64::from_le_bytes(block[at..at + 8].try_into().unwrap());
    (1..UNIT_LEN / SECTOR)
        .map(|sector| (word(sector * SECTOR), word(sector * SECTOR + 8)))
        .collect()
}

#[test]
fn every_sector_of_a_sealed_root_unit_and_block_carries_the_identity_its_header_holds() {
    let word = |block: &[u8], at: usize| u64::from_le_bytes(block[at..at + 8].try_into().unwrap());
    let sequenced = Root {
        sequence: 5,
        ..reset(9)
    };
    let root = root_block(SEALED, &sequenced);
    assert_eq!(tags(&root), [(9, 5); 7]);
    assert_eq!((word(&root, 40), word(&root, 48)), (9, 5));
    let units = slot(6, &single(13, 3), SEALED);
    for (at, unit) in units.iter().enumerate() {
        let identity = (SESSION, 6 << 32 | at as u64);
        assert_eq!(tags(&unit[..]), [identity; 7]);
        assert_eq!((word(&unit[..], 56), word(&unit[..], 48)), identity);
    }
    let delta = packed_sectored(9, &inserts(5, 2));
    assert_eq!(tags(&delta[0][..]), [(SESSION, 9); 7]);
    assert_eq!(
        (word(&delta[0][..], 56), word(&delta[0][..], 48)),
        (SESSION, 9)
    );
}

#[test]
fn a_sealed_delta_block_holds_112_fewer_payload_bytes_and_a_widest_record_still_spans_five_blocks()
{
    assert_eq!((room(), room_under(BlockWrite::Atomic)), (3980, 3980));
    assert_eq!(room_under(SEALED), 3868);
    let widest = wide(1, 0, crate::storage::geometry::EXTENT_LIMIT as usize);
    let replace = Record::Replace {
        old: super::delta::identity_of(&wide(0, 0, 1)),
        cause: super::delta::Cause::Evict,
        new: widest,
    };
    let (_, body) = replace.body().expect("the widest record has a body");
    for write in [BlockWrite::Atomic, SEALED] {
        assert_eq!(Packer::plan(write, 0, body.len()), Some((4, 5)));
    }
    let records = [replace];
    let blocks = packed_sectored(3, &records);
    assert_eq!(blocks.len(), 5);
    let mut assembler = super::delta::Assembler::default();
    let mut read = Vec::new();
    for (lsn, unit) in (3..).zip(&blocks) {
        for (head, body) in read_block(SEALED, lsn, &unit[..]).unwrap() {
            let fed = super::delta_tests::fed(&mut assembler, (head, &body[..]));
            read.extend(fed.unwrap());
        }
    }
    assert_eq!(read, records);
}

#[test]
fn a_sealed_checkpoint_unit_holds_the_rows_of_an_atomic_one() {
    let entries = single(2 * UNIT_ENTRIES as usize + 5, 3);
    for write in [BlockWrite::Atomic, SEALED] {
        let units = slot(6, &entries, write);
        assert_eq!(units.len(), 4, "unit 0, two full units and a short one");
        let filled = |unit: &[u8]| u32::from_le_bytes(unit[HEADER..HEADER + 4].try_into().unwrap());
        assert_eq!(
            [1, 2, 3].map(|at| u64::from(filled(&units[at][..]))),
            [UNIT_ENTRIES, UNIT_ENTRIES, 5]
        );
    }
    let units = slot(6, &entries, SEALED);
    let mut fed = Fed::of_sectored(units.len(), 6);
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    let slot = fed.finish();
    assert_eq!(slot.damage, None);
    assert_eq!(slot.load(), GuardedLoad::Warm(entries));
}

#[test]
fn spread_and_gather_move_the_payload_around_the_sector_identities() {
    let mut unit = Box::new([0u8; UNIT_LEN]);
    let payload = HEADER..HEADER + room_under(SEALED);
    for (at, byte) in unit[payload.clone()].iter_mut().enumerate() {
        *byte = 1 + (at % 251) as u8;
    }
    let whole = unit.clone();
    spread(&mut unit);
    let id = WriteId {
        session: u64::MAX,
        sequence: u64::MAX,
    };
    stamp(&mut unit[..], id);
    assert!(stamped(&unit[..], id));
    assert_eq!(tags(&unit[..]), [(u64::MAX, u64::MAX); 7]);
    assert_eq!(unit[..SECTOR], whole[..SECTOR]);
    assert_eq!(
        unit[SECTOR + TAG..2 * SECTOR],
        whole[SECTOR..2 * SECTOR - TAG]
    );
    for sector in 1..UNIT_LEN / SECTOR {
        for byte in [0, 7, 8, 15] {
            unit[sector * SECTOR + byte] ^= 1;
            assert!(!stamped(&unit[..], id), "sector {sector} byte {byte}");
            unit[sector * SECTOR + byte] ^= 1;
        }
    }
    assert!(stamped(&unit[..], id));
    gather(&mut unit);
    assert_eq!(unit, whole);
}

#[test]
fn each_encoding_refuses_the_other_and_a_sealed_area_reads_an_atomic_root_by_its_checksum() {
    let crc = Crc32c::detect();
    let mut atomic = vec![0; UNIT_LEN];
    encode(crc, LAYOUT, FORMAT, &reset(9), Slot::A, &mut atomic);
    assert_eq!(atomic, root_block(BlockWrite::Atomic, &reset(9)));
    assert_eq!(read_root(SEALED, &atomic), Ok((FORMAT, reset(9))));
    let sectored = root_block(SEALED, &reset(9));
    assert_eq!(
        read_root(BlockWrite::Atomic, &sectored),
        Err(Undecodable::Foreign { version: 0x8005 })
    );
    assert_eq!(
        super::root::decode(crc, LAYOUT, &sectored, Slot::A),
        Err(Undecodable::Foreign { version: 0x8005 })
    );

    let records = inserts(5, 2);
    let (plain, tagged) = (packed(9, &records), packed_sectored(9, &records));
    let key = Err(BlockHole::Header(HeaderMismatch::Key));
    assert_eq!(read_block(SEALED, 9, &plain[0][..]), key);
    assert_eq!(read_block(BlockWrite::Atomic, 9, &tagged[0][..]), key);
    let direct = decode(crc, block(9), SESSION, &tagged[0][..], Vec::new());
    assert_eq!(direct, Err(BlockHole::Header(HeaderMismatch::Key)));
    assert!(read_block(BlockWrite::Atomic, 9, &plain[0][..]).is_ok());

    let entries = single(13, 3);
    let (plain, tagged) = (
        slot(5, &entries, BlockWrite::Atomic),
        slot(5, &entries, SEALED),
    );
    let (mut own, mut own_sealed) = (Fed::new(2, 4), Fed::of_sectored(2, 5));
    for at in 0..2 {
        own.land(at, &plain[at][..]);
        own_sealed.land(at, &tagged[at][..]);
    }
    for slot in [own.finish(), own_sealed.finish()] {
        assert_eq!(slot.damage, None, "each image loads under its own reader");
        assert_eq!(slot.load(), GuardedLoad::Warm(entries.clone()));
    }
    let mut fed = Fed::of_sectored(2, 5);
    let mut other = Fed::new(2, 4);
    for at in 0..2 {
        fed.land(at, &plain[at][..]);
        other.land(at, &tagged[at][..]);
    }
    for slot in [fed.finish(), other.finish()] {
        let damage = slot.damage.clone().expect("each unit fails its header");
        assert_eq!(damage.failed, [0, 1]);
        assert!(matches!(
            damage.first,
            UnitDamage::Header {
                unit: 0,
                mismatch: HeaderMismatch::Key
            }
        ));
    }
}

fn replayed(write: BlockWrite, block: &[u8]) -> (Vec<CaptureEntry>, Vec<Hole>, Vec<Hole>) {
    let (live, report) = replay_report(write, block);
    (live, report.tails, report.damage)
}

fn replay_report(
    write: BlockWrite,
    block: &[u8],
) -> (Vec<CaptureEntry>, super::delta_replay::SuffixReport) {
    replay_through(write, 10, |_| block.to_vec())
}

fn replay_through(
    write: BlockWrite,
    end: u64,
    block: impl Fn(u64) -> Vec<u8>,
) -> (Vec<CaptureEntry>, super::delta_replay::SuffixReport) {
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout as Prefix, Suffix};
    let prefix = Prefix {
        units: FIRST_SLOT_UNIT + (1 << 20),
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let suffix = Suffix {
        session: SESSION,
        start: 9,
        certified: 9,
        end,
    };
    let (live, report, _, _) = patch(
        write,
        (Crc32c::detect(), super::delta_tests::shard(), SESSION),
        (&prefix, &super::delta_replay_tests::limits()),
        0,
        &[suffix],
        |lsn, unit| {
            unit.copy_from_slice(&block(lsn));
            true
        },
    )
    .unwrap();
    (live, report)
}

fn crossed(write: BlockWrite, block: &[u8]) -> Vec<u64> {
    replay_report(write, block).1.other
}

#[test]
fn a_replay_names_the_lsn_of_a_block_of_the_other_encoding_only_when_its_header_crc_stamps_and_lsn_hold()
 {
    let records = inserts(5, 2);
    let plain = packed(9, &records)[0].to_vec();
    let tagged = packed_sectored(9, &records)[0].to_vec();
    assert_eq!(crossed(SEALED, &plain), [9]);
    assert_eq!(crossed(BlockWrite::Atomic, &tagged), [9]);
    for (write, other) in [(SEALED, &plain), (BlockWrite::Atomic, &tagged)] {
        let report = replay_report(write, other).1;
        assert!(report.unread.is_empty() && report.damage.is_empty());
        assert!(
            !report.installable(),
            "a report that names a block of the other encoding does not install"
        );
    }
    let above = [
        (SEALED, packed(10, &records)[0].to_vec()),
        (
            BlockWrite::Atomic,
            packed_sectored(10, &records)[0].to_vec(),
        ),
    ];
    for (write, other) in above {
        let hole_then_other = |lsn| match lsn {
            9 => vec![0xa5; UNIT_LEN],
            _ => other.clone(),
        };
        let report = replay_through(write, 11, hole_then_other).1;
        assert_eq!(report.other, [10], "one LSN above the certified end");
        assert!(!report.installable());
    }
    let none = Vec::<u64>::new();
    let (_, _, torn) = delta_images();
    assert_eq!(chunk(&torn).0, chunk(&torn).1, "the mix keeps the crc");
    assert_eq!(crossed(BlockWrite::Atomic, &torn), none, "stamps");
    let flipped = |block: &[u8]| {
        let mut block = block.to_vec();
        block[HEADER + 100] ^= 1;
        block
    };
    assert_eq!(crossed(SEALED, &flipped(&plain)), none, "atomic chunk");
    let flipped_tagged = flipped(&tagged);
    assert_eq!(
        crossed(BlockWrite::Atomic, &flipped_tagged),
        none,
        "sealed chunk"
    );
    let header_flipped = |block: &[u8]| {
        let mut block = block.to_vec();
        block[12] ^= 1;
        block
    };
    assert_eq!(
        crossed(SEALED, &header_flipped(&plain)),
        none,
        "atomic header crc"
    );
    assert_eq!(
        crossed(BlockWrite::Atomic, &header_flipped(&tagged)),
        none,
        "sealed header crc"
    );
    let earlier = packed(8, &records)[0].to_vec();
    assert_eq!(crossed(SEALED, &earlier), none, "atomic lsn");
    let earlier_tagged = packed_sectored(8, &records)[0].to_vec();
    assert_eq!(
        crossed(BlockWrite::Atomic, &earlier_tagged),
        none,
        "sealed lsn"
    );
}

fn inserted(records: &[Record]) -> Vec<CaptureEntry> {
    records
        .iter()
        .map(|record| match record {
            Record::Insert(entry) => entry.clone(),
            other => panic!("an insert: {other:?}"),
        })
        .collect()
}

#[test]
fn a_sealed_suffix_replays_its_block_and_a_mix_of_two_writes_that_keeps_the_crc_is_its_tail() {
    let (_, new, torn) = delta_images();
    assert_eq!(
        replayed(SEALED, &new),
        (inserted(&inserts(5, 2)), vec![], vec![])
    );
    let hole = |cause| Hole { lsn: 9, cause };
    assert_eq!(
        replayed(SEALED, &torn),
        (vec![], vec![hole(BlockHole::Chunk)], vec![])
    );
    let key = BlockHole::Header(HeaderMismatch::Key);
    assert_eq!(
        replayed(BlockWrite::Atomic, &new),
        (vec![], vec![hole(key)], vec![])
    );
    let _planted = super::sealed_tests::skips_identity();
    let (live, tails, damage) = replayed(SEALED, &torn);
    assert!(
        tails.is_empty() && damage.is_empty(),
        "{tails:?} {damage:?}"
    );
    assert!(
        live.len() == 5 && live != inserted(&inserts(5, 2)),
        "{live:?}"
    );
}

#[test]
fn a_sealed_root_of_another_recorded_layout_whose_crc_checks_keeps_its_refusal() {
    let mut block = root_block(SEALED, &reset(9));
    block[16..24].copy_from_slice(&8u64.to_le_bytes());
    block[2048..2056].copy_from_slice(&4u64.to_le_bytes());
    super::sealed_tests::reseal(&mut block);
    assert_eq!(read_root(SEALED, &block), Err(Undecodable::ForeignLayout));
    block[3000] ^= 1;
    assert_eq!(read_root(SEALED, &block), Err(Undecodable::Invalid));
}

#[test]
fn the_sealed_opener_reads_a_block_of_another_framing_as_the_atomic_opener_does() {
    use super::block::{Role, open, open_sectored};
    let crc = Crc32c::detect();
    let atomic = root_block(BlockWrite::Atomic, &reset(9));
    let sealed = root_block(SEALED, &reset(9));
    let mut older = atomic.clone();
    older[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
    super::sealed_tests::reseal(&mut older);
    let mut unmarked = sealed.clone();
    unmarked[0] ^= 1;
    let blocks = [&atomic[..], &older[..], &unmarked[..], &sealed[..100]];
    for block in blocks {
        assert_eq!(
            open_sectored(crc, LAYOUT, block, Role::Root, 0),
            open(crc, LAYOUT, block, Role::Root, 0)
        );
    }
    assert_eq!(
        open_sectored(crc, LAYOUT, &atomic, Role::Root, 0),
        Ok((FORMAT, 9, 0))
    );
    assert_eq!(
        open_sectored(crc, LAYOUT, &sealed[..100], Role::Root, 0),
        Err(Undecodable::Invalid)
    );
    assert_eq!(
        open_sectored(crc, LAYOUT, &sealed, Role::Root, 0),
        Ok((FORMAT, 9, 0))
    );
}

fn headed(head: &[u8], rest: &[u8]) -> Vec<u8> {
    let mut bytes = rest.to_vec();
    bytes[..SECTOR].copy_from_slice(&head[..SECTOR]);
    bytes
}

fn headed_root() -> (Root, Vec<u8>) {
    const OLD: u64 = u64::MAX - 1;
    let donor = |high: u32| Root {
        history: u64::from(high) << 32 | 1,
        incarnation: 1,
        ..reset(OLD)
    };
    let rest = root_block(
        SEALED,
        &Root {
            history: 1,
            incarnation: 1,
            ..reset(OLD + 1)
        },
    );
    let landing = |high: u32| headed(&root_block(SEALED, &donor(high)), &rest);
    let target = computed(&landing(0));
    let high = forced(|high| stored(&root_block(SEALED, &donor(high))), target);
    let torn = landing(high);
    assert_eq!(stored(&torn), computed(&torn), "the mix keeps the crc");
    assert_eq!(tags(&torn), [(OLD + 1, 0); 7]);
    (donor(0), torn)
}

fn headed_block() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let rest = |high: u32| packed_sectored(1, &inserts(2, u64::from(high) << 32 | 2))[0].to_vec();
    let head = packed_sectored(9, &inserts(5, 2))[0].to_vec();
    let landing = |high: u32| headed(&head, &rest(high));
    let high = forced(|high| chunk(&landing(high)).1, chunk(&head).0);
    let torn = landing(high);
    assert_eq!(chunk(&torn).0, chunk(&torn).1, "the mix keeps the crc");
    assert_eq!(tags(&torn), [(SESSION, 1); 7]);
    (head, rest(high), torn)
}

fn headed_unit() -> (Vec<u8>, Vec<u8>) {
    let rest = |high: u32| {
        let mut entries = single(13, 2);
        entries[6].version = u64::from(high) << 32 | 2;
        slot(5, &entries, SEALED)[1].to_vec()
    };
    let new = slot(6, &single(13, 3), SEALED);
    let landing = |high: u32| headed(&new[1][..], &rest(high));
    let high = forced(|high| chunk(&landing(high)).1, chunk(&new[1][..]).0);
    let torn = landing(high);
    assert_eq!(chunk(&torn).0, chunk(&torn).1, "the mix keeps the crc");
    let tag = tags(&torn)[0];
    assert_eq!(tags(&torn), [tag; 7]);
    assert_ne!(tag, tags(&new[1][..])[0]);
    (new[0].to_vec(), torn)
}

fn unit_damage(first: &[u8], unit: &[u8]) -> Option<UnitDamage> {
    unit_load(first, unit).0
}

fn unit_load(first: &[u8], unit: &[u8]) -> (Option<UnitDamage>, GuardedLoad) {
    let mut fed = Fed::of_sectored(2, 6);
    fed.land(0, first);
    fed.land(1, unit);
    let slot = fed.finish();
    (slot.damage.clone().map(|damage| damage.first), slot.load())
}

#[test]
fn a_crc_keeping_landing_whose_later_sectors_all_carry_another_write_s_identity_takes_its_tear_row()
{
    let (_, root) = headed_root();
    assert_eq!(read_root(SEALED, &root), Err(Undecodable::Invalid));
    assert_eq!(
        read_block(SEALED, 9, &headed_block().2),
        Err(BlockHole::Chunk)
    );
    let (first, unit) = headed_unit();
    assert_eq!(
        unit_damage(&first, &unit),
        Some(UnitDamage::Chunk { unit: 1 })
    );
}

#[test]
fn a_reader_that_skips_the_sector_identity_reads_each_landing_under_its_header_donor() {
    let _planted = super::sealed_tests::skips_identity();
    let (donor, root) = headed_root();
    assert_eq!(read_root(SEALED, &root), Ok((FORMAT, donor)));
    let (head, rest, torn) = headed_block();
    let parts = read_block(SEALED, 9, &torn).expect("the landing reads whole");
    assert_ne!(parts, read_block(SEALED, 9, &head).unwrap());
    assert_ne!(parts, read_block(SEALED, 1, &rest).unwrap());
    let (first, unit) = headed_unit();
    let (damage, load) = unit_load(&first, &unit);
    assert_eq!(damage, None);
    let GuardedLoad::Warm(entries) = load else {
        panic!("the landing loads warm: {load:?}");
    };
    assert_eq!(entries.len(), 13);
    assert_ne!(entries, single(13, 3));
}

const FIXTURE_ROOT: &[u8] = include_bytes!("fixtures/root-sealed-1.block");
const FIXTURE_SLOT: &[u8] = include_bytes!("fixtures/checkpoint-sealed-1.slot");
const FIXTURE_DATED_SLOT: &[u8] = include_bytes!("fixtures/checkpoint-sealed-2.slot");
const FIXTURE_DELTA: &[u8] = include_bytes!("fixtures/delta-sealed-1.blocks");
const FIXTURE_LSN: u64 = 0x0000_0000_0000_0021;
const FIXTURE_CAPTURE: u32 = 5;

fn fixture_root() -> Root {
    Root {
        sequence: 0x0A0B_0C0D_0E0F_1011,
        ..reset(0x0000_0005_0000_0006)
    }
}

fn fixture_entries() -> Vec<CaptureEntry> {
    let mut entries = single(UNIT_ENTRIES as usize + 2, 0x0203_0405_0607_0831);
    entries[1].version = 0x0203_0405_0607_0832;
    entries
}

fn fixture_records() -> Vec<Record> {
    let mut records = inserts(0x0102_0304_0506_0721, 0x0102_0304_0506_0722);
    records.push(Record::Insert(wide(7, 4096, 600)));
    records
}

fn flat(units: &[Box<[u8; UNIT_LEN]>]) -> Vec<u8> {
    units.iter().flat_map(|unit| unit.iter().copied()).collect()
}

#[test]
fn the_sealed_encoders_reproduce_the_committed_root_slot_and_delta_blocks() {
    assert!(root_block(SEALED, &fixture_root()) == FIXTURE_ROOT);
    assert!(flat(&slot(FIXTURE_CAPTURE, &fixture_entries(), SEALED)) == FIXTURE_DATED_SLOT);
    assert!(flat(&packed_sectored(FIXTURE_LSN, &fixture_records())) == FIXTURE_DELTA);
}

#[test]
fn a_warm_probe_of_the_committed_sealed_root_decodes_its_format_and_root() {
    let probed = probe(
        Crc32c::detect(),
        &area(SEALED),
        FIXTURE_ROOT,
        Slot::A,
        false,
    );
    assert!(
        matches!(probed, Probe::Decoded(Ok((format, ref root))) if format == FORMAT && *root == fixture_root()),
        "{probed:?}"
    );
}

#[test]
fn the_committed_sealed_root_slot_and_delta_blocks_decode_to_their_literal_values() {
    const WRITER: u64 = 0x0000_0003_0000_0004;
    let literal = |slot: u64, version: u64, extents: std::ops::Range<u64>| {
        let mut key = [0; 32];
        key[0] = slot as u8;
        CaptureEntry {
            key,
            allocation: slot << 32 | 2,
            session: WRITER,
            version,
            deadline_ns: 0,
            lifetime_ms: 0,
            tail: 0,
            extents: extents.map(|start| 0x0100_0000_0000 | start).collect(),
        }
    };
    assert_eq!(FIXTURE_ROOT.len(), UNIT_LEN);
    assert_eq!(FIXTURE_ROOT[8..10], [0x05, 0x80]);
    assert_eq!(
        tags(FIXTURE_ROOT),
        [(0x0000_0005_0000_0006, 0x0A0B_0C0D_0E0F_1011); 7]
    );
    let root = Root {
        generation: 0x0000_0005_0000_0006,
        sequence: 0x0A0B_0C0D_0E0F_1011,
        history: 0x0000_0005_0000_0006,
        incarnation: 0x0000_0005_0000_0006,
        journal: 0..0,
        clock: [
            1, 1, 64, 1, 2, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 9, 61, 0, 0, 0, 0, 0,
        ],
        feed: [
            254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 1, 0,
            0, 0,
        ],
    };
    assert_eq!(
        read_root(SEALED, FIXTURE_ROOT),
        Ok((FormatId([7; 16]), root))
    );

    for (form, stored) in [(0, FIXTURE_SLOT), (2, FIXTURE_DATED_SLOT)] {
        assert_eq!(stored.len(), 3 * UNIT_LEN, "form {form}");
        let mut fed = Fed::of_sectored(3, 5);
        let units = stored.as_chunks::<UNIT_LEN>().0;
        let unit_tags = [
            (WRITER, 0x0000_0005_0000_0000),
            (WRITER, 0x0000_0005_0000_0001),
            (WRITER, 0x0000_0005_0000_0002),
        ];
        for (at, (unit, tag)) in units.iter().zip(unit_tags).enumerate() {
            assert_eq!(unit[16..24], *b"IMGCKCS1", "form {form}");
            assert_eq!(tags(unit), [tag; 7], "form {form}");
            let mut payload = *unit;
            super::sector::gather(&mut payload);
            let named = match at {
                0 => payload[HEADER + 20],
                _ => payload[HEADER + 4],
            };
            assert_eq!(named, form, "unit {at}");
            fed.land(at, unit);
        }
        let loaded = fed.finish();
        assert_eq!(loaded.damage, None, "form {form}");
        let entries = (0..43)
            .map(|slot| {
                let version = match slot {
                    1 => 0x0203_0405_0607_0832,
                    _ => 0x0203_0405_0607_0831,
                };
                literal(slot, version, 8 * slot..8 * slot + 1)
            })
            .collect();
        assert_eq!(loaded.load(), GuardedLoad::Warm(entries), "form {form}");
    }

    assert_eq!(FIXTURE_DELTA.len(), 2 * UNIT_LEN);
    let mut assembler = super::delta::Assembler::default();
    let mut records = Vec::new();
    let blocks = FIXTURE_DELTA.as_chunks::<UNIT_LEN>().0;
    for (unit, lsn) in blocks.iter().zip([0x21, 0x22]) {
        assert_eq!(unit[16..24], *b"IMGCKDS1");
        assert_eq!(tags(unit), [(WRITER, lsn); 7]);
        let expected = super::delta::Block {
            shard: crate::net::ownership::Shard::new(7).unwrap(),
            session: WRITER,
            lsn,
        };
        let mut bytes = unit.to_vec();
        let crc = Crc32c::detect();
        let parts = open(crc, SEALED, expected, WRITER, &mut bytes, Vec::new()).unwrap();
        assembler.admit(&parts).unwrap();
        for part in parts {
            if let Some(body) = assembler.feed(part).unwrap() {
                records.push(Record::decode(part.0.kind, &body).unwrap());
            }
        }
    }
    let versions = [0x0102_0304_0506_0721, 2, 2, 2, 0x0102_0304_0506_0722];
    let mut inserted: Vec<Record> = (0..5)
        .map(|slot| {
            Record::Insert(literal(
                slot,
                versions[slot as usize],
                8 * slot..8 * slot + 1,
            ))
        })
        .collect();
    inserted.push(Record::Insert(literal(7, 1, 4096..4696)));
    assert_eq!(records, inserted);
}

#[test]
fn a_sealed_unit_with_a_nonzero_byte_behind_its_last_row_reads_unit_content_and_adds_no_row() {
    use super::super::record::{ExtentPosition, RecordIdentity, encode_header};
    use super::checkpoint_tests::SESSION as CAPTURED;
    let entries = single(UNIT_ENTRIES as usize + 1, 3);
    let mut units = slot(5, &entries, SEALED);
    assert_eq!(units.len(), 3, "unit 0, a full unit and a unit of one row");
    let read = |units: &[Box<[u8; UNIT_LEN]>]| {
        let mut fed = Fed::of_sectored(3, 5);
        for (at, unit) in units.iter().enumerate() {
            fed.land(at, &unit[..]);
        }
        let slot = fed.finish();
        (slot.damage.clone().map(|damage| damage.first), slot.load())
    };
    assert_eq!(read(&units), (None, GuardedLoad::Warm(entries.clone())));
    let behind = HEADER + 8 + 88;
    assert!(behind + 8 <= SECTOR, "the byte lies in sector 0");
    assert_eq!(units[2][behind..behind + 8], [0; 8]);
    units[2][behind + 7] = 1;
    let identity = RecordIdentity {
        key: units[2][16..48].try_into().unwrap(),
        allocation: 5 << 32 | 2,
        session: CAPTURED,
        version: 5,
    };
    let (_, layout) = super::checkpoint::layout();
    let crc = Crc32c::detect();
    encode_header(
        crc,
        &layout,
        &identity,
        ExtentPosition::FIRST,
        &mut units[2][..],
    )
    .unwrap();
    assert_eq!(chunk(&units[2][..]).0, chunk(&units[2][..]).1);
    let kept = entries[..UNIT_ENTRIES as usize].to_vec();
    assert_eq!(
        read(&units),
        (
            Some(UnitDamage::Content { unit: 2 }),
            GuardedLoad::Warm(kept)
        )
    );
}

#[test]
fn a_sealed_data_unit_whose_row_count_is_zero_or_past_the_rows_a_unit_holds_reads_unit_content() {
    use super::super::record::{ExtentPosition, RecordIdentity, encode_header};
    use super::checkpoint_tests::SESSION as CAPTURED;
    const STRIDE: usize = 88;
    let entries = single(UNIT_ENTRIES as usize + 1, 3);
    let units = slot(5, &entries, SEALED);
    assert_eq!(units.len(), 3, "unit 0, a full unit and a unit of one row");
    let read = |units: &[Box<[u8; UNIT_LEN]>]| {
        let mut fed = Fed::of_sectored(3, 5);
        for (at, unit) in units.iter().enumerate() {
            fed.land(at, &unit[..]);
        }
        let slot = fed.finish();
        (
            slot.damage
                .clone()
                .map(|damage| (damage.first, damage.failed)),
            slot.load(),
        )
    };
    assert_eq!(read(&units), (None, GuardedLoad::Warm(entries.clone())));
    let logical = |at: usize| {
        let mut unit = units[at].clone();
        gather(&mut unit);
        unit
    };
    let resealed = |mut unit: Box<[u8; UNIT_LEN]>| {
        spread(&mut unit);
        let sequence = 5 << 32 | 1;
        let id = WriteId {
            session: CAPTURED,
            sequence,
        };
        stamp(&mut unit[..], id);
        let identity = RecordIdentity {
            key: unit[16..48].try_into().unwrap(),
            allocation: sequence,
            session: CAPTURED,
            version: 5,
        };
        let (_, layout) = super::checkpoint::layout();
        let first = ExtentPosition::FIRST;
        encode_header(Crc32c::detect(), &layout, &identity, first, &mut unit[..]).unwrap();
        assert_eq!(chunk(&unit[..]).0, chunk(&unit[..]).1);
        let mut edited = units.clone();
        edited[1] = unit;
        read(&edited)
    };
    assert_eq!(
        resealed(logical(1)),
        (None, GuardedLoad::Warm(entries.clone())),
        "the control reseals unit 1 unchanged"
    );
    let content = UnitDamage::Content { unit: 1 };
    let damaged = (
        Some((content, vec![1])),
        GuardedLoad::Warm(entries[UNIT_ENTRIES as usize..].to_vec()),
    );

    let mut empty = logical(1);
    let form = empty[HEADER + 4];
    empty[HEADER..].fill(0);
    empty[HEADER + 4] = form;
    assert_eq!(resealed(empty), damaged, "a count of zero");

    let mut over = logical(1);
    let rows = UNIT_ENTRIES as usize;
    let next = HEADER + 8 + rows * STRIDE;
    assert_eq!(over[next..next + STRIDE], [0; STRIDE]);
    let row = logical(2)[HEADER + 8..HEADER + 8 + STRIDE].to_vec();
    assert!(row.iter().any(|&byte| byte != 0));
    over[next..next + STRIDE].copy_from_slice(&row);
    over[HEADER..HEADER + 4].copy_from_slice(&(rows as u32 + 1).to_le_bytes());
    assert_eq!(resealed(over), damaged, "a count of 42");

    for count in [rows as u32 + 1, 46, u32::MAX] {
        let mut counted = logical(1);
        assert!(counted[next..].iter().all(|&byte| byte == 0));
        counted[HEADER..HEADER + 4].copy_from_slice(&count.to_le_bytes());
        assert_eq!(
            resealed(counted),
            damaged,
            "a count of {count} over a zero tail"
        );
    }
}

#[test]
#[cfg(debug_assertions)]
fn a_row_with_a_nonzero_last_word_stops_the_sealed_encode_and_reads_unit_content_under_the_atomic_reader()
 {
    use super::checkpoint::ROW_TAIL;
    struct Armed;
    impl Drop for Armed {
        fn drop(&mut self) {
            ROW_TAIL.set(false);
        }
    }
    let entries = single(13, 3);
    let mut fed = Fed::new(2, 4);
    for (at, unit) in slot(5, &entries, BlockWrite::Atomic).iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    assert_eq!(fed.finish().load(), GuardedLoad::Warm(entries.clone()));
    ROW_TAIL.set(true);
    let _armed = Armed;
    let sealed = std::panic::catch_unwind(|| slot(5, &entries, SEALED));
    let message = *sealed
        .expect_err("the sealed encode stops at the dropped word")
        .downcast::<&str>()
        .expect("the assertion formats its message");
    assert!(message.contains("row[stride..]"), "{message}");
    let units = slot(5, &entries, BlockWrite::Atomic);
    assert_eq!(units.len(), 2);
    let mut fed = Fed::new(2, 4);
    for (at, unit) in units.iter().enumerate() {
        fed.land(at, &unit[..]);
    }
    let slot = fed.finish();
    let damage = slot
        .damage
        .clone()
        .expect("the unit fails its content check");
    assert_eq!(
        (damage.first, damage.failed),
        (UnitDamage::Content { unit: 1 }, vec![1])
    );
    assert_eq!(slot.load(), GuardedLoad::Warm(vec![]));
}

#[test]
fn a_slice_that_is_no_whole_unit_never_reads_as_stamped() {
    let id = WriteId {
        session: 9,
        sequence: 3,
    };
    let mut unit = vec![0; UNIT_LEN];
    stamp(&mut unit, id);
    assert!(stamped(&unit, id));
    for len in [0, SECTOR, UNIT_LEN - 1, UNIT_LEN - SECTOR] {
        assert!(!stamped(&unit[..len], id), "{len}");
    }
    let mut longer = unit.clone();
    longer.extend_from_slice(&unit[SECTOR..2 * SECTOR]);
    assert!(!stamped(&longer, id));
}

#[test]
fn a_whole_root_of_the_sealed_version_under_a_longer_unit_reads_foreign_through_both_openers() {
    use super::block::{Role, open, open_sectored};
    let crc = Crc32c::detect();
    let wide = Layout {
        unit: 8192,
        metadata_units: LAYOUT.metadata_units,
    };
    let mut block = vec![0; 8192];
    encode(crc, wide, FORMAT, &reset(9), Slot::A, &mut block);
    assert_eq!(open(crc, wide, &block, Role::Root, 0), Ok((FORMAT, 9, 0)));
    block[8..10].copy_from_slice(&0x8005u16.to_le_bytes());
    super::sealed_tests::reseal(&mut block);
    let foreign = Err(Undecodable::Foreign { version: 0x8005 });
    assert_eq!(open(crc, wide, &block, Role::Root, 0), foreign);
    assert_eq!(open_sectored(crc, wide, &block, Role::Root, 0), foreign);
}

#[test]
fn a_slice_shorter_than_the_head_reads_invalid_through_the_sealed_opener_at_every_length() {
    use super::block::{HEAD, MAGIC, Role, SECTORED, open_sectored};
    let crc = Crc32c::detect();
    let mut lead = MAGIC.to_vec();
    lead.extend_from_slice(&SECTORED.to_le_bytes());
    lead.resize(HEAD, 0);
    let magic = Layout {
        unit: 8,
        metadata_units: LAYOUT.metadata_units,
    };
    assert_eq!(
        open_sectored(crc, magic, &MAGIC, Role::Root, 0),
        Err(Undecodable::Invalid)
    );
    for len in 0..HEAD {
        let layout = Layout {
            unit: len as u32,
            metadata_units: LAYOUT.metadata_units,
        };
        assert_eq!(
            open_sectored(crc, layout, &lead[..len], Role::Root, 0),
            Err(Undecodable::Invalid),
            "a {len}-byte slice under a unit of {len}"
        );
    }
    let mut root = vec![0; 4096];
    encode(crc, LAYOUT, FORMAT, &reset(9), Slot::A, &mut root);
    root[8..10].copy_from_slice(&SECTORED.to_le_bytes());
    for unit in [512, 8192] {
        let other = Layout { unit, ..LAYOUT };
        assert_eq!(
            open_sectored(crc, other, &root, Role::Root, 0),
            Err(Undecodable::Invalid),
            "a 4096-byte block under a unit of {unit}"
        );
    }
}

/// With the root magic and version 1, `open_sectored` returns `Invalid` at 144 to 151 bytes, where the 8-byte trailer
/// overlaps the 144-byte head.
#[test]
fn a_block_of_144_to_151_bytes_with_the_root_magic_and_another_version_reads_invalid_through_the_sealed_opener()
 {
    use super::block::{HEAD, MAGIC, Role, TRAILER, open_sectored};
    let crc = Crc32c::detect();
    let read = |len: usize| {
        let mut block = vec![0; len];
        block[..8].copy_from_slice(&MAGIC);
        block[8..10].copy_from_slice(&1u16.to_le_bytes());
        block[10] = Role::Root as u8;
        let layout = Layout {
            unit: len as u32,
            metadata_units: LAYOUT.metadata_units,
        };
        open_sectored(crc, layout, &block, Role::Root, 0)
    };
    for len in HEAD..HEAD + TRAILER {
        assert_eq!(read(len), Err(Undecodable::Invalid), "a {len}-byte block");
    }
    assert_eq!(
        read(HEAD + TRAILER),
        Err(Undecodable::Unsupported { version: 1 }),
        "a 152-byte block"
    );
}

/// The 144-byte head and 8-byte trailer need at least 152 bytes to occupy disjoint ranges.
#[test]
fn a_resealed_root_of_144_to_151_bytes_reads_invalid_through_the_atomic_openers() {
    use super::block::{HEAD, Role, TRAILER, judged, verified};
    let crc = Crc32c::detect();
    let root = Root::reset(
        5,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let mut whole = vec![0; 4096];
    encode(crc, LAYOUT, FORMAT, &root, Slot::B, &mut whole);
    let opened = |len: usize| {
        let mut block = whole[..HEAD].to_vec();
        block.resize(len, 0);
        block[12..16].copy_from_slice(&(len as u32).to_le_bytes());
        super::sealed_tests::reseal(&mut block);
        let layout = Layout {
            unit: len as u32,
            ..LAYOUT
        };
        let index = Slot::B.block();
        [
            judged(crc, &block, BlockWrite::Atomic, index),
            verified(crc, &block, BlockWrite::Atomic, index),
            super::block::open(crc, layout, &block, Role::Root, index),
        ]
    };
    for len in HEAD..HEAD + TRAILER {
        assert_eq!(
            opened(len),
            [Err(Undecodable::Invalid); 3],
            "a {len}-byte block"
        );
    }
    assert_eq!(
        opened(HEAD + TRAILER),
        [Ok((FORMAT, 5, 0)); 3],
        "a 152-byte block"
    );
}

#[test]
fn the_sealed_encoder_refuses_a_block_of_another_length_before_it_writes_a_byte() {
    use super::block::{Header, Role, seal_sectored};
    let crc = Crc32c::detect();
    let wide = Layout {
        unit: 8192,
        metadata_units: LAYOUT.metadata_units,
    };
    let header = Header {
        role: Role::Root,
        format: FORMAT,
        generation: 9,
        sequence: 1,
        index: 0,
    };
    let mut block = vec![0xA5; 8192];
    let sealed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        seal_sectored(crc, wide, header, &mut block)
    }));
    sealed.expect_err("an 8,192-byte block is refused");
    assert!(block.iter().all(|&byte| byte == 0xA5));
}
