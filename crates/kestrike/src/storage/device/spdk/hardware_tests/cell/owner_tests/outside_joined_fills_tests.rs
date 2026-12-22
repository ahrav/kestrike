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
pub(super) const JOIN_SEED: u64 = 23;
const WAITS: u32 = 256;

pub(super) fn setting<T: std::str::FromStr>(name: &str, default: T) -> T {
    match std::env::var(name) {
        Ok(text) => text.parse().unwrap_or_else(|_| panic!("{name}: {text}")),
        Err(std::env::VarError::NotPresent) => default,
        Err(error) => panic!("{name}: {error}"),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Window {
    pub(super) requests: u64,
    pub(super) hits: u64,
    pub(super) misses: u64,
    pub(super) acked: u64,
    pub(super) refused: u64,
    pub(super) failed: u64,
    pub(super) dropped: u64,
    pub(super) commands: u64,
    pub(super) members: u64,
    pub(super) metadata: u64,
    pub(super) device_writes: u64,
    pub(super) payload_writes: u64,
    pub(super) bytes: u64,
    pub(super) adjacent: u64,
    pub(super) longest: u64,
    pub(super) evicted: u64,
    pub(super) turns: u64,
    pub(super) failed_commands: u64,
    pub(super) failed_units: u64,
    pub(super) failed_longest: u64,
    pub(super) failed_most: u64,
    pub(super) failed_turns: u64,
    pub(super) widened: u64,
    pub(super) widened_units: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Law {
    Fresh,
    Recent { fresh: u64, span: u64, skew: i32 },
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Phase {
    pub(super) name: &'static str,
    pub(super) law: Law,
    pub(super) fills: u64,
    pub(super) place: Option<f64>,
}

#[derive(Debug, Clone)]
pub(super) struct Probe {
    pub(super) mib: u64,
    pub(super) record: Option<String>,
    pub(super) flight: usize,
    pub(super) classes: Vec<Class>,
    pub(super) headroom: bool,
    pub(super) seed: u64,
    pub(super) batch: usize,
    pub(super) slot_units: u64,
    pub(super) every: u64,
    pub(super) widen: u64,
    pub(super) later: Vec<usize>,
    pub(super) deadlines: Option<(u64, u64)>,
    pub(super) capture: bool,
}

#[derive(Debug, Clone, Copy)]
struct Flying {
    key: u64,
    fill: bool,
    tries: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Readback {
    pub(super) acked: [u64; 3],
    pub(super) failed: [u64; 3],
}

pub(super) fn record_of(buffer_bytes: u32, depth: u16, (reads, flight): (u32, usize), write_join: u32) -> String {
    format!(
        "{{\"read_ops\":{},\"read_commands\":{reads},\"read_ahead\":0,\"buffer_bytes\":{buffer_bytes},\
         \"table_depth\":{depth},\"metadata_commands\":1,\"write_join\":{write_join}}}",
        flight.max(2),
    )
}

pub(super) fn mix(bodies: &str) -> Vec<Class> {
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
pub(super) struct Ran {
    pub(super) windows: Vec<Window>,
    pub(super) readback: Readback,
    pub(super) payload: u64,
    pub(super) bootstrap_writes: usize,
    pub(super) stop_writes: Option<usize>,
    pub(super) places: Vec<(u64, u64)>,
    pub(super) device_failed: u64,
    pub(super) entries: Vec<crate::storage::CaptureEntry>,
    pub(super) filled: HashMap<[u8; 32], usize>,
}

pub(super) fn run(probe: &Probe, phases: &[Phase]) -> Ran {
    owner::HEADROOM.with(|headroom| headroom.set(probe.headroom.then_some((1, 1))));
    let deadlines = probe.deadlines.map(|(first, step)| (first, step, 0));
    super::super::ops::DEADLINES.with(|next| next.set(deadlines));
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
    let mut carried = Carried {
        draws: SplitMix64::new(probe.seed ^ 0x0010_1ea5),
        next: 0,
        versions: HashMap::new(),
        busy: HashSet::new(),
        ends: HashMap::new(),
        id: 0,
        last_end: None,
    };
    let mut ran = Ran {
        payload,
        ..Ran::default()
    };
    let mut cuts: Vec<usize> = probe.later.clone();
    cuts.retain(|&at| at > 0 && at < phases.len());
    cuts.sort_unstable();
    cuts.dedup();
    let mut sim = Sim::shaped(&arena, &shape);
    let mut from = 0;
    for end in cuts.into_iter().chain([phases.len()]) {
        let places = (&shape, dir, prefix);
        let tenure = (&phases[from..end], end == phases.len());
        (sim, carried) = tenure_of(probe, places, (sim, carried), tenure, &mut ran);
        from = end;
    }
    owner::HEADROOM.with(|headroom| headroom.set(None));
    super::super::ops::DEADLINES.with(|next| next.set(None));
    ran
}

struct Carried {
    draws: SplitMix64,
    next: u64,
    versions: HashMap<u64, u64>,
    busy: HashSet<u64>,
    ends: HashMap<u64, bool>,
    id: u64,
    last_end: Option<u64>,
}

/// Each tenure but the last must stop cleanly before the next tenure opens.
fn tenure_of<'a>(
    probe: &Probe,
    (shape, dir, prefix): (&Shape, &std::path::Path, u64),
    (mut rig, carried): (Sim<'a>, Carried),
    (phases, last): (&[Phase], bool),
    ran: &mut Ran,
) -> (Sim<'a>, Carried) {
    let Carried {
        mut draws,
        mut next,
        mut versions,
        mut busy,
        mut ends,
        mut id,
        mut last_end,
    } = carried;
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, dir, shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let control = rig.control().cloned().expect("an attached disk");
    match ran.windows.is_empty() {
        true => ran.bootstrap_writes = control.accepted(Operation::Write),
        false => assert_eq!(record.open, Opened::Warm, "{record:?}"),
    }
    let storage = tenure.volume().storage();
    let classes = probe.classes.len() as u64;
    let mut ops = Local::new(&mut rig, &mut tenure, probe.seed, &probe.classes).expect("a reader");
    let mut windows = Vec::new();
    control.clear_capture();
    for phase in phases {
        let mut window = Window::default();
        let before = ops.report();
        let plant = phase.place.filter(|&count| count > 1.0).map(|count| count as u64);
        let mut place = phase
            .place
            .filter(|&share| share <= 1.0)
            .map(|share| prefix + (ran.payload as f64 * share) as u64 / UNIT * UNIT);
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
                        let phase = ran.windows.len() + windows.len();
                        ran.filled.insert(super::super::ops::key_bytes(key), phase);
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
    keys.truncate(if last { keys.len() } else { 0 });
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
    let mut entries = Vec::new();
    if probe.capture && last {
        let counter = storage.start_capture(1 << 30, true, 1 << 30).expect("a capture pass");
        let mut copy = |entry: &crate::storage::CaptureEntry| entries.push(entry.clone());
        while storage.capture_visit(counter, 1 << 16, &mut copy).expect("a visit") > 0 {}
        entries.extend(storage.capture_saved(counter).expect("the side list"));
        crate::storage::finish_test_capture(storage, counter).expect("a finished pass");
    }
    drop(ops);
    let written = control.accepted(Operation::Write);
    let mut tight = Tight::<{ 1 << 30 }>::over(rig);
    let stopped = clean_stop(&mut tight, tenure).is_ok();
    ran.windows.extend(windows);
    if last {
        let (places, device_failed) = UNWRITABLE.with(|unwritable| {
            let unwritable = std::mem::take(&mut *unwritable.borrow_mut());
            (unwritable.places, unwritable.failed)
        });
        ran.readback = readback;
        ran.stop_writes = stopped.then(|| control.accepted(Operation::Write) - written);
        (ran.places, ran.device_failed, ran.entries) = (places, device_failed, entries);
    } else {
        assert!(stopped, "a clean stop ahead of a later tenure");
    }
    let carried = Carried {
        draws,
        next,
        versions,
        busy,
        ends,
        id,
        last_end,
    };
    (tight.sim, carried)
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
            later: Vec::new(),
            deadlines: None,
            capture: false,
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
        later: Vec::new(),
        deadlines: None,
        capture: false,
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
