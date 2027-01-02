//! Five-phase runs over the simulated disk against the golden files and a single-extent tape, and the ways a run is cut.

use serde_json::Value;
use sha2::{Digest, Sha256};

use std::cell::{Cell, RefCell};
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::measure::{StepEnds, generator_timed, stepping};
use super::ops::{Class, Pool};
use super::owner::{CellRig, Cut, Opened, Refused, Shape, Turn};
use super::owner_tests::{Exchange, Scratch};
use super::phases::{
    Bench, End, FLOOR, PHASES, Peer, Plan, ROOM_MOST, Ran, Runner, STEP_HELD, Step, Stretch, WATCH,
    ended_behind, five_phases, gate_turn, gated, gated_pooled, read_whole as read_at_once,
};
use super::samples::{FILE_LIMIT, LINE_LIMIT, Samples, row_bytes, unwritten};
use super::sim::Sim;
use super::state;
use super::tape::{Header, Tape};
use super::timed::Sample;
use super::tools::{readable, threaded};
use crate::storage::device::sim::{QuiesceMode, SimControl};
use crate::storage::os::{LinuxPlatform, Platform};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{BufferArena, Operation, ReadEvent, ServingAuthority, Storage};

/// `released` maps successful waits to `Ok(())` so tests can compare outcomes while retaining each `Cut`.
fn released(
    step: &mut Step,
    word: &str,
    clock: (&mut dyn FnMut() -> Option<u64>, u64),
    turn: &mut dyn FnMut(),
) -> Result<(), Cut> {
    super::phases::released(step, word, clock, turn).map(drop)
}

pub(crate) const TAPE: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/tape.jsonl");
pub(crate) const SAMPLES: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/samples.jsonl");
/// Each object in `WARM_TAPE` fits in a single extent.
pub(crate) const WARM_TAPE: &str = include_str!("fixtures/tape.jsonl");
const WARM_WORKLOAD: &str = include_str!("fixtures/workload.json");

const MARKER: u8 = 0xA5;
pub(crate) const FIRST_US: u64 = 5_000_000;
const SECOND_US: u64 = 1_000_000;
const SLOW_US: u64 = 7_000;

pub(crate) fn planned(large: usize) -> Plan {
    Plan {
        shape: Shape {
            bytes: 64 * 1024 * 1024,
            keys: 8 + 9,
            classes: vec![
                Class {
                    metadata: 64,
                    body: 4096,
                },
                Class {
                    metadata: 256,
                    body: large,
                },
            ],
            concurrency: 2,
            record: None,
            cpus: None,
        },
        run: "made-run-1".to_owned(),
        population: 8,
        rate: 3,
        steady_s: 2,
        saturation_s: 1,
        restart_span_s: 3,
        refill_cap_s: 60,
        limit_us: u64::MAX,
        samples_limit: FILE_LIMIT,
        fills: None,
        full: false,
    }
}

pub(crate) fn plan() -> Plan {
    planned(1024 * 1024)
}

fn run_with(plan: &Plan, tape: &str, scratch: &Scratch, step_us: u64) -> (Ran, Vec<u8>) {
    run_over(plan, &Tape::parse(tape).unwrap(), scratch, step_us)
}

fn run_over(plan: &Plan, tape: &Tape, scratch: &Scratch, step_us: u64) -> (Ran, Vec<u8>) {
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    let cap = plan.shape.bytes as usize;
    rig.sim.media.borrow_mut()[cap..].fill(MARKER);
    let ran = five_phases(&mut rig, scratch.path(), plan, tape, || {
        now.set(now.get() + step_us);
        Some(now.get())
    });
    assert_eq!(rig.starts, rig.sim.stops, "every driver started is stopped");
    let behind = rig.sim.media.borrow()[cap..].to_vec();
    (ran, behind)
}

pub(crate) fn ran(plan: &Plan, scratch: &Scratch) -> (Ran, Vec<u8>) {
    run_with(plan, TAPE, scratch, 250)
}

const STEP_US: u64 = 250;
const HELD_TURNS: usize = 8;
const PREPARE_US: u64 = 7_000;

const AMPLE: usize = match <Sim<'static> as Rig<'static>>::PATIENCE {
    Patience::Polls(polls) => polls,
    Patience::Wall(_) => panic!("the simulated rig waits by polls"),
};

struct Watched<'a, 'c, const POLLS: usize = AMPLE> {
    sim: Sim<'a>,
    now: &'c Cell<u64>,
    starts: u32,
    refused_attach: Option<usize>,
    refusal_unproven: bool,
    gone_from_us: Option<u64>,
    unproven_from_us: Option<u64>,
    attached_at: Vec<u64>,
    depths: Vec<u16>,
    caps: Cell<u32>,
    other_cap_at: Option<u32>,
    stepped: Vec<(u64, usize)>,
    loading: Vec<usize>,
    steps: Arc<AtomicUsize>,
    exchange: Option<(u64, Exchange<'a>)>,
    /// When `POLLS < AMPLE` and either `formatting` or `resetting` is true, the rig runs `survey` extra simulation steps per poll, two per buffer-sized chunk of the delta region.
    survey: usize,
    unformatted: bool,
    warmed: bool,
    fallback: bool,
    /// The stop reason of the first look that returned one, which `read_failure` then states.
    ended: Option<String>,
}

impl<'a, 'c> Watched<'a, 'c> {
    fn new(arena: &'a BufferArena<TestPlatform>, shape: &Shape, now: &'c Cell<u64>) -> Self {
        Self::patient(arena, shape, now)
    }
}

impl<'a, 'c, const POLLS: usize> Watched<'a, 'c, POLLS> {
    fn patient(arena: &'a BufferArena<TestPlatform>, shape: &Shape, now: &'c Cell<u64>) -> Self {
        let layout = shape.layout().expect("the shape lays out");
        let region =
            crate::failover::records::delta_blocks(&layout) * crate::storage::IO_UNIT as u64;
        let survey = 2 * region.div_ceil(u64::from(shape.values().buffer_bytes)) as usize;
        Self {
            sim: Sim::shaped(arena, shape),
            now,
            starts: 0,
            refused_attach: None,
            refusal_unproven: false,
            gone_from_us: None,
            unproven_from_us: None,
            attached_at: Vec::new(),
            depths: Vec::new(),
            caps: Cell::new(0),
            other_cap_at: None,
            stepped: Vec::new(),
            loading: Vec::new(),
            steps: Arc::default(),
            exchange: None,
            survey,
            unformatted: false,
            warmed: false,
            fallback: false,
            ended: None,
        }
    }

    fn attaching(&mut self, authority: &ServingAuthority) {
        let warm = super::binding::warm_sourced(authority);
        self.fallback = self.warmed && !warm;
        self.warmed |= warm;
    }
}

impl<'a, const POLLS: usize> Rig<'a> for Watched<'a, '_, POLLS> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

    const PATIENCE: Patience = Patience::Polls(POLLS);

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.starts += 1;
        self.unformatted = false;
        self.attaching(&authority);
        let volume = self.sim.attach(storage, authority);
        self.depths.push(volume.table_report().depth);
        volume
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        if let (Some(from_us), Some(control)) = (self.gone_from_us, self.sim.control())
            && self.now.get() >= from_us
        {
            control.set_gone();
        }
        let room = out.capacity() - out.len();
        self.stepped.push((self.now.get(), room));
        self.steps.fetch_add(1, Relaxed);
        if volume.readiness().initializing()
            && let Some(polls) = self.loading.last_mut()
        {
            *polls += 1;
        }
        let bootstrapping = crate::storage::MetadataOutcome::Bootstrapping;
        let formatting =
            std::mem::take(&mut self.unformatted) && volume.metadata_outcome() == bootstrapping;
        let resetting = std::mem::take(&mut self.fallback);
        if POLLS < AMPLE && (formatting || resetting) {
            for _ in 0..self.survey {
                self.sim.step(volume, out);
            }
        }
        match &mut self.exchange {
            Some((from_us, exchange)) if self.now.get() >= *from_us => {
                exchange.step(&mut self.sim, volume, out);
            }
            _ => self.sim.step(volume, out),
        }
        self.unformatted =
            volume.metadata_outcome() == crate::storage::MetadataOutcome::Unformatted;
        if let (Some(from_us), Some(control)) = (self.unproven_from_us, self.sim.control())
            && self.now.get() >= from_us
        {
            control.set_halted(true);
            control.set_quiesce(QuiesceMode::Unproven);
        }
        if self.ended.is_none() {
            self.ended = super::binding::window_ended(volume).map(str::to_owned);
        }
    }

    fn read_failure(&self) -> Option<String> {
        self.ended.clone().or_else(|| self.sim.read_failure())
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a, const POLLS: usize> CellRig<'a> for Watched<'a, '_, POLLS> {
    fn records(&mut self) -> Option<&mut super::binding::Records> {
        self.sim.records()
    }

    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.sim.arena()
    }

    fn serial(&self) -> &str {
        self.sim.serial()
    }

    fn cap(&self) -> u64 {
        self.caps.set(self.caps.get() + 1);
        match self.other_cap_at {
            Some(call) if call == self.caps.get() => self.sim.cap() + 4096,
            _ => self.sim.cap(),
        }
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.now.set(self.now.get() + PREPARE_US);
        self.sim.authority()
    }

    fn scope(&self) -> (&str, u64) {
        self.sim.scope()
    }

    fn planner(&self) -> super::shape::Planner {
        self.sim.planner()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.attached_at.push(self.now.get());
        self.loading.push(0);
        if self.refused_attach == Some(self.attached_at.len() - 1) {
            return Err(Refused {
                unproven: self.refusal_unproven,
                ..Refused::new("attach")
            });
        }
        self.attaching(&authority);
        let volume = self.sim.try_attach(storage, authority)?;
        self.starts += 1;
        self.depths.push(volume.table_report().depth);
        Ok(volume)
    }

    fn device_dir(&self) -> Result<super::owner::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        let disk = self.sim.driver()?;
        self.starts += 1;
        Ok(disk)
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

impl<'a, const POLLS: usize> Bench<'a> for Watched<'a, '_, POLLS> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        run.stretch(self, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

pub(crate) struct Watch {
    pub(crate) ran: Ran,
    caps: u32,
    starts: u32,
    stops: u32,
    attached_at: Vec<u64>,
    depths: Vec<u16>,
    attached: bool,
    log: Vec<u64>,
    calls: u64,
    writes: Vec<usize>,
    loading: Vec<usize>,
}

#[derive(Clone, Copy, Default)]
struct Faults {
    failed_reading: Option<u64>,
    missing_once: Option<u64>,
    refused_stop: Option<u32>,
    refused_attach: Option<usize>,
    refusal_unproven: bool,
    gone_from_us: Option<u64>,
    unproven_from_us: Option<u64>,
    other_cap_at: Option<u32>,
    jump: Option<(u64, u64)>,
    back_reading: Option<u64>,
    budget: Option<usize>,
    exchange: Option<(u64, bool)>,
}

fn watched(plan: &Plan, tape: &str, scratch: &Scratch, faults: Faults) -> Watch {
    strained::<AMPLE>(plan, tape, scratch, faults)
}

/// `POLLS` limits each wait governed by `Rig::PATIENCE`.
fn strained<const POLLS: usize>(
    plan: &Plan,
    tape: &str,
    scratch: &Scratch,
    faults: Faults,
) -> Watch {
    let Faults {
        failed_reading,
        missing_once,
        refused_stop,
        refused_attach,
        refusal_unproven,
        gone_from_us,
        unproven_from_us,
        other_cap_at,
        jump,
        back_reading,
        budget,
        exchange,
    } = faults;
    let tape = Tape::parse(tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::<POLLS>::patient(&arena, &plan.shape, &now);
    (rig.sim.stop_refused_at, rig.refused_attach) = (refused_stop, refused_attach);
    (rig.gone_from_us, rig.unproven_from_us) = (gone_from_us, unproven_from_us);
    (rig.refusal_unproven, rig.other_cap_at) = (refusal_unproven, other_cap_at);
    rig.sim.budget = budget.unwrap_or(rig.sim.budget);
    rig.exchange = exchange.map(|(from_us, lends)| match lends {
        true => (from_us, Exchange::lending(HELD_TURNS)),
        false => (from_us, Exchange::corrupting(HELD_TURNS)),
    });
    let writes = Rc::new(RefCell::new(Vec::new()));
    let (stopped, live) = (Rc::clone(&writes), RefCell::new(None::<SimControl>));
    rig.sim.watch = Some(Box::new(move |control| {
        if let (Some(driver), None) = (live.replace(control.cloned()), control) {
            stopped.borrow_mut().push(driver.accepted(Operation::Write));
        }
    }));
    let (mut log, mut calls) = (Vec::new(), 0_u64);
    let ran = five_phases(&mut rig, scratch.path(), plan, &tape, || {
        calls += 1;
        if missing_once == Some(calls) {
            return None;
        }
        let reading = log.len() as u64 + 1;
        if failed_reading == Some(reading) {
            return None;
        }
        if back_reading == Some(reading) {
            let back = log.last().map_or(0, |last| last - 1);
            log.push(back);
            return Some(back);
        }
        let jumped = jump.filter(|&(at, _)| at == reading);
        now.set(now.get() + STEP_US + jumped.map_or(0, |(_, by_us)| by_us));
        log.push(now.get());
        Some(now.get())
    });
    Watch {
        ran,
        caps: rig.caps.get(),
        starts: rig.starts,
        stops: rig.sim.stops,
        attached_at: rig.attached_at,
        depths: rig.depths,
        attached: rig.sim.attached(),
        log,
        calls,
        writes: writes.take(),
        loading: rig.loading,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    intended_us: u64,
    start_us: u64,
    end_us: u64,
    op: String,
    key: u64,
    bytes: u64,
    outcome: String,
}

#[derive(Debug, Default)]
pub(crate) struct Phase {
    pub(crate) name: String,
    pub(crate) begin_us: u64,
    pub(crate) command_us: Option<u64>,
    pub(crate) end_us: Option<u64>,
    rows: Vec<Row>,
}

impl Phase {
    fn of(&self, op: &str, outcome: &str) -> Vec<&Row> {
        (self.rows.iter())
            .filter(|row| row.op == op && row.outcome == outcome)
            .collect()
    }

    fn gets(&self) -> Vec<&Row> {
        self.rows.iter().filter(|row| row.op == "get").collect()
    }
}

fn numbered(line: &str) -> String {
    let mut out = String::new();
    for c in line.chars() {
        match (c.is_ascii_digit(), out.ends_with('N')) {
            (true, true) => {}
            (true, false) => out.push('N'),
            (false, _) => out.push(c),
        }
    }
    out
}

/// The first line, each header and phase line with its numbers masked, and the phases with their rows, once every row holds the seven columns in their types and words with `intended_us <= start_us <= end_us <=` its phase's `end_us`.
pub(crate) fn form(text: &str) -> (String, Vec<String>, Vec<Phase>) {
    let body = text.strip_suffix('\n').expect("a last line feed");
    let mut lines = body.split('\n');
    let first = lines.next().unwrap().to_owned();
    let (mut templates, mut phases) = (Vec::new(), Vec::<Phase>::new());
    for line in lines {
        match serde_json::from_str::<Value>(line).unwrap() {
            Value::Object(phase) => {
                templates.push(numbered(line));
                let name = phase["phase"].as_str().unwrap().to_owned();
                if let Some(begin) = phase.get("begin_us") {
                    phases.push(Phase {
                        name,
                        begin_us: begin.as_u64().unwrap(),
                        command_us: phase.get("command_us").map(|at| at.as_u64().unwrap()),
                        ..Phase::default()
                    });
                } else {
                    let open = phases.last_mut().expect("an open phase");
                    assert_eq!((&open.name, open.end_us), (&name, None), "{line}");
                    let end = phase["end_us"].as_u64().unwrap();
                    assert!(open.rows.iter().all(|row| row.end_us <= end), "{line}");
                    assert!(open.command_us.unwrap_or(open.begin_us) <= end, "{line}");
                    open.end_us = Some(end);
                }
            }
            Value::Array(row) => {
                let [intended, start, end, op, key, bytes, outcome] = row.as_slice() else {
                    panic!("{line}");
                };
                let row = Row {
                    intended_us: intended.as_u64().unwrap(),
                    start_us: start.as_u64().unwrap(),
                    end_us: end.as_u64().unwrap(),
                    op: op.as_str().unwrap().to_owned(),
                    key: key.as_u64().unwrap(),
                    bytes: bytes.as_u64().unwrap(),
                    outcome: outcome.as_str().unwrap().to_owned(),
                };
                assert!(
                    row.intended_us <= row.start_us && row.start_us <= row.end_us,
                    "{line}"
                );
                let words = match row.op.as_str() {
                    "get" => ["hit", "miss", "refused", "error", "mismatched"].as_slice(),
                    "fill" => ["acked", "refused", "error"].as_slice(),
                    _ => panic!("{line}"),
                };
                assert!(words.contains(&row.outcome.as_str()), "{line}");
                let open = phases.last_mut().expect("a row stands inside a phase");
                assert_eq!(open.end_us, None, "{line}");
                open.rows.push(row);
            }
            _ => panic!("{line}"),
        }
    }
    for phase in &phases {
        let first = phase.command_us.unwrap_or(phase.begin_us);
        assert!(phase.begin_us <= first, "{}", phase.name);
        let rows = &phase.rows;
        assert!(
            rows.iter().all(|row| first <= row.intended_us),
            "{}",
            phase.name
        );
    }
    (first, templates, phases)
}

#[test]
fn the_reader_of_the_samples_form_keeps_a_mismatched_get_in_its_phase_and_refuses_a_mismatched_fill()
 {
    use super::ops::{Op, Outcome};
    let header = Header {
        kind: "made".to_owned(),
        seed: 6,
        workload_sha256: "ab".to_owned(),
    };
    let sample = |number: u64, outcome| Sample {
        intended_us: number,
        start_us: number,
        end_us: number,
        op: Op::Get,
        key: number,
        bytes: number,
        outcome,
    };
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "r").unwrap();
    samples.begin("steady", 1, None).unwrap();
    samples.take(sample(7, Outcome::Hit)).unwrap();
    samples.take(sample(8, Outcome::Mismatched)).unwrap();
    samples.end(9).unwrap();
    let text = samples.text().to_owned();
    let (_, _, phases) = form(&text);
    let [steady] = phases.as_slice() else {
        panic!("{text}");
    };
    let mismatched: Vec<u64> = (steady.of("get", "mismatched").iter())
        .map(|row| row.key)
        .collect();
    assert_eq!((steady.rows.len(), mismatched), (2, vec![8]), "{text}");
    let row = "\"get\",8,8,\"mismatched\"]";
    assert_eq!(text.matches(row).count(), 1, "{text}");
    let filled = text.replace(row, "\"fill\",8,8,\"mismatched\"]");
    assert!(std::panic::catch_unwind(|| form(&filled)).is_err());
}

fn acked(phase: &Phase) -> Vec<u64> {
    (phase.of("fill", "acked").iter())
        .map(|row| row.key)
        .collect()
}

fn cut_of(ran: &Ran) -> Option<&str> {
    ran.cut.as_ref().map(|cut| cut.what.as_str())
}

fn times_each(keys: impl Iterator<Item = u64>) -> [usize; 8] {
    let mut times = [0; 8];
    for key in keys {
        times[key as usize] += 1;
    }
    times
}

fn offsets(phase: &Phase, from_us: u64) -> Vec<(u64, u64)> {
    (phase.gets().iter())
        .map(|row| (row.intended_us - from_us, row.key))
        .collect()
}

pub(crate) fn lines_of(tape: &str, section: &str) -> Vec<Value> {
    let opening = format!("{{\"section\":\"{section}\",");
    (tape.lines())
        .skip_while(|line| !line.starts_with(&opening))
        .skip(1)
        .take_while(|line| line.starts_with('['))
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn taped(tape: &str, section: &str) -> Vec<(u64, u64)> {
    (lines_of(tape, section).iter())
        .map(|row| (row[0].as_u64().unwrap_or(0), row[2].as_u64().unwrap()))
        .collect()
}

fn opens(ran: &Ran) -> Vec<(Opened, &str, bool, bool)> {
    (ran.opens.iter())
        .map(|open| {
            (
                open.open,
                open.reason_code.as_str(),
                open.owner_file,
                open.fallback,
            )
        })
        .collect()
}

/// Five phases over the simulated disk write a samples file whose header and phase lines equal the golden file's once each number is masked, with the block behind the cap untouched. Each phase holds its rows: load and refill fill the population, steady issues the first `rate * steady_s` open rows at their offsets from `begin_us` and answers each miss by one fill, saturation starts no row at or past its end, and the restart replays the open section from `command_us`. Its checkpoint names objects of several extents, so that open is cold as the harness's fallback under `Unloadable`.
#[test]
fn five_phases_write_a_samples_file_of_the_golden_form() {
    let (plan, scratch) = (plan(), Scratch::new());
    let (ran, behind) = ran(&plan, &scratch);
    assert_eq!(ran.cut, None);
    assert!(behind.len() == 4096 && behind.iter().all(|&byte| byte == MARKER));
    assert!(ran.samples.whole());
    let text = ran.samples.text();
    let (first, templates, phases) = form(text);
    let (golden_first, golden_templates, _) = form(SAMPLES);
    assert_eq!(
        (first, templates),
        (golden_first, golden_templates),
        "{text}"
    );
    let [load, steady, saturation, restart, refill] = phases.as_slice() else {
        panic!("{text}");
    };
    let rate = lines_of(TAPE, "open").len() as u64 / plan.restart_span_s;
    let body = plan.shape.classes[1].body as u64;
    for phase in &phases {
        assert!(phase.rows.iter().all(|row| row.bytes == body), "{text}");
        let unserved =
            |row: &&Row| matches!(row.outcome.as_str(), "refused" | "error" | "mismatched");
        assert_eq!(phase.rows.iter().filter(unserved).count(), 0, "{text}");
    }

    assert_eq!(acked(load), (0..8).collect::<Vec<u64>>());
    assert_eq!((load.rows.len(), refill.rows.len()), (8, 8));
    assert_eq!(acked(refill), (0..8).collect::<Vec<u64>>());
    let closed = (load.rows.iter())
        .chain(&refill.rows)
        .chain(saturation.gets());
    for row in closed {
        assert_eq!(row.intended_us, row.start_us, "{row:?}");
    }

    let steady_rows = (rate * plan.steady_s) as usize;
    assert_eq!(steady_rows, 6);
    assert_eq!(
        offsets(steady, steady.begin_us),
        taped(TAPE, "open")[..steady_rows]
    );
    let missed = steady.of("get", "miss");
    assert!(!missed.is_empty(), "the steady rows hold a miss");
    for miss in &missed {
        let fills: Vec<_> = (steady.of("fill", "acked").into_iter())
            .filter(|fill| fill.key == miss.key)
            .collect();
        assert_eq!(fills.len(), 1, "{text}");
        assert_eq!(fills[0].intended_us, miss.intended_us);
        assert!(fills[0].start_us >= miss.end_us);
    }

    let until = saturation.begin_us + plan.saturation_s * SECOND_US;
    let cycle = taped(TAPE, "saturation");
    assert!(saturation.rows.len() > cycle.len(), "{text}");
    assert!(saturation.rows.iter().all(|row| row.start_us < until));
    assert!(saturation.rows.iter().all(|row| row.outcome == "hit"));
    let issued = offsets(saturation, 0);
    assert!(issued.len() >= 2 * cycle.len(), "{text}");
    for (at, &(start_us, key)) in issued.iter().enumerate() {
        assert_eq!(key, cycle[at % cycle.len()].1, "row {at} at {start_us}");
    }

    let command_us = restart.command_us.expect("the restart's command instant");
    assert_eq!(offsets(restart, command_us), taped(TAPE, "open"));

    assert_eq!(
        opens(&ran),
        [
            (Opened::Cold, "Open", false, false),
            (Opened::Cold, "Unloadable", true, true),
            (Opened::Cold, "Open", false, false),
        ]
    );
    assert!(
        ran.opens
            .windows(2)
            .all(|pair| pair[0].session < pair[1].session)
    );
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
}

/// With every object inside one extent the restart's open reads `warm`: gets of keys the load phase wrote, and of the key a steady miss filled, hit inside the span, and the fill behind the restart's one miss reads `refused` under the missed request's intended time, since a tenure that opened warm refuses every fill on this path.
#[test]
fn a_restart_of_single_extent_objects_opens_warm_and_recovers_its_hits() {
    let (plan, scratch) = (planned(200_000), Scratch::new());
    let (ran, _) = run_with(&plan, WARM_TAPE, &scratch, 250);
    assert_eq!(ran.cut, None);
    let text = ran.samples.text();
    let (_, templates, phases) = form(text);
    assert_eq!(templates, form(SAMPLES).1, "{text}");
    assert_eq!(
        opens(&ran),
        [
            (Opened::Cold, "Open", false, false),
            (Opened::Warm, "Open", true, false),
            (Opened::Cold, "Open", false, false),
        ]
    );
    let small: Vec<u64> = (lines_of(WARM_TAPE, "load").iter())
        .chain(&lines_of(WARM_TAPE, "open"))
        .filter(|row| row[3] == 0)
        .map(|row| row[2].as_u64().unwrap())
        .collect();
    assert!(!small.is_empty());
    for phase in &phases {
        assert!(!phase.rows.is_empty());
        for row in &phase.rows {
            let body = if small.contains(&row.key) {
                4096
            } else {
                200_000
            };
            assert_eq!(row.bytes, body, "{row:?}");
        }
    }
    let restart = &phases[3];
    let command_us = restart.command_us.unwrap();
    assert_eq!(offsets(restart, command_us), taped(WARM_TAPE, "open"));
    let hits = restart.of("get", "hit");
    let loaded: Vec<_> = hits.iter().filter(|row| row.key < 8).collect();
    assert!(!loaded.is_empty(), "{text}");
    let span = command_us + plan.restart_span_s * SECOND_US;
    assert!(loaded.iter().all(|row| row.end_us < span));
    assert!(
        hits.iter().any(|row| row.key == 8),
        "the key a steady miss filled is in the checkpoint: {text}"
    );
    let missed = restart.of("get", "miss");
    assert_eq!(
        missed.iter().map(|row| row.key).collect::<Vec<_>>(),
        [9],
        "{text}"
    );
    let refused = restart.of("fill", "refused");
    assert_eq!(
        refused
            .iter()
            .map(|row| (row.key, row.intended_us))
            .collect::<Vec<_>>(),
        [(9, missed[0].intended_us)]
    );
    assert_eq!(restart.of("fill", "acked").len(), 0, "{text}");
    assert_eq!(restart.gets().len(), hits.len() + 1);
}

/// Load fills every object at version 2 and each get asks for version 1, so a get of a loaded key reads the right bytes of the wrong version in each phase that gets.
#[test]
fn a_run_whose_gets_ask_for_another_version_than_its_load_wrote_reads_them_mismatched() {
    let (plan, scratch) = (planned(200_000), Scratch::new());
    let tape = Tape::parse(WARM_TAPE).unwrap().loaded_at(2);
    let (ran, _) = run_over(&plan, &tape, &scratch, 250);
    let text = ran.samples.text();
    let (_, _, phases) = form(text);
    for phase in &phases[1..4] {
        let loaded = |row: &&&Row| row.key < 8;
        let mismatched = phase.of("get", "mismatched");
        assert!(mismatched.iter().filter(loaded).count() > 0, "{text}");
        assert_eq!(
            phase.of("get", "hit").iter().filter(loaded).count(),
            0,
            "{text}"
        );
    }
}

/// On the simulated disk, poll `WARM_TURNS` completes the warm load of `WARM_TAPE`'s checkpoint.
const WARM_TURNS: usize = 11;

/// When the rig's patience is one poll short of the warm load but the restart span covers it, the restart opens warm on a single attach and hits a loaded key before the span ends.
#[test]
fn a_restart_s_warm_load_that_outlasts_the_rig_s_patience_inside_the_span_opens_warm() {
    let (plan, faults) = (planned(200_000), Faults::default());
    let watch = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), faults);
    let text = watch.ran.samples.text();
    assert_eq!(watch.ran.cut, None, "{text}");
    assert_eq!(
        opens(&watch.ran),
        [
            (Opened::Cold, "Open", false, false),
            (Opened::Warm, "Open", true, false),
            (Opened::Cold, "Open", false, false),
        ]
    );
    assert_eq!(watch.attached_at.len(), 3);
    assert_eq!(watch.loading[1], WARM_TURNS);
    let (_, _, phases) = form(text);
    let restart = &phases[3];
    let until_us = restart.command_us.unwrap() + plan.restart_span_s * SECOND_US;
    let loaded = |row: &&Row| row.key < plan.population && row.end_us < until_us;
    assert!(restart.of("get", "hit").iter().any(loaded), "{text}");
    assert_eq!((watch.starts, watch.attached), (watch.stops, false));
}

#[test]
fn a_restart_whose_span_ends_at_a_turn_of_its_warm_wait_falls_back_cold_as_bootstrapping() {
    let (plan, none) = (planned(200_000), Faults::default());
    let whole = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), none);
    let (_, _, phases) = form(whole.ran.samples.text());
    let command_us = phases[3].command_us.unwrap();
    let command = reading_of(&whole, command_us);
    let span_us = plan.restart_span_s * SECOND_US;
    let until_us = command_us + span_us;
    let landing = |turn: u64, at_us: u64| Faults {
        jump: Some((command + turn, at_us - command_us - turn * STEP_US)),
        ..none
    };
    let open = taped(WARM_TAPE, "open");
    let overdue = open.iter().filter(|row| row.0 + 300_000 <= span_us);
    let behind = format!(
        "replay-behind: restart reached its cutoff {until_us} with {} rows unstarted that were due 300000 us or more before it",
        overdue.count()
    );
    let last = WARM_TURNS as u64;
    let landings = [
        (1, until_us),
        (2, until_us),
        (last, until_us),
        (2, until_us + 1),
        (last, until_us + STEP_US),
    ];
    for (turn, at_us) in landings {
        let (scratch, at) = (Scratch::new(), format!("turn {turn} at {at_us}"));
        let late = landing(turn, at_us);
        let watch = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &scratch, late);
        let read = watch.log[(command + turn) as usize - 1];
        assert_eq!(read, at_us, "{at}");
        assert_eq!(
            opens(&watch.ran)[1..],
            [(Opened::Cold, "Bootstrapping", true, true)],
            "{at}"
        );
        assert_eq!(watch.attached_at.len(), 3, "{at}");
        assert_eq!(watch.loading[1], turn as usize - 1, "{at}");
        let next = whole.ran.opens[2].session;
        assert_eq!(watch.ran.opens[1].session, next, "{at}");
        assert_eq!(cut_of(&watch.ran), Some(behind.as_str()), "{at}");
        assert_eq!((watch.starts, watch.attached), (watch.stops, false), "{at}");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner, None, "{at}");

        let limited = Plan {
            limit_us: until_us,
            ..plan.clone()
        };
        let watch = strained::<{ WARM_TURNS - 1 }>(&limited, WARM_TAPE, &Scratch::new(), late);
        let read = watch.log[(command + turn) as usize - 1];
        assert_eq!(read, at_us, "{at}");
        assert_eq!(cut_of(&watch.ran), Some("limit"), "{at}");
        let refused = &watch.ran.opens[1];
        let stopped = refused.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!(
            (refused.open, refused.reason_code.as_str(), stopped),
            (Opened::Refused, "warm-wait", Some("limit")),
            "{at}"
        );
        let polls = (watch.attached_at.len(), watch.loading[1]);
        assert_eq!(polls, (2, turn as usize - 1), "{at}");

        let admitted_us = at_us + STEP_US;
        let replayed_us = admitted_us + PREPARE_US + STEP_US;
        let limits = [
            (at_us + 1, None),
            (admitted_us, None),
            (admitted_us + 1, Some("limit")),
            (at_us + 2 * STEP_US, Some("limit")),
            (replayed_us, Some("limit")),
            (replayed_us + 1, Some(behind.as_str())),
        ];
        for (limit_us, cold) in limits {
            let (scratch, at) = (Scratch::new(), format!("{at}, limit {limit_us}"));
            let limited = Plan {
                limit_us,
                ..plan.clone()
            };
            let watch = strained::<{ WARM_TURNS - 1 }>(&limited, WARM_TAPE, &scratch, late);
            let reads = &watch.log[(command + turn) as usize - 1..];
            let last = &watch.ran.opens[1];
            let stopped = last.cut.as_ref().map(|cut| cut.what.as_str());
            let entry = (last.open, last.reason_code.as_str(), stopped);
            let owner = state::read(scratch.path(), state::OWNER).unwrap();
            assert_eq!(watch.ran.opens.len(), 2, "{at}");
            assert_eq!(watch.loading[1], turn as usize - 1, "{at}");
            assert_eq!((watch.starts, watch.attached), (watch.stops, false), "{at}");
            let (_, _, begun) = form(watch.ran.samples.text());
            assert_eq!(names(&begun), PHASES[..4], "{at}");
            assert_eq!((begun[3].end_us, begun[3].rows.len()), (None, 0), "{at}");
            let Some(cut) = cold else {
                assert_eq!(reads, [at_us, admitted_us], "{at}");
                assert_eq!(cut_of(&watch.ran), Some("limit"), "{at}");
                assert_eq!(entry, (Opened::Refused, "attach", Some("limit")), "{at}");
                assert_eq!(watch.attached_at.len(), 2, "{at}");
                assert!(owner.is_some(), "{at}");
                continue;
            };
            assert_eq!(reads, [at_us, admitted_us, replayed_us], "{at}");
            assert_eq!(cut_of(&watch.ran), Some(cut), "{at}");
            assert_eq!(entry, (Opened::Cold, "Bootstrapping", None), "{at}");
            assert_eq!((last.owner_file, last.fallback), (true, true), "{at}");
            assert_eq!(watch.attached_at[2..], [replayed_us - STEP_US], "{at}");
            assert_eq!(owner, None, "{at}");
        }
    }
    let under = landing(last, until_us - 1);
    let watch = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), under);
    assert_eq!(
        opens(&watch.ran)[1..],
        [(Opened::Warm, "Open", true, false)]
    );
    assert_eq!(watch.loading[1], WARM_TURNS);
    assert_eq!(cut_of(&watch.ran), Some(behind.as_str()));
    let (_, _, ran) = form(watch.ran.samples.text());
    assert_eq!(names(&ran), PHASES[..4]);
    assert_eq!((ran[3].end_us, ran[3].rows.len()), (None, 0));
}

/// A failed warm-wait reading cuts the run as `clock`; a reading that reaches the run limit cuts the run as `limit`. Each earlier turn receives one poll, and the cut precedes the failing turn's poll. The warm volume is the final attachment. The open records `refused` as `warm-wait`. The warm volume's driver stops; a refused driver stop follows the cut.
#[test]
fn a_failed_or_limit_reading_in_the_restart_s_warm_wait_cuts_the_run_behind_the_warm_volume_s_shut()
{
    let (plan, none) = (planned(200_000), Faults::default());
    let whole = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), none);
    let (_, _, phases) = form(whole.ran.samples.text());
    let command = reading_of(&whole, phases[3].command_us.unwrap());
    for turn in [1, 2, WARM_TURNS as u64] {
        let reading = command + turn;
        let clock = Faults {
            failed_reading: Some(reading),
            ..none
        };
        let once = Faults {
            back_reading: Some(reading),
            ..none
        };
        let missing = Faults {
            missing_once: Some(reading),
            ..none
        };
        let limited = Plan {
            limit_us: whole.log[reading as usize - 1],
            ..plan.clone()
        };
        let rows = [
            (plan.clone(), clock, "clock"),
            (plan.clone(), once, "clock once"),
            (plan.clone(), missing, "clock missing"),
            (limited, none, "limit"),
        ];
        for (plan, faults, row) in rows {
            let named = row.split(' ').next().unwrap();
            let (scratch, at) = (Scratch::new(), format!("{row} at turn {turn}"));
            let watch = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &scratch, faults);
            assert_eq!(cut_of(&watch.ran), Some(named), "{at}");
            let unread = faults.failed_reading.or(faults.missing_once).is_some();
            let logged = reading - u64::from(unread);
            assert_eq!(
                (watch.calls, watch.log.len() as u64),
                (reading, logged),
                "{at}"
            );
            assert_eq!(watch.ran.opens.len(), 2, "{at}");
            let last = &watch.ran.opens[1];
            let stopped = last.cut.as_ref().map(|cut| cut.what.as_str());
            assert_eq!(
                (last.open, last.reason_code.as_str(), stopped),
                (Opened::Refused, "warm-wait", Some(named)),
                "{at}"
            );
            assert_eq!((last.fallback, last.stop.as_deref()), (false, None), "{at}");
            assert_eq!(watch.attached_at.len(), 2, "{at}");
            assert_eq!(watch.loading[1], turn as usize - 1, "{at}");
            assert_eq!((watch.starts, watch.attached), (watch.stops, false), "{at}");
            let owner = state::read(scratch.path(), state::OWNER).unwrap();
            assert!(owner.is_some(), "{at}");
            let (_, _, begun) = form(watch.ran.samples.text());
            assert_eq!(names(&begun), PHASES[..4], "{at}");
            assert_eq!((begun[3].end_us, begun[3].rows.len()), (None, 0), "{at}");

            let refused = Faults {
                refused_stop: Some(watch.stops),
                ..faults
            };
            let unstopped =
                strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), refused);
            let behind = format!("{named}; stop stop-driver");
            assert_eq!(cut_of(&unstopped.ran), Some(behind.as_str()), "{at}");
            let stop = unstopped.ran.opens[1].stop.as_deref();
            assert_eq!(stop, Some("stop-driver"), "{at}");
            assert_eq!(unstopped.loading[1], turn as usize - 1, "{at}");
            assert_eq!(unstopped.calls, reading, "{at}");
        }
    }
}

#[test]
fn a_failed_or_limit_command_reading_cuts_the_restart_ahead_of_its_warm_load_s_first_poll() {
    let (plan, none) = (planned(200_000), Faults::default());
    let whole = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), none);
    let (_, _, phases) = form(whole.ran.samples.text());
    let command_us = phases[3].command_us.unwrap();
    let command = reading_of(&whole, command_us);
    let clock = Faults {
        failed_reading: Some(command),
        ..none
    };
    let once = Faults {
        back_reading: Some(command),
        ..none
    };
    let missing = Faults {
        missing_once: Some(command),
        ..none
    };
    let limited = Plan {
        limit_us: command_us,
        ..plan.clone()
    };
    let rows = [
        (plan.clone(), clock, "clock"),
        (plan.clone(), once, "clock"),
        (plan.clone(), missing, "clock"),
        (limited, none, "limit"),
    ];
    for (plan, faults, named) in rows {
        let watch = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), faults);
        assert_eq!(cut_of(&watch.ran), Some(named));
        let unread = faults.failed_reading.or(faults.missing_once).is_some();
        let logged = command - u64::from(unread);
        assert_eq!(
            (watch.calls, watch.log.len() as u64),
            (command, logged),
            "{named}"
        );
        let last = &watch.ran.opens[1];
        let stopped = last.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!(
            (last.open, last.reason_code.as_str(), stopped),
            (Opened::Refused, "warm-wait", Some(named))
        );
        let polls = (watch.attached_at.len(), watch.loading[1]);
        assert_eq!(polls, (2, 0), "{named}");
        assert_eq!(
            (watch.starts, watch.attached),
            (watch.stops, false),
            "{named}"
        );
        let (_, _, begun) = form(watch.ran.samples.text());
        assert_eq!(names(&begun), PHASES[..3], "{named}");
    }
}

#[test]
fn the_usage_text_states_the_restart_s_warm_wait_in_the_words_of_its_runs() {
    let (plan, none) = (planned(200_000), Faults::default());
    let whole = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), none);
    let text = whole.ran.samples.text();
    let (_, _, phases) = form(text);
    let (begin_us, command_us) = (phases[3].begin_us, phases[3].command_us.unwrap());
    let line =
        format!("{{\"phase\":\"restart\",\"begin_us\":{begin_us},\"command_us\":{command_us}}}\n");
    assert!(text.contains(&line), "{text}");
    let first = reading_of(&whole, command_us) + 1;
    let jumped = Faults {
        jump: Some((first, plan.restart_span_s * SECOND_US - STEP_US)),
        ..none
    };
    let clock = Faults {
        failed_reading: Some(first),
        ..none
    };
    let limited = Plan {
        limit_us: whole.log[first as usize - 1],
        ..plan.clone()
    };
    let late = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), jumped);
    let failed = strained::<{ WARM_TURNS - 1 }>(&plan, WARM_TAPE, &Scratch::new(), clock);
    let limit = strained::<{ WARM_TURNS - 1 }>(&limited, WARM_TAPE, &Scratch::new(), none);
    let over_us = late.log[first as usize - 1];
    assert_eq!(over_us, command_us + plan.restart_span_s * SECOND_US);
    let limits = (over_us + STEP_US, over_us + 2 * STEP_US);
    let under = |limit_us: u64| {
        let limited = Plan {
            limit_us,
            ..plan.clone()
        };
        strained::<{ WARM_TURNS - 1 }>(&limited, WARM_TAPE, &Scratch::new(), jumped)
    };
    let (unadmitted, replayed) = (under(limits.0), under(limits.1));
    let reads = |watch: &Watch| watch.log[first as usize - 1..].to_vec();
    assert_eq!(reads(&unadmitted), [over_us, limits.0]);
    assert_eq!(unadmitted.attached_at.len(), 2);
    let replay_us = *replayed.log.last().unwrap();
    assert_eq!(reads(&replayed), [over_us, limits.0, replay_us]);
    assert!(limits.0 < limits.1 && limits.1 <= replay_us);
    assert_eq!(replayed.attached_at.len(), 3);
    let (fallback, refused) = (&late.ran.opens[1], &failed.ran.opens[1]);
    let (unattached, cold) = (&unadmitted.ran.opens[1], &replayed.ran.opens[1]);
    let behind = cut_of(&late.ran).and_then(|cut| cut.split(':').next());
    let outcomes = format!(
        "At a reading at or past that instant and under the command's limit with the load still running, the open shuts the warm volume and, where the reading ahead of the fallback's attach stands under the limit too, attaches {} as the fallback with the reason {}; the span has then passed, and the restart is cut with {} where the first reading of its replay stands at or past the command's limit, and as {} where that reading stands under the limit and a row was due the slack or more before the span's end. Where the reading ahead of the fallback's attach stands at or past the limit, the open starts no {} attach, the run is cut with {}, and that open's entry reads {} with the reason {}. A failed reading in that wait, or one at or past the command's limit, shuts the warm volume and cuts the run with {} or {}, and that open's entry reads {} with the reason {}.",
        cold.open.word(),
        cold.reason_code,
        cut_of(&replayed.ran).unwrap(),
        behind.unwrap(),
        fallback.open.word(),
        cut_of(&unadmitted.ran).unwrap(),
        unattached.open.word(),
        unattached.reason_code,
        cut_of(&failed.ran).unwrap(),
        cut_of(&limit.ran).unwrap(),
        refused.open.word(),
        refused.reason_code,
    );
    assert_eq!(
        (cold.open, &cold.reason_code),
        (fallback.open, &fallback.reason_code)
    );
    let stated = super::inputs_tests::usage_words();
    assert_eq!(stated.matches(&outcomes).count(), 1, "{outcomes}");
    let bound = "The restart's open gives its warm load the restart's span: each turn of the load's wait starts with a reading of the run's clock, and the load is polled in that turn while the reading stands under the reading ahead of the open's first attach, which the samples file's restart line states as command_us, plus durations.restart_span_s.";
    assert_eq!(stated.matches(bound).count(), 1);
}

#[test]
fn an_attach_that_takes_the_restart_s_whole_span_is_cut_as_a_replay_behind() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let command_us = phases[3].command_us.unwrap();
    let span_us = plan().restart_span_s * SECOND_US;
    let command = reading_of(&whole, command_us);
    let mut open = taped(TAPE, "open");
    open.sort_unstable();
    for (jump_us, cut) in [(span_us, true), (SECOND_US, false)] {
        let late = Faults {
            jump: Some((command + 1, jump_us)),
            ..Faults::default()
        };
        let watch = watched(&plan(), TAPE, &Scratch::new(), late);
        let (_, _, ran) = form(watch.ran.samples.text());
        let restart = &ran[3];
        assert_eq!(restart.command_us, Some(command_us));
        assert_eq!(watch.starts, watch.stops);
        if !cut {
            assert_eq!(watch.ran.cut, None);
            assert!(restart.end_us.is_some());
            let mut replayed = offsets(restart, command_us);
            replayed.sort_unstable();
            assert_eq!(replayed, open);
            continue;
        }
        let until_us = command_us + span_us;
        let due = open.iter().filter(|row| row.0 + 300_000 <= span_us);
        let named = format!(
            "replay-behind: restart reached its cutoff {until_us} with {} rows unstarted that were due 300000 us or more before it",
            due.count()
        );
        assert_eq!(cut_of(&watch.ran), Some(named.as_str()));
        assert!(restart.end_us.is_none() && restart.rows.is_empty());
        assert_eq!(names(&ran), PHASES[..4]);
    }
}

#[test]
fn a_fallback_admitted_past_the_restart_s_span_behind_a_refused_warm_load_is_a_replay_behind() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let command_us = phases[3].command_us.unwrap();
    let span_us = plan().restart_span_s * SECOND_US;
    let until_us = command_us + span_us;
    let command = reading_of(&whole, command_us);
    let admitted = reading_of(&whole, whole.attached_at[2] - PREPARE_US);
    assert!(command + 1 < admitted);
    let mut open = taped(TAPE, "open");
    open.sort_unstable();
    for (jump_us, cut) in [(span_us, true), (SECOND_US, false)] {
        let late = Faults {
            jump: Some((admitted, jump_us)),
            ..Faults::default()
        };
        let watch = watched(&plan(), TAPE, &Scratch::new(), late);
        let (_, _, ran) = form(watch.ran.samples.text());
        let restart = &ran[3];
        assert_eq!(restart.command_us, Some(command_us));
        assert_eq!(watch.starts, watch.stops);
        assert_eq!(
            opens(&watch.ran)[1],
            (Opened::Cold, "Unloadable", true, true)
        );
        assert_eq!(watch.loading[1], whole.loading[1]);
        let read = |reading: u64| watch.log[reading as usize - 1];
        assert!(read(admitted - 1) < until_us);
        assert_eq!(read(admitted) >= until_us, cut);
        if !cut {
            assert_eq!(watch.ran.cut, None);
            assert!(restart.end_us.is_some());
            let mut replayed = offsets(restart, command_us);
            replayed.sort_unstable();
            assert_eq!(replayed, open);
            continue;
        }
        let due = open.iter().filter(|row| row.0 + 300_000 <= span_us);
        let named = format!(
            "replay-behind: restart reached its cutoff {until_us} with {} rows unstarted that were due 300000 us or more before it",
            due.count()
        );
        assert_eq!(cut_of(&watch.ran), Some(named.as_str()));
        assert!(restart.end_us.is_none() && restart.rows.is_empty());
        assert_eq!(names(&ran), PHASES[..4]);
    }
}

#[test]
fn a_restart_of_one_second_that_stalls_behind_its_first_row_is_cut_for_the_rows_it_left() {
    let short = Plan {
        steady_s: 3,
        restart_span_s: 1,
        ..plan()
    };
    let whole = watched(&short, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(whole.ran.cut, None);
    let (_, _, phases) = form(whole.ran.samples.text());
    let restart = &phases[3];
    let command_us = restart.command_us.unwrap();
    let first = restart.rows.iter().map(|row| row.start_us).min().unwrap();
    assert_eq!(offsets(restart, command_us), taped(TAPE, "open")[..3]);
    let stalled = Faults {
        jump: Some((reading_of(&whole, first) + 1, SECOND_US)),
        ..Faults::default()
    };
    let watch = watched(&short, TAPE, &Scratch::new(), stalled);
    let until_us = command_us + SECOND_US;
    let named = format!(
        "replay-behind: restart reached its cutoff {until_us} with 2 rows unstarted that were due 100000 us or more before it"
    );
    assert_eq!(cut_of(&watch.ran), Some(named.as_str()));
    let (_, _, cut) = form(watch.ran.samples.text());
    assert_eq!(names(&cut), PHASES[..4]);
    assert!(cut[3].end_us.is_none() && cut[3].gets().len() == 1);
    assert_eq!(watch.starts, watch.stops);
}

/// A restart span of two seconds replays the six open rows whose instants lie inside it and starts none at or past `command_us` plus the span.
#[test]
fn a_restart_issues_no_row_at_or_past_its_span() {
    let scratch = Scratch::new();
    let plan = Plan {
        steady_s: 3,
        restart_span_s: 2,
        ..plan()
    };
    let ran = ran(&plan, &scratch).0;
    assert_eq!(ran.cut, None);
    let (_, _, phases) = form(ran.samples.text());
    let restart = &phases[3];
    let command_us = restart.command_us.unwrap();
    assert_eq!(offsets(restart, command_us), taped(TAPE, "open")[..6]);
    let span = command_us + 2 * SECOND_US;
    assert!(restart.rows.iter().all(|row| row.start_us < span));
}

#[test]
fn the_restart_s_cutoff_and_the_refill_s_cap_count_from_command_us() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let command = |phase: &Phase| reading_of(&whole, phase.command_us.unwrap());

    let span_us = plan().restart_span_s * SECOND_US;
    let late_us = SECOND_US + SECOND_US / 2;
    let delayed = Faults {
        jump: Some((command(&phases[3]), late_us)),
        ..Faults::default()
    };
    let watch = watched(&plan(), TAPE, &Scratch::new(), delayed);
    assert_eq!(watch.ran.cut, None);
    let text = watch.ran.samples.text();
    let (_, _, ran) = form(text);
    let restart = &ran[3];
    let command_us = restart.command_us.unwrap();
    assert!(command_us - restart.begin_us > late_us);
    assert_eq!(offsets(restart, command_us), taped(TAPE, "open"), "{text}");
    let behind: Vec<_> = (restart.gets().into_iter())
        .filter(|row| row.intended_us >= restart.begin_us + span_us)
        .collect();
    assert!(!behind.is_empty(), "{text}");
    assert!(behind.iter().all(|row| row.start_us < command_us + span_us));

    let cap_us = plan().refill_cap_s * SECOND_US;
    let delayed = Faults {
        jump: Some((command(&phases[4]), cap_us + SECOND_US)),
        ..Faults::default()
    };
    let watch = watched(&plan(), TAPE, &Scratch::new(), delayed);
    assert_eq!(watch.ran.cut, None);
    let text = watch.ran.samples.text();
    let (_, _, ran) = form(text);
    let refill = &ran[4];
    assert!(refill.command_us.unwrap() - refill.begin_us > cap_us);
    assert_eq!(acked(refill), (0..8).collect::<Vec<u64>>(), "{text}");
    assert!(refill.end_us.is_some());
}

#[test]
fn a_refill_past_its_cap_cuts_the_run() {
    let scratch = Scratch::new();
    let plan = Plan {
        refill_cap_s: 0,
        ..plan()
    };
    let ran = ran(&plan, &scratch).0;
    assert_eq!(cut_of(&ran), Some("refill-cap"));
    assert!(!ran.samples.whole());
    let last = ran.samples.text().lines().last().unwrap();
    assert!(last.contains("\"refill\",\"begin_us\""));

    let scratch = Scratch::new();
    let slow = Plan {
        refill_cap_s: 1,
        ..plan
    };
    let ran = run_with(&slow, TAPE, &scratch, SLOW_US).0;
    assert_eq!(cut_of(&ran), Some("refill-cap"));
    let (_, _, phases) = form(ran.samples.text());
    let (load, refill) = (&phases[0], &phases[4]);
    assert!(load.end_us.unwrap() - load.begin_us > SECOND_US);
    assert!(refill.end_us.is_none());
    let filled = refill.of("fill", "acked").len();
    assert!(
        (1..8).contains(&filled),
        "{filled} of 8 fills end ahead of the cap"
    );
    assert_eq!(filled, refill.rows.len());
    assert_eq!(ran.opens.len(), 3);
}

pub(crate) fn refill_gone(scratch: &Scratch) -> (Watch, Watch) {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let first = (phases[4].rows.iter().map(|row| row.start_us).min()).unwrap();
    let gone = Faults {
        gone_from_us: Some(first),
        ..Faults::default()
    };
    let watch = watched(&plan(), TAPE, scratch, gone);
    (whole, watch)
}

#[test]
fn a_refill_whose_fills_fail_writes_each_row_and_closes_its_phase() {
    let (whole, watch) = refill_gone(&Scratch::new());
    let kept = whole.ran.samples.text();
    assert_eq!(watch.ran.cut, None);
    let text = watch.ran.samples.text();
    let opening = kept.find("{\"phase\":\"refill\"").unwrap();
    assert_eq!(text[..opening], kept[..opening]);
    let (_, _, ran) = form(text);
    assert_eq!(names(&ran), PHASES);
    let refill = &ran[4];
    assert!(refill.end_us.is_some() && watch.ran.samples.whole());
    let failed = refill.of("fill", "error");
    assert!(!failed.is_empty(), "{text}");
    let attempted = refill.rows.iter().map(|row| row.key);
    assert_eq!(times_each(attempted), [1; 8], "{text}");
    let first_failed = (refill.rows.iter()).position(|row| row.outcome == "error");
    assert!(first_failed.unwrap() + 1 < refill.rows.len(), "{text}");
    assert_eq!(watch.starts, watch.stops);
}

#[test]
fn a_limit_at_a_commanded_attach_reading_or_inside_the_refill_is_named_limit() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    for begun in [3, 4] {
        let command_us = phases[begun].command_us.unwrap();
        let attaches = &whole.attached_at;
        let attach = attaches.iter().position(|&at| at == command_us).unwrap();
        for refused_attach in [None, Some(attach)] {
            let faults = Faults {
                refused_attach,
                ..Faults::default()
            };
            let limited = Plan {
                limit_us: command_us,
                ..plan()
            };
            let watch = watched(&limited, TAPE, &Scratch::new(), faults);
            assert_eq!(cut_of(&watch.ran), Some("limit"), "{refused_attach:?}");
            assert_eq!(watch.attached_at.len(), attach + 1, "the attach is tried");
            let last = watch.ran.opens.last().unwrap();
            let refused = (Opened::Refused, "attach");
            let fired = (last.open, last.reason_code.as_str()) == refused && last.cut.is_none();
            assert_eq!(fired, refused_attach.is_some(), "{refused_attach:?}");
            let (_, _, cut) = form(watch.ran.samples.text());
            assert_eq!(names(&cut), PHASES[..begun]);
            assert!(watch.ran.samples.whole());
            assert_eq!(watch.ran.opens.len(), begun - 1);
            assert_eq!(watch.starts, watch.stops);
        }
    }

    let refill = &phases[4];
    let inside = (refill.rows.iter().map(|row| row.end_us).min()).unwrap();
    assert!(inside < refill.command_us.unwrap() + plan().refill_cap_s * SECOND_US);
    let limited = Plan {
        limit_us: inside,
        ..plan()
    };
    let watch = watched(&limited, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(cut_of(&watch.ran), Some("limit"));
    let (_, _, cut) = form(watch.ran.samples.text());
    assert_eq!(names(&cut), PHASES);
    assert!(cut[4].end_us.is_none() && !watch.ran.samples.whole());
    let ended: Vec<Row> = (refill.rows.iter())
        .filter(|row| row.end_us <= inside)
        .cloned()
        .collect();
    assert!(!ended.is_empty() && ended.len() < refill.rows.len());
    assert_eq!(cut[4].rows, ended);
    assert_eq!(watch.starts, watch.stops);

    let started = refill.rows.iter().map(|row| row.start_us).min();
    for (unproven_from_us, named) in [
        (started, "limit; stop close"),
        (refill.command_us, "open refused Bootstrapping; stop close"),
    ] {
        let held = Faults {
            unproven_from_us,
            ..Faults::default()
        };
        let held = watched(&limited, TAPE, &Scratch::new(), held);
        let cut = held.ran.cut.as_ref().expect(named);
        assert!(cut.what.starts_with(named) && cut.unproven, "{cut:?}");
        assert_eq!(held.starts, held.stops + 1, "{named}");
    }
}

/// The first zeroing clears the stale owner file before load; the second clears the checkpoint left by the read-only restart before refill.
#[test]
fn each_zeroing_removes_the_owner_file_ahead_of_its_open() {
    let scratch = Scratch::new();
    state::publish(&scratch.anchored(), state::OWNER, b"stale\n").unwrap();
    let plan = Plan {
        steady_s: 3,
        restart_span_s: 2,
        ..planned(200_000)
    };
    let (ran, _) = run_with(&plan, WARM_TAPE, &scratch, 250);
    assert_eq!(ran.cut, None);
    assert_eq!(
        opens(&ran),
        [
            (Opened::Cold, "Open", false, false),
            (Opened::Warm, "Open", true, false),
            (Opened::Cold, "Open", false, false),
        ]
    );
    let (_, _, phases) = form(ran.samples.text());
    let restart = &phases[3];
    assert_eq!(restart.of("get", "hit").len(), 6);
    assert_eq!(restart.rows.len(), 6, "the restart only reads");
    assert_eq!(phases[4].of("fill", "acked").len(), 8);
}

#[test]
fn the_fixture_pair_agrees_with_its_workload_file_and_the_golden_tape_with_the_golden_samples() {
    let golden = Tape::parse(TAPE).unwrap().header().clone();
    let first = SAMPLES.lines().next().unwrap();
    let samples: Value = serde_json::from_str(first).unwrap();
    assert_eq!(samples["workload_sha256"], golden.workload_sha256.as_str());
    assert_eq!(samples["kind"], golden.kind.as_str());
    assert_eq!(samples["seed"], golden.seed);
    assert_eq!(golden.workload_sha256.len(), 64);

    {
        let (plan, tape, workload) = (planned(200_000), WARM_TAPE, WARM_WORKLOAD);
        let header = Tape::parse(tape).unwrap().header().clone();
        let digest: String = (Sha256::digest(workload.as_bytes()).iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(header.workload_sha256, digest);
        let file: Value = serde_json::from_str(workload).unwrap();
        assert_eq!(file["kind"], header.kind.as_str());
        let seeds = file["seeds"].as_array().unwrap();
        assert!(seeds.contains(&Value::from(header.seed)));
        let sizes = |key: &str| -> Vec<usize> {
            (file["sizes"][key].as_array().unwrap().iter())
                .map(|size| size.as_u64().unwrap() as usize)
                .collect()
        };
        let classes: Vec<Class> = (sizes("metadata_bytes").into_iter())
            .zip(sizes("object_bytes"))
            .map(|(metadata, body)| Class { metadata, body })
            .collect();
        assert_eq!(plan.shape.classes, classes);
        let figure = |group: &str, key: &str| file[group][key].as_u64().unwrap();
        assert_eq!(
            u64::from(plan.shape.concurrency),
            figure("rates", "concurrency")
        );
        assert_eq!(plan.rate, figure("rates", "requests_per_second"));
        assert_eq!(plan.population, figure("sizes", "population_objects"));
        assert_eq!(
            [
                plan.steady_s,
                plan.saturation_s,
                plan.restart_span_s,
                plan.refill_cap_s
            ],
            ["steady_s", "saturation_s", "restart_span_s", "refill_cap_s"]
                .map(|key| figure("durations", key))
        );
    }
}

/// A run whose clock passes the limit inside the steady phase is cut there under the limit's name: the load phase is closed, the steady phase is open, and no later phase begins.
#[test]
fn a_run_past_its_limit_is_cut_in_its_phase() {
    let scratch = Scratch::new();
    let plan = Plan {
        limit_us: FIRST_US + SECOND_US,
        ..plan()
    };
    let ran = ran(&plan, &scratch).0;
    assert_eq!(cut_of(&ran), Some("limit"));
    assert!(!ran.samples.whole());
    let (_, _, phases) = form(ran.samples.text());
    assert_eq!(names(&phases), ["load", "steady"]);
    assert!(phases[0].end_us.is_some() && phases[1].end_us.is_none());
}

#[test]
fn a_plan_of_no_slot_or_of_a_samples_limit_above_the_form_s_is_refused_ahead_of_the_first_reading()
{
    let mut slotless = plan();
    slotless.shape.concurrency = 0;
    let unbounded = Plan {
        samples_limit: FILE_LIMIT + 1,
        ..plan()
    };
    let above = format!("samples: a limit above {FILE_LIMIT} bytes");
    for (plan, named) in [(slotless, "concurrency"), (unbounded, above.as_str())] {
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let tape = Tape::parse(TAPE).unwrap();
        let arena = self::plan().shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let mut readings = 0;
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            readings += 1;
            Some(FIRST_US)
        });
        assert_eq!(cut_of(&ran), Some(named));
        assert_eq!(readings, 0, "{named}");
        assert!(ran.opens.is_empty() && ran.samples.text().is_empty());
        assert!(rig.media.borrow().iter().all(|&byte| byte == MARKER));
        assert!(rig.stops == 0 && !rig.attached());
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner.as_deref(), Some("stands\n"));
    }

    let header = Tape::parse(TAPE).unwrap().header().clone();
    let mut samples = Samples::bounded(FILE_LIMIT + 1);
    assert_eq!(samples.header(&header, "r").unwrap_err().what, above);
    assert!(samples.text().is_empty());
    let mut samples = Samples::bounded(FILE_LIMIT);
    assert!(samples.header(&header, "r").is_ok());
}

#[test]
fn a_tape_short_of_the_plan_is_refused_ahead_of_the_first_zero() {
    let lines: Vec<&str> = TAPE.lines().collect();
    let at = |opening: &str| lines.iter().position(|line| line.starts_with(opening));
    let open_at = at("{\"section\":\"open\"").unwrap();
    let behind = at("{\"section\":\"saturation\"").unwrap();
    let parsed = |lines: &[&str]| {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        assert_ne!(text, TAPE);
        Tape::parse(&text).unwrap()
    };
    let changed = |row: &str, to: &str| {
        let at = lines.iter().position(|line| *line == row).unwrap();
        let mut lines = lines.clone();
        lines[at] = to;
        parsed(&lines)
    };
    let opening = |rows: usize, rate: u64| {
        format!("{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}")
    };
    assert_eq!(lines[open_at], opening(9, 3));

    let mut short = lines.clone();
    let three = opening(3, 3);
    short[open_at] = &three;
    short.drain(open_at + 4..behind);
    let short = parsed(&short);
    let mut long = lines.clone();
    let ten = opening(10, 3);
    long[open_at] = &ten;
    long.insert(behind, "[3000000,\"get\",4,1,1]");
    let long = parsed(&long);
    let nine = opening(9, 9);
    let offsets: Vec<String> = (lines[open_at + 1..behind].iter().enumerate())
        .map(|(index, row)| {
            let rest = row.split_once(',').unwrap().1;
            format!("[{},{rest}", index as u64 * SECOND_US / 9)
        })
        .collect();
    let mut rated = lines.clone();
    rated[open_at] = &nine;
    for (row, offset) in rated[open_at + 1..behind].iter_mut().zip(&offsets) {
        *row = offset;
    }
    let rated = parsed(&rated);
    let ranged: Vec<String> = (lines.iter())
        .map(|line| match line.strip_suffix(",0,1,1]") {
            Some(row) => format!("{row},0,2,1]"),
            None => (*line).to_owned(),
        })
        .collect();
    assert!(
        ranged
            .iter()
            .filter(|line| line.ends_with(",0,2,1]"))
            .count()
            > 2
    );
    let ranged: Vec<&str> = ranged.iter().map(String::as_str).collect();
    let classed = parsed(&ranged);
    let loaded: Vec<String> = (lines.iter())
        .map(|line| match line.split_once(",\"get\",") {
            Some((offset, "8,1,1]" | "9,1,1]")) => format!("{offset},\"get\",0,1,1]"),
            _ => (*line).to_owned(),
        })
        .collect();
    let loaded: Vec<&str> = loaded.iter().map(String::as_str).collect();
    let whole = parsed(&loaded);
    assert!(whole.open().iter().all(|row| row.request.key < 8));
    let populated = Plan {
        population: 9,
        ..plan()
    };
    let reclassed = changed("[0,\"get\",4,1,1]", "[0,\"get\",4,0,1]");
    let spun = changed("[null,\"get\",7,1,1]", "[null,\"get\",7,0,1]");
    let missed = changed("[1666666,\"get\",9,1,1]", "[1666666,\"get\",8,1,1]");
    let far = changed("[333333,\"get\",8,1,1]", "[333333,\"get\",9,1,1]");
    let taped = [short, classed, long, rated, reclassed, spun, missed, far];
    let planned = taped.into_iter().map(|tape| (plan(), tape));
    for (plan, tape) in planned.chain([(populated, whole)]) {
        let plan = Plan {
            limit_us: FIRST_US + 100 * SECOND_US,
            ..plan
        };
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let now = Cell::new(FIRST_US);
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            now.set(now.get() + SECOND_US);
            Some(now.get())
        });
        assert_eq!(cut_of(&ran), Some("tape"));
        assert!(ran.opens.is_empty() && ran.samples.text().lines().count() == 1);
        assert!(rig.media.borrow().iter().all(|&byte| byte == MARKER));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some());
    }
}

#[test]
fn a_failed_clock_or_refused_store_between_phases_cuts_with_every_begun_phase_closed() {
    let (plan, scratch) = (plan(), Scratch::new());
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || None);
    assert_eq!(cut_of(&ran), Some("clock"));
    assert!(ran.opens.is_empty());
    assert!(ran.samples.whole());
    assert_eq!(ran.samples.text().lines().count(), 1);

    let scratch = Scratch::new();
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.store_refuses = true;
    let plan = Plan {
        limit_us: FIRST_US + 100 * SECOND_US,
        ..plan
    };
    let now = Cell::new(FIRST_US);
    let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
        now.set(now.get() + SECOND_US);
        Some(now.get())
    });
    assert_eq!(cut_of(&ran), Some("open refused store"));
    assert_eq!(ran.opens.len(), 1);
    assert_eq!(ran.opens[0].open, Opened::Refused);
    assert_eq!(ran.opens[0].reason_code, "store");
    assert!(ran.samples.whole());
    assert_eq!(ran.samples.text().lines().count(), 1);
}

fn names(phases: &[Phase]) -> Vec<&str> {
    phases.iter().map(|phase| phase.name.as_str()).collect()
}

super::binding::head_form! {
    /// Five phases over authorities of the fixture's pair whose Report window is `[0, closes_us)` on the run's clock.
    fn closing(closes_us: u64) -> Ran {
        use crate::storage::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
        let (plan, scratch) = (plan(), Scratch::new());
        let tape = Tape::parse(TAPE).unwrap();
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let (now, serving) = (Cell::new(FIRST_US), Rc::new(Cell::new(FIRST_US)));
        let mut rig = Watched::new(&arena, &plan.shape, &now);
        let bounds = bounds_with(limits(), closes_us, 0);
        let authority = |attempts| {
            let session = super::binding::session_at(3, attempts);
            let (offset_us, error_us) = (0, 0);
            let strategy = Strategy::Honest { offset_us, error_us };
            let now = Rc::clone(&serving);
            let clock = Box::new(OwnerClock { strategy, now });
            let machine = crate::failover::serving::Machine::issued(bounds, &session, own());
            Ok(ServingAuthority::new(bounds, machine, clock, session))
        };
        rig.sim.drawn = Some((2..12).map(authority).collect());
        five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            now.set(now.get() + STEP_US);
            serving.set(now.get());
            Some(now.get())
        })
    }

    /// Each of the five phases polls the volume through the rig's step, whose look reads the serving window. A window that ends at the middle of a phase cuts the run in that phase with `window-closed`.
    #[test]
    fn a_serving_window_that_ends_inside_any_of_the_five_phases_cuts_the_run_in_that_phase() {
        let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
        let (_, _, spans) = form(whole.ran.samples.text());
        assert_eq!(names(&spans), PHASES);
        for span in &spans {
            let end_us = span.end_us.expect("a phase that closed");
            let ran = closing(span.begin_us.midpoint(end_us));
            let cut = cut_of(&ran).unwrap_or_default();
            assert!(cut.contains("window-closed"), "{}: {cut}", span.name);
            let (_, _, phases) = form(ran.samples.text());
            let last = names(&phases).last().copied();
            assert_eq!(last, Some(span.name.as_str()), "{cut}");
        }
    }
}

#[test]
fn a_fill_of_load_that_is_not_acked_cuts_the_run_in_its_phase() {
    let scratch = Scratch::new();
    let mut plan = plan();
    plan.shape.keys = 3;
    let watch = watched(&plan, TAPE, &scratch, Faults::default());
    let text = watch.ran.samples.text();
    let (_, _, phases) = form(text);
    let refused = phases[0].rows.last().unwrap().key;
    let cut = format!("load: fill of key {refused} refused");
    assert_eq!(cut_of(&watch.ran), Some(cut.as_str()));
    assert_eq!(names(&phases), ["load"]);
    let load = &phases[0];
    assert!(load.end_us.is_none() && !watch.ran.samples.whole());
    assert_eq!(load.of("fill", "refused").len(), 1, "{text}");
    assert_eq!(
        load.rows.last().map(|row| row.outcome.as_str()),
        Some("refused")
    );
    assert!(load.rows.len() < 8, "{text}");
    assert_eq!((watch.ran.opens.len(), watch.starts), (1, watch.stops));
}

#[test]
fn each_phase_ends_at_its_last_end_and_the_saturation_at_the_later_of_that_and_its_cutoff() {
    let watch = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    assert_eq!(watch.ran.cut, None);
    let (_, _, phases) = form(watch.ran.samples.text());
    assert_eq!(names(&phases), PHASES);
    for phase in &phases {
        let last = phase.rows.iter().map(|row| row.end_us).max();
        let cutoff = phase.begin_us + plan().saturation_s * SECOND_US;
        let end = match phase.name.as_str() {
            "saturation" => last.map(|last| last.max(cutoff)),
            _ => last,
        };
        assert_eq!(phase.end_us, end, "{}", phase.name);
    }
    assert_eq!(watch.starts, watch.stops);
}

#[test]
fn a_limit_reached_ahead_of_a_zero_or_an_open_starts_neither() {
    let scratch = Scratch::new();
    state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
    let at_once = Plan {
        limit_us: FIRST_US + STEP_US,
        ..plan()
    };
    let watch = watched(&at_once, TAPE, &scratch, Faults::default());
    assert_eq!(cut_of(&watch.ran), Some("limit"));
    assert_eq!((watch.starts, watch.ran.opens.len()), (0, 0));
    let owner = state::read(scratch.path(), state::OWNER).unwrap();
    assert!(owner.is_some());

    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let command = reading_of(&whole, whole.attached_at[0]) as usize;
    let ahead_of_the_open = Plan {
        limit_us: whole.log[command - 3],
        ..plan()
    };
    let watch = watched(&ahead_of_the_open, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(cut_of(&watch.ran), Some("limit"));
    assert_eq!((watch.starts, watch.stops), (1, 1));
    assert_eq!(watch.writes, whole.writes[..1]);
    assert!(watch.ran.opens.is_empty() && watch.attached_at.is_empty());

    let (_, _, phases) = form(whole.ran.samples.text());
    let behind_the_restart = Plan {
        limit_us: phases[3].end_us.unwrap() + 1,
        ..plan()
    };
    let watch = watched(
        &behind_the_restart,
        TAPE,
        &Scratch::new(),
        Faults::default(),
    );
    assert_eq!(cut_of(&watch.ran), Some("limit"));
    let (_, _, phases) = form(watch.ran.samples.text());
    assert_eq!(names(&phases), PHASES[..4]);
    assert!(watch.ran.samples.whole());
    assert_eq!(watch.ran.opens.len(), 2);
    assert_eq!(
        (watch.starts, watch.stops),
        (whole.starts - 2, whole.starts - 2)
    );
}

#[test]
fn a_cut_between_phases_stops_the_live_tenure_and_names_a_failed_stop() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let begin = phases[1].begin_us;
    let reading = reading_of(&whole, begin);

    let clock = Faults {
        failed_reading: Some(reading),
        ..Faults::default()
    };
    let failed = watched(&plan(), TAPE, &Scratch::new(), clock);
    assert_eq!(cut_of(&failed.ran), Some("clock"));
    let (_, _, phases) = form(failed.ran.samples.text());
    assert_eq!(names(&phases), ["load"]);
    assert!(failed.ran.samples.whole());
    assert_eq!((failed.starts, failed.stops), (2, 2));

    let stop = Faults {
        refused_stop: Some(2),
        ..clock
    };
    let refused = watched(&plan(), TAPE, &Scratch::new(), stop);
    assert_eq!(refused.ran.cut, Some(Cut::new("clock; stop stop-driver")));
    assert_eq!((refused.starts, refused.stops), (2, 2));

    let with_span = |name: &str, seconds: u64| {
        let base = Plan {
            population: 9,
            ..plan()
        };
        match name {
            "saturation_s" => Plan {
                saturation_s: seconds,
                ..base
            },
            "restart_span_s" => Plan {
                restart_span_s: seconds,
                ..base
            },
            _ => Plan {
                refill_cap_s: seconds,
                ..base
            },
        }
    };
    let far = with_span("saturation_s", u64::MAX / SECOND_US);
    let far = Plan {
        population: 8,
        ..far
    };
    let summed = watched(&far, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(cut_of(&summed.ran), Some("a span past the clock"));
    assert_eq!((summed.starts, summed.stops), (2, 2));
    let (_, _, begun) = form(summed.ran.samples.text());
    assert_eq!(names(&begun), PHASES[..3]);
    assert!(begun[2].end_us.is_none() && begun[2].rows.is_empty());

    for name in ["saturation_s", "restart_span_s", "refill_cap_s"] {
        let far = with_span(name, u64::MAX / SECOND_US + 1);
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let spanned = watched(&far, TAPE, &scratch, Faults::default());
        let named = format!("{name}: a span past the clock");
        assert_eq!(cut_of(&spanned.ran), Some(named.as_str()));
        assert_eq!((spanned.starts, spanned.stops), (0, 0));
        assert!(spanned.log.is_empty() && spanned.ran.opens.is_empty());
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner.as_deref(), Some("stands\n"));
        let far = with_span(name, u64::MAX / SECOND_US);
        let edge = watched(&far, TAPE, &Scratch::new(), Faults::default());
        assert_eq!(cut_of(&edge.ran), Some("tape"), "{name}");
    }
}

#[test]
fn a_run_ends_at_the_first_line_that_would_pass_the_samples_limit() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let text = whole.ran.samples.text();
    let exact = Plan {
        samples_limit: text.len() as u64,
        ..plan()
    };
    let fits = watched(&exact, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(fits.ran.cut, None);
    assert_eq!(fits.ran.samples.text(), text);

    let six: usize = text.split_inclusive('\n').take(6).map(str::len).sum();
    for (limit, open) in [(text.len() as u64 - 1, "refill"), (six as u64 - 1, "load")] {
        let bounded = Plan {
            samples_limit: limit,
            ..plan()
        };
        let cut = watched(&bounded, TAPE, &Scratch::new(), Faults::default());
        let named = format!("samples: the file would pass {limit} bytes");
        assert_eq!(cut_of(&cut.ran), Some(named.as_str()));
        let kept = cut.ran.samples.text();
        assert!(text.starts_with(kept) && kept.ends_with('\n'));
        let next = text[kept.len()..].split_inclusive('\n').next().unwrap();
        assert!(kept.len() as u64 <= limit && (kept.len() + next.len()) as u64 > limit);
        let (_, _, phases) = form(kept);
        let last = phases.last().unwrap();
        assert_eq!((last.name.as_str(), last.end_us), (open, None));
        assert!(!cut.ran.samples.whole());
        assert_eq!(cut.starts, cut.stops);
    }

    for (begun, opened) in [(1, 1), (3, 2)] {
        let opening = format!("{{\"phase\":\"{}\",\"begin_us\"", PHASES[begun]);
        let limit = text.find(&opening).unwrap();
        let bounded = Plan {
            samples_limit: limit as u64,
            ..plan()
        };
        let cut = watched(&bounded, TAPE, &Scratch::new(), Faults::default());
        let named = format!("samples: the file would pass {limit} bytes");
        assert_eq!(cut_of(&cut.ran), Some(named.as_str()));
        assert_eq!(cut.ran.samples.text(), &text[..limit]);
        assert!(cut.ran.samples.whole());
        let (_, _, phases) = form(cut.ran.samples.text());
        assert_eq!(names(&phases), PHASES[..begun]);
        assert_eq!((cut.ran.opens.len(), cut.starts), (opened, cut.stops));
    }

    let long = Plan {
        run: "r".repeat(LINE_LIMIT),
        ..plan()
    };
    let cut = watched(&long, TAPE, &Scratch::new(), Faults::default());
    let named = format!("samples: a line above {LINE_LIMIT} bytes");
    assert_eq!(cut_of(&cut.ran), Some(named.as_str()));
    assert_eq!((cut.ran.samples.text(), cut.starts), ("", 0));
}

#[test]
fn the_samples_writer_counts_each_row_as_written_and_holds_a_line_to_its_bound() {
    let header = Header {
        kind: "made".to_owned(),
        seed: 6,
        workload_sha256: "ab".to_owned(),
    };
    let sample = |number: u64, op, outcome| Sample {
        intended_us: number,
        start_us: number,
        end_us: number,
        op,
        key: number,
        bytes: number,
        outcome,
    };
    use super::ops::{Op, Outcome};
    for (number, op, outcome) in [
        (0, Op::Get, Outcome::Hit),
        (9, Op::Get, Outcome::Miss),
        (10, Op::Fill, Outcome::Acked),
        (99_999, Op::Fill, Outcome::Refused),
        (100_000, Op::Get, Outcome::Error),
        (u64::MAX, Op::Fill, Outcome::Refused),
        (u64::MAX, Op::Get, Outcome::Mismatched),
    ] {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.header(&header, "r").unwrap();
        samples.begin("steady", 1, None).unwrap();
        let before = samples.text().len();
        let row = sample(number, op, outcome);
        samples.take(row).unwrap();
        samples.rows().unwrap();
        let written = &samples.text()[before..];
        assert_eq!(written.len() as u64, row_bytes(&row), "{written}");
        assert!(written.len() <= LINE_LIMIT + 1);
    }

    let mut bare = Samples::bounded(FILE_LIMIT);
    bare.header(&header, "").unwrap();
    let room = LINE_LIMIT + 1 - bare.text().len();
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, &"r".repeat(room)).unwrap();
    assert_eq!(samples.text().len(), LINE_LIMIT + 1);
    for long in [room + 1, LINE_LIMIT + 1, 1 << 20] {
        let mut samples = Samples::bounded(FILE_LIMIT);
        let refused = samples.header(&header, &"r".repeat(long)).unwrap_err();
        let named = format!("samples: a line above {LINE_LIMIT} bytes");
        assert_eq!(refused.what, named, "{long}");
        assert!(samples.text().is_empty(), "{long}");
    }

    let mut samples = Samples::bounded(bare.text().len() as u64 + 30);
    samples.header(&header, "").unwrap();
    samples.begin("load", 1, None).unwrap();
    let row = sample(7, Op::Fill, Outcome::Acked);
    let refused = samples.take(row).unwrap_err();
    assert_eq!(
        refused.what,
        format!(
            "samples: the file would pass {} bytes",
            bare.text().len() + 30
        )
    );
    samples.rows().unwrap();
    assert_eq!(samples.text().lines().count(), 2);

    let listed = [
        ("get", "hit"),
        ("get", "miss"),
        ("get", "refused"),
        ("get", "error"),
        ("get", "mismatched"),
        ("fill", "acked"),
        ("fill", "refused"),
        ("fill", "error"),
    ];
    let ops = [
        (Op::Get, "get"),
        (Op::Fill, "fill"),
        (Op::Invalidate, "invalidate"),
    ];
    let outcomes = [
        (Outcome::Hit, "hit"),
        (Outcome::Miss, "miss"),
        (Outcome::Acked, "acked"),
        (Outcome::Refused, "refused"),
        (Outcome::Error, "error"),
        (Outcome::Mismatched, "mismatched"),
    ];
    let (mut rows, mut cuts) = (0, 0);
    for phase in PHASES.map(Some).into_iter().chain([None]) {
        for (op, op_word) in ops {
            for (outcome, word) in outcomes {
                let mut samples = Samples::bounded(FILE_LIMIT);
                samples.header(&header, "r").unwrap();
                if let Some(phase) = phase {
                    samples.begin(phase, 1, None).unwrap();
                }
                let before = samples.text().len();
                let taken = samples.take(sample(7, op, outcome));
                samples.rows().unwrap();
                let written = &samples.text()[before..];
                let filling = matches!(phase, Some("load" | "refill"));
                let placed = phase.is_some() && !(filling && op == Op::Get);
                if placed && listed.contains(&(op_word, word)) {
                    assert!(taken.is_ok(), "{phase:?} {op_word} {word}");
                    let row = format!("[7,7,7,\"{op_word}\",7,7,\"{word}\"]\n");
                    assert_eq!(written, row);
                    rows += 1;
                } else {
                    let under = phase.unwrap_or("no phase");
                    let pair = format!("samples: a row of {op_word} {word} under {under}");
                    assert_eq!(taken.unwrap_err().what, pair);
                    assert_eq!(written, "");
                    cuts += 1;
                }
            }
        }
    }
    assert_eq!((rows, cuts), (3 * 8 + 2 * 3, 3 * 10 + 2 * 15 + 18));
}

fn reading_of(watch: &Watch, at_us: u64) -> u64 {
    watch.log.iter().position(|&read| read == at_us).unwrap() as u64 + 1
}

#[test]
fn a_clock_that_fails_at_a_boundary_reading_leaves_no_driver_attached() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let mut readings: Vec<u64> = (1..=12).collect();
    for phase in &phases {
        let begin = reading_of(&whole, phase.begin_us);
        let end = reading_of(&whole, phase.end_us.unwrap());
        readings.extend([begin - 1, begin, begin + 1, end - 1, end, end + 1]);
    }
    assert!(
        readings
            .iter()
            .all(|&reading| reading <= whole.log.len() as u64)
    );
    for reading in readings {
        let clock = Faults {
            failed_reading: Some(reading),
            ..Faults::default()
        };
        let failed = watched(&plan(), TAPE, &Scratch::new(), clock);
        assert_eq!(cut_of(&failed.ran), Some("clock"), "reading {reading}");
        assert_eq!(failed.starts, failed.stops, "reading {reading}");
    }
}

#[test]
fn a_clock_that_passes_the_refill_cap_behind_the_loop_leaves_the_refill_closed() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let end = phases[4].end_us.unwrap();
    let hour = 3_600 * SECOND_US;
    assert!(hour > plan().refill_cap_s * SECOND_US);
    let behind = Faults {
        jump: Some((reading_of(&whole, end) + 1, hour)),
        ..Faults::default()
    };
    let jumped = watched(&plan(), TAPE, &Scratch::new(), behind);
    assert_eq!(jumped.ran.cut, None);
    assert_eq!(jumped.ran.samples.text(), whole.ran.samples.text());
    assert_eq!(jumped.log.last(), Some(&(end + hour + STEP_US)));
}

#[test]
fn load_and_refill_fill_the_population_at_a_concurrency_above_four() {
    let mut plan = plan();
    plan.shape.concurrency = 6;
    let watch = watched(&plan, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(watch.ran.cut, None);
    let text = watch.ran.samples.text();
    let (_, _, phases) = form(text);
    for phase in [&phases[0], &phases[4]] {
        assert_eq!(times_each(acked(phase).into_iter()), [1; 8], "{text}");
        assert_eq!(phase.rows.len(), 8, "{text}");
        let starts: Vec<u64> = phase.rows.iter().map(|row| row.start_us).collect();
        let first = phase.rows.iter().map(|row| row.end_us).min().unwrap();
        let ahead = starts.iter().filter(|&&start| start < first).count();
        assert_eq!(
            ahead, 6,
            "six fills in flight ahead of the first end: {text}"
        );
    }
}

fn together(phase: &Phase) -> usize {
    let beside = |row: &Row| {
        let live = |other: &&Row| other.start_us <= row.start_us && row.start_us < other.end_us;
        phase.rows.iter().filter(live).count()
    };
    phase.rows.iter().map(beside).max().unwrap_or(0)
}

#[test]
fn a_workload_of_72_in_flight_under_the_plan_s_shape_of_nvme_starts_and_loads_at_the_plan_s_puts() {
    // The start form plans no start: it states no PUT limit and selects no record for `nvme`, and the case ends there. The branch is on the form the case is built in, so a head form that lost its plan fails at the `expect` below.
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        assert_eq!(super::binding::puts("nvme", None), Ok(None));
        let selected = super::shape::Record::selected("nvme", None);
        assert_eq!(selected.map(|record| record.is_none()), Ok(true));
        return;
    }
    let puts = super::binding::puts("nvme", None)
        .unwrap()
        .expect("the host's plan of nvme");
    assert!((1..32).contains(&puts), "{puts}");
    let mut plan = plan();
    (plan.population, plan.shape.keys, plan.shape.concurrency) = (32, 32 + 9, 72);
    plan.shape.record = super::shape::Record::selected("nvme", None).unwrap();
    let load: String = (0..32)
        .map(|key| format!("[null,\"fill\",{key},1,1]\n"))
        .collect();
    let (head, rest) = TAPE
        .split_once("{\"section\":\"load\",\"rows\":8}\n")
        .unwrap();
    let (_, open) = rest.split_once("{\"section\":\"open\"").unwrap();
    let (open, _) = open.split_once("{\"section\":\"saturation\"").unwrap();
    let open = open
        .replace("\"get\",8,", "\"get\",32,")
        .replace("\"get\",9,", "\"get\",33,");
    let gets: String = (0..32)
        .map(|key| format!("[null,\"get\",{key},1,1]\n"))
        .collect();
    let sections = [
        "{\"section\":\"load\",\"rows\":32}\n",
        "{\"section\":\"open\"",
    ];
    let saturation = "{\"section\":\"saturation\",\"rows\":32}\n";
    let [loading, opening] = sections;
    let tape = format!("{head}{loading}{load}{opening}{open}{saturation}{gets}");

    let asked = watched(&plan, &tape, &Scratch::new(), Faults::default());
    let refused = cut_of(&asked.ran).expect("73 write buffers of the plan's");
    assert!(refused.contains("ReceiveBuffersBelowFills"), "{refused}");

    plan.fills = Some(puts);
    let watch = watched(&plan, &tape, &Scratch::new(), Faults::default());
    assert_eq!(watch.ran.cut, None);
    let text = watch.ran.samples.text();
    let (_, _, phases) = form(text);
    for phase in [&phases[0], &phases[4]] {
        assert_eq!(acked(phase).len(), 32, "{}", phase.name);
        assert_eq!(together(phase), puts as usize, "{}", phase.name);
    }
    assert_eq!(together(&phases[2]), 72, "the saturation's gets in flight");
}

#[test]
fn load_and_refill_hold_the_plan_s_fills_in_flight_and_the_other_phases_the_shape_s_count() {
    let record = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let mut plan = plan();
    plan.shape.record = Some(super::shape::Record::parse(record.as_bytes()).unwrap());
    assert_eq!(
        (plan.shape.concurrency, plan.storing()),
        (2, plan.shape.clone())
    );
    let records = |plan: &Plan| {
        let (_, _, index) = plan.storing().plan(false).unwrap();
        index.fills().iter().sum::<usize>()
    };
    assert_eq!(records(&plan), 2);
    let counts = |plan: &Plan| {
        let watch = watched(plan, TAPE, &Scratch::new(), Faults::default());
        assert_eq!(watch.ran.cut, None);
        let text = watch.ran.samples.text();
        let (_, _, phases) = form(text);
        for phase in [&phases[0], &phases[4]] {
            assert_eq!(times_each(acked(phase).into_iter()), [1; 8], "{text}");
        }
        let counts: Vec<usize> = phases.iter().map(together).collect();
        <[usize; 5]>::try_from(counts).unwrap()
    };
    let [load, steady, saturation, restart, refill] = counts(&plan);
    assert_eq!((load, saturation, refill), (2, 2, 2));
    assert!(steady <= 2 && restart <= 2, "{steady} {restart}");

    plan.fills = Some(6);
    let sized = plan.storing();
    assert_eq!((sized.concurrency, sized.values().fills), (2, Some(6)));
    assert_eq!(records(&plan), 6);
    assert_eq!(counts(&plan), [6, steady, saturation, restart, 6]);

    plan.fills = Some(1);
    assert_eq!(records(&plan), 1, "a fill record for each fill in flight");
    let [load, steady, saturation, restart, refill] = counts(&plan);
    assert_eq!((load, saturation, refill), (1, 2, 1));
    assert!(steady <= 2 && restart <= 2, "{steady} {restart}");

    let unrecorded = Plan {
        shape: Shape {
            record: None,
            ..plan.shape.clone()
        },
        ..plan.clone()
    };
    assert_eq!(
        unrecorded.storing(),
        unrecorded.shape,
        "no record states the count"
    );
}

#[test]
fn the_runner_stamps_a_get_with_the_reading_between_the_poll_and_the_settling() {
    let mut plan = plan();
    plan.shape.concurrency = 1;
    let watch = watched(&plan, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(watch.ran.cut, None);
    let (_, _, phases) = form(watch.ran.samples.text());
    let saturation = &phases[2];
    assert!(saturation.rows.len() > 8);
    for row in &saturation.rows {
        assert_eq!((row.op.as_str(), row.outcome.as_str()), ("get", "hit"));
        let readings = reading_of(&watch, row.end_us) - reading_of(&watch, row.start_us);
        assert!(
            readings >= 2 && readings.is_multiple_of(2),
            "{row:?}: {readings}"
        );
    }
}

#[test]
fn a_saturation_that_stalls_behind_its_first_get_ends_at_its_cutoff() {
    let mut plan = plan();
    plan.shape.concurrency = 1;
    let whole = watched(&plan, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(whole.ran.cut, None);
    let (_, _, phases) = form(whole.ran.samples.text());
    let first = &phases[2].rows[0];
    let stalled = Faults {
        jump: Some((reading_of(&whole, first.end_us) + 1, SECOND_US)),
        ..Faults::default()
    };
    let watch = watched(&plan, TAPE, &Scratch::new(), stalled);
    assert_eq!(watch.ran.cut, None);
    let (_, _, ran) = form(watch.ran.samples.text());
    assert_eq!(names(&ran), PHASES);
    let saturation = &ran[2];
    let cutoff = saturation.begin_us + plan.saturation_s * SECOND_US;
    assert_eq!(saturation.rows, std::slice::from_ref(first));
    assert!(first.end_us < cutoff);
    assert_eq!(saturation.end_us, Some(cutoff));
    assert_eq!(watch.starts, watch.stops);
}

#[test]
fn command_us_is_the_reading_just_ahead_of_the_open_s_first_attach() {
    for (plan, tape) in [(plan(), TAPE), (planned(200_000), WARM_TAPE)] {
        let watch = watched(&plan, tape, &Scratch::new(), Faults::default());
        assert_eq!(watch.ran.cut, None);
        let text = watch.ran.samples.text();
        let (_, _, phases) = form(text);
        for phase in &phases[3..] {
            let command_us = phase.command_us.unwrap();
            let mut attaches = watch.attached_at.iter();
            let first = attaches.find(|&&at| at > phase.begin_us);
            assert_eq!(first, Some(&command_us), "{text}");
            let read = reading_of(&watch, command_us) as usize;
            assert_eq!(watch.log[read - 3], phase.begin_us);
            let admitted = watch.log[read - 2];
            assert!(command_us >= admitted + PREPARE_US + STEP_US, "{text}");
        }
    }
}

#[test]
fn an_open_refused_at_its_attach_leaves_its_phase_begun_and_a_failed_reading_names_the_cut() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let refill = &phases[4];
    let attach = Faults {
        refused_attach: Some(whole.attached_at.len() - 1),
        ..Faults::default()
    };
    let refused = watched(&plan(), TAPE, &Scratch::new(), attach);
    assert_eq!(refused.ran.cut, Some(Cut::new("open refused attach")));
    let marked = Faults {
        refusal_unproven: true,
        ..attach
    };
    let marked = watched(&plan(), TAPE, &Scratch::new(), marked);
    assert_eq!(marked.ran.cut, Some(Cut::unproven("open refused attach")));
    let last = marked.ran.opens.last().unwrap();
    assert_eq!((last.stop.as_deref(), last.unproven), (None, true));
    let (_, _, cut) = form(refused.ran.samples.text());
    assert_eq!(names(&cut), names(&phases));
    let last = &cut[4];
    assert_eq!(
        (last.begin_us, last.command_us, last.end_us, last.rows.len()),
        (refill.begin_us, refill.command_us, None, 0)
    );
    assert_eq!(refused.starts, refused.stops);

    let command_us = refill.command_us.unwrap();
    let clock = Faults {
        failed_reading: Some(reading_of(&whole, command_us)),
        ..attach
    };
    let failed = watched(&plan(), TAPE, &Scratch::new(), clock);
    assert_eq!(cut_of(&failed.ran), Some("clock"));
    let (_, _, cut) = form(failed.ran.samples.text());
    assert_eq!(names(&cut), names(&phases[..4]));
    assert!(failed.ran.samples.whole());
    assert_eq!(failed.starts, failed.stops);
}

#[test]
fn a_plan_whose_slots_times_its_largest_class_pass_the_staged_limit_is_refused_ahead_of_its_tape() {
    let limit = 1usize << 30;
    assert_eq!(limit, 1_073_741_824);
    let edge = |body: usize, largest: usize| {
        let mut plan = Plan {
            population: 9,
            ..plan()
        };
        plan.shape.concurrency = 4;
        plan.shape.classes[largest].body = body - plan.shape.classes[largest].metadata;
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let tape = Tape::parse(TAPE).unwrap();
        let arena = self::plan().shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self::plan().shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let mut readings = 0;
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            readings += 1;
            Some(FIRST_US)
        });
        assert_eq!(readings, 0);
        assert!(ran.opens.is_empty() && rig.stops == 0 && !rig.attached());
        assert!(rig.media.borrow().iter().all(|&byte| byte == MARKER));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner.as_deref(), Some("stands\n"));
        ran.cut.map(|cut| cut.what)
    };
    for largest in [0, 1] {
        assert_eq!(edge(268_435_456, largest).as_deref(), Some("tape"));
        let past = "staged: 4 fills of 268435457 bytes pass 1073741824";
        assert_eq!(edge(268_435_457, largest).as_deref(), Some(past));
    }
}

/// A plan that fits its tape and whose slots times its largest class stage exactly the staged limit passes the plan check: the run goes on to its first clock reading, where the clock cuts it. One byte over the limit, by four slots or by five, the run is cut as `staged` with the clock unread. Each run ends with no attach and with the media and the owner file as they stood.
#[test]
fn a_plan_at_the_staged_limit_reaches_the_first_clock_reading_and_a_byte_over_is_cut_as_staged() {
    assert_eq!(super::ops::STAGED_LIMIT, 1_073_741_824);
    let edge = |slots: u32, staged: usize, largest: usize| {
        let mut plan = plan();
        // The shape's admission needs a payload that holds its largest record. The run reads the rig's capacity behind its first clock reading.
        plan.shape.bytes = 1 << 31;
        plan.shape.concurrency = slots;
        plan.shape.classes[largest].body = staged - plan.shape.classes[largest].metadata;
        assert_eq!(plan.shape.classes[largest].staged(), staged);
        assert_eq!(
            plan.shape.prefix().err(),
            None,
            "the volume admits the shape"
        );
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let tape = Tape::parse(TAPE).unwrap();
        let arena = self::plan().shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self::plan().shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let mut readings = 0;
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            readings += 1;
            None
        });
        assert!(ran.opens.is_empty() && rig.stops == 0 && !rig.attached());
        assert!(rig.media.borrow().iter().all(|&byte| byte == MARKER));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner.as_deref(), Some("stands\n"));
        (readings, ran.cut.map(|cut| cut.what))
    };
    let cut = |what: &str| Some(what.to_owned());
    for largest in [0, 1] {
        assert_eq!(edge(4, 268_435_456, largest), (1, cut("clock")));
        let past = "staged: 4 fills of 268435457 bytes pass 1073741824";
        assert_eq!(edge(4, 268_435_457, largest), (0, cut(past)));
        let past = "staged: 5 fills of 214748365 bytes pass 1073741824";
        assert_eq!(edge(5, 214_748_365, largest), (0, cut(past)));
    }
}

#[test]
fn an_open_refused_for_its_shape_names_the_code_and_the_reason_in_the_run_s_cut() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let calls = whole.caps;
    assert!(calls >= 2, "a zeroing and an open each read the capacity");
    let wide = plan().shape.bytes + 4096;
    let mut cuts = Vec::new();
    for call in 1..=calls {
        let other = Faults {
            other_cap_at: Some(call),
            ..Faults::default()
        };
        let watch = watched(&plan(), TAPE, &Scratch::new(), other);
        assert_eq!(watch.starts, watch.stops, "call {call}");
        let cut = cut_of(&watch.ran).unwrap().to_owned();
        if let Some(last) = watch
            .ran
            .opens
            .last()
            .filter(|last| last.open == Opened::Refused)
        {
            assert_eq!(last.reason_code, "shape");
            assert_eq!(last.reason, Some(format!("capacity {wide}")));
            assert_eq!(cut, format!("open refused shape capacity {wide}"));
            cuts.push(call);
        }
    }
    assert!(!cuts.is_empty(), "an open read the other capacity");
}

#[test]
fn a_plan_with_a_class_of_no_body_is_refused_ahead_of_its_tape() {
    for class in [0, 1] {
        let mut plan = Plan {
            population: 9,
            ..plan()
        };
        plan.shape.classes[class].body = 0;
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let tape = Tape::parse(TAPE).unwrap();
        let arena = self::plan().shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self::plan().shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let mut readings = 0;
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            readings += 1;
            Some(FIRST_US)
        });
        let named = format!("class {class}: a body of 0 bytes");
        assert_eq!(cut_of(&ran), Some(named.as_str()));
        assert_eq!(readings, 0);
        assert!(ran.opens.is_empty() && rig.stops == 0 && !rig.attached());
        assert!(rig.media.borrow().iter().all(|&byte| byte == MARKER));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner.as_deref(), Some("stands\n"));
    }
}

#[test]
fn a_shape_the_storage_refuses_is_cut_ahead_of_the_first_zero() {
    let ceiling = crate::storage::geometry::OBJECT_LIMIT as usize;
    let mut long = plan();
    long.shape.concurrency = 1;
    long.shape.classes[1].body = ceiling + 1 - long.shape.classes[1].metadata;
    let mut wide = plan();
    wide.shape.bytes = 1 << 44;
    assert!(
        wide.shape.layout().is_ok(),
        "the configuration check passes"
    );
    for (plan, refusal) in [(long, "shape "), (wide, "shape storage: Envelope")] {
        assert!(plan.shape.prefix().is_err());
        let scratch = Scratch::new();
        state::publish(&scratch.anchored(), state::OWNER, b"stands\n").unwrap();
        let store = scratch.path().join(crate::soak::STORE_DIR);
        std::fs::create_dir(&store).unwrap();
        std::fs::write(store.join("watermark"), b"kept").unwrap();
        let tape = Tape::parse(TAPE).unwrap();
        let arena = self::plan().shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, self::plan().shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let mut readings = 0;
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
            readings += 1;
            Some(FIRST_US)
        });
        let cut = cut_of(&ran).unwrap_or_default();
        assert!(cut.starts_with(refusal), "{cut}");
        assert_eq!(readings, 0, "{cut}");
        assert!(ran.opens.is_empty() && rig.stops == 0 && !rig.attached());
        assert!(rig.media.borrow().iter().all(|&byte| byte == MARKER));
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert_eq!(owner.as_deref(), Some("stands\n"));
        assert_eq!(std::fs::read(store.join("watermark")).unwrap(), b"kept");
    }
}

#[test]
fn an_opening_line_behind_a_phase_s_end_grows_no_text() {
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let longest = (u64::MAX - 1, Some(u64::MAX));
    for (next, (begin_us, command_us)) in [("saturation", longest), ("steady", (2, None))] {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.header(&header, "r").unwrap();
        samples.begin("load", 1, None).unwrap();
        for key in 0..1_000 {
            let row = Sample {
                intended_us: 1,
                start_us: 1,
                end_us: 2,
                op: super::ops::Op::Fill,
                key,
                bytes: 4096,
                outcome: super::ops::Outcome::Acked,
            };
            samples.take(row).unwrap();
        }
        samples.end(3).unwrap();
        let (room, written) = (samples.text_capacity(), samples.text().len());
        samples.begin(next, begin_us, command_us).unwrap();
        assert_eq!(samples.text_capacity(), room, "{next}");
        assert!(samples.text().len() > written);
    }
}

#[test]
fn the_samples_writer_releases_its_staged_rows_once_they_are_written() {
    let header = Header {
        kind: "made".to_owned(),
        seed: 6,
        workload_sha256: "ab".to_owned(),
    };
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(&header, "r").unwrap();
    for phase in ["load", "steady"] {
        samples.begin(phase, 1, None).unwrap();
        assert_eq!(samples.staged_bytes(), 0);
        for key in 0..1_000 {
            let row = Sample {
                intended_us: 1,
                start_us: 1,
                end_us: 2,
                op: super::ops::Op::Fill,
                key,
                bytes: 4096,
                outcome: super::ops::Outcome::Acked,
            };
            samples.take(row).unwrap();
        }
        assert!(samples.staged_bytes() >= 1_000 * std::mem::size_of::<Sample>());
        samples.end(3).unwrap();
        assert_eq!(samples.staged_bytes(), 0);
    }
    assert_eq!(samples.text().lines().count(), 1 + 2 * 1_002);
}

#[test]
fn an_admission_reading_that_fails_or_reaches_the_limit_starts_no_attach() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let refill = &phases[4];
    let command_us = refill.command_us.unwrap();
    let command = reading_of(&whole, command_us);
    let admitted_us = whole.log[command as usize - 2];
    assert!(refill.begin_us < admitted_us && admitted_us + PREPARE_US < command_us);

    let late = Plan {
        limit_us: refill.begin_us + 1,
        ..plan()
    };
    let clock = Faults {
        failed_reading: Some(command - 1),
        ..Faults::default()
    };
    let equal = Plan {
        limit_us: admitted_us,
        ..plan()
    };
    for (plan, faults, named) in [
        (late, Faults::default(), "limit"),
        (equal, Faults::default(), "limit"),
        (plan(), clock, "clock"),
    ] {
        let cut = watched(&plan, TAPE, &Scratch::new(), faults);
        assert_eq!(cut_of(&cut.ran), Some(named));
        assert_eq!(
            cut.attached_at,
            whole.attached_at[..whole.attached_at.len() - 1]
        );
        assert_eq!(
            (cut.starts, cut.stops),
            (whole.starts - 1, whole.starts - 1)
        );
        let (_, _, begun) = form(cut.ran.samples.text());
        assert_eq!(names(&begun), names(&phases[..4]));
        let last = cut.ran.opens.last().unwrap();
        let stopped = last.cut.as_ref().map(|cut| cut.what.as_str());
        assert_eq!(
            (last.open, last.reason_code.as_str(), stopped),
            (Opened::Refused, "attach", Some(named))
        );
        assert_eq!((last.session, last.generation), (None, None));
        assert_eq!(cut.ran.opens.len(), whole.ran.opens.len());
    }
}

#[test]
fn a_command_reading_that_fails_or_reaches_the_limit_cuts_the_run_behind_its_attach() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let command_us = phases[4].command_us.unwrap();
    let clock = Faults {
        failed_reading: Some(reading_of(&whole, command_us)),
        ..Faults::default()
    };
    let equal = Plan {
        limit_us: command_us,
        ..plan()
    };
    for (plan, faults, named) in [
        (equal, Faults::default(), "limit"),
        (plan(), clock, "clock"),
    ] {
        let cut = watched(&plan, TAPE, &Scratch::new(), faults);
        assert_eq!(cut_of(&cut.ran), Some(named));
        let attaches = whole.attached_at.len();
        assert_eq!(cut.attached_at.len(), attaches, "{named}");
        assert_eq!(
            cut.attached_at[..attaches - 1],
            whole.attached_at[..attaches - 1]
        );
        assert_eq!((cut.starts, cut.stops), (whole.starts, whole.starts));
        assert!(!cut.attached);
        let (_, _, begun) = form(cut.ran.samples.text());
        assert_eq!(names(&begun), names(&phases[..4]));
        assert!(cut.ran.samples.whole());
        let last = cut.ran.opens.last().unwrap();
        assert_eq!((last.open, last.cut.as_ref()), (Opened::Cold, None));
        assert!(last.session.is_some());
    }
}

#[test]
fn a_row_past_the_quota_is_refused_ahead_of_any_reservation_and_a_cut_names_unwritten_rows() {
    let header = Header {
        kind: "made".to_owned(),
        seed: 6,
        workload_sha256: "ab".to_owned(),
    };
    let row = Sample {
        intended_us: 1,
        start_us: 1,
        end_us: 2,
        op: super::ops::Op::Fill,
        key: 7,
        bytes: 4096,
        outcome: super::ops::Outcome::Acked,
    };
    let mut open = Samples::bounded(FILE_LIMIT);
    open.header(&header, "r").unwrap();
    open.begin("load", 1, None).unwrap();
    let mut samples = Samples::bounded(open.text().len() as u64 + 4 * row_bytes(&row));
    samples.header(&header, "r").unwrap();
    samples.begin("load", 1, None).unwrap();
    for _ in 0..4 {
        samples.take(row).unwrap();
    }
    let full = samples.staged_bytes();
    assert_eq!(full, 4 * std::mem::size_of::<Sample>());
    let refused = samples.take(row).unwrap_err();
    assert!(refused.what.starts_with("samples: the file would pass "));
    assert_eq!(samples.staged_bytes(), full);

    let rows = Cut::new("samples: no memory for the rows");
    let both = unwritten(Cut::new("limit"), Err(rows.clone()));
    assert_eq!(both, Cut::new("limit; samples: no memory for the rows"));
    assert_eq!(unwritten(Cut::new("limit"), Ok(())), Cut::new("limit"));
    let marked = Cut::unproven("limit; samples: no memory for the rows");
    assert_eq!(unwritten(Cut::unproven("limit"), Err(rows)), marked);
    let rows = Cut::unproven("samples: no memory for the rows");
    assert_eq!(unwritten(Cut::new("limit"), Err(rows)), marked);
    assert_eq!(
        unwritten(Cut::unproven("limit"), Ok(())),
        Cut::unproven("limit")
    );

    let row_len = row_bytes(&row);
    let closing = "{\"phase\":\"load\",\"end_us\":3}\n".len() as u64;
    let mut short = Samples::bounded(open.text().len() as u64 + row_len + closing - 1);
    short.header(&header, "r").unwrap();
    short.begin("load", 1, None).unwrap();
    short.take(row).unwrap();
    let refused = short.end(3).unwrap_err();
    assert!(refused.what.starts_with("samples: the file would pass "));
    assert!(!short.whole() && short.staged_bytes() == 0);
    assert_eq!(
        short.text().len() as u64,
        open.text().len() as u64 + row_len
    );
}

#[test]
fn a_fallback_s_attach_past_the_limit_and_one_behind_an_opening_line_past_the_samples_limit_do_not_start()
 {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let text = whole.ran.samples.text();
    let (_, _, phases) = form(text);
    let restart = &phases[3];
    assert_eq!(
        whole.attached_at.len(),
        4,
        "a warm attempt and its cold fallback"
    );
    assert_eq!(restart.command_us, Some(whole.attached_at[1]));

    let late = Plan {
        limit_us: whole.attached_at[2] - PREPARE_US,
        ..plan()
    };
    let cut = watched(&late, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(cut_of(&cut.ran), Some("limit"));
    assert_eq!(cut.attached_at, whole.attached_at[..2]);
    assert_eq!(cut.starts, cut.stops);
    let (_, _, begun) = form(cut.ran.samples.text());
    let last = begun.last().unwrap();
    assert_eq!(
        (last.name.as_str(), last.command_us, last.end_us),
        ("restart", restart.command_us, None)
    );

    let opening = format!("{{\"phase\":\"restart\",\"begin_us\":{}", restart.begin_us);
    let before = text.find(&opening).unwrap();
    let line = text[before..].find('\n').unwrap() + 1;
    let short = Plan {
        samples_limit: (before + line - 1) as u64,
        ..plan()
    };
    let cut = watched(&short, TAPE, &Scratch::new(), Faults::default());
    let named = format!("samples: the file would pass {} bytes", before + line - 1);
    assert_eq!(cut_of(&cut.ran), Some(named.as_str()));
    assert_eq!(cut.attached_at, whole.attached_at[..2]);
    assert_eq!(
        cut.log.len() as u64,
        reading_of(&whole, whole.attached_at[1])
    );
    assert_eq!(cut.ran.samples.text(), &text[..before]);
    assert_eq!(cut.starts, cut.stops);

    let exact = Plan {
        samples_limit: (before + line) as u64,
        ..plan()
    };
    let cut = watched(&exact, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(cut.attached_at[..2], whole.attached_at[..2]);
    assert_eq!(cut.ran.samples.text(), &text[..before + line]);
}

/// Under the largest budget that cuts the run, the cold opens fit and the clean stop's charge of its warm attach does not: the run is cut at that stop with `warm-envelope Envelope` ahead of the restart's first reading, with one open record, no owner file and no scope line, and every started driver stopped.
#[test]
fn a_clean_stop_whose_warm_attach_passes_the_budget_cuts_the_run_ahead_of_the_restart() {
    let plan = planned(200_000);
    let runs = Cell::new(0u32);
    let run_with = |budget: usize, refused_stop: Option<u32>| {
        runs.set(runs.get() + 1);
        let engine = Faults {
            budget: Some(budget),
            refused_stop,
            ..Faults::default()
        };
        let scratch = Scratch::new();
        let watch = watched(&plan, WARM_TAPE, &scratch, engine);
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        let scope = state::read(scratch.path(), state::SCOPE).unwrap();
        (watch, (owner.is_some(), scope.is_some()))
    };
    let run = |budget: usize| run_with(budget, None);
    let (mut short, mut whole) = (0usize, 1usize << 28);
    let (fits, published) = run(whole);
    assert_eq!(fits.ran.cut, None);
    assert_eq!(
        published,
        (false, true),
        "the refill's zeroing retires the owner file"
    );
    while whole - short > 1 {
        let middle = short + (whole - short) / 2;
        match run(middle).0.ran.cut {
            None => whole = middle,
            Some(_) => short = middle,
        }
    }
    let (cut, published) = run(short);
    assert_eq!(
        runs.get(),
        30,
        "one whole run, 28 halvings of 2^28, the cut run"
    );
    let text = cut.ran.samples.text();
    assert_eq!(cut_of(&cut.ran), Some("warm-envelope Envelope"), "{text}");
    assert_eq!(published, (false, false), "no owner file and no scope line");
    let opens: Vec<_> = (cut.ran.opens.iter())
        .map(|open| {
            (
                open.open,
                open.reason_code.as_str(),
                open.owner_file,
                open.fallback,
            )
        })
        .collect();
    assert_eq!(opens, [(Opened::Cold, "Open", false, false)]);
    let (_, _, phases) = form(text);
    assert_eq!(names(&phases), ["load", "steady", "saturation"]);
    assert!(phases.iter().all(|phase| phase.end_us.is_some()));
    assert_eq!(fits.stops, fits.starts);
    assert!(!cut.attached);
    assert_eq!(cut.stops, cut.starts, "the clean stop shuts its volume");

    let (unstopped, _) = run_with(short, Some(cut.stops));
    assert_eq!(
        cut_of(&unstopped.ran),
        Some("warm-envelope Envelope; stop stop-driver")
    );
    assert_eq!(unstopped.ran.opens.len(), 1);
    assert_eq!(unstopped.ran.samples.text(), text);
}

#[test]
fn a_zeroing_and_a_clean_stop_past_the_limit_submit_no_further_write_and_stop_their_drivers() {
    let limited = Plan {
        limit_us: FIRST_US + 100 * SECOND_US,
        ..plan()
    };
    let late = 200 * SECOND_US;
    let whole = watched(&limited, TAPE, &Scratch::new(), Faults::default());
    assert_eq!(whole.ran.cut, None);
    assert!(whole.writes[0] > 1, "a prefix of several writes");

    let second_write = Faults {
        jump: Some((5, late)),
        ..Faults::default()
    };
    let cut = watched(&limited, TAPE, &Scratch::new(), second_write);
    assert_eq!(cut_of(&cut.ran), Some("limit"));
    assert_eq!(cut.writes, [1]);
    assert_eq!((cut.starts, cut.stops, cut.attached), (1, 1, false));
    assert!(cut.ran.opens.is_empty());
    assert_eq!(cut.ran.samples.text().lines().count(), 1);

    let (_, _, phases) = form(whole.ran.samples.text());
    let last_unit = reading_of(&whole, phases[3].begin_us) - 1;
    let scratch = Scratch::new();
    let unit = Faults {
        jump: Some((last_unit, late)),
        ..Faults::default()
    };
    let cut = watched(&limited, TAPE, &scratch, unit);
    assert_eq!(cut_of(&cut.ran), Some("limit"));
    let (_, _, begun) = form(cut.ran.samples.text());
    assert_eq!(names(&begun), PHASES[..3]);
    assert_eq!(begun[2].end_us, phases[2].end_us);
    assert_eq!(cut.writes[..1], whole.writes[..1]);
    assert!(cut.writes[1] < whole.writes[1], "{:?}", cut.writes);
    assert_eq!((cut.starts, cut.stops, cut.attached), (2, 2, false));
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    assert_eq!(state::read(scratch.path(), state::SCOPE).unwrap(), None);

    let zeroing = reading_of(&whole, phases[3].end_us.unwrap()) + 1;
    let scratch = Scratch::new();
    let refill_write = Faults {
        jump: Some((zeroing + 4, late)),
        ..Faults::default()
    };
    let cut = watched(&limited, TAPE, &scratch, refill_write);
    assert_eq!(cut_of(&cut.ran), Some("limit"));
    let (_, _, begun) = form(cut.ran.samples.text());
    assert_eq!(names(&begun), PHASES[..4]);
    assert_eq!(begun[3].end_us, phases[3].end_us);
    assert!(cut.ran.samples.whole());
    let before = whole.writes.len() - 2;
    assert_eq!(whole.writes[before], whole.writes[0], "the two zeroings");
    assert_eq!(cut.writes[..before], whole.writes[..before]);
    assert_eq!(cut.writes[before..], [1]);
    let drivers = whole.starts - 1;
    assert_eq!(
        (cut.starts, cut.stops, cut.attached),
        (drivers, drivers, false)
    );
    assert_eq!(cut.ran.opens.len(), whole.ran.opens.len() - 1);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
}

#[test]
fn a_reading_under_the_one_before_it_cuts_the_run_with_clock_and_writes_no_instant_out_of_order() {
    let whole = watched(&plan(), TAPE, &Scratch::new(), Faults::default());
    let (_, _, phases) = form(whole.ran.samples.text());
    let mut readings = vec![2, 3];
    for phase in &phases {
        readings.push(reading_of(&whole, phase.begin_us));
        let command = phase.command_us.map(|at| reading_of(&whole, at));
        readings.extend(command);
        let end = reading_of(&whole, phase.end_us.unwrap());
        readings.extend([end - 1, end, end + 1]);
    }
    for reading in readings {
        let back = Faults {
            back_reading: Some(reading),
            ..Faults::default()
        };
        let cut = watched(&plan(), TAPE, &Scratch::new(), back);
        assert_eq!(cut_of(&cut.ran), Some("clock"), "reading {reading}");
        assert_eq!(cut.log.len() as u64, reading, "reading {reading}");
        assert_eq!((cut.starts, cut.attached), (cut.stops, false));
        let (_, _, begun) = form(cut.ran.samples.text());
        let opened = |phase: &&Phase| {
            let opening = phase.command_us.unwrap_or(phase.begin_us);
            reading_of(&whole, opening) < reading
        };
        let expected = phases.iter().filter(opened).count();
        assert_eq!(begun.len(), expected, "reading {reading}");
        for (cut, whole) in begun.iter().zip(&phases) {
            let same = (cut.name == whole.name, cut.begin_us == whole.begin_us);
            assert_eq!(same, (true, true), "reading {reading}");
            let closed = cut.end_us.is_none_or(|end| Some(end) == whole.end_us);
            assert!(closed, "reading {reading}: {}", cut.name);
            assert!(whole.rows.starts_with(&cut.rows), "reading {reading}");
        }
    }
}

fn stepped(go: impl Into<OwnedFd>, ready: impl Into<OwnedFd>) -> StepEnds {
    stepping((go.into(), ready.into())).unwrap()
}

pub(crate) fn gate() -> ((PipeWriter, PipeReader), Step) {
    let (go, release) = std::io::pipe().unwrap();
    let (word, ready) = std::io::pipe().unwrap();
    ((release, word), Step::new(stepped(go, ready)).unwrap())
}

fn secs(seconds: u64) -> u64 {
    const _: () = assert!(WATCH.as_micros() == SECOND_US as u128);
    seconds * SECOND_US
}

fn ticks(step_s: u64) -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += step_s;
        Some(secs(now))
    }
}

fn micro_ticks() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1;
        Some(now)
    }
}

/// When `go` and `ready` come from one pipe, `stepping` returns an error and preserves both descriptors' status flags. For ends from distinct pipes, `Step::new` sets `O_NONBLOCK` on both and preserves all other status flags, including `O_DIRECT` on `ready`.
#[test]
fn stepping_refuses_one_pipe_s_two_ends_with_their_status_flags_unchanged_and_a_step_of_two_pipes_sets_o_nonblock()
 {
    let (go, ready) = std::io::pipe().unwrap();
    let looks = (go.try_clone().unwrap(), ready.try_clone().unwrap());
    let flags = |looks: &(PipeReader, PipeWriter)| {
        // SAFETY: `F_GETFL` takes only the descriptor and command arguments, and `looks` holds both descriptors open.
        [looks.0.as_raw_fd(), looks.1.as_raw_fd()]
            .map(|fd| unsafe { libc::fcntl(fd, libc::F_GETFL) })
    };
    let blocking =
        |flags: [i32; 2]| (flags.iter()).all(|flags| *flags >= 0 && flags & libc::O_NONBLOCK == 0);
    let before = flags(&looks);
    assert!(blocking(before));
    let refused = stepping((go.into(), ready.into())).err();
    let one = "KESTRIKE_CELL_STEP: go and ready are ends of one pipe";
    assert_eq!(refused.as_deref(), Some(one));
    assert_eq!(flags(&looks), before);

    let (go, _release) = std::io::pipe().unwrap();
    let (_word, ready) = packet_pipe();
    let ready = PipeWriter::from(ready);
    let looks = (go.try_clone().unwrap(), ready.try_clone().unwrap());
    let before = flags(&looks);
    assert!(blocking(before));
    assert_ne!(before[1] & libc::O_DIRECT, 0, "{before:x?}");
    let ends = stepped(go, ready);
    assert_eq!(flags(&looks), before);
    let _step = Step::new(ends).unwrap();
    assert_eq!(flags(&looks), before.map(|flags| flags | libc::O_NONBLOCK));
}

/// A pipe that grows between the reading of its capacity and the read of `go` can hold more than `room` bytes.
#[test]
fn a_read_of_go_returns_what_its_room_holds_and_refuses_one_byte_more() {
    let room = 8;
    let read_of = |bytes: usize| {
        let (go, mut release) = std::io::pipe().unwrap();
        release.write_all(&vec![b'x'; bytes]).unwrap();
        drop(release);
        let mut buffer = Vec::new();
        let read = read_at_once(&go, room, &mut buffer);
        let empty = read.is_ok() || buffer.is_empty();
        assert!(empty, "a refused read leaves the buffer empty");
        read.map_err(|error| error.kind())
    };
    assert_eq!(read_of(0), Ok(0));
    assert_eq!(read_of(room), Ok(room));
    let over = Err(std::io::ErrorKind::InvalidData);
    assert_eq!(read_of(room + 1), over);

    let (mut go, mut release) = std::io::pipe().unwrap();
    release.write_all(b"x").unwrap();
    let mut buffer = vec![0; 4];
    let above = read_at_once(&go, ROOM_MOST + 1, &mut buffer);
    let refused = Err(std::io::ErrorKind::InvalidInput);
    assert_eq!(above.map_err(|error| error.kind()), refused);
    assert!(buffer.is_empty() && buffer.capacity() < ROOM_MOST);
    let mut kept = [0; 1];
    go.read_exact(&mut kept).unwrap();
    assert_eq!(kept, *b"x", "a refused pipe keeps its byte");
}

fn resized(end: &impl AsRawFd, bytes: usize) {
    let size = libc::c_int::try_from(bytes).unwrap();
    // SAFETY: `F_SETPIPE_SZ` takes only the descriptor, command and size arguments, and `end` holds the descriptor open.
    let set = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETPIPE_SZ, size) };
    assert_eq!(set, size, "{}", std::io::Error::last_os_error());
}

#[test]
fn a_wait_takes_a_packet_whole_behind_every_count_of_stream_pages_its_pipe_can_hold() {
    const SLOTS: usize = 16;
    let page = LinuxPlatform.page_size().unwrap();
    for made in [SLOTS, 2] {
        for ahead in 0..SLOTS - 1 {
            let (go, mut release) = std::io::pipe().unwrap();
            let (_word, ready) = std::io::pipe().unwrap();
            resized(&release, made * page);
            let mut step = Step::new(stepped(go, ready)).unwrap();
            resized(&release, SLOTS * page);
            let stream = "s".repeat(ahead * page + 4);
            release.write_all(format!("{stream}\n").as_bytes()).unwrap();
            // SAFETY: `F_SETFL` takes only the descriptor, command and flag arguments, and `release` holds the descriptor open.
            let set = unsafe { libc::fcntl(release.as_raw_fd(), libc::F_SETFL, libc::O_DIRECT) };
            assert_eq!(set, 0);
            let packet = "p".repeat(page - 1);
            let sent = release.write(format!("{packet}\n").as_bytes());
            assert_eq!(sent.ok(), Some(page));
            let mut clock = ticks(1);
            for word in [&stream, &packet] {
                let waited = released(&mut step, word, (&mut clock, secs(80)), &mut || {});
                let read = waited.map_err(|cut| cut.what);
                let row = format!("made at {made} slots, {ahead} pages ahead: {}", word.len());
                assert_eq!(read, Ok(()), "{row}");
            }
        }
    }
}

/// `packet_pipe` returns the read end and the write end of a packet-mode pipe, whose write end holds `O_DIRECT` in its status flags.
fn packet_pipe() -> (OwnedFd, OwnedFd) {
    let mut ends = [0; 2];
    // SAFETY: `ends` is writable for the two descriptors that `pipe2` returns.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_DIRECT | libc::O_CLOEXEC) };
    assert_eq!(made, 0);
    // SAFETY: the kernel opened both descriptors for this call, and these two values alone own them.
    let (read, written) = unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
    // SAFETY: `F_GETFL` takes only the descriptor and command arguments, and `written` holds the descriptor open.
    let flags = unsafe { libc::fcntl(written.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0 && flags & libc::O_DIRECT != 0, "{flags:#x}");
    (read, written)
}

fn packet_gate() -> (PipeWriter, PipeReader, Step) {
    let (go, release) = packet_pipe();
    let (word, ready) = std::io::pipe().unwrap();
    let step = Step::new(stepped(go, ready)).unwrap();
    (PipeWriter::from(release), word, step)
}

#[test]
fn a_wait_on_a_packet_mode_go_keeps_the_bytes_behind_its_word_for_the_next_wait() {
    let (mut release, _word, mut step) = packet_gate();
    release.write_all(b"load\nsteady\n").unwrap();
    let mut clock = ticks(1);
    for word in ["load", "steady"] {
        let waited = released(&mut step, word, (&mut clock, secs(16)), &mut || {});
        assert_eq!(waited.map_err(|cut| cut.what), Ok(()), "{word}");
    }

    let (mut release, _word, mut step) = packet_gate();
    release.write_all(b"load\nwrong\n").unwrap();
    let mut clock = ticks(1);
    let waited = released(&mut step, "load", (&mut clock, secs(16)), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Ok(()));
    release.write_all(b"steady\n").unwrap();
    let waited = released(&mut step, "steady", (&mut clock, secs(16)), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("step".to_owned()));
    assert_eq!(replied(&mut step).as_deref(), Some("clock"));

    let page = LinuxPlatform.page_size().unwrap();
    assert!(page >= 4096);
    let long = "x".repeat(page - "load\n\n".len());
    let (mut release, _word, mut step) = packet_gate();
    let packet = format!("load\n{long}\n");
    assert_eq!(release.write(packet.as_bytes()).ok(), Some(page));
    let mut clock = ticks(1);
    for word in ["load", long.as_str()] {
        let waited = released(&mut step, word, (&mut clock, secs(16)), &mut || {});
        assert_eq!(waited.map_err(|cut| cut.what), Ok(()), "{}", word.len());
    }
}

struct FirstStretch {
    allocated: Option<usize>,
}

impl<'a> Bench<'a> for FirstStretch {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        _: &mut Runner<'_, C>,
        _: Stretch,
    ) -> Result<(), Cut> {
        self.allocated = Some(crate::instrument::allocated_bytes());
        Err(Cut::new("the first stretch"))
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

#[test]
fn a_run_reaches_its_first_stretch_with_no_allocation_of_a_size_by_the_load_s_rows() {
    const ROWS: usize = 20_000;
    let lines: Vec<&str> = TAPE.lines().collect();
    let at = |opening: &str| lines.iter().position(|line| line.starts_with(opening));
    let open_at = at("{\"section\":\"open\"").unwrap();
    let behind = at("{\"section\":\"saturation\"").unwrap();
    let taken = |rows: usize| {
        let mut text = format!("{}\n{{\"section\":\"load\",\"rows\":{rows}}}\n", lines[0]);
        for key in 0..rows {
            text += &format!("[null,\"fill\",{key},1,1]\n");
        }
        for line in &lines[open_at..behind] {
            text += &format!("{line}\n");
        }
        text += &format!("{{\"section\":\"saturation\",\"rows\":{rows}}}\n");
        for key in 0..rows {
            text += &format!("[null,\"get\",{key},1,1]\n");
        }
        let tape = Tape::parse(&text).unwrap();
        let plan = Plan {
            population: rows as u64,
            ..plan()
        };
        let mut bench = FirstStretch { allocated: None };
        let before = crate::instrument::allocated_bytes();
        let ran = five_phases(&mut bench, std::path::Path::new(""), &plan, &tape, || {
            Some(1)
        });
        assert_eq!(cut_of(&ran), Some("the first stretch"));
        bench.allocated.map(|at| at.wrapping_sub(before))
    };
    let (taken, doubled) = (taken(ROWS), taken(2 * ROWS));
    const AHEAD: usize = 16 * 1024;
    const { assert!(AHEAD < ROWS, "a byte a load row passes the bound") };
    assert!(
        taken.is_some_and(|taken| taken < AHEAD),
        "{taken:?} bytes allocated ahead of the first stretch"
    );
    assert_eq!(doubled, taken, "twice the load rows");
}

#[test]
fn a_saturation_that_hits_two_classes_states_each_hit_s_metadata_and_body_by_its_load_row_s_class()
{
    let (plan, scratch) = (planned(200_000), Scratch::new());
    let (ran, _) = run_with(&plan, WARM_TAPE, &scratch, 250);
    assert_eq!(ran.cut, None);
    let (_, _, phases) = form(ran.samples.text());
    let loaded = lines_of(WARM_TAPE, "load");
    let class_of = |key: u64| loaded[key as usize][3].as_u64().unwrap() as usize;
    let sizes = [64 + 4096, 256 + 200_000];
    let hits = phases[2].of("get", "hit");
    let (mut counts, mut summed) = ([0, 0], 0u64);
    for hit in &hits {
        counts[class_of(hit.key)] += 1;
        summed += sizes[class_of(hit.key)];
    }
    assert!(counts[0] > 0 && counts[1] > 0, "{counts:?}");
    let span = ran.samples.spanned("saturation").unwrap();
    assert_eq!(span.compared_bytes, Some(summed));
    let bodies: u64 = hits.iter().map(|hit| hit.bytes).sum();
    assert_eq!(span.hit_bytes, bodies);
}

#[test]
fn only_the_saturation_s_span_states_the_bytes_its_hits_compare() {
    let (ran, _) = ran(&plan(), &Scratch::new());
    assert_eq!(cut_of(&ran), None);
    for phase in PHASES {
        let span = ran.samples.spanned(phase).unwrap();
        let stated = span.compared_bytes.is_some();
        assert_eq!(stated, phase == "saturation", "{phase}");
    }
    let restart = ran.samples.spanned("restart").unwrap();
    assert!(restart.hit_bytes > 0);
}

#[test]
fn a_wait_writes_its_word_ends_at_the_same_line_and_leaves_the_next_bytes_unread() {
    let ((mut release, word), mut step) = gate();
    release.write_all(b"steady\nload\n").unwrap();
    let (mut clock, mut turns) = (ticks(1), 0);
    let mut turn = || turns += 1;
    let waited = released(&mut step, "steady", (&mut clock, secs(8)), &mut turn);
    assert_eq!(waited, Ok(()));
    let waited = released(&mut step, "load", (&mut clock, secs(8)), &mut turn);
    assert_eq!((waited, turns), (Ok(()), 0));
    drop(step);
    assert_eq!(read_whole(word), Some(b"steady\nload\n".to_vec()));
}

#[test]
fn a_wait_ends_with_step_at_another_word_the_channel_s_end_or_a_refused_write() {
    type Act = fn(&mut Option<PipeWriter>, &mut Option<PipeReader>);
    let cases: [(&str, Act); 5] = [
        ("another word", |go, _| {
            go.as_mut().unwrap().write_all(b"load\n").unwrap()
        }),
        ("a word with no line feed", |go, _| {
            go.as_mut().unwrap().write_all(b"steadyX").unwrap()
        }),
        ("its word twice joined", |go, _| {
            go.as_mut().unwrap().write_all(b"steadysteady\n").unwrap()
        }),
        ("the end of go", |go, _| drop(go.take())),
        ("a closed ready", |_, ready| drop(ready.take())),
    ];
    for (case, act) in cases {
        // `spawn_quiet` serializes each test case with guarded spawns. A forked child can retain the `go` writer and `ready` reader until exec, delaying EOF on `go` and allowing a write to `ready` to succeed.
        let quiet = super::binding::spawn_quiet();
        let ((release, word), mut step) = gate();
        let (mut release, mut word) = (Some(release), Some(word));
        act(&mut release, &mut word);
        let waited = counted(&mut step, ticks(1), secs(40));
        drop(quiet);
        assert_eq!(waited.cut(), Some("step"), "{case}");
        assert!(waited.ended_at_a_look(), "{case}: {waited:?}");
        assert_eq!(replied(&mut step).as_deref(), Some("clock"), "{case}");
    }
}

/// The second wait's `go` holds the first wait's line, whose length equals the second line's, so a worker that kept the first line across the refused write would release the second wait with `Ok`.
#[test]
fn a_refused_write_of_a_later_word_leaves_no_earlier_line_to_match() {
    let quiet = super::binding::spawn_quiet();
    let ((mut release, mut word), mut step) = gate();
    release.write_all(b"steady\n").unwrap();
    let mut clock = ticks(1);
    let waited = released(&mut step, "steady", (&mut clock, secs(40)), &mut || {});
    assert_eq!(waited, Ok(()));
    let said = line_of(&mut word, Instant::now() + HELD);
    assert_eq!(said.as_deref(), Some("steady\n"));
    drop(word);
    release.write_all(b"steady\n").unwrap();
    assert_eq!("steady\n".len(), "refill\n".len());
    let waited = released(&mut step, "refill", (&mut clock, secs(40)), &mut || {});
    drop(quiet);
    assert_eq!(waited.map_err(|cut| cut.what), Err("step".to_owned()));
    assert_eq!(replied(&mut step).as_deref(), Some("clock"));
}

/// Before the first writer opens `go`, each poll reports zero ready descriptors, so `released` retries until `limit`. Closing the writer makes EOF observable on the first poll, so `released` returns `step`.
#[test]
fn a_wait_on_a_named_pipe_no_writer_opened_turns_to_its_limit_and_one_a_writer_left_ends_with_step()
{
    use std::os::unix::fs::OpenOptionsExt;
    let quiet = super::binding::spawn_quiet();
    for written in [false, true] {
        let scratch = Scratch::new();
        let named = scratch.path().join("go");
        super::inputs_tests::fifo(&named);
        let mut opened = std::fs::OpenOptions::new();
        let go = opened
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&named);
        let go = go.unwrap();
        if written {
            drop(
                std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&named)
                    .unwrap(),
            );
        }
        let probe = PipeReader::from(OwnedFd::from(go.try_clone().unwrap()));
        assert_eq!(readable(&probe).ok(), Some(written), "{written}");
        drop(probe);
        let (_word, ready) = std::io::pipe().unwrap();
        let mut step = Step::new(stepped(go, ready)).unwrap();
        let limit = if written { secs(40) } else { secs(4) };
        let waited = counted(&mut step, ticks(1), limit);
        match written {
            true => {
                assert!(
                    waited.cut() == Some("step") && waited.ended_at_a_look(),
                    "{waited:?}"
                );
                assert_eq!(replied(&mut step).as_deref(), Some("clock"));
            }
            false => assert_eq!((waited.cut(), waited.turns), (Some("limit"), 3)),
        }
    }
    drop(quiet);
}

#[test]
fn a_wait_ends_with_limit_at_the_limit_and_with_clock_at_a_failed_reading() {
    let ((_release, _word), mut step) = gate();
    let (mut clock, mut turns) = (ticks(10), 0);
    let waited = released(&mut step, "refill", (&mut clock, secs(30)), &mut || {
        turns += 1;
        assert!(turns <= 2, "a wait turned past its limit");
    });
    assert_eq!(
        (waited.map_err(|cut| cut.what), turns),
        (Err("limit".to_owned()), 2)
    );
    let mut failed = || None;
    let waited = released(&mut step, "refill", (&mut failed, u64::MAX), &mut || {
        panic!("a wait turned behind a failed reading")
    });
    assert_eq!(waited.map_err(|cut| cut.what), Err("clock".to_owned()));
}

#[test]
fn a_wait_on_an_empty_pipe_turns_until_its_word_arrives_whole_or_in_two_parts() {
    for (ahead, late) in [("", "restart\n"), ("rest", "art\n")] {
        let ((mut release, _word), mut step) = gate();
        release.write_all(ahead.as_bytes()).unwrap();
        let (mut clock, mut turns) = (ticks(1), 0);
        let waited = released(&mut step, "restart", (&mut clock, secs(8)), &mut || {
            turns += 1;
            if turns == 1 {
                release.write_all(late.as_bytes()).unwrap();
            }
        });
        assert_eq!((waited, turns), (Ok(()), 1), "{ahead:?}");
    }
}

/// A peer's blocking `splice` holds the kernel lock of its pipe while the socket at the other end of the `splice` makes no progress. Closing `far` ends that wait and the `splice`.
pub(crate) struct PipeLock {
    far: Option<UnixStream>,
    peer: Option<std::thread::JoinHandle<()>>,
}

impl PipeLock {
    /// The peer holds `pipe`'s lock while `splice` waits for data from the empty socket.
    pub(crate) fn on_write(pipe: PipeWriter) -> Self {
        let (near, far) = UnixStream::pair().unwrap();
        Self::over(far, near.into(), pipe.into())
    }

    /// The peer holds `pipe`'s lock while `splice` waits for room in the full socket. The caller leaves a byte in `pipe` for the `splice` to take.
    pub(crate) fn on_read(pipe: PipeReader) -> Self {
        let (mut near, far) = UnixStream::pair().unwrap();
        near.set_nonblocking(true).unwrap();
        for room in [1 << 16, 1] {
            while near.write(&vec![0; room]).is_ok() {}
        }
        near.set_nonblocking(false).unwrap();
        Self::over(far, pipe.into(), near.into())
    }

    fn over(far: UnixStream, from: OwnedFd, to: OwnedFd) -> Self {
        let (tell, told) = channel();
        let peer = std::thread::spawn(move || {
            let _ = tell.send(std::fs::File::open("/proc/thread-self/stat"));
            let (from, to, none) = (from.as_raw_fd(), to.as_raw_fd(), std::ptr::null_mut());
            // SAFETY: this closure owns both descriptors, and `splice` accepts a null offset for a pipe or a socket.
            unsafe { libc::splice(from, none, to, none, 1, 0) };
        });
        let stat = told.recv_timeout(HELD).expect("the peer's thread");
        let stat = stat.expect("the peer's stat file");
        let lock = Self {
            far: Some(far),
            peer: Some(peer),
        };
        let until = Instant::now() + HELD;
        let asleep = || {
            use std::os::unix::fs::FileExt;
            let mut text = [0; 512];
            let read = stat.read_at(&mut text, 0).unwrap_or_else(|gone| {
                panic!(
                    "premise: the peer stays in its splice: {gone}; a splice from a pipe into a full \
                     socket holds the pipe's lock on Linux 6.5 and later"
                )
            });
            let text = String::from_utf8_lossy(&text[..read]);
            (text.rsplit(") ").next()).is_some_and(|rest| rest.starts_with('S'))
        };
        while !asleep() {
            assert!(Instant::now() < until, "the peer sleeps in its splice");
            std::thread::sleep(Duration::from_millis(1));
        }
        lock
    }
}

impl Drop for PipeLock {
    fn drop(&mut self) {
        drop(self.far.take());
        let peer = self.peer.take().map(|peer| peer.join());
        assert!(std::thread::panicking() || peer.is_some_and(|ended| ended.is_ok()));
    }
}

#[test]
fn a_gate_whose_worker_a_peer_holds_in_the_pipe_lock_ends_at_one_watch_with_step_held() {
    let _quiet = super::binding::spawn_quiet();
    for on_go in [true, false] {
        let (go, mut release) = std::io::pipe().unwrap();
        let (word, mut ready) = std::io::pipe().unwrap();
        release.write_all(b"lo").unwrap();
        ready.write_all(b"-").unwrap();
        let mut step = Step::new(stepped(go, ready)).unwrap();
        let lock = match on_go {
            true => PipeLock::on_write(release.try_clone().unwrap()),
            false => PipeLock::on_read(word.try_clone().unwrap()),
        };
        let ended = within(move || {
            let waited = released(&mut step, "load", (&mut ticks(1), secs(4)), &mut || {});
            let start = Instant::now();
            let ended = step.end();
            let took = start.elapsed();
            let what = |end: Result<(), Cut>| end.map_err(|cut| cut.what);
            (what(waited), what(ended), took, step)
        });
        let mut lock = Some(lock);
        if !on_go {
            assert_eq!(held_on(&word).len(), 3, "the held write keeps ready open");
            drop(lock.take());
        }
        let said = read_whole(word);
        drop(lock);
        let (waited, ended, took, step) = ended.expect("the gate's end ahead of the peer's");
        assert_eq!(waited, Err("limit".to_owned()), "{on_go}");
        assert_eq!(ended, Err(STEP_HELD.to_owned()), "{on_go}");
        assert!(WATCH <= took && took < 2 * WATCH, "{took:?}");
        let whole = Some(b"-load\n".to_vec());
        assert_eq!(said, whole, "ready ends with its step kept, {on_go}");
        let start = Instant::now();
        drop(step);
        assert!(start.elapsed() < WATCH, "a gate is ended once");
    }
}

#[test]
fn a_gate_whose_ready_a_peer_holds_behind_the_worker_s_write_ends_at_one_watch_with_step_held() {
    let _quiet = super::binding::spawn_quiet();
    let (go, _release) = std::io::pipe().unwrap();
    let (word, mut ready) = std::io::pipe().unwrap();
    ready.write_all(b"-").unwrap();
    let mut step = Step::new(stepped(go, ready)).unwrap();
    let waited = released(&mut step, "load", (&mut ticks(1), secs(4)), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("limit".to_owned()));
    let idle = released(&mut step, "steady", (&mut || None, secs(4)), &mut || {});
    let answered = "premise: the worker answered a look behind its write";
    assert_eq!(
        idle.map_err(|cut| cut.what),
        Err("clock".to_owned()),
        "{answered}"
    );
    let lock = PipeLock::on_read(word.try_clone().unwrap());
    let ended = within(move || {
        let start = Instant::now();
        let ended = step.end().map_err(|cut| cut.what);
        (ended, start.elapsed(), step)
    });
    let open = held_on(&word).len();
    drop(lock);
    let (ended, took, step) = ended.expect("the gate's end ahead of the peer's");
    assert_eq!(ended, Err(STEP_HELD.to_owned()));
    assert!(WATCH <= took && took < 2 * WATCH, "{took:?}");
    assert_eq!(open, 2, "the close that the peer holds has left the table");
    assert_eq!(read_whole(word), Some(b"-load\n".to_vec()));
    drop(step);
}

#[test]
fn a_run_refused_ahead_of_its_phases_states_a_held_gate_behind_its_refusal_once() {
    let _quiet = super::binding::spawn_quiet();
    let refused = || "the tape".to_owned();
    assert_eq!(ended_behind(refused(), None), "the tape");
    for (held, named) in [(false, "the tape"), (true, "the tape; stop step-held")] {
        let ((release, word), mut step) = gate();
        let lock = held.then(|| PipeLock::on_write(release.try_clone().unwrap()));
        assert_eq!(ended_behind(refused(), Some(&mut step)), named);
        assert_eq!(read_whole(word), Some(Vec::new()), "ready ends, {named}");
        assert_eq!(ended_behind(refused(), Some(&mut step)), "the tape");
        drop((lock, step));
    }
}

#[test]
fn a_gate_whose_first_thread_fails_to_start_returns_while_a_peer_holds_go_and_leaves_go_open() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::phases_tests::",
        "a_gate_whose_first_thread_fails_to_start_returns_while_a_peer_holds_go_and_leaves_go_open",
    );
    crate::exact_child::run(case, Duration::from_secs(120), || {
        let (go, release) = std::io::pipe().unwrap();
        let (_word, ready) = std::io::pipe().unwrap();
        let ends = stepped(go, ready);
        let lock = PipeLock::on_write(release.try_clone().unwrap());
        let made = within(move || {
            let none = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: `none` remains valid for the duration of `setrlimit`.
            let lowered = unsafe { libc::setrlimit(libc::RLIMIT_NPROC, &raw const none) };
            assert_eq!(lowered, 0, "{}", std::io::Error::last_os_error());
            match threaded(Box::new(|| ())) {
                Err(_) => Ok(Step::new(ends).map(drop).map_err(|error| error.kind())),
                // A drop of `ends` here waits for the lock that the peer holds.
                Ok(()) => Err(ends),
            }
        });
        drop(lock);
        let made = made.expect("the gate's start ahead of the peer's end");
        let Ok(made) = made else {
            eprintln!("not run: this process starts a thread under a thread limit of 0");
            return;
        };
        assert_eq!(made, Err(std::io::ErrorKind::WouldBlock));
        assert_eq!(held_on(&release).len(), 2, "release and the go left open");
    });
}

#[test]
fn a_run_of_no_slot_ends_its_gate_and_states_a_held_one_behind_its_cut() {
    let _quiet = super::binding::spawn_quiet();
    let mut slotless = plan();
    slotless.shape.concurrency = 0;
    let (scratch, tape) = (Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan().shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, slotless.shape.bytes);
    for (held, named) in [
        (false, "concurrency"),
        (true, "concurrency; stop step-held"),
    ] {
        let ((release, word), mut step) = gate();
        let lock = held.then(|| PipeLock::on_write(release.try_clone().unwrap()));
        let clock = || -> Option<u64> { panic!("a run of no slot read the clock") };
        let (dir, gate) = (scratch.path(), Some(&mut step));
        let ran = gated(&mut rig, dir, &slotless, &tape, clock, gate);
        assert_eq!(cut_of(&ran), Some(named));
        assert_eq!(read_whole(word), Some(Vec::new()), "ready ends, {named}");
        drop((lock, step));
    }
}

struct Echo {
    line: usize,
    linger: Receiver<()>,
}

impl Peer for Echo {
    fn say(&mut self, line: Vec<u8>) {
        self.line = line.len();
    }

    fn look(&mut self, heard: usize) -> Option<usize> {
        self.line.checked_sub(heard)
    }
}

impl Drop for Echo {
    fn drop(&mut self) {
        let _ = self.linger.recv_timeout(HELD);
    }
}

#[test]
fn a_run_whose_five_phases_pass_and_whose_gate_outlasts_its_bound_is_cut_with_step_held_alone() {
    let plan = plan();
    let (scratch, tape) = (Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    let (stay, linger) = channel::<()>();
    let mut step = Step::apart(Echo { line: 0, linger }).unwrap();
    let (dir, clock) = (scratch.path(), walled(&now));
    let ran = gated(&mut rig, dir, &plan, &tape, clock, Some(&mut step));
    drop(stay);
    assert_eq!(cut_of(&ran), Some(STEP_HELD));
    let (_, _, phases) = form(ran.samples.text());
    assert_eq!(names(&phases), PHASES);
    assert!(phases.iter().all(|phase| phase.end_us.is_some()));
}

#[test]
#[cfg(debug_assertions)]
fn a_later_read_of_go_takes_the_first_read_s_buffer_and_a_refused_buffer_takes_no_byte() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::phases_tests::",
        "a_later_read_of_go_takes_the_first_read_s_buffer_and_a_refused_buffer_takes_no_byte",
    );
    crate::exact_child::run(case, Duration::from_secs(120), || {
        let room = 16 * LinuxPlatform.page_size().unwrap();
        let (go, mut release) = std::io::pipe().unwrap();
        let (_word, ready) = std::io::pipe().unwrap();
        resized(&release, room);
        let (tell, asked) = channel();
        let seen = move |go: &PipeReader| {
            let _ = tell.send(crate::instrument::allocated_bytes());
            readable(go)
        };
        let mut step = Step::polled(stepped(go, ready), Box::new(seen)).unwrap();
        for word in ["load", "steady", "restart"] {
            release.write_all(format!("{word}\n").as_bytes()).unwrap();
            let waited = released(&mut step, word, (&mut ticks(1), secs(40)), &mut || {});
            assert_eq!(waited.map_err(|cut| cut.what), Ok(()), "{word}");
        }
        let read: Vec<usize> = asked.try_iter().collect();
        let [first, second, third] = read[..] else {
            panic!("premise: one look a word: {read:?}");
        };
        assert!(
            second - first > room,
            "premise: the first read's buffer: {read:?}"
        );
        assert!(third - second < room, "the second read's buffer: {read:?}");
        drop(step);

        super::binding::head_form! {
            let (go, mut release) = std::io::pipe().unwrap();
            let (_word, ready) = std::io::pipe().unwrap();
            let mut unread = go.try_clone().unwrap();
            let refused = |go: &PipeReader| {
                let read = readable(go);
                crate::instrument::refuse_next();
                read
            };
            let mut step = Step::polled(stepped(go, ready), Box::new(refused)).unwrap();
            release.write_all(b"load\n").unwrap();
            let waited = released(&mut step, "load", (&mut ticks(1), secs(40)), &mut || {});
            assert_eq!(waited.map_err(|cut| cut.what), Err("step".to_owned()));
            let mut kept = [0; 8];
            assert_eq!(
                unread.read(&mut kept).ok(),
                Some(5),
                "the refused read's bytes"
            );
            assert_eq!(&kept[..5], b"load\n");
        }
    });
}

fn within<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (done, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(run()));
    ended.recv_timeout(HELD).ok()
}

#[test]
fn a_wait_whose_ready_holds_no_room_for_its_word_is_cut_with_step_and_does_not_sleep_in_its_write()
{
    let (go, _release) = std::io::pipe().unwrap();
    let (word, mut ready) = std::io::pipe().unwrap();
    // SAFETY: `F_GETPIPE_SZ` takes only the descriptor and command arguments, and `ready` holds the descriptor open.
    let room = unsafe { libc::fcntl(ready.as_raw_fd(), libc::F_GETPIPE_SZ) };
    ready.write_all(&vec![0u8; room as usize]).unwrap();
    let mut step = Step::new(stepped(go, ready)).unwrap();
    let waited = within(move || {
        let mut clock = ticks(1);
        let waited = released(&mut step, "steady", (&mut clock, secs(8)), &mut || {});
        (waited, replied(&mut step))
    });
    drop(word);
    let waited = waited.map(|(waited, next)| (waited.map_err(|cut| cut.what), next));
    assert_eq!(
        waited,
        Some((Err("step".to_owned()), Some("clock".to_owned())))
    );
}

#[test]
fn a_wait_whose_go_reads_ready_and_holds_no_byte_turns_to_its_limit_and_does_not_sleep_in_its_read()
{
    let (go, mut release) = std::io::pipe().unwrap();
    let (_word, ready) = std::io::pipe().unwrap();
    let (drain, marker) = (go.try_clone().unwrap(), release.try_clone().unwrap());
    let readied = Arc::new(AtomicUsize::new(0));
    let seen = readied.clone();
    let seen_and_drained = move |pipe: &PipeReader| {
        (&marker).write_all(b"x")?;
        let ready = readable(pipe)?;
        (&drain).read_exact(&mut [0u8; 1])?;
        seen.fetch_add(usize::from(ready), Relaxed);
        Ok(ready)
    };
    let mut step = Step::polled(stepped(go, ready), Box::new(seen_and_drained)).unwrap();
    let waited = within(move || {
        let (mut clock, mut turns) = (ticks(1), 0);
        let waited = released(&mut step, "steady", (&mut clock, secs(4)), &mut || {
            turns += 1
        });
        (waited.map_err(|cut| cut.what), turns)
    });
    let _ = release.write_all(b"x");
    drop(release);
    assert_eq!(waited, Some((Err("limit".to_owned()), 3)));
    assert_eq!(readied.load(Relaxed), 3);
}

/// The failed readiness check leaves `steady\n` pending on `go`. The second wait's `Ok(())` confirms that the same `Step` can still serve a wait.
#[test]
fn a_wait_whose_go_s_readiness_check_fails_ends_with_step_and_its_worker_serves_the_next_wait() {
    let (go, mut release) = std::io::pipe().unwrap();
    let (_word, ready) = std::io::pipe().unwrap();
    release.write_all(b"steady\n").unwrap();
    let polls = Arc::new(AtomicUsize::new(0));
    let polled = polls.clone();
    const STALLED: Duration = Duration::from_millis(1_500);
    let unread_once = move |pipe: &PipeReader| match polled.fetch_add(1, Relaxed) {
        0 => Err(std::io::Error::other("readiness")),
        _ => {
            std::thread::sleep(STALLED);
            readable(pipe)
        }
    };
    let mut step = Step::polled(stepped(go, ready), Box::new(unread_once)).unwrap();
    let waited = within(move || {
        let first = counted(&mut step, ticks(1), secs(4_000));
        (first, counted(&mut step, ticks(1), secs(4_000)))
    });
    let (first, second) = waited.expect("both waits' ends within the bound");
    assert!(
        first.cut() == Some("step") && first.ended_at_a_look(),
        "{first:?}"
    );
    assert!(
        second.waited == Ok(()) && second.ended_at_a_look(),
        "{second:?}"
    );
    assert_eq!(polls.load(Relaxed), 2);
}

const HELD: Duration = Duration::from_secs(20);

/// `Asleep` stalls the first `look` after `ahead` calls for up to `HELD`. When a test sends `release` after the wait returns, `true` on `woke` confirms that the stall outlasted the wait. Each later `entered` signal identifies another `look`.
struct Asleep {
    ahead: usize,
    held: Option<Receiver<()>>,
    entered: Sender<()>,
    woke: Sender<bool>,
    asked: Arc<AtomicUsize>,
    first: usize,
    later: fn(usize) -> Option<usize>,
    linger: Option<Receiver<()>>,
}

impl Peer for Asleep {
    fn say(&mut self, _: Vec<u8>) {}

    fn look(&mut self, heard: usize) -> Option<usize> {
        if self.asked.fetch_add(1, Relaxed) < self.ahead {
            return (self.later)(heard);
        }
        let _ = self.entered.send(());
        let Some(held) = self.held.take() else {
            return (self.later)(heard);
        };
        let released = held.recv_timeout(HELD).is_ok();
        let _ = self.woke.send(released);
        Some(self.first)
    }
}

impl Drop for Asleep {
    fn drop(&mut self) {
        if let Some(linger) = self.linger.take() {
            let _ = linger.recv_timeout(HELD);
        }
    }
}

struct Stalled {
    release: Sender<()>,
    entered: Receiver<()>,
    look_end: Receiver<bool>,
    asked: Arc<AtomicUsize>,
}

fn asleep(first: usize, later: fn(usize) -> Option<usize>) -> (Stalled, Step) {
    parked(0, first, later, None)
}

fn parked(
    ahead: usize,
    first: usize,
    later: fn(usize) -> Option<usize>,
    linger: Option<Receiver<()>>,
) -> (Stalled, Step) {
    let (release, held) = channel::<()>();
    let (entered_by, entered) = channel();
    let (woke, look_end) = channel();
    let asked = Arc::new(AtomicUsize::new(0));
    let peer = Asleep {
        ahead,
        held: Some(held),
        entered: entered_by,
        woke,
        asked: asked.clone(),
        first,
        later,
        linger,
    };
    let stalled = Stalled {
        release,
        entered,
        look_end,
        asked,
    };
    (stalled, Step::apart(peer).unwrap())
}

type Waited = (Step, Result<(), String>, u32);

#[derive(Debug)]
struct Counted {
    waited: Result<(), String>,
    turns: u32,
    order: String,
}

impl Counted {
    fn cut(&self) -> Option<&str> {
        self.waited.as_ref().err().map(String::as_str)
    }

    fn ended_at_a_look(&self) -> bool {
        self.order.replace('l', "").ends_with("rr")
    }
}

type Order = Arc<Mutex<String>>;

/// An outstanding look makes the probe wait return `step` before its first clock read. If the preceding wait received the reply, the probe reaches the failing clock and returns `clock`.
fn replied(step: &mut Step) -> Option<String> {
    let waited = released(step, "steady", (&mut || None, secs(40)), &mut || {});
    waited.err().map(|cut| cut.what)
}

fn counted(step: &mut Step, clock: impl FnMut() -> Option<u64>, limit_us: u64) -> Counted {
    counted_in(step, clock, limit_us, &Order::default())
}

fn counted_in(
    step: &mut Step,
    mut clock: impl FnMut() -> Option<u64>,
    limit_us: u64,
    order: &Order,
) -> Counted {
    let mut read = || {
        order.lock().unwrap().push('r');
        clock()
    };
    let mut turn = || order.lock().unwrap().push('t');
    let waited = released(step, "steady", (&mut read, limit_us), &mut turn);
    let order = order.lock().unwrap().clone();
    Counted {
        waited: waited.map_err(|cut| cut.what),
        turns: order.matches('t').count() as u32,
        order,
    }
}

fn waited_within(
    mut step: Step,
    mut clock: impl FnMut() -> Option<u64> + Send + 'static,
    limit_us: u64,
) -> Option<Waited> {
    within(move || {
        let mut turns = 0;
        let waited = released(&mut step, "steady", (&mut clock, limit_us), &mut || {
            turns += 1
        });
        (step, waited.map_err(|cut| cut.what), turns)
    })
}

#[test]
fn a_look_that_sleeps_holds_neither_the_clock_nor_the_turns_of_its_wait_and_is_asked_once() {
    let (stalled, step) = asleep(0, |_| Some(0));
    let waited = waited_within(step, ticks(10), secs(60));
    assert_eq!(stalled.entered.recv_timeout(HELD), Ok(()));
    let _ = stalled.release.send(());
    assert_eq!(
        stalled.look_end.recv_timeout(HELD),
        Ok(true),
        "the wait returned behind its look"
    );
    let (_step, waited, turns) = waited.expect("the wait's end within the bound");
    // `_step` keeps the step alive after release so the test can detect a queued `look` through `entered`.
    let again = stalled.entered.recv_timeout(Duration::from_millis(100));
    assert_eq!(again, Err(RecvTimeoutError::Timeout));
    assert_eq!(stalled.asked.load(Relaxed), 1);
    assert_eq!((waited, turns), (Err("limit".to_owned()), 5));
}

#[test]
fn a_wait_whose_look_stalls_returns_at_its_limit_or_within_the_floor_of_it_on_the_wall_clock() {
    let rows = [
        (Duration::from_millis(200), Duration::from_millis(600)),
        (Duration::from_millis(5), Duration::from_millis(100)),
    ];
    for (limit, bound) in rows {
        let (stalled, mut step) = asleep(0, |_| Some(0));
        let timed = within(move || {
            let mut start = None;
            let mut clock = || {
                let start = *start.get_or_insert_with(Instant::now);
                Some(start.elapsed().as_micros() as u64 + 1)
            };
            let limit_us = limit.as_micros() as u64;
            let waited = released(&mut step, "steady", (&mut clock, limit_us), &mut || {});
            let took = start.map(|start| start.elapsed());
            (step, waited.map_err(|cut| cut.what), took)
        });
        assert_eq!(stalled.entered.recv_timeout(HELD), Ok(()), "{limit:?}");
        let _ = stalled.release.send(());
        assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true), "{limit:?}");
        let (_step, waited, took) = timed.expect("the wait's end within the bound");
        assert_eq!(waited, Err("limit".to_owned()), "{limit:?}");
        let held = took.is_some_and(|took| limit <= took && took < bound);
        assert!(held, "{limit:?} {took:?}");
    }
}

#[test]
fn the_turns_behind_an_unanswered_look_wait_the_poll_interval_each() {
    let (stalled, mut step) = asleep(0, |_| Some(0));
    let paced = within(move || {
        let (mut clock, mut turns, mut first) = (ticks(1), 0u32, None);
        let waited = released(&mut step, "steady", (&mut clock, secs(42)), &mut || {
            turns += 1;
            first.get_or_insert_with(Instant::now);
        });
        let later = first.map(|first| first.elapsed());
        (waited.map_err(|cut| cut.what), turns, later)
    });
    let _ = stalled.release.send(());
    assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true));
    let (waited, turns, later) = paced.expect("the wait's end within the bound");
    assert_eq!((waited, turns), (Err("limit".to_owned()), 41));
    let poll = super::tools::POLL;
    let paced = later.is_some_and(|later| 40 * poll <= later && later < 400 * poll);
    assert!(paced, "{later:?}");
}

#[test]
fn a_wait_behind_an_unanswered_look_is_cut_with_step_ahead_of_its_first_reading() {
    let (stalled, step) = asleep(0, |_| Some(0));
    let waited = waited_within(step, ticks(10), secs(20));
    let (mut step, waited, _) = waited.expect("the wait's end within the bound");
    assert_eq!(waited, Err("limit".to_owned()));
    let mut unread = || -> Option<u64> { panic!("the second wait read the clock") };
    let waited = released(&mut step, "steady", (&mut unread, u64::MAX), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("step".to_owned()));
    let _ = stalled.release.send(());
    assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true));
    assert_eq!(stalled.asked.load(Relaxed), 1);
}

#[test]
fn a_look_answered_late_is_taken_with_its_count_and_the_next_look_starts_behind_it() {
    let rest = |heard: usize| (heard == 1).then_some("steady\n".len() - 1);
    let (stalled, mut step) = asleep(1, rest);
    let waited = within(move || {
        let (mut clock, mut turns) = (ticks(1), 0);
        let waited = released(&mut step, "steady", (&mut clock, secs(400)), &mut || {
            turns += 1;
            if turns == 2 {
                stalled.release.send(()).unwrap();
            }
        });
        let woke = stalled.look_end.recv_timeout(HELD);
        (waited.map_err(|cut| cut.what), turns >= 2, woke)
    });
    assert_eq!(waited, Some((Ok(()), true, Ok(true))));
}

#[test]
fn a_dropped_step_with_a_look_pending_returns_within_one_watch_interval() {
    let (stalled, step) = asleep(0, |_| Some(0));
    let waited = waited_within(step, ticks(10), secs(20));
    let (step, waited, _) = waited.expect("the wait's end within the bound");
    assert_eq!(waited, Err("limit".to_owned()));
    assert_eq!(stalled.entered.recv_timeout(HELD), Ok(()));
    let took = within(move || {
        let start = Instant::now();
        drop(step);
        start.elapsed()
    });
    let _ = stalled.release.send(());
    assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true));
    assert!(
        took.is_some_and(|took| WATCH <= took && took < 2 * WATCH),
        "{took:?}"
    );
}

#[test]
fn a_reply_wait_behind_a_reading_that_moved_toward_the_limit_lasts_what_that_reading_left() {
    let (stalled, mut step) = parked(1, 0, |_| Some(0), None);
    let timed = within(move || {
        let limit_us = secs(10);
        let mut readings = [1, limit_us - 50_000, limit_us].into_iter();
        let mut turned = Vec::new();
        let mut turn = || turned.push(Instant::now());
        let clock = &mut || readings.next();
        let waited = released(&mut step, "steady", (clock, limit_us), &mut turn);
        (step, waited.map_err(|cut| cut.what), turned)
    });
    let _ = stalled.release.send(());
    assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true));
    let (_step, waited, turned) = timed.expect("the wait's end within the bound");
    assert_eq!((waited, turned.len()), (Err("limit".to_owned()), 2));
    let took = turned[1] - turned[0];
    let left = Duration::from_millis(50);
    assert!(left <= took && took < WATCH, "{took:?}");
}

/// The clock sets the second reading to `limit_us - 1` and keeps the same offset for the third, so their difference measures elapsed time. The `FLOOR` lower bound checks the minimum wait; the cutoff at `limit_us + WATCH / 2` allows for scheduling delay while still detecting a full `WATCH` wait.
#[test]
fn a_wait_behind_a_reading_under_the_floor_of_its_limit_waits_the_floor_and_ends_under_half_a_watch_past_it()
 {
    let (stalled, mut step) = parked(1, 0, |_| Some(0), None);
    let limit_us = secs(10);
    let timed = within(move || {
        let (mut start, mut ahead, mut readings) = (None, None, Vec::new());
        let mut clock = || {
            let elapsed = start.get_or_insert_with(Instant::now).elapsed().as_micros() as u64;
            if readings.len() == 1 {
                ahead = Some(limit_us - 1 - (elapsed + 1));
            }
            let at = elapsed + 1 + ahead.unwrap_or(0);
            readings.push(at);
            Some(at)
        };
        let waited = released(&mut step, "steady", (&mut clock, limit_us), &mut || {});
        (step, waited.map_err(|cut| cut.what), readings)
    });
    let _ = stalled.release.send(());
    assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true));
    let (_step, waited, readings) = timed.expect("the wait's end within the bound");
    assert_eq!((waited, readings.len()), (Err("limit".to_owned()), 3));
    let (stale, last) = (readings[1], readings[2]);
    assert_eq!(stale, limit_us - 1);
    let floor = FLOOR.as_micros() as u64;
    const { assert!(FLOOR.as_millis() == 20 && FLOOR.as_micros() > super::tools::POLL.as_micros()) };
    assert!(last - stale >= floor, "{readings:?}");
    let past = (WATCH / 2).as_micros() as u64;
    assert!(last - limit_us < past, "{readings:?}");
}

/// `Step::answered` queues the reply before the first look. The second clock reading follows that look and can override its result with `limit` or `clock`.
#[test]
fn a_reading_at_the_limit_or_a_failed_one_behind_the_reply_that_ends_a_wait_cuts_it_with_limit_or_clock()
 {
    let late = |reply: Option<usize>, behind: Option<u64>| {
        let (mut step, _asks) = Step::answered(reply);
        let mut readings = [Some(secs(1)), behind.map(secs)].into_iter();
        let clock = || readings.next().expect("a third reading");
        let waited = counted(&mut step, clock, secs(8));
        assert_eq!(waited.order, "rr", "{reply:?} {behind:?}: {waited:?}");
        waited.waited
    };
    let cut = |what: &str| Err(what.to_owned());
    let whole = Some("steady\n".len());
    assert_eq!(late(whole, Some(7)), Ok(()));
    assert_eq!(late(whole, Some(8)), cut("limit"));
    assert_eq!(late(whole, None), cut("clock"));
    assert_eq!(late(None, Some(7)), cut("step"));
    assert_eq!(late(None, Some(8)), cut("limit"));
    assert_eq!(late(None, None), cut("clock"));
}

#[test]
fn a_mismatch_and_an_end_of_go_are_refused_at_the_wait_s_first_look() {
    for (row, sent) in [
        ("another word", Some(&b"load\n"[..])),
        ("the end of go", None),
    ] {
        let quiet = super::binding::spawn_quiet();
        let (go, mut release) = std::io::pipe().unwrap();
        let (_word, ready) = std::io::pipe().unwrap();
        let release = match sent {
            Some(bytes) => {
                release.write_all(bytes).unwrap();
                Some(release)
            }
            None => {
                drop(release);
                None
            }
        };
        let order = Order::default();
        let looked = order.clone();
        let recording = move |pipe: &PipeReader| {
            looked.lock().unwrap().push('l');
            readable(pipe)
        };
        let mut step = Step::polled(stepped(go, ready), Box::new(recording)).unwrap();
        let waited = within(move || {
            let waited = counted_in(&mut step, ticks(1), secs(4_000), &order);
            (waited, replied(&mut step))
        });
        drop(quiet);
        let (waited, next) = waited.expect("the wait's end within the bound");
        assert_eq!(next.as_deref(), Some("clock"), "{row}: {waited:?}");
        let looks = waited.order.matches('l').count();
        assert_eq!(
            (waited.cut(), looks),
            (Some("step"), 1),
            "{row}: {waited:?}"
        );
        assert!(waited.ended_at_a_look(), "{row}: {waited:?}");
        let (look, last) = (waited.order.rfind('l'), waited.order.rfind('r'));
        assert!(
            look < last,
            "{row}: the last reading stands behind the look: {waited:?}"
        );
        drop(release);
    }
}

#[test]
fn another_word_and_an_end_of_go_are_refused_at_the_return_of_the_first_look() {
    for (row, sent) in [
        ("another word", Some(&b"load\n"[..])),
        ("the end of go", None),
    ] {
        let quiet = super::binding::spawn_quiet();
        let (go, mut release) = std::io::pipe().unwrap();
        let (_word, ready) = std::io::pipe().unwrap();
        let release = sent.map(|bytes| {
            release.write_all(bytes).unwrap();
            release
        });
        let returns = Arc::new(Mutex::new(Vec::new()));
        let seen = returns.clone();
        let looked = move |answer: Option<usize>| seen.lock().unwrap().push(answer);
        let mut step = Step::observed(stepped(go, ready), Box::new(looked)).unwrap();
        let waited = within(move || {
            let waited = counted(&mut step, ticks(1), secs(4_000));
            (waited, replied(&mut step))
        });
        drop(quiet);
        let (waited, _) = waited.expect("the wait's end within the bound");
        assert_eq!(waited.cut(), Some("step"), "{row}: {waited:?}");
        let returns = returns.lock().unwrap().clone();
        assert_eq!(
            returns.first(),
            Some(&None),
            "{row}: the first look refuses: {returns:?}"
        );
        drop(release);
    }
}

/// `Asleep` holds the first look until the wait has returned, so the reply wait times out. The reading behind the turn that follows the timeout cuts the wait with `limit` or `clock`.
#[test]
fn a_reading_at_the_limit_or_a_failed_one_behind_a_reply_timeout_cuts_the_wait_behind_one_turn() {
    let limit_us = secs(8);
    for (behind, cut) in [(Some(limit_us), "limit"), (None, "clock")] {
        let (stalled, mut step) = asleep(0, |_| Some(0));
        let waited = within(move || {
            let mut readings = [Some(limit_us - 1), behind].into_iter();
            let clock = move || readings.next().expect("a third reading");
            let waited = counted(&mut step, clock, limit_us);
            (step, waited)
        });
        let (_step, waited) = waited.expect("the wait's end within the bound");
        let _ = stalled.release.send(());
        assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true), "{cut}");
        let ended = (waited.cut(), waited.order.as_str());
        assert_eq!(ended, (Some(cut), "rtr"));
    }
}

/// `held_on` returns descriptor numbers in the calling process that refer to the same pipe as `end`, by [`open_files`].
pub(crate) fn held_on(end: &impl AsRawFd) -> Vec<i32> {
    let open = open_files();
    let own = open.iter().find(|(fd, _)| *fd == end.as_raw_fd());
    let (_, pipe) = *own.expect("an open pipe end");
    let same = open.into_iter().filter(|(_, file)| *file == pipe);
    same.map(|(fd, _)| fd).collect()
}

/// `open_files` returns the number of each descriptor of the calling process with the device and inode of its file. It
/// enumerates `/proc/self/fd` once, then calls `fstat` directly on each listed descriptor. A descriptor can close after
/// enumeration, as the enumeration's own does, so `open_files` skips listed descriptors on `EBADF` and panics on other
/// `fstat` errors.
pub(crate) fn open_files() -> Vec<(i32, (u64, u64))> {
    let placed = |fd: i32| {
        let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `found` provides aligned, writable storage for one `libc::stat`, which `fstat` uses as an output buffer.
        if unsafe { libc::fstat(fd, found.as_mut_ptr()) } != 0 {
            let error = std::io::Error::last_os_error();
            assert_eq!(
                error.raw_os_error(),
                Some(libc::EBADF),
                "descriptor {fd}: {error}"
            );
            return None;
        }
        // SAFETY: a zero result means the kernel filled the whole record.
        let found = unsafe { found.assume_init() };
        Some((fd, (found.st_dev, found.st_ino)))
    };
    let open = std::fs::read_dir("/proc/self/fd").unwrap();
    let open = open.map(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_str()
            .unwrap()
            .parse()
            .unwrap()
    });
    let listed: Vec<i32> = open.collect();
    listed.into_iter().filter_map(placed).collect()
}

#[test]
fn a_dropped_step_returns_with_both_pipe_ends_closed_or_behind_one_watch_interval_in_all() {
    let (go, mut release) = std::io::pipe().unwrap();
    let (word, ready) = std::io::pipe().unwrap();
    let (entered_by, entered) = channel();
    let (go_on, held) = channel::<()>();
    let polls = AtomicUsize::new(0);
    let stalled = move |pipe: &PipeReader| {
        if polls.fetch_add(1, Relaxed) > 0 {
            let _ = entered_by.send(());
            let _ = held.recv_timeout(HELD);
        }
        readable(pipe)
    };
    let mut step = Step::polled(stepped(go, ready), Box::new(stalled)).unwrap();
    release.write_all(b"load\n").unwrap();
    let waited = released(&mut step, "load", (&mut ticks(1), secs(8)), &mut || {});
    assert_eq!(waited, Ok(()));
    assert_eq!((held_on(&release).len(), held_on(&word).len()), (2, 2));
    let waited = released(&mut step, "steady", (&mut micro_ticks(), 4), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("limit".to_owned()));
    assert_eq!(entered.recv_timeout(HELD), Ok(()));
    let (dropping, begun) = channel();
    let (done, ended) = channel();
    std::thread::spawn(move || {
        let _ = dropping.send(());
        drop(step);
        let _ = done.send(());
    });
    assert_eq!(begun.recv_timeout(HELD), Ok(()));
    go_on.send(()).unwrap();
    assert_eq!(ended.recv_timeout(HELD), Ok(()));
    assert_eq!(held_on(&release), [release.as_raw_fd()]);
    assert_eq!(held_on(&word), [word.as_raw_fd()]);

    let (stay, linger) = channel::<()>();
    let (stalled, step) = parked(0, 0, |_| Some(0), Some(linger));
    let waited = waited_within(step, ticks(10), secs(20));
    let (step, waited, _) = waited.expect("the wait's end within the bound");
    assert_eq!(waited, Err("limit".to_owned()));
    assert_eq!(stalled.entered.recv_timeout(HELD), Ok(()));
    let (dropping, begun) = channel();
    let (done, ended) = channel();
    std::thread::spawn(move || {
        let start = Instant::now();
        let _ = dropping.send(start);
        drop(step);
        let _ = done.send(start.elapsed());
    });
    let start = begun.recv_timeout(HELD).expect("the drop's start");
    std::thread::sleep((start + WATCH / 2).saturating_duration_since(Instant::now()));
    stalled.release.send(()).unwrap();
    assert_eq!(stalled.look_end.recv_timeout(HELD), Ok(true));
    let took = ended.recv_timeout(HELD).expect("the drop's return");
    assert!(WATCH <= took && took < WATCH * 3 / 2, "{took:?}");
    drop(stay);
}

/// `Mute` models a stalled write so the test can drop `step` while a `look` is queued behind `say`.
struct Mute {
    held: Receiver<()>,
    said: Sender<()>,
    looked: Arc<AtomicUsize>,
    ended: Sender<()>,
}

impl Peer for Mute {
    fn say(&mut self, _: Vec<u8>) {
        let _ = self.said.send(());
        let _ = self.held.recv_timeout(HELD);
    }

    fn look(&mut self, _: usize) -> Option<usize> {
        self.looked.fetch_add(1, Relaxed);
        Some(0)
    }
}

impl Drop for Mute {
    fn drop(&mut self) {
        let _ = self.ended.send(());
    }
}

#[test]
fn a_dropped_step_starts_no_look_that_was_queued_behind_a_stalled_write() {
    let (release, held) = channel::<()>();
    let (said, saying) = channel();
    let (ended, worker_end) = channel();
    let looked = Arc::new(AtomicUsize::new(0));
    let mute = Mute {
        held,
        said,
        looked: looked.clone(),
        ended,
    };
    let mut step = Step::apart(mute).unwrap();
    let waited = released(&mut step, "load", (&mut ticks(1), secs(4)), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("limit".to_owned()));
    assert_eq!(saying.recv_timeout(HELD), Ok(()));
    let mut unread = || -> Option<u64> { panic!("the second wait read the clock") };
    let waited = released(&mut step, "load", (&mut unread, u64::MAX), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("step".to_owned()));
    let took = within(move || {
        let start = Instant::now();
        drop(step);
        start.elapsed()
    });
    assert!(
        took.is_some_and(|took| WATCH <= took && took < 2 * WATCH),
        "{took:?}"
    );
    release.send(()).unwrap();
    assert_eq!(worker_end.recv_timeout(HELD), Ok(()));
    assert_eq!(looked.load(Relaxed), 0, "a look started behind the drop");
}

#[test]
fn a_wait_whose_first_reading_fails_or_is_at_the_limit_writes_no_word() {
    let ((mut release, word), mut step) = gate();
    let mut failed = || None;
    let waited = released(&mut step, "steady", (&mut failed, u64::MAX), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("clock".to_owned()));
    let waited = released(&mut step, "steady", (&mut ticks(8), secs(8)), &mut || {});
    assert_eq!(waited.map_err(|cut| cut.what), Err("limit".to_owned()));
    release.write_all(b"steady\n").unwrap();
    let waited = released(&mut step, "steady", (&mut ticks(1), secs(8)), &mut || {});
    assert_eq!(waited, Ok(()));
    drop(step);
    assert_eq!(read_whole(word), Some(b"steady\n".to_vec()));
}

/// `CAPTURE` limits the bytes `read_whole` returns. `read_whole` probes for one extra byte to distinguish EOF at `CAPTURE` from overflow.
const CAPTURE: usize = 4096;

/// `captured` retries interrupted reads and returns the captured bytes at EOF. It returns `None` on overflow, timeout, polling errors, or other read errors. A poll started before the `until` deadline can finish after it.
pub(crate) fn captured(pipe: &mut PipeReader, until: Instant) -> Option<Vec<u8>> {
    captured_on(pipe, until, &mut Instant::now, &mut readable)
}

fn captured_on(
    pipe: &mut PipeReader,
    until: Instant,
    now: &mut dyn FnMut() -> Instant,
    ready: &mut dyn FnMut(&PipeReader) -> std::io::Result<bool>,
) -> Option<Vec<u8>> {
    let mut all = Vec::new();
    let mut block = [0u8; CAPTURE + 1];
    while now() < until && all.len() <= CAPTURE {
        if !ready(pipe).ok()? {
            continue;
        }
        match pipe.read(&mut block[..CAPTURE + 1 - all.len()]) {
            Ok(0) => return Some(all),
            Ok(read) => all.extend_from_slice(&block[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    None
}

fn read_whole(mut pipe: PipeReader) -> Option<Vec<u8>> {
    within(move || captured(&mut pipe, Instant::now() + HELD)).flatten()
}

/// `LINE_MOST` bounds the bytes of one line the starter reads, its line feed included.
const LINE_MOST: usize = 64;

/// `line_of` includes the line feed and leaves subsequent bytes for the next call. At EOF it returns the accumulated text, including an empty string at immediate EOF. It returns `None` if the pre-poll clock reading exceeds `until`, if a poll fails, or if all `LINE_MOST` bytes precede the line feed.
pub(crate) fn line_of(word: &mut PipeReader, until: Instant) -> Option<String> {
    line_on(word, until, &mut Instant::now, &mut readable)
}

fn line_on(
    word: &mut PipeReader,
    until: Instant,
    now: &mut dyn FnMut() -> Instant,
    ready: &mut dyn FnMut(&PipeReader) -> std::io::Result<bool>,
) -> Option<String> {
    let mut line = Vec::new();
    while line.last() != Some(&b'\n') {
        if now() > until || line.len() == LINE_MOST {
            return None;
        }
        if !ready(word).ok()? {
            continue;
        }
        let mut byte = [0u8; 1];
        match word.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => line.push(byte[0]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => panic!("ready: {error}"),
        }
    }
    Some(String::from_utf8(line).unwrap())
}

/// The writer thread lets `read` drain inputs larger than the one-page pipe. `HELD` bounds the wait for the write result after `read` returns.
fn fed<T>(
    bytes: Vec<u8>,
    read: impl FnOnce(PipeReader) -> T,
) -> (T, Option<Result<usize, std::io::ErrorKind>>) {
    let (pipe, mut writer) = std::io::pipe().unwrap();
    let page = LinuxPlatform.page_size().unwrap();
    let page = libc::c_int::try_from(page).unwrap();
    // SAFETY: `F_SETPIPE_SZ` takes only the descriptor, command and size arguments, and `writer` holds the descriptor open.
    let sized = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETPIPE_SZ, page) };
    assert_eq!(sized, page);
    let (wrote, written) = channel();
    std::thread::spawn(move || {
        let count = writer.write_all(&bytes).map(|()| bytes.len());
        drop(writer);
        let _ = wrote.send(count.map_err(|error| error.kind()));
    });
    let read = read(pipe);
    (read, written.recv_timeout(HELD).ok())
}

/// Closing the writer permits EOF. Both `captured` calls and the `line_of` call that rejects an oversized line return within `HELD / 2`. Capture overflow consumes `CAPTURE + 1` bytes; line overflow consumes `LINE_MOST` bytes and leaves the line feed for the next call. The deadline cases keep the writer open and the input below the byte limit, with lines unterminated, so only the scripted deadline triggers `None`.
#[test]
fn the_ready_capture_and_the_starter_s_line_read_stop_at_their_byte_and_time_bounds() {
    for (bytes, tail, whole) in [
        (CAPTURE, &b""[..], true),
        (CAPTURE + 1, &b"tail"[..], false),
    ] {
        let fed_bytes = [&vec![b'x'; bytes][..], tail].concat();
        let count = fed_bytes.len();
        let (read, wrote) = fed(fed_bytes, |mut pipe| {
            within(move || {
                let start = Instant::now();
                let read = captured(&mut pipe, start + HELD).map(|all| all.len());
                let quick = start.elapsed() < HELD / 2;
                let mut rest = Vec::new();
                let _ = pipe.read_to_end(&mut rest);
                (read, quick, rest)
            })
        });
        let kept = Some((whole.then_some(bytes), true, tail.to_vec()));
        assert_eq!(read, kept, "{bytes}");
        assert_eq!(wrote, Some(Ok(count)), "{bytes}");
    }
    let line = |bytes: usize| [vec![b'x'; bytes - 1], b"\n".to_vec()].concat();
    let fits = String::from_utf8(line(LINE_MOST)).unwrap();
    let lines = [fits.as_bytes(), b"next\n"].concat();
    let (read, wrote) = fed(lines.clone(), |mut word| {
        let until = Instant::now() + HELD;
        (line_of(&mut word, until), line_of(&mut word, until))
    });
    assert_eq!(read, (Some(fits), Some("next\n".to_owned())));
    assert_eq!(wrote, Some(Ok(lines.len())));
    let past = [&line(LINE_MOST + 1)[..], b"next\n"].concat();
    let (read, wrote) = fed(past.clone(), |mut word| {
        let start = Instant::now();
        let refused = line_of(&mut word, start + HELD);
        let quick = start.elapsed() < HELD / 2;
        let rest = [(); 2].map(|()| line_of(&mut word, start + HELD));
        (refused, quick, rest)
    });
    let rest = [Some("\n".to_owned()), Some("next\n".to_owned())];
    assert_eq!((read, wrote), ((None, true, rest), Some(Ok(past.len()))));

    // A capture polls behind a clock reading below `until`. A line read polls behind a reading at or below `until`.
    let scripted = |polls: &[&'static str], at: bool, past: Duration| {
        let (start, ahead) = (Instant::now(), polls.len());
        let (until, seen) = (start + HELD, Arc::new(Mutex::new(Vec::new())));
        let (clocked, polled) = (seen.clone(), seen.clone());
        let mut readings = 0;
        let now = move || {
            readings += 1;
            clocked.lock().unwrap().push("clock");
            match readings {
                readings if readings < ahead => start,
                readings if readings == ahead && at => until,
                readings if readings == ahead => start,
                readings if readings == ahead + 1 => until + past,
                readings => panic!("reading {readings} behind the deadline's"),
            }
        };
        let fails = polls.last() == Some(&"failed");
        let mut asked = 0;
        let ready = move |pipe: &PipeReader| -> std::io::Result<bool> {
            asked += 1;
            if fails && asked == ahead {
                polled.lock().unwrap().push("failed");
                return Err(std::io::Error::other("poll"));
            }
            let ready = readable(pipe)?;
            let event = if ready { "ready" } else { "empty" };
            polled.lock().unwrap().push(event);
            Ok(ready)
        };
        let each = polls.iter().flat_map(|poll| ["clock", *poll]);
        let order: Vec<&str> = match fails {
            true => each.collect(),
            false => each.chain(["clock"]).collect(),
        };
        (until, now, ready, seen, order)
    };
    let (on, past) = (Duration::ZERO, Duration::from_millis(1));
    let captures: [(&[&str], Duration); 3] = [
        (&["ready", "empty"], on),
        (&["ready", "empty"], past),
        (&["ready", "failed"], past),
    ];
    for (polls, last) in captures {
        let (mut pipe, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"xy").unwrap();
        let (until, mut now, mut ready, seen, order) = scripted(polls, false, last);
        let read = within(move || {
            let read = captured_on(&mut pipe, until, &mut now, &mut ready);
            (read, readable(&pipe).ok())
        });
        assert_eq!(read, Some((None, Some(false))), "{polls:?} {last:?}");
        assert_eq!(*seen.lock().unwrap(), order, "{polls:?} {last:?}");
        drop(writer);
    }
    let rows: [(&[u8], &[&str], bool, bool); 5] = [
        (b"lo", &["ready", "ready", "empty"], false, false),
        (b"lo", &["ready", "ready", "empty"], true, false),
        (b"", &["empty"], false, false),
        (b"", &["empty"], true, false),
        (b"lo", &["ready", "failed"], false, true),
    ];
    for (ahead, polls, at, unread) in rows {
        let (mut word, mut writer) = std::io::pipe().unwrap();
        writer.write_all(ahead).unwrap();
        let (until, mut now, mut ready, seen, order) = scripted(polls, at, past);
        let read = within(move || {
            let read = line_on(&mut word, until, &mut now, &mut ready);
            (read, readable(&word).ok())
        });
        assert_eq!(read, Some((None, Some(unread))), "{ahead:?} {polls:?} {at}");
        assert_eq!(*seen.lock().unwrap(), order, "{ahead:?} {polls:?} {at}");
        drop(writer);
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Release {
    Now,
    Stepped,
    /// `starter` snapshots `readings` after `act` returns and releases the word when it observes a change in that clock-reading count.
    Read,
    Closed,
}

fn starter(
    (mut release, word): (PipeWriter, PipeReader),
    (steps, readings): (&AtomicUsize, &AtomicUsize),
    act: impl Fn(&str) -> Release,
) -> Vec<String> {
    let (mut word, mut heard) = (word, Vec::new());
    for _ in PHASES {
        let Some(line) = line_of(&mut word, Instant::now() + WALL) else {
            return heard;
        };
        if line.is_empty() {
            break;
        }
        heard.push(line.clone());
        let act = act(line.trim_end());
        let before = (steps.load(Relaxed), readings.load(Relaxed));
        let until = Instant::now() + WALL;
        let held = || match act {
            Release::Stepped => steps.load(Relaxed) == before.0,
            Release::Read => readings.load(Relaxed) == before.1,
            Release::Now | Release::Closed => false,
        };
        while held() {
            if Instant::now() > until {
                return heard;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        match act {
            Release::Now | Release::Stepped | Release::Read => {
                release.write_all(line.as_bytes()).unwrap();
            }
            Release::Closed => break,
        }
    }
    heard
}

const WALL: Duration = Duration::from_secs(60);

fn walled<'c>(now: &'c Cell<u64>) -> impl FnMut() -> Option<u64> + 'c {
    let until = Instant::now() + WALL;
    move || {
        now.set(now.get() + STEP_US);
        (Instant::now() < until).then(|| now.get())
    }
}

type Stepped = Vec<(u64, usize)>;

fn gated_run(plan: &Plan, act: impl Fn(&str) -> Release + Send) -> (Ran, Stepped, Vec<String>) {
    let (scratch, tape) = (Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    let steps = rig.steps.clone();
    let readings = AtomicUsize::new(0);
    let (ends, mut step) = gate();
    std::thread::scope(|scope| {
        let heard = scope.spawn(|| starter(ends, (&steps, &readings), act));
        let mut clock = walled(&now);
        let counted = || {
            let read = clock();
            readings.fetch_add(1, Relaxed);
            read
        };
        let ran = gated(
            &mut rig,
            scratch.path(),
            plan,
            &tape,
            counted,
            Some(&mut step),
        );
        drop(step);
        assert_eq!(rig.starts, rig.sim.stops, "every driver started is stopped");
        (ran, rig.stepped, heard.join().unwrap())
    })
}

fn released_ahead(plan: &Plan, lines: &str) -> Ran {
    released_over(plan, TAPE, lines, None).0
}

fn released_over(
    plan: &Plan,
    tape: &str,
    lines: &str,
    lends_from_us: Option<u64>,
) -> (Ran, String) {
    let (scratch, tape) = (Scratch::new(), Tape::parse(tape).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    rig.exchange = lends_from_us.map(|from_us| (from_us, Exchange::lending(HELD_TURNS)));
    let ((mut release, word), mut step) = gate();
    release.write_all(lines.as_bytes()).unwrap();
    let (dir, clock) = (scratch.path(), walled(&now));
    let ran = gated(&mut rig, dir, plan, &tape, clock, Some(&mut step));
    assert_eq!(rig.starts, rig.sim.stops, "every driver started is stopped");
    let written = read_whole(word).expect("the words' end within the bound, with the step held");
    drop(step);
    (ran, String::from_utf8(written).unwrap())
}

fn steps_between(stepped: &[(u64, usize)], from_us: u64, to_us: u64) -> Vec<usize> {
    let between = stepped
        .iter()
        .filter(|(at, _)| from_us < *at && *at < to_us);
    between.map(|(_, room)| *room).collect()
}

#[test]
fn a_gated_run_waits_at_each_word_and_steps_its_open_tenure_between_looks() {
    let plan = plan();
    let pause = |word: &str| match word {
        "steady" | "saturation" => Release::Stepped,
        _ => Release::Now,
    };
    let (ran, stepped, heard) = gated_run(&plan, pause);
    assert_eq!(ran.cut, None);
    assert_eq!(heard, PHASES.map(|word| format!("{word}\n")));
    let (_, _, phases) = form(ran.samples.text());
    let [load, steady, saturation, ..] = phases.as_slice() else {
        panic!("{}", ran.samples.text());
    };
    let open = [(load, steady), (steady, saturation)];
    for (before, after) in open {
        let waited = steps_between(&stepped, before.end_us.unwrap(), after.begin_us);
        assert!(!waited.is_empty(), "{}", after.name);
        let roomy = waited.iter().all(|room| *room >= 2);
        assert!(roomy, "{} {waited:?}", after.name);
    }
    let (ungated, _) = run_with(&plan, TAPE, &Scratch::new(), STEP_US);
    let (_, _, phases) = form(ungated.samples.text());
    assert!(phases[1].begin_us - phases[0].end_us.unwrap() <= 2 * STEP_US);
}

#[test]
fn a_gated_run_released_ahead_makes_two_readings_a_wait_ahead_of_each_phase_s_first_reading() {
    let plan = plan();
    let lines = PHASES.map(|word| format!("{word}\n")).concat();
    let ran = released_ahead(&plan, &lines);
    assert_eq!(ran.cut, None);
    let (_, _, gated) = form(ran.samples.text());
    let (ungated, _) = run_with(&plan, TAPE, &Scratch::new(), STEP_US);
    let (_, _, ungated) = form(ungated.samples.text());
    assert_eq!(names(&gated), PHASES);
    for (waits, (gated, ungated)) in (1..).zip(gated.iter().zip(&ungated)) {
        let moved = |at: u64| at + 2 * waits * STEP_US;
        let read = (gated.begin_us, gated.command_us, gated.end_us);
        let stated = (
            moved(ungated.begin_us),
            ungated.command_us.map(moved),
            ungated.end_us.map(moved),
        );
        assert_eq!(read, stated, "{}", gated.name);
    }
}

/// The saturation-to-restart interval includes both the clean stop and any restart gate wait.
fn stop_us(ran: &Ran) -> u64 {
    let (_, _, phases) = form(ran.samples.text());
    let phase = |name: &str| phases.iter().find(|phase| phase.name == name).unwrap();
    let (saturation, restart) = (phase("saturation"), phase("restart"));
    let between = restart.begin_us - saturation.end_us.unwrap();
    between - ran.restart_wait_us.unwrap_or(0)
}

#[test]
fn a_gated_run_records_the_restart_gate_s_wait_apart_from_the_clean_stop() {
    let plan = plan();
    let (ungated, _) = run_with(&plan, TAPE, &Scratch::new(), STEP_US);
    assert_eq!((&ungated.cut, ungated.restart_wait_us), (&None, None));
    let lines = PHASES.map(|word| format!("{word}\n")).concat();
    let ahead = released_ahead(&plan, &lines);
    let two = Some(2 * STEP_US);
    assert_eq!((&ahead.cut, ahead.restart_wait_us), (&None, two));
    let hold = |word: &str| match word {
        "restart" => Release::Read,
        _ => Release::Now,
    };
    let (held, _, heard) = gated_run(&plan, hold);
    assert_eq!(held.cut, None);
    assert_eq!(heard, PHASES.map(|word| format!("{word}\n")));
    let waited = held.restart_wait_us.unwrap();
    assert!(waited > 2 * STEP_US, "{waited}");
    let stop = stop_us(&ungated);
    assert_eq!((stop_us(&ahead), stop_us(&held)), (stop, stop));
}

#[test]
fn a_gated_run_never_released_at_steady_is_cut_with_limit_inside_the_wait_and_stops_its_tenure() {
    let (ungated, _) = run_with(&plan(), TAPE, &Scratch::new(), STEP_US);
    let (_, _, phases) = form(ungated.samples.text());
    let plan = Plan {
        limit_us: phases[0].end_us.unwrap() + 40 * STEP_US,
        ..plan()
    };
    let ran = released_ahead(&plan, "load\n");
    assert_eq!(ran.cut.map(|cut| cut.what), Some("limit".to_owned()));
    let (_, _, phases) = form(ran.samples.text());
    assert_eq!(names(&phases), ["load"]);
    assert!(ran.samples.whole());
}

#[test]
fn a_gated_run_never_released_at_load_is_cut_with_limit_inside_the_wait_and_makes_no_open() {
    let (ungated, _) = run_with(&plan(), TAPE, &Scratch::new(), STEP_US);
    let (_, _, phases) = form(ungated.samples.text());
    assert_eq!(ungated.opens.len(), 3);
    let plan = Plan {
        limit_us: phases[0].begin_us + 40 * STEP_US,
        ..plan()
    };
    let ran = released_ahead(&plan, "");
    assert_eq!(ran.cut.map(|cut| cut.what), Some("limit".to_owned()));
    assert_eq!(ran.opens.len(), 0);
    let (_, _, phases) = form(ran.samples.text());
    assert_eq!(names(&phases), [""; 0]);
}

#[test]
fn a_gated_run_whose_go_closes_at_saturation_is_cut_with_step_and_stops_its_tenure() {
    let plan = plan();
    let close = |word: &str| match word {
        "saturation" => Release::Closed,
        _ => Release::Now,
    };
    let (ran, _, heard) = gated_run(&plan, close);
    assert_eq!(ran.cut.map(|cut| cut.what), Some("step".to_owned()));
    assert_eq!(heard, ["load\n", "steady\n", "saturation\n"]);
    let (_, _, phases) = form(ran.samples.text());
    assert_eq!(names(&phases), ["load", "steady"]);
    assert!(ran.samples.whole());
}

#[test]
fn an_ungated_run_steps_its_rig_at_no_reading_between_a_phase_s_end_and_the_next_phase_s_begin() {
    let (plan, scratch, tape) = (plan(), Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    let ran = gated(&mut rig, scratch.path(), &plan, &tape, walled(&now), None);
    assert_eq!(ran.cut, None);
    let (_, _, phases) = form(ran.samples.text());
    let [load, steady, saturation, ..] = phases.as_slice() else {
        panic!("{}", ran.samples.text());
    };
    for (before, after) in [(load, steady), (steady, saturation)] {
        let (from_us, to_us) = (before.end_us.unwrap(), after.begin_us);
        let between = |(at, _): &&(u64, usize)| from_us <= *at && *at < to_us;
        let stepped: Vec<_> = rig.stepped.iter().filter(between).collect();
        assert!(stepped.is_empty(), "{} {stepped:?}", after.name);
    }
    let within = |(at, _): &(u64, usize)| load.begin_us < *at && *at < load.end_us.unwrap();
    assert!(rig.stepped.iter().any(within));
}

/// Each build form pins a separate SHA-256 digest for its ungated run's samples.
#[test]
fn an_ungated_run_writes_the_bytes_its_build_form_seals() {
    let (ran, _) = ran(&plan(), &Scratch::new());
    let digest = super::tools::sha256_of(ran.samples.text().as_bytes());
    let sealed = Cell::new("77426a90c28b93799ad031eb43aedfdd2bd0b601d92db7bc00b67311c64a5f6f");
    super::binding::head_form! {
        sealed.set("642921774054f5ae535bcadfb15e04d3368cad7419cae40a3fa4c888f41ce5f7");
    }
    assert_eq!(digest, sealed.get());
}

/// `UNGATED_AHEAD` pairs the line count through the restart's opening line with the start form's SHA-256 of those newline-terminated samples.
const UNGATED_AHEAD: (usize, &str) = (
    82,
    "3278492e6c04f59615158710d7c0315c447cf9b692847d1b2fc4f11ab205c45e",
);

/// `UNGATED_BEHIND` covers the lines after the restart's opening line and masks phase timestamps as `N`. Sample rows retain the operation, key, byte count, and outcome. Samples in the restart phase append the intended time relative to `command_us`.
const UNGATED_BEHIND: &str = r#"get 4 1048576 miss 0
fill 4 1048576 acked 0
get 8 1048576 miss 333333
fill 8 1048576 acked 333333
get 0 1048576 miss 666666
fill 0 1048576 acked 666666
get 0 1048576 hit 1000000
get 4 1048576 hit 1333333
get 9 1048576 miss 1666666
fill 9 1048576 acked 1666666
get 4 1048576 hit 2000000
get 5 1048576 miss 2333333
fill 5 1048576 acked 2333333
get 1 1048576 miss 2666666
fill 1 1048576 acked 2666666
{"phase":"restart","end_us":N}
{"phase":"refill","begin_us":N,"command_us":N}
fill 0 1048576 acked
fill 1 1048576 acked
fill 2 1048576 acked
fill 3 1048576 acked
fill 4 1048576 acked
fill 5 1048576 acked
fill 6 1048576 acked
fill 7 1048576 acked
{"phase":"refill","end_us":N}"#;

/// The test masks phase timestamps after the restart's opening line and checks each restart sample's intended time relative to `command_us`. Each build form pins a separate SHA-256 digest for the lines through the restart's opening line.
#[test]
fn an_ungated_run_keeps_its_rows_and_the_restart_s_intended_instants() {
    let (ran, _) = ran(&plan(), &Scratch::new());
    let text = ran.samples.text();
    let feeds = text.match_indices('\n').map(|(at, _)| at + 1);
    let (ahead, behind) = text.split_at(feeds.take(UNGATED_AHEAD.0).last().unwrap());
    assert_eq!(ahead.matches('\n').count(), UNGATED_AHEAD.0);
    let sealed = Cell::new(UNGATED_AHEAD.1);
    super::binding::head_form! {
        sealed.set("e2e3ed6cbdbe96d9a6658c30b6dd4cd7fafd623d7185b8d839253d5e81abfec9");
    }
    assert_eq!(super::tools::sha256_of(ahead.as_bytes()), sealed.get());
    let opening: Value = serde_json::from_str(ahead.lines().last().unwrap()).unwrap();
    assert_eq!(opening["phase"], "restart");
    let command_us = opening["command_us"].as_u64().unwrap();
    let mut restart = true;
    let projected = behind.lines().map(|line| {
        let Value::Array(row) = serde_json::from_str(line).unwrap() else {
            restart = false;
            return numbered(line);
        };
        let (op, outcome) = (row[3].as_str().unwrap(), row[6].as_str().unwrap());
        let words = format!("{op} {} {} {outcome}", row[4], row[5]);
        match restart {
            true => format!("{words} {}", row[0].as_u64().unwrap() - command_us),
            false => words,
        }
    });
    assert_eq!(projected.collect::<Vec<_>>().join("\n"), UNGATED_BEHIND);
}

#[test]
fn the_restart_s_gate_cuts_a_turn_with_an_unknown_deadline_and_takes_no_reading() {
    let turn = |command: Option<Result<u64, Cut>>, warm_s: Option<u64>, limit_us: u64, at: u64| {
        let mut readings = 0;
        let mut clock = || {
            readings += 1;
            Some(at)
        };
        let turn = gate_turn(&mut clock, limit_us, command, warm_s);
        (turn, readings)
    };
    let cut = |what: &str| Turn::Cut(Cut::new(what));
    let (span_s, span_us) = (Some(3), 3 * SECOND_US);
    let unlimited = u64::MAX;
    let unobserved = turn(None, span_s, unlimited, 0);
    assert_eq!(unobserved, (cut("open: no attach reading"), 0));
    let failed = turn(Some(Err(Cut::new("clock"))), span_s, unlimited, 0);
    assert_eq!(failed, (cut("clock"), 0));
    let fitting = u64::MAX - span_us;
    let past = turn(Some(Ok(fitting + 1)), span_s, unlimited, 0);
    assert_eq!(past, (cut("a span past the clock"), 0));
    let fits = turn(Some(Ok(fitting)), span_s, unlimited, u64::MAX - 1);
    assert_eq!(fits, (Turn::Taken, 1));
    let unspanned = turn(None, None, unlimited, 0);
    assert_eq!(unspanned, (Turn::Patience, 0));

    let command = Some(Ok(FIRST_US));
    let until_us = FIRST_US + span_us;
    let under = turn(command.clone(), span_s, unlimited, until_us - 1);
    assert_eq!(under, (Turn::Taken, 1));
    let over = turn(command.clone(), span_s, unlimited, until_us);
    assert_eq!(over, (Turn::Over, 1));
    let limited = turn(command.clone(), span_s, until_us, until_us);
    assert_eq!(limited, (cut("limit"), 1));

    let mut calls = 0;
    let mut missing_once = || {
        calls += 1;
        (calls > 1).then_some(until_us - 1)
    };
    let missed = gate_turn(&mut missing_once, unlimited, command, span_s);
    assert_eq!((missed, calls), (cut("clock"), 1));
}

fn drained_plan() -> (Plan, String) {
    let text = r#"{"read_ops":2,"read_commands":8,"read_ahead":1,"buffer_bytes":16384,"table_depth":12,"metadata_commands":1}"#;
    let mut plan = planned(20_000);
    plan.shape.record = Some(super::shape::Record::parse(text.as_bytes()).unwrap());
    let (ahead, _) = WARM_TAPE.split_once("{\"section\":\"saturation\"").unwrap();
    let rows = "[null,\"get\",5,1,1]\n".repeat(8);
    let tape = format!("{ahead}{{\"section\":\"saturation\",\"rows\":8}}\n{rows}");
    (plan, tape)
}

/// The baseline run supplies the saturation start time for the second run's [`Exchange`]. The second run reports the first saturation get from the draining state: a hit when `lends` is true, an error when `lends` is false.
pub(crate) fn drained_in_saturation(scratch: &Scratch, lends: bool) -> (Watch, Watch) {
    let (plan, tape) = drained_plan();
    assert_eq!(plan.shape.values().table_depth, 12, "the planned depth");
    let whole = watched(&plan, &tape, scratch, Faults::default());
    assert_eq!(whole.ran.cut, None, "the baseline run");
    let (_, _, phases) = form(whole.ran.samples.text());
    assert_eq!(names(&phases), PHASES, "the baseline run's phases");
    let planted = Faults {
        exchange: Some((phases[2].begin_us, lends)),
        ..Faults::default()
    };
    let other = Scratch::new();
    let watch = watched(&plan, &tape, &other, planted);
    for (run, attached) in [("baseline", &whole), ("planted", &watch)] {
        let depths = &attached.depths;
        let twelve = !depths.is_empty() && depths.iter().all(|&depth| depth == 12);
        assert!(twelve, "the {run} run's attached table depths: {depths:?}");
    }
    (whole, watch)
}

fn counts(ran: &Ran) -> Vec<(&'static str, u64, u64)> {
    let of = |&phase: &&'static str| {
        let drained = ran.drained_in(phase);
        (phase, drained.hit, drained.other)
    };
    PHASES.iter().map(of).collect()
}

/// Tests expect these counts when the draining state reports the first saturation `get` as a hit.
const ONE_DRAINED_HIT: [(&str, u64, u64); 5] = [
    ("load", 0, 0),
    ("steady", 0, 0),
    ("saturation", 1, 0),
    ("restart", 0, 0),
    ("refill", 0, 0),
];

const DRAINED_CUT: &str = "saturation: 1 of its hits reported from the draining state";

/// Gated and ungated runs share the same cut contract: when the draining state reports the first saturation `get` as a hit, sampling ends with saturation closed.
fn cut_at_its_drained_hit(ran: &Ran) -> Vec<Phase> {
    assert_eq!(counts(ran), ONE_DRAINED_HIT);
    assert_eq!(cut_of(ran), Some(DRAINED_CUT));
    let (_, _, phases) = form(ran.samples.text());
    assert_eq!(names(&phases), ["load", "steady", "saturation"]);
    assert!(ran.samples.whole(), "the saturation is closed");
    let first = (phases[2].rows.iter())
        .min_by_key(|row| row.start_us)
        .unwrap();
    assert_eq!((first.op.as_str(), first.outcome.as_str()), ("get", "hit"));
    phases
}

#[test]
fn a_hit_reported_from_the_draining_state_is_counted_in_its_phase_and_cuts_the_run_behind_it() {
    let (whole, watch) = drained_in_saturation(&Scratch::new(), true);
    assert_eq!(whole.ran.cut, None);
    let entries: Vec<&str> = whole.ran.drained.iter().map(|&(phase, _)| phase).collect();
    assert_eq!(entries, PHASES);
    assert_eq!(counts(&whole.ran), PHASES.map(|phase| (phase, 0, 0)));

    let phases = cut_at_its_drained_hit(&watch.ran);
    let saturation = &phases[2];
    let cutoff = saturation.begin_us + SECOND_US;
    assert!(saturation.end_us.is_some_and(|end_us| end_us >= cutoff));
    let first = (saturation.rows.iter())
        .min_by_key(|row| row.start_us)
        .unwrap();
    let overtaken = (saturation.rows.iter())
        .filter(|row| row.start_us > first.start_us && row.end_us < first.end_us)
        .count();
    assert!(overtaken >= 4, "{overtaken} rows end ahead of {first:?}");
    assert_eq!(saturation.of("get", "error").len(), 1);
    assert_eq!(watch.starts, watch.stops);
    assert!(!watch.attached);
}

#[test]
fn a_get_in_error_reported_from_the_draining_state_is_counted_in_its_phase_and_cuts_nothing() {
    let (_, watch) = drained_in_saturation(&Scratch::new(), false);
    let read = [
        ("load", 0, 0),
        ("steady", 0, 0),
        ("saturation", 0, 1),
        ("restart", 0, 0),
        ("refill", 0, 0),
    ];
    assert_eq!(counts(&watch.ran), read);
    assert_eq!(watch.ran.cut, None);
    let (_, _, phases) = form(watch.ran.samples.text());
    assert_eq!(names(&phases), PHASES);
    let saturation = &phases[2];
    let errors = saturation.of("get", "error");
    let [error] = errors.as_slice() else {
        panic!("{errors:?}");
    };
    let first = (saturation.rows.iter())
        .min_by_key(|row| row.start_us)
        .unwrap();
    assert_eq!(*error, first);
    let overtaken = (saturation.rows.iter())
        .filter(|row| row.start_us > first.start_us && row.end_us < first.end_us)
        .count();
    assert!(overtaken >= 4, "{overtaken} rows end ahead of {first:?}");
    assert_eq!(watch.starts, watch.stops);
}

#[test]
fn a_gated_run_whose_saturation_reports_a_hit_from_the_draining_state_closes_it_with_its_compared_bytes_and_writes_no_later_word()
 {
    let (plan, tape) = drained_plan();
    let lines = PHASES.map(|word| format!("{word}\n")).concat();
    let (whole, written) = released_over(&plan, &tape, &lines, None);
    assert_eq!((cut_of(&whole), written.as_str()), (None, lines.as_str()));
    assert_eq!(counts(&whole), PHASES.map(|phase| (phase, 0, 0)));
    let (_, _, phases) = form(whole.samples.text());
    let (ran, written) = released_over(&plan, &tape, &lines, Some(phases[2].begin_us));

    let phases = cut_at_its_drained_hit(&ran);
    let saturation = &phases[2];
    let end_us = saturation.end_us.expect("the saturation's closing line");
    let closing = format!("{{\"phase\":\"saturation\",\"end_us\":{end_us}}}\n");
    assert!(ran.samples.text().ends_with(&closing));
    let hits = saturation.of("get", "hit");
    assert!(hits.len() > 1, "{} hits", hits.len());
    let staged = plan.shape.classes[1].staged() as u64;
    let span = ran.samples.spanned("saturation").unwrap();
    assert_eq!(span.compared_bytes, Some(hits.len() as u64 * staged));
    assert_eq!(
        span.hit_bytes,
        hits.iter().map(|row| row.bytes).sum::<u64>()
    );
    assert!(span.compared_bytes > Some(span.hit_bytes));

    let state = Scratch::new();
    let inputs = super::measure_tests::inputs(state.path());
    let unstarted =
        || -> Result<Vec<String>, super::record::Unjudged> { panic!("the judge started") };
    let end = super::record::ended(
        (&inputs, "made"),
        Ok(&ran),
        super::measure_tests::released(),
        unstarted,
        super::measure_tests::provenance(),
    );
    let counted = &end.record["gets_reported_from_draining"];
    for (phase, hit, other) in ONE_DRAINED_HIT {
        let pair = (&counted[phase]["hit"], &counted[phase]["other"]);
        assert_eq!(pair, (&hit.into(), &other.into()), "{phase}");
    }
    assert_eq!((end.exit, &end.record["cut"]), (1, &DRAINED_CUT.into()));

    assert_eq!(written, "load\nsteady\nsaturation\n");
    assert_eq!(ran.opens.len(), 1);
}

#[test]
fn a_loop_s_processor_time_is_the_rise_between_its_two_readings_or_none() {
    use super::phases::spent;
    assert_eq!(
        spent([Some(5), Some(7)], [Some(9), Some(7)]),
        [Some(4), Some(0)]
    );
    assert_eq!(spent([None, Some(7)], [Some(9), None]), [None, None]);
    assert_eq!(spent([Some(9), Some(8)], [Some(5), Some(7)]), [None, None]);
}

fn run_taking(plan: &Plan, pool: Option<&Pool>, end: End, step_us: u64) -> Ran {
    let (scratch, tape) = (Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    let clock = || {
        now.set(now.get() + step_us);
        Some(now.get())
    };
    let taken = (pool, end, None);
    let ran = gated_pooled(&mut rig, scratch.path(), plan, &tape, clock, None, taken);
    assert_eq!(rig.starts, rig.sim.stops, "every driver started is stopped");
    if ran.cut.is_none() {
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        let (kept, short) = (owner.is_some(), end == End::Saturation);
        assert_eq!(
            kept, short,
            "a short run keeps its clean stop's owner file and a full run's second zeroing removes it"
        );
    }
    ran
}

fn closed(ran: &Ran) -> Vec<&'static str> {
    ran.busy.iter().map(|(phase, _)| *phase).collect()
}

#[test]
fn a_run_under_the_edges_compare_writes_the_whole_compare_s_rows_and_times_the_bytes_it_read() {
    let plan = plan();
    let tape = Tape::parse(TAPE).unwrap();
    let (whole, _) = ran(&plan, &Scratch::new());
    let longest = plan.shape.largest().unwrap();
    let pool = Pool::drawn(tape.header().seed, longest, super::ops::BLOCKS * 1024).unwrap();
    let edges = run_taking(&plan, Some(&pool), End::Refill, STEP_US);
    assert_eq!((cut_of(&whole), cut_of(&edges)), (None, None));
    assert_eq!(edges.samples.text(), whole.samples.text());
    assert_eq!(closed(&edges), PHASES);
    let (drawn, pooled) = (
        whole.samples.spanned("saturation").unwrap(),
        edges.samples.spanned("saturation").unwrap(),
    );
    assert_eq!(pooled.hit_bytes, drawn.hit_bytes);
    let hits = pooled.hit_bytes / plan.shape.classes[1].body as u64;
    let (read, all) = (
        pooled.compared_bytes.unwrap(),
        drawn.compared_bytes.unwrap(),
    );
    assert_eq!(all, hits * longest as u64);
    let wholes = (read - hits * 128) / (longest as u64 - 128);
    assert_eq!(read, hits * 128 + wholes * (longest as u64 - 128));
    assert!(
        hits > 0 && read < pooled.hit_bytes && wholes < hits,
        "{read} {hits}"
    );
    assert_eq!(
        whole.samples.compare_ns(),
        None,
        "the whole compare is timed behind the run"
    );
    let compare_ns = edges
        .samples
        .compare_ns()
        .expect("each reading of the saturation");
    assert!(compare_ns > 0, "the saturation's loop timed its compares");
    let span_us = pooled.end_us - pooled.begin_us;
    let pattern_us = (u128::from(compare_ns) * 67_108_864)
        .div_ceil(u128::from(read))
        .div_ceil(1_000)
        .max(1) as u64;
    let share =
        u128::from(read) * u128::from(pattern_us) * 1_000_000 / (67_108_864 * u128::from(span_us));
    let stated = serde_json::json!({
        "pattern_bytes": 67_108_864,
        "pattern_us": pattern_us,
        "hit_bytes": pooled.hit_bytes,
        "compared_bytes": read,
        "span_us": span_us,
        "share_ppm": share as u64,
    });
    assert_eq!(generator_timed(&edges.samples), stated);
    assert!(generator_timed(&whole.samples).is_null());
    assert!(generator_timed(&Samples::bounded(0)).is_null());
    let other = Pool::drawn(tape.header().seed ^ 1, longest, super::ops::BLOCKS * 1024).unwrap();
    let again = run_taking(&plan, Some(&other), End::Refill, STEP_US);
    assert_eq!(cut_of(&again), None);
    assert_eq!(again.samples.text(), whole.samples.text());
}

#[test]
fn the_generator_of_the_edges_compare_states_the_time_of_67108864_bytes_at_the_counted_rate() {
    use super::ops::Compared;
    let header = Tape::parse(TAPE).unwrap().header().clone();
    let spanned = |compared: Compared| {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.header(&header, "r").unwrap();
        samples.begin("saturation", 1_000, None).unwrap();
        samples.end_counted(2_001_000, compared).unwrap();
        samples
    };
    let timed = |bytes: u64, ns: Option<u64>| generator_timed(&spanned(Compared { bytes, ns }));
    let mut steady = Samples::bounded(FILE_LIMIT);
    steady.header(&header, "r").unwrap();
    steady.begin("steady", 1_000, None).unwrap();
    let counted = Compared {
        bytes: 1,
        ns: Some(1),
    };
    let outside = steady.end_counted(2_000, counted).unwrap_err();
    assert_eq!(
        outside.what,
        "samples: a counted close outside the saturation"
    );
    assert_eq!(steady.compare_ns(), None);
    let mut unopened = Samples::bounded(FILE_LIMIT);
    unopened.header(&header, "r").unwrap();
    let outside = unopened.end_counted(2_000, counted).unwrap_err();
    assert_eq!(
        outside.what,
        "samples: a counted close outside the saturation"
    );
    let figures = timed(1 << 20, Some(500_000));
    let stated = serde_json::json!({
        "pattern_bytes": 67_108_864,
        "pattern_us": 32_000,
        "hit_bytes": 0,
        "compared_bytes": 1 << 20,
        "span_us": 2_000_000,
        "share_ppm": 250,
    });
    assert_eq!(figures, stated);
    assert_eq!(timed(1 << 20, Some(500_001))["pattern_us"], 32_001);
    assert_eq!(timed(1 << 20, Some(0))["pattern_us"], 1);
    let idle = timed(0, Some(0));
    assert_eq!(
        (&idle["pattern_us"], &idle["share_ppm"]),
        (&1.into(), &0.into())
    );
    assert!(timed(1 << 20, None).is_null(), "a reading that failed");
    assert!(timed(1, Some(u64::MAX)).is_null(), "a time past 64 bits");
}

#[test]
fn a_run_that_ends_behind_its_saturation_closes_three_phases_behind_a_clean_stop_and_opens_once() {
    let plan = plan();
    let (whole, _) = ran(&plan, &Scratch::new());
    let short = run_taking(&plan, None, End::Saturation, STEP_US);
    assert_eq!(cut_of(&short), None);
    assert!(short.samples.whole());
    assert_eq!(closed(&short), ["load", "steady", "saturation"]);
    assert_eq!(closed(&whole), PHASES);
    assert_eq!((short.opens.len(), whole.opens.len()), (1, 3));
    let text = whole.samples.text();
    let cut = text.find("{\"phase\":\"restart\"").unwrap();
    assert_eq!(short.samples.text(), &text[..cut]);
    assert!(short.samples.spanned("saturation").is_some());
    assert_eq!(short.samples.spanned("restart"), None);
    let phases: Vec<_> = (short.drained.iter().map(|(phase, _)| *phase)).collect();
    assert_eq!(phases, ["load", "steady", "saturation"]);
}

#[test]
fn a_slow_cache_whose_full_run_is_cut_as_replay_behind_leaves_a_run_that_ends_behind_its_saturation_whole()
 {
    let plan = plan();
    let steps = [SLOW_US, 20_000, 40_000, 80_000, 160_000];
    let behind = |step_us: &u64| {
        let full = run_taking(&plan, None, End::Refill, *step_us);
        cut_of(&full).is_some_and(|cut| cut.starts_with("replay-behind: restart"))
    };
    let slow = steps.into_iter().find(behind);
    let step_us = slow.expect("a step at which the restart's replay falls behind");
    let fast = run_taking(&plan, None, End::Refill, STEP_US);
    assert_eq!(cut_of(&fast), None, "the same run at the cases' step");
    let short = run_taking(&plan, None, End::Saturation, step_us);
    assert_eq!(cut_of(&short), None, "at a step of {step_us} us");
    assert!(short.samples.whole());
    assert_eq!(closed(&short), ["load", "steady", "saturation"]);
}

#[test]
fn a_gated_run_that_ends_behind_its_saturation_asks_three_words_and_ends_its_gate() {
    let plan = plan();
    let (scratch, tape) = (Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Watched::new(&arena, &plan.shape, &now);
    let steps = rig.steps.clone();
    let readings = AtomicUsize::new(0);
    let (ends, mut step) = gate();
    let (ran, heard) = std::thread::scope(|scope| {
        let heard = scope.spawn(|| starter(ends, (&steps, &readings), |_| Release::Now));
        let taken = (None, End::Saturation, None);
        let (dir, clock) = (scratch.path(), walled(&now));
        let ran = gated_pooled(&mut rig, dir, &plan, &tape, clock, Some(&mut step), taken);
        drop(step);
        (ran, heard.join().unwrap())
    });
    assert_eq!(rig.starts, rig.sim.stops, "every driver started is stopped");
    assert_eq!(cut_of(&ran), None);
    assert_eq!(heard, ["load\n", "steady\n", "saturation\n"]);
    assert_eq!(closed(&ran), ["load", "steady", "saturation"]);
    assert_eq!(ran.restart_wait_us, None);
}

pub(crate) fn short() -> Ran {
    run_taking(&plan(), None, End::Saturation, STEP_US)
}

#[test]
fn a_paced_phase_of_fills_holds_32_fills_in_flight_above_8_gets_and_a_hit_starts_beside_them() {
    use super::measure::{Asked, apart};
    use super::timed::{FILLS, GETS};
    const MISSES: u64 = 48;
    const ROWS: u64 = 1_000;
    let record = r#"{"read_ops":16,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let mut plan = plan();
    plan.shape.bytes = 128 * 1024 * 1024;
    (plan.rate, plan.steady_s, plan.restart_span_s) = (ROWS, 1, 1);
    (plan.shape.keys, plan.shape.concurrency) = (8 + MISSES + 1, 8);
    plan.shape.record = Some(super::shape::Record::parse(record.as_bytes()).unwrap());
    let asked = (Some(Asked::Count(8)), Some(Asked::Count(32)));
    apart(&mut plan, asked, "characterization", (None, None)).unwrap();
    assert_eq!((plan.shape.values().gets, plan.fills), (Some(8), Some(32)));
    let (_, storage, index) = plan.storing().plan(false).unwrap();
    assert_eq!(
        index.fills().iter().sum::<usize>(),
        32,
        "a fill record a fill"
    );
    assert_eq!(
        (storage.lease_limit(), 8 + 2 * 32),
        (80, 72),
        "8 gets hold a lease credit each and 32 fills two each, within twice the larger count and 16"
    );

    let (head, _) = TAPE.split_once("{\"section\":\"load\"").unwrap();
    let load: String = (0..8)
        .map(|key| format!("[null,\"fill\",{key},0,1]\n"))
        .collect();
    let open: String = (0..ROWS)
        .map(|at| {
            let (key, class) = match at < MISSES {
                true => (8 + at, 1),
                false => (at % 8, 0),
            };
            format!("[{},\"get\",{key},{class},1]\n", at * 1_000_000 / ROWS)
        })
        .collect();
    let gets: String = (0..8)
        .map(|key| format!("[null,\"get\",{key},0,1]\n"))
        .collect();
    let tape = format!(
        "{head}{{\"section\":\"load\",\"rows\":8}}\n{load}{{\"section\":\"open\",\"rows\":{ROWS},\"rate\":{ROWS}}}\n{open}{{\"section\":\"saturation\",\"rows\":8}}\n{gets}"
    );
    let run = |plan: &Plan| {
        let (scratch, tape) = (Scratch::new(), Tape::parse(&tape).unwrap());
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &plan.shape);
        let now = Cell::new(FIRST_US);
        let clock = || {
            now.set(now.get() + STEP_US);
            Some(now.get())
        };
        let taken = (None, End::Saturation, None);
        gated_pooled(&mut rig, scratch.path(), plan, &tape, clock, None, taken)
    };
    let flying = |rows: &[&Row]| {
        let beside = |row: &&Row| {
            let live =
                |other: &&&Row| other.start_us <= row.start_us && row.start_us < other.end_us;
            rows.iter().filter(live).count()
        };
        rows.iter().map(beside).max().unwrap_or(0)
    };

    let ran = run(&plan);
    assert_eq!(ran.cut, None);
    let (_, _, phases) = form(ran.samples.text());
    let steady = &phases[1];
    let fills = steady.of("fill", "acked");
    assert_eq!(fills.len() as u64, MISSES, "each miss is filled");
    assert_eq!(
        flying(&fills),
        32,
        "the fills reach their bound and pass it at no instant"
    );
    let hits = steady.of("get", "hit");
    assert_eq!(hits.len() as u64, ROWS - MISSES);
    let late = |row: &&Row| row.start_us - row.intended_us;
    let (first, last) = (fills[0].end_us, fills[fills.len() - 1].start_us);
    let beside: Vec<&Row> = (hits.iter().copied())
        .filter(|hit| first < hit.intended_us && hit.intended_us < last)
        .collect();
    assert!(
        beside.len() >= 100,
        "{} hits fall due while fills wait",
        beside.len()
    );
    let latest = beside.iter().map(late).max().unwrap();
    assert!(
        latest <= 8 * STEP_US,
        "a hit starts at its instant beside a full set of fills: {latest}"
    );
    let places = ran.busy_in("steady").unwrap().turns.apart.unwrap();
    assert_eq!(
        (places[FILLS].most, places[GETS].waited),
        (32, 0),
        "{places:?}"
    );
    assert!(
        places[GETS].most <= 8 && places[FILLS].waited >= MISSES - 32,
        "{places:?}"
    );
    let longest = fills.iter().map(late).max().unwrap();
    let stated = places[FILLS].wait_p99_us.unwrap();
    assert!(
        40 * STEP_US < stated && stated <= longest + longest / 8,
        "a fill's latency holds its wait for a place: {stated} beside {longest}"
    );
    for phase in ["load", "saturation"] {
        let places = ran.busy_in(phase).unwrap().turns.apart.unwrap();
        let most = (places[GETS].most, places[FILLS].most);
        let bounded = match phase {
            "load" => most.0 == 0 && (1..=32).contains(&most.1),
            _ => (1..=8).contains(&most.0) && most.1 == 0,
        };
        assert!(bounded, "{phase}: {most:?}");
    }

    let mut one = Plan {
        fills: None,
        ..plan.clone()
    };
    one.shape.record = Some(super::shape::Record::parse(record.as_bytes()).unwrap());
    let ran = run(&one);
    assert_eq!(ran.cut, None);
    let (_, _, phases) = form(ran.samples.text());
    let fills = phases[1].of("fill", "acked");
    assert_eq!(fills.len() as u64, MISSES);
    assert!(
        flying(&fills) <= 8,
        "under one count the fills share the 8 places"
    );
    assert_eq!(ran.busy_in("steady").unwrap().turns.apart, None);
}
