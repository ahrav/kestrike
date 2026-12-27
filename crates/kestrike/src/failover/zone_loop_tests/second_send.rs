use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::failover::reconcile::Reconciler;
use crate::failover::records::{Namespace, VolumeId};
use crate::failover::sim::layout;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
use crate::failover::zone_loop::observe::{Observation, Source};
use crate::failover::zone_loop::sources::ListedVolume;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::dynamo::{Dynamo, Fault};
use crate::storage::store::sim::{AsReconciler, Faulting, MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, ReadFailure, Store, StoreError, Tallied, Unavailable, Write,
};

use super::config::config_of;
use super::loss::garble;
use super::observe::{Fixture, S, START, ZONE, condition, error, id, volume};
use super::survey::state_of;
use super::world::UNITS;

type Admits = fn(&Key) -> bool;

#[derive(Default)]
struct Script {
    /// The faults of a key's next sends, oldest first.
    next: BTreeMap<Key, VecDeque<Fault>>,
    /// Matching reads use this fault after the key exhausts its `next` faults.
    every: Option<(Admits, Fault)>,
    sends: Vec<Key>,
}

struct Scripted {
    inner: AsReconciler<Shared>,
    script: Rc<RefCell<Script>>,
}

impl Store for Scripted {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.read_cause(key).map_err(|_| Unavailable)
    }

    fn read_cause(&mut self, key: &Key) -> Result<Option<Item>, ReadFailure> {
        let fault = {
            let mut script = self.script.borrow_mut();
            script.sends.push(*key);
            let next = script.next.get_mut(key).and_then(VecDeque::pop_front);
            let every = (script.every.as_ref()).filter(|(admits, _)| admits(key));
            next.or_else(|| every.map(|(_, fault)| fault.clone()))
        };
        match fault {
            Some(fault) => Dynamo(Faulting(fault)).read_cause(key),
            None => self.inner.read_cause(key),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

type Zone = ZoneLoop<Scripted, MemLog>;

fn scripted(fixture: &Fixture, shards: u32) -> (Zone, Rc<RefCell<Script>>) {
    let script = Rc::new(RefCell::new(Script::default()));
    let store = Scripted {
        inner: AsReconciler(fixture.store.clone()),
        script: Rc::clone(&script),
    };
    let client = Client::open(store, MemLog::default()).unwrap();
    let bounds = config_of(shards as usize).validate().unwrap();
    (ZoneLoop::new(Reconciler::new(client), bounds), script)
}

fn observed(zone: &mut Zone, fixture: &mut Fixture, now_us: u64) -> Observation {
    zone.observe(Ok(fixture.directory()), &mut fixture.world, now_us)
}

fn sends(script: &Rc<RefCell<Script>>) -> Vec<Key> {
    std::mem::take(&mut script.borrow_mut().sends)
}

fn lose(script: &Rc<RefCell<Script>>, key: Key, faults: &[Fault]) {
    let faults = faults.iter().cloned().collect();
    script.borrow_mut().next.insert(key, faults);
}

fn shard_reads(shard: u32) -> [Key; 3] {
    [
        Key::Shard(id(shard)),
        Key::Volume(volume(shard)),
        Key::Replacement(id(shard)),
    ]
}

/// The reads of a first tick over two shards, in OBSERVE-ORDER.
fn tick_reads() -> Vec<Key> {
    let census = [Key::Standbys(ZONE)].into_iter();
    census.chain(shard_reads(1)).chain(shard_reads(2)).collect()
}

fn unavailable(zone: &Zone) -> u64 {
    zone.reconciler.store_state().1.total(Tallied::Unavailable)
}

fn failed(observation: &Observation, at: usize) -> Option<Source> {
    let shards = &observation.zone.as_ref().unwrap().shards;
    shards[at].records.as_ref().err().copied()
}

const UNAVAILABLE: Source = Source::Store(StoreError::Unavailable);

/// Each read of the tick in turn fails once with a transport fault or an unsent call. The loop sends it again
/// ahead of the next read, and the tick reads the census and both shards' records.
#[test]
fn one_lost_read_answers_at_its_second_send_and_the_tick_reads_whole() {
    for fault in [Fault::Transport, Fault::Unsent] {
        for (at, lost) in tick_reads().into_iter().enumerate() {
            let mut fixture = Fixture::new(2, 2);
            let (mut zone, script) = scripted(&fixture, 2);
            lose(&script, lost, std::slice::from_ref(&fault));
            let observation = observed(&mut zone, &mut fixture, START);
            assert!(observation.complete.store, "{fault:?} {lost:?}");
            assert!(observation.answered, "{fault:?} {lost:?}");
            let view = observation.zone.as_ref().unwrap();
            assert!(view.census.is_ok(), "{fault:?} {lost:?}");
            for (shard, held) in (1..).zip(&view.shards) {
                let records = held.records.as_ref().unwrap().as_ref().unwrap();
                assert_eq!(records.record.shard, id(shard), "{fault:?} {lost:?}");
                assert_eq!(records.active.volume, volume(shard), "{fault:?} {lost:?}");
            }
            let mut expected = tick_reads();
            expected.insert(at, lost);
            assert_eq!(sends(&script), expected, "{fault:?}");
            assert_eq!(unavailable(&zone), 1, "{fault:?} {lost:?}");
            assert_eq!(zone.resent(), 1, "{fault:?} {lost:?}");
        }
    }
}

#[test]
fn a_read_lost_twice_leaves_its_shard_unread_and_the_next_tick_reads_it() {
    let mut fixture = Fixture::new(2, 2);
    let (mut zone, script) = scripted(&fixture, 2);
    let first = Key::Shard(id(1));
    lose(&script, first, &[Fault::Transport, Fault::Transport]);
    let survey = zone.survey(Ok(fixture.directory()), &mut fixture.world, START);
    let observation = survey.observation();
    assert!(!observation.complete.store && !observation.answered);
    assert_eq!(failed(observation, 0), Some(UNAVAILABLE));
    assert_eq!(failed(observation, 1), None);
    let unobserved = ShardState::Unobserved(UNAVAILABLE);
    let blocked = (unobserved, Some(Blocker::StoreUnavailable));
    assert_eq!(state_of(survey.plan(), 1), blocked);
    let mut expected = vec![Key::Standbys(ZONE), first, first];
    expected.extend(shard_reads(2));
    assert_eq!(sends(&script), expected);
    assert_eq!(unavailable(&zone), 2);
    assert_eq!(zone.resent(), 1);
    let observation = observed(&mut zone, &mut fixture, START + 10 * S);
    assert!(observation.complete.store);
    let mut expected = vec![Key::Standbys(ZONE)];
    expected.extend(shard_reads(2).into_iter().chain(shard_reads(1)));
    assert_eq!(sends(&script), expected);
}

fn shard_record(shard: u32) -> Key {
    Key::Shard(id(shard))
}

fn behind_the_census(key: &Key) -> bool {
    !matches!(key, Key::Standbys(_))
}

fn each(_: &Key) -> bool {
    true
}

fn lost_tick(order: impl Iterator<Item = u32>, resent: usize) -> Vec<Key> {
    let mut expected = vec![Key::Standbys(ZONE)];
    for (at, shard) in order.enumerate() {
        let copies = if at < resent { 2 } else { 1 };
        expected.extend(std::iter::repeat_n(shard_record(shard), copies));
    }
    expected
}

#[test]
fn a_tick_makes_sixteen_second_sends_where_the_store_loses_every_read() {
    const SHARDS: u32 = 20;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().every = Some((behind_the_census, Fault::Transport));
    let unread = |observation: &Observation| {
        (0..SHARDS as usize).all(|at| failed(observation, at) == Some(UNAVAILABLE))
    };
    let observation = observed(&mut zone, &mut fixture, START);
    assert!(unread(&observation));
    assert_eq!(sends(&script), lost_tick(1..=SHARDS, 16));
    assert_eq!(unavailable(&zone), 36);
    let repeated = observed(&mut zone, &mut fixture, START + 5 * S - 1);
    assert!(unread(&repeated));
    assert_eq!(sends(&script), lost_tick(1..=SHARDS, 0));
    assert_eq!(zone.resent(), 16);
    let rotated = observed(&mut zone, &mut fixture, START + 10 * S);
    assert!(unread(&rotated));
    assert_eq!(sends(&script), lost_tick((2..=SHARDS).chain([1]), 16));
    script.borrow_mut().every = Some((each, Fault::Transport));
    let observation = observed(&mut zone, &mut fixture, START + 20 * S);
    assert_eq!(observation.unobserved(), Some(UNAVAILABLE));
    assert_eq!(sends(&script), [Key::Standbys(ZONE); 2]);
    assert_eq!(zone.resent(), 1);
    script.borrow_mut().every = Some((behind_the_census, Fault::Transport));
    let behind = observed(&mut zone, &mut fixture, START + 30 * S);
    assert!(unread(&behind));
    let sent = sends(&script);
    assert_eq!(sent.len(), 1 + SHARDS as usize + 16, "{sent:?}");
    assert_eq!(
        zone.resent(),
        16,
        "the tick before it left fifteen second sends unspent"
    );
}

#[test]
fn a_record_that_does_not_decode_and_a_read_the_store_refused_are_sent_once() {
    let mut once = vec![Key::Standbys(ZONE), shard_record(1)];
    once.extend(shard_reads(2));
    let mut fixture = Fixture::new(2, 2);
    garble(&fixture.store, shard_record(1));
    let (mut zone, script) = scripted(&fixture, 2);
    let observation = observed(&mut zone, &mut fixture, START);
    let undecoded = failed(&observation, 0);
    assert!(
        matches!(undecoded, Some(Source::Store(StoreError::Codec(_)))),
        "{undecoded:?}"
    );
    assert_eq!(sends(&script), once);
    for code in [
        "ThrottlingException",
        "ProvisionedThroughputExceededException",
        "AccessDeniedException",
    ] {
        let mut fixture = Fixture::new(2, 2);
        let (mut zone, script) = scripted(&fixture, 2);
        let refused = Fault::Error(format!("com.amazonaws.dynamodb.v20120810#{code}"));
        lose(&script, shard_record(1), &[refused]);
        let observation = observed(&mut zone, &mut fixture, START);
        assert_eq!(failed(&observation, 0), Some(UNAVAILABLE), "{code}");
        assert_eq!(failed(&observation, 1), None, "{code}");
        assert_eq!(sends(&script), once, "{code}");
        assert_eq!(unavailable(&zone), 1, "{code}");
        assert_eq!(zone.resent(), 0, "{code}");
    }
}

#[test]
fn the_restart_read_draws_on_the_tick_s_sixteen_second_sends() {
    const SHARDS: u32 = 5;
    let mut fixture = Fixture::new(2, SHARDS);
    let due = ["vol-0e", "vol-0f"].map(|name| VolumeId::new(name).unwrap());
    for volume in due {
        fixture.world.volumes.push(ListedVolume {
            volume,
            condition: condition(ListedVolumeState::Available, VolumeStatus::Ok),
            attachments: Vec::new(),
            units: UNITS,
            layout: Some(layout()),
        });
    }
    let (mut zone, script) = scripted(&fixture, SHARDS);
    let shards: Vec<Key> = (1..=SHARDS).flat_map(shard_reads).collect();
    let restart = due.map(Key::Volume);
    for key in shards.iter().chain(&restart) {
        lose(&script, *key, &[Fault::Transport]);
    }
    let survey = zone.survey(Ok(fixture.directory()), &mut fixture.world, START);
    assert!(survey.observation().complete.store);
    let mut expected = vec![Key::Standbys(ZONE)];
    expected.extend(shards.iter().flat_map(|key| [*key, *key]));
    expected.extend([restart[0], restart[0], restart[1]]);
    assert_eq!(sends(&script), expected);
    assert_eq!(zone.resent(), 16);
    assert_eq!(unavailable(&zone), 17);
}

#[test]
fn the_reads_of_unnamed_volumes_draw_on_the_tick_s_sixteen_second_sends() {
    const SHARDS: u32 = 5;
    for erring in [false, true] {
        let mut fixture = Fixture::new(2, SHARDS);
        let unnamed = ["vol-0e", "vol-0f"].map(|name| VolumeId::new(name).unwrap());
        for volume in unnamed {
            fixture.world.volumes.push(ListedVolume {
                volume,
                condition: condition(ListedVolumeState::InUse, VolumeStatus::Impaired),
                attachments: Vec::new(),
                units: UNITS,
                layout: None,
            });
        }
        if erring {
            let active = volume(1);
            let rows = fixture.world.volumes.iter_mut();
            let row = rows.filter(|row| row.volume == active).last().unwrap();
            row.condition = error();
        }
        let (mut zone, script) = scripted(&fixture, SHARDS);
        let shards: Vec<Key> = (1..=SHARDS).flat_map(shard_reads).collect();
        let lookups = unnamed.map(Key::Volume);
        for key in shards.iter().chain(&lookups) {
            lose(&script, *key, &[Fault::Transport]);
        }
        let observation = observed(&mut zone, &mut fixture, START);
        let mut expected = vec![Key::Standbys(ZONE)];
        expected.extend(shards.iter().flat_map(|key| [*key, *key]));
        expected.extend([lookups[0], lookups[0], lookups[1]]);
        assert_eq!(sends(&script), expected, "erring {erring}");
        assert_eq!(zone.resent(), 16, "erring {erring}");
        assert_eq!(unavailable(&zone), 17, "erring {erring}");
        let view = observation.zone.as_ref().unwrap();
        assert_eq!(view.unnamed, None, "erring {erring}");
        assert!(!observation.complete.store, "erring {erring}");
    }
}
