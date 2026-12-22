//! The simulated device counts accepted reads and writes during the clean stop and subsequent warm open.

super::super::binding::head_form! {
use super::*;

const WARM_SEED: u64 = 11;
const KEYS_VARIABLE: &str = "OUTSIDE_WARM_KEYS";
const RECORD_VARIABLE: &str = "OUTSIDE_WARM_RECORD";
const RUNS_VARIABLE: &str = "OUTSIDE_WARM_RUNS";
const ARENA_VARIABLE: &str = "OUTSIDE_WARM_ARENA";
const UNIT: u64 = crate::storage::IO_UNIT as u64;

fn accepted(control: &SimControl) -> (usize, usize) {
    (
        control.accepted(Operation::Read),
        control.accepted(Operation::Write),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Restart {
    units: u32,
    entries: usize,
    window: u64,
    /// Reads, writes and polls.
    stop: (usize, usize, usize),
    /// Reads, writes, the recovery report's peak of warm reads, and polls.
    open: (usize, usize, u32, usize),
}

/// Each key's object fills one unit, so the slot holds one entry per key.
fn warm_shape(keys: u64, record: Option<&str>) -> Shape {
    let class = Class {
        metadata: 64,
        body: 3072,
    };
    let record = record.map(|text| {
        super::super::shape::Record::parse(text.as_bytes()).expect("a shape record")
    });
    let mut shape = Shape {
        bytes: UNIT,
        keys,
        classes: vec![class],
        record,
        ..shape()
    };
    let prefix = shape.layout().expect("a layout").units * UNIT;
    shape.bytes = prefix + (keys + 64) * 2 * UNIT;
    shape
}

/// The duration array gives wall times in order: clean stop, then warm open.
fn restart(shape: &Shape) -> (Restart, [std::time::Duration; 2]) {
    restart_over(shape, false)
}

fn restart_over(shape: &Shape, one_maintenance_buffer: bool) -> (Restart, [std::time::Duration; 2]) {
    let arena = match one_maintenance_buffer {
        true => shape.arena(TestPlatform::heap(4096)),
        false => shape.cell_arena(TestPlatform::heap(4096)),
    };
    let scratch = Scratch::new();
    let dir = scratch.path();
    let mut sim = Sim::shaped(&arena, shape);
    let storages = Storages::default();
    let (record, tenure) = open(&mut sim, dir, shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fill = |key| Request {
        op: Op::Fill,
        key,
        version: 1,
        class: 0,
    };
    let fills: Vec<Request> = (0..shape.keys).map(fill).collect();
    let acked = drive_with(&mut sim, dir, &mut tenure, (WARM_SEED, &shape.classes), &fills);
    assert!(acked.iter().all(|&outcome| outcome == Outcome::Acked));
    let control = sim.control().expect("an attached disk").clone();
    let filled = accepted(&control);
    let mut rig = Tight::<{ 1 << 30 }>::over(sim);
    let started = std::time::Instant::now();
    let file = clean_stop(&mut rig, tenure).unwrap();
    let stopping = started.elapsed();
    let stopped = accepted(&control);
    let halted = (stopped.0 - filled.0, stopped.1 - filled.1, rig.steps);
    rig.steps = 0;
    let storages = Storages::default();
    let started = std::time::Instant::now();
    let (record, tenure) = open(&mut rig, dir, shape, &storages, &mut || Ok(()));
    let opening = started.elapsed();
    assert_eq!(record.open, Opened::Warm, "{record:?}");
    let polls = rig.steps;
    let peak = owner::warm_reads_peak(&record, tenure.as_ref()).expect("a warm open's peak");
    let mut tenure = tenure.expect("the warm tenure");
    let opened = accepted(rig.sim.control().expect("an attached disk"));
    let get = |key| Request {
        op: Op::Get,
        key,
        version: 1,
        class: 0,
    };
    let gets = [get(0), get(shape.keys - 1)];
    let hits = drive_with(&mut rig.sim, dir, &mut tenure, (WARM_SEED, &shape.classes), &gets);
    assert_eq!(hits, [Outcome::Hit; 2]);
    stop(&mut rig, tenure).unwrap();
    let window = u64::from(shape.values().buffer_bytes).min(crate::storage::checkpoint::READ_LEN);
    let counts = Restart {
        units: file.captured.named.units,
        entries: file.captured.entries,
        window,
        stop: halted,
        open: (opened.0, opened.1, peak, polls),
    };
    (counts, [stopping, opening])
}

fn record_of(buffer_bytes: u32, write_join: u32) -> String {
    format!(
        "{{\"read_ops\":2,\"read_commands\":4,\"read_ahead\":0,\"buffer_bytes\":{buffer_bytes},\
         \"table_depth\":8,\"metadata_commands\":1,\"write_join\":{write_join}}}"
    )
}

/// A warm open issues two fixed reads plus one read per full or partial window of unit data.
#[test]
fn a_warm_open_reads_a_window_a_command_and_a_clean_stop_writes_a_unit_a_command() {
    const KEYS: u64 = 20_500;
    let composed = restart(&warm_shape(KEYS, None)).0;
    let wide = restart(&warm_shape(KEYS, Some(&record_of(262_144, 0)))).0;
    let joined = restart(&warm_shape(KEYS, Some(&record_of(16_384, 16_384)))).0;
    let windows = |counts: &Restart| (u64::from(counts.units) * UNIT).div_ceil(counts.window) as usize;
    for counts in [composed, wide, joined] {
        assert_eq!((counts.units, counts.entries), (501, KEYS as usize), "{counts:?}");
        assert_eq!((counts.stop.0, counts.open.1), (0, 0), "{counts:?}");
        assert_eq!(counts.open.0, 2 + windows(&counts), "{counts:?}");
        assert_eq!(counts.open.2, 8, "{counts:?}");
    }
    assert_eq!((composed.window, wide.window), (16_384, 262_144));
    assert_eq!((composed.open.0, wide.open.0, joined.open.0), (128, 10, 128));
    assert_eq!((composed.stop.1, wide.stop.1, joined.stop.1), (501, 501, 126));
    assert_eq!((composed.stop.2, wide.stop.2, joined.stop.2), (1002, 1002, 252));
    let single = restart_over(&warm_shape(KEYS, None), true).0;
    assert_eq!((single.open.0, single.open.2), (128, 1), "{single:?}");
    assert!(single.open.3 > composed.open.3, "{single:?} {composed:?}");
}

fn named(variable: &str) -> Option<String> {
    match std::env::var(variable) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => panic!("{variable}: {error}"),
    }
}

#[test]
fn outside_probe_prints_the_commands_of_a_clean_stop_and_of_its_warm_open() {
    let keys = named(KEYS_VARIABLE).unwrap_or_else(|| "2000".to_owned());
    let record = named(RECORD_VARIABLE);
    let one = match named(ARENA_VARIABLE).as_deref() {
        None | Some("cell") => false,
        Some("one") => true,
        Some(other) => panic!("{ARENA_VARIABLE}: {other}"),
    };
    let runs = named(RUNS_VARIABLE).map_or(1, |runs| runs.parse::<usize>().expect("a run count"));
    for keys in keys.split(',') {
        let keys: u64 = keys.parse().expect("a key count");
        let shape = warm_shape(keys, record.as_deref());
        for run in 0..runs {
            let (counts, [stopping, opening]) = restart_over(&shape, one);
            let (stop, open) = (counts.stop, counts.open);
            println!(
                "keys {keys} run {run} window {} units {} entries {} stop reads {} writes {} polls {} wall_us {} \
                 open reads {} writes {} peak {} polls {} wall_us {}",
                counts.window,
                counts.units,
                counts.entries,
                stop.0,
                stop.1,
                stop.2,
                stopping.as_micros(),
                open.0,
                open.1,
                open.2,
                open.3,
                opening.as_micros(),
            );
        }
    }
}
}
