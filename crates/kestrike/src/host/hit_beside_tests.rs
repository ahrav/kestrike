//! `hit_beside` measures the owner thread's time per GET hit.
//!
//! Build the release test executable from the workspace root:
//!
//! ```text
//! cargo test -p kestrike --release --test failover_unit --no-run
//! ```
//!
//! From `crates/kestrike`, set `BIN` to the `failover_unit` executable path reported by Cargo. Run each body size in a separate process pinned to one CPU with address randomization disabled:
//!
//! ```text
//! for size in 1000 68000 100000 250000; do
//!   HB_ARM=alone HB_K=1 HB_SIZE=$size HB_HITS=2000 HB_WARM=200 HB_PROBE=1 HB_MASK=274903073056 \
//!     setarch "$(uname -m)" -R taskset -c 8 "$BIN" --exact host::plan::tests::hit_beside::hit_beside --nocapture \
//!     | grep 'metric=span '
//! done
//! ```
//!
//! On the `metric=span` line, `own_per_hit` reports owner-turn nanoseconds minus time in the doubles, divided by completed measured hits. `HB_MASK=274903073056` selects `link_double`, `device_double`, `helper_job`, `lane_job`, and `cl_link`. `HB_MASK=18446744073709551615` selects all categories in [`probe::NAMES`]; each `metric=piece_hit_<name>` line reports exclusive nanoseconds and probe intervals per hit.
//!
//! `HB_K` sets GET concurrency, `HB_SIZE` sets body size in bytes, and `HB_HITS` sets the number of measured hits after `HB_WARM` warm-up hits.

use std::sync::atomic::Ordering;

use super::*;
use crate::net::SessionState;
use crate::net::owner_tests::collect;
use crate::probe;

const CAP: usize = 32;
fn per() -> usize {
    static PER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *PER.get_or_init(|| env("HB_SESSION_SLOTS", 4).max(1) as usize)
}
fn slots() -> usize {
    2 * per()
}
/// The owner turns behind a hit's end that the gap step counts to the hit, each less an idle turn's median.
const TRAIL: u64 = 2;
const CLASSES: usize = 5;
const CLASS_NAMES: [&str; CLASSES] = ["idle", "walk", "encode", "unit", "publish"];
const HIT_CLASSES: [&str; 3] = ["outside", "inside", "mixed"];
const CEILING: u64 = 600_000;
fn ttl() -> u32 {
    env("HB_TTL_MS", 3_600_000) as u32
}

fn env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn body(size: usize, slot: usize) -> Vec<u8> {
    (0..size)
        .map(|at| {
            (at as u8)
                .wrapping_mul(31)
                .wrapping_add((slot as u8).wrapping_mul(17).wrapping_add(size as u8))
        })
        .collect()
}

fn wide_key(n: u64) -> [u8; 32] {
    let mut key = object_key(1);
    key[16..24].copy_from_slice(&n.to_le_bytes());
    key[24] = 0xA5;
    key
}

fn class_of(stage: u8) -> usize {
    match stage {
        0 => 0,
        1 => 1,
        2 | 3 => 2,
        4..=7 => 3,
        _ => 4,
    }
}

fn client_of(slot: usize, fillers: usize, each: usize) -> usize {
    if fillers == 2 {
        usize::from(slot < per() - each)
    } else {
        usize::from(slot < per())
    }
}

#[derive(Clone, Copy)]
struct Mark {
    acc: [u64; probe::N],
    cnt: [u64; probe::N],
    counts: [u64; probe::C],
    turn_ticks: u64,
    turns: u64,
    reads: u64,
    writes: u64,
    worker: [u64; 3],
    wall: u64,
}

fn mark(control: &SimControl) -> Mark {
    let (acc, cnt) = probe::snapshot();
    let (turn_ticks, turns) = probe::turns();
    Mark {
        acc,
        cnt,
        counts: probe::counts(),
        turn_ticks,
        turns,
        reads: control.accepted(crate::storage::Operation::Read) as u64,
        writes: control.accepted(crate::storage::Operation::Write) as u64,
        worker: probe::byte_worker_tally(),
        wall: probe::ticks(),
    }
}

struct Class {
    own: Vec<u64>,
    acc: [u64; probe::N],
    cnt: [u64; probe::N],
    sent: [u64; WIDE],
}

const WIDE: usize = 66;

impl Class {
    fn new() -> Self {
        Self {
            own: Vec::new(),
            acc: [0; probe::N],
            cnt: [0; probe::N],
            sent: [0; WIDE],
        }
    }
}

#[derive(Default)]
struct Hits {
    latency: Vec<u64>,
    own: Vec<u64>,
    first: Vec<u64>,
    first_own: Vec<u64>,
}
fn dist(head: &str, name: &str, values: &[u64]) {
    if values.is_empty() {
        println!("HD3 {head} metric={name} n=0");
        return;
    }
    let mut values = values.to_vec();
    values.sort_unstable();
    let n = values.len();
    let at = |q: usize| values[(n - 1) * q / 1000];
    let mean = values.iter().sum::<u64>() as f64 / n as f64;
    println!(
        "HD3 {head} metric={name} n={n} median={} mean={mean:.1} p10={} p90={} p99={} min={} max={}",
        at(500),
        at(100),
        at(900),
        at(990),
        values[0],
        values[n - 1],
    );
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Arm {
    Alone,
    Fill,
    Pass,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Session,
    Put(usize),
    Settle(u64),
    Idle,
    Run,
    Drain(u64),
    Change,
    Done,
}

struct Flight {
    resident: bool,
    stopped: bool,
    id: RequestId,
    from_turn: u64,
    from_own: u64,
    from_pass: u64,
    first: Option<(u64, u64)>,
    bytes: Vec<u8>,
    from_v: Option<u64>,
    first_v: Option<u64>,
    last_v: Option<u64>,
    end_v: Option<u64>,
    idle0: u64,
    busy0: [u64; G],
    max_turn: u64,
    long: u64,
    arrived: u64,
    rec0: [u64; R],
}

const R: usize = 10;
const R_NAMES: [&str; R] = [
    "frames_sent",
    "datagrams_received",
    "submitted",
    "serve_retries",
    "hole_resends",
    "serve_duplicates",
    "serve_replays",
    "get_retries",
    "ack_retries",
    "gap_acks",
];

macro_rules! recovery {
    ($client:expr) => {{
        let counts = probe::counts();
        let report = $client.fetch_report();
        [
            counts[probe::C_SENT],
            counts[probe::C_RECV],
            counts[probe::C_SUBMITTED],
            counts[probe::C_RETRIES],
            counts[probe::C_HOLE_RESENDS],
            counts[probe::C_DUPLICATES],
            counts[probe::C_REPLAYS],
            report.get_retries,
            report.ack_retries,
            report.gap_acks,
        ]
    }};
}

fn dist10(head: &str, name: &str, values: &[u64]) {
    if values.is_empty() {
        println!("HD10 {head} metric={name} n=0");
        return;
    }
    let mut values = values.to_vec();
    values.sort_unstable();
    let n = values.len();
    let at = |q: usize| values[(n - 1) * q / 10_000];
    let mean = values.iter().sum::<u64>() as f64 / n as f64;
    println!(
        "HD10 {head} metric={name} n={n} median={} mean={mean:.1} p10={} p90={} p99={} p999={} min={} max={}",
        at(5_000),
        at(1_000),
        at(9_000),
        at(9_900),
        at(9_990),
        values[0],
        values[n - 1],
    );
}

const G: usize = 9;
const GROUP_NAMES: [&str; G] = [
    "deliver",
    "check",
    "send",
    "rx",
    "put_take",
    "put_progress",
    "flush",
    "storage",
    "other",
];

fn group_of(cat: usize) -> Option<usize> {
    match cat as u8 {
        probe::DELIVER => Some(0),
        probe::CHECK => Some(1),
        probe::SEND => Some(2),
        probe::WIRE_RX => Some(3),
        probe::PUT_RX | probe::PUT_PARSE | probe::PUT_AUTH | probe::PUT_DIGEST => Some(4),
        probe::PUT_PROGRESS => Some(5),
        probe::FLUSH => Some(6),
        probe::COMPLETE | probe::LOOKUP | probe::SUBMIT | probe::TICK => Some(7),
        probe::OUT | probe::LINK | probe::DEV | probe::HELPER | probe::LANE => None,
        28..=38 => None,
        _ => Some(8),
    }
}

const EDGES: [u64; 9] = [
    1_000, 2_000, 5_000, 10_000, 20_000, 30_000, 50_000, 75_000, 100_000,
];
const B: usize = EDGES.len() + 1;

#[derive(Clone, Copy, Default)]
struct Bucket {
    turns: u64,
    own: u64,
    groups: [u64; G],
    sent: u64,
    recv: u64,
    put: u64,
    validated: u64,
    submitted: u64,
}

struct HitRec {
    class: u8,
    slot: u8,
    lat: u64,
    first: u64,
    turns: u64,
    spin: u64,
    max_turn: u64,
    long: u64,
    busy: [u64; G],
    last: u64,
    wait: u64,
    lost: bool,
    rec: [u64; R],
}

struct Script {
    arm: Arm,
    size: usize,
    k: usize,
    warm: u64,
    hits_max: u64,
    fills_max: u64,
    turns_max: u64,
    passes: u64,
    lead: u64,
    probes: bool,
    pace_one: bool,
    residents: usize,
    objects: Vec<Vec<u8>>,
    resident: Vec<u8>,
    fill_body: Vec<u8>,
    phase: Phase,
    upload: Upload,
    fillers: usize,
    fill: [Option<(RequestId, bool, u32, u64)>; 4],
    each: usize,
    own_by_put: Vec<Vec<u64>>,
    pass_starts: Vec<u64>,
    fill_version: u64,
    fills_published: u64,
    fills_other: u64,
    fills_ended: u64,
    fill_turns: Vec<u64>,
    flights: Vec<Option<Flight>>,
    spare: Vec<Vec<u8>>,
    rounds: u64,
    run_from: u64,
    first_pass: Option<u64>,
    pass_from: u64,
    pass_lengths: Vec<u64>,
    in_pass: bool,
    seen_in_run: bool,
    quiet: u64,
    passes_done: u64,
    changes: u64,
    done: u64,
    measured: bool,
    cum_own: u64,
    cum_pass: u64,
    last: Option<Mark>,
    from: Option<(Mark, u64)>,
    span_acc: [u64; probe::N],
    span_cnt: [u64; probe::N],
    span_counts: [u64; probe::C],
    span_turns: u64,
    span_own: u64,
    span_hits: u64,
    span_reads: u64,
    span_worker: [u64; 3],
    span_wall: u64,
    byte_spans: Vec<[u32; 3]>,
    span_writes: u64,
    classes: Vec<Class>,
    hits: [Hits; 3],
    other_ends: u64,
    unsent: u64,
    peak_outstanding: usize,
    peak_validated: u64,
    note: &'static str,
    mix: usize,
    mix_hits: u64,
    sh_from: (u64, u64),
    sh_span: (u64, u64),
    sh_held: (u64, u64),
    sh_log: Vec<(u32, u64, u64, u64)>,
    batch: u64,
    slot0: Hits,
    own_by_sent: Vec<Vec<u64>>,
    recv_hist: [u64; WIDE],
    full_acc: [u64; probe::N],
    full_cnt: [u64; probe::N],
    full_turns: u64,
    client_peak: [u64; 2],
    client_hist: [[u64; 34]; 2],
    long_ns: u64,
    long_turns: u64,
    long_acc: [u64; probe::N],
    long_cnt: [u64; probe::N],
    long_counts: [u64; probe::C],
    top_own: u64,
    top_acc: [u64; probe::N],
    top_cnt: [u64; probe::N],
    top_counts: [u64; probe::C],
    client_notes: Vec<String>,
    model: bool,
    link: (u64, u64),
    device: (u64, u64),
    v_round: u64,
    v_prev: u64,
    echo: [u64; 2],
    idle_ns: u64,
    cum_idle: u64,
    idle_turns: u64,
    cum_busy: [u64; G],
    recs: Vec<HitRec>,
    buckets: [Bucket; B],
    fill_from_v: [u64; 4],
    fill_v: Vec<u64>,
    think: u64,
    fill_think: u64,
    next_at: [u64; CAP],
    fill_next_at: [u64; 4],
    rng: u64,
    span_v: u64,
    client_stats: Option<probe::ClientStats>,
    key_spread: usize,
    pmu_opened: usize,
    pmu_from: [u64; probe::PMU],
    pmu_span: [u64; probe::PMU],
    hints_from: usize,
    hints_span: usize,
    setup_rounds: u64,
    gap: u64,
    gap_mode: u64,
    stops_seen: u64,
    own_clean: Vec<u64>,
    own_stopped: Vec<u64>,
    gap_left: [u64; CAP],
    still: u64,
    gap_busy: u64,
    gap_trail: u64,
    gap_trail_turns: u64,
    gap_idle: [u64; 2048],
    rate: u64,
    clump: u64,
    arr_next: [u64; 2],
    queue: [std::collections::VecDeque<u64>; 2],
    q_hist: [u64; 130],
    fly_hist: [u64; 34],
    out_hist: [u64; 34],
    arrivals: u64,
    idle_from: u64,
    idle_span: u64,
    queue_left: [usize; 2],
    one_client: bool,
    work_turns: u64,
    work_own: u64,
    work_acc: [u64; probe::N],
    work_cnt: [u64; probe::N],
    quiet_turns: u64,
    quiet_own: u64,
    quiet_long: u64,
    quiet_long_ns: u64,
}
impl Script {
    fn new(arm: Arm) -> Self {
        let probes = env("HB_PROBE", 1) != 0;
        probe::set_mask(env("HB_MASK", u64::MAX));
        if probes {
            probe::set_on(true);
            let before = probe::snapshot();
            for _ in 0..1_000_000 {
                let _p = probe::scope(probe::LINK);
            }
            let after = probe::snapshot();
            probe::set_on(false);
            let link = probe::LINK as usize;
            let ticks = (after.0[link] - before.0[link]) + (after.0[0] - before.0[0]);
            let intervals = (after.1[link] - before.1[link]) + (after.1[0] - before.1[0]);
            println!(
                "HD3 metric=calib ticks={ticks} intervals={intervals} per_interval={:.2}",
                ticks as f64 / intervals.max(1) as f64
            );
        }
        let size = env("HB_SIZE", 1_000) as usize;
        let k = env("HB_K", 1) as usize;
        let fillers = env("HB_FILLERS", u64::from(arm == Arm::Fill)) as usize;
        probe::set_switches(
            env("HB_BURST", 0) as u32,
            env("HB_VALIDATE", 0) as usize,
            env("HB_BATCH", 0) as u32,
        );
        probe::set_rx_batch(env("HB_RX_BATCH", 0) as usize);
        probe::set_fetch_window(env("HB_FETCH_WINDOW", 0) as u32);
        probe::set_tail_grant(env("HB_TAIL_GRANT", 0) != 0);
        probe::set_prompt_app(env("HB_PROMPT", 1) != 0);
        probe::set_fine_client(env("HB_FINE_CLIENT", 0) != 0);
        probe::set_wire_ps(env("HB_WIRE_PS", 0));
        probe::set_put(
            env("HB_PUT_WINDOW", 0) as u32,
            env("HB_PUT_COPY", 0) as usize,
        );
        probe::set_no_resend_digest(env("HB_NO_RESEND_DIGEST", 0) != 0);
        probe::set_client(
            env("HB_SOURCES", 0) as u32,
            env("HB_CLIENT_BATCH", 0) as u32,
        );
        probe::set_mid_round(env("HB_MID_ROUND", 0) != 0);
        probe::set_client_timed(env("HB_CLIENT_TIMED", 0) != 0);
        probe::set_boxes(env("HB_BOXES", 0) as u32);
        probe::set_client_ring(env("HB_CLIENT_RING", 0) as usize);
        probe::set_client_cold(env("HB_COLD", 0) != 0);
        probe::set_device_cold(env("HB_DEV_COLD", 0) != 0);
        probe::set_ahead_lines(
            env("HB_AHEAD_NEXT", 0) as usize,
            env("HB_AHEAD_PAIR", 0) as usize,
        );
        assert!((1..=slots()).contains(&k) && fillers <= 2);
        let each = env("HB_FILLS_EACH", 1) as usize;
        assert!((1..=2).contains(&each));
        assert!(
            k <= slots() - fillers * each,
            "a fill takes a request slot of its client"
        );
        probe::set_put_caps(
            env("HB_PUTS", 0) as u32,
            env("HB_PEER_PUTS", 0) as u32,
            env("HB_SESSION_WINDOW", 0) as u32,
        );
        let model = env("HB_MODEL", 0) != 0;
        probe::set_wide(
            env("HB_LINK_CAP", if model { 1_024 } else { 0 }) as usize,
            env("HB_REQUESTS", 0) as u32,
            env("HB_SESSION_SLOTS", 0) as u32,
        );
        let mix = env("HB_MIX_SIZE", 0) as usize;
        probe::set_hints(
            env("HB_HINTS_OFF", 0) != 0,
            env("HB_SLOT_HINTS_OFF", 0) != 0,
            env("HB_EXTRA_HINTS", 0) as u32,
        );
        probe::set_linux_platform(env("HB_LINUX", 0) != 0);
        probe::set_spin_wide(env("HB_GAP_MODE", 0) == 3);
        let spread = env("HB_SPREAD", 0) as usize;
        let mut objects: Vec<Vec<u8>> = (0..slots())
            .map(|slot| body(size.saturating_sub(slot * spread).max(1), slot))
            .collect();
        if mix > 0 {
            objects[0] = body(mix, 0);
        }
        Self {
            arm,
            size,
            k,
            warm: env("HB_WARM", 200),
            hits_max: env("HB_HITS", 2_000),
            fills_max: env("HB_FILLS", 400),
            turns_max: env("HB_TURNS", if model { 200_000_000 } else { 40_000 }),
            passes: env("HB_PASSES", 2),
            lead: env("HB_LEAD", 8_000),
            probes,
            pace_one: env("HB_PACE_ONE", 0) != 0,
            residents: env("HB_RESIDENTS", 400) as usize,
            objects,
            resident: body(1_000, 99),
            fill_body: body(env("HB_FILL_SIZE", 253_888) as usize, 77),
            phase: Phase::Session,
            upload: None,
            fillers,
            fill: [None, None, None, None],
            each,
            own_by_put: (0..10).map(|_| Vec::new()).collect(),
            pass_starts: Vec::new(),
            fill_version: 1,
            fills_published: 0,
            fills_other: 0,
            fills_ended: 0,
            fill_turns: Vec::new(),
            flights: (0..slots()).map(|_| None).collect(),
            spare: (0..slots()).map(|_| Vec::with_capacity(253_952)).collect(),
            rounds: 0,
            run_from: 0,
            first_pass: None,
            pass_from: 0,
            pass_lengths: Vec::new(),
            in_pass: false,
            seen_in_run: false,
            quiet: 0,
            passes_done: 0,
            changes: 0,
            done: 0,
            measured: false,
            cum_own: 0,
            cum_pass: 0,
            last: None,
            from: None,
            span_acc: [0; probe::N],
            span_cnt: [0; probe::N],
            span_counts: [0; probe::C],
            span_turns: 0,
            span_own: 0,
            span_hits: 0,
            span_reads: 0,
            span_worker: [0; 3],
            span_wall: 0,
            byte_spans: Vec::new(),
            span_writes: 0,
            classes: (0..CLASSES).map(|_| Class::new()).collect(),
            hits: [Hits::default(), Hits::default(), Hits::default()],
            other_ends: 0,
            unsent: 0,
            peak_outstanding: 0,
            peak_validated: 0,
            note: "",
            mix,
            mix_hits: env("HB_MIX_HITS", 0),
            sh_from: (0, 0),
            sh_span: (0, 0),
            sh_held: (0, 0),
            sh_log: Vec::new(),
            batch: u64::from(probe::batch_or(8)),
            slot0: Hits::default(),
            own_by_sent: (0..WIDE).map(|_| Vec::new()).collect(),
            recv_hist: [0; WIDE],
            full_acc: [0; probe::N],
            full_cnt: [0; probe::N],
            full_turns: 0,
            client_peak: [0; 2],
            client_hist: [[0; 34]; 2],
            long_ns: env("HB_LONG_NS", 30_000),
            long_turns: 0,
            long_acc: [0; probe::N],
            long_cnt: [0; probe::N],
            long_counts: [0; probe::C],
            top_own: 0,
            top_acc: [0; probe::N],
            top_cnt: [0; probe::N],
            top_counts: [0; probe::C],
            client_notes: Vec::new(),
            model,
            link: (env("HB_LINK_NS", 50_000), env("HB_LINK_JIT", 10_000)),
            device: (env("HB_DEV_NS", 100_000), env("HB_DEV_JIT", 20_000)),
            v_round: 0,
            v_prev: 0,
            echo: [0; 2],
            idle_ns: env("HB_IDLE_NS", 1_000),
            cum_idle: 0,
            idle_turns: 0,
            cum_busy: [0; G],
            recs: Vec::new(),
            buckets: [Bucket::default(); B],
            fill_from_v: [0; 4],
            fill_v: Vec::new(),
            think: env("HB_THINK_NS", 0),
            fill_think: env("HB_FILL_THINK_NS", 0),
            next_at: [0; CAP],
            fill_next_at: [0; 4],
            rng: 0x2545_F491_4F6C_DD1D ^ env("HB_SEED", 1),
            span_v: 0,
            client_stats: None,
            key_spread: env("HB_KEY_SPREAD", 0) as usize,
            pmu_opened: probe::pmu_open(env("HB_PMU", 63)),
            pmu_from: [0; probe::PMU],
            pmu_span: [0; probe::PMU],
            hints_from: 0,
            hints_span: 0,
            setup_rounds: 0,
            gap: env("HB_GAP", 0),
            gap_mode: env("HB_GAP_MODE", 0),
            stops_seen: 0,
            own_clean: Vec::new(),
            own_stopped: Vec::new(),
            gap_left: [0; CAP],
            still: 0,
            gap_busy: 0,
            gap_trail: 0,
            gap_trail_turns: 0,
            gap_idle: [0; 2048],
            rate: env("HB_RATE", 0),
            clump: env("HB_CLUMP", 1).max(1),
            arr_next: [0; 2],
            queue: [
                std::collections::VecDeque::new(),
                std::collections::VecDeque::new(),
            ],
            q_hist: [0; 130],
            fly_hist: [0; 34],
            out_hist: [0; 34],
            arrivals: 0,
            idle_from: 0,
            idle_span: 0,
            queue_left: [0; 2],
            one_client: env("HB_ONE_CLIENT", 0) != 0,
            work_turns: 0,
            work_own: 0,
            work_acc: [0; probe::N],
            work_cnt: [0; probe::N],
            quiet_turns: 0,
            quiet_own: 0,
            quiet_long: 0,
            quiet_long_ns: 0,
        }
    }

    fn head(&self) -> String {
        format!(
            "arm={:?} size={} k={} batch={} mix={} spread={}",
            self.arm, self.size, self.k, self.batch, self.mix, self.key_spread
        )
    }

    fn describe(&self, plan: &Plan) {
        let volume = plan.storage.volume();
        println!(
            "HD3 {} metric=config depth={} queue={} read_ops={} read_commands={} read_ahead={} warm={} hits_max={} fills_max={} turns_max={} passes={} lead={} probes={} pace_one={} residents={} fill_bytes={} duties={}",
            self.head(),
            plan.depth(),
            plan.spdk().queue_depth,
            volume.read_ops,
            volume.read_commands,
            volume.read_ahead,
            self.warm,
            self.hits_max,
            self.fills_max,
            self.turns_max,
            self.passes,
            self.lead,
            self.probes,
            self.pace_one,
            self.residents,
            self.fill_body.len(),
            probe::with_duties(),
        );
    }
}
impl Script {
    fn account(&mut self, here: &Mark, stage: u8) -> u64 {
        let Some(prev) = self.last else {
            return 0;
        };
        let turn = here.turn_ticks - prev.turn_ticks;
        let mut out = 0;
        for cat in [probe::LINK, probe::DEV, probe::HELPER, probe::LANE] {
            out += here.acc[cat as usize] - prev.acc[cat as usize];
        }
        let own = turn.saturating_sub(out);
        self.cum_own += own;
        if stage != 0 {
            self.cum_pass += 1;
        }
        let sent = here.counts[probe::C_SENT] - prev.counts[probe::C_SENT];
        let recv = here.counts[probe::C_RECV] - prev.counts[probe::C_RECV];
        let idle = sent == 0 && recv == 0 && own < self.idle_ns;
        if idle {
            self.cum_idle += own;
        } else {
            for at in 0..probe::N {
                if let Some(group) = group_of(at) {
                    self.cum_busy[group] += here.acc[at] - prev.acc[at];
                }
            }
        }
        if !self.measured {
            return own;
        }
        {
            let submitted = here.counts[probe::C_SUBMITTED] - prev.counts[probe::C_SUBMITTED];
            let validated = here.counts[probe::C_VALIDATED] - prev.counts[probe::C_VALIDATED];
            if sent == 0 && recv == 0 && submitted == 0 && validated == 0 {
                self.quiet_turns += 1;
                self.quiet_own += own;
                if own >= self.idle_ns {
                    self.quiet_long += 1;
                    self.quiet_long_ns += own;
                }
            } else {
                self.work_turns += 1;
                self.work_own += own;
                for at in 0..probe::N {
                    self.work_acc[at] += here.acc[at] - prev.acc[at];
                    self.work_cnt[at] += here.cnt[at] - prev.cnt[at];
                }
            }
        }
        {
            let at = EDGES.iter().position(|&edge| own < edge).unwrap_or(B - 1);
            let bucket = &mut self.buckets[at];
            bucket.turns += 1;
            bucket.own += own;
            for cat in 0..probe::N {
                if let Some(group) = group_of(cat) {
                    bucket.groups[group] += here.acc[cat] - prev.acc[cat];
                }
            }
            bucket.sent += sent;
            bucket.recv += recv;
            bucket.put += here.counts[probe::C_PUT_DATA] - prev.counts[probe::C_PUT_DATA];
            bucket.validated += here.counts[probe::C_VALIDATED] - prev.counts[probe::C_VALIDATED];
            bucket.submitted += here.counts[probe::C_SUBMITTED] - prev.counts[probe::C_SUBMITTED];
            if idle {
                self.idle_turns += 1;
            }
        }
        let class = &mut self.classes[class_of(stage)];
        let kept = self.gap == 0 && !(self.rate > 0 && idle);
        if kept {
            class.own.push(own);
        }
        for at in 0..probe::N {
            class.acc[at] += here.acc[at] - prev.acc[at];
            class.cnt[at] += here.cnt[at] - prev.cnt[at];
        }
        class.sent[(sent as usize).min(WIDE - 1)] += 1;
        if kept {
            self.own_by_sent[(sent as usize).min(WIDE - 1)].push(own);
        }
        self.recv_hist[(recv as usize).min(WIDE - 1)] += 1;
        if sent >= self.batch {
            self.full_turns += 1;
            for at in 0..probe::N {
                self.full_acc[at] += here.acc[at] - prev.acc[at];
                self.full_cnt[at] += here.cnt[at] - prev.cnt[at];
            }
        }
        if own >= self.long_ns {
            self.long_turns += 1;
            for at in 0..probe::N {
                self.long_acc[at] += here.acc[at] - prev.acc[at];
                self.long_cnt[at] += here.cnt[at] - prev.cnt[at];
            }
            for at in 0..probe::C {
                self.long_counts[at] += here.counts[at] - prev.counts[at];
            }
        }
        if own > self.top_own {
            self.top_own = own;
            for at in 0..probe::N {
                self.top_acc[at] = here.acc[at] - prev.acc[at];
                self.top_cnt[at] = here.cnt[at] - prev.cnt[at];
            }
            for at in 0..probe::C {
                self.top_counts[at] = here.counts[at] - prev.counts[at];
            }
        }
        let taken = here.counts[probe::C_PUT_DATA] - prev.counts[probe::C_PUT_DATA];
        if kept {
            self.own_by_put[(taken as usize).min(9)].push(own);
        }
        own
    }

    fn track(&mut self, stage: u8) {
        if stage != 0 {
            if !self.in_pass {
                self.in_pass = true;
                self.pass_from = self.rounds;
                self.pass_starts.push(self.rounds);
                if self.first_pass.is_none() {
                    self.first_pass = Some(self.rounds);
                }
            }
            self.quiet = 0;
            if self.phase == Phase::Run {
                self.seen_in_run = true;
            }
        } else {
            if self.in_pass {
                self.in_pass = false;
                self.pass_lengths.push(self.rounds - self.pass_from);
            }
            self.quiet += 1;
        }
    }

    fn start_run(&mut self) {
        probe::set_slow_clock(env("HB_SLOW_RUN", 0));
        self.run_from = self.rounds;
        self.done = 0;
        self.seen_in_run = false;
        self.phase = Phase::Run;
        if self.model {
            probe::clear_submits();
            probe::set_model(true, self.link, self.device);
            probe::set_loss(
                env("HB_LOSS_PPM", 0),
                env("HB_SEED", 1),
                env("HB_DROP_KIND", 0) as u8,
                env("HB_DROP_INDEX", u64::MAX),
                env("HB_DROP_NTH", 0),
                env("HB_DROP_EVERY", 10),
            );
        }
    }

    fn end_span(&mut self) {
        if let Some((from, own)) = self.from.take() {
            let pmu = probe::pmu_read();
            #[allow(clippy::needless_range_loop)]
            for at in 0..probe::PMU {
                self.pmu_span[at] = pmu[at].saturating_sub(self.pmu_from[at]);
            }
            self.hints_span =
                crate::storage::prefetch::READ_HINTS.with(std::cell::Cell::get) - self.hints_from;
            let to = self.last.expect("a mark");
            for at in 0..probe::N {
                self.span_acc[at] += to.acc[at] - from.acc[at];
                self.span_cnt[at] += to.cnt[at] - from.cnt[at];
            }
            for at in 0..probe::C {
                self.span_counts[at] += to.counts[at] - from.counts[at];
            }
            self.span_turns += to.turns - from.turns;
            self.span_own += self.cum_own - own;
            self.span_reads += to.reads - from.reads;
            for at in 0..3 {
                self.span_worker[at] += to.worker[at] - from.worker[at];
            }
            self.span_wall += to.wall - from.wall;
            self.byte_spans = probe::take_byte_spans();
            self.span_writes += to.writes - from.writes;
            self.peak_validated = self.peak_validated.max(probe::take_peak_validated());
            self.span_v = self.v_round - self.span_v;
            self.idle_span = self.cum_idle - self.idle_from;
            self.queue_left = [self.queue[0].len(), self.queue[1].len()];
            self.client_stats = Some(probe::client_stats());
            let (bytes, frames) = probe::sh_totals();
            self.sh_span = (bytes - self.sh_from.0, frames - self.sh_from.1);
            self.sh_held = probe::sh_held();
            self.sh_log = probe::sh_log();
        }
        self.measured = false;
    }

    fn after_drain(&mut self) -> Phase {
        if self.arm != Arm::Pass {
            return Phase::Done;
        }
        if !self.seen_in_run {
            return Phase::Done;
        }
        self.passes_done += 1;
        if self.passes_done < self.passes {
            Phase::Change
        } else {
            Phase::Done
        }
    }
}
impl Script {
    fn step(&mut self, round: &mut Round<'_, '_>, volume: &Volume) {
        if round.mid {
            self.mid_round(round);
            return;
        }
        self.rounds += 1;
        let here = mark(round.control);
        let stage = probe::pass();
        let own = self.account(&here, stage);
        if self.measured && self.gap > 0 {
            if self.flights.iter().any(Option::is_some) {
                self.still = 0;
                self.gap_busy += own;
            } else {
                self.still += 1;
                if self.still <= TRAIL {
                    self.gap_trail += own;
                    self.gap_trail_turns += 1;
                } else {
                    self.gap_idle[(own as usize).min(2047)] += 1;
                }
            }
        }
        for flight in self.flights.iter_mut().flatten() {
            flight.max_turn = flight.max_turn.max(own);
            flight.long += u64::from(own >= 10_000);
        }
        if self.model {
            self.v_prev = self.v_round;
            self.v_round = probe::vclock();
            for peer in 0..2 {
                let echo = probe::take_client_echo(peer);
                self.echo[peer] = if echo != 0 { echo } else { self.v_prev };
            }
        }
        self.track(stage);
        self.last = Some(here);
        let now = round.now;
        match self.phase {
            Phase::Session => {
                let active =
                    (round.clients.iter()).all(|client| client.state() == SessionState::Active);
                if active && (opened(volume) || !probe::with_duties()) {
                    probe::set_slow_clock(env("HB_SLOW", 0));
                    self.phase = Phase::Put(0);
                }
            }
            Phase::Put(at) => {
                let (key, object) = if at < slots() {
                    (object_key(at as u8 + 1), self.objects[at].as_slice())
                } else {
                    (wide_key(2_000 + at as u64), self.resident.as_slice())
                };
                let client = &mut round.clients[0];
                let (outcome, _) =
                    put_for(client, &mut self.upload, (key, 0), (object, ttl()), now);
                if let Some(outcome) = outcome {
                    assert_eq!(outcome, UploadOutcome::Published, "object {at}");
                    self.phase = if at + 1 == slots() + self.residents {
                        Phase::Settle(0)
                    } else {
                        Phase::Put(at + 1)
                    };
                }
            }
            Phase::Settle(spent) => {
                if spent < 1_000 {
                    self.phase = Phase::Settle(spent + 1);
                } else {
                    if self.probes {
                        probe::set_on(true);
                    }
                    println!(
                        "HD3 {} metric=setup rounds={} first_pass={:?} pass_starts={:?} pass_lengths={:?}",
                        self.head(),
                        self.rounds,
                        self.first_pass,
                        self.pass_starts,
                        self.pass_lengths
                    );
                    if self.arm != Arm::Pass {
                        self.start_run();
                    } else if self.first_pass.is_some() {
                        self.phase = Phase::Idle;
                    } else {
                        self.note = "no pass at the open";
                        self.phase = Phase::Done;
                    }
                }
            }
            Phase::Idle => {
                if self.rounds + self.lead >= self.pass_from + CEILING {
                    self.start_run();
                }
            }
            Phase::Run => {
                self.run(round);
                let idle_now =
                    self.gap > 0 && self.flights.iter().all(Option::is_none) && self.still >= TRAIL;
                probe::set_rig_idle(self.gap_mode == 1 && idle_now);
                if self.gap_mode >= 2 && idle_now && self.still == TRAIL {
                    probe::set_spin(self.gap * 180);
                }
            }
            Phase::Drain(rest) => {
                self.flights_round(round, false);
                for filler in 0..self.fillers * self.each {
                    self.fill_round(round, filler, false);
                }
                if self.flights.iter().all(Option::is_none) && self.fill.iter().all(Option::is_none)
                {
                    self.phase = if rest < 20 {
                        Phase::Drain(rest + 1)
                    } else {
                        self.after_drain()
                    };
                }
            }
            Phase::Change => {
                let key = wide_key(5_000 + self.changes);
                let client = &mut round.clients[0];
                let object = (self.resident.as_slice(), ttl());
                let (outcome, _) = put_for(client, &mut self.upload, (key, 0), object, now);
                if let Some(outcome) = outcome {
                    assert_eq!(outcome, UploadOutcome::Published, "the change");
                    self.changes += 1;
                    self.phase = Phase::Idle;
                }
            }
            Phase::Done => round.stop.store(true, Ordering::Relaxed),
        }
    }

    fn run(&mut self, round: &mut Round<'_, '_>) {
        self.flights_round(round, true);
        for filler in 0..self.fillers * self.each {
            self.fill_round(round, filler, true);
        }
        let spent = self.rounds - self.run_from;
        let ended = match self.arm {
            Arm::Alone | Arm::Fill => {
                self.span_hits >= self.hits_max
                    || (self.mix_hits > 0 && self.slot0.latency.len() as u64 >= self.mix_hits)
                    || self.fill_version > self.fills_max
                    || spent >= self.turns_max
            }
            Arm::Pass => {
                (self.seen_in_run && !self.in_pass && self.quiet >= 300)
                    || spent >= self.lead + 4_000
            }
        };
        if ended {
            if self.arm == Arm::Pass && !self.seen_in_run {
                self.note = "no pass in the run";
            }
            self.end_span();
            self.client_notes = (round.clients.iter())
                .map(|client| {
                    let report = client.fetch_report();
                    format!(
                        "get_retries={} ack_retries={} gap_acks={} reordered={} dropped={} data_pressure={}",
                        report.get_retries,
                        report.ack_retries,
                        report.gap_acks,
                        report.reordered,
                        report.dropped,
                        report.data_pressure,
                    )
                })
                .collect();
            self.phase = Phase::Drain(0);
        }
    }
}
impl Script {
    fn mid_round(&mut self, round: &mut Round<'_, '_>) {
        let timed = self.model && probe::client_timed();
        for slot in 0..slots() {
            let Some(flight) = self.flights[slot].as_mut() else {
                continue;
            };
            let of = client_of(slot, self.fillers, self.each);
            if round.peer != usize::MAX && of != round.peer {
                continue;
            }
            if flight.from_v.is_none() {
                flight.from_v = Some(probe::client_stamp(of));
            }
            collect(&mut round.clients[of], flight.id, &mut flight.bytes);
            let echo = probe::peek_client_echo(of);
            let at = if timed {
                probe::client_now()
            } else if echo != 0 {
                echo
            } else {
                self.v_round
            };
            if flight.first_v.is_none() && !flight.bytes.is_empty() {
                flight.first_v = Some(at);
            }
            if flight.last_v.is_none() && flight.bytes.len() >= self.objects[slot].len() {
                flight.last_v = Some(at);
            }
            if flight.end_v.is_none() && round.clients[of].outcome(flight.id).is_some() {
                flight.end_v = Some(at);
            }
        }
        for filler in 0..self.fillers * self.each {
            let Some((id, true, supplied, from)) = self.fill[filler] else {
                continue;
            };
            if round.peer != usize::MAX && filler % self.fillers.max(1) != round.peer {
                continue;
            }
            let client = &mut round.clients[filler % self.fillers.max(1)];
            if client.put_outcome(id).is_some() {
                continue;
            }
            let mut supplied = supplied;
            while let Some(piece) = self
                .fill_body
                .chunks(FRAGMENT_LEN as usize)
                .nth(supplied as usize)
            {
                if client.supply(id, supplied, piece).is_err() {
                    break;
                }
                supplied += 1;
            }
            self.fill[filler] = Some((id, true, supplied, from));
        }
    }

    fn fill_round(&mut self, round: &mut Round<'_, '_>, filler: usize, starting: bool) {
        let now = round.now;
        let turns = self.last.expect("a mark").turns;
        let client = &mut round.clients[filler % self.fillers.max(1)];
        match self.fill[filler] {
            None => {
                if !starting {
                    return;
                }
                if self.model && self.v_round < self.fill_next_at[filler] {
                    return;
                }
                let key = wide_key(1_000 + 10 * filler as u64 + self.fill_version % 4);
                if let Ok(id) = client.put(key, CacheVersion(self.fill_version), now, 2_000_000) {
                    self.fill[filler] = Some((id, false, 0, turns));
                    self.fill_from_v[filler] = self.v_round;
                    self.fill_version += 1;
                }
            }
            Some((id, prepared, supplied, from)) => {
                if let Some(outcome) = client.put_outcome(id) {
                    assert!(client.retire(id), "an ended upload retires");
                    self.fill[filler] = None;
                    if self.fill_think > 0 {
                        self.fill_next_at[filler] =
                            self.v_round + pause(&mut self.rng, self.fill_think);
                    }
                    self.fills_ended += 1;
                    if outcome == UploadOutcome::Published {
                        self.fills_published += 1;
                    } else {
                        if self.fills_other < 5 {
                            println!(
                                "HD3 {} fill_end={outcome:?} round={}",
                                self.head(),
                                self.rounds
                            );
                        }
                        self.fills_other += 1;
                    }
                    if self.measured {
                        self.fill_turns.push(turns - from);
                        if self.model {
                            let end = self.echo[filler % self.fillers.max(1)];
                            self.fill_v
                                .push(end.saturating_sub(self.fill_from_v[filler]));
                        }
                    }
                } else if !prepared {
                    let prepared = client.prepare(id, 0, self.fill_body.len() as u32, ttl());
                    assert!(matches!(prepared, Ok(()) | Err(PrepareRefused::Phase)));
                    self.fill[filler] = Some((id, prepared.is_ok(), 0, from));
                } else {
                    let mut supplied = supplied;
                    let fragment = FRAGMENT_LEN as usize;
                    while let Some(piece) = self.fill_body.chunks(fragment).nth(supplied as usize) {
                        if client.supply(id, supplied, piece).is_err() {
                            break;
                        }
                        supplied += 1;
                        if self.pace_one {
                            break;
                        }
                    }
                    self.fill[filler] = Some((id, true, supplied, from));
                }
            }
        }
    }

    fn flights_round(&mut self, round: &mut Round<'_, '_>, sending: bool) {
        let (now, control) = (round.now, round.control);
        let here = self.last.expect("a mark");
        if self.measured {
            self.peak_outstanding = self.peak_outstanding.max(control.outstanding());
        }
        let mut got = [0_u64; 2];
        for slot in 0..slots() {
            let id = {
                let Some(flight) = self.flights[slot].as_mut() else {
                    continue;
                };
                let before = flight.bytes.len();
                let of = client_of(slot, self.fillers, self.each);
                if self.model && flight.from_v.is_none() {
                    flight.from_v = Some(probe::client_stamp(of));
                }
                collect(&mut round.clients[of], flight.id, &mut flight.bytes);
                got[of] += ((flight.bytes.len() - before) as u64).div_ceil(u64::from(FRAGMENT_LEN));
                if flight.first.is_none() && !flight.bytes.is_empty() {
                    flight.first = Some((
                        here.turns - flight.from_turn,
                        self.cum_own - flight.from_own,
                    ));
                    flight.first_v = Some(self.echo[of]);
                }
                if flight.last_v.is_none() && flight.bytes.len() >= self.objects[slot].len() {
                    flight.last_v = Some(self.echo[of]);
                }
                flight.id
            };
            let client = &mut round.clients[client_of(slot, self.fillers, self.each)];
            let Some(outcome) = client.outcome(id) else {
                continue;
            };
            assert!(client.retire(id));
            let rec_now = recovery!(client);
            let lost = probe::take_lost(client_of(slot, self.fillers, self.each), id.wire());
            self.gap_left[slot] = if self.gap_mode >= 2 {
                self.gap.min(TRAIL + 6)
            } else {
                self.gap
            };
            let flight = self.flights[slot].take().expect("a flight");
            if outcome == Fetched::Complete {
                if flight.resident {
                    assert!(
                        flight.bytes == self.resident,
                        "slot {slot} differs from the resident"
                    );
                } else {
                    assert!(flight.bytes == self.objects[slot], "slot {slot} differs");
                }
            } else {
                if self.other_ends < 5 {
                    println!(
                        "HD3 {} other_end={outcome:?} round={}",
                        self.head(),
                        self.rounds
                    );
                }
                self.other_ends += 1;
            }
            if self.measured {
                let turns = here.turns - flight.from_turn;
                let passed = self.cum_pass - flight.from_pass;
                let class = if passed == 0 {
                    0
                } else if passed >= turns {
                    1
                } else {
                    2
                };
                let (first, first_own) = flight
                    .first
                    .unwrap_or((turns, self.cum_own - flight.from_own));
                let hits = if self.mix > 0 && slot == 0 {
                    &mut self.slot0
                } else {
                    &mut self.hits[class]
                };
                hits.latency.push(turns);
                hits.own.push(self.cum_own - flight.from_own);
                if self.gap_mode == 2 && self.gap > 0 {
                    let own = self.cum_own - flight.from_own;
                    if flight.stopped {
                        self.own_stopped.push(own);
                    } else {
                        self.own_clean.push(own);
                    }
                }
                hits.first.push(first);
                hits.first_own.push(first_own);
                self.span_hits += 1;
                if self.model {
                    let end = flight
                        .end_v
                        .unwrap_or(self.echo[client_of(slot, self.fillers, self.each)]);
                    let from = flight.from_v.unwrap_or(self.v_prev);
                    let mut busy = [0; G];
                    #[allow(clippy::needless_range_loop)]
                    for group in 0..G {
                        busy[group] = self.cum_busy[group] - flight.busy0[group];
                    }
                    self.recs.push(HitRec {
                        class: u8::from(self.mix > 0 && slot == 0),
                        slot: slot as u8,
                        lat: end.saturating_sub(from),
                        first: flight.first_v.unwrap_or(end).saturating_sub(from),
                        turns,
                        spin: self.cum_idle - flight.idle0,
                        max_turn: flight.max_turn,
                        long: flight.long,
                        busy,
                        last: flight.last_v.unwrap_or(end).saturating_sub(from),
                        wait: from.saturating_sub(flight.arrived),
                        lost,
                        rec: std::array::from_fn(|at| rec_now[at] - flight.rec0[at]),
                    });
                }
            } else if sending {
                self.done += 1;
            }
            let mut bytes = flight.bytes;
            bytes.clear();
            self.spare.push(bytes);
            if self.think > 0 {
                self.next_at[slot] = self.v_round + pause(&mut self.rng, self.think);
            }
        }
        if self.measured {
            #[allow(clippy::needless_range_loop)]
            for of in 0..2 {
                self.client_peak[of] = self.client_peak[of].max(got[of]);
                self.client_hist[of][(got[of] as usize).min(33)] += 1;
            }
        }
        if !sending {
            return;
        }
        if !self.measured && self.done >= self.warm {
            self.measured = true;
            self.from = Some((here, self.cum_own));
            drop(probe::take_byte_spans());
            self.pmu_from = probe::pmu_read();
            self.hints_from = crate::storage::prefetch::READ_HINTS.with(std::cell::Cell::get);
            probe::client_clear();
            probe::sh_clear();
            self.sh_from = probe::sh_totals();
            self.span_v = self.v_round;
            self.idle_from = self.cum_idle;
            let _ = probe::take_peak_validated();
        }
        if self.rate > 0 && self.model {
            let mean = (if self.one_client {
                1_000_000_000
            } else {
                2_000_000_000
            }) * self.clump
                / self.rate;
            for of in 0..2 {
                if self.one_client && of == 0 {
                    continue;
                }
                if self.arr_next[of] == 0 {
                    self.arr_next[of] = self.v_round + pause(&mut self.rng, mean);
                }
                while self.arr_next[of] <= self.v_round {
                    for _ in 0..self.clump {
                        if self.measured {
                            let flying = self
                                .flights
                                .iter()
                                .filter(|flight| flight.is_some())
                                .count();
                            self.q_hist[self.queue[of].len().min(129)] += 1;
                            self.fly_hist[flying.min(33)] += 1;
                            self.out_hist[control.outstanding().min(33)] += 1;
                            self.arrivals += 1;
                        }
                        self.queue[of].push_back(self.arr_next[of]);
                    }
                    self.arr_next[of] += pause(&mut self.rng, mean).max(1);
                }
            }
        }
        for slot in 0..self.k {
            if self.flights[slot].is_some() {
                continue;
            }
            if self.gap_left[slot] > 0 {
                self.gap_left[slot] -= 1;
                continue;
            }
            if self.model && self.v_round < self.next_at[slot] {
                continue;
            }
            let stops_now = probe::spin_stops().0;
            let stopped = stops_now != self.stops_seen;
            self.stops_seen = stops_now;
            let (key, resident) = if self.key_spread == 0 {
                (object_key(slot as u8 + 1), false)
            } else {
                let at = if self.key_spread <= slots() {
                    slot % self.key_spread
                } else {
                    (draw(&mut self.rng) % self.key_spread as u64) as usize
                };
                (wide_key(2_000 + (slots() + at) as u64), true)
            };
            let of = client_of(slot, self.fillers, self.each);
            let arrived = if self.rate > 0 {
                match self.queue[of].pop_front() {
                    Some(at) => at,
                    None => continue,
                }
            } else {
                self.v_round
            };
            let rec0 = recovery!(round.clients[of]);
            let client = &mut round.clients[of];
            match client.get(key, 0, 1 << 20, now, 30_000_000) {
                Ok(id) => {
                    let bytes = self.spare.pop().unwrap_or_default();
                    self.flights[slot] = Some(Flight {
                        id,
                        resident,
                        stopped,
                        arrived,
                        from_turn: here.turns,
                        from_own: self.cum_own,
                        from_pass: self.cum_pass,
                        first: None,
                        bytes,
                        from_v: (self.model && probe::client_timed()).then_some(self.v_round),
                        first_v: None,
                        last_v: None,
                        end_v: None,
                        idle0: self.cum_idle,
                        busy0: self.cum_busy,
                        max_turn: 0,
                        long: 0,
                        rec0,
                    });
                }
                Err(_) => {
                    if self.rate > 0 {
                        self.queue[of].push_front(arrived);
                    }
                    self.unsent += 1;
                }
            }
        }
    }
}
impl Script {
    fn finish(&self) {
        let head = self.head();
        if let Some(stats) = &self.client_stats {
            println!(
                "HD6 {head} metric=client timed={} hits={} windows={:?} ns={:?} max={:?} by_n={:?} by_ns={:?} peaks={:?} waits={:?} idle={:?}",
                u8::from(probe::client_timed()),
                self.span_hits,
                stats.windows,
                stats.ns,
                stats.max,
                stats.by_n,
                stats.by_ns,
                stats.peaks,
                stats.waits,
                stats.idle,
            );
            for at in 0..probe::PIECES {
                println!(
                    "HD6 {head} metric=client_piece_{} ns={} intervals={} per_hit={:.1}",
                    probe::NAMES[28 + at],
                    stats.piece_ns[at],
                    stats.piece_n[at],
                    stats.piece_ns[at] as f64 / self.span_hits.max(1) as f64,
                );
            }
        }
        println!(
            "HD5 {head} metric=model on={} link={:?} device={:?} idle_ns={} span_v={} idle_turns={} hits={} fills={} think={} fill_think={} tail_acks={}",
            self.model,
            self.link,
            self.device,
            self.idle_ns,
            self.span_v,
            self.idle_turns,
            self.recs.len(),
            self.fill_v.len(),
            self.think,
            self.fill_think,
            probe::tail_acks(),
        );
        println!(
            "HD7 {head} metric=shaped rate={} staged_bytes={} staged_frames={} span_v={} held_polls={} held_poll_frames={} held_burst={} short_max={}",
            probe::shape_rate(),
            self.sh_span.0,
            self.sh_span.1,
            self.span_v,
            self.sh_held.0,
            self.sh_held.1,
            probe::held_burst(),
            probe::short_max(),
        );
        let mut counts: Vec<u32> = self.sh_log.iter().map(|entry| entry.0).collect();
        counts.sort_unstable();
        counts.dedup();
        for count in counts {
            let of = |pick: fn(&(u32, u64, u64, u64)) -> u64| -> Vec<u64> {
                (self.sh_log.iter())
                    .filter(|entry| entry.0 == count)
                    .map(pick)
                    .collect()
            };
            dist(
                &format!("{head} fragments={count}"),
                "ahead_bytes",
                &of(|entry| entry.1),
            );
            dist(
                &format!("{head} fragments={count}"),
                "ahead_frames",
                &of(|entry| entry.2),
            );
            dist(
                &format!("{head} fragments={count}"),
                "own_frames",
                &of(|entry| entry.3),
            );
        }
        for (at, bucket) in self.buckets.iter().enumerate() {
            let groups: Vec<String> = bucket.groups.iter().map(u64::to_string).collect();
            println!(
                "HDT {head} b={at} lo={} turns={} own={} sent={} recv={} put={} validated={} submitted={} groups={}",
                if at == 0 { 0 } else { EDGES[at - 1] },
                bucket.turns,
                bucket.own,
                bucket.sent,
                bucket.recv,
                bucket.put,
                bucket.validated,
                bucket.submitted,
                groups.join(","),
            );
        }
        println!("HDG {head} groups={}", GROUP_NAMES.join(","));
        for rec in &self.recs {
            let groups: Vec<String> = rec.busy.iter().map(u64::to_string).collect();
            let recovered: Vec<String> = rec.rec.iter().map(u64::to_string).collect();
            println!(
                "HDH {} {} {} {} {} {} {} {} {} {} {} {} {}",
                rec.class,
                rec.slot,
                rec.lat,
                rec.first,
                rec.turns,
                rec.spin,
                rec.max_turn,
                rec.long,
                groups.join(" "),
                rec.last,
                rec.wait,
                u8::from(rec.lost),
                recovered.join(","),
            );
        }
        if self.model {
            for (name, pick) in [("clean", false), ("lost", true)] {
                let of = |field: fn(&HitRec) -> u64| -> Vec<u64> {
                    (self.recs.iter())
                        .filter(|rec| rec.lost == pick)
                        .map(field)
                        .collect()
                };
                dist10(&head, &format!("lat_{name}"), &of(|rec| rec.lat));
                dist10(&head, &format!("last_{name}"), &of(|rec| rec.last));
                dist10(&head, &format!("first_{name}"), &of(|rec| rec.first));
                dist10(
                    &head,
                    &format!("busy_{name}"),
                    &of(|rec| rec.lat.saturating_sub(rec.spin)),
                );
                dist10(&head, &format!("turns_{name}"), &of(|rec| rec.turns));
                let n = self.recs.iter().filter(|rec| rec.lost == pick).count();
                let means: Vec<String> = (0..R)
                    .map(|at| {
                        let sum: u64 = (self.recs.iter())
                            .filter(|rec| rec.lost == pick)
                            .map(|rec| rec.rec[at])
                            .sum();
                        format!("{}={:.3}", R_NAMES[at], sum as f64 / n.max(1) as f64)
                    })
                    .collect();
                println!(
                    "HD10 {head} metric=recovery_{name} n={n} {}",
                    means.join(" ")
                );
            }
            let all: Vec<u64> = self.recs.iter().map(|rec| rec.lat).collect();
            dist10(&head, "lat_all", &all);
            let sojourn: Vec<u64> = self.recs.iter().map(|rec| rec.wait + rec.lat).collect();
            dist10(&head, "sojourn_all", &sojourn);
            let (carried, dropped) = probe::loss_counts();
            println!(
                "HD10 {head} metric=link carried={:?} lost={:?}",
                &carried[..12],
                &dropped[..12]
            );
        }
        if self.model {
            let wait: Vec<u64> = self.recs.iter().map(|rec| rec.wait).collect();
            let sojourn: Vec<u64> = self.recs.iter().map(|rec| rec.wait + rec.lat).collect();
            dist(&head, "wait_v_ns", &wait);
            dist(&head, "sojourn_v_ns", &sojourn);
            println!(
                "HD9 {head} metric=open rate={} clump={} one_client={} arrivals={} ended={} span_v={} span_own={} idle_span={} work_turns={} work_own={} quiet_turns={} quiet_own={} quiet_long={} quiet_long_ns={} queue_left={:?} unsent={} q_hist={:?} fly_hist={:?} out_hist={:?}",
                self.rate,
                self.clump,
                u8::from(self.one_client),
                self.arrivals,
                self.recs.len(),
                self.span_v,
                self.span_own,
                self.idle_span,
                self.work_turns,
                self.work_own,
                self.quiet_turns,
                self.quiet_own,
                self.quiet_long,
                self.quiet_long_ns,
                self.queue_left,
                self.unsent,
                self.q_hist,
                self.fly_hist,
                self.out_hist,
            );
            if self.probes {
                let hits = self.recs.len().max(1) as f64;
                for cat in 1..probe::N {
                    println!(
                        "HD9 {head} metric=work_piece_{} ns_per_hit={:.1} intervals_per_hit={:.3}",
                        probe::NAMES[cat],
                        self.work_acc[cat] as f64 / hits,
                        self.work_cnt[cat] as f64 / hits,
                    );
                }
            }
        }
        for class in 0..2_u8 {
            let lat: Vec<u64> = (self.recs.iter())
                .filter(|rec| rec.class == class)
                .map(|rec| rec.lat)
                .collect();
            let first: Vec<u64> = (self.recs.iter())
                .filter(|rec| rec.class == class)
                .map(|rec| rec.first)
                .collect();
            let last: Vec<u64> = (self.recs.iter())
                .filter(|rec| rec.class == class)
                .map(|rec| rec.last)
                .collect();
            if !lat.is_empty() {
                dist(&format!("{head} hitclass={class}"), "lat_v_ns", &lat);
                dist(&format!("{head} hitclass={class}"), "first_v_ns", &first);
                dist(&format!("{head} hitclass={class}"), "last_v_ns", &last);
            }
        }
        dist(&head, "fill_v_ns", &self.fill_v);
        for (at, class) in self.classes.iter().enumerate() {
            let turns = class.own.len() as f64;
            if class.own.is_empty() {
                continue;
            }
            let head = format!("{head} class={}", CLASS_NAMES[at]);
            dist(&head, "turn_own_ns", &class.own);
            println!(
                "HD3 {head} metric=sent_in_turn turns={} hist={:?}",
                class.own.len(),
                class.sent
            );
            if !self.probes {
                continue;
            }
            for cat in 1..probe::N {
                println!(
                    "HD3 {head} metric=piece_turn_{} value={:.1} intervals={:.3}",
                    probe::NAMES[cat],
                    class.acc[cat] as f64 / turns,
                    class.cnt[cat] as f64 / turns,
                );
            }
        }
        for (at, hits) in self.hits.iter().enumerate() {
            let head = format!("{head} hits={}", HIT_CLASSES[at]);
            dist(&head, "latency_turns", &hits.latency);
            dist(&head, "flight_own_ns", &hits.own);
            dist(&head, "first_turns", &hits.first);
            dist(&head, "first_own_ns", &hits.first_own);
        }
        if self.mix > 0 {
            let head = format!("{head} hits=slot0");
            dist(&head, "latency_turns", &self.slot0.latency);
            dist(&head, "flight_own_ns", &self.slot0.own);
            dist(&head, "first_turns", &self.slot0.first);
            dist(&head, "first_own_ns", &self.slot0.first_own);
        }
        for (sent, own) in self.own_by_sent.iter().enumerate() {
            if !own.is_empty() {
                dist(
                    &format!("{head} class=sent{sent}"),
                    "turn_own_by_sent_ns",
                    own,
                );
            }
        }
        println!("HD3 {head} metric=recv_in_turn hist={:?}", self.recv_hist);
        println!(
            "HD3 {head} metric=client_burst peak={:?} hist0={:?} hist1={:?}",
            self.client_peak, self.client_hist[0], self.client_hist[1]
        );
        for (at, note) in self.client_notes.iter().enumerate() {
            println!("HD3 {head} metric=client{at}_fetch {note}");
        }
        println!(
            "HD3 {head} metric=long_turns threshold={} turns={} top_own={}",
            self.long_ns, self.long_turns, self.top_own
        );
        let long = self.long_turns.max(1) as f64;
        for at in 0..probe::C {
            println!(
                "HD3 {head} metric=count_long_{} per_turn={:.3} top={}",
                probe::COUNT_NAMES[at],
                self.long_counts[at] as f64 / long,
                self.top_counts[at],
            );
        }
        if self.probes {
            for cat in 1..probe::N {
                println!(
                    "HD3 {head} metric=piece_long_{} value={:.1} intervals={:.3} top={} top_intervals={}",
                    probe::NAMES[cat],
                    self.long_acc[cat] as f64 / long,
                    self.long_cnt[cat] as f64 / long,
                    self.top_acc[cat],
                    self.top_cnt[cat],
                );
            }
        }
        if self.probes && self.full_turns > 0 {
            for cat in 1..probe::N {
                println!(
                    "HD3 {head} metric=piece_full_{} value={:.1} intervals={:.3} turns={}",
                    probe::NAMES[cat],
                    self.full_acc[cat] as f64 / self.full_turns as f64,
                    self.full_cnt[cat] as f64 / self.full_turns as f64,
                    self.full_turns,
                );
            }
        }
        let hits = self.span_hits.max(1) as f64;
        println!(
            "HD3 {head} metric=span hits={} turns={} own_ns={} own_per_hit={:.1} own_per_turn={:.1} turns_per_hit={:.3} reads_per_hit={:.3} writes={}",
            self.span_hits,
            self.span_turns,
            self.span_own,
            self.span_own as f64 / hits,
            self.span_own as f64 / self.span_turns.max(1) as f64,
            self.span_turns as f64 / hits,
            self.span_reads as f64 / hits,
            self.span_writes,
        );
        println!(
            "HD3 {head} metric=worker jobs={} bytes={} busy_ns={} busy_per_hit={:.1} wall_ns={} wall_per_hit={:.1} owner_share={:.4} worker_share={:.4} worker_per_owner={:.4}",
            self.span_worker[1],
            self.span_worker[2],
            self.span_worker[0],
            self.span_worker[0] as f64 / hits,
            self.span_wall,
            self.span_wall as f64 / hits,
            self.span_own as f64 / self.span_wall.max(1) as f64,
            self.span_worker[0] as f64 / self.span_wall.max(1) as f64,
            self.span_worker[0] as f64 / self.span_own.max(1) as f64,
        );
        let spans = &self.byte_spans;
        for (at, name) in ["out_turns", "out_ns", "job_ns"].into_iter().enumerate() {
            let values: Vec<u64> = spans.iter().map(|span| u64::from(span[at])).collect();
            dist(&head, name, &values);
        }
        if self.probes {
            for cat in 1..probe::N {
                println!(
                    "HD3 {head} metric=piece_hit_{} value={:.1} intervals={:.3}",
                    probe::NAMES[cat],
                    self.span_acc[cat] as f64 / hits,
                    self.span_cnt[cat] as f64 / hits,
                );
            }
        }
        for at in 0..probe::C {
            println!(
                "HD3 {head} metric=count_{} total={} per_hit={:.3}",
                probe::COUNT_NAMES[at],
                self.span_counts[at],
                self.span_counts[at] as f64 / hits,
            );
        }
        if self.gap > 0 {
            let (stops, lost, asked) = probe::spin_stops();
            println!("HD8 {head} metric=spin_stops stops={stops} lost_ns={lost} asked_ns={asked}");
            dist(&head, "own_behind_a_stop_ns", &self.own_stopped);
            dist(&head, "own_behind_no_stop_ns", &self.own_clean);
            let n: u64 = self.gap_idle.iter().sum();
            let at = |q: u64| -> u64 {
                let (mut seen, want) = (0, n.saturating_sub(1) * q / 1000);
                for (ns, count) in self.gap_idle.iter().enumerate() {
                    seen += count;
                    if seen > want {
                        return ns as u64;
                    }
                }
                0
            };
            let sum: u64 = self
                .gap_idle
                .iter()
                .enumerate()
                .map(|(ns, count)| ns as u64 * count)
                .sum();
            let mean = sum as f64 / n.max(1) as f64;
            let hit = (self.gap_busy + self.gap_trail) as f64 / hits
                - self.gap_trail_turns as f64 / hits * at(500) as f64;
            println!(
                "HD8 {head} metric=gap mode={} spin_turns={} gap={} busy_own={} trail_own={} trail_turns={} idle_turns={} idle_median={} idle_mean={:.1} idle_p99={} busy_per_hit={:.1} hit_own={:.1}",
                self.gap_mode,
                probe::spin_turns(),
                self.gap,
                self.gap_busy,
                self.gap_trail,
                self.gap_trail_turns,
                n,
                at(500),
                mean,
                at(990),
                self.gap_busy as f64 / hits,
                hit,
            );
        }
        println!(
            "HD8 {head} metric=keys spread={} residents={} hints_per_hit={:.3} pmu_opened={} hints_off={} slot_hints_off={} linux={} pmu_scaled={}",
            self.key_spread,
            self.residents,
            self.hints_span as f64 / hits,
            self.pmu_opened,
            u8::from(probe::hints_off()),
            u8::from(probe::slot_hints_off()),
            u8::from(probe::linux_platform()),
            probe::pmu_scaled(),
        );
        for at in 0..probe::PMU {
            println!(
                "HD8 {head} metric=pmu_{} total={} per_hit={:.2}",
                probe::PMU_NAMES[at],
                self.pmu_span[at],
                self.pmu_span[at] as f64 / hits,
            );
        }
        if let Ok(text) = std::fs::read_to_string("/proc/self/smaps_rollup") {
            let pick = |name: &str| -> String {
                (text.lines())
                    .find(|line| line.starts_with(name))
                    .map(|line| line.split_whitespace().nth(1).unwrap_or("?").to_string())
                    .unwrap_or_default()
            };
            println!(
                "HD8 {head} metric=memory rss_kb={} anon_huge_kb={}",
                pick("Rss:"),
                pick("AnonHugePages:"),
            );
        }
        println!(
            "HD3 {head} metric=fills started={} published={} other={}",
            self.fill_version - 1,
            self.fills_published,
            self.fills_other
        );
        dist(&head, "fill_turns", &self.fill_turns);
        for (taken, own) in self.own_by_put.iter().enumerate() {
            if !own.is_empty() {
                dist(
                    &format!("{head} class=put{taken}"),
                    "turn_own_by_put_ns",
                    own,
                );
            }
        }
        println!(
            "HD3 {head} metric=passes pass_starts={:?}",
            self.pass_starts
        );
        println!(
            "HD3 {head} metric=ends hits={} other={} unsent={} peak_outstanding={} peak_validated={} rounds={} first_pass={:?} pass_lengths={:?} passes_done={} changes={} note={:?}",
            self.span_hits,
            self.other_ends,
            self.unsent,
            self.peak_outstanding,
            self.peak_validated,
            self.rounds,
            self.first_pass,
            self.pass_lengths,
            self.passes_done,
            self.changes,
            self.note,
        );
    }
}

fn draw(rng: &mut u64) -> u64 {
    let mut x = *rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *rng = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
}

fn pause(rng: &mut u64, mean: u64) -> u64 {
    let mut x = *rng;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *rng = x;
    let unit = ((x >> 11) as f64 + 1.0) / (1u64 << 53) as f64;
    (-unit.ln() * mean as f64) as u64
}

fn tenure_of(arm: Arm) {
    probe::set_old_shape(false);
    probe::set_with_duties(env("HB_DUTIES", 1) != 0);
    let mut script = Script::new(arm);
    let config = Config {
        volume_bytes: env("HB_VOLUME", 1 << 26),
        keys_max: env("HB_KEYS", 1_024),
        object_bytes: env("HB_OBJECT", 253_888),
        ..six_keys()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    script.describe(&plan);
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
    let exit = single_reach_tenure(
        &plan,
        config.volume_bytes,
        &volume,
        &mut |round: &mut Round<'_, '_>| script.step(round, &volume),
    );
    probe::set_on(false);
    println!("HD3 {} metric=exit exit={exit:?}", script.head());
    script.finish();
}

#[test]
fn hit_beside() {
    let Ok(which) = std::env::var("HB_ARM") else {
        return;
    };
    match which.as_str() {
        "alone" => tenure_of(Arm::Alone),
        "fill" => tenure_of(Arm::Fill),
        "pass" => tenure_of(Arm::Pass),
        "driver" => crate::net::driver_tests::hit_client::hit_client(),
        other => panic!("HB_ARM={other}"),
    }
}
