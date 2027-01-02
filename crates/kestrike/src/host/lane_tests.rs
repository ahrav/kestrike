use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use super::{DEPTH, Done, GONE, Job, Lane, Listing, Mode, Monitors, Plane};
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::records::{NamedCheckpoint, Record, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::restart::tests::{volume_id, volume_record};
use crate::failover::retire::Target;
use crate::host::HostGate;
use crate::soak::store::Paced;
use crate::storage::checkpoint::tests::SESSION;
use crate::storage::checkpoint::{PossiblyNamed, SuffixBounds, SuffixLimits};
use crate::storage::page_coverage::PageRequest;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::plant::stamp;
use crate::storage::store::sim::{Arm, Shared, SimStore};
use crate::storage::store::{
    Client, Item, Key, Outcome, Read, ReadFailure, Store, StoreError, Tallied, Unavailable,
    Watermark, WatermarkLog, Write, volume_decodes,
};
use crate::storage::store_tests::{client, record, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, storage};
use crate::storage::{Bomb, CpuSet, Dropped, LoadedEnds, Storage};

/// Returns once the lane thread of `lane` has sent the completion of every job outstanding, or its body ended, and
/// adopts none: the next [`Lane::poll`] finds each, and the lane thread is between jobs until the next submit. An
/// inline lane returns at once.
///
/// # Panics
///
/// When 60 s pass with a completion unsent.
pub(crate) fn landed<S, L, P: crate::storage::Platform>(lane: &Lane<'_, S, L, P>) {
    landed_or(lane, || false);
}

pub(crate) fn threaded<S, L, P: crate::storage::Platform>(lane: &Lane<'_, S, L, P>) -> bool {
    matches!(lane.mode, Mode::Thread { .. })
}

/// [`landed`], which also returns once `held` reads true: for a test whose store holds a job's request until the
/// test releases it.
///
/// # Panics
///
/// When 60 s pass with a completion unsent and `held` false.
pub(crate) fn landed_or<S, L, P: crate::storage::Platform>(
    lane: &Lane<'_, S, L, P>,
    held: impl Fn() -> bool,
) {
    let Mode::Thread {
        waiting,
        adopted,
        lister,
        ..
    } = &lane.mode
    else {
        return;
    };
    let due = adopted + lane.outstanding.len() as u64;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let sent = waiting.landed.load(Ordering::Acquire);
        let listed = !lane.listing || lister.landed.load(Ordering::Acquire);
        if sent & GONE != 0 || (sent >= due && listed) || held() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the lane thread sent no completion in 60 s"
        );
        std::thread::yield_now();
    }
}

/// One store request as [`Locked`] saw it: the issuing thread's name and affinity mask, whether it wrote, and its key.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Request {
    pub(crate) thread: Option<String>,
    pub(crate) cpus: CpuSet,
    pub(crate) write: bool,
    pub(crate) key: Key,
}

#[derive(Clone)]
pub(crate) struct Locked {
    store: Arc<Mutex<SimStore>>,
    requests: Arc<Mutex<Vec<Request>>>,
    /// The keys of each call of several keys.
    batches: Arc<Mutex<Vec<Vec<Key>>>>,
    panic: Arc<AtomicBool>,
    bomb: Arc<AtomicBool>,
    dropped: Dropped,
}

impl Locked {
    pub(crate) fn of(shared: &Shared) -> Self {
        Self {
            store: Arc::new(Mutex::new(shared.0.borrow().clone())),
            requests: Arc::default(),
            batches: Arc::default(),
            panic: Arc::default(),
            bomb: Arc::default(),
            dropped: Arc::default(),
        }
    }

    fn issue(&self, write: bool, key: &Key) {
        let request = Request {
            thread: std::thread::current().name().map(str::to_owned),
            cpus: CpuSet::current().expect("the issuing thread's mask"),
            write,
            key: *key,
        };
        self.requests.lock().unwrap().push(request);
        assert!(!self.panic.load(Ordering::Acquire), "a planted store panic");
        if self.bomb.swap(false, Ordering::AcqRel) {
            std::panic::panic_any(Bomb(Arc::clone(&self.dropped)));
        }
    }

    pub(crate) fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    pub(crate) fn threads(&self) -> Vec<Option<String>> {
        (self.requests().into_iter())
            .map(|request| request.thread)
            .collect()
    }
}

impl Store for Locked {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.issue(false, key);
        self.store.lock().unwrap().read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.batches.lock().unwrap().push(keys.to_vec());
        keys.iter().map(|key| self.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.issue(true, key);
        self.store.lock().unwrap().write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.lock().unwrap().namespace
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

#[derive(Clone, Default)]
pub(crate) struct SharedLog(Arc<Mutex<Watermark>>);

impl WatermarkLog for SharedLog {
    fn load(&self) -> std::io::Result<Watermark> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn record(&mut self, mark: &Watermark) -> std::io::Result<()> {
        *self.0.lock().unwrap() = mark.clone();
        Ok(())
    }
}

pub(crate) fn locked_client(store: &Locked) -> Client<Locked, SharedLog> {
    Client::open(store.clone(), SharedLog::default()).unwrap()
}

fn seeded() -> Locked {
    Locked::of(&crate::storage::store_tests::seeded())
}

/// The checkpoint the [`tenured`] record names.
fn checkpoint() -> NamedCheckpoint {
    NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 0,
        units: 1,
    }
}

/// A store whose shard record names the tenure `SESSION` (`E = 1`) and the checkpoint [`checkpoint`], so a Confirm commits
/// and an Open reserves the tenure's suffix.
fn tenured() -> Locked {
    Locked::of(&tenured_store())
}

fn tenured_store() -> Shared {
    let store = Shared::new();
    let tenure = ShardRecord {
        attempts: 1,
        checkpoint: Some(checkpoint()),
        ..record()
    };
    client(&store).create_shard(tenure).unwrap();
    store
}

const HOLDS: (u64, u64) = (1_000, 4_000);

pub(crate) fn bounds() -> SuffixBounds {
    SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 1,
            queue_blocks: 8,
            oldest_ns: 1 << 40,
            uncertified: 16,
            rest_ns: 50_000_000,
        },
        step: 6,
        margin: 5,
    }
}

fn shard_read(store: &Locked) -> Read<ShardRecord> {
    locked_client(store)
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap()
}

fn set() -> PossiblyNamed {
    PossiblyNamed::new((shard(), 2), layout(), None)
}

fn raised_none(session: u64) -> LoadedEnds {
    LoadedEnds::assumed((shard(), session), record().active, &[])
}

fn view() -> Job {
    Job::View {
        volume: volume_id(),
        shard: shard(),
        sent_at: 7,
    }
}

fn confirm(store: &Locked) -> Job {
    let read = shard_read(store);
    let own = Target::of(read.value());
    Job::Confirm {
        possible: set(),
        read,
        own,
        holds: HOLDS,
    }
}

fn open(store: &Locked) -> Job {
    let read = shard_read(store);
    let own = Target::of(read.value());
    Job::Open {
        possible: set(),
        read,
        own,
        ends: raised_none(2),
        bounds: bounds(),
        holds: HOLDS,
    }
}

fn cpus() -> CpuSet {
    CpuSet::current().expect("the test thread's mask")
}

/// Runs `body` on a lane [`Lane::start`] built over `store` and placed on the test thread's mask: threaded, or
/// inline under `INLINE_RECOVERY`.
fn started<R>(
    store: &Locked,
    body: impl FnOnce(&mut Lane<'_, Locked, SharedLog, TestPlatform>) -> R,
) -> R {
    started_on(store, cpus(), body)
}

/// [`started`] with the lane placed on `on`.
fn started_on<R>(
    store: &Locked,
    on: CpuSet,
    body: impl FnOnce(&mut Lane<'_, Locked, SharedLog, TestPlatform>) -> R,
) -> R {
    let storage: Storage<TestPlatform> = storage(1);
    storage.set_attached_pair((shard(), SESSION)).unwrap();
    storage.set_attached_layout(layout()).unwrap();
    storage
        .set_block_write(crate::storage::device::BlockWrite::Atomic)
        .unwrap();
    std::thread::scope(|scope| {
        let mut lane = Lane::start(
            &HostGate::qualified(),
            scope,
            &mut Some(locked_client(store)),
            &storage,
            on,
        )
        .expect("a started lane");
        let result = body(&mut lane);
        drop(lane.end());
        result
    })
}

fn named(done: &Done) -> &'static str {
    match done {
        Done::View { .. } => "view",
        Done::Confirm { .. } => "confirm",
        Done::Open { .. } => "open",
        Done::Listing { .. } => "listing",
        Done::Page { .. } => "page",
        Done::Step { .. } => "step",
        Done::PageStep { .. } => "page-step",
        Done::Publish { .. } => "publish",
        Done::Certify { .. } => "certify",
        Done::Drop { .. } => "drop",
        Done::Transfer { .. } => "transfer",
        Done::Held => "held",
        Done::Marked => "marked",
        Done::Panicked => "panicked",
    }
}

/// Submits a [`Job::Hold`], waits until the lane thread runs it, and returns the sender that releases it.
fn hold(lane: &mut Lane<'_, Locked, SharedLog, TestPlatform>) -> mpsc::Sender<()> {
    let (started, running) = mpsc::channel();
    let (release, held) = mpsc::channel();
    lane.submit(Job::Hold {
        started,
        release: held,
    })
    .unwrap();
    running.recv().unwrap();
    release
}

/// BOUNDED, VIEW-FIRST: a second Mark and a fifth job return unrun, and the View queued last runs first.
#[test]
fn a_full_lane_refuses_and_a_queued_view_runs_first() {
    let store = seeded();
    started(&store, |lane| {
        let release = hold(lane);
        lane.submit(Job::Mark).unwrap();
        let second = lane.submit(Job::Mark).expect_err("a second Mark");
        assert!(matches!(*second, Job::Mark));
        lane.submit(confirm(&store)).unwrap();
        lane.submit(view()).unwrap();
        assert_eq!(lane.outstanding(), DEPTH);
        let fifth = lane.submit(open(&store)).expect_err("a fifth job");
        assert!(matches!(*fifth, Job::Open { .. }));
        release.send(()).unwrap();
        let order: Vec<_> = (0..DEPTH)
            .map(|_| named(&lane.wait().expect("a completion")))
            .collect();
        assert_eq!(order, ["held", "view", "marked", "confirm"]);
        assert_eq!(lane.outstanding(), 0);
        assert!(lane.poll().is_none(), "each completion lands once");
    });
}

/// STORE-OFF-POLL, READ-ORDER: a View reads the volume record, then the shard record; a Confirm commits a
/// shard-record write and an Open over its read and set reserves the tenure's suffix; every request of each job names
/// the lane thread, and each completion arrives once.
#[test]
fn each_job_kind_runs_on_the_lane_thread_and_completes_once() {
    let store = tenured();
    let read = shard_read(&store);
    let own = Target::of(read.value());
    let possible = PossiblyNamed::new((shard(), SESSION), layout(), Some(checkpoint()));
    let mut requests = store.requests().len();
    let mut issued = |store: &Locked| {
        let all = store.requests();
        let new: Vec<_> = (all[requests..].iter())
            .map(|request| (request.write, request.key))
            .collect();
        assert!(
            (all[requests..].iter()).all(|request| request.thread.as_deref() == Some("store-lane")),
            "{all:?}"
        );
        requests = all.len();
        new
    };
    started(&store, |lane| {
        lane.submit(view()).unwrap();
        match lane.wait() {
            Some(Done::View {
                sent_at: 7,
                volume: Err(StoreError::Absent),
                shard: Ok(shard_read),
            }) => assert_eq!(shard_read.value(), read.value()),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            issued(&store),
            [
                (false, Key::Volume(volume_id())),
                (false, Key::Shard(shard()))
            ],
            "the volume record, then the shard record"
        );
        lane.submit(Job::Confirm {
            possible,
            read,
            own,
            holds: HOLDS,
        })
        .unwrap();
        let Some(Done::Confirm {
            possible,
            confirmed: Ok(confirmed),
        }) = lane.wait()
        else {
            panic!("a committed Confirm");
        };
        assert!(issued(&store).contains(&(true, Key::Shard(shard()))));
        lane.submit(Job::Open {
            possible,
            read: confirmed,
            own,
            ends: raised_none(SESSION),
            bounds: bounds(),
            holds: HOLDS,
        })
        .unwrap();
        let Some(Done::Open {
            opened: Ok((reserved, _)),
            ..
        }) = lane.wait()
        else {
            panic!("a reserved Open");
        };
        let last = reserved.value().ancestry.as_slice().last().copied();
        assert_eq!(last.map(|suffix| suffix.session), Some(SESSION));
        assert!(issued(&store).contains(&(true, Key::Shard(shard()))));
        lane.submit(Job::Page {
            requests: vec![PageRequest::reread(shard(), 0)],
        })
        .unwrap();
        assert!(matches!(lane.wait(), Some(Done::Page { .. })));
        assert_eq!(issued(&store), [(false, Key::Page(shard(), 0))]);
        assert!(lane.poll().is_none());
    });
}

/// READ-ORDER: a View over a store that holds the volume record and no shard record returns the volume read and the
/// shard read's own error, from one volume read and then one shard read.
#[test]
fn a_view_returns_each_read_whatever_the_other_returned() {
    let shared = Shared::new();
    let created = client(&shared)
        .create(Key::Volume(volume_id()), volume_record())
        .unwrap();
    let store = Locked::of(&shared);
    started(&store, |lane| {
        lane.submit(view()).unwrap();
        match lane.wait() {
            Some(Done::View {
                volume: Ok(volume),
                shard: Err(StoreError::Absent),
                ..
            }) => assert_eq!(volume.value(), created.value()),
            other => panic!("{other:?}"),
        }
    });
    let keys: Vec<_> = (store.requests().into_iter())
        .map(|request| (request.write, request.key))
        .collect();
    assert_eq!(
        keys,
        [
            (false, Key::Volume(volume_id())),
            (false, Key::Shard(shard()))
        ]
    );
}

/// The volume read and the shard read of one View that `lane`, an inline lane, runs at its submit.
fn viewed(
    lane: &mut Lane<'_, Locked, SharedLog, TestPlatform>,
) -> (Read<VolumeRecord>, Read<ShardRecord>) {
    lane.submit(view()).unwrap();
    match lane.poll() {
        Some(Done::View {
            volume: Ok(volume),
            shard: Ok(shard),
            ..
        }) => (volume, shard),
        other => panic!("{other:?}"),
    }
}

/// VOLUME-MEMO: a serving owner's Views of a volume record that no write changed between them decode its stored
/// bytes once, and each returns the stored record at its stored version.
#[test]
fn two_views_of_an_unchanged_volume_record_decode_it_once() {
    let shared = crate::storage::store_tests::seeded();
    let created = client(&shared)
        .create(Key::Volume(volume_id()), volume_record())
        .unwrap();
    let store = Locked::of(&shared);
    let storage: Storage<TestPlatform> = storage(1);
    let mut lane = Lane::inline(locked_client(&store), &storage);
    let before = volume_decodes();
    for _ in 0..2 {
        assert_eq!(viewed(&mut lane).0, created);
    }
    assert_eq!(
        volume_decodes() - before,
        1,
        "two Views of an unchanged volume record decode it once"
    );
    drop(lane.end());
}

/// VOLUME-MEMO: a View behind the lane's own write of the volume record decodes the written bytes and returns the
/// written record at its version; the Views before the write and after it decode nothing more. The write is the
/// owner's pair drop, an exact-version replace over the read a View returned from the memo.
#[test]
fn a_view_behind_a_pair_drop_returns_the_written_volume_record_from_one_more_decode() {
    use crate::failover::records::EventKind;
    use crate::failover::takeover::tests::{b_host, c_host, c_pair, with_c_and_b};
    let shared = crate::storage::store_tests::seeded();
    let mut ended = with_c_and_b();
    for host in [c_host(), b_host()] {
        let at = ended.live(host).unwrap();
        let entry = (ended.events.iter_mut())
            .find(|event| event.seq == at)
            .unwrap();
        entry.kind = EventKind::Ended;
    }
    let created = client(&shared)
        .create(Key::Volume(volume_id()), ended)
        .unwrap();
    let store = Locked::of(&shared);
    let storage: Storage<TestPlatform> = storage(1);
    let mut lane = Lane::inline(locked_client(&store), &storage);
    let before = volume_decodes();
    assert_eq!(viewed(&mut lane).0, created);
    let kept = viewed(&mut lane).0;
    assert_eq!(kept, created);
    assert_eq!(
        volume_decodes() - before,
        1,
        "the two Views before the drop decode once"
    );
    lane.submit(Job::Drop {
        read: kept,
        pairs: vec![c_pair()],
        session: SESSION,
    })
    .unwrap();
    let Some(Done::Drop {
        dropped: Some(Ok(dropped)),
    }) = lane.poll()
    else {
        panic!("the drop committed");
    };
    assert_ne!(dropped.value(), created.value());
    for _ in 0..2 {
        assert_eq!(
            viewed(&mut lane).0,
            dropped,
            "a View behind the drop returns the record the drop committed"
        );
    }
    assert_eq!(
        volume_decodes() - before,
        2,
        "the Views decode the first record and the written one"
    );
    drop(lane.end());
}

/// CONTAINED: after a job completes `Panicked`, the next View on the same lane completes.
#[test]
fn a_panicking_job_completes_panicked_and_the_lane_runs_on() {
    let store = seeded();
    started(&store, |lane| {
        store.panic.store(true, Ordering::Release);
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::Panicked)));
        store.panic.store(false, Ordering::Release);
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::View { shard: Ok(_), .. })));
    });
}

/// CONTAINED: a job whose panic payload panics again as it drops completes `Panicked` once, on a threaded and on an
/// inline lane, and the next View on the same lane completes. The first payload's destructor runs once and the
/// second payload's never runs.
#[test]
fn a_panic_whose_payload_panics_on_drop_completes_panicked() {
    let store = seeded();
    let contained = |lane: &mut Lane<'_, Locked, SharedLog, TestPlatform>| {
        store.dropped.lock().unwrap().clear();
        store.bomb.store(true, Ordering::Release);
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::Panicked)));
        assert_eq!(lane.outstanding(), 0);
        assert!(lane.poll().is_none(), "the panic completes once");
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::View { shard: Ok(_), .. })));
    };
    let dropped = || store.dropped.lock().unwrap().clone();
    started(&store, contained);
    assert_eq!(dropped(), ["bomb"], "threaded");
    let storage: Storage<TestPlatform> = storage(1);
    let mut lane = Lane::inline(locked_client(&store), &storage);
    contained(&mut lane);
    drop(lane.end());
    assert_eq!(dropped(), ["bomb"], "inline");
}

/// The lane thread runs on the CPU set `start` takes, and the owner thread keeps its own mask.
#[test]
fn the_lane_thread_runs_on_its_cpu_set() {
    let owner = cpus();
    let first = owner
        .cpus()
        .next()
        .expect("a CPU in the test thread's mask");
    assert!(
        owner.len() >= 2,
        "the case needs two allowed CPUs: {owner:?}"
    );
    let one = CpuSet::from_cpus(&[first]).unwrap();
    let store = seeded();
    let before = store.requests().len();
    started_on(&store, one, |lane| {
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::View { .. })));
    });
    let requests = store.requests();
    assert!(requests.len() > before);
    assert!(
        (requests[before..].iter()).all(|request| request.cpus == one),
        "{requests:?}"
    );
    assert_eq!(cpus(), owner, "the owner thread's mask is unchanged");
}

struct Calls {
    began: mpsc::Sender<(Option<String>, CpuSet)>,
    returns: mpsc::Receiver<bool>,
}

impl ControlPlane for Calls {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let thread = std::thread::current().name().map(str::to_owned);
        let cpus = CpuSet::current().expect("the calling thread's mask");
        self.began.send((thread, cpus)).unwrap();
        assert!(self.returns.recv().unwrap(), "a planted listing panic");
        Ok(vec!["i-listed".to_owned()])
    }
}

type Began = mpsc::Receiver<(Option<String>, CpuSet)>;

fn listing() -> (Listing, Began, mpsc::Sender<bool>) {
    let (began, begun) = mpsc::channel();
    let (release, returns) = mpsc::channel();
    let listing = Listing {
        plane: Plane(Box::new(Calls { began, returns })),
        volume: volume_id(),
        sent_at: 7,
    };
    (listing, begun, release)
}

fn listed(lane: &mut Lane<'_, Locked, SharedLog, TestPlatform>) -> Done {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(done) = lane.listed() {
            return done;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the listing sent no completion in 60 s"
        );
        std::thread::yield_now();
    }
}

#[test]
fn store_jobs_complete_while_a_listing_s_call_runs_on_the_lister_s_thread() {
    let owner = cpus();
    let one = CpuSet::from_cpus(&[owner.cpus().next().expect("a CPU")]).unwrap();
    let store = seeded();
    let confirm = confirm(&store);
    started_on(&store, one, |lane| {
        let (first, begun, release) = listing();
        lane.list(first).expect("the first listing");
        assert_eq!(begun.recv(), Ok((Some("lane-listing".to_owned()), one)));
        let (second, _, _) = listing();
        assert!(
            lane.list(second).is_err(),
            "one listing is outstanding at a time"
        );
        assert_eq!((lane.outstanding(), lane.is_idle()), (0, false));
        lane.submit(view()).unwrap();
        lane.submit(confirm).unwrap();
        for wanted in ["view", "confirm"] {
            let done = lane.wait().expect("a completion beside the listing");
            assert_eq!(named(&done), wanted);
        }
        assert!(lane.listed().is_none(), "the call still runs");
        release.send(true).unwrap();
        let Done::Listing {
            plane,
            listed: Ok(names),
            sent_at: 7,
        } = listed(lane)
        else {
            panic!("the listing's completion");
        };
        assert_eq!(names, ["i-listed"]);
        assert!(lane.is_idle() && lane.listed().is_none());
        let again = Listing {
            plane,
            volume: volume_id(),
            sent_at: 8,
        };
        lane.list(again).expect("a listing behind the adoption");
        begun.recv().unwrap();
        release.send(true).unwrap();
        assert!(matches!(listed(lane), Done::Listing { sent_at: 8, .. }));
    });
    assert!(
        (store.requests().iter().skip(1))
            .all(|request| request.thread.as_deref() == Some("store-lane")),
        "a listing sends no store request: {:?}",
        store.requests()
    );
}

#[test]
fn a_panicking_listing_completes_panicked_and_both_threads_run_on() {
    let store = seeded();
    started(&store, |lane| {
        let (first, begun, release) = listing();
        lane.list(first).expect("the first listing");
        begun.recv().unwrap();
        release.send(false).unwrap();
        assert!(matches!(listed(lane), Done::Panicked));
        assert!(lane.is_idle());
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::View { shard: Ok(_), .. })));
        let (second, begun, release) = listing();
        lane.list(second).expect("a listing behind the panic");
        begun.recv().unwrap();
        release.send(true).unwrap();
        assert!(matches!(listed(lane), Done::Listing { listed: Ok(_), .. }));
    });
}

#[test]
fn closing_a_lane_waits_for_a_running_listing() {
    for by_end in [true, false] {
        let store = seeded();
        let storage: Storage<TestPlatform> = storage(1);
        let returned = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let mut lane = Lane::start(
                &HostGate::qualified(),
                scope,
                &mut Some(locked_client(&store)),
                &storage,
                cpus(),
            )
            .expect("a started lane");
            let (first, begun, release) = listing();
            lane.list(first).expect("the first listing");
            begun.recv().unwrap();
            let Mode::Thread { waiting, .. } = &lane.mode else {
                panic!("a threaded lane");
            };
            let waiting = Arc::clone(waiting);
            let returned = &returned;
            scope.spawn(move || {
                while !waiting.queue().ended {
                    std::thread::yield_now();
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
                returned.store(true, Ordering::Release);
                release.send(true).unwrap();
            });
            if by_end {
                drop(lane.end());
            } else {
                drop(lane);
            }
            assert!(
                returned.load(Ordering::Acquire),
                "the close returned ahead of the listing's call"
            );
        });
    }
}

/// The acknowledgement a test hands the next lane thread whose placement is refused: that thread sends it after it
/// sent the refusal, and then unwinds.
static REFUSED_PLACEMENT: Mutex<Option<mpsc::Sender<()>>> = Mutex::new(None);

/// Runs on a lane thread after it sent a refused placement. If a test armed [`REFUSED_PLACEMENT`], the thread
/// acknowledges and unwinds with no panic message, so its result is an unwind that only a join of its handle takes.
pub(super) fn refused_placement_sent() {
    let armed = REFUSED_PLACEMENT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(reached) = armed {
        let _ = reached.send(());
        std::panic::resume_unwind(Box::new(()));
    }
}

/// Starts a lane on a CPU set the kernel refuses, in a scope of its own, and returns whether the client stands in
/// the place `start` was given, with the count of references to the store, both read inside the scope after
/// `start` returned its error.
///
/// # Panics
///
/// As [`std::thread::scope`] does, when the lane thread unwound and no join of its handle took the unwind.
fn refused_start(store: &Locked) -> (bool, usize) {
    let storage: Storage<TestPlatform> = storage(1);
    std::thread::scope(|scope| {
        let mut client = Some(locked_client(store));
        let refused = Lane::start(
            &HostGate::qualified(),
            scope,
            &mut client,
            &storage,
            CpuSet::empty(),
        )
        .err();
        let error = refused.expect("an empty CPU set refuses the start");
        assert_eq!(error.raw_os_error(), Some(libc::EINVAL));
        (client.is_some(), Arc::strong_count(&store.store))
    })
}

/// A CPU set the kernel refuses ends the start with its error, no store request runs, and the client stays in the
/// place the start was given: when `start` returned, that place holds the client, whose reference to the store is
/// the one beside the test's. `start` joins the lane thread: in the second start that thread unwinds after it sent
/// the refusal, and a scope panics at its end for a thread that unwound unless a join of its handle took the
/// unwind, whichever of the two threads ended first. The second scope returns, so `start` joined, and the thread
/// that unwound took no client with it.
#[test]
fn a_refused_placement_ends_the_start_with_no_request() {
    let store = seeded();
    let before = store.requests().len();
    assert_eq!(
        refused_start(&store),
        (true, 2),
        "the client left its place, or a reference to the store outlived the start"
    );
    let (reached, acknowledged) = mpsc::channel();
    *REFUSED_PLACEMENT.lock().unwrap() = Some(reached);
    let joined = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| refused_start(&store)));
    assert_eq!(acknowledged.try_recv(), Ok(()), "the lane thread unwound");
    assert_eq!(
        joined.ok(),
        Some((true, 2)),
        "start returned without joining the lane thread that unwound, or that thread held the client"
    );
    assert_eq!(store.requests().len(), before);
}

/// JOINED: closing the lane, by `end` or by `Drop`, while a job runs drops the shard-record write and the View queued
/// behind it unrun, and returns only after the thread ended and its client dropped.
#[test]
fn closing_a_lane_drops_its_queued_jobs_unrun() {
    for by_end in [true, false] {
        let store = tenured();
        let read = shard_read(&store);
        let own = Target::of(read.value());
        let possible = PossiblyNamed::new((shard(), SESSION), layout(), Some(checkpoint()));
        let storage: Storage<TestPlatform> = storage(1);
        std::thread::scope(|scope| {
            let mut lane = Lane::start(
                &HostGate::qualified(),
                scope,
                &mut Some(locked_client(&store)),
                &storage,
                cpus(),
            )
            .expect("a started lane");
            let release = hold(&mut lane);
            let before = store.requests().len();
            lane.submit(Job::Confirm {
                possible,
                read,
                own,
                holds: HOLDS,
            })
            .unwrap();
            lane.submit(view()).unwrap();
            let Mode::Thread { waiting, .. } = &lane.mode else {
                panic!("a threaded lane");
            };
            let waiting = Arc::clone(waiting);
            let releaser = scope.spawn(move || {
                while !waiting.queue().ended {
                    std::thread::yield_now();
                }
                release.send(()).unwrap();
            });
            if by_end {
                drop(lane.end());
            } else {
                drop(lane);
            }
            assert_eq!(
                Arc::strong_count(&store.requests),
                1,
                "the close joined the thread and dropped its client"
            );
            releaser.join().unwrap();
            assert_eq!(
                store.requests().len(),
                before,
                "the queued Confirm and View ran no request"
            );
        });
    }
}

/// BOUNDED: `end` returns with [`DEPTH`] completions landed and none adopted, and while they wait a fifth kind and a
/// second View come back unrun.
#[test]
fn a_lane_ends_with_every_completion_unadopted() {
    let store = seeded();
    started(&store, |lane| {
        lane.submit(Job::Mark).unwrap();
        lane.submit(view()).unwrap();
        lane.submit(confirm(&store)).unwrap();
        let release = hold(lane);
        let before = store.requests().len();
        let fifth = lane.submit(open(&store)).expect_err("a fifth kind");
        assert!(matches!(*fifth, Job::Open { .. }));
        let second = lane.submit(view()).expect_err("a second View");
        assert!(matches!(*second, Job::View { .. }));
        assert_eq!(lane.outstanding(), DEPTH);
        assert_eq!(
            store.requests().len(),
            before + 1,
            "only the fixture's read ran"
        );
        release.send(()).unwrap();
    });
}

/// CONTAINED, BOUNDED: once the lane thread ended with jobs it never took, `poll` delivers the completion the thread
/// sent, then one `Panicked` for each job with none, and a later submit returns its job unrun.
#[test]
fn a_lane_whose_thread_ended_completes_the_rest_panicked_and_refuses() {
    let store = seeded();
    started(&store, |lane| {
        let release = hold(lane);
        lane.submit(Job::Mark).unwrap();
        lane.submit(view()).unwrap();
        let Mode::Thread { waiting, .. } = &lane.mode else {
            panic!("a threaded lane");
        };
        waiting.end();
        release.send(()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::Held)));
        assert!(matches!(lane.wait(), Some(Done::Panicked)));
        assert!(matches!(lane.wait(), Some(Done::Panicked)));
        assert_eq!(lane.outstanding(), 0);
        assert!(lane.poll().is_none());
        let refused = lane.submit(Job::Mark).expect_err("an ended lane");
        assert!(matches!(*refused, Job::Mark));
        assert_eq!(lane.outstanding(), 0);
    });
}

/// BOUNDED: `poll` reports the lane thread gone only after the thread closed its queue, so a later `submit` returns
/// its job unrun. The failed send makes the thread leave its loop. While the test holds the queue lock, the thread
/// cannot close the queue, so `poll` keeps returning `None`.
#[test]
fn a_poll_reports_the_thread_gone_only_once_its_queue_closed() {
    let store = seeded();
    started(&store, |lane| {
        let release = hold(lane);
        let Mode::Thread { waiting, done, .. } = &mut lane.mode else {
            panic!("a threaded lane");
        };
        let waiting = Arc::clone(waiting);
        // The lane thread's sender has no receiver from here on, and the lane's receiver no sender.
        *done = mpsc::sync_channel(DEPTH).1;
        let queue = waiting.queue();
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
        let mut gone = None;
        while gone.is_none() && std::time::Instant::now() < deadline {
            gone = lane.poll();
            std::thread::yield_now();
        }
        assert!(
            gone.is_none(),
            "a poll reported the thread gone while its queue admits a job: {gone:?}"
        );
        assert!(!queue.ended);
        drop(queue);
        assert!(matches!(lane.wait(), Some(Done::Panicked)));
        let refused = lane.submit(Job::Mark).expect_err("an ended lane");
        assert!(matches!(*refused, Job::Mark));
        assert_eq!(lane.outstanding(), 0);
    });
}

/// Returns the count of waits the lane thread of `waiting` has begun on an empty open queue, read under the queue
/// lock, once it is above `past`: the thread is inside the wait the count names, and it began that wait after the
/// read that gave `past`.
///
/// # Panics
///
/// When the lane thread ended, or 60 s pass, first.
fn waits_past(waiting: &super::Waiting, past: u64) -> u64 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let queue = waiting.queue();
        let waits = waiting.waits.load(Ordering::Relaxed);
        drop(queue);
        assert_eq!(
            waiting.landed.load(Ordering::Acquire) & GONE,
            0,
            "the lane thread ended after {waits} waits, with a wait past {past} owed"
        );
        if waits > past {
            return waits;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the lane thread began {waits} waits and none past {past}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

/// A wake of the lane thread on an empty queue leaves the thread waiting, with the queue lock sound and after it was
/// poisoned, and the thread runs the next job. `Condvar::wait` may return with no notification, so the test counts
/// no exact number of waits: it wakes the thread once with the lock sound and sees a later wait; a second thread
/// then reads the count of waits under the queue lock and panics with it, so the lock is poisoned while the lane
/// thread is inside that wait and every later return of a wait finds it poisoned; the test wakes the thread and
/// sees a wait past that count before it submits the job.
#[test]
fn a_poisoned_wake_keeps_the_lane_thread_waiting() {
    let store = seeded();
    started(&store, |lane| {
        let Mode::Thread { waiting, .. } = &lane.mode else {
            panic!("a threaded lane");
        };
        let waiting = Arc::clone(waiting);
        let first = waits_past(&waiting, 0);
        waiting.ready.notify_all();
        waits_past(&waiting, first);
        let poisoner = Arc::clone(&waiting);
        let poisoned = std::thread::spawn(move || {
            let _queue = poisoner.queue.lock();
            std::panic::panic_any(poisoner.waits.load(Ordering::Relaxed));
        });
        let payload = poisoned.join().expect_err("the poisoner panics");
        let before = *(payload.downcast::<u64>()).expect("the count of waits at the poisoning");
        assert!(before > first, "{before} waits at the poisoning");
        assert!(waiting.queue.is_poisoned());
        waiting.ready.notify_all();
        waits_past(&waiting, before);
        lane.submit(view()).unwrap();
        assert!(matches!(lane.wait(), Some(Done::View { shard: Ok(_), .. })));
    });
}

/// The lane thread copies the client's tally and alarm after each job and hands the copy back with the completion.
/// Until `poll` adopts that completion, `monitors` reads `None` and `tally` the client's tally at the lane's start,
/// though the thread has sent it; after the adoption both read the copy, which counts the job's unavailable volume
/// read and equals the client's own tally and alarm when `end` returns the client.
#[test]
fn a_threaded_lane_reads_the_monitors_its_adopted_completion_carried() {
    let shared = crate::storage::store_tests::seeded();
    shared.schedule(Arm::Pass);
    shared.schedule(Arm::Unavailable);
    let store = Locked::of(&shared);
    let mut client = locked_client(&store);
    assert!(client.read::<ShardRecord>(Key::Shard(shard())).is_ok());
    let started = client.outcomes();
    let storage: Storage<TestPlatform> = storage(1);
    std::thread::scope(|scope| {
        let mut lane = Lane::start(
            &HostGate::qualified(),
            scope,
            &mut Some(client),
            &storage,
            cpus(),
        )
        .expect("a started lane");
        lane.submit(view()).unwrap();
        let Mode::Thread { waiting, .. } = &lane.mode else {
            panic!("a threaded lane");
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while waiting.landed.load(Ordering::Acquire) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the View never landed"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(lane.monitors(), None, "the sent copy is not yet adopted");
        assert_eq!(lane.standing().outcomes, started);
        assert!(matches!(
            lane.poll(),
            Some(Done::View {
                volume: Err(StoreError::Unavailable),
                shard: Ok(_),
                ..
            })
        ));
        let monitors = lane.monitors().expect("the adopted copy");
        assert_eq!(
            monitors.outcomes.total(Tallied::Unavailable),
            started.total(Tallied::Unavailable) + 1,
            "the copy counts the View's unavailable read"
        );
        assert_eq!(lane.standing(), monitors);
        let client = lane.end();
        assert_eq!(
            monitors,
            Monitors {
                outcomes: client.outcomes(),
                alarm: client.alarm(),
                silent: client.silent(),
                calls: client.call_times(),
            },
            "the copy is the client's state after the job"
        );
    });
}

/// An inline lane issues a job's requests at its submit and lands each held completion, oldest first, only at its
/// release.
#[test]
fn an_inline_lane_runs_at_submit_and_holds_the_completion() {
    let store = seeded();
    let storage: Storage<TestPlatform> = storage(1);
    let mut lane = Lane::inline(locked_client(&store), &storage);
    lane.inline_mut().hold();
    let before = store.threads().len();
    lane.submit(view()).unwrap();
    assert_eq!(
        store.threads().len(),
        before + 2,
        "both reads ran at the submit"
    );
    lane.submit(Job::Mark).unwrap();
    lane.submit(confirm(&store)).unwrap();
    let issued = store.threads().len();
    for _ in 0..1_000 {
        assert!(lane.poll().is_none());
    }
    assert!(
        lane.submit(view()).is_err(),
        "the held View stays outstanding"
    );
    assert_eq!(lane.inline_mut().held(), 3);
    assert!(lane.inline_mut().release());
    assert!(
        lane.submit(view()).is_err(),
        "a released View stays outstanding until its adoption"
    );
    assert!(matches!(lane.poll(), Some(Done::View { .. })));
    assert!(lane.poll().is_none(), "one release lands one completion");
    assert!(lane.inline_mut().release());
    assert!(lane.inline_mut().release());
    assert!(matches!(lane.poll(), Some(Done::Marked)));
    assert!(matches!(lane.poll(), Some(Done::Confirm { .. })));
    assert!(!lane.inline_mut().release());
    assert!(lane.poll().is_none());
    assert_eq!(lane.outstanding(), 0);
    assert_eq!(store.threads().len(), issued, "releases issue no request");
    drop(lane.end());
}

#[test]
fn start_under_inline_recovery_runs_jobs_on_the_submitting_thread() {
    let store = seeded();
    let name = std::thread::current().name().map(str::to_owned);
    let before = store.threads().len();
    let was = crate::storage::INLINE_RECOVERY.with(|inline| inline.replace(true));
    started(&store, |lane| {
        lane.submit(view()).unwrap();
        assert!(matches!(lane.poll(), Some(Done::View { .. })));
    });
    crate::storage::INLINE_RECOVERY.with(|inline| inline.set(was));
    let threads = store.threads();
    assert!(threads.len() > before);
    assert!(threads[before..].iter().all(|thread| *thread == name));
}

#[test]
fn a_drop_job_replaces_the_volume_record_on_the_lane_thread_after_a_queued_view() {
    use crate::failover::records::EventKind;
    use crate::failover::takeover::tests::{b_host, b_pair, c_host, c_pair, with_c_and_b};
    use crate::storage::store::Refusal;
    let shared = Shared::new();
    let mut ended = with_c_and_b();
    for host in [c_host(), b_host()] {
        let at = ended.live(host).unwrap();
        let entry = (ended.events.iter_mut())
            .find(|event| event.seq == at)
            .unwrap();
        entry.kind = EventKind::Ended;
    }
    let read = client(&shared)
        .create(Key::Volume(volume_id()), ended)
        .unwrap();
    assert!(
        read.value().fence < SESSION,
        "a session above the fence tells a kept fence from a raised one"
    );
    let mut expected = read.value().clone();
    expected.pairs.retain(|recorded| recorded.pair != c_pair());
    let store = Locked::of(&shared);
    started(&store, |lane| {
        let release = hold(lane);
        lane.submit(Job::Drop {
            read: read.clone(),
            pairs: vec![c_pair()],
            session: SESSION,
        })
        .unwrap();
        lane.submit(view()).unwrap();
        assert!(
            lane.submit(Job::Drop {
                read: read.clone(),
                pairs: vec![c_pair()],
                session: SESSION,
            })
            .is_err(),
            "one drop job at a time"
        );
        release.send(()).unwrap();
        let order: Vec<_> = (0..3).map(|_| lane.wait().expect("a completion")).collect();
        assert_eq!(
            order.iter().map(named).collect::<Vec<_>>(),
            ["held", "view", "drop"]
        );
        let Done::Drop {
            dropped: Some(Ok(dropped)),
        } = &order[2]
        else {
            panic!("the drop committed: {:?}", order[2]);
        };
        assert_eq!(
            dropped.value(),
            &expected,
            "C's pair alone leaves, B's ended pair, the live pair, the events and the fence stay"
        );
        assert!(
            dropped
                .value()
                .pairs
                .iter()
                .any(|recorded| recorded.pair == b_pair())
        );
        lane.submit(Job::Drop {
            read: read.clone(),
            pairs: vec![c_pair()],
            session: SESSION,
        })
        .unwrap();
        assert!(
            matches!(
                lane.wait(),
                Some(Done::Drop {
                    dropped: Some(Err(StoreError::Refused(Refusal::Condition)))
                })
            ),
            "a replace over the old read loses its version condition"
        );
        lane.submit(Job::Drop {
            read: dropped.clone(),
            pairs: vec![c_pair()],
            session: SESSION,
        })
        .unwrap();
        assert!(
            matches!(lane.wait(), Some(Done::Drop { dropped: None })),
            "a pair the record no longer holds issues no request"
        );
    });
    let writes: Vec<_> = (store.requests().into_iter())
        .filter(|request| request.write)
        .collect();
    assert_eq!(writes.len(), 2);
    assert!(
        store
            .threads()
            .iter()
            .all(|thread| thread.as_deref() == Some("store-lane"))
    );
}

#[test]
fn a_drop_queued_before_a_takeover_runs_after_it_and_leaves_the_shard_recoverable() {
    use crate::failover::records::{EventKind, Record, VolumeRecord};
    use crate::failover::restart::tests::{Stored, shard_now, store as records_of};
    use crate::failover::takeover::tests::{
        Card, a_holds_c_registered, b_host, b_pair, c_host, c_pair, d_host, designate_fresh_host,
        fence_owner, fence_page_zero, shard_record, stored_c, taken, takeover_of, with_c_and_b,
    };
    let shared = records_of(shard_record(), with_c_and_b());
    fence_page_zero(&shared);
    fence_owner(&shared);
    let key = Key::Volume(volume_id());
    let item = shared.0.borrow().current(&key).cloned().unwrap();
    let ended = VolumeRecord::decode(&item.value).unwrap();
    let (at, entry) = ended.latest_entry(b_host()).unwrap();
    assert_eq!(entry.kind, EventKind::Ended);
    assert!(ended.pinned(b_host(), at).is_some());
    // A's poll read the record, and A queued the drop of B's ended pair under A's session.
    let viewed = client(&shared).read::<VolumeRecord>(key).unwrap();
    let session = crate::net::ownership::session_of(shard_record().generation.get() as u32, 8);
    let queued = Job::Drop {
        read: viewed,
        pairs: vec![b_pair()],
        session,
    };
    // C takes the shard over before the lane runs the job; the takeover writes the shard record only.
    let reservation = a_holds_c_registered();
    let mut card = Card::new(c_pair(), &reservation);
    takeover_of(&shared, c_host())
        .run(&mut client(&shared), &stored_c(), &mut card)
        .expect("C's takeover");
    assert_eq!(shard_now(&shared), taken(&shard_record(), c_host()));
    let storage: Storage<TestPlatform> = storage(1);
    let mut lane = Lane::inline(client(&shared), &storage);
    lane.submit(queued).unwrap();
    let Some(Done::Drop {
        dropped: Some(Ok(dropped)),
    }) = lane.poll()
    else {
        panic!("the deposed owner's drop commits over an unchanged volume record");
    };
    drop(lane.end());
    // The drop removed B's ended pair alone: C's pair, which C's tenure judges as its own, and A's pair, which C
    // superseded, stay recorded, and the fence is unchanged.
    let after = dropped.value();
    assert_eq!(after.enrolled(c_host()), Some(c_pair()));
    assert_eq!(after.pinned(b_host(), at), None);
    assert!(
        after
            .recorded()
            .any(|pair| *pair == crate::failover::restart::tests::own())
    );
    assert_eq!(after.events, ended.events, "the entries are unchanged");
    assert_eq!(after.fence, ended.fence);
    // The shard stays recoverable: after A and C are lost, a fresh host takes it over from C's tenure.
    let d_record = designate_fresh_host(&shared);
    fence_owner(&shared);
    let mut d_card = Card::new(d_record.pair(), &reservation);
    takeover_of(&shared, d_host())
        .run(&mut client(&shared), &Stored(Ok(d_record)), &mut d_card)
        .expect("D's takeover after the race");
    assert_eq!(shard_now(&shared).owner, d_host());
}

/// TRANSFER-OFF-POLL on the lane thread: a [`Job::Transfer`] reads the volume record after the shard read the job
/// carries, then writes the shard record, each request on the lane thread; its one completion returns the standby
/// gate with the committed record naming the target owner at the next `E`.
#[test]
fn a_transfer_runs_on_the_lane_thread_and_returns_its_gate() {
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::takeover::tests::{c_host, shard_record, with_c};
    use crate::storage::Session;
    use crate::storage::store::Outgoing;
    let shared = crate::failover::restart::tests::store(shard_record(), with_c());
    let mut owner = client(&shared);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let session = Session::activate(owner.bump(&read).unwrap()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let store = Locked::of(&shared);
    let before = store.requests().len();
    started(&store, |lane| {
        lane.submit(Job::Transfer {
            gate: StandbyGate::qualified(),
            read: read.clone(),
            outgoing: Outgoing::of(&session),
            target: c_host(),
            own: None,
        })
        .unwrap();
        let Some(Done::Transfer {
            gate: _,
            transferred: Ok(transferred),
        }) = lane.wait()
        else {
            panic!("a committed transfer");
        };
        let committed = transferred.committed().value();
        assert_eq!(
            (committed.owner, committed.standby, committed.attempts),
            (c_host(), None, read.value().attempts + 1)
        );
        assert!(lane.poll().is_none(), "one completion");
    });
    let issued = store.requests()[before..].to_vec();
    let keys: Vec<_> = issued
        .iter()
        .map(|request| (request.write, request.key))
        .collect();
    assert_eq!(
        keys,
        [
            (false, Key::Volume(volume_id())),
            (false, Key::Replacement(shard())),
            (true, Key::Shard(shard()))
        ]
    );
    assert!(
        (issued.iter()).all(|request| request.thread.as_deref() == Some("store-lane")),
        "{issued:?}"
    );
}

/// One [`Job::Transfer`] to C on a threaded lane over `shared` after an acknowledged bump, with `arm` scheduled for
/// the lane's first request: the completion's result, the `(write, key)` of each request the lane issued, and the
/// store the job ran over, a copy of `shared` taken behind the bump.
fn transfer_on_lane(
    shared: &Shared,
    arm: Option<Arm>,
) -> (
    Result<crate::storage::store::Transferred, StoreError>,
    Vec<(bool, Key)>,
    Locked,
) {
    transfer_with(shared, arm.map(|arm| vec![arm]))
}

fn transfer_with(
    shared: &Shared,
    arms: Option<Vec<Arm>>,
) -> (
    Result<crate::storage::store::Transferred, StoreError>,
    Vec<(bool, Key)>,
    Locked,
) {
    transfer_stating(shared, arms, None)
}

fn transfer_stating(
    shared: &Shared,
    arms: Option<Vec<Arm>>,
    own: Option<crate::failover::records::StatedLimits>,
) -> (
    Result<crate::storage::store::Transferred, StoreError>,
    Vec<(bool, Key)>,
    Locked,
) {
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::takeover::tests::c_host;
    use crate::storage::Session;
    use crate::storage::store::Outgoing;
    let mut owner = client(shared);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let session = Session::activate(owner.bump(&read).unwrap()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let store = Locked::of(shared);
    for arm in arms.into_iter().flatten() {
        store.store.lock().unwrap().schedule(arm);
    }
    let transferred = started(&store, |lane| {
        lane.submit(Job::Transfer {
            gate: StandbyGate::qualified(),
            read,
            outgoing: Outgoing::of(&session),
            target: c_host(),
            own,
        })
        .unwrap();
        let Some(Done::Transfer { transferred, .. }) = lane.wait() else {
            panic!("a transfer completion");
        };
        transferred
    });
    let keys = (store.requests().into_iter())
        .map(|request| (request.write, request.key))
        .collect();
    (transferred, keys, store)
}

/// ENDED-GRANTS-NOTHING on the lane thread: a [`Job::Transfer`] whose volume read fails returns that read's error,
/// and one whose target has a live attach on the shard's active volume with no pair pinned to it refuses
/// `Stale(Target)` while another volume of the same store enrolls the target. Each issues one request, the read of
/// the certified record's active volume, and issues no shard write.
#[test]
fn a_transfer_whose_enrollment_read_fails_or_finds_no_pair_on_the_active_volume_writes_nothing() {
    use crate::failover::records::VolumeId;
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{c_host, shard_record, with_c};
    let failing = crate::failover::restart::tests::store(shard_record(), with_c());
    let mut unpaired = with_c();
    unpaired.pairs.retain(|recorded| recorded.host != c_host());
    assert!(unpaired.live(c_host()).is_some() && unpaired.enrolled(c_host()).is_none());
    let elsewhere = crate::failover::restart::tests::store(shard_record(), unpaired);
    let mut other = with_c();
    other.volume = VolumeId::new("vol-0b").unwrap();
    assert_ne!(other.volume, volume_id());
    client(&elsewhere)
        .create(Key::Volume(other.volume), other)
        .unwrap();
    let rows = [
        (failing, Some(Arm::Unavailable), StoreError::Unavailable),
        (elsewhere, None, StoreError::Stale(Stale::Target)),
    ];
    for (shared, arm, refused) in rows {
        let (transferred, keys, _) = transfer_on_lane(&shared, arm);
        assert_eq!(transferred.err(), Some(refused), "{refused:?}");
        assert_eq!(
            keys,
            [(false, Key::Volume(volume_id()))],
            "{refused:?}: one volume read and no shard write"
        );
    }
}

fn limits_of(largest: u32) -> crate::failover::records::StatedLimits {
    use core::num::{NonZeroU32, NonZeroU64};
    crate::failover::records::StatedLimits {
        slots: NonZeroU64::new(64).unwrap(),
        payload_units: NonZeroU64::new(4096).unwrap(),
        reserve_units: NonZeroU64::new(1).unwrap(),
        chunk_len: NonZeroU32::new(65536).unwrap(),
        encoding: crate::storage::device::BlockWrite::Atomic,
        largest_units: NonZeroU32::new(largest).unwrap(),
        admitted: true,
    }
}

fn state_c(shared: &Shared, limits: crate::failover::records::StatedLimits) {
    use crate::failover::takeover::tests::{c_host, rewrite_volume};
    rewrite_volume(shared, |volume| {
        let own = |pair: &&mut crate::failover::records::RecordedPair| pair.host == c_host();
        volume.pairs.iter_mut().find(own).unwrap().limits = Some(limits);
    });
}

#[test]
fn a_transfer_judges_the_limits_its_volume_read_returns_and_none_stated_behind_that_read() {
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::restart::tests::shard_now;
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{c_host, rewrite, shard_record, with_c};
    use crate::storage::Session;
    use crate::storage::store::Outgoing;
    let (own, large, small) = (limits_of(40), limits_of(62), limits_of(17));
    let stale = Some(StoreError::Stale(Stale::Target));
    let rows = [
        (None, Some(own), None),
        (Some(large), Some(own), None),
        (Some(own), Some(own), None),
        (Some(small), None, None),
        (Some(small), Some(own), stale),
    ];
    for (stated, own, refused) in rows {
        let shared = crate::failover::restart::tests::store(shard_record(), with_c());
        if let Some(stated) = stated {
            state_c(&shared, stated);
        }
        let (transferred, keys, _) = transfer_stating(&shared, None, own);
        let case = format!("{stated:?} against {own:?}");
        assert_eq!(transferred.map(drop).err(), refused, "{case}");
        match refused {
            Some(_) => assert_eq!(keys, [(false, Key::Volume(volume_id()))], "{case}"),
            None => assert_eq!(keys.last(), Some(&(true, Key::Shard(shard()))), "{case}"),
        }
    }
    let condition = Some(StoreError::Refused(
        crate::storage::store::Refusal::Condition,
    ));
    for (written_back, refused) in [(true, condition), (false, None)] {
        let shared = crate::failover::restart::tests::store(shard_record(), with_c());
        state_c(&shared, large);
        let mut owner = client(&shared);
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let session = Session::activate(owner.bump(&read).unwrap()).unwrap();
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let admitted = super::admits_transfer(&mut owner, read.value(), c_host(), Some(&own));
        assert_eq!(admitted, Ok(()), "the read ahead of the statement");
        state_c(&shared, small);
        if written_back {
            rewrite(&shared, |record| record);
        }
        let gate = StandbyGate::qualified();
        let transferred = owner.transfer(&gate, &read, &Outgoing::of(&session), c_host());
        assert_eq!(transferred.map(drop).err(), refused, "{written_back}");
        let named = shard_now(&shared).owner == c_host();
        assert_eq!(named, !written_back, "the write-back alone keeps the owner");
    }
}

#[test]
fn a_transfer_over_a_volume_with_a_recorded_modification_writes_nothing() {
    use crate::failover::records::Modification;
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{c_host, shard_record, with_c};
    let rows = [
        (None, None),
        (Some(Modification::InProgress), Some(Stale::Target)),
        (Some(Modification::Completed), Some(Stale::Target)),
    ];
    for (modification, stale) in rows {
        let held = VolumeRecord {
            modification,
            ..with_c()
        };
        assert!(held.enrolled(c_host()).is_some());
        let shared = crate::failover::restart::tests::store(shard_record(), held);
        let (transferred, keys, _) = transfer_on_lane(&shared, None);
        let refused = transferred.map(drop).err();
        assert_eq!(refused, stale.map(StoreError::Stale), "{modification:?}");
        let wrote = keys.iter().any(|(write, _)| *write);
        assert_eq!(wrote, stale.is_none(), "{modification:?}: {keys:?}");
    }
}

#[test]
fn a_transfer_reads_the_receipt_of_a_named_spare_and_refuses_the_one_that_awaits_its_flip() {
    use crate::failover::loss::{Decision, Health, Phase, Receipt, decide};
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{shard_record, with_c};
    let record = shard_record();
    let (spare, _) = record.spare.expect("the fixture's spare");
    let Decision::Provision(request) = decide(&record, (record.active, Health::Lost), 0) else {
        panic!("a lone loss provisions");
    };
    let receipt = |phase| Receipt {
        request,
        layout: crate::failover::sim::layout(),
        attempt: 1,
        phase,
        held: false,
        released: false,
        fence: None,
        judged: None,
        cause: crate::failover::loss::Cause::Loss,
    };
    let awaits = receipt(Phase::Created(spare));
    let another = crate::failover::records::VolumeId::new("vol-0e").unwrap();
    let mut later = request;
    later.generation =
        crate::net::ownership::ShardGeneration::new(later.generation.get() + 1).unwrap();
    let held = Receipt {
        held: true,
        ..awaits.clone()
    };
    let of_a_later_flip = Receipt {
        request: later,
        ..awaits.clone()
    };
    let refused = Some(StoreError::Stale(Stale::Target));
    let rows = [
        (None, None, None),
        (Some(receipt(Phase::Issued)), None, None),
        (Some(receipt(Phase::Created(another))), None, None),
        (Some(of_a_later_flip), None, None),
        (Some(awaits), None, refused),
        (Some(held), None, refused),
        (None, Some(Arm::Unavailable), Some(StoreError::Unavailable)),
    ];
    for (stored, arm, expected) in rows {
        let shared = crate::failover::restart::tests::store(record, with_c());
        if let Some(stored) = &stored {
            let key = Key::Replacement(shard());
            client(&shared).create(key, stored.clone()).unwrap();
        }
        let (transferred, keys, _) = transfer_with(&shared, arm.map(|arm| vec![Arm::Pass, arm]));
        let case = format!("{stored:?} {arm:?}");
        assert_eq!(transferred.map(drop).err(), expected, "{case}");
        assert_eq!(keys[1], (false, Key::Replacement(shard())), "{case}");
        let wrote = keys.iter().any(|(write, _)| *write);
        assert_eq!(wrote, expected.is_none(), "{case}: {keys:?}");
    }
}

#[test]
fn a_transfer_refuses_an_owner_behind_a_detach_or_a_force_detach_with_no_mark() {
    use crate::failover::records::{ERA, EventKind};
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{c_host, instance_of, shard_record, with_c};
    let owner = crate::failover::restart::tests::host();
    for kind in [EventKind::Detach, EventKind::Force] {
        for bound in [false, true] {
            let mut held = with_c();
            let at = held.live(owner).unwrap();
            let entry = held.events.iter_mut().find(|event| event.seq == at);
            entry.unwrap().instance = bound.then(|| instance_of(owner));
            held.push(kind, owner, ERA).unwrap();
            assert!(held.enrolled(c_host()).is_some() && held.records_pair_of(owner));
            assert!(!held.ended(owner) || held.deposed(owner).is_none());
            let shared = crate::failover::restart::tests::store(shard_record(), held);
            let (refused, keys, _) = transfer_on_lane(&shared, None);
            let stale = Some(StoreError::Stale(Stale::Target));
            assert_eq!(refused.err(), stale, "{kind:?}, bound {bound}");
            assert_eq!(
                keys,
                [(false, Key::Volume(volume_id()))],
                "{kind:?}: no shard write"
            );
        }
    }
}

#[test]
fn a_transfer_refuses_while_the_owner_s_entry_reads_ended_and_commits_once_the_fence_marks_it() {
    use crate::failover::records::EventKind;
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{
        c_host, fence_owner, instance_of, shard_record, volume_now, with_c,
    };
    let owner = crate::failover::restart::tests::host();
    let mut ended = with_c();
    let at = ended.live(owner).unwrap();
    let entry = ended
        .events
        .iter_mut()
        .find(|event| event.seq == at)
        .unwrap();
    (entry.kind, entry.instance) = (EventKind::Ended, Some(instance_of(owner)));
    let deposing = crate::failover::restart::tests::store(shard_record(), ended);
    let (refused, keys, _) = transfer_on_lane(&deposing, None);
    assert_eq!(refused.err(), Some(StoreError::Stale(Stale::Target)));
    assert_eq!(keys, [(false, Key::Volume(volume_id()))], "no shard write");
    let marked = crate::failover::restart::tests::store(shard_record(), with_c());
    fence_owner(&marked);
    assert!(volume_now(&marked).deposed(owner).is_some());
    let (transferred, _, _) = transfer_on_lane(&marked, None);
    let committed = transferred.expect("the transfer behind the mark");
    assert_eq!(committed.committed().value().owner, c_host());
}

#[test]
fn a_transfer_over_a_volume_record_that_reads_retired_or_deleted_writes_nothing() {
    use crate::failover::records::VolumeState;
    use crate::failover::restart::tests::shard_now;
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{c_host, holder_of, shard_record, with_c};
    use crate::host::{Role, role};
    let rows = [
        (VolumeState::Active, Role::Restart),
        (VolumeState::Retired, Role::Retired),
        (VolumeState::Deleted, Role::Retired),
    ];
    for (state, by_the_role_read) in rows {
        let held = || VolumeRecord { state, ..with_c() };
        assert!(held().enrolled(c_host()).is_some());
        let shared = crate::failover::restart::tests::store(shard_record(), held());
        let (transferred, issued, store) = transfer_on_lane(&shared, None);
        let certified = shard_now(&shared);
        let left = locked_client(&store)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap()
            .into_value();
        let volume_read = (false, Key::Volume(volume_id()));
        if state == VolumeState::Active {
            assert!(transferred.is_ok(), "{transferred:?}");
            let receipt_read = (false, Key::Replacement(shard()));
            let written = (true, Key::Shard(shard()));
            assert_eq!(issued, [volume_read, receipt_read, written]);
            assert_eq!((left.owner, left.standby), (c_host(), None));
        } else {
            let refused = Some(StoreError::Stale(Stale::Target));
            assert_eq!(transferred.err(), refused, "{state:?}");
            assert_eq!(issued, [volume_read], "{state:?}: no shard write");
            assert_eq!(left, certified, "{state:?}: the owner and its standby stay");
        }
        let owned = ShardRecord {
            owner: c_host(),
            standby: None,
            ..certified
        };
        let target = crate::failover::restart::tests::store(owned, held());
        let read_role = role(&mut client(&target), shard(), &holder_of(c_host()));
        assert_eq!(read_role, Ok(by_the_role_read), "{state:?}: C named owner");
    }
}

/// HOLD-UNDER-NAMED-SHARD at a planned transfer: a shard's step acts on no volume that another shard's record owns.
/// Where another shard's name landed on the active volume's record behind C's enrollment, a [`Job::Transfer`] to C
/// refuses `Stale(Target)` behind its one volume read and issues no shard write: the shard record the job ran over
/// keeps the owner, the attempts and the standby of the record its read certified. C's role read over that store
/// returns `Retired` all the same, in its volume read and its shard read with no write, so C runs no sequence and
/// sends the volume no command. With no shard named on the record, or with the shard's own, the same transfer
/// commits C owner at the next `E` with no standby, and C reads the restart role.
#[test]
fn a_transfer_behind_another_shard_s_name_on_the_volume_record_writes_nothing_and_its_target_reads_retired()
 {
    use crate::failover::restart::tests::shard_now;
    use crate::failover::retire::Stale;
    use crate::failover::takeover::tests::{c_host, holder_of, shard_record, with_c};
    use crate::host::{Role, role};
    let another = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let rows = [
        (None, true, Role::Restart),
        (Some(shard()), true, Role::Restart),
        (Some(another), false, Role::Retired),
    ];
    for (named, commits, by_the_role_read) in rows {
        let shared = crate::failover::restart::tests::store(shard_record(), with_c());
        crate::failover::restart::tests::rename(&shared, named);
        let stored = client(&shared)
            .read::<VolumeRecord>(Key::Volume(volume_id()))
            .unwrap();
        assert_eq!(stored.value().shard, named, "the name the record holds");
        let (transferred, issued, store) = transfer_on_lane(&shared, None);
        // The job ran over a copy of `shared` taken behind the owner's bump, so `shared` still holds the record the
        // job's read certified: the owner that bumped, with C its standby.
        let certified = shard_now(&shared);
        assert_eq!(
            (certified.standby, certified.attempts),
            (Some(c_host()), shard_record().attempts + 1),
            "naming {named:?}: the certified record"
        );
        let keys = |from: usize| -> Vec<(bool, Key)> {
            (store.requests()[from..].iter())
                .map(|request| (request.write, request.key))
                .collect()
        };
        let volume_read = (false, Key::Volume(volume_id()));
        let left = locked_client(&store)
            .read::<ShardRecord>(Key::Shard(shard()))
            .unwrap()
            .into_value();
        match commits {
            true => {
                assert!(transferred.is_ok(), "naming {named:?}: {transferred:?}");
                let receipt_read = (false, Key::Replacement(shard()));
                assert_eq!(
                    issued,
                    [volume_read, receipt_read, (true, Key::Shard(shard()))],
                    "naming {named:?}: the transfer"
                );
                assert_eq!(
                    (left.owner, left.standby, left.attempts, left.active),
                    (c_host(), None, certified.attempts + 1, volume_id()),
                    "naming {named:?}: C is committed owner at the next E"
                );
            }
            false => {
                assert_eq!(
                    transferred.err(),
                    Some(StoreError::Stale(Stale::Target)),
                    "naming {named:?}"
                );
                assert_eq!(
                    issued,
                    [volume_read],
                    "naming {named:?}: one volume read and no shard write"
                );
                assert_eq!(
                    left, certified,
                    "naming {named:?}: the record keeps its owner, its standby and its attempts"
                );
            }
        }
        let before = store.requests().len();
        let read_role = role(&mut locked_client(&store), shard(), &holder_of(c_host()));
        assert_eq!(read_role, Ok(by_the_role_read), "naming {named:?}");
        assert_eq!(
            keys(before),
            [volume_read, (false, Key::Shard(shard()))],
            "naming {named:?}: the role read"
        );
    }
}
#[path = "lane_throttle_tests.rs"]
mod throttle_tests;

#[test]
fn a_contained_panic_of_an_owner_s_lane_counts_against_that_owner_and_against_no_neighbour() {
    let id = "host::lane::tests::a_contained_panic_of_an_owner_s_lane_counts_against_that_owner_and_against_no_neighbour";
    crate::exact_child::run(id, std::time::Duration::from_secs(120), || {
        use crate::host::panic_note::{adopt, mark};

        let (own, beside) = (mark(0), mark(1));
        adopt(Some(0));
        let store = seeded();
        started(&store, |lane| {
            store.panic.store(true, Ordering::Release);
            lane.submit(view()).unwrap();
            assert!(matches!(lane.wait(), Some(Done::Panicked)));
        });
        let listings = mark(0);
        started(&seeded(), |lane| {
            let (planted, _begun, release) = listing();
            lane.list(planted).expect("the one listing");
            release.send(false).unwrap();
            assert!(matches!(listed(lane), Done::Panicked));
        });
        adopt(None);
        assert!(
            own.struck() && listings.struck(),
            "each panic of the lane and of its listing shows in the mark of the owner that started the lane"
        );
        assert!(!beside.struck(), "the neighbour's mark reads none");
    });
}

/// STORE-PACED: the owner's thread submits a view and polls on while the store's wait of 300 ms stands on the lane's
/// thread, which made the request. A call of 16 reads waits once and not once a read. A lane that ran a job at its
/// submit, or a wait on the thread that submits, holds the submit for the store's time.
#[test]
fn a_paced_store_holds_the_lane_s_thread_and_no_submit_of_the_owner_s() {
    const LEAST: std::time::Duration = std::time::Duration::from_millis(300);
    let shared = crate::storage::store_tests::seeded();
    client(&shared)
        .create(Key::Volume(volume_id()), volume_record())
        .unwrap();
    let store = Locked::of(&shared);
    let storage: Storage<TestPlatform> = storage(1);
    let mut paced = Paced::over(store.clone(), LEAST.as_micros() as u64);
    let began = std::time::Instant::now();
    assert_eq!(paced.read_all(&[Key::Shard(shard()); 16]).len(), 16);
    let took = began.elapsed();
    assert!(
        took >= LEAST && took < 16 * LEAST,
        "one wait a call and none a key: {took:?}"
    );
    let asked = std::mem::take(&mut *store.batches.lock().unwrap());
    assert_eq!(
        asked,
        [vec![Key::Shard(shard()); 16]],
        "one call of the store's"
    );
    let opened = Client::open(paced, SharedLog::default()).unwrap();
    let ahead = store.requests().len();
    std::thread::scope(|scope| {
        let gate = HostGate::qualified();
        let mut lane = Lane::start(&gate, scope, &mut Some(opened), &storage, cpus()).unwrap();
        let began = std::time::Instant::now();
        lane.submit(view()).unwrap();
        assert!(lane.poll().is_none(), "the view still waits at the store");
        assert!(began.elapsed() < LEAST, "the submit held its caller");
        assert!(matches!(lane.wait(), Some(Done::View { .. })));
        assert!(
            began.elapsed() >= LEAST,
            "the store answered ahead of its pace"
        );
        drop(lane.end());
    });
    let threads = store.threads();
    assert_eq!(threads.len() - ahead, 2, "two reads a view");
    let batches = store.batches.lock().unwrap();
    assert!(batches.is_empty(), "the view makes two calls: {batches:?}");
    let lanes = |thread: &Option<String>| thread.as_deref() == Some("store-lane");
    assert!(threads[ahead..].iter().all(lanes), "{threads:?}");
}

/// What another writer commits ahead of one answer of [`Moving`].
#[derive(Clone, Copy, Debug)]
enum Commits {
    None,
    Volume,
    Shard,
    ShardThenVolume,
}

/// One call that [`Moving`] took.
#[derive(Clone, Debug, PartialEq)]
enum Call {
    One(Key),
    Several(Vec<Key>),
}

/// What [`Moving`] answers one key with.
#[derive(Clone, Copy, Debug)]
enum Answer {
    Current,
    /// No value, as at an outage.
    Unavailable,
    /// No value, since the answer was lost on its way: the one failure that the client may send again.
    Lost,
    /// The record's version before the current one.
    Earlier,
}

/// The store's history and the calls it took, which a test holds beside the lane's [`Moving`].
struct World {
    /// The commits ahead of each of the next answers, and the answer; behind the last one the store stands still.
    script: VecDeque<(Commits, Answer)>,
    /// `shard_at[v]` is the shard record's version when the store committed version `v` of the volume record.
    shard_at: Vec<u64>,
    calls: Vec<Call>,
}

/// A store whose two records take commits between its answers. It records each call with every key of it.
struct Moving {
    inner: Shared,
    world: Rc<RefCell<World>>,
}

impl Moving {
    fn commit(&self, commits: Commits) {
        let rewrite = |key: Key, edit: &dyn Fn(Vec<u8>) -> Vec<u8>| {
            let held = self.inner.0.borrow().current(&key).cloned().unwrap();
            let write = Write::Exact {
                expect: held.version,
                value: edit(held.value),
            };
            match self.inner.0.borrow_mut().write(&key, &write) {
                Outcome::Committed(version) => version.get(),
                other => panic!("{other:?}"),
            }
        };
        if matches!(commits, Commits::Shard | Commits::ShardThenVolume) {
            rewrite(Key::Shard(shard()), &|held| held);
        }
        if matches!(commits, Commits::Volume | Commits::ShardThenVolume) {
            // Each version holds bytes of its own, so a value of another version differs.
            let version = rewrite(Key::Volume(volume_id()), &|held| {
                let mut held = VolumeRecord::decode(&held).unwrap();
                held.events[0].era += 1;
                held.encode()
            });
            let store = self.inner.0.borrow();
            let shard = store.current(&Key::Shard(shard())).unwrap().version.get();
            let shard_at = &mut self.world.borrow_mut().shard_at;
            assert_eq!(version as usize, shard_at.len());
            shard_at.push(shard);
        }
    }

    fn answer(&mut self, key: &Key) -> Result<Option<Item>, ReadFailure> {
        let next = self.world.borrow_mut().script.pop_front();
        let (commits, answer) = next.unwrap_or((Commits::None, Answer::Current));
        self.commit(commits);
        match answer {
            Answer::Current => self.inner.read_cause(key),
            Answer::Unavailable => Err(ReadFailure::Other),
            Answer::Lost => Err(ReadFailure::Lost),
            Answer::Earlier => {
                let store = self.inner.0.borrow();
                let [.., earlier, _] = store.versions(key) else {
                    panic!("one version of {key:?}");
                };
                Ok(Some(earlier.clone()))
            }
        }
    }
}

impl Store for Moving {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.read_cause(key).map_err(|_| Unavailable)
    }

    fn read_cause(&mut self, key: &Key) -> Result<Option<Item>, ReadFailure> {
        self.world.borrow_mut().calls.push(Call::One(*key));
        self.answer(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let reads = self.read_all_cause(keys).into_iter();
        reads.map(|read| read.map_err(|_| Unavailable)).collect()
    }

    fn read_all_cause(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, ReadFailure>> {
        self.world
            .borrow_mut()
            .calls
            .push(Call::Several(keys.to_vec()));
        keys.iter().map(|key| self.answer(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// An isolated lane over a store that holds version 1 of the volume record and of the shard record.
struct Isolated<'a> {
    lane: Lane<'a, Moving, SharedLog, TestPlatform>,
    inner: Shared,
    world: Rc<RefCell<World>>,
    sent_at: u64,
}

/// The two results of one view.
type Viewed = (
    Result<Read<VolumeRecord>, StoreError>,
    Result<Read<ShardRecord>, StoreError>,
);

impl<'a> Isolated<'a> {
    fn new(storage: &'a Storage<TestPlatform>) -> Self {
        let inner = crate::storage::store_tests::seeded();
        let volume = client(&inner)
            .create(Key::Volume(volume_id()), volume_record())
            .unwrap();
        let held = inner.0.borrow().current(&Key::Shard(shard())).cloned();
        assert_eq!(
            (volume.version().get(), held.unwrap().version.get()),
            (1, 1)
        );
        let world = Rc::new(RefCell::new(World {
            script: VecDeque::new(),
            shard_at: vec![0, 1],
            calls: Vec::new(),
        }));
        let store = Moving {
            inner: inner.clone(),
            world: Rc::clone(&world),
        };
        Self {
            lane: Lane::inline(Client::open(store, SharedLog::default()).unwrap(), storage),
            inner,
            world,
            sent_at: 0,
        }
    }

    /// Runs one view over `script` and returns its results with the calls it made.
    fn view(&mut self, script: &[(Commits, Answer)]) -> (Viewed, Vec<Call>) {
        self.world.borrow_mut().script = script.iter().copied().collect();
        self.sent_at += 1;
        let job = Job::View {
            volume: volume_id(),
            shard: shard(),
            sent_at: self.sent_at,
        };
        self.lane.submit(job).unwrap();
        let Some(Done::View {
            sent_at,
            volume,
            shard,
        }) = self.lane.poll()
        else {
            panic!("the inline lane returns the view");
        };
        assert_eq!(sent_at, self.sent_at);
        let calls = std::mem::take(&mut self.world.borrow_mut().calls);
        ((volume, shard), calls)
    }

    /// The versions that one view over `script` returns, `None` for a record with no answer. The view makes one call
    /// for the volume record and then one for the shard record. Each record it returns is the one the store
    /// committed at that version, and the shard read bears the view's own sample.
    fn versions(&mut self, script: &[(Commits, Answer)]) -> (Option<u64>, Option<u64>) {
        let ((volume, shard_read), calls) = self.view(script);
        let keys = [Key::Volume(volume_id()), Key::Shard(shard())];
        assert_eq!(calls, keys.map(Call::One), "{script:?}");
        let store = self.inner.0.borrow();
        let committed = |key: &Key, version: u64| &store.versions(key)[version as usize - 1].value;
        let volume = answered(volume).map(|read| {
            let version = read.version().get();
            assert_eq!(read.value().encode(), *committed(&keys[0], version));
            version
        });
        let shard = answered(shard_read).map(|read| {
            let version = read.version().get();
            assert_eq!(read.value().encode(), *committed(&keys[1], version));
            assert_eq!(stamp(&read), Some(self.sent_at));
            version
        });
        (volume, shard)
    }
}

/// The read a view returned, or `None` where the store gave no value.
fn answered<R>(read: Result<Read<R>, StoreError>) -> Option<Read<R>> {
    match read {
        Ok(read) => Some(read),
        Err(StoreError::Unavailable) => None,
        Err(error) => panic!("{error:?}"),
    }
}

/// A view makes two calls of one key each and returns what each answered: the first view, one over records that
/// stand still, one behind a new version of the volume record, one that finds neither record, and the view behind
/// it. Where one of the two has no answer, the other one's answer still comes back. No answer is asked for again, a
/// lost one included.
#[test]
fn a_view_makes_one_call_for_each_record_and_returns_what_each_answered() {
    use Answer::{Current, Lost, Unavailable};
    use Commits::{None as Quiet, Volume};
    let storage: Storage<TestPlatform> = storage(1);
    let mut isolated = Isolated::new(&storage);
    for (case, script, versions) in [
        ("the first", [(Quiet, Current); 2], (Some(1), Some(1))),
        ("a steady", [(Quiet, Current); 2], (Some(1), Some(1))),
        (
            "a moved",
            [(Volume, Current), (Quiet, Current)],
            (Some(2), Some(1)),
        ),
        ("a failed", [(Quiet, Unavailable); 2], (None, None)),
        (
            "one behind a failure",
            [(Quiet, Current); 2],
            (Some(2), Some(1)),
        ),
        (
            "one with no volume record",
            [(Volume, Unavailable), (Quiet, Current)],
            (None, Some(1)),
        ),
        (
            "one with no shard record",
            [(Volume, Current), (Quiet, Unavailable)],
            (Some(4), None),
        ),
        (
            "one whose shard answer is lost",
            [(Quiet, Current), (Quiet, Lost)],
            (Some(4), None),
        ),
        ("the last", [(Quiet, Current); 2], (Some(4), Some(1))),
    ] {
        assert_eq!(isolated.versions(&script), versions, "{case} view");
    }
}

/// READ-ORDER, by versions worked by hand: commits of the two records ahead of a view's first call and between its two
/// calls. A view ahead of it has read version 1 of both.
#[test]
fn a_view_returns_the_versions_that_stood_at_its_two_calls() {
    use Commits::{None as Quiet, Shard, ShardThenVolume, Volume};
    for (commits, versions) in [
        ([Quiet, Quiet], (1, 1)),
        ([Quiet, Volume], (1, 1)),
        ([Quiet, Shard], (1, 2)),
        ([Quiet, ShardThenVolume], (1, 2)),
        ([Volume, Quiet], (2, 1)),
        ([Shard, Quiet], (1, 2)),
        ([ShardThenVolume, Quiet], (2, 2)),
        ([ShardThenVolume, ShardThenVolume], (2, 3)),
    ] {
        let storage: Storage<TestPlatform> = storage(1);
        let mut isolated = Isolated::new(&storage);
        assert_eq!(isolated.versions(&[]), (Some(1), Some(1)));
        let script = commits.map(|commits| (commits, Answer::Current));
        let (volume, shard) = versions;
        assert_eq!(
            isolated.versions(&script),
            (Some(volume), Some(shard)),
            "{commits:?}"
        );
    }
}

/// READ-ORDER under drawn commits and drawn outages: no view returns a shard record older than the one that stood
/// when its volume record was committed.
#[test]
fn no_view_returns_a_shard_version_below_the_one_at_its_volume_version_s_commit() {
    for seed in [1, 2, 3] {
        let storage: Storage<TestPlatform> = storage(1);
        let mut isolated = Isolated::new(&storage);
        let mut draws = SplitMix64::new(seed);
        let (mut judged, mut between) = (0_u64, 0_u64);
        for _ in 0..20_000 {
            let script = [(); 2].map(|()| {
                let commits = match draws.below(10) {
                    0 | 1 => Commits::Volume,
                    2 => Commits::Shard,
                    3 => Commits::ShardThenVolume,
                    _ => Commits::None,
                };
                let answer = match draws.below(20) {
                    0 => Answer::Unavailable,
                    _ => Answer::Current,
                };
                (commits, answer)
            });
            let (Some(volume), Some(shard)) = isolated.versions(&script) else {
                continue;
            };
            let at_commit = isolated.world.borrow().shard_at[volume as usize];
            assert!(
                shard >= at_commit,
                "seed {seed}: {volume} and {shard}, {at_commit} at its commit"
            );
            judged += 1;
            between += u64::from(matches!(script[1].0, Commits::ShardThenVolume));
        }
        // Of 20,000 views 361 in 400 get both answers, and one in ten of those has both commits between its calls.
        // Three in ten of the 40,000 calls stand behind a commit of the volume record.
        let committed = (isolated
            .inner
            .0
            .borrow()
            .versions(&Key::Volume(volume_id())))
        .len();
        assert!(
            committed > 10_000,
            "seed {seed}: {committed} versions of the volume record"
        );
        assert!(judged > 17_000, "seed {seed}: {judged} views judged");
        assert!(
            between > 1_500,
            "seed {seed}: {between} views with both commits between their calls"
        );
    }
}

/// WATERMARK: a volume record below the version that the client has read withdraws the client at that answer, so the
/// view sends no read of the shard record, and the next view sends none of either.
#[test]
fn a_view_whose_volume_answer_regresses_sends_no_shard_read() {
    let storage: Storage<TestPlatform> = storage(1);
    let mut isolated = Isolated::new(&storage);
    let moved = [
        (Commits::Volume, Answer::Current),
        (Commits::None, Answer::Current),
    ];
    assert_eq!(isolated.versions(&moved), (Some(2), Some(1)));
    let ((volume, shard_read), calls) = isolated.view(&[(Commits::None, Answer::Earlier)]);
    assert!(
        matches!(volume, Err(StoreError::Regression(_))),
        "{volume:?}"
    );
    assert!(
        matches!(shard_read, Err(StoreError::Withdrawn)),
        "{shard_read:?}"
    );
    assert_eq!(calls, [Call::One(Key::Volume(volume_id()))]);
    let ((volume, shard_read), calls) = isolated.view(&[]);
    assert!(matches!(volume, Err(StoreError::Withdrawn)), "{volume:?}");
    assert!(
        matches!(shard_read, Err(StoreError::Withdrawn)),
        "{shard_read:?}"
    );
    assert_eq!(calls, []);
}
