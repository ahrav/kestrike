//! The first check of the duties' tenure, over the simulated rig.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::cell::cap::Capped;
use super::super::cell::ops::Class;
use super::super::cell::owner::{Cut, Shape};
use super::super::cell::shape::Record;
use super::super::cell::sim::Sim;
use super::super::gated::owner::WINDOW_US;
use super::sizing::{Plan, RECORD};
use super::tenure::{Adapter, UNREAD, tenure, timed};
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT};
use crate::failover::fresh::tests::{local_record, own};
use crate::failover::record::{Binding, LocalRecord};
use crate::host::Exit;
use crate::soak::{FAULT, Fault, STORE_DIR};
use crate::storage::device::sim::SimDisk;
use crate::storage::gate_fixture::{Control, Reserving, foreign, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{DeviceStatus, Disk, INLINE_RECOVERY, PARK_RECOVERY, ReservationLimits};

/// The simulated rig's driver behind a double that adds reservation commands, which the simulated device has none of.
struct Doubled {
    control: Control,
    pair: Pair,
    limits: ReservationLimits,
    /// Whether the double takes its rig for the records' volume. The simulated medium has none of its own.
    bound: bool,
    /// A host-local record's path and its new bytes. The double writes them when the tenure asks its pair a second
    /// time. The tenure asks at its checks and then at its connect, so the record changes between the two.
    swap: Cell<Option<(PathBuf, Vec<u8>)>>,
    asked: Cell<bool>,
}

fn doubled() -> Doubled {
    Doubled {
        control: registry(),
        pair: own(),
        limits: limits(),
        bound: true,
        swap: Cell::new(None),
        asked: Cell::new(false),
    }
}

/// The limits that the double advertises, in microseconds of the turn clock. The timeouts are half the authority's
/// window: the double's device ends a command at the owner's next turn, so a deadline passes only while a loaded host
/// runs that thread not at all.
pub(super) fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, WINDOW_US / 2, WINDOW_US / 2).unwrap()
}

fn capped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

impl<'a> Adapter<'a, Sim<'a>> for Doubled {
    type Disk = Capped<Reserving>;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn pair(&self) -> Pair {
        if self.asked.replace(true)
            && let Some((record, bytes)) = self.swap.take()
        {
            std::fs::write(record, bytes).unwrap();
        }
        self.pair
    }

    fn unproven(&self, rig: &Sim<'a>) -> bool {
        rig.contained > 0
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

/// The bound of a case whose tenure does not end as the case expects, behind its first serving turn.
const WAIT: Duration = Duration::from_secs(30);

/// The shape of a small rig: 24 keys of the workload's largest class on 64 MiB.
fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: vec![Class {
            metadata: 48,
            body: 241_011,
        }],
        concurrency: 8,
        record: Some(Record::parse(RECORD.as_bytes()).unwrap()),
        cpus: None,
    }
}

/// While the tenure serves, the owner's report names a new checkpoint of the tenure's session twice, the second by a
/// later capture, and the tenure then ends clean. The case calls no capture and no Publish: with no capture policy the
/// report names none, and the case ends `WAIT` behind its first serving turn with none seen. The pool stays empty, so
/// each pass publishes a cut with no entry.
///
/// The first serving turn arms the scripted store's refusal of a write on this thread, the owner's. The refusal stands
/// armed at the tenure's end, so no write that the store's client was asked for behind that turn ran on this thread. A
/// Publish writes the shard record through that client, which the lane alone holds.
#[test]
fn the_duties_own_passes_name_new_checkpoints_of_the_tenure_by_publishes_off_the_owner_s_thread() {
    let setup = owner_setup();
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let stop = AtomicBool::new(false);
    let (mut named, mut captures, mut serving) = (Vec::new(), None, None);
    let ended = tenure(
        &mut rig,
        &doubled(),
        (&plan, owner_records(&setup)),
        &stop,
        |turn| {
            captures = Some((turn.captures.refused, turn.captures.abandoned));
            let since = *serving.get_or_insert_with(|| {
                FAULT.set(Some(Fault::WriteRefused));
                Instant::now()
            });
            if let Some(checkpoint) = turn.checkpoint()
                && checkpoint.session == turn.session
                && named.last() != Some(&checkpoint)
            {
                named.push(checkpoint);
            }
            if named.len() == 2 || since.elapsed() > WAIT {
                stop.store(true, Ordering::Release);
            }
        },
    );
    let armed = FAULT.take();
    println!(
        "the duties' refused and abandoned captures: {captures:?}; the checkpoints: {named:?}"
    );
    assert_eq!(ended, Ok(Exit::Stopped));
    assert_eq!(named.len(), 2, "the tenure's checkpoints in the report");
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
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
}

/// A layout of three checkpoint slots, the least count, takes three passes, since each pass writes a slot of its own and
/// none is freed. The fourth start finds no slot and is the tenure's one refused start. The tenure ends there as a
/// fault, behind its driver's stop, where nobody asked it to stop.
#[test]
fn a_tenure_that_spent_its_checkpoint_slots_ends_as_a_fault() {
    let setup = owner_setup();
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 3).unwrap();
    assert_eq!(plan.layout.slots, 3);
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let stop = AtomicBool::new(false);
    let (mut refused, mut serving) = (None, None);
    let ended = tenure(
        &mut rig,
        &doubled(),
        (&plan, owner_records(&setup)),
        &stop,
        |turn| {
            refused = turn.captures.refused;
            if serving.get_or_insert_with(Instant::now).elapsed() > WAIT {
                stop.store(true, Ordering::Release);
            }
        },
    );
    let spent = Exit::Fault("the duties stand at a bound of the plan".to_owned());
    assert_eq!((ended, refused), (Ok(spent), Some(1)));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (1, 0, false));
}

/// A boot clock that does not read ends the tenure in words, behind the stop of any driver it holds. Its first reading
/// comes ahead of the driver, so that failure is a cut. The reading that the capture policy counts from comes behind the
/// bring-up, with the driver live, so that failure is a fault at the first turn and one stop. `stop` stands from the
/// start, so a tenure that took no notice would end as stopped.
#[test]
fn a_boot_clock_that_does_not_read_ends_the_tenure_behind_its_driver_s_stop() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let unread = "the boot clock does not read".to_owned();
    let first = Err(Cut::new(unread.clone()));
    for (ahead, end, stops) in [(0, first, 0), (1, Ok(Exit::Fault(unread)), 1)] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let (stop, records) = (AtomicBool::new(true), owner_records(&setup));
        UNREAD.set(Some(ahead));
        let ended = tenure(&mut rig, &doubled(), (&plan, records), &stop, |_| {});
        assert_eq!((ended, UNREAD.take()), (end, None));
        let left = (rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (stops, 0, false));
    }
}

/// Each thing that the tenure asks of its thread, its rig, its adapter and its state directory is asked ahead of the
/// first write and of the driver, so each refusal leaves no store and has started no driver:
///
/// - another pair in the adapter, and a rig of another volume;
/// - a thread that runs the lane itself, and one that runs a helper's job itself;
/// - a cap of 32 MiB under a plan of 64 MiB;
/// - a command table of 7, which 4 reads, 1 metadata command and 2 reservation commands fill, a table of 8 that a
///   third reservation command fills, with the tick's burst of 8 inside it, and a table of 7 under that burst, where a
///   plan of 2 reads leaves a write 2 slots of it;
/// - an arena of 12 response buffers, which the cell gives 8 reads, under the plan's 16 reads and 20 buffers, and an
///   arena of 20 response buffers of 8,192 bytes under the plan's 20 of 16,384;
/// - a driver of 3 reservation commands over the arena's 2 reservation buffers;
/// - a preempt timeout past the authority's window, where one of the window itself is taken;
/// - a retirement marker that is no marker;
/// - an earlier driver left with the rig, the one refusal that reads unproven.
///
/// A store that stands refuses the tenure too and keeps its bytes, also where it holds its watermark log and no record,
/// as the open of its client leaves it. So does a link at the store's name that leads nowhere, which stays that link:
/// the tenure looks at the entry of that name and follows no link.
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
    let arena = shape.arena(TestPlatform::heap(4096));
    let stop = AtomicBool::new(true);
    let refused = |doubled: Doubled, arena, change: fn(&mut Sim<'_>), named: &str| {
        let mut rig = Sim::shaped(arena, &shape);
        change(&mut rig);
        let contained = rig.contained;
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &doubled, (&plan, records), &stop, |_| {});
        let cut = ended.expect_err(named);
        assert!(cut.what.starts_with(named), "{cut:?}");
        assert_eq!(cut.unproven, contained > 0, "{cut:?}");
        let left = (rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (0, contained, false), "{cut:?}");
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
    for flag in [&INLINE_RECOVERY, &PARK_RECOVERY] {
        flag.set(true);
        refused(doubled(), &arena, |_| {}, "the thread runs a lane ");
        flag.set(false);
    }
    let window = ReservationLimits::new(8, 2, 1_000_000, WINDOW_US).unwrap();
    assert!(timed(window).is_ok(), "a preempt timeout of the window");
    let late = Doubled {
        limits: ReservationLimits::new(8, 2, 1_000_000, WINDOW_US + 1).unwrap(),
        ..doubled()
    };
    refused(late, &arena, |_| {}, "limits: a preempt timeout");
    refused(doubled(), &arena, |rig| rig.cap = Some(32 << 20), "bytes: ");
    let filled = "table depth: 7 for 7 commands ";
    refused(doubled(), &arena, |rig| rig.depth = 7, filled);
    let three = || Doubled {
        limits: ReservationLimits::new(8, 3, WINDOW_US / 2, WINDOW_US / 2).unwrap(),
        ..doubled()
    };
    let filled = "table depth: 8 for 8 commands ";
    refused(three(), &arena, |rig| rig.depth = 8, filled);
    let few = RECORD.replace(r#""read_commands":4"#, r#""read_commands":2"#);
    let few = Shape {
        record: Some(Record::parse(few.as_bytes()).unwrap()),
        ..shape.clone()
    };
    let few = Plan::new(&few, &[24], 24, 8).unwrap();
    let burst = "table depth: 7 for 5 commands beside a write and a burst of 8";
    let mut rig = Sim::shaped(&arena, &shape);
    rig.depth = 7;
    let records = owner_records(&setup);
    let ended = tenure(&mut rig, &doubled(), (&few, records), &stop, |_| {});
    assert_eq!(ended, Err(Cut::new(burst)));
    assert_eq!((rig.stops, rig.contained, rig.attached()), (0, 0, false));
    let thin = Shape {
        record: None,
        ..shape.clone()
    };
    let thin = thin.arena(TestPlatform::heap(4096));
    refused(doubled(), &thin, |_| {}, "arena: the plan asks ");
    let short = RECORD.replace(r#""buffer_bytes":16384"#, r#""buffer_bytes":8192"#);
    let short = Shape {
        record: Some(Record::parse(short.as_bytes()).unwrap()),
        ..shape.clone()
    };
    let short = short.arena(TestPlatform::heap(4096));
    let lengths = concat!(
        "arena: the plan asks PoolSpec { kind: ReadResponse, count: 20, buffer_len: 16384 }, ",
        "and the rig holds PoolSpec { kind: ReadResponse, count: 20, buffer_len: 8192 }"
    );
    refused(doubled(), &short, |_| {}, lengths);
    refused(three(), &arena, |_| {}, "arena: 3 commands ");
    let held = "the rig holds an earlier driver";
    refused(doubled(), &arena, |rig| rig.contained = 1, held);
    std::fs::write(&marker, "no marker").unwrap();
    refused(doubled(), &arena, |_| {}, "the retirement marker");
    std::fs::remove_file(&marker).unwrap();
    assert!(!store.exists(), "a refused tenure made a store");
    let nowhere = state.join("nowhere");
    std::os::unix::fs::symlink(&nowhere, &store).unwrap();
    refused(doubled(), &arena, |_| {}, "store: ");
    assert_eq!(std::fs::read_link(&store).ok(), Some(nowhere));
    std::fs::remove_file(&store).unwrap();

    drop(crate::soak::gated_client(&setup.lock).unwrap());
    let bytes = || {
        let entries = std::fs::read_dir(&store)
            .unwrap()
            .map(|entry| entry.unwrap());
        let named = entries.map(|entry| (entry.file_name(), std::fs::read(entry.path()).ok()));
        named.collect::<std::collections::BTreeMap<_, _>>()
    };
    let stood = bytes();
    assert!(!stood.is_empty(), "the store's open leaves a log");
    refused(doubled(), &arena, |_| {}, "store: ");
    assert_eq!(bytes(), stood, "a refused tenure wrote to the store");
}

/// PAIR-BEFORE-CONNECT asks two things of the host-local record, read again at the connect: the pair that the adapter's
/// driver issues as, and the binding of the tenure's records. So the connect starts no driver under a record that
/// changed behind the tenure's checks, once to a record under another host ID and once to one of the adapter's pair
/// that binds another attachment. The double writes the changed record where the tenure asks its pair at the connect,
/// behind the store's first records, so the tenure's checks and the recovery read the record that stood.
///
/// What each tenure leaves follows from a driver that never started: the rig counts no stop, holds nothing contained
/// and is not attached, and the cut reads proven, since CONTAINED-OR-STOPPED keeps the unproven reading for a driver or
/// a command table that may still reach the arena. The cut ends with the record's reading as the case wrote the
/// record: the changed record's pair, and whether its binding is the one that the tenure's records bind.
#[test]
fn a_host_local_record_that_changed_behind_the_checks_refuses_the_connect() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let stood = local_record();
    let key = stood.pair().key;
    let repaired = LocalRecord::fresh(stood.binding().clone(), key, || Some([7; 16])).unwrap();
    let rebound = Binding {
        attachment: "attach-9".to_owned(),
        ..stood.binding().clone()
    };
    let rebound = LocalRecord::fresh(rebound, key, || Some(stood.pair().exhid.bytes())).unwrap();
    for (changed, binds) in [(repaired, true), (rebound, false)] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        let stop = AtomicBool::new(true);
        let record = setup.state.join("authority");
        let swapped = Doubled {
            swap: Cell::new(Some((record, changed.encode().unwrap().to_vec()))),
            ..doubled()
        };
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &swapped, (&plan, records), &stop, |_| {});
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

/// CONTAINED-OR-STOPPED in three tenures. Each returns behind the rig's one stop of its driver, with nothing contained
/// and nothing attached, and its cut reads unproven only where that stop failed:
///
/// - The device answers the fencer's Register with a reservation conflict, so the recovery ends refused with the bare
///   driver in hand and no command under way. The invariant has the tenure stop a driver that a refused step hands
///   back. The stop succeeds, so the cut names the recovery's refusal of the Register and reads proven.
/// - The rig fails the stop of a tenure that served and was asked to stop. A driver whose stop failed may still reach
///   the arena, so the cut is the stop's and reads unproven.
/// - Both: the refused recovery's cut carries the failed stop and reads unproven.
#[test]
fn a_tenure_returns_behind_its_driver_s_stop_and_a_failed_stop_reads_unproven() {
    let shape = shape();
    let plan = Plan::new(&shape, &[24], 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    for (status, fails) in [
        (Some(conflict), false),
        (None, true),
        (Some(conflict), true),
    ] {
        let setup = owner_setup();
        let mut rig = Sim::shaped(&arena, &shape);
        rig.stop_refuses = fails;
        let stop = AtomicBool::new(true);
        let doubled = doubled();
        doubled.control.borrow_mut().mutation_status = status;
        let records = owner_records(&setup);
        let ended = tenure(&mut rig, &doubled, (&plan, records), &stop, |_| {});
        let cut = ended.expect_err("a refused fence or a failed stop");
        let fenced = cut.what.starts_with("recover: ") && cut.what.contains("check: Register");
        let unstopped = cut.what.ends_with("stop-driver");
        assert_eq!((fenced, unstopped), (status.is_some(), fails), "{cut:?}");
        let left = (cut.unproven, rig.stops, rig.contained, rig.attached());
        assert_eq!(left, (fails, 1, 0, false), "{cut:?}");
    }
}
