//! Cases of LISTED-STANDBY: a named, enrolled standby whose instance the active volume's listing omits.

use crate::failover::records::{Host, ShardRecord};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{EnrollPhase, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, owner, plant_volume, shard};
use super::directory::instance;
use super::observe::{S, ZONE};
use super::world::AttachFault;

fn protected(hosts: u64) -> (Cell, Host) {
    let mut cell = Cell::new(hosts, 1);
    cell.fixture.waiting = true;
    cell.run_until(60, Cell::designated);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    let standby = cell.shard(1).standby.unwrap();
    (cell, standby)
}

fn unlist(cell: &mut Cell, standby: Host) {
    let before = (cell.shard(1), cell.volume(1));
    let listed = instance(standby.get());
    cell.fixture.world.detach(before.0.active, listed);
    assert!(cell.listed(1).iter().all(|id| id != listed.as_str()));
    assert_eq!((cell.shard(1), cell.volume(1)), before);
    assert!(before.1.enrolled(standby).is_some());
}

fn row(survey: &Survey) -> (ShardState, Option<u64>) {
    let row = survey.status().shards[0];
    assert_eq!(row.exposure_us.is_none(), survey.plan().shards[0].protected);
    (row.state, row.exposure_us)
}

fn requesting(standby: Host) -> ShardState {
    ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Recorded,
        host: standby,
    }
}

fn attach_of(cell: &Cell, standby: Host) -> Step {
    Step::Attach {
        shard: shard(1),
        host: standby,
        target: Target::of(&cell.shard(1)),
    }
}

fn verdicts(outcomes: &[Outcome]) -> Vec<Verdict> {
    outcomes.iter().map(|outcome| outcome.verdict).collect()
}

#[test]
fn a_named_standby_the_listing_omits_reads_unprotected_and_takes_its_attach_request_again() {
    for hosts in [3, 6] {
        let (mut cell, standby) = protected(hosts);
        unlist(&mut cell, standby);
        let calls = cell.attach_calls().len();
        let (survey, outcomes) = cell.tick();
        assert_eq!(row(&survey), (requesting(standby), Some(0)), "{hosts}");
        assert_eq!(survey.status().shards[0].blocker, None, "{hosts}");
        assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
        assert_eq!(survey.plan().inflight, 0);
        assert_eq!(verdicts(&outcomes), [Verdict::Advance]);
        let sent = (cell.shard(1).active, instance(standby.get()));
        assert_eq!(cell.attach_calls()[calls..], [sent]);
        let (survey, outcomes) = cell.tick();
        assert_eq!(row(&survey), (ShardState::Protected, None), "{hosts}");
        assert!(survey.plan().steps.is_empty() && outcomes.is_empty());
        assert_eq!(cell.attach_calls().len(), calls + 1);
        assert_eq!(cell.shard(1).standby, Some(standby));
        cell.clean();
    }
}

#[test]
fn a_refused_request_keeps_the_shard_unprotected_with_its_clock_running_while_its_owner_is_lost() {
    for hosts in [3, 6] {
        let (mut cell, standby) = protected(hosts);
        let refusals = [AttachFault::Refuse; 64];
        cell.fixture.world.faults.attach.extend(refusals);
        unlist(&mut cell, standby);
        let calls = cell.attach_calls().len();
        for tick in 0..8 {
            let (survey, _) = cell.tick();
            let state = (requesting(standby), Some(tick * 10 * S));
            assert_eq!(row(&survey), state, "{hosts} hosts, tick {tick}");
        }
        assert!(cell.attach_calls().len() > calls);
        let record = cell.shard(1);
        cell.lose(record.owner.get());
        let mut lost = false;
        for tick in 8..48 {
            let (survey, _) = cell.tick();
            let state = (requesting(standby), Some(tick * 10 * S));
            assert_eq!(row(&survey), state, "{hosts} hosts, tick {tick}");
            assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
            let view = survey.observation().zone.as_ref().unwrap();
            let owner = (view.hosts.iter()).find(|view| view.entry.host == record.owner);
            lost |= owner.unwrap().verdict == HostEvidence::Lost;
        }
        assert!(lost, "{hosts} hosts: a survey read the owner lost");
        assert_eq!(cell.shard(1), record);
        cell.fixture.world.faults.attach.clear();
        let landed = |cell: &Cell| cell.listed(1).len() == 2;
        let backoff = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
        cell.run_until(backoff + 2, landed);
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey), (ShardState::Protected, None), "{hosts}");
        cell.clean();
    }
}

#[test]
fn a_displaced_standby_the_listing_omits_takes_its_attach_request_from_the_provider_while_the_owner_is_lost()
 {
    let (mut cell, standby) = protected(6);
    let record = cell.shard(1);
    cell.lose(record.owner.get());
    let lost = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let owner = (view.hosts.iter()).find(|view| view.entry.host == record.owner);
        owner.unwrap().verdict == HostEvidence::Lost
    };
    let mut ticks = 0;
    while !lost(&cell.tick().0) {
        ticks += 1;
        assert!(ticks < 40, "the owner reads lost");
    }
    let entry_host = cell.move_slot(standby);
    assert!(entry_host != standby && entry_host != record.owner);
    unlist(&mut cell, standby);
    let sent = (record.active, instance(standby.get()));
    let requests = |cell: &Cell| {
        let calls = cell.attach_calls();
        calls.iter().filter(|call| **call == sent).count()
    };
    let before = requests(&cell);
    let (survey, outcomes) = cell.tick();
    assert!(lost(&survey));
    let slot = super::actuate::census_of(cell.store()).unwrap();
    assert_eq!(slot.slot(shard(1)).map(|slot| slot.host), Some(entry_host));
    assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
    assert_eq!(verdicts(&outcomes), [Verdict::Advance]);
    assert_eq!(requests(&cell), before + 1);
    assert_eq!(cell.shard(1), record);
    cell.clean();
}

#[test]
fn a_volume_listing_that_failed_leaves_the_named_standby_protected_and_sends_no_request() {
    let (mut cell, standby) = protected(6);
    unlist(&mut cell, standby);
    let calls = cell.attach_calls().len();
    cell.fixture.world.faults.volumes = true;
    let (survey, outcomes) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    assert!(survey.plan().steps.is_empty() && outcomes.is_empty());
    assert_eq!(cell.attach_calls().len(), calls);
    cell.fixture.world.faults.volumes = false;
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, requesting(standby));
    assert_eq!(cell.attach_calls().len(), calls + 1);
    cell.clean();
}

#[test]
fn the_request_goes_out_for_a_standby_whose_census_slot_stands_at_an_earlier_attempt() {
    let (mut cell, standby) = protected(6);
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    let slot = super::actuate::census_of(cell.store())
        .unwrap()
        .slot(shard(1));
    let stale = slot.unwrap().target;
    assert_ne!(stale, Target::of(&cell.shard(1)));
    unlist(&mut cell, standby);
    let calls = cell.attach_calls().len();
    let (survey, outcomes) = cell.tick();
    assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
    assert_eq!(verdicts(&outcomes), [Verdict::Advance]);
    assert_eq!(cell.attach_calls().len(), calls + 1);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    cell.clean();
}

#[test]
fn a_named_standby_s_unenrolled_entry_still_waits_for_its_census_slot() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.unenrolled = (1..=6).collect();
    let attaching = |step: &Step| matches!(step, Step::Attach { .. });
    let survey = cell.planned(attaching);
    let step = survey.plan().steps.iter().find(|step| attaching(step));
    let Some(Step::Attach { host, target, .. }) = step.copied() else {
        panic!("{step:?}");
    };
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.designate(&read, target, host).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let calls = cell.attach_calls().len();
    let mut moved = survey.clone();
    let bumped = Target::of(&cell.shard(1));
    moved.edit().plan.steps = vec![Step::Attach {
        shard: shard(1),
        host,
        target: bumped,
    }];
    let outcomes = cell.actuate(&moved);
    assert_eq!(verdicts(&outcomes), [Verdict::Wait(Reason::Moved)]);
    assert_eq!(cell.attach_calls().len(), calls);
}

#[test]
fn the_request_goes_out_for_a_named_standby_where_the_store_holds_no_census() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    let owner = cell.shard(1).owner;
    let standby = (1..=6).map(host).find(|at| *at != owner).unwrap();
    super::survey::designate_attached(&mut cell.fixture, 1, standby);
    plant_volume(&cell, 1, |held| {
        for entry in &mut held.events {
            entry.instance = Some(instance(entry.host.get()));
        }
    });
    for _ in 0..20 {
        cell.tick();
    }
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    assert!(super::actuate::census_of(cell.store()).is_none());
    unlist(&mut cell, standby);
    let calls = cell.attach_calls().len();
    let survey = cell.survey();
    assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
    cell.faults.borrow_mut().unread = Some(Key::Standbys(ZONE));
    let outcomes = cell.actuate(&survey);
    cell.faults.borrow_mut().unread = None;
    assert_eq!(
        verdicts(&outcomes),
        [Verdict::Wait(Reason::Store)],
        "a census read that failed shows no absent census"
    );
    assert_eq!(cell.attach_calls().len(), calls);
    cell.after_actuate();
    let (survey, outcomes) = cell.tick();
    assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
    assert_eq!(verdicts(&outcomes), [Verdict::Advance]);
    assert_eq!(cell.attach_calls().len(), calls + 1);
    assert!(super::actuate::census_of(cell.store()).is_none());
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    cell.clean();
}

#[test]
fn a_named_standby_s_enrolled_entry_that_binds_another_instance_alarms_and_takes_no_request() {
    let (mut cell, standby) = protected(6);
    let other = (1..=6).find(|n| host(*n) != standby && host(*n) != cell.shard(1).owner);
    plant_volume(&cell, 1, |held| {
        let seq = held.live(standby).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().instance = Some(instance(other.unwrap() + 20));
    });
    unlist(&mut cell, standby);
    let calls = cell.attach_calls().len();
    let (survey, outcomes) = cell.tick();
    assert_eq!(survey.plan().steps, [attach_of(&cell, standby)]);
    assert_eq!(verdicts(&outcomes), [Verdict::Alarm(Reason::Binding)]);
    assert_eq!(cell.attach_calls().len(), calls);
    assert!(cell.volume(1).enrolled(standby).is_some());
}

#[test]
fn a_named_standby_the_listing_omits_past_the_stuck_bound_yields_its_slot_beside_a_live_owner() {
    for gone in [false, true] {
        let (mut cell, standby) = protected(6);
        cell.fixture
            .world
            .faults
            .attach
            .extend([AttachFault::Refuse; 512]);
        unlist(&mut cell, standby);
        let record = cell.shard(1);
        if gone {
            cell.lose(record.owner.get());
        }
        let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
        let mut reserved = None;
        for tick in 0..bound + 12 {
            let (survey, _) = cell.tick();
            let steps = &survey.plan().steps;
            if tick <= bound || gone {
                assert_eq!(*steps, [attach_of(&cell, standby)], "{gone}: tick {tick}");
            } else if let [Step::Reserve { host, .. }] = steps[..] {
                reserved.get_or_insert((tick, host, survey.status().shards[0].state));
            }
        }
        assert_eq!(cell.shard(1).standby, Some(standby), "{gone}");
        let Some((at, host, state)) = reserved else {
            assert!(gone, "a reservation behind the stuck bound");
            continue;
        };
        assert_eq!(at, bound + 1);
        assert!(host != standby && host != record.owner, "{host:?}");
        let (need, phase) = (Need::Standby, EnrollPhase::Unreserved);
        assert_eq!(state, ShardState::Enrolling { need, phase, host });
    }
}

/// LISTED-STANDBY in a zone of three hosts whose third host is lost: the listing omits the named standby and the
/// provider refuses each attach request up to the tick behind the stuck bound. No other host can take the
/// reservation, so the standby keeps its `Attach` step behind the bound and the row shows the reservation's
/// blocker. The provider then admits,
/// and the shard reads protected under the same standby within one further bound, the longest backoff of a
/// refused request. A plan that left the row idle behind the bound would send the recovered provider no request.
#[test]
fn a_standby_past_the_stuck_bound_keeps_its_attach_request_where_no_other_host_can_be_reserved() {
    let (mut cell, standby) = protected(3);
    let owner = cell.shard(1).owner;
    let third = (1..=3)
        .map(host)
        .find(|&other| other != owner && other != standby);
    cell.lose(third.unwrap().get());
    cell.fixture
        .world
        .faults
        .attach
        .extend([AttachFault::Refuse; 512]);
    unlist(&mut cell, standby);
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut blockers = Vec::new();
    for tick in 0..bound + 3 {
        let (survey, _) = cell.tick();
        let steps = &survey.plan().steps;
        assert_eq!(*steps, [attach_of(&cell, standby)], "tick {tick}");
        assert_eq!(row(&survey).0, requesting(standby), "tick {tick}");
        blockers.push(survey.plan().shards[0].blocker);
    }
    assert_eq!(blockers[bound], None, "inside the bound");
    assert!(blockers[bound + 2].is_some(), "{:?}", &blockers[bound..]);
    cell.fixture.world.faults.attach.clear();
    let listed = instance(standby.get());
    let relisted = |cell: &Cell| cell.listed(1).iter().any(|id| id == listed.as_str());
    cell.run_until(bound + 2, relisted);
    assert!(relisted(&cell), "the recovered provider takes the request");
    cell.tick();
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (ShardState::Protected, None));
    assert_eq!(cell.shard(1).standby, Some(standby));
}

/// LISTED-STANDBY: every zone listing omits the named standby's instance while the `Attach` step's own read of the
/// volume shows it attached. Each such read starts the slot's clock anew, so behind the stuck bound the standby
/// keeps its step and no other host is reserved. A clock that counted the zone listing's absence alone would
/// fail the standby at the bound and reserve another of the six hosts.
#[test]
fn a_standby_the_zone_listing_omits_keeps_its_slot_while_its_attach_step_reads_it_attached() {
    let (mut cell, standby) = protected(6);
    let active = cell.shard(1).active;
    let listed = instance(standby.get());
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let calls = cell.attach_calls().len();
    for tick in 0..bound + 12 {
        let mut rows = cell.fixture.world.volumes.clone();
        for row in rows.iter_mut().filter(|row| row.volume == active) {
            row.attachments.retain(|id| id != listed.as_str());
        }
        cell.fixture.world.faults.surveys.push_back(rows);
        let (survey, outcomes) = cell.tick();
        let steps = &survey.plan().steps;
        assert_eq!(*steps, [attach_of(&cell, standby)], "tick {tick}");
        assert_eq!(verdicts(&outcomes), [Verdict::Advance], "tick {tick}");
    }
    assert_eq!(cell.shard(1).standby, Some(standby));
    assert_eq!(
        cell.attach_calls().len(),
        calls,
        "the read shows the attach"
    );
}
