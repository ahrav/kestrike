//! Replacing an unfenced generation requires the reconciler to order its read of coverage page 0 against the
//! first owner's fence write.
//!
//! Each case runs with sealing off and on. With sealing off, the reconciler bases replacement on its reads of
//! the shard record and page 0. With sealing on, it also writes page 0 at the version it read, with the next
//! generation at epoch zero as the fence.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::admission::AdmissionError;
use super::attachments::{ControlPlane, InstanceId};
use super::fresh::tests::{
    Card, Log, Records, fresh_of, holder, plane, records, shard_now, shard_record, store,
    volume_record,
};
use super::fresh::{Activated, Check, Device, FENCE_ROUNDS, LocalRecords, Refusals, Refused};
use super::identity::{Exhid, Key as ReservationKey};
use super::loss::tests::{Plant, with_plant};
use super::loss::{Cause, Phase, Receipt, Request, WriterHeld};
use super::poll::Holder;
use super::reconcile::{
    Displacement, Fence, Flip, OperatorRelease, PageZero, ReconcileError, Reconciler, Settle,
    StandbyGate,
};
use super::record::{Binding, LocalRecord};
use super::records::{
    CodecError, CoveragePage, PageFormat, ShardRecord, SuccessorRule, VolumeRecord,
};
use super::restart::{self, Failed};
use super::retire::Target;
use super::sim::{Plane, layout};
use crate::failover::evidence::Pair;
use crate::net::ownership::ShardGeneration;
use crate::storage::activation::{Activation, RECORD_LEN};
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::page_coverage::{
    Entry, FenceRefused, Interval, Progress, Withdraw, decode_entries, encode_entries,
};
use crate::storage::store::sim::{Arm, MemLog, Point, Shared, hooked};
use crate::storage::store::{Client, Key, Outcome, Read, Refusal, Store, StoreError};
use crate::storage::store_tests::{client, shard};
use crate::storage::{CacheVersion, Crc32c, Fenced, session_at};

const GENERATION: u64 = 3;
const EARLIER: u64 = (2 << 32) | 2;
const OWN: u64 = (GENERATION << 32) | 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sealing {
    Off,
    On,
}

const BOTH: [Sealing; 2] = [Sealing::Off, Sealing::On];

fn seal_over(generation: u64) -> u64 {
    (generation + 1) << 32
}

fn entry(version: u64) -> Entry {
    let version = CacheVersion(version);
    ([0; 32], Interval::new(version, version).unwrap())
}

const OLD: u64 = 5;
const NEW: u64 = 9;
const LATER: u64 = 13;

fn page_key() -> Key {
    Key::Page(shard(), 0)
}

fn page_now(store: &Shared) -> CoveragePage {
    let stored = store.0.borrow().current(&page_key()).cloned().unwrap();
    <CoveragePage as super::records::Record>::decode(&stored.value).unwrap()
}

fn versions(store: &Shared) -> [u64; 2] {
    let held = store.0.borrow();
    [Key::Shard(shard()), page_key()].map(|key| held.current(&key).unwrap().version.get())
}

fn completed() -> Shared {
    let record = shard_record(0);
    let active = VolumeRecord {
        shard: Some(record.shard),
        ..volume_record()
    };
    let store = store(record, active);
    let mut seed = client(&store);
    let page = seed.read::<CoveragePage>(page_key()).unwrap();
    let served = CoveragePage {
        fence: EARLIER,
        saturated: false,
        entries: encode_entries(&[entry(OLD)]),
        ..CoveragePage::default()
    };
    seed.replace(&page, served).unwrap();
    let made = Receipt {
        request: Request {
            namespace: record.namespace,
            shard: record.shard,
            generation: record.generation,
        },
        layout: layout(),
        attempt: 1,
        phase: Phase::Created(record.active),
        held: false,
        released: false,
        fence: None,
        judged: None,
        cause: Cause::Loss,
    };
    seed.create(Key::Replacement(shard()), made).unwrap();
    store
}

fn start(store: &Shared) -> Result<Option<Receipt>, ReconcileError> {
    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let at = (shard(), Target::of(&shard_now(store)));
    let started = reconciler(store).unfenced_exit(&gate, &release, at, false, layout());
    started.map(|read| read.map(|read| read.value().clone()))
}

fn receipt_now(store: &Shared) -> Read<Receipt> {
    client(store).read(Key::Replacement(shard())).unwrap()
}

fn replaced() -> (Shared, Option<WriterHeld>) {
    let raised = (!super::loss::causes_written()).then(WriterHeld::caused);
    let store = completed();
    let open = start(&store)
        .unwrap()
        .expect("a replaced, unfenced generation");
    let created = Receipt {
        phase: Phase::Created(shard_now(&store).spare.unwrap().0),
        ..open
    };
    client(&store)
        .replace(&receipt_now(&store), created)
        .unwrap();
    (store, raised)
}

fn reconciler(store: &Shared) -> Reconciler<Shared, MemLog> {
    Reconciler::new(client(store))
}

fn seal_through(store: impl Store, at: &Shared) -> Result<PageZero, ReconcileError> {
    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let record = shard_now(at);
    let spare = record.spare.unwrap_or((record.active, record.owner));
    let client = Client::open(store, MemLog::default()).unwrap();
    Reconciler::new(client).seal(&gate, &release, (shard(), Target::of(&record)), spare)
}

fn seal(store: &Shared) -> Result<PageZero, ReconcileError> {
    seal_through(store.clone(), store)
}

fn witness(store: &Shared) -> Result<Displacement, ReconcileError> {
    let record = shard_now(store);
    let (target, spare) = (Target::of(&record), record.spare.unwrap());
    reconciler(store).displacement(&StandbyGate::qualified(), shard(), target, spare, &[], &[])
}

fn judged(store: &Shared, sealing: Sealing) -> Displacement {
    let step = || (seal(store), witness(store));
    let (sealed, witness) = match sealing {
        Sealing::On => step(),
        Sealing::Off => with_plant(Plant::SkipsSeal, step),
    };
    assert_eq!(sealed, Ok(PageZero::Sealed));
    witness.unwrap()
}

fn detach(plane: &mut Plane) {
    let volume = holder().volume;
    plane.listed.remove(&volume);
    for _ in 0..2 {
        assert_eq!(plane.attachments(&volume), Ok(Vec::new()));
    }
}

fn flip(store: &Shared, witness: &Displacement) -> Result<Flip, ReconcileError> {
    flip_through(store.clone(), witness)
}

fn flip_through(store: impl Store, witness: &Displacement) -> Result<Flip, ReconcileError> {
    let listings = witness.emptied([1, 2]);
    let timing = Settle {
        requested: 0,
        settle: 1,
    };
    let fence = Fence {
        witness,
        listings: &listings,
        timing,
    };
    let client = Client::open(store, MemLog::default()).unwrap();
    Reconciler::new(client).flip_to(&StandbyGate::qualified(), fence)
}

fn flips(store: &Shared, witness: &Displacement) {
    assert!(matches!(flip(store, witness), Ok(Flip::Flipped(_))));
}

struct Host {
    plane: Plane,
    log: Log,
    card: Card,
    local: Records,
}

impl Host {
    fn new() -> Self {
        let log = Log::default();
        Self {
            plane: plane(),
            card: Card::new(&log),
            local: records(&log),
            log,
        }
    }

    fn acquire(&mut self, store: impl Store) -> Result<Activated, Refused> {
        let mut client = Client::open(store, MemLog::default()).unwrap();
        fresh_of(shard(), holder()).run(
            &mut client,
            &mut self.plane,
            &mut self.local,
            &mut self.card,
            &mut Refusals::default(),
        )
    }

    fn restart(&mut self, store: &Shared) -> Result<restart::Restarted, restart::Refused> {
        restart::tests::restart_of(shard(), holder()).run(
            &mut client(store),
            &self.local,
            &mut self.card,
        )
    }

    fn commands(&self) -> Vec<&'static str> {
        self.log.borrow().clone()
    }
}

fn behind_page_read(
    store: &Shared,
    sealing: Sealing,
) -> (impl Store + use<>, Rc<RefCell<Option<Displacement>>>) {
    let kept = Rc::new(RefCell::new(None));
    let (inner, slot) = (store.clone(), kept.clone());
    let hook = hooked(store, page_key(), Point::BeforeWrite, move || {
        *slot.borrow_mut() = Some(judged(&inner, sealing));
    });
    (hook, kept)
}

fn invalidate(store: &Shared, owner: &mut Activated, version: u64) -> Result<Progress, Withdraw> {
    owner
        .fencing
        .cover_page(&mut client(store), &[entry(version)])
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broken {
    Displaced,
    Detached,
    Lost,
}

fn safe(
    store: &Shared,
    plane: &mut Plane,
    serving: &[&Activated],
    acknowledged: &[u64],
) -> Result<(), Broken> {
    let record = shard_now(store);
    let serving = serving
        .iter()
        .filter(|owner| owner.fencing.coverage().is_some());
    for owner in serving.clone() {
        let session = owner.session();
        if session.generation() != record.generation || session.active() != record.active {
            return Err(Broken::Displaced);
        }
        if plane.attachments(&session.active()) == Ok(Vec::new()) {
            return Err(Broken::Detached);
        }
    }
    let page = page_now(store);
    let stored = decode_entries(&page.entries).unwrap();
    for &version in acknowledged {
        let (key, interval) = entry(version);
        let held = |(other, on): &Entry| {
            *other == key && on.low() <= interval.low() && interval.high() <= on.high()
        };
        if !page.saturated && !stored.iter().any(held) {
            return Err(Broken::Lost);
        }
        for owner in serving.clone() {
            let coverage = owner.fencing.coverage().unwrap();
            if !coverage.covers(&key, interval.high()) {
                return Err(Broken::Lost);
            }
        }
    }
    Ok(())
}

struct Shelf(Option<LocalRecord>);

impl LocalRecords for Shelf {
    fn persist(
        &mut self,
        holder: &Holder,
        _: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        let binding = Binding {
            instance: holder.instance.as_str().to_owned(),
            volume: holder.volume.as_str().to_owned(),
            attachment: "attach-successor".to_owned(),
        };
        let made = || LocalRecord::fresh(binding, key, || Some([12; 16])).unwrap();
        Ok(self.0.get_or_insert_with(made).clone())
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        Ok(())
    }
}

fn succeed(store: &Shared) -> (Activated, Plane) {
    let record = shard_now(store);
    let successor = Holder {
        volume: record.active,
        host: record.owner,
        instance: InstanceId::new("i-0c0c0c0c0c0c0c0c0").unwrap(),
    };
    let listed = vec![successor.instance.as_str().to_owned()];
    let mut plane = Plane {
        listed: BTreeMap::from([(successor.volume, listed)]),
        down: 0,
    };
    let log = Log::default();
    let mut card = Card::new(&log);
    card.own = None;
    let activated = fresh_of(shard(), successor)
        .run(
            &mut client(store),
            &mut plane,
            &mut Shelf(None),
            &mut card,
            &mut Refusals::default(),
        )
        .unwrap();
    (activated, plane)
}

fn sealed_refusal() -> Refused {
    let fence = seal_over(GENERATION);
    Refused {
        check: Check::Fence(Withdraw::NewerFence { page: 0, fence }),
        flip: None,
    }
}

fn served_by_successor(store: &Shared) {
    let (mut successor, mut plane) = succeed(store);
    assert_eq!(successor.session().generation().get(), GENERATION + 1);
    let serving = [&successor];
    assert_eq!(safe(store, &mut plane, &serving, &[OLD]), Ok(()));
    assert_eq!(invalidate(store, &mut successor, LATER), Ok(Progress::Done));
    let serving = [&successor];
    assert_eq!(safe(store, &mut plane, &serving, &[OLD, LATER]), Ok(()));
    assert_eq!(page_now(store).fence, ((GENERATION + 1) << 32) | 2);
}

#[test]
fn a_fence_and_its_acknowledged_invalidate_land_behind_the_step_s_last_read() {
    for sealing in BOTH {
        let (store, _raised) = replaced();
        let mut host = Host::new();
        let (hook, kept) = behind_page_read(&store, sealing);
        let acquired = host.acquire(hook);
        let read = kept.take().expect("the owner reached its fence write");
        match sealing {
            Sealing::Off => {
                let mut owner = acquired.unwrap();
                assert_eq!(page_now(&store).fence, OWN);
                assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
                detach(&mut host.plane);
                let held = [&owner];
                assert_eq!(
                    safe(&store, &mut host.plane, &held, &[OLD, NEW]),
                    Err(Broken::Detached)
                );
                assert_eq!(
                    flip(&store, &read),
                    Err(ReconcileError::Conflict),
                    "the owner's close moved the record behind the step's reads"
                );
                assert_eq!(
                    safe(&store, &mut host.plane, &held, &[OLD, NEW]),
                    Err(Broken::Detached),
                    "with no seal the step detaches the volume of an owner that serves"
                );
            }
            Sealing::On => {
                let refused = acquired.unwrap_err();
                assert!(refused.check.restarts());
                assert_eq!(refused, sealed_refusal());
                assert_eq!(shard_now(&store).attempts, 1);
                detach(&mut host.plane);
                flips(&store, &read);
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_flip_behind_the_bump_is_refused_and_its_retry_stands_behind_the_seal_alone() {
    for sealing in BOTH {
        let (store, _raised) = replaced();
        let mut host = Host::new();
        let first = judged(&store, sealing);
        let early = Rc::new(RefCell::new(None));
        let (inner, slot) = (store.clone(), early.clone());
        let behind_bump = move || *slot.borrow_mut() = Some(flip(&inner, &first));
        host.card.on = Some(("host", Box::new(behind_bump)));
        let (hook, kept) = behind_page_read(&store, sealing);
        let acquired = host.acquire(hook);
        assert_eq!(early.take(), Some(Err(ReconcileError::Stale)));
        let again = kept.take();
        detach(&mut host.plane);
        match sealing {
            Sealing::Off => {
                let again = again.expect("the owner reached its fence write");
                let mut owner = acquired.unwrap();
                assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
                assert_eq!(
                    flip(&store, &again),
                    Err(ReconcileError::Conflict),
                    "the bump refused the first flip and the close refuses its retry"
                );
                assert_eq!(
                    safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
                    Err(Broken::Detached)
                );
            }
            Sealing::On => {
                assert!(again.is_none());
                assert_eq!(acquired.unwrap_err(), sealed_refusal());
                flips(&store, &witness(&store).unwrap());
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_bump_behind_the_flip_is_refused_ahead_of_every_device_command() {
    for sealing in BOTH {
        let (store, _raised) = replaced();
        let mut host = Host::new();
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            let read = judged(&inner, sealing);
            flips(&inner, &read);
        });
        let refused = host.acquire(hook).unwrap_err();
        let condition = StoreError::Refused(Refusal::Condition);
        assert_eq!(
            (refused.check, refused.flip),
            (Check::Bump(condition), None)
        );
        assert_eq!(host.commands(), ["record"]);
        let record = shard_now(&store);
        assert_eq!(
            (record.generation.get(), record.attempts),
            (GENERATION + 1, 0)
        );
        assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
        served_by_successor(&store);
    }
}

#[test]
fn a_return_behind_the_detach_is_refused_by_the_listing_and_then_by_the_seal() {
    for sealing in BOTH {
        let (store, _raised) = replaced();
        let mut host = Host::new();
        let read = judged(&store, sealing);
        detach(&mut host.plane);
        let unlisted = host.acquire(store.clone()).unwrap_err();
        assert_eq!((unlisted.check, unlisted.flip), (Check::Unobserved, None));
        assert!(host.commands().is_empty());
        assert_eq!(versions(&store)[0], read.shard_version().get());
        host.plane = plane();
        let (hook, kept) = behind_page_read(&store, sealing);
        let acquired = host.acquire(hook);
        let again = kept.take();
        match sealing {
            Sealing::Off => {
                let again = again.expect("the owner reached its fence write");
                let mut owner = acquired.unwrap();
                assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
                assert_eq!(
                    flip(&store, &again),
                    Err(ReconcileError::Conflict),
                    "the close of the returned owner refuses the step's flip"
                );
                assert_eq!(
                    safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
                    Ok(()),
                    "the returned owner serves on its attached volume"
                );
            }
            Sealing::On => {
                assert!(again.is_none());
                assert_eq!(acquired.unwrap_err(), sealed_refusal());
                let again = witness(&store).unwrap();
                let held = host.restart(&store).unwrap_err();
                let fence = seal_over(GENERATION);
                let withdraw = Withdraw::NewerFence { page: 0, fence };
                assert_eq!(
                    (held.check, held.flip),
                    (
                        restart::Check::Coverage(FenceRefused::Fence(withdraw)),
                        None
                    )
                );
                let record = shard_now(&store);
                assert_eq!((record.attempts, record.checkpoint), (2, None));
                assert_eq!(flip(&store, &again), Err(ReconcileError::Stale));
                flips(&store, &witness(&store).unwrap());
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn two_steps_that_both_begin_seal_once_and_flip_once() {
    let (store, _raised) = replaced();
    let mut host = Host::new();
    let unsealed = versions(&store)[1];
    let other = Rc::new(RefCell::new(None));
    let (inner, slot) = (store.clone(), other.clone());
    let racing = hooked(&store, page_key(), Point::BeforeWrite, move || {
        *slot.borrow_mut() = Some(seal(&inner));
    });
    let condition = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    assert_eq!(seal_through(racing, &store), Err(condition));
    assert_eq!(other.take(), Some(Ok(PageZero::Sealed)));
    assert_eq!(page_now(&store).fence, seal_over(GENERATION));
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
    assert_eq!(versions(&store)[1], unsealed + 1);
    assert_eq!(host.acquire(store.clone()).unwrap_err(), sealed_refusal());
    detach(&mut host.plane);
    let (first, second) = (witness(&store).unwrap(), witness(&store).unwrap());
    flips(&store, &first);
    assert_eq!(flip(&store, &second), Ok(Flip::Past));
    assert_eq!(shard_now(&store).generation.get(), GENERATION + 1);
    assert_eq!(versions(&store)[1], unsealed + 1);
    served_by_successor(&store);

    let (store, _raised) = replaced();
    let mut host = Host::new();
    let (hook, kept) = behind_page_read(&store, Sealing::Off);
    let mut owner = host.acquire(hook).unwrap();
    let first = kept.take().expect("the owner reached its fence write");
    assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
    assert_eq!(seal(&store), Ok(PageZero::Fenced));
    assert_eq!(
        flip(&store, &first),
        Err(ReconcileError::Conflict),
        "the owner's close refuses the flip of the step that read page 0 ahead of its fence"
    );
    assert_eq!(
        safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
        Ok(()),
        "the owner that both steps met serves on"
    );
}

#[test]
fn a_flip_that_fails_behind_the_seal_is_retried_until_it_stands() {
    let (store, _raised) = replaced();
    let mut host = Host::new();
    let read = judged(&store, Sealing::On);
    let unknown = ReconcileError::Store(StoreError::Unknown);
    let inner = store.clone();
    let failing = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
        inner.schedule(Arm::Timeout { commit: false });
    });
    assert_eq!(flip_through(failing, &read), Err(unknown));
    assert_eq!(shard_now(&store).generation.get(), GENERATION);
    let (hook, kept) = behind_page_read(&store, Sealing::On);
    let acquired = host.acquire(hook);
    assert!(kept.take().is_none());
    assert_eq!(acquired.unwrap_err(), sealed_refusal());
    assert_eq!(page_now(&store).fence, seal_over(GENERATION));
    assert_eq!(flip(&store, &read), Err(ReconcileError::Stale));
    flips(&store, &witness(&store).unwrap());
    assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
    served_by_successor(&store);
}

#[test]
fn a_parked_fence_write_lands_behind_the_step_s_read() {
    for sealing in BOTH {
        let (store, _raised) = replaced();
        let mut host = Host::new();
        let inner = store.clone();
        let hook = hooked(&store, page_key(), Point::BeforeWrite, move || {
            inner.schedule(Arm::Hold);
            for _ in 0..1 + 2 * (FENCE_ROUNDS - 1) {
                inner.schedule(Arm::Unavailable);
            }
        });
        let refused = host.acquire(hook).unwrap_err();
        assert_eq!(
            (refused.check, refused.flip),
            (Check::UnresolvedPage { page: 0 }, None)
        );
        assert_eq!(page_now(&store).fence, EARLIER);
        let read = judged(&store, sealing);
        let landed = store.release();
        match sealing {
            Sealing::Off => {
                assert!(matches!(landed[..], [Outcome::Committed(_)]), "{landed:?}");
                assert_eq!(seal(&store), Ok(PageZero::Fenced));
                flips(&store, &read);
                let replaced = shard_now(&store).generation.get();
                assert_eq!((replaced, page_now(&store).fence), (GENERATION + 1, OWN));
            }
            Sealing::On => {
                assert_eq!(landed, [Outcome::NotCommitted(Refusal::Condition)]);
                assert_eq!(page_now(&store).fence, seal_over(GENERATION));
                flips(&store, &read);
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_host_lost_behind_its_fence_is_recovered_on_its_volume_and_never_replaced() {
    let (store, _raised) = replaced();
    let mut host = Host::new();
    let mut owner = host.acquire(store.clone()).unwrap();
    assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
    drop(owner);
    let before = versions(&store);
    assert_eq!(seal(&store), Ok(PageZero::Fenced));
    assert_eq!(versions(&store), before);
    let restarted = host.restart(&store).unwrap();
    let record = shard_now(&store);
    assert_eq!(
        (record.generation.get(), record.active, record.attempts),
        (GENERATION, holder().volume, 2)
    );
    let coverage = restarted.fencing.coverage().unwrap();
    for version in [OLD, NEW] {
        assert!(coverage.covers(&entry(version).0, CacheVersion(version)));
    }
    assert_eq!(page_now(&store).fence, (GENERATION << 32) | 4);
}

struct Tap<'c> {
    card: &'c mut Card,
    written: Vec<[u8; RECORD_LEN]>,
}

impl Device for Tap<'_> {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        Device::set_host_id(self.card, exhid)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        Device::register(self.card, own)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.card.acquire(own)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Device::report(self.card)
    }

    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &crate::storage::Session,
    ) -> Result<Option<crate::storage::Unwritten>, Failed> {
        self.card.look(fenced, units, session)
    }

    fn write(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: &[u8; RECORD_LEN],
    ) -> Result<(), Failed> {
        self.written.push(*bytes);
        self.card.write(fenced, unit, bytes)
    }

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed> {
        self.card.read(fenced, unit)
    }
}

#[test]
fn the_activation_record_behind_the_report_holds_the_volume_and_the_session_alone() {
    let (store, _raised) = replaced();
    judged(&store, Sealing::On);
    let mut host = Host::new();
    let mut tap = Tap {
        card: &mut host.card,
        written: Vec::new(),
    };
    let mut owner = Client::open(store.clone(), MemLog::default()).unwrap();
    let refused = fresh_of(shard(), holder())
        .run(
            &mut owner,
            &mut host.plane,
            &mut host.local,
            &mut tap,
            &mut Refusals::default(),
        )
        .unwrap_err();
    assert_eq!(refused, sealed_refusal());
    let mut expected = [0; RECORD_LEN];
    Activation::of(holder().volume, &session_at(GENERATION, 0))
        .encode(Crc32c::detect(), &mut expected);
    assert_eq!(tap.written, [expected]);
    let commands = [
        "record", "host", "register", "acquire", "report", "look", "write", "read",
    ];
    assert_eq!(host.commands(), commands);
    let record = shard_now(&store);
    assert_eq!(
        (record.attempts, record.checkpoint, record.cut),
        (1, None, 0)
    );
    assert!(record.ancestry.as_slice().is_empty());
    let page = page_now(&store);
    assert_eq!(
        (page.fence, page.saturated, page.entries),
        (seal_over(GENERATION), false, encode_entries(&[entry(OLD)]))
    );
    detach(&mut host.plane);
    flips(&store, &witness(&store).unwrap());
    served_by_successor(&store);
}

#[test]
fn the_exit_starts_only_where_the_receipt_writer_s_limit_reaches_its_format() {
    let unwritten = ReconcileError::Store(StoreError::Successor(SuccessorRule::State));
    let store = completed();
    let before = (receipt_now(&store), versions(&store));
    for marks in [false, true] {
        let _held = (!marks).then(WriterHeld::set);
        assert_eq!(start(&store), Err(unwritten));
        assert_eq!((receipt_now(&store), versions(&store)), before);
    }
    let _raised = WriterHeld::caused();
    let started = start(&store).unwrap().unwrap();
    let cause = Cause::OwnerLostUnfenced {
        owner: shard_record(0).owner,
        attempts: 0,
        run: 1,
    };
    let after = (GENERATION + 1, 1, Phase::Open, false, cause);
    let read = (
        started.request.generation.get(),
        started.attempt,
        started.phase,
        started.held,
        started.cause,
    );
    assert_eq!(read, after);
    drop(_raised);
    let held = WriterHeld::set();
    let kept = Receipt {
        phase: Phase::Issued,
        ..started.clone()
    };
    assert!(client(&store).replace(&receipt_now(&store), kept).is_ok());
    drop(held);
    let other = completed();
    let refused = client(&other).replace(&receipt_now(&other), started.clone());
    let state = StoreError::Successor(SuccessorRule::State);
    assert_eq!(refused.err(), Some(state), "the client's own refusal");
    let _raised = WriterHeld::caused();
    let written = client(&other).replace(&receipt_now(&other), started);
    assert!(written.is_ok(), "the same write at the raised limit");
}

#[test]
fn a_second_exit_in_a_row_starts_held_whatever_hold_its_caller_passes() {
    let _raised = WriterHeld::caused();
    let store = completed();
    let first = Cause::OwnerLostUnfenced {
        owner: shard_record(0).owner,
        attempts: 0,
        run: 1,
    };
    plant_cause(&store, first);
    let started = start(&store).unwrap().expect("a start");
    let read = (started.phase, started.held, started.cause.run());
    assert_eq!(read, (Phase::Open, true, 2));
}

#[test]
fn a_host_refused_at_the_seal_pays_one_bump_an_attempt_and_none_behind_the_detach() {
    let (store, _raised) = replaced();
    let mut host = Host::new();
    let read = judged(&store, Sealing::On);
    let sealed = versions(&store);
    assert_eq!(host.acquire(store.clone()).unwrap_err(), sealed_refusal());
    assert_eq!(versions(&store), [sealed[0] + 2, sealed[1]]);
    assert_eq!((shard_now(&store).attempts, host.commands().len()), (1, 8));
    let fence = seal_over(GENERATION);
    for attempt in 2..=4_u32 {
        let held = host.restart(&store).unwrap_err();
        let withdraw = Withdraw::NewerFence { page: 0, fence };
        let refused = restart::Check::Coverage(FenceRefused::Fence(withdraw));
        assert_eq!((held.check, held.flip), (refused, None));
        let now = [sealed[0] + 1 + u64::from(attempt), sealed[1]];
        assert_eq!(versions(&store), now);
        assert_eq!(shard_now(&store).attempts, attempt);
        assert_eq!(host.commands().len(), 8 + 6 * (attempt as usize - 1));
        assert_eq!(flip(&store, &read), Err(ReconcileError::Stale));
    }
    detach(&mut host.plane);
    host.card.fail = Some("ready");
    let (bumped, commands) = (versions(&store), host.commands().len());
    for _ in 0..3 {
        assert!(host.restart(&store).is_err());
    }
    assert_eq!(versions(&store), bumped);
    assert_eq!(host.commands().len(), commands + 3 * 2);
    flips(&store, &witness(&store).unwrap());
    served_by_successor(&store);
}

#[test]
fn page_0_reads_by_its_fence_and_an_earlier_generation_s_seal_is_no_fence_of_this_one() {
    let record = shard_record(0);
    let own = GENERATION << 32;
    let table = [
        (0, PageZero::Unfenced),
        (EARLIER, PageZero::Unfenced),
        (own - (1 << 32), PageZero::Unfenced),
        (own, PageZero::Unfenced),
        (OWN, PageZero::Unjudged),
        (seal_over(GENERATION), PageZero::Sealed),
        (own | 1, PageZero::Unjudged),
        (seal_over(GENERATION) | 2, PageZero::Unjudged),
        (seal_over(GENERATION + 1), PageZero::Unjudged),
    ];
    let served = ShardRecord { cut: 1, ..record };
    for (fence, reading) in table {
        assert_eq!(PageZero::read(fence, &record), reading, "{fence:#x}");
        assert_eq!(
            PageZero::read(fence, &served),
            PageZero::Unjudged,
            "{fence:#x}"
        );
    }
    let bumped = ShardRecord {
        attempts: 1,
        ..record
    };
    for tenure in [bumped, ShardRecord { cut: 1, ..bumped }] {
        assert_eq!(PageZero::read(OWN, &tenure), PageZero::Fenced);
    }
}

#[test]
fn the_seal_refuses_a_replacement_whose_receipt_states_a_volume_loss() {
    let _raised = WriterHeld::caused();
    let store = completed();
    let record = shard_record(0);
    let made = receipt_now(&store);
    let lost = Receipt {
        request: Request {
            generation: ShardGeneration::new(GENERATION + 1).unwrap(),
            ..made.value().request
        },
        phase: Phase::Created(record.spare.unwrap().0),
        ..made.value().clone()
    };
    client(&store).replace(&made, lost).unwrap();
    let before = versions(&store);
    assert_eq!(seal(&store), Err(ReconcileError::Conflict));
    assert_eq!(
        (versions(&store), page_now(&store).fence),
        (before, EARLIER)
    );
}

#[path = "unfenced_replay_tests.rs"]
mod replay;

fn plant_cause(store: &Shared, cause: Cause) {
    use crate::storage::store::{Tracked, Write};
    let key = Key::Replacement(shard());
    let receipt = Receipt {
        cause,
        ..receipt_now(store).into_value()
    };
    let expect = store.0.borrow().current(&key).unwrap().version;
    let value = receipt.encoded(&key).unwrap();
    let written = store.clone().write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

fn bar(store: &Shared) -> Result<PageZero, ReconcileError> {
    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let target = Target::of(&shard_now(store));
    reconciler(store).bar_seal(&gate, &release, shard(), target)
}

#[test]
fn the_witness_of_an_exit_s_flip_is_refused_ahead_of_the_seal_and_behind_a_fence() {
    let conflict = Some(ReconcileError::Conflict);
    let (store, _raised) = replaced();
    let before = versions(&store);
    assert_eq!(witness(&store).err(), conflict);
    assert_eq!(versions(&store), before);
    let mut host = Host::new();
    let owner = host.acquire(store.clone()).unwrap();
    assert_eq!(owner.session().generation().get(), GENERATION);
    let fenced = versions(&store);
    assert_eq!(witness(&store).err(), conflict);
    assert_eq!(versions(&store), fenced);
    let (store, _raised) = replaced();
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
    assert!(witness(&store).is_ok());
}

#[test]
fn the_seal_and_the_witness_refuse_a_cause_of_another_owner_or_of_a_later_attempt() {
    let record = shard_record(0);
    let cause = |owner, attempts| Cause::OwnerLostUnfenced {
        owner,
        attempts,
        run: 1,
    };
    let other = super::records::Host::new(record.owner.get() + 1).unwrap();
    for planted in [cause(other, 0), cause(record.owner, record.attempts + 1)] {
        let (store, _raised) = replaced();
        plant_cause(&store, planted);
        let before = versions(&store);
        assert_eq!(seal(&store), Err(ReconcileError::Conflict), "{planted:?}");
        assert_eq!(versions(&store), before);
        let (store, _raised) = replaced();
        assert_eq!(seal(&store), Ok(PageZero::Sealed));
        plant_cause(&store, planted);
        let conflict = Some(ReconcileError::Conflict);
        assert_eq!(witness(&store).err(), conflict, "{planted:?}");
    }
    let (store, _raised) = replaced();
    let read = client(&store).read::<ShardRecord>(Key::Shard(shard()));
    client(&store).bump(&read.unwrap()).unwrap();
    assert_eq!(shard_now(&store).attempts, record.attempts + 1);
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
    assert!(witness(&store).is_ok());
}

#[test]
fn a_seal_parked_behind_a_withdrawal_s_page_write_is_refused_on_its_version() {
    let (store, _raised) = replaced();
    let unsealed = page_now(&store);
    let inner = store.clone();
    let hook = hooked(&store, page_key(), Point::BeforeWrite, move || {
        assert_eq!(bar(&inner), Ok(PageZero::Unfenced));
    });
    let condition = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    assert_eq!(seal_through(hook, &store), Err(condition));
    assert_eq!(page_now(&store), unsealed);
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
    let sealed = versions(&store);
    assert_eq!(bar(&store), Ok(PageZero::Sealed));
    assert_eq!(versions(&store), sealed);
}

#[test]
fn a_late_and_a_repeated_seal_behind_a_tenure_s_fence_leave_that_fence() {
    let (store, _raised) = replaced();
    let displaced = Target::of(&shard_now(&store));
    let mut host = Host::new();
    let fenced = Rc::new(RefCell::new(None));
    let (inner, seen) = (store.clone(), Rc::clone(&fenced));
    let late = hooked(&store, page_key(), Point::BeforeWrite, move || {
        assert_eq!(seal(&inner), Ok(PageZero::Sealed));
        detach(&mut host.plane);
        flips(&inner, &witness(&inner).unwrap());
        served_by_successor(&inner);
        *seen.borrow_mut() = Some((page_now(&inner), versions(&inner)));
    });
    let condition = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    assert_eq!(seal_through(late, &store), Err(condition));
    let (page, stands) = fenced.take().expect("the successor fenced page 0");
    assert_eq!(page.fence, ((GENERATION + 1) << 32) | 2);
    assert_eq!((page_now(&store), versions(&store)), (page.clone(), stands));

    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let spare = (shard_now(&store).active, shard_now(&store).owner);
    let repeated = reconciler(&store).seal(&gate, &release, (shard(), displaced), spare);
    assert_eq!(repeated, Err(ReconcileError::Stale));
    assert_eq!((page_now(&store), versions(&store)), (page.clone(), stands));

    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let spared = ShardRecord {
        spare: Some((shard_record(0).active, holder().host)),
        ..*read.value()
    };
    writer.replace(&read, spared).unwrap();
    assert_eq!(seal(&store), Ok(PageZero::Fenced));
    assert_eq!((page_now(&store), versions(&store)[1]), (page, stands[1]));
}

#[test]
fn a_seal_reads_the_spare_s_name_behind_its_page_read() {
    use super::retire::{Retirement, Role, Trigger};
    let (store, _raised) = replaced();
    let record = shard_now(&store);
    let (spare, _) = record.spare.unwrap();
    let target = Target::of(&record);
    let request = Retirement::new(shard(), spare, Role::Spare, target, Trigger::VolumeState);
    let request = request.expect("a retiring trigger");
    let unsealed = page_now(&store).fence;
    let inner = store.clone();
    let hook = hooked(&store, Key::Shard(shard()), Point::AfterRead, move || {
        assert_eq!(bar(&inner), Ok(PageZero::Unfenced));
        let retired = reconciler(&inner).retire_spare(shard(), &request);
        assert!(retired.is_ok(), "the withdrawal behind its page write");
    });
    let sealed = seal_through(hook, &store);
    assert!(sealed.is_err(), "{sealed:?}");
    assert_eq!(
        (page_now(&store).fence, shard_now(&store).spare),
        (unsealed, None)
    );
}

#[test]
fn a_start_writes_at_the_receipt_it_judged_and_latches_no_receipt_that_moved_behind_it() {
    let _raised = WriterHeld::caused();
    let store = completed();
    let inner = store.clone();
    let hook = hooked(&store, page_key(), Point::AfterRead, move || {
        let read = receipt_now(&inner);
        let competing = Receipt {
            request: Request {
                generation: ShardGeneration::new(GENERATION + 1).unwrap(),
                ..read.value().request
            },
            attempt: 1,
            phase: Phase::Open,
            ..read.value().clone()
        };
        client(&inner).replace(&read, competing).unwrap();
    });
    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let at = (shard(), Target::of(&shard_now(&store)));
    let client = Client::open(hook, MemLog::default()).unwrap();
    let started = Reconciler::new(client).unfenced_exit(&gate, &release, at, true, layout());
    let condition = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    assert_eq!(
        started.map(|read| read.map(Read::into_value)),
        Err(condition)
    );
    let kept = receipt_now(&store).into_value();
    let read = (kept.request.generation.get(), kept.held, kept.cause);
    assert_eq!(read, (GENERATION + 1, false, Cause::Loss));
}

#[test]
fn a_release_and_a_latch_are_stale_over_a_receipt_that_states_another_cause() {
    let (store, _raised) = replaced();
    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let exit = receipt_now(&store).into_value();
    let before = (receipt_now(&store), versions(&store));
    let stale = Some(ReconcileError::Stale);
    assert_eq!(reconciler(&store).latch(&gate, exit.request).err(), stale);
    let released = reconciler(&store).release_hold(&release, exit.request);
    assert_eq!(released.err(), stale);
    let later = Receipt {
        attempt: exit.attempt + 1,
        ..exit.clone()
    };
    assert_eq!(reconciler(&store).latch(&gate, &later).err(), stale);
    let released = reconciler(&store).release_hold(&release, &later);
    assert_eq!(released.err(), stale);
    assert_eq!((receipt_now(&store), versions(&store)), before);
    let held = reconciler(&store).latch(&gate, &exit).unwrap();
    assert!(held.value().held);
    plant_cause(&store, Cause::Loss);
    let lost = receipt_now(&store);
    let late = reconciler(&store).release_hold(&release, &exit);
    assert_eq!(late.err(), stale);
    assert_eq!(reconciler(&store).latch(&gate, &exit).err(), stale);
    assert_eq!(receipt_now(&store), lost);
    let own = reconciler(&store).release_hold(&release, exit.request);
    assert!(own.unwrap().value().released);
}

fn latch_through(store: impl Store, at: &Shared) -> Result<bool, ReconcileError> {
    let exit = receipt_now(at).into_value();
    let client = Client::open(store, MemLog::default()).unwrap();
    let latched = Reconciler::new(client).latch(&StandbyGate::qualified(), &exit);
    latched.map(|read| read.value().held)
}

#[test]
fn of_a_hold_and_a_seal_of_one_receipt_at_most_one_commits() {
    let condition = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    let (store, _raised) = replaced();
    let inner = store.clone();
    let parked = hooked(&store, page_key(), Point::BeforeWrite, move || {
        assert_eq!(latch_through(inner.clone(), &inner), Ok(true));
    });
    assert_eq!(seal_through(parked, &store), Err(condition));
    assert!(receipt_now(&store).value().held);
    assert_eq!(
        PageZero::judge(&page_now(&store), &shard_now(&store)),
        PageZero::Unfenced
    );
    let (store, _raised) = replaced();
    let inner = store.clone();
    let parked = hooked(
        &store,
        Key::Replacement(shard()),
        Point::BeforeWrite,
        move || {
            assert_eq!(seal(&inner), Ok(PageZero::Sealed));
        },
    );
    assert_eq!(latch_through(parked, &store), Err(condition));
    assert!(!receipt_now(&store).value().held);
    assert_eq!(page_now(&store).fence, seal_over(GENERATION));
    assert_eq!(latch_through(store.clone(), &store), Ok(false));
    assert!(!receipt_now(&store).value().held);
}

#[test]
fn the_operator_s_flip_refuses_an_exit_s_spare_until_page_0_is_sealed() {
    use super::retire::{Retirement, Role, Trigger};
    let (store, _raised) = replaced();
    let record = shard_now(&store);
    let target = Target::of(&record);
    let request = Retirement::new(
        shard(),
        record.active,
        Role::Active,
        target,
        Trigger::VolumeState,
    )
    .expect("a retiring trigger");
    let release = OperatorRelease::diagnosed();
    let unsealed = page_now(&store);
    let refused = reconciler(&store).flip_for(&release, shard(), &request);
    assert_eq!(refused.err(), Some(ReconcileError::Conflict));
    assert_eq!((shard_now(&store), page_now(&store)), (record, unsealed));
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
    let flipped = reconciler(&store).flip_for(&release, shard(), &request);
    assert!(matches!(flipped, Ok(Flip::Flipped(_))), "{flipped:?}");
    assert_eq!(shard_now(&store).generation.get(), GENERATION + 1);
}

fn plant_page(store: &Shared, page: CoveragePage) {
    use crate::storage::store::{Tracked, Write};
    let key = page_key();
    let expect = store.0.borrow().current(&key).unwrap().version;
    let value = page.encoded(&key).unwrap();
    let written = store.clone().write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

#[test]
fn a_page_0_whose_body_fails_the_form_check_reads_unjudged_and_takes_no_start_seal_or_witness() {
    let malformed = |store: &Shared| CoveragePage {
        saturated: true,
        ..page_now(store)
    };
    let _raised = WriterHeld::caused();
    let unstarted = completed();
    plant_page(&unstarted, malformed(&unstarted));
    let before = (receipt_now(&unstarted), versions(&unstarted));
    assert_eq!(start(&unstarted), Ok(None));
    assert_eq!((receipt_now(&unstarted), versions(&unstarted)), before);
    let (store, _) = replaced();
    plant_page(&store, malformed(&store));
    let record = shard_now(&store);
    assert_eq!(
        PageZero::read(page_now(&store).fence, &record),
        PageZero::Unfenced
    );
    assert_eq!(
        PageZero::judge(&page_now(&store), &record),
        PageZero::Unjudged
    );
    let before = versions(&store);
    assert_eq!(seal(&store), Ok(PageZero::Unjudged));
    assert_eq!(versions(&store), before);
    let (store, _) = replaced();
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
    plant_page(&store, malformed(&store));
    assert_eq!(witness(&store).err(), Some(ReconcileError::Conflict));
}

/// A saturated page 0 that an earlier generation's session fenced, in a shard of two pages. Stored in format 2 it
/// reads by its fence, unfenced. Stored in format 1 it blocks the keys that format placed on it, which a judge that
/// places keys by format 2 cannot name, so it reads unjudged. A form check that asks nothing of the format reads both
/// alike.
#[test]
fn a_saturated_page_0_of_format_1_reads_unjudged_where_one_of_format_2_reads_by_its_fence() {
    let (store, _) = replaced();
    let record = shard_now(&store);
    assert_eq!(record.pages.get(), 2, "premise: a shard of two pages");
    let judged = |format| {
        let page = CoveragePage {
            saturated: true,
            entries: Vec::new(),
            format,
            ..page_now(&store)
        };
        PageZero::judge(&page, &record)
    };
    assert_eq!(judged(PageFormat::Hashed), PageZero::Unfenced);
    assert_eq!(judged(PageFormat::Prefix), PageZero::Unjudged);
}

/// The seal of a page 0 that stands in format 1 ends in the store client's refusal of that format, ahead of the page's
/// write: the step reads page 0 once and sends no other request of it, the page keeps its version and its bytes, and
/// the receipt's write-back is the one write the step made. The page is empty, so the table of the formats takes it
/// and it reads unfenced by its fence. A seal that stored the page in format 2 would write a format that no gate holds
/// the zone's hosts to read.
#[test]
fn a_seal_of_a_format_1_page_0_is_refused_by_the_store_client_and_writes_no_page() {
    use crate::storage::store::Write;
    let (store, _raised) = replaced();
    let planted = crate::storage::store_tests::stored_page(1, EARLIER, false, &[]);
    let expect = store.0.borrow().current(&page_key()).unwrap().version;
    let value = planted.clone();
    let written = store
        .clone()
        .write(&page_key(), &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    assert_eq!(
        PageZero::judge(&page_now(&store), &shard_now(&store)),
        PageZero::Unfenced,
        "premise: the empty page of format 1 reads by its fence"
    );
    let asked = |key: &Key| store.0.borrow().requests(key);
    let receipt = Key::Replacement(shard());
    let before = (versions(&store), asked(&page_key()), asked(&receipt));
    let refused = ReconcileError::Store(StoreError::Codec(CodecError::Version));
    assert_eq!(seal(&store), Err(refused));
    let held = store.0.borrow().current(&page_key()).cloned().unwrap();
    assert_eq!(held.value, planted, "page 0 stands as stored");
    assert_eq!(
        (versions(&store), asked(&page_key()), asked(&receipt)),
        (before.0, before.1 + 1, before.2 + 2),
        "one read of page 0 and no write of it, behind the receipt's read and its write-back"
    );
}

#[test]
fn the_seal_writes_under_the_cause_s_write_ceiling_and_for_the_spare_its_caller_names() {
    let (gate, release) = (StandbyGate::qualified(), OperatorRelease::diagnosed());
    let (store, raised) = replaced();
    let record = shard_now(&store);
    let at = (shard(), Target::of(&record));
    let (named, host) = record.spare.unwrap();
    let before = (receipt_now(&store), versions(&store));
    let other = reconciler(&store).seal(&gate, &release, at, (record.active, host));
    assert_eq!(other, Err(ReconcileError::Conflict));
    drop(raised);
    let unwritten = ReconcileError::Store(StoreError::Successor(SuccessorRule::State));
    assert_eq!(seal(&store), Err(unwritten));
    assert_eq!((receipt_now(&store), versions(&store)), before);
    let raised = WriterHeld::caused();
    let sealed = reconciler(&store).seal(&gate, &release, at, (named, host));
    assert_eq!(sealed, Ok(PageZero::Sealed));
    drop(raised);
    assert_eq!(seal(&store), Ok(PageZero::Sealed));
}

#[test]
fn an_open_exit_ends_as_a_volume_loss_only_behind_a_fence_or_under_another_owner() {
    let _raised = WriterHeld::caused();
    let store = completed();
    let open = start(&store).unwrap().expect("a start");
    let gate = StandbyGate::qualified();
    let before = (receipt_now(&store), versions(&store));
    let kept = reconciler(&store).end_exit(&gate, shard(), &open, false, false);
    assert_eq!(kept.err(), Some(ReconcileError::Conflict));
    assert_eq!((receipt_now(&store), versions(&store)), before);
    let other = super::records::Host::new(shard_record(0).owner.get() + 1).unwrap();
    let renamed = Cause::OwnerLostUnfenced {
        owner: other,
        attempts: 0,
        run: 1,
    };
    plant_cause(&store, renamed);
    let moved = receipt_now(&store).into_value();
    let stale = reconciler(&store).end_exit(&gate, shard(), &open, false, false);
    assert_eq!(stale.err(), Some(ReconcileError::Stale));
    let ended = reconciler(&store)
        .end_exit(&gate, shard(), &moved, false, false)
        .unwrap();
    let ended = ended.into_value();
    let read = (ended.attempt, ended.phase, ended.held, ended.released);
    assert_eq!(
        (read, ended.cause),
        ((1, Phase::Open, false, false), Cause::Loss)
    );
    let store = completed();
    let open = start(&store).unwrap().expect("a start");
    let lost = reconciler(&store)
        .end_exit(&gate, shard(), &open, true, false)
        .unwrap();
    assert_eq!(
        (lost.value().phase, lost.value().cause),
        (Phase::Open, Cause::Loss)
    );
}

fn past_its_bump() -> (Shared, Option<WriterHeld>) {
    let (store, raised) = replaced();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner.bump(&read).unwrap();
    super::takeover::tests::rewrite_volume(&store, |held| {
        let bounds = bounds_of(limits());
        let pair = super::fresh::tests::own();
        *held = held.enroll(holder().host, pair, &bounds).unwrap().unwrap();
    });
    let record = shard_now(&store);
    assert_eq!((record.attempts, record.standby), (1, None));
    assert_eq!(page_now(&store).fence, EARLIER);
    (store, raised)
}

#[test]
fn no_seal_and_no_start_is_written_over_a_record_that_names_a_standby() {
    use super::takeover::tests::{d_host, designate};
    let (store, _raised) = past_its_bump();
    designate(&store, Some(d_host()));
    let before = (receipt_now(&store), versions(&store));
    assert_eq!(seal(&store), Err(ReconcileError::Conflict));
    assert_eq!((receipt_now(&store), versions(&store)), before);
    designate(&store, None);
    assert_eq!(seal(&store), Ok(PageZero::Sealed));

    let unstarted = completed();
    let mut owner = client(&unstarted);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner.bump(&read).unwrap();
    designate(&unstarted, Some(d_host()));
    let before = (receipt_now(&unstarted), versions(&unstarted));
    assert_eq!(start(&unstarted), Ok(None));
    assert_eq!((receipt_now(&unstarted), versions(&unstarted)), before);
    designate(&unstarted, None);
    let started = start(&unstarted).unwrap().expect("a start");
    assert_eq!(started.phase, Phase::Open);
}

fn enrolls(store: &Shared, standby: super::records::Host) {
    use super::records::{ERA, EventKind};
    use super::takeover::tests::{instance_of, rewrite_volume, successor_record};
    rewrite_volume(store, |held| {
        held.push(EventKind::Attach, standby, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(instance_of(standby));
        let key = held.attach_key(standby).unwrap().encode();
        let pair = successor_record(standby, key, 0x5d).pair();
        let bounds = bounds_of(limits());
        *held = held.enroll(standby, pair, &bounds).unwrap().unwrap();
    });
}

fn names(store: &Shared, standby: super::records::Host) {
    use super::standbys::{Population, Zone, tests::roomy};
    use crate::storage::store_tests::target_now;
    let gate = StandbyGate::qualified();
    let target = target_now(store, shard());
    let slot = reconciler(store).reserve(
        &gate,
        &Population { cap: 1 },
        &bounds_of(limits()),
        Zone(1),
        shard(),
        target,
        &roomy(standby),
        |_| None,
        |_, _, host| host != standby,
    );
    let active = shard_now(store).active;
    let named = reconciler(store).designate(&gate, &slot.unwrap(), active);
    assert_eq!(named.unwrap().value().standby, Some(standby));
}

#[test]
fn the_fence_that_lets_a_standby_be_named_refuses_the_seal_that_read_page_0_ahead_of_it() {
    use super::takeover::tests::{d_host, fence_page_zero_of};
    for behind in [page_key(), Key::Shard(shard())] {
        let (store, _raised) = past_its_bump();
        enrolls(&store, d_host());
        let inner = store.clone();
        let hook = hooked(&store, behind, Point::AfterRead, move || {
            fence_page_zero_of(&inner, shard(), GENERATION);
            names(&inner, d_host());
        });
        let sealed = seal_through(hook, &store);
        let refused = match behind {
            Key::Shard(_) => ReconcileError::Store(StoreError::Refused(Refusal::Condition)),
            _ => ReconcileError::Conflict,
        };
        assert_eq!(sealed, Err(refused), "{behind:?}");
        assert_eq!(shard_now(&store).standby, Some(d_host()), "{behind:?}");
        assert_eq!(page_now(&store).fence, OWN, "{behind:?}");
    }
}
