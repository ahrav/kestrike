//! The fixture drives shard 1's loss flip through its `Replace` step.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::reconcile::{
    Binding, Fence, Flip, ReconcileError, Reconciler, Settle, StandbyGate, StandbyRefusal,
};
use crate::failover::records::{
    EventKind, Host, Namespace, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::storage::store::sim::{Arm, AsReconciler, MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome as Written, Refusal, Store, StoreError, Unavailable, Write,
};

use super::super::actuate::{Cell, reconciler_client, shard, stored};
use super::super::directory::instance;
use super::super::observe::{S, in_use};
use super::super::turns::replace_of;
use super::super::world::Event;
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

fn flip_tick() -> (Cell, Lost) {
    let (mut cell, lost) = lost_zone();
    named(&mut cell);
    let mut kept = None;
    for _ in 0..FLIP_TICKS {
        kept = cell.zone.fence_kept(shard(1));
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
        flip.at >= relisted + 2 * SETTLE_US,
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
}

fn parked_peer_flip(store: Shared) -> Result<Flip, ReconcileError> {
    let record: ShardRecord = stored(&store, Key::Shard(shard(1)));
    let client = Client::open(AsReconciler(ParkShard(store)), MemLog::default());
    let mut peer = Reconciler::new(client.unwrap());
    let gate = StandbyGate::qualified();
    let (target, named) = (Target::of(&record), record.spare.unwrap());
    let witness = peer.displacement(&gate, shard(1), target, named, &[])?;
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
        flip.at >= relisted + 2 * SETTLE_US,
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
    turn(&mut cell);
    flipped_once(&cell, &lost);
    let marked = own_events(&record_of(&cell, lost.active), lost.owner);
    let closed = marked.ends_with(&[(EventKind::Ended, Some(owner)), (EventKind::Detach, None)]);
    assert!(closed, "the mark closes the owner's entry: {marked:?}");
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
            .displacement(&gate, shard(1), target, named, &[])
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
            .displacement(&gate, shard(1), target, named, &[])
            .unwrap();
        let barred = peer.bar(&gate, &witness).map(drop);
        assert_eq!(barred, Err(ReconcileError::Conflict), "{key:?}");
    }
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
        .displacement(&gate, shard(1), target, named, &[])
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
    let witness = peer.displacement(&gate, shard(1), target, named, &peers)?;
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
    let marked = own_events(&held, lost.owner);
    let closed = marked.ends_with(&[(EventKind::Ended, Some(owner)), (EventKind::Detach, None)]);
    assert!(closed, "the mark closes the owner's entry: {marked:?}");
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
            flip.at >= moved + SETTLE_US,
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
        .displacement(&gate, shard(1), target, named, &[])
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
    let mut alarmed = false;
    for _ in 0..400 {
        filled(&cell, lost.active, &mut third);
        let held = turn(&mut cell);
        assert!(!flipped(&cell, &lost), "the full record holds the flip");
        if verdict(&held) == Some(Verdict::Alarm(Reason::Fence)) {
            alarmed = true;
            break;
        }
    }
    assert!(alarmed, "the held flip raises Fence past the fence's bound");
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

#[test]
fn a_same_volume_takeover_inside_the_flip_s_step_keeps_the_new_owner_s_entry_live() {
    let (mut cell, lost) = flip_tick();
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

/// A return of shard 1's `Replace` step ahead of its fence, each set up on the world or the loop's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    /// The displaced volume reads in use, so the loss stops reading confirmed (`Unconfirmed`).
    Unconfirmed,
    /// The spare reads `warning` (`Unhealthy`).
    Unhealthy,
    /// The spare's own attachment listing fails (`Unlisted`).
    Unlisted,
    /// The spare's attaching host stands under a move (`Attacher`).
    Attacher,
    /// The tick has no write and no call left (`Budget`).
    Budget,
}

impl Ahead {
    fn reason(self) -> Reason {
        match self {
            Self::Unconfirmed => Reason::Unconfirmed,
            Self::Unhealthy => Reason::Unhealthy,
            Self::Unlisted => Reason::Unlisted,
            Self::Attacher => Reason::Attacher,
            Self::Budget => Reason::Budget,
        }
    }

    fn hold(self, cell: &mut Cell, lost: &Lost, spare: (VolumeId, Host)) {
        use crate::failover::rollout::{Bounds, MoveId};
        match self {
            Self::Unconfirmed => cell.fixture.world.volume(lost.active, in_use()),
            Self::Unhealthy => cell.fixture.world.volume(spare.0, super::warning()),
            Self::Unlisted => {
                cell.fixture.world.faults.unlisted.insert(spare.0);
            }
            Self::Attacher => {
                let gate = StandbyGate::qualified();
                let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0).unwrap();
                let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
                assert_eq!(cell.zone.open_served(&gate, bounds, deadline, 100), Ok(()));
                let moved = vec![(spare.1, MoveId::new([7; 16]))];
                let restored =
                    (cell.zone).rebuild_deploy(Vec::new(), moved, Vec::new(), None, cell.now_us);
                assert_eq!(restored, Some(Ok(())));
            }
            Self::Budget => {
                let spent = cell.bounds.clone().spent();
                (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
            }
        }
    }
}

/// A flip commit of shard 1 parked over the shard record at the version it reads now, which a peer's flip writes
/// as its last write: an exact-version write of the record as read, held unacknowledged until `release`.
fn parked_shard_write(store: Shared) {
    let client = Client::open(AsReconciler(ParkShard(store)), MemLog::default());
    let mut client = client.unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    let parked = client.replace(&read, *read.value()).map(drop);
    assert_eq!(parked, Err(StoreError::Unknown));
}

/// SHARD-BARRIER on a return of the `Replace` step ahead of its fence: with the fence's first listing kept, `ahead`
/// holds the step ahead of the fence. Behind a shard write parked at the witness's version and the displaced owner
/// listed again, the held step returns its own wait with no detach and no flip, and the parked write reads
/// `NotCommitted(Condition)` at its release: the step wrote the barrier before its return.
fn barred_ahead_of_the_fence(ahead: Ahead) {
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
    let wait = Some(Verdict::Wait(ahead.reason()));
    for _ in 0..4 {
        if verdict(&turn(&mut cell)) == wait {
            break;
        }
    }
    let held = turn(&mut cell);
    assert_eq!(verdict(&held), wait, "{ahead:?}");
    assert!(!flipped(&cell, &lost), "{ahead:?}");
    parked_shard_write(cell.store().clone());
    let owner = instance(lost.owner.get());
    cell.fixture.world.attach(lost.active, owner);
    let barred = turn(&mut cell);
    assert_eq!(verdict(&barred), wait, "{ahead:?}");
    assert_eq!(barred.detaches, [], "{ahead:?}");
    assert_eq!(
        cell.store().release(),
        [Written::NotCommitted(Refusal::Condition)],
        "{ahead:?}: the parked write commits behind a relisting the held step saw"
    );
    assert!(!flipped(&cell, &lost), "{ahead:?}");
}

/// The displaced volume reads in use, so the loss stops reading confirmed and the step waits `Unconfirmed`.
#[test]
fn a_relisting_seen_on_an_unconfirmed_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Unconfirmed);
}

/// The spare reads `warning`, so the step waits `Unhealthy`.
#[test]
fn a_relisting_seen_on_an_unhealthy_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Unhealthy);
}

/// The spare's own attachment listing fails, so the step waits `Unlisted`.
#[test]
fn a_relisting_seen_on_an_unlisted_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Unlisted);
}

/// The spare's attaching host stands under a move, so the step waits `Attacher`.
#[test]
fn a_relisting_seen_on_an_attacher_wait_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Attacher);
}

/// The tick has no write and no call left, so the step waits `Budget`: the sighting runs the step, whose
/// write-backs spend no unit.
#[test]
fn a_relisting_seen_on_a_spent_tick_writes_the_barrier() {
    barred_ahead_of_the_fence(Ahead::Budget);
}

/// The readable instances the world's row of `volume` lists attached.
fn attached(cell: &Cell, volume: VolumeId) -> Vec<InstanceId> {
    let rows = cell.fixture.world.volumes.iter();
    let row = rows.clone().find(|row| row.volume == volume).unwrap();
    let ids = row.attachments.iter().filter_map(|id| InstanceId::new(id));
    ids.collect()
}

/// LEFTOVER-DETACH behind the release-first order: a flip commit parked at the witness's version lands before any
/// loop lists the displaced owner again, so the flip commits over the relisting and the displaced record retires
/// with the mark. The reconciliation behind the flip then detaches the relisted owner from the retired volume: the
/// world's listing of the volume drops it within the ticks of a settle period, and the world's checks, which hold
/// the detach to a retired volume no shard record names, record no break. In the second arm the first detach reads
/// unknown and leaves the owner attached, and the loop restarts, so the detach behind it comes from the survey and
/// the records alone. Without the leftover detach the owner stays listed on the retired volume and the zone double
/// admits its I/O.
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
