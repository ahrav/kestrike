//! The adapter of an armed tenure: it stands between the gated owner and the adapter the tenure would run through
//! unarmed, and puts the recording disk inside the cap of each driver that adapter hands out. The hold's adapter
//! [`hold::Recording`] keeps a record of the cache's own writes, and [`TakeoverAdapter`] keeps none of them: its
//! disk writes blocks of its own to the named extents and records those.

use std::cell::RefCell;
use std::mem::ManuallyDrop;
use std::rc::Rc;

use super::super::super::cell::cap::Capped;
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::owner::{CellRig, Refused};
use super::super::hold::{self, Arming, Tenure};
use super::super::owner::{Admitting, Attacher, Inside, Restarting, Stored, Tenured};
use super::disk::{Armed, Recorder, Shared};
use super::form::EXTENTS;
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::Layout;
use crate::host::incarnation::Single;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, Disk, ReservationLimits};

struct TakeoverAdapter<'a, W> {
    inner: W,
    arena: &'a BufferArena<TestPlatform>,
    shared: Rc<RefCell<Shared<'a>>>,
}

fn recapped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

/// `roomy` passes a driver whose queue holds the disk's own commands beside a full command table. With less room
/// the driver would refuse, as behind a full queue, a command that it takes from an unarmed tenure.
///
/// # Errors
///
/// The refusal `takeover-depth`, behind the driver's stop.
fn roomy<'a, R: CellRig<'a>>(rig: &mut R, disk: R::Disk) -> Result<R::Disk, Refused> {
    let needed = u32::from(rig.planner().table_depth) + EXTENTS as u32;
    let depth = disk.geometry().queue_depth;
    if depth >= needed {
        return Ok(disk);
    }
    let reason = format!(
        "the driver's queue of {depth} holds no takeover's commands beside the cache's: both take {needed}"
    );
    let refused = Refused {
        reason: Some(reason),
        ..Refused::new("takeover-depth")
    };
    Err(refused.behind(rig.stop_driver(disk)))
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for TakeoverAdapter<'a, W> {
    type Inner = Recorder<'a, W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        let disk = self.inner.gated(rig)?;
        roomy(rig, disk)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        let (disk, attacher) = self.inner.fresh(rig, local, admitted, storage)?;
        roomy(rig, disk).map(|disk| (disk, attacher))
    }

    fn restart(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        let (disk, attacher) = self.inner.restart(rig, local, held, storage)?;
        roomy(rig, disk).map(|disk| (disk, attacher))
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let capped = self.inner.wrap(capped, pair);
        let bytes = capped.geometry().capacity;
        let shared = Rc::clone(&self.shared);
        let recorder = Recorder::new(capped.into_inner(), pair, self.arena, shared);
        recapped(recorder, bytes)
    }

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        let bytes = disk.geometry().capacity;
        let inner = recapped(disk.into_inner().returned(), bytes);
        self.inner.unwrap(inner)
    }

    fn single<'s>(&self, rig: &R, local: &FreshRecords<'s>) -> Result<Option<Single<'s>>, String> {
        self.inner.single(rig, local)
    }

    fn laid(&mut self, layout: &Layout) {
        self.inner.laid(layout);
    }
}

/// `tenured` is [`hold::tenured`] for a start that was given a takeover's form or none. With no `armed` it is that
/// call and nothing else. With one the tenure runs over the recording disk, inside the writes record's wrapper
/// where one runs, and a buffer that a command of the disk still held at the hand-back returns to its pool here,
/// behind a stop the rig proved.
pub(crate) fn tenured<'a, R, W, T>(
    rig: &mut R,
    inside: W,
    arming: Arming,
    tenure: T,
    armed: Option<Armed>,
) -> (Tenured, bool)
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
    T: Tenure<'a, R>,
{
    let Some(armed) = armed else {
        return hold::tenured(rig, inside, arming, tenure);
    };
    let shared = Rc::new(RefCell::new(Shared::new(armed)));
    let recording = TakeoverAdapter {
        inner: inside,
        arena: rig.arena(),
        shared: Rc::clone(&shared),
    };
    let (tenured, latched) = hold::tenured(rig, recording, arming, tenure);
    if let Stopped::Clean | Stopped::Unfinished(_) = tenured.stopped {
        for buffer in shared.borrow_mut().kept.drain(..) {
            drop(ManuallyDrop::into_inner(buffer));
        }
    }
    (tenured, latched)
}
