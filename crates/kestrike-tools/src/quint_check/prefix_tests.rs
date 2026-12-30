//! Prefix case generation requires `staleOf(1, 1)` in the reused recipe for
//! `prefix-mutant-shrink-frees-slot`.

use std::sync::LazyLock;

use super::super::case_tests::{object, text};
use super::super::coverage::tests::{
    Recorded, command_failure, command_row, holds_recording, probes, recorded,
    recorded_commands_give_the_scripts_argv_or_refuse, source, with_result,
};
use super::super::judge::{Refused, SessionModel, judge};
use super::super::keyops::tests::bound;
use super::super::{Command, DISPATCH, Depth, Expected};
use super::*;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("prefix_recorded.json"),
        crate::quint_check::sweep_tests::frozen_blob("quint/prefix_check.py"),
        &["prefix.qnt"],
    )
});

#[test]
fn every_case_gives_the_recorded_fields_argv_and_instance_and_its_model_copy_while_the_model_is_recorded()
 {
    let cases = (FAMILY.module.cases)(None).unwrap();
    assert_eq!(cases.len(), 37);
    holds_recording(&FAMILY, &cases, &RECORDED, |name| {
        name == "case.qnt" || RECORDED.held.contains(name)
    });
}

#[test]
fn a_command_without_its_invariant_refuses_where_the_script_leaves_a_hole() {
    recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED, "prefix", &probes("prefix"));
}

#[test]
fn a_recorded_argv_with_the_step_the_prefix_argv_drops_fails_the_command_comparison() {
    let probes = probes("prefix");
    let stepless = command_row(&RECORDED, &probes[7]);
    let Value::Array(mut argv) = object(&stepless).get("result").unwrap().clone() else {
        panic!("the row of the empty invariant without a step holds an argv")
    };
    argv.extend(["--step", "next"].map(|arg| Value::String(Text::from(arg))));
    let row = with_result(command_row(&RECORDED, &probes[8]), Value::Array(argv));
    let message = command_failure(vec![row], "prefix", &probes[8..]);
    assert!(
        message.contains("the script refuses a tlc case whose step"),
        "{message}"
    );
}

#[test]
fn a_reused_recipe_without_the_stale_attempt_refuses_every_case() {
    let row = RECORDED
        .refusals
        .iter()
        .map(object)
        .find(|row| text(row.get("op").unwrap()) == "reused")
        .unwrap();
    assert_eq!(
        text(row.get("result").unwrap()),
        "'staleOf(1, 1)' is not in list"
    );
    let full = reused();
    let Value::Array(recipe) = object(row.get("fields").unwrap()).get("recipe").unwrap() else {
        panic!("the reused row holds its recipe")
    };
    let shrunk: Vec<String> = recipe
        .iter()
        .map(|action| text(action).to_owned())
        .collect();
    let expected: Vec<String> = full.iter().filter(|a| *a != STALE).cloned().collect();
    assert_eq!(shrunk, expected);
    assert_eq!(
        cases_with(&shrunk).unwrap_err().to_string(),
        "prefix-mutant-shrink-frees-slot: its recipe holds no staleOf(1, 1)"
    );
    let trace = |recipe: &[String]| {
        cases_with(recipe)
            .unwrap()
            .into_iter()
            .find(|c| c.fields().name == "prefix-mutant-shrink-frees-slot")
            .unwrap()
            .fields()
            .trace
            .clone()
    };
    assert_eq!(trace(&full), Some(11usize.into()));
    let early = steps(&[
        "capture(1)",
        STALE,
        "recover",
        "read",
        STALE,
        "recover",
        "read",
    ]);
    assert_eq!(trace(&early), Some(3usize.into()));
}

#[test]
fn the_registered_prefix_line_refuses_settings_as_the_dispatch_orders_and_binds_its_traces() {
    let stray = |f: CaseFields| Case::try_from(f).unwrap();
    let mut unknown = forms::declaration("prefix", "stray".into());
    unknown.invariant = Some("safety".into());
    unknown.settings.insert("BOUNDS".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(unknown), &source())
            .unwrap_err()
            .to_string(),
        "stray: settings ['BOUNDS'] name no prefix constant"
    );
    let mut typecheck = forms::declaration("prefix", "stray".into());
    typecheck.command = Command::Typecheck;
    typecheck.settings.insert("BOUND".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(typecheck), &source())
            .unwrap_err()
            .to_string(),
        "stray: a typecheck applies no settings"
    );
    let mut replay = forms::declaration("prefix", "stray".into());
    replay.command = Command::Replay;
    let texts = DISPATCH.inputs(&stray(replay), &source()).unwrap();
    let names: Vec<&str> = texts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["prefix.qnt", "case.qnt"]);
    let constants = DISPATCH
        .constants(&forms::safety("prefix").unwrap())
        .unwrap();
    assert_eq!(constants.entries(), &[("BOUND".into(), "8".into())]);
    assert!(matches!(FAMILY.binds_traces, Traces::Bound(_)));
}

/// The family's last case and its one replay.
fn replay() -> Case {
    let listed = cases(None).unwrap();
    let replays = |case: &&Case| case.fields().command == Command::Replay;
    assert_eq!(listed.iter().filter(replays).count(), 1);
    listed.last().unwrap().clone()
}

#[test]
fn the_replay_has_a_replay_s_fields_the_argv_of_its_test_and_the_family_s_case_text() {
    let replay = replay();
    let fields = CaseFields {
        command: Command::Replay,
        family: "prefix".into(),
        ..CaseFields::new("prefix-replay")
    };
    assert_eq!(replay.fields(), &fields);
    let argv = argv(&replay, OsStr::new("quint"), Path::new("/run"), None, None);
    let test = "storage::prefix_replay_tests::generated_prefix_traces_replay";
    assert_eq!(argv, Ok(forms::replay_argv(test)));
    let texts = DISPATCH.inputs(&replay, &source()).unwrap();
    let case = "module prefixCase {\n  import prefix(BOUND = 8).* from \"./prefix\"\n}\n";
    assert_eq!(texts[1], ("case.qnt".into(), case.into()));
}

/// The declaration names one committed trace for each registered run without a mutation, with that run's recipe, its
/// count of steps and the model. The two runs it leaves out run the recipes of `cxA2f` and `confirmExact` on a changed
/// model.
#[test]
fn the_replay_declares_a_trace_for_each_run_of_the_unchanged_model() {
    let declared = DISPATCH.replay_traces(&replay()).unwrap().unwrap();
    let place = (declared.directory(), declared.key());
    assert_eq!(place, (FIXTURES, "prefix"));
    let (mut left, mut drained) = (Vec::new(), Vec::new());
    let mut traces = declared.traces().iter();
    for case in cases(None).unwrap() {
        let f = case.fields();
        let Some(name) = f.name.strip_prefix("prefix-run-") else {
            continue;
        };
        if !f.mutations.is_empty() {
            left.push(name.to_owned());
            continue;
        }
        // The replay builds its set without `drained`, so a run that opens with `drain` has no trace.
        if f.recipe.first().is_some_and(|step| step == "drain") {
            drained.push(name.to_owned());
            continue;
        }
        let trace = traces.next().unwrap();
        let actions = f
            .recipe
            .iter()
            .map(|step| Value::String(step.as_str().into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(f.recipe.len())));
        assert_eq!((trace.name(), trace.model()), (name, "prefix.qnt"));
        assert_eq!(trace.metadata(), &metadata, "{name}");
    }
    assert!(traces.next().is_none(), "each trace is a run's");
    assert_eq!(left, ["cxA2field", "confirmField"]);
    assert_eq!(
        drained,
        ["reusedBehindSuccess", "strayedKeepsTheQuarantine"]
    );
}

#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    bound(&replay(), ("cxA2", "prefix", "prefix.qnt"));
}

/// The replay's test reads the checkout's model and the declared recipes, so a replay that carries a mutation, a recipe
/// or further definitions of its own gets no input text, no count of steps and no command.
#[test]
fn a_replay_of_the_committed_traces_refuses_a_mutation_a_recipe_and_extra_text() {
    let clean = replay().fields().clone();
    let refused = |fields: CaseFields| {
        let case = Case::try_from(fields).unwrap();
        let refusal = DISPATCH.inputs(&case, &source()).unwrap_err();
        assert_eq!(DISPATCH.replay_steps(&case), Err(refusal.clone()));
        let command = DISPATCH.command(&case, OsStr::new("quint"), Path::new("/run"), None, None);
        assert_eq!(command, Err(refusal.clone()));
        refusal.to_string()
    };
    let sentence =
        "prefix-replay: a replay of committed traces applies no mutation, recipe or extra text";
    let (target, replacement) = FIELD;
    let mutated = CaseFields {
        mutations: vec![(target.into(), replacement.into())],
        ..clean.clone()
    };
    assert_eq!(refused(mutated), sentence);
    let recipe = steps(CE_WARM);
    assert_eq!(
        refused(CaseFields {
            recipe,
            ..clean.clone()
        }),
        sentence
    );
    let extra = "  val more = true\n".into();
    assert_eq!(refused(CaseFields { extra, ..clean }), sentence);
}

/// The replay's test applies no setting, and its verdict is the agreement of every trace. So a replay that carries a
/// setting of the family's own constant, that declares a violation, with a trace length or without, a depth or a
/// lasso, or that names an invariant, a temporal property or a step, each also under an empty name, gets no input
/// text, no count of steps and no command, and the judge refuses for it the passing log that it takes for the clean
/// replay. A runner that takes a named property or step passes a case that checked nothing of it.
#[test]
fn a_replay_of_the_committed_traces_refuses_a_setting_a_declared_outcome_and_a_named_property_or_step()
 {
    let clean = replay().fields().clone();
    let zero = Value::Integer(Integer::from(0u64));
    let log = "core replay: traces=8 actions=56 agreement=all\ntest result: ok. 1 passed;\n";
    let judged = |case: &Case| judge(&DISPATCH, case, log, &zero, &SessionModel::no_session());
    let facts = judged(&replay()).unwrap();
    assert_eq!(facts.get("traces"), Some(&Value::Integer(8u64.into())));
    let refused = |fields: CaseFields| {
        let case = Case::try_from(fields).unwrap();
        let refusal = DISPATCH.inputs(&case, &source()).unwrap_err();
        assert_eq!(DISPATCH.replay_steps(&case), Err(refusal.clone()));
        let command = DISPATCH.command(&case, OsStr::new("quint"), Path::new("/run"), None, None);
        assert_eq!(command, Err(refusal.clone()));
        assert_eq!(judged(&case), Err(Refused::Value(refusal.to_string())));
        refusal.to_string()
    };
    let mut settings = clean.settings.clone();
    settings.insert("BOUND".into(), "4".into());
    let set = CaseFields {
        settings,
        ..clean.clone()
    };
    assert_eq!(refused(set), "prefix-replay: a replay applies no settings");
    let violation = CaseFields {
        expected: Expected::Violation,
        ..clean.clone()
    };
    let traced = CaseFields {
        trace: Some(Integer::from(5u64)),
        ..violation.clone()
    };
    let deep = CaseFields {
        depth: Some(Depth::from(Integer::from(9u64))),
        ..clean.clone()
    };
    let lasso = CaseFields {
        lasso: true,
        ..clean.clone()
    };
    for fields in [violation, traced, deep, lasso] {
        assert_eq!(
            refused(fields),
            "prefix-replay: a replay of committed traces shows no violation, depth or lasso"
        );
    }
    for [invariant, temporal, step] in [["safety", "live", "next"], [""; 3]] {
        let invariant = CaseFields {
            invariant: Some(invariant.into()),
            ..clean.clone()
        };
        let temporal = CaseFields {
            temporal: Some(temporal.into()),
            ..clean.clone()
        };
        let step = CaseFields {
            step: Some(step.into()),
            ..clean.clone()
        };
        for fields in [invariant, temporal, step] {
            assert_eq!(
                refused(fields),
                "prefix-replay: a replay of committed traces checks no invariant, temporal property or step"
            );
        }
    }
}
