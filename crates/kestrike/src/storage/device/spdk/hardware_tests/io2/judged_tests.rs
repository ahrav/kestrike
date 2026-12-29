//! The checker case over records of runs of the simulated rig: each record is made by the run's end over both arms and published in the state directory as a run publishes it, and the case reads it there. The cases that only change a whole run's record, or read it, share one published text and write it at the record's name in a directory of their own.

use std::ffi::OsString;
use std::path::Path;
use std::sync::LazyLock;

use serde_json::{Value, json};

use super::super::cell::exercise::{Scene, check};
use super::super::cell::inputs::Inputs;
use super::super::cell::ledger::{Book, Header, Ledger};
use super::super::cell::ops::{Class, Op, Outcome};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::Pattern;
use super::super::cell::record::{Ended, RECORD};
use super::super::cell::rules::{Composition, Event};
use super::super::cell::samples::{FILE_LIMIT, Samples};
use super::super::cell::tape::Tape;
use super::super::cell::timed::Sample;
use super::characterize_tests::Refusing;
use super::judged::{Counts, counting, judged_as, rate, resulted};
use super::measure::finished_sealed;
use super::measure_tests::{
    CAPTURE_LINES, OWED_CAPTURE, OWED_NONE, Run, arm_stated, inputs, stand_in, unrepaired,
};
use super::relay::{self, CAPTURED, SUFFIX};
use super::tenure_tests::{Dir, FIRST_US, TAPE, plan, unfresh};

/// The arm "none"'s lines of a run with no targets file: the five measures of the arm and the two recovery figures.
const NONE: [&str; 7] = [
    r#"MEASURE {"target": "made.hit-latency-p50", "value": 0.347, "low": 0.340, "high": 0.351}"#,
    r#"MEASURE {"target": "made.hit-latency-p99", "value": 1.250, "low": 1.100, "high": 1.400}"#,
    r#"MEASURE {"target": "made.hit-throughput", "value": 9437184, "low": 0, "high": 20971520}"#,
    r#"MEASURE {"target": "made.fill-latency-p99", "value": 4.500, "low": 4.100, "high": 4.900}"#,
    r#"MEASURE {"target": "made.fill-throughput", "value": 7340032, "low": 0, "high": 8388608}"#,
    r#"MEASURE {"target": "made.first-recovered-hit", "value": 60.250999, "low": 60.250999, "high": 60.250999}"#,
    r#"MEASURE {"target": "made.refill-time", "value": 412.500000, "low": 412.500000, "high": 412.500000}"#,
];

/// The ids of [`NONE`]'s lines, in their order.
const NONE_IDS: [&str; 7] = [
    "made.hit-latency-p50",
    "made.hit-latency-p99",
    "made.hit-throughput",
    "made.fill-latency-p99",
    "made.fill-throughput",
    "made.first-recovered-hit",
    "made.refill-time",
];

/// The stand-in for the tools of `measure_tests`, with [`NONE`] as the arm "none"'s lines.
fn judge(inputs: &Inputs, status: i32) {
    judge_with(inputs, &NONE, status);
}

/// The stand-in for the tools of `measure_tests`, with `none` as the arm "none"'s lines.
fn judge_with(inputs: &Inputs, none: &[&str], status: i32) {
    judge_of(inputs, none, &CAPTURE_LINES, status);
}

/// The stand-in for the tools of `measure_tests`, with `none` as the arm "none"'s lines and `capture` as the capture judge's.
fn judge_of(inputs: &Inputs, none: &[&str], capture: &[&str], status: i32) {
    stand_in(inputs, capture, status);
    let lines: String = none.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(inputs.state.join("none.out"), lines).unwrap();
}

/// Publishes `ended`'s record in the state directory of `inputs`, as a run's end publishes it, and returns the record as published.
fn published(inputs: &Inputs, ended: Ended) -> Value {
    let mut printed = Vec::new();
    finished_sealed(inputs, ended, true, &mut printed, || {});
    let text = std::fs::read_to_string(inputs.state.join(RECORD)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The microseconds of the two recovery figures that [`NONE`]'s lines state: the first recovered hit behind the restart's command, and the refill's last acknowledged fill behind its command.
const FIRST_HIT_US: u64 = 60_250_999;
const REFILL_US: u64 = 412_500_000;

/// The arm "none"'s samples of a fixture run: five closed phases whose rows carry the seven lines of [`NONE`], in place of the simulated rig's, whose spans are shorter than the two recovery figures of those lines. The load and the refill each hold one acknowledged fill for each key below the plan's population and no other row; the steady holds two hits and a get of a new key that missed with its acknowledged fill; the saturation holds two hits; and the restart holds one hit that ends [`FIRST_HIT_US`] behind the phase's command. The restart span closes 120 s behind its command, the restart span of the fixture's end, and the refill's last fill ends [`REFILL_US`] behind its command, inside the span.
fn sampled() -> Samples {
    sampled_as(false, false)
}

/// [`sampled`] in one of two other forms. With `tight`, the same rows stand in a restart span and a refill span that are each as long as their figure and no longer: the span opens at its command, the restart's closes at the end of its hit and the refill's at the end of its last fill. With `lean`, the steady span holds one hit and one get of a new key that missed with its acknowledged fill, and the saturation span one hit, and no other row: each entry counts the rows that one row of each measure it carries needs and no more.
fn sampled_as(tight: bool, lean: bool) -> Samples {
    let tape = Tape::parse(TAPE).unwrap();
    let population = plan().population;
    let mut samples = Samples::bounded(FILE_LIMIT);
    samples.header(tape.header(), "made-run-1").unwrap();
    let row = |op: Op, key: u64, (start_us, end_us): (u64, u64), outcome: Outcome| Sample {
        intended_us: start_us,
        start_us,
        end_us,
        op,
        key,
        bytes: 1 << 20,
        outcome,
    };
    // One acknowledged fill for each key below the population, the last of them ending at `last_us`.
    let fills = |from_us: u64, last_us: u64| -> Vec<Sample> {
        let fill = |key: u64| {
            let end_us = match key + 1 == population {
                true => last_us,
                false => from_us + key + 800,
            };
            row(Op::Fill, key, (from_us + key, end_us), Outcome::Acked)
        };
        (0..population).map(fill).collect()
    };
    let mut span = |phase: &'static str, at: (u64, Option<u64>, u64), rows: Vec<Sample>| {
        let (begin_us, command_us, end_us) = at;
        samples.begin(phase, begin_us, command_us).unwrap();
        for row in rows {
            samples.take(row).unwrap();
        }
        samples.end(end_us).unwrap();
    };
    span(
        "load",
        (5_000_000, None, 5_010_000),
        fills(5_000_000, 5_009_000),
    );
    let steady = match lean {
        true => vec![
            row(Op::Get, 4, (6_000_000, 6_000_284), Outcome::Hit),
            row(Op::Get, population, (6_333_333, 6_333_617), Outcome::Miss),
            row(Op::Fill, population, (6_333_627, 6_334_517), Outcome::Acked),
        ],
        false => vec![
            row(Op::Get, 4, (6_000_000, 6_000_284), Outcome::Hit),
            row(Op::Get, population, (6_333_333, 6_333_617), Outcome::Miss),
            row(Op::Fill, population, (6_333_627, 6_334_517), Outcome::Acked),
            row(Op::Get, 0, (6_666_666, 6_666_950), Outcome::Hit),
        ],
    };
    span("steady", (6_000_000, None, 8_000_000), steady);
    let mut saturation = vec![row(Op::Get, 7, (8_100_000, 8_300_000), Outcome::Hit)];
    if !lean {
        saturation.push(row(Op::Get, 1, (8_300_000, 8_500_000), Outcome::Hit));
    }
    span("saturation", (8_100_000, None, 9_100_000), saturation);
    let command_us = 9_200_050;
    let recovered = row(
        Op::Get,
        4,
        (command_us, command_us + FIRST_HIT_US),
        Outcome::Hit,
    );
    let restart = match tight {
        true => (command_us, Some(command_us), command_us + FIRST_HIT_US),
        false => (9_200_000, Some(command_us), command_us + 120_000_000),
    };
    span("restart", restart, vec![recovered]);
    let command_us = 130_000_040;
    let (begin_us, from_us, end_us) = match tight {
        true => (command_us, command_us, command_us + REFILL_US),
        false => (130_000_000, command_us + 60, command_us + REFILL_US + 60),
    };
    let refill = (begin_us, Some(command_us), end_us);
    span("refill", refill, fills(from_us, command_us + REFILL_US));
    samples
}

/// A fixture run: both arms over the simulated rig, with [`sampled`] as the arm "none"'s samples, so that its end states the spans a run's driver counts from that text. `abandon_us` abandons the capture tenure's pass at that reading.
fn run_abandoned(abandon_us: Option<u64>) -> Run {
    Run::sampled(abandon_us, sampled())
}

/// A fixture run whose capture pass runs to its end ([`run_abandoned`]).
fn run() -> Run {
    run_abandoned(None)
}

/// [`WHOLE`] preserves the published text of a complete two-arm run for reuse across cases.
static WHOLE: LazyLock<String> = LazyLock::new(|| {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    std::fs::read_to_string(run.state.path().join(RECORD)).unwrap()
});

fn whole() -> Value {
    serde_json::from_str(&WHOLE).unwrap()
}

/// The fixture's record states what a run's end forms from the arm "none"'s samples: the five closed phases' entries under `spans`, each with the count of its rows and its length, and the saturation span. The entries carry the seven lines of [`NONE`]: a hit and an acknowledged fill in `steady`, hits in `saturation`, one acknowledged fill for each key below the population in `load` and in `refill` and no other row there, a hit in `restart`, and a `restart` and a `refill` span no shorter than the two recovery figures. Both capture spans state hits, which the capture tenure sampled over the simulated rig.
#[test]
fn the_fixture_s_record_states_the_spans_its_end_counted_from_the_arm_none_s_samples() {
    let whole = whole();
    let entry = |phase: &str, length_us: u64, counts: [u64; 2]| {
        json!({
            "phase": phase, "length_us": length_us, "completed": counts[0], "hits": counts[1],
            "refused": 0, "failed": 0, "fills_refused": 0, "fills_failed": 0,
        })
    };
    let stated = json!([
        entry("load", 10_000, [8, 0]),
        entry("steady", 2_000_000, [4, 2]),
        entry("saturation", 1_000_000, [2, 2]),
        entry("restart", 120_000_050, [1, 1]),
        entry("refill", REFILL_US + 100, [8, 0]),
    ]);
    assert_eq!(whole["spans"], stated, "{whole}");
    assert!(whole["spans"][3]["length_us"].as_u64() >= Some(FIRST_HIT_US));
    assert!(whole["spans"][4]["length_us"].as_u64() >= Some(REFILL_US));
    assert_eq!(whole["first_recovered_hit"], json!(60.250999), "{whole}");
    assert_eq!(whole["refill_time"], json!(412.5), "{whole}");
    let saturation = &whole["saturation"];
    let counted = (&saturation["completed"], &saturation["hits"]);
    assert_eq!(counted, (&json!(2), &json!(2)), "{whole}");
    assert_eq!(saturation["length_us"], 1_000_000, "{whole}");
    let capture = whole["capture"]["spans"].as_array().expect("the spans");
    let phases: Vec<&Value> = capture.iter().map(|span| &span["phase"]).collect();
    assert_eq!(phases, ["steady", "saturation"], "{whole}");
    for span in capture {
        assert!(span["hits"].as_u64() >= Some(1), "{span}");
    }
    assert_eq!(checked(holding().path()).0, 0, "the checker reads it");
}

/// Each case can modify its copy of [`WHOLE`] independently.
fn holding() -> Dir {
    let state = Dir::new();
    std::fs::write(state.path().join(RECORD), &*WHOLE).unwrap();
    state
}

/// The variables of the case for the run of `measure_tests` in `state`, with `cycle` as the cycle.
fn variables(state: &Path, cycle: &str) -> impl Fn(&str) -> Option<OsString> {
    let state = state.to_owned();
    let cycle = cycle.to_owned();
    move |name| match name {
        "KESTRIKE_CELL_RUN" => Some("made-run-1".into()),
        "KESTRIKE_CELL_CYCLE" => Some(cycle.clone().into()),
        "KESTRIKE_CELL_STATE" => Some(state.clone().into()),
        _ => None,
    }
}

/// The case over the state directory `state`: its exit, and the object of its one `RESULT` line, or `None` where it printed nothing. Whatever it printed is that one line, a line feed ahead of the tag and one behind the object.
fn checked(state: &Path) -> (i32, Option<Value>) {
    checked_under(&variables(state, "1"))
}

fn checked_under(var: &dyn Fn(&str) -> Option<OsString>) -> (i32, Option<Value>) {
    let mut out = Vec::new();
    let exit = judged_as(var, "made", &mut out);
    let out = String::from_utf8(out).unwrap();
    if out.is_empty() {
        return (exit, None);
    }
    let object = (out.strip_prefix("\nRESULT ")).and_then(|line| line.strip_suffix('\n'));
    let object = object.unwrap_or_else(|| panic!("one RESULT line: {out:?}"));
    assert!(!object.contains('\n'), "{out:?}");
    (exit, Some(serde_json::from_str(object).unwrap()))
}

/// A run that ended with exit 0, no cut and a relayed line of every row each arm owes reads `ok`: the result states the word, the reason code and the format version of the record's second open, the restart's, the first recovered hit in whole milliseconds, rounded down, and the refill time in seconds. The record states for each arm the ids it relayed, the two recovery lines among the arm "none"'s, and the ids it owes. The simulated rig's restart opens cold behind a file it does not load, with another reason code than the load's and the refill's opens, so the code names which open the case read. The object holds the six members and no other.
#[test]
fn a_whole_run_reads_ok_with_its_restart_open_and_its_two_figures() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 10), "both arms");
    let record = published(&inputs, ended);
    let arms = json!({
        "none": arm_stated(None, &NONE_IDS, Some(&OWED_NONE)),
        "capture": arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE)),
    });
    assert_eq!(record["arms"], arms);
    let restart = &run.none.opens[1];
    let code = restart.reason_code.as_str();
    assert_eq!((restart.open, code), (Opened::Cold, "Unloadable"));
    let others = [&run.none.opens[0], &run.none.opens[2]];
    assert!(others.iter().all(|open| open.reason_code == "Open"));
    assert_eq!(record["opens"][1], restart.json());

    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    let expected = json!({
        "ok": true,
        "open": "cold",
        "reason_code": "Unloadable",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "first_hit_ms": 60250,
        "refill_s": 412.5,
    });
    assert_eq!((exit, &result), (0, &expected));
    let mut members: Vec<&str> = result
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut six = MEMBERS.to_vec();
    members.sort_unstable();
    six.sort_unstable();
    assert_eq!(members, six);
}

/// The arm "none"'s lines of a run that relayed one of its five rows, `hit-throughput`, beside its two recovery lines.
const ONE_ROW: [&str; 3] = [NONE[2], NONE[5], NONE[6]];

/// `ok` reads the ids each arm relayed against the ids it owes: the arm "none" of this record relayed one of its five rows, `hit-throughput`, beside its two recovery lines, and the capture arm all three of its own, so the run reads `judged:lines`, though it ended with exit 0, no cut and a line of each arm. The judge drops a percentile with too few counted samples and still exits 0, so such a run is one a count of lines cannot tell from a whole one.
#[test]
fn a_run_whose_arm_none_relayed_one_of_its_five_rows_reads_judged_lines() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge_with(&inputs, &ONE_ROW, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let targets: Vec<String> = (ended.measures.iter())
        .map(|line| {
            let line = line.strip_prefix("MEASURE ").expect("a measure");
            let measure: Value = serde_json::from_str(line).unwrap();
            measure["target"].as_str().expect("a target").to_owned()
        })
        .collect();
    let relayed = |rows: &[&str], suffix: &str| -> Vec<String> {
        let rows = rows.iter().map(|row| format!("made.{row}{suffix}"));
        rows.filter(|row| targets.contains(row)).collect()
    };
    assert_eq!(relay::NONE.len(), 5);
    assert_eq!(relayed(&relay::NONE, ""), ["made.hit-throughput"]);
    assert_eq!(relayed(&CAPTURED, SUFFIX).len(), CAPTURED.len());
    let record = published(&inputs, ended);
    assert_eq!(record["measures"], 6, "a count of lines");
    assert_eq!((&record["exit"], &record["cut"]), (&json!(0), &Value::Null));
    let relayed = [
        "made.hit-throughput",
        "made.first-recovered-hit",
        "made.refill-time",
    ];
    let arms = json!({
        "none": arm_stated(None, &relayed, Some(&OWED_NONE)),
        "capture": arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE)),
    });
    assert_eq!(record["arms"], arms);
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (exit, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("judged:lines"))
    );
}

/// A capture arm that relayed two of its three rows reads `judged:lines` beside an arm "none" that relayed all five of its own: the capture judge of this run printed no line of `hit-latency-p99`.
#[test]
fn a_run_whose_capture_arm_relayed_two_of_its_three_rows_reads_judged_lines() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    let two: Vec<&str> = (CAPTURE_LINES.iter().copied())
        .filter(|line| !line.contains("made.hit-latency-p99\""))
        .collect();
    stand_in(&inputs, &two, 0);
    let lines: String = NONE.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(inputs.state.join("none.out"), lines).unwrap();
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 9), "both arms");
    let record = published(&inputs, ended);
    let relayed = [OWED_CAPTURE[0], OWED_CAPTURE[2]];
    assert_eq!(
        record["arms"]["capture"],
        arm_stated(None, &relayed, Some(&OWED_CAPTURE))
    );
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (exit, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("judged:lines"))
    );
}

/// `judged` requires `targets_sha256` to be null for `baseline` and a digest string for `candidate`. For `baseline`, `kind` determines each arm's ordered `owed` ids. Missing relayed rows yield `judged:lines`; a class/digest mismatch, a missing `targets_sha256` field, or an `owed` mismatch causes exit 1 without a `RESULT` line.
#[test]
fn a_record_with_no_targets_file_owes_the_rows_of_its_kind_whatever_owed_it_states() {
    let dir = Dir::new();
    let state = dir.path();
    let read = |record: &Value| {
        std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
        let (exit, result) = checked(state);
        let stated = |result: Value| (result["ok"].clone(), result["reason_code"].clone());
        (exit, result.map(stated))
    };
    let missing = (0, Some((json!(false), json!("judged:lines"))));
    let two: Vec<&str> = (CAPTURE_LINES.iter().copied())
        .filter(|line| !line.contains("made.hit-latency-p99\""))
        .collect();
    let runs: [(&str, &[&str], &[&str]); 2] =
        [("none", &ONE_ROW, &CAPTURE_LINES), ("capture", &NONE, &two)];
    for (arm, none, capture) in runs {
        let run = run();
        let inputs = inputs(run.state.path(), false);
        stand_in(&inputs, capture, 0);
        let lines: String = none.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(inputs.state.join("none.out"), lines).unwrap();
        let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
        let stated = (&record["targets_sha256"], &record["class"]);
        assert_eq!(stated, (&Value::Null, &json!("baseline")), "{arm}");
        assert_eq!(read(&record), missing, "{arm}: the record as published");

        let owed = record["arms"][arm]["owed"]
            .as_array()
            .expect("the owed ids");
        let targets = record["arms"][arm]["targets"].as_array().unwrap();
        let relayed: Vec<Value> = (owed.iter().filter(|id| targets.contains(id)))
            .cloned()
            .collect();
        assert!(!relayed.is_empty() && relayed.len() < owed.len(), "{arm}");
        let turned: Vec<Value> = owed.iter().rev().cloned().collect();
        let more: Vec<Value> = (owed.iter().cloned())
            .chain([json!("made.origin-load")])
            .collect();
        for (what, other) in [
            ("the relayed ids", relayed),
            ("no id", Vec::new()),
            ("another order", turned),
            ("one id more", more),
        ] {
            let mut shortened = record.clone();
            shortened["arms"][arm]["owed"] = other.into();
            assert_eq!(read(&shortened), (1, None), "{arm}: {what}");
        }

        let digest = json!("b".repeat(64));
        for (what, sha256, class) in [
            ("no targets_sha256", None, "baseline"),
            ("a number", Some(json!(7)), "baseline"),
            ("a truth", Some(json!(false)), "baseline"),
            ("a candidate with no digest", Some(Value::Null), "candidate"),
            ("a baseline with a digest", Some(digest), "baseline"),
        ] {
            let mut other = record.clone();
            other["class"] = class.into();
            let members = other.as_object_mut().unwrap();
            match sha256 {
                Some(sha256) => members.insert("targets_sha256".to_owned(), sha256),
                None => members.remove("targets_sha256"),
            };
            assert_eq!(read(&other), (1, None), "{arm}: {what}");
        }
        assert_eq!(read(&record), missing, "{arm}: the record once more");
    }
}

/// With a targets file an arm owes the ids of the rows its copy of the file holds. The arm "none"'s copy of this file holds two rows and the capture arm's two, and each stand-in judge prints the lines of the rows it is asked, as the judge does: a run whose arm "none" relayed both reads `ok`, though it relayed none of its three other measures, and a run whose arm "none" relayed one of the two reads `judged:lines`. An arm's owed list is held to the rows that arm can owe: a record whose capture arm owes a row of the arm with no pass, whose arm "none" owes a row under the capture suffix, or that states one row twice is refused.
#[test]
fn a_run_with_a_targets_file_owes_the_rows_of_each_arm_s_copy() {
    const ROWS: &str = r#"{"kind": "made", "targets": [
 {"id": "made.hit-latency-p50", "value": 0.3},
 {"id": "made.hit-throughput", "value": 9},
 {"id": "made.hit-latency-p50-capture", "value": 0.4},
 {"id": "made.hit-throughput-capture", "value": 8}
]}"#;
    let run = run();
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), ROWS).unwrap();
    let owed = (
        [OWED_NONE[0], OWED_NONE[2]],
        [OWED_CAPTURE[0], OWED_CAPTURE[2]],
    );
    let asked = [CAPTURE_LINES[0], CAPTURE_LINES[4]];

    judge_of(&inputs, &[NONE[0], NONE[2]], &asked, 0);
    let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    let arms = json!({
        "none": arm_stated(None, &owed.0, Some(&owed.0)),
        "capture": arm_stated(None, &owed.1, Some(&owed.1)),
    });
    assert_eq!(record["arms"], arms);
    assert_eq!(record["measures"], 4, "a line of each row asked");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!((exit, &result["ok"]), (0, &json!(true)), "both rows");
    let name = run.state.path().join(RECORD);
    for arm in ["none", "capture"] {
        let mut emptied = record.clone();
        emptied["arms"][arm]["owed"] = json!([]);
        std::fs::write(&name, format!("{emptied}\n")).unwrap();
        let read = checked(run.state.path());
        assert_eq!(read, (1, None), "{arm}: printed with no owed row");
    }
    std::fs::write(&name, format!("{record}\n")).unwrap();
    assert_eq!(checked(run.state.path()).0, 0, "the record as published");
    let owing = |arm: &str, ids: &[&str]| {
        let mut other = record.clone();
        other["arms"][arm]["owed"] = json!(ids);
        std::fs::write(&name, format!("{other}\n")).unwrap();
        checked(run.state.path()).0
    };
    let (none, capture) = (owed.0, owed.1);
    assert_eq!(owing("capture", &capture), 0, "the rows of its copy");
    let fill = [capture[0], capture[1], "made.fill-throughput"];
    assert_eq!(owing("capture", &fill), 1, "a row of the arm with no pass");
    let suffixed = [none[0], none[1], capture[0]];
    assert_eq!(
        owing("none", &suffixed),
        1,
        "a row under the capture suffix"
    );
    let twice = [capture[0], capture[1], capture[0]];
    assert_eq!(owing("capture", &twice), 1, "one row twice");
    assert_eq!(owing("none", &[none[0], "made.refill-time"]), 1);
    std::fs::write(&name, format!("{record}\n")).unwrap();

    judge_of(&inputs, &[NONE[2]], &asked, 0);
    let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    assert_eq!(
        record["arms"]["none"],
        arm_stated(None, &owed.0[1..], Some(&owed.0))
    );
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (exit, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("judged:lines")),
        "one of the two rows"
    );
}

/// A run whose record states a cut reads `judged:cut`, and so does one whose record states an exit other than 0 with no cut, here a refused judge of the arm "none", whose result still states the restart's open. A run cut ahead of its first open states no open.
#[test]
fn a_run_with_a_cut_or_an_exit_other_than_0_reads_judged_cut() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let ended = run.ended(&inputs, Err("the bind: refused".to_owned()), true);
    let record = published(&inputs, ended);
    assert_eq!(
        (&record["exit"], &record["cut"]),
        (&json!(1), &json!("the bind: refused"))
    );
    let cut = json!({
        "ok": false, "open": null, "reason_code": "judged:cut", "format_version": null,
        "first_hit_ms": null, "refill_s": null,
    });
    assert_eq!(checked(run.state.path()), (0, Some(cut)));

    std::fs::write(&inputs.top, "#!/bin/sh\nexit 3\n").unwrap();
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let record = published(&inputs, ended);
    assert_eq!((&record["exit"], &record["cut"]), (&json!(1), &Value::Null));
    assert_eq!(record["arms"]["none"]["withheld"], "judge");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (exit, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("judged:cut"))
    );
    assert_eq!(
        result["open"], "cold",
        "the run's opens stand in a record with no verdict"
    );
}

/// A run whose capture lines were withheld under the 95 percent rule reads `judged:capture-withheld`, with the arm "none"'s figures and the restart's open as the record states them.
#[test]
fn a_run_whose_capture_lines_the_share_rule_withheld_reads_judged_capture_withheld() {
    let mut run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let span = &mut run.capture.spans[1];
    span.flight.in_flight_us = (span.length_us * 95).div_ceil(100) - 1;
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let record = published(&inputs, ended);
    assert_eq!((&record["exit"], &record["cut"]), (&json!(0), &Value::Null));
    assert_eq!(
        record["arms"]["capture"],
        arm_stated(Some("share"), &[], Some(&OWED_CAPTURE))
    );
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    let stated = (&result["ok"], &result["reason_code"], &result["open"]);
    assert_eq!(
        (exit, stated),
        (
            0,
            (
                &json!(false),
                &json!("judged:capture-withheld"),
                &json!("cold")
            )
        )
    );
    assert_eq!(
        (&result["first_hit_ms"], &result["refill_s"]),
        (&json!(60250), &json!(412.5))
    );
}

/// A run that lacks the capture arm's lines for another cause than the share rule reads `judged:lines`: a capture judge that refused, and a pass that ended early, whose word is `cut` while the record's own `cut` is null.
#[test]
fn a_run_that_lacks_an_arm_s_lines_for_another_cause_reads_judged_lines() {
    let refused = run();
    let early = run_abandoned(Some(FIRST_US + 600_000));
    for (run, status, word) in [(&refused, 3, "judge"), (&early, 0, "cut")] {
        let inputs = inputs(run.state.path(), false);
        judge(&inputs, status);
        let ended = run.ended(&inputs, Ok(&run.none), true);
        let record = published(&inputs, ended);
        assert_eq!(
            (&record["exit"], &record["cut"]),
            (&json!(0), &Value::Null),
            "{word}"
        );
        assert_eq!(record["arms"]["capture"]["withheld"], word);
        let (exit, result) = checked(run.state.path());
        let result = result.expect("a RESULT line");
        let stated = (&result["ok"], &result["reason_code"]);
        assert_eq!(
            (exit, stated),
            (0, (&json!(false), &json!("judged:lines"))),
            "{word}"
        );
        assert_eq!(result["first_hit_ms"], 60250, "{word}");
    }
}

/// The result's `open` is the word of the record's second open, whichever of the three it reads, with that open's reason code where `ok` is true. A record with one open states null for the word, the code and the version, and an open of another word is refused.
#[test]
fn the_result_states_the_word_of_the_record_s_second_open_or_null() {
    let record = whole();
    let resulted = |record: &Value| resulted(&record.to_string(), ("made-run-1", 1), "made");
    for word in ["warm", "cold", "refused"] {
        let mut stated = record.clone();
        stated["opens"][1]["open"] = word.into();
        stated["opens"][1]["reason_code"] = "made".into();
        let result = resulted(&stated).unwrap();
        let read = (&result["ok"], &result["open"], &result["reason_code"]);
        assert_eq!(read, (&json!(true), &json!(word), &json!("made")));
    }
    let mut other = record.clone();
    other["opens"][1]["open"] = "lukewarm".into();
    assert!(resulted(&other).is_err());
    let mut one = record.clone();
    one["opens"].as_array_mut().unwrap().truncate(1);
    let result = resulted(&one).unwrap();
    let read = ["open", "reason_code", "format_version"].map(|member| &result[member]);
    assert_eq!((&result["ok"], read), (&json!(true), [&Value::Null; 3]));
    let mut versioned = record.clone();
    versioned["opens"][1]["format_version"] = 7.into();
    assert_eq!(resulted(&versioned).unwrap()["format_version"], 7);
}

/// The checker requires `opens[1].format_version` to be a `u16`, the type the cell's `check` prints. If the member is missing or is no `u16`, the checker exits with status 1 and prints no `RESULT` line.
#[test]
fn a_second_open_whose_format_version_is_no_u16_is_refused() {
    let dir = holding();
    let state = dir.path();
    let record = whole();
    let versioned = |version: Option<Value>| {
        let mut record = record.clone();
        let open = record["opens"][1].as_object_mut().unwrap();
        match version {
            Some(version) => open.insert("format_version".to_owned(), version),
            None => open.remove("format_version"),
        };
        std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
        let read = resulted(&record.to_string(), ("made-run-1", 1), "made");
        (read, checked(state))
    };
    for version in [0, 7, u16::MAX] {
        let (read, (exit, result)) = versioned(Some(version.into()));
        assert_eq!(read.unwrap()["format_version"], version);
        let result = result.expect("a RESULT line");
        assert_eq!((exit, &result["format_version"]), (0, &json!(version)));
    }
    let refused = [
        Some(json!("7")),
        Some(Value::Null),
        Some(json!(-1)),
        Some(json!(7.5)),
        Some(json!(7.0)),
        Some(json!(65536)),
        Some(json!({})),
        None,
    ];
    for version in refused {
        let (read, checked) = versioned(version.clone());
        assert!(read.is_err(), "{version:?}: {read:?}");
        assert_eq!(checked, (1, None), "{version:?}");
    }
}

/// The reasons stand in one order, read from records of a whole run with one member changed: a cut with exit 0 reads `judged:cut`, beside the word `share` as well, and so does an exit other than 0, alone with both arms printed or beside that word; the arm "none" withheld with exit 0 reads `judged:lines`, whatever its word, as the capture arm does; and the word `share` of the capture arm beside a withheld arm "none" reads `judged:capture-withheld`. An arm that relayed no line of a row it owes reads `judged:lines`, and a cut, an exit other than 0 and the word `share` each stand ahead of it.
#[test]
fn a_cut_or_an_exit_comes_ahead_of_the_share_rule_and_that_ahead_of_a_missing_line() {
    let whole = whole();
    let withheld = |word: &str| arm_stated(Some(word), &[], Some(&OWED_CAPTURE));
    let unrelayed = |word: &str| arm_stated(Some(word), &[], Some(&OWED_NONE));
    // The arm "none" with one of its five rows, and the capture arm with two of its three.
    let one_row = arm_stated(None, &NONE_IDS[2..], Some(&OWED_NONE));
    let two_rows = arm_stated(None, &OWED_CAPTURE[1..], Some(&OWED_CAPTURE));
    let reason = |change: &dyn Fn(&mut Value)| {
        let mut record = whole.clone();
        change(&mut record);
        recounted(&mut record, &whole["measures"]);
        if record["arms"]["none"]["targets"] == json!([]) {
            record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
        }
        let result = resulted(&record.to_string(), ("made-run-1", 1), "made").unwrap();
        (result["ok"].clone(), result["reason_code"].clone())
    };
    assert_eq!(reason(&|_| {}), (json!(true), json!("Unloadable")));
    let cut = reason(&|record| record["cut"] = "capture-end".into());
    assert_eq!(cut, (json!(false), json!("judged:cut")));
    let exit_alone = reason(&|record| record["exit"] = 1.into());
    assert_eq!(exit_alone, (json!(false), json!("judged:cut")));
    let exit = reason(&|record| {
        record["exit"] = 1.into();
        record["arms"]["capture"] = withheld("share");
    });
    assert_eq!(exit, (json!(false), json!("judged:cut")));
    let cut_share = reason(&|record| {
        record["cut"] = "capture-end".into();
        record["arms"]["capture"] = withheld("share");
    });
    assert_eq!(cut_share, (json!(false), json!("judged:cut")));
    let none = reason(&|record| record["arms"]["none"] = unrelayed("lines"));
    assert_eq!(none, (json!(false), json!("judged:lines")));
    let none_share = reason(&|record| record["arms"]["none"] = unrelayed("share"));
    assert_eq!(none_share, (json!(false), json!("judged:lines")));
    let both = reason(&|record| {
        record["arms"]["none"] = unrelayed("lines");
        record["arms"]["capture"] = withheld("share");
        record["capture"]["spans"][1]["in_flight_us"] = 0.into();
    });
    assert_eq!(both, (json!(false), json!("judged:capture-withheld")));

    let missing = reason(&|record| record["arms"]["none"] = one_row.clone());
    assert_eq!(missing, (json!(false), json!("judged:lines")));
    let missing = reason(&|record| record["arms"]["capture"] = two_rows.clone());
    assert_eq!(missing, (json!(false), json!("judged:lines")));
    let cut_missing = reason(&|record| {
        record["cut"] = "capture-end".into();
        record["arms"]["none"] = one_row.clone();
    });
    assert_eq!(cut_missing, (json!(false), json!("judged:cut")));
    let exit_missing = reason(&|record| {
        record["exit"] = 1.into();
        record["arms"]["capture"] = two_rows.clone();
    });
    assert_eq!(exit_missing, (json!(false), json!("judged:cut")));
    let share_missing = reason(&|record| {
        record["arms"]["none"] = one_row.clone();
        record["arms"]["capture"] = withheld("share");
        record["capture"]["spans"][1]["in_flight_us"] = 0.into();
    });
    assert_eq!(
        share_missing,
        (json!(false), json!("judged:capture-withheld"))
    );
    // An id relayed beside the rows an arm owes takes nothing from it, and the order of the relayed ids does not count.
    let more = reason(&|record| {
        let mut ids: Vec<&str> = NONE_IDS.iter().rev().copied().collect();
        ids.push("made.origin-load");
        record["arms"]["none"] = arm_stated(None, &ids, Some(&OWED_NONE));
        record["measures"] = 11.into();
    });
    assert_eq!(more, (json!(true), json!("Unloadable")));
}

/// States as `record`'s `measures` the count of the target ids its two arms state as relayed, as a run's end counts the lines it relays, where `measures` still reads `stood`, the count the record stated ahead of a case's change: a case that changes an arm's relayed ids changes the count of lines with them, and a case that states a count of its own keeps it.
fn recounted(record: &mut Value, stood: &Value) {
    if record.get("measures") != Some(stood) {
        return;
    }
    let ids = |arm: &str| {
        record["arms"][arm]["targets"]
            .as_array()
            .map_or(0, Vec::len)
    };
    record["measures"] = (ids("none") + ids("capture")).into();
}

/// `changed` uses the published record's newline-terminated JSON format, with the count of lines brought to the changed arms' relayed ids ([`recounted`]). It returns the checker's exit code and the `RESULT` line's `(ok, reason_code)` pair, or `None` for the pair if the checker emits no line.
fn changed(state: &Path, change: &dyn Fn(&mut Value)) -> (i32, Option<(Value, Value)>) {
    let mut record = whole();
    let stood = record["measures"].clone();
    change(&mut record);
    recounted(&mut record, &stood);
    std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
    let (exit, result) = checked(state);
    let read = |result: Value| (result["ok"].clone(), result["reason_code"].clone());
    (exit, result.map(read))
}

/// For an exit-0 record, the checker requires `measures` to be an unsigned JSON integer equal to the number of target ids the two arms list under `targets`: the measure case counts the lines it relays, and each states one id. A count below the ids is refused, and so is a count above them, eleven beside ten ids, where ten beside ten stands.
#[test]
fn a_record_of_exit_0_whose_measures_is_not_the_count_of_its_relayed_ids_is_refused() {
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    let withheld = |word: &str| arm_stated(Some(word), &[], Some(&OWED_CAPTURE));
    let unrelayed = |word: &str| arm_stated(Some(word), &[], Some(&OWED_NONE));
    assert_eq!(
        (&whole["exit"], &whole["measures"]),
        (&json!(0), &json!(10))
    );
    let arms = json!({
        "none": arm_stated(None, &NONE_IDS, Some(&OWED_NONE)),
        "capture": arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE)),
    });
    assert_eq!(whole["arms"], arms);
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");
    for lines in [0, 1, 2, 9] {
        let short = changed(state, &|record| record["measures"] = lines.into());
        assert_eq!(short, (1, None), "{lines} lines beside ten relayed ids");
    }
    let more = changed(state, &|record| record["measures"] = 11.into());
    assert_eq!(more, (1, None), "a line more than the relayed ids");
    let ten = changed(state, &|record| record["measures"] = 10.into());
    assert_eq!(ten, ok, "ten lines beside ten relayed ids");
    let missing = (0, Some((json!(false), json!("judged:lines"))));
    let sparse = |lines: u64| {
        changed(state, &|record| {
            record["arms"]["none"] = arm_stated(None, &NONE_IDS[4..], Some(&OWED_NONE));
            record["measures"] = lines.into();
        })
    };
    assert_eq!(sparse(6), missing, "six lines beside three ids an arm");
    assert_eq!(sparse(5), (1, None), "five lines beside three ids an arm");
    assert_eq!(sparse(7), (1, None), "seven lines beside three ids an arm");

    let share = (0, Some((json!(false), json!("judged:capture-withheld"))));
    let one_arm = |lines: u64| {
        changed(state, &|record| {
            record["arms"]["capture"] = withheld("share");
            record["capture"]["spans"][1]["in_flight_us"] = 0.into();
            record["measures"] = lines.into();
        })
    };
    for lines in [0, 1, 6, 8] {
        let short = one_arm(lines);
        assert_eq!(short, (1, None), "{lines} lines beside one arm's seven ids");
    }
    assert_eq!(one_arm(7), share, "the arm none's seven lines alone");
    let no_line = changed(state, &|record| {
        record["arms"]["none"] = unrelayed("lines");
        record["arms"]["capture"] = withheld("share");
        record["capture"]["spans"][1]["in_flight_us"] = 0.into();
        record["measures"] = 0.into();
        record["verdict"] = "none".into();
        record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
    });
    assert_eq!(no_line, share, "an end with no line and no printed arm");

    let unread = [
        Some(json!("6")),
        Some(Value::Null),
        Some(json!(-1)),
        Some(json!(6.5)),
        Some(json!(6.0)),
        None,
    ];
    for count in unread {
        let stated = changed(state, &|record| {
            let members = record.as_object_mut().unwrap();
            match &count {
                Some(count) => members.insert("measures".to_owned(), count.clone()),
                None => members.remove("measures"),
            };
        });
        assert_eq!(stated, (1, None), "{count:?}");
    }
}

/// For the exit-0 record with printed arms, the checker requires null `teardown`, `unstopped`, `release`, `judge`, `limit`, `undelivered` and `verdict`. It accepts an absent or null `unsynced`. It requires a `kernel_read` that is a text and a count of 0 hits reported from draining in each of the five phases.
#[test]
fn a_record_of_exit_0_with_a_failure_mark_is_refused() {
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    assert_eq!(whole["exit"], 0);
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");
    let marked = |mark: &str, value: Option<Value>| {
        changed(state, &|record| {
            let members = record.as_object_mut().unwrap();
            match &value {
                Some(value) => members.insert(mark.to_owned(), value.clone()),
                None => members.remove(mark),
            };
        })
    };
    for mark in [
        "teardown",
        "unstopped",
        "release",
        "judge",
        "limit",
        "undelivered",
        "verdict",
    ] {
        assert_eq!(whole.get(mark), Some(&Value::Null), "{mark}");
        for value in [Some(json!("made")), Some(json!(false)), None] {
            assert_eq!(marked(mark, value.clone()), (1, None), "{mark}: {value:?}");
        }
        assert_eq!(marked(mark, Some(Value::Null)), ok, "{mark}: null");
    }
    assert_eq!(whole.get("unsynced"), None, "a sealed record of exit 0");
    for value in [json!("WouldBlock"), json!(false)] {
        let unsynced = marked("unsynced", Some(value.clone()));
        assert_eq!(unsynced, (1, None), "unsynced: {value}");
    }
    assert_eq!(marked("unsynced", Some(Value::Null)), ok, "a null unsynced");
    assert_eq!(marked("unsynced", None), ok, "the whole record again");
    // The cell's merge refuses an exit of 0 beside two more members: a read of the kernel node that is null, and a hit that a phase reported from draining.
    assert!(whole["kernel_read"].is_string(), "{}", whole["kernel_read"]);
    for value in [
        Some(Value::Null),
        None,
        Some(json!(false)),
        Some(json!(7)),
        Some(json!(["ok"])),
        Some(json!({"read": "ok"})),
    ] {
        let unread = marked("kernel_read", value.clone());
        assert_eq!(unread, (1, None), "kernel_read: {value:?}");
    }
    let labelled = marked("kernel_read", Some(json!("another label")));
    assert_eq!(labelled, ok, "kernel_read: a text of its own");
    let cut = changed(state, &|record| {
        record["exit"] = 1.into();
        record["kernel_read"] = Value::Null;
    });
    let cut_read = (0, Some((json!(false), json!("judged:cut"))));
    assert_eq!(cut, cut_read, "kernel_read: null beside exit 1");
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let counts = &whole["gets_reported_from_draining"][phase];
        assert_eq!(counts["hit"], 0, "{phase}");
        let hit = changed(state, &|record| {
            record["gets_reported_from_draining"][phase]["hit"] = json!(1);
        });
        assert_eq!(hit, (1, None), "{phase}: a hit reported from draining");
        let uncounted = changed(state, &|record| {
            let counts = record["gets_reported_from_draining"][phase].as_object_mut();
            counts.unwrap().remove("hit");
        });
        assert_eq!(uncounted, (1, None), "{phase}: no count of hits");
    }
    assert_eq!(changed(state, &|_| {}), ok, "the whole record once more");
}

/// A failed seal preserves both arms' members, the `printed` flags and the ids among them, even though the record reports zero `measures`. The checker accepts the exit-1 record with `reason_code` `judged:cut` and rejects the same record with exit 0.
#[test]
fn a_failed_seal_s_record_reads_judged_cut_and_is_refused_with_exit_0() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 10), "both arms");
    let mut printed = Vec::new();
    let exit = finished_sealed(&inputs, ended, false, &mut printed, || {});
    let name = run.state.path().join(RECORD);
    assert!(exit == 1 && !name.exists(), "a seal that published nothing");
    let printed = String::from_utf8(printed).unwrap();
    let text = printed.strip_prefix("\nRECORD ").expect("the record alone");
    let mut record: Value = serde_json::from_str(text).unwrap();
    let stated = ["exit", "measures", "cut"].map(|member| record[member].clone());
    assert_eq!(stated, [json!(1), json!(0), Value::Null]);
    assert!(record["unsynced"].is_string(), "{record}");
    let arms = json!({
        "none": arm_stated(None, &NONE_IDS, Some(&OWED_NONE)),
        "capture": arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE)),
    });
    assert_eq!(record["arms"], arms);

    std::fs::write(&name, text).unwrap();
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (exit, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("judged:cut"))
    );
    assert_eq!(result["open"], "cold", "the run's opens stand");

    record["exit"] = 0.into();
    std::fs::write(&name, format!("{record}\n")).unwrap();
    assert_eq!(checked(run.state.path()), (1, None), "with exit 0");
}

/// A run whose standard output refused its lines reads `judged:cut`: the measure case publishes its record ahead of the lines' delivery and, where a write of them fails, publishes it once more with exit 1 and the error's kind under `undelivered`, so the record of a command that ended with status 1 and delivered no output does not read `ok`. That second record keeps its `arms` and its `seen` as the first stated them, both arms printed and both events seen beside their figures, and `RESULT` states both recovery figures as null for it: a record whose exit is not 0 restates none. The record's `undelivered` is held to null or a text.
#[test]
fn a_run_whose_lines_were_not_delivered_reads_judged_cut() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 10), "both arms");
    let exit = finished_sealed(&inputs, ended, true, &mut Refusing, || {});
    assert_eq!(exit, 1, "the command's status");
    let text = std::fs::read_to_string(run.state.path().join(RECORD)).unwrap();
    let record: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (&record["exit"], &record["undelivered"], &record["cut"]),
        (&json!(1), &json!("BrokenPipe"), &Value::Null)
    );
    let both = json!({"first_recovered_hit": true, "refill_time": true});
    assert_eq!(record["seen"], both, "premise: the repair keeps seen");
    assert!(record["first_recovered_hit"].is_number() && record["refill_time"].is_number());
    let printed = ["none", "capture"].map(|arm| &record["arms"][arm]["printed"]);
    assert_eq!(printed, [&json!(true); 2], "premise: and its arms");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (exit, &result["ok"], &result["reason_code"]),
        (0, &json!(false), &json!("judged:cut"))
    );
    assert_eq!(
        (&result["first_hit_ms"], &result["refill_s"]),
        (&Value::Null, &Value::Null),
        "no recovery figure of a record whose exit is not 0"
    );

    for (what, stated) in [
        ("a number", Some(json!(1))),
        ("a truth", Some(json!(true))),
        ("no member", None),
    ] {
        let mut other = record.clone();
        let members = other.as_object_mut().unwrap();
        match stated {
            Some(stated) => members.insert("undelivered".to_owned(), stated),
            None => members.remove("undelivered"),
        };
        let read = resulted(&other.to_string(), ("made-run-1", 1), "made");
        assert!(read.is_err(), "{what}: {read:?}");
    }
}

/// Each recovery figure of the record is a whole count of microseconds from 0 to 2^32 seconds: the whole microseconds nearest to it, over 10^6, give back the stated number. The measure case states a figure of at most six places behind its point, or a whole number, and each such figure passes and is restated: six places, a whole number of seconds, six places directly below 2^32, the bound itself as the record states it, and one microsecond, which the record's writer states with an exponent. A figure of more places is refused, where its nearest microsecond would restate a first hit of 1 ms from a figure below it or a refill of 2 s from one below it. The refusal holds for both figures, at exit 1 as at exit 0, and beside a flag of false or null, where the figure is not restated at all. The entries of `restart` and `refill` state a length that covers each figure here.
#[test]
fn a_recovery_figure_that_is_no_whole_count_of_microseconds_is_refused() {
    let source = include_str!("judged.rs");
    let usage = "Exit 1 as well, at every exit and whatever seen states, for a record whose first_recovered_hit or refill_time\nis a number that is no time from 0 to 4294967296 seconds, the most the measure case states, or is no whole\ncount of microseconds: the measure case states a figure of at most six places behind its point, and a figure\nof more places would be rounded into the next millisecond of first_hit_ms or the next second of refill_s.";
    assert_eq!(source.matches(usage).count(), 1, "the usage text");

    let whole = whole();
    let covered = |record: &mut Value| {
        for at in [3, 4] {
            record["spans"][at]["length_us"] = u64::MAX.into();
        }
    };
    let figures = |first: Value, refill: Value| {
        let mut record = whole.clone();
        (record["first_recovered_hit"], record["refill_time"]) = (first, refill);
        covered(&mut record);
        let read = |result: Value| (result["first_hit_ms"].clone(), result["refill_s"].clone());
        resulted(&record.to_string(), ("made-run-1", 1), "made").map(read)
    };
    let most = relay::MOST_S;
    assert_eq!(most, 1 << 32, "the relay's bound");
    let below = 4_294_967_295.999_999_f64;
    assert_eq!(
        figures(json!(0.123456), json!(7)),
        Ok((json!(123), json!(7.0))),
        "six places, and a whole number of seconds"
    );
    assert_eq!(
        figures(json!(below), json!(most)),
        Ok((json!(4_294_967_295_999_u64), json!(4_294_967_296.0))),
        "six places directly below the bound, and the bound"
    );
    assert_eq!(
        figures(json!(most), json!(below)),
        Ok((json!(4_294_967_296_000_u64), json!(below))),
        "the bound, and six places directly below it"
    );
    assert_eq!(json!(0.000001).to_string(), "1e-6", "the writer's form");
    assert_eq!(
        figures(json!(0.000001), json!(0.000001)),
        Ok((json!(0), json!(0.000001))),
        "one microsecond"
    );

    let uncounted = |member: &str| {
        Err(format!(
            "the record's {member} is no whole count of microseconds"
        ))
    };
    let stands = || whole["refill_time"].clone();
    for (first, what) in [
        (0.123_456_7, "seven places"),
        (
            0.000_999_6,
            "a figure below the millisecond it would restate",
        ),
        (60.250_999_4, "a figure a hair above the record's"),
    ] {
        let read = figures(json!(first), stands());
        assert_eq!(read, uncounted("first_recovered_hit"), "{what}");
    }
    let read = figures(whole["first_recovered_hit"].clone(), json!(1.999_999_6));
    assert_eq!(read, uncounted("refill_time"), "a refill below its 2 s");
    let above = figures(json!(4_294_967_296.000_001_f64), stands());
    let untimed = "the record's first_recovered_hit is no time in seconds";
    assert_eq!(above, Err(untimed.to_owned()), "above the bound");

    let dir = holding();
    let state = dir.path();
    let unseen = |refill: f64, flag: Value| {
        figured(state, &|record| {
            unlisted(record, "made.refill-time");
            record["refill_time"] = refill.into();
            record["seen"]["refill_time"] = flag.clone();
        })
    };
    for flag in [json!(false), Value::Null] {
        let reads = (0, Some((json!(60250), Value::Null)));
        assert_eq!(unseen(1.999_999, flag.clone()), reads, "six places, {flag}");
        assert_eq!(unseen(1.999_999_6, flag.clone()), (1, None), "{flag}");
    }
    let ended = |first: f64| {
        figured(state, &|record| {
            record["exit"] = 1.into();
            record["undelivered"] = "BrokenPipe".into();
            record["first_recovered_hit"] = first.into();
        })
    };
    let unstated = (0, Some((Value::Null, Value::Null)));
    assert_eq!(ended(0.123_456), unstated, "exit 1: six places");
    assert_eq!(ended(0.123_456_7), (1, None), "exit 1: seven places");
}

/// The two figures are the record's seconds to the nearest microsecond: the first recovered hit in whole milliseconds, rounded down, and the refill time in seconds. A figure whose product with a thousand falls a hair short in binary still reads its millisecond. The first hit is printed only where the record states its event as seen: a record that states it as not seen, or as null, prints null beside the figure its own member reads. A record states the hit as not seen only beside a figure of whole seconds, 1 or more, as the relay states it where the figure equals the restart span: the flag false is refused beside the whole record's 60.250999 s, beside a fraction, beside 0 and beside null.
#[test]
fn the_figures_are_the_record_s_seconds_as_whole_milliseconds_and_as_seconds() {
    let whole = whole();
    let both = json!({"first_recovered_hit": true, "refill_time": true});
    assert_eq!(whole["seen"], both, "the whole run saw both events");
    let figures = |first: Value, refill: Value| {
        let mut record = whole.clone();
        (record["first_recovered_hit"], record["refill_time"]) = (first, refill);
        let result = resulted(&record.to_string(), ("made-run-1", 1), "made").unwrap();
        (result["first_hit_ms"].clone(), result["refill_s"].clone())
    };
    assert_eq!(
        figures(json!(1.005), json!(0.000001)),
        (json!(1005), json!(0.000001))
    );
    assert_eq!(figures(json!(0.000999), json!(60)), (json!(0), json!(60.0)));

    // The record's figures stand, 60.250999 s and 412.5 s, and what it states of their events changes.
    let seen = |hit: Value, refill: Value, first: Option<Value>| {
        let mut record = whole.clone();
        record["seen"] = json!({"first_recovered_hit": hit, "refill_time": refill});
        if let Some(first) = first {
            record["first_recovered_hit"] = first;
        }
        let figures = |result: Value| (result["first_hit_ms"].clone(), result["refill_s"].clone());
        resulted(&record.to_string(), ("made-run-1", 1), "made").map(figures)
    };
    let (yes, no) = (json!(true), json!(false));
    let both = Ok((json!(60250), json!(412.5)));
    assert_eq!(seen(yes.clone(), yes.clone(), None), both);
    let unseen = Ok((Value::Null, json!(412.5)));
    assert_eq!(
        seen(Value::Null, yes.clone(), None),
        unseen,
        "no word on the recovered hit"
    );
    // The relay states a hit as not seen only where the figure equals the restart span, a whole number of seconds, 1 or more.
    for whole in [json!(120), json!(120.0), json!(1)] {
        let read = seen(no.clone(), yes.clone(), Some(whole.clone()));
        assert_eq!(read, unseen, "a recovered hit not seen beside {whole} s");
    }
    let fractions = [None, Some(json!(0.5)), Some(json!(0)), Some(Value::Null)];
    for other in fractions {
        let read = seen(no.clone(), yes.clone(), other.clone());
        assert!(read.is_err(), "not seen beside {other:?}: {read:?}");
    }
    for (what, stated) in [
        ("no seen", None),
        ("a seen that is no object", Some(json!(true))),
        (
            "no member of the refill",
            Some(json!({"first_recovered_hit": true})),
        ),
        (
            "a word in place of the truth",
            Some(json!({"first_recovered_hit": "seen", "refill_time": true})),
        ),
        (
            "a number in place of the truth",
            Some(json!({"first_recovered_hit": true, "refill_time": 1})),
        ),
    ] {
        let mut record = whole.clone();
        let members = record.as_object_mut().unwrap();
        match stated {
            Some(stated) => members.insert("seen".to_owned(), stated),
            None => members.remove("seen"),
        };
        let read = resulted(&record.to_string(), ("made-run-1", 1), "made");
        assert!(read.is_err(), "{what}: {read:?}");
    }
}

/// A run whose first figure equals the restart span reads `ok` and prints no first hit: the judge's line reads the span's seconds where no hit was recovered inside the span, so the record states the recovered hit as not seen, and the case prints null where the span's milliseconds stand in the record. The run's lines hold no line of the refill, so the record states the refill as not seen and the case prints null for it as well.
#[test]
fn a_run_whose_first_figure_equals_the_restart_span_prints_no_first_hit_beside_ok() {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    let span = r#"MEASURE {"target": "made.first-recovered-hit", "value": 120.000000, "low": 120.000000, "high": 120.000000}"#;
    let lines = [NONE[0], NONE[1], NONE[2], NONE[3], NONE[4], span];
    judge_with(&inputs, &lines, 0);
    let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    assert_eq!(
        (&record["first_recovered_hit"], &record["refill_time"]),
        (&json!(120.0), &Value::Null)
    );
    let unseen = json!({"first_recovered_hit": false, "refill_time": false});
    assert_eq!(record["seen"], unseen);
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!(
        (
            exit,
            &result["ok"],
            &result["first_hit_ms"],
            &result["refill_s"]
        ),
        (0, &json!(true), &Value::Null, &Value::Null)
    );
}

/// A standard output that refuses the line ends the case with exit 1.
#[test]
fn a_refused_write_of_the_line_ends_with_exit_1() {
    let state = holding();
    assert_eq!(checked(state.path()).0, 0, "the control");
    let var = variables(state.path(), "1");
    assert_eq!(judged_as(&var, "made", &mut Refusing), 1);
}

/// The cases call `judged_as` directly, so this case checks the signal setup of `judged` in its source. `judged` ignores `SIGXFSZ` so a write that fails at the file size limit follows the write-error path and exits with status 1.
#[test]
fn the_entry_sets_limits_as_errors_ahead_of_the_case() {
    let source = include_str!("judged.rs");
    let entry = source.split("\nfn judged() {\n").nth(1).expect("the entry");
    let entry = entry.split("\n}\n").next().unwrap();
    let set = entry.find("limits_as_errors()").expect("the disposition");
    let case = entry.find("judged_as(").expect("the case");
    assert!(set < case, "{entry}");
    assert!(entry.contains("Err(reason) => usage(&reason)"), "{entry}");
    let calls = source.matches("limits_as_errors()").count();
    assert_eq!(calls, 1, "the entry's call alone");
    assert_eq!(source.matches("libc::").count(), 0);
}

/// The checker shares the cell's digest format through `digest_formed`.
#[test]
fn the_checker_reads_a_digest_by_the_cell_s_digest_formed() {
    let source = include_str!("judged.rs");
    let mut parts = source.split("\nfn digest(value: &Value) -> bool {\n");
    let body = parts.nth(1).expect("the function");
    let body = body.split("\n}\n").next().unwrap();
    assert_eq!(body.trim(), "value.as_str().is_some_and(digest_formed)");
    let imported = "use super::super::cell::units::digest_formed;\n";
    assert_eq!(source.matches(imported).count(), 1);
    assert_eq!(source.matches("is_ascii_digit").count(), 0, "a second rule");
}

/// The case ends with exit 1 and no line where the state directory holds no record, a record of another cycle or run, a record that is no regular file, or a record it cannot read as a run's of this module: no JSON text, or one that lacks a member the case reads.
#[test]
fn a_state_directory_with_no_record_of_this_cycle_ends_with_exit_1_and_no_line() {
    let dir = Dir::new();
    let state = dir.path();
    assert_eq!(checked(state), (1, None), "no record");
    assert_eq!(checked(&state.join("absent")), (1, None), "no directory");

    std::fs::write(state.join(RECORD), &*WHOLE).unwrap();
    let record = whole();
    assert_eq!(checked(state).0, 0, "the control: the record as published");
    assert_eq!(
        checked_under(&variables(state, "2")),
        (1, None),
        "another cycle"
    );
    let other = |name: &str| match name {
        "KESTRIKE_CELL_RUN" => Some("made-run-2".into()),
        name => variables(state, "1")(name),
    };
    assert_eq!(checked_under(&other), (1, None), "another run");

    let text = record.to_string();
    for member in [
        "arms",
        "exit",
        "opens",
        "cut",
        "first_recovered_hit",
        "refill_time",
        "seen",
        "spans",
        "undelivered",
        "form",
        "run",
        "cycle",
        "kind",
    ] {
        let mut lacking = record.clone();
        lacking.as_object_mut().unwrap().remove(member);
        let lacking = lacking.to_string();
        let resulted = resulted(&lacking, ("made-run-1", 1), "made");
        assert!(resulted.is_err(), "{member}: {resulted:?}");
    }
    assert!(
        resulted(&text, ("made-run-1", 1), "made").is_ok(),
        "the control"
    );
    assert!(
        resulted(&text, ("made-run-1", 1), "io2").is_err(),
        "another kind"
    );
    for name in ["none", "capture"] {
        for (what, arm) in [
            (
                "printed with a word",
                json!({"printed": true, "withheld": "share"}),
            ),
            (
                "withheld with no word",
                json!({"printed": false, "withheld": null}),
            ),
            ("no printed", json!({"withheld": null})),
            ("no withheld", json!({"printed": true})),
            (
                "printed with no relayed target",
                arm_stated(None, &[], Some(&["made.hit-throughput"])),
            ),
            (
                "printed with an owed of null",
                arm_stated(None, &["made.hit-throughput"], None),
            ),
            (
                "printed with an empty owed",
                arm_stated(None, &["made.hit-throughput"], Some(&[])),
            ),
            (
                "no targets",
                json!({"printed": false, "withheld": "lines", "owed": []}),
            ),
            (
                "no owed",
                json!({"printed": false, "withheld": "lines", "targets": []}),
            ),
            (
                "targets that are no list of texts",
                json!({"printed": false, "withheld": "lines", "targets": [7], "owed": []}),
            ),
            (
                "an owed that is a text",
                json!({"printed": false, "withheld": "lines", "targets": [], "owed": "all"}),
            ),
        ] {
            let mut wrong = record.clone();
            wrong["arms"][name] = arm;
            let read = resulted(&wrong.to_string(), ("made-run-1", 1), "made");
            let refusal = read.expect_err(what);
            let named = refusal.contains(&format!("arms.{name} "));
            assert!(named, "{name}: {what}: {refusal}");
        }
    }
    for (member, value) in [
        ("exit", json!("0")),
        ("cut", json!(1)),
        ("first_recovered_hit", json!("60.25")),
        ("first_recovered_hit", json!(-1.0)),
        ("refill_time", json!(4_294_967_297.0)),
    ] {
        let mut other = record.clone();
        other[member] = value.clone();
        let resulted = resulted(&other.to_string(), ("made-run-1", 1), "made");
        assert!(resulted.is_err(), "{member} as {value}: {resulted:?}");
    }

    std::fs::write(state.join(RECORD), &text[..text.len() / 2]).unwrap();
    assert_eq!(checked(state), (1, None), "no JSON text");
    std::fs::remove_file(state.join(RECORD)).unwrap();
    std::fs::create_dir(state.join(RECORD)).unwrap();
    assert_eq!(checked(state), (1, None), "no regular file");
    std::fs::remove_dir(state.join(RECORD)).unwrap();
    let elsewhere = state.join("elsewhere");
    std::fs::write(&elsewhere, format!("{text}\n")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, state.join(RECORD)).unwrap();
    assert_eq!(checked(state), (1, None), "a link to a whole record");
    std::fs::remove_file(state.join(RECORD)).unwrap();
    std::fs::rename(&elsewhere, state.join(RECORD)).unwrap();
    assert_eq!(checked(state).0, 0, "the control: that record at the name");
}

/// The checker requires the published JSON spelling with an optional final line feed. `serde_json::Value` ignores formatting whitespace and keeps the last value for each duplicate key, so distinct spellings can parse to the same value.
#[test]
fn a_record_that_states_a_member_twice_or_in_another_spelling_is_refused() {
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    let text = std::fs::read_to_string(state.join(RECORD)).unwrap();
    let bare = text.strip_suffix('\n').expect("the record's line feed");
    assert!(!bare.ends_with('\n'), "one line feed");
    let resulted = |text: &str| resulted(text, ("made-run-1", 1), "made");
    let ok = |text: &str| resulted(text).map(|result| result["ok"].clone());
    assert_eq!(ok(&text), Ok(json!(true)), "as published");
    assert_eq!(ok(bare), Ok(json!(true)), "with no line feed");
    assert_eq!(checked(state).0, 0, "the control: the record as published");

    let once = |from: &str, to: &str| {
        assert_eq!(bare.matches(from).count(), 1, "{from}");
        bare.replacen(from, to, 1)
    };
    let withheld = r#""arms":{"capture":{"printed":false,"withheld":"judge"},"#;
    let refused = [
        ("exit twice", format!(r#"{{"exit":1,{}"#, &bare[1..])),
        ("the capture arm twice", once(r#""arms":{"#, withheld)),
        (
            "printed twice in an arm",
            once(r#""none":{"#, r#""none":{"printed":false,"#),
        ),
        ("two line feeds", format!("{text}\n")),
        (
            "a space ahead of a value",
            once(r#""exit":0"#, r#""exit": 0"#),
        ),
    ];
    for (what, other) in refused {
        let parsed: Value = serde_json::from_str(&other).expect(what);
        assert_eq!(parsed, whole, "{what}: the published record's value");
        let read = resulted(&other);
        assert!(read.is_err(), "{what}: {read:?}");
        std::fs::write(state.join(RECORD), &other).unwrap();
        assert_eq!(checked(state), (1, None), "{what}");
    }
}

/// The case ends with exit 2 and no line for each variable it refuses: a run's name the cell refuses, a cycle that is no whole number, and a state path that is relative or holds a `..` component; and for each that is missing.
#[test]
fn a_refused_variable_ends_with_exit_2_and_no_line() {
    let dir = holding();
    let state = dir.path();
    assert_eq!(checked(state).0, 0, "the control");
    let stepped = state.join("..").join(state.file_name().unwrap());
    assert!(stepped.join(RECORD).exists());
    let refused: [(&str, Option<OsString>); 7] = [
        ("KESTRIKE_CELL_RUN", None),
        ("KESTRIKE_CELL_RUN", Some("a run".into())),
        ("KESTRIKE_CELL_CYCLE", None),
        ("KESTRIKE_CELL_CYCLE", Some("1.0".into())),
        ("KESTRIKE_CELL_STATE", None),
        ("KESTRIKE_CELL_STATE", Some("state".into())),
        ("KESTRIKE_CELL_STATE", Some(stepped.into())),
    ];
    for (variable, value) in refused {
        let given = |name: &str| match name == variable {
            true => value.clone(),
            false => variables(state, "1")(name),
        };
        assert_eq!(checked_under(&given), (2, None), "{variable}: {value:?}");
    }
}

/// The members of the `RESULT` object.
const MEMBERS: [&str; 6] = [
    "ok",
    "open",
    "reason_code",
    "format_version",
    "first_hit_ms",
    "refill_s",
];

/// `Opened::Refused` lets the cell's `check` produce the reference `RESULT` object from fixture data alone. The open record is the form's, which each tree builds for its own cell, so it is held to what both forms state: a refused open of the fixture composition for the run, the cycle and the reason it was asked with, and no generation, session or owner file.
#[test]
fn the_result_s_members_are_the_members_of_the_cell_s_check() {
    let dir = Dir::new();
    let class = Class {
        metadata: 1,
        body: 1,
    };
    let pattern = Pattern::new(6, 1, vec![class], &[1]).unwrap();
    // A cycle past the first: a form that states the first whatever it is asked with fails here.
    let asked = ("made-run-1", 7);
    let header = Header::new(asked.0, asked.1, pattern.seed, pattern.keys);
    let own = resulted(&WHOLE, ("made-run-1", 1), "made").unwrap();
    let _live = crate::bind::fixture::Live::enter();
    let mut book = Book::create(dir.path(), &header).unwrap();
    let ledger = Ledger {
        header,
        lines: Vec::new(),
    };
    let open = super::cell_form::refused_open(asked, "made");
    let refused = (open.open, open.generation, open.session, open.owner_file);
    assert_eq!(refused, (Opened::Refused, None, None, false));
    let named = (open.run.as_str(), open.cycle, open.reason_code.as_str());
    assert_eq!(named, ("made-run-1", 7, "made"));
    assert_eq!(open.composition, Composition::Fixture);
    let scene = Scene {
        pattern: &pattern,
        open: &open,
        clean: true,
        event: Event::Plain,
        peer: None,
        start_us: None,
    };
    let cell = check(&scene, (ledger, &mut book), None, &mut || None).unwrap();
    let names = |object: &Value| -> Vec<String> {
        let members = object.as_object().expect("an object");
        members.keys().cloned().collect()
    };
    assert_eq!(names(&own), names(&cell));
    assert_eq!(names(&cell).len(), MEMBERS.len());
}

/// One change of a record's `capture` member.
type Change<'c> = &'c dyn Fn(&mut Value);

/// For exit 0, `arms.capture.printed == true` requires `capture` to meet the measure case's printing conditions. Either span's `released_us == 1` invalidates the claim even when `in_flight_us` covers at least 95% of `length_us`.
#[test]
fn a_record_of_exit_0_with_a_printed_capture_arm_beside_a_capture_that_could_not_print_is_refused()
{
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let capture = &whole["capture"];
    let printed = &whole["arms"]["capture"]["printed"];
    assert_eq!((&whole["exit"], printed), (&json!(0), &json!(true)));
    let marks = ["cut", "judge"].map(|mark| capture.get(mark));
    assert_eq!(marks, [Some(&Value::Null); 2]);
    assert_eq!(capture["pass"]["intact"], true);
    assert!(capture["samples_sha256"].is_string(), "{capture}");
    let spans = capture["spans"].as_array().expect("the capture spans");
    let phases: Vec<&Value> = spans.iter().map(|span| &span["phase"]).collect();
    assert_eq!(phases, ["steady", "saturation"]);
    for span in spans {
        let us = |member: &str| span[member].as_u64().unwrap();
        assert_eq!(us("released_us"), 0, "{span}");
        assert!(us("in_flight_us") * 100 >= us("length_us") * 95, "{span}");
    }
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");

    let unstated = |capture: &mut Value, member: &str| {
        capture.as_object_mut().unwrap().remove(member);
    };
    let refused: [(&str, Change); 16] = [
        ("a digest of 63 digits", &|capture: &mut Value| {
            capture["samples_sha256"] = "5".repeat(63).into()
        }),
        ("a refusal of its judge", &|capture: &mut Value| {
            capture["judge"] = "made: refused".into()
        }),
        ("no judge", &|capture: &mut Value| {
            unstated(capture, "judge")
        }),
        ("a cut", &|capture: &mut Value| {
            capture["cut"] = "capture-end".into()
        }),
        ("no cut", &|capture: &mut Value| unstated(capture, "cut")),
        ("a digest of null", &|capture: &mut Value| {
            capture["samples_sha256"] = Value::Null
        }),
        ("no digest", &|capture: &mut Value| {
            unstated(capture, "samples_sha256")
        }),
        ("a pass that did not end intact", &|capture: &mut Value| {
            capture["pass"]["intact"] = false.into()
        }),
        ("a pass with no word on its end", &|capture: &mut Value| {
            capture["pass"]["intact"] = Value::Null
        }),
        ("a steady that released", &|capture: &mut Value| {
            capture["spans"][0]["released_us"] = 1.into()
        }),
        ("a saturation that released", &|capture: &mut Value| {
            capture["spans"][1]["released_us"] = 1.into()
        }),
        ("a span with no released_us", &|capture: &mut Value| {
            unstated(&mut capture["spans"][1], "released_us")
        }),
        ("the saturation removed", &|capture: &mut Value| {
            capture["spans"].as_array_mut().unwrap().truncate(1)
        }),
        ("the steady removed", &|capture: &mut Value| {
            capture["spans"].as_array_mut().unwrap().remove(0);
        }),
        ("a third span", &|capture: &mut Value| {
            let third = capture["spans"][1].clone();
            capture["spans"].as_array_mut().unwrap().push(third)
        }),
        (
            "a steady under the saturation's name",
            &|capture: &mut Value| capture["spans"][0]["phase"] = "saturation".into(),
        ),
    ];
    for (what, change) in refused {
        let read = changed(state, &|record| change(&mut record["capture"]));
        assert_eq!(read, (1, None), "{what}");
    }
    let uncaptured = changed(state, &|record| unstated(record, "capture"));
    assert_eq!(uncaptured, (1, None), "no capture beside a printed arm");
    assert_eq!(changed(state, &|_| {}), ok, "the whole record once more");
}

/// A printed capture arm requires each span to satisfy `length_us > 0` and `100 * in_flight_us >= 95 * length_us`, even when the products exceed `u64::MAX`.
#[test]
fn a_printed_capture_arm_s_spans_are_held_to_the_share_in_whole_numbers() {
    let dir = holding();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let shared = |at: usize, length: u64, flown: u64| {
        changed(state, &|record| {
            let span = &mut record["capture"]["spans"][at];
            (span["length_us"], span["in_flight_us"]) = (length.into(), flown.into());
        })
    };
    let most = u64::MAX;
    for at in [0, 1] {
        assert_eq!(shared(at, 2_000_000, 1_900_000), ok, "{at}: 95 percent");
        assert_eq!(shared(at, 2_000_000, 1_899_999), (1, None), "{at}: below");
        assert_eq!(shared(at, 0, 0), (1, None), "{at}: no length");
        assert_eq!(shared(at, most, most), ok, "{at}: past 64 bits");
        let below = most / 100 * 95;
        assert_eq!(
            shared(at, most, below),
            (1, None),
            "{at}: below, past 64 bits"
        );
        let unread = changed(state, &|record| {
            record["capture"]["spans"][at]["in_flight_us"] = json!(-1);
        });
        assert_eq!(unread, (1, None), "{at}: no count of microseconds");
    }
}

/// A capture span's time in flight and its time released are disjoint parts of the span, so the checker refuses a capture whose span states more of the two together than its length. For a printed arm a span of length 100 with 101 in flight is refused, where 100 in flight and 0 released stands. For an arm withheld as `share` a span of length 100 with 60 in flight and 41 released is refused, where 60 and 40 read `judged:capture-withheld`, and so is a span whose two parts each state the most a `u64` holds: their sum is taken past 64 bits.
#[test]
fn a_capture_span_that_states_more_in_flight_and_released_than_its_length_is_refused() {
    let dir = holding();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let parts = |record: &mut Value, at: usize, (length, flown, released): (u64, u64, u64)| {
        let span = &mut record["capture"]["spans"][at];
        (span["length_us"], span["in_flight_us"]) = (length.into(), flown.into());
        span["released_us"] = released.into();
    };
    let most = u64::MAX;
    for at in [0, 1] {
        let printed = |stated| changed(state, &|record| parts(record, at, stated));
        assert_eq!(printed((100, 100, 0)), ok, "{at}: its whole length");
        assert_eq!(printed((100, 101, 0)), (1, None), "{at}: past its length");
        let withheld = |stated| shared(&|record| parts(record, at, stated));
        assert_eq!(withheld((100, 60, 40)), share_withheld(), "{at}: inside");
        assert_eq!(withheld((100, 60, 41)), (1, None), "{at}: past its length");
        assert_eq!(
            withheld((most, most, most)),
            (1, None),
            "{at}: past 64 bits"
        );
    }
}

/// At exit 0, `arms.capture.printed == true` triggers the capture check. For a withheld capture arm, `share` yields `judged:capture-withheld`; `judge`, `cut`, and `unrun` yield `judged:lines`. At exit 1, `BrokenPipe` yields `judged:cut` even when `capture.judge` is `made: refused`.
#[test]
fn a_withheld_capture_arm_and_a_record_of_another_exit_keep_their_reasons() {
    let dir = holding();
    let state = dir.path();
    let withheld = |word: &str| arm_stated(Some(word), &[], Some(&OWED_CAPTURE));
    let reads = |reason: &str| (0, Some((json!(false), json!(reason))));
    let judge = changed(state, &|record| {
        record["arms"]["capture"] = withheld("judge");
        record["capture"]["judge"] = "made: refused".into();
    });
    assert_eq!(judge, reads("judged:lines"), "a refused capture judge");
    let cut = changed(state, &|record| {
        record["arms"]["capture"] = withheld("cut");
        record["capture"]["cut"] = "capture-end".into();
        record["capture"]["samples_sha256"] = Value::Null;
        record["capture"]["pass"]["intact"] = false.into();
        record["capture"]["spans"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
    });
    assert_eq!(cut, reads("judged:lines"), "a capture tenure cut early");
    let share = changed(state, &|record| {
        record["arms"]["capture"] = withheld("share");
        record["capture"]["spans"][1]["in_flight_us"] = 0.into();
    });
    assert_eq!(share, reads("judged:capture-withheld"), "the share rule");
    let unrun = changed(state, &|record| {
        record["arms"]["capture"] = withheld("unrun");
        record.as_object_mut().unwrap().remove("capture");
    });
    assert_eq!(unrun, reads("judged:lines"), "no capture tenure");
    let exit = changed(state, &|record| {
        record["exit"] = 1.into();
        record["undelivered"] = "BrokenPipe".into();
        record["capture"]["judge"] = "made: refused".into();
    });
    assert_eq!(exit, reads("judged:cut"), "a record of exit 1");
}

fn unlisted(record: &mut Value, id: &str) {
    let ids = record["arms"]["none"]["targets"].as_array_mut().unwrap();
    ids.retain(|listed| listed != id);
}

/// The return value pairs the checker's exit code with the `RESULT` fields `(first_hit_ms, refill_s)`. `None` denotes a missing `RESULT` line. The count of lines follows the changed arms' relayed ids ([`recounted`]).
fn figured(state: &Path, change: Change) -> (i32, Option<(Value, Value)>) {
    let mut record = whole();
    let stood = record["measures"].clone();
    change(&mut record);
    recounted(&mut record, &stood);
    std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
    let (exit, result) = checked(state);
    let read = |result: Value| (result["first_hit_ms"].clone(), result["refill_s"].clone());
    (exit, result.map(read))
}

/// For records with `exit` 0 or 1, the checker suppresses `RESULT` and exits 1 when `seen` conflicts with `targets_sha256`, the corresponding measurement, or membership in `arms.none.targets`.
#[test]
fn a_record_whose_seen_contradicts_its_own_members_is_refused() {
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    let both = json!({"first_recovered_hit": true, "refill_time": true});
    assert_eq!(
        (&whole["targets_sha256"], &whole["seen"]),
        (&Value::Null, &both)
    );
    assert!(whole["first_recovered_hit"].is_number() && whole["refill_time"].is_number());
    assert_eq!(whole["arms"]["none"]["targets"], json!(NONE_IDS));
    let read = (0, Some((json!(60250), json!(412.5))));
    assert_eq!(figured(state, &|_| {}), read, "the whole record");

    let refused: [(&str, Change); 8] = [
        (
            "a targets file beside two flags of true",
            &|record: &mut Value| {
                record["class"] = "candidate".into();
                record["targets_sha256"] = "5e".repeat(32).into();
                unlisted(record, "made.first-recovered-hit");
                unlisted(record, "made.refill-time");
            },
        ),
        ("no targets_sha256", &|record: &mut Value| {
            record.as_object_mut().unwrap().remove("targets_sha256");
        }),
        (
            "a first hit seen beside a figure of null",
            &|record: &mut Value| record["first_recovered_hit"] = Value::Null,
        ),
        (
            "a refill seen beside a figure of null",
            &|record: &mut Value| record["refill_time"] = Value::Null,
        ),
        (
            "a first hit seen with no line of it",
            &|record: &mut Value| unlisted(record, "made.first-recovered-hit"),
        ),
        ("a refill seen with no line of it", &|record: &mut Value| {
            unlisted(record, "made.refill-time")
        }),
        (
            "a refill not seen beside its line and figure",
            &|record: &mut Value| record["seen"]["refill_time"] = false.into(),
        ),
        (
            "no word on a refill beside its line and figure",
            &|record: &mut Value| record["seen"]["refill_time"] = Value::Null,
        ),
    ];
    for (what, change) in refused {
        assert_eq!(figured(state, change), (1, None), "{what}");
    }

    let targeted = |hit: &Value, refill: &Value| {
        figured(state, &|record| {
            // A run with a targets file is a candidate's, which the checker holds the record's class to.
            record["class"] = "candidate".into();
            record["targets_sha256"] = "5e".repeat(32).into();
            unlisted(record, "made.first-recovered-hit");
            unlisted(record, "made.refill-time");
            record["seen"] = json!({"first_recovered_hit": hit, "refill_time": refill});
        })
    };
    let (unknown, yes, no) = (Value::Null, json!(true), json!(false));
    let unread = (0, Some((Value::Null, Value::Null)));
    assert_eq!(targeted(&unknown, &unknown), unread, "a targets file");
    for flag in [&yes, &no] {
        assert_eq!(targeted(flag, &unknown), (1, None), "a first hit: {flag}");
        assert_eq!(targeted(&unknown, flag), (1, None), "a refill: {flag}");
    }

    let undelivered = |refill: &Value| {
        figured(state, &|record| {
            record["exit"] = 1.into();
            record["undelivered"] = "BrokenPipe".into();
            record["seen"]["refill_time"] = refill.clone();
        })
    };
    let unstated = (0, Some((Value::Null, Value::Null)));
    assert_eq!(undelivered(&yes), unstated, "a failed delivery");
    assert_eq!(undelivered(&no), (1, None), "a failed delivery");
    assert_eq!(figured(state, &|_| {}), read, "the whole record once more");
}

/// An arm stated as withheld relayed no line, so the measure case states an empty `targets` for it, and the checker refuses one that lists a target, at every exit: the flags of `seen` are read against the ids of `arms.none.targets`, and no id of an arm that printed nothing shows an event. Here the whole record's arm "none" is stated as withheld beside the seven ids it relayed, with both events stated as seen beside their figures: the record is refused at exit 0 and at exit 1, where the same arm with no id and no word of `seen` prints `RESULT` with both figures null.
#[test]
fn an_arm_stated_as_withheld_that_lists_a_relayed_target_gives_no_result() {
    let dir = holding();
    let state = dir.path();
    let read = |exit: u64, word: &str, ids: &[&str]| {
        figured(state, &|record| {
            record["exit"] = exit.into();
            record["arms"]["none"] = arm_stated(Some(word), ids, Some(&OWED_NONE));
            let capture = record["arms"]["capture"]["targets"]
                .as_array()
                .unwrap()
                .len();
            record["measures"] = (capture + ids.len()).into();
            if ids.len() < NONE_IDS.len() {
                record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
            }
        })
    };
    let unstated = (0, Some((Value::Null, Value::Null)));
    for (exit, word) in [(0, "lines"), (1, "exit")] {
        assert_eq!(read(exit, word, &[]), unstated, "no id at exit {exit}");
        assert_eq!(
            read(exit, word, &NONE_IDS),
            (1, None),
            "its ids at exit {exit}"
        );
        let one = [NONE_IDS[0]];
        assert_eq!(read(exit, word, &one), (1, None), "one id at exit {exit}");
    }
}

/// With `targets_sha256` null, the checker emits `RESULT` when `seen.first_recovered_hit` is false at the 120 s restart boundary or null above it. For null `refill_time`, the checker accepts null `seen.refill_time` when `arms.none.targets` includes `made.refill-time` and false when the list omits that id.
#[test]
fn a_record_whose_seen_agrees_with_its_own_members_reads_its_figures() {
    let dir = holding();
    let state = dir.path();
    let reads = |first: Value, refill: Value| (0, Some((first, refill)));
    let sentinel = figured(state, &|record| {
        record["first_recovered_hit"] = json!(120.0);
        record["seen"]["first_recovered_hit"] = false.into();
    });
    assert_eq!(sentinel, reads(Value::Null, json!(412.5)), "the span's end");
    let above = figured(state, &|record| {
        record["first_recovered_hit"] = json!(130.5);
        record["seen"]["first_recovered_hit"] = Value::Null;
    });
    assert_eq!(above, reads(Value::Null, json!(412.5)), "above the span");
    let unrestated = figured(state, &|record| {
        record["refill_time"] = Value::Null;
        record["seen"]["refill_time"] = Value::Null;
    });
    assert_eq!(
        unrestated,
        reads(json!(60250), Value::Null),
        "a null figure"
    );
    let no_line = figured(state, &|record| {
        unlisted(record, "made.refill-time");
        record["refill_time"] = Value::Null;
        record["seen"]["refill_time"] = false.into();
    });
    assert_eq!(no_line, reads(json!(60250), Value::Null), "no refill line");
    let rows = figured(state, &|record| {
        unlisted(record, "made.first-recovered-hit");
        unlisted(record, "made.refill-time");
        (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
        record["seen"] = json!({"first_recovered_hit": null, "refill_time": false});
    });
    assert_eq!(rows, reads(Value::Null, Value::Null), "the five rows alone");
}

/// `restarted` sets the `hits` of the `restart` entry of the record's `spans` to `hits`. The record's `spans` are the fixture's: the five phases' entries as the run's end counted them from the arm "none"'s samples ([`sampled`]), which stay as they stand.
fn restarted(record: &mut Value, hits: u64) {
    let phases: Vec<&Value> = (record["spans"].as_array()).map_or(Vec::new(), |spans| {
        spans.iter().map(|span| &span["phase"]).collect()
    });
    assert_eq!(
        phases,
        ["load", "steady", "saturation", "restart", "refill"],
        "the fixture's five entries"
    );
    record["spans"][3]["hits"] = hits.into();
}

/// For record `exit` values 0 and 1, a zero-hit `restart` span contradicts `seen.first_recovered_hit = true`, and so does a `restart` span whose `hits` are no unsigned whole number or are not stated. The checker rejects the record with status 1. It rejects the same flag beside an empty `spans` as well: a flag of true stands beside an entry of its phase.
#[test]
fn a_first_recovered_hit_seen_beside_a_restart_span_of_no_hit_is_refused() {
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    assert_eq!(whole["spans"][3]["phase"], "restart", "{whole}");
    assert_eq!(whole["spans"][3]["hits"], 1, "{whole}");
    assert_eq!(whole["seen"]["first_recovered_hit"], true, "{whole}");
    let read = (0, Some((json!(60250), json!(412.5))));
    assert_eq!(figured(state, &|_| {}), read, "the whole record");
    let unlisted = figured(state, &|record| record["spans"] = json!([]));
    assert_eq!(unlisted, (1, None), "no entry of spans");
    let empty = figured(state, &|record| restarted(record, 0));
    assert_eq!(empty, (1, None), "exit 0: a restart span of no hit");
    let exit = figured(state, &|record| {
        restarted(record, 0);
        record["exit"] = 1.into();
        record["undelivered"] = "BrokenPipe".into();
    });
    assert_eq!(exit, (1, None), "exit 1: a restart span of no hit");
    for exit in [0, 1] {
        let ended = |record: &mut Value| {
            if exit != 0 {
                record["exit"] = exit.into();
                record["undelivered"] = "BrokenPipe".into();
            }
        };
        for (what, hits) in [
            ("null", Value::Null),
            ("a text", json!("1")),
            ("a negative number", json!(-1)),
            ("a fraction", json!(1.5)),
        ] {
            let unread = figured(state, &|record| {
                restarted(record, 1);
                record["spans"][3]["hits"] = hits.clone();
                ended(record);
            });
            assert_eq!(unread, (1, None), "exit {exit}: hits that are {what}");
        }
        let unstated = figured(state, &|record| {
            restarted(record, 1);
            record["spans"][3].as_object_mut().unwrap().remove("hits");
            ended(record);
        });
        assert_eq!(unstated, (1, None), "exit {exit}: a restart span, no hits");
    }
}

/// For records with `exit` 0 or 1, the checker accepts an empty `spans` array beside flags of `seen` that are false and null in a record whose arm "none" relayed no line, and refuses one beside a flag of true, which stands beside an entry of its phase. If `spans` is missing or has a non-array value, the checker exits 1 before emitting `RESULT`, whatever the flags state.
#[test]
fn a_record_whose_spans_is_absent_or_is_no_list_is_refused_at_every_exit() {
    let dir = holding();
    let state = dir.path();
    let read = |exit: u64, seen: bool, spans: Option<Value>| {
        figured(state, &|record| {
            if exit != 0 {
                record["exit"] = exit.into();
                record["undelivered"] = "BrokenPipe".into();
            }
            if !seen {
                // An arm "none" that relayed no line states no event as seen, and no row that asks for an entry of `spans`.
                let word = if exit == 0 { "lines" } else { "exit" };
                record["arms"]["none"] = arm_stated(Some(word), &[], Some(&OWED_NONE));
                (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
                record["seen"] = json!({"first_recovered_hit": null, "refill_time": false});
            }
            let members = record.as_object_mut().unwrap();
            match &spans {
                Some(spans) => members.insert("spans".to_owned(), spans.clone()),
                None => members.remove("spans"),
            };
        })
    };
    let unstated = (0, Some((Value::Null, Value::Null)));
    let stands = [
        (0, true, (1, None)),
        (0, false, unstated.clone()),
        (1, true, (1, None)),
        (1, false, unstated),
    ];
    for (exit, seen, reads) in stands {
        let empty = read(exit, seen, Some(json!([])));
        assert_eq!(empty, reads, "exit {exit}, seen {seen}: an empty list");
        for other in [
            None,
            Some(Value::Null),
            Some(json!({})),
            Some(json!({"phase": "restart", "hits": 1})),
            Some(json!("restart")),
            Some(json!(5)),
        ] {
            let refused = read(exit, seen, other.clone());
            assert_eq!(refused, (1, None), "exit {exit}, seen {seen}: {other:?}");
        }
    }
}

/// A `refill` entry of the record's `spans` holds a true `seen.refill_time` to fills that were all acknowledged, at exit 0 and at exit 1: a `completed` of 1 or more, a `fills_refused` of 0 and a `fills_failed` of 0, each an unsigned whole number. The judge prints the refill's time only where acknowledged fills hold every key of the population, and the refill fills each key below the population once, so a refused or a failed fill leaves a key that no acknowledgment holds. The fixture's entry, one acknowledged fill for each key and no other row, stands, and so does a span of six fills and of one fill with none refused or failed beside a load of the same count; a span with one fill refused or failed beside acknowledged ones, with no fill, with every fill refused or failed, with a count that is no unsigned whole number or with no count is refused, also where the counts state the most a `u64` holds. Each changed record states the refill's `completed` for its load as well, so that the load's count, which a seen refill is held to in a case of its own, refuses none of them.
#[test]
fn a_refill_seen_beside_a_refill_span_of_no_acknowledged_fill_is_refused() {
    let source = include_str!("judged.rs");
    let usage = "number, and a seen.refill_time of true beside an entry whose phase is refill and that does not state a\ncompleted of 1 or more and a hits, a refused, a failed, a fills_refused and a fills_failed of 0, each an\nunsigned whole number,";
    let dir = holding();
    let state = dir.path();
    let fixture = &whole()["spans"][4];
    let counted = ["completed", "fills_refused", "fills_failed"].map(|member| &fixture[member]);
    assert_eq!(counted, [&json!(8), &json!(0), &json!(0)], "{fixture}");
    let refill = |exit: u64, counts: [Value; 3]| {
        figured(state, &|record| {
            restarted(record, 1);
            assert_eq!(record["spans"][4]["phase"], "refill");
            let [completed, refused, failed] = counts.clone();
            assert_eq!(record["spans"][0]["phase"], "load");
            record["spans"][0]["completed"] = completed.clone();
            let span = &mut record["spans"][4];
            (span["completed"], span["fills_refused"]) = (completed, refused);
            span["fills_failed"] = failed;
            if exit != 0 {
                record["exit"] = exit.into();
                record["undelivered"] = "BrokenPipe".into();
            }
        })
    };
    let most = u64::MAX;
    let stands = [
        (0, json!(60250), json!(412.5)),
        (1, Value::Null, Value::Null),
    ];
    for (exit, first, time) in stands {
        let read = (0, Some((first, time)));
        assert_eq!(
            figured(state, &|record| {
                if exit != 0 {
                    record["exit"] = exit.into();
                    record["undelivered"] = "BrokenPipe".into();
                }
            }),
            read,
            "exit {exit}: the fixture's entry"
        );
        for counts in [[6, 0, 0], [1, 0, 0], [most, 0, 0]] {
            let counts = counts.map(Value::from);
            assert_eq!(
                refill(exit, counts.clone()),
                read,
                "exit {exit}: {counts:?}"
            );
        }
        for counts in [
            [6, 1, 0],
            [6, 0, 1],
            [6, 3, 2],
            [most, 0, most - 1],
            [0, 0, 0],
            [6, 6, 0],
            [6, 3, 3],
            [6, 4, 3],
            [most, most, most],
        ] {
            let counts = counts.map(Value::from);
            let refused = refill(exit, counts.clone());
            assert_eq!(refused, (1, None), "exit {exit}: {counts:?}");
        }
        for counts in [
            [Value::Null, json!(0), json!(0)],
            [json!(6), json!("0"), json!(0)],
            [json!(6), json!(0), json!(-1)],
            [json!(6.5), json!(0), json!(0)],
        ] {
            let unread = refill(exit, counts.clone());
            assert_eq!(unread, (1, None), "exit {exit}: {counts:?}");
        }
    }
    let unstated = figured(state, &|record| {
        restarted(record, 1);
        let span = record["spans"][4].as_object_mut().unwrap();
        span.remove("fills_failed");
    });
    assert_eq!(unstated, (1, None), "a refill span with no fills_failed");
    // A record that states no refill as seen is held to no count of its refill span.
    let unseen = figured(state, &|record| {
        restarted(record, 1);
        record["spans"][4]["completed"] = 0.into();
        unlisted(record, "made.refill-time");
        record["refill_time"] = Value::Null;
        record["seen"]["refill_time"] = false.into();
    });
    assert_eq!(
        unseen,
        (0, Some((json!(60250), Value::Null))),
        "no refill seen"
    );
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
    let old = "whose completed is not above";
    assert_eq!(source.matches(old).count(), 0, "the rule's earlier words");
}

/// The checker over `base` as a case changed it: at an exit other than 0 the record states that exit beside an `undelivered`, then `change` is applied, and the count of lines follows the arms' relayed ids ([`recounted`]). Returns the checker's exit and the `(ok, reason_code)` of its `RESULT` line, or `None` where it printed none.
fn read_of(state: &Path, base: &Value, exit: u64, change: Change) -> (i32, Option<(Value, Value)>) {
    let mut record = base.clone();
    let stood = record["measures"].clone();
    if exit != 0 {
        record["exit"] = exit.into();
        record["undelivered"] = "BrokenPipe".into();
    }
    change(&mut record);
    recounted(&mut record, &stood);
    std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
    let (exit, result) = checked(state);
    let read = |result: Value| (result["ok"].clone(), result["reason_code"].clone());
    (exit, result.map(read))
}

/// Holds each change of `refused` to a refusal of `base`, exit 1 and no `RESULT` line, at the record's exit 0 and at its exit 1 ([`read_of`]), and returns a line for every change whose record the checker read instead. A case asserts the list empty behind its last record, so that one run names each record a missing rule lets through.
fn unrefused(state: &Path, base: &Value, refused: &[(&str, Change)]) -> Vec<String> {
    let mut read = Vec::new();
    for exit in [0, 1] {
        for (what, change) in refused {
            let result = read_of(state, base, exit, change);
            if result != (1, None) {
                read.push(format!("exit {exit}: {what}: {result:?}"));
            }
        }
    }
    read
}

/// At exit 0 and at exit 1 a true `seen.refill_time` stands beside exactly one `load` entry of the record's `spans`, and that entry and the refill's state the same acknowledged fills and no other row: a `completed` of 1 or more, equal in both, and a `hits`, a `refused`, a `failed`, a `fills_refused` and a `fills_failed` of 0. The refill replays the tape's load, each row once, and neither phase issues a get; the load is cut at its first fill that is not acknowledged, and the judge prints the refill's time only where every key is acknowledged and all five phases stand. The fixture's record passes, a load and a refill of eight fills, and so do a load and a refill of six, of one and of the most a `u64` holds. Refused, each by one member of the fixture's record: a refill of one, of six and of nine beside the load of eight; a refill of eight with a hit, with a refused get and with a failed get; a load with a failed fill, with a refused fill and with a get; and a refill whose `hits` is null or that states no `refused`. A record of a run whose judge printed no `fill-throughput`, which no relayed row holds to a `load` entry, is refused with that entry taken out, with it stated twice, with a `completed` there that is no unsigned whole number and with no `fills_failed` there, and a record whose arm "none" relayed no line reads its line with the entry taken out beside a `seen.refill_time` of false and of null.
#[test]
fn a_refill_seen_stands_beside_one_load_entry_of_the_refill_s_count_and_beside_no_get() {
    let source = include_str!("judged.rs");
    let usage = "unsigned whole number, or beside no entry whose phase is load, beside two, or beside a load entry that does\nnot state the same counts with a completed equal to the refill entry's.";
    let whole = whole();
    let phases = [0, 4].map(|at| &whole["spans"][at]["phase"]);
    assert_eq!(phases, ["load", "refill"], "{whole}");
    let fills = [0, 4].map(|at| &whole["spans"][at]["completed"]);
    assert_eq!(fills, [&json!(8), &json!(8)], "{whole}");
    assert_eq!(whole["seen"]["refill_time"], true, "{whole}");
    let dir = Dir::new();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    let most = u64::MAX;
    for (exit, reads) in [(0, &ok), (1, &cut)] {
        let formed = read_of(state, &whole, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: the fixture's record");
        for fills in [6, 1, most] {
            let both = read_of(state, &whole, exit, &|record| {
                record["spans"][0]["completed"] = fills.into();
                record["spans"][4]["completed"] = fills.into();
            });
            assert_eq!(&both, reads, "exit {exit}: a load and a refill of {fills}");
        }
    }
    let refused: [(&str, Change); 11] = [
        ("a refill of 1 beside a load of 8", &|record: &mut Value| {
            record["spans"][4]["completed"] = 1.into()
        }),
        ("a refill of 6 beside a load of 8", &|record: &mut Value| {
            record["spans"][4]["completed"] = 6.into()
        }),
        ("a refill of 9 beside a load of 8", &|record: &mut Value| {
            record["spans"][4]["completed"] = 9.into()
        }),
        ("a refill of 8 with a hit", &|record: &mut Value| {
            record["spans"][4]["hits"] = 1.into()
        }),
        ("a refill of 8 with a refused get", &|record: &mut Value| {
            record["spans"][4]["refused"] = 1.into()
        }),
        ("a refill of 8 with a failed get", &|record: &mut Value| {
            record["spans"][4]["failed"] = 1.into()
        }),
        ("a load with a failed fill", &|record: &mut Value| {
            record["spans"][0]["fills_failed"] = 1.into()
        }),
        ("a load with a refused fill", &|record: &mut Value| {
            record["spans"][0]["fills_refused"] = 1.into()
        }),
        ("a load with a hit", &|record: &mut Value| {
            record["spans"][0]["hits"] = 1.into()
        }),
        ("a refill with hits of null", &|record: &mut Value| {
            record["spans"][4]["hits"] = Value::Null
        }),
        ("a refill with no refused", &|record: &mut Value| {
            let span = record["spans"][4].as_object_mut().unwrap();
            span.remove("refused");
        }),
    ];
    let mut read = unrefused(state, &whole, &refused);

    // A run whose judge printed no `fill-throughput`: no relayed row holds its record to a `load` entry.
    let unfilled = run_of(&[NONE[0], NONE[1], NONE[2], NONE[3], NONE[5], NONE[6]]);
    assert_eq!(unfilled["seen"]["refill_time"], true, "{unfilled}");
    let relayed = unfilled["arms"]["none"]["targets"].as_array().unwrap();
    assert!(!relayed.contains(&json!(NONE_IDS[4])), "{unfilled}");
    assert_eq!(unfilled["spans"][0]["phase"], "load", "{unfilled}");
    let unloaded: [(&str, Change); 5] = [
        ("no load entry", &|record: &mut Value| {
            record["spans"].as_array_mut().unwrap().remove(0);
        }),
        ("a load of 8.0", &|record: &mut Value| {
            record["spans"][0]["completed"] = json!(8.0)
        }),
        ("a load of the text 8", &|record: &mut Value| {
            record["spans"][0]["completed"] = "8".into()
        }),
        ("two load entries", &|record: &mut Value| {
            let spans = record["spans"].as_array_mut().unwrap();
            spans.insert(0, spans[0].clone());
        }),
        ("a load with no fills_failed", &|record: &mut Value| {
            let span = record["spans"][0].as_object_mut().unwrap();
            span.remove("fills_failed");
        }),
    ];
    read.extend(unrefused(state, &unfilled, &unloaded));
    assert!(read.is_empty(), "read and not refused: {read:#?}");
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let formed = read_of(state, &unfilled, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: no fill-throughput relayed");
        for flag in [json!(false), Value::Null] {
            // An arm that relayed no line states no event as seen and is held to no list of spans.
            let unseen = read_of(state, &unfilled, exit, &|record| {
                record["spans"].as_array_mut().unwrap().remove(0);
                let word = if exit == 0 { "lines" } else { "exit" };
                record["arms"]["none"] = arm_stated(Some(word), &[], Some(&OWED_NONE));
                (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
                record["seen"] = json!({"first_recovered_hit": null, "refill_time": flag});
            });
            assert_eq!(&unseen, reads, "exit {exit}: no load, a flag of {flag}");
        }
    }
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
}

/// At exit 0 and at exit 1 a flag of `seen` that is true stands beside exactly one entry of the record's `spans` of its phase, `restart` for the first recovered hit and `refill` for the refill, whose `length_us` is at or above the flag's figure in whole microseconds. The passing record is a run's own: its restart span and its refill span each open at their command and close at the end of the row their figure reads, so each length equals its figure; the fixture's record, whose two spans are longer than the figures, passes as well. Refused, for each flag: no entry of its phase, an empty `spans` among them; two entries of its phase; a length one microsecond below the figure; and a length that is not stated or is no unsigned whole number. A flag of null asks for no entry: the record of a run cut ahead of its samples states an empty `spans` beside two flags of null and reads `judged:cut`. The case of a `spans` that is no list holds the empty list beside a flag of false.
#[test]
fn a_seen_flag_of_true_stands_beside_one_entry_of_its_phase_that_is_as_long_as_its_figure() {
    let source = include_str!("judged.rs");
    let usage = "under fills_refused or fills_failed beside completed, leaves a key that no acknowledgment holds. A flag of\ntrue stands beside exactly one entry of its phase, restart for seen.first_recovered_hit and refill for\nseen.refill_time, and that entry states a length_us, an unsigned whole number, at or above the flag's figure\nin whole microseconds: a record with no entry of the phase, with two, or with one that is shorter than the\nfigure or states no length ends with exit 1.";
    let run = Run::sampled(None, sampled_as(true, false));
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let formed = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    let both = json!({"first_recovered_hit": true, "refill_time": true});
    assert_eq!(formed["seen"], both, "{formed}");
    let phases = [3, 4].map(|at| &formed["spans"][at]["phase"]);
    assert_eq!(phases, ["restart", "refill"], "{formed}");
    let lengths = [3, 4].map(|at| formed["spans"][at]["length_us"].as_u64());
    assert_eq!(lengths, [Some(FIRST_HIT_US), Some(REFILL_US)], "{formed}");
    let figures = (&formed["first_recovered_hit"], &formed["refill_time"]);
    assert_eq!(figures, (&json!(60.250999), &json!(412.5)), "{formed}");
    let reads = (0, Some((json!(60250), json!(412.5))));
    let longer = holding();
    assert_eq!(figured(longer.path(), &|_| {}), reads, "the fixture");

    let dir = Dir::new();
    let state = dir.path();
    let read = |exit: u64, change: Change| {
        let mut record = formed.clone();
        if exit != 0 {
            record["exit"] = exit.into();
            record["undelivered"] = "BrokenPipe".into();
        }
        change(&mut record);
        std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
        let (exit, result) = checked(state);
        let read = |result: Value| (result["first_hit_ms"].clone(), result["refill_s"].clone());
        (exit, result.map(read))
    };
    let unstated = (0, Some((Value::Null, Value::Null)));
    for (exit, as_formed) in [(0, reads), (1, unstated)] {
        let equal = read(exit, &|_| {});
        assert_eq!(equal, as_formed, "exit {exit}: each length is its figure");
        let empty = read(exit, &|record| record["spans"] = json!([]));
        assert_eq!(empty, (1, None), "exit {exit}: an empty spans");
        for (at, phase, figure_us) in [(3, "restart", FIRST_HIT_US), (4, "refill", REFILL_US)] {
            let absent = read(exit, &|record| {
                record["spans"].as_array_mut().unwrap().remove(at);
            });
            assert_eq!(absent, (1, None), "exit {exit}: no {phase} entry");
            let twice = read(exit, &|record| {
                let spans = record["spans"].as_array_mut().unwrap();
                spans.insert(at, spans[at].clone());
            });
            assert_eq!(twice, (1, None), "exit {exit}: two {phase} entries");
            let short = read(exit, &|record| {
                record["spans"][at]["length_us"] = (figure_us - 1).into()
            });
            let what = "entry one microsecond below its figure";
            assert_eq!(short, (1, None), "exit {exit}: a {phase} {what}");
            for (what, length) in [
                ("null", Value::Null),
                ("a text", json!(figure_us.to_string())),
                ("a negative number", json!(-1)),
                ("a fraction", json!(figure_us as f64 + 0.5)),
            ] {
                let unread = read(exit, &|record| {
                    record["spans"][at]["length_us"] = length.clone()
                });
                let what = format!("a {phase} length that is {what}");
                assert_eq!(unread, (1, None), "exit {exit}: {what}");
            }
            let unstated = read(exit, &|record| {
                let span = record["spans"][at].as_object_mut().unwrap();
                span.remove("length_us");
            });
            assert_eq!(
                unstated,
                (1, None),
                "exit {exit}: a {phase} entry, no length"
            );
        }
    }

    let ended = run.ended(&inputs, Err("the bind: refused".to_owned()), true);
    let cut = published(&inputs, ended);
    let neither = json!({"first_recovered_hit": null, "refill_time": null});
    let stated = (&cut["spans"], &cut["seen"]);
    assert_eq!(stated, (&json!([]), &neither), "{cut}");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    let read = (&result["ok"], &result["reason_code"]);
    assert_eq!((exit, read), (0, (&json!(false), &json!("judged:cut"))));
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
}

/// At exit 0, the checker prints `first_hit_ms` for a one-hit `restart` span beside `seen.first_recovered_hit = true`; at exit 1 the same record is admitted and both figures are null, as for every record whose exit is not 0. For a zero-hit `restart` span beside `seen.first_recovered_hit = false`, it prints a null `first_hit_ms`.
#[test]
fn a_first_recovered_hit_seen_beside_a_restart_span_of_one_hit_reads_its_figure() {
    let dir = holding();
    let state = dir.path();
    let read = (0, Some((json!(60250), json!(412.5))));
    let one = figured(state, &|record| restarted(record, 1));
    assert_eq!(one, read, "exit 0: a restart span of one hit");
    let exit = figured(state, &|record| {
        restarted(record, 1);
        record["exit"] = 1.into();
        record["undelivered"] = "BrokenPipe".into();
    });
    let unstated = (0, Some((Value::Null, Value::Null)));
    assert_eq!(exit, unstated, "exit 1: a restart span of one hit");
    let unseen = figured(state, &|record| {
        restarted(record, 0);
        record["first_recovered_hit"] = json!(120.0);
        record["seen"]["first_recovered_hit"] = false.into();
    });
    let no_hit = (0, Some((Value::Null, json!(412.5))));
    assert_eq!(unseen, no_hit, "no hit seen in a span of no hit");
}

/// The checker reads the record that stands for the run and cycle, whichever measure published it, and its three texts say so: the module's doc, the usage text and the doc of `resulted` each state that a caller takes `RESULT` for a measure only where that measure exited 0 and its lines were captured. Here the record of an earlier measure stands in the state directory and no later measure has published: the checker prints that record's `ok`, with nothing of a later attempt. Each of the three texts states the replacement of an earlier record by a run whose retirement was refused with its condition: the run ends with the owner lock held, and its pins, its identity record and its identity claim still stand under that lock.
#[test]
fn the_checker_reads_the_record_that_stands_and_its_texts_state_the_caller_s_precondition() {
    let source = include_str!("judged.rs");
    for (text, times) in [
        ("whichever measure of the run and cycle published it", 2),
        ("whichever measure published it", 1),
        ("only where that measure exited 0", 2),
        ("saw that measure exit 0 and captured its lines", 1),
        ("which retires none of them", 2),
        ("and so retired none", 1),
        (
            "regular earlier record that stood unchanged by its own record of exit 1",
            3,
        ),
        ("only where it ends with the owner lock held", 3),
        (
            "its pins of the three output names, its identity record and",
            3,
        ),
        ("identity claim still stand under that lock", 3),
        ("leaves the earlier record in place where one of them", 3),
        ("by its own record of exit 1;", 0),
        ("by its own record of exit 1,", 0),
        ("one that retires none of them", 0),
        ("or that retired none", 0),
    ] {
        assert_eq!(source.matches(text).count(), times, "{text}");
    }
    let state = holding();
    let (status, result) = checked(state.path());
    assert_eq!(status, 0);
    assert_eq!(result.expect("the line")["ok"], true);
}

/// The refusals of an arm's member hold at every exit, and the usage text names both: an arm stated as printed with a word or as withheld with none, and an arm stated as printed with no relayed target or with an `owed` that is null or an empty list. A record of exit 1 with such an arm ends with exit 1 and no `RESULT` line, where a record of exit 1 otherwise reads `judged:cut`, also with an arm stated as withheld beside an `owed` of null. The records are a candidate's, whose `owed` is held to no list of the kind's own.
#[test]
fn the_usage_text_names_both_refusals_of_an_arm_s_member_and_each_holds_at_every_exit() {
    let source = include_str!("judged.rs");
    for (text, times) in [
        (
            "Exit 1 as well, at every exit, for an arm of the record that is stated as printed with a word of why not or as\nwithheld with none, and for an arm stated as printed with no relayed target or with an owed that is null or an\nempty list, and for an arm stated as withheld that lists a relayed target. An arm stated as withheld can state\nan owed of null.",
            1,
        ),
        (
            "to none of these contradictions of exit 0 and, where no other rule of this text refuses it, reads judged:cut:",
            1,
        ),
        ("to none of these, and reads judged:cut", 0),
    ] {
        assert_eq!(source.matches(text).count(), times, "{text}");
    }
    let dir = holding();
    let state = dir.path();
    let read = |capture: Value| {
        changed(state, &|record| {
            record["exit"] = 1.into();
            record["class"] = "candidate".into();
            record["targets_sha256"] = "5e".repeat(32).into();
            (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
            record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
            let none = arm_stated(None, &OWED_NONE, Some(&OWED_NONE));
            record["arms"] = json!({"none": none, "capture": capture.clone()});
        })
    };
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let whole = arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE));
    assert_eq!(read(whole), cut, "premise: a record of exit 1");
    let withheld = arm_stated(Some("judge"), &[], None);
    assert_eq!(read(withheld), cut, "withheld beside an owed of null");
    let stated = |printed: bool, withheld: Value| json!({"printed": printed, "withheld": withheld, "targets": OWED_CAPTURE, "owed": OWED_CAPTURE});
    let refused = [
        (stated(true, "judge".into()), "printed with a word"),
        (stated(false, Value::Null), "withheld with none"),
        (
            arm_stated(None, &[], Some(&OWED_CAPTURE)),
            "no relayed target",
        ),
        (arm_stated(None, &OWED_CAPTURE, None), "an owed of null"),
        (arm_stated(None, &OWED_CAPTURE, Some(&[])), "an empty owed"),
        (
            arm_stated(Some("judge"), &OWED_CAPTURE, Some(&OWED_CAPTURE)),
            "withheld with a relayed target",
        ),
    ];
    for (capture, row) in refused {
        assert_eq!(read(capture), (1, None), "{row}");
    }
}

/// `ok` reflects the published record alone. If line delivery, record amendment, and record removal all fail, the measure exits with status 1, but the checker reports `ok: true` from the surviving `exit: 0` record.
#[test]
fn a_record_of_exit_0_left_by_a_failed_repair_reads_ok_and_the_texts_name_that_limit() {
    let source = include_str!("judged.rs");
    for text in [
        "reads the published record alone: the measure publishes it ahead of its lines",
        "neither a normal exit of the measure nor a delivery of its lines",
        "ended between the record's publication and the last write of its output",
        "behind a write that failed and ahead of its removal of the record",
        "amendment of the record and its removal both failed",
    ] {
        assert_eq!(source.matches(text).count(), 3, "{text}");
    }
    assert_eq!(source.matches("the last line's delivery").count(), 0);
    assert_eq!(source.matches("were not delivered states").count(), 0);
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 10), "both arms");
    let exit = unrepaired(&inputs, ended);
    assert_eq!(exit, 1, "the measure's status");
    let text = std::fs::read_to_string(run.state.path().join(RECORD)).unwrap();
    let record: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (&record["exit"], &record["undelivered"]),
        (&json!(0), &Value::Null),
        "the record left at the name"
    );
    let (status, result) = checked(run.state.path());
    assert_eq!(status, 0);
    assert_eq!(result.expect("the line")["ok"], true);
}

/// The checker requires both arms of a candidate record to print at least one line. If either arm is withheld with `lines` beside a whole other arm, the checker returns `judged:lines` even when the withheld arm has empty `targets` and `owed`.
#[test]
fn an_arm_withheld_with_lines_beside_an_empty_owed_reads_judged_lines() {
    let source = include_str!("judged.rs");
    for (text, times) in [
        ("both arms printed one line or more, whatever they owe", 3),
        ("whose sealed copy of the targets file holds no row", 3),
        ("are read ahead of", 2),
        ("The reasons stand in this order", 1),
    ] {
        assert_eq!(source.matches(text).count(), times, "{text}");
    }
    let dir = holding();
    let state = dir.path();
    let read = |none: Value, capture: Value, lines: u64| {
        let mut record = whole();
        record["class"] = "candidate".into();
        record["targets_sha256"] = "5e".repeat(32).into();
        (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
        record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
        record["arms"] = json!({"none": none, "capture": capture});
        record["measures"] = lines.into();
        std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
        let (exit, result) = checked(state);
        let result = result.expect("a RESULT line");
        (exit, result["ok"].clone(), result["reason_code"].clone())
    };
    let none = || arm_stated(None, &OWED_NONE, Some(&OWED_NONE));
    let capture = || arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE));
    let empty = || arm_stated(Some("lines"), &[], Some(&[]));
    let restart = whole()["opens"][1]["reason_code"].clone();
    let whole = (0, json!(true), restart);
    assert_eq!(read(none(), capture(), 8), whole, "both arms printed");
    let lines = (0, json!(false), json!("judged:lines"));
    assert_eq!(read(none(), empty(), 5), lines, "the capture arm");
    assert_eq!(read(empty(), capture(), 3), lines, "the arm none");
}

/// A `targets_sha256` that is a number, a boolean, a list or an object is refused at exit 0 and at exit 1, beside the class of a run with no targets file and beside the class `candidate`, and so is a text that is no digest: the empty text, a digest in capitals and one of 63 digits. The same records with a `targets_sha256` of null, or of a digest's text, are read. The class is held to the classes the measure case runs under: `baseline` and `noise` stand beside null and `candidate` beside a digest, and `characterization`, another text and a class that is no text are refused beside either.
#[test]
fn a_targets_sha256_that_is_neither_null_nor_a_digest_is_refused_beside_either_class() {
    let dir = holding();
    let state = dir.path();
    let digest = json!("5e".repeat(32));
    let read = |exit: u64, class: &Value, targets: &Value| {
        changed(state, &|record| {
            if exit != 0 {
                record["exit"] = exit.into();
                record["undelivered"] = "BrokenPipe".into();
            }
            record["class"] = class.clone();
            record["targets_sha256"] = targets.clone();
            unlisted(record, "made.first-recovered-hit");
            unlisted(record, "made.refill-time");
            (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
            record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
        })
    };
    let whole = whole();
    let stated = (&whole["targets_sha256"], &whole["class"]);
    assert_eq!(stated, (&Value::Null, &json!("baseline")), "{whole}");
    let others = [
        json!(7),
        json!(true),
        json!([digest]),
        json!({"sha256": digest}),
        json!(""),
        json!("5E".repeat(32)),
        json!("5e".repeat(32)[1..]),
    ];
    let unadmitted = [
        json!("characterization"),
        json!("another"),
        json!(""),
        json!(7),
        Value::Null,
        json!(["baseline"]),
    ];
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    for (exit, reads) in [(0, ok), (1, cut)] {
        for class in ["baseline", "noise"] {
            let null = read(exit, &json!(class), &Value::Null);
            assert_eq!(null, reads, "exit {exit}: null beside {class}");
            let sealed = read(exit, &json!(class), &digest);
            assert_eq!(sealed, (1, None), "exit {exit}: a digest beside {class}");
        }
        let text = read(exit, &json!("candidate"), &digest);
        assert_eq!(text, reads, "exit {exit}: a digest beside a candidate");
        for other in &others {
            for class in ["baseline", "candidate"] {
                let refused = read(exit, &json!(class), other);
                assert_eq!(refused, (1, None), "exit {exit}: {other} beside {class}");
            }
        }
        for class in &unadmitted {
            for targets in [&Value::Null, &digest] {
                let refused = read(exit, class, targets);
                assert_eq!(refused, (1, None), "exit {exit}: {class} beside {targets}");
            }
        }
    }
}

/// The share rule withholds the capture arm in [`SHARED`] because the `saturation` span's `in_flight_us` falls one microsecond below `ceil(0.95 × length_us)`.
static SHARED: LazyLock<String> = LazyLock::new(|| {
    let mut run = run();
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let span = &mut run.capture.spans[1];
    span.flight.in_flight_us = (span.length_us * 95).div_ceil(100) - 1;
    published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    std::fs::read_to_string(run.state.path().join(RECORD)).unwrap()
});

/// `shared` checks each mutation of [`SHARED`] in isolation. It returns the checker's exit code and the `RESULT` line's `(ok, reason_code)` pair, with `None` for a missing line.
fn shared(change: &dyn Fn(&mut Value)) -> (i32, Option<(Value, Value)>) {
    let dir = Dir::new();
    let mut record: Value = serde_json::from_str(&SHARED).unwrap();
    change(&mut record);
    std::fs::write(dir.path().join(RECORD), format!("{record}\n")).unwrap();
    let (exit, result) = checked(dir.path());
    let read = |result: Value| (result["ok"].clone(), result["reason_code"].clone());
    (exit, result.map(read))
}

/// `share_withheld` returns the expected checker exit code and `RESULT` fields `(ok, reason_code)` for a capture arm withheld as `share`.
fn share_withheld() -> (i32, Option<(Value, Value)>) {
    (0, Some((json!(false), json!("judged:capture-withheld"))))
}

/// The checker accepts a valid `share` withholding record (exit 0) while reporting the capture outcome as `judged:capture-withheld`.
#[test]
fn a_published_record_of_the_word_share_states_a_capture_that_agrees_with_the_word() {
    let record: Value = serde_json::from_str(&SHARED).unwrap();
    assert_eq!((&record["exit"], &record["cut"]), (&json!(0), &Value::Null));
    let arm = arm_stated(Some("share"), &[], Some(&OWED_CAPTURE));
    assert_eq!(record["arms"]["capture"], arm);
    let capture = &record["capture"];
    let marks = ["cut", "judge"].map(|mark| capture.get(mark));
    assert_eq!(marks, [Some(&Value::Null); 2]);
    assert_eq!(capture["pass"]["intact"], true);
    assert!(capture["samples_sha256"].is_string(), "{capture}");
    let spans = capture["spans"].as_array().expect("the capture spans");
    let stated = |span: &Value| (span["phase"].clone(), span["released_us"].clone());
    let stated: Vec<(Value, Value)> = spans.iter().map(stated).collect();
    let two = ["steady", "saturation"].map(|phase| (json!(phase), json!(0)));
    assert_eq!(stated, two);
    assert_eq!(shared(&|_| {}), share_withheld());
}

/// A record that states the word `share` beside a `capture.cut` that is a text is refused: a cut tenure's arm states the word `cut`.
#[test]
fn a_capture_arm_withheld_as_share_beside_a_capture_cut_is_refused() {
    let cut = shared(&|record| record["capture"]["cut"] = "capture-end".into());
    assert_eq!(cut, (1, None));
    assert_eq!(shared(&|_| {}), share_withheld(), "the published record");
}

/// A record that states the word `share` beside a `capture.judge` that is a text is refused: the capture judge runs only for an arm that stands.
#[test]
fn a_capture_arm_withheld_as_share_beside_a_refusal_of_the_capture_judge_is_refused() {
    let judge = shared(&|record| record["capture"]["judge"] = "made: refused".into());
    assert_eq!(judge, (1, None));
    assert_eq!(shared(&|_| {}), share_withheld(), "the published record");
}

/// A record that states the word `share` beside a `capture.pass.intact` of false is refused: such an arm states the word `pass`.
#[test]
fn a_capture_arm_withheld_as_share_beside_a_pass_that_did_not_end_intact_is_refused() {
    let pass = shared(&|record| record["capture"]["pass"]["intact"] = false.into());
    assert_eq!(pass, (1, None));
    assert_eq!(shared(&|_| {}), share_withheld(), "the published record");
}

/// A record that states the word `share` beside a `capture.samples_sha256` of null is refused: such an arm states the word `samples`. A text of 63 digits there is refused as well.
#[test]
fn a_capture_arm_withheld_as_share_beside_a_capture_digest_of_null_is_refused() {
    let digest = shared(&|record| record["capture"]["samples_sha256"] = Value::Null);
    assert_eq!(digest, (1, None));
    let short = shared(&|record| record["capture"]["samples_sha256"] = "5".repeat(63).into());
    assert_eq!(short, (1, None), "a digest of 63 digits");
    assert_eq!(shared(&|_| {}), share_withheld(), "the published record");
}

/// Sets `length_us` and `in_flight_us` of the capture span at index `at` of `record`.
fn spanned(record: &mut Value, at: usize, length: u64, flown: u64) {
    let span = &mut record["capture"]["spans"][at];
    (span["length_us"], span["in_flight_us"]) = (length.into(), flown.into());
}

/// The 95 percent threshold includes equality and applies even when the cross-products exceed `u64::MAX`.
#[test]
fn a_capture_arm_withheld_as_share_beside_two_spans_at_exactly_95_percent_is_refused() {
    let exact = shared(&|record| {
        spanned(record, 0, 2_000_000, 1_900_000);
        spanned(record, 1, 2_000_000, 1_900_000);
    });
    assert_eq!(exact, (1, None), "both spans at 95 percent");
    let most = shared(&|record| {
        spanned(record, 0, u64::MAX, u64::MAX);
        spanned(record, 1, u64::MAX, u64::MAX);
    });
    assert_eq!(most, (1, None), "both spans in flight whole, past 64 bits");
    assert_eq!(shared(&|_| {}), share_withheld(), "the published record");
}

/// One span a microsecond under 95 percent, the steady or the saturation, beside the other at exactly 95 percent reads `judged:capture-withheld`, also where the cross-products exceed `u64::MAX`.
#[test]
fn a_capture_arm_withheld_as_share_beside_one_span_a_microsecond_under_95_percent_reads_capture_withheld()
 {
    for at in [0, 1] {
        let under = shared(&|record| {
            spanned(record, 0, 2_000_000, 1_900_000);
            spanned(record, 1, 2_000_000, 1_900_000);
            spanned(record, at, 2_000_000, 1_899_999);
        });
        assert_eq!(under, share_withheld(), "{at}: one microsecond under");
        let below = u64::MAX / 100 * 95;
        let most = shared(&|record| {
            spanned(record, 0, u64::MAX, u64::MAX);
            spanned(record, 1, u64::MAX, u64::MAX);
            spanned(record, at, u64::MAX, below);
        });
        assert_eq!(most, share_withheld(), "{at}: under, past 64 bits");
    }
}

/// When `cut` is null, a `share` record requires a `steady` span followed by a `saturation` span, each with `length_us`, `in_flight_us`, and `released_us`. If either span has `length_us == 0` or `released_us > 0`, `shared` returns `share_withheld()`: the span that released states one microsecond released and the rest of its length in flight, so its two parts lie inside it.
#[test]
fn a_capture_arm_withheld_as_share_states_the_two_spans_of_a_tenure_with_no_cut() {
    let unstated = |span: &mut Value, member: &str| {
        span.as_object_mut().unwrap().remove(member);
    };
    let refused: [(&str, Change); 7] = [
        ("the saturation removed", &|capture: &mut Value| {
            capture["spans"].as_array_mut().unwrap().truncate(1)
        }),
        ("the steady removed", &|capture: &mut Value| {
            capture["spans"].as_array_mut().unwrap().remove(0);
        }),
        ("no span", &|capture: &mut Value| {
            capture["spans"] = json!([])
        }),
        ("a third span", &|capture: &mut Value| {
            let third = capture["spans"][1].clone();
            capture["spans"].as_array_mut().unwrap().push(third)
        }),
        (
            "a steady under the saturation's name",
            &|capture: &mut Value| capture["spans"][0]["phase"] = "saturation".into(),
        ),
        ("a span with no released_us", &|capture: &mut Value| {
            unstated(&mut capture["spans"][0], "released_us")
        }),
        ("no count of microseconds", &|capture: &mut Value| {
            capture["spans"][1]["in_flight_us"] = json!(-1)
        }),
    ];
    for (what, change) in refused {
        let read = shared(&|record| change(&mut record["capture"]));
        assert_eq!(read, (1, None), "{what}");
    }
    for at in [0, 1] {
        let empty = shared(&|record| {
            spanned(record, 0, 2_000_000, 2_000_000);
            spanned(record, 1, 2_000_000, 2_000_000);
            spanned(record, at, 0, 0);
        });
        assert_eq!(empty, share_withheld(), "{at}: a span of no length");
        let released = shared(&|record| {
            spanned(record, 0, 2_000_000, 2_000_000);
            spanned(record, 1, 2_000_000, 2_000_000);
            spanned(record, at, 2_000_000, 1_999_999);
            record["capture"]["spans"][at]["released_us"] = 1.into();
        });
        assert_eq!(released, share_withheld(), "{at}: a span that released");
    }
}

/// The text of a pass's own early end that the cases of `capture.pass.ended` set: a refused proof, as the tenure states it.
const EARLY: &str = "capture-proof Released";

/// A record of exit 0 that states its capture arm as printed is refused where its `capture.pass.ended` is a text and where the member is absent.
#[test]
fn a_printed_capture_arm_beside_a_pass_ended_that_is_not_null_is_refused() {
    let dir = holding();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let whole = whole();
    let pass = &whole["capture"]["pass"];
    assert_eq!(pass.get("ended"), Some(&Value::Null), "{pass}");
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");
    let text = changed(state, &|record| {
        record["capture"]["pass"]["ended"] = EARLY.into();
    });
    assert_eq!(text, (1, None), "an early end of the pass");
    let unstated = changed(state, &|record| {
        let pass = record["capture"]["pass"].as_object_mut().unwrap();
        pass.remove("ended");
    });
    assert_eq!(unstated, (1, None), "no pass.ended");
    assert_eq!(changed(state, &|_| {}), ok, "the whole record once more");
}

/// A record of exit 0 and no cut that states the word `share` is refused where its `capture.pass.ended` is a text and where the member is absent.
#[test]
fn a_capture_arm_withheld_as_share_beside_a_pass_ended_that_is_not_null_is_refused() {
    let text = shared(&|record| record["capture"]["pass"]["ended"] = EARLY.into());
    assert_eq!(text, (1, None), "an early end of the pass");
    let unstated = shared(&|record| {
        let pass = record["capture"]["pass"].as_object_mut().unwrap();
        pass.remove("ended");
    });
    assert_eq!(unstated, (1, None), "no pass.ended");
    assert_eq!(shared(&|_| {}), share_withheld(), "the published record");
}

/// When a capture span ends in a cut, `capture.cut_span` records its phase, its sampled row counts and the count of its hits that reported from the draining state.
fn cut_span() -> Value {
    json!({"completed": 2, "failed": 0, "hits": 1, "hits_from_draining": 0, "phase": "steady", "refused": 1})
}

/// At every exit, a `capture.cut_span` that is not null states `hits_from_draining` as an unsigned whole number, or the record is refused with no `RESULT` line. A record whose capture arm is withheld with the word `cut` beside such a span reads `judged:lines` at exit 0 and `judged:cut` at exit 1 where the span states the count, 0 or more, and is refused at both exits where the span lacks the member or states it as a text, a negative number or a fraction.
#[test]
fn a_cut_span_that_states_no_count_of_its_hits_from_draining_is_refused_at_every_exit() {
    let dir = holding();
    let state = dir.path();
    let read = |exit: u64, span: Value| {
        changed(state, &|record| {
            record["exit"] = exit.into();
            let relayed = record["arms"]["none"]["targets"].as_array().unwrap().len();
            record["measures"] = relayed.into();
            record["arms"]["capture"] = arm_stated(Some("cut"), &[], Some(&OWED_CAPTURE));
            record["capture"]["cut"] = "clock".into();
            record["capture"]["cut_span"] = span.clone();
        })
    };
    let with = |count: Value| {
        let mut span = cut_span();
        span["hits_from_draining"] = count;
        span
    };
    let mut lacking = cut_span();
    lacking
        .as_object_mut()
        .unwrap()
        .remove("hits_from_draining");
    for (exit, reason) in [(0, "judged:lines"), (1, "judged:cut")] {
        let stands = (0, Some((json!(false), json!(reason))));
        assert_eq!(
            read(exit, cut_span()),
            stands,
            "a count of 0 at exit {exit}"
        );
        assert_eq!(read(exit, with(json!(3))), stands, "a count at exit {exit}");
        assert_eq!(
            read(exit, Value::Null),
            stands,
            "no cut span at exit {exit}"
        );
        for (span, row) in [
            (lacking.clone(), "no member"),
            (with(json!("1")), "a text"),
            (with(json!(-1)), "a negative number"),
            (with(json!(1.5)), "a fraction"),
            (with(Value::Null), "null"),
        ] {
            assert_eq!(read(exit, span), (1, None), "{row} at exit {exit}");
        }
    }
}

/// For an exit-0 record with `arms.capture.printed` set to `true`, the checker requires an explicit `null` in `capture.cut_span` to report `ok`.
#[test]
fn a_printed_capture_arm_beside_a_cut_span_that_is_not_null_is_refused() {
    let dir = holding();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let whole = whole();
    let capture = &whole["capture"];
    assert_eq!(whole["arms"]["capture"]["printed"], true, "{whole}");
    assert_eq!(capture.get("cut_span"), Some(&Value::Null), "{capture}");
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");
    let span = changed(state, &|record| record["capture"]["cut_span"] = cut_span());
    assert_eq!(span, (1, None), "a span that ended in a cut");
    let unstated = changed(state, &|record| {
        let capture = record["capture"].as_object_mut().unwrap();
        capture.remove("cut_span");
    });
    assert_eq!(unstated, (1, None), "no cut_span");
    let null = changed(state, &|record| record["capture"]["cut_span"] = Value::Null);
    assert_eq!(null, ok, "a cut_span of null");
}

/// For an exit-0 record with a top-level `cut` of `null` and a capture arm withheld as `share`, the checker requires an explicit `null` in `capture.cut_span` to report `judged:capture-withheld`.
#[test]
fn a_capture_arm_withheld_as_share_beside_a_cut_span_that_is_not_null_is_refused() {
    let span = shared(&|record| record["capture"]["cut_span"] = cut_span());
    assert_eq!(span, (1, None), "a span that ended in a cut");
    let unstated = shared(&|record| {
        let capture = record["capture"].as_object_mut().unwrap();
        capture.remove("cut_span");
    });
    assert_eq!(unstated, (1, None), "no cut_span");
    let null = shared(&|record| {
        let capture = &mut record["capture"];
        assert_eq!(capture.get("cut_span"), Some(&Value::Null), "{capture}");
        capture["cut_span"] = Value::Null;
    });
    assert_eq!(null, share_withheld(), "a cut_span of null");
}

/// A `capture.pass.ended` that is a text beside a `capture.cut` of null is refused at exit 0 and at exit 1, where the same record without that text reads `judged:lines` and `judged:cut`.
#[test]
fn a_capture_cut_of_null_beside_a_pass_ended_that_is_a_text_is_refused_at_every_exit() {
    let dir = holding();
    let state = dir.path();
    let reads = |reason: &str| (0, Some((json!(false), json!(reason))));
    let refused_judge = |record: &mut Value| {
        record["arms"]["capture"] = arm_stated(Some("judge"), &[], Some(&OWED_CAPTURE));
        record["capture"]["judge"] = "made: refused".into();
    };
    let undelivered = |record: &mut Value| {
        record["exit"] = 1.into();
        record["undelivered"] = "BrokenPipe".into();
    };
    let judge = changed(state, &|record| refused_judge(record));
    assert_eq!(judge, reads("judged:lines"), "a refused capture judge");
    let judge = changed(state, &|record| {
        refused_judge(record);
        record["capture"]["pass"]["ended"] = EARLY.into();
    });
    assert_eq!(judge, (1, None), "exit 0: an early end beside no cut");
    let exit = changed(state, &|record| undelivered(record));
    assert_eq!(exit, reads("judged:cut"), "a record of exit 1");
    let exit = changed(state, &|record| {
        undelivered(record);
        record["capture"]["pass"]["ended"] = EARLY.into();
    });
    assert_eq!(exit, (1, None), "exit 1: an early end beside no cut");
}

/// A published record of a run whose pass ended early states one text under `capture.cut` and `capture.pass.ended`, withholds its capture arm with the word `cut` and reads `judged:lines`.
#[test]
fn a_run_whose_pass_ended_early_states_both_texts_and_reads_judged_lines() {
    let run = run_abandoned(Some(FIRST_US + 600_000));
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    assert_eq!((&record["exit"], &record["cut"]), (&json!(0), &Value::Null));
    assert_eq!(record["arms"]["capture"]["withheld"], "cut");
    let capture = &record["capture"];
    assert!(capture["cut"].is_string(), "{capture}");
    assert_eq!(capture["pass"]["ended"], capture["cut"], "{capture}");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    let stated = (&result["ok"], &result["reason_code"]);
    assert_eq!((exit, stated), (0, (&json!(false), &json!("judged:lines"))));
}

/// Only records with `exit == 0` and `arms.none.printed == true` require a top-level `samples_sha256`, and it must hold 64 lowercase hexadecimal digits: an empty text, 62 digits, uppercase digits and a letter past `f` are refused.
#[test]
fn a_record_of_exit_0_with_a_printed_arm_none_beside_a_samples_sha256_that_is_no_text_is_refused() {
    let dir = holding();
    let state = dir.path();
    let whole = whole();
    let printed = &whole["arms"]["none"]["printed"];
    assert_eq!((&whole["exit"], printed), (&json!(0), &json!(true)));
    assert!(whole["samples_sha256"].is_string(), "{whole}");
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");
    let null = changed(state, &|record| record["samples_sha256"] = Value::Null);
    assert_eq!(null, (1, None), "a digest of null");
    let number = changed(state, &|record| record["samples_sha256"] = 7.into());
    assert_eq!(number, (1, None), "a digest that is a number");
    let unstated = changed(state, &|record| {
        record.as_object_mut().unwrap().remove("samples_sha256");
    });
    assert_eq!(unstated, (1, None), "no digest");
    let texts = [
        String::new(),
        "5a".repeat(31),
        "5A".repeat(32),
        "5g".repeat(32),
    ];
    for text in &texts {
        let read = changed(state, &|record| {
            record["samples_sha256"] = text.as_str().into()
        });
        assert_eq!(read, (1, None), "a text that is no digest: {text:?}");
    }

    let reads = |reason: &str| (0, Some((json!(false), json!(reason))));
    let exit = changed(state, &|record| {
        record["exit"] = 1.into();
        record["samples_sha256"] = Value::Null;
    });
    assert_eq!(exit, reads("judged:cut"), "a record of exit 1");
    let withheld = changed(state, &|record| {
        record["samples_sha256"] = Value::Null;
        record["arms"]["none"] = arm_stated(Some("lines"), &[], Some(&OWED_NONE));
        record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
    });
    assert_eq!(withheld, reads("judged:lines"), "a withheld arm none");
    assert_eq!(changed(state, &|_| {}), ok, "the whole record once more");
}

/// At `exit` 0 or 1, printed and `share`-withheld capture arms require `capture.open.open == "cold"`. The `share` requirement also applies when `cut == "capture-end"`. A `cut`-withheld capture arm permits `capture.open.open == "warm"`.
#[test]
fn a_capture_arm_printed_or_withheld_as_share_is_read_beside_a_capture_open_of_cold_alone() {
    let dir = holding();
    let state = dir.path();
    let withheld: Value = serde_json::from_str(&SHARED).unwrap();
    for record in [&whole(), &withheld] {
        assert_eq!(record["capture"]["open"]["open"], "cold", "{record}");
    }
    let others: [(&str, Change); 9] = [
        ("warm", &|capture: &mut Value| {
            capture["open"]["open"] = "warm".into()
        }),
        ("refused", &|capture: &mut Value| {
            capture["open"]["open"] = "refused".into()
        }),
        ("a word in capitals", &|capture: &mut Value| {
            capture["open"]["open"] = "Cold".into()
        }),
        ("a word of null", &|capture: &mut Value| {
            capture["open"]["open"] = Value::Null
        }),
        ("a truth", &|capture: &mut Value| {
            capture["open"]["open"] = true.into()
        }),
        ("the word under another member", &|capture: &mut Value| {
            capture["open"] = json!({"word": "cold"})
        }),
        ("an open that is a text", &|capture: &mut Value| {
            capture["open"] = "cold".into()
        }),
        ("an open of null", &|capture: &mut Value| {
            capture["open"] = Value::Null
        }),
        (
            "a capture with the member removed",
            &|capture: &mut Value| {
                capture.as_object_mut().unwrap().remove("open");
            },
        ),
    ];
    let ended = |record: &mut Value, exit: u64| {
        if exit != 0 {
            record["exit"] = exit.into();
            record["undelivered"] = "BrokenPipe".into();
        }
    };
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let stands = [(0, ok, share_withheld()), (1, cut.clone(), cut.clone())];
    for (exit, printed, shared_reads) in stands {
        let print = |change: Change| {
            changed(state, &|record| {
                ended(record, exit);
                change(&mut record["capture"]);
            })
        };
        let share = |change: Change| {
            shared(&|record| {
                ended(record, exit);
                change(&mut record["capture"]);
            })
        };
        assert_eq!(print(&|_| {}), printed, "exit {exit}: printed beside cold");
        assert_eq!(
            share(&|_| {}),
            shared_reads,
            "exit {exit}: share beside cold"
        );
        for (what, change) in others {
            let read = print(change);
            assert_eq!(read, (1, None), "exit {exit}: printed beside {what}");
            let read = share(change);
            assert_eq!(read, (1, None), "exit {exit}: share beside {what}");
        }
    }
    let cut_share = |change: Change| {
        shared(&|record| {
            record["cut"] = "capture-end".into();
            change(&mut record["capture"]);
        })
    };
    assert_eq!(cut_share(&|_| {}), cut, "share and a cut beside cold");
    for (what, change) in others {
        let read = cut_share(change);
        assert_eq!(read, (1, None), "share and a cut beside {what}");
    }
    let unfresh = changed(state, &|record| {
        record["arms"]["capture"] = arm_stated(Some("cut"), &[], Some(&OWED_CAPTURE));
        record["capture"]["cut"] = "open: a warm open".into();
        record["capture"]["open"]["open"] = "warm".into();
    });
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    assert_eq!(unfresh, lines, "the word cut beside an open of warm");
}

/// At every exit a capture arm stated as printed, or as withheld with the word `share`, stands beside an open that states an `owner_file` of false and a `fallback` of null beside its word `cold`, each stated: the capture tenure's own rule of a fresh open. An open that read an owner file, one behind the harness's fallback and one that lacks a member each refuse the record, for a printed arm and for a `share` arm. A capture arm withheld with the word `cut` is held to no such open: the record of a tenure that cut itself as unfresh, behind an open that read an owner file, reads `judged:lines`.
#[test]
fn a_capture_arm_printed_or_withheld_as_share_is_read_beside_an_open_that_is_fresh_alone() {
    let source = include_str!("judged.rs");
    let usage = "word share, beside a capture whose open does not state the word cold, an owner_file of false and a fallback of\nnull, each stated: a record with no capture, a capture with no open, an open whose word is warm, refused or\nanother value, an open that read an owner file, an open behind the harness's fallback, and an open that lacks\none of the two members.";
    let dir = holding();
    let state = dir.path();
    let withheld: Value = serde_json::from_str(&SHARED).unwrap();
    for record in [&whole(), &withheld] {
        let open = record["capture"]["open"].as_object().expect("the open");
        let stated = (open.get("owner_file"), open.get("fallback"));
        assert_eq!(
            stated,
            (Some(&json!(false)), Some(&Value::Null)),
            "{record}"
        );
    }
    let unstated = |capture: &mut Value, member: &str| {
        capture["open"].as_object_mut().unwrap().remove(member);
    };
    let others: [(&str, Change); 7] = [
        ("an owner file read", &|capture: &mut Value| {
            capture["open"]["owner_file"] = true.into()
        }),
        ("no owner_file", &|capture: &mut Value| {
            unstated(capture, "owner_file")
        }),
        ("an owner_file of null", &|capture: &mut Value| {
            capture["open"]["owner_file"] = Value::Null
        }),
        ("an owner_file that is a text", &|capture: &mut Value| {
            capture["open"]["owner_file"] = "false".into()
        }),
        ("the harness's fallback", &|capture: &mut Value| {
            capture["open"]["fallback"] = "harness".into()
        }),
        ("no fallback", &|capture: &mut Value| {
            unstated(capture, "fallback")
        }),
        ("a fallback of false", &|capture: &mut Value| {
            capture["open"]["fallback"] = false.into()
        }),
    ];
    let ended = |record: &mut Value, exit: u64| {
        if exit != 0 {
            record["exit"] = exit.into();
            record["undelivered"] = "BrokenPipe".into();
        }
    };
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let stands = [(0, ok, share_withheld()), (1, cut.clone(), cut.clone())];
    for (exit, printed, shared_reads) in stands {
        let print = |change: Change| {
            changed(state, &|record| {
                ended(record, exit);
                change(&mut record["capture"]);
            })
        };
        let share = |change: Change| {
            shared(&|record| {
                ended(record, exit);
                change(&mut record["capture"]);
            })
        };
        assert_eq!(print(&|_| {}), printed, "exit {exit}: a printed arm");
        assert_eq!(share(&|_| {}), shared_reads, "exit {exit}: a share arm");
        for (what, change) in others {
            let read = print(change);
            assert_eq!(read, (1, None), "exit {exit}: printed beside {what}");
            let read = share(change);
            assert_eq!(read, (1, None), "exit {exit}: share beside {what}");
        }
    }

    let mut run = run();
    (run.capture, _) = unfresh(&plan(), &Dir::new());
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    let open = &record["capture"]["open"];
    assert_eq!(open["owner_file"], true, "the open read an owner file");
    let arm = arm_stated(Some("cut"), &[], Some(&OWED_CAPTURE));
    assert_eq!(record["arms"]["capture"], arm, "{record}");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    let read = (&result["ok"], &result["reason_code"]);
    assert_eq!((exit, read), (0, (&json!(false), &json!("judged:lines"))));
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
}

/// At `exit` 0 or 1, `capture` may relay only IDs in its `owed` list. The same rule applies to `none` when `targets_sha256` holds a digest. When `targets_sha256` is null, `none` may also relay `made.origin-load` without changing the result for either exit.
#[test]
fn an_arm_relays_ids_of_its_owed_list_alone_but_the_arm_none_with_no_targets_file() {
    let dir = holding();
    let state = dir.path();
    let stated = |ids: &[&str], owed: &[&str]| arm_stated(None, ids, Some(owed));
    let read = |exit: u64, sealed: bool, none: Value, capture: Value| {
        changed(state, &|record| {
            if exit != 0 {
                record["exit"] = exit.into();
                record["undelivered"] = "BrokenPipe".into();
            }
            if sealed {
                record["class"] = "candidate".into();
                record["targets_sha256"] = "5e".repeat(32).into();
                (record["first_recovered_hit"], record["refill_time"]) = (Value::Null, Value::Null);
                record["seen"] = json!({"first_recovered_hit": null, "refill_time": null});
            }
            record["arms"] = json!({"none": none.clone(), "capture": capture.clone()});
        })
    };
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let more = |ids: &[&'static str], id: &'static str| [ids, &[id]].concat();
    let capture = || stated(&OWED_CAPTURE, &OWED_CAPTURE);
    for (exit, reads) in [(0, ok), (1, cut)] {
        let plain = || stated(&NONE_IDS, &OWED_NONE);
        assert_eq!(read(exit, false, plain(), capture()), reads, "exit {exit}");
        let beside = stated(&more(&NONE_IDS, "made.origin-load"), &OWED_NONE);
        let read_beside = read(exit, false, beside, capture());
        assert_eq!(read_beside, reads, "exit {exit}: the arm none, no targets");
        for id in ["made.hit-latency-p90-capture", "made.fill-throughput"] {
            let other = stated(&more(&OWED_CAPTURE, id), &OWED_CAPTURE);
            let refused = read(exit, false, plain(), other);
            assert_eq!(refused, (1, None), "exit {exit}: the capture arm, {id}");
        }

        let rows = || stated(&OWED_NONE, &OWED_NONE);
        assert_eq!(read(exit, true, rows(), capture()), reads, "exit {exit}");
        for id in ["made.origin-load", "made.refill-time"] {
            let other = stated(&more(&OWED_NONE, id), &OWED_NONE);
            let refused = read(exit, true, other, capture());
            assert_eq!(refused, (1, None), "exit {exit}: the arm none, {id}");
        }
        let two = [OWED_NONE[0], OWED_NONE[2]];
        assert_eq!(
            read(exit, true, stated(&two, &two), capture()),
            reads,
            "exit {exit}: two rows owed and relayed"
        );
        let third = stated(&more(&two, OWED_NONE[1]), &two);
        let refused = read(exit, true, third, capture());
        assert_eq!(refused, (1, None), "exit {exit}: a row its copy lacks");
        let pair = [OWED_CAPTURE[0], OWED_CAPTURE[2]];
        let third = stated(&more(&pair, OWED_CAPTURE[1]), &pair);
        let refused = read(exit, true, rows(), third);
        assert_eq!(
            refused,
            (1, None),
            "exit {exit}: a capture row past its copy"
        );
    }
}

/// The stand-in judge's line of a measure of the kind that no arm owes.
const P90: &str =
    r#"MEASURE {"target": "made.hit-latency-p90", "value": 0.420, "low": 0.410, "high": 0.430}"#;

/// At every exit each id an arm states as relayed is the kind's word, a dot and a name of lower-case letters, digits and hyphens, and no id stands twice in its arm's list: the form the cell's `relayed` holds a judge's lines to ahead of the relay. The count of the record's lines follows each changed list, so each refused record is one that the count alone would take: the arm "none" with one of its ids twice, with an id of another kind, with an upper-case letter in a name, with an empty name and with no dot, and the capture arm with one of its owed ids twice. The arm "none" of a run with no targets file stays free of the owed list: a run whose judge also printed the kind's `hit-latency-p90`, which no arm owes, reads `ok` with that id in the list.
#[test]
fn an_arm_s_relayed_ids_are_ids_of_measures_of_the_kind_and_none_stands_twice() {
    let source = include_str!("judged.rs");
    let usage = "Exit 1 as well, at every exit, for an arm that relays a target that is not the\nkind's word, a dot and a name of lower-case letters, digits and hyphens, or that relays one target twice: the\nmeasure case takes a judge's lines only where each names a measure of the kind and no name stands twice.";
    assert_eq!(source.matches(usage).count(), 1, "the usage text");

    let dir = holding();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    assert_eq!(changed(state, &|_| {}), ok, "the whole record");
    let relayed = |exit: u64, arm: &'static str, id: &'static str| {
        changed(state, &|record| {
            if exit != 0 {
                record["exit"] = exit.into();
                record["undelivered"] = "BrokenPipe".into();
            }
            let ids = record["arms"][arm]["targets"].as_array_mut().unwrap();
            ids.push(id.into());
        })
    };
    let beside = relayed(0, "none", "made.origin-load");
    assert_eq!(beside, ok, "a further id of the kind, once");
    for (arm, id, what) in [
        ("none", "made.hit-throughput", "one of its ids twice"),
        ("none", "made.refill-time", "a recovery line's id twice"),
        ("none", "other.hit-latency-p90", "an id of another kind"),
        ("none", "made.Hit-latency-p90", "an upper-case letter"),
        ("none", "made.hit_latency", "a byte outside the alphabet"),
        ("none", "made.", "an empty name"),
        ("none", "madehit-latency-p90", "no dot"),
        ("none", "made", "the kind's word alone"),
        ("capture", OWED_CAPTURE[2], "an owed id twice"),
    ] {
        assert_eq!(relayed(0, arm, id), (1, None), "the arm {arm}: {what}");
    }
    assert_eq!(
        changed(state, &|record| {
            record["exit"] = 1.into();
            record["undelivered"] = "BrokenPipe".into();
        }),
        cut,
        "premise: a record of exit 1"
    );
    for (arm, id) in [
        ("none", "made.hit-throughput"),
        ("capture", OWED_CAPTURE[2]),
    ] {
        assert_eq!(relayed(1, arm, id), (1, None), "exit 1: the arm {arm}");
    }
    assert_eq!(relayed(1, "none", "other.hit-latency-p90"), (1, None));

    let run = run();
    let inputs = inputs(run.state.path(), false);
    let lines: Vec<&str> = NONE.iter().copied().chain([P90]).collect();
    judge_with(&inputs, &lines, 0);
    let record = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    let ids: Vec<&str> = NONE_IDS
        .iter()
        .copied()
        .chain(["made.hit-latency-p90"])
        .collect();
    let none = arm_stated(None, &ids, Some(&OWED_NONE));
    assert_eq!(record["arms"]["none"], none, "a line the arm does not owe");
    let (exit, result) = checked(run.state.path());
    let result = result.expect("a RESULT line");
    assert_eq!((exit, &result["ok"]), (0, &json!(true)), "{result}");
}

/// The record of a fixture run whose arm "none"'s stand-in judge printed `lines`, as the run's end published it.
fn run_of(lines: &[&str]) -> Value {
    let run = run();
    let inputs = inputs(run.state.path(), false);
    judge_with(&inputs, lines, 0);
    published(&inputs, run.ended(&inputs, Ok(&run.none), true))
}

/// At exit 0 and at exit 1 each row of the kind that an arm states as relayed stands beside exactly one entry of the row's phase that counts a row the judge can have measured: a hit for the hit rows, for `fill-latency-p99` the rows of `steady` that an acknowledged fill and the get it answers can be, and for `fill-throughput` a `load` entry of acknowledged fills alone, each of which a case of its own holds. The arm "none"'s entries are the record's `spans` and the capture arm's those of `capture.spans`. The passing record is a run's own, whose steady span holds one hit and one get that missed with its acknowledged fill and whose saturation span holds one hit, so each entry counts the rows that one row of each measure it carries needs and no more; the fixture's record passes as well. Refused, each by one change of that record: a steady entry of no hit, a saturation entry of no hit, a steady entry with a refused or a failed get or fill beside its three rows, a load entry of failed fills and of no row, no entry of a row's phase and two of them, a count that is not stated or is no unsigned whole number, and for the capture arm a steady and a saturation entry of no hit and, at exit 1, no entry and two. A measure that the table does not name is held to no entry of its own: a record that relays `hit-latency-p90`, none of the rows of `steady` and `load` and no `refill-time` reads its line beside its five entries. With those two entries taken out it is refused, as every record whose arm relays a line beside a list that is not whole, and so is the same record with `hit-latency-p50` relayed.
#[test]
fn a_relayed_row_of_the_kind_stands_beside_one_entry_of_its_phase_that_counts_a_row_of_its_measure()
{
    let source = include_str!("judged.rs");
    let usage = "Exit 1 as well, at every exit, for an arm that relays a row of the kind beside no entry of the row's phase,\nbeside two, or beside one that counts no row the judge can have measured. For the arm none the entries are\nthose of the record's spans: hit-latency-p50 and hit-latency-p99 stand beside a steady entry with hits of 1\nor more, hit-throughput beside a saturation entry with hits of 1 or more, fill-latency-p99 beside a steady\nentry whose completed is at or above its hits, refused and failed, twice its fills_refused and fills_failed,\nand 2, together, and\nfill-throughput beside a load entry with a completed of 1 or more and a hits, a refused, a failed, a\nfills_refused and a fills_failed of 0. For the capture arm the entries are those of capture.spans:\nhit-latency-p50-capture and hit-latency-p99-capture stand beside a steady entry with hits of 1 or more, and\nhit-throughput-capture beside a saturation entry with hits of 1 or more.";
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
    // The table names each row an arm can owe, and no other line of the judge.
    for measure in relay::NONE.iter().chain(&CAPTURED) {
        assert!(counting(measure).is_some(), "{measure}");
    }
    for measure in [
        "hit-latency-p90",
        "hit-latency-large-p99",
        "origin-load",
        "first-recovered-hit",
        "refill-time",
    ] {
        assert_eq!(counting(measure), None, "{measure}");
    }

    let run = Run::sampled(None, sampled_as(false, true));
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let lean = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    let none = arm_stated(None, &NONE_IDS, Some(&OWED_NONE));
    assert_eq!(lean["arms"]["none"], none, "{lean}");
    assert_eq!(lean["arms"]["capture"]["printed"], true, "{lean}");
    let counted = |span: &Value| {
        let count = |member: &str| span[member].as_u64().expect("a count");
        let others = ["refused", "failed", "fills_refused", "fills_failed"].map(count);
        (count("completed"), count("hits"), others)
    };
    let (load, steady) = (&lean["spans"][0], &lean["spans"][1]);
    let saturation = &lean["spans"][2];
    let phases = [load, steady, saturation].map(|span| &span["phase"]);
    assert_eq!(phases, ["load", "steady", "saturation"], "{lean}");
    assert_eq!(counted(load), (8, 0, [0; 4]), "the load: a fill a key");
    assert_eq!(
        counted(steady),
        (3, 1, [0; 4]),
        "the steady: a hit, a miss, a fill"
    );
    assert_eq!(counted(saturation), (1, 1, [0; 4]), "the saturation");
    let capture = lean["capture"]["spans"].as_array().expect("two spans");
    let phases: Vec<&Value> = capture.iter().map(|span| &span["phase"]).collect();
    assert_eq!(phases, ["steady", "saturation"], "{lean}");
    assert!(capture.iter().all(|span| span["hits"].as_u64() >= Some(1)));

    let dir = Dir::new();
    let state = dir.path();
    let read = |base: &Value, exit: u64, change: Change| {
        let mut record = base.clone();
        if exit != 0 {
            record["exit"] = exit.into();
            record["undelivered"] = "BrokenPipe".into();
        }
        change(&mut record);
        std::fs::write(state.join(RECORD), format!("{record}\n")).unwrap();
        let (exit, result) = checked(state);
        let read = |result: Value| (result["ok"].clone(), result["reason_code"].clone());
        (exit, result.map(read))
    };
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    assert_eq!(read(&whole(), 0, &|_| {}), ok, "the fixture's record");
    let removed = |record: &mut Value, spans: &str, at: usize| {
        let spans = match spans {
            "spans" => &mut record["spans"],
            _ => &mut record["capture"]["spans"],
        };
        spans.as_array_mut().unwrap().remove(at);
    };
    let doubled = |record: &mut Value, spans: &str, at: usize| {
        let spans = match spans {
            "spans" => &mut record["spans"],
            _ => &mut record["capture"]["spans"],
        };
        let spans = spans.as_array_mut().unwrap();
        spans.insert(at, spans[at].clone());
    };
    let refused: [(&str, Change); 21] = [
        (
            "hit-latency-p50, a steady entry of no hit",
            &|record: &mut Value| record["spans"][1]["hits"] = 0.into(),
        ),
        (
            "hit-throughput, a saturation entry of no hit",
            &|record: &mut Value| record["spans"][2]["hits"] = 0.into(),
        ),
        (
            "fill-latency-p99, a steady get refused",
            &|record: &mut Value| record["spans"][1]["refused"] = 1.into(),
        ),
        (
            "fill-latency-p99, a steady get failed",
            &|record: &mut Value| record["spans"][1]["failed"] = 1.into(),
        ),
        (
            "fill-latency-p99, a steady fill refused",
            &|record: &mut Value| record["spans"][1]["fills_refused"] = 1.into(),
        ),
        (
            "fill-latency-p99, a steady fill failed",
            &|record: &mut Value| record["spans"][1]["fills_failed"] = 1.into(),
        ),
        (
            "fill-throughput, a load of failed fills",
            &|record: &mut Value| record["spans"][0]["fills_failed"] = 8.into(),
        ),
        (
            "fill-throughput, a load of no row",
            &|record: &mut Value| record["spans"][0]["completed"] = 0.into(),
        ),
        ("no steady entry", &|record: &mut Value| {
            removed(record, "spans", 1)
        }),
        ("two steady entries", &|record: &mut Value| {
            doubled(record, "spans", 1)
        }),
        ("no load entry", &|record: &mut Value| {
            removed(record, "spans", 0)
        }),
        ("two load entries", &|record: &mut Value| {
            doubled(record, "spans", 0)
        }),
        ("no saturation entry", &|record: &mut Value| {
            removed(record, "spans", 2)
        }),
        ("two saturation entries", &|record: &mut Value| {
            doubled(record, "spans", 2)
        }),
        ("steady hits of null", &|record: &mut Value| {
            record["spans"][1]["hits"] = Value::Null
        }),
        ("steady hits that are a text", &|record: &mut Value| {
            record["spans"][1]["hits"] = "1".into()
        }),
        ("a steady entry, no completed", &|record: &mut Value| {
            let span = record["spans"][1].as_object_mut().unwrap();
            span.remove("completed");
        }),
        (
            "a load entry, a negative fills_refused",
            &|record: &mut Value| record["spans"][0]["fills_refused"] = json!(-1),
        ),
        ("a load entry, no failed", &|record: &mut Value| {
            record["spans"][0].as_object_mut().unwrap().remove("failed");
        }),
        (
            "hit-latency-p50-capture, a steady entry of no hit",
            &|record: &mut Value| record["capture"]["spans"][0]["hits"] = 0.into(),
        ),
        (
            "hit-throughput-capture, a saturation entry of no hit",
            &|record: &mut Value| record["capture"]["spans"][1]["hits"] = 0.into(),
        ),
    ];
    for (exit, as_formed) in [(0, ok), (1, cut.clone())] {
        let formed = read(&lean, exit, &|_| {});
        assert_eq!(formed, as_formed, "exit {exit}: one row of each measure");
        for (what, change) in refused {
            assert_eq!(read(&lean, exit, change), (1, None), "exit {exit}: {what}");
        }
    }
    // At exit 0 a printed capture arm is held to its two spans by an earlier rule; at exit 1 the rule on the list of an arm's spans refuses each of these four ahead of this rule, which reads a capture arm's relayed rows beside the same two entries.
    let capture_spans: [(&str, Change); 4] = [
        ("no capture steady entry", &|record: &mut Value| {
            removed(record, "capture", 0)
        }),
        ("two capture steady entries", &|record: &mut Value| {
            doubled(record, "capture", 0)
        }),
        ("no capture saturation entry", &|record: &mut Value| {
            removed(record, "capture", 1)
        }),
        ("a capture with no spans", &|record: &mut Value| {
            record["capture"].as_object_mut().unwrap().remove("spans");
        }),
    ];
    for (what, change) in capture_spans {
        assert_eq!(read(&lean, 1, change), (1, None), "exit 1: {what}");
    }

    // A line of the judge that the table does not name asks for no entry.
    let other = run_of(&[NONE[2], P90, NONE[5]]);
    let relayed = [NONE_IDS[2], "made.hit-latency-p90", NONE_IDS[5]];
    assert_eq!(other["seen"]["refill_time"], false, "{other}");
    let none = arm_stated(None, &relayed, Some(&OWED_NONE));
    assert_eq!(other["arms"]["none"], none, "{other}");
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    let unasked: Change = &|record: &mut Value| {
        removed(record, "spans", 1);
        removed(record, "spans", 0);
    };
    for (exit, reads) in [(0, lines), (1, cut)] {
        assert_eq!(read(&other, exit, &|_| {}), reads, "exit {exit}");
        // An arm that relays a line states all five entries, whichever of them a row asks for.
        let read_unasked = read(&other, exit, unasked);
        assert_eq!(read_unasked, (1, None), "exit {exit}: no steady, no load");
        let asked = read(&other, exit, &|record: &mut Value| {
            unasked(record);
            let ids = record["arms"]["none"]["targets"].as_array_mut().unwrap();
            ids.push(NONE_IDS[0].into());
            let stood = record["measures"].as_u64().unwrap();
            record["measures"] = (stood + 1).into();
        });
        assert_eq!(asked, (1, None), "exit {exit}: hit-latency-p50, no steady");
    }
}

/// At exit 0 and at exit 1 a relayed `fill-throughput` stands beside a `load` entry of acknowledged fills alone: a `completed` of 1 or more and a `hits`, a `refused`, a `failed`, a `fills_refused` and a `fills_failed` of 0. The tape's load holds fills alone and the timed loop cuts a load at its first fill that is not acknowledged, so a load span that closed counts no other row. The record is a run's own whose judge printed no `refill-time`, so that no seen refill holds its `load` entry as well. It passes as formed, a load of eight acknowledged fills, and with a load of one; the fixture's record passes. Refused, each by one member beside the eight fills: a refused fill, a failed fill, a hit, a refused get and a failed get. A record that relays no `fill-throughput` is asked for none of this: the same run with that line left out reads its line beside a load with a failed fill.
#[test]
fn a_relayed_fill_throughput_stands_beside_a_load_entry_of_acknowledged_fills_alone() {
    let source = include_str!("judged.rs");
    let usage = "fill-throughput beside a load entry with a completed of 1 or more and a hits, a refused, a failed, a\nfills_refused and a fills_failed of 0.";
    assert_eq!(
        counting("fill-throughput"),
        Some(("load", Counts::LoadFill))
    );
    assert_eq!(
        counting("fill-latency-p99"),
        Some(("steady", Counts::SteadyFill))
    );
    let unseen = run_of(&NONE[..6]);
    let relayed = unseen["arms"]["none"]["targets"].as_array().unwrap();
    assert!(relayed.contains(&json!(NONE_IDS[4])), "{unseen}");
    assert_eq!(unseen["seen"]["refill_time"], false, "{unseen}");
    let load = &unseen["spans"][0];
    assert_eq!(
        (&load["phase"], &load["completed"]),
        (&json!("load"), &json!(8))
    );
    let dir = Dir::new();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    for (exit, reads) in [(0, &ok), (1, &cut)] {
        let formed = read_of(state, &unseen, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: a load of eight fills");
        let one = read_of(state, &unseen, exit, &|record| {
            record["spans"][0]["completed"] = 1.into()
        });
        assert_eq!(&one, reads, "exit {exit}: a load of one fill");
        let fixture = read_of(state, &whole(), exit, &|_| {});
        assert_eq!(&fixture, reads, "exit {exit}: the fixture's record");
    }
    let refused: [(&str, Change); 5] = [
        ("a load with a refused fill", &|record: &mut Value| {
            record["spans"][0]["fills_refused"] = 1.into()
        }),
        ("a load with a failed fill", &|record: &mut Value| {
            record["spans"][0]["fills_failed"] = 1.into()
        }),
        ("a load with a hit", &|record: &mut Value| {
            record["spans"][0]["hits"] = 1.into()
        }),
        ("a load with a refused get", &|record: &mut Value| {
            record["spans"][0]["refused"] = 1.into()
        }),
        ("a load with a failed get", &|record: &mut Value| {
            record["spans"][0]["failed"] = 1.into()
        }),
    ];
    let read = unrefused(state, &unseen, &refused);
    assert!(read.is_empty(), "read and not refused: {read:#?}");

    // A record that relays no `fill-throughput` and states no refill as seen is held to no count of its load.
    let unfilled = run_of(&[NONE[0], NONE[1], NONE[2], NONE[3], NONE[5]]);
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let unasked = read_of(state, &unfilled, exit, &|record| {
            record["spans"][0]["fills_failed"] = 1.into()
        });
        assert_eq!(&unasked, reads, "exit {exit}: no fill-throughput relayed");
    }
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
}

/// At exit 0 and at exit 1 an entry that a relayed hit row is held to, `steady` and `saturation` of the record's `spans` and of `capture.spans`, and the `restart` entry beside a seen first hit state their `hits`, 1 or more, at or below a `completed`: the measure case counts every row of an entry under `completed` and a get that hit under `hits` as well. A capture span states no count of fills, and the rule asks none of it. Passing: the fixture's `saturation` and `restart` entries, whose `hits` equal their `completed`, each capture span with its `completed` set to its `hits`, and a `steady` entry of that form in a run's record that relays no `fill-latency-p99`, whose own count would ask the entry for more rows. Refused, each by one member: a `completed` one below the `hits`, and no `completed`, for the plain `saturation` entry, the plain `steady` entry, each capture span and the `restart` entry, and a `completed` of null. A refused or a failed get takes a row of `completed` as a hit does, so `hits`, `refused` and `failed` together stand at or below `completed`: on the plain `saturation` entry, the `restart` entry and each capture span, with one `refused` or one `failed` get more and a row for it the record reads as before, with no row for it the record is refused though its `hits` still stand at or below its `completed`, and an entry that states no `refused` or no `failed` is refused as well. A flag of false and a measure that is not relayed ask for nothing: a `restart` entry of more hits than rows reads beside a first hit stated as not seen, and a `saturation` entry of that form in a record that relays no `hit-throughput`.
#[test]
fn an_entry_held_to_a_hit_states_its_hits_at_or_below_its_completed() {
    let source = include_str!("judged.rs");
    let usage = "number. An entry that is asked for hits of 1 or more states a completed at or above its hits, refused and\nfailed together as well: the measure counts every row of an entry under completed and a get under at most\none of hits, refused and failed too, so an entry of more such gets than rows, or of hits beside no completed,\nno refused or no failed, ends with exit 1. A capture span states no count of fills\nand is asked for none.";
    let seen = "true beside an entry of the record's spans whose phase is restart and that does not state hits of 1 or\nmore and a completed at or above its hits, refused and failed together, each an unsigned whole\nnumber, and a seen.refill_time of true";
    let whole = whole();
    let counted = |span: &Value| (span["completed"].as_u64(), span["hits"].as_u64());
    assert_eq!(counted(&whole["spans"][2]), (Some(2), Some(2)), "{whole}");
    assert_eq!(counted(&whole["spans"][3]), (Some(1), Some(1)), "{whole}");
    let captured = [0, 1].map(|at| &whole["capture"]["spans"][at]);
    for span in captured {
        let hits = span["hits"].as_u64().expect("the span's hits");
        assert!(1 <= hits && Some(hits) <= span["completed"].as_u64());
        assert_eq!(span.get("fills_failed"), None, "{span}");
    }
    let dir = Dir::new();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    // The `completed` of the entry at `at` of `spans`, or of `capture.spans`, set to its `hits` less `below`.
    fn lowered(record: &mut Value, capture: bool, at: usize, below: u64) {
        let spans = match capture {
            true => &mut record["capture"]["spans"],
            false => &mut record["spans"],
        };
        let hits = spans[at]["hits"].as_u64().expect("the entry's hits");
        spans[at]["completed"] = (hits - below).into();
    }
    fn uncounted(record: &mut Value, capture: bool, at: usize) {
        let spans = match capture {
            true => &mut record["capture"]["spans"],
            false => &mut record["spans"],
        };
        spans[at].as_object_mut().unwrap().remove("completed");
    }
    for (exit, reads) in [(0, &ok), (1, &cut)] {
        let formed = read_of(state, &whole, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: the fixture's record");
        for at in [0, 1] {
            let equal = read_of(state, &whole, exit, &|record| lowered(record, true, at, 0));
            assert_eq!(&equal, reads, "exit {exit}: the capture span {at}");
        }
    }
    let refused: [(&str, Change); 9] = [
        (
            "a saturation entry of a completed below its hits",
            &|record: &mut Value| lowered(record, false, 2, 1),
        ),
        (
            "a saturation entry of no completed",
            &|record: &mut Value| uncounted(record, false, 2),
        ),
        (
            "a saturation entry of a completed of null",
            &|record: &mut Value| record["spans"][2]["completed"] = Value::Null,
        ),
        (
            "a restart entry of a completed below its hits",
            &|record: &mut Value| lowered(record, false, 3, 1),
        ),
        ("a restart entry of no completed", &|record: &mut Value| {
            uncounted(record, false, 3)
        }),
        (
            "a capture steady span of a completed below its hits",
            &|record: &mut Value| lowered(record, true, 0, 1),
        ),
        (
            "a capture steady span of no completed",
            &|record: &mut Value| uncounted(record, true, 0),
        ),
        (
            "a capture saturation span of a completed below its hits",
            &|record: &mut Value| lowered(record, true, 1, 1),
        ),
        (
            "a capture saturation span of no completed",
            &|record: &mut Value| uncounted(record, true, 1),
        ),
    ];
    let mut read = unrefused(state, &whole, &refused);

    // A run whose judge printed no `fill-latency-p99`: its steady entry is held to its hits alone.
    let hits_alone = run_of(&[NONE[0], NONE[1], NONE[2], NONE[4], NONE[5], NONE[6]]);
    assert_eq!(counted(&hits_alone["spans"][1]), (Some(4), Some(2)));
    assert_eq!(hits_alone["spans"][1]["phase"], "steady", "{hits_alone}");
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let equal = read_of(state, &hits_alone, exit, &|record| {
            lowered(record, false, 1, 0)
        });
        assert_eq!(&equal, reads, "exit {exit}: a steady entry of hits alone");
    }
    let steady: [(&str, Change); 2] = [
        (
            "a steady entry of a completed below its hits",
            &|record: &mut Value| lowered(record, false, 1, 1),
        ),
        ("a steady entry of no completed", &|record: &mut Value| {
            uncounted(record, false, 1)
        }),
    ];
    read.extend(unrefused(state, &hits_alone, &steady));

    // A refused or a failed get takes a row of `completed` as a hit does: the three together stand at or below it.
    fn got(record: &mut Value, capture: bool, at: usize, member: &str, completed: u64) {
        let spans = match capture {
            true => &mut record["capture"]["spans"],
            false => &mut record["spans"],
        };
        let stood = spans[at][member].as_u64().expect("the entry's count");
        spans[at][member] = (stood + 1).into();
        let others = ["hits", "refused", "failed"].map(|member| spans[at][member].as_u64());
        let gets: u64 = others
            .into_iter()
            .map(|count| count.expect("a count"))
            .sum();
        spans[at]["completed"] = (gets - 1 + completed).into();
    }
    let mut gets: Vec<(String, bool, usize, &str)> = Vec::new();
    for member in ["refused", "failed"] {
        for (what, capture, at) in [
            ("the saturation entry", false, 2),
            ("the restart entry", false, 3),
            ("the capture steady span", true, 0),
            ("the capture saturation span", true, 1),
        ] {
            gets.push((format!("{what}, a {member} get more"), capture, at, member));
        }
    }
    for (what, capture, at, member) in &gets {
        for (exit, reads) in [(0, &ok), (1, &cut)] {
            // The sum of the three equal to `completed`: the bound.
            let at_bound = read_of(state, &whole, exit, &|record| {
                got(record, *capture, *at, member, 1)
            });
            assert_eq!(&at_bound, reads, "exit {exit}: {what}, and a row for it");
            // The sum one above `completed`, with `hits` still at or below it.
            let above = read_of(state, &whole, exit, &|record| {
                got(record, *capture, *at, member, 0)
            });
            if above != (1, None) {
                read.push(format!("exit {exit}: {what}, and no row for it: {above:?}"));
            }
            let unstated = read_of(state, &whole, exit, &|record| {
                let spans = match *capture {
                    true => &mut record["capture"]["spans"],
                    false => &mut record["spans"],
                };
                spans[*at].as_object_mut().unwrap().remove(*member);
            });
            if unstated != (1, None) {
                read.push(format!("exit {exit}: {what}, no {member}: {unstated:?}"));
            }
        }
    }
    assert!(read.is_empty(), "read and not refused: {read:#?}");

    // A first hit stated as not seen and a row that is not relayed ask for no count.
    let unthroughput = run_of(&[NONE[0], NONE[1], NONE[3], NONE[4], NONE[5], NONE[6]]);
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let unseen = read_of(state, &unthroughput, exit, &|record| {
            lowered(record, false, 3, 1);
            record["first_recovered_hit"] = json!(120.0);
            record["seen"]["first_recovered_hit"] = false.into();
        });
        assert_eq!(&unseen, reads, "exit {exit}: a first hit not seen");
        let unrelayed = read_of(state, &unthroughput, exit, &|record| {
            lowered(record, false, 2, 1)
        });
        assert_eq!(&unrelayed, reads, "exit {exit}: no hit-throughput relayed");
    }
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
    assert_eq!(
        source.matches(seen).count(),
        1,
        "the usage text on a seen hit"
    );
}

/// At exit 0 and at exit 1 a relayed `fill-latency-p99` stands beside a `steady` entry whose `completed` is at or above `hits + refused + failed + 2 * (fills_refused + fills_failed) + 2`: each fill of a steady span answers a get of that span that missed, so an acknowledged fill takes two rows that no other count holds, and a refused or a failed fill two rows as well, one of them under its own count. This is a count that an acknowledged fill needs, and not the count of them. Passing, each exactly at the bound: the fixture's entry, two hits, a miss and its fill; the lean run's entry, one hit, a miss and its fill; and the fixture's entry with one more refused get, failed get, refused fill or failed fill and the rows that it adds. Refused, each one row below its bound: the fixture's entry with a `completed` of 3, the lean run's with 2, and the fixture's entry with one refused get, failed get, refused fill or failed fill and no row more, or with a refused or a failed fill and one row more, a miss beside it and no acknowledged fill. The sum is taken in `u128`: an entry whose counts state the most a `u64` holds is read and refused, and one that leaves two rows below that most passes. A record that relays no `fill-latency-p99` is held to none of this.
#[test]
fn a_relayed_fill_latency_stands_beside_a_steady_entry_with_room_for_a_fill_and_its_missed_get() {
    let source = include_str!("judged.rs");
    let usage = "fill-latency-p99 beside a steady\nentry whose completed is at or above its hits, refused and failed, twice its fills_refused and fills_failed,\nand 2, together, and";
    let whole = whole();
    let steady = &whole["spans"][1];
    let stated = [
        "completed",
        "hits",
        "refused",
        "failed",
        "fills_refused",
        "fills_failed",
    ]
    .map(|member| steady[member].as_u64());
    assert_eq!(steady["phase"], "steady", "{whole}");
    assert_eq!(
        stated,
        [4, 2, 0, 0, 0, 0].map(Some),
        "the fixture: at its bound"
    );
    let run = Run::sampled(None, sampled_as(false, true));
    let inputs = inputs(run.state.path(), false);
    judge(&inputs, 0);
    let lean = published(&inputs, run.ended(&inputs, Ok(&run.none), true));
    let counts = (&lean["spans"][1]["completed"], &lean["spans"][1]["hits"]);
    assert_eq!(counts, (&json!(3), &json!(1)), "the lean run: at its bound");
    let dir = Dir::new();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    let most = u64::MAX;
    // The fixture's steady entry with `member` raised to 1 and `completed` as given.
    fn raised(record: &mut Value, member: &str, completed: u64) {
        record["spans"][1][member] = 1.into();
        record["spans"][1]["completed"] = completed.into();
    }
    for (exit, reads) in [(0, &ok), (1, &cut)] {
        let formed = read_of(state, &whole, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: the fixture's entry");
        let formed = read_of(state, &lean, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: the lean run's entry");
        for (member, completed) in [
            ("refused", 5),
            ("failed", 5),
            ("fills_refused", 6),
            ("fills_failed", 6),
        ] {
            let at_bound = read_of(state, &whole, exit, &|record| {
                raised(record, member, completed)
            });
            assert_eq!(&at_bound, reads, "exit {exit}: {member} of 1, {completed}");
        }
        let wide = read_of(state, &whole, exit, &|record| {
            record["spans"][1]["hits"] = (most - 2).into();
            record["spans"][1]["completed"] = most.into();
        });
        assert_eq!(&wide, reads, "exit {exit}: two rows below the most");
        let past = read_of(state, &whole, exit, &|record| {
            record["spans"][1]["fills_failed"] = most.into();
            record["spans"][1]["completed"] = most.into();
        });
        assert_eq!(past, (1, None), "exit {exit}: twice the most and 2");
    }
    let refused: [(&str, Change); 7] = [
        ("two hits and one row more", &|record: &mut Value| {
            record["spans"][1]["completed"] = 3.into()
        }),
        ("a refused get and no row more", &|record: &mut Value| {
            raised(record, "refused", 4)
        }),
        ("a failed get and no row more", &|record: &mut Value| {
            raised(record, "failed", 4)
        }),
        ("a refused fill and no row more", &|record: &mut Value| {
            raised(record, "fills_refused", 4)
        }),
        ("a failed fill and no row more", &|record: &mut Value| {
            raised(record, "fills_failed", 4)
        }),
        (
            "a refused fill, its miss and one row",
            &|record: &mut Value| raised(record, "fills_refused", 5),
        ),
        (
            "a failed fill, its miss and one row",
            &|record: &mut Value| raised(record, "fills_failed", 5),
        ),
    ];
    let mut read = unrefused(state, &whole, &refused);
    let lean_refused: [(&str, Change); 1] =
        [("one hit and one row more", &|record: &mut Value| {
            record["spans"][1]["completed"] = 2.into()
        })];
    read.extend(unrefused(state, &lean, &lean_refused));
    assert!(read.is_empty(), "read and not refused: {read:#?}");

    // A record that relays no `fill-latency-p99` is held to no count of its steady fills.
    let unasked = run_of(&[NONE[0], NONE[1], NONE[2], NONE[4], NONE[5], NONE[6]]);
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let below = read_of(state, &unasked, exit, &|record| {
            record["spans"][1]["completed"] = 3.into()
        });
        assert_eq!(&below, reads, "exit {exit}: no fill-latency-p99 relayed");
    }
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
    let old = "lies above its hits, refused, failed";
    assert_eq!(source.matches(old).count(), 0, "the rule's earlier words");
}

/// At exit 0 and at exit 1 an arm that states a relayed id stands beside the whole list of its spans: for the arm "none" the record's `spans`, exactly one entry for each of the five phases in their order, and for the capture arm `capture.spans`, exactly `steady` then `saturation`. The judge prints no line unless the samples hold every phase, and the measure case states one entry for each closed span, in the phases' order. The record is a run's own whose arm "none" relayed `hit-throughput`, `hit-latency-p90` and the first recovered hit, so that no row and no flag asks for its `load`, its `steady` or its `refill` entry: it reads its line as formed, and is refused with one of those entries taken out, with one of them twice, with two entries in the other order, with an entry of an unknown phase added and with an entry that is no object. At exit 1, where no earlier rule holds a capture arm's spans to their order, a record whose `capture.spans` stand in the other order or hold a third entry is refused. An arm that states no relayed id is held to no list: the arm "none" withheld beside a list with no `load` entry, and a capture arm withheld with the word `cut` beside its `steady` span alone, read their line.
#[test]
fn an_arm_that_relays_a_line_stands_beside_the_whole_list_of_its_spans() {
    let source = include_str!("judged.rs");
    let usage = "Exit 1 as well, at every exit, for a record whose arm none\nstates a relayed target, or whose seen states a flag of true, beside spans that are not exactly one entry\nfor each of the five phases, load, steady, saturation, restart and refill, in that order, and for a record\nwhose capture arm states a relayed target beside capture.spans that are not exactly steady then saturation:";
    let other = run_of(&[NONE[2], P90, NONE[5]]);
    let phases: Vec<&Value> = (other["spans"].as_array().unwrap().iter())
        .map(|span| &span["phase"])
        .collect();
    assert_eq!(phases, super::super::cell::phases::PHASES, "{other}");
    let seen = json!({"first_recovered_hit": true, "refill_time": false});
    assert_eq!(other["seen"], seen, "{other}");
    let dir = Dir::new();
    let state = dir.path();
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let formed = read_of(state, &other, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: five entries in their order");
    }
    fn spans(record: &mut Value) -> &mut Vec<Value> {
        record["spans"].as_array_mut().unwrap()
    }
    let refused: [(&str, Change); 10] = [
        ("no load entry", &|record: &mut Value| {
            spans(record).remove(0);
        }),
        ("no steady entry", &|record: &mut Value| {
            spans(record).remove(1);
        }),
        ("no refill entry", &|record: &mut Value| {
            spans(record).remove(4);
        }),
        ("two load entries", &|record: &mut Value| {
            let load = spans(record)[0].clone();
            spans(record).insert(0, load);
        }),
        ("two steady entries", &|record: &mut Value| {
            let steady = spans(record)[1].clone();
            spans(record).insert(1, steady);
        }),
        ("steady ahead of load", &|record: &mut Value| {
            spans(record).swap(0, 1)
        }),
        ("refill ahead of load", &|record: &mut Value| {
            let refill = spans(record).remove(4);
            spans(record).insert(0, refill);
        }),
        ("an entry of an unknown phase", &|record: &mut Value| {
            let mut warm = spans(record)[1].clone();
            warm["phase"] = "warm".into();
            spans(record).push(warm);
        }),
        ("an entry of no phase", &|record: &mut Value| {
            let mut unnamed = spans(record)[1].clone();
            unnamed.as_object_mut().unwrap().remove("phase");
            spans(record).push(unnamed);
        }),
        ("an entry that is no object", &|record: &mut Value| {
            spans(record).push(json!(5))
        }),
    ];
    let mut read = unrefused(state, &other, &refused);

    // At exit 0 a printed capture arm's spans are held to their order by an earlier rule; at exit 1 this rule alone holds them.
    let whole = whole();
    assert!(
        !whole["arms"]["capture"]["targets"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let captured: [(&str, Change); 2] = [
        ("capture.spans in the other order", &|record: &mut Value| {
            record["capture"]["spans"]
                .as_array_mut()
                .unwrap()
                .swap(0, 1)
        }),
        ("capture.spans with a third entry", &|record: &mut Value| {
            let spans = record["capture"]["spans"].as_array_mut().unwrap();
            let mut warm = spans[0].clone();
            warm["phase"] = "warm".into();
            spans.push(warm);
        }),
    ];
    for (what, change) in captured {
        let ended = read_of(state, &whole, 1, change);
        if ended != (1, None) {
            read.push(format!("exit 1: {what}: {ended:?}"));
        }
        assert_eq!(
            read_of(state, &whole, 0, change),
            (1, None),
            "exit 0: {what}"
        );
    }
    assert!(read.is_empty(), "read and not refused: {read:#?}");

    // An arm that states no relayed id is held to no list.
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let withheld = read_of(state, &other, exit, &|record| {
            spans(record).remove(0);
            let word = if exit == 0 { "lines" } else { "exit" };
            record["arms"]["none"] = arm_stated(Some(word), &[], Some(&OWED_NONE));
            record["first_recovered_hit"] = Value::Null;
            record["seen"] = json!({"first_recovered_hit": null, "refill_time": false});
        });
        assert_eq!(&withheld, reads, "exit {exit}: the arm none withheld");
        let uncaptured = read_of(state, &whole, exit, &|record| {
            record["arms"]["capture"] = arm_stated(Some("cut"), &[], Some(&OWED_CAPTURE));
            record["capture"]["cut"] = "steady: the get of key 7 missed".into();
            record["capture"]["spans"].as_array_mut().unwrap().remove(1);
        });
        assert_eq!(&uncaptured, reads, "exit {exit}: the capture arm cut");
    }
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
}

/// At exit 0 and at exit 1 an entry behind a relayed rate states a `length_us` above 0, an unsigned whole number: `saturation` of the record's `spans` for `hit-throughput`, `load` for `fill-throughput`, and `saturation` of `capture.spans` for `hit-throughput-capture`. The judge divides a rate by the time from its span's opening reading to its closing one, which the measure case states as the entry's `length_us`, and prints no rate for a span of no time. Passing: the fixture's record, and a length of 1 for each of the three entries. Refused, each by that one member: a length of 0 and no length for the plain `saturation` entry and for the `load` entry, and at exit 1, where no earlier rule reads a capture span's length, for the capture `saturation` span. A latency row asks for no length, and neither does a rate that is not relayed: the fixture's record reads its line with a `steady` entry of no length, and a run's record that relays no `hit-throughput` with a `saturation` entry of none.
#[test]
fn an_entry_behind_a_relayed_rate_states_a_length_above_0() {
    let source = include_str!("judged.rs");
    let usage = "An entry behind a relayed rate, hit-throughput, fill-throughput or\nhit-throughput-capture, states a length_us above 0 as well, an unsigned whole number:";
    for (measure, timed) in [
        ("hit-throughput", true),
        ("fill-throughput", true),
        ("hit-latency-p50", false),
        ("hit-latency-p99", false),
        ("fill-latency-p99", false),
    ] {
        assert_eq!(rate(measure), timed, "{measure}");
    }
    let whole = whole();
    let phases = [0, 2].map(|at| &whole["spans"][at]["phase"]);
    assert_eq!(phases, ["load", "saturation"], "{whole}");
    assert_eq!(whole["capture"]["spans"][1]["phase"], "saturation");
    let dir = Dir::new();
    let state = dir.path();
    let ok = (0, Some((json!(true), json!("Unloadable"))));
    let cut = (0, Some((json!(false), json!("judged:cut"))));
    let lines = (0, Some((json!(false), json!("judged:lines"))));
    for (exit, reads) in [(0, &ok), (1, &cut)] {
        let formed = read_of(state, &whole, exit, &|_| {});
        assert_eq!(&formed, reads, "exit {exit}: the fixture's record");
        for at in [0, 2] {
            let short = read_of(state, &whole, exit, &|record| {
                record["spans"][at]["length_us"] = 1.into()
            });
            assert_eq!(
                &short, reads,
                "exit {exit}: the entry {at}, one microsecond"
            );
        }
        let short = read_of(state, &whole, exit, &|record| {
            let span = &mut record["capture"]["spans"][1];
            (span["length_us"], span["in_flight_us"]) = (1.into(), 1.into());
        });
        assert_eq!(&short, reads, "exit {exit}: the capture saturation span");
        let untimed = read_of(state, &whole, exit, &|record| {
            let steady = record["spans"][1].as_object_mut().unwrap();
            steady.remove("length_us");
        });
        assert_eq!(&untimed, reads, "exit {exit}: a steady entry of no length");
    }
    let refused: [(&str, Change); 6] = [
        ("a saturation entry of length 0", &|record: &mut Value| {
            record["spans"][2]["length_us"] = 0.into()
        }),
        ("a saturation entry of no length", &|record: &mut Value| {
            let span = record["spans"][2].as_object_mut().unwrap();
            span.remove("length_us");
        }),
        (
            "a saturation entry of a length of null",
            &|record: &mut Value| record["spans"][2]["length_us"] = Value::Null,
        ),
        ("a load entry of length 0", &|record: &mut Value| {
            record["spans"][0]["length_us"] = 0.into()
        }),
        ("a load entry of no length", &|record: &mut Value| {
            let span = record["spans"][0].as_object_mut().unwrap();
            span.remove("length_us");
        }),
        ("a load entry of a length of 1.5", &|record: &mut Value| {
            record["spans"][0]["length_us"] = json!(1.5)
        }),
    ];
    let mut read = unrefused(state, &whole, &refused);
    // At exit 0 a printed capture arm's spans are held to a length above 0 by an earlier rule; at exit 1 this rule alone holds the rate's span to one.
    let captured: [(&str, Change); 2] = [
        (
            "a capture saturation span of length 0",
            &|record: &mut Value| {
                let span = &mut record["capture"]["spans"][1];
                (span["length_us"], span["in_flight_us"]) = (0.into(), 0.into());
            },
        ),
        (
            "a capture saturation span of no length",
            &|record: &mut Value| {
                let span = record["capture"]["spans"][1].as_object_mut().unwrap();
                span.remove("length_us");
            },
        ),
    ];
    for (what, change) in captured {
        let ended = read_of(state, &whole, 1, change);
        if ended != (1, None) {
            read.push(format!("exit 1: {what}: {ended:?}"));
        }
        assert_eq!(
            read_of(state, &whole, 0, change),
            (1, None),
            "exit 0: {what}"
        );
    }
    assert!(read.is_empty(), "read and not refused: {read:#?}");

    // A rate that is not relayed asks for no length.
    let unrelayed = run_of(&[NONE[0], NONE[1], NONE[3], NONE[4], NONE[5], NONE[6]]);
    for (exit, reads) in [(0, &lines), (1, &cut)] {
        let untimed = read_of(state, &unrelayed, exit, &|record| {
            record["spans"][2]["length_us"] = 0.into()
        });
        assert_eq!(&untimed, reads, "exit {exit}: no hit-throughput relayed");
    }
    assert_eq!(source.matches(usage).count(), 1, "the usage text");
}
