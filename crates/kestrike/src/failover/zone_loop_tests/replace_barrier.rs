//! The fixture drives shard 1's loss flip through its `Replace` step.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::reconcile::{
    Binding, Displacement, Fence, Flip, ReconcileError, Reconciler, Settle, StandbyGate,
    StandbyRefusal,
};
use crate::failover::records::{
    EventKind, Host, Namespace, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::replace::Replaced;
use crate::storage::store::sim::{Arm, AsReconciler, MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome as Written, Refusal, Store, StoreError, Unavailable, Write,
};

use super::super::actuate::{Cell, plant_record, reconciler_client, shard, stored};
use super::super::directory::instance;
use super::super::observe::{S, in_use};
use super::super::owed::abandoned;
use super::super::reclaim::rebind;
use super::super::turns::replace_of;
use super::super::world::{Event, World};
use super::{FLIP_TICKS, Lost, flipped, lost_zone, named, record_of};

const SETTLE_US: u64 = 300 * S;

struct Turn {
    at: u64,
    step: Option<Outcome>,
    detaches: Vec<(VolumeId, InstanceId)>,
}

fn turn(cell: &mut Cell) -> Turn {
    let (at, from) = (cell.now_us, cell.fixture.world.events().len());
    let (_, outcomes) = cell.tick();
    let events = cell.fixture.world.events();
    let detaches = events[from..].iter().filter_map(|event| match *event {
        Event::Detach(volume, instance) => Some((volume, instance)),
        _ => None,
    });
    Turn {
        at,
        step: replace_of(&outcomes, 1),
        detaches: detaches.collect(),
    }
}

fn verdict(turn: &Turn) -> Option<Verdict> {
    turn.step.map(|step| step.verdict)
}

fn turns_to_flip(cell: &mut Cell, lost: &Lost) -> Vec<Turn> {
    let mut turns = Vec::new();
    while turns.len() < FLIP_TICKS && !flipped(cell, lost) {
        turns.push(turn(cell));
    }
    assert!(flipped(cell, lost), "no flip within {FLIP_TICKS} ticks");
    turns
}

fn flipped_once(cell: &Cell, lost: &Lost) {
    assert_eq!(cell.shard(1).generation.get(), lost.generation.get() + 1);
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    assert_eq!(record_of(cell, lost.active).state, VolumeState::Retired);
}

fn stage_limit(zone: &super::super::actuate::Loop) -> u64 {
    let from = zone.stage_from(shard(1));
    from.expect("the loop counts shard 1's loss stage") + 3 * SETTLE_US
}

fn flip_tick() -> (Cell, Lost) {
    flip_tick_over(|_, _| {})
}

fn flip_tick_beside_a_live_standby() -> (Cell, Lost) {
    let (cell, lost) = flip_tick_over(|cell, lost| {
        let standby = lost.standby.expect("the lost zone names a standby");
        let world = &mut cell.fixture.world;
        world.detach(lost.active, instance(standby.get()));
    });
    assert!(
        record_of(&cell, lost.active)
            .live(lost.standby.unwrap())
            .is_some()
    );
    (cell, lost)
}

fn flip_tick_over(ahead: impl FnOnce(&mut Cell, &Lost)) -> (Cell, Lost) {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    ahead(&mut cell, &lost);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        let waited = turn(&mut cell);
        assert_eq!(verdict(&waited), Some(Verdict::Wait(Reason::Settling)));
    }
    (cell, lost)
}

fn own_events(held: &VolumeRecord, host: Host) -> Vec<(EventKind, Option<InstanceId>)> {
    let own = held.events.iter().filter(|event| event.host == host);
    own.map(|event| (event.kind, event.instance)).collect()
}

type Bound = Rc<RefCell<Option<Result<(), ReconcileError>>>>;

fn peer_binder(cell: &Cell, volume: VolumeId, third: Host, bound: Bound) -> Box<dyn FnOnce()> {
    let (store, hosts, bounds) = (
        cell.store().clone(),
        cell.fixture.hosts,
        *cell.bounds.bounds(),
    );
    Box::new(move || {
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(&store));
        let peers: Vec<Peer> = (1..=hosts)
            .map(|n| Peer {
                host: host(n),
                instance: instance(n),
            })
            .collect();
        let binding = Binding {
            instance: instance(third.get()),
            unbound: &peers,
            listing: None,
            stated: &[],
        };
        let era = crate::failover::records::ERA;
        let recorded = peer.record_standby(&gate, shard(1), volume, third, era, &bounds, &binding);
        *bound.borrow_mut() = Some(recorded.map(drop));
    })
}

fn unrecorded(cell: &Cell, volume: VolumeId) -> Host {
    let held = record_of(cell, volume);
    let mut hosts = (1..=cell.fixture.hosts).map(host);
    hosts
        .find(|&other| own_events(&held, other).is_empty())
        .unwrap()
}

#[test]
fn a_peer_binder_inside_the_flip_s_step_and_the_flip_never_both_commit() {
    for (site, ahead) in [("the shard commit", true), ("the displaced write", false)] {
        let (mut cell, lost) = flip_tick();
        let third = unrecorded(&cell, lost.active);
        let bound = Bound::default();
        let key = match ahead {
            true => Key::Shard(shard(1)),
            false => Key::Volume(lost.active),
        };
        let binder = peer_binder(&cell, lost.active, third, bound.clone());
        *cell.hook.borrow_mut() = Some((key, binder));
        turn(&mut cell);
        assert!(cell.hook.borrow().is_none(), "{site}: the hook ran");
        let recorded = bound.borrow_mut().take().expect("the binder ran");
        let flips = cell.store().0.borrow().flips.len();
        assert!(
            recorded.is_err() || flips == 0,
            "{site}: the binder's record_standby returned {recorded:?} beside {flips} flip"
        );
        assert_eq!(
            recorded,
            Err(ReconcileError::Conflict),
            "{site}: SPARE-CLOSES-ATTACH refuses the binder ahead of its volume write"
        );
        let entry = own_events(&record_of(&cell, lost.active), third);
        assert_eq!(entry, [], "{site}: the refused binder wrote no entry");
        turns_to_flip(&mut cell, &lost);
        flipped_once(&cell, &lost);
        let closed = own_events(&record_of(&cell, lost.active), third);
        assert_eq!(
            closed,
            [],
            "{site}: the retired record holds no entry of the binder's host"
        );
    }
}

fn park(cell: &Cell, key: Key) {
    let store = cell.store().clone();
    let parked: Box<dyn FnOnce()> = Box::new(move || store.schedule(Arm::Hold));
    *cell.hook.borrow_mut() = Some((key, parked));
}

fn shard_commits(cell: &Cell) -> usize {
    cell.store().0.borrow().commit_count(&Key::Shard(shard(1)))
}

#[test]
fn a_relisting_under_an_operator_hold_writes_the_barrier_ahead_of_a_parked_flip() {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let mut held = cell.fixture.listing.clone().unwrap();
    held.version += 1;
    held.zone_hold = true;
    cell.fixture.listing = Some(held);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let barred = turn(&mut cell);
    assert_eq!(verdict(&barred), None, "the hold schedules no Replace step");
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked flip commits behind the relisting under the hold"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_second_relisting_under_an_operator_hold_writes_the_barrier_again_ahead_of_a_parked_flip() {
    relisted_twice_under_a_hold(TICK_US, 2 * TICK_US);
}

/// The survey with no sighting follows the barrier by less than half a tick, so the two share a tick.
#[test]
fn an_empty_survey_inside_a_barrier_s_own_tick_parts_two_sightings() {
    relisted_twice_under_a_hold(S, TICK_US);
}

/// The times of the empty survey and of the second sighting stand behind the survey of the first barrier.
fn relisted_twice_under_a_hold(empty_us: u64, again_us: u64) {
    let (mut cell, lost) = flip_tick();
    operator_holds(&mut cell);
    let owner = instance(lost.owner.get());
    let before = shard_commits(&cell);
    cell.fixture.world.attach(lost.active, owner);
    let barred = turn(&mut cell);
    assert_eq!(verdict(&barred), None, "the hold schedules no Replace step");
    assert_eq!(shard_commits(&cell), before + 1, "the first relisting");
    cell.fixture.world.detach(lost.active, owner);
    cell.now_us = barred.at + empty_us;
    turn(&mut cell);
    assert_eq!(shard_commits(&cell), before + 1, "a tick with no sighting");
    parked_shard_write(cell.store().clone());
    cell.fixture.world.attach(lost.active, owner);
    cell.now_us = barred.at + again_us;
    let again = turn(&mut cell);
    assert_eq!(verdict(&again), None, "the hold schedules no Replace step");
    assert_eq!(shard_commits(&cell), before + 2, "the second relisting");
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "a flip parked behind the first barrier commits behind the second relisting"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_parked_flip_commit_meets_the_relisting_s_barrier_and_the_shard_flips_behind_two_new_listings()
{
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    assert_eq!(cell.store().0.borrow().parked().len(), 1);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let relisted = cell.now_us;
    let barred = turn(&mut cell);
    assert_eq!(barred.detaches, [(lost.active, owner)]);
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked flip commits behind the relisting"
    );
    assert!(!flipped(&cell, &lost));
    let turns = turns_to_flip(&mut cell, &lost);
    let flip = turns.last().unwrap();
    assert!(
        flip.at >= relisted + 2 * TICK_US + 2 * SETTLE_US,
        "{}",
        flip.at.saturating_sub(relisted)
    );
    flipped_once(&cell, &lost);
    cell.clean();
}

struct ParkShard(Shared);

impl Store for ParkShard {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        if matches!(key, Key::Shard(_)) {
            self.0.schedule(Arm::Hold);
        }
        self.0.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

fn parked_peer_flip(store: Shared) -> Result<Flip, ReconcileError> {
    let record: ShardRecord = stored(&store, Key::Shard(shard(1)));
    let client = Client::open(AsReconciler(ParkShard(store)), MemLog::default());
    let mut peer = Reconciler::new(client.unwrap());
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer.displacement(&gate, shard(1), target, named, &[], &[])?;
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    peer.flip_to(&gate, fence)
}

#[test]
fn a_second_loop_s_parked_flip_commit_meets_the_relisting_s_barrier() {
    let (mut cell, lost) = flip_tick();
    let flipped_by_peer = parked_peer_flip(cell.store().clone());
    assert_eq!(
        flipped_by_peer,
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let parked = cell.store().0.borrow().parked().clone();
    let keys: Vec<Key> = parked.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, [Key::Shard(shard(1))]);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let relisted = cell.now_us;
    let barred = turn(&mut cell);
    assert_eq!(barred.detaches, [(lost.active, owner)]);
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the second loop's parked flip commits behind the relisting"
    );
    assert!(!flipped(&cell, &lost));
    let turns = turns_to_flip(&mut cell, &lost);
    let flip = turns.last().unwrap();
    assert!(
        flip.at >= relisted + 2 * TICK_US + 2 * SETTLE_US,
        "{}",
        flip.at.saturating_sub(relisted)
    );
    flipped_once(&cell, &lost);
}

#[test]
fn a_parked_flip_commit_released_ahead_of_any_listing_commits_and_retires_the_marked_displaced_record()
 {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let expected = match cell.store().0.borrow().parked().front() {
        Some((Key::Shard(_), Write::Exact { expect, .. })) => *expect,
        parked => panic!("the parked write is {parked:?}"),
    };
    let stored = cell
        .store()
        .0
        .borrow()
        .current(&Key::Shard(shard(1)))
        .unwrap()
        .version;
    assert_eq!(
        stored, expected,
        "no shard write moved the version the parked write expects"
    );
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    let live = own_events(&record_of(&cell, lost.active), lost.owner);
    assert_eq!(
        live.last(),
        Some(&(EventKind::Attach, Some(owner))),
        "the mark keeps the owner's entry live until the retirement"
    );
    turn(&mut cell);
    flipped_once(&cell, &lost);
    let ended = own_events(&record_of(&cell, lost.active), lost.owner);
    assert_eq!(
        ended.last(),
        Some(&(EventKind::Ended, Some(owner))),
        "the retirement ends the owner's entry"
    );
}

fn written_back(store: Shared, key: Key) -> Box<dyn FnOnce()> {
    Box::new(move || {
        let mut other = reconciler_client(&store);
        match key {
            Key::Shard(_) => {
                let read = other.read::<ShardRecord>(key).unwrap();
                other.replace(&read, *read.value()).unwrap();
            }
            _ => {
                let read = other.read::<crate::failover::loss::Receipt>(key).unwrap();
                other.replace(&read, read.value().clone()).unwrap();
            }
        }
    })
}

#[test]
fn flip_to_refuses_a_witness_whose_shard_or_receipt_version_moved_with_no_write() {
    for key in [Key::Shard(shard(1)), Key::Replacement(shard(1))] {
        let (cell, _lost) = flip_tick();
        let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(cell.store()));
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let witness = peer
            .displacement(&gate, shard(1), target, named, &[], &[])
            .unwrap();
        written_back(cell.store().clone(), key)();
        let commits = |cell: &Cell| {
            let store = cell.store().0.borrow();
            let keys: Vec<Key> = store.keys().copied().collect();
            keys.iter()
                .map(|key| store.commit_count(key))
                .sum::<usize>()
        };
        let before = commits(&cell);
        let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
        let timing = Settle {
            requested: 0,
            settle: SETTLE_US,
        };
        let fence = Fence {
            witness: &witness,
            listings: &listings,
            timing,
        };
        assert_eq!(
            peer.flip_to(&gate, fence),
            Err(ReconcileError::Conflict),
            "{key:?}"
        );
        assert_eq!(commits(&cell), before, "{key:?}: flip_to writes nothing");
    }
}

/// A store that runs a peer's unchanged write-back of the record at `moved` ahead of each write to `at`, so that
/// record's version moves and its value stands.
struct Moved {
    store: Shared,
    at: Key,
    moved: Key,
}

impl Moved {
    fn at(store: &Shared, key: Key) -> Self {
        Self {
            store: store.clone(),
            at: key,
            moved: key,
        }
    }
}

impl Store for Moved {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        if *key == self.at {
            written_back(self.store.clone(), self.moved)();
        }
        self.store.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

#[test]
fn bar_returns_conflict_where_a_peer_moves_the_shard_or_the_receipt_version_behind_its_read() {
    for key in [Key::Shard(shard(1)), Key::Replacement(shard(1))] {
        let (cell, _lost) = flip_tick();
        let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
        let gate = StandbyGate::qualified();
        let store = AsReconciler(Moved::at(cell.store(), key));
        let mut peer = Reconciler::new(Client::open(store, MemLog::default()).unwrap());
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let witness = peer
            .displacement(&gate, shard(1), target, named, &[], &[])
            .unwrap();
        let barred = peer.bar(&gate, &witness).map(drop);
        assert_eq!(barred, Err(ReconcileError::Conflict), "{key:?}");
    }
}

#[test]
fn bar_refuses_a_witness_whose_shard_or_receipt_version_moved_ahead_of_its_read() {
    let keys = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
    for (moved, written) in [
        (None, [1, 1]),
        (Some(keys[0]), [0, 0]),
        (Some(keys[1]), [1, 0]),
    ] {
        let (cell, _lost) = flip_tick();
        let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
        let gate = StandbyGate::qualified();
        let mut peer = Reconciler::new(reconciler_client(cell.store()));
        let (target, named) = (Target::of(&record), record.spare.unwrap());
        let witness = peer
            .displacement(&gate, shard(1), target, named, &[], &[])
            .unwrap();
        if let Some(key) = moved {
            written_back(cell.store().clone(), key)();
        }
        let commits = |cell: &Cell| keys.map(|key| cell.store().0.borrow().commit_count(&key));
        let before = commits(&cell);
        let barred = peer.bar(&gate, &witness).map(drop);
        let refused = moved.map_or(Ok(()), |_| Err(ReconcileError::Conflict));
        assert_eq!(barred, refused, "{moved:?}");
        let after = commits(&cell);
        let counted = [after[0] - before[0], after[1] - before[1]];
        assert_eq!(
            counted, written,
            "{moved:?}: the commits of the shard record and of the receipt"
        );
    }
}

#[test]
fn bar_marked_writes_its_mark_into_an_unmarked_receipt_and_keeps_a_standing_one() {
    use crate::failover::loss::{FenceMark, Receipt};
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let gate = StandbyGate::qualified();
    let mut peer = super::peer(&cell);
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let mark = |origin_us| FenceMark {
        volume: lost.active,
        streak: 3,
        origin_us,
    };
    let witness = (peer.displacement(&gate, shard(1), target, named, &[], &[])).unwrap();
    let other = FenceMark {
        volume: named.0,
        ..mark(1)
    };
    let refused = peer.bar_marked(&gate, &witness, Some(other)).map(drop);
    assert_eq!(refused, Err(ReconcileError::Conflict));
    let unmarked: Receipt = stored(cell.store(), Key::Replacement(shard(1)));
    assert_eq!(unmarked.fence, None);
    let barred = peer.bar_marked(&gate, &witness, Some(mark(1))).unwrap();
    let marked: Receipt = stored(cell.store(), Key::Replacement(shard(1)));
    assert_eq!(marked.fence, Some(mark(1)));
    assert_eq!(
        Receipt {
            fence: None,
            ..marked.clone()
        },
        unmarked
    );
    (peer.bar_marked(&gate, &barred, Some(mark(2)))).unwrap();
    let kept: Receipt = stored(cell.store(), Key::Replacement(shard(1)));
    assert_eq!(kept.fence, Some(mark(1)), "the first mark stands");
}

#[test]
fn a_held_mark_writer_refuses_every_first_mark_and_keeps_a_stored_one() {
    use crate::failover::loss::{FenceMark, RECEIPT_LEN, Receipt, WriterHeld};
    use crate::failover::records::{CodecError, SuccessorRule};
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let gate = StandbyGate::qualified();
    let mut peer = super::peer(&cell);
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let mark = FenceMark {
        volume: lost.active,
        streak: 3,
        origin_us: 1,
    };
    let witness = (peer.displacement(&gate, shard(1), target, named, &[], &[])).unwrap();
    let receipt = Key::Replacement(shard(1));
    let commits = |cell: &Cell| {
        let store = cell.store().0.borrow();
        [Key::Shard(shard(1)), receipt].map(|key| store.commit_count(&key))
    };
    let before = commits(&cell);
    let writer_held = WriterHeld::set();
    let refused = peer.bar_marked(&gate, &witness, Some(mark)).map(drop);
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(receipt).unwrap();
    let marked = Receipt {
        fence: Some(mark),
        ..read.value().clone()
    };
    let replaced = client.replace(&read, marked.clone()).map(drop);
    let batched = client.replace_all([(&read, marked.clone())]);
    drop(writer_held);
    assert_eq!(
        refused,
        Err(ReconcileError::Store(StoreError::Successor(
            SuccessorRule::State
        )))
    );
    assert_eq!(
        replaced,
        Err(StoreError::Successor(SuccessorRule::State)),
        "a replace writes a first mark with the writer held"
    );
    assert!(
        matches!(
            batched[..],
            [Err(StoreError::Successor(SuccessorRule::State))]
        ),
        "{batched:?}"
    );
    let stored_receipt = cell.store().0.borrow().current(&receipt).cloned().unwrap();
    assert_eq!(stored_receipt.value.len(), RECEIPT_LEN);
    assert_eq!(
        commits(&cell)[0],
        before[0],
        "the refused barrier wrote the shard record"
    );
    let created = Receipt {
        fence: Some(mark),
        ..read.value().clone()
    };
    let writer_held = WriterHeld::set();
    let made = client.create(receipt, created.clone()).map(drop);
    drop(writer_held);
    assert_eq!(made, Err(StoreError::Codec(CodecError::Version)));
    let kept = client.replace(&read, marked.clone()).unwrap();
    let writer_held = WriterHeld::set();
    let again = client.replace(&kept, marked).map(drop);
    drop(writer_held);
    assert_eq!(again, Ok(()), "a write-back over a stored mark keeps it");
}

fn one_mark_each() -> [crate::failover::loss::Receipt; 3] {
    use crate::failover::loss::tests::{judged, receipt};
    use crate::failover::loss::{FenceMark, Phase, Receipt};
    let unmarked = Receipt {
        phase: Phase::Created(VolumeId::new("vol-0c").unwrap()),
        ..receipt()
    };
    let fenced = Receipt {
        fence: Some(FenceMark {
            volume: VolumeId::new("vol-a1").unwrap(),
            streak: 3,
            origin_us: 1,
        }),
        ..unmarked.clone()
    };
    let judged = Receipt {
        judged: Some(judged(11, 4, true)),
        ..unmarked.clone()
    };
    [unmarked, fenced, judged]
}

#[test]
fn each_mark_s_writer_is_held_by_its_own_ceiling_alone() {
    use crate::failover::loss::WriterHeld;
    use crate::failover::records::{CodecError, SuccessorRule};
    use crate::storage::store::Tracked;
    let [unmarked, fenced, judged] = one_mark_each();
    let key = Key::Replacement(unmarked.request.shard);
    let store = crate::storage::store::sim::Shared::new();
    let writes = || {
        [&fenced, &judged].map(|next| {
            (
                next.admits(&unmarked),
                next.creation(&key, &store).map(drop),
            )
        })
    };
    let (open, held) = (
        (Ok(()), Ok(())),
        (Err(SuccessorRule::State), Err(CodecError::Version)),
    );
    assert_eq!(writes(), [open, open]);
    let fence_held = WriterHeld::set();
    assert_eq!(writes(), [held, open]);
    let both_held = WriterHeld::judged();
    assert_eq!(writes(), [held, held]);
    drop(fence_held);
    assert_eq!(writes(), [open, held]);
    drop(both_held);
}

#[test]
fn a_held_judged_writer_refuses_each_write_that_introduces_a_tenure_ahead_of_any_request() {
    use crate::failover::loss::tests::judged;
    use crate::failover::loss::{JudgedTenure, Receipt, Request, WriterHeld};
    use crate::failover::records::{CodecError, Record, SuccessorRule};
    use crate::net::ownership::ShardGeneration;
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let key = Key::Replacement(shard(1));
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(key).unwrap();
    let tenure = judged(lost.owner.get(), lost.attempts, false);
    let with = |tenure| Receipt {
        judged: Some(tenure),
        ..read.value().clone()
    };
    let empty = Shared::new();
    let asked = || [&empty, cell.store()].map(|store| store.0.borrow().asked());
    let before = asked();
    let refused = Err(StoreError::Successor(SuccessorRule::State));

    let writer_held = WriterHeld::judged();
    let created = reconciler_client(&empty).create(key, with(tenure));
    assert_eq!(
        created.map(drop),
        Err(StoreError::Codec(CodecError::Version))
    );
    assert_eq!(client.replace(&read, with(tenure)).map(drop), refused);
    let batched = client.replace_all([(&read, with(tenure))]);
    assert!(
        matches!(
            batched[..],
            [Err(StoreError::Successor(SuccessorRule::State))]
        ),
        "{batched:?}"
    );
    assert_eq!(asked(), before);
    drop(writer_held);

    let kept = client.replace(&read, with(tenure)).unwrap();
    let before = asked();
    let writer_held = WriterHeld::judged();
    let request = kept.value().request;
    let generation = ShardGeneration::new(request.generation.get() + 1).unwrap();
    let changes = [
        with(JudgedTenure {
            attempts: tenure.attempts + 1,
            ..tenure
        }),
        with(JudgedTenure {
            committed: true,
            ..tenure
        }),
        Receipt {
            request: Request {
                generation,
                ..request
            },
            ..with(tenure)
        },
    ];
    for next in changes {
        assert_eq!(next.succeeds(kept.value()), Ok(()), "control: {next:?}");
        let changed = client.replace(&kept, next.clone()).map(drop);
        assert_eq!(changed, refused, "{next:?}");
    }
    assert_eq!(asked(), before);
    let latched = Receipt {
        held: true,
        ..with(tenure)
    };
    let again = client.replace(&kept, latched.clone()).map(drop);
    assert_eq!(again, Ok(()), "a rewrite that keeps the stored tenure");
    drop(writer_held);
    assert_eq!(stored::<Receipt>(cell.store(), key), latched);
}

#[test]
fn a_create_of_a_receipt_with_both_marks_is_refused_with_no_request() {
    use crate::failover::loss::Receipt;
    use crate::failover::records::CodecError;
    let [_, fenced, judged] = one_mark_each();
    let key = Key::Replacement(fenced.request.shard);
    let both = Receipt {
        judged: judged.judged,
        ..fenced.clone()
    };
    let empty = Shared::new();
    let mut client = reconciler_client(&empty);
    assert_eq!(
        client.create(key, both).map(drop),
        Err(StoreError::Codec(CodecError::Length))
    );
    assert_eq!(empty.0.borrow().asked(), 0);
    assert!(client.create(key, fenced).is_ok(), "control: one mark");
}

fn receipt_formats(cell: &Cell) -> Vec<(u16, usize)> {
    let store = cell.store().0.borrow();
    let items = store.versions(&Key::Replacement(shard(1)));
    let format = |item: &Item| u16::from_be_bytes([item.value[4], item.value[5]]);
    items
        .iter()
        .map(|item| (format(item), item.value.len()))
        .collect()
}

#[test]
fn a_loop_whose_judged_writer_is_held_keeps_a_stored_tenure_in_format_three_through_each_phase_and_a_raise()
 {
    use crate::failover::loss::tests::judged;
    use crate::failover::loss::{Phase, Receipt, WriterHeld};
    use crate::failover::records::Record;
    let (mut cell, lost) = lost_zone();
    let layout = crate::failover::sim::layout();
    let open = super::open_with(&mut cell, &lost, layout, false);
    let tenure = judged(lost.owner.get(), lost.attempts, true);
    let judged = Receipt {
        judged: Some(tenure),
        ..open
    };
    let key = Key::Replacement(shard(1));
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(key).unwrap();
    client.replace(&read, judged.clone()).unwrap();
    let writer_held = WriterHeld::judged();
    let spare = named(&mut cell);
    let made = Receipt {
        phase: Phase::Created(spare),
        ..judged.clone()
    };
    assert_eq!(stored::<Receipt>(cell.store(), key), made);
    let raised = Receipt {
        attempt: 2,
        ..judged
    };
    assert_eq!(abandoned(&cell, spare, &made), raised);
    drop(writer_held);
    assert_eq!(stored::<Receipt>(cell.store(), key), raised);
    let formats = receipt_formats(&cell);
    let (first, rewrites) = formats.split_first().unwrap();
    assert_eq!(*first, (1, 79), "the receipt ahead of the tenure");
    assert!(
        rewrites.iter().all(|&format| format == (3, 92)),
        "{formats:?}"
    );
    let store = cell.store().0.borrow();
    let written = store.versions(&key)[1..].iter();
    let mut phases: Vec<Phase> = written
        .map(|item| Receipt::decode(&item.value).unwrap().phase)
        .collect();
    phases.dedup();
    let created = Phase::Created(spare);
    assert_eq!(phases, [Phase::Open, Phase::Issued, created, Phase::Open]);
}

#[test]
fn a_raise_of_the_attempt_writes_a_fence_marked_receipt_in_format_one() {
    use crate::failover::loss::{FenceMark, Phase, Receipt};
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    let key = Key::Replacement(shard(1));
    let mut client = reconciler_client(cell.store());
    let read = client.read::<Receipt>(key).unwrap();
    let fenced = Receipt {
        fence: Some(FenceMark {
            volume: lost.active,
            streak: 3,
            origin_us: 1,
        }),
        ..read.value().clone()
    };
    client.replace(&read, fenced.clone()).unwrap();
    assert_eq!(receipt_formats(&cell).last(), Some(&(2, 113)));
    let raised = Receipt {
        attempt: 2,
        phase: Phase::Open,
        fence: None,
        ..fenced.clone()
    };
    assert_eq!(abandoned(&cell, spare, &fenced), raised);
    assert_eq!(receipt_formats(&cell).last(), Some(&(1, 79)));
}

#[test]
fn flip_to_refuses_a_receipt_version_that_moved_behind_its_first_receipt_read() {
    let (cell, lost) = flip_tick();
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let gate = StandbyGate::qualified();
    let moved = Moved {
        store: cell.store().clone(),
        at: Key::Volume(lost.active),
        moved: Key::Replacement(shard(1)),
    };
    let client = Client::open(AsReconciler(moved), MemLog::default()).unwrap();
    let mut peer = Reconciler::new(client);
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let receipts = |cell: &Cell| {
        let store = cell.store().0.borrow();
        store.commit_count(&Key::Replacement(shard(1)))
    };
    let before = receipts(&cell);
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    assert_eq!(peer.flip_to(&gate, fence), Err(ReconcileError::Conflict));
    assert_eq!(
        receipts(&cell),
        before + 1,
        "the peer's receipt write-back ran behind the flip's first receipt read"
    );
    assert!(!flipped(&cell, &lost), "the shard keeps its generation");
}

#[test]
fn a_relisted_owner_beside_a_foreign_instance_takes_the_barrier_and_no_detach() {
    for path in ["listed", "unlisted"] {
        let (mut cell, lost) = flip_tick();
        park(&cell, Key::Shard(shard(1)));
        let parked = turn(&mut cell);
        assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
        assert_eq!(cell.store().0.borrow().parked().len(), 1, "{path}");
        let owner = instance(lost.owner.get());
        let world = &mut cell.fixture.world;
        world.attach(lost.active, owner);
        world.attach(lost.active, instance(9));
        if path == "unlisted" {
            world.faults.unlisted.insert(lost.active);
        }
        let mixed = turn(&mut cell);
        assert_eq!(
            verdict(&mixed),
            Some(Verdict::Alarm(Reason::Foreign)),
            "{path}"
        );
        assert_eq!(
            mixed.detaches,
            [],
            "{path}: a detach beside a foreign instance"
        );
        assert_eq!(
            cell.store().release(),
            [Written::NotCommitted(Refusal::Condition)],
            "{path}: the parked flip commits behind a relisting the step read"
        );
        assert!(!flipped(&cell, &lost), "{path}");
    }
}

#[test]
fn a_record_step_whose_shard_moved_its_version_alone_behind_the_volume_write_waits_with_its_entry_recorded()
 {
    let mut cell = Cell::new(6, 1);
    let recording = |step: &Step| matches!(step, Step::RecordAttach { .. });
    let survey = cell.planned(recording);
    let planned = survey.plan().steps.iter().find(|step| recording(step));
    let Some(&Step::RecordAttach { host: standby, .. }) = planned else {
        unreachable!()
    };
    let (before, commits) = (cell.shard(1), shard_commits(&cell));
    let calls = cell.attach_calls().len();
    let bound = [(EventKind::Attach, Some(instance(standby.get())))];
    let store = cell.store().clone();
    let moved: Box<dyn FnOnce()> = Box::new(move || {
        let held: VolumeRecord = stored(&store, Key::Volume(before.active));
        assert_eq!(
            own_events(&held, standby),
            bound,
            "the volume write precedes the write-back"
        );
        written_back(store, Key::Shard(shard(1)))();
    });
    *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), moved));
    let outcomes = cell.actuate(&survey);
    assert!(cell.hook.borrow().is_none(), "the step's write-back ran");
    let recorded = outcomes.iter().find(|outcome| recording(&outcome.step));
    assert_eq!(
        recorded.map(|outcome| outcome.verdict),
        Some(Verdict::Wait(Reason::OwnerNotReady)),
        "a write-back over a moved version returns no witness"
    );
    assert_eq!(cell.shard(1), before, "the shard record's value stands");
    assert_eq!(
        shard_commits(&cell),
        commits + 1,
        "the peer's write-back alone commits"
    );
    assert_eq!(
        own_events(&cell.volume(1), standby),
        bound,
        "the refused step keeps its entry"
    );
    assert_eq!(
        cell.attach_calls().len(),
        calls,
        "an attach request behind the refused write-back"
    );
    cell.after_actuate();
    cell.run_until(60, Cell::designated);
    assert_eq!(cell.shard(1).standby, Some(standby));
    cell.clean();
}

#[test]
fn an_enrollment_whose_shard_moved_its_version_alone_behind_the_enrollment_write_refuses_tenure() {
    let mut cell = Cell::new(6, 1);
    let store = Moved::at(cell.store(), Key::Shard(shard(1)));
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let mut enrolled = Vec::new();
    let (mut before, mut commits) = (cell.shard(1), 0);
    for _ in 0..60 {
        let survey = cell.survey();
        cell.actuate(&survey);
        (before, commits) = (cell.shard(1), shard_commits(&cell));
        enrolled = cell.enroll_through(&mut client);
        if !enrolled.is_empty() {
            break;
        }
        cell.now_us += 10 * S;
    }
    assert_eq!(enrolled, [Err(StandbyRefusal::Tenure)]);
    assert_eq!(cell.shard(1), before, "the shard record's value stands");
    assert_eq!(
        shard_commits(&cell),
        commits + 1,
        "the peer's write-back alone commits"
    );
    let held = cell.volume(1);
    let standby = held.live_hosts().find(|&live| live != before.owner);
    let pair = standby.and_then(|standby| held.enrolled(standby));
    assert!(
        pair.is_some(),
        "the enrollment write commits ahead of the refusal"
    );
}

/// The hosts of the fixture's directory that hold no event on `volume`'s record.
fn unrecorded_hosts(cell: &Cell, volume: VolumeId) -> Vec<Host> {
    let held = record_of(cell, volume);
    let hosts = (1..=cell.fixture.hosts).map(host);
    hosts
        .filter(|&other| own_events(&held, other).is_empty())
        .collect()
}

/// A peer's flip over two settled empty listings, on a witness whose lookup lists every host of the directory.
fn looked_up_flip(cell: &Cell) -> Result<Flip, ReconcileError> {
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let gate = StandbyGate::qualified();
    let mut peer = Reconciler::new(reconciler_client(cell.store()));
    let peers: Vec<Peer> = (1..=cell.fixture.hosts)
        .map(|n| Peer {
            host: host(n),
            instance: instance(n),
        })
        .collect();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer.displacement(&gate, shard(1), target, named, &peers, &[])?;
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    peer.flip_to(&gate, fence)
}

#[test]
fn a_flip_leaves_an_unbound_entry_that_is_no_live_attach_as_it_stands_and_commits() {
    let (cell, lost) = flip_tick();
    let free = unrecorded_hosts(&cell, lost.active);
    let (ended, hidden) = (free[0], free[1]);
    let mut other = reconciler_client(cell.store());
    let read = other
        .read::<VolumeRecord>(Key::Volume(lost.active))
        .unwrap();
    let mut planted = read.value().clone();
    let era = planted.events[0].era;
    let seq = planted.push(EventKind::Attach, ended, era).unwrap();
    planted.push(EventKind::Attach, hidden, era).unwrap();
    planted.push(EventKind::Detach, hidden, era).unwrap();
    let read = other.replace(&read, planted).unwrap();
    let mut planted = read.value().clone();
    let entry = planted.events.iter_mut().find(|entry| entry.seq == seq);
    entry.unwrap().kind = EventKind::Ended;
    other.replace(&read, planted).unwrap();
    let flip = looked_up_flip(&cell);
    assert!(matches!(flip, Ok(Flip::Flipped(_))), "{flip:?}");
    let held = record_of(&cell, lost.active);
    assert_eq!(own_events(&held, ended), [(EventKind::Ended, None)]);
    assert_eq!(
        own_events(&held, hidden),
        [(EventKind::Attach, None), (EventKind::Detach, None)]
    );
    let owner = instance(lost.owner.get());
    let live = own_events(&held, lost.owner);
    assert_eq!(
        live,
        [(EventKind::Attach, Some(owner))],
        "the mark keeps the owner's entry"
    );
    let mut retiring = Reconciler::new(reconciler_client(cell.store()));
    assert!(retiring.retire(shard(1), lost.active).is_ok());
    let ended = own_events(&record_of(&cell, lost.active), lost.owner);
    assert_eq!(
        ended,
        [(EventKind::Ended, Some(owner))],
        "the retirement ends it"
    );
}

#[test]
fn a_flip_over_a_live_unbound_attach_whose_looked_up_instance_another_entry_binds_refuses_with_no_write()
 {
    let (cell, lost) = flip_tick();
    let free = unrecorded_hosts(&cell, lost.active);
    let (unbound, binder) = (free[0], free[1]);
    let mut other = reconciler_client(cell.store());
    let read = other
        .read::<VolumeRecord>(Key::Volume(lost.active))
        .unwrap();
    let mut planted = read.value().clone();
    let era = planted.events[0].era;
    planted.push(EventKind::Attach, binder, era).unwrap();
    planted.events.last_mut().unwrap().instance = Some(instance(unbound.get()));
    planted.push(EventKind::Attach, unbound, era).unwrap();
    other.replace(&read, planted).unwrap();
    let commits = |cell: &Cell| {
        let store = cell.store().0.borrow();
        let keys: Vec<Key> = store.keys().copied().collect();
        keys.iter()
            .map(|key| store.commit_count(key))
            .sum::<usize>()
    };
    let before = commits(&cell);
    assert_eq!(looked_up_flip(&cell), Err(ReconcileError::Conflict));
    assert_eq!(commits(&cell), before, "flip_to writes nothing");
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_shard_or_receipt_version_moved_alone_between_the_two_listings_drops_the_first_listing() {
    for key in [Key::Shard(shard(1)), Key::Replacement(shard(1))] {
        let (mut cell, lost) = flip_tick();
        written_back(cell.store().clone(), key)();
        let moved = cell.now_us;
        let waited = turn(&mut cell);
        assert_eq!(
            verdict(&waited),
            Some(Verdict::Wait(Reason::Settling)),
            "{key:?}: a flip over a listing kept at the earlier version"
        );
        assert_eq!(waited.detaches, [], "{key:?}");
        assert!(!flipped(&cell, &lost), "{key:?}");
        let turns = turns_to_flip(&mut cell, &lost);
        let flip = turns.last().unwrap();
        assert!(
            flip.at >= moved + TICK_US + SETTLE_US,
            "{key:?}: {}",
            flip.at.saturating_sub(moved)
        );
        flipped_once(&cell, &lost);
    }
}

fn filled(cell: &Cell, volume: VolumeId, third: &mut u64) {
    use crate::failover::records::MAX_EVENTS;
    let mut other = reconciler_client(cell.store());
    let read = other.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
    let mut full = read.value().clone();
    full.events.retain(|event| event.kind != EventKind::Gone);
    let era = full.events[0].era;
    while full.events.len() < MAX_EVENTS {
        full.push(EventKind::Attach, host(*third), era).unwrap();
        full.events.last_mut().unwrap().instance = Some(instance(*third));
        *third += 1;
    }
    if full != *read.value() {
        other.replace(&read, full).unwrap();
    }
}

#[test]
fn a_flip_over_a_full_displaced_record_with_no_gone_entry_refuses_with_no_write() {
    let (mut cell, lost) = flip_tick();
    let gate = StandbyGate::qualified();
    let mut third = 900;
    filled(&cell, lost.active, &mut third);
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let mut peer = Reconciler::new(reconciler_client(cell.store()));
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer
        .displacement(&gate, shard(1), target, named, &[], &[])
        .unwrap();
    let commits = |cell: &Cell| {
        let store = cell.store().0.borrow();
        let keys: Vec<Key> = store.keys().copied().collect();
        keys.iter()
            .map(|key| store.commit_count(key))
            .sum::<usize>()
    };
    let before = commits(&cell);
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    assert_eq!(
        peer.flip_to(&gate, fence),
        Err(ReconcileError::Conflict),
        "a full displaced record with no gone entry takes no unmarked flip"
    );
    assert_eq!(commits(&cell), before, "flip_to writes nothing");
    let from = cell
        .zone
        .fence_from(shard(1))
        .expect("the fence holds its start");
    let staged = stage_limit(&cell.zone);
    let deadline = from + 3 * SETTLE_US;
    assert!(staged < deadline);
    let mut alarmed = None;
    for _ in 0..400 {
        filled(&cell, lost.active, &mut third);
        let held = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "the full record holds the flip");
        if verdict(&held) == Some(Verdict::Alarm(Reason::Fence)) {
            alarmed = Some(held.at);
            break;
        }
        assert!(
            matches!(verdict(&held), Some(Verdict::Wait(_))),
            "{}: {:?}",
            held.at,
            verdict(&held)
        );
        assert!(
            held.at < deadline,
            "{} waits past the bound {deadline}",
            held.at
        );
    }
    let alarmed = alarmed.expect("the held flip raises Fence past its bound");
    assert!(
        (staged..deadline + 10 * S).contains(&alarmed),
        "Fence at {alarmed}, the bound at {deadline}"
    );
}

#[test]
fn a_flip_s_mark_keeps_a_gone_entry_whose_older_attach_the_flip_ends() {
    use crate::failover::reconcile::admits;
    use crate::failover::records::MAX_EVENTS;
    use EventKind::{Attach, Detach, Ended, Gone};
    for second in [true, false] {
        let (cell, lost) = flip_tick();
        let free = unrecorded_hosts(&cell, lost.active);
        let (twice, third, other) = (free[0], free[1], host(900));
        let (older, newer) = (instance(901), instance(twice.get()));
        plant_record(&cell, lost.active, |held| {
            let era = held.events[0].era;
            let gone = second.then_some((Gone, other, Some(instance(900))));
            let planted = [
                (Attach, twice, Some(older)),
                (Gone, twice, Some(newer)),
                (Attach, third, Some(instance(third.get()))),
            ];
            for (kind, host, bound) in planted.into_iter().chain(gone) {
                held.push(kind, host, era).unwrap();
                held.events.last_mut().unwrap().instance = bound;
            }
            while held.events.len() < MAX_EVENTS {
                held.push(Detach, host(910), era).unwrap();
            }
        });
        let peers = [Peer {
            host: twice,
            instance: newer,
        }];
        let read = |held: &VolumeRecord| {
            let kind = held.latest(twice).map(|(_, entry)| entry.kind);
            assert_eq!(kind, Some(Gone), "{held:?}");
            assert!(!held.bound_by_lookup(twice) && !admits(held, &peers, newer));
        };
        let before = record_of(&cell, lost.active);
        read(&before);
        let commits = |cell: &Cell| {
            let store = cell.store().0.borrow();
            let keys: Vec<Key> = store.keys().copied().collect();
            let counts = keys.iter().map(|key| store.commit_count(key));
            counts.collect::<Vec<_>>()
        };
        let written = commits(&cell);
        let flip = looked_up_flip(&cell);
        let held = record_of(&cell, lost.active);
        read(&held);
        if !second {
            assert_eq!(flip, Err(ReconcileError::Conflict), "no other gone entry");
            assert_eq!((commits(&cell), held), (written, before));
            assert!(!flipped(&cell, &lost));
            continue;
        }
        assert!(matches!(flip, Ok(Flip::Flipped(_))), "{flip:?}");
        assert_eq!(
            own_events(&held, twice),
            [(Ended, Some(older)), (Gone, Some(newer))]
        );
        assert_eq!(own_events(&held, other), [], "the other gone entry leaves");
        assert_eq!(
            own_events(&held, third),
            [(Ended, Some(instance(third.get()))), (Detach, None)]
        );
        assert_eq!(held.events.len(), MAX_EVENTS);
    }
}

#[test]
fn a_relisting_by_an_instance_whose_gone_row_a_parked_flip_s_mark_shed_bars_that_flip() {
    relisting_behind_a_shed_gone_row(false);
}

#[test]
fn a_relisting_by_the_instance_that_a_host_states_whose_gone_row_a_parked_flip_s_mark_shed_bars_that_flip()
 {
    relisting_behind_a_shed_gone_row(true);
}

fn commits(cell: &Cell) -> [usize; 2] {
    let store = cell.store().0.borrow();
    [Key::Shard(shard(1)), Key::Replacement(shard(1))].map(|key| store.commit_count(&key))
}

fn five_equal_ticks_write_nothing(cell: &mut Cell, state: &str) -> Vec<Option<Verdict>> {
    let before = commits(cell);
    let verdicts: Vec<Option<Verdict>> = (0..5).map(|_| verdict(&turn(cell))).collect();
    assert_eq!(
        commits(cell),
        before,
        "{state}: five equal ticks behind the first barrier write the shard record and the receipt no more: \
         {verdicts:?}"
    );
    verdicts
}

fn relisting_behind_a_shed_gone_row(stated: bool) {
    use crate::failover::records::MAX_EVENTS;
    use EventKind::{Attach, Detach, Gone};
    for peer in [true, false] {
        let (mut cell, lost) = flip_tick();
        let free = unrecorded_hosts(&cell, lost.active);
        let (third, other) = match stated {
            true => (free[0], free[1]),
            false => (free[0], host(900)),
        };
        let shed = instance(other.get());
        plant_record(&cell, lost.active, |held| {
            let era = held.events[0].era;
            let planted = [
                (Attach, third, Some(instance(third.get()))),
                (Gone, other, Some(shed)),
            ];
            for (kind, host, bound) in planted {
                held.push(kind, host, era).unwrap();
                held.events.last_mut().unwrap().instance = bound;
            }
            while held.events.len() < MAX_EVENTS {
                held.push(Detach, host(910), era).unwrap();
            }
        });
        let renewed = turn(&mut cell);
        assert_eq!(
            verdict(&renewed),
            Some(Verdict::Wait(Reason::Settling)),
            "peer {peer}: the loop reads its witness again over the planted record, the gone row's instance \
             among its bindings, and starts its two listings anew"
        );
        if peer {
            let flipped_by_peer = parked_peer_flip(cell.store().clone());
            let unknown = Err(ReconcileError::Store(StoreError::Unknown));
            assert_eq!(flipped_by_peer, unknown, "peer {peer}");
        } else {
            turn(&mut cell);
            let kept = cell.zone.fence_kept(shard(1)).flatten();
            let kept = kept.expect("the next survey dates the fence's first listing");
            while cell.now_us < kept + SETTLE_US {
                turn(&mut cell);
            }
            park(&cell, Key::Shard(shard(1)));
            turn(&mut cell);
        }
        let parked = cell.store().0.borrow().parked().clone();
        let keys: Vec<Key> = parked.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, [Key::Shard(shard(1))], "peer {peer}");
        let marked = record_of(&cell, lost.active);
        assert_eq!(
            own_events(&marked, other),
            [],
            "peer {peer}: the flip's mark of the full record shed the gone row"
        );
        let listed = match stated {
            true => instance(950),
            false => shed,
        };
        if stated {
            cell.fixture.stated.insert(other.get(), listed);
        }
        cell.fixture.world.attach(lost.active, listed);
        let barred = turn(&mut cell);
        let case = format!("peer {peer}, stated {stated}");
        let foreign = Some(Verdict::Alarm(Reason::Foreign));
        assert_eq!(verdict(&barred), foreign, "{case}");
        assert_eq!(barred.detaches, [], "{case}");
        assert_eq!(
            cell.store().release(),
            [Written::NotCommitted(Refusal::Condition)],
            "{case}: the parked flip commits behind the relisting of the instance whose \
             gone row its mark shed, or of the instance that the host of that row states"
        );
        assert!(!flipped(&cell, &lost), "peer {peer}");
        five_equal_ticks_write_nothing(&mut cell, "an older witness's instance");
    }
}

#[test]
fn a_flip_marks_each_ended_host_whichever_of_them_stands_first_in_the_record() {
    use crate::failover::records::MAX_EVENTS;
    use EventKind::{Attach, Detach, Ended, Gone};
    for own_first in [true, false] {
        let (cell, lost) = flip_tick();
        let free = unrecorded_hosts(&cell, lost.active);
        let (own, third) = (free[0], free[1]);
        let bound = |host: Host| Some(instance(host.get()));
        plant_record(&cell, lost.active, |held| {
            let era = held.events[0].era;
            let mut ended = [(Ended, own, bound(own)), (Ended, third, bound(third))];
            if !own_first {
                ended.reverse();
            }
            let older = [(Attach, own, None), (Gone, own, bound(own))];
            for (kind, host, bound) in older.into_iter().chain(ended) {
                held.push(kind, host, era).unwrap();
                held.events.last_mut().unwrap().instance = bound;
            }
            while held.events.len() < MAX_EVENTS - 1 {
                held.push(Detach, host(910), era).unwrap();
            }
        });
        let flip = looked_up_flip(&cell);
        let row = format!("the host with its own gone entry first {own_first}");
        assert!(matches!(flip, Ok(Flip::Flipped(_))), "{row}: {flip:?}");
        let held = record_of(&cell, lost.active);
        for host in [own, third] {
            let entry = held.marked(host).map(|(_, instance)| instance);
            assert_eq!(entry, bound(host), "{row}: {host:?}: {held:?}");
        }
        assert_eq!(held.events.len(), MAX_EVENTS, "{row}");
    }
}

/// Before each pairing opportunity, `moved_each_settle_period` writes one record back unchanged to move its version,
/// cycling through `keys`. It returns the fence's start time and the time of the first `Fence` alarm.
fn moved_each_settle_period(cell: &mut Cell, lost: &Lost, keys: &[Key]) -> (u64, u64) {
    let from = (cell.zone)
        .fence_from(shard(1))
        .expect("the fence holds its start");
    let staged = stage_limit(&cell.zone);
    let deadline = from + 3 * SETTLE_US;
    assert!(staged < deadline);
    let mut moves = keys.iter().cycle();
    for _ in 0..FLIP_TICKS {
        let kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some_and(|kept| cell.now_us >= kept + SETTLE_US) {
            let key = *moves.next().unwrap();
            written_back(cell.store().clone(), key)();
        }
        let held = turn(cell);
        assert!(
            !flipped(cell, lost),
            "{}: a flip over a moved version",
            held.at
        );
        assert_eq!(
            cell.zone.fence_from(shard(1)),
            Some(from),
            "{}: a moved version restarts the fence's bound",
            held.at
        );
        if verdict(&held) == Some(Verdict::Alarm(Reason::Fence)) {
            assert!(
                (staged..deadline + TICK_US).contains(&held.at),
                "{}",
                held.at
            );
            return (deadline, held.at);
        }
        assert_eq!(
            verdict(&held),
            Some(Verdict::Wait(Reason::Settling)),
            "{}",
            held.at
        );
        assert!(
            held.at < deadline,
            "{} waits past the bound {deadline}",
            held.at
        );
    }
    panic!("no Fence within {FLIP_TICKS} ticks");
}

#[test]
fn version_moves_in_each_settle_period_raise_fence_at_the_bound_and_the_flip_follows_once_they_stop()
 {
    let (mut cell, lost) = flip_tick();
    let keys = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
    let (deadline, alarmed) = moved_each_settle_period(&mut cell, &lost, &keys);
    let turns = turns_to_flip(&mut cell, &lost);
    let (flip, waits) = turns.split_last().unwrap();
    for waited in waits.iter().filter(|waited| waited.at >= deadline) {
        assert_eq!(
            verdict(waited),
            Some(Verdict::Alarm(Reason::Fence)),
            "{}: a wait past the bound",
            waited.at
        );
    }
    assert!(
        flip.at >= alarmed + 2 * TICK_US + SETTLE_US,
        "{}",
        flip.at - alarmed
    );
    flipped_once(&cell, &lost);
}

#[test]
fn a_version_moved_alone_in_each_settle_period_keeps_the_fence_s_start_and_raises_fence_at_its_first_bound()
 {
    for key in [Key::Shard(shard(1)), Key::Replacement(shard(1))] {
        let (mut cell, lost) = flip_tick();
        let (deadline, _) = moved_each_settle_period(&mut cell, &lost, &[key]);
        let turns = turns_to_flip(&mut cell, &lost);
        for waited in turns.split_last().unwrap().1 {
            let quiet = verdict(waited) == Some(Verdict::Wait(Reason::Settling));
            assert!(!quiet || waited.at < deadline, "{key:?}: {}", waited.at);
        }
        flipped_once(&cell, &lost);
    }
}

#[test]
fn a_full_record_flip_past_its_bound_on_a_tick_with_no_write_left_raises_fence_and_writes_nothing()
{
    let (mut cell, lost) = flip_tick();
    let mut third = 900;
    filled(&cell, lost.active, &mut third);
    let from = (cell.zone)
        .fence_from(shard(1))
        .expect("the fence holds its start");
    let deadline = from + 3 * SETTLE_US;
    while cell.now_us < deadline + 10 * S {
        filled(&cell, lost.active, &mut third);
        turn(&mut cell);
        assert!(!flipped(&cell, &lost), "the full record holds the flip");
    }
    filled(&cell, lost.active, &mut third);
    let spent = cell.bounds.clone().with_writes(0);
    (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
    let commits = |cell: &Cell| {
        let store = cell.store().0.borrow();
        let keys: Vec<Key> = store.keys().copied().collect();
        keys.iter()
            .map(|key| store.commit_count(key))
            .sum::<usize>()
    };
    let before = commits(&cell);
    let held = turn(&mut cell);
    assert_eq!(
        verdict(&held),
        Some(Verdict::Alarm(Reason::Fence)),
        "a held flip past its bound at {}, the bound at {deadline}, on a tick with no write left",
        held.at
    );
    assert_eq!(commits(&cell), before, "the spent tick writes nothing");
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_barrier_write_back_that_refuses_or_reads_unknown_sends_no_detach_and_the_next_step_bars_first()
{
    for refusal in ["unknown", "moved"] {
        let (mut cell, lost) = flip_tick();
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        match refusal {
            "unknown" => cell
                .faults
                .borrow_mut()
                .unwritten
                .push(Key::Shard(shard(1))),
            _ => {
                let moved = written_back(cell.store().clone(), Key::Shard(shard(1)));
                *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), moved));
            }
        }
        let refused = turn(&mut cell);
        let waited = match refusal {
            "unknown" => Reason::Unknown,
            _ => Reason::Moved,
        };
        assert_eq!(verdict(&refused), Some(Verdict::Wait(waited)), "{refusal}");
        assert_eq!(
            refused.detaches,
            [],
            "{refusal}: a detach behind a refused barrier"
        );
        assert!(!flipped(&cell, &lost), "{refusal}");
        cell.faults.borrow_mut().unwritten.clear();
        let before = shard_commits(&cell);
        let barred = turn(&mut cell);
        assert_eq!(barred.detaches, [(lost.active, owner)], "{refusal}");
        assert!(
            shard_commits(&cell) > before,
            "{refusal}: the detach follows a barrier"
        );
        turns_to_flip(&mut cell, &lost);
        flipped_once(&cell, &lost);
    }
}

#[test]
fn a_step_whose_own_write_back_reads_unknown_waits_unknown_behind_a_return_beside_a_foreign_instance_and_ahead_of_the_fence()
 {
    for unknown in [false, true] {
        let fault = |cell: &Cell| {
            if unknown {
                let key = Key::Shard(shard(1));
                cell.faults.borrow_mut().unwritten.push(key);
            }
        };
        let read = |stands: Verdict| match unknown {
            true => Some(Verdict::Wait(Reason::Unknown)),
            false => Some(stands),
        };

        let (mut cell, lost) = flip_tick();
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        let sent = turn(&mut cell);
        assert_eq!(sent.detaches, [(lost.active, owner)], "{unknown}");
        fault(&cell);
        let returned = turn(&mut cell);
        assert_eq!(
            verdict(&returned),
            read(Verdict::Wait(Reason::Settling)),
            "{unknown}: the step behind the detach's return"
        );
        assert_eq!(returned.detaches, [], "{unknown}");

        let (mut cell, lost) = flip_tick();
        let world = &mut cell.fixture.world;
        world.attach(lost.active, instance(lost.owner.get()));
        world.attach(lost.active, instance(9));
        fault(&cell);
        let mixed = turn(&mut cell);
        assert_eq!(
            verdict(&mixed),
            read(Verdict::Alarm(Reason::Foreign)),
            "{unknown}: the step that lists a bound instance beside a foreign one"
        );
        assert_eq!(mixed.detaches, [], "{unknown}");

        let (mut cell, lost) = flip_tick();
        let spare = cell.shard(1).spare.unwrap();
        Ahead::Unconfirmed.hold(&mut cell, &lost, spare);
        for _ in 0..4 {
            turn(&mut cell);
        }
        let waited = turn(&mut cell);
        assert_eq!(waited.detaches, [], "{unknown}");
        let stands = verdict(&waited).expect("the step waits ahead of the fence");
        assert_ne!(stands, Verdict::Wait(Reason::Unknown), "{unknown}");
        assert_ne!(stands, Verdict::Advance, "{unknown}");
        (cell.fixture.world).attach(lost.active, instance(lost.owner.get()));
        fault(&cell);
        let ahead = turn(&mut cell);
        assert_eq!(stands, Verdict::Alarm(Reason::Fence), "{unknown}");
        assert_eq!(
            verdict(&ahead),
            Some(stands),
            "{unknown}: the step that waits ahead of the fence over a relisting"
        );
        assert_eq!(ahead.detaches, [], "{unknown}");
        assert!(!flipped(&cell, &lost), "{unknown}");
    }
}

#[test]
fn the_write_back_after_a_detach_s_return_refuses_a_flip_parked_over_the_first_barrier() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let barred = turn(&mut cell);
    assert_eq!(barred.detaches, [(lost.active, owner)]);
    let flipped_by_peer = parked_peer_flip(cell.store().clone());
    assert_eq!(
        flipped_by_peer,
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let before = shard_commits(&cell);
    let returned = turn(&mut cell);
    assert!(
        shard_commits(&cell) > before,
        "the step after the return writes the shard back"
    );
    assert!(returned.detaches.is_empty());
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "a flip parked over the first barrier commits behind the detach's return"
    );
    assert!(!flipped(&cell, &lost));
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

/// A loop sends the detach of the relisted owner behind its barrier and ends, so no write-back follows the detach's
/// return. The peer's flip, parked at its shard commit, stands on the version that barrier wrote. The peer's fence
/// starts its two listings behind that version: the flip follows the detach by two settle times, and the displaced
/// volume lists no attachment in between. A fence that takes one clean listing for both, and one that keeps the
/// listing it took ahead of the barrier, each send the flip a settle time earlier.
#[test]
fn a_flip_over_the_barrier_of_a_loop_that_ended_behind_its_detach_follows_the_detach_by_two_settle_times()
 {
    use super::super::actuate::{After, Faults, Hook};
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut sender = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let owner = instance(lost.owner.get());
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_kept(shard(1)).is_some() {
            break;
        }
        let directory = Ok(cell.fixture.directory());
        let theirs = sender.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        sender.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        turn(&mut cell);
    }
    let kept = cell.zone.fence_kept(shard(1));
    assert!(kept.is_some(), "the peer's fence keeps a first listing");
    cell.fixture.world.attach(lost.active, owner);
    let (detached, from) = (cell.now_us, cell.fixture.world.events().len());
    let directory = Ok(cell.fixture.directory());
    let theirs = sender.survey(directory, &mut cell.fixture.world, detached);
    let world = &mut cell.fixture.world;
    sender.actuate(&gate, &theirs, detached, world).unwrap();
    let sent = &cell.fixture.world.events()[from..];
    assert!(sent.contains(&Event::Detach(lost.active, owner)));
    drop(sender);

    let barred = shard_commits(&cell);
    park(&cell, Key::Shard(shard(1)));
    let mut parked = None;
    for _ in 0..FLIP_TICKS {
        assert_eq!(attached(&cell, lost.active), []);
        let turn = turn(&mut cell);
        if !cell.store().0.borrow().parked().is_empty() {
            parked = Some(turn.at);
            break;
        }
    }
    let flip_at = parked.expect("the peer sends its flip");
    assert_eq!(
        shard_commits(&cell),
        barred,
        "no write-back behind the return"
    );
    assert!(
        flip_at >= detached + 2 * TICK_US + 2 * SETTLE_US,
        "the flip {} behind the detach",
        flip_at.saturating_sub(detached)
    );
    let landed = cell.store().release();
    assert!(matches!(landed[..], [Written::Committed(_)]), "{landed:?}");
    assert!(flipped(&cell, &lost));
}

#[test]
fn a_same_volume_takeover_inside_the_flip_s_step_keeps_the_new_owner_s_entry_live() {
    let (mut cell, lost) = flip_tick_beside_a_live_standby();
    let standby = cell
        .shard(1)
        .standby
        .expect("the lost zone names a standby");
    let store = cell.store().clone();
    let takeover: Box<dyn FnOnce()> = Box::new(move || {
        let mut client = super::super::actuate::owner(&store);
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let target = Target::of(read.value());
        client.take_over(&read, target, standby).unwrap();
    });
    *cell.hook.borrow_mut() = Some((Key::Volume(lost.active), takeover));
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert_eq!(verdict(&refused), Some(Verdict::Wait(Reason::Moved)));
    assert!(!flipped(&cell, &lost));
    assert_eq!(cell.shard(1).owner, standby);
    let held = record_of(&cell, lost.active);
    let own = own_events(&held, standby);
    assert_eq!(
        own.last().map(|(kind, _)| *kind),
        Some(EventKind::Attach),
        "{own:?}"
    );
}

const TICK_US: u64 = 10 * S;

fn started_fence() -> (Cell, Lost, Turn) {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let first = turn(&mut cell);
    assert!(
        !first.detaches.is_empty(),
        "the fence's first step detaches"
    );
    (cell, lost, first)
}

#[test]
fn a_loop_restarted_in_the_unconfirmed_wait_alarms_fence_at_its_own_bound() {
    use super::super::observe::{error, unvalued};
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    cell.fixture.world.volume(lost.active, unvalued());
    for _ in 0..3 {
        let waited = turn(&mut cell);
        assert_eq!(verdict(&waited), Some(Verdict::Wait(Reason::Unconfirmed)));
        assert_eq!(waited.detaches, []);
    }
    let unmarked = super::receipt(&cell, 1).unwrap();
    assert_eq!(unmarked.fence, None, "no detach, no fence mark");
    cell.restart();
    let started = cell.now_us;
    let bound = started + TICK_US + 3 * SETTLE_US;
    let mut alarms = 0;
    while cell.now_us <= bound + 2 * TICK_US {
        let waited = turn(&mut cell);
        let alarmed = verdict(&waited) == Some(Verdict::Alarm(Reason::Fence));
        assert!(
            !alarmed || waited.at >= bound,
            "an alarm ahead of the bound at {}",
            waited.at
        );
        alarms += usize::from(alarmed);
        assert!(!flipped(&cell, &lost));
    }
    assert!(
        alarms > 0,
        "the restarted loop raises Fence at its own bound"
    );
    cell.fixture.world.volume(lost.active, error());
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

#[test]
fn a_loop_restarted_in_the_unconfirmed_wait_behind_the_fence_s_detach_alarms_fence_on_every_survey()
{
    use super::super::observe::{error, in_use};
    let (mut cell, lost, first) = started_fence();
    let marked = super::receipt(&cell, 1).unwrap().fence;
    let mark = marked.expect("the fence's first detach stands behind its mark");
    assert_eq!(mark.volume, lost.active);
    assert!(mark.origin_us <= first.at + TICK_US, "{mark:?}");
    cell.fixture.world.volume(lost.active, in_use());
    let fence = Some(Verdict::Alarm(Reason::Fence));
    let waited = turn(&mut cell);
    let settling = Some(Verdict::Wait(Reason::Settling));
    assert_eq!(
        verdict(&waited),
        settling,
        "the kept loss evidence behind the detach"
    );
    cell.restart();
    let mut alarms = 0;
    for _ in 0..6 {
        let waited = turn(&mut cell);
        let step = verdict(&waited);
        assert!(step.is_none() || step == fence, "{} {step:?}", waited.at);
        alarms += usize::from(step == fence);
        assert_eq!(waited.detaches, [], "{}", waited.at);
        assert!(!flipped(&cell, &lost));
    }
    assert!(alarms >= 3, "{alarms}");
    assert_eq!(super::receipt(&cell, 1).unwrap().fence, marked);
    cell.fixture.world.volume(lost.active, error());
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

#[test]
fn the_stored_settle_origin_counts_a_detach_whose_binding_the_displaced_record_drops() {
    use super::super::actuate::plant_record;
    use crate::failover::records::AttachmentEvent;
    use crate::failover::zone_loop::reclaim::Sent;
    let (mut cell, lost) = flip_tick();
    let third = unrecorded(&cell, lost.active);
    let dropped = instance(third.get());
    plant_record(&cell, lost.active, |held| {
        let seq = held.next;
        held.events.push(AttachmentEvent {
            seq,
            kind: EventKind::Ended,
            host: third,
            era: crate::failover::records::ERA,
            instance: Some(dropped),
        });
        held.next += 1;
    });
    let returned = cell.now_us;
    let sent = Sent {
        at_us: returned,
        returned_us: Some(returned),
        undated: false,
    };
    cell.zone.detached.insert((lost.active, dropped), sent);
    let counted = turn(&mut cell);
    assert_eq!(verdict(&counted), Some(Verdict::Wait(Reason::Settling)));
    plant_record(&cell, lost.active, |held| {
        held.events.retain(|event| event.host != third);
    });
    let turns = turns_to_flip(&mut cell, &lost);
    let flip = turns.last().unwrap();
    assert!(
        flip.at >= returned + TICK_US + 2 * SETTLE_US,
        "the first listing behind the dropped binding's detach: {}",
        flip.at.saturating_sub(returned)
    );
    flipped_once(&cell, &lost);
}

#[test]
fn a_second_loop_s_detach_of_the_relisted_owner_between_two_listings_holds_the_flip_two_settle_periods_behind_it()
 {
    use super::super::actuate::{After, Faults, Hook};
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let owner = instance(lost.owner.get());
    let mut relisted = None;
    let mut detached_by_second = None;
    for _ in 0..FLIP_TICKS {
        if flipped(&cell, &lost) {
            break;
        }
        if relisted.is_none() && cell.zone.fence_kept(shard(1)).is_some() {
            cell.fixture.world.attach(lost.active, owner);
            relisted = Some(cell.now_us);
        }
        let from = cell.fixture.world.events().len();
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        let sent = cell.fixture.world.events()[from..].contains(&Event::Detach(lost.active, owner));
        if relisted.is_some() && sent && detached_by_second.is_none() {
            detached_by_second = Some(cell.now_us);
        }
        turn(&mut cell);
    }
    let detached = detached_by_second.expect("the second loop detaches the relisted owner");
    assert!(flipped(&cell, &lost), "no flip within {FLIP_TICKS} ticks");
    let flips = cell.store().0.borrow().flips.clone();
    assert_eq!(flips, [lost.generation.get()]);
    let flip_at = cell.now_us - TICK_US;
    assert!(
        flip_at >= detached + 2 * TICK_US + 2 * SETTLE_US,
        "the flip {} behind the second loop's detach",
        flip_at.saturating_sub(detached)
    );
}

/// The first loop forgets its fence during the second loop's first barrier tick after the detach.
#[test]
fn a_fence_made_in_the_tick_of_a_peer_s_barrier_behind_its_detach_holds_the_flip_a_tick_and_two_settle_periods_behind_it()
 {
    use super::super::actuate::{After, Faults, Hook};
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let owner = instance(lost.owner.get());
    let mut relisted = false;
    let mut detached = None;
    for _ in 0..FLIP_TICKS {
        if !relisted && cell.zone.fence_kept(shard(1)).is_some() {
            cell.fixture.world.attach(lost.active, owner);
            relisted = true;
        }
        let from = cell.fixture.world.events().len();
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        let sent = cell.fixture.world.events()[from..].contains(&Event::Detach(lost.active, owner));
        let at = cell.now_us;
        turn(&mut cell);
        if relisted && sent {
            detached = Some(at);
            break;
        }
    }
    let detached = detached.expect("the second loop detaches the relisted owner");
    let directory = Ok(cell.fixture.directory());
    let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
    let world = &mut cell.fixture.world;
    second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
    cell.zone.forget_fence(shard(1));
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= detached + 2 * TICK_US + 2 * SETTLE_US,
        "the flip {} behind the second loop's detach",
        flip_at.saturating_sub(detached)
    );
    flipped_once(&cell, &lost);
}

#[test]
fn a_fence_made_in_a_step_that_outlasts_its_tick_behind_a_peer_s_detach_holds_the_flip_a_tick_and_two_settle_periods_behind_it()
 {
    use super::super::actuate::{After, Faults, Hook};
    const LATE_TICKS: u64 = 3;
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let owner = instance(lost.owner.get());
    let mut second_turn = |cell: &mut Cell, at: u64| {
        let from = cell.fixture.world.events().len();
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, at);
        let world = &mut cell.fixture.world;
        second.actuate(&gate, &theirs, at, world).unwrap();
        cell.fixture.world.events()[from..].contains(&Event::Detach(lost.active, owner))
    };
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_kept(shard(1)).is_some() {
            break;
        }
        let at = cell.now_us;
        second_turn(&mut cell, at);
        turn(&mut cell);
    }
    assert!(cell.zone.fence_kept(shard(1)).is_some());
    cell.zone.forget_fence(shard(1));
    let surveyed = cell.now_us;
    let survey = cell.survey();
    for late in 0..LATE_TICKS {
        assert!(!second_turn(&mut cell, surveyed + late * TICK_US));
    }
    cell.fixture.world.attach(lost.active, owner);
    let detached = surveyed + LATE_TICKS * TICK_US;
    assert!(second_turn(&mut cell, detached), "the peer's detach");
    let made = replace_of(&cell.actuate(&survey), 1).map(|step| step.verdict);
    assert_eq!(made, Some(Verdict::Wait(Reason::Settling)));
    assert!(
        cell.zone.fence_from(shard(1)).is_some(),
        "the fence is made"
    );
    cell.now_us = detached;
    cell.after_actuate();
    let turns = turns_to_flip(&mut cell, &lost);
    let flip_at = turns.last().unwrap().at;
    assert!(
        flip_at >= detached + 2 * TICK_US + 2 * SETTLE_US,
        "the flip {} behind the peer's detach",
        flip_at.saturating_sub(detached)
    );
    flipped_once(&cell, &lost);
}

fn takeover_marks(cell: &Cell, lost: &Lost) {
    mark_owner(cell.store(), lost.active, lost.owner);
}

fn mark_owner(store: &Shared, active: VolumeId, owner: Host) {
    use crate::failover::records::ERA;
    super::super::actuate::plant_stored(store, active, |held| {
        let seq = held.live(owner).expect("the owner's live entry");
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().kind = EventKind::Ended;
        held.push(EventKind::Detach, owner, ERA).unwrap();
        assert!(held.deposed(owner).is_some());
    });
}

#[test]
fn a_takeover_s_mark_on_the_active_volume_closes_the_loss_path_until_that_takeover_commits() {
    for (case, at_flip, spent) in [
        ("ahead of the fence", false, false),
        ("on a spent tick", false, true),
        ("at the flip's tick", true, false),
    ] {
        let (mut cell, lost) = match at_flip {
            true => flip_tick(),
            false => {
                let (mut cell, lost) = lost_zone();
                named(&mut cell);
                (cell, lost)
            }
        };
        let owner = instance(lost.owner.get());
        cell.fixture.world.detach(lost.active, owner);
        takeover_marks(&cell, &lost);
        let bounds = cell.bounds.clone();
        if spent {
            let none = bounds.clone().spent();
            (cell.bounds, cell.zone.bounds) = (none.clone(), none);
        }
        let through = cell.now_us + 3 * SETTLE_US;
        while cell.now_us < through {
            let waited = turn(&mut cell);
            let fence = Some(Verdict::Alarm(Reason::Fence));
            assert_eq!(verdict(&waited), fence, "{case}: {}", waited.at);
            assert_eq!(waited.detaches, [], "{case}: {}", waited.at);
            assert!(!flipped(&cell, &lost), "{case}: {}", waited.at);
        }
        (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
        let successor = cell.shard(1).standby.expect("a named standby");
        same_volume_takeover(cell.store().clone())();
        assert_eq!(cell.shard(1).owner, successor, "{case}");
        turns_to_flip(&mut cell, &lost);
        flipped_once(&cell, &lost);
    }
}

fn latch_hold(store: Shared) -> Box<dyn FnOnce()> {
    Box::new(move || {
        let mut client = reconciler_client(&store);
        let key = Key::Replacement(shard(1));
        let read = client.read::<crate::failover::loss::Receipt>(key).unwrap();
        let held = crate::failover::loss::Receipt {
            held: true,
            ..read.value().clone()
        };
        client.replace(&read, held).unwrap();
    })
}

fn same_volume_takeover(store: Shared) -> Box<dyn FnOnce()> {
    Box::new(move || {
        let mut client = super::super::actuate::owner(&store);
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let successor = read.value().standby.expect("a named standby");
        let target = Target::of(read.value());
        client.take_over(&read, target, successor).unwrap();
    })
}

fn count_reads(
    faults: &super::super::actuate::Faults,
    key: Key,
    count: Rc<std::cell::Cell<usize>>,
) {
    let again = faults.clone();
    let counted: Box<dyn FnOnce()> = Box::new(move || {
        count.set(count.get() + 1);
        count_reads(&again, key, count);
    });
    faults.borrow_mut().before = Some((key, counted));
}

fn before_nth_read(
    faults: &super::super::actuate::Faults,
    key: Key,
    skip: usize,
    then: Box<dyn FnOnce()>,
) {
    let again = faults.clone();
    let armed: Box<dyn FnOnce()> = match skip {
        0 => then,
        _ => Box::new(move || before_nth_read(&again, key, skip - 1, then)),
    };
    faults.borrow_mut().before = Some((key, armed));
}

fn relisted_step_reads(key: impl Fn(&Cell) -> Key) -> usize {
    let (mut cell, lost) = flip_tick();
    cell.fixture
        .world
        .attach(lost.active, instance(lost.owner.get()));
    let count = Rc::new(std::cell::Cell::new(0));
    count_reads(&cell.faults, key(&cell), count.clone());
    turn(&mut cell);
    cell.faults.borrow_mut().before = None;
    count.get()
}

#[test]
fn a_hold_or_a_same_volume_takeover_behind_the_witness_s_reads_takes_no_detach() {
    let spare_of = |cell: &Cell| Key::Volume(cell.shard(1).spare.unwrap().0);
    let reads = relisted_step_reads(spare_of);
    assert!(reads >= 1, "the witness reads the spare's record");
    for (case, takes_over) in [("a hold", false), ("a same-volume takeover", true)] {
        let (mut cell, lost) = flip_tick();
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        let standby = cell.shard(1).standby;
        let store = cell.store().clone();
        let behind = match takes_over {
            true => same_volume_takeover(store),
            false => latch_hold(store),
        };
        before_nth_read(&cell.faults, spare_of(&cell), reads - 1, behind);
        let step = turn(&mut cell);
        assert!(
            cell.faults.borrow().before.is_none(),
            "{case}: the hook ran"
        );
        assert_eq!(
            step.detaches,
            [],
            "{case}: a detach behind the witness's reads"
        );
        assert!(!flipped(&cell, &lost), "{case}");
        if takes_over {
            let successor = standby.expect("a named standby");
            assert_eq!(cell.shard(1).owner, successor, "{case}");
            for _ in 0..4 {
                let later = turn(&mut cell);
                let tenure = instance(successor.get());
                assert!(
                    !later.detaches.contains(&(lost.active, tenure)),
                    "{case}: the new tenure detached"
                );
            }
        }
        assert!(
            cell.fixture.world.breaks.is_empty(),
            "{case}: {:?}",
            cell.fixture.world.breaks
        );
    }
}

#[test]
fn a_same_volume_takeover_inside_the_barrier_s_recheck_takes_no_detach() {
    let receipt = Key::Replacement(shard(1));
    let reads = relisted_step_reads(|_| receipt);
    assert!(reads >= 1, "the step reads the receipt");
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let successor = cell.shard(1).standby.expect("a named standby");
    let behind = same_volume_takeover(cell.store().clone());
    before_nth_read(&cell.faults, receipt, reads - 1, behind);
    let step = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the hook ran");
    assert_eq!(cell.shard(1).owner, successor);
    assert_eq!(
        step.detaches,
        [],
        "a detach behind a takeover committed inside the barrier's recheck"
    );
    let tenure = instance(successor.get());
    for _ in 0..4 {
        let later = turn(&mut cell);
        assert!(
            !later.detaches.contains(&(lost.active, tenure)),
            "the new tenure detached"
        );
    }
    assert!(
        cell.fixture.world.breaks.is_empty(),
        "{:?}",
        cell.fixture.world.breaks
    );
}

fn spare_of(cell: &Cell) -> Key {
    Key::Volume(cell.shard(1).spare.unwrap().0)
}

fn operator_holds(cell: &mut Cell) {
    let mut held = cell.fixture.listing.clone().unwrap();
    held.version += 1;
    held.zone_hold = true;
    cell.fixture.listing = Some(held);
}

fn bumped(store: &Shared) {
    let mut client = super::super::actuate::owner(store);
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
}

fn refuses_the_parked_write(cell: &Cell, lost: &Lost, case: &str) {
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "{case}: a flip parked at the moved version commits behind a listing of the owner"
    );
    assert!(!flipped(cell, lost), "{case}");
}

#[test]
fn a_peer_s_flip_parked_at_the_version_that_refused_a_loop_s_barrier_is_refused_behind_that_loop_s_step()
 {
    use super::super::actuate::{After, Faults, Hook};
    let gate = StandbyGate::qualified();
    let scene = || {
        let (mut peer, lost) = lost_zone();
        let quiet = Faults::default();
        let (hook, after) = (Hook::default(), After::default());
        let mut stalled = Cell::open(&peer.fixture, &quiet, &hook, &after, &peer.bounds);
        let mut kept = None;
        let mut ticks = 0..2 * FLIP_TICKS;
        while kept.is_none_or(|kept| peer.now_us < kept + SETTLE_US) {
            assert!(ticks.next().is_some(), "no settled first listing: {kept:?}");
            let directory = Ok(peer.fixture.directory());
            let theirs = stalled.survey(directory, &mut peer.fixture.world, peer.now_us);
            let world = &mut peer.fixture.world;
            stalled.actuate(&gate, &theirs, peer.now_us, world).unwrap();
            turn(&mut peer);
            kept = peer.zone.fence_kept(shard(1)).flatten();
        }
        assert!(!flipped(&peer, &lost));
        let owner = instance(lost.owner.get());
        peer.fixture.world.attach(lost.active, owner);
        let directory = Ok(peer.fixture.directory());
        let theirs = stalled.survey(directory, &mut peer.fixture.world, peer.now_us);
        let mut seen = World::new(peer.fixture.world.zone);
        seen.volumes = peer.fixture.world.volumes.clone();
        (peer, lost, stalled, quiet, theirs, seen)
    };
    let (peer, _lost, mut stalled, quiet, theirs, mut seen) = scene();
    let count = Rc::new(std::cell::Cell::new(0));
    count_reads(&quiet, spare_of(&peer), count.clone());
    let sent = stalled
        .actuate(&gate, &theirs, peer.now_us, &mut seen)
        .unwrap();
    assert!(matches!(
        replace_of(&sent, 1).and_then(|step| step.replaced),
        Some(Replaced::Fenced(_))
    ));

    let (peer, lost, mut stalled, quiet, theirs, mut seen) = scene();
    let (at, spare, store) = (peer.now_us, spare_of(&peer), peer.store().clone());
    let (parks, behind) = (store.clone(), quiet.clone());
    let peer = Rc::new(RefCell::new(peer));
    let (runs, displaced) = (peer.clone(), lost.active);
    let owner = instance(lost.owner.get());
    let settles: Box<dyn FnOnce()> = Box::new(move || {
        let cell = &mut *runs.borrow_mut();
        assert_eq!(turn(cell).detaches, [(displaced, owner)]);
        let mut kept = None;
        let mut ticks = 0..2 * FLIP_TICKS;
        while kept.is_none_or(|kept| cell.now_us < kept + SETTLE_US) {
            let listing = cell.zone.fence_kept(shard(1));
            assert!(
                ticks.next().is_some(),
                "no settled first listing: {listing:?}"
            );
            assert_eq!(turn(cell).detaches, []);
            kept = cell.zone.fence_kept(shard(1)).flatten();
        }
        park(cell, Key::Shard(shard(1)));
        turn(cell);
        let parked = cell.store().0.borrow().parked().clone();
        let keys: Vec<Key> = parked.iter().map(|(key, _)| *key).collect();
        assert_eq!(
            keys,
            [Key::Shard(shard(1))],
            "the peer's flip stands parked"
        );
        let lands: Box<dyn FnOnce()> = Box::new(move || drop(parks.release()));
        before_nth_read(&behind, spare, 0, lands);
    });
    before_nth_read(&quiet, spare, count.get() - 1, settles);
    let refused = stalled.actuate(&gate, &theirs, at, &mut seen).unwrap();
    assert!(
        peer.borrow().now_us > at + 2 * SETTLE_US,
        "the peer settled"
    );
    let refused = replace_of(&refused, 1).unwrap();
    assert_eq!(refused.verdict, Verdict::Wait(Reason::Moved));
    let detached = |event: &Event| matches!(event, Event::Detach(..));
    assert!(!seen.events().iter().any(detached));
    let peer = peer.borrow();
    refuses_the_parked_write(&peer, &lost, "the stalled loop's step");
    assert!(store.0.borrow().flips.is_empty());
}

#[test]
fn a_post_pass_barrier_refused_at_a_moved_version_writes_the_shard_record_once_more() {
    let scene = || {
        let (mut cell, lost) = flip_tick();
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        operator_holds(&mut cell);
        written_back(cell.store().clone(), Key::Shard(shard(1)))();
        (cell, lost)
    };
    let (mut cell, _lost) = scene();
    let count = Rc::new(std::cell::Cell::new(0));
    count_reads(&cell.faults, spare_of(&cell), count.clone());
    turn(&mut cell);
    let (mut cell, lost) = scene();
    let store = cell.store().clone();
    let peer: Box<dyn FnOnce()> = Box::new(move || {
        written_back(store.clone(), Key::Shard(shard(1)))();
        parked_shard_write(store);
    });
    before_nth_read(&cell.faults, spare_of(&cell), count.get() - 1, peer);
    let before = shard_commits(&cell);
    let refused = turn(&mut cell);
    assert!(cell.faults.borrow().before.is_none(), "the peer ran");
    assert_eq!(verdict(&refused), None);
    assert_eq!(refused.detaches, []);
    assert_eq!(
        shard_commits(&cell),
        before + 2,
        "the peer's write and one write behind the refusal"
    );
    refuses_the_parked_write(&cell, &lost, "the post-pass");
}

#[test]
fn a_witness_a_hold_or_a_moved_record_refuses_writes_the_shard_record_once_for_the_owner_the_wait_lists()
 {
    use crate::failover::loss::Receipt;
    let receipt = Key::Replacement(shard(1));
    type Behind = fn(&Shared);
    let held: Behind = |store| latch_hold(store.clone())();
    let bump: Behind = bumped;
    let later: Behind = |store| {
        let mut client = reconciler_client(store);
        let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
        let next = Receipt {
            attempt: read.value().attempt + 1,
            phase: crate::failover::loss::Phase::Open,
            fence: None,
            ..read.value().clone()
        };
        client.replace(&read, next).unwrap();
    };
    for (case, behind, planned) in [
        ("a hold behind the post-pass", held, false),
        ("a bump behind a wait", bump, true),
        ("a later attempt behind a wait", later, true),
    ] {
        let (mut cell, lost) = flip_tick();
        let spare = cell.shard(1).spare.unwrap().0;
        cell.fixture.world.volume(spare, super::warning());
        cell.zone.forget_fence(shard(1));
        turn(&mut cell);
        assert!(!cell.zone.fences.contains_key(&shard(1)), "{case}");
        let owner = instance(lost.owner.get());
        cell.fixture.world.attach(lost.active, owner);
        if !planned {
            operator_holds(&mut cell);
        }
        let survey = cell.survey();
        behind(cell.store());
        parked_shard_write(cell.store().clone());
        let commits = |cell: &Cell| {
            let store = cell.store().0.borrow();
            [Key::Shard(shard(1)), receipt].map(|key| store.commit_count(&key))
        };
        let (before, from) = (commits(&cell), cell.fixture.world.events().len());
        let outcomes = cell.actuate(&survey);
        assert_eq!(replace_of(&outcomes, 1).is_some(), planned, "{case}");
        let events = &cell.fixture.world.events()[from..];
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Detach(..))),
            "{case}"
        );
        assert_eq!(
            commits(&cell),
            [before[0] + 1, before[1]],
            "{case}: one write of the shard"
        );
        refuses_the_parked_write(&cell, &lost, case);
    }
}

#[test]
fn a_kept_witness_refused_beside_unread_records_writes_the_shard_record_once() {
    let (mut cell, lost) = flip_tick();
    written_back(cell.store().clone(), Key::Shard(shard(1)))();
    parked_shard_write(cell.store().clone());
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    cell.faults.borrow_mut().unread = Some(spare_of(&cell));
    let before = shard_commits(&cell);
    let unread = turn(&mut cell);
    assert_eq!(verdict(&unread), None);
    assert_eq!(unread.detaches, []);
    assert_eq!(shard_commits(&cell), before + 1);
    refuses_the_parked_write(&cell, &lost, "unread records");
}

#[test]
fn a_second_write_another_write_refuses_leaves_the_listing_to_the_tick_s_barrier() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let reads = relisted_step_reads(spare_of);
    let store = cell.store().clone();
    let peer = written_back(store.clone(), Key::Shard(shard(1)));
    before_nth_read(&cell.faults, spare_of(&cell), reads - 1, peer);
    let again: Box<dyn FnOnce()> = Box::new(move || {
        written_back(store.clone(), Key::Shard(shard(1)))();
        parked_shard_write(store);
    });
    *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), again));
    let before = shard_commits(&cell);
    let refused = turn(&mut cell);
    assert!(
        cell.hook.borrow().is_none(),
        "the second write met the hook"
    );
    assert_eq!(refused.detaches, []);
    assert_eq!(verdict(&refused), Some(Verdict::Wait(Reason::Moved)));
    assert_eq!(
        shard_commits(&cell),
        before + 3,
        "two peer writes, and the tick's barrier over a listing no write had barred"
    );
    refuses_the_parked_write(&cell, &lost, "a refused second write");
}

/// The cause that holds shard 1's `Replace` step ahead of its fence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// `Unconfirmed`: the displaced volume reads in use.
    Unconfirmed,
    /// `Unhealthy`: the spare reads `warning`.
    Unhealthy,
    /// `Unlisted`: the spare's attachment listing fails.
    Unlisted,
    /// `Attacher`: a move holds the spare's attaching host.
    Attacher,
    /// `Budget`: the tick has zero writes and zero calls left.
    Budget,
}

impl Ahead {
    /// After the fence sends a detach, a wait that held `Replace` ahead of the fence surfaces as a fence alarm, and
    /// `Ahead::Budget` preserves `Wait(Reason::Budget)` after the detach.
    fn behind_detach(self) -> Verdict {
        match self {
            Self::Budget => Verdict::Wait(Reason::Budget),
            _ => Verdict::Alarm(Reason::Fence),
        }
    }

    fn hold(self, cell: &mut Cell, lost: &Lost, spare: (VolumeId, Host)) {
        use crate::failover::rollout::{Bounds, MoveId};
        match self {
            Self::Unconfirmed => {
                cell.fixture.world.volume(lost.active, in_use());
                cell.restart();
            }
            Self::Unhealthy => cell.fixture.world.volume(spare.0, super::warning()),
            Self::Unlisted => {
                cell.fixture.world.faults.unlisted.insert(spare.0);
            }
            Self::Attacher => {
                let gate = StandbyGate::qualified();
                let bounds =
                    Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
                let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
                assert_eq!(cell.zone.open_served(&gate, bounds, deadline, 100), Ok(()));
                let moved = vec![(spare.1, MoveId::new([7; 16]))];
                let restored = (cell.zone).rebuild_deploy(Vec::new(), moved, None, cell.now_us);
                assert_eq!(restored, Some(Ok(())));
            }
            Self::Budget => {
                let spent = cell.bounds.clone().spent();
                (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
            }
        }
    }
}

/// `parked_shard_write` parks an exact-version write of shard 1's record as read, using the version a peer's flip
/// commit expects. The write stays unacknowledged until `release`.
fn parked_shard_write(store: Shared) {
    let client = Client::open(AsReconciler(ParkShard(store)), MemLog::default());
    let mut client = client.unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let parked = client.replace(&read, *read.value()).map(drop);
    assert_eq!(parked, Err(StoreError::Unknown));
}

/// `Seen` describes the survey evidence about attachments to the displaced volume on the barrier tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Bound,
    Unreadable,
    Refused,
    Rebound,
}

fn barred_ahead_of_the_fence(ahead: Ahead) {
    barred_ahead_of_the_fence_by(ahead, Seen::Bound, false);
}

fn barred_ahead_of_the_fence_by(ahead: Ahead, seen: Seen, stale: bool) -> (Cell, Lost) {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_kept(shard(1)).is_some() {
            break;
        }
        turn(&mut cell);
    }
    assert!(cell.zone.fence_kept(shard(1)).is_some(), "{ahead:?}");
    let spare = cell.shard(1).spare.unwrap();
    ahead.hold(&mut cell, &lost, spare);
    let wait = Some(ahead.behind_detach());
    for _ in 0..4 {
        if verdict(&turn(&mut cell)) == wait {
            break;
        }
    }
    let held = turn(&mut cell);
    assert_eq!(verdict(&held), wait, "{ahead:?}");
    assert!(!flipped(&cell, &lost), "{ahead:?}");
    if stale {
        written_back(cell.store().clone(), Key::Shard(shard(1)))();
    }
    parked_shard_write(cell.store().clone());
    let owner = instance(lost.owner.get());
    match seen {
        Seen::Bound => cell.fixture.world.attach(lost.active, owner),
        Seen::Unreadable => {
            let rows = cell.fixture.world.volumes.iter_mut();
            let row = rows.into_iter().find(|row| row.volume == lost.active);
            row.unwrap().attachments.push("unreadable".to_owned());
        }
        Seen::Refused => {
            let faults = &mut cell.fixture.world.faults;
            faults.volumes = true;
            faults.sightings = vec![(lost.active, vec![owner.as_str().to_owned()])];
        }
        Seen::Rebound => {
            let rebound = instance(9);
            super::super::actuate::plant_stored(cell.store(), lost.active, |held| {
                let own = held
                    .events
                    .iter_mut()
                    .filter(|event| event.host == lost.owner);
                let attach = own.filter(|event| event.kind == EventKind::Attach).last();
                attach.unwrap().instance = Some(rebound);
            });
            cell.fixture.world.attach(lost.active, rebound);
        }
    }
    let keys = [Key::Shard(shard(1)), Key::Replacement(shard(1))];
    let commits = |cell: &Cell| keys.map(|key| cell.store().0.borrow().commit_count(&key));
    let before = commits(&cell);
    let barred = turn(&mut cell);
    if seen != Seen::Refused {
        assert_eq!(verdict(&barred), wait, "{ahead:?}");
    }
    assert_eq!(barred.detaches, [], "{ahead:?}");
    assert_eq!(
        commits(&cell),
        before.map(|count| count + 1),
        "{ahead:?} {seen:?} {stale}: the barrier writes the shard record and the receipt back once each"
    );
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "{ahead:?} {seen:?} {stale}: the parked write commits behind a relisting the held step saw"
    );
    assert!(!flipped(&cell, &lost), "{ahead:?}");
    (cell, lost)
}

fn barred_under_an_operator_hold() -> (Cell, Lost) {
    let (mut cell, lost) = flip_tick();
    operator_holds(&mut cell);
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let before = commits(&cell);
    let barred = turn(&mut cell);
    assert_eq!(verdict(&barred), None, "the hold schedules no Replace step");
    assert_eq!(commits(&cell), before.map(|count| count + 1));
    (cell, lost)
}

fn barred_beside_unread_records() -> (Cell, Lost) {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    cell.faults.borrow_mut().unread = Some(spare_of(&cell));
    let before = commits(&cell);
    let barred = turn(&mut cell);
    assert_eq!(
        verdict(&barred),
        None,
        "the plan holds no step for the shard"
    );
    assert_eq!(commits(&cell), before.map(|count| count + 1));
    (cell, lost)
}

fn barred_again_behind_a_peer_s_write(cell: &mut Cell, lost: &Lost, case: &str, receipt: usize) {
    let stood = commits(cell);
    turn(cell);
    assert_eq!(
        commits(cell),
        stood,
        "{case}: an equal tick behind the barrier writes neither record"
    );
    written_back(cell.store().clone(), Key::Shard(shard(1)))();
    parked_shard_write(cell.store().clone());
    let moved = commits(cell);
    let again = turn(cell);
    assert_eq!(again.detaches, [], "{case}");
    assert_eq!(
        commits(cell),
        [moved[0] + 1, moved[1] + receipt],
        "{case}: the same listing behind a peer's write of the shard record takes a barrier of its own"
    );
    refuses_the_parked_write(cell, lost, case);
    let barred = commits(cell);
    turn(cell);
    assert_eq!(
        commits(cell),
        barred,
        "{case}: an equal tick behind the second barrier writes neither record"
    );
}

#[test]
fn a_peer_s_write_of_the_shard_record_behind_a_loop_s_barrier_takes_a_barrier_from_the_same_listing()
 {
    for ahead in [Ahead::Unhealthy, Ahead::Unconfirmed] {
        let (mut cell, lost) = barred_ahead_of_the_fence_by(ahead, Seen::Bound, false);
        barred_again_behind_a_peer_s_write(&mut cell, &lost, &format!("{ahead:?}"), 1);
    }
    let (mut cell, lost) = barred_under_an_operator_hold();
    barred_again_behind_a_peer_s_write(&mut cell, &lost, "an operator hold", 1);
}

#[test]
fn a_peer_s_write_of_the_shard_record_behind_a_barrier_beside_unread_records_takes_one_write_back()
{
    let (mut cell, lost) = barred_beside_unread_records();
    barred_again_behind_a_peer_s_write(&mut cell, &lost, "unread records", 0);
}

#[test]
fn a_failed_read_of_the_shard_record_behind_a_loop_s_barrier_stands_for_no_barrier() {
    use crate::failover::report::alarm_tests::controls::slot;
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    let store_errors =
        |cell: &Cell| cell.zone.telemetry.events.errors[slot(STEP_ERRORS, StepError::Store)];
    for unread in [false, true] {
        let (mut cell, lost) = match unread {
            true => barred_beside_unread_records(),
            false => barred_under_an_operator_hold(),
        };
        let surveyed = cell.faults.borrow().unread;
        let (stood, errors) = (commits(&cell), store_errors(&cell));
        let survey = cell.survey();
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
        cell.actuate(&survey);
        cell.faults.borrow_mut().unread = surveyed;
        cell.after_actuate();
        assert_eq!(
            commits(&cell),
            stood,
            "unread {unread}: a tick whose reads of the shard record fail writes neither record"
        );
        assert!(
            store_errors(&cell) > errors,
            "unread {unread}: the write-back behind the failed read reports the store's error"
        );
        turn(&mut cell);
        assert_eq!(
            commits(&cell),
            stood.map(|count| count + 1),
            "unread {unread}: the same listing behind a failed read of the shard record takes the barrier again"
        );
        assert!(!flipped(&cell, &lost), "unread {unread}");
    }
}

#[test]
fn a_relisting_seen_over_a_stale_kept_witness_writes_the_barrier_over_a_witness_read_again() {
    barred_ahead_of_the_fence_by(Ahead::Unconfirmed, Seen::Bound, true);
}

#[test]
fn an_unreadable_entry_seen_on_the_displaced_volume_writes_the_barrier() {
    barred_ahead_of_the_fence_by(Ahead::Unconfirmed, Seen::Unreadable, false);
}

#[test]
fn a_relisting_a_refused_survey_read_writes_the_barrier() {
    barred_ahead_of_the_fence_by(Ahead::Unconfirmed, Seen::Refused, false);
}

#[test]
fn a_relisting_whose_binding_the_kept_witness_predates_writes_the_barrier_over_a_witness_read_again()
 {
    barred_ahead_of_the_fence_by(Ahead::Unhealthy, Seen::Rebound, false);
}

#[test]
fn the_write_back_after_a_detach_s_return_lands_on_a_step_that_waits_ahead_of_the_fence() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let barred = turn(&mut cell);
    assert_eq!(barred.detaches, [(lost.active, owner)]);
    let flipped_by_peer = parked_peer_flip(cell.store().clone());
    assert_eq!(
        flipped_by_peer,
        Err(ReconcileError::Store(StoreError::Unknown))
    );
    let spare = cell.shard(1).spare.unwrap();
    let healthy = (cell.fixture.world.volumes.iter())
        .find(|row| row.volume == spare.0)
        .map(|row| row.condition)
        .unwrap();
    cell.fixture.world.volume(spare.0, super::warning());
    let before = shard_commits(&cell);
    let returned = turn(&mut cell);
    assert_eq!(verdict(&returned), Some(Verdict::Alarm(Reason::Fence)));
    assert!(returned.detaches.is_empty());
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the step after the return writes the shard back"
    );
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "a flip parked over the first barrier commits behind the detach's return"
    );
    assert!(!flipped(&cell, &lost));
    cell.fixture.world.volume(spare.0, healthy);
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

#[test]
fn a_barrier_refused_ahead_of_the_detach_leaves_the_relisting_to_the_tick_s_barrier() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let store = cell.store().clone();
    let moved = written_back(store.clone(), Key::Shard(shard(1)));
    let plant: Box<dyn FnOnce()> = Box::new(move || {
        moved();
        parked_shard_write(store);
    });
    *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), plant));
    let before = shard_commits(&cell);
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert_eq!(verdict(&refused), Some(Verdict::Wait(Reason::Moved)));
    assert_eq!(refused.detaches, [], "a detach behind a refused barrier");
    assert_eq!(
        shard_commits(&cell),
        before + 2,
        "the peer's write-back and the tick's barrier each commit the shard"
    );
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "a flip parked at the moved version commits behind the relisting"
    );
    assert!(!flipped(&cell, &lost));
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

#[test]
fn a_relisting_beside_a_failed_read_of_the_shard_s_records_writes_the_barrier_over_the_kept_witness()
 {
    let (mut cell, lost) = flip_tick();
    parked_shard_write(cell.store().clone());
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let spare = cell.shard(1).spare.unwrap();
    cell.faults.borrow_mut().unread = Some(Key::Volume(spare.0));
    let before = shard_commits(&cell);
    let unread = turn(&mut cell);
    assert_eq!(
        verdict(&unread),
        None,
        "the plan holds no step for the shard"
    );
    assert_eq!(unread.detaches, []);
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the tick's barrier writes the shard record back"
    );
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked write commits behind a relisting beside a failed records read"
    );
    assert!(!flipped(&cell, &lost));
    cell.faults.borrow_mut().unread = None;
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

/// After the fence sends a detach, `Replace` returns `Alarm(Fence)` for `Ahead::Unconfirmed`.
#[test]
fn a_relisting_seen_on_an_unconfirmed_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Unconfirmed);
}

/// After the fence sends a detach, `Replace` returns `Alarm(Fence)` for `Ahead::Unhealthy`.
#[test]
fn a_relisting_seen_on_an_unhealthy_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Unhealthy);
}

/// After the fence sends a detach, `Replace` returns `Alarm(Fence)` for `Ahead::Unlisted`.
#[test]
fn a_relisting_seen_on_an_unlisted_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Unlisted);
}

/// After the fence sends a detach, `Replace` returns `Alarm(Fence)` for `Ahead::Attacher`.
#[test]
fn a_relisting_seen_on_an_attacher_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Attacher);
}

/// The step waits `Budget` when the tick has zero writes and zero calls left.
#[test]
fn a_relisting_seen_on_a_spent_tick_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Budget);
}

/// The world's row for `volume` supplies the readable instances.
fn attached(cell: &Cell, volume: VolumeId) -> Vec<InstanceId> {
    let rows = cell.fixture.world.volumes.iter();
    let row = rows.clone().find(|row| row.volume == volume).unwrap();
    let ids = row.attachments.iter().filter_map(|id| InstanceId::new(id));
    ids.collect()
}

fn a_relisting_behind_a_committed_flip_is_detached(restarted: bool) {
    use super::super::world::DetachFault;
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    if restarted {
        let unknown = DetachFault::Unknown { detached: false };
        cell.fixture.world.faults.detach.push_back(unknown);
    }
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    let retired = turn(&mut cell);
    flipped_once(&cell, &lost);
    let mut detaches: Vec<_> = retired.detaches;
    if restarted {
        assert_eq!(
            detaches,
            [(lost.active, owner)],
            "the first leftover detach"
        );
        assert!(attached(&cell, lost.active).contains(&owner));
        cell.restart();
    }
    for _ in 0..SETTLE_US / (10 * S) {
        if !attached(&cell, lost.active).contains(&owner) {
            break;
        }
        let turned = turn(&mut cell);
        detaches.extend(turned.detaches);
    }
    let sent = 1 + usize::from(restarted);
    assert_eq!(detaches, vec![(lost.active, owner); sent], "{restarted}");
    assert!(
        !attached(&cell, lost.active).contains(&owner),
        "{restarted}: the relisted owner stays attached to the retired volume"
    );
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    cell.clean();
}

#[test]
fn the_reconciliation_behind_a_flip_detaches_an_owner_relisted_on_the_retired_volume() {
    a_relisting_behind_a_committed_flip_is_detached(false);
}

#[test]
fn a_restarted_loop_detaches_an_owner_relisted_on_the_retired_volume() {
    a_relisting_behind_a_committed_flip_is_detached(true);
}

#[test]
fn a_loop_restarted_between_the_flip_s_commit_and_its_retirement_retires_the_volume_and_detaches_the_owner()
 {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Active);
    cell.restart();
    let mut detaches = Vec::new();
    for _ in 0..SETTLE_US / (10 * S) {
        if !attached(&cell, lost.active).contains(&owner) {
            break;
        }
        detaches.extend(turn(&mut cell).detaches);
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert_eq!(detaches, [(lost.active, owner)]);
    assert!(
        !attached(&cell, lost.active).contains(&owner),
        "the relisted owner stays attached to the displaced volume"
    );
}

#[test]
fn a_recordless_volume_and_an_unstarted_shard_leave_the_leftover_detach_running() {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let foreign = VolumeId::new("vol-00").unwrap();
    assert!(foreign < lost.active);
    cell.fixture.world.volume(foreign, in_use());
    cell.fixture.world.attach(foreign, instance(9));
    let held = cell.fixture.listing.clone().unwrap();
    let mut wider = super::super::directory::listing(1, 3);
    wider.hosts = held.hosts.clone();
    wider.version = held.version + 1;
    cell.fixture.listing = Some(wider);
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    let mut detaches = Vec::new();
    for _ in 0..SETTLE_US / (10 * S) {
        if !attached(&cell, lost.active).contains(&owner) {
            break;
        }
        detaches.extend(turn(&mut cell).detaches);
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert_eq!(detaches, [(lost.active, owner)]);
    assert!(attached(&cell, foreign).contains(&instance(9)));
}

fn restarted_behind_a_committed_flip() -> (Cell, Lost, InstanceId) {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Active);
    cell.restart();
    (cell, lost, owner)
}

#[test]
fn a_leftover_detach_whose_clock_reads_a_tick_past_its_survey_waits_for_a_tick_that_reads_inside() {
    let (mut cell, lost, owner) = restarted_behind_a_committed_flip();
    cell.stall_us = Some(cell.bounds.config().tick_us);
    for tick in 0..6 {
        let late = turn(&mut cell);
        assert_eq!(late.detaches, [], "tick {tick}");
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert!(attached(&cell, lost.active).contains(&owner));
    cell.stall_us = Some(0);
    let sent = turn(&mut cell);
    assert_eq!(sent.detaches, [(lost.active, owner)]);
    assert!(!attached(&cell, lost.active).contains(&owner));
}

#[test]
fn a_fence_s_detach_whose_clock_reads_a_tick_past_its_survey_waits_for_a_tick_that_reads_inside() {
    let (mut cell, lost) = flip_tick();
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    cell.stall_us = Some(cell.bounds.config().tick_us);
    for tick in 0..3 {
        let late = turn(&mut cell);
        assert_eq!(late.detaches, [], "tick {tick}");
        let overrun = Some(Verdict::Wait(Reason::Overrun));
        assert_eq!(verdict(&late), overrun, "tick {tick}");
    }
    assert!(attached(&cell, lost.active).contains(&owner));
    cell.stall_us = Some(0);
    let sent = turn(&mut cell);
    assert_eq!(sent.detaches, [(lost.active, owner)]);
}

#[test]
fn a_volume_whose_record_does_not_decode_leaves_the_leftover_detach_of_a_later_volume_running() {
    let (mut cell, lost, owner) = restarted_behind_a_committed_flip();
    let foreign = VolumeId::new("vol-00").unwrap();
    assert!(foreign < lost.active);
    cell.fixture.world.volume(foreign, in_use());
    cell.fixture.world.attach(foreign, instance(9));
    let mut store = cell.store().clone();
    let planted = store.write(&Key::Volume(foreign), &Write::Create(vec![0xff; 3]));
    assert!(matches!(planted, Written::Committed(_)), "{planted:?}");
    let mut detaches = Vec::new();
    for _ in 0..SETTLE_US / (10 * S) {
        if !attached(&cell, lost.active).contains(&owner) {
            break;
        }
        detaches.extend(turn(&mut cell).detaches);
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert_eq!(detaches, [(lost.active, owner)]);
    assert!(attached(&cell, foreign).contains(&instance(9)));
}

#[test]
fn a_restarted_loop_whose_calls_are_spent_retires_the_volume_behind_a_committed_flip() {
    let (mut cell, lost, owner) = restarted_behind_a_committed_flip();
    let bounds = cell.bounds.clone();
    let callless = bounds.clone().spent().with_writes(3);
    (cell.bounds, cell.zone.bounds) = (callless.clone(), callless);
    for _ in 0..4 {
        if record_of(&cell, lost.active).state == VolumeState::Retired {
            break;
        }
        assert_eq!(turn(&mut cell).detaches, []);
    }
    assert_eq!(
        record_of(&cell, lost.active).state,
        VolumeState::Retired,
        "a tick with no call left retires the displaced volume"
    );
    (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
    let mut detaches = Vec::new();
    for _ in 0..SETTLE_US / (10 * S) {
        if !attached(&cell, lost.active).contains(&owner) {
            break;
        }
        detaches.extend(turn(&mut cell).detaches);
    }
    assert_eq!(detaches, [(lost.active, owner)]);
}

/// One call is left for two listed attachments of a retired volume. The first detach spends it. The pass goes on
/// with the later volume, which a committed flip displaced and no loop retired, and queues its retirement without a
/// further call. A pass that ends with the spent call leaves that retirement to a later tick.
#[test]
fn a_spent_call_inside_one_retired_volume_leaves_the_pass_to_find_a_later_unretired_one() {
    let (mut cell, lost, _) = restarted_behind_a_committed_flip();
    let retired = VolumeId::new("vol-00").unwrap();
    assert!(retired < lost.active);
    let mut record = record_of(&cell, lost.active);
    (record.volume, record.state) = (retired, VolumeState::Retired);
    record.pairs.clear();
    let bound: Vec<InstanceId> = record
        .events
        .iter()
        .filter_map(|event| event.instance)
        .collect();
    assert!(bound.len() >= 2, "{bound:?}");
    let mut store = cell.store().clone();
    let planted = store.write(
        &Key::Volume(retired),
        &Write::Create(crate::failover::records::Record::encode(&record)),
    );
    assert!(matches!(planted, Written::Committed(_)), "{planted:?}");
    cell.fixture.world.volume(retired, in_use());
    for &instance in &bound {
        cell.fixture.world.attach(retired, instance);
    }
    let bounds = cell.bounds.clone().with_calls(1);
    (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds);
    let first = turn(&mut cell);
    assert_eq!(first.detaches.len(), 1, "{:?}", first.detaches);
    assert_eq!(first.detaches[0].0, retired);
    assert!(cell.zone.displaced.contains_key(&(shard(1), lost.active)));
}

#[test]
fn a_volume_of_a_shard_the_directory_omits_queues_no_retirement_from_the_leftover_pass() {
    let (mut cell, lost, owner) = restarted_behind_a_committed_flip();
    super::list_shard_1(&mut cell, false);
    for _ in 0..4 {
        assert_eq!(turn(&mut cell).detaches, []);
        assert_eq!(
            record_of(&cell, lost.active).state,
            VolumeState::Active,
            "the leftover pass retires a volume of a shard the directory omits"
        );
    }
    super::list_shard_1(&mut cell, true);
    let mut detaches = Vec::new();
    for _ in 0..SETTLE_US / (10 * S) {
        if !attached(&cell, lost.active).contains(&owner) {
            break;
        }
        detaches.extend(turn(&mut cell).detaches);
    }
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    assert_eq!(detaches, [(lost.active, owner)]);
}

#[test]
fn the_leftover_check_reads_every_shard_record_that_can_name_the_retired_volume() {
    let (mut cell, lost) = flip_tick();
    turn(&mut cell);
    assert!(flipped(&cell, &lost));
    turn(&mut cell);
    assert_eq!(record_of(&cell, lost.active).state, VolumeState::Retired);
    let owner = instance(lost.owner.get());
    cell.fixture.world.breaks.clear();
    cell.fixture.world.check_leftover(lost.active, owner);
    assert_eq!(
        cell.fixture.world.breaks,
        Vec::<String>::new(),
        "no shard names the retired volume"
    );
    let other = ShardRecord {
        shard: shard(9),
        active: lost.active,
        ..cell.shard(1)
    };
    let mut client = super::super::actuate::owner(cell.store());
    client.create(Key::Shard(shard(9)), other).unwrap();
    cell.fixture.world.check_leftover(lost.active, owner);
    assert_eq!(
        cell.fixture.world.breaks.len(),
        1,
        "a second shard that names the retired volume active breaks the leftover detach"
    );
}

fn flip_tick_beside(third: Host) -> (Cell, Lost) {
    use crate::failover::records::ERA;
    let (mut cell, lost) = lost_zone();
    super::super::actuate::plant_record(&cell, lost.active, |held| {
        let seq = held.push(EventKind::Attach, third, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = Some(instance(third.get()));
    });
    named(&mut cell);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        turn(&mut cell);
    }
    (cell, lost)
}

#[test]
fn the_mark_binds_the_owner_s_looked_up_instance_and_the_retirement_ends_that_entry() {
    let (mut cell, lost) = lost_zone();
    super::super::actuate::plant_record(&cell, lost.active, |held| {
        let seq = held.live(lost.owner).expect("the owner's live attach");
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = None;
    });
    assert_eq!(
        own_events(&record_of(&cell, lost.active), lost.owner),
        [(EventKind::Attach, None)]
    );
    named(&mut cell);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        turn(&mut cell);
    }
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let owner = instance(lost.owner.get());
    assert_eq!(
        own_events(&record_of(&cell, lost.active), lost.owner),
        [(EventKind::Attach, Some(owner))],
        "the mark binds the owner's looked-up instance and keeps its entry live"
    );
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    turn(&mut cell);
    let retired = record_of(&cell, lost.active);
    assert_eq!(retired.state, VolumeState::Retired);
    assert_eq!(
        own_events(&retired, lost.owner),
        [(EventKind::Ended, Some(owner))],
        "the retirement ends the owner's entry with the instance the mark bound"
    );
}

/// BIND-STATED at the loss fence's witness. The displaced owner's live entry binds no instance, so the witness
/// looks its instance up in the caller's rows and binds it for the fence's detaches and the flip's mark. A fresh
/// report that gives the owner another instance, or gives the row's instance to another host, refuses the
/// witness `RowMismatch`. No report, the owner's report of the row's instance and another host's report of
/// another instance leave it. A witness that reads no report binds the row's instance under each of them.
#[test]
fn a_displacement_takes_no_looked_up_row_that_a_fresh_report_contradicts() {
    let (mut cell, lost) = lost_zone();
    rebind(&cell, lost.owner, None);
    named(&mut cell);
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let (target, spare) = (Target::of(&record), record.spare.unwrap());
    let gate = StandbyGate::qualified();
    let mut peer = Reconciler::new(reconciler_client(cell.store()));
    let (own, stray) = (instance(lost.owner.get()), instance(99));
    let other = unrecorded_hosts(&cell, lost.active)[0];
    let row = |host: Host, instance: InstanceId| Peer { host, instance };
    let rows = [row(lost.owner, own)];
    let mut binds = |stated: &[Peer]| {
        let witness = peer.displacement(&gate, shard(1), target, spare, &rows, stated);
        witness.map(|witness| witness.bound(own.as_str()).is_some())
    };
    assert_eq!(binds(&[]), Ok(true));
    assert_eq!(binds(&[row(lost.owner, own)]), Ok(true));
    assert_eq!(binds(&[row(other, stray)]), Ok(true));
    let mismatch = Err(ReconcileError::RowMismatch);
    assert_eq!(binds(&[row(lost.owner, stray)]), mismatch);
    assert_eq!(binds(&[row(other, own)]), mismatch);
}

/// BIND-STATED at the loss fence. While the displaced owner's fresh report states another instance than its
/// row, the `Replace` step alarms `RowMismatch` on every tick, sends no detach and leaves the displaced record
/// and the shard's generation as they stand. Once the report states the row's instance, the fence detaches
/// that instance, the mark binds it and the flip commits. A step that takes the row under the contradicting
/// report detaches the looked-up instance and writes it into the owner's entry.
#[test]
fn the_loss_fence_takes_no_looked_up_instance_that_its_host_s_report_contradicts() {
    let (mut cell, lost) = lost_zone();
    rebind(&cell, lost.owner, None);
    let (own, stray) = (instance(lost.owner.get()), instance(99));
    cell.fixture.stated.insert(lost.owner.get(), stray);
    named(&mut cell);
    let before = record_of(&cell, lost.active);
    assert_eq!(own_events(&before, lost.owner), [(EventKind::Attach, None)]);
    for _ in 0..40 {
        let held = turn(&mut cell);
        let alarm = Some(Verdict::Alarm(Reason::RowMismatch));
        assert_eq!(verdict(&held), alarm, "at {}", held.at);
        assert_eq!(held.detaches, [], "at {}", held.at);
    }
    assert!(!flipped(&cell, &lost));
    assert_eq!(record_of(&cell, lost.active), before);

    cell.fixture.stated.insert(lost.owner.get(), own);
    let turns = turns_to_flip(&mut cell, &lost);
    let mut detached = turns.iter().flat_map(|turn| &turn.detaches);
    assert!(detached.any(|sent| *sent == (lost.active, own)));
    turn(&mut cell);
    let retired = record_of(&cell, lost.active);
    assert_eq!(retired.state, VolumeState::Retired);
    assert_eq!(
        own_events(&retired, lost.owner),
        [(EventKind::Ended, Some(own))]
    );
}

/// The scene of the case above at its first refused tick, with the instance that the owner's row names.
fn refused_fence() -> (Cell, Lost, InstanceId) {
    let (mut cell, lost) = lost_zone();
    rebind(&cell, lost.owner, None);
    cell.fixture.stated.insert(lost.owner.get(), instance(99));
    named(&mut cell);
    let own = instance(lost.owner.get());
    (cell, lost, own)
}

const MISMATCH: Verdict = Verdict::Alarm(Reason::RowMismatch);

/// The verdicts of one tick's lines on shard 1's `Replace` step, in the order the tick returns them.
fn replace_lines(cell: &mut Cell) -> Vec<Verdict> {
    let (_, outcomes) = cell.tick();
    let replace = |outcome: &&Outcome| {
        outcome.step.shard() == shard(1) && matches!(outcome.step, Step::Replace { .. })
    };
    let lines = outcomes.iter().filter(replace);
    lines.map(|outcome| outcome.verdict).collect()
}

/// FLIP-FENCE under BIND-STATED, the clock. The first tick on which a report refuses the loss fence makes the
/// shard's fence and starts its clock, and the later refused ticks keep that start. A step that leaves ahead of
/// the fence on the refusal holds no fence and no start, so the fence's bound never comes.
#[test]
fn a_loss_fence_that_a_report_refuses_starts_its_clock_on_its_first_refused_tick() {
    let (mut cell, _, _) = refused_fence();
    let first = turn(&mut cell);
    assert_eq!(verdict(&first), Some(MISMATCH));
    let from = cell.zone.fence_from(shard(1));
    assert_eq!(from, Some(first.at));
    for _ in 0..10 {
        assert_eq!(verdict(&turn(&mut cell)), Some(MISMATCH));
    }
    assert_eq!(cell.zone.fence_from(shard(1)), from);
}

/// FENCE-STAGE under BIND-STATED, the two alarms. Each tick of a refused loss fence reads `Alarm(RowMismatch)` on
/// the `Replace` step, and from the tick on which the attempt's loss stage reaches its bound the same tick reads
/// `Alarm(Fence)` on that step behind it. A loop that reports the cause alone reads no `Alarm(Fence)` on any of
/// these ticks.
#[test]
fn a_refused_loss_fence_past_its_bound_reads_the_fence_alarm_beside_its_cause() {
    let (mut cell, _, _) = refused_fence();
    let limit = stage_limit(&cell.zone);
    let late = [MISMATCH, Verdict::Alarm(Reason::Fence)];
    let mut read = Vec::new();
    while cell.now_us < limit + 10 * 10 * S {
        read.push((cell.now_us, replace_lines(&mut cell)));
    }
    let first = read.iter().position(|(_, lines)| *lines == late);
    let first = first.expect("the fence alarm beside the cause");
    assert!(read[first].0 >= limit && read[first].0 < limit + 10 * S);
    for (at, lines) in &read[..first] {
        assert_eq!(*lines, [MISMATCH], "at {at}");
    }
    for (at, lines) in &read[first..] {
        assert_eq!(*lines, late, "at {at}");
    }
}

/// SHARD-BARRIER under BIND-STATED, the point listing. Every instance leaves the displaced volume, and a refused
/// tick with no sighting writes no barrier. The owner's instance is then listed again behind a survey whose rows
/// omit it: the step of that survey reads the volume's listing in its own call, writes the barrier and keeps its
/// alarm. A step that judges the survey's rows alone writes no barrier on that tick.
#[test]
fn a_refused_loss_fence_reads_its_point_listing_and_bars_a_relisting_behind_the_survey() {
    let (mut cell, lost, own) = refused_fence();
    for listed in cell.fixture.world.next_listing(lost.active).unwrap() {
        let attached = InstanceId::new(&listed).unwrap();
        cell.fixture.world.detach(lost.active, attached);
    }
    turn(&mut cell);
    let before = shard_commits(&cell);
    assert_eq!(verdict(&turn(&mut cell)), Some(MISMATCH));
    assert_eq!(shard_commits(&cell), before, "a tick with no sighting");
    let survey = cell.survey();
    cell.fixture.world.attach(lost.active, own);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let step = replace_of(&outcomes, 1).map(|step| step.verdict);
    assert_eq!(step, Some(MISMATCH));
    assert_eq!(shard_commits(&cell), before + 1, "the relisting's barrier");
    assert!(!flipped(&cell, &lost));
}

/// ONE-ATTEMPT beside BIND-STATED at `writes_per_tick = 1` and `calls_per_tick = 1`: on the tick whose one write
/// and one call shard 1's create takes, shard 2's `Replace` step, whose loss fence a report refuses, still reads
/// `Alarm(RowMismatch)`. A loop that holds the refused step to the tick's budgets reads `Wait(Budget)` there.
#[test]
fn a_refused_loss_fence_keeps_its_alarm_on_a_tick_whose_budgets_are_spent() {
    use super::super::observe::error;
    let mut config = super::super::config::config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    super::open_with(&mut cell, &before[1], held, true);
    cell.fixture.world.volume(before[1].active, error());
    plant_record(&cell, before[1].active, |held| {
        let seq = held.live(before[1].owner).expect("the owner's live attach");
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = None;
    });
    (cell.fixture.stated).insert(before[1].owner.get(), instance(99));
    let of = |outcomes: &[Outcome], number: u32| replace_of(outcomes, number);
    let mut refused = false;
    for _ in 0..400 {
        let (_, outcomes) = cell.tick();
        refused = of(&outcomes, 2).map(|step| step.verdict) == Some(MISMATCH);
        if refused {
            break;
        }
    }
    assert!(refused, "shard 2's fence is refused");
    let beside_a_create = created_beside(&mut cell, &before);
    assert_eq!(beside_a_create, Some(MISMATCH));
}

/// Empties the listing of shard 2's displaced volume, loses shard 1's volume under a released receipt, and returns
/// the verdict of shard 2's `Replace` step on the tick whose one write and one call shard 1's create takes. That
/// tick stands short of the bound of shard 2's loss stage and sights no instance, so shard 2's step runs there
/// by `ZoneLoop::free` alone.
fn created_beside(cell: &mut Cell, before: &[ShardRecord; 2]) -> Option<Verdict> {
    use super::super::observe::error;
    for listed in cell.fixture.world.next_listing(before[1].active).unwrap() {
        let attached = InstanceId::new(&listed).unwrap();
        cell.fixture.world.detach(before[1].active, attached);
    }
    let held = crate::failover::sim::layout();
    super::open_with(cell, &before[0], held, true);
    cell.fixture.world.volume(before[0].active, error());
    let staged = cell
        .zone
        .stage_from(shard(2))
        .expect("shard 2's loss stage");
    let limit = staged + cell.bounds.fence_us();
    for _ in 0..400 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        let first = replace_of(&outcomes, 1);
        if first.is_some_and(|first| matches!(first.replaced, Some(Replaced::Created(_)))) {
            assert!(
                at < limit,
                "the create at {at} stands behind the stage's bound {limit}"
            );
            return replace_of(&outcomes, 2).map(|second| second.verdict);
        }
    }
    None
}

/// An ended entry of `third` that binds no instance, as a record of the older form holds it.
fn unbound_ended(cell: &Cell, lost: &Lost, third: Host) {
    plant_record(cell, lost.active, |held| {
        let seq = (held.push(EventKind::Attach, third, crate::failover::records::ERA)).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().kind = EventKind::Ended;
    });
}

/// BIND-STATED at the loss fence's witness, by what the flip does with the row. The mark writes a looked-up
/// instance into its host's live attach alone, so the witness refuses `RowMismatch` for the contradicted row of
/// the owner's live entry. For the contradicted row of an ended entry it gives the witness, which binds no
/// instance for that row and names the row's instance as contradicted. The flip refuses the first witness
/// `RowMismatch` over two settled empty listings and writes nothing. A witness that refuses for every
/// contradicted row refuses the second form, and one that reads no report binds the row in both.
#[test]
fn a_displacement_refuses_a_contradicted_row_of_a_live_attach_and_binds_no_other_contradicted_row()
{
    let (mut cell, lost) = lost_zone();
    let third = unrecorded_hosts(&cell, lost.active)[0];
    unbound_ended(&cell, &lost, third);
    rebind(&cell, lost.owner, None);
    named(&mut cell);
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let (target, spare) = (Target::of(&record), record.spare.unwrap());
    let gate = StandbyGate::qualified();
    let mut peer = Reconciler::new(reconciler_client(cell.store()));
    let (own, theirs, stray) = (
        instance(lost.owner.get()),
        instance(third.get()),
        instance(99),
    );
    let row = |host: Host, instance: InstanceId| Peer { host, instance };
    let standby = lost.standby.expect("a named standby");
    let rows = [
        row(lost.owner, own),
        row(third, theirs),
        row(standby, instance(standby.get())),
    ];
    let mut read = |stated: &[Peer]| {
        let witness = peer.displacement(&gate, shard(1), target, spare, &rows, stated);
        let bound = |witness: &Displacement, id: InstanceId| witness.bound(id.as_str()).is_some();
        witness.map(|witness| {
            let ended = (
                bound(&witness, theirs),
                witness.contradicted(theirs.as_str()),
            );
            (bound(&witness, own), ended)
        })
    };
    assert_eq!(read(&[]), Ok((true, (true, false))));
    assert_eq!(read(&[row(standby, stray)]), Ok((true, (true, false))));
    assert_eq!(read(&[row(third, stray)]), Ok((true, (false, true))));
    let contradicting = [row(lost.owner, stray)];
    assert_eq!(read(&contradicting), Err(ReconcileError::RowMismatch));
    let witnessed = peer.witness(&gate, shard(1), target, spare, &rows, &contradicting);
    let witness = witnessed.unwrap();
    let listings = witness.emptied([SETTLE_US, 2 * SETTLE_US]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    let before = record_of(&cell, lost.active);
    assert_eq!(peer.flip_to(&gate, fence), Err(ReconcileError::RowMismatch));
    assert_eq!(record_of(&cell, lost.active), before);
    assert!(!flipped(&cell, &lost));
}

/// BIND-STATED at the loss fence, by what the fence does with the row. A report contradicts the row of an ended
/// entry that binds no instance. While the displaced volume's listing shows the row's instance, each tick reads
/// `Alarm(RowMismatch)` and sends no detach. While it shows the instance that the report states, which no entry
/// and no row accounts for, each tick reads `Alarm(Foreign)` and sends no detach. Once both have left the
/// listing, the fence detaches the instances that the record binds, the flip commits under the standing report
/// and the mark leaves the ended entry as it stands. A fence that refuses for every contradicted row never flips here, and one that takes the
/// row detaches its instance.
#[test]
fn the_loss_fence_refuses_a_contradicted_row_that_its_listing_shows_and_passes_one_that_no_listing_shows()
 {
    let (mut cell, lost) = lost_zone();
    let third = unrecorded_hosts(&cell, lost.active)[0];
    unbound_ended(&cell, &lost, third);
    let theirs = instance(third.get());
    cell.fixture.stated.insert(third.get(), instance(99));
    named(&mut cell);
    cell.fixture.world.attach(lost.active, theirs);
    for _ in 0..10 {
        let held = turn(&mut cell);
        assert_eq!(verdict(&held), Some(MISMATCH), "at {}", held.at);
        assert_eq!(held.detaches, [], "at {}", held.at);
    }
    assert!(!flipped(&cell, &lost));
    cell.fixture.world.detach(lost.active, theirs);
    cell.fixture.world.attach(lost.active, instance(99));
    for _ in 0..10 {
        let held = turn(&mut cell);
        let foreign = Some(Verdict::Alarm(Reason::Foreign));
        assert_eq!(verdict(&held), foreign, "at {}", held.at);
        assert_eq!(held.detaches, [], "at {}", held.at);
    }
    assert!(!flipped(&cell, &lost));
    cell.fixture.world.detach(lost.active, instance(99));
    let turns = turns_to_flip(&mut cell, &lost);
    let mut detached = turns.iter().flat_map(|turn| &turn.detaches);
    assert!(detached.all(|sent| *sent != (lost.active, theirs)));
    let ended = own_events(&record_of(&cell, lost.active), third);
    assert_eq!(ended, [(EventKind::Ended, None)]);
}

/// SHARD-BARRIER beside a statement. An ended entry binds no instance, and its host's report states another
/// instance than its row. Two empty listings let the flip reach its shard commit, which is parked. The stated
/// instance is then listed on the displaced volume: the step writes the barrier, alarms `Foreign` and sends no
/// detach, and the parked commit fails its condition. A step that bars only for an instance of its witness
/// leaves the parked flip to commit beside the listed instance.
#[test]
fn a_relisting_by_the_instance_that_a_displaced_host_states_bars_a_parked_flip() {
    relisting_by_a_stated_instance(false, false);
}

#[test]
fn a_relisting_by_the_instance_that_a_host_states_against_its_entry_s_binding_bars_a_parked_flip() {
    relisting_by_a_stated_instance(true, false);
}

#[test]
fn a_relisting_by_the_instance_that_a_silent_displaced_host_last_stated_bars_a_parked_flip() {
    relisting_by_a_stated_instance(true, true);
}

fn relisting_by_a_stated_instance(bound: bool, silent: bool) {
    let (mut cell, lost) = lost_zone();
    let third = unrecorded_hosts(&cell, lost.active)[0];
    unbound_ended(&cell, &lost, third);
    let bound = bound.then(|| instance(third.get()));
    plant_record(&cell, lost.active, |held| {
        let ended = held.events.iter_mut().find(|entry| entry.host == third);
        ended.unwrap().instance = bound;
    });
    let stated = instance(99);
    cell.fixture.stated.insert(third.get(), stated);
    named(&mut cell);
    if silent {
        cell.silent.push(third.get());
    }
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    let mut aged = None;
    while cell.now_us < kept + SETTLE_US {
        let (survey, _) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        let seen = view.hosts.iter().find(|seen| seen.entry.host == third);
        aged = seen.map(|seen| (seen.stated, seen.last_stated));
    }
    if silent {
        assert_eq!(
            aged,
            Some((None, Some(stated))),
            "the third host's statement aged out of the fresh window ahead of the park"
        );
    }
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    assert_eq!(cell.store().0.borrow().parked().len(), 1);
    cell.fixture.world.attach(lost.active, stated);
    let barred = turn(&mut cell);
    assert_eq!(verdict(&barred), Some(Verdict::Alarm(Reason::Foreign)));
    assert_eq!(barred.detaches, []);
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked flip commits behind the stated instance's relisting"
    );
    assert!(!flipped(&cell, &lost));
    let equal = five_equal_ticks_write_nothing(&mut cell, "the statement of a displaced host");
    assert_eq!(equal, [Some(Verdict::Alarm(Reason::Foreign)); 5]);
    let stood = commits(&cell);
    cell.now_us += SETTLE_US;
    let late = turn(&mut cell);
    assert_eq!(late.detaches, []);
    assert_eq!(
        commits(&cell),
        stood.map(|count| count + 1),
        "a survey that stands a settle period behind the last one writes the barrier again"
    );
}

#[test]
fn a_statement_by_a_host_that_left_a_detach_marker_alone_writes_no_barrier() {
    let (mut cell, lost) = lost_zone();
    let third = unrecorded_hosts(&cell, lost.active)[0];
    plant_record(&cell, lost.active, |held| {
        let marker = held.push(EventKind::Detach, third, crate::failover::records::ERA);
        marker.expect("the record takes one more event");
    });
    assert_eq!(
        own_events(&record_of(&cell, lost.active), third),
        [(EventKind::Detach, None)]
    );
    let stated = instance(99);
    cell.fixture.stated.insert(third.get(), stated);
    named(&mut cell);
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_kept(shard(1)).is_some() {
            break;
        }
        turn(&mut cell);
    }
    assert!(cell.zone.fence_kept(shard(1)).is_some());
    cell.fixture.world.attach(lost.active, stated);
    let before = shard_commits(&cell);
    for tick in 0..4 {
        let read = turn(&mut cell);
        assert_eq!(
            verdict(&read),
            Some(Verdict::Alarm(Reason::Foreign)),
            "tick {tick}"
        );
        assert_eq!(read.detaches, [], "tick {tick}");
    }
    assert_eq!(
        shard_commits(&cell),
        before,
        "the instance that a host with a detach marker alone states is no entry's: no write-back"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_relisting_that_a_displaced_host_first_states_beside_a_failed_records_read_bars_a_parked_flip()
{
    let (mut cell, lost) = lost_zone();
    rebind(&cell, lost.owner, None);
    named(&mut cell);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        turn(&mut cell);
    }
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    assert_eq!(cell.store().0.borrow().parked().len(), 1);
    let stated = instance(99);
    cell.fixture.world.attach(lost.active, stated);
    cell.fixture.stated.insert(lost.owner.get(), stated);
    let spare = cell.shard(1).spare.unwrap();
    cell.faults.borrow_mut().unread = Some(Key::Volume(spare.0));
    let unread = turn(&mut cell);
    assert_eq!(
        verdict(&unread),
        None,
        "the plan holds no step for the shard"
    );
    assert_eq!(unread.detaches, []);
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "the parked flip commits beside the instance that the owner states"
    );
    assert!(!flipped(&cell, &lost));
}

/// ONE-ATTEMPT beside BIND-STATED at the attaching host, at `writes_per_tick = 1` and `calls_per_tick = 1`: on
/// the tick whose one write and one call shard 1's create takes, shard 2's `Replace` step, whose named spare's
/// attaching host a report disowns, still reads `Alarm(RowMismatch)`. A loop that holds that step to the tick's
/// budgets reads `Wait(Budget)` there and reads no listing of the displaced volume.
#[test]
fn a_flip_refused_for_its_attaching_host_keeps_its_alarm_on_a_tick_whose_budgets_are_spent() {
    use super::super::observe::error;
    let mut config = super::super::config::config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    assert!(cell.designated());
    let before = [cell.shard(1), cell.shard(2)];
    let held = crate::failover::sim::layout();
    super::open_with(&mut cell, &before[1], held, true);
    cell.fixture.world.volume(before[1].active, error());
    cell.run_until(400, |cell| cell.shard(2).spare.is_some());
    let attaching = cell.shard(2).spare.expect("shard 2's named spare").1;
    (cell.fixture.stated).insert(attaching.get(), instance(99));
    let of = |outcomes: &[Outcome], number: u32| replace_of(outcomes, number);
    let mut refused = false;
    for _ in 0..400 {
        let (_, outcomes) = cell.tick();
        refused = of(&outcomes, 2).map(|step| step.verdict) == Some(MISMATCH);
        if refused {
            break;
        }
    }
    assert!(refused, "shard 2's flip is refused");
    let beside_a_create = created_beside(&mut cell, &before);
    assert_eq!(beside_a_create, Some(MISMATCH));
    assert_eq!(cell.shard(2).generation, before[1].generation);
}

#[test]
fn a_designation_inside_the_flip_s_step_keeps_the_designated_host_s_entry_live() {
    let third = host(3);
    let (mut cell, lost) = flip_tick_beside(third);
    assert_eq!(
        own_events(&record_of(&cell, lost.active), third),
        [(EventKind::Attach, Some(instance(3)))]
    );
    let spare = cell.shard(1).spare.unwrap().0;
    let store = cell.store().clone();
    let designate: Box<dyn FnOnce()> = Box::new(move || {
        let mut client = super::super::actuate::owner(&store);
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        client
            .designate(&read, Target::of(read.value()), third)
            .unwrap();
    });
    *cell.after.borrow_mut() = Some((Key::Volume(spare), designate));
    let refused = turn(&mut cell);
    assert!(cell.after.borrow().is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost), "{:?}", verdict(&refused));
    assert_eq!(cell.shard(1).standby, Some(third));
    let own = own_events(&record_of(&cell, lost.active), third);
    assert_eq!(
        own,
        [(EventKind::Attach, Some(instance(3)))],
        "the mark keeps the entry of the standby the displaced write's read names"
    );
}

fn flip_tick_beside_enrolled(third: Host) -> (Cell, Lost) {
    use crate::failover::records::{ERA, RecordedPair};
    let (mut cell, lost) = lost_zone();
    super::super::actuate::plant_record(&cell, lost.active, |held| {
        let seq = held.push(EventKind::Attach, third, ERA).unwrap();
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = Some(instance(third.get()));
        let pair = crate::failover::evidence::Pair {
            key: held.attach_key(third).unwrap(),
            ..crate::failover::evidence_tests::pair(0x33, 3, 3)
        };
        held.pairs.push(RecordedPair {
            host: third,
            attach: seq,
            pair,
            limits: None,
        });
    });
    named(&mut cell);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        turn(&mut cell);
    }
    (cell, lost)
}

#[test]
fn a_designation_behind_the_flip_s_last_shard_read_keeps_the_enrolled_host_s_entry_live() {
    let third = host(3);
    let (mut cell, lost) = flip_tick_beside_enrolled(third);
    assert!(record_of(&cell, lost.active).enrolled(third).is_some());
    let store = cell.store().clone();
    let designate: Box<dyn FnOnce()> = Box::new(move || {
        let mut client = super::super::actuate::owner(&store);
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        client
            .designate(&read, Target::of(read.value()), third)
            .unwrap();
    });
    *cell.hook.borrow_mut() = Some((Key::Volume(lost.active), designate));
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost), "{:?}", verdict(&refused));
    assert_eq!(cell.shard(1).standby, Some(third));
    assert_eq!(
        own_events(&record_of(&cell, lost.active), third),
        [(EventKind::Attach, Some(instance(3)))],
        "the mark keeps the entry of the host the late designation names"
    );
}

#[test]
fn a_shard_write_behind_the_spare_s_write_leaves_the_displaced_record_unwritten() {
    let third = host(3);
    let (mut cell, lost) = flip_tick_beside(third);
    let before = record_of(&cell, lost.active);
    let spare = cell.shard(1).spare.unwrap().0;
    let moved = written_back(cell.store().clone(), Key::Shard(shard(1)));
    *cell.after.borrow_mut() = Some((Key::Volume(spare), moved));
    let refused = turn(&mut cell);
    assert!(cell.after.borrow().is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost), "{:?}", verdict(&refused));
    assert_eq!(
        record_of(&cell, lost.active),
        before,
        "the refused flip writes no displaced record"
    );
    assert_eq!(
        own_events(&record_of(&cell, lost.active), third),
        [(EventKind::Attach, Some(instance(3)))]
    );
}

#[test]
fn the_barrier_ends_the_standby_s_entry_with_its_looked_up_instance_and_the_flip_leaves_it_so() {
    let (mut cell, lost) = lost_zone();
    let standby = lost.standby.expect("the lost zone names a standby");
    super::super::actuate::plant_record(&cell, lost.active, |held| {
        let seq = held.live(standby).expect("the standby's live attach");
        let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = None;
    });
    named(&mut cell);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        turn(&mut cell);
    }
    let kept = kept.expect("the fence keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        turn(&mut cell);
    }
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    let bound = instance(standby.get());
    assert_eq!(
        own_events(&record_of(&cell, lost.active), standby),
        [(EventKind::Ended, Some(bound))],
        "the barrier ended the entry with the instance its detach names"
    );
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    turn(&mut cell);
    let retired = record_of(&cell, lost.active);
    assert_eq!(retired.state, VolumeState::Retired);
    assert_eq!(
        own_events(&retired, standby),
        [(EventKind::Ended, Some(bound))],
        "the flip and the retirement keep the ended entry"
    );
}

/// Runs the named standby's `Takeover::run` of shard 1 over the store, with a reservation table that holds the
/// owner's registration and the standby's.
fn standby_takeover(
    cell: &Cell,
    lost: &Lost,
) -> Result<crate::failover::restart::Restarted, crate::failover::takeover::Refused> {
    use super::super::takeover_detach::{Table, local_of, take_over};
    let registrant = crate::failover::fresh::tests::registrant;
    let standby = lost.standby.expect("the lost zone names a standby");
    let held = record_of(cell, lost.active);
    let (owner_pair, standby_pair) = (
        held.enrolled(lost.owner).expect("the owner's pair"),
        held.enrolled(standby).expect("the standby's pair"),
    );
    let table = RefCell::new(Table {
        entries: vec![
            registrant(owner_pair, 1, true),
            registrant(standby_pair, 2, false),
        ],
        rtype: 2,
    });
    let local = local_of(standby, lost.active, standby_pair);
    take_over(cell, &table, (standby, standby_pair), &local)
}

#[test]
fn a_takeover_behind_a_refused_flip_finds_the_owner_s_entry_live_and_refuses_unfenced() {
    use crate::failover::takeover::Check;
    let (mut cell, lost) = flip_tick_beside_a_live_standby();
    let barrier = written_back(cell.store().clone(), Key::Shard(shard(1)));
    *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), barrier));
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert!(!flipped(&cell, &lost), "{:?}", verdict(&refused));
    let owner = instance(lost.owner.get());
    assert_eq!(
        own_events(&record_of(&cell, lost.active), lost.owner),
        [(EventKind::Attach, Some(owner))],
        "the refused flip leaves the owner's entry live"
    );
    let takeover = standby_takeover(&cell, &lost).map(drop);
    assert_eq!(
        takeover.map_err(|refused| refused.check),
        Err(Check::Unfenced)
    );
    assert_eq!(cell.shard(1).owner, lost.owner);
}

#[test]
fn a_takeover_between_a_parked_flip_commit_and_the_retirement_refuses_stale() {
    use crate::failover::takeover::Check;
    let (mut cell, lost) = flip_tick_beside_a_live_standby();
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    cell.fixture
        .world
        .attach(lost.active, instance(lost.owner.get()));
    let released = cell.store().release();
    assert!(
        matches!(released[..], [Written::Committed(_)]),
        "{released:?}"
    );
    assert!(flipped(&cell, &lost));
    let owner = instance(lost.owner.get());
    assert_eq!(
        own_events(&record_of(&cell, lost.active), lost.owner),
        [(EventKind::Attach, Some(owner))],
        "the owner's entry stands live on the displaced record until the retirement"
    );
    let takeover = standby_takeover(&cell, &lost).map(drop);
    assert_eq!(takeover.map_err(|refused| refused.check), Err(Check::Stale));
    turn(&mut cell);
    flipped_once(&cell, &lost);
    assert_eq!(
        own_events(&record_of(&cell, lost.active), lost.owner),
        [(EventKind::Ended, Some(owner))],
        "the retirement ends the owner's entry"
    );
}

/// The helper returns the second loop's detach tick for the relisted owner, the shard's flip tick, and the second
/// loop's `Replace` verdicts from the ticks after the detach. Each tick the second loop surveys and actuates ahead
/// of `cell`'s loop. On each tick after the detach, only the second loop sees the listing selected by `ahead`: the
/// displaced volume in use, the spare in `warning`, or a spare whose attachment listing fails. `cell`'s loop lists
/// the displaced volume in `error` and the spare in its condition from the start of the tick.
fn flip_behind_a_peer_s_detach(ahead: Option<Ahead>) -> (u64, u64, Vec<(bool, Verdict)>) {
    flip_behind_a_peer_s_detach_by(ahead, false)
}

const SKEW_US: u64 = 40 * S;

fn flip_behind_a_peer_s_detach_by(
    ahead: Option<Ahead>,
    skew: bool,
) -> (u64, u64, Vec<(bool, Verdict)>) {
    use super::super::actuate::{After, Faults, Hook};
    use super::super::observe::error;
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let owner = instance(lost.owner.get());
    let mut relisted = false;
    let mut detached = None;
    let mut behind = Vec::new();
    for _ in 0..FLIP_TICKS {
        if flipped(&cell, &lost) {
            break;
        }
        if !relisted && cell.zone.fence_kept(shard(1)).is_some() {
            cell.fixture.world.attach(lost.active, owner);
            relisted = true;
        }
        let spare = cell.shard(1).spare.map(|(spare, _)| spare);
        let world = &mut cell.fixture.world;
        let stood = spare.and_then(|spare| {
            let listed = world.volumes.iter().find(|listed| listed.volume == spare);
            listed.map(|listed| (spare, listed.condition))
        });
        match (ahead.filter(|_| detached.is_some()), stood) {
            (Some(Ahead::Unconfirmed), _) => world.volume(lost.active, in_use()),
            (Some(Ahead::Unhealthy), Some((spare, _))) => world.volume(spare, super::warning()),
            (Some(Ahead::Unlisted), Some((spare, _))) => {
                world.faults.unlisted.insert(spare);
            }
            _ => {}
        }
        let from = world.events().len();
        let directory = Ok(cell.fixture.directory());
        let clock = cell.now_us - if skew { SKEW_US } else { 0 };
        let theirs = second.survey(directory, &mut cell.fixture.world, clock);
        let world = &mut cell.fixture.world;
        let outcomes = second.actuate(&gate, &theirs, clock, world).unwrap();
        world.volume(lost.active, error());
        if let Some((spare, condition)) = stood {
            world.volume(spare, condition);
            world.faults.unlisted.remove(&spare);
        }
        if detached.is_some() {
            let own = second.fence_from(shard(1)).map(|from| from + 3 * SETTLE_US);
            let past = clock >= own.unwrap_or_else(|| stage_limit(&second));
            behind.extend(replace_of(&outcomes, 1).map(|step| (past, step.verdict)));
        }
        let sent = world.events()[from..].contains(&Event::Detach(lost.active, owner));
        if relisted && sent && detached.is_none() {
            detached = Some(cell.now_us);
        }
        turn(&mut cell);
    }
    let detached = detached.expect("the second loop detaches the relisted owner");
    assert!(flipped(&cell, &lost), "no flip within {FLIP_TICKS} ticks");
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    (detached, cell.now_us - TICK_US, behind)
}

/// On each tick after the detach, only the second loop sees the listing selected by `ahead`.
#[test]
fn a_second_loop_that_waits_ahead_of_its_fence_behind_its_detach_holds_the_flip_a_tick_and_two_settle_periods_behind_it()
 {
    let bound = |detached: u64| detached + 2 * TICK_US + 2 * SETTLE_US;
    let (detached, flip_at, _) = flip_behind_a_peer_s_detach(None);
    assert!(
        flip_at >= bound(detached),
        "the flip {} behind the second loop's detach",
        flip_at.saturating_sub(detached)
    );
    for ahead in [Ahead::Unconfirmed, Ahead::Unhealthy, Ahead::Unlisted] {
        let (detached, flip_at, behind) = flip_behind_a_peer_s_detach(Some(ahead));
        let fence = Verdict::Alarm(Reason::Fence);
        assert!(!behind.is_empty(), "{ahead:?}");
        let alarmed = |(_, verdict): &(bool, Verdict)| *verdict == fence;
        match ahead {
            Ahead::Unconfirmed => {
                assert!(behind.iter().any(|(past, _)| !past), "{behind:?}");
                let own = |(past, verdict): &(bool, Verdict)| match verdict {
                    Verdict::Wait(_) => !past,
                    Verdict::Alarm(_) => *verdict == fence,
                    Verdict::Advance => true,
                };
                assert!(behind.iter().all(own), "{behind:?}");
            }
            _ => assert!(behind.iter().all(alarmed), "{ahead:?}: {behind:?}"),
        }
        assert!(
            flip_at >= bound(detached),
            "{ahead:?}: the flip {} behind the second loop's detach",
            flip_at.saturating_sub(detached)
        );
    }
}

#[test]
fn a_peer_s_hold_latched_after_the_flip_s_last_receipt_read_refuses_the_flip_s_shard_commit() {
    use crate::failover::reconcile::OperatorRelease;
    let (mut cell, lost) = flip_tick();
    let request = super::receipt(&cell, 1).unwrap().request;
    let store = cell.store().clone();
    let latched: Box<dyn FnOnce()> = Box::new(move || {
        let client = Client::open(AsReconciler(store), MemLog::default()).unwrap();
        let mut peer = Reconciler::new(client);
        let held = peer.latch(&StandbyGate::qualified(), request).unwrap();
        assert!(held.value().held);
    });
    *cell.hook.borrow_mut() = Some((Key::Shard(shard(1)), latched));
    let before = shard_commits(&cell);
    let refused = turn(&mut cell);
    assert!(cell.hook.borrow().is_none(), "the hook ran");
    assert!(
        !flipped(&cell, &lost),
        "the flip commits behind a latched hold"
    );
    assert_ne!(verdict(&refused), Some(Verdict::Advance));
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the hold's write-back is the step's one shard commit"
    );
    assert!(super::receipt(&cell, 1).unwrap().held);
    for _ in 0..4 {
        let held = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "{}", held.at);
        assert_eq!(held.detaches, [], "{}", held.at);
    }
    let released = super::peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    turns_to_flip(&mut cell, &lost);
    flipped_once(&cell, &lost);
}

/// Releasing the parked flip commit after the second loop lists the displaced owner again yields
/// `Written::NotCommitted(Refusal::Condition)`.
#[test]
fn a_loop_waiting_ahead_of_the_fence_with_no_fence_writes_the_barrier_over_a_relisting_it_lists() {
    a_second_loop_with_no_fence_writes_the_barrier(Behind::Nothing);
}

#[test]
fn a_loop_with_no_fence_on_a_spent_tick_writes_the_barrier_over_a_relisting_it_lists() {
    a_second_loop_with_no_fence_writes_the_barrier(Behind::Spent);
}

#[test]
fn a_wait_whose_witness_a_hold_refuses_writes_the_shard_record_over_a_relisting_it_lists() {
    a_second_loop_with_no_fence_writes_the_barrier(Behind::Hold);
}

#[test]
fn a_loop_with_no_fence_that_reads_no_record_of_the_spare_writes_the_shard_record_over_a_relisting()
{
    a_second_loop_with_no_fence_writes_the_barrier(Behind::Unread);
}

#[test]
fn a_hold_beside_an_unread_record_whose_write_back_loses_to_a_parked_flip_is_lost_by_name() {
    a_second_loop_with_no_fence_writes_the_barrier(Behind::Lost);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    Nothing,
    Spent,
    Hold,
    Unread,
    /// The second loop reads no record of the spare, the receipt is held, and the parked flip commits ahead of the
    /// hold's write-back.
    Lost,
}

fn a_second_loop_with_no_fence_writes_the_barrier(behind: Behind) {
    use super::super::actuate::{After, Faults, Hook};
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let last = std::cell::Cell::new(Behind::Nothing);
    let spent_bounds = cell.bounds.clone().spent();
    let mut second_turn = |cell: &mut Cell| {
        if last.get() == Behind::Spent {
            second.bounds = spent_bounds.clone();
        }
        let spare = cell.shard(1).spare.map(|(spare, _)| spare);
        let world = &mut cell.fixture.world;
        let stood = spare.and_then(|spare| {
            let listed = world.volumes.iter().find(|listed| listed.volume == spare);
            listed.map(|listed| (spare, listed.condition))
        });
        if let Some((spare, _)) = stood {
            world.volume(spare, super::warning());
        }
        if matches!(last.get(), Behind::Unread | Behind::Lost) {
            quiet.borrow_mut().unread = spare.map(Key::Volume);
        }
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        if matches!(last.get(), Behind::Hold | Behind::Lost) {
            latch_hold(cell.store().clone())();
        }
        let world = &mut cell.fixture.world;
        let outcomes = second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        if let Some((spare, condition)) = stood {
            world.volume(spare, condition);
        }
        let fenced = second.fences.contains_key(&shard(1));
        (replace_of(&outcomes, 1).map(|step| step.verdict), fenced)
    };
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        second_turn(&mut cell);
        turn(&mut cell);
    }
    let kept = kept.expect("the first loop keeps a first listing");
    while cell.now_us < kept + SETTLE_US {
        second_turn(&mut cell);
        turn(&mut cell);
    }
    park(&cell, Key::Shard(shard(1)));
    let parked = turn(&mut cell);
    assert_eq!(verdict(&parked), Some(Verdict::Wait(Reason::Unknown)));
    assert!(!flipped(&cell, &lost), "the flip's commit stands parked");
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let before = shard_commits(&cell);
    last.set(behind);
    if behind == Behind::Lost {
        let released = Rc::new(RefCell::new(Vec::new()));
        let (seen, store) = (released.clone(), cell.store().clone());
        let lands: Box<dyn FnOnce()> = Box::new(move || seen.borrow_mut().extend(store.release()));
        *hook.borrow_mut() = Some((Key::Shard(shard(1)), lands));
        let (waited, _) = second_turn(&mut cell);
        assert!(matches!(released.borrow()[..], [Written::Committed(_)]));
        assert!(flipped(&cell, &lost) && super::receipt(&cell, 1).unwrap().held);
        let lost_hold = Some(Verdict::Alarm(Reason::Step(ReconcileError::HoldLost)));
        assert_eq!(waited, lost_hold);
        assert_ne!(second_turn(&mut cell).0, lost_hold, "stated once");
        return;
    }
    let (waited, fenced) = second_turn(&mut cell);
    let barred = shard_commits(&cell);
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "{behind:?}: the parked flip commit lands behind a relisting the second loop listed"
    );
    let expected = match behind {
        Behind::Spent => Some(Verdict::Wait(Reason::Budget)),
        Behind::Nothing | Behind::Hold => Some(Verdict::Alarm(Reason::Fence)),
        Behind::Unread | Behind::Lost => None,
    };
    assert_eq!(
        waited, expected,
        "{behind:?}: the first loop's fence mark raises Fence on the second loop's wait, and a survey that reads \
         no record of the spare plans no step"
    );
    assert!(!fenced, "the second loop's barrier starts no fence");
    assert_eq!(
        barred,
        before + 1,
        "the second loop writes the shard record back over the relisting"
    );
    assert!(!flipped(&cell, &lost));
    assert!(attached(&cell, lost.active).contains(&owner));
    if behind == Behind::Hold {
        return;
    }
    let first = commits(&cell);
    for _ in 0..5 {
        cell.now_us += TICK_US;
        second_turn(&mut cell);
    }
    assert_eq!(
        commits(&cell),
        first,
        "{behind:?}: five equal ticks behind the first barrier write the shard record and the receipt no more"
    );
    if behind != Behind::Unread {
        return;
    }
    let count = Rc::new(std::cell::Cell::new(0));
    count_reads(&quiet, Key::Volume(lost.active), count.clone());
    cell.now_us += TICK_US;
    second_turn(&mut cell);
    let listed = count.get();
    cell.fixture.world.detach(lost.active, owner);
    cell.now_us += TICK_US;
    second_turn(&mut cell);
    quiet.borrow_mut().before = None;
    assert_eq!(
        count.get() + 1,
        2 * listed,
        "a tick that lists no instance on the displaced volume reads that volume's record once less than a \
         tick that lists the owner's"
    );
    assert_eq!(commits(&cell), first);
}

#[test]
fn a_standing_barrier_is_written_again_inside_a_settle_time_and_refuses_a_flip_listed_clean_between_two_surveys()
 {
    assert_eq!(
        standing_barrier(Span::Ticks),
        (vec![SETTLE_US - 3 * TICK_US], false),
        "the second loop lists the same entries on each tick and writes one barrier more, inside the settle time \
         of its first, so the flip at the first version writes nothing"
    );
}

#[test]
fn a_barrier_s_span_is_judged_by_the_clock_at_the_decision_and_an_overrun_or_unread_clock_reuses_no_barrier()
 {
    for (what, later) in [("overrun", Some(331 * S)), ("unread", None)] {
        assert_eq!(
            standing_barrier(Span::Late(later)),
            (vec![SETTLE_US - 4 * TICK_US], false),
            "{what}: the survey lists the entries inside the span and the step decides behind it, so the loop \
             writes the barrier and the flip at the first version writes nothing"
        );
    }
}

#[test]
fn a_loop_whose_surveys_lie_more_than_three_ticks_apart_leaves_the_flip_between_them_to_commit() {
    assert_eq!(
        standing_barrier(Span::Gap),
        (Vec::new(), true),
        "the stated limit: the barrier stands inside its span on each survey, the next survey falls behind the \
         second clean listing, and the flip commits at the first version"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Span {
    /// The second loop surveys on each tick.
    Ticks,
    /// The second loop's last survey ahead of the second clean listing lies four ticks ahead of the span's end.
    Gap,
    /// The second loop's step at four ticks ahead of the settle time reads this on its clock behind its entry.
    Late(Option<u64>),
    /// The second loop holds a settle time five seconds above the zone's, surveys on each tick, and reads its
    /// clock six seconds behind its entry at each turn, the turn of the first barrier among them.
    Dated,
    /// The second loop decides five seconds into the tick of its first barrier and one second into each later
    /// tick, and its last survey lies the span behind the survey of the first barrier.
    Offset,
    /// The second loop holds `Dated`'s settle time and decides one second into the tick of its first barrier and nine
    /// seconds into each later tick.
    Slowed,
}

/// The times, behind the first barrier, of each later barrier that the second loop wrote, and whether the peer's
/// flip over two clean listings a settle time apart committed at the first barrier's version.
fn standing_barrier(span: Span) -> (Vec<u64>, bool) {
    use super::super::actuate::{After, Faults, Hook, Stalled};
    let (mut cell, lost) = lost_zone();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let bounds = match span {
        Span::Dated | Span::Slowed => {
            let mut config = cell.bounds.config().clone();
            config.detach_settle_us += 5 * S;
            config.validate().unwrap()
        }
        _ => cell.bounds.clone(),
    };
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &bounds);
    let gate = StandbyGate::qualified();
    let mut second_turn = |cell: &mut Cell, later: Option<Option<u64>>| {
        let spare = cell.shard(1).spare.map(|(spare, _)| spare);
        let world = &mut cell.fixture.world;
        let stood = spare.and_then(|spare| {
            let listed = world.volumes.iter().find(|listed| listed.volume == spare);
            listed.map(|listed| (spare, listed.condition))
        });
        if let Some((spare, _)) = stood {
            world.volume(spare, super::warning());
        }
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        let clock = Stalled::new(cell.now_us, later.unwrap_or(Some(cell.now_us)));
        second.actuate(&gate, &theirs, clock, world).unwrap();
        if let Some((spare, condition)) = stood {
            world.volume(spare, condition);
        }
    };
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1)).flatten();
        if kept.is_some() {
            break;
        }
        second_turn(&mut cell, None);
        turn(&mut cell);
    }
    kept.expect("the first loop keeps a first listing");
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let (barred_at, before) = (cell.now_us, shard_commits(&cell));
    let dated = |cell: &Cell, first: bool| match span {
        Span::Dated => Some(Some(cell.now_us + 6 * S)),
        Span::Offset if first => Some(Some(cell.now_us + 5 * S)),
        Span::Offset => Some(Some(cell.now_us + S)),
        Span::Slowed if first => Some(Some(cell.now_us + S)),
        Span::Slowed => Some(Some(cell.now_us + 9 * S)),
        _ => None,
    };
    let first = dated(&cell, true);
    second_turn(&mut cell, first);
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the second loop's first barrier"
    );
    cell.fixture.world.detach(lost.active, owner);
    let record: ShardRecord = stored(cell.store(), Key::Shard(shard(1)));
    let mut peer = Reconciler::new(reconciler_client(cell.store()));
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer
        .displacement(&gate, shard(1), target, named, &[], &[])
        .expect("a witness at the version that the first barrier left");
    let listed = cell.now_us;
    cell.fixture.world.attach(lost.active, owner);
    cell.now_us += TICK_US;
    let last = match span {
        Span::Ticks | Span::Dated | Span::Slowed => listed + SETTLE_US,
        Span::Gap | Span::Late(_) => listed + SETTLE_US - 3 * TICK_US,
        Span::Offset => listed + SETTLE_US - 2 * TICK_US,
    };
    let mut written = Vec::new();
    while cell.now_us < last {
        let commits = shard_commits(&cell);
        let at = cell.now_us - barred_at;
        let later = match span {
            Span::Dated | Span::Offset | Span::Slowed => dated(&cell, false),
            Span::Late(later) if at == SETTLE_US - 4 * TICK_US => {
                Some(later.map(|us| barred_at + us))
            }
            _ => None,
        };
        second_turn(&mut cell, later);
        if shard_commits(&cell) > commits {
            written.push(at);
        }
        cell.now_us += TICK_US;
    }
    cell.now_us = listed + SETTLE_US + TICK_US / 2;
    cell.fixture.world.detach(lost.active, owner);
    let commits = shard_commits(&cell);
    let listings = witness.emptied([listed, cell.now_us]);
    let timing = Settle {
        requested: 0,
        settle: SETTLE_US,
    };
    let fence = Fence {
        witness: &witness,
        listings: &listings,
        timing,
    };
    let flip = peer.flip_to(&gate, fence);
    let committed = matches!(flip, Ok(Flip::Flipped(_)));
    if !committed {
        assert_eq!(flip, Err(ReconcileError::Conflict));
        assert_eq!(
            shard_commits(&cell),
            commits,
            "the refused flip writes nothing"
        );
        assert!(!flipped(&cell, &lost));
    }
    (written, committed)
}

#[test]
fn a_held_receipt_whose_barrier_never_landed_takes_the_barrier_once_from_a_loop_that_reads_no_record_of_the_spare()
 {
    use super::super::actuate::{After, Faults, Hook};
    let (mut cell, lost) = flip_tick();
    parked_shard_write(cell.store().clone());
    let mut other = reconciler_client(cell.store());
    let key = Key::Replacement(shard(1));
    let read = other.read::<crate::failover::loss::Receipt>(key).unwrap();
    let held = crate::failover::loss::Receipt {
        held: true,
        ..read.value().clone()
    };
    other.replace(&read, held).unwrap();
    let quiet = Faults::default();
    let (hook, after) = (Hook::default(), After::default());
    let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
    let gate = StandbyGate::qualified();
    let spare = cell.shard(1).spare.map(|(spare, _)| spare);
    let before = shard_commits(&cell);
    let mut steps = Vec::new();
    for tick in 0..3 {
        quiet.borrow_mut().unread = spare.map(Key::Volume);
        let directory = Ok(cell.fixture.directory());
        let theirs = second.survey(directory, &mut cell.fixture.world, cell.now_us);
        let world = &mut cell.fixture.world;
        let outcomes = second.actuate(&gate, &theirs, cell.now_us, world).unwrap();
        steps.push(replace_of(&outcomes, 1).map(|step| step.verdict));
        if tick == 0 {
            assert_eq!(
                cell.store().release(),
                [Written::NotCommitted(Refusal::Condition)],
                "a shard write parked ahead of the hold commits behind the new loop's first tick"
            );
        }
        cell.now_us += TICK_US;
    }
    assert_eq!(
        steps, [None; 3],
        "a survey that reads no record of the spare plans no step"
    );
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the new loop writes the hold's barrier once"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_flip_that_a_peer_committed_takes_no_write_back_from_a_loop_that_reads_no_record_of_the_new_volume()
 {
    let (mut cell, lost) = flip_tick();
    let flip = looked_up_flip(&cell);
    assert!(matches!(flip, Ok(Flip::Flipped(_))), "{flip:?}");
    let flipped = cell.shard(1);
    assert_ne!(flipped.active, lost.active);
    let stated = instance(99);
    cell.fixture.stated.insert(lost.owner.get(), stated);
    cell.fixture.world.attach(lost.active, stated);
    cell.faults.borrow_mut().unread = Some(Key::Volume(flipped.active));
    let before = shard_commits(&cell);
    for tick in 0..4 {
        let unread = turn(&mut cell);
        assert_eq!(verdict(&unread), None, "tick {tick}: no step for the shard");
    }
    assert_eq!(
        shard_commits(&cell),
        before,
        "the shard record names another active volume than the kept witness: no write-back"
    );
    assert_eq!(cell.shard(1), flipped);
}

#[test]
fn a_held_receipt_whose_barrier_never_landed_takes_the_barrier_once_from_the_loop() {
    let (mut cell, lost) = flip_tick();
    parked_shard_write(cell.store().clone());
    let mut other = reconciler_client(cell.store());
    let key = Key::Replacement(shard(1));
    let read = other.read::<crate::failover::loss::Receipt>(key).unwrap();
    let held = crate::failover::loss::Receipt {
        held: true,
        ..read.value().clone()
    };
    other.replace(&read, held).unwrap();
    let before = shard_commits(&cell);
    let waited = turn(&mut cell);
    assert_eq!(
        verdict(&waited),
        None,
        "the plan gives a held receipt no step"
    );
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the loop writes the hold's barrier"
    );
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "a shard write parked ahead of the hold commits behind it"
    );
    turn(&mut cell);
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the loop writes the barrier once"
    );
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_second_loop_behind_its_own_detach_reads_a_mark_of_another_clock_as_kept_evidence() {
    let (detached, flip_at, behind) =
        flip_behind_a_peer_s_detach_by(Some(Ahead::Unconfirmed), true);
    let fence = Verdict::Alarm(Reason::Fence);
    assert!(behind.iter().any(|(past, _)| !past), "{behind:?}");
    assert!(!behind.contains(&(false, fence)), "{behind:?}");
    assert!(flip_at >= detached + 2 * TICK_US + 2 * SETTLE_US);
}

fn unbound_peer_in_another_zone(unconfirmed: bool) -> (Cell, Host) {
    use super::super::observe::unvalued;
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let third = unrecorded_hosts(&cell, lost.active)[0];
    plant_record(&cell, lost.active, |held| {
        let era = held.events[0].era;
        held.push(EventKind::Attach, third, era).unwrap();
    });
    let world = &mut cell.fixture.world;
    world.attach(lost.active, instance(third.get()));
    let mut listing = super::super::directory::listing(cell.fixture.hosts, cell.fixture.shards);
    let row = (listing.hosts.iter_mut()).find(|entry| entry.host == third);
    row.unwrap().placement.zone = crate::failover::standbys::Zone(2);
    cell.fixture.listing = Some(listing);
    if unconfirmed {
        cell.fixture.world.volume(lost.active, unvalued());
    }
    cell.restart();
    (cell, third)
}

#[test]
fn each_maker_of_the_loss_fence_binds_an_unbound_entry_by_its_host_s_row_in_another_zone() {
    for restaged in [false, true] {
        let (mut cell, third) = unbound_peer_in_another_zone(restaged);
        let mut made = None;
        for _ in 0..12 {
            let step = verdict(&turn(&mut cell));
            made = cell
                .zone
                .fence_witness(shard(1), None)
                .map(|witness| (step, witness));
            if made.is_some() {
                break;
            }
        }
        let (step, witness) = made.unwrap_or_else(|| panic!("restaged {restaged}: no fence"));
        let waits = Some(Verdict::Wait(Reason::Unconfirmed));
        assert_eq!(step == waits, restaged, "{step:?}");
        let listed = instance(third.get());
        assert!(
            witness.bound(listed.as_str()).is_some(),
            "restaged {restaged}: the witness binds no instance of {third:?}"
        );
    }
}

#[test]
fn a_sighting_of_an_unbound_entry_s_instance_beside_unread_records_writes_the_barrier_for_each_maker()
 {
    for restaged in [false, true] {
        let (mut cell, third) = unbound_peer_in_another_zone(restaged);
        for _ in 0..12 {
            if cell.zone.fence_witness(shard(1), None).is_some() {
                break;
            }
            turn(&mut cell);
        }
        let kept = cell.zone.fence_witness(shard(1), None);
        assert!(kept.is_some(), "restaged {restaged}: no fence");
        let listed = instance(third.get()).as_str().to_owned();
        let active = cell.shard(1).active;
        let mut rows = cell.fixture.world.volumes.iter_mut();
        let row = rows.find(|row| row.volume == active).unwrap();
        row.attachments = vec![listed];
        parked_shard_write(cell.store().clone());
        let spare = cell.shard(1).spare.unwrap();
        cell.faults.borrow_mut().unread = Some(Key::Volume(spare.0));
        let before = shard_commits(&cell);
        let unread = turn(&mut cell);
        assert_eq!(verdict(&unread), None, "restaged {restaged}");
        let written = shard_commits(&cell) - before;
        let released = cell.store().release();
        assert_eq!(
            (written, released),
            (1, vec![Written::NotCommitted(Refusal::Condition)]),
            "restaged {restaged}: the barrier commits the shard record and the parked write refuses"
        );
    }
}

/// The fence's witness predates the directory row of a host whose live entry binds no instance. Behind that row a
/// peer parks a flip, and the host's instance lists again beside a failed read of the spare's record. The kept
/// witness binds no such instance, so the loop reads the witness again and writes the barrier: the parked flip loses
/// its condition. A pass that returns on the kept witness leaves it to commit.
#[test]
fn a_relisting_that_only_a_later_directory_row_binds_bars_a_parked_flip_beside_unread_records() {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let third = unrecorded_hosts(&cell, lost.active)[0];
    plant_record(&cell, lost.active, |held| {
        let era = held.events[0].era;
        held.push(EventKind::Attach, third, era).unwrap();
    });
    let whole = super::super::directory::listing(cell.fixture.hosts, cell.fixture.shards);
    let mut without = whole.clone();
    without.hosts.retain(|entry| entry.host != third);
    cell.fixture.listing = Some(without.clone());
    cell.silent.push(third.get());
    cell.restart();
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_kept(shard(1)).is_some() {
            break;
        }
        turn(&mut cell);
    }
    let listed = instance(third.get());
    let kept = cell.zone.fence_witness(shard(1), None);
    let kept = kept.expect("the fence keeps its witness");
    assert!(kept.bound(listed.as_str()).is_none());
    let mut whole = whole;
    whole.version = without.version + 1;
    cell.fixture.listing = Some(whole);
    parked_shard_write(cell.store().clone());
    cell.fixture.world.attach(lost.active, listed);
    let spare = cell.shard(1).spare.unwrap();
    cell.faults.borrow_mut().unread = Some(Key::Volume(spare.0));
    let before = shard_commits(&cell);
    let unread = turn(&mut cell);
    assert_eq!(verdict(&unread), None);
    let written = shard_commits(&cell) - before;
    assert_eq!(
        (written, cell.store().release()),
        (1, vec![Written::NotCommitted(Refusal::Condition)])
    );
    assert!(!flipped(&cell, &lost));
}

#[path = "replace_order.rs"]
mod order;

/// The span counts from the reading that the loop took ahead of the barrier's write. A loop that decides six
/// seconds into each tick under a span of 275 s writes its second barrier at 280 s, 274 s behind the first
/// write's reading. Dated by its survey, the first barrier reads 276 s old at the decision of 270 s and is
/// written again one tick early.
#[test]
fn a_barrier_is_dated_by_the_reading_ahead_of_its_write() {
    assert_eq!(
        standing_barrier(Span::Dated),
        (vec![SETTLE_US - 2 * TICK_US], false)
    );
}

/// The first barrier is dated by a reading five seconds behind its survey. The survey that lies the span behind
/// that survey decides one second into its tick, 266 s behind the reading, and the next survey would fall
/// behind the peer's second clean listing. The span counts from the survey of the write as well as from its
/// reading, so that survey writes the barrier again. The wrong rule this rejects counts from the reading alone,
/// reuses the barrier, and the flip at the first version commits.
#[test]
fn a_barrier_dated_behind_its_survey_counts_its_span_from_that_survey_as_well() {
    assert_eq!(
        standing_barrier(Span::Offset),
        (vec![SETTLE_US - 3 * TICK_US], false)
    );
}

/// The survey at 270 s lies inside the span of 275 s behind the first barrier's survey, and the loop decides there
/// 278 s behind the first write's reading, so it writes the barrier again. The wrong rule this rejects counts from
/// the survey alone and writes it at 280 s.
#[test]
fn a_barrier_s_span_counts_the_time_that_the_loop_decides_behind_its_survey() {
    assert_eq!(
        standing_barrier(Span::Slowed),
        (vec![SETTLE_US - 3 * TICK_US], false)
    );
}

/// A kept witness is refused beside unread records, and the write-back stands as the barrier. At four ticks
/// ahead of the settle time the clock moves past the tick's end ahead of the write-back's own read of the
/// shard record, the read that tells the write-back that the barrier's version stands. The loop judges the
/// span again behind that read and writes the shard record once more. The wrong step this rejects takes the
/// reuse on the reading ahead of the read.
#[test]
fn a_write_back_that_finds_its_barrier_standing_judges_the_span_again_behind_its_shard_read() {
    assert_eq!(
        [1, 2].map(written_back_late),
        [1, 1],
        "the clock moves past the tick's end ahead of the write-back's reading, and ahead of the write-back's \
         own read of the shard record: the shard record is written once more in both"
    );
}

/// The shard commits that the turn at four ticks ahead of the settle time makes where the clock moves past the
/// tick's end ahead of that turn's read `skip` of the shard record, counted from 0.
fn written_back_late(skip: usize) -> usize {
    let (mut cell, lost) = flip_tick();
    written_back(cell.store().clone(), Key::Shard(shard(1)))();
    parked_shard_write(cell.store().clone());
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    cell.faults.borrow_mut().unread = Some(spare_of(&cell));
    let (before, written_us) = (shard_commits(&cell), cell.now_us);
    turn(&mut cell);
    assert_eq!(shard_commits(&cell), before + 1);
    refuses_the_parked_write(&cell, &lost, "unread records");
    while cell.now_us - written_us < SETTLE_US - 4 * TICK_US {
        turn(&mut cell);
    }
    assert_eq!(
        shard_commits(&cell),
        before + 1,
        "the barrier stands inside its span on each survey"
    );
    let clock = cell.fixture.world.clock.clone();
    let late: Box<dyn FnOnce()> = Box::new(move || clock.set(Some(2 * TICK_US)));
    before_nth_read(&cell.faults, Key::Shard(shard(1)), skip, late);
    turn(&mut cell);
    shard_commits(&cell) - before - 1
}

/// A step that waits ahead of its fence over a standing barrier lists the spare's attachments first. At four
/// ticks ahead of the settle time that provider read returns three ticks late, behind the span and the tick's
/// end, and the step writes the barrier again.
#[test]
fn a_step_whose_provider_read_returns_behind_the_span_writes_the_barrier_again() {
    let (mut cell, _) = barred_ahead_of_the_fence_by(Ahead::Unlisted, Seen::Bound, false);
    let written_us = cell.now_us - TICK_US;
    let before = shard_commits(&cell);
    while cell.now_us - written_us < SETTLE_US - 4 * TICK_US {
        turn(&mut cell);
    }
    assert_eq!(
        shard_commits(&cell),
        before,
        "the barrier stands inside its span on each survey"
    );
    cell.call_us = 3 * TICK_US;
    turn(&mut cell);
    cell.call_us = 0;
    assert_eq!(shard_commits(&cell), before + 1);
}

/// A fence's fresh listing shows the relisted owner beside a foreign instance, and the barrier stands. At four
/// ticks ahead of the settle time the listing's provider read returns three ticks late, and the step writes the
/// barrier again.
#[test]
fn a_fresh_mixed_listing_read_behind_the_span_writes_the_barrier_again() {
    let (mut cell, lost) = flip_tick();
    park(&cell, Key::Shard(shard(1)));
    turn(&mut cell);
    let owner = instance(lost.owner.get());
    let world = &mut cell.fixture.world;
    world.attach(lost.active, owner);
    world.attach(lost.active, instance(9));
    let written_us = cell.now_us;
    let mixed = turn(&mut cell);
    assert_eq!(verdict(&mixed), Some(Verdict::Alarm(Reason::Foreign)));
    cell.store().release();
    let before = shard_commits(&cell);
    while cell.now_us - written_us < SETTLE_US - 4 * TICK_US {
        turn(&mut cell);
    }
    assert_eq!(
        shard_commits(&cell),
        before,
        "the barrier stands inside its span on each survey"
    );
    cell.call_us = 3 * TICK_US;
    turn(&mut cell);
    cell.call_us = 0;
    assert_eq!(shard_commits(&cell), before + 1);
}
