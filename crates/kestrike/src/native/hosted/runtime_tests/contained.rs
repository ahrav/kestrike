//! Cases of the hosted runtime's containment over the bring-up's scripted stages, under a supervisor that holds the thread that asks it until the case lets it go. While it holds, a case reads what the callers were told: each request's outcome, the start's or the stop's return, and what the release did and did not run.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::super::Supervision;
use super::super::contained;
use super::super::handle::{Handle, Refusal, Shell};
use super::super::runtime::{Plant, Runtime, StartError, StopReport};
use super::{
    FAR_US, KEY, PROMPT, QUIET, RELEASE, Scripted, UNRETURNED, config, dark_start, done, get,
};
use crate::native::bringup::{self, ReleaseStage};
use crate::native::bringup_tests::{self, UP};
use crate::native::env::Environment;
use crate::native::registration::RegistrationStep;
use crate::native::registration_tests::{new_arena, ready};
use crate::native::watchdog::Supervisor;
use crate::native::watchdog_tests::scripted;
use crate::net::driver::Outcome;
use crate::storage::test_platform::Op;

/// A supervisor that holds each thread that asks it until the case lets it go. At each asking it first notes the cause a lend through `handle` is refused with, where the case gave it one: `Contained` there shows that the table was contained ahead of the supervisor's call.
#[derive(Default)]
struct Holding {
    /// One entry for each `contain` call: the cause that refused a lend through `handle`, if any. The flag is true once `let_go` ran.
    state: Mutex<(Vec<Option<Refusal>>, bool)>,
    changed: Condvar,
    handle: OnceLock<Handle>,
}

impl Supervisor for Holding {
    fn contain(&self) {
        let lend = |handle: &Handle| handle.lend().err();
        let found = (self.handle.get().and_then(lend)).map(|refused| refused.cause);
        let mut state = self.state();
        state.0.push(found);
        self.changed.notify_all();
        while !state.1 {
            state = (self.changed.wait(state)).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Holding {
    fn state(&self) -> MutexGuard<'_, (Vec<Option<Refusal>>, bool)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The note of each asking so far, once the supervisor was asked. A supervisor that is not asked within [`PROMPT`] fails the case.
    fn asked(&self) -> Vec<Option<Refusal>> {
        let began = Instant::now();
        let mut state = self.state();
        while state.0.is_empty() {
            assert!(began.elapsed() < PROMPT, "the supervisor is asked");
            let waited = self.changed.wait_timeout(state, PROMPT);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        state.0.clone()
    }

    /// Lets every held thread return, and every later asking return at once.
    fn let_go(&self) {
        self.state().1 = true;
        self.changed.notify_all();
    }
}

/// Lets the supervisor go where the case ends, by its last line or by a failed assertion, so no thread of a case stays held behind it.
struct LetGo(Arc<Holding>);

impl Drop for LetGo {
    fn drop(&mut self) {
        self.0.let_go();
    }
}

/// A scene whose bring-up runs under `staged` and whose rig gives the start a [`Holding`] supervisor, with the guard that lets that supervisor go.
fn held_over(staged: bringup_tests::Plant) -> (Arc<Scripted>, LetGo) {
    let supervisor = Arc::new(Holding::default());
    let given: Arc<dyn Supervisor> = supervisor.clone();
    let scene = Scripted {
        staged: Some(staged),
        supervisor: Some(given),
        ..Scripted::new()
    };
    (Arc::new(scene), LetGo(supervisor))
}

/// `stopping` moves `runtime.stop()` to a spawned thread, so a case bounds its wait for the report with `recv_timeout`.
fn stopping(runtime: Runtime) -> mpsc::Receiver<StopReport> {
    let (tell, told) = mpsc::channel();
    thread::spawn(move || {
        let _ = tell.send(runtime.stop());
    });
    told
}

/// Waits for the polling thread's end, where its stages drop, and returns the scripted function's command register as they left it. A thread that has not ended within [`PROMPT`] fails the case.
pub(super) fn ended(scene: &Scripted) -> u16 {
    let (steps, began) = (scene.steps(), Instant::now());
    loop {
        if let Some(function) = steps.function() {
            return function;
        }
        assert!(began.elapsed() < PROMPT, "the polling thread ends");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The report of a stop that returned on a containment's notice: contained, with no release.
pub(super) fn on_the_notice() -> StopReport {
    StopReport {
        outcome: Outcome::Contained,
        release: None,
    }
}

/// What the scene's release ran: the registrations it undid, the unmaps its platform took, and the mappings that still stand.
fn released(scene: &Scripted) -> (usize, usize, usize) {
    let steps = scene.steps();
    let memory = steps.memory();
    (steps.undone(), memory.calls(Op::Unmap).len(), memory.live())
}

/// Under `Plant::Refuse(ReleaseStage::PortStop)` the port's stop fails at the runtime's stop, and the port asks the `Holding` supervisor. Each waiter then reads `Outcome::Contained`, the supervisor's lend reads `Refusal::Contained`, and the stop returns `on_the_notice()` while `Holding` blocks the polling thread. The queued gets and put share one absolute deadline, measured `wait_us` from the `handle.now_us()` call before submission.
fn an_unproven_stop_contains(plant: Option<Plant>, wait_us: u64) {
    let (scene, held) = held_over(bringup_tests::Plant::Refuse(ReleaseStage::PortStop));
    let mut roomy = config();
    roomy.entries = 8;
    let runtime = (scene.start(roomy, None, plant)).expect("the start needs no owner");
    let handle = runtime.handle();
    let _ = held.0.handle.set(handle.clone());
    let (unread, read) = (get(&handle, KEY), get(&handle, KEY));
    drop(done(handle.wait(read)));
    let shut = scene.gate.stall();
    let turns = scene.gate.passes.load(Ordering::SeqCst);
    let deadline_us = handle.now_us() + wait_us;
    let queued = || handle.get(KEY, 0, deadline_us).expect("an entry is free");
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"body"));
    let put = lent.put(KEY, 1, 0, 4, 1_000, 0, deadline_us);
    let put = put.expect("the table takes the put");
    let tickets = [queued().ticket, queued().ticket, put.ticket];
    let (parks, parking) = mpsc::channel();
    let waiters = tickets.map(|ticket| {
        let (handle, parks) = (handle.clone(), parks.clone());
        thread::spawn(move || {
            let _ = parks.send(());
            done(handle.wait(ticket)).outcome()
        })
    });
    for _ in &waiters {
        let parked = parking.recv_timeout(PROMPT);
        parked.expect("a waiter reaches its wait");
    }
    // Each waiter signals before calling `handle.wait`; the sleep gives the waiters time to park.
    thread::sleep(Duration::from_millis(20));
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"body"));
    let stopped = stopping(runtime);
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    drop(shut);
    let found = held.0.asked();
    for waiter in waiters {
        let outcome = waiter.join().expect("the waiter returns");
        assert_eq!(
            outcome,
            Outcome::Contained,
            "a waiter's request ended {outcome:?} behind the containment"
        );
    }
    assert_eq!(
        found,
        [Some(Refusal::Contained)],
        "the supervisor was asked once, behind the table's containment"
    );
    let report = stopped.recv_timeout(PROMPT);
    let expected = Ok(on_the_notice());
    assert_eq!(report, expected, "the stop joined no held thread");
    let standing = scene.steps().function();
    assert_eq!(standing, None, "the polling thread stands in its release");
    let published = done(handle.take(unread)).outcome();
    assert_eq!(published, Outcome::OwnerUnavailable);
    let deadline_us = handle.now_us() + FAR_US;
    let refused = [
        handle.get(KEY, 0, deadline_us).unwrap_err().cause,
        handle
            .invalidate(KEY, 5, 5, 0, deadline_us)
            .unwrap_err()
            .cause,
        handle.lend().unwrap_err().cause,
        lent.put(KEY, 1, 0, 4, 1_000, 0, deadline_us)
            .unwrap_err()
            .cause,
    ];
    assert_eq!(refused, [Refusal::Contained; 4]);
    held.0.let_go();
    ended(&scene);
    let behind = scene.gate.passes.load(Ordering::SeqCst);
    assert_eq!(behind, turns, "a turn started behind the containment");
}

/// The queued gets and put share the absolute deadline `handle.now_us() + FAR_US`, computed before submission. Containment completes the pending requests and answers the stop while `Holding` blocks the polling thread.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_contained_runtime_ends_every_request_and_returns_its_stop_while_its_supervisor_holds() {
    an_unproven_stop_contains(None, FAR_US);
}

/// With `Plant::OmitsTheWake`, the test expects a waiter to report `Expired` at the shared deadline, 500,000 microseconds after the pre-submission `handle.now_us()` call.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "a waiter's request ended Expired behind the containment")]
fn negative_control_a_containment_that_omits_the_wake_leaves_a_waiter_to_its_deadline() {
    an_unproven_stop_contains(Some(Plant::OmitsTheWake), 500_000);
}

/// `start` returns `StartError::Contained` while `Holding` still blocks the polling thread in its release.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_port_s_stop_stays_unproven_returns_contained_with_the_stages_it_completed() {
    let (scene, held) = held_over(bringup_tests::Plant::Refuse(ReleaseStage::PortStop));
    let refusing = bringup::Stage::Burst;
    let (tell, told) = mpsc::channel();
    let starter = Arc::clone(&scene);
    thread::spawn(move || {
        let started = starter.start(config(), Some(refusing), None);
        let _ = tell.send(started.err());
    });
    let started = told.recv_timeout(PROMPT);
    let at = UP.iter().position(|stage| *stage == refusing);
    let completed = UP[..at.expect("an acquisition stage")].to_vec();
    let contained = StartError::Contained { held: completed };
    assert_eq!(
        started,
        Ok(Some(contained)),
        "the start joined no held thread"
    );
    assert_eq!(held.0.asked(), [None], "the port asked the supervisor once");
    let standing = scene.steps().function();
    assert_eq!(standing, None, "the polling thread stands in its release");
    held.0.let_go();
    ended(&scene);
}

/// A start whose release was contained has one answer, also under a supervisor that returns. The polling thread goes on behind that supervisor's return and tells no refusal in the notice's place, so the start reads `Contained` with the stages it completed, and never the stage that refused.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_contained_start_reads_contained_also_where_its_supervisor_returned() {
    let scene = Scripted {
        staged: Some(bringup_tests::Plant::Refuse(ReleaseStage::PortStop)),
        ..Scripted::new()
    };
    let refusing = bringup::Stage::Burst;
    let started = scene.start(config(), Some(refusing), None);
    let at = UP.iter().position(|stage| *stage == refusing);
    let completed = UP[..at.expect("an acquisition stage")].to_vec();
    let contained = StartError::Contained { held: completed };
    assert_eq!(started.err(), Some(contained));
    ended(&scene);
}

/// A turn of the serving loop that panics contains the runtime with no supervisor asked: the get that turn started reads `Contained`, a later get is refused `Contained`, the stop returns on the notice at once, and no further turn runs. The release still runs every scripted stage behind the port's proven stop, so the registration is undone once and the arena unmapped: the catch frees a stage only behind that proof.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_that_unwinds_contains_the_runtime_and_its_release_still_runs_to_its_end() {
    let scene = Scripted::new();
    let runtime = dark_start(&scene, None);
    let handle = runtime.handle();
    let shut = scene.gate.stall();
    let turns = scene.gate.passes.load(Ordering::SeqCst);
    let ticket = get(&handle, KEY);
    *scene.gate.planted.lock().unwrap() = Some(Plant::TurnPanics);
    drop(shut);
    let ended_as = done(handle.wait(ticket)).outcome();
    assert_eq!(ended_as, Outcome::Contained, "the request the turn started");
    let refused = handle.get(KEY, 0, handle.now_us() + FAR_US).unwrap_err();
    assert_eq!(refused.cause, Refusal::Contained);
    assert_eq!(runtime.stop(), on_the_notice());
    let function = ended(&scene);
    let steps = scene.steps();
    let scripted = (UP.len() - 2, RELEASE.len() - 2);
    assert_eq!(steps.read(), scripted, "every scripted stage ran");
    let stop = (steps.clears(), function);
    assert_eq!(stop, (0, QUIET), "the port's own stop was proven");
    assert_eq!(released(&scene), (1, 1, 0), "the release ran to its end");
    let behind = scene.gate.passes.load(Ordering::SeqCst);
    assert_eq!(behind, turns, "a turn started behind the unwind");
}

/// A start under `staged`, stopped while the teardown watchdog's expiry holds the [`Holding`] supervisor: the stop returns on the notice, and the release has undone no registration and unmapped nothing while the supervisor holds, behind the last handle's drop, and behind the supervisor's return.
fn a_watchdog_s_expiry_releases_nothing(staged: bringup_tests::Plant) {
    let (scene, held) = held_over(staged);
    let runtime = (scene.start(config(), None, None)).expect("the start needs no owner");
    let handle = runtime.handle();
    let report = stopping(runtime).recv_timeout(PROMPT);
    let expected = Ok(on_the_notice());
    assert_eq!(report, expected, "the stop joined no held thread");
    assert_eq!(
        held.0.asked(),
        [None],
        "the watchdog asked the supervisor once"
    );
    let kept = |when: &str| {
        let (undone, unmaps, mapped) = released(&scene);
        assert_eq!(
            (undone, unmaps, mapped),
            (0, 0, 1),
            "unregistered or unmapped behind the watchdog's expiry, {when}"
        );
    };
    kept("while the supervisor holds");
    drop(handle);
    kept("behind the last handle's drop");
    held.0.let_go();
    ended(&scene);
    kept("behind the supervisor's return");
}

/// The arena's side of a contained undo, on a registration of the case's own: the bring-up keeps a held arena in its own frame, where no case reaches its release. Behind an expiry that asked the shell's supervisor, the undo is refused at its watchdog step, and the arena then refuses its release with the one registration hold that undo left.
fn the_arena_refuses_its_release_behind_a_contained_undo() {
    let supervisor = Arc::new(Holding::default());
    let (table, _) = (config().validate().expect("the cases' configuration")).table();
    let shell = Shell::new(table, 1);
    let _ = supervisor.handle.set(shell.handle());
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = ready(&env, &arena);
    let (watchdog, clock) = scripted(contained::over(&shell, supervisor.clone()));
    let held = LetGo(supervisor);
    assert!(clock.pass(), "the teardown's deadline passed");
    assert_eq!(held.0.asked(), [Some(Refusal::Contained)]);
    let retained = registration.unregister(&watchdog);
    let retained = retained.expect_err("the undo refuses behind the expiry");
    assert_eq!(retained.error.step, RegistrationStep::Watchdog);
    drop(retained);
    let blocked = arena.release().expect_err("the kept registration blocks");
    assert_eq!(blocked.registrations, 1);
}

/// Under `Plant::Expire(ReleaseStage::Undo)` the teardown watchdog expires before the undo: the stop returns on the containment's notice, and the registration and the arena's mapping stay.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_watchdog_s_expiry_contains_the_stop_and_nothing_is_unregistered_or_unmapped() {
    a_watchdog_s_expiry_releases_nothing(bringup_tests::Plant::Expire(ReleaseStage::Undo));
    the_arena_refuses_its_release_behind_a_contained_undo();
}

/// The control of the case above: under `Plant::ExpiryUnheeded` the release is handed a watchdog that has not expired beside the one that did, so it goes on behind the expiry, undoes the registration and unmaps the arena, and the case's reading of the release fails.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "unregistered or unmapped behind the watchdog's expiry")]
fn negative_control_a_release_that_goes_on_behind_the_watchdog_s_expiry() {
    a_watchdog_s_expiry_releases_nothing(bringup_tests::Plant::ExpiryUnheeded);
}

/// The parking supervisor, the configuration's default, holds the thread that asks it: the thread reaches its park with the supervisor's notice and has not returned [`UNRETURNED`] later. The asking thread is left parked, as the supervisor leaves it.
#[test]
fn the_parking_supervisor_holds_the_thread_that_asks_it() {
    let (told, heard) = mpsc::channel();
    let asking = thread::spawn(move || {
        let parks = told.clone();
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let _ = parks.send(Some(why.to_owned()));
        })));
        let parking = Supervision::Parking.supervisor();
        parking.expect("the parking supervisor").contain();
        let _ = told.send(None);
    });
    let notice = "a stop of the client's dataplane stayed unproven or passed its deadline";
    let parked = heard.recv_timeout(PROMPT);
    assert_eq!(parked, Ok(Some(notice.to_owned())), "the supervisor parks");
    let returned = heard.recv_timeout(UNRETURNED);
    let waiting = Err(mpsc::RecvTimeoutError::Timeout);
    assert_eq!(returned, waiting, "the parking supervisor returned");
    std::mem::forget(asking);
}
