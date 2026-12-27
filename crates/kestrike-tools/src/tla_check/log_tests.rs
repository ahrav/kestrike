use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::{
    Location, Section, ends_with, listed, outcomes, parsed, state_counts, steps, takes_step,
    uncovered,
};
use crate::json::{self, Integer, Value};
use crate::tla_check::recorded_support::{
    self, Raised, Row, case_of, named, object_of, replay, text_of, unescaped, value, values,
};

const NAME: &str = "log_recorded.json";
const DOCUMENT: &str = include_str!("log_recorded.json");

static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| recorded_support::rows(NAME, DOCUMENT));

fn rows_of(function: &str) -> Vec<Row> {
    ROWS.iter()
        .filter(|row| row.function == function)
        .cloned()
        .collect()
}

/// [`crate::python::decimal`] reports `LIMIT` for every over-limit row because each holds 4,301 digits.
const LIMIT: &str = "a string of 4301 digits passes the limit of 4300 for integer conversion";

/// The code points that Unicode 13.0 leaves unassigned in the recorded sentences: Python's `repr` writes
/// each as an escape, and [`crate::text::Text::repr`] writes the code point itself.
const UNASSIGNED: [char; 3] = ['\u{378}', '\u{1e4d0}', '\u{1e4f1}'];

/// A row of the interpreter's own `ValueError` at its digit limit holds no sentence, and the library
/// returns [`LIMIT`] there. A sentence of a log reader is fixed words around the `repr` of a line, so the
/// whole of it takes each code point of [`UNASSIGNED`] in place of its escape.
fn as_written(row: &Row) -> Result<Value, Raised> {
    row.result.clone().map_err(|raised| Raised {
        sentence: Some(match raised.sentence {
            None => LIMIT.to_owned(),
            Some(sentence) => unescaped(&sentence, &UNASSIGNED),
        }),
        ..raised
    })
}

#[test]
fn as_written_turns_each_escape_of_a_code_point_and_keeps_an_escaped_backslash() {
    let raised = |sentence: String| Raised {
        class: "ValueError".to_owned(),
        sentence: Some(sentence),
    };
    let row = Row {
        function: "listed".to_owned(),
        arguments: vec![value(
            "A\u{378}\\u0378 \u{1e4f1}\\U0001e4f1 \\\u{378}\u{378}",
        )],
        result: Err(raised(
            r"'A\u0378\\u0378 \U0001e4f1\\U0001e4f1 \\\u0378\u0378'".to_owned(),
        )),
    };
    assert_eq!(
        as_written(&row),
        Err(raised(format!(
            "'A\u{378}{} \u{1e4f1}{} {}\u{378}\u{378}'",
            r"\\u0378", r"\\U0001e4f1", r"\\"
        )))
    );
}

fn log_of(arguments: &[Value], at: usize) -> &str {
    text_of(&arguments[at])
}

fn actions_of(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(|item| text_of(item).to_owned()).collect(),
        other => panic!("{} is no list of actions", json::line(other)),
    }
}

fn integer(value: &Integer) -> Value {
    Value::Integer(value.clone())
}

fn pair((line, column): &(Integer, Integer)) -> Value {
    Value::Array(vec![integer(line), integer(column)])
}

fn location(location: &Location) -> Value {
    Value::Array(vec![
        value(&location.module),
        pair(&location.first),
        pair(&location.last),
    ])
}

fn section(section: &Section) -> Value {
    let mut fields = json::Object::new();
    fields.insert("name", value(&section.name));
    fields.insert("ran", Value::Bool(section.ran));
    let spans = section
        .spans
        .iter()
        .map(|(depth, at, count)| {
            Value::Array(vec![
                Value::Integer(Integer::from(*depth)),
                location(at),
                integer(count),
            ])
        })
        .collect();
    fields.insert("spans", Value::Array(spans));
    Value::Object(fields)
}

fn replay_outcomes(rows: &[Row]) -> usize {
    replay(rows, "outcomes", as_written, |arguments| {
        Ok(values(&outcomes(log_of(arguments, 0))))
    })
}

/// These rows pass a bare string for `actions`. [`ends_with`] takes a slice of action names; the script
/// raises `TypeError` for each row.
const BARE: [&str; 2] = ["Exclude", "OldServe"];

fn replay_actions(rows: &[Row], function: &str, reader: fn(&str, &[String]) -> bool) -> usize {
    replay(rows, function, as_written, |arguments| {
        Ok(Value::Bool(reader(
            log_of(arguments, 0),
            &actions_of(&arguments[1]),
        )))
    })
}

#[test]
fn every_row_names_one_of_the_recorded_readers() {
    let functions: BTreeSet<&str> = ROWS.iter().map(|row| row.function.as_str()).collect();
    let expected = [
        "ends_with",
        "listed",
        "outcomes",
        "parsed",
        "state_counts",
        "steps",
        "takes_step",
        "uncovered",
    ];
    assert_eq!(functions, expected.into_iter().collect());
    assert_eq!(ROWS.len(), 991);
}

const TERMINAL: usize = 169;
const ORDER: usize = 1;
const HEADINGS: usize = 30;

#[test]
fn a_terminal_line_runs_from_the_start_of_a_line_to_its_end() {
    assert_eq!(replay_outcomes(&rows_of("outcomes")[..TERMINAL]), 169);
}

#[test]
fn the_outcomes_keep_the_log_s_order_and_leave_out_the_trace_headings() {
    let rows = rows_of("outcomes");
    let order = &rows[TERMINAL..TERMINAL + ORDER];
    assert!(log_of(&order[0].arguments, 0).starts_with(super::TRACE_HEADINGS[0]));
    assert_eq!(replay_outcomes(order), 1);
}

#[test]
fn a_trace_heading_is_no_outcome_only_as_a_whole_line() {
    let rows = rows_of("outcomes");
    let headings = &rows[TERMINAL + ORDER..];
    assert_eq!(log_of(&headings[0].arguments, 0), super::TRACE_HEADINGS[0]);
    assert_eq!(replay_outcomes(headings), 30);
    assert_eq!(TERMINAL + ORDER + HEADINGS, rows.len());
}

#[test]
fn an_action_is_covered_by_its_last_coverage_line_with_a_generated_state() {
    let count = replay(&ROWS, "uncovered", as_written, |arguments| {
        let case = case_of(object_of(&arguments[0]));
        uncovered(&case, log_of(arguments, 1)).map(|missing| values(&missing))
    });
    assert_eq!(count, 39);
}

#[test]
fn line_starts_ahead_of_one_closer_share_one_search_of_the_log_for_it() {
    let log = format!("{}>: 1:7\n", "<Next line 3\n".repeat(20_000));
    assert_eq!(log.len(), 260_007);
    let (generated, searched) = super::generated(&log);
    assert_eq!(generated.get("Next"), Some(&"7"));
    assert_eq!(generated.len(), 1);
    assert_eq!(searched, log.len() - "<: 1:7\n".len());
    let case = super::Case::new("stray", "Stray", "Stray", "Stray", &["Next", "Other"]);
    assert_eq!(uncovered(&case, &log).ok(), Some(vec!["Other".to_owned()]));
    let unclosed = "<Next line 3\n".repeat(20_000);
    let (generated, searched) = super::generated(&unclosed);
    assert!(generated.is_empty());
    assert_eq!(searched, unclosed.len() - 1);
    let uncounted = format!(
        "{}>: x\n<Last line 2>: 4:5\n",
        "<Next line 3\n".repeat(1000)
    );
    let (generated, searched) = super::generated(&uncounted);
    let read: Vec<_> = generated.iter().collect();
    assert_eq!(read, [(&"Last", &"5")]);
    assert_eq!(searched, 13_000 + "Last line 2>".len());
    let apart = format!("<Next line 3>: 1:0\n{log}<Other line 9\n<Last line 2>: 4:5\n");
    let (generated, searched) = super::generated(&apart);
    let read: Vec<_> = ["Next", "Other", "Last"]
        .map(|action| generated.get(action).copied())
        .into();
    assert_eq!(read, [Some("7"), Some("5"), Some("5")]);
    assert!(searched <= apart.len(), "{searched}");
    let indented = super::generated(" <Next line 3>: 1:7\n").0;
    assert!(indented.is_empty());
}

#[test]
fn a_step_is_a_whole_state_line_that_names_an_action() {
    let count = replay(&ROWS, "steps", as_written, |arguments| {
        Ok(values(&steps(log_of(arguments, 0))))
    });
    assert_eq!(count, 173);
}

#[test]
fn the_state_counts_are_those_of_the_last_complete_report() {
    let count = replay(&ROWS, "state_counts", as_written, |arguments| {
        Ok(state_counts(log_of(arguments, 0)).map_or(Value::Null, |counts| values(&counts)))
    });
    assert_eq!(count, 20);
}

#[test]
fn listed_gives_each_recorded_section_or_sentence() {
    let count = replay(&ROWS, "listed", as_written, |arguments| {
        listed(log_of(arguments, 0))
            .map(|sections| Value::Array(sections.iter().map(section).collect()))
    });
    assert_eq!(count, 124);
    let refusals: BTreeSet<&str> = ROWS
        .iter()
        .filter(|row| row.function == "listed")
        .filter_map(|row| row.result.as_ref().err()?.sentence.as_deref())
        .map(|sentence| sentence.split_once(": ").map_or(sentence, |(head, _)| head))
        .collect();
    assert_eq!(refusals.len(), 4, "{refusals:?}");
}

#[test]
fn parsed_gives_each_recorded_answer() {
    let count = replay(&ROWS, "parsed", as_written, |arguments| {
        Ok(Value::Bool(parsed(
            &named(&arguments[..2]),
            log_of(arguments, 2),
        )))
    });
    assert_eq!(count, 24);
}

#[test]
fn takes_step_and_ends_with_give_each_recorded_answer() {
    assert_eq!(replay_actions(&ROWS, "takes_step", takes_step), 30);
    let (bare, listed): (Vec<Row>, Vec<Row>) = rows_of("ends_with")
        .into_iter()
        .partition(|row| matches!(row.arguments[1], Value::String(_)));
    let skipped: Vec<&str> = bare.iter().map(|row| text_of(&row.arguments[1])).collect();
    assert_eq!(skipped, BARE);
    assert!(bare.iter().all(|row| {
        row.result
            .as_ref()
            .is_err_and(|raised| raised.class == "TypeError")
    }));
    assert_eq!(replay_actions(&listed, "ends_with", ends_with), 379);
}

#[test]
fn locations_order_by_module_then_by_each_number_s_value() {
    let at = |module: &str, first: (u64, u64), last: (u64, u64)| Location {
        module: module.to_owned(),
        first: (Integer::from(first.0), Integer::from(first.1)),
        last: (Integer::from(last.0), Integer::from(last.1)),
    };
    let ordered = [
        at("Identity", (20, 1), (20, 9)),
        at("M", (9, 1), (9, 10)),
        at("M", (9, 1), (12, 9)),
        at("M", (9, 1), (30, 9)),
        at("M", (9, 9), (12, 10)),
        at("M", (9, 10), (12, 9)),
        at("M", (10, 1), (12, 9)),
        at("M", (10, 1), (12, 10)),
    ];
    let mut found = ordered.to_vec();
    found.reverse();
    found.sort();
    assert_eq!(found, ordered);
}

/// For a CRLF log of 20,000 value lines, the block spans line 1 through the end of the log, and the
/// reader strips each CRLF terminator while it asks for fewer bytes than three times the log's length.
/// For 20,000 value lines with 2,000 `a` characters inside each quoted string, the reader requests
/// fewer bytes than half the log's length, which a reader that copies each line exceeds.
#[test]
fn the_block_reader_holds_a_cr_lf_log_s_lines_once() {
    let value = "/\\ media = <<[l |-> 1, g |-> 1], [l |-> 0, g |-> 0]>>\n";
    let step = "State 2: <Exclude(1) line 160, col 5 to line 167, col 60 of module Recovery>\n";
    let crlf = |value: &str| {
        format!(
            "{}\nState 1: <Initial predicate>\n{step}{}",
            super::TRACE_HEADINGS[0],
            value.repeat(20_000)
        )
        .replace('\n', "\r\n")
    };
    let log = crlf(value);
    let _ = super::counterexample(&crlf("/\\ x = 1\n"));
    let ((lines, start, end), bytes) = crate::heap::asked(|| super::counterexample(&log));
    assert_eq!(
        (start, end, lines[1], lines[lines.len() - 2]),
        (
            1,
            20_004,
            "State 1: <Initial predicate>",
            value.trim_end_matches('\n')
        )
    );
    assert!(
        bytes < 3 * log.len(),
        "{bytes} bytes asked for a log of {}",
        log.len()
    );
    let wide = crlf(&format!("/\\ x = \"{}\"\n", "a".repeat(2_000)));
    let (_, bytes) = crate::heap::asked(|| super::counterexample(&wide));
    assert!(
        bytes < wide.len() / 2,
        "{bytes} bytes asked for a log of {}",
        wide.len()
    );
}

/// `closed` differs from the first line only by the closing quote, so the refusal of that line rests on
/// its open string.
#[test]
fn an_unterminated_string_of_escaped_quotes_refuses_its_step() {
    let location = " line 1, col 1 to line 1, col 2 of module M>";
    let escaped = "\\\"".repeat(16_000);
    let trace = |line: &str| {
        format!(
            "{}\nState 1: <Initial predicate>\n{line}\n",
            super::TRACE_HEADINGS[0]
        )
    };
    for line in [
        format!("State 2: <Exclude(\"{escaped}){location}"),
        format!("/\\ x = \"{escaped}"),
    ] {
        assert!(!ends_with(&trace(&line), &["Exclude"]), "{}", &line[..20]);
        assert!(!takes_step(&trace(&line), &["Exclude"]), "{}", &line[..20]);
    }
    let closed = format!("State 2: <Exclude(\"{escaped}\"){location}");
    assert!(ends_with(&trace(&closed), &["Exclude"]));
}
