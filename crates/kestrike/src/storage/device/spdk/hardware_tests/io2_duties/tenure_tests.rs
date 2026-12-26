//! The first check of the duties' tenure, over the simulated rig.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::cell::cap::Capped;
use super::super::cell::ops::Class;
use super::super::cell::owner::Shape;
use super::super::cell::shape::Record;
use super::super::cell::sim::Sim;
use super::super::gated::owner::WINDOW_US;
use super::sizing::{Plan, RECORD};
use super::tenure::{Adapter, tenure};
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{owner_records, owner_setup};
use crate::failover::evidence::Pair;
use crate::host::Exit;
use crate::soak::{FAULT, Fault};
use crate::storage::device::sim::SimDisk;
use crate::storage::gate_fixture::{Control, Reserving, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{Disk, ReservationLimits};

/// The simulated rig's driver behind a double that adds reservation commands, which the simulated device has none of.
struct Doubled(Control);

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
        limits()
    }

    fn pair(&self) -> Pair {
        crate::failover::fresh::tests::own()
    }

    fn unproven(&self, rig: &Sim<'a>) -> bool {
        rig.contained > 0
    }

    /// The simulated rig's medium has no volume of its own to hold to the records.
    fn binds(&self, _: &Sim<'a>, _: &FreshRecords<'_>) -> Result<(), String> {
        Ok(())
    }

    fn wrap(&self, disk: Capped<SimDisk>) -> Capped<Reserving> {
        let bytes = disk.geometry().capacity;
        let doubled = reserving_as(disk.into_inner(), &self.0, self.pair(), 1);
        capped(doubled.with_limits(limits()), bytes)
    }

    fn unwrap(&self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        let bytes = disk.geometry().capacity;
        capped(disk.into_inner().into_disk(), bytes)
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
    const WAIT: Duration = Duration::from_secs(30);
    let setup = owner_setup();
    let shape = Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: vec![Class {
            metadata: 48,
            body: 241_011,
        }],
        concurrency: 8,
        record: Some(Record::parse(RECORD.as_bytes()).unwrap()),
        cpus: None,
    };
    let plan = Plan::new(&shape, 24, 8).unwrap();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    let stop = AtomicBool::new(false);
    let (mut named, mut captures, mut serving) = (Vec::new(), None, None);
    let ended = tenure(
        &mut rig,
        &Doubled(registry()),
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
