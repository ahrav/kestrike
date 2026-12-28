use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::failover::attachments::Unlisted;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::Host;
use crate::failover::records::{Layout, Namespace, VolumeId};
use crate::failover::sim::layout;
use crate::failover::standbys::Zone as ZoneId;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::Discard;
use crate::failover::zone_loop::evidence::Instance;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeCondition, VolumeStatus};
use crate::failover::zone_loop::observe::{Observation, Source};
use crate::failover::zone_loop::sources::{
    InstanceSource, ListedVolume, ReportSource, Unreachable, VolumeSource,
};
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
    took_us: u64,
    timed: BTreeMap<Key, u64>,
    lost_us: Option<u64>,
    spent_us: u64,
    later: Option<(Key, usize, Fault)>,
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
            let sent = script.sends.iter().filter(|sent| *sent == key).count();
            let due = |(of, at, _): &(Key, usize, Fault)| (of, *at) == (key, sent);
            let later = script
                .later
                .take_if(|later| due(later))
                .map(|(.., fault)| fault);
            script.sends.push(*key);
            let next = script.next.get_mut(key).and_then(VecDeque::pop_front);
            let every = (script.every.as_ref()).filter(|(admits, _)| admits(key));
            let fault = later
                .or(next)
                .or_else(|| every.map(|(_, fault)| fault.clone()));
            let took_us = script.timed.get(key).copied().unwrap_or(script.took_us);
            let lost_us = script.lost_us.filter(|_| fault.is_some());
            script.spent_us += lost_us.unwrap_or(took_us);
            fault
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
    assert_eq!(sends(&script), lost_tick((2..=SHARDS).chain([1]), 0));
    assert_eq!(zone.resent(), 16);
    let rotated = observed(&mut zone, &mut fixture, START + 10 * S);
    assert!(unread(&rotated));
    assert_eq!(sends(&script), lost_tick((3..=SHARDS).chain([1, 2]), 16));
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

struct Clocked<'a> {
    world: &'a mut super::world::World,
    script: Rc<RefCell<Script>>,
}

impl ReportSource for Clocked<'_> {
    fn latest(&mut self, host: Host) -> Result<Option<Vec<u8>>, Unreachable> {
        self.world.latest(host)
    }
}

impl InstanceSource for Clocked<'_> {
    fn instances(&mut self, zone: ZoneId) -> Result<Vec<Instance>, Unlisted> {
        self.world.instances(zone)
    }

    fn late(&mut self) -> bool {
        InstanceSource::late(self.world)
    }
}

impl VolumeSource for Clocked<'_> {
    fn volumes(&mut self, zone: ZoneId) -> Result<Vec<ListedVolume>, Unlisted> {
        self.world.volumes(zone)
    }

    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        self.world.sighted()
    }

    fn late(&mut self) -> bool {
        VolumeSource::late(self.world)
    }

    fn spent_us(&mut self) -> Option<u64> {
        Some(self.script.borrow().spent_us)
    }
}

#[test]
fn the_second_sends_of_a_tick_end_once_their_shards_reads_have_taken_half_a_tick() {
    const SHARDS: u32 = 20;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().every = Some((behind_the_census, Fault::Transport));
    script.borrow_mut().took_us = S;
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let observation = zone.observe(directory, &mut sources, START);
    assert!((0..SHARDS as usize).all(|at| failed(&observation, at) == Some(UNAVAILABLE)));
    assert_eq!(
        sends(&script),
        lost_tick(1..=SHARDS, 3),
        "each of shards 1 to 3 takes 2 s with its second send, and the third brings their sum to 6 s of a tick of 10 s"
    );
    assert_eq!(zone.resent(), 3);
    assert_eq!(script.borrow().spent_us, 24 * S);
    drop(sources);

    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().took_us = S;
    lose(&script, shard_record(SHARDS), &[Fault::Transport]);
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let observation = zone.observe(directory, &mut sources, START);
    assert!(observation.complete.store);
    assert_eq!(
        zone.resent(),
        1,
        "a read lost once behind 58 s of answered reads takes its second send"
    );
}

#[test]
fn a_survey_sends_a_read_lost_in_its_last_second_again_and_is_discarded_once_past_its_tick() {
    const SHARDS: u32 = 2;
    let gate = StandbyGate::qualified();
    let surveyed = |faults: &[Fault]| {
        let mut fixture = Fixture::new(2, SHARDS);
        let (mut zone, script) = scripted(&fixture, SHARDS);
        script.borrow_mut().lost_us = Some(S);
        let census = Key::Standbys(ZONE);
        script.borrow_mut().timed.insert(census, 17 * S / 2);
        lose(&script, shard_record(1), faults);
        let directory = Ok(fixture.directory());
        let mut sources = Clocked {
            world: &mut fixture.world,
            script: Rc::clone(&script),
        };
        let survey = zone.survey(directory, &mut sources, START);
        let spent_us = script.borrow().spent_us;
        let admitted = zone.actuate(&gate, &survey, START + spent_us, &mut fixture.world);
        let unread = failed(survey.observation(), 0);
        (zone.resent(), spent_us, unread, admitted.map(|_| ()))
    };
    assert_eq!(
        surveyed(&[Fault::Transport]),
        (1, 19 * S / 2, None, Ok(())),
        "the census answers in 8.5 s, the first send of shard 1's record is lost at 9.5 s of a tick of 10 s and its \
         second send answers at once: the survey reads the shard and acts inside its tick"
    );
    assert_eq!(
        surveyed(&[Fault::Transport, Fault::Transport]),
        (1, 21 * S / 2, Some(UNAVAILABLE), Err(Discard::Overrun)),
        "the second send runs to its deadline of 1 s as well: the survey ends at 10.5 s, past its tick, and its \
         acts are discarded"
    );
}

fn first_record(key: &Key) -> bool {
    *key == shard_record(1)
}

#[test]
fn a_record_lost_at_both_sends_is_sent_again_only_inside_the_period_of_each_later_tick() {
    const SHARDS: u32 = 2;
    let gate = StandbyGate::qualified();
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(S);
    script.borrow_mut().every = Some((first_record, Fault::Transport));
    let census = Key::Standbys(ZONE);
    let mut ticked = |now_us: u64, census_us: u64| {
        script.borrow_mut().spent_us = 0;
        script.borrow_mut().timed.insert(census, census_us);
        let directory = Ok(fixture.directory());
        let mut sources = Clocked {
            world: &mut fixture.world,
            script: Rc::clone(&script),
        };
        let survey = zone.survey(directory, &mut sources, now_us);
        let spent_us = script.borrow().spent_us;
        let admitted = zone.actuate(&gate, &survey, now_us + spent_us, &mut fixture.world);
        let observation = survey.observation();
        let unread = (failed(observation, 0), failed(observation, 1));
        (zone.resent(), spent_us, unread, admitted.map(|_| ()))
    };
    let unread = (Some(UNAVAILABLE), None);
    assert_eq!(
        ticked(START, 17 * S / 2),
        (1, 21 * S / 2, unread, Err(Discard::Overrun)),
        "the census answers in 8.5 s and both sends of shard 1's record run to their deadline of 1 s: the survey \
         ends at 10.5 s of a tick of 10 s and its acts are discarded"
    );
    for tick in 1..3 {
        assert_eq!(
            ticked(START + tick * 11 * S, 17 * S / 2),
            (0, 19 * S / 2, unread, Ok(())),
            "tick {tick}: the record's first send is lost at 9.5 s and a second send would end at 10.5 s, so the \
             survey ends inside its period with shard 1 unread and acts for shard 2"
        );
    }
    assert_eq!(
        ticked(START + 33 * S, 0),
        (1, 2 * S, unread, Ok(())),
        "the census answers at once and the record's first send is lost at 1 s: its second send ends at 2 s, \
         inside the period, and is made"
    );
}

const IMPAIRED: VolumeCondition = VolumeCondition {
    state: ListedVolumeState::InUse,
    status: VolumeStatus::Impaired,
};
const AVAILABLE: VolumeCondition = VolumeCondition {
    state: ListedVolumeState::Available,
    status: VolumeStatus::Ok,
};
const EIGHT: [&str; 8] = [
    "vol-01", "vol-02", "vol-03", "vol-04", "vol-05", "vol-06", "vol-07", "vol-08",
];

fn list(
    fixture: &mut Fixture,
    names: &[&str],
    condition: VolumeCondition,
    layout: Option<Layout>,
) -> Vec<Key> {
    let mut listed = |name: &&str| {
        let volume = VolumeId::new(name).unwrap();
        fixture.world.volumes.push(ListedVolume {
            volume,
            condition,
            attachments: Vec::new(),
            units: UNITS,
            layout,
        });
        Key::Volume(volume)
    };
    names.iter().map(&mut listed).collect()
}

/// The script assigns each key two transport faults and a duration of 1 s per send.
fn lose_slowly(script: &Rc<RefCell<Script>>, keys: &[Key]) {
    for key in keys {
        lose(script, *key, &[Fault::Transport, Fault::Transport]);
        script.borrow_mut().timed.insert(*key, S);
    }
}

/// The expected sequence starts with the two-shard tick reads. Each of the first `resent` keys in `lost` appears
/// twice consecutively.
fn slow_tick(lost: &[Key], resent: usize) -> Vec<Key> {
    let mut expected = tick_reads();
    for (at, key) in lost.iter().enumerate() {
        let copies = if at < resent { 2 } else { 1 };
        expected.extend(std::iter::repeat_n(*key, copies));
    }
    expected
}

#[test]
fn the_second_sends_of_the_lookups_of_unnamed_volumes_end_once_they_have_taken_half_a_tick() {
    for erring in [false, true] {
        let mut fixture = Fixture::new(2, 2);
        let lookups = list(&mut fixture, &EIGHT, IMPAIRED, None);
        if erring {
            let active = volume(1);
            let rows = fixture.world.volumes.iter_mut();
            let row = rows.filter(|row| row.volume == active).last().unwrap();
            row.condition = error();
        }
        let (mut zone, script) = scripted(&fixture, 2);
        lose_slowly(&script, &lookups);
        let directory = Ok(fixture.directory());
        let mut sources = Clocked {
            world: &mut fixture.world,
            script: Rc::clone(&script),
        };
        let observation = zone.observe(directory, &mut sources, START);
        assert_eq!(
            sends(&script),
            slow_tick(&lookups, 3),
            "erring {erring}: each of the first three lookups takes 2 s with its second send, and the third \
             brings their sum to 6 s of a tick of 10 s; a loop that tests the sum between its passes alone sends \
             all eight twice"
        );
        assert_eq!(zone.resent(), 3, "erring {erring}");
        assert_eq!(
            script.borrow().spent_us,
            11 * S,
            "erring {erring}: eight first sends and three second sends, 1 s each"
        );
        assert!(!observation.complete.store, "erring {erring}");
    }
}

#[test]
fn the_second_sends_of_the_restart_pass_end_once_they_have_taken_half_a_tick() {
    let mut fixture = Fixture::new(2, 2);
    let due = list(&mut fixture, &EIGHT, AVAILABLE, Some(layout()));
    let (mut zone, script) = scripted(&fixture, 2);
    lose_slowly(&script, &due);
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let survey = zone.survey(directory, &mut sources, START);
    assert!(survey.observation().complete.store);
    assert_eq!(
        sends(&script),
        slow_tick(&due, 3),
        "each of the pass's first three reads takes 2 s with its second send, and the third brings their sum to \
         6 s of a tick of 10 s; a loop that tests the sum ahead of the pass alone sends all eight twice"
    );
    assert_eq!(zone.resent(), 3);
    assert_eq!(
        script.borrow().spent_us,
        11 * S,
        "eight first sends and three second sends, 1 s each"
    );
}

#[test]
fn the_second_sends_of_the_disk_sweep_end_once_they_have_taken_half_a_tick() {
    use crate::failover::records::Reach;
    use crate::failover::zone_loop::directory::DiskEntry;
    let swept = |faults: &[Fault], lost_us: Option<u64>, surveys: u64| {
        let mut fixture = Fixture::new(2, 2);
        let volumes = EIGHT.map(|name| VolumeId::new(name).unwrap());
        let mut listed = super::directory::listing(fixture.hosts, fixture.shards);
        listed.disks = volumes
            .map(|volume| DiskEntry {
                host: crate::failover::sim::host(1),
                volume,
                reach: Reach::Instance,
                units: UNITS,
            })
            .to_vec();
        fixture.listing = Some(listed);
        let disks = volumes.map(Key::Volume);
        let (mut zone, script) = scripted(&fixture, 2);
        for disk in disks {
            lose(&script, disk, faults);
            script.borrow_mut().timed.insert(disk, S);
        }
        script.borrow_mut().lost_us = lost_us;
        let mut seen = Vec::new();
        for tick in 0..surveys {
            let directory = Ok(fixture.directory());
            let mut sources = Clocked {
                world: &mut fixture.world,
                script: Rc::clone(&script),
            };
            let survey = zone.survey(directory, &mut sources, START + tick * 10 * S);
            assert!(survey.observation().complete.store, "survey {tick}");
            let sent = sends(&script).into_iter();
            let sent: Vec<Key> = sent.filter(|key| disks.contains(key)).collect();
            seen.push((sent, zone.resent()));
        }
        (seen, disks, script.borrow().spent_us)
    };
    let (seen, disks, spent_us) = swept(&[Fault::Transport, Fault::Transport], None, 3);
    let stopped: Vec<_> = disks[..3].iter().map(|disk| (vec![*disk; 2], 1)).collect();
    assert_eq!(
        seen, stopped,
        "each disk's read is lost at both sends: a sweep ends at its first failed read, behind one second send, \
         and the next survey's sweep goes on at the disk behind it"
    );
    assert_eq!(spent_us, 6 * S, "three surveys of two sends, 1 s each");
    let (seen, disks, spent_us) = swept(&[Fault::Transport], Some(0), 2);
    let [a, b, c, d, e, f, g, h] = disks;
    assert_eq!(
        seen,
        [
            (vec![a, a, b, b, c, c, d, d, e, e, f], 5),
            (vec![g, g, h, h, f], 2)
        ],
        "each disk's first send is lost at once and its second answers in 1 s: the fifth second send brings \
         their sum to 5 s of a tick of 10 s, the sixth disk is sent once and the sweep ends there; the next \
         survey's sweep reads the two disks behind it and then that disk; a sweep with no bound sends all \
         eight twice in the first survey"
    );
    assert_eq!(spent_us, 8 * S, "eight sends that answered, 1 s each");
}

#[test]
fn a_first_send_lost_at_its_deadline_leaves_the_sum_where_its_second_send_answers() {
    const SHARDS: u32 = 6;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(S);
    for shard in 1..=SHARDS {
        lose(&script, shard_record(shard), &[Fault::Transport]);
    }
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let observation = zone.observe(directory, &mut sources, START);
    assert_eq!(
        zone.resent(),
        6,
        "each first send runs to its deadline of 1 s and each second send answers at once, so the sum stays at \
         0 s; a loop that adds the first send's second finds half of a tick of 10 s behind five such reads and \
         sends the sixth once"
    );
    assert!((0..SHARDS as usize).all(|at| failed(&observation, at).is_none()));
    assert!(observation.complete.store);
    assert_eq!(
        script.borrow().spent_us,
        6 * S,
        "six lost first sends of 1 s each, and every other send at once"
    );
}

/// Only time spent on second sends counts toward the restart pass's half-tick limit.
#[test]
fn a_second_send_is_charged_its_own_time_and_none_of_the_reads_beside_it() {
    let mut fixture = Fixture::new(2, 2);
    let lookups = list(&mut fixture, &EIGHT[..7], IMPAIRED, None);
    let due = list(&mut fixture, &["vol-0e"], AVAILABLE, Some(layout()));
    let (mut zone, script) = scripted(&fixture, 2);
    lose(&script, lookups[0], &[Fault::Transport]);
    for key in &lookups[1..] {
        script.borrow_mut().timed.insert(*key, 9 * S / 10);
    }
    lose(&script, due[0], &[Fault::Transport]);
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let survey = zone.survey(directory, &mut sources, START);
    assert!(survey.observation().complete.store);
    let mut expected = tick_reads();
    expected.push(lookups[0]);
    expected.extend(&lookups);
    expected.extend([due[0], due[0]]);
    assert_eq!(
        sends(&script),
        expected,
        "the first lookup's second send answers at once, so the restart read finds 0 s of second sends and \
         takes its own; a loop that charges the second sends with the 5.4 s of the six lookups answered beside \
         the first finds half of a tick of 10 s spent and sends the restart read once"
    );
    assert_eq!(zone.resent(), 2);
    assert_eq!(unavailable(&zone), 2);
    assert_eq!(
        script.borrow().spent_us,
        54 * S / 10,
        "six answered lookups of 0.9 s each, and every other send at once"
    );
}

fn open_receipt(fixture: &Fixture, shard: u32) {
    use crate::failover::loss::{Cause, Decision, Health, Phase, Receipt, decide};
    use crate::failover::records::ShardRecord;
    let store = AsReconciler(fixture.store.clone());
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let read = client.read::<ShardRecord>(shard_record(shard)).unwrap();
    let record = read.into_value();
    let Decision::Provision(request) = decide(&record, (record.active, Health::Lost), 0) else {
        panic!("the loss of the shard's volume provisions");
    };
    let open = Receipt {
        request,
        layout: layout(),
        attempt: 1,
        phase: Phase::Open,
        held: false,
        released: true,
        fence: None,
        cause: Cause::Loss,
        judged: None,
    };
    client.create(Key::Replacement(id(shard)), open).unwrap();
}

#[test]
fn the_receipt_of_an_issuer_the_directory_omits_lost_once_answers_at_its_second_send() {
    let mut fixture = Fixture::new(2, 2);
    open_receipt(&fixture, 2);
    let (mut zone, script) = scripted(&fixture, 2);
    let first = observed(&mut zone, &mut fixture, START);
    assert!(first.complete.store);
    sends(&script);
    let mut listed = super::directory::listing(fixture.hosts, fixture.shards);
    listed.version += 1;
    listed.shards.retain(|entry| entry.shard != id(2));
    fixture.listing = Some(listed);
    let active = volume(1);
    let rows = fixture.world.volumes.iter_mut();
    let row = rows.filter(|row| row.volume == active).last().unwrap();
    row.condition = error();
    let receipt = Key::Replacement(id(2));
    lose(&script, receipt, &[Fault::Transport]);
    let observation = observed(&mut zone, &mut fixture, START + 10 * S);
    let mut expected = vec![Key::Standbys(ZONE)];
    expected.extend(shard_reads(1));
    expected.extend([receipt, receipt]);
    assert_eq!(sends(&script), expected);
    assert_eq!(zone.resent(), 1);
    assert!(observation.complete.store && observation.answered);
}

#[test]
fn the_restart_pass_s_receipt_read_lost_once_answers_at_its_second_send() {
    use crate::failover::records::{ERA, Reach};
    let mut fixture = Fixture::new(2, 2);
    let due = VolumeId::new("vol-0e").unwrap();
    fixture.world.volumes.push(ListedVolume {
        volume: due,
        condition: condition(ListedVolumeState::Available, VolumeStatus::Ok),
        attachments: Vec::new(),
        units: UNITS,
        layout: Some(layout()),
    });
    let mut other = super::observe::reconciler(&fixture.store);
    other
        .provision(id(1), due, layout(), Reach::Shared)
        .unwrap();
    let debtor = crate::failover::sim::host(2);
    other.record_attach(due, debtor, ERA).unwrap();
    let (mut zone, script) = scripted(&fixture, 2);
    let receipt = Key::Replacement(id(1));
    script.borrow_mut().later = Some((receipt, 1, Fault::Transport));
    let survey = zone.survey(Ok(fixture.directory()), &mut fixture.world, START);
    assert!(survey.observation().complete.store);
    let mut expected = tick_reads();
    expected.extend([Key::Volume(due), receipt, receipt]);
    assert_eq!(sends(&script), expected);
    assert_eq!(zone.resent(), 1);
    assert_eq!(unavailable(&zone), 1);
}

#[test]
fn the_sum_of_the_second_sends_passes_half_a_tick_by_the_send_its_test_last_admitted() {
    const SHARDS: u32 = 7;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(0);
    for shard in 1..=SHARDS {
        lose(&script, shard_record(shard), &[Fault::Transport]);
        let answered = 9 * S / 10;
        script
            .borrow_mut()
            .timed
            .insert(shard_record(shard), answered);
    }
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let observation = zone.observe(directory, &mut sources, START);
    assert_eq!(
        zone.resent(),
        6,
        "the sixth second send starts at a sum of 4.5 s, below half of a tick of 10 s, and brings it to 5.4 s; \
         the seventh lost read finds the sum past that half"
    );
    assert!((0..6).all(|at| failed(&observation, at).is_none()));
    assert_eq!(failed(&observation, 6), Some(UNAVAILABLE));
    assert_eq!(script.borrow().spent_us, 54 * S / 10);
}

#[test]
fn a_tick_that_its_first_sends_carry_past_its_period_sends_each_lost_read_again() {
    const SHARDS: u32 = 12;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(S);
    for shard in 1..=SHARDS {
        lose(&script, shard_record(shard), &[Fault::Transport]);
    }
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let observation = zone.observe(directory, &mut sources, START);
    assert_eq!(
        script.borrow().spent_us,
        12 * S,
        "twelve first sends run to their deadline of 1 s and each second send answers at once: the tick of 10 s \
         ends at 12 s with every second send made or with none"
    );
    assert_eq!(
        zone.resent(),
        12,
        "twelve lost reads stand below the tick's sixteen second sends and the sum of their second sends is 0 s, \
         so each is sent again; the ninth first send ends at 9 s of the tick"
    );
    assert!((0..SHARDS as usize).all(|at| failed(&observation, at).is_none()));
    assert!(observation.complete.store);
}
