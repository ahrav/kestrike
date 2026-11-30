//! Five-phase runs over the simulated disk against the golden files and a single-extent tape, and the ways a run is cut.

use serde_json::Value;

use super::ops::Class;
use super::owner::{Opened, Shape};
use super::owner_tests::Scratch;
use super::phases::{Plan, Ran, five_phases};
use super::samples::PHASES;
use super::sim::Sim;
use super::state;
use super::tape::Tape;
use crate::storage::owner_fixture::TestPlatform;

pub(crate) const TAPE: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/tape.jsonl");
pub(crate) const SAMPLES: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/samples.jsonl");
pub(crate) const WARM_TAPE: &str = include_str!("fixtures/tape.jsonl");

const MARKER: u8 = 0xA5;
const FIRST_US: u64 = 5_000_000;
const SECOND_US: u64 = 1_000_000;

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
        },
        run: "made-run-1".to_owned(),
        steady_s: 2,
        saturation_s: 1,
        restart_span_s: 3,
        refill_cap_s: 60,
        limit_us: u64::MAX,
    }
}

pub(crate) fn plan() -> Plan {
    planned(1024 * 1024)
}

fn run_with(plan: &Plan, tape: &str, scratch: &Scratch, step_us: u64) -> (Ran, Vec<u8>) {
    let tape = Tape::parse(tape).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let cap = plan.shape.bytes as usize;
    rig.media.borrow_mut()[cap..].fill(MARKER);
    let mut now = FIRST_US;
    let ran = five_phases(&mut rig, scratch.path(), plan, &tape, || {
        now += step_us;
        Some(now)
    });
    let behind = rig.media.borrow()[cap..].to_vec();
    (ran, behind)
}

pub(crate) fn ran(plan: &Plan, scratch: &Scratch) -> (Ran, Vec<u8>) {
    run_with(plan, TAPE, scratch, 250)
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
struct Phase {
    name: String,
    begin_us: u64,
    command_us: Option<u64>,
    end_us: Option<u64>,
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
fn form(text: &str) -> (String, Vec<String>, Vec<Phase>) {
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
                    "get" => ["hit", "miss", "refused", "error"].as_slice(),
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

fn offsets(phase: &Phase, from_us: u64) -> Vec<(u64, u64)> {
    (phase.gets().iter())
        .map(|row| (row.intended_us - from_us, row.key))
        .collect()
}

fn taped(rows: &[super::timed::Row]) -> Vec<(u64, u64)> {
    (rows.iter())
        .map(|row| (row.offset_us.unwrap_or(0), row.request.key))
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
    let names: Vec<&str> = phases.iter().map(|phase| phase.name.as_str()).collect();
    assert_eq!(names, PHASES);
    let [load, steady, saturation, restart, refill] = phases.as_slice() else {
        panic!("{text}");
    };
    let tape = Tape::parse(TAPE).unwrap();
    let body = plan.shape.classes[1].body as u64;
    for phase in &phases {
        assert!(phase.rows.iter().all(|row| row.bytes == body), "{text}");
        let unserved = |row: &&Row| row.outcome == "refused" || row.outcome == "error";
        assert_eq!(phase.rows.iter().filter(unserved).count(), 0, "{text}");
    }

    let keys = |phase: &Phase| -> Vec<u64> {
        let mut keys: Vec<u64> = phase
            .of("fill", "acked")
            .iter()
            .map(|row| row.key)
            .collect();
        keys.sort_unstable();
        keys
    };
    assert_eq!(keys(load), (0..8).collect::<Vec<u64>>());
    assert_eq!((load.rows.len(), refill.rows.len()), (8, 8));
    assert_eq!(keys(refill), (0..8).collect::<Vec<u64>>());
    assert!(load.rows.iter().all(|row| row.intended_us == row.start_us));

    let steady_rows = (tape.rate * plan.steady_s) as usize;
    assert_eq!(steady_rows, 6);
    assert_eq!(
        offsets(steady, steady.begin_us),
        taped(&tape.open[..steady_rows])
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
    assert_eq!(
        steady.of("get", "hit").len() + missed.len(),
        steady_rows,
        "{text}"
    );

    let until = saturation.begin_us + plan.saturation_s * SECOND_US;
    assert!(saturation.rows.len() > tape.saturation.len(), "{text}");
    assert!(saturation.rows.iter().all(|row| row.start_us < until));
    assert!(saturation.rows.iter().all(|row| row.outcome == "hit"));

    let command_us = restart.command_us.expect("the restart's command instant");
    assert!(restart.begin_us <= command_us);
    assert_eq!(offsets(restart, command_us), taped(&tape.open));
    assert_eq!(
        refill.command_us.map(|at| at >= refill.begin_us),
        Some(true)
    );

    let opens: Vec<_> = (ran.opens.iter())
        .map(|open| {
            (
                open.open,
                open.reason_code.as_str(),
                open.owner_file,
                open.fallback,
            )
        })
        .collect();
    assert_eq!(
        opens,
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
    let opens: Vec<_> = (ran.opens.iter())
        .map(|open| {
            (
                open.open,
                open.reason_code.as_str(),
                open.owner_file,
                open.fallback,
            )
        })
        .collect();
    assert_eq!(
        opens,
        [
            (Opened::Cold, "Open", false, false),
            (Opened::Warm, "Open", true, false),
            (Opened::Cold, "Open", false, false),
        ]
    );
    let tape = Tape::parse(WARM_TAPE).unwrap();
    let classed = (tape.load.iter()).chain(&tape.open);
    let small: Vec<u64> = classed
        .filter(|row| row.request.class == 0)
        .map(|row| row.request.key)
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
    assert_eq!(offsets(restart, command_us), taped(&tape.open));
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

/// A restart span of two seconds replays the six open rows whose instants lie inside it and starts none at or past `command_us` plus the span.
#[test]
fn a_restart_issues_no_row_at_or_past_its_span() {
    let scratch = Scratch::new();
    let plan = Plan {
        restart_span_s: 2,
        ..plan()
    };
    let ran = ran(&plan, &scratch).0;
    assert_eq!(ran.cut, None);
    let (_, _, phases) = form(ran.samples.text());
    let restart = &phases[3];
    let tape = Tape::parse(TAPE).unwrap();
    let command_us = restart.command_us.unwrap();
    assert_eq!(offsets(restart, command_us), taped(&tape.open[..6]));
    let span = command_us + 2 * SECOND_US;
    assert!(restart.rows.iter().all(|row| row.start_us < span));
}

/// A refill that passes its cap cuts the run under the cap's name and leaves the refill phase open in the samples, with no row at a cap of zero and with fills in flight where the clock's step makes the population's fills outlast a cap of one second.
#[test]
fn a_refill_past_its_cap_cuts_the_run() {
    let scratch = Scratch::new();
    let plan = Plan {
        refill_cap_s: 0,
        ..plan()
    };
    let ran = ran(&plan, &scratch).0;
    assert_eq!(ran.cut.as_deref(), Some("refill-cap"));
    assert!(!ran.samples.whole());
    let last = ran.samples.text().lines().last().unwrap();
    assert!(last.contains("\"refill\",\"begin_us\""));

    let scratch = Scratch::new();
    let slow = Plan {
        refill_cap_s: 1,
        ..plan
    };
    let ran = run_with(&slow, TAPE, &scratch, 20_000).0;
    assert_eq!(ran.cut.as_deref(), Some("refill-cap"));
    let (_, _, phases) = form(ran.samples.text());
    let (load, refill) = (&phases[0], &phases[4]);
    assert!(
        load.end_us.unwrap() - load.begin_us > SECOND_US,
        "the same fills pass the cap, so the refill is cut with fills in flight"
    );
    assert!(refill.end_us.is_none() && refill.rows.len() < 8);
    assert_eq!(ran.opens.len(), 3);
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
    assert_eq!(ran.cut.as_deref(), Some("limit"));
    assert!(!ran.samples.whole());
    let (_, _, phases) = form(ran.samples.text());
    let names: Vec<&str> = phases.iter().map(|phase| phase.name.as_str()).collect();
    assert_eq!(names, ["load", "steady"]);
    assert!(phases[0].end_us.is_some() && phases[1].end_us.is_none());
}

#[test]
fn a_tape_short_of_the_plan_is_refused_ahead_of_the_first_zero() {
    let mut short = Tape::parse(TAPE).unwrap();
    short.open.truncate(3);
    let mut bare = Tape::parse(TAPE).unwrap();
    bare.saturation.clear();
    let mut classed = Tape::parse(TAPE).unwrap();
    classed.load[0].request.class = 2;
    for tape in [short, bare, classed] {
        let (plan, scratch) = (plan(), Scratch::new());
        state::publish(scratch.path(), state::OWNER, b"stands\n").unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, plan.shape.bytes);
        rig.media.borrow_mut().fill(MARKER);
        let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || Some(FIRST_US));
        assert_eq!(ran.cut.as_deref(), Some("tape"));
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
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let mut readings = 0;
    let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || {
        readings += 1;
        (readings == 1).then_some(FIRST_US)
    });
    assert_eq!(ran.cut.as_deref(), Some("clock"));
    assert_eq!(ran.opens.len(), 1);
    assert!(!ran.samples.whole());
    assert_eq!(ran.samples.text().lines().count(), 2);

    let scratch = Scratch::new();
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    rig.store_refuses = true;
    let ran = five_phases(&mut rig, scratch.path(), &plan, &tape, || Some(FIRST_US));
    assert_eq!(ran.cut.as_deref(), Some("open refused store"));
    assert_eq!(ran.opens.len(), 1);
    assert_eq!(ran.opens[0].open, Opened::Refused);
    assert_eq!(ran.opens[0].reason_code, "store");
    assert!(ran.samples.whole());
    assert_eq!(ran.samples.text().lines().count(), 1);
}
