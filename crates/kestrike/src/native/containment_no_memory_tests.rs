//! A port whose stop is not shown while the process can get no memory, and its twin whose stop is shown.
//!
//! The property: between the entry of a port's stop and the first statement of its supervisor's `contain`, the
//! port's own steps ask the allocator for nothing, on each road whose failing step asks for nothing itself: a
//! clear of bus mastering that fails and a driver's stop that fails. A refused allocation ends a Rust process,
//! and there it would end one whose device is not shown stopped, ahead of its request to contain the device.
//! One allocation ahead of the request is not the port's own: its environment's record of the first lost
//! address, which stands ahead of the request so that a supervisor that never returns leaves it standing. A
//! port whose stop is shown asks for no containment, with every allocation refused as well.
//!
//! The cases that refuse every allocation of the process run in a child of the test executable.

use std::io::{BufReader, Read, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::burst::{Port, Unproven};
use super::containment::ControllerSupervisor;
use super::ena::EnaPort;
use super::ena_reset::tests::Card;
use super::env::{Environment, Registrations};
use super::handoff::tests::{DEADLINE, Kept};
use super::handoff::{Handoff, Tally};
use super::hosted_tests::{pipe, reaches};
use super::pci::Function;
use super::pci_tests::Dir;
use super::registration::{DeviceLease, RegistrationId};
use super::registration_tests::{new_arena, ready};
use super::watchdog::Supervisor;
use crate::exact_child;
use crate::instrument::{allocations, refuse_every};

const ENDPOINT: &str = "endpoint-0";

/// What the line of a stop that is not shown asks of its reader where the port's supervisor neither leaves nor
/// shares and no IOMMU contains the function.
const REBOOT: &str = "this process keeps the memory that the function can write: send it no signal, and ask for a reboot of the host by a platform reset";

/// A supervisor that keeps, as its `contain` begins, the asking thread's count of allocation calls and the
/// lost address its port's environment names then, and returns.
#[derive(Default)]
struct Counted {
    asked: AtomicU32,
    at: AtomicUsize,
    record: Option<&'static Registrations>,
    named: Mutex<Option<&'static str>>,
}

impl Supervisor for Counted {
    fn contain(&self) {
        self.at.store(allocations(), Ordering::SeqCst);
        let named = self.record.and_then(Registrations::lost_port);
        *self.named.lock().unwrap() = named;
        self.asked.fetch_add(1, Ordering::SeqCst);
    }
}

/// How a case's port comes to a stop that is not shown.
#[derive(Clone, Copy)]
enum Unshown {
    /// The command register reads all zeroes, so the clear of bus mastering fails with a kind and no code.
    ZeroCommand,
    /// The command register is open for reading alone, so the clear's write fails with the system's code.
    ReadOnly,
    /// The clear is shown and the driver's stop answers a failure.
    DriverStop,
}

/// The command register and the capability list a case's function starts with, as [`Dir::new`] takes them:
/// all zeroes for a clear that is to fail by its first read.
fn command(unshown: Option<Unshown>) -> (u16, Option<bool>) {
    match unshown {
        Some(Unshown::ZeroCommand) => (0, None),
        _ => (0x0406, Some(false)),
    }
}

/// A leased, configured port at `address` over the scripted function in `dir` that comes to its stop as
/// `unshown` says, or to a shown stop for `None`. It records a loss with `record` where the case gives one,
/// as a port of an environment does, and with nothing otherwise.
fn port<'e>(
    dir: &Dir,
    (lease, registration): (DeviceLease, RegistrationId),
    address: &str,
    unshown: Option<Unshown>,
    record: Option<&'e Registrations>,
    supervisor: Arc<dyn Supervisor>,
) -> EnaPort<'e> {
    let function = match unshown {
        Some(Unshown::ReadOnly) => Function::read_only(dir.path()),
        _ => Function::file_backed(dir.path()),
    };
    // The scripted card records its acts in a vector, which takes its room at its first push. The record gets
    // that room here and is emptied again, so a stop under a case's refusal finds it: a stop's reset makes two
    // writes of the card's control, and the room holds four acts.
    let card = Rc::new(Card::default());
    card.driver_stopped();
    card.probed();
    let port = EnaPort::detached(function.unwrap(), None, registration, false, supervisor)
        .leased(lease)
        .claiming(address)
        .device(card);
    let port = match record {
        Some(record) => port.sharing(record),
        None => port,
    };
    match unshown {
        Some(Unshown::DriverStop) => port.driver_stop(|_| -libc::EIO),
        _ => port,
    }
}

/// Where a case's port records its loss.
#[derive(Clone, Copy)]
enum Record {
    /// With nothing: the port stands outside an environment's record, so only its own steps are on the road.
    Outside,
    /// With an environment that names no lost port: the port's loss is the environment's first.
    First,
    /// With an environment that already names the lost port at this address.
    Later(&'static str),
}

/// What one unshown stop of a port that was lent a writer left, by a supervisor that counts and returns.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    /// The stop's answer.
    stopped: Result<(), Unproven>,
    /// The supervisor's count of requests.
    requests: u32,
    /// The stopping thread's allocation calls from the entry of its stop to the entry of `contain`.
    ahead: usize,
    /// The lost address the port's environment named at the entry of `contain`.
    named: Option<&'static str>,
    /// The line the port's writer wrote.
    line: String,
}

/// Stops a port at `address` whose stop is not shown as `unshown` says and which records its loss as `record`
/// says, and reads what the stop left.
fn asked(address: &str, unshown: Unshown, record: Record) -> Asked {
    // The environment outlives the supervisor, which reads its record: it is leaked, and makes no native call.
    let env: &'static Environment = Box::leak(Box::new(Environment::detached()));
    let arena = new_arena();
    let mut registration = ready(env, &arena);
    let (register, capabilities) = command(Some(unshown));
    let dir = Dir::new(register, capabilities);
    let kept = Kept::default();
    let lines = Handoff::over(kept.clone(), "unshown-counted", 4, 4096).unwrap();
    let record = match record {
        Record::Outside => None,
        Record::First => Some(env.registrations()),
        Record::Later(other) => {
            env.registrations().lose(other);
            Some(env.registrations())
        }
    };
    let supervisor = Arc::new(Counted {
        record,
        ..Counted::default()
    });
    let leased = (registration.device_attached(), registration.id());
    let asks: Arc<dyn Supervisor> = supervisor.clone();
    let mut port = port(&dir, leased, address, Some(unshown), record, asks);
    port.replay_to(&lines);
    let before = allocations();
    let stopped = Port::stop(&mut port);
    let ahead = supervisor.at.load(Ordering::SeqCst).wrapping_sub(before);
    drop(port);
    let tally = lines.finish(DEADLINE);
    assert!(tally.whole(), "the premise: the writer wrote what it took");
    Asked {
        stopped,
        requests: supervisor.asked.load(Ordering::SeqCst),
        ahead,
        named: *supervisor.named.lock().unwrap(),
        line: kept.text(),
    }
}

/// What [`asked`] gives for a port at `address` whose line names `why`: the stop is unproven, the supervisor
/// was asked once, behind `ahead` allocation calls of the stopping thread and with its environment naming
/// `named`, and the line went to the writer whole.
fn expected(address: &str, why: &str, ahead: usize, named: Option<&'static str>) -> Asked {
    Asked {
        stopped: Err(Unproven),
        requests: 1,
        ahead,
        named,
        line: format!("no stop is shown of the function at {address}: {why}; {REBOOT}\n"),
    }
}

/// A port whose driver's stop fails asks its supervisor with no allocation call of its own between the stop's
/// entry and the entry of `contain`. Outside an environment's record the stopping thread's count of allocation
/// calls reads at the request what it read at the stop's entry, though the port was lent a writer and its line
/// is on the road; the line is still written, whole. A port whose loss is its environment's first is asked
/// behind one call, the environment's boxed copy of the address, and the environment names the address by
/// then: a supervisor that never returns leaves the record standing. A port of an environment that already
/// names a lost port is asked behind no call again.
///
/// The case rejects a port that formats its reason or its line, or copies the line for the writer's queue,
/// through the allocator ahead of the request, and a port that asks ahead of its environment's record.
#[test]
fn a_driver_s_stop_that_fails_is_followed_by_the_request_with_no_allocation_of_the_port_s_own() {
    const WHY: &str = "the driver's stop failed";
    const OUTSIDE: &str = "0000:7e:00.1";
    assert_eq!(
        asked(OUTSIDE, Unshown::DriverStop, Record::Outside),
        expected(OUTSIDE, WHY, 0, None)
    );
    const FIRST: &str = "0000:7e:00.2";
    assert_eq!(
        asked(FIRST, Unshown::DriverStop, Record::First),
        expected(FIRST, WHY, 1, Some(FIRST))
    );
    const LATER: &str = "0000:7e:00.3";
    const EARLIER: &str = "0000:7e:01.0";
    assert_eq!(
        asked(LATER, Unshown::DriverStop, Record::Later(EARLIER)),
        expected(LATER, WHY, 0, Some(EARLIER))
    );
}

/// A port whose clear of bus mastering fails is followed by the request with no allocation call between, for a
/// failure that is a kind and for one that is a code of the system. The line names the kind, and for the code
/// the kind's words and the code's number: the system's own text of a code is made in a `String`.
///
/// The case rejects a reason that is formatted into a `String` ahead of the request, and a rendering of the
/// system's code that asks the allocator.
#[test]
fn a_clear_of_bus_mastering_that_fails_is_followed_by_the_request_with_no_allocation_between() {
    const ZERO: &str = "0000:7e:00.4";
    assert_eq!(
        asked(ZERO, Unshown::ZeroCommand, Record::Outside),
        expected(
            ZERO,
            "the clear of its bus mastering: invalid data",
            0,
            None
        )
    );
    const READ_ONLY: &str = "0000:7e:00.5";
    let why = "the clear of its bus mastering: uncategorized error (os error 9)";
    assert_eq!(
        asked(READ_ONLY, Unshown::ReadOnly, Record::Outside),
        expected(READ_ONLY, why, 0, None)
    );
}

/// Whether every thread of the process but the calling one sleeps: its state in `/proc/self/task/<id>/stat`
/// reads `S`. A thread allocates where it begins and where it first waits, on a queue or on a pipe, and not
/// while it waits, so a case that is about to refuse every allocation of the process waits for this first. A
/// thread that has ended counts as waiting.
fn the_other_threads_wait() -> bool {
    let own = std::fs::read_link("/proc/thread-self").unwrap();
    let own = own.file_name().unwrap().to_owned();
    let sleeps = |task: std::fs::DirEntry| {
        let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else {
            return true;
        };
        let state = stat.rsplit_once(") ").map(|(_, state)| state);
        state.is_some_and(|state| state.starts_with('S'))
    };
    let mut tasks = std::fs::read_dir("/proc/self/task").unwrap();
    tasks.all(|task| task.is_ok_and(|task| task.file_name() == own || sleeps(task)))
}

/// Waits until the other threads of the process wait, at two readings a pause apart.
fn settled() -> bool {
    reaches(|| {
        the_other_threads_wait() && {
            std::thread::sleep(Duration::from_millis(2));
            the_other_threads_wait()
        }
    })
}

/// Reads `from` to its end, for a pipe whose every writer has gone.
fn rest(mut from: impl Read) -> String {
    let mut text = String::new();
    from.read_to_string(&mut text).unwrap();
    text
}

/// A port whose stop is not shown sends its request while the process can get no memory. In a child process of
/// the case's own, the port's supervisor is the controller supervisor over two pipes, the port was lent a
/// writer over a third, and its driver's stop fails. The test allocator refuses every allocation of every
/// thread from just ahead of the stop until a thread that stands in the controller's place has read the
/// request's whole frame; that thread then lifts the refusal and acknowledges. The frame is
/// `contain endpoint-0`, the stop returns unproven behind the acknowledgement, and the line of the unshown
/// stop reached the writer's stream. The port stands outside an environment's record: the first record of an
/// environment is an allocation ahead of the request, which the refusal would meet.
///
/// The case rejects a port that asks the allocator for anything of its own between its stop's entry and its
/// request, on the stopping thread or, for its line, on the writer's: each such call meets the refusal, which
/// aborts the child ahead of the frame.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_stop_that_is_not_shown_sends_its_request_while_every_allocation_is_refused() {
    const ID: &str = "native::containment_no_memory_tests::a_stop_that_is_not_shown_sends_its_request_while_every_allocation_is_refused";
    const ADDRESS: &str = "0000:7e:00.6";
    exact_child::run(ID, DEADLINE, || {
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0406, Some(false));
        let (mut requests, requested) = pipe();
        let (acknowledged, mut acknowledgements) = pipe();
        let (written, stream) = pipe();
        let lines = Handoff::over(stream, "unshown-refused", 4, 4096).unwrap();
        let acknowledged = BufReader::new(acknowledged);
        let supervisor = ControllerSupervisor::new(ENDPOINT, requested, acknowledged);
        let supervisor = Arc::new(supervisor.unwrap());
        let leased = (registration.device_attached(), registration.id());
        let asks: Arc<dyn Supervisor> = supervisor.clone();
        let unshown = Some(Unshown::DriverStop);
        let mut port = port(&dir, leased, ADDRESS, unshown, None, asks);
        port.replay_to(&lines);
        let lifted = Arc::new(AtomicBool::new(false));
        let controller = {
            let lifted = Arc::clone(&lifted);
            std::thread::spawn(move || {
                // The frame is read into this array and answered from a constant, so the thread asks the allocator for nothing while the refusal stands.
                let (mut frame, mut read) = ([0_u8; 64], 0);
                while !frame[..read].contains(&b'\n') {
                    match requests.read(&mut frame[read..]) {
                        Ok(took) if took > 0 => read += took,
                        _ => break,
                    }
                }
                refuse_every(false);
                lifted.store(true, Ordering::SeqCst);
                let _ = acknowledgements.write_all(b"contained endpoint-0\n");
                (frame, read)
            })
        };
        assert!(settled(), "the premise: every other thread waits");
        refuse_every(true);
        let stopped = Port::stop(&mut port);
        refuse_every(false);
        assert!(
            lifted.load(Ordering::SeqCst),
            "the stop returned behind the request's frame"
        );
        let (frame, read) = controller.join().unwrap();
        assert_eq!(&frame[..read], b"contain endpoint-0\n", "the request");
        assert_eq!(stopped, Err(Unproven));
        let asked = (supervisor.calls(), supervisor.acknowledged());
        assert_eq!(asked, (1, true), "one call, acknowledged");
        drop(port);
        assert!(lines.finish(DEADLINE).whole(), "the writer wrote the line");
        let line = format!(
            "no stop is shown of the function at {ADDRESS}: the driver's stop failed; {REBOOT}\n"
        );
        assert_eq!(rest(written), line);
    });
}

/// A port whose stop is shown asks for no containment while the process can get no memory. In a child process
/// of the case's own, a port of an environment, with a driver whose stop succeeds, stops while the test
/// allocator refuses every allocation of every thread, from just ahead of the stop to its return. The stop
/// answers `Ok` with bus mastering cleared, the supervisor counts no call and wrote no request, the writer
/// was offered no line, and the environment names no lost address.
///
/// The case rejects a stop that asks its supervisor where its steps were shown, and a shown stop that asks
/// the allocator on its way, which would end the process under the refusal.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_stop_that_is_shown_asks_for_no_containment_while_every_allocation_is_refused() {
    const ID: &str = "native::containment_no_memory_tests::a_stop_that_is_shown_asks_for_no_containment_while_every_allocation_is_refused";
    const ADDRESS: &str = "0000:7e:00.7";
    exact_child::run(ID, DEADLINE, || {
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0406, Some(false));
        let (requests, requested) = pipe();
        let (acknowledged, _acknowledgements) = pipe();
        let (written, stream) = pipe();
        let lines = Handoff::over(stream, "shown-refused", 4, 4096).unwrap();
        let acknowledged = BufReader::new(acknowledged);
        let supervisor = ControllerSupervisor::new(ENDPOINT, requested, acknowledged);
        let supervisor = Arc::new(supervisor.unwrap());
        let leased = (registration.device_attached(), registration.id());
        let asks: Arc<dyn Supervisor> = supervisor.clone();
        let record = Some(env.registrations());
        let mut port = port(&dir, leased, ADDRESS, None, record, asks);
        port.replay_to(&lines);
        assert!(settled(), "the premise: every other thread waits");
        refuse_every(true);
        let stopped = Port::stop(&mut port);
        refuse_every(false);
        assert_eq!(stopped, Ok(()));
        assert_eq!(dir.command(), 0x0402, "the stop cleared bus mastering");
        let asked = (supervisor.calls(), supervisor.requested());
        assert_eq!(asked, (0, false), "no call and no request");
        assert_eq!(env.registrations().lost_port(), None);
        drop(port);
        assert_eq!(lines.finish(DEADLINE), Tally::default(), "no line");
        drop(supervisor);
        assert_eq!(rest(requests), "", "the request's pipe");
        assert_eq!(rest(written), "", "the writer's stream");
    });
}
