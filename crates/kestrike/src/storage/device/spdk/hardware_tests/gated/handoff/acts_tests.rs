use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::super::super::cell::channel::{Call, Replied};
use super::super::super::cell::ledger::Book;
use super::super::super::cell::measure::Stopped;
use super::super::super::cell::ops::{Op, Request};
use super::super::super::cell::owner::Opened;
use super::super::commands::counted;
use super::super::commands_tests::{SPAN, remote};
use super::super::crash::filled;
use super::super::crash_tests::{Cycle, Hosting, fill, tenure_as, untouched};
use super::super::instants::Given;
use super::super::owner::{REPORT_PERIOD_US, WINDOW_US};
use super::super::owner_tests::{Doubled, rig, shape, shard_record, widened};
use super::super::successor;
use super::acts::{Acts, standby};
use super::limits::limits_of;
use super::tenure::{arming, standing};
use crate::bind::OwnerLock;
use crate::failover::bounds::Bounds;
use crate::failover::records::{ShardRecord, StatedLimits, VolumeRecord};
use crate::host::lane::PASS_HOOK;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;

pub(super) const STANDBY: &str = "i-0bbbbbbbbbbbbbbb0";

/// Runs until `met` holds or the span of a case's owner has passed, and returns which.
pub(super) fn waits(met: impl Fn() -> bool) -> bool {
    let begun = Instant::now();
    while !met() {
        if begun.elapsed() >= SPAN {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

/// The shard record of the store of `lock`, read beside an owner of this process that holds the store open.
pub(super) fn stored(lock: &OwnerLock) -> Result<ShardRecord, String> {
    let (mut client, shard) = crate::soak::store::reconciler_client(lock)?;
    let read = client.read::<ShardRecord>(Key::Shard(shard));
    Ok(*read.map_err(|error| format!("{error:?}"))?.value())
}

/// The limits that the second host's enrolled pair states in the store of `lock`.
pub(super) fn enrolled(lock: &OwnerLock) -> Option<StatedLimits> {
    let active = stored(lock).unwrap().active;
    let (mut client, _) = crate::soak::store::reconciler_client(lock).unwrap();
    let read = client.read::<VolumeRecord>(Key::Volume(active)).unwrap();
    read.value().stated(successor::host())
}

/// The limits of a second host that starts with the words of `cycle`, as the case's owners are sized.
pub(super) fn limits(cycle: &Cycle) -> StatedLimits {
    let refills = Given::default().refills(&cycle.acts).unwrap();
    let pattern = counted(&cycle.acts).refilling(refills).unwrap();
    limits_of(&widened(&shape()), pattern).unwrap()
}

fn bounds() -> Bounds {
    Bounds::new(8, 1, WINDOW_US, 1_000_000, REPORT_PERIOD_US, 0).unwrap()
}

/// The owner serves on behind the four acts, played on its own thread over the store that it holds open: it completes 20
/// further views, acknowledges a fill and commits a later checkpoint over the record that names the standby, and its
/// tenure ends at the requested stop alone. It holds with the store's requests on the owner's thread and on a lane of
/// its own. The case takes the handoff's hold of the pass away, so that the owner publishes again, and asks for no
/// transfer.
#[test]
fn the_owner_serves_and_publishes_on_behind_the_four_acts_that_name_its_standby() {
    for threaded in [false, true] {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let ((mut rig, _), mut doubled) = (rig(&arena), Doubled::new());
        let [go, more, landed] = [const { AtomicBool::new(false) }; 3];
        let [viewed, played] = [const { AtomicU64::new(0) }; 2];
        let lock = &cycle.setup.lock;
        let bound = crate::failover::fresh::tests::local_record();
        let standby = standby(&bound.binding().volume, STANDBY).unwrap();
        let (acts, before) = (
            RefCell::new(Acts::of(standby, limits(&cycle), bounds())),
            Cell::new(None::<ShardRecord>),
        );
        let capture = |record: ShardRecord| record.checkpoint.map(|named| named.capture);
        let turn = || {
            let (_, seen) = standing().unwrap();
            viewed.store(seen, Ordering::Release);
            if go.load(Ordering::Acquire)
                && before.get().is_none()
                && acts.borrow_mut().turned(lock).unwrap()
            {
                before.set(Some(stored(lock).unwrap()));
                played.store(seen, Ordering::Release);
            }
            if more.load(Ordering::Acquire) && !landed.load(Ordering::Acquire) {
                let later = capture(stored(lock).unwrap()) > before.get().and_then(capture);
                landed.store(later, Ordering::Release);
            }
        };
        let (exercise, given) = (&cycle.exercise, Given::default());
        let dir = cycle.dir();
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &given), (0, String::new()));
            go.store(true, Ordering::Release);
            let all = waits(|| played.load(Ordering::Acquire) > 0);
            assert!(all, "the acts commit");
            let further = played.load(Ordering::Acquire) + 20;
            let on = waits(|| viewed.load(Ordering::Acquire) >= further);
            assert!(on, "twenty further views");
            let book = Book::open(dir, &exercise.header()).unwrap().unwrap();
            let (key, version) = filled(&book.0)[0];
            let request = Request {
                op: Op::Fill,
                key,
                version: version + 1,
                class: cycle_class(exercise, key),
            };
            more.store(true, Ordering::Release);
            let replied = remote(dir).unwrap().call(request).unwrap().replied;
            assert!(matches!(replied, Replied::Acked), "{replied:?}");
            let published = waits(|| landed.load(Ordering::Acquire));
            assert!(published, "the next Publish lands");
        };
        let hosting = Hosting {
            turn: &turn,
            threaded,
            ..Hosting::OWN
        };
        let _armed = arming(cycle.base(), 1, limits(&cycle));
        PASS_HOOK.set(None);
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
    }
}

fn cycle_class(exercise: &super::super::super::cell::exercise::Exercise, key: u64) -> usize {
    exercise.loaded().unwrap().0.class(key)
}
