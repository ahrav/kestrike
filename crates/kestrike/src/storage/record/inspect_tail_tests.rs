use super::super::tail_page::TailPlace;
use super::super::tail_read_tests::page_of;
use super::compact_header_tests::laid_as;
use super::inspect_tests::scan;
use super::{HeaderMismatch, RecordIdentity, Verdict};

const UNIT: usize = 4096;
const SESSION: u64 = 8;

fn identity(allocation: u64) -> RecordIdentity {
    RecordIdentity {
        key: [allocation as u8; 32],
        allocation,
        session: SESSION,
        version: 3,
    }
}

/// `first` keeps 88 bytes in its row, and the row of `second` is its whole last chunk of 92 bytes.
struct Laid {
    first: Vec<u8>,
    second: Vec<u8>,
}

impl Laid {
    fn new() -> Self {
        let body: Vec<u8> = (0..UNIT).map(|at| (at % 251) as u8).collect();
        let (mut first, header) = laid_as(&identity(11), 0, &body, 8192);
        first.truncate(header + UNIT);
        let (mut second, header) = laid_as(&identity(12), 0, &body, 4096);
        second.truncate(header + UNIT);
        assert_eq!((first.len(), second.len()), (4184, 4188), "premise");
        Self { first, second }
    }

    fn image(&self, page: &[u8]) -> Vec<u8> {
        let mut image = self.first[..UNIT].to_vec();
        image.extend_from_slice(&self.second[..UNIT]);
        image.extend_from_slice(page);
        image
    }

    fn page(&self, session: u64, second: &[u8]) -> Vec<u8> {
        let place = TailPlace::new(500).unwrap();
        page_of(
            place,
            session,
            &[(12, second), (9, &[1; 88]), (11, &self.first[UNIT..])],
        )
    }
}

fn verdicts(image: &[u8], end: usize) -> Vec<Verdict> {
    let scan = scan(image, 0, end as u64);
    let findings = scan.findings.iter();
    findings.map(|finding| finding.verdict).collect()
}

fn lost(second: &Laid, rows: u32) -> Verdict {
    Verdict::Tail {
        index: 1,
        start: 2 * UNIT as u64,
        end: 2 * UNIT as u64,
        tail: 92,
        stored: u32::from_le_bytes(*second.second[88..].first_chunk().unwrap()),
        rows,
    }
}

#[test]
fn a_member_s_last_bytes_are_read_from_its_page_and_the_record_in_the_next_unit_is_found() {
    let laid = Laid::new();
    let image = laid.image(&laid.page(SESSION, &laid.second[UNIT..]));
    let scan = scan(&image, 0, image.len() as u64);
    let facts = scan.findings.iter().map(|finding| {
        (
            finding.offset,
            finding.verdict,
            finding.record_len,
            finding.chunk_len,
        )
    });
    assert_eq!(
        facts.take(2).collect::<Vec<_>>(),
        [
            (0, Verdict::Valid, Some(4184), Some(8192)),
            (UNIT as u64, Verdict::Valid, Some(4188), Some(4096)),
        ]
    );
    assert_eq!((scan.report.candidates, scan.report.valid), (3, 3));
}

#[test]
fn a_member_fails_by_name_where_no_row_in_the_window_completes_it() {
    let laid = Laid::new();
    let good = laid.page(SESSION, &laid.second[UNIT..]);
    let image = laid.image(&good);
    assert_eq!(verdicts(&image, 2 * UNIT)[1], lost(&laid, 0), "no page");

    let mut other = laid.second[UNIT..].to_vec();
    other[91] ^= 1;
    let image = laid.image(&laid.page(SESSION, &other));
    let found = verdicts(&image, image.len());
    assert_eq!(found[..2], [Verdict::Valid, lost(&laid, 1)], "other bytes");

    let image = laid.image(&laid.page(SESSION + 2, &laid.second[UNIT..]));
    assert_eq!(verdicts(&image, image.len())[1], lost(&laid, 0), "session");

    let mut torn = good;
    torn[200] ^= 1;
    let image = laid.image(&torn);
    let found = verdicts(&image, image.len());
    assert_eq!(found[1], lost(&laid, 0), "a page that fails its crc32c");
    let line = found[1].to_string();
    assert!(
        line.starts_with("failed chunk 1 bytes [8192, 8192) and 92 in a tail page stored-crc "),
        "{line}"
    );
}

#[test]
fn a_compact_record_that_shares_no_page_is_refused_at_its_version() {
    let (record, _) = laid_as(&identity(13), 0, &[5; 1000], 8192);
    let version = HeaderMismatch::Version { found: 4 | 2 << 16 };
    assert_eq!(verdicts(&record, UNIT), [Verdict::Header(version)]);
}
