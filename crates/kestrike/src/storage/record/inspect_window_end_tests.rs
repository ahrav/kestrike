//! "Every read lies inside the caller's window `[start, end)`, which [`Window::new`] accepts
//! only within the image length `len` the caller states: `0 <= start <= end <= len`. [...] A header check
//! failed; `Truncated` here means the window ends inside the header. [...] The verified header's record ends
//! at `end`, past the window."
//!
//! Each test scans through an image of its own, `Ranged`, which holds one golden record of two units at a
//! chosen offset, zeros everywhere else, and records the lowest byte and the highest byte end any read
//! touched. The record's valid bytes continue past each window, so a scan that read them would verify them.
//!
//! - A window that starts at the record and ends inside its payload: the one finding is
//!   `Verdict::Truncated { end }` with `end` the record's true end, the identity, header crc and length of
//!   its verified header and no chunk checked, and no read starts below the window or ends past it.
//! - The control, the same record in a window that holds it whole: `Valid`, with every chunk checked.
//! - A window that ends inside the header: `Verdict::Header(HeaderMismatch::Truncated { .. })`, under the
//!   same bound on reads.
//! - A window that ends at `u64::MAX`: the record at the last unit of the offset space is truncated at the
//!   saturated end, and the scan ends without a read below its start or one whose end wraps.
//!
//! Each test collects what the scans showed into values and asserts afterwards.

use std::cell::Cell;
use std::io;

use super::vector_tests::{IDENTITY, Vector, vector};
use super::{
    Crc32c, Finding, HeaderMismatch, Image, RecordConfig, Report, Verdict, Window, inspect,
};

const UNIT: u64 = 4096;
const CHUNK: u32 = 4096;
/// The golden records of two units: one that ends inside its second unit and one that fills it.
const RECORDS: [&str; 2] = ["mixed", "boundary"];

/// An image that is `bytes` at offset `base` and zero everywhere else, up to the top of the offset space.
/// It records the range its reads covered and refuses a read whose end passes `u64::MAX`.
struct Ranged<'a> {
    base: u64,
    bytes: &'a [u8],
    /// The lowest offset a read started at.
    lowest: Cell<u64>,
    /// The highest offset a read ended at, exclusive.
    highest: Cell<u64>,
    reads: Cell<u64>,
    /// Whether a read's end passed the top of the offset space.
    wrapped: Cell<bool>,
}

impl Image for Ranged<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let Some(end) = offset.checked_add(buf.len() as u64) else {
            self.wrapped.set(true);
            return Err(io::ErrorKind::InvalidInput.into());
        };
        self.lowest.set(self.lowest.get().min(offset));
        self.highest.set(self.highest.get().max(end));
        self.reads.set(self.reads.get() + 1);
        for (at, byte) in (offset..end).zip(buf.iter_mut()) {
            *byte = at
                .checked_sub(self.base)
                .and_then(|within| self.bytes.get(usize::try_from(within).ok()?))
                .copied()
                .unwrap_or(0);
        }
        Ok(())
    }
}

/// What one scan showed.
#[derive(Debug)]
struct Seen {
    report: Result<Report, io::ErrorKind>,
    findings: Vec<Finding>,
    lowest: u64,
    highest: u64,
    reads: u64,
    wrapped: bool,
}

impl Seen {
    #[unit_fixture]
    /// Whether every read lies inside `[start, end)` and none wrapped.
    fn within(&self, start: u64, end: u64) -> bool {
        !self.wrapped && (self.reads == 0 || (self.lowest >= start && self.highest <= end))
    }

    /// The report's units, candidates and valid count, once the scan returned one.
    fn counts(&self) -> Option<(u64, u64, u64)> {
        let report = self.report.as_ref().ok()?;
        Some((report.units, report.candidates, report.valid))
    }
}

#[unit_fixture]
/// Scans `[start, end)` of an image of `len` bytes that holds `bytes` at `base`.
fn scan(bytes: &[u8], base: u64, (start, end, len): (u64, u64, u64)) -> Seen {
    let config = RecordConfig { chunk_len: CHUNK }.validate().unwrap();
    let image = Ranged {
        base,
        bytes,
        lowest: Cell::new(u64::MAX),
        highest: Cell::new(0),
        reads: Cell::new(0),
        wrapped: Cell::new(false),
    };
    let window = Window::new(start, end, len).expect("premise: the window lies within the image");
    let mut findings = Vec::new();
    let report = inspect(&image, window, Crc32c::detect(), &config, |finding| {
        findings.push(finding);
        Ok(())
    })
    .map_err(|error| error.kind());
    Seen {
        report,
        findings,
        lowest: image.lowest.get(),
        highest: image.highest.get(),
        reads: image.reads.get(),
        wrapped: image.wrapped.get(),
    }
}

#[unit_fixture]
/// The record's length and header length, after the premises every test rests on: the record spans two
/// units and its header ends inside the first.
fn spans(record: &Vector) -> (u64, u64) {
    let (len, header) = (record.bytes.len() as u64, record.header_bytes as u64);
    assert!(
        len > UNIT && len <= 2 * UNIT && header < UNIT,
        "premise: {} is a record of two units whose header ends inside the first",
        record.name
    );
    (len, header)
}

#[unit_fixture]
/// The finding of a record at `at` whose header verified and whose payload the window cuts.
fn truncated(record: &Vector, at: u64, end: u64) -> Finding {
    Finding {
        offset: at,
        verdict: Verdict::Truncated { end },
        identity: Some(IDENTITY),
        lengths: Some((record.metadata_len, record.body_len)),
        record_len: Some(record.bytes.len() as u64),
        header_crc: Some(record.header_crc),
        chunk_crcs: Vec::new(),
    }
}

#[test]
fn a_record_reaching_past_its_window_is_truncated_at_its_true_end_and_no_read_leaves_the_window() {
    let at = 2 * UNIT;
    let image_len = at + 4 * UNIT;
    let mut seen = Vec::new();
    for name in RECORDS {
        let record = vector(name);
        let (len, header) = spans(record);
        // The window ends at the header's end, one byte into the payload, at the unit boundary inside the
        // payload, inside the second unit, and one byte before the record's end.
        for cut in [header, header + 1, UNIT, UNIT + 904, len - 1] {
            let scan = scan(record.bytes, at, (at, at + cut, image_len));
            seen.push((record, len, cut, scan));
        }
    }
    for (record, len, cut, scan) in seen {
        let case = format!("{} cut at {cut} of {len} bytes", record.name);
        assert_eq!(
            scan.findings,
            [truncated(record, at, at + len)],
            "the verified header's record ends at `end`, past the window ({case})"
        );
        assert!(
            scan.within(at, at + cut),
            "every read lies inside the window [{at}, {}): reads covered [{}, {}) ({case})",
            at + cut,
            scan.lowest,
            scan.highest
        );
        // A truncated candidate advances the scan one unit, so the window's second unit is examined too.
        assert_eq!(
            scan.counts(),
            Some((cut.div_ceil(UNIT), 1, 0)),
            "the report counts the window's units and one candidate that is not valid ({case})"
        );
    }
}

#[test]
fn the_same_record_in_a_window_that_holds_it_whole_is_valid() {
    let at = 2 * UNIT;
    let image_len = at + 4 * UNIT;
    let mut seen = Vec::new();
    for name in RECORDS {
        let record = vector(name);
        let (len, _) = spans(record);
        // The window ends at the record's last byte, and at the end of its last unit.
        for end in [at + len, at + 2 * UNIT] {
            seen.push((record, end, scan(record.bytes, at, (at, end, image_len))));
        }
    }
    for (record, end, scan) in seen {
        let case = format!("{} in [{at}, {end})", record.name);
        let whole = Finding {
            verdict: Verdict::Valid,
            chunk_crcs: record.chunk_crcs.to_vec(),
            ..truncated(record, at, 0)
        };
        assert_eq!(
            scan.findings,
            [whole],
            "the record the window holds verifies ({case})"
        );
        assert!(
            scan.within(at, end),
            "every read lies inside the window: reads covered [{}, {}) ({case})",
            scan.lowest,
            scan.highest
        );
        assert_eq!(
            scan.counts(),
            Some((1, 1, 1)),
            "one unit examined, one valid candidate ({case})"
        );
    }
}

#[test]
fn a_window_ending_inside_the_header_reports_the_header_truncated_under_the_same_bound() {
    let at = 2 * UNIT;
    let image_len = at + 4 * UNIT;
    let mut seen = Vec::new();
    for name in RECORDS {
        let record = vector(name);
        let (_, header) = spans(record);
        // The window ends after the magic, inside the fixed fields, at their last byte, and one byte before
        // the header's end.
        for cut in [8, 40, 100, header - 1] {
            seen.push((
                record,
                header,
                cut,
                scan(record.bytes, at, (at, at + cut, image_len)),
            ));
        }
    }
    for (record, header, cut, scan) in seen {
        let case = format!("{} cut at {cut} of a {header}-byte header", record.name);
        let [finding] = &scan.findings[..] else {
            panic!(
                "one candidate at the window's start, found {:?} ({case})",
                scan.findings
            );
        };
        let Verdict::Header(HeaderMismatch::Truncated { len, needed }) = finding.verdict else {
            panic!(
                "`Truncated` here means the window ends inside the header, found {:?} ({case})",
                finding.verdict
            );
        };
        assert_eq!(
            len as u64, cut,
            "the header check saw the window's bytes and no more ({case})"
        );
        assert!(
            cut < needed as u64 && needed as u64 <= header,
            "the check needs {needed} bytes, within the header and past the window ({case})"
        );
        assert_eq!(
            (
                finding.offset,
                finding.identity,
                finding.record_len,
                finding.header_crc
            ),
            (at, None, None, None),
            "a header the window cuts verifies nothing ({case})"
        );
        assert!(
            finding.chunk_crcs.is_empty(),
            "no chunk is checked ({case})"
        );
        assert!(
            scan.within(at, at + cut),
            "every read lies inside the window: reads covered [{}, {}) ({case})",
            scan.lowest,
            scan.highest
        );
        assert_eq!(
            scan.counts(),
            Some((1, 1, 0)),
            "one unit, one candidate, none valid ({case})"
        );
    }
}

#[test]
fn a_window_ending_at_the_top_of_the_offset_space_ends_the_scan_without_wrapping() {
    // The last unit-aligned offset: a record there reaches past `u64::MAX`.
    let top = u64::MAX - UNIT + 1;
    let start = top - UNIT;
    let mut seen = Vec::new();
    for name in RECORDS {
        let record = vector(name);
        spans(record);
        seen.push((record, scan(record.bytes, top, (start, u64::MAX, u64::MAX))));
    }
    // An image of zeros over the same window, and a window with no unit-aligned offset at or above its start.
    let zeros = scan(&[], top, (start, u64::MAX, u64::MAX));
    let unaligned = scan(
        vector("mixed").bytes,
        top,
        (u64::MAX - 100, u64::MAX, u64::MAX),
    );
    for (record, scan) in seen {
        let case = format!("{} at {top}", record.name);
        assert_eq!(
            scan.report.as_ref().err(),
            None,
            "the scan ends without an error: a read whose end wraps is refused ({case})"
        );
        assert!(
            scan.within(start, u64::MAX),
            "no read starts below the window's start or wraps: reads covered [{}, {}) ({case})",
            scan.lowest,
            scan.highest
        );
        // The record's end, `top + len`, lies past `u64::MAX`, so the reported end saturates.
        assert_eq!(
            scan.findings,
            [truncated(record, top, u64::MAX)],
            "the verified header's record ends past the window ({case})"
        );
        assert_eq!(
            scan.counts(),
            Some((2, 1, 0)),
            "two units, the last one a truncated candidate ({case})"
        );
    }
    assert_eq!(
        zeros.counts(),
        Some((2, 0, 0)),
        "two units of zeros hold no candidate"
    );
    assert!(zeros.findings.is_empty() && zeros.within(start, u64::MAX));
    assert_eq!(
        unaligned.counts(),
        Some((0, 0, 0)),
        "no unit starts inside the window"
    );
    assert_eq!(
        unaligned.reads, 0,
        "a window with no unit to examine is not read"
    );
}
