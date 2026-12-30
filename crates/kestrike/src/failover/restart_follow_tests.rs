//! The two halves of RANGE-GATE, each with the opening that breaks it: a follow ahead of the thread's own Report,
//! and a read of the range ahead of its acknowledged follow.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::tests::{
    Card, holder, host, own, restart, restart_of, shard_now, shard_now_of, shard_record, store,
    volume_id, volume_record,
};
use super::super::*;
use crate::failover::identity::Split;
use crate::failover::records::{EventKind, Follow, ShardRecord};
use crate::failover::takeover::tests::{c_host, c_pair, rewrite, rewrite_volume, with_c};
use crate::host::fencer::Release;
use crate::host::fencer_tests::{Driving, fencer_of};
use crate::host::plan::SplitVolumes;
use crate::storage::gate_fixture::{Control, arena, registry, ticks};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Leading, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::{client, seed_shard, shard};
use crate::storage::volume_fixture::{DEPTH, TICK};
use crate::storage::{EngineBudget, ServingAuthority, Session, Volume};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// A follow goes out ahead of the thread's own Report, under a value no Report minted.
    FollowBeforeReport,
    /// The range is read under the Report's value ahead of the follow.
    ReadBeforeFollow,
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
}

pub(crate) fn planted(plant: Plant) -> bool {
    PLANTED.get() == Some(plant)
}

fn under<T>(plant: Option<Plant>, f: impl FnOnce() -> T) -> T {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            PLANTED.set(None);
        }
    }
    let _cleared = Cleared;
    PLANTED.set(plant);
    f()
}

/// The shard of the second range.
pub(crate) fn range() -> Shard {
    Shard::new(shard().get() + 1).unwrap()
}

/// `record` as range `index` of two that `shard()` leads, last followed under that shard's `E` of `under`.
pub(crate) fn ranged(record: ShardRecord, index: u8, under: u32) -> ShardRecord {
    ShardRecord {
        spare: None,
        follow: Some(Follow {
            leader: shard(),
            range: Split::new(2, index).unwrap(),
            under,
        }),
        ..record
    }
}

/// The second range's record, at `E` 3 and last followed under the leading shard's `E` of `under`.
fn follower(under: u32) -> ShardRecord {
    ShardRecord {
        shard: range(),
        ..ranged(shard_record(3), 1, under)
    }
}

/// A split volume whose leading shard this host has just bumped from `E` 4 to 5, and the witness of that tenure.
fn led(volume: VolumeRecord, under: u32) -> (Shared, Leading) {
    let store = store(ranged(shard_record(4), 0, 0), volume);
    seed_shard(&store, follower(under));
    let mut client = client(&store);
    let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let session = Session::activate(client.bump(&read).unwrap()).unwrap();
    (store, Leading::of(&session))
}

/// The own pair holds and is the one registrant.
fn held() -> Control {
    let table = registry();
    table.borrow_mut().entries = vec![holder(own(), 1)];
    table.borrow_mut().rtype = 2;
    table
}

/// A store that leaves the first `unanswered` writes of the range's record without an answer, each landed or lost.
#[derive(Clone)]
struct Unanswered {
    inner: Shared,
    unanswered: Rc<Cell<usize>>,
    lands: bool,
}

impl Store for Unanswered {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if *key != Key::Shard(range()) || self.unanswered.get() == 0 {
            return self.inner.write(key, write);
        }
        self.unanswered.set(self.unanswered.get() - 1);
        if self.lands {
            let landed = self.inner.write(key, write);
            assert!(matches!(landed, Outcome::Committed(_)), "{landed:?}");
        }
        Outcome::Unknown
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// Opens the range over `store` through a fencer of its own driver on `table`. Returns the sequence's result, the
/// medium admissions and medium commands of the driver, and whether the driver came back.
fn opened<S: Store>(
    store: S,
    leader: &Leading,
    table: &Control,
) -> (Result<Restarted, Check>, usize, usize, bool) {
    let (disk, control) = crate::host::fencer_tests::host(table, own(), 1);
    let (arena, clock) = (arena(), Driving::new(&control, []));
    let mut fencer = fencer_of(disk, own(), &arena, &clock);
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let result = restart().follow(&mut client, (range(), leader), own(), &mut fencer);
    let returned = matches!(fencer.release(), Release::Driver(_));
    let seen = table.borrow();
    (result, seen.admissions.len(), seen.medium, returned)
}

/// The order of the opening, over one log of the store's requests and the device's commands: the view of the volume
/// and of the leading shard, the thread's own Report, the follow, and behind it the range's coverage pages. The
/// session is the range's own, the follow is written under the leader's `E` of 5, and the driver comes back with its
/// medium gate shut; the range's volume then opens it and reads.
#[test]
fn a_range_opens_behind_its_own_report_and_its_own_acknowledged_follow() {
    let _split = SplitVolumes::admitted();
    let (store, leader) = led(volume_record(), 4);
    let trace = Recorder::new(&store);
    let mut card = Card::new();
    card.trace = Some(trace.clone());
    let mut client = Client::open(trace.clone(), MemLog::default()).unwrap();
    restart()
        .follow(&mut client, (range(), &leader), own(), &mut card)
        .unwrap();
    let order: Vec<_> = (trace.take().into_iter())
        .filter_map(|request| match request {
            Request::Device(name) => Some(name),
            Request::Write(Key::Shard(of), _) if of == range() => Some("follow"),
            Request::Write(Key::Page(of, _), _) if of == range() => Some("page"),
            Request::Read(Key::Volume(_)) => Some("volume"),
            Request::Read(Key::Shard(of)) if of == shard() => Some("leader"),
            _ => None,
        })
        .collect();
    let first = [
        "volume", "leader", "start", "ready", "host", "report", "volume", "follow", "page",
    ];
    assert_eq!(order[..first.len()], first, "{order:?}");

    let (store, leader) = led(volume_record(), 4);
    let table = held();
    let (result, admitted, medium, returned) = opened(store.clone(), &leader, &table);
    let restarted = result.unwrap();
    assert_eq!((admitted, medium, returned), (0, 0, true));
    let written = shard_now_of(&store, range());
    assert_eq!((written.attempts, written.follow.unwrap().under), (4, 5));
    let session = restarted.session();
    assert_eq!(
        (session.shard(), session.target()),
        (range(), Target::of(&written))
    );
    assert_eq!(
        shard_now(&store).attempts,
        5,
        "the leading shard's record stays"
    );

    let clock = Box::new(crate::storage::gate_fixture::ZeroClock);
    let (authority, _) = ServingAuthority::restarted(restart().bounds, clock, restarted);
    let (arena, storage) = (arena(), crate::storage::owner_fixture::storage(8));
    let (disk, control) = crate::host::fencer_tests::host(&table, own(), 1);
    let mut volume = Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("the range's volume attaches over its own driver");
    ticks(&mut volume, &control, 8);
    assert!(
        crate::storage::gate_fixture::medium(&control) > 0,
        "the range is read"
    );
    assert_eq!(volume.followee(), Some(leader.tenure()));
}

/// What a displaced host's thread leaves: C took the volume over between the thread's view and its Report, which
/// shows C holding.
fn displaced(plant: Option<Plant>) -> (Check, u32) {
    let (store, leader) = led(with_c(), 4);
    let mut card = Card::new();
    card.entries = vec![holder(c_pair(), 2)];
    let taken = store.clone();
    card.before_report = Some(Box::new(move || {
        rewrite(&taken, |record| ShardRecord {
            owner: c_host(),
            attempts: 6,
            ..record
        });
    }));
    let refused = under(plant, || {
        restart()
            .follow(&mut client(&store), (range(), &leader), own(), &mut card)
            .unwrap_err()
    });
    (refused, shard_now_of(&store, range()).attempts)
}

/// First half of RANGE-GATE: a displaced host whose own Report shows the successor writes no follow, so the range's
/// record keeps its `E` of 3 for the successor's follow. Fault: a follow ahead of the Report raises it.
#[test]
fn a_displaced_thread_s_own_report_stands_ahead_of_its_follow() {
    let _split = SplitVolumes::admitted();
    assert_eq!(displaced(None), (Check::Deposed, 3));
    assert_eq!(displaced(Some(Plant::FollowBeforeReport)).1, 4);
}

fn unanswered(
    plant: Option<Plant>,
    writes: usize,
    lands: bool,
) -> (Shared, Result<Restarted, Check>, usize, usize) {
    let (store, leader) = led(volume_record(), 4);
    let deaf = Unanswered {
        inner: store.clone(),
        unanswered: Rc::new(Cell::new(writes)),
        lands,
    };
    let (result, admitted, medium, returned) = under(plant, || opened(deaf, &leader, &held()));
    assert!(returned, "the driver comes back for its stop");
    (store, result, admitted, medium)
}

/// Second half of RANGE-GATE: a range whose follow has no answer, landed or lost, is read by nobody. Its driver's
/// medium gate stays shut, and its coverage pages keep their fence. Fault: a read under the Report's value.
#[test]
fn a_range_is_read_behind_its_acknowledged_follow_alone() {
    let _split = SplitVolumes::admitted();
    for lands in [false, true] {
        let (store, result, admitted, medium) = unanswered(None, usize::MAX, lands);
        assert_eq!(result.unwrap_err(), Check::Bump(StoreError::Unknown));
        assert_eq!((admitted, medium), (0, 0), "landed: {lands}");
        let page =
            client(&store).read::<crate::failover::records::CoveragePage>(Key::Page(range(), 0));
        assert_eq!(page.unwrap().value().fence, 0, "landed: {lands}");
        let (_, _, admitted, medium) = unanswered(Some(Plant::ReadBeforeFollow), usize::MAX, lands);
        assert_eq!((admitted, medium), (1, 1), "the fault reads: {lands}");
    }
}

/// A follow of unknown outcome that landed is followed again: the range opens at the second follow's `E`, one above
/// the one the first left in the record.
#[test]
fn a_follow_with_no_answer_is_followed_again_and_never_adopted() {
    let _split = SplitVolumes::admitted();
    for (lands, attempts) in [(false, 4), (true, 5)] {
        let (store, result, ..) = unanswered(None, 1, lands);
        let target = result.unwrap().session().target();
        assert_eq!(target.attempts, attempts, "landed: {lands}");
        assert_eq!(target, Target::of(&shard_now_of(&store, range())));
    }
}

/// Each refusal ahead of the range's own follow leaves the range's record and the medium as they stood, and the ones
/// that the view shows issue no device command.
#[test]
fn a_range_that_may_not_open_writes_nothing_and_reads_nothing() {
    let _split = SplitVolumes::admitted();
    type Edit = fn(&Shared);
    let rows: [(&str, u32, Edit, Check, bool); 6] = [
        (
            "the volume names a third shard",
            4,
            |store| rewrite_volume(store, |held| held.shard = Shard::new(99)),
            Check::Volume(Trigger::VolumeState),
            false,
        ),
        (
            "the volume names the range",
            4,
            |store| rewrite_volume(store, |held| held.shard = Some(range())),
            Check::Volume(Trigger::VolumeState),
            false,
        ),
        (
            "the leading shard has a later tenure",
            4,
            |store| {
                rewrite(store, |record| ShardRecord {
                    attempts: 6,
                    ..record
                })
            },
            Check::Deposed,
            false,
        ),
        (
            "the host's attach ended",
            4,
            |store| rewrite_volume(store, |held| held.events[0].kind = EventKind::Ended),
            Check::Local(Local::Ended),
            false,
        ),
        (
            "the volume enrolls another pair for the host",
            4,
            |store| rewrite_volume(store, |held| held.pairs[0].pair = c_pair()),
            Check::Local(Local::Altered),
            false,
        ),
        ("a later leader followed", 6, |_| {}, Check::Deposed, true),
    ];
    for (name, under, edit, check, reported) in rows {
        let (store, leader) = led(volume_record(), under);
        edit(&store);
        let table = held();
        let before = shard_now_of(&store, range());
        let (result, admitted, medium, returned) = opened(store.clone(), &leader, &table);
        assert_eq!(result.unwrap_err(), check, "{name}");
        assert_eq!((admitted, medium, returned), (0, 0, reported), "{name}");
        assert_eq!(table.borrow().reports(), usize::from(reported), "{name}");
        assert_eq!(shard_now_of(&store, range()), before, "{name}");
    }
}

/// The restart's own sequence over the range's shard refuses: the volume record names the leading shard, and the
/// restart holds no leader's record to judge it under.
#[test]
fn a_restart_on_a_follower_s_shard_refuses_ahead_of_its_device() {
    let _split = SplitVolumes::admitted();
    let (store, _) = led(volume_record(), 4);
    let mut card = Card::new();
    let refused = restart_of(range(), restart().holder)
        .run(
            &mut client(&store),
            &super::super::tests::sample(),
            &mut card,
        )
        .unwrap_err();
    assert_eq!(refused.check, Check::Volume(Trigger::VolumeState));
    assert!(card.log.is_empty(), "{:?}", card.log);
    assert_eq!(shard_now_of(&store, range()).attempts, 3);
}
