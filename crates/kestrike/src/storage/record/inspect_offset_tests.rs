use super::super::geometry::EXTENT_PAYLOAD;
use super::header_tests::{CHUNK, IDENTITY, WRONG_OFFSET, config, extent_record};
use super::vector_tests::VECTORS;
use super::{
    Crc32c, ExpectedHeader, ExtentPosition, Finding, HeaderMismatch, Report, Verdict, Window,
    claim_header, encode_header, inspect, verify_header,
};

const UNIT: usize = 4096;
const RECOVERY: [(&str, &[u8], u64); 4] = [
    (
        "checkpoint-1.slot",
        include_bytes!("../recovery/fixtures/checkpoint-1.slot"),
        3,
    ),
    (
        "delta-1.blocks",
        include_bytes!("../recovery/fixtures/delta-1.blocks"),
        2,
    ),
    (
        "checkpoint-sealed-1.slot",
        include_bytes!("../recovery/fixtures/checkpoint-sealed-1.slot"),
        3,
    ),
    (
        "delta-sealed-1.blocks",
        include_bytes!("../recovery/fixtures/delta-sealed-1.blocks"),
        2,
    ),
];

fn scanned(bytes: &[u8]) -> (Report, Vec<Finding>) {
    let mut image = bytes.to_vec();
    image.resize(image.len().next_multiple_of(UNIT), 0);
    let len = image.len() as u64;
    let window = Window::new(0, len, len).expect("the whole image");
    let mut findings = Vec::new();
    let report = inspect(&image[..], window, Crc32c::detect(), |finding| {
        findings.push(finding);
        Ok(())
    })
    .expect("no read fails");
    (report, findings)
}

fn offset(expected: u64, found: u64) -> Verdict {
    Verdict::Header(HeaderMismatch::Offset { expected, found })
}

#[test]
fn a_first_extent_resealed_at_the_second_extent_s_offset_fails_the_scan_at_its_offset() {
    let crc = Crc32c::detect();
    let mut record = extent_record(&config(), 10, 3 * CHUNK, ExtentPosition::FIRST, 5);
    let (report, findings) = scanned(&record.bytes);
    assert_eq!(
        (report.candidates, report.valid, findings[0].verdict),
        (1, 1, Verdict::Valid),
        "premise: the record sealed at index 0 and offset 0 scans valid"
    );
    encode_header(
        crc,
        &record.layout,
        &IDENTITY,
        WRONG_OFFSET,
        &mut record.bytes,
    )
    .expect("room for the header");
    assert!(
        claim_header(crc, &config(), &record.bytes).is_ok(),
        "premise: the claim takes the stored offset as recorded"
    );
    let expected = ExpectedHeader {
        position: ExtentPosition::FIRST,
        identity: IDENTITY,
        reader: IDENTITY.session,
        len_units: record.layout.record_units() as u32,
        lengths: None,
    };
    assert_eq!(
        verify_header(crc, &config(), &record.bytes, &expected).err(),
        Some(HeaderMismatch::Offset {
            expected: 0,
            found: 253_952
        }),
        "premise: a volume read refuses the record at its offset"
    );
    let (report, findings) = scanned(&record.bytes);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].verdict, offset(0, 253_952));
    assert!(
        findings[0]
            .to_string()
            .ends_with(" chunk-crcs [] failed header offset expected 0 found 253952"),
        "{}",
        findings[0]
    );
    assert_eq!((report.candidates, report.valid), (1, 0));
    assert!(!report.whole() && !report.verified());
}

#[test]
fn a_later_extent_scans_valid_at_its_index_s_offset_and_fails_at_another() {
    let crc = Crc32c::detect();
    assert_eq!(EXTENT_PAYLOAD, 253_952);
    let body = 253_952 + 2 * CHUNK;
    let second = ExtentPosition {
        index: 1,
        offset: 253_952,
    };
    let mut record = extent_record(&config(), 10, body, second, 7);
    let (report, findings) = scanned(&record.bytes);
    assert_eq!(
        (report.candidates, report.valid, findings[0].verdict),
        (1, 1, Verdict::Valid),
        "the second extent stores the offset its index gives"
    );
    for (stored, found) in [(0, 0), (253_951, 253_951), (2 * 253_952, 507_904)] {
        let elsewhere = ExtentPosition {
            index: 1,
            offset: stored,
        };
        encode_header(crc, &record.layout, &IDENTITY, elsewhere, &mut record.bytes)
            .expect("room for the header");
        assert!(claim_header(crc, &config(), &record.bytes).is_ok());
        let (report, findings) = scanned(&record.bytes);
        assert_eq!(findings[0].verdict, offset(253_952, found), "{stored}");
        assert_eq!((report.candidates, report.valid), (1, 0), "{stored}");
    }
}

#[test]
fn every_committed_record_fixture_scans_valid() {
    for vector in &VECTORS {
        let (report, findings) = scanned(vector.bytes);
        assert_eq!(
            (report.candidates, report.valid),
            (1, 1),
            "{}: {findings:?}",
            vector.name
        );
    }
    for (name, bytes, records) in RECOVERY {
        let (report, findings) = scanned(bytes);
        assert_eq!(
            (report.candidates, report.valid),
            (records, records),
            "{name}: {findings:?}"
        );
    }
}
