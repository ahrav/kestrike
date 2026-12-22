//! Every command of a read hands off chunks `first..upto` as exactly those chunks' payload bytes.
//!
//! For a layout the header check admits, a read ending at or past the record and commands of `windows` whole
//! windows that hold the largest admissible header, the first command, any later planned command and the
//! command submitted ahead of either each hand off chunks `first..upto` as buffer bytes inside `0..len`, and
//! those bytes are exactly the chunks' payload bytes.
//!
//! Two kinds of test state it.
//!
//! - `every_command_hands_off_exactly_the_chunks_first_upto` plans commands with `Command::plan` and
//!   `Command::following` as the read path does, at five chunk lengths and at payloads around the first
//!   window's boundary, and compares `Command::handed_off(layout, upto)` for every `upto` in
//!   `first + 1..=end` with the span the record format gives. The format span is summed chunk by chunk from
//!   three facts only: the payload is record bytes `header..header + payload`, window `k` is record bytes
//!   `k * c..(k + 1) * c`, and chunk `i` holds the payload bytes of window `header / c + i`.
//! - The three `a_damaged_chunk_*` tests and the undamaged read take a record through the volume over the
//!   simulated device. One chunk that is the second of its command is damaged on the device, in the first
//!   command, in a later planned command and in a command submitted ahead, so the hand-off stops at an `upto`
//!   below the command's `end`. The reads go through `raw_read_damage_tests::read`, which returns what a
//!   read's events carried after the volume, the arena and the storage are dropped, and are held to its
//!   `hands_off_exactly_then_done`; a damaged read's expected end comes from `format_span`.

use std::ops::Range;

use super::super::device::{IO_UNIT, SECTOR};
use super::super::record::{RecordConfig, RecordLayout};
use super::ReadStatus;
use super::raw_read_damage_tests::{Read, Scene, hands_off_exactly_then_done, read};
use super::read::Command;
use super::volume_tests::CHUNK;

/// The payload bytes chunks `first..upto` cover and where they lie in a buffer read from record byte
/// `offset`, from the record format: the payload is record bytes `header..header + payload`, window `k` is
/// record bytes `k * c..(k + 1) * c`, and chunk `i` holds the payload bytes of window `header / c + i`.
/// The span is built one chunk at a time; `None` when a chunk holds no payload byte or does not begin
/// where the chunk before it ended.
fn format_span(
    c: u64,
    (header, payload): (u64, u64),
    offset: u64,
    (first, upto): (u32, u32),
) -> Option<(Range<u64>, Range<usize>)> {
    let record = header..header + payload;
    let mut span: Option<Range<u64>> = None;
    for chunk in first..upto {
        let window = header / c + u64::from(chunk);
        let held = (window * c).max(record.start)..((window + 1) * c).min(record.end);
        if held.start >= held.end {
            return None;
        }
        span = Some(match span {
            None => held,
            Some(before) if before.end == held.start => before.start..held.end,
            Some(_) => return None,
        });
    }
    let span = span?;
    let in_buffer =
        span.start.checked_sub(offset)? as usize..span.end.checked_sub(offset)? as usize;
    Some((span.start - header..span.end - header, in_buffer))
}

/// The format span against values worked by hand for a payload of three 4096-byte windows. Its header is
/// 124 bytes, so chunk 0 is payload bytes `0..3972` at record bytes `124..4096`, chunk 1 is `3972..8068`,
/// chunk 2 is `8068..12164`, and chunk 3 is the last 124 payload bytes in window 3.
#[test]
fn the_format_span_matches_a_hand_worked_record() {
    let record = (124, 3 * 4096);
    assert_eq!(
        format_span(4096, record, 0, (0, 1)),
        Some((0..3972, 124..4096))
    );
    assert_eq!(
        format_span(4096, record, 0, (0, 2)),
        Some((0..8068, 124..8192))
    );
    assert_eq!(
        format_span(4096, record, 4096, (1, 3)),
        Some((3972..12164, 0..8192))
    );
    assert_eq!(
        format_span(4096, record, 8192, (3, 4)),
        Some((12164..12288, 4096..4220))
    );
    assert_eq!(
        format_span(4096, record, 0, (4, 5)),
        None,
        "a record of four chunks has no chunk 4"
    );
}

/// What the checks of one layout counted.
#[derive(Default)]
struct Checked {
    /// Hand-offs compared with the format span.
    hand_offs: usize,
    /// Those whose `upto` lay below the command's `end`.
    partial: usize,
    /// Commands submitted ahead that were compared.
    ahead: usize,
    /// Later planned commands that were compared.
    later: usize,
}

/// Compares every hand-off of `command`, `upto` in `first + 1..=end`, with the format span; the first
/// difference is returned as text.
fn check_command(
    case: &str,
    command: &Command,
    layout: &RecordLayout,
    checked: &mut Checked,
) -> Result<(), String> {
    let c = u64::from(layout.chunk_len());
    let record = (layout.header_bytes() as u64, layout.payload_len());
    if command.end > layout.chunk_count() || command.first > command.end {
        return Err(format!(
            "{case}: {command:?} names chunks outside the record's {}",
            layout.chunk_count()
        ));
    }
    for upto in command.first + 1..=command.end {
        let (range, bytes) = command.handed_off(layout, upto);
        let expected = format_span(c, record, command.offset, (command.first, upto));
        if bytes.start > bytes.end || bytes.end > command.len as usize {
            return Err(format!(
                "{case}: {command:?} hands off chunks {}..{upto} as buffer bytes {bytes:?}, outside 0..{}",
                command.first, command.len
            ));
        }
        if expected != Some((range.clone(), bytes.clone())) {
            return Err(format!(
                "{case}: {command:?} hands off chunks {}..{upto} as payload {range:?} at buffer bytes \
                 {bytes:?}; the record format gives {expected:?}",
                command.first
            ));
        }
        checked.hand_offs += 1;
        checked.partial += usize::from(upto < command.end);
    }
    Ok(())
}

#[unit_fixture]
/// Plans one read of `layout` ending at `end` in commands of `windows` windows, as the read path does, and
/// checks the first command, every later planned command, and the command submitted ahead of each.
fn check_read(
    case: &str,
    layout: &RecordLayout,
    windows: u32,
    end: u64,
    checked: &mut Checked,
) -> Result<(), String> {
    let chunk_len = layout.chunk_len();
    // The first command is planned before its header is known and takes its chunks once the header verified.
    let mut first = Command::plan(chunk_len, None, 0, end, windows);
    first.end = first.chunks_end(layout);
    check_command(&format!("{case}, first command"), &first, layout, checked)?;
    let mut newest = first;
    // A record of more commands than this is checked at its first commands and at its last chunk's.
    for _ in 0..8 {
        if newest.leaves(end) {
            // The command ahead is sized before the header and takes its chunks from the command before it.
            let mut ahead = newest.following(chunk_len, end, windows);
            ahead.first = newest.end;
            ahead.end = ahead.chunks_end(layout);
            check_command(&format!("{case}, command ahead"), &ahead, layout, checked)?;
            checked.ahead += 1;
        }
        if newest.end >= layout.chunk_count() {
            return Ok(());
        }
        let later = Command::plan(chunk_len, Some(layout), newest.end, end, windows);
        if later.end <= later.first {
            return Err(format!(
                "{case}: the later command {later:?} holds no chunk"
            ));
        }
        check_command(&format!("{case}, later command"), &later, layout, checked)?;
        checked.later += 1;
        newest = later;
    }
    let last = layout.chunk_count() - 1;
    let later = Command::plan(chunk_len, Some(layout), last, end, windows);
    check_command(
        &format!("{case}, last chunk's command"),
        &later,
        layout,
        checked,
    )
}

/// For chunk lengths of 1, 2, 3, 16 and 257 units, payloads around the first window's boundary and of
/// several windows, reads ending at the record's last sector and at its last unit, and commands of the
/// fewest windows that hold the header and a chunk, one more and three more: the first command, each
/// later planned command and each command ahead hand off chunks `first..upto`, for every `upto`, as the
/// payload range and the buffer range the record format gives, inside the command's `len` bytes.
#[test]
fn every_command_hands_off_exactly_the_chunks_first_upto() {
    let mut checked = Checked::default();
    let mut verdict = Ok(());
    'cases: for units in [1u32, 2, 3, 16, 257] {
        let chunk_len = units * IO_UNIT as u32;
        let config = RecordConfig { chunk_len }
            .validate()
            .expect("a unit multiple is a valid chunk length");
        let c = u64::from(chunk_len);
        // A record of one chunk has a header of 116 bytes, so `single` payload bytes fill window 0.
        let single = c - 116;
        let payloads = [
            1,
            single - 1,
            single,
            single + 1,
            c,
            c + 1,
            2 * c - 120,
            2 * c - 119,
            3 * c + 5,
            7 * c - 1,
        ];
        for payload in payloads {
            for metadata in [0, payload / 3] {
                let layout = config.layout(metadata as u32, (payload - metadata) as u32);
                let least = (layout.header_bytes() as u64 / c + 1) as u32;
                let sector_end = layout.record_len().next_multiple_of(SECTOR as u64);
                let unit_end = layout.record_units() * IO_UNIT as u64;
                for windows in [least, least + 1, least + 3] {
                    for end in [sector_end, unit_end] {
                        let case = format!(
                            "chunk length {c}, metadata {metadata}, payload {payload}, {windows} windows, \
                             read end {end}"
                        );
                        verdict = check_read(&case, &layout, windows, end, &mut checked);
                        if verdict.is_err() {
                            break 'cases;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(verdict, Ok(()));
    assert!(
        checked.partial > 0 && checked.ahead > 0 && checked.later > 0,
        "premise: the cases hold a hand-off below its command's end ({}), a command ahead ({}) and a \
         later planned command ({}) among {} hand-offs",
        checked.partial,
        checked.ahead,
        checked.later,
        checked.hand_offs
    );
}

#[unit_fixture]
/// One past the last payload byte of chunk `index` of `seen`'s record, from the record format.
fn chunk_end(seen: &Read, index: u32) -> u64 {
    let record = (seen.layout.header_bytes() as u64, seen.layout.payload_len());
    let (range, _) = format_span(u64::from(CHUNK), record, 0, (0, index + 1))
        .expect("the record holds the chunk");
    range.end
}

#[unit_fixture]
/// The read of `chunks` body chunks whose chunk `damaged`, the second chunk of its command, is damaged:
/// it ends `ChunkMismatch` at that chunk with exactly the chunks before it handed off, and its `Done` carries
/// the `info` of the header that verified.
fn damaged_read_hands_off_the_chunks_before(chunks: u32, damaged: u32, ahead: bool, case: &str) {
    let seen = match read(chunks, Scene::Damaged(damaged), ahead) {
        Ok(seen) => seen,
        Err(text) => panic!("{case}: {text}"),
    };
    assert_eq!(
        seen.took_ahead, ahead,
        "premise, {case}: the read holds a command ahead exactly when the scene asks for one"
    );
    hands_off_exactly_then_done(
        &seen,
        chunk_end(&seen, damaged - 1),
        ReadStatus::ChunkMismatch { index: damaged },
        true,
        case,
    );
}

/// The first command holds chunks 0 and 1. With chunk 1 damaged it hands off chunk 0's bytes alone.
#[test]
fn a_damaged_chunk_after_the_first_commands_first_hands_off_only_the_chunks_before_it() {
    damaged_read_hands_off_the_chunks_before(3, 1, false, "chunk 1 of the first command");
}

/// The second command, planned after the header verified, holds chunks 2 and 3. With chunk 3 damaged the
/// read hands off chunks 0 to 2 and nothing of chunk 3.
#[test]
fn a_damaged_chunk_after_a_later_planned_commands_first_hands_off_only_the_chunks_before_it() {
    damaged_read_hands_off_the_chunks_before(5, 3, false, "chunk 3 of the later planned command");
}

/// The second command, submitted ahead of the header, holds chunks 2 and 3. With chunk 3 damaged the read
/// hands off chunks 0 to 2 and nothing of chunk 3.
#[test]
fn a_damaged_chunk_after_a_command_aheads_first_hands_off_only_the_chunks_before_it() {
    damaged_read_hands_off_the_chunks_before(5, 3, true, "chunk 3 of the command ahead");
}

/// The same record undamaged reads complete, with and without a command ahead, hands off its whole payload
/// and ends with a `Done` that carries `info`.
#[test]
fn an_undamaged_record_hands_off_its_whole_payload() {
    for ahead in [false, true] {
        let case = if ahead {
            "an undamaged read with a command ahead"
        } else {
            "an undamaged read"
        };
        let seen = match read(5, Scene::Intact, ahead) {
            Ok(seen) => seen,
            Err(text) => panic!("{case}: {text}"),
        };
        assert_eq!(
            seen.took_ahead, ahead,
            "premise, {case}: the read holds a command ahead exactly when the scene asks for one"
        );
        hands_off_exactly_then_done(
            &seen,
            seen.payload.len() as u64,
            ReadStatus::Complete,
            true,
            case,
        );
    }
}
