//! `Volume::authority_deadlines` withdraws the tenure with `Cause::Suspend` when it detects a suspend in
//! `Recovering` or `Serving`.
//!
//! The production [`BootClock`] samples a scripted kernel through `BootClock::read`. The kernel holds one
//! monotonic time and one boot offset, and the engine's sample reads the same monotonic time. A suspend adds its
//! length to the boot offset. The control adds the same length to the monotonic time.
//!
//! Each run publishes one object with 60 s to live through a reserving volume at `Live`. A GET is the read
//! admission, the lookup and the read through the volume. A GET counts as served when it returns the stored
//! bytes. Two GETs run at 5 s and 10 s after the publication. After the GET at 10 s, the fixture applies the
//! selected `Passes` event. One GET then runs each second until the engine's clock reads 62 s after the
//! publication.

use std::cell::Cell;
use std::rc::Rc;

use super::{AuthorityRefusal, BootClock, ServingAuthority, ServingClock};
use crate::failover::serving::{Cause, Denial, Operation, State};
use crate::storage::MetadataOutcome;
use crate::storage::lookup::LookupError;
use crate::storage::publication_tests::{payload, reserved};
use crate::storage::publish_tests::{TRIES, budget, key};
use crate::storage::readiness::State as Ready;
use crate::storage::volume::gate_fixture::{arena, attach_reserving, ticks};
use crate::storage::volume::journal_tests::storage_with;
use crate::storage::volume_fixture::{fixture_format, read_back, receive_all, settle};

const SECOND: u64 = 1_000_000_000;
const START: u64 = 1_000 * SECOND;
const LIFE_S: u64 = 60;
const REOPEN_WAIT_TICKS: u32 = 64;
/// The fixture authority's Report period.
const REPORT_PERIOD_NS: u64 = 100_000;

struct Kernel {
    monotonic: Cell<u64>,
    boot_offset: Cell<u64>,
    fail_next_read: Cell<bool>,
}

struct Boot {
    clock: BootClock,
    kernel: Rc<Kernel>,
}

impl ServingClock for Boot {
    fn now_us(&self) -> Option<u64> {
        let kernel = &self.kernel;
        self.clock.read(|id| {
            if kernel.fail_next_read.take() {
                return None;
            }
            // Each successful kernel read advances monotonic time by 20 ns.
            kernel.monotonic.set(kernel.monotonic.get() + 20);
            Some(if id == libc::CLOCK_BOOTTIME {
                kernel.monotonic.get() + kernel.boot_offset.get()
            } else {
                kernel.monotonic.get()
            })
        })
    }

    fn clear_suspend(&mut self) {
        self.clock.clear_suspend();
    }

    fn suspended(&self) -> bool {
        self.clock.suspended()
    }
}

#[derive(Debug, Clone, Copy)]
enum Passes {
    /// The boot offset rises by this many nanoseconds.
    Suspend(u64),
    /// The boot offset rises by this many nanoseconds between two GET and reply admission pairs.
    SuspendBetweenAdmissions(u64),
    /// The monotonic time rises by this many nanoseconds.
    Counted(u64),
    FailedRead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Get {
    Served,
    Expired,
    AdmissionRefused,
    Other,
}

#[derive(Debug)]
struct Seen {
    fault: Option<AuthorityRefusal>,
    cause: Option<Cause>,
    state: State,
    /// The ticks after the `Passes` event until a GET admission passed, capped at [`REOPEN_WAIT_TICKS`].
    shut_ticks: u32,
    word: Ready,
    /// The GET and reply admission refusals: the pair before the suspend, then the pair after it.
    admissions: Option<[[Option<Denial>; 2]; 2]>,
    /// Each GET's whole seconds since the publication on the engine's clock, and its outcome.
    gets: Vec<(u64, Get)>,
}

impl Seen {
    fn after_first_two(&self) -> Vec<Get> {
        self.gets[2..].iter().map(|(_, get)| *get).collect()
    }
}

type Vol<'s, 'a> = crate::storage::volume::Volume<
    's,
    'a,
    crate::storage::test_platform::TestPlatform,
    crate::storage::volume::gate_fixture::Reserving,
>;
type Store = crate::storage::owner::Storage<crate::storage::test_platform::TestPlatform>;
type Control = crate::storage::device::sim::SimControl;

fn kernel() -> Rc<Kernel> {
    Rc::new(Kernel {
        monotonic: Cell::new(START),
        boot_offset: Cell::new(0),
        fail_next_read: Cell::new(false),
    })
}

fn boot(kernel: &Rc<Kernel>) -> Box<Boot> {
    Box::new(Boot {
        clock: BootClock::default(),
        kernel: Rc::clone(kernel),
    })
}

fn quiet(volume: &mut Vol<'_, '_>, control: &Control) {
    for _ in 0..16 {
        if volume.authority.report.is_none() {
            return;
        }
        ticks(volume, control, 1);
    }
    panic!("a Report stays in flight");
}

/// `pass` advances time only when no Report is in flight.
fn pass(volume: &mut Vol<'_, '_>, control: &Control, kernel: &Kernel, storage: &Store, ns: u64) {
    quiet(volume, control);
    kernel.monotonic.set(kernel.monotonic.get() + ns);
    storage.platform.ticks(&[Some(kernel.monotonic.get())]);
    ticks(volume, control, 4);
}

fn get<'s>(
    volume: &mut Vol<'s, '_>,
    control: &Control,
    storage: &'s Store,
    name: &crate::index::Key,
    stored: &[u8],
) -> Get {
    let token = volume.serving_token();
    if volume.admit_authority(Operation::Get, token).is_err() {
        return Get::AdmissionRefused;
    }
    let mut reader = storage.register().unwrap();
    match reader.lookup(name, TRIES, &mut budget()) {
        Ok(lease) if read_back(volume, control, &lease).bytes == stored => Get::Served,
        Ok(_) => Get::Other,
        Err(LookupError::Expired) => Get::Expired,
        Err(_) => Get::Other,
    }
}

fn run(passes: Passes) -> Seen {
    let storage = storage_with(|_| {});
    let arena = arena();
    let (mut volume, control, _registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    let kernel = kernel();
    volume.set_serving_clock(boot(&kernel));
    storage.platform.ticks(&[Some(kernel.monotonic.get())]);
    for _ in 0..64 {
        if volume.metadata_outcome() == MetadataOutcome::Unformatted {
            volume
                .format_from(fixture_format)
                .expect("fresh media formats");
        }
        if volume.metadata_outcome() == MetadataOutcome::Open {
            break;
        }
        ticks(&mut volume, &control, 1);
    }
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    assert_eq!(
        volume.begin_replay(storage.feed_contract(), 0),
        Ok(Ready::Live)
    );
    let (name, body) = (key(1), [7u8; 20]);
    let stored = payload(&name, &body);
    let mut fill = reserved(&storage, &name, &body).expect("a fill at Live");
    receive_all(&mut fill, &mut volume, &control, &stored, 4096);
    settle(&mut volume, &control);
    storage.platform.ticks(&[Some(kernel.monotonic.get())]);
    let published = kernel.monotonic.get();
    let lease = fill
        .publish(
            &mut volume,
            published + LIFE_S * SECOND,
            TRIES,
            &mut budget(),
        )
        .expect("the publication");
    drop(lease);
    let age = |kernel: &Kernel| (kernel.monotonic.get() - published) / SECOND;
    let mut gets = Vec::new();
    for _ in 0..2 {
        pass(&mut volume, &control, &kernel, &storage, 5 * SECOND);
        let read = get(&mut volume, &control, &storage, &name, &stored);
        gets.push((age(&kernel), read));
    }
    quiet(&mut volume, &control);
    let admit = |volume: &Vol<'_, '_>| {
        let token = volume.serving_token();
        let lineage = token.expect("premise: the tenure serves").lineage;
        [Operation::Get, Operation::Reply { lineage }]
            .map(|operation| volume.admit_authority(operation, token).err())
    };
    let mut admissions = None;
    match passes {
        Passes::Suspend(ns) => kernel.boot_offset.set(kernel.boot_offset.get() + ns),
        Passes::SuspendBetweenAdmissions(ns) => {
            let before = admit(&volume);
            kernel.boot_offset.set(kernel.boot_offset.get() + ns);
            admissions = Some([before, admit(&volume)]);
        }
        Passes::Counted(ns) => kernel.monotonic.set(kernel.monotonic.get() + ns),
        Passes::FailedRead => kernel.fail_next_read.set(true),
    }
    storage.platform.ticks(&[Some(kernel.monotonic.get())]);
    ticks(&mut volume, &control, 1);
    let fault = volume.authority_report().refusal;
    let cause = volume.authority_withdrawal();
    let state = volume.authority_state();
    let mut shut_ticks = 0;
    while shut_ticks < REOPEN_WAIT_TICKS
        && volume
            .admit_authority(Operation::Get, volume.serving_token())
            .is_err()
    {
        // The clock advance takes the next tick past the fixture authority's Report period.
        if volume.authority.report.is_none() {
            (kernel.monotonic).set(kernel.monotonic.get() + 2 * REPORT_PERIOD_NS);
            storage.platform.ticks(&[Some(kernel.monotonic.get())]);
        }
        ticks(&mut volume, &control, 1);
        shut_ticks += 1;
    }
    let word = volume.readiness();
    loop {
        pass(&mut volume, &control, &kernel, &storage, SECOND);
        let read = get(&mut volume, &control, &storage, &name, &stored);
        gets.push((age(&kernel), read));
        if age(&kernel) >= LIFE_S + 2 {
            break;
        }
    }
    let _ = volume.close();
    Seen {
        fault,
        cause,
        state,
        shut_ticks,
        word,
        admissions,
        gets,
    }
}

/// During an uninterrupted tenure, the engine serves GETs before the object's age reaches 60 s on its clock and
/// returns `Get::Expired` thereafter.
fn expired_at_the_deadline(gets: &[(u64, Get)]) -> Vec<(u64, Get)> {
    let outcome = |age| match age < LIFE_S {
        true => Get::Served,
        false => Get::Expired,
    };
    gets.iter().map(|&(age, _)| (age, outcome(age))).collect()
}

fn a_suspend_ends_the_tenure(suspend_ns: u64, keep_tenure: bool) {
    super::suspend_plant::KEEP_TENURE.set(keep_tenure);
    let seen = run(Passes::Suspend(suspend_ns));
    super::suspend_plant::KEEP_TENURE.set(false);
    let case = format!("a suspend of {suspend_ns} ns");
    assert_eq!(
        seen.gets[..2],
        [(5, Get::Served), (10, Get::Served)],
        "premise: {case}"
    );
    assert_eq!(seen.fault, Some(AuthorityRefusal::Clock), "premise: {case}");
    let late: Vec<u64> = (seen.gets[2..].iter())
        .filter(|(age, get)| *get == Get::Served && age * SECOND + suspend_ns >= LIFE_S * SECOND)
        .map(|(age, _)| *age)
        .collect();
    assert_eq!(
        late, [0u64; 0],
        "{case}: GETs served at or past the deadline, by their seconds on the engine's clock"
    );
    assert_eq!(
        (seen.cause, seen.state),
        (Some(Cause::Suspend), State::Withdrawn),
        "{case}"
    );
    assert_eq!(
        seen.shut_ticks, REOPEN_WAIT_TICKS,
        "{case}: a Report opened the window again"
    );
    assert_eq!(
        seen.after_first_two(),
        [Get::AdmissionRefused; 52],
        "{case}: one GET each second from 11 s to 62 s"
    );
}

#[test]
fn a_detected_suspend_withdraws_the_tenure_and_every_get_after_it_is_refused() {
    for seconds in [30, 90, 3_600] {
        a_suspend_ends_the_tenure(seconds * SECOND, false);
    }
}

#[test]
fn a_detected_suspend_of_a_quarter_second_ends_the_tenure_as_an_hour_does() {
    a_suspend_ends_the_tenure(SECOND / 4, false);
}

/// The first GET admission after the suspend detects the suspend. The reply admission and the deadline pass read the latched suspend.
#[test]
fn a_suspend_that_an_admission_reads_first_refuses_it_and_the_next_pass_withdraws_the_tenure() {
    let seen = run(Passes::SuspendBetweenAdmissions(30 * SECOND));
    assert_eq!(
        seen.gets[..2],
        [(5, Get::Served), (10, Get::Served)],
        "premise"
    );
    assert_eq!(
        seen.admissions,
        Some([[None; 2], [Some(Denial::WindowExpired); 2]]),
        "the GET and the reply, before the suspend and after it"
    );
    assert_eq!(
        (seen.fault, seen.cause, seen.state),
        (
            Some(AuthorityRefusal::Clock),
            Some(Cause::Suspend),
            State::Withdrawn
        ),
        "after one tick"
    );
    assert_eq!(
        seen.shut_ticks, REOPEN_WAIT_TICKS,
        "a Report opened the window again"
    );
    assert_eq!(seen.after_first_two(), [Get::AdmissionRefused; 52]);
}

#[test]
fn the_boot_clock_reports_a_suspend_from_the_reading_that_detects_it_until_clear_suspend() {
    let kernel = kernel();
    let mut clock = boot(&kernel);
    assert!(clock.now_us().is_some(), "premise");
    assert!(!clock.suspended(), "premise: a constant offset");
    kernel.boot_offset.set(30 * SECOND);
    assert_eq!(clock.now_us(), None, "the reading that detects the suspend");
    assert!(clock.suspended());
    assert_eq!(clock.now_us(), None, "a second reading at the same offset");
    assert!(clock.suspended(), "after the second reading");
    clock.clear_suspend();
    assert!(!clock.suspended(), "after clear_suspend");
    assert!(clock.now_us().is_some(), "a reading at the same offset");
    assert!(!clock.suspended());
}

/// A reading takes boot time alone for 50 us behind a reading of both clocks. Boot time counts a suspend, so one of 50 us or more takes the next reading out of those 50 us and that reading detects it. A shorter one is counted in the time the readings return, and the next reading of both clocks detects it.
#[test]
fn the_boot_clock_detects_a_suspend_of_50_us_at_the_next_reading_and_a_shorter_one_within_50_us() {
    const LIMIT: u64 = 50_000;
    for suspend_ns in [2_000, LIMIT / 2, LIMIT - 1_000, LIMIT, SECOND / 4] {
        let kernel = kernel();
        let clock = boot(&kernel);
        let boot_now = || kernel.monotonic.get() + kernel.boot_offset.get();
        assert!(clock.now_us().is_some(), "premise");
        let both_at = boot_now();
        assert!(clock.now_us().is_some(), "premise: a reading behind it");
        kernel.boot_offset.set(suspend_ns);
        let mut readings = Vec::new();
        while !clock.suspended() && boot_now() < both_at + 2 * LIMIT + suspend_ns {
            readings.push((boot_now() + 20, clock.now_us()));
            kernel.monotonic.set(kernel.monotonic.get() + 1_000);
        }
        assert!(
            clock.suspended(),
            "a suspend of {suspend_ns} ns stays hidden"
        );
        let (detected_at, last) = readings.pop().expect("a reading behind the suspend");
        assert_eq!(last, None, "the reading that detects it");
        assert!(
            detected_at <= both_at + LIMIT.max(suspend_ns) + 1_100,
            "a suspend of {suspend_ns} ns is detected {} ns behind the last reading of both clocks",
            detected_at - both_at
        );
        let counted = readings.iter().all(|&(at, seen)| seen == Some(at / 1_000));
        assert!(
            counted,
            "a reading ahead of it returns boot time, the suspend counted"
        );
        assert_eq!(readings.is_empty(), suspend_ns >= LIMIT, "{suspend_ns} ns");
    }
}

/// Behind a detection every reading is refused until `clear_suspend`, those inside 50 us of a reading of both clocks among them.
#[test]
fn a_detected_suspend_refuses_each_reading_of_the_next_50_us_until_clear_suspend() {
    let kernel = kernel();
    let mut clock = boot(&kernel);
    for _ in 0..2 {
        assert!(clock.now_us().is_some(), "premise");
    }
    kernel.boot_offset.set(30 * SECOND);
    let detected_at = kernel.monotonic.get();
    assert_eq!(clock.now_us(), None, "the reading that detects the suspend");
    for reading in 1..=3 {
        assert_eq!(clock.now_us(), None, "reading {reading} behind it");
    }
    let behind = kernel.monotonic.get() - detected_at;
    assert!(behind < 50_000, "premise: {behind} ns behind the detection");
    clock.clear_suspend();
    assert!(clock.now_us().is_some(), "behind clear_suspend");
}

/// Boot time below that of the last reading of both clocks takes both again.
#[test]
fn a_reading_of_boot_time_that_stepped_back_takes_both_clocks() {
    let clock = BootClock::default();
    let calls = Cell::new(0_u32);
    let read = |boot: u64| {
        calls.set(0);
        let seen = clock.read(|id| {
            calls.set(calls.get() + 1);
            Some(if id == libc::CLOCK_BOOTTIME {
                boot
            } else {
                START
            })
        });
        (seen, calls.get())
    };
    assert_eq!(read(START), (Some(START / 1_000), 3), "premise: the first");
    assert_eq!(read(START), (Some(START / 1_000), 1), "premise: the second");
    assert_eq!(read(START - 1_000), (Some(START / 1_000 - 1), 2));
}

/// Behind a reading of both clocks the readings of the next 50 us make one clock call each.
#[test]
fn the_boot_clock_reads_the_second_clock_once_in_50_us() {
    let clock = BootClock::default();
    let (now, calls) = (Cell::new(START), Cell::new(0_u32));
    let read = |clock: &BootClock| {
        clock.read(|_| {
            calls.set(calls.get() + 1);
            Some(now.get())
        })
    };
    assert!(read(&clock).is_some(), "premise");
    calls.set(0);
    for _ in 0..200 {
        now.set(now.get() + 1_000);
        assert_eq!(read(&clock), Some(now.get() / 1_000));
    }
    assert_eq!(
        calls.get(),
        204,
        "200 readings, the second clock at each fiftieth"
    );
}

#[test]
#[should_panic(expected = "GETs served at or past the deadline")]
fn negative_control_a_pass_that_keeps_the_tenure_through_a_suspend_serves_the_resident_late() {
    a_suspend_ends_the_tenure(30 * SECOND, true);
}

#[test]
fn control_time_that_both_clocks_count_ends_no_tenure_and_the_object_expires_at_its_deadline() {
    for seconds in [30, 90, 3_600] {
        let seen = run(Passes::Counted(seconds * SECOND));
        assert_eq!(
            (seen.fault, seen.cause, seen.state, seen.shut_ticks),
            (None, None, State::Serving, 0),
            "{seconds} s"
        );
        assert_eq!(
            seen.gets,
            expired_at_the_deadline(&seen.gets),
            "{seconds} s"
        );
        let after = seen.gets[2..].iter().map(|(age, _)| *age);
        let expected: Vec<u64> = match seconds {
            30 => (41..=62).collect(),
            _ => vec![10 + seconds + 1],
        };
        assert_eq!(after.collect::<Vec<u64>>(), expected, "{seconds} s");
    }
}

#[test]
fn control_a_failed_clock_read_closes_the_window_and_the_next_report_opens_it() {
    let seen = run(Passes::FailedRead);
    assert_eq!(
        (seen.fault, seen.cause, seen.state),
        (Some(AuthorityRefusal::Clock), None, State::Serving)
    );
    assert!(
        (1..REOPEN_WAIT_TICKS).contains(&seen.shut_ticks),
        "the window was shut and opened again: {seen:?}"
    );
    assert_eq!(seen.word, Ready::Live);
    assert_eq!(seen.gets, expired_at_the_deadline(&seen.gets));
    assert_eq!(seen.gets.len(), 2 + 52);
}

#[test]
fn a_machine_before_the_fencing_boundary_keeps_its_state_through_a_detected_suspend() {
    let storage = storage_with(|_| {});
    let arena = arena();
    let (mut volume, control, _registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture_standby());
    let kernel = kernel();
    volume.set_serving_clock(boot(&kernel));
    ticks(&mut volume, &control, 4);
    assert_eq!(volume.authority_state(), State::PreBoundary, "premise");
    kernel.boot_offset.set(3_600 * SECOND);
    assert!(
        volume.authority_deadlines(),
        "premise: the pass met the suspend"
    );
    assert_eq!(
        (volume.authority_state(), volume.authority_withdrawal()),
        (State::PreBoundary, None)
    );
    assert!(
        !volume.authority_deadlines(),
        "the pass acknowledged the suspend"
    );
    let _ = volume.close();
}
