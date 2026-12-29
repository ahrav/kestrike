//! Each preserve run check requires a turn from 1 through the recipe's length.

use std::sync::LazyLock;

use super::super::case_tests::{array, fields, object, text};
use super::super::coverage::tests::{
    Recorded, command_failure, command_row, holds_recording, probes, recorded,
    recorded_commands_give_the_scripts_argv_or_refuse, source, with_result,
};
use super::super::keyops::tests::bound;
use super::super::{CaseFields, DISPATCH, Refused, SessionModel, judge, names_tests};
use super::*;
use crate::json::Value;
use crate::python::hexdigest as hex;
use crate::text::Text;

static RECORDED: LazyLock<Recorded> = LazyLock::new(|| {
    recorded(
        include_str!("preserve_recorded.json"),
        crate::quint_check::sweep_tests::frozen_blob("quint/preserve_check.py"),
        &["preserve.qnt"],
    )
});

fn refusals(op: &str) -> Vec<&crate::json::Object> {
    RECORDED
        .refusals
        .iter()
        .map(object)
        .filter(|row| text(row.get("op").unwrap()) == op)
        .collect()
}

#[test]
fn every_case_gives_the_recorded_fields_argv_and_instance_and_its_model_copy_while_the_model_is_recorded()
 {
    let mut cases = (FAMILY.module.cases)(None).unwrap();
    assert_eq!(cases.len(), 97);
    cases.retain(|case| !names_tests::added(&case.fields().name));
    holds_recording(&FAMILY, &cases, &RECORDED, |name| {
        name == "case.qnt" || RECORDED.held.contains(name)
    });
}

const ADDED: &str = "preserve-mutant-total-eviction-behind-a-fenced-crash";
const EVICTION: &str = "preserve-mutant-total-eviction";
const CRASH: &str = "preserve-run-fencedCrash";
/// `ADDED_INSTANCE` pins the SHA-256 digest of `ADDED`'s `case.qnt` for the recipe and settings
/// from `CRASH`.
const ADDED_INSTANCE: &str = "8637e2942793367f43a6767d5642a3fea82b108d4834da58e2e7554256025566";

#[test]
fn the_added_eviction_runs_the_recorded_crash_recipe_and_gives_the_recorded_eviction_s_argv_and_model_copy()
 {
    let listed = names_tests::ADDED.iter();
    let listed: Vec<&str> = listed
        .filter(|case| case.family == "preserve")
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(listed, [ADDED, "preserve-replay"]);
    let recorded = |name: &str| {
        let named = |row: &&crate::json::Object| {
            text(object(row.get("fields").unwrap()).get("name").unwrap()) == name
        };
        let found = RECORDED.cases.iter().map(object).find(named);
        found.unwrap_or_else(|| panic!("the recording holds {name}"))
    };
    assert!(
        RECORDED
            .cases
            .iter()
            .map(object)
            .all(|row| { text(object(row.get("fields").unwrap()).get("name").unwrap()) != ADDED })
    );
    let (eviction, crash) = (recorded(EVICTION), recorded(CRASH));
    let run = fields(crash.get("fields").unwrap());
    let mut wanted = fields(eviction.get("fields").unwrap());
    wanted.name = ADDED.into();
    wanted.trace = Some(Integer::from(run.recipe.len() + 1));
    wanted.recipe = run.recipe;
    wanted.settings = run.settings;
    for (old, new) in &mut wanted.mutations {
        *old = format!("    {old}");
        *new = format!("    {new}");
    }
    let cases = (FAMILY.module.cases)(None).unwrap();
    let case = cases.iter().find(|case| case.fields().name == ADDED);
    let case = case.expect(ADDED);
    assert_eq!(case.fields(), &wanted);
    let argv: Vec<OsString> = array(eviction.get("argv").unwrap())
        .iter()
        .map(|word| text(word).into())
        .collect();
    let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
    assert_eq!(
        DISPATCH.command(case, quint, directory, Some(1), None),
        Ok(argv)
    );
    let copy = array(eviction.get("texts").unwrap())
        .iter()
        .find_map(|pair| match array(pair) {
            [file, digest] if text(file) == "preserve.qnt" => Some(text(digest)),
            _ => None,
        });
    let copy = copy.expect("the recorded eviction holds its model copy");
    let texts = DISPATCH.inputs(case, &source()).unwrap();
    let names: Vec<&str> = texts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["preserve.qnt", "case.qnt"]);
    if RECORDED.held.contains("preserve.qnt") {
        assert_eq!(hex(texts[0].1.as_bytes()), copy);
    } else {
        println!(
            "preserve.qnt: its model's digest differs from the recording; its digest is passed over"
        );
    }
    assert_eq!(hex(texts[1].1.as_bytes()), ADDED_INSTANCE);
}

#[test]
fn a_command_without_its_invariant_refuses_where_the_script_leaves_a_hole() {
    recorded_commands_give_the_scripts_argv_or_refuse(&RECORDED, "preserve", &probes("preserve"));
}

#[test]
fn a_recorded_refusal_of_the_step_the_preserve_argv_keeps_fails_the_command_comparison() {
    let sentence = "stray: the preserve command drops the case's step next";
    let probes = probes("preserve");
    let row = with_result(
        command_row(&RECORDED, &probes[8]),
        Value::String(Text::from(sentence)),
    );
    let message = command_failure(vec![row], "preserve", &probes[8..]);
    assert!(
        message.contains("a refusal row declares a tlc case"),
        "{message}"
    );
}

/// The family's last case, its one replay, with the fields a replay has.
fn replay() -> Case {
    let listed = cases(None).unwrap();
    let replays = |case: &&Case| case.fields().command == Command::Replay;
    assert_eq!(listed.iter().filter(replays).count(), 1);
    let replay = listed.last().unwrap().clone();
    let fields = CaseFields {
        command: Command::Replay,
        family: "preserve".into(),
        ..CaseFields::new("preserve-replay")
    };
    assert_eq!(replay.fields(), &fields);
    replay
}

#[test]
fn the_replay_s_argv_names_its_test_and_its_case_text_binds_the_default() {
    let replay = replay();
    let argv = argv(&replay, OsStr::new("q"), Path::new("/e"), None, None);
    let test = "net::takeover_history_tests::preserve_replay::generated_preserve_traces_replay";
    assert_eq!(argv, Ok(forms::replay_argv(test)));
    let texts = DISPATCH.inputs(&replay, &source()).unwrap();
    let case = "module preserveCase {\n  import preserve(BOUND = 9).* from \"./preserve\"\n}\n";
    assert_eq!(texts[1], ("case.qnt".into(), case.into()));
}

/// The declaration names the nine committed traces, each with the recipe of the run of its name, its count of steps
/// and the family's model, 89 steps together.
#[test]
fn the_replay_declares_a_trace_for_each_replayed_run_with_its_recipe_steps_and_model() {
    let declared = DISPATCH.replay_traces(&replay()).unwrap().unwrap();
    let key = (declared.directory(), declared.key());
    assert_eq!(key, (FIXTURES, "preserve"));
    let runs = runs();
    let mut steps = Vec::new();
    for trace in declared.traces() {
        let run = runs.iter().find(|run| run.name == trace.name()).unwrap();
        let actions = run
            .recipe
            .iter()
            .map(|action| Value::String(action.as_str().into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(run.recipe.len())));
        assert_eq!(trace.model(), "preserve.qnt");
        assert_eq!(trace.metadata(), &metadata, "{}", run.name);
        steps.push((run.name, run.recipe.len()));
    }
    let nine = [
        ("slotsExhausted", 5),
        ("warmTakeover", 9),
        ("chainABC", 10),
        ("fencedCrash", 12),
        ("tombCompleted", 11),
        ("tombLanded", 11),
        ("tombLost", 10),
        ("faultLocal", 10),
        ("faultRepaired", 11),
    ];
    assert_eq!(steps, nine);
}

#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    bound(&replay(), ("slotsExhausted", "preserve", "preserve.qnt"));
}

/// The actions of the committed trace `name`, as Quint recorded them behind the initial state.
fn taken(name: &str) -> Vec<String> {
    let path = format!("{FIXTURES}/{name}.itf.json");
    let written = crate::quint_check::sweep_tests::source_text(&source().join(".."), &path);
    let trace = crate::json::parse(&written).unwrap();
    let states = array(object(&trace).get("states").unwrap());
    let action = |state: &Value| text(object(state).get("mbt::actionTaken").unwrap()).to_owned();
    states[1..].iter().map(action).collect()
}

/// Each declared count of driven steps is the count of actions its committed trace records ahead of the first that the
/// replay leaves out, 49 of the 89 steps together. A declaration that drives a trace's `lose`, `landId` or `corrupt`,
/// or stops ahead of an action the replay drives, fails. The judge takes the replay's report of those 49 steps and
/// refuses a report of 50 or of every recorded step.
#[test]
fn the_replay_s_driven_steps_are_those_the_committed_traces_give_and_the_judge_holds_its_report_to_them()
 {
    let replay = replay();
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    let steps = DISPATCH.replay_steps(&replay).unwrap().unwrap();
    assert_eq!(steps.len(), declared.traces().len());
    let own = ["ackId", "applyId", "capture", "drop", "fill", "tombDone"];
    for (trace, driven) in declared.traces().iter().zip(&steps) {
        let taken = taken(trace.name());
        let leading = (taken.iter()).take_while(|action| own.contains(&action.as_str()));
        assert_eq!(*driven, Integer::from(leading.count()), "{}", trace.name());
    }
    assert_eq!(Integer::sum(&steps), Some(Integer::from(49usize)));
    let session = SessionModel::no_session();
    let zero = Value::Integer(Integer::from(0u64));
    for (actions, held) in [(49, true), (50, false), (89, false)] {
        let log = format!(
            "core replay: traces=9 actions={actions} agreement=all\ntest result: ok. 1 passed;\n"
        );
        let judged = judge(&DISPATCH, &replay, &log, &zero, &session);
        let refused = "preserve-replay: core replay failed or reported no agreement";
        match held {
            true => assert!(judged.is_ok(), "{judged:?}"),
            false => assert_eq!(judged, Err(Refused::Mismatch(refused.into()))),
        }
    }
}

fn stray(at: i64) -> Vec<Run> {
    let mut runs = runs();
    runs.push(row(
        "stray",
        steps(&["fill(0)", "capture"]),
        "true",
        [(at, "true")],
    ));
    runs
}

#[test]
fn a_run_check_outside_its_recipe_refuses() {
    let rows = refusals("runs");
    assert_eq!(rows.len(), 6);
    for (row, turn) in rows[..5].iter().zip([1i64, 2, 0, -1, 3]) {
        let Value::Object(given) = row.get("fields").unwrap() else {
            panic!("a run row names its turn")
        };
        let Value::Integer(at) = given.get("at").unwrap() else {
            panic!("the turn is an integer")
        };
        let at: i64 = at.to_string().parse().unwrap();
        assert_eq!(at, turn);
        let result = cases_with(&stray(at));
        match row.get("result").unwrap() {
            Value::Array(want) => {
                assert!((1..=2).contains(&at));
                let made: Vec<_> = result
                    .unwrap()
                    .into_iter()
                    .filter(|c| c.fields().name.starts_with("preserve-run-stray"))
                    .collect();
                assert_eq!(made.len(), want.len());
                for (case, want) in made.iter().zip(want) {
                    assert_eq!(case.fields(), &fields(want));
                }
            }
            sentence => {
                assert!(!(1..=2).contains(&at));
                assert!(text(sentence).contains("outside its recipe"));
                assert_eq!(result.unwrap_err().to_string(), text(sentence));
            }
        }
    }
    let absent = rows[5];
    assert_eq!(text(absent.get("result").unwrap()), "KeyError: 'chainABC'");
    let mut runs = runs();
    runs.retain(|run| run.name != "chainABC");
    assert_eq!(
        cases_with(&runs).unwrap_err().to_string(),
        "preserve-run-chainABC-no-end: no run is named chainABC"
    );
}

fn stray_case(mutations: &[(&str, &str)]) -> Case {
    Case::try_from(CaseFields {
        invariant: Some("safety".into()),
        mutations: mutations
            .iter()
            .map(|&(old, new)| (old.into(), new.into()))
            .collect(),
        ..forms::declaration("preserve", "stray".into())
    })
    .unwrap()
}

#[test]
fn a_preserve_mutation_target_absent_repeated_or_removed_refuses() {
    let first = ("pure val END = true", "pure val END = false");
    let texts = DISPATCH.inputs(&stray_case(&[first]), &source()).unwrap();
    assert_eq!(texts[0].0, "preserve.qnt");
    assert!(texts[0].1.contains("pure val END = false"));
    let refused = [
        &[("no such text", "x")][..],
        &[("st.srv", "x")],
        &[first, first],
    ];
    for mutations in refused {
        assert_eq!(
            DISPATCH
                .inputs(&stray_case(mutations), &source())
                .unwrap_err()
                .to_string(),
            "stray: mutation target is not unique"
        );
    }
    let rows = refusals("inputs");
    let declared: Vec<_> = rows
        .iter()
        .map(|row| fields(row.get("fields").unwrap()))
        .collect();
    let probes: Vec<_> = std::iter::once(&[first][..])
        .chain(refused)
        .map(|mutations| stray_case(mutations).fields().clone())
        .collect();
    assert_eq!(declared, probes);
    for row in rows {
        let case = Case::try_from(fields(row.get("fields").unwrap())).unwrap();
        let result = DISPATCH.inputs(&case, &source());
        match row.get("result").unwrap() {
            Value::Array(want) => {
                let texts = result.unwrap();
                assert_eq!(texts.len(), want.len());
                for ((name, body), want) in texts.iter().zip(want) {
                    let [file, digest] = array(want) else {
                        panic!("a text row is a name and a digest")
                    };
                    assert_eq!(name, text(file));
                    let digest = text(digest);
                    assert!(
                        digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
                        "{name}: its digest is no SHA-256"
                    );
                    if name == "case.qnt" || RECORDED.held.contains(name) {
                        assert_eq!(hex(body.as_bytes()), digest, "{name}");
                    } else {
                        println!(
                            "{name}: its model's digest differs from the recording; its digest is passed over"
                        );
                    }
                }
            }
            sentence => assert_eq!(result.unwrap_err().to_string(), text(sentence)),
        }
    }
}

#[test]
fn a_case_with_a_step_and_no_recipe_steps_under_it_and_one_without_a_step_names_none() {
    let plain = forms::safety("preserve").unwrap();
    let stepped = Case::try_from(CaseFields {
        step: Some("damageStep".into()),
        ..plain.fields().clone()
    })
    .unwrap();
    let argv = |case| {
        DISPATCH
            .command(case, OsStr::new("q"), Path::new("/e"), None, None)
            .unwrap()
    };
    let stepped = argv(&stepped);
    assert_eq!(stepped[stepped.len() - 2..], ["--step", "damageStep"]);
    assert!(!argv(&plain).iter().any(|a| a == "--step"));
}

fn with_stray<const N: usize>(checks: [(i64, &'static str); N]) -> Result<Vec<Case>, Refusal> {
    let mut runs = runs();
    runs.push(row("stray", steps(&["fill(0)", "capture"]), "true", checks));
    cases_with(&runs)
}

#[test]
fn a_runs_checks_stand_in_ascending_turn_order_and_one_check_outside_the_recipe_refuses_the_run() {
    let cases = with_stray([(2, "b"), (1, "a")]).unwrap();
    let stray = cases
        .iter()
        .find(|c| c.fields().name == "preserve-run-stray")
        .unwrap();
    assert_eq!(
        stray.fields().extra,
        "  val runSafety = safety and (turn == 2 implies (true)) and (turn == 1 implies (a)) and (turn == 2 implies (b))\n"
    );
    for checks in [[(1, "true"), (3, "false")], [(0, "false"), (2, "true")]] {
        assert_eq!(
            with_stray(checks).unwrap_err().to_string(),
            "preserve-run-stray: a check names a turn outside its recipe"
        );
    }
    let mut repeated = runs();
    repeated.push(row("warmTakeover", steps(&["fill(0)"]), "true", []));
    assert_eq!(
        cases_with(&repeated).unwrap_err().to_string(),
        "preserve-run-warmTakeover: two runs share its name"
    );
}

#[test]
fn the_registered_preserve_line_refuses_settings_as_the_dispatch_orders_and_an_empty_step_names_none()
 {
    let stray = |f: CaseFields| Case::try_from(f).unwrap();
    let mut unknown = forms::declaration("preserve", "stray".into());
    unknown.invariant = Some("safety".into());
    unknown.settings.insert("BOUNDS".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(unknown), &source())
            .unwrap_err()
            .to_string(),
        "stray: settings ['BOUNDS'] name no preserve constant"
    );
    let mut typecheck = forms::declaration("preserve", "stray".into());
    typecheck.command = super::super::Command::Typecheck;
    typecheck.settings.insert("BOUND".into(), "9".into());
    assert_eq!(
        DISPATCH
            .inputs(&stray(typecheck), &source())
            .unwrap_err()
            .to_string(),
        "stray: a typecheck applies no settings"
    );
    let mut replay = forms::declaration("preserve", "stray".into());
    replay.command = super::super::Command::Replay;
    let texts = DISPATCH.inputs(&stray(replay), &source()).unwrap();
    let names: Vec<&str> = texts.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["preserve.qnt", "case.qnt"]);
    let constants = DISPATCH
        .constants(&forms::safety("preserve").unwrap())
        .unwrap();
    assert_eq!(constants.entries(), &[("BOUND".into(), "9".into())]);
    let mut empty = forms::declaration("preserve", "stray".into());
    empty.invariant = Some("safety".into());
    empty.step = Some(String::new());
    let argv = DISPATCH
        .command(&stray(empty), OsStr::new("q"), Path::new("/e"), None, None)
        .unwrap();
    assert!(!argv.iter().any(|a| a == "--step"));
}
