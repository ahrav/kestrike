use std::collections::{BTreeMap, HashMap};

use super::{
    Departure, Op, Outcome, PHASES, Phase, PhaseName, Problem, Roles, Row, Samples, unanswered_fill,
};
use crate::heap::asked;
use crate::measure::reader::{self, FaultKind, Value};
use crate::measure::sha256;
use crate::measure::tape::Tape;
use crate::measure::workload::Workload;

const GOLDEN: &str = include_str!("../../tests/measure/samples.jsonl");
const WORKLOAD: &[u8] = include_bytes!("../../tests/measure/workload.json");

const ORDER: [PhaseName; 5] = [
    PhaseName::Load,
    PhaseName::Steady,
    PhaseName::Saturation,
    PhaseName::Restart,
    PhaseName::Refill,
];

fn lines() -> Vec<String> {
    GOLDEN.lines().map(str::to_owned).collect()
}

fn joined(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn replaced(number: usize, text: &str) -> String {
    let mut lines = lines();
    lines[number - 1] = text.to_owned();
    joined(&lines)
}

fn inserted(number: usize, text: &str) -> String {
    let mut lines = lines();
    lines.insert(number - 1, text.to_owned());
    joined(&lines)
}

fn refused(text: &str) -> (usize, Problem) {
    let refusal = Samples::read(text.as_bytes()).expect_err("the file is refused");
    (refusal.line(), refusal.problem().clone())
}

fn phase_lines(key: &str) -> [usize; 5] {
    let quoted = format!("\"{key}\"");
    let numbers: Vec<usize> = lines()
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, line)| line.starts_with('{') && line.contains(&quoted))
        .map(|(at, _)| at + 1)
        .collect();
    numbers
        .try_into()
        .expect("the golden file opens and closes five phases")
}

fn opens() -> [usize; 5] {
    phase_lines("begin_us")
}

fn closes() -> [usize; 5] {
    phase_lines("end_us")
}

fn row_line(phase: usize, at: usize) -> usize {
    let line = opens()[phase] + 1 + at;
    assert!(line < closes()[phase], "phase {phase} holds row {at}");
    line
}

fn member(number: usize, key: &str) -> Option<u64> {
    let line = &lines()[number - 1];
    let Ok(Value::Object(members)) = reader::parse(line.as_bytes()) else {
        panic!("line {number} is an object: {line}");
    };
    members
        .into_iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| match value {
            Value::Integer(integer) => integer,
            other => panic!("line {number}: {key} is {other:?}"),
        })
}

fn begin(phase: usize) -> u64 {
    member(opens()[phase], "begin_us").expect("an opening line holds begin_us")
}

fn command(phase: usize) -> Option<u64> {
    member(opens()[phase], "command_us")
}

fn end(phase: usize) -> u64 {
    member(closes()[phase], "end_us").expect("a closing line holds end_us")
}

fn opener(phase: usize, begin_us: u64, command_us: Option<u64>) -> String {
    let name = ORDER[phase].word();
    match command_us {
        Some(command_us) => {
            format!(r#"{{"phase":"{name}","begin_us":{begin_us},"command_us":{command_us}}}"#)
        }
        None => format!(r#"{{"phase":"{name}","begin_us":{begin_us}}}"#),
    }
}

fn closer(phase: usize, end_us: u64) -> String {
    format!(r#"{{"phase":"{}","end_us":{end_us}}}"#, ORDER[phase].word())
}

#[derive(Clone, Debug)]
struct Fields {
    intended: u64,
    start: u64,
    end: u64,
    op: String,
    key: u64,
    bytes: u64,
    outcome: String,
}

fn fields(number: usize) -> Fields {
    let line = &lines()[number - 1];
    let Ok(Value::Array(values)) = reader::parse(line.as_bytes()) else {
        panic!("line {number} is a row: {line}");
    };
    let integer = |at: usize| match &values[at] {
        Value::Integer(integer) => *integer,
        other => panic!("line {number}: value {at} is {other:?}"),
    };
    let text = |at: usize| match &values[at] {
        Value::Text(text) => text.clone(),
        other => panic!("line {number}: value {at} is {other:?}"),
    };
    Fields {
        intended: integer(0),
        start: integer(1),
        end: integer(2),
        op: text(3),
        key: integer(4),
        bytes: integer(5),
        outcome: text(6),
    }
}

impl Fields {
    fn line(&self) -> String {
        format!(
            r#"[{},{},{},"{}",{},{},"{}"]"#,
            self.intended, self.start, self.end, self.op, self.key, self.bytes, self.outcome
        )
    }

    fn timed(&self, intended: u64, start: u64, end: u64) -> Fields {
        Fields {
            intended,
            start,
            end,
            ..self.clone()
        }
    }
}

fn words(op: Op, outcome: Outcome) -> (&'static str, &'static str) {
    let op = match op {
        Op::Get => "get",
        Op::Fill => "fill",
    };
    let outcome = match outcome {
        Outcome::Hit => "hit",
        Outcome::Miss => "miss",
        Outcome::Acked => "acked",
        Outcome::Refused => "refused",
        Outcome::Error => "error",
        Outcome::Mismatched => "mismatched",
    };
    (op, outcome)
}

fn rows_of(phase: usize) -> Vec<(usize, Fields)> {
    (opens()[phase] + 1..closes()[phase])
        .map(|number| (number, fields(number)))
        .collect()
}

fn first(phase: usize, op: &str, outcome: &str) -> (usize, Fields) {
    rows_of(phase)
        .into_iter()
        .find(|(_, row)| row.op == op && row.outcome == outcome)
        .unwrap_or_else(|| panic!("phase {phase} holds a {op} that reads {outcome}"))
}

fn first_fill(phase: usize) -> (usize, Fields) {
    rows_of(phase)
        .into_iter()
        .find(|(_, row)| row.op == "fill")
        .unwrap_or_else(|| panic!("phase {phase} holds a fill"))
}

fn answered(phase: usize) -> ((usize, Fields), (usize, Fields)) {
    let fill = first_fill(phase);
    let miss = rows_of(phase)
        .into_iter()
        .find(|(_, row)| {
            row.op == "get"
                && row.outcome == "miss"
                && row.key == fill.1.key
                && row.intended == fill.1.intended
        })
        .unwrap_or_else(|| panic!("phase {phase}'s first fill answers a miss"));
    (miss, fill)
}

#[test]
fn the_golden_samples_file_reads_whole_with_its_five_phases() {
    let samples = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let header = samples.header();
    assert_eq!(header.kind(), "made");
    assert_eq!(header.seed(), 6);
    assert_eq!(header.run(), "made-run-1");
    assert_eq!(header.workload_sha256(), sha256::hex(WORKLOAD));
    let phases = samples.phases();
    assert_eq!(PHASES, ORDER);
    let names: Vec<PhaseName> = phases.iter().map(|phase| phase.name()).collect();
    assert_eq!(names, ORDER);
    for (at, phase) in phases.iter().enumerate() {
        assert_eq!(
            (phase.begin_us(), phase.command_us(), phase.end_us()),
            (begin(at), command(at), end(at)),
            "{:?}",
            ORDER[at]
        );
        let read: Vec<String> = phase
            .rows()
            .iter()
            .map(|row| {
                let (op, outcome) = words(row.op(), row.outcome());
                let fields = Fields {
                    intended: row.intended_us(),
                    start: row.start_us(),
                    end: row.end_us(),
                    op: op.to_owned(),
                    key: row.key(),
                    bytes: row.bytes(),
                    outcome: outcome.to_owned(),
                };
                fields.line()
            })
            .collect();
        let written: Vec<String> = rows_of(at).iter().map(|(_, row)| row.line()).collect();
        assert_eq!(read, written, "{:?}", ORDER[at]);
        assert!(!read.is_empty(), "{:?}", ORDER[at]);
    }
    for (at, name) in ORDER.into_iter().enumerate() {
        assert_eq!(samples.phase(name), Some(&phases[at]), "{name:?}");
    }
}

#[test]
fn the_golden_file_holds_the_rows_the_refusal_cases_edit() {
    let lines = lines();
    assert_eq!(lines.len(), closes()[4]);
    for (at, line) in lines.iter().enumerate().skip(1) {
        let number = at + 1;
        let opens_here = opens().contains(&number);
        let closes_here = closes().contains(&number);
        assert!(!(opens_here && closes_here), "line {number}");
        assert_eq!(
            line.starts_with('['),
            !opens_here && !closes_here,
            "line {number}"
        );
    }
    for phase in 0..5 {
        assert!(opens()[phase] < closes()[phase]);
        assert!(rows_of(phase).len() >= 2, "phase {phase}");
    }
    let ((miss_line, miss), (fill_line, fill)) = answered(1);
    assert!(miss_line < fill_line && miss.end <= fill.start && fill.start < fill.end);
    let ((miss_line, _), (fill_line, _)) = answered(3);
    assert!(miss_line < fill_line);
    let (_, steady) = &rows_of(1)[0];
    assert!(steady.intended < steady.start);
    assert_eq!(
        rows_of(1).last().map(|(_, row)| row.op.as_str()),
        Some("fill")
    );
    assert!(fields(row_line(0, 1)).op == "fill" && fields(row_line(2, 1)).op == "get");
    for phase in [3, 4] {
        let origin = command(phase).expect("a commanded phase holds command_us");
        assert!(begin(phase) < origin, "phase {phase}");
    }
    for phase in [1, 3] {
        let (_, (_, fill)) = answered(phase);
        assert!(fill.end + 300 <= end(phase), "phase {phase}");
    }
}

#[test]
fn a_file_that_ends_behind_a_closed_phase_reads_with_its_later_phases_absent() {
    let text = joined(&lines()[..closes()[1]]);
    let samples = Samples::read(text.as_bytes()).expect("the cut file reads");
    let names: Vec<PhaseName> = samples.phases().iter().map(|phase| phase.name()).collect();
    assert_eq!(names, [PhaseName::Load, PhaseName::Steady]);
    assert_eq!(samples.phase(PhaseName::Refill), None);
    assert_eq!(samples.phase(PhaseName::Steady), Some(&samples.phases()[1]));
}

#[test]
fn a_line_that_is_no_json_value_is_refused_with_its_number() {
    let number = row_line(0, 2);
    let row = fields(number);
    let cut = format!("[{},{}", row.intended, row.start);
    let (line, problem) = refused(&replaced(number, &cut));
    assert_eq!(line, number);
    assert!(
        matches!(&problem, Problem::Unreadable(fault) if fault.kind() == &FaultKind::End),
        "{problem:?}"
    );
    let (line, problem) = refused(&inserted(opens()[1], ""));
    assert_eq!(line, opens()[1]);
    assert!(matches!(problem, Problem::Unreadable(_)), "{problem:?}");
}

#[test]
fn a_first_line_of_another_form_or_without_one_of_its_five_keys_is_refused_at_line_1() {
    let digest = sha256::hex(WORKLOAD);
    let headers = [
        format!(r#"{{"form":2,"kind":"made","seed":6,"workload_sha256":"{digest}","run":"r"}}"#),
        format!(r#"{{"kind":"made","seed":6,"workload_sha256":"{digest}","run":"r"}}"#),
        format!(r#"{{"form":1,"seed":6,"workload_sha256":"{digest}","run":"r"}}"#),
        format!(r#"{{"form":1,"kind":"made","workload_sha256":"{digest}","run":"r"}}"#),
        r#"{"form":1,"kind":"made","seed":6,"run":"r"}"#.to_owned(),
        format!(r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{digest}"}}"#),
        format!(
            r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{digest}","run":"r","x":1}}"#
        ),
        format!(r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{digest}","other":"r"}}"#),
        format!(r#"{{"form":1,"kind":7,"seed":6,"workload_sha256":"{digest}","run":"r"}}"#),
        format!(r#"{{"form":1,"kind":"made","seed":"6","workload_sha256":"{digest}","run":"r"}}"#),
        r#"{"form":1,"kind":"made","seed":6,"workload_sha256":"ABC","run":"r"}"#.to_owned(),
        format!(
            r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{}","run":"r"}}"#,
            digest.to_uppercase()
        ),
        format!(
            r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{}g","run":"r"}}"#,
            &digest[1..]
        ),
        format!(r#"{{"form":"1","kind":"made","seed":6,"workload_sha256":"{digest}","run":"r"}}"#),
        r#"{"form":1,"kind":"made","seed":6,"workload_sha256":7,"run":"r"}"#.to_owned(),
        format!(r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{digest}","run":7}}"#),
        lines()[opens()[0] - 1].clone(),
    ];
    for header in headers {
        assert_eq!(
            refused(&replaced(1, &header)),
            (1, Problem::Header),
            "{header}"
        );
    }
    assert_eq!(refused(""), (1, Problem::Header));
}

#[test]
fn a_phase_opened_out_of_order_is_refused_with_its_number() {
    let [load, steady, ..] = opens();
    let steady_first = replaced(load, &opener(1, begin(0), None));
    assert_eq!(refused(&steady_first), (load, Problem::PhaseOrder));
    let inside_load = inserted(load + 1, &opener(1, begin(0) + 1, None));
    assert_eq!(refused(&inside_load), (load + 1, Problem::PhaseOrder));
    let skipped = replaced(steady, &opener(2, begin(1), None));
    assert_eq!(refused(&skipped), (steady, Problem::PhaseOrder));
    let skipped_early = replaced(steady, &opener(2, begin(0), None));
    assert_eq!(refused(&skipped_early), (steady, Problem::PhaseOrder));
}

#[test]
fn a_phase_opened_twice_is_refused_with_its_number() {
    let [load, steady, ..] = opens();
    let closed_again = replaced(steady, &opener(0, begin(1), None));
    assert_eq!(refused(&closed_again), (steady, Problem::OpenedTwice));
    let closed_early = replaced(steady, &opener(0, begin(0), None));
    assert_eq!(refused(&closed_early), (steady, Problem::OpenedTwice));
    let open_again = inserted(load + 1, &opener(0, begin(0) + 1, None));
    assert_eq!(refused(&open_again), (load + 1, Problem::OpenedTwice));
}

#[test]
fn a_phase_left_open_at_the_end_of_the_file_is_refused_at_its_opening_line() {
    let load = joined(&lines()[..closes()[0] - 1]);
    assert_eq!(refused(&load), (opens()[0], Problem::LeftOpen));
    let refill = joined(&lines()[..closes()[4] - 1]);
    assert_eq!(refused(&refill), (opens()[4], Problem::LeftOpen));
}

#[test]
fn a_close_of_a_phase_that_is_not_open_is_refused_with_its_number() {
    let wrong = replaced(closes()[0], &closer(1, end(0)));
    assert_eq!(refused(&wrong), (closes()[0], Problem::NotOpen));
    let again = inserted(opens()[1], &closer(0, end(0)));
    assert_eq!(refused(&again), (opens()[1], Problem::NotOpen));
}

#[test]
fn a_row_outside_a_phase_is_refused_with_its_number() {
    let row = fields(row_line(0, 0)).line();
    assert_eq!(
        refused(&inserted(opens()[0], &row)),
        (opens()[0], Problem::RowOutside)
    );
    assert_eq!(
        refused(&inserted(opens()[1], &row)),
        (opens()[1], Problem::RowOutside)
    );
    assert_eq!(
        refused(&format!("{GOLDEN}{row}\n")),
        (closes()[4] + 1, Problem::RowOutside)
    );
}

#[test]
fn a_line_that_is_neither_a_phase_line_nor_a_row_is_refused_with_its_number() {
    let (close, end_us, begin_us) = (closes()[0], end(0), begin(0));
    let lines = [
        r#""load""#.to_owned(),
        "7".to_owned(),
        "null".to_owned(),
        r#"{"section":"load","rows":8}"#.to_owned(),
        format!(r#"{{"phase":"warm","end_us":{end_us}}}"#),
        format!(r#"{{"phase":"load","end_us":{end_us},"begin_us":{begin_us}}}"#),
        format!(r#"{{"phase":"load","end_us":"{end_us}"}}"#),
        format!(r#"{{"phase":"load","end_us":{end_us},"command_us":{begin_us}}}"#),
    ];
    for line in lines {
        assert_eq!(
            refused(&replaced(close, &line)),
            (close, Problem::Shape),
            "{line}"
        );
    }
    let opens = [
        (opens()[0], opener(0, begin_us, Some(begin_us))),
        (opens()[0], r#"{"phase":"load"}"#.to_owned()),
        (opens()[0], r#"{"phase":"load","begin_us":-1}"#.to_owned()),
        (opens()[3], opener(3, begin(3), None)),
        (
            opens()[4],
            format!(
                r#"{{"phase":"refill","begin_us":{},"command_us":null}}"#,
                begin(4)
            ),
        ),
    ];
    for (number, line) in opens {
        assert_eq!(
            refused(&replaced(number, &line)),
            (number, Problem::Shape),
            "{line}"
        );
    }
}

#[test]
fn a_row_of_another_length_or_with_an_unknown_word_is_refused_with_its_number() {
    let number = row_line(0, 1);
    let row = fields(number);
    let times = format!("{},{},{}", row.intended, row.start, row.end);
    let (key, bytes) = (row.key, row.bytes);
    let rows = [
        format!(r#"[{times},"fill",{key},{bytes}]"#),
        format!(r#"[{times},"fill",{key},{bytes},"acked",0]"#),
        format!(r#"[{times},"put",{key},{bytes},"acked"]"#),
        format!(r#"[{times},"fill",{key},{bytes},"hit"]"#),
        format!(r#"[{times},"fill",{key},{bytes},"miss"]"#),
        format!(r#"[{times},"get",{key},{bytes},"acked"]"#),
        format!(r#"[{times},"fill",{key},{bytes},"done"]"#),
        format!(r#"[{times},"fill",{key},{bytes},"mismatched"]"#),
        format!(r#"[{times},"fill","{key}",{bytes},"acked"]"#),
        format!(r#"[{times},"fill",-1,{bytes},"acked"]"#),
        format!(r#"[{times},"fill",{key},1.5,"acked"]"#),
        format!(
            r#"[null,{},{},"fill",{key},{bytes},"acked"]"#,
            row.start, row.end
        ),
        format!(r#"[{times},"FILL",{key},{bytes},"acked"]"#),
        "[]".to_owned(),
    ];
    for text in rows {
        assert_eq!(
            refused(&replaced(number, &text)),
            (number, Problem::Row),
            "{text}"
        );
    }
}

/// A get reads `mismatched` as an outcome of its own in each phase that holds gets, and the same
/// row written `error` reads `Error`. Every other row of the file reads as it does in the golden
/// file.
#[test]
fn a_get_that_ended_mismatched_reads_as_its_own_outcome_beside_error() {
    let golden = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    for phase in [1, 2, 3] {
        let (number, hit) = first(phase, "get", "hit");
        for (word, outcome) in [
            ("mismatched", Outcome::Mismatched),
            ("error", Outcome::Error),
        ] {
            let row = Fields {
                outcome: word.to_owned(),
                ..hit.clone()
            };
            let text = replaced(number, &row.line());
            let samples = Samples::read(text.as_bytes()).expect("the file reads");
            let at = number - opens()[phase] - 1;
            let read = samples.phases()[phase].rows()[at];
            assert_eq!((read.op(), read.outcome()), (Op::Get, outcome), "{word}");
            for (name, held) in ORDER.into_iter().zip(golden.phases()) {
                let rows = samples.phase(name).expect("the phase reads").rows();
                let others = |rows: &[Row]| -> Vec<Row> {
                    let kept = |(index, _): &(usize, &Row)| name != ORDER[phase] || *index != at;
                    let rows = rows.iter().enumerate().filter(kept);
                    rows.map(|(_, row)| *row).collect()
                };
                assert_eq!(others(rows), others(held.rows()), "{name:?}");
            }
        }
    }
}

#[test]
fn a_row_issued_before_its_intent_or_ended_before_its_start_is_refused_with_its_number() {
    let number = row_line(0, 1);
    let row = fields(number);
    let early = row.timed(row.start + 1, row.start, row.end).line();
    assert_eq!(
        refused(&replaced(number, &early)),
        (number, Problem::TimeOrder)
    );
    let backwards = row.timed(row.intended, row.end + 1, row.end).line();
    assert_eq!(
        refused(&replaced(number, &backwards)),
        (number, Problem::TimeOrder)
    );
    let at = row.intended;
    let instant = row.timed(at, at, at).line();
    let samples =
        Samples::read(replaced(number, &instant).as_bytes()).expect("an instant row reads");
    let load = &samples.phases()[0];
    let read = load.rows()[1];
    assert_eq!(load.rows().len(), rows_of(0).len());
    assert_eq!(
        (
            read.intended_us(),
            read.start_us(),
            read.end_us(),
            read.key()
        ),
        (at, at, at, row.key)
    );
}

#[test]
fn a_row_that_ends_after_its_phase_is_refused_at_the_first_such_row() {
    let (earliest, later) = (row_line(0, 0), closes()[0] - 2);
    let row = fields(earliest);
    let past = row.timed(row.intended, row.start, end(0) + 1).line();
    assert_eq!(
        refused(&replaced(earliest, &past)),
        (earliest, Problem::PastEnd)
    );
    let late = fields(later);
    let late = late.timed(late.intended, late.start, end(0) + 200).line();
    assert_eq!(refused(&replaced(later, &late)), (later, Problem::PastEnd));
    let mut both = lines();
    both[earliest - 1] = past.clone();
    both[later - 1] = late;
    assert_eq!(refused(&joined(&both)), (earliest, Problem::PastEnd));
    let (number, miss) = first(3, "get", "miss");
    let restart = miss.timed(miss.intended, miss.start, end(3) + 1).line();
    assert_eq!(
        refused(&replaced(number, &restart)),
        (number, Problem::PastEnd)
    );
    let at_end = row.timed(row.intended, row.start, end(0)).line();
    let samples =
        Samples::read(replaced(earliest, &at_end).as_bytes()).expect("a row ending at end_us");
    let load = &samples.phases()[0];
    assert_eq!(
        (load.rows().len(), load.rows()[0].end_us(), load.end_us()),
        (rows_of(0).len(), end(0), end(0))
    );
    let first = load.rows()[0];
    assert_eq!(
        (first.key(), first.intended_us(), first.start_us()),
        (row.key, row.intended, row.start)
    );
}

#[test]
fn a_phase_closed_before_its_begin_is_refused_at_its_closing_line() {
    let load = opens()[0];
    let mut lines = lines();
    lines.splice(load..closes()[0] - 1, []);
    lines[load] = closer(0, begin(0) - 1);
    assert_eq!(
        refused(&joined(&lines)),
        (load + 1, Problem::CloseBeforeBegin)
    );
    lines[load] = closer(0, begin(0));
    let samples =
        Samples::read(joined(&lines).as_bytes()).expect("an empty phase of no span reads");
    let read = &samples.phases()[0];
    assert_eq!(
        (read.begin_us(), read.end_us(), read.rows().len()),
        (begin(0), begin(0), 0)
    );
    let with_rows = replaced(closes()[0], &closer(0, begin(0) - 1));
    assert_eq!(refused(&with_rows), (load + 1, Problem::PastEnd));
}

#[test]
fn a_row_past_its_phase_is_detected_at_the_close_so_an_earlier_fault_on_a_later_line_wins() {
    let (past_line, put_line) = (row_line(0, 0), row_line(0, 2));
    let row = fields(past_line);
    let mut lines = lines();
    lines[past_line - 1] = row.timed(row.intended, row.start, end(0) + 1).line();
    let mut put = fields(put_line);
    put.op = "put".to_owned();
    lines[put_line - 1] = put.line();
    assert_eq!(refused(&joined(&lines)), (put_line, Problem::Row));
}

#[test]
fn a_line_with_white_space_around_its_value_is_refused_with_its_number() {
    let crlf = GOLDEN.replace('\n', "\r\n");
    assert_eq!(refused(&crlf), (1, Problem::Space));
    let number = row_line(0, 1);
    let cases = [
        (number, format!(" {}", fields(number).line())),
        (closes()[0], format!("{}\t", closer(0, end(0)))),
    ];
    for (number, line) in cases {
        assert_eq!(
            refused(&replaced(number, &line)),
            (number, Problem::Space),
            "{line}"
        );
    }
}

#[test]
fn white_space_between_the_tokens_of_a_line_reads_as_the_compact_line() {
    let whole = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let number = row_line(0, 1);
    let row = fields(number);
    let mut spaced = lines();
    spaced[number - 1] = format!(
        "[{}, {},\t{} , \"{}\",{},{},\"{}\"]",
        row.intended, row.start, row.end, row.op, row.key, row.bytes, row.outcome
    );
    spaced[closes()[0] - 1] = format!("{{\"phase\": \"load\", \"end_us\": {}}}", end(0));
    assert_eq!(Samples::read(joined(&spaced).as_bytes()), Ok(whole));
}

#[test]
fn every_cut_at_a_line_reads_behind_a_closed_phase_and_is_refused_inside_an_open_one() {
    let lines = lines();
    let (opens, closes) = (opens(), closes());
    let whole = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    for cut in 1..=lines.len() {
        let text = joined(&lines[..cut]);
        let closed = closes.iter().filter(|&&close| close <= cut).count();
        if cut == 1 || closes.contains(&cut) {
            let samples = Samples::read(text.as_bytes()).expect("the cut reads");
            assert_eq!(samples.header(), whole.header(), "cut {cut}");
            assert_eq!(samples.phases(), &whole.phases()[..closed], "cut {cut}");
        } else {
            assert_eq!(
                refused(&text),
                (opens[closed], Problem::LeftOpen),
                "cut {cut}"
            );
        }
    }
}

#[test]
fn a_refusal_reads_as_its_line_number_and_its_problem() {
    let number = row_line(0, 1);
    let row = fields(number);
    let early = row.timed(row.start + 1, row.start, row.end).line();
    let refusal = Samples::read(replaced(number, &early).as_bytes()).expect_err("refused");
    assert_eq!(
        refusal.to_string(),
        format!("line {number}: has intended_us > start_us or start_us > end_us")
    );
    let fault = reader::parse(b"[1,").expect_err("a cut array is refused");
    let cases = [
        (
            Problem::Unreadable(fault),
            "line 7: byte 3: the input ends before a whole value",
        ),
        (Problem::Header, "line 7: is not a samples header of form 1"),
        (Problem::PhaseOrder, "line 7: opens a phase out of order"),
        (Problem::OpenedTwice, "line 7: opens a phase a second time"),
        (
            Problem::LeftOpen,
            "line 7: opens a phase the file leaves open",
        ),
        (Problem::NotOpen, "line 7: closes a phase that is not open"),
        (Problem::RowOutside, "line 7: holds a row outside a phase"),
        (
            Problem::Shape,
            "line 7: is not a row or a phase line of the samples form",
        ),
        (
            Problem::Row,
            "line 7: is not a row of seven known values with bytes above 0",
        ),
        (Problem::PastEnd, "line 7: ends after its phase's end_us"),
        (
            Problem::BeforeBegin,
            "line 7: ends before its phase's begin_us",
        ),
        (
            Problem::EarlyIntent,
            "line 7: is intended before its phase's command_us, or begin_us without one",
        ),
        (
            Problem::LateStart,
            "line 7: starts a closed-loop request after its intended_us",
        ),
        (
            Problem::CloseBeforeBegin,
            "line 7: closes its phase before its begin_us",
        ),
        (
            Problem::UnansweredFill,
            "line 7: is a fill with no unanswered get miss of its key and intended_us in its phase whose end_us is at most the fill's start_us",
        ),
        (
            Problem::CommandBeforeBegin,
            "line 7: holds a command_us before its begin_us",
        ),
        (Problem::LongLine, "line 7: is longer than 4096 bytes"),
        (
            Problem::FillPhaseGet,
            "line 7: holds a get in load or refill, which hold fills alone",
        ),
        (
            Problem::BeforePrevious,
            "line 7: holds a begin_us before the previous end_us",
        ),
        (
            Problem::CommandAfterEnd,
            "line 7: holds a command_us after its phase's end_us",
        ),
        (Problem::NoLineFeed, "line 7: ends with no line feed"),
        (Problem::Space, "line 7: holds white space around its value"),
    ];
    for (problem, text) in cases {
        assert_eq!(problem.at(7).to_string(), text);
    }
}

#[test]
fn a_last_line_without_a_line_feed_is_refused_with_its_number() {
    let text = GOLDEN
        .strip_suffix('\n')
        .expect("the golden file ends with a line feed");
    assert_eq!(refused(text), (GOLDEN.lines().count(), Problem::NoLineFeed));
    assert_eq!(refused("{"), (1, Problem::NoLineFeed));
}

#[test]
fn a_row_that_ends_before_its_phase_begins_is_refused_with_its_number() {
    let load_line = row_line(0, 0);
    let row = fields(load_line);
    let early = begin(0);
    let load = row.timed(early - 10, early - 10, early - 1).line();
    assert_eq!(
        refused(&replaced(load_line, &load)),
        (load_line, Problem::BeforeBegin)
    );
    let saturation_line = row_line(2, 0);
    let early = begin(2);
    let saturation = fields(saturation_line)
        .timed(early - 10, early - 10, early - 1)
        .line();
    assert_eq!(
        refused(&replaced(saturation_line, &saturation)),
        (saturation_line, Problem::BeforeBegin)
    );
    let at = begin(0);
    let at_begin = row.timed(at, at, at).line();
    let samples =
        Samples::read(replaced(load_line, &at_begin).as_bytes()).expect("a row at begin_us reads");
    let read = samples.phases()[0].rows()[0];
    assert_eq!(
        (read.intended_us(), read.start_us(), read.end_us()),
        (at, at, at)
    );
}

#[test]
fn a_phase_opened_before_the_previous_phase_ends_is_refused_at_its_opening_line() {
    let [_, _, saturation, restart, refill] = opens();
    let early = replaced(saturation, &opener(2, end(1) - 1, None));
    assert_eq!(refused(&early), (saturation, Problem::BeforePrevious));
    let touching = replaced(saturation, &opener(2, end(1), None));
    let samples = Samples::read(touching.as_bytes()).expect("a phase may begin at the last end");
    assert_eq!(samples.phases()[2].begin_us(), end(1));
    for at in [end(2) - 1, end(2), begin(3) - 1] {
        let line = opener(3, begin(3), Some(at));
        assert_eq!(
            refused(&replaced(restart, &line)),
            (restart, Problem::CommandBeforeBegin),
            "{line}"
        );
    }
    let at_begin = opener(3, begin(3), Some(begin(3)));
    let samples =
        Samples::read(replaced(restart, &at_begin).as_bytes()).expect("a command at its begin_us");
    let read = &samples.phases()[3];
    assert_eq!(
        (read.begin_us(), read.command_us()),
        (begin(3), Some(begin(3)))
    );
    let late_begins = [
        (restart, opener(3, end(2) - 1, command(3))),
        (refill, opener(4, end(3) - 1, command(4))),
    ];
    for (line, text) in late_begins {
        assert_eq!(
            refused(&replaced(line, &text)),
            (line, Problem::BeforePrevious),
            "{text}"
        );
    }
    let touching = opener(4, end(3), command(4));
    let samples = Samples::read(replaced(refill, &touching).as_bytes())
        .expect("a commanded phase may begin at the last end");
    assert_eq!(samples.phases()[4].begin_us(), end(3));
}

#[test]
fn a_row_intended_before_its_phase_s_origin_is_refused_with_its_number() {
    let origin = command(3).expect("restart holds command_us");
    for at in [0, 4] {
        let line = row_line(3, at);
        let row = fields(line);
        let early = row.timed(origin - 1, row.start, row.end).line();
        assert_eq!(
            refused(&replaced(line, &early)),
            (line, Problem::EarlyIntent),
            "{early}"
        );
    }
    let origin = command(4).expect("refill holds command_us");
    let line = row_line(4, 0);
    let row = fields(line);
    let early = row.timed(origin - 1, origin - 1, row.end).line();
    assert_eq!(
        refused(&replaced(line, &early)),
        (line, Problem::EarlyIntent)
    );
    let at_command = row.timed(origin, origin, row.end).line();
    let samples = Samples::read(replaced(line, &at_command).as_bytes())
        .expect("a row intended at its command reads");
    assert_eq!(samples.phases()[4].rows()[0].intended_us(), origin);
    let open_loop = [row_line(1, 0), first_fill(1).0];
    for line in open_loop {
        let row = fields(line);
        let early = row.timed(begin(1) - 1, row.start, row.end).line();
        assert_eq!(
            refused(&replaced(line, &early)),
            (line, Problem::EarlyIntent),
            "{early}"
        );
    }
    for (phase, line) in [(0, row_line(0, 1)), (2, row_line(2, 0))] {
        let row = fields(line);
        let early = begin(phase) - 1;
        let text = row.timed(early, early, row.end).line();
        assert_eq!(
            refused(&replaced(line, &text)),
            (line, Problem::EarlyIntent),
            "{text}"
        );
    }
}

#[test]
fn a_closed_loop_row_that_starts_after_its_intent_is_refused_with_its_number() {
    for line in [row_line(0, 1), row_line(2, 0), row_line(4, 0)] {
        let row = fields(line);
        let late = row.timed(row.intended, row.intended + 1, row.end).line();
        assert_eq!(
            refused(&replaced(line, &late)),
            (line, Problem::LateStart),
            "{late}"
        );
    }
    let whole = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let steady = whole.phases()[1].rows()[0];
    assert!(steady.intended_us() < steady.start_us());
}

#[test]
fn an_open_loop_fill_with_no_earlier_miss_of_its_key_and_intent_is_refused_at_its_line() {
    let ((miss_line, miss), (line, fill)) = answered(1);
    let steady = fill.timed(fill.intended + 1, fill.start, fill.end).line();
    assert_eq!(
        refused(&replaced(line, &steady)),
        (line, Problem::UnansweredFill)
    );
    let (_, (restart_line, restart)) = answered(3);
    let moved = restart
        .timed(restart.intended + 1, restart.start, restart.end)
        .line();
    assert_eq!(
        refused(&replaced(restart_line, &moved)),
        (restart_line, Problem::UnansweredFill)
    );
    let other_key = Fields {
        key: fill.key + 1_000_000,
        outcome: "refused".to_owned(),
        ..fill.clone()
    };
    assert_eq!(
        refused(&replaced(line, &other_key.line())),
        (line, Problem::UnansweredFill)
    );
    let before_the_miss_ends = fill.timed(fill.intended, miss.end - 1, fill.end).line();
    assert_eq!(
        refused(&replaced(line, &before_the_miss_ends)),
        (line, Problem::UnansweredFill)
    );
    let at_the_miss_end = fill.timed(fill.intended, miss.end, fill.end).line();
    let samples = Samples::read(replaced(line, &at_the_miss_end).as_bytes())
        .expect("a fill may start when its miss ends");
    let fill_at = line - opens()[1] - 1;
    assert_eq!(samples.phases()[1].rows()[fill_at].start_us(), miss.end);
    let mut reordered = lines();
    let moved = reordered.remove(line - 1);
    reordered.insert(miss_line - 1, moved);
    let samples = Samples::read(joined(&reordered).as_bytes())
        .expect("a fill may stand before its miss in the file");
    let miss_at = miss_line - opens()[1] - 1;
    assert_eq!(samples.phases()[1].rows()[miss_at].op(), Op::Fill);
    let (last_line, last) = rows_of(1).pop().expect("steady holds rows");
    let mut both = lines();
    both[line - 1] = steady;
    both[closes()[1] - 1] = closer(1, last.end - 1);
    assert_eq!(refused(&joined(&both)), (last_line, Problem::PastEnd));
    let gets = rows_of(1).into_iter().filter(|(_, row)| row.op == "get");
    let mut fills_alone = lines();
    for (number, _) in gets.rev() {
        fills_alone.remove(number - 1);
    }
    assert_eq!(
        refused(&joined(&fills_alone)),
        (opens()[1] + 1, Problem::UnansweredFill)
    );
}

fn commanded(restart: [u64; 3], refill: [u64; 3]) -> String {
    let mut lines = lines()[..closes()[2]].to_vec();
    for (phase, [begin_us, command_us, end_us]) in [(3, restart), (4, refill)] {
        lines.push(opener(phase, begin_us, Some(command_us)));
        lines.push(closer(phase, end_us));
    }
    joined(&lines)
}

fn instants(phase: usize) -> [u64; 3] {
    let command_us = command(phase).expect("a commanded phase holds command_us");
    [begin(phase), command_us, end(phase)]
}

#[test]
fn each_pair_of_competing_refusals_reports_the_one_checked_first() {
    let [begin_us, command_us, _] = instants(3);
    assert_eq!(
        refused(&commanded(
            [begin_us, command_us, begin_us - 1],
            instants(4)
        )),
        (closes()[2] + 2, Problem::CloseBeforeBegin)
    );
    let line = row_line(3, 0);
    let early = fields(line).timed(begin_us - 100, begin_us - 100, begin_us - 50);
    assert_eq!(
        refused(&replaced(line, &early.line())),
        (line, Problem::BeforeBegin)
    );
    let (late_line, put_line) = (row_line(0, 1), row_line(0, 3));
    let late = fields(late_line);
    let mut rows = lines();
    rows[late_line - 1] = late
        .timed(late.intended, late.intended + 1, late.end)
        .line();
    let mut put = fields(put_line);
    put.op = "put".to_owned();
    rows[put_line - 1] = put.line();
    assert_eq!(refused(&joined(&rows)), (late_line, Problem::LateStart));
}

#[test]
fn a_command_us_after_its_phase_ends_is_refused_at_its_opening_line() {
    let ([begin_us, command_us, end_us], refill) = (instants(3), instants(4));
    let opens_at = (closes()[2] + 1, closes()[2] + 3);
    let restart = [begin_us, begin_us + 100_001, begin_us + 100_000];
    assert_eq!(
        refused(&commanded(restart, refill)),
        (opens_at.0, Problem::CommandAfterEnd)
    );
    let late = [refill[0], refill[2] + 1, refill[2]];
    assert_eq!(
        refused(&commanded([begin_us, command_us, end_us], late)),
        (opens_at.1, Problem::CommandAfterEnd)
    );
    let restart = [begin_us, begin_us + 100_000, begin_us + 100_000];
    let at_end = [refill[0], refill[2], refill[2]];
    let text = commanded(restart, at_end);
    let samples = Samples::read(text.as_bytes()).expect("a command at its phase's end reads");
    let commands: Vec<Option<u64>> = samples.phases()[3..]
        .iter()
        .map(|phase| phase.command_us())
        .collect();
    assert_eq!(commands, [Some(begin_us + 100_000), Some(refill[2])]);
    let both = replaced(closes()[3], &closer(3, command_us - 1));
    assert_eq!(refused(&both), (opens()[3] + 1, Problem::PastEnd));
}

#[test]
fn wide_instants_keys_and_sizes_read_back_through_each_accessor() {
    let mut lines = lines()[..1].to_vec();
    lines.extend(
        [
            r#"{"phase":"load","begin_us":4294967000}"#,
            r#"{"phase":"load","end_us":4294967100}"#,
            r#"{"phase":"steady","begin_us":4294967200}"#,
            r#"[4294967290,4294967295,4294967296,"get",4294967301,4096,"hit"]"#,
            r#"[4294967300,4294967301,4294967305,"get",8589934592,8589934593,"miss"]"#,
            r#"[4294967300,4294967310,4294967400,"fill",8589934592,8589934593,"acked"]"#,
            r#"{"phase":"steady","end_us":8589934593}"#,
            r#"{"phase":"saturation","begin_us":8589934600}"#,
            r#"{"phase":"saturation","end_us":8589934600}"#,
            r#"{"phase":"restart","begin_us":8589934700,"command_us":8589934750}"#,
            r#"{"phase":"restart","end_us":8589934800}"#,
        ]
        .map(str::to_owned),
    );
    let samples = Samples::read(joined(&lines).as_bytes()).expect("the wide file reads");
    let steady = &samples.phases()[1];
    assert_eq!(
        (steady.begin_us(), steady.command_us(), steady.end_us()),
        (4_294_967_200, None, 8_589_934_593)
    );
    let fields: Vec<(u64, u64, u64, Op, u64, u64, Outcome)> = steady
        .rows()
        .iter()
        .map(|row| {
            let times = (row.intended_us(), row.start_us(), row.end_us());
            (
                times.0,
                times.1,
                times.2,
                row.op(),
                row.key(),
                row.bytes(),
                row.outcome(),
            )
        })
        .collect();
    assert_eq!(
        fields,
        [
            (
                4_294_967_290,
                4_294_967_295,
                4_294_967_296,
                Op::Get,
                4_294_967_301,
                4_096,
                Outcome::Hit
            ),
            (
                4_294_967_300,
                4_294_967_301,
                4_294_967_305,
                Op::Get,
                8_589_934_592,
                8_589_934_593,
                Outcome::Miss
            ),
            (
                4_294_967_300,
                4_294_967_310,
                4_294_967_400,
                Op::Fill,
                8_589_934_592,
                8_589_934_593,
                Outcome::Acked
            ),
        ]
    );
    let restart = &samples.phases()[3];
    assert_eq!(
        (restart.begin_us(), restart.command_us(), restart.end_us()),
        (8_589_934_700, Some(8_589_934_750), 8_589_934_800)
    );
}

#[test]
fn a_byte_that_is_no_utf_8_is_refused_at_its_line_and_offset() {
    let run = GOLDEN
        .find("made-run-1")
        .expect("the golden header names its run");
    let mut bytes = GOLDEN.as_bytes().to_vec();
    bytes[run] = 0xff;
    let refusal = Samples::read(&bytes).expect_err("the file is refused");
    assert_eq!(refusal.line(), 1);
    assert!(
        matches!(refusal.problem(), Problem::Unreadable(fault)
            if fault.kind() == &FaultKind::NotUtf8 && fault.at() == run),
        "{refusal:?}"
    );
    let number = row_line(0, 1);
    let start: usize = lines()[..number - 1]
        .iter()
        .map(|line| line.len() + 1)
        .sum();
    let word = lines()[number - 1].find("fill").expect("the row is a fill");
    let mut bytes = GOLDEN.as_bytes().to_vec();
    bytes[start + word] = 0xff;
    let refusal = Samples::read(&bytes).expect_err("the file is refused");
    assert_eq!(refusal.line(), number);
    assert!(
        matches!(refusal.problem(), Problem::Unreadable(fault)
            if fault.kind() == &FaultKind::NotUtf8 && fault.at() == word),
        "{refusal:?}"
    );
}

#[test]
fn a_key_repeated_on_a_phase_line_is_refused_with_its_number() {
    let repeated = format!(
        r#"{{"phase":"load","\u0070hase":"load","begin_us":{}}}"#,
        begin(0)
    );
    let (line, problem) = refused(&replaced(opens()[0], &repeated));
    assert_eq!(line, opens()[0]);
    assert!(
        matches!(&problem, Problem::Unreadable(fault)
            if fault.kind() == &FaultKind::RepeatedKey("phase".to_owned())),
        "{problem:?}"
    );
}

#[test]
fn a_command_us_before_the_previous_end_names_the_command_and_not_the_opening() {
    let restart = opens()[3];
    let line = opener(3, begin(3), Some(end(2) - 1));
    assert_eq!(
        refused(&replaced(restart, &line)),
        (restart, Problem::CommandBeforeBegin)
    );
    let refusal = Samples::read(replaced(restart, &line).as_bytes()).expect_err("refused");
    assert_eq!(
        refusal.to_string(),
        format!("line {restart}: holds a command_us before its begin_us")
    );
}

#[test]
fn a_line_longer_than_4096_bytes_is_refused_with_its_number_before_it_is_parsed() {
    let number = row_line(0, 1);
    let row = fields(number);
    let padded = |length: usize| {
        let head = format!("[{},", row.intended);
        let tail = format!(
            r#"{},{},"{}",{},{},"{}"]"#,
            row.start, row.end, row.op, row.key, row.bytes, row.outcome
        );
        format!(
            "{head}{}{tail}",
            " ".repeat(length - head.len() - tail.len())
        )
    };
    let at_limit = padded(super::LINE_MAX_BYTES);
    assert_eq!(at_limit.len(), 4096);
    let samples =
        Samples::read(replaced(number, &at_limit).as_bytes()).expect("a line of 4,096 bytes reads");
    assert_eq!(samples.phases()[0].rows()[1].end_us(), row.end);
    let past = padded(super::LINE_MAX_BYTES + 1);
    assert_eq!(
        refused(&replaced(number, &past)),
        (number, Problem::LongLine)
    );
    let broken = format!("[{}", "1,".repeat(3000));
    assert_eq!(
        refused(&replaced(number, &broken)),
        (number, Problem::LongLine)
    );
    let unended = format!("{GOLDEN}{}", "7".repeat(4097));
    assert_eq!(
        refused(&unended),
        (GOLDEN.lines().count() + 1, Problem::LongLine)
    );
}

#[test]
fn a_saturation_fill_answers_an_earlier_miss_of_its_key_and_intent() {
    let (miss_line, fill_line) = (row_line(2, 1), row_line(2, 2));
    let miss = Fields {
        outcome: "miss".to_owned(),
        ..fields(miss_line)
    };
    let span = fields(fill_line);
    let fill = Fields {
        op: "fill".to_owned(),
        outcome: "acked".to_owned(),
        ..miss.timed(miss.intended, miss.end, miss.end + (span.end - span.start))
    };
    assert!(fill.end <= end(2));
    let mut rows = lines();
    rows[miss_line - 1] = miss.line();
    rows[fill_line - 1] = fill.line();
    let samples = Samples::read(joined(&rows).as_bytes()).expect("an answering fill reads");
    let read = samples.phases()[2].rows()[2];
    assert!(read.intended_us() < read.start_us());
    for outcome in ["acked", "refused", "error"] {
        let first = Fields {
            outcome: outcome.to_owned(),
            ..fill.clone()
        };
        let mut twice = rows.clone();
        twice[fill_line - 1] = first.line();
        twice.insert(
            fill_line,
            fill.timed(fill.intended, fill.end, fill.end).line(),
        );
        assert_eq!(
            refused(&joined(&twice)),
            (fill_line + 1, Problem::UnansweredFill),
            "behind a fill that reads {outcome}"
        );
    }
    rows[fill_line - 1] = fill.timed(fill.intended + 1, fill.start, fill.end).line();
    assert_eq!(
        refused(&joined(&rows)),
        (fill_line, Problem::UnansweredFill)
    );
}

#[test]
fn a_header_of_a_32_byte_kind_reads_at_4096_bytes_and_is_refused_at_4097() {
    let digest = sha256::hex(WORKLOAD);
    let kind = format!("ebs-{}", "a1".repeat(14));
    assert_eq!(kind.len(), 32);
    let header = |length: usize| {
        let bare = format!(
            r#"{{"form":1,"kind":"{kind}","seed":6,"workload_sha256":"{digest}","run":""}}"#
        );
        let run = "r".repeat(length - bare.len());
        format!(
            r#"{{"form":1,"kind":"{kind}","seed":6,"workload_sha256":"{digest}","run":"{run}"}}"#
        )
    };
    let at_limit = header(super::LINE_MAX_BYTES);
    assert_eq!(at_limit.len(), 4096);
    let samples = Samples::read(replaced(1, &at_limit).as_bytes()).expect("the header reads");
    assert_eq!(samples.header().kind(), kind);
    let past = header(super::LINE_MAX_BYTES + 1);
    assert_eq!(refused(&replaced(1, &past)), (1, Problem::LongLine));
    let wide = at_limit.replacen("rr", "\u{e9}", 1);
    assert_eq!(wide.len(), 4096);
    let samples =
        Samples::read(replaced(1, &wide).as_bytes()).expect("a header of 4,096 bytes reads");
    assert!(samples.header().run().starts_with('\u{e9}'));
    let wider = at_limit.replacen("\"run\":\"r", "\"run\":\"\u{e9}", 1);
    assert_eq!((wider.len(), wider.chars().count()), (4097, 4096));
    assert!(wider.starts_with(r#"{"form":1,"kind":""#) && wider.contains(r#","run":""#));
    assert_eq!(refused(&replaced(1, &wider)), (1, Problem::LongLine));
}

#[test]
fn a_get_in_load_or_refill_is_refused_with_its_number() {
    for phase in [0, 4] {
        for outcome in ["hit", "miss", "refused", "error", "mismatched"] {
            let line = row_line(phase, 0);
            let get = Fields {
                op: "get".to_owned(),
                outcome: outcome.to_owned(),
                ..fields(line)
            };
            assert_eq!(
                refused(&replaced(line, &get.line())),
                (line, Problem::FillPhaseGet),
                "phase {phase}, a get that reads {outcome}"
            );
        }
    }
}

#[test]
fn a_row_of_zero_bytes_is_refused_with_its_number_and_a_row_of_one_byte_reads() {
    let (miss_line, miss) = first(1, "get", "miss");
    for line in [row_line(0, 0), row_line(1, 0), first_fill(1).0, miss_line] {
        let empty = Fields {
            bytes: 0,
            ..fields(line)
        };
        assert_eq!(
            refused(&replaced(line, &empty.line())),
            (line, Problem::Row)
        );
    }
    for line in [row_line(0, 0), row_line(1, 0), first_fill(1).0] {
        for outcome in ["refused", "error"] {
            let empty = Fields {
                bytes: 0,
                outcome: outcome.to_owned(),
                ..fields(line)
            };
            assert_eq!(
                refused(&replaced(line, &empty.line())),
                (line, Problem::Row),
                "{}",
                empty.line()
            );
        }
    }
    let line = row_line(0, 0);
    let one = Fields {
        bytes: 1,
        ..fields(line)
    };
    let samples =
        Samples::read(replaced(line, &one.line()).as_bytes()).expect("a row of one byte reads");
    assert_eq!(samples.phases()[0].rows()[0].bytes(), 1);
    let one = Fields { bytes: 1, ..miss };
    let samples = Samples::read(replaced(miss_line, &one.line()).as_bytes())
        .expect("a miss of one byte reads");
    let read = samples.phases()[1].rows()[miss_line - opens()[1] - 1];
    assert_eq!((read.outcome(), read.bytes()), (Outcome::Miss, 1));
}

#[test]
fn a_command_us_before_begin_us_is_refused_in_refill_as_in_restart() {
    let refill = opens()[4];
    let early = opener(4, begin(4), Some(begin(4) - 1));
    assert_eq!(
        refused(&replaced(refill, &early)),
        (refill, Problem::CommandBeforeBegin)
    );
    let at_begin = opener(4, begin(4), Some(begin(4)));
    let mut lines = lines();
    lines[refill - 1] = at_begin;
    for (number, line) in rows_of(4) {
        lines[number - 1] = line.timed(begin(4), begin(4), line.end).line();
    }
    let samples = Samples::read(joined(&lines).as_bytes()).expect("a command at its begin_us");
    assert_eq!(samples.phases()[4].command_us(), Some(begin(4)));
}

#[test]
fn a_fill_whose_matching_get_did_not_miss_is_refused_at_its_line() {
    let ((miss_line, miss), (line, _)) = answered(1);
    for outcome in ["hit", "refused", "error", "mismatched"] {
        let other = Fields {
            outcome: outcome.to_owned(),
            ..miss.clone()
        };
        assert_eq!(
            refused(&replaced(miss_line, &other.line())),
            (line, Problem::UnansweredFill),
            "{outcome}"
        );
    }
}

#[test]
fn two_misses_of_one_key_and_intent_answer_a_fill_from_the_earlier_end_and_a_miss_may_stay_unfilled()
 {
    let ((miss_line, miss), (line, fill)) = answered(1);
    let later = miss.timed(miss.intended, miss.start, fill.start + 1).line();
    for at in [miss_line, miss_line + 1] {
        let text = inserted(at, &later);
        let samples = Samples::read(text.as_bytes()).expect("the earlier miss answers the fill");
        assert_eq!(samples.phases()[1].rows().len(), rows_of(1).len() + 1);
    }
    let mut unfilled = lines();
    unfilled.remove(line - 1);
    let samples = Samples::read(joined(&unfilled).as_bytes()).expect("a miss may stay unfilled");
    assert_eq!(samples.phases()[1].rows().len(), rows_of(1).len() - 1);
}

#[test]
fn fills_of_a_phase_with_no_miss_are_refused_at_the_first_and_one_miss_with_no_fill_reads() {
    let is = |row: &Fields, op: &str, outcome: &str| row.op == op && row.outcome == outcome;
    let hit = |row: &Fields| {
        let hit = Fields {
            outcome: "hit".to_owned(),
            ..row.clone()
        };
        hit.line()
    };
    for phase in [1, 3] {
        let mut hits = lines();
        for (number, row) in rows_of(phase) {
            if is(&row, "get", "miss") {
                hits[number - 1] = hit(&row);
            }
        }
        assert_eq!(
            refused(&joined(&hits)),
            (first_fill(phase).0, Problem::UnansweredFill),
            "phase {phase}"
        );
        let (kept, _) = first(phase, "get", "miss");
        let mut alone = Vec::new();
        for (at, text) in lines().into_iter().enumerate() {
            let number = at + 1;
            if number <= opens()[phase] || number >= closes()[phase] {
                alone.push(text);
                continue;
            }
            let row = fields(number);
            if row.op == "fill" {
                continue;
            }
            alone.push(match is(&row, "get", "miss") && number != kept {
                true => hit(&row),
                false => text,
            });
        }
        let samples = Samples::read(joined(&alone).as_bytes()).expect("one miss and no fill reads");
        let rows = samples.phases()[phase].rows();
        let misses = rows.iter().filter(|row| row.outcome() == Outcome::Miss);
        assert_eq!(misses.count(), 1, "phase {phase}");
        assert!(rows.iter().all(|row| row.op() == Op::Get), "phase {phase}");
        let unfilled = asked(|| unanswered_fill(&samples.phases()[phase]));
        assert_eq!(unfilled, (None, 0), "phase {phase} builds no index");
    }
    let (miss_line, fill_line) = (row_line(2, 1), row_line(2, 2));
    let fill = Fields {
        op: "fill".to_owned(),
        outcome: "acked".to_owned(),
        ..fields(fill_line)
    };
    assert_eq!(
        refused(&replaced(fill_line, &fill.line())),
        (fill_line, Problem::UnansweredFill)
    );
    let miss = Fields {
        outcome: "miss".to_owned(),
        ..fields(miss_line)
    };
    let samples = Samples::read(replaced(miss_line, &miss.line()).as_bytes())
        .expect("a saturation miss with no fill reads");
    let saturation = &samples.phases()[2];
    let misses = saturation.rows().iter().filter(is_a_miss);
    assert_eq!(misses.count(), 1);
    assert!(saturation.rows().iter().all(|row| row.op() == Op::Get));
    assert_eq!(asked(|| unanswered_fill(saturation)), (None, 0));
}

fn is_a_miss(row: &&Row) -> bool {
    row.outcome() == Outcome::Miss
}

#[test]
fn a_fill_beyond_the_misses_of_its_key_and_intent_is_refused_at_its_line() {
    for phase in [1, 3] {
        let ((miss_line, miss), (line, fill)) = answered(phase);
        assert!(miss_line < line);
        let again = fill
            .timed(fill.intended, fill.end + 50, fill.end + 150)
            .line();
        for outcome in ["acked", "refused", "error"] {
            let first = Fields {
                outcome: outcome.to_owned(),
                ..fill.clone()
            };
            let mut rows = lines();
            rows[line - 1] = first.line();
            rows.insert(line, again.clone());
            assert_eq!(
                refused(&joined(&rows)),
                (line + 1, Problem::UnansweredFill),
                "phase {phase}, behind a fill that reads {outcome}"
            );
        }
        let mut rows = lines();
        rows.insert(line, again);
        rows.insert(miss_line, miss.line());
        let samples = Samples::read(joined(&rows).as_bytes()).expect("two misses answer two fills");
        assert_eq!(
            samples.phases()[phase].rows().len(),
            rows_of(phase).len() + 2
        );
        let third = fill
            .timed(fill.intended, fill.end + 200, fill.end + 300)
            .line();
        rows.insert(line + 2, third);
        assert_eq!(
            refused(&joined(&rows)),
            (line + 3, Problem::UnansweredFill),
            "phase {phase}"
        );
        rows.insert(miss_line, miss.line());
        let samples =
            Samples::read(joined(&rows).as_bytes()).expect("three misses answer three fills");
        assert_eq!(
            samples.phases()[phase].rows().len(),
            rows_of(phase).len() + 4
        );
    }
}

#[test]
fn each_fill_takes_a_miss_of_its_own_that_ended_by_the_fill_s_start() {
    for phase in [1, 3] {
        let ((miss_line, miss), (line, fill)) = answered(phase);
        assert!(miss_line < line);
        let second = fill.timed(fill.intended, fill.end + 10, fill.end + 50);
        let file = |miss_end: u64, reversed: bool| {
            let mut rows = lines();
            let (above, below) = match reversed {
                true => (second.line(), fill.line()),
                false => (fill.line(), second.line()),
            };
            rows[line - 1] = above;
            rows.insert(line, below);
            let later = miss.timed(miss.intended, miss.start, miss_end);
            rows.insert(miss_line, later.line());
            joined(&rows)
        };
        let reads = |miss_end: u64, reversed: bool| {
            let samples = Samples::read(file(miss_end, reversed).as_bytes())
                .unwrap_or_else(|refusal| panic!("phase {phase}, {miss_end}: {refusal}"));
            assert_eq!(
                samples.phases()[phase].rows().len(),
                rows_of(phase).len() + 2
            );
        };
        for reversed in [false, true] {
            assert_eq!(
                refused(&file(fill.end + 100, reversed)),
                (line + 2, Problem::UnansweredFill),
                "phase {phase}, a second miss that ends behind both starts, reversed {reversed}"
            );
            reads(miss.end, reversed);
            reads(fill.end + 5, reversed);
            reads(second.start, reversed);
        }
        assert_eq!(
            refused(&file(second.start + 1, false)),
            (line + 2, Problem::UnansweredFill),
            "phase {phase}"
        );
        let late = miss.timed(miss.intended, miss.start, fill.start + 1);
        let mut rows = lines();
        rows[miss_line - 1] = late.line();
        rows.insert(miss_line, late.line());
        assert_eq!(
            refused(&joined(&rows)),
            (line + 1, Problem::UnansweredFill),
            "phase {phase}, two misses that end behind the fill's start"
        );
    }
}

fn grown(phase: &Phase) -> usize {
    let misses = phase.rows.iter().filter(|row| row.outcome == Outcome::Miss);
    let pairs: Vec<(u64, u64)> = misses.map(|row| (row.key, row.intended_us)).collect();
    let (entries, bytes) = asked(|| {
        let mut index: HashMap<(u64, u64), u64> = HashMap::new();
        for pair in &pairs {
            index.insert(*pair, 0);
        }
        index.len()
    });
    assert!(entries <= pairs.len());
    bytes
}

#[test]
fn the_miss_index_asks_for_what_a_map_grown_by_distinct_pairs_asks_for() {
    let golden = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let steady = &golden.phases()[1];
    let is_miss = |row: &&Row| row.op == Op::Get && row.outcome == Outcome::Miss;
    let miss = *steady
        .rows
        .iter()
        .find(is_miss)
        .expect("steady holds a miss");
    let mut repeated = steady.clone();
    repeated.rows.extend(std::iter::repeat_n(miss, 4096));
    let mut distinct = steady.clone();
    let others = (1..=4096).map(|at| Row {
        key: miss.key + at,
        ..miss
    });
    distinct.rows.extend(others);
    let (first, once) = asked(|| unanswered_fill(steady));
    let (second, many) = asked(|| unanswered_fill(&repeated));
    let (third, wide) = asked(|| unanswered_fill(&distinct));
    assert_eq!((first, second, third), (None, None, None));
    assert!(once > 0, "the index holds the misses of the golden phase");
    assert_eq!(once, grown(steady));
    let (_, one_pair) = asked(|| {
        let mut more: HashMap<(u64, u64), BTreeMap<u64, usize>> = HashMap::new();
        more.insert(
            (miss.key, miss.intended_us),
            BTreeMap::from([(miss.end_us, 1)]),
        );
        more
    });
    assert!(one_pair > 0 && one_pair < 4096);
    assert_eq!(many, once + one_pair);
    let answers = |row: &&Row| {
        row.op == Op::Fill && (row.key, row.intended_us) == (miss.key, miss.intended_us)
    };
    let fill = *steady
        .rows
        .iter()
        .find(answers)
        .expect("the miss has a fill");
    let mut paired = repeated.clone();
    paired.rows.extend(std::iter::repeat_n(fill, 4096));
    assert_eq!(
        asked(|| unanswered_fill(&paired)),
        (None, once + one_pair),
        "4,097 misses and 4,097 fills of one pair"
    );
    assert_eq!(wide, grown(&distinct));
    assert!(wide > 4096 * 32, "{wide} bytes for 4,096 more pairs");
    let mut fills = steady.clone();
    fills.rows.retain(|row| row.op == Op::Fill);
    assert!(!fills.rows.is_empty());
    assert_eq!(asked(|| unanswered_fill(&fills)), (Some(0), 0));
}

#[test]
fn each_new_pair_of_competing_refusals_reports_the_one_checked_first() {
    let restart = opens()[3];
    let both = opener(3, end(2) - 1, Some(end(2) - 2));
    assert_eq!(
        refused(&replaced(restart, &both)),
        (restart, Problem::BeforePrevious)
    );
    let line = row_line(0, 1);
    let row = fields(line);
    let early_and_late = row.timed(begin(0) - 2, begin(0) - 1, row.end).line();
    assert_eq!(
        refused(&replaced(line, &early_and_late)),
        (line, Problem::EarlyIntent)
    );
    for phase in [0, 4] {
        let line = row_line(phase, 0);
        let fill = fields(line);
        let late_get = Fields {
            op: "get".to_owned(),
            outcome: "hit".to_owned(),
            ..fill.timed(fill.intended, fill.intended + 1, fill.end)
        };
        assert_eq!(
            refused(&replaced(line, &late_get.line())),
            (line, Problem::LateStart),
            "phase {phase}"
        );
    }
    let reversed_and_early = row.timed(begin(0) + 10, begin(0) + 5, begin(0) - 1).line();
    assert_eq!(
        refused(&replaced(line, &reversed_and_early)),
        (line, Problem::TimeOrder)
    );
}

const QUICK: &str = concat!(
    r#"{"kind":"quick","inputs":[],"sizes":{"object_bytes":[4096],"metadata_bytes":[64],"#,
    r#""weights":[1],"large_object_bytes":4096,"volume_gib":1,"population_objects":4,"#,
    r#""keys":"uniform"},"rates":{"concurrency":1,"requests_per_second":20,"miss_share":0.25,"#,
    r#""raw_flush":false},"durations":{"steady_s":1,"saturation_s":1,"restart_span_s":2,"#,
    r#""refill_cap_s":1},"seeds":[1]}"#
);

fn whole_run(workload: &Workload, left_out: usize) -> String {
    let tape = Tape::of(workload, 1).expect("seed 1 is the workload's");
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"quick\",\"seed\":1,\"workload_sha256\":\"{}\",\"run\":\"r\"}}\n",
        workload.sha256()
    );
    let fills = |text: &mut String, from: u64| {
        for key in tape.load() {
            let at = from + key;
            text.push_str(&format!(
                "[{at},{at},{},\"fill\",{key},4096,\"acked\"]\n",
                at + 1
            ));
        }
    };
    let gets = |text: &mut String, origin: u64, rows: Vec<(u64, u64)>| {
        for (offset, key) in rows {
            let at = origin + offset;
            text.push_str(&format!(
                "[{at},{at},{},\"get\",{key},4096,\"hit\"]\n",
                at + 1
            ));
        }
    };
    text.push_str("{\"phase\":\"load\",\"begin_us\":10}\n");
    fills(&mut text, 10);
    text.push_str(
        "{\"phase\":\"load\",\"end_us\":100}\n{\"phase\":\"steady\",\"begin_us\":1000}\n",
    );
    gets(&mut text, 1000, tape.open().take(20).collect());
    text.push_str("{\"phase\":\"steady\",\"end_us\":2000000}\n");
    text.push_str("{\"phase\":\"saturation\",\"begin_us\":2000000}\n");
    let cycle = tape.saturation().cycle().take(6).zip(0u64..);
    gets(
        &mut text,
        2_000_000,
        cycle.map(|(key, at)| (at, key)).collect(),
    );
    text.push_str("{\"phase\":\"saturation\",\"end_us\":3000000}\n");
    text.push_str("{\"phase\":\"restart\",\"begin_us\":3000000,\"command_us\":3000000}\n");
    gets(
        &mut text,
        3_000_000,
        tape.open().take(40 - left_out).collect(),
    );
    text.push_str("{\"phase\":\"restart\",\"end_us\":6000000}\n");
    text.push_str("{\"phase\":\"refill\",\"begin_us\":6000000,\"command_us\":6000000}\n");
    fills(&mut text, 6_000_000);
    text.push_str("{\"phase\":\"refill\",\"end_us\":7000000}\n");
    text
}

#[test]
fn a_restart_takes_each_row_of_its_span_less_the_last_rows_inside_the_cutoff_s_slack() {
    let workload = Workload::read(QUICK.as_bytes()).expect("the made workload reads");
    let taped = |left_out: usize| {
        let text = whole_run(&workload, left_out);
        let samples = Samples::read(text.as_bytes()).expect("the made file reads");
        samples.taped(&workload)
    };
    for left_out in 0..=3 {
        assert_eq!(taped(left_out), Ok(()), "{left_out} rows left out");
    }
    let tape = Tape::of(&workload, 1).expect("seed 1 is the workload's");
    let (offset, key) = tape.open().nth(36).expect("the open section holds 40 rows");
    assert_eq!(offset, 1_800_000);
    let missing = Departure::Missing {
        phase: PhaseName::Restart,
        section: "open",
        row: 36,
        key,
    };
    assert_eq!(taped(4), Err(missing));
}

#[test]
fn a_file_of_a_seed_the_workload_does_not_list_has_no_tape() {
    let workload = Workload::read(WORKLOAD).expect("the golden workload reads");
    let other = GOLDEN.replacen("\"seed\":6", "\"seed\":7", 1);
    let samples = Samples::read(other.as_bytes()).expect("the file reads");
    assert_eq!(samples.taped(&workload), Err(Departure::Seed));
    let golden = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    assert_eq!(golden.taped(&workload), Ok(()));
}

#[test]
fn gets_that_start_at_one_reading_pass_the_saturation_cycle_in_either_order() {
    let workload = Workload::read(WORKLOAD).expect("the golden workload reads");
    let (five, zero) = (
        "[8500000,8500000,8700000,\"get\",5,1048576,\"hit\"]",
        "[8500000,8500000,8700000,\"get\",0,1048576,\"hit\"]",
    );
    let all = lines();
    let at = all.iter().position(|line| line == five).expect("the row");
    assert_eq!(all[at + 1], zero);
    let mut swapped = all.clone();
    swapped.swap(at, at + 1);
    let samples = Samples::read(joined(&swapped).as_bytes()).expect("the file reads");
    assert_eq!(samples.taped(&workload), Ok(()));
    let mut early = all;
    early[at + 1] = zero.replacen("8500000,8500000", "8400000,8400000", 1);
    let samples = Samples::read(joined(&early).as_bytes()).expect("the file reads");
    let cycle = Departure::Cycle {
        line: at + 2,
        key: 0,
        taped: 5,
    };
    assert_eq!(samples.taped(&workload), Err(cycle));
}

/// The golden file with the rows of `emptied` taken out, each a phase's place in the file's
/// order, and with `shift` added to each key at or above the population, which is 8.
fn of_roles(emptied: &[usize], shift: u64) -> String {
    let (opens, closes) = (opens(), closes());
    let kept = |number: usize| {
        let inside = |phase: &usize| opens[*phase] < number && number < closes[*phase];
        !emptied.iter().any(inside)
    };
    let raised = |line: &String| {
        let mut fields: Vec<String> = line.split(',').map(str::to_owned).collect();
        if line.starts_with('[')
            && let Ok(key) = fields[4].parse::<u64>()
            && key >= 8
        {
            fields[4] = (key + shift).to_string();
        }
        fields.join(",")
    };
    let all = lines();
    let numbered = all.iter().zip(1..);
    let held: Vec<String> = numbered
        .filter(|(_, number)| kept(*number))
        .map(|(line, _)| raised(line))
        .collect();
    joined(&held)
}

/// A run that writes a file a span leaves the phases it did not make with no row, and the second
/// span's misses take keys above the first's. `taped` refuses such a file: the restart and the
/// refill of the first hold no row, and the second lacks the load and holds other miss keys than
/// the tape's. `taped_as` holds each file to the rows of its roles: the first as the load and the
/// steady rows with the tape's own keys, the second as the steady rows with each miss key two
/// above the tape's. It refuses the second file under another shift at its first miss, a file
/// read with a role it does not hold at the tape's first row of that role, and a row in a phase
/// that the roles do not name at its line. A check that read the roles and held no phase to the
/// tape would pass each of those.
#[test]
fn a_file_of_one_span_is_held_to_the_rows_of_its_roles_and_to_no_row_elsewhere() {
    let workload = Workload::read(WORKLOAD).expect("the golden workload reads");
    let read = |text: &str| Samples::read(text.as_bytes()).expect("the file reads");
    let roles = |load: bool, steady: bool, shift: u64| Roles {
        load,
        steady,
        shift,
    };
    let first = read(&of_roles(&[2, 3, 4], 0));
    let second = read(&of_roles(&[0, 2, 3, 4], 2));
    let unrestarted = Departure::Missing {
        phase: PhaseName::Restart,
        section: "open",
        row: 0,
        key: 4,
    };
    assert_eq!(first.taped(&workload), Err(unrestarted));
    let unloaded = Departure::Missing {
        phase: PhaseName::Load,
        section: "load",
        row: 0,
        key: 0,
    };
    assert_eq!(second.taped(&workload), Err(unloaded.clone()));
    assert_eq!(first.taped_as(&workload, roles(true, true, 0)), Ok(()));
    assert_eq!(second.taped_as(&workload, roles(false, true, 2)), Ok(()));

    // The second file's first miss stands on line 6: the header, the load's two lines, the
    // steady's opening line and the span's first get, a hit, stand ahead of it.
    let miss = Departure::Untaped { line: 6 };
    for shift in [0, 1, 3] {
        let shifted = second.taped_as(&workload, roles(false, true, shift));
        assert_eq!(shifted, Err(miss.clone()), "a shift of {shift}");
    }
    assert_eq!(
        second.taped_as(&workload, roles(true, true, 2)),
        Err(unloaded)
    );
    let unheld = |line: usize| Err(Departure::Unheld { line });
    assert_eq!(first.taped_as(&workload, roles(false, true, 0)), unheld(3));
    assert_eq!(first.taped_as(&workload, roles(true, false, 0)), unheld(13));
    let golden = read(GOLDEN);
    let saturation = opens()[2] + 1;
    assert_eq!(
        golden.taped_as(&workload, roles(true, true, 0)),
        unheld(saturation)
    );
    let text = Departure::Unheld { line: 3 }.to_string();
    assert_eq!(
        text,
        "line 3: is a row of a phase that the file's roles do not name, and such a phase holds no row"
    );
}

/// A file of roles is held to the body size of each row, and to a shift that raises no key past
/// the largest. Every key of the golden workload is of the class of 1,048,576 bytes. A row of a
/// named phase that states the other class's size, 4,096 bytes, is refused at its line: a fill
/// of the load, and in the second span's file a hit, a miss and the fill of that miss, whose key
/// stands two above the tape's. `taped`, the form without roles, holds a row's key and not its
/// size, and passes the whole golden file with its first fill resized, as it did. A shift that
/// raises the tape's highest steady miss, key 9, past the largest key is refused with that key,
/// whatever keys the file holds: under such a shift and under the one below it a file whose two
/// misses both state the largest key is refused, where a sum that stopped at the largest key
/// would take the file under both. The largest shift that raises no key past it is held to the
/// tape as every other. A check that held a row's key alone would pass each resized row, and the
/// judge would print the rate of other bytes than the tape's.
#[test]
fn a_file_of_roles_is_held_to_each_row_s_size_and_to_a_shift_that_raises_no_key_past_the_largest() {
    let workload = Workload::read(WORKLOAD).expect("the golden workload reads");
    let read = |text: &str| Samples::read(text.as_bytes()).expect("the file reads");
    let roles = |load: bool, steady: bool, shift: u64| Roles {
        load,
        steady,
        shift,
    };
    let resized = |text: &str, line: usize| {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let row = &mut lines[line - 1];
        assert!(
            row.contains(",1048576,"),
            "premise: a row of the class: {row}"
        );
        *row = row.replacen(",1048576,", ",4096,", 1);
        joined(&lines)
    };
    let first = of_roles(&[2, 3, 4], 0);
    let second = of_roles(&[0, 2, 3, 4], 2);
    let held = roles(true, true, 0);
    assert_eq!(read(&first).taped_as(&workload, held), Ok(()), "premise");
    let sized = |line: usize| Err(Departure::Sized { line });
    assert_eq!(
        read(&resized(&first, 3)).taped_as(&workload, held),
        sized(3)
    );
    // The second file: the header, the load's two lines and the steady's opening line stand
    // ahead of its first get, a hit, on line 5; its first miss and that miss's fill follow.
    for line in [5, 6, 7] {
        let other = read(&resized(&second, line));
        assert_eq!(
            other.taped_as(&workload, roles(false, true, 2)),
            sized(line)
        );
    }
    assert_eq!(
        read(&resized(GOLDEN, 3)).taped(&workload),
        Ok(()),
        "no roles"
    );
    let text = Departure::Sized { line: 3 }.to_string();
    assert_eq!(
        text,
        "line 3: states another body size than the class of its tape's key holds, and a file of roles holds each row to that size"
    );

    let largest = u64::MAX.to_string();
    let at_largest = second
        .replace(",10,", &format!(",{largest},"))
        .replace(",11,", &format!(",{largest},"));
    assert_ne!(
        at_largest, second,
        "premise: the misses state the largest key"
    );
    let shifted = Err(Departure::Shifted { key: 9 });
    for shift in [u64::MAX, u64::MAX - 1, u64::MAX - 8] {
        let over = read(&at_largest).taped_as(&workload, roles(false, true, shift));
        assert_eq!(over, shifted, "a shift of {shift}");
    }
    let highest = read(&at_largest).taped_as(&workload, roles(false, true, u64::MAX - 9));
    assert_eq!(highest, Err(Departure::Untaped { line: 6 }), "no overflow");
    assert_eq!(
        Departure::Shifted { key: 9 }.to_string(),
        "the shift raises key 9 of the tape's steady misses past the largest key"
    );
}
