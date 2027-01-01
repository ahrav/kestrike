use super::*;

use crate::failover::standbys::Entry;
use crate::failover::zone_loop::evidence::HostEvidence;

/// Each `Wait` defers the relisted instance's detach for one tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// The tick's call budget is zero.
    Budget,
    /// Shard 2's record is unreadable during actuation.
    Store,
    /// The clock reads `tick_us` past the survey before the detach request.
    Overrun,
}

impl Wait {
    fn reason(self) -> Reason {
        match self {
            Self::Budget => Reason::Budget,
            Self::Store => Reason::Store,
            Self::Overrun => Reason::Overrun,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unread {
    /// Volume 1's row contains an unresolvable instance identifier.
    Row,
    /// The zone's volume listing fails.
    Zone,
}

fn relisted_behind_the_gone_mark() -> (Cell, Host, Entry) {
    let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
    let reserved = slot(&cell, 1).unwrap();
    assert_eq!(reserved.host, candidate);
    assert_ne!(reserved.target, Target::of(&cell.shard(1)));
    assert_eq!(cell.shard(1).standby, None);
    cell.lose(candidate.get());
    run(&mut cell, 260, |cell| gone(cell, 1, candidate));
    assert_eq!(slot(&cell, 1), Some(reserved));
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
    (cell.fixture.world).attach(volume(1), instance(candidate.get()));
    (cell, candidate, reserved)
}

/// `Wait::Store` makes shard 2 unreadable only during actuation, so the survey plans the detach.
fn round(cell: &mut Cell, wait: Option<Wait>) -> (Survey, Vec<Outcome>) {
    let whole = cell.bounds.clone();
    cell.zone.bounds = match wait {
        Some(Wait::Budget) => whole.uncalled(),
        _ => whole,
    };
    cell.stall_us = match wait {
        Some(Wait::Overrun) => Some(cell.bounds.config().tick_us),
        _ => Some(0),
    };
    let survey = cell.survey();
    if wait == Some(Wait::Store) {
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(2)));
    }
    let outcomes = cell.actuate(&survey);
    cell.faults.borrow_mut().unread = None;
    cell.after_actuate();
    (survey, outcomes)
}

fn detach_of(candidate: Host) -> Step {
    Step::Detach {
        shard: shard(1),
        host: candidate,
    }
}

fn release_of(reserved: Entry) -> Step {
    Step::Release {
        shard: shard(1),
        host: reserved.host,
        target: reserved.target,
    }
}

fn ran(outcomes: &[Outcome], step: Step) -> Option<(Verdict, Option<Reclaim>)> {
    let found = outcomes.iter().find(|outcome| outcome.step == step);
    found.map(|outcome| (outcome.verdict, outcome.reclaim))
}

fn shows(cell: &Cell, candidate: Host) -> bool {
    let shown = instance(candidate.get());
    cell.listed(1).iter().any(|id| id == shown.as_str())
}

fn read_lost(survey: &Survey, host: Host) -> bool {
    let view = survey.observation().zone.as_ref().unwrap();
    let found = view.hosts.iter().find(|view| view.entry.host == host);
    found.is_some_and(|view| view.verdict == HostEvidence::Lost)
}

fn status_row(survey: &Survey) -> (Option<Blocker>, bool) {
    let rows = &survey.status().shards;
    let row = rows.iter().find(|row| row.shard == shard(1)).unwrap();
    (row.blocker, row.overdue)
}

/// The rounds from the first survey whose listing omits the gone instance to the round that releases the slot
/// (OMISSION-SETTLED). The first round plans no release. The survey behind it dates that omission, and the plan
/// holds the release, and the census the slot, until the first survey `detach_settle_us` or more behind that
/// date. Returns that round.
fn settled_release(cell: &mut Cell, reserved: Entry, wait: Option<Wait>) -> (Survey, Vec<Outcome>) {
    let release = release_of(reserved);
    let (first, _) = round(cell, wait);
    let steps = &first.plan().steps;
    assert!(!steps.contains(&release), "one omission: {steps:?}");
    let due = cell.now_us + cell.bounds.config().detach_settle_us;
    loop {
        let at = cell.now_us;
        assert_eq!(slot(cell, 1), Some(reserved), "at {at}, due at {due}");
        let (survey, outcomes) = round(cell, wait);
        let planned = survey.plan().steps.contains(&release);
        assert_eq!(planned, at >= due, "the release at {at}, due at {due}");
        if planned {
            return (survey, outcomes);
        }
    }
}

/// The slot stays on the candidate through three ticks of each wait and through the tick that sends the detach.
/// The listings from the next survey on omit the instance, and the slot leaves behind two settled ones of them.
#[test]
fn a_relisted_instance_keeps_its_census_slot_until_two_settled_listings_omit_it_behind_the_detach()
{
    let waits = [
        None,
        Some(Wait::Budget),
        Some(Wait::Store),
        Some(Wait::Overrun),
    ];
    for wait in waits {
        let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
        let (detach, release) = (detach_of(candidate), release_of(reserved));
        for tick in 0..3 * usize::from(wait.is_some()) {
            let (survey, outcomes) = round(&mut cell, wait);
            let steps = &survey.plan().steps;
            assert!(steps.contains(&detach), "{wait:?}, tick {tick}: {steps:?}");
            assert!(
                !steps.contains(&release),
                "{wait:?}, tick {tick}: {steps:?}"
            );
            let waited = wait.map(|wait| (Verdict::Wait(wait.reason()), None));
            assert_eq!(ran(&outcomes, detach), waited, "{wait:?}, tick {tick}");
            let named = (Some(Blocker::ForeignVolume), true);
            assert_eq!(status_row(&survey), named, "{wait:?}, tick {tick}");
            assert_eq!(
                slot(&cell, 1),
                Some(reserved),
                "{wait:?}: the slot left on tick {tick} of the wait: {outcomes:?}"
            );
            assert!(shows(&cell, candidate), "{wait:?}, tick {tick}");
            assert_eq!(detach_requests(&cell, 1, candidate), 1);
        }
        let (survey, outcomes) = round(&mut cell, None);
        let sent = Some((Verdict::Advance, Some(Reclaim::DetachRequested)));
        assert_eq!(ran(&outcomes, detach), sent, "{wait:?}");
        assert_eq!(detach_requests(&cell, 1, candidate), 2, "{wait:?}");
        assert!(!survey.plan().steps.contains(&release), "{wait:?}");
        assert!(!shows(&cell, candidate), "{wait:?}");
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "{wait:?}: the slot left on the tick of the request, ahead of a listing behind it"
        );
        let (survey, outcomes) = settled_release(&mut cell, reserved, None);
        let steps = &survey.plan().steps;
        assert!(!steps.contains(&detach), "{wait:?}: {steps:?}");
        assert_eq!(
            ran(&outcomes, release),
            Some((Verdict::Advance, None)),
            "{wait:?}"
        );
        assert_eq!(
            slot(&cell, 1),
            None,
            "{wait:?}: the slot stands behind two settled listings that omit the instance"
        );
        assert!(gone(&cell, 1, candidate), "{wait:?}");
        assert_eq!(detach_requests(&cell, 1, candidate), 2, "{wait:?}");
        cell.clean();
    }
}

/// One timely listing that omits an instance that is attached still frees no slot. The provider accepts the
/// detach of the relisted instance and leaves it attached, and one survey's listing, read in time, omits it:
/// the census keeps the slot and the plan holds no release, where the rule of one omission releases the slot
/// on that tick. The listings behind that survey show the instance, which starts the count again, and the slot,
/// still on the candidate, proves the detach that the loop sends once the settle time of its last request has
/// passed. That request detaches the instance, and the slot leaves behind two settled listings that omit it.
#[test]
fn one_listing_that_omits_an_attached_instance_keeps_the_slot_and_its_detach_is_sent_again() {
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    (cell.fixture.world.faults.detach).push_back(DetachFault::Lingers);
    let (_, outcomes) = round(&mut cell, None);
    let sent = Some((Verdict::Advance, Some(Reclaim::DetachRequested)));
    assert_eq!(ran(&outcomes, detach), sent);
    assert!(shows(&cell, candidate), "the instance stays attached");
    let shown = instance(candidate.get());
    let mut rows = cell.fixture.world.volumes.clone();
    let row = rows.iter_mut().find(|row| row.volume == volume(1));
    (row.unwrap().attachments).retain(|id| id != shown.as_str());
    cell.fixture.world.faults.surveys.push_back(rows);
    let (survey, outcomes) = round(&mut cell, None);
    let view = survey.observation().zone.as_ref().unwrap();
    let listing = view.listing(volume(1)).unwrap();
    assert!(!view.late_volumes && !listing.iter().any(|id| id == shown.as_str()));
    assert_eq!(
        slot(&cell, 1),
        Some(reserved),
        "the slot left behind one listing that omits an attached instance: {outcomes:?}"
    );
    assert!(!survey.plan().steps.contains(&release));
    let rounds = cell.bounds.config().detach_settle_us / cell.bounds.config().tick_us;
    for _ in 0..=rounds {
        if detach_requests(&cell, 1, candidate) < 3 {
            let (survey, _) = round(&mut cell, None);
            assert!(
                survey.plan().steps.contains(&detach),
                "no detach of a listed instance"
            );
            assert_eq!(slot(&cell, 1), Some(reserved));
        }
    }
    assert_eq!(
        detach_requests(&cell, 1, candidate),
        3,
        "the detach sent again"
    );
    assert!(!shows(&cell, candidate));
    let (_, outcomes) = settled_release(&mut cell, reserved, None);
    assert_eq!(ran(&outcomes, release), Some((Verdict::Advance, None)));
    assert_eq!(slot(&cell, 1), None);
    cell.clean();
}

/// A successor loop starts with an empty request memory. Three surveys read the candidate lost and still list
/// the instance, so the successor keeps the slot. Two settled listings that omit the instance release the slot,
/// and the successor sends zero requests.
#[test]
fn a_successor_loop_keeps_the_slot_of_a_relisted_instance_by_its_listing_alone() {
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    (cell.fixture.world.faults.detach).push_back(DetachFault::Lingers);
    let (_, outcomes) = round(&mut cell, None);
    let sent = Some((Verdict::Advance, Some(Reclaim::DetachRequested)));
    assert_eq!(ran(&outcomes, detach), sent);
    assert_eq!(detach_requests(&cell, 1, candidate), 2);
    assert!(shows(&cell, candidate), "the listing keeps the instance");
    assert_eq!(slot(&cell, 1), Some(reserved));
    let request = (volume(1), instance(candidate.get()));
    assert!(cell.zone.detached.contains_key(&request));
    let (survey, outcomes) = round(&mut cell, None);
    assert!(read_lost(&survey, candidate));
    let steps = &survey.plan().steps;
    assert!(steps.contains(&detach), "{steps:?}");
    assert!(!steps.contains(&release), "{steps:?}");
    let settling = Some((Verdict::Wait(Reason::Settling), None));
    assert_eq!(ran(&outcomes, detach), settling);
    assert_eq!(detach_requests(&cell, 1, candidate), 2);
    assert_eq!(slot(&cell, 1), Some(reserved));
    cell.restart();
    let mut lost = 0;
    for tick in 0..60 {
        let (survey, outcomes) = round(&mut cell, Some(Wait::Budget));
        assert!(!cell.zone.detached.contains_key(&request), "tick {tick}");
        let steps = &survey.plan().steps;
        assert!(!steps.contains(&release), "tick {tick}: {steps:?}");
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left on tick {tick} behind {lost} surveys that read the candidate lost"
        );
        if read_lost(&survey, candidate) {
            lost += 1;
            let waited = Some((Verdict::Wait(Reason::Budget), None));
            assert_eq!(ran(&outcomes, detach), waited, "tick {tick}");
        }
        if lost == 3 {
            break;
        }
    }
    assert_eq!(
        lost, 3,
        "the successor reads the candidate lost on three surveys"
    );
    assert!(shows(&cell, candidate));
    (cell.fixture.world).detach(volume(1), instance(candidate.get()));
    let (survey, outcomes) = settled_release(&mut cell, reserved, Some(Wait::Budget));
    let steps = &survey.plan().steps;
    assert!(!steps.contains(&detach), "{steps:?}");
    assert_eq!(ran(&outcomes, release), Some((Verdict::Advance, None)));
    assert_eq!(slot(&cell, 1), None);
    assert_eq!(detach_requests(&cell, 1, candidate), 2);
    cell.clean();
}

#[test]
fn a_listing_that_the_survey_cannot_read_keeps_the_slot_behind_the_detach() {
    use super::super::takeover_fence::attachments;
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    let (_, outcomes) = round(&mut cell, None);
    let sent = Some((Verdict::Advance, Some(Reclaim::DetachRequested)));
    assert_eq!(ran(&outcomes, detach), sent);
    assert!(!shows(&cell, candidate));
    for unread in [Unread::Row, Unread::Zone] {
        match unread {
            Unread::Row => attachments(&mut cell).push("unreadable".to_owned()),
            Unread::Zone => cell.fixture.world.faults.volumes = true,
        }
        for tick in 0..3 {
            let (survey, outcomes) = round(&mut cell, None);
            let view = survey.observation().zone.as_ref().unwrap();
            assert_eq!(view.volumes.is_ok(), unread == Unread::Row);
            assert_eq!(survey.status().complete.volumes, unread == Unread::Row);
            assert_eq!(view.listing(volume(1)), None, "{unread:?}, tick {tick}");
            if unread == Unread::Row {
                let unlisted = (Some(Blocker::ControlPlaneUnavailable), true);
                assert_eq!(status_row(&survey), unlisted, "tick {tick}");
            }
            let steps = &survey.plan().steps;
            assert!(
                !steps.contains(&release),
                "{unread:?}, tick {tick}: {steps:?}"
            );
            assert!(
                !steps.contains(&detach),
                "{unread:?}, tick {tick}: {steps:?}"
            );
            assert_eq!(
                slot(&cell, 1),
                Some(reserved),
                "{unread:?}: the slot left on tick {tick} with no listing behind the detach: {outcomes:?}"
            );
        }
        attachments(&mut cell).retain(|id| id != "unreadable");
        cell.fixture.world.faults.volumes = false;
    }
    let (survey, outcomes) = settled_release(&mut cell, reserved, None);
    let view = survey.observation().zone.as_ref().unwrap();
    let shown = instance(candidate.get());
    let listing = view.listing(volume(1)).unwrap();
    assert!(!listing.iter().any(|id| id == shown.as_str()));
    assert_eq!(ran(&outcomes, release), Some((Verdict::Advance, None)));
    assert_eq!(slot(&cell, 1), None);
    assert_eq!(detach_requests(&cell, 1, candidate), 2);
    cell.clean();
}

/// Another attach entry binds the listed instance, so `relist_ready` blocks the detach of the gone entry and the
/// plan releases the lost candidate's slot on that survey.
#[test]
fn a_gone_entry_whose_listed_instance_another_entry_binds_keeps_no_slot() {
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    let owner = cell.shard(1).owner;
    let third = (cell.volume(1).live_hosts())
        .find(|&host| host != owner)
        .unwrap();
    plant_volume(&cell, 1, |held| {
        let seq = held.live(third).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = Some(instance(candidate.get()));
    });
    let (survey, outcomes) = round(&mut cell, None);
    let steps = &survey.plan().steps;
    assert!(steps.contains(&release), "{steps:?}");
    assert!(!steps.contains(&detach), "{steps:?}");
    assert_eq!(ran(&outcomes, release), Some((Verdict::Advance, None)));
    assert_eq!(slot(&cell, 1), None);
    assert!(shows(&cell, candidate));
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
}

/// A named shard's record that names the candidate standby refutes the exit. The plan then releases the lost
/// candidate's slot. The candidate's instance stays listed, and its detach request count remains one.
#[test]
fn a_relisted_gone_entry_keeps_no_slot_once_the_named_shard_s_record_names_the_candidate() {
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    plant_shard(&cell, 2, |record| record.standby = Some(candidate));
    let (survey, outcomes) = round(&mut cell, None);
    let steps = &survey.plan().steps;
    assert!(steps.contains(&release), "{steps:?}");
    assert!(!steps.contains(&detach), "{steps:?}");
    assert_eq!(ran(&outcomes, release), Some((Verdict::Advance, None)));
    assert_eq!(slot(&cell, 1), None);
    assert_eq!(cell.shard(2).standby, Some(candidate));
    assert!(shows(&cell, candidate));
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
}

#[test]
fn a_late_listing_that_omits_a_relisted_instance_keeps_the_slot() {
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    let shown = instance(candidate.get());
    for tick in 0..3 {
        let mut rows = cell.fixture.world.volumes.clone();
        let row = rows.iter_mut().find(|row| row.volume == volume(1));
        (row.unwrap().attachments).retain(|id| id != shown.as_str());
        cell.fixture.world.faults.surveys.push_back(rows);
        cell.fixture.world.faults.late.1 = true;
        let (survey, outcomes) = round(&mut cell, None);
        cell.fixture.world.faults.late.1 = false;
        let view = survey.observation().zone.as_ref().unwrap();
        let listing = view.listing(volume(1)).unwrap();
        assert!(view.late_volumes, "tick {tick}");
        assert!(
            !listing.iter().any(|id| id == shown.as_str()),
            "tick {tick}"
        );
        assert!(read_lost(&survey, candidate), "tick {tick}");
        let steps = &survey.plan().steps;
        assert!(!steps.contains(&release), "tick {tick}: {steps:?}");
        assert!(!steps.contains(&detach), "tick {tick}: {steps:?}");
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left on tick {tick} over a late listing that omits the instance: {outcomes:?}"
        );
        assert!(shows(&cell, candidate), "tick {tick}");
    }
    let (_, outcomes) = round(&mut cell, None);
    let sent = Some((Verdict::Advance, Some(Reclaim::DetachRequested)));
    assert_eq!(ran(&outcomes, detach), sent);
    assert_eq!(slot(&cell, 1), Some(reserved));
    let (_, outcomes) = settled_release(&mut cell, reserved, None);
    assert_eq!(ran(&outcomes, release), Some((Verdict::Advance, None)));
    assert_eq!(slot(&cell, 1), None);
    assert_eq!(detach_requests(&cell, 1, candidate), 2);
    cell.clean();
}

#[test]
fn a_survey_that_cannot_read_the_named_shard_keeps_the_slot_of_a_relisted_instance() {
    let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
    let (detach, release) = (detach_of(candidate), release_of(reserved));
    for tick in 0..2 {
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(2)));
        let (survey, outcomes) = round(&mut cell, None);
        let view = survey.observation().zone.as_ref().unwrap();
        let read: Vec<bool> = (view.shards.iter())
            .map(|view| view.records.is_ok())
            .collect();
        assert_eq!(read, [true, false], "tick {tick}");
        assert!(read_lost(&survey, candidate), "tick {tick}");
        let shown = instance(candidate.get());
        let listing = view.listing(volume(1)).unwrap();
        assert!(listing.iter().any(|id| id == shown.as_str()), "tick {tick}");
        let steps = &survey.plan().steps;
        assert!(!steps.contains(&release), "tick {tick}: {steps:?}");
        assert!(!steps.contains(&detach), "tick {tick}: {steps:?}");
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left on tick {tick} of a survey that could not read the named shard: {outcomes:?}"
        );
        assert_eq!(detach_requests(&cell, 1, candidate), 1, "tick {tick}");
    }
    let (_, outcomes) = round(&mut cell, None);
    let sent = Some((Verdict::Advance, Some(Reclaim::DetachRequested)));
    assert_eq!(ran(&outcomes, detach), sent);
    assert_eq!(detach_requests(&cell, 1, candidate), 2);
    assert_eq!(slot(&cell, 1), Some(reserved));
    cell.clean();
}

#[test]
fn a_directory_that_leaves_the_shard_out_keeps_the_slot_while_a_listing_shows_the_gone_instance() {
    use super::super::actuate::relist;
    use super::super::directory::shard_entry;
    for (shown, refuted) in [(true, false), (false, false), (true, true)] {
        let row = format!("shown {shown}, refuted {refuted}");
        let (mut cell, candidate, reserved) = relisted_behind_the_gone_mark();
        let (detach, release) = (detach_of(candidate), release_of(reserved));
        if !shown {
            (cell.fixture.world).detach(volume(1), instance(candidate.get()));
        }
        if refuted {
            plant_shard(&cell, 2, |record| record.standby = Some(candidate));
        }
        relist(&mut cell, |shards| {
            shards.retain(|entry| entry.shard != shard(1))
        });
        let keeps = shown && !refuted;
        let (kept, verdict) = match keeps {
            true => (Some(reserved), Verdict::Wait(Reason::Moved)),
            false => (None, Verdict::Advance),
        };
        for tick in 0..3 * usize::from(keeps) + 1 {
            let (survey, outcomes) = round(&mut cell, None);
            let view = survey.observation().zone.as_ref().unwrap();
            assert_eq!(view.shards.len(), 1, "{row}, tick {tick}");
            assert_eq!(shows(&cell, candidate), shown, "{row}, tick {tick}");
            assert_eq!(
                (ran(&outcomes, release), slot(&cell, 1)),
                (Some((verdict, None)), kept),
                "{row}, tick {tick}"
            );
        }
        relist(&mut cell, |shards| shards.insert(0, shard_entry(1)));
        let (_, outcomes) = round(&mut cell, None);
        let sent = (Verdict::Advance, Some(Reclaim::DetachRequested));
        assert_eq!(ran(&outcomes, detach), keeps.then_some(sent), "{row}");
        let requests = 1 + usize::from(keeps);
        assert_eq!(detach_requests(&cell, 1, candidate), requests, "{row}");
        assert_eq!(shows(&cell, candidate), refuted, "{row}");
    }
}
