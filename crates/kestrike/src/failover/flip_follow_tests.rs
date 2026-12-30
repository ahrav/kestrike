//! These tests exercise [`Client::follow`] and [`Client::follow_from_read`] against the simulated store.

use super::plant::{BREAK, Break};
use super::*;
use crate::failover::identity::Split;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{CodecError, Record, SuccessorRule, Suffix};
use crate::failover::rollout::{Family, FormatSet};
use crate::host::plan::SplitVolumes;
use crate::storage::Fenced;
use crate::storage::store::sim::{Arm, Asking, MemLog, Recorder, Request, Shared};
use crate::storage::store::{
    Bumped, Client, Key, Leading, Outcome, Outgoing, Read, Refusal, StoreError,
};
use crate::storage::store_tests::{OWNER, SPARE, UNKNOWN, client, committed, record, shard};

const LEADER_ATTEMPTS: u32 = 4;

fn range(index: u8, under: u32) -> Option<Follow> {
    Some(Follow {
        leader: shard(),
        range: Split::new(2, index).unwrap(),
        under,
    })
}

fn second() -> Shard {
    Shard::new(8).unwrap()
}

fn leader_record() -> ShardRecord {
    ShardRecord {
        attempts: LEADER_ATTEMPTS,
        standby: Host::new(SPARE),
        follow: range(0, 0),
        ..record()
    }
}

fn created() -> ShardRecord {
    ShardRecord {
        shard: second(),
        spare: None,
        follow: range(1, 0),
        ..record()
    }
}

struct World {
    store: Shared,
    earlier: Leading,
    later: Leading,
    _split: SplitVolumes,
}

fn led(bumped: Bumped) -> Leading {
    Leading::of(&Session::activate(bumped).unwrap())
}

fn world() -> World {
    let _split = SplitVolumes::admitted();
    let store = Shared::new();
    client(&store).create_shard(leader_record()).unwrap();
    client(&store).create_shard(created()).unwrap();
    let key = Key::Shard(shard());
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    let earlier = led(owner.bump(&read).unwrap());
    let mut standby = client(&store);
    let read = standby.read::<ShardRecord>(key).unwrap();
    let (target, successor) = (Target::of(read.value()), Host::new(SPARE).unwrap());
    let later = led(standby.take_over(&read, target, successor).unwrap());
    World {
        store,
        earlier,
        later,
        _split,
    }
}

fn held(store: &Shared) -> ShardRecord {
    let item = store.0.borrow().current(&Key::Shard(second())).cloned();
    ShardRecord::decode(&item.unwrap().value).unwrap()
}

fn commits(store: &Shared) -> u64 {
    let item = store.0.borrow().current(&Key::Shard(second())).cloned();
    item.unwrap().version.get()
}

struct Planted;

impl Planted {
    fn new(planted: Break) -> Self {
        BREAK.with(|cell| cell.set(Some(planted)));
        Self
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        BREAK.with(|cell| cell.set(None));
    }
}

struct Actor<'a> {
    client: Client<Shared, MemLog>,
    leader: &'a Leading,
    read: Option<Read<ShardRecord>>,
    end: Option<Result<u32, StoreError>>,
}

impl<'a> Actor<'a> {
    fn new(store: &Shared, leader: &'a Leading) -> Self {
        Self {
            client: client(store),
            leader,
            read: None,
            end: None,
        }
    }

    fn step(&mut self) {
        if self.end.is_some() {
            return;
        }
        let Some(read) = self.read.take() else {
            self.read = Some(self.client.read(Key::Shard(second())).unwrap());
            return;
        };
        let own = Fenced::assumed();
        self.end = match self.client.follow(&own, &read, self.leader) {
            Err(StoreError::Refused(Refusal::Condition)) => None,
            end => Some(end.map(|bumped| bumped.committed().value().attempts)),
        };
    }
}

struct Order {
    unders: Vec<Under>,
    last: ShardRecord,
    ends: [Result<u32, StoreError>; 2],
}

fn every_order() -> Vec<Order> {
    const STEPS: u32 = 8;
    let run = |order: u32| {
        let world = world();
        let mut actors = [&world.earlier, &world.later].map(|led| Actor::new(&world.store, led));
        let mut unders = Vec::new();
        for at in (0..STEPS).map(|at| order >> at & 1).chain([0, 1].repeat(4)) {
            let before = commits(&world.store);
            actors[at as usize].step();
            if commits(&world.store) > before {
                unders.push(held(&world.store).under().unwrap());
            }
        }
        Order {
            unders,
            last: held(&world.store),
            ends: actors.map(|actor| actor.end.expect("each leader's follow ends")),
        }
    };
    (0..1 << STEPS).map(run).collect()
}

fn pair(generation: u64, attempts: u32) -> Under {
    Under {
        generation: ShardGeneration::new(generation).unwrap(),
        attempts,
    }
}

#[test]
fn two_leaders_follow_one_record_in_every_order_and_the_later_one_ends_as_its_owner() {
    let (earlier, later) = (pair(3, 5), pair(3, 6));
    let mut seen = [false; 2];
    for order in every_order() {
        assert!(order.unders.is_sorted(), "{:?}", order.unders);
        let last = (order.last.owner.get(), order.last.under().unwrap());
        assert_eq!(last, (SPARE, later));
        let refused = Err(StoreError::Follow(FollowRefusal::Later(later)));
        match order.unders.as_slice() {
            [only] if *only == later => {
                assert_eq!(order.ends, [refused, Ok(1)]);
                seen[0] = true;
            }
            both => {
                assert_eq!((both, order.ends), (&[earlier, later][..], [Ok(1), Ok(2)]));
                seen[1] = true;
            }
        }
    }
    assert_eq!(
        seen, [true; 2],
        "some order refuses the earlier leader, some admits both"
    );
}

#[test]
fn negative_control_without_the_order_an_earlier_leader_overwrites_a_later_one() {
    let _plant = Planted::new(Break::FollowsBelow);
    let fell = |order: &Order| !order.unders.is_sorted() && order.last.owner.get() == OWNER;
    assert!(every_order().iter().any(fell));
}

fn at(generation: u64, attempts: u32, owner: u64, volume: &str) -> Followee {
    let tenure = Target {
        generation: ShardGeneration::new(generation).unwrap(),
        owner: Host::new(owner).unwrap(),
        attempts,
    };
    Followee {
        shard: shard(),
        tenure,
        active: VolumeId::new(volume).unwrap(),
    }
}

fn followed_at(generation: u64, under: u32, owner: u64, volume: &str) -> ShardRecord {
    let session = (generation << 32) | 18;
    let suffix = Suffix {
        session,
        start: 5,
        certified: 6,
        end: 7,
    };
    ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        attempts: 9,
        owner: Host::new(owner).unwrap(),
        active: VolumeId::new(volume).unwrap(),
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session,
            capture: 1,
            units: 4,
        }),
        cut: 5,
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        follow: range(1, under),
        ..created()
    }
}

fn follow_as(read: &ShardRecord, leader: Followee) -> Result<ShardRecord, FollowRefusal> {
    followed(read, &leader)
}

#[test]
fn a_follow_compares_the_generation_and_the_leader_s_attempts_as_a_pair() {
    let read = followed_at(3, 5, OWNER, "vol-0a");
    let raised = ShardRecord {
        owner: Host::new(SPARE).unwrap(),
        attempts: 10,
        follow: range(1, 6),
        ..read
    };
    assert_eq!(follow_as(&read, at(3, 6, SPARE, "vol-0a")), Ok(raised));
    let moved = ShardRecord {
        generation: ShardGeneration::new(4).unwrap(),
        active: VolumeId::new("vol-0b").unwrap(),
        owner: Host::new(SPARE).unwrap(),
        attempts: 1,
        follow: range(1, 1),
        ..created()
    };
    assert_eq!(follow_as(&read, at(4, 1, SPARE, "vol-0b")), Ok(moved));
    let later = |generation, attempts| Err(FollowRefusal::Later(pair(generation, attempts)));
    assert_eq!(follow_as(&read, at(3, 4, SPARE, "vol-0a")), later(3, 5));
    let on_the_next_volume = followed_at(4, 1, SPARE, "vol-0b");
    let stale = at(3, 7, OWNER, "vol-0a");
    assert_eq!(follow_as(&on_the_next_volume, stale), later(4, 1));
}

#[test]
fn an_equal_pair_is_followed_again_by_the_leader_that_holds_it_alone() {
    let read = followed_at(3, 5, OWNER, "vol-0a");
    let again = ShardRecord {
        attempts: 10,
        ..read
    };
    let held = Err(FollowRefusal::Held);
    assert_eq!(follow_as(&read, at(3, 5, OWNER, "vol-0a")), Ok(again));
    assert_eq!(follow_as(&read, at(3, 5, SPARE, "vol-0a")), held);
    assert_eq!(follow_as(&read, at(3, 5, OWNER, "vol-0b")), held);
    assert_eq!(follow_as(&read, at(3, 6, SPARE, "vol-0b")), held);
    let _plant = Planted::new(Break::FollowsAnyEqual);
    let taken = follow_as(&read, at(3, 5, SPARE, "vol-0a")).unwrap();
    assert_eq!((taken.owner.get(), taken.under()), (SPARE, read.under()));
}

#[test]
fn negative_control_the_leader_s_attempts_alone_fail_over_a_changed_volume() {
    let _plant = Planted::new(Break::ComparesUnderAlone);
    let read = followed_at(3, 5, OWNER, "vol-0a");
    let refused = Err(FollowRefusal::Later(pair(3, 5)));
    assert_eq!(follow_as(&read, at(4, 1, SPARE, "vol-0b")), refused);
    let next = followed_at(4, 1, SPARE, "vol-0b");
    let fallen = follow_as(&next, at(3, 7, OWNER, "vol-0a")).unwrap();
    assert_eq!(fallen.under(), Some(pair(3, 7)), "the generation falls");
}

#[test]
fn a_follow_refuses_a_whole_volume_another_leader_and_a_spent_attempt_counter() {
    let read = followed_at(3, 5, OWNER, "vol-0a");
    let leader = at(3, 6, SPARE, "vol-0a");
    let whole = ShardRecord {
        follow: None,
        ..read
    };
    assert_eq!(follow_as(&whole, leader), Err(FollowRefusal::Whole));
    assert_eq!(
        follow_as(&leader_record(), leader),
        Err(FollowRefusal::Whole)
    );
    let other = Followee {
        shard: Shard::new(9).unwrap(),
        ..leader
    };
    let refused = Err(FollowRefusal::Leader(shard()));
    assert_eq!(follow_as(&read, other), refused);
    let spent = ShardRecord {
        attempts: ATTEMPTS_MAX,
        ..read
    };
    let exhausted = Err(FollowRefusal::AttemptsExhausted);
    assert_eq!(follow_as(&spent, leader), exhausted);
    let moved = follow_as(&spent, at(4, 1, SPARE, "vol-0b")).unwrap();
    assert_eq!(moved.attempts, 1);
}

fn follow_through(store: &Shared, leader: &Leading) -> Result<Bumped, StoreError> {
    client(store).follow_from_read(&Fenced::assumed(), second(), leader)
}

#[test]
fn a_follow_with_an_unknown_end_is_read_again_and_followed_again() {
    for arm in UNKNOWN {
        let world = world();
        world.store.schedule(Arm::Pass);
        world.store.schedule(arm);
        let bumped = follow_through(&world.store, &world.later).unwrap();
        let attempts = 1 + u32::from(committed(arm));
        assert_eq!(bumped.committed().value(), &held(&world.store), "{arm:?}");
        assert_eq!(held(&world.store).attempts, attempts, "{arm:?}");
        assert_eq!(bumped.committed().version().get(), commits(&world.store));
        let key = Key::Shard(second());
        let acknowledged = world.store.0.borrow().acknowledged(&key).to_vec();
        assert_eq!(acknowledged.last(), Some(&(1 + attempts as usize)));
        let session = Session::activate(bumped).unwrap();
        assert_eq!(
            (session.shard(), session.target().attempts),
            (second(), attempts)
        );
    }
}

#[test]
fn a_late_copy_of_an_unanswered_follow_fails_its_version() {
    let world = world();
    world.store.schedule(Arm::Pass);
    world.store.schedule(Arm::Hold);
    let bumped = follow_through(&world.store, &world.later).unwrap();
    let late = world.store.release();
    assert_eq!(late, [Outcome::NotCommitted(Refusal::Condition)]);
    assert_eq!(bumped.committed().value(), &held(&world.store));
    assert_eq!(held(&world.store).attempts, 1);
}

fn two_unanswered_threads_of_one_leader() -> [u32; 2] {
    let world = world();
    [true, false].map(|commit| {
        world.store.schedule(Arm::Pass);
        world.store.schedule(Arm::Timeout { commit });
        let bumped = follow_through(&world.store, &world.later).unwrap();
        bumped.committed().value().attempts
    })
}

#[test]
fn two_threads_with_unanswered_follows_under_one_leader_open_two_tenures() {
    assert_eq!(two_unanswered_threads_of_one_leader(), [2, 3]);
}

#[test]
fn negative_control_a_follow_adopted_from_a_read_gives_two_threads_one_tenure() {
    let _plant = Planted::new(Break::AdoptsUnknown);
    assert_eq!(two_unanswered_threads_of_one_leader(), [1, 1]);
}

#[test]
fn the_sequence_ends_after_ten_rounds_and_reports_an_unknown_write_as_unknown() {
    const ROUNDS: usize = 10;
    let lost = Arm::Timeout { commit: false };
    let unread = vec![Arm::Unavailable; ROUNDS];
    let unanswered = [Arm::Pass, lost].repeat(ROUNDS);
    let mut one_write = vec![Arm::Pass, lost];
    one_write.extend(vec![Arm::Unavailable; ROUNDS - 1]);
    let cases = [
        (unread, StoreError::Unavailable),
        (unanswered, StoreError::Unknown),
        (one_write, StoreError::Unknown),
    ];
    for (arms, expected) in cases {
        let world = world();
        let recorder = Recorder::new(&world.store);
        for &arm in &arms {
            world.store.schedule(arm);
        }
        let mut thread = Client::open(recorder.clone(), MemLog::default()).unwrap();
        let ended = thread.follow_from_read(&Fenced::assumed(), second(), &world.later);
        assert_eq!(ended.map(drop), Err(expected));
        assert_eq!(recorder.take().len(), arms.len());
        assert_eq!(held(&world.store), created());
    }
}

#[test]
fn each_round_behind_an_unknown_follow_waits_two_seconds() {
    let world = world();
    let store = Asking::over(&world.store).clocked();
    store.every.set(Some(Arm::Timeout { commit: false }));
    let clock = store.clock.clone();
    let mut thread = Client::open(store, MemLog::default()).unwrap();
    let ended = thread.follow_from_read(&Fenced::assumed(), second(), &world.later);
    assert_eq!(ended.map(drop), Err(StoreError::Unknown));
    assert_eq!(clock.get(), Some(9 * 2_000_000));
}

#[test]
fn a_displaced_owner_s_certified_cut_reaches_the_follow_that_lost_its_version_to_it() {
    let world = world();
    let own = Fenced::assumed();
    let key = Key::Shard(second());
    let mut displaced = client(&world.store);
    let before = displaced.read(key).unwrap();
    let opened = displaced.follow(&own, &before, &world.earlier).unwrap();
    let mut successor = client(&world.store);
    let stale = successor.read::<ShardRecord>(key).unwrap();
    let certified = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: (3 << 32) | 2,
            capture: 1,
            units: 4,
        }),
        cut: 5,
        ..*opened.committed().value()
    };
    let read = displaced.replace(opened.committed(), certified).unwrap();
    let lost = Err(StoreError::Refused(Refusal::Condition));
    let refused = successor.follow(&own, &stale, &world.later).map(drop);
    assert_eq!(refused, lost);
    let next = follow_through(&world.store, &world.later).unwrap();
    let taken = *next.committed().value();
    assert_eq!((taken.checkpoint, taken.cut), (certified.checkpoint, 5));
    assert_eq!((taken.owner.get(), taken.attempts), (SPARE, 2));
    assert_eq!(displaced.replace(&read, certified).map(drop), lost);
    let shown = displaced.read::<ShardRecord>(key).unwrap();
    let foreign = displaced.replace(&shown, certified).map(drop);
    assert_eq!(foreign, Err(StoreError::Successor(SuccessorRule::Tenure)));
    assert_eq!(held(&world.store), taken);
}

#[test]
fn every_other_tenure_writer_refuses_a_follower_by_name_with_no_request() {
    let world = world();
    follow_through(&world.store, &world.later).unwrap();
    let recorder = Recorder::new(&world.store);
    let mut writer = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let read = writer.read::<ShardRecord>(Key::Shard(second())).unwrap();
    recorder.take();
    let (target, host) = (Target::of(read.value()), Host::new(OWNER).unwrap());
    let follower = Err(StoreError::Follower);
    assert_eq!(writer.bump(&read).map(drop), follower);
    assert_eq!(writer.take_over(&read, target, host).map(drop), follower);
    assert_eq!(writer.designate(&read, target, host).map(drop), follower);
    let own = Session::activate(follow_through(&world.store, &world.later).unwrap()).unwrap();
    let (gate, outgoing) = (StandbyGate::qualified(), Outgoing::of(&own));
    let transferred = writer.transfer(&gate, &read, &outgoing, host).map(drop);
    assert_eq!(transferred, follower);
    let flipped = writer.flip(&read).map(drop);
    assert_eq!(flipped, Err(StoreError::Flip(FlipRefusal::Follower)));
    assert_eq!(recorder.take(), []);
}

#[test]
fn a_shipped_build_writes_no_record_of_a_split_volume() {
    let row = || FormatSet::current().versions(Family::ShardRecord);
    let (store, leader) = {
        let world = world();
        assert_eq!((row().reads, row().writes), ((2, 9), (2, 9)));
        (world.store, world.later)
    };
    assert_eq!((row().reads, row().writes), ((2, 9), (2, 7)));
    let recorder = Recorder::new(&store);
    let mut shipped = Client::open(recorder.clone(), MemLog::default()).unwrap();
    let field = Err(StoreError::Codec(CodecError::Field));
    for record in [leader_record(), created()] {
        assert_eq!(shipped.create_shard(record).map(drop), field);
    }
    assert_eq!(recorder.take(), []);
    let own = Fenced::assumed();
    let followed = shipped.follow_from_read(&own, second(), &leader).map(drop);
    assert_eq!(followed, field);
    assert_eq!(recorder.take(), [Request::Read(Key::Shard(second()))]);
}

fn whole_volume_s_writes() -> Vec<Request> {
    let store = Shared::new();
    let recorder = Recorder::new(&store);
    let open = || Client::open(recorder.clone(), MemLog::default()).unwrap();
    let mut owner = open();
    let created = owner.create_shard(record()).unwrap();
    let opened = owner.bump(&created).unwrap();
    let (target, standby) = (
        Target::of(opened.committed().value()),
        Host::new(SPARE).unwrap(),
    );
    let named = owner.designate(opened.committed(), target, standby);
    open().take_over(&named.unwrap(), target, standby).unwrap();
    recorder.take()
}

#[test]
fn a_whole_volume_s_requests_are_the_same_beside_the_switch() {
    let shipped = whole_volume_s_writes();
    let _split = SplitVolumes::admitted();
    assert_eq!(whole_volume_s_writes(), shipped);
}
