//! The dense delta records' cases: a history reads back as `delta`'s layout reads it, a block reads alone, a body
//! has one code, and a block ends the records that its bytes worked by hand give.

use super::capture::CaptureEntry;
use super::delta::{Cause, Identity, Record, identity_of};
use super::delta_dense::*;
use super::delta_tests::{packed as packed_by_delta, unpacked};
use crate::storage::seeded::SplitMix64;

const SESSION: u64 = 3 << 32 | 2;

/// A value of at most 64 bits whose width is drawn first, so small and large values both occur.
fn wide(draw: &mut SplitMix64) -> u64 {
    draw.next_u64() >> draw.below(64)
}

fn key(draw: &mut SplitMix64) -> [u8; 32] {
    let mut key = [0; 32];
    for word in key.as_chunks_mut::<8>().0 {
        word.copy_from_slice(&draw.next_u64().to_le_bytes());
    }
    key
}

/// The locator bits of `len` units from `start` whose record fills `tail` sectors of its last unit.
fn extent(start: u64, tail: u64, len: u64) -> u64 {
    len << 40 | tail << 37 | start
}

/// An identity as a writer names one: any slot and incarnation of 32 bits, the block's session or another, any
/// version.
fn identity(draw: &mut SplitMix64) -> Identity {
    let session = [SESSION, SESSION, SESSION - 2, 1 << 32 | 1, wide(draw)][draw.below(5) as usize];
    Identity {
        key: key(draw),
        allocation: (wide(draw) & 0xFFFF_FFFF) << 32 | wide(draw) & 0xFFFF_FFFF,
        session,
        version: wide(draw),
    }
}

/// A shaped entry: one extent as a rule and up to `most` at times, laid in rising or in falling order, with every
/// form of the expiry pair, the absent one and the two of one zero half among them.
fn entry(draw: &mut SplitMix64, most: u64) -> CaptureEntry {
    let named = identity(draw);
    let count = match draw.below(8) {
        0 => 1 + draw.below(most),
        1 => 1 + draw.below(4),
        _ => 1,
    };
    let mut at = draw.below(1 << 20);
    let mut extents: Vec<u64> = (0..count)
        .map(|_| {
            let len = [1, 1, 1, 2, 64, 1 + draw.below(64)][draw.below(6) as usize];
            let start = at + [0, 0, 1, draw.below(1 << 12)][draw.below(4) as usize];
            at = start + len;
            extent(start, draw.below(8), len)
        })
        .collect();
    if draw.below(4) == 0 {
        extents.reverse();
    }
    let (deadline_ns, lifetime_ms) = match draw.below(6) {
        0 => (0, 0),
        1 => (wide(draw), 0),
        2 => (0, wide(draw) as u32),
        3 => (wide(draw), wide(draw) as u32),
        _ => (
            1_700_000_000_000_000_000 + draw.below(1 << 36),
            60_000 - draw.below(100) as u32,
        ),
    };
    CaptureEntry {
        key: named.key,
        allocation: named.allocation,
        session: if draw.below(8) == 0 {
            named.session
        } else {
            SESSION
        },
        version: named.version,
        deadline_ns,
        lifetime_ms,
        tail: [0, 1140, 1140, draw.below(4096) as u16][draw.below(4) as usize],
        extents,
    }
}

fn record(draw: &mut SplitMix64, most: u64) -> Record {
    let cause = [Cause::Evict, Cause::Invalidate, Cause::Expire][draw.below(3) as usize];
    match draw.below(4) {
        0 => Record::Insert(entry(draw, most)),
        1 => Record::Remove {
            identity: identity(draw),
            cause,
        },
        // A PUT over a resident key: the removed identity is the incumbent of the new entry's key.
        2 => {
            let new = entry(draw, most);
            let old = Identity {
                allocation: new.allocation ^ draw.below(2) << 32 ^ draw.below(3),
                version: new.version.wrapping_sub(draw.below(2)),
                ..identity_of(&new)
            };
            Record::Replace { old, cause, new }
        }
        _ => Record::Replace {
            old: identity(draw),
            cause,
            new: entry(draw, most),
        },
    }
}

/// The payloads of `records` from sequence `first`, with a seal behind each record `seal` names.
fn packed(
    room: usize,
    first: u64,
    records: &[Record],
    seal: impl Fn(usize) -> bool,
) -> Vec<Vec<u8>> {
    let mut packer = Packer::new(room, SESSION);
    for (at, record) in records.iter().enumerate() {
        packer
            .push(first + at as u64, record)
            .expect("a shaped record is pushed");
        if seal(at) {
            packer.seal();
        }
    }
    packer.seal();
    packer.sealed
}

fn read(payloads: &[Vec<u8>]) -> Option<Vec<(u64, Option<Record>)>> {
    let (mut reader, mut read) = (Reader::new(SESSION), Vec::new());
    for payload in payloads {
        reader.block(payload, &mut read)?;
    }
    Some(read)
}

fn body(record: &Record, ctx: &mut Context) -> (u8, Vec<u8>) {
    let mut body = Vec::new();
    let kind = encode(record, ctx, &mut body).expect("a shaped record has a body");
    (kind, body)
}

/// LOSSLESS: every record of a history reads back as it was written, with its sequence, at rooms from 24 bytes,
/// where every record passes many blocks, to a delta block's 3,980, under seals at drawn records; and where the
/// history starts at sequence 0, `delta`'s own packer, block decode and assembler read the same records.
///
/// Rejects: a context that a record of several parts moves, a difference taken without wrapping, a prediction that
/// the writer and the reader update at different fields, and a part count or a length that the head cuts short.
#[test]
fn a_generated_history_reads_back_as_it_was_written_and_as_delta_s_layout_reads_it() {
    for seed in 0..3_000 {
        let mut draw = SplitMix64::new(seed);
        let room = [24, 40, 64, 200, 464, 3_868, 3_980][draw.below(7) as usize];
        let most = [8, 120, 2_115][draw.below(3) as usize];
        let first = if seed % 4 == 0 {
            0
        } else {
            wide(&mut draw) >> 1
        };
        let records: Vec<Record> = (0..1 + draw.below(40))
            .map(|_| record(&mut draw, most))
            .collect();
        let odds = 1 + draw.below(6);
        let seals: Vec<bool> = records.iter().map(|_| draw.below(odds) == 0).collect();
        let payloads = packed(room, first, &records, |at| seals[at]);
        assert!(
            payloads.iter().all(|payload| payload.len() == room),
            "seed {seed}: a payload fills its room"
        );
        let written: Vec<_> = (first..).zip(records.iter().cloned().map(Some)).collect();
        let read = read(&payloads);
        assert_eq!(read.as_ref(), Some(&written), "seed {seed} at room {room}");
        if first == 0 {
            let by_delta = unpacked(0, &packed_by_delta(0, &records));
            let by_delta: Vec<_> = by_delta
                .into_iter()
                .map(|(seq, record)| (seq, Some(record)))
                .collect();
            assert_eq!(
                read,
                Some(by_delta),
                "seed {seed}: both layouts read one history"
            );
        }
    }
}

/// The bytes of an INSERT and of the PUT over it, worked by hand from the module's layout: the first takes 40
/// bytes where `delta`'s body takes 80, the second 48 where it takes 137.
#[test]
fn an_insert_and_the_put_over_it_take_the_bytes_worked_from_their_fields() {
    let key = [0x11; 32];
    let first = CaptureEntry {
        key,
        allocation: 0x33c << 32 | 1,
        session: SESSION,
        version: 0,
        deadline_ns: 0,
        lifetime_ms: 0,
        tail: 1_140,
        extents: vec![extent(5, 3, 1)],
    };
    let second = CaptureEntry {
        allocation: 0x33d << 32 | 1,
        version: 1,
        deadline_ns: 61_000_000_000,
        lifetime_ms: 59_960,
        extents: vec![extent(6, 3, 1)],
        ..first.clone()
    };
    let put = Record::Replace {
        old: identity_of(&first),
        cause: Cause::Evict,
        new: second,
    };
    let (by_delta, put_by_delta) = (Record::Insert(first.clone()).body(), put.body());
    assert_eq!(by_delta.map(|(_, body)| body.len()), Some(80));
    assert_eq!(put_by_delta.map(|(_, body)| body.len()), Some(137));
    let mut ctx = Context::of(SESSION);
    // The flags state a tail alone. Slot 0x33c is the zigzag 1,656, incarnation 1 the zigzag 2, the tail 1,140,
    // and the extent `zigzag(5) << 4 | 3 << 1`, 166: a start five units past the first prediction, three sectors.
    let mut worked = vec![0x10];
    worked.extend_from_slice(&key);
    worked.extend_from_slice(&[0xF8, 0x0C, 0x02, 0xF4, 0x08, 0xA6, 0x01]);
    assert_eq!(body(&Record::Insert(first), &mut ctx), (INSERT, worked));
    // The removed half: Evict, the session and the version as predicted, the slot and the incarnation unmoved.
    // The inserted half: a version, an expiry, a lifetime and the removed key, 0x4E; the next slot; the same
    // incarnation; the version one up; the lifetime 59,960 as the zigzag 119,920; the birth 1,040,000,000 ns as
    // the zigzag 2,080,000,000; the tail as predicted; and the extent at its predicted start, three sectors, 6.
    let mut worked = vec![0x00];
    worked.extend_from_slice(&key);
    worked.extend_from_slice(&[0x00, 0x00]);
    worked.extend_from_slice(&[0x4E, 0x02, 0x00, 0x02, 0xF0, 0xA8, 0x07]);
    worked.extend_from_slice(&[0x80, 0x90, 0xE9, 0xDF, 0x07, 0x06]);
    assert_eq!(body(&put, &mut ctx), (REPLACE, worked));
}

/// BLOCK-ALONE: each record of one part decodes from its block's bytes and the session alone, at rooms where
/// records of several parts end in the middle of blocks.
///
/// Rejects: a packer that keeps its context across a seal, and one that moves the context for a record of several
/// parts, whose last part opens a block that other records share.
#[test]
fn a_record_of_one_part_reads_from_its_block_alone() {
    for seed in 0..400 {
        let mut draw = SplitMix64::new(seed ^ 0xB10C);
        let room = [64, 200, 464, 3_980][draw.below(4) as usize];
        let records: Vec<Record> = (0..30).map(|_| record(&mut draw, 60)).collect();
        let (mut whole, mut several) = (0, 0);
        for payload in packed(room, 7, &records, |at| at % 5 == 4) {
            let mut ctx = Context::of(SESSION);
            for part in parts(&payload).expect("a sealed payload is a part stream") {
                several += usize::from(part.count > 1 && part.index + 1 == part.count);
                if part.count == 1 {
                    let written = &records[(part.seq - 7) as usize];
                    assert_eq!(
                        decode(part.kind, part.body, &mut ctx).as_ref(),
                        Some(written),
                        "seed {seed}"
                    );
                    whole += 1;
                }
            }
        }
        assert_eq!(
            whole + several,
            records.len(),
            "seed {seed}: every record ends in one block"
        );
    }
}

/// FAILED-BODY-ENDS-BLOCK: a body that fails ends its block's reading, each body behind it in the block reads
/// `None`, and the next block reads from its start.
///
/// Rejects: a reader that decodes on behind the failure, which reads the third remove here as another identity,
/// since its slot is coded against the second's.
#[test]
fn a_body_that_fails_ends_its_block_s_reading_and_the_next_block_reads() {
    let remove = |slot: u64| Record::Remove {
        identity: Identity {
            key: [slot as u8; 32],
            allocation: slot << 32 | 1,
            session: SESSION,
            version: 0,
        },
        cause: Cause::Expire,
    };
    let records = [remove(10), remove(20), remove(30), remove(40)];
    let mut payloads = packed(3_980, 0, &records, |at| at == 2);
    let second = parts(&payloads[0]).expect("a part stream")[1].body.as_ptr() as usize;
    let at = second - payloads[0].as_ptr() as usize;
    // A reserved bit in the second body's flags: the part stream stands and the body fails.
    payloads[0][at] |= 0x80;
    let read = read(&payloads).expect("both blocks are part streams");
    let expected = vec![
        (0, Some(remove(10))),
        (1, None),
        (2, None),
        (3, Some(remove(40))),
    ];
    assert_eq!(read, expected);
}

/// ONE-CODE: under one context a record's body is the one body that decodes to it. Every proper prefix of a body,
/// the body with a byte behind it, and the body with any one bit turned either fails or reads as another record.
///
/// Rejects: a reserved bit that the decode passes over, a slot or an incarnation past 32 bits that the decode folds
/// into the allocation, and a body that the decode takes short of its end or past it.
#[test]
fn no_second_body_decodes_to_a_record_under_its_context() {
    for seed in 0..600 {
        let mut draw = SplitMix64::new(seed ^ 0x0C0DE);
        let mut ctx = Context::of(SESSION);
        for _ in 0..draw.below(4) {
            body(&record(&mut draw, 4), &mut ctx);
        }
        let written = record(&mut draw, 12);
        let (kind, coded) = body(&written, &mut { ctx });
        assert_eq!(
            decode(kind, &coded, &mut { ctx }),
            Some(written.clone()),
            "seed {seed}"
        );
        for cut in 0..coded.len() {
            assert_eq!(
                decode(kind, &coded[..cut], &mut { ctx }),
                None,
                "seed {seed}: a prefix of {cut} bytes"
            );
        }
        let mut longer = coded.clone();
        longer.push(draw.next_u64() as u8);
        assert_eq!(
            decode(kind, &longer, &mut { ctx }),
            None,
            "seed {seed}: a byte behind the body"
        );
        for at in 0..coded.len() {
            for bit in 0..8 {
                let mut other = coded.clone();
                other[at] ^= 1 << bit;
                let read = decode(kind, &other, &mut { ctx });
                assert_ne!(
                    read,
                    Some(written.clone()),
                    "seed {seed}: byte {at} with bit {bit} turned"
                );
            }
        }
    }
}

/// ONE-CODE, by the second bodies that turning one bit does not reach: each states a value that equals its
/// prediction, or writes a number with a zero last group, and is refused, where the body beside it decodes.
///
/// Rejects: a varint read that admits a zero last group, a flag whose stated difference or value may equal its
/// prediction, an expiry stated for the absent pair, and a written key that may equal the removed one.
#[test]
fn a_body_that_states_what_its_prediction_gives_is_refused() {
    let key = [0x22; 32];
    let entry = CaptureEntry {
        key,
        allocation: 1 << 32 | 1,
        session: SESSION,
        extents: vec![extent(0, 0, 1)],
        ..CaptureEntry::default()
    };
    let put = Record::Replace {
        old: identity_of(&entry),
        cause: Cause::Evict,
        new: CaptureEntry {
            allocation: 2 << 32 | 1,
            ..entry.clone()
        },
    };
    // The flags, the key, then `behind`: an insert's slot and incarnation, one each as the zigzag 2, and its extent.
    let coded = |flags: u8, behind: &[u8]| [&[flags][..], &key, behind].concat();
    let fresh = || Context::of(SESSION);
    let insert = Record::Insert(entry);
    assert_eq!(
        body(&insert, &mut fresh()),
        (INSERT, coded(0x00, &[2, 2, 0]))
    );
    let refused =
        |flags: u8, behind: &[u8]| decode(INSERT, &coded(flags, behind), &mut fresh()).is_none();
    assert!(
        refused(0x01, &[2, 2, 0, 0]),
        "a session that differs by nothing"
    );
    assert!(
        refused(0x02, &[2, 2, 0, 0]),
        "a version that differs by nothing"
    );
    assert!(refused(0x04, &[2, 2, 0, 0]), "an expiry of the absent pair");
    assert!(
        !refused(0x04, &[2, 2, 2, 0]),
        "premise: a birth of one nanosecond is an expiry"
    );
    assert!(
        refused(0x0C, &[2, 2, 0, 2, 0]),
        "a lifetime that differs by nothing"
    );
    assert!(refused(0x08, &[2, 2, 0]), "a lifetime with no expiry");
    assert!(refused(0x10, &[2, 2, 0, 0]), "a tail as predicted");
    assert!(refused(0x20, &[2, 2, 1, 0]), "a count of one");
    assert!(
        refused(0x00, &[2, 2, 1, 1]),
        "an extent's length as predicted"
    );
    assert!(
        !refused(0x00, &[2, 2, 1, 2]),
        "premise: a length of two units is stated"
    );
    assert!(
        refused(0x00, &[0x82, 0, 2, 0]),
        "a slot with a zero last group"
    );
    // The start `1 << 37` as `zigzag << 4`, bit 42 of the varint: its bits would lie in the locator's tail.
    let past = [2, 2, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 1];
    assert!(refused(0x00, &past), "an extent's start past 37 bits");
    assert_eq!(
        decode(INSERT, &[0x40, 2, 2, 0], &mut fresh()),
        None,
        "a removed key with no removed half"
    );
    // A PUT over the key: the removed half, then flags that name the removed key, the next slot and an extent
    // at its predicted start.
    let removed = coded(0x00, &[2, 2]);
    let same = [&removed[..], &[0x40, 2, 0, 0]].concat();
    assert_eq!(body(&put, &mut fresh()), (REPLACE, same));
    let written = [&removed[..], &[0x00], &key, &[2, 0, 0]].concat();
    assert_eq!(
        decode(REPLACE, &written, &mut fresh()),
        None,
        "a written key that is the removed one"
    );
}

/// What a payload must hold to be a part stream: each damage below is refused where the sealed payload reads.
///
/// Rejects: a reader that takes a kind of zero, a reserved head bit, an empty body, a byte behind the last part, a
/// part count past the parts, a body past the payload, or a part of a record of several in the middle of a block.
#[test]
fn a_payload_that_no_packer_seals_is_no_part_stream() {
    let mut draw = SplitMix64::new(6);
    let records: Vec<Record> = (0..3).map(|_| record(&mut draw, 1)).collect();
    let sealed = packed(3_980, 9, &records, |_| false).remove(0);
    let stream = parts(&sealed).expect("the sealed payload is a part stream");
    let places: Vec<_> = stream
        .iter()
        .map(|part| (part.seq, part.index, part.count))
        .collect();
    assert_eq!(places, [(9, 0, 1), (10, 0, 1), (11, 0, 1)]);
    let head = |at: usize| stream[at].body.as_ptr() as usize - sealed.as_ptr() as usize - HEAD;
    let end = head(2) + HEAD + stream[2].body.len();
    let damaged = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut payload = sealed.clone();
        change(&mut payload);
        parts(&payload).is_none()
    };
    assert!(damaged(&|payload| payload[head(1)] &= !3), "a kind of zero");
    assert!(
        damaged(&|payload| payload[head(1)] |= 8),
        "the reserved bit"
    );
    assert!(
        damaged(&|payload| payload[head(2)..head(2) + HEAD].copy_from_slice(&1_u16.to_le_bytes())),
        "no body"
    );
    assert!(
        damaged(&|payload| payload[end] = 1),
        "a byte behind the last part"
    );
    // Payload byte 8 holds the part count.
    assert!(
        damaged(&|payload| payload[8] += 1),
        "a count past the parts"
    );
    assert!(
        damaged(&|payload| payload[head(2) + 1] = 0xFF),
        "a body past the payload"
    );
    assert!(
        damaged(&|payload| payload[head(1)] |= 4),
        "a wide part in the middle of a block"
    );
    // The second part restated as the last of two parts of one record: a wide head over a body four bytes shorter,
    // then the index 1 and the count 2.
    let last_of_two = |payload: &mut Vec<u8>| {
        let word = u16::from(stream[1].kind) | 4 | (stream[1].body.len() as u16 - 4) << 4;
        payload[head(1)..head(1) + HEAD].copy_from_slice(&word.to_le_bytes());
        payload[head(1) + HEAD..head(1) + HEAD + 4].copy_from_slice(&[1, 0, 2, 0]);
    };
    assert!(
        damaged(&last_of_two),
        "a part behind its record's first in the middle of a block"
    );
    assert!(
        damaged(&|payload| payload.truncate(PARTS_AT - 1)),
        "a payload short of its prefix"
    );
    // A first part of several that ends short of its block's end, and a block whose first part continues a record
    // the reader has yet to open.
    let passing = packed(64, 0, &[put_over(0)], |_| false);
    assert!(passing.len() > 1 && parts(&passing[0]).is_some());
    let mut short = passing[0].clone();
    short.push(0);
    assert_eq!(
        parts(&short),
        None,
        "a first part that does not fill its block"
    );
    // The first block's one part is the first of two and fills it: its index, behind its head, restated as its
    // count.
    let mut beyond = passing[0].clone();
    beyond[PARTS_AT + HEAD] = 2;
    assert_eq!(parts(&beyond), None, "an index at its record's count");
    assert_eq!(
        Reader::new(SESSION).block(&passing[1], &mut Vec::new()),
        None,
        "a part of an unseen record"
    );
    let (mut reader, mut read) = (Reader::new(SESSION), Vec::new());
    reader
        .block(&passing[0], &mut read)
        .expect("the first part opens its record");
    assert_eq!(
        reader.block(&sealed, &mut read),
        None,
        "a block that leaves the open record"
    );
    assert_eq!(read, []);
}

/// PUTs over resident keys as an owner's plan writes them: the incumbent's identity and the new entry of the same
/// key in the next slot, one version up, with a lifetime, a tail and one unit at the next start. The slots of
/// successive PUTs lie 599,900 apart, so each slot difference takes three bytes, as a slot drawn from a table of a
/// million does.
fn put_over(at: u64) -> Record {
    let slot = [100, 600_000][(at % 2) as usize] + at;
    let new = CaptureEntry {
        key: [at as u8; 32],
        allocation: (slot + 1) << 32 | 1,
        session: SESSION,
        version: 8,
        deadline_ns: 1_700_000_060_000_000_000,
        lifetime_ms: 60_000,
        tail: 1_140,
        extents: vec![extent(at, 3, 1)],
    };
    let old = Identity {
        allocation: slot << 32 | 1,
        version: 7,
        ..identity_of(&new)
    };
    Record::Replace {
        old,
        cause: Cause::Evict,
        new,
    }
}

/// The records whose one part lies in the first block of `records` pushed in order, and the records that
/// `delta`'s packer ends in its first block.
fn ended_in_first(records: impl Iterator<Item = Record> + Clone) -> (usize, usize) {
    let mut packer = Packer::new(3_980, SESSION);
    for (seq, record) in records.clone().enumerate() {
        packer
            .push(seq as u64, &record)
            .expect("a shaped record is pushed");
    }
    packer.seal();
    let first = parts(&packer.sealed[0]).expect("a sealed payload is a part stream");
    let mut by_delta = super::delta::Packer::default();
    let ended = records.enumerate().take_while(|(seq, record)| {
        let (kind, body) = record.body().expect("a shaped record has a body");
        let write = crate::storage::device::BlockWrite::Atomic;
        let planned = super::delta::Packer::plan(write, by_delta.open.len(), body.len());
        let whole = by_delta.sealed.is_empty() && planned.is_some_and(|(last, _)| last == 0);
        super::delta_tests::push(&mut by_delta, *seq as u64, (kind, &body));
        whole
    });
    (
        first.iter().filter(|part| part.count == 1).count(),
        ended.count(),
    )
}

/// A block of 3,980 payload bytes ends 86 PUTs over resident keys. `delta`'s layout ends 25: its record takes 153
/// bytes, 16 of a part header and 137 of a body, behind the ten bytes of the payload's prefix.
///
/// Worked: the first PUT takes 58 bytes, a head of 2, a removed half of 37 (flags, key, a slot of two bytes, an
/// incarnation, a version) and an inserted half of 19 (flags, slot, incarnation, version, a lifetime of three
/// bytes, a birth of nine, a tail of two, an extent). Each later PUT takes 46: a head of 2, a removed half of 38
/// with its slot of three bytes, and an inserted half of 6, since the lifetime, the tail and the extent's start
/// stand as predicted and the birth's difference is zero. `10 + 58 + 85 * 46 = 3,978`, so 86 end in the block.
#[test]
fn a_block_ends_86_puts_over_resident_keys_where_delta_s_layout_ends_25() {
    let mut ctx = Context::of(SESSION);
    let sizes: Vec<usize> = (0..3)
        .map(|at| HEAD + body(&put_over(at), &mut ctx).1.len())
        .collect();
    assert_eq!(sizes, [58, 46, 46]);
    assert_eq!(ended_in_first((0..200).map(put_over)), (86, 25));
}

/// A block can end 104 inserts, which is what a replay's bound has to count: an insert whose every field stands
/// as predicted takes 38 bytes, a head of 2, the flags, the key, a slot, an incarnation and an extent, and
/// `10 + 104 * 38 = 3,962`. `delta`'s layout ends 41, at 96 bytes an insert, and its replay bound charges a block's
/// payload bytes at that rate (`delta_replay::bytes`).
#[test]
fn a_block_can_end_104_inserts_where_delta_s_layout_ends_41() {
    let insert = |at: u64| {
        Record::Insert(CaptureEntry {
            key: [at as u8; 32],
            allocation: (at + 1) << 32,
            session: SESSION,
            extents: vec![extent(at, 0, 1)],
            ..CaptureEntry::default()
        })
    };
    assert_eq!(ended_in_first((0..200).map(insert)), (104, 41));
}
