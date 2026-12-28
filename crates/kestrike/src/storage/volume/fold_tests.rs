//! `poll_storage_folding` passes each payload byte to the caller's fold exactly once, in order, and compares the resulting register for each chunk with its checksum in the header.

use super::super::record::RunningCrc;
use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
use super::{ChunkFold, ReadEvent, ReadOp, ReadStatus, TickConfig};

#[derive(Default)]
struct Recorded {
    calls: Vec<(ReadOp, u64, bool, usize)>,
    bytes: Vec<u8>,
    idle: bool,
}

impl ChunkFold for Recorded {
    fn fold(&mut self, op: ReadOp, at: u64, opens: bool, bytes: &[u8], running: &mut RunningCrc) {
        self.calls.push((op, at, opens, bytes.len()));
        self.bytes.extend_from_slice(bytes);
        if !self.idle {
            running.update(bytes);
        }
    }
}

fn read_through(fold: &mut Recorded) -> (ReadOp, Vec<u8>, Vec<u64>, Vec<u8>, Option<ReadStatus>) {
    let storage = storage(2);
    let arena = arena();
    let tick = TickConfig {
        validate_bytes: 3000,
        ..TICK
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    let record = record(3, 100, 5 * CHUNK + 77, SESSION, 9);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");
    let mut out = Vec::with_capacity(8);
    let (mut handed, mut status) = (Vec::new(), None);
    for _ in 0..400 {
        control.tick(64);
        volume.poll_terminals(0, &out);
        let _ = volume.poll_storage_folding(0, &mut out, fold);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { chunk, .. } => {
                    handed.extend_from_slice(chunk.bytes());
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { status: ended, .. } => status = Some(ended),
            }
        }
        if status.is_some() {
            break;
        }
    }
    let starts = (0..record.layout.chunk_count())
        .map(|index| record.layout.chunks(index, index + 1).start)
        .collect();
    (op, record.payload, starts, handed, status)
}

#[test]
fn a_read_s_verification_hands_each_chunk_s_bytes_to_the_fold_once_in_order_from_its_payload_offset()
 {
    let mut fold = Recorded::default();
    let (op, payload, starts, handed, status) = read_through(&mut fold);
    assert_eq!(status, Some(ReadStatus::Complete));
    assert_eq!(handed, payload);
    assert_eq!(fold.bytes, payload, "every payload byte once, in order");
    let mut next = 0;
    for (of, at, _, len) in &fold.calls {
        assert_eq!((*of, *at), (op, next), "a call of {len} bytes");
        assert!(*len > 0 && *len <= 3000, "a call within the turn's budget");
        next += *len as u64;
    }
    let opened: Vec<u64> = fold
        .calls
        .iter()
        .filter(|call| call.2)
        .map(|call| call.1)
        .collect();
    assert_eq!(
        opened, starts,
        "`opens` marks each chunk's first byte and no other"
    );
    assert!(
        fold.calls.len() > starts.len(),
        "premise: the budget stops a fold inside a chunk"
    );
}

#[test]
fn a_fold_that_leaves_the_register_as_it_found_it_ends_the_read_at_its_first_chunk() {
    let mut fold = Recorded {
        idle: true,
        ..Recorded::default()
    };
    let (_, _, _, handed, status) = read_through(&mut fold);
    assert_eq!(status, Some(ReadStatus::ChunkMismatch { index: 0 }));
    assert_eq!(handed, Vec::<u8>::new(), "no byte is handed off");
}
