//! Threads using the same `Environment` share a live-registration count and
//! serialize external-memory table calls.

use std::cell::Cell;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use super::dma::DmaPolicy;
use super::env::{Environment, Finalizer, Registrations, Unfinished};
use super::registration::{ArenaRegistration, RegistrationError, RegistrationStep};
use super::registration_tests::{Call, Fake, TableCalls, new_arena, watchdog};
use crate::storage::BufferArena;
use crate::storage::test_platform::TestPlatform;

const IOMMU: DmaPolicy = DmaPolicy {
    allow_no_iommu: false,
};
const FINISHED: [Finalizer; 2] = [Finalizer::Timers, Finalizer::Environment];

fn register<'a>(
    registrations: &'a Registrations,
    arena: &'a BufferArena<TestPlatform>,
    fake: &Fake,
) -> Result<ArenaRegistration<'a>, RegistrationError> {
    let hold = arena.hold_registration();
    ArenaRegistration::register_with(registrations, hold, IOMMU, Box::new(fake.clone()))
}

fn finish(env: Environment) -> Result<Vec<Finalizer>, u32> {
    let mut finalizers = Vec::new();
    match env.finish_with(&watchdog(), |finalizer| finalizers.push(finalizer)) {
        Ok(()) => Ok(finalizers),
        Err(Unfinished::Registered(_, live)) => Err(live),
        other => panic!("{other:?}"),
    }
}

fn finish_behind_another_thread(shared: bool, undo: bool) -> Result<Vec<Finalizer>, u32> {
    let (env, other) = (Environment::detached(), Environment::detached());
    let registrations = if shared { &env } else { &other }.registrations();
    thread::scope(|scope| {
        scope.spawn(|| {
            let arena = new_arena();
            let mut registration = register(registrations, &arena, &Fake::iommu()).unwrap();
            registration.map().unwrap();
            registration.verify().unwrap();
            if undo {
                registration.unregister(&watchdog()).unwrap();
            }
        });
    });
    finish(env)
}

#[test]
fn another_thread_s_registration_refuses_the_finish_until_that_thread_undoes_it() {
    let live = finish_behind_another_thread(true, false);
    assert_eq!(live, Err(1), "the finish passed a live registration");
    let undone = finish_behind_another_thread(true, true);
    assert_eq!(undone, Ok(FINISHED.to_vec()));
}

#[test]
#[should_panic(expected = "the finish passed a live registration")]
fn negative_control_a_registration_counted_outside_the_environment_passes_its_finish() {
    let live = finish_behind_another_thread(false, false);
    assert_eq!(live, Err(1), "the finish passed a live registration");
}

/// Each thread makes nine table calls per round: one free-list count, two
/// registrations, two verify lookups, two recheck lookups, and two undos.
fn two_threads_at_once(shared: bool) {
    const ROUNDS: u32 = 3;
    let envs = [Environment::detached(), Environment::detached()];
    let calls = Arc::new(TableCalls::default());
    let start = Barrier::new(2);
    thread::scope(|scope| {
        for thread in 0..2 {
            let registrations = envs[if shared { 0 } else { thread }].registrations();
            let (calls, start) = (&calls, &start);
            scope.spawn(move || {
                let arena = new_arena();
                start.wait();
                for _ in 0..ROUNDS {
                    let fake = Fake::iommu();
                    fake.noting(calls);
                    let mut registration = register(registrations, &arena, &fake).unwrap();
                    registration.map().unwrap();
                    registration.verify().unwrap();
                    registration.recheck().unwrap();
                    registration.unregister(&watchdog()).unwrap();
                }
            });
        }
    });
    let overlapped = calls.overlapped.load(Ordering::SeqCst);
    assert!(!overlapped, "a table call began inside another thread's");
    assert_eq!(calls.ran.load(Ordering::SeqCst), 2 * ROUNDS * 9);
    let [env, _] = envs;
    assert_eq!(finish(env), Ok(FINISHED.to_vec()));
}

#[test]
fn the_table_calls_of_two_threads_at_once_never_overlap() {
    two_threads_at_once(true);
}

#[test]
#[should_panic(expected = "a table call began inside another thread's")]
fn negative_control_table_calls_under_two_locks_overlap() {
    two_threads_at_once(false);
}

fn parked_undo(gate_locks_table: bool, wait: Duration) {
    let env = Environment::detached();
    let registrations = env.registrations();
    let (parked, at_gate) = mpsc::channel();
    let (resume, resumed) = mpsc::channel::<()>();
    let (done, finished) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(move || {
            let arena = new_arena();
            let registration = register(registrations, &arena, &Fake::iommu()).unwrap();
            let first = Cell::new(true);
            let undone = registration.unregister_within(&watchdog(), || {
                if first.replace(false) {
                    let _table = gate_locks_table.then(|| registrations.table());
                    parked.send(()).unwrap();
                    let _ = resumed.recv();
                }
            });
            assert!(undone.is_ok(), "{undone:?}");
        });
        at_gate.recv_timeout(Duration::from_secs(10)).unwrap();
        scope.spawn(move || {
            let arena = new_arena();
            let registration = register(registrations, &arena, &Fake::iommu()).unwrap();
            registration.unregister(&watchdog()).unwrap();
            done.send(()).unwrap();
        });
        let passed = finished.recv_timeout(wait).is_ok();
        resume.send(()).unwrap();
        assert!(passed, "a registration waited on the parked undo");
    });
    assert_eq!(finish(env), Ok(FINISHED.to_vec()));
}

#[test]
fn a_parked_undo_leaves_the_table_to_another_thread_s_registration() {
    parked_undo(false, Duration::from_secs(10));
}

#[test]
#[should_panic(expected = "a registration waited on the parked undo")]
fn negative_control_a_gate_that_parks_under_the_table_s_lock_blocks_a_registration() {
    parked_undo(true, Duration::from_millis(200));
}

fn finish_behind_failed_cleanups(falls: bool) -> Result<Vec<Finalizer>, u32> {
    let env = Environment::detached();
    let registrations = env.registrations();
    thread::scope(|scope| {
        scope.spawn(|| {
            let (arena, fake) = (new_arena(), Fake::iommu());
            fake.fail(Call::SpdkRegister, libc::ENOMEM)
                .fail(Call::ExtmemUnregister, libc::EBUSY);
            assert!(register(registrations, &arena, &fake).unwrap_err().retained);

            let (arena, fake) = (new_arena(), Fake::iommu());
            fake.fail(Call::ExtmemUnregister, libc::EBUSY);
            let registration = register(registrations, &arena, &fake).unwrap();
            let retained = registration.unregister(&watchdog()).unwrap_err();
            assert_eq!(retained.error.step, RegistrationStep::ExtmemUnregister);
            if falls {
                registrations.table().unregistered();
            }
        });
    });
    finish(env)
}

#[test]
fn a_failed_cleanup_on_another_thread_stays_counted() {
    let counted = finish_behind_failed_cleanups(false);
    assert_eq!(counted, Err(2), "a failed cleanup lowered the count");
}

#[test]
#[should_panic(expected = "a failed cleanup lowered the count")]
fn negative_control_a_count_that_falls_behind_a_failed_cleanup_is_read() {
    let counted = finish_behind_failed_cleanups(true);
    assert_eq!(counted, Err(2), "a failed cleanup lowered the count");
}
