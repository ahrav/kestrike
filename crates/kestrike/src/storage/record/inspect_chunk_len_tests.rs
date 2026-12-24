//! The scan verifies each candidate under the chunk length its own header states.
//!
//! A volume holds records of two chunk lengths: objects under the volume's configured length, and the checkpoint
//! units and delta blocks of its metadata area under one I/O unit.

use super::super::recovery::checkpoint::encode;
use super::super::recovery::checkpoint_tests::{checkpoint, entries};
use super::super::recovery::delta::Record;
use super::super::recovery::delta_tests::{packed, wide};
use super::inspect_verified_tests::record;
use super::{Crc32c, Finding, HeaderMismatch, Verdict, Window, inspect};

const UNIT: usize = 4096;
const OBJECT_CHUNK: u32 = 8192;
const CHUNK_LEN_AT: usize = 80;

fn scan(image: &[u8]) -> (Vec<Finding>, bool) {
    let window = Window::new(0, image.len() as u64, image.len() as u64).unwrap();
    let mut findings = Vec::new();
    let report = inspect(image, window, Crc32c::detect(), |finding| {
        findings.push(finding);
        Ok(())
    })
    .unwrap();
    assert_eq!(report.candidates, findings.len() as u64);
    (findings, report.verified())
}

/// `restated` preserves the header crc computed over the original chunk length.
fn restated(record: &[u8], stated: u32) -> Vec<u8> {
    let mut bytes = record.to_vec();
    bytes[CHUNK_LEN_AT..CHUNK_LEN_AT + 4].copy_from_slice(&stated.to_le_bytes());
    bytes
}

#[test]
fn an_object_record_a_checkpoint_unit_and_a_delta_block_verify_in_one_scan() {
    let units = encode(Crc32c::detect(), checkpoint(5), &entries(3), u32::MAX).unwrap();
    let blocks = packed(0, &[Record::Insert(wide(0, 0, 1))]);
    let object = record(OBJECT_CHUNK, 3, 16, 20_000);
    assert!(
        units.len() >= 2 && !blocks.is_empty(),
        "premise: the checkpoint holds unit 0 and a unit of rows, and the packer sealed a block"
    );
    assert!(
        object.len() > 2 * OBJECT_CHUNK as usize,
        "premise: the object's payload spans more than two chunks"
    );

    let mut image = vec![0; UNIT];
    let mut metadata = Vec::new();
    for unit in units.iter().chain(&blocks) {
        metadata.push(image.len() as u64);
        image.extend_from_slice(&unit[..]);
    }
    let object_at = image.len() as u64;
    image.extend_from_slice(&object);

    let (findings, verified) = scan(&image);
    let seen: Vec<_> = findings
        .iter()
        .map(|f| (f.offset, f.verdict, f.chunk_len))
        .collect();
    let mut expected: Vec<_> = metadata
        .iter()
        .map(|&at| (at, Verdict::Valid, Some(UNIT as u32)))
        .collect();
    expected.push((object_at, Verdict::Valid, Some(OBJECT_CHUNK)));
    assert_eq!(
        seen, expected,
        "each unit of the metadata area verifies under one I/O unit and the object under its own length"
    );
    assert!(verified, "every candidate of the image verifies");

    let prefixes: Vec<_> = findings
        .iter()
        .map(|f| {
            f.identity
                .expect("a verified header names its identity")
                .key[..8]
                .to_vec()
        })
        .collect();
    assert!(
        prefixes[..units.len()].iter().all(|p| p == b"IMGCKCK1")
            && prefixes[units.len()..metadata.len()]
                .iter()
                .all(|p| p == b"IMGCKDL1"),
        "premise: the units carry the checkpoint key and the blocks the delta key: {prefixes:?}"
    );
    let line = |at: usize| findings[at].to_string();
    assert!(
        line(0).contains(" chunk-len 4096 ") && line(0).contains(" kind checkpoint-unit "),
        "{}",
        line(0)
    );
    assert!(
        line(units.len()).contains(" kind delta-block "),
        "{}",
        line(units.len())
    );
    let object_line = line(metadata.len());
    assert!(
        object_line.contains(" chunk-len 8192 ") && object_line.contains(" kind object "),
        "{object_line}"
    );
}

/// A stated length changed behind the seal ends at the chunk parameters or at the header crc, which covers the
/// field: 20,000 body bytes span three chunks of 8,192 bytes and five of 4,096, and 100 span one chunk of either.
#[test]
fn a_changed_stated_length_fails_the_chunk_parameters_or_the_header_crc() {
    let wide = record(OBJECT_CHUNK, 3, 16, 20_000);
    let narrow = record(OBJECT_CHUNK, 4, 16, 100);
    for control in [&wide, &narrow] {
        let (findings, verified) = scan(control);
        assert!(
            verified && findings.len() == 1 && findings[0].chunk_len == Some(OBJECT_CHUNK),
            "the control verifies under its stated length: {findings:?}"
        );
    }

    for stated in [0, 1000, UNIT as u32 + 1] {
        let (findings, verified) = scan(&restated(&wide, stated));
        assert!(
            matches!(
                findings[..],
                [Finding {
                    offset: 0,
                    verdict: Verdict::Header(HeaderMismatch::ChunkParameters { chunk_len, .. }),
                    chunk_len: Some(printed),
                    ..
                }] if chunk_len == stated && printed == stated
            ),
            "a stated length of {stated} is no chunk length of a record: {findings:?}"
        );
        assert!(
            !verified,
            "the report reads unverified, the command's exit 1"
        );
    }

    let (findings, verified) = scan(&restated(&wide, UNIT as u32));
    assert!(
        matches!(
            findings[..],
            [Finding {
                verdict: Verdict::Header(HeaderMismatch::ChunkParameters {
                    chunk_len: 4096,
                    chunk_count: 3
                }),
                ..
            }]
        ),
        "another chunk length derives another chunk count than the header records: {findings:?}"
    );
    assert!(!verified);

    let (findings, verified) = scan(&restated(&narrow, UNIT as u32));
    assert!(
        matches!(
            findings[..],
            [Finding {
                verdict: Verdict::Header(HeaderMismatch::HeaderCrc { .. }),
                chunk_len: Some(4096),
                ..
            }]
        ),
        "the header crc covers the stated length: {findings:?}"
    );
    assert!(!verified);
}

/// 20,016 payload bytes span five chunks of one I/O unit, whose header holds 108 fixed bytes and six table
/// entries; under the 8,192 bytes the record was written with, the header holds four entries.
#[test]
fn a_candidate_that_states_no_chunk_length_is_read_under_one_io_unit() {
    for stated in [0, 1000, UNIT as u32 + 1] {
        let bytes = restated(&record(OBJECT_CHUNK, 3, 16, 20_000), stated);
        let reads = super::inspect_tests::scan(&bytes, 0, bytes.len() as u64).reads;
        assert_eq!(
            reads[..2],
            [(0, 108), (0, 132)],
            "the header read of a candidate that states {stated}"
        );
    }
    let bytes = record(OBJECT_CHUNK, 3, 16, 20_000);
    let reads = super::inspect_tests::scan(&bytes, 0, bytes.len() as u64).reads;
    assert_eq!(
        reads[..2],
        [(0, 108), (0, 124)],
        "the control: the header read under the stated 8,192 bytes"
    );
}

#[test]
fn the_committed_sealed_checkpoint_units_and_delta_blocks_verify_with_their_kinds() {
    let image = [
        &include_bytes!("../recovery/fixtures/checkpoint-sealed-1.slot")[..],
        include_bytes!("../recovery/fixtures/delta-sealed-1.blocks"),
    ]
    .concat();
    let (findings, _) = scan(&image);
    let seen: Vec<_> = findings
        .iter()
        .map(|f| {
            let key = f
                .identity
                .expect("a verified header names its identity")
                .key;
            let line = f.to_string();
            let kind = ["checkpoint-unit", "delta-block", "object"]
                .into_iter()
                .find(|kind| line.contains(&format!(" kind {kind} ")));
            (f.offset, f.verdict, f.chunk_len, key[..8].to_vec(), kind)
        })
        .collect();
    let sealed = |at: u64, prefix: &[u8; 8], kind| {
        (
            at * UNIT as u64,
            Verdict::Valid,
            Some(UNIT as u32),
            prefix.to_vec(),
            Some(kind),
        )
    };
    assert_eq!(
        seen,
        [
            sealed(0, b"IMGCKCS1", "checkpoint-unit"),
            sealed(1, b"IMGCKCS1", "checkpoint-unit"),
            sealed(2, b"IMGCKCS1", "checkpoint-unit"),
            sealed(3, b"IMGCKDS1", "delta-block"),
            sealed(4, b"IMGCKDS1", "delta-block"),
        ]
    );
}
