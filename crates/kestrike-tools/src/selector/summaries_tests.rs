//! These tests check `parse_summaries` and `target_of` against the rows of `summaries_recorded.json`,
//! whose first member names the commit, the interpreter's release and the machine. Each row of
//! `parse_summaries` holds a run's text and the script's result: the targets with their summaries, a
//! refusal's code and reason, or the class of the exception raised. Each row of `target_of` holds a line
//! and the target the script returned. `STATED` names the rows where the library's result is its own.

use std::sync::LazyLock;

use super::{EXECUTION_MISMATCH, Error, Summary, executable_of, parse_summaries, target_of};
use crate::json::{self, Integer, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("summaries_recorded.json"))
        .expect("the recorded document is JSON")
});

const HEADER: &str =
    "     Running unittests src/lib.rs (target/debug/deps/kestrike-b42c7cc1393e6040)";

/// `STATED` lists the rows whose library result differs from the script's by a stated difference.
const STATED: [&str; 16] = [
    "ignored of 4301 digits",
    "filtered of 4301 digits",
    "passed of 4301 digits that open with zeros",
    "4301 digits, then a marker",
    "ignored sums past 4300 digits",
    "filtered sums past 4300 digits",
    "failed and filtered sum past 4300 digits",
    "later digit",
    "surrogate in a name",
    "surrogate in a header",
    "surrogate in a marker",
    "passed of 4301 digits",
    "failed of 4301 digits",
    "sum past 4300 digits",
    "sum past 4300 digits, then 4301 digits",
    "two sums past 4300 digits under two targets",
];

type Parsed = Result<Vec<(String, Summary)>, Error>;

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object
        .get(key)
        .unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn text_of(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text
}

fn rows(name: &str) -> &'static [Value] {
    let Value::Array(rows) = at(&RECORDED, name) else {
        panic!("the recorded document holds the rows {name}");
    };
    rows
}

fn row(name: &str) -> &'static Value {
    rows("parse_summaries")
        .iter()
        .find(|row| *text_of(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the recorded document holds the row {name}"))
}

fn text(name: &str) -> &'static Text {
    text_of(at(row(name), "text"))
}

fn script(name: &str) -> &'static Value {
    at(row(name), "script")
}

fn parse_row(name: &str) -> Parsed {
    parse_summaries(text(name))
}

fn parse_str(text: &str) -> Parsed {
    parse_summaries(&Text::from(text))
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn names(names: &[String]) -> Value {
    Value::Array(names.iter().map(|name| string(name)).collect())
}

/// `written` gives the library's result in the form the recorder writes the script's.
fn written(result: &Parsed) -> Value {
    let mut out = Object::new();
    match result {
        Ok(targets) => out.insert(
            "targets",
            Value::Array(
                targets
                    .iter()
                    .map(|(target, summary)| {
                        Value::Array(vec![string(target), summary_value(summary)])
                    })
                    .collect(),
            ),
        ),
        Err(Error::Refused(refusal)) => {
            let mut refused = Object::new();
            let code =
                u64::try_from(refusal.code()).expect("a refusal's code is no negative number");
            refused.insert("code", Value::Integer(Integer::from(code)));
            refused.insert("reason", Value::String(refusal.reason().clone()));
            out.insert("refused", Value::Object(refused));
        }
        Err(Error::Fault(sentence)) => out.insert("fault", Value::String(sentence.clone())),
    }
    Value::Object(out)
}

fn summary_value(summary: &Summary) -> Value {
    let mut out = Object::new();
    out.insert("lines", Value::Integer(Integer::from(summary.lines())));
    for (key, count) in [
        ("passed", summary.passed()),
        ("failed", summary.failed()),
        ("ignored", summary.ignored()),
        ("filtered", summary.filtered()),
    ] {
        out.insert(key, Value::Integer(count.clone()));
    }
    out.insert("ok", names(summary.ok()));
    out.insert("FAILED", names(summary.failed_names()));
    out.insert("ignored_names", names(summary.ignored_names()));
    Value::Object(out)
}

fn summary_of<'a>(parsed: &'a Parsed, target: &str) -> &'a Summary {
    let Ok(targets) = parsed else {
        panic!("the text parses: {parsed:?}");
    };
    targets
        .iter()
        .find(|(name, _)| name == target)
        .map(|(_, summary)| summary)
        .unwrap_or_else(|| panic!("{target} in {targets:?}"))
}

fn script_summary(name: &str, target: &Text) -> &'static Value {
    let Value::Array(targets) = at(script(name), "targets") else {
        panic!("the script returns targets for {name}");
    };
    targets
        .iter()
        .find_map(|pair| match pair {
            Value::Array(pair) if text_of(&pair[0]) == target => Some(&pair[1]),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{target:?} among the script's targets for {name}"))
}

fn refusal_of(parsed: &Parsed) -> &Text {
    let Err(Error::Refused(refusal)) = parsed else {
        panic!("a refusal, not {parsed:?}");
    };
    assert_eq!(refusal.code(), EXECUTION_MISMATCH);
    refusal.reason()
}

/// Each recorded case's target and name, in the order of the targets and then of `ok`, `FAILED` and
/// `ignored`.
fn recorded_cases(parsed: &Parsed) -> Vec<String> {
    let Ok(targets) = parsed else {
        panic!("the text parses: {parsed:?}");
    };
    let mut cases = Vec::new();
    for (target, summary) in targets {
        for name in [
            summary.ok(),
            summary.failed_names(),
            summary.ignored_names(),
        ]
        .concat()
        {
            cases.push(format!("{target} {name}"));
        }
    }
    cases
}

fn count(value: u64) -> Integer {
    Integer::from(value)
}

fn counts(summary: &Summary) -> [&Integer; 4] {
    [
        summary.passed(),
        summary.failed(),
        summary.ignored(),
        summary.filtered(),
    ]
}

/// `one_line_apart` asserts that the texts of the rows `name` and `other` hold the same count of lines and
/// differ in one line, and returns that line of `name`.
fn one_line_apart(name: &str, other: &str) -> Text {
    let (lines, other_lines) = (text(name).splitlines(), text(other).splitlines());
    assert_eq!(lines.len(), other_lines.len(), "{name} against {other}");
    let mut differing = lines
        .into_iter()
        .zip(other_lines)
        .filter(|(line, other_line)| line != other_line)
        .map(|(line, _)| line);
    let line = differing
        .next()
        .unwrap_or_else(|| panic!("{name} against {other}: no line differs"));
    assert!(
        differing.next().is_none(),
        "{name} against {other}: two lines differ"
    );
    line
}

const MARKER: &str = "cancel or timeout marker: ";
const MALFORMED: &str = "malformed summary in kestrike: ";
const DISAGREES: &str = "summary status disagrees with its failed count in kestrike: ";
const SURROGATE: &str = "lone surrogate in ";

#[test]
fn each_recorded_text_gives_the_scripts_result() {
    let mut compared = 0;
    for row in rows("parse_summaries") {
        let name = text_of(at(row, "name"));
        if STATED.iter().any(|stated| *name == *stated) {
            continue;
        }
        let found = written(&parse_summaries(text_of(at(row, "text"))));
        assert_eq!(found, *at(row, "script"), "the row {name}");
        compared += 1;
    }
    assert_eq!(compared + STATED.len(), rows("parse_summaries").len());
    assert!(compared > 60, "{compared} rows compared");
}

#[test]
fn each_recorded_line_gives_the_scripts_target() {
    for row in rows("target_of") {
        let line = text_of(at(row, "line"))
            .to_str()
            .expect("a line of scalar values");
        let expected = match at(row, "script") {
            Value::Null => None,
            value => Some(text_of(value).clone()),
        };
        assert_eq!(
            target_of(line).map(Text::from),
            expected,
            "the line {line:?}"
        );
    }
    assert_eq!(rows("target_of").len(), 35);
}

/// Each refused row and its twin hold the same count of lines and differ in one line, which the reason
/// quotes, and the twin parses.
#[test]
fn each_refusal_fires_alone_beside_a_twin_that_parses() {
    for (refused, twin, reason) in [
        ("canceled", "canceled, twin", MARKER),
        ("timed out", "timed out, twin", MARKER),
        ("sigkill", "sigsegv", MARKER),
        ("sigterm", "sigsegv", MARKER),
        ("killed", "killed by", MARKER),
        ("killed between blanks", "killed by", MARKER),
        (
            "verdict with a marker",
            "verdict with a marker, twin",
            MARKER,
        ),
        ("killed", "killed case", MARKER),
        ("terminated", "terminated by", MARKER),
        ("unfinished summary", "one case", MALFORMED),
        ("seconds without digits", "one case", MALFORMED),
        ("superscript count", "one case", MALFORMED),
        (
            "failed with none failed",
            "failed with one failed beside an ok case",
            DISAGREES,
        ),
        (
            "failed with 00 failed",
            "failed with one failed beside an ok case",
            DISAGREES,
        ),
        ("ok with one failed", "ok with none failed", DISAGREES),
        (
            "sigkill in arabic-indic digits",
            "sigsegv in arabic-indic digits",
            MARKER,
        ),
        ("marker in an outcome", "marker in an outcome, twin", MARKER),
        ("marker in a start", "marker in a start, twin", MARKER),
        (
            "surrogate in a name",
            "surrogate in a name, twin",
            SURROGATE,
        ),
        (
            "surrogate in a header",
            "surrogate in a header, twin",
            SURROGATE,
        ),
    ] {
        let line = one_line_apart(refused, twin);
        let found = parse_row(refused);
        let sentence = refusal_of(&found);
        assert!(
            sentence.starts_with(&Text::from(reason)),
            "{refused}: {sentence:?}"
        );
        assert!(
            sentence.ends_with(&Text::from(line.strip().repr())),
            "{refused}: {sentence:?}"
        );
        assert!(parse_row(twin).is_ok(), "{twin}: {:?}", parse_row(twin));
    }
}

#[test]
fn the_first_of_two_refusing_lines_decides() {
    for (name, reason) in [
        ("malformed then marker", MALFORMED),
        ("marker then malformed", MARKER),
        ("disagreeing then malformed", DISAGREES),
        ("surrogate behind a marker", MARKER),
        ("sum past 4300 digits, then a marker", MARKER),
    ] {
        let found = parse_row(name);
        let sentence = refusal_of(&found);
        assert!(
            sentence.starts_with(&Text::from(reason)),
            "{name}: {sentence:?}"
        );
    }
}

/// The script returns targets for a name or a header that holds a lone surrogate and refuses a marker
/// that holds one with the marker's sentence; the library refuses each with its own sentence.
#[test]
fn a_line_that_holds_a_lone_surrogate_is_refused_with_the_library_s_sentence() {
    for (name, reason) in [
        (
            "surrogate in a name",
            r"lone surrogate in kestrike: 'test \ud800 ... ok'",
        ),
        (
            "surrogate in a header",
            r"lone surrogate in <listing>: 'Running unittests src/lib.rs (target/debug/deps/\ud800-01)'",
        ),
        (
            "surrogate in a marker",
            r"lone surrogate in kestrike: '##[error]\ud800 was canceled'",
        ),
    ] {
        assert_eq!(*refusal_of(&parse_row(name)), reason, "the row {name}");
    }
    let surrogate = Text::from_code_points([0xd800]).expect("U+D800 is a code point");
    assert_eq!(
        *at(
            script_summary("surrogate in a name", &Text::from("kestrike")),
            "ok"
        ),
        Value::Array(vec![Value::String(surrogate.clone())])
    );
    script_summary("surrogate in a header", &surrogate);
    let marker = at(at(script("surrogate in a marker"), "refused"), "reason");
    assert_eq!(
        *text_of(marker),
        r"cancel or timeout marker: '##[error]\ud800 was canceled'"
    );
    assert_eq!(
        *refusal_of(&parse_row("surrogate in a marker, twin")),
        "cancel or timeout marker: '##[error]b was canceled'"
    );
}

/// U+16AC3 is a digit since Unicode 14.0 and no digit to the class of Unicode 13.0, so its summary is
/// malformed; the script's sentence writes it as an escape and the library's as itself.
#[test]
fn a_digit_assigned_after_unicode_13_0_is_no_digit_and_the_sentence_writes_it_as_it_is() {
    let line = "test result: ok. \u{16ac3} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s";
    assert_eq!(
        *refusal_of(&parse_row("later digit")),
        format!("{MALFORMED}'{line}'").as_str()
    );
    let escaped = line.replace('\u{16ac3}', r"\U00016ac3");
    assert_eq!(
        *text_of(at(at(script("later digit"), "refused"), "reason")),
        format!("{MALFORMED}'{escaped}'").as_str()
    );
}

#[test]
fn a_count_of_4300_digits_is_read_and_one_of_4301_is_a_fault_where_the_script_raises() {
    let nines = Integer::from_digits(false, &"9".repeat(4300)).expect("4300 digits");
    let passed = parse_row("passed of 4300 digits");
    assert_eq!(*summary_of(&passed, "kestrike").passed(), nines);
    let failed = parse_row("failed of 4300 digits");
    assert_eq!(*summary_of(&failed, "kestrike").failed(), nines);
    for (name, key) in [
        ("passed of 4301 digits", "passed"),
        ("failed of 4301 digits", "failed"),
        ("sum past 4300 digits, then 4301 digits", "failed"),
        ("ignored of 4301 digits", "ignored"),
        ("filtered of 4301 digits", "filtered"),
        ("passed of 4301 digits that open with zeros", "passed"),
        ("4301 digits, then a marker", "passed"),
    ] {
        assert_eq!(*text_of(at(script(name), "raised")), "ValueError");
        let sentence = format!(
            "the {key} count in kestrike reads as no integer: a string of 4301 digits passes the limit of 4300 for integer conversion"
        );
        assert_eq!(
            parse_row(name),
            Err(Error::Fault(Text::from(sentence))),
            "{name}"
        );
    }
    let measured = parse_row("measured of 4301 digits");
    assert_eq!(*summary_of(&measured, "kestrike").passed(), count(1));
}

#[test]
fn a_sum_past_4300_digits_is_a_fault_where_the_script_holds_it() {
    let passed = at(
        script_summary("sum past 4300 digits", &Text::from("kestrike")),
        "passed",
    );
    let sum = format!("1{}8", "9".repeat(4299));
    assert_eq!(*text_of(at(passed, "text")), sum.as_str());
    assert_eq!(*at(passed, "digits"), Value::Integer(count(4301)));
    assert_eq!(
        parse_row("sum past 4300 digits"),
        Err(Error::Fault(Text::from(
            "the passed count in kestrike sums past 4300 digits"
        )))
    );
    for (name, keys) in [
        ("ignored sums past 4300 digits", &["ignored"][..]),
        ("filtered sums past 4300 digits", &["filtered"]),
        (
            "failed and filtered sum past 4300 digits",
            &["failed", "filtered"],
        ),
    ] {
        for key in keys {
            let held = at(script_summary(name, &Text::from("kestrike")), key);
            assert_eq!(*text_of(at(held, "text")), sum.as_str(), "{name}");
            assert_eq!(*at(held, "digits"), Value::Integer(count(4301)), "{name}");
        }
        let sentence = format!("the {} count in kestrike sums past 4300 digits", keys[0]);
        assert_eq!(
            parse_row(name),
            Err(Error::Fault(Text::from(sentence))),
            "{name}"
        );
    }
    let two = "two sums past 4300 digits under two targets";
    script_summary(two, &Text::from("tools"));
    let found = parse_row(two);
    assert_eq!(
        found,
        Err(Error::Fault(Text::from(
            "the passed count in kestrike sums past 4300 digits"
        )))
    );
    let Err(fault) = found else {
        panic!("{two} faults");
    };
    assert_eq!(
        fault.to_string(),
        "the passed count in kestrike sums past 4300 digits"
    );
}

const CUT: &str = " (cut behind 8192 characters, ";

fn sentence_of(parsed: &Parsed) -> String {
    match parsed {
        Err(Error::Refused(refusal)) => refusal.reason().to_string(),
        Err(Error::Fault(sentence)) => sentence.to_string(),
        Ok(_) => panic!("the run is refused"),
    }
}

#[test]
fn a_sentence_quotes_8192_characters_of_a_line_and_counts_the_rest() {
    let marker = |filler: usize| format!("##[error]{} was canceled", "\u{e9}".repeat(filler));
    assert_eq!(
        sentence_of(&parse_str(&marker(8170))),
        format!("{MARKER}'{}'", marker(8170))
    );
    assert_eq!(
        sentence_of(&parse_str(&marker(9000))),
        format!("{MARKER}'##[error]{}'{CUT}830 more)", "\u{e9}".repeat(8183))
    );

    let torn = format!("test result: {}", "x".repeat(12000));
    assert_eq!(
        sentence_of(&parse_str(&format!("{HEADER}\n{torn}\n"))),
        format!(
            "{MALFORMED}'test result: {}'{CUT}3821 more)",
            "x".repeat(8179)
        )
    );

    let finished = format!(
        "test result: FAILED. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
         finished in {}s",
        "0".repeat(9000)
    );
    let shown: String = finished.chars().take(8192).collect();
    assert_eq!(
        sentence_of(&parse_str(&format!("{HEADER}\n{finished}\n"))),
        format!("{DISAGREES}'{shown}'{CUT}{} more)", finished.len() - 8192)
    );

    let mut lone = Text::from("test ");
    lone.push_code_point(0xd800)
        .expect("U+D800 is a code point");
    lone.push_str(&"x".repeat(9000));
    assert_eq!(
        sentence_of(&parse_summaries(&lone)),
        format!(
            "{SURROGATE}<listing>: 'test \\ud800{}'{CUT}814 more)",
            "x".repeat(8186)
        )
    );
}

#[test]
fn a_sentence_names_8192_characters_of_a_target_and_counts_the_rest() {
    let header =
        |target: &str| format!("     Running unittests src/lib.rs (target/debug/deps/{target}-01)");
    let long = "k".repeat(9000);
    let named = format!("{}{CUT}808 more)", "k".repeat(8192));
    let summary = |passed: &str| {
        format!(
            "test result: ok. {passed} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
             finished in 0.1s"
        )
    };
    let torn = "test result: torn";
    assert_eq!(
        sentence_of(&parse_str(&format!("{}\n{torn}\n", header(&long)))),
        format!("malformed summary in {named}: '{torn}'")
    );
    let at_bound = "k".repeat(8192);
    assert_eq!(
        sentence_of(&parse_str(&format!("{}\n{torn}\n", header(&at_bound)))),
        format!("malformed summary in {at_bound}: '{torn}'")
    );
    let digits = summary(&"9".repeat(4301));
    assert_eq!(
        sentence_of(&parse_str(&format!("{}\n{digits}\n", header(&long)))),
        format!(
            "the passed count in {named} reads as no integer: a string of 4301 digits passes \
             the limit of 4300 for integer conversion"
        )
    );
    let nines = summary(&"9".repeat(4300));
    assert_eq!(
        sentence_of(&parse_str(&format!(
            "{}\n{nines}\n{nines}\n",
            header(&long)
        ))),
        format!("the passed count in {named} sums past 4300 digits")
    );
}

#[test]
fn a_header_names_the_binary_without_a_lower_case_hexadecimal_suffix_or_exe() {
    for (line, target) in [
        (
            "Running unittests src/lib.rs (target/debug/deps/a-0a1b)",
            Some("a"),
        ),
        (
            "Running unittests src/lib.rs (target/debug/deps/a-0A1B)",
            Some("a-0A1B"),
        ),
        (
            "Running src/main.rs (target/debug/deps/tool-0123abcd)",
            Some("tool"),
        ),
        (
            "Running unittests src/lib.rs (target/debug/deps/kestrike-0123.exe)",
            Some("kestrike"),
        ),
        ("Doc-tests kestrike", Some("doc:kestrike")),
        ("Doc-tests a\n", Some("doc:a")),
        ("Doc-tests a\u{1f}", Some("doc:a")),
        ("Doc-tests a\u{1f}b", None),
        ("Doc-tests a b", None),
        ("Running x", None),
    ] {
        assert_eq!(target_of(line).as_deref(), target, "{line:?}");
    }
    let failing = parse_row("prefix that fails its pattern");
    assert!(refusal_of(&failing).starts_with(&Text::from(MARKER)));
}

/// The source ahead of the path holds no blank, so the path starts at the first ` (` behind it, and a
/// source or a directory with a parenthesis in its name moves neither end.
#[test]
fn a_running_line_gives_the_path_behind_its_source_and_no_other_line_gives_one() {
    for (line, path) in [
        (
            "Running unittests src/lib.rs (/one (x)/deps/a-0a1b)",
            Some("/one (x)/deps/a-0a1b"),
        ),
        (
            "Running (case).rs (deps/a-0a1b.exe)",
            Some("deps/a-0a1b.exe"),
        ),
        ("Running t.rs (case).rs (deps/a)", Some("case).rs (deps/a")),
        ("Running tests/other suite.rs (deps/a)", None),
        ("Doc-tests a", None),
    ] {
        assert_eq!(executable_of(line), path, "{line:?}");
    }
}

#[test]
fn a_count_belongs_to_the_target_of_the_last_header_above_it() {
    let two = parse_row("two targets");
    let (first, second) = (summary_of(&two, "kestrike"), summary_of(&two, "tools"));
    assert_eq!(
        (first.ok(), first.passed()),
        (&["a".to_owned()][..], &count(1))
    );
    assert_eq!(second.failed_names(), ["b"]);
    assert_eq!(second.ignored_names(), ["c"]);
    assert_eq!(
        (second.failed(), second.ignored(), second.filtered()),
        (&count(1), &count(1), &count(3))
    );
    assert_eq!(summary_of(&parse_row("no header"), "<listing>").ok(), ["a"]);
    let doc = parse_row("doc target");
    assert_eq!(
        summary_of(&doc, "doc:kestrike").ok(),
        ["src/lib.rs - f (line 3)"]
    );
    assert!(summary_of(&doc, "kestrike").ok().is_empty());
}

/// The row with an outcome under its header is the control arm of the absent entry.
#[test]
fn a_header_with_nothing_under_it_leaves_no_entry() {
    assert_eq!(parse_row("header alone"), Ok(Vec::new()));
    assert_eq!(parse_row("empty"), Ok(Vec::new()));
    let outcome = parse_row("header with an outcome");
    let summary = summary_of(&outcome, "kestrike");
    assert_eq!((summary.lines(), summary.ok()), (0, &["a".to_owned()][..]));
}

/// A header, a summary line and the text's end each meet the three states: with no started case nothing
/// is recorded, a started case without a verdict is dropped, and one with a verdict is recorded under the
/// target current at that point, which is the earlier target at a header.
#[test]
fn each_commit_point_records_a_started_case_with_a_verdict_and_drops_one_without() {
    for point in ["header", "summary", "end"] {
        let name = format!("verdict, {point}");
        for state in ["none started", "started"] {
            let control = format!("{state}, {point}");
            one_line_apart(&control, &name);
            assert!(recorded_cases(&parse_row(&control)).is_empty(), "{control}");
        }
        assert_eq!(recorded_cases(&parse_row(&name)), ["kestrike a"], "{name}");
    }
    assert_eq!(
        recorded_cases(&parse_row("verdict, outcome")),
        ["kestrike a", "kestrike b"]
    );
    assert_eq!(recorded_cases(&parse_row("verdict, start")), ["kestrike a"]);
}

/// The started case is a positive control: the same verdict completes a pending case.
#[test]
fn a_lone_verdict_with_no_started_case_counts_nothing() {
    assert!(recorded_cases(&parse_row("lone verdict")).is_empty());
    assert_eq!(
        recorded_cases(&parse_row("finished after a start")),
        ["kestrike a"]
    );
}

#[test]
fn the_last_of_two_lone_verdicts_decides() {
    let two = parse_row("two outcomes alone");
    let summary = summary_of(&two, "kestrike");
    assert!(summary.ok().is_empty());
    assert_eq!(summary.failed_names(), ["a"]);
}

#[test]
fn two_summary_lines_under_one_header_add_their_counts() {
    let two = parse_row("two summaries under one header");
    let summary = summary_of(&two, "kestrike");
    assert_eq!(summary.lines(), 2);
    assert_eq!(
        counts(summary),
        [&count(3), &count(0), &count(1), &count(7)]
    );
    assert_eq!(summary.ok(), ["a", "b"]);
}

/// The text of `other` stands between two summary lines of `tools`, the third summary line of `tools` holds
/// no case and no `Running` line ahead of it, and `d` stands behind the last one. A record of one name,
/// fewer than the case lines gave, replaces the names and leaves the summary lines as they stand.
#[test]
fn each_summary_line_cuts_its_own_counts_and_the_names_ahead_of_it() {
    let summary = |passed: u8, failed: u8, ignored: u8, filtered: u8| {
        let status = if failed == 0 { "ok" } else { "FAILED" };
        format!(
            "test result: {status}. {passed} passed; {failed} failed; {ignored} ignored; 0 measured; \
             {filtered} filtered out; finished in 0.00s\n"
        )
    };
    let run = format!(
        "     Running tests/tools.rs (deps/tools-00aa)\ntest a ... ok\ntest b ... FAILED\n{}\
         \x20    Running tests/other.rs (deps/other-00bb)\ntest a ... ok\n{}\
         \x20    Running tests/tools.rs (deps/tools-00cc)\ntest c ... ignored\ntest a ... ok\n{}{}\
         test d ... ok\n",
        summary(1, 1, 0, 2),
        summary(1, 0, 0, 0),
        summary(1, 0, 1, 3),
        summary(0, 0, 0, 4),
    );
    let parsed = parse_str(&run);
    let mut tools = summary_of(&parsed, "tools").clone();
    let cut = |summary: &Summary| -> Vec<(bool, String, String)> {
        let sections = summary.sections();
        let sections = sections.iter().map(|section| {
            let counts = section.counts.each_ref().map(Integer::to_string).join(" ");
            let names = section.names.map(|names| names.join(" "));
            (section.opened, counts, names.join(","))
        });
        sections.collect()
    };
    let expected = |names: [&str; 3]| {
        let sections = [(true, "1 1 0 2"), (true, "1 0 1 3"), (false, "0 0 0 4")];
        let sections = sections.iter().zip(names);
        let sections = sections
            .map(|((opened, counts), names)| (*opened, (*counts).to_owned(), names.to_owned()));
        sections.collect::<Vec<_>>()
    };
    assert_eq!(cut(&tools), expected(["a,b,", "a,,c", ",,"]));
    assert_eq!(tools.programs(), ["deps/tools-00aa", "deps/tools-00cc"]);
    assert_eq!(tools.lines(), 3);
    assert_eq!(counts(&tools), [&count(2), &count(1), &count(1), &count(9)]);
    assert_eq!(tools.ok(), ["a", "a", "d"]);
    tools.take_record([vec!["a".to_owned()], Vec::new(), Vec::new()]);
    let recorded = cut(&tools)
        .into_iter()
        .map(|(_, counts, names)| (counts, names));
    let bare = expected([",,"; 3])
        .into_iter()
        .map(|(_, counts, names)| (counts, names));
    assert_eq!(recorded.collect::<Vec<_>>(), bare.collect::<Vec<_>>());
    assert_eq!(tools.ok(), ["a"]);
}

#[test]
fn a_name_holds_what_stands_before_the_last_verdict_and_the_suffix_of_a_kind() {
    let within = parse_row("outcome in a name");
    assert_eq!(summary_of(&within, "kestrike").ok(), ["a ... b"]);
    let kinds = parse_row("should panic");
    let summary = summary_of(&kinds, "kestrike");
    assert_eq!(summary.ok(), ["a"]);
    assert_eq!(summary.failed_names(), ["b"]);
    assert_eq!(summary.ignored_names(), ["c"]);
    let repeated = parse_row("repeated name");
    assert_eq!(summary_of(&repeated, "kestrike").ok(), ["a", "a"]);
    let suffixed = parse_row("outcome with a later suffix");
    assert_eq!(summary_of(&suffixed, "kestrike").ok(), ["a"]);
}

/// `\r\n`, U+000C and U+2028 end a line and U+001F does not, so the row of U+001F is one line, which
/// starts a case that the text's end drops.
#[test]
fn line_ends_are_the_ones_splitlines_cuts_at() {
    for name in ["crlf", "form feed and line separator", "one case"] {
        let found = parse_row(name);
        let summary = summary_of(&found, "kestrike");
        assert_eq!(
            (summary.lines(), summary.ok()),
            (1, &["a".to_owned()][..]),
            "{name}"
        );
    }
    assert_eq!(parse_row("unit separator"), Ok(Vec::new()));
}

#[test]
fn counts_in_arabic_indic_digits_are_read_by_their_values() {
    let found = parse_row("arabic-indic counts");
    let summary = summary_of(&found, "kestrike");
    assert_eq!(
        counts(summary),
        [&count(1), &count(0), &count(2), &count(4)]
    );
}

/// The parser takes a verdict followed by other words as a case's start and skips a banner with a seed.
#[test]
fn libtest_forms_outside_the_patterns_start_a_case_or_are_passed_over() {
    for (name, control, case) in [
        (
            "time limit exceeded",
            "failed with one failed",
            "kestrike a",
        ),
        ("timed case", "one case", "kestrike a"),
    ] {
        one_line_apart(name, control);
        assert!(recorded_cases(&parse_row(name)).is_empty(), "{name}");
        assert_eq!(recorded_cases(&parse_row(control)), [case], "{control}");
    }
    let limited = parse_row("time limit exceeded");
    assert_eq!(*summary_of(&limited, "kestrike").failed(), count(1));
    let banner = parse_row("shuffle banner");
    assert_eq!(summary_of(&banner, "kestrike").ok(), ["a"]);
}

#[test]
fn a_summary_whose_status_disagrees_with_its_failed_count_is_an_execution_mismatch() {
    for (status, failed) in [("FAILED", 0), ("ok", 1)] {
        let text = format!(
            "{HEADER}\ntest a ... ok\ntest result: {status}. 1 passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s\n"
        );
        let found = parse_str(&text);
        let reason = refusal_of(&found);
        assert!(
            reason.contains(&Text::from(
                "summary status disagrees with its failed count"
            )),
            "{status}: {reason:?}"
        );
        let Err(error) = &found else {
            panic!("{status} is refused");
        };
        assert_eq!(error.to_string(), reason.to_string());
        assert!(std::error::Error::source(error).is_none(), "{status}");
    }
}

/// libtest under `--nocapture` names a case before it runs and prints its outcome alone afterwards.
#[test]
fn nocapture_outcomes_count_each_case_once_with_its_last_outcome_before_the_next_boundary() {
    let result = "test result: FAILED. 3 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.1s";
    let text = [
        HEADER,
        "test a ... first report",
        "second report",
        "ok",
        "test b ... ",
        "a bare start, the report on its own line",
        "ok",
        "test c ... prints ok",
        "ok",
        "then panics",
        "FAILED",
        "test d ... never finished",
        "test e ... ignored, needs hardware",
        "test f ... report",
        "ok",
        "test g ... cut by the next target",
        "     Running unittests src/main.rs (target/debug/deps/other-0123abcd)",
        "ok",
        result,
    ]
    .join("\n")
        + "\n";
    let summaries = parse_str(&text);
    let cache = summary_of(&summaries, "kestrike");
    assert_eq!(
        (cache.ok(), cache.failed_names(), cache.ignored_names()),
        (
            &["a", "b", "f"].map(String::from)[..],
            &["c".to_owned()][..],
            &["e".to_owned()][..]
        )
    );
    let other = summary_of(&summaries, "other");
    assert!(
        other.ok().is_empty(),
        "an outcome alone with no started case counts nothing"
    );
    assert_eq!(other.lines(), 1);
    let suffixed = parse_str(&format!(
        "{HEADER}\ntest h ... report\nignored, a reason\n{result}\n"
    ));
    assert_eq!(summary_of(&suffixed, "kestrike").ignored_names(), ["h"]);
    let unsummarized = parse_str(&format!("{HEADER}\ntest i ... report\nok\n"));
    assert_eq!(
        summary_of(&unsummarized, "kestrike").ok(),
        ["i"],
        "the end of the text commits the last case"
    );
}

#[test]
fn the_head_pins_the_commit_the_interpreter_and_the_machine() {
    assert_eq!(
        *text_of(at(&RECORDED, "recorded")),
        "scripts/select-tests.py at commit 22aaade067bbcf7b955e3dad1133f0b2f34500f3, Python 3.9.25 on aarch64"
    );
}

#[cfg(target_os = "linux")]
const STARTED: &str = "KESTRIKE_SUMMARIES_STARTED";
#[cfg(target_os = "linux")]
const ROLE: &str = "KESTRIKE_SUMMARIES_ROLE";

/// The role parses a summary between two million empty lines while the allocator refuses each
/// request of more than 1 MiB, and writes what it parsed into the directory `ROLE` names. A
/// table of the run's lines grows past 1 MiB at its 43,691st line.
#[cfg(target_os = "linux")]
#[test]
fn role_of_a_parse_under_a_limit_on_each_request() {
    if crate::restart::started_again(STARTED).is_none() {
        return;
    }
    let directory = std::env::var_os(ROLE).expect("the role is given a directory");
    let summary = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; \
                   finished in 0.01s";
    let blank = "\n".repeat(1_000_000);
    let run = Text::from(format!("{blank}{summary}{blank}"));
    let parsed = crate::heap::limited(1 << 20, || parse_summaries(&run));
    let written = written(&parsed);
    let path = std::path::Path::new(&directory).join("parsed");
    std::fs::write(path, json::line(&written)).expect("the role writes what it parsed");
}

/// The parser holds no table of a run's lines: the role's parse ends with the run's one summary
/// under a limit that refuses a table of its two million lines.
#[cfg(target_os = "linux")]
#[test]
fn a_run_is_parsed_line_by_line_with_no_table_of_its_lines() {
    let scratch = crate::paths::tests::Scratch::new("summaries-role");
    let executable = std::env::current_exe().expect("the test executable is named");
    let mut command = std::process::Command::new(executable);
    command
        .args([
            "--exact",
            "selector::summaries::tests::role_of_a_parse_under_a_limit_on_each_request",
            "--test-threads=1",
        ])
        .env(ROLE, &scratch.0);
    let start = crate::restart::Start::of(&mut command, STARTED);
    let output = crate::restart::bounded(command, std::time::Duration::from_secs(120));
    assert!(
        output.status.success(),
        "{}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    start.expect_taken();
    let parsed = std::fs::read_to_string(scratch.0.join("parsed")).expect("the role parsed");
    let summary = r#"{"lines": 1, "passed": 1, "failed": 0, "ignored": 0, "filtered": 0, "ok": [], "FAILED": [], "ignored_names": []}"#;
    assert_eq!(
        parsed,
        format!(r#"{{"targets": [["<listing>", {summary}]]}}"#)
    );
}
