//! Eight request drivers generate open-loop load against one owner.
//!
//! One production [`Owner`] uses `Mux` to serve eight production [`Driver`]s over separate simulated links. Each 100-microsecond round advances the links, runs each ready driver, ticks the simulated disk when the phase's device period comes due, then polls the owner. Each client draws exponential interarrival times from its own seeded stream. Goodput counts whole requests whose terminal decision falls within [`DEADLINE_US`] of submission, including the deadline itself.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use crate::net::auth::KeyEntry;
use crate::net::client::ClientConfig;
use crate::net::driver::{
    Driver, DriverConfig, DriverMemory, Limits, OperationId, Outcome, PeerMemory, Refusal, Request,
    Submit, Taken,
};
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::net::memory::{EndpointConfig, sources};
use crate::net::owner::{Bundle, Keys, Owner, OwnerConfig};
use crate::net::owner_tests::{Mux, OWNER, TestOwner, client_config};
use crate::net::packet::{PacketPool, test_arena};
use crate::net::parked::FollowConfig;
use crate::net::put::PutConfig;
use crate::net::session::Caps;
use crate::net::{FRAGMENT_LEN, fetch::Releases};
use crate::storage::owner_fixture::{Device, Shape, arena, publish, sequence_storage_for_puts};
use crate::storage::seeded::SplitMix64;
use crate::storage::{CacheVersion, EngineBudget};

use super::{ONE_SLOT, POLICY, ROUND_US, SHAPE, fixed, slot_zero};

const CLIENTS: usize = 8;
/// Microseconds from a request's submit to its deadline.
const DEADLINE_US: u64 = 20_000;
const WINDOW_ROUNDS: u64 = DEADLINE_US / ROUND_US;
const METADATA: u32 = 40;
const BODY: u32 = 20_000;
const HIT_KEYS: usize = 8;
const PUT_KEYS_A_CLIENT: usize = 8;

const PRINCIPALS: [u32; CLIENTS] = [
    0x0D01, 0x0D02, 0x0D03, 0x0D04, 0x0D05, 0x0D06, 0x0D07, 0x0D08,
];
static KEYS: [[u8; 32]; CLIENTS] = [
    [0x71; 32], [0x72; 32], [0x73; 32], [0x74; 32], [0x75; 32], [0x76; 32], [0x77; 32], [0x78; 32],
];

const LIMITS: Limits = Limits {
    metadata_cap: 64,
    body_cap: 3 * FRAGMENT_LEN,
};

/// [`OWNER`] sized for eight peers.
const OWNER8: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 4,
        window: 4,
    },
    serve: OWNER.serve,
    request_slots: 16,
    peer_requests: 2,
    get_reserve: 8,
    peer_get_reserve: 1,
    put: PutConfig {
        puts: 8,
        peer_puts: 1,
        run_waiters: 8,
        ..OWNER.put
    },
    follow: FollowConfig {
        followers: 8,
        fill_followers: 2,
        peer_followers: 2,
        wake: 4,
    },
    ..OWNER
};

#[derive(Debug, Clone, Copy)]
struct Tuning {
    owner: OwnerConfig,
    driver_entries: u32,
    device_commands_a_tick: u32,
    device_queue_depth: u16,
    link_datagrams: usize,
    fetch_retry_us_attempts: (u64, u32),
    upload_retry_us_attempts: (u64, u32),
    caller_retries: u32,
    caller_retry_wait_us: u64,
}

const TUNING: Tuning = Tuning {
    caller_retries: 0,
    caller_retry_wait_us: 0,
    owner: OWNER8,
    driver_entries: 8,
    device_commands_a_tick: 4,
    device_queue_depth: 32,
    link_datagrams: 64,
    fetch_retry_us_attempts: (3_000, 30),
    upload_retry_us_attempts: (3_000, 20),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mix {
    Hit,
    Miss,
    Put,
    Mixed,
    /// `Shared` uses `Mixed` request proportions; every client's PUTs target the same key pool as hit GETs.
    Shared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Hit,
    Miss,
    Put,
}

#[derive(Debug, Clone, Copy)]
struct Phase {
    windows: u64,
    /// Requests a second over all clients.
    load: f64,
    /// The device ticks once in this many rounds.
    device_period: u64,
    stalled_client: Option<usize>,
    flooding_client: Option<(usize, f64)>,
}

impl Phase {
    fn load_of(&self, client: usize) -> f64 {
        match self.flooding_client {
            Some((flooding, multiple)) if flooding == client => multiple * self.load,
            _ => self.load,
        }
    }

    fn steady(windows: u64, load: f64) -> Self {
        Self {
            windows,
            load,
            device_period: 1,
            stalled_client: None,
            flooding_client: None,
        }
    }
}

/// Cumulative counts and gauges at a window's end.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    offered: u64,
    table_refused: u64,
    good: u64,
    late: u64,
    outcomes: [u64; 13],
    owner_received: u64,
    owner_sent: u64,
    serve_requests: u64,
    serve_duplicates: u64,
    serve_retries: u64,
    serve_completed: u64,
    serve_errors: u64,
    dropped_replies: u64,
    refused_busy: u64,
    refused_peer: u64,
    refused_table: u64,
    refused_reads: u64,
    put_begun: u64,
    put_refused_live: u64,
    put_published: u64,
    put_failed: u64,
    parked_joined: u64,
    get_retries: u64,
    ack_retries: u64,
    links_full: u64,
    owner_active: u32,
    owner_draining: u32,
    parked_now: u32,
    client_entries: u32,
    device_commands: u32,
    put_in_progress: u64,
    caller_retries: u64,
    retry_expired: u64,
    offered_by: [u64; CLIENTS],
    good_by: [u64; CLIENTS],
    put_good_by: [u64; CLIENTS],
    latency_us_by: [u64; CLIENTS],
    slow_by: [u64; CLIENTS],
}

struct Pending {
    key: [u8; 32],
    retries: u32,
    retry_at_us: u64,
    window: usize,
    id: OperationId,
    asked: Asked,
    deadline_us: u64,
}

#[derive(Debug, Default)]
struct Log {
    counts: Counts,
    windows: Vec<Counts>,
    /// Requests submitted in each window, and those of them that ended whole within their deadline.
    by_submit: Vec<[u32; 2]>,
    start_us: u64,
    /// Each millisecond bucket from `start_us` stores three values: submission count, count of those submissions that ended whole by their deadlines, and summed latency in microseconds for that subset.
    by_ms: Vec<[u64; 3]>,
}

struct Workload {
    draws: SplitMix64,
    next_arrival_us: f64,
    pending: Vec<Pending>,
    misses: u64,
    put_ring: usize,
    put_versions: [u64; PUT_KEYS_A_CLIENT],
    refused: VecDeque<Pending>,
}

fn uniform(draws: &mut SplitMix64) -> f64 {
    ((draws.next_u64() >> 11) as f64 + 1.0) / (1u64 << 53) as f64
}

fn gap_us(draws: &mut SplitMix64, load: f64) -> f64 {
    let rate_a_us = load / CLIENTS as f64 / 1e6;
    -uniform(draws).ln() / rate_a_us
}

fn hit_key(n: usize) -> [u8; 32] {
    let mut key = [0x48; 32];
    key[0] = n as u8;
    key
}

fn miss_key(client: usize, n: u64) -> [u8; 32] {
    let mut key = [0x4D; 32];
    key[0] = client as u8;
    key[1..9].copy_from_slice(&n.to_le_bytes());
    key
}

fn put_key(client: usize, n: usize) -> [u8; 32] {
    let mut key = [0x50; 32];
    key[0] = client as u8;
    key[1] = n as u8;
    key
}

fn object() -> Vec<u8> {
    let mut draws = SplitMix64::new(0x0B1EC7);
    (0..METADATA + BODY)
        .map(|_| draws.next_u64() as u8)
        .collect()
}

/// Runs `phases` under `mix` and returns the counts at each window's end, the first phase's first window first.
fn run(seed: u64, mix: Mix, tuning: Tuning, phases: &[Phase]) -> Log {
    let _sessions = crate::storage::restart_sessions();
    let asked = tuning.owner;
    let puts = asked.put.puts;
    let shape = Shape {
        units: 512,
        slots: 2 * (HIT_KEYS + CLIENTS * PUT_KEYS_A_CLIENT),
    };
    let reads = asked.request_slots;
    let mut storage = sequence_storage_for_puts(
        LIMITS.body_cap as usize,
        shape,
        (reads, puts, puts as usize),
    );
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(
        seed,
        seed.rotate_left(32),
    ));
    let buffers = crate::storage::volume_fixture::arena_with(
        (crate::net::BUFFERS_PER_READ * reads).max(16),
        (2 * storage.fill_capacity() as u32).max(4),
    );
    let owner_packets = test_arena(8 + 24.max(puts * asked.put.window), 16_384);
    let batch = SHAPE.batch;
    let sourced = 4.max(asked.put.peer_puts);
    let client_packets: Vec<_> = (0..CLIENTS)
        .map(|_| test_arena(batch + 24, 16_384))
        .collect();
    let sourcing: Vec<_> = (0..CLIENTS).map(|_| arena(sourced)).collect();
    let owner_receive =
        PacketPool::new(&owner_packets, crate::storage::PoolKind::PacketReceive, 8).unwrap();
    let endpoint_shape = EndpointConfig {
        request_slots: asked.caps.slots,
        peer_requests: asked.caps.slots,
        receive_reserve: batch,
        batch,
        ..SHAPE
    };
    let receives: Vec<_> = client_packets
        .iter()
        .map(|packets| {
            PacketPool::new(packets, crate::storage::PoolKind::PacketReceive, batch).unwrap()
        })
        .collect();
    let mut budget = EngineBudget::new(1 << 28);
    let releases: Vec<_> = (0..CLIENTS)
        .map(|_| Releases::new(endpoint_shape.request_slots, &mut budget).unwrap())
        .collect();
    let mut ends = Vec::new();
    let mut owner_ends = Vec::new();
    let mut nets: Vec<Rc<RefCell<Net<'_>>>> = Vec::new();
    for client in 0..CLIENTS {
        let link_seed = seed.wrapping_mul(0x9E37_79B9).wrapping_add(client as u64);
        let (end, owner_end, net) = network(
            tuning.link_datagrams,
            8384,
            link_seed,
            [Faults::default(); 2],
        );
        ends.push(end);
        owner_ends.push(owner_end);
        nets.push(net);
    }
    let (volume, control) = crate::storage::volume_fixture::attach_sized(
        &storage,
        &buffers,
        tuning.device_queue_depth,
        crate::storage::volume_fixture::BUFFER,
        crate::storage::volume_fixture::MEDIA,
    )
    .expect("the volume attaches");
    let mut device = Device { volume, control };
    let bytes = object();
    for n in 0..HIT_KEYS {
        publish(
            &storage,
            &mut device,
            &hit_key(n),
            METADATA as usize,
            &bytes,
        );
    }
    let entries: Vec<KeyEntry<'_>> = (0..CLIENTS)
        .map(|client| KeyEntry {
            principal: PRINCIPALS[client],
            key: &KEYS[client],
        })
        .collect();
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let registration = cache.register().unwrap();
    let keys = Keys {
        principals: &PRINCIPALS,
        entries: &entries,
        epoch: 1,
        put: &PRINCIPALS,
    };
    let mut owner: TestOwner<'_, '_, '_> = Owner::start_with_nonce(
        asked,
        Bundle {
            cache,
            registration,
            volume,
        },
        keys,
        Mux::new(owner_ends),
        &owner_receive,
        &mut EngineBudget::new(1 << 28),
        fixed(0xA0),
    )
    .map_err(|refused| refused.error)
    .expect("the owner starts");
    let mut drivers: Vec<Driver<'_, LinkEnd<'_>>> = Vec::new();
    for (client, end) in ends.into_iter().enumerate() {
        let endpoint = endpoint_shape
            .validate(client_packets[client].config())
            .unwrap();
        let memory = DriverMemory {
            receive: &receives[client],
            endpoint,
            peers: vec![PeerMemory {
                releases: &releases[client],
                sources: sources(&sourcing[client], sourced, &mut budget).unwrap(),
            }],
            routes: crate::net::client_tests::routes(),
        };
        let base = client_config(0);
        let clients = [ClientConfig {
            principal: PRINCIPALS[client],
            caps: asked.caps,
            batch,
            fetch: crate::net::fetch::FetchConfig {
                retry_us: tuning.fetch_retry_us_attempts.0,
                attempts: tuning.fetch_retry_us_attempts.1,
                ..base.fetch
            },
            upload: crate::net::upload::UploadConfig {
                retry_us: tuning.upload_retry_us_attempts.0,
                attempts: tuning.upload_retry_us_attempts.1,
            },
            ..base
        }];
        let config = DriverConfig {
            clients: &clients,
            entries: tuning.driver_entries,
            limits: LIMITS,
            slots: &ONE_SLOT[..],
            key_function: slot_zero,
            policy: POLICY,
        };
        let driver = Driver::new(
            config,
            memory,
            end,
            &entries[client..=client],
            1,
            &mut budget,
            fixed(0xC0 + client as u8),
        )
        .expect("the driver builds");
        drivers.push(driver);
    }
    let mut workloads: Vec<Workload> = (0..CLIENTS)
        .map(|client| Workload {
            draws: SplitMix64::new(seed ^ (0xA5A5_0000 + client as u64)),
            next_arrival_us: 0.0,
            pending: Vec::new(),
            misses: 0,
            put_ring: 0,
            put_versions: [0; PUT_KEYS_A_CLIENT],
            refused: VecDeque::new(),
        })
        .collect();
    let mut turn = 0u64;
    let mut shared_versions = [0u64; HIT_KEYS];
    // Every session is open before the first phase.
    for _ in 0..5_000 {
        if (drivers.iter()).all(|driver| driver.session_generation(0) == 1) {
            break;
        }
        let now = turn * ROUND_US;
        for net in &nets {
            net.borrow_mut().advance(turn);
        }
        for driver in &mut drivers {
            driver.turn(now);
        }
        control.tick(tuning.device_commands_a_tick);
        owner.poll(now);
        turn += 1;
    }
    assert!(
        (drivers.iter()).all(|driver| driver.session_generation(0) == 1),
        "premise: every client's session opens"
    );
    let mut log = Log {
        start_us: turn * ROUND_US,
        ..Log::default()
    };
    for phase in phases {
        let start_us = (turn * ROUND_US) as f64;
        for (client, workload) in workloads.iter_mut().enumerate() {
            workload.next_arrival_us =
                start_us + gap_us(&mut workload.draws, phase.load_of(client));
        }
        for round in 0..phase.windows * WINDOW_ROUNDS {
            let now = turn * ROUND_US;
            for net in &nets {
                net.borrow_mut().advance(turn);
            }
            for (client, (driver, workload)) in drivers.iter_mut().zip(&mut workloads).enumerate() {
                let stalled = phase.stalled_client == Some(client);
                if !stalled {
                    resubmit(driver, workload, now, &mut log);
                }
                while workload.next_arrival_us <= now as f64 {
                    workload.next_arrival_us += gap_us(&mut workload.draws, phase.load_of(client));
                    if !stalled {
                        arrive(
                            client,
                            driver,
                            workload,
                            (mix, &bytes),
                            now,
                            &mut shared_versions,
                            &mut log,
                        );
                    }
                }
                if stalled {
                    continue;
                }
                driver.turn(now);
                settle(
                    client,
                    driver,
                    workload,
                    now,
                    (tuning.caller_retries, tuning.caller_retry_wait_us),
                    &mut log,
                );
            }
            if round % phase.device_period == 0 {
                control.tick(tuning.device_commands_a_tick);
            }
            owner.poll(now);
            turn += 1;
            if (round + 1) % WINDOW_ROUNDS == 0 {
                gauge(&owner, &drivers, &nets, &mut log.counts);
                log.windows.push(log.counts);
            }
        }
    }
    log.by_submit.resize(log.windows.len(), [0; 2]);
    control.drop_pending();
    log
}

fn arrive<'m>(
    client: usize,
    driver: &mut Driver<'m, LinkEnd<'m>>,
    workload: &mut Workload,
    (mix, bytes): (Mix, &[u8]),
    now: u64,
    shared_versions: &mut [u64; HIT_KEYS],
    log: &mut Log,
) {
    let asked = match mix {
        Mix::Hit => Asked::Hit,
        Mix::Miss => Asked::Miss,
        Mix::Put => Asked::Put,
        Mix::Mixed | Mix::Shared => match workload.draws.next_u64() % 10 {
            0..=6 => Asked::Hit,
            7..=8 => Asked::Miss,
            _ => Asked::Put,
        },
    };
    let mut buffer = vec![0u8; (LIMITS.metadata_cap + LIMITS.body_cap) as usize];
    let (key, request) = match asked {
        Asked::Hit => {
            let n = (workload.draws.next_u64() % HIT_KEYS as u64) as usize;
            (hit_key(n), Request::Get)
        }
        Asked::Miss => {
            workload.misses += 1;
            (miss_key(client, workload.misses), Request::Get)
        }
        Asked::Put if mix == Mix::Shared => {
            let n = (workload.draws.next_u64() % HIT_KEYS as u64) as usize;
            shared_versions[n] += 1;
            buffer[..bytes.len()].copy_from_slice(bytes);
            let put = Request::Put {
                version: CacheVersion(shared_versions[n]),
                metadata_len: METADATA,
                body_len: BODY,
                ttl_ms: 60_000,
            };
            (hit_key(n), put)
        }
        Asked::Put => {
            let n = workload.put_ring % PUT_KEYS_A_CLIENT;
            workload.put_ring += 1;
            workload.put_versions[n] += 1;
            buffer[..bytes.len()].copy_from_slice(bytes);
            let put = Request::Put {
                version: CacheVersion(workload.put_versions[n]),
                metadata_len: METADATA,
                body_len: BODY,
                ttl_ms: 60_000,
            };
            (put_key(client, n), put)
        }
    };
    let window = log.windows.len();
    if log.by_submit.len() <= window {
        log.by_submit.resize(window + 1, [0; 2]);
    }
    log.by_submit[window][0] += 1;
    log.counts.offered += 1;
    log.counts.offered_by[client] += 1;
    let deadline_us = now + DEADLINE_US;
    let ms = ((now - log.start_us) / 1_000) as usize;
    if log.by_ms.len() <= ms {
        log.by_ms.resize(ms + 1, [0; 3]);
    }
    log.by_ms[ms][0] += 1;
    let submit = Submit {
        key,
        request,
        intended_us: now,
        attempted_us: now,
        deadline_us,
        buffer: buffer.into(),
    };
    match driver.submit(submit, now) {
        Ok(id) => workload.pending.push(Pending {
            key,
            retries: 0,
            retry_at_us: 0,
            window,
            id,
            asked,
            deadline_us,
        }),
        Err(refused) => {
            assert_eq!(refused.cause, Refusal::Busy, "the submit is valid");
            log.counts.table_refused += 1;
        }
    }
}

fn get(key: [u8; 32], now: u64, deadline_us: u64) -> Submit {
    Submit {
        key,
        request: Request::Get,
        intended_us: now,
        attempted_us: now,
        deadline_us,
        buffer: vec![0u8; (LIMITS.metadata_cap + LIMITS.body_cap) as usize].into(),
    }
}

fn resubmit<'m>(
    driver: &mut Driver<'m, LinkEnd<'m>>,
    workload: &mut Workload,
    now: u64,
    log: &mut Log,
) {
    while let Some(refused) = workload.refused.pop_front() {
        if refused.deadline_us <= now {
            log.counts.retry_expired += 1;
            continue;
        }
        if refused.retry_at_us > now {
            workload.refused.push_front(refused);
            break;
        }
        match driver.submit(get(refused.key, now, refused.deadline_us), now) {
            Ok(id) => {
                log.counts.caller_retries += 1;
                workload.pending.push(Pending {
                    id,
                    retries: refused.retries + 1,
                    ..refused
                });
            }
            Err(_) => {
                workload.refused.push_front(refused);
                break;
            }
        }
    }
}

fn settle<'m>(
    client: usize,
    driver: &mut Driver<'m, LinkEnd<'m>>,
    workload: &mut Workload,
    now: u64,
    caller: (u32, u64),
    log: &mut Log,
) {
    let mut at = 0;
    while at < workload.pending.len() {
        let terminal = match driver.take(workload.pending[at].id) {
            Taken::Pending => {
                at += 1;
                continue;
            }
            Taken::Gone => panic!("a pending operation's handle names it"),
            Taken::Done(terminal) => terminal,
        };
        let mut pending = workload.pending.swap_remove(at);
        if terminal.outcome == Outcome::Pressure
            && pending.retries < caller.0
            && now < pending.deadline_us
        {
            pending.retry_at_us = now + caller.1;
            workload.refused.push_back(pending);
            continue;
        }
        {
            log.counts.outcomes[terminal.outcome as usize] += 1;
            let whole = matches!(
                (pending.asked, terminal.outcome),
                (Asked::Hit, Outcome::Complete)
                    | (Asked::Miss, Outcome::Missing)
                    | (Asked::Put, Outcome::Published)
            );
            if whole && terminal.decided_us <= pending.deadline_us {
                log.counts.good += 1;
                log.counts.good_by[client] += 1;
                if pending.asked == Asked::Put {
                    log.counts.put_good_by[client] += 1;
                }
                let latency = terminal.decided_us - (pending.deadline_us - DEADLINE_US);
                log.counts.latency_us_by[client] += latency;
                if latency > DEADLINE_US / 4 {
                    log.counts.slow_by[client] += 1;
                }
                log.by_submit[pending.window][1] += 1;
                let ms = ((pending.deadline_us - DEADLINE_US - log.start_us) / 1_000) as usize;
                log.by_ms[ms][1] += 1;
                log.by_ms[ms][2] += latency;
            } else if whole {
                log.counts.late += 1;
            }
        }
    }
}

fn gauge<'m>(
    owner: &TestOwner<'_, '_, '_>,
    drivers: &[Driver<'m, LinkEnd<'m>>],
    nets: &[Rc<RefCell<Net<'_>>>],
    counts: &mut Counts,
) {
    let report = owner.report();
    counts.owner_received = report.received;
    counts.owner_sent = report.sent;
    counts.device_commands = report.retained.commands;
    counts.parked_joined = report.parked.joined;
    let serve = owner.serve_report();
    counts.serve_requests = serve.requests;
    counts.serve_duplicates = serve.duplicates;
    counts.serve_retries = serve.retries;
    counts.serve_completed = serve.completed;
    counts.serve_errors = serve.errors;
    counts.dropped_replies = serve.dropped_replies;
    counts.refused_busy = serve.refused_pressure.busy;
    counts.refused_peer = serve.refused_pressure.peer;
    counts.refused_table = serve.refused_pressure.table;
    counts.refused_reads = serve.refused_pressure.reads;
    let put = owner.put_report();
    counts.put_begun = put.begun;
    counts.put_refused_live = put.refused_live;
    counts.put_published = put.published;
    counts.put_failed = put.failed_timed_out + put.cancelled + put.failed_other;
    counts.put_in_progress = put.refused_in_progress;
    let census = owner.census();
    counts.owner_active = census.active;
    counts.owner_draining = census.draining;
    counts.parked_now = owner.parked_count();
    counts.client_entries = drivers
        .iter()
        .map(|driver| driver.counters().entries_in_use)
        .sum();
    counts.get_retries = drivers
        .iter()
        .map(|driver| driver.counters().fetch.get_retries)
        .sum();
    counts.ack_retries = drivers
        .iter()
        .map(|driver| driver.counters().fetch.ack_retries)
        .sum();
    counts.links_full = nets
        .iter()
        .map(|net| {
            let net = net.borrow();
            net.report(0).full + net.report(1).full
        })
        .sum();
}

/// Goodput a second over windows `from..to` of `windows`.
fn goodput(windows: &[Counts], from: usize, to: usize) -> f64 {
    let before = if from == 0 { 0 } else { windows[from - 1].good };
    let good = windows[to - 1].good - before;
    good as f64 / ((to - from) as f64 * DEADLINE_US as f64 / 1e6)
}

/// Runs `job` over `jobs` on up to 24 threads at once and returns the results in the jobs' order.
fn fan<T: Send + Sync, R: Send>(jobs: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let mut results = Vec::with_capacity(jobs.len());
    for chunk in jobs.chunks(24) {
        let chunk_results: Vec<R> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|item| {
                    let job = &job;
                    std::thread::Builder::new()
                        .stack_size(64 << 20)
                        .spawn_scoped(scope, move || job(item))
                        .expect("a thread starts")
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("the run ends"))
                .collect()
        });
        results.extend(chunk_results);
    }
    results
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

const SEEDS: [u64; 3] = [11, 23, 47];

#[test]
fn smoke() {
    if unasked() {
        return;
    }
    for mix in [Mix::Hit, Mix::Miss, Mix::Put, Mix::Mixed, Mix::Shared] {
        let started = std::time::Instant::now();
        let log = run(11, mix, TUNING, &[Phase::steady(50, 2_000.0)]);
        let windows = &log.windows;
        let last = windows.last().unwrap();
        println!(
            "{mix:?}: goodput {:.0}/s over windows 10..50, {:?} in {:?}",
            goodput(windows, 10, 50),
            last,
            started.elapsed()
        );
    }
}

/// [`TUNING`] with each `name=value` of the environment's `BURST_TUNE` applied.
fn tuned() -> Tuning {
    let mut tuning = TUNING;
    let spec = std::env::var("BURST_TUNE").unwrap_or_default();
    for part in spec.split(',').filter(|part| !part.is_empty()) {
        let (name, value) = part.split_once('=').expect("name=value");
        let value: u64 = value.parse().expect("a number");
        let narrow = value as u32;
        match name {
            "request_slots" => tuning.owner.request_slots = narrow,
            "peer_requests" => tuning.owner.peer_requests = narrow,
            "session_slots" => {
                tuning.owner.caps.slots = narrow;
                tuning.owner.serve.slots = narrow;
            }
            "get_reserve" => tuning.owner.get_reserve = narrow,
            "replies" => tuning.owner.serve.replies = narrow,
            "serve_retry_us" => tuning.owner.serve.retry_us = value,
            "serve_attempts" => tuning.owner.serve.attempts = narrow,
            "linger_us" => tuning.owner.serve.linger_us = value,
            "max_wait_us" => tuning.owner.serve.max_wait_us = value,
            "puts" => {
                tuning.owner.put.puts = narrow;
                tuning.owner.put.run_waiters = narrow;
            }
            "followers" => tuning.owner.follow.followers = narrow,
            "entries" => tuning.driver_entries = narrow,
            "device" => tuning.device_commands_a_tick = narrow,
            "depth" => tuning.device_queue_depth = value as u16,
            "link" => tuning.link_datagrams = value as usize,
            "fetch_retry_us" => tuning.fetch_retry_us_attempts.0 = value,
            "fetch_attempts" => tuning.fetch_retry_us_attempts.1 = narrow,
            "upload_retry_us" => tuning.upload_retry_us_attempts.0 = value,
            "upload_attempts" => tuning.upload_retry_us_attempts.1 = narrow,
            "retry" => tuning.caller_retries = narrow,
            "retry_wait_us" => tuning.caller_retry_wait_us = value,
            other => panic!("unknown tuning {other}"),
        }
    }
    tuning
}

fn mix_named(name: &str) -> Mix {
    match name {
        "hit" => Mix::Hit,
        "miss" => Mix::Miss,
        "put" => Mix::Put,
        "mix" => Mix::Mixed,
        "shared" => Mix::Shared,
        other => panic!("unknown mix {other}"),
    }
}

fn mix_name(mix: Mix) -> &'static str {
    match mix {
        Mix::Hit => "hit",
        Mix::Miss => "miss",
        Mix::Put => "put",
        Mix::Mixed => "mix",
        Mix::Shared => "shared",
    }
}

/// The mixes of the environment's `BURST_MIXES`, all four where it names none.
fn mixes() -> Vec<Mix> {
    let named = std::env::var("BURST_MIXES").unwrap_or_else(|_| "hit,miss,put,mix".to_owned());
    named.split(',').map(mix_named).collect()
}

/// The capacity of `mix` in requests a second, from the environment's `BURST_CAP`, as `hit=..,miss=..,put=..,mix=..`.
fn capacity_of(mix: Mix) -> f64 {
    let spec = std::env::var("BURST_CAP").expect("BURST_CAP names the capacities");
    spec.split(',')
        .filter_map(|part| part.split_once('='))
        .find(|(name, _)| *name == mix_name(mix))
        .map(|(_, value)| value.parse().expect("a capacity"))
        .expect("the mix has a capacity")
}

const LADDER_STEPS: i32 = 24;
const LADDER_WARM: usize = 20;
const LADDER_WINDOWS: usize = 120;

#[test]
fn capacity_ladder() {
    if unasked() {
        return;
    }
    let tuning = tuned();
    println!("tuning {tuning:?}");
    let first: f64 = std::env::var("BURST_LADDER_FIRST")
        .map(|value| value.parse().expect("a load"))
        .unwrap_or(250.0);
    let steps: Vec<f64> = (0..LADDER_STEPS).map(|k| first * 1.25f64.powi(k)).collect();
    for mix in mixes() {
        let jobs: Vec<(f64, u64)> = steps
            .iter()
            .flat_map(|load| SEEDS.map(|seed| (*load, seed)))
            .collect();
        let results = fan(&jobs, |&(load, seed)| {
            let log = run(
                seed,
                mix,
                tuning,
                &[Phase::steady(LADDER_WINDOWS as u64, load)],
            );
            let warm = log.windows[LADDER_WARM - 1];
            let last = log.windows[LADDER_WINDOWS - 1];
            let seconds = (LADDER_WINDOWS - LADDER_WARM) as f64 * DEADLINE_US as f64 / 1e6;
            (
                goodput(&log.windows, LADDER_WARM, LADDER_WINDOWS),
                (last.offered - warm.offered) as f64 / seconds,
                (last.table_refused - warm.table_refused) as f64 / seconds,
                (last.late - warm.late) as f64 / seconds,
                last,
            )
        });
        let mut medians = Vec::new();
        for (step, load) in steps.iter().enumerate() {
            let of_step = &results[step * SEEDS.len()..(step + 1) * SEEDS.len()];
            let goods: Vec<f64> = of_step.iter().map(|result| result.0).collect();
            let middle = median(goods.clone());
            medians.push(middle);
            let last = of_step[0].4;
            println!(
                "ladder\t{}\t{load:.0}\tgood {:.0} {:.0} {:.0}\tmedian {middle:.0}\toffered {:.0}\ttable_refused {:.0}\tlate {:.0}\tseed11: active {} draining {} parked {} entries {} outcomes {:?} refused peer {} table {} busy {} reads {} get_retries {} links_full {}",
                mix_name(mix),
                goods[0],
                goods[1],
                goods[2],
                of_step[0].1,
                of_step[0].2,
                of_step[0].3,
                last.owner_active,
                last.owner_draining,
                last.parked_now,
                last.client_entries,
                &last.outcomes[1..],
                last.refused_peer,
                last.refused_table,
                last.refused_busy,
                last.refused_reads,
                last.get_retries,
                last.links_full,
            );
        }
        let highest = medians.iter().copied().fold(0.0, f64::max);
        let at = medians
            .iter()
            .position(|middle| *middle >= 0.95 * highest)
            .expect("a step reaches the highest goodput");
        println!(
            "capacity\t{}\tload {:.0}\tgoodput there {:.0}\thighest goodput {highest:.0}",
            mix_name(mix),
            steps[at],
            medians[at],
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Cause {
    /// The offered load is this multiple of the capacity.
    Burst(f64),
    SlowDevice,
    StalledClient,
    Control,
}

const WARM: usize = 10;
const BEFORE_END: usize = 40;
const WATCHED: usize = 200;

fn phases(cause: Cause, length: u64, capacity: f64) -> Vec<Phase> {
    phases_at(cause, length, base_share() * capacity, capacity)
}

fn phases_at(cause: Cause, length: u64, base: f64, capacity: f64) -> Vec<Phase> {
    let disturbed = match cause {
        Cause::Burst(multiple) => Phase::steady(length, multiple * capacity),
        Cause::SlowDevice => Phase {
            device_period: 10,
            ..Phase::steady(length, base)
        },
        Cause::StalledClient => Phase {
            stalled_client: Some(3),
            ..Phase::steady(length, base)
        },
        Cause::Control => Phase::steady(length, base),
    };
    vec![
        Phase::steady(BEFORE_END as u64, base),
        disturbed,
        Phase::steady(WATCHED as u64 + 6, base),
    ]
}

#[derive(Debug, Clone, Copy)]
struct Reading {
    /// Goodput a window before the disturbance.
    before: f64,
    /// Windows from the disturbance's end to the first of five in a row at 0.95 of `before`.
    back: Option<usize>,
    /// The share of the requests submitted before the disturbance that ended whole in time.
    share_before: f64,
    /// Windows from the disturbance's end to the first of five in a row whose submits reach 0.95 of `share_before`.
    share_back: Option<usize>,
    /// Goodput a window over the disturbance.
    during: f64,
    /// Goodput a window over the first ten windows behind it.
    after_ten: f64,
    /// Goodput a window over the last hundred windows watched.
    settled: f64,
    retries_before: f64,
    retries_settled: f64,
}

fn window_good(log: &Log, window: usize) -> u64 {
    log.windows[window].good - log.windows[window - 1].good
}

fn share(log: &Log, window: usize) -> f64 {
    let [offered, good] = log.by_submit.get(window).copied().unwrap_or([0; 2]);
    if offered == 0 {
        1.0
    } else {
        f64::from(good) / f64::from(offered)
    }
}

fn mean_good(log: &Log, from: usize, to: usize) -> f64 {
    (from..to)
        .map(|window| window_good(log, window))
        .sum::<u64>() as f64
        / (to - from) as f64
}

fn read(log: &Log, length: u64) -> Reading {
    let before = mean_good(log, WARM, BEFORE_END);
    let end = BEFORE_END + length as usize;
    let back = (end..end + WATCHED)
        .find(|first| {
            (*first..first + 5).all(|window| window_good(log, window) as f64 >= 0.95 * before)
        })
        .map(|first| first - end);
    let submitted: [u32; 2] = log.by_submit[WARM..BEFORE_END]
        .iter()
        .fold([0; 2], |sum, window| {
            [sum[0] + window[0], sum[1] + window[1]]
        });
    let share_before = f64::from(submitted[1]) / f64::from(submitted[0]);
    let share_back = (end..end + WATCHED)
        .find(|first| (*first..first + 5).all(|window| share(log, window) >= 0.95 * share_before))
        .map(|first| first - end);
    Reading {
        before,
        back,
        share_before,
        share_back,
        during: mean_good(log, BEFORE_END, end),
        after_ten: mean_good(log, end, end + 10),
        settled: mean_good(log, end + 100, end + WATCHED),
        retries_before: grown(log, WARM, BEFORE_END, |counts| counts.caller_retries) as f64
            / (BEFORE_END - WARM) as f64,
        retries_settled: grown(log, end + 100, end + WATCHED, |counts| {
            counts.caller_retries
        }) as f64
            / (WATCHED - 100) as f64,
    }
}

fn shown(back: Option<usize>) -> String {
    back.map_or_else(|| "never".to_owned(), |windows| windows.to_string())
}

/// The causes of the environment's `BURST_CAUSES`: `burst`, `device`, `stall` and `control`, all where it names none.
fn causes() -> Vec<Cause> {
    let named =
        std::env::var("BURST_CAUSES").unwrap_or_else(|_| "control,burst,device,stall".to_owned());
    named
        .split(',')
        .flat_map(|name| match name {
            "burst" => vec![Cause::Burst(1.5), Cause::Burst(2.0), Cause::Burst(4.0)],
            "device" => vec![Cause::SlowDevice],
            "stall" => vec![Cause::StalledClient],
            "control" => vec![Cause::Control],
            other => panic!("unknown cause {other}"),
        })
        .collect()
}

const LENGTHS: [u64; 3] = [1, 5, 20];

#[test]
fn rows() {
    if unasked() {
        return;
    }
    let tuning = tuned();
    println!("tuning {tuning:?}");
    let mut jobs = Vec::new();
    for mix in mixes() {
        for cause in causes() {
            for length in LENGTHS {
                for seed in SEEDS {
                    jobs.push((mix, cause, length, seed));
                }
            }
        }
    }
    let readings = fan(&jobs, |&(mix, cause, length, seed)| {
        let log = run(seed, mix, tuning, &phases(cause, length, capacity_of(mix)));
        read(&log, length)
    });
    for (row, of_row) in jobs.chunks(SEEDS.len()).zip(readings.chunks(SEEDS.len())) {
        let (mix, cause, length, _) = row[0];
        let worst = |backs: Vec<Option<usize>>| {
            if backs.iter().any(Option::is_none) {
                "never".to_owned()
            } else {
                backs.iter().flatten().max().unwrap().to_string()
            }
        };
        let backs: Vec<_> = of_row.iter().map(|reading| reading.back).collect();
        let share_backs: Vec<_> = of_row.iter().map(|reading| reading.share_back).collect();
        let column = |value: fn(&Reading) -> f64| {
            of_row
                .iter()
                .map(|reading| format!("{:.1}", value(reading)))
                .collect::<Vec<_>>()
                .join(" ")
        };
        println!(
            "row\t{}\t{cause:?}\t{length}\tback {} ({} {} {})\tshare_back {} ({} {} {})\tbefore {}\tduring {}\tafter_ten {}\tsettled {}\tshare_before {}\tretries_before {}\tretries_settled {}",
            mix_name(mix),
            worst(backs.clone()),
            shown(backs[0]),
            shown(backs[1]),
            shown(backs[2]),
            worst(share_backs.clone()),
            shown(share_backs[0]),
            shown(share_backs[1]),
            shown(share_backs[2]),
            column(|reading| reading.before),
            column(|reading| reading.during),
            column(|reading| reading.after_ten),
            column(|reading| reading.settled),
            column(|reading| reading.share_before),
            column(|reading| reading.retries_before),
            column(|reading| reading.retries_settled),
        );
    }
}

/// Prints every window of the one run the environment's `BURST_ROW` names as `mix,cause,length,seed`, where the cause is `control`, `device`, `stall` or a burst's multiple.
#[test]
fn trace() {
    if unasked() {
        return;
    }
    let tuning = tuned();
    println!("tuning {tuning:?}");
    let spec = std::env::var("BURST_ROW").expect("BURST_ROW names the run");
    let parts: Vec<&str> = spec.split(',').collect();
    let mix = mix_named(parts[0]);
    let cause = match parts[1] {
        "control" => Cause::Control,
        "device" => Cause::SlowDevice,
        "stall" => Cause::StalledClient,
        multiple => Cause::Burst(multiple.parse().expect("a multiple")),
    };
    let length: u64 = parts[2].parse().expect("a length");
    let seed: u64 = parts[3].parse().expect("a seed");
    let log = run(seed, mix, tuning, &phases(cause, length, capacity_of(mix)));
    println!("reading {:?}", read(&log, length));
    println!(
        "window\toffered\tgood\tlate\tshare\ttable_refused\tactive\tdraining\tparked\tentries\tdevice\towner_rx\towner_tx\tserve_requests\tduplicates\tserve_retries\trefused_peer\trefused_table\trefused_busy\trefused_reads\tput_refused\tget_retries\tack_retries\tlinks_full\tcaller_retries\tretry_expired\toutcomes"
    );
    let end = BEFORE_END + length as usize;
    let last: usize = std::env::var("BURST_TRACE_WINDOWS")
        .map(|value| value.parse().expect("a count"))
        .unwrap_or(60);
    for window in WARM..(end + last).min(log.windows.len()) {
        let (now, then) = (log.windows[window], log.windows[window - 1]);
        let outcomes: Vec<u64> = (1..13)
            .map(|outcome| now.outcomes[outcome] - then.outcomes[outcome])
            .collect();
        println!(
            "{}\t{}\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}",
            window as i64 - end as i64,
            now.offered - then.offered,
            now.good - then.good,
            now.late - then.late,
            share(&log, window),
            now.table_refused - then.table_refused,
            now.owner_active,
            now.owner_draining,
            now.parked_now,
            now.client_entries,
            now.device_commands,
            now.owner_received - then.owner_received,
            now.owner_sent - then.owner_sent,
            now.serve_requests - then.serve_requests,
            now.serve_duplicates - then.serve_duplicates,
            now.serve_retries - then.serve_retries,
            now.refused_peer - then.refused_peer,
            now.refused_table - then.refused_table,
            now.refused_busy - then.refused_busy,
            now.refused_reads - then.refused_reads,
            now.put_refused_live - then.put_refused_live,
            now.get_retries - then.get_retries,
            now.ack_retries - then.ack_retries,
            now.links_full - then.links_full,
            now.caller_retries - then.caller_retries,
            now.retry_expired - then.retry_expired,
            outcomes,
        );
    }
}

const STALLED: usize = 3;

fn others(by: &[u64; CLIENTS]) -> u64 {
    by.iter().sum::<u64>() - by[STALLED]
}

/// The growth of `value` over windows `from..to`.
fn grown(log: &Log, from: usize, to: usize, value: impl Fn(&Counts) -> u64) -> u64 {
    value(&log.windows[to - 1]) - value(&log.windows[from - 1])
}

fn numbers(spec: &str) -> Vec<u64> {
    spec.split(',')
        .map(|part| part.parse().expect("a number"))
        .collect()
}

/// One client takes no turn for each length of the environment's `BURST_LENGTHS` while every client's load stays at `BURST_LOAD` of the capacity; each row reads what the other seven and the stalled client then get.
#[test]
fn stall_rows() {
    if unasked() {
        return;
    }
    let tuning = tuned();
    println!("tuning {tuning:?}");
    let lengths =
        numbers(&std::env::var("BURST_LENGTHS").unwrap_or_else(|_| "1,5,20,100,500".to_owned()));
    let load_share: f64 = std::env::var("BURST_LOAD")
        .map(|value| value.parse().expect("a share"))
        .unwrap_or(0.7);
    let mut jobs = Vec::new();
    for mix in mixes() {
        for length in &lengths {
            for seed in SEEDS {
                jobs.push((mix, *length, seed));
            }
        }
    }
    let lines = fan(&jobs, |&(mix, length, seed)| {
        let load = load_share * capacity_of(mix);
        let flood: Option<f64> = std::env::var("BURST_FLOOD")
            .ok()
            .map(|value| value.parse().expect("a multiple"));
        let stall = Phase {
            stalled_client: flood.is_none().then_some(STALLED),
            flooding_client: flood.map(|multiple| (STALLED, multiple)),
            ..Phase::steady(length, load)
        };
        let script = [
            Phase::steady(BEFORE_END as u64, load),
            stall,
            Phase::steady(60, load),
        ];
        let log = run(seed, mix, tuning, &script);
        let end = BEFORE_END + length as usize;
        let spans = [(WARM, BEFORE_END), (BEFORE_END, end), (end, end + 10)];
        let a_window = |(from, to): (usize, usize), value: &dyn Fn(&Counts) -> u64| {
            grown(&log, from, to, value) as f64 / (to - from) as f64
        };
        let seven: Vec<String> = spans
            .iter()
            .map(|span| format!("{:.1}", a_window(*span, &|counts| others(&counts.good_by))))
            .collect();
        let seven_offered: Vec<String> = spans
            .iter()
            .map(|span| {
                format!(
                    "{:.1}",
                    a_window(*span, &|counts| others(&counts.offered_by))
                )
            })
            .collect();
        let seven_puts: Vec<String> = spans
            .iter()
            .map(|span| {
                format!(
                    "{:.1}",
                    a_window(*span, &|counts| others(&counts.put_good_by))
                )
            })
            .collect();
        let latency: Vec<String> = spans
            .iter()
            .map(|(from, to)| {
                let good = grown(&log, *from, *to, |counts| others(&counts.good_by));
                let sum = grown(&log, *from, *to, |counts| others(&counts.latency_us_by));
                let slow = grown(&log, *from, *to, |counts| others(&counts.slow_by));
                format!("{:.0}us/{slow}", sum as f64 / good.max(1) as f64)
            })
            .collect();
        let own: Vec<String> = spans
            .iter()
            .map(|span| format!("{:.1}", a_window(*span, &|counts| counts.good_by[STALLED])))
            .collect();
        let own_first = (end..log.windows.len())
            .find(|window| grown(&log, *window, window + 1, |counts| counts.good_by[STALLED]) > 0)
            .map(|window| window - end);
        let last = log.windows[end - 1];
        format!(
            "stall\t{}\t{length}\t{seed}\tseven good {}\tseven offered {}\tseven puts {}\tseven latency/slow {}\town good {}\town first {}\tat stall end: active {} draining {} parked {} device {}\tduring: busy {} peer {} put_in_progress {} put_refused_live {} links_full {} serve_retries {}",
            mix_name(mix),
            seven.join(" "),
            seven_offered.join(" "),
            seven_puts.join(" "),
            latency.join(" "),
            own.join(" "),
            shown(own_first),
            last.owner_active,
            last.owner_draining,
            last.parked_now,
            last.device_commands,
            grown(&log, BEFORE_END, end, |counts| counts.refused_busy),
            grown(&log, BEFORE_END, end, |counts| counts.refused_peer),
            grown(&log, BEFORE_END, end, |counts| counts.put_in_progress),
            grown(&log, BEFORE_END, end, |counts| counts.put_refused_live),
            grown(&log, BEFORE_END, end, |counts| counts.links_full),
            grown(&log, BEFORE_END, end, |counts| counts.serve_retries),
        )
    });
    for line in lines {
        println!("{line}");
    }
}

const TAIL_MS: usize = 200;

/// Sums each row's millisecond buckets over the seeds 1 to `BURST_SEEDS` and prints, for the 200 ms behind the disturbance, the first millisecond from which six in a row reach 0.95 of the share before and the first from which six in a row stay under 1.25 of the latency before.
#[test]
fn tail_rows() {
    if unasked() {
        return;
    }
    let tuning = tuned();
    println!("tuning {tuning:?}");
    let seeds: u64 = std::env::var("BURST_SEEDS")
        .map(|value| value.parse().expect("a count"))
        .unwrap_or(24);
    let lengths = numbers(&std::env::var("BURST_LENGTHS").unwrap_or_else(|_| "1,5,20".to_owned()));
    for mix in mixes() {
        for cause in causes() {
            for length in &lengths {
                let jobs: Vec<u64> = (1..=seeds).map(|k| 8 * k).collect();
                let logs = fan(&jobs, |seed| {
                    let mut script = phases(cause, *length, capacity_of(mix));
                    script[2].windows = (TAIL_MS as u64 * 1_000).div_ceil(DEADLINE_US) + 2;
                    run(*seed, mix, tuning, &script)
                });
                let window_ms = (DEADLINE_US / 1_000) as usize;
                let summed = |from: usize, to: usize| {
                    let mut sum = [0u64; 3];
                    for log in &logs {
                        for bucket in log.by_ms.iter().take(to).skip(from) {
                            for (total, value) in sum.iter_mut().zip(bucket) {
                                *total += value;
                            }
                        }
                    }
                    sum
                };
                let share = |sum: [u64; 3]| sum[1] as f64 / sum[0].max(1) as f64;
                let latency = |sum: [u64; 3]| sum[2] as f64 / sum[1].max(1) as f64;
                let before = summed(WARM * window_ms, BEFORE_END * window_ms);
                let end = (BEFORE_END + *length as usize) * window_ms;
                let after: Vec<[u64; 3]> = (0..TAIL_MS + 6)
                    .map(|ms| summed(end + ms, end + ms + 1))
                    .collect();
                let share_back = (0..TAIL_MS).find(|first| {
                    (*first..first + 6).all(|ms| share(after[ms]) >= 0.95 * share(before))
                });
                let latency_back = (0..TAIL_MS).find(|first| {
                    (*first..first + 6).all(|ms| latency(after[ms]) <= 1.25 * latency(before))
                });
                let first: Vec<String> = after[..12]
                    .iter()
                    .map(|sum| format!("{:.2}/{:.0}", share(*sum), latency(*sum)))
                    .collect();
                let rest = summed(end + 100, end + TAIL_MS);
                println!(
                    "tail\t{}\t{cause:?}\t{length}\tshare_back_ms {}\tlatency_back_ms {}\tbefore {:.3}/{:.0}us\tms 100 to 200 {:.3}/{:.0}us\tfirst 12 ms {}",
                    mix_name(mix),
                    shown(share_back),
                    shown(latency_back),
                    share(before),
                    latency(before),
                    share(rest),
                    latency(rest),
                    first.join(" "),
                );
            }
        }
    }
}

/// The steady load as a share of the capacity, from the environment's `BURST_BASE`, 0.7 where it names none.
fn base_share() -> f64 {
    std::env::var("BURST_BASE")
        .map(|value| value.parse().expect("a share"))
        .unwrap_or(0.7)
}

const HIT_CAPACITY: f64 = 17_347.0;
const BISTABLE_BASE: f64 = 0.53 * HIT_CAPACITY;

fn share_back(tuning: Tuning, seed: u64, cause: Cause) -> Option<usize> {
    let script = phases_at(cause, 1, BISTABLE_BASE, HIT_CAPACITY);
    read(&run(seed, Mix::Hit, tuning, &script), 1).share_back
}

const ASKING_AGAIN: Tuning = Tuning {
    caller_retries: u32::MAX,
    ..TUNING
};

#[test]
fn a_load_served_before_a_burst_is_served_again_within_ten_deadlines() {
    if unasked() {
        return;
    }
    for seed in SEEDS {
        assert_eq!(
            share_back(ASKING_AGAIN, seed, Cause::Control),
            Some(0),
            "premise: seed {seed} serves the load whole with no burst"
        );
        let back = share_back(ASKING_AGAIN, seed, Cause::Burst(4.0));
        assert!(
            back.is_some_and(|windows| windows <= 10),
            "seed {seed}: the load is served again {back:?} deadlines behind the burst"
        );
    }
}

#[test]
fn a_session_of_the_peers_share_serves_the_load_again_within_a_deadline() {
    if unasked() {
        return;
    }
    let mut tuning = ASKING_AGAIN;
    tuning.owner.caps.slots = tuning.owner.peer_requests;
    tuning.owner.serve.slots = tuning.owner.peer_requests;
    for seed in SEEDS {
        let back = share_back(tuning, seed, Cause::Burst(4.0));
        assert!(
            back.is_some_and(|windows| windows <= 1),
            "seed {seed}: the load is served again {back:?} deadlines behind the burst"
        );
    }
}

/// Whether the environment leaves `BURST_RUN` unset; each case of this module then returns at once.
fn unasked() -> bool {
    std::env::var_os("BURST_RUN").is_none()
}
