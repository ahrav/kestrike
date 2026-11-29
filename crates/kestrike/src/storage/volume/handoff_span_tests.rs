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
//!   below the command's `end`. Each read returns what its events carried after the volume, the arena and the
//!   storage are dropped, so every assertion runs with no fixture alive; a read that panics inside the cache
//!   leaves its fixtures undropped and is reported as a value.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::{IO_UNIT, SECTOR};
use super::super::record::{RecordConfig, RecordLayout};
use super::super::restart_sessions;
use super::super::volume_fixture::step;
use super::read::Command;
use super::volume_tests::{
    BUFFER, CHUNK, SESSION, TICK, arena, attach, place, record, storage, storage_reading_ahead,
};
use super::{ReadEvent, ReadStatus};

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

/// What one read through the volume carried.
struct Seen {
    /// The record's payload as the fixture wrote it, before any damage.
    payload: Vec<u8>,
    /// The record's layout.
    layout: RecordLayout,
    /// Each `Chunk` event's payload range and bytes, in arrival order.
    chunks: Vec<(Range<u64>, Vec<u8>)>,
    /// The read's outcome; `None` when no `Done` arrived.
    done: Option<ReadStatus>,
    /// Whether the volume counted a command submitted ahead.
    took_ahead: bool,
}

/// Places a record of `chunks` whole chunks of body, with one byte of chunk `damaged` changed on the device
/// if given, reads it to its `Done` granting one further command after each `Chunk`, and returns what the
/// events carried with every fixture dropped. With `ahead` the storage's reads hold a command ahead and the
/// read is granted one before its header verifies. `Err` names a premise that failed to form or a panic
/// of the read.
fn read(chunks: u32, damaged: Option<u32>, ahead: bool) -> Result<Seen, String> {
    // The record is sealed under `SESSION`, the session of the first fixture authority a thread draws, so
    // each read restarts the thread's session sequence before it attaches its volume.
    let _sessions = restart_sessions();
    let storage = if ahead {
        storage_reading_ahead(2)
    } else {
        storage(2)
    };
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut placed = record(0, 0, chunks * CHUNK, SESSION, 0x5eed + u64::from(chunks));
    let (payload, layout) = (placed.payload.clone(), placed.layout);
    let c = u64::from(CHUNK);
    let premise = if BUFFER != 2 * CHUNK || layout.header_bytes() as u64 >= c {
        Err("premise: a command holds two windows and the header lies in window 0".to_string())
    } else {
        Ok(())
    };
    if let Some(index) = damaged {
        // With the header in window 0, chunk `index` begins at record byte `index * c` for every index above 0.
        let at = (u64::from(index) * c + 5) as usize;
        if index == 0 || at >= layout.record_len() as usize {
            return Err(format!(
                "premise: chunk {index} has no byte at record byte {at}"
            ));
        }
        placed.bytes[at] ^= 0x40;
    }
    place(&storage, &control, &placed);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let op = volume
            .read_raw(&placed.read, u64::MAX)
            .map_err(|refusal| format!("premise: the read was refused admission: {refusal:?}"))?;
        if ahead {
            // Granted while the first command is outstanding, the read submits its second command ahead.
            let _ = volume.grant_read(op);
        }
        let mut seen = Seen {
            payload,
            layout,
            chunks: Vec::new(),
            done: None,
            took_ahead: volume.report().reads_ahead != 0,
        };
        let mut out = Vec::with_capacity(8);
        for _ in 0..64 {
            step(&mut volume, &control, &mut out);
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { range, chunk, .. } => {
                        seen.chunks.push((range, chunk.bytes().to_vec()));
                        // Each later command needs its own grant; a refused grant is the read's own end.
                        let _ = volume.grant_read(op);
                    }
                    ReadEvent::Done { status, .. } => {
                        seen.done.get_or_insert(status);
                    }
                }
            }
            if seen.done.is_some() && control.outstanding() == 0 {
                break;
            }
        }
        Ok::<_, String>(seen)
    }));
    let seen = match outcome {
        Ok(seen) => premise.and(seen),
        Err(panic) => {
            let text = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
                .unwrap_or_default();
            // The read unwound through the volume: its fixtures hold a command and a buffer mid-read, and
            // their destructors would object while this verdict is still undecided.
            std::mem::forget(volume);
            std::mem::forget(arena);
            std::mem::forget(storage);
            return Err(format!("the read panicked inside the cache: {text}"));
        }
    };
    drop(volume);
    drop(arena);
    drop(storage);
    seen
}

/// One past the last payload byte of chunk `index` of `seen`'s record, from the record format.
fn chunk_end(seen: &Seen, index: u32) -> u64 {
    let record = (seen.layout.header_bytes() as u64, seen.layout.payload_len());
    let (range, _) = format_span(u64::from(CHUNK), record, 0, (0, index + 1))
        .expect("the record holds the chunk");
    range.end
}

/// The read handed off exactly payload bytes `0..end`: its `Chunk` events tile that range in order and each
/// carries its range's bytes of the payload, no byte more.
fn handed_off_exactly(seen: &Seen, end: u64, case: &str) {
    let mut next = 0;
    for (range, bytes) in &seen.chunks {
        assert_eq!(
            range.start, next,
            "{case}: the chunks arrive in payload order"
        );
        assert_eq!(
            bytes.len() as u64,
            range.end - range.start,
            "{case}: a chunk carries as many bytes as its range names"
        );
        assert!(
            range.end <= end,
            "{case}: no byte at or past {end} is handed off, got {range:?}"
        );
        assert!(
            bytes[..] == seen.payload[range.start as usize..range.end as usize],
            "{case}: the bytes handed off as {range:?} are that range of the payload"
        );
        next = range.end;
    }
    assert_eq!(next, end, "{case}: every byte before {end} is handed off");
}

/// The read of `chunks` body chunks whose chunk `damaged`, the second chunk of its command, is damaged:
/// it ends `ChunkMismatch` at that chunk with exactly the chunks before it handed off.
fn damaged_read_hands_off_the_chunks_before(chunks: u32, damaged: u32, ahead: bool, case: &str) {
    let seen = match read(chunks, Some(damaged), ahead) {
        Ok(seen) => seen,
        Err(text) => panic!("{case}: {text}"),
    };
    assert_eq!(
        seen.took_ahead, ahead,
        "premise, {case}: the read holds a command ahead exactly when the scene asks for one"
    );
    assert_eq!(
        seen.done,
        Some(ReadStatus::ChunkMismatch { index: damaged }),
        "{case}: the read ends at the damaged chunk"
    );
    handed_off_exactly(&seen, chunk_end(&seen, damaged - 1), case);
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

/// The same record undamaged reads complete, with and without a command ahead, and hands off
/// its whole payload.
#[test]
fn an_undamaged_record_hands_off_its_whole_payload() {
    for ahead in [false, true] {
        let case = if ahead {
            "an undamaged read with a command ahead"
        } else {
            "an undamaged read"
        };
        let seen = match read(5, None, ahead) {
            Ok(seen) => seen,
            Err(text) => panic!("{case}: {text}"),
        };
        assert_eq!(
            seen.took_ahead, ahead,
            "premise, {case}: the read holds a command ahead exactly when the scene asks for one"
        );
        assert_eq!(seen.done, Some(ReadStatus::Complete), "{case}");
        handed_off_exactly(&seen, seen.payload.len() as u64, case);
    }
}
