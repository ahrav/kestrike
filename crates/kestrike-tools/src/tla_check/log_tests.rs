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

#[test]
fn the_block_reader_walks_a_cr_lf_log_s_lines_without_holding_them() {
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
    let _ = steps(&crlf("/\\ x = 1\n"));
    let (found, bytes) = crate::heap::asked(|| steps(&log));
    assert_eq!(found, ["Exclude"]);
    assert_eq!(super::trace_block(&log).map(|(_, behind)| behind), Some(""));
    assert!(
        bytes < 1_024,
        "{bytes} bytes asked for a log of {}",
        log.len()
    );
    let wide = crlf(&format!("/\\ x = \"{}\"\n", "a".repeat(2_000)));
    let (found, bytes) = crate::heap::asked(|| steps(&wide));
    assert_eq!(found, ["Exclude"]);
    assert_eq!(
        super::trace_block(&wide).map(|(_, behind)| behind),
        Some("")
    );
    assert!(
        bytes < 1_024,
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

const EDITS: [&str; 20] = [
    "",
    " ",
    ":",
    ">",
    "<",
    "(",
    ")",
    "|",
    ",",
    "\"",
    "0",
    "7",
    "a",
    "S",
    "\r",
    "\u{663}",
    "\u{1e4f1}",
    "\u{b2}",
    "\u{17f}",
    "\u{212a}",
];

fn edited(line: &str) -> Vec<String> {
    edited_with(line, &EDITS)
}

fn edited_with(line: &str, edits: &[&str]) -> Vec<String> {
    let mut lines = vec![line.to_owned()];
    for (at, c) in line.char_indices() {
        for edit in edits {
            lines.push(format!(
                "{}{edit}{}",
                &line[..at],
                &line[at + c.len_utf8()..]
            ));
            if !edit.is_empty() {
                lines.push(format!("{}{edit}{}", &line[..at], &line[at..]));
            }
        }
    }
    for edit in edits.iter().filter(|edit| !edit.is_empty()) {
        lines.push(format!("{line}{edit}"));
    }
    lines
}

fn place(digit: &str, word: &str) -> String {
    format!(
        r"line (?P<first>{digit}+), col (?P<start>{digit}+) to line (?P<last>{digit}+), col (?P<end>{digit}+) of module (?P<module>{word}+)"
    )
}

fn pattern(text: &str) -> regex::Regex {
    let (digit, word) = (&*crate::python::DIGIT, &*crate::python::WORD);
    crate::classes::compiled(
        &text
            .replace("{place}", &place(digit, word))
            .replace("{digit}", digit)
            .replace("{word}", word),
    )
}

fn group<'h>(found: &regex::Captures<'h>, name: &str) -> Option<&'h str> {
    found.name(name).map(|group| group.as_str())
}

const BREAKS: &str = r"\n\r\x0B\x0C\x1C\x1D\x1E\x{85}\x{2028}\x{2029}";

/// `LOG_STRING` captures the closing quote in group 1. The group is empty where a line break or the end
/// of the line cuts the string.
static LOG_STRING: LazyLock<regex::Regex> = LazyLock::new(|| {
    crate::classes::compiled(&format!(r#""(?:\\[^{BREAKS}]|[^"\\{BREAKS}])*("?)"#))
});

/// `masked` returns `line` with each closed string literal replaced by `|`, so a double quote stays
/// only where a string stays open.
fn masked(line: &str) -> std::borrow::Cow<'_, str> {
    LOG_STRING.replace_all(line, |found: &regex::Captures<'_>| {
        if found[1].is_empty() {
            found[0].to_owned()
        } else {
            "|".to_owned()
        }
    })
}

#[test]
fn the_mask_reads_each_text_of_six_code_points_as_the_string_pattern_does() {
    let alphabet = ['"', '\\', ')', 'a', '\u{2028}'];
    let mut texts = vec![String::new()];
    let mut from = 0;
    for _ in 0..6 {
        let longest = texts.len();
        for at in from..longest {
            for c in alphabet {
                texts.push(format!("{}{c}", texts[at]));
            }
        }
        from = longest;
    }
    assert_eq!(texts.len(), 19_531);
    let breaks = [
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    for cut in breaks {
        texts.push(format!("(\"a{cut}\")"));
        texts.push(format!("(\"a\\{cut}\")"));
        texts.push(format!("(\"a\"){cut}(\"b\")"));
    }
    let mut into = String::from("text of an earlier line");
    let mut closed = 0;
    for text in &texts {
        let expected = masked(text);
        let found = super::mask(text, &mut into).map(|()| into.as_str());
        let expected = (!expected.contains('"')).then_some(&*expected);
        assert_eq!(found, expected, "{text:?}");
        closed += usize::from(expected.is_some_and(|masked| masked.contains('|')));
    }
    assert!(closed > 2_000, "{closed}");
}

#[test]
fn the_report_matchers_read_each_edit_of_a_header_and_of_a_span_line_as_their_patterns_do() {
    let header = pattern(
        r"\A<(?P<operator>{word}+) {place}(?: \((?P<located>{digit}+ {digit}+ {digit}+ {digit}+)\))?>(?:: {digit}+(?::(?P<generated>{digit}+))?)?\z",
    );
    let span = pattern(r"\A  (?P<depth>\|*){place}: (?P<count>{digit}+)(?::{digit}+)?\z");
    let mut matched = [0, 0];
    for base in [
        "<Next line 12, col 3 to line 14, col 40 of module Recovery>: 7:19",
        "<Init line 5, col 1 to line 5, col 4 of module M (5 1 5 4)>: 1",
        "<a_b line 1, col 1 to line 1, col 2 of module M>",
        "  ||line 63, col 32 to line 63, col 47 of module Lifecycle: 12:438",
        "  line 9, col 1 to line 9, col 2 of module M: 0",
    ] {
        for line in edited(base) {
            let expected = header.captures(&line).map(|found| {
                (
                    group(&found, "operator")
                        .expect("a header has an operator")
                        .to_owned(),
                    group(&found, "located").map(str::to_owned),
                    group(&found, "generated").map(str::to_owned),
                )
            });
            let found = super::header(&line).map(|found| {
                (
                    found.operator.to_owned(),
                    found.located.map(str::to_owned),
                    found.generated.map(str::to_owned),
                )
            });
            assert_eq!(found, expected, "{line:?}");
            matched[0] += usize::from(expected.is_some());
            let expected = span.captures(&line).map(|found| {
                ["depth", "first", "start", "last", "end", "module", "count"].map(|name| {
                    group(&found, name)
                        .expect("a span line has each part")
                        .to_owned()
                })
            });
            let found = super::span(&line).map(|found| {
                let at = found.place;
                [
                    &"|".repeat(found.depth),
                    at.first,
                    at.start,
                    at.last,
                    at.end,
                    at.module,
                    found.count,
                ]
                .map(str::to_owned)
            });
            assert_eq!(found, expected, "{line:?}");
            matched[1] += usize::from(expected.is_some());
        }
    }
    assert!(matched[0] > 300 && matched[1] > 300, "{matched:?}");
}

#[test]
fn the_step_matchers_read_each_edit_of_a_state_line_as_their_patterns_do() {
    let step = pattern(
        r"\AState (?P<number>[2-9]|[1-9]{digit}+): <(?P<action>{word}+)(?:\((?P<arguments>.*)\))? {place}>\z",
    );
    let closed = pattern("{place}>");
    let word = pattern("(?i)state");
    let summary = pattern(
        r"\A{digit}+ states generated, {digit}+ distinct states found, {digit}+ states left on queue\.\z",
    );
    let mut matched = [0, 0];
    let mut scratch = String::from("text of an earlier line");
    for base in [
        "State 2: <Exclude(1) line 160, col 5 to line 167, col 60 of module Recovery>",
        "State 12: <Step line 3, col 1 to line 3, col 9 of module M>",
        "State 3: <A((\"s\"), (2)) line 1, col 1 to line 1, col 2 of module M>",
        "State 20: <B(\"a\\\"b\\\\\", \")(\") line 1, col 1 to line 1, col 2 of module M>",
        "Back to sTATe 3: <Next line 1, col 1 to line 1, col 2 of module state>",
        "12 states generated, 7 distinct states found, 0 states left on queue.",
    ] {
        for line in edited(base) {
            let starts: Vec<usize> = word.find_iter(&line).map(|found| found.start()).collect();
            assert_eq!(
                super::state_words(&line).collect::<Vec<_>>(),
                starts,
                "{line:?}"
            );
            assert!(
                !super::state_header(&line) || !starts.is_empty(),
                "{line:?}"
            );
            let places = closed.find_iter(&line).count();
            assert_eq!(super::closed_places(&line), places, "{line:?}");
            assert_eq!(
                super::summary(&line).is_some(),
                summary.is_match(&line),
                "{line:?}"
            );
            matched[0] += usize::from(summary.is_match(&line));
            let text = masked(&line);
            let read = step.captures(&text).filter(|found| {
                !text.contains('"')
                    && starts.len() == 1
                    && places == 1
                    && super::nested(group(found, "arguments").unwrap_or(""))
            });
            for number in [2, 3, 12, 20] {
                let expected = read
                    .as_ref()
                    .filter(|found| found["number"] == number.to_string())
                    .map(|found| found["action"].to_owned());
                let found = super::step(&line, number, &mut scratch).map(str::to_owned);
                assert_eq!(found, expected, "{line:?}");
                matched[1] += usize::from(expected.is_some());
            }
        }
    }
    assert!(matched[0] > 50 && matched[1] > 300, "{matched:?}");
}

#[test]
fn a_line_with_several_offsets_is_read_once_and_in_order() {
    let text = "a state, a State\r\nnone\nSTATE\n\u{17f}tate last";
    let offsets: Vec<usize> = super::state_words(text).collect();
    assert_eq!(offsets, [2, 11, 23, 29]);
    let lines: Vec<(usize, &str)> = super::lines_at(text, offsets.into_iter()).collect();
    assert_eq!(
        lines,
        [
            (0, "a state, a State"),
            (23, "STATE"),
            (29, "\u{17f}tate last")
        ]
    );
}

#[test]
fn a_count_is_the_integer_the_decimal_reader_gives_or_its_refusal() {
    for digits in [
        "0",
        "7",
        "007",
        "9999999999999999999",
        "18446744073709551616",
        "00000000000000000000042",
        "\u{663}",
        "4\u{664}",
        "",
        "1_0",
        "-1",
        &"1".repeat(4_300),
        &"1".repeat(4_301),
    ] {
        let expected = crate::python::decimal(digits).map_err(|sentence| sentence.to_string());
        let found = super::count(digits).map_err(|error| error.to_string());
        assert_eq!(found, expected, "{digits:?}");
    }
}

#[test]
fn a_parsed_module_line_stands_between_line_breaks_or_the_ends_of_the_log() {
    let case = covering(&[]);
    let line = format!("Semantic processing of module {}", case.module);
    for cut in [
        "\n", "\r", "\r\n", "\x0b", "\x0c", "\x1c", "\x1d", "\x1e", "\u{85}", "\u{2028}",
        "\u{2029}",
    ] {
        assert!(parsed(&case, &format!("x{cut}{line}{cut}y")), "{cut:?}");
        assert!(parsed(&case, &format!("{line}{cut}")), "{cut:?}");
        assert!(parsed(&case, &format!("x{cut}{line}")), "{cut:?}");
        assert!(!parsed(&case, &format!("x{line}{cut}y")), "{cut:?}");
        assert!(!parsed(&case, &format!("x{cut}{line}y")), "{cut:?}");
        assert!(
            !parsed(&case, &format!("{line}{cut}*** Errors: 1")),
            "{cut:?}"
        );
        let mut split = case.clone();
        split.module = format!("A{cut}B");
        let text = format!("Semantic processing of module {}", split.module);
        assert!(!parsed(&split, &text), "{cut:?}");
    }
    assert!(parsed(&case, &line));
    assert!(!parsed(&case, &format!("{line} {line}")));
    assert!(!parsed(&case, &format!("{line}\u{a0}\n")));
    assert!(parsed(&case, &format!("{line}X\n{line}\n")));
    assert!(parsed(&case, &format!("x {line}\n{line}")));
    assert!(parsed(&case, &format!("{line}X\n{line}\nx {line}")));
    assert!(!parsed(&case, &format!("{line}X\nx {line}")));
}

#[test]
fn the_readers_ask_for_bytes_that_stay_under_a_bound_while_the_log_grows() {
    let case = covering(&[]);
    let filler = "<Next line 3, col 1 to\nx\n".repeat(20_000);
    let report = "The coverage statistics at 1\n<Next line 3, col 1 to line 3, col 9 of module M>: 2:5\n  line 4, col 1 to line 4, col 9 of module M: 5\nEnd of statistics.\n";
    let log = format!("The coverage statistics at 0\n{filler}{report}");
    let sany = format!("{filler}Semantic processing of module {}\n", case.module);
    let covered = covering(&["Next", "Other"]);
    let _ = (
        parsed(&case, &sany),
        uncovered(&covered, &log),
        listed(&log),
    );
    let (found, bytes) = crate::heap::asked(|| parsed(&case, &sany));
    assert!(found && bytes < 1_024, "{found} with {bytes} bytes asked");
    let (found, bytes) = crate::heap::asked(|| uncovered(&covered, &log));
    assert_eq!(found.expect("the counts convert"), ["Other"]);
    assert!(
        bytes < 4_096,
        "{bytes} bytes asked for a log of {}",
        log.len()
    );
    let (found, bytes) = crate::heap::asked(|| listed(&log));
    let sections = found.expect("the report reads");
    assert_eq!((sections.len(), sections[0].spans.len()), (1, 1));
    assert!(
        bytes < 4_096,
        "{bytes} bytes asked for a log of {}",
        log.len()
    );
}

fn covering(actions: &[&str]) -> crate::tla_check::Case {
    crate::tla_check::Case::new(
        "put",
        "Lifecycle.cfg",
        "LifecycleMC",
        "Lifecycle.tla",
        actions,
    )
}

fn coverage_read(log: &str) -> (usize, Vec<(&str, &str)>) {
    let mut searches = 0;
    let mut found = Vec::new();
    super::coverage_lines(
        log,
        |tail| {
            searches += 1;
            super::closed_at(tail)
        },
        |action, states| found.push((action, states)),
    );
    (searches, found)
}

#[test]
fn the_count_behind_a_closer_is_read_once_for_all_the_line_starts_that_share_it() {
    let case = covering(&["Next", "Other"]);
    for (starts, digits) in [(64, 64), (20_000, 4_000)] {
        let open = "<Next line 3\n".repeat(starts);
        assert_eq!(
            coverage_read(&open),
            (1, Vec::new()),
            "{starts} line starts and no closer"
        );
        let states = "7".repeat(digits);
        let shared = format!("{open}>: 1:{states}\n");
        let (searches, found) = coverage_read(&shared);
        assert_eq!(searches, 1, "{starts} line starts ahead of one closer");
        assert_eq!(found, vec![("Next", states.as_str()); starts]);
        assert_eq!(
            uncovered(&case, &shared).expect("the count converts"),
            ["Other"]
        );
        let refused = format!("{open}>: 1:{states} \n<Other line 4>: 0:{states}\n");
        let (searches, found) = coverage_read(&refused);
        assert_eq!(searches, 2, "{starts} line starts ahead of a refused count");
        assert_eq!(found, [("Other", states.as_str())]);
        assert_eq!(
            uncovered(&case, &refused).expect("the count converts"),
            ["Next"]
        );
    }
}

#[test]
fn uncovered_asks_for_the_same_bytes_whatever_the_count_of_other_actions_in_the_log() {
    let case = covering(&["Next", "Other"]);
    let asked = |others: usize| {
        let mut log: String = (0..others)
            .map(|at| format!("<Action{at} line 3, col 1 to line 3, col 9 of module M>: 1:1\n"))
            .collect();
        log.push_str("<Next line 3, col 1 to line 3, col 9 of module M>: 2:5\n");
        let (found, bytes) = crate::heap::asked(|| uncovered(&case, &log));
        assert_eq!(found.expect("the counts convert"), ["Other"]);
        bytes
    };
    let _ = asked(1);
    let (few, many) = (asked(16), asked(20_000));
    assert_eq!(few, many, "bytes asked for 16 and for 20,000 other actions");
    assert!(many < 1_024, "{many} bytes asked");
}

fn coverage_by_pattern<'l>(coverage: &regex::Regex, log: &'l str) -> Vec<(&'l str, &'l str)> {
    log.match_indices('<')
        .filter(|&(at, _)| at == 0 || log.as_bytes()[at - 1] == b'\n')
        .filter_map(|(at, _)| {
            let found = coverage.captures(&log[at + 1..])?;
            Some((found.get(1)?.as_str(), found.get(3)?.as_str()))
        })
        .collect()
}

#[test]
fn the_coverage_matcher_reads_each_edit_of_a_coverage_log_as_its_pattern_does() {
    let coverage = pattern(r"\A({word}+) line[^>]+>: ({digit}+):({digit}+)\r?(?m:$)");
    let case = covering(&["A", "B", "C", "Next"]);
    let zero = Integer::from(0u64);
    let edits: Vec<&str> = EDITS.into_iter().chain(["\n"]).collect();
    let mut matched = 0;
    for base in [
        "<A line 3, col 1 to line 3, col 9 of module M>: 0:1\n<B line 3\n<C line 4, col 1 to\n line 5>: 2:0\r\n<A line>: 1:5\n<Next line 9",
        "<A line 1\n<B line 2\n<C line>: 3:4\r\n<Next line 7>: 0:0\n",
    ] {
        for log in edited_with(base, &edits) {
            let expected = coverage_by_pattern(&coverage, &log);
            let (_, found) = coverage_read(&log);
            assert_eq!(found, expected, "{log:?}");
            matched += expected.len();
            let missing: Vec<&str> = case
                .coverage
                .iter()
                .map(String::as_str)
                .filter(|action| {
                    let last = expected.iter().rev().find(|(name, _)| name == action);
                    let states = last.map_or("0", |&(_, states)| states);
                    crate::python::decimal(states).expect("a short count converts") == zero
                })
                .collect();
            assert_eq!(
                uncovered(&case, &log).expect("the counts convert"),
                missing,
                "{log:?}"
            );
        }
    }
    assert!(matched > 10_000, "{matched}");
}

#[test]
fn a_coverage_line_needs_both_counts_a_nonempty_text_behind_line_and_its_closer() {
    let place = "line 3, col 1 to line 3, col 9 of module M";
    let case = covering(&["A", "B"]);
    let read = |log: &str| uncovered(&case, log).expect("the counts convert");
    assert_eq!(
        read(&format!("<A {place}>: 0:1\n<B line 3, col 1 to")),
        ["B"]
    );
    assert_eq!(read("<A line 3\n<B line>: 0:2\n"), ["B"]);
    assert_eq!(read(&format!("<A {place}>: :1\n<B {place}>: 0:2\n")), ["A"]);
    assert!(read("<A line3>: 0:1\n<B line4>: 0:1\n").is_empty());
}

#[test]
fn listed_asks_for_the_same_bytes_whatever_the_count_of_ignored_headers_in_the_report() {
    let place = "line 3, col 1 to line 3, col 9 of module M";
    let number = |value: u64| Integer::from(value);
    let at = Location {
        module: "M".to_owned(),
        first: (number(3), number(1)),
        last: (number(3), number(9)),
    };
    let kept = [
        Section {
            name: "Next".to_owned(),
            ran: true,
            spans: vec![(0, at, number(5))],
        },
        Section {
            name: "Last (3 1 3 9)".to_owned(),
            ran: false,
            spans: Vec::new(),
        },
    ];
    let ignored = format!(
        "<Init {place}>: 1:1\n  {place}: 4\n<Seen {place} (3 1 3 9)>: 6\n  |{place}: 8:9\n<Bare {place}>\n"
    );
    let asked = |headers: usize| {
        let log = format!(
            "The coverage statistics at 1\n<Next {place}>: 2:5\n  {place}: 5\n{}<Last {place} (3 1 3 9)>: 0:0\nEnd of statistics.\n",
            ignored.repeat(headers)
        );
        let (found, bytes) = crate::heap::asked(|| listed(&log));
        assert_eq!(found.expect("the report reads"), kept, "{headers}");
        bytes
    };
    let _ = asked(1);
    let (few, many) = (asked(16), asked(20_000));
    assert_eq!(
        few, many,
        "bytes asked for 48 and for 60,000 ignored headers"
    );
    assert!(many < 4_096, "{many} bytes asked");
    let first =
        format!("The coverage statistics at 1\n{ignored}<Next {place}>: 2:5\nEnd of statistics.\n");
    let sections = listed(&first).expect("a span under an ignored first header is skipped");
    assert_eq!(sections.len(), 1);
    assert_eq!(
        (sections[0].name.as_str(), sections[0].spans.len()),
        ("Next", 0)
    );
}

#[test]
fn a_count_past_the_digit_limit_is_refused_from_its_length_with_no_copy_of_it() {
    for digits in [
        "1".repeat(4_301),
        "1".repeat(1 << 20),
        "\u{663}".repeat(4_301),
        "\u{663}".repeat(1 << 18),
    ] {
        let expected = crate::python::decimal(&digits).map_err(|sentence| sentence.to_string());
        let (found, bytes) =
            crate::heap::asked(|| super::count(&digits).map_err(|error| error.to_string()));
        assert_eq!(found, expected, "{} bytes of digits", digits.len());
        assert!(found.is_err());
        assert!(
            bytes < 1_024,
            "{bytes} bytes asked for {} bytes of digits",
            digits.len()
        );
    }
    let most = "\u{663}".repeat(4_300);
    let found = super::count(&most).expect("4,300 digits convert");
    assert_eq!(Ok(found), crate::python::decimal(&most));
    for text in [
        format!("{}x", "1".repeat(5_000)),
        format!("{}_1", "1".repeat(5_000)),
        format!("{}\u{b2}", "\u{663}".repeat(5_000)),
    ] {
        let expected = crate::python::decimal(&text).map_err(|sentence| sentence.to_string());
        let found = super::count(&text).map_err(|error| error.to_string());
        assert_eq!(found, expected, "{}", &text[text.len() - 8..]);
    }
    let case = covering(&["Next"]);
    let long = "1".repeat(1 << 20);
    let last = format!("<Next line 3>: 1:{long}\n");
    let (found, bytes) = crate::heap::asked(|| uncovered(&case, &last));
    assert_eq!(
        found
            .expect_err("the last count is past the limit")
            .to_string(),
        "a string of 1048576 digits passes the limit of 4300 for integer conversion"
    );
    assert!(bytes < 4_096, "{bytes} bytes asked");
    let superseded = format!("{last}<Next line 3>: 1:5\n<Other line 3>: 1:{long}\n");
    assert!(
        uncovered(&case, &superseded)
            .expect("a count that no answer reads stays unconverted")
            .is_empty()
    );
}

#[test]
fn listed_refuses_a_row_s_count_ahead_of_any_copy_of_its_name_or_module() {
    let place = "line 3, col 1 to line 3, col 9 of module M";
    let past = |digits: usize| "1".repeat(digits);
    let refusal = |digits: usize| {
        format!("a string of {digits} digits passes the limit of 4300 for integer conversion")
    };
    let asked = |rows: &str, digits: usize| {
        let log = format!("The coverage statistics at 1\n{rows}End of statistics.\n");
        let (found, bytes) = crate::heap::asked(|| listed(&log));
        assert_eq!(
            found.expect_err("a count past the limit").to_string(),
            refusal(digits)
        );
        bytes
    };
    let header = |operator: &str| format!("<{operator} {place} (3 1 3 9)>: 1:{}\n", past(4_301));
    let span = |module: &str| {
        format!(
            "<Next {place}>: 1:1\n  line 3, col 1 to line 3, col 9 of module {module}: {}\n",
            past(4_301)
        )
    };
    let wide = "A".repeat(1 << 20);
    let rows: [&dyn Fn(&str) -> String; 2] = [&header, &span];
    for row in rows {
        let (narrow, long) = (asked(&row("A"), 4_301), asked(&row(&wide), 4_301));
        assert_eq!(narrow, long, "bytes asked for a name of 1 and of 1,048,576");
        assert!(long < 1_024, "{long} bytes asked");
    }
    for first in 0..5 {
        let run = |at: usize| past(if at < first { 1 } else { 4_301 + at });
        let coordinates = format!(
            "<Next {place}>: 1:1\n  line {}, col {} to line {}, col {} of module {wide}: {}\n",
            run(0),
            run(1),
            run(2),
            run(3),
            run(4)
        );
        let bytes = asked(&coordinates, 4_301 + first);
        assert!(bytes < 1_024, "{bytes} bytes asked");
    }
}

/// An action name that counts each comparison a reader makes with it.
struct Compared<'a>(&'a str, &'a std::cell::Cell<usize>);

impl AsRef<str> for Compared<'_> {
    fn as_ref(&self) -> &str {
        self.1.set(self.1.get() + 1);
        self.0
    }
}

#[test]
fn the_readers_that_answer_a_flag_keep_no_action_of_the_trace() {
    let place = "line 1, col 1 to line 1, col 2 of module M";
    let summary = "10 states generated, 7 distinct states found, 0 states left on queue.";
    let opening = "The coverage statistics at 1\n";
    let trace = |steps: &str, behind: &str| {
        format!(
            "{}\nState 1: <Initial predicate>\n{steps}{behind}",
            super::TRACE_HEADINGS[0]
        )
    };
    let long = "A".repeat(1 << 20);
    let step = format!("State 2: <{long} {place}>\n");
    let compared = std::cell::Cell::new(0);
    let actions = [Compared(&long, &compared)];
    let stray = trace(&step, &format!("{summary}\nState 3: x\n"));
    assert!(
        !ends_with(&stray, &actions),
        "a state header behind the block"
    );
    assert_eq!(
        compared.get(),
        0,
        "no action is compared where a line behind the block refuses the log"
    );
    assert_eq!(
        super::state_words(opening).count(),
        0,
        "a window with a byte bound searches no line behind its block"
    );
    let clean = trace(&step, opening);
    let (found, bytes) = crate::heap::asked(|| ends_with(&clean, &actions));
    assert!(found && compared.get() > 0);
    assert!(bytes < 1_024, "{bytes} bytes asked");
    let (found, bytes) = crate::heap::asked(|| takes_step(&stray, &actions));
    assert!(found, "takes_step reads the block alone");
    assert!(bytes < 1_024, "{bytes} bytes asked");
    let many: String = (2..20_002)
        .map(|number| format!("State {number}: <Step {place}>\n"))
        .collect();
    let log = trace(&many, opening);
    for reader in [takes_step::<&str>, ends_with::<&str>] {
        let (found, bytes) = crate::heap::asked(|| reader(&log, &["Step"]));
        assert!(found);
        assert!(bytes < 1_024, "{bytes} bytes asked for 20,000 steps");
    }
    let broken = trace(&format!("{many}State 7: <Step {place}>\n"), "");
    assert!(!takes_step(&broken, &["Step"]) && !ends_with(&broken, &["Step"]));
    assert!(steps(&broken).is_empty());
    assert_eq!(steps(&log).len(), 20_000);
    let wide = format!(
        "State 2: <A(\"s\", {}) {place}>\n",
        "\u{10000}".repeat(65_000)
    );
    let walked = trace(&wide, opening);
    let (found, bytes) = crate::heap::asked(|| ends_with(&walked, &["A"]));
    assert!(found, "a quoted step of {} bytes", wide.len());
    assert!(bytes > FRESH, "{bytes} bytes asked by the walk of the step");
    let refused = trace(&wide, &format!("{opening}State 3: x\n"));
    let (found, bytes) = crate::heap::asked(|| ends_with(&refused, &["A"]));
    assert!(!found, "a state header behind the block");
    assert!(
        bytes < FRESH,
        "{bytes} bytes asked ahead of the walk of the step"
    );
}

#[test]
fn the_flag_readers_ask_for_the_same_bytes_whatever_the_count_of_quoted_steps() {
    let place = "line 1, col 1 to line 1, col 2 of module M";
    let asked = |steps: usize| {
        let lines: String = (2..steps + 2)
            .map(|number| format!("State {number}: <Step(\"a)\\\"\", (\"b\")) {place}>\n"))
            .collect();
        let log = format!(
            "{}\nState 1: <Initial predicate>\n{lines}The coverage statistics at 1\n",
            super::TRACE_HEADINGS[0]
        );
        [takes_step::<&str>, ends_with::<&str>].map(|reader| {
            let (found, bytes) = crate::heap::asked(|| reader(&log, &["Step"]));
            assert!(found, "{steps} quoted steps");
            bytes
        })
    };
    let (few, many) = (asked(16), asked(20_000));
    assert_eq!(few, many, "bytes asked for 16 and for 20,000 quoted steps");
    assert!(many.iter().all(|&bytes| bytes < 1_024), "{many:?}");
}

/// `FRESH` is the byte allowance for one fresh search cache each of `STATE` and `BACK_TO_STATE`. A
/// thread builds a fresh cache where another thread holds the pooled one.
const FRESH: usize = 128 << 10;

#[test]
fn ends_with_asks_for_the_same_bytes_whatever_the_count_of_lines_behind_the_block() {
    let place = "line 1, col 1 to line 1, col 2 of module M";
    let asked = |line: &str, lines: usize| {
        let log = format!(
            "{}\nState 1: <Initial predicate>\nState 2: <A {place}>\nThe coverage statistics at 1\n{}",
            super::TRACE_HEADINGS[0],
            line.repeat(lines)
        );
        let (found, bytes) = crate::heap::asked(|| ends_with(&log, &["A"]));
        assert!(found, "{lines} lines of {line:?}");
        bytes
    };
    for report in [
        format!("<NextState {place}>: 1:1\n"),
        "  |line 1, col 1 to line 1, col 2 of module Estates: 3\n".to_owned(),
    ] {
        let (few, many) = (asked(&report, 16), asked(&report, 20_000));
        assert_eq!(few, many, "bytes asked for 16 and for 20,000 of {report:?}");
        assert!(many < 1_024, "{many} bytes asked");
    }
    let words = "7 states, a restated bus\n";
    let _ = asked(words, 1);
    let (few, many) = (asked(words, 16), asked(words, 20_000));
    assert!(many <= few + 8 * FRESH, "{many} > {few} + {}", 8 * FRESH);
}

#[test]
fn an_offset_on_a_line_s_terminator_or_end_yields_no_line_again() {
    let text = "a\r\nb";
    let lines: Vec<(usize, &str)> = super::lines_at(text, 0..=text.len()).collect();
    assert_eq!(lines, [(0, "a"), (3, "b")]);
    let lines: Vec<(usize, &str)> =
        super::lines_at("a\n\nb\n", [1, 2, 3, 4, 5].into_iter()).collect();
    assert_eq!(lines, [(0, "a"), (2, ""), (3, "b"), (5, "")]);
}

#[test]
fn a_trace_heading_counts_only_as_a_whole_line() {
    let [first, second] = super::TRACE_HEADINGS;
    let states =
        "State 1: <Initial predicate>\nState 2: <A line 1, col 1 to line 1, col 2 of module M>\n";
    for heading in [first, second] {
        let valid = format!("{heading}\n{states}");
        assert_eq!(steps(&valid), ["A"]);
        assert!(steps(&format!("note {valid}")).is_empty());
        assert_eq!(steps(&format!("{valid}note {heading}\n")), ["A"]);
        assert!(ends_with(&format!("{valid}note {heading}\n"), &["A"]));
        assert!(takes_step(&format!("note {heading}\n{valid}"), &["A"]));
        assert_eq!(steps(&format!("{heading} x\n{valid}")), ["A"]);
        assert_eq!(steps(&format!("{valid}{heading} x\n")), ["A"]);
        assert!(steps(&format!("{valid}{heading}\n")).is_empty());
    }
    assert!(steps(&format!("{first}\n{second}\n{states}")).is_empty());
    assert!(steps(&format!("{second}\n{first}\n{states}")).is_empty());
}

#[test]
fn a_heading_a_closing_line_and_a_quoted_line_lose_one_carriage_return_alone() {
    let states =
        "State 1: <Initial predicate>\nState 2: <A line 1, col 1 to line 1, col 2 of module M>\n";
    let read = |log: &str| (steps(log), takes_step(log, &["A"]), ends_with(log, &["A"]));
    let whole = (vec!["A".to_owned()], true, true);
    let none = (Vec::new(), false, false);
    for heading in super::TRACE_HEADINGS {
        assert_eq!(read(&format!("{heading}\r\n{states}")), whole, "{heading}");
        assert_eq!(read(&format!("{heading}\r\r\n{states}")), none, "{heading}");
    }
    let section = "<A line 1, col 1 to line 1, col 2 of module M>: 1:1\n";
    let report = |close: &str| format!("The coverage statistics at 1\n{section}{close}\n");
    let sections = listed(&report("End of statistics.\r")).expect("one carriage return");
    assert_eq!(sections.len(), 1);
    assert_eq!(
        listed(&report("End of statistics.\r\r"))
            .expect_err("two carriage returns")
            .to_string(),
        "tlc.log has no complete coverage report"
    );
    let quoted = format!("/\\ x = \"{}\"", "a".repeat(super::QUOTED_LINE_LIMIT - 9));
    assert_eq!(quoted.chars().count(), super::QUOTED_LINE_LIMIT);
    let trace = |end: &str| format!("{}\n{states}{quoted}{end}\n", super::TRACE_HEADINGS[0]);
    assert_eq!(read(&trace("")), whole);
    assert_eq!(read(&trace("\r")), whole);
    assert_eq!(read(&trace("\r\r")), none);
}

#[test]
fn occurrences_gives_each_start_of_a_text_that_overlaps_itself() {
    let found = |log: &str, text: &str| super::occurrences(log, text).collect::<Vec<_>>();
    assert_eq!(found("aaa", "aa"), [0, 1]);
    assert_eq!(found("abababa", "aba"), [0, 2, 4]);
    assert_eq!(found("\u{e9}\u{e9}\u{e9}", "\u{e9}\u{e9}"), [0, 2]);
    assert!(found("a", "aa").is_empty() && found("", "aa").is_empty());
    let dense = format!("{}b", "a".repeat(64));
    for text in ["a", "aa", "aaab", "ab", "b", "ba"] {
        let expected: Vec<usize> = dense
            .as_bytes()
            .windows(text.len())
            .enumerate()
            .filter_map(|(at, window)| (window == text.as_bytes()).then_some(at))
            .collect();
        assert_eq!(found(&dense, text), expected, "{text}");
    }
}

#[test]
fn a_closing_line_closes_the_report_opened_since_the_closing_line_before_it() {
    let section = "<A line 1, col 1 to line 1, col 2 of module M>: 1:1\n";
    let report = format!("The coverage statistics at 1\n{section}End of statistics.\n");
    for log in [
        format!("{report}x\nEnd of statistics.\n"),
        format!("{report}End of statistics (x)\n"),
        format!("End of statistics.\n{report}"),
    ] {
        let sections = listed(&log).expect("the one report stays complete");
        assert_eq!(sections.len(), 1, "{log:?}");
        assert_eq!(
            (sections[0].name.as_str(), sections[0].ran),
            ("A", true),
            "{log:?}"
        );
    }
    let near =
        format!("The coverage statistics at 1\n{section}End of statistics\nEnd of statistics.\n");
    let refusal = listed(&near).expect_err("the near closing line stands inside the report");
    assert_eq!(
        refusal.to_string(),
        "tlc.log's coverage report holds a line that is neither a header nor a span line: 'End of statistics'"
    );
}

#[test]
fn a_queue_line_that_is_no_summary_leaves_the_block_open_up_to_the_summary() {
    let summary = "10 states generated, 7 distinct states found, 0 states left on queue.";
    let step = "State 2: <A line 1, col 1 to line 1, col 2 of module M>";
    let log = format!(
        "{}\nState 1: <Initial predicate>\nx queue.\n{step}\n{summary}\nState 3: <B>\n",
        super::TRACE_HEADINGS[0]
    );
    assert_eq!(steps(&log), ["A"]);
    assert!(takes_step(&log, &["A"]));
    assert!(
        !ends_with(&log, &["A"]),
        "a state header behind the summary"
    );
    let log = log.replace("State 3: <B>\n", "");
    assert_eq!(steps(&log), ["A"]);
    assert!(ends_with(&log, &["A"]));
}

#[test]
fn the_outcomes_of_alternating_heads_keep_the_log_s_order() {
    let [completed, error] = super::TERMINAL_HEADS;
    let lines: Vec<String> = (0..2_000)
        .map(|at| match at % 3 {
            0 => format!("{error}{at}"),
            1 => format!("{completed} {at}"),
            _ => format!("x {error}{at} {completed}"),
        })
        .collect();
    let expected: Vec<&String> = lines.iter().filter(|line| !line.starts_with('x')).collect();
    assert_eq!(
        outcomes(&lines.join("\n")).iter().collect::<Vec<_>>(),
        expected
    );
    let tail = format!("{completed}\n{error}a\n{error}b\n{error}a\n");
    assert_eq!(
        outcomes(&tail),
        [completed, "Error: a", "Error: b", "Error: a"]
    );
    let head = format!("{error}a\n{completed} 1\n{completed} 2\n");
    assert_eq!(
        outcomes(&head),
        [
            "Error: a",
            "Model checking completed. 1",
            "Model checking completed. 2"
        ]
    );
}
