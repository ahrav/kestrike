//! Cases of the hosted runtime's containment over the bring-up's scripted stages, under a supervisor that holds the thread that asks it until the case lets it go. While it holds, a case reads what the callers were told: each request's outcome, the start's or the stop's return, and what the release did and did not run. One case runs over the simulated link beside an owner in place of the scripted stages: a turn's unwind with a get in flight, which reads the frames that link took. Three cases hold the lock of the terminal signals' latch while a containment is asked, each in a process of its own: a stop under a silent controller, a stop under the parking supervisor and a start whose function stays in reach each return only behind that lock, with SIGINT, SIGHUP and SIGQUIT ignored.

use std::fs::File;
use std::mem::ManuallyDrop;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use super::super::contained;
use super::super::handle::{Handle, Refusal, Shell, Taken, Ticket};
use super::super::runtime::{Plant, Runtime, StartError, StopReport};
use super::super::{Controller, Supervision};
use super::{
    Bound, Custody, FAR_US, Gate, KEY, PROMPT, QUIET, RELEASE, Scripted, config, dark_start, done,
    get, link_up, stop_returned,
};
use crate::native::bringup::{self, ReleaseStage};
use crate::native::bringup_tests::{self, UP, run_in_scratch};
use crate::native::dma::DmaPolicy;
use crate::native::env::Environment;
use crate::native::hosted_tests::handler_of;
use crate::native::pin_tests::{Event, Made};
use crate::native::registration::RegistrationStep;
use crate::native::registration_tests::{new_arena, ready};
use crate::native::watchdog::Supervisor;
use crate::native::watchdog_tests::scripted;
use crate::net::driver::Outcome;
use crate::storage::test_platform::Op;

/// The contained notice a parking client writes, as the cases read it from the park's hook.
const NOTICE: &str = "a stop of the client's dataplane stayed unproven or passed its deadline";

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

/// Runs `then` over `runtime` on a thread of its own. The runtime reaches that thread's closure inside a `ManuallyDrop` and leaves it on that thread alone. Where the system refuses the thread, `thread::spawn` drops the closure on the thread that called it and panics; a contained runtime dropped there would park that thread, so a refused thread leaks the runtime and the spawn's panic fails the case.
fn handed<T: Send + 'static>(
    runtime: Runtime,
    then: impl FnOnce(Runtime) -> T + Send + 'static,
) -> thread::JoinHandle<T> {
    let runtime = ManuallyDrop::new(runtime);
    thread::spawn(move || then(ManuallyDrop::into_inner(runtime)))
}

/// `stopping` moves `runtime.stop()` to a spawned thread, so a case bounds its wait for the report with `recv_timeout`. The runtime reaches that thread through [`handed`], for that function's reason.
fn stopping(runtime: Runtime) -> mpsc::Receiver<StopReport> {
    let (tell, told) = mpsc::channel();
    handed(runtime, move |runtime| {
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

/// Under `Plant::Refuse(ReleaseStage::PortStop)` the port's stop fails at the runtime's stop, and the port asks the `Holding` supervisor. Each waiter then reads `Outcome::Contained`, the supervisor's lend reads `Refusal::Contained`, and the stop returns `on_the_notice()` while `Holding` blocks the polling thread. The release has undone no registration and unmapped nothing while `Holding` blocks, and the same holds after `Holding` returns and the polling thread ends. The queued gets and put share one absolute deadline, measured `wait_us` from the `handle.now_us()` call before submission. The case starts its stop once the lock counts each waiter parked, asserts that count behind the stop's start, where its thread no longer owns the runtime, and reads each waiter's outcome within the cases' bound, so it rejects a containment that ends each request and signals nobody; the control, whose waiters read `Expired` parked or not, asserts no park. The case's two reads of the release reject one that goes on behind the unproven stop once the supervisor returned.
fn an_unproven_stop_contains(plant: Option<Plant>, wait_us: u64) {
    let (scene, held) = held_over(bringup_tests::Plant::Refuse(ReleaseStage::PortStop));
    let wakes = plant.is_none();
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
    let queued = || handle.get(KEY, 0, deadline_us);
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"body"));
    let put = lent.put(KEY, 1, 0, 4, 1_000, 0, deadline_us);
    // The two gets and the put are kept as the table answered them and asserted behind the stop's start. A stall of the host ahead of one of them passes the requests' deadline, the table then refuses it, and an assertion that failed here would drop the runtime on this thread.
    let submitted = [queued(), queued(), put];
    let tickets = submitted.iter().flatten().map(|taken| taken.ticket);
    let tickets: Vec<_> = tickets.collect();
    let ended_as = tickets.iter().map(|&ticket| {
        let (handle, (ends, ended_as)) = (handle.clone(), mpsc::channel());
        thread::spawn(move || {
            let _ = ends.send(done(handle.wait(ticket)).outcome());
        });
        ended_as
    });
    let ended_as: Vec<_> = ended_as.collect();
    // The containment is to find each waiter parked, so that its wake is what ends the waiter's wait. The loop asserts nothing: this thread still owns the runtime, and a failed assertion here would drop it into the port's unproven stop, where the drop holds this thread. The loop ends once the lock counts each waiter parked, or at the earlier of the cases' bound and the requests' deadline.
    let began = Instant::now();
    let parked = loop {
        if tickets
            .iter()
            .all(|ticket| handle.parked_on(ticket.entry) > 0)
        {
            break true;
        }
        if began.elapsed() >= PROMPT || handle.now_us() >= deadline_us {
            break false;
        }
        thread::yield_now();
    };
    let mut lent = handle.lend().expect("an entry is free");
    assert!(lent.write(b"body"));
    let stopped = stopping(runtime);
    let refused = submitted.map(|taken| taken.err().map(|refused| refused.cause));
    assert_eq!(
        refused, [None; 3],
        "the table takes the two gets and the put"
    );
    // The control's waiters read `Expired` parked or not, so the control asserts no park.
    assert!(parked || !wakes, "each waiter parks in its wait");
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    drop(shut);
    let found = held.0.asked();
    for ended_as in ended_as {
        let outcome = ended_as.recv_timeout(PROMPT);
        let outcome = outcome.expect("the containment wakes each parked waiter");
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
    let kept = (0, 0, 1);
    assert_eq!(
        released(&scene),
        kept,
        "unregistered or unmapped behind an unproven stop, while the supervisor holds"
    );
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
    assert_eq!(
        released(&scene),
        kept,
        "unregistered or unmapped behind an unproven stop, behind the supervisor's return"
    );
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

const PINNED: &str =
    "native::hosted::runtime_tests::contained::the_pin_stands_behind_a_containment";

/// On a host with no guest IOMMU a hosted start pins its arena and each page its library takes, here over the made kernel and library, whose journal holds each pin, each unpin and the ring's end. A stop whose port's stop stays unproven contains the runtime: the stop returns on the notice while the supervisor holds the polling thread, and the release is held at the port's stop. The journal reads as it read where the start returned, with each range pinned and the ring standing, while the supervisor holds and again behind its return and the polling thread's end, where the stages drop.
///
/// The case rejects a release, and a drop of the stages, that takes a range out of the ring or ends the ring behind a stop that is not proven. It runs in a child of its own, since the pin's table is the process's.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_pin_stands_behind_a_containment() {
    run_in_scratch(PINNED, Duration::from_secs(120), || {
        let made = Made::new();
        let supervisor = Arc::new(Holding::default());
        let given: Arc<dyn Supervisor> = supervisor.clone();
        let scene = Scripted {
            staged: Some(bringup_tests::Plant::Refuse(ReleaseStage::PortStop)),
            supervisor: Some(given),
            made: Some(made.clone()),
            ..Scripted::new()
        };
        let held = LetGo(supervisor);
        let mut admitting = config();
        admitting.dataplane.dma = DmaPolicy {
            allow_no_iommu: true,
        };
        let runtime = scene.start(admitting, None, None);
        let runtime = runtime.expect("the start needs no owner");
        let pinned = made.journal.events();
        let pins = pinned
            .iter()
            .filter(|event| matches!(event, Event::Pin(..)));
        assert!(
            pins.count() > 1,
            "premise: the arena and a page of the library are pinned: {pinned:?}"
        );
        let given_back = |event: &Event| matches!(event, Event::Unpin(..) | Event::End);
        assert!(!pinned.iter().any(given_back), "premise: {pinned:?}");
        let stopped = stopping(runtime);
        assert_eq!(held.0.asked(), [None], "the port asked the supervisor once");
        let report = stopped.recv_timeout(PROMPT);
        assert_eq!(
            report,
            Ok(on_the_notice()),
            "the stop joined no held thread"
        );
        assert_eq!(made.journal.events(), pinned, "while the supervisor holds");
        held.0.let_go();
        ended(&scene);
        assert_eq!(released(&scene), (0, 0, 1), "the release is held");
        assert_eq!(
            made.journal.events(),
            pinned,
            "behind the supervisor's return"
        );
    });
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

/// A start whose release was contained has one answer, also under a supervisor that returns. The polling thread goes on behind that supervisor's return and tells no refusal in the notice's place: the start reads `Contained` with the stages it completed ahead of the refusing stage, and the shell's word behind the polling thread's end, read with no starter waiting on it, is that notice still. The case rejects a polling thread that tells its stage's refusal behind the notice.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_contained_start_reads_contained_also_where_its_supervisor_returned() {
    let refused_stop = || Scripted {
        staged: Some(bringup_tests::Plant::Refuse(ReleaseStage::PortStop)),
        ..Scripted::new()
    };
    let refusing = bringup::Stage::Burst;
    let at = UP.iter().position(|stage| *stage == refusing);
    let completed = UP[..at.expect("an acquisition stage")].to_vec();
    let contained = StartError::Contained { held: completed };
    let scene = refused_stop();
    let started = scene.start(config(), Some(refusing), None);
    assert_eq!(started.err(), Some(contained.clone()));
    ended(&scene);
    let last = refused_stop().unwatched(config(), Some(refusing));
    assert_eq!(
        last,
        Some(Err(contained)),
        "the notice is the polling thread's last word"
    );
}

/// A turn of the serving loop that panics contains the runtime with no supervisor asked: the get that turn started reads `Contained`, a later get is refused `Contained`, the stop returns on the notice at once, and no further turn runs. The release still runs every scripted stage behind the port's proven stop, so the registration is undone once and the arena unmapped: the catch frees a stage only behind that proof. Behind the stop the gauge of entries in use reads one: the get's completion is taken and dropped, and the entry stays counted, since a stop that returned on the notice discharges nothing of what the polling side owed. The case rejects a stop that discharges in the notice's arm, which would take the entry out of the count of entries in use while the driver that took its request may still stand.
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
    // The wait's word is kept as it came and asserted behind the stop: an assertion that failed here would drop the contained runtime on this thread.
    let ended_as = match handle.wait(ticket) {
        Taken::Done(completion) => Some(completion.outcome()),
        Taken::Pending | Taken::Gone => None,
    };
    let later = handle.get(KEY, 0, handle.now_us() + FAR_US);
    // The stop is read ahead of the assertions: a contained runtime that drops in a failed assertion's unwind parks this thread. The get that the turn started ended `Contained` and keeps its entry of the table in use, so the stop runs on a thread and its return is bounded.
    let report = stop_returned(&scene.gate, handed(runtime, Runtime::stop));
    assert_eq!(
        ended_as,
        Some(Outcome::Contained),
        "the request the turn started"
    );
    let refused = later.unwrap_err();
    assert_eq!(refused.cause, Refusal::Contained);
    assert_eq!(report, on_the_notice());
    let in_use = handle.counters().entries_in_use;
    assert_eq!(in_use, 1, "a stop on the notice discharges nothing");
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

/// A get of [`KEY`] in flight over the simulated link, behind a gate its caller holds shut: the owner takes no turn from here on, the polling thread is stepped until the link took the GET, and the get has no terminal. The gate stays shut behind the premise, so no turn runs the client's retry ladder and the get does not end by itself.
pub(super) fn get_in_flight(handle: &Handle, gate: &Gate) -> Ticket {
    gate.silent.store(true, Ordering::SeqCst);
    let sent = gate.requests.load(Ordering::SeqCst);
    let ticket = get(handle, KEY);
    let mut steps = 0;
    while gate.requests.load(Ordering::SeqCst) == sent {
        assert!(steps < 8, "the premise: the link takes the GET");
        gate.step();
        steps += 1;
    }
    assert!(
        matches!(handle.take(ticket), Taken::Pending),
        "the premise: the get has no terminal"
    );
    ticket
}

/// A turn that unwinds with a get in flight closes no driver: the runtime is contained, the get reads `Contained`, and behind the body's return the link has taken no CANCEL. The premise is a stop of the same scene, whose close hands the link the get's one CANCEL. In both runs the polling thread waits at its shut gate from ahead of the get's submit, is stepped to the GET, and runs on only once the stop has closed admission or the panic is planted.
///
/// The case rejects a body that closes its driver behind a turn's unwind: its link takes the get's CANCEL.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_turn_that_unwinds_with_a_get_in_flight_closes_no_driver() {
    let cancels = |gate: &Gate| gate.cancels.load(Ordering::SeqCst);
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let shut = gate.stall();
    let ticket = get_in_flight(&handle, &gate);
    let stopper = thread::spawn(move || runtime.stop());
    let began = Instant::now();
    while handle.lend().map(drop).map_err(|refused| refused.cause) != Err(Refusal::Stopped) {
        assert!(began.elapsed() < PROMPT, "the stop closes admission");
        thread::yield_now();
    }
    drop(shut);
    let report = stop_returned(&gate, stopper);
    assert_eq!(report.outcome, Outcome::Stopped);
    assert_eq!(done(handle.take(ticket)).outcome(), Outcome::Stopped);
    assert_eq!(
        cancels(&gate),
        1,
        "the premise: a stop's close hands the link the get's CANCEL"
    );
    let gate: Arc<Gate> = Arc::default();
    let runtime = link_up(None, &gate, Custody::Lent);
    let handle = runtime.handle();
    let shut = gate.stall();
    let ticket = get_in_flight(&handle, &gate);
    *gate.planted.lock().unwrap() = Some(Plant::TurnPanics);
    drop(shut);
    // The wait's word is kept as it came and asserted behind the stop: an assertion that failed here would drop the contained runtime on this thread.
    let ended_as = match handle.wait(ticket) {
        Taken::Done(completion) => Some(completion.outcome()),
        Taken::Pending | Taken::Gone => None,
    };
    // The stop is read ahead of the assertions: a contained runtime that drops in a failed assertion's unwind parks this thread. The get in flight ended `Contained` and keeps its entry of the table in use, so the stop runs on a thread and its return is bounded.
    let report = stop_returned(&gate, handed(runtime, Runtime::stop));
    let began = Instant::now();
    while handle.left_behind().is_none() {
        assert!(
            began.elapsed() < PROMPT,
            "the body returns behind the unwind"
        );
        thread::yield_now();
    }
    assert_eq!(ended_as, Some(Outcome::Contained), "the get in flight");
    assert_eq!(report.outcome, Outcome::Contained);
    assert_eq!(
        cancels(&gate),
        0,
        "the CANCELs the link took behind a turn's unwind"
    );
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

/// The parking supervisor, the configuration's default, holds the thread that asks it: the park's hook reads the supervisor's notice on that thread, from inside a park that has no return. The case rejects a supervisor that returns. The asking thread is left parked, as the supervisor leaves it.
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
    let parked = heard.recv_timeout(PROMPT);
    assert_eq!(parked, Ok(Some(NOTICE.to_owned())), "the supervisor parks");
    std::mem::forget(asking);
}

/// A runtime dropped behind a contained stop holds its thread. The port's stop stays unproven under the holding supervisor, the drop's steps return on the containment's notice with no release, and the thread that drops the runtime parks with the client's contained notice, which the park's hook reads on that thread. The case rejects a drop that returns on every report. The dropping thread is left parked, as the drop leaves it.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_runtime_dropped_behind_a_contained_stop_parks_the_thread_that_drops_it() {
    let (scene, held) = held_over(bringup_tests::Plant::Refuse(ReleaseStage::PortStop));
    let runtime = (scene.start(config(), None, None)).expect("the start needs no owner");
    let (told, heard) = mpsc::channel();
    let dropping = thread::spawn(move || {
        let parks = told.clone();
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let _ = parks.send(Some(why.to_owned()));
        })));
        drop(runtime);
        let _ = told.send(None);
    });
    let parked = heard.recv_timeout(PROMPT);
    assert_eq!(
        parked,
        Ok(Some(NOTICE.to_owned())),
        "the drop parks its thread"
    );
    assert_eq!(held.0.asked(), [None], "the port asked the supervisor once");
    held.0.let_go();
    ended(&scene);
    std::mem::forget(dropping);
}

/// How long a case holds the lock of the terminal signals' latch where the call it makes under that lock does not return.
const LATCHED: Duration = Duration::from_millis(500);

/// Runs `call`, which returns on a containment, while another thread holds the lock of the terminal signals' latch, and returns what `call` answered with what stood directly behind its return: whether the lock had been given back, and the actions of SIGINT, SIGHUP and SIGQUIT, which start at their defaults. No thread sets the three while the lock is held, so a call that returns under it returned ahead of their setting. The lock stands until the case has read the three behind the return, and is given back after [`LATCHED`] where the call has not returned by then.
fn under_the_latch<T>(call: impl FnOnce() -> T) -> (T, (bool, [libc::sighandler_t; 3])) {
    let terminal = [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
    for signal in terminal {
        crate::exact_child::default_action(signal);
    }
    let open = terminal.map(handler_of);
    assert_eq!(
        open,
        [libc::SIG_DFL; 3],
        "the premise: the three at default"
    );
    let (held, holds) = mpsc::channel();
    let (read, reads) = mpsc::channel::<()>();
    let given_back = Arc::new(AtomicBool::new(false));
    let holder = {
        let given_back = Arc::clone(&given_back);
        thread::spawn(move || {
            let latch = crate::net::serving::signals_ignored();
            let _ = held.send(());
            let _ = reads.recv_timeout(LATCHED);
            given_back.store(true, Ordering::SeqCst);
            drop(latch);
        })
    };
    holds
        .recv_timeout(PROMPT)
        .expect("the latch's lock is held");
    let answer = call();
    let found = (given_back.load(Ordering::SeqCst), terminal.map(handler_of));
    let _ = read.send(());
    holder.join().expect("the holder gives the lock back");
    (answer, found)
}

/// What [`under_the_latch`] reads behind a call that told nobody ahead of the three signals' setting: the lock given back, and each of the three ignored.
const SET_FIRST: (bool, [libc::sighandler_t; 3]) = (true, [libc::SIG_IGN; 3]);

/// A stop of a start whose port's stop stays unproven, under `given` as the supervisor the start's rig holds and under the latch's held lock: the stop's report, with what [`under_the_latch`] read behind its return.
fn a_stop_under_the_latch(
    given: Arc<dyn Supervisor>,
) -> (StopReport, (bool, [libc::sighandler_t; 3])) {
    let scene = Scripted {
        staged: Some(bringup_tests::Plant::Refuse(ReleaseStage::PortStop)),
        supervisor: Some(given),
        ..Scripted::new()
    };
    let runtime = (scene.start(config(), None, None)).expect("the start needs no owner");
    under_the_latch(|| runtime.stop())
}

const SILENT_CONTROLLER: &str = "native::hosted::runtime_tests::contained::a_stop_returns_on_the_notice_of_a_silent_controller_s_containment_with_the_terminal_signals_ignored";

/// WAKE FIRST, THEN HOLD, with the three terminal signals ahead of the wake, under the controller supervisor. The controller is the product's own over two descriptors: its requests go to the null device and its acknowledgements' end is a pipe that the case writes nothing to, so the exchange waits with no end. The stop's port's stop stays unproven, the port asks the supervisor, and the stop returns on the notice with no release. Behind that return SIGINT, SIGHUP and SIGQUIT read ignored, and the return stands behind the latch's lock, which the case held while the containment was asked: nobody was told while one of the three could still end the process.
///
/// The case rejects a containment that tells its callers and leaves the three to the supervisor it asks behind the telling: the stop then returns while the supervisor waits for the latch, with the three at their defaults.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_returns_on_the_notice_of_a_silent_controller_s_containment_with_the_terminal_signals_ignored()
 {
    run_in_scratch(SILENT_CONTROLLER, Duration::from_secs(120), || {
        let (acknowledgements, silent) = std::io::pipe().expect("a pipe");
        let requests = File::options().write(true).open("/dev/null");
        let channel = Controller {
            endpoint: "endpoint-0".to_owned(),
            requests: Arc::new(requests.expect("the null device opens")),
            acknowledgements: Arc::new(File::from(OwnedFd::from(acknowledgements))),
        };
        let given = Supervision::Controller(channel).supervisor();
        let (report, found) = a_stop_under_the_latch(given.expect("the endpoint's id is one"));
        assert_eq!(report, on_the_notice(), "the stop joined no held thread");
        assert_eq!(
            found, SET_FIRST,
            "the stop returned on the notice ahead of the three signals' setting"
        );
        // The controller's end stays open to here: no read of the exchange saw the stream's end.
        drop(silent);
    });
}

const HELD_PARKING: &str = "native::hosted::runtime_tests::contained::a_stop_returns_on_the_notice_of_a_parking_supervisor_s_containment_with_the_terminal_signals_ignored";

/// The case above under the parking supervisor, the configuration's default, which sets the three itself ahead of its notice. The latch's lock holds that supervisor ahead of its own setting, so what the stop reads behind its return is what the containment set ahead of the telling.
///
/// The case rejects a containment that tells its callers and leaves the three to the park behind the telling.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_returns_on_the_notice_of_a_parking_supervisor_s_containment_with_the_terminal_signals_ignored()
 {
    run_in_scratch(HELD_PARKING, Duration::from_secs(120), || {
        let given = Supervision::Parking.supervisor();
        let (report, found) = a_stop_under_the_latch(given.expect("the parking supervisor"));
        assert_eq!(report, on_the_notice(), "the stop joined no held thread");
        assert_eq!(
            found, SET_FIRST,
            "the stop returned on the notice ahead of the three signals' setting"
        );
    });
}

const IN_REACH_FIRST: &str = "native::hosted::runtime_tests::contained::a_start_whose_function_stays_in_reach_returns_contained_with_the_terminal_signals_ignored";

/// The polling thread's own hold for a function in reach, on the public start's path, where no starter pays the hold: the start is refused at its port's attach over a command register of all zeroes, its clear is not shown, and the polling thread tells the containment and parks. The start returns contained with the stages it completed. Behind that return SIGINT, SIGHUP and SIGQUIT read ignored, and the return stands behind the latch's lock, which the case held from ahead of the start.
///
/// The case rejects a polling thread that tells the containment and leaves the three to its park behind the telling.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_whose_function_stays_in_reach_returns_contained_with_the_terminal_signals_ignored() {
    run_in_scratch(IN_REACH_FIRST, Duration::from_secs(120), || {
        let bound = Bound::new("in-reach-signals-first");
        let scene = Scripted {
            refuses: Some(bringup::Stage::PortAttach),
            function: Some(0),
            ..Scripted::new()
        };
        let (started, found) = under_the_latch(|| scene.public(bound.config()).0.err());
        let held = UP[..4].to_vec();
        assert_eq!(
            started,
            Some(StartError::Contained { held }),
            "the start names the four stages it completed"
        );
        assert_eq!(
            found, SET_FIRST,
            "the start returned contained ahead of the three signals' setting"
        );
    });
}
