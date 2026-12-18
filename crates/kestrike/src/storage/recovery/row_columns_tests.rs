//! Seeded runs of rows and hand-altered payloads check the packed rows' four invariants: LOSSLESS over runs of
//! every shape, FLOOR at the two unit payload lengths, ONE-ENCODING over every one-bit change of a payload, and
//! each refusal by the altered byte that draws it.

use super::super::extent::{ExtentLocator, LOCATOR_LEN_LIMIT, LOCATOR_START_LIMIT};
use super::super::seeded::SplitMix64;
use super::checkpoint::UNIT_LEN;
use super::row_columns::{
    PackedRows, RowFields, RowsMalformed, pack_rows, rows_floor, unpack_rows,
};
use super::sector;
use crate::failover::records::UNIT_OVERHEAD;

/// The payload bytes of a unit behind its record header, under an atomic and under a sealed block write.
const ATOMIC: usize = UNIT_LEN - UNIT_OVERHEAD;
const SEALED: usize = sector::room(UNIT_OVERHEAD);

/// Bytes of each column's base in the directory, in directory order, and the directory's length: the two
/// counts, then a base and a width byte per column.
const BASES: [usize; 13] = [4, 4, 4, 4, 8, 8, 4, 2, 2, 2, 5, 1, 3];
const DIRECTORY: usize = 4 + 51 + 13;
const TAIL: usize = 7;
const INDEX: usize = 8;
const COUNT: usize = 9;
const START: usize = 10;

/// The offset of `column`'s base in a payload; its width byte follows the base.
fn base_at(column: usize) -> usize {
    4 + BASES[..column].iter().map(|bytes| bytes + 1).sum::<usize>()
}

fn width_at(column: usize) -> usize {
    base_at(column) + BASES[column]
}

/// A one-extent row whose every field is zero but its count.
const LOW: RowFields = RowFields {
    key: [0; 32],
    allocation: 0,
    session: 0,
    version: 0,
    deadline_ns: 0,
    lifetime_ms: 0,
    tail: 0,
    index: 0,
    count: 1,
    extent: 0,
};

/// A valid row whose every field holds its largest value.
const HIGH: RowFields = RowFields {
    key: [0xff; 32],
    allocation: u64::MAX,
    session: u64::MAX,
    version: u64::MAX,
    deadline_ns: u64::MAX,
    lifetime_ms: u32::MAX,
    tail: u16::MAX,
    index: u16::MAX - 1,
    count: u16::MAX,
    extent: u64::MAX,
};

/// A valid row with every field drawn over its whole range.
fn wide(rng: &mut SplitMix64) -> RowFields {
    let mut key = [0; 32];
    for word in key.chunks_mut(8) {
        word.copy_from_slice(&rng.next_u64().to_le_bytes());
    }
    let count = 1 + rng.below(u64::from(u16::MAX)) as u16;
    RowFields {
        key,
        allocation: rng.next_u64(),
        session: rng.next_u64(),
        version: rng.next_u64(),
        deadline_ns: rng.next_u64(),
        lifetime_ms: rng.next_u64() as u32,
        tail: rng.next_u64() as u16,
        index: rng.below(u64::from(count)) as u16,
        count,
        extent: rng.next_u64(),
    }
}

/// The rows of one entry of `extents` extents, from extent `first` on: fields in narrow ranges, as a tenure
/// that fills slots in order writes them, and locators of whole 64-unit extents at drawn starts.
fn entry(rng: &mut SplitMix64, extents: u16, first: u16) -> Vec<RowFields> {
    let opening = RowFields {
        allocation: rng.below(1 << 20) << 32 | rng.below(8),
        session: 7 << 32 | 4,
        version: 1 + rng.below(3),
        deadline_ns: 1_000_000_000_000 + rng.below(1 << 40),
        lifetime_ms: 60_000 << (rng.below(4) as u32),
        tail: rng.below(4096) as u16,
        count: extents,
        ..wide(rng)
    };
    (first..extents)
        .map(|index| RowFields {
            index,
            extent: locator(rng.below(1 << 30), 64),
            ..opening
        })
        .collect()
}

fn locator(start: u64, units: u32) -> u64 {
    ExtentLocator::new(start, units)
        .expect("the start and the length lie inside the locator's limits")
        .bits()
}

/// A run that mixes the shapes a payload distinguishes: wide one-extent rows, entries of several extents, an
/// entry that resumes at a later extent, the two extreme rows, and equal neighbours, which are both full
/// because the second's index is not the next one.
fn mixed(seed: u64) -> Vec<RowFields> {
    let mut rng = SplitMix64::new(seed);
    let mut rows = vec![LOW, LOW, HIGH, HIGH];
    for round in 0..40 {
        rows.push(wide(&mut rng));
        rows.extend(entry(&mut rng, 1, 0));
        rows.extend(entry(&mut rng, 2 + round % 7, 0));
        rows.extend(entry(&mut rng, 1, 0));
    }
    rows.extend(entry(&mut rng, 300, 0));
    rows.extend(entry(&mut rng, 9, 4));
    rows
}

/// Packs `rows` into payloads of `room` bytes, each in a cleared buffer, and returns them with the rows each
/// holds.
fn payloads(rows: &[RowFields], room: usize) -> Vec<(Vec<u8>, PackedRows)> {
    let (mut at, mut out) = (0, Vec::new());
    while at < rows.len() {
        let mut bytes = vec![0; room];
        let packed = pack_rows(&rows[at..], &mut bytes).expect("a valid row fits the room");
        at += packed.rows;
        out.push((bytes, packed));
    }
    out
}

/// LOSSLESS: at both unit payload lengths and at lengths that hold a row or two, the payloads of a mixed run
/// unpack, in order, to the run itself. A decoder that dropped a field, read a continuation's fields from the
/// wrong row or misplaced a column fails the comparison at the first such row.
#[test]
fn the_payloads_of_a_run_unpack_to_the_run_field_for_field() {
    for seed in 1..=4 {
        let rows = mixed(seed);
        for room in [ATOMIC, SEALED, 400, 152] {
            let mut unpacked = Vec::new();
            for (bytes, packed) in payloads(&rows, room) {
                assert!(packed.bytes <= room && packed.rows > 0);
                assert_eq!(unpack_rows(&bytes, &mut unpacked), Ok(packed.rows));
            }
            assert_eq!(unpacked, rows, "seed {seed}, room {room}");
        }
    }
}

/// FLOOR: the floor is 47 rows of an atomic unit's 3968 payload bytes and 46 of a sealed unit's 3856, six and
/// five above the 41 fixed rows, by the layout's arithmetic: 47 rows of widest fields take 68 directory bytes,
/// 6 flag bytes, 1504 key bytes and 2351 column bytes, 3929 together, and 48 take 4010. A run that alternates
/// the two extreme rows has every column at its whole width and packs exactly the floor, and no run of rows
/// drawn over their whole ranges packs fewer.
#[test]
fn every_run_packs_at_least_the_floor_and_the_widest_run_packs_exactly_it() {
    assert_eq!((ATOMIC, SEALED), (3968, 3856));
    assert_eq!((rows_floor(ATOMIC), rows_floor(SEALED)), (47, 46));
    assert_eq!((rows_floor(151), rows_floor(152)), (0, 1));
    let widest: Vec<RowFields> = [LOW, HIGH].into_iter().cycle().take(64).collect();
    let mut out = vec![0; ATOMIC];
    let packed = PackedRows {
        rows: 47,
        bytes: 3929,
    };
    assert_eq!(pack_rows(&widest, &mut out), Some(packed));
    let packed = PackedRows {
        rows: 46,
        bytes: 3847,
    };
    assert_eq!(pack_rows(&widest, &mut out[..SEALED]), Some(packed));
    let mut rng = SplitMix64::new(11);
    for _ in 0..200 {
        let run: Vec<RowFields> = (0..64).map(|_| wide(&mut rng)).collect();
        for room in [ATOMIC, SEALED] {
            let packed = pack_rows(&run, &mut out[..room]).expect("a run of valid rows packs");
            assert!(packed.rows >= rows_floor(room));
        }
    }
}

/// An entry of 17 whole extents takes 127 bytes: the directory, 3 flag bytes, one key, entry columns of no
/// width, and 17 start fields of 11 bits, the bits of the 1024 units between the first and the last start,
/// while the tail and length columns have no width. The count holds only while a continuation carries no entry
/// column and the extent columns split the locator at its start and length fields.
#[test]
fn a_continuation_carries_its_extent_alone_and_the_locator_splits_at_its_fields() {
    assert_eq!(LOCATOR_START_LIMIT.trailing_zeros(), 37);
    assert_eq!(LOCATOR_LEN_LIMIT.trailing_zeros(), 24);
    let mut rng = SplitMix64::new(5);
    let mut rows = entry(&mut rng, 17, 0);
    for (index, row) in rows.iter_mut().enumerate() {
        row.extent = locator(1000 + 64 * index as u64, 64);
    }
    let mut out = vec![0; ATOMIC];
    let packed = PackedRows {
        rows: 17,
        bytes: 127,
    };
    assert_eq!(pack_rows(&rows, &mut out), Some(packed));
    assert_eq!(out[..4], [17, 0, 1, 0]);
    assert_eq!((out[width_at(START)], out[width_at(START) + 2]), (11, 0));
    let mut unpacked = Vec::new();
    assert_eq!(unpack_rows(&out, &mut unpacked), Ok(17));
    assert_eq!(unpacked, rows);
}

/// A row at the next extent index is a continuation only when its key and every entry field equal those of the
/// row before it: a row that differs in any one of them is full, two full rows stand in the counts, and the
/// differing field survives the round trip. A packer that left a field out of the comparison would give the
/// second row the first row's value of it.
#[test]
fn a_row_that_differs_from_the_row_before_it_in_one_entry_field_is_full() {
    let first = RowFields {
        count: 3,
        ..entry(&mut SplitMix64::new(17), 1, 0)[0]
    };
    let next = RowFields { index: 1, ..first };
    let differing = [
        RowFields {
            key: [first.key[0] ^ 1; 32],
            ..next
        },
        RowFields {
            allocation: first.allocation ^ 1 << 32,
            ..next
        },
        RowFields {
            allocation: first.allocation ^ 1,
            ..next
        },
        RowFields {
            session: first.session ^ 1 << 32,
            ..next
        },
        RowFields {
            session: first.session ^ 1,
            ..next
        },
        RowFields {
            version: first.version ^ 1,
            ..next
        },
        RowFields {
            deadline_ns: first.deadline_ns ^ 1,
            ..next
        },
        RowFields {
            lifetime_ms: first.lifetime_ms ^ 1,
            ..next
        },
        RowFields {
            tail: first.tail ^ 1,
            ..next
        },
        RowFields { count: 4, ..next },
    ];
    let mut out = vec![0; ATOMIC];
    for (case, second) in differing.into_iter().enumerate() {
        out.fill(0);
        let run = [first, second];
        let taken = pack_rows(&run, &mut out).map(|packed| packed.rows);
        assert_eq!(
            (taken, &out[..4]),
            (Some(2), &[2, 0, 2, 0][..]),
            "case {case}"
        );
        let mut unpacked = Vec::new();
        assert_eq!(unpack_rows(&out, &mut unpacked), Ok(2), "case {case}");
        assert_eq!(unpacked, run, "case {case}");
    }
    out.fill(0);
    let taken = pack_rows(&[first, next], &mut out).map(|packed| packed.rows);
    assert_eq!((taken, &out[..4]), (Some(2), &[2, 0, 1, 0][..]));
}

/// ONE-ENCODING: over every one-bit change of a unit's payload bytes, the zeros behind the payload included,
/// `unpack_rows` either refuses the bytes or yields rows that `pack_rows` writes back as exactly those bytes.
/// Both outcomes occur: a changed key bit is another run's payload, and a changed count, width or padding
/// bit is none. A decoder that admitted a second encoding of some rows fails the comparison of the bytes.
#[test]
fn every_one_bit_change_of_a_payload_is_refused_or_is_the_payload_of_its_rows() {
    let (mut admitted, mut refused) = (0, 0);
    for seed in [3, 8] {
        let rows = mixed(seed);
        let (mut bytes, packed) = payloads(&rows[4..], SEALED).swap_remove(0);
        assert!(packed.rows < rows.len() - 4);
        let mut again = vec![0; SEALED];
        for bit in 0..8 * SEALED {
            bytes[bit / 8] ^= 1 << (bit % 8);
            let mut unpacked = Vec::new();
            match unpack_rows(&bytes, &mut unpacked) {
                Ok(count) => {
                    admitted += 1;
                    again.fill(0);
                    let repacked = pack_rows(&unpacked, &mut again).map(|packed| packed.rows);
                    assert_eq!(
                        (repacked, unpacked.len()),
                        (Some(count), count),
                        "bit {bit}"
                    );
                    assert!(again == bytes, "bit {bit} admits a second encoding");
                }
                Err(_) => {
                    refused += 1;
                    assert!(
                        unpacked.is_empty(),
                        "bit {bit} left rows behind its refusal"
                    );
                }
            }
            bytes[bit / 8] ^= 1 << (bit % 8);
        }
    }
    assert!(
        admitted > 1000 && refused > 1000,
        "{admitted} admitted, {refused} refused"
    );
}

/// `pack_rows` takes the valid prefix that fits and writes the payload's bytes alone: it stops ahead of a row
/// with an index at its count or no extent count, refuses a run that starts with one, an empty run and a room
/// below a one-row payload's 101 bytes with the buffer as it was, and ends a payload at 65535 rows, the most
/// its count holds, although the next row fits the room.
#[test]
fn pack_takes_the_valid_prefix_that_fits_and_writes_only_its_payload() {
    let mut rng = SplitMix64::new(21);
    let none = RowFields { count: 0, ..LOW };
    let past = RowFields {
        index: 3,
        count: 3,
        ..LOW
    };
    for invalid in [none, past] {
        let run = [wide(&mut rng), wide(&mut rng), invalid, wide(&mut rng)];
        let mut out = vec![0xaa; ATOMIC];
        let packed = pack_rows(&run, &mut out).expect("two valid rows open the run");
        assert_eq!(packed.rows, 2);
        assert!(out[packed.bytes..].iter().all(|&byte| byte == 0xaa));
        out[packed.bytes..].fill(0);
        let mut unpacked = Vec::new();
        assert_eq!(unpack_rows(&out, &mut unpacked), Ok(2));
        assert_eq!(unpacked, run[..2]);
        out.fill(0xaa);
        assert_eq!(pack_rows(&run[2..], &mut out), None);
        assert_eq!(pack_rows(&[], &mut out), None);
        assert_eq!(pack_rows(&run, &mut out[..100]), None);
        assert!(out.iter().all(|&byte| byte == 0xaa));
        assert_eq!(
            pack_rows(&run, &mut out[..101]).map(|packed| packed.rows),
            Some(1)
        );
    }
    let long: Vec<RowFields> = (0..u16::MAX)
        .map(|index| RowFields {
            index,
            count: u16::MAX,
            ..LOW
        })
        .chain([RowFields {
            key: [1; 32],
            ..LOW
        }])
        .collect();
    let mut out = vec![0; 3 * UNIT_LEN];
    let packed = PackedRows {
        rows: 65535,
        bytes: DIRECTORY + 8192 + 32,
    };
    assert_eq!(pack_rows(&long, &mut out), Some(packed));
    let mut unpacked = Vec::new();
    assert_eq!(unpack_rows(&out, &mut unpacked), Ok(65535));
    assert_eq!(unpacked, long[..65535]);
}

/// One alteration of a payload's bytes.
type Edit<'a> = &'a dyn Fn(&mut Vec<u8>);

/// Two one-extent rows of two keys that differ in their tails alone, 5 and 7, and their payload: 134 bytes,
/// whose last byte is the tail column, two fields of two bits above the base 5.
fn pair() -> ([RowFields; 2], Vec<u8>) {
    let rows = [
        RowFields { tail: 5, ..LOW },
        RowFields {
            key: [9; 32],
            tail: 7,
            ..LOW
        },
    ];
    let mut bytes = vec![0; 160];
    let packed = PackedRows {
        rows: 2,
        bytes: 134,
    };
    assert_eq!(pack_rows(&rows, &mut bytes), Some(packed));
    assert_eq!(
        (bytes[base_at(TAIL)], bytes[width_at(TAIL)], bytes[133]),
        (5, 2, 0b1000)
    );
    (rows, bytes)
}

/// Each refusal by the altered byte that draws it, over the two-row payload of [`pair`]. Every case leaves the
/// caller's rows as they were. The `Encoding` cases decode to valid rows: the first two to the pair itself
/// under a base of 4 with fields 1 and 3, and under a width of 3, and the third to a second full row that
/// continues the first, so only the comparison with `pack_rows`'s own bytes refuses them.
#[test]
fn unpack_refuses_each_alteration_of_a_payload_by_its_class() {
    let (rows, bytes) = pair();
    let flags = DIRECTORY;
    let alter = |edit: Edit<'_>| {
        let mut altered = bytes.clone();
        edit(&mut altered);
        let mut unpacked = vec![HIGH];
        let outcome = unpack_rows(&altered, &mut unpacked);
        (outcome, unpacked)
    };
    let set = |at: usize, value: u8| move |bytes: &mut Vec<u8>| bytes[at] = value;
    assert_eq!(alter(&|_| ()), (Ok(2), vec![HIGH, rows[0], rows[1]]));
    let cases: [(&str, Edit<'_>, RowsMalformed); 18] = [
        (
            "ends inside the directory",
            &|b| b.truncate(DIRECTORY - 1),
            RowsMalformed::Short,
        ),
        (
            "ends inside the last column",
            &|b| b.truncate(133),
            RowsMalformed::Short,
        ),
        ("no row", &set(0, 0), RowsMalformed::Directory),
        ("no full row", &set(2, 0), RowsMalformed::Directory),
        (
            "three full rows of two",
            &set(2, 3),
            RowsMalformed::Directory,
        ),
        (
            "a tail width of 17 bits",
            &set(width_at(TAIL), 17),
            RowsMalformed::Directory,
        ),
        (
            "a start base of 38 bits",
            &set(base_at(START) + 4, 0x20),
            RowsMalformed::Directory,
        ),
        (
            "a first row that continues",
            &set(flags, 0b10),
            RowsMalformed::Layout,
        ),
        (
            "one full row flagged of two",
            &set(flags, 0b01),
            RowsMalformed::Layout,
        ),
        (
            "a flag behind the last row",
            &set(flags, 0b111),
            RowsMalformed::Layout,
        ),
        (
            "the second row's flag moved behind the last row",
            &set(flags, 0b101),
            RowsMalformed::Layout,
        ),
        (
            "a set bit of column padding",
            &set(133, 0b1_1000),
            RowsMalformed::Layout,
        ),
        (
            "a set byte behind the payload",
            &set(159, 1),
            RowsMalformed::Layout,
        ),
        (
            "an extent count of zero",
            &set(base_at(COUNT), 0),
            RowsMalformed::Row,
        ),
        (
            "an index at the count",
            &set(base_at(INDEX), 1),
            RowsMalformed::Row,
        ),
        (
            "a base below the smallest tail",
            &|b| (b[base_at(TAIL)], b[133]) = (4, 0b1101),
            RowsMalformed::Encoding,
        ),
        (
            "a width above the widest tail field",
            &|b| (b[width_at(TAIL)], b[133]) = (3, 0b1_0000),
            RowsMalformed::Encoding,
        ),
        (
            "a tail past the column's largest value",
            &|b| b[base_at(TAIL)..width_at(TAIL)].fill(0xff),
            RowsMalformed::Row,
        ),
    ];
    for (label, edit, refusal) in cases {
        assert_eq!(alter(edit), (Err(refusal), vec![HIGH]), "{label}");
    }
    // The second row as a full row of the first row's key and fields at index 1 of 2: the keys match, the tail
    // column loses its width, and the index column's two one-bit fields take the byte the tail column held.
    let continued = |bytes: &mut Vec<u8>| {
        bytes.copy_within(flags + 1..flags + 33, flags + 33);
        (bytes[width_at(TAIL)], bytes[width_at(INDEX)]) = (0, 1);
        (bytes[base_at(COUNT)], bytes[133]) = (2, 0b10);
    };
    assert_eq!(
        alter(&continued),
        (Err(RowsMalformed::Encoding), vec![HIGH])
    );
    let entry = [
        RowFields {
            count: 2,
            ..rows[0]
        },
        RowFields {
            index: 1,
            count: 2,
            ..rows[0]
        },
    ];
    let mut packed = vec![0; 160];
    assert_eq!(
        pack_rows(&entry, &mut packed).map(|packed| packed.bytes),
        Some(101)
    );
    let mut unpacked = Vec::new();
    assert_eq!(unpack_rows(&packed, &mut unpacked), Ok(2));
    assert_eq!(unpacked, entry);
    // Three rows, the second a continuation: with the first row's flag moved to the second, the flags still
    // count two full rows, and only the first row's own flag refuses the bytes.
    let third = RowFields {
        key: [9; 32],
        ..LOW
    };
    let mut packed = vec![0; 200];
    let taken = pack_rows(&[entry[0], entry[1], third], &mut packed).map(|packed| packed.rows);
    assert_eq!((taken, packed[flags]), (Some(3), 0b101));
    packed[flags] = 0b110;
    let mut unpacked = vec![HIGH];
    assert_eq!(
        unpack_rows(&packed, &mut unpacked),
        Err(RowsMalformed::Layout)
    );
    assert_eq!(unpacked, [HIGH]);
}
