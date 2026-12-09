use std::fs;

use super::{definitions, kill_basis, module_lines};
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::tla_check::recorded_support::{replay, rows, text_of, value};
use crate::tla_check::{Case, violation};

#[test]
fn module_lines_match_the_recorded_spans() {
    let held = rows("kill_recorded.json", include_str!("kill_recorded.json"));
    assert_eq!(
        replay(
            &held,
            "module_lines",
            |row| row.result.clone(),
            |args| {
                let [module, origin] = args else {
                    panic!("unexpected arguments {args:?}")
                };
                Ok(value(&module_lines(
                    text_of(module),
                    &definitions(text_of(origin))?,
                )))
            }
        ),
        3
    );
}

#[test]
fn a_made_mutation_needs_a_unique_anchor_outside_init_and_an_unambiguous_graph() {
    let scratch = Scratch::new("kill-basis-made");
    fs::write(
        scratch.0.join("Small.cfg"),
        "SPECIFICATION Spec\nINVARIANT Safe\n",
    )
    .unwrap();
    fs::write(
        scratch.0.join("Small.tla"),
        concat!(
            "---- MODULE Small ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\n",
            "Act == x' = 1\nNext == Act\nSpec == Init /\\ [][Next]_vars\nSafe == x <= 1\n====\n"
        ),
    )
    .unwrap();
    let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
    case.expected = violation("Safe");
    case.mutation = Some(("x' = 1".into(), "x' = 2".into()));
    let found = kill_basis(&case, &scratch.0).unwrap();
    assert_eq!(found.get("definition"), Some(&value("Act")));
    for (name, expected) in [("references", "Safe"), ("actions", "Act")] {
        assert_eq!(found.get(name), Some(&Value::Array(vec![value(expected)])));
    }
    for (anchor, replacement, expected) in [
        (
            "absent",
            "x",
            "made: the mutation anchor occurs 0 times in Small.tla",
        ),
        (
            "x = 0",
            "x = 2",
            "made: the mutation edits Init, which Init reaches",
        ),
        (
            "x' = 1",
            "INSTANCE Small",
            "made: Small.tla instantiates a module, whose substitutions the kill rules do not follow",
        ),
        (
            "x' = 1\nNext ==",
            "x' = 2\nNext ==",
            "made: the mutation anchor spans the definitions ['Act', 'Next'] of Small.tla",
        ),
        (
            "MODULE Small",
            "MODULE Small",
            "made: the mutation anchor spans the definitions [] of Small.tla",
        ),
        (
            "x <= 1\n====",
            "x <= 2\n====",
            "made: the mutation anchor reaches module text of Small.tla outside Safe",
        ),
        (
            "x' = 1",
            "x' = 2\nExtra == TRUE",
            "made: the mutation changes definitions of Small.tla other than Act",
        ),
        (
            "Act == x' = 1",
            "Renamed == x' = 2",
            "made: the mutation changes definitions of Small.tla other than Act",
        ),
        (
            "Act == x' = 1",
            "    /\\ FALSE\nAct == x' = 2",
            "made: the mutation changes definitions of Small.tla other than Act",
        ),
        (
            "x' = 1",
            "x' = 2\nASSUME TRUE",
            "made: the mutation changes module text of Small.tla outside its definitions",
        ),
    ] {
        let mut changed = case.clone();
        changed.mutation = Some((anchor.into(), replacement.into()));
        assert_eq!(
            kill_basis(&changed, &scratch.0).unwrap_err().to_string(),
            expected
        );
    }
    let mut changed = case.clone();
    changed.extra = "CONSTANT Act <- Safe\n".into();
    assert_eq!(
        kill_basis(&changed, &scratch.0).unwrap_err().to_string(),
        "made: the configuration overrides ['Act'], which Small.tla defines"
    );
    changed.extra.clear();
    changed.spec = "Other".into();
    assert_eq!(
        kill_basis(&changed, &scratch.0).unwrap_err().to_string(),
        r"made: the specification Other is not Init /\ [][Next]_vars of Small.tla"
    );
    changed.spec = "Spec".into();
    changed.expected = violation("Missing");
    assert_eq!(
        kill_basis(&changed, &scratch.0).unwrap_err().to_string(),
        "made: Small.tla does not define Missing"
    );
    let path = scratch.0.join("Small.tla");
    let source = fs::read_to_string(&path).expect("the made model reads");
    fs::write(
        &path,
        source.replace(r"Spec == Init /\ [][Next]_vars", "Spec == Init"),
    )
    .expect("the alternate specification is written");
    assert_eq!(
        kill_basis(&case, &scratch.0).unwrap_err().to_string(),
        r"made: the specification Spec is not Init /\ [][Next]_vars of Small.tla"
    );
}

#[test]
fn a_refused_instance_skips_the_replacement_allocation() {
    let large = "z".repeat(8192);
    for (module, refuses) in [("A == INSTANCE B", true), ("A == \"INSTANCE\" B", false)] {
        let replace = |value| super::replacement_without_instances(module, "B", value);
        assert_eq!(replace("x").is_none(), refuses);
        let (small, short) = crate::heap::asked(|| replace("x"));
        let (big, long) = crate::heap::asked(|| replace(&large));
        assert_eq!(small.is_none(), refuses);
        assert_eq!(big.is_none(), refuses);
        if refuses {
            assert!(short.abs_diff(long) < large.len());
        } else {
            assert!(long > short);
        }
    }
}
