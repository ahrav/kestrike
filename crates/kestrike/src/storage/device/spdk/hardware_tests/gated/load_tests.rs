use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::cell::channel::{Call, Remote, Replied};
use super::super::cell::exercise::record_name;
use super::super::cell::measure::{Stopped, clock_us};
use super::super::cell::owner::{Opened, Shape};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::instants::{Given, Rate};
use super::load::Plan;
use super::ops_tests::{bytes, fill, get, hit};
use super::owner::SERVICING;
use super::owner_tests::{Doubled, Run, shape, tenured_by};
use super::sizing::{self, Pattern, Wide};
use crate::bind::authority_tests::owner_setup;
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;

const SPAN: Duration = Duration::from_secs(20);

/// A refill of the load re-sends a row the owner acknowledged, and the device may still spoil it: here the
/// device writes the refill's new copy with other bytes and reports the write whole, so the owner publishes
/// the record over a copy that does not hold the row's bytes, acknowledges the refill, and stops clean with
/// that record durable. The load's one refill is of key 0, the first key the owner acknowledged.
///
/// The next tenure opens warm and reads both keys. Key 1, which no refill touched, answers its row's bytes.
/// Key 0 answers no hit: the cache reads the spoiled copy, finds it other than its header states and serves
/// none of it. No reader takes other bytes for the row's, and a judge has a plain answer to hold: the
/// takeover's check owes a hit of every key whose last row is a fill and reads `check:3` for this one, and a
/// crash cycle's check gives no result for a reuse read that is neither an exact hit nor a miss. Neither
/// excuses the key for the refill that stood open on it.
#[test]
fn a_refill_whose_new_copy_the_device_spoils_behind_a_durable_record_is_served_as_no_hit() {
    let words = Given {
        rate: Some(Rate {
            operations: 16_000,
            bytes: 1_048_576_000,
        }),
        load: 1,
        ..Given::default()
    };
    let roomy = Shape {
        bytes: 1 << 28,
        keys: 96,
        ..shape()
    };
    let (ruled_shape, ruled) = sizing::ruled_as(roomy, &words).unwrap();
    let ruled = ruled.unwrap();
    let wide = Wide {
        shape: &ruled_shape,
        width: ruled.shaped.puts,
        ruled: Some(ruled),
    };
    let pattern = Pattern {
        fills: 2 + ruled.load,
        invalidations: 0,
    };
    let sized = sizing::sized(&wide, pattern, &super::owner::BOUNDS).unwrap();
    let payload_unit = sized.layout.units;
    let arena = sizing::arena(&wide, TestPlatform::heap(4096)).unwrap();
    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &ruled_shape);
    // From `arming` on, the first write the device has ready in the payload is the refill's: the hook spoils it.
    let (arming, spoiled) = (Arc::new(AtomicBool::new(false)), Rc::new(Cell::new(false)));
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let watched = Rc::clone(&attached);
    rig.watch = Some(Box::new(move |control| {
        *watched.borrow_mut() = control.cloned();
    }));
    let (armed, spoiling) = (Arc::clone(&arming), Rc::clone(&spoiled));
    let servicing = move || {
        let attached = attached.borrow();
        let Some(control) = attached.as_ref().filter(|_| !spoiling.get()) else {
            return;
        };
        if !armed.load(Ordering::Acquire) {
            return;
        }
        let stage = Stage::Execute;
        for (token, candidate) in control
            .ready(stage)
            .into_iter()
            .zip(control.candidates(stage))
        {
            let word = candidate.0;
            let start = u64::from_be_bytes([0, 0, 0, 0, 0, word[13], word[14], word[15]]);
            if word[10] == 1 && start >= payload_unit && !spoiling.get() {
                control.fault(token, Fault::CorruptSuccess);
                spoiling.set(true);
            }
        }
    };
    SERVICING.with(|hook| *hook.borrow_mut() = Some(Box::new(servicing)));
    let dir = setup.state.clone();
    let largest = ruled_shape.largest().unwrap();
    let table = dir.join(record_name(super::table::KIND, 1));
    let run_of = |ordinal: u64, load: Option<Plan>, requested: &'static AtomicBool| Run {
        shape: ruled_shape.clone(),
        width: Some(wide.width),
        ruled: wide.ruled,
        load,
        pattern,
        requested: Some(requested),
        stops_at_open: false,
        ..Run::of(ordinal)
    };
    static FIRST: AtomicBool = AtomicBool::new(false);
    static SECOND: AtomicBool = AtomicBool::new(false);
    let mut doubled = Doubled::new();
    let first = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let clock = clock_us as fn() -> Option<u64>;
            let mut remote = Remote::adopt(&dir, (RUN, CYCLE), largest, (clock, SPAN)).unwrap();
            for key in 0..2 {
                let reply = remote.call(fill(key, 1, 0)).unwrap();
                assert_eq!(reply.replied, Replied::Acked, "key {key}");
            }
            arming.store(true, Ordering::Release);
            // The table record states the load's tally: the client waits for the refill's acknowledgment.
            let acked = || {
                let text = std::fs::read_to_string(&table).unwrap_or_default();
                text.contains("\"refills\":1,\"acked\":1")
            };
            let begun = Instant::now();
            while !acked() && begun.elapsed() < SPAN {
                std::thread::sleep(Duration::from_millis(1));
            }
            FIRST.store(true, Ordering::Release);
            acked()
        });
        let plan = Plan {
            gets: 0,
            puts: 1,
            refills: ruled.load,
            acts: 2,
        };
        let tenured = tenured_by(
            &mut rig,
            &mut doubled,
            &setup,
            run_of(1, Some(plan), &FIRST),
        );
        (tenured, client.join().unwrap())
    });
    SERVICING.with(|hook| hook.borrow_mut().take());
    let (tenured, acked) = first;
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{tenured:?}"
    );
    assert!(
        acked && spoiled.get(),
        "the owner acknowledged the refill whose write the device spoiled"
    );

    let (tenured, answers) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let clock = clock_us as fn() -> Option<u64>;
            let mut remote = Remote::adopt(&dir, (RUN, CYCLE), largest, (clock, SPAN)).unwrap();
            let answers = [0, 1].map(|key| remote.call(get(key, 0)).map(|reply| reply.replied));
            SECOND.store(true, Ordering::Release);
            answers
        });
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run_of(2, None, &SECOND));
        (tenured, client.join().unwrap())
    });
    assert_eq!(tenured.open, Opened::Warm, "{tenured:?}");
    let [spoilt, whole] = answers.map(Result::unwrap);
    assert_eq!(hit(&whole), Some(&bytes(1, 1, 0)[..]), "{whole:?}");
    assert_eq!(hit(&spoilt), None, "{spoilt:?}");
    assert_eq!(
        spoilt,
        Replied::Error,
        "the cache serves none of the spoiled copy"
    );
}
