use crate::failover::attachments::{InstanceId, Mismatch, Peer};
use crate::failover::poll::{self, Holder, Reads, owner_listing};
use crate::failover::records::{EventKind, Host, attachment_seq};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::Entry;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
use crate::failover::zone_loop::plan::{Step, Survey, Unit};
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, ShardState};

use super::actuate::{Cell, census_of, plant_volume, shard, status_round, take_over};
use super::config::config_of;
use super::directory::instance;
use super::observe::volume;
use super::reclaim::{detaches, enrolled_slot_host, gone, kinds, rebind, reclaims_of};

/// The fixture models a stray by adding `instance(99)` only to `world.instances`.
pub(super) fn run_stray(cell: &mut Cell) -> InstanceId {
    let stray = instance(99);
    cell.fixture.world.instances.push(Instance {
        instance: stray,
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    stray
}

pub(super) fn name(cell: &mut Cell, host: Host, named: InstanceId) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    let row = listing.hosts.iter_mut().find(|entry| entry.host == host);
    row.unwrap().instance = named;
    cell.fixture.listing = Some(listing);
}

pub(super) fn bound(cell: &Cell, number: u32, host: Host) -> Option<InstanceId> {
    let held = cell.volume(number);
    held.event(held.live(host).unwrap()).unwrap().instance
}

/// What each tick reads for the first standby record of a slot that the plan parks under BIND-LISTED.
pub(super) const PARKED: [Verdict; 1] = [Verdict::Alarm(Reason::Binding)];

pub(super) fn records_of(outcomes: &[Outcome], number: u32) -> Vec<Verdict> {
    let of = shard(number);
    let recording = |outcome: &&Outcome| matches!(outcome.step, Step::RecordAttach { shard, .. } if shard == of);
    (outcomes.iter().filter(recording))
        .map(|outcome| outcome.verdict)
        .collect()
}

pub(super) fn holder_poll(
    cell: &Cell,
    of: Host,
    peers: &[Peer],
) -> (Option<Result<(), Mismatch>>, poll::Verdict) {
    use crate::failover::evidence_tests::{entry, report};
    let (record, held, rows) = (cell.shard(1), cell.volume(1), cell.listed(1));
    let holder = Holder {
        volume: volume(1),
        host: of,
        instance: instance(of.get()),
    };
    let reads = Reads {
        shard: Some(&record),
        volume: Some(&held),
        listed: Some(&rows[..]),
        peers,
        led: None,
    };
    let own = held.enrolled(of).unwrap();
    let registrants = [entry(1, own, true)];
    let verdict = poll::poll(
        &holder,
        (record.shard, Target::of(&record)),
        own,
        attachment_seq(own.key),
        Ok(&report(&registrants)),
        &reads,
        cell.bounds.bounds(),
    );
    (owner_listing(&holder, &reads), verdict)
}

fn successor_poll(cell: &Cell, successor: Host) -> (Option<Result<(), Mismatch>>, poll::Verdict) {
    holder_poll(cell, successor, &[])
}

pub(super) fn slot(cell: &Cell, number: u32) -> Option<Entry> {
    census_of(cell.store()).and_then(|census| census.slot(shard(number)))
}

fn recording(step: &Step, number: u32) -> bool {
    matches!(*step, Step::RecordAttach { shard: of, .. } if of == shard(number))
}

/// Whether `survey` plans shard `number` as `Reserved` with no blocker, no in-flight unit and no `RecordAttach`.
pub(super) fn parked(survey: &Survey, number: u32) -> bool {
    parked_under(survey, number, None)
}

pub(super) fn parked_under(survey: &Survey, number: u32, blocker: Option<Blocker>) -> bool {
    let plan = survey.plan();
    let row = plan.shards.iter().find(|row| row.shard == shard(number));
    let reserved = row.is_some_and(|row| {
        let phase = EnrollPhase::Reserved;
        matches!(row.state, ShardState::Enrolling { phase: held, .. } if held == phase)
            && row.blocker == blocker
            && row.unit == Unit::Absent
    });
    reserved && !plan.steps.iter().any(|step| recording(step, number))
}

/// With `enroll_inflight_max` 1, the directory names an unattached instance for the owner of shard 1, whose slot
/// the loop reserves ahead of shard 2's. Each of the 60 surveys behind that reservation plans the slot
/// `Reserved` with no in-flight unit and no `RecordAttach`. The volume record stays unchanged with the owner's
/// entry unbound, the shard names no standby, and its volume gets no attach request. In those ticks shard 2,
/// whose owner the directory names by its attached instance, binds that instance and names a standby, and each
/// survey counts at most one unit.
#[test]
fn a_first_row_naming_an_unattached_instance_is_refused_and_a_true_row_binds() {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    let (misnamed, control) = (cell.shard(1).owner, cell.shard(2).owner);
    let stray = run_stray(&mut cell);
    name(&mut cell, misnamed, stray);
    let before = cell.volume(1);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    assert_eq!(slot(&cell, 2), None);
    let mut recorded = Vec::new();
    for _ in 0..60 {
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert!(survey.plan().inflight <= 1, "{:?}", survey.plan().shards);
        recorded.extend(records_of(&outcomes, 1));
    }
    assert_eq!(recorded, [PARKED[0]; 60]);
    assert_eq!(cell.volume(1), before);
    assert_eq!(bound(&cell, 1, misnamed), None);
    assert_eq!(cell.shard(1).standby, None);
    let requested = cell.attach_calls();
    assert!(
        requested.iter().all(|(on, _)| *on != volume(1)),
        "{requested:?}"
    );
    assert_eq!(bound(&cell, 2, control), Some(instance(control.get())));
    assert!(cell.shard(2).standby.is_some());
    cell.clean();
}

#[test]
fn a_slot_whose_host_s_instance_another_entry_binds_holds_no_unit_and_takes_no_record() {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    let owner = cell.shard(1).owner;
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    assert_eq!(slot(&cell, 2), None);
    let candidate = slot(&cell, 1).unwrap().host;
    assert_eq!(cell.volume(1).live(candidate), None);
    rebind(&cell, owner, Some(instance(candidate.get())));
    let before = cell.volume(1);
    let mut recorded = Vec::new();
    for _ in 0..30 {
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert!(survey.plan().inflight <= 1, "{:?}", survey.plan().shards);
        recorded.extend(records_of(&outcomes, 1));
    }
    assert_eq!(recorded, [PARKED[0]; 30]);
    assert_eq!(cell.volume(1), before);
    assert!(cell.shard(2).standby.is_some());
}

fn parked_slot_keeps_no_unit(change: impl FnOnce(&mut Cell, Host), expected: Option<Blocker>) {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    let misnamed = cell.shard(1).owner;
    let stray = run_stray(&mut cell);
    name(&mut cell, misnamed, stray);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    let candidate = slot(&cell, 1).unwrap().host;
    for _ in 0..2 {
        let (survey, _) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
    }
    let before = cell.volume(1);
    change(&mut cell, candidate);
    for _ in 0..30 {
        let (survey, outcomes) = cell.tick();
        let plan = survey.plan();
        let row = plan
            .shards
            .iter()
            .find(|row| row.shard == shard(1))
            .unwrap();
        let reserved = EnrollPhase::Reserved;
        assert!(
            matches!(row.state, ShardState::Enrolling { phase, .. } if phase == reserved),
            "{row:?}"
        );
        assert_eq!((row.blocker, row.unit), (expected, Unit::Absent), "{row:?}");
        assert!(!plan.steps.iter().any(|step| recording(step, 1)));
        assert_eq!(records_of(&outcomes, 1), []);
    }
    assert_eq!(cell.volume(1), before);
    assert!(cell.shard(2).standby.is_some());
}

#[test]
fn a_parked_slot_takes_no_unit_while_the_survey_holds_no_listing_of_its_volume() {
    let unreadable = |cell: &mut Cell, _| {
        let mut rows = cell.fixture.world.volumes.iter_mut();
        let row = rows.find(|row| row.volume == volume(1)).unwrap();
        row.attachments.push(String::new());
    };
    parked_slot_keeps_no_unit(unreadable, Some(Blocker::ControlPlaneUnavailable));
}

#[test]
fn a_parked_slot_takes_no_unit_once_the_listing_shows_its_host_s_instance() {
    let shown = |cell: &mut Cell, candidate: Host| {
        cell.fixture
            .world
            .attach(volume(1), instance(candidate.get()));
    };
    parked_slot_keeps_no_unit(shown, Some(Blocker::NoEligibleHost));
}

/// A refused first record preserves the cleanup boundary. With `enroll_inflight_max` 1, a restarted loop under
/// the directory that names the attached instance gives the slot its unit again and binds the owner's entry to
/// that instance, and after the standby's takeover reclaim detaches only that instance. The successor's poll
/// verdict remains `Continue` from takeover through `Reclaim::Gone`.
#[test]
fn a_refused_first_row_leaves_a_takeover_the_listed_instance_to_detach_and_no_foreign_one() {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    let first = cell.shard(1).owner;
    let attached = instance(first.get());
    let stray = run_stray(&mut cell);
    name(&mut cell, first, stray);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    for _ in 0..5 {
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert_eq!(records_of(&outcomes, 1), PARKED);
    }
    assert_eq!(bound(&cell, 1, first), None);

    name(&mut cell, first, attached);
    cell.restart();
    let survey = cell.planned(|step| recording(step, 1));
    let row = survey
        .plan()
        .shards
        .iter()
        .find(|row| row.shard == shard(1));
    assert_eq!(row.map(|row| row.unit), Some(Unit::Held));
    cell.actuate(&survey);
    cell.after_actuate();
    cell.run_until(80, |cell| cell.shard(1).standby.is_some());
    assert_eq!(bound(&cell, 1, first), Some(attached));

    let successor = take_over(&cell, 1);
    cell.lose(first.get());
    let clean = (Some(Ok(())), poll::Verdict::Continue);
    assert_eq!(successor_poll(&cell, successor), clean);
    let mut seen = Vec::new();
    for _ in 0..200 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        assert_eq!(successor_poll(&cell, successor), clean, "at {at}");
        if gone(&cell, 1, first) {
            break;
        }
    }
    assert!(gone(&cell, 1, first), "{seen:?}");
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims_of(&seen, first)), expected);
    assert_eq!(detaches(&cell), [attached]);
    assert!(!cell.listed(1).contains(&attached.as_str().to_owned()));
    cell.clean();
}

/// An empty volume listing after owner loss still permits the first standby record to bind the owner's
/// directory instance.
#[test]
fn an_owner_terminated_before_its_first_standby_record_still_gets_a_fresh_host() {
    let mut cell = Cell::new(6, 1);
    let first = cell.shard(1).owner;
    let attached = instance(first.get());
    cell.lose(first.get());
    cell.fixture.world.detach(volume(1), attached);
    assert!(cell.listed(1).is_empty());
    let mut recorded = Vec::new();
    for _ in 0..120 {
        let (_, outcomes) = cell.tick();
        recorded.extend(records_of(&outcomes, 1));
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    assert_eq!(recorded, [Verdict::Advance]);
    assert_eq!(bound(&cell, 1, first), Some(attached));
    assert!(cell.shard(1).standby.is_some_and(|fresh| fresh != first));
    cell.clean();
}

/// The owner's row names its own instance, the owner terminates, its attachment ends, and the volume lists one
/// instance that the volume record binds for no host. Each of ten surveys behind the slot's reservation plans
/// the slot `Reserved` with no in-flight unit and no `RecordAttach`, over an unchanged volume record. Once the
/// listed instance detaches, the same loop gives the slot a unit, binds the owner's directory instance and
/// names a fresh host.
#[test]
fn a_lost_owner_s_first_record_waits_until_an_unbound_listed_instance_detaches() {
    let mut cell = Cell::new(6, 1);
    let first = cell.shard(1).owner;
    let attached = instance(first.get());
    let stranger = run_stray(&mut cell);
    cell.lose(first.get());
    cell.fixture.world.detach(volume(1), attached);
    cell.fixture.world.attach(volume(1), stranger);
    let before = cell.volume(1);
    cell.run_until(200, |cell| slot(cell, 1).is_some());
    for _ in 0..10 {
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert_eq!(records_of(&outcomes, 1), PARKED);
    }
    assert_eq!(cell.volume(1), before);
    assert_eq!(cell.shard(1).standby, None);

    cell.fixture.world.detach(volume(1), stranger);
    let recorded = cell.run_until(200, |cell| cell.shard(1).standby.is_some());
    assert_eq!(records_of(&recorded, 1), [Verdict::Advance]);
    assert_eq!(bound(&cell, 1, first), Some(attached));
    assert!(cell.shard(1).standby.is_some_and(|fresh| fresh != first));
    cell.clean();
}

fn a_full_record_whose_gone_entries_the_listing_shows_parks_the_slot(owner_bound: bool) {
    use crate::failover::records::MAX_EVENTS;
    use crate::failover::report::alarm_tests::controls::slot as at;
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    let (mut cell, owner, candidate) =
        full_record_whose_gone_entries_the_listing_shows(owner_bound);
    let before = cell.volume(1);
    let conflicts =
        |cell: &Cell| cell.zone.telemetry.events.errors[at(STEP_ERRORS, StepError::Conflict)];
    let counted = conflicts(&cell);
    let survey = cell.survey();
    assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert_eq!(records_of(&outcomes, 1), [Verdict::Alarm(Reason::Binding)]);
    assert_eq!(conflicts(&cell), counted);
    assert_eq!(cell.volume(1).events, before.events);

    cell.fixture.world.detach(volume(1), instance(40));
    let seen = cell.run_until(40, |cell| cell.volume(1).live(candidate).is_some());
    assert_eq!(records_of(&seen, 1), [Verdict::Advance]);
    let recording = |outcome: &&Outcome| matches!(outcome.step, Step::RecordAttach { .. });
    let recorded = seen.iter().find(recording).unwrap();
    assert_eq!(recorded.reclaim, Some(Reclaim::Removed));
    let held = cell.volume(1);
    assert_eq!(
        held.events.len(),
        MAX_EVENTS - 1,
        "a second entry leaves for the owner's mark"
    );
    let shed = |event: &crate::failover::records::AttachmentEvent| {
        event.kind == EventKind::Gone && event.host == host(40)
    };
    assert!(!held.events.iter().any(shed), "{:?}", held.events);
    assert_eq!(bound(&cell, 1, owner), Some(instance(owner.get())));
}

fn full_record_whose_gone_entries_the_listing_shows(owner_bound: bool) -> (Cell, Host, Host) {
    use crate::failover::records::{ERA, MAX_EVENTS};
    let mut cell = Cell::new(6, 1);
    let owner = cell.shard(1).owner;
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    let candidate = slot(&cell, 1).unwrap().host;
    assert_eq!(cell.volume(1).live(candidate), None);
    let kinds = [EventKind::Gone, EventKind::Ended];
    let twice = (40..47).flat_map(|n| kinds.map(|kind| (n, kind)));
    plant_volume(&cell, 1, |held| {
        let seq = held.live(owner).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().instance = owner_bound.then(|| instance(owner.get()));
        for (n, kind) in twice.chain([(47, EventKind::Ended)]) {
            let seq = held.push(EventKind::Attach, host(n), ERA).unwrap();
            let event = held.events.iter_mut().find(|event| event.seq == seq);
            let event = event.unwrap();
            (event.kind, event.instance) = (kind, Some(instance(n)));
        }
    });
    assert_eq!(cell.volume(1).events.len(), MAX_EVENTS);
    for n in 40..=47 {
        cell.fixture.world.attach(volume(1), instance(n));
    }
    (cell, owner, candidate)
}

#[test]
fn a_full_record_s_slot_host_that_states_another_instance_than_its_row_reads_row_mismatch() {
    let (mut cell, _, candidate) = full_record_whose_gone_entries_the_listing_shows(true);
    let stray = run_stray(&mut cell);
    cell.fixture.stated.insert(candidate.get(), stray);
    let before = cell.volume(1);
    let survey = cell.survey();
    let record = Step::RecordAttach {
        shard: shard(1),
        host: candidate,
        target: Target::of(&cell.shard(1)),
    };
    assert_eq!(survey.plan().mismatched, [record]);
    assert_eq!(survey.plan().parked, []);
    let unopened = Some(Blocker::NoEligibleHost);
    let shards = &survey.plan().shards;
    assert!(parked_under(&survey, 1, unopened), "{shards:?}");
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let refused = [Verdict::Alarm(Reason::RowMismatch)];
    assert_eq!(records_of(&outcomes, 1), refused);
    assert_eq!(cell.volume(1).events, before.events);
}

#[test]
fn a_full_record_whose_gone_entries_the_listing_shows_parks_the_slot_of_a_bound_owner() {
    a_full_record_whose_gone_entries_the_listing_shows_parks_the_slot(true);
}

#[test]
fn a_full_record_whose_gone_entries_the_listing_shows_parks_the_slot_of_an_unbound_owner() {
    a_full_record_whose_gone_entries_the_listing_shows_parks_the_slot(false);
}

/// The record step meets BIND-LISTED over a volume record that moved behind its survey. With `writes_per_tick`
/// 1, the survey reads an ended entry that binds the listed instance, so it plans the record step of shard 1.
/// The entry is marked gone ahead of the actuation. The record step waits `Reason::RowUnlisted` with the
/// owner's entry unbound and no entry of the slot's host, and the `Reserve` step of shard 2 behind it advances
/// on the tick's one write.
/// Together, the two `Reserve` verdicts verify that the refused record step returns exactly one write.
#[test]
fn a_record_step_refused_over_a_record_that_moved_behind_its_survey_returns_its_write() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 3, true, config.validate().unwrap());
    let misnamed = cell.shard(1).owner;
    let attached = instance(misnamed.get());
    let stray = run_stray(&mut cell);
    name(&mut cell, misnamed, stray);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    assert_eq!(slot(&cell, 2), None);
    assert_eq!(slot(&cell, 3), None);
    let candidate = slot(&cell, 1).unwrap().host;
    let owners = [
        misnamed,
        cell.shard(2).owner,
        cell.shard(3).owner,
        candidate,
    ];
    let third = (1..=8).map(crate::failover::sim::host);
    let third = third.clone().find(|host| !owners.contains(host)).unwrap();
    plant_volume(&cell, 1, |held| {
        held.push(EventKind::Attach, third, 2).unwrap();
        let entry = held.events.last_mut().unwrap();
        (entry.instance, entry.kind) = (Some(attached), EventKind::Ended);
    });
    let survey = cell.survey();
    let steps = &survey.plan().steps;
    assert!(steps.iter().any(|step| recording(step, 1)), "{steps:?}");
    plant_volume(&cell, 1, |held| {
        held.events.last_mut().unwrap().kind = EventKind::Gone;
    });
    let outcomes = cell.actuate(&survey);
    let waits = Verdict::Wait(Reason::RowUnlisted);
    assert_eq!(records_of(&outcomes, 1), [waits], "{outcomes:?}");
    assert_eq!(bound(&cell, 1, misnamed), None);
    assert_eq!(cell.volume(1).live(candidate), None);
    let reserved = |number: u32| {
        let reserving = |outcome: &&Outcome| matches!(outcome.step, Step::Reserve { shard: of, .. } if of == shard(number));
        outcomes
            .iter()
            .find(reserving)
            .map(|outcome| outcome.verdict)
    };
    assert_eq!(
        [reserved(2), reserved(3)],
        [Some(Verdict::Advance), Some(Verdict::Wait(Reason::Budget))],
        "{outcomes:?}"
    );
}

fn unbound_enrolled_pair(named: bool) -> (Cell, Host, Host) {
    let mut cell = Cell::new(6, 1);
    let peer = if named {
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        cell.shard(1).standby.unwrap()
    } else {
        enrolled_slot_host(&mut cell)
    };
    let owner = cell.shard(1).owner;
    for host in [owner, peer] {
        rebind(&cell, host, None);
        assert!(cell.volume(1).records_pair_of(host));
    }
    (cell, owner, peer)
}

fn terminate(cell: &mut Cell, host: Host) {
    cell.lose(host.get());
    cell.fixture.world.detach(volume(1), instance(host.get()));
    let listed = cell.listed(1);
    assert!(!listed.contains(&instance(host.get()).as_str().to_owned()));
}

fn until_named_beside(cell: &mut Cell, beside: Host) -> (Vec<Verdict>, Option<Host>) {
    let mut recorded = Vec::new();
    for _ in 0..200 {
        let (_, outcomes) = cell.tick();
        recorded.extend(records_of(&outcomes, 1));
        let named = cell.shard(1).standby.filter(|named| *named != beside);
        if named.is_some() {
            return (recorded, named);
        }
    }
    (recorded, None)
}

fn latest(cell: &Cell, host: Host) -> (EventKind, Option<InstanceId>) {
    let held = cell.volume(1);
    let (_, event) = held.latest(host).unwrap();
    (event.kind, event.instance)
}

#[test]
fn a_first_record_binds_an_unbound_owner_beside_its_terminated_unbound_standby() {
    let (mut cell, owner, lost) = unbound_enrolled_pair(true);
    terminate(&mut cell, lost);
    let (recorded, named) = until_named_beside(&mut cell, lost);
    assert_eq!(recorded, [Verdict::Advance]);
    assert!(named.is_some_and(|fresh| cell.volume(1).enrolled(fresh).is_some()));
    assert_eq!(bound(&cell, 1, owner), Some(instance(owner.get())));
    cell.run_until(200, |cell| cell.volume(1).ended(lost));
    let (kind, of) = latest(&cell, lost);
    assert!(
        matches!(kind, EventKind::Ended | EventKind::Gone),
        "{kind:?}"
    );
    assert_eq!(of, Some(instance(lost.get())));
    assert_eq!(detaches(&cell), []);
    cell.clean();
}

#[test]
fn a_first_record_binds_a_terminated_unbound_owner_beside_an_unbound_enrolled_host() {
    let (mut cell, owner, peer) = unbound_enrolled_pair(false);
    cell.drain(peer);
    terminate(&mut cell, owner);
    let (recorded, named) = until_named_beside(&mut cell, peer);
    assert_eq!(recorded, [Verdict::Advance]);
    assert!(named.is_some_and(|fresh| cell.volume(1).enrolled(fresh).is_some()));
    assert_eq!(bound(&cell, 1, owner), Some(instance(owner.get())));
    let (_, of) = latest(&cell, peer);
    assert_eq!(of, Some(instance(peer.get())));
    assert_eq!(Some(take_over(&cell, 1)), named);
    cell.run_until(200, |cell| cell.volume(1).ended(owner));
    let (kind, of) = latest(&cell, owner);
    assert!(
        matches!(kind, EventKind::Ended | EventKind::Gone),
        "{kind:?}"
    );
    assert_eq!(of, Some(instance(owner.get())));
    cell.clean();
}

#[test]
fn a_first_record_binds_an_unbound_owner_beside_a_terminated_unbound_enrolled_host() {
    let (mut cell, owner, lost) = unbound_enrolled_pair(false);
    terminate(&mut cell, lost);
    let (recorded, named) = until_named_beside(&mut cell, lost);
    assert_eq!(recorded, [Verdict::Advance]);
    assert!(named.is_some_and(|fresh| cell.volume(1).enrolled(fresh).is_some()));
    assert_eq!(bound(&cell, 1, owner), Some(instance(owner.get())));
    cell.run_until(200, |cell| cell.volume(1).ended(lost));
    let (kind, of) = latest(&cell, lost);
    assert!(
        matches!(kind, EventKind::Ended | EventKind::Gone),
        "{kind:?}"
    );
    assert_eq!(of, Some(instance(lost.get())));
    assert_eq!(detaches(&cell), []);
    cell.clean();
}

#[test]
fn a_first_record_waits_unlisted_while_each_listing_comes_late_and_the_enrollment_s_bound_tickets_it()
 {
    use crate::failover::report::alarm_tests::fired_on_parts;
    use crate::failover::report::status::{STANDBYS, Standby};
    let mut cell = Cell::new(6, 1);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let before = cell.volume(1);
    let reads = |state: Standby| STANDBYS.iter().position(|of| *of == state).unwrap();
    let (mut seen, mut parts, mut since) = (Vec::new(), Vec::new(), None);
    let mut counted = None;
    while counted.is_none() {
        cell.fixture.world.faults.late.1 = true;
        let at = cell.now_us;
        let (part, outcomes) = status_round(&mut cell);
        seen.extend(records_of(&outcomes, 1));
        assert_eq!(part.standby[reads(Standby::Past)], 0, "at {at}");
        if part.standby[reads(Standby::Enrolling)] > 0 {
            since.get_or_insert(at);
        }
        counted = (part.enrolling_past > 0).then_some(at);
        parts.push(part);
        assert!(at < 3 * stuck_us, "no count within three stuck bounds");
    }
    let waits = |verdict: &Verdict| *verdict == Verdict::Wait(Reason::Unlisted);
    assert!(!seen.is_empty() && seen.iter().all(waits), "{seen:?}");
    assert_eq!(cell.volume(1), before);
    let (since, counted) = (since.unwrap(), counted.unwrap());
    let tick_us = cell.bounds.config().tick_us;
    assert!(counted > since + stuck_us && counted <= since + stuck_us + 2 * tick_us);
    let fired = |parts: &[_]| fired_on_parts("enrolling-past-stuck-bound", parts);
    assert_eq!(fired(&parts[..parts.len() - 1]), 0);
    assert_eq!(fired(&parts), 1);
    cell.fixture.world.faults.late.1 = false;
    let recorded = (0..40).any(|_| {
        let (_, outcomes) = cell.tick();
        records_of(&outcomes, 1).contains(&Verdict::Advance)
    });
    assert!(recorded, "no record behind a listing that comes in time");
}
