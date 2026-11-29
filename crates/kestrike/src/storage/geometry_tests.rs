//! Checked extent geometry against an independent oracle: a byte walk that
//! cuts the payload into extents of at most 253,952 bytes, the record
//! format's local header formula written out from its fields, and charges
//! summed extent by extent. Every listed length is checked under four
//! window lengths, and a planted payload-only charge or shifted coverage
//! fails the same check. The same check holds every local header inside one
//! unit and inside its record's first window, and at most the oracle's
//! header of a full extent under one-unit windows, which fits
//! `LOCAL_HEADER_LIMIT`. The payload translation is checked against a
//! 128-bit oracle at the payload's edges, at offsets near the top of `u64`
//! and at lengths up to `u32::MAX`.
//!
//! The extents `extent_count` and `extent_span` give an object are also checked against the wire fragments
//! `net::FragmentGeometry` cuts the same payload into: every extent before the last holds whole fragments, and
//! every fragment lies in one extent. Their premises (the lengths need the stated number of extents, and the
//! coverages and the fragments each tile the payload in order) are asserted first and say `premise`.

use std::ops::Range;

use super::geometry::{
    EXTENT_CHARGE_LIMIT, EXTENT_LIMIT, EXTENT_PAYLOAD, LOCAL_HEADER_LIMIT, OBJECT_LIMIT,
    extent_count, extent_span, payload_device_start,
};
use super::layout::{IO_UNIT, ObjectGeometry, object_geometry};
use super::record::{RecordConfig, ValidRecordConfig, header_bytes};
use crate::net::{FRAGMENT_LEN, FragmentGeometry};

const P: u64 = 253_952;

fn record(chunk_len: u32) -> ValidRecordConfig {
    RecordConfig { chunk_len }.validate().unwrap()
}

/// One extent as the oracle derives it: its coverage, its local header
/// (108 fixed bytes and a four-byte chunk-table entry per window the payload
/// can overlap, plus one) and its charge in units.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Extent {
    coverage: Range<u64>,
    header: u64,
    units: u64,
}

/// The oracle's extents for `len` payload bytes under `chunk_len`-byte
/// windows, found by walking the payload rather than dividing it.
fn oracle(len: u64, chunk_len: u64) -> Vec<Extent> {
    let mut extents = Vec::new();
    let mut start = 0;
    loop {
        let end = (start + P).min(len);
        let payload = end - start;
        let mut windows = 0;
        while windows * chunk_len < payload {
            windows += 1;
        }
        let header = 108 + 4 * (windows + 1);
        let mut units = 0;
        while units * (IO_UNIT as u64) < header + payload {
            units += 1;
        }
        extents.push(Extent {
            coverage: start..end,
            header,
            units,
        });
        if end == len {
            return extents;
        }
        start = end;
    }
}

/// The oracle's largest local header: a full extent's under one-unit windows.
fn largest_header() -> u64 {
    oracle(P, IO_UNIT as u64)[0].header
}

/// Checks a candidate geometry of `len` bytes, given as its extent count and
/// per-extent coverage, header and charge, and its total charge, against
/// the oracle, then checks that the coverages partition `[0, len)` in order
/// and that every extent charges at most 256 KiB. Every header is shorter
/// than one unit and than a window, so it ends inside its record's first
/// window, and is at most the largest; the dividing `record::header_bytes`
/// of the oracle's payload equals the oracle's header.
fn check(len: u64, chunk_len: u64, extents: u32, extent: impl Fn(u32) -> Extent, total_units: u64) {
    let expected = oracle(len, chunk_len);
    let largest = largest_header();
    assert_eq!(extents as usize, expected.len(), "extent count at {len}");
    let mut next = 0;
    let mut sum = 0;
    for (index, want) in expected.iter().enumerate() {
        let got = extent(index as u32);
        assert_eq!(
            got.coverage, want.coverage,
            "coverage of extent {index} at {len}"
        );
        assert_eq!(got.header, want.header, "header of extent {index} at {len}");
        assert_eq!(
            header_bytes(want.coverage.end - want.coverage.start, chunk_len),
            want.header,
            "dividing header of extent {index} at {len}"
        );
        assert!(
            got.header < IO_UNIT as u64 && got.header < chunk_len && got.header <= largest,
            "header of extent {index} at {len} ends past its first window or is larger than {largest}"
        );
        assert_eq!(got.units, want.units, "charge of extent {index} at {len}");
        assert_eq!(
            got.coverage.start, next,
            "a gap or overlap before extent {index}"
        );
        assert!(got.coverage.end > got.coverage.start || len == 0);
        assert!(got.units * IO_UNIT as u64 <= EXTENT_CHARGE_LIMIT);
        next = got.coverage.end;
        sum += got.units;
    }
    assert_eq!(next, len, "the extents end short of the payload at {len}");
    assert_eq!(total_units, sum, "charge of the whole object at {len}");
}

fn check_geometry(len: u64, chunk_len: u32) {
    let geometry = ObjectGeometry::new(len, &record(chunk_len)).unwrap();
    check(
        len,
        u64::from(chunk_len),
        geometry.extents(),
        |index| Extent {
            coverage: geometry.coverage(index),
            header: geometry.header_bytes(index),
            units: geometry.units(index),
        },
        geometry.total_units(),
    );
}

/// The edges the geometry must match the oracle at, and lengths around one
/// unit and inside one, a few and many extents.
fn edges() -> Vec<u64> {
    let cap = OBJECT_LIMIT;
    let unit = IO_UNIT as u64;
    vec![
        0,
        1,
        unit - 1,
        unit,
        unit + 1,
        P / 3,
        P / 2,
        P - unit,
        P - 1,
        P,
        P + 1,
        P + 3,
        2 * P - 1,
        2 * P,
        2 * P + 1,
        2 * P + 5,
        3 * P - 1,
        100 * P + 7,
        1000 * P,
        cap - 1,
        cap,
    ]
}

/// At every edge, under one-unit, two-unit, sixteen-unit and one-extent
/// windows, the geometry's extent count, coverages, local headers and charges
/// equal the oracle's, the coverages partition the payload and the charges
/// sum to the total. The largest local header, a full extent's under
/// one-unit windows, fits `LOCAL_HEADER_LIMIT` and is shorter than one unit.
#[test]
fn the_geometry_matches_the_oracle_at_every_edge() {
    let largest = largest_header();
    assert!(
        largest <= LOCAL_HEADER_LIMIT && largest < IO_UNIT as u64,
        "the largest local header, {largest} bytes, fits its limit and one unit"
    );
    for chunk_len in [4096, 8192, 65_536, 262_144] {
        for len in edges() {
            check_geometry(len, chunk_len);
        }
    }
}

/// `P + 1` payload bytes take two extents, the second holding the last
/// byte; a payload of `P + 10` bytes, metadata and body together, matches
/// the oracle, and an object admitted by its metadata and body lengths has
/// the geometry of their sum.
#[test]
fn one_byte_past_one_extent_takes_two() {
    let config = record(8192);
    let two = ObjectGeometry::new(P + 1, &config).unwrap();
    assert_eq!(two.extents(), 2);
    assert_eq!(two.coverage(1), P..P + 1);
    check_geometry(P + 10, 8192);
    let (metadata, body) = (7, 2 * P as usize);
    let cap = OBJECT_LIMIT as usize;
    let summed = (metadata + body) as u64;
    let config = record(4096);
    assert_eq!(
        object_geometry(Some(metadata), Some(body), cap, cap, &config).ok(),
        ObjectGeometry::new(summed, &config)
    );
    check_geometry(summed, 4096);
}

/// The 512 MiB ceiling: 2,115 extents charging 545,533,952 bytes, their
/// locators 16,920 bytes, full extents at 252 KiB; one byte more and the
/// widest representable length refuse.
#[test]
fn the_ceiling_admits_2115_extents_and_one_byte_more_refuses() {
    for chunk_len in [4096, 8192, 262_144] {
        let config = record(chunk_len);
        let cap = ObjectGeometry::new(OBJECT_LIMIT, &config).unwrap();
        assert_eq!(u64::from(cap.extents()), EXTENT_LIMIT);
        assert_eq!(cap.extents(), 2115);
        assert_eq!(cap.total_units() * IO_UNIT as u64, 545_533_952);
        assert_eq!(8 * u64::from(cap.extents()), 16_920);
        assert_eq!(cap.units(0) * IO_UNIT as u64, 252 * 1024);
        assert_eq!(ObjectGeometry::new(OBJECT_LIMIT + 1, &config), None);
        assert_eq!(ObjectGeometry::new(u64::MAX, &config), None);
    }
    assert_eq!(EXTENT_PAYLOAD, P);
}

/// An empty object has one empty extent that still charges its header's
/// unit, so every object's charge is positive.
#[test]
fn an_empty_object_is_one_empty_extent_of_one_unit() {
    let empty = ObjectGeometry::new(0, &record(8192)).unwrap();
    assert_eq!(empty.extents(), 1);
    assert_eq!(empty.coverage(0), 0..0);
    assert_eq!(
        (empty.header_bytes(0), empty.units(0), empty.total_units()),
        (112, 1, 1)
    );
}

/// The planted control: a charge that counts payload bytes alone and
/// forgets each extent's local header undercounts, and the oracle check
/// rejects it.
#[test]
#[should_panic(expected = "charge of extent 0")]
fn negative_control_a_payload_only_charge_fails_the_oracle() {
    let geometry = ObjectGeometry::new(2 * P, &record(8192)).unwrap();
    check(
        2 * P,
        8192,
        geometry.extents(),
        |index| {
            let coverage = geometry.coverage(index);
            Extent {
                header: geometry.header_bytes(index),
                units: (coverage.end - coverage.start).div_ceil(IO_UNIT as u64),
                coverage,
            }
        },
        geometry.total_units(),
    );
}

/// The planted coverage control: a geometry whose second extent starts one
/// byte late leaves a gap the oracle check rejects.
#[test]
#[should_panic(expected = "coverage of extent 1")]
fn negative_control_a_shifted_coverage_fails_the_oracle() {
    let geometry = ObjectGeometry::new(2 * P + 1, &record(8192)).unwrap();
    check(
        2 * P + 1,
        8192,
        geometry.extents(),
        |index| {
            let mut coverage = geometry.coverage(index);
            if index == 1 {
                coverage.start += 1;
            }
            Extent {
                coverage,
                header: geometry.header_bytes(index),
                units: geometry.units(index),
            }
        },
        geometry.total_units(),
    );
}

/// `payload_device_start` returns `(M + u) * IO_UNIT + offset` exactly when
/// unit `u` lies in the payload and the range ends at or before the volume's
/// last byte, computed in 128 bits, for one-unit payloads behind a one-unit
/// and a `2^37 - 1`-unit prefix and for 64-unit and `2^37 - 1`-unit
/// payloads, starts at and past the payload's last unit, ranges that end
/// exactly at the volume's end or one sector past it, offsets at the top of
/// `u64` and lengths up to `u32::MAX`.
#[test]
fn payload_translation_matches_a_wide_oracle_at_the_payload_and_integer_edges() {
    let unit = IO_UNIT as u64;
    let (mut accepted, mut refused, mut exact_end) = (0, 0, 0);
    for (metadata, volume) in [(1, 2), (3, 67), (1, 1 << 37), ((1 << 37) - 1, 1 << 37)] {
        let payload = volume - metadata;
        for start_unit in [0, payload / 2, payload - 1, payload, payload + 1, u64::MAX] {
            let room = payload.saturating_sub(start_unit) * unit;
            let offsets = [
                0,
                unit,
                room.saturating_sub(unit),
                room.saturating_sub(512),
                room,
                room + 1,
                u64::MAX - unit + 1,
                u64::MAX,
            ];
            for offset in offsets {
                for len in [0, 512, IO_UNIT as u32, 3 * IO_UNIT as u32, u32::MAX] {
                    let start =
                        (u128::from(metadata) + u128::from(start_unit)) * 4096 + u128::from(offset);
                    let end = start + u128::from(len);
                    let fits = start_unit < payload && end <= u128::from(volume) * 4096;
                    assert_eq!(
                        payload_device_start(metadata, volume, start_unit, offset, len),
                        fits.then_some(start as u64),
                        "M {metadata}, V {volume}, unit {start_unit}, offset {offset}, len {len}"
                    );
                    if fits {
                        accepted += 1;
                        exact_end += usize::from(len > 0 && end == u128::from(volume) * 4096);
                    } else {
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(accepted > 0 && refused > 0 && exact_end > 0);
}

/// The fragment length of the wire, 8,192 bytes; `fragments` holds the wire's `FRAGMENT_LEN` to it.
const FRAGMENT: u64 = 8192;

/// The coverage of every extent of an object of `len` payload bytes, in order, after the premise that
/// the coverages tile `[0, len)` with none empty.
fn coverages(len: u64) -> Vec<Range<u64>> {
    let count = extent_count(len);
    let mut coverages = Vec::new();
    let mut next = 0;
    for index in 0..count {
        let (start, end) = extent_span(len, index);
        assert_eq!(
            start,
            next,
            "premise: extent {index} of {len} bytes starts where extent {} ended",
            index.wrapping_sub(1)
        );
        assert!(
            start < end || len == 0,
            "premise: extent {index} of {len} bytes covers at least one byte"
        );
        next = end;
        coverages.push(start..end);
    }
    assert_eq!(
        next, len,
        "premise: the last extent of {len} bytes ends at the payload's end"
    );
    coverages
}

/// Every wire fragment of a transfer of `len` bytes, in order, after the premise that the fragments tile
/// `[0, len)` and all but the last are `FRAGMENT_LEN` bytes long.
fn fragments(len: u64) -> Vec<Range<u64>> {
    assert_eq!(
        u64::from(FRAGMENT_LEN),
        FRAGMENT,
        "premise: a wire fragment is {FRAGMENT} bytes long"
    );
    let count = FragmentGeometry::fragments(len);
    let mut fragments = Vec::new();
    let mut next = 0;
    for index in 0..count {
        let fragment = FragmentGeometry::fragment(u32::try_from(index).unwrap(), len);
        assert_eq!(
            fragment.start, next,
            "premise: fragment {index} of {len} bytes starts where the one before ended"
        );
        assert!(
            fragment.start < fragment.end,
            "premise: fragment {index} of {len} bytes carries at least one byte"
        );
        assert!(
            fragment.end - fragment.start == FRAGMENT || index + 1 == count,
            "premise: fragment {index} of {len} bytes, not the last, is {FRAGMENT} bytes long"
        );
        next = fragment.end;
        fragments.push(fragment);
    }
    assert_eq!(
        next, len,
        "premise: the last fragment of {len} bytes ends at the transfer's end"
    );
    fragments
}

/// The extent among `coverages` that holds byte `offset`.
fn holder(coverages: &[Range<u64>], offset: u64) -> usize {
    let index = coverages.partition_point(|coverage| coverage.end <= offset);
    assert!(
        index < coverages.len() && coverages[index].contains(&offset),
        "premise: one extent holds byte {offset}"
    );
    index
}

/// What breaks the rule for an object of `len` payload bytes: extents before the last that do not start on
/// a fragment boundary or do not hold a whole number of fragments, and fragments that end past the extent
/// holding their first byte.
#[derive(Debug, Default, PartialEq, Eq)]
struct Breaks {
    /// `(extent index, coverage)` of each extent before the last that is not whole fragments.
    ragged: Vec<(usize, Range<u64>)>,
    /// `(fragment index, fragment, extent index, coverage)` of each fragment that crosses an extent's end.
    crossing: Vec<(usize, Range<u64>, usize, Range<u64>)>,
}

fn breaks(len: u64) -> Breaks {
    let coverages = coverages(len);
    let mut found = Breaks::default();
    for (index, coverage) in coverages.iter().enumerate().take(coverages.len() - 1) {
        let whole = coverage.start.is_multiple_of(FRAGMENT)
            && (coverage.end - coverage.start).is_multiple_of(FRAGMENT);
        if !whole && found.ragged.len() < 4 {
            found.ragged.push((index, coverage.clone()));
        }
    }
    for (index, fragment) in fragments(len).into_iter().enumerate() {
        let extent = holder(&coverages, fragment.start);
        let coverage = &coverages[extent];
        let inside = fragment.end <= coverage.end
            && fragment.start / EXTENT_PAYLOAD == (fragment.end - 1) / EXTENT_PAYLOAD;
        if !inside && found.crossing.len() < 4 {
            found
                .crossing
                .push((index, fragment, extent, coverage.clone()));
        }
    }
    found
}

/// Every extent before an object's last carries a whole number of wire fragments, so each fragment lies in
/// one extent: for objects of two and of three extents and for the object at `OBJECT_LIMIT`, every coverage
/// before the last starts at a multiple of the fragment length and is a whole number of fragments long, and
/// every fragment lies inside the coverage of the one extent that holds its first byte.
#[test]
fn every_extent_before_the_last_holds_whole_fragments_and_no_fragment_crosses_an_extent() {
    // Lengths that need two and three extents: one byte past, 100 bytes past and exactly on an extent
    // boundary. A length exactly on the boundary `n * EXTENT_PAYLOAD` fills its `n` extents.
    let mut cases = Vec::new();
    for extents in [2u64, 3] {
        let below = (extents - 1) * EXTENT_PAYLOAD;
        cases.push((below + 1, extents));
        cases.push((below + 100, extents));
        cases.push((extents * EXTENT_PAYLOAD, extents));
    }
    for &(len, extents) in &cases {
        assert_eq!(
            extent_count(len),
            extents,
            "premise: an object of {len} bytes needs {extents} extents"
        );
    }
    // The largest object needs the most extents.
    let most = extent_count(OBJECT_LIMIT);
    assert!(
        most > 3 && most == OBJECT_LIMIT.div_ceil(EXTENT_PAYLOAD),
        "premise: an object at OBJECT_LIMIT needs the most extents, {most}"
    );
    cases.push((OBJECT_LIMIT, most));

    for (len, extents) in cases {
        let found = breaks(len);
        assert!(
            found.ragged.is_empty(),
            "every extent before the last of an object of {len} bytes ({extents} extents) carries a \
             whole number of {FRAGMENT}-byte fragments; these do not (first four): {:?}",
            found.ragged
        );
        assert!(
            found.crossing.is_empty(),
            "every fragment of an object of {len} bytes ({extents} extents) lies in one extent; \
             these cross an extent's end (first four): {:?}",
            found.crossing
        );
    }
}

/// Objects of one extent whose lengths are no multiple of the fragment length have no extent before the last:
/// their one extent covers the whole payload, and so holds every fragment, the short last one included.
#[test]
fn the_one_extent_of_a_short_object_covers_its_whole_payload() {
    for len in [
        1,
        100,
        FRAGMENT - 1,
        FRAGMENT + 1,
        12_345,
        200_001,
        EXTENT_PAYLOAD - 1,
    ] {
        assert!(
            !len.is_multiple_of(FRAGMENT) && len < EXTENT_PAYLOAD,
            "premise: {len} bytes is no multiple of {FRAGMENT} and fits one extent"
        );
        assert_eq!(
            extent_count(len),
            1,
            "premise: an object of {len} bytes needs one extent"
        );
        let coverages = coverages(len);
        let whole = 0..len;
        assert_eq!(
            coverages,
            [whole],
            "the one, last extent of an object of {len} bytes covers the whole payload"
        );
        assert_eq!(
            breaks(len),
            Breaks::default(),
            "an object of {len} bytes has no extent before its last, and its one extent holds \
             every fragment"
        );
    }
}
