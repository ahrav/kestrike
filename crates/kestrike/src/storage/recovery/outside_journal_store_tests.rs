//! The model counts a suffix log's refusals and store writes at a configured fill rate, and the reserved blocks
//! past the durable prefix.

use std::collections::VecDeque;

use super::delta::{Cause, Record};
use super::delta_tests::{remove, wide};
use super::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::suffix_tests::{opened, take};
use crate::storage::seeded::SplitMix64;

const NANOS: f64 = 1e9;
const SECOND: u64 = 1_000_000_000;
const MILLI: u64 = 1_000_000;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Scene {
    pub fills_a_second: f64,
    pub evicts: bool,
    pub limits: SuffixLimits,
    pub region: u64,
    pub step: u64,
    pub margin: u64,
    pub period_ns: u64,
    pub latency_ns: u64,
    pub write_ns: u64,
    pub outage: Option<(u64, u64)>,
    pub certify_margin: Option<u64>,
    pub run_ns: u64,
    pub seed: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counted {
    pub offered: u64,
    pub admitted: u64,
    pub reserved: u64,
    pub uncertified: u64,
    pub queue: u64,
    pub exhausted: u64,
    pub other: u64,
    pub halved: u64,
    pub blocks: u64,
    pub steps: u64,
    pub certificates: u64,
    pub extensions: u64,
    pub failed: u64,
    pub tail_sum: u64,
    pub tail_max: u64,
    pub ahead_max: u64,
    pub inside_admitted: u64,
    pub inside_refused: u64,
    pub refused_from_ns: Option<u64>,
    pub admitted_from_ns: Option<u64>,
    pub later_refused: u64,
}

impl Counted {
    fn refuse(&mut self, refusal: SuffixRefusal) {
        match refusal {
            SuffixRefusal::Reserved => self.reserved += 1,
            SuffixRefusal::Uncertified => self.uncertified += 1,
            SuffixRefusal::Queue => self.queue += 1,
            SuffixRefusal::Exhausted => self.exhausted += 1,
            _ => self.other += 1,
        }
    }

    pub(crate) fn refused(&self) -> u64 {
        self.offered - self.admitted
    }
}

#[derive(Debug, Clone, Copy)]
enum Landed {
    Certified(u64),
    Reserved(u64),
    Failed,
}

fn submit(log: &mut SuffixLog, device: &mut Option<(u64, u64)>, now: u64, write_ns: u64) {
    if device.is_none()
        && let Some((lsn, _)) = take(log)
    {
        *device = Some((lsn, now.saturating_add(write_ns)));
    }
}

fn records(fill: u64) -> (Record, Record) {
    let slot = (fill % (1 << 20)) as usize;
    let evicted = wide(
        (slot + (1 << 19)) % (1 << 20),
        (fill + (1 << 29)) % (1 << 30),
        1,
    );
    (
        remove(&evicted, Cause::Evict),
        Record::Insert(wide(slot, fill % (1 << 30), 1)),
    )
}

fn step(scene: &Scene, log: &SuffixLog, at: u64, read: &mut Counted) -> Vec<(u64, Landed)> {
    let down = |sent: u64| (scene.outage).is_some_and(|(from, to)| (from..to).contains(&sent));
    let recorded = log.recorded();
    let (head, durable) = (log.head(), log.durable());
    let end = head.saturating_add(scene.step).min(log.capacity());
    let extend = log.needs_extension(scene.margin) && end > recorded.end;
    let mut writes = Vec::new();
    let mut sent = at;
    read.steps += 1;
    let near = |margin: u64| {
        let bound = recorded.certified.saturating_add(scene.limits.uncertified);
        head.saturating_add(margin) >= bound
    };
    if durable > recorded.certified && scene.certify_margin.is_none_or(near) {
        let landing = sent.saturating_add(scene.latency_ns);
        if down(sent) {
            read.failed += 1;
            writes.push((landing, Landed::Failed));
            return writes;
        }
        read.certificates += 1;
        writes.push((landing, Landed::Certified(durable)));
        sent = landing;
    }
    if extend {
        let landing = sent.saturating_add(scene.latency_ns);
        if down(sent) {
            read.failed += 1;
            writes.push((landing, Landed::Failed));
        } else {
            read.extensions += 1;
            writes.push((landing, Landed::Reserved(end)));
        }
    }
    writes
}

#[derive(Debug, Default)]
struct Pending {
    device: Option<(u64, u64)>,
    flight: VecDeque<(u64, Landed)>,
    step_at: u64,
    now: u64,
    opened_at: Option<u64>,
}

fn background(
    scene: &Scene,
    log: &mut SuffixLog,
    pending: &mut Pending,
    at: u64,
    read: &mut Counted,
) {
    let Pending {
        device,
        flight,
        step_at,
        now,
        opened_at,
    } = pending;
    loop {
        let flush = opened_at.map(|since| since.saturating_add(scene.limits.flush_ns));
        let done = device.map(|(_, done)| done);
        let landing = flight.front().map(|(landing, _)| *landing);
        let due = flight.is_empty().then_some((*step_at).max(*now));
        let next = [done, landing, flush, due].into_iter().flatten().min();
        let Some(next) = next.filter(|next| *next <= at) else {
            break;
        };
        *now = (*now).max(next);
        if done == Some(next) {
            if let Some((lsn, _)) = device.take() {
                log.written(lsn);
            }
        } else if landing == Some(next) {
            match flight.pop_front() {
                Some((_, Landed::Certified(end))) => log.certified(end),
                Some((_, Landed::Reserved(end))) => log.extend(end),
                _ => {}
            }
        } else if flush == Some(next) {
            log.flush_due(next);
            assert_eq!(log.queued().1, 0, "the model's flush time is the log's");
            *opened_at = None;
        } else {
            *step_at = next.saturating_add(scene.period_ns);
            flight.extend(step(scene, log, next, read));
        }
        submit(log, device, *now, scene.write_ns);
    }
}

pub(crate) fn run(scene: &Scene) -> Counted {
    let paced = scene.fills_a_second.is_finite() && scene.fills_a_second > 0.0;
    assert!(paced && scene.period_ns > 0 && scene.step > 0, "{scene:?}");
    let reserved = scene.step.min(scene.region);
    let mut log = opened((scene.limits, scene.region), (0, reserved), 0);
    let mut draws = SplitMix64::new(scene.seed);
    let mut read = Counted::default();
    let mut pending = Pending {
        step_at: scene.period_ns,
        ..Pending::default()
    };
    let mut arrival = 0.0f64;
    for fill in 0u64.. {
        let unit = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        arrival += -(1.0 - unit).ln() / scene.fills_a_second * NANOS;
        let at = arrival as u64;
        if at >= scene.run_ns {
            break;
        }
        background(scene, &mut log, &mut pending, at, &mut read);
        pending.now = at;
        read.offered += 1;
        let recorded = log.recorded();
        let tail = recorded.end - log.durable();
        read.tail_sum += tail;
        read.tail_max = read.tail_max.max(tail);
        read.ahead_max = read.ahead_max.max(log.head() - recorded.certified);
        let before = log.head();
        let (evict, insert) = records(fill);
        let removed = scene.evicts.then(|| log.append(at, &evict));
        let appended = match removed {
            Some(Err(refusal)) => Err(refusal),
            _ => log.append(at, &insert),
        };
        if matches!(removed, Some(Ok(_))) || appended.is_ok() {
            pending.opened_at = match (log.head() > before, log.queued().1 > 0) {
                (_, false) => None,
                (true, true) => Some(at),
                (false, true) => pending.opened_at.or(Some(at)),
            };
        }
        match appended {
            Ok(_) => read.admitted += 1,
            Err(refusal) => {
                read.refuse(refusal);
                read.halved += u64::from(matches!(removed, Some(Ok(_))));
            }
        }
        if let Some((from, to)) = scene.outage {
            match (appended.is_ok(), at >= to) {
                (true, false) if at >= from => read.inside_admitted += 1,
                (false, false) if at >= from => {
                    read.inside_refused += 1;
                    read.refused_from_ns.get_or_insert(at - from);
                }
                (true, true) => {
                    read.admitted_from_ns.get_or_insert(at - to);
                }
                (false, true) => read.later_refused += 1,
                _ => {}
            }
        }
        submit(&mut log, &mut pending.device, at, scene.write_ns);
    }
    read.blocks = log.head();
    read
}

fn stated(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(text) => Some(text),
        Err(std::env::VarError::NotPresent) => None,
        Err(unread) => panic!("{name}: {unread}"),
    }
}

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    stated(name).map_or(default, |text| {
        (text.parse()).unwrap_or_else(|_| panic!("{name}: {text}"))
    })
}

fn listed(name: &str, default: &str) -> Vec<String> {
    let text = stated(name).unwrap_or_else(|| default.to_owned());
    (text.split(',').filter(|field| !field.is_empty()))
        .map(str::to_owned)
        .collect()
}

fn number(text: &str) -> f64 {
    (text.parse()).unwrap_or_else(|_| panic!("a number: {text}"))
}

fn whole(text: &str) -> u64 {
    (text.parse()).unwrap_or_else(|_| panic!("a whole number: {text}"))
}

pub(crate) fn bounds(set: &str, cell: u64, wide_region: u64) -> (u64, u64, SuffixLimits, u64) {
    let (step, margin, uncertified, queue_blocks, region) = match set {
        "gated" => (64, 32, 64, 8, wide_region),
        "wide" => (8, 3, 16, 8, wide_region),
        "lane" => (2, 1, 16, 8, wide_region),
        "cell" => (cell, 0, cell, 64, cell),
        custom => {
            let fields: Vec<u64> = custom.split(':').map(whole).collect();
            let [step, margin, uncertified, queue] = fields[..] else {
                panic!("bounds: {custom}");
            };
            let queue = usize::try_from(queue).expect("a queue bound");
            (step, margin, uncertified, queue, wide_region)
        }
    };
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks,
        oldest_ns: 1 << 40,
        uncertified,
    };
    (step, margin, limits, region)
}

fn line(scene: &Scene, set: &str, read: &Counted) -> String {
    let seconds = scene.run_ns as f64 / NANOS;
    let outage = scene.outage.map_or(String::new(), |(from, to)| {
        format!(
            " outage_from_s={} outage_s={} inside_admitted={} inside_refused={} refused_from_ms={:?} \
             admitted_from_ms={:?} later_refused={}",
            from / SECOND,
            (to - from) / SECOND,
            read.inside_admitted,
            read.inside_refused,
            read.refused_from_ns.map(|ns| ns / MILLI),
            read.admitted_from_ns.map(|ns| ns / MILLI),
            read.later_refused,
        )
    });
    format!(
        "STORE set={set} step={} margin={} uncertified={} queue={} region={} period_ms={} latency_ms={} write_us={} \
         rate={} evicts={} flush_ns={} seed={} seconds={seconds} offered={} admitted={} refused={} reserved={} \
         uncertified_refused={} queue_refused={} exhausted={} other={} halved={} blocks={} blocks_a_second={:.3} \
         steps={} certificates={} extensions={} failed={} writes_a_second={:.4} tail_mean={:.2} tail_max={} \
         ahead_max={} certify_margin={:?}{outage}",
        scene.step,
        scene.margin,
        scene.limits.uncertified,
        scene.limits.queue_blocks,
        scene.region,
        scene.period_ns / MILLI,
        scene.latency_ns / MILLI,
        scene.write_ns / 1_000,
        scene.fills_a_second,
        scene.evicts,
        scene.limits.flush_ns,
        scene.seed,
        read.offered,
        read.admitted,
        read.refused(),
        read.reserved,
        read.uncertified,
        read.queue,
        read.exhausted,
        read.other,
        read.halved,
        read.blocks,
        read.blocks as f64 / seconds,
        read.steps,
        read.certificates,
        read.extensions,
        read.failed,
        (read.certificates + read.extensions) as f64 / seconds,
        read.tail_sum as f64 / read.offered.max(1) as f64,
        read.tail_max,
        read.ahead_max,
        scene.certify_margin,
    )
}

pub(crate) fn table() {
    let seconds: u64 = setting("OUTSIDE_JS_SECONDS", 120);
    let cell: u64 = setting("OUTSIDE_JS_CELL_REGION", 65_536);
    let region: u64 = setting("OUTSIDE_JS_REGION", 1 << 24);
    let write_us: u64 = setting("OUTSIDE_JS_WRITE_US", 20);
    let evicts: bool = setting("OUTSIDE_JS_EVICTS", true);
    let certify_margin = stated("OUTSIDE_JS_CERTIFY_MARGIN").map(|text| whole(&text));
    let outage = listed("OUTSIDE_JS_OUTAGE_S", "");
    let outage = match outage.as_slice() {
        [] => None,
        [from, length] => {
            let from = whole(from).saturating_mul(SECOND);
            Some((
                from,
                from.saturating_add(whole(length).saturating_mul(SECOND)),
            ))
        }
        other => panic!("OUTSIDE_JS_OUTAGE_S: {other:?}"),
    };
    for set in listed("OUTSIDE_JS_SETS", "gated,cell") {
        for period in listed("OUTSIDE_JS_PERIOD_MS", "50,1000,2500") {
            for rate in listed("OUTSIDE_JS_RATES", "218,1066") {
                for flush in listed("OUTSIDE_JS_FLUSH_NS", "1,100000000") {
                    for latency in listed("OUTSIDE_JS_LATENCY_MS", "0") {
                        for seed in listed("OUTSIDE_JS_SEEDS", "1,2,3") {
                            let (step, margin, mut limits, region) = bounds(&set, cell, region);
                            limits.flush_ns = whole(&flush);
                            let scene = Scene {
                                fills_a_second: number(&rate),
                                evicts,
                                limits,
                                region,
                                step,
                                margin,
                                period_ns: whole(&period).saturating_mul(MILLI),
                                latency_ns: whole(&latency).saturating_mul(MILLI),
                                write_ns: write_us.saturating_mul(1_000),
                                outage,
                                certify_margin,
                                run_ns: seconds.saturating_mul(SECOND),
                                seed: whole(&seed),
                            };
                            println!("{}", line(&scene, &set, &run(&scene)));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn outside_probe_prints_the_fills_and_the_store_writes_of_a_suffix() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        table();
    }
}

fn scene(set: &str, fills_a_second: f64, period_ms: u64, seconds: u64) -> Scene {
    let (step, margin, limits, region) = bounds(set, 4_096, 1 << 22);
    Scene {
        fills_a_second,
        evicts: false,
        limits,
        region,
        step,
        margin,
        period_ns: period_ms * MILLI,
        latency_ns: 0,
        write_ns: 20_000,
        outage: None,
        certify_margin: None,
        run_ns: seconds * SECOND,
        seed: 1,
    }
}

#[test]
fn outside_probe_a_period_admits_the_reserved_step_of_blocks() {
    let fast = run(&scene("64:32:1048576:8", 400.0, 1_000, 20));
    assert_eq!((fast.admitted, fast.blocks), (1_280, 1_280), "{fast:?}");
    assert_eq!(
        (fast.reserved, fast.uncertified),
        (fast.refused(), 0),
        "{fast:?}"
    );
    assert!(fast.refused() > 6_000, "{fast:?}");
    assert_eq!((fast.certificates, fast.extensions), (19, 19), "{fast:?}");
    let slow = run(&scene("64:32:1048576:8", 10.0, 1_000, 20));
    assert_eq!(slow.refused(), 0, "{slow:?}");
    let near = run(&scene("64:32:1048576:8", 40.0, 1_000, 600));
    assert!(near.refused() * 20 < near.offered, "{near:?}");
}

#[test]
fn outside_probe_a_period_admits_the_uncertified_bound_of_blocks() {
    let fast = run(&scene("1048576:0:64:8", 400.0, 1_000, 20));
    assert_eq!((fast.admitted, fast.blocks), (1_280, 1_280), "{fast:?}");
    assert_eq!(
        (fast.reserved, fast.uncertified),
        (0, fast.refused()),
        "{fast:?}"
    );
    assert_eq!((fast.certificates, fast.extensions), (19, 0), "{fast:?}");
    assert_eq!(fast.ahead_max, 64, "{fast:?}");
}

#[test]
fn outside_probe_a_store_outage_refuses_the_fills_past_the_committed_ends() {
    let mut held = scene("gated", 100.0, 100, 30);
    held.outage = Some((10 * SECOND, 20 * SECOND));
    let read = run(&held);
    assert!(read.inside_admitted <= 64, "{read:?}");
    assert!(read.inside_refused > 800, "{read:?}");
    assert!(read.failed >= 99, "{read:?}");
    assert!(
        read.refused_from_ns.is_some_and(|ns| ns < SECOND),
        "{read:?}"
    );
    assert!(
        read.admitted_from_ns.is_some_and(|ns| ns < 200 * MILLI),
        "{read:?}"
    );
    assert_eq!(
        read.refused(),
        read.inside_refused + read.later_refused,
        "{read:?}"
    );
    let mut whole = scene("cell", 100.0, 100, 30);
    whole.outage = held.outage;
    let read = run(&whole);
    assert_eq!((read.refused(), read.extensions), (0, 0), "{read:?}");
    assert!(read.failed >= 99, "{read:?}");
}

#[test]
fn outside_probe_the_reserved_end_stands_a_step_past_the_durable_prefix() {
    let stepped = run(&scene("gated", 40.0, 1_000, 60));
    assert_eq!(stepped.tail_max, 64, "{stepped:?}");
    let whole = run(&scene("cell", 40.0, 1_000, 60));
    assert_eq!(whole.tail_max, 4_096, "{whole:?}");
    assert!(
        whole.tail_sum / whole.offered > 4_096 - whole.blocks,
        "{whole:?}"
    );
    assert_eq!((whole.refused(), whole.extensions), (0, 0), "{whole:?}");
}

#[test]
fn outside_probe_prints_the_replay_bytes_of_a_reserved_range() {
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        for blocks in listed("OUTSIDE_JS_REPLAY_BLOCKS", "64,65536,262144,4194304") {
            let blocks = whole(&blocks);
            let bytes = super::delta_replay::bytes(blocks);
            println!("REPLAY blocks={blocks} bytes={bytes:?}");
        }
    }
}

#[test]
fn outside_probe_the_reader_estimate_charges_each_reserved_block() {
    use crate::failover::records::{
        FIRST_SLOT_UNIT, Layout, NamedCheckpoint, Suffix, UNIT_ENTRIES,
    };
    use crate::storage::checkpoint::{READ_LEN, SlotReader};
    let region = 65_536u64;
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 9 + region,
        slots: 3,
        slot_units: 3,
        entries: 2 * UNIT_ENTRIES as u32,
    };
    assert_eq!(super::delta::blocks(&layout), region);
    let named = NamedCheckpoint {
        slot: 0,
        session: 7,
        capture: 1,
        units: 1,
    };
    let limits = crate::storage::checkpoint::tests::load_limits(4);
    let ranged = |cut: u64, end: u64| {
        let ancestry = [Suffix {
            session: 7,
            start: 0,
            certified: 0,
            end,
        }];
        SlotReader::estimate(&layout, (named, cut, &ancestry), (&limits, 1), READ_LEN).unwrap()
    };
    let estimate = |end: u64| ranged(0, end);
    let block = super::delta_replay::bytes(1).unwrap();
    assert_eq!(block, 111_556);
    assert_eq!(estimate(64) - estimate(0), 64 * block);
    assert_eq!(
        estimate(region) - estimate(64),
        (region as usize - 64) * block
    );
    assert_eq!(estimate(2 * region), estimate(region));
    let cut = 60_000;
    assert_eq!(ranged(cut, cut), estimate(0));
    assert_eq!(
        ranged(cut, region) - estimate(0),
        (region - cut) as usize * block
    );
    assert!(estimate(region) > 27 << 28, "{}", estimate(region));
    if std::env::var_os("OUTSIDE_PROBE").is_some() {
        println!("ESTIMATE slot={} region={}", estimate(0), estimate(region));
    }
}

#[test]
fn outside_probe_a_certificate_at_a_margin_keeps_the_bound_with_fewer_writes() {
    let eager = scene("1048576:0:64:8", 40.0, 50, 60);
    let lazy = Scene {
        certify_margin: Some(32),
        ..eager
    };
    let (eager, lazy) = (run(&eager), run(&lazy));
    assert_eq!(
        (eager.refused(), lazy.refused()),
        (0, 0),
        "{eager:?} {lazy:?}"
    );
    assert!(eager.certificates > 900, "{eager:?}");
    assert!(lazy.certificates * 8 < eager.certificates, "{lazy:?}");
    assert!(
        lazy.ahead_max <= 64 && lazy.ahead_max > eager.ahead_max,
        "{lazy:?}"
    );
    let fast = Scene {
        fills_a_second: 4_000.0,
        ..scene("1048576:0:64:8", 40.0, 50, 60)
    };
    let lazy = Scene {
        certify_margin: Some(32),
        ..fast
    };
    assert_eq!(run(&fast).admitted, run(&lazy).admitted);
}
