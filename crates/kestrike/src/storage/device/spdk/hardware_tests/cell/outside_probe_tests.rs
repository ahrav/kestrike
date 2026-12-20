//! The probe drives the cell's own operations over the simulated device under the cell's composition and under shape records. Its cases that run with the crate's cases hold the device commands of a hit and a fill of each `ebs` object class, the order of the load's writes, the agreement of the pattern compare by words with a compare by slices, and the end of every later hit behind four read commands, and of every later fill behind four write commands, that the device never answers. Its other cases print the owner loop's rate against a device that completes every command at the next tick, the compare's time in both forms, the commands of a clean stop and of the warm open behind it, the load, the steady tape and the saturation under the device's clock with stated device terms, an open tape of gets under that clock while the reads of one object's device range take a set time, an open tape of gets with a deadline over a disk that slows, stalls or leaves commands unanswered, the clean stop behind unanswered reads, and how gets, a fill, an invalidation, a stop and the next open end on a device that fails every write.

use std::num::NonZeroUsize;
use std::time::Instant;

use super::measure::PATTERN_BYTES;
use super::ops::{
    Class, Local, Op, Ops, Outcome, Pattern, READ_DEADLINE, REFUSAL, Request, TIMED_OUT, content,
};
use super::owner::{Opened, Shape, Storages, open};
use super::owner_tests::Scratch;
use super::shape::Record;
use super::sim::{CLOCK, Sim};
use super::timed::{Bounds, Ends, Mode, Row, Sample, run};
use crate::storage::device::profile::OUTSIDE_COVERED;
use crate::storage::device::sim::{
    CacheSetting, Captured, Delivery, FlushCounts, OUTSIDE_BARRIER, OUTSIDE_EARLY_FROM,
    OUTSIDE_RUN_COST, OUTSIDE_STEP_WAITS, REPORTED, SimControl, Stage, UNWRITABLE,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::volume_fixture::OUTSIDE_REPORTS_CACHE;
use crate::storage::{CommandToken, IO_UNIT, Operation};

pub(super) const SEED: u64 = 6;

/// The four records of `verification/measurement/targets/workload-ebs.json`.
pub(super) fn classes() -> Vec<Class> {
    let class = |body, metadata| Class { metadata, body };
    vec![
        class(8192, 48),
        class(15743, 48),
        class(241_011, 48),
        class(8076, 0),
    ]
}

fn shaped(keys: u64, record: Option<&str>) -> Shape {
    let classes = classes();
    let mean: u64 = classes
        .iter()
        .map(|class| class.staged() as u64)
        .sum::<u64>()
        / 4;
    Shape {
        // The population fills about 60 percent of the span, as the workload's does.
        bytes: ((keys * mean * 10 / 6) + (64 << 20)).next_multiple_of(1 << 20),
        keys,
        classes,
        concurrency: 8,
        record: record.map(|text| Record::parse(text.as_bytes()).expect("a shape record")),
        cpus: None,
    }
}

fn request(op: Op, key: u64) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: (key % 4) as usize,
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Counted {
    rounds: u32,
    most_outstanding: usize,
    reads: u32,
    read_bytes: u64,
    writes: u32,
    write_bytes: u64,
}

fn shapes() -> Vec<(&'static str, Option<&'static str>)> {
    vec![
        ("cell", None),
        (
            "ahead7",
            Some(
                r#"{"read_ops":8,"read_commands":32,"read_ahead":7,"buffer_bytes":16384,"table_depth":64,"metadata_commands":1}"#,
            ),
        ),
        (
            "buf128k",
            Some(
                r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":131072,"table_depth":16,"metadata_commands":1}"#,
            ),
        ),
        (
            "buf128k-ahead1",
            Some(
                r#"{"read_ops":8,"read_commands":16,"read_ahead":1,"buffer_bytes":131072,"table_depth":32,"metadata_commands":1}"#,
            ),
        ),
        (
            "buf256k",
            Some(
                r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1}"#,
            ),
        ),
    ]
}

fn one(ops: &mut impl Ops, control: &SimControl, id: u64, request: Request) -> (Outcome, Counted) {
    control.clear_capture();
    let mut ended = Vec::new();
    let mut counted = Counted::default();
    ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
    while ended.is_empty() {
        counted.rounds += 1;
        counted.most_outstanding = counted.most_outstanding.max(control.outstanding());
        assert!(counted.rounds < 65536, "{request:?}");
        ops.poll();
        ops.settle(&mut ended);
    }
    let capture = control.capture();
    assert!(!capture.overflow);
    for event in capture.events {
        if let Captured::Submitted {
            operation, device, ..
        } = event
        {
            let len = device.end() - device.start();
            match operation {
                Operation::Read => {
                    counted.reads += 1;
                    counted.read_bytes += len;
                }
                Operation::Write => {
                    counted.writes += 1;
                    counted.write_bytes += len;
                }
            }
        }
    }
    (ended[0].1, counted)
}

/// The commands of the large class under each shape: its record of 241,664 device bytes over the shape's buffer length.
fn large_commands(name: &str) -> u32 {
    match name {
        "cell" | "ahead7" => 15,
        "buf128k" | "buf128k-ahead1" => 2,
        _ => 1,
    }
}

/// One operation runs alone on the device. A hit of each class reads its record's device bytes in one command, the large class in its record's bytes over the buffer length, and a fill writes by the same count. The case prints each operation's commands by kind and its device round trips: a step is one device tick, which completes every outstanding command, and one volume poll.
#[test]
fn outside_probe_counts_commands_and_round_trips() {
    for (name, record) in shapes() {
        let shape = shaped(64, record);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let control = rig.control().cloned().expect("an attached disk");
        let classes = shape.classes.clone();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        let commands = |key: u64| match key % 4 {
            2 => large_commands(name),
            _ => 1,
        };
        let device_bytes = [12_288, 16_384, 241_664, 8192];
        for key in 0..8u64 {
            let (outcome, counted) = one(&mut ops, &control, key, request(Op::Fill, key));
            assert_eq!(outcome, Outcome::Acked);
            assert_eq!(
                (counted.writes, counted.write_bytes, counted.reads),
                (commands(key), device_bytes[(key % 4) as usize], 0),
                "{name} fill {key}"
            );
            let class = classes[(key % 4) as usize];
            println!(
                "PROBE shape={name} op=fill class={} body={} {counted:?}",
                key % 4,
                class.body
            );
        }
        let read_bytes = [8704, 16_384, 241_664, 8192];
        for key in 0..8u64 {
            let (outcome, counted) = one(&mut ops, &control, 100 + key, request(Op::Get, key));
            assert_eq!(outcome, Outcome::Hit);
            assert_eq!(
                (counted.reads, counted.read_bytes, counted.writes),
                (commands(key), read_bytes[(key % 4) as usize], 0),
                "{name} get {key}"
            );
            let class = classes[(key % 4) as usize];
            println!(
                "PROBE shape={name} op=get class={} body={} {counted:?}",
                key % 4,
                class.body
            );
        }
    }
}

/// The cases that print a rate, a time or a restart's counts run where `OUTSIDE_PROBE` is set and return at once where it is unset, so a run of the crate's cases takes no time for them.
pub(super) fn asked() -> bool {
    std::env::var_os("OUTSIDE_PROBE").is_some()
}

fn bounds(phase: &'static str, filling: bool) -> Bounds {
    Bounds {
        concurrency: NonZeroUsize::new(8).expect("eight"),
        cut_us: u64::MAX,
        cut: "limit",
        phase,
        filling,
        ends: Ends::AtPoll,
    }
}

/// The owner loop runs the load and a closed loop of hits at the workload's concurrency against the simulated device, under a wall clock. The device completes every command at the next tick, so the rates hold the loop's processor time and the device model's copies.
#[test]
fn outside_probe_times_the_owner_loop_with_no_device_latency() {
    if !asked() {
        return;
    }
    let keys: u64 = std::env::var("OUTSIDE_PROBE_KEYS")
        .ok()
        .and_then(|keys| keys.parse().ok())
        .unwrap_or(2000);
    let seconds: u64 = std::env::var("OUTSIDE_PROBE_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(3);
    let only = std::env::var("OUTSIDE_PROBE_SHAPE").ok();
    for (name, record) in shapes() {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let shape = shaped(keys, record);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let control = rig.control().cloned().expect("an attached disk");
        let classes = shape.classes.clone();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        let origin = Instant::now();
        let mut clock = move || Some(origin.elapsed().as_micros() as u64);
        let row = |op, key| Row {
            offset_us: None,
            request: request(op, key),
        };
        let load: Vec<Row> = (0..keys).map(|key| row(Op::Fill, key)).collect();
        let mut filled = (0u64, 0u64);
        let begin = clock().expect("a reading");
        let writes = control.accepted(Operation::Write);
        let end = run(
            &mut ops,
            &mut clock,
            (&load, &classes),
            Mode::Closed,
            bounds("load", true),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Acked);
                filled = (filled.0 + 1, filled.1 + sample.bytes);
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        let span = (end - begin) as f64 / 1e6;
        println!(
            "PROBE shape={name} phase=load fills={} bytes={} span_s={span:.3} fills_per_s={:.0} bytes_per_s={:.0} device_writes={}",
            filled.0,
            filled.1,
            filled.0 as f64 / span,
            filled.1 as f64 / span,
            control.accepted(Operation::Write) - writes,
        );
        // The hits take the keys in a fixed scattered order: 7919 is coprime to every population used here.
        let hits: Vec<Row> = (0..keys)
            .map(|at| row(Op::Get, (at * 7919) % keys))
            .collect();
        let mut by_class = [(0u64, 0u64, 0u64); 4];
        let begin = clock().expect("a reading");
        let reads = control.accepted(Operation::Read);
        let until_us = begin + seconds * 1_000_000;
        let end = run(
            &mut ops,
            &mut clock,
            (&hits, &classes),
            Mode::Cycle { until_us },
            bounds("saturation", false),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Hit);
                let class = &mut by_class[(sample.key % 4) as usize];
                *class = (
                    class.0 + 1,
                    class.1 + sample.bytes,
                    class.2 + (sample.end_us - sample.start_us),
                );
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        let span = (end - begin) as f64 / 1e6;
        let (count, bytes) = by_class
            .iter()
            .fold((0, 0), |sum, class| (sum.0 + class.0, sum.1 + class.1));
        println!(
            "PROBE shape={name} phase=saturation hits={count} bytes={bytes} span_s={span:.3} hits_per_s={:.0} bytes_per_s={:.0} device_reads={}",
            count as f64 / span,
            bytes as f64 / span,
            control.accepted(Operation::Read) - reads,
        );
        for (class, (count, bytes, us)) in by_class.iter().enumerate() {
            println!(
                "PROBE shape={name} phase=saturation class={class} hits={count} bytes={bytes} mean_us={:.1}",
                *us as f64 / (*count).max(1) as f64
            );
        }
    }
}

/// A compare of the pattern's bytes by slices: each piece of at most eight bytes compares as a slice against the stream's word, and a word-wise compare is timed beside it.
struct Slicewise {
    stream: SplitMix64,
    word: [u8; 8],
    used: usize,
}

impl Slicewise {
    fn new(seed: u64, key: u64, version: u64) -> Self {
        let first = SplitMix64::new(seed).next_u64();
        let second = SplitMix64::new(first ^ key).next_u64();
        Self {
            stream: SplitMix64::new(SplitMix64::new(second ^ version).next_u64()),
            word: [0; 8],
            used: 8,
        }
    }

    fn matches(&mut self, mut bytes: &[u8]) -> bool {
        let mut equal = true;
        while !bytes.is_empty() {
            if self.used == self.word.len() {
                self.word = self.stream.next_u64().to_le_bytes();
                self.used = 0;
            }
            let take = (self.word.len() - self.used).min(bytes.len());
            let (head, rest) = bytes.split_at(take);
            equal &= head == &self.word[self.used..self.used + take];
            self.used += take;
            bytes = rest;
        }
        equal
    }
}

/// The record's generator figure in both forms: 67,108,864 pattern bytes compared in pieces of 16,384 bytes between two readings of a wall clock, as `measure::generated` compares them.
#[test]
fn outside_probe_times_the_pattern_compare_in_both_forms() {
    if !asked() {
        return;
    }
    let bytes = content(SEED, 0, 1, PATTERN_BYTES);
    for run in 0..5 {
        let mut slicewise = std::hint::black_box(Slicewise::new(SEED, 0, 1));
        let begin = Instant::now();
        let mut matched = true;
        for piece in bytes.chunks(16_384) {
            matched &= slicewise.matches(piece);
        }
        let slice_us = begin.elapsed().as_micros();
        assert!(std::hint::black_box(matched));
        let mut pattern = std::hint::black_box(Pattern::new(SEED, 0, 1));
        let begin = Instant::now();
        let mut matched = true;
        for piece in bytes.chunks(16_384) {
            matched &= pattern.matches(piece);
        }
        let word_us = begin.elapsed().as_micros();
        assert!(std::hint::black_box(matched));
        println!(
            "PROBE run={run} pattern_bytes={PATTERN_BYTES} slicewise_pattern_us={slice_us} wordwise_pattern_us={word_us}"
        );
    }
}

/// A device's time for one command, in microseconds: `base_us + bytes / bytes_per_us`, scaled by a lognormal draw of spread `sigma`.
#[derive(Debug, Clone, Copy)]
struct Term {
    base_us: f64,
    bytes_per_us: f64,
    sigma: f64,
}

pub(super) struct Draws(pub(super) SplitMix64);

impl Draws {
    pub(super) fn unit(&mut self) -> f64 {
        ((self.0.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn lognormal(&mut self, sigma: f64) -> f64 {
        if sigma == 0.0 {
            return 1.0;
        }
        let (first, second) = (self.unit(), self.unit());
        let normal = (-2.0 * first.ln()).sqrt() * (std::f64::consts::TAU * second).cos();
        (sigma * normal - sigma * sigma / 2.0).exp()
    }
}

/// [`Ops`] under the simulated device's clock: each accepted command is due its device time after its submit, and a poll moves the clock to the next due command or by `quantum_us`, whichever is sooner.
struct Clocked<'c, O> {
    ops: O,
    control: &'c SimControl,
    read: Term,
    write: Term,
    draws: Draws,
    quantum_us: u64,
    /// The owner loop's processor time for a read command that arrived, in nanoseconds: a byte of the poll's work, a command, and a byte of the settle's compare. The clock moves by the first two ahead of the poll that takes the command's completion, by half of the third ahead of the settle that grants the read its next command and by the other half behind it, as a command of two chunks is granted behind its first chunk's compare.
    loop_ns: (f64, f64, f64),
    owed_ns: f64,
    compare_ns: f64,
    flying: Vec<(CommandToken, u64)>,
    /// The device starts at most this many commands a second, reads and writes together, out of a bucket that holds `burst` starts; 0 sets no bound, and a burst of 1 spaces every start `1 / cap` seconds behind the one before it.
    cap: f64,
    burst: f64,
    free_us: f64,
    /// When `learning` is set, `delay_new` records the next captured read's starting device offset in `slow.at` and clears `learning`.
    slow: Option<Slow>,
    learning: bool,
    /// While set, `settle` keeps each `Acked` outcome in `held`, with the device's count of executed writes at that settle, and hands it on once a flush step covers that count.
    hold: bool,
    held: Vec<(u64, Outcome, u64)>,
    late: Option<Late>,
}

/// `Late` models device delays and estimates read latency for get admission.
#[derive(Debug, Clone, Default)]
struct Late {
    from_us: u64,
    slow_pct: u64,
    stall_us: u64,
    stuck: [u64; 2],
    deadline_us: u64,
    shed: bool,
    large: u64,
    share: u64,
    submits: [[u64; 2]; 2],
    flying: Vec<(u64, u64)>,
    recent_us: f64,
    live: Vec<u64>,
    shed_gets: u64,
}

impl Late {
    fn command_us(&mut self, now: u64) -> f64 {
        let mut youngest = 0;
        let mut at = 0;
        while at < self.flying.len() {
            let (submit, due) = self.flying[at];
            let took = (due - submit) as f64;
            if due <= now {
                self.recent_us = match self.recent_us > 0.0 {
                    true => 0.8 * self.recent_us + 0.2 * took,
                    false => took,
                };
                self.flying.swap_remove(at);
            } else {
                youngest = youngest.max(submit);
                at += 1;
            }
        }
        let unanswered = match self.flying.len() as u64 >= self.share {
            true => now - youngest,
            false => 0,
        };
        self.recent_us.max(unanswered as f64)
    }

    fn sheds(&mut self, now: u64, class: usize) -> bool {
        let command_us = self.command_us(now);
        let commands = if class == 2 { self.large } else { 1 };
        if !self.shed || self.deadline_us == 0 || (commands == 1 && self.flying.is_empty()) {
            return false;
        }
        let waiting = (self.live.len() as u64 + 1).max(self.share) as f64 / self.share as f64;
        commands as f64 * command_us * waiting > self.deadline_us as f64
    }
}

/// Each captured read whose device range holds byte `at` takes `us` microseconds of device time while `begun < most`. `begun` counts those reads.
#[derive(Debug, Clone, Copy)]
struct Slow {
    at: Option<u64>,
    us: u64,
    most: u64,
    begun: u64,
}

impl<O: Ops> Clocked<'_, O> {
    fn spend(&mut self) {
        let whole_us = (self.owed_ns / 1e3).floor();
        if whole_us >= 1.0 {
            self.owed_ns -= whole_us * 1e3;
            self.control
                .advance_to(self.control.now() + whole_us as u64);
        }
    }

    fn delay_new(&mut self) {
        let capture = self.control.capture();
        assert!(!capture.overflow);
        let now = self.control.now();
        for event in capture.events {
            if let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = event
            {
                let term = match operation {
                    Operation::Read => self.read,
                    Operation::Write => self.write,
                };
                let bytes = (device.end() - device.start()) as f64;
                let scale = self.draws.lognormal(term.sigma);
                let mut took = (term.base_us + bytes / term.bytes_per_us) * scale;
                if let (Operation::Read, Some(slow)) = (operation, self.slow.as_mut()) {
                    let held = |at: u64| device.start() <= at && at < device.end();
                    if std::mem::take(&mut self.learning) {
                        slow.at = Some(device.start());
                    } else if slow.at.is_some_and(held) && slow.begun < slow.most {
                        took = slow.us as f64;
                        slow.begun += 1;
                    }
                }
                let kind = usize::from(operation == Operation::Write);
                let mut slowed = 1.0;
                if let Some(late) = self.late.as_mut() {
                    let behind = now >= late.from_us;
                    late.submits[usize::from(behind)][kind] += 1;
                    if behind {
                        slowed = late.slow_pct as f64 / 100.0;
                        took *= slowed;
                        if late.stuck[kind] > 0 {
                            late.stuck[kind] -= 1;
                            took = 1e15;
                        }
                    }
                }
                let mut begin = now as f64;
                if self.cap > 0.0 {
                    let gap = 1e6 / self.cap * slowed;
                    begin = begin.max(self.free_us - (self.burst - 1.0) * gap);
                    self.free_us = self.free_us.max(now as f64) + gap;
                }
                let due = (begin + took).round() as u64;
                let mut due = due.max(now + 1);
                if let Some(late) = self.late.as_mut() {
                    let end = late.from_us + late.stall_us;
                    if due >= late.from_us && (begin as u64) < end {
                        due = end + took.round() as u64;
                    }
                    if kind == 0 {
                        late.flying.push((now, due));
                    }
                }
                self.control.delay(token, due);
                if operation == Operation::Read {
                    self.flying.push((token, bytes as u64));
                }
            }
        }
        self.control.clear_capture();
    }
}

impl<O: Ops> Ops for Clocked<'_, O> {
    fn prepare(&mut self, request: Request) {
        self.ops.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let now = self.control.now();
        let get = request.op == Op::Get;
        if let (true, Some(late)) = (get, self.late.as_mut()) {
            if late.sheds(now, request.class) {
                late.shed_gets += 1;
                return Some(Outcome::Refused);
            }
            READ_DEADLINE.set(match late.deadline_us {
                0 => u64::MAX,
                deadline_us => now + deadline_us,
            });
        }
        let outcome = self.ops.start(id, request);
        READ_DEADLINE.set(u64::MAX);
        if let (true, None, Some(late)) = (get, outcome, self.late.as_mut()) {
            late.live.push(id);
        }
        self.delay_new();
        outcome
    }

    fn poll(&mut self) {
        let now = self.control.now();
        if self.control.ready(Stage::Post).is_empty() {
            let step = now.saturating_add(self.quantum_us);
            let due = self.control.next_due().map_or(step, |due| due.min(step));
            self.control.advance_to(due.max(now));
        }
        // The poll's work on the arrived commands precedes its submits, so the clock moves ahead of the poll; a command that falls due meanwhile is taken by the same poll and charged in the same way.
        loop {
            let mut fresh = false;
            for token in self.control.ready(Stage::Post) {
                if let Some(at) = self.flying.iter().position(|(flying, _)| *flying == token) {
                    let (_, bytes) = self.flying.swap_remove(at);
                    self.owed_ns += bytes as f64 * self.loop_ns.0 + self.loop_ns.1;
                    self.compare_ns += bytes as f64 * self.loop_ns.2;
                    fresh = true;
                }
            }
            let before = self.control.now();
            self.spend();
            if !fresh || self.control.now() == before {
                break;
            }
        }
        if self.late.is_some() {
            CLOCK.set(Some((self.control.now(), 0)));
        }
        self.ops.poll();
        CLOCK.set(None);
        self.delay_new();
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let half = self.compare_ns / 2.0;
        self.compare_ns = 0.0;
        self.owed_ns += half;
        self.spend();
        self.ops.settle(ended);
        if let Some(late) = self.late.as_mut() {
            late.live
                .retain(|id| ended.iter().all(|(ended, _)| ended != id));
        }
        self.delay_new();
        self.owed_ns += half;
        self.spend();
        if self.hold {
            let counts = self.control.flush_counts();
            let mut at = 0;
            while at < ended.len() {
                match ended[at].1 {
                    Outcome::Acked => {
                        let (id, outcome) = ended.swap_remove(at);
                        self.held.push((id, outcome, counts.taken));
                    }
                    _ => at += 1,
                }
            }
            let mut at = 0;
            while at < self.held.len() {
                match self.held[at].2 <= counts.covered {
                    true => {
                        let (id, outcome, _) = self.held.swap_remove(at);
                        ended.push((id, outcome));
                    }
                    false => at += 1,
                }
            }
        }
    }
}

fn quantile(values: &mut [u64], share: f64) -> f64 {
    values.sort_unstable();
    match values.is_empty() {
        true => f64::NAN,
        false => values[((share * values.len() as f64) as usize).min(values.len() - 1)] as f64,
    }
}

fn term(name: &str, default: Term) -> Term {
    let parsed = std::env::var(name).ok().and_then(|text| {
        let parts: Vec<f64> = text
            .split(',')
            .filter_map(|part| part.parse().ok())
            .collect();
        (parts.len() == 3).then(|| Term {
            base_us: parts[0],
            bytes_per_us: parts[1],
            sigma: parts[2],
        })
    });
    parsed.unwrap_or(default)
}

fn number(name: &str, default: u64) -> u64 {
    let read = std::env::var(name).ok().and_then(|text| text.parse().ok());
    read.unwrap_or(default)
}

/// While held, the fixture's Identify reports a volatile write cache; `hold(true)` also lets the profile's derivation take such a device. Dropping it returns both settings and the step's run cost to their defaults.
struct Reported;

impl Reported {
    fn hold(admitted: bool) -> Self {
        OUTSIDE_REPORTS_CACHE.set(true);
        OUTSIDE_COVERED.set(admitted);
        Self
    }
}

impl Drop for Reported {
    fn drop(&mut self) {
        OUTSIDE_REPORTS_CACHE.set(false);
        OUTSIDE_COVERED.set(false);
        OUTSIDE_RUN_COST.set(0);
        OUTSIDE_STEP_WAITS.set(false);
        OUTSIDE_EARLY_FROM.set(u64::MAX);
        OUTSIDE_BARRIER.set(false);
    }
}

/// Runs the device's own turns until its cache holds no step and owes none.
fn idle(control: &SimControl) {
    for _ in 0..4 {
        control.advance_to(control.now());
    }
}

fn since(now: FlushCounts, before: FlushCounts) -> FlushCounts {
    FlushCounts {
        steps: now.steps - before.steps,
        taken: now.taken - before.taken,
        covered: now.covered - before.covered,
        runs: now.runs - before.runs,
    }
}

/// The load, the steady tape and the saturation of a measured run through the cell's read and write paths, under the simulated device's clock. The device terms come from `OUTSIDE_PROBE_READ` and `OUTSIDE_PROBE_WRITE` (`base_us,bytes_per_us,sigma`); the owner loop takes no time on this clock.
#[test]
fn outside_probe_runs_the_phases_under_a_device_clock() {
    if !asked() {
        return;
    }
    let population = number("OUTSIDE_PROBE_KEYS", 4000);
    let rate = number("OUTSIDE_PROBE_RATE", 1200);
    let steady_s = number("OUTSIDE_PROBE_STEADY_S", 20);
    let saturation_s = number("OUTSIDE_PROBE_SECONDS", 10);
    let read = term(
        "OUTSIDE_PROBE_READ",
        Term {
            base_us: 280.0,
            bytes_per_us: 200.0,
            sigma: 0.12,
        },
    );
    let write = term(
        "OUTSIDE_PROBE_WRITE",
        Term {
            base_us: 450.0,
            bytes_per_us: 200.0,
            sigma: 0.12,
        },
    );
    let loop_ns = std::env::var("OUTSIDE_PROBE_LOOP_NS")
        .ok()
        .and_then(|text| {
            let parts: Vec<f64> = text
                .split(',')
                .filter_map(|part| part.parse().ok())
                .collect();
            (parts.len() == 3).then(|| (parts[0], parts[1], parts[2]))
        });
    let loop_ns: (f64, f64, f64) = loop_ns.unwrap_or((0.0, 0.0, 0.0));
    let only = std::env::var("OUTSIDE_PROBE_SHAPE").ok();
    let cache = std::env::var("OUTSIDE_PROBE_CACHE").ok();
    let flush = std::env::var("OUTSIDE_PROBE_FLUSH")
        .ok()
        .map_or((0, 0), |text| {
            let (cost, run) = text.split_once(',').expect("cost_us,run_us");
            (
                cost.parse().expect("a cost"),
                run.parse().expect("a run cost"),
            )
        });
    for (name, record) in shapes() {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let requests = rate * steady_s;
        let shape = shaped(population + requests / 10, record);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        let _reported = cache.as_ref().map(|_| Reported::hold(true));
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let control = rig.control().cloned().expect("an attached disk");
        let classes = shape.classes.clone();
        let local = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        control.clear_capture();
        if let Some(cache) = cache.as_deref() {
            // The zeroing and the open ran on the device's turns with steps of no duration. The clocked phases take the step's cost from here on.
            idle(&control);
            control.set_cache(CacheSetting {
                delivery: match cache {
                    "covered" | "gathered" | "barred" => Delivery::Covered,
                    "held" | "early" => Delivery::Early,
                    other => panic!("OUTSIDE_PROBE_CACHE={other}"),
                },
                cost: flush.0,
                ..REPORTED
            });
            OUTSIDE_RUN_COST.set(flush.1);
            OUTSIDE_STEP_WAITS.set(cache == "gathered");
            if cache == "barred" {
                let layout = shape.admitted().expect("an admitted layout");
                OUTSIDE_EARLY_FROM.set(layout.units * IO_UNIT as u64);
                OUTSIDE_BARRIER.set(true);
            }
        }
        let mut ops = Clocked {
            ops: local,
            control: &control,
            read,
            write,
            draws: Draws(SplitMix64::new(SEED)),
            quantum_us: number("OUTSIDE_PROBE_QUANTUM_US", 1).max(1),
            loop_ns,
            owed_ns: 0.0,
            compare_ns: 0.0,
            flying: Vec::new(),
            cap: number("OUTSIDE_PROBE_CAP", 0) as f64,
            burst: number("OUTSIDE_PROBE_BURST", 1).max(1) as f64,
            free_us: 0.0,
            slow: None,
            learning: false,
            hold: cache.as_deref() == Some("held"),
            held: Vec::new(),
            late: None,
        };
        let mut clock = || Some(control.now());
        let row = |op, key, offset_us| Row {
            offset_us,
            request: request(op, key),
        };
        let load: Vec<Row> = (0..population)
            .map(|key| row(Op::Fill, key, None))
            .collect();
        let mut filled = 0u64;
        let begin = control.now();
        let before = control.flush_counts();
        let end = run(
            &mut ops,
            &mut clock,
            (&load, &classes),
            Mode::Closed,
            bounds("load", true),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Acked);
                filled += sample.bytes;
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        let fill_throughput = filled as f64 / ((end - begin) as f64 / 1e6);
        let loaded = since(control.flush_counts(), before);
        let load_s = (end - begin) as f64 / 1e6;
        let mut draws = SplitMix64::new(SEED + 1);
        let mut misses = 0;
        let steady: Vec<Row> = (0..requests)
            .map(|at| {
                let offset_us = Some(at * 1_000_000 / rate);
                let draw = draws.next_u64();
                match draw.is_multiple_of(20) {
                    true => {
                        misses += 1;
                        row(Op::Get, population + misses - 1, offset_us)
                    }
                    false => row(Op::Get, (draw >> 8) % population, offset_us),
                }
            })
            .collect();
        let (mut hits, mut large, mut fills) = (Vec::new(), Vec::new(), Vec::new());
        let (mut own_small, mut own_large) = (Vec::new(), Vec::new());
        let before = control.flush_counts();
        let begin_us = control.now();
        let until_us = Some(begin_us + steady_s * 1_000_000);
        run(
            &mut ops,
            &mut clock,
            (&steady, &classes),
            Mode::Open { begin_us, until_us },
            bounds("steady", false),
            &mut |sample: Sample| {
                let took = sample.end_us - sample.intended_us;
                match (sample.op, sample.outcome) {
                    (Op::Get, Outcome::Hit) => {
                        hits.push(took);
                        if sample.key % 4 == 2 {
                            large.push(took);
                        }
                    }
                    (Op::Fill, Outcome::Acked) => {
                        fills.push(took);
                        match sample.key % 4 == 2 {
                            true => own_large.push(sample.end_us - sample.start_us),
                            false => own_small.push(sample.end_us - sample.start_us),
                        }
                    }
                    (Op::Get, Outcome::Miss) => {}
                    other => panic!("{other:?}"),
                }
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        let steadied = since(control.flush_counts(), before);
        let ms = |values: &mut [u64], share| quantile(values, share) / 1e3;
        println!(
            "PROBE shape={name} cache={cache:?} flush_us={flush:?} load_fills={population} load_s={load_s:.3} load_fills_per_s={:.1} load={loaded:?} steady={steadied:?} fill_small_own_p50_ms={:.3} fill_small_own_p99_ms={:.3} fill_large_own_p50_ms={:.3} fill_large_own_p99_ms={:.3}",
            population as f64 / load_s,
            ms(&mut own_small, 0.5),
            ms(&mut own_small, 0.99),
            ms(&mut own_large, 0.5),
            ms(&mut own_large, 0.99),
        );
        let scattered: Vec<Row> = (0..population)
            .map(|at| row(Op::Get, (at * 7919) % population, None))
            .collect();
        let mut hit_bytes = 0u64;
        let begin = control.now();
        let until_us = begin + saturation_s * 1_000_000;
        let end = run(
            &mut ops,
            &mut clock,
            (&scattered, &classes),
            Mode::Cycle { until_us },
            bounds("saturation", false),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Hit);
                hit_bytes += sample.bytes;
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        let hit_throughput = hit_bytes as f64 / ((end - begin) as f64 / 1e6);
        println!(
            "PROBE shape={name} read={read:?} write={write:?} loop_ns={loop_ns:?} cap={} burst={} rate={rate} hits={} fills={} hit_p50_ms={:.3} hit_p90_ms={:.3} hit_p99_ms={:.3} hit_large_p99_ms={:.3} fill_p99_ms={:.3} hit_throughput={hit_throughput:.0} fill_throughput={fill_throughput:.0}",
            number("OUTSIDE_PROBE_CAP", 0),
            number("OUTSIDE_PROBE_BURST", 1),
            hits.len(),
            fills.len(),
            ms(&mut hits, 0.5),
            ms(&mut hits, 0.9),
            ms(&mut hits, 0.99),
            ms(&mut large, 0.99),
            ms(&mut fills, 0.99),
        );
    }
}

/// The simulated device clock times the load and the open tape of gets. The tape requests key 1 every `max(1, OUTSIDE_SLOW_EVERY)` rows. When `OUTSIDE_SLOW_US` is positive, a pre-tape get of key 1 marks the starting device offset of its first captured read. The first `OUTSIDE_SLOW_MOST` later reads whose ranges contain that offset each take `OUTSIDE_SLOW_US` microseconds of device time. The case reports hit latency statistics for other keys, the number of completed gets of key 1, and the tape's cut status.
#[test]
fn outside_probe_runs_a_tape_over_a_slow_key() {
    if !asked() {
        return;
    }
    const SLOW_KEY: u64 = 1;
    let population = number("OUTSIDE_PROBE_KEYS", 4000);
    let rate = number("OUTSIDE_PROBE_RATE", 1200);
    let steady_s = number("OUTSIDE_PROBE_STEADY_S", 20);
    let slow_us = number("OUTSIDE_SLOW_US", 0);
    let every = number("OUTSIDE_SLOW_EVERY", 1000).max(1);
    let most = number("OUTSIDE_SLOW_MOST", u64::MAX);
    let read = term(
        "OUTSIDE_PROBE_READ",
        Term {
            base_us: 280.0,
            bytes_per_us: 200.0,
            sigma: 0.12,
        },
    );
    let write = term(
        "OUTSIDE_PROBE_WRITE",
        Term {
            base_us: 450.0,
            bytes_per_us: 200.0,
            sigma: 0.12,
        },
    );
    let only = std::env::var("OUTSIDE_PROBE_SHAPE").ok();
    for (name, record) in shapes() {
        if only.as_deref().is_some_and(|only| only != name) {
            continue;
        }
        let requests = rate * steady_s;
        let shape = shaped(population, record);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let control = rig.control().cloned().expect("an attached disk");
        let classes = shape.classes.clone();
        let local = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        control.clear_capture();
        let mut ops = Clocked {
            ops: local,
            control: &control,
            read,
            write,
            draws: Draws(SplitMix64::new(SEED)),
            quantum_us: 1,
            loop_ns: (0.0, 0.0, 0.0),
            owed_ns: 0.0,
            compare_ns: 0.0,
            flying: Vec::new(),
            cap: 0.0,
            burst: 1.0,
            free_us: 0.0,
            slow: (slow_us > 0).then_some(Slow {
                at: None,
                us: slow_us,
                most,
                begun: 0,
            }),
            learning: false,
            hold: false,
            held: Vec::new(),
            late: None,
        };
        let mut clock = || Some(control.now());
        let row = |op, key, offset_us| Row {
            offset_us,
            request: request(op, key),
        };
        let load: Vec<Row> = (0..population)
            .map(|key| row(Op::Fill, key, None))
            .collect();
        run(
            &mut ops,
            &mut clock,
            (&load, &classes),
            Mode::Closed,
            bounds("load", true),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Acked);
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        if ops.slow.is_some() {
            ops.learning = true;
            let mut ended = Vec::new();
            ended.extend(
                ops.start(u64::MAX, request(Op::Get, SLOW_KEY))
                    .map(|outcome| (u64::MAX, outcome)),
            );
            while ended.is_empty() {
                ops.step(&mut ended);
            }
            assert_eq!(ended[0].1, Outcome::Hit);
            assert!(ops.slow.is_some_and(|slow| slow.at.is_some()));
        }
        let mut draws = SplitMix64::new(SEED + 1);
        let tape: Vec<Row> = (0..requests)
            .map(|at| {
                let offset_us = Some(at * 1_000_000 / rate);
                let drawn = (draws.next_u64() >> 8) % population;
                let other = if drawn == SLOW_KEY {
                    SLOW_KEY + 1
                } else {
                    drawn
                };
                let key = if at % every == every - 1 {
                    SLOW_KEY
                } else {
                    other
                };
                row(Op::Get, key, offset_us)
            })
            .collect();
        let (mut others, mut slowed) = (Vec::new(), Vec::new());
        let begin_us = control.now();
        let until_us = Some(begin_us + steady_s * 1_000_000);
        let ended = run(
            &mut ops,
            &mut clock,
            (&tape, &classes),
            Mode::Open { begin_us, until_us },
            bounds("steady", false),
            &mut |sample: Sample| {
                assert_eq!((sample.op, sample.outcome), (Op::Get, Outcome::Hit));
                let took = sample.end_us - sample.intended_us;
                match sample.key == SLOW_KEY {
                    true => slowed.push(took),
                    false => others.push(took),
                }
                Ok(())
            },
        );
        let ms = |values: &mut [u64], share| quantile(values, share) / 1e3;
        println!(
            "SLOW shape={name} read={read:?} rate={rate} seconds={steady_s} slow_us={slow_us} every={every} most={most} tape={} others={} others_p50_ms={:.3} others_p90_ms={:.3} others_p99_ms={:.3} others_max_ms={:.3} slow_gets={} slow_p50_ms={:.3} span_s={:.3} cut={:?}",
            tape.len(),
            others.len(),
            ms(&mut others, 0.5),
            ms(&mut others, 0.9),
            ms(&mut others, 0.99),
            ms(&mut others, 1.0),
            slowed.len(),
            ms(&mut slowed, 0.5),
            (control.now() - begin_us) as f64 / 1e6,
            ended.err().map(|cut| cut.what),
        );
    }
}

struct Tape {
    shape: &'static str,
    population: u64,
    unloaded: u64,
    fresh_every: u64,
    rate: u64,
    steady_s: u64,
    from_us: u64,
    grace_s: u64,
    slots: u64,
    read: Term,
    write: Term,
    quantum_us: u64,
    cap: u64,
    burst: u64,
    seed: u64,
    large_per_mille: Option<u64>,
    late: Late,
}

#[derive(Debug)]
struct Seen {
    seconds: Vec<[u64; 6]>,
    sides: [[u64; 7]; 2],
    took: [Vec<u64>; 2],
    waited: [Vec<u64>; 2],
    late: Late,
    timed_out: u64,
    outstanding: usize,
    span_us: u64,
    cut: Option<String>,
    causes: Vec<(String, u64)>,
}

/// Loads `population - unloaded` keys, sets `late` with its `from_us` counted from the load's end, and runs an open tape of gets at `rate` for `steady_s` seconds. Every `fresh_every`th row asks for an unloaded key.
/// `Seen` holds six counts by a row's second and by its side of `from_us`: hits, gets that ended in an error, gets refused, misses, fills acknowledged and fills that ended otherwise. `sides` also holds the read commands of the gets that hit.
fn late_tape(tape: Tape) -> Seen {
    let Tape {
        population,
        unloaded,
        fresh_every,
        rate,
        steady_s,
        ..
    } = tape;
    let loaded = population - unloaded.min(population - 1);
    let (name, record) = shapes()
        .into_iter()
        .find(|(name, _)| *name == tape.shape)
        .expect("a shape of the probe's list");
    let shape = shaped(population, record);
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let classes = shape.classes.clone();
    let local = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    control.clear_capture();
    let mut ops = Clocked {
        ops: local,
        control: &control,
        read: tape.read,
        write: tape.write,
        draws: Draws(SplitMix64::new(tape.seed)),
        quantum_us: tape.quantum_us.max(1),
        loop_ns: (0.0, 0.0, 0.0),
        owed_ns: 0.0,
        compare_ns: 0.0,
        flying: Vec::new(),
        cap: tape.cap as f64,
        burst: tape.burst.max(1) as f64,
        free_us: 0.0,
        slow: None,
        learning: false,
        hold: false,
        held: Vec::new(),
        late: None,
    };
    let mut clock = || Some(control.now());
    let row = |op, key, offset_us| Row {
        offset_us,
        request: request(op, key),
    };
    let load: Vec<Row> = (0..loaded).map(|key| row(Op::Fill, key, None)).collect();
    run(
        &mut ops,
        &mut clock,
        (&load, &classes),
        Mode::Closed,
        bounds("load", true),
        &mut |sample: Sample| {
            assert_eq!(sample.outcome, Outcome::Acked);
            Ok(())
        },
    )
    .unwrap_or_else(|cut| panic!("{}", cut.what));
    let begin_us = control.now();
    let from_us = begin_us + tape.from_us;
    let large = u64::from(large_commands(name));
    TIMED_OUT.set(0);
    REFUSAL.take();
    ops.late = Some(Late {
        from_us,
        large,
        ..tape.late
    });
    let mut draws = SplitMix64::new(tape.seed + 1);
    let rows: Vec<Row> = (0..rate * steady_s)
        .map(|at| {
            let offset_us = Some(at * 1_000_000 / rate);
            let mut drawn = (draws.next_u64() >> 8) % loaded;
            if let Some(share) = tape.large_per_mille {
                let large = (draws.next_u64() >> 8) % 1000 < share;
                let class = match large {
                    true => 2,
                    false => [0, 1, 3][((draws.next_u64() >> 8) % 3) as usize],
                };
                drawn = (drawn - drawn % 4 + class).min(loaded - 1);
            }
            let fresh =
                fresh_every > 0 && loaded < population && at % fresh_every == fresh_every - 1;
            let key = match fresh {
                true => loaded + (at / fresh_every) % (population - loaded),
                false => drawn,
            };
            row(Op::Get, key, offset_us)
        })
        .collect();
    let mut seconds = vec![[0u64; 6]; steady_s as usize + 1];
    let mut sides = [[0u64; 7]; 2];
    let mut took: [Vec<u64>; 2] = [Vec::new(), Vec::new()];
    let mut waited: [Vec<u64>; 2] = [Vec::new(), Vec::new()];
    let mut limits = bounds("steady", false);
    limits.concurrency = NonZeroUsize::new(tape.slots.max(1) as usize).expect("a slot");
    limits.cut_us = begin_us + (steady_s + tape.grace_s) * 1_000_000;
    let until_us = Some(begin_us + steady_s * 1_000_000);
    let ended = run(
        &mut ops,
        &mut clock,
        (&rows, &classes),
        Mode::Open { begin_us, until_us },
        limits,
        &mut |sample: Sample| {
            let second = ((sample.intended_us - begin_us) / 1_000_000) as usize;
            let side = usize::from(sample.intended_us >= from_us);
            let column = match (sample.op, sample.outcome) {
                (Op::Get, Outcome::Hit) => 0,
                (Op::Get, Outcome::Error) => 1,
                (Op::Get, Outcome::Refused) => 2,
                (Op::Get, _) => 3,
                (_, Outcome::Acked) => 4,
                (_, _) => 5,
            };
            seconds[second.min(steady_s as usize)][column] += 1;
            sides[side][column] += 1;
            let span = sample.end_us - sample.intended_us;
            match column {
                0 => {
                    sides[side][6] += if sample.key % 4 == 2 { large } else { 1 };
                    took[side].push(span);
                }
                1 | 2 => waited[side].push(span),
                _ => {}
            }
            Ok(())
        },
    );
    let mut causes: Vec<(String, u64)> = Vec::new();
    for cause in REFUSAL.take() {
        match causes.iter_mut().find(|(known, _)| *known == cause) {
            Some((_, count)) => *count += 1,
            None => causes.push((cause, 1)),
        }
    }
    Seen {
        seconds,
        sides,
        took,
        waited,
        late: ops.late.take().expect("the run's plant"),
        timed_out: TIMED_OUT.get(),
        outstanding: control.outstanding(),
        span_us: control.now() - begin_us,
        cut: ended.err().map(|cut| cut.what),
        causes,
    }
}

/// The case prints what [`late_tape`] saw under the settings of the `OUTSIDE_PROBE_*` and `OUTSIDE_LATE_*` variables.
#[test]
fn outside_probe_runs_a_tape_over_a_disk_that_answers_late() {
    if !asked() {
        return;
    }
    let asked_shape = std::env::var("OUTSIDE_PROBE_SHAPE").unwrap_or_else(|_| "cell".to_owned());
    let (name, _) = shapes()
        .into_iter()
        .find(|(name, _)| *name == asked_shape)
        .expect("a shape of the probe's list");
    let (rate, steady_s) = (
        number("OUTSIDE_PROBE_RATE", 1200),
        number("OUTSIDE_PROBE_STEADY_S", 20),
    );
    let from_s = number("OUTSIDE_LATE_FROM_S", 5);
    let late = Late {
        slow_pct: number("OUTSIDE_LATE_SLOW_PCT", 100),
        stall_us: number("OUTSIDE_LATE_STALL_MS", 0) * 1000,
        stuck: [
            number("OUTSIDE_LATE_STUCK_READS", 0),
            number("OUTSIDE_LATE_STUCK_WRITES", 0),
        ],
        deadline_us: number("OUTSIDE_LATE_DEADLINE_MS", 0) * 1000,
        shed: number("OUTSIDE_LATE_SHED", 0) > 0,
        share: number("OUTSIDE_LATE_SHARE", 4).max(1),
        ..Late::default()
    };
    let plant = format!(
        "{:?}",
        (
            late.slow_pct,
            late.stall_us,
            late.stuck,
            late.deadline_us,
            late.shed
        )
    );
    let mut seen = late_tape(Tape {
        shape: name,
        population: number("OUTSIDE_PROBE_KEYS", 4000),
        unloaded: number("OUTSIDE_LATE_UNLOADED", 0),
        fresh_every: number("OUTSIDE_LATE_FRESH_EVERY", 0),
        rate,
        steady_s,
        from_us: from_s * 1_000_000,
        grace_s: number("OUTSIDE_LATE_GRACE_S", 3),
        slots: number("OUTSIDE_LATE_SLOTS", 64),
        read: term(
            "OUTSIDE_PROBE_READ",
            Term {
                base_us: 58.5,
                bytes_per_us: 2300.0,
                sigma: 0.12,
            },
        ),
        write: term(
            "OUTSIDE_PROBE_WRITE",
            Term {
                base_us: 12.0,
                bytes_per_us: 2000.0,
                sigma: 0.1,
            },
        ),
        quantum_us: number("OUTSIDE_PROBE_QUANTUM_US", 1),
        cap: number("OUTSIDE_PROBE_CAP", 0),
        burst: number("OUTSIDE_PROBE_BURST", 1),
        seed: number("OUTSIDE_LATE_SEED", SEED),
        large_per_mille: std::env::var("OUTSIDE_LATE_LARGE_PER_MILLE")
            .ok()
            .and_then(|text| text.parse().ok()),
        late,
    });
    let ms = |values: &mut [u64], share| quantile(values, share) / 1e3;
    for (side, word) in ["ahead", "behind"].into_iter().enumerate() {
        let [hits, errors, refused, misses, acked, unfilled, hit_reads] = seen.sides[side];
        println!(
            "LATE side={word} shape={name} rate={rate} seconds={steady_s} from_s={from_s} plant={plant} hits={hits} errors={errors} refused={refused} misses={misses} fills_acked={acked} fills_other={unfilled} reads={} writes={} hit_reads={hit_reads} hit_p50_ms={:.3} hit_p99_ms={:.3} hit_max_ms={:.3} wait_p50_ms={:.3} wait_max_ms={:.3}",
            seen.late.submits[side][0],
            seen.late.submits[side][1],
            ms(&mut seen.took[side], 0.5),
            ms(&mut seen.took[side], 0.99),
            ms(&mut seen.took[side], 1.0),
            ms(&mut seen.waited[side], 0.5),
            ms(&mut seen.waited[side], 1.0),
        );
    }
    println!(
        "LATE end shape={name} plant={plant} timed_out={} shed={} outstanding={} live={} span_s={:.3} cut={:?}",
        seen.timed_out,
        seen.late.shed_gets,
        seen.outstanding,
        seen.late.live.len(),
        seen.span_us as f64 / 1e6,
        seen.cut,
    );
    println!(
        "LATE causes shape={name} plant={plant} causes={:?}",
        seen.causes
    );
    for (second, counts) in seen.seconds.iter().enumerate() {
        println!("LATESEC second={second} plant={plant} counts={counts:?}");
    }
}

/// A tape of 2,000 gets in 1 s over 64 keys on the cell's composition, each get with a deadline of 5 ms, on a disk that never answers the first `stuck_reads` read commands and the first `stuck_writes` write commands. With `unloaded` above 0, that many keys are left unloaded and every fourth get asks for one of them.
fn stuck(stuck_reads: u64, stuck_writes: u64, unloaded: u64) -> Seen {
    late_tape(Tape {
        shape: "cell",
        population: 64,
        unloaded,
        fresh_every: if unloaded > 0 { 4 } else { 0 },
        rate: 2000,
        steady_s: 1,
        from_us: 0,
        grace_s: 1,
        slots: 64,
        read: Term {
            base_us: 58.5,
            bytes_per_us: 2300.0,
            sigma: 0.0,
        },
        write: Term {
            base_us: 12.0,
            bytes_per_us: 2000.0,
            sigma: 0.0,
        },
        quantum_us: 50,
        cap: 0,
        burst: 1,
        seed: SEED,
        large_per_mille: None,
        late: Late {
            slow_pct: 100,
            stuck: [stuck_reads, stuck_writes],
            deadline_us: 5000,
            share: 4,
            ..Late::default()
        },
    })
}

/// Four read commands the device never answers take the composition's four read commands: the device holds four commands at the tape's end, no get hits, and every get ends timed out, refused or with its command outstanding. With three such commands 1,900 or more of the other gets hit and none ends in an error.
#[test]
fn outside_probe_four_reads_the_device_never_answers_end_every_later_hit() {
    let four = stuck(4, 0, 0);
    let [hits, errors, refused, ..] = four.sides[1];
    assert_eq!((four.outstanding, hits), (4, 0), "{four:?}");
    assert_eq!(four.late.live.len(), 4, "{four:?}");
    assert_eq!(four.late.submits[1][0], 4, "{four:?}");
    assert!(errors > 0 && refused > 0, "{four:?}");
    assert_eq!(errors + refused + 4, 2000, "{four:?}");
    assert_eq!(four.timed_out, errors + 4, "{four:?}");
    assert_eq!(four.cut.as_deref(), Some("limit"), "{four:?}");
    let three = stuck(3, 0, 0);
    let [hits, errors, refused, ..] = three.sides[1];
    assert_eq!(
        (three.outstanding, three.late.live.len()),
        (3, 3),
        "{three:?}"
    );
    assert_eq!((hits + refused, errors), (1997, 0), "{three:?}");
    assert!(hits >= 1900, "{three:?}");
}

/// Four unanswered write commands occupy all fill slots and block every subsequent fill acknowledgment. With three unanswered writes, the storage retains fill capacity and acknowledges later fills.
#[test]
fn outside_probe_four_writes_the_device_never_answers_end_every_later_fill() {
    let four = stuck(0, 4, 32);
    let [hits, errors, refused, misses, acked, unfilled, _] = four.sides[1];
    assert_eq!((four.outstanding, acked), (4, 0), "{four:?}");
    assert_eq!((errors, refused), (0, 0), "{four:?}");
    assert!(hits >= 1500 && misses > 32 && unfilled > 0, "{four:?}");
    let full = |causes: &[(String, u64)]| {
        causes
            .iter()
            .find(|(cause, _)| cause == "BeginFillSlotsFull")
            .map_or(0, |(_, count)| *count)
    };
    assert!(full(&four.causes) > 0, "{four:?}");
    let three = stuck(0, 3, 32);
    let acked = three.sides[1][4];
    assert_eq!(
        (three.outstanding, full(&three.causes)),
        (3, 0),
        "{three:?}"
    );
    assert!(acked >= 25, "{three:?}");
}

/// The case loads the population, starts 64 gets on a disk that never answers its first `OUTSIDE_LATE_STUCK_READS` read commands, and then runs the cell's clean stop and its open. It prints the commands the device holds ahead of the stop and behind it, the stop's end, the open's kind and the outcome of one get behind the open.
#[test]
fn outside_probe_stops_and_opens_behind_reads_the_device_never_answers() {
    if !asked() {
        return;
    }
    let keys = number("OUTSIDE_PROBE_KEYS", 400);
    let stuck_reads = number("OUTSIDE_LATE_STUCK_READS", 4);
    let shape = shaped(keys, None);
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let classes = shape.classes.clone();
    let mut tally = [0u64; 5];
    {
        let local = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        control.clear_capture();
        let mut ops = Clocked {
            ops: local,
            control: &control,
            read: Term {
                base_us: 58.5,
                bytes_per_us: 2300.0,
                sigma: 0.0,
            },
            write: Term {
                base_us: 12.0,
                bytes_per_us: 2000.0,
                sigma: 0.0,
            },
            draws: Draws(SplitMix64::new(SEED)),
            quantum_us: 50,
            loop_ns: (0.0, 0.0, 0.0),
            owed_ns: 0.0,
            compare_ns: 0.0,
            flying: Vec::new(),
            cap: 0.0,
            burst: 1.0,
            free_us: 0.0,
            slow: None,
            learning: false,
            hold: false,
            held: Vec::new(),
            late: None,
        };
        let mut clock = || Some(control.now());
        let load: Vec<Row> = (0..keys)
            .map(|key| Row {
                offset_us: None,
                request: request(Op::Fill, key),
            })
            .collect();
        run(
            &mut ops,
            &mut clock,
            (&load, &classes),
            Mode::Closed,
            bounds("load", true),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Acked);
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        ops.late = Some(Late {
            from_us: control.now(),
            slow_pct: 100,
            stuck: [stuck_reads, 0],
            deadline_us: 5000,
            share: 4,
            large: 15,
            ..Late::default()
        });
        let mut ended = Vec::new();
        for id in 0..64 {
            ended.extend(
                ops.start(id, request(Op::Get, id % keys))
                    .map(|outcome| (id, outcome)),
            );
            for _ in 0..40 {
                ops.step(&mut ended);
            }
        }
        for _ in 0..400 {
            ops.step(&mut ended);
        }
        for (_, outcome) in ended {
            tally[match outcome {
                Outcome::Hit => 0,
                Outcome::Miss => 1,
                Outcome::Acked => 2,
                Outcome::Refused => 3,
                Outcome::Error | Outcome::Mismatched => 4,
            }] += 1;
        }
    }
    let before = control.outstanding();
    let mut turns = 0u64;
    let stopped = super::owner::clean_stop(&mut rig, tenure, &mut || {
        turns += 1;
        match turns > 1_000_000 {
            true => Err(super::owner::Cut::new("the probe's bound on the stop")),
            false => Ok(()),
        }
    });
    let stop = stopped.as_ref().map(|_| ()).map_err(|cut| cut.what.clone());
    println!(
        "STOP stuck={stuck_reads} gets_hit={} gets_refused={} gets_error={} outstanding_ahead={before} stop={stop:?} turns={turns}",
        tally[0], tally[3], tally[4]
    );
    if stopped.is_err() {
        return;
    }
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let opened = rig.control().cloned().expect("an attached disk");
    println!(
        "OPEN stuck={stuck_reads} open={:?} cut={:?} outstanding_behind={}",
        record.open,
        record.cut,
        opened.outstanding()
    );
    let Some(mut tenure) = tenure else {
        return;
    };
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let (outcome, _) = one(&mut ops, &opened, 0, request(Op::Get, 2));
    println!("GET stuck={stuck_reads} behind the open: {outcome:?}");
}

/// The load's device writes in submit order cover one span of the device with no hole, and under a shape of one command an object each write begins where the write submitted before it ended. The case prints how many writes follow the one before them and how many begin at the end of one of the last eight distinct runs, the closed loop's concurrency.
#[test]
fn outside_probe_prints_the_order_of_the_loads_writes() {
    let keys = number("OUTSIDE_PROBE_KEYS", 800);
    for (name, record) in shapes() {
        let shape = shaped(keys, record);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let control = rig.control().cloned().expect("an attached disk");
        let classes = shape.classes.clone();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        control.clear_capture();
        let origin = Instant::now();
        let mut clock = move || Some(origin.elapsed().as_micros() as u64);
        let load: Vec<Row> = (0..keys)
            .map(|key| Row {
                offset_us: None,
                request: request(Op::Fill, key),
            })
            .collect();
        run(
            &mut ops,
            &mut clock,
            (&load, &classes),
            Mode::Closed,
            bounds("load", true),
            &mut |sample: Sample| {
                assert_eq!(sample.outcome, Outcome::Acked);
                Ok(())
            },
        )
        .unwrap_or_else(|cut| panic!("{}", cut.what));
        let capture = control.capture();
        assert!(!capture.overflow, "the capture holds every write");
        let writes: Vec<(u64, u64)> = capture
            .events
            .iter()
            .filter_map(|event| match event {
                Captured::Submitted {
                    operation: Operation::Write,
                    device,
                    ..
                } => Some((device.start(), device.end())),
                _ => None,
            })
            .collect();
        let follows = writes
            .windows(2)
            .filter(|pair| pair[1].0 == pair[0].1)
            .count();
        let mut tails: Vec<u64> = Vec::new();
        let (mut continued, mut runs) = (0, 0);
        for &(start, end) in &writes {
            match tails.iter().position(|&tail| tail == start) {
                Some(at) => {
                    continued += 1;
                    tails.remove(at);
                }
                None => runs += 1,
            }
            tails.push(end);
            if tails.len() > 8 {
                tails.remove(0);
            }
        }
        let ascending = writes
            .windows(2)
            .filter(|pair| pair[1].0 >= pair[0].0)
            .count();
        let (low, high) = writes.iter().fold((u64::MAX, 0), |span, &(start, end)| {
            (span.0.min(start), span.1.max(end))
        });
        let bytes: u64 = writes.iter().map(|&(start, end)| end - start).sum();
        assert_eq!(
            bytes,
            high - low,
            "{name}: the load's writes cover one span"
        );
        if large_commands(name) == 1 {
            assert_eq!(follows + 1, writes.len(), "{name}: one run of writes");
        }
        println!(
            "PROBE shape={name} load_writes={} bytes={bytes} span={low}..{high} follows_previous={follows} continues_one_of_eight={continued} runs={runs} ascending_steps={ascending}",
            writes.len()
        );
        for (at, &(start, end)) in writes.iter().take(24).enumerate() {
            println!(
                "PROBE shape={name} write {at}: start={start} len={}",
                end - start
            );
        }
    }
}

/// The word-wise compare and the slice-wise compare give one answer for every split of a 41-byte pattern into three pieces and every changed byte of it, and that answer is whether the bytes are the pattern's.
#[test]
fn outside_probe_both_compares_agree_on_every_split_and_changed_byte() {
    let bytes = content(SEED, 3, 1, 41);
    for first in 0..=bytes.len() {
        for second in first..=bytes.len() {
            for changed in (0..bytes.len()).map(Some).chain([None]) {
                let mut probe = bytes.clone();
                if let Some(at) = changed {
                    probe[at] ^= 0x40;
                }
                let pieces = [&probe[..first], &probe[first..second], &probe[second..]];
                let mut pattern = Pattern::new(SEED, 3, 1);
                let mut slicewise = Slicewise::new(SEED, 3, 1);
                let by_words = pieces
                    .iter()
                    .fold(true, |all, piece| all & pattern.matches(piece));
                let by_slices = pieces
                    .iter()
                    .fold(true, |all, piece| all & slicewise.matches(piece));
                assert_eq!(by_words, by_slices, "{first} {second} {changed:?}");
                assert_eq!(by_words, changed.is_none(), "{first} {second} {changed:?}");
            }
        }
    }
}

/// A clean stop and the warm open behind it, by population: the device commands each issues, read from the device's counts, with the open's read bytes where the capture holds every command. The case runs where `OUTSIDE_PROBE` is set.
#[test]
fn outside_probe_counts_the_stop_and_the_warm_open() {
    if !asked() {
        return;
    }
    let populations = [
        number("OUTSIDE_PROBE_KEYS", 1000),
        2 * number("OUTSIDE_PROBE_KEYS", 1000),
        4 * number("OUTSIDE_PROBE_KEYS", 1000),
    ];
    for (name, record) in shapes() {
        if !matches!(name, "cell" | "buf256k") {
            continue;
        }
        for keys in populations {
            let shape = shaped(keys, record);
            let scratch = Scratch::new();
            let arena = shape.arena(TestPlatform::heap(4096));
            let mut rig = Sim::shaped(&arena, &shape);
            super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
            let storages = Storages::default();
            let (record, tenure) =
                open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
            let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
            let loaded = rig.control().cloned().expect("an attached disk");
            let classes = shape.classes.clone();
            {
                let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
                let origin = Instant::now();
                let mut clock = move || Some(origin.elapsed().as_micros() as u64);
                let load: Vec<Row> = (0..keys)
                    .map(|key| Row {
                        offset_us: None,
                        request: request(Op::Fill, key),
                    })
                    .collect();
                run(
                    &mut ops,
                    &mut clock,
                    (&load, &classes),
                    Mode::Closed,
                    bounds("load", true),
                    &mut |sample: Sample| {
                        assert_eq!(sample.outcome, Outcome::Acked);
                        Ok(())
                    },
                )
                .unwrap_or_else(|cut| panic!("{}", cut.what));
            }
            let before = (
                loaded.accepted(Operation::Read),
                loaded.accepted(Operation::Write),
            );
            super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
                .unwrap_or_else(|cut| panic!("{}", cut.what));
            let stop = (
                loaded.accepted(Operation::Read) - before.0,
                loaded.accepted(Operation::Write) - before.1,
            );
            let storages = Storages::default();
            let (record, tenure) =
                open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
            let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
            assert_eq!(record.open, Opened::Warm, "{record:?}");
            let opened = rig.control().cloned().expect("an attached disk");
            let reads = opened.accepted(Operation::Read);
            let writes = opened.accepted(Operation::Write);
            let capture = opened.capture();
            let read_bytes: u64 = capture
                .events
                .iter()
                .filter_map(|event| match event {
                    Captured::Submitted {
                        operation: Operation::Read,
                        device,
                        ..
                    } => Some(device.end() - device.start()),
                    _ => None,
                })
                .sum();
            let (mut outstanding, mut most) = (0usize, 0usize);
            for event in &capture.events {
                match event {
                    Captured::Submitted { .. } => outstanding += 1,
                    Captured::Delivered { .. } => outstanding = outstanding.saturating_sub(1),
                }
                most = most.max(outstanding);
            }
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
            let (outcome, _) = one(&mut ops, &opened, 0, request(Op::Get, 2));
            assert_eq!(outcome, Outcome::Hit);
            println!(
                "PROBE shape={name} keys={keys} stop_reads={} stop_writes={} open_reads={reads} open_writes={writes} open_read_bytes={read_bytes} open_most_outstanding={most} capture_whole={}",
                stop.0, stop.1, !capture.overflow
            );
        }
    }
}

/// Starts `request` and steps the executor for at most `most` turns; `None` where the request has not ended by then.
fn tried(ops: &mut impl Ops, id: u64, request: Request, most: u32) -> Option<Outcome> {
    let mut ended = Vec::new();
    ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
    let mut rounds = 0;
    while ended.is_empty() && rounds < most {
        rounds += 1;
        ops.poll();
        ops.settle(&mut ended);
    }
    ended.first().map(|ended| ended.1)
}

/// Loads a population, optionally stops clean and opens warm, then makes the device fail every write. It prints what gets, one fill and one invalidation then read, how a clean stop or a plain stop ends, how the next open ends, and what gets read behind it.
#[test]
fn outside_probe_stops_and_opens_a_disk_that_takes_no_write() {
    if !asked() {
        return;
    }
    let keys = number("OUTSIDE_PROBE_KEYS", 2000);
    let hit = |ops: &mut dyn FnMut(u64) -> Option<Outcome>, range: std::ops::Range<u64>| {
        range.filter(|&key| ops(key) == Some(Outcome::Hit)).count()
    };
    for (sticky, earlier, mutate, clean) in [
        (true, false, false, true),
        (true, false, true, true),
        (true, false, true, false),
        (true, true, false, true),
        (true, true, false, false),
        (true, true, true, true),
        (true, true, true, false),
        (false, false, true, true),
        (false, true, true, true),
        (false, true, true, false),
    ] {
        let shape = shaped(keys, None);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let storages = [
            Storages::default(),
            Storages::default(),
            Storages::default(),
        ];
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages[0], &mut || {
            Ok(())
        });
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let classes = shape.classes.clone();
        {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
            for key in 0..keys {
                let filled = tried(&mut ops, key, request(Op::Fill, key), 65536);
                assert_eq!(filled, Some(Outcome::Acked), "fill {key}");
            }
        }
        if earlier {
            super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
                .unwrap_or_else(|cut| panic!("{}", cut.what));
            let (record, opened) =
                open(&mut rig, scratch.path(), &shape, &storages[1], &mut || {
                    Ok(())
                });
            assert_eq!(record.open, Opened::Warm, "{record:?}");
            tenure = opened.expect("a warm tenure");
        }
        UNWRITABLE.with(|unwritable| unwritable.borrow_mut().sticky = sticky);
        REFUSAL.with(|refusal| refusal.borrow_mut().clear());
        let (before, fill, invalidated, gone, after) = {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
            let mut id = 1 << 20;
            let mut get = |key: u64| {
                id += 1;
                tried(&mut ops, id, request(Op::Get, key), 65536)
            };
            let before = hit(&mut get, 0..40);
            let (mut fill, mut invalidated, mut gone) = (None, None, None);
            if mutate {
                fill = tried(&mut ops, 1 << 30, request(Op::Fill, keys + 1), 65536);
                invalidated = tried(&mut ops, (1 << 30) + 1, request(Op::Invalidate, 3), 65536);
                gone = tried(&mut ops, (1 << 30) + 2, request(Op::Get, 3), 65536);
            }
            let mut id = 1 << 21;
            let mut get = |key: u64| {
                id += 1;
                tried(&mut ops, id, request(Op::Get, key), 65536)
            };
            let after = hit(&mut get, 40..80);
            (before, fill, invalidated, gone, after)
        };
        let refused = UNWRITABLE.with(|unwritable| unwritable.borrow().refused);
        let causes = REFUSAL.with(|refusal| std::mem::take(&mut *refusal.borrow_mut()));
        let stopped = match clean {
            true => super::owner::clean_stop(&mut rig, tenure, &mut || Ok(())).map(|_| ()),
            false => super::owner::stop(&mut rig, tenure),
        };
        let stop_refused = UNWRITABLE.with(|unwritable| unwritable.borrow().refused) - refused;
        let (record, opened) = open(&mut rig, scratch.path(), &shape, &storages[2], &mut || {
            Ok(())
        });
        let open_refused =
            UNWRITABLE.with(|unwritable| unwritable.borrow().refused) - refused - stop_refused;
        let served = opened.map(|mut tenure| {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
            let mut id = 1 << 22;
            let mut get = |key: u64| {
                id += 1;
                tried(&mut ops, id, request(Op::Get, key), 65536)
            };
            hit(&mut get, 0..80)
        });
        println!(
            "RO keys={keys} fails_writes={sticky} earlier_checkpoint={earlier} mutate={mutate} clean_stop={clean} hits_before={before}/40 fill={fill:?} fill_refusals={causes:?} invalidate={invalidated:?} get_invalidated={gone:?} hits_after={after}/40 refused_writes_serving={refused} stop={:?} refused_writes_stop={stop_refused} open={:?} reason_code={} reason={:?} fallback={} owner_file={} cut={:?} refused_writes_open={open_refused} hits_behind_open={served:?}/80",
            stopped.as_ref().map_err(|cut| cut.what.clone()),
            record.open,
            record.reason_code,
            record.reason,
            record.fallback,
            record.owner_file,
            record.cut.as_ref().map(|cut| cut.what.clone()),
        );
        UNWRITABLE.with(|unwritable| *unwritable.borrow_mut() = Default::default());
    }
}

/// Sets `setting` on each driver `rig` hands out and returns the controls of those drivers in order.
fn cached(
    rig: &mut Sim<'_>,
    setting: CacheSetting,
) -> std::rc::Rc<std::cell::RefCell<Vec<SimControl>>> {
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let list = std::rc::Rc::clone(&seen);
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            control.set_cache(setting);
            list.borrow_mut().push(control.clone());
        }
    }));
    seen
}

/// One row of the covered run: an operation's write commands, its device round trips and the flush steps that ended during it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flushed {
    writes: u32,
    rounds: u32,
    steps: u64,
}

fn flushed(
    ops: &mut impl Ops,
    control: &SimControl,
    id: u64,
    request: Request,
) -> (Outcome, Flushed) {
    let before = control.flush_counts();
    let (outcome, counted) = one(ops, control, id, request);
    let steps = control.flush_counts().steps - before.steps;
    let Counted { writes, rounds, .. } = counted;
    (
        outcome,
        Flushed {
            writes,
            rounds,
            steps,
        },
    )
}

/// The cell's steps on a disk whose Identify reports a volatile write cache. The zeroing is refused as the cell records it. With the derivation's test setting the simulated disk holds each write's success completion until a flush step covers the write, and the zeroing, the cold open, a fill and a hit of each class, a load at the workload's concurrency, the clean stop and the warm open end as they do on a disk with no cache. The case holds the write commands and the flush steps of a fill of each class under three shapes, and prints the steps of the other phases.
#[test]
fn outside_probe_a_disk_that_reports_a_cache_runs_the_cell_behind_flush_steps() {
    for (name, record) in shapes() {
        if !matches!(name, "cell" | "ahead7" | "buf256k") {
            continue;
        }
        let keys = number("OUTSIDE_COVERED_KEYS", 64).max(8);
        let shape = shaped(keys, record);
        {
            let _reported = Reported::hold(false);
            let scratch = Scratch::new();
            let arena = shape.arena(TestPlatform::heap(4096));
            let mut rig = Sim::shaped(&arena, &shape);
            let refused = super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(()));
            assert_eq!(
                refused.map_err(|cut| cut.what),
                Err("profile Ineligible(VolatileWriteCache)".to_owned()),
                "{name}"
            );
        }
        let _reported = Reported::hold(true);
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        let seen = cached(&mut rig, REPORTED);
        super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
        let zeroed = seen.borrow()[0].flush_counts();
        let zero_writes = seen.borrow()[0].accepted(Operation::Write);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        assert_eq!(record.open, Opened::Cold, "{record:?}");
        let control = rig.control().cloned().expect("an attached disk");
        let opened = control.flush_counts();
        let classes = shape.classes.clone();
        let large = large_commands(name);
        // The depth-8 cell table holds four fill writes at a time, so a 15-write fill needs four flush steps. The wider tables fit a large fill in one step.
        let (large_steps, large_rounds) = match name {
            "cell" => (4, 9),
            "ahead7" => (1, 4),
            _ => (1, 3),
        };
        {
            let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
            for key in 0..8u64 {
                let (outcome, row) = flushed(&mut ops, &control, key, request(Op::Fill, key));
                assert_eq!(outcome, Outcome::Acked);
                let expected = match key % 4 {
                    2 => Flushed {
                        writes: large,
                        rounds: large_rounds,
                        steps: large_steps,
                    },
                    _ => Flushed {
                        writes: 1,
                        rounds: 3,
                        steps: 1,
                    },
                };
                assert_eq!(row, expected, "{name} fill {key}");
                println!("COVERED shape={name} op=fill class={} {row:?}", key % 4);
            }
            for key in 0..8u64 {
                let (outcome, row) = flushed(&mut ops, &control, 100 + key, request(Op::Get, key));
                assert_eq!(outcome, Outcome::Hit);
                assert_eq!((row.writes, row.steps), (0, 0), "{name} get {key} {row:?}");
            }
            let before = control.flush_counts();
            let origin = Instant::now();
            let mut clock = move || Some(origin.elapsed().as_micros() as u64);
            let load: Vec<Row> = (8..keys)
                .map(|key| Row {
                    offset_us: None,
                    request: request(Op::Fill, key),
                })
                .collect();
            run(
                &mut ops,
                &mut clock,
                (&load, &classes),
                Mode::Closed,
                bounds("load", true),
                &mut |sample: Sample| {
                    assert_eq!(sample.outcome, Outcome::Acked);
                    Ok(())
                },
            )
            .unwrap_or_else(|cut| panic!("{}", cut.what));
            let loaded = since(control.flush_counts(), before);
            println!("COVERED shape={name} op=load fills={} {loaded:?}", keys - 8);
            if keys == 64 {
                let (steps, writes) = match name {
                    "cell" => (63, 252),
                    "ahead7" => (24, 252),
                    _ => (7, 56),
                };
                assert_eq!((loaded.steps, loaded.taken), (steps, writes), "{name} load");
            }
        }
        assert_eq!(
            zeroed.steps, zero_writes as u64,
            "{name}: one zeroing write a step"
        );
        let before = control.flush_counts();
        let stop_writes = control.accepted(Operation::Write);
        super::owner::clean_stop(&mut rig, tenure, &mut || Ok(()))
            .unwrap_or_else(|cut| panic!("{}", cut.what));
        let stopped = since(control.flush_counts(), before);
        let stop_writes = control.accepted(Operation::Write) - stop_writes;
        assert_eq!(
            stopped.steps, stop_writes as u64,
            "{name}: one stop write a step"
        );
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        assert_eq!(record.open, Opened::Warm, "{record:?}");
        let warm = rig.control().cloned().expect("an attached disk");
        let warmed = warm.flush_counts();
        let mut ops = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
        for key in 0..keys {
            let (outcome, row) = flushed(&mut ops, &warm, 1000 + key, request(Op::Get, key));
            assert_eq!(
                outcome,
                Outcome::Hit,
                "{name} key {key} behind the warm open"
            );
            assert_eq!(row.steps, 0, "{name} get {key} {row:?}");
        }
        println!(
            "COVERED shape={name} zero_writes={zero_writes} zero={zeroed:?} cold_open={opened:?} stop_writes={stop_writes} stop={stopped:?} warm_open={warmed:?} drivers={}",
            seen.borrow().len()
        );
    }
}
