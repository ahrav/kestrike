//! The cases hold the registry rules to a small registry and its edits, and the committed registry to
//! the controls the obligation catalog cites.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::{
    Pinned, blocked_cases, check_entries, counted, declared_cases, entry, mark_blocked, outcome,
    runner_cases, shard_cases,
};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::quint_check::{Case, CaseFields, Command, Expected};

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn get<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("a member {key}")),
        other => panic!("an object, not {other:?}"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a UTF-8 text"),
        other => panic!("a text, not {other:?}"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn parsed(content: &str) -> Value {
    json::parse_unique(content).unwrap_or_else(|error| panic!("{content}: {error}"))
}

/// The runner's five cases, one of each form a registry entry takes: a typecheck, a simulation of an
/// invariant, a passing check of an invariant, a violated temporal property and a passing one.
const NAMES: [&str; 5] = [
    "typecheck",
    "simulation",
    "safety",
    "broken-progress",
    "detect-progress",
];
const TESTS: &str =
    r#"["typecheck", "simulation", "safety", "broken-progress", "detect-progress"]"#;
const BLOCKED: &str = r#"{"detect-progress": "AQ-15"}"#;
const PINS: &str = r#"{"typecheck": {"outcome": "ok"}, "simulation": {"outcome": "ok"}, "safety": {"outcome": "ok safety", "distinct": 7}, "broken-progress": {"outcome": "violation progress"}, "detect-progress": {"outcome": "ok progress", "distinct": 1}}"#;

fn case(name: &str) -> Case {
    let mut fields = CaseFields::new(name);
    let (invariant, temporal) = (Some("safety".to_owned()), Some("progress".to_owned()));
    match name {
        "typecheck" => fields.command = Command::Typecheck,
        "simulation" => (fields.command, fields.invariant) = (Command::Simulate, invariant),
        "safety" => fields.invariant = invariant,
        "broken-progress" => {
            (fields.temporal, fields.expected) = (temporal, Expected::Violation);
        }
        _ => fields.temporal = temporal,
    }
    Case::try_from(fields).expect("the case validates")
}

fn cases(names: &[&str]) -> Vec<Case> {
    names.iter().map(|name| case(name)).collect()
}

/// A registry with a member for each JSON text given.
fn registry(tests: Option<&str>, blocked: Option<&str>, pins: Option<&str>) -> Object {
    let mut registry = Object::new();
    for (member, value) in [("tests", tests), ("blocked", blocked), ("cases", pins)] {
        if let Some(value) = value {
            registry.insert(member, parsed(value));
        }
    }
    registry
}

fn named<'c>(cases: impl IntoIterator<Item = &'c Case>) -> Vec<&'c str> {
    cases
        .into_iter()
        .map(|case| case.fields().name.as_str())
        .collect()
}

/// How a rule ended: the reason of a tool failure, or the text of a missing member or of a member of
/// another type.
#[derive(Debug, PartialEq)]
enum End {
    Refused(String),
    Key(String),
    Type(String),
}

fn ended<T: std::fmt::Debug>(found: Result<T, Error>) -> End {
    match found.expect_err("an error") {
        Error::Refusal(refusal) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{refusal:?}");
            End::Refused(refusal.reason().to_owned())
        }
        Error::Key(text) => End::Key(text),
        Error::Type(text) => End::Type(text),
        other => panic!("another class: {other:?}"),
    }
}

fn refused(reason: &str) -> End {
    End::Refused(reason.to_owned())
}

fn declared(registry: &Object, pinned: Pinned) -> Result<Vec<String>, Error> {
    let cases = cases(&NAMES);
    let declared = declared_cases(registry, &cases, pinned)?;
    let names = named(declared.as_slice());
    Ok(names.into_iter().map(str::to_owned).collect())
}

/// `outcome` writes the property of a TLC case alone, and `entry` copies any count it is given but a
/// null.
#[test]
fn an_entry_restates_its_case_s_outcome_and_a_passing_check_s_count() {
    for (name, wanted, counts) in [
        ("typecheck", "ok", false),
        ("simulation", "ok", false),
        ("safety", "ok safety", true),
        ("broken-progress", "violation progress", false),
        ("detect-progress", "ok progress", true),
    ] {
        let case = case(name);
        assert_eq!(
            (outcome(&case).as_str(), counted(&case)),
            (wanted, counts),
            "{name}"
        );
        let written = |distinct: Option<&str>| {
            let distinct = distinct.map(parsed);
            json::line(&Value::Object(entry(&case, distinct.as_ref())))
        };
        let bare = format!(r#"{{"outcome": "{wanted}"}}"#);
        assert_eq!((written(None), written(Some("null"))), (bare.clone(), bare));
        for count in ["7", "0", "false"] {
            let pinned = format!(r#"{{"outcome": "{wanted}", "distinct": {count}}}"#);
            assert_eq!(written(Some(count)), pinned);
        }
    }
    let mut fields = case("detect-progress").fields().clone();
    fields.invariant = Some(String::new());
    let empty = Case::try_from(fields).expect("an empty invariant is unset");
    assert_eq!(outcome(&empty), "ok progress");
    let mut fields = case("typecheck").fields().clone();
    fields.expected = Expected::Violation;
    let failing = Case::try_from(fields).expect("the case validates");
    assert_eq!(
        (outcome(&failing).as_str(), counted(&failing)),
        ("violation", false)
    );
}

#[test]
fn a_name_the_runner_declares_twice_is_a_tool_failure_ahead_of_the_registry() {
    let once = cases(&NAMES);
    assert_eq!(named(runner_cases(&once).unwrap().as_slice()), NAMES);
    assert!(runner_cases(&[]).unwrap().as_slice().is_empty());
    let twice = cases(&[
        "typecheck",
        "safety",
        "simulation",
        "typecheck",
        "safety",
        "safety",
    ]);
    let reason = refused("the runner declares ['safety', 'typecheck'] more than once");
    assert_eq!(ended(runner_cases(&twice)), reason);
    let empty = Object::new();
    assert_eq!(
        ended(declared_cases(&empty, &twice, Pinned::Checked)),
        reason
    );
}

/// `tests` lists the names in any order, or holds them as the keys of an object whose values count
/// them.
#[test]
fn a_declaration_of_the_runner_s_names_gives_its_cases_in_the_runner_s_order() {
    let counts = |count: &str| {
        let members = NAMES.map(|name| format!("\"{name}\": {count}"));
        format!("{{{}}}", members.join(", "))
    };
    let reversed = r#"["detect-progress", "broken-progress", "safety", "simulation", "typecheck"]"#;
    for tests in [TESTS, reversed, &counts("1"), &counts("0"), &counts("true")] {
        for blocked in [Some(BLOCKED), Some("{}"), None] {
            let registry = registry(Some(tests), blocked, Some(PINS));
            assert_eq!(
                declared(&registry, Pinned::Checked).unwrap(),
                NAMES,
                "{tests}"
            );
        }
    }
    let large = PINS.replace(
        r#""distinct": 7"#,
        &format!(r#""distinct": 1{}"#, "0".repeat(30)),
    );
    let large = registry(Some(TESTS), None, Some(&large));
    assert_eq!(declared(&large, Pinned::Checked).unwrap(), NAMES);
    for pins in [None, Some("null"), Some("{}")] {
        let unpinned = registry(Some(TESTS), Some(BLOCKED), pins);
        assert_eq!(declared(&unpinned, Pinned::Unchecked).unwrap(), NAMES);
    }
    let nothing = registry(Some("[]"), None, Some("{}"));
    let none = declared_cases(&nothing, &[], Pinned::Checked).unwrap();
    assert!(none.as_slice().is_empty());
}

/// Of two breaches the first in this order ends the check: a repeated name, a name that one side
/// alone holds, the blocked mapping, the pins.
#[test]
fn a_declaration_that_repeats_adds_or_omits_a_name_is_a_tool_failure() {
    let repeats = "the declaration names ['safety', 'typecheck'] more than once";
    let differs =
        "the declaration names ['another', 'extra'] the runner lacks and omits ['safety']";
    for (tests, blocked, pins, reason) in [
        (
            r#"["typecheck", "simulation", "safety", "broken-progress", "detect-progress", "safety", "typecheck", "extra"]"#,
            "null",
            "null",
            repeats,
        ),
        (
            r#"{"typecheck": 2, "simulation": 1, "safety": 1.5, "broken-progress": 1, "detect-progress": 1}"#,
            BLOCKED,
            PINS,
            repeats,
        ),
        (
            r#"["typecheck", "simulation", "broken-progress", "detect-progress", "extra", "another"]"#,
            "null",
            "null",
            differs,
        ),
        (
            r#"["typecheck", "simulation", "safety", "broken-progress", "detect-progress", "\u0378"]"#,
            BLOCKED,
            PINS,
            "the declaration names ['\u{378}'] the runner lacks and omits []",
        ),
        (
            TESTS,
            r#"{"absent": "AQ-15"}"#,
            "null",
            "the blocked mapping names an undeclared case or empty gate",
        ),
    ] {
        let registry = registry(Some(tests), Some(blocked), Some(pins));
        assert_eq!(ended(declared(&registry, Pinned::Checked)), refused(reason));
        assert_eq!(
            ended(declared(&registry, Pinned::Unchecked)),
            refused(reason)
        );
    }
}

#[test]
fn a_declaration_of_another_type_is_a_key_or_a_type_error() {
    let absent = End::Key("'tests'".into());
    let missing = registry(None, Some(BLOCKED), Some(PINS));
    assert_eq!(ended(declared(&missing, Pinned::Checked)), absent);
    assert_eq!(ended(blocked_cases(&missing)), absent);
    let typed =
        |name: &str| format!("the declaration's tests are of type {name}, not a list of names");
    let holds = |shown: &str| format!("the declaration's tests hold {shown}, which is no name");
    for (tests, reason) in [
        (r#""detect-progress""#, typed("str")),
        ("7", typed("int")),
        ("7.5", typed("float")),
        ("true", typed("bool")),
        ("null", typed("NoneType")),
        (r#"["safety", 1, null]"#, holds("1")),
        (r#"["safety", null]"#, holds("None")),
        (r#"["safety", {}]"#, holds("{}")),
        (r#"["safety", ["safety"]]"#, holds("['safety']")),
    ] {
        let registry = registry(Some(tests), Some(BLOCKED), Some(PINS));
        let reason = End::Type(reason);
        assert_eq!(ended(declared(&registry, Pinned::Checked)), reason);
        assert_eq!(ended(blocked_cases(&registry)), reason);
    }
    for (count, class) in [
        ("\"1\"", "str"),
        ("null", "NoneType"),
        ("[]", "list"),
        ("{}", "dict"),
    ] {
        let tests = format!(r#"{{"typecheck": 2, "safety": {count}, "simulation": null}}"#);
        let registry = registry(Some(&tests), None, Some(PINS));
        let reason = format!("'>' not supported between instances of '{class}' and 'int'");
        assert_eq!(
            ended(declared(&registry, Pinned::Checked)),
            End::Type(reason)
        );
    }
}

/// Each pair replaces the first text of the pins with the second. An entry is held to its form, its
/// outcome, the presence of its count, its members and its count, in that order.
#[test]
fn a_cases_map_off_the_runner_s_names_outcomes_or_counts_is_a_tool_failure() {
    let own = cases(&NAMES);
    let own = runner_cases(&own).unwrap();
    assert_eq!(check_entries(Some(&parsed(PINS)), &own).unwrap(), ());
    let safety = r#""safety": {"outcome": "ok safety", "distinct": 7}"#;
    let typecheck = r#""typecheck": {"outcome": "ok"}"#;
    let broken = r#""outcome": "violation progress""#;
    let count = r#""distinct": 7"#;
    for (from, to, reason) in [
        (
            safety,
            r#""extra": {"outcome": "ok"}, "another": {}"#,
            "the registry's cases omit ['safety'] and add ['another', 'extra']",
        ),
        (
            typecheck,
            r#""typecheck": {"outcome": "ok"}, "extra": {"outcome": "ok"}"#,
            "the registry's cases omit [] and add ['extra']",
        ),
        (
            typecheck,
            r#""typecheck": {"outcome": "ok", "note": 1}"#,
            "typecheck: the registry entry {'outcome': 'ok', 'note': 1} holds fields other than its \
             outcome and count",
        ),
        (
            typecheck,
            r#""typecheck": ["ok"]"#,
            "typecheck: the registry entry ['ok'] is not a mapping",
        ),
        (
            typecheck,
            r#""typecheck": {"distinct": 7}"#,
            "typecheck: the registry declares outcome None, the runner 'ok'",
        ),
        (
            typecheck,
            r#""typecheck": {"outcome": 1}"#,
            "typecheck: the registry declares outcome 1, the runner 'ok'",
        ),
        (
            broken,
            r#""outcome": "ok progress""#,
            "broken-progress: the registry declares outcome 'ok progress', the runner 'violation progress'",
        ),
        (
            broken,
            r#""outcome": "violation progress ""#,
            "broken-progress: the registry declares outcome 'violation progress ', the runner 'violation progress'",
        ),
        (
            broken,
            r#""outcome": "violation progress", "distinct": 7"#,
            "broken-progress: the registry pins a count on a case other than a passing TLC check",
        ),
        (
            r#""simulation": {"outcome": "ok"}"#,
            r#""simulation": {"outcome": "ok", "distinct": 7, "note": 1}"#,
            "simulation: the registry pins a count on a case other than a passing TLC check",
        ),
        (
            count,
            r#""states": 7"#,
            "safety: the registry pins no count on a passing TLC check",
        ),
        (
            count,
            r#""distinct": 0, "states": 7"#,
            "safety: the registry entry {'outcome': 'ok safety', 'distinct': 0, 'states': 7} holds \
             fields other than its outcome and count",
        ),
        (
            count,
            r#""distinct": 0"#,
            "safety: the registry count 0 is not a positive integer",
        ),
        (
            count,
            r#""distinct": -1"#,
            "safety: the registry count -1 is not a positive integer",
        ),
        (
            count,
            r#""distinct": 5.0"#,
            "safety: the registry count 5.0 is not a positive integer",
        ),
        (
            count,
            r#""distinct": true"#,
            "safety: the registry count True is not a positive integer",
        ),
        (
            count,
            r#""distinct": null"#,
            "safety: the registry count None is not a positive integer",
        ),
        (
            count,
            r#""distinct": "7""#,
            "safety: the registry count '7' is not a positive integer",
        ),
    ] {
        let pins = PINS.replacen(from, to, 1);
        assert_ne!(pins, PINS, "{from}");
        assert_eq!(
            ended(check_entries(Some(&parsed(&pins)), &own)),
            refused(reason)
        );
        let registry = registry(Some(TESTS), Some(BLOCKED), Some(&pins));
        assert_eq!(ended(declared(&registry, Pinned::Checked)), refused(reason));
    }
    let nothing = refused("the registry declares no cases map");
    for pins in [None, Some(Value::Null), Some(Value::Array(Vec::new()))] {
        assert_eq!(
            ended(check_entries(pins.as_ref(), &own)),
            nothing,
            "{pins:?}"
        );
    }
}

/// `blocked_cases` reads `tests` where `blocked` holds a name, so an empty or absent mapping passes
/// beside any declaration.
#[test]
fn the_blocked_mapping_gives_a_gate_to_declared_cases_alone() {
    let gates = |tests: Option<&str>, blocked: Option<&str>| {
        blocked_cases(&registry(tests, blocked, None))
            .map(|gates| json::line(&Value::Object(gates)))
    };
    let two = r#"{"safety": "gate", "detect-progress": " "}"#;
    let counted = r#"{"detect-progress": null, "safety": 1}"#;
    for (tests, blocked, wanted) in [
        (Some(TESTS), Some(BLOCKED), BLOCKED),
        (Some(TESTS), Some(two), two),
        (Some(counted), Some(two), two),
        (None, Some("{}"), "{}"),
        (Some("7"), None, "{}"),
    ] {
        assert_eq!(gates(tests, blocked).unwrap(), wanted);
    }
    let reason = refused("the blocked mapping names an undeclared case or empty gate");
    for (tests, blocked) in [
        (
            Some(TESTS),
            r#"{"detect-progress": "AQ-15", "absent": "gate"}"#,
        ),
        (Some(TESTS), r#"{"detect-progress": ""}"#),
        (Some(TESTS), r#"{"detect-progress": 15}"#),
        (Some(r#"{"safety": 1}"#), BLOCKED),
        (None, r#"["detect-progress"]"#),
        (None, "null"),
    ] {
        assert_eq!(ended(gates(tests, Some(blocked))), reason, "{blocked}");
    }
}

#[test]
fn a_blocked_case_reports_its_gate_without_credit_and_every_other_outcome_stays() {
    let marked = |outcomes: &str, blocked: Option<&str>| {
        let Value::Object(outcomes) = parsed(outcomes) else {
            panic!("the outcomes are an object: {outcomes}");
        };
        let registry = registry(Some(TESTS), blocked, None);
        mark_blocked(outcomes, &registry).map(|marked| json::line(&Value::Object(marked)))
    };
    let outcomes = r#"{"safety": {"credited": true, "states": 3}, "detect-progress": {"outcome": "ok progress", "credited": true}}"#;
    for blocked in [None, Some("{}")] {
        assert_eq!(marked(outcomes, blocked).unwrap(), outcomes);
    }
    assert_eq!(
        marked(outcomes, Some(BLOCKED)).unwrap(),
        r#"{"safety": {"credited": true, "states": 3}, "detect-progress": {"outcome": "ok progress", "credited": false, "blocked": "AQ-15"}}"#
    );
    let absent = marked(outcomes, Some(r#"{"safety": "gate", "absent": "gate"}"#));
    assert_eq!(ended(absent), End::Key("'absent'".into()));
    for (outcomes, blocked, reason) in [
        (outcomes, "[]", "'list' object has no attribute 'items'"),
        (
            outcomes,
            "null",
            "'NoneType' object has no attribute 'items'",
        ),
        (
            r#"{"detect-progress": 7}"#,
            BLOCKED,
            "'int' object has no attribute 'update'",
        ),
    ] {
        assert_eq!(
            ended(marked(outcomes, Some(blocked))),
            End::Type(reason.into())
        );
    }
}

/// The last byte of the SHA-256 of `simulation` is odd, and that of each of the four other names is
/// even.
#[test]
fn a_shard_selects_by_the_parity_of_a_name_s_digest_in_name_order() {
    let own = cases(&NAMES);
    let own = runner_cases(&own).unwrap();
    let selected = |index| shard_cases(&own, index).map(named);
    let even = ["broken-progress", "detect-progress", "safety", "typecheck"];
    assert_eq!(selected(0).unwrap(), even);
    assert_eq!(selected(1).unwrap(), ["simulation"]);
    let none = |index: u64| refused(&format!("Quint shard {index} selects no cases"));
    assert_eq!(ended(selected(2)), none(2));
    assert_eq!(ended(shard_cases(&runner_cases(&[]).unwrap(), 0)), none(0));
}

fn tree_json(path: &str) -> Value {
    let content =
        fs::read_to_string(top().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    parsed(&content)
}

/// `disagreeing` lists each control of a Quint record in `obligations` whose violation differs from
/// the outcome that `pins`, the registry's `cases` map, or the runner states for its case.
fn disagreeing<'o>(obligations: &'o Value, pins: &Value, runner: &[Case]) -> Vec<&'o str> {
    let records = array(get(obligations, "records")).iter();
    let quint = records.filter(|record| text(get(record, "job")) == "quint");
    let controls = quint.flat_map(|record| array(get(record, "controls")));
    controls
        .filter(|control| {
            let (name, violation) = (text(get(control, "test")), text(get(control, "violation")));
            let mut own = runner.iter().filter(|case| case.fields().name == name);
            let stated = own.next().map(outcome);
            text(get(get(pins, name), "outcome")) != violation
                || stated.as_deref() != Some(violation)
        })
        .map(|control| text(get(control, "test")))
        .collect()
}

#[test]
fn each_cited_control_s_violation_is_the_outcome_of_its_case_and_of_its_registry_entry() {
    let obligations = tree_json("verification/obligations.json");
    let registry = tree_json("verification/quint/expected.json");
    let runner = crate::quint_check::DISPATCH.cases(&top().join("quint"));
    let runner = runner.expect("the runner lists its cases");
    let pins = get(&registry, "cases");
    assert_eq!(disagreeing(&obligations, pins, &runner), Vec::<&str>::new());
    let cited = "mint-mutant-write-skips-a-version-at-the-write";
    let mut planted = pins.clone();
    let Value::Object(entries) = &mut planted else {
        panic!("a cases map");
    };
    let entry = parsed(r#"{"outcome": "violation InDomain "}"#);
    entries.insert(cited, entry);
    assert_eq!(disagreeing(&obligations, &planted, &runner), [cited]);
    let others: Vec<Case> = runner
        .into_iter()
        .filter(|case| case.fields().name != cited)
        .collect();
    assert_eq!(disagreeing(&obligations, pins, &others), [cited]);
}

/// The controls that name a case of `added_cases.json` or of a family that
/// `tests/quint_starts/born_in_rust.json` lists, each with its record and its violation.
static CITED: [(&str, &str, &str); 462] = [
    (
        "a-final-status-never-replaces-a-successors",
        "starting-mutant-hand-over-after-start",
        "violation finalNeverReplacesSuccessor",
    ),
    (
        "a-final-status-never-replaces-a-successors",
        "starting-mutant-final-status-taken-late",
        "violation takenInOrder",
    ),
    (
        "a-final-status-never-replaces-a-successors",
        "starting-mutant-start-over-a-running-incarnation",
        "violation oneAtATime",
    ),
    (
        "a-final-status-never-replaces-a-successors",
        "starting-mutant-serve-before-starting",
        "violation startingFirst",
    ),
    (
        "a-final-status-never-replaces-a-successors",
        "starting-mutant-leave-before-starting",
        "violation startingFirst",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-repeat-from-coverage",
        "violation NoAckBeforeAuthoritative",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-repeat-on-committed-timeout",
        "violation NoAckBeforeAuthoritative",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-repeat-without-acknowledged-write",
        "violation NoAckBeforeAuthoritative",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-repeat-before-fenced",
        "violation NoAckBeforeAuthoritative",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-follower-serves-under-an-older-leader",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-window-opens-with-no-Report",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-follow-over-a-newer-leader",
        "violation followsNeverFall",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-under-alone-lets-a-former-generation-follow",
        "violation followsNeverFall",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-under-alone-shuts-a-new-generation-out",
        "violation leaderMayFollow",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-two-leaders-of-one-tenure",
        "violation equalPairIsOwn",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-thread-takes-a-tenure-that-it-did-not-write",
        "violation tenureTakenOnce",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-transfer-ahead-of-a-follower-s-withdrawal",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-two-hosts-serve-behind-such-a-transfer",
        "violation oneHostServes",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-range-starts-again-behind-the-exit",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-flip-asked-for-ahead-of-a-follower-s-withdrawal",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-range-read-ahead-of-its-follow",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-transfer-ahead-of-a-follower-s-drain",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-detach-leaves-a-write-open",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-late-attach-lands-a-write",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-late-attach-passes-over-an-INVALIDATE",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-late-attach-with-one-owner",
        "violation removedStaysRemoved",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-late-attach-lands-a-write-with-one-owner",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "followers-of-one-volume-serve-under-its-leader-model",
        "following-control-follow-with-no-Report",
        "violation progress",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-answer-on-a-write-that-did-not-carry-it",
        "violation NoAckBeforeAuthoritative",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-answer-on-an-unlearned-commit",
        "violation NoAckBeforeAuthoritative",
    ),
    (
        "coverage-fence-and-acknowledgment-model",
        "coverage-mutant-hold-leaves-the-resident",
        "violation NoCoveredResidency",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-step-skips-seal",
        "violation ServesOwnVolume",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-seal-below-next-generation",
        "violation ServesOwnVolume",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-seal-ignores-version",
        "violation ackedOnPage",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-seal-drops-entries",
        "violation ackedOnPage",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-step-ignores-fence",
        "violation exitNeedsUnfenced",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-step-admits-first-generation",
        "violation HostLossCreatesNothing",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-step-ignores-living-owner",
        "violation exitNeedsLoss",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-flip-ignores-version",
        "violation exitReplacesRead",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-step-detaches-unsealed-beside-lost-volume",
        "violation detachBehindSeal",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-withdrawal-keeps-page-version",
        "violation sealBehindBarrier",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-seal-ignores-move",
        "violation sealReadsNoMove",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-seal-ignores-withdrawn-spare",
        "violation sealReadsSpare",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-seal-writes-no-receipt-back",
        "violation SealOrHold",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-hold-writes-no-page-back",
        "violation SealOrHold",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-step-skips-seal-replaces-fenced",
        "violation exitNeedsUnfenced",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-overtaken-mutant-seal-over-a-standby",
        "violation OwnerAboveSeal",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-overtaken-mutant-name-over-an-unfenced-page",
        "violation OwnerAboveSeal",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-overtaken-mutant-seal-ignores-version",
        "violation OwnerAboveSeal",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-suspecting-observer-nominates",
        "violation NominationNeedsHearing",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-untrusted-clock-nominates",
        "violation NominationNeedsTrustedClock",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-one-vote-nominates",
        "violation NominationNeedsQuorum",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-brake-ignores-the-observer",
        "violation BrakedDeclarationNeedsSecondClass",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-write-skips-a-version-at-the-write",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-sender-adopts-the-committed-value",
        "violation MintAfterBump",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-acknowledgment-names-the-next-value",
        "violation MintAfterBump",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-write-replaces-the-initial-value",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-issue-skips-a-value",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-write-keeps-the-version",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-write-clears-the-binding",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-write-binds-the-slot-nobody-numbers",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-mint-under-the-earlier-session",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-crossing-under-the-earlier-session",
        "violation InDomain",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-crossing-under-another-slots-session",
        "violation CrossBehindMint",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-fresh-bumps-commit-behind-the-write",
        "violation NoEpochReuse",
    ),
    (
        "mint-single-reach-tenure-model",
        "mint-mutant-restart-bumps-commit-behind-the-write",
        "violation NoEpochReuse",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-U-mutant-answerTime-end",
        "violation endBounded",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-U-mutant-lateEnd-end",
        "violation endBounded",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-W-lock",
        "violation lockExcludes",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-W-mutant-noHold-H3",
        "violation noH3",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-W-mutant-noHold-H4",
        "violation noH4",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-W-mutant-shortHold-H3",
        "violation noH3",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-W-mutant-failedReadReplaces-H3",
        "violation noH3",
    ),
    (
        "overlap-former-owner-window-bounds-admission-model",
        "overlap-W-mutant-anyRecord-H3",
        "violation noH3",
    ),
    (
        "tenure-ended-attach-slot-reuse-model",
        "tenure-run-readyWaitsOutDecidedPreempt-ignores-preempt",
        "violation waitEnd",
    ),
    (
        "tenure-ended-attach-slot-reuse-model",
        "tenure-mutant-reclaim-no-wait-on-decided-preempt",
        "violation EndedPreemptSparesLiveAttach",
    ),
    (
        "tenure-ended-attach-slot-reuse-model",
        "tenure-mutant-reclaim-landing-ignores-issuer",
        "violation EndedPreemptSparesLiveAttach",
    ),
    (
        "tenure-ended-attach-slot-reuse-model",
        "tenure-mutant-reclaim-takeover-register-ignores-decided-preempt",
        "violation EndedPreemptSparesLiveAttach",
    ),
    (
        "tenure-ended-attach-slot-reuse-model",
        "tenure-mutant-reclaim-arm-register-ignores-decided-preempt",
        "violation EndedPreemptSparesLiveAttach",
    ),
    (
        "tenure-ended-attach-slot-reuse-model",
        "tenure-reclaim-afterDecidedPreempt-mutant-no-wait-on-decided-preempt",
        "violation EndedPreemptSparesLiveAttach",
    ),
    (
        "join-acknowledged-invalidation-through-replacement-model",
        "join-coverage-replacement-mutant-generation-write-clears-the-pages",
        "violation NoCoveredBytes",
    ),
    (
        "join-acknowledged-invalidation-through-replacement-model",
        "join-coverage-replacement-mutant-warm-load-keeps-covered-entries",
        "violation NoCoveredBytes",
    ),
    (
        "join-acknowledged-invalidation-through-replacement-model",
        "join-coverage-replacement-mutant-refused-write-acknowledged",
        "violation NoCoveredBytes",
    ),
    (
        "join-acknowledged-invalidation-through-replacement-model",
        "join-coverage-replacement-mutant-generation-write-keeps-the-label",
        "violation OldDiskStaysClosed",
    ),
    (
        "join-acknowledged-invalidation-through-replacement-model",
        "join-coverage-replacement-mutant-label-compare-admits-any-disk",
        "violation OldDiskStaysClosed",
    ),
    (
        "join-acknowledged-invalidation-through-replacement-model",
        "join-coverage-replacement-mutant-displaced-fill-ignores-coverage",
        "violation NoCoveredBytes",
    ),
    (
        "join-coverage-ack-recovered-membership-model",
        "join-coverage-preserve-mutant-acknowledged-entry-stays-live",
        "violation InvalidationNotReinstated",
    ),
    (
        "join-coverage-ack-recovered-membership-model",
        "join-coverage-preserve-mutant-recover-reads-acks-alone",
        "violation CoveredExcluded",
    ),
    (
        "join-coverage-ack-recovered-membership-model",
        "join-coverage-preserve-mutant-cover-at-submission",
        "violation ExclusionCovered",
    ),
    (
        "join-pass-publication-named-cut-membership-model",
        "join-pass-publication-mutant-publish-before-read-back",
        "violation NamedCutGivesOneMembership",
    ),
    (
        "join-pass-publication-named-cut-membership-model",
        "join-pass-publication-mutant-replay-from-earlier-cut",
        "violation NamedCutGivesOneMembership",
    ),
    (
        "preserve-takeover-chain-model",
        "preserve-mutant-total-eviction-behind-a-fenced-crash",
        "violation LossIsFaultLocal",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-mutant-resume-ignores-page-fence",
        "violation NoPredecessorEffectAfterFB",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-run-resumeRereadRefusesBehindFence-skips-reread",
        "violation EndedGrantsNothing",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-run-resumeRefusesBehindSecondAttach-ignores-attachments",
        "violation FreshIsEmpty",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-run-resumeRefusesBehindUnrecordedAttach-ignores-listing",
        "violation FreshIsEmpty",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-run-resumeAdmitsBehindEarlierGeneration-ignores-generation",
        "violation admitEnd",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-run-resumeRerunRegisterIssuesNothing-registers",
        "violation registerEnd",
    ),
    (
        "tenure-resume-unfenced-model",
        "tenure-run-resumeAcquireRefusesBehindHolder-acquires",
        "violation acquireEnd",
    ),
    (
        "tenure-no-epoch-reuse-model",
        "tenure-mutant-settle-adopts-record",
        "violation NoEpochReuse",
    ),
    (
        "tenure-no-epoch-reuse-model",
        "tenure-run-againRefusesBesideAPausedTwin-goes-on-by-a-read",
        "violation NoEpochReuse",
    ),
    (
        "tenure-paused-start-yields-to-successor-model",
        "tenure-run-pausedStartLosesItsCloseToTheResume-close-commits-at-any-version",
        "violation PausedStartYieldsToSuccessor",
    ),
    (
        "tenure-paused-start-yields-to-successor-model",
        "tenure-run-pausedRestartLosesItsCloseToTheResume-close-commits-at-any-version",
        "violation PausedStartYieldsToSuccessor",
    ),
    (
        "tenure-paused-start-yields-to-successor-model",
        "tenure-run-pausedStartClosesAheadOfTheResumesBump-bump-asks-no-version",
        "violation PausedStartYieldsToSuccessor",
    ),
    (
        "tenure-paused-start-yields-to-successor-model",
        "tenure-run-activationWriteStandsAheadOfTheTenure-commands-at-the-boundary",
        "violation UntenuredWritesActivationOnly",
    ),
    (
        "tenure-mark-in-doubt-settles-model",
        "tenure-run-markInDoubtSettlesAheadOfTheLoopsNextStep-goes-on-with-no-write-back",
        "violation SettledMarkNeverLands",
    ),
    (
        "tenure-gone-waits-for-each-held-listing-model",
        "tenure-run-goneWaitsForTheHeldListing-gone-asks-the-view-alone",
        "violation EndedAttachNeverRetires",
    ),
    (
        "tenure-gone-waits-for-the-attach-asked-again-model",
        "tenure-run-goneWaitsForTheAttachAskedAgain-gone-does-not-wait",
        "violation EndedAttachNeverRetires",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-drops-the-binding",
        "violation EndBinds",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-without-a-row-ends-unbound",
        "violation EndBinds",
    ),
    (
        "binding-end-model",
        "endbind-mutant-binding-ahead-of-the-end",
        "violation BindsInTheEndingWrite",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-binds-a-taken-instance-twice",
        "violation EndBindsAFreeInstance",
    ),
    (
        "binding-end-model",
        "endbind-mutant-held-end-lands-on-a-moved-record",
        "violation EndBindsAFreeInstance",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-without-a-row",
        "violation NoRowRefuses",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-binds-a-taken-instance",
        "violation TakenRefuses",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-binds-an-ended-entry",
        "violation EndedTakesNone",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-binds-a-hidden-attach",
        "violation NoLiveAttachTakesNone",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-binds-a-second-instance",
        "violation BoundTakesNoSecond",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-binds-an-ended-entrys-instance",
        "violation OneEntryBindsAnInstance",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-binds-a-live-attachs-instance",
        "violation OneEntryBindsAnInstance",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-moves-a-witnessed-entry",
        "violation WitnessHolds",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-rebinds-a-witnessed-entry",
        "violation WitnessHolds",
    ),
    (
        "binding-end-model",
        "endbind-mutant-rule-moves-an-attach-to-gone",
        "violation KindMovesForward",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-returns-over-a-refused-write-back",
        "violation EndReturnsBehindItsWriteBack",
    ),
    (
        "binding-end-model",
        "endbind-mutant-found-end-skips-the-write-back",
        "violation EndReturnsBehindItsWriteBack",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-drops-its-refusal",
        "violation RefusedWritesNothing",
    ),
    (
        "binding-end-model",
        "endbind-mutant-witness-without-an-instance",
        "violation GoneNamesItsInstance",
    ),
    (
        "binding-end-model",
        "endbind-mutant-end-counts-a-gone-instance",
        "ok unreached",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-retrack-keeps-declared",
        "violation DeclaredCountFollowsWindows",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-reattempt-ends-declared",
        "violation DeclaredCountFollowsWindows",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-reattempt-keeps-declared-on-healthy",
        "violation DeclaredCountFollowsWindows",
    ),
    (
        "detect-declared-finite-models",
        "detect-mutant-empty-window-declares-behind-reattempt",
        "violation DeclaredNeedsOnsetCount",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-acknowledged-behind-the-header-alone",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-first-page-ahead-of-the-bodies-check",
        "violation FirstPageInOrder",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-first-page-ahead-of-the-last-piece",
        "violation FirstPageInOrder",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-checksum-taken-from-the-frame",
        "violation FirstPageInOrder",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-header-s-word-uncompared",
        "violation ListedIsProven",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-packet-back-at-the-body-s-check",
        "violation PacketWaitsForBothHands",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-packet-back-at-the-terminal-alone",
        "violation PacketWaitsForBothHands",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-packet-back-at-a-cancel",
        "violation PacketWaitsForBothHands",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-failed-check-leaves-the-upload-open",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-failed-upload-begins-again",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-place-of-a-taken-piece-freed",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-second-copy-taken-unchecked",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-second-copy-over-a-taken-piece",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-header-s-tag-unread",
        "violation OneCommandAClaim",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-repeat-admitted-on-a-claimed-place",
        "violation OneCommandAClaim",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-place-claimed-behind-the-submit",
        "violation OneCommandAClaim",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-frame-of-another-upload-claimed",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-check-of-another-upload-taken",
        "violation AckBehindBodyTag",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-submit-asks-no-authority",
        "violation AuthorityAtSubmit",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-repeat-of-a-submit-asks-no-authority",
        "violation AuthorityAtSubmit",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-first-page-asks-no-authority",
        "violation AuthorityAtSubmit",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-listing-asks-no-authority",
        "violation AuthorityAtListing",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-listing-asks-no-revocation",
        "violation AuthorityAtListing",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-listing-asks-no-ownership",
        "violation AuthorityAtListing",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-second-read-asks-no-session",
        "violation MovedSessionEndsUpload",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-places-back-at-a-deadline",
        "violation PlaceWaitsForTerminals",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-start-ahead-of-the-ended-owner-s-writes",
        "violation PlaceWaitsForTerminals",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-listed-ahead-of-a-terminal",
        "violation EntryHoldsCheckedBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-fill-ahead-of-the-closed-end",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-own-suffix-asked-and-not-answered",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-own-suffix-ahead-of-the-raised-end",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-closed-suffix-read-past-its-end",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-empty-index-taken-for-a-closed-log",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-misread-row-behind-the-own-suffix-alone",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-Publish-asked-and-not-answered",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-Publish-that-still-names-the-object",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-eviction-freed-at-its-flush",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-REPLACE-s-old-half-freed-at-its-flush",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-removal-with-no-record-freed-at-once",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-entry-that-a-load-omits-freed-at-once",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-removal-that-the-start-misread-counted",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-end-raised-by-an-unanswered-write",
        "violation HandedOutIsUnnamed",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-damage-below-the-end-read-as-the-tail",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-start-finds-records-by-a-scan",
        "violation EntryIsNamed",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-start-serves-a-made-first-page-by-a-scan",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-failed-upload-listed-by-a-scan",
        "violation FailedCheckEndsUpload",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-published-by-the-terminals-alone",
        "violation ListedIsProven",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-altered-body-served-by-the-terminals-alone",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-Publish-names-a-written-record",
        "violation ListedIsProven",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-word-uncompared-behind-its-check",
        "violation ListedIsProven",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-page-rides-in-a-fill-that-fell-back",
        "violation FirstPageInOrder",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-page-ahead-of-the-last-piece",
        "violation FirstPageInOrder",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-beside-page-in-a-command-of-its-own",
        "violation FirstPageInOrder",
    ),
    (
        "payload-ahead-of-its-body-s-check-model",
        "payload-control-completed-write-lost-from-the-drive-s-cache",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "same-controller-restart-waits-for-custody-and-own-window",
        "reopen-mutant-reset-leaves-admission",
        "violation afterCustody",
    ),
    (
        "same-controller-restart-waits-for-custody-and-own-window",
        "reopen-mutant-reset-leaves-medium",
        "violation mediumAfterCustody",
    ),
    (
        "same-controller-restart-waits-for-custody-and-own-window",
        "reopen-mutant-cross-without-ack",
        "violation ownWindow",
    ),
    (
        "suffix-handoff-cut-model",
        "suffix-mutant-standing-insert-uncertified",
        "violation HandoffCutIsExact",
    ),
    (
        "suffix-handoff-cut-model",
        "suffix-mutant-standing-removal-uncertified",
        "violation HandoffCutIsExact",
    ),
    (
        "suffix-handoff-cut-model",
        "suffix-mutant-standing-unsealed",
        "violation HandoffCutIsExact",
    ),
    (
        "suffix-handoff-cut-model",
        "suffix-mutant-standing-leaves-pass",
        "violation TransferNamesOwnCheckpoint",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-transfer-moves-cut",
        "violation HandoffCutIsExact",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-transfer-moves-cut-at-transfer",
        "violation TransferKeepsRecord",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-transfer-drops-checkpoint",
        "violation HandoffCutIsExact",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-transfer-drops-checkpoint-at-transfer",
        "violation TransferKeepsRecord",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-transfer-lowers-standing-cut",
        "violation TransferKeepsRecord",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-transfer-drops-chain",
        "violation TransferKeepsRecord",
    ),
    (
        "suffix-transfer-keeps-record-model",
        "suffix-mutant-certify-moves-sealed-cut",
        "violation TransferKeepsRecord",
    ),
    (
        "suffix-drain-loss-accounts-damage-model",
        "suffix-mutant-drain-loss-drop-without-damage",
        "violation DrainLossAccountsDamage",
    ),
    (
        "suffix-drain-loss-accounts-damage-model",
        "suffix-mutant-drain-loss-drop-behind-older-damage",
        "violation DrainLossAccountsDamage",
    ),
    (
        "suffix-drain-loss-accounts-damage-model",
        "suffix-mutant-drain-loss-with-open-block",
        "violation DrainLossAccountsDamage",
    ),
    (
        "suffix-closed-admission-model",
        "suffix-closed-mutant-close-read-ahead-of-the-gate-alone",
        "violation ClosedReturnUntaken",
    ),
    (
        "suffix-closed-admission-model",
        "suffix-closed-mutant-placement-granted-with-the-close-unread",
        "violation ClosedReturnUngranted",
    ),
    (
        "suffix-closed-admission-model",
        "suffix-closed-mutant-placement-writes-with-the-close-unread",
        "violation ClosedReleaseUnclaimed",
    ),
    (
        "suffix-closed-admission-model",
        "suffix-closed-mutant-capture-starts-behind-the-drain",
        "violation DrainedEntryRetained",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-open-tail",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-record-read-past-the-closed-end",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-own-suffix-with-no-raised-end",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-end-past-hole",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-end-read-again-at-the-write",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-closed-insert-skipped",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-load-ignores-its-damage",
        "violation ClosedEndExact",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-refused-load-writes-an-end",
        "violation ClosedEndExact",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-reader-by-distance",
        "violation LostBlockReported",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-reader-takes-own-command",
        "violation DamageFromFault",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-removals-behind-tail",
        "violation NoLateReturn",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-command-past-run",
        "violation LandingsWithinRun",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-block-names-itself",
        "violation DamageFromFault",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-lap-block-is-damage",
        "violation DamageFromFault",
    ),
    (
        "suffix-journal-command-model",
        "suffix-mutant-terminal-counts-an-uncarried-block",
        "violation DamageFromFault",
    ),
    (
        "suffix-ring-model",
        "suffix-mutant-stray-keeps-the-ring",
        "violation HistoryNotReused",
    ),
    (
        "suffix-ring-model",
        "suffix-mutant-failed-run-keeps-the-ring",
        "violation HistoryNotReused",
    ),
    (
        "suffix-ring-model",
        "suffix-mutant-reuse-ahead-of-the-publication",
        "violation HistoryNotReused",
    ),
    (
        "suffix-ring-model",
        "suffix-mutant-completed-lands-later",
        "violation HistoryNotReused",
    ),
    (
        "suffix-ring-model",
        "suffix-mutant-ended-ring-raises-at-a-publication",
        "violation HistoryNotReused",
    ),
    (
        "suffix-ring-model",
        "suffix-mutant-room-over-a-pending-block",
        "violation HistoryNotReused",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-visit-asks-no-right",
        "violation ReturnMeetsNoRight",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-visit-and-return-ask-no-right",
        "violation FreeHoldsNoCommand",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-right-ends-at-the-first-terminal",
        "violation FreeHoldsNoCommand",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-right-ends-at-the-first-terminal-and-loses-the-entry",
        "violation KeptContractKeepsEntry",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-read-asks-no-checksum",
        "violation StaleAttemptServesNoHit",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-read-asks-the-key-alone",
        "violation StaleAttemptServesNoHit",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-hand-off-reads-the-unit-again",
        "violation StaleAttemptServesNoHit",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-start-ahead-of-the-drain",
        "violation tenuresLandInOrder",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-made-up-completion-counts",
        "violation tenuresLandInOrder",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-posted-error-counts",
        "violation tenuresLandInOrder",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-submit-on-the-other-range",
        "violation writesStayInRange",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-disable-spares-the-sibling",
        "violation resetEndsEveryTenure",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-loss-stops-one-owner",
        "violation lossReachesEvery",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-disable-ahead-of-a-give-up",
        "violation disableWaitsForEvery",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-end-with-a-write-open",
        "violation noEndWithOpenCommand",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-disable-ahead-of-an-overdue-owner",
        "violation disableWaitsForEvery",
    ),
    (
        "two-owners-share-one-controller-model",
        "siblings-mutant-older-tenure-moves-the-word",
        "violation resetEndsEveryTenure",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-takeover-ends-nothing-place",
        "violation PlaceHasNoEarlierWrite",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-takeover-ends-nothing-history",
        "violation HistoryStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-takeover-ends-nothing-lost-remove",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-takeover-ends-nothing-held-start",
        "violation LoadIsWhole",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-takeover-ends-nothing-slot",
        "violation NamedSlotStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-takeover-ends-nothing-payload",
        "violation PayloadStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-restart-ends-nothing-place",
        "violation PlaceHasNoEarlierWrite",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-restart-ends-nothing-lost-remove",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-restart-ends-nothing-slot",
        "violation NamedSlotStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-attached-ends-nothing-place",
        "violation PlaceHasNoEarlierWrite",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-attached-ends-nothing-lost-remove",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-attached-ends-nothing-slot",
        "violation NamedSlotStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-restart-ends-no-displaced-write",
        "violation PlaceHasNoEarlierWrite",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-completed-lands-later-place",
        "violation PlaceHasNoEarlierWrite",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-completed-lands-later-history",
        "violation HistoryStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-completed-lands-later-lost-remove",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-completed-lands-later-held-start",
        "violation LoadIsWhole",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-completed-lands-later-slot",
        "violation NamedSlotStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-completed-lands-later-payload",
        "violation PayloadStands",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-slot-behind-a-made-up-completion",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-slot-behind-an-error-status",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-slot-past-the-bad-end-of-a-block",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-slot-published-behind-a-bad-end",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-slot-with-a-child-open",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-slot-of-an-unanswered-publication",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-settled-by-a-write-with-no-answer",
        "violation NamedSlotIsNotWritten",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-settled-to-the-other-slot",
        "violation NamedSlotIsNotWritten",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-room-behind-the-bad-end-of-another-block",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-room-over-a-block-that-ended-badly",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-resend-clears-the-bad-end",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-room-over-a-block-still-out",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-block-ahead-of-the-cut",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-unanswered-publication-gives-room",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-payload-ahead-of-the-durable-remove",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-payload-over-a-live-entry",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-payload-beside-an-open-command",
        "violation SecondUseIsGated",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-resend-behind-a-made-up-end",
        "violation ResendHoldsTheSameBytes",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-resend-of-other-bytes",
        "violation ResendHoldsTheSameBytes",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-block-read-without-its-session",
        "violation LoadTakesItsOwn",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-block-read-without-its-place",
        "violation LoadTakesItsOwn",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-unit-read-without-its-publication",
        "violation LoadTakesItsOwn",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-payload-read-without-its-session",
        "violation HitIsOwn",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-payload-read-without-its-key",
        "violation HitIsOwn",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-chunk-read-without-its-checksum",
        "violation HitIsOwn",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-page-unread-at-the-load",
        "violation InvalidationHolds",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-acknowledged-ahead-of-the-page",
        "violation InvalidationHolds",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-closed-journal-takes-a-fill",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-last-suffix-read-to-its-certified-end",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-own-suffix-ahead-of-the-raised-end",
        "violation LoadKeepsRecords",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-whole-block-behind-a-hole-unread",
        "violation LossIsTold",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-certified-end-unread",
        "violation LossIsTold",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-suffix-dropped-at-a-missed-tail",
        "violation LossIsTold",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-journal-unread-beside-a-bad-unit",
        "violation LossIsTold",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-earlier-suffix-read-past-its-end",
        "violation BarredStaysOut",
    ),
    (
        "displaced-owner-late-write-model",
        "displaced-mutant-publication-below-an-inherited-end",
        "violation PublicationDropsEarlier",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-source-read-in-part",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-buffer-back-ahead-of-the-terminal",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-rewrite-takes-an-identity-of-its-own",
        "violation RewriteNamesNothingAnew",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-rewrite-journals-its-record-anew",
        "violation RewriteNamesNothingAnew",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-place-freed-at-an-INVALIDATE",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-place-freed-at-an-eviction",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-place-freed-at-a-loss-of-the-authority",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-failed-record-stays-listed",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-failed-record-leaves-the-index-alone",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-short-end-taken-for-a-success",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-failed-place-given-out-again",
        "violation FailedPlaceStaysHeld",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-failed-rewrite-lands-over-a-successor",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-failed-record-decided-again",
        "violation FailedRecordIsNoSource",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-late-completion-removes-the-successor",
        "violation SuccessorIsUntouched",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-deadline-taken-for-an-end",
        "violation DeadlineIsNoEnd",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-buffer-back-at-the-deadline",
        "violation DeadlineIsNoEnd",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-decided-ahead-of-the-slot",
        "violation NoHitWaitsForASlot",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-give-up-keeps-its-slot",
        "violation SlotGoesBack",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-given-up-behind-the-submit",
        "violation RewriteIsAlone",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-decided-again-while-a-hit-waits",
        "violation HitWaitsForOneRewrite",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-hits-wait-from-the-submit-on",
        "violation NoReadStartsBehindTheDecision",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-submit-ahead-of-an-open-read-s-end",
        "violation RewriteIsAlone",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-hit-reads-beside-the-rewrite",
        "violation RewriteIsAlone",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-submit-asks-no-close",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-submit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-submit-asks-no-grant",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-submit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-rewrite-lands-over-a-successor",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-held-hit-asks-no-close",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-held-hit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-held-hit-asks-no-grant",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-held-hit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-asking-hit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-asking-hit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-rewrites-past-their-limit",
        "violation RewritesAreFew",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-rewrite-ahead-of-a-waiting-fill",
        "violation RewriteYieldsToFills",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-record-s-identity-unasked",
        "violation HitReturnsItsOwnBytes",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-block-s-checksum-unasked",
        "violation RestartServesWholeOrMisses",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-writes-outlive-the-next-connect",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-drive-tears-a-block",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-drive-updates-two-places-as-one",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-buffers-back-at-the-first-end",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-place-back-at-the-first-end",
        "violation OpenPlaceGoesToNobody",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-place-of-two-commands-lands-over-a-successor",
        "violation ListedObjectLiesWhole",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-second-submit-refused-behind-the-first",
        "violation NoCommandIsLeftBehind",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-first-command-s-error-forgotten",
        "violation FailedRecordLeaves",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-unsent-second-command-costs-the-record",
        "violation UnsentCostsNoRecord",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-first-buffer-back-ahead-of-the-second-read",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-second-piece-unchecked",
        "violation RewriteChangesNoByte",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-new-hits-read-beside-the-second-read",
        "violation NoReadStartsBehindTheDecision",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-second-submit-asks-no-authority",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-second-submit-asks-no-revocation",
        "violation AuthorityIsReadAgain",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-most-read-object-is-never-written-again",
        "violation progress",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-no-count-ends-the-hold",
        "violation holdEnds",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-rewrite-outlives-its-second-read",
        "violation progress",
    ),
    (
        "rewrite-of-a-much-read-object-in-place-model",
        "rewrite-control-deadline-goes-with-the-asking-hit",
        "violation holdEnds",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-replaced-owner-s-units-back-at-the-append",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-later-version-counted-on-the-earlier-one-s-page",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-two-versions-on-one-page-counted-once",
        "violation PoolIsFree",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-version-that-a-later-one-supersedes-not-held",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-INVALIDATE-covers-the-installed-version-alone",
        "violation CoveredIsNotServed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-bit-cleared-at-the-Publish-s-submit",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-pass-ahead-of-the-Publish-s-answer",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-pass-behind-a-Publish-that-keeps-an-earlier-suffix",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-bit-left-out-beside-an-installed-owner",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-bit-on-every-unit-behind-a-damaged-checkpoint-unit",
        "violation PoolIsFree",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-bit-stays-on-a-page-that-came-back",
        "violation PoolIsFree",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-unit-freed-at-the-first-member-s-removal",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-unit-freed-at-the-last-removal-s-flush",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-page-count-from-the-installed-owners-alone",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-last-owner-s-wait-taken-for-every-owner",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-owner-of-a-misread-INSERT-forgotten",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-fill-ahead-of-the-Publish-behind-a-damaged-checkpoint-unit",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-header-s-name-not-compared",
        "violation HitServesItsOwnBytes",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-row-s-allocation-word-not-compared",
        "violation HitServesItsOwnBytes",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-early-publication-behind-the-first-page-alone",
        "violation ListedIsWritten",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-early-publication-behind-the-tail-page-alone",
        "violation ListedIsWritten",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-ended-fill-published",
        "violation EndedFillIsUnlisted",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-failed-tail-page-given-back",
        "violation FailedPageIsKept",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-failed-tail-page-s-first-pages-given-back",
        "violation FailedPageIsKept",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-ended-fill-s-first-page-back-ahead-of-its-terminal",
        "violation UnitWaitsForItsWrites",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-row-added-behind-the-seal",
        "violation TailIsWrittenOnce",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-tail-page-written-again-for-an-owner-that-left",
        "violation TailIsWrittenOnce",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-lost-page-s-first-pages-handed-out",
        "violation LostPageIsHeld",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-lost-page-takes-another-page-s-owners",
        "violation LostPageLosesItsOwnersAlone",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-lost-page-s-owners-stay-listed",
        "violation LostPageLosesItsOwnersAlone",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-removal-takes-the-page-s-other-owners",
        "violation OtherOwnersStand",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-units-back-under-an-open-hit",
        "violation OtherOwnersStand",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-answer-ahead-of-the-first-page",
        "violation ListedIsWritten",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-INSERT-ahead-of-the-tail-page-s-end",
        "violation ListedIsWritten",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-REMOVE-behind-the-tail-page-s-end",
        "violation ReplacedVersionStaysOut",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-dropped-INSERT-that-still-comes",
        "violation EndedFillIsUnlisted",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-checkpoint-lists-a-pending-fill",
        "violation ListedIsWritten",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-slot-used-again-ahead-of-the-tail-page-s-end",
        "violation ListedIsWritten",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-replaced-version-s-units-back-ahead-of-the-certified-end",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-failed-page-s-answered-fills-stay-visible",
        "violation FailedPageIsKept",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-planned-stop-with-a-page-open",
        "violation PlannedStopRecordsEach",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-moved-row-s-old-page-back-at-the-durable-end",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-moved-row-s-old-page-back-behind-an-equal-earlier-record",
        "violation HandedOutIsUnnamed",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-moving-record-installs-its-object",
        "violation OtherOwnersStand",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-skipped-moving-record-drops-the-rest-of-its-block",
        "violation OtherOwnersStand",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-moving-record-ahead-of-the-new-page-s-end",
        "violation OtherOwnersStand",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-old-page-back-under-a-hit-that-read-it",
        "violation OtherOwnersStand",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-load-counts-a-moved-object-at-its-old-page",
        "violation PoolIsFree",
    ),
    (
        "tail-page-shared-by-many-objects-model",
        "tail-control-page-waits-for-a-second-fill",
        "violation progress",
    ),
    (
        "purge-by-versions-spares-what-the-coverage-admits-model",
        "coverage-mutant-spare-foresees-no-hull",
        "violation SparedIsAdmitted",
    ),
    (
        "purge-by-versions-spares-what-the-coverage-admits-model",
        "coverage-mutant-spare-foresees-no-saturation",
        "violation SparedIsAdmitted",
    ),
    (
        "purge-by-versions-spares-what-the-coverage-admits-model",
        "keyops-mutant-spare-judges-the-attempt-by-the-resident",
        "violation SparedLiesAbove",
    ),
    (
        "binder-two-owner-record-authority-model",
        "binder-mutant-consult-passes-earlier-record",
        "violation OneLiveRecordPerVfioDevice",
    ),
    (
        "binder-two-owner-record-authority-model",
        "binder-mutant-consult-by-serial-alone",
        "violation WritesUnderOwnRecordOnly",
    ),
    (
        "binder-two-owner-record-authority-model",
        "binder-mutant-bind-over-keeps-earlier-mark",
        "violation RecordBeforeDriverExit",
    ),
    (
        "binder-two-owner-record-authority-model",
        "binder-mutant-rollback-removes-earlier-record",
        "violation RollbackKeepsEarlierRecord",
    ),
    (
        "binder-two-owner-record-authority-model",
        "binder-mutant-release-passes-standing-device",
        "violation RecordBeforeDriverExit",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-end-ignores-volume-loss",
        "violation lossEndNeedsLost",
    ),
    (
        "loss-unfenced-generation-model",
        "loss-unfenced-mutant-end-displaces-served-volume",
        "violation ServesOwnVolume",
    ),
    (
        "loss-idempotent-provisioning-model",
        "loss-mutant-withdrawal-ignores-version",
        "violation namedActiveNotRetired",
    ),
    (
        "loss-shard-naming-model",
        "loss-mutant-flip-skips-named-first-volume",
        "violation displacedLeftActive",
    ),
    (
        "b-shell-protocol-ends-every-request",
        "shell-mutant-stop-skips-the-waiters",
        "violation noWaiterAfterStop",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-stage-ends-beside-a-step",
        "violation SlotInductive",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-room-over-a-sent-block",
        "violation LogInductive",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-publish-keeps-the-start",
        "violation LogInductive",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-stray-keeps-the-ring",
        "violation LogInductive",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-reserve-ignores-the-flag",
        "violation SlotInductive",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-write-beside-a-step-skips-the-flag",
        "violation SlotInductive",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-stray-leaves-the-flag",
        "violation SlotInductive",
    ),
    (
        "prefix-slot-placement-model",
        "prefix-mutant-stray-leaves-the-flag",
        "violation NamedSlotHoldsItsCapture",
    ),
    (
        "prefix-slot-placement-model",
        "prefix-mutant-stage-numbered-at-placement",
        "violation NamedIsPossible",
    ),
    (
        "suffix-closed-end-model",
        "suffix-mutant-load-reads-a-damaged-block",
        "violation ClosedEndExact",
    ),
    (
        "recovery-history-accounting-inductive-model",
        "saturation-mutant-write-moves-the-reserved-slot",
        "violation SlotInductive",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-terminal-ends-the-first-member-alone",
        "violation RunEndsWhole",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-short-terminal-counts-the-members-ahead-of-the-cut",
        "violation FailedRunFailsEveryMember",
    ),
    (
        "suffix-stale-attempt-reused-unit-model",
        "suffix-attempt-mutant-publish-asks-the-other-member",
        "violation PublishedBehindItsRun",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-word-read-at-the-hand-over",
        "violation sentUnderItsWord",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-drain-counts-the-device-alone",
        "violation drainedHoldsNothing",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-drain-forgets-one-ring",
        "violation drainedHoldsNothing",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-drain-forgets-the-Report",
        "violation drainedHoldsNothing",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-intake-open-behind-the-count",
        "violation drainedHoldsNothing",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-drain-counts-no-upload",
        "violation drainedHoldsNothing",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-count-raised-behind-the-look-at-the-intake",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-count-falls-at-the-submit",
        "violation countIsTrue",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-end-without-its-generation",
        "violation endsGoHome",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-upload-published-by-an-earlier-one-s-end",
        "violation hitReadsItsOwnWrite",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-next-upload-beside-an-order-at-the-device",
        "violation publishedIsWhole",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-ends-counted-by-their-number",
        "violation publishedIsWhole",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-publication-by-a-word-ahead-of-the-last-end",
        "violation publishedIsWhole",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-publication-ahead-of-the-body-s-check",
        "violation publishedIsWhole",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-publication-behind-an-INVALIDATE",
        "violation removedStaysRemoved",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-blocks-leave-as-they-come",
        "violation journalInItsOrder",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-answer-ahead-of-its-block",
        "violation journalInItsOrder",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-thread-publishes-behind-a-failure",
        "violation fateIsShared",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-writer-goes-on-by-the-other-pair",
        "violation fateIsShared",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-thread-serves-behind-a-failure",
        "violation fateIsShared",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-window-counts-from-the-answer-s-arrival",
        "violation oneHostServes",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-INVALIDATE-passed-over-in-such-a-window",
        "violation removedStaysRemoved",
    ),
    (
        "one-writer-submits-for-every-fill-thread-model",
        "writer-control-block-of-a-withdrawn-tenure-stays-in-its-ring",
        "violation withdrawalEnds",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-pair-over-two-blocks",
        "violation startsAsToday",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-pair-over-two-blocks-with-a-capture-between",
        "violation givesNoMore",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-removal-of-a-pair-with-another-cause",
        "violation startsAsToday",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-no-check-of-a-wrong-base",
        "violation startsAsToday",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-check-of-the-last-insert-alone",
        "violation startsAsToday",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-failed-check-ends-the-log",
        "violation givesNoMore",
    ),
    (
        "short-insert-rows-start-as-todays-records-model",
        "rows-control-check-of-the-bases",
        "violation refusesForACause",
    ),
];

fn later_citations(obligations: &Value) -> Vec<(&str, &str, &str)> {
    let born = crate::quint_check::names_tests::born();
    let runner = crate::quint_check::DISPATCH.cases(&top().join("quint"));
    let runner = runner.expect("the runner lists its cases");
    let added = json::parse_unique(include_str!("../quint_check/added_cases.json"))
        .expect("the added cases are JSON");
    let added: BTreeSet<&str> = array(get(&added, "cases"))
        .iter()
        .map(|case| text(get(case, "name")))
        .collect();
    let later = |name: &str| {
        let mut own = runner.iter().map(Case::fields);
        let listed = own.any(|f| f.name == name && born.iter().any(|b| b.family == f.family));
        listed || added.contains(name)
    };
    let mut cited = Vec::new();
    for record in array(get(obligations, "records")) {
        if text(get(record, "job")) != "quint" {
            continue;
        }
        for control in array(get(record, "controls")) {
            let name = text(get(control, "test"));
            if later(name) {
                let violation = text(get(control, "violation"));
                cited.push((text(get(record, "id")), name, violation));
            }
        }
    }
    cited
}

#[test]
fn each_control_of_an_added_case_or_a_listed_family_is_cited_once_by_its_record() {
    let obligations = tree_json("verification/obligations.json");
    fn sorted<T: Ord>(mut cited: Vec<T>) -> Vec<T> {
        cited.sort_unstable();
        cited
    }
    let stated = sorted(CITED.to_vec());
    assert_eq!(sorted(later_citations(&obligations)), stated);
    let edited = |edit: &dyn Fn(&mut Vec<Value>, usize, usize)| {
        let mut planted = obligations.clone();
        let Value::Object(document) = &mut planted else {
            panic!("the obligations are an object");
        };
        let Some(Value::Array(records)) = document.get_mut("records") else {
            panic!("the obligations hold records");
        };
        let at = |id: &str| {
            let named = |record: &Value| text(get(record, "id")) == id;
            records.iter().position(named).expect("a cited record")
        };
        let (starting, mint) = (at(CITED[0].0), at(CITED[28].0));
        edit(records, starting, mint);
        planted
    };
    let controls = |record: &mut Value| {
        let Value::Object(record) = record else {
            panic!("a record is an object");
        };
        let Some(Value::Array(controls)) = record.get_mut("controls") else {
            panic!("a record holds controls");
        };
        std::mem::take(controls)
    };
    let placed = |record: &mut Value, placed: Vec<Value>| {
        let Value::Object(record) = record else {
            panic!("a record is an object");
        };
        record.insert("controls", Value::Array(placed));
    };
    let cites = |control: &Value| text(get(control, "test")) == CITED[28].1;
    let lost = edited(&|records, _, mint| {
        let mut held = controls(&mut records[mint]);
        held.retain(|control| !cites(control));
        placed(&mut records[mint], held);
    });
    let fewer = sorted([&CITED[..28], &CITED[29..]].concat());
    assert_eq!(sorted(later_citations(&lost)), fewer);
    let repeated = edited(&|records, _, mint| {
        let mut held = controls(&mut records[mint]);
        let again = held.iter().find(|control| cites(control)).cloned();
        held.extend(again);
        placed(&mut records[mint], held);
    });
    assert_eq!(later_citations(&repeated).len(), CITED.len() + 1);
    let exchanged = edited(&|records, starting, mint| {
        let mut held = controls(&mut records[mint]);
        let at = held.iter().position(cites).expect("the mint's citation");
        let moved = held.remove(at);
        placed(&mut records[mint], held);
        let mut held = controls(&mut records[starting]);
        held.push(moved);
        placed(&mut records[starting], held);
    });
    let moved = sorted(later_citations(&exchanged));
    assert_eq!(moved.len(), CITED.len());
    assert_ne!(moved, stated);
    let swapped = edited(&|records, starting, _| {
        let mut held = controls(&mut records[starting]);
        held.reverse();
        placed(&mut records[starting], held);
    });
    assert_ne!(later_citations(&swapped), CITED);
    assert_eq!(sorted(later_citations(&swapped)), stated);
}

#[test]
fn the_partition_covers_the_committed_declaration_including_blocked_cases() {
    let registry = tree_json("verification/quint/expected.json");
    let declared: Vec<&str> = array(get(&registry, "tests")).iter().map(text).collect();
    let built: Vec<Case> = declared
        .iter()
        .map(|name| {
            let mut fields = CaseFields::new(*name);
            fields.command = Command::Typecheck;
            Case::try_from(fields).expect("a typecheck case validates")
        })
        .collect();
    let all = runner_cases(&built).expect("the declaration's names are unique");
    let shard = |index| -> BTreeSet<&str> {
        let selected = shard_cases(&all, index).expect("each shard selects cases");
        let names: BTreeSet<&str> = selected
            .iter()
            .map(|case| case.fields().name.as_str())
            .collect();
        assert_eq!(names.len(), selected.len(), "shard {index} repeats a case");
        names
    };
    let (left, right) = (shard(0), shard(1));
    assert_eq!(left.len() + right.len(), declared.len());
    assert!(!left.is_empty() && !right.is_empty());
    assert!(left.is_disjoint(&right));
    let both: BTreeSet<&str> = left.union(&right).copied().collect();
    assert_eq!(both, declared.iter().copied().collect::<BTreeSet<_>>());
    for (name, _) in object(get(&registry, "blocked")).iter() {
        assert!(
            both.contains(name.to_str().expect("a UTF-8 name")),
            "{name:?}"
        );
    }
}
