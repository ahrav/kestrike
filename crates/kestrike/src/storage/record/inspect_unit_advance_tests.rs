//! A candidate whose bytes verify advances the scan past the record's units, and any other candidate
//! advances it by one unit, so a damaged record cannot hide a later one.
//!
//! The image is the five pinned records of `vector_tests::VECTORS`, each padded to whole 4096-byte units:
//!
//!   offset      0  "empty"     1 unit
//!   offset   4096  "metadata"  1 unit
//!   offset   8192  "body"      1 unit
//!   offset  12288  "mixed"     2 units (6184 bytes; its second chunk lies in the unit at 16384)
//!   offset  20480  "boundary"  2 units
//!
//! The damage is a whole valid record, a copy of "empty", written at 16384: the unit boundary inside the
//! extent the "mixed" header claims. The "mixed" header still verifies and its second chunk no longer does,
//! so "mixed" is a candidate that does not verify while its header states a length of two units. The scan
//! must step one unit from it, report the record at 16384 `Valid`, and then report "boundary" at 20480
//! `Valid`. A scan that stepped by the length the damaged record claims would never examine 16384.
//!
//! Every expected offset, length and stored crc is a literal of the fixtures, not a value read back from the
//! scan. The tests read the image through `[u8]`'s `Image` and call `inspect` itself.

use super::vector_tests::{IDENTITY, VECTORS, vector};
use super::{Crc32c, Finding, HeaderMismatch, RecordConfig, Report, Verdict, Window, inspect};

const UNIT: usize = 4096;
/// Where each pinned record starts in the image, in `VECTORS` order.
const OFFSETS: [u64; 5] = [0, 4096, 8192, 12288, 20480];
/// The start of "mixed", the record the tests damage.
const MIXED: usize = 12288;
/// The unit boundary inside the extent "mixed" claims, where the inner record is written.
const INNER: usize = 16384;
/// The start of "boundary", the record after the extent "mixed" claims.
const AFTER: u64 = 20480;
/// The bytes of "mixed" from its header start to its last payload byte.
const MIXED_LEN: u64 = 6184;
/// The image's length: seven units.
const IMAGE_LEN: usize = 28672;

#[unit_fixture]
/// The five pinned records, each at its literal offset and padded with zeros to whole units.
fn clean() -> Vec<u8> {
    let mut image = Vec::new();
    for (vector, offset) in VECTORS.iter().zip(OFFSETS) {
        assert_eq!(
            image.len() as u64,
            offset,
            "premise: {} starts at its literal offset",
            vector.name
        );
        image.extend_from_slice(vector.bytes);
        image.resize(image.len().next_multiple_of(UNIT), 0);
    }
    assert_eq!(image.len(), IMAGE_LEN, "premise: the image is seven units");
    assert_eq!(
        vector("mixed").bytes.len() as u64,
        MIXED_LEN,
        "premise: the length of mixed"
    );
    image
}

#[unit_fixture]
/// The clean image with a whole copy of "empty" written at the unit boundary inside "mixed".
fn with_inner_record() -> Vec<u8> {
    let mut image = clean();
    let inner = vector("empty").bytes;
    assert!(
        inner.len() <= UNIT,
        "premise: the inner record fits one unit"
    );
    image[INNER..INNER + inner.len()].copy_from_slice(inner);
    image
}

#[unit_fixture]
/// Scans `[start, end)` of `bytes` and returns the report with every finding the sink received, in order.
fn scan(bytes: &[u8], start: u64, end: u64) -> (Report, Vec<Finding>) {
    let config = RecordConfig { chunk_len: 4096 }.validate().unwrap();
    let window = Window::new(start, end, bytes.len() as u64).unwrap();
    let mut findings = Vec::new();
    let report = inspect(bytes, window, Crc32c::detect(), &config, |finding| {
        findings.push(finding);
        Ok(())
    })
    .unwrap();
    (report, findings)
}

fn offsets(findings: &[Finding]) -> Vec<u64> {
    findings.iter().map(|finding| finding.offset).collect()
}

/// The finding at `offset`, or a failure that lists the offsets the scan did report.
fn at(findings: &[Finding], offset: u64) -> &Finding {
    findings
        .iter()
        .find(|finding| finding.offset == offset)
        .unwrap_or_else(|| {
            panic!(
                "the scan reported no candidate at {offset}; it reported {:?}",
                offsets(findings)
            )
        })
}

#[unit_fixture]
/// Fails unless the finding at `offset` is the valid inner copy of "empty".
fn assert_inner_valid(findings: &[Finding], case: &str) {
    let inner = at(findings, INNER as u64);
    assert_eq!(
        inner.verdict,
        Verdict::Valid,
        "{case}: the record one unit past the damaged record"
    );
    assert_eq!(
        inner.identity,
        Some(IDENTITY),
        "{case}: the inner record's identity"
    );
    assert_eq!(
        inner.lengths,
        Some((0, 0)),
        "{case}: the inner record's lengths"
    );
    assert_eq!(
        inner.record_len,
        Some(112),
        "{case}: the inner record's length"
    );
}

#[test]
fn a_record_with_a_verified_header_and_a_damaged_chunk_hides_no_record_inside_or_after_its_extent()
{
    let image = with_inner_record();
    let before = image.clone();
    let (report, findings) = scan(&image, 0, image.len() as u64);
    assert_eq!(image, before, "the scan leaves the image's bytes unchanged");

    // The damaged record: its header verified, so it states its two-unit length, and its second chunk
    // failed against the crc the header's table stores.
    let damaged = at(&findings, MIXED as u64);
    assert!(
        matches!(
            damaged.verdict,
            Verdict::Chunk {
                index: 1,
                stored: 0xDC43_050F,
                ..
            }
        ),
        "the damaged record's verdict is {:?}",
        damaged.verdict
    );
    assert_eq!(
        damaged.identity,
        Some(IDENTITY),
        "the damaged record's header verified"
    );
    assert_eq!(
        damaged.record_len,
        Some(MIXED_LEN),
        "the damaged record states its two-unit length"
    );

    // One unit on, inside the extent the damaged record claims.
    assert_inner_valid(&findings, "damaged chunk");
    // After the extent the damaged record claims.
    assert_eq!(
        at(&findings, AFTER).verdict,
        Verdict::Valid,
        "the record after the damaged record's extent"
    );

    assert_eq!(
        offsets(&findings),
        [0, 4096, 8192, 12288, 16384, 20480],
        "every candidate once, in offset order"
    );
    // Six units examined: one per one-unit record, one for the damaged record, one for the inner record
    // and one for "boundary", whose second unit a valid record's advance passes.
    assert_eq!((report.units, report.candidates, report.valid), (6, 6, 5));
    assert!(!report.verified());
}

#[test]
fn a_truncated_record_with_a_verified_header_hides_no_record_inside_the_window() {
    // The window ends with the inner record's last byte, so "mixed" ends past it: a verified header
    // whose record is truncated, which also states a length of two units.
    let image = with_inner_record();
    let end = (INNER + vector("empty").bytes.len()) as u64;
    let (report, findings) = scan(&image, 0, end);

    let truncated = at(&findings, MIXED as u64);
    assert_eq!(
        truncated.verdict,
        Verdict::Truncated {
            end: MIXED as u64 + MIXED_LEN
        },
        "the record that ends past the window"
    );
    assert_eq!(
        truncated.record_len,
        Some(MIXED_LEN),
        "the truncated record states its two-unit length"
    );

    assert_inner_valid(&findings, "truncated record");
    assert_eq!(offsets(&findings), [0, 4096, 8192, 12288, 16384]);
    assert_eq!((report.units, report.candidates, report.valid), (5, 5, 4));
}

#[test]
fn a_record_with_a_damaged_header_hides_no_record_inside_or_after_its_extent() {
    // The same image with the outer record's header damaged instead: a broken header crc, then a forged
    // body length. Neither header verifies, so neither states a record length.
    let cases: [(&str, usize, u8, Verdict); 2] = [
        (
            "header crc",
            MIXED + 12,
            0x00,
            Verdict::Header(HeaderMismatch::HeaderCrc {
                stored: 0x6903_BF00,
                computed: 0x6903_BF0D,
            }),
        ),
        (
            "forged body length",
            MIXED + 76,
            0x71,
            Verdict::Header(HeaderMismatch::ExtentLength {
                expected: 6065,
                found: 6064,
            }),
        ),
    ];
    for (case, byte_at, byte, verdict) in cases {
        let mut image = with_inner_record();
        assert_ne!(image[byte_at], byte, "premise: {case} changes a byte");
        image[byte_at] = byte;
        let (report, findings) = scan(&image, 0, image.len() as u64);

        let damaged = at(&findings, MIXED as u64);
        assert_eq!(damaged.verdict, verdict, "{case}: the damaged record");
        assert_eq!(
            damaged.record_len, None,
            "{case}: an unverified header states no record length"
        );

        assert_inner_valid(&findings, case);
        assert_eq!(
            at(&findings, AFTER).verdict,
            Verdict::Valid,
            "{case}: the following record"
        );
        assert_eq!(
            offsets(&findings),
            [0, 4096, 8192, 12288, 16384, 20480],
            "{case}"
        );
        assert_eq!(
            (report.units, report.candidates, report.valid),
            (6, 6, 5),
            "{case}"
        );
    }
}

#[test]
fn the_undamaged_image_reports_every_record_valid_once() {
    // The control: every record verifies, and each two-unit record advances the scan
    // past both of its units, so its second unit is never examined as a candidate.
    let image = clean();
    let (report, findings) = scan(&image, 0, image.len() as u64);
    assert_eq!(
        offsets(&findings),
        OFFSETS,
        "each pinned record once, at its offset"
    );
    for (finding, vector) in findings.iter().zip(&VECTORS) {
        assert_eq!(finding.verdict, Verdict::Valid, "{}", vector.name);
        assert_eq!(finding.identity, Some(IDENTITY), "{}", vector.name);
        assert_eq!(
            finding.record_len,
            Some(vector.bytes.len() as u64),
            "{}",
            vector.name
        );
    }
    assert_eq!((report.units, report.candidates, report.valid), (5, 5, 5));
    assert!(report.verified());
}

#[test]
fn a_window_that_starts_at_the_inner_record_reports_it_and_the_following_record_valid() {
    // A control on the fixture: the bytes at 16384 and at 20480 are whole valid records on their own, with
    // no damaged candidate before them in the window. Both are one valid advance apart, so the scan
    // examines two units and reports two valid candidates.
    let image = with_inner_record();
    let (report, findings) = scan(&image, INNER as u64, image.len() as u64);
    assert_inner_valid(&findings, "a window that starts at the inner record");
    assert_eq!(at(&findings, AFTER).verdict, Verdict::Valid);
    assert_eq!(offsets(&findings), [16384, 20480]);
    assert_eq!((report.units, report.candidates, report.valid), (2, 2, 2));
    assert!(report.verified());
}
