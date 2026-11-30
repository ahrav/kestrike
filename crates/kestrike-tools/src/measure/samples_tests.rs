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
    for (at, name) in ORDER.into_iter().enumerate() {
        assert_eq!(samples.phase(name), Some(&phases[at]), "{name:?}");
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
    let steady_first = replaced(OPENS[0], r#"{"phase":"steady","begin_us":5000000}"#);
    assert_eq!(refused(&steady_first), (OPENS[0], Problem::PhaseOrder));
    let inside_load = inserted(OPENS[0] + 1, r#"{"phase":"steady","begin_us":5000001}"#);
    assert_eq!(refused(&inside_load), (OPENS[0] + 1, Problem::PhaseOrder));
    let skipped = replaced(OPENS[1], r#"{"phase":"saturation","begin_us":6000000}"#);
    assert_eq!(refused(&skipped), (OPENS[1], Problem::PhaseOrder));
    let skipped_early = replaced(OPENS[1], r#"{"phase":"saturation","begin_us":5000000}"#);
    assert_eq!(refused(&skipped_early), (OPENS[1], Problem::PhaseOrder));
}

#[test]
fn a_phase_opened_twice_is_refused_with_its_number() {
    let closed_again = replaced(OPENS[1], r#"{"phase":"load","begin_us":6000000}"#);
    assert_eq!(refused(&closed_again), (OPENS[1], Problem::OpenedTwice));
    let closed_early = replaced(OPENS[1], r#"{"phase":"load","begin_us":5000000}"#);
    assert_eq!(refused(&closed_early), (OPENS[1], Problem::OpenedTwice));
    let open_again = inserted(OPENS[0] + 1, r#"{"phase":"load","begin_us":5000001}"#);
    assert_eq!(refused(&open_again), (OPENS[0] + 1, Problem::OpenedTwice));
}

#[test]
fn a_phase_left_open_at_the_end_of_the_file_is_refused_at_its_opening_line() {
    let load = joined(&lines()[..CLOSES[0] - 1]);
    assert_eq!(refused(&load), (OPENS[0], Problem::LeftOpen));
    let refill = joined(&lines()[..CLOSES[4] - 1]);
    assert_eq!(refused(&refill), (OPENS[4], Problem::LeftOpen));
}

#[test]
fn a_close_of_a_phase_that_is_not_open_is_refused_with_its_number() {
    let wrong = replaced(CLOSES[0], r#"{"phase":"steady","end_us":5003700}"#);
    assert_eq!(refused(&wrong), (CLOSES[0], Problem::NotOpen));
    let again = inserted(OPENS[1], r#"{"phase":"load","end_us":5003700}"#);
    assert_eq!(refused(&again), (OPENS[1], Problem::NotOpen));
}

#[test]
fn a_row_outside_a_phase_is_refused_with_its_number() {
    let row = r#"[5000010,5000010,5000900,"fill",0,1048576,"acked"]"#;
    assert_eq!(
        refused(&inserted(OPENS[0], row)),
        (OPENS[0], Problem::RowOutside)
    );
    assert_eq!(
        refused(&inserted(OPENS[1], row)),
        (OPENS[1], Problem::RowOutside)
    );
    assert_eq!(
        refused(&format!("{GOLDEN}{row}\n")),
        (CLOSES[4] + 1, Problem::RowOutside)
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
        assert_eq!(
            refused(&replaced(CLOSES[0], line)),
            (CLOSES[0], Problem::Shape),
            "{line}"
        );
    }
    let opens = [
        (
            OPENS[0],
            r#"{"phase":"load","begin_us":5000000,"command_us":5000000}"#,
        ),
        (OPENS[0], r#"{"phase":"load"}"#),
        (OPENS[0], r#"{"phase":"load","begin_us":-1}"#),
        (OPENS[3], r#"{"phase":"restart","begin_us":9200000}"#),
        (
            OPENS[4],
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
    let samples = Samples::read(replaced(4, instant).as_bytes()).expect("an instant row reads");
    let row = samples.phases()[0].rows()[1];
    assert_eq!(
        (row.intended_us(), row.start_us(), row.end_us()),
        (5_000_310, 5_000_310, 5_000_310)
    );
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
    let samples = Samples::read(replaced(3, at_end).as_bytes()).expect("a row ending at end_us");
    let load = &samples.phases()[0];
    assert_eq!(
        (load.rows().len(), load.rows()[0].end_us(), load.end_us()),
        (8, 5_003_700, 5_003_700)
    );
}

#[test]
fn a_phase_closed_before_its_begin_is_refused_at_its_closing_line() {
    let close = r#"{"phase":"load","end_us":4999999}"#;
    let mut lines = lines();
    lines.splice(2..10, []);
    lines[2] = close.to_owned();
    let text = joined(&lines);
    assert_eq!(refused(&text), (3, Problem::CloseBeforeBegin));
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
        (CLOSES[0], "{\"phase\":\"load\",\"end_us\":5003700}\t"),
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
    let mut spaced = lines();
    spaced[3] = "[5000310, 5000310,\t5001200 , \"fill\",1,1048576,\"acked\"]".to_owned();
    spaced[CLOSES[0] - 1] = "{\"phase\": \"load\", \"end_us\": 5003700}".to_owned();
    assert_eq!(Samples::read(joined(&spaced).as_bytes()), Ok(whole));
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
            "line 7: is a fill with no earlier miss of its key and intended_us",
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
    let load = r#"[4999990,4999990,4999999,"fill",0,1048576,"acked"]"#;
    assert_eq!(refused(&replaced(3, load)), (3, Problem::BeforeBegin));
    let saturation = r#"[8099990,8099990,8099999,"get",1,1048576,"hit"]"#;
    assert_eq!(
        refused(&replaced(22, saturation)),
        (22, Problem::BeforeBegin)
    );
    let at_begin = r#"[5000000,5000000,5000000,"fill",0,1048576,"acked"]"#;
    let samples = Samples::read(replaced(3, at_begin).as_bytes()).expect("a row at begin_us reads");
    let row = samples.phases()[0].rows()[0];
    assert_eq!(
        (row.intended_us(), row.start_us(), row.end_us()),
        (5_000_000, 5_000_000, 5_000_000)
    );
    let mut early_command = lines();
    early_command[OPENS[3] - 1] =
        r#"{"phase":"restart","begin_us":9200000,"command_us":9199999}"#.to_owned();
    assert_eq!(
        refused(&joined(&early_command)),
        (OPENS[3], Problem::CommandBeforeBegin)
    );
}

#[test]
fn a_phase_opened_before_the_previous_phase_ends_is_refused_at_its_opening_line() {
    let early = replaced(21, r#"{"phase":"saturation","begin_us":8000099}"#);
    assert_eq!(refused(&early), (21, Problem::BeforePrevious));
    let touching = replaced(21, r#"{"phase":"saturation","begin_us":8000100}"#);
    let samples = Samples::read(touching.as_bytes()).expect("a phase may begin at the last end");
    assert_eq!(samples.phases()[2].begin_us(), 8_000_100);
    for command in [9_099_999, 9_100_000, 9_199_999] {
        let opener = format!(r#"{{"phase":"restart","begin_us":9200000,"command_us":{command}}}"#);
        assert_eq!(
            refused(&replaced(33, &opener)),
            (33, Problem::CommandBeforeBegin),
            "{opener}"
        );
    }
    let at_begin = r#"{"phase":"restart","begin_us":9200000,"command_us":9200000}"#;
    let samples =
        Samples::read(replaced(33, at_begin).as_bytes()).expect("a command at its begin_us");
    let restart = &samples.phases()[3];
    assert_eq!(
        (restart.begin_us(), restart.command_us()),
        (9_200_000, Some(9_200_000))
    );
    let late_begins = [
        (
            OPENS[3],
            r#"{"phase":"restart","begin_us":9099999,"command_us":9200050}"#,
        ),
        (
            OPENS[4],
            r#"{"phase":"refill","begin_us":12599999,"command_us":12700040}"#,
        ),
    ];
    for (line, opener) in late_begins {
        assert_eq!(
            refused(&replaced(line, opener)),
            (line, Problem::BeforePrevious),
            "{opener}"
        );
    }
    let touching = r#"{"phase":"refill","begin_us":12600000,"command_us":12700040}"#;
    let samples = Samples::read(replaced(OPENS[4], touching).as_bytes())
        .expect("a commanded phase may begin at the last end");
    assert_eq!(samples.phases()[4].begin_us(), 12_600_000);
}

#[test]
fn a_row_intended_before_its_phase_s_origin_is_refused_with_its_number() {
    let restart = r#"[9200049,9600004,9600284,"get",5,1048576,"error"]"#;
    let line = OPENS[3] + 1;
    assert_eq!(
        refused(&replaced(line, restart)),
        (line, Problem::EarlyIntent)
    );
    let later = r#"[9599999,10600004,10600284,"get",0,1048576,"hit"]"#;
    let mut moved = lines();
    moved[OPENS[3] - 1] =
        r#"{"phase":"restart","begin_us":9200000,"command_us":9600000}"#.to_owned();
    moved[OPENS[3] + 4] = later.to_owned();
    assert_eq!(
        refused(&joined(&moved)),
        (OPENS[3] + 5, Problem::EarlyIntent)
    );
    let refill = r#"[12700039,12700039,12700900,"fill",0,1048576,"acked"]"#;
    let line = OPENS[4] + 1;
    assert_eq!(
        refused(&replaced(line, refill)),
        (line, Problem::EarlyIntent)
    );
    let at_command = r#"[12700040,12700040,12700900,"fill",0,1048576,"acked"]"#;
    let samples = Samples::read(replaced(line, at_command).as_bytes())
        .expect("a row intended at its command reads");
    assert_eq!(samples.phases()[4].rows()[0].intended_us(), 12_700_040);
    let steady_get = r#"[5999999,6000104,6000384,"get",5,1048576,"hit"]"#;
    let line = OPENS[1] + 1;
    assert_eq!(
        refused(&replaced(line, steady_get)),
        (line, Problem::EarlyIntent)
    );
    let steady_fill = r#"[5999999,6667060,6667950,"fill",8,1048576,"acked"]"#;
    assert_eq!(
        refused(&replaced(OPENS[1] + 4, steady_fill)),
        (OPENS[1] + 4, Problem::EarlyIntent)
    );
    let load = r#"[4999999,4999999,5001200,"fill",1,1048576,"acked"]"#;
    assert_eq!(
        refused(&replaced(OPENS[0] + 2, load)),
        (OPENS[0] + 2, Problem::EarlyIntent)
    );
    let saturation = r#"[8099999,8099999,8100300,"get",1,1048576,"hit"]"#;
    assert_eq!(
        refused(&replaced(OPENS[2] + 1, saturation)),
        (OPENS[2] + 1, Problem::EarlyIntent)
    );
}

#[test]
fn a_closed_loop_row_that_starts_after_its_intent_is_refused_with_its_number() {
    let rows = [
        (
            OPENS[0] + 2,
            r#"[5000310,5000311,5001200,"fill",1,1048576,"acked"]"#,
        ),
        (
            OPENS[2] + 1,
            r#"[8100010,8100011,8100300,"get",1,1048576,"hit"]"#,
        ),
        (
            OPENS[4] + 1,
            r#"[12700100,12700101,12700900,"fill",0,1048576,"acked"]"#,
        ),
    ];
    for (line, row) in rows {
        assert_eq!(
            refused(&replaced(line, row)),
            (line, Problem::LateStart),
            "{row}"
        );
    }
    let whole = Samples::read(GOLDEN.as_bytes()).expect("the golden file reads");
    let steady = whole.phases()[1].rows()[0];
    assert!(steady.intended_us() < steady.start_us());
}

#[test]
fn an_open_loop_fill_with_no_earlier_miss_of_its_key_and_intent_is_refused_at_its_line() {
    let steady = r#"[6666767,6667060,6667950,"fill",8,1048576,"acked"]"#;
    let line = OPENS[1] + 4;
    assert_eq!(
        refused(&replaced(line, steady)),
        (line, Problem::UnansweredFill)
    );
    let restart = r#"[10266667,10266960,10267850,"fill",8,1048576,"acked"]"#;
    let line = OPENS[3] + 4;
    assert_eq!(
        refused(&replaced(line, restart)),
        (line, Problem::UnansweredFill)
    );
    let other_key = r#"[6666766,6667060,6667950,"fill",9,1048576,"refused"]"#;
    let line = OPENS[1] + 4;
    assert_eq!(
        refused(&replaced(line, other_key)),
        (line, Problem::UnansweredFill)
    );
    let before_the_miss_ends = r#"[6666766,6667049,6667950,"fill",8,1048576,"acked"]"#;
    assert_eq!(
        refused(&replaced(line, before_the_miss_ends)),
        (line, Problem::UnansweredFill)
    );
    let at_the_miss_end = r#"[6666766,6667050,6667950,"fill",8,1048576,"acked"]"#;
    let samples = Samples::read(replaced(line, at_the_miss_end).as_bytes())
        .expect("a fill may start when its miss ends");
    assert_eq!(samples.phases()[1].rows()[3].start_us(), 6_667_050);
    let mut first = lines();
    let fill = first.remove(line - 1);
    first.insert(line - 2, fill);
    let samples = Samples::read(joined(&first).as_bytes())
        .expect("a fill may stand before its miss in the file");
    assert_eq!(samples.phases()[1].rows()[2].op(), Op::Fill);
    let retried = inserted(
        line + 1,
        r#"[6666766,6668000,6668100,"fill",8,1048576,"acked"]"#,
    );
    let samples = Samples::read(retried.as_bytes()).expect("a retried fill reads");
    assert_eq!(samples.phases()[1].rows().len(), 8);
    let mut both = lines();
    both[line - 1] = steady.to_owned();
    both[CLOSES[1] - 1] = r#"{"phase":"steady","end_us":7667049}"#.to_owned();
    assert_eq!(refused(&joined(&both)), (CLOSES[1] - 1, Problem::PastEnd));
}

#[test]
fn each_pair_of_competing_refusals_reports_the_one_checked_first() {
    let restart = [9_200_000, 9_200_050, 9_199_999];
    let refill = [12_700_000, 12_700_040, 12_710_000];
    assert_eq!(
        refused(&commanded(restart, refill)),
        (CLOSES[2] + 2, Problem::CloseBeforeBegin)
    );
    let mut rows = lines();
    rows[OPENS[3]] = r#"[9100500,9100500,9100600,"get",5,1048576,"error"]"#.to_owned();
    assert_eq!(
        refused(&joined(&rows)),
        (OPENS[3] + 1, Problem::BeforeBegin)
    );
    let load = r#"[5000310,5000311,5001200,"fill",1,1048576,"acked"]"#;
    let mut rows = lines();
    rows[OPENS[0] + 1] = load.to_owned();
    rows[OPENS[0] + 3] = r#"[5000910,5000910,5001800,"put",3,1048576,"acked"]"#.to_owned();
    assert_eq!(refused(&joined(&rows)), (OPENS[0] + 2, Problem::LateStart));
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

#[test]
fn a_command_us_before_the_previous_end_names_the_command_and_not_the_opening() {
    let opener = r#"{"phase":"restart","begin_us":9200000,"command_us":9050000}"#;
    assert_eq!(
        refused(&replaced(OPENS[3], opener)),
        (OPENS[3], Problem::CommandBeforeBegin)
    );
    let refusal = Samples::read(replaced(OPENS[3], opener).as_bytes()).expect_err("refused");
    assert_eq!(
        refusal.to_string(),
        format!("line {}: holds a command_us before its begin_us", OPENS[3])
    );
}

#[test]
fn a_line_longer_than_4096_bytes_is_refused_with_its_number_before_it_is_parsed() {
    let padded = |length: usize| {
        let head = "[5000310,";
        let tail = r#"5000310,5001200,"fill",1,1048576,"acked"]"#;
        format!(
            "{head}{}{tail}",
            " ".repeat(length - head.len() - tail.len())
        )
    };
    let at_limit = padded(super::LINE_MAX_BYTES);
    assert_eq!(at_limit.len(), 4096);
    let samples =
        Samples::read(replaced(4, &at_limit).as_bytes()).expect("a line of 4,096 bytes reads");
    assert_eq!(samples.phases()[0].rows()[1].end_us(), 5_001_200);
    let past = padded(super::LINE_MAX_BYTES + 1);
    assert_eq!(refused(&replaced(4, &past)), (4, Problem::LongLine));
    let broken = format!("[{}", "1,".repeat(3000));
    assert_eq!(refused(&replaced(4, &broken)), (4, Problem::LongLine));
    let unended = format!("{GOLDEN}{}", "7".repeat(4097));
    assert_eq!(
        refused(&unended),
        (GOLDEN.lines().count() + 1, Problem::LongLine)
    );
}

#[test]
fn a_saturation_fill_answers_an_earlier_miss_of_its_key_and_intent() {
    let mut rows = lines();
    rows[OPENS[2] + 1] = r#"[8199910,8199910,8200200,"get",0,1048576,"miss"]"#.to_owned();
    rows[OPENS[2] + 2] = r#"[8199910,8200300,8300100,"fill",0,1048576,"acked"]"#.to_owned();
    let samples = Samples::read(joined(&rows).as_bytes()).expect("an answering fill reads");
    let fill = samples.phases()[2].rows()[2];
    assert!(fill.intended_us() < fill.start_us());
    rows[OPENS[2] + 2] = r#"[8199911,8200300,8300100,"fill",0,1048576,"acked"]"#.to_owned();
    assert_eq!(
        refused(&joined(&rows)),
        (OPENS[2] + 3, Problem::UnansweredFill)
    );
}
