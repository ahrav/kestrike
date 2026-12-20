//! The probe issues fills and gets at configured rates and totals disk service time by command region.

use std::cell::Cell;
use std::rc::Rc;

use super::super::ops::{JOURNALED, REFUSAL};
use super::super::owner::{DELTA, HEADROOM};
use super::*;
use crate::failover::records::{Suffix, delta_blocks};
use crate::storage::outside_arm::{SPAN, job, scattered};
use crate::storage::recovery::suffix::SuffixLimits;
use crate::storage::{IO_UNIT, Maintained, Storage, WorkBudget};

struct Kept<'s, O> {
    ops: O,
    storage: &'s Storage<TestPlatform>,
    control: SimControl,
    ticks: Rc<Cell<u64>>,
    pace: Rc<Cell<u64>>,
    journaled: bool,
    maintained: bool,
    evicted: Rc<Cell<u64>>,
}

impl<O: Ops> Kept<'_, O> {
    fn turn(&mut self) {
        if self.journaled {
            let now = self.control.now().saturating_mul(1_000);
            let ticks = (self.ticks.get() + self.pace.get()).max(now);
            self.ticks.set(ticks);
            self.storage.platform.ticks(&[Some(ticks)]);
            let _ = self.storage.with_suffix(|log| {
                log.certified(log.durable());
                log.extend(u64::MAX);
            });
        }
        if self.maintained {
            let mut work = WorkBudget::new(1 << 20);
            if let Ok(Maintained::Open(report)) = self.storage.maintain(&mut work) {
                self.evicted.set(self.evicted.get() + report.evicted as u64);
            }
        }
    }
}

impl<O: Ops> Ops for Kept<'_, O> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.turn();
        self.ops.start(id, request)
    }

    fn poll(&mut self) {
        self.turn();
        self.ops.poll();
    }

    fn failed(&self) -> Option<String> {
        self.ops.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.ops.settle(ended);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Form {
    reach: f64,
    flush_ns: Option<u64>,
    fills_s: f64,
    gets_s: f64,
    seconds: f64,
    full: Option<u64>,
    apart: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    commands: u64,
    moves: u64,
    us: f64,
}

const PREFIX: usize = 0;
const DELTAS: usize = 1;
const WRITES: usize = 2;
const READS: usize = 3;

#[derive(Debug, Clone, Default)]
struct Line {
    loaded: u64,
    fills: u64,
    acked: u64,
    refused: u64,
    gets: u64,
    hits: u64,
    turned: u64,
    evicted: u64,
    get_p50_us: f64,
    get_p99_us: f64,
    get_mean_us: f64,
    stretch: f64,
    prefix_share: f64,
    fill_mean_us: f64,
    fill_p99_us: f64,
    span_us: f64,
    sums: [Sum; 4],
    most_writes: usize,
    causes: std::collections::BTreeMap<String, u64>,
}

fn one<O: Ops>(armed: &mut Armed<'_, O>, id: u64, request: Request) -> Outcome {
    let on = std::mem::replace(&mut armed.on, false);
    let (mut ended, mut ranges) = (Vec::new(), Vec::new());
    ended.extend(armed.ops.start(id, request).map(|outcome| (id, outcome)));
    armed.absorb(&mut ranges);
    let mut turns = 0u32;
    while ended.is_empty() {
        armed.ops.poll();
        armed.absorb(&mut ranges);
        armed.ops.settle(&mut ended);
        armed.absorb(&mut ranges);
        turns += 1;
        assert!(turns < 1 << 20, "{request:?}");
    }
    armed.on = on;
    ended[0].1
}

fn arrivals(draws: &mut SplitMix64, a_second: f64, count: u64) -> Vec<f64> {
    let mut at = 0.0;
    (0..count)
        .map(|_| {
            let unit = ((draws.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
            at += -unit.ln() * 1e6 / a_second;
            at
        })
        .collect()
}

fn played(form: Form, objects: u64, record: Option<&str>, terms: Terms, seed: u64) -> Line {
    let fills = (form.fills_s * form.seconds).round() as u64;
    let gets = (form.gets_s * form.seconds).round() as u64;
    BUDGET.with(|budget| budget.set(Some(RAISED)));
    GUARD.with(|guard| guard.set(Some(RAISED)));
    let blocks = (2 * fills + 2048).next_power_of_two();
    DELTA.with(|delta| delta.set(Some(blocks)));
    HEADROOM.with(|headroom| headroom.set(form.full.map(|allowance| (1, allowance))));
    let mut shape = shape_of(1, objects + fills, record);
    if form.full.is_some() {
        shape.keys = 4 * (objects + fills) + 16;
        let prefix = shape.layout().expect("a layout").units * 4096;
        shape.bytes = (prefix + objects * EXTENT).next_multiple_of(1 << 20);
    }
    let scratch = Scratch::new();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &shape);
    super::super::owner::zero(&mut rig, scratch.path(), &shape, &mut || Ok(())).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let storage = tenure.volume().storage();
    let layout = shape.admitted().expect("an admitted layout");
    let payload_first = layout.units * IO_UNIT as u64;
    let delta_first = payload_first - delta_blocks(&layout) * IO_UNIT as u64;
    if let Some(flush_ns) = form.flush_ns {
        let limits = SuffixLimits {
            flush_ns,
            queue_blocks: setting("OUTSIDE_JARM_QUEUE", 8),
            oldest_ns: 1 << 50,
            uncertified: 64,
        };
        let opened = storage.with_suffix_attached(|log, attached| {
            let (write, pair) = attached.expect("an attached tenure");
            log.seals(write);
            let (shard, session) = pair.expect("an attached pair");
            let own = Suffix {
                session,
                start: 0,
                certified: 0,
                end: blocks,
            };
            let identity = (crate::storage::Crc32c::detect(), shard);
            log.open(identity, (limits, &layout), own, 0)
        });
        assert_eq!(opened.ok(), Some(true), "the suffix log opens");
        JOURNALED.with(|journaled| journaled.set(true));
    }
    let classes = shape.classes.clone();
    let local = Local::new(&mut rig, &mut tenure, SEED, &classes).expect("a reader");
    let evicted = Rc::new(Cell::new(0));
    let (ticks, pace) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let kept = Kept {
        ops: local,
        storage,
        control: control.clone(),
        ticks: ticks.clone(),
        pace: pace.clone(),
        journaled: form.flush_ns.is_some(),
        maintained: form.full.is_some(),
        evicted: evicted.clone(),
    };
    let used = match form.full {
        None => payload_first + (objects + fills) * EXTENT,
        Some(_) => shape.bytes,
    };
    let stretch = match form.reach > 0.0 {
        true => form.reach / used as f64,
        false => 1.0,
    };
    let mut armed = Armed::new(kept, &control, terms, stretch);
    if form.apart {
        armed.apart = (delta_first, payload_first);
    }
    let mut loaded = 0u64;
    while match form.full {
        None => loaded < objects,
        Some(_) => evicted.get() < objects / 4,
    } {
        let mut refusals = 0u32;
        loop {
            match one(&mut armed, loaded, request(Op::Fill, loaded)) {
                Outcome::Acked => break,
                Outcome::Refused if refusals < 4096 => {
                    refusals += 1;
                    ticks.set(ticks.get() + form.flush_ns.unwrap_or(1));
                    armed.on = false;
                    armed.quiesce(&mut Vec::new(), &mut Vec::new());
                    armed.on = true;
                }
                other => panic!(
                    "fill {loaded}: {other:?} behind {refusals} refusals, the last by {:?}",
                    REFUSAL.with(|refusal| refusal.borrow().last().cloned())
                ),
            }
        }
        loaded += 1;
        assert!(loaded < 4 * objects, "no eviction in {loaded} fills");
    }
    pace.set(0);
    armed.reach((ticks.get() / 1_000) as f64 + 1e7);
    armed.on = false;
    armed.quiesce(&mut Vec::new(), &mut Vec::new());
    armed.on = true;
    if form.flush_ns.is_some() {
        armed.due = Some(Box::new(move || {
            let due = storage.with_suffix(|log| log.due()).ok().flatten()?;
            Some(due as f64 / 1e3)
        }));
    }
    let mut draws = SplitMix64::new(seed);
    let starts = arrivals(&mut draws, form.fills_s, fills).into_iter();
    let mut tape: Vec<Start> = (starts.enumerate())
        .map(|(at, at_us)| Start {
            at_us,
            request: request(Op::Fill, loaded + at as u64),
        })
        .collect();
    for at_us in arrivals(&mut draws, form.gets_s, gets) {
        let key = match form.full {
            None => draws.next_u64() % loaded,
            Some(_) => loaded - 1 - draws.next_u64() % (objects / 4).max(1),
        };
        tape.push(Start {
            at_us,
            request: request(Op::Get, key),
        });
    }
    tape.sort_by(|left, right| left.at_us.total_cmp(&right.at_us));
    REFUSAL.with(|refusal| refusal.borrow_mut().clear());
    let (before, base) = (evicted.get(), armed.now);
    let played = Drive::play(&mut armed, &tape);
    let mut line = Line {
        loaded,
        fills,
        gets,
        evicted: evicted.get() - before,
        most_writes: played.most[1],
        causes: REFUSAL.with(|refusal| {
            let mut causes = std::collections::BTreeMap::new();
            for cause in refusal.borrow().iter() {
                *causes.entry(cause.clone()).or_default() += 1;
            }
            causes
        }),
        stretch,
        prefix_share: payload_first as f64 / used as f64,
        ..Line::default()
    };
    let (mut fill_us, mut get_us) = (Vec::new(), Vec::new());
    for (start, end) in tape.iter().zip(&played.ends) {
        let wait = end.end_us - end.start_us;
        match (start.request.op, end.outcome) {
            (Op::Fill, Outcome::Acked) => fill_us.push(wait),
            (Op::Fill, Outcome::Refused) => line.refused += 1,
            (Op::Get, Outcome::Hit) => get_us.push(wait),
            (Op::Get, Outcome::Miss) => {}
            (Op::Get, Outcome::Refused) => line.turned += 1,
            (_, outcome) => panic!("{:?} ended {outcome:?}", start.request),
        }
    }
    (line.acked, line.hits) = (fill_us.len() as u64, get_us.len() as u64);
    line.fill_mean_us = mean(fill_us.iter().copied());
    line.fill_p99_us = quantile(&mut fill_us, 0.99);
    line.get_p50_us = quantile(&mut get_us, 0.5);
    line.get_p99_us = quantile(&mut get_us, 0.99);
    line.get_mean_us = mean(get_us.iter().copied());
    let last = played.served.last().map_or(base, |served| served.done_us);
    line.span_us = (last - base).max(form.seconds * 1e6);
    for served in &played.served {
        let transfer = f64::from(served.command.bytes) / terms.track_bytes * terms.turn_us;
        let region = match (served.command.start, served.command.write) {
            (start, _) if start < delta_first => PREFIX,
            (start, _) if start < payload_first => DELTAS,
            (_, true) => WRITES,
            (_, false) => READS,
        };
        let sum = &mut line.sums[region];
        sum.commands += 1;
        sum.moves += u64::from(served.moved_us > MOVED_US);
        sum.us += served.moved_us + transfer;
    }
    drop(armed);
    JOURNALED.with(|journaled| journaled.set(false));
    HEADROOM.with(|headroom| headroom.set(None));
    DELTA.with(|delta| delta.set(None));
    BUDGET.with(|budget| budget.set(None));
    GUARD.with(|guard| guard.set(None));
    line
}

fn parsed(text: &str, capacity: f64) -> Form {
    let parts: Vec<&str> = text.split(':').collect();
    let [reach, flush, fills, gets, seconds, full] = parts[..] else {
        panic!("a form is reach:flush:fills:gets:seconds:full, not {text}");
    };
    let (flush, apart) = match flush.strip_suffix("apart") {
        Some(flush) => (flush, true),
        None => (flush, false),
    };
    let number = |text: &str| -> f64 { text.parse().unwrap_or_else(|_| panic!("{text}")) };
    Form {
        reach: match reach {
            "beside" => 0.0,
            "span" => SPAN,
            "half" => capacity / 2.0,
            "whole" => capacity,
            gib => number(gib) * (1u64 << 30) as f64,
        },
        flush_ns: (flush != "off").then(|| number(flush) as u64),
        fills_s: number(fills),
        gets_s: number(gets),
        seconds: number(seconds),
        full: (full != "-").then(|| number(full) as u64),
        apart,
    }
}

fn shown(name: &str, record: &str, line: &Line) {
    let fills = line.acked.max(1) as f64;
    let [prefix, deltas, writes, reads] = line.sums;
    let busy: f64 = line.sums.iter().map(|sum| sum.us).sum();
    println!(
        "JARM form={name} record={record} stretch={:.1} prefix_share={:.4} loaded={} fills={} acked={} refused={} gets={} hits={} gets_refused={} evicted={} get_p50_ms={:.2} get_p99_ms={:.2} get_mean_ms={:.2} fill_mean_ms={:.2} fill_p99_ms={:.2} busy_share={:.4} busy_ms_a_fill={:.3} delta_ms_a_fill={:.3} delta_commands_a_fill={:.3} delta_moves_a_fill={:.3} write_ms_a_fill={:.3} write_commands_a_fill={:.2} write_moves_a_fill={:.3} read_ms_a_get={:.3} read_moves_a_get={:.3} prefix_commands={} prefix_ms={:.2} most_writes={} causes={:?}",
        line.stretch,
        line.prefix_share,
        line.loaded,
        line.fills,
        line.acked,
        line.refused,
        line.gets,
        line.hits,
        line.turned,
        line.evicted,
        line.get_p50_us / 1e3,
        line.get_p99_us / 1e3,
        line.get_mean_us / 1e3,
        line.fill_mean_us / 1e3,
        line.fill_p99_us / 1e3,
        busy / line.span_us,
        busy / 1e3 / fills,
        deltas.us / 1e3 / fills,
        deltas.commands as f64 / fills,
        deltas.moves as f64 / fills,
        writes.us / 1e3 / fills,
        writes.commands as f64 / fills,
        writes.moves as f64 / fills,
        reads.us / 1e3 / line.hits.max(1) as f64,
        reads.moves as f64 / line.hits.max(1) as f64,
        prefix.commands,
        prefix.us / 1e3,
        line.most_writes,
        line.causes,
    );
}

#[test]
fn outside_probe_prints_fills_and_gets_beside_the_suffix_log_on_the_arm() {
    if !asked() {
        return;
    }
    let terms = asked_terms();
    let objects: u64 = setting("OUTSIDE_JARM_OBJECTS", 2_000);
    let seed: u64 = setting("OUTSIDE_JARM_SEED", 43);
    let record = std::env::var("OUTSIDE_JARM_RECORD").unwrap_or_else(|_| record_of(262_144, 8, 0));
    let record = (record != "cell").then_some(record);
    let forms =
        std::env::var("OUTSIDE_JARM_FORMS").unwrap_or_else(|_| "beside:off:20:20:10:-".to_owned());
    for name in forms.split(',') {
        let form = parsed(name, terms.capacity);
        let line = played(form, objects, record.as_deref(), terms, seed);
        shown(name, record.as_deref().unwrap_or("cell"), &line);
    }
}

#[test]
fn outside_probe_prints_the_arms_writes_of_one_unit_at_scattered_places() {
    if !asked() {
        return;
    }
    let terms = asked_terms();
    let alone = Flight {
        requests: 1,
        reads: 1,
        writes: 1,
        fill: 1,
    };
    for seed in 1..=5 {
        let (mut commands, ends) = scattered(seed, SPAN as u64, 4096, 20_000);
        let read = job(terms, alone, &commands, &ends);
        for command in &mut commands {
            command.write = true;
        }
        let written = job(terms, alone, &commands, &ends);
        println!(
            "JARM scattered seed={seed} reads_a_second={:.1} writes_a_second={:.1} write_p50_ms={:.3} write_p99_ms={:.3}",
            read.a_second,
            written.a_second,
            written.p50_us / 1e3,
            written.p99_us / 1e3,
        );
    }
}

fn small(flush_ns: Option<u64>, (fills_s, seconds): (f64, f64), apart: bool) -> Line {
    let form = Form {
        reach: 0.0,
        flush_ns,
        fills_s,
        gets_s: 0.0,
        seconds,
        full: None,
        apart,
    };
    let record = record_of(262_144, 8, 0);
    played(form, 32, Some(&record), Terms::fitted(), 43)
}

#[test]
fn a_block_sealed_at_once_takes_the_arm_to_the_delta_region_for_each_fill() {
    let closed = small(None, (5.0, 8.0), false);
    assert_eq!((closed.acked, closed.refused), (40, 0), "{closed:?}");
    assert_eq!(closed.sums[DELTAS].commands, 0, "{closed:?}");
    let at_once = small(Some(1), (5.0, 8.0), false);
    assert_eq!((at_once.acked, at_once.refused), (40, 0), "{at_once:?}");
    let deltas = at_once.sums[DELTAS];
    assert!(deltas.commands >= 36 && deltas.moves >= 36, "{at_once:?}");
    let (with, without) = (at_once.sums[WRITES].moves, closed.sums[WRITES].moves);
    assert!(with >= without + 30, "{at_once:?} against {closed:?}");
    let alone = small(Some(1), (0.2, 5.0), false);
    assert_eq!(
        (alone.acked, alone.sums[DELTAS].commands),
        (1, 1),
        "{alone:?}"
    );
}

#[test]
fn a_flush_interval_of_one_second_visits_the_delta_region_once_for_the_fills_of_each_second() {
    let gathered = small(Some(1_000_000_000), (20.0, 4.0), false);
    assert_eq!((gathered.acked, gathered.refused), (80, 0), "{gathered:?}");
    let deltas = gathered.sums[DELTAS];
    assert!((4..=8).contains(&deltas.moves), "{gathered:?}");
    assert!(deltas.commands <= 12, "{gathered:?}");
}

#[test]
fn a_full_pool_under_one_charge_of_retired_allowance_fills_once_for_each_flush_interval() {
    let record = record_of(262_144, 8, 0);
    let filled = |allowance: u64| {
        let form = Form {
            reach: 0.0,
            flush_ns: Some(1_000_000_000),
            fills_s: 20.0,
            gets_s: 0.0,
            seconds: 6.0,
            full: Some(allowance),
            apart: false,
        };
        played(form, 64, Some(&record), Terms::fitted(), 43)
    };
    let one = filled(1);
    assert!((5..=8).contains(&one.acked), "{one:?}");
    assert_eq!(one.acked + one.refused, 120, "{one:?}");
    assert_eq!(one.sums[DELTAS].commands, one.acked, "{one:?}");
    let many = filled(64);
    assert_eq!((many.acked, many.refused), (120, 0), "{many:?}");
}

#[test]
fn suffix_blocks_that_stay_with_the_device_leave_the_arm_as_a_closed_log_does() {
    let closed = small(None, (5.0, 8.0), false);
    let apart = small(Some(1), (5.0, 8.0), true);
    assert_eq!((apart.acked, apart.refused), (40, 0), "{apart:?}");
    assert_eq!(apart.sums[DELTAS].commands, 0, "{apart:?}");
    let (with, without) = (apart.sums[WRITES], closed.sums[WRITES]);
    assert_eq!(
        (with.commands, with.moves),
        (without.commands, without.moves)
    );
    assert!(
        (with.us - without.us).abs() < 1.0,
        "{apart:?} against {closed:?}"
    );
}
