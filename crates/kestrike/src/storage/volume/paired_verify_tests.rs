//! A command whose buffer holds a run of four or more chunks of one length verifies that run two chunks at a
//! time on a mechanism that folds pairs, and every read ends as the in-order verification ends it: the same
//! events, the same status and, for a damaged record, the lowest damaged chunk's index with exactly the chunks
//! before it handed off.
//!
//! Every test reads one record of seven windows of body through `Volume::read_raw` over the simulated device
//! with read buffers of eight windows, so one command holds chunks 0 to 7: chunk 0 behind the header, the six
//! whole chunks 1 to 6, and chunk 7 with the payload's last bytes. With the tick's whole budget the six whole
//! chunks pair as (1, 4), (2, 5) and (3, 6).
//!
//! The volume's count of validated bytes tells which path ran. A pair with a damaged second chunk verifies
//! its first chunk, and the in-order fold then folds the chunks from the next one, the pair's second chunk
//! among them a second time. So a read with chunk 4 damaged validates six windows where the pairs run and five
//! where chunks verify in order.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{Mode, SimConfig, StatusForm};
use super::super::ledger::EngineBudget;
use super::super::record::{Crc32c, RecordConfig};
use super::super::restart_sessions;
use super::super::volume_fixture::{attached, bootstrap, step};
use super::raw_read_damage_tests::{Read, Seen, hands_off_exactly_then_done};
use super::volume_tests::{
    CAPACITY, CHUNK, DEPTH, SESSION, TICK, arena_with_reads, place, record, storage_sized, submits,
};
use super::{ReadEvent, ReadStatus, TickConfig, Volume};

/// Windows of body in each record, and windows a read buffer holds.
const BODY: u32 = 7;
const WINDOWS: u32 = 8;

/// Places a record of `BODY` windows of body with one payload byte of each chunk of `damaged` changed, reads
/// it to its `Done` under `tick`, and returns the read's events and the bytes the volume validated, with every
/// fixture dropped. `Err` names a premise that failed to form or a panic of the read.
fn read(damaged: &[u32], tick: TickConfig) -> Result<(Read, u64), String> {
    let _sessions = restart_sessions();
    let storage = storage_sized(
        2,
        RecordConfig { chunk_len: CHUNK },
        (BODY * CHUNK) as usize,
    )
    .map_err(|refusal| format!("premise: the storage was refused: {refusal:?}"))?;
    let arena = arena_with_reads(2, WINDOWS * CHUNK);
    // The device moves a whole read buffer a command, so a command's windows are the buffer's.
    let (disk, control) = attached(SimConfig {
        seed: 7,
        capacity: CAPACITY,
        queue_depth: u32::from(DEPTH),
        max_transfer: WINDOWS * CHUNK,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: crate::storage::device::sim::SCRIPT,
    });
    let mut budget = EngineBudget::new(1 << 24);
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        DEPTH,
        tick,
        &mut budget,
    )
    .map_err(|(error, _)| format!("premise: the volume did not attach: {error:?}"))?;
    bootstrap(&mut volume, &control);
    let mut placed = record(0, 0, BODY * CHUNK, SESSION, 0x41A1);
    let (payload, layout) = (placed.payload.clone(), placed.layout);
    let (c, header) = (u64::from(CHUNK), layout.header_bytes() as u64);
    if layout.chunk_count() != WINDOWS || header == 0 || header >= c {
        return Err(
            "premise: the record holds eight chunks and its header lies in window 0".to_string(),
        );
    }
    for &index in damaged {
        // Chunk 0 begins behind the header; every later chunk begins at its window's first byte.
        let at = if index == 0 {
            header + 5
        } else {
            u64::from(index) * c + 5
        };
        if index >= WINDOWS || at >= header + layout.payload_len() {
            return Err(format!(
                "premise: chunk {index} has no payload byte at record byte {at}"
            ));
        }
        placed.bytes[at as usize] ^= 0x40;
    }
    place(&storage, &control, &placed);
    let before = submits(&control);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let op = volume
            .read_raw(&placed.read, u64::MAX)
            .map_err(|refusal| format!("premise: the read was refused admission: {refusal:?}"))?;
        let mut events = Vec::new();
        let mut out = Vec::with_capacity(8);
        let mut after_done = 0;
        for _ in 0..64 {
            step(&mut volume, &control, &mut out);
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { range, chunk, .. } => {
                        events.push(Seen::Chunk(range, chunk.bytes().to_vec()));
                        let _ = volume.grant_read(op);
                    }
                    ReadEvent::Done { status, info, .. } => {
                        events.push(Seen::Done(status, info.is_some()));
                    }
                }
            }
            if events.iter().any(|event| matches!(event, Seen::Done(..)))
                && control.outstanding() == 0
            {
                after_done += 1;
                if after_done > 2 {
                    break;
                }
            }
        }
        let read = Read {
            payload,
            layout,
            header,
            events,
            commands: submits(&control) - before,
            took_ahead: false,
        };
        Ok::<_, String>((read, volume.report().validated_bytes))
    }));
    let seen = match outcome {
        Ok(seen) => seen,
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

/// One past the last payload byte of the chunks before chunk `index`: chunk 0 holds the payload bytes of
/// window 0 behind the header and chunk `i` those of window `i`.
fn chunks_before(header: u64, index: u32) -> u64 {
    if index == 0 {
        0
    } else {
        u64::from(index) * u64::from(CHUNK) - header
    }
}

fn read_or_panic(damaged: &[u32], tick: TickConfig, case: &str) -> (Read, u64) {
    match read(damaged, tick) {
        Ok(seen) => seen,
        Err(text) => panic!("{case}: {text}"),
    }
}

/// The control: the undamaged record arrives as exactly its payload and ends `Complete`, from one command,
/// and the volume validated each byte of the record's eight windows once less the last window's padding.
#[test]
fn an_undamaged_record_of_six_whole_chunks_arrives_as_exactly_its_payload() {
    let case = "an undamaged record";
    let (seen, validated) = read_or_panic(&[], TICK, case);
    assert_eq!(
        seen.commands, 1,
        "premise, {case}: one command holds the record"
    );
    hands_off_exactly_then_done(
        &seen,
        seen.payload.len() as u64,
        ReadStatus::Complete,
        true,
        case,
    );
    assert_eq!(
        validated,
        seen.header + seen.payload.len() as u64,
        "{case}: every byte of the header and the payload is validated once"
    );
}

/// Each chunk damaged alone ends the read `ChunkMismatch` at that chunk with exactly the chunks before it
/// handed off: chunk 0 and chunk 7, which verify in order, each first chunk of a pair (1, 2, 3) and each
/// second chunk of a pair (4, 5, 6).
#[test]
fn a_damaged_chunk_ends_the_read_at_that_chunk_wherever_it_stands_in_a_pair() {
    for damaged in 0..WINDOWS {
        let case = format!("chunk {damaged} damaged");
        let (seen, _) = read_or_panic(&[damaged], TICK, &case);
        hands_off_exactly_then_done(
            &seen,
            chunks_before(seen.header, damaged),
            ReadStatus::ChunkMismatch { index: damaged },
            true,
            &case,
        );
    }
}

/// With two chunks damaged the read ends at the lower one. In (4, 2) and (6, 3) the higher chunk is folded
/// first, as the second chunk of an earlier pair; in (5, 2) both chunks are one pair; in (7, 1) the higher
/// chunk verifies in order behind the pairs.
#[test]
fn two_damaged_chunks_end_the_read_at_the_lower_one() {
    for (higher, lower) in [(4, 2), (6, 3), (5, 2), (7, 1), (4, 1), (6, 5)] {
        let case = format!("chunks {higher} and {lower} damaged");
        let (seen, _) = read_or_panic(&[higher, lower], TICK, &case);
        hands_off_exactly_then_done(
            &seen,
            chunks_before(seen.header, lower),
            ReadStatus::ChunkMismatch { index: lower },
            true,
            &case,
        );
    }
}

/// The count of validated bytes shows the path. With chunk 4 damaged, the in-order verification folds windows
/// 0 to 4, five windows. The paired verification folds window 0, then chunks 1 and 4 as the first pair, and
/// then chunks 2, 3 and 4 in order, six windows.
#[test]
fn a_damaged_second_chunk_of_a_pair_is_folded_twice_where_pairs_fold_at_once() {
    let case = "chunk 4 damaged";
    let (seen, validated) = read_or_panic(&[4], TICK, case);
    hands_off_exactly_then_done(
        &seen,
        chunks_before(seen.header, 4),
        ReadStatus::ChunkMismatch { index: 4 },
        true,
        case,
    );
    let windows = if Crc32c::detect().folds_pairs() { 6 } else { 5 };
    assert_eq!(
        validated,
        windows * u64::from(CHUNK),
        "{case}: the windows the volume validated"
    );
}

/// A tick whose budget covers one pair and one more chunk verifies two whole chunks as one pair in each tick
/// that starts on a whole chunk with four or more of them left, and the read still arrives as exactly its
/// payload with each byte validated once.
#[test]
fn a_budget_of_three_chunks_a_tick_verifies_the_record_over_several_ticks() {
    let case = "a budget of three chunks a tick";
    let tick = TickConfig {
        validate_bytes: 3 * CHUNK as usize,
        ..TICK
    };
    let (seen, validated) = read_or_panic(&[], tick, case);
    hands_off_exactly_then_done(
        &seen,
        seen.payload.len() as u64,
        ReadStatus::Complete,
        true,
        case,
    );
    assert_eq!(
        validated,
        seen.header + seen.payload.len() as u64,
        "{case}: every byte of the header and the payload is validated once"
    );
    let (seen, _) = read_or_panic(&[5], tick, "chunk 5 damaged under that budget");
    hands_off_exactly_then_done(
        &seen,
        chunks_before(seen.header, 5),
        ReadStatus::ChunkMismatch { index: 5 },
        true,
        "chunk 5 damaged under that budget",
    );
}

/// A tick whose budget is exactly one pair still decides a damaged read. With chunk 2 damaged, the first
/// tick spends its budget on window 0 and chunk 1, and the second tick's whole budget goes to the pair of
/// chunks 2 and 3, whose first chunk fails: the read ends at chunk 2 in that tick. With chunk 3 damaged, that
/// pair verifies chunk 2 alone, and the next tick's pair of chunks 3 and 4 ends the read at chunk 3. A pass
/// that left a failing first chunk to an in-order fold with no budget left would never end either read.
#[test]
fn a_budget_of_exactly_one_pair_a_tick_ends_a_damaged_read_at_its_chunk() {
    let tick = TickConfig {
        validate_bytes: 2 * CHUNK as usize,
        ..TICK
    };
    let case = "a budget of two chunks a tick";
    let (seen, _) = read_or_panic(&[], tick, case);
    hands_off_exactly_then_done(
        &seen,
        seen.payload.len() as u64,
        ReadStatus::Complete,
        true,
        case,
    );
    for damaged in [2, 3] {
        let case = format!("chunk {damaged} damaged under a budget of two chunks a tick");
        let (seen, _) = read_or_panic(&[damaged], tick, &case);
        hands_off_exactly_then_done(
            &seen,
            chunks_before(seen.header, damaged),
            ReadStatus::ChunkMismatch { index: damaged },
            true,
            &case,
        );
    }
}
