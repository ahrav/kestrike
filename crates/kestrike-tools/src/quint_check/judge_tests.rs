//! These cases check the judgment against rows recorded from the runner. Each row records a case, the
//! dispatch's three values, a log and a status, and the facts or the class and sentence the runner gave.
//! A rule's case holds the rows of the runner's cases and states that read the rule, and
//! `every_row_has_one_rule` checks that each row belongs to exactly one rule.

use std::sync::LazyLock;

use super::*;
use crate::json::Object;
use crate::quint_check::case_tests::{array, fields, object, text};
use crate::quint_check::{CaseFields, DISPATCH, Family, Traces, recorded_tests};
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("judge_recorded.json");
const SCRIPT: &[u8] = include_bytes!("../../../../quint/check.py");
const MODEL: &[u8] = include_bytes!("../../../../quint/session.qnt");

fn member(name: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(SCRIPT), name).unwrap()
}

static ROWS: LazyLock<Vec<Value>> = LazyLock::new(|| member("rows"));
static MODELS: LazyLock<Vec<Value>> = LazyLock::new(|| member("models"));
static RUNNER: LazyLock<Object> = LazyLock::new(|| {
    let [runner] = &member("runner")[..] else {
        panic!("one runner row")
    };
    object(runner).clone()
});

fn texts(v: &Value) -> Vec<String> {
    array(v).iter().map(|v| text(v).to_owned()).collect()
}

fn recorded_session() -> SessionModel {
    SessionModel {
        actions: texts(RUNNER.get("replay_actions").unwrap()),
        witnesses: texts(RUNNER.get("witnesses").unwrap()),
    }
}

fn get<'v>(row: &'v Value, key: &str) -> &'v Value {
    object(row)
        .get(key)
        .unwrap_or_else(|| panic!("row member {key}"))
}

fn source(row: &Value) -> &str {
    text(get(row, "source"))
}

fn refusal(v: &Value) -> Refusal {
    Refusal(text(object(v).get("sentence").unwrap()).to_owned())
}

type Dispatched = (
    Result<bool, Refusal>,
    Result<Option<Vec<Integer>>, Refusal>,
    Option<String>,
);

fn dispatched(row: &Value) -> Dispatched {
    let steps = match get(row, "steps") {
        Value::Null => Ok(None),
        Value::Array(steps) => Ok(Some(
            steps
                .iter()
                .map(|step| match step {
                    Value::Integer(n) => n.clone(),
                    other => panic!("a step count: {other:?}"),
                })
                .collect(),
        )),
        other => Err(refusal(other)),
    };
    let session = match get(row, "session") {
        Value::Bool(session) => Ok(*session),
        other => Err(refusal(other)),
    };
    let bound = match get(row, "bound") {
        Value::String(bound) => Some(bound.to_str().unwrap().to_owned()),
        _ => None,
    };
    (session, steps, bound)
}

fn recorded_verdict(row: &Value, case: &Case, session: &SessionModel) -> Result<Object, Refused> {
    let (family, steps, bound) = dispatched(row);
    let (log, status) = (text(get(row, "log")), get(row, "status"));
    verdict(case, log, status, family, steps, bound.as_deref(), session)
}

fn case(row: &Value) -> Case {
    let declared = get(row, "case");
    assert_eq!(object(declared).len(), 16, "{}", source(row));
    Case::try_from(fields(declared)).unwrap()
}

fn class(refused: &Refused) -> (&'static str, &str) {
    match refused {
        Refused::Mismatch(sentence) => ("mismatch", sentence),
        Refused::Incomplete(sentence) => ("incomplete", sentence),
        Refused::Value(sentence) => ("value", sentence),
        Refused::Key(sentence) => ("key", sentence),
    }
}

/// Each `RULES` entry pairs a rule's case with the sources of the rows it holds: a runner case by its
/// name less `test_`, a state by its label behind `state::`.
const RULES: &[(&str, &[&str])] = &[
    (
        "status_and_family_refuse_first",
        &[
            "every_dispatcher_refuses_an_undeclared_family",
            "only_the_session_family_takes_a_session_replay_or_simulation_verdict",
            "state::status-before-family",
        ],
    ),
    (
        "a_bound_replay_reports_its_counts",
        &[
            "core_replay_refuses_shortened_or_inflated_action_counts",
            "core_replay_refuses_incomplete_raw_logs",
        ],
    ),
    (
        "the_connect_replay_reaches_every_action",
        &[
            "a_connect_replay_needs_its_report_line_and_a_passing_test",
            "state::per-action-underscore",
            "state::per-action-arabic",
            "state::per-action-repeat",
            "state::per-action-repeat-first",
        ],
    ),
    (
        "model_actions_take_the_step_blocks_words",
        &[
            "the_replay_actions_are_the_models_init_and_step_actions",
            "state::actions-none",
            "state::actions-nested",
            "state::actions-blank-nondet",
            "state::actions-first-block",
        ],
    ),
    (
        "a_simulation_is_whole",
        &[
            "the_declared_traces_at_full_length_pass",
            "fewer_traces_than_declared_are_refused",
            "a_trace_that_ends_early_is_refused",
            "traces_without_a_step_are_refused",
            "a_simulation_needs_every_witness_line_and_its_lengths",
            "state::average-arabic",
            "state::average-trailing",
        ],
    ),
    (
        "a_tlc_case_ends_as_declared",
        &[
            "a_passing_case_needs_a_completed_check",
            "a_violation_needs_its_own_property_and_a_nonzero_exit",
            "a_tlc_case_needs_its_declared_outcome_as_the_one_terminal_line",
            "a_join_check_short_of_its_bound_is_refused",
            "a_passing_check_with_states_left_on_its_queue_is_refused",
            "state::no-explored-state",
            "state::recipe-end",
            "state::recipe-short",
            "state::depth-none",
        ],
    ),
    (
        "a_violation_is_ordered_and_bounded",
        &[
            "a_violation_at_another_step_than_declared_is_refused",
            "a_recipe_mutant_short_of_its_recipes_last_action_is_refused_until_it_declares_that_length",
            "a_recipe_mutant_trace_with_an_extra_malformed_state_header_is_refused",
            "a_recipe_case_without_a_mutation_may_violate_before_its_recipes_last_action",
            "a_trace_whose_states_are_not_numbered_one_to_n_in_order_is_refused",
            "a_non_ascii_duplicate_state_header_is_refused",
            "a_join_violation_inside_its_prefix_or_past_its_bound_is_refused",
            "a_join_violation_with_malformed_state_labels_is_refused",
            "a_violation_without_a_declared_length_needs_ordered_labels",
            "an_after_threshold_without_a_bound_is_a_lower_limit_alone",
            "state::arabic-header-invariant",
            "state::unassigned-label",
            "state::initial-state",
            "state::bound-spaces",
            "state::bound-spaces-past",
            "state::bound-underscore",
            "state::bound-underscore-past",
        ],
    ),
    (
        "a_lasso_is_one_loop",
        &[
            "the_broken_variant_needs_a_loop_with_a_mismatch_under_a_foreign_pending_handshake",
            "state::lasso-on-a-pass",
        ],
    ),
    (
        "a_typecheck_passes_on_a_whole_exit_without_an_error_word",
        &[
            "state::typecheck-later-letter",
            "state::typecheck-upper",
            "state::typecheck-joined",
            "state::typecheck-edge",
        ],
    ),
    (
        "each_command_judges_ok_and_violation",
        &[
            "state::typecheck-ok",
            "state::typecheck-violation",
            "state::replay-ok",
            "state::replay-violation",
            "state::simulate-ok",
            "state::simulate-violation",
            "state::tlc-ok",
            "state::tlc-violation",
        ],
    ),
    (
        "each_status_outside_a_whole_exit_refuses",
        &[
            "state::status-0",
            "state::status-1",
            "state::status-255",
            "state::status-256",
            "state::status--9",
            "state::status-124",
            "state::status-130",
            "state::status-137",
            "state::status-143",
            "state::status-False",
            "state::status-0.0",
            "state::status-nan",
        ],
    ),
    (
        "a_repeated_header_keeps_its_last_block",
        &["state::repeated-header"],
    ),
    (
        "a_temporal_violation_takes_unordered_labels",
        &[
            "state::temporal-unordered",
            "state::empty-invariant",
            "state::arabic-header-temporal",
        ],
    ),
    (
        "a_back_state_above_the_largest_block_refuses",
        &["state::back-one-above", "state::back-two-above"],
    ),
    (
        "a_witness_line_given_twice_keeps_its_last_counts",
        &["state::witness-twice-hit", "state::witness-twice-total"],
    ),
    (
        "a_malformed_per_action_pair_is_a_value_end",
        &[
            "state::per-action-triple",
            "state::per-action-bare",
            "state::per-action-word",
            "state::per-action-empty",
        ],
    ),
    (
        "an_average_that_reads_as_no_float_is_a_value_end",
        &["state::average-dots", "state::average-dot"],
    ),
    (
        "a_number_past_the_digit_limit_is_a_value_end",
        &[
            "state::long-distinct",
            "state::long-generated",
            "state::long-header",
            "state::back-long",
        ],
    ),
    (
        "a_loop_over_a_state_without_a_block_is_a_key_end",
        &["state::lasso-missing-block"],
    ),
    (
        "a_bound_that_int_refuses_is_a_value_end",
        &["state::bound-set", "state::bound-set-past"],
    ),
    (
        "a_pending_replay_refuses_with_the_binding",
        &["state::pending"],
    ),
];

fn named(row: &Value, name: &str) -> bool {
    let at = source(row);
    at == name || at.ends_with(&format!(".test_{name}"))
}

fn rule_rows<'r>(rows: &'r [Value], rule: &str) -> Vec<&'r Value> {
    let (_, names) = RULES.iter().find(|(name, _)| *name == rule).unwrap();
    names
        .iter()
        .flat_map(|name| {
            let found: Vec<_> = rows.iter().filter(|row| named(row, name)).collect();
            assert!(!found.is_empty(), "{rule}: no row of {name}");
            found
        })
        .collect()
}

fn hold_row(row: &Value) {
    let at = source(row);
    let judged = recorded_verdict(row, &case(row), &recorded_session());
    match (object(row).get("facts"), judged) {
        (Some(facts), Ok(judged)) => assert_eq!(&Value::Object(judged), facts, "{at}"),
        (None, Err(refused)) => {
            let want = object(get(row, "refused"));
            let (kind, sentence) = class(&refused);
            assert_eq!(kind, text(want.get("class").unwrap()), "{at}: {sentence}");
            if want.get("composed") == Some(&Value::Bool(true)) {
                assert_eq!(sentence, text(want.get("sentence").unwrap()), "{at}");
            }
        }
        (want, judged) => panic!("{at}: recorded {want:?}, judged {judged:?}"),
    }
}

fn hold(rule: &str) {
    for row in rule_rows(&ROWS, rule) {
        hold_row(row);
    }
}

macro_rules! rules {
    ($($rule:ident),* $(,)?) => {
        $(
            #[test]
            fn $rule() {
                hold(stringify!($rule));
            }
        )*
    };
}

rules!(
    status_and_family_refuse_first,
    a_bound_replay_reports_its_counts,
    the_connect_replay_reaches_every_action,
    a_simulation_is_whole,
    a_tlc_case_ends_as_declared,
    a_violation_is_ordered_and_bounded,
    a_lasso_is_one_loop,
    a_typecheck_passes_on_a_whole_exit_without_an_error_word,
    each_command_judges_ok_and_violation,
    each_status_outside_a_whole_exit_refuses,
    a_repeated_header_keeps_its_last_block,
    a_temporal_violation_takes_unordered_labels,
    a_back_state_above_the_largest_block_refuses,
    a_witness_line_given_twice_keeps_its_last_counts,
    a_malformed_per_action_pair_is_a_value_end,
    an_average_that_reads_as_no_float_is_a_value_end,
    a_number_past_the_digit_limit_is_a_value_end,
    a_loop_over_a_state_without_a_block_is_a_key_end,
    a_bound_that_int_refuses_is_a_value_end,
);

#[test]
fn model_actions_take_the_step_blocks_words() {
    for row in rule_rows(&MODELS, "model_actions_take_the_step_blocks_words") {
        let judged = model_actions(text(get(row, "text")));
        match object(row).get("actions") {
            Some(actions) => assert_eq!(judged.unwrap(), texts(actions), "{}", source(row)),
            None => assert_eq!(judged.unwrap_err().0, text(get(row, "refused"))),
        }
    }
    let blobs: std::collections::BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    if blob_id::<sha1::Sha1>(MODEL) == blobs["quint/session.qnt"] {
        let text = crate::text::newlines(String::from_utf8(MODEL.to_vec()).unwrap());
        assert_eq!(SessionModel::new(&text).unwrap(), recorded_session());
    }
}

#[test]
fn the_runner_counts_are_the_recorded_ones() {
    let count = |key| text(RUNNER.get(key).unwrap()).to_owned();
    assert_eq!(
        (count("samples"), count("steps")),
        (SAMPLES.into(), STEPS.into())
    );
    assert_eq!(
        RUNNER.get("replay_traces"),
        Some(&Value::Integer(REPLAY_TRACES.into()))
    );
}

#[test]
fn every_row_has_one_rule() {
    for row in ROWS.iter().chain(MODELS.iter()) {
        let rules: Vec<_> = RULES
            .iter()
            .filter(|(_, names)| names.iter().any(|name| named(row, name)))
            .map(|(rule, _)| rule)
            .collect();
        assert_eq!(rules.len(), 1, "{}: {rules:?}", source(row));
    }
}

#[test]
fn a_changed_runner_blob_fails_the_rows() {
    let mut changed = SCRIPT.to_vec();
    changed.push(b'\n');
    let refused = recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(&changed), "rows");
    assert!(refused.unwrap_err().starts_with("recorded.blob is "));
    let blobs: Vec<_> = recorded_tests::blobs(DOCUMENT).unwrap();
    for path in [
        "quint/session.qnt",
        "scripts/test-quint-check.py",
        "scripts/test-judge-quint.py",
    ] {
        assert!(blobs.iter().any(|(name, _)| name == path), "{path}");
    }
}

const MADE: Family = Family {
    constants: &[("BOUND", "4")],
    module: &super::super::dispatch::Module {
        witness_model: None,
        cases: |_| Ok(Vec::new()),
    },
    inputs: |_, _| Ok(Vec::new()),
    argv: |_, _, _, _, _| Ok(Vec::new()),
    binds_traces: Traces::Pending,
};

#[test]
fn a_pending_replay_refuses_with_the_binding() {
    const TABLE: Dispatch = Dispatch(&[("made", &MADE)]);
    let [row] = &rule_rows(&ROWS, "a_pending_replay_refuses_with_the_binding")[..] else {
        panic!("one pending row")
    };
    let recorded = object(get(row, "refused"));
    assert_eq!(
        (
            text(recorded.get("class").unwrap()),
            text(recorded.get("sentence").unwrap())
        ),
        ("value", "stray: family made has no replay verdict")
    );
    let status = get(row, "status");
    let judged = judge(
        &TABLE,
        &case(row),
        text(get(row, "log")),
        status,
        &recorded_session(),
    );
    assert_eq!(
        class(&judged.unwrap_err()),
        ("value", "stray: the made replay requires committed traces")
    );
}

#[test]
fn judge_takes_the_dispatch_values_of_its_case() {
    let session = recorded_session();
    let mut judged = 0;
    for row in ROWS.iter() {
        let case = case(row);
        if case.fields().family != "session" || named(row, "state::pending") {
            continue;
        }
        let (log, status) = (text(get(row, "log")), get(row, "status"));
        assert_eq!(
            judge(&DISPATCH, &case, log, status, &session),
            recorded_verdict(row, &case, &session),
            "{}",
            source(row)
        );
        judged += 1;
    }
    assert!(judged > 50, "{judged}");
    const TABLE: Dispatch = Dispatch(&[("made", &MADE)]);
    let violation = "1 states generated, 1 distinct states found, 0 states left on queue\nError: Invariant q_inv is violated.\n[violation] Found an issue\nState 1: a\nState 2: b\nState 3: c\n";
    let made = |family: &str, after| {
        Case::try_from(CaseFields {
            family: family.into(),
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            after: Some(Integer::from(after as u64)),
            ..CaseFields::new("stray")
        })
        .unwrap()
    };
    let status = Value::Integer(Integer::from(1u64));
    let facts = judge(&TABLE, &made("made", 2), violation, &status, &session).unwrap();
    assert_eq!(
        facts.get("trace"),
        Some(&Value::Integer(Integer::from(3u64)))
    );
    let past = violation.replace(
        "State 3: c\n",
        "State 3: c\nState 4: d\nState 5: e\nState 6: f\n",
    );
    let refused = judge(&TABLE, &made("made", 2), &past, &status, &session).unwrap_err();
    assert!(
        class(&refused).1.ends_with("with 2 < N <= 5"),
        "{refused:?}"
    );
    for (family, sentence) in [
        ("nope", "stray: unknown family nope"),
        ("tenure", "stray: family tenure is not registered"),
    ] {
        let refused = judge(&TABLE, &made(family, 2), violation, &status, &session).unwrap_err();
        assert_eq!(class(&refused), ("value", sentence));
    }
}
