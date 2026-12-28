//! A GET admission, a reply admission, the write command of a fill, and a raw read's request and
//! first command are each admitted on a serving-clock reading taken for it, not on the owner's
//! latest deadline sample.
//!
//! No test here publishes a fill. A publication's own reading is the subject of
//! `authority_tests::publication_rechecks_the_window_inside_the_visibility_bracket`, which moves
//! the clock inside `publish` and requires the publication's refusal.
//!
//! A fixture volume has a serving machine whose window covers the readings 0 to 99 and a
//! scripted serving clock that counts its readings. One deadline sample is taken at 10 with
//! `Volume::authority_deadlines` and no tick runs afterwards, so that sample stays the owner's
//! latest. The clock then moves past the window's end (100), fails (`None`), or steps below the
//! sample (9). After each of the three, a GET admission, a reply admission, the write command a
//! fill's `receive` submits and a raw read's request are each refused with nothing submitted to
//! the device, while the checks that only read state (`admit_authority_at_sample`, the fill's
//! progress, the receive that stages bytes) still pass at the sample, and the refused write has
//! read the clock. With the clock at 99, inside the window, the same effects are
//! admitted, and the clock is read once for each write command the fill submits.
//!
//! One test moves the clock between a request's admission and a reply's. A `Get` and a reply of
//! the same token are admitted with the clock at 99; the clock then reads 100 and the same reply
//! is refused, so a reply is judged on a reading of its own and not on the one its request was
//! admitted on. The clock counts one reading for each of the three admissions.
//!
//! A raw read takes two readings: its request's admission and its first command's. One run
//! scripts 99 for the first and 100 for the second: the admitted read is refused at its command
//! with nothing submitted to the device, no live read and no pending command, so the command is
//! admitted on a reading of its own and not on its request's.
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
use super::ReadRefusal;
use super::authority::{AuthorityRefusal, ServingClock};
use super::journal_tests::{poll, storage_with};
use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::serving::{Denial, Event, Machine, Operation, Readiness, Token};
use crate::storage::ReceiveError;

/// The machine's window bound: readings below it are inside the window anchored at zero.
const WINDOW: u64 = 100;
/// The reading of the one deadline sample each run takes.
const SAMPLE: u64 = 10;

/// What the serving clock answers next, and how many readings it has given.
struct Script {
    reading: Cell<Option<u64>>,
    /// When set, what the clock answers from the reading after the next one: the next reading
    /// answers `reading` and then installs this value.
    then: Cell<Option<Option<u64>>>,
    readings: Cell<u32>,
}

struct Scripted(Rc<Script>);

impl ServingClock for Scripted {
    fn now_us(&self) -> Option<u64> {
        self.0.readings.set(self.0.readings.get() + 1);
        let now = self.0.reading.get();
        if let Some(next) = self.0.then.take() {
            self.0.reading.set(next);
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
    /// Each admission's answer; `Ok(true)` is the run's own token.
    get: Result<bool, Denial>,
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
    let get = dev
        .volume
        .admit_authority(Operation::Get, Some(token))
        .map(|admitted| admitted == token);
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
        get,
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
    reads_submitted: u64,
    live: u32,
    pending: u32,
}

fn read_after(after_sample: Option<u64>) -> ReadObserved {
    read_scripted(after_sample, after_sample).0
}

/// What a raw read saw when the clock answers `request` to the next reading, which the read's
/// admission takes, and `command` to every reading after it, with the number of readings the
/// read took.
fn read_scripted(request: Option<u64>, command: Option<u64>) -> (ReadObserved, u32) {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (script, token) = serve_window(&mut volume);
    let record = record(0, 0, CHUNK, SESSION, 35);
    place(&storage, &control, &record);
    let reads_before = volume.report().reads_submitted;

    script.reading.set(request);
    script.then.set(Some(command));
    let read_at_sample =
        volume.admit_authority_at_sample(Operation::Read, Some(token)) == Ok(token);
    let readings_before = script.readings.get();
    let read = volume.read_raw(&record.read, u64::MAX).map(|_| ());
    let readings = script.readings.get() - readings_before;
    let reads_submitted = volume.report().reads_submitted - reads_before;
    let live = volume.reads.live();
    let pending = volume.table_report().pending;

    let closing = [request, command]
        .into_iter()
        .flatten()
        .fold(SAMPLE, u64::max);
    script.reading.set(Some(closing));
    control.tick(64);
    let mut out = Vec::with_capacity(8);
    volume.poll_storage(0, &mut out);
    assert_eq!(
        volume.authority.faulted_at, None,
        "premise: the closing poll records no clock fault"
    );
    volume.close();
    let observed = ReadObserved {
        read_at_sample,
        read,
        reads_submitted,
        live,
        pending,
    };
    (observed, readings)
}

/// The record of a fill whose effects were all refused on their own readings while the checks at the sample passed.
const FILL_REFUSED: FillObserved = FillObserved {
    premise: (true, SAMPLE),
    staged_first: Ok(10),
    progress_failed_at_sample: false,
    get_at_sample: true,
    get: Err(Denial::WindowExpired),
    reply: Err(Denial::WindowExpired),
    staged_second: Ok(10),
    write: Err(ReceiveError::Closed),
    writes_submitted: 0,
    pending: 0,
};

const READ_REFUSED: ReadObserved = ReadObserved {
    read_at_sample: true,
    read: Err(ReadRefusal::Closed),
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
        fill.get,
        Err(Denial::WindowExpired),
        "a GET was admitted at the latest deadline sample after the clock passed the window's end"
    );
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
            fill.get,
            Err(Denial::WindowExpired),
            "a GET was admitted at the latest deadline sample after the clock {name}"
        );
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
    assert_eq!(fill.get, Ok(true), "a GET inside the window is admitted");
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
            reads_submitted: 1,
            live: 1,
            pending: 1,
        },
        "the read inside the window submits its first command"
    );
}

/// A reply is judged on a reading taken for it and not on the reading its request was admitted on: a `Get`
/// admitted at the last reading inside the window does not carry its reply past the window's end. The same
/// reply is admitted while the clock still reads inside the window, so the refusal is the reading's, and each
/// of the three admissions reads the clock once.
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
    let get = dev.volume.admit_authority(Operation::Get, Some(token));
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
        "premise: the request is admitted at the last reading inside the window"
    );
    assert_eq!(
        inside,
        Ok(token),
        "premise: the reply is admitted while the clock reads inside the window"
    );
    assert_eq!(
        late,
        Err(Denial::WindowExpired),
        "a reply was admitted on an earlier admission's reading after the clock passed the window's end"
    );
    assert_eq!(
        (
            after_get - before,
            after_inside - after_get,
            after_late - after_inside
        ),
        (1, 1, 1),
        "each of the three admissions takes one reading of the serving clock"
    );
}

/// A raw read's first command is admitted on a reading of its own and not on the reading its request was
/// admitted on: with the request admitted at the last reading inside the window and the next reading at the
/// window's end, the read is refused at its first command with nothing submitted to the device, no live read
/// and no pending command. The read took two readings, the request's and the command's.
#[test]
fn a_raw_read_admitted_inside_the_window_submits_no_command_once_the_clock_passed_the_window_end() {
    let (read, readings) = read_scripted(Some(WINDOW - 1), Some(WINDOW));
    assert_eq!(
        read.reads_submitted, 0,
        "a read's first command reached the device on its request's reading after the clock passed the window's end"
    );
    assert_eq!(
        readings, 2,
        "the request's admission and the first command's each take one reading of the serving clock"
    );
    assert_eq!(
        read,
        ReadObserved {
            read_at_sample: true,
            read: Err(ReadRefusal::Submit(Refusal::Closed)),
            reads_submitted: 0,
            live: 0,
            pending: 0,
        },
        "the read whose request was admitted is refused at its first command and leaves nothing behind"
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
