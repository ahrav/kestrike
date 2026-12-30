//! The adapter of an armed tenure: it stands between the gated owner and the adapter the tenure would run through
//! unarmed, and puts the recording disk on the capped driver that adapter hands out, so the rig's cap holds the disk's
//! own commands as it holds the cache's. The hold's adapter
//! [`hold::Recording`] keeps a record of the cache's own writes, and [`TakeoverAdapter`] keeps none of them: its
//! disk writes blocks of its own to the named extents and records those.

use std::any::Any;
use std::rc::Rc;

use super::super::super::cell::cap::Capped;
use super::super::super::cell::commands::told;
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::owner::{CellRig, Refused};
use super::super::hold::{self, Arming, Tenure, recapped};
use super::super::owner::{Admitting, Attacher, Inside, Restarting, Stored, Tenured};
use super::block::extents;
use super::desk::{Armed, Shared, laid, turning};
use super::disk::{Kept, Recorder};
use super::form::EXTENTS;
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::Layout;
use crate::host::incarnation::Single;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, DeviceGeometry, Disk, ReservationLimits, contain};

/// The cause of a tenure's end whose disk could not confirm a record.
const UNCONFIRMED: &str = "takeover-record";
/// The cause of a tenure's end whose driver unwound in a pick or a submit of the hand-back.
const UNWOUND: &str = "takeover-pick";

/// The text of an unwind's payload, which is dropped here: a drop that unwinds in its turn is contained, so the driver
/// behind it still reaches the rig.
fn words(payload: Box<dyn Any + Send>) -> String {
    let text = payload.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| payload.downcast_ref::<&str>().copied());
    let text = text.unwrap_or("a payload with no text").to_owned();
    let _ = contain(|| drop(payload));
    text
}

struct TakeoverAdapter<'a, W> {
    inner: W,
    arena: &'a BufferArena<TestPlatform>,
    desk: Shared,
    ends: u64,
    kept: Kept<'a>,
}

/// `roomy` passes a driver whose queue holds the disk's own commands beside a full command table, and whose cap leaves
/// the named extents whole above the end of the tenure's shape. With less queue the driver would refuse, as behind a
/// full queue, a command that it takes from an unarmed tenure. With less room above the shape the disk would write
/// where the cache can place an object.
///
/// # Errors
///
/// The refusals `takeover-depth` and `takeover-bound`, each behind the driver's stop.
fn roomy<'a, R: CellRig<'a>>(rig: &mut R, disk: R::Disk, ends: u64) -> Result<R::Disk, Refused> {
    let needed = u32::from(rig.planner().table_depth) + EXTENTS as u32;
    let DeviceGeometry {
        queue_depth: depth,
        capacity,
        ..
    } = disk.geometry();
    let (code, reason) = if depth < needed {
        let reason = format!(
            "the driver's queue of {depth} holds no takeover's commands beside the cache's: both take {needed}"
        );
        ("takeover-depth", reason)
    } else if extents(capacity).is_none_or(|[first, ..]| first < ends) {
        let reason = format!(
            "the driver's cap of {capacity} bytes holds no named extents above a shape that ends at {ends}"
        );
        ("takeover-bound", reason)
    } else {
        return Ok(disk);
    };
    let refused = Refused {
        reason: Some(reason),
        ..Refused::new(code)
    };
    Err(refused.behind(rig.stop_driver(disk)))
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for TakeoverAdapter<'a, W> {
    type Inner = Recorder<'a, Capped<W::Inner>>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        let disk = self.inner.gated(rig)?;
        roomy(rig, disk, self.ends)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.fresh(rig, local, admitted, storage)
    }

    fn restart(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.restart(rig, local, held, storage)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    /// A tenure wraps the one driver it serves, whose disk takes the tenure's desk.
    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let capped = self.inner.wrap(capped, pair);
        let bytes = capped.geometry().capacity;
        let (desk, kept) = (Rc::clone(&self.desk), self.kept.clone());
        let recorder = Recorder::new(capped, pair, desk, self.arena, kept);
        recapped(recorder, bytes)
    }

    /// The driver goes on to the adapter below, and so to the rig's stop, also where its last pick here unwound. What that
    /// pick said stays on the desk for the tenure's end.
    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        let (driver, picked) = disk.into_inner().returned();
        if let Err(payload) = picked {
            self.desk.borrow_mut().unwound = Some(words(payload));
        }
        self.inner.unwrap(driver)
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
/// where one runs, and the owner's turns serve the disk's desk through a worker thread, which alone reads and writes the
/// state directory for the disk. What a driver that was never handed back left on the desk is published behind the
/// tenure. The exchange is closed behind that and the worker joined, also where the tenure unwinds, so the worker is
/// gone ahead of the owner lock that holds the directory. One that did not start or that unwound counts as a record that
/// was not confirmed. What the disk left in [`Kept`] returns to its pool here, behind a stop the rig proved. The
/// simulated rig's stop leaves the device's queue as it stands, so a fixture that runs an armed tenure with the disk's
/// writes ends that queue in its watch, where the rig calls the watch with no control, as `killable` of
/// `gated/crash_tests.rs` does. A tenure whose driver unwound in a pick of the hand-back, or in a submit of a late
/// command there, ends with the cause `takeover-pick`, and the owner tells what it said. One whose disk could not confirm
/// a record ends with `takeover-record`. So neither owner publishes a clean end. A tenure that ended with another cause
/// keeps that cause, which denies a clean end by itself, and the owner tells of the unwind or the record.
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
    let (kept, ends) = (Kept::default(), armed.ends);
    let (desk, worker) = laid(armed);
    let recording = TakeoverAdapter {
        inner: inside,
        arena: rig.arena(),
        desk: Rc::clone(&desk),
        ends,
        kept: kept.clone(),
    };
    let (mut tenured, latched) = std::thread::scope(|threads| {
        let turning = turning(&desk);
        let started = std::thread::Builder::new()
            .name("takeover-record-worker".to_owned())
            .spawn_scoped(threads, move || worker.serve());
        let tenured = hold::tenured(rig, recording, arming, tenure);
        desk.borrow_mut().settled();
        drop(turning);
        let served = match started {
            Ok(worker) => worker.join().is_ok(),
            Err(error) => {
                told(format_args!("takeover record worker {:?}", error.kind()));
                false
            }
        };
        desk.borrow_mut().unconfirmed |= !served;
        tenured
    });
    let mut fails = |word: &str, why: &str| match &tenured.ended {
        None => tenured.ended = Some(word.to_owned()),
        Some(cause) => told(format_args!(
            "{word}: the tenure ended with \"{cause}\", and {why}"
        )),
    };
    if let Some(words) = desk.borrow_mut().unwound.take() {
        told(format_args!("{UNWOUND}: {words}"));
        fails(
            UNWOUND,
            "its driver unwound in a pick or a submit of the hand-back",
        );
    }
    if desk.borrow().unconfirmed {
        fails(UNCONFIRMED, "its disk could not confirm a record");
    }
    if let Stopped::Clean | Stopped::Unfinished(_) = tenured.stopped {
        // SAFETY: The rig proved the stop of the one driver that this tenure wrapped: `Stopped::Unproven` is the word
        // for a stop that it did not prove.
        unsafe { kept.release() };
    }
    (tenured, latched)
}
