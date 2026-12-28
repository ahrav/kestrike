use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::failover::attachments::Unlisted;
use crate::failover::reconcile::Reconciler;
use crate::failover::records::Host;
use crate::failover::records::{Namespace, VolumeId};
use crate::failover::sim::layout;
use crate::failover::standbys::Zone as ZoneId;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::directory::DiskEntry;
use crate::failover::zone_loop::evidence::Instance;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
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
            script.spent_us += script.took_us;
            let next = script.next.get_mut(key).and_then(VecDeque::pop_front);
            let every = (script.every.as_ref()).filter(|(admits, _)| admits(key));
            later
                .or(next)
                .or_else(|| every.map(|(_, fault)| fault.clone()))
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

const BATCH: [&str; 5] = ["vol-0b1", "vol-0b2", "vol-0b3", "vol-0b4", "vol-0b5"];

fn batch() -> [VolumeId; 5] {
    BATCH.map(|name| VolumeId::new(name).unwrap())
}

fn list(fixture: &mut Fixture, status: (ListedVolumeState, VolumeStatus), tagged: bool) {
    for volume in batch() {
        fixture.world.volumes.push(ListedVolume {
            volume,
            condition: condition(status.0, status.1),
            attachments: Vec::new(),
            units: UNITS,
            layout: tagged.then(layout),
        });
    }
}

fn erring(fixture: &mut Fixture) {
    let active = volume(1);
    let rows = fixture.world.volumes.iter_mut();
    let row = rows.filter(|row| row.volume == active).last().unwrap();
    row.condition = error();
}

fn batch_survey(
    (zone, script): (&mut Zone, &Rc<RefCell<Script>>),
    fixture: &mut Fixture,
    lost: &[Key],
    now_us: u64,
) -> (u32, Vec<Key>) {
    for key in lost {
        lose(script, *key, &[Fault::Transport, Fault::Transport]);
    }
    sends(script);
    script.borrow_mut().took_us = S;
    let directory = Ok(fixture.directory());
    let mut sources = Clocked {
        world: &mut fixture.world,
        script: Rc::clone(script),
    };
    zone.survey(directory, &mut sources, now_us);
    let sent = sends(script);
    let from = sent.iter().position(|key| *key == lost[0]);
    (zone.resent(), sent[from.unwrap_or(sent.len())..].to_vec())
}

fn bounded(lost: &[Key]) -> (u32, Vec<Key>) {
    let twice = lost[..3].iter().flat_map(|key| [*key; 2]);
    (3, twice.chain(lost[3..].iter().copied()).collect())
}

#[test]
fn the_second_sends_of_a_tick_end_inside_a_batch_once_its_reads_have_taken_half_a_tick() {
    let volumes = batch().map(Key::Volume);
    let impaired = (ListedVolumeState::InUse, VolumeStatus::Impaired);

    let mut fixture = Fixture::new(2, 2);
    list(&mut fixture, impaired, false);
    let (mut zone, script) = scripted(&fixture, 2);
    let counted = batch_survey((&mut zone, &script), &mut fixture, &volumes, START);
    assert_eq!(
        counted,
        bounded(&volumes),
        "the count of unnamed volumes: two sends of 1 s for each of three reads take 6 s of a tick of 10 s"
    );

    let mut fixture = Fixture::new(2, 2);
    list(&mut fixture, impaired, false);
    erring(&mut fixture);
    let (mut zone, script) = scripted(&fixture, 2);
    let looked_up = batch_survey((&mut zone, &script), &mut fixture, &volumes, START);
    assert_eq!(
        looked_up,
        bounded(&volumes),
        "the lookup of unnamed volumes"
    );

    let mut fixture = Fixture::new(2, 6);
    (2..=6).for_each(|shard| open_receipt(&fixture, shard));
    let (mut zone, script) = scripted(&fixture, 6);
    assert!(observed(&mut zone, &mut fixture, START).complete.store);
    let mut listed = super::directory::listing(fixture.hosts, fixture.shards);
    listed.version += 1;
    listed.shards.retain(|entry| entry.shard == id(1));
    fixture.listing = Some(listed);
    erring(&mut fixture);
    let receipts: Vec<Key> = (2..=6).map(|shard| Key::Replacement(id(shard))).collect();
    let issuers = batch_survey(
        (&mut zone, &script),
        &mut fixture,
        &receipts,
        START + 10 * S,
    );
    assert_eq!(
        issuers,
        bounded(&receipts),
        "the receipts of issuers the directory omits"
    );

    let mut fixture = Fixture::new(2, 2);
    list(
        &mut fixture,
        (ListedVolumeState::Available, VolumeStatus::Ok),
        true,
    );
    let (mut zone, script) = scripted(&fixture, 2);
    let restart = batch_survey((&mut zone, &script), &mut fixture, &volumes, START);
    assert_eq!(restart, bounded(&volumes), "the restart read");

    let mut fixture = Fixture::new(2, 2);
    let mut listed = super::directory::listing(fixture.hosts, fixture.shards);
    listed.disks = Vec::from(batch().map(|volume| DiskEntry {
        host: crate::failover::sim::host(2),
        volume,
        reach: crate::failover::records::Reach::Instance,
        units: UNITS,
    }));
    fixture.listing = Some(listed);
    let (mut zone, script) = scripted(&fixture, 2);
    let disks = batch_survey((&mut zone, &script), &mut fixture, &volumes, START);
    assert_eq!(disks, bounded(&volumes), "the records of the listed disks");
}
