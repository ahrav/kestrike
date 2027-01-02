//! Cases of the ranks where the sample holds fewer readings than the load has members, and where members share a
//! reading. The cases of the lanes hold the whole order of smaller loads.

use std::sync::atomic::Ordering;

use super::super::super::allocation::AllocationId;
use super::super::super::extent::ExtentLocator;
use super::super::super::owner::{Pool, Storage};
use super::super::super::owner_fixture::{Shape, storage_shaped_as};
use super::super::super::policy::check_domain;
use super::super::super::portable::PortableExpiry;
use super::super::super::reserve::Restored;
use super::super::super::seeded::SplitMix64;
use super::super::super::test_platform::TestPlatform;
use super::super::lanes::Lists;
use super::super::{Ordered, Part, Tables, lane_len};
use super::{ByReading, SAMPLED};

const SLOTS: usize = 4096;
const WRITER: u64 = (1 << 32) | 4;

/// The publications ahead of the load.
const BEFORE: u64 = 10_000;

fn storage() -> Storage<TestPlatform> {
    let shape = Shape {
        units: SLOTS + 64,
        slots: SLOTS,
    };
    storage_shaped_as(shape, 8192)
}

/// The first unit of the extent of the member at `slot`: an order that the slots do not have.
fn place(slot: usize) -> u64 {
    (slot * 1_331 % SLOTS) as u64
}

/// The members from the oldest on, behind a check of every link.
fn listed(tables: &mut Tables<'_>) -> Vec<usize> {
    let queue = tables.queue();
    check_domain(&queue.nodes(), queue.domain(), |_| true);
    let mut list = queue.members();
    list.reverse();
    list
}

/// Loads a member of each reading that `readings` holds, at the slot of its place there, in `lanes` lanes and two folds, and
/// returns the members from the oldest on, and the load's ranks.
fn loaded(
    tables: &mut Tables<'_>,
    live: &Pool,
    readings: &[Option<u64>],
    lanes: usize,
) -> (Vec<usize>, Box<ByReading>) {
    live.insert_step.store(BEFORE, Ordering::Relaxed);
    let members = readings.iter().flatten().count();
    let mut ranks = Box::new(ByReading::none());
    ranks.sample(readings.iter().flatten().copied(), members, BEFORE);
    let capture = live.capture_lock().unwrap();
    let len = lane_len(SLOTS, lanes);
    for even in [true, false] {
        let round = |lane: usize| {
            let slots = (lane * len).min(SLOTS)..((lane + 1) * len).min(SLOTS);
            slots.filter(|slot| (slot % 2 == 0) == even && readings[*slot].is_some())
        };
        let reserve: Vec<u64> = (0..lanes).map(|lane| round(lane).count() as u64).collect();
        let mut folds = Vec::new();
        let split = tables.lanes(live, &capture, len, &reserve, Some(&ranks));
        for (at, mut lane) in split.enumerate() {
            for slot in round(at) {
                let reading = readings[slot].expect("the round holds loaded slots");
                let lifetime_ms = 1 + slot as u32 % 1000;
                let restored = Restored {
                    id: AllocationId::of_record_tag((slot as u64) << 32 | 1),
                    session: (1 << 32) | 2,
                    version: 1,
                    key: [slot as u8; 32],
                    fingerprint: slot as u64,
                    expiry: PortableExpiry {
                        deadline_ns: reading + u64::from(lifetime_ms) * 1_000_000,
                        lifetime_ms,
                    },
                    expires_at_s: 1 << 30,
                    locator: ExtentLocator::new(place(slot), 1).unwrap().ending_at(4096),
                    tail: 0,
                    visited: false,
                };
                lane.install(&restored, WRITER)
                    .expect("premise: the install");
            }
            folds.push(lane.done());
        }
        tables.fold_lanes(live, &capture, folds, Some(&mut ranks));
    }
    let clock = live.insert_step.load(Ordering::Relaxed);
    assert_eq!(clock, BEFORE + members as u64);
    let list = listed(tables);
    assert_eq!(list.len(), members, "every member is linked");
    (list, ranks)
}

#[test]
fn a_load_of_more_members_than_the_sample_holds_keeps_each_near_its_rank_and_the_list_by_step() {
    let mut rng = SplitMix64::new(3);
    for count in [1, 2, SAMPLED, SAMPLED + 1, 4_000, SLOTS] {
        let storage = storage();
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        let mut readings: Vec<_> = (0..SLOTS)
            .map(|at| (at < count).then(|| 5_000_000 + 7 * at as u64))
            .collect();
        for at in (1..SLOTS).rev() {
            readings.swap(at, rng.below(at as u64 + 1) as usize);
        }
        let (list, _) = loaded(&mut tables, live, &readings, 1);
        assert!(
            list.is_sorted_by_key(|&slot| tables.step(slot)),
            "{count} members: the list ascends by step from the tail"
        );
        let apart = if count <= SAMPLED { 0 } else { count / 16 };
        for (at, &slot) in list.iter().enumerate() {
            let rank = (readings[slot].unwrap() - 5_000_000) / 7;
            let step = tables.step(slot) - BEFORE;
            assert!(
                step.abs_diff(rank + 1) <= apart as u64
                    && (at as u64).abs_diff(rank) <= apart as u64,
                "{count} members: the member of rank {rank} from the oldest has step {step} and stands at {at}. The \
                 sample puts both within a sixteenth of the members"
            );
            assert!((1..=count as u64).contains(&step));
        }
        access.release();
    }
}

/// Publications of one millisecond take one reading.
#[test]
fn members_of_one_reading_share_a_step_and_stand_between_the_older_and_the_newer() {
    let storage = storage();
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let readings: Vec<_> = (0..SLOTS)
        .map(|slot| Some(1_000_000 * (1 + slot as u64 % 3)))
        .collect();
    let (list, _) = loaded(&mut tables, live, &readings, 1);
    let ages: Vec<_> = list.iter().map(|slot| slot % 3).collect();
    assert!(ages.is_sorted(), "by age, whatever the slot and the fold");
    let steps: Vec<_> = (0..4).map(|slot| tables.step(slot)).collect();
    assert!(steps[0] == steps[3] && steps[0] < steps[1] && steps[1] < steps[2]);
    access.release();
}

/// The order in parts over `readings`, its installs and its sorts on `lanes` lanes and each step of `run` members: the
/// list behind the last step, with the step count. Each step ends with a whole list whose parts stand where they
/// stood.
fn ordered(readings: &[Option<u64>], (run, lanes): (usize, usize)) -> (Vec<(u64, usize)>, usize) {
    let storage = storage();
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let (before, mut ranks) = loaded(&mut tables, live, readings, lanes);
    let stepped = |tables: &Tables<'_>, list: &[usize]| -> Vec<(u64, usize)> {
        list.iter().map(|&slot| (tables.step(slot), slot)).collect()
    };
    let steps = |list: &[(u64, usize)]| list.iter().map(|&(step, _)| step).collect::<Vec<_>>();
    let stood = steps(&stepped(&tables, &before));
    let mut turns = 0;
    loop {
        let sort = |lists: Lists<'_>, dealt: Vec<&[Part]>| {
            assert!(dealt.len() <= lanes, "a share a lane at the most");
            dealt
                .into_iter()
                .map(|parts| lists.by_place(parts))
                .collect()
        };
        let ended = tables.order_parts(&mut ranks, (run, lanes), sort);
        let list = listed(&mut tables);
        let list = stepped(&tables, &list);
        assert_eq!(
            steps(&list),
            stood,
            "turn {turns} of {run} on {lanes} lanes"
        );
        if ended == Ordered::Whole {
            access.release();
            return (list, turns);
        }
        turns += 1;
        assert!(turns <= SLOTS, "{lanes} lanes: no end");
    }
}

/// Loads of three sizes whose parts hold one to 1,365 members, each spread over the slots of every lane. One lane, two
/// and three leave the same list, member for member: by age, and by place inside an age.
#[test]
fn the_order_in_parts_is_by_place_inside_each_part_and_the_same_on_one_lane_two_and_three() {
    let of_four = |slot: usize| Some(5_000_000 + 7 * (slot as u64 * 2_731 % SLOTS as u64));
    let of_three = |slot: usize| Some(1_000_000 * (1 + slot as u64 % 3));
    let halved = |slot: usize| (slot % 2 == 1).then_some(5_000_000 + slot as u64 / 40);
    let scarce = |slot: usize| (slot.is_multiple_of(97)).then_some(5_000_000 + slot as u64);
    let loads: [&dyn Fn(usize) -> Option<u64>; 5] =
        [&of_four, &of_three, &halved, &scarce, &|_| None];
    for (load, reading) in loads.into_iter().enumerate() {
        let readings: Vec<_> = (0..SLOTS).map(reading).collect();
        for run in [1, 100, SLOTS] {
            let (list, turns) = ordered(&readings, (run, 1));
            let mut wanted = list.clone();
            wanted.sort_by_key(|&(step, slot)| (step, place(slot)));
            assert_eq!(list, wanted, "load {load}, {turns} turns of {run}");
            for lanes in [2, 3] {
                let (beside, turns) = ordered(&readings, (run, lanes));
                assert_eq!(
                    beside, list,
                    "load {load}, {turns} turns of {run}, {lanes} lanes"
                );
            }
            assert!(
                run < SLOTS || turns <= 2,
                "load {load}: a run of every member takes {turns} turns"
            );
        }
    }
    let (_, turns) = ordered(&(0..SLOTS).map(of_four).collect::<Vec<_>>(), (100, 2));
    assert!(
        turns == 25,
        "a run of 100 members over 4,096 takes {turns} turns ahead of the last: the sample makes 821 parts of some \
         five, and a turn takes 32 of them, sixteen a lane"
    );
}
