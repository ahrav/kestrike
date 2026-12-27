//! The hints a reader gives its image ahead of its reads (HINTED-AHEAD of `inspect`), over an image that notes
//! each hint and each read in the order the reader made them. The cases write the rule's two figures out: a
//! hint holds 131,072 bytes, and a reader's hints end 4,194,304 bytes or more past the place it stands on, or
//! at the end of what it reads.
//!
//! - `a_scan_hints_each_byte_of_its_window_once_and_ahead_of_its_read`: a window from byte 5,000 to 1,000
//!   bytes short of an image of 6 MiB, whose first unit begins a valid record of 49 units, takes 48 hints
//!   that begin at 8,192, each where the one before it ended, the last cut at the window's end; the first 32
//!   stand ahead of the first read, and every read lies below the hints given ahead of it and less than a
//!   hint and the lead behind their end.
//! - `a_reader_hints_until_its_hints_end_the_lead_past_it_or_at_the_end_of_its_bytes`: the rule's boundaries,
//!   called alone: one byte short of the lead takes one hint and the lead itself none, a reader that stands
//!   past its hints hints from where it stands, and the last hint is cut at the end.

use std::cell::RefCell;
use std::io;

use super::inspect::hint_ahead;
use super::inspect_verified_tests::record;
use super::{Crc32c, Image, Verdict, Window, inspect};

const UNIT: u64 = 4096;
/// The bytes of one hint.
const HINT: u64 = 131_072;
/// How far past its place a reader's hints end at the least.
const LEAD: u64 = 4_194_304;

/// What a reader asked of its image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// A hint of `len` bytes at `offset`.
    Ahead { offset: u64, len: u64 },
    /// A read of `len` bytes at `offset`.
    Read { offset: u64, len: u64 },
}

/// An image over `bytes` that notes each hint and each read in the order it took them.
pub(super) struct Noted<'a> {
    bytes: &'a [u8],
    asked: RefCell<Vec<Asked>>,
}

impl<'a> Noted<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            asked: RefCell::default(),
        }
    }

    /// Each hint as `(offset, len)`, in order.
    pub(super) fn hints(&self) -> Vec<(u64, u64)> {
        let hint = |asked: &Asked| match *asked {
            Asked::Ahead { offset, len } => Some((offset, len)),
            Asked::Read { .. } => None,
        };
        self.asked.borrow().iter().filter_map(hint).collect()
    }

    /// Holds each read to the hints given ahead of it, for a reader of the bytes below `end`: the read lies
    /// below their end, and they end at `end` or less than a hint and the lead past the read's first byte.
    /// Returns the count of reads.
    pub(super) fn held(&self, end: u64) -> usize {
        let (mut hinted, mut reads) = (0, 0);
        for asked in self.asked.borrow().iter() {
            match *asked {
                Asked::Ahead { offset, len } => hinted = offset + len,
                Asked::Read { offset, len } => {
                    reads += 1;
                    assert!(
                        offset + len <= hinted,
                        "the read of {len} bytes at {offset} passes the hints, which end at {hinted}"
                    );
                    assert!(
                        hinted == end || hinted < offset + LEAD + HINT,
                        "at the read at {offset} the hints end at {hinted}, a hint or more past the lead"
                    );
                }
            }
        }
        reads
    }
}

impl Image for Noted<'_> {
    fn read_into(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let len = buf.len() as u64;
        self.asked.borrow_mut().push(Asked::Read { offset, len });
        self.bytes.read_into(buf, offset)
    }

    fn ahead(&self, offset: u64, len: u64) {
        self.asked.borrow_mut().push(Asked::Ahead { offset, len });
    }
}

#[test]
fn a_scan_hints_each_byte_of_its_window_once_and_ahead_of_its_read() {
    const LEN: u64 = 6 << 20;
    let (start, end) = (5_000, LEN - 1_000);
    let valid = record(4096, 1, 16, 200_000);
    assert_eq!(
        valid.len() as u64,
        49 * UNIT,
        "premise: the record fills 49 units, so the scan steps over 48"
    );
    let mut image = vec![0; LEN as usize];
    image[2 * UNIT as usize..][..valid.len()].copy_from_slice(&valid);
    let noted = Noted::new(&image);
    let window = Window::new(start, end, LEN).unwrap();
    let mut findings = Vec::new();
    let report = inspect(&noted, window, Crc32c::detect(), |finding| {
        findings.push((finding.offset, finding.verdict));
        Ok(())
    })
    .expect("the image reads");
    assert_eq!(findings, [(2 * UNIT, Verdict::Valid)]);
    // The units from 8,192 to the window's end, less the 48 the record carried the scan over.
    assert_eq!(report.units, (end - 2 * UNIT).div_ceil(UNIT) - 48);

    // 48 hints: 47 whole ones from 8,192 and the 121,880 bytes that are left below the window's end.
    let expected: Vec<(u64, u64)> = (0..48)
        .map(|at| (2 * UNIT + at * HINT, if at < 47 { HINT } else { 121_880 }))
        .collect();
    assert_eq!(
        expected.last().map(|&(offset, len)| offset + len),
        Some(end)
    );
    assert_eq!(noted.hints(), expected);

    // The first read stands behind the 32 hints that reach the lead past the first unit.
    let first_read = noted
        .asked
        .borrow()
        .iter()
        .position(|asked| matches!(asked, Asked::Read { .. }));
    assert_eq!(first_read, Some(32));
    assert!(noted.held(end) > 1_000);
}

#[test]
fn a_reader_hints_until_its_hints_end_the_lead_past_it_or_at_the_end_of_its_bytes() {
    let hinted_by = |end: u64, offset: u64, hinted: u64| {
        let noted = Noted::new(&[]);
        let ends = hint_ahead(&noted, end, offset, hinted);
        (noted.hints(), ends)
    };
    // Hints that end the lead past the reader's place are enough, and one byte short of it is not.
    assert_eq!(hinted_by(u64::MAX, 0, LEAD), (vec![], LEAD));
    assert_eq!(
        hinted_by(u64::MAX, 0, LEAD - 1),
        (vec![(LEAD - 1, HINT)], LEAD - 1 + HINT)
    );
    assert_eq!(
        hinted_by(u64::MAX, UNIT, LEAD),
        (vec![(LEAD, HINT)], LEAD + HINT)
    );
    // A reader past its hints hints from its own place, and the last hint ends at the end.
    assert_eq!(
        hinted_by(1_300_000, 1_000_000, HINT),
        (
            vec![(1_000_000, HINT), (1_131_072, HINT), (1_262_144, 37_856)],
            1_300_000
        )
    );
    // Hints that reached the end are followed by none.
    assert_eq!(
        hinted_by(1_300_000, 1_004_096, 1_300_000),
        (vec![], 1_300_000)
    );
}
