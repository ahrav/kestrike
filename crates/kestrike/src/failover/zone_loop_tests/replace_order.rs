use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::reconcile::ReconcileError;
use crate::failover::records::{ERA, Host};
use crate::failover::report::alarm_tests::controls::slot as at;
use crate::failover::report::status::{STEP_ERRORS, StepError};
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::storage::store::{Key, Outcome as Written, StoreError};

use super::super::super::actuate::{Cell, shard};
use super::super::super::directory::instance;
use super::super::super::observe::{in_use, volume};
use super::super::super::takeover_fence::{FRESH_US, free_host, marked, nominated_tick};
use super::super::super::takeover_set::attach;
use super::super::super::world::ListingHook;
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
        let expected = match later.detaches.is_empty() {
            true => Verdict::Alarm(Reason::Fence),
            false => Verdict::Wait(Reason::Moved),
        };
        assert_eq!(verdict(&later), Some(expected), "{}", later.at);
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
        assert_eq!(verdict(&step), Some(Verdict::Wait(Reason::Moved)), "{case}");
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
    assert_eq!(verdict(&step), Some(Verdict::Wait(Reason::Moved)));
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
        let settled = kept.is_some_and(|first| cell.now_us >= first + SETTLE_US);
        if let Some(spare) = made.filter(|_| settled) {
            assert_eq!(cell.shard(1).spare, None);
            assert!(cell.volume(1).live(owner).is_none(), "the owner's End");
            return Marking { cell, lost, spare };
        }
        let at = cell.now_us;
        nominated_tick(&mut cell, standby, FRESH_US);
        let mut listings = cell.zone.clean.keys();
        match listings.any(|listing| listing.0 == lost.active) {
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
    crate::failover::loss::MARK_WRITER.set(false);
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
        let mut alarms = 0;
        while cell.now_us < bound + 4 * TICK_US {
            let at = cell.now_us;
            let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
            for host in [owner, third] {
                let line = (end(host), Verdict::Alarm(Reason::Fence));
                let expected = Vec::from_iter((at >= bound).then_some(line));
                assert_eq!(fence_lines(&outcomes, host), expected, "{detached} {at}");
                assert!(cell.volume(1).live(host).is_some(), "{detached} {at}");
            }
            alarms += usize::from(at >= bound);
        }
        assert_eq!(alarms, 4, "{detached}");
        let request = receipt(&cell, 1).unwrap().request;
        let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
        assert!(released.unwrap().value().released, "{detached}");
        super::turns_to_flip(&mut cell, &lost);
        super::flipped_once(&cell, &lost);
    }
    crate::failover::loss::MARK_WRITER.set(true);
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

#[test]
fn a_mark_parked_ahead_of_the_naming_that_lands_behind_the_loss_barrier_stops_the_first_detach() {
    let receipt_key = Key::Replacement(shard(1));
    let parked_mark = || {
        let Marking {
            mut cell,
            lost,
            spare,
        } = mark_due();
        let standby = lost.standby.unwrap();
        let survey = nominated_survey(&mut cell, standby);
        super::park(&cell, Key::Volume(lost.active));
        cell.actuate(&survey);
        cell.after_actuate();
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
    };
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
    before_nth_read(&cell.faults, receipt_key, count.get() - 1, land);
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
