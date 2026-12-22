//! The warm-open test counts key hits after a clean stop with a selected capture order.

super::super::binding::head_form! {
use super::*;

const ORDER_SEED: u64 = 11;
const KEYS_VARIABLE: &str = "OUTSIDE_ORDER_KEYS";
const ORDERS_VARIABLE: &str = "OUTSIDE_ORDER_ORDERS";
const RUNS_VARIABLE: &str = "OUTSIDE_ORDER_RUNS";
const UNIT: u64 = crate::storage::IO_UNIT as u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Groups {
    Capture,
    Equal(u64),
    /// `Two(first)` assigns a key to the first group when `mix(key) % 100 < first`.
    Two(u64),
    Four,
    /// `Behind(first)` preserves input order for entries with `mix(key) % 100 < first`, then orders the remaining entries by `mix(key) >> 1`, preserving input order on ties.
    Behind(u64),
    Shuffle,
}

thread_local! {
    static GROUPS: std::cell::Cell<Groups> = const { std::cell::Cell::new(Groups::Capture) };
    static ORDERED: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

fn mix(key: &[u8; 32]) -> u64 {
    let mut word = 0u64;
    for chunk in key.as_chunks::<8>().0 {
        word ^= u64::from_le_bytes(*chunk);
        word = (word ^ (word >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        word = (word ^ (word >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        word ^= word >> 31;
    }
    word
}

fn ordered(entries: &mut [crate::storage::CaptureEntry]) {
    let share = |entry: &crate::storage::CaptureEntry| mix(&entry.key) % 100;
    match GROUPS.get() {
        Groups::Capture => {}
        Groups::Shuffle => entries.sort_by_key(|entry| mix(&entry.key)),
        Groups::Equal(groups) => entries.sort_by_key(|entry| mix(&entry.key) % groups),
        Groups::Two(first) => entries.sort_by_key(|entry| share(entry) >= first),
        Groups::Four => entries.sort_by_key(|entry| match share(entry) {
            0..40 => 0,
            40..70 => 1,
            70..90 => 2,
            _ => 3,
        }),
        Groups::Behind(first) => entries.sort_by_key(|entry| match share(entry) < first {
            true => 0,
            false => (mix(&entry.key) >> 1) + 1,
        }),
    }
    let slot = |entry: &crate::storage::CaptureEntry| entry.allocation >> 32;
    let descents = entries.windows(2).filter(|pair| slot(&pair[1]) < slot(&pair[0]));
    ORDERED.set((descents.count(), entries.len()));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Order {
    groups: Groups,
    late: u8,
}

impl Order {
    const CAPTURE: Self = Self {
        groups: Groups::Capture,
        late: 0,
    };

    fn parse(text: &str) -> Self {
        let (name, late) = match (text.strip_suffix("+s"), text.strip_suffix("+m")) {
            (Some(name), _) => (name, 1),
            (_, Some(name)) => (name, 2),
            _ => (text, 0),
        };
        let count = |text: &str| text.parse::<u64>().expect("a count");
        let groups = match name {
            "slot" => Groups::Capture,
            "shuffle" => Groups::Shuffle,
            "t4" => Groups::Four,
            _ => match (name.strip_prefix('g'), name.strip_prefix('w'), name.strip_prefix('x')) {
                (Some(groups), ..) => Groups::Equal(count(groups)),
                (_, Some(first), _) => Groups::Two(count(first)),
                (_, _, Some(first)) => Groups::Behind(count(first)),
                _ => panic!("an order's name: {name}"),
            },
        };
        Self { groups, late }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Opening {
    units: u32,
    entries: usize,
    descents: usize,
    converted: [u64; 5],
    reads: usize,
    polls: usize,
    hits: usize,
}

fn order_shape(keys: u64) -> Shape {
    let class = Class {
        metadata: 64,
        body: 3072,
    };
    let mut shape = Shape {
        bytes: UNIT,
        keys,
        classes: vec![class],
        ..shape()
    };
    let prefix = shape.layout().expect("a layout").units * UNIT;
    shape.bytes = prefix + (keys + 64) * 2 * UNIT;
    shape
}

struct Hooked(bool);

impl Hooked {
    fn set(order: Order) -> Self {
        GROUPS.set(order.groups);
        owner::ORDER.set(Some(ordered));
        if order.late != 0 {
            crate::storage::LATE_ORDER.store(order.late, std::sync::atomic::Ordering::Relaxed);
        }
        Self(order.late != 0)
    }
}

impl Drop for Hooked {
    fn drop(&mut self) {
        owner::ORDER.set(None);
        GROUPS.set(Groups::Capture);
        if self.0 {
            crate::storage::LATE_ORDER.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The duration array gives wall times in order: clean stop, then warm open.
fn restart(shape: &Shape, order: Order, every: bool) -> (Opening, [std::time::Duration; 2]) {
    use std::sync::atomic::Ordering::Relaxed;
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut sim = Sim::shaped(&arena, shape);
    let storages = Storages::default();
    let (record, tenure) = open(&mut sim, dir, shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let request = |op, key| Request {
        op,
        key,
        version: 1,
        class: 0,
    };
    let fills: Vec<Request> = (0..shape.keys).map(|key| request(Op::Fill, key)).collect();
    let acked = drive_with(&mut sim, dir, &mut tenure, (ORDER_SEED, &shape.classes), &fills);
    assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
    let mut rig = Tight::<{ 1 << 30 }>::over(sim);
    let hooked = Hooked::set(order);
    let started = std::time::Instant::now();
    let file = clean_stop(&mut rig, tenure).unwrap();
    let stopping = started.elapsed();
    let (descents, listed) = ORDERED.get();
    assert_eq!(listed, file.captured.entries, "the stop ordered its whole list");
    rig.steps = 0;
    for count in &crate::storage::CONVERTED {
        count.store(0, Relaxed);
    }
    let storages = Storages::default();
    let started = std::time::Instant::now();
    let (record, tenure) = open(&mut rig, dir, shape, &storages, &mut || Ok(()));
    let opening = started.elapsed();
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    let converted = crate::storage::CONVERTED.each_ref().map(|count| count.load(Relaxed));
    drop(hooked);
    let polls = rig.steps;
    let mut tenure = tenure.expect("the warm tenure");
    let control = rig.sim.control().expect("an attached disk");
    let reads = control.accepted(Operation::Read);
    let keys: Vec<u64> = match every {
        true => (0..shape.keys).collect(),
        false => vec![0, shape.keys - 1],
    };
    let gets: Vec<Request> = keys.iter().map(|&key| request(Op::Get, key)).collect();
    let outcomes = drive_with(&mut rig.sim, dir, &mut tenure, (ORDER_SEED, &shape.classes), &gets);
    let hits = outcomes.iter().filter(|&&outcome| outcome == Outcome::Hit).count();
    assert_eq!(hits, gets.len(), "every key read behind the open is a hit");
    stop(&mut rig, tenure).unwrap();
    let opening_counts = Opening {
        units: file.captured.named.units,
        entries: file.captured.entries,
        descents,
        converted,
        reads,
        polls,
        hits,
    };
    (opening_counts, [stopping, opening])
}

#[test]
fn a_warm_open_reads_back_every_key_of_a_slot_whose_rows_stand_in_another_order() {
    const KEYS: u64 = 6_000;
    let shape = order_shape(KEYS);
    let capture = restart(&shape, Order::CAPTURE, true).0;
    assert_eq!(
        (capture.entries, capture.descents, capture.hits),
        (KEYS as usize, 0, KEYS as usize),
        "{capture:?}"
    );
    for (groups, least) in [
        (Groups::Equal(2), 1),
        (Groups::Equal(4), 3),
        (Groups::Two(75), 1),
        (Groups::Four, 3),
        (Groups::Shuffle, KEYS as usize / 3),
    ] {
        let order = Order { groups, late: 0 };
        let other = restart(&shape, order, true).0;
        assert_eq!(
            (other.units, other.entries, other.reads, other.hits),
            (capture.units, capture.entries, capture.reads, capture.hits),
            "{groups:?}: {other:?}"
        );
        assert!(other.descents >= least, "{groups:?}: {other:?}");
    }
}
fn named(variable: &str) -> Option<String> {
    match std::env::var(variable) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => panic!("{variable}: {error}"),
    }
}

#[test]
fn outside_probe_prints_the_warm_open_of_each_order() {
    let Some(orders) = named(ORDERS_VARIABLE) else {
        return;
    };
    let keys = named(KEYS_VARIABLE).unwrap_or_else(|| "2000".to_owned());
    let runs = named(RUNS_VARIABLE).map_or(1, |runs| runs.parse::<usize>().expect("a run count"));
    let every = named("OUTSIDE_ORDER_EVERY").is_some();
    for keys in keys.split(',') {
        let keys: u64 = keys.parse().expect("a key count");
        let shape = order_shape(keys);
        for run in 0..runs {
            for name in orders.split(',') {
                let (opening, [stopping, opened]) = restart(&shape, Order::parse(name), every);
                let [placed, late, sort_ns, late_runs, pieces] = opening.converted;
                println!(
                    "keys {keys} order {name} run {run} units {} entries {} descents {} placed {placed} late {late} \
                     sort_us {} reads {} polls {} hits {} stop_us {} open_us {} late_runs {late_runs} pieces {pieces}",
                    opening.units,
                    opening.entries,
                    opening.descents,
                    sort_ns / 1000,
                    opening.reads,
                    opening.polls,
                    opening.hits,
                    stopping.as_micros(),
                    opened.as_micros(),
                );
            }
        }
    }
}
}
