//! "The image scan exits 0 when all candidates verify, empty windows included. The process
//! exits with status 1 when a candidate fails and status 2 for a usage, open, size, read, or write error."
//! `scan` of kestrike-inspect maps `Ok(report) if report.verified()` to exit 0, any other `Ok` to exit 1
//! and `Err` to exit 2. A library test cannot run that function, so these tests judge the two library facts that
//! match rests on: `Report::verified()` and whether `inspect` returns a report or an error.
//!
//! The image is built here with `encode_header`: two units that hold no record magic (zeros, then 0xA5),
//! record A of one unit, record B of two units, and one more unit of zeros. The expected candidate and
//! valid counts are the test's own: one candidate per record the window holds, valid unless the
//! test damaged or cut it.
//!
//! - `empty_windows_and_windows_without_a_record_read_verified`: windows with `start == end` at four
//!   places, and windows over units without the magic (the leading gap, the trailing gap, the second unit
//!   of B), scan to a report with no candidate whose `verified()` is true: the command's exit 0.
//! - `a_window_of_valid_records_reads_verified_and_one_failed_candidate_reads_unverified`: the whole image
//!   holds two valid candidates and reads verified. The same image with one fault each (a payload byte of B
//!   changed, a key byte of A's header changed, the window cut inside B, the window over a damaged A alone)
//!   holds a candidate that fails and reads unverified: the command's exit 1.
//! - `a_failed_read_returns_the_error_and_no_report`: the same image behind a reader that fails from a
//!   given offset returns that `Err`, the command's exit 2, with the earlier finding already in the sink;
//!   the control reader that never fails returns the verified report.

use std::io;

use super::{
    Crc32c, ExtentPosition, Finding, Image, RecordConfig, RecordIdentity, Report, Verdict, Window,
    encode_header, inspect,
};

const UNIT: usize = 4096;
const CHUNK: u32 = 4096;
/// Record A's first byte: after the two units without the magic.
const A: usize = 2 * UNIT;
/// Record B's first byte: A fills one unit.
const B: usize = 3 * UNIT;
/// The image's length: B fills two units and one unit of zeros follows.
const LEN: usize = 6 * UNIT;

/// One record of `metadata_len` and `body_len` bytes, encoded and padded with zeros to whole units.
fn record(tag: u8, metadata_len: u32, body_len: u32) -> Vec<u8> {
    let config = RecordConfig { chunk_len: CHUNK }.validate().unwrap();
    let layout = config.layout(metadata_len, body_len);
    let mut bytes = vec![0; layout.record_units() as usize * UNIT];
    bytes[layout.header_bytes()..layout.record_len() as usize].fill(0x40 | tag);
    let identity = RecordIdentity {
        key: [tag; 32],
        allocation: (u64::from(tag) << 32) | 1,
        session: (1 << 32) | 7,
        version: u64::from(tag),
    };
    encode_header(
        Crc32c::detect(),
        &layout,
        &identity,
        ExtentPosition::FIRST,
        &mut bytes,
    )
    .expect("fits");
    bytes
}

#[unit_fixture]
fn image() -> Vec<u8> {
    let mut image = vec![0; UNIT];
    image.extend_from_slice(&[0xA5; UNIT]);
    let a = record(1, 16, 100);
    let b = record(2, 0, 6000);
    assert_eq!(
        (a.len(), b.len()),
        (UNIT, 2 * UNIT),
        "premise: A fills one unit and B two"
    );
    image.extend_from_slice(&a);
    image.extend_from_slice(&b);
    image.resize(LEN, 0);
    image
}

/// A reader over `bytes` that fails every read reaching `fails_from` or past it.
struct Reader<'a> {
    bytes: &'a [u8],
    fails_from: u64,
}

impl Image for Reader<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        if offset + buf.len() as u64 > self.fails_from {
            return Err(io::Error::other("the device failed the read"));
        }
        self.bytes.read_into(buf, offset)
    }
}

/// The offset and verdict of each finding a scan's sink received.
type Findings = Vec<(usize, Verdict)>;

/// The scan's result and the offset and verdict of each finding its sink received.
fn scan<I: Image + ?Sized>(image: &I, start: usize, end: usize) -> (io::Result<Report>, Findings) {
    let config = RecordConfig { chunk_len: CHUNK }.validate().unwrap();
    let window = Window::new(start as u64, end as u64, LEN as u64).unwrap();
    let mut findings = Vec::new();
    let result = inspect(
        image,
        window,
        Crc32c::detect(),
        &config,
        |finding: Finding| {
            findings.push((finding.offset as usize, finding.verdict));
            Ok(())
        },
    );
    (result, findings)
}

/// The report's units, candidates, valid count and `verified()`, with the findings.
fn read(image: &[u8], start: usize, end: usize) -> ((u64, u64, u64, bool), Findings) {
    let (result, findings) = scan(image, start, end);
    let report = result.expect("premise: a scan of a readable image returns its report");
    (
        (
            report.units,
            report.candidates,
            report.valid,
            report.verified(),
        ),
        findings,
    )
}

#[test]
fn empty_windows_and_windows_without_a_record_read_verified() {
    let image = image();
    for at in [0, A, B + 1, LEN] {
        assert_eq!(
            read(&image, at, at),
            ((0, 0, 0, true), vec![]),
            "an empty window at {at} reads verified, the command's exit 0"
        );
    }
    for (start, end, units) in [
        (0, A, 2),
        (UNIT, A, 1),
        (B + UNIT, B + 2 * UNIT, 1),
        (LEN - UNIT, LEN, 1),
    ] {
        assert_eq!(
            read(&image, start, end),
            ((units, 0, 0, true), vec![]),
            "the window {start}..{end} holds no candidate and reads verified, the command's exit 0"
        );
    }
}

#[test]
fn a_window_of_valid_records_reads_verified_and_one_failed_candidate_reads_unverified() {
    let image = image();
    assert_eq!(
        read(&image, 0, LEN),
        (
            (5, 2, 2, true),
            vec![(A, Verdict::Valid), (B, Verdict::Valid)]
        ),
        "every candidate verifies, the command's exit 0"
    );
    assert_eq!(
        read(&image, A, B + 2 * UNIT),
        (
            (2, 2, 2, true),
            vec![(A, Verdict::Valid), (B, Verdict::Valid)]
        ),
        "a window of valid records alone reads verified"
    );

    // A payload byte of B changed: B fails at a chunk, and its second unit is scanned and holds no magic.
    let mut chunk = image.clone();
    chunk[B + UNIT + 9] ^= 0x10;
    let (report, findings) = read(&chunk, 0, LEN);
    assert_eq!(
        (report, findings[0]),
        ((6, 2, 1, false), (A, Verdict::Valid)),
        "a failed candidate reads unverified, the command's exit 1"
    );
    assert!(
        matches!(findings[1..], [(B, Verdict::Chunk { .. })]),
        "premise: B failed at a chunk: {findings:?}"
    );

    // A key byte of A's header changed: A fails at its header and B still verifies.
    let mut header = image.clone();
    header[A + 20] ^= 0x01;
    let (report, findings) = read(&header, 0, LEN);
    assert_eq!(
        (report, findings[1]),
        ((5, 2, 1, false), (B, Verdict::Valid)),
        "a failed candidate reads unverified, the command's exit 1"
    );
    assert!(
        matches!(findings[..1], [(A, Verdict::Header(_))]),
        "premise: A failed at its header: {findings:?}"
    );

    // The damaged A alone in its window: no candidate verifies.
    let (report, findings) = read(&header, A, B);
    assert_eq!(
        report,
        (1, 1, 0, false),
        "a window whose one candidate fails reads unverified"
    );
    assert!(
        matches!(findings[..], [(A, Verdict::Header(_))]),
        "premise: A failed at its header: {findings:?}"
    );

    // The window cut inside B on the undamaged image: B is a candidate that does not verify.
    let (report, findings) = read(&image, 0, B + UNIT);
    assert_eq!(
        (report, findings[0]),
        ((4, 2, 1, false), (A, Verdict::Valid)),
        "a candidate cut by the window reads unverified"
    );
    assert!(
        matches!(findings[1..], [(B, verdict)] if verdict != Verdict::Valid),
        "premise: B did not verify: {findings:?}"
    );
}

#[test]
fn a_failed_read_returns_the_error_and_no_report() {
    let image = image();
    let failing = |fails_from: usize| Reader {
        bytes: &image,
        fails_from: fails_from as u64,
    };

    let (result, findings) = scan(&failing(0), 0, LEN);
    assert_eq!(
        (result.map_err(|error| error.kind()), findings),
        (Err(io::ErrorKind::Other), vec![]),
        "a read error is the scan's error, the command's exit 2, not a report"
    );
    let (result, findings) = scan(&failing(B), 0, LEN);
    assert_eq!(
        (result.map_err(|error| error.kind()), findings),
        (Err(io::ErrorKind::Other), vec![(A, Verdict::Valid)]),
        "a read error after a valid candidate is still the scan's error, not a verified report"
    );
    // The control: the same reader with no failing offset returns the verified report.
    let (result, findings) = scan(&failing(LEN), 0, LEN);
    assert_eq!(
        (
            result
                .map(|report| (report.candidates, report.valid, report.verified()))
                .map_err(|error| error.kind()),
            findings
        ),
        (
            Ok((2, 2, true)),
            vec![(A, Verdict::Valid), (B, Verdict::Valid)]
        ),
        "the reader that never fails returns the report"
    );
}
