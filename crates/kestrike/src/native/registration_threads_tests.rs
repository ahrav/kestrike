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
/// `BLOCKED` bounds the wait for the second thread to finish while the first waits at the unregister gate.
const BLOCKED: Duration = Duration::from_secs(10);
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

/// A live registration keeps `Environment::finish_with` from finalizing the
/// environment after the registering thread exits.
#[test]
fn another_thread_s_registration_refuses_the_finish_until_that_thread_undoes_it() {
    for undo in [false, true] {
        let env = Environment::detached();
        let registrations = env.registrations();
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
        let expected = if undo { Ok(FINISHED.to_vec()) } else { Err(1) };
        assert_eq!(finish(env), expected, "undone: {undo}");
    }
}

/// Each thread makes nine table calls per round: one free-list count, two
/// registrations, two verify lookups, two recheck lookups, and two undos.
#[test]
fn the_table_calls_of_two_threads_at_once_never_overlap() {
    const ROUNDS: u32 = 3;
    let env = Environment::detached();
    let registrations = env.registrations();
    let calls = Arc::new(TableCalls::default());
    let start = Barrier::new(2);
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let arena = new_arena();
                start.wait();
                for _ in 0..ROUNDS {
                    let fake = Fake::iommu();
                    fake.noting(&calls);
                    let mut registration = register(registrations, &arena, &fake).unwrap();
                    registration.map().unwrap();
                    registration.verify().unwrap();
                    registration.recheck().unwrap();
                    registration.unregister(&watchdog()).unwrap();
                }
            });
        }
    });
    assert!(!calls.overlapped.load(Ordering::SeqCst));
    assert_eq!(calls.ran.load(Ordering::SeqCst), 2 * ROUNDS * 9);
    assert_eq!(finish(env), Ok(FINISHED.to_vec()));
}

/// While one thread waits at the first unregister gate, another thread
/// registers and unregisters its own arena.
#[test]
fn a_parked_undo_leaves_the_table_to_another_thread_s_registration() {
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
                    parked.send(()).unwrap();
                    let _ = resumed.recv();
                }
            });
            assert!(undone.is_ok(), "{undone:?}");
        });
        at_gate.recv_timeout(BLOCKED).unwrap();
        scope.spawn(move || {
            let arena = new_arena();
            let registration = register(registrations, &arena, &Fake::iommu()).unwrap();
            registration.unregister(&watchdog()).unwrap();
            done.send(()).unwrap();
        });
        let passed = finished.recv_timeout(BLOCKED).is_ok();
        resume.send(()).unwrap();
        assert!(passed, "a registration waited on the parked undo");
    });
    assert_eq!(finish(env), Ok(FINISHED.to_vec()));
}

#[test]
fn a_failed_cleanup_on_another_thread_stays_counted() {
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
        });
    });
    assert_eq!(finish(env), Err(2));
}
