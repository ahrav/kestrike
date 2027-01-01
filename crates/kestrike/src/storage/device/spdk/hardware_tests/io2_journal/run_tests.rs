//! The measured run of a journal tenure over the cell's simulated rig: the load and both spans with their samples and counts, the raised miss keys, and what stands a line down.
//!
//! The cases' schedule is synthetic: the run's clock is the cases' own and gains one step at each reading, so a span's length and a pass's pace are counts of readings and no time of the machine. Three things are read from the machine all the same. A stretch's processor time is the serving thread's own. Each wait of the tenure reads the machine's clock at its start and at each of its turns, whatever the rig's patience: that time ends a wait only on a rig whose patience is a time, and the simulated rig's counts polls, so no case's outcome rests on it. And the time of the tenure's opening, which the run keeps beside the opening's polls, is that clock's.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::cell::binding::Records;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Cut, Refused, Shape};
use super::super::cell::phases::Plan;
use super::super::cell::samples::{FILE_LIMIT, Samples};
use super::super::cell::shape::Planner;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tape::Tape;
use super::super::io2::pass::{Flight, GAP_S, pace_us};
use super::super::io2::tenure::{Counted, SHARE_PERCENT, Spanned, Stretch};
use super::layout::FIRST_NS;
use super::run::{Arm, Closed, Measured, Stand, measured};
use super::tenure::Logged;
use super::tenure_tests::Dir;
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{BufferArena, DeviceStatus, ReadEvent, ServingAuthority, Storage};

const TAPE: &str = include_str!("../../../../../../../kestrike-tools/tests/measure/tape.jsonl");
const FIRST_US: u64 = 5_000_000;
const STEP_US: u64 = 250;

/// The plan of the golden tape: eight objects of the large class, three gets a second for two seconds, whose six steady rows miss the keys 8 and 9.
fn plan() -> Plan {
    let sized = |metadata, body| Class { metadata, body };
    let shape = Shape {
        bytes: 64 << 20,
        keys: 8 + 9,
        classes: vec![sized(64, 4096), sized(256, 1 << 20)],
        concurrency: 2,
        record: None,
        cpus: None,
    };
    let seconds = [2, 1, 3, 60];
    super::tenure_form::plan(shape, "made-run-1", (8, 3), seconds, (u64::MAX, FILE_LIMIT))
}

/// The simulated rig is its own stand: both stretches run over it, and it makes the session at the open that takes it.
impl<'a> Stand<'a> for Sim<'a> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    fn over(&mut self, arm: &mut Arm<'_>, stretch: Stretch) -> Result<(), Cut> {
        arm.stretch(self, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        Ok(())
    }
}

/// A simulated rig that runs `hook` on the open volume's storage and on its device ahead of each of its steps from `at_us` on the case's clock through `window_us` behind it; a window of 0 runs it once. It is its own stand.
struct Hooked<'a, 'h> {
    sim: Sim<'a>,
    now: &'h Cell<u64>,
    at_us: u64,
    window_us: u64,
    hook: Option<fn(&Storage<TestPlatform>, &SimControl)>,
}

impl<'a> Rig<'a> for Hooked<'a, '_> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let behind = self.now.get().checked_sub(self.at_us);
        if let Some((behind, hook)) = behind.zip(self.hook)
            && let Some(control) = self.sim.control()
        {
            hook(volume.storage(), control);
            if behind >= self.window_us {
                self.hook = None;
            }
        }
        self.sim.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

impl<'a> CellRig<'a> for Hooked<'a, '_> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.sim.arena()
    }

    fn serial(&self) -> &str {
        self.sim.serial()
    }

    fn cap(&self) -> u64 {
        self.sim.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.sim.scope()
    }

    fn planner(&self) -> Planner {
        self.sim.planner()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.sim.authority()
    }

    fn records(&mut self) -> Option<&mut Records> {
        self.sim.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.sim.try_attach(storage, authority)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.sim.driver()
    }

    fn device_dir(&self) -> Result<super::tenure_form::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

impl<'a> Stand<'a> for Hooked<'a, '_> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    fn over(&mut self, arm: &mut Arm<'_>, stretch: Stretch) -> Result<(), Cut> {
        arm.stretch(self, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        Ok(())
    }
}

/// A stand over a simulated rig that records each call of the run, admits `held` for whatever directory it is given, and draws the open's session or refuses the draw.
struct Stood<'a> {
    sim: Sim<'a>,
    calls: RefCell<Vec<&'static str>>,
    held: PathBuf,
    refuses: bool,
}

impl<'a> Stand<'a> for Stood<'a> {
    fn admits(&self, _: &Path) -> Result<PathBuf, Cut> {
        self.calls.borrow_mut().push("admits");
        Ok(self.held.clone())
    }

    fn over(&mut self, arm: &mut Arm<'_>, stretch: Stretch) -> Result<(), Cut> {
        self.calls.get_mut().push(match stretch {
            Stretch::Zero => "zero",
            Stretch::Serve => "serve",
        });
        arm.stretch(&mut self.sim, stretch)
    }

    fn draw(&mut self) -> Result<(), Cut> {
        self.calls.get_mut().push("draw");
        if self.refuses {
            return Err(Cut::new("draw refused"));
        }
        self.sim.drawn = None;
        let session = self.sim.authority();
        self.sim.drawn = Some(VecDeque::from([session]));
        Ok(())
    }
}

/// Runs the journal tenure of `plan` and `tape` over `stand` in the state directory `dir`, on a clock that gains [`STEP_US`] at each reading behind `now`.
fn clocked_in<'a, S: Stand<'a>>(
    stand: &mut S,
    dir: &Path,
    (plan, tape): (&Plan, &str),
    now: &Cell<u64>,
) -> Measured {
    let tape = Tape::parse(tape).unwrap();
    measured(stand, dir, plan, &tape, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    })
}

/// [`clocked_in`] a state directory of the call's own.
fn clocked<'a, S: Stand<'a>>(stand: &mut S, plan: &Plan, tape: &str, now: &Cell<u64>) -> Measured {
    clocked_in(stand, Dir::new().path(), (plan, tape), now)
}

/// Runs the journal tenure of `plan` and `tape` over a simulated rig, and returns what it left with the rig's count of stopped drivers.
fn played(plan: &Plan, tape: &str) -> (Measured, u32) {
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let ran = clocked(&mut sim, plan, tape, &Cell::new(FIRST_US));
    (ran, sim.stops)
}

/// The rows of `phase` in a samples file: each row's operation, key and outcome, in the file's order.
fn rows(samples: &str, phase: &str) -> Vec<(String, u64, String)> {
    let (open, close) = (
        format!("{{\"phase\":\"{phase}\",\"begin_us\":"),
        format!("{{\"phase\":\"{phase}\",\"end_us\":"),
    );
    let inside = (samples.lines())
        .skip_while(|line| !line.starts_with(&open))
        .skip(1)
        .take_while(|line| !line.starts_with(&close));
    let row = |line: &str| {
        let row: Value = serde_json::from_str(line).unwrap();
        let text = |at: usize| row[at].as_str().unwrap().to_owned();
        (text(3), row[4].as_u64().unwrap(), text(6))
    };
    inside.map(row).collect()
}

/// The header of a samples file and each phase's opening line in the file's order: the phase's word and whether the line states a command time.
fn opened(samples: &str) -> (Value, Vec<(String, bool)>) {
    let mut lines = (samples.lines()).map(|line| serde_json::from_str::<Value>(line).unwrap());
    let header = lines.next().expect("a header");
    let begun = lines.filter(|line| line.get("begin_us").is_some());
    let phase = |line: Value| {
        let word = line["phase"].as_str().unwrap().to_owned();
        (word, line.get("command_us").is_some())
    };
    (header, begun.map(phase).collect())
}

/// The samples file of the span `under` the pass, or of the span with none.
fn filed(ran: &Measured, under: bool) -> &Samples {
    if under { &ran.capture } else { &ran.journal }
}

/// The keys of the rows of `rows` with the operation `op` and the outcome `outcome`, in order.
fn keys(rows: &[(String, u64, String)], op: &str, outcome: &str) -> Vec<u64> {
    let kept = rows.iter().filter(|row| row.0 == op && row.2 == outcome);
    kept.map(|row| row.1).collect()
}

/// One run over the golden tape: the load fills the population, the span "journal" plays the six steady rows with no pass in flight, and the span "journal-capture" plays them again under the pass. The second span's hits read the first span's keys and its two misses read the first span's miss keys raised by two, so its fills take keys above every key filled before and inside the tenure's key range. The log's count of records rises over each stretch by the fills it acknowledged, the volume wrote every block the log sealed but the last at the most, and the log's open block is sealed once, between the close of the span "journal" and the capture span's opening reading, where the pass starts: the nanoseconds that the steps of the paced rig add to the tenure's clock through a span seal no block by its age. The pass stood in flight and unreleased for the whole capture span, paced to outlast it, and ran intact to its end, which follows the span's close by less than a sixteenth of one pace. Each samples file holds the tape's header and the judge's five phases in their order, with a command time on the last two alone, and the lines of every stretch stand. The run keeps what the wait of its tenure's opening took.
#[test]
fn the_run_fills_new_keys_alone_and_records_each_fill_of_the_load_and_both_spans() {
    let plan = plan();
    let (ran, stops) = played(&plan, TAPE);
    assert_eq!((&ran.cut, &ran.pass_cut, stops), (&None, &None, 2));
    assert!(ran.logged && ran.session.is_some());

    let journal = rows(ran.journal.text(), "steady");
    let capture = rows(ran.capture.text(), "steady");
    assert_eq!(keys(&journal, "get", "hit"), [4, 0, 0, 4]);
    assert_eq!(keys(&capture, "get", "hit"), [4, 0, 0, 4], "unshifted");
    assert_eq!(keys(&journal, "get", "miss"), [8, 9]);
    assert_eq!(keys(&capture, "get", "miss"), [10, 11], "raised by two");
    assert_eq!(keys(&journal, "fill", "acked"), [8, 9]);
    assert_eq!(keys(&capture, "fill", "acked"), [10, 11]);
    assert_eq!((journal.len(), capture.len()), (8, 8));
    let load = rows(ran.journal.text(), "load");
    let mut loaded = keys(&load, "fill", "acked");
    loaded.sort_unstable();
    assert_eq!(loaded, (0..8).collect::<Vec<u64>>());
    assert!(rows(ran.capture.text(), "load").is_empty());
    let golden = Tape::parse(TAPE).unwrap();
    let golden = golden.header();
    let stated = serde_json::json!({
        "form": 1, "kind": golden.kind, "seed": golden.seed,
        "workload_sha256": golden.workload_sha256, "run": plan.run,
    });
    let phases = ["load", "steady", "saturation", "restart", "refill"];
    let phases: Vec<_> = (phases.iter().zip(0..))
        .map(|(phase, at)| ((*phase).to_owned(), at >= 3))
        .collect();
    for samples in [&ran.journal, &ran.capture] {
        assert!(samples.whole(), "{}", samples.text());
        assert_eq!(opened(samples.text()), (stated.clone(), phases.clone()));
    }

    let names: Vec<&str> = ran.closed.iter().map(|closed| closed.span.phase).collect();
    assert_eq!(names, ["load", "journal", "journal-capture"]);
    let counts: Vec<(u64, u64)> = (ran.closed.iter())
        .map(|closed| (closed.span.rows.completed, closed.fills))
        .collect();
    assert_eq!(counts, [(8, 8), (8, 2), (8, 2)]);
    let stated = |hits| Counted {
        completed: 8,
        hits,
        ..Counted::default()
    };
    let by_outcome: Vec<Counted> = ran.closed.iter().map(|closed| closed.span.rows).collect();
    assert_eq!(by_outcome, [stated(0), stated(4), stated(4)], "by outcome");
    let records: Vec<(u64, u64)> = (ran.closed.iter())
        .map(|closed| (closed.opened.records, closed.closed.records))
        .collect();
    assert_eq!(records, [(0, 8), (8, 10), (10, 12)]);
    for closed in &ran.closed {
        let Logged {
            sealed, written, ..
        } = closed.closed;
        assert!(closed.recorded() && written <= sealed && sealed <= written + 1);
    }
    assert_eq!(ran.closed[1].span.flight, Flight::default(), "no pass");
    let sealed = |at: usize| (ran.closed[at].opened.sealed, ran.closed[at].closed.sealed);
    let starts = (sealed(1).0, sealed(2).0);
    assert_eq!(starts, (sealed(0).1, sealed(1).1 + 1), "the pass's start");

    let span = ran.closed[2].span;
    let whole = Flight {
        in_flight_us: span.length_us,
        released_us: 0,
    };
    assert_eq!(span.flight, whole);
    assert!(span.held() && span.length_us > 1_600_000);
    assert!(ran.intact && ran.units >= 2 && ran.encode_us.is_some());
    assert_eq!(ran.pace_us, pace_us(2_000_000, ran.units));
    let steady = ran.capture.spanned("steady").expect("the span closed");
    let rest = ran.capture.spanned("saturation").expect("behind the pass");
    let unpaced_us = rest.begin_us - steady.end_us;
    assert!(
        unpaced_us < ran.pace_us / 16,
        "{unpaced_us} {}",
        ran.pace_us
    );
    let opened = ran.opening.expect("the opening's wait");
    assert!(opened.polls > 0, "the polls of the opening: {opened:?}");
    assert!(ran.stands() && ran.capture_stands());
}

thread_local! {
    /// The last sample of the tenure's clock at each step that the hook of the case below ran ahead of, in the steps' order.
    static READINGS: RefCell<Vec<Option<u64>>> = const { RefCell::new(Vec::new()) };
}

/// The tenure's clock stands still through the load and moves in both spans. A hook reads the clock's last sample ahead of each step of one stretch, in a run of its own for each: through the load every reading is the one the storage was built at, or none ahead of the clock's first sample, and through the span "journal", which no pass is in flight in, and through the span "journal-capture" the readings rise and never fall, and none lies above the first reading by more nanoseconds than the run counted polls of its paced rig. A span that ran over the rig itself, and not over the paced rig, would read the first reading at its every step.
#[test]
fn the_tenure_s_clock_stands_through_the_load_and_moves_in_both_spans() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let read = |file: &Samples, phase: &str| {
        let span = file.spanned(phase).expect("the stretch closed");
        let now = Cell::new(FIRST_US);
        let mut rig = Hooked {
            sim: Sim::shaped(&arena, &plan.shape),
            now: &now,
            at_us: span.begin_us,
            window_us: span.end_us - span.begin_us,
            hook: Some(|storage, _| {
                READINGS.with_borrow_mut(|kept| kept.push(storage.platform.last_sample()));
            }),
        };
        READINGS.with_borrow_mut(Vec::clear);
        let ran = clocked(&mut rig, &plan, TAPE, &now);
        assert!(ran.cut.is_none() && rig.hook.is_none(), "{:?}", ran.cut);
        (READINGS.take(), ran.polls)
    };
    let (load, _) = read(&whole.journal, "load");
    assert!(load.len() > 8, "premise: the load's steps: {}", load.len());
    let stood = |at: &Option<u64>| at.is_none_or(|at| at == FIRST_NS);
    assert!(
        load.iter().all(stood) && load.contains(&Some(FIRST_NS)),
        "{load:?}"
    );
    for (file, name) in [
        (&whole.journal, "journal"),
        (&whole.capture, "journal-capture"),
    ] {
        let (span, polls) = read(file, "steady");
        let rose = (span.windows(2)).all(|pair| pair[0].is_some() && pair[0] <= pair[1]);
        let last = span.last().copied().flatten();
        let counted = last.is_some_and(|last| last <= FIRST_NS + polls);
        assert!(rose && counted, "{name}: {polls} polls: {span:?}");
        let moved = last > span.first().copied().flatten();
        assert!(moved && span.len() > 8, "{name}: {span:?}");
    }
}

/// A pass that an unrecorded membership change releases inside the capture span stands that span's lines down and no other: the span's released time is above nothing, the pass ends early at its next unit write and does not read intact, and the run goes on to its shut uncut, with the load and the span "journal" standing and each fill of the capture span recorded.
#[test]
fn a_pass_released_inside_the_capture_span_stands_that_span_s_lines_down_alone() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: u64::MAX,
        window_us: 0,
        hook: Some(|storage, _| {
            let capture = super::tenure_form::membership(storage.pool());
            capture.unwrap().joined(false);
        }),
    };
    let (whole, _) = played(&plan, TAPE);
    let span = whole
        .capture
        .spanned("steady")
        .expect("the capture span closed");
    rig.at_us = span.begin_us + (span.end_us - span.begin_us) / 2;
    let ran = clocked(&mut rig, &plan, TAPE, &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    assert_eq!((&ran.cut, rig.sim.stops), (&None, 2));
    let (closed, span) = (ran.closed[2], ran.closed[2].span);
    assert!(span.flight.released_us > 0 && span.flight.in_flight_us > 0);
    assert!(!span.held() && closed.recorded() && !ran.intact);
    let early = ran.pass_cut.as_ref().map(|cut| cut.what.as_str());
    let unit = |why: &str| why.starts_with("capture-unit ") && why.ends_with(": Released");
    assert!(early.is_some_and(unit), "{early:?}");
    assert!(ran.stands() && !ran.capture_stands());
}

/// A fill that is not acknowledged cuts its span, and no line of the run stands: the device fails each write of the span's first fill, the fill ends with an error, and the run is cut with the span, the key and the outcome, behind the stretches ahead of that span alone, and shut. The cut span's samples file keeps the rows staged ahead of the cut, the failed fill's among them. A span "journal-capture" cut so leaves what its pass read at the cut: its units and no end. A run cut in either span states the polls that its paced rig took up to the cut: more than none, and fewer than the whole run's.
#[test]
fn a_fill_that_is_not_acknowledged_cuts_its_span_and_the_run() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let row = |op: &str, key: u64, outcome: &str| (op.to_owned(), key, outcome.to_owned());
    for (name, key) in [("journal", 8), ("journal-capture", 10)] {
        let now = Cell::new(FIRST_US);
        let mut rig = Hooked {
            sim: Sim::shaped(&arena, &plan.shape),
            now: &now,
            at_us: u64::MAX,
            window_us: 50_000,
            hook: Some(|_, control| {
                let fail = |write| control.fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
                control.ready(Stage::Execute).into_iter().for_each(fail);
            }),
        };
        let under = name == "journal-capture";
        let span = filed(&whole, under)
            .spanned("steady")
            .expect("the span closed");
        rig.at_us = span.begin_us + 333_333;
        let ran = clocked(&mut rig, &plan, TAPE, &now);
        let cut = ran.cut.as_ref().map(|cut| cut.what.clone());
        assert_eq!(cut, Some(format!("{name}: fill of key {key} error")));
        let names: Vec<&str> = ran.closed.iter().map(|closed| closed.span.phase).collect();
        let ahead = ["load", "journal"];
        assert_eq!(
            (names.as_slice(), rig.sim.stops),
            (&ahead[..1 + usize::from(under)], 2)
        );
        let staged = rows(filed(&ran, under).text(), "steady");
        let cut_at = [
            row("get", 4, "hit"),
            row("get", key, "miss"),
            row("fill", key, "error"),
        ];
        assert_eq!(staged, cut_at, "{name}");
        assert!(
            ran.logged && !filed(&ran, under).whole() && !ran.stands() && !ran.capture_stands()
        );
        let pass = (
            ran.units >= 2,
            ran.encode_us.is_some(),
            ran.intact,
            ran.journal.whole(),
        );
        assert_eq!(pass, (under, under, false, under), "{name}");
        assert!(
            0 < ran.polls && ran.polls < whole.polls,
            "{name}: {}",
            ran.polls
        );
    }
}

/// A pass that stays at one turn behind the capture span cuts the run with that turn, at a reading the gap's length behind the span's close and less than a second more, and the tenure is shut: the capture mutex is held from the first step behind the span, so the pass's proof finds it busy at every step. All three stretches closed, and no line of the run stands.
#[test]
fn a_pass_that_stays_behind_the_capture_span_cuts_the_run_a_gap_behind_its_close() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: u64::MAX,
        window_us: 0,
        hook: Some(|storage, _| {
            std::mem::forget(super::tenure_form::membership(storage.pool()).unwrap());
        }),
    };
    let (whole, _) = played(&plan, TAPE);
    let closed_us = whole
        .capture
        .spanned("steady")
        .expect("the span closed")
        .end_us;
    rig.at_us = closed_us + 1;
    let ran = clocked(&mut rig, &plan, TAPE, &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    let stood = "capture-end: the pass stood at Prove 30 s behind the capture span";
    assert_eq!(cut, Some(stood));
    let (gap_us, behind_us) = (GAP_S * 1_000_000, now.get() - closed_us);
    assert!(
        (gap_us..gap_us + 1_000_000).contains(&behind_us),
        "{behind_us}"
    );
    assert_eq!((ran.closed.len(), rig.sim.stops), (3, 2));
    assert!(!ran.intact && !ran.stands() && !ran.capture_stands());
}

/// The pass's end is held to its bound at the first reading behind it. A whole run counts its clock's readings: the last is the reading at which the second samples file closes, and the one ahead of it the first reading behind the pass's end. In a second run that reading alone lies the gap's length behind the reading before it, so the step that ended the pass was taken inside the bound and ended past it: the run is cut with the microseconds the pass's end stands behind the span, all three stretches closed, and no line of the run stands. A pass's end that is held to the bound ahead of each step alone lets that run stand.
#[test]
fn a_pass_whose_last_step_ends_past_the_gap_cuts_the_run() {
    let plan = plan();
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let run = |leap_at: u64| {
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let (now, readings) = (Cell::new(FIRST_US), Cell::new(0u64));
        let ran = measured(&mut sim, Dir::new().path(), &plan, &tape, || {
            readings.set(readings.get() + 1);
            let step = match readings.get() == leap_at {
                true => GAP_S * 1_000_000,
                false => STEP_US,
            };
            now.set(now.get() + step);
            Some(now.get())
        });
        (ran, readings.get())
    };
    let (whole, readings) = run(0);
    assert!(whole.stands() && whole.capture_stands(), "{:?}", whole.cut);
    let (ran, _) = run(readings - 1);
    let cut = ran.cut.as_ref().map_or("", |cut| cut.what.as_str());
    let ended = cut.strip_prefix("capture-end: the pass ended ");
    let behind = ended.and_then(|rest| rest.strip_suffix(" us behind the capture span, past 30 s"));
    let behind_us = behind.and_then(|us| us.parse::<u64>().ok());
    assert!(behind_us.is_some_and(|us| us >= GAP_S * 1_000_000), "{cut}");
    assert_eq!(ran.closed.len(), 3);
    assert!(ran.intact && !ran.stands() && !ran.capture_stands());
}

/// A span whose rows end as another mix than its tape states is cut at its close. The device fails the read of the span's first get, of a loaded key, and the get ends with no hit. The span plays its other rows to their ends, and the run is then cut with the span's name, the counts it sampled, one get failed and three hits, and the counts its rows state, four hits and none failed. Behind the load alone a stretch closed, and no line of the run stands. A span whose rows are counted and held to no mix closes with a hit short, and its lines stand.
#[test]
fn a_span_whose_rows_end_as_another_mix_than_its_tape_states_is_cut() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: whole
            .journal
            .spanned("steady")
            .expect("the span closed")
            .begin_us,
        window_us: 2_000,
        hook: Some(|_, control| {
            let fail = |read| control.fault(read, Fault::Status(DeviceStatus::Kernel(-5)));
            control.ready(Stage::Execute).into_iter().for_each(fail);
        }),
    };
    let ran = clocked(&mut rig, &plan, TAPE, &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    let cut = ran.cut.as_ref().map_or("", |cut| cut.what.as_str());
    let sampled = Counted {
        completed: 8,
        hits: 3,
        failed: 1,
        ..Counted::default()
    };
    let stated = Counted {
        completed: 8,
        hits: 4,
        ..Counted::default()
    };
    let mixed = format!(
        "journal: its rows ended as {sampled:?} with 2 fills acknowledged, and its tape states {stated:?} with 2"
    );
    assert_eq!(cut, mixed);
    let names: Vec<&str> = ran.closed.iter().map(|closed| closed.span.phase).collect();
    assert_eq!((names.as_slice(), rig.sim.stops), (&["load"][..], 2));
    assert!(!ran.stands() && !ran.capture_stands());
}

/// The 95 percent rule's two sides, by the io2 case's rule for a span: a pass in flight for exactly 95 percent of the capture span holds it and its lines stand, a pass a microsecond of the span below that does not, and a microsecond of released time stands the span's lines down whatever its share. A span whose record count rose by another number than its acknowledged fills is not recorded, and its lines do not stand; for the load or the span "journal" that stands every line of the run down. A pass that did not run intact to its end stands the capture span's lines down alone, and a cut run every line. A stretch that did not close, or a samples file with a phase left open, stands down the lines it carries: the capture span's alone for the capture span and the second file, every line for the load and the first file.
#[test]
fn a_span_is_held_at_95_percent_in_flight_and_not_a_microsecond_below() {
    assert_eq!(SHARE_PERCENT, 95);
    let (plan, logged) = (plan(), |records| Logged {
        records,
        sealed: 1,
        written: 1,
    });
    let stretch = |phase, opened: u64, fills: u64, closed: u64, flight| Closed {
        span: Spanned {
            phase,
            length_us: 2_000_000,
            flight,
            rows: Counted {
                completed: 8,
                ..Default::default()
            },
            cpu_us: None,
        },
        fills,
        opened: logged(opened),
        closed: logged(closed),
    };
    let (mut whole, _) = played(&plan, TAPE);
    let mut left = |(load, journal): (u64, u64), in_flight_us, released_us, records: u64| {
        let flight = Flight {
            in_flight_us,
            released_us,
        };
        whole.closed = vec![
            stretch("load", 0, 8, load, Flight::default()),
            stretch("journal", 8, 2, journal, Flight::default()),
            stretch("journal-capture", 10, 2, 10 + records, flight),
        ];
        (whole.stands(), whole.capture_stands())
    };
    let recorded = (8, 10);
    assert_eq!(left(recorded, 1_900_000, 0, 2), (true, true));
    assert_eq!(left(recorded, 1_899_999, 0, 2), (true, false));
    assert_eq!(left(recorded, 1_999_999, 1, 2), (true, false));
    assert_eq!(left(recorded, 2_000_000, 0, 1), (true, false));
    assert_eq!(left(recorded, 2_000_000, 0, 3), (true, false));
    assert_eq!(left((7, 10), 2_000_000, 0, 2), (false, false), "the load");
    assert_eq!(left((8, 11), 2_000_000, 0, 2), (false, false), "journal");
    assert_eq!(left(recorded, 2_000_000, 0, 2), (true, true));
    whole.intact = false;
    assert_eq!((whole.stands(), whole.capture_stands()), (true, false));
    (whole.intact, whole.cut) = (true, Some(Cut::new("a made cut")));
    assert_eq!((whole.stands(), whole.capture_stands()), (false, false));
    whole.cut = None;

    let three = whole.closed.clone();
    whole.closed = three[..2].to_vec();
    assert_eq!((whole.stands(), whole.capture_stands()), (true, false));
    whole.closed = three[1..].to_vec();
    assert_eq!((whole.stands(), whole.capture_stands()), (false, false));
    whole.closed = three;
    let unclosed = || {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.begin("load", 0, None).unwrap();
        samples
    };
    let kept = std::mem::replace(&mut whole.capture, unclosed());
    assert_eq!((whole.stands(), whole.capture_stands()), (true, false));
    whole.capture = kept;
    whole.journal = unclosed();
    assert_eq!((whole.stands(), whole.capture_stands()), (false, false));
}

/// A tape the run cannot play cuts it ahead of the zeroing, with no driver attached and the tape's header alone in each samples file: a tape of another rate, a plan of another population than the tape's load, a plan whose steady rows the open section does not hold, a steady row that reads a key an earlier steady row filled, a shape that lacks a row's class, a steady row that reads a loaded key under another class of the shape than the key's fill, a volume whose payload does not hold the load and both spans' new keys, and a volume past its first 64 GiB. A volume of exactly 64 GiB is planned, and the zeroing refuses it for the rig's capacity. An open row behind the steady rows is not played and counts as no miss. A limit that passed ahead of the zeroing cuts the run there, with no log open.
#[test]
fn a_tape_the_run_cannot_play_cuts_it_ahead_of_the_zeroing() {
    let plan = plan();
    let cut = |given: &Plan, tape: &str| {
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let ran = clocked(&mut sim, given, tape, &Cell::new(FIRST_US));
        let untouched = !ran.logged && ran.closed.is_empty() && sim.stops == 0;
        assert!(untouched && !sim.attached(), "{:?}", ran.cut);
        let headed = [&ran.journal, &ran.capture].map(|samples| samples.text().lines().count());
        assert_eq!(headed, [1, 1], "{:?}", ran.cut);
        ran.cut.map(|cut| cut.what).unwrap_or_default()
    };
    assert_eq!(
        cut(
            &Plan {
                rate: 4,
                ..plan.clone()
            },
            TAPE
        ),
        "tape"
    );
    for population in [7, 9, 10] {
        let other = Plan {
            population,
            ..plan.clone()
        };
        assert_eq!(cut(&other, TAPE), "tape", "{population}");
    }
    assert_eq!(
        cut(
            &Plan {
                steady_s: 4,
                ..plan.clone()
            },
            TAPE
        ),
        "tape"
    );
    let refilled = TAPE.replace("[1666666,\"get\",9,1,1]", "[1666666,\"get\",8,1,1]");
    assert_ne!(refilled, TAPE, "premise: the row stands in the golden tape");
    assert_eq!(cut(&plan, &refilled), "tape: a row fills a filled key");
    let mut classless = plan.clone();
    classless.shape.classes.truncate(1);
    let unheld = "tape: a row of a class the shape does not hold";
    assert_eq!(cut(&classless, TAPE), unheld);
    let hit = TAPE.replace("[0,\"get\",4,1,1]", "[0,\"get\",4,2,1]");
    assert_ne!(hit, TAPE, "premise: the row stands in the golden tape");
    assert_eq!(cut(&plan, &hit), unheld, "a steady row of a loaded key");
    let other = TAPE.replace("[0,\"get\",4,1,1]", "[0,\"get\",4,0,1]");
    assert_ne!(other, TAPE, "premise: the row stands in the golden tape");
    let unfilled = "tape: a row reads a key under another class than its fill's";
    assert_eq!(cut(&plan, &other), unfilled, "the shape's other class");
    let mut small = plan.clone();
    small.shape.bytes = 12 << 20;
    let short = cut(&small, TAPE);
    assert!(short.starts_with("shape payload: "), "{short}");
    let mut wide = plan.clone();
    wide.shape.bytes = (64 << 30) + 4096;
    assert_eq!(
        cut(&wide, TAPE),
        "shape bytes: past the volume's first 64 GiB"
    );
    let late = Plan {
        limit_us: FIRST_US,
        ..plan.clone()
    };
    assert_eq!(cut(&late, TAPE), "limit");

    let mut edge = plan.clone();
    edge.shape.bytes = 64 << 30;
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let ran = clocked(&mut sim, &edge, TAPE, &Cell::new(FIRST_US));
    let refused = ran.cut.map(|cut| cut.what).unwrap_or_default();
    assert!(refused.starts_with("capacity "), "{refused}");

    let behind = TAPE.replace("[2333333,\"get\",5,1,1]", "[2333333,\"get\",10,1,1]");
    assert_ne!(behind, TAPE, "premise: the row stands in the golden tape");
    let (ran, _) = played(&plan, &behind);
    let capture = rows(ran.capture.text(), "steady");
    assert_eq!(
        (ran.cut, keys(&capture, "get", "miss")),
        (None, vec![10, 11])
    );
}

/// The run acts in the directory its stand admits and draws its open's session between its zeroing and its open: the stand's calls come in the order admission, zeroing, draw, serve, the open takes the session the draw brought, and of an owner file in the directory the run was given and one in the admitted directory the admitted directory's alone is gone behind the run. A draw that refuses cuts the run there with no open, and a tape the run cannot play cuts it ahead of the stand's admission.
#[test]
fn the_run_acts_in_the_directory_its_stand_admits_and_draws_behind_its_zeroing() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let stood = |refuses: bool, given: &Plan| {
        let (dir, held) = (Dir::new(), Dir::new());
        for dir in [&dir, &held] {
            state::publish(dir.path(), state::OWNER, b"an owner line\n").unwrap();
        }
        let mut sim = Sim::shaped(&arena, &plan.shape);
        sim.drawn = Some(VecDeque::new());
        let mut stand = Stood {
            sim,
            calls: RefCell::default(),
            held: held.path().to_owned(),
            refuses,
        };
        let now = Cell::new(FIRST_US);
        let ran = clocked_in(&mut stand, dir.path(), (given, TAPE), &now);
        let owner = |dir: &Dir| state::read(dir.path(), state::OWNER).unwrap().is_some();
        let undrawn = stand.sim.drawn.as_ref().map(VecDeque::len);
        let calls = stand.calls.into_inner();
        (ran, calls, [owner(&dir), owner(&held)], undrawn)
    };
    let (ran, calls, owners, undrawn) = stood(false, &plan);
    assert_eq!(calls, ["admits", "zero", "draw", "serve"]);
    assert_eq!((&ran.cut, undrawn), (&None, Some(0)), "the session drawn");
    assert!(ran.stands() && ran.capture_stands());
    assert_eq!(owners, [true, false], "given and admitted");

    let (ran, calls, owners, _) = stood(true, &plan);
    assert_eq!(calls, ["admits", "zero", "draw"]);
    assert_eq!(ran.cut, Some(Cut::new("draw refused")));
    assert!(!ran.logged && ran.session.is_none());
    assert_eq!(owners, [true, false]);

    let other = Plan {
        rate: 4,
        ..plan.clone()
    };
    let (ran, calls, owners, _) = stood(false, &other);
    let unasked: [&str; 0] = [];
    assert_eq!(
        (ran.cut, calls.as_slice()),
        (Some(Cut::new("tape")), &unasked[..])
    );
    assert_eq!(owners, [true, true]);
}
