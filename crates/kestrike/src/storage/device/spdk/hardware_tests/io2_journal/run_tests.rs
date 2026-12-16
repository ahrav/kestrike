//! The measured run of a journal tenure over the cell's simulated rig: the load and both spans with their samples and counts, the raised miss keys, and what stands a line down.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use super::super::cell::binding::Records;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Cut, Refused, Shape};
use super::super::cell::phases::Plan;
use super::super::cell::samples::FILE_LIMIT;
use super::super::cell::shape::Planner;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::super::io2::pass::{Flight, GAP_S, pace_us};
use super::super::io2::tenure::{SHARE_PERCENT, Spanned, Stretch};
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
    Plan {
        shape: Shape {
            bytes: 64 << 20,
            keys: 8 + 9,
            classes: vec![sized(64, 4096), sized(256, 1 << 20)],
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
    }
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

/// A simulated rig that runs `hook` on the open volume's storage and on its device ahead of each of its steps from `at_us` on the case's clock, until the hook returns true or `window_us` have passed. It is its own stand.
struct Hooked<'a, 'h> {
    sim: Sim<'a>,
    now: &'h Cell<u64>,
    at_us: u64,
    window_us: u64,
    hook: Option<fn(&Storage<TestPlatform>, &SimControl) -> bool>,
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
            && (hook(volume.storage(), control) || behind >= self.window_us)
        {
            self.hook = None;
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

    fn device_dir(&self) -> Result<&Path, Refused> {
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

/// Runs the journal tenure of `plan` and `tape` over `stand` in `dir`, on a clock that gains [`STEP_US`] at each reading behind `now`.
fn clocked<'a, S: Stand<'a>>(stand: &mut S, plan: &Plan, tape: &str, now: &Cell<u64>) -> Measured {
    let (dir, tape) = (Dir::new(), Tape::parse(tape).unwrap());
    measured(stand, dir.path(), plan, &tape, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    })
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
        let row: serde_json::Value = serde_json::from_str(line).unwrap();
        let text = |at: usize| row[at].as_str().unwrap().to_owned();
        (text(3), row[4].as_u64().unwrap(), text(6))
    };
    inside.map(row).collect()
}

/// The keys of the rows of `rows` with the operation `op` and the outcome `outcome`, in order.
fn keys(rows: &[(String, u64, String)], op: &str, outcome: &str) -> Vec<u64> {
    let kept = rows.iter().filter(|row| row.0 == op && row.2 == outcome);
    kept.map(|row| row.1).collect()
}

/// One run over the golden tape: the load fills the population, the span "journal" plays the six steady rows with no pass, and the span "journal-capture" plays them again under the pass. The second span's hits read the first span's keys and its two misses read the first span's miss keys raised by two, so its fills take keys above every key filled before and inside the tenure's key range. The log's count of records rises over each stretch by the fills it acknowledged, the volume wrote every block the log sealed but the last at the most, and the pass stood in flight and unreleased for the whole capture span, paced to outlast it, and ran intact to its end. Each samples file holds the judge's five phases, and the lines of every stretch stand.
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
    for samples in [&ran.journal, &ran.capture] {
        let phases = ["load", "steady", "saturation", "restart", "refill"];
        assert!(samples.whole() && phases.iter().all(|phase| samples.spanned(phase).is_some()));
    }

    let names: Vec<&str> = ran.closed.iter().map(|closed| closed.span.phase).collect();
    assert_eq!(names, ["load", "journal", "journal-capture"]);
    let counts: Vec<(u64, u64)> = (ran.closed.iter())
        .map(|closed| (closed.span.completed, closed.fills))
        .collect();
    assert_eq!(counts, [(8, 8), (8, 2), (8, 2)]);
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

    let span = ran.closed[2].span;
    let whole = Flight {
        in_flight_us: span.length_us,
        released_us: 0,
    };
    assert_eq!(span.flight, whole);
    assert!(span.held() && span.length_us > 1_600_000);
    assert!(ran.intact && ran.units >= 2);
    assert_eq!(ran.pace_us, pace_us(2_000_000, ran.units));
    assert!(ran.stands() && ran.capture_stands());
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
            let capture = storage.pool().capture_membership_lock();
            capture.unwrap().joined(false);
            true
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
    assert!(
        early.is_some_and(|why| why.ends_with("Released")),
        "{early:?}"
    );
    assert!(ran.stands() && !ran.capture_stands());
}

/// A fill that is not acknowledged cuts its span, and no line of the run stands: the device fails each write of the first fill of the span "journal", the fill ends with an error, and the run is cut with the span, the key and the outcome, behind the load alone, and shut.
#[test]
fn a_fill_that_is_not_acknowledged_cuts_its_span_and_the_run() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: u64::MAX,
        window_us: 50_000,
        hook: Some(|_, control| {
            let fail = |write| control.fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
            control.ready(Stage::Execute).into_iter().for_each(fail);
            false
        }),
    };
    let (whole, _) = played(&plan, TAPE);
    let span = whole.journal.spanned("steady").expect("the span closed");
    rig.at_us = span.begin_us + 333_333;
    let ran = clocked(&mut rig, &plan, TAPE, &now);
    let cut = ran.cut.as_ref().map(|cut| cut.what.as_str());
    assert_eq!(cut, Some("journal: fill of key 8 error"));
    let names: Vec<&str> = ran.closed.iter().map(|closed| closed.span.phase).collect();
    assert_eq!((names, rig.sim.stops), (vec!["load"], 2));
    assert!(ran.logged && !ran.journal.whole() && !ran.stands() && !ran.capture_stands());
}

/// A pass that stays at one turn behind the capture span cuts the run with that turn, at a reading the gap's length or more behind the span's close, and the tenure is shut: the capture mutex is held from the first step behind the span, so the pass's proof finds it busy at every step. All three stretches closed, and no line of the run stands.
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
            std::mem::forget(storage.pool().capture_membership_lock().unwrap());
            true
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
    let cut = ran
        .cut
        .as_ref()
        .map(|cut| cut.what.as_str())
        .unwrap_or_default();
    let (stood, behind) = (
        "capture-end: the pass stood at ",
        " 30 s behind the capture span",
    );
    assert!(cut.starts_with(stood) && cut.ends_with(behind), "{cut}");
    assert!(now.get() >= closed_us + GAP_S * 1_000_000, "{}", now.get());
    assert_eq!((ran.closed.len(), rig.sim.stops), (3, 2));
    assert!(!ran.intact && !ran.stands() && !ran.capture_stands());
}

/// The 95 percent rule's two sides, by the io2 case's rule for a span: a pass in flight for exactly 95 percent of the capture span holds it and its lines stand, a pass a microsecond of the span below that does not, and a microsecond of released time stands the span's lines down whatever its share. A span whose record count rose by another number than its acknowledged fills is not recorded, and its lines do not stand.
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
            completed: 8,
            cpu_us: None,
        },
        fills,
        opened: logged(opened),
        closed: logged(closed),
    };
    let left = |in_flight_us, released_us, records: u64| {
        let flight = Flight {
            in_flight_us,
            released_us,
        };
        let (mut whole, _) = played(&plan, TAPE);
        whole.closed = vec![
            stretch("load", 0, 8, 8, Flight::default()),
            stretch("journal", 8, 2, 10, Flight::default()),
            stretch("journal-capture", 10, 2, 10 + records, flight),
        ];
        (whole.stands(), whole.capture_stands())
    };
    assert_eq!(left(1_900_000, 0, 2), (true, true));
    assert_eq!(left(1_899_999, 0, 2), (true, false));
    assert_eq!(left(1_999_999, 1, 2), (true, false));
    assert_eq!(left(2_000_000, 0, 2), (true, true));
    assert_eq!(left(2_000_000, 0, 1), (true, false));
    assert_eq!(left(2_000_000, 0, 3), (true, false));
}

/// A tape the run cannot play cuts it ahead of the stand's admission and the zeroing, with no driver attached: a tape of another rate, a plan whose steady rows the open section does not hold, a steady row that reads a key an earlier steady row filled, a volume whose payload does not hold the load and both spans' new keys, and a volume past its first 64 GiB. A limit that passed ahead of the zeroing cuts the run there, with no log open.
#[test]
fn a_tape_the_run_cannot_play_cuts_it_ahead_of_the_zeroing() {
    let plan = plan();
    let cut = |given: &Plan, tape: &str| {
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let ran = clocked(&mut sim, given, tape, &Cell::new(FIRST_US));
        let untouched = !ran.logged && ran.closed.is_empty() && sim.stops == 0;
        assert!(untouched && !sim.attached(), "{:?}", ran.cut);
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
}
