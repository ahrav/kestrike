//! These tests hold the dispatch to the recorded argv rows and names, and run the self-test's dispatch
//! cases over every family [`FAMILIES`] registers.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::{FAMILIES, Family, ORDER, SCRIPT_FAMILIES, inputs_of, line};
use super::recorded_tests::{NAMES, items, made, refusal, refusals, rows, text};
use super::session_tests::{source, words};
use super::{
    Call, Case, Command, Expected, Fields, Loaded, check_argv, command, constants, family_checks,
    inputs,
};
use crate::json::Value;

fn argv(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn call() -> Call<'static> {
    Call {
        quint: OsStr::new("quint"),
        directory: Path::new("/evidence"),
        port: Some(41234),
        witnesses: &[],
    }
}

fn registered() -> Vec<Case> {
    Loaded::load(&source())
        .and_then(|loaded| loaded.cases())
        .expect("the registered families give their cases")
}

fn refused_text<T>(found: Result<T, super::Error>) -> Option<String> {
    found.err().map(|error| error.to_string())
}

#[test]
fn the_dispatch_table_is_in_ascending_order_and_names_each_family_once() {
    let names: Vec<&str> = FAMILIES.iter().map(|line| line.name).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(names, sorted);
    assert!(
        names
            .iter()
            .all(|name| *name == "session" || SCRIPT_FAMILIES.contains(name))
    );
    let mut script = SCRIPT_FAMILIES.to_vec();
    script.sort_unstable();
    script.dedup();
    assert_eq!(script.len(), 42);
    let ordered: Vec<&str> = ORDER
        .iter()
        .flat_map(|(_, families)| families.iter().copied())
        .collect();
    assert_eq!(
        ordered.iter().copied().collect::<HashSet<_>>(),
        script.iter().copied().collect()
    );
    assert_eq!(ordered.len(), 42);
}

#[test]
fn every_dispatcher_refuses_an_undeclared_family() {
    for command_name in [
        Command::Typecheck,
        Command::Replay,
        Command::Simulate,
        Command::Tlc,
    ] {
        let case = Case::new(Fields {
            command: command_name,
            invariant: Some("safety".to_owned()),
            family: "nope".to_owned(),
            ..Fields::named("stray")
        })
        .expect("the case stands");
        let sentence = Some("stray: unknown family nope".to_owned());
        assert_eq!(refused_text(inputs(&case, &source())), sentence);
        assert_eq!(refused_text(command(&case, &call())), sentence);
        assert_eq!(refused_text(constants(&case)), sentence);
        assert_eq!(refused_text(family_checks(&case)), sentence);
    }
}

#[test]
fn a_family_of_the_runner_without_a_line_is_refused_in_the_librarys_words() {
    let loaded = Loaded::load(&source()).expect("the models read");
    for &family in SCRIPT_FAMILIES.iter() {
        if FAMILIES.iter().any(|line| line.name == family) {
            continue;
        }
        let case = Case::new(Fields {
            invariant: Some("safety".to_owned()),
            family: family.to_owned(),
            ..Fields::named("stray")
        })
        .expect("the case stands");
        let words = format!("the {family} family has no line in the library's dispatch");
        let named = Some(format!("stray: {words}"));
        assert_eq!(refused_text(inputs(&case, &source())), named);
        assert_eq!(refused_text(command(&case, &call())), named);
        assert_eq!(refused_text(constants(&case)), named);
        assert_eq!(refused_text(family_checks(&case)), named);
        assert_eq!(refused_text(loaded.cases_of(family)), Some(words));
    }
    assert!(loaded.cases_of("session").is_ok());
    assert_eq!(
        refused_text(loaded.cases_of("nope")).as_deref(),
        Some("unknown family nope")
    );
    assert!(line(None, "session").is_ok());
}

fn with_recipe(family: &str) -> Case {
    Case::new(Fields {
        invariant: Some("safety".to_owned()),
        family: family.to_owned(),
        recipe: vec!["seal".to_owned()],
        ..Fields::named("stray")
    })
    .expect("the case stands")
}

#[test]
fn a_command_that_drops_a_cases_step_is_refused() {
    let case = Case::new(Fields {
        invariant: Some("safety".to_owned()),
        family: "join".to_owned(),
        step: Some("component".to_owned()),
        ..Fields::named("stray")
    })
    .expect("the case stands");
    let dropped = argv(&["quint", "verify", "case.qnt", "--invariant", "safety"]);
    let other = argv(&[
        "quint",
        "verify",
        "case.qnt",
        "--invariant",
        "safety",
        "--step",
        "step",
    ]);
    for made in [dropped, other] {
        let found = refused_text(check_argv(&case, &made));
        assert!(found.is_some_and(|sentence| sentence.contains("drops the case's step")));
    }
    let kept = argv(&["quint", "--step", "component", "--invariant", "safety"]);
    assert!(check_argv(&case, &kept).is_ok());
}

#[test]
fn a_command_that_drops_a_cases_recipe_is_refused() {
    let case = with_recipe("capture");
    let kept = argv(&[
        "quint",
        "verify",
        "case.qnt",
        "--invariant",
        "safety",
        "--step",
        "recipe",
    ]);
    assert!(check_argv(&case, &kept).is_ok());
    let dropped = kept[..kept.len() - 2].to_vec();
    let mut other = kept[..kept.len() - 1].to_vec();
    other.push(OsString::from("step"));
    for made in [dropped, other] {
        assert_eq!(
            refused_text(check_argv(&case, &made)).as_deref(),
            Some("stray: the capture command drops the case's recipe")
        );
    }
}

#[test]
fn each_argv_row_gives_the_recorded_argv_or_sentence() {
    let rows = refusals("command");
    assert_eq!(rows.len(), 11);
    for (label, input, outcome) in rows {
        let [fields, made_argv] = items(input) else {
            panic!("{input:?} is no argv input");
        };
        let case = Case::new(made(fields)).expect("the case stands");
        let given: Vec<OsString> = items(made_argv)
            .iter()
            .map(|word| text(word).into())
            .collect();
        let found = check_argv(&case, &given).map(|()| Value::Array(words(&given)));
        match refusal(outcome) {
            Some(sentence) => assert_eq!(refused_text(found), Some(sentence), "{label}"),
            None => assert_eq!(found.ok().as_ref(), Some(outcome), "{label}"),
        }
    }
}
#[test]
fn a_setting_that_names_no_constant_of_its_family_refuses() {
    for line in FAMILIES {
        let case = Case::new(Fields {
            invariant: Some("safety".to_owned()),
            family: line.name.to_owned(),
            settings: vec![("BOUNDS".to_owned(), "9".to_owned())],
            ..Fields::named("stray")
        })
        .expect("the case stands");
        let found = refused_text(inputs(&case, &source()));
        let expected = format!("name no {} constant", line.name);
        assert!(
            found.is_some_and(|sentence| sentence.ends_with(&expected)),
            "{}",
            line.name
        );
    }
}

#[test]
fn a_setting_on_a_typecheck_or_replay_refuses() {
    for line in FAMILIES {
        let (constant, value) = line.constants[0];
        for command_name in [Command::Typecheck, Command::Replay] {
            let case = Case::new(Fields {
                command: command_name,
                family: line.name.to_owned(),
                settings: vec![(constant.to_owned(), value.to_owned())],
                ..Fields::named("stray")
            })
            .expect("the case stands");
            let found = refused_text(inputs(&case, &source()));
            assert!(found.is_some_and(|sentence| sentence.ends_with("applies no settings")));
        }
    }
}

/// `inputs_of` refuses a replay before reading its texts when the family binds committed traces; the same
/// line with `binds_traces` false gives the replay's texts.
#[test]
fn a_replay_of_a_family_that_binds_traces_is_refused() {
    let session = &FAMILIES[0];
    let binding = Family {
        binds_traces: true,
        ..*session
    };
    let replay = Case::new(Fields {
        command: Command::Replay,
        ..Fields::named("stray")
    })
    .expect("the case stands");
    assert_eq!(
        refused_text(inputs_of(&binding, &replay, &source())).as_deref(),
        Some("stray: a session replay binds committed traces, and the library binds none")
    );
    let texts = inputs_of(session, &replay, &source()).expect("the replay has its texts");
    assert_eq!(texts[1].0, "replay.qnt");
}

#[test]
fn every_prefixed_violation_declares_the_states_its_trace_may_hold() {
    let unpinned: Vec<String> = registered()
        .iter()
        .map(Case::fields)
        .filter(|fields| {
            fields.step.as_deref() == Some("prefixed")
                && fields.expected == Expected::Violation
                && fields.after.is_none()
                && fields.trace.is_none()
        })
        .map(|fields| fields.name.clone())
        .collect();
    assert_eq!(unpinned, Vec::<String>::new());
}

#[test]
fn each_recipe_mutant_that_declares_an_earlier_trace_declares_a_state_inside_its_recipe() {
    for case in registered() {
        let fields = case.fields();
        let Some(trace) = fields.trace else {
            continue;
        };
        if fields.mutations.is_empty()
            || fields.recipe.is_empty()
            || trace == fields.recipe.len() + 1
        {
            continue;
        }
        assert!(
            (2..=fields.recipe.len()).contains(&trace),
            "{}",
            fields.name
        );
    }
}

#[test]
fn no_join_mutant_repeats_a_registered_mutant() {
    let cases = registered();
    let others: Vec<_> = cases
        .iter()
        .filter(|case| case.family != "join" && !case.mutations.is_empty())
        .map(|case| &case.mutations)
        .collect();
    for case in cases.iter().filter(|case| case.family == "join") {
        assert!(!others.contains(&&case.mutations), "{}", case.name);
    }
}

fn module_of(family: &str) -> &'static str {
    if family == "session" {
        return "session";
    }
    ORDER
        .iter()
        .find(|(_, families)| families.contains(&family))
        .map(|&(module, _)| module)
        .unwrap_or_else(|| panic!("{family} has no module"))
}

pub(super) fn recorded_names() -> Vec<(String, String)> {
    rows(&NAMES, "names")
        .iter()
        .map(|row| match items(row) {
            [name, family] => (text(name), text(family)),
            other => panic!("{other:?} is no name row"),
        })
        .collect()
}

fn modules(names: &[(String, String)]) -> Vec<&'static str> {
    let mut modules: Vec<&'static str> = Vec::new();
    for (_, family) in names {
        let module = module_of(family);
        if modules.last() != Some(&module) {
            modules.push(module);
        }
    }
    modules
}

/// The recorded names come in the order of [`ORDER`] behind the session's, each module's cases in one
/// run. Swapping the first `tenure` entry with the first `prefix` entry changes the module sequence.
#[test]
fn the_order_of_the_modules_is_the_order_of_the_recorded_names() {
    let names = recorded_names();
    assert_eq!(names.len(), 2505);
    let pairs: HashSet<&(String, String)> = names.iter().collect();
    assert_eq!(pairs.len(), names.len());
    let expected: Vec<&str> = std::iter::once("session")
        .chain(ORDER.iter().map(|&(module, _)| module))
        .collect();
    assert_eq!(modules(&names), expected);
    let mut exchanged = names.clone();
    let first = exchanged
        .iter()
        .position(|(_, family)| family == "tenure")
        .expect("tenure");
    let second = exchanged
        .iter()
        .position(|(_, family)| family == "prefix")
        .expect("prefix");
    exchanged.swap(first, second);
    assert_ne!(modules(&exchanged), expected);
}
