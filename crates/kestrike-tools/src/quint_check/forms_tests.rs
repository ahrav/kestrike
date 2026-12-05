//! These tests compare shared forms against recorded rows for three families: the allowance family's texts,
//! argv and case groups, the parked family's case groups with their reach settings, and the creation
//! family's replay argv.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::dispatch::Call;
use super::forms::{self, Run, Words};
use super::recorded_tests::{items, made, refusal, refusals, row, text, texts};
use super::session_tests::words;
use super::{Case, Command};
use crate::json::Value;

const ALLOWANCE: [(&str, &str); 2] = [("BOUND", "8"), ("T", "2")];
const CREATION_REPLAY: &str =
    "failover::reconcile_tests::creation_replay::generated_creation_traces_replay";

#[test]
fn each_family_text_row_gives_the_recorded_model_copy_and_instance_or_sentence() {
    let rows = refusals("family-texts");
    assert_eq!(rows.len(), 9);
    for (label, input, outcome) in rows {
        let [fields, model] = items(input) else {
            panic!("{input:?} is no text input");
        };
        let case = Case::new(made(fields)).expect("the case stands");
        let found = forms::mutate(&case, text(model)).map(|copy| {
            vec![
                copy,
                forms::case_text("allowanceCase", "allowance", &ALLOWANCE, &case),
            ]
        });
        match refusal(outcome) {
            Some(sentence) => {
                assert_eq!(found.map_err(|e| e.to_string()), Err(sentence), "{label}")
            }
            None => assert_eq!(found.ok(), Some(texts(outcome)), "{label}"),
        }
    }
}

fn family_argv(case: &Case, family: &str, port: Option<u16>) -> Result<Vec<OsString>, String> {
    let call = Call {
        quint: OsStr::new("quint"),
        directory: Path::new("/evidence"),
        port,
        witnesses: &[],
    };
    match (family, case.command) {
        ("creation", Command::Replay) => Ok(forms::replay(CREATION_REPLAY)),
        (_, Command::Typecheck) => Ok(forms::typecheck(call.quint, "allowance.qnt")),
        _ => forms::verify(case, &call, "allowanceCase").map_err(|e| e.to_string()),
    }
}

/// The runner writes the endpoint `127.0.0.1:None` without a port and ends at an argv that holds `None`
/// where a temporal case names no invariant; [`forms::verify`] returns an error for both.
#[test]
fn each_family_argv_row_gives_the_recorded_argv_and_no_argv_at_an_end() {
    let rows = refusals("family-argv");
    assert_eq!(rows.len(), 6);
    for (label, input, outcome) in rows {
        let [family, fields, port] = items(input) else {
            panic!("{input:?} is no argv input");
        };
        let case = Case::new(made(fields)).expect("the case stands");
        let port = (*port != Value::Null).then_some(9999);
        let found = family_argv(&case, &text(family), port);
        match label.as_str() {
            "verify-without-port" => {
                assert!(items(outcome).contains(&Value::String("127.0.0.1:None".into())));
                let sentence = format!("{}: a tlc case names no port for its argv", case.name);
                assert_eq!(found, Err(sentence));
            }
            "verify-temporal" => {
                assert!(items(outcome).contains(&Value::Null));
                let sentence = format!("{}: the case names no invariant for its argv", case.name);
                assert_eq!(found, Err(sentence));
            }
            _ => {
                let found = found.map(|argv| Value::Array(words(&argv)));
                assert_eq!(found.as_ref(), Ok(outcome), "{label}");
            }
        }
    }
}

fn runs(value: &Value) -> Vec<Run> {
    items(value)
        .iter()
        .map(|run| match items(run) {
            [name, recipe, outcome] => Run {
                name: text(name),
                recipe: texts(recipe),
                outcome: text(outcome),
            },
            other => panic!("{other:?} is no run"),
        })
        .collect()
}

#[test]
fn the_case_groups_give_the_recorded_rows_with_the_default_words_and_with_reach_settings() {
    let rows = refusals("groups");
    assert_eq!(rows.len(), 2);
    for (family, input, outcome) in rows {
        let [witnesses, declared] = items(input) else {
            panic!("{input:?} is no group input");
        };
        let words = match family.as_str() {
            "parked" => Words {
                reach_settings: vec![("BOUND".to_owned(), "12".to_owned())],
                ..Words::default()
            },
            _ => Words::default(),
        };
        let found = forms::groups(&family, &texts(witnesses), &runs(declared), &words)
            .expect("the groups stand");
        let found: Vec<_> = found.iter().map(|case| case.fields().clone()).collect();
        let recorded: Vec<_> = items(outcome).iter().map(row).collect();
        assert_eq!(found, recorded, "{family}");
        let plain = forms::groups(
            &family,
            &texts(witnesses),
            &runs(declared),
            &Words::default(),
        )
        .expect("the groups stand");
        assert_eq!(plain.len(), found.len());
        assert_eq!(
            family == "parked",
            plain.iter().map(Case::fields).ne(found.iter())
        );
    }
}

#[test]
fn the_case_groups_take_the_reach_expression_and_the_run_settings_as_given() {
    let reach = |witness: &str| format!("st.outcome != \"{witness}\"");
    let run_settings = |run: &Run| {
        vec![
            ("BOUND".to_owned(), run.recipe.len().to_string()),
            ("VOLUME".to_owned(), "315".to_owned()),
        ]
    };
    let words = Words {
        reach: &reach,
        run_settings: &run_settings,
        ..Words::default()
    };
    let run = Run {
        name: "escrow-run-a".to_owned(),
        recipe: vec!["place".to_owned()],
        outcome: "st.ok".to_owned(),
    };
    let cases =
        forms::groups("escrow", &["Placed".to_owned()], &[run], &words).expect("the groups stand");
    assert_eq!(cases.len(), 5);
    assert_eq!(
        cases[2].extra,
        "  val unreached = st.outcome != \"Placed\"\n"
    );
    for case in &cases[3..] {
        assert_eq!(case.settings[1], ("VOLUME".to_owned(), "315".to_owned()));
    }
}

#[test]
fn the_tlc_config_path_is_written_as_pathlib_writes_it() {
    for (directory, path) in [
        ("/evidence", "/evidence/tlc.json"),
        ("/evidence/", "/evidence/tlc.json"),
        ("a//b/./c", "a/b/c/tlc.json"),
        ("./a", "a/tlc.json"),
        (".", "tlc.json"),
        ("", "tlc.json"),
        ("//a", "//a/tlc.json"),
        ("///a", "/a/tlc.json"),
        ("a/..", "a/../tlc.json"),
    ] {
        assert_eq!(
            forms::tlc_config(Path::new(directory)),
            OsString::from(path),
            "{directory}"
        );
    }
}
