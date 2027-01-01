//! These cases check the judgment against rows recorded from the runner. Each row records a case, the
//! dispatch's three values, a log and a status, and the facts or the class and sentence the runner gave.
//! A rule's case holds the rows of the runner's cases and states that read the rule, and
//! `every_row_has_one_rule` checks that each row belongs to exactly one rule.

use super::*;
use crate::json;
use crate::quint_check::case_tests::{array, fields, object, text};
use crate::quint_check::{
    CaseFields, DISPATCH, Declaration, Depth, Family, Trace, Traces, recorded_tests,
};
use crate::red_green::tree::blob_id;

#[test]
fn a_connect_report_requires_a_nonempty_action_declaration() {
    let log = format!(
        "q1 connect replay: traces={REPLAY_TRACES} actions={} longest=2 per_action=HELLO:1 agreement=all\ntest result: ok. 1 passed;\n",
        REPLAY_TRACES + 1
    );
    let declared = SessionModel {
        actions: vec!["HELLO".into()],
        witnesses: Vec::new(),
    };
    let case = Case::try_from(CaseFields {
        command: Command::Replay,
        ..CaseFields::new("connect-replay")
    })
    .unwrap();
    let status = Value::Integer(0u64.into());
    assert!(judge(&DISPATCH, &case, &log, &status, &declared).is_ok());
    assert!(
        matches!(judge(&DISPATCH, &case, &log, &status, &SessionModel::no_session()), Err(Refused::Value(reason)) if reason == "connect-replay: the session model declares no replay actions")
    );
}

const DOCUMENT: &str = include_str!("judge_recorded.json");
const MODEL: &[u8] = include_bytes!("../../../../quint/session.qnt");

fn member(name: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, name).unwrap()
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
    let recorded = object(v);
    assert!(
        matches!(recorded.get("composed"), Some(Value::Bool(_))),
        "{v:?}"
    );
    text(recorded.get("class").unwrap());
    Refusal(text(recorded.get("sentence").unwrap()).to_owned())
}

type Dispatched = (
    Result<bool, Refusal>,
    Result<Option<Vec<Integer>>, Refusal>,
    Option<String>,
);

/// A recorded `BOUND` refusal maps to `None` only beside a family refusal, which the judgment returns
/// first.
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
        Value::Null => None,
        Value::String(bound) => Some(bound.to_str().unwrap().to_owned()),
        refused @ Value::Object(_) if session.is_err() => {
            refusal(refused);
            None
        }
        other => panic!("{}: a bound {other:?}", source(row)),
    };
    (session, steps, bound)
}

fn case(row: &Value) -> Case {
    let declared = get(row, "case");
    assert_eq!(object(declared).len(), 16, "{}", source(row));
    Case::try_from(fields(declared)).unwrap()
}

/// The facts that [`super::verdict`] gives. No case here is the control of a regeneration, so none has a thread.
fn verdict(
    case: &Case,
    log: &str,
    status: &Value,
    family: Result<bool, Refusal>,
    steps: Result<Option<Vec<Integer>>, Refusal>,
    bound: Option<&str>,
    session: &SessionModel,
) -> Result<Object, Refused> {
    let (facts, thread) = super::verdict(case, log, status, family, steps, bound, session)?;
    assert_eq!(thread, None);
    Ok(facts)
}

fn class(refused: &Refused) -> (&'static str, &str) {
    match refused {
        Refused::Mismatch(sentence) => ("mismatch", sentence),
        Refused::Incomplete(sentence) => ("incomplete", sentence),
        Refused::Value(sentence) => ("value", sentence),
        Refused::Key(sentence) => ("key", sentence),
    }
}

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
    let judged = rejudged(row, text(get(row, "log")));
    match (object(row).get("facts"), judged) {
        (Some(facts), Ok(judged)) => assert_eq!(&Value::Object(judged), facts, "{at}"),
        (None, Err(refused)) => {
            let want = object(get(row, "refused"));
            let (kind, sentence) = class(&refused);
            let recorded = text(want.get("sentence").unwrap());
            assert_eq!(kind, text(want.get("class").unwrap()), "{at}: {sentence}");
            match want.get("composed") {
                Some(Value::Bool(true)) => assert_eq!(sentence, recorded, "{at}"),
                Some(Value::Bool(false)) if kind == "key" => {
                    assert_eq!(
                        sentence,
                        format!("the trace holds no state {recorded}"),
                        "{at}"
                    );
                }
                Some(Value::Bool(false)) => assert!(!sentence.is_empty(), "{at}"),
                other => panic!("{at}: composed {other:?}"),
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

/// Each rule is declared once, so its `RULES` entry and its test stand or go together; the test calls
/// `hold`, or the checker named after `by`, with the rule's name.
macro_rules! rules {
    ($($rule:ident $(by $check:ident)? => [$($source:literal),* $(,)?],)*) => {
        /// Each `RULES` entry pairs the rule's name with its row sources: a runner case by its name
        /// less `test_`, a state by its label behind `state::`.
        const RULES: &[(&str, &[&str])] = &[$((stringify!($rule), &[$($source),*])),*];
        $(
            #[test]
            fn $rule() {
                let check: fn(&str) = rules!(@check $($check)?);
                check(stringify!($rule));
            }
        )*
    };
    (@check) => { hold };
    (@check $check:ident) => { $check };
}

rules! {
    status_and_family_refuse_first => [
        "every_dispatcher_refuses_an_undeclared_family",
        "only_the_session_family_takes_a_session_replay_or_simulation_verdict",
        "state::status-before-family",
    ],
    a_bound_replay_reports_its_counts => [
        "core_replay_refuses_shortened_or_inflated_action_counts",
        "core_replay_refuses_incomplete_raw_logs",
        "state::core-pass",
        "state::core-status-1",
        "state::core-wrong-traces-long-actions",
    ],
    the_connect_replay_reaches_every_action => [
        "a_connect_replay_needs_its_report_line_and_a_passing_test",
        "state::per-action-underscore",
        "state::per-action-arabic",
        "state::per-action-repeat",
        "state::per-action-repeat-first",
        "state::connect-floor",
        "state::connect-floor-61",
        "state::connect-missing-action",
        "state::connect-zero-action",
        "state::connect-status-1",
    ],
    model_actions_take_the_step_blocks_words by hold_models => [
        "the_replay_actions_are_the_models_init_and_step_actions",
        "state::actions-none",
        "state::actions-nested",
        "state::actions-blank-nondet",
        "state::actions-first-block",
    ],
    a_simulation_is_whole => [
        "the_declared_traces_at_full_length_pass",
        "fewer_traces_than_declared_are_refused",
        "a_trace_that_ends_early_is_refused",
        "traces_without_a_step_are_refused",
        "a_simulation_needs_every_witness_line_and_its_lengths",
        "state::average-arabic",
        "state::average-trailing",
        "state::sim-status-1",
        "state::sim-no-ok",
        "state::sim-no-lengths",
        "state::sim-foreign-witness",
        "state::sim-short-40",
    ],
    a_tlc_case_ends_as_declared => [
        "a_passing_case_needs_a_completed_check",
        "a_violation_needs_its_own_property_and_a_nonzero_exit",
        "a_tlc_case_needs_its_declared_outcome_as_the_one_terminal_line",
        "a_join_check_short_of_its_bound_is_refused",
        "a_passing_check_with_states_left_on_its_queue_is_refused",
        "state::no-explored-state",
        "state::recipe-end",
        "state::recipe-short",
        "state::recipe-depth-2",
        "state::depth-none",
        "state::tlc-status-1",
        "state::tlc-no-ok",
        "state::tlc-no-states",
        "state::tlc-two-summaries",
        "state::tlc-final-queue",
        "state::violation-no-marker",
    ],
    a_violation_is_ordered_and_bounded => [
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
        "a_standbys_violation_outside_its_declared_length_is_refused",
        "a_reached_run_trace_holds_the_whole_recipe_and_a_witness_trace_stays_inside_the_bound",
        "a_reached_run_trace_holds_the_whole_recipe",
        "each_recipe_mutant_pins_its_recipe_and_must_violate_its_statement_at_the_last_action",
        "a_handoff_root_short_of_its_bound_or_a_witness_inside_its_prefix_is_refused",
        "the_arm_root_short_of_its_bound_or_a_violation_inside_its_prefix_is_refused",
        "a_reclaim_reach_violation_inside_its_prefix_or_past_its_bound_is_refused",
        "state::arabic-header-invariant",
        "state::unassigned-label",
        "state::initial-state",
        "state::bound-spaces",
        "state::bound-spaces-past",
        "state::bound-underscore",
        "state::bound-underscore-past",
        "state::temporal-after-unordered",
        "state::temporal-trace-unordered",
        "state::bound-nines-pass",
    ],
    a_lasso_is_one_loop => [
        "the_broken_variant_needs_a_loop_with_a_mismatch_under_a_foreign_pending_handshake",
        "state::lasso-on-a-pass",
        "state::back-twice",
        "state::lasso-conjunct-end",
        "state::lasso-blank-end",
    ],
    a_typecheck_passes_on_a_whole_exit_without_an_error_word => [
        "a_typecheck_error_log_or_a_non_integer_exit_status_is_refused",
        "state::typecheck-later-letter",
        "state::typecheck-upper",
        "state::typecheck-joined",
        "state::typecheck-edge",
    ],
    each_command_judges_ok_and_violation => [
        "state::typecheck-ok",
        "state::typecheck-violation",
        "state::replay-ok",
        "state::replay-violation",
        "state::simulate-ok",
        "state::simulate-violation",
        "state::tlc-ok",
        "state::tlc-violation",
    ],
    each_status_outside_a_whole_exit_refuses => [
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
    a_repeated_header_keeps_its_last_block => [
        "state::repeated-header",
        "state::lasso-repeat-last",
        "state::lasso-repeat-first",
    ],
    a_temporal_violation_takes_unordered_labels => [
        "state::temporal-unordered",
        "state::empty-invariant",
        "state::arabic-header-temporal",
    ],
    a_back_state_above_the_largest_block_refuses => [
        "state::back-one-above",
        "state::back-two-above",
    ],
    a_witness_line_given_twice_keeps_its_last_counts => [
        "state::witness-twice-hit",
        "state::witness-twice-total",
    ],
    a_malformed_per_action_pair_is_a_value_end => [
        "state::per-action-triple",
        "state::per-action-bare",
        "state::per-action-word",
        "state::per-action-empty",
    ],
    an_average_that_reads_as_no_float_is_a_value_end => [
        "state::average-dots",
        "state::average-dot",
    ],
    a_number_past_the_digit_limit_is_a_value_end => [
        "state::long-distinct",
        "state::long-generated",
        "state::long-header",
        "state::back-long",
        "state::sim-long-hit",
        "state::sim-long-min",
        "state::sim-long-max",
        "state::connect-long-traces",
        "state::connect-long-count",
        "state::core-long-actions",
        "state::core-long-traces",
        "state::tlc-long-depth",
        "state::bound-nines-limit",
    ],
    a_loop_over_a_state_without_a_block_is_a_key_end => ["state::lasso-missing-block"],
    a_bound_that_int_refuses_is_a_value_end => ["state::bound-set", "state::bound-set-past"],
    a_pending_replay_refuses_with_the_binding by hold_pending => ["state::pending"],
}

fn declares(text: &str, name: &str) -> bool {
    text.lines().any(|line| {
        let rest = line
            .strip_prefix("  action ")
            .and_then(|rest| rest.strip_prefix(name));
        rest.is_some_and(|rest| !rest.chars().next().is_some_and(python::is_word))
    })
}

fn hold_models(rule: &str) {
    let path = Path::new("session.qnt");
    let rows = rule_rows(&MODELS, rule);
    for row in &rows {
        let judged = model_actions(text(get(row, "text")), path);
        match object(row).get("actions") {
            Some(actions) => assert_eq!(judged.unwrap(), texts(actions), "{}", source(row)),
            None => assert_eq!(judged.unwrap_err().0, text(get(row, "refused"))),
        }
    }
    let original = rows.iter().find(|row| {
        named(
            row,
            "the_replay_actions_are_the_models_init_and_step_actions",
        )
    });
    let original = SessionModel::new(text(get(original.unwrap(), "text")), path).unwrap();
    assert_eq!(original, recorded_session());
    let text = crate::text::newlines(String::from_utf8(MODEL.to_vec()).unwrap());
    let live = SessionModel::new(&text, path).unwrap();
    assert!(live.actions.len().max(live.witnesses.len()) <= LISTED / 100);
    assert_eq!(live.actions.first().map(String::as_str), Some("init"));
    let distinct: std::collections::BTreeSet<_> = live.actions.iter().collect();
    assert_eq!(distinct.len(), live.actions.len(), "{:?}", live.actions);
    for name in &live.actions {
        assert!(declares(&text, name), "{name}");
    }
    let blobs: std::collections::BTreeMap<_, _> = recorded_tests::blobs(DOCUMENT)
        .unwrap()
        .into_iter()
        .collect();
    if blob_id::<sha1::Sha1>(MODEL) == blobs["quint/session.qnt"] {
        assert_eq!(live, recorded_session());
    }
}

#[test]
fn a_model_line_declares_its_action_by_the_whole_word() {
    let text = "  action stabilize = all {\n  action stable2 = x\n";
    assert!(declares(text, "stabilize"));
    assert!(!declares(text, "stable"));
    assert!(!declares(text, "stabilize_"));
}

fn made_model(words: usize, witnesses: usize) -> String {
    let block = "a\n".repeat(words);
    let declared = "  val witnessA =\n".repeat(witnesses);
    format!("  action step = any {{\n{block}  }}\n{declared}")
}

const MADE_PATH: &str = "made/session.qnt";

fn lengths(text: &str) -> Result<(usize, usize), String> {
    let model = SessionModel::new(text, Path::new(MADE_PATH));
    let model = model.map_err(|refusal| refusal.0)?;
    Ok((model.actions.len(), model.witnesses.len()))
}

fn more(what: &str) -> Result<(usize, usize), String> {
    Err(format!(
        "{MADE_PATH}: the model lists more than {LISTED} {what}"
    ))
}

#[test]
fn a_session_model_lists_at_most_the_bound_of_actions_and_of_witnesses() {
    // `init` stands first among the actions, so `LISTED - 1` words fill their list.
    let full = SessionModel::new(&made_model(LISTED - 1, LISTED), Path::new(MADE_PATH)).unwrap();
    assert_eq!((full.actions.len(), full.witnesses.len()), (LISTED, LISTED));
    assert_eq!(full.actions[..2], ["init", "a"]);
    assert!(full.witnesses.iter().all(|name| name == "witnessA"));
    assert_eq!(lengths(&made_model(LISTED, 0)), more("actions"));
    assert_eq!(lengths(&made_model(0, LISTED + 1)), more("witnesses"));
    assert_eq!(lengths(&made_model(LISTED, LISTED + 1)), more("actions"));
    let blockless = "  val witnessA =\n".repeat(LISTED + 1);
    let refused = Err("the model has no `step` action".to_owned());
    assert_eq!(lengths(&blockless), refused);
}

#[cfg(target_pointer_width = "64")]
#[test]
fn a_session_model_of_millions_of_step_words_is_refused_ahead_of_their_list() {
    use crate::quint_check::FIXTURE_LIMIT;
    let words = 6_000_000;
    let text = made_model(words, 0);
    assert!(u64::try_from(text.len()).unwrap() < FIXTURE_LIMIT);
    // The heap limit refuses the buffer of a `Vec<String>` that holds the block's words.
    let twice = usize::try_from(2 * FIXTURE_LIMIT).unwrap();
    assert!(words * size_of::<String>() > twice);
    let listed = crate::heap::limited(twice, || lengths(&text));
    assert_eq!(listed, more("actions"));
}

#[cfg(target_pointer_width = "64")]
#[test]
fn a_session_model_of_millions_of_witnesses_is_refused_ahead_of_their_list() {
    use crate::quint_check::FIXTURE_LIMIT;
    let witnesses: usize = 3_000_000;
    let text = made_model(0, witnesses);
    assert!(u64::try_from(text.len()).unwrap() < FIXTURE_LIMIT);
    // A `Vec<String>` that grows by doubling holds these names in a buffer above the heap limit.
    let limit = usize::try_from(FIXTURE_LIMIT).unwrap();
    assert!(witnesses.next_power_of_two() * size_of::<String>() > limit);
    let listed = crate::heap::limited(limit, || lengths(&text));
    assert_eq!(listed, more("witnesses"));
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
    assert_eq!((ROWS.len(), MODELS.len()), (415, 6));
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
fn the_rows_hold_the_recording_to_its_own_head() {
    assert!(recorded_tests::rows(DOCUMENT, "rows").is_ok());
    let recorded = "\"blob\": \"8747df080ea10438b2836b802fe1524cc37038d0\"";
    assert_eq!(DOCUMENT.matches(recorded).count(), 1);
    let short = DOCUMENT.replace(recorded, "\"blob\": \"8747df080ea1\"");
    assert_eq!(
        recorded_tests::rows(&short, "rows").unwrap_err(),
        "recorded.blob must be a Git object id"
    );
    let blobs: Vec<_> = recorded_tests::blobs(DOCUMENT).unwrap();
    for path in [
        "quint/session.qnt",
        "scripts/test-quint-check.py",
        "scripts/test-judge-quint.py",
    ] {
        assert!(blobs.iter().any(|(name, _)| name == path), "{path}");
    }
    let (_, note) = DOCUMENT
        .split_once("\"note\": \"")
        .expect("the head's note");
    let (note, _) = note.split_once("\", \"blobs\"").expect("the note's end");
    for path in ["quint/loss.qnt", "verification/quint/expected.json"] {
        let listed = blobs.iter().find(|(name, _)| name == path);
        let (_, blob) = listed.expect("a path the note names");
        let stated = format!("{path} stands at blob {blob}");
        assert!(note.contains(&stated), "{stated}");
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
const PLAIN: Family = Family {
    binds_traces: Traces::None,
    ..MADE
};
const BOUND: Family = Family {
    binds_traces: Traces::Bound(|_| {
        let steps = |n: u64| {
            let mut metadata = Object::new();
            metadata.insert("steps", Value::Integer(Integer::from(n)));
            metadata
        };
        let traces =
            [("one", 20), ("two", 17)].map(|(name, n)| Trace::new(name, "made.qnt", steps(n)));
        let other = Trace::new("three", "other.qnt", steps(5));
        Declaration::new(
            "traces",
            "meta",
            traces
                .into_iter()
                .chain([other])
                .collect::<Result<_, _>>()?,
        )
    }),
    ..MADE
};
const TABLE: Dispatch = Dispatch(&[("made", &MADE)]);

fn hold_pending(rule: &str) {
    let [row] = &rule_rows(&ROWS, rule)[..] else {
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
    let mut replays = 0;
    for row in ROWS.iter() {
        let case = case(row);
        let f = case.fields();
        let creation_replay = f.family == "creation" && f.command == Command::Replay;
        if !(f.family == "session" || creation_replay) || named(row, "state::pending") {
            continue;
        }
        if creation_replay {
            let (_, steps, _) = dispatched(row);
            assert_eq!(DISPATCH.replay_steps(&case), steps, "{}", source(row));
            replays += 1;
        }
        let (log, status) = (text(get(row, "log")), get(row, "status"));
        // The public judge refuses a session replay that declares a violation, which the older recording of the parser
        // credits.
        let want = if source(row) == "state::replay-violation" {
            let refused = "state-replay-violation: the session replay's verdict is the agreement of its traces, which shows no violation, depth or lasso";
            Err(Refused::Value(refused.into()))
        } else {
            rejudged(row, log)
        };
        assert_eq!(
            judge(&DISPATCH, &case, log, status, &session),
            want,
            "{}",
            source(row)
        );
        judged += 1;
    }
    assert!(judged > 50, "{judged}");
    assert_eq!(replays, 11);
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

/// A case of `command` that names an invariant, as every command but a replay may.
fn command_case(command: Command) -> Case {
    let invariant = (command != Command::Replay).then(|| "safety".into());
    Case::try_from(CaseFields {
        family: "made".into(),
        command,
        invariant,
        ..CaseFields::new("stray")
    })
    .unwrap()
}

#[test]
fn judge_gives_a_family_other_than_the_session_no_connect_or_simulation_verdict() {
    const PLAIN_TABLE: Dispatch = Dispatch(&[("made", &PLAIN)]);
    let (session, zero) = (recorded_session(), Value::Integer(Integer::from(0u64)));
    for (command, verdict) in [(Command::Replay, "replay"), (Command::Simulate, "simulate")] {
        let refused = judge(&PLAIN_TABLE, &command_case(command), "", &zero, &session);
        let sentence = format!("stray: family made has no {verdict} verdict");
        assert_eq!(class(&refused.unwrap_err()), ("value", sentence.as_str()));
    }
}

#[test]
fn judge_holds_a_bound_replay_to_the_dispatchs_declared_steps() {
    const BOUND_TABLE: Dispatch = Dispatch(&[("made", &BOUND)]);
    let (session, zero) = (recorded_session(), Value::Integer(Integer::from(0u64)));
    let log = |traces, actions| {
        format!(
            "core replay: traces={traces} actions={actions} agreement=all\ntest result: ok. 1 passed;\n"
        )
    };
    let case = command_case(Command::Replay);
    let facts = judge(&BOUND_TABLE, &case, &log(2, 37), &zero, &session).unwrap();
    let counts =
        [("traces", 2u64), ("actions", 37)].map(|(key, n)| (key, Value::Integer(n.into())));
    assert_eq!(facts, members(counts));
    for (traces, actions) in [(2, 36), (3, 42), (1, 20)] {
        let refused = judge(&BOUND_TABLE, &case, &log(traces, actions), &zero, &session);
        assert_eq!(
            class(&refused.unwrap_err()),
            (
                "mismatch",
                "stray: core replay failed or reported no agreement"
            )
        );
    }
}

#[test]
fn a_declared_depth_past_the_digit_limit_is_a_value_end() {
    let nines = Integer::from_digits(false, &"9".repeat(crate::json::MAX_INTEGER_DIGITS)).unwrap();
    let passing = "[ok] No violation found\nModel checking completed. No error has been found.\n10 states generated, 7 distinct states found, 0 states left on queue\nThe depth of the complete state graph search is 5.\n";
    let zero = Value::Integer(Integer::from(0u64));
    for (depth, class_of) in [
        (Depth::after(&nines), "value"),
        (Depth::from(Integer::from(9u64)), "mismatch"),
    ] {
        let case = Case::try_from(CaseFields {
            invariant: Some("safety".into()),
            depth: Some(depth),
            ..CaseFields::new("stray")
        })
        .unwrap();
        let refused = verdict(
            &case,
            passing,
            &zero,
            Ok(false),
            Ok(None),
            None,
            &recorded_session(),
        );
        assert_eq!(class(&refused.unwrap_err()).0, class_of);
    }
}

#[test]
fn a_status_nested_past_the_reader_depth_is_a_mismatch() {
    let nested = |levels: usize| {
        let mut status = Value::Null;
        for _ in 0..levels {
            status = Value::Array(vec![status]);
        }
        status
    };
    let case = command_case(Command::Typecheck);
    let session = recorded_session();
    for (levels, sentence) in [
        (
            crate::json::MAX_DEPTH + 1,
            "stray: exit status nests past 1000 levels".to_owned(),
        ),
        (
            2,
            "stray: exit status [[None]] is not an integer".to_owned(),
        ),
    ] {
        let status = nested(levels);
        let refused = verdict(&case, "", &status, Ok(false), Ok(None), None, &session);
        assert_eq!(
            class(&refused.unwrap_err()),
            ("mismatch", sentence.as_str())
        );
        let mut status = status;
        while let Value::Array(mut items) = status {
            status = items.pop().unwrap_or(Value::Null);
        }
    }
}

#[test]
fn the_state_counts_and_each_state_header_are_read_before_a_verdict() {
    let session = recorded_session();
    let zero = Value::Integer(Integer::from(0u64));
    let safe = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let passing = |counts: &str| {
        format!(
            "[ok] No violation found\nModel checking completed. No error has been found.\n{counts}\nThe depth of the complete state graph search is 5.\n"
        )
    };
    let unexplored = || Err("stray: TLC reports no explored state".to_owned());
    let below =
        || Err("stray: TLC reports 6 states generated, below its 7 distinct states".to_owned());
    let damaged = |line: &str| {
        Err(format!(
            "stray: the log's last state-count summary is '{line}', not one of the form '<count> \
             states generated, <count> distinct states found, <count> states left on queue'"
        ))
    };
    for (counts, outcome) in [
        (
            "10 states generated, 0 distinct states found, 0 states left on queue",
            unexplored(),
        ),
        (
            "6 states generated, 7 distinct states found, 0 states left on queue",
            below(),
        ),
        (
            "7 states generated, 7 distinct states found, 0 states left on queue",
            Ok([7, 7, 0]),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue",
            Ok([8, 7, 0]),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue.",
            Ok([8, 7, 0]),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue.\r",
            Ok([8, 7, 0]),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue.\nwrote /x/9 states generated, 1 distinct states found, 0 states left on queue",
            Ok([8, 7, 0]),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue.\nProgress: 9 states generated, 7 distinct states found, 0 states left on queue",
            Ok([8, 7, 0]),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue.\nProgress(2): 9 states generated (9 s/min), 7 distinct states found (7 ds/min)",
            Ok([8, 7, 0]),
        ),
        (
            "Progress(2): 9 states generated (9 s/min), 7 distinct states found (7 ds/min)\n8 states generated, 7 distinct states found, 0 states left on queue.",
            Ok([8, 7, 0]),
        ),
        (
            "wrote /x/9 states generated, 1 distinct states found, 0 states left on queue\n8 states generated, 7 distinct states found, 0 states left on queue.",
            Ok([8, 7, 0]),
        ),
        (
            "-9 states generated, 7 distinct states found, 0 states left on queue\n9 states generated, x distinct\n8 states generated, 7 distinct states found, 0 states left on queue.",
            Ok([8, 7, 0]),
        ),
        (
            "-8 states generated, 7 distinct states found, 0 states left on queue",
            damaged("-8 states generated, 7 distinct states found, 0 states left on queue"),
        ),
        (
            "Progress: 8 states generated, 7 distinct states found, 0 states left on queue",
            unexplored(),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue at the end",
            damaged(
                "8 states generated, 7 distinct states found, 0 states left on queue at the end",
            ),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue\n6 states generated, 7 distinct states found, 0 states left on queue",
            below(),
        ),
        (
            "8 states generated, 7 distinct states found, 0 states left on queue\n-8 states generated, 7 distinct states found, 0 states left on queue",
            damaged("-8 states generated, 7 distinct states found, 0 states left on queue"),
        ),
    ] {
        let found = judge(&DISPATCH, &safe, &passing(counts), &zero, &session);
        match outcome {
            Err(sentence) => assert_eq!(
                class(&found.unwrap_err()),
                ("mismatch", sentence.as_str()),
                "{counts}"
            ),
            Ok(read) => {
                let facts = found.unwrap_or_else(|refused| panic!("{counts}: {refused:?}"));
                let read = read.map(|count: u64| Value::Integer(Integer::from(count)));
                assert_eq!(
                    facts.get("states"),
                    Some(&Value::Array(read.into())),
                    "{counts}"
                );
            }
        }
    }

    let violated = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        expected: Expected::Violation,
        ..CaseFields::new("stray")
    })
    .unwrap();
    let failing = Value::Integer(Integer::from(1u64));
    let trace = |second: &str| {
        format!(
            "[violation] Found an issue\nError: Invariant q_inv is violated.\nState 1: <Initial predicate>\n/\\ x = 0\n\nState 2: {second}State 3: <step>\n/\\ x = 2\n\n4 states generated, 3 distinct states found, 0 states left on queue\n"
        )
    };
    for (second, outcome) in [
        (
            "<step>\n",
            Err("stray: the trace's state 2 holds no state under its header"),
        ),
        (
            "\n",
            Err("stray: the trace's state 2 holds no state under its header"),
        ),
        (
            " \n\n",
            Err("stray: the trace's state 2 holds no state under its header"),
        ),
        (
            "<step line 4, col 3 to line 6, col 9 of module session> \n \n\n",
            Err("stray: the trace's state 2 holds no state under its header"),
        ),
        ("fixture\n", Ok(())),
        ("<<1, 2>>\n", Ok(())),
        ("<step>\n/\\ x = 1\n\n", Ok(())),
    ] {
        let found = verdict(
            &violated,
            &trace(second),
            &failing,
            Ok(false),
            Ok(None),
            None,
            &session,
        );
        match outcome {
            Err(sentence) => assert_eq!(
                class(&found.unwrap_err()),
                ("mismatch", sentence),
                "{second:?}"
            ),
            Ok(()) => {
                let facts = found.unwrap_or_else(|refused| panic!("{second:?}: {refused:?}"));
                assert_eq!(
                    facts.get("trace"),
                    Some(&Value::Integer(Integer::from(3u64)))
                );
            }
        }
    }
}

#[test]
fn the_last_state_s_text_ends_at_tlc_s_summary_below_its_header() {
    let session = recorded_session();
    let failing = Value::Integer(Integer::from(1u64));
    let violated = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        expected: Expected::Violation,
        ..CaseFields::new("stray")
    })
    .unwrap();
    let head = "[violation] Found an issue\nError: Invariant q_inv is violated.\n";
    let counts = "4 states generated, 3 distinct states found, 0 states left on queue\n";
    let depth = "The depth of the complete state graph search is 2.\n";
    let first = "State 1: <Initial predicate>\n/\\ x = 0\n\n";
    let label = "<step line 4, col 3 to line 6, col 9 of module session>";
    let empty = Err("stray: the trace's state 2 holds no state under its header");
    for (log, outcome) in [
        (format!("{head}{first}State 2: <step>\n{counts}"), empty),
        (
            format!("{head}{first}State 2: <step>\n\n{counts}{depth}"),
            empty,
        ),
        (
            format!("{head}{first}State 2: {label}\n{counts}{depth}"),
            empty,
        ),
        (format!("{head}{counts}{first}State 2: <step>\n"), empty),
        (
            format!("{head}{first}State 2: <step>\n/\\ x = 1\n\n{counts}{depth}"),
            Ok(()),
        ),
        (
            format!("{head}{first}State 2: <step>\n/\\ x = 1\n{counts}"),
            Ok(()),
        ),
        (
            format!("{head}{counts}{first}State 2: <step>\n/\\ x = 1\n\n"),
            Ok(()),
        ),
        (format!("{head}{first}State 2: x = 1\n{counts}"), Ok(())),
    ] {
        let found = verdict(
            &violated,
            &log,
            &failing,
            Ok(false),
            Ok(None),
            None,
            &session,
        );
        match outcome {
            Err(sentence) => assert_eq!(
                class(&found.unwrap_err()),
                ("mismatch", sentence),
                "{log:?}"
            ),
            Ok(()) => {
                let facts = found.unwrap_or_else(|refused| panic!("{log:?}: {refused:?}"));
                let two = Value::Integer(Integer::from(2u64));
                assert_eq!(facts.get("trace"), Some(&two), "{log:?}");
            }
        }
    }
}

#[test]
fn the_depth_of_the_search_is_read_from_a_whole_line() {
    let session = recorded_session();
    let zero = Value::Integer(Integer::from(0u64));
    let deep = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::from(Integer::from(5u64))),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let passing = |depth: &str| {
        format!(
            "[ok] No violation found\nModel checking completed. No error has been found.\n8 states generated, 7 distinct states found, 0 states left on queue.\n{depth}\n"
        )
    };
    for (depth, outcome) in [
        ("The depth of the complete state graph search is 5.", Ok(())),
        ("The depth of the complete state graph search is 5", Ok(())),
        (
            "The depth of the complete state graph search is 5.\r",
            Ok(()),
        ),
        (
            "Then: The depth of the complete state graph search is 5.",
            Err("stray: the search reached depth None, not 5"),
        ),
        (
            "The depth of the complete state graph search is 5 or more.",
            Err(
                "stray: the log's depth line is 'The depth of the complete state graph search is 5 or more.', not one of the form 'The depth of the complete state graph search is <depth>'",
            ),
        ),
        (
            "The depth of the complete state graph search is 5.\nThe depth of the complete state graph search is 4.",
            Ok(()),
        ),
        (
            "The depth of the complete state graph search is 5.\nThe depth of the complete state graph search is 5 or more.",
            Ok(()),
        ),
        (
            "The depth of the complete state graph search is 5.\nThe depth of the complete state graph search island",
            Ok(()),
        ),
        (
            "The depth of the complete state graph search is 4.\nThe depth of the complete state graph search is 5.",
            Err("stray: the search reached depth 4, not 5"),
        ),
    ] {
        let found = judge(&DISPATCH, &deep, &passing(depth), &zero, &session);
        match outcome {
            Err(sentence) => {
                assert_eq!(
                    class(&found.unwrap_err()),
                    ("mismatch", sentence),
                    "{depth}"
                );
            }
            Ok(()) => drop(found.unwrap_or_else(|refused| panic!("{depth}: {refused:?}"))),
        }
    }
}

/// TLC ends a stuttering behavior with the marker `State N: Stuttering` after its last state, numbered
/// one past that state. The trace's length counts the states before the marker. A state header after
/// the marker is a mismatch, and so is a marker with another number or with no state before it.
#[test]
fn tlc_s_stuttering_marker_ends_the_trace_and_leaves_its_labels() {
    let session = recorded_session();
    let failing = Value::Integer(Integer::from(1u64));
    let temporal = |trace: Option<u64>| {
        Case::try_from(CaseFields {
            temporal: Some("progress".into()),
            expected: Expected::Violation,
            trace: trace.map(Integer::from),
            ..CaseFields::new("stray")
        })
        .unwrap()
    };
    let log = |states: &str| {
        format!(
            "[violation] Found an issue\nError: Temporal property q_temporalProps was violated.\n{states}4 states generated, 3 distinct states found, 0 states left on queue\n"
        )
    };
    let first = "State 1: <Initial predicate>\n/\\ x = 0\n\n";
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let stutters = format!("{first}{second}State 3: Stuttering\n");
    for (states, declared, outcome) in [
        (
            format!("{first}State 2: Stuttering\n"),
            None,
            Err("stray: the violation holds in the initial state"),
        ),
        (stutters.clone(), None, Ok(2u64)),
        (stutters.clone(), Some(2), Ok(2)),
        (format!("{first}{second}"), Some(2), Ok(2)),
        (
            format!("{stutters}State 4: <step>\n/\\ x = 2\n\n"),
            None,
            Err("stray: the trace's state 4 follows the stuttering marker of state 3"),
        ),
        (
            format!("{first}{second}State 99: Stuttering\n"),
            None,
            Err(
                "stray: the trace's stuttering marker is numbered 99, not one past the state before it",
            ),
        ),
        (
            format!("{first}{second}State 2: Stuttering\n"),
            None,
            Err(
                "stray: the trace's stuttering marker is numbered 2, not one past the state before it",
            ),
        ),
        (
            "State 1: Stuttering\n".to_owned(),
            None,
            Err(
                "stray: the trace's stuttering marker is numbered 1, not one past the state before it",
            ),
        ),
        (
            format!("{first}{second}State bad: Stuttering\n"),
            Some(2),
            Err("stray: the violation's trace holds 2 states, not states 1 to 2 in order"),
        ),
        (
            format!("{first}State 3: <step>\n/\\ x = 1\n\nState 4: Stuttering\n"),
            None,
            Ok(2),
        ),
        (
            format!("{first}State 3: <step>\n/\\ x = 1\n\nState 3: Stuttering\n"),
            None,
            Err(
                "stray: the trace's stuttering marker is numbered 3, not one past the state before it",
            ),
        ),
    ] {
        let found = verdict(
            &temporal(declared),
            &log(&states),
            &failing,
            Ok(false),
            Ok(None),
            None,
            &session,
        );
        match outcome {
            Err(sentence) => {
                assert_eq!(
                    class(&found.unwrap_err()),
                    ("mismatch", sentence),
                    "{states}"
                );
            }
            Ok(trace) => {
                let facts = found.unwrap_or_else(|refused| panic!("{states}: {refused:?}"));
                let trace = Value::Integer(Integer::from(trace));
                assert_eq!(facts.get("trace"), Some(&trace), "{states}");
            }
        }
    }
}

fn recorded_row(rule: &str, held: &str) -> &'static Value {
    let rows = rule_rows(&ROWS, rule);
    let passing =
        |row: &&Value| object(row).get("facts").is_some() && text(get(row, "log")).contains(held);
    let found: Vec<_> = rows.into_iter().filter(passing).collect();
    let [row] = found[..] else {
        panic!("{rule}: one passing row that holds {held:?}")
    };
    row
}

fn rejudged(row: &Value, log: &str) -> Result<Object, Refused> {
    let (family, steps, bound) = dispatched(row);
    let status = get(row, "status");
    verdict(
        &case(row),
        log,
        status,
        family,
        steps,
        bound.as_deref(),
        &recorded_session(),
    )
}

const BACK_EDGE: &str = "Back to state 2: <retry>\n";
const NO_LASSO: &str = "the counterexample is not one lasso";

#[test]
fn a_lasso_takes_its_back_edge_from_tlc_s_marker_line_directly_below_the_last_state() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    assert_eq!(log.matches(BACK_EDGE).count(), 1);
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let looped = Some(Value::Array(looped.into()));
    let lasso = |log: &str| rejudged(row, log).map(|facts| facts.get("lasso").cloned());
    assert_eq!(lasso(log), Ok(looped.clone()));
    let path = "Trace exploration spec path: /x/Back to state 2/T_TTrace_1.tla\n";
    assert_eq!(lasso(&format!("{log}{path}")), Ok(looped));
    let quoted = "/\\ note = \"Back to state 2\"\n";
    for ending in [
        format!("{quoted}State 4: Stuttering\n"),
        quoted.to_owned(),
        format!("note: {BACK_EDGE}"),
    ] {
        assert_eq!(
            lasso(&log.replace(BACK_EDGE, &ending)),
            Err(Refused::Mismatch(NO_LASSO.into())),
            "{ending:?}"
        );
    }
    let indented = "broken-progress: the violation's trace holds the back edge ' Back to state 2: \
                    <retry>', not one of the form 'Back to state <state>'";
    assert_eq!(
        lasso(&log.replace(BACK_EDGE, &format!(" {BACK_EDGE}"))),
        Err(Refused::Mismatch(indented.into()))
    );
    let last = "State 3: ";
    assert_eq!(log.matches(last).count(), 1);
    let ahead = log
        .replace(BACK_EDGE, "")
        .replace(last, &format!("{BACK_EDGE}{last}"));
    assert_eq!(lasso(&ahead), Err(Refused::Mismatch(NO_LASSO.into())));
    let finished = "Finished in 01s at (2026-01-01 00:00:00)\n";
    let below = log.replace(BACK_EDGE, &format!("{finished}{BACK_EDGE}"));
    assert_eq!(lasso(&below), Err(Refused::Mismatch(NO_LASSO.into())));
    let end = format!("{}{BACK_EDGE}", log.replace(BACK_EDGE, ""));
    assert!(end.ends_with(&format!("[violation] Found an issue\n{BACK_EDGE}")));
    assert_eq!(lasso(&end), Err(Refused::Mismatch(NO_LASSO.into())));
}

#[test]
fn the_last_state_s_text_ends_at_the_first_line_tlc_prints_below_the_trace() {
    let last = "State 2: <step>\n/\\ x = 1\n\nError: Invariant q_inv is violated.\n";
    let row = recorded_row("a_tlc_case_ends_as_declared", last);
    let log = text(get(row, "log"));
    let two = Value::Integer(Integer::from(2u64));
    let held = rejudged(row, log).unwrap();
    assert_eq!(held.get("trace"), Some(&two));
    let empty = |name: &str| {
        Err(Refused::Mismatch(format!(
            "{name}: the trace's state 2 holds no state under its header"
        )))
    };
    let assigned = "/\\ x = 1\n";
    assert_eq!(log.matches(assigned).count(), 1);
    assert_eq!(
        rejudged(row, &log.replace(assigned, "")),
        empty("mutant-reuse-epoch")
    );

    let session = recorded_session();
    let failing = Value::Integer(Integer::from(1u64));
    let violated = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        expected: Expected::Violation,
        ..CaseFields::new("stray")
    })
    .unwrap();
    let head = "[violation] Found an issue\nError: Invariant q_inv is violated.\n";
    let counts = "4 states generated, 3 distinct states found, 0 states left on queue\n";
    let first = "State 1: <Initial predicate>\n/\\ x = 0\n\n";
    let back = "Back to state 1: <step>\n";
    let looped = "stray: the trace of an invariant's violation holds a back edge";
    for below in [
        "Error: The behavior up to this point is:\n",
        "Finished in 01s at (2026-01-01 00:00:00)\n",
        "Finished checking temporal properties in 00s at 2026-01-01 00:00:00\n",
        back,
    ] {
        let judged = |state: &str| {
            let log = format!("{head}{first}State 2: <step>\n{state}{below}{counts}");
            verdict(
                &violated,
                &log,
                &failing,
                Ok(false),
                Ok(None),
                None,
                &session,
            )
        };
        assert_eq!(judged(""), empty("stray"), "{below}");
        assert_eq!(judged("\n"), empty("stray"), "{below}");
        let held = judged(assigned).map(|facts| facts.get("trace").cloned());
        let wanted = if below == back {
            Err(Refused::Mismatch(looped.into()))
        } else {
            Ok(Some(two.clone()))
        };
        assert_eq!(held, wanted, "{below}");
    }
}

#[test]
fn a_lasso_s_last_event_ends_at_the_back_edge_below_its_state() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let foreign = "pendingForeign |-> TRUE ]\n";
    assert_eq!(log.matches(&format!("{foreign}{BACK_EDGE}")).count(), 1);
    let below = log.replace(
        &format!("{foreign}{BACK_EDGE}"),
        &format!("pendingForeign |-> FALSE ]\n{BACK_EDGE}note: {foreign}"),
    );
    let refused = "no peer's lasso shows the displaced pending handshake (['c1']), a repeated \
                   CONFIRM (['c1']) and its mismatch under the foreign pending handshake ([])";
    assert_eq!(
        rejudged(row, &below),
        Err(Refused::Mismatch(refused.into()))
    );
}

#[test]
fn the_stuttering_marker_ends_a_temporal_property_s_trace_and_no_invariant_s() {
    let session = recorded_session();
    let failing = Value::Integer(Integer::from(1u64));
    let declared = |invariant: bool| {
        let property = Some("held".to_owned());
        Case::try_from(CaseFields {
            invariant: property.clone().filter(|_| invariant),
            temporal: property.filter(|_| !invariant),
            expected: Expected::Violation,
            trace: Some(Integer::from(2u64)),
            ..CaseFields::new("stray")
        })
        .unwrap()
    };
    let states = "State 1: <Initial predicate>\n/\\ x = 0\n\nState 2: <step>\n/\\ x = 1\n\n";
    let counts = "4 states generated, 3 distinct states found, 0 states left on queue\n";
    let judged = |invariant: bool, marker: &str| {
        let error = if invariant { INVARIANT } else { TEMPORAL };
        let log = format!("[violation] Found an issue\n{error}\n{states}{marker}{counts}");
        let found = verdict(
            &declared(invariant),
            &log,
            &failing,
            Ok(false),
            Ok(None),
            None,
            &session,
        );
        found.map(|facts| facts.get("trace").cloned())
    };
    let two = Ok(Some(Value::Integer(Integer::from(2u64))));
    let marker = "State 3: Stuttering\n";
    assert_eq!(judged(false, marker), two);
    assert_eq!(judged(false, ""), two);
    assert_eq!(judged(true, ""), two);
    for (marker, state) in [(marker, 3), ("State 9: Stuttering\n", 9)] {
        let refused = format!(
            "stray: the trace of an invariant's violation holds the stuttering marker of state {state}"
        );
        assert_eq!(judged(true, marker), Err(Refused::Mismatch(refused)));
    }
}

#[test]
fn a_depth_line_directly_below_the_summary_is_whole_or_refused_for_every_case() {
    let session = recorded_session();
    let zero = Value::Integer(Integer::from(0u64));
    let undeclared = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let depth = |below: &str| {
        let log = format!(
            "[ok] No violation found\nModel checking completed. No error has been found.\n8 states generated, 7 distinct states found, 0 states left on queue.\n{below}\n"
        );
        let found = judge(&DISPATCH, &undeclared, &log, &zero, &session);
        found.map(|facts| facts.get("depth").cloned())
    };
    let sentence = "The depth of the complete state graph search is";
    let five = Value::Integer(Integer::from(5u64));
    assert_eq!(depth(&format!("{sentence} 5.")), Ok(Some(five.clone())));
    assert_eq!(
        depth(&format!("{sentence} 5.\n{sentence} 5 or more.")),
        Ok(Some(five))
    );
    let search = sentence.strip_suffix(" is").unwrap();
    for none in [
        "Finished in 01s at (2026-01-01 00:00:00)".to_owned(),
        format!("{search}ing is 5."),
        format!("{search}_is 5."),
        format!("note: {sentence} 5."),
    ] {
        assert_eq!(depth(&none), Ok(Some(Value::Null)), "{none}");
    }
    for damaged in [
        format!("{sentence}land"),
        search.to_owned(),
        format!("{search} i"),
        format!("{search}: 5."),
        format!("{sentence}\u{301} 5."),
        format!("{sentence}\u{200c} 5."),
        format!("{search}\u{301} is 5."),
        format!("{sentence} 5 or more."),
        format!("{sentence} 5.5."),
        format!("{sentence} -5."),
        sentence.to_owned(),
        format!("  {sentence} 5."),
    ] {
        let refused = format!(
            "stray: the log's depth line is {}, not one of the form '{sentence} <depth>'",
            python::repr(&Value::String(damaged.as_str().into()))
        );
        assert_eq!(
            depth(&damaged),
            Err(Refused::Mismatch(refused)),
            "{damaged}"
        );
    }
    let finished = "Finished in 01s at (2026-01-01 00:00:00)";
    assert_eq!(
        depth(&format!("{finished}\n{sentence} 5.")),
        Ok(Some(Value::Null))
    );
    let fraction = format!("{sentence} 2.5.");
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let violated = |below: &str| {
        let states = format!("{FIRST}{second}{COUNTS}{below}\n");
        let facts = traced(&stray(true), &states);
        facts.map(|_| ())
    };
    assert_eq!(violated(&format!("{sentence} 2.")), Ok(()));
    let refused = format!(
        "stray: the log's depth line is '{fraction}', not one of the form '{sentence} <depth>'"
    );
    assert_eq!(violated(&fraction), Err(Refused::Mismatch(refused)));
}

#[test]
fn tlc_s_trace_path_line_names_no_counts_and_no_depth_of_the_search() {
    let session = recorded_session();
    let failing = Value::Integer(Integer::from(1u64));
    let violated = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        expected: Expected::Violation,
        ..CaseFields::new("stray")
    })
    .unwrap();
    let run = "[violation] Found an issue\nError: Invariant q_inv is violated.\nState 1: <Initial predicate>\n/\\ x = 0\n\nState 2: <step>\n/\\ x = 1\n\n4 states generated, 3 distinct states found, 0 states left on queue.\nThe depth of the complete state graph search is 2.\nFinished in 01s at (2026-01-01 00:00:00)\n";
    let count = |count: u64| Value::Integer(Integer::from(count));
    for directory in [
        "run",
        "9 states generated, 1 distinct states found, 0 states left on queue",
        "The depth of the complete state graph search is 9",
        "The depth of the complete state graph search is 9 or more.",
    ] {
        let log = format!("{run}Trace exploration spec path: /x/{directory}/T_TTrace_1.tla\n");
        let facts = judge(&DISPATCH, &violated, &log, &failing, &session);
        let facts = facts.unwrap_or_else(|refused| panic!("{directory}: {refused:?}"));
        let states = Value::Array([4, 3, 0].map(count).into());
        assert_eq!(facts.get("states"), Some(&states), "{directory}");
        assert_eq!(facts.get("depth"), Some(&count(2)), "{directory}");
        assert_eq!(facts.get("trace"), Some(&count(2)), "{directory}");
    }
}

#[test]
fn a_last_summary_or_depth_line_with_other_blanks_between_its_words_is_refused() {
    let session = recorded_session();
    let zero = Value::Integer(Integer::from(0u64));
    let deep = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::from(Integer::from(17u64))),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let whole = "8 states generated, 7 distinct states found, 0 states left on queue.\n";
    let depth = "The depth of the complete state graph search is 17.\n";
    let judged = |last: &str| {
        let log = format!(
            "[ok] No violation found\nModel checking completed. No error has been found.\n{whole}{depth}{last}"
        );
        judge(&DISPATCH, &deep, &log, &zero, &session)
    };
    let seventeen = Value::Integer(Integer::from(17u64));
    let found = "7 distinct states found, 0 states left on queue.";
    let rest = "states generated, 7 distinct states found, 0 states left on queue.";
    for unread in [
        String::new(),
        format!("note:\t9 {rest}\n"),
        format!("Progress: 9 {rest}\n"),
        format!("Progress(2): 9 {rest}\n"),
        format!("wrote /x/9 {rest}\n"),
        format!("Trace exploration spec path: /x/9 {rest}\n"),
    ] {
        let facts = judged(&unread).unwrap_or_else(|refused| panic!("{unread}: {refused:?}"));
        assert_eq!(facts.get("depth"), Some(&seventeen), "{unread}");
    }
    for (last, shown) in [
        (format!("9\t{rest}"), format!(r"9\t{rest}")),
        (format!("9  {rest}"), format!("9  {rest}")),
        (format!("9 \t {rest}"), format!(r"9 \t {rest}")),
        (format!("\t{rest}"), format!(r"\t{rest}")),
        (format!("  9 {rest}"), format!("  9 {rest}")),
        (
            format!("9 states\tgenerated, {found}"),
            format!(r"9 states\tgenerated, {found}"),
        ),
        (
            format!("9 states  generated, {found}"),
            format!("9 states  generated, {found}"),
        ),
    ] {
        let refused = format!(
            "stray: the log's last state-count summary is '{shown}', not one of the form '<count> \
             states generated, <count> distinct states found, <count> states left on queue'"
        );
        assert_eq!(
            judged(&format!("{last}\n")),
            Err(Refused::Mismatch(refused)),
            "{last}"
        );
    }
    let undeclared = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    for (line, shown) in [
        (
            "The depth of the complete state graph search\tis 17.",
            r"The depth of the complete state graph search\tis 17.",
        ),
        (
            "The depth  of the complete state graph search is 17.",
            "The depth  of the complete state graph search is 17.",
        ),
    ] {
        let log = format!(
            "[ok] No violation found\nModel checking completed. No error has been found.\n{whole}{line}\n"
        );
        let refused = format!(
            "stray: the log's depth line is '{shown}', not one of the form 'The depth of the \
             complete state graph search is <depth>'"
        );
        assert_eq!(
            judge(&DISPATCH, &undeclared, &log, &zero, &session),
            Err(Refused::Mismatch(refused)),
            "{line}"
        );
    }
}

const COUNTS: &str = "4 states generated, 3 distinct states found, 0 states left on queue\n";
const FIRST: &str = "State 1: <Initial predicate>\n/\\ x = 0\n\n";

fn stray(invariant: bool) -> Case {
    let property = Some("held".to_owned());
    Case::try_from(CaseFields {
        invariant: property.clone().filter(|_| invariant),
        temporal: property.filter(|_| !invariant),
        expected: Expected::Violation,
        ..CaseFields::new("stray")
    })
    .unwrap()
}

fn traced(case: &Case, states: &str) -> Result<Option<Value>, Refused> {
    let invariant = case.fields().invariant.is_some();
    let error = if invariant { INVARIANT } else { TEMPORAL };
    let log = format!("[violation] Found an issue\n{error}\n{states}");
    let failing = Value::Integer(Integer::from(1u64));
    let session = recorded_session();
    let found = verdict(case, &log, &failing, Ok(false), Ok(None), None, &session);
    found.map(|facts| facts.get("trace").cloned())
}

fn length(states: u64) -> Result<Option<Value>, Refused> {
    Ok(Some(Value::Integer(Integer::from(states))))
}

fn empty(state: u64) -> Result<Option<Value>, Refused> {
    Err(Refused::Mismatch(format!(
        "stray: the trace's state {state} holds no state under its header"
    )))
}

#[test]
fn the_last_state_s_text_ends_at_each_line_the_judge_reads_as_report_output() {
    let case = stray(true);
    let rest = "states generated, 7 distinct states found, 0 states left on queue.";
    for report in [
        "9 states generated, x distinct\n".to_owned(),
        format!("9\t{rest}\n"),
        "[violation] 1 issue\n".to_owned(),
        "[ok] 1 run\n".to_owned(),
        format!("Progress(3) at 2026-01-01 00:00:00: 9 {rest}\n"),
        "Trace exploration spec path: ./stray_TTrace_1.tla\n".to_owned(),
        "The coverage statistics at 2026-01-01 00:00:00\n".to_owned(),
        "<step line 4, col 3 to line 6, col 9 of module session>: 1:2\n".to_owned(),
        "End of statistics.\n".to_owned(),
        "The depth of the complete state graph search is 2.\n".to_owned(),
    ] {
        let judged = |state: &str| {
            traced(
                &case,
                &format!("{FIRST}State 2: <step>\n{state}{report}{COUNTS}"),
            )
        };
        assert_eq!(judged(""), empty(2), "{report}");
        assert_eq!(judged("/\\ x = 1\n"), length(2), "{report}");
    }
    for wrapped in [
        format!("  9 {rest}\n"),
        "  [ok] |-> TRUE ]\n".to_owned(),
        "  [violation] |-> TRUE ]\n".to_owned(),
        "  Error: |-> 1 ]\n".to_owned(),
        "  Progress(3) |-> 1 ]\n".to_owned(),
        "  Trace exploration spec path: 1 ]\n".to_owned(),
        "  <step line 4, col 3 to line 6, col 9 of module session>: 1:2\n".to_owned(),
    ] {
        let states = format!("{FIRST}State 2: <step>\n{wrapped}{COUNTS}");
        assert_eq!(traced(&case, &states), length(2), "{wrapped}");
    }
    for inline in ["State 2: x = 1\n", "State 2: <<1, 2>>\n"] {
        let states = format!("{FIRST}{inline}End of statistics.\n{COUNTS}");
        assert_eq!(traced(&case, &states), length(2), "{inline}");
    }
    let failing = Value::Integer(Integer::from(1u64));
    let session = recorded_session();
    let judged = |log: &str| {
        let found = verdict(&case, log, &failing, Ok(false), Ok(None), None, &session);
        found.map(|facts| facts.get("trace").cloned())
    };
    let marker = "[violation] Found an issue\n";
    for feed in ['\u{c}', '\u{b}'] {
        let error = |state: &str| {
            format!("{marker}{FIRST}State 2: <step>\n{state}{feed}{INVARIANT}\n{COUNTS}")
        };
        assert_eq!(judged(&error("")), empty(2), "{feed:?}");
        assert_eq!(judged(&error("/\\ x = 1\n")), length(2), "{feed:?}");
    }
    let marked = |state: &str, ahead: &str| {
        format!("{INVARIANT}\n{FIRST}State 2: <step>\n{state}{ahead}{marker}{COUNTS}")
    };
    assert_eq!(judged(&marked("", "\u{b}")), empty(2));
    assert_eq!(judged(&marked("/\\ x = 1\n", "\u{b}")), length(2));
    assert_eq!(judged(&marked("/\\ x = 1\n", "")), length(2));
    let unmarked = Err(Refused::Mismatch(format!(
        "stray: expected '{INVARIANT}' (exit 1)"
    )));
    for ahead in ["  ", "note: "] {
        assert_eq!(judged(&marked("", ahead)), unmarked, "{ahead}");
        assert_eq!(judged(&marked("/\\ x = 1\n", ahead)), unmarked, "{ahead}");
    }
    let passing = Case::try_from(CaseFields {
        invariant: Some("held".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let zero = Value::Integer(Integer::from(0u64));
    let completed = |ahead: &str| {
        let log = format!(
            "{ahead}[ok] No violation found\nModel checking completed. No error has been found.\n8 states generated, 7 distinct states found, 0 states left on queue.\n"
        );
        verdict(&passing, &log, &zero, Ok(false), Ok(None), None, &session).map(|_| ())
    };
    assert_eq!(completed(""), Ok(()));
    assert_eq!(completed("note\u{b}"), Ok(()));
    let incomplete = "stray: expected a completed check without violation (exit 0)";
    for ahead in ["  ", "note: "] {
        assert_eq!(
            completed(ahead),
            Err(Refused::Mismatch(incomplete.into())),
            "{ahead}"
        );
    }
}

#[test]
fn every_state_s_text_ends_at_the_first_report_line_below_its_header() {
    let temporal = stray(false);
    let finished = "Finished checking temporal properties in 00s at 2026-01-01 00:00:00\n";
    let marker = "State 3: Stuttering\n";
    let between = "stray: the violation's trace holds the line '4 states generated, 3 distinct states \
                   found, 0 states left on queue' between its states 2 and 3";
    for (report, tail, held) in [
        (COUNTS, "", Err(Refused::Mismatch(between.into()))),
        (finished, COUNTS, length(2)),
    ] {
        let judged = |state: &str| {
            let states = format!("{FIRST}State 2: <step>\n{state}{report}{marker}{tail}");
            traced(&temporal, &states)
        };
        assert_eq!(judged(""), empty(2), "{report}");
        assert_eq!(judged("/\\ x = 1\n"), held, "{report}");
    }
    let invariant = stray(true);
    let heading = "Error: The behavior up to this point is:\n";
    let judged = |second: &str| {
        let states =
            format!("{FIRST}State 2: <step>\n{second}State 3: <step>\n/\\ x = 2\n\n{COUNTS}");
        traced(&invariant, &states)
    };
    assert_eq!(judged(heading), empty(2));
    assert_eq!(judged(&format!("{heading}/\\ x = 1\n")), empty(2));
    assert_eq!(judged(&format!("/\\ x = 1\n{heading}")), length(3));
    assert_eq!(judged("/\\ x = 1\n\n"), length(3));

    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let repeated = "peer |-> \"c1\", verdict |-> \"confirm\" ]\n";
    assert_eq!(log.matches(repeated).count(), 1);
    let counter = "Error: The following behavior constitutes a counter-example:\n";
    let below = format!("peer |-> \"c1\" ]\n{counter}verdict |-> \"confirm\"\n");
    let refused = "no peer's lasso shows the displaced pending handshake (['c1']), a repeated \
                   CONFIRM ([]) and its mismatch under the foreign pending handshake (['c1'])";
    assert_eq!(
        rejudged(row, &log.replace(repeated, &below)),
        Err(Refused::Mismatch(refused.into()))
    );
}

#[test]
fn a_lasso_s_back_edge_follows_the_largest_state_of_a_trace_printed_in_rising_order() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let (first, rest) = log.split_once("State 2: ").unwrap();
    let (second, rest) = rest.split_once("State 3: ").unwrap();
    let (third, tail) = rest.split_once(BACK_EDGE).unwrap();
    let printed = |blocks: &[(u64, &str)]| {
        let block = |&(state, block): &(u64, &str)| match state {
            1 => block.to_owned(),
            _ => format!("State {state}: {block}"),
        };
        let blocks: String = blocks.iter().map(block).collect();
        format!("{blocks}{BACK_EDGE}{tail}")
    };
    let lasso = |log: &str| rejudged(row, log).map(|facts| facts.get("lasso").cloned());
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let own = printed(&[(1, first), (2, second), (3, third)]);
    assert_eq!(own, log);
    assert_eq!(lasso(&own), Ok(Some(Value::Array(looped.into()))));
    let longer = [2u64, 4].map(|state| Value::Integer(Integer::from(state)));
    let fourth = printed(&[(1, first), (2, second), (3, third), (4, third)]);
    assert_eq!(lasso(&fourth), Ok(Some(Value::Array(longer.into()))));
    for exchanged in [
        printed(&[(1, first), (3, third), (2, second)]),
        printed(&[(2, second), (1, first), (3, third)]),
        printed(&[(1, first), (3, third), (2, second), (4, third)]),
    ] {
        assert_eq!(
            lasso(&exchanged),
            Err(Refused::Mismatch(NO_LASSO.into())),
            "{exchanged}"
        );
    }
}

#[test]
fn a_lasso_is_read_for_a_temporal_property_s_violation_alone() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let session = recorded_session();
    let declared = |invariant: bool, expected: Expected| {
        let property = Some("held".to_owned());
        Case::try_from(CaseFields {
            invariant: property.clone().filter(|_| invariant),
            temporal: property.filter(|_| !invariant),
            expected,
            lasso: true,
            ..CaseFields::new("stray")
        })
        .unwrap()
    };
    let judged = |case: &Case, log: &str, status: u64| {
        let status = Value::Integer(Integer::from(status));
        let found = verdict(case, log, &status, Ok(false), Ok(None), None, &session);
        found.map(|facts| facts.get("lasso").cloned())
    };
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let temporal = declared(false, Expected::Violation);
    assert_eq!(
        judged(&temporal, log, 1),
        Ok(Some(Value::Array(looped.into())))
    );
    let none = Err(Refused::Mismatch(NO_LASSO.into()));
    let invariant = declared(true, Expected::Violation);
    let violated = log.replace(TEMPORAL, INVARIANT);
    let looped = "stray: the trace of an invariant's violation holds a back edge";
    assert_eq!(
        judged(&invariant, &violated, 1),
        Err(Refused::Mismatch(looped.into()))
    );
    assert_eq!(
        judged(&invariant, &violated.replace(BACK_EDGE, ""), 1),
        none
    );
    let (trace, _) = log.split_once(TEMPORAL).unwrap();
    assert!(trace.ends_with(BACK_EDGE));
    let rows = rule_rows(&ROWS, "a_lasso_is_one_loop");
    let passing = rows.iter().find(|row| named(row, "state::lasso-on-a-pass"));
    let passing = passing.expect("the recorded passing case that declares a lasso");
    let passed = format!("{trace}{}", text(get(passing, "log")));
    for invariant in [true, false] {
        let case = declared(invariant, Expected::Ok);
        assert_eq!(judged(&case, &passed, 0), none, "{invariant}");
    }
    assert_eq!(
        rejudged(passing, &passed),
        Err(Refused::Mismatch(NO_LASSO.into()))
    );
}

#[test]
fn a_state_header_whose_label_is_no_number_is_refused_where_the_labels_go_unread() {
    let temporal = stray(false);
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    assert_eq!(
        traced(&temporal, &format!("{FIRST}{second}{COUNTS}")),
        length(2)
    );
    let unnumbered = |label: &str| {
        Err(Refused::Mismatch(format!(
            "stray: the violation's trace holds the state header 'State {label}: ', whose label is no \
             state number"
        )))
    };
    let bad = "State bad: <step>\n/\\ x = 2\n\n";
    let marker = "State 3: Stuttering\n";
    let back = "Back to state 1: <step>\n";
    for states in [
        format!("{FIRST}{second}{bad}"),
        format!("{FIRST}{bad}{second}"),
        format!("{FIRST}{second}State bad: Stuttering\n"),
        format!("{FIRST}{second}{marker}{bad}"),
        format!("{FIRST}{second}{bad}{back}"),
        format!("{FIRST}{second}{back}{bad}"),
    ] {
        let judged = traced(&temporal, &format!("{states}{COUNTS}"));
        assert_eq!(judged, unnumbered("bad"), "{states}");
    }
    let third = format!("{FIRST}{second}State 3rd: <step>\n/\\ x = 2\n\n{COUNTS}");
    assert_eq!(traced(&temporal, &third), unnumbered("3rd"));
    let under = format!("{FIRST}State 2: <step>\n{bad}{COUNTS}");
    assert_eq!(traced(&temporal, &under), empty(2));
    let numbered = format!("{FIRST}{second}{marker}State 4: <step>\n/\\ x = 2\n\n{COUNTS}");
    let follows = "stray: the trace's state 4 follows the stuttering marker of state 3";
    assert_eq!(
        traced(&temporal, &numbered),
        Err(Refused::Mismatch(follows.into()))
    );
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let headed = "broken-progress: the violation's trace holds the state header 'State bad: ', whose \
                  label is no state number";
    for edge in [format!("{bad}{BACK_EDGE}"), format!("{BACK_EDGE}{bad}")] {
        assert_eq!(
            rejudged(row, &log.replace(BACK_EDGE, &edge)),
            Err(Refused::Mismatch(headed.into())),
            "{edge}"
        );
    }
    let labelled = "stray: the violation's trace holds 2 states labelled ['1', '2', 'bad'], not \
                    states 1 to N in order";
    assert_eq!(
        traced(&stray(true), &format!("{FIRST}{second}{bad}{COUNTS}")),
        Err(Refused::Mismatch(labelled.into()))
    );
}

#[test]
fn a_simulation_s_and_a_replay_s_report_lines_each_start_a_line() {
    let simulation = ("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let passed = "test result: ok. 1 passed;";
    for ((rule, held), line, refusal) in [
        (
            simulation,
            "[ok] No violation found",
            "simulation: the simulation found a violation or failed",
        ),
        (
            simulation,
            "Trace length statistics: ",
            "simulation: the simulation reported no trace lengths or other witnesses",
        ),
        (
            ("a_bound_replay_reports_its_counts", "traces=22 actions=226"),
            passed,
            "tenure-replay: core replay failed or reported no agreement",
        ),
        (
            (
                "the_connect_replay_reaches_every_action",
                "0 failed; 0 ignored",
            ),
            passed,
            "connect-replay: the Connect replay diverged, failed or reported no agreement",
        ),
    ] {
        let row = recorded_row(rule, held);
        let log = text(get(row, "log"));
        assert_eq!(log.matches(line).count(), 1, "{rule}: {line}");
        let judged = |ahead: &str| {
            let moved = log.replace(line, &format!("{ahead}{line}"));
            rejudged(row, &moved).map(|_| ())
        };
        assert_eq!(judged(""), Ok(()), "{rule}: {line}");
        for ahead in ["note: ", "  "] {
            assert_eq!(
                judged(ahead),
                Err(Refused::Mismatch(refusal.into())),
                "{rule}: {ahead:?} ahead of {line}"
            );
        }
    }
}

fn breaks() -> impl Iterator<Item = char> {
    (0..=0x10_ffff)
        .filter(|&code| is_line_break(code))
        .filter_map(char::from_u32)
}

fn stray_of(invariant: bool, states: u64) -> Case {
    Case::try_from(CaseFields {
        trace: Some(Integer::from(states)),
        ..stray(invariant).fields().clone()
    })
    .unwrap()
}

#[test]
fn a_state_header_behind_any_line_break_is_read_as_a_header_of_the_trace() {
    let two = stray_of(true, 2);
    let refused = |sentence: &str| Err(Refused::Mismatch(format!("stray: {sentence}")));
    for ahead in breaks() {
        for second in ["State 2: <step>\n/\\ x = 1\n", "State 2: <step>\n/\\ x = 1"] {
            let third = |header: &str| {
                let states = format!("{FIRST}{second}{ahead}{header}<step>\n/\\ x = 2\n\n{COUNTS}");
                traced(&two, &states)
            };
            assert_eq!(
                third("State 3: "),
                refused("the violation's trace holds 3 states, not states 1 to 2 in order"),
                "{ahead:?} behind {second:?}"
            );
            assert_eq!(
                third(" State 3: "),
                refused(
                    "the violation's trace holds the state header ' State 3: ', not one of the form \
                     'State <label>: '"
                ),
                "{ahead:?} behind {second:?}"
            );
            assert_eq!(
                third("State bad: "),
                refused(
                    "the violation's trace holds 2 states labelled ['1', '2', 'bad'], not states 1 to \
                     N in order"
                ),
                "{ahead:?} behind {second:?}"
            );
        }
    }
}

const COMPLETED: &str =
    "[ok] No violation found\nModel checking completed. No error has been found.\n";
const WHOLE: &str = "8 states generated, 7 distinct states found, 0 states left on queue.";
const DEEP: &str = "The depth of the complete state graph search is 17.";

fn searched(log: &str) -> Result<Object, Refused> {
    let deep = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        depth: Some(Depth::from(Integer::from(17u64))),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let zero = Value::Integer(Integer::from(0u64));
    let session = recorded_session();
    verdict(&deep, log, &zero, Ok(false), Ok(None), None, &session)
}

fn damaged_summary(line: &str) -> Refused {
    Refused::Mismatch(format!(
        "stray: the log's last state-count summary is '{line}', not one of the form '<count> states \
         generated, <count> distinct states found, <count> states left on queue'"
    ))
}

#[test]
fn a_summary_and_its_depth_line_behind_any_line_break_are_lines_of_their_own() {
    let queued = "9 states generated, 7 distinct states found, 1 states left on queue.";
    let stopped = "stray: the search stopped with 1 states left on its queue";
    let cut = "9 states generated, x distinct";
    let more = "The depth of the complete state graph search is 17 or more.";
    let unread = format!(
        "stray: the log's depth line is '{more}', not one of the form 'The depth of the complete \
         state graph search is <depth>'"
    );
    let seventeen = Value::Integer(Integer::from(17u64));
    for ahead in breaks() {
        for notice in ["", "notice"] {
            let last = |line: &str| {
                searched(&format!(
                    "{COMPLETED}{WHOLE}\n{DEEP}\n{notice}{ahead}{line}\n"
                ))
            };
            assert_eq!(
                last(queued),
                Err(Refused::Mismatch(stopped.into())),
                "{notice}{ahead:?}"
            );
            assert_eq!(last(cut), Err(damaged_summary(cut)), "{notice}{ahead:?}");
        }
        let below = |line: &str| searched(&format!("{COMPLETED}{WHOLE}{ahead}{line}\n"));
        let facts = below(DEEP).unwrap_or_else(|refused| panic!("{ahead:?}: {refused:?}"));
        assert_eq!(facts.get("depth"), Some(&seventeen), "{ahead:?}");
        assert_eq!(
            below(more),
            Err(Refused::Mismatch(unread.clone())),
            "{ahead:?}"
        );
    }
}

#[test]
fn a_second_back_edge_behind_any_line_break_is_counted() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let edge = BACK_EDGE.trim_end();
    for ahead in breaks() {
        let twice = format!("{edge}{ahead}Back to state 3: <retry>\n");
        assert_eq!(
            rejudged(row, &log.replace(BACK_EDGE, &twice)),
            Err(Refused::Mismatch(NO_LASSO.into())),
            "{ahead:?}"
        );
    }
}

#[test]
fn a_stuttering_marker_behind_any_line_break_is_the_marker_of_its_trace() {
    let marker =
        "stray: the trace of an invariant's violation holds the stuttering marker of state 3";
    let depth = "The depth of the complete state graph search is 2.\n";
    for ahead in breaks() {
        let states = format!(
            "{FIRST}State 2: <step>\n/\\ x = 1\n{ahead}State 3: Stuttering\n{COUNTS}{depth}"
        );
        assert_eq!(
            traced(&stray(true), &states),
            Err(Refused::Mismatch(marker.into())),
            "{ahead:?}"
        );
    }
}

#[test]
fn a_state_of_white_space_and_control_characters_alone_holds_no_state() {
    let last = "State 2: <step>\n/\\ x = 1\n\nError: Invariant q_inv is violated.\n";
    let row = recorded_row("a_tlc_case_ends_as_declared", last);
    let log = text(get(row, "log"));
    assert_eq!(log.matches(last).count(), 1);
    let error = "Error: Invariant q_inv is violated.\n";
    let unheld = "mutant-reuse-epoch: the trace's state 2 holds no state under its header";
    for separator in ['\u{1c}', '\u{1d}', '\u{1e}'] {
        for under in [
            format!("State 2: <step>{separator}{error}"),
            format!("State 2: <step>\n{separator}{error}"),
        ] {
            assert_eq!(
                rejudged(row, &log.replace(last, &under)),
                Err(Refused::Mismatch(unheld.into())),
                "{under:?}"
            );
        }
    }
    let case = stray(true);
    for control in [
        '\u{0}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{1f}', '\u{7f}', '\u{9f}',
    ] {
        for under in [
            format!("{control}\n"),
            format!("\n{control}\n"),
            format!(" {control} \n \n"),
        ] {
            let states = format!("{FIRST}State 2: <step>{under}{COUNTS}");
            assert_eq!(traced(&case, &states), empty(2), "{under:?}");
        }
        let assigned = format!("{FIRST}State 2: <step>\n/\\ x = 1{control}\n{COUNTS}");
        assert_eq!(traced(&case, &assigned), length(2), "{control:?}");
        let inline = format!("{FIRST}State 2: x = 1{control}\n{COUNTS}");
        assert_eq!(traced(&case, &inline), length(2), "{control:?}");
    }
}

#[test]
fn the_stuttering_marker_with_control_characters_behind_it_is_the_marker() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let marker =
        "stray: the trace of an invariant's violation holds the stuttering marker of state 3";
    for control in ['\u{0}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{1f}', '\u{7f}'] {
        let states = format!("{FIRST}{second}State 3: Stuttering{control}\n{COUNTS}");
        assert_eq!(
            traced(&stray_of(true, 3), &states),
            Err(Refused::Mismatch(marker.into())),
            "{control:?}"
        );
        assert_eq!(
            traced(&stray_of(false, 2), &states),
            length(2),
            "{control:?}"
        );
    }
}

#[test]
fn a_last_line_that_starts_with_states_generated_opens_as_the_log_s_summary() {
    let rest = "states generated, 7 distinct states found, 2 states left on queue.";
    let last = |line: &str| searched(&format!("{COMPLETED}{WHOLE}\n{DEEP}\n{line}\n"));
    for line in [rest, "states generated", "states  generated, x"] {
        assert_eq!(last(line), Err(damaged_summary(line)), "{line}");
    }
    for ahead in breaks() {
        assert_eq!(
            last(&format!("notice{ahead}{rest}")),
            Err(damaged_summary(rest)),
            "{ahead:?}"
        );
    }
    let seventeen = Value::Integer(Integer::from(17u64));
    for unread in [format!("x{rest}"), format!("sub{rest}")] {
        let facts = last(&unread).unwrap_or_else(|refused| panic!("{unread}: {refused:?}"));
        assert_eq!(facts.get("depth"), Some(&seventeen), "{unread}");
    }
    let case = stray(true);
    let under = |state: &str| {
        let states = format!("{FIRST}State 2: <step>\n{state}{rest}\n{COUNTS}");
        traced(&case, &states)
    };
    assert_eq!(under(""), empty(2));
    assert_eq!(under("/\\ x = 1\n"), length(2));
}

const FOOTER: &str = "End of statistics (please note that for performance reasons large models\nare best \
                      checked with coverage and cost statistics disabled).\n";

#[test]
fn a_state_s_text_ends_at_the_long_footer_of_tlc_s_coverage_statistics() {
    let case = stray(true);
    let depth = "The depth of the complete state graph search is 2.\n";
    let under = |state: &str| {
        let states = format!("{FIRST}State 2: <step>\n{state}{FOOTER}{COUNTS}{depth}");
        traced(&case, &states)
    };
    assert_eq!(under(""), empty(2));
    assert_eq!(under("\n"), empty(2));
    assert_eq!(under("/\\ x = 1\n"), length(2));
    assert_eq!(under("  "), length(2));
}

#[test]
fn a_back_edge_closes_a_lasso_only_as_a_whole_line() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let lasso = |edge: &str| {
        let facts = rejudged(row, &log.replace(BACK_EDGE, edge));
        facts.map(|facts| facts.get("lasso").cloned())
    };
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let looped = Ok(Some(Value::Array(looped.into())));
    for whole in [
        "Back to state 2",
        "Back to state 2.",
        "Back to state 2: <retry>",
        "Back to state 2: <q1case_session_retry(\"c1\") line 8, col 3 to line 9, col 33 of module q1case>",
    ] {
        assert_eq!(lasso(&format!("{whole}\n")), looped, "{whole}");
    }
    for line in [
        "Back to state 2oops",
        "Back to state 2oops: <retry>",
        "Back to state 2.5: <retry>",
        "Back to state 2:<retry>",
        "Back to state 2 ",
        "Back to state 2: ",
        "Back to state 2: <retry",
        "Back to state 2: retry",
        "Back to state 2: <>",
        "Back to state bad",
        "Back to state",
    ] {
        let damaged = format!(
            "broken-progress: the violation's trace holds the back edge '{line}', not one of the \
             form 'Back to state <state>'"
        );
        for edge in [format!("{line}\n"), format!("{BACK_EDGE}{line}\n")] {
            assert_eq!(
                lasso(&edge),
                Err(Refused::Mismatch(damaged.clone())),
                "{edge:?}"
            );
        }
        let under = format!("{FIRST}State 2: <step>\n{line}\n{COUNTS}");
        assert_eq!(traced(&stray(false), &under), empty(2), "{line}");
        let held = format!("{FIRST}State 2: <step>\n/\\ x = 1\n{line}\n{COUNTS}");
        let undeclared = damaged.replace("broken-progress: ", "stray: ");
        assert_eq!(
            traced(&stray(false), &held),
            Err(Refused::Mismatch(undeclared)),
            "{line}"
        );
    }
}

#[test]
fn an_invariant_s_violation_whose_trace_holds_a_back_edge_is_refused() {
    let second = "State 2: <step>\n/\\ x = 1\n";
    let third = "State 3: <step>\n/\\ x = 2\n";
    let back = "Back to state 1: <step>\n";
    let heading = "Error: The behavior up to this point is:\n";
    let refused = "stray: the trace of an invariant's violation holds a back edge";
    for states in [
        format!("{FIRST}{second}{back}{COUNTS}"),
        format!("{FIRST}{second}{back}{third}{COUNTS}"),
        format!("{FIRST}{second}{heading}{back}{COUNTS}"),
        format!("{back}{FIRST}{second}{COUNTS}"),
        format!("{FIRST}{second}{COUNTS}{back}"),
    ] {
        assert_eq!(
            traced(&stray(true), &states),
            Err(Refused::Mismatch(refused.into())),
            "{states}"
        );
    }
    let looped = format!("{FIRST}{second}{back}{COUNTS}");
    assert_eq!(traced(&stray(false), &looped), length(2));
}

#[test]
fn a_state_numbered_0_is_refused_where_the_labels_go_unread() {
    let zero = "State 0: <step>\n/\\ x = 9\n\n";
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let refused = |name: &str| {
        Err(Refused::Mismatch(format!(
            "{name}: the violation's trace holds a state 0, and TLC numbers a trace's states from 1"
        )))
    };
    let temporal = stray(false);
    assert_eq!(
        traced(&temporal, &format!("{FIRST}{second}{COUNTS}")),
        length(2)
    );
    for states in [
        format!("{zero}{FIRST}{second}{COUNTS}"),
        format!("{FIRST}{second}{zero}{COUNTS}"),
        format!("{FIRST}{second}State 00: <step>\n/\\ x = 9\n\n{COUNTS}"),
    ] {
        assert_eq!(traced(&temporal, &states), refused("stray"), "{states}");
    }
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let first = "State 1: ";
    assert_eq!(log.matches(first).count(), 1);
    let ahead = log.replace(first, &format!("{zero}{first}"));
    assert_eq!(
        rejudged(row, &ahead).map(|facts| facts.get("lasso").cloned()),
        refused("broken-progress")
    );
    let labelled = "stray: the violation's trace holds 3 states labelled ['0', '1', '2'], not states 1 \
                    to N in order";
    assert_eq!(
        traced(&stray(true), &format!("{zero}{FIRST}{second}{COUNTS}")),
        Err(Refused::Mismatch(labelled.into()))
    );
}

const BLANKS: [char; 3] = ['\u{1f}', '\u{a0}', '\u{2003}'];

fn shown(line: &str) -> String {
    python::repr(&Value::String(line.into()))
}

#[test]
fn a_last_summary_with_other_white_space_among_its_words_is_a_damaged_summary() {
    let found = "7 distinct states found, 2 states left on queue.";
    let last = |line: &str| searched(&format!("{COMPLETED}{WHOLE}\n{DEEP}\n{line}\n"));
    let damaged = |line: &str| {
        Err(Refused::Mismatch(format!(
            "stray: the log's last state-count summary is {}, not one of the form '<count> states \
             generated, <count> distinct states found, <count> states left on queue'",
            shown(line)
        )))
    };
    let case = stray(true);
    for blank in BLANKS {
        let counted = [
            format!("9{blank}states generated, {found}"),
            format!("9 states{blank}generated, {found}"),
        ];
        let indented = [
            format!("{blank}9 states generated, {found}"),
            format!("{blank}states generated, {found}"),
        ];
        for line in counted.iter().chain(&indented) {
            assert_eq!(last(line), damaged(line), "{line:?}");
        }
        for line in &counted {
            let under = format!("{FIRST}State 2: <step>\n{line}\n{COUNTS}");
            assert_eq!(traced(&case, &under), empty(2), "{line:?}");
        }
    }
}

#[test]
fn a_state_header_behind_other_white_space_is_a_stray_header() {
    let two = stray_of(true, 2);
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    for blank in BLANKS {
        for header in [format!("{blank}State 3: "), format!("State{blank}3: ")] {
            let states = format!("{FIRST}{second}{header}<step>\n/\\ x = 2\n\n{COUNTS}");
            let stray = format!(
                "stray: the violation's trace holds the state header {}, not one of the form 'State \
                 <label>: '",
                shown(&header)
            );
            assert_eq!(
                traced(&two, &states),
                Err(Refused::Mismatch(stray)),
                "{header:?}"
            );
        }
    }
}

#[test]
fn a_depth_line_with_other_white_space_among_its_words_is_a_damaged_depth_line() {
    let session = recorded_session();
    let zero = Value::Integer(Integer::from(0u64));
    let undeclared = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let depth = |below: &str| {
        let log = format!("{COMPLETED}{WHOLE}\n{below}\n");
        let found = verdict(
            &undeclared,
            &log,
            &zero,
            Ok(false),
            Ok(None),
            None,
            &session,
        );
        found.map(|facts| facts.get("depth").cloned())
    };
    let case = stray(true);
    for blank in BLANKS {
        for line in [
            format!("The depth of the complete state graph search{blank}is 18."),
            format!("The{blank}depth of the complete state graph search is 18."),
            format!("{blank}The depth of the complete state graph search is 18."),
        ] {
            let refused = format!(
                "stray: the log's depth line is {}, not one of the form 'The depth of the complete \
                 state graph search is <depth>'",
                shown(&line)
            );
            assert_eq!(depth(&line), Err(Refused::Mismatch(refused)), "{line:?}");
        }
        let below = format!("The{blank}depth of the complete state graph search is 2.");
        let under = format!("{FIRST}State 2: <step>\n{below}\n{COUNTS}");
        assert_eq!(traced(&case, &under), empty(2), "{below:?}");
    }
}

#[test]
fn a_stuttering_marker_s_line_ends_at_its_own_break() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let held = "stray: the trace's stuttering marker of state 3 holds text below it";
    for ahead in breaks() {
        let states = format!("{FIRST}{second}State 3: Stuttering{ahead}foo\n{COUNTS}");
        assert_eq!(
            traced(&stray(false), &states),
            Err(Refused::Mismatch(held.into())),
            "{ahead:?}"
        );
        let ended = format!("{FIRST}{second}State 3: Stuttering{ahead}{COUNTS}");
        assert_eq!(traced(&stray(false), &ended), length(2), "{ahead:?}");
    }
    let finished = "Finished checking temporal properties in 00s at 2026-01-01 00:00:00\n";
    for format in ["", "\u{200b}"] {
        let marker = format!("{FIRST}{second}State 3: Stuttering{format}\n");
        for below in ["", "\n", " \u{200b}\n\n", finished] {
            let states = format!("{marker}{below}{COUNTS}");
            assert_eq!(traced(&stray_of(false, 2), &states), length(2), "{below:?}");
        }
        let hidden = format!("{marker}/\\ x = 2\n{COUNTS}");
        assert_eq!(
            traced(&stray_of(false, 2), &hidden),
            Err(Refused::Mismatch(held.into())),
            "{format:?}"
        );
    }
}

#[test]
fn a_log_whose_lines_no_allocation_holds_is_a_value_refusal() {
    let log = "a\nb\n";
    let all = held("stray", 2, lines(log)).unwrap();
    let texts: Vec<_> = all.iter().map(|line| line.text).collect();
    assert_eq!(texts, ["a", "b"]);
    let refused = format!("stray: out of memory for the log's {} lines", usize::MAX);
    assert_eq!(
        held("stray", usize::MAX, lines(log)).err(),
        Some(Refused::Value(refused))
    );
}

#[test]
fn a_log_with_cr_lf_line_ends_is_judged_as_its_line_feed_form() {
    let session = recorded_session();
    let count = |count: u64| Value::Integer(Integer::from(count));
    let passed = Value::Integer(Integer::from(0u64));
    let failed = Value::Integer(Integer::from(1u64));
    let undeclared = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let more = "The depth of the complete state graph search is 17 or more.";
    let unread = format!(
        "stray: the log's depth line is '{more}', not one of the form 'The depth of the complete \
         state graph search is <depth>'"
    );
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let depth = "The depth of the complete state graph search is 2.\n";
    let violation =
        format!("[violation] Found an issue\n{INVARIANT}\n{FIRST}{second}{COUNTS}{depth}");
    let mut whole = members([("states", Value::Array([8, 7, 0].map(count).into()))]);
    whole.insert("depth", count(17));
    let mut traced = members([("states", Value::Array([4, 3, 0].map(count).into()))]);
    traced.insert("depth", count(2));
    traced.insert("trace", count(2));
    let logs = [
        (
            &undeclared,
            format!("{COMPLETED}{WHOLE}\n{DEEP}\n"),
            &passed,
        ),
        (
            &undeclared,
            format!("{COMPLETED}{WHOLE}\n{more}\n"),
            &passed,
        ),
        (&stray(true), violation, &failed),
    ];
    let wanted = [Ok(whole), Err(Refused::Mismatch(unread)), Ok(traced)];
    for ends in ["\n", "\r\n"] {
        let judged = logs.each_ref().map(|(case, log, status)| {
            let log = log.replace('\n', ends);
            verdict(case, &log, status, Ok(false), Ok(None), None, &session)
        });
        assert_eq!(judged, wanted, "{ends:?}");
    }
    let texts = |log: &'static str| {
        let line = |line: Line<'static>| (line.at, line.text);
        lines(log).map(line).collect::<Vec<_>>()
    };
    assert_eq!(
        texts("a\r\nb\rc\n\rd\r\n"),
        [(0, "a"), (3, "b"), (5, "c"), (7, ""), (8, "d")]
    );
}

#[test]
fn a_back_edge_behind_white_space_or_with_other_blanks_among_its_words_is_a_damaged_back_edge() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let damaged = |name: &str, line: &str| {
        Err(Refused::Mismatch(format!(
            "{name}: the violation's trace holds the back edge {}, not one of the form 'Back to state \
             <state>'",
            shown(line)
        )))
    };
    let mut indented = Vec::new();
    let mut spaced = vec![
        "Back to state1".to_owned(),
        "Back to state\u{b2}: <step>".to_owned(),
        "Back  to state 1".to_owned(),
        "Back to  state 1: <step>".to_owned(),
    ];
    for blank in BLANKS.into_iter().chain(['\t']) {
        indented.push(format!("{blank}Back to state 1: <step>"));
        spaced.push(format!("Back{blank}to state 1: <step>"));
        spaced.push(format!("Back to{blank}state 1"));
    }
    indented.push(" Back to state 1".to_owned());
    for (edge, first_column) in indented
        .iter()
        .map(|edge| (edge, false))
        .chain(spaced.iter().map(|edge| (edge, true)))
    {
        let states = format!("{FIRST}{second}{edge}\n{COUNTS}");
        for invariant in [true, false] {
            assert_eq!(
                traced(&stray(invariant), &states),
                damaged("stray", edge),
                "{edge:?} under an invariant: {invariant}"
            );
        }
        let twice = log.replace(BACK_EDGE, &format!("{BACK_EDGE}{edge}\n"));
        let lasso = rejudged(row, &twice).map(|facts| facts.get("lasso").cloned());
        assert_eq!(lasso, damaged("broken-progress", edge), "{edge:?}");
        let under = format!("{FIRST}State 2: <step>\n{edge}\n{COUNTS}");
        let wanted = if first_column {
            empty(2)
        } else {
            damaged("stray", edge)
        };
        assert_eq!(traced(&stray(false), &under), wanted, "{edge:?}");
    }
    let other = format!("{FIRST}State 2: <step>\nBack to statement = 1\n{COUNTS}");
    assert_eq!(traced(&stray(false), &other), length(2));
}

#[test]
fn a_tlc_case_and_a_simulation_take_one_verdict_line_of_the_wrapper() {
    let session = recorded_session();
    let passing = Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        ..CaseFields::new("stray")
    })
    .unwrap();
    let judged = |case: &Case, log: &str, status: u64| {
        let status = Value::Integer(Integer::from(status));
        let found = verdict(case, log, &status, Ok(false), Ok(None), None, &session);
        found.map(|_| ())
    };
    let ok = "[ok] No violation found";
    let violation = "[violation] Found an issue";
    let completed = |ahead: &str| format!("{ahead}{COMPLETED}{WHOLE}\n");
    assert_eq!(judged(&passing, &completed(""), 0), Ok(()));
    let incomplete = "stray: expected a completed check without violation (exit 0)";
    for ahead in [violation, ok] {
        assert_eq!(
            judged(&passing, &completed(&format!("{ahead}\n")), 0),
            Err(Refused::Mismatch(incomplete.into())),
            "{ahead}"
        );
    }
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let violated =
        |ahead: &str| format!("{ahead}{violation}\n{INVARIANT}\n{FIRST}{second}{COUNTS}");
    assert_eq!(judged(&stray(true), &violated(""), 1), Ok(()));
    let unsettled = format!("stray: expected '{INVARIANT}' (exit 1)");
    for ahead in [ok, violation] {
        assert_eq!(
            judged(&stray(true), &violated(&format!("{ahead}\n")), 1),
            Err(Refused::Mismatch(unsettled.clone())),
            "{ahead}"
        );
    }
    let state = |verdict: &str| {
        let states = format!("{FIRST}State 2: <step>\n/\\ x = 1\n{verdict}\n{COUNTS}");
        format!("{violation}\n{INVARIANT}\n{states}")
    };
    for below in [ok, violation] {
        assert_eq!(
            judged(&stray(true), &state(below), 1),
            Err(Refused::Mismatch(unsettled.clone())),
            "{below}"
        );
    }
    let row = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(row, "log"));
    assert_eq!(log.matches(ok).count(), 1);
    assert_eq!(rejudged(row, log).map(|_| ()), Ok(()));
    let failed = "simulation: the simulation found a violation or failed";
    for ahead in [violation, ok] {
        assert_eq!(
            rejudged(row, &format!("{ahead}\n{log}")).map(|_| ()),
            Err(Refused::Mismatch(failed.into())),
            "{ahead}"
        );
    }
}

#[test]
fn a_back_edge_of_a_case_that_declares_no_lasso_names_a_state_of_its_trace() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let closed = |to: &str| {
        let states = format!("{FIRST}{second}Back to state {to}: <step>\n{COUNTS}");
        traced(&stray(false), &states)
    };
    for to in ["1", "2", "02"] {
        assert_eq!(closed(to), length(2), "{to}");
    }
    for (to, state) in [("99", 99), ("3", 3), ("0", 0), ("099", 99)] {
        let refused = format!(
            "stray: the violation's trace ends in a back edge to state {state}, and the trace holds no \
             state {state}"
        );
        assert_eq!(closed(to), Err(Refused::Mismatch(refused)), "{to}");
    }
    let long = "9".repeat(crate::json::MAX_INTEGER_DIGITS + 1);
    assert!(matches!(closed(&long), Err(Refused::Value(_))));
    let sparse = |to: u64| {
        let third = "State 3: <step>\n/\\ x = 2\n\n";
        let states = format!("{FIRST}{third}Back to state {to}: <step>\n{COUNTS}");
        traced(&stray(false), &states)
    };
    assert_eq!(sparse(3), length(2));
    let unheld = "stray: the violation's trace ends in a back edge to state 2, and the trace holds no \
                  state 2";
    assert_eq!(sparse(2), Err(Refused::Mismatch(unheld.into())));
    let stray_edge =
        "stray: the violation's trace holds a back edge that does not close its last state";
    let marker = "State 3: Stuttering\n";
    let edge = |to: u64| format!("Back to state {to}: <step>\n");
    for states in [
        format!("{FIRST}{second}{COUNTS}{}", edge(9)),
        format!("{FIRST}{second}{COUNTS}{}", edge(1)),
        format!(
            "{FIRST}{second}Error: The behavior up to this point is:\n{}{COUNTS}",
            edge(9)
        ),
        format!("{FIRST}{}{second}{COUNTS}", edge(9)),
        format!("{FIRST}{}{second}{COUNTS}", edge(1)),
        format!("{}{FIRST}{second}{COUNTS}", edge(9)),
        format!("{FIRST}{second}{marker}{}{COUNTS}", edge(9)),
        format!("{FIRST}{second}{}{}{COUNTS}", edge(1), edge(9)),
        format!("{FIRST}{second}{}{}{COUNTS}", edge(1), edge(2)),
    ] {
        assert_eq!(
            traced(&stray(false), &states),
            Err(Refused::Mismatch(stray_edge.into())),
            "{states}"
        );
    }
    let stuttering = format!("{FIRST}{second}{marker}{COUNTS}");
    assert_eq!(traced(&stray(false), &stuttering), length(2));
}

#[test]
fn a_refusal_quotes_the_first_200_characters_of_a_long_line() {
    let cut = |line: &str| {
        let head: String = line.chars().take(200).collect();
        let more = line.chars().count() - 200;
        format!("{} and {more} more characters", shown(&head))
    };
    let refused = |sentence: String| {
        assert!(sentence.len() < 1024, "{}", sentence.len());
        Err(Refused::Mismatch(format!("stray: {sentence}")))
    };
    let long = "\u{e9}".repeat(1 << 16);
    let depth = format!("The depth of the complete state graph search is {long}");
    assert_eq!(
        searched(&format!("{COMPLETED}{WHOLE}\n{depth}\n")).map(|_| ()),
        refused(format!(
            "the log's depth line is {}, not one of the form 'The depth of the complete state graph \
             search is <depth>'",
            cut(&depth)
        ))
    );
    let counts = format!("9 states generated, {long}");
    assert_eq!(
        searched(&format!("{COMPLETED}{WHOLE}\n{DEEP}\n{counts}\n")).map(|_| ()),
        refused(format!(
            "the log's last state-count summary is {}, not one of the form '<count> states generated, \
             <count> distinct states found, <count> states left on queue'",
            cut(&counts)
        ))
    );
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let temporal = stray(false);
    let judged = |line: &str| traced(&temporal, &format!("{FIRST}{second}{line}\n{COUNTS}"));
    let edge = format!("Back to state {long}");
    assert_eq!(
        judged(&edge).map(|_| ()),
        refused(format!(
            "the violation's trace holds the back edge {}, not one of the form 'Back to state <state>'",
            cut(&edge)
        ))
    );
    let joined = format!("State {long}:x");
    assert_eq!(
        judged(&joined).map(|_| ()),
        refused(format!(
            "the violation's trace holds the state header {}, not one of the form 'State <label>: '",
            cut(&joined)
        ))
    );
    let labelled = format!("State {long}: ");
    assert_eq!(
        judged(&format!("{labelled}<step>\n/\\ x = 2\n")).map(|_| ()),
        refused(format!(
            "the violation's trace holds the state header {}, whose label is no state number",
            cut(&labelled)
        ))
    );
    let short = "The depth of the complete state graph search is 5 or more.";
    assert_eq!(short.chars().count(), 58);
    let exact = format!("{short}{}", "x".repeat(142));
    assert_eq!(
        searched(&format!("{COMPLETED}{WHOLE}\n{exact}\n")).map(|_| ()),
        refused(format!(
            "the log's depth line is '{exact}', not one of the form 'The depth of the complete state \
             graph search is <depth>'"
        ))
    );
}

#[test]
fn a_line_of_the_run_s_end_between_two_states_of_a_trace_is_refused() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let third = "State 3: <step>\n/\\ x = 2\n\n";
    let between = |line: &str, above: u64, below: u64| {
        Err(Refused::Mismatch(format!(
            "stray: the violation's trace holds the line {} between its states {above} and {below}",
            shown(line)
        )))
    };
    let counts = "9 states generated, 9 distinct states found, 0 states left on queue.";
    let depth = "The depth of the complete state graph search is 9.";
    for line in [
        counts,
        depth,
        "Finished in 01s at (2026-01-01 00:00:00)",
        "[violation] 1 issue",
        "[ok] 1 run",
        "Trace exploration spec path: ./stray_TTrace_1.tla",
    ] {
        for invariant in [true, false] {
            let case = stray(invariant);
            let first = format!("{FIRST}{line}\n{second}{COUNTS}");
            assert_eq!(traced(&case, &first), between(line, 1, 2), "{line}");
            let last = format!("{FIRST}{second}{line}\n{third}{COUNTS}");
            assert_eq!(traced(&case, &last), between(line, 2, 3), "{line}");
            let below = format!("{FIRST}{second}{line}\n{COUNTS}");
            assert_eq!(traced(&case, &below), length(2), "{line}");
            let above = format!("{line}\n{FIRST}{second}{COUNTS}");
            assert_eq!(traced(&case, &above), length(2), "{line}");
        }
    }
    let both = format!("{FIRST}{counts}\n{depth}\n{second}");
    assert_eq!(traced(&stray(true), &both), between(counts, 1, 2));
    let marker = format!("{FIRST}{second}{COUNTS}State 3: Stuttering\n");
    assert_eq!(
        traced(&stray(false), &marker),
        between(COUNTS.trim_end(), 2, 3)
    );
    for kept in [
        "Progress(3) at 2026-01-01 00:00:00: 9 states generated, 9 distinct states found, 0 states left on queue.",
        "Error: The behavior up to this point is:",
        "Finished checking temporal properties in 00s at 2026-01-01 00:00:00",
        "The coverage statistics at 2026-01-01 00:00:00",
        "<step line 4, col 3 to line 6, col 9 of module session>: 1:2",
        "End of statistics.",
    ] {
        let states = format!("{FIRST}{second}{kept}\n{third}{COUNTS}");
        assert_eq!(traced(&stray(false), &states), length(3), "{kept}");
        let behind = format!("{FIRST}{kept}\n{counts}\n{second}{COUNTS}");
        assert_eq!(
            traced(&stray(false), &behind),
            between(counts, 1, 2),
            "{kept}"
        );
    }
    for indented in [format!("  {counts}"), format!("\t{depth}")] {
        for invariant in [true, false] {
            let case = stray(invariant);
            let first = format!("{FIRST}{indented}\n{second}{COUNTS}");
            assert_eq!(
                traced(&case, &first),
                between(&indented, 1, 2),
                "{indented}"
            );
            let last = format!("{FIRST}{second}{indented}\n{third}{COUNTS}");
            assert_eq!(traced(&case, &last), between(&indented, 2, 3), "{indented}");
            let below = format!("{FIRST}{second}{indented}\n{COUNTS}");
            assert_eq!(traced(&case, &below), length(2), "{indented}");
        }
        let heading = "Error: The behavior up to this point is:";
        let unread = format!("{FIRST}{heading}\n{indented}\n{second}{COUNTS}");
        assert_eq!(traced(&stray(true), &unread), between(&indented, 1, 2));
        let marker = format!("{FIRST}{second}{indented}\nState 3: Stuttering\n{COUNTS}");
        assert_eq!(traced(&stray(false), &marker), between(&indented, 2, 3));
    }
    let nines = "9".repeat(5000);
    let long = format!("9{} and 4800 more digits", "9".repeat(199));
    let cut = |above: &str, below: &str| {
        Err(Refused::Mismatch(format!(
            "stray: the violation's trace holds the line {} between its states {above} and {below}",
            shown(counts)
        )))
    };
    let above = format!("State {nines}: <step>\n/\\ x = 0\n\n{counts}\n{second}{COUNTS}");
    assert_eq!(traced(&stray(false), &above), cut(&long, "2"));
    let below = format!("{FIRST}{counts}\nState {nines}: <step>\n/\\ x = 1\n\n{COUNTS}");
    assert_eq!(traced(&stray(false), &below), cut("1", &long));
}

/// The displaced pending handshake may stand ahead of the loop or in the loop itself.
#[test]
fn a_lasso_s_displaced_handshake_may_stand_inside_its_loop() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let ahead = text(get(row, "log"));
    let repeated = "peer |-> \"c1\", verdict |-> \"confirm\" ]\n";
    let displaced = "pendingDisplaced |-> TRUE ]\n";
    for held in [repeated, displaced] {
        assert_eq!(ahead.matches(held).count(), 1, "{held}");
    }
    let nowhere = ahead.replace(displaced, "pendingDisplaced |-> FALSE ]\n");
    assert!(rejudged(row, &nowhere).is_err());
    let both = repeated.replace(" ]\n", &format!(", {displaced}"));
    let inside = nowhere.replace(repeated, &both);
    let facts = rejudged(row, &inside).unwrap();
    assert_eq!(json::line(facts.get("lasso").unwrap()), "[2, 3]");
}

#[test]
fn a_lasso_s_event_is_the_record_of_its_state_outside_the_record_s_strings() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let lasso = |log: &str| rejudged(row, log).map(|facts| facts.get("lasso").cloned());
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let looped = Ok(Some(Value::Array(looped.into())));
    let refused = |displaced: &str, repeat: &str, mismatch: &str| {
        Err(Refused::Mismatch(format!(
            "no peer's lasso shows the displaced pending handshake ({displaced}), a repeated CONFIRM \
             ({repeat}) and its mismatch under the foreign pending handshake ({mismatch})"
        )))
    };
    let foreign = "pendingForeign |-> TRUE ]\n";
    let displaced = "pendingDisplaced |-> TRUE ]\n";
    let repeated = "peer |-> \"c1\", verdict |-> \"confirm\" ]\n";
    for held in [foreign, displaced, repeated] {
        assert_eq!(log.matches(held).count(), 1, "{held}");
    }
    let quoted = "pendingForeign |-> FALSE, note |-> \"pendingForeign |-> TRUE\" ]\n";
    assert_eq!(
        lasso(&log.replace(foreign, quoted)),
        refused("['c1']", "['c1']", "[]")
    );
    let quoted = "pendingDisplaced |-> FALSE, note |-> \"pendingDisplaced |-> TRUE\" ]\n";
    assert_eq!(
        lasso(&log.replace(displaced, quoted)),
        refused("[]", "['c1']", "['c1']")
    );
    for inside in [
        "x, pendingForeign |-> TRUE, y",
        "x, pendingForeign |-> TRUE ]",
    ] {
        let noted = format!("pendingForeign |-> FALSE, note |-> \"{inside}\" ]\n");
        assert_eq!(
            lasso(&log.replace(foreign, &noted)),
            refused("['c1']", "['c1']", "[]"),
            "{inside}"
        );
    }
    for inside in [
        "x, pendingDisplaced |-> TRUE, y",
        "x, pendingDisplaced |-> TRUE ]",
    ] {
        let noted = format!("pendingDisplaced |-> FALSE, note |-> \"{inside}\" ]\n");
        assert_eq!(
            lasso(&log.replace(displaced, &noted)),
            refused("[]", "['c1']", "['c1']"),
            "{inside}"
        );
    }
    for note in [
        "note: pendingForeign |-> TRUE\n",
        "  pendingForeign |-> TRUE\n",
        "pendingForeign |-> TRUE ]\n",
    ] {
        let below = format!("pendingForeign |-> FALSE ]\n{note}");
        assert_eq!(
            lasso(&log.replace(foreign, &below)),
            refused("['c1']", "['c1']", "[]"),
            "{note}"
        );
    }
    let bracket = "note |-> \"] \\\" [\", pendingForeign |-> TRUE ]\n";
    assert_eq!(lasso(&log.replace(foreign, bracket)), looped);
    let named = "note |-> \"peer |-> \\\"c9\\\" \", peer |-> \"c1\", verdict |-> \"confirm\" ]\n";
    assert_eq!(lasso(&log.replace(repeated, named)), looped);
    let last = "verdict |-> \"confirm\", peer |-> \"c1\" ]\n";
    assert_eq!(lasso(&log.replace(repeated, last)), looped);
    let third = "State 3: <deliverToOwner>\n";
    assert_eq!(log.matches(third).count(), 1);
    let quoted =
        format!("{third}/\\ q1case_note = \"session_last = [ pendingForeign |-> FALSE ]\"\n");
    assert_eq!(lasso(&log.replace(third, &quoted)), looped);
    for open in [
        "pendingForeign |-> FALSE\nnote: pendingForeign |-> TRUE\n",
        "pendingForeign |-> TRUE\n",
    ] {
        assert_eq!(
            lasso(&log.replace(foreign, open)),
            refused("['c1']", "['c1']", "[]"),
            "{open}"
        );
    }
    let padded = log.replacen("q1case_session_last = [", "q1case_session_last =  [", 3);
    assert_eq!(padded.matches("=  [").count(), 3);
    assert_eq!(lasso(&padded), refused("[]", "[]", "[]"));
    for field in [
        "pendingForeign |-> FALSE, xpendingForeign |-> TRUE ]\n",
        "pendingForeign |-> FALSE, frame |-> [ pendingForeign |-> TRUE ] ]\n",
        "pendingForeign |-> TRUEX ]\n",
    ] {
        assert_eq!(
            lasso(&log.replace(foreign, field)),
            refused("['c1']", "['c1']", "[]"),
            "{field}"
        );
    }
    let event = "/\\ q1case_session_last = [ act |-> \"deliverToOwner\", peer |-> \"c1\",\n  frame";
    assert_eq!(log.matches(event).count(), 1);
    let framed = "/\\ q1case_session_last = [ frame |-> [ Some |-> [ peer |-> \"c1\", kind |-> \
                  \"confirm\" ] ], act |-> \"deliverToOwner\", peer |-> \"c9\",\n  note";
    assert_eq!(
        lasso(&log.replace(event, framed)),
        refused("['c1']", "['c1']", "['c9']")
    );
    let printed = "/\\ q1case_session_last = [ act |-> \"deliverToOwner\",\n  peer |-> \"c1\",\n  \
                   frame |->\n      [ Some |->\n            [ epoch |-> 1,\n              peer |-> \
                   \"c9\",\n              kind |-> \"confirm\",\n              seq |-> 1 ] ],\n  \
                   verdict |-> \"mismatch\",\n  pendingDisplaced |-> FALSE,\n  pendingForeign |-> \
                   TRUE,\n  behindRepeat |-> FALSE ]\n";
    let (ahead, rest) = log.split_once(event).unwrap();
    let (_, behind) = rest.split_once(foreign).unwrap();
    assert_eq!(lasso(&format!("{ahead}{printed}{behind}")), looped);
}

#[test]
fn a_simulation_s_and_a_replay_s_report_lines_start_behind_any_line_break() {
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let whole = rejudged(simulation, log);
    assert!(whole.is_ok(), "{whole:?}");
    let lengths = "Trace length statistics: ";
    assert_eq!(log.matches(lengths).count(), 1);
    let witnessed = |line: &&str| line.contains(" was witnessed in ");
    let witness = log.lines().find(witnessed).unwrap();
    let foreign = format!("foreign{witness}");
    let other = "simulation: the simulation reported no trace lengths or other witnesses";
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let agreed = "agreement=all\n";
    let replays = [
        (
            core,
            "core replay: ",
            "tenure-replay: core replay failed or reported no agreement",
        ),
        (
            connect,
            "q1 connect replay: ",
            "connect-replay: the Connect replay diverged, failed or reported no agreement",
        ),
    ];
    for (replay, report, unread) in replays {
        let replayed = text(get(replay, "log"));
        assert!(rejudged(replay, replayed).is_ok());
        for held in [report, agreed] {
            assert_eq!(replayed.matches(held).count(), 1, "{held}");
        }
        let joined = replayed.replace(report, &format!("note: {report}"));
        assert_eq!(
            rejudged(replay, &joined),
            Err(Refused::Mismatch(unread.into()))
        );
    }
    for ahead in breaks() {
        let moved = log.replace(lengths, &format!("note{ahead}{lengths}"));
        assert_eq!(rejudged(simulation, &moved), whole, "{ahead:?}");
        let added = log.replace(witness, &format!("{witness}{ahead}{foreign}"));
        assert_eq!(
            rejudged(simulation, &added),
            Err(Refused::Mismatch(other.into())),
            "{ahead:?}"
        );
        for (replay, report, _) in replays {
            let replayed = text(get(replay, "log"));
            let counted = rejudged(replay, replayed);
            let moved = replayed.replace(report, &format!("note{ahead}{report}"));
            assert_eq!(rejudged(replay, &moved), counted, "{ahead:?}");
            let ended = replayed.replace(agreed, &format!("agreement=all{ahead}note\n"));
            assert_eq!(rejudged(replay, &ended), counted, "{ahead:?}");
        }
    }
}

#[test]
fn a_format_character_is_no_text_of_a_state_and_no_part_of_the_stuttering_marker() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let marker =
        "stray: the trace of an invariant's violation holds the stuttering marker of state 3";
    for format in ['\u{ad}', '\u{200b}', '\u{2060}', '\u{feff}'] {
        for under in [
            format!("{format}\n"),
            format!("\n{format}\n"),
            format!(" {format} \n{format}\n"),
        ] {
            let states = format!("{FIRST}State 2: <step>{under}{COUNTS}");
            assert_eq!(traced(&stray(true), &states), empty(2), "{under:?}");
        }
        let assigned = format!("{FIRST}State 2: <step>{format}\n/\\ x = 1{format}\n{COUNTS}");
        assert_eq!(traced(&stray(true), &assigned), length(2), "{format:?}");
        for stuttering in [
            format!("State 3: Stuttering{format}\n"),
            format!("State 3: {format}Stuttering\n"),
        ] {
            let states = format!("{FIRST}{second}{stuttering}{COUNTS}");
            assert_eq!(
                traced(&stray_of(true, 3), &states),
                Err(Refused::Mismatch(marker.into())),
                "{stuttering:?}"
            );
            assert_eq!(
                traced(&stray_of(false, 2), &states),
                length(2),
                "{stuttering:?}"
            );
        }
    }
}

#[test]
fn a_report_line_behind_any_line_break_ends_the_text_of_a_label_only_state() {
    let heading = "Error: The behavior up to this point is:\n";
    for ahead in breaks() {
        let under = |state: &str| {
            let states = format!("{FIRST}State 2: <step>{state}{ahead}{heading}{COUNTS}");
            traced(&stray(true), &states)
        };
        assert_eq!(under(""), empty(2), "{ahead:?}");
        assert_eq!(under("\n/\\ x = 1"), length(2), "{ahead:?}");
    }
}

#[test]
fn a_header_in_another_form_below_the_stuttering_marker_is_refused() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let marker = "State 3: Stuttering\n";
    let stuttering = format!("{FIRST}{second}{marker}");
    assert_eq!(
        traced(&stray(false), &format!("{stuttering}{COUNTS}")),
        length(2)
    );
    for (header, refused) in [
        (
            " State 4: ",
            "holds the state header ' State 4: ', not one of the form 'State <label>: '",
        ),
        (
            "State 4 ",
            "holds the state header 'State 4 ', not one of the form 'State <label>: '",
        ),
        (
            "State bad: ",
            "holds the state header 'State bad: ', whose label is no state number",
        ),
    ] {
        let states = format!("{stuttering}{header}<step>\n/\\ x = 2\n{COUNTS}");
        assert_eq!(
            traced(&stray(false), &states),
            Err(Refused::Mismatch(format!(
                "stray: the violation's trace {refused}"
            ))),
            "{header}"
        );
    }
}

#[test]
fn a_second_report_or_result_line_and_counts_that_disagree_are_refused() {
    let refused = |sentence: &str| Err(Refused::Mismatch(sentence.to_owned()));
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let passed = "test result: ok. 1 passed;";
    for (row, report, other, sentence) in [
        (
            core,
            "core replay: traces=22 actions=226 agreement=all",
            "core replay: traces=1 actions=1 agreement=all",
            "tenure-replay: core replay failed or reported no agreement",
        ),
        (
            connect,
            "q1 connect replay: traces=60 actions=2050 longest=41 ",
            "q1 connect replay: traces=60 actions=61 longest=1 per_action=init:61 agreement=all",
            "connect-replay: the Connect replay diverged, failed or reported no agreement",
        ),
    ] {
        let log = text(get(row, "log"));
        let own = rejudged(row, log);
        assert!(own.is_ok(), "{own:?}");
        for held in [report, passed] {
            assert_eq!(log.matches(held).count(), 1, "{held}");
        }
        for ahead in ['\n', '\u{b}'] {
            for second in [
                other,
                "test result: FAILED. 0 passed; 1 failed;",
                "test result: ok. 1 passed;",
                "test result: ok. 0 passed;",
            ] {
                let before = format!("{second}{ahead}{log}");
                assert_eq!(rejudged(row, &before), refused(sentence), "{before}");
                let behind = format!("{log}note{ahead}{second}\n");
                assert_eq!(rejudged(row, &behind), refused(sentence), "{behind}");
            }
        }
    }
    let longer = "q1 connect replay: traces=60 actions=2050 longest=41 ";
    let log = text(get(connect, "log"));
    let short = log.replace(
        longer,
        "q1 connect replay: traces=60 actions=2050 longest=34 ",
    );
    assert_eq!(
        rejudged(connect, &short),
        refused(
            "connect-replay: the replay ran 60 traces of 2050 actions, more than 60 traces of its \
             longest, 34 actions, hold"
        )
    );
    let bound = log.replace(
        longer,
        "q1 connect replay: traces=60 actions=2050 longest=35 ",
    );
    assert!(rejudged(connect, &bound).is_ok());

    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let whole = rejudged(simulation, log);
    assert!(whole.is_ok(), "{whole:?}");
    let lengths = "Trace length statistics: max=41, min=41, average=41.00";
    assert_eq!(log.matches(lengths).count(), 1);
    let unread = "simulation: the simulation reported no trace lengths or other witnesses";
    let short = "Trace length statistics: max=41, min=1, average=41.00";
    for ahead in ['\n', '\u{2028}'] {
        let first = log.replace(lengths, &format!("{lengths}{ahead}{short}"));
        assert_eq!(rejudged(simulation, &first), refused(unread), "{ahead:?}");
        let last = log.replace(lengths, &format!("{short}{ahead}{lengths}"));
        assert_eq!(rejudged(simulation, &last), refused(unread), "{ahead:?}");
    }
    let witness = "witnessHello was witnessed in 400 trace(s) out of 400 explored";
    assert_eq!(log.matches(witness).count(), 1);
    let fewer = "witnessHello was witnessed in 400 trace(s) out of 399 explored";
    let sets = "simulation: the witnesses count different trace sets";
    for ahead in ['\n', '\u{2028}'] {
        let first = log.replace(witness, &format!("{fewer}{ahead}{witness}"));
        assert_eq!(rejudged(simulation, &first), refused(sets), "{ahead:?}");
    }
    let again = log.replace(witness, &format!("{witness}\n{witness}"));
    assert_eq!(rejudged(simulation, &again), whole);
    let below = log.replace(
        lengths,
        "Trace length statistics: max=40, min=41, average=41.00",
    );
    assert_eq!(
        rejudged(simulation, &below),
        refused("simulation: the longest trace holds 40 states, fewer than the shortest, 41")
    );
    let more = "witnessHello was witnessed in 401 trace(s) out of 400 explored";
    assert_eq!(
        rejudged(simulation, &log.replace(witness, more)),
        refused("simulation: witnessHello was witnessed in 401 traces of 400 explored")
    );
    let none = "witnessHello was witnessed in 0 trace(s) out of 400 explored";
    assert!(rejudged(simulation, &log.replace(witness, none)).is_ok());
}

#[test]
fn a_line_break_other_than_a_line_feed_inside_a_quoted_string_refuses_a_violation_s_log() {
    let temporal = stray(false);
    let broken = |name: &str, line: &str| {
        Refused::Mismatch(format!(
            "{name}: the violation's log holds the line {}, whose quoted string holds a line break \
             other than a line feed",
            shown(line)
        ))
    };
    let failing = Value::Integer(Integer::from(1u64));
    let session = recorded_session();
    let counted = |states: &str| {
        let log = format!("[violation] Found an issue\n{TEMPORAL}\n{states}");
        let found = verdict(
            &temporal,
            &log,
            &failing,
            Ok(false),
            Ok(None),
            None,
            &session,
        );
        found.map(|facts| facts.get("states").cloned())
    };
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let looped = text(get(row, "log"));
    assert_eq!(looped.matches(BACK_EDGE).count(), 1);
    let edge = BACK_EDGE.trim_end();
    let summary = "9 states generated, 8 distinct states found, 0 states left on queue.";
    for ahead in breaks().filter(|&ahead| ahead != '\n') {
        let second = |value: &str| format!("{FIRST}State 2: <step>\n{value}\n\n");
        let added = format!("/\\ x = \"left{ahead}State 2: right\"");
        let first = format!("State 1: <Initial predicate>\n{added}\n\n{COUNTS}");
        assert_eq!(
            traced(&temporal, &first),
            Err(broken("stray", &added)),
            "{first:?}"
        );
        for value in [
            format!("/\\ x = \"a{ahead}State 3: <step>{ahead}/\\ x = 2\""),
            format!("/\\ x = \"a\\\"{ahead}State 3: <step>{ahead}/\\ x = \\\"2\""),
            format!("/\\ x = \"a{ahead}Back to state 1: <step>{ahead}\""),
        ] {
            let states = format!("{}{COUNTS}", second(&value));
            assert_eq!(
                traced(&temporal, &states),
                Err(broken("stray", &value)),
                "{states:?}"
            );
        }
        let afresh = format!("/\\ y = \"b{ahead}State 3: <step>{ahead}/\\ z = 2\"");
        let open = format!("{}{COUNTS}", second(&format!("/\\ x = \"a\n{afresh}")));
        assert_eq!(
            traced(&temporal, &open),
            Err(broken("stray", &afresh)),
            "{open:?}"
        );
        let counts = format!("/\\ x = \"a{ahead}{summary}{ahead}\"");
        let below = format!("{COUNTS}{}", second(&counts));
        assert_eq!(counted(&below), Err(broken("stray", &counts)), "{below:?}");
        let noted = format!("/\\ note = \"x{ahead}{edge}{ahead}y\"");
        for edges in [format!("{noted}\n"), format!("{noted}\n{BACK_EDGE}")] {
            assert_eq!(
                rejudged(row, &looped.replace(BACK_EDGE, &edges)).map(|_| ()),
                Err(broken("broken-progress", &noted)),
                "{edges:?}"
            );
        }
        for value in [
            format!("/\\ x = \"a\"{ahead}/\\ y = 1"),
            format!("/\\ x = \"a\\\\\"{ahead}/\\ y = 1"),
        ] {
            let states = format!("{}{COUNTS}", second(&value));
            assert_eq!(traced(&temporal, &states), length(2), "{states:?}");
        }
    }
}

#[test]
fn a_report_a_result_and_a_witness_line_are_found_by_their_openers_and_read_whole() {
    let refused = |sentence: &str| Err(Refused::Mismatch(sentence.to_owned()));
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let disagreed = "tenure-replay: core replay failed or reported no agreement";
    let diverged = "connect-replay: the Connect replay diverged, failed or reported no agreement";
    let unread = "simulation: the simulation reported no trace lengths or other witnesses";
    let lines: [(&Value, &[&str], &str); 3] = [
        (
            core,
            &[
                "core replay: traces=22 actions=226 agreement=none",
                "core replay: traces=22 actions=226 agreement=all and more",
                "core replay: traces=22 actions=226",
                "core replay:",
            ],
            disagreed,
        ),
        (
            connect,
            &[
                "q1 connect replay: traces=60 actions=61 longest=1 per_action=init:61 agreement=none",
                "q1 connect replay: traces=60 actions=61 longest=1 per_action=init:61 agreement=all and more",
                "q1 connect replay: traces=60 actions=61 longest=1",
                "q1 connect replay:",
            ],
            diverged,
        ),
        (
            simulation,
            &[
                "Trace length statistics: max=41, min=none, average=41.00",
                "Trace length statistics: max=41, min=41",
                "Trace length statistics:",
                "witnessHello was witnessed in unknown trace(s) out of 399 explored",
                "witnessHello was witnessed in 400 trace(s) out of",
                "witnessHello was witnessed in",
            ],
            unread,
        ),
    ];
    for (row, damaged, sentence) in lines {
        let log = text(get(row, "log"));
        let whole = rejudged(row, log);
        assert!(whole.is_ok(), "{whole:?}");
        for second in damaged {
            for ahead in ['\n', '\u{2028}'] {
                let before = format!("{second}{ahead}{log}");
                assert_eq!(rejudged(row, &before), refused(sentence), "{before}");
                let behind = format!("{log}note{ahead}{second}\n");
                assert_eq!(rejudged(row, &behind), refused(sentence), "{behind}");
            }
            let named = format!("{log}note: {second}\n");
            assert_eq!(rejudged(row, &named), whole, "{named}");
        }
    }
    for (row, sentence) in [(core, disagreed), (connect, diverged)] {
        let log = text(get(row, "log"));
        let whole = rejudged(row, log);
        let results: Vec<_> = log
            .lines()
            .filter(|line| line.starts_with("test result:"))
            .collect();
        let [result] = results[..] else {
            panic!("one result line: {results:?}")
        };
        for failed in [
            "test result: ok. 1 passed; 1 failed;",
            "test result: ok. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s",
            "test result: ok. 1 passed; 0 failed; 1 failed",
            "test result: ok. 1 passed; and more",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s and more",
        ] {
            assert_eq!(
                rejudged(row, &log.replace(result, failed)),
                refused(sentence),
                "{failed}"
            );
        }
        for passed in [
            "test result: ok. 1 passed;",
            "test result: ok. 1 passed; 0 failed; 0 ignored",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s",
        ] {
            assert_eq!(
                rejudged(row, &log.replace(result, passed)),
                whole,
                "{passed}"
            );
        }
        let noted = format!("{log}note: previous test result: unavailable\n");
        assert_eq!(rejudged(row, &noted), whole);
    }
}

#[test]
fn a_witness_line_with_more_hits_than_traces_explored_is_refused_ahead_of_a_later_line_too() {
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let witness = "witnessHello was witnessed in 400 trace(s) out of 400 explored";
    assert_eq!(log.matches(witness).count(), 1);
    let more = "witnessHello was witnessed in 401 trace(s) out of 400 explored";
    let over = Err(Refused::Mismatch(
        "simulation: witnessHello was witnessed in 401 traces of 400 explored".into(),
    ));
    for ahead in ['\n', '\u{2028}'] {
        let first = log.replace(witness, &format!("{more}{ahead}{witness}"));
        assert_eq!(rejudged(simulation, &first), over, "{ahead:?}");
        let last = log.replace(witness, &format!("{witness}{ahead}{more}"));
        assert_eq!(rejudged(simulation, &last), over, "{ahead:?}");
    }
    let hits = |log: &str| {
        let facts = rejudged(simulation, log).expect("a credited simulation");
        match facts.get("witnessed") {
            Some(Value::Object(seen)) => seen.get("witnessHello").cloned(),
            other => panic!("the witnessed counts: {other:?}"),
        }
    };
    let count = |hits: u64| Some(Value::Integer(Integer::from(hits)));
    let fewer = "witnessHello was witnessed in 399 trace(s) out of 400 explored";
    let first = log.replace(witness, &format!("{fewer}\n{witness}"));
    assert_eq!(hits(&first), count(400));
    let last = log.replace(witness, &format!("{witness}\n{fewer}"));
    assert_eq!(hits(&last), count(399));
}

#[test]
fn a_lasso_s_event_is_the_session_s_own_variable_and_each_mark_is_a_whole_field() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let lasso = |log: &str| rejudged(row, log).map(|facts| facts.get("lasso").cloned());
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let looped = Ok(Some(Value::Array(looped.into())));
    let unshown = Err(Refused::Mismatch(
        "no peer's lasso shows the displaced pending handshake (['c1']), a repeated CONFIRM \
         (['c1']) and its mismatch under the foreign pending handshake ([])"
            .into(),
    ));
    let mismatched = "State 3: <deliverToOwner>\n/\\ q1case_session_last = [";
    assert_eq!(log.matches(mismatched).count(), 1);
    for name in [
        "q1case_xsession_last",
        "xq1case_session_last",
        "other_session_last",
        "q1case_q1case_session_last",
        "xsession_last",
    ] {
        let renamed = mismatched.replace("q1case_session_last", name);
        assert_eq!(lasso(&log.replace(mismatched, &renamed)), unshown, "{name}");
    }
    assert_eq!(
        lasso(&log.replace("q1case_session_last", "session_last")),
        looped
    );
    let foreign = "pendingForeign |-> TRUE ]\n";
    let previous = mismatched.replace("q1case_session_last", "q1case_previous_session_last");
    let own = format!("{foreign}/\\ q1case_session_last = [ pendingForeign |-> FALSE ]\n");
    assert_eq!(
        lasso(&log.replace(mismatched, &previous).replace(foreign, &own)),
        unshown
    );
    let frame = "frame |-> [ Some |-> [ kind |-> \"confirm\" ] ], verdict";
    assert_eq!(log.matches(frame).count(), 1);
    for other in [
        "frame |-> [ Some |-> [ kind |-> \"data\" ] ], note |-> [ kind |-> \"confirm\" ], verdict",
        "frame |-> [ Some |-> [ kind |-> \"data\", seen |-> [ kind |-> \"confirm\" ] ] ], verdict",
        "note |-> [ frame |-> [ Some |-> [ kind |-> \"confirm\" ] ] ], verdict",
        "frame |-> [ Some |-> [ kind |-> \"confirm\" \\o \"ed\" ] ], verdict",
    ] {
        assert_eq!(lasso(&log.replace(frame, other)), unshown, "{other}");
    }
    for own in [
        "kind |-> \"confirm\", verdict",
        "frame |->\n      [ Some |->\n            [ epoch |-> 1,\n              client |-> [boot |-> 1, \
         key |-> 0],\n              kind |-> \"confirm\",\n              seq |-> 1 ] ], verdict",
    ] {
        assert_eq!(lasso(&log.replace(frame, own)), looped, "{own}");
    }
    let verdict = "verdict |-> \"mismatch\",";
    let peer = "act |-> \"deliverToOwner\", peer |-> \"c1\",\n  frame";
    for (held, longer) in [
        (foreign, "pendingForeign |-> TRUE = FALSE ]\n"),
        (foreign, "pendingForeign |-> TRUE \\/ FALSE ]\n"),
        (verdict, "verdict |-> \"mismatch\" \\o \"ed\","),
        (
            peer,
            "act |-> \"deliverToOwner\", peer |-> \"c1\" \\o \"9\",\n  frame",
        ),
        (
            peer,
            "act |-> \"deliverToOwner\", peer |-> \"c1\"wrong,\n  frame",
        ),
    ] {
        assert_eq!(log.matches(held).count(), 1, "{held}");
        assert_eq!(lasso(&log.replace(held, longer)), unshown, "{longer}");
    }
    let wrapped = "pendingForeign |-> TRUE\n  ]\n";
    assert_eq!(lasso(&log.replace(foreign, wrapped)), looped);
    for other in [
        "frame |-> [ Some |-> [ kind |-> \"confirm\" ] = FALSE ], verdict",
        "frame |-> [ Some |-> [ kind |-> \"confirm\" ] = [ kind |-> \"data\" ] ], verdict",
        "frame |-> [ Some |-> [ kind |-> \"confirm\" ] ] = FALSE, verdict",
        "frame |-> [ Some |-> [ kind |-> \"confirm\" ], verdict",
    ] {
        assert_eq!(lasso(&log.replace(frame, other)), unshown, "{other}");
    }
    for longer in [
        "pendingForeign |-> TRUE ] = FALSE\n",
        "pendingForeign |-> TRUE ] @@ [ pendingForeign |-> FALSE ]\n",
    ] {
        assert_eq!(lasso(&log.replace(foreign, longer)), unshown, "{longer}");
    }
    for other in [
        "kind |-> \"confirm\", frame |-> [ Some |-> [ kind |-> \"data\" ] ], verdict",
        "frame |-> [ Some |-> [ kind |-> \"data\" ] ], kind |-> \"confirm\", verdict",
        "kind |-> \"confirm\", frame |-> [None |-> [tag |-> \"UNIT\"]], verdict",
        "kind |-> \"confirm\", frame |-> FALSE, verdict",
    ] {
        assert_eq!(lasso(&log.replace(frame, other)), unshown, "{other}");
    }
    let both = "kind |-> \"data\", frame |-> [ Some |-> [ kind |-> \"confirm\" ] ], verdict";
    assert_eq!(lasso(&log.replace(frame, both)), looped);
}

#[test]
fn a_back_edge_and_a_state_header_hold_one_label() {
    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let lasso = |log: &str| rejudged(row, log).map(|facts| facts.get("lasso").cloned());
    let looped = [2u64, 3].map(|state| Value::Integer(Integer::from(state)));
    let looped = Ok(Some(Value::Array(looped.into())));
    let glued = "Back to state 2: <retry>Back to state 99: <retry>";
    for edge in [
        "Back to state 2: <retry> <again>",
        "Back to state 2: <retry>State 3: <deliverToOwner>",
        "Back to state 2: <retry>>",
        glued,
    ] {
        assert_eq!(
            lasso(&log.replace(BACK_EDGE, &format!("{edge}\n"))),
            Err(Refused::Mismatch(format!(
                "broken-progress: the violation's trace holds the back edge {}, not one of the \
                 form 'Back to state <state>'",
                shown(edge)
            ))),
            "{edge}"
        );
    }
    for edge in [
        "Back to state 2: <retry(\"c2\",FALSE) line 1362, col 3 to line 1391, col 9 of module q1case>",
        "Back to state 2: <stale(<<1, 2, 3>>) line 1, col 1 to line 1, col 2 of module M>",
        "Back to state 2: <note(\"a>b\") line 1, col 1 to line 1, col 2 of module M>",
        "Back to state 2: <Exclude([l |-> 1, g |-> 1]) line 160, col 5 to line 167, col 60 of module Recovery>",
        "Back to state 2: <note((a :> 1 @@ b :> <<2, <<3>>>>)) line 1, col 1 to line 1, col 2 of module M>",
        "Back to state 2: <Pick([1..12 -> 0..1]) line 4, col 12 to line 4, col 19 of module M>",
        "Back to state 2: <not\u{e9}(\"\u{2192}\") line 1, col 1 to line 1, col 2 of module M>",
    ] {
        assert_eq!(
            lasso(&log.replace(BACK_EDGE, &format!("{edge}\n"))),
            looped,
            "{edge}"
        );
    }
    let temporal = stray(false);
    let closed = format!("{FIRST}State 2: <step>\n/\\ x = 1\n{glued}\n{COUNTS}");
    assert_eq!(
        traced(&temporal, &closed),
        Err(Refused::Mismatch(format!(
            "stray: the violation's trace holds the back edge {}, not one of the form 'Back to \
             state <state>'",
            shown(glued)
        )))
    );
    for label in [
        "<step>Back to state 1: <retry>",
        "<a>State 3: <b>",
        "<a>b>",
        "<a <b> c>",
    ] {
        let states = format!("{FIRST}State 2: {label}\n/\\ x = 1\n\n{COUNTS}");
        assert_eq!(
            traced(&temporal, &states),
            Err(Refused::Mismatch(format!(
                "stray: the trace's state 2 is headed {}, not by one action label",
                shown(label)
            ))),
            "{label}"
        );
    }
    for label in [
        "<stale(<<1, 2, 3>>) line 1, col 1 to line 1, col 2 of module M>",
        "<note(\"a>b\") line 1, col 1 to line 1, col 2 of module M>",
        "<Exclude([l |-> 1, g |-> 1]) line 160, col 5 to line 167, col 60 of module Recovery>",
        "<note((a :> 1 @@ b :> <<2, <<3>>>>)) line 1, col 1 to line 1, col 2 of module M>",
        "<Pick([1..12 -> 0..1]) line 4, col 12 to line 4, col 19 of module M>",
    ] {
        let states = format!("{FIRST}State 2: {label}\n/\\ x = 1\n\n{COUNTS}");
        assert_eq!(traced(&temporal, &states), length(2), "{label}");
        let alone = format!("{FIRST}State 2: {label}\n\n{COUNTS}");
        assert_eq!(traced(&temporal, &alone), empty(2), "{label}");
    }
    for label in ["<step>Back to state 99.", "<step> x = 1", "<step"] {
        let states = format!("{FIRST}State 2: {label}\n{COUNTS}");
        assert_eq!(
            traced(&temporal, &states),
            Err(Refused::Mismatch(format!(
                "stray: the trace's state 2 is headed {}, not by one action label",
                shown(label)
            ))),
            "{label}"
        );
    }
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    for marker in ["Stuttering foo", "Stuttering.", "Stuttering /\\ x = 2"] {
        let states = format!("{FIRST}{second}State 3: {marker}\n{COUNTS}");
        assert_eq!(
            traced(&temporal, &states),
            Err(Refused::Mismatch(format!(
                "stray: the trace's state 3 is headed {}, not by the stuttering marker alone",
                shown(marker)
            ))),
            "{marker}"
        );
    }
    let named = format!("{FIRST}{second}State 3: Stuttering_x = 2\n{COUNTS}");
    assert_eq!(traced(&temporal, &named), length(3));
}

#[test]
fn a_format_or_control_character_ahead_of_a_back_edge_leaves_it_a_damaged_back_edge() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let alone = "\u{200b}Back to state 99";
    for invariant in [false, true] {
        let states = format!("{FIRST}State 2: <step>\n{alone}\n{COUNTS}");
        assert_eq!(
            traced(&stray(invariant), &states),
            Err(Refused::Mismatch(format!(
                "stray: the violation's trace holds the back edge {}, not one of the form 'Back \
                 to state <state>'",
                shown(alone)
            ))),
            "{invariant}"
        );
    }
    for ahead in [
        '\u{ad}', '\u{200b}', '\u{2060}', '\u{feff}', '\u{0}', '\u{7f}',
    ] {
        for edge in [
            format!("{ahead}Back to state 1: <step>"),
            format!(" {ahead} Back to state 1"),
            format!("{ahead}Back to state x"),
        ] {
            for invariant in [false, true] {
                let states = format!("{FIRST}{second}{edge}\n{COUNTS}");
                assert_eq!(
                    traced(&stray(invariant), &states),
                    Err(Refused::Mismatch(format!(
                        "stray: the violation's trace holds the back edge {}, not one of the form \
                         'Back to state <state>'",
                        shown(&edge)
                    ))),
                    "{edge:?} {invariant}"
                );
            }
        }
    }
}

#[test]
fn a_progress_line_hides_no_text_below_the_stuttering_marker() {
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let marker = "State 3: Stuttering\n";
    let progress = "Progress(15) at 2026-12-23 01:40:20: 1,034,308 states generated (985,400 \
                    s/min), 227,391 distinct states found (211,566 ds/min), 75,129 states left on \
                    queue.\n";
    let temporal = stray(false);
    let hidden = Err(Refused::Mismatch(
        "stray: the trace's stuttering marker of state 3 holds text below it".into(),
    ));
    for below in ["/\\ x = 2\n", "note\n", "\n/\\ x = 2\n"] {
        for reports in [
            progress.to_owned(),
            progress.repeat(2),
            "Progress(3) at 2026-01-01 00:00:00\n".to_owned(),
        ] {
            let states = format!("{FIRST}{second}{marker}{reports}{below}{COUNTS}");
            assert_eq!(traced(&temporal, &states), hidden, "{states}");
        }
    }
    for reports in [progress.to_owned(), format!("\n{progress}\n{progress}\n")] {
        let states = format!("{FIRST}{second}{marker}{reports}{COUNTS}");
        assert_eq!(traced(&temporal, &states), length(2), "{states}");
    }
}

#[test]
fn the_average_is_read_whole_and_a_replay_s_longest_trace_and_action_counts_stay_within_its_actions()
 {
    let refused = |sentence: &str| Err(Refused::Mismatch(sentence.to_owned()));
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let whole = rejudged(simulation, log);
    assert!(whole.is_ok(), "{whole:?}");
    let lengths = "Trace length statistics: max=41, min=41, average=41.00\n";
    assert_eq!(log.matches(lengths).count(), 1);
    let unread = "simulation: the simulation reported no trace lengths or other witnesses";
    for tail in ["x", " or so", ", median=41", "e9", " "] {
        let longer = format!("{}{tail}\n", lengths.trim_end());
        assert_eq!(
            rejudged(simulation, &log.replace(lengths, &longer)),
            refused(unread),
            "{tail:?}"
        );
    }
    let power = "Trace length statistics: max=41, min=41, average=41e2\n";
    assert_eq!(
        rejudged(simulation, &log.replace(lengths, power)),
        refused(unread)
    );
    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let log = text(get(connect, "log"));
    let whole = rejudged(connect, log);
    assert!(whole.is_ok(), "{whole:?}");
    let longest = "actions=2050 longest=41 ";
    let init = "per_action=init:3,";
    for held in [longest, init] {
        assert_eq!(log.matches(held).count(), 1, "{held}");
    }
    assert_eq!(
        rejudged(connect, &log.replace(longest, "actions=2050 longest=2051 ")),
        refused(
            "connect-replay: the replay's longest trace holds 2051 actions, more than the \
             replay's 2050 actions"
        )
    );
    assert!(rejudged(connect, &log.replace(longest, "actions=2050 longest=2050 ")).is_ok());
    assert_eq!(
        rejudged(connect, &log.replace(init, "per_action=init:2051,")),
        refused(
            "connect-replay: the replay ran the action 'init' 2051 times, more than its 2050 \
             actions"
        )
    );
    assert!(rejudged(connect, &log.replace(init, "per_action=init:2050,")).is_ok());
}

#[test]
fn a_replay_s_action_that_the_session_model_does_not_list_is_refused() {
    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let log = text(get(connect, "log"));
    let whole = rejudged(connect, log);
    assert!(whole.is_ok(), "{whole:?}");
    let last = "stabilize:3 agreement=all";
    let first = "per_action=init:3,";
    for held in [last, first] {
        assert_eq!(log.matches(held).count(), 1, "{held}");
    }
    let unlisted = |name: &str| {
        Err(Refused::Mismatch(format!(
            "connect-replay: the replay counts the action {}, which the session model does not list",
            shown(name)
        )))
    };
    for (name, counted) in [
        ("unlisted", "stabilize:3,unlisted:1 agreement=all"),
        ("", "stabilize:3,:1 agreement=all"),
        ("Init", "stabilize:3,Init:1 agreement=all"),
        ("unlisted", "stabilize:3,unlisted:0 agreement=all"),
    ] {
        assert_eq!(
            rejudged(connect, &log.replace(last, counted)),
            unlisted(name),
            "{counted}"
        );
    }
    let ahead = log
        .replace(first, "per_action=init:3,early:1,")
        .replace(last, "stabilize:3,late:1 agreement=all");
    assert_eq!(rejudged(connect, &ahead), unlisted("early"));
}

#[test]
fn a_witness_line_is_read_to_its_end_and_opens_behind_any_word() {
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let whole = rejudged(simulation, log);
    assert!(whole.is_ok(), "{whole:?}");
    let witness = "witnessHello was witnessed in 400 trace(s) out of 400 explored (100.00%)\n";
    assert_eq!(log.matches(witness).count(), 1);
    let unread = Err(Refused::Mismatch(
        "simulation: the simulation reported no trace lengths or other witnesses".into(),
    ));
    let line = witness.trim_end();
    let counts = "witnessHello was witnessed in 400 trace(s) out of 400 explored";
    for longer in [
        format!("{counts} but not really\n"),
        format!("{line} witnessHello was witnessed in 0 trace(s) out of 400 explored (0.00%)\n"),
        format!("{line} and more\n"),
        format!("{counts} (100.00%\n"),
        format!("{counts} (many)\n"),
        format!("{counts}.\n"),
    ] {
        assert_eq!(
            rejudged(simulation, &log.replace(witness, &longer)),
            unread,
            "{longer}"
        );
    }
    for kept in [format!("{counts}\n"), format!("{counts} (7.25%)\n")] {
        assert_eq!(
            rejudged(simulation, &log.replace(witness, &kept)),
            whole,
            "{kept}"
        );
    }
    for name in ["\"witnessHello\"", "witness-Hello", "witnessHello:"] {
        let ahead = format!("{name} was witnessed in 401 trace(s) out of 400 explored\n{witness}");
        assert_eq!(
            rejudged(simulation, &log.replace(witness, &ahead)),
            unread,
            "{name}"
        );
    }
}

#[test]
fn a_state_header_behind_a_format_or_control_character_is_a_stray_header() {
    let temporal = stray(false);
    for ahead in ['\u{200b}', '\u{ad}', '\u{feff}', '\u{0}', '\u{7f}'] {
        for header in [
            format!("{ahead}State 3: <again>"),
            format!(" {ahead} State 3: <again>"),
        ] {
            let stray = header.trim_end_matches("<again>");
            let states = format!("{FIRST}State 2: <step>\n{header}\n{COUNTS}");
            assert_eq!(
                traced(&temporal, &states),
                Err(Refused::Mismatch(format!(
                    "stray: the violation's trace holds the state header {}, not one of the form \
                     'State <label>: '",
                    shown(stray)
                ))),
                "{header:?}"
            );
        }
    }
}

#[test]
fn a_quoted_string_with_the_summary_s_words_in_a_wrapped_value_is_no_summary() {
    let temporal = stray(false);
    let wrapped = "State 2: <step>\n/\\ x = << \"a\",\n\"no states generated\" >>\n\n";
    let third = "State 3: <step>\n/\\ x = 2\n\n";
    let between = format!("{FIRST}{wrapped}{third}{COUNTS}");
    assert_eq!(traced(&temporal, &between), length(3));
    let below = format!("{COUNTS}{FIRST}{wrapped}");
    assert_eq!(traced(&temporal, &below), length(2));
    let second = "State 2: <step>\n/\\ x = 1\n\n";
    let first = "State 1: <Initial predicate>\n/\\ x = << \"a\",\n  \"no states generated\" >>\n\n";
    let indented = format!("{first}{second}{COUNTS}");
    assert_eq!(traced(&stray(true), &indented), length(2));
    let unquoted = "no states generated >>";
    let damaged = format!("{COUNTS}{FIRST}State 2: <step>\n/\\ x = 1\n{unquoted}\n");
    assert_eq!(
        traced(&temporal, &damaged),
        Err(Refused::Mismatch(format!(
            "stray: the log's last state-count summary is {}, not one of the form '<count> states \
             generated, <count> distinct states found, <count> states left on queue'",
            shown(unquoted)
        )))
    );
    for count in ["9\"", "9\"9", "x\"\"", "\"9\"", "\"9\"x"] {
        let last =
            format!("{count} states generated, 8 distinct states found, 1 states left on queue.");
        assert_eq!(
            searched(&format!("{COMPLETED}{WHOLE}\n{DEEP}\n{last}\n")).map(|_| ()),
            Err(damaged_summary(&last)),
            "{count}"
        );
    }
    let value = "\"9 states generated, x distinct states found, 0 states left on queue.\"";
    let kept = searched(&format!("{COMPLETED}{WHOLE}\n{DEEP}\n{value}\n"));
    assert_eq!(kept, searched(&format!("{COMPLETED}{WHOLE}\n{DEEP}\n")));
    assert!(kept.is_ok(), "{kept:?}");
}

#[test]
fn tlc_s_warning_below_the_stuttering_marker_is_report_output() {
    let temporal = stray(false);
    let trace = "\nError: The following behavior constitutes a counter-example:\n\nState 1: <Initial \
                 predicate>\nx = 0\n\nState 2: <q_step line 5, col 11 to line 5, col 29 of module \
                 Stutter>\nx = 1\n\nState 3: Stuttering\n";
    let warning = "Warning: The stuttering counterexample above may be caused by the absence of a \
                   behavior specification (SPECIFICATION). Only INIT and NEXT have been provided, so \
                   TLC permits infinite stuttering. To rule out such counterexamples, use \
                   SPECIFICATION Spec, with Spec asserting a suitable fairness constraint (compare \
                   Chapter 8, page 87ff of Specifying Systems at \
                   https://lamport.azurewebsites.net/tla/book.html).\n";
    let end = "Finished checking temporal properties in 00s at 2026-12-23 03:48:16\n2 states \
               generated, 2 distinct states found, 0 states left on queue.\nThe depth of the \
               complete state graph search is 2.\nFinished in 00s at (2026-12-23 03:48:16)\nTrace \
               exploration spec path: ./Stutter_TTrace_1797997695.tla\n";
    assert_eq!(warning.len(), 408);
    let written = format!("{trace}{warning}{end}");
    assert_eq!(traced(&temporal, &written), length(2));
    let hidden = Err(Refused::Mismatch(
        "stray: the trace's stuttering marker of state 3 holds text below it".into(),
    ));
    let below = format!("{trace}{warning}/\\ x = 2\n{end}");
    assert_eq!(traced(&temporal, &below), hidden);
    let other = "Warning: The counterexample above may be caused by the absence of a state.\n";
    assert_eq!(traced(&temporal, &format!("{trace}{other}{end}")), hidden);
    let indented = format!("{trace} {warning}{end}");
    assert_eq!(traced(&temporal, &indented), hidden);
    let sentence = "Warning: The stuttering counterexample above may be caused by the absence of a \
                    behavior specification (SPECIFICATION).";
    assert!(warning.starts_with(sentence));
    let whole = warning.trim_end();
    for longer in [
        format!("{sentence} /\\ x = 2\n"),
        format!("{sentence}\n"),
        format!("{whole} /\\ x = 2\n"),
        format!("{whole}.\n"),
        format!("{}\n", &whole[..whole.len() - 1]),
    ] {
        let states = format!("{trace}{longer}{end}");
        assert_eq!(traced(&temporal, &states), hidden, "{longer}");
    }
    let hint = "(Use the -nowarning option to disable this warning.)\n";
    let first = format!("{trace}{warning}{hint}{end}");
    assert_eq!(traced(&temporal, &first), length(2));
    for under in [
        hint.to_owned(),
        format!("{warning}{hint}{hint}"),
        format!("{warning}\n{hint}"),
        format!("{hint}{warning}"),
        format!("{warning}{} /\\ x = 2\n", hint.trim_end()),
        format!("{warning}{hint}/\\ x = 2\n"),
    ] {
        let states = format!("{trace}{under}{end}");
        assert_eq!(traced(&temporal, &states), hidden, "{under}");
    }
}

const ONE_THREAD: &str = "    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.05s\n     \
                          Running unittests src/lib.rs \
                          (target/debug/deps/kestrike-05fa69ea44a95a61)\n\nrunning 1 test\ntest \
                          failover::tenure_replay_tests::generated_tenure_traces_replay ... core \
                          replay: traces=22 actions=226 agreement=all\nok\n\ntest result: ok. 1 \
                          passed; 0 failed; 0 ignored; 0 measured; 5464 filtered out; finished in \
                          15.77s\n\n";

#[test]
fn a_report_behind_libtest_s_start_of_its_test_is_the_replay_s_one_report() {
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let recorded = rejudged(core, text(get(core, "log")));
    assert!(recorded.is_ok(), "{recorded:?}");
    assert_eq!(rejudged(core, ONE_THREAD), recorded);
    let unread = Err(Refused::Mismatch(
        "tenure-replay: core replay failed or reported no agreement".into(),
    ));
    let started = "test failover::tenure_replay_tests::generated_tenure_traces_replay ... ";
    let report = "core replay: traces=22 actions=226 agreement=all\n";
    assert_eq!(ONE_THREAD.matches(&format!("{started}{report}")).count(), 1);
    for other in [
        "note ... ",
        "test  failover::replay ... ",
        "test failover::replay ...",
        "test failover replay ... ",
        "tested failover::replay ... ",
        " test failover::replay ... ",
        "test failover::replay ... test failover::replay ... ",
    ] {
        let renamed = ONE_THREAD.replace(started, other);
        assert_eq!(rejudged(core, &renamed), unread, "{other:?}");
    }
    for second in [report.to_owned(), format!("{started}{report}")] {
        let before = format!("{second}{ONE_THREAD}");
        assert_eq!(rejudged(core, &before), unread, "{before}");
        let behind = format!("{ONE_THREAD}{second}");
        assert_eq!(rejudged(core, &behind), unread, "{behind}");
    }
    for damaged in ["agreement=none\n", "agreement=all and more\n", "\n"] {
        let cut = ONE_THREAD.replace("agreement=all\n", damaged);
        assert_eq!(rejudged(core, &cut), unread, "{damaged:?}");
    }
    let result = "test result: ok. 1 passed;";
    let glued = ONE_THREAD.replace(&format!("\n{result}"), &format!("\n{started}{result}"));
    assert_eq!(glued.matches(&format!("{started}{result}")).count(), 1);
    assert_eq!(rejudged(core, &glued), unread);

    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let log = text(get(connect, "log"));
    let opener = "q1 connect replay: ";
    assert_eq!(log.matches(opener).count(), 1);
    let started = "test net::q1_replay_tests::connect_replays_generated_q1_traces ... ";
    let moved = log.replace(opener, &format!("{started}{opener}"));
    assert_eq!(rejudged(connect, &moved), rejudged(connect, log));
}

const MANY_THREADS: &str = "    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.06s\n     \
                            Running unittests src/lib.rs \
                            (target/debug/deps/kestrike-05fa69ea44a95a61)\n\nrunning 1 test\ncore \
                            replay: traces=22 actions=226 agreement=all\ntest \
                            failover::tenure_replay_tests::generated_tenure_traces_replay ... \
                            ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5464 \
                            filtered out; finished in 15.80s\n\n";

const RECORDED_TENURE: Family = Family {
    binds_traces: Traces::Bound(|_| {
        let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
        let (_, steps, _) = dispatched(core);
        let traces = steps?.into_iter().flatten().enumerate().map(|(at, steps)| {
            let mut metadata = Object::new();
            metadata.insert("steps", Value::Integer(steps));
            Trace::new(format!("trace-{at}"), "tenure.qnt", metadata)
        });
        Declaration::new("traces", "meta", traces.collect::<Result<_, _>>()?)
    }),
    ..crate::quint_check::tenure::FAMILY
};
const RECORDED_REPLAYS: Dispatch = Dispatch(&[("tenure", &RECORDED_TENURE)]);

#[test]
fn a_replay_s_credit_holds_each_line_of_libtest_to_the_case_s_test() {
    let session = recorded_session();
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let judged = |row: &Value, log: &str| {
        let tenure = case(row).fields().family == "tenure";
        let dispatch = if tenure { &RECORDED_REPLAYS } else { &DISPATCH };
        judge(dispatch, &case(row), log, get(row, "status"), &session)
    };
    let foreign = |name: &str, other: &str, own: &str| {
        Err(Refused::Mismatch(format!(
            "{name}: the log holds the line of the test {other}, and the case's test is {own}"
        )))
    };
    let recorded = rejudged(core, text(get(core, "log")));
    assert!(recorded.is_ok(), "{recorded:?}");
    for written in [text(get(core, "log")), ONE_THREAD, MANY_THREADS] {
        assert_eq!(judged(core, written), recorded, "{written}");
    }
    let own = "failover::tenure_replay_tests::generated_tenure_traces_replay";
    let long = format!("{own}{}", "_".repeat(200));
    let cut = format!(
        "'{}' and {} more characters",
        &long[..200],
        long.len() - 200
    );
    for (other, shown) in [
        (
            "failover::reconcile_tests::creation_replay::generated_creation_traces_replay",
            "'failover::reconcile_tests::creation_replay::generated_creation_traces_replay'",
        ),
        (
            "failover::tenure_replay_tests::generated_tenure_traces_replay_twice",
            "'failover::tenure_replay_tests::generated_tenure_traces_replay_twice'",
        ),
        (
            "tenure_replay_tests::generated_tenure_traces_replay",
            "'tenure_replay_tests::generated_tenure_traces_replay'",
        ),
        (long.as_str(), cut.as_str()),
    ] {
        let refused = foreign("tenure-replay", shown, own);
        for written in [ONE_THREAD, MANY_THREADS] {
            assert_eq!(written.matches(own).count(), 1);
            let renamed = written.replace(own, other);
            assert_eq!(judged(core, &renamed), refused, "{renamed}");
            let beside = format!("{written}test {other} ... ok\n");
            assert_eq!(judged(core, &beside), refused, "{beside}");
        }
    }

    let log = text(get(connect, "log"));
    let recorded = rejudged(connect, log);
    assert!(recorded.is_ok(), "{recorded:?}");
    assert_eq!(judged(connect, log), recorded);
    let own = "net::q1_replay_tests::connect_replays_generated_q1_traces";
    let named = format!("{log}\ntest {own} ... ok\n");
    assert_eq!(judged(connect, &named), recorded);
    let other = "net::q1_replay_tests::committed_q1_traces_replay";
    let renamed = format!("{log}\ntest {other} ... ok\n");
    let shown = format!("'{other}'");
    assert_eq!(
        judged(connect, &renamed),
        foreign("connect-replay", &shown, own)
    );
}

#[test]
fn a_simulation_s_trace_lengths_stay_within_the_command_s_steps_and_around_their_average() {
    let refused = |sentence: &str| Err(Refused::Mismatch(sentence.to_owned()));
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let whole = rejudged(simulation, log);
    assert!(whole.is_ok(), "{whole:?}");
    let lengths = "Trace length statistics: max=41, min=41, average=41.00";
    assert_eq!(log.matches(lengths).count(), 1);
    let with = |max: &str, average: &str| {
        let line = format!("Trace length statistics: max={max}, min=41, average={average}");
        rejudged(simulation, &log.replace(lengths, &line))
    };
    assert_eq!(STEPS, "40");
    for (longest, average) in [("42", "41.00"), ("42", "41.50"), ("4100", "41.00")] {
        assert_eq!(
            with(longest, average),
            refused(&format!(
                "simulation: the longest trace holds {longest} states, more than the 41 states of \
                 40 steps"
            )),
            "{longest} {average}"
        );
    }
    for (average, shown) in [
        ("41.01", "41.01"),
        ("40.99", "40.99"),
        ("0.00", "0.0"),
        ("4100", "4100.0"),
        ("41.00000000000001", "41.00000000000001"),
    ] {
        assert_eq!(
            with("41", average),
            refused(&format!(
                "simulation: the average trace holds {shown} states, outside its shortest, 41, \
                 and its longest, 41"
            )),
            "{average}"
        );
    }
    let length = |facts: Result<Object, Refused>| {
        let facts = facts.unwrap_or_else(|refused| panic!("{refused:?}"));
        object(facts.get("lengths").unwrap())
            .get("average")
            .cloned()
    };
    for average in ["41", "41.", "41.0", "41.000"] {
        assert_eq!(
            length(with("41", average)),
            Some(Value::Float(41.0)),
            "{average}"
        );
    }
    let digits = format!("1{}", "0".repeat(309));
    assert_eq!(
        length(with("41", &digits)),
        Some(Value::Float(f64::INFINITY))
    );
}

#[test]
fn a_refusal_cuts_each_number_name_and_label_of_the_log_at_200_characters() {
    let digits = "7".repeat(4300);
    let cut = format!("{} and 4100 more digits", &digits[..200]);
    let refused = |sentence: String| {
        assert!(sentence.len() < 1024, "{}", sentence.len());
        Err(Refused::Mismatch(format!("stray: {sentence}")))
    };
    let (invariant, temporal) = (stray(true), stray(false));
    let under = |case: &Case, states: &str| traced(case, &format!("{FIRST}{states}{COUNTS}"));
    assert_eq!(
        under(&invariant, &format!("State {digits}: <step>\n")),
        refused(format!(
            "the trace's state {cut} holds no state under its header"
        ))
    );
    let marker = format!("State {digits}: Stuttering\n");
    assert_eq!(
        under(&invariant, &marker),
        refused(format!(
            "the trace of an invariant's violation holds the stuttering marker of state {cut}"
        ))
    );
    assert_eq!(
        under(&temporal, &marker),
        refused(format!(
            "the trace's stuttering marker is numbered {cut}, not one past the state before it"
        ))
    );
    let behind = format!("State 2: Stuttering\nState {digits}: <step>\n/\\ x = 1\n");
    assert_eq!(
        under(&temporal, &behind),
        refused(format!(
            "the trace's state {cut} follows the stuttering marker of state 2"
        ))
    );
    let ahead = format!("{marker}State 3: <step>\n/\\ x = 1\n");
    assert_eq!(
        under(&temporal, &ahead),
        refused(format!(
            "the trace's state 3 follows the stuttering marker of state {cut}"
        ))
    );
    let second = "State 2: <step>\n/\\ x = 1\n";
    let edge = format!("{second}Back to state {digits}: <step>\n");
    assert_eq!(
        under(&temporal, &edge),
        refused(format!(
            "the violation's trace ends in a back edge to state {cut}, and the trace holds no state \
             {cut}"
        ))
    );
    let third = format!("{second}\nState {digits}: <step>\n/\\ x = 2\n\n");
    assert_eq!(
        under(&invariant, &third),
        refused(format!(
            "the violation's trace holds 3 states labelled ['1', '2', '{}' and 4100 more \
             characters], not states 1 to N in order",
            &digits[..200]
        ))
    );
    let counted = |summary: &str| searched(&format!("{COMPLETED}{summary}\n")).map(|_| None);
    assert_eq!(
        counted(&format!(
            "1 states generated, {digits} distinct states found, 0 states left on queue."
        )),
        refused(format!(
            "TLC reports 1 states generated, below its {cut} distinct states"
        ))
    );
    assert_eq!(
        counted(&format!(
            "{digits} states generated, 7 distinct states found, {digits} states left on queue."
        )),
        refused(format!(
            "the search stopped with {cut} states left on its queue"
        ))
    );
    assert_eq!(
        counted(&format!(
            "{WHOLE}\nThe depth of the complete state graph search is {digits}."
        )),
        refused(format!("the search reached depth {cut}, not 17"))
    );

    let named = |name: &str, sentence: String| {
        assert!(sentence.len() < 1024, "{}", sentence.len());
        format!("{name}: {sentence}")
    };
    let simulation = recorded_row("a_simulation_is_whole", "average=41.00\nWitnesses:");
    let log = text(get(simulation, "log"));
    let lengths = "Trace length statistics: max=41, min=41, average=41.00";
    assert_eq!(log.matches(lengths).count(), 1);
    let with = |max: &str, min: &str, average: &str| {
        let line = format!("Trace length statistics: max={max}, min={min}, average={average}");
        rejudged(simulation, &log.replace(lengths, &line)).map(|_| ())
    };
    assert_eq!(
        with("41", &digits, "41.00"),
        Err(Refused::Mismatch(named(
            "simulation",
            format!("the longest trace holds 41 states, fewer than the shortest, {cut}")
        )))
    );
    assert_eq!(
        with(&digits, "41", "41.00"),
        Err(Refused::Mismatch(named(
            "simulation",
            format!("the longest trace holds {cut} states, more than the 41 states of 40 steps")
        )))
    );
    let dots = "1.".repeat(2500);
    assert_eq!(
        with("41", "41", &dots),
        Err(Refused::Value(named(
            "simulation",
            format!(
                "the average '{}' and 4800 more characters is no float",
                &dots[..200]
            )
        )))
    );
    let total = " out of 400 explored";
    assert!(log.contains(total));
    let explored = log.replace(total, &format!(" out of {digits} explored"));
    assert_eq!(
        rejudged(simulation, &explored).map(|_| ()),
        Err(Refused::Mismatch(named(
            "simulation",
            format!("the simulation explored {cut} traces of 400")
        )))
    );

    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let log = text(get(connect, "log"));
    for held in ["traces=60 ", "per_action=init:3,"] {
        assert_eq!(log.matches(held).count(), 1, "{held}");
    }
    let word = "a".repeat(5000);
    let pair = log.replace("per_action=init:3,", &format!("per_action={word},init:3,"));
    assert_eq!(
        rejudged(connect, &pair).map(|_| ()),
        Err(Refused::Value(named(
            "connect-replay",
            format!(
                "per_action holds '{}' and 4800 more characters in place of an action and its \
                 count",
                &word[..200]
            )
        )))
    );
    let times = log.replace("per_action=init:3,", &format!("per_action=init:{digits},"));
    assert_eq!(
        rejudged(connect, &times).map(|_| ()),
        Err(Refused::Mismatch(named(
            "connect-replay",
            format!("the replay ran the action 'init' {cut} times, more than its 2050 actions")
        )))
    );
    let traces = log.replace("traces=60 ", &format!("traces={digits} "));
    let Err(Refused::Mismatch(ran)) = rejudged(connect, &traces) else {
        panic!("a replay of {digits} traces is credited")
    };
    let opens = format!("connect-replay: the replay ran {cut} traces of 2050 actions reaching {{");
    assert!(ran.starts_with(&opens) && ran.len() < 1024, "{ran}");
    let Err(Refused::Mismatch(ran)) = rejudged(connect, &times.replace("traces=60 ", "traces=61 "))
    else {
        panic!("a replay of 61 traces is credited")
    };
    let opens = format!(
        "connect-replay: the replay ran 61 traces of 2050 actions reaching {{'init': {cut}, \
         'retry': 3, "
    );
    assert!(ran.starts_with(&opens) && ran.len() < 1024, "{ran}");

    let row = recorded_row("a_lasso_is_one_loop", BACK_EDGE);
    let log = text(get(row, "log"));
    let repeated = "peer |-> \"c1\", verdict |-> \"confirm\" ]\n";
    assert_eq!(log.matches(repeated).count(), 1);
    let peer = "c".repeat(300);
    let renamed = log.replace(repeated, &repeated.replace("c1", &peer));
    let Err(Refused::Mismatch(shown)) = rejudged(row, &renamed) else {
        panic!("a lasso of two peers is credited")
    };
    assert_eq!(
        shown,
        format!(
            "no peer's lasso shows the displaced pending handshake (['c1']), a repeated CONFIRM \
             (['{}' and 100 more characters]) and its mismatch under the foreign pending handshake \
             (['c1'])",
            &peer[..200]
        )
    );
}

#[test]
fn libtest_s_notice_of_a_slow_test_is_held_to_the_case_s_test() {
    let session = recorded_session();
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let status = get(core, "status");
    let judged = |log: &str| judge(&RECORDED_REPLAYS, &case(core), log, status, &session);
    let recorded = rejudged(core, text(get(core, "log")));
    assert!(recorded.is_ok(), "{recorded:?}");
    let own = "failover::tenure_replay_tests::generated_tenure_traces_replay";
    let other = "failover::reconcile_tests::loss_replay::generated_loss_traces_replay";
    let report = "core replay: traces=22 actions=226 agreement=all\n";
    let named = format!("test {own} ... ok\n");
    for held in [report, named.as_str()] {
        assert_eq!(MANY_THREADS.matches(held).count(), 1, "{held}");
    }
    let notice = |name: &str| format!("test {name} has been running for over 60 seconds\n");
    let foreign = Err(Refused::Mismatch(format!(
        "tenure-replay: the log holds the line of the test '{other}', and the case's test is {own}"
    )));
    for written in [MANY_THREADS.to_owned(), MANY_THREADS.replace(&named, "")] {
        let slow = written.replace(report, &format!("{}{report}", notice(own)));
        assert_eq!(judged(&slow), recorded, "{slow}");
        let late = written.replace(report, &format!("{report}{}", notice(own)));
        assert_eq!(judged(&late), recorded, "{late}");
        let swapped = written.replace(report, &format!("{}{report}", notice(other)));
        assert_eq!(judged(&swapped), foreign, "{swapped}");
    }
}

const QUIET: &str = "\nrunning 1 test\ncore replay: traces=22 actions=226 agreement=all\n.\ntest \
                     result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5464 filtered out; \
                     finished in 16.39s\n\n";

#[test]
fn a_replay_s_log_that_holds_libtest_s_count_of_its_tests_names_the_case_s_test() {
    let session = recorded_session();
    let core = recorded_row("a_bound_replay_reports_its_counts", "traces=22 actions=226");
    let status = get(core, "status");
    let judged = |log: &str| judge(&RECORDED_REPLAYS, &case(core), log, status, &session);
    let recorded = rejudged(core, text(get(core, "log")));
    assert!(recorded.is_ok(), "{recorded:?}");
    assert!(!text(get(core, "log")).contains("running"));
    let own = "failover::tenure_replay_tests::generated_tenure_traces_replay";
    let unnamed = |ran: &str| {
        Err(Refused::Mismatch(format!(
            "tenure-replay: the log holds libtest's line '{ran}' and no line that names the case's \
             test {own}"
        )))
    };
    let count = "running 1 test\n";
    assert_eq!(QUIET.matches(count).count(), 1);
    assert_eq!(judged(QUIET), unnamed("running 1 test"));
    let named = format!("test {own} ... ok\n");
    assert_eq!(
        judged(&QUIET.replace("\n.\n", &format!("\n{named}"))),
        recorded
    );
    let notice = format!("test {own} has been running for over 60 seconds\n");
    assert_eq!(
        judged(&QUIET.replace("\n.\n", &format!("\n{notice}.\n"))),
        recorded
    );
    for written in [ONE_THREAD, MANY_THREADS] {
        assert_eq!(written.matches(count).count(), 1);
        assert_eq!(judged(written), recorded, "{written}");
    }
    assert_eq!(MANY_THREADS.matches(&named).count(), 1);
    assert_eq!(
        judged(&MANY_THREADS.replace(&named, "")),
        unnamed("running 1 test")
    );
    for ran in ["running 2 tests", "running 1 test (shuffle seed: 7)"] {
        let counted = QUIET.replace(count, &format!("{ran}\n"));
        assert_eq!(judged(&counted), unnamed(ran), "{ran}");
    }
    for other in [
        "",
        " running 1 test\n",
        "running 1 test.\n",
        "running tests\n",
    ] {
        let uncounted = QUIET.replace(count, other);
        assert_eq!(judged(&uncounted), recorded, "{other:?}");
    }

    let connect = recorded_row(
        "the_connect_replay_reaches_every_action",
        "0 failed; 0 ignored",
    );
    let log = text(get(connect, "log"));
    let credited = rejudged(connect, log);
    assert!(credited.is_ok(), "{credited:?}");
    let own = "net::q1_replay_tests::connect_replays_generated_q1_traces";
    let judged = |log: &str| {
        judge(
            &DISPATCH,
            &case(connect),
            log,
            get(connect, "status"),
            &session,
        )
    };
    assert_eq!(
        judged(&format!("{count}{log}")),
        Err(Refused::Mismatch(format!(
            "connect-replay: the log holds libtest's line 'running 1 test' and no line that names \
             the case's test {own}"
        )))
    );
    assert_eq!(
        judged(&format!("{count}{log}\ntest {own} ... ok\n")),
        credited
    );
}

#[test]
fn a_tlc_case_s_log_is_of_the_module_its_command_names() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let listed = |name: &str| {
        let named = |case: &&Case| case.fields().name == name;
        loaded.cases().iter().find(named).expect(name)
    };
    let session = SessionModel::no_session();
    let judged = |case: &Case, status: u64, log: &str| {
        let status = Value::Integer(Integer::from(status));
        judge(&DISPATCH, case, log, &status, &session)
    };
    let foreign = |case: &Case, line: &str, main: &str| {
        Err(Refused::Mismatch(format!(
            "{}: the log's first 'Parsing file' line is '{line}', and the main module of the case's \
             command is {main}",
            case.fields().name
        )))
    };
    let fill = listed("fill-run-exhausted-reached");
    let put = listed("put-run-late-write-beside-successor-reached");
    assert_eq!(fill.fields().recipe.len(), put.fields().recipe.len());
    let states = fill.fields().recipe.len() + 1;
    let trace = crate::quint_check::case_tests::violation(states);
    let root = |module: &str| format!("Parsing file /scratch/quint-tlc-qRWE8G/{module}.tla");
    for (case, own, other) in [(fill, "fillCase", "putCase"), (put, "putCase", "fillCase")] {
        let credited = judged(case, 1, &trace);
        assert!(credited.is_ok(), "{credited:?}");
        let parsed = format!("{}\n{trace}", root(own));
        assert_eq!(judged(case, 1, &parsed), credited, "{own}");
        let swapped = format!("{}\n{trace}", root(other));
        assert_eq!(
            judged(case, 1, &swapped),
            foreign(case, &root(other), own),
            "{other}"
        );
    }
    let library = "Parsing file /scratch/quint-tlc-qRWE8G/tlc-1/Integers.tla \
                   (jar:file:/opt/apalache.jar!/tla2sany/StandardModules/Integers.tla)";
    let below = format!(
        "{}\n{library}\n{}\n{trace}",
        root("fillCase"),
        root("putCase")
    );
    assert_eq!(judged(fill, 1, &below), judged(fill, 1, &trace));
    let linked = |resolved: &str, given: &str| {
        format!(
            "Parsing file /scratch/real/quint-tlc-qRWE8G/{resolved}.tla \
             (file:/scratch/link/quint-tlc-qRWE8G/{given}.tla)"
        )
    };
    let spaced = "Parsing file /scratch/re al(2)/quint-tlc-qRWE8G/fillCase.tla \
                  (file:/scratch/sp%20ace(1)/quint-tlc-qRWE8G/fillCase.tla)";
    for first in [linked("fillCase", "fillCase"), spaced.to_owned()] {
        let parsed = format!("{first}\n{library}\n{trace}");
        assert_eq!(judged(fill, 1, &parsed), judged(fill, 1, &trace), "{first}");
    }
    for first in [
        library.to_owned(),
        library.replace("Integers", "fillCase"),
        linked("putCase", "fillCase"),
        format!("{}.bak", linked("fillCase", "fillCase")),
        format!("{} ", linked("fillCase", "fillCase")),
        root("xfillCase"),
        root("fillCase").replace("/fillCase", "/fillCase/x"),
        format!("{}.bak", root("fillCase")),
        format!("{} ", root("fillCase")),
        root("fillCase").replace(".tla", ""),
        "Parsing file ".to_owned(),
    ] {
        let parsed = format!("{first}\n{}\n{trace}", root("fillCase"));
        assert_eq!(
            judged(fill, 1, &parsed),
            foreign(fill, &first, "fillCase"),
            "{first}"
        );
    }
    for unparsed in [
        " Parsing file x.tla",
        "Parsing files x.tla",
        "parsing file x.tla",
    ] {
        let log = format!("{unparsed}\n{trace}");
        assert_eq!(judged(fill, 1, &log), judged(fill, 1, &trace), "{unparsed}");
    }
    assert_eq!(
        judged(fill, 1, &format!("Parsing file fillCase.tla\n{trace}")),
        judged(fill, 1, &trace)
    );

    let progress = listed("progress");
    let completed = format!("{COMPLETED}{WHOLE}\n{DEEP}\n");
    let credited = judged(progress, 0, &completed);
    assert!(credited.is_ok(), "{credited:?}");
    let parsed = format!("{}\n{completed}", root("q1case"));
    assert_eq!(judged(progress, 0, &parsed), credited);
    let swapped = format!("{}\n{completed}", root("fillCase"));
    assert_eq!(
        judged(progress, 0, &swapped),
        foreign(progress, &root("fillCase"), "q1case")
    );

    let mut tlc = 0;
    for case in loaded.cases() {
        let main = DISPATCH.main_module(case);
        if case.fields().command != Command::Tlc {
            assert_eq!(main, None, "{}", case.fields().name);
            continue;
        }
        tlc += 1;
        let quint = std::ffi::OsStr::new("quint");
        let argv = loaded.command(case, quint, Path::new("/scratch"), Some(1));
        let argv = argv.unwrap();
        let named = argv.iter().position(|word| word == "--main").unwrap();
        let word = argv[named + 1].to_str().map(str::to_owned);
        assert!(word.is_some(), "{}", case.fields().name);
        assert_eq!(main, word, "{}", case.fields().name);
    }
    assert!(tlc > 400, "{tlc}");
}
