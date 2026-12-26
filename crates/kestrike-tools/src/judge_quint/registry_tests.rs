//! The cases hold the registry rules to `registry_recorded.json`, whose member `recorded` names the
//! commit, the interpreter's release, the recorder's command and the blob of each file the recorder
//! loaded. Each row names its function, its input's source, its edits of the recorded registry or
//! case list, and what the function returned or raised.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{
    Pinned, blocked_cases, check_entries, counted, declared_cases, entry, mark_blocked, outcome,
    runner_cases, shard_cases,
};
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Object, Value};
use crate::quint_check::{Case, CaseFields, Command, Expected};
use crate::text::Text;

static RECORDED: LazyLock<Value> =
    LazyLock::new(|| recorded_document(include_str!("registry_recorded.json")));

/// A recorded document names each member once at every level.
fn recorded_document(content: &str) -> Value {
    json::parse_unique(content).unwrap_or_else(|error| panic!("a recorded document: {error}"))
}

macro_rules! replayed {
    (@source $test:ident) => { stringify!($test) };
    (@source $test:ident $source:literal) => { $source };
    ($($(#[$meta:meta])* $test:ident $(= $source:literal)?,)*) => {
        /// `SOURCES` lists the `from` values that select rows for each replay test.
        const SOURCES: &[&str] = &[$(replayed!(@source $test $($source)?)),*];
        $(
            $(#[$meta])*
            #[test]
            fn $test() {
                replay(replayed!(@source $test $($source)?));
            }
        )*
    };
}

replayed! {
    the_registry_restates_every_runner_case_with_its_outcome_and_count,
    the_declaration_lists_every_runner_case,
    a_name_the_declaration_repeats_is_drift,
    a_name_the_runner_declares_twice_is_drift,
    a_declaration_other_than_the_runners_cases_is_a_tool_failure,
    a_registry_without_an_entry_or_with_a_stray_entry_is_drift,
    the_judge_applies_the_registry_checks_to_a_run,
    an_outcome_other_than_the_runners_is_drift,
    a_missing_count_or_a_count_beside_another_outcome_is_drift,
    a_fixture_without_a_usable_registry_count_reaches_the_named_drift,
    a_count_other_than_a_positive_integer_or_another_field_is_drift,
    a_blocked_name_absent_from_declared_cases_is_refused,
    a_passing_blocked_case_reports_its_gate_and_receives_no_credit,
    unblocked_cases_keep_their_outcomes_and_credit,
    an_empty_gate_is_refused = "pins_refuses_what_the_judge_refuses_apart_from_the_cases_map",
    the_shards_of_the_recorded_cases_are_the_scripts =
        "the_partition_covers_the_committed_declaration_including_blocked_cases",
    /// The composed rows include `tests` objects, whose keys [`declared_cases`] and [`blocked_cases`]
    /// read as the declared names and whose counts above 1 [`declared_cases`] refuses as repeats.
    each_composed_row_holds = "composed",
}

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

fn optional(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        other => Some(text(other).to_owned()),
    }
}

fn expected(value: &Value) -> Expected {
    match text(value) {
        "ok" => Expected::Ok,
        "violation" => Expected::Violation,
        other => panic!("an outcome, not {other}"),
    }
}

fn case(fields: &Value) -> Case {
    let mut built = CaseFields::new(text(get(fields, "name")));
    built.command = match text(get(fields, "command")) {
        "tlc" => Command::Tlc,
        "typecheck" => Command::Typecheck,
        "replay" => Command::Replay,
        "simulate" => Command::Simulate,
        other => panic!("a command, not {other}"),
    };
    built.expected = expected(get(fields, "expected"));
    built.invariant = optional(get(fields, "invariant"));
    built.temporal = optional(get(fields, "temporal"));
    text(get(fields, "family")).clone_into(&mut built.family);
    Case::try_from(built).expect("a recorded case validates")
}

fn recorded_case(name: &str) -> Case {
    let fields = array(get(&RECORDED, "cases"))
        .iter()
        .find(|fields| text(get(fields, "name")) == name)
        .unwrap_or_else(|| panic!("a recorded case {name}"));
    case(fields)
}

/// Where `row` has no member `cases`, `cases` returns the recorded cases. Otherwise each text of the
/// member names a recorded case, and each object names one, `like`, under the name `name` and with
/// the members `expected` and `invariant` the object gives in place of the recorded ones; an object
/// accepts only `like`, `name`, `expected` and `invariant`.
fn cases(row: &Value) -> Vec<Case> {
    match object(row).get("cases") {
        None => array(get(&RECORDED, "cases"))
            .iter()
            .map(|fields| recorded_case(text(get(fields, "name"))))
            .collect(),
        Some(specs) => array(specs)
            .iter()
            .map(|spec| match spec {
                Value::String(_) => recorded_case(text(spec)),
                _ => {
                    for (member, _) in object(spec).iter() {
                        assert!(
                            ["like", "name", "expected", "invariant"]
                                .contains(&member.to_str().expect("a UTF-8 member")),
                            "a case spec member {member:?}"
                        );
                    }
                    let like = recorded_case(text(get(spec, "like")));
                    let mut fields = like.fields().clone();
                    text(get(spec, "name")).clone_into(&mut fields.name);
                    if let Some(value) = object(spec).get("expected") {
                        fields.expected = expected(value);
                    }
                    if let Some(invariant) = object(spec).get("invariant") {
                        fields.invariant = optional(invariant);
                    }
                    Case::try_from(fields).expect("a renamed case validates")
                }
            })
            .collect(),
    }
}

/// `registry` applies the row's edits to a copy of the recorded registry, each
/// `["set", path, value]` or `["delete", path]`.
fn registry(row: &Value) -> Object {
    let mut registry = get(&RECORDED, "registry").clone();
    let edits = object(row).get("registry").map_or(&[][..], array);
    for edit in edits {
        let edit = array(edit);
        let path: Vec<&str> = array(&edit[1]).iter().map(text).collect();
        let (last, parents) = path.split_last().expect("a path of one key or more");
        let mut target = &mut registry;
        for key in parents {
            let Value::Object(members) = target else {
                panic!("an object at {key}");
            };
            target = members.get_mut(key).expect("the edited member");
        }
        let Value::Object(members) = target else {
            panic!("an object at {last}");
        };
        match text(&edit[0]) {
            "set" => members.insert(*last, edit[2].clone()),
            "delete" => {
                members.remove(last).expect("the deleted member");
            }
            other => panic!("an edit, not {other}"),
        }
    }
    match registry {
        Value::Object(registry) => registry,
        other => panic!("an object, not {other:?}"),
    }
}

fn names<'c>(cases: impl IntoIterator<Item = &'c Case>) -> Value {
    Value::Array(
        cases
            .into_iter()
            .map(|case| Value::String(Text::from(case.fields().name.as_str())))
            .collect(),
    )
}

fn index(row: &Value) -> u64 {
    match get(row, "index") {
        Value::Integer(index) => index.to_string().parse().expect("an index of u64"),
        other => panic!("an index, not {other:?}"),
    }
}

/// `call` runs the row's function on the row's inputs and gives a list of cases as their names and
/// the success of `check_entries` as `null`. A function of one case reads the last case of its name,
/// the one a mapping keyed by name holds.
fn call(row: &Value) -> Result<Value, Error> {
    let registry = registry(row);
    let cases = cases(row);
    let named = |key| {
        let wanted = text(get(row, key));
        cases
            .iter()
            .rev()
            .find(|case| case.fields().name == wanted)
            .unwrap_or_else(|| panic!("a case {wanted}"))
    };
    Ok(match text(get(row, "function")) {
        "outcome" => Value::String(Text::from(outcome(named("case")))),
        "counted" => Value::Bool(counted(named("case"))),
        "entry" => Value::Object(entry(named("case"), object(row).get("distinct"))),
        "runner_cases" => names(runner_cases(&cases)?.as_slice()),
        "declared_cases" => {
            let pinned = match get(row, "pinned") {
                Value::Bool(true) => Pinned::Checked,
                Value::Bool(false) => Pinned::Unchecked,
                other => panic!("a flag, not {other:?}"),
            };
            names(declared_cases(&registry, &cases, pinned)?.as_slice())
        }
        "check_entries" => {
            check_entries(registry.get("cases"), &runner_cases(&cases)?)?;
            Value::Null
        }
        "blocked_cases" => Value::Object(blocked_cases(&registry)?),
        "shard_cases" => names(shard_cases(&runner_cases(&cases)?, index(row))?),
        "mark_blocked" => {
            let outcomes = object(get(row, "outcomes")).clone();
            Value::Object(mark_blocked(outcomes, &registry)?)
        }
        other => panic!("a function, not {other}"),
    })
}

/// `held` asserts that `found` is the row's `returned` value in its member order, or the row's
/// `raised` class with its `reason`; a refusal also carries `Code::ToolFailure`, whose exit is the
/// row's `code`. The class `AttributeError` matches `Error::Type`.
fn held(row: &Value, found: &Result<Value, Error>) {
    let shown = json::line(row);
    if let Some(returned) = object(row).get("returned") {
        match found {
            Ok(value) => assert_eq!(json::line(value), json::line(returned), "{shown}"),
            Err(error) => panic!("{shown}: {error:?}"),
        }
        return;
    }
    let reason = text(get(row, "reason"));
    match (text(get(row, "raised")), found) {
        ("Refusal", Err(Error::Refusal(refusal))) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{shown}");
            let exit = Value::Integer(u64::from(refusal.code().exit()).into());
            assert_eq!(&exit, get(row, "code"), "{shown}");
            assert_eq!(refusal.reason(), reason, "{shown}");
        }
        ("KeyError", Err(Error::Key(found))) => assert_eq!(found, reason, "{shown}"),
        ("TypeError" | "AttributeError", Err(Error::Type(found))) => {
            assert_eq!(found, reason, "{shown}");
        }
        (raised, found) => panic!("{shown}: the script raised {raised}, the library {found:?}"),
    }
}

fn rows() -> &'static [Value] {
    array(get(&RECORDED, "rows"))
}

/// `replay` holds every row from `source` that names no `difference` to its recorded result.
fn replay(source: &str) {
    let chosen: Vec<&Value> = rows()
        .iter()
        .filter(|row| text(get(row, "from")) == source)
        .filter(|row| object(row).get("difference").is_none())
        .collect();
    assert!(!chosen.is_empty(), "{source} has rows");
    for row in chosen {
        held(row, &call(row));
    }
}

#[test]
fn every_row_names_a_replayed_source() {
    let unique: BTreeSet<&str> = SOURCES.iter().copied().collect();
    assert_eq!(unique.len(), SOURCES.len(), "{SOURCES:?}");
    for row in rows() {
        let source = text(get(row, "from"));
        assert!(SOURCES.contains(&source), "{}", json::line(row));
        if let Some(difference) = object(row).get("difference") {
            assert!(
                ["tests-type", "words"].contains(&text(difference)),
                "{}",
                json::line(row)
            );
        }
    }
}

/// Each tuple holds the function name, the `difference` kind, the edited registry's `tests` value
/// and the expected reason of `Error::Type` (`tests-type`) or of the refusal (`words`).
fn differences() -> Vec<(&'static str, &'static str, Value, String)> {
    let declared = array(get(get(&RECORDED, "registry"), "tests"));
    let with = |extra: Vec<Value>| Value::Array(declared.iter().cloned().chain(extra).collect());
    let string = |value: &str| Value::String(Text::from(value));
    let int = |value: u64| Value::Integer(value.into());
    let of_type =
        |name: &str| format!("the declaration's tests are of type {name}, not a list of names");
    let holding = |shown: &str| format!("the declaration's tests hold {shown}, which is no name");
    let mut rows = vec![
        (
            "declared_cases",
            "tests-type",
            string("safety"),
            of_type("str"),
        ),
        (
            "declared_cases",
            "tests-type",
            string("aab"),
            of_type("str"),
        ),
        ("declared_cases", "tests-type", int(7), of_type("int")),
        (
            "declared_cases",
            "tests-type",
            Value::Float(7.5),
            of_type("float"),
        ),
        (
            "declared_cases",
            "tests-type",
            Value::Bool(true),
            of_type("bool"),
        ),
        (
            "declared_cases",
            "tests-type",
            Value::Null,
            of_type("NoneType"),
        ),
        (
            "declared_cases",
            "tests-type",
            with(vec![int(1)]),
            holding("1"),
        ),
        (
            "declared_cases",
            "tests-type",
            with(vec![Value::Null]),
            holding("None"),
        ),
        (
            "declared_cases",
            "tests-type",
            with(vec![Value::Object(Object::new())]),
            holding("{}"),
        ),
        (
            "declared_cases",
            "tests-type",
            with(vec![Value::Array(vec![string("safety")])]),
            holding("['safety']"),
        ),
        (
            "declared_cases",
            "tests-type",
            with(vec![int(1), Value::Null]),
            holding("1"),
        ),
        ("declared_cases", "tests-type", string("ab"), of_type("str")),
        (
            "declared_cases",
            "words",
            with(vec![string("\u{378}")]),
            "the declaration names ['\u{378}'] the runner lacks and omits []".to_owned(),
        ),
    ];
    for (tests, reason) in [
        (string("detect-progress"), of_type("str")),
        (string("xdetect-progressx"), of_type("str")),
        (string("detect"), of_type("str")),
        (int(7), of_type("int")),
        (Value::Null, of_type("NoneType")),
        (with(vec![int(1)]), holding("1")),
        (with(vec![int(1), Value::Null]), holding("1")),
    ] {
        rows.push(("blocked_cases", "tests-type", tests, reason));
    }
    rows
}

/// Each row that names a `difference` matches one tuple of [`differences`] by its function and its
/// edited `tests`, each tuple matches one row, and the library returns the tuple's reason on the
/// row's inputs. The `words` row's recorded reason holds the escape `\u0378` in the code point's place.
#[test]
fn each_stated_difference_is_its_listed_error() {
    let listed = differences();
    let mut matched = vec![0usize; listed.len()];
    for row in rows()
        .iter()
        .filter(|row| object(row).get("difference").is_some())
    {
        let shown = json::line(row);
        let tests = registry(row)
            .get("tests")
            .cloned()
            .expect("the row sets tests");
        let function = text(get(row, "function"));
        let at = listed
            .iter()
            .position(|(listed, _, value, _)| *listed == function && *value == tests)
            .unwrap_or_else(|| panic!("a listed difference for {shown}"));
        matched[at] += 1;
        let (_, kind, _, reason) = &listed[at];
        assert_eq!(text(get(row, "difference")), *kind, "{shown}");
        match (call(row), *kind) {
            (Err(Error::Type(found)), "tests-type") => assert_eq!(&found, reason, "{shown}"),
            (Err(Error::Refusal(refusal)), "words") => {
                assert_eq!(refusal.code(), Code::ToolFailure, "{shown}");
                assert_eq!(refusal.reason(), reason, "{shown}");
                let script = text(get(row, "reason"));
                assert_ne!(script, reason.as_str(), "{shown}");
                assert_eq!(script.replace("\\u0378", "\u{378}"), *reason, "{shown}");
            }
            (found, _) => panic!("{shown}: {found:?}"),
        }
    }
    assert!(matched.iter().all(|count| *count == 1), "{matched:?}");
}

fn tree_json(path: &str) -> Value {
    let content =
        fs::read_to_string(top().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
    json::parse_unique(&content).unwrap_or_else(|error| panic!("{path}: {error:?}"))
}

fn unequal<'c>(entries: &Value, controls: &'c [Value]) -> Vec<&'c str> {
    controls
        .iter()
        .filter(|control| {
            get(get(entries, text(get(control, "test"))), "outcome") != get(control, "control_text")
        })
        .map(|control| text(get(control, "test")))
        .collect()
}

fn sharded(name: &str, built: &super::RunnerCases<'_>, shard: &Value) {
    let shard = match shard {
        Value::Integer(shard) => shard.to_string().parse().expect("a shard of u64"),
        other => panic!("a shard, not {other:?}"),
    };
    let selected = shard_cases(built, shard).expect("the stated shard selects the case");
    assert_eq!(selected.len(), 1, "{name}");
    assert!(shard_cases(built, 1 - shard).is_err(), "{name}");
}

/// Each cited Quint control of a recorded family appears in exactly one source: the recorded
/// controls or `added_cases.json`. For recorded controls, the registry outcome matches both the
/// row's `control_text` and [`outcome`] for the case built from the row's `case` field. The
/// rows that the recorded document's member `written` lists were written by hand: for each of
/// them this test holds the row's `control_text` to [`outcome`] for the row's case and to the
/// registry's entry, and the row's `shard` to the shard in which [`shard_cases`] selects the case.
/// For each row of `added_cases.json`, the registry outcome matches both the row's `outcome` and
/// [`outcome`] for the runner's case of that name, and [`shard_cases`] selects the case in the row's
/// `shard`.
///
/// The comparison covers cited controls of recorded families. For each family listed in
/// `tests/quint_starts/born_in_rust.json`, `tests/quint_<family>_cli.rs` checks registry entries against
/// the tool's listing, and the receipt verifier checks each control's violation text at admission.
#[test]
fn each_cited_control_entry_is_its_control_text() {
    let obligations = tree_json("verification/obligations.json");
    let born = crate::quint_check::names_tests::born();
    let runner = crate::quint_check::DISPATCH.cases(&top().join("quint"));
    let runner = runner.expect("the runner lists its cases");
    let listed = |name: &str| {
        let mut own = runner.iter().map(Case::fields);
        own.any(|f| f.name == name && born.iter().any(|b| b.family == f.family))
    };
    let cited: BTreeSet<&str> = array(get(&obligations, "records"))
        .iter()
        .filter(|record| text(get(record, "job")) == "quint")
        .flat_map(|record| array(get(record, "controls")))
        .map(|control| text(get(control, "test")))
        .filter(|name| !listed(name))
        .collect();
    assert!(!cited.is_empty());
    let controls = array(get(&RECORDED, "controls"));
    let recorded: BTreeSet<&str> = controls
        .iter()
        .map(|control| text(get(control, "test")))
        .collect();
    assert_eq!(controls.len(), recorded.len());
    let added = json::parse_unique(include_str!("../quint_check/added_cases.json"))
        .expect("the added cases are JSON");
    let added = array(get(&added, "cases"));
    let stated = added.iter().map(|case| text(get(case, "name")));
    let stated: BTreeSet<&str> = stated.filter(|name| cited.contains(name)).collect();
    assert!(recorded.is_disjoint(&stated), "{stated:?}");
    assert_eq!(
        cited,
        recorded.union(&stated).copied().collect::<BTreeSet<_>>()
    );
    let registry = tree_json("verification/quint/expected.json");
    let entries = get(&registry, "cases");
    assert_eq!(unequal(entries, controls), Vec::<&str>::new());
    let first = text(get(&controls[0], "test"));
    let mut planted = entries.clone();
    let Value::Object(pins) = &mut planted else {
        panic!("a cases map");
    };
    let Some(Value::Object(pin)) = pins.get_mut(first) else {
        panic!("an entry for {first}");
    };
    let spaced = format!("{} ", text(pin.get("outcome").expect("an outcome")));
    pin.insert("outcome", Value::String(Text::from(spaced)));
    assert_eq!(unequal(&planted, controls), [first]);
    for control in controls {
        let name = text(get(control, "test"));
        let stated = get(control, "control_text");
        let built = [case(get(control, "case"))];
        let built = runner_cases(&built).expect("one case has a unique name");
        let built_case = &built.as_slice()[0];
        assert_eq!(built_case.fields().name, name);
        assert_eq!(outcome(built_case), text(get(control, "outcome")), "{name}");
        assert_eq!(outcome(built_case), text(stated), "{name}");
        sharded(name, &built, get(control, "shard"));
    }
    let runner = super::roster(&top()).expect("the runner lists its cases");
    for control in added {
        let name = text(get(control, "name"));
        let stated = get(control, "outcome");
        assert_eq!(get(get(entries, name), "outcome"), stated, "{name}");
        let declared: Vec<Case> = runner
            .iter()
            .filter(|case| case.fields().name == name)
            .cloned()
            .collect();
        assert_eq!(declared.len(), 1, "{name}");
        let built = runner_cases(&declared).expect("one case has a unique name");
        assert_eq!(outcome(&built.as_slice()[0]), text(stated), "{name}");
        sharded(name, &built, get(control, "shard"));
    }
}

const CITED: [(&str, &str, &str); 35] = [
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
        "mint-single-reach-tenure-model",
        "mint-mutant-write-skips-a-version-at-the-write",
        "violation InDomain",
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
];

fn unrecorded_citations(obligations: &Value) -> Vec<(&str, &str, &str)> {
    let born = crate::quint_check::names_tests::born();
    let runner = crate::quint_check::DISPATCH.cases(&top().join("quint"));
    let runner = runner.expect("the runner lists its cases");
    let added = json::parse_unique(include_str!("../quint_check/added_cases.json"))
        .expect("the added cases are JSON");
    let added: BTreeSet<&str> = array(get(&added, "cases"))
        .iter()
        .map(|case| text(get(case, "name")))
        .collect();
    let unrecorded = |name: &str| {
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
            if unrecorded(name) {
                let violation = text(get(control, "violation"));
                cited.push((text(get(record, "id")), name, violation));
            }
        }
    }
    cited
}

#[test]
fn each_control_outside_the_recorded_controls_is_cited_once_by_its_record_with_its_violation() {
    let obligations = tree_json("verification/obligations.json");
    fn sorted<T: Ord>(mut cited: Vec<T>) -> Vec<T> {
        cited.sort_unstable();
        cited
    }
    let stated = sorted(CITED.to_vec());
    assert_eq!(sorted(unrecorded_citations(&obligations)), stated);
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
        let (starting, mint) = (at(CITED[0].0), at(CITED[8].0));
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
    let cites = |control: &Value| text(get(control, "test")) == CITED[8].1;
    let lost = edited(&|records, _, mint| {
        let mut held = controls(&mut records[mint]);
        held.retain(|control| !cites(control));
        placed(&mut records[mint], held);
    });
    let fewer = sorted([&CITED[..8], &CITED[9..]].concat());
    assert_eq!(sorted(unrecorded_citations(&lost)), fewer);
    let repeated = edited(&|records, _, mint| {
        let mut held = controls(&mut records[mint]);
        let again = held.iter().find(|control| cites(control)).cloned();
        held.extend(again);
        placed(&mut records[mint], held);
    });
    assert_eq!(unrecorded_citations(&repeated).len(), CITED.len() + 1);
    let exchanged = edited(&|records, starting, mint| {
        let mut held = controls(&mut records[mint]);
        let at = held.iter().position(cites).expect("the mint's citation");
        let moved = held.remove(at);
        placed(&mut records[mint], held);
        let mut held = controls(&mut records[starting]);
        held.push(moved);
        placed(&mut records[starting], held);
    });
    let moved = sorted(unrecorded_citations(&exchanged));
    assert_eq!(moved.len(), CITED.len());
    assert_ne!(moved, stated);
    let swapped = edited(&|records, starting, _| {
        let mut held = controls(&mut records[starting]);
        held.reverse();
        placed(&mut records[starting], held);
    });
    assert_ne!(unrecorded_citations(&swapped), CITED);
    assert_eq!(sorted(unrecorded_citations(&swapped)), stated);
}

const COMMIT: &str = "5ee15d89641a60ba4d06359939ff56cf217aa71d";

/// The blob ID that `git rev-parse <commit>:verification/quint/expected.json` prints for [`COMMIT`].
const REGISTRY_BLOB: &str = "5d56e023f22b525c5c9aa3431396ff7d945d72cd";

#[test]
fn the_head_names_its_commit_and_that_commit_s_blob_of_the_registry() {
    let head = get(&RECORDED, "recorded");
    assert_eq!(text(get(head, "commit")), COMMIT);
    let registry = get(get(head, "blobs"), "verification/quint/expected.json");
    assert_eq!(text(registry), REGISTRY_BLOB);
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
