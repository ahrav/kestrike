//! Cases over the armed owner's hand-back: a pick of the driver unwinds there, and the rig still stops that driver.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::sim::Sim;
use super::super::commands::ended_clean;
use super::super::commands_tests::{Raised, unhooked};
use super::super::crash_tests::Cycle;
use super::super::hold::{Arming, Tenure};
use super::super::instants_tests::captured_undeferred;
use super::super::owner::{Inside, SERVICING, Tenured};
use super::super::owner_tests::{Doubled, Run, shape};
use super::super::reading_tests::By;
use super::desk::{Armed, PATIENCE_US};
use super::desk_tests::{Barrier, asked, standing, waits};
use super::disk_tests::{OWN, own, roomy};
use super::form::{EXTENTS, Form, UNIT, shortened};
use super::form_tests::enters;
use crate::storage::device::sim::{SimControl, Unwind};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandToken, PoolKind};

thread_local! {
    /// What [`reading`] runs ahead of each of its readings.
    static AT_READING: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// The disk's clock, which the hand-back reads behind the record of the stream's end and ahead of its first pick.
fn reading() -> Option<u64> {
    AT_READING.with_borrow_mut(|at| {
        if let Some(at) = at {
            at();
        }
    });
    clock_us()
}

/// The gated owner's tenure, with the cause of its end put to `1` where it has none of its own.
struct Ends<'s>(By<'s>, Option<&'static str>);

impl<'a> Tenure<'a, Sim<'a>> for Ends<'_> {
    fn over<W: Inside<'a, Sim<'a>>>(self, rig: &mut Sim<'a>, inside: &mut W) -> Tenured {
        let tenured = self.0.over(rig, inside);
        Tenured {
            ended: tenured.ended.or(self.1.map(str::to_owned)),
            ..tenured
        }
    }
}

fn owns(control: &SimControl) -> Vec<CommandToken> {
    let held = control.held().into_iter().map(|held| held.token);
    held.filter(|token| own(*token)).collect()
}

/// What a hand-back left: the tenure and what its owner told, the drivers that the rig started and stopped, whether the
/// stop came `behind` the unwound pick, the records of the disk in their order, and the buffers that are out.
struct Left {
    tenured: Tenured,
    told: String,
    drivers: (u32, u32),
    behind: bool,
    lines: Vec<Value>,
    kept: u32,
}

/// `handed_back` runs an armed owner whose stream has a write of each extent out that the device holds. At the driver's
/// hand-back, behind the record of the stream's end, one of the four ends and the next pick unwinds behind its push. The
/// rig `refuses` the stop of the driver or takes it, and the driver's queue is empty behind either answer.
fn handed_back(doubled: Doubled, refuses: bool, cause: Option<&'static str>) -> Left {
    let cycle = Cycle::new();
    let (base, dir) = (cycle.base(), cycle.dir());
    enters(base, 1, OWN.takeover);
    let arena = shape().arena(TestPlatform::heap(4096));
    let free = |arena: &BufferArena<TestPlatform>| arena.report(PoolKind::ReceiveWrite).free;
    let whole = free(&arena);
    let mut rig = roomy(&arena);
    rig.stop_refuses = refuses;
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let (drivers, behind) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let stopped = Rc::new(RefCell::new(None::<SimControl>));
    let (watched, counted, stood, last) = (
        Rc::clone(&attached),
        Rc::clone(&drivers),
        Rc::clone(&behind),
        Rc::clone(&stopped),
    );
    rig.watch = Some(Box::new(move |control| {
        counted.set(counted.get() + u32::from(control.is_some()));
        if let (None, Some(ended)) = (control, watched.replace(control.cloned())) {
            stood.set(ended.scripted_unwind().0.is_none());
            assert!(ended.pending() > 0, "the writes with no terminal");
            last.replace(Some(ended));
        }
    }));
    let (barrier, _free) = Barrier::ahead_of(|_| false);
    let (holding, four) = (AtomicBool::new(false), Arc::new(AtomicBool::new(false)));
    let holding = Arc::new(holding);
    let (holds, fours, device) = (
        Arc::clone(&holding),
        Arc::clone(&four),
        Rc::clone(&attached),
    );
    SERVICING.set(Some(Box::new(move || {
        let attached = device.borrow();
        let due = holds.load(Ordering::Acquire) && !fours.load(Ordering::Acquire);
        if let Some(control) = attached.as_ref().filter(|_| due) {
            let out = owns(control);
            assert_eq!(out.len(), EXTENTS, "the running stream's writes");
            out.iter().for_each(|token| control.hold(*token));
            fours.store(true, Ordering::Release);
        }
    })));
    let (lines, mut begun) = (Arc::clone(&barrier), false);
    AT_READING.set(Some(Box::new(move || {
        let ended = lines.lines.lock().unwrap();
        let ended = ended.last().is_some_and(|line| !line["ended"].is_null());
        if let Some(control) = (attached.borrow().as_ref()).filter(|_| ended && !begun) {
            begun = true;
            control.release(owns(control)[0]);
            control.tick(64);
            control.unwind_next(Some(Unwind::Pushed));
        }
    })));
    let (requested, open) = (AtomicBool::new(false), dir.join(record_name("open", 1)));
    let (tenured, told) = captured_undeferred(|| {
        std::thread::scope(|threads| {
            threads.spawn(|| {
                let _requested = Raised(&requested);
                waits(|| open.exists());
                asked(&cycle.exercise, dir);
                waits(|| standing(dir).is_some());
                holding.store(true, Ordering::Release);
                waits(|| four.load(Ordering::Acquire));
            });
            let shape = shortened(shape(), OWN.takeover).unwrap();
            let armed = Armed {
                dir: dir.to_path_buf(),
                base: base.clone(),
                form: Form::Own,
                former: true,
                ordinal: 1,
                ends: shape.bytes,
                clock: reading,
                patience_us: PATIENCE_US,
            };
            let run = Run {
                requested: Some(&requested),
                stops_at_open: false,
                shape,
                ..Run::of(1)
            };
            let tenure = Ends(By(&cycle.setup, run), cause);
            super::tenured(&mut rig, doubled, Arming::Plain, tenure, Some(armed)).0
        })
    });
    unhooked();
    AT_READING.take();
    let queued = stopped.borrow().as_ref().map(SimControl::pending);
    assert_eq!(queued, Some(0), "a stopped driver's queue runs nothing");
    Left {
        tenured: tenured.expect("the unwind ends in the tenure's cause"),
        told,
        drivers: (drivers.get(), rig.stops),
        behind: behind.get(),
        lines: barrier.lines.lock().unwrap().clone(),
        kept: whole - free(&arena),
    }
}

/// A pick of the driver that unwinds at the hand-back ends the tenure as failed, and the rig stops the driver it
/// started, once and behind that pick. The closing record counts the terminal that the pick pushed. The buffers of the
/// three writes with none return to their pool behind a stop that the rig proved, one that it calls unfinished among them,
/// and stay out behind one that it did not. The device can run none of the three behind a proven stop. The owner tells
/// what the pick said. A tenure that ended with another cause keeps it, and its owner tells of the pick beside it. An
/// adapter that let the unwind go on would hand the rig no driver to stop.
#[test]
fn a_pick_that_unwinds_at_the_hand_back_hands_the_rig_its_driver_and_ends_the_tenure_as_failed() {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was told.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::adapter_tests::a_pick_that_unwinds_at_the_hand_back_hands_the_rig_its_driver_and_ends_the_tenure_as_failed",
        Duration::from_secs(120),
        || {
            let unfinished = Stopped::Unfinished("stop-driver".to_owned());
            for (proven, refuses, cause) in [
                (true, false, None),
                (false, false, None),
                (true, false, Some("another cause")),
                (true, true, None),
            ] {
                let doubled = match proven {
                    true => Doubled::new(),
                    false => Doubled::unproven_at_stop(),
                };
                let left = handed_back(doubled, refuses, cause);
                let tenured = &left.tenured;
                assert_eq!((left.drivers, left.behind), ((1, 1), true), "{tenured:?}");
                let clean = proven && !refuses;
                assert_eq!(tenured.stopped == Stopped::Clean, clean, "{tenured:?}");
                assert_eq!(tenured.stopped == unfinished, refuses, "{tenured:?}");
                assert_eq!(matches!(tenured.stopped, Stopped::Unproven(_)), !proven);
                assert_eq!(left.kept, if proven { 0 } else { 3 }, "{tenured:?}");
                assert_eq!(tenured.ended.as_deref(), cause.or(Some("takeover-pick")));
                assert!(!ended_clean(tenured), "{tenured:?}");
                let [_, ended, closing] = &left.lines[..] else {
                    panic!(
                        "the stream's record, its end and the closing one: {:?}",
                        left.lines
                    );
                };
                // Each write that ended landed whole, which the simulated driver states as the kernel's count of one unit. So a
                // record holds one row of that status. A stream whose four writes the case held ahead of any end has no
                // terminal at its own end, and that record holds no row. A row counts the writes that ended, so none
                // states 0.
                let landed =
                    |record: &Value| match &record["ended"]["terminals"].as_array().unwrap()[..] {
                        [] => 0,
                        [row] => {
                            let count = row["count"].as_u64().unwrap();
                            assert_eq!(*row, json!({"status": {"kernel": UNIT}, "count": count}));
                            assert_ne!(count, 0, "a row of terminals with no write");
                            count
                        }
                        rows => panic!("the terminals of one status: {rows:?}"),
                    };
                assert_eq!(landed(closing), landed(ended) + 1);
                let outstanding = |record: &Value| record["ended"]["outstanding"].clone();
                assert_eq!(
                    (outstanding(ended), outstanding(closing)),
                    (json!(4), json!(3))
                );
                assert!(
                    left.told
                        .contains("cell: takeover-pick: the driver unwound\n"),
                    "{:?}",
                    left.told
                );
                let beside = "cell: takeover-pick: the tenure ended with \"another cause\", and its driver unwound in a call of the hand-back\n";
                assert_eq!(
                    left.told.contains(beside),
                    cause.is_some(),
                    "{:?}",
                    left.told
                );
            }
        },
    );
}
