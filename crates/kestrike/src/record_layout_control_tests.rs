//! Fixed witnesses for wrong record lengths and chunk ranges under 4 KiB windows.

use crate::storage::{RecordConfig, ValidRecordConfig};

fn config() -> ValidRecordConfig {
    RecordConfig { chunk_len: 4096 }.validate().unwrap()
}

/// One payload byte needs 108 fixed bytes and two four-byte entries. Two lengths whose sum is 2^32 need
/// 1,048,577 entries, not the single entry of their wrapped sum.
#[test]
fn each_planted_length_leaves_payload_outside_the_layout() {
    let config = config();
    assert_eq!(config.layout(0, 1).header_bytes(), 116);
    assert_eq!(
        config.header_bytes(0),
        112,
        "rounding one byte down loses the second entry"
    );
    let (metadata, body) = (u32::MAX, 1);
    assert_eq!(config.layout(metadata, body).header_bytes(), 4_194_416);
    assert_eq!(
        config.layout(0, metadata.wrapping_add(body)).header_bytes(),
        112
    );
}

/// The 4,208-byte header moves chunk indexes one window ahead. The second chunk ends at byte 12,288 of the record,
/// or payload byte 8,080. A one-byte payload's chunk ends at byte one, not two.
#[test]
fn each_planted_chunk_range_leaves_its_window_or_the_payload() {
    let config = config();
    let layout = config.layout(0, 4_194_304);
    assert_eq!(layout.chunks(1, 2).end, 8080);
    assert_eq!(
        layout.chunks(2, 3).end,
        12_176,
        "using window 2 as the index overshoots"
    );
    assert_eq!(config.layout(0, 1).chunks(0, 1).end, 1);
    assert_eq!(config.extent_layout(0, 1, 2).chunks(0, 1).end, 2);
}

/// The 117 bytes of a one-byte record name that byte. Subtracting one four-byte table entry no longer names it.
#[test]
fn a_planted_record_length_one_entry_short_names_another_payload() {
    let config = config();
    let length = config.layout(0, 1).record_len();
    assert_eq!(length, 117);
    assert_eq!(config.payload_of(length), Some(1));
    assert_eq!(config.payload_of(length - 4), None);
}
