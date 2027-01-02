use std::cell::{Cell, RefCell};
use std::io;

use super::super::owner_fixture::{Device, narrow};
use super::super::publish_tests::{TRIES, budget, key};
use super::super::volume_fixture::SESSION;
use super::super::writable_tests::reserve;
use super::header::claimed_extent;
use super::inspect::AUTHORITY;
use super::vector_tests::{IDENTITY, VECTORS, Vector, vector};
use super::{
    Crc32c, Finding, HeaderMismatch, Image, RecordConfig, RecordIdentity, Report, Verdict, Window,
    WindowError, inspect,
};
use crate::bind::RELEASE_SCOPE;

const UNIT: usize = 4096;
const CHUNK: u32 = 4096;

struct Tracked<'a> {
    bytes: &'a [u8],
    lowest: Cell<u64>,
    highest: Cell<u64>,
    /// The longest read, in bytes.
    largest: Cell<usize>,
    /// Every read as `(offset, len)`, in order.
    reads: RefCell<Vec<(u64, u64)>>,
}

impl<'a> Tracked<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            lowest: Cell::new(u64::MAX),
            highest: Cell::new(0),
            largest: Cell::new(0),
            reads: RefCell::new(Vec::new()),
        }
    }
}

impl Image for Tracked<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.lowest.set(self.lowest.get().min(offset));
        self.highest
            .set(self.highest.get().max(offset + buf.len() as u64));
        self.largest.set(self.largest.get().max(buf.len()));
        self.reads.borrow_mut().push((offset, buf.len() as u64));
        self.bytes.read_into(buf, offset)
    }
}

fn image() -> (Vec<u8>, Vec<u64>) {
    let mut image = Vec::new();
    let mut offsets = Vec::new();
    for (index, vector) in VECTORS.iter().enumerate() {
        offsets.push(image.len() as u64);
        image.extend_from_slice(vector.bytes);
        image.resize(image.len().next_multiple_of(UNIT), 0);
        if index == 1 {
            image.extend_from_slice(&[0xA5; UNIT]);
        }
    }
    (image, offsets)
}

/// A finished scan: its report, the findings its sink received in order,
/// the lowest and highest image bytes it read and every read it made.
pub(super) struct Scan {
    pub(super) report: Report,
    pub(super) findings: Vec<Finding>,
    lowest: u64,
    highest: u64,
    /// Every read as `(offset, len)`, in order.
    pub(super) reads: Vec<(u64, u64)>,
}

impl Scan {
    /// The text the binary prints after its image line: one line per finding,
    /// then the report.
    fn text(&self) -> String {
        let lines: String = self
            .findings
            .iter()
            .map(|finding| format!("{finding}\n"))
            .collect();
        format!("{lines}{}", self.report)
    }

    /// The report's units, candidates and valid count.
    fn counts(&self) -> (u64, u64, u64) {
        (self.report.units, self.report.candidates, self.report.valid)
    }

    /// The reads that do not lie inside `[start, end)`.
    fn outside(&self, start: u64, end: u64) -> Vec<(u64, u64)> {
        self.reads
            .iter()
            .copied()
            .filter(|&(offset, len)| offset < start || offset + len > end)
            .collect()
    }
}

fn collect(findings: &mut Vec<Finding>) -> impl FnMut(Finding) -> io::Result<()> + '_ {
    |finding| {
        findings.push(finding);
        Ok(())
    }
}

pub(super) fn scan(bytes: &[u8], start: u64, end: u64) -> Scan {
    let tracked = Tracked::new(bytes);
    let window = Window::new(start, end, bytes.len() as u64).unwrap();
    let mut findings = Vec::new();
    let report = inspect(&tracked, window, Crc32c::detect(), collect(&mut findings)).unwrap();
    assert_eq!(report.candidates, findings.len() as u64);
    assert_eq!(
        report.valid,
        findings
            .iter()
            .filter(|finding| finding.verdict == Verdict::Valid)
            .count() as u64
    );
    Scan {
        report,
        findings,
        lowest: tracked.lowest.get(),
        highest: tracked.highest.get(),
        reads: tracked.reads.take(),
    }
}

#[test]
fn the_scan_reports_each_golden_record_with_its_pinned_facts_and_preserves_the_image() {
    let (image, offsets) = image();
    let before = image.clone();
    let scan = scan(&image, 0, image.len() as u64);
    assert_eq!(image, before);
    assert!(scan.lowest == 0 && scan.highest <= image.len() as u64);
    assert_eq!(
        scan.report.units,
        VECTORS.len() as u64 + 1,
        "each record once and the filler unit"
    );
    let expected: Vec<Finding> = VECTORS
        .iter()
        .zip(&offsets)
        .map(|(vector, &offset)| Finding {
            offset,
            verdict: Verdict::Valid,
            identity: Some(IDENTITY),
            lengths: Some((vector.metadata_len, vector.body_len)),
            chunk_len: Some(CHUNK),
            record_len: Some(vector.bytes.len() as u64),
            header_crc: Some(vector.header_crc),
            chunk_crcs: vector.chunk_crcs.to_vec(),
        })
        .collect();
    assert_eq!(scan.findings, expected);
    assert!(scan.report.verified());
    assert_eq!(
        scan.findings[0].to_string(),
        "record at 0 metadata 0 body 0 chunk-len 4096 len 112 kind object key \
         090000000000000000000000000000000000000000000000000000000000003f slot 4 incarnation 1 \
         session 4294991446 version 7 header-crc 8b968813 chunk-crcs [] valid"
    );
    let mixed = VECTORS.iter().position(|v| v.name == "mixed").unwrap();
    let crcs: Vec<String> = VECTORS[mixed]
        .chunk_crcs
        .iter()
        .map(|crc| format!("{crc:08x}"))
        .collect();
    assert!(crcs.len() > 1);
    let line = scan.findings[mixed].to_string();
    assert!(
        line.ends_with(&format!(" chunk-crcs [{}] valid", crcs.join(" "))),
        "{line}"
    );
}

/// Reads `bytes` until the second read at or past `from`, which fails, so a
/// scan finds the magic at `from` and fails inside that candidate.
struct FailingFrom<'a> {
    bytes: &'a [u8],
    from: u64,
    reached: Cell<bool>,
}

impl Image for FailingFrom<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        if offset >= self.from && self.reached.replace(true) {
            return Err(io::ErrorKind::Other.into());
        }
        self.bytes.read_into(buf, offset)
    }
}

#[test]
fn a_read_error_inside_a_candidate_ends_the_scan_after_the_sink_received_the_earlier_findings() {
    let (image, offsets) = image();
    let failing = FailingFrom {
        bytes: &image,
        from: offsets[1],
        reached: Cell::new(false),
    };
    let window = Window::new(0, image.len() as u64, image.len() as u64).unwrap();
    let mut findings = Vec::new();
    let error = inspect(&failing, window, Crc32c::detect(), collect(&mut findings)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    let received: Vec<_> = findings.iter().map(|f| (f.offset, f.verdict)).collect();
    assert_eq!(received, [(offsets[0], Verdict::Valid)]);
}

#[test]
fn a_sink_error_ends_the_scan_before_it_reads_the_next_unit() {
    let (image, offsets) = image();
    let tracked = Tracked::new(&image);
    let window = Window::new(0, image.len() as u64, image.len() as u64).unwrap();
    let mut received = Vec::new();
    let error = inspect(&tracked, window, Crc32c::detect(), |finding| {
        received.push(finding.offset);
        Err(io::ErrorKind::BrokenPipe.into())
    })
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(received, [offsets[0]]);
    assert!(
        tracked.highest.get() <= offsets[1],
        "no read past the first record"
    );
}

#[test]
fn each_damage_class_is_reported_and_a_damaged_record_hides_no_later_one() {
    let (clean, offsets) = image();
    let mixed = offsets[3] as usize;
    let cases = [
        ("version", mixed + 8, 5),
        ("version one", mixed + 8, 1),
        ("version two", mixed + 8, 2),
        ("forged key", mixed + 16, 0x77),
        ("forged allocation", mixed + 48, 0x77),
        ("forged session", mixed + 56, 0x77),
        ("forged cache version", mixed + 64, 0x77),
        ("magic", mixed, b'X'),
        ("forged body length", mixed + 76, 0x71),
        ("header crc", mixed + 12, 0x00),
        ("later chunk", mixed + UNIT + 100, 0x00),
    ];
    for (name, at, byte) in cases {
        let mut image = clean.clone();
        image[at] = byte;
        assert_ne!(image, clean, "{name} changes a byte");
        let before = image.clone();
        let scan = scan(&image, 0, image.len() as u64);
        assert_eq!(image, before, "{name}");
        assert!(scan.highest <= image.len() as u64);
        assert_eq!(scan.report.verified(), name == "magic", "{name}");
        let found = scan
            .findings
            .iter()
            .find(|finding| finding.offset == offsets[3]);
        let Some(found) = found else {
            assert_eq!(
                name, "magic",
                "only a record without its magic is no candidate"
            );
            assert_eq!(scan.findings.len(), VECTORS.len() - 1);
            continue;
        };
        match (name, found.verdict) {
            ("version", Verdict::Header(HeaderMismatch::Version { found: 5 })) => {}
            ("version one", Verdict::Header(HeaderMismatch::Version { found: 1 })) => {}
            ("version two", Verdict::Header(HeaderMismatch::Version { found: 2 })) => {}
            (
                "forged body length",
                Verdict::Header(HeaderMismatch::ExtentLength {
                    expected: 6065,
                    found: 6064,
                }),
            ) => {}
            (
                "forged key" | "forged allocation" | "forged session" | "forged cache version",
                Verdict::Header(HeaderMismatch::HeaderCrc { stored, .. }),
            ) => {
                assert_eq!(stored, 0x6903_BF0D, "{name}")
            }
            ("header crc", Verdict::Header(HeaderMismatch::HeaderCrc { stored, computed })) => {
                assert_eq!((stored, computed), (0x6903_BF00, 0x6903_BF0D))
            }
            (
                "later chunk",
                Verdict::Chunk {
                    index: 1, stored, ..
                },
            ) => {
                assert_eq!(stored, 0xDC43_050F);
                assert_eq!(found.chunk_crcs, vector("mixed").chunk_crcs);
            }
            (name, verdict) => panic!("{name}: {verdict:?}"),
        }
        assert_eq!(
            found.identity.is_some(),
            name == "later chunk",
            "{name}: identity only from a verified header"
        );
        let later = scan
            .findings
            .iter()
            .find(|finding| finding.offset == offsets[4])
            .unwrap();
        assert_eq!(later.verdict, Verdict::Valid, "{name}: the boundary record");
    }
}

#[test]
fn a_record_inside_a_damaged_record_s_claimed_extent_is_found_one_unit_on() {
    let (mut image, offsets) = image();
    let inner = offsets[3] as usize + UNIT;
    let newer = VECTORS[0].bytes;
    image[inner..inner + newer.len()].copy_from_slice(newer);
    let scan = scan(&image, 0, image.len() as u64);
    assert!(matches!(
        scan.findings[3].verdict,
        Verdict::Chunk { index: 1, .. }
    ));
    assert_eq!(
        (scan.findings[4].offset, scan.findings[4].verdict),
        (inner as u64, Verdict::Valid)
    );
    assert_eq!(
        (scan.findings[5].offset, scan.findings[5].verdict),
        (offsets[4], Verdict::Valid)
    );
    assert_eq!(scan.findings.len(), VECTORS.len() + 1);
}

#[test]
fn a_window_ending_inside_a_record_reports_it_truncated_without_reading_past_the_window() {
    let (image, offsets) = image();
    let mixed = offsets[3];
    let inside_header = mixed + 40;
    let header = scan(&image, mixed, inside_header);
    assert!(header.lowest >= mixed && header.highest <= inside_header);
    assert!(matches!(
        header.findings[0].verdict,
        Verdict::Header(HeaderMismatch::Truncated { len: 40, .. })
    ));
    let inside_payload = mixed + 5000;
    let payload = scan(&image, mixed, inside_payload);
    assert!(payload.lowest >= mixed && payload.highest <= inside_payload);
    let record_len = vector("mixed").bytes.len() as u64;
    assert_eq!(
        payload.findings[0].verdict,
        Verdict::Truncated {
            end: mixed + record_len
        }
    );
    assert_eq!(payload.findings[0].identity, Some(IDENTITY));
}

#[test]
fn the_largest_claimed_lengths_read_at_most_the_window_and_outside_windows_refuse() {
    let mut image = VECTORS[0].bytes.to_vec();
    image.resize(2 * UNIT, 0);
    image[72..76].copy_from_slice(&u32::MAX.to_le_bytes());
    image[76..80].copy_from_slice(&u32::MAX.to_le_bytes());
    let largest = scan(&image, 0, image.len() as u64);
    assert!(largest.highest <= image.len() as u64);
    assert_eq!(
        largest.findings[0].verdict,
        Verdict::Header(HeaderMismatch::Lengths {
            metadata_len: u32::MAX,
            body_len: u32::MAX
        })
    );
    assert_eq!(
        Window::new(10, 9, 100),
        Err(WindowError {
            start: 10,
            end: 9,
            len: 100
        })
    );
    assert!(Window::new(0, 101, 100).is_err());
    assert!(Window::new(u64::MAX, u64::MAX, 100).is_err());
    let unaligned = scan(&image, 1, image.len() as u64);
    assert_eq!(
        unaligned.report.units, 1,
        "the scan starts at the next unit"
    );
    assert_eq!(unaligned.lowest, UNIT as u64);
}

/// The fixed fields of a header: the bytes before its chunk table.
const FIXED: u64 = 108;

/// Where the fixed fields hold the body length, a little-endian `u32`.
const BODY_LEN_AT: usize = 76;

/// The body length the rewritten candidate claims.
const CLAIMED_BODY: u32 = 64 << 20;

/// Where every window over a [`bounded_image`] starts: its unit of zeros.
const START: u64 = UNIT as u64;

/// The offset of the first copy of the record in a [`bounded_image`].
const AT: u64 = 2 * UNIT as u64;

/// The golden records whose header holds a chunk table.
const TABLED: [&str; 3] = ["metadata", "mixed", "boundary"];

/// The golden records of two units, whose payload passes the first unit's end.
const LONG: [&str; 2] = ["mixed", "boundary"];

/// One unit of filler, one unit of zeros, `record` at `AT`, `record` again, one unit of filler. A window
/// that starts at the unit of zeros and ends inside the first copy or at its end has bytes of the image on
/// both sides, so a read outside it succeeds and the scan's reads show it.
fn bounded_image(record: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xA5; UNIT];
    bytes.resize(AT as usize, 0);
    for _ in 0..2 {
        bytes.extend_from_slice(record);
        bytes.resize(bytes.len().next_multiple_of(UNIT), 0);
    }
    bytes.resize(bytes.len() + UNIT, 0xA5);
    bytes
}

/// Scans `[START, AT + cut)` of the [`bounded_image`] that holds `record`.
fn scan_to(record: &[u8], cut: u64) -> Scan {
    let bytes = bounded_image(record);
    assert!(
        AT + cut + UNIT as u64 <= bytes.len() as u64,
        "premise: the image's bytes continue past the window"
    );
    scan(&bytes, START, AT + cut)
}

/// The header bytes the fixed fields of `record` claim under the chunk length they state.
fn claimed_header(record: &[u8]) -> u64 {
    let config = RecordConfig { chunk_len: CHUNK }.validate().unwrap();
    claimed_extent(&config, record)
        .expect("premise: the record holds its fixed fields")
        .header_bytes() as u64
}

/// The bytes of `record` with the body length of its fixed fields rewritten to `CLAIMED_BODY`.
fn rewritten(record: &Vector) -> Vec<u8> {
    let mut bytes = record.bytes.to_vec();
    bytes[BODY_LEN_AT..BODY_LEN_AT + 4].copy_from_slice(&CLAIMED_BODY.to_le_bytes());
    bytes
}

/// The finding of `record` at `AT` once its header verified, with `verdict` and the chunks checked.
fn verified(record: &Vector, verdict: Verdict, chunk_crcs: &[u32]) -> Finding {
    Finding {
        offset: AT,
        verdict,
        identity: Some(IDENTITY),
        lengths: Some((record.metadata_len, record.body_len)),
        chunk_len: Some(CHUNK),
        record_len: Some(record.bytes.len() as u64),
        header_crc: Some(record.header_crc),
        chunk_crcs: chunk_crcs.to_vec(),
    }
}

/// The window ends inside the candidate's 108 fixed bytes: every read lies in the window. A window that
/// holds the magic reports the header truncated at the window's length; one that cuts the magic reports
/// no candidate.
#[test]
fn a_window_ending_inside_the_fixed_fields_is_read_no_further() {
    let mut seen = Vec::new();
    for name in TABLED {
        let record = vector(name);
        // The window ends inside the magic, at its end, inside the fixed fields and one byte before
        // their end.
        for cut in [1, 7, 8, 40, FIXED - 1] {
            seen.push((name, cut, scan_to(record.bytes, cut)));
        }
    }
    for (name, cut, scan) in seen {
        let case = format!("{name} cut at {cut} of {FIXED} fixed bytes");
        assert_eq!(
            scan.outside(START, AT + cut),
            [],
            "every read lies inside the window [{START}, {}) ({case})",
            AT + cut
        );
        if cut < 8 {
            assert_eq!(
                (scan.counts(), &scan.findings[..]),
                ((2, 0, 0), &[][..]),
                "a window that cuts the magic holds no candidate ({case})"
            );
            continue;
        }
        let [finding] = &scan.findings[..] else {
            panic!("one candidate at {AT}, found {:?} ({case})", scan.findings);
        };
        assert_eq!(
            (finding.offset, finding.verdict, finding.lengths),
            (
                AT,
                Verdict::Header(HeaderMismatch::Truncated {
                    len: cut as usize,
                    needed: FIXED as usize
                }),
                None
            ),
            "the header check saw the window's bytes and no more, and no length is claimed ({case})"
        );
        assert_eq!(
            scan.counts(),
            (2, 1, 0),
            "two units, one candidate ({case})"
        );
    }
}

#[test]
fn a_claimed_chunk_table_past_the_window_is_a_header_verdict_and_is_not_read() {
    let mut seen = Vec::new();
    for name in TABLED {
        let record = vector(name);
        let header = record.header_bytes as u64;
        assert_eq!(
            claimed_header(record.bytes),
            header,
            "premise: the fixed fields of {name} claim its header"
        );
        assert!(header > FIXED + 1, "premise: {name} has a chunk table");
        // The window ends at the fixed fields' end, one byte into the chunk table and one byte before
        // the header's end.
        for cut in [FIXED, FIXED + 1, header - 1] {
            let golden = Some((record.metadata_len, record.body_len));
            seen.push((
                name.to_string(),
                cut,
                header,
                golden,
                (cut > FIXED).then_some((AT + FIXED, cut - FIXED)),
                scan_to(record.bytes, cut),
            ));
        }
    }
    // The candidate whose rewritten fixed fields claim a longer chunk table than its bytes hold.
    let record = vector("mixed");
    let forged = rewritten(record);
    let (header, held) = (claimed_header(&forged), record.header_bytes as u64);
    assert!(
        header > held + 1 && header < UNIT as u64,
        "premise: the rewritten fixed fields claim a header of {header} bytes, past the {held} \
         bytes of the record's own header and inside its unit"
    );
    // The window ends at the fixed fields' end, at the end of the header the record was sealed with
    // and one byte before the claimed header's end.
    for cut in [FIXED, held, header - 1] {
        let lengths = Some((record.metadata_len, CLAIMED_BODY));
        let name = format!("mixed claiming a body of {CLAIMED_BODY}");
        seen.push((name, cut, header, lengths, None, scan_to(&forged, cut)));
    }
    for (name, cut, header, lengths, table, scan) in seen {
        let case = format!("{name} cut at {cut} of a claimed {header}-byte header");
        assert_eq!(
            scan.outside(START, AT + cut),
            [],
            "every read lies inside the window [{START}, {}): a claimed header that reaches \
             past the window is not read past its end ({case})",
            AT + cut
        );
        let reads: Vec<_> = [(START, FIXED), (AT, FIXED)]
            .into_iter()
            .chain(table)
            .collect();
        assert_eq!(
            scan.reads, reads,
            "each unit's fixed read, then the table bytes of an admitted header, clipped to the \
             window ({case})"
        );
        let [finding] = &scan.findings[..] else {
            panic!("one candidate at {AT}, found {:?} ({case})", scan.findings);
        };
        assert!(
            matches!(finding.verdict, Verdict::Header(_)),
            "a candidate whose claimed header reaches past the window has a header verdict, \
             found {:?} ({case})",
            finding.verdict
        );
        assert_eq!(
            (
                finding.offset,
                finding.lengths,
                finding.identity,
                finding.record_len,
                finding.header_crc,
                &finding.chunk_crcs[..]
            ),
            (AT, lengths, None, None, None, &[][..]),
            "the fixed fields' lengths are reported and nothing is verified ({case})"
        );
        assert_eq!(
            scan.counts(),
            (2, 1, 0),
            "the unit of zeros and the candidate's unit, one candidate, none valid ({case})"
        );
    }
}

/// The window holds the whole header and ends inside the payload: the finding is `Truncated { end }`
/// with `end` the record's true end, no chunk is checked, and every read lies in the window.
#[test]
fn a_window_ending_inside_a_verified_payload_is_truncated_at_the_records_end() {
    let mut seen = Vec::new();
    for name in LONG {
        let record = vector(name);
        let (len, header) = (record.bytes.len() as u64, record.header_bytes as u64);
        assert!(
            len > UNIT as u64 && len <= 2 * UNIT as u64 && header < UNIT as u64,
            "premise: {name} is a record of two units whose header ends inside the first"
        );
        // The window ends at the header's end, one byte into the payload, at the unit boundary inside
        // the payload and one byte before the record's end.
        for cut in [header, header + 1, UNIT as u64, len - 1] {
            seen.push((record, cut, scan_to(record.bytes, cut)));
        }
    }
    for (record, cut, scan) in seen {
        let len = record.bytes.len() as u64;
        let case = format!("{} cut at {cut} of {len} bytes", record.name);
        assert_eq!(
            scan.outside(START, AT + cut),
            [],
            "every read lies inside the window [{START}, {}) ({case})",
            AT + cut
        );
        assert_eq!(
            scan.findings,
            [verified(record, Verdict::Truncated { end: AT + len }, &[])],
            "the verified header's record ends at its true end, past the window ({case})"
        );
        assert_eq!(
            scan.counts(),
            (1 + cut.div_ceil(UNIT as u64), 1, 0),
            "the window's units, one candidate, none valid ({case})"
        );
    }
}

/// The control: the window ends at the record's last byte or at the end of its last unit. The finding is
/// `Valid` with every chunk checked, and every read lies in the window.
#[test]
fn the_same_record_in_a_window_that_holds_it_whole_is_valid() {
    let mut seen = Vec::new();
    for name in TABLED {
        let record = vector(name);
        let len = record.bytes.len() as u64;
        // The window ends at the record's last byte, and at the end of its last unit.
        for cut in [len, len.next_multiple_of(UNIT as u64)] {
            seen.push((record, cut, scan_to(record.bytes, cut)));
        }
    }
    for (record, cut, scan) in seen {
        let case = format!("{} in [{START}, {})", record.name, AT + cut);
        assert_eq!(
            scan.findings,
            [verified(record, Verdict::Valid, record.chunk_crcs)],
            "the record the window holds whole verifies ({case})"
        );
        assert_eq!(
            scan.outside(START, AT + cut),
            [],
            "every read lies inside the window ({case})"
        );
        assert_eq!(
            scan.counts(),
            (2, 1, 1),
            "the unit of zeros and the record, one valid candidate ({case})"
        );
    }
}

struct Zeros {
    lowest: Cell<u64>,
    reads: Cell<u64>,
    /// The offset whose bytes start with the record magic, if any.
    magic_at: Option<u64>,
}

impl Image for Zeros {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        offset.checked_add(buf.len() as u64).unwrap();
        self.lowest.set(self.lowest.get().min(offset));
        self.reads.set(self.reads.get() + 1);
        buf.fill(0);
        if Some(offset) == self.magic_at && buf.len() >= 8 {
            buf[..8].copy_from_slice(b"IMGCREC1");
        }
        Ok(())
    }
}

#[test]
fn a_window_at_the_top_of_the_offset_space_ends_the_scan_without_wrapping() {
    let top = u64::MAX - UNIT as u64 + 1;
    for (start, magic_at, units) in [
        (u64::MAX - 100, None, 0),
        (top - UNIT as u64, None, 2),
        (top - UNIT as u64, Some(top), 2),
    ] {
        let image = Zeros {
            lowest: Cell::new(u64::MAX),
            reads: Cell::new(0),
            magic_at,
        };
        let window = Window::new(start, u64::MAX, u64::MAX).unwrap();
        let mut findings = Vec::new();
        let report = inspect(&image, window, Crc32c::detect(), collect(&mut findings)).unwrap();
        assert_eq!(report.units, units);
        assert!(image.reads.get() == 0 || image.lowest.get() >= start);
        match magic_at {
            None => assert!(findings.is_empty()),
            Some(at) => {
                assert_eq!(findings.len(), 1);
                assert_eq!(findings[0].offset, at);
                assert!(matches!(findings[0].verdict, Verdict::Header(_)));
            }
        }
    }
}

#[test]
fn published_records_are_reported_as_diagnostic_findings_and_the_report_states_both_scopes() {
    let (storage, arena) = narrow(CHUNK, 4, 16384);
    let mut device = Device::new(&storage, &arena);
    let capacity = 1 << 20;
    device.control.write_device(0, &vec![0; capacity]);
    let mut published = Vec::new();
    for (n, name) in [(9, "mixed"), (10, "body")] {
        let fixture = vector(name);
        let mut fill = reserve(
            &storage,
            &key(n),
            fixture.metadata_len as usize,
            fixture.body_len as usize,
        )
        .unwrap();
        device.fill(&mut fill, &fixture.bytes[fixture.header_bytes..]);
        let lease = fill
            .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        published.push((n, lease, fixture));
    }
    let bytes = device.control.device(0, capacity);
    let before = bytes.clone();
    let scan = scan(&bytes, 0, capacity as u64);
    assert_eq!(bytes, before);
    assert!(scan.findings.is_sorted_by_key(|finding| finding.offset));
    published.sort_by_key(|(_, lease, _)| {
        storage.live_pool().unwrap().records()[lease.id().slot_index()]
            .locator()
            .start_unit()
    });
    assert_eq!(scan.findings.len(), published.len(), "{:#?}", scan.findings);
    for ((n, lease, fixture), finding) in published.iter().zip(&scan.findings) {
        let id = lease.id();
        assert_ne!(id.incarnation(), 0, "a claimed slot's incarnation");
        let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();
        let offset = super::super::volume_fixture::device_byte(&storage, locator) as u64;
        let at = offset as usize;
        let stored_crc = u32::from_le_bytes(bytes[at + 12..at + 16].try_into().unwrap());
        let identity = RecordIdentity {
            key: key(*n),
            allocation: (id.slot_index() as u64) << 32 | u64::from(id.incarnation()),
            session: SESSION,
            version: 0,
        };
        assert_eq!(finding.offset, offset);
        assert_eq!(finding.verdict, Verdict::Valid);
        assert_eq!(finding.identity, Some(identity));
        assert_eq!(
            finding.lengths,
            Some((fixture.metadata_len, fixture.body_len))
        );
        assert_eq!(finding.header_crc, Some(stored_crc));
        assert_eq!(finding.chunk_crcs, fixture.chunk_crcs);
    }
    let text = scan.text();
    assert!(text.contains(AUTHORITY), "{text}");
    assert!(text.contains(RELEASE_SCOPE), "{text}");
    let findings = text.replace(AUTHORITY, "").replace(RELEASE_SCOPE, "");
    assert!(
        !findings.contains("live") && !findings.contains("recover"),
        "{text}"
    );
    assert_eq!(
        text.lines().filter(|line| line.ends_with(" valid")).count(),
        2
    );
}

#[test]
fn a_replaced_record_left_on_the_device_is_reported_as_valid_bytes_with_its_old_identity() {
    let (storage, arena) = narrow(CHUNK, 4, 16384);
    let mut device = Device::new(&storage, &arena);
    let capacity = 1 << 20;
    device.control.write_device(0, &vec![0; capacity]);
    let mut published = Vec::new();
    for name in ["mixed", "body"] {
        let fixture = vector(name);
        let mut fill = reserve(
            &storage,
            &key(9),
            fixture.metadata_len as usize,
            fixture.body_len as usize,
        )
        .unwrap();
        device.fill(&mut fill, &fixture.bytes[fixture.header_bytes..]);
        let lease = fill
            .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
            .unwrap();
        let id = lease.id();
        assert_ne!(id.incarnation(), 0, "a claimed slot's incarnation");
        let locator = storage.live_pool().unwrap().records()[id.slot_index()].locator();
        let offset = super::super::volume_fixture::device_byte(&storage, locator) as u64;
        let allocation = (id.slot_index() as u64) << 32 | u64::from(id.incarnation());
        published.push((offset, allocation, fixture));
        drop(lease);
    }
    assert_ne!(
        published[0].0, published[1].0,
        "the replacement lies elsewhere"
    );
    assert_ne!(
        published[0].1, published[1].1,
        "the replacement has another allocation word"
    );
    let bytes = device.control.device(0, capacity);
    let scan = scan(&bytes, 0, capacity as u64);
    // The replaced record and its replacement are the device's two
    // candidates, each counted once.
    assert_eq!((scan.report.candidates, scan.report.valid), (2, 2));
    for (offset, allocation, fixture) in &published {
        let finding = scan
            .findings
            .iter()
            .find(|finding| finding.offset == *offset)
            .unwrap();
        assert_eq!(finding.verdict, Verdict::Valid);
        assert_eq!(
            finding.identity,
            Some(RecordIdentity {
                key: key(9),
                allocation: *allocation,
                session: SESSION,
                version: 0,
            })
        );
        assert_eq!(finding.chunk_crcs, fixture.chunk_crcs);
    }
    let text = scan.text();
    let findings = text.replace(AUTHORITY, "").replace(RELEASE_SCOPE, "");
    assert!(
        !findings.contains("live") && !findings.contains("recover"),
        "{text}"
    );
}

fn named(key: [u8; 32], verdict: Verdict) -> Finding {
    Finding {
        offset: 4096,
        verdict,
        identity: Some(RecordIdentity {
            key,
            allocation: 0,
            session: 0,
            version: 0,
        }),
        lengths: None,
        chunk_len: None,
        record_len: None,
        header_crc: None,
        chunk_crcs: Vec::new(),
    }
}

fn keyed(prefix: &[u8]) -> [u8; 32] {
    let mut key = [0; 32];
    key[..prefix.len()].copy_from_slice(prefix);
    key
}

#[test]
fn a_line_names_its_record_s_kind_by_the_shape_of_the_key() {
    for (prefix, words) in [
        (
            &b"IMGCKCK1\0\0\0\x07"[..],
            " kind checkpoint-unit key 494d47434b434b310000000700",
        ),
        (
            b"IMGCKCS1\x01\0\0\0",
            " kind checkpoint-unit key 494d47434b4353310100000000",
        ),
        (
            b"IMGCKDL1\0\0\0\x0b",
            " kind delta-block key 494d47434b444c310000000b00",
        ),
        (
            b"IMGCKDS1\xff\xff\xff\xff",
            " kind delta-block key 494d47434b445331ffffffff00",
        ),
        (b"IMGCKCK1", " kind object key 494d47434b434b3100000000"),
        (b"IMGCKCS1", " kind object key 494d47434b43533100000000"),
        (b"IMGCKDL1", " kind object key 494d47434b444c3100000000"),
        (b"IMGCKDS1", " kind object key 494d47434b44533100000000"),
        (b"IMGCKCK2\0\0\0\x07", " kind object key 494d47434b434b32"),
        (b"\0IMGCKCK1", " kind object key 00494d47434b434b31"),
        (b"", " kind object key 0000000000000000"),
    ] {
        let line = named(keyed(prefix), Verdict::Valid).to_string();
        assert!(line.contains(words), "{line}");
    }
    for prefix in [b"IMGCKCK1", b"IMGCKCS1", b"IMGCKDL1", b"IMGCKDS1"] {
        for tail in [12, 31] {
            let mut key = keyed(prefix);
            key[11] = 7;
            key[tail] = 1;
            let line = named(key, Verdict::Valid).to_string();
            assert!(
                line.contains(" kind object key 494d47434b"),
                "a nonzero byte {tail} behind the shard: {line}"
            );
        }
    }
    let unnamed = Finding {
        identity: None,
        ..named(keyed(b"IMGCKCK1\0\0\0\x07"), Verdict::Valid)
    };
    assert_eq!(
        unnamed.to_string(),
        "record at 4096 chunk-crcs [] valid",
        "a line whose header named no identity names no kind"
    );
}

/// A checkpoint unit's allocation word holds its capture's number over its unit number, and its line names both so;
/// the golden record's line above holds the words of an object. The values are the header bytes of the two fixtures at
/// the fields' offsets: capture 5 of shard 7, one chunk of 3,980 bytes behind a header of 116.
#[test]
fn a_checkpoint_unit_s_line_names_its_capture_and_its_unit() {
    let lines = |bytes: &[u8]| -> Vec<String> {
        let findings = scan(bytes, 0, bytes.len() as u64).findings;
        findings.iter().map(Finding::to_string).collect()
    };
    let whole = lines(include_bytes!("../recovery/fixtures/checkpoint-1.slot"));
    let sealed = lines(include_bytes!(
        "../recovery/fixtures/checkpoint-sealed-1.slot"
    ));
    assert_eq!(
        [&whole[..], &sealed[..1]].concat(),
        [
            "record at 0 metadata 0 body 3980 chunk-len 4096 len 4096 kind checkpoint-unit key \
             494d47434b434b31000000070000000000000000000000000000000000000000 capture 5 unit 0 \
             session 12884901892 version 5 header-crc 0bd82e10 chunk-crcs [48ff79fd] valid",
            "record at 4096 metadata 0 body 3980 chunk-len 4096 len 4096 kind checkpoint-unit key \
             494d47434b434b31000000070000000000000000000000000000000000000000 capture 5 unit 1 \
             session 12884901892 version 5 header-crc c1201de7 chunk-crcs [0caf958f] valid",
            "record at 8192 metadata 0 body 3980 chunk-len 4096 len 4096 kind checkpoint-unit key \
             494d47434b434b31000000070000000000000000000000000000000000000000 capture 5 unit 2 \
             session 12884901892 version 5 header-crc 549679e8 chunk-crcs [56f0e201] valid",
            "record at 0 metadata 0 body 3980 chunk-len 4096 len 4096 kind checkpoint-unit key \
             494d47434b435331000000070000000000000000000000000000000000000000 capture 5 unit 0 \
             session 12884901892 version 5 header-crc 9970d8b5 chunk-crcs [622c5d27] valid",
        ]
    );
}

#[test]
fn a_verdict_prints_labeled_words_with_its_checksums_in_hex() {
    use HeaderMismatch as H;
    let chunk = Verdict::Chunk {
        index: 2,
        start: 8192,
        end: 12_288,
        stored: 0xDC43_050F,
        computed: 0x0000_BEEF,
    };
    let headers = [
        (
            H::Truncated {
                len: 100,
                needed: 108,
            },
            "truncated len 100 needed 108",
        ),
        (
            H::Magic {
                found: 0x3143_4552_4347_4D58,
            },
            "magic found 3143455243474d58",
        ),
        (H::Version { found: 2 }, "version expected 3 found 2"),
        (
            H::Lengths {
                metadata_len: 64,
                body_len: 6000,
            },
            "lengths metadata-len 64 body-len 6000",
        ),
        (
            H::ExtentLength {
                expected: 6064,
                found: 6063,
            },
            "extent-length expected 6064 found 6063",
        ),
        (
            H::ChunkParameters {
                chunk_len: 4096,
                chunk_count: 1,
            },
            "chunk-parameters chunk-len 4096 chunk-count 1",
        ),
        (
            H::HeaderCrc {
                stored: 0x6903_BF00,
                computed: 0x6903_BF0D,
            },
            "header-crc stored-crc 6903bf00 computed-crc 6903bf0d",
        ),
        (H::Key, "key"),
        (
            H::Allocation {
                expected: 17,
                found: 18,
            },
            "allocation expected 17 found 18",
        ),
        (
            H::Session {
                expected: 19,
                found: 20,
            },
            "session expected 19 found 20",
        ),
        (
            H::CacheVersion {
                expected: 21,
                found: 22,
            },
            "cache-version expected 21 found 22",
        ),
        (
            H::ForeignSession {
                found: 23,
                reader: 24,
            },
            "foreign-session found 23 reader 24",
        ),
        (
            H::ExtentIndex {
                expected: 25,
                found: 26,
            },
            "extent-index expected 25 found 26",
        ),
        (
            H::Offset {
                expected: 27,
                found: 28,
            },
            "offset expected 27 found 28",
        ),
        (
            H::ContextCrc {
                stored: 0x0000_0A0B,
                computed: 0xF000_0000,
            },
            "context-crc stored-crc 00000a0b computed-crc f0000000",
        ),
    ];
    let mut cases = vec![
        (Verdict::Valid, "valid".to_owned()),
        (
            Verdict::Truncated { end: 12_288 },
            "failed truncated record-end 12288".to_owned(),
        ),
        (
            chunk,
            "failed chunk 2 bytes [8192, 12288) stored-crc dc43050f computed-crc 0000beef"
                .to_owned(),
        ),
    ];
    cases
        .extend(headers.map(|(mismatch, words)| {
            (Verdict::Header(mismatch), format!("failed header {words}"))
        }));
    for (verdict, words) in cases {
        assert_eq!(verdict.to_string(), words);
        let line = named(keyed(b""), verdict).to_string();
        assert!(line.ends_with(&format!("chunk-crcs [] {words}")), "{line}");
    }
}

#[test]
fn a_record_of_another_header_version_names_the_version_read_and_what_the_scan_left_unchecked() {
    let (mut image, offsets) = image();
    for &offset in &offsets {
        let at = offset as usize + 8;
        assert_eq!(
            image[at..at + 4],
            [3, 0, 0, 0],
            "premise: a golden record of header version 3"
        );
        image[at] = 5;
    }
    let scan = scan(&image, 0, image.len() as u64);
    assert_eq!(
        (scan.report.candidates, scan.report.valid),
        (VECTORS.len() as u64, 0)
    );
    for finding in &scan.findings {
        let line = finding.to_string();
        assert!(
            line.ends_with(" failed header version expected 3 found 5"),
            "{line}"
        );
    }
    let report = scan.report.to_string();
    let failed = report
        .lines()
        .find(|line| line.starts_with("failed: "))
        .expect("a report with a failed record holds the failed: line");
    for words in [
        "a line with `header version` is of a record under another header version than this inspector reads, as another build's format writes it",
        "the scan checked none of that record's bytes, so it shows no damage there and rules none out",
        "an inspector's --version prints the version it reads behind family=RecordHeader",
    ] {
        assert!(failed.contains(words), "failed: lacks {words:?}: {failed}");
    }
}

#[test]
fn the_report_closes_with_its_labeled_lines_and_adds_failed_behind_a_failed_record() {
    let labels = |scan: &Scan| -> Vec<String> {
        scan.report
            .to_string()
            .lines()
            .map(|line| line.split(' ').next().unwrap().to_owned())
            .collect()
    };
    let (clean, offsets) = image();
    let whole = scan(&clean, 0, clean.len() as u64);
    assert_eq!(
        labels(&whole),
        ["scanned", "roots:", "unseen:", "authority:", "mapper:"]
    );

    let mut damaged = clean.clone();
    damaged[offsets[3] as usize + UNIT + 100] ^= 0xff;
    let failed = scan(&damaged, 0, damaged.len() as u64);
    assert_eq!(
        labels(&failed),
        [
            "scanned",
            "roots:",
            "unseen:",
            "failed:",
            "authority:",
            "mapper:"
        ]
    );
    let line = failed.report.to_string();
    let line = line.lines().nth(3).unwrap();
    for words in [
        "a record the cache freed keeps its bytes until its units are written again",
        "a fill that ended early",
        "cannot tell it from a damaged record in service",
        "a volume read checks every record it serves",
    ] {
        assert!(line.contains(words), "failed: lacks {words:?}: {line}");
    }
}

#[test]
fn the_root_area_is_read_only_through_a_window_from_0_that_holds_all_of_it() {
    let image = vec![0; 9 * UNIT];
    for (start, end, read) in [
        (0, 32_768, true),
        (0, 32_767, false),
        (1, 36_864, false),
        (4096, 36_864, false),
    ] {
        let scan = scan(&image, start, end);
        let area: Vec<_> = scan
            .reads
            .iter()
            .filter(|&&(_, len)| len == 32_768)
            .collect();
        assert_eq!(
            area,
            [&(0, 32_768)][..usize::from(read)],
            "[{start}, {end})"
        );
        assert_eq!(scan.outside(start, end), [], "[{start}, {end})");
        assert_eq!(scan.report.roots.is_some(), read, "[{start}, {end})");
        let text = scan.report.to_string();
        let roots = text.lines().nth(1).unwrap();
        let expected = match read {
            true => {
                "roots: slot A at 0 not whole (invalid); \
                 no slot B: no block from 4096 to 16384 records its offset as its unit"
            }
            false => "roots: not read: the window leaves out bytes of [0, 32768)",
        };
        assert_eq!(roots, expected, "[{start}, {end})");
        let unseen = text.lines().nth(2).unwrap();
        assert!(
            unseen.starts_with("unseen: ") && !unseen.contains("root"),
            "{unseen}"
        );
    }
}

struct RootAreaFails<'a>(&'a [u8]);

impl Image for RootAreaFails<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        if (offset, buf.len()) == (0, 32_768) {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        self.0.read_into(buf, offset)
    }
}

#[test]
fn a_failed_read_of_the_root_area_ends_the_scan_behind_every_finding() {
    let mut image = vec![0; 32_768];
    let mut offsets = Vec::new();
    for (at, name) in [(UNIT, "body"), (3 * UNIT, "mixed")] {
        let bytes = vector(name).bytes;
        image[at..at + bytes.len()].copy_from_slice(bytes);
        offsets.push(at as u64);
    }
    let control = scan(&image, 0, 32_768);
    assert!(
        control.report.roots.is_some() && control.counts() == (7, 2, 2),
        "premise: the scan reads both records and then the root area: {:?}",
        control.report
    );

    let window = Window::new(0, 32_768, 32_768).unwrap();
    let mut findings = Vec::new();
    let result = inspect(
        &RootAreaFails(&image),
        window,
        Crc32c::detect(),
        collect(&mut findings),
    );
    assert_eq!(
        result.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO)),
        "the scan returns the read's own error"
    );
    let seen: Vec<_> = findings.iter().map(|f| (f.offset, f.verdict)).collect();
    assert_eq!(
        seen,
        [(offsets[0], Verdict::Valid), (offsets[1], Verdict::Valid)]
    );
}

struct Rereads<'a> {
    bytes: &'a [u8],
    first: RefCell<Option<[u8; 108]>>,
    reads: RefCell<Vec<(u64, u64)>>,
}

impl Image for Rereads<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        self.reads.borrow_mut().push((offset, buf.len() as u64));
        if (offset, buf.len()) == (0, 108)
            && let Some(first) = self.first.borrow_mut().take()
        {
            buf.copy_from_slice(&first);
            return Ok(());
        }
        self.bytes.read_into(buf, offset)
    }
}

#[test]
fn a_finding_takes_its_fixed_fields_and_its_header_verdict_from_one_read() {
    let body = vector("body");
    let mut image = body.bytes.to_vec();
    image.resize(UNIT, 0);
    let fixed = |edit: &dyn Fn(&mut [u8; 108])| {
        let mut fixed: [u8; 108] = image[..108].try_into().unwrap();
        edit(&mut fixed);
        fixed
    };
    let stated_zero = fixed(&|fixed| fixed[80..84].fill(0));
    let other_split = fixed(&|fixed| {
        fixed[72..76].copy_from_slice(&16u32.to_le_bytes());
        fixed[76..80].copy_from_slice(&2984u32.to_le_bytes());
    });
    for (name, first, reads) in [
        ("a stated chunk length of 0", stated_zero, vec![(0, 108)]),
        (
            "another split of the lengths",
            other_split,
            vec![(0, 108), (108, 8)],
        ),
    ] {
        let rereads = Rereads {
            bytes: &image,
            first: RefCell::new(Some(first)),
            reads: RefCell::new(Vec::new()),
        };
        let window = Window::new(0, UNIT as u64, UNIT as u64).unwrap();
        let mut findings = Vec::new();
        inspect(&rereads, window, Crc32c::detect(), collect(&mut findings)).unwrap();
        let [finding] = &findings[..] else {
            panic!("{name}: one candidate, found {findings:?}");
        };
        assert!(
            matches!(finding.verdict, Verdict::Header(_)),
            "{name}: the fields the first read gave are the ones the verdict checked, so the \
             candidate fails at its header: {finding}"
        );
        assert_eq!(
            *rereads.reads.borrow(),
            reads,
            "{name}: the fixed fields are read once"
        );
    }

    let control = scan(&image, 0, UNIT as u64);
    assert_eq!(
        (control.findings[0].verdict, control.findings[0].lengths),
        (Verdict::Valid, Some((0, 3000))),
        "premise: the image's own record verifies"
    );
}
