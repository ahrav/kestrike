//! The harness times every turn of the production owner over the simulated link and device under an
//! open-loop load of small hits, and records what each turn held and what each hit waited.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::net_unit_test! { $($test)* } };
}

use std::collections::VecDeque;

use super::client::ClientConfig;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, client_config};
use super::put::PutConfig;
use super::put_tests::{SOURCES, Scene, TURNLAB_BATCH, scene_built};
use super::requests::RequestId;
use super::serve::ServeConfig;
use super::session::Caps;
use super::upload::PrepareRefused;
use crate::storage::checkpoint::Cut;
use crate::storage::owner_fixture::{
    Shape, TestPlatform, sequence_storage_for_puts, try_reserve_at,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::volume_fixture::TURNLAB_MEDIA;
use crate::storage::{CacheVersion, WorkBudget, WritableFill};
use crate::storage::{CaptureConfig, CapturePolicy, EngineBudget};
use crate::turnclock as tc;

pub(crate) fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(default)
}

#[derive(Debug, Clone)]
struct Params {
    label: String,
    slots: usize,
    units: usize,
    objects: u64,
    object_len: usize,
    hot: u64,
    hot_tail: bool,
    request_slots: u32,
    session_slots: u32,
    batch: u32,
    maintain_work: usize,
    copy_bytes: usize,
    concurrency: usize,
    cap_hits: u64,
    load_pct: u64,
    rate: u64,
    hits: u64,
    put_len: usize,
    put_every_us: u64,
    put_fresh: bool,
    inv_every_us: u64,
    put_lanes: usize,
    get_backlog: u32,
    put_window: u32,
    supply_gap_ns: u64,
    capture: u64,
    storm: u64,
    capture_at_us: u64,
    body_cap: usize,
    seed: u64,
    max_rounds: u64,
    latency_us: u64,
    depth: u16,
    burst: u32,
    get_budget_us: u64,
    retry_us: u64,
    event: u64,
    event_at_hits: u64,
    event_live: usize,
    rate2: u64,
    rate2_at_us: u64,
    track_us: u64,
    stall_at_us: u64,
    stall_us: u64,
    client_retry_us: u64,
    client_attempts: u32,
    link_cap: usize,
    age_unit_us: u64,
    client_batch: u32,
    client_polls: u32,
    big_len: usize,
    big_objects: u64,
    big_lanes: usize,
    big_every_us: u64,
    big_clients: u64,
    pace_rate: u64,
    pace_burst: u64,
    get_window: u32,
    hit_clients: u64,
    span_ms: u64,
    shape_bps: u64,
    big_spread_us: u64,
    allow_bps: u64,
    allow_burst: u64,
    big_first: bool,
    hold_big: u64,
    hold_small: u64,
    closed_puts: bool,
    open_cap: bool,
    put_pct: bool,
    write_bps: u64,
    latency_spread_us: u64,
    replies: u32,
    cover: bool,
    purges: u64,
    purge_at_us: u64,
    purge_per_round: u64,
    purge_client: usize,
    purge_resident: bool,
    purge_again_us: u64,
    page_ms: u64,
}

fn purge_key(i: u64, resident: bool) -> [u8; 32] {
    let mut key = [0u8; 32];
    let head = i | (if resident { 0x52u64 } else { 0x50u64 } << 56);
    key[0..8].copy_from_slice(&head.to_le_bytes());
    key[8..16].copy_from_slice(&i.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes());
    key[16..24].copy_from_slice(&i.to_le_bytes());
    key
}

type StoreClient = crate::storage::store::Client<
    crate::storage::store::sim::Shared,
    crate::storage::store::sim::MemLog,
>;

#[derive(Default)]
struct Purge {
    sent: u64,
    again: u64,
    refused: u64,
    acked: u64,
    first_ns: u64,
    last_sent_ns: u64,
    last_ack_ns: u64,
    take_first_ns: u64,
    take_last_ns: u64,
    inv_at: u64,
    turn_inv_max: u64,
    turns_with: u64,
    held_max: u64,
    jobs: u64,
    requests: u64,
    entries: u64,
    nexts: u64,
    others: u64,
    withdrawn: u64,
    job: Option<(Vec<crate::storage::page_coverage::PageRequest>, u64)>,
    next: Vec<crate::storage::page_coverage::PageRequest>,
    after: Option<u16>,
    acknowledged: Vec<crate::storage::page_coverage::Entry>,
}

impl Params {
    fn from_env() -> Self {
        let slots = env("TURNLAB_POOL", 1024) as usize;
        let objects = env("TURNLAB_OBJECTS", slots as u64 / 2);
        Self {
            label: std::env::var("TURNLAB_LABEL").unwrap_or_else(|_| "run".into()),
            slots,
            units: env("TURNLAB_UNITS", 2 * slots as u64 + 4096) as usize,
            objects,
            object_len: env("TURNLAB_OBJECT_LEN", 1000) as usize,
            hot: env("TURNLAB_HOT", objects),
            hot_tail: env("TURNLAB_HOT_TAIL", 0) != 0,
            request_slots: env("TURNLAB_REQUEST_SLOTS", 80) as u32,
            session_slots: env("TURNLAB_SESSION_SLOTS", 16) as u32,
            batch: env("TURNLAB_BATCH", 8) as u32,
            maintain_work: env("TURNLAB_MAINTAIN_WORK", 1 << 12) as usize,
            copy_bytes: env("TURNLAB_COPY_BYTES", 1 << 16) as usize,
            concurrency: env("TURNLAB_CONCURRENCY", 4) as usize,
            cap_hits: env("TURNLAB_CAP_HITS", 100_000),
            load_pct: env("TURNLAB_LOAD_PCT", 70),
            rate: env("TURNLAB_RATE", 0),
            hits: env("TURNLAB_HITS", 300_000),
            put_len: env("TURNLAB_PUT_LEN", 0) as usize,
            put_every_us: env("TURNLAB_PUT_EVERY_US", 1_000),
            put_fresh: env("TURNLAB_PUT_FRESH", 0) != 0,
            inv_every_us: env("TURNLAB_INV_EVERY_US", 0),
            put_lanes: env("TURNLAB_PUT_LANES", 1) as usize,
            get_backlog: env("TURNLAB_GET_BACKLOG", u64::from(u32::MAX)) as u32,
            put_window: env("TURNLAB_PUT_WINDOW", 4) as u32,
            supply_gap_ns: env("TURNLAB_SUPPLY_GAP_NS", 0),
            capture: env("TURNLAB_CAPTURE", 0),
            storm: env("TURNLAB_STORM", 64),
            capture_at_us: env("TURNLAB_CAPTURE_AT_US", 100_000),
            body_cap: env("TURNLAB_BODY_CAP", 1 << 20) as usize,
            seed: env("TURNLAB_SEED", 7),
            max_rounds: env("TURNLAB_MAX_ROUNDS", 200_000_000),
            latency_us: env("TURNLAB_LATENCY_US", 0),
            depth: env("TURNLAB_DEPTH", 0) as u16,
            burst: env("TURNLAB_BURST", 0) as u32,
            get_budget_us: env("TURNLAB_GET_BUDGET_US", 30_000_000),
            retry_us: env("TURNLAB_RETRY_US", 2_000),
            event: env("TURNLAB_EVENT", 0),
            event_at_hits: env("TURNLAB_EVENT_AT_HITS", 100_000),
            event_live: env("TURNLAB_EVENT_LIVE", 64) as usize,
            rate2: env("TURNLAB_RATE2", 0),
            rate2_at_us: env("TURNLAB_RATE2_AT_US", 300_000),
            track_us: env("TURNLAB_TRACK_US", 0),
            stall_at_us: env("TURNLAB_STALL_AT_US", 0),
            stall_us: env("TURNLAB_STALL_US", 0),
            client_retry_us: env("TURNLAB_CLIENT_RETRY_US", 3_000),
            client_attempts: env("TURNLAB_CLIENT_ATTEMPTS", 30) as u32,
            link_cap: env("TURNLAB_LINK_CAP", 0) as usize,
            age_unit_us: env("TURNLAB_AGE_UNIT_US", 1_000),
            client_batch: env("TURNLAB_CLIENT_BATCH", 8) as u32,
            client_polls: env("TURNLAB_CLIENT_POLLS", 1) as u32,
            big_len: env("TURNLAB_BIG_LEN", 0) as usize,
            big_objects: env("TURNLAB_BIG_OBJECTS", 64),
            big_lanes: env("TURNLAB_BIG_LANES", 0) as usize,
            big_every_us: env("TURNLAB_BIG_EVERY_US", 0),
            big_clients: env("TURNLAB_BIG_CLIENTS", 1),
            pace_rate: env("TURNLAB_PACE_RATE", 0),
            pace_burst: env("TURNLAB_PACE_BURST", 0),
            get_window: env("TURNLAB_GET_WINDOW", 4) as u32,
            hit_clients: env("TURNLAB_HIT_CLIENTS", 3),
            span_ms: env("TURNLAB_SPAN_MS", 0),
            shape_bps: env("TURNLAB_SHAPE_BPS", 0),
            big_spread_us: env("TURNLAB_BIG_SPREAD_US", 0),
            allow_bps: env("TURNLAB_ALLOW_BPS", 0),
            allow_burst: env("TURNLAB_ALLOW_BURST", 1 << 20),
            big_first: env("TURNLAB_BIG_FIRST", 0) != 0,
            hold_big: env("TURNLAB_HOLD_BIG", 0),
            hold_small: env("TURNLAB_HOLD_SMALL", 0),
            closed_puts: env("TURNLAB_CLOSED_PUTS", 0) != 0,
            open_cap: env("TURNLAB_OPEN_CAP", 0) != 0,
            put_pct: env("TURNLAB_PUT_PCT", 0) != 0,
            write_bps: env("TURNLAB_WRITE_BPS", 0),
            latency_spread_us: env("TURNLAB_LATENCY_SPREAD_US", 0),
            replies: env("TURNLAB_REPLIES", 0) as u32,
            cover: env("TURNLAB_COVER", 0) != 0,
            purges: env("TURNLAB_PURGES", 0),
            purge_at_us: env("TURNLAB_PURGE_AT_US", 300_000),
            purge_per_round: env("TURNLAB_PURGE_PER_ROUND", 4096),
            purge_client: env("TURNLAB_PURGE_CLIENT", 1) as usize,
            purge_resident: env("TURNLAB_PURGE_RESIDENT", 0) != 0,
            purge_again_us: env("TURNLAB_PURGE_AGAIN_US", 0),
            page_ms: env("TURNLAB_PAGE_MS", 5),
        }
    }

    fn owner(&self) -> OwnerConfig {
        OwnerConfig {
            caps: Caps {
                slots: self.session_slots,
                window: self.put_window.max(4).max(self.get_window),
            },
            serve: ServeConfig {
                slots: self.session_slots,
                replies: match self.replies {
                    0 => OWNER.serve.replies.max(2 * self.session_slots),
                    replies => replies,
                },
                retry_us: self.retry_us,
                rate_per_sec: match self.pace_rate {
                    0 => OWNER.serve.rate_per_sec,
                    rate => rate,
                },
                burst: match self.pace_burst {
                    0 => OWNER.serve.burst,
                    burst => burst,
                },
                ..OWNER.serve
            },
            batch: self.batch,
            request_slots: self.request_slots,
            peer_requests: env("TURNLAB_PEER_REQUESTS", u64::from(self.request_slots / 2)) as u32,
            maintain_work: self.maintain_work,
            put: PutConfig {
                puts: env("TURNLAB_PUTS", 2 * self.put_lanes as u64) as u32,
                peer_puts: env("TURNLAB_PEER_PUTS", self.put_lanes as u64) as u32,
                run_waiters: env("TURNLAB_RUN_WAITERS", 2 * self.put_lanes as u64) as u32,
                get_backlog: self.get_backlog,
                window: self.put_window,
                copy_bytes: self.copy_bytes,
                ..OWNER.put
            },
            ..OWNER
        }
    }

    fn client(&self) -> ClientConfig {
        ClientConfig {
            caps: Caps {
                slots: self.session_slots,
                window: self.put_window.max(4).max(self.get_window),
            },
            fetch: super::fetch::FetchConfig {
                boxes: (4 * self.session_slots).max(env("TURNLAB_BOXES", 0) as u32),
                retry_us: self.client_retry_us,
                attempts: self.client_attempts,
                window: self.get_window,
            },
            batch: self.client_batch,
            ..client_config(0)
        }
    }
}

fn hit_key(i: u64) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[0] = 0x48;
    key[8..16].copy_from_slice(&i.to_le_bytes());
    key[16..24].copy_from_slice(&i.wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes());
    key
}

fn put_key(i: u64) -> [u8; 32] {
    let mut key = hit_key(i);
    key[0] = 0x55;
    key
}

fn big_key(i: u64) -> [u8; 32] {
    let mut key = hit_key(i);
    key[0] = 0x42;
    key
}

#[derive(Clone, Copy)]
struct BigLane {
    client: usize,
    id: Option<RequestId>,
    next_ns: u64,
    began_ns: u64,
    first_ns: u64,
    no: u64,
}

/// A histogram of nanosecond values with eight buckets an octave.
#[derive(Clone)]
pub(crate) struct Hist {
    pub(crate) buckets: Vec<u64>,
    pub(crate) count: u64,
    pub(crate) sum: u64,
    pub(crate) max: u64,
    /// Values above 1 µs, 10 µs, 100 µs and 1 ms.
    pub(crate) over: [u64; 4],
}

impl Hist {
    pub(crate) fn new() -> Self {
        Self {
            buckets: vec![0; 16 + 60 * 8],
            count: 0,
            sum: 0,
            max: 0,
            over: [0; 4],
        }
    }

    fn bucket(value: u64) -> usize {
        if value < 16 {
            return value as usize;
        }
        let e = 63 - value.leading_zeros() as usize;
        16 + (e - 4) * 8 + ((value >> (e - 3)) & 7) as usize
    }

    fn lower(bucket: usize) -> u64 {
        if bucket < 16 {
            return bucket as u64;
        }
        let e = (bucket - 16) / 8 + 4;
        (1u64 << e) | ((((bucket - 16) % 8) as u64) << (e - 3))
    }

    pub(crate) fn add(&mut self, value: u64) {
        self.buckets[Self::bucket(value)] += 1;
        self.count += 1;
        self.sum += value;
        self.max = self.max.max(value);
        for (at, bound) in [1_000u64, 10_000, 100_000, 1_000_000]
            .into_iter()
            .enumerate()
        {
            self.over[at] += u64::from(value > bound);
        }
    }

    pub(crate) fn quantile(&self, num: u64, den: u64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let target = (self.count * num).div_ceil(den).max(1);
        let mut seen = 0;
        for (bucket, n) in self.buckets.iter().enumerate() {
            seen += n;
            if seen >= target {
                return Self::lower(bucket);
            }
        }
        self.max
    }
}

struct TopTurn {
    total: u64,
    at_ns: u64,
    index: u64,
    stages: [u64; tc::STAGES],
    live: usize,
    backlog: usize,
    heap: (usize, usize, usize),
}

/// Sums over the turns of one window of a phase: its busy turns, each stage's time and longest, and each stage's faults.
#[derive(Clone)]
struct Win {
    turns: u64,
    busy: u64,
    total: u64,
    longest: u64,
    sum: [u64; tc::STAGES],
    max: [u64; tc::STAGES],
    flt: [u64; tc::STAGES],
}

impl Win {
    fn new() -> Self {
        Self {
            turns: 0,
            busy: 0,
            total: 0,
            longest: 0,
            sum: [0; tc::STAGES],
            max: [0; tc::STAGES],
            flt: [0; tc::STAGES],
        }
    }

    fn add(&mut self, total: u64, stages: &[u64; tc::STAGES], flts: &[u64; tc::STAGES]) {
        self.turns += 1;
        self.busy += u64::from(total >= 500);
        self.total += total;
        self.longest = self.longest.max(total);
        for at in 0..tc::STAGES {
            self.sum[at] += stages[at];
            self.max[at] = self.max[at].max(stages[at]);
            self.flt[at] += flts[at];
        }
    }
}

/// A turn that took a fault: its index and time in the phase, its length, its stages' times and faults.
struct FaultTurn {
    index: u64,
    at_ns: u64,
    total: u64,
    stages: [u64; tc::STAGES],
    flts: [u64; tc::STAGES],
    majs: [u64; tc::STAGES],
}

struct Stats {
    lens: Vec<u32>,
    stage: Vec<Hist>,
    top: Vec<TopTurn>,
    top_min: u64,
    busy_ns: u64,
    link_ns: u64,
    /// For each answered hit: its wait, the rest of the turn under way at its arrival, its wait for a client slot, and
    /// the turns to its first answer.
    waits: Vec<[u32; 4]>,
    arrivals: Vec<u64>,
    hits: u64,
    missing: u64,
    refused: u64,
    held_rounds: u64,
    puts_done: u64,
    puts_failed: u64,
    put_times: Vec<u64>,
    invalidated: u64,
    refilled: u64,
    dev_ns: u64,
    work_ns: u64,
    inflight: Vec<u32>,
    by_live: Vec<[u64; 9]>,
    wait_client: Vec<u8>,
    dones: Vec<u32>,
    bigs_done: u64,
    bigs_failed: u64,
    big_times: Vec<u64>,
    big_firsts: Vec<u64>,
    flt: [u64; tc::STAGES],
    early_ns: u64,
    ref_ns: u64,
    early: Win,
    refw: Win,
    fault_turns: Vec<FaultTurn>,
    fault_turn_count: u64,
    fault_turn_max: u64,
    maj: [u64; tc::STAGES],
    major_turns: Vec<FaultTurn>,
    heap: [[u64; 4]; tc::STAGES],
    heap_turns_with: u64,
    heap_turn_max: u64,
}

impl Stats {
    pub(crate) fn new() -> Self {
        Self {
            lens: Vec::new(),
            stage: vec![Hist::new(); tc::STAGES],
            top: Vec::new(),
            top_min: 0,
            busy_ns: 0,
            link_ns: 0,
            waits: Vec::new(),
            arrivals: Vec::new(),
            hits: 0,
            missing: 0,
            refused: 0,
            held_rounds: 0,
            puts_done: 0,
            puts_failed: 0,
            put_times: Vec::new(),
            invalidated: 0,
            refilled: 0,
            dev_ns: 0,
            work_ns: 0,
            inflight: Vec::new(),
            by_live: vec![[0; 9]; 48],
            wait_client: Vec::new(),
            dones: Vec::new(),
            bigs_done: 0,
            bigs_failed: 0,
            big_times: Vec::new(),
            big_firsts: Vec::new(),
            flt: [0; tc::STAGES],
            early_ns: env("TURNLAB_EARLY_MS", 10) * 1_000_000,
            ref_ns: env("TURNLAB_REF_MS", 100) * 1_000_000,
            early: Win::new(),
            refw: Win::new(),
            fault_turns: Vec::new(),
            fault_turn_count: 0,
            fault_turn_max: 0,
            maj: [0; tc::STAGES],
            major_turns: Vec::new(),
            heap: [[0; 4]; tc::STAGES],
            heap_turns_with: 0,
            heap_turn_max: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ev {
    Idle,
    Filling,
    Confirming,
    Expiring,
    After,
    Done,
}

type Turn = (u64, [u64; tc::STAGES]);

fn parts(turn: &Turn) -> String {
    let listed: Vec<String> = (0..tc::STAGES)
        .filter(|stage| {
            *stage != tc::OUTSIDE
                && (turn.1[*stage] * 50 >= turn.0.max(1)
                    || ((27..30).contains(stage) && turn.1[*stage] > 0))
        })
        .map(|stage| format!("{}:{}", tc::NAMES[stage], turn.1[stage]))
        .collect();
    listed.join(",")
}

/// A capture pass walked on the owner's thread while members leave ahead of its cursor.
#[derive(Default)]
struct Storm {
    state: u8,
    counter: u32,
    policy: Option<CapturePolicy>,
    cut: Option<Cut>,
    next: u64,
    removed: u64,
    walk_turns: u64,
    side: usize,
    members: usize,
    last_ticks: u64,
    finish_ticks: u64,
    done_at_ns: u64,
    ending: String,
}

struct Live {
    id: RequestId,
    client: usize,
    arrival: u64,
    eligible: u64,
    admitted: u64,
    born: u64,
    first: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Default)]
enum Up {
    #[default]
    Idle,
    Begun(RequestId),
    Supplying(RequestId, u32),
    Retiring(RequestId),
}

/// One upload lane of client 0.
#[derive(Clone, Copy, Default)]
struct Lane {
    up: Up,
    next_ns: u64,
    began_ns: u64,
    no: u64,
    again: bool,
    supply_at: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Closed,
    Open,
    Drain,
}

struct FillJob<'s, 'm> {
    fill: WritableFill<'s, 'm, TestPlatform>,
    taken: usize,
    waited: u32,
    big: bool,
}

struct Lab<'x, 's, 'm> {
    scene: &'x mut Scene<'s, 'm>,
    p: Params,
    freq: u64,
    t_ns: u64,
    t0_ns: u64,
    base_us: u64,
    rounds: u64,
    link_turn: u64,
    recording: bool,
    stats: Stats,
    live: Vec<Live>,
    retiring: Vec<(usize, RequestId)>,
    backlog: VecDeque<(u64, u64)>,
    next_client: usize,
    next_arrival_ns: u64,
    mean_gap_ns: f64,
    rng: SplitMix64,
    dev_rng: SplitMix64,
    payload: Vec<u8>,
    put_payload: Vec<u8>,
    fill: Option<FillJob<'s, 'm>>,
    fill_ok: bool,
    lanes: Vec<Lane>,
    next_inv_ns: u64,
    inv_no: u64,
    hot: u64,
    hot_base: u64,
    last_key: u64,
    storm: Storm,
    dev_base: u64,
    dev_skew: u64,
    counts_at: [u64; 10],
    swept: u64,
    track_next_ns: u64,
    switched: bool,
    dev_max: u32,
    stalled: bool,
    paused: bool,
    put_period_ns: u64,
    closed_put_hz: f64,
    write_free_ns: u64,
    flow0: [u64; tc::FLOWS],
    ev: Ev,
    ev_rounds: u64,
    ev_live: usize,
    epoch0: Option<u64>,
    last: Turn,
    window: Vec<Turn>,
    after_left: u32,
    snap_at: Vec<u64>,
    snap_t: u64,
    snap_waits: usize,
    win_stage: [u64; tc::STAGES],
    big_payload: Vec<u8>,
    bigs: Vec<BigLane>,
    snap_bigs: u64,
    allow_tokens: i64,
    allow_at_ns: u64,
    exceeded: u64,
    maint: [u64; 4],
    refill: Option<[u8; 32]>,
    held: Vec<crate::storage::ExtentLease<'s, TestPlatform>>,
    holder: Option<crate::storage::Registration<'s, TestPlatform>>,
    cover: Option<StoreClient>,
    purge: Purge,
}

impl<'x, 's, 'm> Lab<'x, 's, 'm> {
    fn hold(&mut self) {
        if self.p.hold_big + self.p.hold_small == 0 {
            return;
        }
        let storage = self.scene.storage;
        let mut reader = match storage.register() {
            Ok(reader) => reader,
            Err(refused) => {
                println!(
                    "TURNLAB hold label={} register_refused={refused:?}",
                    self.p.label
                );
                return;
            }
        };
        let mut keys: Vec<[u8; 32]> = (0..self.p.hold_big)
            .map(|i| big_key(self.p.big_objects - 1 - i))
            .collect();
        keys.extend((0..self.p.hold_small).map(hit_key));
        let mut ended = 0;
        for key in keys {
            match reader.lookup(&key, 3, &mut WorkBudget::new(1 << 16)) {
                Ok(lease) => {
                    let gone = self
                        .scene
                        .owner
                        .invalidate(&key, 2, &mut WorkBudget::new(1024));
                    ended += u64::from(gone.is_ok());
                    self.held.push(lease);
                }
                Err(refused) => println!(
                    "TURNLAB hold label={} lookup_refused={refused:?}",
                    self.p.label
                ),
            }
        }
        self.holder = Some(reader);
        println!(
            "TURNLAB hold label={} leases={} invalidated={ended} domain={:?}",
            self.p.label,
            self.held.len(),
            storage.domain_report()
        );
    }
}

impl<'x, 's, 'm> Lab<'x, 's, 'm> {
    fn new(scene: &'x mut Scene<'s, 'm>, p: Params) -> Self {
        let base_us = scene.turn * 100 + 100;
        let link_turn = scene.turn + 1;
        let dev_base = scene.control.now();
        let dev_max = match p.latency_us {
            0 => 64.max(u32::from(p.depth)),
            _ => 1 << 16,
        };
        Self {
            dev_base,
            dev_skew: 0,
            counts_at: [0; 10],
            swept: 0,
            track_next_ns: 0,
            switched: false,
            dev_max,
            stalled: false,
            paused: false,
            put_period_ns: 0,
            closed_put_hz: 0.0,
            write_free_ns: 0,
            flow0: [0; tc::FLOWS],
            ev: Ev::Idle,
            ev_rounds: 0,
            ev_live: 0,
            epoch0: None,
            last: (0, [0; tc::STAGES]),
            window: Vec::new(),
            after_left: 0,
            snap_at: Vec::new(),
            snap_t: 0,
            snap_waits: 0,
            win_stage: [0; tc::STAGES],
            big_payload: (0..p.big_len).map(|i| (i * 13 + 5) as u8).collect(),
            bigs: (0..p.big_lanes)
                .map(|lane| BigLane {
                    client: match p.big_clients {
                        0 => 0,
                        2 => lane % 2,
                        _ => 1,
                    },
                    id: None,
                    next_ns: 0,
                    began_ns: 0,
                    first_ns: 0,
                    no: lane as u64,
                })
                .collect(),
            snap_bigs: 0,
            allow_tokens: 0,
            allow_at_ns: 0,
            exceeded: 0,
            maint: [0; 4],
            refill: None,
            held: Vec::new(),
            holder: None,
            cover: None,
            purge: Purge::default(),
            scene,
            freq: tc::frequency(),
            t_ns: 0,
            t0_ns: 0,
            base_us,
            rounds: 0,
            link_turn,
            recording: false,
            stats: Stats::new(),
            live: Vec::new(),
            retiring: Vec::new(),
            backlog: VecDeque::new(),
            next_client: 0,
            next_arrival_ns: 0,
            mean_gap_ns: 0.0,
            rng: SplitMix64::new(p.seed),
            dev_rng: SplitMix64::new(p.seed ^ 0x9e37_79b9_7f4a_7c15),
            payload: (0..p.object_len).map(|i| (i * 31 + 7) as u8).collect(),
            put_payload: (0..p.put_len).map(|i| (i * 17 + 3) as u8).collect(),
            fill: None,
            fill_ok: false,
            lanes: vec![Lane::default(); p.put_lanes],
            next_inv_ns: 0,
            inv_no: 0,
            hot: 1,
            hot_base: 0,
            last_key: 0,
            storm: Storm::default(),
            p,
        }
    }

    fn now_us(&self) -> u64 {
        self.base_us + self.t_ns / 1_000
    }

    fn ns(&self, ticks: u64) -> u64 {
        (u128::from(ticks) * 1_000_000_000 / u128::from(self.freq)) as u64
    }

    fn device(&mut self) {
        if self.stalled {
            return;
        }
        let since = self.t_ns.saturating_sub(self.t0_ns) / 1_000;
        if self.recording
            && self.p.stall_us > 0
            && since >= self.p.stall_at_us
            && since < self.p.stall_at_us + self.p.stall_us
        {
            return;
        }
        if self.p.latency_us == 0 {
            self.scene.control.tick(self.dev_max);
            return;
        }
        let latency = self.p.latency_us * 1_000;
        if !self.recording {
            self.dev_skew += latency + 1;
        }
        let now = self.dev_base + self.dev_skew + self.t_ns;
        for (token, write_len) in self
            .scene
            .control
            .lab_ready(crate::storage::device::sim::Stage::Post)
        {
            let written = match (self.recording, self.p.write_bps) {
                (true, bps) if bps > 0 => write_len.map(|len| (len, bps)),
                _ => None,
            };
            match written {
                Some((len, bps)) => {
                    let end = self.write_free_ns.max(now) + u64::from(len) * 1_000_000_000 / bps;
                    if self
                        .scene
                        .control
                        .try_delay(token, end.max(now + latency))
                        .is_ok()
                    {
                        self.write_free_ns = end;
                    }
                }
                None => {
                    let spread = match (self.recording, self.p.latency_spread_us) {
                        (true, us) if us > 0 => self.dev_rng.next_u64() % (us * 1_000 + 1),
                        _ => 0,
                    };
                    let _ = self.scene.control.try_delay(token, now + latency + spread);
                }
            }
        }
        self.scene.control.advance_to(now);
        self.scene.control.tick(self.dev_max);
    }

    /// One owner turn: the device's tick ahead of it, the poll, and the local calls on the owner's thread.
    fn turn(&mut self) {
        let now = self.now_us();
        self.device();
        if self.p.shape_bps > 0 && self.mean_gap_ns > 0.0 {
            self.scene.owner.lab_shape(self.p.shape_bps, now);
        }
        if self.p.allow_bps > 0 && self.mean_gap_ns > 0.0 {
            let sent = super::owner_tests::TURNLAB_TX_BYTES.with(|bytes| bytes.replace(0)) as i64;
            let gained = (u128::from(self.t_ns - self.allow_at_ns) * u128::from(self.p.allow_bps)
                / 1_000_000_000) as i64;
            self.allow_at_ns = self.t_ns;
            self.allow_tokens = (self.allow_tokens + gained).min(self.p.allow_burst as i64) - sent;
            if self.allow_tokens < 0 {
                self.exceeded += (-self.allow_tokens) as u64 / 8426 + 1;
                self.allow_tokens = 0;
            }
            super::owner_tests::TURNLAB_EXCEEDED.with(|count| count.set(Some(self.exceeded)));
        }
        self.scene.owner.poll(now);
        if self.recording {
            let (steps, stopped) = self.scene.owner.maintain_spent();
            if steps > 0 {
                self.maint[0] += 1;
                self.maint[1] += steps as u64;
                self.maint[2] += u64::from(steps * 4 >= self.p.maintain_work * 3);
                self.maint[3] += u64::from(stopped);
            }
        }
        tc::probe(3);
        tc::enter(tc::LOCAL);
        self.local();
        if self.cover.is_some() {
            self.cover_step(now);
        }
        tc::enter(tc::OUTSIDE);
        let ticks = tc::take();
        let flts = tc::take_faults();
        let majs = tc::take_major();
        let heaps = tc::heap_on().then(tc::take_heap);
        if let Some(heaps) = heaps.as_ref() {
            for (sum, n) in self.stats.heap.iter_mut().zip(heaps) {
                for at in 0..4 {
                    sum[at] += n[at];
                }
            }
        }
        for (sum, n) in self.stats.maj.iter_mut().zip(majs) {
            *sum += n;
        }
        for (sum, n) in self.stats.flt.iter_mut().zip(flts) {
            *sum += n;
        }
        self.rounds += 1;
        if !self.recording {
            self.counts_at = tc::walk_counts();
            return;
        }
        let mut stages = [0u64; tc::STAGES];
        let mut total = 0;
        for (at, ticks) in ticks.iter().enumerate() {
            if at == tc::OUTSIDE || tc::NAMES[at] == "-" {
                continue;
            }
            let took = self.ns(*ticks);
            stages[at] = took;
            self.stats.stage[at].add(took);
            if at != tc::LINK && at != tc::DEVICE {
                total += took;
            }
        }
        let counts = tc::walk_counts();
        stages[27] = counts[5] - self.counts_at[5];
        stages[28] = counts[6] - self.counts_at[6];
        stages[29] = counts[7] - self.counts_at[7];
        self.swept += counts[4] - self.counts_at[4];
        self.counts_at = counts;
        let taken = tc::inv_counts()[0];
        stages[tc::N_INV] = taken - self.purge.inv_at;
        self.purge.inv_at = taken;
        stages[tc::N_HELD] = self.scene.owner.held_invalidations() as u64;
        self.purge.held_max = self.purge.held_max.max(stages[tc::N_HELD]);
        if stages[tc::N_INV] > 0 {
            if self.purge.turns_with == 0 {
                self.purge.take_first_ns = self.t_ns;
            }
            self.purge.take_last_ns = self.t_ns + total;
            self.purge.turns_with += 1;
            self.purge.turn_inv_max = self.purge.turn_inv_max.max(stages[tc::N_INV]);
        }
        self.last = (total, stages);
        for (sum, took) in self.win_stage.iter_mut().zip(stages) {
            *sum += took;
        }
        if self.ev == Ev::Expiring || self.after_left > 0 {
            self.window.push(self.last);
            self.after_left = self.after_left.saturating_sub(1);
        }
        let stats = &mut self.stats;
        let since = self.t_ns - self.t0_ns;
        if since < stats.early_ns {
            stats.early.add(total, &stages, &flts);
        } else if since >= stats.ref_ns && since < stats.ref_ns + stats.early_ns {
            stats.refw.add(total, &stages, &flts);
        }
        let turn_faults: u64 = (0..tc::STAGES)
            .filter(|at| *at != tc::OUTSIDE)
            .map(|at| flts[at])
            .sum();
        let turn_majors: u64 = (0..tc::STAGES)
            .filter(|at| *at != tc::OUTSIDE)
            .map(|at| majs[at])
            .sum();
        if let Some(heaps) = heaps.as_ref() {
            let own: u64 = (0..tc::STAGES)
                .filter(|at| heap_own(*at))
                .map(|at| heaps[at][0])
                .sum();
            if own > 0 {
                stats.heap_turns_with += 1;
                stats.heap_turn_max = stats.heap_turn_max.max(own);
            }
        }
        if turn_majors > 0 && stats.major_turns.len() < 40 {
            stats.major_turns.push(FaultTurn {
                index: stats.lens.len() as u64,
                at_ns: since,
                total,
                stages,
                flts,
                majs,
            });
        }
        if turn_faults > 0 {
            stats.fault_turn_count += 1;
            stats.fault_turn_max = stats.fault_turn_max.max(turn_faults);
            if stats.fault_turns.len() < 60 {
                stats.fault_turns.push(FaultTurn {
                    index: stats.lens.len() as u64,
                    at_ns: since,
                    total,
                    stages,
                    flts,
                    majs,
                });
            }
        }
        stats.lens.push(total.min(u64::from(u32::MAX)) as u32);
        stats.busy_ns += total;
        stats.link_ns += stages[tc::LINK];
        stats.dev_ns += stages[tc::DEVICE];
        if total >= 500 {
            stats.work_ns += total;
        }
        stats.inflight.push(self.live.len() as u32);
        if total >= 500 {
            let live = self.live.len() as u64;
            let bucket = match live {
                0 => 0,
                live => {
                    1 + 2 * (63 - live.leading_zeros() as usize)
                        + usize::from(live >= 3 && (live >> (62 - live.leading_zeros())) & 1 == 1)
                }
            };
            let row = &mut stats.by_live[bucket.min(47)];
            row[0] += 1;
            row[1] += total;
            row[2] += stages[tc::PASSES];
            row[3] += stages[tc::DEADLINES];
            row[4] += stages[tc::RECEIVE];
            row[5] += stages[tc::SEND];
            row[6] +=
                stages[tc::T_SERVE] + stages[tc::TICK] + stages[tc::T_APPLY] + stages[tc::T_META];
            row[7] += stages[tc::RELEASE];
            row[8] += live;
        }
        if stats.top.len() < 100 || total > stats.top_min {
            stats.top.push(TopTurn {
                total,
                at_ns: self.t_ns,
                index: stats.lens.len() as u64 - 1,
                stages,
                live: self.live.len(),
                backlog: self.backlog.len(),
                heap: tc::poll_heap(),
            });
            if stats.top.len() >= 400 {
                stats.top.sort_by_key(|a| std::cmp::Reverse(a.total));
                stats.top.truncate(100);
                stats.top_min = stats.top[99].total;
            }
        }
        self.t_ns += total;
    }

    /// The calls an integrator makes on the owner's thread between polls: an invalidation with the refill
    /// of its key, and the steps of a local fill.
    fn local(&mut self) {
        let len = self.payload.len();
        let storming = self.p.capture > 0 && self.mean_gap_ns > 0.0 && self.storm.state < 2;
        if storming && self.t_ns >= self.t0_ns + self.p.capture_at_us * 1_000 {
            self.storm_step();
        }
        let due = self.p.inv_every_us > 0 && self.recording && self.t_ns >= self.next_inv_ns;
        if due && self.fill.is_none() && self.refill.is_none() {
            self.next_inv_ns = self.t_ns + self.p.inv_every_us * 1_000;
            let key = hit_key(self.hot_base + self.inv_no % self.hot);
            self.inv_no += 1;
            let ended = self
                .scene
                .owner
                .invalidate(&key, 2, &mut WorkBudget::new(1024));
            self.stats.invalidated += u64::from(ended.is_ok());
            if let Some(fill) = try_reserve_at(self.scene.storage, &key, 0, len) {
                self.fill = Some(FillJob {
                    fill,
                    taken: 0,
                    waited: 0,
                    big: false,
                });
            } else {
                self.refill = Some(key);
            }
            return;
        }
        if self.fill.is_none()
            && let Some(key) = self.refill
        {
            if let Some(fill) = try_reserve_at(self.scene.storage, &key, 0, len) {
                self.fill = Some(FillJob {
                    fill,
                    taken: 0,
                    waited: 0,
                    big: false,
                });
                self.refill = None;
            }
            return;
        }
        let Some(job) = self.fill.as_mut() else {
            return;
        };
        let source = if job.big {
            &self.big_payload
        } else {
            &self.payload
        };
        let len = source.len();
        if job.taken < len {
            let end = (job.taken + 4096).min(len);
            let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
            let input = &source[job.taken..end];
            if let Ok(n) = self
                .scene
                .owner
                .receive_fill(&mut job.fill, input, &mut budget)
            {
                job.taken += n;
            }
        } else if self.scene.owner.fill_progress(&job.fill).is_ready() {
            let job = self.fill.take().expect("a fill job");
            let mut budget = WorkBudget::new(1024);
            let lease = self
                .scene
                .owner
                .publish_fill(job.fill, u64::MAX, 2, &mut budget);
            self.fill_ok = lease.is_ok();
            self.stats.refilled += u64::from(self.fill_ok);
            drop(lease);
        } else {
            job.waited += 1;
            if job.waited % 8 == 0 {
                let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                let _ = self
                    .scene
                    .owner
                    .receive_fill(&mut job.fill, &[], &mut budget);
            }
        }
    }

    /// One turn of the storm: up to `storm` cold members leave from the pool's far end, then the pass walks
    /// one turn. The cut stays with the harness past the walk's end, as a tenure's stays with its encode.
    fn storm_step(&mut self) {
        let storage = self.scene.storage;
        let floor = self.hot_base + self.hot;
        if self.storm.state == 0 {
            self.storm.next = self.last_key;
            self.storm.state = 1;
            if self.p.capture == 1 {
                let mut policy = capture_policy(self.p.slots);
                match storage.try_start_capture(&mut policy, 10, false, false, true) {
                    Ok(Some(started)) => {
                        self.storm.counter = started.counter;
                        self.storm.policy = Some(policy);
                        self.storm.cut = Some(Cut::new());
                    }
                    Ok(None) => {
                        self.storm.ending = "start-not-due".into();
                        self.storm.state = 2;
                    }
                    Err(refused) => {
                        self.storm.ending = format!("start-refused-{refused:?}");
                        self.storm.state = 2;
                    }
                }
            }
            return;
        }
        for _ in 0..self.p.storm {
            if self.storm.next <= floor {
                break;
            }
            self.storm.next -= 1;
            let key = hit_key(self.storm.next);
            let ended = self
                .scene
                .owner
                .invalidate(&key, 2, &mut WorkBudget::new(1024));
            self.storm.removed += u64::from(ended.is_ok());
        }
        if self.p.capture != 1 {
            if self.storm.next <= floor {
                self.storm.ending = "storm-alone".into();
                self.storm.done_at_ns = self.t_ns;
                self.storm.state = 2;
            }
            return;
        }
        self.storm.ending = "capture-cut-out".into();
        self.storm.state = 2;
    }

    fn cover_step(&mut self, now: u64) {
        use crate::storage::page_coverage::Cover;
        let Some(client) = self.cover.as_mut() else {
            return;
        };
        if self
            .purge
            .job
            .as_ref()
            .is_some_and(|(_, due)| *due <= self.t_ns)
        {
            let (requests, _) = self.purge.job.take().expect("a page job");
            tc::enter(tc::DEVICE);
            let replies: Vec<_> = requests
                .into_iter()
                .map(|request| request.run(client))
                .collect();
            tc::enter(tc::D_ADOPT);
            for reply in replies {
                match self
                    .scene
                    .owner
                    .cover_end(reply, &mut self.purge.acknowledged, now)
                {
                    Ok(Cover::Next(request)) => {
                        self.purge.nexts += 1;
                        self.purge.next.push(request);
                    }
                    Ok(_) => self.purge.others += 1,
                    Err(_) => self.purge.withdrawn += 1,
                }
            }
            self.purge.entries += self.purge.acknowledged.len() as u64;
            self.purge.acknowledged.clear();
            self.purge.jobs += 1;
        }
        if self.purge.job.is_none()
            && (self.scene.owner.cover_waits() || !self.purge.next.is_empty())
        {
            tc::enter(tc::D_COVER);
            let mut requests = std::mem::take(&mut self.purge.next);
            requests.retain(|request| self.scene.owner.cover_continues(request));
            let follows = !requests.is_empty();
            let (mut found, mut lapped) = (false, false);
            while requests.len() < crate::storage::store::AT_ONCE {
                match self
                    .scene
                    .owner
                    .cover_begin_past(self.purge.after, &[], now)
                {
                    Ok(Some(request)) => {
                        self.purge.after = Some(request.page());
                        requests.push(request);
                        found = true;
                    }
                    Ok(None) if follows || found || lapped => break,
                    Ok(None) => {
                        self.purge.after = None;
                        lapped = true;
                    }
                    Err(_) => {
                        self.purge.withdrawn += 1;
                        break;
                    }
                }
            }
            if !requests.is_empty() && self.scene.owner.cover_open() {
                self.purge.requests += requests.len() as u64;
                self.purge.job = Some((requests, self.t_ns + self.p.page_ms * 1_000_000));
            }
        }
        tc::enter(tc::LOCAL);
    }

    fn purge_send(&mut self) {
        if self.p.purges == 0 || !self.recording || self.mean_gap_ns == 0.0 {
            return;
        }
        let since_us = (self.t_ns - self.t0_ns) / 1_000;
        if since_us < self.p.purge_at_us {
            return;
        }
        let client = self.p.purge_client;
        let mut round = 0;
        while self.purge.sent < self.p.purges && round < self.p.purge_per_round {
            let key = purge_key(self.purge.sent, self.p.purge_resident);
            if self.scene.clients[client].invalidate(key, 0, 0).is_err() {
                self.purge.refused += 1;
                return;
            }
            if self.purge.sent == 0 {
                self.purge.first_ns = self.t_ns;
            }
            self.purge.sent += 1;
            self.purge.last_sent_ns = self.t_ns;
            round += 1;
        }
        let again =
            self.p.purge_again_us > 0 && since_us >= self.p.purge_at_us + self.p.purge_again_us;
        while again
            && self.purge.sent == self.p.purges
            && self.purge.again < self.p.purges
            && round < self.p.purge_per_round
        {
            let key = purge_key(self.purge.again, self.p.purge_resident);
            if self.scene.clients[client].invalidate(key, 0, 0).is_err() {
                self.purge.refused += 1;
                return;
            }
            self.purge.again += 1;
            round += 1;
        }
    }

    fn populate_residents(&mut self) -> u64 {
        let (mut published, len) = (0, self.payload.len());
        for i in 0..self.p.purges {
            let key = purge_key(i, true);
            let mut fill = None;
            for _ in 0..256 {
                fill = try_reserve_at(self.scene.storage, &key, 0, len);
                if fill.is_some() {
                    break;
                }
                self.turn();
            }
            let Some(fill) = fill else {
                break;
            };
            self.fill = Some(FillJob {
                fill,
                taken: 0,
                waited: 0,
                big: false,
            });
            let mut turns = 0;
            while self.fill.is_some() {
                self.turn();
                turns += 1;
                assert!(
                    turns < 100_000,
                    "a local fill of resident {i} never finished"
                );
            }
            published += u64::from(self.fill_ok);
        }
        published
    }

    fn gap(&mut self) -> u64 {
        let unit = ((self.rng.next_u64() >> 11) as f64 + 1.0) / (1u64 << 53) as f64;
        (-unit.ln() * self.mean_gap_ns) as u64
    }

    fn admit(&mut self, client: usize, (arrival, eligible): (u64, u64), now: u64) -> bool {
        if self.p.hit_clients & (1 << client) == 0 {
            return false;
        }
        if self.p.open_cap
            && self.live.iter().filter(|get| get.client == client).count() >= self.p.concurrency
        {
            return false;
        }
        let key = hit_key(self.hot_base + self.rng.next_u64() % self.hot);
        let got = self.scene.clients[client].get(key, 1 << 16, 1 << 20, now, self.p.get_budget_us);
        let Ok(id) = got else {
            return false;
        };
        self.live.push(Live {
            id,
            client,
            arrival,
            eligible,
            admitted: self.t_ns,
            born: self.rounds,
            first: None,
        });
        true
    }

    /// The world outside the owner for one round: arrivals, the uploader, the links' clock, the clients'
    /// polls, and the reading of what the owner's last turn answered.
    fn clients(&mut self, mode: Mode) {
        let now = self.now_us();
        match mode {
            Mode::Closed => {
                for client in 0..2 {
                    while self.live.iter().filter(|get| get.client == client).count()
                        < self.p.concurrency
                    {
                        if !self.admit(client, (self.t_ns, self.t_ns), now) {
                            break;
                        }
                    }
                }
                if self.p.closed_puts {
                    self.uploads(now);
                }
            }
            Mode::Open => {
                while !self.paused && self.next_arrival_ns <= self.t_ns {
                    self.backlog.push_back((self.next_arrival_ns, self.t_ns));
                    self.next_arrival_ns += self.gap();
                }
                while let Some(&arrival) = self.backlog.front() {
                    let first = self.next_client;
                    let taken = [first, 1 - first]
                        .into_iter()
                        .find(|&client| self.admit(client, arrival, now));
                    let Some(client) = taken else {
                        self.stats.held_rounds += 1;
                        break;
                    };
                    self.next_client = 1 - client;
                    self.backlog.pop_front();
                }
                self.uploads(now);
                self.big_starts(now);
                self.purge_send();
            }
            Mode::Drain => self.uploads(now),
        }
        self.link_turn += 1;
        for net in &self.scene.nets {
            net.borrow_mut().advance(self.link_turn);
        }
        let confirming = self.ev == Ev::Confirming;
        for (at, client) in self.scene.clients.iter_mut().enumerate() {
            if confirming && at == 0 {
                continue;
            }
            for _ in 0..self.p.client_polls.max(1) {
                let _ = client.poll(now);
            }
        }
        if confirming && let Some(spare) = self.scene.spare.as_mut() {
            let _ = spare.poll(now);
        }
        if self.p.purges > 0 {
            while self.scene.clients[self.p.purge_client]
                .take_invalidated()
                .is_some()
            {
                self.purge.acked += 1;
                self.purge.last_ack_ns = self.t_ns;
            }
        }
        let (t, rounds) = (self.t_ns, self.rounds);
        let mut at = 0;
        while at < self.live.len() {
            let (id, client) = (self.live[at].id, self.live[at].client);
            let mut got = false;
            while let Some(fragment) = self.scene.clients[client].take(id) {
                got = true;
                drop(fragment);
            }
            let outcome = self.scene.clients[client].outcome(id);
            if (got || outcome.is_some()) && self.live[at].first.is_none() {
                self.live[at].first = Some((t, rounds));
            }
            let Some(outcome) = outcome else {
                at += 1;
                continue;
            };
            let get = self.live.swap_remove(at);
            if !self.scene.clients[client].retire(id) {
                self.retiring.push((client, id));
            }
            if !self.recording {
                continue;
            }
            match outcome {
                super::fetch::Outcome::Complete => {
                    let (first, round) = get.first.unwrap_or((t, rounds));
                    let clamp = |ns: u64| ns.min(u64::from(u32::MAX)) as u32;
                    self.stats.waits.push([
                        clamp(first - get.arrival),
                        clamp(get.eligible - get.arrival),
                        clamp(get.admitted - get.eligible),
                        clamp(round - get.born),
                    ]);
                    self.stats.arrivals.push(get.arrival);
                    self.stats.wait_client.push(get.client as u8);
                    self.stats.dones.push(clamp(t - get.arrival));
                    self.stats.hits += 1;
                }
                super::fetch::Outcome::Missing => self.stats.missing += 1,
                _ => self.stats.refused += 1,
            }
        }
        self.big_takes();
        let clients = &mut self.scene.clients;
        self.retiring
            .retain(|&(client, id)| !clients[client].retire(id));
    }

    fn big_starts(&mut self, now: u64) {
        if self.p.big_len == 0 || !self.recording {
            return;
        }
        for at in 0..self.bigs.len() {
            let mut lane = self.bigs[at];
            if lane.id.is_none() && self.t_ns >= lane.next_ns {
                let key = big_key(lane.no % self.p.big_objects);
                let got =
                    self.scene.clients[lane.client].get(key, 1 << 16, 1 << 20, now, 30_000_000);
                if let Ok(id) = got {
                    lane.id = Some(id);
                    lane.began_ns = self.t_ns;
                    lane.first_ns = 0;
                    lane.no += self.p.big_lanes as u64;
                }
            }
            self.bigs[at] = lane;
        }
    }

    fn big_takes(&mut self) {
        let period = self.p.big_every_us * 1_000;
        for at in 0..self.bigs.len() {
            let mut lane = self.bigs[at];
            let Some(id) = lane.id else {
                continue;
            };
            let mut got = false;
            while let Some(fragment) = self.scene.clients[lane.client].take(id) {
                got = true;
                drop(fragment);
            }
            if got && lane.first_ns == 0 {
                lane.first_ns = self.t_ns;
            }
            if let Some(outcome) = self.scene.clients[lane.client].outcome(id) {
                if !self.scene.clients[lane.client].retire(id) {
                    self.retiring.push((lane.client, id));
                }
                lane.id = None;
                lane.next_ns = (lane.next_ns + period).max(if period == 0 { self.t_ns } else { 0 });
                if self.recording {
                    match outcome {
                        super::fetch::Outcome::Complete => {
                            self.stats.bigs_done += 1;
                            self.stats.big_times.push(self.t_ns - lane.began_ns);
                            self.stats
                                .big_firsts
                                .push(lane.first_ns.max(lane.began_ns) - lane.began_ns);
                        }
                        _ => self.stats.bigs_failed += 1,
                    }
                }
            }
            self.bigs[at] = lane;
        }
    }

    /// Client 0's upload lanes. A lane starts its next upload at its next period, or when its last one ends
    /// where that is later; with a period of zero the lanes run back to back. A refused or failed attempt
    /// starts again on the next round and keeps the time of its first BEGIN.
    fn uploads(&mut self, now: u64) {
        if self.p.put_len == 0 {
            return;
        }
        let (len, period) = (
            self.p.put_len,
            match self.put_period_ns {
                0 => self.p.put_every_us * 1_000,
                period => period,
            },
        );
        for at in 0..self.lanes.len() {
            let mut lane = self.lanes[at];
            let uploader = &mut self.scene.clients[0];
            match lane.up {
                Up::Idle => {
                    if (self.t_ns < lane.next_ns && !lane.again) || !self.recording {
                        continue;
                    }
                    let name =
                        (at as u64) << 20 | (lane.no % if self.p.put_fresh { 1 << 20 } else { 8 });
                    if let Ok(id) = uploader.put(put_key(name), CacheVersion(0), now, 30_000_000) {
                        if !lane.again {
                            lane.began_ns = self.t_ns;
                            lane.next_ns += period;
                        }
                        lane.up = Up::Begun(id);
                    }
                }
                Up::Begun(id) => match uploader.prepare(id, 0, len as u32, 600_000) {
                    Ok(()) => {
                        lane.up = Up::Supplying(id, 0);
                        let stagger =
                            at as u64 * self.p.supply_gap_ns / self.p.put_lanes.max(1) as u64;
                        lane.supply_at = self.t_ns + stagger;
                    }
                    Err(PrepareRefused::Phase) => {}
                    Err(_) => {
                        uploader.cancel(id);
                        self.stats.puts_failed += 1;
                        lane.again = true;
                        lane.up = Up::Retiring(id);
                    }
                },
                Up::Supplying(id, mut next) => {
                    let count = len.div_ceil(8192) as u32;
                    while next < count && self.t_ns >= lane.supply_at {
                        let start = next as usize * 8192;
                        let end = (start + 8192).min(len);
                        if uploader
                            .supply(id, next, &self.put_payload[start..end])
                            .is_err()
                        {
                            break;
                        }
                        next += 1;
                        lane.supply_at += self.p.supply_gap_ns;
                    }
                    lane.up = Up::Supplying(id, next);
                }
                Up::Retiring(id) => {
                    let _ = uploader.abandon(id);
                    if uploader.retire(id) {
                        lane.up = Up::Idle;
                    }
                }
            }
            if let Up::Begun(id) | Up::Supplying(id, _) = lane.up
                && let Some(outcome) = uploader.put_outcome(id)
            {
                match outcome {
                    super::upload::UploadOutcome::Published => {
                        self.stats.puts_done += 1;
                        self.stats.put_times.push(self.t_ns - lane.began_ns);
                        lane.no += 1;
                        lane.again = false;
                        lane.next_ns = lane.next_ns.max(self.t_ns);
                    }
                    _ => {
                        self.stats.puts_failed += 1;
                        lane.again = true;
                    }
                }
                lane.up = Up::Retiring(id);
            }
            self.lanes[at] = lane;
        }
    }

    /// Publishes `objects` objects through local fills on the owner, with the timeline held still.
    fn populate(&mut self) -> u64 {
        let (mut published, len) = (0, self.payload.len());
        for i in 0..self.p.objects {
            let key = hit_key(i);
            let mut fill = None;
            for _ in 0..256 {
                fill = try_reserve_at(self.scene.storage, &key, 0, len);
                if fill.is_some() {
                    break;
                }
                self.turn();
            }
            let Some(fill) = fill else {
                break;
            };
            self.fill = Some(FillJob {
                fill,
                taken: 0,
                waited: 0,
                big: false,
            });
            let mut turns = 0;
            while self.fill.is_some() {
                self.turn();
                turns += 1;
                assert!(turns < 100_000, "a local fill of object {i} never finished");
            }
            published += u64::from(self.fill_ok);
            if self.fill_ok {
                self.last_key = i + 1;
            }
        }
        published
    }

    fn populate_big(&mut self) -> u64 {
        let (mut published, len) = (0, self.big_payload.len());
        if len == 0 {
            return 0;
        }
        for i in 0..self.p.big_objects {
            let key = big_key(i);
            let mut fill = None;
            for _ in 0..4096 {
                fill = try_reserve_at(self.scene.storage, &key, 0, len);
                if fill.is_some() {
                    break;
                }
                self.turn();
            }
            let Some(fill) = fill else {
                break;
            };
            self.fill = Some(FillJob {
                fill,
                taken: 0,
                waited: 0,
                big: true,
            });
            let mut turns = 0;
            while self.fill.is_some() {
                self.turn();
                turns += 1;
                assert!(
                    turns < 1_000_000,
                    "a local fill of large object {i} never finished"
                );
            }
            published += u64::from(self.fill_ok);
        }
        published
    }

    fn reset(&mut self) {
        self.stats = Stats::new();
        self.maint = [0; 4];
        self.flow0 = tc::flows();
        self.t0_ns = self.t_ns;
    }

    /// Hits a second of owner time with every client slot kept full.
    fn closed_loop(&mut self) -> f64 {
        self.recording = true;
        self.reset();
        while self.stats.hits < self.p.cap_hits && self.rounds < self.p.max_rounds {
            self.clients(Mode::Closed);
            self.turn();
        }
        let rate = self.stats.hits as f64 * 1e9 / (self.t_ns - self.t0_ns).max(1) as f64;
        self.closed_put_hz =
            self.stats.puts_done as f64 * 1e9 / (self.t_ns - self.t0_ns).max(1) as f64;
        self.print("closed", rate);
        self.drain();
        rate
    }

    fn open_loop(&mut self, rate: f64) {
        self.mean_gap_ns = 1e9 / rate;
        if self.p.put_pct && self.closed_put_hz > 0.0 {
            let paced_hz = self.closed_put_hz * self.p.load_pct as f64 / 100.0;
            self.put_period_ns = (self.p.put_lanes as f64 * 1e9 / paced_hz) as u64;
        }
        println!(
            "TURNLAB pace label={} closed_put_hz={:.1} put_period_ns={} lanes={}",
            self.p.label, self.closed_put_hz, self.put_period_ns, self.p.put_lanes
        );
        self.next_arrival_ns = self.t_ns + self.gap();
        let start = self.t_ns;
        let stagger = match (self.put_period_ns, self.p.put_every_us * 1_000) {
            (0, period) => period,
            (period, _) => period,
        } / self.lanes.len().max(1) as u64;
        let staggered = env("TURNLAB_PUT_STAGGER", 0) != 0;
        for (at, lane) in self.lanes.iter_mut().enumerate() {
            lane.next_ns = start + if staggered { at as u64 * stagger } else { 0 };
        }
        let lanes = self.bigs.len().max(1) as u64;
        let spread = self.p.big_spread_us * 1_000;
        for (at, lane) in self.bigs.iter_mut().enumerate() {
            lane.next_ns = start + at as u64 * spread / lanes;
        }
        let span_ns = self.p.span_ms * 1_000_000;
        self.allow_at_ns = start;
        self.allow_tokens = self.p.allow_burst as i64;
        super::owner_tests::TURNLAB_TX_BYTES.with(|bytes| bytes.set(0));
        self.next_inv_ns = self.t_ns + self.p.inv_every_us * 1_000;
        self.recording = true;
        self.reset();
        self.snap_at.clear();
        self.win_print();
        while self.rounds < self.p.max_rounds
            && match span_ns {
                0 => self.stats.hits + self.stats.missing + self.stats.refused < self.p.hits,
                span => self.t_ns - self.t0_ns < span,
            }
        {
            self.clients(Mode::Open);
            self.turn();
            self.event_step();
            if self.p.track_us > 0 && self.t_ns >= self.track_next_ns {
                self.track_next_ns = self.t_ns + self.p.track_us * 1_000;
                self.win_print();
                let census = self.scene.owner.census();
                println!(
                    "TURNLAB track label={} t_ms={:.1} live={} owner_active={} owner_draining={} backlog={} hits={}",
                    self.p.label,
                    (self.t_ns - self.t0_ns) as f64 / 1e6,
                    self.live.len(),
                    census.active,
                    census.draining,
                    self.backlog.len(),
                    self.stats.hits,
                );
            }
            if self.p.rate2 > 0
                && !self.switched
                && self.t_ns >= self.t0_ns + self.p.rate2_at_us * 1_000
            {
                self.switched = true;
                self.mean_gap_ns = 1e9 / self.p.rate2 as f64;
                self.backlog.clear();
                self.next_arrival_ns = self.t_ns + self.gap();
                println!(
                    "TURNLAB switch label={} t_ms={:.1} live={} hits={} rate2={}",
                    self.p.label,
                    (self.t_ns - self.t0_ns) as f64 / 1e6,
                    self.live.len(),
                    self.stats.hits,
                    self.p.rate2,
                );
            }
        }
        self.print("open", rate);
        let walks = tc::walk_counts();
        println!(
            "TURNLAB walks label={} proto={} skipped={} cancel_passes={} cancelled={} grant_passes={} granted={} sweeps={} swept_slots={} terminals={} events={} cancel_examined={} grant_examined={}",
            self.p.label,
            tc::proto(),
            tc::skip_walks(),
            walks[0],
            walks[1],
            walks[2],
            walks[3],
            walks[4],
            walks[5],
            walks[6],
            walks[7],
            walks[8],
            walks[9],
        );
        for (client, held) in self.scene.clients.iter().enumerate() {
            println!("TURNLAB refusals client={client} {:?}", held.refusals());
        }
        self.drain();
    }

    /// The run's counters, named in `SNAP`: the owner's, the serve core's, both clients', both links', the harness's
    /// own and the flow counts of the stage clock.
    fn snapshot(&self) -> Vec<u64> {
        use super::frame::Status;
        let owner = self.scene.owner.report();
        let serve = self.scene.owner.serve_report();
        let mut out = vec![
            owner.received,
            owner.sent,
            owner.handled,
            owner.dropped,
            owner.get_frames,
            owner.get_datagrams,
            serve.requests,
            serve.duplicates,
            serve.replays,
            serve.retries,
            serve.completed,
            serve.errors,
            serve.stale_acks,
            serve.hole_resends,
            serve.dropped_replies,
            serve.errors_by_status[Status::TimedOut as usize - 1],
            serve.errors_by_status[Status::RequestPressure as usize - 1],
            serve.refused_pressure.busy,
            serve.refused_pressure.peer,
            serve.refused_pressure.table,
            serve.refused_pressure.reads,
        ];
        let mut fetch = [0u64; 11];
        for client in &self.scene.clients {
            let report = client.fetch_report();
            let counts = [
                report.get_retries,
                report.ack_retries,
                report.gap_acks,
                report.dropped,
                report.data_pressure,
                report.outcomes.complete,
                report.outcomes.pressure,
                report.outcomes.failed,
                report.outcomes.timed_out,
                report.outcomes.cancelled,
                report.first_sends.iter().sum::<u64>(),
            ];
            for (sum, count) in fetch.iter_mut().zip(counts) {
                *sum += count;
            }
        }
        out.extend(fetch);
        let mut link = [0u64; 6];
        for net in &self.scene.nets {
            let net = net.borrow();
            let (to_owner, to_client) = (net.report(1), net.report(0));
            link[0] += to_owner.full;
            link[1] += to_owner.delivered;
            link[2] += to_owner.missed;
            link[3] += to_client.full;
            link[4] += to_client.delivered;
            link[5] += to_client.missed;
        }
        out.extend(link);
        out.extend([
            self.stats.hits,
            self.stats.refused,
            self.stats.missing,
            self.stats.lens.len() as u64,
            self.stats.busy_ns,
            self.stats.work_ns,
        ]);
        out.extend(tc::flows());
        out
    }

    /// Prints one window of the open loop: each counter's change a second, the turn's mean length and what it took
    /// against its batch, the counts that stand, and the age of the reads that passed each point in the window.
    fn win_print(&mut self) {
        const SNAP: [&str; 68] = [
            "o_rx",
            "o_tx",
            "o_handled",
            "o_dropped",
            "o_get_frames",
            "o_get_dgrams",
            "s_requests",
            "s_dups",
            "s_replays",
            "s_retries",
            "s_completed",
            "s_errors",
            "s_stale_acks",
            "s_hole_resends",
            "s_dropped_replies",
            "s_err_timedout",
            "s_err_pressure",
            "s_ref_busy",
            "s_ref_peer",
            "s_ref_table",
            "s_ref_reads",
            "c_get_retries",
            "c_ack_retries",
            "c_gap_acks",
            "c_dropped",
            "c_data_pressure",
            "c_complete",
            "c_pressure",
            "c_failed",
            "c_timed_out",
            "c_cancelled",
            "c_first_sends",
            "l_full_to_owner",
            "l_delivered_to_owner",
            "l_missed_to_owner",
            "l_full_to_client",
            "l_delivered_to_client",
            "l_missed_to_client",
            "h_hits",
            "h_refused",
            "h_missing",
            "h_turns",
            "h_busy_ns",
            "h_work_ns",
            "f_to_nomanifest",
            "f_to_startdue",
            "f_to_nodata",
            "f_to_noack",
            "f_to_nocomplete",
            "f_attempts_end",
            "f_expire_passes",
            "f_expire_visits",
            "f_rx",
            "f_tx",
            "f_tx_budget",
            "f_tx_full",
            "f_rx_full",
            "f_start_sent",
            "f_data_sent",
            "f_data_resent",
            "f_reply_sent",
            "f_ack_in",
            "f_cancel_in",
            "f_rel_visits",
            "f_rel_done",
            "f_21",
            "f_22",
            "f_23",
        ];
        let now = self.snapshot();
        if self.snap_at.len() != now.len() {
            self.snap_at = now;
            self.snap_t = self.t_ns;
            self.snap_waits = self.stats.waits.len();
            let _ = tc::take_ages();
            return;
        }
        let span_ns = (self.t_ns - self.snap_t).max(1);
        let per_s = |name: &str| -> f64 {
            let at = SNAP
                .iter()
                .position(|have| *have == name)
                .expect("a named counter");
            (now[at] - self.snap_at[at]) as f64 * 1e9 / span_ns as f64
        };
        let delta = |name: &str| -> u64 {
            let at = SNAP
                .iter()
                .position(|have| *have == name)
                .expect("a named counter");
            now[at] - self.snap_at[at]
        };
        let turns = delta("h_turns").max(1) as f64;
        let mut line = format!(
            "TURNLAB win label={} t_ms={:.1} span_ms={:.1} turns={} turn_us={:.2} rx_turn={:.2} tx_turn={:.2} tx_budget_turn={:.2} rx_full_pct={:.1} tx_full_pct={:.1}",
            self.p.label,
            (self.t_ns - self.t0_ns) as f64 / 1e6,
            span_ns as f64 / 1e6,
            delta("h_turns"),
            delta("h_busy_ns") as f64 / turns / 1e3,
            delta("f_rx") as f64 / turns,
            delta("f_tx") as f64 / turns,
            delta("f_tx_budget") as f64 / turns,
            delta("f_rx_full") as f64 * 100.0 / turns,
            delta("f_tx_full") as f64 * 100.0 / turns,
        );
        let census = self.scene.owner.census();
        let (mut to_owner, mut to_client) = (0, 0);
        for net in &self.scene.nets {
            let net = net.borrow();
            to_owner += net.pending(1);
            to_client += net.pending(0);
        }
        line.push_str(&format!(
            " live={} owner_active={} owner_draining={} backlog={} pend_to_owner={to_owner} pend_to_client={to_client} \
             bigs_live={} bigs_done={} f_validated={:.0} shaper_bps={} exceeded={}",
            self.live.len(),
            census.active,
            census.draining,
            self.backlog.len(),
            self.bigs.iter().filter(|lane| lane.id.is_some()).count(),
            self.stats.bigs_done - self.snap_bigs.min(self.stats.bigs_done),
            per_s("f_21"),
            self.scene.owner.lab_shaper_rate(),
            self.exceeded,
        ));
        self.snap_bigs = self.stats.bigs_done;
        for name in SNAP.iter().take(65) {
            if name.starts_with("h_turns")
                || name.starts_with("h_busy")
                || name.starts_with("h_work")
            {
                continue;
            }
            line.push_str(&format!(" {name}={:.0}", per_s(name)));
        }
        for (name, stage) in [
            ("st_terminals", tc::TERMINALS),
            ("st_receive", tc::RECEIVE),
            ("st_deadlines", tc::DEADLINES),
            ("st_passes", tc::PASSES),
            ("st_tick", tc::TICK),
            ("st_serve", tc::T_SERVE),
            ("st_deliver", tc::DELIVER),
            ("st_send", tc::SEND),
            ("st_release", tc::RELEASE),
            ("st_maintain", tc::MAINTAIN),
        ] {
            line.push_str(&format!(
                " {name}={:.2}",
                self.win_stage[stage] as f64 / turns / 1e3
            ));
        }
        self.win_stage = [0; tc::STAGES];
        println!("{line}");
        let ages = tc::take_ages();
        let unit = self.p.age_unit_us as f64 / 1e3;
        let mut text = format!(
            "TURNLAB age label={} t_ms={:.1} unit_ms={unit}",
            self.p.label,
            (self.t_ns - self.t0_ns) as f64 / 1e6
        );
        const POINTS: [&str; tc::AGE_POINTS] =
            ["admit", "bound", "data", "complete", "acked", "refused"];
        for (point, name) in POINTS.iter().enumerate() {
            let hist = &ages[point * tc::AGE_BUCKETS..(point + 1) * tc::AGE_BUCKETS];
            let total: u64 = hist.iter().map(|count| u64::from(*count)).sum();
            let quantile = |num: u64| -> f64 {
                let (mut seen, want) = (0u64, (total * num).div_ceil(100).max(1));
                for (bucket, count) in hist.iter().enumerate() {
                    seen += u64::from(*count);
                    if seen >= want {
                        return bucket as f64 * unit;
                    }
                }
                -1.0
            };
            if total == 0 {
                text.push_str(&format!(" {name}=0"));
            } else {
                text.push_str(&format!(
                    " {name}={total}:{:.0}/{:.0}/{:.0}",
                    quantile(10),
                    quantile(50),
                    quantile(90)
                ));
            }
        }
        let mut took: Vec<u32> = self.stats.waits[self.snap_waits..]
            .iter()
            .map(|wait| wait[0].saturating_sub(wait[1]).saturating_sub(wait[2]))
            .collect();
        took.sort_unstable();
        if took.is_empty() {
            text.push_str(" client_take=0");
        } else {
            let at = |num: usize| f64::from(took[(took.len() - 1) * num / 100]) / 1e6;
            text.push_str(&format!(
                " client_take={}:{:.2}/{:.2}/{:.2}",
                took.len(),
                at(10),
                at(50),
                at(90)
            ));
        }
        println!("{text}");
        self.snap_at = now;
        self.snap_t = self.t_ns;
        self.snap_waits = self.stats.waits.len();
    }

    fn resume(&mut self) {
        self.stalled = false;
        self.dev_max = 1 << 16;
        self.window.clear();
        self.after_left = 8192;
        self.ev = Ev::After;
    }

    fn print_last(&self, name: &str) {
        let census = self.scene.owner.census();
        println!(
            "TURNLAB eventturn label={} name={name} live_before={} total_ns={} owner_active={} owner_draining={} \
             high_water={} parts={}",
            self.p.label,
            self.ev_live,
            self.last.0,
            census.active,
            census.draining,
            self.scene.owner.lab_high_water(),
            parts(&self.last),
        );
    }

    fn print_window(&mut self, name: &str) {
        let mut sums = [0u64; tc::STAGES];
        let (mut work, mut total) = (0u64, 0u64);
        for turn in &self.window {
            total += turn.0;
            if turn.0 >= 500 {
                work += turn.0;
            }
            for (sum, took) in sums.iter_mut().zip(turn.1) {
                *sum += took;
            }
        }
        let mut by_sum: Vec<usize> = (0..tc::STAGES)
            .filter(|stage| {
                *stage != tc::OUTSIDE
                    && *stage != tc::LINK
                    && *stage != tc::DEVICE
                    && !(27..30).contains(stage)
            })
            .collect();
        by_sum.sort_by_key(|stage| std::cmp::Reverse(sums[*stage]));
        let listed: Vec<String> = by_sum
            .iter()
            .take(7)
            .map(|stage| format!("{}:{}", tc::NAMES[*stage], sums[*stage]))
            .collect();
        let mut lens: Vec<u64> = self.window.iter().map(|turn| turn.0).collect();
        lens.sort_unstable();
        let at = |num: usize, den: usize| match lens.is_empty() {
            true => 0,
            false => lens[(lens.len() - 1) * num / den],
        };
        println!(
            "TURNLAB window label={} name={name} live_before={} turns={} total_ns={total} work_ns={work} \
             turn_p50_ns={} turn_p99_ns={} turn_p999_ns={} turn_max_ns={} stage_sums={} sweeps={} swept_slots={} terminals={} events={}",
            self.p.label,
            self.ev_live,
            lens.len(),
            at(1, 2),
            at(99, 100),
            at(999, 1000),
            lens.last().copied().unwrap_or(0),
            listed.join(","),
            self.window.iter().filter(|turn| turn.1[27] > 0).count(),
            sums[27],
            sums[28],
            sums[29],
        );
        self.window.sort_by_key(|turn| std::cmp::Reverse(turn.0));
        for (rank, turn) in self.window.iter().take(6).enumerate() {
            println!(
                "TURNLAB windowturn label={} name={name} rank={} total_ns={} parts={}",
                self.p.label,
                rank + 1,
                turn.0,
                parts(turn),
            );
        }
        self.window.clear();
    }

    fn event_step(&mut self) {
        match self.ev {
            Ev::Idle => {
                if self.p.event != 0 && self.stats.hits >= self.p.event_at_hits {
                    self.stalled = true;
                    self.ev = Ev::Filling;
                    self.ev_rounds = 0;
                }
            }
            Ev::Filling => {
                self.ev_rounds += 1;
                if self.live.len() < self.p.event_live && self.ev_rounds <= 400_000 {
                    return;
                }
                self.paused = true;
                self.backlog.clear();
                self.ev_live = self.live.len();
                let census = self.scene.owner.census();
                let peer0 = self.scene.owner.peer_census(super::datagram::PeerId(0));
                println!(
                    "TURNLAB event label={} kind={} live={} live0={} owner_active={} owner_draining={} \
                     peer0_active={} high_water={} rounds_to_fill={}",
                    self.p.label,
                    self.p.event,
                    self.ev_live,
                    self.live.iter().filter(|get| get.client == 0).count(),
                    census.active,
                    census.draining,
                    peer0.active,
                    self.scene.owner.lab_high_water(),
                    self.ev_rounds,
                );
                self.ev_rounds = 0;
                match self.p.event {
                    1 => {
                        let now = self.now_us();
                        self.epoch0 = self.scene.owner.session_epoch(super::datagram::PeerId(0));
                        self.scene
                            .spare
                            .as_mut()
                            .expect("a spare client")
                            .session(now);
                        self.ev = Ev::Confirming;
                    }
                    2 => {
                        self.window.clear();
                        self.ev = Ev::Expiring;
                    }
                    3 => {
                        self.t_ns += (self.p.get_budget_us + 1_000) * 1_000;
                        self.turn();
                        self.print_last("clock_step");
                        self.window.clear();
                        self.ev = Ev::Expiring;
                    }
                    _ => self.resume(),
                }
            }
            Ev::Confirming => {
                self.ev_rounds += 1;
                let epoch = self.scene.owner.session_epoch(super::datagram::PeerId(0));
                if epoch != self.epoch0 {
                    self.print_last("retire");
                    let mut spare = self.scene.spare.take().expect("a spare client");
                    std::mem::swap(&mut self.scene.clients[0], &mut spare);
                    self.scene.spare = Some(spare);
                    self.live.retain(|get| get.client != 0);
                    self.retiring.retain(|(client, _)| *client != 0);
                    self.resume();
                } else if self.ev_rounds > 400_000 {
                    println!("TURNLAB eventfailed label={} name=retire", self.p.label);
                    self.resume();
                }
            }
            Ev::Expiring => {
                self.ev_rounds += 1;
                if self.live.is_empty() || self.ev_rounds > 4_000_000 {
                    println!(
                        "TURNLAB expired label={} rounds={} left_live={}",
                        self.p.label,
                        self.ev_rounds,
                        self.live.len()
                    );
                    self.print_window("expiring");
                    self.resume();
                }
            }
            Ev::After => {
                if self.after_left == 0 {
                    self.print_window("after");
                    self.paused = false;
                    self.next_arrival_ns = self.t_ns + self.gap();
                    self.ev = Ev::Done;
                }
            }
            Ev::Done => {}
        }
    }

    fn drain(&mut self) {
        self.recording = false;
        for _ in 0..200_000 {
            let uploading = self.lanes.iter().any(|lane| !matches!(lane.up, Up::Idle));
            let reading = self.bigs.iter().any(|lane| lane.id.is_some());
            let busy = !self.live.is_empty() || uploading || reading || self.fill.is_some();
            if !busy {
                break;
            }
            self.clients(Mode::Drain);
            self.turn();
            self.t_ns += 1_000;
        }
        self.backlog.clear();
    }

    fn purge_print(&mut self, phase: &str) {
        if !self.p.cover {
            return;
        }
        let inv = tc::inv_counts();
        let calls = inv[0].max(1);
        let t0 = self.t0_ns;
        let rel = |at: u64| match at {
            0 => -1.0,
            at => at.saturating_sub(t0) as f64 / 1e6,
        };
        let purge = &self.purge;
        println!(
            "TURNLAB purge label={} phase={phase} mode={} sent={} again={} refused={} acked={} first_ms={:.3} \
             last_sent_ms={:.3} take_first_ms={:.3} take_last_ms={:.3} last_ack_ms={:.3} held_max={} held_end={} \
             turns_with={} turn_inv_max={} jobs={} requests={} entries={} nexts={} others={} withdrawn={} \
             calls={} ok={} refused_calls={} joined={} pushed={} repeats={} call_mean_ns={} call_max_ns={} \
             rows_at_max={} rows_mean={} scan_mean_ns={} repeat_mean_ns={} remove_mean_ns={} hold_mean_ns={}",
            self.p.label,
            tc::inv_mode(),
            purge.sent,
            purge.again,
            purge.refused,
            purge.acked,
            rel(purge.first_ns),
            rel(purge.last_sent_ns),
            rel(purge.take_first_ns),
            rel(purge.take_last_ns),
            rel(purge.last_ack_ns),
            purge.held_max,
            self.scene.owner.held_invalidations(),
            purge.turns_with,
            purge.turn_inv_max,
            purge.jobs,
            purge.requests,
            purge.entries,
            purge.nexts,
            purge.others,
            purge.withdrawn,
            inv[0],
            inv[1],
            inv[10],
            inv[9],
            inv[12],
            inv[13],
            self.ns(inv[2]) / calls,
            self.ns(inv[3]),
            inv[11],
            inv[4] / calls,
            self.ns(inv[5]) / calls,
            self.ns(inv[6]) / calls,
            self.ns(inv[7]) / calls,
            self.ns(inv[8]) / calls,
        );
        let at = t0 + self.p.purge_at_us * 1_000;
        let ms = 1_000_000u64;
        let wins = [
            ("before", t0, at),
            ("w5", at, at + 5 * ms),
            ("w20", at, at + 20 * ms),
            ("w100", at, at + 100 * ms),
            ("w500", at, at + 500 * ms),
            ("past500", at + 500 * ms, u64::MAX),
            ("taking", purge.take_first_ns, purge.take_last_ns),
            (
                "draining",
                purge.take_last_ns,
                purge.last_ack_ns.max(purge.take_last_ns),
            ),
        ];
        for (name, low, high) in wins {
            for client in 0..3u8 {
                let mut waits: Vec<(u32, u32)> = (self
                    .stats
                    .arrivals
                    .iter()
                    .zip(&self.stats.waits)
                    .zip(&self.stats.wait_client))
                .filter(|((arrival, _), by)| {
                    **arrival >= low && **arrival < high && (client == 2 || **by == client)
                })
                .map(|((_, wait), _)| {
                    (
                        wait[0],
                        wait[0].saturating_sub(wait[1]).saturating_sub(wait[2]),
                    )
                })
                .collect();
                waits.sort_unstable();
                let mut served: Vec<u32> = waits.iter().map(|wait| wait.1).collect();
                served.sort_unstable();
                let q = |num: usize, den: usize| match waits.is_empty() {
                    true => (0, 0),
                    false => (
                        waits[(waits.len() - 1) * num / den].0,
                        served[(served.len() - 1) * num / den],
                    ),
                };
                println!(
                    "TURNLAB purgewin label={} phase={phase} win={name} client={client} from_ms={:.3} to_ms={:.3} n={} p50_ns={} p90_ns={} \
                     p99_ns={} p999_ns={} max_ns={} sent_p50_ns={} sent_p90_ns={} sent_p99_ns={} sent_p999_ns={} sent_max_ns={}",
                    self.p.label,
                    rel(low),
                    if high == u64::MAX { -1.0 } else { rel(high) },
                    waits.len(),
                    q(1, 2).0,
                    q(9, 10).0,
                    q(99, 100).0,
                    q(999, 1000).0,
                    q(1, 1).0,
                    q(1, 2).1,
                    q(9, 10).1,
                    q(99, 100).1,
                    q(999, 1000).1,
                    q(1, 1).1,
                );
            }
        }
        let (ends, begins) = (inv[14].max(1), inv[18].max(1));
        println!(
            "TURNLAB coverparts label={} phase={phase} end_calls={} end_fencing_mean_ns={} end_between_mean_ns={} \
             end_retain_mean_ns={} end_flight_mean_ns={} end_fencing_ms={:.3} end_retain_ms={:.3} end_flight_ms={:.3} \
             begin_calls={} begin_sort_mean_ns={} begin_scan_mean_ns={} begin_fencing_mean_ns={} begin_sort_ms={:.3} \
             begin_scan_ms={:.3} begin_fencing_ms={:.3}",
            self.p.label,
            inv[14],
            self.ns(inv[15]) / ends,
            self.ns(inv[22]) / ends,
            self.ns(inv[16]) / ends,
            self.ns(inv[17]) / ends,
            self.ns(inv[15]) as f64 / 1e6,
            self.ns(inv[16]) as f64 / 1e6,
            self.ns(inv[17]) as f64 / 1e6,
            inv[18],
            self.ns(inv[19]) / begins,
            self.ns(inv[20]) / begins,
            self.ns(inv[21]) / begins,
            self.ns(inv[19]) as f64 / 1e6,
            self.ns(inv[20]) as f64 / 1e6,
            self.ns(inv[21]) as f64 / 1e6,
        );
        let (mean_bound, turn_bound) = (
            env("TURNLAB_PURGE_MEAN_BOUND_NS", 0),
            env("TURNLAB_PURGE_TURN_BOUND_NS", 0),
        );
        if phase == "open" && mean_bound > 0 {
            let mean = self.ns(inv[2]) / calls;
            assert!(
                mean <= mean_bound,
                "a removal took {mean} ns at the mean over {} INVALIDATEs where {mean_bound} ns bound",
                inv[0]
            );
        }
        if phase == "open" && turn_bound > 0 {
            let longest = self.stats.stage[tc::R_INV].max;
            assert!(
                longest <= turn_bound,
                "one turn spent {longest} ns in hold_invalidation where {turn_bound} ns bound"
            );
        }
    }

    fn print(&mut self, phase: &str, rate: f64) {
        self.print24(phase);
        self.purge_print(phase);
        let label = self.p.label.clone();
        let span_ns = self.t_ns - self.t0_ns;
        let (flows, flow0) = (tc::flows(), self.flow0);
        let moved = |at: usize| flows[at] - flow0[at];
        println!(
            "TURNLAB bursts label={label} phase={phase} rx={} rx_full={} tx={} tx_budget={} tx_full={} ticks_term_full={} \
             terminals={} ticks_submit_full={} acks_in={}",
            moved(tc::F_RX),
            moved(tc::F_RX_FULL),
            moved(tc::F_TX),
            moved(tc::F_TX_BUDGET),
            moved(tc::F_TX_FULL),
            moved(21),
            moved(22),
            moved(23),
            moved(17),
        );
        let stats = &mut self.stats;
        let mut lens = stats.lens.clone();
        lens.sort_unstable();
        let at = |per_100k: usize| match lens.is_empty() {
            true => 0,
            false => lens[(lens.len() - 1) * per_100k / 100_000],
        };
        let idle = lens.iter().filter(|len| **len < 500).count();
        println!(
            "TURNLAB turns label={label} phase={phase} rate_hz={rate:.0} turns={} span_ms={:.3} link_ms={:.3} \
             idle_turns={idle} hits={} missing={} refused={} held_rounds={} puts_done={} puts_failed={} \
             invalidated={} refilled={} turn_p50_ns={} turn_p90_ns={} turn_p99_ns={} turn_p999_ns={} \
             turn_p9999_ns={} turn_max_ns={}",
            lens.len(),
            span_ns as f64 / 1e6,
            stats.link_ns as f64 / 1e6,
            stats.hits,
            stats.missing,
            stats.refused,
            stats.held_rounds,
            stats.puts_done,
            stats.puts_failed,
            stats.invalidated,
            stats.refilled,
            at(50_000),
            at(90_000),
            at(99_000),
            at(99_900),
            at(99_990),
            lens.last().copied().unwrap_or(0),
        );
        let mut inflight = stats.inflight.clone();
        inflight.sort_unstable();
        let in_at = |num: usize, den: usize| match inflight.is_empty() {
            true => 0,
            false => inflight[(inflight.len() - 1) * num / den],
        };
        println!(
            "TURNLAB flight label={label} phase={phase} inflight_p50={} inflight_p99={} inflight_max={} high_water={} \
             dev_ms={:.3} work_ns_per_hit={:.0} busy_ns_per_hit={:.0}",
            in_at(1, 2),
            in_at(99, 100),
            in_at(1, 1),
            self.scene.owner.lab_high_water(),
            stats.dev_ns as f64 / 1e6,
            stats.work_ns as f64 / stats.hits.max(1) as f64,
            stats.busy_ns as f64 / stats.hits.max(1) as f64,
        );
        for row in stats.by_live.iter().filter(|row| row[0] > 0) {
            let per = |sum: u64| sum / row[0];
            println!(
                "TURNLAB bylive label={label} phase={phase} live_mean={} turns={} turn_mean_ns={} passes_mean_ns={} \
                 deadlines_mean_ns={} receive_mean_ns={} send_mean_ns={} tick_mean_ns={} release_mean_ns={}",
                per(row[8]),
                row[0],
                per(row[1]),
                per(row[2]),
                per(row[3]),
                per(row[4]),
                per(row[5]),
                per(row[6]),
                per(row[7]),
            );
        }
        let mut times = stats.put_times.clone();
        times.sort_unstable();
        let time_at = |per_100: usize| match times.is_empty() {
            true => 0.0,
            false => times[(times.len() - 1) * per_100 / 100] as f64 / 1e6,
        };
        let domain = self.scene.storage.domain_report();
        println!(
            "TURNLAB maintain label={label} phase={phase} calls={} steps={} full_calls={} stopped={} totals={:?} \
             members={} retired={} in_flight={} free={} low={} limit={}",
            self.maint[0],
            self.maint[1],
            self.maint[2],
            self.maint[3],
            self.scene.storage.maintain_totals(),
            domain.map_or(0, |domain| domain.members),
            domain.map_or(0, |domain| domain.retired_units),
            domain.map_or(0, |domain| domain.in_flight_units),
            domain.map_or(0, |domain| domain.free_units),
            domain.map_or(0, |domain| domain.low_units),
            domain.map_or(0, |domain| domain.retired_limit),
        );
        println!(
            "TURNLAB uploads label={label} phase={phase} lanes={} len={} done={} failed={} time_p50_ms={:.3} \
             time_p90_ms={:.3} time_max_ms={:.3} mib_per_s={:.2} report={:?}",
            self.p.put_lanes,
            self.p.put_len,
            stats.puts_done,
            stats.puts_failed,
            time_at(50),
            time_at(90),
            time_at(100),
            stats.puts_done as f64 * self.p.put_len as f64 / 1_048_576.0 * 1e9
                / span_ns.max(1) as f64,
            self.scene.owner.put_report(),
        );
        let mut big_times = stats.big_times.clone();
        big_times.sort_unstable();
        let mut big_firsts = stats.big_firsts.clone();
        big_firsts.sort_unstable();
        let ms_at = |sorted: &[u64], per_100: usize| match sorted.is_empty() {
            true => 0.0,
            false => sorted[(sorted.len() - 1) * per_100 / 100] as f64 / 1e6,
        };
        let serve = self.scene.owner.serve_report();
        println!(
            "TURNLAB bigs label={label} phase={phase} lanes={} len={} done={} failed={} time_p10_ms={:.3} \
             time_p50_ms={:.3} time_p90_ms={:.3} time_max_ms={:.3} first_p50_ms={:.3} first_p99_ms={:.3} \
             mib_per_s={:.2} work_ns_per_fragment={:.0} serve_retries={} serve_hole_resends={}",
            self.p.big_lanes,
            self.p.big_len,
            stats.bigs_done,
            stats.bigs_failed,
            ms_at(&big_times, 10),
            ms_at(&big_times, 50),
            ms_at(&big_times, 90),
            ms_at(&big_times, 100),
            ms_at(&big_firsts, 50),
            ms_at(&big_firsts, 99),
            stats.bigs_done as f64 * self.p.big_len as f64 / 1_048_576.0 * 1e9
                / span_ns.max(1) as f64,
            stats.work_ns as f64
                / (stats.bigs_done as f64 * self.p.big_len.div_ceil(8192) as f64).max(1.0),
            serve.retries,
            serve.hole_resends,
        );
        for client in 0..2u8 {
            let mut own: Vec<u32> = (stats.waits.iter().zip(&stats.wait_client))
                .filter(|(_, by)| **by == client)
                .map(|(wait, _)| wait[0])
                .collect();
            own.sort_unstable();
            let own_at = |per_100k: usize| match own.is_empty() {
                true => 0,
                false => own[(own.len() - 1) * per_100k / 100_000],
            };
            println!(
                "TURNLAB hitwait_client label={label} phase={phase} client={client} n={} p50_ns={} p90_ns={} p99_ns={} \
                 p999_ns={} max_ns={}",
                own.len(),
                own_at(50_000),
                own_at(90_000),
                own_at(99_000),
                own_at(99_900),
                own_at(100_000),
            );
            let mut done: Vec<u32> = (stats.dones.iter().zip(&stats.wait_client))
                .filter(|(_, by)| **by == client)
                .map(|(took, _)| *took)
                .collect();
            done.sort_unstable();
            let done_at = |per_100k: usize| match done.is_empty() {
                true => 0,
                false => done[(done.len() - 1) * per_100k / 100_000],
            };
            println!(
                "TURNLAB hitdone_client label={label} phase={phase} client={client} n={} p50_ns={} p90_ns={} p99_ns={} \
                 p999_ns={} max_ns={}",
                done.len(),
                done_at(50_000),
                done_at(90_000),
                done_at(99_000),
                done_at(99_900),
                done_at(100_000),
            );
        }
        for (stage, hist) in stats.stage.iter().enumerate() {
            if stage == tc::OUTSIDE || tc::NAMES[stage] == "-" || hist.sum == 0 {
                continue;
            }
            println!(
                "TURNLAB stage label={label} phase={phase} name={} share_pct={:.2} sum_ms={:.3} p50_ns={} p99_ns={} \
                 p999_ns={} max_ns={} over_1us={} over_10us={} over_100us={} over_1ms={}",
                tc::NAMES[stage],
                hist.sum as f64 * 100.0 / span_ns.max(1) as f64,
                hist.sum as f64 / 1e6,
                hist.quantile(50, 100),
                hist.quantile(99, 100),
                hist.quantile(999, 1000),
                hist.max,
                hist.over[0],
                hist.over[1],
                hist.over[2],
                hist.over[3],
            );
        }
        stats.top.sort_by_key(|a| std::cmp::Reverse(a.total));
        stats.top.truncate(100);
        let mut dominant: Vec<(usize, u64, u64)> = Vec::new();
        for turn in &stats.top {
            let held = (0..tc::STAGES)
                .filter(|stage| {
                    *stage != tc::LINK
                        && *stage != tc::DEVICE
                        && !(27..30).contains(stage)
                        && !(18..20).contains(stage)
                })
                .max_by_key(|stage| turn.stages[*stage])
                .unwrap_or(0);
            match dominant.iter_mut().find(|entry| entry.0 == held) {
                Some(entry) => {
                    entry.1 += 1;
                    entry.2 = entry.2.max(turn.stages[held]);
                }
                None => dominant.push((held, 1, turn.stages[held])),
            }
        }
        dominant.sort_by_key(|a| std::cmp::Reverse(a.1));
        let held: Vec<String> = dominant
            .iter()
            .map(|(stage, count, longest)| format!("{}:{count}:{longest}", tc::NAMES[*stage]))
            .collect();
        println!(
            "TURNLAB top100 label={label} phase={phase} shortest_ns={} held_most={}",
            stats.top.last().map_or(0, |turn| turn.total),
            held.join(","),
        );
        for (rank, turn) in stats.top.iter().take(12).enumerate() {
            let parts: Vec<String> = (0..tc::STAGES)
                .filter(|stage| {
                    (turn.stages[*stage] * 50 >= turn.total && *stage != tc::OUTSIDE)
                        || ((18..20).contains(stage) && turn.stages[*stage] > 0)
                })
                .map(|stage| format!("{}:{}", tc::NAMES[stage], turn.stages[stage]))
                .collect();
            println!(
                "TURNLAB topturn label={label} phase={phase} rank={} total_ns={} at_ms={:.3} index={} live={} \
                 backlog={} heap={}/{}/{} parts={}",
                rank + 1,
                turn.total,
                (turn.at_ns - self.t0_ns) as f64 / 1e6,
                turn.index,
                turn.live,
                turn.backlog,
                turn.heap.0,
                turn.heap.1,
                turn.heap.2,
                parts.join(","),
            );
        }
        if self.p.capture > 0 && phase == "open" {
            let storm = &self.storm;
            let to_ns =
                |ticks: u64| (u128::from(ticks) * 1_000_000_000 / u128::from(self.freq)) as u64;
            let last_ns = to_ns(storm.last_ticks);
            let from = storm.done_at_ns;
            let mut behind: Vec<u32> = (stats.arrivals.iter().zip(&stats.waits))
                .filter(|(arrival, _)| **arrival >= from && **arrival <= from + last_ns.max(1))
                .map(|(_, wait)| wait[0])
                .collect();
            behind.sort_unstable();
            println!(
                "TURNLAB storm label={label} capture={} removed={} walk_turns={} side={} members={} \
                 last_walk_turn_ns={last_ns} finish_ns={} ending={} done_at_ms={:.3} hits_behind_last_turn={} \
                 their_wait_p50_ns={} their_wait_max_ns={}",
                self.p.capture,
                storm.removed,
                storm.walk_turns,
                storm.side,
                storm.members,
                to_ns(storm.finish_ticks),
                storm.ending,
                (from - self.t0_ns) as f64 / 1e6,
                behind.len(),
                behind.get(behind.len() / 2).copied().unwrap_or(0),
                behind.last().copied().unwrap_or(0),
            );
        }
        let mut waits = stats.waits.clone();
        waits.sort_unstable_by_key(|wait| wait[0]);
        let n = waits.len();
        if n == 0 {
            return;
        }
        let wait_at = |per_100k: usize| waits[(n - 1) * per_100k / 100_000][0];
        for (name, from) in [("p50", 0usize), ("p99", 99_000), ("p999", 99_900)] {
            let tail = &waits[(n - 1) * from / 100_000..];
            let (mut total, mut ahead, mut slot) = (0u64, 0u64, 0u64);
            let mut aheads: Vec<u32> = Vec::new();
            let mut turns: Vec<u32> = Vec::new();
            for [wait, rest, held, lived] in tail {
                total += u64::from(*wait);
                ahead += u64::from(*rest);
                slot += u64::from(*held);
                aheads.push(*rest);
                turns.push(*lived);
            }
            aheads.sort_unstable();
            turns.sort_unstable();
            println!(
                "TURNLAB hittail label={label} phase={phase} from={name} n={} wait_first_ns={} mean_ns={} under_way_share_pct={:.1} \
                 slot_share_pct={:.1} under_way_p50_ns={} under_way_max_ns={} turns_p50={} turns_max={}",
                tail.len(),
                tail[0][0],
                total / tail.len() as u64,
                ahead as f64 * 100.0 / total.max(1) as f64,
                slot as f64 * 100.0 / total.max(1) as f64,
                aheads[aheads.len() / 2],
                aheads[aheads.len() - 1],
                turns[turns.len() / 2],
                turns[turns.len() - 1],
            );
        }
        println!(
            "TURNLAB hitwait label={label} phase={phase} n={n} p50_ns={} p90_ns={} p99_ns={} p999_ns={} \
             p9999_ns={} max_ns={}",
            wait_at(50_000),
            wait_at(90_000),
            wait_at(99_000),
            wait_at(99_900),
            wait_at(99_990),
            waits[n - 1][0],
        );
        let turn_bound = env("TURNLAB_TURN_BOUND_NS", 0);
        if phase == "closed" && turn_bound > 0 {
            let longest = u64::from(lens.last().copied().unwrap_or(0));
            assert!(
                longest <= turn_bound,
                "the closed loop's longest turn of {longest} ns passes the bound of {turn_bound} ns"
            );
        }
        let bound = env("TURNLAB_WAIT_P99_BOUND_NS", 0);
        if phase == "open" && bound > 0 {
            assert!(
                u64::from(wait_at(99_000)) <= bound,
                "a hit's 99th wait of {} ns passes the bound of {bound} ns",
                wait_at(99_000)
            );
        }
    }
}

/// A policy whose side list holds every member of a pool of `slots` slots.
fn capture_policy(slots: usize) -> CapturePolicy {
    let config = CaptureConfig {
        n_max: slots,
        slot_bound: slots,
        byte_trigger: u64::MAX,
        time_ceiling_ns: 1,
        paced_unit_ns: 100_000,
        fast_unit_ns: 100_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: slots,
        extent_words: slots,
    };
    CapturePolicy::new(config, 0, &mut EngineBudget::unlimited()).unwrap()
}

/// Idle-spin gaps provide a host baseline for comparing long turn durations.
fn spin_gaps(span_ms: u64) -> String {
    let per_ns = tc::frequency() as f64 / 1e9;
    let span = (span_ms as f64 * 1e6 * per_ns) as u64;
    let bounds = [1_000u64, 5_000, 20_000, 100_000].map(|ns| (ns as f64 * per_ns) as u64);
    let (start, mut over, mut longest) = (tc::ticks(), [0u64; 4], 0u64);
    let mut last = start;
    loop {
        let now = tc::ticks();
        let gap = now - last;
        last = now;
        if gap > bounds[0] {
            longest = longest.max(gap);
            for (at, bound) in bounds.iter().enumerate() {
                over[at] += u64::from(gap > *bound);
            }
        }
        if now - start > span {
            break;
        }
    }
    format!(
        "spin span_ms={span_ms} gaps_over_1us={} over_5us={} over_20us={} over_100us={} longest_ns={:.0}",
        over[0],
        over[1],
        over[2],
        over[3],
        longest as f64 / per_ns
    )
}

/// The nanoseconds one stage mark costs on this host.
fn mark_cost_ns() -> f64 {
    let rounds = 1_000_000u64;
    let from = tc::ticks();
    for _ in 0..rounds {
        tc::enter(tc::REST);
    }
    let took = tc::ticks() - from;
    tc::enter(tc::OUTSIDE);
    let _ = tc::take();
    took as f64 * 1e9 / tc::frequency() as f64 / rounds as f64
}

/// `TURNLAB_NET=1` runs the load: a pool filled by local fills, a closed loop that measures the hit rate at
/// full client slots, then an open loop at `TURNLAB_LOAD_PCT` of that rate or at `TURNLAB_RATE` hits a second.
#[test]
fn turnlab_owner_load() {
    if env("TURNLAB_NET", 0) == 0 {
        return;
    }
    let mut p = Params::from_env();
    println!("TURNLAB params {p:?}");
    let mlock = env("TURNLAB_MLOCK", 0);
    if mlock == 1 {
        let start = std::time::Instant::now();
        // SAFETY: the call takes its flags alone.
        let result = unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) };
        println!(
            "TURNLAB mlock label={} mode=1 result={result} ns={} error={:?}",
            p.label,
            start.elapsed().as_nanos(),
            (result != 0).then(std::io::Error::last_os_error)
        );
    }
    crate::storage::test_platform::TURNLAB_POPULATE.store(
        env("TURNLAB_POPULATE", 0) != 0,
        std::sync::atomic::Ordering::Relaxed,
    );
    let census = env("TURNLAB_CENSUS", 0) != 0;
    crate::instrument::census::set(census);
    let faults_at_start = tc::minor_faults();
    tc::set_skip_walks(env("TURNLAB_SKIP_WALKS", 0) != 0);
    println!(
        "TURNLAB clock counter_hz={} mark_cost_ns={:.1}",
        tc::frequency(),
        mark_cost_ns()
    );
    println!("TURNLAB {}", spin_gaps(env("TURNLAB_SPIN_MS", 500)));
    let puts = env("TURNLAB_PUTS", 2 * p.put_lanes as u64) as u32;
    let room = p
        .batch
        .max(2 * p.session_slots + 8)
        .max(puts * p.put_window)
        .max(env("TURNLAB_ROOM", 0) as u32);
    TURNLAB_BATCH.with(|batch| batch.set(room));
    TURNLAB_MEDIA.with(|media| media.set((p.units as u64 + 65_536) * 4096));
    crate::storage::volume_fixture::TURNLAB_DEPTH.with(|depth| depth.set(p.depth));
    crate::storage::volume_fixture::TURNLAB_BURST.with(|burst| burst.set(p.burst));
    crate::storage::volume_fixture::TURNLAB_READ_AHEAD
        .with(|ahead| ahead.set(env("TURNLAB_READ_AHEAD", 0) as u8));
    crate::storage::volume_fixture::TURNLAB_READ_COMMANDS
        .with(|commands| commands.set(env("TURNLAB_READ_COMMANDS", 0) as u32));
    crate::storage::volume_fixture::TURNLAB_BUFFER
        .with(|len| len.set(env("TURNLAB_BUFFER", 0) as u32));
    super::put_tests::TURNLAB_LINK_CAP.with(|cap| cap.set(p.link_cap));
    tc::set_knobs(env("TURNLAB_KNOBS", 0) as u32);
    tc::set_short_bound(env("TURNLAB_SHORT_BOUND", 8) as u32);
    tc::set_age(p.get_budget_us, p.age_unit_us);
    let read_ops = env("TURNLAB_READ_OPS", u64::from(p.request_slots - puts)) as u32;
    let shape = Shape {
        units: p.units,
        slots: p.slots,
    };
    let storage = crate::storage::owner_fixture::sequence_storage_retiring(
        p.body_cap,
        shape,
        (read_ops, puts, puts as usize + 2),
        (2, env("TURNLAB_T_EXTRA", 1)),
    );
    let minimum = storage.maintain_minimum();
    println!(
        "TURNLAB plan label={} maintain_minimum={minimum} read_ops={read_ops} domain={:?}",
        p.label,
        storage.domain_report()
    );
    if env("TURNLAB_MAINTAIN_MIN", 0) != 0 {
        p.maintain_work = minimum;
    }
    let sources = SOURCES.max((p.put_window + 1) * p.put_lanes as u32);
    let (config, client) = (p.owner(), p.client());
    scene_built(
        storage,
        (config, true),
        client,
        sources,
        &PRINCIPALS,
        None,
        |mut scene| {
            crate::instrument::census::set(false);
            if census {
                census_print(&p.label, "built", true);
            }
            println!(
                "TURNLAB built label={} thread_major={} thread_faults={} populated_bytes={} populate_refused={}",
                p.label,
                tc::major_faults(),
                tc::minor_faults() - faults_at_start,
                crate::storage::test_platform::TURNLAB_POPULATED
                    .load(std::sync::atomic::Ordering::Relaxed),
                crate::storage::test_platform::TURNLAB_POPULATE_REFUSED
                    .load(std::sync::atomic::Ordering::Relaxed),
            );
            if env("TURNLAB_TOUCH", 0) != 0 {
                let before = tc::minor_faults();
                let (mappings, bytes, refused, ns) = touch_all();
                println!(
                    "TURNLAB touch label={} mappings={mappings} bytes={bytes} refused={refused} ns={ns} faults={}",
                    p.label,
                    tc::minor_faults() - before
                );
            }
            if mlock == 2 {
                let (start, before) = (std::time::Instant::now(), tc::minor_faults());
                // SAFETY: the call takes its flags alone.
                let result = unsafe { libc::mlockall(libc::MCL_CURRENT) };
                println!(
                    "TURNLAB mlock label={} mode=2 result={result} ns={} faults={} error={:?}",
                    p.label,
                    start.elapsed().as_nanos(),
                    tc::minor_faults() - before,
                    (result != 0).then(std::io::Error::last_os_error)
                );
            }
            tc::set_faults(env("TURNLAB_FAULTS", 0) != 0);
            tc::set_heap(env("TURNLAB_HEAP", 0) != 0);
            crate::instrument::sites::set(env("TURNLAB_SITES", 0) != 0);
            let templates = [scene.template_id(0), scene.template_id(1)];
            tc::set_inv_mode(env("TURNLAB_INV_MODE", 0) as u8);
            let covered = p.cover.then(|| {
            let (pages, cap) = (env("TURNLAB_PAGES", 1024) as u16, env("TURNLAB_PAGE_CAP", 131_072) as u32);
            crate::storage::store_tests::PAGES.with(|cell| cell.set(pages));
            crate::storage::store_tests::PAGE_CAP.with(|cell| cell.set(cap));
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, client) = super::put_tests::fenced_coverage(&store, scene.owner.tenure());
            let installed = scene.owner.install_coverage(fencing).is_ok();
            println!(
                "TURNLAB cover label={} pages={pages} page_cap={cap} installed={installed} inv_mode={} held_row_bytes={}",
                p.label,
                tc::inv_mode(),
                super::owner::held_row_bytes(),
            );
            assert!(installed, "the owner takes the fencing");
            client
        });
            if env("TURNLAB_DROP_TEMPLATES", 0) != 0 {
                for (peer, id) in templates.into_iter().enumerate() {
                    scene.clients[peer].cancel(id);
                }
            }
            let mut lab = Lab::new(&mut scene, p.clone());
            lab.cover = covered;
            if env("TURNLAB_DROP_TEMPLATES", 0) != 0 {
                lab.retiring.extend(templates.into_iter().enumerate());
            }
            let (published, large) = if p.big_first {
                let large = lab.populate_big();
                (lab.populate(), large)
            } else {
                let published = lab.populate();
                (published, lab.populate_big())
            };
            if p.purge_resident && p.purges > 0 {
                let residents = lab.populate_residents();
                println!(
                    "TURNLAB residents label={} published={residents} of={}",
                    p.label, p.purges
                );
            }
            println!(
                "TURNLAB populated_big label={} objects={large} of={} len={}",
                p.label, p.big_objects, p.big_len
            );
            lab.hot = p.hot.min(published).max(1);
            if p.hot_tail {
                lab.hot_base = lab.last_key - lab.hot;
            }
            println!(
                "TURNLAB populated label={} objects={published} of={} rounds={} hot={}",
                p.label, p.objects, lab.rounds, lab.hot
            );
            println!(
                "TURNLAB faults label={} phase=fill total={} in_turns={} turns_with=0 turn_max=0 by={}",
                p.label,
                lab.stats.flt.iter().sum::<u64>(),
                (0..tc::STAGES)
                    .filter(|at| *at != tc::OUTSIDE)
                    .map(|at| lab.stats.flt[at])
                    .sum::<u64>(),
                by_stage(&lab.stats.flt),
            );
            println!(
                "TURNLAB majors label={} phase=fill total={} in_turns={} by={}",
                p.label,
                lab.stats.maj.iter().sum::<u64>(),
                (0..tc::STAGES)
                    .filter(|at| *at != tc::OUTSIDE)
                    .map(|at| lab.stats.maj[at])
                    .sum::<u64>(),
                by_stage(&lab.stats.maj),
            );
            println!(
                "TURNLAB probes label={} phase=fill end_probes={:?}",
                p.label,
                tc::probes()
            );
            heap_print(
                &p.label,
                "fill",
                &lab.stats.heap,
                lab.stats.heap_turns_with,
                lab.stats.heap_turn_max,
            );
            sites_print(&p.label, "fill");
            if census {
                census_print(&p.label, "filled", false);
            }
            let cold = env("TURNLAB_COLD_CODE", 0);
            if cold != 0 {
                let (mappings, bytes, before, behind) = cold_code(cold == 1);
                println!(
                    "TURNLAB coldcode label={} mode={cold} mappings={mappings} bytes={bytes} resident_pages_before={before} resident_pages_behind={behind}",
                    p.label
                );
            }
            if mlock == 3 {
                let (start, before) = (
                    std::time::Instant::now(),
                    (tc::minor_faults(), tc::major_faults()),
                );
                // SAFETY: the call takes its flags alone.
                let result = unsafe { libc::mlockall(libc::MCL_CURRENT) };
                println!(
                    "TURNLAB mlock label={} mode=3 result={result} ns={} faults={} major={} error={:?}",
                    p.label,
                    start.elapsed().as_nanos(),
                    tc::minor_faults() - before.0,
                    tc::major_faults() - before.1,
                    (result != 0).then(std::io::Error::last_os_error)
                );
            }
            let capacity = lab.closed_loop();
            let rate = match p.rate {
                0 => capacity * p.load_pct as f64 / 100.0,
                rate => rate as f64,
            };
            println!(
                "TURNLAB capacity label={} closed_hits_per_s={capacity:.0} open_rate_hz={rate:.0}",
                p.label
            );
            lab.hold();
            if census {
                census_print(&p.label, "closed", false);
            }
            lab.open_loop(rate);
            println!(
                "TURNLAB probes label={} phase=end end_probes={:?}",
                p.label,
                tc::probes()
            );
            if census {
                census_print(&p.label, "open", false);
            }
        },
    );
}

/// The stages that took a fault, each with its count.
fn heap_own(at: usize) -> bool {
    ![tc::OUTSIDE, tc::LOCAL, tc::LINK, tc::DEVICE].contains(&at)
}

fn heap_print(
    label: &str,
    phase: &str,
    heap: &[[u64; 4]; tc::STAGES],
    turns_with: u64,
    turn_max: u64,
) {
    if !tc::heap_on() {
        return;
    }
    let listed: Vec<String> = (0..tc::STAGES)
        .filter(|at| heap[*at][0] + heap[*at][2] > 0)
        .map(|at| {
            format!(
                "{}:{}/{}/{}/{}",
                tc::NAMES[at],
                heap[at][0],
                heap[at][1],
                heap[at][2],
                heap[at][3]
            )
        })
        .collect();
    let sum = |k: usize| {
        (0..tc::STAGES)
            .filter(|at| heap_own(*at))
            .map(|at| heap[at][k])
            .sum::<u64>()
    };
    println!(
        "TURNLAB heap label={label} phase={phase} own_allocs={} own_reallocs={} own_frees={} own_bytes={} turns_with={turns_with} turn_max={turn_max} by={}",
        sum(0),
        sum(1),
        sum(2),
        sum(3),
        listed.join(","),
    );
}

fn sites_print(label: &str, phase: &str) {
    if env("TURNLAB_SITES", 0) == 0 {
        return;
    }
    let (sites, dropped) = crate::instrument::sites::take();
    // SAFETY: `dladdr` writes one `Dl_info` through a pointer to storage of that type.
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    let found = unsafe { libc::dladdr(sites_print as *const libc::c_void, &mut info) };
    let base = if found == 0 {
        0
    } else {
        info.dli_fbase as usize
    };
    println!(
        "TURNLAB sites_head label={label} phase={phase} sites={} dropped={dropped} base={base:#x}",
        sites.len()
    );
    for (n, site) in sites.iter().enumerate() {
        let chain: Vec<String> = (site.frames.iter())
            .take_while(|frame| **frame != 0)
            .map(|frame| format!("{:#x}", frame.wrapping_sub(base)))
            .collect();
        println!(
            "TURNLAB site label={label} phase={phase} n={n} stage={} kind={} calls={} bytes={} largest={} frames={}",
            tc::NAMES[site.stage],
            site.kind,
            site.calls,
            site.bytes,
            site.largest,
            chain.join(","),
        );
    }
}

fn by_stage(flts: &[u64; tc::STAGES]) -> String {
    let listed: Vec<String> = (0..tc::STAGES)
        .filter(|at| flts[*at] > 0)
        .map(|at| format!("{}:{}", tc::NAMES[at], flts[at]))
        .collect();
    listed.join(",")
}

/// Populates every writable private mapping of the process that is anonymous or the heap; returns the mappings, the bytes populated, the mappings the kernel refused and the nanoseconds the calls took.
fn touch_all() -> (u64, u64, u64, u64) {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let start = std::time::Instant::now();
    let (mut mappings, mut bytes, mut refused) = (0, 0, 0);
    for line in maps.lines() {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(perms)) = (fields.next(), fields.next()) else {
            continue;
        };
        let path = fields.nth(3).unwrap_or("");
        if !perms.starts_with("rw")
            || !perms.ends_with('p')
            || !(path.is_empty() || path == "[heap]")
        {
            continue;
        }
        let Some((from, to)) = range.split_once('-') else {
            continue;
        };
        let (Ok(from), Ok(to)) = (
            usize::from_str_radix(from, 16),
            usize::from_str_radix(to, 16),
        ) else {
            continue;
        };
        // SAFETY: the range is a live writable private mapping of this process as the kernel lists it, and the advice keeps its bytes.
        let result = unsafe {
            libc::madvise(
                from as *mut libc::c_void,
                to - from,
                libc::MADV_POPULATE_WRITE,
            )
        };
        mappings += 1;
        if result == 0 {
            bytes += (to - from) as u64;
        } else {
            refused += 1;
        }
    }
    (mappings, bytes, refused, start.elapsed().as_nanos() as u64)
}

impl<'x, 's, 'm> Lab<'x, 's, 'm> {
    /// Bet 24's lines of a phase: the faults by stage, the first turns that took one, the phase's first window beside a later one, the first fills and the first hits.
    fn print24(&mut self, phase: &str) {
        heap_print(
            &self.p.label,
            phase,
            &self.stats.heap,
            self.stats.heap_turns_with,
            self.stats.heap_turn_max,
        );
        sites_print(&self.p.label, phase);
        let label = self.p.label.clone();
        let stats = &self.stats;
        println!(
            "TURNLAB faults label={label} phase={phase} total={} in_turns={} turns_with={} turn_max={} by={}",
            stats.flt.iter().sum::<u64>(),
            (0..tc::STAGES)
                .filter(|at| *at != tc::OUTSIDE)
                .map(|at| stats.flt[at])
                .sum::<u64>(),
            stats.fault_turn_count,
            stats.fault_turn_max,
            by_stage(&stats.flt),
        );
        for (n, turn) in stats.fault_turns.iter().enumerate() {
            println!(
                "TURNLAB faultturn label={label} phase={phase} n={n} index={} at_ms={:.3} total_ns={} faults={} by={} \
                 put_progress_ns={} receive_ns={} send_ns={} deliver_ns={}",
                turn.index,
                turn.at_ns as f64 / 1e6,
                turn.total,
                (0..tc::STAGES)
                    .filter(|at| *at != tc::OUTSIDE)
                    .map(|at| turn.flts[at])
                    .sum::<u64>(),
                by_stage(&turn.flts),
                turn.stages[tc::PUT_PROGRESS],
                turn.stages[tc::RECEIVE],
                turn.stages[tc::SEND],
                turn.stages[tc::DELIVER],
            );
        }
        for (n, turn) in stats.major_turns.iter().enumerate() {
            println!(
                "TURNLAB majorturn label={label} phase={phase} n={n} index={} at_ms={:.3} total_ns={} major={} by={} \
                 minor_by={} put_progress_ns={} receive_ns={} send_ns={} deliver_ns={}",
                turn.index,
                turn.at_ns as f64 / 1e6,
                turn.total,
                (0..tc::STAGES)
                    .filter(|at| *at != tc::OUTSIDE)
                    .map(|at| turn.majs[at])
                    .sum::<u64>(),
                by_stage(&turn.majs),
                by_stage(&turn.flts),
                turn.stages[tc::PUT_PROGRESS],
                turn.stages[tc::RECEIVE],
                turn.stages[tc::SEND],
                turn.stages[tc::DELIVER],
            );
        }
        println!(
            "TURNLAB majors label={label} phase={phase} total={} in_turns={} by={}",
            stats.maj.iter().sum::<u64>(),
            (0..tc::STAGES)
                .filter(|at| *at != tc::OUTSIDE)
                .map(|at| stats.maj[at])
                .sum::<u64>(),
            by_stage(&stats.maj),
        );
        for (name, from, win) in [
            ("early", 0, &stats.early),
            ("ref", stats.ref_ns, &stats.refw),
        ] {
            let listed: Vec<String> = (0..tc::STAGES)
                .filter(|at| *at != tc::OUTSIDE && !(27..30).contains(at) && win.sum[*at] > 0)
                .map(|at| {
                    format!(
                        "{}:{}/{}/{}",
                        tc::NAMES[at],
                        win.sum[at],
                        win.max[at],
                        win.flt[at]
                    )
                })
                .collect();
            println!(
                "TURNLAB window label={label} phase={phase} window={name} from_ms={:.1} len_ms={:.1} turns={} busy={} \
                 total_ns={} longest_ns={} stages_sum_max_faults={}",
                from as f64 / 1e6,
                stats.early_ns as f64 / 1e6,
                win.turns,
                win.busy,
                win.total,
                win.longest,
                listed.join(","),
            );
        }
        if !stats.put_times.is_empty() {
            let mut first: Vec<u64> = stats.put_times.iter().take(16).copied().collect();
            first.sort_unstable();
            let mut all = stats.put_times.clone();
            all.sort_unstable();
            println!(
                "TURNLAB firstfills label={label} phase={phase} n={} first16_min_ns={} first16_p50_ns={} first16_max_ns={} \
                 all_p50_ns={} all_p99_ns={} all_max_ns={}",
                all.len(),
                first[0],
                first[first.len() / 2],
                first[first.len() - 1],
                all[all.len() / 2],
                all[(all.len() - 1) * 99 / 100],
                all[all.len() - 1],
            );
        }
        let head = stats
            .waits
            .len()
            .min(env("TURNLAB_FIRST_HITS", 2_000) as usize);
        if head > 0 {
            let read = |part: &[[u32; 4]]| {
                let mut waits: Vec<u32> = part.iter().map(|wait| wait[0]).collect();
                waits.sort_unstable();
                match waits.len() {
                    0 => (0, 0, 0),
                    n => (waits[n / 2], waits[(n - 1) * 99 / 100], waits[n - 1]),
                }
            };
            let (first, rest) = (read(&stats.waits[..head]), read(&stats.waits[head..]));
            println!(
                "TURNLAB firsthits label={label} phase={phase} first_n={head} first_p50_ns={} first_p99_ns={} first_max_ns={} \
                 rest_n={} rest_p50_ns={} rest_p99_ns={} rest_max_ns={}",
                first.0,
                first.1,
                first.2,
                stats.waits.len() - head,
                rest.0,
                rest.1,
                rest.2,
            );
        }
    }
}

/// The pages a block spans and how many of them the kernel reports resident.
fn residency(ptr: usize, size: usize) -> (usize, usize) {
    let (from, to) = (ptr & !4095, (ptr + size + 4095) & !4095);
    let pages = (to - from) / 4096;
    let mut status = vec![0u8; pages];
    // SAFETY: the status buffer holds one byte for each page of the range, and the call reads no user memory of the range.
    let result =
        unsafe { libc::mincore(from as *mut libc::c_void, to - from, status.as_mut_ptr()) };
    if result != 0 {
        return (pages, usize::MAX);
    }
    (
        pages,
        status.iter().filter(|status| **status & 1 != 0).count(),
    )
}

/// Prints each block of the allocator's census: its size, how it was taken, whether it lives and how many of its pages are resident; with `frames`, the return addresses of its call chain as offsets into the program.
fn census_print(label: &str, at: &str, frames: bool) {
    let (blocks, dropped) = crate::instrument::census::blocks();
    // SAFETY: `dladdr` writes one `Dl_info` through a pointer to storage of that type.
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    let found = unsafe { libc::dladdr(census_print as *const libc::c_void, &mut info) };
    let base = if found == 0 {
        0
    } else {
        info.dli_fbase as usize
    };
    println!(
        "TURNLAB census_head label={label} at={at} blocks={} dropped={dropped} base={base:#x}",
        blocks.len()
    );
    for (n, block) in blocks.iter().enumerate() {
        let (pages, resident) = match block.live {
            true => residency(block.ptr, block.size),
            false => (0, 0),
        };
        let chain: Vec<String> = match frames {
            true => (block.frames.iter())
                .take_while(|frame| **frame != 0)
                .map(|frame| format!("{:#x}", frame.wrapping_sub(base)))
                .collect(),
            false => Vec::new(),
        };
        println!(
            "TURNLAB census label={label} at={at} n={n} size={} zeroed={} live={} pages={pages} resident={resident} frames={}",
            block.size,
            u8::from(block.zeroed),
            u8::from(block.live),
            chain.join(","),
        );
    }
}

/// Bet 24: unmaps the pages of the program's code from this process and asks the kernel to drop the program file from the page cache, so that each function's next run reads its page from the file. Returns the code mappings, their bytes, and their resident pages before and behind the drop.
fn cold_code(drop_file: bool) -> (u64, u64, u64, u64) {
    let Ok(exe) = std::env::current_exe() else {
        return (0, 0, 0, 0);
    };
    let exe_text = exe.to_string_lossy().into_owned();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mut ranges = Vec::new();
    for line in maps.lines() {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(perms)) = (fields.next(), fields.next()) else {
            continue;
        };
        if perms != "r-xp" || fields.nth(3) != Some(exe_text.as_str()) {
            continue;
        }
        let Some((from, to)) = range.split_once('-') else {
            continue;
        };
        if let (Ok(from), Ok(to)) = (
            usize::from_str_radix(from, 16),
            usize::from_str_radix(to, 16),
        ) {
            ranges.push((from, to - from));
        }
    }
    let resident = |ranges: &[(usize, usize)]| -> u64 {
        ranges
            .iter()
            .map(|(from, len)| residency(*from, *len).1 as u64)
            .sum()
    };
    let before = resident(&ranges);
    for (from, len) in &ranges {
        // SAFETY: the range is a private mapping of the program file's code that no write has changed, so the kernel maps each page again from the file at its next use.
        unsafe { libc::madvise(*from as *mut libc::c_void, *len, libc::MADV_DONTNEED) };
    }
    if drop_file && let Ok(file) = std::fs::File::open(&exe) {
        use std::os::fd::AsRawFd;
        // SAFETY: the call advises the kernel about an open file and takes no memory.
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    }
    let bytes: u64 = ranges.iter().map(|(_, len)| *len as u64).sum();
    (ranges.len() as u64, bytes, before, resident(&ranges))
}
