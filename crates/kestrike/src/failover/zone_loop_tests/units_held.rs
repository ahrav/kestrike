use crate::failover::records::Host;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::plan::{Survey, Unit};

use super::actuate::{Cell, fence, relist, shard};
use super::config::config_of;
use super::directory::shard_entry;
use super::units::slot_host;

const HOSTS: u64 = 12;
const SERVED: u32 = 6;

fn zone(limit: Option<u32>) -> ZoneBounds {
    let mut config = config_of(16);
    if let Some(limit) = limit {
        config.enroll_inflight_max = limit;
        config.calls_per_tick = config.calls_per_tick.max(limit + 1);
    }
    config.validate().unwrap()
}

fn row_of(survey: &Survey, number: u32) -> String {
    let mut rows = survey.plan().shards.iter();
    let row = rows.find(|row| row.shard == shard(number));
    row.map_or("unread".to_owned(), |row| {
        format!("{:?}, {:?}, {:?}", row.state, row.blocker, row.unit)
    })
}

fn units(survey: &Survey, shards: std::ops::RangeInclusive<u32>, unit: Unit) -> usize {
    let rows = survey.plan().shards.iter();
    rows.filter(|row| shards.clone().any(|number| row.shard == shard(number)))
        .filter(|row| row.unit == unit)
        .count()
}

fn waits(outcomes: &[Outcome]) -> usize {
    let waiting = Verdict::Wait(Reason::OwnerNotReady);
    outcomes.iter().filter(|o| o.verdict == waiting).count()
}

#[derive(Debug)]
struct BringUp {
    named: Vec<Option<usize>>,
    inflight: usize,
    held_by_stuck: usize,
    waiting: usize,
    not_ready: usize,
    attaches: usize,
    rows: Vec<String>,
}

fn bring_up(stuck: u32, first: bool, limit: Option<u32>, ticks: usize) -> BringUp {
    let mut cell = Cell::with(HOSTS, stuck + SERVED, false, zone(limit));
    let served = match first {
        true => stuck + 1..=stuck + SERVED,
        false => 1..=SERVED,
    };
    let unfenced = match first {
        true => 1..=stuck,
        false => SERVED + 1..=SERVED + stuck,
    };
    for number in served.clone() {
        fence(cell.store(), number);
    }
    let mut named = vec![None; SERVED as usize];
    let (mut not_ready, mut last) = (0, None);
    for tick in 1..=ticks {
        let (survey, outcomes) = cell.tick();
        not_ready += waits(&outcomes);
        for (slot, number) in named.iter_mut().zip(served.clone()) {
            if slot.is_none() && cell.shard(number).standby.is_some() {
                *slot = Some(tick);
            }
        }
        last = Some(survey);
    }
    let last = last.unwrap();
    let bare = served
        .clone()
        .filter(|number| cell.shard(*number).standby.is_none());
    BringUp {
        named,
        inflight: last.plan().inflight,
        held_by_stuck: units(&last, unfenced, Unit::Held),
        waiting: units(&last, served.clone(), Unit::Waiting),
        not_ready,
        attaches: cell.attach_calls().len(),
        rows: bare.map(|number| row_of(&last, number)).collect(),
    }
}

fn settled(stuck: u32) -> Cell {
    let mut cell = Cell::with(HOSTS, SERVED + stuck, false, zone(None));
    for number in 1..=SERVED {
        fence(cell.store(), number);
    }
    relist(&mut cell, |shards| {
        shards.retain(|entry| (1..=SERVED).any(|number| entry.shard == shard(number)));
    });
    cell.run_until(300, |cell| {
        (1..=SERVED).all(|number| cell.shard(number).standby.is_some())
    });
    relist(&mut cell, |shards| {
        shards.extend((SERVED + 1..=SERVED + stuck).map(shard_entry));
    });
    for _ in 0..12 {
        cell.tick();
    }
    cell
}

#[derive(Debug)]
struct Loss {
    exposed: Vec<u32>,
    named: Vec<Option<usize>>,
    inflight: usize,
    held_by_stuck: usize,
    waiting: usize,
    rows: Vec<String>,
    attaches: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Nothing,
    SlotHostLost,
    Restart,
    Fenced,
    Delisted,
}

fn loss(stuck: u32, fresh: bool, then: Then, ticks: usize) -> Loss {
    let mut cell = settled(stuck);
    let before = cell.attach_calls().len();
    let lost: Host = cell.shard(1).standby.unwrap();
    let exposed: Vec<u32> = (1..=SERVED)
        .filter(|number| cell.shard(*number).standby == Some(lost))
        .collect();
    cell.lose(lost.get());
    if fresh {
        let owner = cell.shard(1).owner;
        cell.lose(owner.get());
    }
    let mut named = vec![None; exposed.len()];
    let mut last = None;
    for tick in 1..=ticks {
        if tick == 60 {
            match then {
                Then::Nothing => {}
                Then::SlotHostLost => {
                    let host = slot_host(&cell, SERVED + 1).unwrap();
                    cell.lose(host.get());
                }
                Then::Restart => cell.restart(),
                Then::Fenced => fence(cell.store(), SERVED + 1),
                Then::Delisted => relist(&mut cell, |shards| {
                    shards.retain(|entry| (1..=SERVED).any(|number| entry.shard == shard(number)));
                }),
            }
        }
        let (survey, _) = cell.tick();
        for (slot, number) in named.iter_mut().zip(&exposed) {
            let standby = cell.shard(*number).standby;
            if slot.is_none() && standby.is_some_and(|host| host != lost) {
                *slot = Some(tick);
            }
        }
        last = Some(survey);
    }
    let last = last.unwrap();
    Loss {
        rows: exposed
            .iter()
            .map(|number| row_of(&last, *number))
            .collect(),
        exposed,
        named,
        inflight: last.plan().inflight,
        held_by_stuck: units(&last, SERVED + 1..=SERVED + stuck, Unit::Held),
        waiting: units(&last, 1..=SERVED, Unit::Waiting),
        attaches: cell.attach_calls().len() - before,
    }
}

fn unreserved(row: &str, need: &str) -> bool {
    row.starts_with(&format!("Enrolling {{ need: {need}, phase: Unreserved"))
        && row.ends_with(", None, Absent")
}

#[test]
fn four_shards_whose_owner_never_fences_hold_every_unit_of_a_bring_up() {
    let three = bring_up(3, true, None, 200);
    let one_at_a_time = [7, 11, 15, 19, 23, 27].map(Some);
    assert_eq!(three.named, one_at_a_time);
    assert_eq!((three.inflight, three.held_by_stuck), (3, 3));
    assert_eq!((three.waiting, three.not_ready), (0, 588));
    for stuck in [4, 5, 6] {
        let run = bring_up(stuck, true, None, 200);
        assert_eq!(run.named, [None; 6], "{stuck}");
        assert_eq!((run.inflight, run.held_by_stuck, run.attaches), (4, 4, 0));
        assert_eq!((run.waiting, run.not_ready), (0, 784));
        assert!(
            run.rows.iter().all(|row| unreserved(row, "Standby")),
            "{run:?}"
        );
    }
    let behind = bring_up(6, false, None, 200);
    assert_eq!(behind.named, [7, 7, 7, 7, 11, 11].map(Some));
    assert_eq!((behind.inflight, behind.held_by_stuck), (4, 4));
}

#[test]
fn the_limit_decides_how_many_such_shards_stop_a_bring_up() {
    assert_eq!(bring_up(1, true, Some(1), 200).named, [None; 6]);
    assert_eq!(bring_up(2, true, Some(2), 200).named, [None; 6]);
    let seven = bring_up(7, true, Some(8), 200);
    assert!(seven.named.iter().all(Option::is_some), "{seven:?}");
    let eight = bring_up(8, true, Some(8), 200);
    assert_eq!(eight.named.iter().flatten().count(), 2, "{eight:?}");
}

#[test]
fn a_lost_standby_is_replaced_beside_three_such_shards_and_never_beside_four() {
    for stuck in 0..=3 {
        assert_eq!(loss(stuck, false, Then::Nothing, 200).named, [Some(7)]);
    }
    for stuck in [4, 5] {
        let run = loss(stuck, false, Then::Nothing, 200);
        assert_eq!(run.exposed, [1]);
        assert_eq!((run.named.as_slice(), run.attaches), (&[None][..], 0));
        assert_eq!((run.inflight, run.held_by_stuck, run.waiting), (4, 4, 0));
        assert!(unreserved(&run.rows[0], "Standby"), "{run:?}");
    }
}

#[test]
fn a_shard_with_no_owner_and_no_standby_gets_no_fresh_host_beside_four_such_shards() {
    assert_eq!(loss(3, true, Then::Nothing, 200).named, [Some(7)]);
    let run = loss(4, true, Then::Nothing, 200);
    assert_eq!((run.named.as_slice(), run.attaches), (&[None][..], 0));
    assert!(unreserved(&run.rows[0], "Fresh"), "{run:?}");
}

#[test]
fn a_fence_or_a_shorter_directory_returns_a_unit_and_a_lost_host_or_a_new_loop_does_not() {
    assert_eq!(loss(4, false, Then::SlotHostLost, 200).named, [None]);
    assert_eq!(loss(4, false, Then::Restart, 200).named, [None]);
    assert_eq!(loss(4, false, Then::Fenced, 200).named, [Some(66)]);
    let delisted = loss(4, false, Then::Delisted, 200);
    assert_eq!((delisted.named, delisted.inflight), (vec![Some(63)], 0));
}

#[test]
fn a_shard_whose_standby_s_host_ends_gets_another_beside_four_shards_whose_owner_never_fences() {
    let three = loss(3, false, Then::Nothing, 200);
    let four = loss(4, false, Then::Nothing, 200);
    assert_eq!(three.named, [Some(7)]);
    assert_eq!(four.named, three.named, "{four:?}");
}
