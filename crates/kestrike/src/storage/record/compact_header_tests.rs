//! These tests check version 4 headers against records built from the format offsets using bitwise CRC32C.

use super::fuzz_tests::crc32c as bitwise;
use super::header::{claim_header, header_crc};
use super::vector_tests::IDENTITY;
use super::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity,
    RecordLayout, ValidRecordConfig, check_header, encode_header, verify_header,
};

const UNIT: usize = 4096;
const CHUNK: u32 = 8192;
const WORD: usize = 8;
const HEADER_CRC: usize = 12;
const KEY: usize = 16;
const ALLOCATION: usize = 48;
const SESSION: usize = 56;
const CACHE_VERSION: usize = 64;
const METADATA_LEN: usize = 72;
const BODY_LEN: usize = 76;
const CONTEXT_CRC: usize = 80;
const TABLE: usize = 84;

fn config_of(chunk_len: u32) -> ValidRecordConfig {
    RecordConfig { chunk_len }.validate().expect("valid")
}

fn payload(len: usize) -> Vec<u8> {
    (0..len).map(|at| ((at * 7 + 3) % 251) as u8).collect()
}

fn windows_with_payload(header: usize, payload: usize, chunk: usize) -> usize {
    (0..=(header + payload) / chunk)
        .filter(|window| {
            (window * chunk).max(header) < ((window + 1) * chunk).min(header + payload)
        })
        .count()
}

fn chunk_count(payload: usize, chunk: usize) -> usize {
    let own = |count: &usize| windows_with_payload(TABLE + 4 * count, payload, chunk) == *count;
    let counts: Vec<usize> = (0..=64usize).filter(own).collect();
    assert_eq!(counts.len(), 1, "one count is its own header's");
    counts[0]
}

fn put(bytes: &mut [u8], at: usize, field: &[u8]) {
    bytes[at..at + field.len()].copy_from_slice(field);
}

fn context_crc(record: &[u8], header: usize, payload: usize) -> u32 {
    let mut context = record[WORD..WORD + 4].to_vec();
    context.extend_from_slice(&record[KEY..CONTEXT_CRC]);
    context.extend_from_slice(&record[header..header + payload]);
    bitwise(&context)
}

fn seal(record: &mut [u8], header: usize) {
    put(record, HEADER_CRC, &[0; 4]);
    let sealed = bitwise(&record[..header]);
    put(record, HEADER_CRC, &sealed.to_le_bytes());
}

fn laid(metadata_len: u32, body_len: u32, chunk: u32) -> (Vec<u8>, usize) {
    let bytes = payload((metadata_len + body_len) as usize);
    laid_as(&IDENTITY, metadata_len, &bytes, chunk)
}

pub(in crate::storage) fn laid_as(
    identity: &RecordIdentity,
    metadata_len: u32,
    bytes: &[u8],
    chunk: u32,
) -> (Vec<u8>, usize) {
    let len = bytes.len();
    let body_len = len as u32 - metadata_len;
    let count = chunk_count(len, chunk as usize);
    let header = TABLE + 4 * count;
    let mut record = vec![0; (header + len).div_ceil(UNIT).max(1) * UNIT];
    put(&mut record, 0, b"IMGCREC1");
    let word = 4 | (chunk / UNIT as u32) << 16;
    put(&mut record, WORD, &word.to_le_bytes());
    put(&mut record, KEY, &identity.key);
    put(&mut record, ALLOCATION, &identity.allocation.to_le_bytes());
    put(&mut record, SESSION, &identity.session.to_le_bytes());
    put(&mut record, CACHE_VERSION, &identity.version.to_le_bytes());
    put(&mut record, METADATA_LEN, &metadata_len.to_le_bytes());
    put(&mut record, BODY_LEN, &body_len.to_le_bytes());
    put(&mut record, header, bytes);
    for index in 0..count {
        let start = (index * chunk as usize).max(header);
        let end = ((index + 1) * chunk as usize).min(header + len);
        let sum = bitwise(&record[start..end]);
        put(&mut record, TABLE + 4 * index, &sum.to_le_bytes());
    }
    let sum = context_crc(&record, header, len);
    put(&mut record, CONTEXT_CRC, &sum.to_le_bytes());
    seal(&mut record, header);
    (record, header)
}

fn expected(len_units: usize) -> ExpectedHeader {
    ExpectedHeader {
        position: ExtentPosition::FIRST,
        identity: IDENTITY,
        reader: IDENTITY.session,
        len_units: len_units as u32,
        lengths: None,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

const REFERENCE: [(u32, u32, &str, &[u32]); 3] = [
    (
        0,
        0,
        "494d474352454331040002005a9347d7090000000000000000000000000000000000000000000000000000000000003f0100000004000000565e0000010000000700000000000000000000000000000006fa2650",
        &[],
    ),
    (
        0,
        3990,
        "494d474352454331040002007c2e4f65090000000000000000000000000000000000000000000000000000000000003f0100000004000000565e000001000000070000000000000000000000960f00009faf26213c4ae137",
        &[0x37E1_4A3C],
    ),
    (
        64,
        12000,
        "494d4743524543310400020013b11a66090000000000000000000000000000000000000000000000000000000000003f0100000004000000565e000001000000070000000000000040000000e02e00008f2a89617a2ea5e75d8abbbe",
        &[0xE7A5_2E7A, 0xBEBB_8A5D],
    ),
];

#[test]
fn a_header_of_version_4_laid_out_by_hand_verifies_with_every_chunk() {
    let (crc, config) = (Crc32c::detect(), config_of(CHUNK));
    for (metadata_len, body_len, header_hex, chunk_crcs) in REFERENCE {
        let (record, header) = laid(metadata_len, body_len, CHUNK);
        assert_eq!(hex(&record[..header]), header_hex, "the reference bytes");
        assert_eq!(header, TABLE + 4 * chunk_crcs.len());
        let units = record.len() / UNIT;
        let verified = verify_header(crc, &config, &record, &expected(units))
            .unwrap_or_else(|mismatch| panic!("body {body_len}: {mismatch:?}"));
        for (index, sum) in chunk_crcs.iter().enumerate() {
            assert_eq!(verified.chunk_crc(index as u32), *sum, "chunk {index}");
        }
        let layout = RecordLayout::from_header(crc, &config, &record, units as u32)
            .unwrap_or_else(|mismatch| panic!("body {body_len}: {mismatch:?}"));
        let len = u64::from(metadata_len + body_len);
        assert_eq!(
            (
                layout.header_bytes(),
                layout.chunk_count() as usize,
                layout.payload_len(),
                layout.record_units() as usize,
            ),
            (header, chunk_crcs.len(), len, units)
        );
        for index in 0..layout.chunk_count() {
            let span = layout.chunk(index).expect("a chunk of the layout");
            let bytes = &record[header + span.start as usize..header + span.end as usize];
            assert_eq!(verified.verify_chunk(crc, index, bytes), Ok(()));
        }
        let claimed = claim_header(crc, &config, &record)
            .unwrap_or_else(|mismatch| panic!("body {body_len}: {mismatch:?}"));
        assert_eq!((claimed.identity, claimed.layout), (IDENTITY, layout));
    }
}

#[test]
fn a_body_of_3990_bytes_fills_one_unit_under_version_4() {
    let (crc, config) = (Crc32c::detect(), config_of(CHUNK));
    let (record, header) = laid(0, 3990, CHUNK);
    assert_eq!((record.len(), header), (UNIT, 88));
    assert!(verify_header(crc, &config, &record, &expected(1)).is_ok());
    assert_eq!(
        verify_header(crc, &config, &record, &expected(2)).err(),
        Some(HeaderMismatch::Lengths {
            metadata_len: 0,
            body_len: 3990
        })
    );
}

#[test]
fn a_record_of_4096_bytes_ends_88_bytes_behind_its_one_unit() {
    let (crc, config) = (Crc32c::detect(), config_of(CHUNK));
    let (record, header) = laid(0, 4096, CHUNK);
    assert_eq!(
        hex(&record[..header]),
        "494d47435245433104000200d4419a87090000000000000000000000000000000000000000000000000000000000003f0100000004000000565e000001000000070000000000000000000000001000006b99172bbf5b1b7c",
        "the reference bytes"
    );
    let lengths = Err(HeaderMismatch::Lengths {
        metadata_len: 0,
        body_len: 4096,
    });
    let layout = config
        .claimed_apart(&record, 1, 88)
        .expect("one unit and 88 bytes");
    assert_eq!(
        (layout.header_bytes(), layout.record_len()),
        (88, 4096 + 88)
    );
    for (units, tail) in [(1, 87), (1, 89), (2, 88), (0, 88), (1, 0), (1, 129)] {
        assert_eq!(
            config.claimed_apart(&record, units, tail),
            lengths,
            "{units} {tail}"
        );
    }
    assert_eq!(config.claimed_layout(&record, 0, 1, None), lengths);
    assert_eq!(config.claimed_layout(&record, 0, 2, None), Ok(layout));
    let first = &record[..UNIT];
    let computed = header_crc(crc, &first[..header]);
    let verified = check_header(crc, first, &layout, &expected(1), computed).expect("verifies");
    assert_eq!(verified.chunk_crc(0), 0x7C1B_5BBF);
    let span = layout.chunk(0).expect("one chunk");
    let payload = &record[header + span.start as usize..header + span.end as usize];
    assert_eq!(verified.verify_chunk(crc, 0, payload), Ok(()));
    let wide = super::vector_tests::VECTORS[2].bytes;
    assert_eq!(
        config_of(4096).claimed_apart(wide, 1, 88),
        Err(HeaderMismatch::Version { found: 3 })
    );
}

#[test]
fn a_version_4_record_is_of_another_format_under_another_chunk_length_alone() {
    let crc = Crc32c::detect();
    let (record, header) = laid(64, 12000, CHUNK);
    assert!(!config_of(CHUNK).other_format(crc, &record));
    assert!(config_of(4096).other_format(crc, &record));
    let mut damaged = record.clone();
    damaged[header + 7] ^= 0xFF;
    assert_ne!(damaged[CONTEXT_CRC..TABLE], CHUNK.to_le_bytes());
    assert!(!config_of(CHUNK).other_format(crc, &damaged));
    let mut later = record.clone();
    put(&mut later, WORD, &0x0002_0005u32.to_le_bytes());
    assert!(config_of(CHUNK).other_format(crc, &later));
    let mut shorter = record.clone();
    put(&mut shorter, WORD, &0x0001_0004u32.to_le_bytes());
    assert!(
        !config_of(CHUNK).other_format(crc, &shorter),
        "a chunk length under which the header's own checksum fails is a damaged one",
    );
}

#[test]
fn each_forged_field_of_a_version_4_header_yields_its_own_mismatch() {
    let (crc, config) = (Crc32c::detect(), config_of(CHUNK));
    let (record, header) = laid(64, 12000, CHUNK);
    let units = record.len() / UNIT;
    let lengths = |body_len: u32| {
        Some(HeaderMismatch::Lengths {
            metadata_len: 64,
            body_len,
        })
    };
    let forged = |at: usize, field: &[u8], sealed: bool| {
        let mut forged = record.clone();
        put(&mut forged, at, field);
        if sealed {
            seal(&mut forged, header);
        }
        verify_header(crc, &config, &forged, &expected(units)).err()
    };
    let word = |value: u64| value.to_le_bytes();
    assert!(matches!(
        forged(0, b"IMGCREC2", true),
        Some(HeaderMismatch::Magic { .. })
    ));
    assert_eq!(
        forged(WORD, &0x0002_0005u32.to_le_bytes(), true),
        Some(HeaderMismatch::Version { found: 0x0002_0005 })
    );
    assert_eq!(
        forged(WORD, &0x0001_0004u32.to_le_bytes(), true),
        Some(HeaderMismatch::ChunkParameters {
            chunk_len: 4096,
            chunk_count: 2
        })
    );
    assert_eq!(
        forged(BODY_LEN, &20_000u32.to_le_bytes(), true),
        lengths(20_000)
    );
    assert_eq!(
        forged(BODY_LEN, &300_000u32.to_le_bytes(), true),
        lengths(300_000)
    );
    assert!(matches!(
        forged(KEY + 5, &[0xEE], false),
        Some(HeaderMismatch::HeaderCrc { .. })
    ));
    assert!(matches!(
        forged(TABLE + 4, &[0xEE], false),
        Some(HeaderMismatch::HeaderCrc { .. })
    ));
    assert_eq!(forged(KEY + 5, &[0xEE], true), Some(HeaderMismatch::Key));
    assert_eq!(
        forged(ALLOCATION, &word(IDENTITY.allocation + 1), true),
        Some(HeaderMismatch::Allocation {
            expected: IDENTITY.allocation,
            found: IDENTITY.allocation + 1
        })
    );
    assert_eq!(
        forged(SESSION, &word(IDENTITY.session + 2), true),
        Some(HeaderMismatch::Session {
            expected: IDENTITY.session,
            found: IDENTITY.session + 2
        })
    );
    assert_eq!(
        forged(CACHE_VERSION, &word(IDENTITY.version + 1), true),
        Some(HeaderMismatch::CacheVersion {
            expected: IDENTITY.version,
            found: IDENTITY.version + 1
        })
    );
    assert!(matches!(
        forged(CONTEXT_CRC, &[0xEE], true),
        Some(HeaderMismatch::ContextCrc { .. })
    ));
    assert!(matches!(
        forged(TABLE + 4, &[0xEE], true),
        Some(HeaderMismatch::ContextCrc { .. })
    ));
    let mut swapped = record.clone();
    put(&mut swapped, METADATA_LEN, &12000u32.to_le_bytes());
    put(&mut swapped, BODY_LEN, &64u32.to_le_bytes());
    seal(&mut swapped, header);
    assert!(matches!(
        verify_header(crc, &config, &swapped, &expected(units)).err(),
        Some(HeaderMismatch::ContextCrc { .. })
    ));
    let earlier = ExpectedHeader {
        reader: IDENTITY.session - 2,
        ..expected(units)
    };
    assert!(matches!(
        verify_header(crc, &config, &record, &earlier).err(),
        Some(HeaderMismatch::ForeignSession { .. })
    ));
    let at = |index: u32, offset: u64| ExpectedHeader {
        position: ExtentPosition { index, offset },
        ..expected(units)
    };
    assert_eq!(
        verify_header(crc, &config, &record, &at(1, 253_952)).err(),
        lengths(12000)
    );
    assert_eq!(
        verify_header(crc, &config, &record, &at(0, 4096)).err(),
        Some(HeaderMismatch::Offset {
            expected: 4096,
            found: 0
        })
    );
    assert_eq!(
        verify_header(crc, &config, &record, &expected(units + 1)).err(),
        lengths(12000)
    );
    assert!(matches!(
        verify_header(crc, &config, &record[..header - 1], &expected(units)).err(),
        Some(HeaderMismatch::Truncated { .. })
    ));
}

#[test]
fn a_compact_layout_encodes_to_the_record_laid_by_hand() {
    for chunk in [4096, 8192, 65_536] {
        let config = RecordConfig { chunk_len: chunk }.validate().unwrap();
        for (metadata, body) in [
            (0, 1),
            (3, 4000),
            (0, 4096),
            (0, 4136),
            (7, 8192),
            (0, 61_440),
        ] {
            let (record, header) = laid(metadata, body, chunk);
            let layout = config.compact_layout(metadata, body).unwrap();
            let end = header + (metadata + body) as usize;
            let mut bytes = vec![0xEE; end];
            bytes[header..].copy_from_slice(&record[header..end]);
            let crc = Crc32c::detect();
            encode_header(crc, &layout, &IDENTITY, ExtentPosition::FIRST, &mut bytes).unwrap();
            assert_eq!(layout.header_bytes(), header, "{metadata} {body} {chunk}");
            assert!(bytes == record[..end], "{metadata} {body} {chunk}");
            let priced = config.compact_payload_of(end as u64);
            assert_eq!(priced, Some(u64::from(metadata + body)), "{body} {chunk}");
        }
    }
}
