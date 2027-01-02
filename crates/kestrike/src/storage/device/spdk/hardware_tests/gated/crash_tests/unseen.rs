//! The cases of an invalidation whose reply the owner has not seen: the store lane tells its hook each side of the page
//! write that carries it.

use super::super::commands::ended_clean;
use super::super::owner_tests::shard_read;
use super::*;
use crate::failover::records::CoveragePage;
use crate::failover::retire::Target;
use crate::host::HostGate;
use crate::host::lane::{Done, Job, LANE_HOOK, Lane, LaneHook, PAGE_ASK, Point};
use crate::storage::checkpoint::{PossiblyNamed, SuffixBounds, SuffixLimits};
use crate::storage::page_coverage::PageRequest;
use crate::storage::store::{Key, Read, StoreError};
use crate::storage::{CpuSet, warm_sim};

/// The page of the cycle's shard as a client of the case's own reads it.
fn page(cycle: &Cycle) -> Read<CoveragePage> {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&cycle.setup.lock).unwrap();
    client.read(Key::Page(shard, 0)).unwrap()
}

/// A write that only returned is no proof: each request of a page, in either job that carries one, meets its two
/// points once, whatever it was answered, and no other job meets one. The read that the hook asks for is made for it
/// alone.
#[test]
fn each_page_request_of_either_job_meets_both_points_once_and_no_other_job_meets_one() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let plain = Given::default();
    let (tenured, (), _) = tenure(&cycle, (&mut rig, &mut Doubled::new()), (1, &plain), |_| ());
    assert!(ended_clean(&tenured), "{tenured:?}");
    let (client, (shard, ..)) = crate::soak::gated_client(&cycle.setup.lock).unwrap();
    let read = shard_read(&cycle.setup);
    let (own, volume, session) = (Target::of(read.value()), read.value().active, 1);
    let told: &'static Mutex<Vec<(Point, Option<u64>)>> = Box::leak(Box::default());
    let hook: LaneHook = Box::leak(Box::new(move |point| {
        told.lock().unwrap().push((point, None));
        if point == Point::PageReturned(0) {
            let asked = move |read: Result<Read<CoveragePage>, StoreError>| {
                let fence = read.unwrap().value().fence;
                told.lock().unwrap().last_mut().unwrap().1 = Some(fence);
            };
            PAGE_ASK.set(Some((Key::Page(shard, 0), Box::new(asked))));
        }
    }));
    let jobs = [
        Job::Page {
            requests: vec![PageRequest::reread(shard, 0)],
        },
        Job::PageStep {
            requests: vec![PageRequest::reread(shard, 0)],
            possible: PossiblyNamed::new((shard, session), warm_sim::layout(), None),
            read,
            own,
            bounds: SuffixBounds {
                limits: SuffixLimits {
                    flush_ns: 1,
                    queue_blocks: 8,
                    oldest_ns: 1 << 40,
                    uncertified: 16,
                    rest_ns: 50_000_000,
                },
                step: 6,
                margin: 5,
            },
            holds: (1_000, 4_000),
        },
        Job::View {
            volume,
            shard,
            sent_at: 7,
            paired: false,
        },
        Job::Mark,
    ];
    let storage = warm_sim::storage(1);
    LANE_HOOK.set(Some(hook));
    let mut kinds = Vec::new();
    std::thread::scope(|scope| {
        let (gate, cpus) = (HostGate::qualified(), CpuSet::current().unwrap());
        let mut lane = Lane::start(&gate, scope, &mut Some(client), &storage, cpus).unwrap();
        for job in jobs {
            lane.submit(job).unwrap();
            kinds.push(match lane.wait().unwrap() {
                Done::Page { .. } => "page",
                Done::PageStep { .. } => "page-step",
                Done::View { .. } => "view",
                Done::Marked => "mark",
                other => panic!("{other:?}"),
            });
        }
        drop(lane.end());
    });
    assert_eq!(kinds, ["page", "page-step", "view", "mark"]);
    let once = [
        (Point::PageSubmitted(0), None),
        (Point::PageReturned(0), Some(page(&cycle).value().fence)),
    ];
    assert_eq!(*told.lock().unwrap(), [once, once].concat());
}
