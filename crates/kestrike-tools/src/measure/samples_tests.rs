use super::{Op, Outcome, PHASES, PhaseName, Problem, Samples};
use crate::measure::reader::FaultKind;
use crate::measure::sha256;

const GOLDEN: &str = include_str!("../../tests/measure/samples.jsonl");
const WORKLOAD: &[u8] = include_bytes!("../../tests/measure/workload.json");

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

#[test]
fn the_golden_samples_file_reads_whole_with_its_five_phases() {
    let samples = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let header = samples.header();
    assert_eq!(header.kind(), "made");
    assert_eq!(header.seed(), 6);
    assert_eq!(header.run(), "made-run-1");
    assert_eq!(header.workload_sha256(), sha256::hex(WORKLOAD));
    let phases = samples.phases();
    let names: Vec<PhaseName> = phases.iter().map(|phase| phase.name()).collect();
    assert_eq!(names, PHASES);
    let counts: Vec<usize> = phases.iter().map(|phase| phase.rows().len()).collect();
    assert_eq!(counts, [8, 7, 10, 12, 9]);
    let instants: Vec<(u64, Option<u64>, u64)> = phases
        .iter()
        .map(|phase| (phase.begin_us(), phase.command_us(), phase.end_us()))
        .collect();
    assert_eq!(
        instants,
        [
            (5_000_000, None, 5_003_700),
            (6_000_000, None, 8_000_100),
            (8_100_000, None, 9_100_000),
            (9_200_000, Some(9_200_050), 12_600_000),
            (12_700_000, Some(12_700_040), 12_710_000),
        ]
    );
    let row = phases[1].rows()[2];
    assert_eq!(
        (row.intended_us(), row.start_us(), row.end_us()),
        (6_666_766, 6_666_770, 6_667_050)
    );
    assert_eq!((row.op(), row.key(), row.bytes()), (Op::Get, 8, 1_048_576));
    assert_eq!(row.outcome(), Outcome::Miss);
    let words = |phase: usize| -> Vec<(Op, Outcome)> {
        let rows = phases[phase].rows().iter();
        rows.map(|row| (row.op(), row.outcome())).collect()
    };
    let (get, fill) = (Op::Get, Op::Fill);
    let (hit, miss, acked) = (Outcome::Hit, Outcome::Miss, Outcome::Acked);
    assert_eq!(words(0), [(fill, acked); 8]);
    assert_eq!(
        words(1),
        [
            (get, hit),
            (get, hit),
            (get, miss),
            (fill, acked),
            (get, hit),
            (get, hit),
            (get, hit)
        ]
    );
    let saturation = words(2);
    assert_eq!(saturation[5], (get, Outcome::Refused));
    assert_eq!(
        saturation
            .iter()
            .filter(|word| **word == (get, hit))
            .count(),
        9
    );
    assert_eq!(words(3)[0], (get, Outcome::Error));
    let refill = words(4);
    assert_eq!(refill[3], (fill, Outcome::Refused));
    assert_eq!(refill[6], (fill, Outcome::Error));
    assert_eq!(
        refill.iter().filter(|word| **word == (fill, acked)).count(),
        7
    );
    for (at, name) in PHASES.into_iter().enumerate() {
        assert_eq!(samples.phase(name), Some(&phases[at]));
    }
}

#[test]
fn a_file_that_ends_behind_a_closed_phase_reads_with_its_later_phases_absent() {
    let text = joined(&lines()[..20]);
    let samples = Samples::read(text.as_bytes()).expect("the cut file reads");
    let names: Vec<PhaseName> = samples.phases().iter().map(|phase| phase.name()).collect();
    assert_eq!(names, [PhaseName::Load, PhaseName::Steady]);
    assert_eq!(samples.phase(PhaseName::Refill), None);
    assert_eq!(samples.phase(PhaseName::Steady), Some(&samples.phases()[1]));
    let header_alone = joined(&lines()[..1]);
    let samples = Samples::read(header_alone.as_bytes()).expect("a header alone reads");
    assert!(samples.phases().is_empty());
}

#[test]
fn a_line_that_is_no_json_value_is_refused_with_its_number() {
    let (line, problem) = refused(&replaced(5, "[5000610,5000610"));
    assert_eq!(line, 5);
    assert!(
        matches!(&problem, Problem::Unreadable(fault) if fault.kind() == &FaultKind::End),
        "{problem:?}"
    );
    let (line, problem) = refused(&inserted(12, ""));
    assert_eq!(line, 12);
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
        r#"{"phase":"load","begin_us":5000000}"#.to_owned(),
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
    let steady_first = replaced(2, r#"{"phase":"steady","begin_us":5000000}"#);
    assert_eq!(refused(&steady_first), (2, Problem::PhaseOrder));
    let inside_load = inserted(3, r#"{"phase":"steady","begin_us":5000001}"#);
    assert_eq!(refused(&inside_load), (3, Problem::PhaseOrder));
    let skipped = replaced(12, r#"{"phase":"saturation","begin_us":6000000}"#);
    assert_eq!(refused(&skipped), (12, Problem::PhaseOrder));
}

#[test]
fn a_phase_opened_twice_is_refused_with_its_number() {
    let closed_again = replaced(12, r#"{"phase":"load","begin_us":6000000}"#);
    assert_eq!(refused(&closed_again), (12, Problem::OpenedTwice));
    let open_again = inserted(3, r#"{"phase":"load","begin_us":5000001}"#);
    assert_eq!(refused(&open_again), (3, Problem::OpenedTwice));
}

#[test]
fn a_phase_left_open_at_the_end_of_the_file_is_refused_at_its_opening_line() {
    assert_eq!(refused(&joined(&lines()[..10])), (2, Problem::LeftOpen));
    assert_eq!(refused(&joined(&lines()[..56])), (47, Problem::LeftOpen));
}

#[test]
fn a_close_of_a_phase_that_is_not_open_is_refused_with_its_number() {
    let wrong = replaced(11, r#"{"phase":"steady","end_us":5003700}"#);
    assert_eq!(refused(&wrong), (11, Problem::NotOpen));
    let again = inserted(12, r#"{"phase":"load","end_us":5003700}"#);
    assert_eq!(refused(&again), (12, Problem::NotOpen));
}

#[test]
fn a_row_outside_a_phase_is_refused_with_its_number() {
    let row = r#"[5000010,5000010,5000900,"fill",0,1048576,"acked"]"#;
    assert_eq!(refused(&inserted(2, row)), (2, Problem::RowOutside));
    assert_eq!(refused(&inserted(12, row)), (12, Problem::RowOutside));
    assert_eq!(
        refused(&format!("{GOLDEN}{row}\n")),
        (58, Problem::RowOutside)
    );
}

#[test]
fn a_line_that_is_neither_a_phase_line_nor_a_row_is_refused_with_its_number() {
    let lines = [
        r#""load""#,
        "7",
        "null",
        r#"{"section":"load","rows":8}"#,
        r#"{"phase":"warm","end_us":5003700}"#,
        r#"{"phase":"load","end_us":5003700,"begin_us":5000000}"#,
        r#"{"phase":"load","end_us":"5003700"}"#,
        r#"{"phase":"load","end_us":5003700,"command_us":5000000}"#,
    ];
    for line in lines {
        assert_eq!(refused(&replaced(11, line)), (11, Problem::Shape), "{line}");
    }
    let opens = [
        (
            2,
            r#"{"phase":"load","begin_us":5000000,"command_us":5000000}"#,
        ),
        (2, r#"{"phase":"load"}"#),
        (2, r#"{"phase":"load","begin_us":-1}"#),
        (33, r#"{"phase":"restart","begin_us":9200000}"#),
        (
            47,
            r#"{"phase":"refill","begin_us":12700000,"command_us":null}"#,
        ),
    ];
    for (number, line) in opens {
        assert_eq!(
            refused(&replaced(number, line)),
            (number, Problem::Shape),
            "{line}"
        );
    }
}

#[test]
fn a_row_of_another_length_or_with_an_unknown_word_is_refused_with_its_number() {
    let rows = [
        r#"[5000310,5000310,5001200,"fill",1,1048576]"#,
        r#"[5000310,5000310,5001200,"fill",1,1048576,"acked",0]"#,
        r#"[5000310,5000310,5001200,"put",1,1048576,"acked"]"#,
        r#"[5000310,5000310,5001200,"fill",1,1048576,"hit"]"#,
        r#"[5000310,5000310,5001200,"fill",1,1048576,"miss"]"#,
        r#"[5000310,5000310,5001200,"get",1,1048576,"acked"]"#,
        r#"[5000310,5000310,5001200,"fill",1,1048576,"done"]"#,
        r#"[5000310,5000310,5001200,"fill","1",1048576,"acked"]"#,
        r#"[5000310,5000310,5001200,"fill",-1,1048576,"acked"]"#,
        r#"[5000310,5000310,5001200,"fill",1,1.5,"acked"]"#,
        r#"[null,5000310,5001200,"fill",1,1048576,"acked"]"#,
        r#"[5000310,5000310,5001200,"FILL",1,1048576,"acked"]"#,
        "[]",
    ];
    for row in rows {
        assert_eq!(refused(&replaced(4, row)), (4, Problem::Row), "{row}");
    }
}

#[test]
fn a_row_issued_before_its_intent_or_ended_before_its_start_is_refused_with_its_number() {
    let early = r#"[5000311,5000310,5001200,"fill",1,1048576,"acked"]"#;
    assert_eq!(refused(&replaced(4, early)), (4, Problem::TimeOrder));
    let backwards = r#"[5000310,5001201,5001200,"fill",1,1048576,"acked"]"#;
    assert_eq!(refused(&replaced(4, backwards)), (4, Problem::TimeOrder));
    let instant = r#"[5000310,5000310,5000310,"fill",1,1048576,"acked"]"#;
    assert!(Samples::read(replaced(4, instant).as_bytes()).is_ok());
}

#[test]
fn a_row_that_ends_after_its_phase_is_refused_at_the_first_such_row() {
    let past = r#"[5000010,5000010,5003701,"fill",0,1048576,"acked"]"#;
    assert_eq!(refused(&replaced(3, past)), (3, Problem::PastEnd));
    let later = r#"[5001810,5001810,5003900,"fill",6,1048576,"acked"]"#;
    assert_eq!(refused(&replaced(9, later)), (9, Problem::PastEnd));
    let text = replaced(3, past);
    let mut both: Vec<String> = text.lines().map(str::to_owned).collect();
    both[8] = later.to_owned();
    assert_eq!(refused(&joined(&both)), (3, Problem::PastEnd));
    let at_end = r#"[5000010,5000010,5003700,"fill",0,1048576,"acked"]"#;
    assert!(Samples::read(replaced(3, at_end).as_bytes()).is_ok());
}

#[test]
fn a_phase_closed_before_its_begin_is_refused_at_its_closing_line() {
    let close = r#"{"phase":"load","end_us":4999999}"#;
    let mut lines = lines();
    lines.splice(2..10, []);
    lines[2] = close.to_owned();
    let text = joined(&lines);
    assert_eq!(refused(&text), (3, Problem::EndBeforeBegin));
    lines[2] = r#"{"phase":"load","end_us":5000000}"#.to_owned();
    let samples =
        Samples::read(joined(&lines).as_bytes()).expect("an empty phase of no span reads");
    let load = &samples.phases()[0];
    assert_eq!(
        (load.begin_us(), load.end_us(), load.rows().len()),
        (5_000_000, 5_000_000, 0)
    );
    let with_rows = replaced(11, r#"{"phase":"load","end_us":4999999}"#);
    assert_eq!(refused(&with_rows), (3, Problem::PastEnd));
}

#[test]
fn a_row_past_its_phase_is_detected_at_the_close_so_an_earlier_fault_on_a_later_line_wins() {
    let past = r#"[5000010,5000010,5003701,"fill",0,1048576,"acked"]"#;
    let mut lines = lines();
    lines[2] = past.to_owned();
    lines[4] = r#"[5000610,5000610,5001500,"put",2,1048576,"acked"]"#.to_owned();
    assert_eq!(refused(&joined(&lines)), (5, Problem::Row));
}

#[test]
fn a_line_with_white_space_around_its_value_is_refused_with_its_number() {
    let crlf = GOLDEN.replace('\n', "\r\n");
    assert_eq!(refused(&crlf), (1, Problem::Space));
    for line in [
        " [5000310,5000310,5001200,\"fill\",1,1048576,\"acked\"]",
        "{\"phase\":\"load\",\"end_us\":5003700}\t",
    ] {
        let number = if line.starts_with(' ') { 4 } else { 11 };
        assert_eq!(
            refused(&replaced(number, line)),
            (number, Problem::Space),
            "{line}"
        );
    }
}

#[test]
fn every_cut_at_a_line_reads_behind_a_closed_phase_and_is_refused_inside_an_open_one() {
    let closes = [1, 11, 20, 32, 46, 57];
    let opens = [2, 12, 21, 33, 47];
    let lines = lines();
    for cut in 1..=lines.len() {
        let text = joined(&lines[..cut]);
        match closes.iter().position(|&close| close == cut) {
            Some(closed) => {
                let samples = Samples::read(text.as_bytes()).expect("the cut reads");
                assert_eq!(samples.phases().len(), closed, "cut {cut}");
            }
            None => {
                let open = opens
                    .iter()
                    .rev()
                    .find(|&&open| open <= cut)
                    .expect("an open phase");
                assert_eq!(refused(&text), (*open, Problem::LeftOpen), "cut {cut}");
            }
        }
    }
}

#[test]
fn a_refusal_reads_as_its_line_number_and_its_problem() {
    let early = r#"[5000311,5000310,5001200,"fill",1,1048576,"acked"]"#;
    let refusal = Samples::read(replaced(4, early).as_bytes()).expect_err("refused");
    assert_eq!(
        refusal.to_string(),
        "line 4: has intended_us > start_us or start_us > end_us"
    );
}

#[test]
fn a_last_line_without_a_line_feed_is_refused_with_its_number() {
    let text = GOLDEN
        .strip_suffix('\n')
        .expect("the golden file ends with a line feed");
    assert_eq!(refused(text), (GOLDEN.lines().count(), Problem::NoLineFeed));
    assert_eq!(refused("{"), (1, Problem::NoLineFeed));
}
