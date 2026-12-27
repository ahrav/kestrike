//! Extended Reservation Reports as arbitrary bytes: each Report is built as a valid answer of a successful command,
//! given up to four changes, in some seeds a cut and in some a short entry array, and then read through the parser
//! the attach and the restart read it with.
//!
//! [`parse_extended_report`] returns what a reading of the bytes at the NVMe offsets returns, with its refusals in
//! the parser's order, and the rows of an accepted Report in key order. The case counts the outcomes it reached
//! and asserts that it reached every one it names.

use super::super::seeded::SplitMix64;
use super::reservation::{ReportError, ReservationLimits, parse_extended_report};
use crate::failover::evidence::{Pair, Registrant, ReservationType};
use crate::failover::identity::{Exhid, IdentityError, Key};

const REPORT_SEEDS: u64 = 4096;

/// A Report row as its NVMe offsets hold it: key, EXHID, controller ID and the holder bit.
type Row = (Key, [u8; 16], u16, bool);

/// The Report `bytes` hold for a registrant bound `bound` and `room` entries, read at the NVMe offsets alone: the
/// header's length and count, the rows' length, the entry room and the type, then each row's key and EXHID in row
/// order, then a key under two EXHIDs.
fn reading(
    bytes: &[u8],
    bound: u32,
    room: usize,
) -> Result<(ReservationType, u32, Vec<Row>), ReportError> {
    if bytes.len() < 64 {
        return Err(ReportError::Truncated);
    }
    let regctl = u32::from(u16::from_le_bytes([bytes[5], bytes[6]]));
    if regctl > bound {
        return Err(ReportError::Inconclusive { regctl });
    }
    let count = regctl as usize;
    if bytes.len() < 64 + 64 * count {
        return Err(ReportError::Truncated);
    }
    if room < count {
        return Err(ReportError::OutputShort);
    }
    let rtype = match bytes[4] {
        0 => ReservationType::None,
        2 => ReservationType::ExclusiveAccess,
        value => return Err(ReportError::ReservationType(value)),
    };
    let mut rows = Vec::with_capacity(count);
    for row in bytes[64..64 + 64 * count].as_chunks::<64>().0 {
        let raw = u64::from_le_bytes(row[8..16].try_into().expect("eight key bytes"));
        let key = Key::decode(raw).map_err(ReportError::Identity)?;
        let exhid: [u8; 16] = row[16..32].try_into().expect("sixteen EXHID bytes");
        if exhid == [0; 16] {
            return Err(ReportError::Identity(IdentityError::ExhidZero));
        }
        rows.push((
            key,
            exhid,
            u16::from_le_bytes([row[0], row[1]]),
            row[2] & 1 == 1,
        ));
    }
    rows.sort_unstable();
    if rows
        .windows(2)
        .any(|pair| pair[0].0 == pair[1].0 && pair[0].1 != pair[1].1)
    {
        return Err(ReportError::DuplicateKey);
    }
    Ok((rtype, regctl, rows))
}

/// A valid Report of up to `bound` rows in the `64 * (bound + 2)` bytes the limits allocate: distinct keys of
/// distinct epochs, distinct EXHIDs, one holder under Exclusive Access, and no reservation when it lists no row.
fn report(rng: &mut SplitMix64, bound: u32) -> Vec<u8> {
    let rows = rng.below(u64::from(bound) + 1) as usize;
    let mut bytes = vec![0; 64 * (bound as usize + 2)];
    bytes[4] = if rows == 0 { 0 } else { 2 };
    bytes[5..7].copy_from_slice(&(rows as u16).to_le_bytes());
    let holder = rng.below((rows as u64).max(1)) as usize;
    for at in 0..rows {
        let row = &mut bytes[64 + 64 * at..128 + 64 * at];
        row[0..2].copy_from_slice(&(at as u16 + 1).to_le_bytes());
        row[2] = u8::from(at == holder);
        let key = (u64::from(at as u32 + 1) << 32) | (rng.below(0xffff_fffe) + 1);
        row[8..16].copy_from_slice(&key.to_le_bytes());
        row[16..32].fill(at as u8 + 1);
    }
    bytes
}

/// The start of a random one of the `bound + 1` rows a Report of `bound` allocates.
fn row(rng: &mut SplitMix64, bound: u32) -> usize {
    64 + 64 * rng.below(u64::from(bound) + 1) as usize
}

/// One change to a Report: a header byte, a row field's byte, any byte, a key copied between rows, an epoch or
/// incarnation outside its codec, a zero EXHID, or two rows swapped.
fn change(rng: &mut SplitMix64, bytes: &mut [u8], bound: u32) {
    match rng.below(8) {
        0 => {
            let at = [4usize, 5, 6][rng.below(3) as usize];
            bytes[at] = rng.next_u64() as u8;
        }
        1 | 2 => {
            let field = [0usize, 1, 2, 8, 11, 12, 15, 16, 31][rng.below(9) as usize];
            let at = row(rng, bound) + field;
            bytes[at] = rng.next_u64() as u8;
        }
        3 => {
            let at = rng.below(bytes.len() as u64) as usize;
            bytes[at] = rng.next_u64() as u8;
        }
        4 => {
            let (from, to) = (row(rng, bound), row(rng, bound));
            bytes.copy_within(from + 8..from + 16, to + 8);
        }
        5 => {
            let at = row(rng, bound);
            match rng.below(2) {
                0 => bytes[at + 12..at + 16].fill(0),
                _ => bytes[at + 8..at + 12].fill(0xff),
            }
        }
        6 => {
            let at = row(rng, bound);
            bytes[at + 16..at + 32].fill(0);
        }
        _ => {
            let (a, b) = (row(rng, bound), row(rng, bound));
            if a != b {
                let (low, high) = (a.min(b), a.max(b));
                let (head, tail) = bytes.split_at_mut(high);
                head[low..low + 64].swap_with_slice(&mut tail[..64]);
            }
        }
    }
}

fn blank() -> Registrant {
    Registrant {
        cntlid: 0,
        holder: false,
        pair: Pair {
            exhid: Exhid::new([0xee; 16]).expect("a nonzero EXHID"),
            key: Key::decode((1 << 32) | 1).expect("a key of epoch 1"),
        },
    }
}

/// Valid Reports under up to four changes parse to exactly [`reading`]'s result: the same refusal, or the same
/// type, count and rows, with the parser's rows in key order and its clock sample kept. An eighth of the seeds
/// cut the bytes, and an eighth, drawn apart from the cut, pass an entry array of 0 to `bound + 1` entries. The
/// sweep reaches an accepted Report and each of the parser's six refusals.
#[test]
fn every_report_answer_parses_as_its_bytes_read_or_refuses_in_order() {
    let mut reached = [0usize; 7];
    for seed in 0..REPORT_SEEDS {
        let mut rng = SplitMix64::new(0x5e5e_0000 + seed);
        let bound = 1 + rng.below(4) as u32;
        let mut bytes = report(&mut rng, bound);
        for _ in 0..rng.below(5) {
            change(&mut rng, &mut bytes, bound);
        }
        if rng.below(8) == 0 {
            bytes.truncate(rng.below(bytes.len() as u64 + 1) as usize);
        }
        let room = match rng.below(8) {
            0 => rng.below(u64::from(bound) + 2) as usize,
            _ => bound as usize + 1,
        };
        let limits = ReservationLimits::new(bound, 2, 1, 1).expect("valid limits");
        let mut entries = vec![blank(); room];
        let parsed = parse_extended_report(&bytes, limits, seed, &mut entries).map(|report| {
            assert!(
                report
                    .entries
                    .windows(2)
                    .all(|pair| pair[0].pair.key <= pair[1].pair.key),
                "seed {seed}: rows out of key order"
            );
            assert_eq!(report.submitted_at, seed);
            let mut rows: Vec<Row> = (report.entries.iter())
                .map(|entry| {
                    let pair = entry.pair;
                    (pair.key, pair.exhid.bytes(), entry.cntlid, entry.holder)
                })
                .collect();
            rows.sort_unstable();
            (report.rtype, report.regctl, rows)
        });
        let expected = reading(&bytes, bound, room);
        assert_eq!(parsed, expected, "seed {seed}");
        reached[match expected {
            Ok(_) => 0,
            Err(ReportError::Truncated) => 1,
            Err(ReportError::Inconclusive { .. }) => 2,
            Err(ReportError::OutputShort) => 3,
            Err(ReportError::ReservationType(_)) => 4,
            Err(ReportError::Identity(_)) => 5,
            Err(ReportError::DuplicateKey) => 6,
            Err(other) => panic!("seed {seed}: the reading never returns {other:?}"),
        }] += 1;
    }
    assert!(reached.iter().all(|&count| count > 0), "{reached:?}");
}
