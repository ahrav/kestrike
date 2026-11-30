//! A five-phase run over the simulated disk against the two golden files, and the two ways a run is cut.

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

pub(crate) fn plan() -> Plan {
    Plan {
        shape: Shape {
            bytes: 64 << 20,
            keys: 8 + 9,
            classes: vec![
                Class {
                    metadata: 64,
                    body: 4096,
                },
                Class {
                    metadata: 256,
                    body: 1 << 20,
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

const MARKER: u8 = 0xA5;

pub(crate) fn ran(plan: &Plan, scratch: &Scratch) -> (Ran, Vec<u8>) {
    let tape = Tape::parse(TAPE).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let cap = plan.shape.bytes as usize;
    rig.media.borrow_mut()[cap..].fill(MARKER);
    let mut now = 5_000_000;
    let ran = five_phases(&mut rig, scratch.path(), plan, &tape, || {
        now += 250;
        Some(now)
    });
    let behind = rig.media.borrow()[cap..].to_vec();
    (ran, behind)
}

/// The form of a samples file: its first line and each phase line's name and keys, once every row holds the seven columns in their types and words with `intended_us <= start_us <= end_us <=` its phase's `end_us`.
fn form(text: &str) -> (String, Vec<String>) {
    let body = text.strip_suffix('\n').expect("a last line feed");
    let mut lines = body.split('\n');
    let first = lines.next().unwrap().to_owned();
    let (mut shape, mut rows) = (Vec::new(), Vec::new());
    for line in lines {
        match serde_json::from_str::<Value>(line).unwrap() {
            Value::Object(phase) => {
                let keys: Vec<&str> = phase.keys().map(String::as_str).collect();
                shape.push(format!(
                    "{} {}",
                    phase["phase"].as_str().unwrap(),
                    keys.join(",")
                ));
                if let Some(end) = phase.get("end_us") {
                    let end = end.as_u64().unwrap();
                    assert!(rows.drain(..).all(|row_end: u64| row_end <= end), "{line}");
                }
            }
            Value::Array(row) => {
                let [intended, start, end, op, key, bytes, outcome] = row.as_slice() else {
                    panic!("{line}");
                };
                let times = [intended, start, end].map(|time| time.as_u64().unwrap());
                assert!(times[0] <= times[1] && times[1] <= times[2], "{line}");
                let words = match op.as_str().unwrap() {
                    "get" => ["hit", "miss", "refused", "error"].as_slice(),
                    "fill" => ["acked", "refused", "error"].as_slice(),
                    _ => panic!("{line}"),
                };
                assert!(words.contains(&outcome.as_str().unwrap()), "{line}");
                assert!(key.is_u64() && bytes.is_u64(), "{line}");
                rows.push(times[2]);
            }
            _ => panic!("{line}"),
        }
    }
    assert!(rows.is_empty(), "a row stands outside a phase");
    (first, shape)
}

fn count(text: &str, op: &str, outcome: &str) -> usize {
    let tail = format!("\"{outcome}\"]");
    (text.lines())
        .filter(|line| line.contains(&format!("\"{op}\"")) && line.ends_with(&tail))
        .count()
}

/// Five phases over the simulated disk write a samples file of the golden file's form under the golden tape's header, with the block behind the cap untouched: every fill is acknowledged, each miss is answered by one fill, and the restart, whose checkpoint names objects of several extents, opens cold as the harness's fallback under the label `Unloadable`.
#[test]
fn five_phases_write_a_samples_file_of_the_golden_form() {
    let (plan, scratch) = (plan(), Scratch::new());
    let (ran, behind) = ran(&plan, &scratch);
    assert_eq!(ran.cut, None);
    assert!(behind.len() == 4096 && behind.iter().all(|&byte| byte == MARKER));
    assert!(ran.samples.whole());
    let text = ran.samples.text();
    assert_eq!(form(text), form(SAMPLES), "{text}");
    let phases: Vec<&str> = (text.lines())
        .filter(|line| line.contains("begin_us"))
        .map(|line| line.split('"').nth(3).unwrap())
        .collect();
    assert_eq!(phases, PHASES);
    assert_eq!(
        count(text, "fill", "refused") + count(text, "fill", "error"),
        0,
        "{text}"
    );
    assert_eq!(
        count(text, "get", "refused") + count(text, "get", "error"),
        0,
        "{text}"
    );
    let tape = Tape::parse(TAPE).unwrap();
    let misses = count(text, "get", "miss");
    assert!(misses > 0, "the golden tape's open section holds misses");
    assert_eq!(count(text, "fill", "acked"), 2 * tape.load.len() + misses);
    assert!(count(text, "get", "hit") > tape.open.len(), "{text}");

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

/// A refill that passes its cap cuts the run under the cap's name and leaves the refill phase open in the samples.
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
    assert!(
        ran.samples
            .text()
            .lines()
            .last()
            .unwrap()
            .contains("\"refill\",\"begin_us\"")
    );
}

/// A run whose clock passes the limit inside the steady phase is cut there under the limit's name, with the later phases absent.
#[test]
fn a_run_past_its_limit_is_cut_in_its_phase() {
    let scratch = Scratch::new();
    let plan = Plan {
        limit_us: 5_000_000 + 1_000_000,
        ..plan()
    };
    let ran = ran(&plan, &scratch).0;
    assert_eq!(ran.cut.as_deref(), Some("limit"));
    assert!(!ran.samples.whole());
    assert!(!ran.samples.text().contains("\"saturation\""));
}
