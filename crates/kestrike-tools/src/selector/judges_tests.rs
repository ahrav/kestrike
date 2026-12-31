//! These tests check the listing judges and the run judges against the rows of `judges_recorded.json`.
//! Its head names the commit, the interpreter, the machine, the recorder's command with its program,
//! and each file the recorder loaded with its blob. `inventories` holds each inventory a row names:
//! `declared` is the checkout's declared inventory, `small` is a declared inventory of two crates, and
//! each other is `small` with one change, `small` before its ignores are declared, or an empty list.
//! The tables `listing`, `run`, `filter`, `loom` and `sweep` hold
//! the rows of the listing judges, [`judge_run`], [`check_scoped_filter`], [`loom_summaries`] and
//! [`judge_sweep`]. A row names its rule, its inputs and the recorded result under `script`: the value
//! returned, a refusal's code, reason and report, or the class of the exception raised. A refusal's
//! report that holds an integer of more digits than the recorder writes stands as `unwritable`. A row
//! whose result differs from the judge's says how under `stated`.
//!
//! [`unpacked`] replaces each integer item of a list by the string at that index of [`NAMES`], the
//! sorted distinct strings that stand as list items anywhere in `inventories.declared` or in `names`.
//! A row's `run` is the run's text, or a list of parts: a string, or an object of one outcome word with
//! the names of its outcome lines. A row's `judged` names the `listing` row whose returned report and
//! identities it takes, and a filter row's `ran` names the `run` row whose returned report it takes.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::{
    MIRI_SELECTIONS, SCOPED, check_scoped_filter, join_shares, judge_asan, judge_loom, judge_miri,
    judge_ordinary, judge_qualified, judge_run, judge_scoped, judge_sweep, loom_summaries,
    share_of,
};
use crate::json::{self, Integer, Object, Value};
use crate::selector::{
    EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Identities, Identity, Listing, Reported,
    Summary, TOOL_FAILURE, ZERO_SELECTION, parse_summaries,
};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("judges_recorded.json")).expect("the recorded document is JSON")
});

static NAMES: LazyLock<Vec<Text>> = LazyLock::new(|| {
    let mut names = BTreeSet::new();
    listed_strings(at(at(&RECORDED, "inventories"), "declared"), &mut names);
    listed_strings(at(&RECORDED, "names"), &mut names);
    names.into_iter().collect()
});

fn listed_strings(value: &Value, found: &mut BTreeSet<Text>) {
    match value {
        Value::Array(items) => {
            for item in items {
                match item {
                    Value::String(name) => {
                        found.insert(name.clone());
                    }
                    other => listed_strings(other, found),
                }
            }
        }
        Value::Object(object) => {
            for (_, member) in object.iter() {
                listed_strings(member, found);
            }
        }
        _ => {}
    }
}

fn unpacked(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| match item {
                    Value::Integer(at) => Value::String(NAMES[index(at)].clone()),
                    other => unpacked(other),
                })
                .collect(),
        ),
        Value::Object(object) => {
            let mut members = Object::new();
            for (key, member) in object.iter() {
                members.insert(key.clone(), unpacked(member));
            }
            Value::Object(members)
        }
        other => other.clone(),
    }
}

fn index(integer: &Integer) -> usize {
    integer.to_string().parse().expect("an index fits in usize")
}

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    member(value, key).unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object.get(key)
}

const TABLES: [&str; 5] = ["listing", "run", "filter", "loom", "sweep"];

static ROWS: LazyLock<Object> = LazyLock::new(|| {
    let mut tables = Object::new();
    for table in TABLES {
        tables.insert(table, unpacked(at(&RECORDED, table)));
    }
    tables
});

fn text_of(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text
}

fn str_of(value: &Value) -> &str {
    text_of(value).to_str().expect("a text of scalar values")
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("an array, not {value:?}");
    };
    items
}

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object
}

fn rows(table: &str) -> &'static [Value] {
    array(ROWS.get(table).expect("a table of the document"))
}

fn row(table: &str, name: &str) -> &'static Value {
    rows(table)
        .iter()
        .find(|row| *text_of(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the recorded document holds the row {name} of {table}"))
}

fn inventory(row: &Value) -> &'static Value {
    at(at(&RECORDED, "inventories"), str_of(at(row, "inventory")))
}

fn strings(value: &Value) -> Vec<String> {
    let names = array(value).iter();
    names.map(|name| str_of(name).to_owned()).collect()
}

fn texts(value: &Value) -> Vec<Text> {
    array(value)
        .iter()
        .map(|name| text_of(name).clone())
        .collect()
}

fn listing_of(value: &Value) -> Listing {
    let targets = array(value).iter().map(|target| {
        let [name, names] = array(target) else {
            panic!("a target and its names, not {target:?}");
        };
        (str_of(name).to_owned(), strings(names))
    });
    targets.collect()
}

fn identities_of(value: &Value) -> Identities {
    let identities = array(value).iter().map(|identity| {
        let [key, runnable, ignored] = array(identity) else {
            panic!("a key with its runnable and its ignored names, not {identity:?}");
        };
        let identity = Identity {
            runnable: strings(runnable).into_iter().collect(),
            ignored: strings(ignored).into_iter().collect(),
        };
        (str_of(key).to_owned(), identity)
    });
    identities.collect()
}

/// `run_text` joins the parts of a row's `run`; an object part gives the line `test <name> ... <word>`
/// for each name under each of its words.
fn run_text(row: &Value) -> Text {
    let run = at(row, "run");
    let Value::Array(parts) = run else {
        return text_of(run).clone();
    };
    let mut text = Text::new();
    for part in parts {
        match part {
            Value::String(lines) => text.push_text(lines),
            outcomes => {
                for (word, names) in object(outcomes).iter() {
                    for name in array(names) {
                        text.push_str("test ");
                        text.push_text(text_of(name));
                        text.push_str(" ... ");
                        text.push_text(word);
                        text.push_str("\n");
                    }
                }
            }
        }
    }
    text
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn names(names: &BTreeSet<String>) -> Value {
    Value::Array(names.iter().map(|name| string(name)).collect())
}

fn returned(value: Value) -> Value {
    let mut out = Object::new();
    out.insert("returns", value);
    Value::Object(out)
}

/// `stopped` writes a refusal as `{"refused": {"code", "reason", "report"}}` and a fault as
/// `{"fault": <sentence>}`.
fn stopped(reported: &Reported) -> Value {
    let mut out = Object::new();
    match &reported.error {
        Error::Refused(refusal) => {
            let code =
                u64::try_from(refusal.code()).expect("a refusal's code is no negative number");
            let mut refused = Object::new();
            refused.insert("code", Value::Integer(Integer::from(code)));
            refused.insert("reason", Value::String(refusal.reason().clone()));
            refused.insert("report", Value::Object(reported.report.clone()));
            out.insert("refused", Value::Object(refused));
        }
        Error::Fault(sentence) => out.insert("fault", Value::String(sentence.clone())),
    }
    Value::Object(out)
}

fn written<T>(result: Result<T, Reported>, value: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(found) => returned(value(found)),
        Err(reported) => stopped(&reported),
    }
}

fn selection(report: Object, identities: &Identities) -> Value {
    let identities = identities.iter().map(|(key, identity)| {
        Value::Array(vec![
            string(key),
            names(&identity.runnable),
            names(&identity.ignored),
        ])
    });
    let mut out = Object::new();
    out.insert("report", Value::Object(report));
    out.insert("identities", Value::Array(identities.collect()));
    Value::Object(out)
}

fn summary(summary: &Summary) -> Value {
    let count = |count: &Integer| Value::Integer(count.clone());
    let listed = |names: &[String]| Value::Array(names.iter().map(|name| string(name)).collect());
    let mut out = Object::new();
    out.insert("lines", Value::Integer(Integer::from(summary.lines())));
    out.insert("passed", count(summary.passed()));
    out.insert("failed", count(summary.failed()));
    out.insert("ignored", count(summary.ignored()));
    out.insert("filtered", count(summary.filtered()));
    out.insert("ok", listed(summary.ok()));
    out.insert("FAILED", listed(summary.failed_names()));
    out.insert("ignored_names", listed(summary.ignored_names()));
    Value::Object(out)
}

fn judged_listing(row: &Value) -> Value {
    let held = inventory(row);
    let (listing, ignored) = (
        listing_of(at(row, "listing")),
        listing_of(at(row, "ignored")),
    );
    let result = match str_of(at(row, "judge")) {
        "loom" => judge_loom(held, text_of(at(row, "module")), &listing, &ignored),
        "ordinary" => {
            let entry = match at(row, "entry") {
                Value::Null => None,
                key => Some(at(held, str_of(key))),
            };
            let arch = match at(row, "arch") {
                Value::Null => None,
                arch => Some(str_of(arch)),
            };
            let (crates, targets) = (texts(at(row, "crates")), texts(at(row, "targets")));
            judge_ordinary(held, &crates, &targets, &listing, &ignored, entry, arch)
        }
        "asan" => judge_asan(held, &listing, &ignored),
        "miri" => judge_miri(held, &listing, &ignored, &texts(at(row, "selection"))),
        "scoped" => judge_scoped(held, str_of(at(row, "cfg")), &listing, &ignored),
        "qualified" => judge_qualified(held, text_of(at(row, "lane")), &listing, &ignored),
        other => panic!("no listing judge is named {other}"),
    };
    written(result, |(report, identities)| {
        selection(report, &identities)
    })
}

/// `judged_of` returns the report and the identities a row takes: those the `listing` row under its
/// `judged` returned, or its own `report` and `identities`.
fn judged_of(row: &Value) -> (Object, Identities) {
    let source = match member(row, "judged") {
        Some(name) => at(at(self::row("listing", str_of(name)), "script"), "returns"),
        None => row,
    };
    let identities = member(source, "identities").map(identities_of);
    (
        object(at(source, "report")).clone(),
        identities.unwrap_or_default(),
    )
}

fn integer(value: &Value) -> &Integer {
    let Value::Integer(integer) = value else {
        panic!("an integer, not {value:?}");
    };
    integer
}

fn judged_run(row: &Value) -> Value {
    let (report, identities) = judged_of(row);
    let summaries = parse_summaries(&run_text(row)).expect("the row's run parses");
    let unfiltered = *at(row, "unfiltered") == Value::Bool(true);
    let exit = integer(at(row, "exit"));
    let result = match member(row, "module") {
        Some(module) => loom_summaries(&summaries, text_of(module), &report)
            .and_then(|summaries| judge_run(report, &identities, &summaries, exit, unfiltered)),
        None => judge_run(report, &identities, &summaries, exit, unfiltered),
    };
    written(result, Value::Object)
}

fn judged_filter(row: &Value) -> Value {
    let report = match member(row, "ran") {
        Some(name) => at(at(self::row("run", str_of(name)), "script"), "returns"),
        None => at(row, "report"),
    };
    written(check_scoped_filter(object(report)), |()| Value::Null)
}

fn judged_loom(row: &Value) -> Value {
    let (report, _) = judged_of(row);
    let summaries = parse_summaries(&run_text(row)).expect("the row's run parses");
    let result = loom_summaries(&summaries, text_of(at(row, "module")), &report);
    written(result, |summaries| {
        let mut out = Object::new();
        for (module, found) in &summaries {
            out.insert(module.as_str(), summary(found));
        }
        Value::Object(out)
    })
}

fn judged_sweep(row: &Value) -> Value {
    let (report, identities) = judged_of(row);
    let (seeds, exit) = (integer(at(row, "seeds")), integer(at(row, "exit")));
    let result = judge_sweep(&run_text(row), seeds, report, &identities, exit);
    written(result, Value::Object)
}

fn judged(table: &str, row: &Value) -> Value {
    match table {
        "listing" => judged_listing(row),
        "run" => judged_run(row),
        "filter" => judged_filter(row),
        "loom" => judged_loom(row),
        "sweep" => judged_sweep(row),
        other => panic!("no table is named {other}"),
    }
}

fn has(value: &Value, key: &str) -> bool {
    member(value, key).is_some()
}

/// For each row of `table` under `rule` that neither states a difference nor records a raised
/// exception, `holds` calls `shape` on the recorded result and asserts that the judge's written result
/// equals it. It returns the count of rows compared.
fn holds(table: &str, rule: &str, shape: impl Fn(&Value)) -> usize {
    let mut compared = 0;
    for row in rows(table) {
        let script = at(row, "script");
        if str_of(at(row, "rule")) != rule || has(row, "stated") || has(script, "raised") {
            continue;
        }
        shape(script);
        let name = str_of(at(row, "name"));
        assert_eq!(judged(table, row), *script, "the row {name} of {table}");
        compared += 1;
    }
    compared
}

fn returns(script: &Value) {
    assert!(has(script, "returns"), "{script:?}");
}

fn refused_with(code: i32, words: &'static str) -> impl Fn(&Value) {
    move |script| {
        let refused = at(script, "refused");
        let code = Integer::from(u64::try_from(code).expect("a code"));
        assert_eq!(*at(refused, "code"), Value::Integer(code));
        let reason = str_of(at(refused, "reason"));
        assert!(reason.contains(words), "{reason:?} holds {words:?}");
    }
}

/// The rules of each table, each with the count of its rows; every rule stands in a case below.
const RULES: [(&str, &str, usize); 35] = [
    ("listing", "credit", 17),
    ("listing", "unknown", 5),
    ("listing", "zero", 11),
    ("listing", "targets", 14),
    ("listing", "capture", 5),
    ("listing", "tests", 4),
    ("listing", "ignores", 12),
    ("listing", "one target", 4),
    ("listing", "unbuilt", 7),
    ("listing", "witnesses", 9),
    ("listing", "side", 6),
    ("listing", "shape", 25),
    ("listing", "committed", 33),
    ("run", "committed", 28),
    ("run", "credit", 10),
    ("run", "summaries", 9),
    ("run", "counts", 7),
    ("run", "outcomes", 9),
    ("run", "exit", 4),
    ("run", "witnesses", 4),
    ("run", "shape", 11),
    ("filter", "committed", 8),
    ("filter", "filter", 8),
    ("filter", "shape", 5),
    ("loom", "committed", 18),
    ("loom", "loom", 7),
    ("loom", "shape", 6),
    ("sweep", "committed", 1),
    ("sweep", "credit", 4),
    ("sweep", "seeds", 11),
    ("sweep", "markers", 8),
    ("sweep", "blocks", 9),
    ("sweep", "exit", 3),
    ("sweep", "witnesses", 5),
    ("sweep", "shape", 7),
];

fn count(table: &str, rule: &str) -> usize {
    RULES
        .iter()
        .find(|(of, name, _)| *of == table && *name == rule)
        .map(|(_, _, rows)| *rows)
        .unwrap_or_else(|| panic!("the rule {rule} of {table}"))
}

#[test]
fn each_recorded_row_stands_under_a_rule_with_a_case() {
    for table in TABLES {
        for row in rows(table) {
            let (rule, name) = (str_of(at(row, "rule")), str_of(at(row, "name")));
            assert!(
                RULES
                    .iter()
                    .any(|(of, held, _)| *of == table && *held == rule),
                "the row {name} of {table} stands under {rule}"
            );
        }
    }
    for (table, rule, expected) in RULES {
        let found = rows(table)
            .iter()
            .filter(|row| str_of(at(row, "rule")) == rule);
        assert_eq!(found.count(), expected, "the rule {rule} of {table}");
    }
}

#[test]
fn the_head_names_the_recorder_s_command_and_each_file_it_loaded() {
    let head = at(&RECORDED, "recorded");
    assert_eq!(str_of(at(head, "commit")).len(), 40);
    let command = strings(at(head, "command"));
    assert_eq!(command[..5], ["python3", "-I", "-B", "-c", "<program>"]);
    assert_eq!(command[5], str_of(at(head, "commit")));
    assert!(str_of(at(head, "program")).contains("judge_sweep"));
    let loaded = array(at(head, "loaded"));
    assert_eq!(loaded.len(), 4);
    for file in loaded {
        assert!(!str_of(at(file, "path")).is_empty());
        assert_eq!(str_of(at(file, "blob")).len(), 40);
    }
}

fn all(table: &str, rule: &str, shape: impl Fn(&Value)) {
    assert_eq!(holds(table, rule, shape), count(table, rule));
}

fn either(script: &Value) {
    assert!(
        has(script, "returns") || has(script, "refused"),
        "{script:?}"
    );
}

fn no_report(script: &Value) {
    assert!(object(at(at(script, "refused"), "report")).is_empty());
}

#[test]
fn a_listing_that_holds_its_declaration_returns_its_report_and_identities() {
    all("listing", "credit", returns);
    let credited = at(
        at(row("listing", "every crate of the inventory"), "script"),
        "returns",
    );
    let keys: Vec<&Text> = array(at(credited, "identities"))
        .iter()
        .map(|identity| text_of(&array(identity)[0]))
        .collect();
    let targets: Vec<&Text> = object(at(credited, "report"))
        .iter()
        .map(|(target, _)| target)
        .collect();
    assert_eq!(keys, targets);
}

#[test]
fn the_committed_inventory_s_listings_are_judged_as_recorded() {
    all("listing", "committed", either);
    let whole = at(row("listing", "the committed ordinary cfg"), "script");
    let targets = object(at(at(whole, "returns"), "report")).len();
    let declared = object(at(
        inventory(row("listing", "the committed ordinary cfg")),
        "ordinary",
    ))
    .iter()
    .map(|(_, declared)| array(at(declared, "targets")).len());
    assert_eq!(targets, declared.sum::<usize>());
}

#[test]
fn a_module_a_crate_or_a_target_outside_the_inventory_is_a_tool_failure_without_a_report() {
    all("listing", "unknown", |script| {
        refused_with(TOOL_FAILURE, " not ")(script);
        no_report(script);
    });
}

#[test]
fn a_listing_without_a_runnable_test_is_a_zero_selection() {
    all("listing", "zero", refused_with(ZERO_SELECTION, " no "));
}

#[test]
fn a_listing_of_other_targets_than_the_declared_ones_is_an_inventory_mismatch() {
    all("listing", "targets", refused_with(INVENTORY_MISMATCH, ""));
}

#[test]
fn an_ignored_listing_without_a_listed_target_is_a_tool_failure() {
    let words = "the --ignored listing lacks targets ";
    all("listing", "capture", refused_with(TOOL_FAILURE, words));
}

#[test]
fn a_listing_holds_each_declared_or_selected_test() {
    all(
        "listing",
        "tests",
        refused_with(INVENTORY_MISMATCH, " tests "),
    );
}

#[test]
fn the_listed_ignores_equal_the_declared_ignores_and_are_listed() {
    all("listing", "ignores", |script| {
        refused_with(INVENTORY_MISMATCH, "")(script);
        let reason = str_of(at(at(script, "refused"), "reason"));
        let phrases = [
            " ignores undeclared tests ",
            " declares ignores absent from the --ignored listing ",
            " ignores tests absent from the --list listing ",
        ];
        assert!(
            phrases.iter().any(|phrase| reason.contains(phrase)),
            "{reason}"
        );
    });
}

#[test]
fn a_test_that_two_unit_test_targets_list_is_an_inventory_mismatch() {
    let words = " are listed by more than one target, ";
    all(
        "listing",
        "one target",
        refused_with(INVENTORY_MISMATCH, words),
    );
}

fn ignoring(row: &Value, targets: &[&str], test: &str) -> Value {
    let mut row = row.clone();
    let Value::Object(members) = &mut row else {
        panic!("a row is an object");
    };
    let Some(Value::Array(ignored)) = members.get_mut("ignored") else {
        panic!("a row holds its ignored listing");
    };
    for target in ignored.iter_mut() {
        let Value::Array(pair) = target else {
            panic!("a target and its names");
        };
        let [Value::String(name), Value::Array(names)] = &mut pair[..] else {
            panic!("a target and its names");
        };
        if targets.iter().any(|listed| *name == *listed) {
            names.push(Value::String(Text::from(test)));
        }
    }
    row
}

#[test]
fn a_test_that_two_unit_test_targets_list_passes_the_one_target_rule_only_where_both_ignore_it() {
    let words = " are listed by more than one target, ";
    let recorded = row("listing", "a test that two unit test targets list");
    for by in [&[][..], &["alpha"], &["alpha_net"]] {
        let judged = judged_listing(&ignoring(recorded, by, "extra::one"));
        refused_with(INVENTORY_MISMATCH, words)(&judged);
    }
    let judged = judged_listing(&ignoring(recorded, &["alpha", "alpha_net"], "extra::one"));
    refused_with(INVENTORY_MISMATCH, " ignores undeclared tests ")(&judged);
    let reason = str_of(at(at(&judged, "refused"), "reason"));
    assert!(!reason.contains(words), "{reason}");
}

#[test]
fn a_build_for_an_architecture_is_judged_without_its_unbuilt_modules() {
    all("listing", "unbuilt", either);
    let built = at(row("listing", "a listing built for aarch64"), "script");
    let witnesses = at(at(at(at(built, "returns"), "report"), "alpha"), "witnesses");
    assert!(has(at(witnesses, "runnable_modules"), "core"));
    assert!(!has(at(witnesses, "runnable_modules"), "isa::x86"));
}

#[test]
fn each_required_module_and_control_is_runnable() {
    all("listing", "witnesses", either);
}

#[test]
fn a_selection_lies_on_its_lane_s_side_of_the_ignores() {
    all(
        "listing",
        "side",
        refused_with(INVENTORY_MISMATCH, " lists no "),
    );
}

fn mismatch(words: &'static str) -> impl Fn(&Value) {
    refused_with(EXECUTION_MISMATCH, words)
}

#[test]
fn a_run_that_executes_its_listing_returns_the_report_with_its_counts() {
    all("run", "credit", returns);
    all("run", "committed", returns);
}

#[test]
fn each_listed_target_reports_its_summary_and_no_other_target_reports_one() {
    all("run", "summaries", mismatch(""));
}

/// Libtest prints the failed case's captured stdout, which includes the child's outcome and summary, before the
/// parent's summary.
#[test]
fn a_failed_case_that_ran_in_a_child_is_named_in_the_refusal() {
    let row = row("run", "a run of every crate");
    let ended = "test result: ok. 4 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let failed = "\nfailures:\n\n---- core::control stdout ----\n\
         core::control in a fresh child: failed with exit status: 101\nstdout:\n\nrunning 1 test\n\
         test core::control ... FAILED\n\nfailures:\n    core::control\n\n\
         test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 6 filtered out; finished in 0.01s\n\n\
         stderr:\n\n\nfailures:\n    core::control\n\n\
         test result: FAILED. 3 passed; 1 failed; 3 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
    let text = run_text(row)
        .replace(
            &Text::from("test core::control ... ok\n"),
            &Text::from("test core::control ... FAILED\n"),
        )
        .replace(&Text::from(ended), &Text::from(failed));
    let (report, identities) = judged_of(row);
    let summaries = parse_summaries(&text).expect("the red run parses");
    let exit = Integer::from(101u64);
    let judged = written(
        judge_run(report, &identities, &summaries, &exit, true),
        Value::Object,
    );
    let refused = at(&judged, "refused");
    assert_eq!(*at(refused, "code"), Value::Integer(Integer::from(4u64)));
    assert_eq!(
        str_of(at(refused, "reason")),
        "alpha reports failed outcomes ['core::control']"
    );
}

#[test]
fn a_run_s_counts_equal_the_listing_s() {
    all("run", "counts", mismatch(""));
}

#[test]
fn a_run_s_outcome_lines_name_the_identity_s_tests() {
    all("run", "outcomes", mismatch("alpha "));
}

/// The parser credits a standalone `ok` line to the pending case.
#[test]
fn text_that_joins_a_case_s_outcome_refuses_the_run_and_a_whole_line_ahead_of_it_does_not() {
    let row = row("run", "a run of every crate");
    let run = run_text(row);
    let whole = "test core::control ... ok\n";
    let line = "cell: the owner of start 1 has ended with status 0\n";
    let judged = |planted: &str| {
        let text = run.replace(&Text::from(whole), &Text::from(planted));
        assert_ne!(text, run, "premise: the run holds the outcome line");
        let (report, identities) = judged_of(row);
        let summaries = parse_summaries(&text).expect("the planted run parses");
        let exit = integer(at(row, "exit"));
        written(
            judge_run(report, &identities, &summaries, exit, true),
            Value::Object,
        )
    };
    let ahead = judged(&format!("test core::control ... {line}ok\n"));
    assert_eq!(
        ahead,
        *at(row, "script"),
        "a whole line ahead of the outcome"
    );
    let short = "alpha reports 3 executed outcomes for a summary of 4";
    let joined = judged(&format!("test core::control ... {line}okcell: \n"));
    mismatch(short)(&joined);
    let within = judged(&format!("cell: test core::control ... ok\n{line}"));
    mismatch(short)(&within);
}

#[test]
fn a_run_s_exit_code_is_judged_behind_its_targets() {
    all("run", "exit", mismatch(""));
    let short = at(
        row("run", "a target short of a test in a run that exits 101"),
        "script",
    );
    mismatch("beta executed 0 of 1 runnable tests")(short);
}

#[test]
fn a_run_counts_the_tests_it_executed_under_each_required_module() {
    all("run", "witnesses", either);
    let run = at(row("run", "a run of every crate"), "script");
    let witnesses = at(at(at(run, "returns"), "alpha"), "witnesses");
    assert_eq!(
        at(witnesses, "executed_modules"),
        at(witnesses, "runnable_modules")
    );
}

#[test]
fn a_scoped_run_filters_out_every_listed_test_outside_its_selection() {
    all("filter", "filter", either);
    all("filter", "committed", |script| {
        assert_eq!(*at(script, "returns"), Value::Null);
    });
}

/// `sha256sum` gives `abc` the last byte 0xad and the empty text 0x55, and the first bytes 0xba and 0xe3,
/// which would place them in the shares 0 and 2. The names' last bytes are 0xbb, 0x9d, 0xc6, 0xe4 and 0xea.
#[test]
fn a_test_s_share_is_the_last_byte_of_its_digest_modulo_the_count() {
    assert_eq!(["abc", ""].map(|id| share_of(id, 3)), [2, 1]);
    let names = ["a", "b", "c", "d", "e"];
    assert_eq!(names.map(|id| share_of(id, 2)), [1, 1, 0, 0, 0]);
    assert_eq!(names.map(|id| share_of(id, 3)), [1, 1, 0, 0, 0]);
}

const TOOLS: &str = "target/debug/deps/tools-0123456789abcdef";

/// The listing of `tools` in most cases: its runnable tests and its ignored ones. At a count of 2, and of
/// 3, [`FIRST`] is what the share 0 prints and [`SECOND`] what the share 1 prints.
const LISTED: [&[&str]; 2] = [&["a", "b", "c", "e"], &["d"]];
const FIRST: [&str; 3] = ["c ok", "d ignored", "e ok"];
const SECOND: [&str; 2] = ["a ok", "b ok"];

fn running(program: &str) -> String {
    format!("     Running tests/tools.rs ({program})\n\n")
}

/// `ended` writes a line for each of `outcomes`, a name and its word, and a summary line of the counts
/// passed, failed, ignored and filtered out.
fn ended(outcomes: &[&str], [passed, failed, ignored, filtered]: [u8; 4]) -> String {
    let mut text = String::new();
    for outcome in outcomes {
        let (name, word) = outcome.split_once(' ').expect("a name and its word");
        text.push_str(&format!("test {name} ... {word}\n"));
    }
    let status = if failed == 0 { "ok" } else { "FAILED" };
    text.push_str(&format!(
        "\ntest result: {status}. {passed} passed; {failed} failed; {ignored} ignored; 0 measured; \
         {filtered} filtered out; finished in 0.00s\n\n"
    ));
    text
}

/// `call` is what one call of the test program `program` prints.
fn call(program: &str, outcomes: &[&str], counts: [u8; 4]) -> String {
    running(program) + &ended(outcomes, counts)
}

/// `other` is one whole call of the target `other`, whose one test has the name of a test of `tools`.
fn other() -> String {
    call("target/debug/deps/other-00ff", &["a ok"], [1, 0, 0, 0])
}

/// `report_of` is the report of the listing that holds `tools` with the tests `listed` and `other`.
fn report_of(listed: [&[&str]; 2]) -> Value {
    let [runnable, ignored] = listed.map(<[&str]>::len);
    let report = format!(
        r#"{{"tools": {{"listed": {}, "runnable": {runnable}, "declared_ignored": {ignored}}},
            "other": {{"listed": 1, "runnable": 1, "declared_ignored": 0}}}}"#,
        runnable + ignored
    );
    json::parse(&report).expect("the report is JSON")
}

/// `judged_in_shares` judges `run` against that listing and returns the report, or a refusal's code,
/// reason and report. With no `count` it leaves the join out.
fn judged_in_shares(
    listed: [&[&str]; 2],
    run: &str,
    count: Option<usize>,
    exit: u8,
) -> Result<Value, (i32, String, Value)> {
    let report = report_of(listed);
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let identity = |[runnable, ignored]: [&[&str]; 2]| Identity {
        runnable: names(runnable),
        ignored: names(ignored),
    };
    let identities = vec![
        ("tools".to_owned(), identity(listed)),
        ("other".to_owned(), identity([&["a"], &[]])),
    ];
    let run = Text::from(run);
    let parsed = parse_summaries(&run).expect("the run's text parses");
    let joined = match count {
        Some(count) => join_shares(object(&report), &identities, &run, parsed, ("tools", count)),
        None => Ok(parsed),
    };
    let exit = Integer::from(u64::from(exit));
    joined
        .and_then(|joined| judge_run(object(&report).clone(), &identities, &joined, &exit, true))
        .map(Value::Object)
        .map_err(|Reported { error, report }| match error {
            Error::Refused(refusal) => {
                let reason = refusal.reason().to_string();
                (refusal.code(), reason, Value::Object(report))
            }
            Error::Fault(words) => panic!("a fault: {words}"),
        })
}

/// Each row is a run that is no one whole run of the target, with the count of its shares and the reason
/// of the join, whose refusal carries the listing's report as it stands. Where a row changes one thing
/// alone, the rest of it is the credited pair. The join counts a target with no line of its own, or with
/// a `Running` line alone, as one of 0 summaries: the run judge would name an earlier target of the
/// report ahead of it. `z` is no listed test, and the last byte of its digest,
/// 0x06, places it in the share 0.
#[test]
fn a_run_whose_shares_are_no_partition_of_the_listing_is_refused() {
    const REBUILT: &str = "target/debug/deps/tools-fedcba9876543210";
    let first = call(TOOLS, &FIRST, [2, 0, 1, 2]);
    let second = call(TOOLS, &SECOND, [2, 0, 0, 3]);
    let [head, rebuilt] = [TOOLS, REBUILT].map(running);
    let [half, rest] = [ended(&FIRST, [2, 0, 1, 2]), ended(&SECOND, [2, 0, 0, 3])];
    let share = |outcomes: &[&str], counts| call(TOOLS, outcomes, counts);
    let alone = share(&["a ok"], [1, 0, 0, 3]);
    let programs = ": the programs 'target/debug/deps/tools-0123456789abcdef' and \
                    'target/debug/deps/tools-fedcba9876543210' are both started for one target";
    let [spaced, other_spaced] = ["one", "two"].map(|top| format!("/{top} (x)/deps/tools-00aa"));
    let paths =
        format!(": the programs '{spaced}' and '{other_spaced}' are both started for one target");
    let headed = |header: &str, body: &str| format!("     Running {header}\n\n{body}");
    let stray = headed("tests/other suite.rs (alt/tools-bb)", "");
    let unnamed = ": the line 'Running tests/other suite.rs (alt/tools-bb)' names no target";
    let opened = |share: &str| format!(": {share} does not open at one `Running` line of its own");
    let [none, one, of_three] = ["share 0 of 2", "share 1 of 2", "share 0 of 3"].map(opened);
    let rows = [
        // The count of the calls, their programs and their `Running` lines.
        (String::new(), 2, " produced 0 summaries for 2 shares"),
        (head.clone(), 2, " produced 0 summaries for 2 shares"),
        (first.clone(), 2, " produced 1 summaries for 2 shares"),
        (
            format!("{first}{second}{second}"),
            2,
            " produced 3 summaries for 2 shares",
        ),
        (format!("{first}{rebuilt}{rest}"), 2, programs),
        (format!("{head}{rebuilt}{half}{rest}"), 2, programs),
        (format!("{first}{second}{rebuilt}"), 2, programs),
        (
            call(&spaced, &FIRST, [2, 0, 1, 2]) + &call(&other_spaced, &SECOND, [2, 0, 0, 3]),
            2,
            paths.as_str(),
        ),
        (
            headed("(case).rs (dep/tools-aa)", &half)
                + &headed("t.rs (case).rs (dep/tools-aa)", &rest),
            2,
            ": the programs 'dep/tools-aa' and 'case).rs (dep/tools-aa' are both started for one \
             target",
        ),
        (
            head.clone() + &headed("tests/other suite.rs (alt/tools-bb)", &half) + &second,
            2,
            unnamed,
        ),
        // The line stands under no target here, and under another target in the next row.
        (stray.clone() + &first + &second, 2, unnamed),
        (other() + &stray + &first + &second, 2, unnamed),
        (format!("{first}{rest}"), 2, one.as_str()),
        (format!("{head}{first}{second}"), 2, none.as_str()),
        (format!("{head}{head}{half}{rest}"), 2, none.as_str()),
        (
            format!("{head}{first}{second}{}", ended(&[], [0, 0, 0, 5])),
            3,
            of_three.as_str(),
        ),
        (
            format!(
                "{first}{head}test a ... ok\n{head}{}",
                ended(&["b ok"], [2, 0, 0, 3])
            ),
            2,
            one.as_str(),
        ),
        (
            format!(
                "{first}test a ... ok\n{head}{}",
                ended(&["b ok"], [2, 0, 0, 3])
            ),
            2,
            one.as_str(),
        ),
        (
            format!("{first}{second}{head}"),
            2,
            " has 3 `Running` lines for 2 shares",
        ),
        // Which tests have an outcome, and in which share.
        (
            format!("{first}{first}"),
            2,
            ": no share holds an outcome of 'a', a test of share 1 of 2",
        ),
        (
            format!("{first}{alone}"),
            2,
            ": no share holds an outcome of 'b', a test of share 1 of 2",
        ),
        (
            format!("{first}{alone}test b ... ok\n"),
            2,
            ": no share holds an outcome of 'b', a test of share 1 of 2",
        ),
        (
            first.clone() + &share(&["a ok", "b ok", "c ok"], [3, 0, 0, 2]),
            2,
            ": share 0 of 2 and share 1 of 2 each hold an outcome of 'c'",
        ),
        (
            first.clone() + &share(&["a ok", "b ok", "b ok"], [3, 0, 0, 2]),
            2,
            ": share 1 of 2 holds two outcomes of 'b'",
        ),
        (
            share(&["b ok", "c ok", "d ignored", "e ok"], [3, 0, 1, 1])
                + &share(&["a ok"], [1, 0, 0, 4]),
            2,
            ": share 0 of 2 holds an outcome of 'b', a test of share 1 of 2",
        ),
        (
            share(&["a ok", "d ignored", "e ok"], [2, 0, 1, 2])
                + &share(&["b ok", "c ok"], [2, 0, 0, 3]),
            2,
            ": share 0 of 2 holds an outcome of 'a', a test of share 1 of 2",
        ),
        (
            format!("{second}{first}"),
            2,
            ": share 0 of 2 holds an outcome of 'a', a test of share 1 of 2",
        ),
        (
            share(&["c ok", "d ignored", "e ok", "z ok"], [3, 0, 1, 1]) + &second,
            2,
            ": share 0 of 2 holds an outcome of 'z', which --list lacks",
        ),
        (
            share(&["c ok", "e ok"], [2, 0, 0, 3]) + &second,
            2,
            ": share 0 of 2 lacks its ignored test 'd'",
        ),
        // Each summary line's own counts, the last three wrong in opposite directions.
        (
            first.clone() + &share(&SECOND, [2, 0, 0, 2]),
            2,
            ": share 1 of 2 counts 2 tests filtered out, expected 3",
        ),
        (
            share(&FIRST, [3, 0, 1, 2]) + &share(&SECOND, [1, 0, 0, 3]),
            2,
            ": share 0 of 2 counts 3 tests passed, expected 2",
        ),
        (
            share(&FIRST, [2, 0, 0, 2]) + &share(&SECOND, [2, 0, 1, 3]),
            2,
            ": share 0 of 2 counts 0 tests ignored, expected 1",
        ),
        (
            share(&FIRST, [2, 1, 1, 2]) + &share(&["a ok", "b FAILED"], [1, 0, 0, 3]),
            2,
            ": share 0 of 2 counts 1 tests failed, expected 0",
        ),
        (
            format!("{first}{second}{}", share(&[], [0, 0, 0, 5])),
            3,
            ": share 2 of 3 holds no test",
        ),
    ];
    for (run, count, reason) in rows {
        let found = judged_in_shares(LISTED, &format!("{}{run}", other()), Some(count), 0);
        let refused = (4, format!("tools{reason}"), report_of(LISTED));
        assert_eq!(found, Err(refused), "{run}");
    }
}

/// The join leaves each of these to the run judge: the refusal is the one that the same outcomes draw as
/// one whole run, its report with the run's counts among it. The runs hold a failed test, a runnable and
/// an ignored test that changed places, an exit status above 0, an outcome of each verdict behind the
/// last summary line and a second summary line of the target outside the shares.
#[test]
fn a_partition_of_the_listing_is_refused_by_the_reason_of_one_whole_run() {
    let first = call(TOOLS, &FIRST, [2, 0, 1, 2]);
    let second = call(TOOLS, &SECOND, [2, 0, 0, 3]);
    let halves = format!("{first}{second}");
    let all = |outcomes: [&str; 5], counts| call(TOOLS, &outcomes, counts);
    let whole = all(["a ok", "b ok", "c ok", "d ignored", "e ok"], [4, 0, 1, 0]);
    let failed = all(
        ["a ok", "b FAILED", "c ok", "d ignored", "e ok"],
        [3, 1, 1, 0],
    );
    let swapped = all(["a ok", "b ok", "c ok", "d ok", "e ignored"], [4, 0, 1, 0]);
    let twice = other() + &call("target/debug/deps/other-00ff", &[], [0; 4]);
    let behind = |run: &str, word: &str| format!("{run}test b ... {word}\n{}", other());
    for (run, whole, exit, reason) in [
        (
            first.clone() + &call(TOOLS, &["a ok", "b FAILED"], [1, 1, 0, 3]) + &other(),
            failed + &other(),
            101,
            "tools failed 1 tests",
        ),
        (
            call(TOOLS, &["c ok", "d ok", "e ignored"], [2, 0, 1, 2]) + &second + &other(),
            swapped + &other(),
            0,
            "tools executed tests outside the listing ['d']",
        ),
        (
            halves.clone() + &other(),
            whole.clone() + &other(),
            101,
            "the run exited 101",
        ),
        (
            behind(&halves, "ok"),
            behind(&whole, "ok"),
            0,
            "tools reports 5 executed outcomes for a summary of 4",
        ),
        (
            behind(&halves, "FAILED"),
            behind(&whole, "FAILED"),
            0,
            "tools reports failed outcomes ['b']",
        ),
        (
            behind(&halves, "ignored"),
            behind(&whole, "ignored"),
            0,
            "tools reports 2 ignored outcomes for a summary of 1",
        ),
        (
            halves.clone() + &twice,
            whole + &twice,
            0,
            "other produced 2 summaries",
        ),
    ] {
        let refused = judged_in_shares(LISTED, &whole, None, exit);
        let (code, found, _) = refused.as_ref().expect_err("the whole run is refused");
        assert_eq!((*code, found.as_str()), (4, reason));
        let found = judged_in_shares(LISTED, &run, Some(2), exit);
        assert_eq!(found, refused, "{run}");
    }
}

/// The target `other` runs between the two shares and stays outside the join.
#[test]
fn a_run_in_two_shares_has_the_report_of_one_whole_run() {
    let other = other();
    let whole = ["a ok", "b ok", "c ok", "d ignored", "e ok"];
    let whole = format!("{}{other}", call(TOOLS, &whole, [4, 0, 1, 0]));
    let first = call(TOOLS, &FIRST, [2, 0, 1, 2]);
    let second = call(TOOLS, &SECOND, [2, 0, 0, 3]);
    let report = judged_in_shares(LISTED, &whole, None, 0);
    assert!(report.is_ok(), "{report:?}");
    let halves = format!("{first}{other}{second}");
    assert_eq!(judged_in_shares(LISTED, &halves, Some(2), 0), report);
    let (code, reason, _) =
        judged_in_shares(LISTED, &halves, None, 0).expect_err("a run with no word is refused");
    assert_eq!((code, reason.as_str()), (4, "tools produced 2 summaries"));
}

/// At a count of 3 the last byte of the digest of `abc`, 0xad, places it in the share 2, and at a count
/// of 2 in the share 1. Of the two refused runs, the first swaps the second and the third call of the
/// credited one, and the third call of the second is another program's.
#[test]
fn a_run_in_three_shares_is_judged_by_the_count_of_three() {
    let listed: [&[&str]; 2] = [&["a", "abc", "c"], &[]];
    let share = |program: &str, outcome: &str| call(program, &[outcome], [1, 0, 0, 2]);
    let run =
        |second: &str, third: &str| format!("{}{second}{third}{}", share(TOOLS, "c ok"), other());
    let [a, abc] = ["a ok", "abc ok"].map(|outcome| share(TOOLS, outcome));
    let whole = call(TOOLS, &["a ok", "abc ok", "c ok"], [3, 0, 0, 0]) + &other();
    let report = judged_in_shares(listed, &whole, None, 0);
    assert!(report.is_ok(), "{report:?}");
    let judged = |second: &str, third: &str| {
        judged_in_shares(listed, &run(second, third), Some(3), 0)
            .map_err(|(code, reason, _)| (code, reason))
    };
    assert_eq!(judged(&a, &abc), report.map_err(|_| unreachable!()));
    let reason = "tools: share 2 of 3 holds an outcome of 'a', a test of share 1 of 3";
    assert_eq!(judged(&abc, &a), Err((4, reason.to_owned())));
    let rebuilt = share("target/debug/deps/tools-fedcba9876543210", "abc ok");
    let (code, reason) = judged(&a, &rebuilt).expect_err("a third program is refused");
    assert_eq!(code, 4);
    assert!(
        reason.ends_with(" are both started for one target"),
        "{reason}"
    );
}

#[test]
fn a_loom_run_holds_one_summary_of_the_module_s_binary() {
    all("loom", "committed", returns);
    all("loom", "loom", either);
    let words = "a loom run needs one summary from alpha, found ";
    let refused = rows("loom")
        .iter()
        .filter(|row| str_of(at(row, "rule")) == "loom" && has(at(row, "script"), "refused"));
    for row in refused {
        mismatch(words)(at(row, "script"));
    }
}

#[test]
fn a_sweep_that_runs_each_seed_once_in_order_returns_the_executions_of_every_seed() {
    all("sweep", "credit", returns);
    all("sweep", "committed", returns);
    let swept = at(row("sweep", "a sweep of the committed kernels"), "script");
    let counts = at(at(swept, "returns"), "kestrike");
    assert_eq!(*at(counts, "seeds"), Value::Integer(Integer::from(64u64)));
    assert_eq!(
        *at(counts, "executed"),
        Value::Integer(Integer::from(192u64))
    );
}

#[test]
fn a_sweep_s_seeds_run_from_zero_to_the_declared_count() {
    all("sweep", "seeds", either);
}

#[test]
fn a_sweep_stops_at_an_unsupported_operation_or_a_failing_seed() {
    all("sweep", "markers", either);
    let named = row(
        "sweep",
        "a failing seed line that names an unsupported operation",
    );
    refused_with(TOOL_FAILURE, "the interpreter met an FAILING SEED: 7")(at(named, "script"));
}

#[test]
fn each_seed_of_a_sweep_is_judged_as_one_run_of_the_selection() {
    all("sweep", "blocks", mismatch(""));
    all("sweep", "exit", mismatch(""));
}

#[test]
fn a_sweep_s_report_holds_the_modules_its_seeds_executed() {
    all("sweep", "witnesses", either);
    let refused = at(
        row("sweep", "witnesses in the refusal of the second seed"),
        "script",
    );
    let report = at(at(refused, "refused"), "report");
    assert!(has(
        at(at(report, "alpha"), "witnesses"),
        "executed_modules"
    ));
    let first = at(
        row("sweep", "witnesses in the refusal of the first seed's run"),
        "script",
    );
    let report = at(at(first, "refused"), "report");
    assert!(!has(
        at(at(report, "alpha"), "witnesses"),
        "executed_modules"
    ));
}

/// The fault of each row of the rule `shape` but one, as `table|row|sentence`. The row's recorded
/// result is a raised exception, or a value or a refusal from which the row states the difference.
const FAULTS: &str = r"listing|a loom judgment of an inventory that is a list|the inventory is no object
listing|a loom judgment without the loom cfg|the inventory holds no loom
listing|a loom module without tests|loom module a_model holds no tests
listing|a loom module without a target|loom module a_model holds no target
listing|a loom module before its ignores are declared|loom module a_model holds no ignored
listing|an ordinary judgment without the ordinary cfg|the inventory holds no ordinary
listing|a crate before its ignores are declared|crate alpha holds no ignored
listing|a crate that is null|crate beta is no object
listing|required witnesses without modules|the required entry of alpha_net holds no modules
listing|a target's ignores that are a number|the ignores of alpha are no list of strings
listing|unit test targets that are null|the unit_tests of crate alpha are no list of strings
listing|an entry whose ignores are a list|the entry's ignored map is no object
listing|an asan judgment without the asan entry|the inventory holds no asan
listing|a miri judgment without the miri cfg|the inventory holds no miri
listing|a miri target that is a list|the miri target is no string
listing|the miri cfg before its ignores are declared|the miri cfg holds no ignored
listing|a cfg outside the scoped cfgs|no scoped cfg is named miri
listing|a qemu entry without a crate|the qemu entry holds no crate
listing|a lane the inventory lacks|the inventory holds no qualified lane lane-absent
listing|a fuzz lane|qualified lane fuzz-smoke holds no crate
listing|a lane whose crate the inventory lacks|the inventory holds no crate zeta
listing|a loom module whose tests are a string|the tests of loom module a_model are no list of strings
listing|a loom module whose name holds a lone surrogate|the name '\ud800' holds a lone surrogate, which no identity or summary names
listing|the committed fuzz lane fuzz-smoke|qualified lane fuzz-smoke holds no crate
listing|the committed fuzz lane fuzz|qualified lane fuzz holds no crate
run|counts that are a list|the report's entry of alpha is no object
run|counts without a runnable count|the report's entry of alpha holds no runnable
run|counts without a declared_ignored count|the report's entry of alpha holds no declared_ignored
run|a target the identities lack|the identities name no target alpha
run|witnesses without runnable_modules|the witnesses entry of alpha holds no runnable_modules
run|witnesses that are null|the witnesses entry of alpha is no object
run|runnable_modules that are a number|the runnable_modules of alpha name no modules
run|runnable_modules that hold a null|the runnable_modules of alpha are no list of strings
run|a runnable count that is a float|the runnable count of alpha is no integer
run|a declared_ignored count that is false|the declared_ignored count of alpha is no integer
run|a passed count of 4300 digits beside a failed test|the passed and failed counts of alpha sum past 4300 digits
filter|filter counts without a selected count|the report's entry of alpha holds no selected
filter|filter counts without a filtered count|the report's entry of alpha holds no filtered
filter|filter counts that are a list|the report's entry of alpha is no object
filter|a listed count that is a string|the listed count of alpha is no integer
filter|a filtered count that is a float|the filtered count of alpha is no integer
loom|a target that is a number|the target of a_model is no string
loom|a report without the module|the report holds no module b_model
loom|a module's counts without a target|the report's entry of a_model holds no target
loom|a module's counts that are null|the report's entry of a_model is no object
loom|a target that is a list|the target of a_model is no string
loom|a module named by a lone surrogate|the name '\ud800' holds a lone surrogate, which no identity or summary names
sweep|a sweep of an empty report|the report names no target
sweep|a sweep of counts that are a list|the report's entry of alpha is no object
sweep|a sweep of counts that are a number|the report's entry of alpha is no object
sweep|no seed run on counts that are a list|the report's entry of alpha is no object
sweep|a sweep of a target the identities lack|the identities name no target alpha
sweep|a seed of 4301 digits|a seed of the run reads as no integer: a string of 4301 digits passes the limit of 4300 for integer conversion";

/// The row of the rule `shape` for which the judge returns a refusal.
const UNBUILT_SEEDS: &str = "a declared count of seeds past the size of a list";

#[test]
fn a_value_the_judge_cannot_read_is_a_fault() {
    let mut faulted = 0;
    for line in FAULTS.lines() {
        let [table, name, sentence] = line.split('|').collect::<Vec<_>>()[..] else {
            panic!("a table, a row and a sentence, not {line}");
        };
        let row = row(table, name);
        assert_eq!(str_of(at(row, "rule")), "shape", "{name}");
        let script = at(row, "script");
        assert_eq!(
            has(script, "raised"),
            !has(row, "stated"),
            "the row {name} of {table} states each difference from a result the script computes"
        );
        let mut fault = Object::new();
        fault.insert("fault", string(sentence));
        assert_eq!(judged(table, row), Value::Object(fault), "{name}");
        faulted += 1;
    }
    let shaped: usize = TABLES.iter().map(|table| count(table, "shape")).sum();
    assert_eq!(faulted + 1, shaped);
}

/// The declared seed count exceeds the interpreter's list-length limit, so the script raises
/// `OverflowError` when it builds the declared seeds; `judge_sweep` compares seed by seed and refuses
/// the three seeds the run names.
#[test]
fn a_declared_count_of_seeds_of_any_size_is_compared_with_the_run_s_seeds() {
    let row = row("sweep", UNBUILT_SEEDS);
    assert!(has(row, "stated"));
    assert_eq!(str_of(at(at(row, "script"), "raised")), "OverflowError");
    let found = judged("sweep", row);
    let reason = "the run covered seeds [0, 1, 2]..[0, 1, 2] (3), declared 0..1000000000000000000000000000000";
    refused_with(EXECUTION_MISMATCH, reason)(&found);
    let (report, _) = judged_of(row);
    assert_eq!(*at(at(&found, "refused"), "report"), Value::Object(report));
}

/// The `stated` rows cover how the script handles a string's characters as test names, a float or a
/// boolean as a count, a number as a target, a sum past the digits it writes, and a key that holds a
/// lone surrogate: it computes a result for each of them.
#[test]
fn each_stated_row_records_a_result_that_the_script_computed() {
    let mut stated = 0;
    for table in TABLES {
        for row in rows(table).iter().filter(|row| has(row, "stated")) {
            let (name, script) = (str_of(at(row, "name")), at(row, "script"));
            assert_eq!(str_of(at(row, "rule")), "shape", "{name}");
            assert_eq!(
                has(script, "raised"),
                name == UNBUILT_SEEDS,
                "the row {name} of {table}"
            );
            stated += 1;
        }
    }
    assert_eq!(stated, 9);
    let unwritten = row("run", "a passed count of 4300 digits beside a failed test");
    let refused = at(at(unwritten, "script"), "refused");
    assert_eq!(str_of(at(refused, "reason")), "alpha failed 1 tests");
    assert!(has(at(refused, "report"), "unwritable"));
}

#[test]
fn each_scoped_and_each_interpreter_cfg_names_an_entry_of_the_committed_inventory() {
    let declared = at(at(&RECORDED, "inventories"), "declared");
    for (cfg, entry) in SCOPED.iter().chain(&MIRI_SELECTIONS) {
        assert!(
            !array(at(at(declared, entry), "tests")).is_empty(),
            "the cfg {cfg} selects the tests of {entry}"
        );
    }
}

const HEAD: &str = "{\"commit\": \"9b4b27093594c736dec9849eda09630fd5558b7d\", \
    \"interpreter\": \"CPython 3.9.25\", \"architecture\": \"aarch64\", \
    \"command\": [\"python3\", \"-I\", \"-B\", \"-c\", \"<program>\", \
    \"9b4b27093594c736dec9849eda09630fd5558b7d\"], \
    \"loaded\": [{\"path\": \"scripts/select-tests.py\", \
    \"blob\": \"84629a5c5fe63e1706d18a49f043febe83d628e3\"}, \
    {\"path\": \"scripts/test-inventory.json\", \
    \"blob\": \"b584529387e636d55aaaa4bd55920a80e2777327\"}, \
    {\"path\": \"scripts/test-registry.json\", \
    \"blob\": \"ebb4c627ebae623cd59336bcc70fc7532ed17f5a\"}, \
    {\"path\": \"verification/obligations.json\", \
    \"blob\": \"681bb4b3a4fdf4e0118c9a423050664ba70c7b17\"}], \
    \"program\": \"c2428b159de3e2107dc547d1ae4bcd42427899418de67d8f91766aa9a6a184ce\"}";

#[test]
fn the_head_pins_the_commit_the_interpreter_the_machine_each_blob_and_the_program() {
    use sha2::{Digest, Sha256};
    let Value::Object(head) = at(&RECORDED, "recorded") else {
        panic!("the head is a map");
    };
    let program = Sha256::digest(str_of(at(at(&RECORDED, "recorded"), "program")).as_bytes());
    let mut pinned = head.clone();
    pinned.insert(
        "program",
        Value::String(Text::from(crate::python::hex(&program))),
    );
    assert_eq!(json::line(&Value::Object(pinned)), HEAD);
}
