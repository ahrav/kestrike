use crate::failover::records::Host;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, ShardState};

use super::actuate::{Cell, census_of, shard, take_over};
use super::survey::state_of;

const PROTECTED: (ShardState, Option<Blocker>) = (ShardState::Protected, None);

/// The loop has enrolled and named shard 1's standby when `designated` returns.
fn designated(hosts: u64) -> Cell {
    let mut cell = Cell::new(hosts, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    cell
}

/// `tick` pairs the survey with shard 1's recorded standby and census slot host as they stand after the cell
/// actuates the survey's plan.
fn tick(cell: &mut Cell) -> (Survey, Option<Host>, Option<Host>) {
    let (survey, _) = cell.tick();
    let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    (survey, cell.shard(1).standby, slot.map(|slot| slot.host))
}

fn kinds(survey: &Survey) -> Vec<(&'static str, Host)> {
    let kind = |step: &Step| match *step {
        Step::Reserve { host, .. } => ("reserve", host),
        Step::RecordAttach { host, .. } => ("record", host),
        Step::Attach { host, .. } => ("attach", host),
        Step::Designate { host, .. } => ("designate", host),
        Step::End { host, .. } => ("end", host),
        Step::Detach { host, .. } => ("detach", host),
        Step::ReleaseAttach { host, .. } => ("release-attach", host),
        Step::Release { host, .. } => ("release", host),
        Step::Replace { .. } => panic!("no volume is lost"),
    };
    survey.plan().steps.iter().map(kind).collect()
}

#[test]
fn a_silent_standby_s_successor_is_enrolled_behind_the_bound_and_the_standby_stays_named_until_then()
 {
    let mut cell = designated(6);
    let record = cell.shard(1);
    let silent = record.standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for at in 0..10 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(silent), Some(silent))
        );
    }
    let (survey, named, slot) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != silent && successor != record.owner);
    assert_eq!((named, slot), (Some(silent), Some(successor)));
    let mut steps = Vec::new();
    for _ in 0..3 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(slot, Some(successor));
        steps.push((kinds(&survey), named));
    }
    assert_eq!(
        steps,
        [
            (vec![("record", successor)], Some(silent)),
            (vec![("attach", successor)], Some(silent)),
            (vec![("designate", successor)], Some(successor)),
        ]
    );
    for at in 0..20 {
        let (survey, named, _) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!((kinds(&survey), named), (vec![], Some(successor)));
    }
    let volume = cell.volume(1);
    assert!(volume.enrolled(silent).is_some(), "the rule ends no attach");
}

#[test]
fn a_zone_with_no_other_host_reads_standby_silent_and_keeps_its_standby_named() {
    let mut cell = designated(2);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for at in 0..40 {
        let (survey, named, slot) = tick(&mut cell);
        let expected = match at < 10 {
            true => PROTECTED,
            false => (ShardState::StandbySilent, Some(Blocker::StandbySilent)),
        };
        assert_eq!(state_of(survey.plan(), 1), expected, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(silent), Some(silent))
        );
    }
}

#[test]
fn a_standby_whose_entry_is_absent_for_less_than_the_bound_keeps_its_slot() {
    let mut cell = designated(6);
    let standby = cell.shard(1).standby.unwrap();
    for _ in 0..3 {
        tick(&mut cell);
    }
    cell.fixture.stopped.insert((standby.get(), 1));
    for at in 0..9 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(standby), Some(standby))
        );
    }
    cell.fixture.stopped.clear();
    for at in 0..20 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(standby), Some(standby))
        );
    }
}

#[test]
fn an_owner_lost_inside_the_bound_or_behind_it_moves_no_slot_and_the_takeover_completes() {
    for ticks in [5, 15] {
        let mut cell = designated(6);
        let record = cell.shard(1);
        let standby = record.standby.unwrap();
        for _ in 0..5 {
            tick(&mut cell);
        }
        cell.lose(record.owner.get());
        cell.fixture.stopped.insert((standby.get(), 1));
        for at in 0..ticks {
            let (survey, named, slot) = tick(&mut cell);
            assert_eq!(state_of(survey.plan(), 1), PROTECTED, "{ticks}: tick {at}");
            assert_eq!(
                (kinds(&survey), named, slot),
                (vec![], Some(standby), Some(standby))
            );
        }
        assert_eq!(take_over(&cell, 1), standby);
        cell.run_until(20, Cell::designated);
        let taken = cell.shard(1);
        assert_eq!(taken.owner, standby);
        assert!(taken.standby.is_some_and(|next| next != record.owner));
    }
}

#[test]
fn a_deposed_owner_s_host_named_behind_a_takeover_is_succeeded_behind_the_bound() {
    let mut cell = designated(6);
    let deposed = cell.shard(1).owner;
    cell.fixture.stopped.insert((deposed.get(), 1));
    for _ in 0..6 {
        tick(&mut cell);
    }
    let owner = take_over(&cell, 1);
    let (reserved, _, _) = tick(&mut cell);
    let (designated, named, _) = tick(&mut cell);
    assert_eq!(kinds(&reserved), [("reserve", deposed)]);
    assert_eq!(
        (kinds(&designated), named),
        (vec![("designate", deposed)], Some(deposed))
    );
    for at in 0..10 {
        let (survey, named, slot) = tick(&mut cell);
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert_eq!(
            (kinds(&survey), named, slot),
            (vec![], Some(deposed), Some(deposed))
        );
    }
    let (survey, named, _) = tick(&mut cell);
    let [("reserve", successor)] = kinds(&survey)[..] else {
        panic!("{:?}", survey.plan().steps)
    };
    assert!(successor != deposed && successor != owner);
    assert_eq!(named, Some(deposed));
    let mut names = Vec::new();
    for _ in 0..3 {
        names.push(tick(&mut cell).1);
    }
    assert_eq!(names, [Some(deposed), Some(deposed), Some(successor)]);
    let (survey, ..) = tick(&mut cell);
    assert_eq!(state_of(survey.plan(), 1), PROTECTED);
}

#[test]
fn a_takeover_by_the_silent_standby_behind_the_moved_entry_commits_and_the_new_tenure_gets_a_standby()
 {
    use crate::failover::records::ShardRecord;
    use crate::failover::retire::Target;
    use crate::storage::store::Key;
    let mut cell = designated(6);
    let silent = cell.shard(1).standby.unwrap();
    cell.fixture.stopped.insert((silent.get(), 1));
    for _ in 0..10 {
        tick(&mut cell);
    }
    let (_, named, slot) = tick(&mut cell);
    let successor = slot.unwrap();
    assert!(successor != silent && named == Some(silent));
    let mut client = super::actuate::owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let target = Target::of(read.value());
    client.take_over(&read, target, silent).unwrap();
    let taken = cell.shard(1);
    assert_eq!((taken.owner, taken.standby), (silent, None));
    let moved = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
    assert_eq!(
        moved.map(|slot| (slot.host, slot.target)),
        Some((successor, target))
    );
    cell.run_until(20, Cell::designated);
    let next = cell.shard(1);
    assert_eq!(next.owner, silent);
    assert!(next.standby.is_some_and(|standby| standby != silent));
}
