use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::{
    DeviceKind, LAB, PLANE, PUTS, Role, Round, SLOTS, SOURCES, Stepping, TURNS, Volume, WINDOW,
    configured, created, first_generation, fresh_tests, media, numbered, nvme_facts, planned_on,
    shared_table, single, single_reach_over, turning_key, volume_record,
};
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::records::{Namespace, Reach, VolumeId, VolumeRecord};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::lane::Lane;
use crate::host::lane::tests::SharedLog;
use crate::net::link::LinkEnd;
use crate::net::owner_tests::OWNER;
use crate::net::{Client, FragmentGeometry, RequestId, UploadOutcome};
use crate::storage::store::sim::SimStore;
use crate::storage::store::{Client as StoreClient, Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::{CacheVersion, CpuSet, WorkBudget};

const SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];
const KEYS: u64 = 150_000;
const EACH: usize = 11;
const LOOKS: u32 = 50_000;

/// `Clock` holds a store or listing call on the lane's threads until the owner's simulated time passes the call's end.
/// The owner advances simulated time only when the kernel reports that the lane's threads are asleep.
#[derive(Default)]
pub(super) struct Clock {
    state: Mutex<(u64, Vec<u64>)>,
    turned: Condvar,
    tasks: Mutex<BTreeSet<PathBuf>>,
}

impl Clock {
    pub(super) fn pass(&self, length_us: u64) -> (u64, u64) {
        let task = std::fs::read_link("/proc/thread-self").expect("the calling thread's entry");
        self.tasks
            .lock()
            .unwrap()
            .insert(Path::new("/proc").join(task));
        let mut state = self.state.lock().unwrap();
        let from = state.0;
        if from == 0 || from == u64::MAX {
            return (0, 0);
        }
        let end = from + length_us;
        state.1.push(end);
        while state.0 < end {
            let (woken, waited) = (self.turned)
                .wait_timeout(state, Duration::from_secs(10))
                .unwrap();
            assert!(
                !waited.timed_out(),
                "the owner's clock stood for ten seconds"
            );
            state = woken;
        }
        let at = state.1.iter().position(|held| *held == end);
        state.1.remove(at.expect("this call's end"));
        self.turned.notify_all();
        (from, state.0)
    }

    pub(super) fn settle(&self) {
        let tasks = self.tasks.lock().unwrap().clone();
        let runs = |task: &PathBuf| {
            let stat = std::fs::read_to_string(task.join("stat"));
            stat.is_ok_and(|stat| !stat.rsplit_once(')').unwrap().1.starts_with(" S"))
        };
        let mut asleep = 0;
        for _ in 0..LOOKS {
            if tasks.iter().any(runs) {
                asleep = 0;
                std::thread::sleep(Duration::from_micros(20));
                continue;
            }
            asleep += 1;
            if asleep == 2 {
                return;
            }
        }
        panic!("a thread of the lane never slept in {LOOKS} looks at its state: {tasks:?}");
    }

    pub(super) fn set(&self, now: u64) {
        let mut state = self.state.lock().unwrap();
        state.0 = now;
        if state.1.iter().all(|end| *end > now) {
            return;
        }
        self.turned.notify_all();
        while state.1.iter().any(|end| *end <= now) {
            state = self.turned.wait(state).unwrap();
        }
        drop(state);
        self.settle();
    }
}

struct Paced {
    store: SimStore,
    clock: Arc<Clock>,
    call_us: u64,
    throttles: u32,
}

impl Store for Paced {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.clock.pass(self.call_us);
        self.store.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.clock.pass(self.call_us);
        keys.iter().map(|key| self.store.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (at, _) = self.clock.pass(self.call_us);
        if at > 0 && self.throttles > 0 && matches!(key, Key::Shard(_)) {
            self.throttles -= 1;
            return Outcome::Throttled;
        }
        self.store.write(key, write)
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        Some(self.clock.pass(us).1)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.clock.pass(self.call_us);
        let each = |(key, write): &(Key, Write)| self.store.write(key, write);
        writes.iter().map(each).collect()
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

struct Listing {
    plane: Box<dyn ControlPlane + Send>,
    clock: Arc<Clock>,
    call_us: u64,
    spans: Arc<Mutex<Vec<(u64, u64)>>>,
}

impl ControlPlane for Listing {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let span = self.clock.pass(self.call_us);
        self.spans.lock().unwrap().push(span);
        self.plane.attachments(volume)
    }
}

#[derive(Default)]
struct Place {
    upload: Option<(RequestId, bool, u32)>,
    fill: Option<u32>,
}

/// `fill` advances one upload by a round: it supplies the object's fragments until `Client::supply` refuses one.
fn fill<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    upload: &mut Option<(RequestId, bool, u32)>,
    key: [u8; 32],
    object: &[u8],
    now: u64,
) -> Option<UploadOutcome> {
    let Some((id, prepared, supplied)) = upload else {
        let begun = client.put(key, CacheVersion(0), now, 2_000_000);
        *upload = begun.ok().map(|id| (id, false, 0));
        return None;
    };
    if let Some(outcome) = client.put_outcome(*id) {
        assert!(client.retire(*id), "an ended upload retires");
        *upload = None;
        return Some(outcome);
    }
    if !*prepared {
        let asked = client.prepare(*id, 0, object.len() as u32, 60_000);
        *prepared = asked.is_ok();
        return None;
    }
    let first = client.put_first(*id)?;
    let total = object.len() as u64;
    while u64::from(*supplied) < FragmentGeometry::cut_fragments(first, total) {
        let range = FragmentGeometry::cut_fragment(first, *supplied, total);
        let piece = &object[range.start as usize..range.end as usize];
        if client.supply(*id, *supplied, piece).is_err() {
            break;
        }
        *supplied += 1;
    }
    None
}

const POLLS: u32 = 8;

fn polled(round: &mut Round<'_, '_>) {
    for client in round.clients.iter_mut() {
        for _ in 0..POLLS {
            client.poll(round.now);
        }
    }
}

struct Set;

impl Drop for Set {
    fn drop(&mut self) {
        SLOTS.set(None);
        SOURCES.set(None);
        WINDOW.set(None);
        TURNS.set(1);
        PLANE.take();
    }
}

struct Beside {
    listing_us: u64,
    listed_each_us: u64,
    view_us: u64,
    throttles: u32,
    span_us: u64,
    least_mb_s: u64,
}

fn refills_none_refused(beside: &Beside) {
    const RUNS: u32 = 12;
    let in_time = (0..RUNS).any(|_| refilled(beside));
    assert!(
        in_time,
        "premise: a listing begins and ends in the load of one of {RUNS} runs"
    );
}

fn refilled(beside: &Beside) -> bool {
    let _memory = super::holding_mib(730);
    let config = Config {
        endpoint: OWNER.endpoint,
        keys_max: KEYS,
        volume_bytes: 9 << 30,
        object_bytes: SIZES[3] as u64,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    assert_eq!(plan.rest.units, 117_187, "premise: the rest of the kind");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let _set = Set;
    SLOTS.set(Some(EACH as u32));
    SOURCES.set(Some(32 * EACH as u32));
    WINDOW.set(Some(32));
    TURNS.set(8);
    let clock = Arc::new(Clock::default());
    let spans = Arc::new(Mutex::new(Vec::new()));
    PLANE.set(Some(super::Plane(Box::new(Listing {
        plane: Box::new(fresh_tests::plane()),
        clock: Arc::clone(&clock),
        call_us: beside.listing_us,
        spans: Arc::clone(&spans),
    }))));
    let object = vec![0x5A_u8; SIZES[3]];
    let mut places: Vec<Place> = (0..2 * EACH).map(|_| Place::default()).collect();
    let (mut placed, mut began, mut next) = (false, None::<u64>, 0_u32);
    let (mut bytes, mut least_free) = (0, u64::MAX);
    let mut refused = BTreeSet::new();
    let script = &mut |round: &mut Round<'_, '_>| {
        clock.settle();
        round.control.clear_capture();
        if !std::mem::replace(&mut placed, true) {
            let work = || WorkBudget::new(1 << 16);
            for n in 0..KEYS {
                let body = SIZES[n as usize % 4];
                let Ok(claim) = round.storage.reserve(Some(4), Some(body), &mut work()) else {
                    return;
                };
                let Ok(bound) = claim.complete(numbered(n), u64::MAX, &mut work()) else {
                    panic!("object {n} binds");
                };
                assert!(bound.publish(4, &mut work()).is_ok(), "object {n}");
            }
            panic!("premise: the payload is full ahead of the keys");
        }
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        let now = round.now;
        volume.blank_behind(&plan.layout(), now);
        let from = *began.get_or_insert(now);
        clock.set(now);
        let domain = round.storage.domain_report().expect("the domain reads");
        least_free = least_free.min(domain.free_units);
        let over = now - from >= beside.span_us;
        polled(round);
        for (at, place) in places.iter_mut().enumerate() {
            let client = &mut round.clients[at / EACH];
            if place.fill.is_none() && !over {
                next += 1;
                place.fill = Some(next);
            }
            let Some(name) = place.fill else {
                continue;
            };
            let body = &object[..SIZES[name as usize % 4]];
            let Some(end) = fill(client, &mut place.upload, turning_key(name), body, now) else {
                continue;
            };
            place.fill = None;
            match end {
                UploadOutcome::Published => bytes += body.len() as u64,
                _ => _ = refused.insert(at),
            }
        }
        polled(round);
        if over && places.iter().all(|place| place.fill.is_none()) {
            clock.set(u64::MAX);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        threaded: true,
        listing_us: beside.listed_each_us,
        view_us: beside.view_us,
        walk_slots: Some(410),
        ..LAB
    };
    let exit = single_reach_over(
        (DeviceKind::Nvme, nvme_facts(config.volume_bytes)),
        &plan,
        (config.volume_bytes, (Role::Fresh, &volume)),
        (2, Some(stepping)),
        script,
        |gate, scope, storage| {
            let store = Paced {
                store: volume.store.0.borrow().clone(),
                clock: Arc::clone(&clock),
                call_us: 20_000,
                throttles: beside.throttles,
            };
            let client = StoreClient::open(store, SharedLog::default()).unwrap();
            let cpus = CpuSet::current().expect("the case's processors");
            let started = Lane::start(gate, scope, &mut Some(client), storage, cpus);
            started.expect("the lane's threads start")
        },
    );
    assert_eq!(exit, Exit::Stopped);
    let end = began.expect("the load began") + beside.span_us;
    let spans = spans.lock().unwrap();
    let listed = spans.iter().any(|(at, to)| *at > 0 && *to <= end);
    if !listed && beside.listing_us > 0 {
        println!("the load began too late for a listing: {spans:?}");
        return false;
    }
    let puts = PUTS.get().expect("the owner's report");
    assert_eq!(
        (refused.len(), puts.reserve_refused_payload),
        (0, 0),
        "places of {} that had a fill refused, and the fills that found no free run beside a listing of \
         {} us and {} throttled writes: {least_free} units free at the least, {puts:?}",
        2 * EACH,
        beside.listing_us,
        beside.throttles
    );
    assert!(
        bytes >= beside.span_us * beside.least_mb_s,
        "premise: the load fills {} MB a second: {bytes} bytes in {} us",
        beside.least_mb_s,
        beside.span_us
    );
    true
}

/// The simulated listing period is 300 ms; the product period is 60 s.
#[test]
fn a_full_nvme_owner_refuses_none_of_its_22_refilled_places_beside_a_listing_of_181_ms() {
    refills_none_refused(&Beside {
        listing_us: 181_000,
        listed_each_us: 300_000,
        view_us: LAB.view_us,
        throttles: 0,
        span_us: 320_000,
        least_mb_s: 2_500,
    });
}

#[test]
fn a_full_nvme_owner_refuses_none_of_its_22_refilled_places_beside_a_step_throttled_three_times() {
    refills_none_refused(&Beside {
        listing_us: 0,
        listed_each_us: 2_500_000,
        view_us: 2_500_000,
        throttles: 3,
        span_us: 420_000,
        least_mb_s: 2_400,
    });
}
