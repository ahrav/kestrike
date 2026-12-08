use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::paths::tests::Scratch;
use crate::quint_check::DISPATCH;
use crate::text::newlines;

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn case(name: &str) -> Case {
    DISPATCH
        .cases(&source())
        .unwrap()
        .into_iter()
        .find(|c| c.fields().name == name)
        .unwrap()
}

fn argv(case: &Case) -> Result<Vec<OsString>, Refusal> {
    DISPATCH.command(
        case,
        OsStr::new("quint"),
        Path::new("/evidence"),
        Some(9999),
        None,
    )
}

const REPLAYS: [(&str, &str, &str); 3] = [
    ("detect-replay", FIXTURES, "detect"),
    ("route-replay", FIXTURES, "route"),
    (WITNESS_REPLAY, WITNESS_FIXTURES, "detect"),
];

#[test]
fn each_replay_declares_its_tables_and_counts_its_own_model_s_steps() {
    let mut shared = Vec::new();
    for family in ["detect", "route"] {
        shared.extend(fixture_recipes(family).into_iter().map(|row| (row, family)));
    }
    let witness: Vec<_> = witness_recipes()
        .into_iter()
        .map(|row| (row, "detect"))
        .collect();
    assert_eq!((shared.len(), witness.len()), (4, 32));
    for (name, directory, family) in REPLAYS {
        let declared = DISPATCH.replay_traces(&case(name)).unwrap().unwrap();
        assert_eq!((declared.directory(), declared.key()), (directory, "cores"));
        let rows = if name == WITNESS_REPLAY {
            &witness
        } else {
            &shared
        };
        assert_eq!(declared.traces().len(), rows.len());
        let mut steps = Vec::new();
        for (trace, ((row, recipe), model)) in declared.traces().iter().zip(rows) {
            assert_eq!(
                (trace.name(), trace.model()),
                (*row, format!("{model}.qnt").as_str())
            );
            let Some(Value::Array(recorded)) = trace.metadata().get("recipe") else {
                panic!("{row}: the declaration holds no recipe")
            };
            let recorded: Vec<_> = recorded
                .iter()
                .map(super::super::case_tests::text)
                .collect();
            assert_eq!(recorded, *recipe, "{row}");
            if model == &family {
                steps.push(Integer::from(recipe.len()));
            }
        }
        assert_eq!(
            DISPATCH.replay_steps(&case(name)).unwrap().unwrap(),
            steps,
            "{name}"
        );
    }
}

#[test]
fn each_replay_binds_the_committed_traces_and_gives_its_model_whole() {
    let tests = [
        "failover::detect_route_replay_tests::generated_detect_traces_replay",
        "failover::detect_route_replay_tests::generated_route_traces_replay",
        WITNESS_REPLAY_TEST,
    ];
    for ((name, _, family), test) in REPLAYS.into_iter().zip(tests) {
        let model = format!("{family}.qnt");
        let texts = DISPATCH.inputs(&case(name), &source()).unwrap();
        let whole = newlines(fs::read_to_string(source().join(&model)).unwrap());
        assert_eq!(
            (texts[0].0.as_str(), texts[0].1.as_str()),
            (model.as_str(), whole.as_str())
        );
        assert_eq!(texts[1].0, "case.qnt");
        assert_eq!(argv(&case(name)).unwrap(), forms::replay_argv(test));
    }
}

#[test]
fn a_drifted_committed_trace_refuses_the_replay() {
    for (name, directory, _) in REPLAYS {
        let top = Scratch::new("detect-route-drift");
        let copy = top.0.join(directory);
        fs::create_dir_all(&copy).unwrap();
        fs::create_dir(top.0.join("quint")).unwrap();
        for model in ["detect.qnt", "route.qnt"] {
            fs::copy(source().join(model), top.0.join("quint").join(model)).unwrap();
        }
        let committed = source().join("..").join(directory);
        let mut traces: Vec<_> = fs::read_dir(&committed)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        traces.sort();
        for trace in &traces {
            fs::copy(committed.join(trace), copy.join(trace)).unwrap();
        }
        let replay = case(name);
        assert!(
            DISPATCH.inputs(&replay, &top.0.join("quint")).is_ok(),
            "{name}"
        );
        let last = traces.last().unwrap().to_str().unwrap();
        let text = fs::read_to_string(copy.join(last)).unwrap();
        assert_eq!(text.matches(r#""recipe":["#).count(), 1);
        fs::write(
            copy.join(last),
            text.replace(r#""recipe":["#, r#""recipe":["retrack","#),
        )
        .unwrap();
        let stem = last.strip_suffix(".itf.json").unwrap();
        assert_eq!(
            DISPATCH
                .inputs(&replay, &top.0.join("quint"))
                .unwrap_err()
                .to_string(),
            format!("{stem}: fixture model, recipe or bounds drifted")
        );
    }
}

#[test]
fn every_case_gives_its_texts_and_argv_on_the_tree() {
    let cases = DISPATCH.cases(&source()).unwrap();
    let mut counts = [0, 0];
    for c in &cases {
        let f = c.fields();
        let Some(at) = ["detect", "route"]
            .iter()
            .position(|&family| family == f.family)
        else {
            continue;
        };
        counts[at] += 1;
        let texts = DISPATCH.inputs(c, &source()).unwrap();
        let model = newlines(fs::read_to_string(source().join(&texts[0].0)).unwrap());
        assert_eq!(texts[0].1 == model, f.mutations.is_empty(), "{}", f.name);
        let bound = f
            .settings
            .entries()
            .first()
            .map_or(BOUND, |(_, v)| v.as_str());
        let head = format!(
            "module coreCase {{\n  import {0}(BOUND = {bound}).* from \"./{0}\"\n",
            f.family
        );
        assert!(texts[1].1.starts_with(&head), "{}", f.name);
        assert_eq!(
            texts[1].1.contains("  action recipe = any {\n"),
            !f.recipe.is_empty()
        );
        let argv = argv(c).unwrap();
        let step = argv
            .iter()
            .position(|a| a == "--step")
            .map(|at| argv[at + 1].to_str().unwrap());
        match f.command {
            Command::Tlc if !f.recipe.is_empty() => assert_eq!(step, Some("recipe")),
            Command::Tlc if f.temporal.is_some() => {
                assert_eq!(step, Some(f.step.as_deref().unwrap_or("fixedStep")));
                assert_eq!(argv[argv.len() - 4], "--temporal");
            }
            Command::Tlc => assert_eq!(step, f.step.as_deref()),
            _ => assert_eq!(step, None),
        }
    }
    assert_eq!(counts, [56, 36]);
}

#[test]
fn a_case_with_no_property_a_repeated_target_or_an_unreadable_model_is_refused() {
    let made = |command, invariant: Option<&str>, mutations: &[(&str, &str)]| {
        Case::try_from(CaseFields {
            command,
            invariant: invariant.map(Into::into),
            mutations: pairs(mutations),
            ..fields("detect", "detect-stray".into())
        })
        .unwrap()
    };
    assert_eq!(
        argv(&made(Command::Simulate, None, &[]))
            .unwrap_err()
            .to_string(),
        "detect-stray: the detect command checks an invariant or a temporal property, and the case names neither"
    );
    let with = argv(&made(Command::Simulate, Some("safety"), &[])).unwrap();
    assert_eq!(with[with.len() - 2..], ["--invariant", "safety"]);
    let model = newlines(fs::read_to_string(source().join("detect.qnt")).unwrap());
    for (old, count) in [
        ("val safety =", 1),
        ("turn", 2),
        ("absent from the model", 0),
    ] {
        assert_eq!(model.matches(old).count().min(2), count, "{old}");
        let got = DISPATCH.inputs(
            &made(Command::Tlc, Some("safety"), &[(old, "x")]),
            &source(),
        );
        match count {
            1 => assert_eq!(got.unwrap()[0].1, model.replacen(old, "x", 1)),
            _ => assert_eq!(
                got.unwrap_err().to_string(),
                "detect-stray: mutation target is not unique"
            ),
        }
    }
    let dir = Scratch::new("detect-route-model");
    let path = dir.0.join("detect.qnt");
    let safety = made(Command::Tlc, Some("safety"), &[]);
    let missing = DISPATCH.inputs(&safety, &dir.0).unwrap_err().to_string();
    assert!(
        missing.starts_with(&format!("{}: ", path.display())),
        "{missing}"
    );
    fs::write(&path, [b'a', 0xff]).unwrap();
    let invalid = DISPATCH.inputs(&safety, &dir.0).unwrap_err().to_string();
    assert_eq!(
        invalid,
        format!("{}: stream did not contain valid UTF-8", path.display())
    );
}
