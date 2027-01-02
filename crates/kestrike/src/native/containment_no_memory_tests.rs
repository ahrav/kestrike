//! A port whose stop is not shown while the process can get no memory, and its twins whose stop is shown.
//!
//! The property: from the entry of a port's stop to the first statement of its supervisor's `contain`, no
//! step of this crate on the stopping thread asks the allocator in a way whose being turned down ends the
//! process, and none panics on an answer of the kernel, on each road to the port's loss: a clear of bus
//! mastering that fails, a wait that the host turns down, a driver's stop that fails, and a reset that
//! neither the device nor the kernel shows. The port's own steps ask the allocator for nothing and call
//! nothing else of the supervisor; a line that a native library logs on the way asks once for each part,
//! by a call that hands its answer back. A refused allocation ends a Rust process, and there it would end
//! one whose device is not shown stopped, ahead of the call that asks for its containment. The port's
//! environment names the lost address by then, and the port's writer was offered the line. A port whose
//! stop is shown, by the device's own reset or by the kernel's behind it, asks for no containment, with
//! every allocation refused as well. A stop that panics inside a port's drop ends in the loss and the call,
//! however the drop was entered.
//!
//! The cases that refuse every allocation of the process run in a child of the test executable, in a build
//! whose allocator can refuse ([`refused`]).

use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::burst::{Port, Unproven};
use super::dma::DmaMode;
use super::ena::{EnaPort, PortClaim};
use super::ena_reset::tests::Card;
use super::env::{Environment, Registrations};
use super::handoff::tests::{DEADLINE, Kept, tally};
use super::handoff::{Handoff, Tally};
use super::pci::Function;
use super::pci_tests::Dir;
use super::registration::{ArenaRegistration, DeviceLease, RegistrationId};
use super::registration_tests::{new_arena, ready};
use super::watchdog::Supervisor;
use crate::instrument::allocations;

/// What the line of a stop that is not shown asks of its reader where the port's supervisor neither leaves nor
/// shares and the host's IOMMU contains the function, as the registration of the cases has it.
const ENDS: &str = "this process keeps the memory that the function can write: the host's IOMMU contains the function, so end the process";

/// The line of a stop that is not shown of the port at `address`, for `why`.
fn line(address: &str, why: &str) -> String {
    format!("no stop is shown of the function at {address}: {why}; {ENDS}\n")
}

/// A supervisor that keeps, as its `contain` begins, the asking thread's count of allocation calls, the lost
/// address its port's environment names then and the lines its port's writer has counted by then, and
/// returns. It counts the calls of each of its two other answers.
#[derive(Default)]
struct Counted {
    asked: AtomicU32,
    at: AtomicUsize,
    record: Option<&'static Registrations>,
    named: Mutex<Option<&'static str>>,
    lines: Option<Arc<Handoff>>,
    offered: AtomicU64,
    leaves: AtomicU32,
    shares: AtomicU32,
}

impl Counted {
    /// The calls of the answer on leaving and of the answer on sharing so far.
    fn answers(&self) -> (u32, u32) {
        (
            self.leaves.load(Ordering::SeqCst),
            self.shares.load(Ordering::SeqCst),
        )
    }
}

impl Supervisor for Counted {
    fn contain(&self) {
        self.at.store(allocations(), Ordering::SeqCst);
        let named = self.record.and_then(Registrations::lost_port);
        *self.named.lock().unwrap() = named;
        let counted = self.lines.as_ref().map(|lines| lines.tally());
        let offered = counted.map_or(0, |tally| tally.taken + tally.refused);
        self.offered.store(offered, Ordering::SeqCst);
        self.asked.fetch_add(1, Ordering::SeqCst);
    }

    fn leaves(&self) -> bool {
        self.leaves.fetch_add(1, Ordering::SeqCst);
        false
    }

    fn shares(&self) -> bool {
        self.shares.fetch_add(1, Ordering::SeqCst);
        false
    }
}

/// The road a case's port takes through its stop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Road {
    /// Each step is shown, the device's own reset the last: the stop is proven.
    Shown,
    /// The device shows no reset of its own, and the kernel's reset of the function is shown: the stop is
    /// proven by the second reset.
    KernelReset,
    /// The command register reads all zeroes, so the clear of bus mastering fails with a kind and no code.
    ZeroCommand,
    /// The command register is open for reading alone, so the clear's write fails with the system's code.
    ReadOnly,
    /// The clear is shown and the driver's stop answers a failure.
    DriverStop,
    /// The clear and the driver's stop are shown, the device shows no reset of its own, and the function
    /// has no function-level reset for the kernel to make.
    NoReset,
    /// The clear is shown and the port's driver is the native one: its stop refuses the port's ID, which
    /// names no port of the native layer, and the layer logs that refusal on the stopping thread.
    NativeStop,
    /// The clear reads back and the function's Transactions Pending reads set: the stop waits for it.
    Pending,
    /// The device shows no reset of its own, the kernel resets the function, and the card's registers read
    /// all ones behind that reset: the stop waits for the read-back.
    KernelUnread,
}

/// The command register and the capability list a case's function starts with, as [`Dir::new`] takes them:
/// all zeroes for a clear that is to fail by its first read, and function-level reset where the kernel is
/// to reset the function.
fn command(road: Road) -> (u16, Option<bool>) {
    match road {
        Road::ZeroCommand => (0, None),
        Road::KernelReset | Road::KernelUnread => (0x0406, Some(true)),
        _ => (0x0406, Some(false)),
    }
}

/// What a case's registration gives its port: the lease, the registration's id, and whether the host's
/// IOMMU contains the function, read from the registration as a bring-up reads it for its port.
fn leased(registration: &mut ArenaRegistration<'_>) -> (DeviceLease, RegistrationId, bool) {
    let contained = registration.report().mode == DmaMode::Iommu;
    (registration.device_attached(), registration.id(), contained)
}

/// A leased, configured port at `address` over the scripted function in `dir` that takes `road` through its
/// stop, and its scripted card. The port records a loss with `record` where the case gives one, as a port
/// of an environment does, and with nothing otherwise.
fn port<'e>(
    dir: &Dir,
    (lease, registration, contained): (DeviceLease, RegistrationId, bool),
    address: &str,
    road: Road,
    record: Option<&'e Registrations>,
    supervisor: Arc<dyn Supervisor>,
) -> (EnaPort<'e>, Rc<Card>) {
    let function = match road {
        Road::ReadOnly => Function::read_only(dir.path()),
        _ => Function::file_backed(dir.path()),
    };
    // The scripted card records its acts in a vector, which takes its room at its first push. The record gets
    // that room here and is emptied again, so a stop under a case's refusal finds it: a stop's two resets
    // make three writes of the card's control at the most, and the room holds four acts.
    let card = Rc::new(Card::default());
    card.driver_stopped();
    card.probed();
    if matches!(road, Road::KernelReset | Road::NoReset | Road::KernelUnread) {
        card.resets.set(false);
    }
    if matches!(road, Road::KernelReset | Road::KernelUnread) {
        card.reset_by_kernel(dir.path());
    }
    if road == Road::KernelUnread {
        card.ones.set(usize::MAX);
    }
    if road == Road::Pending {
        super::pci_tests::set_pending(dir.path(), true);
    }
    let port = EnaPort::detached(function.unwrap(), None, registration, false, supervisor)
        .leased(lease)
        .claiming(address)
        .device(Rc::clone(&card));
    let mut port = match record {
        Some(record) => port.sharing(record),
        None => port,
    };
    port.contained(contained);
    let port = match road {
        Road::DriverStop => port.driver_stop(|_| -libc::EIO),
        Road::NativeStop => port.native_driver(),
        _ => port,
    };
    (port, card)
}

/// Where a case's port records its loss.
#[derive(Clone, Copy)]
enum Record {
    /// With nothing: the port stands outside an environment's record.
    Outside,
    /// With an environment that names no lost port: the port's loss is the environment's first.
    First,
    /// With an environment that already names the lost port at this address.
    Later(&'static str),
}

/// The writer a case lends its port.
#[derive(Clone, Copy)]
enum Lent {
    /// A writer whose longest line is of this many bytes.
    Of(usize),
    /// A writer of lines of 4096 bytes at the most whose room for the port's line could not be had: the
    /// room's reservation met a refusal of the allocator.
    #[cfg(all(debug_assertions, not(loom)))]
    NoRoom,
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
    /// What the port's writer wrote.
    line: String,
    /// The writer's counts at its end.
    tally: Tally,
}

/// What stood at the entry of `contain`, of the order the port's loss keeps.
#[derive(Debug, PartialEq, Eq)]
struct Order {
    /// The lines the port's writer had counted, taken or refused.
    offered: u64,
    /// The calls of the supervisor's two other answers since the stop's entry.
    answers: u32,
}

/// Stops a port at `address` that takes `road`, records its loss as `record` says and was lent the writer
/// `lent`, under a supervisor that counts and returns, and reads what the stop left and the order it kept.
fn stopped(address: &str, road: Road, record: Record, lent: Lent) -> (Asked, Order) {
    // The environment outlives the supervisor, which reads its record: it is leaked, and makes no native call.
    let env: &'static Environment = Box::leak(Box::new(Environment::detached()));
    let arena = new_arena();
    let mut registration = ready(env, &arena);
    let (register, capabilities) = command(road);
    let dir = Dir::new(register, capabilities);
    let kept = Kept::default();
    let bound = match lent {
        Lent::Of(bytes) => bytes,
        #[cfg(all(debug_assertions, not(loom)))]
        Lent::NoRoom => 4096,
    };
    let lines = Arc::new(Handoff::over(kept.clone(), "unshown-counted", 4, bound).unwrap());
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
        lines: Some(Arc::clone(&lines)),
        ..Counted::default()
    });
    let leased = leased(&mut registration);
    let asks: Arc<dyn Supervisor> = supervisor.clone();
    let (mut port, _card) = port(&dir, leased, address, road, record, asks);
    match lent {
        Lent::Of(_) => port.replay_to(&lines),
        #[cfg(all(debug_assertions, not(loom)))]
        Lent::NoRoom => {
            let fired = crate::instrument::refusals();
            crate::instrument::refuse_next();
            port.replay_to(&lines);
            let met = crate::instrument::refusals() - fired;
            assert_eq!(
                met, 1,
                "the premise: the room's reservation met the refusal"
            );
        }
    }
    let answered = supervisor.answers();
    let before = allocations();
    let stopped = Port::stop(&mut port);
    let ahead = supervisor.at.load(Ordering::SeqCst).wrapping_sub(before);
    drop(port);
    let order = Order {
        offered: supervisor.offered.load(Ordering::SeqCst),
        answers: {
            let (leaves, shares) = supervisor.answers();
            leaves - answered.0 + shares - answered.1
        },
    };
    let requests = supervisor.asked.load(Ordering::SeqCst);
    let named = *supervisor.named.lock().unwrap();
    drop(supervisor);
    let lines = Arc::into_inner(lines).expect("the case alone holds the writer by now");
    let asked = Asked {
        stopped,
        requests,
        ahead,
        named,
        tally: lines.finish(DEADLINE),
        line: kept.text(),
    };
    (asked, order)
}

/// What [`stopped`] left for a port that was lent a writer of lines of 4096 bytes.
fn asked(address: &str, road: Road, record: Record) -> Asked {
    stopped(address, road, record, Lent::Of(4096)).0
}

/// What [`asked`] gives for a port at `address` whose line names `why`: the stop is unproven, the supervisor
/// was asked once, behind no allocation call of the stopping thread and with its environment naming `named`,
/// and the line went to the writer whole.
fn expected(address: &str, why: &str, named: Option<&'static str>) -> Asked {
    Asked {
        stopped: Err(Unproven),
        requests: 1,
        ahead: 0,
        named,
        line: line(address, why),
        tally: tally(1, 0, 1, 0),
    }
}

/// A port whose driver's stop fails asks its supervisor with no allocation call between the stop's entry and
/// the entry of `contain`: the stopping thread's count of allocation calls reads at the request what it read
/// at the stop's entry, though the port was lent a writer and its line is on the road; the line is still
/// written, whole. That holds for a port outside an environment's record, for one whose loss is its
/// environment's first, and for one of an environment that already names a lost port. The environment names
/// the first lost address by the time the supervisor is asked: a supervisor that never returns leaves the
/// record standing.
///
/// The case rejects a port that formats its reason or its line, or copies the line for the writer's queue,
/// through the allocator ahead of the request, an environment whose record of its first lost address is a
/// copy made at the loss, and a port that asks ahead of its environment's record.
#[test]
fn a_driver_s_stop_that_fails_is_followed_by_the_request_with_no_allocation_between() {
    const WHY: &str = "the driver's stop failed";
    const OUTSIDE: &str = "0000:7e:00.1";
    assert_eq!(
        asked(OUTSIDE, Road::DriverStop, Record::Outside),
        expected(OUTSIDE, WHY, None)
    );
    const FIRST: &str = "0000:7e:00.2";
    assert_eq!(
        asked(FIRST, Road::DriverStop, Record::First),
        expected(FIRST, WHY, Some(FIRST))
    );
    const LATER: &str = "0000:7e:00.3";
    const EARLIER: &str = "0000:7e:01.0";
    assert_eq!(
        asked(LATER, Road::DriverStop, Record::Later(EARLIER)),
        expected(LATER, WHY, Some(EARLIER))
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
    let why = "the clear of its bus mastering: invalid data";
    assert_eq!(
        asked(ZERO, Road::ZeroCommand, Record::Outside),
        expected(ZERO, why, None)
    );
    const READ_ONLY: &str = "0000:7e:00.5";
    let why = "the clear of its bus mastering: uncategorized error (os error 9)";
    assert_eq!(
        asked(READ_ONLY, Road::ReadOnly, Record::Outside),
        expected(READ_ONLY, why, None)
    );
}

/// A port whose reset neither the device nor the kernel shows is followed by the request with no allocation
/// call between: the device's own reset is written and does not begin through its wait, the kernel's is then
/// tried and refused for a function without function-level reset, and the line names both reasons.
///
/// The case rejects a reset whose reason is made as text, or boxed into an I/O error, ahead of the request.
#[test]
fn a_reset_that_is_not_shown_is_followed_by_the_request_with_no_allocation_between() {
    const NO_RESET: &str = "0000:7e:02.0";
    let why =
        "reset in progress stayed clear in DEV_STS for 100ms; the kernel's reset: unsupported";
    assert_eq!(
        asked(NO_RESET, Road::NoReset, Record::First),
        expected(NO_RESET, why, Some(NO_RESET))
    );
}

/// The line of a stop that is not shown is offered to the port's writer ahead of the request: as `contain`
/// begins, the writer has counted one line. A supervisor may hold the asking thread for good, and a line
/// behind such a call would never be offered.
///
/// The case rejects a port that asks first and offers its line behind the supervisor's return.
#[test]
fn the_line_of_a_stop_that_is_not_shown_is_offered_ahead_of_the_request() {
    const ADDRESS: &str = "0000:7e:02.1";
    let (_, order) = stopped(ADDRESS, Road::DriverStop, Record::First, Lent::Of(4096));
    assert_eq!(order.offered, 1, "the lines offered as `contain` began");
}

/// A stop that is not shown asks its supervisor whether it leaves and whether it shares where it writes
/// its line, once each, ahead of `contain`, and the line states its act by the two. The answers are the
/// supervisor's own code, which this crate's rule does not reach.
///
/// The case rejects a port that asks either answer twice on the way to its request, and one that asks
/// neither and states an act of its own.
#[test]
fn a_stop_that_is_not_shown_asks_its_supervisor_s_two_answers_once_each_where_it_writes_its_line() {
    const ADDRESS: &str = "0000:7e:02.2";
    let (asked, order) = stopped(ADDRESS, Road::DriverStop, Record::First, Lent::Of(4096));
    assert_eq!(order.answers, 2, "the answers asked since the stop's entry");
    assert_eq!(asked.line, line(ADDRESS, "the driver's stop failed"));
}

/// The port's line against its writer's bound, by what the writer wrote and counted. A line of exactly the
/// bound's length is written whole. A line one byte longer fills the room the port took from the writer, a
/// byte more than the bound, and is refused and counted, so the writer never writes a line cut short of its
/// line feed. A line two bytes longer overruns the room and is cut there, with no growth of the storage, and
/// is refused the same way. Each such port still asks, behind no allocation call.
///
/// The case rejects a room of the bound's own length, in which a line one byte too long is cut to the bound
/// and written without its line feed, and a line that grows its storage through the allocator.
#[test]
fn a_line_at_its_writer_s_bound_is_written_and_a_longer_one_is_refused_and_the_port_still_asks() {
    const ADDRESS: &str = "0000:7e:02.3";
    const WHY: &str = "the driver's stop failed";
    let whole = line(ADDRESS, WHY);
    let fits = stopped(
        ADDRESS,
        Road::DriverStop,
        Record::Outside,
        Lent::Of(whole.len()),
    )
    .0;
    assert_eq!(fits, expected(ADDRESS, WHY, None), "a line of the bound");
    // A lost port keeps its address claimed, so each row's port stands at an address of its own, of one
    // length.
    let rows = [
        ("0000:7e:02.7", 1, "a line that fills the room"),
        ("0000:7e:06.4", 2, "a line past the room"),
    ];
    for (address, short, what) in rows {
        let bound = Lent::Of(whole.len() - short);
        let refused = stopped(address, Road::DriverStop, Record::Outside, bound).0;
        let unwritten = Asked {
            line: String::new(),
            tally: tally(0, 1, 0, 0),
            ..expected(address, WHY, None)
        };
        assert_eq!(refused, unwritten, "{what}");
    }
}

/// A port whose room for its line could not be had, where it was lent its writer, still records its loss
/// and asks, behind no allocation call: the line is refused as an empty line is, and counted.
///
/// The case rejects a port that makes its line's storage at the loss, and one that skips its request where
/// it has no line.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_port_without_the_room_for_its_line_still_records_its_loss_and_asks() {
    const ADDRESS: &str = "0000:7e:02.4";
    let (asked, order) = stopped(ADDRESS, Road::DriverStop, Record::First, Lent::NoRoom);
    let unwritten = Asked {
        line: String::new(),
        tally: tally(0, 1, 0, 0),
        ..expected(ADDRESS, "the driver's stop failed", Some(ADDRESS))
    };
    assert_eq!(asked, unwritten);
    assert_eq!(
        order.offered, 1,
        "the refused line was counted ahead of the request"
    );
}

/// The making of a port copies its address for its claim and no further, and the loss takes that copy
/// over: the environment's record of the lost port is the claim's own storage, the lost port goes on
/// reading its address from it, and the address stays claimed behind the port's drop. The case counts the
/// allocator's calls of the port's claim against those of a claim alone, in a child process of its own,
/// where no other case claims an address meanwhile.
///
/// The count is taken over the cases' builder, which claims as the attach does: the attach itself needs a
/// port of the native layer, which no case of this file has.
///
/// The case rejects a builder that makes a copy of the address beside its claim, for a loss that may never
/// come, and a record that is a copy made for the loss.
#[test]
fn a_lost_port_s_record_is_its_claim_s_own_storage_and_the_cases_builder_copies_the_address_no_further()
 {
    const ID: &str = "native::containment_no_memory_tests::a_lost_port_s_record_is_its_claim_s_own_storage_and_the_cases_builder_copies_the_address_no_further";
    crate::exact_child::run(ID, DEADLINE, || {
        // A claim stands ahead of both counts, so neither counts the first entry of the set of claims.
        let _standing = PortClaim::take("0000:7e:05.0").expect("premise: the address is free");
        let before = allocations();
        let alone = PortClaim::take("0000:7e:05.1");
        let alone = (allocations() - before, alone.is_some());
        const ADDRESS: &str = "0000:7e:05.2";
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0406, Some(false));
        let supervisor: Arc<dyn Supervisor> = Arc::new(Counted::default());
        let (lease, registration, _) = leased(&mut registration);
        let function = Function::file_backed(dir.path()).unwrap();
        let port = EnaPort::detached(function, None, registration, false, supervisor).leased(lease);
        let before = allocations();
        let port = port.claiming(ADDRESS);
        let claimed = (allocations() - before, port.bdf() == ADDRESS);
        assert_eq!(
            claimed, alone,
            "the allocator's calls of the port's claim, and of a claim alone"
        );
        let mut port = port
            .sharing(env.registrations())
            .driver_stop(|_| -libc::EIO);
        let storage = port.bdf().as_ptr();
        assert_eq!(Port::stop(&mut port), Err(Unproven));
        let named = env.registrations().lost_port();
        assert_eq!(named, Some(ADDRESS));
        assert_eq!(
            named.map(str::as_ptr),
            Some(storage),
            "the record is the claim's own storage"
        );
        assert_eq!(
            (port.bdf(), port.bdf().as_ptr()),
            (ADDRESS, storage),
            "the lost port reads its address from that storage"
        );
        drop(port);
        assert!(
            PortClaim::take(ADDRESS).is_none(),
            "the address stays claimed"
        );
    });
}

/// A port asks its supervisor's two answers at its loss alone, once each, and only where it was lent the
/// writer of its line: not at its making, not where it is lent the writer, and not at its drop. A port
/// that was lent no writer writes no line and asks neither.
///
/// The case rejects a port that asks the answers where it is made or lent, on a start that loses nothing,
/// and one that asks them with no line to state them in.
#[test]
fn a_port_asks_its_supervisor_s_answers_at_its_loss_alone_and_never_without_a_writer() {
    for (address, lent) in [("0000:7e:05.3", false), ("0000:7e:05.4", true)] {
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let dir = Dir::new(0x0406, Some(false));
        let lines = Handoff::over(Kept::default(), "answers-counted", 4, 4096).unwrap();
        let supervisor = Arc::new(Counted::default());
        let asks: Arc<dyn Supervisor> = supervisor.clone();
        let leased = leased(&mut registration);
        let (mut port, _card) = port(&dir, leased, address, Road::DriverStop, None, asks);
        assert_eq!(supervisor.answers(), (0, 0), "{address}: at the making");
        let each = u32::from(lent);
        if lent {
            port.replay_to(&lines);
        }
        assert_eq!(supervisor.answers(), (0, 0), "{address}: lent");
        assert_eq!(Port::stop(&mut port), Err(Unproven), "{address}");
        assert_eq!(supervisor.answers(), (each, each), "{address}: at the loss");
        drop(port);
        let asked = supervisor.asked.load(Ordering::SeqCst);
        assert_eq!(asked, 1, "{address}: the premise, a loss that asked");
        assert_eq!(supervisor.answers(), (each, each), "{address}: at the end");
    }
}

/// A supervisor that counts its requests and whose answer on leaving panics once a case arms it. It counts
/// the calls of that answer from the arming on, and keeps the lines its port's writer had counted as its
/// first request began.
#[derive(Default)]
struct Armed {
    asked: AtomicU32,
    armed: std::sync::atomic::AtomicBool,
    queried: AtomicU32,
    lines: Option<Arc<Handoff>>,
    offered: AtomicU64,
}

impl Supervisor for Armed {
    fn contain(&self) {
        if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
            let counted = self.lines.as_ref().map(|lines| lines.tally());
            let offered = counted.map_or(0, |tally| tally.taken + tally.refused);
            self.offered.store(offered, Ordering::SeqCst);
        }
    }

    fn leaves(&self) -> bool {
        if self.armed.load(Ordering::SeqCst) {
            self.queried.fetch_add(1, Ordering::SeqCst);
            panic!("the supervisor's answer panics");
        }
        false
    }
}

thread_local! {
    /// The entries of the calling thread into the text of [`Unwritable`].
    static UNWRITTEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// An I/O error's payload whose text panics where it is written, and counts each entry ahead of the panic.
#[derive(Debug)]
struct Unwritable;

impl std::fmt::Display for Unwritable {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        UNWRITTEN.with(|entries| entries.set(entries.get() + 1));
        std::panic::panic_any(REASON);
    }
}

impl std::error::Error for Unwritable {}

/// What the panic of a body that drops a port says, of the driver's stop, and of the text of a reset's
/// reason.
const BODY: &str = "the body's check fails";
const STOP: &str = "the driver's stop panics";
const REASON: &str = "the reason's text panics";

/// What goes wrong in the stop that a dropped port's drop makes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// The driver's stop answers a failure: the stop panics nowhere, and the port's loss asks.
    Fails,
    /// The driver's stop panics, ahead of the port's loss.
    StopPanics,
    /// The text of a reset's reason panics where the loss writes it into the line: behind the mark of the
    /// loss and its record, and ahead of the line's offer and of `contain`.
    ReasonPanics,
}

/// How a case comes into its port's drop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// At the end of a body that returns: the dropping thread does not unwind.
    Returns,
    /// In a body that panics: the dropping thread unwinds.
    Unwinds,
    /// At the end of a body that first made the port's stop itself and caught its panic: the port comes to
    /// its drop as that stop left it, on a thread that does not unwind.
    Stopped,
}

/// How the body that dropped a port ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    /// The body returned.
    Returned,
    /// A panic left the body, and says this.
    Panicked(&'static str),
}

/// What a port that was dropped left.
#[derive(Debug, PartialEq, Eq)]
struct Dropped {
    /// The supervisor's count of requests.
    requests: u32,
    /// The lines the port's writer had counted as the first request began: one where the request came
    /// behind the port's line, and none where the drop asked in the place of a loss that panicked ahead of
    /// its line's offer.
    offered: u64,
    /// The calls of the supervisor's answer on leaving from behind the port's lending on.
    queried: u32,
    /// The lost address the port's environment names.
    named: Option<&'static str>,
    /// Whether the port's address is still claimed behind its drop.
    claimed: bool,
    /// The entries into the text of [`Unwritable`] on the dropping thread.
    unwritten: u32,
    /// How the body ended. A panic whose payload is no fixed text, as a failed premise of the body's is,
    /// fails the case where the body is read.
    ended: Ended,
    /// What the port's writer wrote.
    line: String,
}

/// Drops, as `entry` says, a leased port at `address` of an environment's record that holds a receive pool
/// and was lent a writer, whose stop meets `fault`, under a supervisor whose answer on leaving panics from
/// behind the port's lending where `arm` says so, and reads what the drop left.
fn dropped(address: &str, fault: Fault, entry: Entry, arm: bool) -> Dropped {
    let (env, arena) = (Environment::detached(), new_arena());
    let mut registration = ready(&env, &arena);
    let dir = Dir::new(0x0406, Some(false));
    let kept = Kept::default();
    let lines = Arc::new(Handoff::over(kept.clone(), "unshown-dropped", 4, 4096).unwrap());
    let supervisor = Arc::new(Armed {
        lines: Some(Arc::clone(&lines)),
        ..Armed::default()
    });
    let (lease, registration, contained) = leased(&mut registration);
    let asks: Arc<dyn Supervisor> = supervisor.clone();
    let function = Function::file_backed(dir.path()).unwrap();
    let receive = Some(std::ptr::NonNull::dangling());
    let port = EnaPort::detached(function, receive, registration, false, asks)
        .leased(lease)
        .claiming(address)
        .sharing(env.registrations());
    let mut port = match fault {
        Fault::Fails => port.driver_stop(|_| -libc::EIO),
        Fault::StopPanics => port.driver_stop(|_| std::panic::panic_any(STOP)),
        Fault::ReasonPanics => {
            let card = Rc::new(Card::default());
            card.unread.set(Some(|| std::io::Error::other(Unwritable)));
            port.device(card)
        }
    };
    port.contained(contained);
    port.replay_to(&lines);
    supervisor.armed.store(arm, Ordering::SeqCst);
    let entered = UNWRITTEN.with(std::cell::Cell::get);
    let counted = Arc::clone(&supervisor);
    let body = std::panic::AssertUnwindSafe(move || {
        let mut port = port;
        if entry == Entry::Stopped {
            let stop = std::panic::AssertUnwindSafe(|| Port::stop(&mut port));
            let stopped = std::panic::catch_unwind(stop);
            assert!(stopped.is_err(), "premise: the stop panicked");
            let asked = counted.asked.load(Ordering::SeqCst);
            assert_eq!(asked, 0, "premise: the stop came to no request");
        }
        // The port is dropped where the body ends: by its unwind, or at its return.
        if entry == Entry::Unwinds {
            std::panic::panic_any(BODY);
        }
    });
    let ended = match std::panic::catch_unwind(body) {
        Ok(()) => Ended::Returned,
        Err(payload) => match payload.downcast_ref::<&'static str>() {
            Some(said) => Ended::Panicked(said),
            None => std::panic::resume_unwind(payload),
        },
    };
    let claimed = PortClaim::take(address).is_none();
    let (requests, offered, queried) = (
        supervisor.asked.load(Ordering::SeqCst),
        supervisor.offered.load(Ordering::SeqCst),
        supervisor.queried.load(Ordering::SeqCst),
    );
    drop(supervisor);
    let lines = Arc::into_inner(lines).expect("the case alone holds the writer by now");
    let _ = lines.finish(DEADLINE);
    Dropped {
        requests,
        offered,
        queried,
        named: env.registrations().lost_port(),
        claimed,
        unwritten: UNWRITTEN.with(std::cell::Cell::get) - entered,
        ended,
        line: kept.text(),
    }
}

/// What a dropped port at `address` leaves whose one request came behind its line for `why`: the
/// environment names it, its address stays claimed, and the panic that leaves the body says `payload`.
fn asked_behind_its_line(address: &'static str, why: &str, payload: &'static str) -> Dropped {
    Dropped {
        requests: 1,
        offered: 1,
        queried: 0,
        named: Some(address),
        claimed: true,
        unwritten: 0,
        ended: Ended::Panicked(payload),
        line: line(address, why),
    }
}

/// What a dropped port at `address` leaves whose loss panicked in its reason's text, entered once, and
/// whose drop asked in the loss's place: no line was offered or written.
fn asked_by_its_drop(address: &'static str, payload: &'static str) -> Dropped {
    Dropped {
        offered: 0,
        unwritten: 1,
        line: String::new(),
        ..asked_behind_its_line(address, "", payload)
    }
}

/// A port that is dropped on a thread that unwinds, under a supervisor whose answer on leaving panics, is
/// asked for by its drop, once. The port asks the answer where its loss writes the line, behind the mark of
/// the loss and its record: the answer's panic ends the loss ahead of its line, the drop asks in the loss's
/// place, the environment names the port, and the body's panic goes on with its own payload. The answer is
/// called once.
///
/// The case rejects a drop that lets the answer's panic leave with no request, and one that asks the
/// answer again where it asks in the loss's place.
#[test]
fn a_port_whose_supervisor_s_answer_panics_at_its_loss_is_asked_for_by_its_drop_once() {
    const ADDRESS: &str = "0000:7e:02.5";
    let left = dropped(ADDRESS, Fault::Fails, Entry::Unwinds, true);
    let asked_once = Dropped {
        queried: 1,
        unwritten: 0,
        ..asked_by_its_drop(ADDRESS, BODY)
    };
    assert_eq!(left, asked_once);
}

/// A port whose loss panics ahead of its request is asked for by its drop. The port's device registers fail
/// with an error whose text panics where the loss writes it into the line: behind the mark of the loss and
/// its record, and ahead of the line's offer and of `contain`. The text is entered once. The drop, on the
/// thread that unwinds, makes the request once, the environment names the port, its address stays claimed,
/// and the body's panic goes on with its own payload.
///
/// The same holds for a port whose caller made the stop itself and caught its panic: the port comes to its
/// drop lost and not asked, on a thread that does not unwind, and the drop makes the request once, with no
/// panic of its own.
///
/// The case rejects a drop that takes a port which reads lost for one that has asked, a drop that asks
/// only behind a stop of its own, a loss that writes its reason more than once, and a drop that lets the
/// panic of the reason's text leave in the place of the body's. A body that returned and a body that a
/// panic left are two answers: a stop of the caller's that did not panic, or that came to a request, fails
/// the body's own check, whose panic carries no fixed text and so fails the case.
#[test]
fn a_port_whose_loss_panics_ahead_of_its_request_is_asked_for_by_its_drop() {
    const ADDRESS: &str = "0000:7e:02.6";
    let left = dropped(ADDRESS, Fault::ReasonPanics, Entry::Unwinds, false);
    assert_eq!(left, asked_by_its_drop(ADDRESS, BODY));
    const CAUGHT: &str = "0000:7e:04.6";
    let left = dropped(CAUGHT, Fault::ReasonPanics, Entry::Stopped, false);
    let quiet = Dropped {
        ended: Ended::Returned,
        ..asked_by_its_drop(CAUGHT, BODY)
    };
    assert_eq!(left, quiet);
}

/// A stop that panics inside a port's drop ends in one request, whichever way the drop was entered. Where
/// the driver's stop panics, ahead of the port's loss, the drop marks the port lost, records it, offers
/// its line and asks. Where the loss panics in its reason's text, behind the record, the drop asks in the
/// loss's place. Either way the address stays claimed. A drop that was entered on a thread that does not
/// unwind then lets the stop's panic go on with its own payload; one that was entered on a thread that
/// unwinds ends the stop's panic, and the body's goes on.
///
/// The case rejects a drop that runs its stop uncaught on a thread that does not unwind: a panic of the
/// stop then leaves with no record and no request, and with the address given up.
#[test]
fn a_stop_that_panics_in_a_drop_ends_in_one_request_on_either_entry() {
    const PANICKED: &str = "its stop panicked";
    const RETURNS: &str = "0000:7e:04.0";
    let left = dropped(RETURNS, Fault::StopPanics, Entry::Returns, false);
    assert_eq!(left, asked_behind_its_line(RETURNS, PANICKED, STOP));
    const UNWINDS: &str = "0000:7e:04.1";
    let left = dropped(UNWINDS, Fault::StopPanics, Entry::Unwinds, false);
    assert_eq!(left, asked_behind_its_line(UNWINDS, PANICKED, BODY));
    const LOSS: &str = "0000:7e:04.2";
    let left = dropped(LOSS, Fault::ReasonPanics, Entry::Returns, false);
    assert_eq!(left, asked_by_its_drop(LOSS, REASON));
}

/// The cases that stop a port while the test allocator refuses every allocation of the process, each in a
/// child process of its own. They stand in the builds whose allocator can refuse: a test build with debug
/// assertions on.
#[cfg(all(debug_assertions, not(loom)))]
pub(crate) mod refused {
    use std::io::{BufReader, Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use super::{Road, leased, line, port};
    use crate::bind::tool_tests::refuse;
    use crate::exact_child;
    use crate::instrument::{allocations, refuse_every};
    use crate::native::burst::{Port, Unproven};
    use crate::native::containment::ControllerSupervisor;
    use crate::native::ena_reset::DEV_RESET;
    use crate::native::ena_reset::tests::Act;
    use crate::native::env::Environment;
    use crate::native::handoff::tests::{DEADLINE, held, tally};
    use crate::native::handoff::{Handoff, Tally};
    use crate::native::hosted_tests::{pipe, reaches};
    use crate::native::log_tests::{held_destination, the_other_threads_sleep};
    use crate::native::pci_tests::Dir;
    use crate::native::registration_tests::{new_arena, ready};
    use crate::native::watchdog::Supervisor;

    const ENDPOINT: &str = "endpoint-0";

    /// The line a child's writer takes ahead of the refusal, which its thread then stands in the write of.
    const FIRST: &str = "the writer's thread stands in a write\n";

    /// Reads `from` to its end, for a pipe whose every writer has gone.
    fn rest(mut from: impl Read) -> String {
        let mut text = String::new();
        from.read_to_string(&mut text).unwrap();
        text
    }

    /// What one stop under the refusal left.
    #[derive(Debug, PartialEq, Eq)]
    pub(crate) struct Left {
        /// The stop's answer.
        stopped: Result<(), Unproven>,
        /// The frame the controller's side read, empty where none came.
        frame: String,
        /// Whether the refusal was lifted by the controller's side, behind a frame, ahead of the stop's
        /// return.
        lifted: bool,
        /// The lines the port's writer had counted as the controller's side held the frame.
        offered: u64,
        /// The supervisor's calls, whether it wrote a request and whether it was acknowledged.
        asked: (u32, bool, bool),
        /// The lost address the port's environment names.
        lost: Option<&'static str>,
        /// The function's command register.
        command: u16,
        /// The writes of the card's control, and whether the card can still write.
        card: (Vec<Act>, bool),
        /// The writer's counts at its end, and what it wrote.
        written: (Tally, String),
        /// The stopping thread's calls of the allocator from the stop's entry to its return.
        calls: usize,
        /// Whether the function's `reset` holds the byte of the kernel's write.
        reset: bool,
        /// What the native log's destination wrote, where the case set one up.
        native: Option<String>,
    }

    /// Whether the kernel grants the stopping thread its waits.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Waits {
        /// Each wait of the stop is made.
        Granted,
        /// The host's system call policy turns each wait of the stopping thread down: a seccomp filter
        /// of that thread answers `EPERM` for `nanosleep` and `clock_nanosleep`, from just ahead of the
        /// stop for the thread's life.
        TurnedDown,
        /// The stopping thread's reads of the monotonic clock are refused with `EPERM` for the length of
        /// the stop, by the test executable's own `clock_gettime`, and its sleeps are made ([`calls`]).
        #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
        ClockRefused,
        /// The stopping thread's sleeps are answered as the script says for the length of the stop, by the
        /// test executable's own `clock_nanosleep` ([`calls`]).
        #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
        Sleeps(calls::Sleeps),
    }

    /// [`stopped_under`] with each wait of the stop made.
    fn stopped_refused(address: &'static str, road: Road) -> Left {
        stopped_under(address, road, Waits::Granted, |given| given)
    }

    /// [`stopped_under`] with each wait of the stop turned down, on a thread of its own: the filter stays
    /// with the thread that installed it, and the case's thread sleeps again behind the stop.
    fn stopped_with_no_wait(address: &'static str, road: Road) -> Left {
        stopped_wrapped(address, road, |given| given)
    }

    /// [`stopped_with_no_wait`] of a port that asks `wrap` of the case's controller supervisor.
    fn stopped_wrapped(
        address: &'static str,
        road: Road,
        wrap: impl FnOnce(Arc<dyn Supervisor>) -> Arc<dyn Supervisor> + Send + 'static,
    ) -> Left {
        let stopping =
            std::thread::spawn(move || stopped_under(address, road, Waits::TurnedDown, wrap));
        stopping.join().expect("the stopping thread returns")
    }

    /// [`stopped_under`] with the stopping thread's clock refused, or its sleeps scripted, as `waits` says,
    /// on a thread of its own, and what the test executable's two calls counted on that thread.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    fn stopped_scripted(address: &'static str, road: Road, waits: Waits) -> (Left, calls::Counted) {
        let stopping = std::thread::spawn(move || {
            let left = stopped_under(address, road, waits, |given| given);
            (left, calls::counted())
        });
        stopping.join().expect("the stopping thread returns")
    }

    /// Stops a port at `address` that takes `road`, of an environment's record, under the controller
    /// supervisor over two pipes and with a writer lent to it, while the test allocator refuses every
    /// allocation of every thread: from just ahead of the stop until a thread that stands in the
    /// controller's place has read a request's whole frame, or, where no request comes, until the stop has
    /// returned. That thread lifts the refusal behind the frame and acknowledges.
    ///
    /// The case's own threads say that they are ready, each behind its last allocation: the controller's by
    /// a flag it sets ahead of its read, and the writer's by the flag its sink sets inside the write of a
    /// first line, where the case holds it until the stop has returned. On the native road the native log's
    /// destination stands over an error stream that takes no byte, with its own thread inside a write.
    ///
    /// Where `waits` says so, the host's system call policy turns each sleep of the stopping thread down
    /// from just ahead of the refusal, or the thread's reads of the monotonic clock are refused, or its
    /// sleeps answered by a script, from just ahead of the stop to its return. The port asks `wrap` of the
    /// controller supervisor.
    fn stopped_under(
        address: &'static str,
        road: Road,
        waits: Waits,
        wrap: impl FnOnce(Arc<dyn Supervisor>) -> Arc<dyn Supervisor>,
    ) -> Left {
        let mut destination = (road == Road::NativeStop).then(held_destination);
        let (env, arena) = (Environment::detached(), new_arena());
        let mut registration = ready(&env, &arena);
        let (register, capabilities) = super::command(road);
        let dir = Dir::new(register, capabilities);
        let (mut requests, requested) = pipe();
        let (acknowledged, mut acknowledgements) = pipe();
        let (sink, stands, gate, stream) = held();
        let lines = Arc::new(Handoff::over(sink, "unshown-refused", 4, 4096).unwrap());
        let acknowledged = BufReader::new(acknowledged);
        let supervisor = ControllerSupervisor::new(ENDPOINT, requested, acknowledged);
        let supervisor = Arc::new(supervisor.unwrap());
        let asks: Arc<dyn Supervisor> = wrap(supervisor.clone());
        let record = Some(env.registrations());
        let leased = leased(&mut registration);
        // The port alone holds what it asks, so its drop gives up the request pipe's writer.
        let (mut port, card) = port(&dir, leased, address, road, record, asks);
        port.replay_to(&lines);
        let mut writer = &*lines;
        let _ = writer.write(FIRST.as_bytes());
        let ready = Arc::new(AtomicBool::new(false));
        let lifted = Arc::new(AtomicBool::new(false));
        let controller = {
            let (ready, lifted) = (Arc::clone(&ready), Arc::clone(&lifted));
            let lines = Arc::clone(&lines);
            std::thread::spawn(move || {
                // The frame is read into this array and answered from a constant, so the thread asks the
                // allocator for nothing from here on.
                let (mut frame, mut read) = ([0_u8; 64], 0);
                ready.store(true, Ordering::SeqCst);
                while !frame[..read].contains(&b'\n') {
                    match requests.read(&mut frame[read..]) {
                        Ok(took) if took > 0 => read += took,
                        // A read that a signal interrupts is made again: it is no end of the pipe.
                        Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                        _ => break,
                    }
                }
                let counted = lines.tally();
                // The double acts on the request whole: a frame of other bytes is no request to it.
                if frame[..read] == *b"contain endpoint-0\n" {
                    refuse_every(false);
                    lifted.store(true, Ordering::SeqCst);
                    let _ = acknowledgements.write_all(b"contained endpoint-0\n");
                }
                (frame, read, counted.taken + counted.refused)
            })
        };
        let said = reaches(|| ready.load(Ordering::SeqCst) && stands.load(Ordering::SeqCst));
        let slept = reaches(|| {
            the_other_threads_sleep() && {
                std::thread::sleep(Duration::from_millis(2));
                the_other_threads_sleep()
            }
        });
        if let (Some((error, _)), false) = (&destination, said && slept) {
            error.restored();
        }
        assert!(said, "the premise: the case's threads say where they stand");
        assert!(slept, "the premise: the harness's thread sleeps");
        if waits == Waits::TurnedDown {
            for call in [libc::SYS_nanosleep, libc::SYS_clock_nanosleep] {
                refuse(call, libc::EPERM);
            }
        }
        refuse_every(true);
        let before = allocations();
        #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
        calls::script(waits);
        let stopped = Port::stop(&mut port);
        #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
        calls::script(Waits::Granted);
        let calls = allocations() - before;
        refuse_every(false);
        let lifted = lifted.load(Ordering::SeqCst);
        if let Some((error, _)) = &destination {
            error.restored();
        }
        let asked = (
            supervisor.calls(),
            supervisor.requested(),
            supervisor.acknowledged(),
        );
        let (lost, command) = (env.registrations().lost_port(), dir.command());
        // The witness of the kernel's reset is the byte `1` in the function's `reset`; nothing written is
        // an empty file that was read. Any other reading fails the case.
        let reset = match dir.reset_written().as_str() {
            "1" => true,
            "" => false,
            other => panic!("the function's `reset` reads {other:?}"),
        };
        let card = (card.acts(), card.writes());
        drop(port);
        // The request pipe's last writer: the controller's read ends where no frame came.
        drop(supervisor);
        let (frame, read, offered) = controller.join().unwrap();
        drop(gate);
        let lines = Arc::into_inner(lines).expect("the case alone holds the writer by now");
        let written = (lines.finish(DEADLINE), rest(stream));
        let native = destination.as_mut().map(|(error, full)| {
            error.read_behind(*full, |text| text.ends_with("line 0\n"));
            crate::native::log::written();
            error.read_behind(*full, |text| text.ends_with(" native log lines\n"))
        });
        Left {
            stopped,
            frame: String::from_utf8_lossy(&frame[..read]).into_owned(),
            lifted,
            offered,
            asked,
            lost,
            command,
            card,
            written,
            calls,
            reset,
            native,
        }
    }

    /// What a stop that is not shown leaves under the refusal, of a port at `address` whose line names
    /// `why` and whose card shows `card`: the request's frame went out and was acknowledged behind one
    /// call, the writer had counted the first line and the port's as the controller's side held the frame,
    /// the environment names the address, and both lines were written.
    fn unshown(address: &'static str, why: &str, card: (Vec<Act>, bool)) -> Left {
        Left {
            stopped: Err(Unproven),
            frame: "contain endpoint-0\n".to_owned(),
            lifted: true,
            offered: 2,
            asked: (1, true, true),
            lost: Some(address),
            command: 0x0402,
            card,
            written: (tally(2, 0, 2, 0), format!("{FIRST}{}", line(address, why))),
            calls: 0,
            reset: false,
            native: None,
        }
    }

    /// What a stop that is shown leaves under the refusal: no call and no request, no lost address, the
    /// card reset by its two writes and quiet, the writer offered no line but the first, and no call of
    /// the allocator on the stopping thread. `kernel` says which reset showed the stop: the function's
    /// `reset` holds the kernel's write where the kernel's did, and nothing where the device's own did.
    fn shown(kernel: bool) -> Left {
        Left {
            stopped: Ok(()),
            frame: String::new(),
            lifted: false,
            offered: 1,
            asked: (0, false, false),
            lost: None,
            command: 0x0402,
            card: (vec![Act::Control(DEV_RESET), Act::Control(0)], false),
            written: (tally(1, 0, 1, 0), FIRST.to_owned()),
            calls: 0,
            reset: kernel,
            native: None,
        }
    }

    /// A port whose stop is not shown sends its request while the process can get no memory. The port is
    /// one of an environment, whose record of its first lost address it fills on the way, it was lent a
    /// writer, and its driver's stop fails. The frame is `contain endpoint-0`, the line was offered ahead of
    /// it, the stop returns unproven behind the acknowledgement, and the line reached the writer's stream.
    ///
    /// The case rejects a port, and an environment's record, that ask the allocator for anything between
    /// the stop's entry and the request: each such call meets the refusal, which ends the child ahead of
    /// the frame. It rejects a line that is offered behind the request.
    #[test]
    fn a_stop_that_is_not_shown_sends_its_request_while_every_allocation_is_refused() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_stop_that_is_not_shown_sends_its_request_while_every_allocation_is_refused";
        const ADDRESS: &str = "0000:7e:00.6";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_refused(ADDRESS, Road::DriverStop);
            let why = "the driver's stop failed";
            assert_eq!(left, unshown(ADDRESS, why, (vec![], true)));
        });
    }

    /// A port whose stop is shown asks for no containment while the process can get no memory: the stop
    /// answers `Ok` with bus mastering cleared and the card reset and quiet, the supervisor counts no call
    /// and wrote no request, the writer was offered no line, and the environment names no lost address.
    ///
    /// The case rejects a stop that asks its supervisor where its steps were shown, a stop that is shown
    /// with no reset of its card, a shown stop that asks the allocator on its way, and a stop that
    /// takes the kernel's reset where the device's own is shown.
    #[test]
    fn a_stop_that_is_shown_asks_for_no_containment_while_every_allocation_is_refused() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_stop_that_is_shown_asks_for_no_containment_while_every_allocation_is_refused";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_refused("0000:7e:00.7", Road::Shown);
            assert_eq!(left, shown(false));
        });
    }

    /// A port whose device shows no reset of its own is shown stopped by the kernel's reset of its function
    /// while the process can get no memory, and asks for nothing: the second reset is reached.
    ///
    /// The case rejects a first reset whose reason is made through the allocator ahead of the second: the
    /// refusal ends the child there, with the stop that the kernel's reset would have shown unread. It
    /// rejects a stop that is shown with no reset by the kernel: the function's `reset` then holds nothing.
    #[test]
    fn a_reset_the_kernel_shows_proves_the_stop_while_every_allocation_is_refused() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_reset_the_kernel_shows_proves_the_stop_while_every_allocation_is_refused";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_refused("0000:7e:03.0", Road::KernelReset);
            assert_eq!(left, shown(true));
        });
    }

    /// The twin: a port whose reset neither the device nor the kernel shows sends its request while the
    /// process can get no memory, and its line names both reasons.
    ///
    /// The case rejects a reason of either reset that is made through the allocator ahead of the request.
    #[test]
    fn a_reset_nobody_shows_sends_its_request_while_every_allocation_is_refused() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_reset_nobody_shows_sends_its_request_while_every_allocation_is_refused";
        const ADDRESS: &str = "0000:7e:03.1";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_refused(ADDRESS, Road::NoReset);
            let why = "reset in progress stayed clear in DEV_STS for 100ms; the kernel's reset: unsupported";
            let card = (vec![Act::Control(DEV_RESET), Act::Control(0)], true);
            assert_eq!(left, unshown(ADDRESS, why, card));
        });
    }

    /// What a wait that the host's system call policy turns down with `EPERM` reads as in a line.
    const TURNED_DOWN: &str = "permission denied (os error 1)";

    /// The stop of a port at `address` whose wait for Transactions Pending is turned down, under the
    /// supervisor that `wrap` makes of the case's controller supervisor, and beside it what such a stop
    /// leaves: the loss, the line and one acknowledged request. A caller runs it in a child of its own.
    pub(crate) fn pending_wait_turned_down(
        address: &'static str,
        wrap: impl FnOnce(Arc<dyn Supervisor>) -> Arc<dyn Supervisor> + Send + 'static,
    ) -> (Left, Left) {
        let left = stopped_wrapped(address, Road::Pending, wrap);
        let why = format!("the clear of its bus mastering: {TURNED_DOWN}");
        (left, unshown(address, &why, (vec![], true)))
    }

    /// A port whose wait for the function's Transactions Pending is turned down by the host's system call
    /// policy sends its request once, while the process can get no memory: the clear of bus mastering read
    /// back, the pause ahead of the second read of Device Status answers the system's error, and the stop
    /// ends not shown with that error as the clear's reason.
    ///
    /// The case rejects a pause that panics on the answer of its system call: under the refusal the
    /// panic's text ends the child ahead of the port's loss and its request.
    #[test]
    fn a_wait_for_transactions_pending_that_is_turned_down_ends_in_the_request() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_wait_for_transactions_pending_that_is_turned_down_ends_in_the_request";
        const ADDRESS: &str = "0000:7e:03.3";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_with_no_wait(ADDRESS, Road::Pending);
            let why = format!("the clear of its bus mastering: {TURNED_DOWN}");
            assert_eq!(left, unshown(ADDRESS, &why, (vec![], true)));
        });
    }

    /// A port whose wait for the device's own reset is turned down still tries the kernel's reset and then
    /// sends its request once, while the process can get no memory: the reset is written, its first pause
    /// answers the system's error, that walk ends not shown, the kernel's reset is refused for a function
    /// without function-level reset, and the line names both reasons.
    ///
    /// The case rejects a pause of the reset's wait that panics on the answer of its system call, and a
    /// stop that ends at the first reset's wait with the second reset untried.
    #[test]
    fn a_wait_of_the_device_s_reset_that_is_turned_down_is_followed_by_the_kernel_s_reset_and_the_request()
     {
        const ID: &str = "native::containment_no_memory_tests::refused::a_wait_of_the_device_s_reset_that_is_turned_down_is_followed_by_the_kernel_s_reset_and_the_request";
        const ADDRESS: &str = "0000:7e:03.4";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_with_no_wait(ADDRESS, Road::NoReset);
            let why = format!("the reset's wait: {TURNED_DOWN}; the kernel's reset: unsupported");
            let card = (vec![Act::Control(DEV_RESET), Act::Control(0)], true);
            assert_eq!(left, unshown(ADDRESS, &why, card));
        });
    }

    /// A port whose wait for the read-back of the kernel's reset is turned down sends its request once,
    /// while the process can get no memory: the device's own reset ends at its wait, the kernel resets the
    /// function, the card's registers read all ones behind that, and the pause ahead of the next read
    /// answers the system's error. The stop ends not shown, though the kernel's write stands in the
    /// function's `reset` and the card is quiet.
    ///
    /// The case rejects a pause between two reads of the kernel's reset that panics on the answer of its
    /// system call, and a stop that takes a reset it could not read back for a shown one.
    #[test]
    fn a_wait_of_the_kernel_s_reset_that_is_turned_down_ends_in_the_request() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_wait_of_the_kernel_s_reset_that_is_turned_down_ends_in_the_request";
        const ADDRESS: &str = "0000:7e:03.5";
        exact_child::run(ID, DEADLINE, || {
            let left = stopped_with_no_wait(ADDRESS, Road::KernelUnread);
            let wait = format!("the reset's wait: {TURNED_DOWN}");
            let why = format!("{wait}; the kernel's reset: {wait}");
            let card = (vec![Act::Control(DEV_RESET), Act::Control(0)], false);
            let unshown = Left {
                reset: true,
                ..unshown(ADDRESS, &why, card)
            };
            assert_eq!(left, unshown);
        });
    }

    /// The test executable's own `clock_gettime` and `clock_nanosleep`: for a thread that a case names they
    /// refuse its reads of the monotonic clock, or answer its sleeps on that clock by a script, and count
    /// what they answered. Every other call goes to the next definition through `dlsym`, so the module
    /// builds only where the executable links glibc dynamically.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    mod calls {
        use std::cell::Cell;
        use std::sync::OnceLock;

        use super::Waits;

        /// How a thread's relative sleeps on the monotonic clock are answered.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(super) enum Sleeps {
            /// Each sleep answers this number and sleeps nothing.
            Answered(libc::c_int),
            /// The first sleep sleeps nothing, writes half of what it was asked back as the rest, and
            /// answers `EINTR`, as a sleep that a signal interrupts does. Each later sleep is made.
            InterruptedOnce,
        }

        /// What the two calls counted on a thread.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub(super) struct Counted {
            /// The reads of the monotonic clock that were refused.
            pub(super) refused: usize,
            /// The sleeps that a script answered in the kernel's place.
            pub(super) answered: usize,
            /// What the first two sleeps under a script asked for, in nanoseconds.
            pub(super) asked: [i64; 2],
        }

        #[derive(Clone, Copy)]
        struct Scripted {
            clock: bool,
            sleeps: Option<Sleeps>,
            /// The sleeps that came under a script, answered or made.
            came: usize,
            counted: Counted,
        }

        thread_local! {
            static SCRIPTED: Cell<Scripted> = const {
                Cell::new(Scripted {
                    clock: false,
                    sleeps: None,
                    came: 0,
                    counted: Counted {
                        refused: 0,
                        answered: 0,
                        asked: [0; 2],
                    },
                })
            };
        }

        type Reads = unsafe extern "C" fn(libc::clockid_t, *mut libc::timespec) -> libc::c_int;
        type Sleep = unsafe extern "C" fn(
            libc::clockid_t,
            libc::c_int,
            *const libc::timespec,
            *mut libc::timespec,
        ) -> libc::c_int;

        /// The address of the next definition of the C symbol `name`, behind the executable's own.
        fn next(name: &std::ffi::CStr) -> *mut libc::c_void {
            // SAFETY: the symbol name is a NUL-terminated string, and `RTLD_NEXT` is a handle `dlsym`
            // defines.
            let found = unsafe { libc::dlsym(libc::RTLD_NEXT, name.as_ptr()) };
            assert!(
                !found.is_null(),
                "premise: an object loaded behind the executable defines {name:?}"
            );
            found
        }

        /// The test executable exports this definition for calls that resolve `clock_gettime` through its
        /// symbol table, as the standard library's do. A read of `CLOCK_MONOTONIC` on a thread whose clock
        /// a case refuses answers -1 with `EPERM` and writes no time word. Every other read goes to the
        /// next `clock_gettime` definition in the dynamic linker's search order.
        ///
        /// # Safety
        ///
        /// `time` is valid for the write of one `timespec`.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn clock_gettime(
            clock: libc::clockid_t,
            time: *mut libc::timespec,
        ) -> libc::c_int {
            static NEXT: OnceLock<Reads> = OnceLock::new();
            let refused = SCRIPTED.try_with(|scripted| {
                let mut now = scripted.get();
                let refused = now.clock && clock == libc::CLOCK_MONOTONIC;
                now.counted.refused += usize::from(refused);
                scripted.set(now);
                refused
            });
            if refused.unwrap_or(false) {
                // SAFETY: `__errno_location` returns the address of the calling thread's `errno`, which
                // lives as long as the thread.
                unsafe { *libc::__errno_location() = libc::EPERM };
                return -1;
            }
            let read = NEXT.get_or_init(|| {
                // SAFETY: the address is that of the next definition of the C symbol `clock_gettime`, a
                // function of the C ABI with the parameter and return types of `Reads`.
                unsafe { std::mem::transmute::<*mut libc::c_void, Reads>(next(c"clock_gettime")) }
            });
            // SAFETY: the caller guarantees that `time` is valid for the write of one `timespec`, and
            // `clock` and `time` pass unchanged to the resolved function.
            unsafe { read(clock, time) }
        }

        /// The test executable exports this definition for calls that resolve `clock_nanosleep` through
        /// its symbol table, as the crate's sleep of a stop's waits and the standard library's do. A
        /// relative sleep on `CLOCK_MONOTONIC` on a thread whose sleeps a case scripts is answered as
        /// [`Sleeps`] says. Every other sleep goes to the next `clock_nanosleep` definition in the dynamic
        /// linker's search order.
        ///
        /// # Safety
        ///
        /// `request` is valid for the read of one `timespec`, and `remain` is null or valid for the write
        /// of one.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn clock_nanosleep(
            clock: libc::clockid_t,
            flags: libc::c_int,
            request: *const libc::timespec,
            remain: *mut libc::timespec,
        ) -> libc::c_int {
            static NEXT: OnceLock<Sleep> = OnceLock::new();
            let answer = SCRIPTED.try_with(|scripted| {
                let mut now = scripted.get();
                let script = now
                    .sleeps
                    .filter(|_| clock == libc::CLOCK_MONOTONIC && flags == 0)?;
                // SAFETY: the caller guarantees that `request` is valid for the read of one `timespec`.
                let asked = unsafe { *request };
                let nanos = asked.tv_sec * 1_000_000_000 + asked.tv_nsec;
                if let Some(slot) = now.counted.asked.get_mut(now.came) {
                    *slot = nanos;
                }
                now.came += 1;
                let answer = match script {
                    Sleeps::Answered(number) => Some(number),
                    Sleeps::InterruptedOnce if now.counted.answered == 0 => {
                        let rest = nanos / 2;
                        if !remain.is_null() {
                            // SAFETY: the caller guarantees that a `remain` that is not null is valid for
                            // the write of one `timespec`.
                            unsafe {
                                (*remain).tv_sec = rest / 1_000_000_000;
                                (*remain).tv_nsec = rest % 1_000_000_000;
                            }
                        }
                        Some(libc::EINTR)
                    }
                    Sleeps::InterruptedOnce => None,
                };
                now.counted.answered += usize::from(answer.is_some());
                scripted.set(now);
                answer
            });
            if let Ok(Some(answer)) = answer {
                return answer;
            }
            let sleep = NEXT.get_or_init(|| {
                // SAFETY: the address is that of the next definition of the C symbol `clock_nanosleep`, a
                // function of the C ABI with the parameter and return types of `Sleep`.
                unsafe { std::mem::transmute::<*mut libc::c_void, Sleep>(next(c"clock_nanosleep")) }
            });
            // SAFETY: the caller's guarantees for `request` and `remain` pass unchanged to the resolved
            // function, with the clock and the flags.
            unsafe { sleep(clock, flags, request, remain) }
        }

        /// Scripts the calling thread's clock and sleeps as `waits` says, from here on: the clock refused,
        /// the sleeps answered, or both as the kernel has them.
        pub(super) fn script(waits: Waits) {
            SCRIPTED.with(|scripted| {
                scripted.set(Scripted {
                    clock: waits == Waits::ClockRefused,
                    sleeps: match waits {
                        Waits::Sleeps(sleeps) => Some(sleeps),
                        _ => None,
                    },
                    ..scripted.get()
                });
            });
        }

        /// What the two calls counted on the calling thread.
        pub(super) fn counted() -> Counted {
            SCRIPTED.with(|scripted| scripted.get().counted)
        }
    }

    /// A first wait that is refused ends that attempt alone. The device's own reset is written, the sleep
    /// of its first pause answers the system's error, and that walk ends not shown. The kernel then resets
    /// the function, the card reads quiet behind that reset with no pause ahead of the read, and the stop
    /// is shown: nobody is asked, no line is offered, and no address is lost. The test executable's sleep
    /// answers `EPERM` and counts it: one sleep was refused.
    ///
    /// The case rejects a stop that takes a wait which was refused for the stop's end and asks with the
    /// second reset untried. Its count rejects a run in which no wait was refused, which the kernel's
    /// reset would show as well.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    #[test]
    fn a_wait_of_the_device_s_reset_that_is_turned_down_asks_nobody_where_the_kernel_s_reset_shows_the_stop()
     {
        const ID: &str = "native::containment_no_memory_tests::refused::a_wait_of_the_device_s_reset_that_is_turned_down_asks_nobody_where_the_kernel_s_reset_shows_the_stop";
        exact_child::run(ID, DEADLINE, || {
            let refused = Waits::Sleeps(calls::Sleeps::Answered(libc::EPERM));
            let (left, counted) = stopped_scripted("0000:7e:03.6", Road::KernelReset, refused);
            assert_eq!((left, counted.answered), (shown(true), 1));
        });
    }

    /// A port whose thread is refused its reads of the monotonic clock, and granted its sleeps, stops as
    /// it stops with the clock granted, while the process can get no memory: each wait of the stop sleeps
    /// and reads no clock, the device's own reset is shown, and nobody is asked.
    ///
    /// The case rejects a wait that reads the clock and takes a refused read for its end: the stop then
    /// ends not shown behind a device that was quiet, and asks for a containment that a sleep would have
    /// spared.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    #[test]
    fn a_clock_that_is_refused_ends_no_wait_of_a_stop_whose_sleeps_are_granted() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_clock_that_is_refused_ends_no_wait_of_a_stop_whose_sleeps_are_granted";
        exact_child::run(ID, DEADLINE, || {
            let (left, counted) =
                stopped_scripted("0000:7e:06.0", Road::Shown, Waits::ClockRefused);
            assert_eq!((left, counted), (shown(false), calls::Counted::default()));
        });
    }

    /// A sleep of the stop that a signal interrupts once is slept out: the first pause of the device's own
    /// reset asks for a millisecond, is interrupted with half of it left, and the next sleep asks for that
    /// half. The stop goes on as with no signal and is shown, while the process can get no memory.
    ///
    /// The case rejects a pause that takes an interruption for its end, which reads the register ahead of
    /// its time, and one that hands the interruption back as an error, which ends the wait not shown.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    #[test]
    fn a_sleep_that_is_interrupted_once_is_slept_out_and_the_stop_is_shown() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_sleep_that_is_interrupted_once_is_slept_out_and_the_stop_is_shown";
        exact_child::run(ID, DEADLINE, || {
            let interrupted = Waits::Sleeps(calls::Sleeps::InterruptedOnce);
            let (left, counted) = stopped_scripted("0000:7e:06.1", Road::Shown, interrupted);
            let slept_out = calls::Counted {
                refused: 0,
                answered: 1,
                asked: [1_000_000, 500_000],
            };
            assert_eq!((left, counted), (shown(false), slept_out));
        });
    }

    /// A sleep that answers what is no error number of the kernel ends the wait as a refused sleep does,
    /// while the process can get no memory: the pause of the wait for Transactions Pending answers -1, the
    /// stop ends not shown with a fixed error as the clear's reason, and the port asks once.
    ///
    /// The case rejects a pause that panics on an answer it does not know, and one that makes a text for
    /// it: under the refusal either ends the child ahead of the port's loss and its request.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    #[test]
    fn a_sleep_that_answers_no_error_number_ends_in_the_request() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_sleep_that_answers_no_error_number_ends_in_the_request";
        const ADDRESS: &str = "0000:7e:06.5";
        exact_child::run(ID, DEADLINE, || {
            let unknown = Waits::Sleeps(calls::Sleeps::Answered(-1));
            let (left, counted) = stopped_scripted(ADDRESS, Road::Pending, unknown);
            let why = "the clear of its bus mastering: invalid data";
            let unshown = unshown(ADDRESS, why, (vec![], true));
            assert_eq!((left, counted.answered), (unshown, 1));
        });
    }

    /// The sleep of a stop's waits, by itself: a sleep of no time makes no call; an interrupted sleep asks
    /// again for the rest that the call left and for nothing more; an error number of the kernel comes back
    /// as that number; and any other answer comes back as a fixed error with no number.
    ///
    /// The case rejects a sleep that asks for its whole time again behind an interruption, and one that
    /// takes a number outside the kernel's for an error of the system.
    #[cfg(all(target_env = "gnu", not(target_feature = "crt-static"), not(miri)))]
    #[test]
    fn the_sleep_of_a_stop_s_waits_asks_for_the_rest_behind_an_interruption_and_hands_each_other_answer_back()
     {
        use std::io::ErrorKind;

        use crate::native::pci::slept;

        let under = |sleeps: Option<calls::Sleeps>, time: Duration| {
            let row = move || {
                if let Some(sleeps) = sleeps {
                    calls::script(Waits::Sleeps(sleeps));
                }
                let slept = slept(time).map_err(|error| (error.kind(), error.raw_os_error()));
                (slept, calls::counted())
            };
            std::thread::spawn(row).join().expect("the row's thread")
        };
        let counted = |answered, asked| calls::Counted {
            refused: 0,
            answered,
            asked,
        };
        let millis = Duration::from_millis;
        let refused = calls::Sleeps::Answered(libc::EPERM);
        assert_eq!(
            under(Some(refused), Duration::ZERO),
            (Ok(()), counted(0, [0, 0])),
            "no time"
        );
        assert_eq!(
            under(Some(calls::Sleeps::InterruptedOnce), millis(10)),
            (Ok(()), counted(1, [10_000_000, 5_000_000])),
            "interrupted once"
        );
        assert_eq!(
            under(Some(refused), millis(10)),
            (
                Err((ErrorKind::PermissionDenied, Some(libc::EPERM))),
                counted(1, [10_000_000, 0])
            ),
            "refused"
        );
        for unknown in [-1, 4096, libc::c_int::MAX] {
            assert_eq!(
                under(Some(calls::Sleeps::Answered(unknown)), millis(10)),
                (
                    Err((ErrorKind::InvalidData, None)),
                    counted(1, [10_000_000, 0])
                ),
                "an answer of {unknown}"
            );
        }
        assert_eq!(
            under(None, millis(1)),
            (Ok(()), counted(0, [0, 0])),
            "the kernel's own sleep"
        );
    }

    /// A line that the native layer logs on the stopping thread gets no memory, is dropped and counted, and
    /// the request goes out. The port's driver is the native one, whose stop refuses the port's ID and logs
    /// that refusal as an error through the process's installed destination: the stream's hook runs on the
    /// stopping thread, under the refusal. The stop returns unproven behind the acknowledged request, and
    /// the destination then writes the count of the dropped line in the line's place.
    ///
    /// The case rejects a hook that copies a line for the queue through a call that cannot fail, which ends
    /// the child ahead of the port's loss and its request. The line is the ethdev layer's, for an ID that
    /// names no port: the ENA driver's own logger runs over a probed card alone, and no case opens one.
    ///
    /// The stopping thread asks the allocator once for each part it logs, for the queue's copy, and for
    /// nothing else: its calls over the stop are the count of dropped lines that the destination writes.
    /// That rejects a stop that asks for more than its native lines' copies and survives it.
    #[test]
    fn a_native_line_on_the_stopping_thread_is_dropped_and_the_request_goes_out() {
        const ID: &str = "native::containment_no_memory_tests::refused::a_native_line_on_the_stopping_thread_is_dropped_and_the_request_goes_out";
        const ADDRESS: &str = "0000:7e:03.2";
        exact_child::run(ID, DEADLINE, || {
            let mut left = stopped_refused(ADDRESS, Road::NativeStop);
            let native = left.native.take().expect("the destination's text");
            let calls = std::mem::take(&mut left.calls);
            let why = "the driver's stop failed";
            assert_eq!(left, unshown(ADDRESS, why, (vec![], true)));
            let dropped = native
                .strip_prefix("line 0\nkestrike: dropped ")
                .and_then(|rest| rest.strip_suffix(" native log lines\n"))
                .and_then(|count| count.parse::<usize>().ok());
            assert!(dropped.is_some_and(|dropped| dropped > 0), "{native:?}");
            assert_eq!(Some(calls), dropped, "a call for each part logged");
        });
    }
}
