//! The record layout is total over full `u32` metadata and body lengths. Its header holds the
//! fixed fields and `ceil(P / c) + 1` table entries, the first payload byte lies in window
//! `first_window`, at most that many chunks hold payload and none when the payload is empty,
//! and the record is the header and the payload. Chunk `i` covers nonempty payload bytes inside
//! window `first_window + i`, the chunks tile `0..P` in order, no chunk follows the last, and
//! chunks `i..to` span from chunk `i`'s start to chunk `to - 1`'s end. The record length of
//! every layout names its payload length back.
//!
//! The inputs are fixed: the chunk lengths of `CHUNK_LENS` and, for each, the payloads of
//! `layout_tests::boundary_payloads`. Every expected value is computed here by plain division
//! from the payload `P`, the chunk length `c` and two constants (108 fixed bytes, 4 bytes an
//! entry); none is read back from the layout.

use std::ops::Range;

use super::layout::{CHUNK_TABLE, CRC_BYTES, RecordConfig, ValidRecordConfig, header_bytes};
use super::layout_tests::{MAX_PAYLOAD, boundary_payloads};

/// The fixed bytes of a record header.
const FIXED: u64 = 108;

/// The bytes of one chunk-table entry.
const ENTRY: u64 = 4;

/// The chunk lengths under test, in bytes: one unit, two, three (no power of
/// two), sixteen, 1 MiB, an odd count of units, `2^31`, and the largest
/// multiple of the unit a `u32` holds.
const CHUNK_LENS: [u32; 8] = [
    4096,
    8192,
    12288,
    65536,
    1 << 20,
    4096 * 1023,
    1 << 31,
    u32::MAX / 4096 * 4096,
];

/// Which of the boundary cases a run of [`total`] and [`tiling`] reached. A test asserts the ones its inputs must reach, so a
/// list of payloads that stopped reaching a boundary fails as a premise.
#[derive(Default)]
struct Reached {
    empty: bool,
    count_is_entries: bool,
    count_is_entries_less_one: bool,
    header_past_window_zero: bool,
    one_byte_last_chunk: bool,
    last_chunk_ends_its_window: bool,
    inner_chunk: bool,
}

#[unit_fixture]
fn config(chunk_len: u32) -> ValidRecordConfig {
    RecordConfig { chunk_len }
        .validate()
        .expect("premise: a positive multiple of the unit is a valid chunk length")
}

#[unit_fixture]
/// The header of a payload of `payload` bytes under `c`-byte windows, as the
/// record format gives it: `108 + 4 * (ceil(P / c) + 1)`.
fn stated_header(payload: u64, c: u64) -> u64 {
    FIXED + ENTRY * (payload.div_ceil(c) + 1)
}

#[unit_fixture]
/// The two splits of `payload` into metadata and body lengths the tests lay
/// out: the halves, and all metadata when a `u32` holds it, else full
/// metadata.
fn splits(payload: u64) -> [(u32, u32); 2] {
    assert!(
        payload <= MAX_PAYLOAD,
        "premise: two u32 lengths hold the payload"
    );
    let half = payload / 2;
    let metadata = payload.min(u64::from(u32::MAX));
    [
        (half as u32, (payload - half) as u32),
        (metadata as u32, (payload - metadata) as u32),
    ]
}

#[unit_fixture]
/// The first sentence and the third: the header, the first window, the chunk
/// count's bound and the record length of the layout of `metadata_len` and
/// `body_len` under `config`, and the record length naming the payload back.
fn total(
    config: &ValidRecordConfig,
    metadata_len: u32,
    body_len: u32,
    reached: &mut Reached,
) -> Result<(), String> {
    let c = u64::from(config.chunk_len());
    let payload = u64::from(metadata_len) + u64::from(body_len);
    let at = format!("chunk length {c}, lengths {metadata_len} + {body_len}");
    let layout = config.layout(metadata_len, body_len);

    let entries = payload.div_ceil(c) + 1;
    let header = stated_header(payload, c);
    if layout.header_bytes() as u64 != header {
        return Err(format!(
            "{at}: the header is {} bytes, not the fixed {FIXED} and {entries} entries of {ENTRY} ({header})",
            layout.header_bytes()
        ));
    }
    if header_bytes(payload, c) != header {
        return Err(format!(
            "{at}: header_bytes gives {}, not {header}",
            header_bytes(payload, c)
        ));
    }
    if layout.payload_len() != payload {
        return Err(format!(
            "{at}: the layout's payload is {} bytes, not {payload}",
            layout.payload_len()
        ));
    }

    let first = layout.first_window();
    if first != header / c || !(first * c <= header && header < (first + 1) * c) {
        return Err(format!(
            "{at}: the first payload byte, record byte {header}, lies in window {}, not window {first}",
            header / c
        ));
    }

    let count = u64::from(layout.chunk_count());
    if payload == 0 && count != 0 {
        return Err(format!(
            "{at}: an empty payload has {count} chunks; no chunk holds payload when the payload is empty"
        ));
    }
    if payload > 0 && count == 0 {
        return Err(format!("{at}: a payload of {payload} bytes has no chunk"));
    }
    if count > entries {
        return Err(format!(
            "{at}: {count} chunks hold payload, more than the header's {entries} entries"
        ));
    }
    // The windows from the first payload byte's to the last payload byte's.
    let windows = if payload == 0 {
        0
    } else {
        (header + payload - 1) / c - header / c + 1
    };
    if count != windows {
        return Err(format!(
            "{at}: {count} chunks hold payload; the payload has a byte in {windows} windows"
        ));
    }

    if layout.record_len() != header + payload {
        return Err(format!(
            "{at}: the record is {} bytes, not the header and the payload ({})",
            layout.record_len(),
            header + payload
        ));
    }
    let named = config.payload_of(header + payload);
    if named != Some(payload) {
        return Err(format!(
            "{at}: a record of {} bytes names the payload {named:?}, not {payload}",
            header + payload
        ));
    }

    reached.empty |= payload == 0;
    reached.count_is_entries |= payload > 0 && count == entries;
    reached.count_is_entries_less_one |= payload > 0 && count + 1 == entries;
    reached.header_past_window_zero |= first > 0;
    Ok(())
}

#[unit_fixture]
/// The second sentence: every chunk of the layout of `metadata_len` and
/// `body_len` under `config`, in order, against the window it must lie in,
/// then the chunk past the last and the spans of chunk ranges.
fn tiling(
    config: &ValidRecordConfig,
    metadata_len: u32,
    body_len: u32,
    reached: &mut Reached,
) -> Result<(), String> {
    let c = u64::from(config.chunk_len());
    let payload = u64::from(metadata_len) + u64::from(body_len);
    let at = format!("chunk length {c}, lengths {metadata_len} + {body_len}");
    let layout = config.layout(metadata_len, body_len);
    let header = stated_header(payload, c);
    let first = header / c;
    let count = layout.chunk_count();

    let mut covered = 0u64;
    for index in 0..count {
        let Some(chunk) = layout.chunk(index) else {
            return Err(format!("{at}: chunk {index} of {count} is absent"));
        };
        let window = first + u64::from(index);
        if chunk.start >= chunk.end {
            return Err(format!(
                "{at}: chunk {index} of {count} covers {chunk:?}; a chunk covers nonempty payload bytes"
            ));
        }
        if chunk.end > payload {
            return Err(format!(
                "{at}: chunk {index} covers {chunk:?}, past the payload's {payload} bytes"
            ));
        }
        if header + chunk.start < window * c || header + chunk.end > (window + 1) * c {
            return Err(format!(
                "{at}: chunk {index} covers {chunk:?}, record bytes {}..{}, outside window {window}",
                header + chunk.start,
                header + chunk.end
            ));
        }
        if chunk.start != covered {
            return Err(format!(
                "{at}: chunk {index} starts at payload byte {}; the chunks before it end at {covered}",
                chunk.start
            ));
        }
        // A chunk ends with its window or, the last one, with the payload.
        let end = ((window + 1) * c).min(header + payload) - header;
        if chunk.end != end {
            return Err(format!(
                "{at}: chunk {index} ends at payload byte {}, not {end}",
                chunk.end
            ));
        }
        covered = chunk.end;
        let last = index + 1 == count;
        reached.one_byte_last_chunk |= last && chunk.end - chunk.start == 1;
        reached.last_chunk_ends_its_window |= last && header + chunk.end == (window + 1) * c;
        reached.inner_chunk |= index > 0 && !last && chunk.end - chunk.start == c;
    }
    if covered != payload {
        return Err(format!(
            "{at}: the {count} chunks tile 0..{covered} of a payload of {payload} bytes"
        ));
    }

    for past in [Some(count), count.checked_add(1), Some(u32::MAX)]
        .into_iter()
        .flatten()
    {
        if let Some(chunk) = layout.chunk(past) {
            return Err(format!(
                "{at}: chunk {past} covers {chunk:?}; no chunk follows the last of {count}"
            ));
        }
    }

    // Spans: the whole payload, each end, and pairs and triples from both ends.
    let mut spans: Vec<(u32, u32)> = Vec::new();
    if count > 0 {
        spans.extend([(0, count), (0, 1), (count - 1, count)]);
        for from in [
            0,
            1,
            count / 2,
            count.saturating_sub(3),
            count.saturating_sub(2),
        ] {
            for len in [2, 3] {
                if from < count && from + len <= count {
                    spans.push((from, from + len));
                }
            }
        }
        if count > 1 {
            spans.extend([(1, count), (0, count - 1)]);
        }
    }
    for (from, to) in spans {
        let span = layout.chunks(from, to);
        let expected: Range<u64> = if from == 0 {
            0
        } else {
            (first + u64::from(from)) * c - header
        }
            ..((first + u64::from(to)) * c).min(header + payload) - header;
        let ends = (
            layout.chunk(from).map(|chunk| chunk.start),
            layout.chunk(to - 1).map(|chunk| chunk.end),
        );
        if span != expected || ends != (Some(span.start), Some(span.end)) {
            return Err(format!(
                "{at}: chunks {from}..{to} span {span:?}, not {expected:?}, from chunk {from}'s start to chunk {}'s end ({ends:?})",
                to - 1
            ));
        }
    }
    Ok(())
}

#[unit_fixture]
/// Ends the test with the first refusal.
fn accept(verdict: Result<(), String>) {
    if let Err(refusal) = verdict {
        panic!("{refusal}");
    }
}

/// The constants written here are the code's.
#[test]
fn the_fixed_fields_are_108_bytes_and_an_entry_is_4() {
    assert_eq!(
        (CHUNK_TABLE as u64, CRC_BYTES as u64),
        (FIXED, ENTRY),
        "the header's fixed fields and one table entry are not 108 and 4 bytes"
    );
}

/// An empty payload under each chunk length: a header of the fixed fields
/// and one entry, 112 bytes, in window 0; no chunk; a record of 112 bytes
/// that names the payload 0 back.
#[test]
fn an_empty_payload_has_one_table_entry_and_no_chunk() {
    for chunk_len in CHUNK_LENS {
        let config = config(chunk_len);
        let layout = config.layout(0, 0);
        assert_eq!(
            layout.header_bytes(),
            112,
            "chunk length {chunk_len}: the header of an empty payload is not 108 + 4 * 1 bytes"
        );
        assert_eq!(
            layout.first_window(),
            0,
            "chunk length {chunk_len}: record byte 112 lies in window 0"
        );
        assert_eq!(
            layout.chunk_count(),
            0,
            "chunk length {chunk_len}: no chunk holds payload when the payload is empty"
        );
        assert_eq!(
            layout.chunk(0),
            None,
            "chunk length {chunk_len}: an empty payload has a chunk 0"
        );
        assert_eq!(
            layout.record_len(),
            112,
            "chunk length {chunk_len}: the record of an empty payload is not its header"
        );
        assert_eq!(
            config.payload_of(112),
            Some(0),
            "chunk length {chunk_len}: a record of 112 bytes does not name the empty payload back"
        );
        let mut reached = Reached::default();
        accept(total(&config, 0, 0, &mut reached));
        accept(tiling(&config, 0, 0, &mut reached));
        assert!(reached.empty, "premise: the run laid out an empty payload");
    }
}

/// The same steps on a payload of one byte, as metadata and as body: a
/// header of two entries, 116 bytes; one chunk, the byte; a record of 117
/// bytes that names the payload 1 back.
#[test]
fn a_one_byte_payload_has_two_table_entries_and_one_chunk() {
    for chunk_len in CHUNK_LENS {
        let config = config(chunk_len);
        for (metadata_len, body_len) in [(1, 0), (0, 1)] {
            let at = format!("chunk length {chunk_len}, lengths {metadata_len} + {body_len}");
            let layout = config.layout(metadata_len, body_len);
            assert_eq!(
                layout.header_bytes(),
                116,
                "{at}: the header of a one-byte payload is not 108 + 4 * 2 bytes"
            );
            assert_eq!(
                layout.first_window(),
                0,
                "{at}: record byte 116 lies in window 0"
            );
            assert_eq!(
                layout.chunk_count(),
                1,
                "{at}: one window holds the payload's byte"
            );
            assert_eq!(
                layout.chunk(0),
                Some(0..1),
                "{at}: chunk 0 is not the payload's byte"
            );
            assert_eq!(layout.chunk(1), None, "{at}: a chunk follows the last");
            assert_eq!(
                layout.record_len(),
                117,
                "{at}: the record is not the header and the byte"
            );
            assert_eq!(
                config.payload_of(117),
                Some(1),
                "{at}: a record of 117 bytes does not name the payload 1 back"
            );
            let mut reached = Reached::default();
            accept(total(&config, metadata_len, body_len, &mut reached));
            accept(tiling(&config, metadata_len, body_len, &mut reached));
            assert!(
                reached.one_byte_last_chunk,
                "premise: the run reached a last chunk of one byte"
            );
        }
    }
}

/// Every boundary payload of every chunk length, in both splits: the header,
/// the first window, the chunk count and the record length, and the record
/// length naming the payload back.
#[test]
fn every_boundary_payload_has_its_header_its_count_and_a_record_length_that_names_it() {
    let mut reached = Reached::default();
    for chunk_len in CHUNK_LENS {
        let config = config(chunk_len);
        for payload in boundary_payloads(u64::from(chunk_len)) {
            for (metadata_len, body_len) in splits(payload) {
                accept(total(&config, metadata_len, body_len, &mut reached));
            }
        }
    }
    assert!(reached.empty, "premise: the payloads hold the empty one");
    assert!(
        reached.count_is_entries,
        "premise: some payload fills as many chunks as its header has entries"
    );
    assert!(
        reached.count_is_entries_less_one,
        "premise: some payload fills one chunk fewer than its header has entries"
    );
    assert!(
        reached.header_past_window_zero,
        "premise: some header ends past window 0"
    );
}

/// Every boundary payload of every chunk length: each chunk in its window,
/// the chunks in order from 0 to `P`, none past the last, and the spans.
#[test]
fn the_chunks_of_every_boundary_payload_tile_it_window_by_window() {
    let mut reached = Reached::default();
    for chunk_len in CHUNK_LENS {
        let config = config(chunk_len);
        for payload in boundary_payloads(u64::from(chunk_len)) {
            let (metadata_len, body_len) = splits(payload)[0];
            accept(tiling(&config, metadata_len, body_len, &mut reached));
        }
    }
    assert!(
        reached.one_byte_last_chunk,
        "premise: some last chunk is one byte"
    );
    assert!(
        reached.last_chunk_ends_its_window,
        "premise: some last chunk ends with its window"
    );
    assert!(
        reached.inner_chunk,
        "premise: some chunk between the first and the last fills its window"
    );
}

/// The same steps on the payloads of one byte and more alone, the largest
/// payload of two `u32` lengths among them.
#[test]
fn every_nonempty_boundary_payload_lays_out_and_tiles() {
    let mut reached = Reached::default();
    for chunk_len in CHUNK_LENS {
        let config = config(chunk_len);
        let payloads = boundary_payloads(u64::from(chunk_len));
        assert_eq!(
            payloads.last(),
            Some(&MAX_PAYLOAD),
            "premise: the payloads end at the largest payload of two u32 lengths"
        );
        for payload in payloads.into_iter().filter(|&payload| payload > 0) {
            for (metadata_len, body_len) in splits(payload) {
                accept(total(&config, metadata_len, body_len, &mut reached));
            }
            let (metadata_len, body_len) = splits(payload)[1];
            accept(tiling(&config, metadata_len, body_len, &mut reached));
        }
        let layout = config.layout(u32::MAX, u32::MAX);
        assert_eq!(
            layout.record_len(),
            stated_header(MAX_PAYLOAD, u64::from(chunk_len)) + MAX_PAYLOAD,
            "chunk length {chunk_len}: the record of two full u32 lengths is not its header and payload"
        );
    }
    assert!(
        !reached.empty,
        "premise: this test lays out no empty payload"
    );
    assert!(
        reached.header_past_window_zero,
        "premise: some header ends past window 0"
    );
}
