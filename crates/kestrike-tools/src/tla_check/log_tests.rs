use std::collections::BTreeSet;

use super::{
    Location, Section, ends_with, listed, outcomes, parsed, state_counts, steps, takes_step,
    uncovered,
};
use crate::json::{self, Integer, Value};
use crate::tla_check::recorded_support::{
    self, Raised, Row, case_of, named, object_of, replay, text_of, value, values,
};

const NAME: &str = "log_recorded.json";
const DOCUMENT: &str = include_str!("log_recorded.json");

fn recorded() -> Vec<Row> {
    recorded_support::rows(NAME, DOCUMENT)
}

fn rows_of(function: &str) -> Vec<Row> {
    recorded()
        .into_iter()
        .filter(|row| row.function == function)
        .collect()
}

/// [`crate::python::decimal`] reports `LIMIT` for every over-limit row because each holds 4,301 digits.
const LIMIT: &str = "a string of 4301 digits passes the limit of 4300 for integer conversion";

/// A row of the interpreter's own `ValueError` at its digit limit holds no sentence, and the library
/// returns [`LIMIT`] there. Python's `repr` writes U+0378, which Unicode 13.0 leaves unassigned, as the
/// escape `\u0378`, and [`crate::text::Text::repr`] writes the code point itself.
fn as_written(row: &Row) -> Result<Value, Raised> {
    let holds = json::line(&Value::Array(row.arguments.clone())).contains("\\u0378");
    row.result.clone().map_err(|raised| Raised {
        sentence: Some(match raised.sentence {
            None => LIMIT.to_owned(),
            Some(sentence) if holds => sentence.replace("\\u0378", "\u{378}"),
            Some(sentence) => sentence,
        }),
        ..raised
    })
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

#[test]
fn every_row_names_one_of_the_recorded_readers() {
    let functions: BTreeSet<String> = recorded().into_iter().map(|row| row.function).collect();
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
    assert_eq!(functions, expected.into_iter().map(str::to_owned).collect());
    assert_eq!(recorded().len(), 367);
}

#[test]
fn a_terminal_line_runs_from_the_start_of_a_line_to_its_end() {
    assert_eq!(replay_outcomes(&rows_of("outcomes")[..169]), 169);
}

#[test]
fn the_outcomes_keep_the_log_s_order_and_leave_out_the_trace_headings() {
    assert_eq!(replay_outcomes(&rows_of("outcomes")[169..170]), 1);
}

#[test]
fn a_trace_heading_is_no_outcome_only_as_a_whole_line() {
    let rows = rows_of("outcomes");
    assert_eq!(replay_outcomes(&rows[170..]), 30);
    assert_eq!(169 + 1 + 30, rows.len());
}

#[test]
fn an_action_is_covered_by_its_last_coverage_line_with_a_generated_state() {
    let count = replay(&recorded(), "uncovered", as_written, |arguments| {
        let case = case_of(object_of(&arguments[0]));
        uncovered(&case, log_of(arguments, 1)).map(|missing| values(&missing))
    });
    assert_eq!(count, 28);
}

#[test]
fn a_step_is_a_whole_state_line_that_names_an_action() {
    let count = replay(&recorded(), "steps", as_written, |arguments| {
        Ok(values(&steps(log_of(arguments, 0))))
    });
    assert_eq!(count, 12);
}

#[test]
fn the_state_counts_are_those_of_the_last_complete_report() {
    let count = replay(&recorded(), "state_counts", as_written, |arguments| {
        Ok(state_counts(log_of(arguments, 0)).map_or(Value::Null, |counts| values(&counts)))
    });
    assert_eq!(count, 17);
}

#[test]
fn listed_gives_each_recorded_section_or_sentence() {
    let rows = recorded();
    let count = replay(&rows, "listed", as_written, |arguments| {
        listed(log_of(arguments, 0))
            .map(|sections| Value::Array(sections.iter().map(section).collect()))
    });
    assert_eq!(count, 69);
    let refusals: BTreeSet<&str> = rows
        .iter()
        .filter(|row| row.function == "listed")
        .filter_map(|row| row.result.as_ref().err()?.sentence.as_deref())
        .map(|sentence| sentence.split(": ").next().unwrap_or(sentence))
        .collect();
    let expected = [
        "tlc.log has no complete coverage report",
        "tlc.log's coverage report holds a line that is neither a header nor a span line",
        "tlc.log's coverage report holds a span line before its first header",
        "tlc.log's last complete coverage report has no section",
    ];
    assert_eq!(refusals, expected.into_iter().collect());
}

#[test]
fn parsed_gives_each_recorded_answer() {
    let count = replay(&recorded(), "parsed", as_written, |arguments| {
        Ok(Value::Bool(parsed(
            &named(&arguments[..2]),
            log_of(arguments, 2),
        )))
    });
    assert_eq!(count, 17);
}

#[test]
fn takes_step_and_ends_with_give_each_recorded_answer() {
    let rows = recorded();
    for (function, reader) in [
        (
            "takes_step",
            takes_step::<String> as fn(&str, &[String]) -> bool,
        ),
        ("ends_with", ends_with::<String>),
    ] {
        let count = replay(&rows, function, as_written, |arguments| {
            Ok(Value::Bool(reader(
                log_of(arguments, 0),
                &actions_of(&arguments[1]),
            )))
        });
        assert_eq!(count, 12, "{function}");
    }
}

#[test]
fn locations_order_by_module_then_by_each_number_s_value() {
    let at = |module: &str, first: u64, last: u64| Location {
        module: module.to_owned(),
        first: (Integer::from(first), Integer::from(1u64)),
        last: (Integer::from(last), Integer::from(9u64)),
    };
    let mut found = vec![
        at("M", 10, 12),
        at("Identity", 20, 20),
        at("M", 9, 30),
        at("M", 9, 12),
    ];
    found.sort();
    assert_eq!(
        found,
        [
            at("Identity", 20, 20),
            at("M", 9, 12),
            at("M", 9, 30),
            at("M", 10, 12)
        ]
    );
}
