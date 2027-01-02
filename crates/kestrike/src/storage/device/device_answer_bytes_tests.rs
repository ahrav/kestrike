//! Extended Reservation Reports as arbitrary bytes: each Report is built as a valid answer of a successful command,
//! given up to four changes, in some seeds a cut and in some a short entry array, and then read through the parser
//! the attach and the restart read it with.
//!
//! [`parse_extended_report`] returns what a reading of the bytes at the NVMe offsets returns, with its refusals in
//! the parser's order, and the rows of an accepted Report in key order. The case counts the outcomes it reached
//! and asserts that it reached every one it names.
//!
//! Identify answers as seeded pages: each answer is built from the fields of a valid answer of the EBS controller,
//! given up to four changes of a field, a transfer limit, the namespace's size or a page byte, and then derived
//! through [`PersistenceProfile::derive`]. The derivation returns what [`derivation`] returns for the same pages,
//! attach identity and transfer limits: the same refusal, or the same unit, granularity, source and boundaries.
//! That case counts its outcomes as well.

use super::super::seeded::SplitMix64;
use super::identify::AttachFacts;
use super::identify_bytes_tests::expected;
use super::identify_fixture::{EBS, Fields, SECTORS, edited, facts_sized};
use super::profile::{
    AtomicsRefusal, Boundary, DeriveRefusal, PersistenceProfile, ProfileRefusal, UnitSource,
};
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

const IDENTIFY_SEEDS: u64 = 2048;

/// What a derivation accepts: the unit and the granularity in blocks, the unit's source, and the standard and the
/// vendor boundary.
type Derived = (u64, u64, UnitSource, Option<Boundary>, Option<Boundary>);

/// What `facts` derive by a reading of their pages at the NVMe and EBS offsets, which [`expected`] gives for the
/// decoded fields: the eligibility refusals of whole pages, then the atomics refusals in the derivation's order,
/// then the accepted geometry. A unit is its granularity times a power of two where the granularity divides it
/// and the quotient is a power of two. A unit qualifies where one of the first 65,536 unit-length writes below
/// capacity that start on a multiple of the unit and of 4096 bytes has no instance of a boundary or of the
/// driver's stripe inside it.
fn derivation(facts: &AttachFacts) -> Result<Derived, DeriveRefusal> {
    let raw = facts.identify.raw();
    let (identity, limits) = (&facts.identity, facts.identify.transfer());
    let read = expected(raw.record().nsid, raw.controller(), raw.namespace())
        .map_err(|malformed| DeriveRefusal::Ineligible(ProfileRefusal::Malformed(malformed)))?;
    let sector = u64::from(read.sector_size);
    let described = (read.serial.as_str(), read.nsid, read.sector_size);
    if described
        != (
            identity.serial.as_str(),
            identity.nsid,
            identity.sector_size,
        )
        || read.sectors.checked_mul(sector) != Some(identity.capacity)
    {
        return Err(DeriveRefusal::Ineligible(ProfileRefusal::Mismatch));
    }
    if read.volatile_write_cache.present {
        return Err(DeriveRefusal::Ineligible(
            ProfileRefusal::VolatileWriteCache,
        ));
    }
    let refuse = |refusal| Err(DeriveRefusal::Atomics(refusal));
    let atomics = read.atomics;
    let standard = u64::from(match atomics.applies && atomics.nawupf != 0 {
        true => atomics.nawupf,
        false => read.awupf,
    }) + 1;
    // NTWPU, NTWPG and NTWPB at namespace bytes 640 to 647, which the EBS controller alone reports.
    let word = |at: usize| {
        u64::from(u16::from_le_bytes([
            raw.namespace()[at],
            raw.namespace()[at + 1],
        ]))
    };
    let ebs = read.vendor_id == 0x1d0f && read.model == "Amazon Elastic Block Store";
    let (ntwpu, ntwpg, ntwpb) = match ebs {
        true => (word(640) + 1, word(642) + 1, word(644) | word(646) << 16),
        false => (1, 1, 0),
    };
    let (unit, granularity, source) = match (standard > 1, ntwpu > 1) {
        (false, false) => (1, 1, UnitSource::OneBlock),
        (true, false) => (standard, 1, UnitSource::Standard),
        (false, true) => (ntwpu, ntwpg, UnitSource::Vendor),
        (true, true) if standard == ntwpu => (ntwpu, ntwpg, UnitSource::Both),
        (true, true) => {
            return refuse(AtomicsRefusal::UnitsDisagree {
                standard,
                vendor: ntwpu,
            });
        }
    };
    let line = |offset: u64, period: u64| Boundary { offset, period };
    let standard_boundary = (atomics.applies && atomics.nabspf != 0)
        .then(|| line(u64::from(atomics.nabo), u64::from(atomics.nabspf) + 1));
    let vendor_boundary = (ntwpb != 0).then(|| line(0, ntwpb + 1));
    if let Some(Boundary { offset, period }) = standard_boundary.filter(|b| b.offset >= b.period) {
        return refuse(AtomicsRefusal::BoundaryOffset { offset, period });
    }
    if 4096 % read.sector_size != 0 {
        return refuse(AtomicsRefusal::SectorSize {
            sector_size: read.sector_size,
        });
    }
    let unit_bytes = unit * sector;
    if unit_bytes > u64::from(limits.command) {
        return refuse(AtomicsRefusal::UnitExceedsCommand {
            unit_bytes,
            command: limits.command,
        });
    }
    if unit % granularity != 0 || !(unit / granularity).is_power_of_two() {
        return refuse(AtomicsRefusal::UnitNotGranularityPower { unit, granularity });
    }
    if limits.boundary != 0 && !limits.boundary.is_power_of_two() {
        return refuse(AtomicsRefusal::StripeNotPowerOfTwo {
            stripe: limits.boundary,
        });
    }
    let stripe = (limits.boundary != 0).then(|| line(0, u64::from(limits.boundary)));
    let lines = [standard_boundary, vendor_boundary, stripe];
    // A sector size that divides 4096 bytes puts a multiple of 4096 bytes among the unit's first eight multiples.
    let stride = (1..=8)
        .map(|times| times * unit_bytes)
        .find(|stride| stride % 4096 == 0)
        .expect("a multiple of the unit and of 4096 bytes");
    let clear = |start: u64| {
        lines.iter().flatten().all(|line| {
            let (offset, period) = (line.offset * sector, line.period * sector);
            let next = match start < offset {
                true => offset,
                false => offset + ((start - offset) / period + 1) * period,
            };
            next >= start + unit_bytes
        })
    };
    let mut starts = (0..1u64 << 16)
        .map(|probe| probe * stride)
        .take_while(|start| start + unit_bytes <= identity.capacity);
    if !starts.any(clear) {
        return refuse(AtomicsRefusal::NoQualifyingRange);
    }
    Ok((
        unit,
        granularity,
        source,
        standard_boundary,
        vendor_boundary,
    ))
}

/// The fields of a valid Identify answer of the EBS controller: a unit of one to 32 blocks of 512 or 4096 bytes
/// at a granularity that divides it by a power of two, reported by the vendor fields and, in half the answers, by
/// NAWUPF as well, with both boundaries at offset 0 and a period of the unit's length or twice it.
fn identify_fields(rng: &mut SplitMix64) -> Fields {
    let unit = rng.below(6) as u16;
    let granularity = rng.below(u64::from(unit) + 1) as u16;
    let period = (1u16 << unit) << rng.below(2);
    Fields {
        nsfeat: (rng.below(2) as u8) << 1 | (rng.below(2) as u8) << 6,
        lbads: [9, 12][rng.below(2) as usize],
        nawupf: (1 << unit) - 1,
        nabspf: period - 1,
        vendor: Some((
            (1 << unit) - 1,
            (1 << granularity) - 1,
            u32::from(period) - 1,
        )),
        ..EBS
    }
}

/// A zero-based two-byte field at one block, at a power of two up to 256 blocks, at 24 blocks, or at its last
/// value.
fn edge(rng: &mut SplitMix64) -> u16 {
    [0, 1, 3, 7, 15, 23, 31, 255, 0xffff][rng.below(9) as usize]
}

/// One change to an Identify answer: a field set to a value at or beside a bound the decoder or the derivation
/// holds it to, a transfer limit of the attach, the namespace's size in 512-byte blocks, or one page byte. `bytes`
/// takes a page byte as its page, 0 for the controller's and 1 for the namespace's, its offset and its value.
fn identify_change(
    rng: &mut SplitMix64,
    fields: &mut Fields,
    sectors: &mut u64,
    bytes: &mut Vec<(usize, usize, u8)>,
) {
    match rng.below(18) {
        0 => fields.vwc ^= 1,
        1 => fields.awupf = edge(rng),
        2 => fields.nawupf = edge(rng),
        3 => fields.nsfeat ^= [0x02, 0x40][rng.below(2) as usize],
        // NABO beside a power of two, or at the period NABSPF + 1.
        4 => fields.nabo = [edge(rng), fields.nabspf.wrapping_add(1)][rng.below(2) as usize],
        5 => fields.nabspf = edge(rng),
        6..=8 => {
            let (unit, granularity, boundary) = (fields.vendor.as_mut())
                .expect("premise: a valid answer's fields hold the vendor's three");
            match rng.below(3) {
                0 => *unit = edge(rng),
                1 => *granularity = edge(rng),
                _ => *boundary = [0, 7, 23, 31, u32::MAX][rng.below(5) as usize],
            }
        }
        9 => fields.limits.command = [4096, 8192, 65_536, u32::MAX][rng.below(4) as usize],
        10 => fields.limits.boundary = [0, 8, 24, 64][rng.below(4) as usize],
        11 => fields.lbads = [9, 12, 13][rng.below(3) as usize],
        // Another vendor's controller, whose namespace reports no torn-write fields.
        12 => fields.vid = 0x8086,
        // A byte of the serial, the model or the firmware: below, inside and above printable ASCII.
        13 => bytes.push((
            0,
            4 + rng.below(68) as usize,
            [0x1f, b'A', 0x7f][rng.below(3) as usize],
        )),
        // The block size exponent of format 0, on both sides of 9 and of 31.
        14 => bytes.push((1, 130, [8, 9, 31, 32][rng.below(4) as usize])),
        // NLBAF or FLBAS: a format index past the last format, or one whose high bits NLBAF admits.
        15 => bytes.push((
            1,
            25 + rng.below(2) as usize,
            [1, 16, 0x20][rng.below(3) as usize],
        )),
        // A namespace of 4, 8, 32 or 128 KiB: a unit of that length fits it once, and a longer unit never.
        16 => *sectors = [8, 16, 64, 256][rng.below(4) as usize],
        // A byte of NSZE.
        _ => bytes.push((1, rng.below(8) as usize, rng.next_u64() as u8)),
    }
}

/// Valid Identify answers under up to four changes derive exactly [`derivation`]'s result: the same refusal, or
/// the same unit, granularity, source and boundaries, and no answer panics the decoder or the derivation. Every
/// eighth seed takes no change: it reports a vendor unit of 2 to 16 blocks below a granularity that is the unit
/// times a power of two, so the two share their odd factor and only the comparison of the unit with the
/// granularity refuses the answer. The sweep reaches a derived profile, the three eligibility refusals of whole
/// pages and each of the seven atomics refusals, with the unit below its granularity counted apart.
#[test]
fn every_identify_answer_decodes_and_derives_or_refuses_without_a_panic() {
    let mut reached = [0usize; 12];
    for seed in 0..IDENTIFY_SEEDS {
        let mut rng = SplitMix64::new(0x1de7_0000 + seed);
        let mut fields = identify_fields(&mut rng);
        let (mut sectors, mut bytes) = (SECTORS, Vec::new());
        let below = seed % 8 == 0;
        if below {
            let unit = 1 + rng.below(4) as u16;
            let granularity = unit + 1 + rng.below(4) as u16;
            fields.nawupf = (1 << unit) - 1;
            fields.vendor = Some(((1 << unit) - 1, (1 << granularity) - 1, 0));
        } else {
            for _ in 0..rng.below(5) {
                identify_change(&mut rng, &mut fields, &mut sectors, &mut bytes);
            }
        }
        let facts = edited(facts_sized(fields, sectors), |controller, namespace| {
            for &(page, at, byte) in &bytes {
                [&mut *controller, &mut *namespace][page][at] = byte;
            }
        });
        let derived = PersistenceProfile::derive(&facts).map(|profile| {
            (
                profile.unit(),
                profile.granularity(),
                profile.unit_source(),
                profile.standard_boundary(),
                profile.vendor_boundary(),
            )
        });
        let expected = derivation(&facts);
        assert_eq!(derived, expected, "seed {seed}");
        let outcome = match expected {
            Ok(_) => 0,
            Err(DeriveRefusal::Ineligible(refusal)) => match refusal {
                ProfileRefusal::Malformed(_) => 1,
                ProfileRefusal::Mismatch => 2,
                ProfileRefusal::VolatileWriteCache => 3,
                ProfileRefusal::Incomplete => panic!("seed {seed}: whole pages read Incomplete"),
            },
            Err(DeriveRefusal::Atomics(refusal)) => match refusal {
                AtomicsRefusal::UnitsDisagree { .. } => 4,
                AtomicsRefusal::BoundaryOffset { .. } => 5,
                AtomicsRefusal::SectorSize { .. } => 6,
                AtomicsRefusal::UnitExceedsCommand { .. } => 7,
                AtomicsRefusal::UnitNotGranularityPower { unit, granularity }
                    if granularity % unit == 0 && (granularity / unit).is_power_of_two() =>
                {
                    8
                }
                AtomicsRefusal::UnitNotGranularityPower { .. } => 9,
                AtomicsRefusal::StripeNotPowerOfTwo { .. } => 10,
                AtomicsRefusal::NoQualifyingRange => 11,
            },
        };
        assert!(
            !below || outcome == 8,
            "seed {seed}: an answer built below its granularity reads {expected:?}"
        );
        reached[outcome] += 1;
    }
    assert!(reached.iter().all(|&count| count > 0), "{reached:?}");
}
