//! A read whose kept grant's submit found no room, for its next command or for a command
//! ahead, waits in the waiting set, and a tick submits from that set only while reads hold fewer than
//! `read_commands` table slots, stopping at the first submit refused as full.
//!
//! Every test runs one scene on a volume without read-ahead (`storage_shared`), whose read share of three
//! table slots and submit burst of eight never bound the scene's three reads. Each read names a record of
//! two commands and is granted while its first command is outstanding, so each holds a kept grant for its
//! next command. The scene arms `refusals` `QueueFull` refusals at the simulated device and then polls:
//!
//! - The serving call is the poll that delivers the first commands' chunks. It is the call that tries the
//!   kept commands, so with a refusal armed it meets the first refusal. The scene reads the commands the
//!   call reported submitted, the submits the device refused during it, the chunks it delivered, the ready
//!   and waiting sets after it and each read's grant.
//! - Three more polls with no device step between, each read the same way.
//! - Then device steps and polls until every read has its `Done`.
//!
//! The expected values are written out from that rule. With one refusal armed the serving call submits
//! nothing and the device refuses once, although two other kept grants, seven more submits of the burst and
//! three free table slots remain; the call still delivers every read's first chunk; all three reads wait
//! with their grants, and the next poll submits all three. With one refusal armed per read, each poll is
//! refused once and submits nothing until the refusals are spent. The sibling arms none: the serving call
//! submits the three kept commands itself. In every case each read ends `Complete` with its record's bytes.
//!
//! Each test reads its observations into a value, lets the volume, the arena and the storage go, and then
//! asserts, so a failure ends in the test's own result line.

use super::super::device::sim::{Event, SimControl};
use super::lifecycle_tests::step;
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena_with, attach, place, queue_full, record, storage_shared,
};
use super::{ReadEvent, ReadOp, ReadStatus};
use crate::sim::round::{Act, Actor, round, turn_until};

/// The reads of the scene, each with a kept grant for its second command.
const READS: usize = 3;
/// The polls after the serving call that the scene reads one by one.
const LATER: usize = 3;

/// What one poll did.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Poll {
    /// The commands the call reported submitted.
    submitted: u32,
    /// The submits the device refused during the call.
    refused: usize,
    /// The reads whose chunk the call delivered, by their index in the scene, in ascending order.
    chunks: Vec<usize>,
    /// The members of the ready set and of the waiting set after the call.
    sets: (u32, u32),
    /// Each read's grant after the call, `None` for a read whose record is gone.
    granted: Vec<Option<bool>>,
}

impl Poll {
    /// What the poll that just returned `submitted` did: `before` is the device's refused submits when
    /// the call began, and `out` holds the events it delivered, which `gathered` takes.
    fn read(
        submitted: u32,
        before: usize,
        volume: &TestVolume<'_, '_>,
        control: &SimControl,
        gathered: &mut Gathered,
        out: &mut Vec<ReadEvent<'_>>,
    ) -> Self {
        Self {
            submitted,
            refused: refused(control) - before,
            chunks: gathered.take(out),
            sets: (volume.ready.members(), volume.waiting.members()),
            granted: gathered
                .ops
                .iter()
                .map(|op| {
                    volume
                        .reads
                        .get(op.slot, op.generation)
                        .map(|record| record.granted)
                })
                .collect(),
        }
    }
}

#[derive(Debug)]
struct Observed {
    /// The commands the device accepted before the serving call: each read's first.
    first_commands: usize,
    serving: Poll,
    later: Vec<Poll>,
    /// The volume's count of refused read submits after the last of the later polls.
    reads_refused: u64,
    /// The commands the device accepted in the whole scene.
    accepted: usize,
    statuses: Vec<Option<ReadStatus>>,
    /// Whether each read's delivered ranges were contiguous from zero and its bytes its record's payload.
    exact: Vec<bool>,
}

fn refused(control: &SimControl) -> usize {
    control
        .events()
        .iter()
        .filter(|event| matches!(event, Event::Refused { .. }))
        .count()
}

fn accepted(control: &SimControl) -> usize {
    control
        .events()
        .iter()
        .filter(|event| matches!(event, Event::Submitted(..)))
        .count()
}

/// The bytes and the end of the ranges each read was handed, and its outcome.
struct Gathered {
    ops: Vec<ReadOp>,
    bytes: Vec<Vec<u8>>,
    contiguous: Vec<bool>,
    statuses: Vec<Option<ReadStatus>>,
}

impl Gathered {
    /// Takes every event out of `out`; returns the reads that were handed a chunk, in ascending order.
    fn take(&mut self, out: &mut Vec<ReadEvent<'_>>) -> Vec<usize> {
        let mut chunks = Vec::new();
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk {
                    op, range, chunk, ..
                } => {
                    let at = self
                        .ops
                        .iter()
                        .position(|of| *of == op)
                        .expect("a read of the scene");
                    self.contiguous[at] &= range.start == self.bytes[at].len() as u64
                        && range.end - range.start == chunk.bytes().len() as u64;
                    self.bytes[at].extend_from_slice(chunk.bytes());
                    chunks.push(at);
                }
                ReadEvent::Done { op, status, .. } => {
                    let at = self
                        .ops
                        .iter()
                        .position(|of| *of == op)
                        .expect("a read of the scene");
                    self.contiguous[at] &= self.statuses[at].replace(status).is_none();
                }
            }
        }
        chunks.sort_unstable();
        chunks
    }
}

fn observe(refusals: usize) -> Observed {
    let storage = storage_shared(READS as u32, READS as u32);
    let arena = arena_with(8, 4);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let records: Vec<_> = (0..READS as u64)
        .map(|index| record(index * 16, 0, 2 * CHUNK, SESSION, 40 + index))
        .collect();
    for record in &records {
        place(&storage, &control, record);
    }
    let before_reads = accepted(&control);
    let ops: Vec<ReadOp> = records
        .iter()
        .map(|record| volume.read_raw(&record.read, u64::MAX).expect("admitted"))
        .collect();
    // Each grant is made while the read's first command is outstanding, so it is kept for the second.
    for op in &ops {
        volume.grant_read(*op).expect("live");
    }
    let first_commands = accepted(&control) - before_reads;
    let mut gathered = Gathered {
        ops: ops.clone(),
        bytes: vec![Vec::new(); READS],
        contiguous: vec![true; READS],
        statuses: vec![None; READS],
    };
    for _ in 0..refusals {
        control.refuse_next(queue_full());
    }

    let mut out = Vec::with_capacity(16);
    // The serving call: the first poll that delivers an event.
    let (mut before, mut report) = (0, None);
    turn_until(|| {
        let mut device = || control.tick(8);
        let mut poll = || {
            before = refused(&control);
            report = Some(volume.poll_storage(0, &mut out));
        };
        round(&mut [
            Act::new(Actor::Disk(0), &mut device),
            Act::new(Actor::Volume(0), &mut poll),
        ]);
        !out.is_empty()
    });
    let report = report.expect("the round polled the volume");
    let serving = Poll::read(
        report.submitted,
        before,
        &volume,
        &control,
        &mut gathered,
        &mut out,
    );
    let mut later = Vec::new();
    for _ in 0..LATER {
        let before = refused(&control);
        let submitted = volume.poll_storage(0, &mut out).submitted;
        later.push(Poll::read(
            submitted,
            before,
            &volume,
            &control,
            &mut gathered,
            &mut out,
        ));
    }
    let reads_refused = volume.report().reads_refused;

    for _ in 0..64 {
        if gathered.statuses.iter().all(Option::is_some) {
            break;
        }
        step(&mut volume, &control, 0, &mut out);
        gathered.take(&mut out);
    }
    let accepted = accepted(&control) - before_reads;
    let exact = (0..READS)
        .map(|at| gathered.contiguous[at] && gathered.bytes[at] == records[at].payload)
        .collect();
    let statuses = gathered.statuses;
    drop(out);
    drop(volume);
    drop(arena);
    drop(storage);
    Observed {
        first_commands,
        serving,
        later,
        reads_refused,
        accepted,
        statuses,
        exact,
    }
}

/// A poll that submitted and delivered nothing, was refused nothing and left `waiting` reads waiting,
/// each read's record live with its grant kept or spent as `granted` says.
fn idle(waiting: u32, granted: bool) -> Poll {
    Poll {
        submitted: 0,
        refused: 0,
        chunks: vec![],
        sets: (0, waiting),
        granted: vec![Some(granted); READS],
    }
}

fn completes_exactly(observed: &Observed) {
    assert_eq!(
        observed.first_commands, READS,
        "each read's first command was outstanding at its grant"
    );
    assert_eq!(observed.statuses, vec![Some(ReadStatus::Complete); READS]);
    assert_eq!(observed.exact, vec![true; READS]);
    assert_eq!(
        observed.accepted,
        2 * READS,
        "each read took its two commands, each accepted once"
    );
}

/// The tick that meets the first refusal reports zero submitted commands and the
/// device records exactly one refused submit in that call, though the burst and the other kept grants
/// allow more; the same call delivers the arrived chunks; the reads wait with their grants, and the next
/// tick submits every kept command.
#[test]
fn one_queue_full_refusal_ends_the_ticks_submit_attempts_and_keeps_every_grant_waiting() {
    let observed = observe(1);
    assert_eq!(
        observed.serving,
        Poll {
            submitted: 0,
            refused: 1,
            chunks: vec![0, 1, 2],
            sets: (0, READS as u32),
            granted: vec![Some(true); READS],
        }
    );
    assert_eq!(
        observed.later,
        [
            Poll {
                submitted: READS as u32,
                ..idle(0, false)
            },
            idle(0, false),
            idle(0, false),
        ]
    );
    assert_eq!(observed.reads_refused, 1);
    completes_exactly(&observed);
}

/// With a refusal armed for every read, each tick stops at its first refused submit: one refusal and no
/// submit per call until the refusals are spent, then one call submits all three kept commands.
#[test]
fn each_tick_stops_at_its_first_refused_submit_until_the_device_has_room() {
    let observed = observe(READS);
    assert_eq!(
        observed.serving,
        Poll {
            submitted: 0,
            refused: 1,
            chunks: vec![0, 1, 2],
            sets: (0, READS as u32),
            granted: vec![Some(true); READS],
        }
    );
    let refused_once = Poll {
        refused: 1,
        ..idle(READS as u32, true)
    };
    assert_eq!(
        observed.later,
        [
            refused_once.clone(),
            refused_once,
            Poll {
                submitted: READS as u32,
                ..idle(0, false)
            },
        ]
    );
    assert_eq!(observed.reads_refused, READS as u64);
    completes_exactly(&observed);
}

/// The sibling without the fault: the call that verifies the first commands submits every kept command
/// itself, and no read waits.
#[test]
fn without_a_refusal_the_same_tick_submits_every_kept_command() {
    let observed = observe(0);
    assert_eq!(
        observed.serving,
        Poll {
            submitted: READS as u32,
            refused: 0,
            chunks: vec![0, 1, 2],
            sets: (0, 0),
            granted: vec![Some(false); READS],
        }
    );
    assert_eq!(
        observed.later,
        [idle(0, false), idle(0, false), idle(0, false)]
    );
    assert_eq!(observed.reads_refused, 0);
    completes_exactly(&observed);
}
