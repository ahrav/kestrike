//! Every record layout the device path checks and hands off uses one arithmetic, the division rule, at every
//! admitted chunk length and every payload of two `u32` lengths.
//!
//! An oracle written here from plain 128-bit division, sharing no code with `record::arithmetic`, states the
//! rule: a payload of `p` bytes under `c`-byte windows fills `ceil(p / c)` windows, its header is
//! `108 + 4 * (ceil(p / c) + 1)` bytes, its first payload byte lies in window `floor(header / c)`, a nonempty
//! payload lies in `ceil((header + p) / c) - first` windows and an empty payload in none, and its record is
//! `header + p` bytes. The tests compare every length function the device path uses with that oracle: the
//! multiply-shift `ValidRecordConfig::windows` and `header_bytes`, the dividing `arithmetic::header_bytes`,
//! `layout`, `local_layout`, and both `payload_of` forms. The chunk lengths are 1 to 9 units of 4096 bytes and
//! larger unit counts that are mostly not powers of two, 2^20 - 1 (the largest a `u32` admits) among them. The
//! byte counts lie at and beside every boundary of a sample of windows (the first windows, powers of two and
//! their neighbours, window 1000, the middle window, the last windows below 2^33): 0, 1, a window end minus
//! one, exact and plus one, one unit past a window end and its neighbours, the payloads whose record ends
//! exactly on a window end, the two largest sums of two `u32` lengths, and a fixed pseudo-random sample.
//!
//! The multiply-shift scales by `arithmetic::reciprocal`, which is `ceil(2^42 / units)`. A unit count that is
//! a power of two divides `2^42`, so there the ceiling and the floor of `2^42 / units` are one number and the
//! window count cannot tell them apart; at any other unit count a reciprocal one below the ceiling loses a
//! window beside a window multiple. The tests read the reciprocal itself at unit counts of both kinds, write
//! out the window counts and headers of 3 units, and sweep the multiply-shift window count and header over
//! every unit count from 1 to 4096 and the 4096 largest.
//!
//! Window `k` is record bytes `[k * chunk_len, (k + 1) * chunk_len)`, and chunk `i` covers the payload bytes
//! of the `i`-th window that holds one. For fixed lists of payloads under 4096-byte and 65536-byte windows,
//! some with the header inside window 0 and some with the header past it, the tests judge every chunk index
//! against the rule: the chunks number what the rule counts, each is its window's payload bytes, lies in that
//! one window, starts on a window multiple after the first, and starts where the chunk before it ends, and no
//! index from the count on names a chunk.
//!
//! Two tests pick payloads by where the record ends. They search the rule for the payload whose header plus
//! payload is exactly a window boundary `k * c`, one byte less or one byte more: for 1, 2, 3, 16 and 64 units
//! at the boundaries 1 to 6, 64 and 500, where the header ends inside window 0 and the record's windows
//! number `k`, `k` and `k + 1`; and for 1 and 2 units at boundaries past `c / 4`, where the header ends past
//! window 0 and the count starts at the first payload window. The second also writes out the header's bound:
//! a payload of `(c / 4 - 29) * c` bytes is the longest whose header ends inside window 0.
//!
//! Each sweep collects its disagreements into a list and asserts once that the list is empty; the tests of
//! fixed values assert each value.

use super::arithmetic;
use super::layout::{RecordConfig, RecordLayout, ValidRecordConfig};

/// The device transfer unit in bytes.
const UNIT: u128 = 4096;

/// `2^33`: every sum of two `u32` lengths is below it.
const BOUND: u128 = 1 << 33;

/// The largest sum of two `u32` lengths.
const LARGEST: u128 = 2 * (u32::MAX as u128);

/// `2^42`, the scale of the window count's reciprocal.
const SCALE: u128 = 1 << 42;

/// The largest unit count of a window: `chunk_len` is a `u32` multiple of 4096.
const UNITS_MAX: u128 = (1 << 20) - 1;

/// Unit counts that do not divide `2^42`.
const ODD_UNITS: [u128; 6] = [3, 5, 7, 63, 4095, UNITS_MAX];

/// Unit counts that are powers of two.
const POWER_UNITS: [u128; 6] = [1, 2, 4, 64, 4096, 1 << 19];

/// Window lengths in units: 1 to 9, then larger counts. Of the counts above 9, only 16, 1024 and 2^19 are
/// powers of two; the last entry is the largest unit count whose byte length fits a `u32`.
const UNITS: [u128; 25] = [
    1,
    2,
    3,
    4,
    5,
    6,
    7,
    8,
    9,
    10,
    11,
    13,
    16,
    100,
    1000,
    1024,
    4095,
    4097,
    65_535,
    65_537,
    (1 << 19) - 1,
    1 << 19,
    (1 << 19) + 1,
    (1 << 20) - 3,
    (1 << 20) - 1,
];

/// How many disagreements a test keeps for its message.
const KEPT: usize = 8;

/// `ceil(a / b)` by quotient and remainder.
fn ceil_div(a: u128, b: u128) -> u128 {
    a / b + u128::from(!a.is_multiple_of(b))
}

/// What the division rule gives a record of `payload` bytes under `chunk`-byte windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rule {
    /// `ceil(payload / chunk)`.
    windows: u128,
    /// The fixed fields and `windows + 1` table entries.
    header: u128,
    /// The window that holds the first payload byte.
    first: u128,
    /// The windows that hold a payload byte.
    count: u128,
    /// Header plus payload.
    record: u128,
}

fn rule(payload: u128, chunk: u128) -> Rule {
    let windows = ceil_div(payload, chunk);
    let header = 108 + 4 * (windows + 1);
    let first = header / chunk;
    let count = if payload == 0 {
        0
    } else {
        ceil_div(header + payload, chunk) - first
    };
    Rule {
        windows,
        header,
        first,
        count,
        record: header + payload,
    }
}

#[unit_fixture]
/// The payload bytes of the `index`-th window that holds a payload byte, as offsets into the payload.
fn rule_chunk(rule: &Rule, chunk: u128, index: u128) -> (u128, u128) {
    let window = rule.first + index;
    let start = (window * chunk).max(rule.header);
    let end = ((window + 1) * chunk).min(rule.record);
    (start - rule.header, end - rule.header)
}

fn config(units: u128) -> (ValidRecordConfig, u128) {
    let chunk = units * UNIT;
    let chunk_len =
        u32::try_from(chunk).expect("a unit count below 2^20 gives a u32 window length");
    let valid = RecordConfig { chunk_len }
        .validate()
        .expect("a positive multiple of the unit is admitted");
    (valid, chunk)
}

#[unit_fixture]
/// The window indexes whose boundaries a test visits under `chunk`-byte windows: the first windows, powers
/// of two with their neighbours, window 1000, the middle window, and the last three windows that start
/// below 2^33.
fn window_indexes(chunk: u128) -> Vec<u128> {
    let last = (BOUND - 1) / chunk;
    let mut indexes = vec![
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 100, 1000, 1023, 1024, 1025,
    ];
    indexes.extend([
        (1 << 20) - 1,
        1 << 20,
        (1 << 20) + 1,
        (1 << 21) - 1,
        1 << 21,
    ]);
    indexes.extend([
        last / 2,
        last.saturating_sub(2),
        last.saturating_sub(1),
        last,
    ]);
    indexes.retain(|index| *index <= last);
    indexes.sort_unstable();
    indexes.dedup();
    indexes
}

#[unit_fixture]
/// The byte counts a test visits under `chunk`-byte windows, each at most `limit`, sorted and distinct.
fn byte_counts(chunk: u128, limit: u128) -> Vec<u128> {
    let mut counts = vec![
        0,
        1,
        UNIT - 1,
        UNIT,
        UNIT + 1,
        LARGEST - 1,
        LARGEST,
        BOUND - 1,
    ];
    for index in window_indexes(chunk) {
        let end = index * chunk;
        // A window end minus one, exact and plus one, then one unit past it with its neighbours.
        counts.extend([end + 1, end + UNIT - 1, end + UNIT, end + UNIT + 1]);
        if end > 0 {
            counts.extend([end - 1, end]);
            // Payloads in window `index` share one header, so these three end their record one byte before,
            // exactly on and one byte past the window's end whenever that header is shorter than a window.
            let header = rule(end - 1, chunk).header;
            if let Some(fit) = end.checked_sub(header) {
                counts.extend([fit.saturating_sub(1), fit, fit + 1]);
            }
        }
    }
    // A fixed pseudo-random sample below 2^33 (a 64-bit linear congruential sequence, its high bits used).
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15 ^ (chunk as u64);
    for _ in 0..256 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        counts.push(u128::from(state >> 31));
    }
    counts.retain(|count| *count <= limit);
    counts.sort_unstable();
    counts.dedup();
    counts
}

#[unit_fixture]
/// Two `u32` lengths that sum to `payload`, the first as large as it can be.
fn split(payload: u128) -> (u32, u32) {
    let first = payload.min(u128::from(u32::MAX));
    (
        first as u32,
        u32::try_from(payload - first).expect("a payload of two u32 lengths"),
    )
}

/// Keeps the first [`KEPT`] disagreements and counts the rest.
struct Disagreements {
    kept: Vec<String>,
    total: usize,
}

impl Disagreements {
    fn new() -> Self {
        Self {
            kept: Vec::new(),
            total: 0,
        }
    }

    fn check(&mut self, agrees: bool, describe: impl FnOnce() -> String) {
        if !agrees {
            self.total += 1;
            if self.kept.len() < KEPT {
                self.kept.push(describe());
            }
        }
    }

    #[unit_fixture]
    fn assert_none(self, claim: &str) {
        assert!(
            self.total == 0,
            "{claim}: {} disagreements, the first {}:\n{}",
            self.total,
            self.kept.len(),
            self.kept.join("\n")
        );
    }
}

/// `ValidRecordConfig::windows`, the multiply-shift, is `ceil(bytes / chunk_len)` at every visited byte
/// count below 2^33 under every visited window length.
#[test]
fn the_multiply_shift_window_count_is_the_ceiling_quotient_at_every_boundary() {
    let mut found = Disagreements::new();
    let mut compared = 0u64;
    for units in UNITS {
        let (valid, chunk) = config(units);
        for bytes in byte_counts(chunk, BOUND - 1) {
            let expected = ceil_div(bytes, chunk);
            let got = u128::from(valid.windows(bytes as u64));
            compared += 1;
            found.check(got == expected, || {
                format!("units {units}, bytes {bytes}: windows {got}, ceil(bytes / chunk_len) {expected}")
            });
        }
    }
    assert!(
        compared > 25 * 64,
        "every window length was visited: {compared} comparisons"
    );
    found.assert_none("the window count is ceil(bytes / chunk_len)");
}

/// The header of a payload is `108 + 4 * (ceil(payload / chunk_len) + 1)` bytes by the multiply-shift
/// `ValidRecordConfig::header_bytes` and by the dividing `arithmetic::header_bytes` alike, at every visited
/// byte count below 2^33, which holds every payload of two `u32` lengths.
#[test]
fn both_header_lengths_are_the_fixed_fields_and_one_entry_past_the_ceiling_quotient() {
    let mut found = Disagreements::new();
    let mut compared = 0u64;
    for units in UNITS {
        let (valid, chunk) = config(units);
        for payload in byte_counts(chunk, BOUND - 1) {
            let expected = 108 + 4 * (ceil_div(payload, chunk) + 1);
            let shifted = u128::from(valid.header_bytes(payload as u64));
            let divided = u128::from(arithmetic::header_bytes(payload as u64, chunk as u64));
            compared += 1;
            found.check(shifted == expected && divided == expected, || {
                format!(
                    "units {units}, payload {payload}: multiply-shift header {shifted}, dividing header {divided}, rule {expected}"
                )
            });
        }
    }
    assert!(
        compared > 25 * 64,
        "every window length was visited: {compared} comparisons"
    );
    found.assert_none("the header is 108 + 4 * (ceil(payload / chunk_len) + 1) bytes");
}

/// The reciprocal of a unit count that does not divide `2^42` is the ceiling of the quotient, one above the
/// floor, and it is the least multiplier whose product with the unit count reaches `2^42`.
#[test]
fn the_reciprocal_of_an_odd_unit_count_is_the_ceiling_of_the_scale_quotient() {
    for units in ODD_UNITS {
        let reciprocal = u128::from(arithmetic::reciprocal(units as u64));
        assert_eq!(
            reciprocal,
            SCALE / units + 1,
            "units={units}: the ceiling of a quotient with a remainder is one above its floor"
        );
        assert!(
            reciprocal * units >= SCALE && (reciprocal - 1) * units < SCALE,
            "units={units}: reciprocal={reciprocal} is the least multiplier that reaches the scale"
        );
    }
}

/// The reciprocal of a unit count that is a power of two is the exact quotient: its product with the unit
/// count is `2^42`.
#[test]
fn the_reciprocal_of_a_power_of_two_unit_count_is_the_exact_scale_quotient() {
    for units in POWER_UNITS {
        assert_eq!(
            u128::from(arithmetic::reciprocal(units as u64)) * units,
            SCALE,
            "units={units}"
        );
    }
}

/// One byte fills one window at every window length: a reciprocal below the ceiling counts none, and the
/// header then loses the entry of that window. These are the multiply-shift values at 3 units.
#[test]
fn one_byte_fills_one_window_and_takes_two_table_entries_at_three_units() {
    let (valid, _) = config(3);
    assert_eq!(valid.chunk_len(), 12288);
    assert_eq!(valid.windows(1), 1);
    assert_eq!(valid.header_bytes(1), 116);
    assert_eq!(valid.windows(12288), 1);
    assert_eq!(valid.windows(12289), 2);
    assert_eq!(valid.header_bytes(12289), 120);
    assert_eq!(valid.windows(0), 0);
    assert_eq!(valid.header_bytes(0), 112);
}

/// At every unit count from 1 to 4096 and at the 4096 largest, the multiply-shift window count is
/// `ceil(bytes / chunk_len)` and the multiply-shift header is 108 bytes plus one 4-byte entry per window and
/// one more, at every visited byte count below 2^33.
#[test]
fn windows_and_header_follow_the_ceiling_across_small_and_largest_unit_counts() {
    let mut found = Disagreements::new();
    let mut compared = 0u64;
    for units in (1..=4096).chain(UNITS_MAX - 4095..=UNITS_MAX) {
        let (valid, chunk) = config(units);
        for bytes in byte_counts(chunk, BOUND - 1) {
            let expected = ceil_div(bytes, chunk);
            let windows = u128::from(valid.windows(bytes as u64));
            let header = u128::from(valid.header_bytes(bytes as u64));
            compared += 1;
            found.check(
                windows == expected && header == 108 + 4 * (expected + 1),
                || {
                    format!(
                        "units {units}, bytes {bytes}: windows {windows}, header {header}, ceil(bytes / chunk_len) {expected}"
                    )
                },
            );
        }
    }
    assert!(
        compared > 8192 * 64,
        "every window length was visited: {compared} comparisons"
    );
    found.assert_none(
        "the window count is ceil(bytes / chunk_len) and the header holds one entry more",
    );
}

/// What `layout` reports, as the rule's values, with its first, middle and last chunk and the absent chunk
/// past the last.
fn reported(layout: &RecordLayout) -> (Rule, Vec<Option<(u128, u128)>>) {
    let count = layout.chunk_count();
    let chunks = [0, count / 2, count.saturating_sub(1), count]
        .into_iter()
        .map(|index| {
            layout
                .chunk(index)
                .map(|range| (u128::from(range.start), u128::from(range.end)))
        })
        .collect();
    let rule = Rule {
        windows: u128::from((layout.header_bytes() as u64 - 108) / 4 - 1),
        header: layout.header_bytes() as u128,
        first: u128::from(layout.first_window()),
        count: u128::from(count),
        record: u128::from(layout.record_len()),
    };
    (rule, chunks)
}

/// `layout` places header, first window, chunk count, record length, record units and chunks where the
/// division rule places them, for both splits of each visited payload into two `u32` lengths. Where the
/// header is shorter than a window, the header the device path hands to `local_layout`, the multiply-shift
/// `header_bytes`, is the rule's header, and `local_layout` gives the same layout as `layout`.
#[test]
fn layout_and_local_layout_place_every_part_where_division_places_it() {
    let mut found = Disagreements::new();
    let (mut compared, mut local, mut beyond_first_window) = (0u64, 0u64, 0u64);
    for units in UNITS {
        let (valid, chunk) = config(units);
        for payload in byte_counts(chunk, LARGEST) {
            let expected = rule(payload, chunk);
            let count = expected.count;
            let expected_chunks: Vec<Option<(u128, u128)>> =
                [0, count / 2, count.saturating_sub(1)]
                    .into_iter()
                    .map(|index| (index < count).then(|| rule_chunk(&expected, chunk, index)))
                    .chain([None])
                    .collect();
            let (metadata, body) = split(payload);
            for (metadata_len, body_len) in [(metadata, body), (body, metadata)] {
                let layout = valid.layout(metadata_len, body_len);
                let (got, chunks) = reported(&layout);
                let lengths = (
                    layout.metadata_len(),
                    layout.body_len(),
                    u128::from(layout.payload_len()),
                    u128::from(layout.chunk_len()),
                    u128::from(layout.record_units()),
                );
                let expected_lengths = (
                    metadata_len,
                    body_len,
                    payload,
                    chunk,
                    ceil_div(expected.record, UNIT),
                );
                compared += 1;
                found.check(
                    got == expected && chunks == expected_chunks && lengths == expected_lengths,
                    || {
                        format!(
                            "units {units}, lengths ({metadata_len}, {body_len}): layout {got:?} {chunks:?} {lengths:?}, rule {expected:?} {expected_chunks:?} {expected_lengths:?}"
                        )
                    },
                );
                beyond_first_window += u64::from(expected.first > 0);
                if expected.header >= chunk {
                    continue;
                }
                // The device path computes a local record's header by the multiply-shift and hands it to
                // `local_layout`, whose precondition is that it equals the dividing header.
                let handed = valid.header_bytes(payload as u64);
                local += 1;
                if u128::from(handed) != expected.header {
                    found.check(false, || {
                        format!(
                            "units {units}, payload {payload}: the header handed to local_layout is {handed}, the rule's is {}",
                            expected.header
                        )
                    });
                    continue;
                }
                let placed = valid.local_layout(metadata_len, body_len, handed);
                found.check(placed == layout && reported(&placed).0 == expected, || {
                    format!(
                        "units {units}, lengths ({metadata_len}, {body_len}): local_layout {placed:?}, layout {layout:?}, rule {expected:?}"
                    )
                });
            }
        }
    }
    assert!(
        compared > 25 * 128 && local > 25 * 64 && beyond_first_window > 64,
        "layouts {compared}, local layouts {local}, layouts whose payload starts past window 0 {beyond_first_window}"
    );
    found.assert_none("layout and local_layout follow the division rule");
}

/// The layout of a record whose payload is `payload` bytes, split between metadata and body at a third: a
/// layout's chunks depend on the sum alone, and the split keeps both lengths in use.
fn layout_of(valid: &ValidRecordConfig, payload: u128) -> RecordLayout {
    let metadata = payload / 3;
    let layout = valid.layout(
        u32::try_from(metadata).expect("premise: the metadata length fits u32"),
        u32::try_from(payload - metadata).expect("premise: the body length fits u32"),
    );
    assert_eq!(
        u128::from(layout.payload_len()),
        payload,
        "premise: an object of one extent has its whole payload in the record"
    );
    layout
}

#[unit_fixture]
/// Judges every chunk of `layout`, whose payload is `payload` bytes under `chunk`-byte windows, against the
/// rule and returns the first disagreement: the layout's header, first window, chunk count and record
/// length are the rule's, chunk `index` is the payload bytes of window `first + index`, lies inside that
/// window, starts on a window multiple after the first chunk, and starts where the chunk before it ends, and
/// the last chunk ends where the payload ends.
fn every_chunk_is_its_windows_payload(
    layout: &RecordLayout,
    payload: u128,
    chunk: u128,
) -> Result<(), String> {
    let expected = rule(payload, chunk);
    let got = reported(layout).0;
    if got != expected {
        return Err(format!("the layout reports {got:?}, the rule {expected:?}"));
    }
    let mut covered = 0;
    for index in 0..expected.count {
        let window = expected.first + index;
        let held = rule_chunk(&expected, chunk, index);
        let got = layout
            .chunk(index as u32)
            .map(|range| (u128::from(range.start), u128::from(range.end)));
        let Some((start, end)) = got.filter(|range| *range == held) else {
            return Err(format!(
                "chunk {index} is {got:?}; window {window}, the {index}-th that holds a payload byte, holds {held:?}"
            ));
        };
        let (first, last) = (expected.header + start, expected.header + end - 1);
        if first / chunk != window || last / chunk != window {
            return Err(format!(
                "chunk {index} spans record bytes {first}..={last}, outside window {window}"
            ));
        }
        if index > 0 && !first.is_multiple_of(chunk) {
            return Err(format!(
                "chunk {index} starts at record byte {first}, off a multiple of {chunk}"
            ));
        }
        if start != covered {
            return Err(format!(
                "chunk {index} starts at payload byte {start}, and the chunks before it end at {covered}"
            ));
        }
        covered = end;
    }
    if covered != payload {
        return Err(format!(
            "the chunks cover {covered} of {payload} payload bytes"
        ));
    }
    Ok(())
}

#[unit_fixture]
/// Judges every chunk of the layout of each of `payloads` under windows of `units` units. `past` states
/// whether each layout's header must reach past window 0, which is the premise the list was chosen for.
fn judge_every_chunk(found: &mut Disagreements, units: u128, payloads: &[u128], past: bool) {
    let (valid, chunk) = config(units);
    for &payload in payloads {
        let layout = layout_of(&valid, payload);
        let header = layout.header_bytes() as u128;
        assert_eq!(
            header >= chunk,
            past,
            "premise: a payload of {payload} bytes under {chunk}-byte windows has a {header}-byte header"
        );
        if let Err(disagreement) = every_chunk_is_its_windows_payload(&layout, payload, chunk) {
            found.check(false, || {
                format!("payload {payload}, chunk_len {chunk}: {disagreement}")
            });
        }
    }
}

#[unit_fixture]
/// Payload lengths under 4096-byte windows with the header inside window 0. They run from 1 byte to
/// `(c / 4 - 29) * c`, one byte below the first payload of `past_window_0`, and bracket two kinds of
/// boundary: where the record reaches the end of window 0 or 2, and where the chunk table gains an entry.
/// The cases cover each threshold and one byte on either side.
fn inside_window_0() -> Vec<u128> {
    let c = UNIT;
    // Every payload of 1 to `c` bytes has one header length.
    let to_window_end = c - rule(1, c).header;
    // All payloads longer than `2 * c` and at most `3 * c` bytes share the same header length.
    let to_window_2_end = 3 * c - rule(3 * c, c).header;
    vec![
        1,
        2,
        to_window_end - 1,
        to_window_end,
        to_window_end + 1,
        c - 1,
        c,
        c + 1,
        to_window_2_end - 1,
        to_window_2_end,
        to_window_2_end + 1,
        3 * c - 1,
        3 * c,
        3 * c + 1,
        (c / 4 - 29) * c,
    ]
}

#[unit_fixture]
/// Payloads above `(c / 4 - 29) * c` bytes under 4096-byte windows, whose header reaches past window 0: the
/// first such payload, whose header ends where window 1 starts, and longer ones whose headers end inside
/// window 1 and window 2.
fn past_window_0() -> Vec<u128> {
    let c = UNIT;
    vec![
        (c / 4 - 29) * c + 1,
        (c / 4 - 28) * c,
        1500 * c + 123,
        2100 * c + 7,
        5_000_000,
        6_000_000,
    ]
}

/// With the header inside window 0, chunk 0 runs from the payload's first byte to the end of window 0 and
/// every later chunk is one whole window, the last cut at the payload's end. The 65536-byte windows keep the
/// judgment from resting on one chunk length.
#[test]
fn each_chunk_is_its_windows_payload_when_the_header_ends_inside_window_0() {
    let (narrow, c) = config(1);
    let payloads = inside_window_0();
    let ends: Vec<u128> = payloads
        .iter()
        .map(|&payload| u128::from(layout_of(&narrow, payload).record_len()))
        .collect();
    let unreached: Vec<u128> = [c - 1, c, c + 1, 3 * c - 1, 3 * c, 3 * c + 1]
        .into_iter()
        .filter(|end| !ends.contains(end))
        .collect();
    assert_eq!(
        unreached, [0u128; 0],
        "premise: a record of the list ends one byte before, at and one byte after the end of window 0 and of \
         window 2; the record lengths no payload reaches"
    );
    let mut found = Disagreements::new();
    judge_every_chunk(&mut found, 1, &payloads, false);
    judge_every_chunk(&mut found, 16, &[1, 65_535, 65_536, 65_537, 200_000], false);
    found.assert_none("every chunk is the payload bytes of its window");
}

/// With the header past window 0, chunk 0 is the payload bytes of the window the header ends in, or the
/// whole next window when the header ends at a window's end, and the chunks still follow the record's
/// windows.
#[test]
fn each_chunk_is_its_windows_payload_when_the_header_reaches_past_window_0() {
    let mut found = Disagreements::new();
    judge_every_chunk(&mut found, 1, &past_window_0(), true);
    judge_every_chunk(&mut found, 16, &[1_100_000_000], true);
    found.assert_none("every chunk is the payload bytes of its window");
}

/// No chunk follows the last: `chunk(chunk_count())` and every later index name no payload bytes, for a
/// header inside window 0, for one past it, and for the empty payload, which has no chunk at all.
#[test]
fn no_chunk_follows_the_last() {
    let (narrow, _) = config(1);
    let mut payloads = vec![0];
    payloads.extend(inside_window_0());
    payloads.extend(past_window_0());
    let mut found = Disagreements::new();
    for payload in payloads {
        let layout = layout_of(&narrow, payload);
        let count = layout.chunk_count();
        found.check(payload != 0 || count == 0, || {
            format!("the empty payload has {count} chunks")
        });
        for index in [count, count + 1, u32::MAX] {
            let chunk = layout.chunk(index);
            found.check(chunk.is_none(), || {
                format!("payload {payload} has {count} chunks and chunk({index}) is {chunk:?}")
            });
        }
    }
    found.assert_none("no chunk follows the last");
}

#[unit_fixture]
/// The payload whose record, header plus payload, is `end` bytes under `chunk`-byte windows, searched with the
/// rule. A header grows by a table entry at each window of payload, so a few record lengths have no
/// payload; the tests ask for lengths that have one.
fn payload_ending_at(chunk: u128, end: u128) -> u128 {
    // No payload below `end` has a longer header than a payload of `end` bytes.
    let lowest = end.saturating_sub(rule(end, chunk).header);
    (lowest..=end)
        .find(|&payload| rule(payload, chunk).record == end)
        .unwrap_or_else(|| {
            panic!("premise: a payload under {chunk}-byte windows ends its record at {end}")
        })
}

/// Judges the layout of a `payload`-byte record under windows of `units` units against the rule, and
/// `local_layout` against that layout where the header ends inside window 0, and returns the rule's values.
fn judged(units: u128, payload: u128) -> Rule {
    let (valid, chunk) = config(units);
    let expected = rule(payload, chunk);
    let layout = layout_of(&valid, payload);
    assert_eq!(
        reported(&layout).0,
        expected,
        "the layout of a {payload}-byte payload under {chunk}-byte windows against the rule"
    );
    if expected.header < chunk {
        let local = valid.local_layout(
            layout.metadata_len(),
            layout.body_len(),
            expected.header as u64,
        );
        assert!(
            local == layout,
            "the local layout of a {payload}-byte payload under {chunk}-byte windows is {local:?}, the \
             layout {layout:?}"
        );
    }
    expected
}

/// A record that ends exactly on window boundary `k` holds `k` full windows and no window follows; one
/// byte short, window `k` lacks a byte and still counts; one byte past, a window more holds the byte. The
/// empty payload counts no window although its header fills part of window 0. The window lengths are one
/// unit, two, three (no power of two), sixteen and sixty-four.
#[test]
fn a_record_that_ends_on_or_beside_a_window_boundary_counts_its_windows() {
    for units in [1, 2, 3, 16, 64] {
        let chunk = units * UNIT;
        let empty = judged(units, 0);
        assert!(
            0 < empty.header && empty.header < chunk && (empty.first, empty.count) == (0, 0),
            "the empty payload's header fills part of window 0 and no window is counted, chunk_len \
             {chunk}: {empty:?}"
        );
        for k in [1, 2, 3, 4, 5, 6, 64, 500] {
            let exact = judged(units, payload_ending_at(chunk, k * chunk));
            assert_eq!(
                (exact.record, exact.first, exact.count),
                (k * chunk, 0, k),
                "a record that ends on boundary {k} with its header inside window 0 counts {k} windows, \
                 chunk_len {chunk}"
            );
            let short = judged(units, payload_ending_at(chunk, k * chunk - 1));
            assert_eq!(
                short.count, k,
                "window {k}, a byte short of full, is counted, chunk_len {chunk}"
            );
            let past = judged(units, payload_ending_at(chunk, k * chunk + 1));
            assert_eq!(
                past.count,
                k + 1,
                "the window the one byte past boundary {k} opens is counted, chunk_len {chunk}"
            );
        }
    }
}

/// A payload of `(c / 4 - 29) * c` bytes is the longest whose header ends inside window 0; one byte more
/// and the header is one whole window, so the first payload byte lies in window 1. Records whose header
/// ends past window 0 count their windows from the first payload window, on a boundary and one byte
/// around it.
#[test]
fn a_header_past_window_0_counts_from_the_first_payload_window() {
    for units in [1, 2] {
        let chunk = units * UNIT;
        let bound = (chunk / 4 - 29) * chunk;
        let inside = judged(units, bound);
        assert!(
            inside.header < chunk && inside.first == 0,
            "a payload of (chunk_len / 4 - 29) * chunk_len bytes has first window 0, chunk_len {chunk}: \
             {inside:?}"
        );
        let reached = judged(units, bound + 1);
        assert_eq!(
            (reached.header, reached.first),
            (chunk, 1),
            "one byte past that bound the header reaches chunk_len, chunk_len {chunk}"
        );
        let windows = chunk / 4;
        for k in [windows + 2, windows + 3, 2 * windows, 3 * windows + 1] {
            let exact = judged(units, payload_ending_at(chunk, k * chunk));
            assert!(
                exact.header >= chunk && exact.first >= 1,
                "premise: the header of the record that ends on boundary {k} ends past window 0, \
                 chunk_len {chunk}: {exact:?}"
            );
            assert_eq!(
                exact.count,
                k - exact.first,
                "the windows from the first payload window to boundary {k} are counted, chunk_len {chunk}"
            );
            // A record one byte short of boundary `k` has a byte in `k` windows from window 0, and one that
            // ends one byte past it in `k + 1`.
            for (end, to_end) in [(k * chunk - 1, k), (k * chunk + 1, k + 1)] {
                let beside = judged(units, payload_ending_at(chunk, end));
                assert!(
                    beside.first >= 1,
                    "premise: the first payload byte of the record that ends at {end} lies past window 0, \
                     chunk_len {chunk}: {beside:?}"
                );
                assert_eq!(
                    beside.count,
                    to_end - beside.first,
                    "the partial window of a record that ends at {end} is counted, chunk_len {chunk}"
                );
            }
        }
    }
}

/// A record length names the payload whose header plus payload it is, and no other length names a payload:
/// `header + payload` grows by one byte with the payload and by five where the payload passes a window end,
/// so the four lengths after a window-exact record, and every length below the empty record's 112 bytes,
/// name none. `ValidRecordConfig::payload_of`, `arithmetic::payload_of` and `RecordPricer::payload_of`
/// answer alike.
#[test]
fn a_record_length_names_exactly_the_payload_division_gives_it() {
    let mut found = Disagreements::new();
    let (mut named, mut unnamed) = (0u64, 0u64);
    for units in UNITS {
        let (valid, chunk) = config(units);
        let pricer = valid.pricer();
        let mut ask = |record: u128, expected: Option<u128>| {
            let record = record as u64;
            let expected = expected.map(|payload| payload as u64);
            let got = (
                valid.payload_of(record),
                arithmetic::payload_of(record, chunk as u64),
                pricer.payload_of(record),
            );
            found.check(got == (expected, expected, expected), || {
                format!(
                    "units {units}, record length {record}: payload_of {got:?}, rule {expected:?}"
                )
            });
        };
        for record in [0, 1, 107, 108, 111] {
            ask(record, None);
            unnamed += 1;
        }
        for payload in byte_counts(chunk, LARGEST) {
            let record = rule(payload, chunk).record;
            ask(record, Some(payload));
            named += 1;
            if payload % chunk == 0 && payload < LARGEST {
                let next = rule(payload + 1, chunk).record;
                assert_eq!(
                    next,
                    record + 5,
                    "the oracle: one more entry and one more byte"
                );
                for gap in 1..=4 {
                    ask(record + gap, None);
                    unnamed += 1;
                }
            }
        }
    }
    assert!(
        named > 25 * 64 && unnamed > 25 * 32,
        "record lengths that name a payload {named}, that name none {unnamed}"
    );
    found.assert_none("a record length names the payload the division rule gives");
}
