//! Probe cases for an object above one extent. Each run pairs a set count of the workload's small objects with large objects of one size, held either as one key whose record spans several extents or as one key for each extent.

use std::collections::{HashMap, HashSet};

use super::ops::{Class, Local, Op, Ops, Outcome, REFUSAL, Request};
use super::outside_probe_tests::{SEED, asked, classes};
use super::owner::{BUDGET, GUARD, HEADROOM, Opened, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::Sim;
use crate::storage::device::sim::{Captured, SimControl};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::{
    EXTENT_PAYLOAD, IO_UNIT, Maintained, Operation, PoolLedger, Storage, StorageCharges, WorkBudget,
};

/// The shape record of 262,144-byte commands with no command read ahead.
const ST1: &str = r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#;
/// The shape record of 131,072-byte commands with one command read ahead.
const NVME: &str = r#"{"read_ops":8,"read_commands":16,"read_ahead":1,"buffer_bytes":131072,"table_depth":24,"metadata_commands":1}"#;

const METADATA: usize = 48;
const RAISED: usize = 1 << 44;
/// The class index behind the workload's four: the large object, or one part of it.
const LARGE: usize = 4;
const SEQUENCE_KEYS: u64 = 1 << 40;
const PART_KEYS: u64 = 2 << 40;

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

/// How a run holds its large object: one key whose record spans several extents, or one key of one full extent for each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Sequence,
    Parts,
}

#[derive(Debug, Clone)]
struct Settings {
    mib: u64,
    payloads: f64,
    universe: f64,
    extents: u64,
    small: u64,
    form: Form,
    shape: String,
    seed: u64,
    headroom: (u32, u64),
    waits: u32,
    /// The allocator's `SPAN_FIT` setting for the run.
    fit: u8,
    /// The requests a key gets over its life: the window of keys the draws fall in moves up by one group each `life` draws of each of the group's keys. Under 0 the window stands still.
    life: u64,
    /// Whether the run invalidates each key once the window has moved past it.
    expire: bool,
}

/// The device ranges of a list of commands, each from its first byte to the byte past its last.
type Ranges = Vec<(u64, u64)>;

/// What a list of command ranges covers: the commands, the breaks between one command's end and the next one's start in list order, the bytes those breaks skip, the runs of adjoining ranges, and the bytes from the lowest start to the highest end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Laid {
    commands: u64,
    breaks: u64,
    jump: u64,
    runs: u64,
    span: u64,
}

/// Whether a range that starts at `start` adjoins one that ends at `end`: it starts at that end or less than one unit past it.
fn adjoins(end: u64, start: u64) -> bool {
    start >= end && start - end < IO_UNIT as u64
}

fn laid(ranges: &[(u64, u64)]) -> Laid {
    let mut laid = Laid {
        commands: ranges.len() as u64,
        ..Laid::default()
    };
    for pair in ranges.windows(2) {
        if !adjoins(pair[0].1, pair[1].0) {
            laid.breaks += 1;
            laid.jump += pair[1].0.abs_diff(pair[0].1);
        }
    }
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut end = None;
    for &(start, stop) in &sorted {
        if end.is_none_or(|end| start > end && !adjoins(end, start)) {
            laid.runs += 1;
        }
        end = Some(end.map_or(stop, |end: u64| end.max(stop)));
    }
    if let (Some(first), Some(end)) = (sorted.first(), end) {
        laid.span = end - first.0;
    }
    laid
}

/// One window's counts for the large objects and for the small ones.
#[derive(Debug, Default)]
struct Window {
    requests: u64,
    whole: u64,
    partial: u64,
    read: Vec<Laid>,
    peak: u64,
    fills: u64,
    parts_filled: u64,
    written: Vec<Laid>,
    refused: u64,
    refused_fills: u64,
    most_tries: u32,
    turns: u64,
    small_requests: u64,
    small_hits: u64,
    small_fills: u64,
    small_refused: u64,
    evicted: u64,
    maintain_calls: u64,
    reasons: std::collections::BTreeMap<String, u64>,
}

struct Run<'s> {
    storage: &'s Storage<TestPlatform>,
    control: SimControl,
    /// The first payload byte of the device: a write below it is a metadata write.
    prefix: u64,
    waits: u32,
    id: u64,
    reads: Ranges,
    writes: Ranges,
    tokens: HashSet<crate::storage::CommandToken>,
    outstanding: u64,
    peak: u64,
    published: u64,
    window: Window,
}

impl Run<'_> {
    fn maintain(&mut self) {
        let mut work = WorkBudget::new(1 << 20);
        self.window.maintain_calls += 1;
        match self.storage.maintain(&mut work) {
            Ok(Maintained::Open(report)) => self.window.evicted += report.evicted as u64,
            Ok(Maintained::Closed(_)) => panic!("the storage closed"),
            Err(_) => {}
        }
    }

    /// Moves the device's captured events into the run's lists: each read command's range, each payload write's range, and the most read commands outstanding at once.
    fn captured(&mut self) {
        let capture = self.control.capture();
        assert!(!capture.overflow, "the capture overflowed");
        self.control.clear_capture();
        for event in capture.events {
            match event {
                Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } => {
                    self.reads.push((device.start(), device.end()));
                    self.tokens.insert(token);
                    self.outstanding += 1;
                    self.peak = self.peak.max(self.outstanding);
                }
                Captured::Submitted {
                    operation: Operation::Write,
                    device,
                    ..
                } if device.start() >= self.prefix => {
                    self.writes.push((device.start(), device.end()));
                    self.published += device.end() - device.start();
                }
                Captured::Delivered { token, .. } if self.tokens.remove(&token) => {
                    self.outstanding -= 1;
                }
                _ => {}
            }
        }
    }

    /// One request from its start to its end, with one maintenance call ahead of the start and one ahead of each poll.
    fn one(&mut self, ops: &mut impl Ops, request: Request) -> Outcome {
        self.id += 1;
        let mut ended = Vec::new();
        self.maintain();
        ended.extend(
            ops.start(self.id, request)
                .map(|outcome| (self.id, outcome)),
        );
        let mut rounds = 0u32;
        while ended.is_empty() {
            rounds += 1;
            assert!(rounds < 1 << 22, "{request:?}");
            self.maintain();
            ops.poll();
            ops.settle(&mut ended);
            self.captured();
        }
        self.captured();
        for reason in REFUSAL.with(|refusal| std::mem::take(&mut *refusal.borrow_mut())) {
            *self.window.reasons.entry(reason).or_default() += 1;
        }
        ended[0].1
    }

    /// One turn with no request started: a maintenance call and a poll.
    fn idle(&mut self, ops: &mut impl Ops) {
        self.window.turns += 1;
        self.maintain();
        ops.poll();
        let mut ended = Vec::new();
        ops.settle(&mut ended);
        assert!(ended.is_empty(), "an idle turn ended a request");
        self.captured();
    }

    /// Fills `request`, with one idle turn behind each refusal, and returns the refusals it took.
    fn fill(&mut self, ops: &mut impl Ops, request: Request) -> u32 {
        let mut tries = 0u32;
        loop {
            match self.one(ops, request) {
                Outcome::Acked => return tries,
                Outcome::Refused => {
                    tries += 1;
                    assert!(
                        tries <= self.waits,
                        "fill {request:?}: refused {tries} times; {:?}",
                        self.window.reasons
                    );
                    self.idle(ops);
                }
                other => panic!("fill {request:?}: {other:?}"),
            }
        }
    }

    /// The read ranges, the payload write ranges and the most read commands outstanding since the last take.
    fn take(&mut self) -> (Ranges, Ranges, u64) {
        let peak = std::mem::take(&mut self.peak);
        let reads = std::mem::take(&mut self.reads);
        (reads, std::mem::take(&mut self.writes), peak)
    }

    fn print(&mut self, name: &str, payload: u64) -> Reading {
        let window = std::mem::take(&mut self.window);
        let ledger: PoolLedger = (self.storage.pool_report())
            .and_then(|report| report.ledger)
            .expect("the pool's ledger");
        let share = |bytes: usize| 100.0 * bytes as f64 / payload as f64;
        let mean = |list: &[Laid], of: fn(&Laid) -> u64| {
            list.iter().map(of).sum::<u64>() as f64 / list.len().max(1) as f64
        };
        let quantile = |list: &[Laid], q: f64| {
            let mut runs: Vec<u64> = list.iter().map(|laid| laid.runs).collect();
            runs.sort_unstable();
            let at = ((runs.len() as f64 - 1.0).max(0.0) * q).round() as usize;
            runs.get(at).copied().unwrap_or(0)
        };
        let breaks: u64 = window.read.iter().map(|laid| laid.breaks).sum();
        let jump: u64 = window.read.iter().map(|laid| laid.jump).sum();
        let reading = Reading {
            requests: window.requests,
            whole: window.whole,
            read_commands: mean(&window.read, |laid| laid.commands),
            read_breaks: mean(&window.read, |laid| laid.breaks),
            written_runs: quantile(&window.written, 0.5),
            fills: window.fills,
            refused: window.refused,
            peak: window.peak,
        };
        println!(
            "LO {name} published_payloads={:.2} large requests={} whole={} partial={} whole_share={:.4} read_commands={:.2} read_breaks={:.2} read_runs_p50={} read_runs_p90={} read_runs_max={} break_jump_of_payload={:.5} read_span_of_payload={:.5} peak_reads={}",
            self.published as f64 / payload as f64,
            window.requests,
            window.whole,
            window.partial,
            window.whole as f64 / window.requests.max(1) as f64,
            reading.read_commands,
            reading.read_breaks,
            quantile(&window.read, 0.5),
            quantile(&window.read, 0.9),
            quantile(&window.read, 1.0),
            jump as f64 / breaks.max(1) as f64 / payload as f64,
            mean(&window.read, |laid| laid.span) / payload as f64,
            window.peak,
        );
        println!(
            "LO {name} fills={} parts_filled={} write_commands={:.2} written_runs_p50={} written_runs_p90={} written_runs_max={} written_span_of_payload={:.5} refused={} refused_fills={} most_tries={} idle_turns={} reasons={:?}",
            window.fills,
            window.parts_filled,
            mean(&window.written, |laid| laid.commands),
            reading.written_runs,
            quantile(&window.written, 0.9),
            quantile(&window.written, 1.0),
            mean(&window.written, |laid| laid.span) / payload as f64,
            window.refused,
            window.refused_fills,
            window.most_tries,
            window.turns,
            window.reasons,
        );
        println!(
            "LO {name} small requests={} hits={} fills={} refused={} evicted={} maintain_calls={} ledger resident={:.2} waste={:.2} free={:.2} retired={:.2} reserved={:.2} slots_resident={} index_drops={}",
            window.small_requests,
            window.small_hits,
            window.small_fills,
            window.small_refused,
            window.evicted,
            window.maintain_calls,
            share(ledger.raw.resident),
            share(ledger.raw.waste),
            share(ledger.raw.free),
            share(ledger.raw.retired),
            share(ledger.raw.reserved),
            ledger.slots.resident,
            ledger.index_drops,
        );
        reading
    }
}

/// One window's reading for the large objects: the requests and the whole hits, the mean read commands and breaks of a whole hit, the median runs a whole fill's writes cover, the fills, their refusals, and the most read commands outstanding at once.
#[derive(Debug, Clone, Copy)]
struct Reading {
    requests: u64,
    whole: u64,
    read_commands: f64,
    read_breaks: f64,
    written_runs: u64,
    fills: u64,
    refused: u64,
    peak: u64,
}

/// The bytes a record of one extent charges: its bytes and its header, in whole units.
fn charged(class: &Class) -> u64 {
    (class.staged() + 116).next_multiple_of(IO_UNIT) as u64
}

fn version(versions: &mut HashMap<u64, u64>, key: u64) -> u64 {
    let version = versions.entry(key).or_insert(0);
    *version += 1;
    *version
}

/// Runs `settings` from an empty pool until the payload writes reach `payloads` payloads, and returns each half payload's reading.
fn large_objects(settings: &Settings) -> Vec<Reading> {
    let &Settings {
        mib,
        payloads,
        universe,
        extents,
        small,
        form,
        seed,
        headroom,
        waits,
        fit,
        life,
        expire,
        ..
    } = settings;
    let body = |extents: u64| (extents * EXTENT_PAYLOAD) as usize - METADATA;
    let mut set = classes();
    set.push(Class {
        metadata: METADATA,
        body: match form {
            Form::Sequence => body(extents),
            Form::Parts => body(1),
        },
    });
    let record = match settings.shape.as_str() {
        "cell" => None,
        "st1" => Some(ST1),
        "nvme" => Some(NVME),
        other => panic!("shape: {other}"),
    };
    let small_mean = classes().iter().map(charged).sum::<u64>() / 4;
    let large = extents
        * charged(&Class {
            metadata: METADATA,
            body: body(1),
        });
    let group = large + small * small_mean;
    let bytes = mib << 20;
    let slots = small
        + match form {
            Form::Sequence => 1,
            Form::Parts => extents,
        };
    let shape = Shape {
        bytes,
        keys: (bytes / group + 1) * slots * 3 / 2 + 256,
        classes: set.clone(),
        concurrency: 8,
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    };
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    HEADROOM.with(|marks| marks.set(Some(headroom)));
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(fit));
    let layout = shape.admitted().expect("an admitted layout");
    let payload = shape.payload(&layout).expect("a payload") as u64;
    let objects = (((payload / group) as f64 * universe) as u64).max(1);
    let name = format!(
        "mib={mib} extents={extents} small={small} form={form:?} shape={} seed={seed} promises={} allowance={} fit={fit} life={life} expire={expire} universe={objects}",
        settings.shape, headroom.0, headroom.1,
    );
    let (_, validated, index) = shape.plan(false).expect("a plan");
    let charges = StorageCharges::of(&validated, Some(&index)).expect("the plan's charges");
    println!(
        "LO {name} payload_bytes={payload} slots={} large_bytes={large} group_bytes={group} prefix_units={} charge_root={} charge_control={} charge_index={} charge_startup={} block_roots={}",
        shape.keys + 1,
        { layout.units },
        charges.root,
        charges.control,
        charges.index,
        charges.startup,
        shape.roots().expect("the sequence arena's roots"),
    );
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    rig.budget = RAISED;
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    let control = rig.control().cloned().expect("an attached disk");
    control.clear_capture();
    let storage = tenure.volume().storage();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
    let mut run = Run {
        storage,
        control,
        prefix: layout.units * IO_UNIT as u64,
        waits,
        id: 0,
        reads: Vec::new(),
        writes: Vec::new(),
        tokens: HashSet::new(),
        outstanding: 0,
        peak: 0,
        published: 0,
        window: Window::default(),
    };
    let mut draws = SplitMix64::new(seed);
    let mut versions = HashMap::new();
    let (step, goal) = (payload / 2, (payloads * payload as f64) as u64);
    let (mut due, mut readings) = (step, Vec::new());
    let (mut drawn, mut swept) = (0u64, 0u64);
    while run.published < goal {
        let draw = draws.next_u64() % (objects * (small + 1));
        let base = match life {
            0 => 0,
            life => drawn / (life * (small + 1)),
        };
        drawn += 1;
        while expire && swept < base {
            let mut gone: Vec<(u64, usize)> = (0..small)
                .map(|place| (swept * (small + 1) + place, (place % 4) as usize))
                .collect();
            gone.extend(
                large_keys(form, extents, swept)
                    .into_iter()
                    .map(|key| (key, LARGE)),
            );
            for (key, class) in gone {
                let invalidate = Request {
                    op: Op::Invalidate,
                    key,
                    version: 1,
                    class,
                };
                let outcome = run.one(&mut ops, invalidate);
                assert_eq!(outcome, Outcome::Acked, "invalidate {key}");
            }
            run.take();
            swept += 1;
        }
        let (object, place) = (base + draw / (small + 1), draw % (small + 1));
        if place < small {
            let class = (place % 4) as usize;
            let key = object * (small + 1) + place;
            let get = Request {
                op: Op::Get,
                key,
                version: 1,
                class,
            };
            run.window.small_requests += 1;
            match run.one(&mut ops, get) {
                Outcome::Hit => run.window.small_hits += 1,
                Outcome::Miss => {
                    let fill = Request {
                        op: Op::Fill,
                        version: version(&mut versions, key),
                        ..get
                    };
                    run.window.small_refused += u64::from(run.fill(&mut ops, fill));
                    run.window.small_fills += 1;
                }
                other => panic!("get {key}: {other:?}"),
            }
            run.take();
        } else {
            large_request(&mut run, &mut ops, &mut versions, (form, extents, object));
        }
        if run.published >= due {
            due += step;
            readings.push(run.print(&name, payload));
        }
    }
    readings
}

/// The keys of the large object `object`: its one key, or one for each part.
fn large_keys(form: Form, extents: u64, object: u64) -> Vec<u64> {
    match form {
        Form::Sequence => vec![SEQUENCE_KEYS + object],
        Form::Parts => (0..extents)
            .map(|part| PART_KEYS + object * extents + part)
            .collect(),
    }
}

/// One request for the large object `object`: a get of its key, or of each of its parts in order. A whole hit counts what its read commands cover. Otherwise each missing key is filled, and where every key was missing the window counts what the fills' writes cover.
fn large_request(
    run: &mut Run<'_>,
    ops: &mut impl Ops,
    versions: &mut HashMap<u64, u64>,
    (form, extents, object): (Form, u64, u64),
) {
    let keys = large_keys(form, extents, object);
    let request = |op, key, version| Request {
        op,
        key,
        version,
        class: LARGE,
    };
    run.window.requests += 1;
    let mut missing = Vec::new();
    for &key in &keys {
        match run.one(ops, request(Op::Get, key, 1)) {
            Outcome::Hit => {}
            Outcome::Miss => missing.push(key),
            other => panic!("get {key}: {other:?}"),
        }
    }
    let (reads, _, peak) = run.take();
    if missing.is_empty() {
        run.window.whole += 1;
        run.window.read.push(laid(&reads));
        run.window.peak = run.window.peak.max(peak);
        return;
    }
    run.window.partial += u64::from(missing.len() < keys.len());
    let mut tries = 0;
    for &key in &missing {
        let fill = request(Op::Fill, key, version(versions, key));
        tries += run.fill(ops, fill);
    }
    let (_, writes, _) = run.take();
    run.window.fills += 1;
    run.window.parts_filled += missing.len() as u64;
    if missing.len() == keys.len() {
        run.window.written.push(laid(&writes));
    }
    run.window.refused += u64::from(tries);
    run.window.refused_fills += u64::from(tries > 0);
    run.window.most_tries = run.window.most_tries.max(tries);
}

fn form(name: &str) -> Form {
    match name {
        "sequence" => Form::Sequence,
        "parts" => Form::Parts,
        other => panic!("form: {other}"),
    }
}

/// Runs the settings the environment names; each has a default.
#[test]
fn outside_probe_runs_large_objects() {
    if !asked() {
        return;
    }
    large_objects(&Settings {
        mib: setting("OUTSIDE_LO_MIB", 2048),
        payloads: setting("OUTSIDE_LO_PAYLOADS", 6.0),
        universe: setting("OUTSIDE_LO_UNIVERSE", 2.0),
        extents: setting("OUTSIDE_LO_EXTENTS", 17),
        small: setting("OUTSIDE_LO_SMALL", 4),
        form: form(&setting("OUTSIDE_LO_FORM", "sequence".to_owned())),
        shape: setting("OUTSIDE_LO_SHAPE", "st1".to_owned()),
        seed: setting("OUTSIDE_LO_SEED", SEED),
        headroom: (
            setting("OUTSIDE_LO_PROMISES", 1),
            setting("OUTSIDE_LO_ALLOWANCE", 1),
        ),
        waits: setting("OUTSIDE_LO_WAITS", 4096),
        fit: setting("OUTSIDE_LO_FIT", 0),
        life: setting("OUTSIDE_LO_LIFE", 0),
        expire: setting("OUTSIDE_LO_EXPIRE", false),
    });
}

/// One request from its start to its end.
fn ended(ops: &mut impl Ops, id: u64, request: Request) -> Outcome {
    let mut ended = Vec::new();
    ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
    for _ in 0..65536 {
        if !ended.is_empty() {
            break;
        }
        ops.step(&mut ended);
    }
    let &(_, outcome) = ended.first().expect("the request ends");
    outcome
}

/// Forty small objects stand beside one large object of two extents. Behind a clean stop, the pool that holds the large object as a sequence opens cold by the fallback and every key misses; the pool that holds it as two parts opens warm and every key hits.
#[test]
fn outside_probe_one_sequence_object_turns_the_next_open_cold() {
    for (form, opened, kept) in [
        (Form::Sequence, Opened::Cold, 0),
        (Form::Parts, Opened::Warm, 42),
    ] {
        let (extents, keys) = match form {
            Form::Sequence => (2, vec![SEQUENCE_KEYS]),
            Form::Parts => (1, vec![PART_KEYS, PART_KEYS + 1]),
        };
        let mut set = classes();
        set.push(Class {
            metadata: METADATA,
            body: (extents * EXTENT_PAYLOAD) as usize - METADATA,
        });
        let shape = Shape {
            bytes: 64 << 20,
            keys: 256,
            classes: set.clone(),
            concurrency: 8,
            record: None,
            cpus: None,
        };
        let fill = |key, class| Request {
            op: Op::Fill,
            key,
            version: 1,
            class,
        };
        let mut requests: Vec<Request> = (0..40).map(|key| fill(key, (key % 4) as usize)).collect();
        requests.extend(keys.iter().map(|&key| fill(key, LARGE)));
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
            for (id, &request) in requests.iter().enumerate() {
                let outcome = ended(&mut ops, id as u64, request);
                assert_eq!(outcome, Outcome::Acked, "{form:?} {request:?}");
            }
        }
        super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
            .unwrap_or_else(|cut| panic!("{}", cut.what));
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        println!(
            "LORESTART form={form:?} open={:?} reason={} fallback={}",
            record.open, record.reason_code, record.fallback
        );
        let sequence = form == Form::Sequence;
        assert_eq!(
            (record.open, record.fallback),
            (opened, sequence),
            "{form:?} {record:?}"
        );
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &set).expect("a reader");
        let mut hits = 0;
        for (id, &request) in requests.iter().enumerate() {
            let get = Request {
                op: Op::Get,
                ..request
            };
            hits += usize::from(ended(&mut ops, 1000 + id as u64, get) == Outcome::Hit);
        }
        assert_eq!(hits, kept, "{form:?}");
    }
}

/// A pool of 512 MiB holds objects of eight extents beside the workload's four classes, under uniform keys over twice what the pool holds. In the first window each fill's writes cover one run. In the last of five payloads the present fit rule leaves a fill's extents in six runs or more at the median, and the span fit's second setting in three or fewer with fewer breaks in a whole hit's reads. Under both, a whole hit issues eight read commands one at a time, the whole hits are within a tenth of each other, and the fills take fewer refusals than half their count.
#[test]
fn outside_probe_a_full_pool_scatters_a_sequences_extents_and_the_span_fit_joins_them() {
    let settings = |fit| Settings {
        mib: 512,
        payloads: 5.0,
        universe: 2.0,
        extents: 8,
        small: 4,
        form: Form::Sequence,
        shape: "st1".to_owned(),
        seed: SEED,
        headroom: (1, 1),
        waits: 4096,
        fit,
        life: 0,
        expire: false,
    };
    let present = large_objects(&settings(0));
    let spanned = large_objects(&settings(2));
    crate::storage::extent::SPAN_FIT.with(|setting| setting.set(0));
    assert_eq!(present[0].written_runs, 1, "{:?}", present[0]);
    let (last, joined) = (present[present.len() - 1], spanned[spanned.len() - 1]);
    assert!(last.written_runs >= 6, "{last:?}");
    assert!(joined.written_runs <= 3, "{joined:?}");
    assert!(joined.read_breaks < last.read_breaks, "{joined:?} {last:?}");
    let share = |reading: &Reading| reading.whole as f64 / reading.requests as f64;
    assert!(
        (share(&last) - share(&joined)).abs() < 0.1,
        "{joined:?} {last:?}"
    );
    for reading in [last, joined] {
        assert_eq!(
            (reading.read_commands, reading.peak),
            (8.0, 1),
            "{reading:?}"
        );
        assert!(reading.refused * 2 < reading.fills, "{reading:?}");
    }
}
