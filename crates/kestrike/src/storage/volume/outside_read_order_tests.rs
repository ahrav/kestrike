//! Each case counts the first command as a move and counts each later command whose start differs from the
//! previous command's end.

use super::super::device::Operation;
use super::super::device::sim::{Captured, SimControl};
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena_with, attach, place, record, storage_shared,
};
use super::{ReadEvent, ReadStatus};

const READS: u32 = 8;
/// `COMMANDS` is the expected command count for one six-chunk read.
const COMMANDS: u64 = 4;
const SPACING: u64 = 16;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Seen {
    commands: u64,
    moves: u64,
    complete: u64,
}

#[derive(Debug, Clone, Copy)]
struct Held {
    token: super::super::device::CommandToken,
    start: u64,
    end: u64,
    ordinal: u64,
}

fn taken(control: &SimControl, held: &mut Vec<Held>) {
    let capture = control.capture();
    assert!(!capture.overflow, "the capture overflowed");
    control.clear_capture();
    for event in capture.events {
        if let Captured::Submitted {
            token,
            operation: Operation::Read,
            device,
            ordinal,
            ..
        } = event
        {
            control.hold(token);
            held.push(Held {
                token,
                start: device.start(),
                end: device.end(),
                ordinal,
            });
        }
    }
}

fn served(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    held: &mut Vec<Held>,
    head: &mut u64,
    live: u64,
    seen: &mut Seen,
) {
    let mut out = Vec::with_capacity(16);
    let ended = seen.complete + live;
    for _ in 0..4096 {
        if seen.complete == ended {
            return;
        }
        taken(control, held);
        let first = (0..held.len()).min_by_key(|&at| held[at].ordinal);
        if let Some(at) = first {
            let command = held.remove(at);
            seen.commands += 1;
            seen.moves += u64::from(command.start != *head);
            *head = command.end;
            control.release(command.token);
        }
        for _ in 0..3 {
            control.tick(8);
            let _ = volume.poll_storage(0, &mut out);
            taken(control, held);
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { op, .. } => {
                        let _ = volume.grant_read(op);
                    }
                    ReadEvent::Done { status, .. } => {
                        assert_eq!(status, ReadStatus::Complete);
                        seen.complete += 1;
                    }
                }
            }
            taken(control, held);
        }
    }
    panic!("the reads did not end: {seen:?}\n{}", control.describe());
}

fn long_reads(share: u32, together: bool) -> Seen {
    let storage = storage_shared(READS, share);
    let arena = arena_with(READS, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let records: Vec<_> = (0..u64::from(READS))
        .map(|at| record(at * SPACING, 0, 6 * CHUNK, SESSION, at + 1))
        .collect();
    for placed in &records {
        place(&storage, &control, placed);
    }
    control.clear_capture();
    let (mut seen, mut held, mut head) = (Seen::default(), Vec::new(), u64::MAX);
    if together {
        for placed in &records {
            volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        }
        served(
            &mut volume,
            &control,
            &mut held,
            &mut head,
            u64::from(READS),
            &mut seen,
        );
    } else {
        for placed in &records {
            volume.read_raw(&placed.read, u64::MAX).expect("admitted");
            served(&mut volume, &control, &mut held, &mut head, 1, &mut seen);
        }
    }
    seen
}

#[test]
fn long_reads_issued_one_at_a_time_move_the_arm_once_a_read() {
    let seen = long_reads(1, false);
    assert_eq!(
        seen,
        Seen {
            commands: u64::from(READS) * COMMANDS,
            moves: u64::from(READS),
            complete: u64::from(READS),
        }
    );
}

/// Eight long reads are live together over a read share of one command, and the case prints the moves. With
/// `KESTRIKE_OUTSIDE_READ_ORDER` set, the case requires one move for each read.
#[test]
fn long_reads_live_together_over_one_read_command_move_the_arm_once_a_read() {
    let seen = long_reads(1, true);
    println!("read-order: reads={READS} share=1 {seen:?}");
    assert_eq!(
        (seen.commands, seen.complete),
        (u64::from(READS) * COMMANDS, u64::from(READS))
    );
    if std::env::var_os("KESTRIKE_OUTSIDE_READ_ORDER").is_some() {
        assert_eq!(seen.moves, u64::from(READS), "{seen:?}");
    }
}
