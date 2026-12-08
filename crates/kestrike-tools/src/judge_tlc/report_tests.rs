//! The cases supply model text as byte slices to `model` and logs as `tlc.log` text. Each rule of
//! `source_lines`, `span_text` and [`span_report`] has a case with a control arm in which the rule's
//! outcome differs.

use std::collections::BTreeMap;

use super::{Sources, expand_tabs, source_lines, span_report, span_text};
use crate::genmc::refusal::Error;
use crate::json::{Integer, Object, Value};
use crate::judge_tlc::Model;
use crate::text::Text;
use crate::tla_check::{Case, Location};

fn model(name: &str, bytes: &[u8]) -> Model {
    Model {
        name: Text::from(name),
        digest: String::new(),
        bytes: bytes.to_vec(),
    }
}

fn location(module: &str, first: (&str, &str), last: (&str, &str)) -> Location {
    let integer = |digits: &str| match Integer::from_digits(false, digits) {
        Some(integer) => integer,
        None => panic!("{digits} spells no integer"),
    };
    Location {
        module: module.to_owned(),
        first: (integer(first.0), integer(first.1)),
        last: (integer(last.0), integer(last.1)),
    }
}

fn text_of(
    models: &[Model],
    module: &str,
    first: (&str, &str),
    last: (&str, &str),
) -> Result<String, String> {
    let mut sources = Sources::new(models);
    span_text(&location(module, first, last), &mut sources).map_err(|error| error.to_string())
}

#[test]
fn a_tab_expands_to_the_next_multiple_of_eight_columns() {
    assert_eq!(expand_tabs("\t"), " ".repeat(8));
    assert_eq!(expand_tabs("1234567\tx"), "1234567 x");
    assert_eq!(
        expand_tabs("12345678\tx"),
        format!("12345678{}x", " ".repeat(8))
    );
    assert_eq!(expand_tabs("é\tx"), format!("é{}x", " ".repeat(7)));
    let models = [model("M.tla", b"ab\tc\n")];
    assert_eq!(
        text_of(&models, "M", ("1", "9"), ("1", "9")).as_deref(),
        Ok("c")
    );
    assert_eq!(
        text_of(&models, "M", ("1", "3"), ("1", "3")).as_deref(),
        Ok(""),
        "the tab's first column holds a space"
    );
}

#[test]
fn source_lines_read_cr_lf_and_cr_as_line_feeds() {
    let models = [model("M.tla", b"a\r\nbc\rd\n")];
    let lines = source_lines("M", &models).map_err(|error| error.to_string());
    assert_eq!(
        lines,
        Ok(vec!["a", "bc", "d", ""]
            .into_iter()
            .map(String::from)
            .collect())
    );
    assert_eq!(
        text_of(&models, "M", ("3", "1"), ("3", "1")).as_deref(),
        Ok("d")
    );
    assert_eq!(
        text_of(&models, "M", ("2", "2"), ("2", "3")),
        Err("span M 2:2-2:3 lies outside the text of tla/M.tla".to_owned()),
        "a carriage return ends a line and is no column of it"
    );
}

#[test]
fn a_module_with_no_model_has_no_line_and_an_empty_model_one_empty_line() {
    let models = [model("M.tla", b""), model("Other.cfg", b"x\n")];
    assert_eq!(source_lines("Absent", &models).ok(), Some(Vec::new()));
    assert_eq!(source_lines("Other", &models).ok(), Some(Vec::new()));
    assert_eq!(source_lines("M", &models).ok(), Some(vec![String::new()]));
}

#[test]
fn a_span_of_a_module_with_no_model_is_refused_by_its_relative_file() {
    let held = [model("Identity.tla", b"x\n")];
    assert_eq!(
        text_of(&[], "Identity", ("1", "1"), ("1", "1")),
        Err("span Identity 1:1-1:1 lies outside the text of tla/Identity.tla".to_owned())
    );
    assert_eq!(
        text_of(&held, "Identity", ("1", "1"), ("1", "1")).as_deref(),
        Ok("x")
    );
}

#[test]
fn model_bytes_that_are_no_utf8_are_refused() {
    let models = [model("M.tla", b"ok\n\xff\n"), model("N.tla", b"ok\n")];
    assert!(matches!(
        source_lines("M", &models),
        Err(Error::Value(words)) if words.starts_with("tla/M.tla is no UTF-8 text: ")
    ));
    assert_eq!(
        text_of(&models, "N", ("1", "1"), ("1", "2")).as_deref(),
        Ok("ok")
    );
}

const SPANNED: &[u8] =
    b"first\nCBegin == x' =   x + 1\n        /\\ y'\t= y\n\xce\xbb \xe2\x88\x80x\n";

#[test]
fn a_span_s_text_runs_from_its_start_column_to_its_end_column_on_one_line() {
    let models = [model("M.tla", SPANNED)];
    assert_eq!(
        text_of(&models, "M", ("2", "11"), ("3", "18")).as_deref(),
        Ok("x' = x + 1 /\\ y' ="),
        "each run of white space, a tab's expansion and the line break included, is one space"
    );
    assert_eq!(
        text_of(&models, "M", ("2", "1"), ("2", "6")).as_deref(),
        Ok("CBegin")
    );
    assert_eq!(
        text_of(&models, "M", ("2", "8"), ("2", "8")).as_deref(),
        Ok("="),
        "a span with equal columns on one line is one character"
    );
}

#[test]
fn a_column_counts_characters() {
    let models = [model("M.tla", SPANNED)];
    assert_eq!(
        text_of(&models, "M", ("4", "3"), ("4", "4")).as_deref(),
        Ok("\u{2200}x")
    );
    assert_eq!(
        text_of(&models, "M", ("4", "1"), ("4", "4")).as_deref(),
        Ok("\u{3bb} \u{2200}x")
    );
    assert_eq!(
        text_of(&models, "M", ("4", "1"), ("4", "5")),
        Err("span M 4:1-4:5 lies outside the text of tla/M.tla".to_owned()),
        "the line holds four characters in seven bytes"
    );
}

#[test]
fn a_span_outside_its_module_s_text_or_ending_before_its_start_is_refused() {
    let models = [model("M.tla", SPANNED)];
    let huge = "123456789012345678901234567890";
    for (first, last, words) in [
        (
            ("2", "9"),
            ("2", "3"),
            "span M 2:9-2:3 ends before its start",
        ),
        (
            ("3", "1"),
            ("2", "3"),
            "span M 3:1-2:3 ends before its start",
        ),
        (
            ("2", "0"),
            ("2", "3"),
            "span M 2:0-2:3 lies outside the text of tla/M.tla",
        ),
        (
            ("0", "1"),
            ("1", "1"),
            "span M 0:1-1:1 lies outside the text of tla/M.tla",
        ),
        (
            ("2", "23"),
            ("3", "1"),
            "span M 2:23-3:1 lies outside the text of tla/M.tla",
        ),
        (
            ("2", "1"),
            ("2", "23"),
            "span M 2:1-2:23 lies outside the text of tla/M.tla",
        ),
        (
            ("2", "1"),
            ("3", "0"),
            "span M 2:1-3:0 lies outside the text of tla/M.tla",
        ),
        (
            ("6", "1"),
            ("6", "1"),
            "span M 6:1-6:1 lies outside the text of tla/M.tla",
        ),
        (
            ("1", "1"),
            (huge, "1"),
            "span M 1:1-123456789012345678901234567890:1 lies outside the text of tla/M.tla",
        ),
        (
            ("1", "1"),
            ("1", huge),
            "span M 1:1-1:123456789012345678901234567890 lies outside the text of tla/M.tla",
        ),
    ] {
        assert_eq!(text_of(&models, "M", first, last), Err(words.to_owned()));
    }
    assert_eq!(
        text_of(&models, "Absent", ("1", "1"), ("1", "2")),
        Err("span Absent 1:1-1:2 lies outside the text of tla/Absent.tla".to_owned())
    );
    assert_eq!(
        text_of(&models, "Absent", ("1", "2"), ("1", "1")),
        Err("span Absent 1:2-1:1 ends before its start".to_owned()),
        "the order of the ends is checked before the module's text is read"
    );
    assert_eq!(
        text_of(&models, "M", ("2", "22"), ("5", "1")),
        Err("span M 2:22-5:1 lies outside the text of tla/M.tla".to_owned()),
        "the empty fifth line behind the last line feed holds no column"
    );
    assert_eq!(
        text_of(&models, "M", ("2", "22"), ("4", "1")).as_deref(),
        Ok("1 /\\ y' = y \u{3bb}")
    );
}

const OPEN: &str = "The coverage statistics at 2026-11-20 08:18:21\n";
const END: &str = "End of statistics.\n";
const BEGIN: &str = "<CBegin line 1, col 1 to line 1, col 2 of module Lifecycle>: 3:5";
const UNREACHED: &str = "  line 2, col 11 to line 3, col 17 of module Lifecycle: 0";

fn log(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
    format!("{OPEN}{body}{END}")
}

fn ticked(module: &str) -> String {
    log(&[
        &format!("<Tick line 1, col 1 to line 1, col 2 of module {module}>: 3:5"),
        &format!("  line 1, col 1 to line 1, col 4 of module {module}: 2"),
    ])
}

/// The credited profile: five completing cases without a mutation, each with its kept log, and the
/// models they read. `put` lists the one unreached span.
struct Profile {
    cases: Vec<Case>,
    judged: Vec<String>,
    logs: BTreeMap<String, String>,
    models: Vec<Model>,
}

impl Profile {
    fn new() -> Self {
        let cases = vec![
            Case::new(
                "put-three-ranges",
                "b",
                "LifecycleMC",
                "Lifecycle.tla",
                &["CBegin"],
            ),
            Case::new("put", "b", "LifecycleMC", "Lifecycle.tla", &["CBegin"]),
            Case::new(
                "put-and-get",
                "b",
                "LifecycleMC",
                "Lifecycle.tla",
                &["CBegin"],
            ),
            Case::new("recovery", "b", "RecoveryMC", "Recovery.tla", &["Tick"]),
            Case::new("identity", "b", "IdentityMC", "Identity.tla", &[]),
        ];
        let ran = log(&[
            BEGIN,
            "  line 1, col 1 to line 1, col 4 of module Lifecycle: 2",
        ]);
        let logs = [
            ("put-three-ranges", ran.clone()),
            (
                "put",
                log(&[
                    BEGIN,
                    "  line 1, col 1 to line 1, col 4 of module Lifecycle: 2",
                    UNREACHED,
                ]),
            ),
            ("put-and-get", ran),
            ("recovery", ticked("Recovery")),
            ("identity", ticked("Identity")),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text))
        .collect();
        let models = vec![
            model("Identity.tla", b"---- MODULE Identity ----\n====\n"),
            model(
                "Lifecycle.tla",
                b"---- MODULE Lifecycle ----\nCBegin == x' =   x + 1\n        /\\ y' = y\n====\n",
            ),
            model(
                "LifecycleMC.tla",
                b"---- MODULE LifecycleMC ----\nOneRange == [i \\in Frags |-> 1]\n====\n",
            ),
            model("Recovery.tla", b"---- MODULE Recovery ----\n====\n"),
        ];
        let judged = cases.iter().map(|case| case.name.clone()).collect();
        Self {
            cases,
            judged,
            logs,
            models,
        }
    }

    fn case(&mut self, name: &str) -> &mut Case {
        match self.cases.iter_mut().find(|case| case.name == name) {
            Some(case) => case,
            None => panic!("the profile has no case {name}"),
        }
    }

    fn log(&mut self, name: &str, edit: impl FnOnce(&str) -> String) {
        let edited = edit(&self.logs[name]);
        assert_ne!(
            edited, self.logs[name],
            "the edit of {name}'s log changes it"
        );
        self.logs.insert(name.to_owned(), edited);
    }

    fn report(&self) -> (Object, Object) {
        span_report(&self.cases, &self.judged, &self.logs, &self.models)
    }
}

fn string(words: &str) -> Value {
    Value::String(Text::from(words))
}

fn entry(section: &str, at: &str, text: &str) -> Value {
    let mut entry = Object::new();
    entry.insert("section", string(section));
    entry.insert("at", string(at));
    entry.insert("text", string(text));
    Value::Object(entry)
}

fn put_entry() -> Value {
    entry("CBegin", "2:11-3:17", "x' = x + 1 /\\ y' = y")
}

/// The report of [`Profile::new`] with the member `tla/<model>` set to `value`.
fn with(model: &str, value: Value) -> Object {
    let mut report = Object::new();
    report.insert("tla/Recovery.tla", Value::Array(Vec::new()));
    report.insert("tla/Lifecycle.tla", Value::Array(vec![put_entry()]));
    report.insert("tla/Identity.tla", Value::Array(Vec::new()));
    report.insert(format!("tla/{model}"), value);
    report
}

fn healthy() -> Object {
    with("Lifecycle.tla", Value::Array(vec![put_entry()]))
}

fn read(cases: usize, span_lines: usize) -> Object {
    let mut read = Object::new();
    read.insert("cases", Value::Integer(Integer::from(cases)));
    read.insert("span_lines", Value::Integer(Integer::from(span_lines)));
    read
}

/// The read counts of [`Profile::new`] without the Lifecycle cases.
fn without_lifecycle() -> Object {
    read(2, 2)
}

#[test]
fn a_credited_profile_reports_each_model_in_order_with_its_entries_and_read_counts() {
    let (report, counts) = Profile::new().report();
    let keys: Vec<String> = report.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(
        keys,
        ["tla/Recovery.tla", "tla/Lifecycle.tla", "tla/Identity.tla"]
    );
    assert_eq!(report, healthy());
    let Some(Value::Array(entries)) = report.get("tla/Lifecycle.tla") else {
        panic!("Lifecycle's value is no array");
    };
    let Some(Value::Object(first)) = entries.first() else {
        panic!("Lifecycle's first entry is no object");
    };
    let members: Vec<String> = first.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(members, ["section", "at", "text"]);
    assert_eq!(counts, read(5, 6));
}

#[test]
fn an_uncredited_case_a_violation_case_and_a_mutation_case_add_no_entry() {
    type Edit = fn(&mut Profile);
    let edits: [(&str, Edit); 3] = [
        ("uncredited", |profile| {
            profile.judged.retain(|name| name != "put")
        }),
        ("violation", |profile| {
            profile.case("put").expected = "Error: Invariant TypeOK is violated.".to_owned();
        }),
        ("mutation", |profile| {
            profile.case("put").mutation = Some(("a".to_owned(), "b".to_owned()));
        }),
    ];
    for (name, edit) in edits {
        let mut profile = Profile::new();
        edit(&mut profile);
        let (report, counts) = profile.report();
        assert_eq!(
            report,
            with("Lifecycle.tla", Value::Array(Vec::new())),
            "{name}"
        );
        assert_eq!(counts, read(4, 4), "{name}");
    }
}

#[test]
fn a_model_with_no_selected_case_is_refused_by_its_file_name() {
    let mut profile = Profile::new();
    profile.cases.retain(|case| case.target != "Recovery.tla");
    let (report, counts) = profile.report();
    let refusal =
        "Recovery.tla: the profile has no completing case of the model without a mutation";
    assert_eq!(report, with("Recovery.tla", string(refusal)));
    assert_eq!(counts, read(4, 5));
}

#[test]
fn an_outcome_with_no_exit_status_fails_its_model_by_the_model_s_file_name() {
    let mut profile = Profile::new();
    let case = profile.case("put-and-get");
    case.expected = "Bogus".to_owned();
    case.mutation = Some(("a".to_owned(), "b".to_owned()));
    let (report, counts) = profile.report();
    let refusal = "Lifecycle.tla: the span report failed: no exit status opens the outcome 'Bogus'";
    assert_eq!(report, with("Lifecycle.tla", string(refusal)));
    assert_eq!(counts, without_lifecycle());
    let mut profile = Profile::new();
    profile.case("recovery").expected = "Bogus".to_owned();
    let (report, _) = profile.report();
    assert_eq!(
        report,
        with(
            "Recovery.tla",
            string(
                "Recovery.tla: the span report failed: no exit status opens the outcome 'Bogus'"
            )
        ),
        "the failure ends only the model the case targets"
    );
}

#[test]
fn a_case_with_no_kept_log_text_refuses_its_model_by_the_case_s_name() {
    let mut profile = Profile::new();
    profile.logs.remove("put-and-get");
    let (report, counts) = profile.report();
    let refusal = "put-and-get: the span report failed: no tlc.log text was kept for the case";
    assert_eq!(report, with("Lifecycle.tla", string(refusal)));
    assert_eq!(counts, without_lifecycle());
}

#[test]
fn a_span_of_another_module_shows_its_module_and_takes_its_text_from_that_module() {
    let mut profile = Profile::new();
    profile.log("put", |text| {
        text.replace(
            END,
            &format!("  line 2, col 13 to line 2, col 31 of module LifecycleMC: 0\n{END}"),
        )
    });
    let (report, _) = profile.report();
    let entries = vec![
        put_entry(),
        entry("CBegin", "LifecycleMC 2:13-2:31", "[i \\in Frags |-> 1]"),
    ];
    assert_eq!(report, with("Lifecycle.tla", Value::Array(entries)));
}

#[test]
fn an_action_runs_where_the_last_section_of_its_operator_ran() {
    let located = |first: &str, last: &str| {
        let header =
            |at: &str, counts: &str| BEGIN.replace(">: 3:5", &format!(" ({at})>: {counts}"));
        let headers = format!("{}\n{}", header("1 5 1 6", first), header("1 1 1 2", last));
        move |text: &str| text.replacen(BEGIN, &headers, 1)
    };
    let mut profile = Profile::new();
    profile.log("put", located("0:0", "3:5"));
    let (report, _) = profile.report();
    let entry = entry("CBegin (1 1 1 2)", "2:11-3:17", "x' = x + 1 /\\ y' = y");
    assert_eq!(report, with("Lifecycle.tla", Value::Array(vec![entry])));
    let mut profile = Profile::new();
    profile.log("put", located("3:5", "0:0"));
    let (report, counts) = profile.report();
    let refusal =
        "put: tlc.log's last complete coverage report does not show CBegin as a section that ran";
    assert_eq!(report, with("Lifecycle.tla", string(refusal)));
    assert_eq!(counts, without_lifecycle());
}

#[test]
fn an_empty_action_of_the_coverage_ends_its_check_with_no_refusal() {
    let mut profile = Profile::new();
    profile.case("put").coverage = vec![String::new(), "Missing".to_owned()];
    assert_eq!(profile.report().0, healthy());
    profile.case("put").coverage = vec!["Missing".to_owned(), String::new()];
    let refusal =
        "put: tlc.log's last complete coverage report does not show Missing as a section that ran";
    assert_eq!(profile.report().0, with("Lifecycle.tla", string(refusal)));
}

fn counts_without(model: &str) -> Object {
    if model == "Lifecycle.tla" {
        without_lifecycle()
    } else {
        read(4, 5)
    }
}

fn spanned(line: &str) -> impl FnOnce(&str) -> String {
    move |text: &str| text.replace(END, &format!("  {line}: 0\n{END}"))
}

#[test]
fn each_refusal_of_a_case_s_log_names_the_case_and_ends_only_its_model() {
    type Edit = Box<dyn FnOnce(&str) -> String>;
    let above = "  line 1, col 1 to line 1, col 4 of module Identity: 2";
    let rows: Vec<(&str, Edit, &str, String)> = vec![
        (
            "put",
            Box::new(|text: &str| text.replace(END, &format!("  line 9 of module Lifecycle: 1\n{END}"))),
            "Lifecycle.tla",
            "put: tlc.log's coverage report holds a line that is neither a header nor a span line: \
             '  line 9 of module Lifecycle: 1'"
                .to_owned(),
        ),
        (
            "identity",
            Box::new(move |text: &str| text.replace(OPEN, &format!("{OPEN}{above}\n"))),
            "Identity.tla",
            format!("identity: tlc.log's coverage report holds a span line before its first header: '{above}'"),
        ),
        (
            "identity",
            Box::new(|text: &str| text.replace(END, "")),
            "Identity.tla",
            "identity: tlc.log has no complete coverage report".to_owned(),
        ),
        (
            "identity",
            Box::new(|text: &str| {
                let (head, _) = text.split_once("<Tick").unwrap_or((text, ""));
                format!("{head}<epoch line 49, col 5 to line 49, col 9 of module Identity>: 1\n{END}")
            }),
            "Identity.tla",
            "identity: tlc.log's last complete coverage report has no section".to_owned(),
        ),
        (
            "identity",
            Box::new(spanned("line 2, col 9 to line 2, col 3 of module Identity")),
            "Identity.tla",
            "identity: span Identity 2:9-2:3 ends before its start".to_owned(),
        ),
        (
            "identity",
            Box::new(spanned("line 2, col 0 to line 2, col 3 of module Identity")),
            "Identity.tla",
            "identity: span Identity 2:0-2:3 lies outside the text of tla/Identity.tla".to_owned(),
        ),
        (
            "identity",
            Box::new(spanned("line 1, col 1 to line 1, col 2 of module Absent")),
            "Identity.tla",
            "identity: span Absent 1:1-1:2 lies outside the text of tla/Absent.tla".to_owned(),
        ),
        (
            "recovery",
            Box::new(spanned("line 9999, col 1 to line 9999, col 2 of module Recovery")),
            "Recovery.tla",
            "recovery: span Recovery 9999:1-9999:2 lies outside the text of tla/Recovery.tla"
                .to_owned(),
        ),
        (
            "put",
            Box::new(|text: &str| {
                let around = "  line 1, col 1 to line 9999, col 5 of module Lifecycle: 7";
                text.replace(UNREACHED, &format!("{around}\n{UNREACHED}"))
            }),
            "Lifecycle.tla",
            "put: span Lifecycle 1:1-9999:5 lies outside the text of tla/Lifecycle.tla".to_owned(),
        ),
        (
            "put",
            Box::new(|text: &str| {
                let idle = BEGIN.replace("3:5", "0:0");
                format!("{}{OPEN}{BEGIN}\n", text.replace(BEGIN, &idle))
            }),
            "Lifecycle.tla",
            "put: tlc.log's last complete coverage report does not show CBegin as a section that ran"
                .to_owned(),
        ),
    ];
    for (case, edit, model, refusal) in rows {
        let mut profile = Profile::new();
        profile.log(case, edit);
        let (report, counts) = profile.report();
        assert_eq!(report, with(model, string(&refusal)), "{refusal}");
        assert_eq!(counts, counts_without(model), "{refusal}");
    }
}

#[test]
fn the_first_case_in_name_order_whose_log_fails_names_the_refusal() {
    let cut = |text: &str| text.replace(END, "");
    let mut profile = Profile::new();
    profile.log("put-three-ranges", cut);
    let (report, counts) = profile.report();
    let alone = "put-three-ranges: tlc.log has no complete coverage report";
    assert_eq!(report, with("Lifecycle.tla", string(alone)));
    assert_eq!(counts, without_lifecycle());
    profile.log("put-and-get", |text| {
        text.replace(END, &format!("x\n{END}"))
    });
    let both = "put-and-get: tlc.log's coverage report holds a line that is neither a header nor a span \
                line: 'x'";
    assert_eq!(
        profile.report().0,
        with("Lifecycle.tla", string(both)),
        "the runner's list holds put-three-ranges ahead of put-and-get"
    );
    let mut profile = Profile::new();
    profile.log(
        "put-three-ranges",
        spanned("line 9998, col 1 to line 9998, col 2 of module Lifecycle"),
    );
    profile.log(
        "put-and-get",
        spanned("line 9999, col 1 to line 9999, col 2 of module Lifecycle"),
    );
    let later =
        "put-and-get: span Lifecycle 9999:1-9999:2 lies outside the text of tla/Lifecycle.tla";
    assert_eq!(profile.report().0, with("Lifecycle.tla", string(later)));
}

#[test]
fn a_model_whose_bytes_are_no_utf8_refuses_the_first_case_that_reads_a_span_of_it() {
    let mut profile = Profile::new();
    for model in &mut profile.models {
        if model.name == "Lifecycle.tla" {
            model.bytes.push(0xff);
        }
    }
    let (report, counts) = profile.report();
    let Some(Value::String(refusal)) = report.get("tla/Lifecycle.tla") else {
        panic!("Lifecycle's value is no refusal");
    };
    assert!(
        refusal
            .to_string()
            .starts_with("put: tla/Lifecycle.tla is no UTF-8 text: "),
        "{refusal}"
    );
    assert_eq!(
        report.get("tla/Identity.tla"),
        Some(&Value::Array(Vec::new()))
    );
    assert_eq!(counts, without_lifecycle());
}
