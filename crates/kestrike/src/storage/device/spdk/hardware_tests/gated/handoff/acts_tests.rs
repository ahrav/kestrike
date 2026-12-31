use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::super::super::cell::channel::{Call, Replied};
use super::super::super::cell::ledger::Book;
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::owner::Opened;
use super::super::commands_tests::{SPAN, remote};
use super::super::crash::filled;
use super::super::crash_tests::{Cycle, Hosting, fill, tenure_as, untouched};
use super::super::instants::Given;
use super::super::owner::{REPORT_PERIOD_US, WINDOW_US};
use super::super::owner_tests::{Doubled, rig, shape, shard_record};
use super::super::successor;
use super::VIEWS;
use super::acts::{Acts, standby};
use crate::failover::bounds::Bounds;
use crate::failover::records::ShardRecord;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;

const STANDBY: &str = "i-0bbbbbbbbbbbbbbb0";

/// Runs until `met` holds or the span of a case's owner has passed, and returns which.
fn waits(met: impl Fn() -> bool) -> bool {
    let begun = Instant::now();
    while !met() {
        if begun.elapsed() >= SPAN {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

fn bounds() -> Bounds {
    Bounds::new(8, 1, WINDOW_US, 1_000_000, REPORT_PERIOD_US, 0).unwrap()
}

/// The owner serves on behind the four acts, played on its own thread over the store that it holds open: it completes 20
/// further views, acknowledges a fill and commits a later checkpoint over the record that names the standby, and its
/// tenure ends at the requested stop alone. It holds with the store's requests on the owner's thread and on a lane of
/// its own.
#[test]
fn the_owner_serves_and_publishes_on_behind_the_four_acts_that_name_its_standby() {
    for threaded in [false, true] {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let ((mut rig, _), mut doubled) = (rig(&arena), Doubled::new());
        let (go, played, more) = (
            AtomicBool::new(false),
            AtomicU64::new(0),
            AtomicBool::new(false),
        );
        let (views, landed) = (AtomicU64::new(0), AtomicBool::new(false));
        let lock = &cycle.setup.lock;
        let binding = crate::failover::fresh::tests::local_record();
        let volume = binding.binding().volume.clone();
        let acts = RefCell::new(Acts::of(standby(&volume, STANDBY).unwrap(), bounds()));
        let (before, longest) = (Cell::new(None), Cell::new(Duration::ZERO));
        let read = || {
            let (mut client, shard) = crate::soak::store::reconciler_client(lock).unwrap();
            *client
                .read::<ShardRecord>(Key::Shard(shard))
                .unwrap()
                .value()
        };
        let turn = || {
            views.store(VIEWS.get(), Ordering::Release);
            if go.load(Ordering::Acquire) && played.load(Ordering::Acquire) == 0 {
                let begun = Instant::now();
                let done = acts.borrow_mut().turned(lock).unwrap();
                longest.set(longest.get().max(begun.elapsed()));
                if done {
                    before.set(Some(read()));
                    played.store(VIEWS.get(), Ordering::Release);
                }
            }
            if more.load(Ordering::Acquire) && !landed.load(Ordering::Acquire) {
                let named = |record: ShardRecord| record.checkpoint.map(|named| named.capture);
                let later = named(read()) > before.get().and_then(named);
                landed.store(later, Ordering::Release);
            }
        };
        let exercise = &cycle.exercise;
        let given = Given::default();
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &given), (0, String::new()));
            go.store(true, Ordering::Release);
            assert!(
                waits(|| played.load(Ordering::Acquire) > 0),
                "the acts commit"
            );
            let from = played.load(Ordering::Acquire);
            let on = || views.load(Ordering::Acquire) >= from + 20;
            assert!(waits(on), "twenty further views");
            let book = Book::open(cycle_dir(exercise), &exercise.header())
                .unwrap()
                .unwrap();
            let (key, version) = filled(&book.0)[0];
            let request = Request {
                op: Op::Fill,
                key,
                version: version + 1,
                class: exercise.loaded().unwrap().0.class(key),
            };
            more.store(true, Ordering::Release);
            let replied = remote(cycle_dir(exercise))
                .unwrap()
                .call(request)
                .unwrap()
                .replied;
            assert!(matches!(replied, Replied::Acked), "{replied:?}");
            assert!(
                waits(|| landed.load(Ordering::Acquire)),
                "the next Publish lands"
            );
        };
        let hosting = Hosting {
            turn: &turn,
            threaded,
            ..Hosting::OWN
        };
        let rigs = (&mut rig, &mut doubled);
        let (tenured, (), _) =
            tenure_as(&cycle, rigs, (1, &given), untouched(), &hosting, commands);
        assert_eq!(
            (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
            (Opened::Cold, &Stopped::Clean, None),
            "{threaded}: {tenured:?}"
        );
        let (before, after) = (before.get().unwrap(), shard_record(&cycle.setup));
        assert_eq!(after.standby, Some(successor::host()), "{after:?}");
        assert_eq!(
            (after.generation, after.owner, after.attempts),
            (before.generation, before.owner, before.attempts),
            "{after:?}"
        );
        eprintln!(
            "threaded {threaded}: longest act {:?}, views {} behind the acts at {}",
            longest.get(),
            views.load(Ordering::Acquire),
            played.load(Ordering::Acquire)
        );
    }
}

fn cycle_dir(exercise: &super::super::super::cell::exercise::Exercise) -> &std::path::Path {
    &exercise.base.state
}
