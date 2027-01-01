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
    calls: Vec<usize>,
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
        let (read, took_us) = self.send(key);
        self.script.borrow_mut().spent_us += took_us;
        read
    }

    fn read_all_cause(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, ReadFailure>> {
        let (read, took): (Vec<_>, Vec<u64>) = keys.iter().map(|key| self.send(key)).unzip();
        let mut script = self.script.borrow_mut();
        script.calls.push(keys.len());
        script.spent_us += took.into_iter().max().unwrap_or(0);
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

impl Scripted {
    fn send(&mut self, key: &Key) -> (Result<Option<Item>, ReadFailure>, u64) {
        let (fault, took_us) = {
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
            (fault, lost_us.unwrap_or(took_us))
        };
        let read = match fault {
            Some(fault) => Dynamo(Faulting(fault)).read_cause(key),
            None => self.inner.read_cause(key),
        };
        (read, took_us)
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

fn group_calls(order: &[u32]) -> [Vec<Key>; 4] {
    let of = |at: usize| order.iter().map(|&shard| shard_reads(shard)[at]).collect();
    [vec![Key::Standbys(ZONE)], of(0), of(1), of(2)]
}

/// The reads of a first tick over two shards, in OBSERVE-ORDER.
fn tick_reads() -> Vec<Key> {
    group_calls(&[1, 2]).concat()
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
        for lost in tick_reads() {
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
            let mut expected = Vec::new();
            for call in group_calls(&[1, 2]) {
                let again = call.contains(&lost).then_some(lost);
                expected.extend(call.into_iter().chain(again));
            }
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
    let [second, volume, receipt] = shard_reads(2);
    let expected = [Key::Standbys(ZONE), first, second, first, volume, receipt];
    assert_eq!(sends(&script), expected);
    assert_eq!(unavailable(&zone), 2);
    assert_eq!(zone.resent(), 1);
    let observation = observed(&mut zone, &mut fixture, START + 10 * S);
    assert!(observation.complete.store);
    assert_eq!(sends(&script), group_calls(&[2, 1]).concat());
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
    let order: Vec<Key> = order.map(shard_record).collect();
    let mut expected = vec![Key::Standbys(ZONE)];
    let mut left = resent;
    for call in order.chunks(16) {
        let again = &call[..left.min(call.len())];
        left -= again.len();
        expected.extend(call.iter().chain(again));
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
fn a_tick_behind_one_that_lost_each_first_send_gives_its_second_sends_to_the_shards_left_unread() {
    const SHARDS: u32 = 48;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    let mut tick = |at: u64| {
        for shard in 1..=SHARDS {
            lose(&script, shard_record(shard), &[Fault::Transport]);
        }
        let observation = observed(&mut zone, &mut fixture, START + at * 10 * S);
        let read: Vec<u32> = (1..=SHARDS)
            .filter(|&shard| failed(&observation, shard as usize - 1).is_none())
            .collect();
        let sent = sends(&script);
        let twice = |shard: &u32| {
            sent.iter()
                .filter(|key| **key == shard_record(*shard))
                .count()
                == 2
        };
        let resent: Vec<u32> = (1..=SHARDS).filter(twice).collect();
        (read, resent, zone.resent())
    };
    let low: Vec<u32> = (1..=16).collect();
    let high: Vec<u32> = (17..=32).collect();
    assert_eq!(
        tick(0),
        (low.clone(), low, 16),
        "each call of sixteen shard records loses every first send: the tick's sixteen second sends go to the \
         first call's keys, and the shards of the two calls behind it stay unread"
    );
    assert_eq!(
        tick(1),
        (high.clone(), high, 16),
        "the next tick starts at the first shard left unread, so its second sends read sixteen new shards; a \
         tick that starts one shard on, or at the first shard of the call that held it, sends them to shards \
         the tick before it read"
    );
    assert_eq!(
        script.borrow().calls.iter().max(),
        Some(&16),
        "a call of the survey holds sixteen reads at most"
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
            layout: Some(Some(layout())),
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
    for call in &group_calls(&[1, 2, 3, 4, 5])[1..] {
        expected.extend(call.iter().chain(call));
    }
    expected.extend([restart[0], restart[1], restart[0]]);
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
        for call in &group_calls(&[1, 2, 3, 4, 5])[1..] {
            expected.extend(call.iter().chain(call));
        }
        expected.extend([lookups[0], lookups[1], lookups[0]]);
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
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        self.world.latest(hosts)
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
    const SHARDS: u32 = 49;
    const LOST: [u32; 4] = [1, 17, 33, 49];
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().took_us = S;
    for shard in LOST {
        lose(
            &script,
            shard_record(shard),
            &[Fault::Transport, Fault::Transport],
        );
    }
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let observation = zone.observe(directory, &mut sources, START);
    let unread = |at: usize| failed(&observation, at) == Some(UNAVAILABLE);
    assert!(LOST.iter().all(|&shard| unread(shard as usize - 1)));
    let sent = sends(&script);
    let sent_of = |shard: u32| {
        sent.iter()
            .filter(|key| **key == shard_record(shard))
            .count()
    };
    assert_eq!(
        LOST.map(sent_of),
        [2, 2, 2, 1],
        "each group of sixteen shards loses its first shard's record at both sends, and each such read takes \
         2 s with its second send: the third brings their sum to 6 s of a tick of 10 s, and the fourth is sent \
         once"
    );
    assert_eq!(zone.resent(), 3);
    assert_eq!(
        script.borrow().spent_us,
        14 * S,
        "the census, three calls of each of three groups, the fourth group's one call and three second calls, \
         1 s each"
    );
    drop(sources);

    const SLOW: u32 = 20;
    let mut fixture = Fixture::new(2, SLOW);
    let (mut zone, script) = scripted(&fixture, SLOW);
    script.borrow_mut().took_us = 3 * S;
    lose(&script, shard_record(SLOW), &[Fault::Transport]);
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
        "a read lost once behind 12 s of answered calls takes its second send"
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

#[test]
fn a_call_of_second_sends_passes_over_a_record_lost_in_the_tick_before_and_sends_the_other() {
    let census = Key::Standbys(ZONE);
    let [free, held] = [shard_record(1), shard_record(2)];
    let [_, volume_of_1, receipt_of_1] = shard_reads(1);
    let mut fixture = Fixture::new(2, 2);
    let (mut zone, script) = scripted(&fixture, 2);
    script.borrow_mut().timed.insert(free, S);
    let mut ticked = |tick: u64, census_us: u64, lost: &[(Key, usize)]| {
        for &(key, times) in lost {
            lose(&script, key, &vec![Fault::Transport; times]);
        }
        script.borrow_mut().spent_us = 0;
        script.borrow_mut().timed.insert(census, census_us);
        let directory = Ok(fixture.directory());
        let mut sources = Clocked {
            world: &mut fixture.world,
            script: Rc::clone(&script),
        };
        let observation = zone.observe(directory, &mut sources, START + tick * 11 * S);
        let unread = (failed(&observation, 0), failed(&observation, 1));
        let spent_us = script.borrow().spent_us;
        (sends(&script), zone.resent(), spent_us, unread)
    };
    let unread = (None, Some(UNAVAILABLE));
    assert_eq!(
        ticked(0, 17 * S / 2, &[(held, 2)]),
        (
            vec![census, free, held, held, volume_of_1, receipt_of_1],
            1,
            19 * S / 2,
            unread
        ),
        "premise: shard 2's record is lost at both sends of the first tick"
    );
    assert_eq!(
        ticked(1, 17 * S / 2, &[(held, 1), (free, 1)]),
        (
            vec![census, held, free, free, volume_of_1, receipt_of_1],
            1,
            21 * S / 2,
            unread
        ),
        "one call loses both records at 9.5 s of a tick of 10 s, 1 s behind its start: the call of second sends \
         holds shard 1's record alone. A loop that ends its second sends at the record it holds back leaves \
         shard 1 unread, and one that reads the held record's own send, which was lost at once, in the place of \
         the call's 1 s sends that record again"
    );
    let mut whole = vec![census, free, held, held];
    whole.extend([
        volume_of_1,
        shard_reads(2)[1],
        receipt_of_1,
        shard_reads(2)[2],
    ]);
    assert_eq!(
        ticked(2, 0, &[(held, 1)]),
        (whole, 1, S, (None, None)),
        "the next tick's call loses the record at 1 s, so a second call as long ends inside the period: the \
         held record is sent again and answers"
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
            layout: layout.map(Some),
        });
        Key::Volume(volume)
    };
    names.iter().map(&mut listed).collect()
}

fn seventeen() -> Vec<String> {
    (1..=17).map(|number| format!("vol-{number:02x}")).collect()
}

fn listed(
    fixture: &mut Fixture,
    names: &[String],
    condition: VolumeCondition,
    layout: Option<Layout>,
) -> Vec<Key> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    list(fixture, &names, condition, layout)
}

fn lose_twice_at(script: &Rc<RefCell<Script>>, keys: &[Key], took_us: u64) {
    for key in keys {
        lose(script, *key, &[Fault::Transport, Fault::Transport]);
        script.borrow_mut().timed.insert(*key, took_us);
    }
}

fn edge_tick(keys: &[Key]) -> Vec<Key> {
    let mut expected = tick_reads();
    expected.extend(&keys[..16]);
    expected.extend([keys[0], keys[16]]);
    expected
}

#[test]
fn the_second_sends_of_the_lookups_of_unnamed_volumes_end_once_they_have_taken_half_a_tick() {
    for erring in [false, true] {
        let mut fixture = Fixture::new(2, 2);
        let lookups = listed(&mut fixture, &seventeen(), IMPAIRED, None);
        if erring {
            let active = volume(1);
            let rows = fixture.world.volumes.iter_mut();
            let row = rows.filter(|row| row.volume == active).last().unwrap();
            row.condition = error();
        }
        let (mut zone, script) = scripted(&fixture, 2);
        lose_twice_at(&script, &lookups[..1], 3 * S);
        lose_twice_at(&script, &lookups[16..], S);
        let directory = Ok(fixture.directory());
        let mut sources = Clocked {
            world: &mut fixture.world,
            script: Rc::clone(&script),
        };
        let observation = zone.observe(directory, &mut sources, START);
        assert_eq!(
            sends(&script),
            edge_tick(&lookups),
            "erring {erring}: the first of the seventeen lookups takes 6 s with its second send, past half of a \
             tick of 10 s, and the seventeenth, lost in the second call at 7 s of the tick in a send of 1 s, is \
             sent once; a loop that tests the sum between its passes alone sends the seventeenth twice"
        );
        assert_eq!(zone.resent(), 1, "erring {erring}");
        assert_eq!(
            script.borrow().spent_us,
            7 * S,
            "erring {erring}: the first call and its second call, 3 s each, and the second call of 1 s"
        );
        assert!(!observation.complete.store, "erring {erring}");
    }
}

#[test]
fn the_second_sends_of_the_restart_pass_end_once_they_have_taken_half_a_tick() {
    let mut fixture = Fixture::new(2, 2);
    let due = listed(&mut fixture, &seventeen(), AVAILABLE, Some(layout()));
    let (mut zone, script) = scripted(&fixture, 2);
    lose_twice_at(&script, &due[..1], 3 * S);
    lose_twice_at(&script, &due[16..], S);
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let survey = zone.survey(directory, &mut sources, START);
    assert!(survey.observation().complete.store);
    assert_eq!(
        sends(&script),
        edge_tick(&due),
        "the first of the pass's seventeen reads takes 6 s with its second send, past half of a tick of 10 s, \
         and the seventeenth, lost in the second call at 7 s of the tick in a send of 1 s, is sent once; a \
         loop that tests the sum ahead of the pass alone sends the seventeenth twice"
    );
    assert_eq!(zone.resent(), 1);
    assert_eq!(
        script.borrow().spent_us,
        7 * S,
        "the first call and its second call, 3 s each, and the second call of 1 s"
    );
}

type Arm = dyn Fn(&Rc<RefCell<Script>>, &[Key]);

#[test]
fn the_second_sends_of_the_disk_sweep_end_once_they_have_taken_half_a_tick() {
    use crate::failover::records::Reach;
    use crate::failover::zone_loop::directory::DiskEntry;
    let swept = |names: &[String], arm: &Arm, surveys: u64| {
        let mut fixture = Fixture::new(2, 2);
        let volumes: Vec<VolumeId> = (names.iter())
            .map(|name| VolumeId::new(name).unwrap())
            .collect();
        let mut listed = super::directory::listing(fixture.hosts, fixture.shards);
        listed.disks = (volumes.iter())
            .map(|&volume| DiskEntry {
                host: crate::failover::sim::host(1),
                volume,
                reach: Reach::Instance,
                units: UNITS,
            })
            .collect();
        fixture.listing = Some(listed);
        let disks: Vec<Key> = volumes.into_iter().map(Key::Volume).collect();
        let (mut zone, script) = scripted(&fixture, 2);
        arm(&script, &disks);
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
    let eight: Vec<String> = EIGHT.iter().map(|name| (*name).to_owned()).collect();
    let (seen, disks, spent_us) =
        swept(&eight, &|script, disks| lose_twice_at(script, disks, S), 3);
    let twice = [&disks[..], &disks[..]].concat();
    let behind = [&disks[1..], &disks[..1]].concat();
    assert_eq!(
        seen,
        [(twice, 8), (behind, 0), (Vec::new(), 0)],
        "each disk's read is lost at both sends of the first survey: its sweep ends at its first failed read, \
         and the next survey's sweep goes on at the disk behind it and reads that disk last"
    );
    assert_eq!(
        spent_us,
        3 * S,
        "two calls of the first survey and one of the second, 1 s each"
    );
    let slow = |script: &Rc<RefCell<Script>>, disks: &[Key]| {
        script.borrow_mut().lost_us = Some(0);
        lose(script, disks[0], &[Fault::Transport]);
        script.borrow_mut().timed.insert(disks[0], 6 * S);
        lose(script, disks[16], &[Fault::Transport]);
    };
    let (seen, disks, spent_us) = swept(&seventeen(), &slow, 2);
    let mut first = disks[..16].to_vec();
    first.extend([disks[0], disks[16]]);
    assert_eq!(
        seen,
        [(first, 1), (vec![disks[16]], 0)],
        "the first disk's first send is lost at once and its second answers in 6 s, past half of a tick of \
         10 s: the seventeenth disk, in the second call, is sent once and the sweep ends there; the next \
         survey's sweep reads that disk alone; a sweep with no bound sends the seventeenth twice in the first \
         survey"
    );
    assert_eq!(spent_us, 6 * S, "the one second send that answered in 6 s");
}

#[test]
fn a_first_send_lost_at_its_deadline_leaves_the_sum_where_its_second_send_answers() {
    const SHARDS: u32 = 81;
    const LOST: [u32; 6] = [1, 17, 33, 49, 65, 81];
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(S);
    for shard in LOST {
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
        "each of the six groups loses one first send, which runs to its deadline of 1 s, and each second send \
         answers at once, so the sum stays at 0 s; a loop that adds the first send's second finds half of a \
         tick of 10 s behind five such reads and sends the sixth once"
    );
    assert!((0..SHARDS as usize).all(|at| failed(&observation, at).is_none()));
    assert!(observation.complete.store);
    assert_eq!(
        script.borrow().spent_us,
        6 * S,
        "six calls with a lost first send of 1 s each, and every other call at once"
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
    script.borrow_mut().timed.insert(lookups[1], 10 * S);
    lose(&script, due[0], &[Fault::Transport]);
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(&script),
    };
    let survey = zone.survey(directory, &mut sources, START);
    assert!(survey.observation().complete.store);
    let mut expected = tick_reads();
    expected.extend(&lookups);
    expected.extend([lookups[0], due[0], due[0]]);
    assert_eq!(
        sends(&script),
        expected,
        "the first lookup's second send answers at once, so the restart read finds 0 s of second sends and \
         takes its own; a loop that charges the second send with the 10 s of the call that lost the lookup's \
         first send finds half of a tick of 10 s spent and sends the restart read once"
    );
    assert_eq!(zone.resent(), 2);
    assert_eq!(unavailable(&zone), 2);
    assert_eq!(
        script.borrow().spent_us,
        10 * S,
        "the call of the seven lookups takes the 10 s of its slowest, and every other call answers at once"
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
        layout: Some(Some(layout())),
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
    const SHARDS: u32 = 97;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(0);
    for shard in (1..=SHARDS).step_by(16) {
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
        "each of the seven groups loses its first shard's record once, and its second send answers in 0.9 s: \
         the sixth second send starts at a sum of 4.5 s, below half of a tick of 10 s, and brings it to 5.4 s; \
         the seventh lost read finds the sum past that half"
    );
    assert!((0..96).all(|at| failed(&observation, at).is_none()));
    assert_eq!(failed(&observation, 96), Some(UNAVAILABLE));
    assert_eq!(script.borrow().spent_us, 54 * S / 10);
}

#[test]
fn a_tick_that_its_first_sends_carry_past_its_period_sends_each_lost_read_again() {
    const SHARDS: u32 = 64;
    let mut fixture = Fixture::new(2, SHARDS);
    let (mut zone, script) = scripted(&fixture, SHARDS);
    script.borrow_mut().lost_us = Some(S);
    for first in (1..=SHARDS).step_by(16) {
        let lost = [
            shard_record(first),
            Key::Volume(volume(first + 1)),
            Key::Replacement(id(first + 2)),
        ];
        for key in lost {
            lose(&script, key, &[Fault::Transport]);
        }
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
        "each of the three calls of four groups holds one first send that runs to its deadline of 1 s, and each \
         second send answers at once: the tick of 10 s ends at 12 s with every second send made or with none"
    );
    assert_eq!(
        zone.resent(),
        12,
        "twelve lost reads stand below the tick's sixteen second sends and the sum of their second sends is 0 s, \
         so each is sent again; the ninth call ends at 9 s of the tick"
    );
    assert!((0..SHARDS as usize).all(|at| failed(&observation, at).is_none()));
    assert!(observation.complete.store);
}
