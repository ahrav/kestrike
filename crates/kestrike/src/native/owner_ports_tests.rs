use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Duration;

use super::burst::Port;
use super::dma::DmaPolicy;
use super::ena::{EnaConfig, EnaPort, Llq, PortClaim, PortError, PortReading};
use super::ena_reset::tests::Card;
use super::ena_tests::restartable;
use super::env::{Environment, Registrations};
use super::pci_tests::Dir;
use super::registration::ArenaRegistration;
use super::registration_tests::{
    Fake, Noted, Recorder, TableCalls, new_arena, ready, undone, watchdog,
};
use crate::bind::Host;
use crate::storage::BufferArena;
use crate::storage::test_platform::TestPlatform;

const IOMMU: DmaPolicy = DmaPolicy {
    allow_no_iommu: false,
};
const ATTACHED: Llq = Llq {
    entry: 128,
    push: 96,
};
const PROBED: &str = "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n";
const ON: u16 = 0x0406;
const OFF: u16 = 0x0402;

#[test]
fn a_stop_and_a_reset_of_one_port_leave_the_other_port_s_function_driver_and_lease_alone() {
    let (env, arenas) = (Environment::detached(), [new_arena(), new_arena()]);
    let [mut first, mut second] = [ready(&env, &arenas[0]), ready(&env, &arenas[1])];
    let dirs = [Dir::new(ON, Some(true)), Dir::new(ON, Some(true))];
    let stops = [Rc::new(Cell::new(0)), Rc::new(Cell::new(0))];
    let supervisor = Arc::new(Recorder::new());
    let counted = |at: usize| {
        let stops = Rc::clone(&stops[at]);
        move |_: &_| {
            stops.set(stops.get() + 1);
            0
        }
    };
    let mut ports = [
        restartable(&dirs[0], &mut first, false, Arc::clone(&supervisor)).driver_stop(counted(0)),
        restartable(&dirs[1], &mut second, false, Arc::clone(&supervisor)).driver_stop(counted(1)),
    ];
    let read = |dirs: &[Dir; 2]| {
        let [one, other] = dirs;
        [
            (one.command(), one.reset_written()),
            (other.command(), other.reset_written()),
        ]
    };
    let untouched = (ON, String::new());

    assert!(Port::stop(&mut ports[0]).is_ok());
    assert_eq!(read(&dirs), [(OFF, String::new()), untouched.clone()]);
    assert_eq!([stops[0].get(), stops[1].get()], [1, 0]);
    assert!(ports[0].is_stopped() && !ports[1].is_stopped());

    assert_eq!(Port::reset(&mut ports[0]), Ok(()));
    assert_eq!(read(&dirs), [(ON, "1".to_owned()), untouched.clone()]);

    assert!(Port::stop(&mut ports[0]).is_ok());
    let proof = ports[0].stop_proof().expect("the second stop proves");
    first.device_stopped(proof).unwrap();
    let _undone = undone(first);
    assert_eq!(read(&dirs), [(OFF, "1".to_owned()), untouched]);
    assert_eq!([stops[0].get(), stops[1].get()], [2, 0]);
    assert!(
        second.unregister(&watchdog()).is_err(),
        "the second port's lease holds its own registration"
    );
    assert_eq!(supervisor.requests(), 0);
}

#[test]
fn a_port_that_stopped_and_shows_no_reset_keeps_its_registration_and_the_other_port_is_shown_quiet()
{
    let (env, arenas) = (Environment::detached(), [new_arena(), new_arena()]);
    let [mut first, mut second] = [ready(&env, &arenas[0]), ready(&env, &arenas[1])];
    let dirs = [Dir::new(ON, Some(true)), Dir::new(ON, Some(true))];
    let supervisor = Arc::new(Recorder::new());
    let stops = Rc::new(Cell::new(0));
    let counted = Rc::clone(&stops);
    let deaf = Rc::new(Card::default());
    deaf.resets.set(false);
    let mut stopped = restartable(&dirs[0], &mut first, false, Arc::clone(&supervisor))
        .driver_stop(move |_| {
            counted.set(counted.get() + 1);
            0
        })
        .device(deaf);
    let mut quiet = restartable(&dirs[1], &mut second, false, Arc::clone(&supervisor))
        .device(Rc::new(Card::default()));

    assert!(Port::stop(&mut stopped).is_err(), "no reset is shown");
    assert_eq!(
        (
            dirs[0].command(),
            stops.get(),
            stopped.stop_proof().is_none()
        ),
        (OFF, 1, true),
        "bus mastering reads clear and the driver stopped, and neither is a proof"
    );
    assert_eq!(supervisor.requests(), 1);
    drop(stopped);
    assert_eq!(
        first.devices(),
        1,
        "the lease stays counted, so its owner ends held"
    );
    assert!(first.unregister(&watchdog()).is_err());

    assert!(Port::stop(&mut quiet).is_ok());
    let proof = quiet.stop_proof().expect("the reset is shown");
    second.device_stopped(proof).unwrap();
    let _undone = undone(second);
}

#[test]
fn a_port_whose_driver_stop_fails_keeps_its_own_registration_and_the_other_port_stops_and_undoes() {
    let (env, arenas) = (Environment::detached(), [new_arena(), new_arena()]);
    let [mut first, mut second] = [ready(&env, &arenas[0]), ready(&env, &arenas[1])];
    let dirs = [Dir::new(ON, Some(true)), Dir::new(ON, Some(true))];
    let supervisor = Arc::new(Recorder::new());
    let mut failing = restartable(&dirs[0], &mut first, false, Arc::clone(&supervisor))
        .driver_stop(|_| -libc::EIO);
    let mut other = restartable(&dirs[1], &mut second, false, Arc::clone(&supervisor));

    assert!(Port::stop(&mut failing).is_err());
    assert_eq!(
        supervisor.requests(),
        1,
        "the failed stop asked containment"
    );
    assert!(failing.stop_proof().is_none());
    assert_eq!(
        dirs[1].command(),
        ON,
        "the other function keeps bus mastering"
    );

    assert!(Port::stop(&mut other).is_ok());
    let proof = other.stop_proof().expect("the other port's stop proves");
    second.device_stopped(proof).unwrap();
    let _undone = undone(second);
    assert_eq!(dirs[1].command(), OFF);
    assert!(
        first.unregister(&watchdog()).is_err(),
        "the failed port's lease holds its own registration"
    );
    assert_eq!(supervisor.requests(), 1);
}

#[test]
fn the_driver_s_stop_its_re_initialization_and_its_close_each_run_with_the_table_locked() {
    let env: &'static Environment = Box::leak(Box::new(Environment::detached()));
    let shared = env.registrations();
    let arena = new_arena();
    let mut registration = ready(env, &arena);
    let dir = Dir::new(ON, Some(true));
    let supervisor = Arc::new(Recorder::new());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let note = |call: &'static str| {
        let seen = Rc::clone(&seen);
        move || seen.borrow_mut().push((call, shared.locked()))
    };
    let (stop, reinitialize, close) = (note("stop"), note("reinitialize"), note("close"));
    let mut port = restartable(&dir, &mut registration, false, Arc::clone(&supervisor))
        .sharing(shared)
        .driver_stop(move |_| {
            stop();
            0
        })
        .reinitializing(ATTACHED, move || {
            reinitialize();
            (0, PROBED.to_owned())
        })
        .driver_close(move || {
            close();
            0
        });

    assert!(Port::stop(&mut port).is_ok());
    assert_eq!(Port::reset(&mut port), Ok(()));
    assert!(
        Port::reinitialize(&mut port).is_err(),
        "no native port stands"
    );
    assert!(Port::stop(&mut port).is_ok());
    let proof = port.stop_proof().expect("the stop proves");
    registration.device_stopped(proof).unwrap();
    let undone = undone(registration);
    assert!(port.close(&undone).is_ok());

    let expected = ["stop", "reinitialize", "stop", "close"].map(|call| (call, true));
    assert_eq!(*seen.borrow(), expected);
    assert!(!shared.locked(), "each call returned the table");
    assert_eq!(supervisor.requests(), 0);
}

fn registered<'a>(
    registrations: &'a Registrations,
    arena: &'a BufferArena<TestPlatform>,
    fake: &Fake,
) -> ArenaRegistration<'a> {
    let hold = arena.hold_registration();
    let registered =
        ArenaRegistration::register_with(registrations, hold, IOMMU, Box::new(fake.clone()));
    let mut registration = registered.unwrap();
    registration.map().unwrap();
    registration.verify().unwrap();
    registration
}

fn a_registration_beside_a_port(shared: bool) {
    const ROUNDS: u32 = 3;
    let envs = [Environment::detached(), Environment::detached()];
    let calls = Arc::new(TableCalls::default());
    let start = Barrier::new(2);
    thread::scope(|scope| {
        let (registrations, start, noted) = (envs[0].registrations(), &start, &calls);
        scope.spawn(move || {
            let arena = new_arena();
            start.wait();
            for _ in 0..ROUNDS {
                let fake = Fake::iommu();
                fake.noting(noted);
                let registration = registered(registrations, &arena, &fake);
                registration.recheck().unwrap();
                registration.unregister(&watchdog()).unwrap();
            }
        });
        let locked = envs[usize::from(!shared)].registrations();
        scope.spawn(move || {
            let arena = new_arena();
            let supervisor = Arc::new(Recorder::new());
            start.wait();
            for _ in 0..ROUNDS {
                let mut registration = registered(registrations, &arena, &Fake::iommu());
                let dir = Dir::new(ON, Some(true));
                let (stopping, reinitializing) = (Arc::clone(noted), Arc::clone(noted));
                let mut port = restartable(&dir, &mut registration, false, Arc::clone(&supervisor))
                    .sharing(locked)
                    .driver_stop(move |_| {
                        drop(Noted::of(Some(Arc::clone(&stopping))));
                        0
                    })
                    .reinitializing(ATTACHED, move || {
                        drop(Noted::of(Some(Arc::clone(&reinitializing))));
                        (-libc::ENODEV, String::new())
                    });
                assert!(Port::stop(&mut port).is_ok());
                assert_eq!(Port::reset(&mut port), Ok(()));
                assert!(Port::reinitialize(&mut port).is_err());
                assert!(Port::stop(&mut port).is_ok());
                let proof = port.stop_proof().expect("the stop proves");
                registration.device_stopped(proof).unwrap();
                registration.unregister(&watchdog()).unwrap();
            }
            assert_eq!(supervisor.requests(), 0);
        });
    });
    let overlapped = calls.overlapped.load(Ordering::SeqCst);
    assert!(
        !overlapped,
        "a port's driver call began inside a table call"
    );
    assert_eq!(calls.ran.load(Ordering::SeqCst), ROUNDS * (9 + 3));
}

#[test]
fn a_port_s_driver_calls_and_another_thread_s_registration_and_undo_never_overlap() {
    a_registration_beside_a_port(true);
}

#[test]
#[should_panic(expected = "a port's driver call began inside a table call")]
fn negative_control_a_port_that_locks_another_environment_s_table_overlaps_a_registration() {
    (0..20).for_each(|_| a_registration_beside_a_port(false));
}

#[test]
fn a_thread_of_a_process_with_no_environment_is_refused_an_lcore_as_einval_and_holds_none() {
    const ID: &str = "native::owner_ports_tests::a_thread_of_a_process_with_no_environment_is_refused_an_lcore_as_einval_and_holds_none";
    crate::exact_child::run(ID, Duration::from_secs(60), || {
        let env = Environment::detached();
        let refused = env.registrations().lcore().map(drop);
        assert_eq!(refused, Err(libc::EINVAL));
        // SAFETY: reads this thread's lcore identity.
        let lcore = unsafe { spdk_sys::spdk_sys_rte_lcore_id() };
        assert_eq!(lcore, u32::MAX, "the refusal left the thread with no lcore");
    });
}

const LOST: &str = "0000:7f:1e.0";
const PROVEN: &str = "0000:7f:1f.0";

#[test]
fn a_port_whose_stop_was_not_proven_keeps_its_address_claimed_behind_its_drop() {
    let (env, arenas) = (Environment::detached(), [new_arena(), new_arena()]);
    let [mut first, mut second] = [ready(&env, &arenas[0]), ready(&env, &arenas[1])];
    let dirs = [Dir::new(ON, Some(true)), Dir::new(ON, Some(true))];
    let supervisor = Arc::new(Recorder::new());
    let mut lost = restartable(&dirs[0], &mut first, false, Arc::clone(&supervisor))
        .claiming(LOST)
        .driver_stop(|_| -libc::EIO);
    let mut proven = restartable(&dirs[1], &mut second, false, supervisor).claiming(PROVEN);
    let taken = [LOST, PROVEN].map(|address| PortClaim::take(address).is_none());
    assert_eq!(taken, [true; 2], "premise: each port holds its address");

    assert!(Port::stop(&mut lost).is_err());
    assert!(Port::stop(&mut proven).is_ok());
    let proof = proven.stop_proof().expect("the stop proves");
    second.device_stopped(proof).unwrap();
    drop((lost, proven));

    assert!(
        PortClaim::take(LOST).is_none(),
        "the function of an unproven stop takes no second port in this process"
    );
    assert!(
        PortClaim::take(PROVEN).is_some(),
        "a proven stop returns its address"
    );
    let _undone = undone(second);
}

#[test]
fn a_port_beside_a_lost_one_starts_nothing_more_by_that_port_s_name_and_its_own_stop_still_proves()
{
    const DEAF: &str = "0000:7c:00.0";
    let (env, spare) = (Environment::detached(), new_arena());
    let arenas = [new_arena(), new_arena()];
    let [mut first, mut second] = [ready(&env, &arenas[0]), ready(&env, &arenas[1])];
    let dirs = [Dir::new(ON, Some(true)), Dir::new(ON, Some(true))];
    let supervisor = Arc::new(Recorder::new());
    let deaf = Rc::new(Card::default());
    deaf.resets.set(false);
    let initialized = Rc::new(Cell::new(0));
    let counted = Rc::clone(&initialized);
    let mut lost = restartable(&dirs[0], &mut first, false, Arc::clone(&supervisor))
        .claiming(DEAF)
        .sharing(env.registrations())
        .device(deaf);
    let mut other = restartable(&dirs[1], &mut second, false, Arc::clone(&supervisor))
        .claiming("0000:7d:00.0")
        .sharing(env.registrations())
        .reinitializing(ATTACHED, move || {
            counted.set(counted.get() + 1);
            (0, PROBED.to_owned())
        });
    assert!(Port::stop(&mut other).is_ok());
    assert_eq!(
        Port::reset(&mut other),
        Ok(()),
        "premise: with no port lost a restart begins"
    );
    assert_eq!(env.registrations().lost_port(), None);

    assert!(Port::stop(&mut lost).is_err());
    assert_eq!(env.registrations().lost_port(), Some(DEAF));
    assert!(Port::reinitialize(&mut other).is_err());
    assert_eq!(other.restart_error(), Some(PortError::LostPort(DEAF)));
    assert_eq!(
        initialized.get(),
        0,
        "the driver takes no memory from the heap"
    );
    assert!(Port::stop(&mut other).is_ok(), "a stop is no start");
    assert!(Port::reset(&mut other).is_err());
    assert_eq!(
        (dirs[1].command(), other.restart_error()),
        (OFF, Some(PortError::LostPort(DEAF))),
        "bus mastering stays off"
    );
    let (mut third, mut read) = (ready(&env, &spare), PortReading::Failed);
    let config = EnaConfig {
        mac: [0; 6],
        rx_buffers: 0,
    };
    let attached = EnaPort::attach(
        &env,
        &mut third,
        &Host::system(),
        "0000:7e:00.0",
        config,
        supervisor,
        &mut read,
    );
    assert_eq!(
        (attached.map(drop), read),
        (Err(PortError::LostPort(DEAF)), PortReading::Failed),
        "a next incarnation attaches no port"
    );
    let proof = other.stop_proof().expect("the stop proves");
    second.device_stopped(proof).unwrap();
    let _undone = undone(second);
}

#[test]
fn an_attach_behind_a_stop_resets_the_function_and_re_initializes_the_driver_ahead_of_its_configuration()
 {
    let env = Environment::detached();
    let absent = PortError::Native("configure", -libc::ENODEV);
    let rows = [
        (OFF, PROBED, vec![(ON, "1".to_owned())], absent, OFF),
        (
            OFF,
            "ENA_DRIVER: another placement\n",
            vec![(ON, "1".to_owned())],
            PortError::Llq,
            OFF,
        ),
        (ON, PROBED, Vec::new(), absent, ON),
    ];
    for (command, log, expected, refused, left) in rows {
        let arena = new_arena();
        let mut registration = ready(&env, &arena);
        let dir = Rc::new(Dir::new(command, Some(true)));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (at, noted) = (Rc::clone(&dir), Rc::clone(&seen));
        let supervisor = Arc::new(Recorder::new());
        let mut port = restartable(&dir, &mut registration, false, supervisor).reinitializing(
            ATTACHED,
            move || {
                noted.borrow_mut().push((at.command(), at.reset_written()));
                (0, log.to_owned())
            },
        );
        assert_eq!(
            port.prepare(),
            Err(refused),
            "premise: no native port stands behind the case"
        );
        assert_eq!(
            *seen.borrow(),
            expected,
            "the driver starts over a function that was reset and may master the bus"
        );
        assert_eq!(dir.command(), left);
    }
}
