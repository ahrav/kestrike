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
use super::pass::Polled;
use super::run::{Arm, Boundary, Closed, Measured, Rows, Stand, measured};
use super::tenure::Logged;
use super::tenure_tests::Dir;
use crate::storage::device::sim::{Fault, SimControl, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{BufferArena, DeviceStatus, ReadEvent, ServingAuthority, Storage};

pub(super) const TAPE: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/tape.jsonl");
pub(super) const FIRST_US: u64 = 5_000_000;
const STEP_US: u64 = 250;

/// The plan of the golden tape: eight objects of the large class, three gets a second for two seconds, whose six steady rows miss the keys 8 and 9.
pub(super) fn plan() -> Plan {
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
pub(super) struct Hooked<'a, 'h> {
    pub(super) sim: Sim<'a>,
    pub(super) now: &'h Cell<u64>,
    pub(super) at_us: u64,
    pub(super) window_us: u64,
    pub(super) hook: Option<fn(&Storage<TestPlatform>, &SimControl)>,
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
pub(super) fn clocked<'a, S: Stand<'a>>(
    stand: &mut S,
    plan: &Plan,
    tape: &str,
    now: &Cell<u64>,
) -> Measured {
    clocked_in(stand, Dir::new().path(), (plan, tape), now)
}

/// Runs the journal tenure of `plan` and `tape` over a simulated rig, and returns what it left with the rig's count of stopped drivers.
pub(super) fn played(plan: &Plan, tape: &str) -> (Measured, u32) {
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

/// The word that withholds each group of a run's lines, the load's rate, the span "journal" and the span "journal-capture" in that order, or `None` where the run's own conditions let the group stand.
pub(super) fn held(ran: &Measured) -> [Option<&'static str>; 3] {
    [Rows::Rate, Rows::Journal, Rows::Capture].map(|rows| ran.withheld(rows))
}

/// The keys of the rows of `rows` with the operation `op` and the outcome `outcome`, in order.
fn keys(rows: &[(String, u64, String)], op: &str, outcome: &str) -> Vec<u64> {
    let kept = rows.iter().filter(|row| row.0 == op && row.2 == outcome);
    kept.map(|row| row.1).collect()
}

/// One run over the golden tape: the load fills the population, the span "journal" plays the six steady rows with no pass in flight, and the span "journal-capture" plays them again under the pass. The second span's hits read the first span's keys and its two misses read the first span's miss keys raised by two, so its fills take keys above every key filled before and inside the tenure's key range. The log's count of records rises over each stretch by the fills it acknowledged, the volume wrote every block the log sealed but the last at the most, and the log's open block is sealed once, between the close of the span "journal" and the capture span's opening reading, where the pass starts: the nanoseconds that the steps of the paced rig add to the tenure's clock through a span seal no block by its age. The pass stood in flight and unreleased for the whole capture span, paced to outlast it, and ran intact to its end, which follows the span's close by less than a sixteenth of one pace. Each samples file holds the tape's header and the judge's five phases in their order, with a command time on the last two alone, the rows of its own stretch and no row of another's, and the lines of every stretch stand. The run keeps what the wait of its tenure's opening took.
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
    let load = rows(ran.load.text(), "load");
    let mut loaded = keys(&load, "fill", "acked");
    loaded.sort_unstable();
    assert_eq!(loaded, (0..8).collect::<Vec<u64>>());
    // Each file holds the rows of its own stretch and no row of another's.
    assert!(rows(ran.load.text(), "steady").is_empty());
    assert!(rows(ran.journal.text(), "load").is_empty());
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
    for samples in [&ran.load, &ran.journal, &ran.capture] {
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
    let polls: Vec<u64> = ran.closed.iter().map(|closed| closed.polls).collect();
    assert!(polls[0] == 0 && polls[1] > 8 && polls[2] > 8, "{polls:?}");
    assert!(
        polls[1] + polls[2] < ran.polls,
        "{polls:?} of {}",
        ran.polls
    );
    for closed in &ran.closed {
        let behind = closed.closed.sealed - closed.closed.written;
        assert!(behind <= closed.unwritten && closed.unwritten <= 2);
    }
    let sealed = |at: usize| (ran.closed[at].opened.sealed, ran.closed[at].closed.sealed);
    let starts = (sealed(1).0, sealed(2).0);
    assert_eq!(starts, (sealed(0).1, sealed(1).1 + 1), "the pass's start");

    let span = ran.closed[2].span;
    // The pass reads in flight from the reading behind its start, one reading of the cases' clock behind the span's begin.
    let whole = Flight {
        in_flight_us: span.length_us - STEP_US,
        released_us: 0,
    };
    assert_eq!(span.flight, whole);
    let seen: Vec<Polled> = ran.closed.iter().map(|closed| closed.seen).collect();
    let under = Polled {
        in_flight: ran.closed[2].polls + 1,
        ..Polled::default()
    };
    assert_eq!(seen, [Polled::default(), Polled::default(), under]);
    let boundary: Vec<Boundary> = (ran.closed.iter())
        .map(|closed| closed.boundary_sealed)
        .collect();
    let sealed = [
        Boundary::Unstarted,
        Boundary::Unstarted,
        Boundary::Sealed(1),
    ];
    assert_eq!(boundary, sealed, "the start's seal");
    // A boundary whose reading of the log failed on either side is named so, and not as a stretch with no pass's start at its boundary.
    let read = |sealed: u64| {
        Some(Logged {
            records: 8,
            sealed,
            written: 0,
        })
    };
    assert_eq!(Boundary::across(read(3), read(5)), Boundary::Sealed(2));
    for (ahead, behind) in [(None, read(5)), (read(3), None), (None, None)] {
        assert_eq!(Boundary::across(ahead, behind), Boundary::Unread);
    }
    let spans = polls[1] + polls[2];
    assert!(ran.checked.read > 0, "the check's read: {:?}", ran.checked);
    assert!(
        spans < ran.polls,
        "the pass's end: {spans} of {}",
        ran.polls
    );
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
    assert_eq!(held(&ran), [None, None, None]);
}

thread_local! {
    /// The last sample of the tenure's clock at each step that the hook of the case below ran ahead of, in the steps' order.
    static READINGS: RefCell<Vec<Option<u64>>> = const { RefCell::new(Vec::new()) };
}

/// A pause between the capture span's begin and its pass's start counts as not in flight. The span's share is the time in flight over the whole span, from its begin to its end, and the pass is read in flight from a reading behind its start alone: the cases' clock stands still for a pause at that reading, between the span's begin and the first reading behind the start. A pause of a twenty-fifth of the span leaves the pass in flight for more than 95 percent of it, and the span's lines stand; a pause of a tenth leaves it under 95 percent, and the lines are withheld as `share`, while the load's and the first span's stand. The span's time in flight is its length less the pause and the one reading that the start takes. A span that counted the pass in flight from its begin would read both spans as held for their whole length.
#[test]
fn a_pause_between_the_capture_span_s_begin_and_its_pass_s_start_counts_as_not_in_flight() {
    let plan = plan();
    let (whole, _) = played(&plan, TAPE);
    assert_eq!(held(&whole), [None; 3], "premise: a whole run");
    let span = whole.capture.spanned("steady").expect("the span closed");
    let (begin_us, length_us) = (span.begin_us, span.end_us - span.begin_us);
    let paused = |pause_us: u64| {
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let (now, dir) = (Cell::new(FIRST_US), Dir::new());
        let tape = Tape::parse(TAPE).unwrap();
        let ran = measured(&mut sim, dir.path(), &plan, &tape, || {
            // The reading that follows the span's begin is the one behind the pass's start.
            let pause = if now.get() == begin_us { pause_us } else { 0 };
            now.set(now.get() + STEP_US + pause);
            Some(now.get())
        });
        assert_eq!((&ran.cut, &ran.pass_cut), (&None, &None));
        let closed = ran.closed[2];
        let flown = closed.span.length_us - pause_us - STEP_US;
        assert_eq!(closed.span.flight.in_flight_us, flown, "{pause_us}");
        assert_eq!(closed.seen.in_flight, closed.polls + 1, "{pause_us}");
        held(&ran)
    };
    assert_eq!(paused(length_us / 25), [None; 3]);
    assert_eq!(paused(length_us / 10), [None, None, Some("share")]);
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
    let (load, _) = read(&whole.load, "load");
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
    assert_eq!(held(&ran), [None, None, Some("released")]);
}

/// A fill that is not acknowledged cuts its span, and the lines of that span and of the span behind it do not stand: the device fails each write of the span's first fill, the fill ends with an error, and the run is cut with the span, the key and the outcome, behind the stretches ahead of that span alone, and shut. The lines of the stretches ahead of the cut span stand, and the run keeps the span's name as the one its own step cut. The cut span's samples file keeps the rows staged ahead of the cut, the failed fill's among them, and stays as the cut found it, with its phase open: the load's file is whole behind a cut of either span and holds no row of a span, the first span's file is whole behind a cut of the second, and the second span's file holds its header alone behind a cut of the first. A span "journal-capture" cut so leaves what its pass read at the cut: its units and no end. A run cut in either span states the polls that its paced rig took up to the cut: more than none, and fewer than the whole run's.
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
        let stood = match under {
            true => [None, None, Some("cut")],
            false => [None, Some("cut"), Some("unrun")],
        };
        assert_eq!((held(&ran), ran.cut_in), (stood, Some(name)));
        let files = [ran.load.whole(), ran.journal.whole(), ran.capture.whole()];
        assert_eq!((ran.logged, files), (true, [true, under, !under]), "{name}");
        // The load's file holds no row of the cut span, and closed ahead of it.
        assert!(rows(ran.load.text(), "steady").is_empty(), "{name}");
        let began =
            [&ran.load, &ran.journal, &ran.capture].map(|file| file.text().lines().count() > 1);
        assert_eq!(began, [true, true, under], "{name}");
        let pass = (ran.units >= 2, ran.encode_us.is_some(), ran.intact);
        assert_eq!(pass, (under, under, false), "{name}");
        assert!(
            0 < ran.polls && ran.polls < whole.polls,
            "{name}: {}",
            ran.polls
        );
    }
}

/// A pass that is in flight inside the span "journal" withholds that span's lines. The run's own pass stands unstarted through the span, and each of the span's polls reads the storage's word for whatever pass the storage holds. Half the span in, a pass is started by the storage's own call, which no step of the run makes there: the span closes with the microseconds in which a poll read that pass in flight, its lines are withheld as `flight`, and the load's line stands. The run's own pass then finds a pass in flight and is refused its start, which cuts the run in the capture stretch. A span that read the word of its own unstarted pass would read no pass in flight and let the span's lines stand.
#[test]
fn a_pass_in_flight_inside_the_span_journal_withholds_that_span_s_lines() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let span = whole.journal.spanned("steady").expect("the span closed");
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: span.begin_us + (span.end_us - span.begin_us) / 2,
        window_us: 0,
        hook: Some(|storage, _| {
            let slots = storage.pool().records().len();
            let started = storage.start_capture(slots, true, slots);
            started.expect("a pass by the storage's own call");
        }),
    };
    let ran = clocked(&mut rig, &plan, TAPE, &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    let journal = ran.closed[1];
    let flight = journal.span.flight;
    assert_eq!((journal.span.phase, flight.released_us), ("journal", 0));
    assert!(
        0 < flight.in_flight_us && flight.in_flight_us < journal.span.length_us,
        "{flight:?} of {}",
        journal.span.length_us
    );
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert!(
        cut.is_some_and(|cut| cut.starts_with("capture-start")),
        "{cut:?}"
    );
    assert_eq!(ran.cut_in, Some("journal-capture"));
    assert_eq!(held(&ran), [None, Some("flight"), Some("cut")]);
}

/// A pass that stays at one turn behind the capture span cuts the run with that turn, at a reading the gap's length behind the span's close and less than a second more, and the tenure is shut: the capture mutex is held from the first step behind the span, so the pass's proof finds it busy at every step. All three stretches closed; the cut is the capture stretch's own, so that span's lines do not stand and the others do.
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
    assert!(!ran.intact, "the pass did not end");
    assert_eq!(
        (held(&ran), ran.cut_in),
        ([None, None, Some("cut")], Some("journal-capture"))
    );
}

/// The pass's end is held to its bound at the first reading behind it. A whole run counts its clock's readings: the last is the reading at which the second samples file closes, and the one ahead of it the first reading behind the pass's end. In a second run that reading alone lies the gap's length behind the reading before it, so the step that ended the pass was taken inside the bound and ended past it: the run is cut with the microseconds the pass's end stands behind the span, all three stretches closed, and the capture span's lines do not stand while the others do. A pass's end that is held to the bound ahead of each step alone lets that run stand.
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
    assert_eq!(held(&whole), [None, None, None], "{:?}", whole.cut);
    let (ran, _) = run(readings - 1);
    let cut = ran.cut.as_ref().map_or("", |cut| cut.what.as_str());
    let ended = cut.strip_prefix("capture-end: the pass ended ");
    let behind = ended.and_then(|rest| rest.strip_suffix(" us behind the capture span, past 30 s"));
    let behind_us = behind.and_then(|us| us.parse::<u64>().ok());
    assert!(behind_us.is_some_and(|us| us >= GAP_S * 1_000_000), "{cut}");
    assert_eq!(ran.closed.len(), 3);
    assert_eq!((ran.intact, held(&ran)), (true, [None, None, Some("cut")]));
}

/// A span whose rows end as another mix than its tape states is cut at its close. The device fails the read of the span's first get, of a loaded key, and the get ends with no hit. The span plays its other rows to their ends, and the run is then cut with the span's name, the counts it sampled, one get failed and three hits, and the counts its rows state, four hits and none failed. Behind the load alone a stretch closed, the load's file is whole and the cut span's own file stays as the cut found it, and the lines of the cut span and of the span behind it do not stand. A span whose rows are counted and held to no mix closes with a hit short, and its lines stand.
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
    assert_eq!(held(&ran), [None, Some("cut"), Some("unrun")]);
    assert!(
        ran.load.whole() && !ran.journal.whole(),
        "the load's file closed ahead of the cut span, whose own file stays as the cut found it"
    );
}

/// Each condition of a run's lines withholds the lines of its own stretch and no other, with a word of its own. The span "journal-capture": a pass in flight for exactly 95 percent of the span holds it, a pass a microsecond of the span below that is withheld as `share`, a microsecond of released time as `released` whatever the share, another rise of the log's records than the span's acknowledged fills as `records`, and a pass that did not run intact as `pass`. The span "journal": a microsecond in which a poll read a pass in flight, or released, is withheld as `flight`, and another rise of the records than its fills as `records`. The load's line stands on its stretch alone: another count of records than its fills withholds nothing. A cut outside the stretches withholds every group as `cut`, and a cut in a stretch that group alone. A stretch that did not close is `unrun`, and a samples file with a phase left open withholds the lines of its own stretch as `samples`, and no other's.
#[test]
fn each_condition_withholds_the_lines_of_its_own_stretch_and_no_other() {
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
        polls: 0,
        seen: Polled::default(),
        boundary_sealed: Boundary::Unstarted,
        unwritten: 0,
    };
    let flown = |in_flight_us, released_us| Flight {
        in_flight_us,
        released_us,
    };
    let (none, all) = (flown(0, 0), flown(2_000_000, 0));
    let (mut whole, _) = played(&plan, TAPE);
    let mut left = |journal: (u64, Flight), capture: (u64, Flight)| {
        whole.closed = vec![
            stretch("load", 0, 8, 8, none),
            stretch("journal", 8, 2, 8 + journal.0, journal.1),
            stretch("journal-capture", 10, 2, 10 + capture.0, capture.1),
        ];
        held(&whole)
    };
    let capture = |word| [None, None, Some(word)];
    assert_eq!(left((2, none), (2, flown(1_900_000, 0))), [None; 3]);
    assert_eq!(left((2, none), (2, flown(1_899_999, 0))), capture("share"));
    assert_eq!(
        left((2, none), (2, flown(1_999_999, 1))),
        capture("released")
    );
    assert_eq!(left((2, none), (1, all)), capture("records"));
    assert_eq!(left((2, none), (3, all)), capture("records"));
    let journal = |word| [None, Some(word), None];
    assert_eq!(left((2, flown(1, 0)), (2, all)), journal("flight"));
    assert_eq!(left((2, flown(0, 1)), (2, all)), journal("flight"));
    assert_eq!(left((3, none), (2, all)), journal("records"));
    assert_eq!(left((2, none), (2, all)), [None; 3]);
    // A read that saw a pass, or that could not read the word, withholds the first span's lines with no microsecond under either sum.
    let polled = |in_flight, released, unread| Polled {
        in_flight,
        released,
        unread,
    };
    let latched = [
        (polled(1, 0, 0), "flight"),
        (polled(0, 1, 0), "flight"),
        (polled(0, 0, 1), "unread"),
        (polled(1, 0, 1), "flight"),
    ];
    for (seen, word) in latched {
        whole.closed[1].seen = seen;
        assert_eq!(held(&whole), journal(word), "{seen:?}");
    }
    whole.closed[1].seen = Polled::default();
    whole.closed[2].seen = polled(0, 1, 0);
    assert_eq!(held(&whole), capture("released"), "a released read");
    whole.closed[2].seen = polled(7, 0, 3);
    assert_eq!(held(&whole), [None; 3], "unread counts through the share");
    whole.closed[0].closed.records = 7;
    assert_eq!(
        held(&whole),
        [None; 3],
        "the load's line stands on its stretch"
    );
    whole.closed[0].closed.records = 8;
    whole.intact = false;
    assert_eq!(held(&whole), capture("pass"));
    (whole.intact, whole.cut) = (true, Some(Cut::new("a made cut")));
    assert_eq!(
        held(&whole),
        [Some("cut"); 3],
        "a cut outside the stretches"
    );
    whole.cut_in = Some("journal-capture");
    assert_eq!(held(&whole), capture("cut"));
    (whole.cut, whole.cut_in) = (None, None);

    let three = whole.closed.clone();
    whole.closed = three[..2].to_vec();
    assert_eq!(held(&whole), capture("unrun"));
    whole.closed = three[..1].to_vec();
    assert_eq!(held(&whole), [None, Some("unrun"), Some("unrun")]);
    whole.closed = three;
    let unclosed = || {
        let mut samples = Samples::bounded(FILE_LIMIT);
        samples.begin("load", 0, None).unwrap();
        samples
    };
    let kept = std::mem::replace(&mut whole.capture, unclosed());
    assert_eq!(held(&whole), capture("samples"));
    whole.capture = kept;
    let kept = std::mem::replace(&mut whole.journal, unclosed());
    assert_eq!(held(&whole), [None, Some("samples"), None]);
    whole.journal = kept;
    whole.load = unclosed();
    assert_eq!(held(&whole), [Some("samples"), None, None]);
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
        let headed = [&ran.load, &ran.journal, &ran.capture];
        let headed = headed.map(|samples| samples.text().lines().count());
        assert_eq!(headed, [1, 1, 1], "{:?}", ran.cut);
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
    assert_eq!(held(&ran), [None, None, None]);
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
