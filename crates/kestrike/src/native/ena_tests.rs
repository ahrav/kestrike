use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use spdk_sys as sys;

use super::burst::{Port, PortCounts};
use super::dataplane::{StopFailure, stop_port, stop_port_watched};
use super::dma::DmaPolicy;
use super::ena::{
    CAUSE_TURNS, Cadence, EnaConfig, EnaPort, Llq, Lookup, MTU, PortClaim, PortError, PortReading,
    RESET_CAUSES, Unclosed, Written, all_found, counted, each_found, errno_of, holds_frame, llq,
    named, on_reset, qualify, received, reset_due, resolved, rx_ring_for, uncertain, unkept,
    unmarked, unreset,
};
use super::env::Environment;
use super::mempool::{PacketMempool, Role, entries};
use super::mock;
use super::pci::{Function, Unowned};
use super::pci_tests::Dir;
use super::recovery::RecoveryWatch;
use super::registration::ArenaRegistration;
use super::registration_tests::{Fake, Recorder, new_arena, ready, register, undone, watchdog};
use super::watchdog::{Supervisor, Watchdog};
use crate::bind::Host;
use crate::storage::{Bomb, Dropped, PoolKind};

const IOMMU: DmaPolicy = DmaPolicy {
    allow_no_iommu: false,
};

struct Quiet;

impl Supervisor for Quiet {
    fn contain(&self) {
        panic!("a port without a lease asks for no containment");
    }
}

/// Dropping a port before `start` leaves bus mastering on: nothing of the arena is posted yet, and DPDK enabled bus mastering once at probe. Dropping a port after `start` clears it, since its queues may still name arena memory.
#[test]
fn only_a_started_port_stops_on_drop() {
    const COMMAND: u16 = 0x0406;
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = register(&env, &arena, &Fake::iommu(), IOMMU).unwrap();
    let never_started = Dir::new(COMMAND, None);
    drop(EnaPort::detached(
        Function::file_backed(&never_started.0).unwrap(),
        None,
        registration.id(),
        false,
        std::sync::Arc::new(Quiet),
    ));
    assert_eq!(never_started.command(), COMMAND, "bus mastering stays on");

    let started = Dir::new(COMMAND, Some(false));
    drop(EnaPort::detached(
        Function::file_backed(&started.0).unwrap(),
        Some(ptr::NonNull::dangling()),
        registration.id(),
        false,
        std::sync::Arc::new(Quiet),
    ));
    assert_eq!(started.command(), COMMAND & !0x0004, "bus mastering off");
}

/// What the body of a drop case panics with.
const BODY: &str = "the body's check fails";

/// What [`Panics`] panics with under `None`.
const NOT_CONTAINED: &str = "the supervisor contained nothing";

/// What the driver's stop of a drop case panics with.
const DRIVER: &str = "the driver's stop panics";

/// A supervisor that counts each request to contain and then panics: with [`NOT_CONTAINED`], or, where it holds a record of drops, with a [`Bomb`] over that record, a payload that panics in its own drop.
struct Panics(Recorder, Option<Dropped>);

impl Supervisor for Panics {
    fn contain(&self) {
        self.0.contain();
        match &self.1 {
            Some(dropped) => std::panic::panic_any(Bomb(Arc::clone(dropped))),
            None => std::panic::panic_any(NOT_CONTAINED),
        }
    }
}

/// What a drop case's port left: the words of the panic that left the body, `None` where the body returned or its panic carried another payload; the supervisor's count of requests; whether the port's registration refused its undo; the function's command register; and the port's [`Hold`] on its function.
type Left = (Option<&'static str>, u32, bool, u16, Hold);

/// What a dropped port keeps of its function: whether the port's address stayed claimed, and what a further attach at that address answers, `None` where the port's environment names no lost port and the attach was not asked.
type Hold = (bool, Option<Result<(), PortError>>);

/// What a drop case's port stands over: its function's command register and capability list, as [`Dir::new`] takes them, and its driver's stop, which returns its result or panics.
type Stands = (u16, Option<bool>, fn() -> c_int);

/// Drops a leased port that holds a receive pool, the claim of `address` and its environment's registrations, over `stands` and under `supervisor`: in a body that then panics with [`BODY`] where `unwinds`, and in one that returns otherwise.
fn dropped_unproven(
    (command, capabilities, stop): Stands,
    address: &'static str,
    supervisor: &Arc<Panics>,
    unwinds: bool,
) -> Left {
    let dir = Dir::new(command, capabilities);
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let lease = registration.device_attached();
    let port = EnaPort::detached(
        Function::file_backed(&dir.0).unwrap(),
        Some(ptr::NonNull::dangling()),
        registration.id(),
        false,
        supervisor.clone(),
    )
    .leased(lease)
    .driver_stop(move |_| stop())
    .claiming(address)
    .sharing(env.registrations());
    let ended = catch_unwind(AssertUnwindSafe(move || {
        let _port = port;
        if unwinds {
            std::panic::panic_any(BODY);
        }
    }));
    let words = ended
        .err()
        .and_then(|panic| panic.downcast_ref::<&str>().copied());
    let claimed = PortClaim::take(address).is_none();
    // The attach is asked only where a lost port refuses it ahead of the driver's port lookup.
    let further = env.registrations().lost_port().map(|_| {
        let config = EnaConfig {
            mac: [0; 6],
            rx_buffers: 0,
        };
        let mut read = PortReading::Failed;
        let (host, supervisor) = (Host::system(), supervisor.clone());
        EnaPort::attach(
            &env,
            &mut registration,
            &host,
            address,
            config,
            supervisor,
            &mut read,
        )
        .map(drop)
    });
    let held = registration.unregister(&watchdog()).is_err();
    let hold = (claimed, further);
    (words, supervisor.0.requests(), held, dir.command(), hold)
}

/// A started port dropped on a thread that already unwinds ends each panic of its own stop in its drop, whatever its supervisor and its driver do: the body's panic reaches the body's caller with its own payload, the supervisor was asked once, by the stop where the stop reached its request and by the drop where it did not, the port's lease keeps the registration from its undo, the command register reads as the stop left it, the port's address stays claimed, and a further attach at that address is refused by the lost port's name. Four rows: a function whose command register reads all zeroes, so the clear is refused and the register stays as it read; a function whose clear reads back, `0x0402` behind `0x0406`, and whose driver's stop then fails; the first function under a supervisor whose panic's payload panics in its own drop, a drop that runs once; and the second function under a driver's stop that panics, so the stop ends ahead of its request and the drop asks the supervisor in its place. The rows run in a child of the test executable, which writes each row's name to standard error ahead of the row: a panic that leaves the port's drop on a thread that unwinds aborts the process, and that line then tells which row it was.
///
/// The case rejects a drop that lets its supervisor's panic out on a thread that unwinds, which aborts the child at the first row. The third row rejects a catch that drops the caught payload outside itself, which aborts the child there. The fourth row rejects a catch around the supervisor's request alone, which lets the driver's panic out of the drop and aborts the child there. The counts of requests and the second row's register reject a drop that skips its stop on a thread that unwinds. The fourth row's one request rejects a catch that asks nobody behind a stop that panicked ahead of its request, and the fourth row as a whole rejects a request the drop makes outside a catch, which lets the supervisor's panic out and aborts the child there. The one request of each of the first three rows rejects a drop that asks again behind a stop that asked. The fourth row's hold rejects a catch that leaves the port as the driver's panic left it, with no mark of a loss: that drop returns the address, and the environment names no lost port to refuse a further attach.
#[test]
fn a_supervisor_that_panics_behind_a_body_s_unwind_leaves_the_body_s_panic_to_its_caller() {
    crate::exact_child::run(
        "native::ena_tests::a_supervisor_that_panics_behind_a_body_s_unwind_leaves_the_body_s_panic_to_its_caller",
        Duration::from_secs(60),
        || {
            let refused: Stands = (0, None, || 0);
            let rows: [(&str, &str, Stands, bool, u32, u16); 4] = [
                (
                    "a clear the function refuses",
                    "0000:6a:00.0",
                    refused,
                    false,
                    1,
                    0,
                ),
                (
                    "a driver's stop that fails behind a clear that read back",
                    "0000:6a:00.1",
                    (0x0406, Some(false), || -libc::EIO),
                    false,
                    1,
                    0x0402,
                ),
                (
                    "a clear the function refuses, under a payload that panics in its drop",
                    "0000:6a:00.2",
                    refused,
                    true,
                    1,
                    0,
                ),
                (
                    "a driver's stop that panics behind a clear that read back",
                    "0000:6a:00.3",
                    (0x0406, Some(false), || std::panic::panic_any(DRIVER)),
                    false,
                    1,
                    0x0402,
                ),
            ];
            let left = rows.map(|(row, address, stands, bomb, ..)| {
                eprintln!("row: {row}");
                let dropped = Dropped::default();
                let record = bomb.then(|| Arc::clone(&dropped));
                let supervisor = Arc::new(Panics(Recorder::new(), record));
                let left = dropped_unproven(stands, address, &supervisor, true);
                let drops = dropped.lock().unwrap().clone();
                (row, left, drops)
            });
            let expected = rows.map(|(row, address, _, bomb, requests, register)| {
                let drops = if bomb { vec!["bomb"] } else { Vec::new() };
                let hold = (true, Some(Err(PortError::LostPort(address))));
                (row, (Some(BODY), requests, true, register, hold), drops)
            });
            assert_eq!(
                left, expected,
                "each row's panic, its requests to contain, its held registration, its command \
                 register, its hold on its function and the drops of its supervisor's payload"
            );
        },
    );
}

/// The control of the case above, on a thread that does not unwind: the same port's drop lets its supervisor's panic out to the drop's caller with the supervisor's own payload, behind one request, and the lost port's lease keeps the registration from its undo.
///
/// The case rejects a drop that catches its stop on every thread, which hides a request to contain that failed: the drop then returns.
#[test]
fn a_supervisor_that_panics_outside_an_unwind_leaves_its_own_panic_to_the_drop_s_caller() {
    let supervisor = Arc::new(Panics(Recorder::new(), None));
    let (words, requests, held, register, _) =
        dropped_unproven((0, None, || 0), "0000:6a:00.4", &supervisor, false);
    assert_eq!(
        (words, requests, held, register),
        (Some(NOT_CONTAINED), 1, true, 0)
    );
}

/// A stopped port closes only on the undo proof of the registration that leased it; another registration's proof hands the port back.
#[test]
fn close_requires_the_leasing_registrations_undo_proof() {
    let (env, arena) = (Environment::detached(), new_arena());
    let verified = |registration: &mut ArenaRegistration<'_>| {
        registration.map().unwrap();
        registration.verify().unwrap();
    };
    let mut own = register(&env, &arena, &Fake::iommu(), IOMMU).unwrap();
    let mut other = register(&env, &arena, &Fake::iommu(), IOMMU).unwrap();
    verified(&mut own);
    verified(&mut other);
    let dir = Dir::new(0x0402, None);
    let port = EnaPort::detached(
        Function::file_backed(&dir.0).unwrap(),
        None,
        own.id(),
        true,
        std::sync::Arc::new(Quiet),
    );
    let other_undone = other.unregister(&watchdog()).unwrap();
    let refused = port.close(&other_undone).unwrap_err();
    assert_eq!(refused.error(), PortError::State);
    let Unclosed::Refused(port) = refused else {
        panic!("a refused close hands the port back");
    };
    let own_undone = own.unregister(&watchdog()).unwrap();
    assert!(port.close(&own_undone).is_ok());
}

/// Close requires a successful stop and the port's own registration undo proof. A failed precondition returns the port in [`Unclosed::Refused`] with `PortError::State` before driver dispatch. An admitted close calls the driver once: zero yields `Ok`; any nonzero `status` yields [`Unclosed::Failed`] with `PortError::Native("close", status)`.
#[test]
fn close_returns_its_driver_s_failure() {
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = ready(&env, &arena);
    let id = registration.id();
    let dir = Dir::new(0x0402, Some(false));
    let calls = Rc::new(Cell::new(0_u32));
    let port = |stopped, status: c_int| {
        let function = Function::file_backed(&dir.0).unwrap();
        let calls = Rc::clone(&calls);
        EnaPort::detached(function, None, id, stopped, Arc::new(Quiet)).driver_close(move || {
            calls.set(calls.get() + 1);
            status
        })
    };
    let undone = registration.unregister(&watchdog()).unwrap();
    let failing = [-libc::ENXIO, 1, -1, c_int::MIN, c_int::MAX];
    for (asked, status) in (1..).zip(failing) {
        let failed = port(true, status).close(&undone).unwrap_err();
        assert!(matches!(failed, Unclosed::Failed(_)), "the close failed");
        assert_eq!(failed.error(), PortError::Native("close", status));
        assert_eq!(calls.get(), asked, "an admitted close asks once");
    }
    assert!(port(true, 0).close(&undone).is_ok());
    assert_eq!(calls.get(), 6, "an admitted close asks once");
    let other = ready(&env, &arena).unregister(&watchdog()).unwrap();
    let mut lost = port(false, 1).driver_stop(|_| -libc::EIO);
    Port::stop(&mut lost).expect_err("a failed driver stop proves no stop");
    for (refused, proof) in [
        (port(false, -libc::ENXIO), &undone),
        (lost, &undone),
        (port(true, 1), &other),
    ] {
        let refused = refused.close(proof).unwrap_err();
        assert!(matches!(refused, Unclosed::Refused(_)), "the port is back");
        assert_eq!(refused.error(), PortError::State);
        assert_eq!(calls.get(), 6, "a refused close asks no driver");
    }
}

/// A strong count of 1 for `calls` while `failed` is alive shows that `port.close` released the driver's `Rc`.
#[test]
fn a_failed_driver_close_releases_the_port_s_driver() {
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = ready(&env, &arena);
    let dir = Dir::new(0x0402, None);
    let function = Function::file_backed(&dir.0).unwrap();
    let calls = Rc::new(Cell::new(0_u32));
    let asked = Rc::clone(&calls);
    let port = EnaPort::detached(function, None, registration.id(), true, Arc::new(Quiet))
        .driver_close(move || {
            asked.set(asked.get() + 1);
            -libc::ENXIO
        });
    assert_eq!(Rc::strong_count(&calls), 2, "the port owns its driver");
    let undone = registration.unregister(&watchdog()).unwrap();
    let failed = port.close(&undone).expect_err("the driver's close failed");
    let (asks, owners) = (calls.get(), Rc::strong_count(&calls));
    assert_eq!((asks, owners), (1, 1), "one ask, and the driver released");
    drop(failed);
}

/// The native driver's close returns the native close's own status. A detached port's ID names no port of the native layer, and the pinned ethdev library's source states both returns for such an ID: `rte_eth_dev_callback_unregister` returns `-EINVAL` and `rte_eth_dev_close` returns `-ENODEV`. The case reads the unregistration's return itself, so it fails where the two stop differing. The close then returns a native error that names the step `close` and `-ENODEV`: the close's status, and neither the unregistration's nor zero. No environment starts and no device is reached.
#[test]
fn a_native_close_returns_the_close_s_own_status_and_not_the_unregistration_s() {
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = ready(&env, &arena);
    let dir = Dir::new(0x0402, None);
    let function = Function::file_backed(&dir.0).unwrap();
    let port = EnaPort::detached(function, None, registration.id(), true, Arc::new(Quiet));
    let undone = registration.unregister(&watchdog()).unwrap();
    let reset = sys::rte_eth_event_type_RTE_ETH_EVENT_INTR_RESET;
    // SAFETY: the call checks the port ID ahead of the callback's list and returns for `u16::MAX`, which names no port.
    let unregistered = unsafe {
        sys::rte_eth_dev_callback_unregister(u16::MAX, reset, Some(on_reset), ptr::null_mut())
    };
    assert_eq!(unregistered, -libc::EINVAL, "the unregistration's refusal");
    let refused = port.native_driver().close(&undone);
    let failed = refused.expect_err("the native close refuses the ID");
    assert_eq!(failed.error(), PortError::Native("close", -libc::ENODEV));
}

/// A leased port ahead of its stop: configured, so the public stop stops it.
fn leased_port(
    dir: &Dir,
    registration: &mut ArenaRegistration<'_>,
    supervisor: Arc<Recorder>,
) -> EnaPort<'static> {
    let lease = registration.device_attached();
    EnaPort::detached(
        Function::file_backed(&dir.0).unwrap(),
        None,
        registration.id(),
        false,
        supervisor,
    )
    .leased(lease)
}

#[test]
fn a_stop_proven_within_its_watchdog_certifies() {
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let dir = Dir::new(0x0406, Some(false));
    let supervisor = Arc::new(Recorder::new());
    let mut port = leased_port(&dir, &mut registration, Arc::clone(&supervisor));
    let deadline = Watchdog::arm(Duration::from_secs(60), supervisor.clone()).unwrap();
    let stopped = stop_port_watched(&mut port, &deadline).expect("the stop is proven in time");
    drop(deadline);
    assert_eq!(dir.command(), 0x0402, "the stop cleared bus mastering");
    assert_eq!(supervisor.requests(), 0);
    registration.device_stopped(stopped).unwrap();
    let _undone = undone(registration);
}

#[test]
fn a_stop_returning_after_its_watchdog_expired_is_late() {
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let dir = Dir::new(0x0406, Some(false));
    let supervisor = Arc::new(Recorder::new());
    let mut port = leased_port(&dir, &mut registration, Arc::clone(&supervisor));
    let deadline = Watchdog::arm(Duration::ZERO, supervisor.clone()).unwrap();
    while !deadline.expired() {
        std::thread::yield_now();
    }
    assert_eq!(
        stop_port_watched(&mut port, &deadline).unwrap_err(),
        StopFailure::Late
    );
    drop(deadline);
    assert_eq!(dir.command(), 0x0402, "the driver's stop still ran");
    assert_eq!(supervisor.requests(), 1, "the expiry asked for containment");
    assert!(
        registration.unregister(&watchdog()).is_err(),
        "the withheld proof keeps the registration held"
    );
}

#[test]
fn an_unproven_stop_returns_with_its_lease_and_containment_asked() {
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let dir = Dir::new(0, None);
    let supervisor = Arc::new(Recorder::new());
    let mut port = leased_port(&dir, &mut registration, Arc::clone(&supervisor));
    let deadline = Watchdog::arm(Duration::from_secs(60), Arc::new(Recorder::new())).unwrap();
    assert_eq!(
        stop_port_watched(&mut port, &deadline).unwrap_err(),
        StopFailure::Unproven
    );
    drop(deadline);
    assert!(port.device_lease().is_some(), "the port keeps its lease");
    assert_eq!(
        supervisor.requests(),
        1,
        "the lost port asked for containment"
    );
}

/// `seen` records the PCI command register at each driver-stop call. `leased`
/// and `command` reflect state after both stops. `contained` counts
/// containment requests.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StopOutcome {
    seen: Vec<u16>,
    stops: Vec<bool>,
    proof: bool,
    leased: bool,
    contained: u32,
    command: u16,
}

/// The driver-stop contract for two stops in a row of a configured, leased
/// port: the driver's stop callback runs once and returns `rc`, with bus
/// mastering already clear (command register `0x0402`), and the register
/// still reads `0x0402` after both stops; a nonzero result leaves the lease
/// held, withholds the proof and asks for containment once; zero grants the
/// one proof, which takes the lease.
fn expected(rc: i32) -> StopOutcome {
    StopOutcome {
        seen: vec![0x0402],
        stops: vec![rc == 0, rc == 0],
        proof: rc == 0,
        leased: rc != 0,
        contained: u32::from(rc != 0),
        command: 0x0402,
    }
}

fn stop_twice(first: i32, retry: i32) -> StopOutcome {
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let dir = Dir::new(0x0406, Some(false));
    let supervisor = Arc::new(Recorder::new());
    let lease = registration.device_attached();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let calls = Rc::clone(&seen);
    let mut port = EnaPort::detached(
        Function::file_backed(&dir.0).unwrap(),
        None,
        registration.id(),
        false,
        supervisor.clone(),
    )
    .leased(lease)
    .driver_stop(move |pci| {
        let mut calls = calls.borrow_mut();
        calls.push(pci.command().unwrap());
        if calls.len() == 1 { first } else { retry }
    });
    let first_stop = Port::stop(&mut port).is_ok();
    let contained = supervisor.requests();
    let stops = vec![first_stop, Port::stop(&mut port).is_ok()];
    assert_eq!(
        supervisor.requests(),
        contained,
        "the first stop makes every containment request"
    );
    let proof = port.stop_proof();
    let leased = port.device_lease().is_some();
    let outcome = StopOutcome {
        seen: seen.borrow().clone(),
        stops,
        proof: proof.is_some(),
        leased,
        contained,
        command: dir.command(),
    };
    match proof {
        Some(proof) => {
            assert!(port.stop_proof().is_none(), "a stop grants one proof");
            registration.device_stopped(proof).unwrap();
            let _undone = undone(registration);
        }
        None => {
            assert!(
                port.stop_proof().is_none(),
                "a second request on the lost port finds the proof still withheld"
            );
            assert!(
                registration.unregister(&watchdog()).is_err(),
                "the held lease keeps the registration held"
            );
        }
    }
    outcome
}

#[test]
fn a_failed_driver_stop_keeps_the_lease_withholds_the_proof_and_contains_once() {
    for rc in [-libc::EIO, 1] {
        assert_eq!(stop_twice(rc, rc), expected(rc), "{rc}");
    }
}

#[test]
fn a_lost_port_stays_lost_when_its_driver_would_stop_on_a_retry() {
    assert_eq!(stop_twice(-libc::EIO, 0), expected(-libc::EIO));
}

#[test]
fn a_successful_driver_stop_grants_one_proof_that_takes_the_lease() {
    assert_eq!(stop_twice(0, 0), expected(0));
}

/// A proven stop is not repeated: behind it, `stop_once` makes no access to
/// the function, so a command register that no longer reads back leaves the
/// proof with the port and asks for no containment, and the same holds once
/// the proof was taken. The `repeat` row is the premise: over the same
/// function a second [`Port::stop`] is unproven, loses the proof and asks
/// for containment.
#[test]
fn a_proven_stop_is_not_repeated_over_a_function_that_stopped_reading_back() {
    for repeat in [false, true] {
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0406, Some(false));
        let supervisor = Arc::new(Recorder::new());
        let lease = registration.device_attached();
        let mut port = EnaPort::detached(
            Function::file_backed(&dir.0).unwrap(),
            None,
            registration.id(),
            false,
            supervisor.clone(),
        )
        .leased(lease);
        port.stop_once().expect("the first stop is proven");
        assert_eq!(dir.command(), 0x0402, "the stop cleared bus mastering");
        // An all-zero command register is a read the function refuses.
        std::fs::write(dir.0.join("config"), [0u8; 256]).unwrap();
        let second = if repeat {
            Port::stop(&mut port)
        } else {
            port.stop_once()
        };
        assert_eq!(second.is_ok(), !repeat, "a repeated stop: {repeat}");
        assert_eq!(
            supervisor.requests(),
            u32::from(repeat),
            "a repeated stop: {repeat}"
        );
        match port.stop_proof() {
            Some(proof) => {
                assert!(!repeat, "a repeated stop kept the proof");
                registration.device_stopped(proof).unwrap();
                port.stop_once()
                    .expect("a stopped port whose proof was taken stays as it is");
                assert_eq!(supervisor.requests(), 0, "behind the taken proof");
                let _undone = undone(registration);
            }
            None => {
                assert!(repeat, "the proven stop lost its proof");
                assert!(
                    registration.unregister(&watchdog()).is_err(),
                    "the held lease keeps the registration held"
                );
            }
        }
    }
}

/// The public stop of a port whose stop is already proven gives the proof
/// the port holds and makes no access to its function. Over a command
/// register that no longer reads back, the call returns the proof, asks
/// for no containment and leaves the port stopped; over one that still
/// reads back, with bus mastering clear, no clear is written. Behind the
/// taken proof a further call is unproven, as a proof is given once, and
/// still writes nothing and asks nothing.
///
/// The case rejects a public stop that stops the port again ahead of
/// taking its proof: that stop's read of the register, ahead of its
/// write, is refused in the first row, which loses the port and asks for
/// containment. Its second row rejects a public stop that writes the
/// clear again over a register that takes it, where nothing is lost and
/// the first row's claims cannot see the write.
#[test]
fn the_public_stop_of_a_stopped_port_gives_its_proof_and_writes_no_register() {
    for unreadable in [true, false] {
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0406, Some(false));
        let supervisor = Arc::new(Recorder::new());
        let mut port = leased_port(&dir, &mut registration, Arc::clone(&supervisor));
        Port::stop(&mut port).expect("the premise: the port's stop is proven");
        assert_eq!(dir.command(), 0x0402, "the stop cleared bus mastering");
        let written = Arc::new(AtomicBool::new(false));
        if unreadable {
            // An all-zero command register is a read the function refuses.
            std::fs::write(dir.0.join("config"), [0u8; 256]).unwrap();
        } else {
            // The register still reads back, so a further clear would be proven: its write runs this, armed behind the first stop's own clear.
            let written = Arc::clone(&written);
            port.stall_before_proof(move || written.store(true, Ordering::SeqCst));
        }
        let proof = stop_port(&mut port).expect("a stopped port gives its proof");
        assert_eq!(supervisor.requests(), 0, "no containment is asked");
        assert!(port.is_stopped(), "the port stays stopped");
        registration.device_stopped(proof).unwrap();
        assert!(stop_port(&mut port).is_err(), "a proof is given once");
        assert_eq!(supervisor.requests(), 0, "behind the taken proof");
        assert!(port.is_stopped(), "the port stays stopped");
        let written = written.load(Ordering::SeqCst);
        assert!(!written, "a stopped port's clear was written again");
        let _undone = undone(registration);
    }
}

/// When every probe report specifies low-latency placement and the same entry size, `llq` sets `push` to `entry` minus two descriptors (32 bytes). A descriptor fallback changes the prefix, so `llq` returns `None`.
#[test]
fn llq_placement_is_read_from_probe_reports_that_agree() {
    let probe = "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n";
    let attached = Some(Llq {
        entry: 128,
        push: 96,
    });
    assert_eq!(llq(probe), attached);
    let large = probe.replace("128B", "256B");
    assert_eq!(
        llq(&large),
        Some(Llq {
            entry: 256,
            push: 224
        })
    );
    assert_eq!(llq("Placement policy: Regular\n"), None);
    assert_eq!(llq("Placement policy: Low latency\n"), None);
    assert_eq!(llq(&format!("{probe}{probe}")), attached, "two functions");
    assert_eq!(llq(&format!("{probe}{probe}{probe}")), attached);
    assert_eq!(llq(&format!("{probe}{large}")), None, "two sizes");
    let regular = probe.replace("Low latency", "Regular");
    assert_eq!(llq(&format!("{probe}{regular}")), None);
    let bare = format!("{probe}Placement policy: Low latency\n");
    assert_eq!(llq(&bare), None, "a report with no entry size");
    assert_eq!(llq(""), None);
    let fallback = format!(
        "[ENA_COM: ena_com_config_llq_info]Default llq num descs before header is not supported, performing fallback, default: 0x2, supported: 0x1, used: 0x1\n{probe}"
    );
    assert_eq!(llq(&fallback), None, "a fallback changes the prefix");
}

/// The reading of the placements reads a probe report that matches its port's placement with the allocator refusing, and asks it for nothing. A port's re-initialization reads its log here with the function's bus mastering back on, and a restart goes on only where the reading gives the placement the port was attached with, so a reading that answered a refused allocation as a report with no placement would end a restart that matches. Each row is a report of one function, written out by hand, with the placement it states: an entry of 128 bytes and the 96 it leaves behind two descriptors of 16 bytes, and an entry of 256 bytes and its 224. For each, the thread's next request of the allocator is set to be refused, the reading gives the stated placement, and the thread made no allocation call and met no refusal.
///
/// The case rejects a reading that collects the report's entries by a growth that may fail and answers no placement where it is refused.
#[cfg(debug_assertions)]
#[test]
fn llq_placement_is_read_with_the_allocator_refusing_and_nothing_asked_of_it() {
    use crate::instrument::{allocations, refusals, refuse_next};
    let rows = [
        (
            "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n",
            Llq {
                entry: 128,
                push: 96,
            },
        ),
        (
            "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 256B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n",
            Llq {
                entry: 256,
                push: 224,
            },
        ),
    ];
    for (report, stated) in rows {
        let (calls, fired) = (allocations(), refusals());
        refuse_next();
        let read = llq(report);
        // The reading of the count lifts a refusal that no request met.
        let fired = refusals() - fired;
        let calls = allocations() - calls;
        assert_eq!(read, Some(stated), "{report:?}");
        assert_eq!(
            (calls, fired),
            (0, 0),
            "{report:?}: the reading's requests of the allocator"
        );
    }
}

/// The receive ring is the largest power of two at most half the pool, capped at the device's maximum.
#[test]
fn the_receive_ring_is_half_the_pool_rounded_down() {
    assert_eq!(rx_ring_for(4096, 8192), 2048);
    assert_eq!(rx_ring_for(3000, 8192), 1024);
    assert_eq!(rx_ring_for(1 << 20, 8192), 8192);
    assert_eq!(rx_ring_for(1, 8192), 0);
}

/// The reset callback raises exactly its argument's flag and reports success.
#[test]
fn the_reset_callback_raises_its_flag() {
    let flag = AtomicBool::new(false);
    // SAFETY: the argument is a live flag, as registration passes the port's leaked one.
    let rc = unsafe {
        on_reset(
            0,
            sys::rte_eth_event_type_RTE_ETH_EVENT_INTR_RESET,
            ptr::from_ref(&flag).cast_mut().cast(),
            ptr::null_mut(),
        )
    };
    assert_eq!(rc, 0);
    assert!(flag.load(Ordering::Acquire));
}

fn capable() -> sys::rte_eth_dev_info {
    // SAFETY: the info structure is plain data; all zeroes is a valid value.
    let mut info: sys::rte_eth_dev_info = unsafe { std::mem::zeroed() };
    info.rx_offload_capa = u64::MAX;
    info.tx_offload_capa = u64::MAX;
    info.max_mtu = 9216;
    info.tx_desc_lim.nb_seg_max = 4;
    info
}

/// Qualification refuses, in order, another driver or MAC, each missing offload, an MTU below 9001, and a scatter list too short for a three-segment chain; four entries, one more than the chain, pass.
#[test]
fn qualification_refuses_each_missing_capability() {
    const MAC: [u8; 6] = [2, 0, 0, 0, 0, 9];
    assert_eq!(qualify(&capable(), c"net_ena", MAC, MAC), Ok(()));
    assert_eq!(
        qualify(&capable(), c"net_ixgbe", MAC, MAC),
        Err(PortError::Identity)
    );
    assert_eq!(
        qualify(&capable(), c"net_ena", [2, 0, 0, 0, 0, 8], MAC),
        Err(PortError::Identity)
    );
    let rx = [
        sys::RTE_ETH_RX_OFFLOAD_IPV4_CKSUM,
        sys::RTE_ETH_RX_OFFLOAD_UDP_CKSUM,
    ];
    let tx = [
        sys::RTE_ETH_TX_OFFLOAD_IPV4_CKSUM,
        sys::RTE_ETH_TX_OFFLOAD_UDP_CKSUM,
        sys::RTE_ETH_TX_OFFLOAD_MULTI_SEGS,
    ];
    for bit in rx {
        let mut info = capable();
        info.rx_offload_capa &= !u64::from(bit);
        assert_eq!(
            qualify(&info, c"net_ena", MAC, MAC),
            Err(PortError::Capability("offloads"))
        );
    }
    for bit in tx {
        let mut info = capable();
        info.tx_offload_capa &= !u64::from(bit);
        assert_eq!(
            qualify(&info, c"net_ena", MAC, MAC),
            Err(PortError::Capability("offloads"))
        );
    }
    let mut info = capable();
    info.max_mtu = 9000;
    assert_eq!(
        qualify(&info, c"net_ena", MAC, MAC),
        Err(PortError::Capability("mtu"))
    );
    let mut info = capable();
    info.tx_desc_lim.nb_seg_max = 3;
    assert_eq!(
        qualify(&info, c"net_ena", MAC, MAC),
        Err(PortError::Capability("segments"))
    );
}

/// A reset is due when announced, when any one reset-cause counter rose alone, or when the counters are unreadable, and not otherwise.
#[test]
fn every_reset_cause_counter_makes_a_reset_due() {
    let seen = [5; 6];
    assert!(!reset_due(false, Some(&seen), &seen));
    assert!(reset_due(true, Some(&seen), &seen));
    assert!(reset_due(false, None, &seen));
    for at in 0..6 {
        let mut now = seen;
        now[at] += 1;
        assert!(reset_due(false, Some(&now), &seen), "counter {at}");
    }
}

/// `EnaPort` runs timers and reads reset-cause counters on the first turn after a start and every `CAUSE_TURNS` turns thereafter.
#[test]
fn the_reset_causes_are_read_once_every_cause_turns() {
    let mut cadence = Cadence::START;
    let reads: Vec<u32> = (0..3 * CAUSE_TURNS)
        .filter(|_| cadence.check_due())
        .collect();
    assert_eq!(reads, [0, CAUSE_TURNS, 2 * CAUSE_TURNS]);
}

/// A receive fault holds every later receive burst until the next service turn, which checks the reset causes at once; that check releases receives and restarts the `CAUSE_TURNS` countdown.
#[test]
fn a_receive_fault_holds_receives_until_the_next_check() {
    let mut cadence = Cadence::START;
    assert!(
        cadence.receives(),
        "a started port receives before its first check"
    );
    assert!(cadence.check_due());
    for _ in 0..CAUSE_TURNS / 2 {
        assert!(!cadence.check_due());
    }
    cadence.fault();
    assert!(
        !cadence.receives(),
        "the burst after a fault returns nothing"
    );
    assert!(cadence.check_due(), "the service turn after a fault checks");
    assert!(cadence.receives(), "the check releases receives");
    let reads: Vec<u32> = (0..2 * CAUSE_TURNS)
        .filter(|_| cadence.check_due())
        .collect();
    assert_eq!(
        reads,
        [CAUSE_TURNS - 1, 2 * CAUSE_TURNS - 1],
        "the countdown restarts from the check"
    );
}

/// Service's receive-only read takes every cause after the first two, so the transmit causes come first and every later cause is a receive cause.
#[test]
fn the_two_transmit_reset_causes_lead_the_receive_causes() {
    let names: Vec<&str> = RESET_CAUSES.iter().map(|c| c.to_str().unwrap()).collect();
    assert!(
        names[..2].iter().all(|n| n.starts_with("tx_q0_")),
        "{names:?}"
    );
    assert!(
        names[2..].iter().all(|n| n.starts_with("rx_q0_")),
        "{names:?}"
    );
}

/// A short burst is uncertain only when the preparation error counter rose or the counters are unreadable; another counter's rise is certain, and a full burst is certain without reading the counters.
#[test]
fn only_a_preparation_error_makes_a_short_burst_uncertain() {
    let seen = [5; 6];
    let mut prepare = seen;
    prepare[0] += 1;
    let mut other = seen;
    other[1] += 1;
    assert!(uncertain(true, || Some(prepare), &seen));
    assert!(uncertain(true, || None, &seen));
    assert!(!uncertain(true, || Some(other), &seen));
    assert!(!uncertain(true, || Some(seen), &seen));
    assert!(!uncertain(
        false,
        || unreachable!("a full burst reads no counters"),
        &seen
    ));
}

/// A read by ID gives its values only where the driver counts every statistic asked for as read. Behind a statistics command that failed, the ENA driver of a native install built from the patches of `crates/spdk-sys/native/patches/` returns the command's error, a negative number, and writes no allowance counter; the driver of an install without the eighth of them, which the build links as well, answers a count of zero. A count of zero or one short leaves a value unwritten that the count does not name, a count above the five says the table was too small and holds no valid entry, and a negative return is the read's error: none of them is a reading, whatever the read wrote.
#[test]
fn a_read_by_id_gives_its_values_only_where_the_driver_counts_every_one() {
    let wrote = |count: c_int| {
        move |values: &mut [u64; 5]| {
            *values = [11, 12, 13, 14, 15];
            count
        }
    };
    assert_eq!(
        counted(|_: &mut [u64; 5]| -libc::ETIME),
        None,
        "a failed fetch: the command's error and no allowance written"
    );
    assert_eq!(counted(wrote(0)), None, "none counted");
    assert_eq!(counted(wrote(4)), None, "one of the five not counted");
    assert_eq!(counted(wrote(6)), None, "a count above the five asked for");
    assert_eq!(counted(wrote(-libc::EAGAIN)), None, "an error number");
    assert_eq!(counted(wrote(5)), Some([11, 12, 13, 14, 15]));
}

/// Over a linked ENA driver without the statistics mark a start's line names the mark, what the driver predates and the install script's build. The line is a notice and speaks of no counter: the port reads its allowance counters over every driver the build links. Over a driver with the mark there is no line. A line that said the port reads no allowance counter, or stood over a driver that defines the mark, fails here. That the port's three reads of a metric, `EnaPort::allowances`, the read of the five behind `Port::counts` and `Port::egress_read`, ask no mark is held by reading them: a port with no device reads none whatever they ask.
#[test]
fn a_start_s_line_names_the_statistics_mark_only_over_a_driver_without_it() {
    assert_eq!(
        unmarked(false, "the_mark").as_deref(),
        Some(
            "the linked ENA driver lacks the_mark: it predates the repair of its statistics reads; build the native install again with crates/spdk-sys/native/install.sh build and link it\n"
        )
    );
    assert_eq!(unmarked(true, "the_mark"), None);
}

/// Over a linked ENA driver without the probe's mark a start's line names the mark, what such a driver's failed probe may do and the install script's build. Over a driver with the mark there is no line. A line that spoke of the statistics reads, or stood over a driver that defines the mark, fails here.
#[test]
fn a_start_s_line_names_the_probe_s_mark_only_over_a_driver_without_it() {
    assert_eq!(
        unreset(false, "the_mark").as_deref(),
        Some(
            "the linked ENA driver lacks the_mark: it predates the repair of its probe, which on a failure may free memory the device still holds; build the native install again with crates/spdk-sys/native/install.sh build and link it\n"
        )
    );
    assert_eq!(unreset(true, "the_mark"), None);
}

/// `unkept` returns a rebuild-and-relink notice only for linked ENA drivers that predate the failed-start repair.
#[test]
fn a_start_s_line_names_the_start_s_mark_only_over_a_driver_without_it() {
    assert_eq!(
        unkept(false, "the_mark").as_deref(),
        Some(
            "the linked ENA driver lacks the_mark: it predates the repair of its start and its stop, which may free queue memory the device still holds; build the native install again with crates/spdk-sys/native/install.sh build and link it\n"
        )
    );
    assert_eq!(unkept(true, "the_mark"), None);
}

/// Transmit queue 0 exists from start to stop. `tx_cleanup` returns zero locally for configured and stopped ports; `rte_eth_tx_done_cleanup` returns `-ENODEV` for the detached port ID.
#[test]
fn a_configured_or_stopped_port_answers_a_transmit_cleanup_with_zero() {
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = register(&env, &arena, &Fake::iommu(), IOMMU).unwrap();
    let budget = NonZeroU32::new(1).unwrap();
    // SAFETY: the call checks the port id first and returns for `u16::MAX`, which names no port.
    let refusal = unsafe { sys::rte_eth_tx_done_cleanup(u16::MAX, 0, budget.get()) };
    assert_eq!(
        refusal,
        -libc::ENODEV,
        "the driver call refuses a detached port's id"
    );
    for (state, stopped) in [("configured", false), ("stopped", true)] {
        let dir = Dir::new(0x0402, None);
        let mut port = EnaPort::detached(
            Function::file_backed(&dir.0).unwrap(),
            None,
            registration.id(),
            stopped,
            Arc::new(Quiet),
        );
        assert_eq!(port.tx_cleanup(budget), 0, "a {state} port");
    }
}

/// An existing claim makes `attach` return `State` before the port lookup would return `Identity` for this BDF. The attach hands out what its own reading of the port shows: no port where the lookup finds none, and nothing where it refused ahead of its reading.
#[test]
fn attach_refuses_an_address_a_live_port_holds() {
    // Concurrent tests must leave this BDF free so a competing claim cannot mask the expected `Identity` error.
    const BDF: &str = "0000:7f:1f.7";
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = register(&env, &arena, &Fake::iommu(), IOMMU).unwrap();
    let host = Host::system();
    let config = EnaConfig {
        mac: [0; 6],
        rx_buffers: 0,
    };
    let mut attach = |read: &mut PortReading| {
        let quiet = Arc::new(Quiet);
        EnaPort::attach(&env, &mut registration, &host, BDF, config, quiet, read).map(drop)
    };
    let mut read = PortReading::Failed;
    assert_eq!(
        attach(&mut read),
        Err(PortError::Identity),
        "the lookup finds no port"
    );
    assert_eq!(
        read,
        PortReading::Absent,
        "a lookup that finds no port reads as no port at the address"
    );
    assert_eq!(
        attach(&mut read),
        Err(PortError::Identity),
        "a failed attach ends its claim"
    );
    let held = PortClaim::take(BDF).expect("the address is free");
    let mut unread = PortReading::Failed;
    assert_eq!(
        attach(&mut unread),
        Err(PortError::State),
        "a claimed address is refused"
    );
    assert_eq!(
        unread,
        PortReading::Failed,
        "a refusal ahead of the reading leaves the reading as it stood"
    );
    assert!(
        PortClaim::take(BDF).is_none(),
        "the refusal leaves the claim with its holder"
    );
    drop(held);
    assert_eq!(
        attach(&mut read),
        Err(PortError::Identity),
        "a dropped claim frees the address"
    );
}

/// A reading of the port at an address asks the allocator for nothing, whatever it shows. A start makes it behind its bus probe, ahead of the asking it owes its network function, where an allocation that fails ends the process with nothing asked. Over the linked library with no environment initialized, an address that no port bears reads as no port there, and so do an address that is longer than a port's name and one that is no C string. A port that stands reads with its driver's name, which the reading holds by reference to the driver's own static string, and its MAC.
///
/// The case rejects a reading that forms the address's C string on the heap, and one that keeps a copy of the driver's name.
#[test]
fn a_reading_of_a_port_asks_the_allocator_for_nothing() {
    // No port of this process bears the address.
    const BDF: &str = "0000:7f:1f.6";
    const MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];
    let env = Environment::detached();
    let long = "0".repeat(64);
    let asked = crate::instrument::allocations();
    let absent = [BDF, long.as_str(), "0000:7f\0:1f.6"].map(|bdf| EnaPort::read(&env, bdf));
    // SAFETY: all zeroes is the info record's empty form.
    let mut info: sys::rte_eth_dev_info = unsafe { std::mem::zeroed() };
    info.driver_name = c"net_ena".as_ptr();
    // SAFETY: the record's name points at a literal of this executable, which stands for the process's life, as the name does that a successful info call leaves.
    let name = unsafe { named(&info) };
    let standing = PortReading::of(&Ok((0, info, name, MAC)));
    let asked = crate::instrument::allocations() - asked;
    let none = [
        PortReading::Absent,
        PortReading::Absent,
        PortReading::Absent,
    ];
    assert_eq!(absent, none, "no port bears any of the three");
    assert_eq!(standing, PortReading::Port(c"net_ena", MAC));
    assert_eq!(asked, 0, "the readings ask the allocator for nothing");
}

/// A reading holds the name its port's record holds, and no other: the record of a port that another driver serves, with the recorded MAC, reads as that driver's port, which shows a start no control of the function, so the start writes nothing to it. The record's name goes through the conversion a port's read makes where its info call returned, here over a record whose name is a literal of the case's own.
///
/// The case rejects a conversion that names the ENA's driver for every record: the reading would show control of a function another driver serves, and the start's clear would be written to it.
#[test]
fn a_record_of_another_driver_with_the_recorded_mac_reads_as_that_driver_s_port() {
    const MAC: [u8; 6] = [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55];
    // SAFETY: all zeroes is the info record's empty form.
    let mut info: sys::rte_eth_dev_info = unsafe { std::mem::zeroed() };
    info.driver_name = c"net_virtio".as_ptr();
    // SAFETY: the record's name points at a literal of this executable, which stands for the process's life, as the name does that a successful info call leaves.
    let name = unsafe { named(&info) };
    let reading = PortReading::of(&Ok((0, info, name, MAC)));
    assert_eq!(reading, PortReading::Port(c"net_virtio", MAC));
    assert!(
        !super::dataplane::controls(&reading),
        "another driver's port shows no control"
    );
    let own = PortReading::Port(c"net_ena", MAC);
    assert!(
        super::dataplane::controls(&own),
        "the control: the ENA driver's port shows it"
    );
}

/// The line of a clear that failed shows an error of the operating system as its kind and its code, and asks the allocator for nothing to form it: the clear left the function in reach of memory, and the line stands ahead of the containment. The expected text is the kind's own words for `EIO`, in small letters where the operating system's text opens with a capital, with the number behind them. An error that is a kind alone reads as the standard library shows it.
///
/// The case rejects the standard library's own text of the error in that line, which is an owned string: its premise shows that text asking the allocator.
#[test]
fn an_error_of_the_operating_system_is_shown_with_nothing_asked_of_the_allocator() {
    use std::io::Write;
    let error = std::io::Error::from_raw_os_error(libc::EIO);
    let mut frame = [0u8; 64];
    let mut rest = &mut frame[..];
    let asked = crate::instrument::allocations();
    write!(rest, "{}", Unowned(&error)).unwrap();
    let asked = crate::instrument::allocations() - asked;
    let held = 64 - rest.len();
    assert_eq!(
        std::str::from_utf8(&frame[..held]),
        Ok("input/output error (os error 5)")
    );
    assert_eq!(asked, 0, "the error's text asks the allocator for nothing");
    let mut rest = &mut frame[..];
    let asked = crate::instrument::allocations();
    write!(rest, "{error}").unwrap();
    assert!(
        crate::instrument::allocations() > asked,
        "the premise: the standard library's text of the same error asks the allocator"
    );
    let kind = std::io::Error::from(std::io::ErrorKind::InvalidData);
    assert_eq!(Unowned(&kind).to_string(), "invalid data");
}

/// A failed restart reports the native step's error number, `EIO` for the function's configuration space, `ENOTSUP` for a lost low-latency placement, `ENODATA` for missing counters, and `EINVAL` otherwise.
#[test]
fn restart_errors_map_to_error_numbers() {
    assert_eq!(
        errno_of(PortError::Native("start", -libc::EBUSY)),
        libc::EBUSY
    );
    assert_eq!(errno_of(PortError::Native("start", i32::MIN)), libc::EIO);
    assert_eq!(
        errno_of(PortError::Pci(std::io::ErrorKind::InvalidData)),
        libc::EIO
    );
    assert_eq!(errno_of(PortError::Llq), libc::ENOTSUP);
    assert_eq!(errno_of(PortError::Counters), libc::ENODATA);
    assert_eq!(errno_of(PortError::State), libc::EINVAL);
}

/// A synthetic packet address, used only for identity comparisons.
fn packet(at: usize) -> *mut sys::rte_mbuf {
    ptr::without_provenance_mut(0x1000 + at * 0x100)
}

fn driver(wrote: usize, returns: usize) -> impl FnOnce(&mut [*mut sys::rte_mbuf]) -> usize {
    move |slots| {
        for (at, slot) in slots[..wrote].iter_mut().enumerate() {
            *slot = packet(at);
        }
        returns
    }
}

#[test]
fn a_receive_burst_keeps_every_written_packet_and_flags_an_undercounted_return() {
    for (wrote, returns) in [(3, 0), (3, 1), (3, 3), (0, 0), (8, 8)] {
        let mut out = [ptr::without_provenance_mut(0xdead_0000); 8];
        let written = received(&mut out, driver(wrote, returns));
        assert_eq!(
            written,
            Written {
                count: wrote,
                uncommitted: returns < wrote,
            },
            "wrote {wrote}, returned {returns}"
        );
        assert!(
            out[..written.count]
                .iter()
                .enumerate()
                .all(|(at, &p)| p == packet(at)),
            "{out:?}"
        );
    }
}

/// A detached port over `dir`, leased from `registration`, holding a receive pool as `start` leaves it, stopped when `stopped`, whose driver stop returns zero.
pub(super) fn restartable(
    dir: &Dir,
    registration: &mut ArenaRegistration<'_>,
    stopped: bool,
    supervisor: Arc<Recorder>,
) -> EnaPort<'static> {
    let lease = registration.device_attached();
    EnaPort::detached(
        Function::file_backed(&dir.0).unwrap(),
        Some(ptr::NonNull::dangling()),
        registration.id(),
        stopped,
        supervisor,
    )
    .leased(lease)
}

/// What a refused or completed restart step leaves behind: its result, the restart error it recorded, the command register, and what the function's reset control holds.
#[derive(Debug, PartialEq, Eq)]
struct Step {
    result: Result<(), i32>,
    error: Option<PortError>,
    command: u16,
    reset: String,
}

fn reset_step(port: &mut EnaPort<'_>, dir: &Dir) -> Step {
    let result = Port::reset(port);
    Step {
        result,
        error: port.restart_error(),
        command: dir.command(),
        reset: dir.reset_written(),
    }
}

/// What re-initialization leaves on a reset port attached with a 128-byte low-latency entry when the driver's probe logs `log`: the step's result, the restart error it recorded, and the result of the start that follows.
fn reinitialized_over(log: &str) -> (Result<(), i32>, Option<PortError>, Result<(), i32>) {
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let dir = Dir::new(0x0402, Some(true));
    let supervisor = Arc::new(Recorder::new());
    let attached = Llq {
        entry: 128,
        push: 96,
    };
    let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor))
        .driver_reset(attached, 0, log);
    assert_eq!(Port::reset(&mut port), Ok(()));
    let step = Port::reinitialize(&mut port);
    let error = port.restart_error();
    let start = Port::start(&mut port);
    assert!(Port::stop(&mut port).is_ok());
    let proof = port.stop_proof().expect("the stop proves again");
    registration.device_stopped(proof).unwrap();
    let _undone = undone(registration);
    assert_eq!(supervisor.requests(), 0);
    (step, error, start)
}

/// A port that was lent no writer echoes the log of its re-initialization, to standard error in a process that started no environment, and acts on the reset's result, so a standard error that refuses every write changes nothing else: the step returns as it does with a writable one, recording the configure failure of a detached port. Runs in a child of the test executable that starts no environment, whose descriptor 2 the echo writes; the child points it at `/dev/full` for the step and first checks that a write there fails.
#[test]
fn reinitialization_returns_its_result_when_standard_error_cannot_be_written() {
    crate::exact_child::run(
        "native::ena_tests::reinitialization_returns_its_result_when_standard_error_cannot_be_written",
        Duration::from_secs(60),
        || {
            let probe = "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n";
            // SAFETY: plain descriptor calls on this child's own table; descriptor 2 is restored below.
            let saved = unsafe {
                let saved = libc::dup(2);
                let full = libc::open(c"/dev/full".as_ptr(), libc::O_WRONLY);
                assert!(saved >= 0 && full >= 0);
                assert_eq!(libc::dup2(full, 2), 2);
                libc::close(full);
                saved
            };
            // SAFETY: writes one byte from a live buffer to this child's descriptor 2.
            let refused = unsafe { libc::write(2, c"x".as_ptr().cast(), 1) };
            let outcome = std::panic::catch_unwind(|| reinitialized_over(probe));
            // SAFETY: as for the swap above.
            unsafe {
                assert_eq!(libc::dup2(saved, 2), 2);
                libc::close(saved);
            }
            assert_eq!(refused, -1, "standard error took a write");
            let (step, error, start) = outcome.expect("the step returned");
            assert!(
                matches!(error, Some(PortError::Native("configure", _))),
                "{error:?}"
            );
            assert!(step.is_err());
            assert_eq!(start, Err(libc::EINVAL), "a port not configured");
        },
    );
}

/// The probe report of a driver that names a 128-byte low-latency entry, and one that names 256 bytes.
const PROBED: [&str; 2] = [
    "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 128B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n",
    "ENA_DRIVER: eth_ena_dev_init(): LLQ entry size 256B\nENA_DRIVER: eth_ena_dev_init(): Placement policy: Low latency\n",
];

/// DPDK's line for a call on a port ID that names no device, as the pinned `rte_ethdev.h` logs it for the detached port's ID.
const NO_PORT: &str = "ETHDEV: Invalid port_id=65535\n";

/// A port's re-initialization runs on the polling thread under the recovery's watch. With the error stream full it returns inside that watch, here one of thirty seconds that no supervisor is asked under, and inside half the time the native log's one wait takes at the most, which stands nowhere on this path; and it still reads the low-latency line from the captured report: the port attached with a 128-byte entry passes the placement check and fails at the detached port's configure, and the same port over a report of 256 bytes is refused `Llq`. The reader of the error stream then gets, behind the fill, each report's lines and DPDK's own line of the refused configure, in the order the step produced them. Runs in a child of the test executable, whose start set up what a start sets up for the native log.
#[test]
fn a_re_initialization_on_a_full_error_stream_returns_inside_its_watch_and_reads_its_placement() {
    use super::log_tests::{CHILD, Unread, refused_start};
    crate::exact_child::run(
        "native::ena_tests::a_re_initialization_on_a_full_error_stream_returns_inside_its_watch_and_reads_its_placement",
        CHILD,
        || {
            let mut error = Unread::standard_error();
            refused_start();
            let full = error.filled_behind(2);
            let supervisor = Arc::new(Recorder::new());
            let mut watch = RecoveryWatch::new(Duration::from_secs(30), supervisor.clone());
            assert!(watch.arm(), "premise: the watch arms");
            let began = std::time::Instant::now();
            let (step, attached, start) = reinitialized_over(PROBED[0]);
            let (_, other, _) = reinitialized_over(PROBED[1]);
            let took = began.elapsed();
            let expired = watch.disarm();
            error.restored();
            assert!(!expired, "the watch expired");
            let half = super::log::LAST_LINES / 2;
            assert!(took < half, "the two re-initializations took {took:?}");
            assert_eq!(supervisor.requests(), 0);
            assert!(
                matches!(attached, Some(PortError::Native("configure", _))),
                "{attached:?}"
            );
            assert!(step.is_err());
            assert_eq!(start, Err(libc::EINVAL), "a port not configured");
            assert_eq!(other, Some(PortError::Llq));
            let expected = format!("{}{NO_PORT}{}", PROBED[0], PROBED[1]);
            let read = error.read_behind(full, |text| text.len() >= expected.len());
            assert_eq!(read, expected);
        },
    );
}

/// A stopped, leased port whose registration then fails its recheck refuses the restart's reset `NotReady`, with no reset written and bus mastering off, since from the reset on the device may reach arena memory the registration no longer vouches for. The same port over a registration that stays ready is admitted.
#[test]
fn a_restart_reset_refuses_while_the_registration_is_not_ready() {
    let (env, arena) = (Environment::detached(), new_arena());
    let supervisor = Arc::new(Recorder::new());

    let (mut registration, stale) = super::registration_tests::ready_until_stale(&env, &arena);
    let dir = Dir::new(0x0402, Some(true));
    let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor));
    stale();
    assert!(registration.recheck().is_err());
    assert!(!registration.is_ready());
    assert_eq!(
        reset_step(&mut port, &dir),
        Step {
            result: Err(libc::EINVAL),
            error: Some(PortError::NotReady),
            command: 0x0402,
            reset: String::new(),
        },
        "unverified registration"
    );

    let (mut registration, _stale) = super::registration_tests::ready_until_stale(&env, &arena);
    let dir = Dir::new(0x0402, Some(true));
    let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor));
    assert!(registration.recheck().is_ok());
    assert_eq!(
        reset_step(&mut port, &dir),
        Step {
            result: Ok(()),
            error: None,
            command: 0x0406,
            reset: "1".into(),
        },
        "ready registration"
    );
}

/// The attach-time start runs only on a port no restart step has touched. A function reset that fails, here on a function with no function-level reset, leaves the port needing a fresh stop proof, so the attach-time start refuses it `State` as it refuses the stopped port, with bus mastering left off: it would otherwise set up the queues and start a driver over a function that was not reset.
#[test]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
fn a_failed_function_reset_refuses_the_attach_time_start() {
    let env = Environment::detached();
    let arena = super::mock::arena();
    let supervisor = Arc::new(Recorder::new());
    let mut registration = ready(&env, arena);
    let dir = Dir::new(0x0402, Some(false));
    let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor));
    let device = port.device_lease().unwrap().device();
    let receive = super::mock::mempool(arena, PoolKind::PacketReceive, device);

    assert_eq!(
        port.start(&receive, &registration),
        Err(PortError::State),
        "control: stopped"
    );
    assert_eq!(Port::reset(&mut port), Err(libc::EIO), "no function reset");
    assert_eq!(
        port.start(&receive, &registration),
        Err(PortError::State),
        "after a refused function reset"
    );
    assert_eq!(dir.command(), 0x0402, "bus mastering stays off");
    assert!(Port::stop(&mut port).is_ok());
    assert_eq!(supervisor.requests(), 0);
}

#[test]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
fn a_lost_port_of_the_environment_refuses_the_attach_time_start_of_another() {
    let env = Environment::detached();
    let arena = super::mock::arena();
    let mut registration = ready(&env, arena);
    let dir = Dir::new(0x0402, Some(true));
    let mut port = restartable(&dir, &mut registration, false, Arc::new(Recorder::new()))
        .sharing(env.registrations());
    let device = port.device_lease().unwrap().device();
    let receive = super::mock::mempool(arena, PoolKind::PacketReceive, device);
    assert_eq!(
        port.start(&receive, &registration),
        Err(PortError::NotReady),
        "control: a configured port, on a thread with no lcore"
    );
    env.registrations().lose("0000:7b:00.0");
    env.registrations().lose("0000:7a:00.0");
    assert_eq!(
        port.start(&receive, &registration),
        Err(PortError::LostPort("0000:7b:00.0")),
        "the first lost port is the one named"
    );
}

/// A driver re-initialization that fails leaves the reset port needing a fresh stop proof, so the attach-time start refuses it `State` as it refuses the reset port before the re-initialization ran: it would otherwise start a driver whose re-initialization failed, or ran with a placement the low-latency check refused.
#[test]
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
fn a_failed_reinitialization_refuses_the_attach_time_start() {
    let env = Environment::detached();
    let arena = super::mock::arena();
    let supervisor = Arc::new(Recorder::new());
    let mut registration = ready(&env, arena);
    let dir = Dir::new(0x0402, Some(true));
    let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor));
    let device = port.device_lease().unwrap().device();
    let receive = super::mock::mempool(arena, PoolKind::PacketReceive, device);

    assert_eq!(Port::reset(&mut port), Ok(()));
    assert_eq!(
        port.start(&receive, &registration),
        Err(PortError::State),
        "control: reset"
    );
    assert!(
        Port::reinitialize(&mut port).is_err(),
        "a detached port has no driver to re-initialize"
    );
    assert_eq!(
        port.start(&receive, &registration),
        Err(PortError::State),
        "after a failed re-initialization"
    );
    assert!(Port::stop(&mut port).is_ok());
    assert_eq!(supervisor.requests(), 0);
}

/// A port's re-initialization whose capture is refused memory returns its own answer, and the stop behind the failed restart runs. The restart turns the function's bus mastering back on ahead of the driver's re-initialization, so a process that an allocation fails there ends with the function in reach of memory and no stop. In a child process of the case's own, an earlier capture has opened the capture's stream, standard error is a pipe the case reads, and each row's stopped port is reset, which sets bus mastering. From the entry of the re-initialization to the return of its error the test allocator refuses every allocation of the process.
///
/// The premise is the capture's own: behind its first use it has asked the allocator for nothing when its callback runs, read as the thread's count of allocation calls at the capture's entry and inside the callback.
///
/// The first row's step runs with the native driver, so its re-initialization is the native arm's own. The native layer refuses the port's ID, which names no port, with a line of its log and `ENODEV`. The step asks the allocator once, for the capture's copy of that line, and is refused: it returns `ENODEV`, its error names the reset and that code, and what it replays on standard error is the line of a lost log, whole and alone. The second row's port has a scripted re-initialization that returns 0 with no log, as one whose copy was refused. The step asks the allocator for nothing: it reads the line of a lost log as borrowed text, replays it, finds no placement in it and returns `ENOTSUP`. Behind either step, and ahead of any stop, the port holds no stop proof and the function's command word is the one the reset left, with bus mastering on, read against the fixture's own value. The port then does not start, its stop clears bus mastering and proves it, and no containment is asked.
///
/// The case rejects a native arm whose capture sets a string aside ahead of its call, as the capture of a start's initialization does: that allocation meets the refusal with bus mastering on, which ends the child. It rejects a capture that reserves ahead of its call by a request the allocator may refuse, which the count reads as a second request, a step that forms text for a refused copy, and one that takes a re-initialization with no log for one that wrote nothing, which reads the placement's check as passed or replays no line. It rejects a step that marks the port stopped where its log is missing: the port would then hold a stop proof with bus mastering on, which a release takes ahead of any stop.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_re_initialization_whose_capture_is_refused_memory_returns_its_answer_and_its_port_stops() {
    use super::log_tests::Unread;
    use crate::instrument::{allocations, refusals, refuse_every};
    crate::exact_child::run(
        "native::ena_tests::a_re_initialization_whose_capture_is_refused_memory_returns_its_answer_and_its_port_stops",
        Duration::from_secs(60),
        || {
            super::env::init_tests::harness_waits();
            let ((), _) = super::env::capture(|| ());
            let entered = allocations();
            let (inside, _) = super::env::capture_copy(allocations);
            assert_eq!(inside, entered, "the premise: a warm capture's entry");
            // The line of a lost log, written out by hand.
            let lost = "kestrike: the native log's copy was refused its memory: the log is lost\n";
            // The fixture's command word, written out by hand: memory space and a disabled interrupt line as the function stands stopped, and bus mastering beside them as a reset leaves it.
            let (stopped, mastering) = (0x0402, 0x0406);
            let attached = Llq {
                entry: 128,
                push: 96,
            };
            // Each row: whether the step's driver is the native one, the requests the step makes of the allocator, each of them refused, the step's result and its error.
            let rows = [
                (
                    true,
                    1,
                    libc::ENODEV,
                    PortError::Native("reset", -libc::ENODEV),
                ),
                (false, 0, libc::ENOTSUP, PortError::Llq),
            ];
            for (native, asked, code, refused) in rows {
                let (env, arena) = (Environment::detached(), new_arena());
                let mut registration = ready(&env, &arena);
                let dir = Dir::new(0x0402, Some(true));
                let supervisor = Arc::new(Recorder::new());
                let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor))
                    .driver_reset_uncopied(attached, 0);
                assert_eq!(Port::reset(&mut port), Ok(()));
                assert_eq!(dir.command(), mastering, "the premise: the reset's word");
                let mut error = Unread::standard_error();
                let (calls, fired) = (allocations(), refusals());
                refuse_every(true);
                let step = match native {
                    true => port.natively(Port::reinitialize),
                    false => Port::reinitialize(&mut port),
                };
                let recorded = port.restart_error();
                refuse_every(false);
                let (calls, fired) = (allocations() - calls, refusals() - fired);
                error.restored();
                let replayed = error.read_behind(0, |text| text.len() >= lost.len());
                assert_eq!(
                    (calls, fired),
                    (asked, asked),
                    "native {native}: the requests"
                );
                assert_eq!(step, Err(code), "native {native}: the step's result");
                assert_eq!(recorded, Some(refused), "native {native}: the step's error");
                assert_eq!(replayed, lost, "native {native}: the replayed bytes");
                assert_eq!(error.held(), 0, "native {native}: nothing behind the line");
                // Ahead of the stop, which would clear both: the failed step proved no stop and left bus mastering on.
                assert!(
                    port.stop_proof().is_none(),
                    "native {native}: no stop is proven"
                );
                assert_eq!(dir.command(), mastering, "native {native}: still mastering");
                assert_eq!(Port::start(&mut port), Err(libc::EINVAL), "native {native}");
                assert!(Port::stop(&mut port).is_ok(), "native {native}: the stop");
                assert_eq!(dir.command(), stopped, "native {native}: the stop's word");
                let proof = port.stop_proof().expect("the stop proves again");
                registration.device_stopped(proof).unwrap();
                let _undone = undone(registration);
                assert_eq!(supervisor.requests(), 0, "native {native}");
            }
        },
    );
}

/// The data room of the receive pool: the headroom, then more than an MTU frame.
const ROOM: u16 = 16384;

/// A native pool structure with the packet-pool private header that follows it when the pool has no per-lcore cache.
#[repr(C)]
pub(super) struct NativePool {
    pub(super) pool: sys::rte_mempool,
    pub(super) private: sys::rte_pktmbuf_pool_private,
}

/// Initializes the EAL with no PCI, no hugepages, 64 MiB and no shared memory, which gives the calling thread an lcore without a device, a hugepage or root.
pub(super) fn initialize_eal() {
    let mut opts = sys::spdk_env_opts {
        opts_size: size_of::<sys::spdk_env_opts>(),
        // SAFETY: the options are plain data that `spdk_env_opts_init` fills.
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: `opts` is a valid, sized options structure, and the name is a static C string.
    let rc = unsafe {
        sys::spdk_env_opts_init(&mut opts);
        opts.name = c"ena-port-start".as_ptr();
        opts.no_pci = true;
        opts.no_huge = true;
        opts.mem_size = 64;
        opts.shm_id = -1;
        sys::spdk_env_init(&opts)
    };
    assert_eq!(rc, 0, "the EAL initializes with no PCI and no hugepages");
}

/// A configured, leased port on a thread with a valid lcore, over its own registration and a receive pool with room for an MTU frame, refuses `start` with `NotReady` while the registration is registered but unverified, and again after a failed recheck: no descriptor may name arena memory the registration does not vouch for. Over the verified registration the same start passes its checks and fails in a native step, since no port stands behind a detached one, so the refusals are the registration's. Runs in a child of the test executable, which initializes a no-PCI, no-hugepages EAL so that its thread holds an lcore.
#[test]
fn start_refuses_not_ready_until_the_registration_verified_and_after_a_failed_recheck() {
    crate::exact_child::run(
        "native::ena_tests::start_refuses_not_ready_until_the_registration_verified_and_after_a_failed_recheck",
        Duration::from_secs(120),
        || {
            initialize_eal();
            // SAFETY: reads the calling thread's lcore identity.
            let lcore = unsafe { sys::spdk_sys_rte_lcore_id() };
            assert!(
                lcore < sys::RTE_MAX_LCORE,
                "the thread that initialized the EAL holds a valid lcore"
            );

            let (env, arena) = (Environment::detached(), mock::arena());
            let fake = Fake::iommu();
            let mut registration = register(&env, arena, &fake, IOMMU).unwrap();
            let lease = registration.device_attached();
            let device = lease.device();
            let dir = Dir::new(0x0406, Some(false));
            let supervisor = Arc::new(Recorder::new());
            assert!(arena.pools().pool(PoolKind::PacketReceive).claim_served());
            let mocked = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
            let (enqueue, dequeue) = entries(Role::Receive);
            let kept = Rc::new(RefCell::new(Vec::new()));
            let seen = Rc::new(RefCell::new(Vec::new()));
            let (returns, calls, armed) = (Rc::clone(&kept), Rc::clone(&seen), mocked.mp);
            let mut port = EnaPort::detached(
                Function::file_backed(&dir.0).unwrap(),
                None,
                registration.id(),
                false,
                supervisor.clone(),
            )
            .leased(lease)
            .driver_stop(move |pci| {
                let mut returns = returns.borrow_mut();
                calls
                    .borrow_mut()
                    .push((pci.command().unwrap(), returns.len()));
                // SAFETY: each object came from the armed mock pool's dequeue and is returned once.
                let rc = unsafe { enqueue(armed, returns.as_ptr(), returns.len() as u32) };
                returns.clear();
                rc
            });

            // The leased device's receive pool: the mock pool's state under a native structure whose private header is real memory.
            // SAFETY: all zeroes is a valid empty pool and private header.
            let native: &'static mut NativePool =
                Box::leak(Box::new(unsafe { std::mem::zeroed() }));
            native.private.mbuf_data_room_size = ROOM;
            let private = (&raw mut native.private).addr();
            let mp = &raw mut native.pool;
            // SAFETY: `mp` names the leaked pool structure, which has no cache.
            assert_eq!(
                unsafe { sys::spdk_sys_rte_mempool_get_priv(mp) }.addr(),
                private,
                "the pool's private area is the header the test wrote"
            );
            let receive = PacketMempool::mocked(mp, mocked.state, device);

            // The registration is registered only, so `is_ready` reads false.
            assert!(!registration.is_ready());
            assert_eq!(
                port.start(&receive, &registration),
                Err(PortError::NotReady),
                "no start before the registration verified"
            );

            // Ready: the start passes its checks and reaches the native calls, which find no port behind a detached one.
            registration.map().unwrap();
            registration.verify().unwrap();
            assert!(registration.is_ready());
            let started = port.start(&receive, &registration);
            assert!(
                matches!(started, Err(PortError::Native(..))),
                "a ready registration takes the start to the driver: {started:?}"
            );

            // A failed recheck revokes readiness.
            fake.mistranslate(true);
            registration.recheck().unwrap_err();
            assert!(!registration.is_ready());
            assert_eq!(
                port.start(&receive, &registration),
                Err(PortError::NotReady),
                "no start after a failed recheck: no descriptor names arena memory under an unverified registration"
            );

            // A later verify readmits the start.
            fake.mistranslate(false);
            registration.verify().unwrap();
            let restarted = port.start(&receive, &registration);
            assert!(
                matches!(restarted, Err(PortError::Native(..))),
                "{restarted:?}"
            );

            // The driver can retain posted receive buffers after a failed start until its stop returns them.
            let mut posted = [ptr::null_mut(); 2];
            // SAFETY: `posted` holds two slots and `mocked.mp` is the armed mock pool of the receive ops.
            assert_eq!(unsafe { dequeue(mocked.mp, posted.as_mut_ptr(), 2) }, 0);
            kept.borrow_mut().extend(posted);
            assert_eq!(arena.report(PoolKind::PacketReceive).posted, 2);

            assert!(Port::stop(&mut port).is_ok());
            assert_eq!(
                *seen.borrow(),
                [(0x0402, 2)],
                "the driver's stop ran once, with bus mastering clear and both buffers still posted"
            );
            assert_eq!(
                arena.report(PoolKind::PacketReceive).posted,
                0,
                "the driver's stop returned both ahead of the proof"
            );
            let stopped = port.stop_proof().expect("a proven stop returns the lease");
            registration.device_stopped(stopped).unwrap();
            assert_eq!(supervisor.requests(), 0, "no containment was asked");
            drop(receive);
        },
    );
}

/// The port's bound on a receive buffer's room, at the predicate its start and the hosted configuration both read: the least room that holds a frame is the headroom, the MTU and the Ethernet header, and one byte less holds none.
#[test]
fn a_receive_room_holds_a_frame_at_the_port_s_mtu_behind_the_headroom_and_not_a_byte_below() {
    let headroom = sys::RTE_PKTMBUF_HEADROOM as u16;
    let least = headroom + MTU + 14;
    assert!(holds_frame(least));
    assert!(!holds_frame(least - 1), "one byte short of the frame");
    assert!(holds_frame(u16::MAX));
    assert!(!holds_frame(0), "a room below the headroom holds nothing");
}

/// Each count is read by itself. With every name found, each count is its own ID's number. With one name not found, for each of the five in turn, that count is absent and the other four are their own numbers, and the one call the read makes names only IDs that were found, the one not found among none of them. A read that fails leaves every count absent, and where no name was found no read is made. A read that gave a name not found its stand-in's number, or shifted the numbers by one place, fails here.
#[test]
fn each_count_found_reads_its_own_number_and_a_name_not_found_stays_absent() {
    const IDS: [u64; 5] = [13, 14, 15, 16, 17];
    let numbers = |ids: &[u64; 5]| Some(ids.map(|id| 100 + id));
    assert_eq!(
        each_found(&IDS.map(Some), numbers),
        [Some(113), Some(114), Some(115), Some(116), Some(117)]
    );
    for absent in 0..IDS.len() {
        let mut ids = IDS.map(Some);
        ids[absent] = None;
        let mut asked = None;
        let counts = each_found(&ids, |ids| {
            asked = Some(*ids);
            numbers(ids)
        });
        for (at, count) in counts.iter().enumerate() {
            let expected = (at != absent).then_some(100 + IDS[at]);
            assert_eq!(*count, expected, "count {at} with name {absent} not found");
        }
        let asked = asked.expect("one call reads the names that were found");
        assert!(
            asked
                .iter()
                .all(|id| *id != IDS[absent] && IDS.contains(id)),
            "the call names {asked:?}, with name {absent} not found"
        );
    }
    let some = [Some(13), None, Some(15), None, Some(17)];
    assert_eq!(each_found(&some, |_| None), [None; 5], "a read that fails");
    let none = each_found(&[None; 5], |_| unreachable!("no name was found to read"));
    assert_eq!(none, [None; 5]);
}

/// The read of all five or none makes no fetch that cannot give all five. With every ID found it fetches once, the whole set, and gives the fetch's numbers. With one ID not found, for each of the five in turn, it gives none and makes no fetch at all, where the read of each count by itself still fetches that partial set, once. A read of all or none that stood over the read of each by itself would fetch a partial set to answer none.
#[test]
fn a_read_of_all_five_or_none_fetches_once_with_five_ids_and_not_at_all_with_one_missing() {
    const IDS: [u64; 5] = [13, 14, 15, 16, 17];
    let fetches = Cell::new(0);
    let numbers = |ids: &[u64; 5]| {
        fetches.set(fetches.get() + 1);
        Some(ids.map(|id| 100 + id))
    };
    let all = all_found(&IDS.map(Some), numbers);
    assert_eq!(all, Some([113, 114, 115, 116, 117]));
    assert_eq!(fetches.get(), 1, "five IDs, one fetch");
    for absent in 0..IDS.len() {
        let mut ids = IDS.map(Some);
        ids[absent] = None;
        fetches.set(0);
        assert_eq!(all_found(&ids, numbers), None, "name {absent} not found");
        assert_eq!(fetches.get(), 0, "no fetch with name {absent} not found");
        let each = each_found(&ids, numbers);
        assert_eq!(fetches.get(), 1, "each by itself: one fetch of the four");
        assert_eq!(each[absent], None);
    }
    let failed = all_found(&IDS.map(Some), |_| None);
    assert_eq!(failed, None, "a fetch of all five that fails");
}

/// A lookup that concludes is kept, and one that fails is made again. Of three names the first is found, the second is not listed and the third's lookup fails: the first pass gives the first name's ID alone. At the second pass the third's lookup finds its ID, which stands beside the first's, the second stays absent, and neither of the first two was asked a second time. A third pass asks nothing and keeps what stood. A cache that kept the failed lookup as a name not listed would give the third absent for good.
#[test]
fn a_lookup_that_fails_is_asked_again_and_a_hit_and_a_name_not_listed_are_asked_once() {
    let cache = Cell::new([None; 3]);
    let asked = RefCell::new([0; 3]);
    let pass = |third: Lookup| {
        resolved(&cache, |at| {
            asked.borrow_mut()[at] += 1;
            [Some(Some(21)), Some(None), third][at]
        })
    };
    assert_eq!(pass(None), [Some(21), None, None], "the third failed");
    assert_eq!(pass(Some(Some(23))), [Some(21), None, Some(23)]);
    assert_eq!(*asked.borrow(), [1, 1, 2], "lookups made for each name");
    assert_eq!(pass(Some(Some(99))), [Some(21), None, Some(23)]);
    assert_eq!(*asked.borrow(), [1, 1, 2], "a third pass asks nothing");
}

/// The allowance IDs are one initialization's. A port that holds a found ID for each allowance name is reset and then re-initialized, with the driver's reset answering an error and, on a second port, zero: behind either the port keeps no ID of the initialization before it, and each name is to be looked up again. A port that kept its IDs across the driver's reset would read by the earlier initialization's.
#[test]
fn a_re_initialization_leaves_no_allowance_id_of_the_one_before_it_whether_or_not_it_succeeds() {
    for rc in [-libc::EIO, 0] {
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0402, Some(true));
        let supervisor = Arc::new(Recorder::new());
        let attached = Llq {
            entry: 128,
            push: 96,
        };
        let mut port = restartable(&dir, &mut registration, true, Arc::clone(&supervisor))
            .driver_reset(attached, rc, "");
        port.allowance_lookups()
            .set([7, 8, 9, 10, 11].map(|id| Some(Some(id))));
        assert_eq!(Port::reset(&mut port), Ok(()));
        assert!(
            Port::reinitialize(&mut port).is_err(),
            "a detached port's re-initialization ends refused, its reset at {rc}"
        );
        let kept = port.allowance_lookups().get();
        assert_eq!(kept, [None; 5], "behind a reset that answered {rc}");
        assert!(Port::stop(&mut port).is_ok());
        let proof = port.stop_proof().expect("the stop proves again");
        registration.device_stopped(proof).unwrap();
        let _undone = undone(registration);
        assert_eq!(supervisor.requests(), 0);
    }
}

/// A port whose ID names no device reads each of the six counts absent, and none as a zero: each name's lookup refuses the detached port's ID, as `rte_eth_tx_done_cleanup` does above, so no allowance ID is found and none is fetched, and the port reads no count of missed frames. The read of all five allowances or none, which stands over the same lookups, gives none.
#[test]
fn a_port_whose_id_names_no_device_reads_every_count_absent() {
    let (env, arena) = (Environment::detached(), new_arena());
    let registration = register(&env, &arena, &Fake::iommu(), IOMMU).unwrap();
    let dir = Dir::new(0x0402, None);
    let port = EnaPort::detached(
        Function::file_backed(&dir.0).unwrap(),
        None,
        registration.id(),
        true,
        Arc::new(Quiet),
    );
    assert_eq!(port.counts(), PortCounts::default());
    assert_eq!(port.allowances(), None);
}
