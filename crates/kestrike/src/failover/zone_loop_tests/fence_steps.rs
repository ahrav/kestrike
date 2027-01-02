//! The owner's fence steps of the zone loop, each asked of its own check: the listing a step reads in its own
//! call and the record it rereads are changed behind the survey the step acts on, so the plan and the survey's
//! listing pass and the step's check alone decides.
//!
//! Each case runs a cell whose owner is lost and whose standby nominates. A doc comment names the planted defect
//! its case fails under: one check of `zone_loop::reclaim` removed for the owner's entry.

use crate::failover::attachments::InstanceId;
use crate::failover::records::{ERA, EventKind, Host, VolumeId, VolumeRecord};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::reclaim::Sent;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_volume};
use super::directory::instance;
use super::takeover_fence::{
    FRESH_US, TICKS, detach_calls, fenced_cell, free_host, marked, nominated_tick, nomination, run,
};
use super::world::Event;

/// An instance ID that the cell's directory gives no host and that no entry of its volume records binds.
fn unrecorded() -> InstanceId {
    InstanceId::new("i-0123456789abcdef0").unwrap()
}

/// A cell with its owner lost, its standby, the active volume and the time of its last round.
struct Fence {
    cell: Cell,
    owner: Host,
    standby: Host,
    volume: VolumeId,
    at: u64,
}

impl Fence {
    /// Runs rounds under the standby's nomination until `reached` holds.
    fn until(reached: impl Fn(&Cell, Host) -> bool) -> Self {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let volume = cell.shard(1).active;
        cell.lose(owner.get());
        let seen = run(&mut cell, Some(standby), TICKS, |cell| reached(cell, owner));
        assert!(reached(&cell, owner), "not reached within {TICKS} rounds");
        let at = seen.last().unwrap().0;
        Self {
            cell,
            owner,
            standby,
            volume,
            at,
        }
    }

    /// The round in which the loop keeps the first clean listing of the owner's ended entry.
    fn kept() -> Self {
        Self::until(|cell, owner| {
            let entry = cell.volume(1).latest_entry(owner).map(|(seq, _)| seq);
            let volume = cell.shard(1).active;
            let shard = cell.shard(1).shard;
            entry.is_some_and(|seq| cell.zone.clean.contains_key(&(shard, volume, seq)))
        })
    }

    fn settle(&self) -> u64 {
        self.cell.bounds.config().detach_settle_us
    }

    fn survey(&mut self) -> Survey {
        let entry = nomination(&self.cell, FRESH_US);
        let standby = self.standby.get();
        self.cell.survey_of(|number| match number == standby {
            true => vec![entry],
            false => Vec::new(),
        })
    }

    fn round(&mut self) -> Vec<Outcome> {
        nominated_tick(&mut self.cell, self.standby, FRESH_US).1
    }

    /// The survey of the round one settle time behind the kept listing, whose release step writes the mark.
    /// Every release step of the owner before it waits `Settling` and writes none.
    fn mark_round(&mut self) -> Survey {
        let stamped = self.at + self.cell.bounds.config().tick_us;
        while self.cell.now_us < stamped + self.settle() {
            let outcomes = self.round();
            let waited = self.release(&outcomes);
            assert_eq!(waited, Some(Verdict::Wait(Reason::Settling)));
            assert!(!self.marked(), "a mark ahead of the second listing");
        }
        self.survey()
    }

    fn marked(&self) -> bool {
        marked(&self.cell.volume(1), self.owner)
    }

    /// The round, by its time, whose steps write the mark.
    fn marked_at(&mut self) -> u64 {
        let (standby, owner) = (self.standby, self.owner);
        let marked = |cell: &Cell| marked(&cell.volume(1), owner);
        let seen = run(&mut self.cell, Some(standby), TICKS, marked);
        assert!(self.marked(), "no mark within {TICKS} rounds");
        seen.last().unwrap().0
    }

    fn rows(&mut self) -> &mut Vec<String> {
        let volume = self.volume;
        let mut rows = self.cell.fixture.world.volumes.iter_mut();
        &mut rows.find(|row| row.volume == volume).unwrap().attachments
    }

    /// The owner's ended entry is rewritten to bind [`unrecorded`], as by a writer outside the loop.
    fn rebind(&self) {
        let (seq, _) = self.cell.volume(1).latest_entry(self.owner).unwrap();
        plant_volume(&self.cell, 1, |held| {
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = Some(unrecorded());
        });
    }

    /// The key of the loop's detach request times for the owner's instance on the active volume.
    fn detach_entry(&self) -> (VolumeId, InstanceId) {
        (self.volume, instance(self.owner.get()))
    }

    fn release(&self, outcomes: &[Outcome]) -> Option<Verdict> {
        let owner = self.owner;
        let own = |step: &Step| matches!(step, Step::ReleaseAttach { host, .. } if *host == owner);
        verdict(outcomes, own)
    }

    fn detach(&self, outcomes: &[Outcome]) -> Option<Verdict> {
        let owner = self.owner;
        verdict(
            outcomes,
            |step| matches!(step, Step::Detach { host, .. } if *host == owner),
        )
    }
}

fn verdict(outcomes: &[Outcome], wanted: impl Fn(&Step) -> bool) -> Option<Verdict> {
    let mut found = outcomes.iter().filter(|outcome| wanted(&outcome.step));
    found.next().map(|outcome| outcome.verdict)
}

fn detaches(step: &Step, owner: Host) -> bool {
    matches!(step, Step::Detach { host, .. } if *host == owner)
}

fn list_ended_peer(cell: &mut Cell, peer: Host) -> InstanceId {
    let bound = instance(peer.get());
    plant_volume(cell, 1, |held| {
        let seq = held.push(EventKind::Attach, peer, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(bound));
    });
    let volume = cell.shard(1).active;
    cell.fixture.world.attach(volume, bound);
    bound
}

fn script_listing_without(cell: &mut Cell, omitted: InstanceId) {
    let volume = cell.shard(1).active;
    let mut ids = cell.listed(1);
    ids.retain(|id| id != omitted.as_str());
    let answers = &mut cell.fixture.world.faults.answers;
    answers.insert(volume, [Ok(ids)].into());
}

fn nominated_round(
    cell: &mut Cell,
    standby: Host,
    omitted: Option<InstanceId>,
) -> (Survey, Vec<Outcome>) {
    let entry = nomination(cell, FRESH_US);
    let survey = cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    if let Some(omitted) = omitted {
        script_listing_without(cell, omitted);
    }
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    (survey, outcomes)
}

#[test]
fn an_owners_end_waits_each_round_whose_own_listing_omits_a_peer_the_survey_shows_and_ends_once_they_agree()
 {
    use super::takeover_fence::end_alarmed;
    for (rounds, detached) in [(1_u64, true), (6, false), (95, true)] {
        let row = format!("{rounds} rounds, detached {detached}");
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let volume = cell.shard(1).active;
        let third = free_host(&cell, &[]);
        let bound = list_ended_peer(&mut cell, third);
        let overdue = cell.bounds.fence_us() / cell.bounds.config().tick_us;
        assert_eq!(overdue, 90, "three settle times of 300 s in ticks of 10 s");
        let end = |step: &Step| matches!(step, Step::End { host, .. } if *host == owner);
        let seq = cell.volume(1).live(owner).unwrap();
        for round in 0..rounds {
            let before = cell.volume(1);
            let (survey, outcomes) = nominated_round(&mut cell, standby, Some(bound));
            let steps = &survey.plan().steps;
            let detach = steps.iter().position(|step| detaches(step, third));
            let planned = steps.iter().position(end);
            assert!(
                detach.is_some() && detach < planned,
                "{row}, round {round}: {steps:?}"
            );
            let unread = &cell.fixture.world.faults.answers[&volume];
            assert!(unread.is_empty(), "{row}, round {round}");
            assert_eq!(
                verdict(&outcomes, end),
                Some(Verdict::Wait(Reason::Moved)),
                "{row}, round {round}: {outcomes:?}"
            );
            assert_eq!(cell.volume(1), before, "{row}, round {round}");
            assert_eq!(cell.volume(1).live(owner), Some(seq));
            let alarmed = outcomes.iter().any(end_alarmed(owner, Reason::Fence));
            assert_eq!(alarmed, round >= overdue, "{row}, round {round}");
        }
        if detached {
            cell.fixture.world.detach(volume, bound);
        }
        let (_, outcomes) = nominated_round(&mut cell, standby, None);
        assert_eq!(
            verdict(&outcomes, end),
            Some(Verdict::Advance),
            "{row}: {outcomes:?}"
        );
        assert_eq!(cell.volume(1).live(owner), None, "{row}");
    }
}

#[test]
fn an_owners_end_that_waits_on_its_calls_listing_leaves_the_tick_s_one_write_to_the_next_shard_s_end()
 {
    use super::takeover_fence::nominating;
    let mut cell = Cell::with(8, 2, true, super::config::bounds());
    cell.fixture.waiting = true;
    let enrolled = |cell: &Cell| {
        (1..=2).all(|number| {
            let named = cell.shard(number).standby;
            named.is_some_and(|named| cell.volume(number).enrolled(named).is_some())
        })
    };
    cell.run_until(200, enrolled);
    let records = [cell.shard(1), cell.shard(2)];
    let owners = records.map(|record| record.owner);
    let standbys = records.map(|record| record.standby.unwrap());
    let roles = [owners[0], owners[1], standbys[0], standbys[1]];
    assert_ne!(owners[0], owners[1], "{roles:?}");
    let third = free_host(&cell, &[owners[1], standbys[1]]);
    let bound = list_ended_peer(&mut cell, third);
    let seq = cell.volume(1).live(owners[0]);
    assert!(seq.is_some(), "the first owner's attach is live");
    super::rejection::spent_writes(&mut cell, 1);
    let entries = [0, 1].map(|at| nominating(&records[at], FRESH_US));
    let survey = cell.survey_of(|number| {
        let named = [0, 1]
            .into_iter()
            .filter(|&at| standbys[at].get() == number);
        named.map(|at| entries[at]).collect()
    });
    script_listing_without(&mut cell, bound);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let end = |at: usize| {
        move |step: &Step| {
            matches!(step, Step::End { shard, host, .. }
                if *shard == records[at].shard && *host == owners[at])
        }
    };
    let verdicts = [0, 1].map(|at| verdict(&outcomes, end(at)));
    let expected = [Some(Verdict::Wait(Reason::Moved)), Some(Verdict::Advance)];
    assert_eq!(verdicts, expected, "{roles:?}: {outcomes:?}");
    assert_eq!(cell.volume(1).live(owners[0]), seq);
    assert_eq!(cell.volume(2).live(owners[1]), None);
}

/// A cell at the first survey that plans the owner's `Detach`, with that survey.
fn detach_planned() -> (Fence, Survey) {
    let mut fence = Fence::until(|cell, owner| cell.volume(1).live(owner).is_none());
    let owner = fence.owner;
    for _ in 0..TICKS {
        let survey = fence.survey();
        if (survey.plan().steps.iter()).any(|step| detaches(step, owner)) {
            return (fence, survey);
        }
        fence.cell.actuate(&survey);
        fence.cell.after_actuate();
    }
    panic!("no survey within {TICKS} rounds plans the owner's detach");
}

/// RELEASE-SETTLED for the owner's entry: the release step waits `Settling` from its kept listing on and writes
/// the mark in the round one settle time behind it. Planted defect `loop-release-kept-settle`: the step asks
/// the mark of the reconciler in each of those rounds.
#[test]
fn the_owners_release_step_waits_settling_until_one_settle_time_behind_its_kept_listing() {
    let mut fence = Fence::kept();
    let survey = fence.mark_round();
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.release(&outcomes), fence.marked()),
        (Some(Verdict::Advance), true)
    );
    fence.cell.clean();
}

/// ATTACH-OUTSIDE-DESIRED-STATE through the loop: an instance that no entry of the volume record binds, and that
/// the directory gives no host, is listed on the active volume behind the owner's detach request. While it is
/// listed the release step writes no mark and alarms `Foreign`, as the loss flip's fence does; the two listings
/// start again once it is gone, and the mark follows them.
#[test]
fn a_listed_instance_that_no_entry_binds_holds_the_owners_mark_back() {
    let mut fence = Fence::until(|cell, owner| detach_calls(cell, owner) > 0);
    let volume = fence.volume;
    fence.cell.fixture.world.attach(volume, unrecorded());
    let mut alarmed = false;
    for _ in 0..TICKS {
        let outcomes = fence.round();
        assert!(
            !fence.marked(),
            "a mark under a listing that shows an instance no entry binds"
        );
        alarmed = fence.release(&outcomes) == Some(Verdict::Alarm(Reason::Foreign));
        if alarmed {
            break;
        }
    }
    assert!(alarmed, "no alarm within {TICKS} rounds");
    fence.cell.fixture.world.detach(volume, unrecorded());
    let gone_at = fence.cell.now_us;
    let marked_at = fence.marked_at();
    assert!(
        marked_at >= gone_at + fence.settle(),
        "the mark at {marked_at}, the instance gone at {gone_at}"
    );
}

/// RELEASE-SETTLED: the step writes only behind a listing read in its own call that parses whole. Planted
/// defect `loop-release-fresh-unreadable`: the survey's listing and the kept one are clean, so the mark is
/// written beside the row.
#[test]
fn a_row_that_is_no_instance_id_in_the_release_steps_own_listing_writes_no_mark() {
    let mut fence = Fence::kept();
    let survey = fence.mark_round();
    fence.rows().push(String::new());
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.release(&outcomes), fence.marked()),
        (Some(Verdict::Wait(Reason::Unlisted)), false)
    );
}

/// RELEASE-SETTLED: a listing read in the step's own call that shows the instance waits `Moved`. Planted defect
/// `loop-release-fresh-listed`: the step keeps a new first listing and waits `Settling`.
#[test]
fn the_owners_instance_in_the_release_steps_own_listing_waits_moved() {
    let mut fence = Fence::kept();
    let survey = fence.mark_round();
    let (volume, owner) = (fence.volume, fence.owner);
    fence
        .cell
        .fixture
        .world
        .attach(volume, instance(owner.get()));
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.release(&outcomes), fence.marked()),
        (Some(Verdict::Wait(Reason::Moved)), false)
    );
}

/// The settle times of the release step are kept by the surveyed instance, so a witness whose entry binds another
/// waits `Moved`. Planted defect `loop-mark-bound`: the mark is written for the other instance behind listings
/// kept for the surveyed one.
#[test]
fn a_release_over_an_entry_that_binds_another_instance_since_the_survey_writes_no_mark() {
    let mut fence = Fence::kept();
    let survey = fence.mark_round();
    fence.rebind();
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.release(&outcomes), fence.marked()),
        (Some(Verdict::Wait(Reason::Moved)), false)
    );
}

/// RELEASE-SETTLED counts the last detach request of the entry's instance on the volume, whichever step sent
/// it: the loop's memory holds one that returned at the mark's round, as a loss flip's fence leaves it, and the
/// release step waits `Settling`. Planted defect `loop-release-detach-time`: the step counts the entry's own
/// request alone and writes the mark.
#[test]
fn a_detach_request_of_the_owners_instance_that_returned_this_round_writes_no_mark() {
    let mut fence = Fence::kept();
    let survey = fence.mark_round();
    let (entry, now_us) = (fence.detach_entry(), fence.cell.now_us);
    let sent = Sent {
        at_us: now_us,
        returned_us: Some(now_us),
        undated: false,
    };
    fence.cell.zone.detached.insert(entry, sent);
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.release(&outcomes), fence.marked()),
        (Some(Verdict::Wait(Reason::Settling)), false)
    );
}

/// REQUEST-RETURNED: a detach request of the entry's instance with no survey behind it has no return time, and
/// the release step waits `Settling`. Planted defect `loop-release-returned`: the step reads the request as
/// none and writes the mark.
#[test]
fn a_detach_request_of_the_owners_instance_with_no_survey_behind_it_writes_no_mark() {
    let mut fence = Fence::kept();
    let survey = fence.mark_round();
    let (entry, now_us) = (fence.detach_entry(), fence.cell.now_us);
    let sent = Sent {
        at_us: now_us,
        returned_us: None,
        undated: false,
    };
    fence.cell.zone.detached.insert(entry, sent);
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.release(&outcomes), fence.marked()),
        (Some(Verdict::Wait(Reason::Settling)), false)
    );
}

/// SIGHTING-RESETS in the step's own listing: the instance shows in the listing the release step reads one round
/// behind its kept listing and is gone again before the next survey, so no survey shows it. The two listings
/// start again behind the sighting. Planted defect `loop-saw-owner`: the kept listing stays and the mark comes
/// one settle time behind it.
#[test]
fn a_sighting_in_the_release_steps_own_listing_starts_the_owners_two_listings_again() {
    let mut fence = Fence::kept();
    let (volume, owner) = (fence.volume, instance(fence.owner.get()));
    let sighted_at = fence.cell.now_us;
    let survey = fence.survey();
    fence.cell.fixture.world.attach(volume, owner);
    let outcomes = fence.cell.actuate(&survey);
    fence.cell.after_actuate();
    fence.cell.fixture.world.detach(volume, owner);
    assert_eq!(fence.release(&outcomes), Some(Verdict::Wait(Reason::Moved)));
    let marked_at = fence.marked_at();
    assert!(
        marked_at >= sighted_at + fence.settle(),
        "the mark at {marked_at}, the sighting at {sighted_at}"
    );
}

/// The release step treats a listing failure or an invalid instance ID as an unread answer. The instance can still
/// be attached, so the owner restarts both listings.
#[test]
fn an_unread_answer_of_the_release_steps_own_listing_starts_the_owners_two_listings_again() {
    for fails in [true, false] {
        let mut fence = Fence::kept();
        let (volume, settle) = (fence.volume, fence.settle());
        let tick = fence.cell.bounds.config().tick_us;
        let unread_at = fence.cell.now_us;
        let survey = fence.survey();
        match fails {
            true => drop(fence.cell.fixture.world.faults.unlisted.insert(volume)),
            false => fence.rows().push(String::new()),
        }
        let outcomes = fence.cell.actuate(&survey);
        fence.cell.after_actuate();
        match fails {
            true => drop(fence.cell.fixture.world.faults.unlisted.remove(&volume)),
            false => drop(fence.rows().pop()),
        }
        assert_eq!(
            fence.release(&outcomes),
            Some(Verdict::Wait(Reason::Unlisted)),
            "fails {fails}"
        );
        let marked_at = fence.marked_at();
        assert!(
            marked_at >= unread_at + tick + settle,
            "fails {fails}: the mark at {marked_at}, the unread answer at {unread_at}"
        );
        fence.cell.clean();
    }
}

/// SIGHTING-RESETS in a survey: one survey's listing shows the instance one round behind the kept listing, and
/// the instance is gone again before the next. Planted defect `loop-forget-sighted-owner`: the kept listing
/// stays and the mark comes one settle time behind it.
#[test]
fn a_sighting_in_a_survey_starts_the_owners_two_listings_again() {
    let mut fence = Fence::kept();
    let (volume, owner) = (fence.volume, instance(fence.owner.get()));
    let sighted_at = fence.cell.now_us;
    fence.cell.fixture.world.attach(volume, owner);
    fence.survey();
    fence.cell.after_actuate();
    fence.cell.fixture.world.detach(volume, owner);
    let marked_at = fence.marked_at();
    assert!(
        marked_at >= sighted_at + fence.settle(),
        "the mark at {marked_at}, the sighting at {sighted_at}"
    );
}

/// DETACH-LISTED: a listing read in the detach step's own call that omits the instance and holds a row that is
/// no instance ID waits `Unlisted`. Planted defect `loop-detach-unreadable`: the step advances.
#[test]
fn a_row_that_is_no_instance_id_in_the_detach_steps_own_listing_waits_unlisted() {
    let (mut fence, survey) = detach_planned();
    let (volume, owner) = (fence.volume, fence.owner);
    fence
        .cell
        .fixture
        .world
        .detach(volume, instance(owner.get()));
    fence.rows().push(String::new());
    let outcomes = fence.cell.actuate(&survey);
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Wait(Reason::Unlisted)), 0)
    );
}

/// DETACH-LISTED: the detach goes to the surveyed entry's instance, so a witness whose entry binds another waits
/// `Moved`. Planted defect `loop-detach-surveyed`: the step asks the detach of the other instance, which the
/// listing shows.
#[test]
fn a_detach_over_an_entry_that_binds_another_instance_since_the_survey_asks_none() {
    let (mut fence, survey) = detach_planned();
    let volume = fence.volume;
    fence.rebind();
    fence.cell.fixture.world.attach(volume, unrecorded());
    let outcomes = fence.cell.actuate(&survey);
    let events = fence.cell.fixture.world.events();
    let asked = |event: &Event| matches!(*event, Event::Detach(_, at) if at == unrecorded());
    assert_eq!(
        (fence.detach(&outcomes), events.iter().any(asked)),
        (Some(Verdict::Wait(Reason::Moved)), false)
    );
}

/// END-BINDS at the owner's end: the owner's live entry binds no instance and an attach entry of the record
/// binds the instance the directory lists for the owner, so the end has no instance to bind. The plan gives no
/// `End` for such an entry; a step that is handed one alarms `Binding` and writes nothing. Planted defect
/// `loop-end-lookup-bound`: the step asks the end of the reconciler, whose write the record's successor rule
/// refuses, and waits `Moved`.
#[test]
fn an_owners_end_with_its_directory_instance_bound_by_another_entry_alarms_binding() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let seq = cell.volume(1).live(owner).unwrap();
    plant_volume(&cell, 1, |held| {
        for entry in &mut held.events {
            let attached = entry.kind == EventKind::Attach;
            match (entry.seq == seq, attached && entry.host == standby) {
                (true, _) => entry.instance = None,
                (_, true) => entry.instance = Some(instance(owner.get())),
                _ => {}
            }
        }
    });
    let mut survey = cell.survey();
    let end = Step::End {
        shard: cell.shard(1).shard,
        host: owner,
        fenced: true,
    };
    let plan = survey.edit().plan;
    (plan.steps, plan.refused) = (vec![end], Vec::new());
    let outcomes = cell.actuate(&survey);
    let ended = verdict(&outcomes, |step| *step == end);
    assert_eq!(
        (ended, cell.volume(1).live(owner)),
        (Some(Verdict::Alarm(Reason::Binding)), Some(seq))
    );
}

fn first_detach(fence: &mut Fence) {
    let (standby, owner) = (fence.standby, fence.owner);
    run(&mut fence.cell, Some(standby), TICKS, |cell| {
        detach_calls(cell, owner) > 0
    });
    assert_eq!(
        detach_calls(&fence.cell, owner),
        1,
        "the clean round asks the detach"
    );
}

/// An unbound instance that appears in the detach step's listing after the survey triggers `Alarm(Foreign)` and
/// blocks the owner's first detach until a clean round.
#[test]
fn an_instance_no_entry_binds_in_the_detach_steps_own_listing_holds_the_owners_first_detach() {
    let (mut fence, survey) = detach_planned();
    let (volume, owner) = (fence.volume, fence.owner);
    fence.cell.fixture.world.attach(volume, unrecorded());
    let outcomes = fence.cell.actuate(&survey);
    fence.cell.after_actuate();
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Alarm(Reason::Foreign)), 0)
    );
    fence.cell.fixture.world.detach(volume, unrecorded());
    first_detach(&mut fence);
}

/// An unbound instance in the survey's listing that detaches before the step's own read triggers
/// `Alarm(Foreign)` and blocks the owner's first detach until a clean round.
#[test]
fn an_instance_no_entry_binds_in_the_survey_s_listing_holds_the_owners_first_detach() {
    let (mut fence, _) = detach_planned();
    let (volume, owner) = (fence.volume, fence.owner);
    fence.cell.fixture.world.attach(volume, unrecorded());
    let survey = fence.survey();
    let planned = survey.plan().steps.iter();
    assert!(
        planned.clone().any(|step| detaches(step, owner)),
        "{survey:?}"
    );
    fence.cell.fixture.world.detach(volume, unrecorded());
    let outcomes = fence.cell.actuate(&survey);
    fence.cell.after_actuate();
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Alarm(Reason::Foreign)), 0)
    );
    first_detach(&mut fence);
}

/// An unbound instance in an earlier listing of the same call, read by another host's reclaim `Detach`, triggers
/// `Alarm(Foreign)` and blocks the owner's first detach until a clean round.
#[test]
fn an_instance_no_entry_binds_in_an_earlier_listing_of_the_call_holds_the_owners_first_detach() {
    let (mut fence, _) = detach_planned();
    let (volume, owner) = (fence.volume, fence.owner);
    let third = free_host(&fence.cell, &[]);
    let bound = instance(third.get());
    plant_volume(&fence.cell, 1, |held| {
        let seq = held.push(EventKind::Attach, third, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(bound));
    });
    fence.cell.fixture.world.attach(volume, bound);
    let survey = fence.survey();
    let plans = |host: Host| survey.plan().steps.iter().any(|step| detaches(step, host));
    assert!(plans(third) && plans(owner), "{:?}", survey.plan().steps);
    let own = instance(owner.get()).as_str().to_owned();
    let earlier = [own.as_str(), bound.as_str(), unrecorded().as_str()].map(str::to_owned);
    let scripted = [earlier.to_vec(), vec![own]];
    fence
        .cell
        .fixture
        .world
        .faults
        .listings
        .insert(volume, scripted.into());
    let outcomes = fence.cell.actuate(&survey);
    fence.cell.after_actuate();
    assert_eq!(
        detach_calls(&fence.cell, third),
        1,
        "the other host's detach"
    );
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Alarm(Reason::Foreign)), 0)
    );
    first_detach(&mut fence);
}

/// With a standing mark, the step requests the owner's repeat detach and raises `Alarm(Fence)` while the listing
/// holds an unbound instance.
#[test]
fn a_marked_owners_instance_listed_beside_an_instance_no_entry_binds_is_detached_again() {
    let mut fence = Fence::until(|cell, owner| marked(&cell.volume(1), owner));
    let (volume, owner) = (fence.volume, fence.owner);
    let calls = detach_calls(&fence.cell, owner);
    fence
        .cell
        .fixture
        .world
        .attach(volume, instance(owner.get()));
    fence.cell.fixture.world.attach(volume, unrecorded());
    let outcomes = fence.round();
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Alarm(Reason::Fence)), calls + 1)
    );
    assert!(fence.marked(), "the mark stands");
}

#[test]
fn an_owners_end_reads_the_newest_listing_an_earlier_step_of_the_call_read() {
    use crate::failover::attachments::Unlisted;
    for (case, shows, read) in [
        ("the standby listed", true, true),
        ("the standby gone", false, true),
        ("an unread answer", true, false),
    ] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let volume = cell.shard(1).active;
        let third = free_host(&cell, &[]);
        let bound = instance(third.get());
        plant_volume(&cell, 1, |held| {
            let seq = held.push(EventKind::Attach, third, ERA).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(bound));
        });
        cell.fixture.world.attach(volume, bound);
        let entry = nomination(&cell, FRESH_US);
        let mut survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        let end = |step: &Step| matches!(step, Step::End { host, .. } if *host == owner);
        let steps = &mut survey.edit().plan.steps;
        assert!(steps.iter().any(end), "{case}: {steps:?}");
        assert!(steps.iter().any(|step| detaches(step, third)), "{case}");
        steps.sort_by_key(end);
        let listed = [owner, standby, third].map(|host| instance(host.get()));
        let mut ids = listed.map(|id| id.as_str().to_owned()).to_vec();
        if !shows {
            ids.remove(1);
        }
        let answer = if read { Ok(ids) } else { Err(Unlisted) };
        let answers = &mut cell.fixture.world.faults.answers;
        answers.insert(volume, [answer].into());
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ended = verdict(&outcomes, end);
        let expected = match (shows, read) {
            (true, true) => Verdict::Advance,
            (false, _) => Verdict::Wait(Reason::Moved),
            (_, false) => Verdict::Wait(Reason::Unlisted),
        };
        assert_eq!(ended, Some(expected), "{case}");
        let live = cell.volume(1).live(owner).is_some();
        assert_eq!(live, !(shows && read), "{case}");
    }
}

#[test]
fn an_owners_end_binds_no_instance_that_an_earlier_step_of_the_call_read_under_another_hosts_gone_entry()
 {
    use super::takeover_fence::{attachments, end_alarmed, plant_gone};
    for relisted in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let volume = cell.shard(1).active;
        let third = free_host(&cell, &[]);
        let fourth = free_host(&cell, &[third]);
        let (own, bound) = (instance(owner.get()), instance(third.get()));
        plant_volume(&cell, 1, |held| {
            let seq = held.live(owner).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
            plant_gone(held, fourth, own);
            let seq = held.push(EventKind::Attach, third, ERA).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(bound));
        });
        attachments(&mut cell).retain(|id| id != own.as_str());
        cell.fixture.world.attach(volume, bound);
        let entry = nomination(&cell, FRESH_US);
        let mut survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        let end = |step: &Step| matches!(step, Step::End { host, .. } if *host == owner);
        let steps = &mut survey.edit().plan.steps;
        assert!(steps.iter().any(end), "{relisted}: {steps:?}");
        assert!(steps.iter().any(|step| detaches(step, third)), "{relisted}");
        steps.sort_by_key(end);
        let mut ids = vec![instance(standby.get()), bound];
        if relisted {
            ids.push(own);
        }
        let ids = ids.iter().map(|id| id.as_str().to_owned()).collect();
        let answers = &mut cell.fixture.world.faults.answers;
        answers.insert(volume, [Ok(ids)].into());
        let before = cell.volume(1);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let held = cell.volume(1);
        let (seq, entry) = held.latest(owner).unwrap();
        assert_eq!(detach_calls(&cell, owner), 0, "{relisted}");
        if relisted {
            let alarm = end_alarmed(owner, Reason::Binding);
            assert!(outcomes.iter().any(alarm), "{outcomes:?}");
            assert_eq!(held.event(seq), before.event(seq), "the End wrote nothing");
            assert_eq!(held.live(owner), Some(seq));
        } else {
            assert_eq!(verdict(&outcomes, end), Some(Verdict::Advance));
            assert_eq!((entry.kind, entry.instance), (EventKind::Ended, Some(own)));
        }
    }
}

#[test]
fn an_owners_end_binds_no_instance_that_any_listing_of_its_call_shows_under_another_hosts_gone_entry()
 {
    use super::takeover_fence::{attachments, plant_gone};
    for shown in [true, false] {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        let volume = cell.shard(1).active;
        let third = free_host(&cell, &[]);
        let fourth = free_host(&cell, &[third]);
        let fifth = free_host(&cell, &[third, fourth]);
        let own = instance(owner.get());
        let ended = [third, fifth];
        plant_volume(&cell, 1, |held| {
            let seq = held.live(owner).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
            plant_gone(held, fourth, own);
            for host in ended {
                let seq = held.push(EventKind::Attach, host, ERA).unwrap();
                let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
                let entry = entry.unwrap();
                (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(host.get())));
            }
        });
        attachments(&mut cell).retain(|id| id != own.as_str());
        for host in ended {
            cell.fixture.world.attach(volume, instance(host.get()));
        }
        let entry = nomination(&cell, FRESH_US);
        let mut survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        });
        let end = |step: &Step| matches!(step, Step::End { host, .. } if *host == owner);
        let steps = &mut survey.edit().plan.steps;
        assert!(steps.iter().any(end), "{shown}: {steps:?}");
        for host in ended {
            let planned = steps.iter().any(|step| detaches(step, host));
            assert!(planned, "{shown}: {steps:?}");
        }
        steps.sort_by_key(end);
        let later = cell.listed(1);
        let mut earlier = later.clone();
        if shown {
            earlier.push(own.as_str().to_owned());
        }
        let answers = &mut cell.fixture.world.faults.answers;
        answers.insert(volume, [Ok(earlier), Ok(later)].into());
        let before = cell.volume(1);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let unread = &cell.fixture.world.faults.answers[&volume];
        assert!(unread.is_empty(), "{shown}: two steps read the volume");
        let held = cell.volume(1);
        let (seq, entry) = held.latest(owner).unwrap();
        assert_eq!(detach_calls(&cell, owner), 0, "{shown}");
        if shown {
            assert_ne!(
                verdict(&outcomes, end),
                Some(Verdict::Advance),
                "{outcomes:?}"
            );
            assert_eq!(held.event(seq), before.event(seq), "the End wrote nothing");
            assert_eq!(held.live(owner), Some(seq));
        } else {
            assert_eq!(verdict(&outcomes, end), Some(Verdict::Advance));
            assert_eq!((entry.kind, entry.instance), (EventKind::Ended, Some(own)));
        }
    }
}

/// TAKEOVER-FENCE under a statement's hold. The owner's entry has ended with its pair recorded and the listing
/// shows its instance when the standby's report states that instance. The plan holds the owner's `Detach`
/// back, each round names it with `Alarm(Binding)` and sends no detach, and from the round one fence bound
/// behind the first held round the same round reads `Alarm(Fence)` on the step as well. Once the instance has
/// left the listing, the loop writes the owner's mark under the standing statement, with no detach sent. A plan
/// that holds the step with no deadline reads `Alarm(Binding)` alone on every round, and a loop that holds the
/// mark with the detach writes none.
#[test]
fn a_held_detach_of_the_ended_owner_reads_the_fence_alarm_from_its_bound_on() {
    use super::actuate::shard;
    let (mut fence, _) = detach_planned();
    let (owner, standby) = (fence.owner, fence.standby);
    (fence.cell.fixture.stated).insert(standby.get(), instance(owner.get()));
    let detach = Step::Detach {
        shard: shard(1),
        host: owner,
    };
    let held = [Verdict::Alarm(Reason::Binding)];
    let late = [
        Verdict::Alarm(Reason::Binding),
        Verdict::Alarm(Reason::Fence),
    ];
    let (first, bound) = (fence.cell.now_us, fence.cell.bounds.fence_us());
    let mut read = Vec::new();
    while fence.cell.now_us < first + bound + 10 * fence.cell.bounds.config().tick_us {
        let at = fence.cell.now_us;
        let outcomes = fence.round();
        let lines = outcomes.iter().filter(|outcome| outcome.step == detach);
        read.push((at, lines.map(|outcome| outcome.verdict).collect::<Vec<_>>()));
    }
    let due = read.iter().position(|(_, lines)| *lines == late);
    let due = due.expect("the fence alarm beside the hold");
    assert_eq!(read[due].0, first + bound);
    for (at, lines) in &read[..due] {
        assert_eq!(*lines, held, "at {at}");
    }
    for (at, lines) in &read[due..] {
        assert_eq!(*lines, late, "at {at}");
    }
    assert_eq!(detach_calls(&fence.cell, owner), 0);
    let volume = fence.volume;
    (fence.cell.fixture.world).detach(volume, instance(owner.get()));
    fence.marked_at();
    assert_eq!(detach_calls(&fence.cell, owner), 0);
}

/// Another loop's write of the active volume's record, `moves`, lands behind the volume's next attachment
/// listing: behind the survey that the cell's next actuation runs and ahead of each read of the record that
/// the listing's step makes behind its listing. The double runs the write once it has formed the listing's
/// answer.
fn move_record(cell: &mut Cell, moves: impl FnOnce(&mut VolumeRecord) + 'static) {
    use super::actuate::plant_stored;
    use super::world::ListingHook;
    let (store, volume) = (cell.store().clone(), cell.shard(1).active);
    let write = Box::new(move || plant_stored(&store, volume, moves));
    cell.fixture.world.faults.listed = Some(ListingHook(volume, write));
}

/// RECORD-AFTER-LISTING at the owner's detach. The survey's record holds a third host's ended entry, and no
/// listing of the survey shows the instance it binds. Behind the survey that instance attaches, and another loop
/// marks the entry gone while the owner's detach step lists the volume. The listing shows the instance beside
/// the owner's, and the record that stands behind the listing binds it no longer: the step alarms `Foreign` by
/// that record and sends nothing, in that round and in the next, until the reclaim has detached the instance.
/// Fails where the step judges its listing by the survey's record, or by a record that it read ahead of the
/// listing: the owner is then detached beside an attachment that no entry binds.
#[test]
fn a_record_that_moved_at_the_owners_detach_step_s_listing_judges_that_listing_and_holds_the_detach()
 {
    let (mut fence, _) = detach_planned();
    let (owner, volume) = (fence.owner, fence.volume);
    let third = free_host(&fence.cell, &[]);
    let bound = instance(third.get());
    plant_volume(&fence.cell, 1, |held| {
        let seq = held.push(EventKind::Attach, third, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(bound));
    });
    let survey = fence.survey();
    let steps = &survey.plan().steps;
    let shard = fence.cell.shard(1).shard;
    let own = steps.iter().position(|step| detaches(step, owner));
    let mut others = steps.iter().enumerate();
    let other = others.find(|(_, step)| step.shard() == shard && !detaches(step, owner));
    assert!(
        own.is_some() && other.is_none_or(|(other, _)| own < Some(other)),
        "{steps:?}"
    );
    fence.cell.fixture.world.attach(volume, bound);
    move_record(&mut fence.cell, move |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
        entry.unwrap().kind = EventKind::Gone;
    });
    let outcomes = fence.cell.actuate(&survey);
    fence.cell.after_actuate();
    assert!(
        fence.cell.fixture.world.faults.listed.is_none(),
        "no listing"
    );
    let calls = |cell: &Cell| [owner, third].map(|host| detach_calls(cell, host));
    assert_eq!(
        (fence.detach(&outcomes), calls(&fence.cell)),
        (Some(Verdict::Alarm(Reason::Foreign)), [0, 0]),
        "{outcomes:?}"
    );
    let outcomes = fence.round();
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Alarm(Reason::Foreign)), 0),
        "{outcomes:?}"
    );
    first_detach(&mut fence);
}

/// RECORD-AFTER-LISTING at a reclaim detach. The survey's record holds a third host's ended entry with no pair,
/// and the listing shows its instance. Another loop records that host's new attach of the same instance while
/// the detach step lists the volume, so the record that stands behind the listing holds another latest entry of
/// the host, a live one: the step waits `Moved` and sends nothing. Fails where the step takes its witness from
/// a record that it read ahead of the listing: the new attach is then detached.
///
/// The first row plants the new attach beside the ended entry that binds the same instance, a record that the
/// successor rule gives no writer. The second row has the history that the rule admits: the ended entry is
/// gone first, and the same write records the new attach, through a client that asks the rule.
#[test]
fn a_record_that_moved_at_a_reclaim_detach_step_s_listing_holds_the_detach() {
    for by_rule in [false, true] {
        let (mut cell, _) = fenced_cell();
        let third = free_host(&cell, &[]);
        let bound = list_ended_peer(&mut cell, third);
        let survey = cell.survey();
        let steps = &survey.plan().steps;
        assert!(steps.iter().any(|step| detaches(step, third)), "{steps:?}");
        let attaches = move |held: &mut VolumeRecord| {
            let seq = held.push(EventKind::Attach, third, ERA).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = Some(bound);
        };
        match by_rule {
            false => move_record(&mut cell, attaches),
            true => move_record_by_rule(&mut cell, move |held| {
                let ended = held.events.iter_mut().rfind(|entry| entry.host == third);
                ended.unwrap().kind = EventKind::Gone;
                attaches(held);
            }),
        }
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        assert!(cell.fixture.world.faults.listed.is_none(), "no listing");
        let waited = verdict(&outcomes, |step| detaches(step, third));
        assert_eq!(
            (waited, detach_calls(&cell, third)),
            (Some(Verdict::Wait(Reason::Moved)), 0),
            "{by_rule}: {outcomes:?}"
        );
        cell.tick();
        assert_eq!(detach_calls(&cell, third), 0, "{by_rule}: a live entry");
    }
}

/// RECORD-AFTER-LISTING judges other hosts' entries by the later record alone. Another loop records a fourth
/// host's attach, of an instance that no listing shows, while the owner's detach step lists the volume. The
/// owner's own entries and pair stand as the survey read them, and the later record binds every listed
/// instance: the detach goes out. Fails where the step holds its detach for any difference between the later
/// record and the survey's.
#[test]
fn a_record_whose_other_entry_moved_at_the_owners_detach_step_s_listing_sends_the_detach() {
    let (mut fence, survey) = detach_planned();
    let owner = fence.owner;
    let fourth = free_host(&fence.cell, &[]);
    move_record(&mut fence.cell, move |held| {
        let seq = held.push(EventKind::Attach, fourth, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = Some(instance(fourth.get()));
    });
    let before = fence.cell.volume(1);
    let outcomes = fence.cell.actuate(&survey);
    assert!(
        fence.cell.fixture.world.faults.listed.is_none(),
        "no listing"
    );
    assert_ne!(fence.cell.volume(1), before, "the record moved");
    assert_eq!(
        (fence.detach(&outcomes), detach_calls(&fence.cell, owner)),
        (Some(Verdict::Advance), 1),
        "{outcomes:?}"
    );
}

/// RECORD-AFTER-LISTING reads the witness behind the listing. The survey's record holds a third host's ended
/// entry with no pair, and the listing shows its instance. Another loop records a fourth host's live attach of
/// that same instance while the detach step lists the volume. The third host's own entries stand as the survey
/// read them, and the later record names the listed instance under the fourth host's live entry: the witness
/// refuses, and nothing is sent. Fails where the step compares its own entry and then takes its witness, or its
/// judgment of the listing, from the survey's record or from a read ahead of the listing.
///
/// The first row plants the fourth host's attach beside the third host's ended entry of the same instance, a
/// record that the successor rule gives no writer. The second row has the history that the rule admits: the
/// third host's entry is gone first, and the same write records the fourth host's attach, through a client
/// that asks the rule. There the third host's own entry has moved as well, and nothing is sent either.
#[test]
fn a_listed_instance_that_the_later_record_binds_to_another_host_s_live_entry_is_not_detached() {
    for by_rule in [false, true] {
        let (mut cell, _) = fenced_cell();
        let third = free_host(&cell, &[]);
        let fourth = free_host(&cell, &[third]);
        let bound = list_ended_peer(&mut cell, third);
        let survey = cell.survey();
        let steps = &survey.plan().steps;
        assert!(steps.iter().any(|step| detaches(step, third)), "{steps:?}");
        let own = |held: &VolumeRecord| -> Vec<_> {
            let events = held.events.iter().copied();
            events.filter(|event| event.host == third).collect()
        };
        let surveyed = own(&cell.volume(1));
        let attaches = move |held: &mut VolumeRecord| {
            let seq = held.push(EventKind::Attach, fourth, ERA).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = Some(bound);
        };
        match by_rule {
            false => move_record(&mut cell, attaches),
            true => move_record_by_rule(&mut cell, move |held| {
                let ended = held.events.iter_mut().rfind(|entry| entry.host == third);
                ended.unwrap().kind = EventKind::Gone;
                attaches(held);
            }),
        }
        let outcomes = cell.actuate(&survey);
        assert!(cell.fixture.world.faults.listed.is_none(), "no listing");
        assert_eq!(own(&cell.volume(1)) == surveyed, !by_rule, "{by_rule}");
        let waited = verdict(&outcomes, |step| detaches(step, third));
        assert_eq!(
            (waited, detach_calls(&cell, third)),
            (Some(Verdict::Wait(Reason::Moved)), 0),
            "{by_rule}: {outcomes:?}"
        );
    }
}

/// Another loop's write of the active volume's record through a client that asks the record's successor rule,
/// behind the volume's next attachment listing as [`move_record`]'s write lands. A write that the rule turns
/// down fails the case.
fn move_record_by_rule(cell: &mut Cell, moves: impl FnOnce(&mut VolumeRecord) + 'static) {
    use super::actuate::reconciler_client;
    use super::world::ListingHook;
    let (store, volume) = (cell.store().clone(), cell.shard(1).active);
    let write = Box::new(move || {
        let mut client = reconciler_client(&store);
        let read = client.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
        let mut next = read.value().clone();
        moves(&mut next);
        client.replace(&read, next).unwrap();
    });
    cell.fixture.world.faults.listed = Some(ListingHook(volume, write));
}

/// The reads of `volume`'s record between the detach request for `host`'s instance in `events` and the
/// attachment listing of the volume that stands nearest ahead of that request.
fn reads_behind_the_listing(events: &[Event], volume: VolumeId, host: Host) -> Option<usize> {
    let request = Event::Detach(volume, instance(host.get()));
    let sent = events.iter().position(|event| *event == request)?;
    let lists = |event: &Event| *event == Event::Attachments(volume);
    let listed = events[..sent].iter().rposition(lists)?;
    let read = Event::Read(Key::Volume(volume));
    let reads = events[listed..sent].iter().filter(|event| **event == read);
    Some(reads.count())
}

/// RECORD-AFTER-LISTING reads the record once. Between its listing and its request a detach step reads the
/// volume's record one time, the read of its witness, at the owner's fenced detach and at a reclaim detach;
/// the step table of the fleet's runs holds the same count for its scheduled cases. Fails where the step
/// reads the record behind its listing and its witness reads it again: the comparison with the survey and the
/// judgment of the listing then stand on an older read than the witness, and an entry that another loop marks
/// gone between the two is judged as it stood at the first.
#[test]
fn each_detach_reads_the_volume_s_record_once_between_its_listing_and_its_request() {
    let (mut fence, survey) = detach_planned();
    let (owner, volume) = (fence.owner, fence.volume);
    let from = fence.cell.fixture.world.events().len();
    fence.cell.actuate(&survey);
    let events = fence.cell.fixture.world.events();
    let reads = reads_behind_the_listing(&events[from..], volume, owner);
    assert_eq!(reads, Some(1), "the owner's detach");

    let (mut cell, _) = fenced_cell();
    let third = free_host(&cell, &[]);
    list_ended_peer(&mut cell, third);
    let volume = cell.shard(1).active;
    let survey = cell.survey();
    let from = cell.fixture.world.events().len();
    cell.actuate(&survey);
    let events = cell.fixture.world.events();
    let reads = reads_behind_the_listing(&events[from..], volume, third);
    assert_eq!(reads, Some(1), "a reclaim detach");
}

/// RECORD-AFTER-LISTING compares the host's own entries whole. The survey's record holds two entries of a third
/// host, an older gone one and its latest, ended with no pair, whose instance the listing shows. Another loop
/// drops the gone entry while the detach step lists the volume, through a client that asks the successor rule,
/// and nothing else changes: the latest entry, its instance and every other host's entry stand as the survey
/// read them, so the witness admits the detach. The host's own entries stand otherwise than the survey read
/// them all the same: the step waits `Moved` and sends nothing, and the next survey's plan sends the request.
/// Fails where the step compares the entry it detaches, or its witness's sequence number and instance, in the
/// place of the host's entries whole.
#[test]
fn an_older_gone_entry_of_the_same_host_that_leaves_the_record_holds_the_detach_for_a_survey() {
    let (mut cell, _) = fenced_cell();
    let third = free_host(&cell, &[]);
    let mut older = None;
    plant_volume(&cell, 1, |held| {
        let seq = held.push(EventKind::Attach, third, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().kind = EventKind::Gone;
        older = Some(seq);
    });
    let older = older.unwrap();
    list_ended_peer(&mut cell, third);
    let survey = cell.survey();
    let steps = &survey.plan().steps;
    assert!(steps.iter().any(|step| detaches(step, third)), "{steps:?}");
    let latest = cell
        .volume(1)
        .latest_entry(third)
        .map(|(seq, entry)| (seq, *entry));
    move_record_by_rule(&mut cell, move |held| {
        held.events.retain(|entry| entry.seq != older);
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert!(cell.fixture.world.faults.listed.is_none(), "no listing");
    let held = cell.volume(1);
    assert_eq!(held.event(older), None, "the gone entry left");
    let after = held.latest_entry(third).map(|(seq, entry)| (seq, *entry));
    assert_eq!(after, latest, "the latest entry stands");
    let waited = verdict(&outcomes, |step| detaches(step, third));
    assert_eq!(
        (waited, detach_calls(&cell, third)),
        (Some(Verdict::Wait(Reason::Moved)), 0),
        "{outcomes:?}"
    );
    let (_, outcomes) = cell.tick();
    let sent = verdict(&outcomes, |step| detaches(step, third));
    assert_eq!(
        (sent, detach_calls(&cell, third)),
        (Some(Verdict::Advance), 1),
        "{outcomes:?}"
    );
}
