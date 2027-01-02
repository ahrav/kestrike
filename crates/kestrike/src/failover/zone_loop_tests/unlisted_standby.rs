//! Cases of LISTED-STANDBY: a named, enrolled standby whose instance the active volume's listing omits.

use crate::failover::records::{Host, ShardRecord};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{EnrollPhase, Limit, ShardState};
use crate::storage::store::Key;

use super::actuate::{Cell, owner, plant_volume, shard};
use super::directory::instance;
use super::observe::{S, ZONE};
use super::world::AttachFault;

fn protected(hosts: u64) -> (Cell, Host) {
    protected_under(hosts, super::config::bounds())
}

fn protected_under(hosts: u64, bounds: ZoneBounds) -> (Cell, Host) {
    let mut cell = Cell::with(hosts, 1, true, bounds);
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

/// LISTED-STANDBY on a volume at `MAX_ATTACHED` live attaches: the owner's, the named standby's and that of an
/// earlier standby whose process is stopped. The provider lands no attach of the named standby, so behind the
/// stuck bound the standby keeps its `Attach` step and every other host reads the volume closed. The capacity
/// end ends the earlier standby's attach, and a host with a waiting process takes the role. A plan that judges
/// the capacity end by the row of the kept `Attach` step ends no attach and names no other host.
#[test]
fn a_standby_past_the_stuck_bound_on_a_full_volume_frees_a_place_for_a_host_that_waits() {
    let mut cell = Cell::new(9, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let record = cell.shard(1);
    let first = record.standby.unwrap();
    cell.fixture.stopped.insert((first.get(), 1));
    let replaced = |cell: &Cell| cell.shard(1).standby.is_some_and(|named| named != first);
    cell.run_until(40, replaced);
    let second = cell.shard(1).standby.unwrap();
    let live = |cell: &Cell| cell.volume(1).live_hosts().collect::<Vec<_>>();
    assert_eq!(live(&cell), [record.owner, first, second]);
    assert_eq!(live(&cell).len(), crate::failover::records::MAX_ATTACHED);
    let listed = instance(second.get());
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut ended = None;
    for tick in 0..bound + 20 {
        cell.fixture.world.detach(record.active, listed);
        let (survey, _) = cell.tick();
        let ends = |step: &Step| matches!(*step, Step::End { host, .. } if host == first);
        if survey.plan().steps.iter().any(ends) {
            ended.get_or_insert(tick);
        }
    }
    assert!(
        ended.is_some_and(|at| (bound..=bound + 1).contains(&at)),
        "{ended:?}: the capacity end behind the bound"
    );
    let named = cell.shard(1).standby.unwrap();
    assert!(named != first && named != second, "{named:?}");
    assert_eq!(live(&cell), [record.owner, second, named]);
}

pub(super) fn omit_from_zone_listing(cell: &mut Cell, of: Host) {
    let (active, listed) = (cell.shard(1).active, instance(of.get()));
    let mut rows = cell.fixture.world.volumes.clone();
    for row in rows.iter_mut().filter(|row| row.volume == active) {
        row.attachments.retain(|id| id != listed.as_str());
    }
    cell.fixture.world.faults.surveys.push_back(rows);
}

/// A reserved host holds a live attach that never enrolls. A new loop holds no request time for the entry, every
/// zone listing omits the host's instance and every read of the volume by the `Attach` step shows it. The slot
/// fails at the stuck bound behind the first such read and another host is reserved. A clock that every such
/// read starts anew keeps the slot on that host for as long as the zone listing omits it.
#[test]
fn a_reserved_host_that_never_enrolls_yields_its_slot_though_each_read_of_the_volume_shows_it() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.unenrolled = (1..=6).collect();
    let owner = cell.shard(1).owner;
    let attached = |cell: &Cell| cell.listed(1).len() == 2;
    cell.run_until(20, attached);
    let first = cell.volume(1).live_hosts().find(|&live| live != owner);
    let first = first.unwrap();
    assert!(cell.volume(1).enrolled(first).is_none());
    cell.restart();
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut reserved = None;
    for tick in 0..3 * bound {
        omit_from_zone_listing(&mut cell, first);
        let (survey, _) = cell.tick();
        if let Some(&Step::Reserve { host, .. }) = survey.plan().steps.first() {
            reserved.get_or_insert((tick, host));
        }
    }
    let (at, host) = reserved.expect("the slot fails behind one bound of reads");
    assert!(host != first && host != owner, "{host:?}");
    assert!((bound..2 * bound).contains(&at), "tick {at}");
}

/// LISTED-STANDBY in a zone of three hosts whose third host sends no report: the named standby fails by its
/// slot's clock and keeps its `Attach` step. The provider then lands the attach, and the step's read of the
/// volume shows the standby while the zone listing still omits it. That read ends the failure, so the third
/// host, once it reports, is reserved for nothing. A failure that stands until it expires reserves the third
/// host against a standby that the volume shows attached.
#[test]
fn a_read_that_shows_a_timed_out_standby_attached_ends_its_failure() {
    let (mut cell, standby) = protected(3);
    let owner = cell.shard(1).owner;
    let third = (1..=3)
        .map(host)
        .find(|&other| other != owner && other != standby);
    cell.silent.push(third.unwrap().get());
    cell.fixture
        .world
        .faults
        .attach
        .extend([AttachFault::Refuse; 512]);
    unlist(&mut cell, standby);
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut blocked = None;
    for _ in 0..bound + 3 {
        let (survey, _) = cell.tick();
        blocked = survey.plan().shards[0].blocker;
    }
    assert!(blocked.is_some(), "the slot's clock has failed the standby");
    cell.fixture.world.faults.attach.clear();
    let mut shown = false;
    for _ in 0..bound + 2 {
        omit_from_zone_listing(&mut cell, standby);
        let (_, outcomes) = cell.tick();
        shown = verdicts(&outcomes) == [Verdict::Advance] && outcomes[0].reply.is_none();
        if shown {
            break;
        }
    }
    assert!(shown, "the step's read of the volume shows the standby");
    cell.silent.clear();
    for tick in 0..8 {
        omit_from_zone_listing(&mut cell, standby);
        let (survey, _) = cell.tick();
        let steps = &survey.plan().steps;
        assert_eq!(*steps, [attach_of(&cell, standby)], "tick {tick}");
    }
    assert_eq!(cell.shard(1).standby, Some(standby));
}

fn attach_requests(survey: &Survey, number: u32) -> Vec<Step> {
    let of = |step: &&Step| matches!(step, Step::Attach { .. }) && step.shard() == shard(number);
    survey.plan().steps.iter().filter(of).copied().collect()
}

fn reserves(survey: &Survey, number: u32) -> bool {
    let of = |step: &Step| matches!(step, Step::Reserve { .. }) && step.shard() == shard(number);
    survey.plan().steps.iter().any(of)
}

fn stopped_start(config: crate::failover::zone_loop::config::ZoneConfig, limit: Limit) {
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    match limit {
        Limit::AttachStartsPerWindow => drop(cell.run_until(200, Cell::designated)),
        Limit::EnrollInflightMax => {
            cell.run_until(200, |cell| cell.shard(1).standby.is_some());
            assert_eq!(cell.shard(2).standby, None, "the one unit enrolls shard 1");
        }
    }
    let standby = cell.shard(1).standby.unwrap();
    let refusals = [AttachFault::Refuse; 2048];
    cell.fixture.world.faults.attach.extend(refusals);
    unlist(&mut cell, standby);
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut stopped = 0;
    for tick in 0..bound + 30 {
        let (survey, _) = cell.tick();
        if reserves(&survey, 1) {
            break;
        }
        let asked = attach_requests(&survey, 1);
        assert_eq!(asked, [attach_of(&cell, standby)], "tick {tick}");
        let row = survey.plan().shards[0];
        let unreserved = matches!(
            row.state,
            ShardState::Enrolling {
                phase: EnrollPhase::Unreserved,
                ..
            }
        );
        stopped += usize::from(unreserved && row.limit == Some(limit));
        assert_eq!(cell.shard(1).standby, Some(standby), "tick {tick}");
    }
    assert!(stopped > 0, "no survey chose another host under {limit:?}");
}

#[test]
fn a_standby_past_the_stuck_bound_keeps_its_attach_request_where_the_in_flight_limit_stops_the_start()
 {
    let mut config = super::config::config_of(2);
    config.enroll_inflight_max = 1;
    stopped_start(config, Limit::EnrollInflightMax);
}

#[test]
fn a_standby_past_the_stuck_bound_keeps_its_attach_request_where_the_start_window_stops_the_start()
{
    let mut config = super::config::config_of(2);
    config.attach_starts_per_window = 2;
    config.attach_window_us = 3_600 * S;
    stopped_start(config, Limit::AttachStartsPerWindow);
}

#[test]
fn a_standby_that_enrolls_on_its_own_slot_under_an_unread_listing_counts_from_the_first_omission() {
    let (mut cell, standby) = protected(6);
    super::reclaim::release_named(&mut cell, 1, standby);
    cell.run_until(40, |cell| cell.volume(1).enrolled(standby).is_some());
    cell.fixture.world.faults.volumes = true;
    cell.tick();
    cell.fixture.world.faults.volumes = false;
    let refusals = [AttachFault::Refuse; 512];
    cell.fixture.world.faults.attach.extend(refusals);
    unlist(&mut cell, standby);
    let record = cell.shard(1);
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut reserved = None;
    for tick in 0..bound + 12 {
        let (survey, _) = cell.tick();
        if let [Step::Reserve { host, .. }] = survey.plan().steps[..] {
            reserved.get_or_insert((tick, host));
        }
    }
    let (at, host) = reserved.expect("a reservation behind the stuck bound");
    assert_eq!(
        at,
        bound + 1,
        "the ninety-first survey that reads the listing's omission"
    );
    assert!(host != standby && host != record.owner, "{host:?}");
    assert_eq!(cell.shard(1).standby, Some(standby));
}

/// The fence of a fresh nomination ends the owner's attach. The provider then drops the named standby's attachment
/// and refuses each request, and the standby restates its refusal with no age on each report. Behind the stuck
/// bound the start reserves another host in the standby's stead. The loop restarts once behind that reservation,
/// and one tick holds the successor's attach step back. The successor's attach is recorded, requested and
/// enrolled, and the successor is designated, with no end of its attach on any tick. A fence that reads the
/// refusal's shape alone ends the successor's attach on the tick behind its record.
/// Each case specifies the owner's host evidence and the active volume's listing after the successor enrolls.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Behind {
    Live,
    Unknown,
    Shown,
}

/// The premise of the cases on a host reserved in a named standby's stead: the cell behind its restart, the named
/// standby and the host the census reserves in its stead. The owner's own attach is ended and the provider's
/// attach refusals are cleared.
fn stead() -> (Cell, Host, Host) {
    use super::takeover_fence::{FRESH_US, nominated_tick};
    let (mut cell, standby) = protected(6);
    let record = cell.shard(1);
    let owner = record.owner;
    for _ in 0..40 {
        if cell.volume(1).ended(owner) {
            break;
        }
        nominated_tick(&mut cell, standby, FRESH_US);
    }
    assert!(cell.volume(1).ended(owner), "premise: the fence ended");
    let refusals = [AttachFault::Refuse; 512];
    cell.fixture.world.faults.attach.extend(refusals);
    unlist(&mut cell, standby);
    let slot_host = |cell: &Cell| {
        let census = super::actuate::census_of(cell.store()).unwrap();
        census.slot(shard(1)).map(|slot| slot.host)
    };
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut ticks = 0;
    while slot_host(&cell) == Some(standby) {
        nominated_tick(&mut cell, standby, None);
        ticks += 1;
        assert!(ticks < bound + 20, "premise: another host is reserved");
    }
    let successor = slot_host(&cell).expect("the census keeps the shard's slot");
    assert!(successor != standby && successor != owner, "{successor:?}");
    cell.fixture.world.faults.attach.clear();
    cell.restart();
    (cell, standby, successor)
}

fn reserved_in_stead(restated: Option<u64>, behind: Behind) {
    use super::takeover_fence::{nomination, verdict_of};
    let (mut cell, standby, successor) = stead();
    let record = cell.shard(1);
    let owner = record.owner;
    let attaches = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == successor);
    let ends =
        |outcome: &Outcome| matches!(outcome.step, Step::End { host, .. } if host == successor);
    let designates = |step: &Step| matches!(step, Step::Designate { .. });
    let own = instance(successor.get());
    let (mut withheld, mut intervals, mut unknown) = (false, 0, 0);
    let (mut attach, mut ended, mut returned) = (None, None, true);
    for _ in 0..240 {
        if cell.shard(1).standby == Some(successor) || ended.is_some() {
            break;
        }
        let enrolled = cell.volume(1).enrolled(successor).is_some();
        if enrolled && attach.is_none() {
            attach = cell.volume(1).live(successor);
        }
        let lagging = behind == Behind::Unknown && enrolled && intervals < 2;
        let lost = behind == Behind::Shown && enrolled;
        if (lagging && returned || lost) && !cell.silent.contains(&owner.get()) {
            cell.silent.push(owner.get());
            returned = false;
        }
        let quiet = cell.silent.contains(&owner.get());
        if lagging && quiet {
            cell.fixture.world.detach(record.active, own);
        }
        let named = instance(standby.get());
        if lost && !cell.listed(1).iter().any(|id| id == named.as_str()) {
            cell.fixture.world.attach(record.active, named);
        }
        let entry = nomination(&cell, restated);
        let mut survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        let verdict = verdict_of(&survey, owner);
        if !withheld && survey.plan().steps.iter().any(attaches) {
            survey.edit().plan.steps.retain(|step| !attaches(step));
            withheld = true;
        }
        if lost || behind == Behind::Unknown && intervals < 2 {
            survey.edit().plan.steps.retain(|step| !designates(step));
        }
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        if lost {
            let advanced = |outcome: &Outcome| ends(outcome) && outcome.verdict == Verdict::Advance;
            ended = outcomes.iter().any(advanced).then_some(verdict);
            continue;
        }
        assert!(
            !outcomes.iter().any(ends),
            "{behind:?}, the owner's host {verdict:?}: {outcomes:?}"
        );
        cell.fixture
            .world
            .detach(record.active, instance(standby.get()));
        returned |= !quiet && verdict == HostEvidence::Live;
        unknown += usize::from(lagging && quiet && verdict == HostEvidence::Unknown);
        if unknown == 2 {
            (unknown, intervals) = (0, intervals + 1);
            cell.silent.retain(|silent| *silent != owner.get());
            if !cell.listed(1).iter().any(|id| id == own.as_str()) {
                cell.fixture.world.attach(record.active, own);
            }
        } else if lagging && quiet {
            cell.fixture.world.detach(record.active, own);
        }
    }
    assert!(withheld, "premise: one tick held the attach step back");
    if behind == Behind::Shown {
        assert_eq!(
            ended,
            Some(HostEvidence::Unknown),
            "behind an owner whose host reads unknown, the fence ends the successor's attach once the listing \
             shows the standby"
        );
        return;
    }
    assert_eq!(
        intervals,
        if behind == Behind::Unknown { 2 } else { 0 },
        "twice, two surveys read the owner's host unknown under a listing that omits the standby and the \
         successor, with the successor's designation held back"
    );
    assert_eq!(cell.shard(1).standby, Some(successor));
    assert!(cell.volume(1).enrolled(successor).is_some());
    assert_eq!(
        cell.volume(1).live(successor),
        attach,
        "the designation commits on the attach the successor enrolled on"
    );
}

#[test]
fn a_nomination_that_lost_its_standby_the_slot_ends_no_attach_of_the_host_reserved_in_its_stead() {
    use super::takeover_fence::FRESH_US;
    reserved_in_stead(None, Behind::Live);
    reserved_in_stead(FRESH_US, Behind::Live);
    reserved_in_stead(None, Behind::Unknown);
    reserved_in_stead(FRESH_US, Behind::Unknown);
    reserved_in_stead(None, Behind::Shown);
}

/// LISTED-STANDBY under a nomination the standby restates fresh in each report beside a live owner, at the default
/// settle time and at a `detach_settle_us` of 600 s. The listing omits the named standby and the provider refuses
/// each attach request. The slot's clock fails the standby on the first survey more than `attach_stuck_us` behind
/// the first omission, and the nomination keeps the standby's place through each survey at most the takeover's
/// bound, `fence_us + silent_us`, behind that failure: 960 s at the default and 1,860 s at 600 s, where twice
/// `attach_stuck_us` is 1,800 s. The first survey past the bound reserves another host. A failure that ends at
/// twice `attach_stuck_us` ends first at 600 s, the slot's clock starts again, and no survey reserves. One survey that
/// holds no listing, behind the failure, moves no bound: it shows the standby neither attached nor omitted. A rule that
/// reads it as the standby shown starts the slot's clock again.
#[test]
fn a_renewed_nomination_keeps_an_omitted_standby_s_slot_no_longer_than_the_takeover_s_bound() {
    use super::takeover_fence::{FRESH_US, nominated_tick};
    let rows = [
        (300, 960, 0, None),
        (300, 960, 0, Some(5)),
        (600, 1_860, 0, None),
        (600, 1_860, 2, None),
    ];
    for (settle_s, takeover_s, late_ticks, unread) in rows {
        let mut config = super::config::config_of(8);
        config.detach_settle_us = settle_s * S;
        config.standby_target_us = 601 * S;
        let (mut cell, standby) = protected_under(6, config.validate().unwrap());
        let refusals = [AttachFault::Refuse; 2048];
        cell.fixture.world.faults.attach.extend(refusals);
        unlist(&mut cell, standby);
        let owner = cell.shard(1).owner;
        let failed = cell.bounds.config().attach_stuck_us / (10 * S) + 1;
        let past = failed + takeover_s / 10 + 1;
        let mut reserved = None;
        for tick in 0..=past + 12 {
            if tick == past {
                cell.now_us += late_ticks * 10 * S;
            }
            let behind = tick.checked_sub(failed);
            cell.fixture.world.faults.volumes = unread.is_some() && behind == unread;
            let (survey, _) = nominated_tick(&mut cell, standby, FRESH_US);
            let verdict = super::takeover_fence::verdict_of(&survey, owner);
            assert_eq!(verdict, HostEvidence::Live, "{settle_s} s: tick {tick}");
            if let Some(Step::Reserve { host, .. }) =
                (survey.plan().steps.iter()).find(|step| matches!(step, Step::Reserve { .. }))
            {
                reserved.get_or_insert((tick, *host));
            }
        }
        let (at, host) = reserved.unwrap_or_else(|| {
            panic!("{settle_s} s: no survey reserved another host behind the takeover's bound")
        });
        assert_eq!(at, past, "{settle_s} s");
        assert!(host != standby && host != owner, "{settle_s} s: {host:?}");
        assert_eq!(cell.shard(1).standby, Some(standby), "{settle_s} s");
    }
}

fn end_planned(cell: &mut Cell, standby: Host, successor: Host) -> Survey {
    use super::takeover_fence::nomination;
    let record = cell.shard(1);
    let (owner, active) = (record.owner, record.active);
    let attaches = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == successor);
    let ends =
        |step: &Step| matches!(step, Step::End { host, fenced: true, .. } if *host == successor);
    let designates =
        |step: &Step| matches!(step, Step::Designate { host, .. } if *host == successor);
    let named = instance(standby.get());
    let mut withheld = false;
    for _ in 0..240 {
        let enrolled = cell.volume(1).enrolled(successor).is_some();
        if enrolled && !cell.silent.contains(&owner.get()) {
            cell.silent.push(owner.get());
        }
        if enrolled && !cell.listed(1).iter().any(|id| id == named.as_str()) {
            cell.fixture.world.attach(active, named);
        }
        let entry = nomination(cell, None);
        let mut mine = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        if mine.plan().steps.iter().any(ends) {
            return mine;
        }
        if !withheld && mine.plan().steps.iter().any(attaches) {
            mine.edit().plan.steps.retain(|step| !attaches(step));
            withheld = true;
        }
        if enrolled {
            mine.edit().plan.steps.retain(|step| !designates(step));
        }
        cell.actuate(&mine);
        cell.after_actuate();
        if !enrolled {
            cell.fixture.world.detach(active, named);
        }
    }
    panic!("premise: a survey plans the fenced end of the reserved host's attach");
}

fn designation_behind_doubted_end(settles: bool) {
    use super::takeover_fence::{nomination, verdict_of};
    use crate::storage::store::sim::Arm;
    let (mut cell, standby, successor) = stead();
    let record = cell.shard(1);
    let (owner, active) = (record.owner, record.active);
    let ends =
        |step: &Step| matches!(step, Step::End { host, fenced: true, .. } if *host == successor);
    let designates =
        |step: &Step| matches!(step, Step::Designate { host, .. } if *host == successor);
    let mut ending = end_planned(&mut cell, standby, successor);
    assert_eq!(verdict_of(&ending, owner), HostEvidence::Unknown);
    ending.edit().plan.steps.retain(ends);
    let attach = cell.volume(1).live(successor);
    assert!(attach.is_some(), "premise: the attach is live");
    let before_volume_write = |cell: &Cell, arm: Arm| {
        let store = cell.store().clone();
        *cell.hook.borrow_mut() =
            Some((Key::Volume(active), Box::new(move || store.schedule(arm))));
    };
    before_volume_write(&cell, Arm::Hold);
    let ended = cell.actuate(&ending);
    assert!(cell.hook.borrow().is_none(), "the end's volume write ran");
    assert_eq!(verdicts(&ended), [Verdict::Wait(Reason::Unknown)]);
    cell.silent.retain(|&number| number != owner.get());
    let naming = |cell: &mut Cell| {
        cell.now_us += 10 * S;
        let entry = nomination(cell, None);
        let mut naming = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        assert_eq!(verdict_of(&naming, owner), HostEvidence::Live);
        let planned = naming.plan().steps.clone();
        assert!(
            planned.iter().any(designates) && !planned.iter().any(ends),
            "premise: the survey designates the reserved host and plans no end: {planned:?}"
        );
        naming.edit().plan.steps.retain(designates);
        naming
    };
    let waiting = naming(&mut cell);
    before_volume_write(&cell, Arm::Unavailable);
    let mut designated = cell.actuate(&waiting);
    assert!(cell.hook.borrow().is_none(), "the write-back ran");
    if settles {
        assert_eq!(verdicts(&designated), [Verdict::Wait(Reason::Unknown)]);
        let settled = naming(&mut cell);
        designated = cell.actuate(&settled);
    }
    let landed = cell.store().release();
    assert_eq!(
        landed.len(),
        1,
        "the store held the end's write: {landed:?}"
    );
    let (live, names) = (cell.volume(1).live(successor), cell.shard(1).standby);
    assert!(
        live == attach || names != Some(successor),
        "the end of the designated host's attach committed: {designated:?}"
    );
    let (verdict, kept) = match settles {
        true => (Verdict::Advance, (attach, Some(successor))),
        false => (Verdict::Wait(Reason::Unknown), (None, Some(standby))),
    };
    assert_eq!(verdicts(&designated), [verdict], "{settles}");
    assert_eq!((live, names), kept, "{settles}");
}

#[test]
fn a_designation_waits_while_the_fenced_end_of_its_volume_stands_in_doubt() {
    designation_behind_doubted_end(false);
}

#[test]
fn a_designation_that_waited_on_a_doubt_commits_on_the_tick_whose_write_back_commits() {
    designation_behind_doubted_end(true);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Lands {
    AtTheNextShardWrite,
    BehindTheNextActuation,
    BehindAFailedWriteBack,
}

#[test]
fn an_end_leaves_no_ended_attach_to_a_designation_whose_reply_never_came() {
    use super::takeover_fence::{nomination, verdict_of};
    use crate::storage::store::sim::Arm;
    for lands in [
        Lands::AtTheNextShardWrite,
        Lands::BehindTheNextActuation,
        Lands::BehindAFailedWriteBack,
    ] {
        let (mut cell, standby, successor) = stead();
        let owner = cell.shard(1).owner;
        let designates =
            |step: &Step| matches!(step, Step::Designate { host, .. } if *host == successor);
        let ends = |step: &Step| matches!(step, Step::End { host, fenced: true, .. } if *host == successor);
        end_planned(&mut cell, standby, successor);
        let attach = cell.volume(1).live(successor);
        assert!(attach.is_some(), "premise: the attach is live");
        let surveyed = |cell: &mut Cell, wanted: &dyn Fn(&Step) -> bool| {
            cell.now_us += 10 * S;
            let entry = nomination(cell, None);
            let mut survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            survey.edit().plan.steps.retain(wanted);
            survey
        };
        cell.silent.retain(|&number| number != owner.get());
        let naming = surveyed(&mut cell, &designates);
        assert_eq!(verdict_of(&naming, owner), HostEvidence::Live);
        assert_eq!(naming.plan().steps.len(), 1, "premise: a designation");
        let key = Key::Shard(shard(1));
        let at_the_write = |cell: &Cell, act: Box<dyn FnOnce()>| {
            *cell.hook.borrow_mut() = Some((key, act));
        };
        let store = cell.store().clone();
        at_the_write(&cell, Box::new(move || store.schedule(Arm::Hold)));
        let named = cell.actuate(&naming);
        assert_eq!(verdicts(&named), [Verdict::Wait(Reason::Unknown)]);
        cell.silent.push(owner.get());
        let ending = (0..240)
            .map(|_| surveyed(&mut cell, &ends))
            .find(|survey| !survey.plan().steps.is_empty())
            .expect("premise: a survey plans the end");
        let store = cell.store().clone();
        let act: Option<Box<dyn FnOnce()>> = match lands {
            Lands::AtTheNextShardWrite => Some(Box::new(move || drop(store.release()))),
            Lands::BehindAFailedWriteBack => {
                Some(Box::new(move || store.schedule(Arm::Unavailable)))
            }
            Lands::BehindTheNextActuation => None,
        };
        act.into_iter().for_each(|act| at_the_write(&cell, act));
        let ended = cell.actuate(&ending);
        assert!(
            cell.hook.borrow().is_none(),
            "{lands:?}: no shard write ran"
        );
        cell.store().release();
        let (live, named) = (cell.volume(1).live(successor), cell.shard(1).standby);
        let expected = match lands {
            Lands::BehindTheNextActuation => (Verdict::Advance, None, standby),
            Lands::BehindAFailedWriteBack => (Verdict::Wait(Reason::Unknown), attach, successor),
            Lands::AtTheNextShardWrite => (Verdict::Wait(Reason::Moved), attach, successor),
        };
        assert_eq!(
            (&verdicts(&ended)[..], live, named),
            (&[expected.0][..], expected.1, Some(expected.2)),
            "{lands:?}"
        );
    }
}

/// The end that a drain asks for is no fenced one, and it waits as that does: the designation of the drained host can
/// still commit.
#[test]
fn an_end_of_a_drained_host_waits_while_its_designation_can_still_commit() {
    use crate::storage::store::sim::Arm;
    let mut cell = Cell::new(6, 1);
    let designates = |step: &Step| matches!(step, Step::Designate { .. });
    let mut naming = cell.planned(designates);
    naming.edit().plan.steps.retain(designates);
    let [Step::Designate { host: named, .. }] = naming.plan().steps[..] else {
        panic!("premise: one designation, of {:?}", naming.plan().steps);
    };
    let attach = cell.volume(1).live(named);
    assert!(attach.is_some(), "premise: the attach is live");
    let at_the_write = |cell: &Cell, arm: Arm| {
        let store = cell.store().clone();
        let act = Box::new(move || store.schedule(arm));
        *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), act));
    };
    at_the_write(&cell, Arm::Hold);
    let outcomes = cell.actuate(&naming);
    assert_eq!(verdicts(&outcomes), [Verdict::Wait(Reason::Unknown)]);
    cell.drain(named);
    let ends =
        |step: &Step| matches!(step, Step::End { host, fenced: false, .. } if *host == named);
    let mut surveyed = || {
        cell.now_us += 10 * S;
        let mut survey = cell.survey();
        survey.edit().plan.steps.retain(ends);
        survey
    };
    let ending = (0..60)
        .map(|_| surveyed())
        .find(|survey| !survey.plan().steps.is_empty())
        .expect("premise: a survey plans the end");
    at_the_write(&cell, Arm::Unavailable);
    let ended = cell.actuate(&ending);
    assert!(cell.hook.borrow().is_none(), "no shard write ran");
    cell.store().release();
    assert_eq!(verdicts(&ended), [Verdict::Wait(Reason::Unknown)]);
    let (live, standby) = (cell.volume(1).live(named), cell.shard(1).standby);
    assert_eq!((live, standby), (attach, Some(named)));
}

#[test]
fn a_designation_goes_on_beside_a_doubt_on_another_volume() {
    use super::takeover_fence::{nomination, verdict_of};
    let (mut cell, standby, successor) = stead();
    let record = cell.shard(1);
    let (owner, active) = (record.owner, record.active);
    let designates =
        |step: &Step| matches!(step, Step::Designate { host, .. } if *host == successor);
    let ending = end_planned(&mut cell, standby, successor);
    assert_eq!(verdict_of(&ending, owner), HostEvidence::Unknown);
    cell.silent.retain(|&number| number != owner.get());
    cell.now_us += 10 * S;
    let entry = nomination(&cell, None);
    let mut naming = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    assert_eq!(verdict_of(&naming, owner), HostEvidence::Live);
    naming.edit().plan.steps.retain(designates);
    let planned = naming.plan().steps.len();
    assert_eq!(
        planned, 1,
        "premise: the survey designates the reserved host"
    );
    let other = super::observe::volume(2);
    assert_ne!(other, active);
    cell.zone.doubts.volumes.insert(other, shard(1));
    let designated = cell.actuate(&naming);
    assert!(
        cell.zone.doubts.volumes.contains_key(&other),
        "the other volume stays in doubt"
    );
    assert_eq!(verdicts(&designated), [Verdict::Advance]);
    assert_eq!(cell.shard(1).standby, Some(successor));
}
