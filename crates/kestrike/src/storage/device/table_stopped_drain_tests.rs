//! Only a delivered terminal spends output room in the stopped drain, so with the same `room > 0` spare slots
//! on every call, `M` outstanding records drain in `ceil(M / room)` calls. The drain cursor only advances, so
//! the whole stopped drain makes one forward pass over the records.
//!
//! Every case runs a command table of eight slots over the simulated disk. It fills every slot with a read,
//! has the device complete the reads of the slots the case empties and polls their terminals out, cancels the
//! reads the case detaches, and has the driver prove its stop (`QuiesceMode::Reset`). It then drains the table
//! with the same spare room in every call, the first call a `quiesce` and the later ones `quiesce` or `poll`
//! as the case says, until the table's report counts no outstanding command.
//!
//! The expected values come from the case, never from the table: the outstanding slots are the eight less the
//! emptied ones, a call delivers the next `room` of them in slot order, so the calls are the chunks of that
//! list and their number is `ceil(M / room)`; an attached read ends `Quiesced` with the buffer it was
//! submitted with, a cancelled one ends `Abandoned` with no status; a `quiesce` answers `Delivering` with what
//! is left or `Quiesced(DeviceStopped)` at the end, and a `poll` reports the terminals it delivered with a stale
//! count of zero: a stopped table delivers from its own records alone. Calls after the drain deliver nothing.
//!
//! - The first test has empty slots ahead of outstanding commands: at the table's start, between commands, and
//!   both, with room 1, 2 and 3.
//! - The second test runs the same steps on tables with no empty slot ahead of an outstanding command (a full
//!   table, and one whose only empty slots follow the last command) and with room for every command at once.
//!   There no empty slot stands where a call's room could be charged for it.
//!
//! Each run reads what it saw into plain values, ends its table through the proven stop, releases its arena
//! and only then lets a test assert, so a failed check ends in the test's own result line.

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::sim::{Mode, QuiesceMode, SCRIPT, SimConfig, StatusForm, sim};
use super::table::slot_of;
use super::{
    BufferArena, BufferConfig, CommandTable, DeviceRange, Operation, PollReport, PoolKind,
    PoolSpec, QuiesceProgress, Quiesced, Terminal,
};

/// Bytes of one read and of each buffer of the two data pools.
const LEN: u32 = 16384;

/// Slots of the table under test; every case fills them all.
const DEPTH: u16 = 8;

/// Drain calls a run makes at most. A drain that charges room for empty slots still ends within `DEPTH`
/// calls, so a run that reaches this limit is reported, not looped on.
const CALL_LIMIT: usize = 2 * DEPTH as usize;

const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: DEPTH as u32,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 4,
        buffer_len: LEN,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 4096,
    },
];

/// The steps of one case.
#[derive(Debug, Clone, Copy)]
struct Case {
    name: &'static str,
    /// Slots whose reads the device completes, and a poll delivers, before the stop.
    emptied: &'static [u16],
    /// Slots whose reads are cancelled before the stop.
    cancelled: &'static [u16],
    /// The spare output room of every drain call.
    room: usize,
    /// Whether every second drain call is a `poll`; otherwise every call is a `quiesce`.
    polls: bool,
}

impl Case {
    /// The slots that hold a command at the stop, in slot order.
    fn outstanding(&self) -> Vec<u16> {
        (0..DEPTH)
            .filter(|slot| !self.emptied.contains(slot))
            .collect()
    }

    /// Whether drain call `index` is a `poll`. The first call is the `quiesce` that proves the stop.
    fn is_poll(&self, index: usize) -> bool {
        self.polls && index % 2 == 1
    }
}

/// How a drained command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ending {
    /// The terminal of an attached command, and whether it returns the buffer the read was submitted with.
    Quiesced { op: Operation, own_buffer: bool },
    /// The terminal of a cancelled command, and whether it carries no device status.
    Abandoned { op: Operation, no_status: bool },
    /// Any other terminal, printed.
    Other(String),
}

/// What one drain call answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Quiesce(QuiesceProgress),
    /// What a `poll` reported: the terminals it delivered and the stale completions it counted.
    Poll(PollReport),
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// The table's pending and abandoned counts once the driver was told to prove a stop, before any drain
    /// call.
    at_stop: (u32, u32),
    /// The slot and ending of each terminal, in delivery order, for each drain call in turn.
    calls: Vec<Vec<(u16, Ending)>>,
    /// Each drain call's answer.
    answers: Vec<Answer>,
    /// Whether the table's report counted no outstanding command within `CALL_LIMIT` calls.
    drained: bool,
    /// After the drain: what one more `poll` reported, the terminals that poll and one more `quiesce` left in
    /// the output, and that quiesce's answer.
    after: Option<(PollReport, usize, QuiesceProgress)>,
    /// Whether the arena released after the table was dropped.
    released: bool,
}

/// Runs `case` and returns what it saw. An `Err` names a premise that did not form; the table and the arena
/// end the same way on every path.
fn run(case: Case) -> Result<Seen, String> {
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &POOLS,
    }
    .validate()
    .unwrap();
    let arena = BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap();
    let (disk, control) = sim(SimConfig {
        seed: 0x0500,
        capacity: 64 * u64::from(LEN),
        queue_depth: 20,
        max_transfer: LEN,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    });
    let mut table = CommandTable::new(disk, &arena, DEPTH, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();

    let mut script = || -> Result<Seen, String> {
        // One read per slot: the slot its token names, the token, and its buffer's place in the arena.
        let mut reads = Vec::new();
        for index in 0..u64::from(DEPTH) {
            let buffer = arena
                .acquire(PoolKind::ReadResponse)
                .map_err(|error| format!("premise: a read buffer is free: {error:?}"))?;
            let offset = buffer.offset();
            let range = DeviceRange::new(index * u64::from(LEN), LEN).unwrap();
            let token = table.submit_read(buffer, range).map_err(|rejected| {
                format!(
                    "premise: the open table accepts read {index}: {:?}",
                    rejected.refusal
                )
            })?;
            reads.push((slot_of(token), token, offset));
        }
        let mut slots: Vec<u16> = reads.iter().map(|read| read.0).collect();
        slots.sort_unstable();
        if slots != (0..DEPTH).collect::<Vec<_>>() {
            return Err(format!(
                "premise: the reads hold every slot once: {slots:?}"
            ));
        }
        let token_of = |slot: u16| reads.iter().find(|read| read.0 == slot).map(|read| read.1);

        for &slot in case.emptied {
            let token = token_of(slot).ok_or("premise: an emptied slot is a slot of the table")?;
            control.post(token);
            let mut out = Vec::with_capacity(1);
            table.poll(&mut out);
            let own =
                matches!(out.as_slice(), [Terminal::Read { token: named, .. }] if *named == token);
            if !own {
                return Err(format!(
                    "premise: the poll delivers slot {slot}'s completed read: {out:?}"
                ));
            }
        }
        for &slot in case.cancelled {
            let token = token_of(slot).ok_or("premise: a cancelled slot is a slot of the table")?;
            table.cancel(token).map_err(|stale| {
                format!("premise: the open table cancels slot {slot}'s read: {stale:?}")
            })?;
        }

        control.set_quiesce(QuiesceMode::Reset);
        let report = table.report();
        let at_stop = (report.pending, report.abandoned);

        let (mut calls, mut answers, mut drained) = (Vec::new(), Vec::new(), false);
        for index in 0..CALL_LIMIT {
            let mut out = Vec::with_capacity(case.room);
            if out.capacity() != case.room {
                return Err(format!("premise: the output's spare room is {}", case.room));
            }
            answers.push(if case.is_poll(index) {
                Answer::Poll(table.poll(&mut out))
            } else {
                Answer::Quiesce(table.quiesce(&mut out))
            });
            let delivered = out
                .drain(..)
                .map(|terminal| {
                    let slot = slot_of(terminal.token());
                    let ending = match terminal {
                        Terminal::Quiesced { token, op, buffer } => Ending::Quiesced {
                            op,
                            own_buffer: reads
                                .iter()
                                .any(|read| read.1 == token && read.2 == buffer.offset()),
                        },
                        Terminal::Abandoned { op, status, .. } => Ending::Abandoned {
                            op,
                            no_status: status.is_none(),
                        },
                        other => Ending::Other(format!("{other:?}")),
                    };
                    (slot, ending)
                })
                .collect();
            calls.push(delivered);
            let report = table.report();
            if report.pending + report.abandoned == 0 {
                drained = true;
                break;
            }
        }

        let after = drained.then(|| {
            let mut out = Vec::with_capacity(case.room);
            let polled = table.poll(&mut out);
            let answer = table.quiesce(&mut out);
            (polled, out.len(), answer)
        });
        Ok(Seen {
            at_stop,
            calls,
            answers,
            drained,
            after,
            released: false,
        })
    };
    let seen = script();

    // The proven stop ends whatever a run left outstanding, so the table and the arena end the same way
    // whether the script ended early or not.
    control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(usize::from(DEPTH));
    for _ in 0..3 {
        if let QuiesceProgress::Quiesced(_) = table.quiesce(&mut out) {
            break;
        }
        out.clear();
    }
    drop(out);
    drop(table);
    let released = arena.release().is_ok();
    seen.map(|seen| Seen { released, ..seen })
}

/// What `case`'s drain calls must deliver and answer, from the case alone.
fn expected(case: Case) -> (Vec<Vec<(u16, Ending)>>, Vec<Answer>) {
    let outstanding = case.outstanding();
    let calls: Vec<Vec<(u16, Ending)>> = outstanding
        .chunks(case.room)
        .map(|chunk| {
            chunk
                .iter()
                .map(|&slot| {
                    let ending = if case.cancelled.contains(&slot) {
                        Ending::Abandoned {
                            op: Operation::Read,
                            no_status: true,
                        }
                    } else {
                        Ending::Quiesced {
                            op: Operation::Read,
                            own_buffer: true,
                        }
                    };
                    (slot, ending)
                })
                .collect()
        })
        .collect();
    let mut remaining = outstanding.len();
    let answers = calls
        .iter()
        .enumerate()
        .map(|(index, call)| {
            remaining -= call.len();
            if case.is_poll(index) {
                Answer::Poll(PollReport {
                    delivered: call.len(),
                    stale: 0,
                })
            } else if remaining == 0 {
                Answer::Quiesce(QuiesceProgress::Quiesced(Quiesced::DeviceStopped))
            } else {
                Answer::Quiesce(QuiesceProgress::Delivering {
                    remaining: remaining as u32,
                })
            }
        })
        .collect();
    (calls, answers)
}

/// Runs each case and, with every fixture gone, asserts that its drain took `ceil(M / room)` calls, each
/// delivering the next `room` outstanding commands in slot order with one terminal each, and that nothing
/// was delivered after the drain.
fn check(cases: &[Case]) {
    let runs: Vec<(Case, Result<Seen, String>)> =
        cases.iter().map(|&case| (case, run(case))).collect();
    for (case, seen) in runs {
        let name = case.name;
        let seen = seen.unwrap_or_else(|premise| panic!("{name}: {premise}"));
        let outstanding = case.outstanding().len();
        let cancelled = case.cancelled.len();
        assert_eq!(
            seen.at_stop,
            ((outstanding - cancelled) as u32, cancelled as u32),
            "{name}: premise: the commands attached and detached at the stop: {seen:?}"
        );
        let (calls, answers) = expected(case);
        assert!(
            seen.drained,
            "{name}: the drain ends within {CALL_LIMIT} calls: {seen:?}"
        );
        assert_eq!(
            seen.calls.len(),
            outstanding.div_ceil(case.room),
            "{name}: {outstanding} outstanding commands drain in ceil({outstanding} / {}) calls: {seen:?}",
            case.room
        );
        assert_eq!(
            seen.calls, calls,
            "{name}: each call delivers the next {} outstanding commands in slot order, one terminal each: {seen:?}",
            case.room
        );
        assert_eq!(
            seen.answers, answers,
            "{name}: each call's answer counts what it delivered and what is left, and a poll's stale count is zero: {seen:?}"
        );
        assert_eq!(
            seen.after,
            Some((
                PollReport {
                    delivered: 0,
                    stale: 0,
                },
                0,
                QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
            )),
            "{name}: a poll and a quiesce after the drain deliver nothing, and the poll's stale count is zero: {seen:?}"
        );
        assert!(
            seen.released,
            "{name}: the arena releases once the table is gone: {seen:?}"
        );
    }
}

/// Empty slots ahead of outstanding commands spend no room: each call still delivers `room` terminals, or
/// what is left, and the drain takes `ceil(M / room)` calls.
#[test]
fn a_stopped_drain_past_empty_slots_delivers_room_terminals_in_every_call() {
    check(&[
        Case {
            name: "commands in slots 2 to 5, room 2",
            emptied: &[0, 1, 6, 7],
            cancelled: &[],
            room: 2,
            polls: false,
        },
        Case {
            name: "empty slots 0, 1 and 4, slot 5 cancelled, room 2, polls",
            emptied: &[0, 1, 4],
            cancelled: &[5],
            room: 2,
            polls: true,
        },
        Case {
            name: "every even slot empty, room 1, polls",
            emptied: &[0, 2, 4, 6],
            cancelled: &[],
            room: 1,
            polls: true,
        },
        Case {
            name: "empty slots 0, 1, 2 and 5, slots 3 and 7 cancelled, room 3",
            emptied: &[0, 1, 2, 5],
            cancelled: &[3, 7],
            room: 3,
            polls: false,
        },
    ]);
}

/// The same steps where no empty slot stands ahead of an outstanding command, or where one call has room
/// for every command: the drain takes `ceil(M / room)` calls there too.
#[test]
fn a_stopped_drain_with_no_empty_slot_ahead_of_a_command_takes_the_same_calls() {
    check(&[
        Case {
            name: "a full table, slot 1 cancelled, room 2",
            emptied: &[],
            cancelled: &[1],
            room: 2,
            polls: true,
        },
        Case {
            name: "a full table, room 3",
            emptied: &[],
            cancelled: &[],
            room: 3,
            polls: false,
        },
        Case {
            name: "empty slots 6 and 7 after the last command, room 2",
            emptied: &[6, 7],
            cancelled: &[],
            room: 2,
            polls: false,
        },
        Case {
            name: "empty slots 0 and 3, room for all eight slots",
            emptied: &[0, 3],
            cancelled: &[4],
            room: 8,
            polls: false,
        },
    ]);
}
