use super::{Op, Outcome, PHASES, PhaseName, Problem, Samples};
use crate::measure::reader::{self, FaultKind};
use crate::measure::sha256;

const GOLDEN: &str = include_str!("../../tests/measure/samples.jsonl");
const WORKLOAD: &[u8] = include_bytes!("../../tests/measure/workload.json");

/// `OPENS` and `CLOSES` identify phase boundaries by line number in `samples.jsonl`.
const OPENS: [usize; 5] = [2, 12, 21, 33, 47];
const CLOSES: [usize; 5] = [11, 20, 32, 46, 57];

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
    assert_eq!(
        words(3),
        [
            (get, Outcome::Error),
            (get, hit),
            (get, miss),
            (fill, acked),
            (get, hit),
            (get, hit),
            (get, hit),
            (get, miss),
            (fill, acked),
            (get, hit),
            (get, miss),
            (fill, acked)
        ]
    );
    let refill = words(4);
    assert_eq!(refill[3], (fill, Outcome::Refused));
    assert_eq!(refill[6], (fill, Outcome::Error));
    assert_eq!(
        refill.iter().filter(|word| **word == (fill, acked)).count(),
        7
    );
    let begins = [5_000_000, 6_000_000, 8_100_000, 9_200_000, 12_700_000];
    for (name, begin_us) in ORDER.into_iter().zip(begins) {
        let phase = samples.phase(name).expect("each phase is present");
        assert_eq!((phase.name(), phase.begin_us()), (name, begin_us));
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
        format!(r#"{{"form":"1","kind":"made","seed":6,"workload_sha256":"{digest}","run":"r"}}"#),
        r#"{"form":1,"kind":"made","seed":6,"workload_sha256":7,"run":"r"}"#.to_owned(),
        format!(r#"{{"form":1,"kind":"made","seed":6,"workload_sha256":"{digest}","run":7}}"#),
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
    let mut both = lines();
    both[2] = past.to_owned();
    both[8] = later.to_owned();
    assert_eq!(refused(&joined(&both)), (3, Problem::PastEnd));
    let restart = r#"[10266666,10266670,12600001,"get",8,1048576,"miss"]"#;
    assert_eq!(refused(&replaced(36, restart)), (36, Problem::PastEnd));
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
    let cases = [
        (4, " [5000310,5000310,5001200,\"fill\",1,1048576,\"acked\"]"),
        (11, "{\"phase\":\"load\",\"end_us\":5003700}\t"),
    ];
    for (number, line) in cases {
        assert_eq!(
            refused(&replaced(number, line)),
            (number, Problem::Space),
            "{line}"
        );
    }
}

#[test]
fn white_space_between_the_tokens_of_a_line_reads_as_the_compact_line() {
    let whole = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let spaced = replaced(
        4,
        "[5000310, 5000310,\t5001200 , \"fill\",1,1048576,\"acked\"]",
    );
    let spaced = spaced.replacen(
        "{\"phase\":\"load\",\"end_us\":5003700}",
        "{\"phase\": \"load\", \"end_us\": 5003700}",
        1,
    );
    assert_eq!(Samples::read(spaced.as_bytes()), Ok(whole));
}

#[test]
fn every_cut_at_a_line_reads_behind_a_closed_phase_and_is_refused_inside_an_open_one() {
    let lines = lines();
    let whole = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    for cut in 1..=lines.len() {
        let text = joined(&lines[..cut]);
        let closed = CLOSES.iter().filter(|&&close| close <= cut).count();
        if cut == 1 || CLOSES.contains(&cut) {
            let samples = Samples::read(text.as_bytes()).expect("the cut reads");
            assert_eq!(samples.header(), whole.header(), "cut {cut}");
            assert_eq!(samples.phases(), &whole.phases()[..closed], "cut {cut}");
        } else {
            let open = OPENS[closed];
            assert_eq!(refused(&text), (open, Problem::LeftOpen), "cut {cut}");
        }
    }
}

#[test]
fn the_golden_file_holds_its_phase_lines_where_the_refusal_tests_edit_it() {
    let lines = lines();
    assert_eq!(lines.len(), CLOSES[4]);
    for (at, line) in lines.iter().enumerate().skip(1) {
        let number = at + 1;
        let opens = line.contains(r#""begin_us""#);
        let closes = line.contains(r#""end_us""#);
        assert_eq!(opens, OPENS.contains(&number), "line {number}: {line}");
        assert_eq!(closes, CLOSES.contains(&number), "line {number}: {line}");
        assert_eq!(line.starts_with('['), !opens && !closes, "line {number}");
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
        (Problem::Row, "line 7: is not a row of seven known values"),
        (
            Problem::TimeOrder,
            "line 7: has intended_us > start_us or start_us > end_us",
        ),
        (Problem::PastEnd, "line 7: ends after its phase's end_us"),
        (
            Problem::BeforeBegin,
            "line 7: ends before its phase's begin_us",
        ),
        (
            Problem::BeforeCommand,
            "line 7: is intended before its phase's command_us",
        ),
        (
            Problem::EndBeforeBegin,
            "line 7: closes its phase before its begin_us",
        ),
        (
            Problem::BeforePrevious,
            "line 7: holds a begin_us or command_us before the previous end_us",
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
    let load = r#"[4999990,4999990,4999999,"fill",0,1048576,"acked"]"#;
    assert_eq!(refused(&replaced(3, load)), (3, Problem::BeforeBegin));
    let saturation = r#"[8099990,8099990,8099999,"get",1,1048576,"hit"]"#;
    assert_eq!(
        refused(&replaced(22, saturation)),
        (22, Problem::BeforeBegin)
    );
    let at_begin = r#"[4999990,4999990,5000000,"fill",0,1048576,"acked"]"#;
    let samples =
        Samples::read(replaced(3, at_begin).as_bytes()).expect("a row ending at begin_us reads");
    let row = samples.phases()[0].rows()[0];
    assert_eq!(
        (row.intended_us(), row.start_us(), row.end_us()),
        (4_999_990, 4_999_990, 5_000_000)
    );
}

#[test]
fn a_phase_opened_before_the_previous_phase_ends_is_refused_at_its_opening_line() {
    let early = replaced(21, r#"{"phase":"saturation","begin_us":8000099}"#);
    assert_eq!(refused(&early), (21, Problem::BeforePrevious));
    let touching = replaced(21, r#"{"phase":"saturation","begin_us":8000100}"#);
    let samples = Samples::read(touching.as_bytes()).expect("a phase may begin at the last end");
    assert_eq!(samples.phases()[2].begin_us(), 8_000_100);
    let command = r#"{"phase":"restart","begin_us":9200000,"command_us":9099999}"#;
    assert_eq!(
        refused(&replaced(33, command)),
        (33, Problem::BeforePrevious)
    );
    let before_begin = r#"{"phase":"restart","begin_us":9200000,"command_us":9100000}"#;
    let samples =
        Samples::read(replaced(33, before_begin).as_bytes()).expect("a command at the last end");
    let restart = &samples.phases()[3];
    assert_eq!(
        (restart.begin_us(), restart.command_us()),
        (9_200_000, Some(9_100_000))
    );
}

#[test]
fn a_row_intended_before_its_phase_s_command_is_refused_with_its_number() {
    let restart = r#"[9200049,9600004,9600284,"get",5,1048576,"error"]"#;
    let line = OPENS[3] + 1;
    assert_eq!(
        refused(&replaced(line, restart)),
        (line, Problem::BeforeCommand)
    );
    let refill = r#"[12700039,12700100,12700900,"fill",0,1048576,"acked"]"#;
    let line = OPENS[4] + 1;
    assert_eq!(
        refused(&replaced(line, refill)),
        (line, Problem::BeforeCommand)
    );
    let at_command = r#"[12700040,12700100,12700900,"fill",0,1048576,"acked"]"#;
    let samples = Samples::read(replaced(line, at_command).as_bytes())
        .expect("a row intended at its command reads");
    assert_eq!(samples.phases()[4].rows()[0].intended_us(), 12_700_040);
}

fn commanded(restart: [u64; 3], refill: [u64; 3]) -> String {
    let mut lines = lines()[..CLOSES[2]].to_vec();
    for (name, [begin_us, command_us, end_us]) in [("restart", restart), ("refill", refill)] {
        lines.push(format!(
            r#"{{"phase":"{name}","begin_us":{begin_us},"command_us":{command_us}}}"#
        ));
        lines.push(format!(r#"{{"phase":"{name}","end_us":{end_us}}}"#));
    }
    joined(&lines)
}

#[test]
fn a_command_us_after_its_phase_ends_is_refused_at_its_opening_line() {
    let restart = [9_200_000, 9_300_001, 9_300_000];
    let refill = [12_700_000, 12_700_040, 12_710_000];
    let opens = (CLOSES[2] + 1, CLOSES[2] + 3);
    assert_eq!(
        refused(&commanded(restart, refill)),
        (opens.0, Problem::CommandAfterEnd)
    );
    let restart = [9_200_000, 9_200_050, 12_600_000];
    let refill = [12_700_000, 12_710_001, 12_710_000];
    assert_eq!(
        refused(&commanded(restart, refill)),
        (opens.1, Problem::CommandAfterEnd)
    );
    let restart = [9_200_000, 9_300_000, 9_300_000];
    let refill = [12_700_000, 12_710_000, 12_710_000];
    let text = commanded(restart, refill);
    let samples = Samples::read(text.as_bytes()).expect("a command at its phase's end reads");
    let commands: Vec<Option<u64>> = samples.phases()[3..]
        .iter()
        .map(|phase| phase.command_us())
        .collect();
    assert_eq!(commands, [Some(9_300_000), Some(12_710_000)]);
    let both = replaced(CLOSES[3], r#"{"phase":"restart","end_us":9200049}"#);
    assert_eq!(refused(&both), (OPENS[3] + 1, Problem::PastEnd));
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
            r#"[4294967280,4294967310,4294967400,"fill",8589934592,1048576,"acked"]"#,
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
                4_294_967_280,
                4_294_967_310,
                4_294_967_400,
                Op::Fill,
                8_589_934_592,
                1_048_576,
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
    let line = GOLDEN.lines().nth(3).expect("line 4");
    let start = GOLDEN.find(line).expect("line 4 stands in the file");
    let word = line.find("fill").expect("line 4 is a fill");
    let mut bytes = GOLDEN.as_bytes().to_vec();
    bytes[start + word] = 0xff;
    let refusal = Samples::read(&bytes).expect_err("the file is refused");
    assert_eq!(refusal.line(), 4);
    assert!(
        matches!(refusal.problem(), Problem::Unreadable(fault)
            if fault.kind() == &FaultKind::NotUtf8 && fault.at() == word),
        "{refusal:?}"
    );
}

#[test]
fn a_key_repeated_on_a_phase_line_is_refused_with_its_number() {
    let repeated = r#"{"phase":"load","\u0070hase":"load","begin_us":5000000}"#;
    let (line, problem) = refused(&replaced(OPENS[0], repeated));
    assert_eq!(line, OPENS[0]);
    assert!(
        matches!(&problem, Problem::Unreadable(fault)
            if fault.kind() == &FaultKind::RepeatedKey("phase".to_owned())),
        "{problem:?}"
    );
}
