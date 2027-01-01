//! The duties' tenure over the simulated rig: its passes, its refusals ahead of the store and at the connect, the bound
//! and the clock of its open, and what it leaves of its driver.

use std::cell::Cell;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::LocalKey;
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::super::cell::cap::Capped;
use super::super::cell::ops::{Op, Outcome};
use super::super::cell::owner::{CellRig, Cut, MARKED, Refused, Shape};
use super::super::cell::sim::Sim;
use super::super::gated::owner::{BOUNDS, DEADLINE_FLOOR_US, WINDOW_US, boot_ticks};
use super::client::{Flight, Objects};
use super::client_tests::{SEED, frames, mixed, now_us, planned, request, watched_within};
use super::sizing::{Asked, Cased, Plan, RECORD};
use super::sizing_tests::{asked, hosted, relaid, repooled, small};
use super::tenure::{Adapter, OWN, TICKS, journal, linked, tenure, timed};
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT};
use crate::failover::fresh::tests::{local_record, own};
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{ShardRecord, Suffix, attachment_key};
use crate::host::Exit;
use crate::host::fencer::KEEPS_COMMAND;
use crate::net::Kind;
use crate::net::ownership::Shard;
use crate::soak::{FAULT, Fault, STORE_DIR};
use crate::storage::cache::INTERPOSE_AFTER_ISSUE;
use crate::storage::device::sim::{SimControl, SimDisk, Unwind};
use crate::storage::gate_fixture::{Control, Reserving, foreign, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{
    Crc32c, DeviceStatus, Disk, INLINE_RECOVERY, PARK_RECOVERY, PoolKind, PoolSpec, RefusalReason,
    ReservationLimits,
};

/// A step that a case has the double take once.
type Act = Cell<Option<Box<dyn FnOnce()>>>;

fn act(step: impl FnOnce() + 'static) -> Act {
    Cell::new(Some(Box::new(step)))
}

/// The simulated rig's driver behind a double that adds reservation commands, which the simulated device has none of.
pub(super) struct Doubled {
    control: Control,
    pair: Pair,
    limits: ReservationLimits,
    /// Whether the double takes its rig for the records' volume. The simulated medium has none of its own.
    bound: bool,
    /// Whether the double answers that its rig holds a start that did not settle. The simulated rig has no such record.
    latched: Rc<Cell<bool>>,
    /// Runs where the tenure asks its limits a second time, behind its look at the store's name and ahead of its claim
    /// of that name.
    claimed: Act,
    /// Runs where the tenure asks its pair a second time, at its connect, behind the store's first records.
    connected: Act,
    asked: [Cell<bool>; 2],
}

pub(super) fn doubled() -> Doubled {
    Doubled {
        control: registry(),
        pair: own(),
        limits: limits(),
        bound: true,
        latched: Rc::default(),
        claimed: Cell::new(None),
        connected: Cell::new(None),
        asked: Default::default(),
    }
}

/// The limits that the double advertises, in microseconds of the turn clock. The preempt's timeout is half the
/// authority's window, and the Report's is the longest under it that the bounds take, since the window has to pass twice
/// that timeout. The double's device ends a command at the owner's next turn, so a deadline passes only while a loaded
/// host runs that thread not at all.
pub(super) fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, WINDOW_US / 2 - 1, WINDOW_US / 2).unwrap()
}

fn capped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

impl<'a> Adapter<'a, Sim<'a>> for Doubled {
    type Disk = Capped<Reserving>;

    fn limits(&self) -> ReservationLimits {
        if self.asked[0].replace(true)
            && let Some(claimed) = self.claimed.take()
        {
            claimed();
        }
        self.limits
    }

    fn pair(&self) -> Pair {
        if self.asked[1].replace(true)
            && let Some(connected) = self.connected.take()
        {
            connected();
        }
        self.pair
    }

    fn unproven(&self, rig: &Sim<'a>) -> bool {
        rig.contained > 0 || rig.attached() || self.latched.get()
    }

    fn binds(&self, _: &Sim<'a>, _: &FreshRecords<'_>) -> Result<(), String> {
        let refused = || "another volume than the records bind".to_owned();
        self.bound.then_some(()).ok_or_else(refused)
    }

    fn wrap(&self, disk: Capped<SimDisk>) -> Capped<Reserving> {
        let bytes = disk.geometry().capacity;
        let doubled = reserving_as(disk.into_inner(), &self.control, self.pair, 1);
        capped(doubled.with_limits(self.limits), bytes)
    }

    fn unwrap(&self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        let bytes = disk.geometry().capacity;
        capped(disk.into_inner().into_disk(), bytes)
    }
}

/// A case whose tenure does not end as the case expects asks it to stop at the first serving turn this long behind the
/// first one. What the case waits for is no pass behind it.
pub(super) const WAIT: Duration = Duration::from_secs(30);
/// Eleven seconds of the turn clock, in microseconds: past the ten of the open's bound.
const PAST: u64 = 11_000_000;

/// The shape of a small rig: 24 keys of the workload's largest class on 64 MiB.
pub(super) fn shape() -> Shape {
    hosted(&small(24, &[(48, 241_011)], RECORD).unwrap(), &[24])
}

/// The bound of a case whose tenure ends by itself, counted from the first look.
struct Bound {
    within: Duration,
    since: Option<Instant>,
    passed: bool,
}

impl Bound {
    fn of(within: Duration) -> Self {
        Self {
            within,
            since: None,
            passed: false,
        }
    }

    /// Whether this look or one ahead of it found the bound passed. The watch of a case looks in each of its calls and
    /// stops the tenure at it, and the case looks once more behind the tenure's end, since that end can come in the turn
    /// of the stop or behind it and read as the one that the case expects.
    fn passed(&mut self) -> bool {
        let since = *self.since.get_or_insert_with(Instant::now);
        self.passed |= since.elapsed() > self.within;
        self.passed
    }
}

/// What a case does to the turn clock of its thread, at the source that the tenure reads.
#[derive(Debug, Clone, Copy)]
enum Plant {
    /// One reading fails.
    Fails,
    /// Every reading fails.
    StaysFailed,
    /// Every reading reads this many microseconds later.
    Later(u64),
    /// Every reading from the thread's reading of this number on reads [`PAST`] later.
    PastFrom(u32),
    /// One reading unwinds.
    Unwinds,
}

thread_local! {
    /// The thread's plant, and the number of the tenure's own reading that it begins at.
    static PLANT: Cell<Option<(u32, Plant)>> = const { Cell::new(None) };
    /// The readings of the thread's turn clock through [`planted`].
    static READINGS: Cell<u32> = const { Cell::new(0) };
}

fn planted() -> Option<u64> {
    READINGS.set(READINGS.get() + 1);
    let ticks = boot_ticks();
    let begun = PLANT.get().filter(|(from, _)| OWN.get() >= *from);
    match begun.map(|(_, plant)| plant) {
        None => ticks,
        Some(Plant::StaysFailed) => None,
        Some(Plant::Later(us)) => ticks.map(|ticks| ticks + us * 1_000),
        Some(Plant::PastFrom(reading)) => ticks.map(|ticks| match READINGS.get() >= reading {
            true => ticks + PAST * 1_000,
            false => ticks,
        }),
        Some(Plant::Fails) => {
            PLANT.set(None);
            None
        }
        Some(Plant::Unwinds) => {
            PLANT.set(None);
            panic!("a planted reading of the turn clock")
        }
    }
}

/// Has the thread's tenures read [`planted`] for as long as it lives, and puts the boot clock back also where its case
/// fails.
struct Clocked;

impl Clocked {
    fn by(plant: Option<(u32, Plant)>) -> Self {
        PLANT.set(plant);
        TICKS.set(planted);
        Self
    }
}

impl Drop for Clocked {
    fn drop(&mut self) {
        TICKS.set(boot_ticks);
        PLANT.set(None);
    }
}

/// Clears a flag of the thread at its drop, also where its case fails.
struct Cleared(&'static LocalKey<Cell<bool>>);

impl Drop for Cleared {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// While the tenure serves, the owner's report names a new checkpoint of the tenure's session twice, the second by a
/// later capture, and the tenure then ends clean. The case calls no capture and no Publish: with no capture policy the
/// report names none, and the case fails [`WAIT`] behind its first serving turn. A second name that comes behind that
/// bound fails it too. The pool stays empty, so each pass publishes a cut with no entry. The passes behind the first come
/// due by the time ceiling in the start commit's tree and by an owed publication in this one, where the duties start a pass
/// at the ceiling only over a change.
///
/// The first serving turn arms the scripted store's refusal of a write on this thread, the owner's. The refusal stands
/// armed at the tenure's end, so no write that the store's client was asked for behind that turn ran on this thread. A
/// Publish writes the shard record through that client, which the lane alone holds.
#[test]
fn the_duties_own_passes_name_new_checkpoints_of_the_tenure_by_publishes_off_the_owner_s_thread() {
    let plan = Plan::new(&shape(), &[24], 24, 8).unwrap();
    let (mut named, mut captures) = (Vec::new(), None);
    let ended = watched_within(WAIT, &plan, &mut |_| {}, &mut |turn| {
        if captures.is_none() {
            FAULT.set(Some(Fault::WriteRefused));
        }
        captures = Some((turn.captures.refused, turn.captures.abandoned));
        if turn.behind
            && let Some(checkpoint) = turn.checkpoint()
            && checkpoint.session == turn.session
            && named.last() != Some(&checkpoint)
        {
            named.push(checkpoint);
            turn.owed.set(true);
        }
        named.len() == 2
    });
    let armed = FAULT.take();
    println!(
        "the duties' refused and abandoned captures: {captures:?}; the checkpoints: {named:?}"
    );
    assert_eq!(ended, (Ok(Exit::Stopped), true), "two checkpoints in time");
    assert!(
        named[1].capture > named[0].capture,
        "one capture named twice: {named:?}"
    );
    assert!(
        matches!(captures, Some((Some(_), Some(_)))),
        "the duties hold no capture policy: {captures:?}"
    );
    assert_eq!(
        armed,
        Some(Fault::WriteRefused),
        "the owner's thread ran a write of the serving tenure's store client"
    );
}

/// A write of the metadata area that ends otherwise than written ends a tenure's second use of its slots, and the case
/// plants that end at the first turn. A layout of `slots` checkpoint slots then takes as many passes, since each pass
/// writes a slot of its own and none is freed. The start behind them finds no slot and is the tenure's one refused
/// start. The tenure ends there as a fault, behind its driver's stop, where nobody asked it to stop. The store then
/// names the last pass's checkpoint: the captures count from one, and none was abandoned. Three slots are the least
/// that a layout holds, and four are not.
/// The pool stays empty, so the passes behind the first come due by the time ceiling in the start commit's tree and by an
/// owed publication in this one, where the duties start a pass at the ceiling only over a change.
#[test]
fn a_tenure_that_spent_its_checkpoint_slots_ends_as_a_fault() {
    let shape = shape();
    for slots in [3, 4] {
        let setup = owner_setup();
        let plan = Plan::new(&shape, &[24], 24, slots).unwrap();
        let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
        assert_eq!(plan.layout().slots, slots);
        let mut rig = Sim::shaped(&arena, &shape);
        let stop = AtomicBool::new(false);
        let (mut captures, mut bound) = (None, Bound::of(WAIT));
        let ended = tenure(
            &mut rig,
            &doubled(),
            (&plan, owner_records(&setup)),
            &stop,
            &mut |turn| {
                captures = Some((turn.captures.refused, turn.captures.abandoned));
                turn.stray();
                turn.owed.set(true);
                stop.store(bound.passed(), Ordering::Release);
            },
        );
        assert!(!bound.passed(), "{ended:?} behind the case's bound");
        let spent = Exit::Fault("the duties stand at a bound of the plan".to_owned());
        assert_eq!((ended, captures), (Ok(spent), Some((Some(1), Some(0)))));
        assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
        let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
        let record = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        let named = record.value().checkpoint.map(|named| named.capture);
        assert_eq!(named, Some(slots), "the last checkpoint in the store");
    }
}

/// Duties whose open stopped start no pass, and no bound of the plan latches with it. A layout of 32 units is one that
/// no plan makes: behind its three slots it leaves fewer blocks than the 64 of one suffix step, so the first view stops
/// the open. The tenure ends as a fault behind its driver's stop, where nobody asked it to stop. Without that it would
/// serve until the case asks, and end as stopped.
///
/// The end is a pass inside the case's bound alone. Under a bound of no time the first call of the watch stops the tenure,
/// and the same turn still ends it as the same fault, or a stop comes ahead of it. Either end is found behind the bound.
#[test]
fn a_tenure_whose_duties_open_stopped_ends_as_a_fault() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 3).unwrap();
    let plan = plan.cased(Cased::PrefixOfThirtyTwo);
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    for (within, late) in [(WAIT, false), (Duration::ZERO, true)] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let (stop, mut bound) = (AtomicBool::new(false), Bound::of(within));
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {
            stop.store(bound.passed(), Ordering::Release);
        });
        assert_eq!(bound.passed(), late, "{ended:?} within {within:?}");
        if !late {
            let stopped = Exit::Fault("the duties' open stopped".to_owned());
            assert_eq!(ended, Ok(stopped));
        }
        assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
    }
}

/// An owner that a Report shows holding no reservation withdraws, names no exit while its authority stands open, and
/// starts no pass. From the first watched turn on, the device's Reports show the tenure's pair registered and nobody
/// holding. The tenure ends as a fault that names the withdrawal, behind its driver's stop, where nobody asked it to
/// stop. Without that it would serve on with no pass, and end as stopped once asked.
#[test]
fn a_tenure_whose_owner_withdrew_ends_as_a_fault() {
    let setup = owner_setup();
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let mut rig = Sim::shaped(&arena, &shape);
    let doubled = doubled();
    let (stop, mut bound) = (AtomicBool::new(false), Bound::of(WAIT));
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled, (&plan, records), &stop, &mut |_| {
        let mut registry = doubled.control.borrow_mut();
        (registry.entries.iter_mut()).for_each(|entry| entry.holder = false);
        stop.store(bound.passed(), Ordering::Release);
    });
    assert!(!bound.passed(), "{ended:?} behind the case's bound");
    let withdrew = Exit::Fault("the owner withdrew, Some(Unheld)".to_owned());
    assert_eq!(ended, Ok(withdrew));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
}

/// A thread that comes to run a lane or a helper's job itself behind the tenure's first check ends the tenure as a fault
/// behind its driver's stop. The rig's start of the driver sets the flag ahead of the lane's start, and then no turn is
/// watched. The first call of the watch sets it ahead of the capture pool's start, and then neither the duties' turn
/// behind that call nor a second call runs. `stop` stands unset, so a tenure that took no notice would serve on with the
/// encode on the owner's thread.
#[test]
fn a_thread_that_comes_to_run_a_helper_s_job_itself_ends_the_tenure() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    for flag in [&INLINE_RECOVERY, &PARK_RECOVERY] {
        for at_start in [true, false] {
            let setup = owner_setup();
            let mut rig = Sim::shaped(&arena, &shape);
            let _cleared = Cleared(flag);
            if at_start {
                rig.watch = Some(Box::new(|started| flag.set(started.is_some())));
            }
            let (stop, mut watched) = (AtomicBool::new(false), 0);
            let records = owner_records(&setup);
            let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {
                watched += 1;
                flag.set(true);
                stop.store(watched > 1_000, Ordering::Release);
            });
            let itself = "the thread runs a lane or a helper's job itself".to_owned();
            assert_eq!(ended, Ok(Exit::Fault(itself)));
            assert_eq!(watched, u32::from(!at_start));
            assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
        }
    }
}

/// A turn clock that does not read ends the tenure in words. The failure is at the source that the tenure reads.
///
/// - Its first own reading comes ahead of the store, so that failure is a cut that leaves none.
/// - The second comes behind the seed and ahead of the driver, so that failure is a cut over a store.
/// - The third comes behind the bring-up, with the driver live, so that failure is a fault at the first turn and one
///   stop. So is an unwind of that reading, which is one of the duties' set-up.
/// - A clock that stays failed from the third on also fails the drain's readings. The owner that cannot drain stays with
///   the rig, no stop is counted, and the cut reads unproven.
///
/// `stop` stands from the start, so a tenure that took no notice would end as stopped.
#[test]
fn a_turn_clock_that_does_not_read_ends_the_tenure_in_words() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let unread = || "the boot clock does not read".to_owned();
    let fault = |why: String| Ok(Exit::Fault(why));
    for (own, plant, end, stops, stored) in [
        (1, Plant::Fails, Err(Cut::new(unread())), 0, false),
        (2, Plant::Fails, Err(Cut::new(unread())), 0, true),
        (3, Plant::Fails, fault(unread()), 1, true),
        (
            3,
            Plant::Unwinds,
            fault("the duties' setup unwound".to_owned()),
            1,
            true,
        ),
    ] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
        let _clocked = Clocked::by(Some((own, plant)));
        let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
        assert_eq!(ended, end, "{plant:?} at {own}");
        assert!(PLANT.get().is_none(), "{plant:?} at {own} was not read");
        let left = (rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (stops, 0, false), "{plant:?} at {own}");
        assert_eq!(setup.state.join(STORE_DIR).exists(), stored);
    }
    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &shape);
    let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
    let _clocked = Clocked::by(Some((3, Plant::StaysFailed)));
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
    let cut = ended.expect_err("a drain with no clock");
    assert!(cut.what.starts_with("shutdown: "), "{cut:?}");
    assert_eq!((cut.unproven, rig.stops, rig.contained), (true, 0, 1));
}

/// The threads of this process that check the bodies of an owner whose own thread has the name `owner-` and `name`, four
/// letters.
fn checkers(name: &str) -> usize {
    let named = format!("body-check-{name}");
    let tasks = std::fs::read_dir("/proc/self/task").unwrap();
    let comm = |task: std::io::Result<std::fs::DirEntry>| {
        std::fs::read_to_string(task.ok()?.path().join("comm")).ok()
    };
    let comms = tasks.filter_map(comm);
    comms.filter(|comm| comm.trim_end() == named).count()
}

/// Whether none of those threads stands within a second. A joined one can stand in the list for a moment.
fn unchecked(name: &str) -> bool {
    let mut bound = Bound::of(Duration::from_secs(1));
    while checkers(name) > 0 {
        if bound.passed() {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

/// An owner that stays with the rig leaves no thread of its checks behind, which would turn on its CPU for as long as the
/// process lives, and nothing in the link, whose references to its buffers nobody would give back. The turn clock fails for
/// good in two places:
///
/// - at the tenure's own reading behind the bring-up, ahead of the first turn;
/// - behind the last call of the watch, which stops the tenure while a get's data stands in the link. The teardown's first
///   reading is then the failed one, so the teardown never comes to the reading at which it drops what the link holds.
///
/// Each ends with the owner contained and no word of a thread that runs on. The thread's name tells the checks of this
/// case's owner from those of another case. This tree's owner has one such thread where its plan states it, which the case
/// counts while the tenure serves, and the start tree's has none.
#[test]
fn a_kept_owner_leaves_no_thread_of_its_checks_and_nothing_in_the_link() {
    let kept = std::thread::Builder::new().name("owner-kept".to_owned());
    let run = || {
        let sized = mixed(4);
        let plan = planned(&sized);
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        for own in [Some(3), None] {
            let setup = owner_setup();
            let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
            let mut rig = Sim::shaped(&arena, plan.shape());
            let (stop, records) = (AtomicBool::new(own.is_some()), owner_records(&setup));
            let _clocked = Clocked::by(own.map(|own| (own, Plant::StaysFailed)));
            let (mut op, mut standing, mut bound) = (Op::Fill, None, Bound::of(WAIT));
            let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
                let mut client = turn.client.borrow_mut();
                assert!(!bound.passed(), "no stop inside the case's bound");
                let arrived = frames(&client.net, 0);
                if arrived.iter().any(|frame| frame.kind == Kind::Data) {
                    if turn.behind {
                        let held = client.net.borrow().nic_held();
                        let threads = turn.check_threads().unwrap_or(0);
                        assert_eq!(checkers("kept"), threads, "the checks' threads");
                        standing = Some(held);
                        PLANT.set(Some((0, Plant::StaysFailed)));
                        stop.store(true, Ordering::Release);
                    }
                    return;
                }
                let now = now_us();
                if client.ready() && client.in_flight() == 0 {
                    client.start((now, now), request(op, 2), objects).unwrap();
                }
                let end = &mut |flight: Flight, outcome, _| {
                    match (flight.request.op, outcome) {
                        (Op::Fill, Outcome::Acked) => op = Op::Get,
                        other => assert_eq!(other, (Op::Fill, Outcome::Refused)),
                    }
                    Ok(())
                };
                client.turn(&mut || Some(now), end).unwrap();
            });
            let cut = ended.expect_err("a teardown with no clock");
            let stated = cut.what.starts_with("shutdown: ") && !cut.what.contains("run on");
            assert!(stated, "{cut:?}");
            assert_eq!((cut.unproven, rig.stops, rig.contained), (true, 0, 1));
            assert_eq!(standing.is_some(), own.is_none(), "{standing:?}");
            assert!(standing.is_none_or(|held| held > 0), "{standing:?}");
            assert!(unchecked("kept"), "a thread of the checks at {own:?}");
            assert_eq!(linked(), Some((0, 0)), "what the link holds at {own:?}");
        }
    };
    kept.spawn(run).unwrap().join().unwrap();
}

/// The open's ten seconds count from behind the seed, and each reading of the open's clock holds them. The turn clock
/// reads eleven seconds later from one step of the open on:
///
/// - from the tenure's reading behind the seed on, as a seed that took that long would leave it. The open counts from
///   that reading, so the tenure serves and stops when asked.
/// - from the connect on, ahead of the fencer's first reading. That reading ends the recovery, and the tenure stops the
///   driver that no command is under way on, with a cut that names the bound and reads proven.
/// - from the reading behind the bring-up on, whose last poll came live with no later reading of its own. The tenure
///   ends as a fault behind one stop with no turn watched.
#[test]
fn the_open_s_bound_counts_from_behind_the_seed_and_holds_at_each_reading() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let run = |own: Option<u32>| {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
        let _clocked = Clocked::by(own.map(|own| (own, Plant::Later(PAST))));
        let doubled = Doubled {
            connected: match own {
                Some(_) => Cell::new(None),
                None => act(|| PLANT.set(Some((0, Plant::Later(PAST))))),
            },
            ..doubled()
        };
        let mut watched = false;
        let ended = tenure(&mut rig, &doubled, (&plan, records), &stop, &mut |_| {
            watched = true;
        });
        let left = (rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (1, 0, false), "{ended:?}");
        (ended, watched)
    };
    assert_eq!(run(Some(2)), (Ok(Exit::Stopped), true));
    let (ended, watched) = run(None);
    let cut = ended.expect_err("a recovery past the bound");
    let named = cut.what.starts_with("recover: ") && cut.what.ends_with(", past the open's bound");
    assert!(named, "{cut:?}");
    assert_eq!((cut.unproven, watched), (false, false));
    let late = "the owner came live past the open's bound".to_owned();
    assert_eq!(run(Some(3)), (Ok(Exit::Fault(late)), false));
}

/// The serving loop reads its turn clock once between the hooks of two turns, on either tree. The tenure rests on it at
/// its teardown: a reading with no hook since the one before it stands behind the last turn, and there the tenure drops
/// what the link holds toward the client. A loop that read twice would drop the owner's datagrams while it serves.
///
/// Each turn calls the watch twice, ahead of the duties' turn and behind it. The case counts the two apart and stops at
/// the hundredth of either, so a tenure that leaves one of them out fails the case. It also holds each call to where it
/// stands in its turn, and not to its label alone: the call ahead of the duties' turn is the first one behind a reading of
/// the loop's clock, and the one behind that turn follows it with no reading between. A tenure that names each call for the
/// other has the same counts and fails at its first call. So does one that serves past the case's bound.
#[test]
fn the_serving_loop_reads_its_clock_once_between_two_hooks() {
    let setup = owner_setup();
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let mut rig = Sim::shaped(&arena, &shape);
    let (stop, records) = (AtomicBool::new(false), owner_records(&setup));
    let _clocked = Clocked::by(None);
    let (mut read, mut calls, mut bound) = (None, [0, 0], Bound::of(WAIT));
    let mut last = None;
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
        let readings = READINGS.get();
        match turn.behind {
            false => assert_ne!(Some(readings), last, "no reading ahead of a first call"),
            true => assert_eq!(Some(readings), last, "a reading ahead of a second call"),
        }
        last = Some(readings);
        if !turn.behind
            && let Some(last) = read.replace(readings)
        {
            assert_eq!(readings - last, 1, "behind {calls:?} calls");
        }
        calls[usize::from(turn.behind)] += 1;
        stop.store(calls.contains(&100) || bound.passed(), Ordering::Release);
    });
    assert_eq!((ended, calls), (Ok(Exit::Stopped), [100, 100]));
    assert!(!bound.passed(), "a hundred turns behind the case's bound");
}

/// Each thing that the tenure asks of its thread, its rig, its adapter and its state directory is asked ahead of the
/// first write and of the driver, so each refusal leaves no store and has started no driver:
///
/// - another pair in the adapter, a rig of another volume, a host-local record of the adapter's pair that binds another
///   attachment, and one whose pair, the adapter's and the records' too, has the key of another attach than the seed's;
/// - a thread that runs the lane itself, and one that runs a helper's job itself;
/// - a cap of 32 MiB under a plan of 64 MiB;
/// - a command table of 7, which the plan's reads, its metadata command and 2 reservation commands fill, a table of 8 that
///   a third reservation command fills as well, and a table one under the burst of the plan's poll, where a write has a
///   slot of it;
/// - the arena that the cell gives a shape with no record, whose pools are short of the plan's, the plan's arena with
///   response buffers of half the length, the plan's arena on one memory node more, and the plan's arena with one buffer
///   held;
/// - a driver of 3 reservation commands over the arena's 2 reservation buffers;
/// - an attach budget of one byte;
/// - an endpoint of no datagram a poll, whose batch the wire client's set-up takes and the product's client refuses;
/// - a preempt timeout past the authority's window and a Report's timeout under the gated owner's floor, where a timeout
///   of the window itself and one of the floor itself are taken;
/// - a retirement marker that is no marker;
/// - an earlier driver left with the rig, attached to it or contained in it, the refusals that read unproven.
///
/// A store that stands refuses the tenure too and keeps its bytes, also where it holds its watermark log and no record,
/// as the open of its client leaves it. So does a link at the store's name that leads nowhere, which stays that link:
/// the tenure looks at the entry of that name and follows no link. Both are refused in that look's own words, which the
/// claim behind it does not use. A directory that comes to the name behind that look refuses the tenure at its claim of
/// the name and keeps the record that it holds.
///
/// A marker that names no directory is no refusal: the tenure removes it and serves. One that names the standing store,
/// by its inode number and its birth in nanoseconds, refuses the tenure in the cell's word for a marked store, and the
/// store and the marker stay as they were.
#[test]
fn a_tenure_refused_by_its_checks_makes_no_store_and_starts_no_driver() {
    let setup = owner_setup();
    let state = setup.lock.state_dir();
    let (store, marker) = (
        state.join(STORE_DIR),
        state.join(format!("{STORE_DIR}.retiring")),
    );
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let stop = AtomicBool::new(true);
    let refused_by = |plan: &Plan, doubled: Doubled, arena, change: &dyn Fn(&mut Sim<'_>)| {
        let mut rig = Sim::shaped(arena, plan.shape());
        change(&mut rig);
        let stood = (rig.contained, rig.attached());
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &doubled, (plan, records), &stop, &mut |_| {});
        let cut = ended.expect_err("a tenure that its checks refuse");
        assert_eq!(cut.unproven, stood != (0, false), "{cut:?}");
        assert_eq!((rig.contained, rig.attached()), stood, "{cut:?}");
        assert_eq!(rig.stops, 0, "{cut:?}");
        cut
    };
    let refused = |doubled: Doubled, arena, change: fn(&mut Sim<'_>), named: &str| {
        let cut = refused_by(&plan, doubled, arena, &change);
        assert!(cut.what.starts_with(named), "{cut:?} for {named}");
    };
    let paired = Doubled {
        pair: foreign(),
        ..doubled()
    };
    refused(paired, &arena, |_| {}, "the local record: ");
    let unbound = Doubled {
        bound: false,
        ..doubled()
    };
    refused(unbound, &arena, |_| {}, "another volume");
    let record = setup.state.join("authority");
    let stood = std::fs::read(&record).unwrap();
    let rebound = Binding {
        attachment: "attach-9".to_owned(),
        ..local_record().binding().clone()
    };
    let rekeyed = recorded(local_record().binding().clone(), 1, own());
    let other_key = Doubled {
        pair: rekeyed.pair(),
        ..doubled()
    };
    std::fs::write(&record, recorded(rebound, 0, own()).encode().unwrap()).unwrap();
    refused(doubled(), &arena, |_| {}, "the local record: Err(Binding)");
    std::fs::write(&record, rekeyed.encode().unwrap()).unwrap();
    let mut rig = Sim::shaped(&arena, &shape);
    let records = FreshRecords {
        key: rekeyed.pair().key,
        ..owner_records(&setup)
    };
    let ended = tenure(&mut rig, &other_key, (&plan, records), &stop, &mut |_| {});
    let pair = rekeyed.pair();
    let another = format!("the local record: {pair:?} under another key than the seed's attach");
    assert_eq!(ended, Err(Cut::new(another)));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (0, 0, false));
    std::fs::write(&record, &stood).unwrap();
    for flag in [&INLINE_RECOVERY, &PARK_RECOVERY] {
        let _cleared = Cleared(flag);
        flag.set(true);
        refused(doubled(), &arena, |_| {}, "the thread runs a lane ");
    }
    let bounded = |report, preempt| ReservationLimits::new(8, 2, report, preempt).unwrap();
    let taken = [
        (1_000_000, WINDOW_US),
        (DEADLINE_FLOOR_US, 1_000_000),
        (1_000_000, DEADLINE_FLOOR_US),
    ];
    for (report, preempt) in taken {
        let taken = timed(bounded(report, preempt)).map(drop);
        assert_eq!(taken, Ok(()), "timeouts of {report} and {preempt} us");
    }
    let hasty = timed(bounded(1_000_000, DEADLINE_FLOOR_US - 1)).expect_err("a hasty preempt");
    assert!(hasty.what.ends_with("fall below the floor"), "{hasty:?}");
    let late = Doubled {
        limits: bounded(1_000_000, WINDOW_US + 1),
        ..doubled()
    };
    refused(late, &arena, |_| {}, "limits: a preempt timeout");
    let hasty = Doubled {
        limits: bounded(DEADLINE_FLOOR_US - 1, 1_000_000),
        ..doubled()
    };
    refused(hasty, &arena, |_| {}, "limits: timeouts of ");
    refused(doubled(), &arena, |rig| rig.cap = Some(32 << 20), "bytes: ");
    let values = shape.values();
    let beside = values.read_commands + values.metadata_commands;
    let filled = format!("table depth: 7 for {} commands ", beside + 2);
    refused(doubled(), &arena, |rig| rig.depth = 7, &filled);
    let three = || Doubled {
        limits: ReservationLimits::new(8, 3, WINDOW_US / 2, WINDOW_US / 2).unwrap(),
        ..doubled()
    };
    let filled = format!("table depth: 8 for {} commands ", beside + 3);
    refused(three(), &arena, |rig| rig.depth = 8, &filled);
    // A shape whose own record states 2 read commands. Where the tree's host plans the attach, its record takes that one's
    // place, so the case reads the figures of the record that the plan runs and states none of them.
    let few = RECORD.replace(r#""read_commands":4"#, r#""read_commands":2"#);
    let few = small(24, &[(48, 241_011)], &few).unwrap();
    let few = Plan::new(&few, &[24], 24, 8).unwrap();
    let scant = few.arena(TestPlatform::heap(4096)).unwrap();
    let (ran, poll) = (few.shape().values(), few.host().poll);
    let burst = poll.submit_burst.max(poll.terminal_burst);
    let under = u16::try_from(burst.min(u32::from(ran.table_depth)) - 1).unwrap();
    let beside = ran.read_commands + ran.metadata_commands + 2;
    assert!(beside < u32::from(under), "premise: a write has a slot");
    let burst =
        format!("table depth: {under} for {beside} commands beside a write and a burst of {burst}");
    let cut = refused_by(&few, doubled(), &scant, &|rig| rig.depth = under);
    assert_eq!(cut, Cut::new(burst));
    let thin = Shape {
        record: None,
        ..shape.clone()
    };
    let thin = thin.arena(TestPlatform::heap(4096));
    refused(doubled(), &thin, |_| {}, "arena: the plan asks ");
    let asked = plan.host().arena.pool(PoolKind::ReadResponse);
    let held = PoolSpec {
        buffer_len: asked.buffer_len / 2,
        ..asked
    };
    let short = repooled(&plan, |pool| if pool == asked { held } else { pool });
    let lengths = format!("arena: the plan asks {asked:?}, and the rig holds {held:?}");
    refused(doubled(), &short, |_| {}, &lengths);
    let apart = relaid(&plan, &[0, 1], plan.host().arena.hugepage(), |pool| pool);
    refused(doubled(), &apart, |_| {}, "arena: the plan asks nodes ");
    refused(three(), &arena, |_| {}, "arena: 3 commands ");
    let held = arena.pools().acquire(PoolKind::ReadResponse).unwrap();
    let count = asked.count;
    let one = format!("arena: {} of {count} response ", count - 1);
    refused(doubled(), &arena, |_| {}, &one);
    drop(held);
    refused(doubled(), &arena, |rig| rig.budget = 1, "attach: ");
    let idle = plan.cased(Cased::BatchOfNone);
    let cut = refused_by(&idle, doubled(), &arena, &|_| {});
    assert_eq!(cut, Cut::new("client: the initialization panicked"));
    let held = "the rig holds an earlier driver";
    refused(doubled(), &arena, |rig| rig.contained = 1, held);
    let attached: fn(&mut Sim<'_>) = |rig| drop(rig.driver().unwrap());
    refused(doubled(), &arena, attached, held);
    std::fs::write(&marker, "no marker").unwrap();
    refused(doubled(), &arena, |_| {}, "the retirement marker");
    std::fs::remove_file(&marker).unwrap();
    let looked = std::fs::symlink_metadata(&store).map(drop);
    let absent = looked.map_err(|error| error.kind());
    assert_eq!(
        absent,
        Err(ErrorKind::NotFound),
        "a refused tenure made a store"
    );
    let look = format!("store: the state directory's {STORE_DIR} reads ");
    let nowhere = state.join("nowhere");
    std::os::unix::fs::symlink(&nowhere, &store).unwrap();
    refused(doubled(), &arena, |_| {}, &look);
    assert_eq!(std::fs::read_link(&store).ok(), Some(nowhere));
    std::fs::remove_file(&store).unwrap();
    let (name, held) = (store.clone(), store.join("volume-restored"));
    let restored = held.clone();
    let raced = Doubled {
        claimed: act(move || {
            std::fs::create_dir(name).unwrap();
            std::fs::write(restored, "a volume record").unwrap();
        }),
        ..doubled()
    };
    let taken = format!("store: the state directory's {STORE_DIR} is not made: AlreadyExists");
    refused(raced, &arena, |_| {}, &taken);
    let entries = std::fs::read_dir(&store).unwrap().count();
    let kept = std::fs::read_to_string(&held).unwrap();
    let left = (entries, kept.as_str());
    assert_eq!(
        left,
        (1, "a volume record"),
        "a tenure wrote to a store that it did not make"
    );
    std::fs::remove_dir_all(&store).unwrap();

    drop(crate::soak::gated_client(&setup.lock).unwrap());
    let bytes = || {
        let entries = std::fs::read_dir(&store)
            .unwrap()
            .map(|entry| entry.unwrap());
        let named = entries.map(|entry| (entry.file_name(), std::fs::read(entry.path()).unwrap()));
        named.collect::<std::collections::BTreeMap<_, _>>()
    };
    let stood = bytes();
    assert!(!stood.is_empty(), "the store's open leaves a log");
    refused(doubled(), &arena, |_| {}, &look);
    assert_eq!(bytes(), stood, "a refused tenure wrote to the store");
    let root = std::fs::metadata(&store).unwrap();
    let born = root.created().unwrap().duration_since(UNIX_EPOCH).unwrap();
    let names = format!("{} {}\n", root.ino(), born.as_nanos());
    std::fs::write(&marker, &names).unwrap();
    refused(doubled(), &arena, |_| {}, MARKED);
    assert_eq!(bytes(), stood, "a refused tenure wrote to the store");
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), names);

    let setup = owner_setup();
    let marker = setup.state.join(format!("{STORE_DIR}.retiring"));
    std::fs::write(&marker, "1 1\n").unwrap();
    let mut rig = Sim::shaped(&arena, &shape);
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
    assert_eq!(ended, Ok(Exit::Stopped), "over a marker that names nothing");
    assert!(!marker.exists(), "the marker that names nothing stands");
}

/// The host-local record of `binding` under the key of the attach numbered `seq` and the host ID of `pair`.
fn recorded(binding: Binding, seq: u32, pair: Pair) -> LocalRecord {
    let key = attachment_key(seq).unwrap();
    LocalRecord::fresh(binding, key, || Some(pair.exhid.bytes())).unwrap()
}

/// PAIR-BEFORE-CONNECT asks two things of the host-local record, read again at the connect: the pair that the adapter's
/// driver issues as, and the binding of the tenure's records. So the connect starts no driver under a record that
/// changed behind the tenure's checks in one part of either: the pair's host ID or its key, or the binding's attachment,
/// instance or volume. The double writes the changed record where the tenure asks its pair at the connect, behind the
/// store's first records, so the tenure's checks and the recovery read the record that stood.
///
/// What each tenure leaves follows from a driver that never started: the rig counts no stop, holds nothing contained
/// and is not attached, and the cut reads proven, since CONTAINED-OR-STOPPED keeps the unproven reading for a driver or
/// a command table that may still reach the arena. The cut ends with the record's reading as the case wrote the
/// record: the changed record's pair, and whether its binding is the one that the tenure's records bind.
#[test]
fn a_host_local_record_that_changed_behind_the_checks_refuses_the_connect() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let stood = local_record();
    let bound = || stood.binding().clone();
    let rebound = |change: fn(&mut Binding)| {
        let mut binding = bound();
        change(&mut binding);
        recorded(binding, 0, stood.pair())
    };
    let rehosted = LocalRecord::fresh(bound(), stood.pair().key, || Some([7; 16])).unwrap();
    for (changed, binds) in [
        (rehosted, true),
        (recorded(bound(), 1, stood.pair()), true),
        (
            rebound(|binding| binding.attachment = "attach-9".to_owned()),
            false,
        ),
        (
            rebound(|binding| binding.instance = "i-0123456789abcdef1".to_owned()),
            false,
        ),
        (
            rebound(|binding| binding.volume = "vol-0123456789abcdef1".to_owned()),
            false,
        ),
    ] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let stop = AtomicBool::new(true);
        let record = setup.state.join("authority");
        let bytes = changed.encode().unwrap();
        let swapped = Doubled {
            connected: act(move || std::fs::write(record, bytes).unwrap()),
            ..doubled()
        };
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &swapped, (&plan, records), &stop, &mut |_| {});
        let read = format!(
            "; connect: the local record: Ok(({:?}, {binds}))",
            changed.pair()
        );
        let cut = ended.expect_err("a connect under a changed record");
        assert!(cut.what.ends_with(&read), "{cut:?}");
        let left = (cut.unproven, rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (false, 0, 0, false), "{cut:?}");
    }
}

/// CONTAINED-OR-STOPPED behind the driver's start. Each tenure ends at its connect or in its recovery with nothing
/// watched, and its cut reads unproven only where no stop of a driver is proven:
///
/// - The rig refuses its start with no driver left, so nothing can reach the arena and the cut reads proven.
/// - The rig refuses its start and says that its stop is unproven. The cut carries that word.
/// - The rig refuses its start in the same plain words, and its own record then says that the start did not settle. The
///   tenure asks for that record behind the connect.
/// - The rig's start unwinds, so it gave no word at all.
/// - The recovery ends with a command under way. Its table stays with the rig.
///
/// The rig's own word needs no other record. In the last three the tenure has the rig contain what may still reach the
/// arena, once.
#[test]
fn a_start_of_the_driver_that_did_not_settle_reads_unproven() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let run = |change: &dyn Fn(&mut Sim<'_>), doubled: Doubled| {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        change(&mut rig);
        let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
        let mut watched = false;
        let ended = tenure(&mut rig, &doubled, (&plan, records), &stop, &mut |_| {
            watched = true;
        });
        let cut = ended.expect_err("a tenure with no driver");
        assert!(cut.what.starts_with("recover: ") && !watched, "{cut:?}");
        assert_eq!(rig.stops, 0, "{cut:?}");
        (cut, rig.contained)
    };
    let refuses = |unproven| {
        move |rig: &mut Sim<'_>| {
            let mut refused = Refused::new("driver-start");
            refused.unproven = unproven;
            rig.driver_refused = Some(refused);
        }
    };
    for unproven in [false, true] {
        let (cut, contained) = run(&refuses(unproven), doubled());
        assert!(cut.what.ends_with("; connect: driver-start"), "{cut:?}");
        assert_eq!((cut.unproven, contained), (unproven, 0), "{cut:?}");
    }
    let latches = doubled();
    let latched = Rc::clone(&latches.latched);
    latches
        .connected
        .set(Some(Box::new(move || latched.set(true))));
    let (cut, contained) = run(&refuses(false), latches);
    assert!(cut.what.ends_with("; connect: driver-start"), "{cut:?}");
    assert_eq!((cut.unproven, contained), (true, 1), "{cut:?}");
    let unwinds = |rig: &mut Sim<'_>| {
        rig.watch = Some(Box::new(|_| panic!("a planted start of the driver")));
    };
    let (cut, contained) = run(&unwinds, doubled());
    assert_eq!((cut.unproven, contained), (true, 1), "{cut:?}");
    let _cleared = Cleared(&KEEPS_COMMAND);
    let conflicted = doubled();
    conflicted.control.borrow_mut().mutation_status = Some(CONFLICT);
    let (cut, contained) = run(&|_| KEEPS_COMMAND.set(true), conflicted);
    assert!(!KEEPS_COMMAND.get(), "the fencer's release took no notice");
    assert!(cut.what.ends_with("the fencer's table"), "{cut:?}");
    assert_eq!((cut.unproven, contained), (true, 1), "{cut:?}");
}

const CONFLICT: DeviceStatus = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);

/// CONTAINED-OR-STOPPED in three tenures. Each returns behind the rig's one stop of its driver, with nothing attached,
/// and its cut reads unproven, and the rig contains what may still reach the arena, only where that stop failed:
///
/// - The device answers the fencer's Register with a reservation conflict, so the recovery ends refused with the bare
///   driver in hand and no command under way. The invariant has the tenure stop a driver that a refused step hands
///   back. The stop succeeds, so the cut names the recovery's refusal of the Register and reads proven. No turn is
///   watched.
/// - The rig fails the stop of a tenure that served and was asked to stop. A driver whose stop failed may still reach
///   the arena, so the cut names the exit and that stop and reads unproven.
/// - Both: the refused recovery's cut carries the failed stop and reads unproven.
///
/// A rig whose stop failed refuses the next tenure over it, by another double, in a state directory of its own and with
/// its script cleared, as one that holds an earlier driver: that tenure makes no store and starts no driver.
///
/// One more served tenure ends where the rig's stop unwinds with the driver in its hands. No stop is counted, and the cut
/// reads unproven in words where the caller would see the unwind and no word of the driver.
///
/// Another served tenure ends inside the owner's last release. Its device goes behind the pick of the owner's close, which
/// returns nothing, and unwinds at its next pick. That one is the release's where the close finds no command outstanding,
/// since a drain would pick ahead of the release, inside a boundary of its own. A Report comes due by the boot clock, so
/// any turn of a late thread can submit one. The case therefore serves two turns and acts in the call of the watch behind
/// the duties' turn, the last one of each. The first turn's has the driver refuse each later Report as a full queue does.
/// The second turn's poll takes a Report of the first, and its watch plants the unwind and stops the tenure. The release's
/// pick lies outside the serving loop's own unwind boundary, with the driver in the owner's hands. No stop is counted, the
/// rig contains once, and the cut reads unproven.
///
/// A last tenure ends in its bring-up. The attach has taken the driver, and the bring-up unwinds at its next step, the
/// issue of the storage's facade, with the volume that holds the driver in its hands. The rig stops no driver and
/// contains once, and the cut reads unproven where the caller would see the unwind and the rig no word of the driver.
#[test]
fn a_tenure_returns_behind_its_driver_s_stop_and_a_failed_stop_reads_unproven() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    for (status, fails) in [
        (Some(CONFLICT), false),
        (None, true),
        (Some(CONFLICT), true),
    ] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let (stop, mut watched) = (AtomicBool::new(true), false);
        let conflicted = doubled();
        rig.stop_refuses = fails;
        conflicted.control.borrow_mut().mutation_status = status;
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &conflicted, (&plan, records), &stop, &mut |_| {
            watched = true;
        });
        let cut = ended.expect_err("a refused fence or a failed stop");
        assert_eq!(watched, status.is_none(), "{cut:?}");
        match status {
            None => assert_eq!(cut, Cut::unproven("serve: Stopped; stop stop-driver")),
            Some(_) => {
                let fenced = cut.what.starts_with("recover: ");
                assert!(fenced && cut.what.contains("check: Register"), "{cut:?}");
                assert_eq!(cut.what.ends_with("; stop stop-driver"), fails, "{cut:?}");
            }
        }
        let left = (cut.unproven, rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (fails, 1, u32::from(fails), false), "{cut:?}");
        if fails {
            rig.stop_refuses = false;
            let next = owner_setup();
            let records = owner_records(&next);
            let again = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
            let held = Cut::unproven("the rig holds an earlier driver");
            assert_eq!((again, rig.stops), (Err(held), 1));
            assert!(!next.state.join(STORE_DIR).exists());
        }
    }

    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &shape);
    rig.watch = Some(Box::new(|started| {
        assert!(started.is_some(), "a planted stop of the driver");
    }));
    let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
    let unwound = Cut::unproven("serve: Stopped; stop the rig's stop unwound");
    assert_eq!(ended, Err(unwound));
    assert_eq!((rig.stops, rig.contained), (0, 1));

    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &shape);
    let device: Rc<Cell<Option<SimControl>>> = Rc::default();
    let started = Rc::clone(&device);
    rig.watch = Some(Box::new(move |control| started.set(control.cloned())));
    let released = doubled();
    let (stop, records) = (AtomicBool::new(false), owner_records(&setup));
    let mut watched = 0;
    let ended = tenure(&mut rig, &released, (&plan, records), &stop, &mut |turn| {
        let mut registry = released.control.borrow_mut();
        let refusal = RefusalReason::QueueFull;
        if turn.behind && registry.refuse.replace(refusal).is_some() {
            let control = device.take().expect("the started driver's control");
            assert_eq!(control.outstanding(), 0, "a data command at the stop");
            control.unwind_next(Some(Unwind::Pick));
            registry.gone_at_pick = Some((control, true));
            stop.store(true, Ordering::Release);
        }
        watched += 1;
    });
    assert_eq!(watched, 4, "a call of the watch unwound");
    assert_eq!(ended, Err(Cut::unproven("the owner's release unwound")));
    assert_eq!((rig.stops, rig.contained), (0, 1));

    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &shape);
    INTERPOSE_AFTER_ISSUE.set(Some(|_| panic!("a planted issue of the facade")));
    let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
    assert!(INTERPOSE_AFTER_ISSUE.get().is_none(), "no facade issued");
    assert_eq!(ended, Err(Cut::unproven("the bring-up unwound")));
    assert_eq!((rig.stops, rig.contained), (0, 1));
}

/// A tenure's volume runs under its own plan's bound on the payload writes that stand open, at two plans whose bounds
/// differ. Over an idle tenure no payload write stands open, and in a turn in which no metadata command stands either the
/// volume has room for as many as its bound lets it. The case states each bound itself, as the host plans it for the
/// rates: 23 at the module's, and 8 at 6,000 operations and 1,500 MiB a second. A tenure that sets one bound whatever its
/// plan states passes at that plan and fails at the other. With no bound set the volume would have the write share, the
/// metadata slot and all but one of the read slots that the kind's row lends: 23, 1 and 69 at the module's rates. A write
/// of the journal or of a checkpoint is none of these and can stand beside them. The start commit's volume has no such
/// bound, and its form reads none at either plan.
#[test]
fn a_tenure_s_volume_has_room_for_no_more_payload_writes_than_its_own_plan_s_bound() {
    let slow = Asked {
        rates: (6_000, 1_500 << 20),
        ..asked()
    };
    for (asked, load, bound) in [(asked(), 8, 23), (slow, 4, 8)] {
        let setup = owner_setup();
        let shape = Shape {
            concurrency: load,
            ..small(24, &[(48, 241_011)], RECORD).unwrap()
        };
        let plan = Plan::over(&shape, &[24], 24, 8, &asked).unwrap();
        let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
        let mut rig = Sim::shaped(&arena, plan.shape());
        let (stop, records) = (AtomicBool::new(false), owner_records(&setup));
        let (mut most, mut calls) = (None, 0);
        let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
            most = most.max(turn.write_room());
            calls += 1;
            stop.store(calls >= 200, Ordering::Release);
        });
        assert_eq!(ended, Ok(Exit::Stopped));
        // A tree whose host plans no owner sets no bound and reads none.
        let stated = plan.host().rates.map(|_| bound);
        assert_eq!(most, stated, "the largest room of an idle volume");
    }
}

/// A reading of the journal comes from the storage's own log, and not from the bounds that a tenure hands its duties. The
/// case opens the log of a plan's storage itself, under another time of gathering and another count of blocks than those, and
/// reads these two. A log that never opened gives no reading.
#[test]
fn a_reading_of_the_journal_is_the_log_s_own_and_not_what_a_tenure_hands_over() {
    let plan = Plan::new(&shape(), &[24], 24, 8).unwrap();
    let storage = plan.storage().unwrap();
    assert_eq!(journal(&storage), None, "a log that never opened");
    let mut limits = BOUNDS.limits;
    (limits.flush_ns, limits.queue_blocks) = (7, 5);
    let suffix = Suffix {
        session: 1,
        start: 1,
        certified: 1,
        end: 2,
    };
    let identity = (Crc32c::detect(), Shard::new(1).unwrap());
    let opened = storage.with_suffix(|log| log.open(identity, (limits, &plan.layout()), suffix, 0));
    assert_eq!(opened, Ok(true), "premise: the log opens");
    assert_eq!(journal(&storage), Some((7, 5)));
}

/// The duties of a tenure open its log under the bounds that each turn shows as handed over. The first call of the watch
/// stands ahead of the duties' first turn, so the log has not opened there and gives no reading. The first reading that it
/// gives has the turn's own time of gathering and its count of blocks that may be not durable.
///
/// A log that opens behind the case's bound is no pass: under a bound of no time the run ends at the first call.
#[test]
fn a_tenure_s_log_opens_under_the_bounds_that_its_turns_show() {
    let plan = Plan::new(&shape(), &[24], 24, 8).unwrap();
    for (bound, within) in [(Duration::ZERO, false), (WAIT, true)] {
        let (mut first, mut open) = (None, None);
        let ended = watched_within(bound, &plan, &mut |_| {}, &mut |turn| {
            let (read, handed) = (turn.journal(), turn.handed);
            first.get_or_insert(read);
            open = open.or(read.map(|read| (read, (handed.gathers_ns, handed.queue))));
            open.is_some()
        });
        assert_eq!(ended, (Ok(Exit::Stopped), within), "a bound of {bound:?}");
        assert_eq!(first, Some(None), "a log that the duties have not opened");
        if within {
            let (read, handed) = open.expect("the duties open the log");
            assert_eq!(read, handed);
        }
    }
}

/// A packet that another holder takes behind the tenure's check of the arena and ahead of its claim of the packets refuses
/// the tenure at that claim: it reads the claimed view once it is its own, ahead of its storage and of the store. The
/// adapter lends one packet where the tenure asks its limits the second time, behind the checks that found every packet
/// free. A tenure that claims the view without reading it writes its records and runs an owner that receives into fewer
/// packets than its plan states. Here it makes no store and starts no driver.
#[test]
fn a_packet_lent_between_the_check_and_the_claim_refuses_the_tenure_ahead_of_the_store() {
    let setup = owner_setup();
    let store = setup.lock.state_dir().join(STORE_DIR);
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    // The arena outlives the closure that lends from it, which the double keeps for as long as it lives.
    let arena: &'static _ = Box::leak(Box::new(plan.arena(TestPlatform::heap(4096)).unwrap()));
    let lent = Rc::new(Cell::new(None));
    let lends = Rc::clone(&lent);
    let doubled = Doubled {
        claimed: act(move || {
            lends.set(arena.pools().acquire(PoolKind::PacketReceive).ok());
        }),
        ..doubled()
    };
    let mut rig = Sim::shaped(arena, &shape);
    let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
    let mut watched = false;
    let ended = tenure(&mut rig, &doubled, (&plan, records), &stop, &mut |_| {
        watched = true;
    });
    let held = lent.take();
    assert!(held.is_some(), "premise: the double lent a packet");
    let cut = ended.expect_err("a tenure over a pool with a packet lent");
    assert_eq!(
        cut,
        Cut::new("packets: 1 of the pool's packets is lent at the claim of its view")
    );
    assert_eq!((watched, rig.stops, rig.contained), (false, 0, 0));
    let looked = std::fs::symlink_metadata(&store).map(drop);
    assert_eq!(
        looked.map_err(|error| error.kind()),
        Err(ErrorKind::NotFound)
    );
    drop(held);
}

/// A device that grants fewer commands than the plan's table asks refuses the tenure, with both figures in its cut. The
/// depth of the table and the bound on the open writes are what the host asks of the device: the tenure derives no lower
/// shape, where a serving start of the host attaches at the one that its gate derives. The device's grant is known from its
/// driver alone, which the fencer connects behind the store's first records, so the refusal stands there in time: the store
/// is made, the driver is stopped, no turn is watched, and so no row is played and no sample is taken over such a device.
#[test]
fn a_device_that_grants_fewer_commands_than_the_plan_asks_refuses_the_tenure_behind_the_store() {
    let setup = owner_setup();
    let store = setup.lock.state_dir().join(STORE_DIR);
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
    let mut rig = Sim::shaped(&arena, &shape);
    let asked = u32::from(rig.planner().table_depth);
    rig.grant = Some(asked - 1);
    let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
    let mut watched = false;
    let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {
        watched = true;
    });
    let cut = ended.expect_err("a device that grants less than the plan asks");
    let named = [format!("{asked}"), format!("{}", asked - 1)];
    assert!(
        named.iter().all(|figure| cut.what.contains(figure)),
        "{cut:?}"
    );
    assert_eq!(
        (watched, rig.stops, rig.attached()),
        (false, 1, false),
        "{cut:?}"
    );
    assert!(
        std::fs::symlink_metadata(&store).is_ok(),
        "the store's first records"
    );
}

/// An owner that stays with the rig while a fill's body is out with the thread of its checks takes that verdict back and
/// ends the thread. The case sends one fill of the largest class. The first call of a turn stands behind the owner's poll:
/// where that poll took the fill's last fragment out of the link, the body is with the thread, and no poll behind it has
/// taken the verdict. There the case fails the clock for good and stops the tenure, so the teardown turns the owner no more
/// and it stays with the rig. The owner refuses to end its threads while a job is out, whether the thread is done with it
/// or not, and a turn alone takes a job back. A tenure that asks once and gives up says in its cut that the threads run on
/// and leaves the thread on its CPU for as long as the process lives. The thread is known by its name, which the owner's
/// thread gives it.
#[test]
fn a_kept_owner_with_a_body_out_takes_the_verdict_and_ends_the_thread_of_its_checks() {
    let kept = std::thread::Builder::new().name("owner-out".to_owned());
    let run = || {
        let sized = mixed(4);
        let plan = planned(&sized);
        let objects = Objects {
            seed: SEED,
            classes: &sized.0.classes,
        };
        let setup = owner_setup();
        let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
        let mut rig = Sim::shaped(&arena, plan.shape());
        let (stop, records) = (AtomicBool::new(false), owner_records(&setup));
        let _clocked = Clocked::by(None);
        let (mut started, mut last, mut out) = (false, false, false);
        let mut bound = Bound::of(WAIT);
        let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |turn| {
            let mut client = turn.client.borrow_mut();
            assert!(!bound.passed(), "no stop inside the case's bound");
            if out {
                return;
            }
            let data = |frame: &crate::net::Header| frame.kind == Kind::PutData;
            let toward: Vec<_> = frames(&client.net, 1).into_iter().filter(data).collect();
            if !turn.behind && last && toward.is_empty() {
                let threads = turn.check_threads().unwrap_or(0);
                assert_eq!(checkers("out"), threads, "the checks' threads");
                out = true;
                PLANT.set(Some((0, Plant::StaysFailed)));
                stop.store(true, Ordering::Release);
                return;
            }
            let now = now_us();
            if client.ready() && !started {
                client
                    .start((now, now), request(Op::Fill, 2), objects)
                    .unwrap();
                started = true;
            }
            client
                .turn(&mut || Some(now), &mut |_, _, _| Ok(()))
                .unwrap();
            // The fragment that ends at the object's last byte. Its offset stands in the low 48 bits.
            let ends = |frame: &crate::net::Header| {
                data(frame)
                    && (frame.offset & ((1 << 48) - 1)) + u64::from(frame.datagram_len)
                        == frame.total
            };
            last |= frames(&client.net, 1).iter().any(ends);
        });
        let cut = ended.expect_err("a teardown with no clock");
        assert!(out, "premise: the fill's last fragment was taken: {cut:?}");
        assert!(cut.what.starts_with("shutdown: "), "{cut:?}");
        assert!(!cut.what.contains("run on"), "{cut:?}");
        assert_eq!((cut.unproven, rig.stops, rig.contained), (true, 0, 1));
        assert!(unchecked("out"), "a thread of the checks behind the tenure");
        assert_eq!(linked(), Some((0, 0)), "what the turns sent the client");
    };
    kept.spawn(run).unwrap().join().unwrap();
}

/// A bring-up that is refused behind the owner's start leaves the owner with the rig, and the tenure ends the threads of
/// its checks there as it does behind a teardown that did not drain. The turn clock reads eleven seconds later from one
/// reading of the thread on, and the case moves that reading from the first one on until the bring-up is the step that
/// the late clock ends with the owner in its hands: the cut then names the owner as what stays with the rig. Ahead of that
/// reading the recovery ends the tenure, and behind it the owner comes live. A tenure that leaves such an owner as it is,
/// with no end of its threads, fails here where the tree's owner has such a thread: the thread is known by its name, which
/// the owner's thread gives it.
#[test]
fn an_owner_that_a_refused_bring_up_leaves_with_the_rig_keeps_no_thread_of_its_checks() {
    let kept = std::thread::Builder::new().name("owner-left".to_owned());
    let run = || {
        let sized = mixed(4);
        let plan = planned(&sized);
        let mut left = None;
        for reading in 1..400 {
            let setup = owner_setup();
            let arena = plan.arena(TestPlatform::heap(4096)).unwrap();
            let mut rig = Sim::shaped(&arena, plan.shape());
            let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
            READINGS.set(0);
            let _clocked = Clocked::by(Some((0, Plant::PastFrom(reading))));
            let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, &mut |_| {});
            let kept = ended.err().filter(|cut| {
                cut.what.starts_with("bring-up: ") && cut.what.contains("; stop the owner, ")
            });
            if let Some(cut) = kept {
                left = Some((cut, rig.stops, rig.contained));
                break;
            }
        }
        let (cut, stops, contained) = left.expect("premise: a bring-up that leaves its owner");
        assert!(!cut.what.contains("run on"), "{cut:?}");
        assert_eq!((cut.unproven, stops, contained), (true, 0, 1), "{cut:?}");
        assert!(unchecked("left"), "a thread of the checks behind {cut:?}");
    };
    kept.spawn(run).unwrap().join().unwrap();
}
