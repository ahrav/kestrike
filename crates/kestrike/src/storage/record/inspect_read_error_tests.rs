//! A scan whose image refuses one chunk read.
//!
//! `inspect` calls `sink` with each candidate's finding in offset order, before reading the
//! next unit. The scan returns the first read or `sink` error; `sink` has received every preceding finding.
//!
//! The image holds the one-chunk golden record `body` at offset 0 and, at the next unit boundary, the
//! two-chunk golden record `mixed`, whose header verifies. The scan reads through `Refusing`, an `Image`
//! that keeps every read's offset and length and refuses the reads that start at one chosen offset with an
//! `io::Error` of kind `TimedOut` whose payload names that offset.
//!
//! - `a_refused_chunk_read_of_the_second_record_ends_the_scan_with_that_error_and_no_finding_for_it`: for
//!   each chunk of the second record, the read of that chunk is refused. `inspect` returns the refused
//!   read's own error, the sink has received the first record's `Valid` finding and nothing for the second
//!   record, the refused read is the scan's last read and happened once, and the reads before it are the
//!   reads the unrefused scan makes up to that chunk.
//! - `the_same_image_with_no_refused_read_reports_both_records_valid`: the counterpart. The scan returns `Ok`,
//!   both findings are `Valid` at the two offsets with every chunk crc of the fixtures, and no read is
//!   refused.
//!
//! The offsets the first test refuses are the chunk reads the unrefused scan makes inside the second record:
//! its reads that start past the record's first byte, one per chunk of the header's table, tiling the payload.
//!
//! Each test copies what the scan returned and what the image saw into plain values and asserts afterwards.

use std::cell::RefCell;
use std::io;

use super::vector_tests::{Vector, vector};
use super::{Crc32c, Image, RecordConfig, Report, Verdict, Window, inspect};

const UNIT: usize = 4096;
const CHUNK: u32 = 4096;

/// The payload of the error a refused read returns: the offset the read started at.
#[derive(Debug, PartialEq, Eq)]
struct Refused(u64);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the read at {} is refused", self.0)
    }
}

impl std::error::Error for Refused {}

/// An image that refuses every read starting at `refuse` and serves the others from `bytes`.
struct Refusing<'a> {
    bytes: &'a [u8],
    refuse: Option<u64>,
    /// Every read the scan asked for, in order: its offset, its length and whether it was refused.
    reads: RefCell<Vec<(u64, usize, bool)>>,
}

impl Image for Refusing<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let refused = self.refuse == Some(offset);
        self.reads.borrow_mut().push((offset, buf.len(), refused));
        if refused {
            return Err(io::Error::new(io::ErrorKind::TimedOut, Refused(offset)));
        }
        self.bytes.read_into(buf, offset)
    }
}

#[unit_fixture]
/// The image and the offset of its second record: `first`, zero padding to the unit boundary, `second`,
/// zero padding to the unit boundary.
fn image(first: &Vector, second: &Vector) -> (Vec<u8>, u64) {
    let mut image = first.bytes.to_vec();
    image.resize(image.len().next_multiple_of(UNIT), 0);
    let offset = image.len() as u64;
    image.extend_from_slice(second.bytes);
    image.resize(image.len().next_multiple_of(UNIT), 0);
    (image, offset)
}

/// What one scan of the whole image returned and what its image and its sink saw.
struct Observed {
    /// The report, or the kind and the `Refused` payload of the error the scan returned.
    outcome: Result<Report, (io::ErrorKind, Option<Refused>)>,
    /// Each finding the sink received, in order: its offset, its verdict and its chunk crcs.
    findings: Vec<(u64, Verdict, Vec<u32>)>,
    reads: Vec<(u64, usize, bool)>,
}

fn observe(bytes: &[u8], refuse: Option<u64>) -> Observed {
    let config = RecordConfig { chunk_len: CHUNK }
        .validate()
        .expect("a valid chunk length");
    let window = Window::new(0, bytes.len() as u64, bytes.len() as u64).expect("the whole image");
    let image = Refusing {
        bytes,
        refuse,
        reads: RefCell::new(Vec::new()),
    };
    let mut findings = Vec::new();
    let outcome = inspect(&image, window, Crc32c::detect(), &config, |finding| {
        findings.push((finding.offset, finding.verdict, finding.chunk_crcs));
        Ok(())
    })
    .map_err(|error| {
        let kind = error.kind();
        let payload = error
            .into_inner()
            .and_then(|inner| inner.downcast::<Refused>().ok());
        (kind, payload.map(|refused| *refused))
    });
    Observed {
        outcome,
        findings,
        reads: image.reads.into_inner(),
    }
}

#[unit_fixture]
/// The offset and length of each chunk read of `record`, whose header starts at `offset`, as a scan with
/// no refused read made them: the reads that start past the header's first byte. They are one read per
/// chunk of the header's table and tile the record's payload in order.
fn chunk_reads(clean: &Observed, record: &Vector, offset: u64) -> Vec<(u64, usize)> {
    let chunks: Vec<(u64, usize)> = clean
        .reads
        .iter()
        .filter(|&&(read, ..)| read > offset)
        .map(|&(read, len, _)| (read, len))
        .collect();
    assert_eq!(chunks.len(), record.chunk_count as usize, "{chunks:?}");
    let mut next = offset + record.header_bytes as u64;
    for &(read, len) in &chunks {
        assert_eq!(read, next, "the chunk reads tile the payload: {chunks:?}");
        next += len as u64;
    }
    assert_eq!(next, offset + record.bytes.len() as u64, "{chunks:?}");
    chunks
}

#[test]
fn a_refused_chunk_read_of_the_second_record_ends_the_scan_with_that_error_and_no_finding_for_it() {
    let (first, second) = (vector("body"), vector("mixed"));
    let (bytes, offset) = image(first, second);
    let clean = observe(&bytes, None);
    let chunks = chunk_reads(&clean, second, offset);
    assert!(
        chunks.len() >= 2,
        "the second record has a first chunk and a later one"
    );
    for (index, &(at, _)) in chunks.iter().enumerate() {
        let observed = observe(&bytes, Some(at));
        let refused: Vec<usize> = observed
            .reads
            .iter()
            .enumerate()
            .filter_map(|(position, &(.., refused))| refused.then_some(position))
            .collect();
        let reached = clean
            .reads
            .iter()
            .position(|&(read, ..)| read == at)
            .expect("the unrefused scan reads this chunk");
        assert_eq!(
            (refused.first(), &observed.reads[..reached]),
            (Some(&reached), &clean.reads[..reached]),
            "chunk {index}: the scan reaches the refused read after the reads of the unrefused scan"
        );
        assert_eq!(
            observed.outcome,
            Err((io::ErrorKind::TimedOut, Some(Refused(at)))),
            "chunk {index}: the scan returns the error of the refused chunk read"
        );
        assert_eq!(
            observed.findings,
            [(0, Verdict::Valid, first.chunk_crcs.to_vec())],
            "chunk {index}: the sink holds the first record's finding and none for the second record"
        );
        assert_eq!(
            observed.reads.len(),
            reached + 1,
            "chunk {index}: the scan reads nothing after the refused read: {:?}",
            observed.reads
        );
    }
}

#[test]
fn the_same_image_with_no_refused_read_reports_both_records_valid() {
    let (first, second) = (vector("body"), vector("mixed"));
    let (bytes, offset) = image(first, second);
    let observed = observe(&bytes, None);
    let chunks = chunk_reads(&observed, second, offset);
    assert_eq!(chunks.len(), second.chunk_crcs.len());
    assert!(
        observed.reads.iter().all(|&(.., refused)| !refused),
        "{:?}",
        observed.reads
    );
    let report = observed.outcome.expect("no read is refused");
    assert_eq!((report.units, report.candidates, report.valid), (2, 2, 2));
    assert_eq!(
        observed.findings,
        [
            (0, Verdict::Valid, first.chunk_crcs.to_vec()),
            (offset, Verdict::Valid, second.chunk_crcs.to_vec()),
        ]
    );
}
