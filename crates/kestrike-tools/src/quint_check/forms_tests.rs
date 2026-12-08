//! Shared declarations bind the selected property, action count and scheduler to the same case.

use super::{Case, CaseFields, Command, Expected, forms::*};
use crate::fixtures::case::{grouped, module, turned};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[test]
fn family_templates_declare_the_exact_cases_in_recipe_order() {
    let f = |name: &str| CaseFields {
        family: "f".into(),
        ..CaseFields::new(name)
    };
    assert_eq!(
        typecheck("f").unwrap().fields(),
        &CaseFields {
            command: Command::Typecheck,
            ..f("f-typecheck")
        }
    );
    assert_eq!(
        safety("f").unwrap().fields(),
        &CaseFields {
            invariant: Some("safety".into()),
            ..f("f-safety")
        }
    );
    assert_eq!(
        reach("f", "seen").unwrap().fields(),
        &CaseFields {
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            extra: "  val unreached = not(seen)\n".into(),
            ..f("f-reach-seen")
        }
    );
    let recipe = ["seal", "drop", "check"];
    let cases = directed("f", "path", &recipe, "done").unwrap();
    let mut base = f("path");
    base.settings.insert("BOUND".into(), "3".into());
    base.recipe = recipe.map(String::from).to_vec();
    assert_eq!(
        cases[0].fields(),
        &CaseFields {
            invariant: Some("runSafety".into()),
            extra: "  val runSafety = safety and (turn == 3 implies (done))\n".into(),
            ..base.clone()
        }
    );
    assert_eq!(
        cases[1].fields(),
        &CaseFields {
            name: "path-reached".into(),
            invariant: Some("runWitness".into()),
            expected: Expected::Violation,
            extra: "  val runWitness = not(turn == 3 and (done))\n".into(),
            ..base
        }
    );
}

#[test]
fn an_instance_takes_its_main_name_bindings_and_scheduler_separately() {
    assert_eq!(grouped(Some(&[])), "");
    assert_eq!(turned(Some(&[])), "");
    let recipe = Some(["a", "b", "a"].as_slice());
    assert_eq!(
        grouped(recipe),
        "  action recipe = any {\n    all { Set(0, 2).contains(turn), a },\n    all { Set(1).contains(turn), b },\n  }\n"
    );
    assert_eq!(
        turned(recipe),
        "  action recipe = any {\n    all { turn == 0, a },\n    all { turn == 1, b },\n    all { turn == 2, a },\n  }\n"
    );
    assert_eq!(
        module("chosen", "model", "X = 7, Y = 8", "  val p = true\n"),
        "module chosen {\n  import model(X = 7, Y = 8).* from \"./model\"\n  val p = true\n}\n"
    );
}

#[test]
fn later_mutations_require_one_target_in_the_edited_model() {
    for (model, first, target, expected) in [
        ("a", "b", "b", Some("done")),
        ("ab", "b", "b", None),
        ("a", "b", "a", None),
    ] {
        let mut f = safety("board").unwrap().fields().clone();
        f.mutations = vec![("a".into(), first.into()), (target.into(), "done".into())];
        let result = mutate(&Case::try_from(f).unwrap(), model.into());
        match expected {
            Some(text) => assert_eq!(result.unwrap(), text),
            None => assert_eq!(
                result.unwrap_err().to_string(),
                "board-safety: mutation target is not unique"
            ),
        }
    }
}

#[test]
fn config_arguments_use_lexical_path_bytes() {
    for (dir, expected) in [
        (b".".as_slice(), b"tlc.json".as_slice()),
        (b"./out", b"out/tlc.json"),
        (b"a//b", b"a/b/tlc.json"),
        (b"a/./b", b"a/b/tlc.json"),
        (b"//a/../\xff", b"//a/../\xff/tlc.json"),
        (b"///a", b"/a/tlc.json"),
    ] {
        let argv = verify_argv(
            OsStr::new("q"),
            Path::new(OsStr::from_bytes(dir)),
            None,
            "m",
            "safe",
            None,
        );
        assert_eq!(argv[9], "--tlc-config");
        assert_eq!(argv[10].as_bytes(), expected);
    }
}

#[test]
fn family_argv_preserve_each_argument_and_its_order() {
    let q = OsStr::new("some quint");
    assert_eq!(
        typecheck_argv(q, "demo.qnt"),
        ["some quint", "typecheck", "demo.qnt"]
    );
    assert_eq!(
        replay_argv("suite::replay"),
        [
            "cargo",
            "test",
            "-p",
            "kestrike",
            "--lib",
            "--",
            "--ignored",
            "--exact",
            "suite::replay",
            "--nocapture"
        ]
    );
    let dir = Path::new("a b");
    let base = [
        "some quint",
        "verify",
        "case.qnt",
        "--main",
        "chosen",
        "--server-endpoint",
        "127.0.0.1:17",
        "--backend",
        "tlc",
        "--tlc-config",
        "a b/tlc.json",
        "--invariant",
        "safe",
    ];
    assert_eq!(verify_argv(q, dir, Some(17), "chosen", "safe", None), base);
    let mut directed = base.map(OsString::from).to_vec();
    directed[6] = "127.0.0.1:None".into();
    directed.extend(["--step".into(), "recipe".into()]);
    assert_eq!(
        verify_argv(q, dir, None, "chosen", "safe", Some("recipe")),
        directed
    );
}
