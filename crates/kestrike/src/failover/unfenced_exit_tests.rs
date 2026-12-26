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
use super::flip::FlipRefusal;
use super::fresh::tests::{
    Card, Log, Records, fresh_of, holder, plane, records, shard_now, shard_record, store,
    volume_record,
};
use super::fresh::{Activated, Check, Device, FENCE_ROUNDS, LocalRecords, Refusals, Refused};
use super::identity::{Exhid, Key as ReservationKey};
use super::poll::Holder;
use super::record::{Binding, LocalRecord};
use super::records::{CoveragePage, ShardRecord, VolumeId};
use super::restart::{self, Failed};
use super::sim::Plane;
use crate::failover::evidence::Pair;
use crate::storage::activation::{Activation, RECORD_LEN};
use crate::storage::page_coverage::{
    Entry, FenceRefused, Interval, Progress, Withdraw, decode_entries, encode_entries,
};
use crate::storage::store::sim::{Arm, MemLog, Point, Shared, hooked};
use crate::storage::store::{Client, Key, Outcome, Read, Refusal, Store, StoreError};
use crate::storage::store_tests::{client, shard};
use crate::storage::{CacheVersion, Crc32c, Fenced, Session, session_at};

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

fn replaced() -> Shared {
    let store = store(shard_record(0), volume_record());
    let mut seed = client(&store);
    let page = seed.read::<CoveragePage>(page_key()).unwrap();
    let served = CoveragePage {
        fence: EARLIER,
        saturated: false,
        entries: encode_entries(&[entry(OLD)]),
    };
    seed.replace(&page, served).unwrap();
    store
}

struct Reads {
    shard: Read<ShardRecord>,
    page: Read<CoveragePage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    Served,
    Fenced,
    Unjudged,
    Store(StoreError),
}

fn reads(store: &Shared) -> Result<Reads, Wait> {
    let mut client = client(store);
    let shard = client
        .read::<ShardRecord>(Key::Shard(shard()))
        .map_err(Wait::Store)?;
    let record = shard.value();
    if record.checkpoint.is_some() || !record.ancestry.as_slice().is_empty() {
        return Err(Wait::Served);
    }
    let page = client
        .read::<CoveragePage>(page_key())
        .map_err(Wait::Store)?;
    let (fence, generation) = (page.value().fence, record.generation.get());
    if fence >> 32 == generation && Session::is_activated(fence) {
        return Err(Wait::Fenced);
    }
    let earlier = Session::is_activated(fence) && fence >> 32 < generation;
    let sealed = fence == generation << 32 || fence == seal_over(generation);
    if fence != 0 && !earlier && !sealed {
        return Err(Wait::Unjudged);
    }
    Ok(Reads { shard, page })
}

fn seal(store: &Shared, read: &Reads) -> Result<(), StoreError> {
    let seal = seal_over(read.shard.value().generation.get());
    if read.page.value().fence == seal {
        return Ok(());
    }
    let next = CoveragePage {
        fence: seal,
        ..read.page.value().clone()
    };
    client(store).replace(&read.page, next).map(drop)
}

fn judged(store: &Shared, sealing: Sealing) -> Reads {
    let read = reads(store).unwrap();
    if sealing == Sealing::On {
        seal(store, &read).unwrap();
    }
    read
}

fn detach(plane: &mut Plane) {
    let volume = holder().volume;
    plane.listed.remove(&volume);
    for _ in 0..2 {
        assert_eq!(plane.attachments(&volume), Ok(Vec::new()));
    }
}

fn flip(store: &Shared, read: &Reads) -> Result<(), StoreError> {
    client(store).flip(&read.shard).map(drop)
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
) -> (impl Store + use<>, Rc<RefCell<Option<Reads>>>) {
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
        let store = replaced();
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
                assert_eq!(flip(&store, &read), Ok(()));
                assert_eq!(
                    safe(&store, &mut host.plane, &held, &[OLD, NEW]),
                    Err(Broken::Displaced)
                );
            }
            Sealing::On => {
                let refused = acquired.unwrap_err();
                assert!(refused.check.restarts());
                assert_eq!(refused, sealed_refusal());
                assert_eq!(shard_now(&store).attempts, 1);
                detach(&mut host.plane);
                assert_eq!(flip(&store, &read), Ok(()));
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_flip_behind_the_bump_is_refused_and_its_retry_stands_behind_the_seal_alone() {
    for sealing in BOTH {
        let store = replaced();
        let mut host = Host::new();
        let first = judged(&store, sealing);
        let early = Rc::new(RefCell::new(None));
        let (inner, slot) = (store.clone(), early.clone());
        let behind_bump = move || *slot.borrow_mut() = Some(flip(&inner, &first));
        host.card.on = Some(("host", Box::new(behind_bump)));
        let (hook, kept) = behind_page_read(&store, sealing);
        let acquired = host.acquire(hook);
        assert_eq!(
            early.take(),
            Some(Err(StoreError::Refused(Refusal::Condition)))
        );
        let again = kept.take();
        detach(&mut host.plane);
        match sealing {
            Sealing::Off => {
                let again = again.expect("the owner reached its fence write");
                let mut owner = acquired.unwrap();
                assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
                assert_eq!(flip(&store, &again), Ok(()));
                assert_eq!(
                    safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
                    Err(Broken::Displaced)
                );
            }
            Sealing::On => {
                assert!(again.is_none());
                assert_eq!(acquired.unwrap_err(), sealed_refusal());
                assert_eq!(flip(&store, &reads(&store).ok().unwrap()), Ok(()));
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_bump_behind_the_flip_is_refused_ahead_of_every_device_command() {
    for sealing in BOTH {
        let store = replaced();
        let mut host = Host::new();
        let inner = store.clone();
        let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, move || {
            let read = judged(&inner, sealing);
            assert_eq!(flip(&inner, &read), Ok(()));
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
        let store = replaced();
        let mut host = Host::new();
        let read = judged(&store, sealing);
        detach(&mut host.plane);
        let unlisted = host.acquire(store.clone()).unwrap_err();
        assert_eq!((unlisted.check, unlisted.flip), (Check::Unobserved, None));
        assert!(host.commands().is_empty());
        assert_eq!(versions(&store)[0], read.shard.version().get());
        host.plane = plane();
        let (hook, kept) = behind_page_read(&store, sealing);
        let acquired = host.acquire(hook);
        let again = kept.take();
        match sealing {
            Sealing::Off => {
                let again = again.expect("the owner reached its fence write");
                let mut owner = acquired.unwrap();
                assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
                assert_eq!(flip(&store, &again), Ok(()));
                assert_eq!(
                    safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
                    Err(Broken::Displaced)
                );
            }
            Sealing::On => {
                assert!(again.is_none());
                assert_eq!(acquired.unwrap_err(), sealed_refusal());
                let again = reads(&store).ok().unwrap();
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
                assert_eq!(
                    flip(&store, &again),
                    Err(StoreError::Refused(Refusal::Condition))
                );
                assert_eq!(flip(&store, &reads(&store).ok().unwrap()), Ok(()));
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn two_steps_that_both_begin_seal_once_and_flip_once() {
    let store = replaced();
    let mut host = Host::new();
    let (first, second) = (reads(&store).ok().unwrap(), reads(&store).ok().unwrap());
    let unsealed = versions(&store)[1];
    assert_eq!(seal(&store, &first), Ok(()));
    assert_eq!(
        seal(&store, &second),
        Err(StoreError::Refused(Refusal::Condition))
    );
    let second = reads(&store).ok().unwrap();
    assert_eq!(second.page.value().fence, seal_over(GENERATION));
    assert_eq!(seal(&store, &second), Ok(()));
    assert_eq!(versions(&store)[1], unsealed + 1);
    assert_eq!(host.acquire(store.clone()).unwrap_err(), sealed_refusal());
    detach(&mut host.plane);
    let condition = Err(StoreError::Refused(Refusal::Condition));
    assert_eq!(flip(&store, &first), condition);
    let first = reads(&store).ok().unwrap();
    assert_eq!(flip(&store, &first), Ok(()));
    assert_eq!(flip(&store, &second), condition);
    let second = reads(&store).ok().unwrap();
    assert_eq!(
        flip(&store, &second),
        Err(StoreError::Flip(FlipRefusal::NoSpare))
    );
    assert_eq!(shard_now(&store).generation.get(), GENERATION + 1);
    assert_eq!(versions(&store)[1], unsealed + 1);
    served_by_successor(&store);

    let store = replaced();
    let mut host = Host::new();
    let (hook, kept) = behind_page_read(&store, Sealing::Off);
    let mut owner = host.acquire(hook).unwrap();
    let first = kept.take().expect("the owner reached its fence write");
    assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
    assert_eq!(reads(&store).err(), Some(Wait::Fenced));
    assert_eq!(flip(&store, &first), Ok(()));
    assert_eq!(
        safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
        Err(Broken::Displaced)
    );
}

#[test]
fn a_flip_that_fails_behind_the_seal_is_retried_until_it_stands() {
    for sealing in BOTH {
        let store = replaced();
        let mut host = Host::new();
        let read = judged(&store, sealing);
        store.schedule(Arm::Timeout { commit: false });
        assert_eq!(flip(&store, &read), Err(StoreError::Unknown));
        assert_eq!(shard_now(&store).generation.get(), GENERATION);
        let (hook, kept) = behind_page_read(&store, sealing);
        let acquired = host.acquire(hook);
        let again = kept.take();
        match sealing {
            Sealing::Off => {
                let again = again.expect("the owner reached its fence write");
                let mut owner = acquired.unwrap();
                assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
                assert_eq!(flip(&store, &again), Ok(()));
                assert_eq!(
                    safe(&store, &mut host.plane, &[&owner], &[OLD, NEW]),
                    Err(Broken::Displaced)
                );
            }
            Sealing::On => {
                assert!(again.is_none());
                assert_eq!(acquired.unwrap_err(), sealed_refusal());
                assert_eq!(page_now(&store).fence, seal_over(GENERATION));
                assert_eq!(
                    flip(&store, &read),
                    Err(StoreError::Refused(Refusal::Condition))
                );
                assert_eq!(flip(&store, &reads(&store).ok().unwrap()), Ok(()));
                assert_eq!(safe(&store, &mut host.plane, &[], &[OLD]), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_parked_fence_write_lands_behind_the_step_s_read() {
    for sealing in BOTH {
        let store = replaced();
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
                assert_eq!(reads(&store).err(), Some(Wait::Fenced));
                assert_eq!(flip(&store, &read), Ok(()));
                let replaced = shard_now(&store).generation.get();
                assert_eq!((replaced, page_now(&store).fence), (GENERATION + 1, OWN));
            }
            Sealing::On => {
                assert_eq!(landed, [Outcome::NotCommitted(Refusal::Condition)]);
                assert_eq!(page_now(&store).fence, seal_over(GENERATION));
                assert_eq!(flip(&store, &read), Ok(()));
                served_by_successor(&store);
            }
        }
    }
}

#[test]
fn a_host_lost_behind_its_fence_is_recovered_on_its_volume_and_never_replaced() {
    let store = replaced();
    let mut host = Host::new();
    let mut owner = host.acquire(store.clone()).unwrap();
    assert_eq!(invalidate(&store, &mut owner, NEW), Ok(Progress::Done));
    drop(owner);
    let before = versions(&store);
    assert_eq!(reads(&store).err(), Some(Wait::Fenced));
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
    let store = replaced();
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
        "record", "host", "register", "acquire", "report", "write", "read",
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
    assert_eq!(flip(&store, &reads(&store).ok().unwrap()), Ok(()));
    served_by_successor(&store);
}
