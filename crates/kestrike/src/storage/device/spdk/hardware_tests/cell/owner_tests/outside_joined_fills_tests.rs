//! The simulation counts payload write commands and the segments each command carries.

super::super::binding::head_form! {
use super::*;
use crate::storage::device::sim::{Captured, UNWRITABLE};
use crate::storage::seeded::SplitMix64;
use crate::storage::word::{self, ABANDONED, RESERVED, STATE, VISITED};
use crate::storage::{AllocationId, IO_UNIT, Maintained, SlotIndex, SlotState, WorkBudget};
use std::sync::atomic::Ordering;
use super::super::ops::{TRIES, budget};
use std::collections::{HashMap, HashSet, VecDeque};

const UNIT: u64 = IO_UNIT as u64;
const JOIN_SEED: u64 = 23;
const WAITS: u32 = 256;

fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    match std::env::var(name) {
        Ok(text) => text.parse().unwrap_or_else(|_| panic!("{name}: {text}")),
        Err(std::env::VarError::NotPresent) => default,
        Err(error) => panic!("{name}: {error}"),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Window {
    requests: u64,
    hits: u64,
    misses: u64,
    acked: u64,
    refused: u64,
    failed: u64,
    dropped: u64,
    commands: u64,
    members: u64,
    metadata: u64,
    device_writes: u64,
    payload_writes: u64,
    bytes: u64,
    adjacent: u64,
    longest: u64,
    evicted: u64,
    turns: u64,
    failed_commands: u64,
    failed_units: u64,
    failed_longest: u64,
    failed_most: u64,
    failed_turns: u64,
    widened: u64,
    widened_units: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    Fresh,
    Recent { fresh: u64, span: u64, skew: i32 },
}

#[derive(Debug, Clone, Copy)]
struct Phase {
    name: &'static str,
    law: Law,
    fills: u64,
    place: Option<f64>,
}

#[derive(Debug, Clone)]
struct Probe {
    mib: u64,
    record: Option<String>,
    flight: usize,
    classes: Vec<Class>,
    headroom: bool,
    seed: u64,
    batch: usize,
    slot_units: u64,
    every: u64,
    widen: u64,
}

#[derive(Debug, Clone, Copy)]
struct Flying {
    key: u64,
    fill: bool,
    tries: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Readback {
    acked: [u64; 3],
    failed: [u64; 3],
}

fn record_of(buffer_bytes: u32, depth: u16, (reads, flight): (u32, usize), write_join: u32) -> String {
    format!(
        "{{\"read_ops\":{},\"read_commands\":{reads},\"read_ahead\":0,\"buffer_bytes\":{buffer_bytes},\
         \"table_depth\":{depth},\"metadata_commands\":1,\"write_join\":{write_join}}}",
        flight.max(2),
    )
}

fn mix(bodies: &str) -> Vec<Class> {
    bodies
        .split(',')
        .map(|body| Class {
            metadata: 256,
            body: body.parse().expect("a body length"),
        })
        .collect()
}

fn drained(
    control: &SimControl,
    (prefix, place, plant): (u64, &mut Option<u64>, Option<u64>),
    last_end: &mut Option<u64>,
    window: &mut Window,
) {
    let capture = control.capture();
    assert!(!capture.overflow, "the capture overflowed");
    control.clear_capture();
    for event in capture.events {
        let Captured::Submitted {
            operation: Operation::Write,
            device,
            ..
        } = event
        else {
            continue;
        };
        window.device_writes += 1;
        if device.start() < prefix {
            continue;
        }
        let len = u64::from(device.byte_len());
        window.payload_writes += 1;
        window.bytes += len;
        window.longest = window.longest.max(len);
        window.adjacent += u64::from(*last_end == Some(device.start()));
        *last_end = Some(device.end());
        if place.is_none() && plant == Some(window.payload_writes) {
            *place = Some(device.start());
            UNWRITABLE.with(|unwritable| unwritable.borrow_mut().places.push((device.start(), 0)));
        } else if place.is_some_and(|place| device.start() <= place && place < device.end()) {
            window.failed_commands += 1;
            window.failed_units += len / UNIT;
            window.failed_longest = window.failed_longest.max(len / UNIT);
        }
    }
}

fn widened(
    storage: &Storage<TestPlatform>,
    victims: &[AllocationId],
    goal: u64,
    window: &mut Window,
) {
    let records = storage.pool().records();
    let idle = |current: u64| {
        current & (ABANDONED | VISITED | RESERVED | STATE) == SlotState::Resident.bits()
            && word::refs(current) == 1
    };
    let (mut starts, mut ends) = (HashMap::new(), HashMap::new());
    for (slot, record) in records.iter().enumerate() {
        if idle(record.ident.load(Ordering::Relaxed)) {
            let locator = record.locator();
            starts.insert(locator.start_unit(), slot);
            ends.insert(locator.start_unit() + u64::from(locator.len_units()), slot);
        }
    }
    for victim in victims {
        let locator = records[victim.slot().0].locator();
        let mut low = locator.start_unit();
        let mut high = low + u64::from(locator.len_units());
        while high - low < goal {
            let Some(&slot) = starts.get(&high).or_else(|| ends.get(&low)) else {
                break;
            };
            let record = &records[slot];
            let current = record.ident.load(Ordering::Relaxed);
            let locator = record.locator();
            let (start, len) = (locator.start_unit(), u64::from(locator.len_units()));
            starts.remove(&start);
            ends.remove(&(start + len));
            if !idle(current) {
                continue;
            }
            let id = AllocationId::new(SlotIndex(slot), word::incarnation(current));
            let removed =
                storage.remove_exact(record.fingerprint(), id, true, TRIES, &mut budget());
            let Ok(retirement) = removed else {
                continue;
            };
            retirement.record();
            (low, high) = (low.min(start), high.max(start + len));
            window.widened += 1;
            window.widened_units += len;
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Ran {
    windows: Vec<Window>,
    readback: Readback,
    payload: u64,
    bootstrap_writes: usize,
    stop_writes: Option<usize>,
    places: Vec<(u64, u64)>,
    device_failed: u64,
}

fn run(probe: &Probe, phases: &[Phase]) -> Ran {
    owner::HEADROOM.with(|headroom| headroom.set(probe.headroom.then_some((1, 1))));
    UNWRITABLE.with(|unwritable| *unwritable.borrow_mut() = Default::default());
    let bytes = probe.mib << 20;
    let record = probe.record.as_deref().map(|text| {
        super::super::shape::Record::parse(text.as_bytes()).expect("a shape record")
    });
    let shape = Shape {
        bytes,
        keys: bytes / UNIT / probe.slot_units,
        classes: probe.classes.clone(),
        concurrency: (probe.flight + probe.batch - 1) as u32,
        record,
        cpus: None,
    };
    let layout = shape.admitted().expect("an admitted layout");
    let prefix = layout.units * UNIT;
    let payload = shape.payload(&layout).expect("a payload") as u64;
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut rig = Sim::shaped(&arena, &shape);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    let bootstrap_writes = control.accepted(Operation::Write);
    let storage = tenure.volume().storage();
    let classes = probe.classes.len() as u64;
    let mut ops = Local::new(&mut rig, &mut tenure, probe.seed, &probe.classes).expect("a reader");
    let mut draws = SplitMix64::new(probe.seed ^ 0x0010_1ea5);
    let mut next = 0u64;
    let mut versions: HashMap<u64, u64> = HashMap::new();
    let mut busy = HashSet::new();
    let mut ends: HashMap<u64, bool> = HashMap::new();
    let (mut id, mut last_end) = (0u64, None);
    let mut windows = Vec::new();
    control.clear_capture();
    for phase in phases {
        let mut window = Window::default();
        let before = ops.report();
        let plant = phase.place.filter(|&count| count > 1.0).map(|count| count as u64);
        let mut place = phase
            .place
            .filter(|&share| share <= 1.0)
            .map(|share| prefix + (payload as f64 * share) as u64 / UNIT * UNIT);
        if let Some(place) = place {
            UNWRITABLE.with(|unwritable| unwritable.borrow_mut().places.push((place, 0)));
        }
        ends.clear();
        let mut flying: HashMap<u64, Flying> = HashMap::new();
        let (mut starting, mut waiting) = (VecDeque::new(), Vec::new());
        let mut held = Vec::new();
        loop {
            let open = window.acked + window.failed + window.dropped < phase.fills;
            if !open
                && flying.is_empty()
                && waiting.is_empty()
                && starting.is_empty()
                && held.is_empty()
            {
                break;
            }
            starting.extend(waiting.drain(..));
            let mut tries = 4 * probe.flight;
            while open && flying.len() + starting.len() < probe.flight && tries > 0 {
                tries -= 1;
                let (key, fill) = match phase.law {
                    Law::Fresh => {
                        next += 1;
                        versions.insert(next - 1, 1);
                        (next - 1, true)
                    }
                    Law::Recent { fresh, .. }
                        if next == 0 || draws.next_u64() % 1_000_000 < fresh =>
                    {
                        next += 1;
                        (next - 1, false)
                    }
                    Law::Recent { span, skew, .. } => {
                        let unit = (draws.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
                        let rank = (span as f64 * unit.powi(skew)) as u64;
                        (next - 1 - rank.min(next - 1), false)
                    }
                };
                if busy.insert(key) {
                    window.requests += 1;
                    starting.push_back(Flying { key, fill, tries: 0 });
                }
            }
            if probe.headroom {
                match storage.maintain(&mut WorkBudget::new(1 << 20)) {
                    Ok(Maintained::Open(report)) => {
                        window.evicted += report.evicted as u64;
                        if probe.widen > 0 {
                            let victims: Vec<AllocationId> = (report.removed.iter().flatten())
                                .map(|member| member.allocation)
                                .collect();
                            widened(storage, &victims, probe.widen, &mut window);
                        }
                    }
                    Ok(Maintained::Closed(_)) => panic!("the storage closed"),
                    Err(_) => {}
                }
            }
            let mut ended = Vec::new();
            while let Some(start) = starting.pop_front() {
                id += 1;
                let request = Request {
                    op: if start.fill { Op::Fill } else { Op::Get },
                    key: start.key,
                    version: versions.get(&start.key).copied().unwrap_or(1),
                    class: (start.key % classes) as usize,
                };
                flying.insert(id, start);
                ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
            }
            if window.turns % probe.every == 0 {
                ops.poll();
            }
            ops.settle(&mut ended);
            drained(&control, (prefix, &mut place, plant), &mut last_end, &mut window);
            window.turns += 1;
            let mut failed = 0;
            for (id, outcome) in ended {
                let Flying { key, fill, tries } = flying.remove(&id).expect("a request in flight");
                match (fill, outcome) {
                    (false, Outcome::Hit) => {
                        window.hits += 1;
                        busy.remove(&key);
                    }
                    (false, Outcome::Miss) => {
                        window.misses += 1;
                        *versions.entry(key).or_insert(0) += 1;
                        held.push(Flying {
                            key,
                            fill: true,
                            tries: 0,
                        });
                    }
                    (true, Outcome::Acked) => {
                        window.acked += 1;
                        ends.insert(key, true);
                        busy.remove(&key);
                    }
                    (true, Outcome::Error) => {
                        window.failed += 1;
                        failed += 1;
                        ends.insert(key, false);
                        busy.remove(&key);
                    }
                    (_, Outcome::Refused) if tries < WAITS => {
                        window.refused += 1;
                        waiting.push(Flying {
                            key,
                            fill,
                            tries: tries + 1,
                        });
                    }
                    (_, Outcome::Refused) => {
                        window.dropped += 1;
                        busy.remove(&key);
                    }
                    other => panic!("key {key}: {other:?}"),
                }
            }
            window.failed_most = window.failed_most.max(failed);
            window.failed_turns += u64::from(failed > 0);
            if held.len() >= probe.batch || !open {
                starting.extend(held.drain(..));
            }
        }
        let after = ops.report();
        window.commands = after.writes_submitted - before.writes_submitted;
        window.members = after.write_members - before.write_members;
        window.metadata = after.metadata_submitted - before.metadata_submitted;
        windows.push(window);
    }
    let mut readback = Readback::default();
    let mut keys: Vec<(u64, bool)> = ends.iter().map(|(&key, &acked)| (key, acked)).collect();
    keys.sort_unstable();
    for (key, acked) in keys {
        let request = Request {
            op: Op::Get,
            key,
            version: versions.get(&key).copied().unwrap_or(1),
            class: (key % classes) as usize,
        };
        let mut last = Outcome::Refused;
        for _ in 0..WAITS {
            id += 1;
            let mut ended = Vec::new();
            ended.extend(ops.start(id, request).map(|outcome| (id, outcome)));
            for _ in 0..65_536 {
                if !ended.is_empty() {
                    break;
                }
                ops.poll();
                ops.settle(&mut ended);
            }
            control.clear_capture();
            last = ended.pop().expect("an ended get").1;
            if last != Outcome::Refused {
                break;
            }
        }
        let slot = match last {
            Outcome::Hit => 0,
            Outcome::Miss => 1,
            _ => 2,
        };
        match acked {
            true => readback.acked[slot] += 1,
            false => readback.failed[slot] += 1,
        }
    }
    drop(ops);
    let written = control.accepted(Operation::Write);
    let (places, device_failed) = UNWRITABLE.with(|unwritable| {
        let unwritable = std::mem::take(&mut *unwritable.borrow_mut());
        (unwritable.places, unwritable.failed)
    });
    let mut tight = Tight::<{ 1 << 30 }>::over(rig);
    let stopped = clean_stop(&mut tight, tenure).is_ok();
    let stop_writes = stopped.then(|| control.accepted(Operation::Write) - written);
    owner::HEADROOM.with(|headroom| headroom.set(None));
    Ran {
        windows,
        readback,
        payload,
        bootstrap_writes,
        stop_writes,
        places,
        device_failed,
    }
}

#[test]
fn a_closed_load_joins_adjacent_fills_into_fewer_commands_and_every_key_reads_back() {
    let classes = vec![
        Class {
            metadata: 64,
            body: 3072,
        },
        Class {
            metadata: 256,
            body: 40_000,
        },
    ];
    let load = |join: u32| {
        let probe = Probe {
            mib: 64,
            record: Some(record_of(262_144, 16, (8, 8), join)),
            flight: 8,
            classes: classes.clone(),
            headroom: false,
            seed: JOIN_SEED,
            batch: 1,
            slot_units: 6,
            every: 1,
            widen: 0,
        };
        let phase = Phase {
            name: "load",
            law: Law::Fresh,
            fills: 400,
            place: None,
        };
        run(&probe, &[phase])
    };
    let (plain, joined) = (load(0), load(262_144));
    for (ran, join) in [(&plain, 0), (&joined, 262_144)] {
        let window = ran.windows[0];
        assert!(window.acked >= 400, "join {join}: {window:?}");
        assert_eq!((window.failed, window.dropped), (0, 0), "join {join}: {window:?}");
        assert_eq!(window.payload_writes, window.commands, "join {join}: {window:?}");
        assert_eq!(ran.readback.acked, [window.acked, 0, 0], "join {join}");
        assert_eq!(ran.readback.failed, [0; 3], "join {join}");
    }
    let (plain, joined) = (plain.windows[0], joined.windows[0]);
    assert_eq!(plain.members, plain.commands, "{plain:?}");
    assert!(joined.members >= joined.acked, "{joined:?}");
    assert!(joined.commands * 2 <= joined.members, "{joined:?}");
    assert!(joined.longest <= 262_144, "{joined:?}");
}

#[test]
fn outside_probe_prints_the_payload_commands_of_a_load_and_of_a_full_pool() {
    let mib: u64 = setting("OUTSIDE_JOIN_MIB", 64);
    let flight: usize = setting("OUTSIDE_JOIN_FLIGHT", 8);
    let form: String = setting("OUTSIDE_JOIN_SHAPE", "cell".to_owned());
    let join: u32 = setting("OUTSIDE_JOIN_BYTES", 0);
    let turnovers: f64 = setting("OUTSIDE_JOIN_TURNS", 1.0);
    let span: f64 = setting("OUTSIDE_JOIN_SPAN", 1.6);
    let skew: i32 = setting("OUTSIDE_JOIN_SKEW", 3);
    let fresh: u64 = setting("OUTSIDE_JOIN_FRESH", 7000);
    let place: f64 = setting("OUTSIDE_JOIN_PLACE", -1.0);
    let faulted: String = setting("OUTSIDE_JOIN_FAULT_LAW", "fresh".to_owned());
    let record = match form.as_str() {
        "cell" if join == 0 => None,
        "cell" => Some(record_of(16_384, 8, (4, flight), join)),
        "wide" => Some(record_of(262_144, 16, (8, flight), join)),
        other => panic!("OUTSIDE_JOIN_SHAPE: {other}"),
    };
    let probe = Probe {
        mib,
        record,
        flight,
        classes: mix(&setting("OUTSIDE_JOIN_MIX", "3072,12000,40000,200000".to_owned())),
        headroom: true,
        seed: setting("OUTSIDE_JOIN_SEED", JOIN_SEED),
        batch: setting("OUTSIDE_JOIN_BATCH", 1),
        slot_units: setting("OUTSIDE_JOIN_SLOT_UNITS", 6),
        every: setting("OUTSIDE_JOIN_POLL_EVERY", 1),
        widen: setting("OUTSIDE_JOIN_WIDEN", 0),
    };
    let charge = |class: &Class| ((class.metadata + class.body + 600) as u64).div_ceil(UNIT);
    let mean = probe.classes.iter().map(charge).sum::<u64>() * UNIT / probe.classes.len() as u64;
    let fit = (mib << 20) / mean;
    let recent = Law::Recent {
        fresh,
        span: (fit as f64 * span) as u64,
        skew,
    };
    let turn = (fit as f64 * turnovers) as u64;
    let order: String = setting("OUTSIDE_JOIN_PHASES", "load,churn,stream".to_owned());
    let fault = match faulted.as_str() {
        "fresh" => Law::Fresh,
        "recent" => recent,
        other => panic!("OUTSIDE_JOIN_FAULT_LAW: {other}"),
    };
    let phases: Vec<Phase> = order
        .split(',')
        .map(|name| match name {
            "load" => Phase {
                name: "load",
                law: Law::Fresh,
                fills: fit * 8 / 10,
                place: None,
            },
            "churn" => Phase {
                name: "churn",
                law: Law::Fresh,
                fills: turn,
                place: None,
            },
            "stream" => Phase {
                name: "stream",
                law: recent,
                fills: turn,
                place: None,
            },
            "fault" => Phase {
                name: "fault",
                law: fault,
                fills: turn,
                place: Some(place),
            },
            other => panic!("OUTSIDE_JOIN_PHASES: {other}"),
        })
        .collect();
    let ran = run(&probe, &phases);
    let name = format!(
        "mib={mib} shape={form} join={join} flight={flight} seed={} batch={} every={} fit={fit}",
        probe.seed, probe.batch, probe.every
    );
    println!(
        "JOIN {name} payload_bytes={} bootstrap_writes={} stop_writes={:?}",
        ran.payload, ran.bootstrap_writes, ran.stop_writes
    );
    for (phase, window) in phases.iter().zip(&ran.windows) {
        let per = |count: u64, of: u64| count as f64 / of.max(1) as f64;
        println!(
            "JOIN {name} phase={} {window:?} members_a_command={:.3} commands_a_fill={:.3} \
             bytes_a_command={:.0} adjacent_share={:.4} hit_share={:.4}",
            phase.name,
            per(window.members, window.commands),
            per(window.commands, window.acked + window.failed),
            per(window.bytes, window.payload_writes),
            per(window.adjacent, window.payload_writes),
            per(window.hits, window.hits + window.misses),
        );
    }
    println!(
        "JOIN {name} readback={:?} places={:?} device_failed={}",
        ran.readback, ran.places, ran.device_failed
    );
}
}
