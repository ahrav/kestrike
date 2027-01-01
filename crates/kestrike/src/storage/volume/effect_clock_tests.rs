//! FRESH-AT-EFFECT: the owner takes a fresh serving-clock reading for each device command and each reply.
//! The owner uses its latest deadline sample for GET admission, a raw read's request, the gate of a read's verifying step, fill progress, and the receive that stages bytes.
//!
//! No test here publishes a fill. A publication's own reading is the subject of
//! `authority_tests::publication_rechecks_the_window_inside_the_visibility_bracket`, which moves
//! the clock inside `publish` and requires the publication's refusal.
//!
//! A fixture volume has a serving machine whose window covers the readings 0 to 99 and a
//! scripted serving clock that counts its readings. One deadline sample is taken at 10 with
//! `Volume::authority_deadlines` and no tick runs afterwards, so that sample stays the owner's
//! latest. The clock then moves past the window's end (100), fails (`None`), or steps below the
//! sample (9).
//!
//! Every expected value is the test's own: the window's end is the bound the machine is built
//! with, the sample is the reading the test scripts, and the refusals are the ones
//! `ServingAuthority::admit`, `ReceiveError` and `ReadRefusal` document for an authority
//! refusal.
//!
//! Each run returns what it observed after its fixtures closed, and the tests assert on that
//! record.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::Refusal;
use super::super::volume_fixture::{Device, TestVolume, ample_io, arena_with};
use super::authority::{AuthorityRefusal, ServingClock};
use super::journal_tests::{poll, storage_with};
use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
use super::{ReadEvent, ReadRefusal, ReadStatus};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::serving::{Cause, Denial, Event, Machine, Operation, Readiness, Token};
use crate::storage::ReceiveError;

/// The machine's window bound: readings below it are inside the window anchored at zero.
const WINDOW: u64 = 100;
/// The reading of the one deadline sample each run takes.
const SAMPLE: u64 = 10;

/// What the serving clock answers next, and how many readings it has given.
struct Script {
    reading: Cell<Option<u64>>,
    /// With `(count, answer)`, `now_us` returns `reading` for `max(count, 1)` calls, then returns `answer`.
    then: Cell<Option<(u32, Option<u64>)>>,
    readings: Cell<u32>,
}

struct Scripted(Rc<Script>);

impl ServingClock for Scripted {
    fn now_us(&self) -> Option<u64> {
        self.0.readings.set(self.0.readings.get() + 1);
        let now = self.0.reading.get();
        match self.0.then.take() {
            Some((count, next)) if count <= 1 => self.0.reading.set(next),
            Some((count, next)) => self.0.then.set(Some((count - 1, next))),
            None => {}
        }
        now
    }
}

/// Replaces the fixture's unbounded window with a serving machine for the volume's own session and pair whose
/// window ends at `WINDOW`, installs the scripted clock at `SAMPLE` and takes the one deadline sample.
fn serve_window(volume: &mut TestVolume<'_, '_>) -> (Rc<Script>, Token) {
    let own = volume
        .serving_token()
        .expect("premise: the fixture volume holds a serving token");
    let bounds = Bounds::new(8, 1, WINDOW, 10, 10, 0).expect("premise: the bounds are valid");
    let mut machine = Machine::issued(
        bounds,
        &volume.authority.session,
        Pair {
            key: own.key,
            exhid: own.exhid,
        },
    );
    machine.cross_boundary(&crate::storage::Fenced::assumed());
    let token = machine
        .token()
        .expect("premise: the machine issued its token");
    machine.step(Event::Readiness(Readiness::ReadReady { token }));
    machine.step(Event::Readiness(Readiness::AllocationReady { token }));
    let script = Rc::new(Script {
        reading: Cell::new(Some(SAMPLE)),
        then: Cell::new(None),
        readings: Cell::new(0),
    });
    volume.authority.bounds = bounds;
    volume.authority.machine = machine;
    volume.authority.clock = Box::new(Scripted(Rc::clone(&script)));
    volume.authority_deadlines();
    (script, token)
}

/// What a fill, a GET admission and a reply admission saw after the clock moved to `after_sample`.
#[derive(Debug, PartialEq)]
struct FillObserved {
    /// Whether the sample admitted a fill before the clock moved, and the sample itself.
    premise: (bool, u64),
    staged_first: Result<usize, ReceiveError>,
    progress_failed_at_sample: bool,
    get_at_sample: bool,
    /// `Ok(true)` means reply admission returned the run's token.
    reply: Result<bool, Denial>,
    staged_second: Result<usize, ReceiveError>,
    write: Result<usize, ReceiveError>,
    writes_submitted: u64,
    pending: u32,
}

/// Runs the fill and the two admissions with the clock at `after_sample` once the sample is taken, and
/// returns what they saw with the number of clock readings the two receives after the move took.
fn fill_after(after_sample: Option<u64>) -> (FillObserved, u32) {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let (script, token) = serve_window(&mut dev.volume);
    let premise = (
        dev.volume
            .admit_authority_at_sample(Operation::Fill, Some(token))
            == Ok(token),
        dev.volume.authority.now,
    );
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20)
        .expect("premise: the fill reserves");
    let mut io = ample_io();
    let staged_first = fill.receive(&mut dev.volume, &[3; 10], &mut io);
    let writes_before = dev.volume.report().writes_submitted;

    script.reading.set(after_sample);
    let progress_failed_at_sample = fill.progress(&dev.volume).failed;
    let get_at_sample = dev
        .volume
        .admit_authority_at_sample(Operation::Get, Some(token))
        == Ok(token);
    let reply = dev
        .volume
        .admit_authority(
            Operation::Reply {
                lineage: token.lineage,
            },
            Some(token),
        )
        .map(|admitted| admitted == token);
    let readings_before = script.readings.get();
    let staged_second = fill.receive(&mut dev.volume, &[3; 10], &mut io);
    let write = fill.receive(&mut dev.volume, &[], &mut io);
    let readings = script.readings.get() - readings_before;
    let writes_submitted = dev.volume.report().writes_submitted - writes_before;
    let pending = dev.volume.table_report().pending;

    // The closing poll needs a clock reading at or above `SAMPLE` and every accepted reading.
    let closing = after_sample.map_or(SAMPLE, |at| at.max(SAMPLE));
    script.reading.set(Some(closing));
    dev.control.tick(64);
    poll(&mut dev);
    assert_eq!(
        dev.volume.authority.faulted_at, None,
        "premise: the closing poll records no clock fault"
    );
    drop(fill);
    dev.volume.close();
    let observed = FillObserved {
        premise,
        staged_first,
        progress_failed_at_sample,
        get_at_sample,
        reply,
        staged_second,
        write,
        writes_submitted,
        pending,
    };
    (observed, readings)
}

/// What a raw read saw after the clock moved to `after_sample`.
#[derive(Debug, PartialEq)]
struct ReadObserved {
    read_at_sample: bool,
    read: Result<(), ReadRefusal>,
    /// The serving-clock readings the read took.
    readings: u32,
    reads_submitted: u64,
    live: u32,
    pending: u32,
}

fn read_after(after_sample: Option<u64>) -> ReadObserved {
    read_scripted(after_sample, after_sample, false)
}

/// The clock answers `first` to the next reading and `then` to every later reading. With `withdrawn`, the machine withdraws after the sample.
fn read_scripted(first: Option<u64>, then: Option<u64>, withdrawn: bool) -> ReadObserved {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (script, token) = serve_window(&mut volume);
    let record = record(0, 0, CHUNK, SESSION, 35);
    place(&storage, &control, &record);
    let reads_before = volume.report().reads_submitted;

    script.reading.set(first);
    script.then.set(Some((1, then)));
    if withdrawn {
        let _ = (volume.authority.machine).step(Event::Withdraw(Cause::Planned));
    }
    let read_at_sample =
        volume.admit_authority_at_sample(Operation::Read, Some(token)) == Ok(token);
    let readings_before = script.readings.get();
    let read = volume.read_raw(&record.read, u64::MAX).map(|_| ());
    let readings = script.readings.get() - readings_before;
    let reads_submitted = volume.report().reads_submitted - reads_before;
    let live = volume.reads.live();
    let pending = volume.table_report().pending;

    let closing = [first, then].into_iter().flatten().fold(SAMPLE, u64::max);
    script.then.set(None);
    script.reading.set(Some(closing));
    control.tick(64);
    let mut out = Vec::with_capacity(8);
    volume.poll_storage(0, &mut out);
    assert_eq!(
        volume.authority.faulted_at, None,
        "premise: the closing poll records no clock fault"
    );
    volume.close();
    ReadObserved {
        read_at_sample,
        read,
        readings,
        reads_submitted,
        live,
        pending,
    }
}

/// The record of a fill whose effects were all refused on their own readings while the checks at the sample passed.
const FILL_REFUSED: FillObserved = FillObserved {
    premise: (true, SAMPLE),
    staged_first: Ok(10),
    progress_failed_at_sample: false,
    get_at_sample: true,
    reply: Err(Denial::WindowExpired),
    staged_second: Ok(10),
    write: Err(ReceiveError::Closed),
    writes_submitted: 0,
    pending: 0,
};

/// The sample admits the read request; the first command fails admission on its own clock reading.
const READ_REFUSED: ReadObserved = ReadObserved {
    read_at_sample: true,
    read: Err(ReadRefusal::Submit(Refusal::Closed)),
    readings: 1,
    reads_submitted: 0,
    live: 0,
    pending: 0,
};

/// With the latest deadline sample inside the window, a clock that has moved past the window's end
/// refuses the reply, the fill's write and the read, each on its own reading.
#[test]
fn an_effect_issued_after_the_clock_passed_the_window_end_is_refused_on_its_own_reading() {
    let (fill, readings) = fill_after(Some(WINDOW));
    let read = read_after(Some(WINDOW));
    assert_eq!(
        fill.writes_submitted, 0,
        "a fill's write reached the device after the clock passed the window's end"
    );
    assert_eq!(
        read.reads_submitted, 0,
        "a read's command reached the device after the clock passed the window's end"
    );
    assert!(
        readings >= 1,
        "the write was refused without a reading of its own"
    );
    assert_eq!(fill, FILL_REFUSED);
    assert_eq!(read, READ_REFUSED);
}

/// A clock that fails, or that steps below the latest deadline sample, refuses the same three
/// effects on their own readings while the checks at the sample still pass.
#[test]
fn an_effect_issued_after_the_clock_faulted_is_refused_on_its_own_reading() {
    for (fault, name) in [(None, "failed"), (Some(SAMPLE - 1), "stepped back")] {
        let (fill, readings) = fill_after(fault);
        let read = read_after(fault);
        assert_eq!(
            fill.writes_submitted, 0,
            "a fill's write reached the device after the clock {name}"
        );
        assert_eq!(
            read.reads_submitted, 0,
            "a read's command reached the device after the clock {name}"
        );
        assert!(
            readings >= 1,
            "the write was refused without a reading of its own after the clock {name}"
        );
        assert_eq!(fill, FILL_REFUSED, "the clock {name}");
        assert_eq!(read, READ_REFUSED, "the clock {name}");
    }
}

/// The same steps with the clock at the last reading inside the window: the reply, the write and the read
/// are admitted, and the clock is read once for each write command the fill submits.
#[test]
fn an_effect_issued_inside_the_window_is_admitted_and_each_write_takes_one_reading() {
    let (fill, readings) = fill_after(Some(WINDOW - 1));
    let read = read_after(Some(WINDOW - 1));
    assert_eq!(
        fill.premise,
        (true, SAMPLE),
        "premise: the deadline sample is the scripted reading and admits a fill"
    );
    assert_eq!(fill.staged_first, Ok(10));
    assert!(!fill.progress_failed_at_sample);
    assert!(fill.get_at_sample);
    assert_eq!(
        fill.reply,
        Ok(true),
        "a reply of the token's lineage is admitted"
    );
    assert_eq!(fill.staged_second, Ok(10));
    assert!(
        fill.write.is_ok(),
        "the write inside the window is submitted: {:?}",
        fill.write
    );
    assert!(
        fill.writes_submitted > 0,
        "the fill submitted its record's write"
    );
    assert_eq!(
        u64::from(readings),
        fill.writes_submitted,
        "each write command a fill submits takes one reading of the serving clock"
    );
    assert_eq!(
        read,
        ReadObserved {
            read_at_sample: true,
            read: Ok(()),
            readings: 1,
            reads_submitted: 1,
            live: 1,
            pending: 1,
        },
        "the read inside the window submits its first command on the one reading it takes"
    );
}

/// GET admission uses the deadline sample. Each reply takes a fresh clock reading: `WINDOW - 1` admits the reply; `WINDOW` yields `Denial::WindowExpired`.
#[test]
fn a_reply_is_refused_on_its_own_reading_after_its_request_was_admitted_inside_the_window() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let (script, token) = serve_window(&mut dev.volume);
    let reply = Operation::Reply {
        lineage: token.lineage,
    };

    script.reading.set(Some(WINDOW - 1));
    let before = script.readings.get();
    let get = (dev.volume).admit_authority_at_sample(Operation::Get, Some(token));
    let after_get = script.readings.get();
    let inside = dev.volume.admit_authority(reply, Some(token));
    let after_inside = script.readings.get();
    script.reading.set(Some(WINDOW));
    let late = dev.volume.admit_authority(reply, Some(token));
    let after_late = script.readings.get();
    dev.volume.close();

    assert_eq!(
        get,
        Ok(token),
        "premise: the GET is admitted at the sample inside the window"
    );
    assert_eq!(
        inside,
        Ok(token),
        "premise: the reply is admitted while the clock reads inside the window"
    );
    assert_eq!(
        late,
        Err(Denial::WindowExpired),
        "a reply was admitted on the sample of its GET's admission after the clock passed the window's end"
    );
    assert_eq!(
        (
            after_get - before,
            after_inside - after_get,
            after_late - after_inside
        ),
        (0, 1, 1),
        "the GET's admission takes no reading of the serving clock and each reply's takes one"
    );
}

const JOIN: u32 = 16_384;

#[derive(Debug, PartialEq)]
struct Joined {
    write: Result<usize, ReceiveError>,
    /// The tuple counts serving-clock reads during the join and flush, respectively.
    readings: (u32, u32),
    writes_submitted: u64,
    pending: u32,
    flush_refusal: Option<ReceiveError>,
}

fn joined_after(at_join: Option<u64>, at_flush: Option<u64>) -> Joined {
    let storage = storage_with(|volume| volume.write_join = JOIN);
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let (script, _) = serve_window(&mut dev.volume);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20)
        .expect("premise: the fill reserves");
    let mut io = ample_io();
    let writes_before = dev.volume.report().writes_submitted;

    script.reading.set(at_join);
    let before = script.readings.get();
    assert_eq!(fill.receive(&mut dev.volume, &[3; 20], &mut io), Ok(20));
    let write = fill.receive(&mut dev.volume, &[], &mut io);
    let joined = script.readings.get() - before;
    script.reading.set(at_flush);
    dev.volume.flush_writes();
    let flushed = script.readings.get() - before - joined;
    let writes_submitted = dev.volume.report().writes_submitted - writes_before;
    let pending = dev.volume.table_report().pending;
    let flush_refusal = fill.flush_refusal(&dev.volume);

    let closing = [at_join, at_flush]
        .into_iter()
        .flatten()
        .fold(SAMPLE, u64::max);
    script.reading.set(Some(closing));
    dev.control.tick(64);
    poll(&mut dev);
    assert_eq!(
        dev.volume.authority.faulted_at, None,
        "premise: the closing poll records no clock fault"
    );
    drop(fill);
    dev.volume.close();
    Joined {
        write,
        readings: (joined, flushed),
        writes_submitted,
        pending,
        flush_refusal,
    }
}

/// On a joining volume a segment joins its run at the deadline sample, and the run's command takes the one
/// reading of its flush.
#[test]
fn on_a_joining_volume_a_segment_joins_at_the_sample_and_its_command_takes_one_reading() {
    assert_eq!(
        joined_after(Some(WINDOW - 1), Some(WINDOW - 1)),
        Joined {
            write: Ok(0),
            readings: (0, 1),
            writes_submitted: 1,
            pending: 1,
            flush_refusal: None,
        }
    );
}

#[test]
fn on_a_joining_volume_a_segment_joined_behind_the_window_s_end_sends_no_command() {
    let inside = Some(WINDOW - 1);
    let ends = [
        (Some(WINDOW), Some(WINDOW)),
        (inside, Some(WINDOW)),
        (None, None),
        (inside, None),
        (inside, Some(SAMPLE - 1)),
    ];
    for (at_join, at_flush) in ends {
        let joined = joined_after(at_join, at_flush);
        assert_eq!(
            (joined.writes_submitted, joined.pending),
            (0, 0),
            "a joined segment's command reached the device: join at {at_join:?}, flush at {at_flush:?}"
        );
        assert_eq!(
            joined,
            Joined {
                write: Ok(0),
                readings: (0, 1),
                writes_submitted: 0,
                pending: 0,
                flush_refusal: Some(ReceiveError::Closed),
            },
            "join at {at_join:?}, flush at {at_flush:?}"
        );
    }
}

/// A raw read takes one clock reading, for its first command. The clock answers `WINDOW` to that reading, so the device receives no command.
#[test]
fn a_raw_read_admitted_inside_the_window_submits_no_command_once_the_clock_passed_the_window_end() {
    let read = read_scripted(Some(WINDOW), Some(WINDOW - 1), false);
    assert_eq!(
        read.reads_submitted, 0,
        "a read's first command reached the device on its request's sample after the clock passed the window's end"
    );
    assert_eq!(
        read, READ_REFUSED,
        "the read whose request was admitted is refused at its first command and leaves nothing behind"
    );
}

/// The first command uses the read's sole clock reading, `WINDOW - 1`, and reaches the device.
#[test]
fn a_raw_read_takes_one_reading_for_its_first_command() {
    assert_eq!(
        read_scripted(Some(WINDOW - 1), Some(WINDOW), false),
        ReadObserved {
            read_at_sample: true,
            read: Ok(()),
            readings: 1,
            reads_submitted: 1,
            live: 1,
            pending: 1,
        },
        "the request took a reading ahead of the command's"
    );
}

#[test]
fn a_withdrawal_behind_the_sample_refuses_a_raw_read_s_request_with_no_reading() {
    assert_eq!(
        read_scripted(Some(WINDOW - 1), Some(WINDOW - 1), true),
        ReadObserved {
            read_at_sample: false,
            read: Err(ReadRefusal::Closed),
            readings: 0,
            reads_submitted: 0,
            live: 0,
            pending: 0,
        }
    );
}

#[test]
fn a_turn_that_outlasts_the_window_refuses_a_raw_read_s_command_and_the_next_sample_its_request() {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (script, _) = serve_window(&mut volume);
    let record = record(0, 0, CHUNK, SESSION, 35);
    place(&storage, &control, &record);
    let reads_before = volume.report().reads_submitted;

    script.reading.set(Some(SAMPLE + WINDOW + 1));
    let mut seen = Vec::new();
    for _ in 0..2 {
        let before = script.readings.get();
        let read = volume.read_raw(&record.read, u64::MAX).map(|_| ());
        seen.push((read, script.readings.get() - before));
        assert!(
            !volume.authority_deadlines(),
            "premise: the deadline pass reads a clock that moved forward"
        );
    }
    let left = (
        volume.report().reads_submitted - reads_before,
        volume.reads.live(),
        volume.table_report().pending,
    );
    volume.close();

    assert_eq!(
        seen,
        [
            (Err(ReadRefusal::Submit(Refusal::Closed)), 1),
            (Err(ReadRefusal::Closed), 0)
        ],
        "the sample admits the first read's request and its command's reading refuses it; the next sample refuses the second read's request"
    );
    assert_eq!(
        left,
        (0, 0, 0),
        "commands submitted, live reads and pending commands"
    );
}

#[test]
fn an_effect_on_a_reading_below_the_window_end_that_an_earlier_effect_read_is_refused() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let (script, token) = serve_window(&mut dev.volume);
    let reply = Operation::Reply {
        lineage: token.lineage,
    };
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20)
        .expect("premise: the fill reserves");
    let mut io = ample_io();
    let staged = fill.receive(&mut dev.volume, &[3; 10], &mut io);
    let writes_before = dev.volume.report().writes_submitted;

    script.reading.set(Some(WINDOW));
    let at_the_end = dev.volume.admit_authority(Operation::Get, Some(token));
    script.reading.set(Some(WINDOW - 1));
    let get = dev.volume.admit_authority(Operation::Get, Some(token));
    let late = dev.volume.admit_authority(reply, Some(token));
    let rest = fill.receive(&mut dev.volume, &[3; 10], &mut io);
    let write = fill.receive(&mut dev.volume, &[], &mut io);
    let writes = dev.volume.report().writes_submitted - writes_before;
    let at_sample = dev
        .volume
        .admit_authority_at_sample(Operation::Get, Some(token));
    let faulted = dev.volume.authority_deadlines();
    let standing = (
        dev.volume.authority_refusal(),
        dev.volume.serving_window(),
        dev.volume.authority.faulted_at,
        dev.volume.authority.now,
    );
    let behind = dev
        .volume
        .admit_authority_at_sample(Operation::Get, Some(token));
    drop(fill);
    dev.volume.close();

    assert_eq!(
        (staged, rest),
        (Ok(10), Ok(10)),
        "premise: the fill stages its bytes"
    );
    assert_eq!(
        at_the_end,
        Err(Denial::WindowExpired),
        "premise: a GET reads the window's end"
    );
    assert_eq!(
        (get, late, write, writes),
        (
            Err(Denial::WindowExpired),
            Err(Denial::WindowExpired),
            Err(ReceiveError::Closed),
            0
        ),
        "a GET, a reply and a fill's write on the reading {} behind one of {WINDOW}",
        WINDOW - 1
    );
    assert_eq!(
        at_sample,
        Ok(token),
        "premise: the latest deadline sample {SAMPLE} stands inside the window"
    );
    assert!(faulted, "the deadline pass on that reading faults");
    assert_eq!(
        standing,
        (
            Some(AuthorityRefusal::Clock),
            (Some(0), Some(WINDOW), Some(WINDOW)),
            Some(SAMPLE),
            WINDOW
        ),
        "the fault closes the window at the reading the first GET took"
    );
    assert_eq!(behind, Err(Denial::WindowExpired));
}

#[derive(Debug, PartialEq)]
struct GateObserved {
    /// Each event of the tick: `None` for a verified chunk, `Some` for the read's end.
    events: Vec<Option<ReadStatus>>,
    tick_readings: u32,
    grant_readings: u32,
    /// The read commands submitted after the first.
    later_commands: u64,
    /// Each event of the next tick.
    ended: Vec<Option<ReadStatus>>,
}

fn kinds(out: &[ReadEvent<'_>]) -> Vec<Option<ReadStatus>> {
    out.iter()
        .map(|event| match event {
            ReadEvent::Chunk { .. } => None,
            ReadEvent::Done { status, .. } => Some(*status),
        })
        .collect()
}

/// `arrange` runs after the device completes the first command of a three-chunk read and before the tick that verifies that command's bytes.
fn gate_run(arrange: impl FnOnce(&Script, &mut TestVolume<'_, '_>)) -> GateObserved {
    let storage = storage(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (script, _) = serve_window(&mut volume);
    let record = record(0, 0, 3 * CHUNK, SESSION, 32);
    place(&storage, &control, &record);
    script.reading.set(Some(WINDOW - 1));
    let op = volume
        .read_raw(&record.read, u64::MAX)
        .expect("premise: the read is admitted inside the window");
    let commands = volume.report().reads_submitted;
    control.tick(64);
    arrange(&script, &mut volume);

    let mut out = Vec::with_capacity(8);
    let before = script.readings.get();
    volume.poll_storage(0, &mut out);
    let tick_readings = script.readings.get() - before;
    let events = kinds(&out);
    out.clear();
    let before = script.readings.get();
    let _ = volume.grant_read(op);
    let grant_readings = script.readings.get() - before;
    let later_commands = volume.report().reads_submitted - commands;

    script.then.set(None);
    control.tick(64);
    volume.poll_storage(0, &mut out);
    let ended = kinds(&out);
    out.clear();
    assert_eq!(
        volume.authority.faulted_at, None,
        "premise: no tick records a clock fault"
    );
    volume.close();
    GateObserved {
        events,
        tick_readings,
        grant_readings,
        later_commands,
        ended,
    }
}

/// The tick takes two deadline samples at `WINDOW - 1`, and the clock then reads `after`. The verifying gate uses the sample and hands the chunk off; the next command fails admission on its own reading.
#[test]
fn a_verifying_gate_at_the_sample_hands_its_chunk_off_and_the_next_command_is_refused_on_its_own_reading()
 {
    for (after, name) in [
        (WINDOW, "the window ends behind the sample"),
        (
            2 * WINDOW,
            "the turn stands still for longer than the window",
        ),
    ] {
        assert_eq!(
            gate_run(|script, _| script.then.set(Some((2, Some(after))))),
            GateObserved {
                events: vec![None],
                tick_readings: 2,
                grant_readings: 1,
                later_commands: 0,
                ended: vec![Some(ReadStatus::Quiesced)],
            },
            "{name}"
        );
    }
}

#[test]
fn a_withdrawal_ahead_of_the_verifying_gate_ends_the_read_with_no_reading_at_the_gate() {
    assert_eq!(
        gate_run(|_, volume| {
            let _ = (volume.authority.machine).step(Event::Withdraw(Cause::Planned));
        }),
        GateObserved {
            events: vec![Some(ReadStatus::Quiesced)],
            tick_readings: 2,
            grant_readings: 0,
            later_commands: 0,
            ended: Vec::new(),
        }
    );
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Collection {
    Whole,
    Terminals,
    Prepared,
}

#[derive(Debug, PartialEq)]
struct WriteEnd {
    pass_reads: u32,
    failed: bool,
    completed_units: u32,
    outstanding_commands: u32,
}

fn write_end(collection: Collection, behind: u64) -> (WriteEnd, u32) {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let (script, _) = serve_window(&mut dev.volume);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20)
        .expect("premise: the fill reserves");
    let mut io = ample_io();
    for input in [&[3; 20][..], &[]] {
        fill.receive(&mut dev.volume, input, &mut io)
            .expect("premise: the write is submitted inside the window");
    }
    let submitted = fill.progress(&dev.volume);
    assert!(
        submitted.outstanding_commands > 0 && !submitted.failed,
        "premise: the fill's write is outstanding: {submitted:?}"
    );
    let mut out = Vec::with_capacity(8);
    script.reading.set(Some(WINDOW - 1));
    script.then.set(Some((1, Some(behind))));
    let before = script.readings.get();
    match collection {
        Collection::Whole => {
            dev.control.tick(64);
            dev.volume.poll_storage(0, &mut out);
        }
        Collection::Terminals => {
            dev.control.tick(64);
            dev.volume.poll_terminals(0, &out);
        }
        Collection::Prepared => {
            dev.volume.poll_terminals(0, &out);
            dev.control.tick(64);
            dev.volume.poll_storage_prepared(0, &mut out);
        }
    }
    let pass_reads = script.readings.get() - before;
    let progress = fill.progress(&dev.volume);
    assert_eq!(
        dev.volume.authority.faulted_at, None,
        "premise: no pass records a clock fault"
    );
    drop(fill);
    dev.volume.close();
    let end = WriteEnd {
        pass_reads,
        failed: progress.failed,
        completed_units: progress.completed_units,
        outstanding_commands: progress.outstanding_commands,
    };
    (end, submitted.len_units)
}

/// Across all three collection paths, the deadline pass after collection determines whether the write counts: `WINDOW` fails the fill with zero completed units; `WINDOW - 1` credits every unit.
#[test]
fn a_window_that_ends_between_a_turn_s_two_deadline_passes_fails_the_write_the_turn_collected() {
    for collection in [
        Collection::Whole,
        Collection::Terminals,
        Collection::Prepared,
    ] {
        let (ended, units) = write_end(collection, WINDOW);
        assert!(units > 0, "premise: the fill holds a unit");
        assert_eq!(
            ended,
            WriteEnd {
                pass_reads: 2,
                failed: true,
                completed_units: 0,
                outstanding_commands: 0,
            },
            "{collection:?}: the window ended ahead of the pass after terminal collection"
        );
        let (inside, units) = write_end(collection, WINDOW - 1);
        assert_eq!(
            inside,
            WriteEnd {
                pass_reads: 2,
                failed: false,
                completed_units: units,
                outstanding_commands: 0,
            },
            "{collection:?}: both passes read inside the window"
        );
    }
}
