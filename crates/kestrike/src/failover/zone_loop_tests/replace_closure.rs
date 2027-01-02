//! A loss attempt and the named standby's takeover contend for the displaced volume's record.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::Exhid;
use crate::failover::loss::{Phase, Receipt};
use crate::failover::reconcile::{OperatorRelease, ReconcileError, Reconciler, StandbyGate};
use crate::failover::records::{
    ERA, EventKind, Host, MAX_EVENTS, RecordedPair, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::restart::{Driver, Failed, Local};
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::standbys::Closed;
use crate::failover::takeover::{self, Check, Takeover};
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::evidence::loss_run;
use crate::host::lane::admits_transfer;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client, Key, Outcome as Written, Outgoing, Read, Refusal, StoreError};
use crate::storage::{LineagePreempt, Session};

use super::super::super::super::actuate::{
    After, Cell, Faults, Hook, Site, fence, plant_record, plant_stored, reconciler_client, shard,
    stored,
};
use super::super::super::super::directory::instance;
use super::super::super::super::observe::{error, in_use, unvalued};
use super::super::super::super::slot_host::part_tick;
use super::super::super::super::spend::foreign_instance;
use super::super::super::super::takeover_detach::{
    Table, invalidate, lists, local_of, restart_of, take_over,
};
use super::super::super::super::takeover_fence::plant_shard;
use super::super::super::super::takeover_fence::{
    FRESH_US, fenced_cell, free_host, marked, nominated_tick,
};
use super::super::super::super::takeover_set::attach;
use super::super::super::super::world::{DetachFault, Event, ListingHook, Standing, World};
use super::super::super::{Lost, flipped, lost_zone, named, open_with, peer, receipt, record_of};
use super::super::{bumped, count_reads, same_volume_takeover};
use super::{
    Marking, Released, SETTLE_US, TICK_US, before_nth_read, flip_tick, latch_hold, mark_due,
    nominated_survey, parked_mark, parked_peer_flip, relisted_step_reads, takeover_marks, turn,
    verdict,
};

#[derive(Debug, PartialEq, Eq)]
enum Took {
    Serves,
    Refused(Check),
}

fn takes(cell: &Cell, host: Host) -> Option<Took> {
    let (record, held) = (cell.shard(1), cell.volume(1));
    let recorded = |host: Host| held.pairs.iter().find(|pair| pair.host == host);
    let pair = recorded(host)?.pair;
    let holder = recorded(record.owner)?.pair;
    let entries = held.pairs.iter().zip(1..);
    let entries = entries.map(|(held, at)| registrant(held.pair, at, held.pair == holder));
    let entries = entries.collect();
    let table = RefCell::new(Table { entries, rtype: 2 });
    let local = local_of(host, held.volume, pair);
    Some(match take_over(cell, &table, (host, pair), &local) {
        Ok(done) => {
            assert!(invalidate(cell, done), "the new tenure serves");
            assert!(lists(cell, held.volume, host), "the new tenure's device");
            Took::Serves
        }
        Err(refused) => {
            let begun = refused.recovery;
            assert_eq!(begun, None, "a tenure without its device: {refused:?}");
            Took::Refused(refused.check)
        }
    })
}

fn round(cell: &mut Cell) -> Option<Host> {
    let (record, held) = (cell.shard(1), cell.volume(1));
    let runs = |host: Host| !cell.silent.contains(&host.get());
    let served = lists(cell, record.active, record.owner) && runs(record.owner);
    let waits = |host: &Host| held.enrolled(*host).is_some() && runs(*host);
    let standby = record.standby.filter(waits).filter(|_| !served);
    (cell.fixture.owners_serve, cell.drops) = (served, served);
    match standby {
        Some(standby) => drop(nominated_tick(cell, standby, FRESH_US)),
        None => drop(cell.tick()),
    }
    let successor = cell.shard(1).standby.filter(|_| standby.is_some())?;
    (takes(cell, successor) == Some(Took::Serves)).then_some(successor)
}

fn whole(cell: &Cell) -> bool {
    let (record, held) = (cell.shard(1), cell.volume(1));
    let runs = |host: Host| !cell.silent.contains(&host.get());
    let attached = |host: Host| held.live(host).is_some() && lists(cell, record.active, host);
    let reaches = |host: Host| attached(host) && runs(host);
    let named = |host: Host| held.enrolled(host).is_some() && reaches(host);
    record.spare.is_none() && reaches(record.owner) && record.standby.is_some_and(named)
}

const ROUNDS: usize = 700;

fn settles(cell: &mut Cell, case: &str) -> Vec<Host> {
    let mut successors = Vec::new();
    for _ in 0..ROUNDS {
        if whole(cell) {
            return successors;
        }
        successors.extend(round(cell));
    }
    let (record, held) = (cell.shard(1), cell.volume(1));
    panic!("{case}: no whole shard in {ROUNDS} rounds: {record:?} {held:?} {successors:?}");
}

fn flips(cell: &mut Cell, lost: &Lost, case: &str) {
    for _ in 0..ROUNDS {
        if flipped(cell, lost) {
            break;
        }
        assert_eq!(round(cell), None, "{case}: a takeover of the lost volume");
    }
    assert!(flipped(cell, lost), "{case}: no flip in {ROUNDS} rounds");
    turn(cell);
    super::super::flipped_once(cell, lost);
}

fn barrier_due() -> (Cell, Lost, Host) {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    named(&mut cell);
    let standby = lost.standby.expect("a named standby");
    assert!(cell.volume(1).enrolled(standby).is_some());
    (cell, lost, standby)
}

fn detached_since(cell: &Cell, from: usize) -> Vec<(VolumeId, Host)> {
    let events = cell.fixture.world.events();
    let hosts: Vec<Host> = (1..=cell.fixture.hosts).filter_map(Host::new).collect();
    let sent = events[from..].iter().filter_map(|event| match *event {
        Event::Detach(volume, at) => {
            let host = hosts.iter().find(|host| instance(host.get()) == at);
            Some((volume, *host.expect("a host's instance")))
        }
        _ => None,
    });
    sent.collect()
}

fn land(cell: &mut Cell, from: usize) {
    for (volume, host) in detached_since(cell, from) {
        cell.fixture.world.detach(volume, instance(host.get()));
    }
}

fn latest(held: &VolumeRecord, host: Host) -> Option<EventKind> {
    held.latest_entry(host).map(|(_, event)| event.kind)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    AheadOfTheBarrier,
    BehindTheShard,
    BehindTheReceipt,
    BehindTheVolumeRead,
    BehindTheVolume,
    BehindTheDetach,
    BehindTheStep,
}

const PLACES: [Place; 7] = [
    Place::AheadOfTheBarrier,
    Place::BehindTheShard,
    Place::BehindTheReceipt,
    Place::BehindTheVolumeRead,
    Place::BehindTheVolume,
    Place::BehindTheDetach,
    Place::BehindTheStep,
];

impl Place {
    fn arm(self, cell: &mut Cell, active: VolumeId, then: Box<dyn FnOnce()>) {
        let (record, receipt) = (Key::Shard(shard(1)), Key::Replacement(shard(1)));
        match self {
            Self::AheadOfTheBarrier => *cell.hook.borrow_mut() = Some((record, then)),
            Self::BehindTheShard => *cell.hook.borrow_mut() = Some((receipt, then)),
            Self::BehindTheReceipt => *cell.after.borrow_mut() = Some((receipt, then)),
            Self::BehindTheVolumeRead => {
                *cell.hook.borrow_mut() = Some((Key::Volume(active), then));
            }
            Self::BehindTheVolume => {
                *cell.after.borrow_mut() = Some((Key::Volume(active), then));
            }
            Self::BehindTheDetach => {
                cell.fixture.world.faults.detached = Some(ListingHook(active, then));
            }
            Self::BehindTheStep => then(),
        }
    }

    fn runs_left(cell: &Cell) {
        let left = [cell.hook.take(), cell.after.take()];
        left.into_iter().flatten().for_each(|(_, then)| then());
    }

    fn ran(cell: &Cell) -> bool {
        let detached = cell.fixture.world.faults.detached.is_none();
        cell.hook.borrow().is_none() && cell.after.borrow().is_none() && detached
    }
}

fn releases(cell: &Cell) -> (Released, Box<dyn FnOnce()>) {
    let (released, store) = (Released::default(), cell.store().clone());
    let seen = released.clone();
    let then: Box<dyn FnOnce()> = Box::new(move || seen.borrow_mut().extend(store.release()));
    (released, then)
}

#[test]
fn a_mark_and_a_loss_attempt_s_barrier_commit_in_one_order_wherever_the_parked_mark_lands() {
    for place in PLACES {
        let (mut cell, lost, survey) = parked_mark();
        let standby = lost.standby.unwrap();
        let (released, lands) = releases(&cell);
        let from = cell.fixture.world.events().len();
        if place != Place::BehindTheStep {
            place.arm(&mut cell, lost.active, lands);
            cell.actuate(&survey);
        } else {
            cell.actuate(&survey);
            place.arm(&mut cell, lost.active, lands);
        }
        assert!(Place::ran(&cell), "{place:?}: the mark was released");
        let sent = detached_since(&cell, from);
        let landed = released.borrow().clone();
        match landed[..] {
            [Written::Committed(_)] => {
                assert!(marked(&cell.volume(1), lost.owner), "{place:?}");
                assert_eq!(sent, [], "{place:?}: a detach beside the mark");
                assert_eq!(takes(&cell, standby), Some(Took::Serves), "{place:?}");
                land(&mut cell, from);
                assert!(lists(&cell, lost.active, standby), "{place:?}");
            }
            [Written::NotCommitted(Refusal::Condition)] => {
                assert_eq!(sent, [(lost.active, standby)], "{place:?}");
                assert_eq!(latest(&cell.volume(1), standby), Some(EventKind::Ended));
                let refused = Took::Refused(Check::Local(Local::Ended));
                assert_eq!(takes(&cell, standby), Some(refused), "{place:?}");
                cell.after_actuate();
                flips(&mut cell, &lost, &format!("{place:?}"));
            }
            ref other => panic!("{place:?}: {other:?}"),
        }
    }
}

#[test]
fn a_loop_that_stops_at_any_effect_of_its_barrier_leaves_a_shard_the_next_loop_recovers() {
    let effects = || {
        let (mut cell, lost, _) = barrier_due();
        let from = cell.faults.borrow().effects();
        turn(&mut cell);
        let sites = cell.faults.borrow().sites[from..].to_vec();
        (sites, lost.active)
    };
    let (sites, active) = effects();
    let written = [
        Site::Write(Key::Shard(shard(1))),
        Site::Write(Key::Replacement(shard(1))),
        Site::Write(Key::Volume(active)),
        Site::Detach,
        Site::Detach,
    ];
    assert_eq!(sites[..5], written, "the barrier's order: {sites:?}");
    for (at, site) in written.iter().enumerate() {
        for commit in [false, true] {
            for healthy in [false, true] {
                let case = format!("{site:?} commit {commit} healthy {healthy}");
                let (mut cell, lost, standby) = barrier_due();
                let from = cell.faults.borrow().effects();
                cell.faults.borrow_mut().at = Some((from + at, Arm::Timeout { commit }));
                turn(&mut cell);
                assert_eq!(cell.restarts, 1, "{case}");
                let ended = latest(&cell.volume(1), standby) == Some(EventKind::Ended);
                assert_eq!(ended, at > 2 || (at == 2 && commit), "{case}");
                if !healthy {
                    flips(&mut cell, &lost, &case);
                    continue;
                }
                cell.fixture.world.volume(lost.active, in_use());
                let successors = settles(&mut cell, &case);
                assert!(!ended || !successors.contains(&standby), "{case}");
                assert!(!flipped(&cell, &lost), "{case}");
                assert_eq!(cell.fixture.world.breaks, [""; 0], "{case}");
            }
        }
    }
}

type Peer = Box<dyn FnOnce()>;

fn abandons(store: Shared) -> Peer {
    Box::new(move || {
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(&store));
        let record: ShardRecord = stored(&store, Key::Shard(shard(1)));
        let observed: Receipt = stored(&store, Key::Replacement(shard(1)));
        let (spare, target) = (record.spare.unwrap().0, Target::of(&record));
        let request = Retirement::new(shard(1), spare, Role::Spare, target, Trigger::VolumeState);
        let retired = peer.retire_spare(shard(1), &request.unwrap()).unwrap();
        let next = peer.abandon(&gate, shard(1), &observed, &retired, 0, false);
        assert_eq!(next.unwrap().value().attempt, observed.attempt + 1);
    })
}

fn rejects(store: Shared) -> Peer {
    Box::new(move || {
        let mut peer = Reconciler::new(reconciler_client(&store));
        let record: ShardRecord = stored(&store, Key::Shard(shard(1)));
        let (spare, target) = (record.spare.unwrap().0, Target::of(&record));
        let request = Retirement::new(shard(1), spare, Role::Spare, target, Trigger::VolumeState);
        peer.retire_spare(shard(1), &request.unwrap()).unwrap();
        let left: Receipt = stored(&store, Key::Replacement(shard(1)));
        assert_eq!(left.phase, Phase::Created(spare));
    })
}

fn flips_beside(store: Shared) -> Peer {
    Box::new(move || {
        let parked = parked_peer_flip(store.clone());
        assert_eq!(parked, Err(ReconcileError::Store(StoreError::Unknown)));
        assert!(matches!(store.release()[..], [Written::Committed(_)]));
    })
}

fn stepped(place: Place, then: impl FnOnce(Shared) -> Peer) -> (Cell, Lost, Host, usize) {
    let (mut cell, lost, standby) = barrier_due();
    let lingers = vec![DetachFault::Lingers; 256];
    cell.fixture.world.faults.detach.extend(lingers);
    let from = cell.fixture.world.events().len();
    let then = then(cell.store().clone());
    if place != Place::BehindTheStep {
        place.arm(&mut cell, lost.active, then);
        turn(&mut cell);
    } else {
        turn(&mut cell);
        then();
    }
    assert!(Place::ran(&cell), "{place:?}");
    (cell, lost, standby, from)
}

fn passed_the_volume(place: Place) -> bool {
    use Place::{BehindTheDetach, BehindTheStep, BehindTheVolume};
    matches!(place, BehindTheVolume | BehindTheDetach | BehindTheStep)
}

fn sent_behind(place: Place) -> bool {
    matches!(place, Place::BehindTheDetach | Place::BehindTheStep)
}

#[test]
fn an_abandon_or_a_rejection_at_each_place_leaves_no_successor_a_detach_can_still_reach() {
    let ends: [fn(Shared) -> Peer; 2] = [abandons, rejects];
    let pairs = PLACES.iter().flat_map(|place| [(*place, 1), (*place, 0)]);
    for (place, end) in pairs {
        let (mut cell, lost, standby, from) = stepped(place, ends[end]);
        assert_eq!(attempt(&cell), if end == 0 { 2 } else { 1 }, "{place:?}");
        assert_eq!(cell.shard(1).spare, None, "{place:?}");
        let sent = detached_since(&cell, from);
        assert_eq!(!sent.is_empty(), sent_behind(place), "{place:?} {sent:?}");
        let ended = latest(&cell.volume(1), standby) == Some(EventKind::Ended);
        assert_eq!(ended, passed_the_volume(place), "{place:?}");
        cell.fixture.world.volume(lost.active, in_use());
        if sent.contains(&(lost.active, lost.owner)) {
            let owner = instance(lost.owner.get());
            cell.fixture.world.detach(lost.active, owner);
        }
        outstanding(
            &mut cell,
            &[standby][..usize::from(ended)],
            &format!("{place:?}"),
        );
        land(&mut cell, from);
        cell.fixture.world.faults.detach.clear();
        let successors = settles(&mut cell, &format!("{place:?}"));
        if ended {
            assert!(!successors.contains(&standby), "{place:?} {successors:?}");
        }
        let deposed = sent.contains(&(lost.active, lost.owner));
        let took_over = cell.shard(1).owner != lost.owner;
        assert_eq!(took_over, deposed, "{place:?} {sent:?} {successors:?}");
        assert_eq!(cell.fixture.world.breaks, [""; 0], "{place:?}");
    }
}

fn outstanding(cell: &mut Cell, ended: &[Host], case: &str) {
    for _ in 0..120 {
        round(cell);
        for &host in ended {
            assert_eq!(cell.volume(1).live(host), None, "{case}: a new entry");
            assert_ne!(takes(cell, host), Some(Took::Serves), "{case}");
        }
    }
}

#[test]
fn a_flip_at_each_place_stands_and_the_displaced_volume_takes_no_new_tenure() {
    for place in PLACES {
        let (mut cell, lost, standby, from) = stepped(place, flips_beside);
        assert!(flipped(&cell, &lost), "{place:?}");
        let sent = detached_since(&cell, from);
        assert_eq!(!sent.is_empty(), sent_behind(place), "{place:?} {sent:?}");
        for _ in 0..8 {
            turn(&mut cell);
        }
        super::super::flipped_once(&cell, &lost);
        assert_ne!(takes(&cell, standby), Some(Took::Serves), "{place:?}");
    }
}

fn serves_first(cell: &Cell) {
    bumped(cell.store());
    fence(cell.store(), 1);
    let (active, owner) = (cell.shard(1).active, cell.shard(1).owner);
    plant_record(cell, active, |held| {
        let pair = Pair {
            key: held.attach_key(owner).unwrap(),
            ..crate::failover::evidence_tests::pair(0x33, 3, 3)
        };
        let attach = held.live(owner).unwrap();
        held.pairs.push(RecordedPair {
            host: owner,
            pair,
            attach,
            limits: None,
        });
    });
}

#[test]
fn a_shard_enrolls_a_standby_on_its_new_volume_behind_the_flip_of_an_attempt_that_detached() {
    let (mut cell, lost, _) = barrier_due();
    flips(&mut cell, &lost, "the attempt");
    assert_eq!(cell.shard(1).standby, None);
    serves_first(&cell);
    let successors = settles(&mut cell, "behind the flip");
    assert_eq!(successors, []);
    assert_ne!(cell.shard(1).active, lost.active);
}

#[test]
fn a_hold_at_each_place_stands_until_its_release_and_no_takeover_passes_it() {
    for place in PLACES {
        let (mut cell, lost, standby, from) = stepped(place, latch_hold);
        let sent = detached_since(&cell, from);
        assert_eq!(!sent.is_empty(), sent_behind(place), "{place:?} {sent:?}");
        for _ in 0..120 {
            assert_eq!(round(&mut cell), None, "{place:?}");
            assert_ne!(takes(&cell, standby), Some(Took::Serves), "{place:?}");
            assert!(receipt(&cell, 1).unwrap().held, "{place:?}");
            assert!(!flipped(&cell, &lost), "{place:?}");
        }
        assert_eq!(detached_since(&cell, from), sent, "{place:?}");
        land(&mut cell, from);
        cell.fixture.world.faults.detach.clear();
        let request = receipt(&cell, 1).unwrap().request;
        let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
        assert!(released.unwrap().value().released, "{place:?}");
        flips(&mut cell, &lost, &format!("{place:?}"));
    }
}

#[test]
fn a_detach_whose_reply_is_lost_counts_as_sent() {
    for detached in [false, true] {
        for healthy in [false, true] {
            let case = format!("landed {detached} healthy {healthy}");
            let (mut cell, lost, standby) = barrier_due();
            let lost_reply = DetachFault::Unknown { detached };
            cell.fixture.world.faults.detach.extend([lost_reply; 2]);
            assert_eq!(turn(&mut cell).detaches.len(), 2, "{case}");
            assert_eq!(latest(&cell.volume(1), standby), Some(EventKind::Ended));
            cell.restart();
            if !healthy {
                flips(&mut cell, &lost, &case);
                continue;
            }
            cell.fixture.world.volume(lost.active, in_use());
            let successors = settles(&mut cell, &case);
            assert!(!successors.contains(&standby), "{case}: {successors:?}");
            assert_eq!(cell.fixture.world.breaks, [""; 0], "{case}");
        }
    }
}

#[test]
fn an_abandon_beside_a_second_attached_standby_ends_both_and_a_new_attach_takes_over() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    named(&mut cell);
    let standby = lost.standby.unwrap();
    let from = cell.fixture.world.events().len();
    let lingers = vec![DetachFault::Lingers; 256];
    cell.fixture.world.faults.detach.extend(lingers);
    assert_eq!(turn(&mut cell).detaches.len(), 3);
    for ended in [standby, third] {
        assert_eq!(latest(&cell.volume(1), ended), Some(EventKind::Ended));
    }
    let next = cell.volume(1).next;
    abandons(cell.store().clone())();
    cell.fixture.world.volume(lost.active, in_use());
    let owner = instance(lost.owner.get());
    cell.fixture.world.detach(lost.active, owner);
    outstanding(&mut cell, &[standby, third], "a second standby");
    land(&mut cell, from);
    cell.fixture.world.faults.detach.clear();
    settles(&mut cell, "a second standby");
    let successor = cell.shard(1).owner;
    assert_ne!(successor, lost.owner);
    let entry = cell.volume(1).live(successor);
    assert!(entry.is_some_and(|seq| seq >= next), "a new attach entry");
    cell.clean();
}

fn names(store: Shared, spare: VolumeId, host: Host) -> Peer {
    Box::new(move || {
        let mut peer = Reconciler::new(reconciler_client(&store));
        let attached = peer.record_attach(spare, host, ERA).unwrap();
        let record: ShardRecord = stored(&store, Key::Shard(shard(1)));
        let target = Target::of(&record);
        peer.add_spare(shard(1), target, &attached).unwrap();
    })
}

fn bars(store: Shared, standby: Host) -> Peer {
    Box::new(move || {
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(&store));
        let record: ShardRecord = stored(&store, Key::Shard(shard(1)));
        let (target, spare) = (Target::of(&record), record.spare.unwrap());
        let witness = peer.displacement(&gate, shard(1), target, spare, &[], &[]);
        let barred = peer.bar(&gate, &witness.unwrap()).unwrap();
        let named = [instance(standby.get())];
        peer.end_named(&gate, &barred, &named).unwrap();
    })
}

#[test]
fn a_naming_inside_the_mark_s_step_leaves_the_takeover_its_way_and_a_lost_standby_its_successor() {
    for standby_lost in [false, true] {
        let Marking {
            mut cell,
            lost,
            spare,
        } = mark_due();
        cell.fixture.waiting = true;
        let (owner, standby) = (lost.owner, lost.standby.unwrap());
        let survey = nominated_survey(&mut cell, standby);
        let naming = names(cell.store().clone(), spare, owner);
        *cell.hook.borrow_mut() = Some((Key::Volume(lost.active), naming));
        let from = cell.fixture.world.events().len();
        cell.actuate(&survey);
        cell.after_actuate();
        assert!(cell.hook.borrow().is_none(), "the naming");
        assert!(marked(&cell.volume(1), owner), "the mark stands");
        assert_eq!(cell.shard(1).spare, Some((spare, owner)));
        let world = &mut cell.fixture.world;
        world.volume(spare, in_use());
        world.attach(spare, instance(owner.get()));
        for _ in 0..4 {
            assert_eq!(turn(&mut cell).detaches, []);
            assert!(!flipped(&cell, &lost));
        }
        cell.fixture.world.volume(lost.active, in_use());
        match standby_lost {
            true => cell.lose(standby.get()),
            false => assert_eq!(takes(&cell, standby), Some(Took::Serves)),
        }
        let successors = settles(&mut cell, &format!("standby lost {standby_lost}"));
        let new = successors.iter().filter(|&&host| host != standby).count();
        assert_eq!(new, usize::from(standby_lost), "{successors:?}");
        let sent = detached_since(&cell, from);
        let successor = cell.shard(1).owner;
        assert!(!sent.contains(&(lost.active, successor)), "{sent:?}");
        assert!(!flipped(&cell, &lost));
    }
}

#[test]
fn a_mark_that_reads_the_volume_behind_the_barrier_finds_the_spare_it_named() {
    let step = |peer: Option<usize>| {
        let Marking {
            mut cell,
            lost,
            spare,
        } = mark_due();
        let (owner, standby) = (lost.owner, lost.standby.unwrap());
        let survey = nominated_survey(&mut cell, standby);
        let key = Key::Volume(lost.active);
        let count = Rc::new(std::cell::Cell::new(0));
        match peer {
            None => count_reads(&cell.faults, key, count.clone()),
            Some(skip) => {
                let naming = names(cell.store().clone(), spare, owner);
                let barring = bars(cell.store().clone(), standby);
                let both: Peer = Box::new(move || {
                    naming();
                    barring();
                });
                before_nth_read(&cell.faults, key, skip, both);
            }
        }
        cell.actuate(&survey);
        let armed = cell.faults.borrow_mut().before.take().is_some();
        assert_eq!(armed, peer.is_none(), "the peer's step");
        let held = cell.volume(1);
        (count.get(), marked(&held, owner), latest(&held, standby))
    };
    let (reads, control, _) = step(None);
    assert!(control, "with no naming the mark commits");
    let (_, raced, standby) = step(Some(reads - 1));
    assert_eq!(standby, Some(EventKind::Ended), "the barrier's end");
    assert!(!raced, "a mark beside a named spare and an ended standby");
}

struct Freed {
    gone_us: u64,
    over_us: u64,
    asked_us: u64,
}

fn standby_freed(cell: &mut Cell, standby: Host, case: &str) -> Freed {
    let (mut over, mut asked) = (None, 0);
    for _ in 0..ROUNDS {
        let (at, from) = (cell.now_us, cell.fixture.world.events().len());
        if cell.shard(1).spare.is_none() {
            over.get_or_insert(at);
        }
        round(cell);
        let own = |(_, host): &(VolumeId, Host)| *host == standby;
        if detached_since(cell, from).iter().any(own) {
            asked = at;
        }
        if latest(&cell.volume(1), standby) == Some(EventKind::Gone) {
            return Freed {
                gone_us: at,
                over_us: over.expect("the attempt ended"),
                asked_us: asked,
            };
        }
        assert_eq!(cell.volume(1).live(standby), None, "{case}: a new entry");
    }
    panic!("{case}: no gone mark in {ROUNDS} rounds");
}

#[test]
fn a_named_host_s_entry_goes_two_settled_listings_behind_the_start_of_every_request() {
    let unanswered = DetachFault::Unknown { detached: false };
    let landed = DetachFault::Unknown { detached: true };
    for (case, fault, other_loop) in [
        ("a request that is lost", unanswered, false),
        (
            "a request that is answered late",
            DetachFault::Lingers,
            false,
        ),
        ("another loop's request that lands at once", landed, true),
        ("another loop's request that is lost", unanswered, true),
    ] {
        let (mut cell, lost, standby) = barrier_due();
        let mut second = Cell::open(
            &cell.fixture,
            &cell.faults,
            &cell.hook,
            &cell.after,
            &cell.bounds,
        );
        let bounds = cell.bounds.clone().with_calls(1);
        (cell.zone.bounds, cell.bounds) = (bounds.clone(), bounds);
        for _ in 0..2 {
            let directory = Ok(cell.fixture.directory());
            second.survey(directory, &mut cell.fixture.world, cell.now_us);
            cell.survey();
            cell.now_us += TICK_US;
        }
        cell.fixture.world.faults.detach.push_back(fault);
        let from = cell.fixture.world.events().len();
        let sent_us = cell.now_us;
        let step = turn(&mut cell);
        assert_eq!(step.detaches.len(), 1, "{case}: {:?}", step.step);
        assert_eq!(
            detached_since(&cell, from),
            [(lost.active, standby)],
            "{case}"
        );
        if other_loop {
            cell.zone = second;
        }
        abandons(cell.store().clone())();
        cell.fixture.world.volume(lost.active, in_use());
        let freed = standby_freed(&mut cell, standby, case);
        assert!(lists(&cell, lost.active, lost.owner), "{case}: it serves");
        let start_us = freed.asked_us.max(sent_us);
        let settled_us = 2 * SETTLE_US;
        assert!(freed.gone_us >= start_us + settled_us, "{case}");
        assert!(
            freed.gone_us >= freed.over_us + TICK_US + settled_us,
            "{case}: {} behind the attempt",
            freed.gone_us - freed.over_us
        );
        cell.clean();
    }
}

#[test]
fn a_loop_that_missed_a_whole_attempt_counts_the_settle_from_its_first_survey_behind_it() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    super::super::super::attached(&mut cell);
    let standby = lost.standby.unwrap();
    let (faults, hook, after) = (&cell.faults, &cell.hook, &cell.after);
    let mut second = Cell::open(&cell.fixture, faults, hook, after, &cell.bounds);
    for _ in 0..70 {
        let directory = Ok(cell.fixture.directory());
        second.survey(directory, &mut cell.fixture.world, cell.now_us);
        cell.survey();
        cell.now_us += TICK_US;
    }
    named(&mut cell);
    let from = cell.fixture.world.events().len();
    turn(&mut cell);
    assert!(detached_since(&cell, from).contains(&(lost.active, standby)));
    abandons(cell.store().clone())();
    cell.zone = second;
    cell.fixture.world.volume(lost.active, in_use());
    let freed = standby_freed(&mut cell, standby, "a missed attempt");
    let settled_us = TICK_US + 2 * SETTLE_US;
    assert!(
        freed.gone_us >= freed.over_us + settled_us,
        "{}",
        freed.gone_us - freed.over_us
    );
}

#[test]
fn a_receipt_that_opens_beside_a_takeover_s_fence_leaves_the_mark_at_its_time() {
    let mark_us = |opens: bool| {
        let (mut cell, owner) = fenced_cell();
        let standby = cell.shard(1).standby.unwrap();
        cell.lose(owner.get());
        let mut opened = !opens;
        for _ in 0..ROUNDS {
            let at = cell.now_us;
            nominated_tick(&mut cell, standby, FRESH_US);
            if marked(&cell.volume(1), owner) {
                assert!(opened, "the receipt opened ahead of the mark");
                return at;
            }
            if !opened && !cell.zone.clean.is_empty() {
                let (record, layout) = (cell.shard(1), crate::failover::sim::layout());
                open_with(&mut cell, &record, layout, true);
                opened = true;
            }
        }
        panic!("no mark in {ROUNDS} rounds");
    };
    assert_eq!(mark_us(true), mark_us(false));
}

#[test]
fn a_barrier_whose_volume_write_reads_unknown_sends_nothing_and_the_next_step_goes_on_from_the_record()
 {
    for commit in [false, true] {
        let (mut cell, lost, standby) = barrier_due();
        let volume = Key::Volume(lost.active);
        let from = cell.faults.borrow().effects();
        let mut faults = cell.faults.borrow_mut();
        (faults.survives, faults.at) = (true, Some((from + 2, Arm::Timeout { commit })));
        drop(faults);
        let commits = |cell: &Cell| cell.store().0.borrow().commit_count(&volume);
        let before = commits(&cell);
        let unknown = turn(&mut cell);
        assert_eq!(cell.faults.borrow().sites[from + 2], Site::Write(volume));
        assert_eq!(unknown.detaches, [], "{commit}");
        assert_eq!(verdict(&unknown), Some(Verdict::Wait(Reason::Unknown)));
        let ended = latest(&cell.volume(1), standby) == Some(EventKind::Ended);
        assert_eq!(ended, commit);
        let pairs_dropped = usize::from(commit);
        assert_eq!(commits(&cell), before + usize::from(commit) + pairs_dropped);
        let sites = cell.faults.borrow().effects();
        assert_eq!(turn(&mut cell).detaches.len(), 2, "{commit}");
        let faults = cell.faults.borrow();
        let again = faults.sites[sites..].contains(&Site::Write(volume));
        assert!(again, "a batch that detaches writes the record");
        drop(faults);
        assert_eq!(latest(&cell.volume(1), standby), Some(EventKind::Ended));
        flips(&mut cell, &lost, &format!("commit {commit}"));
    }
}

fn owner_restarts(store: Shared) -> Peer {
    Box::new(move || {
        let mut client = super::super::super::super::actuate::owner(&store);
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        client.bump(&read).unwrap();
    })
}

#[test]
fn an_owner_that_restarts_inside_the_attempt_keeps_its_entry_and_a_late_detach_hands_the_shard_over()
 {
    for place in [Place::BehindTheVolume, Place::BehindTheDetach] {
        let (mut cell, lost, standby, from) = stepped(place, owner_restarts);
        let record = cell.shard(1);
        assert_eq!(
            (record.owner, record.attempts),
            (lost.owner, lost.attempts + 1)
        );
        let sent = detached_since(&cell, from);
        assert_eq!(!sent.is_empty(), sent_behind(place), "{place:?}: {sent:?}");
        let held = cell.volume(1);
        assert_eq!(latest(&held, lost.owner), Some(EventKind::Attach));
        assert_eq!(latest(&held, standby), Some(EventKind::Ended));
        cell.restart();
        cell.fixture.world.volume(lost.active, in_use());
        land(&mut cell, from);
        cell.fixture.world.faults.detach.clear();
        let successors = settles(&mut cell, &format!("{place:?}"));
        let lost_device = sent.contains(&(lost.active, lost.owner));
        assert_eq!(!successors.is_empty(), lost_device, "{place:?} {sent:?}");
        assert!(!successors.contains(&standby), "{place:?}");
        assert!(!flipped(&cell, &lost), "{place:?}");
        cell.clean();
    }
}

fn withdrawing() -> (Cell, Lost, Host) {
    let (mut cell, lost, standby) = barrier_due();
    assert_eq!(turn(&mut cell).detaches.len(), 2);
    cell.restart();
    (cell, lost, standby)
}

fn attempt(cell: &Cell) -> u32 {
    receipt(cell, 1).unwrap().attempt
}

#[test]
fn a_withdrawal_waits_for_the_loss_run_s_count_of_healthy_ticks_past_the_stage_s_bound() {
    let (mut cell, lost, _) = withdrawing();
    let needed = loss_run(cell.bounds.config().loss_ticks);
    let bound = cell.now_us + TICK_US + 3 * SETTLE_US;
    cell.fixture.world.volume(lost.active, in_use());
    while cell.now_us < bound {
        assert_eq!(attempt(&cell), 1, "ahead of the bound");
        cell.fixture.world.volume(lost.active, in_use());
        let waited = verdict(&turn(&mut cell));
        let fence = Verdict::Alarm(Reason::Fence);
        assert!(waited.is_none_or(|waited| waited == fence), "{waited:?}");
        if cell.now_us + TICK_US >= bound {
            cell.fixture.world.volume(lost.active, unvalued());
        }
    }
    for tick in 0..24 {
        let healthy = tick % needed != 0;
        let read = if healthy { in_use() } else { unvalued() };
        cell.fixture.world.volume(lost.active, read);
        turn(&mut cell);
        assert_eq!(attempt(&cell), 1, "a run of {} at {tick}", tick % needed);
    }
    cell.fixture.world.volume(lost.active, unvalued());
    turn(&mut cell);
    cell.fixture.world.volume(lost.active, in_use());
    let runs = (1..=needed).map(|run| {
        turn(&mut cell);
        (run, attempt(&cell))
    });
    let runs: Vec<_> = runs.collect();
    let expected = (1..=needed).map(|run| (run, 1 + u32::from(run == needed)));
    assert_eq!(runs, expected.collect::<Vec<_>>());
    assert_eq!(cell.shard(1).spare, None);
    assert!(settles(&mut cell, "withdrawn").len() <= 1);
}

#[test]
fn a_flip_and_a_withdrawal_of_two_loops_commit_once_and_the_loser_reads_the_winner() {
    let mut ticks = 0;
    let (mut control, lost, _) = withdrawing();
    control.fixture.world.volume(lost.active, in_use());
    while attempt(&control) == 1 {
        turn(&mut control);
        ticks += 1;
        assert!(ticks < ROUNDS, "no withdrawal");
    }
    for flips_first in [false, true] {
        let (mut cell, lost, standby) = withdrawing();
        cell.fixture.world.volume(lost.active, in_use());
        for _ in 1..ticks {
            turn(&mut cell);
        }
        assert_eq!(attempt(&cell), 1);
        let store = cell.store().clone();
        let parked = parked_peer_flip(store.clone());
        assert_eq!(parked, Err(ReconcileError::Store(StoreError::Unknown)));
        if flips_first {
            let (released, lands) = releases(&cell);
            *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), lands));
            let refused = turn(&mut cell);
            assert!(matches!(released.borrow()[..], [Written::Committed(_)]));
            assert!(verdict(&refused).is_some_and(|step| step != Verdict::Advance));
            assert_eq!(attempt(&cell), 1, "the receipt stays with the flip");
            for _ in 0..4 {
                turn(&mut cell);
            }
            super::super::flipped_once(&cell, &lost);
            continue;
        }
        turn(&mut cell);
        assert_eq!(attempt(&cell), 2);
        let refused = [Written::NotCommitted(Refusal::Condition)];
        assert_eq!(store.release(), refused, "the flip behind the withdrawal");
        let successors = settles(&mut cell, "withdrawn");
        assert!(!successors.contains(&standby), "{successors:?}");
        assert!(!flipped(&cell, &lost));
    }
}

#[test]
fn a_volume_that_reads_lost_and_healthy_in_turn_spends_the_attempts_and_ends_at_their_bound() {
    let (mut cell, lost, _) = barrier_due();
    let max = cell.bounds.config().create_attempts_max;
    let mut made = Vec::new();
    for turned in 1..=max {
        assert_eq!(attempt(&cell), turned);
        cell.fixture.world.volume(lost.active, error());
        for _ in 0..ROUNDS {
            let named = receipt(&cell, 1).and_then(|held| held.phase.volume());
            if cell
                .shard(1)
                .spare
                .is_some_and(|(spare, _)| Some(spare) == named)
            {
                break;
            }
            turn(&mut cell);
        }
        made.push(cell.shard(1).spare.expect("the attempt's spare").0);
        turn(&mut cell);
        cell.restart();
        cell.fixture.world.volume(lost.active, in_use());
        settles(&mut cell, &format!("attempt {turned}"));
        assert_eq!(attempt(&cell), turned + 1);
    }
    made.sort_by_key(|volume| volume.as_str().to_owned());
    made.dedup();
    assert_eq!(made.len(), max as usize, "one volume for each attempt");
    let commits = |cell: &Cell| {
        cell.store()
            .0
            .borrow()
            .commit_count(&Key::Volume(lost.active))
    };
    for condition in [in_use(), error()] {
        cell.fixture.world.volume(lost.active, condition);
        cell.tick();
        let (created, written) = (cell.fixture.world.provider.created.len(), commits(&cell));
        for _ in 0..8 {
            let spent = verdict(&turn(&mut cell));
            assert_eq!(spent, Some(Verdict::Alarm(Reason::Attempts)));
        }
        assert_eq!(cell.fixture.world.provider.created.len(), created);
        assert_eq!(commits(&cell), written, "no further end");
        assert_eq!(cell.shard(1).spare, None);
    }
    let standby = cell.shard(1).standby.unwrap();
    plant_record(&cell, lost.active, |held| {
        let entry = held.events.iter_mut().rfind(|entry| entry.host == standby);
        entry.unwrap().kind = EventKind::Ended;
    });
    let part = part_tick(&mut cell).part;
    assert_eq!(part.needs, [1, 0], "the spent attempt serves no need");
}

struct NoDevice;

impl takeover::Device for NoDevice {
    fn start(&mut self) -> Result<(), Driver> {
        Err(Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        Err(Failed(None))
    }

    fn set_host_id(&mut self, _exhid: Exhid) -> Result<(), Failed> {
        Err(Failed(None))
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Err(Failed(None))
    }

    fn register(&mut self, _own: Pair) -> Result<(), Failed> {
        Err(Failed(None))
    }

    fn preempt(&mut self, _preempt: LineagePreempt) -> Result<(), Failed> {
        Err(Failed(None))
    }
}

type Swapped = Rc<RefCell<Option<Option<Check>>>>;

fn swaps(cell: &Cell, standby: Host, swapped: Swapped) -> Peer {
    let (record, held) = (cell.shard(1), cell.volume(1));
    let pair = held.enrolled(standby).expect("the standby's pair");
    let local = local_of(standby, held.volume, pair);
    let (restart, store) = (restart_of(cell, standby), cell.store().clone());
    Box::new(move || {
        let witness = Revalidated {
            shard: shard(1),
            target: Target::of(&record),
            until_us: u64::MAX,
        };
        let mut client = Client::open(store, MemLog::default()).unwrap();
        let unread = crate::failover::takeover::tests::UNREAD;
        let takeover = Takeover::nominated(restart, &witness, 0, unread).unwrap();
        let refused = takeover.run(&mut client, &local, &mut NoDevice);
        let refused = refused.expect_err("a takeover with no device");
        let committed = refused.recovery.is_some();
        *swapped.borrow_mut() = Some((!committed).then_some(refused.check));
    })
}

#[test]
fn the_barrier_s_volume_write_and_the_takeover_s_compare_and_swap_commit_in_one_order() {
    for place in PLACES {
        let (mut cell, lost, survey) = parked_mark();
        let standby = lost.standby.unwrap();
        let swapped = Swapped::default();
        let (released, lands) = releases(&cell);
        let swap = swaps(&cell, standby, swapped.clone());
        let both: Peer = Box::new(move || {
            lands();
            swap();
        });
        let from = cell.fixture.world.events().len();
        if place != Place::BehindTheStep {
            place.arm(&mut cell, lost.active, both);
            cell.actuate(&survey);
        } else {
            cell.actuate(&survey);
            both();
        }
        Place::runs_left(&cell);
        assert!(Place::ran(&cell), "{place:?}: the takeover ran");
        let sent = detached_since(&cell, from);
        let swapped = swapped.borrow().clone().expect("the takeover ran");
        if passed_the_volume(place) {
            let refused = [Written::NotCommitted(Refusal::Condition)];
            assert_eq!(released.borrow()[..], refused, "{place:?}: the mark");
            assert_eq!(swapped, Some(Check::Local(Local::Ended)), "{place:?}");
            assert_eq!(cell.shard(1).owner, lost.owner, "{place:?}");
            assert_eq!(sent, [(lost.active, standby)], "{place:?}");
        } else {
            assert_eq!(swapped, None, "{place:?}: the compare-and-swap commits");
            assert_eq!(cell.shard(1).owner, standby, "{place:?}");
            assert_eq!(sent, [], "{place:?}: a detach of the new tenure");
            assert!(cell.volume(1).live(standby).is_some(), "{place:?}");
        }
    }
}

#[test]
fn a_loop_that_stands_still_behind_its_barrier_while_another_hands_the_shard_over_sends_no_detach()
{
    let gate = StandbyGate::qualified();
    let paired = || {
        let (mut ahead, lost, standby) = barrier_due();
        let (faults, hook, after) = (Faults::default(), Hook::default(), After::default());
        let mut stalled = Cell::open(&ahead.fixture, &faults, &hook, &after, &ahead.bounds);
        let world = &mut ahead.fixture.world;
        world.volume(lost.active, unvalued());
        for reads in [error(), error(), error()] {
            ahead.survey();
            let world = &mut ahead.fixture.world;
            world.volume(lost.active, reads);
            let directory = Ok(ahead.fixture.directory());
            stalled.survey(directory, &mut ahead.fixture.world, ahead.now_us);
            ahead.now_us += TICK_US;
        }
        let directory = Ok(ahead.fixture.directory());
        let survey = stalled.survey(directory, &mut ahead.fixture.world, ahead.now_us);
        let mut seen = World::new(ahead.fixture.world.zone);
        seen.volumes = ahead.fixture.world.volumes.clone();
        (ahead, lost, standby, stalled, after, survey, seen)
    };
    let detaches = |world: &World| {
        let events = world.events();
        let sent = |event: &&Event| matches!(event, Event::Detach(..));
        events.iter().filter(sent).count()
    };
    let (ahead, _, _, mut control, _, survey, mut seen) = paired();
    let ran = control.actuate(&gate, &survey, ahead.now_us, &mut seen);
    assert!(ran.is_ok());
    assert_eq!(detaches(&seen), 2, "with no standstill");
    let (ahead, lost, standby, mut stalled, after, survey, mut seen) = paired();
    let now_us = ahead.now_us;
    let (ahead, clock) = (Rc::new(RefCell::new(ahead)), seen.clock.clone());
    let other = ahead.clone();
    let stands_still: Peer = Box::new(move || {
        let mut other = other.borrow_mut();
        let from = other.now_us;
        abandons(other.store().clone())();
        let world = &mut other.fixture.world;
        world.volume(lost.active, in_use());
        world.detach(lost.active, instance(lost.owner.get()));
        world.detach(lost.active, instance(standby.get()));
        let successors = settles(&mut other, "beside a loop that stands still");
        assert_eq!(successors.len(), 1, "{successors:?}");
        let stood = other.now_us - from;
        clock.set(clock.get().map(|now| now + stood));
    });
    let active = ahead.borrow().shard(1).active;
    *after.borrow_mut() = Some((Key::Volume(active), stands_still));
    let clock = Standing(now_us, seen.clock.clone());
    let ran = stalled.actuate(&gate, &survey, clock, &mut seen);
    assert!(ran.is_ok());
    assert!(after.borrow().is_none(), "the standstill");
    assert_eq!(detaches(&seen), 0, "a detach behind the handover");
    assert!(whole(&ahead.borrow()));
}

#[test]
fn an_enrollment_beside_a_pending_receipt_leaves_the_row_that_the_attempt_s_flip_owes() {
    let (mut cell, lost, standby) = barrier_due();
    abandons(cell.store().clone())();
    cell.fixture.world.volume(lost.active, in_use());
    turn(&mut cell);
    assert_eq!(receipt(&cell, 1).unwrap().phase, Phase::Open);
    cell.drops = false;
    cell.lose(standby.get());
    plant_record(&cell, lost.active, |held| {
        while held.events.len() < MAX_EVENTS - 1 {
            held.push(EventKind::Detach, crate::failover::sim::host(910), ERA);
        }
    });
    let before = cell.volume(1);
    let mut closed = false;
    for _ in 0..40 {
        let (survey, _) = cell.tick();
        let plan = survey.plan();
        let entry = plan.shards.iter().find(|plan| plan.shard == shard(1));
        closed |= entry.is_some_and(|plan| plan.closed == Some(Closed::EntryCap));
        assert_eq!(cell.volume(1).next, before.next, "no new attach entry");
    }
    assert!(closed, "the plan names the record's bound");
    cell.fixture.world.volume(lost.active, error());
    for _ in 0..ROUNDS {
        if flipped(&cell, &lost) {
            break;
        }
        turn(&mut cell);
    }
    assert!(flipped(&cell, &lost), "the attempt's flip finds its rows");
}

type Handed = Rc<RefCell<Vec<Result<(), Option<StoreError>>>>>;

struct Transfer {
    client: Client<Shared, MemLog>,
    session: Session,
    to: Host,
}

impl Transfer {
    fn of(cell: &Cell, to: Host) -> Self {
        let checkpoint = crate::failover::takeover::tests::shard_record().checkpoint;
        plant_shard(cell, |record| record.checkpoint = checkpoint);
        let mut client = super::super::super::super::actuate::owner(cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let session = Session::activate(client.bump(&read).unwrap()).unwrap();
        Self {
            client,
            session,
            to,
        }
    }

    fn reads(&mut self) -> Option<Read<ShardRecord>> {
        let read = (self.client).read::<ShardRecord>(Key::Shard(shard(1)));
        let read = read.unwrap();
        let admitted = admits_transfer(&mut self.client, read.value(), self.to, None);
        admitted.is_ok().then_some(read)
    }

    fn writes(&mut self, read: Option<Read<ShardRecord>>) -> Result<(), Option<StoreError>> {
        let gate = StandbyGate::qualified();
        let outgoing = Outgoing::of(&self.session);
        let read = read.ok_or(None)?;
        let written = self.client.transfer(&gate, &read, &outgoing, self.to);
        written.map(drop).map_err(Some)
    }
}

#[test]
fn a_planned_transfer_and_a_loss_attempt_commit_in_one_order_whichever_writes_first() {
    for place in PLACES {
        let handed = Handed::default();
        let seen = handed.clone();
        let (mut cell, lost, standby) = barrier_due();
        let mut transfer = Transfer::of(&cell, standby);
        let then: Peer = Box::new(move || {
            let read = transfer.reads();
            seen.borrow_mut().push(transfer.writes(read));
        });
        if place != Place::BehindTheStep {
            place.arm(&mut cell, lost.active, then);
            turn(&mut cell);
        } else {
            turn(&mut cell);
            then();
        }
        assert!(Place::ran(&cell), "{place:?}");
        assert_eq!(handed.borrow()[..], [Err(None)], "{place:?}: its own read");
        assert_eq!(cell.shard(1).owner, lost.owner, "{place:?}");
        flips(&mut cell, &lost, &format!("{place:?}"));
    }
    for writes_first in [false, true] {
        let (mut cell, lost) = lost_zone();
        let standby = lost.standby.unwrap();
        let spare = super::super::super::attached(&mut cell);
        let mut transfer = Transfer::of(&cell, standby);
        let read = transfer.reads();
        assert!(read.is_some(), "no spare is named");
        let target = Target::of(&cell.shard(1));
        let mut naming = peer(&cell);
        let attached = naming.record_attach(spare, lost.owner, ERA).unwrap();
        if writes_first {
            assert_eq!(transfer.writes(read), Ok(()));
            let named = naming.add_spare(shard(1), target, &attached).map(drop);
            assert_eq!(named, Err(ReconcileError::Stale), "the earlier tenure's");
            assert_eq!(cell.shard(1).owner, standby);
            continue;
        }
        naming.add_spare(shard(1), target, &attached).unwrap();
        let written = transfer.writes(read);
        let refused = StoreError::Refused(Refusal::Condition);
        assert_eq!(written, Err(Some(refused)));
        assert_eq!(cell.shard(1).owner, lost.owner);
    }
}

#[test]
fn a_late_detach_behind_an_abandon_finds_the_named_standby_out_of_every_takeover() {
    late_detach(|cell, _| {
        abandons(cell.store().clone())();
        let next = receipt(cell, 1).unwrap();
        let opened = (next.attempt, next.phase, next.fence);
        assert_eq!(opened, (2, Phase::Open, None));
    });
}

#[test]
fn a_late_detach_behind_a_rejected_replacement_finds_the_named_standby_out_of_every_takeover() {
    late_detach(|cell, spare| {
        cell.fixture.world.attach(spare, foreign_instance());
        let step = turn(cell);
        assert_eq!(verdict(&step), Some(Verdict::Alarm(Reason::Foreign)));
        let left = receipt(cell, 1).unwrap();
        assert_eq!((left.attempt, left.phase), (1, Phase::Created(spare)));
    });
}

#[test]
fn a_rejection_between_a_survey_s_shard_and_receipt_reads_leaves_the_lost_standby_a_successor() {
    late_detach(|cell, _| {
        let rejected = rejects(cell.store().clone());
        cell.faults.borrow_mut().before = Some((Key::Replacement(shard(1)), rejected));
        let survey = cell.survey();
        assert!(cell.faults.borrow().before.is_none(), "the rejection ran");
        let view = survey.observation().zone.as_ref().unwrap();
        let own = view.shards.iter().find(|held| held.shard == shard(1));
        let read = own.unwrap().records.as_ref().unwrap().as_ref().unwrap();
        assert!(read.record.spare.is_some(), "the shard record ahead of it");
        cell.now_us += TICK_US;
    });
}

fn late_detach(ends: impl FnOnce(&mut Cell, VolumeId)) {
    let (mut cell, lost, standby) = barrier_due();
    let lingers = vec![DetachFault::Lingers; 2];
    cell.fixture.world.faults.detach.extend(lingers);
    let from = cell.fixture.world.events().len();
    turn(&mut cell);
    assert!(detached_since(&cell, from).contains(&(lost.active, standby)));
    let spare = cell.shard(1).spare.unwrap().0;
    ends(&mut cell, spare);
    assert_eq!(cell.shard(1).spare, None);
    cell.fixture.world.volume(lost.active, in_use());
    let owner = instance(lost.owner.get());
    cell.fixture.world.detach(lost.active, owner);
    cell.drops = false;
    for _ in 0..ROUNDS / 7 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let held = cell.volume(1);
        assert!(!marked(&held, lost.owner), "a mark for an ended standby");
        assert_eq!(held.live(standby), None, "{outcomes:?}");
        if cell.shard(1).standby != Some(standby) {
            break;
        }
        assert_ne!(takes(&cell, standby), Some(Took::Serves));
    }
    land(&mut cell, from);
    cell.fixture.world.faults.detach.clear();
    let successors = settles(&mut cell, "behind the late detach");
    assert!(!successors.is_empty() && !successors.contains(&standby));
    assert!(lists(&cell, lost.active, cell.shard(1).owner));
}

#[test]
fn a_step_whose_clock_fails_to_read_leaves_no_fence_mark_that_a_restarted_loop_waits_on() {
    for stood in [None, Some(TICK_US)] {
        let (mut cell, lost, standby) = barrier_due();
        cell.fixture.world.clock.set(stood);
        let step = turn(&mut cell);
        assert_eq!(step.detaches, []);
        assert_eq!(verdict(&step), Some(Verdict::Wait(Reason::Overrun)));
        assert_eq!(receipt(&cell, 1).unwrap().fence, None);
        assert!(cell.volume(1).live(standby).is_some(), "no end");
        cell.restart();
        let owner = instance(lost.owner.get());
        cell.fixture.world.detach(lost.active, owner);
        let mut rounds = 0..ROUNDS;
        loop {
            assert!(rounds.next().is_some(), "the awaited flip holds the fence");
            cell.fixture.world.volume(lost.active, unvalued());
            if round(&mut cell) == Some(standby) {
                break;
            }
        }
        assert!(lists(&cell, lost.active, standby));
    }
}

#[test]
fn a_takeover_that_serves_and_drops_the_former_pair_inside_the_last_check_takes_no_detach() {
    let displaced = |cell: &Cell| Key::Volume(cell.shard(1).active);
    let reads = relisted_step_reads(displaced);
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let successor = cell.shard(1).standby.unwrap();
    let (store, former) = (cell.store().clone(), lost.owner);
    let takes_over = same_volume_takeover(store.clone());
    let served: Peer = Box::new(move || {
        plant_stored(&store, lost.active, |held| {
            let at = held.live(former).unwrap();
            let entry = held.events.iter_mut().find(|entry| entry.seq == at);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(former.get())));
            held.push(EventKind::Detach, former, ERA).unwrap();
            assert!(held.deposed(former).is_some());
        });
        takes_over();
        plant_stored(&store, lost.active, |held| {
            held.pairs.retain(|pair| pair.host != former);
            assert!(held.deposed(former).is_none(), "the pair is dropped");
        });
    });
    before_nth_read(&cell.faults, displaced(&cell), reads - 1, served);
    let step = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the takeover ran");
    assert_eq!(cell.shard(1).owner, successor);
    assert_eq!(step.detaches, [], "a detach behind the takeover");
}

#[test]
fn the_barrier_s_end_refuses_a_witness_that_read_the_owner_s_mark_and_the_last_check_a_moved_record()
 {
    let gate = StandbyGate::qualified();
    let (cell, lost, standby) = barrier_due();
    let bound = instance(standby.get());
    let witness = |cell: &Cell| {
        let record = cell.shard(1);
        let (target, spare) = (Target::of(&record), record.spare.unwrap());
        let read = peer(cell).displacement(&gate, shard(1), target, spare, &[], &[]);
        read.unwrap()
    };
    let barred = peer(&cell).bar(&gate, &witness(&cell)).unwrap();
    let held = cell.volume(1);
    let owner = [instance(lost.owner.get())];
    let owned = peer(&cell).end_named(&gate, &barred, &owner).unwrap();
    assert_eq!(cell.volume(1), held, "the owner's entry stays live");
    let moved = Err(ReconcileError::Conflict);
    let again = peer(&cell).end_named(&gate, &barred, &[bound]);
    assert_eq!(again.map(drop), moved, "the first batch moved the version");
    let ended = peer(&cell).end_named(&gate, owned.witness(), &[bound]);
    let ended = ended.unwrap();
    assert_eq!(peer(&cell).barred_stands(&gate, &ended), Ok(()));
    assert_eq!(peer(&cell).barred_stands(&gate, &owned), moved);
    plant_record(&cell, lost.active, |_| {});
    assert_eq!(peer(&cell).barred_stands(&gate, &ended), moved);
    let (cell, lost, standby) = barrier_due();
    takeover_marks(&cell, &lost);
    let marked = peer(&cell).bar(&gate, &witness(&cell)).unwrap();
    let held = cell.volume(1);
    let refused = peer(&cell).end_named(&gate, &marked, &[instance(standby.get())]);
    assert_eq!(refused.map(drop), Err(ReconcileError::Conflict));
    assert_eq!(cell.volume(1), held, "an end beside the owner's mark");
}

#[test]
fn a_gone_host_whose_relisted_instance_an_attempt_detached_attaches_a_settle_time_behind_it() {
    let (mut cell, lost, standby) = barrier_due();
    let third = free_host(&cell, &[]);
    let bound = instance(third.get());
    plant_record(&cell, lost.active, |held| {
        held.push(EventKind::Gone, third, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(bound);
    });
    let store = cell.store().clone();
    let (faults, hook, after) = (&cell.faults, &cell.hook, &cell.after);
    let mut second = Cell::open(&cell.fixture, faults, hook, after, &cell.bounds);
    for _ in 0..70 {
        let directory = Ok(cell.fixture.directory());
        second.survey(directory, &mut cell.fixture.world, cell.now_us);
        cell.survey();
        cell.now_us += TICK_US;
    }
    cell.fixture.world.attach(lost.active, bound);
    let from = cell.fixture.world.events().len();
    turn(&mut cell);
    assert!(detached_since(&cell, from).contains(&(lost.active, third)));
    cell.zone = second;
    for host in (1..=cell.fixture.hosts).filter_map(Host::new) {
        if ![lost.owner, third].contains(&host) {
            cell.lose(host.get());
        }
    }
    abandons(store)();
    cell.fixture.world.volume(lost.active, in_use());
    let over_us = cell.now_us;
    while cell.volume(1).live(third).is_none() {
        assert!(cell.now_us < over_us + 6 * SETTLE_US, "no attach entry");
        round(&mut cell);
    }
    let entered_us = cell.now_us - TICK_US;
    assert!(
        entered_us >= over_us + TICK_US + SETTLE_US,
        "{} behind the attempt",
        entered_us - over_us
    );
    assert_eq!(cell.volume(1).live(standby), None, "the ended standby");
}

#[path = "replace_withdrawal.rs"]
mod withdrawal;

#[path = "reclaim_order.rs"]
mod reclaim_order;
