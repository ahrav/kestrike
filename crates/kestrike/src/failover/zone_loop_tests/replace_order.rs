use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::reconcile::ReconcileError;
use crate::failover::records::{ERA, EventKind, Host};
use crate::failover::report::alarm_tests::controls::slot as at;
use crate::failover::report::status::{STEP_ERRORS, StepError};
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::sim::Arm;
use crate::storage::store::{Key, Outcome as Written, StoreError};

use super::super::super::actuate::{Cell, plant_volume, shard};
use super::super::super::directory::instance;
use super::super::super::observe::{in_use, volume};
use super::super::super::takeover_fence::{
    FRESH_US, detach_calls, free_host, marked, nominated_tick,
};
use super::super::super::takeover_set::attach;
use super::super::super::world::{DetachFault, ListingHook};
use super::super::{flipped, lost_zone, named, peer, receipt, warning};
use super::{
    Ahead, SETTLE_US, TICK_US, before_nth_read, flip_tick, latch_hold, parked_peer_flip,
    relisted_step_reads, shard_commits, takeover_marks, turn, verdict,
};

fn held_errors(cell: &Cell) -> u32 {
    cell.zone.telemetry.events.errors[at(STEP_ERRORS, StepError::Held)]
}

type Released = Rc<RefCell<Vec<Written>>>;

fn release_at_the_next_shard_write(cell: &Cell) -> Released {
    let (released, store) = (Released::default(), cell.store().clone());
    let seen = released.clone();
    let hook: Box<dyn FnOnce()> = Box::new(move || seen.borrow_mut().extend(store.release()));
    *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), hook));
    released
}

#[test]
fn a_hold_whose_write_back_loses_to_a_parked_flip_is_lost_by_name_and_leaves_the_shard_unbarred() {
    for (case, latched) in [("the step's latch", false), ("the barrier pass", true)] {
        let (mut cell, lost) = flip_tick();
        let parked = parked_peer_flip(cell.store().clone());
        assert_eq!(parked, Err(ReconcileError::Store(StoreError::Unknown)));
        match latched {
            true => latch_hold(cell.store().clone())(),
            false => cell.fixture.world.volume(volume(2), warning()),
        }
        let (released, counted) = (release_at_the_next_shard_write(&cell), held_errors(&cell));
        let step = turn(&mut cell);
        assert!(
            matches!(released.borrow()[..], [Written::Committed(_)]),
            "{case}: the parked flip commits ahead of the write-back"
        );
        assert!(flipped(&cell, &lost), "{case}");
        assert!(receipt(&cell, 1).unwrap().held, "{case}");
        let lost_hold = Verdict::Alarm(Reason::Step(ReconcileError::HoldLost));
        assert_eq!(verdict(&step), Some(lost_hold), "{case}");
        assert_eq!(held_errors(&cell), counted + 1, "{case}: counted once");
        assert!(
            cell.zone.hold_barred.is_empty(),
            "{case}: a lost hold marks the shard barred"
        );
        assert_ne!(verdict(&turn(&mut cell)), Some(lost_hold), "{case}");
    }
}

#[test]
fn a_hold_whose_write_back_loses_to_another_write_of_the_tenure_is_written_back_again() {
    for (case, latched) in [("the step's latch", false), ("the barrier pass", true)] {
        let (mut cell, lost) = flip_tick();
        match latched {
            true => latch_hold(cell.store().clone())(),
            false => cell.fixture.world.volume(volume(2), warning()),
        }
        let store = cell.store().clone();
        let bump: Box<dyn FnOnce()> = Box::new(move || super::bumped(&store));
        *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), bump));
        let before = shard_commits(&cell);
        let step = turn(&mut cell);
        assert!(cell.hook.borrow().is_none(), "{case}: the hook ran");
        assert_eq!(
            shard_commits(&cell),
            before + 2,
            "{case}: the bump and the hold's own write-back"
        );
        assert!(cell.zone.hold_barred.contains_key(&shard(1)), "{case}");
        let lost_hold = Verdict::Alarm(Reason::Step(ReconcileError::HoldLost));
        assert_ne!(verdict(&step), Some(lost_hold), "{case}");
        assert!(!flipped(&cell, &lost), "{case}");
    }
}

fn commit_counts(cell: &Cell, lost: &super::super::Lost) -> [usize; 4] {
    let spare = receipt(cell, 1).and_then(|held| held.phase.volume());
    let keys = [
        Key::Shard(shard(1)),
        Key::Replacement(shard(1)),
        Key::Volume(lost.active),
        Key::Volume(spare.unwrap()),
    ];
    keys.map(|key| cell.store().0.borrow().commit_count(&key))
}

#[test]
fn a_flip_whose_witness_read_the_takeover_s_mark_refuses_ahead_of_every_write() {
    let (cell, lost) = flip_tick();
    takeover_marks(&cell, &lost);
    let before = commit_counts(&cell, &lost);
    let refused = parked_peer_flip(cell.store().clone());
    assert_eq!(refused, Err(ReconcileError::Conflict));
    assert_eq!(commit_counts(&cell, &lost), before);
    assert!(
        cell.store().0.borrow().parked().is_empty(),
        "no parked flip"
    );
}

#[test]
fn a_marked_active_volume_alarms_fence_ahead_of_each_wait_on_the_spare_and_its_host() {
    for (ahead, waits) in [
        (Ahead::Unhealthy, Reason::Unhealthy),
        (Ahead::Unlisted, Reason::Unlisted),
        (Ahead::Attacher, Reason::Attacher),
        (Ahead::Unconfirmed, Reason::Unconfirmed),
    ] {
        for marks in [false, true] {
            let (mut cell, lost) = lost_zone();
            named(&mut cell);
            let spare = cell.shard(1).spare.unwrap();
            let owner = instance(lost.owner.get());
            cell.fixture.world.detach(lost.active, owner);
            match ahead {
                Ahead::Unconfirmed => cell.fixture.world.volume(lost.active, in_use()),
                _ => ahead.hold(&mut cell, &lost, spare),
            }
            if marks {
                takeover_marks(&cell, &lost);
            }
            let step = turn(&mut cell);
            let expected = match marks {
                true => Verdict::Alarm(Reason::Fence),
                false => Verdict::Wait(waits),
            };
            assert_eq!(verdict(&step), Some(expected), "{ahead:?} {marks}");
            assert_eq!(step.detaches, [], "{ahead:?} {marks}");
        }
    }
}

fn lists_the_pair(cell: &Cell, lost: &super::super::Lost) -> bool {
    let standby = lost.standby.unwrap();
    let held = super::attached(cell, lost.active);
    [lost.owner, standby]
        .iter()
        .all(|host| held.contains(&instance(host.get())))
}

#[test]
fn a_mark_that_lands_between_two_detaches_of_a_batch_stops_the_rest() {
    let first_batch = || {
        let (mut cell, lost) = lost_zone();
        named(&mut cell);
        assert!(lists_the_pair(&cell, &lost), "the owner and the standby");
        (cell, lost)
    };
    let (mut cell, _) = first_batch();
    assert_eq!(turn(&mut cell).detaches.len(), 2, "the batch holds both");
    let (mut cell, lost) = first_batch();
    let store = cell.store().clone();
    let (active, owner) = (lost.active, lost.owner);
    let mark: Box<dyn FnOnce()> = Box::new(move || super::mark_owner(&store, active, owner));
    cell.fixture.world.faults.detached = Some(ListingHook(active, mark));
    let step = turn(&mut cell);
    assert!(cell.fixture.world.faults.detached.is_none(), "the hook ran");
    assert_eq!(step.detaches.len(), 1, "{:?}", step.detaches);
    let owned = (active, instance(owner.get()));
    for _ in 0..4 {
        let later = turn(&mut cell);
        let own = later.detaches.iter().all(|sent| *sent == owned);
        assert!(own, "{} {:?}", later.at, later.detaches);
        let fence = Some(Verdict::Alarm(Reason::Fence));
        assert_eq!(verdict(&later), fence, "{}", later.at);
        assert!(!flipped(&cell, &lost), "{}", later.at);
    }
}

fn stall(cell: &Cell, by_us: u64) -> Box<dyn FnOnce()> {
    let clock = cell.fixture.world.clock.clone();
    Box::new(move || clock.set(clock.get().map(|now| now + by_us)))
}

fn behind_the_recheck(cell: &Cell, then: Box<dyn FnOnce()>) {
    let key = Key::Replacement(shard(1));
    let reads = relisted_step_reads(|_| key);
    assert!(reads >= 1, "the step reads the receipt");
    before_nth_read(&cell.faults, key, reads - 1, then);
}

#[test]
fn a_step_a_tick_past_its_barrier_sends_no_detach_and_the_next_step_bars_first() {
    for (case, by_us, sends) in [
        ("a microsecond short of a tick", TICK_US - 1, true),
        ("a tick", TICK_US, false),
        (
            "a tick and two settle times",
            TICK_US + 2 * SETTLE_US,
            false,
        ),
    ] {
        let (mut cell, lost) = flip_tick();
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        let stalled = stall(&cell, by_us);
        behind_the_recheck(&cell, stalled);
        let step = turn(&mut cell);
        assert!(cell.faults.borrow().before.is_none(), "{case}: the stall");
        if sends {
            assert_eq!(step.detaches, [(lost.active, owner)], "{case}");
            continue;
        }
        assert_eq!(step.detaches, [], "{case}");
        let late = Some(Verdict::Wait(Reason::Overrun));
        assert_eq!(verdict(&step), late, "{case}");
        let before = shard_commits(&cell);
        let again = turn(&mut cell);
        assert_eq!(shard_commits(&cell), before + 1, "{case}: a new barrier");
        assert_eq!(again.detaches, [(lost.active, owner)], "{case}");
    }
}

#[test]
fn a_stall_between_two_detaches_of_a_batch_stops_the_rest() {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    assert!(lists_the_pair(&cell, &lost), "the owner and the standby");
    let stalled = ListingHook(lost.active, stall(&cell, TICK_US));
    cell.fixture.world.faults.detached = Some(stalled);
    let step = turn(&mut cell);
    assert_eq!(step.detaches.len(), 1, "{:?}", step.detaches);
    let settled = step.at + SETTLE_US;
    while cell.now_us < settled && super::attached(&cell, lost.active).len() == 1 {
        turn(&mut cell);
    }
    assert_eq!(
        super::attached(&cell, lost.active),
        [],
        "a later step sends it"
    );
}

#[test]
fn a_step_whose_clock_fails_to_read_sends_no_detach() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let clock = cell.fixture.world.clock.clone();
    let reading = clock.take();
    let step = turn(&mut cell);
    assert_eq!(step.detaches, []);
    assert_eq!(verdict(&step), Some(Verdict::Wait(Reason::Overrun)));
    clock.set(reading);
    assert_eq!(turn(&mut cell).detaches, [(lost.active, owner)]);
}

#[test]
fn a_step_that_stalls_across_a_peer_s_parked_flip_sends_no_detach_behind_its_commit() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let (stalled, store) = (stall(&cell, TICK_US + 2 * SETTLE_US), cell.store().clone());
    let released = Released::default();
    let seen = released.clone();
    let raced: Box<dyn FnOnce()> = Box::new(move || {
        stalled();
        let parked = parked_peer_flip(store.clone());
        assert_eq!(parked, Err(ReconcileError::Store(StoreError::Unknown)));
        seen.borrow_mut().extend(store.release());
    });
    let key = Key::Volume(lost.active);
    let reads = relisted_step_reads(|_| key);
    before_nth_read(&cell.faults, key, reads - 1, raced);
    let step = turn(&mut cell);
    assert!(matches!(released.borrow()[..], [Written::Committed(_)]));
    assert!(flipped(&cell, &lost), "the peer's flip stands");
    assert_eq!(step.detaches, [], "a detach behind the flip's commit");
}

struct Marking {
    cell: Cell,
    lost: super::super::Lost,
    spare: crate::failover::records::VolumeId,
}

fn mark_due() -> Marking {
    let (mut cell, lost) = lost_zone();
    let (owner, standby) = (lost.owner, lost.standby.unwrap());
    let mut kept = None;
    for _ in 0..200 {
        let made = receipt(&cell, 1).and_then(|held| held.phase.volume());
        if let Some(made) = made {
            cell.fixture.world.volume(made, warning());
        }
        let settled = kept.is_some_and(|first| cell.now_us >= first + TICK_US + SETTLE_US);
        if let Some(spare) = made.filter(|_| settled) {
            assert_eq!(cell.shard(1).spare, None);
            assert!(cell.volume(1).live(owner).is_none(), "the owner's End");
            return Marking { cell, lost, spare };
        }
        let at = cell.now_us;
        nominated_tick(&mut cell, standby, FRESH_US);
        let mut listings = cell.zone.clean.keys();
        match listings.any(|listing| listing.1 == lost.active) {
            true => kept.get_or_insert(at),
            false => continue,
        };
    }
    panic!("no tick whose survey plans the mark");
}

fn name_spare(cell: &mut Cell, spare: crate::failover::records::VolumeId, host: Host) {
    let mut other = peer(cell);
    let attached = other.record_attach(spare, host, ERA).unwrap();
    let target = Target::of(&cell.shard(1));
    other.add_spare(shard(1), target, &attached).unwrap();
    let world = &mut cell.fixture.world;
    world.volume(spare, in_use());
    world.attach(spare, instance(host.get()));
}

fn nominated_survey(cell: &mut Cell, standby: Host) -> crate::failover::zone_loop::plan::Survey {
    let entry = super::super::super::takeover_fence::nomination(cell, FRESH_US);
    cell.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    })
}

#[test]
fn a_mark_planned_ahead_of_the_spare_s_naming_commits_nothing_behind_it() {
    for named_between in [false, true] {
        let Marking {
            mut cell,
            lost,
            spare,
        } = mark_due();
        let (owner, standby) = (lost.owner, lost.standby.unwrap());
        let survey = nominated_survey(&mut cell, standby);
        let planned =
            |step: &Step| matches!(step, Step::ReleaseAttach { host, .. } if *host == owner);
        assert!(survey.plan().steps.iter().any(planned), "{named_between}");
        if named_between {
            name_spare(&mut cell, spare, owner);
        }
        let before = commit_counts(&cell, &lost);
        cell.actuate(&survey);
        cell.after_actuate();
        assert_eq!(marked(&cell.volume(1), owner), !named_between);
        if named_between {
            assert_eq!(commit_counts(&cell, &lost)[2], before[2]);
            super::turns_to_flip(&mut cell, &lost);
            super::flipped_once(&cell, &lost);
        }
    }
}

fn fence_lines(outcomes: &[Outcome], owner: Host) -> Vec<(Step, Verdict)> {
    let of = |outcome: &&Outcome| match outcome.step {
        Step::End { host, .. } | Step::ReleaseAttach { host, .. } => host == owner,
        _ => false,
    };
    let lines = outcomes.iter().filter(of);
    lines.map(|line| (line.step, line.verdict)).collect()
}

#[test]
fn a_hold_over_the_named_spare_keeps_the_owner_s_end_deferred_under_the_fence_alarm_until_its_release()
 {
    use crate::failover::reconcile::OperatorRelease;
    let writer_held = crate::failover::loss::WriterHeld::set();
    for detached in [false, true] {
        let (mut cell, lost) = lost_zone();
        let (owner, standby) = (lost.owner, lost.standby.unwrap());
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        named(&mut cell);
        if detached {
            assert_eq!(turn(&mut cell).detaches.len(), 3);
        }
        latch_hold(cell.store().clone())();
        let bound = cell.now_us + 3 * SETTLE_US;
        let end = |host| Step::End {
            shard: shard(1),
            host,
            fenced: true,
        };
        let correlated = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
        while cell.now_us < bound + 4 * TICK_US {
            let at = cell.now_us;
            let (survey, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            let rows = &survey.plan().shards;
            let row = rows.iter().find(|row| row.shard == shard(1)).unwrap();
            assert_eq!((row.state, row.blocker), correlated, "{detached} {at}");
            let held = cell.volume(1);
            assert!(held.live(owner).is_some(), "{detached} {at}");
            for ended in [standby, third] {
                assert_eq!(held.live(ended).is_none(), detached, "{at}");
            }
            for host in [owner, third].into_iter().filter(|_| !detached) {
                let line = (end(host), Verdict::Alarm(Reason::Fence));
                let expected = Vec::from_iter((at >= bound).then_some(line));
                assert_eq!(fence_lines(&outcomes, host), expected, "{at}");
            }
            if detached {
                assert_eq!(fence_lines(&outcomes, owner), [], "{at}");
            }
        }
        let request = receipt(&cell, 1).unwrap().request;
        let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
        assert!(released.unwrap().value().released, "{detached}");
        super::turns_to_flip(&mut cell, &lost);
        super::flipped_once(&cell, &lost);
    }
    drop(writer_held);
}

#[test]
fn a_hold_over_a_loss_fence_past_its_bound_with_no_detach_gives_the_owner_s_end_back() {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let (owner, standby) = (lost.owner, lost.standby.unwrap());
    cell.fixture.world.volume(lost.active, in_use());
    turn(&mut cell);
    let from = cell.zone.fence_from(shard(1)).expect("the loss fence");
    latch_hold(cell.store().clone())();
    let mut ended = None;
    while ended.is_none() && cell.now_us < from + 4 * SETTLE_US {
        let at = cell.now_us;
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let advanced = super::super::super::takeover_fence::advanced_end(owner);
        ended = outcomes.iter().any(advanced).then_some(at);
    }
    assert_eq!(ended, Some(from + 3 * SETTLE_US));
    assert!(cell.volume(1).live(owner).is_none());
}

fn peer_mark_in_flight(cell: &Cell, (owner, standby): (Host, Host)) {
    use crate::failover::reconcile::{Listing, ReconcileError, Settle, StandbyGate};
    use crate::storage::store::StoreError;
    use crate::storage::store::sim::Arm;
    let gate = StandbyGate::qualified();
    let target = crate::failover::retire::Target::of(&cell.shard(1));
    let peers = cell.fixture.directory().peers();
    let mut other = peer(cell);
    let witness = other.deposition(&gate, shard(1), target, standby, owner, &peers, &[]);
    let rows = cell.listed(1);
    let listings = [1, 2].map(|at| Listing {
        at,
        instances: &rows,
    });
    let timing = Settle {
        requested: 0,
        settle: 1,
    };
    for arm in [Arm::Pass, Arm::Pass, Arm::Hold] {
        cell.store().schedule(arm);
    }
    let newest = || Ok(rows.clone());
    let sent = other.mark_deposed(
        &gate,
        &witness.unwrap(),
        &peers,
        &listings,
        &[],
        timing,
        newest,
    );
    assert_eq!(sent, Err(ReconcileError::Store(StoreError::Unknown)));
}

fn parked_mark() -> (
    Cell,
    super::super::Lost,
    crate::failover::zone_loop::plan::Survey,
) {
    let Marking {
        mut cell,
        lost,
        spare,
    } = mark_due();
    let standby = lost.standby.unwrap();
    peer_mark_in_flight(&cell, (lost.owner, standby));
    assert_eq!(cell.store().0.borrow().parked().len(), 1, "the mark");
    name_spare(&mut cell, spare, lost.owner);
    for _ in 0..8 {
        let due = super::attached(&cell, lost.active);
        assert_eq!(due, [instance(standby.get())]);
        let fenced = cell.zone.fence_witness(shard(1), None).is_some();
        if fenced {
            break;
        }
        let survey = nominated_survey(&mut cell, standby);
        let ready = cell.zone.volumes.health(spare, cell.zone.ticks);
        if ready == Some(crate::failover::loss::Health::Available) {
            return (cell, lost, survey);
        }
        cell.actuate(&survey);
        cell.after_actuate();
    }
    panic!("no survey whose step reaches the loss fence");
}

#[test]
fn a_mark_parked_ahead_of_the_naming_that_lands_behind_the_loss_barrier_stops_the_first_detach() {
    let receipt_key = Key::Replacement(shard(1));
    let detaches = |cell: &Cell, from: usize| {
        let events = cell.fixture.world.events();
        let sent = |event: &&super::Event| matches!(event, super::Event::Detach(..));
        events[from..].iter().filter(sent).count()
    };
    let (mut cell, _, survey) = parked_mark();
    let count = Rc::new(std::cell::Cell::new(0));
    super::count_reads(&cell.faults, receipt_key, count.clone());
    let from = cell.fixture.world.events().len();
    cell.actuate(&survey);
    cell.faults.borrow_mut().before = None;
    assert_eq!(detaches(&cell, from), 1, "the control detaches the standby");
    let (mut cell, lost, survey) = parked_mark();
    let released = Released::default();
    let (seen, store) = (released.clone(), cell.store().clone());
    let land: Box<dyn FnOnce()> = Box::new(move || seen.borrow_mut().extend(store.release()));
    before_nth_read(&cell.faults, receipt_key, count.get() - 2, land);
    let from = cell.fixture.world.events().len();
    cell.actuate(&survey);
    cell.after_actuate();
    assert!(matches!(released.borrow()[..], [Written::Committed(_)]));
    assert!(marked(&cell.volume(1), lost.owner), "the mark landed");
    assert_eq!(detaches(&cell, from), 0, "a detach behind the mark");
    for _ in 0..4 {
        let later = turn(&mut cell);
        assert_eq!(later.detaches, [], "{}", later.at);
        assert_eq!(verdict(&later), Some(Verdict::Alarm(Reason::Fence)));
    }
}

#[test]
fn a_held_mark_writer_admits_a_mark_only_over_the_same_attempt_s_same_mark() {
    use crate::failover::loss::{FenceMark, Receipt, WriterHeld};
    use crate::failover::records::{CodecError, SuccessorRule};
    use crate::storage::store::Tracked;
    let (cell, lost) = flip_tick();
    let mark = |streak| {
        Some(FenceMark {
            volume: lost.active,
            streak,
            origin_us: 1,
        })
    };
    let stored = Receipt {
        fence: mark(3),
        ..receipt(&cell, 1).unwrap()
    };
    let moved = Receipt {
        attempt: stored.attempt + 1,
        ..stored.clone()
    };
    let changed = Receipt {
        fence: mark(4),
        ..stored.clone()
    };
    let cleared = Receipt {
        fence: None,
        ..stored.clone()
    };
    let refused = Err(SuccessorRule::State);
    let writer_held = WriterHeld::set();
    let admitted = [&stored, &moved, &changed, &cleared].map(|next| next.admits(&stored));
    let mut creator = super::reconciler_client(&crate::storage::store::sim::Shared::new());
    creator.admit_single_reach_creates();
    let made = creator.create(Key::Replacement(shard(1)), stored.clone());
    drop(writer_held);
    assert_eq!(admitted, [Ok(()), refused, refused, Ok(())]);
    assert_eq!(moved.admits(&stored), Ok(()), "a writer that writes marks");
    assert_eq!(
        made.map(drop),
        Err(StoreError::Codec(CodecError::Version)),
        "a client that admits single-reach creates"
    );
}

#[test]
fn a_spare_whose_first_event_is_no_attach_of_its_host_is_no_lost_host_s_spare() {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    let attempt = receipt(&cell, 1).unwrap().attempt;
    let host = cell.shard(1).spare.unwrap().1;
    let gone = (1..=cell.fixture.hosts).filter_map(Host::new);
    let gone = gone
        .into_iter()
        .find(|&other| other != host && other != lost.owner && Some(other) != lost.standby);
    let gone = gone.expect("a host with no role on shard 1");
    super::super::super::actuate::plant_record(&cell, spare, |held| {
        held.push(EventKind::Detach, gone, ERA).unwrap();
        held.events.reverse();
        let (first, second) = (held.events[0].seq, held.events[1].seq);
        (held.events[0].seq, held.events[1].seq) = (second, first);
        assert_eq!(held.events[0].host, gone);
    });
    cell.lose(gone.get());
    for _ in 0..12 {
        turn(&mut cell);
        assert_eq!(receipt(&cell, 1).unwrap().attempt, attempt);
        assert_eq!(cell.shard(1).spare, Some((spare, host)));
    }
}

#[test]
fn a_spare_a_peer_rejected_behind_the_survey_keeps_its_attempt_under_a_lost_host() {
    use crate::failover::attachments::Mismatch;
    use crate::failover::records::VolumeState;
    use crate::failover::retire::{Retirement, Role, Trigger};
    use crate::failover::zone_loop::replace::Replaced;
    for rejected in [false, true] {
        let (mut cell, _) = lost_zone();
        let spare = named(&mut cell);
        let host = cell.shard(1).spare.unwrap().1;
        let before = receipt(&cell, 1).unwrap();
        cell.lose(host.get());
        let mut survey = cell.survey();
        for _ in 0..12 {
            let view = survey.observation().zone.as_ref().unwrap();
            if crate::failover::zone_loop::actuate::lost(view, host) {
                break;
            }
            cell.actuate(&survey);
            cell.after_actuate();
            survey = cell.survey();
        }
        assert_eq!(receipt(&cell, 1).unwrap().attempt, before.attempt);
        if rejected {
            let trigger = Trigger::Attachment(Mismatch::Duplicate);
            let target = Target::of(&cell.shard(1));
            let request = Retirement::new(shard(1), spare, Role::Spare, target, trigger).unwrap();
            peer(&cell).retire_spare(shard(1), &request).unwrap();
            let state = super::super::record_of(&cell, spare).state;
            assert_eq!(state, VolumeState::Retired);
        }
        let outcomes = cell.actuate(&survey);
        let step = super::replace_of(&outcomes, 1).unwrap();
        let attempt = receipt(&cell, 1).unwrap().attempt;
        if rejected {
            assert_eq!(
                attempt, before.attempt,
                "a rejection waits for the operator"
            );
            assert_eq!(step.verdict, Verdict::Wait(Reason::Moved));
        } else {
            assert_eq!(attempt, before.attempt + 1);
            assert_eq!(step.replaced, Some(Replaced::Abandoned));
        }
    }
}

fn stored_mark(cell: &Cell, active: crate::failover::records::VolumeId) {
    use crate::failover::loss::FenceMark;
    use crate::failover::reconcile::StandbyGate;
    let record = cell.shard(1);
    let gate = StandbyGate::qualified();
    let mut other = peer(cell);
    let (target, spare) = (Target::of(&record), record.spare.unwrap());
    let witness = other.displacement(&gate, record.shard, target, spare, &[], &[]);
    let mark = FenceMark {
        volume: active,
        streak: 1,
        origin_us: cell.now_us,
    };
    (other.bar_marked(&gate, &witness.unwrap(), Some(mark))).unwrap();
}

#[test]
fn a_peer_s_mark_beside_this_loop_s_unsent_fence_alarms_fence_at_once() {
    for marks in [false, true] {
        let (mut cell, lost) = lost_zone();
        named(&mut cell);
        cell.fixture.world.volume(lost.active, in_use());
        let first = turn(&mut cell);
        assert_eq!(verdict(&first), Some(Verdict::Wait(Reason::Unconfirmed)));
        assert!(cell.zone.fence_from(shard(1)).is_some(), "the loop's fence");
        if marks {
            stored_mark(&cell, lost.active);
        }
        let expected = match marks {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Unconfirmed),
        };
        let waited = turn(&mut cell);
        assert_eq!(verdict(&waited), Some(expected), "{marks}");
        assert_eq!(waited.detaches, [], "{marks}");
    }
}

#[test]
fn a_due_hold_latches_behind_a_step_of_its_shard_that_stops_on_every_tick() {
    let (mut cell, lost) = lost_zone();
    let standby = lost.standby.unwrap();
    while receipt(&cell, 1).is_none() {
        turn(&mut cell);
    }
    let stray = instance(9);
    cell.fixture.world.attach(lost.active, stray);
    let row = |outcomes: &[Outcome]| super::replace_of(outcomes, 1).map(|step| step.verdict);
    let foreign = |outcomes: &[Outcome]| {
        let lines = fence_lines(outcomes, lost.owner);
        lines
            .iter()
            .any(|line| line.1 == Verdict::Alarm(Reason::Foreign))
    };
    for _ in 0..3 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert!(foreign(&outcomes), "the End stops: {outcomes:?}");
        assert_eq!(row(&outcomes), Some(Verdict::Wait(Reason::Moved)));
    }
    assert!(!receipt(&cell, 1).unwrap().held);
    cell.fixture.world.volume(volume(2), warning());
    let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
    assert!(foreign(&outcomes), "{outcomes:?}");
    assert_eq!(row(&outcomes), Some(Verdict::Wait(Reason::Held)));
    assert!(receipt(&cell, 1).unwrap().held, "the hold latches");
}

#[test]
fn a_due_hold_latches_behind_a_displaced_host_s_detach_that_alarms_fence_on_every_tick() {
    let (mut cell, lost) = lost_zone();
    let standby = lost.standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    let lingers = vec![DetachFault::Lingers; 64];
    cell.fixture.world.faults.detach.extend(lingers);
    let detach = Step::Detach {
        shard: shard(1),
        host: third,
    };
    let overdue = |outcomes: &[Outcome]| {
        let fence = Verdict::Alarm(Reason::Fence);
        let mut lines = outcomes.iter();
        lines.any(|line| line.step == detach && line.verdict == fence)
    };
    let tick = |cell: &mut Cell| {
        if let Some(made) = receipt(cell, 1).and_then(|held| held.phase.volume()) {
            cell.fixture.world.volume(made, warning());
        }
        if detach_calls(cell, lost.owner) > 0 {
            let own = instance(lost.owner.get());
            cell.fixture.world.detach(lost.active, own);
        }
        nominated_tick(cell, standby, FRESH_US).1
    };
    let mut ticks = 0;
    while !overdue(&tick(&mut cell)) {
        ticks += 1;
        assert!(ticks < 200, "no overdue detach of the second host");
    }
    assert!(!receipt(&cell, 1).unwrap().held);
    cell.fixture.world.volume(volume(2), warning());
    let outcomes = tick(&mut cell);
    assert!(overdue(&outcomes), "{outcomes:?}");
    let step = super::replace_of(&outcomes, 1).map(|step| step.verdict);
    assert_eq!(step, Some(Verdict::Wait(Reason::Held)));
    assert!(receipt(&cell, 1).unwrap().held, "the hold latches");
}

#[test]
fn a_wait_ahead_of_the_fence_behind_its_own_detach_alarms_and_a_settling_fence_stays_quiet() {
    for detached in [false, true] {
        let (mut cell, lost) = lost_zone();
        named(&mut cell);
        if detached {
            assert_eq!(turn(&mut cell).detaches.len(), 2);
            for _ in 0..3 {
                let quiet = turn(&mut cell);
                assert_eq!(verdict(&quiet), Some(Verdict::Wait(Reason::Settling)));
            }
        }
        let survey = cell.survey();
        let store = cell.store().clone();
        let fails: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Unavailable));
        before_nth_read(&cell.faults, super::spare_of(&cell), 0, fails);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let step = super::replace_of(&outcomes, 1).unwrap();
        let expected = match detached {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Store),
        };
        assert_eq!(step.verdict, expected, "{detached}");
        assert!(!flipped(&cell, &lost), "{detached}");
    }
}

#[test]
fn the_loss_stage_counts_from_the_first_survey_that_shows_it_and_not_from_its_actuation() {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    cell.restart();
    let first = cell.now_us;
    for _ in 0..4 {
        cell.survey();
        cell.now_us += TICK_US;
    }
    let from = cell.zone.stage_from(shard(1));
    assert_eq!(
        from,
        Some(first + TICK_US),
        "the start floor of the first survey"
    );
    turn(&mut cell);
    assert_eq!(cell.zone.stage_from(shard(1)), from);
    assert!(!flipped(&cell, &lost));
}

fn ended_and_gone(cell: &mut Cell, host: Host) {
    let active = cell.shard(1).active;
    plant_volume(cell, 1, |held| {
        let seq = held.live(host).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        let entry = entry.unwrap();
        entry.kind = EventKind::Ended;
        entry.instance.get_or_insert(instance(host.get()));
    });
    (cell.fixture.world).detach(active, instance(host.get()));
}

#[test]
fn a_deferred_release_alarms_fence_past_the_bound_wherever_no_replace_step_stands() {
    for (case, fenced, held) in [
        (
            "the operator's zone hold beside the loop's fence",
            true,
            false,
        ),
        ("a held receipt with no fence", false, true),
        ("a held receipt beside the loop's fence", true, true),
    ] {
        let (mut cell, lost) = lost_zone();
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        cell.drops = false;
        named(&mut cell);
        let writer_held = crate::failover::loss::WriterHeld::set();
        let displaced = [lost.owner, third];
        for host in displaced {
            ended_and_gone(&mut cell, host);
        }
        if fenced {
            turn(&mut cell);
            assert!(cell.zone.fence_witness(shard(1), None).is_some(), "{case}");
        }
        match held {
            true => latch_hold(cell.store().clone())(),
            false => super::operator_holds(&mut cell),
        }
        let release = |host| Step::ReleaseAttach {
            shard: shard(1),
            host,
        };
        let from = match held {
            true => cell.now_us,
            false => cell.zone.stage_from(shard(1)).expect("the loss stage"),
        };
        let mut alarmed: Vec<u64> = Vec::new();
        while cell.now_us < from + 4 * SETTLE_US {
            let at = cell.now_us;
            let (_, outcomes) = cell.tick();
            assert_eq!(super::replace_of(&outcomes, 1), None, "{case} {at}");
            let lines = displaced.map(|host| fence_lines(&outcomes, host));
            let told = displaced.map(|host| vec![(release(host), Verdict::Alarm(Reason::Fence))]);
            match lines == told {
                true => alarmed.push(at),
                false => assert_eq!((&lines, &alarmed[..]), (&Default::default(), &[][..])),
            }
            let marks = displaced.map(|host| marked(&cell.volume(1), host));
            assert_eq!(marks, [false; 2], "{case} {at}");
        }
        drop(writer_held);
        let first = *alarmed
            .first()
            .unwrap_or_else(|| panic!("{case}: no alarm"));
        let bound = from + 3 * SETTLE_US;
        assert!(
            (bound..=bound + TICK_US).contains(&first),
            "{case}: {first} {bound}"
        );
    }
}

#[test]
fn one_deferred_end_past_both_bounds_is_told_once_a_tick() {
    let (mut cell, lost) = lost_zone();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    named(&mut cell);
    super::operator_holds(&mut cell);
    let standby = lost.standby.unwrap();
    let from = cell.zone.stage_from(shard(1)).unwrap();
    let mut told = 0;
    while cell.now_us < from + 4 * SETTLE_US {
        let past = cell.now_us >= from + 3 * SETTLE_US + TICK_US;
        let fences = |cell: &Cell| {
            let at = at(
                crate::failover::report::status::ALARMS,
                crate::failover::report::status::Alarmed::Fence,
            );
            cell.zone.telemetry.events.alarms[at]
        };
        let before = fences(&cell);
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let lines = [lost.owner, third].map(|host| fence_lines(&outcomes, host).len());
        assert_eq!(fences(&cell) - before, lines.iter().sum::<usize>() as u32);
        assert!(lines.iter().all(|&of| of <= 1), "{lines:?}: one End a host");
        told += usize::from(past);
        assert!(!past || lines == [1; 2], "{lines:?}");
    }
    assert!(told > 0);
}

#[test]
fn a_second_displaced_host_waits_under_a_hold_for_the_owner_s_mark_and_is_marked_behind_it() {
    use crate::failover::reconcile::OperatorRelease;
    let writer_held = crate::failover::loss::WriterHeld::set();
    let (mut cell, lost) = lost_zone();
    let (owner, standby) = (lost.owner, lost.standby.unwrap());
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    cell.drops = false;
    named(&mut cell);
    let fence = Verdict::Alarm(Reason::Fence);
    let end = |host| Step::End {
        shard: shard(1),
        host,
        fenced: true,
    };
    let survey = nominated_survey(&mut cell, standby);
    assert!(cell.zone.stage_from(shard(1)).is_some(), "the loss stage");
    let planned = |host| survey.plan().steps.contains(&end(host));
    assert_eq!([owner, third].map(planned), [false; 2]);
    latch_hold(cell.store().clone())();
    let bound = cell.now_us + 3 * SETTLE_US;
    while cell.now_us < bound + 2 * TICK_US {
        let at = cell.now_us;
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        for host in [owner, third] {
            let expected = Vec::from_iter((at >= bound).then_some((end(host), fence)));
            assert_eq!(fence_lines(&outcomes, host), expected, "{at}");
            assert!(cell.volume(1).live(host).is_some(), "{at}");
        }
    }
    cell.fixture
        .world
        .detach(lost.active, instance(owner.get()));
    takeover_marks(&cell, &lost);
    let mut lines = Vec::new();
    while !marked(&cell.volume(1), third) && cell.now_us < bound + 4 * SETTLE_US {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert_eq!(fence_lines(&outcomes, owner), []);
        lines.extend(fence_lines(&outcomes, third));
        assert!(receipt(&cell, 1).unwrap().held, "the hold stands");
    }
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host: third,
    };
    assert_eq!(lines.first(), Some(&(end(third), Verdict::Advance)));
    assert_eq!(lines.last(), Some(&(release, Verdict::Advance)));
    assert!(lines.iter().all(|line| line.1 != fence), "{lines:?}");
    assert_eq!(cell.volume(1).fenced_beside(standby), Ok(()));
    let request = receipt(&cell, 1).unwrap().request;
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    for _ in 0..4 {
        let closed = turn(&mut cell);
        assert_eq!(verdict(&closed), Some(fence), "{}", closed.at);
        assert_eq!(closed.detaches, [], "{}", closed.at);
        assert!(!flipped(&cell, &lost), "{}", closed.at);
    }
    drop(writer_held);
}

#[test]
fn an_entry_that_takes_no_mark_alarms_fence_beside_the_loss_fence_of_a_planned_replacement() {
    let (mut cell, lost) = lost_zone();
    let standby = lost.standby.unwrap();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    named(&mut cell);
    let unlisted = instance(standby.get());
    cell.fixture.world.detach(lost.active, unlisted);
    ended_and_gone(&mut cell, third);
    plant_volume(&cell, 1, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == third);
        entry.unwrap().instance = None;
    });
    let release = Step::ReleaseAttach {
        shard: shard(1),
        host: third,
    };
    turn(&mut cell);
    for _ in 0..3 {
        assert!(cell.zone.fence_witness(shard(1), None).is_some());
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        assert!(super::replace_of(&outcomes, 1).is_some(), "{outcomes:?}");
        assert_eq!(
            fence_lines(&outcomes, third),
            [(release, Verdict::Alarm(Reason::Fence))]
        );
    }
}

#[test]
fn a_store_error_of_the_unconfirmed_wait_s_witness_is_counted() {
    let store_errors =
        |cell: &Cell| cell.zone.telemetry.events.errors[at(STEP_ERRORS, StepError::Store)];
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    cell.restart();
    cell.fixture.world.volume(lost.active, in_use());
    let mut waited = None;
    for _ in 0..20 {
        let store = cell.store().clone();
        let fails: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Unavailable));
        let survey = cell.survey();
        let replaces = |step: &Step| matches!(step, Step::Replace { .. });
        if survey.plan().steps.iter().any(replaces) {
            before_nth_read(&cell.faults, super::spare_of(&cell), 0, fails);
        }
        let before = store_errors(&cell);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ran = cell.faults.borrow_mut().before.take().is_none();
        if ran && survey.plan().steps.iter().any(replaces) {
            waited = Some((
                store_errors(&cell) - before,
                super::replace_of(&outcomes, 1),
            ));
            break;
        }
    }
    let (counted, step) = waited.expect("the wait reads its witness");
    assert_eq!(counted, 1);
    assert_eq!(
        step.map(|step| step.verdict),
        Some(Verdict::Wait(Reason::Unconfirmed))
    );
}

#[test]
fn a_store_error_inside_an_overdue_batch_is_counted_under_the_fence_s_alarm() {
    let store_errors =
        |cell: &Cell| cell.zone.telemetry.events.errors[at(STEP_ERRORS, StepError::Store)];
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    let limit = cell.zone.fence_from(shard(1)).unwrap() + 3 * SETTLE_US;
    let lingers = super::super::super::world::DetachFault::Lingers;
    cell.fixture.world.faults.detach.extend([lingers; 64]);
    cell.fixture.world.attach(lost.active, owner);
    while cell.now_us < limit {
        turn(&mut cell);
    }
    for _ in 0..60 {
        let store = cell.store().clone();
        let survey = cell.survey();
        let from = cell.fixture.world.events().len();
        let fails: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Unavailable));
        before_nth_read(&cell.faults, Key::Volume(lost.active), 1, fails);
        let before = store_errors(&cell);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let ran = cell.faults.borrow_mut().before.take().is_none();
        if ran {
            let events = cell.fixture.world.events();
            let sent = |event: &super::Event| matches!(event, super::Event::Detach(..));
            assert!(
                !events[from..].iter().any(sent),
                "a detach behind the failed read"
            );
            assert_eq!(store_errors(&cell) - before, 1);
            let step = super::replace_of(&outcomes, 1).unwrap();
            assert_eq!(step.verdict, Verdict::Alarm(Reason::Fence));
            return;
        }
    }
    panic!("no step reached the recheck's last read");
}

struct Pair {
    ahead: Rc<RefCell<Cell>>,
    lost: super::super::Lost,
    stalled: super::super::super::actuate::Loop,
    faults: super::super::super::actuate::Faults,
    hook: super::super::super::actuate::Hook,
    survey: crate::failover::zone_loop::plan::Survey,
    seen: super::World,
}

fn two_loops_over_a_relisting() -> Pair {
    use super::super::super::actuate::{After, Faults, Hook};
    let gate = crate::failover::reconcile::StandbyGate::qualified();
    let (mut ahead, lost) = lost_zone();
    let (faults, hook) = (Faults::default(), Hook::default());
    let after = After::default();
    let mut stalled = Cell::open(&ahead.fixture, &faults, &hook, &after, &ahead.bounds);
    let mut kept = None;
    let mut ticks = 0..400;
    while kept.is_none_or(|kept| ahead.now_us < kept + SETTLE_US) {
        assert!(ticks.next().is_some(), "no settled first listing: {kept:?}");
        let directory = Ok(ahead.fixture.directory());
        let theirs = stalled.survey(directory, &mut ahead.fixture.world, ahead.now_us);
        let world = &mut ahead.fixture.world;
        stalled
            .actuate(&gate, &theirs, ahead.now_us, world)
            .unwrap();
        turn(&mut ahead);
        kept = ahead.zone.fence_kept(shard(1));
    }
    let owner = instance(lost.owner.get());
    ahead.fixture.world.attach(lost.active, owner);
    let directory = Ok(ahead.fixture.directory());
    let survey = stalled.survey(directory, &mut ahead.fixture.world, ahead.now_us);
    let mut seen = super::World::new(ahead.fixture.world.zone);
    seen.volumes = ahead.fixture.world.volumes.clone();
    Pair {
        ahead: Rc::new(RefCell::new(ahead)),
        lost,
        stalled,
        faults,
        hook,
        survey,
        seen,
    }
}

#[test]
fn a_loop_that_stands_still_while_a_second_loop_settles_and_flips_sends_no_detach() {
    let gate = crate::failover::reconcile::StandbyGate::qualified();
    let detaches = |world: &super::World| {
        let events = world.events();
        let sent = |event: &&super::Event| matches!(event, super::Event::Detach(..));
        events.iter().filter(sent).count()
    };
    let mut control = two_loops_over_a_relisting();
    let last = Key::Volume(control.lost.active);
    let count = Rc::new(std::cell::Cell::new(0));
    super::count_reads(&control.faults, last, count.clone());
    let now = control.ahead.borrow().now_us;
    let ran = control
        .stalled
        .actuate(&gate, &control.survey, now, &mut control.seen);
    assert!(ran.is_ok());
    assert_eq!(detaches(&control.seen), 1, "with no standstill");
    for between in [true, false] {
        let mut pair = two_loops_over_a_relisting();
        let (ahead, clock) = (pair.ahead.clone(), pair.seen.clock.clone());
        let (active, owner) = (pair.lost.active, instance(pair.lost.owner.get()));
        let flipped_from = pair.lost.generation;
        let stands_still: Box<dyn FnOnce()> = Box::new(move || {
            let mut ahead = ahead.borrow_mut();
            let from = ahead.now_us;
            ahead.fixture.world.detach(active, owner);
            for _ in 0..200 {
                turn(&mut ahead);
                if ahead.shard(1).generation > flipped_from {
                    break;
                }
            }
            assert!(ahead.shard(1).generation > flipped_from, "no flip");
            let stood = ahead.now_us - from;
            assert!(stood >= TICK_US + 2 * SETTLE_US, "{stood}");
            clock.set(clock.get().map(|now| now + stood));
        });
        match between {
            true => {
                let receipt = Key::Replacement(shard(1));
                *pair.hook.borrow_mut() = Some((receipt, stands_still));
            }
            false => before_nth_read(&pair.faults, last, count.get() - 1, stands_still),
        }
        let now = pair.ahead.borrow().now_us;
        let clock = super::super::super::world::Standing(now, pair.seen.clock.clone());
        let ran = pair
            .stalled
            .actuate(&gate, &pair.survey, clock, &mut pair.seen);
        assert!(ran.is_ok(), "{between}");
        assert!(pair.hook.borrow().is_none(), "{between}: the standstill");
        assert!(
            pair.faults.borrow().before.is_none(),
            "{between}: the standstill"
        );
        assert!(flipped(&pair.ahead.borrow(), &pair.lost), "{between}");
        assert_eq!(
            detaches(&pair.seen),
            0,
            "{between}: a detach behind the flip"
        );
    }
}

#[path = "replace_closure.rs"]
mod closure;
