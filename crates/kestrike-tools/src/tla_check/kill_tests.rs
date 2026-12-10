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
fn made_identity_edits_match_the_recorded_span_and_confinement_refusals() {
    use std::io::Write;

    let scratch = Scratch::new("kill-basis-identity");
    fs::File::create_new(scratch.0.join("Identity.cfg"))
        .unwrap()
        .write_all(b"SPECIFICATION Spec\nINVARIANT Safe\n")
        .unwrap();
    fs::File::create_new(scratch.0.join("Identity.tla"))
        .unwrap()
        .write_all(
            br"---- MODULE Identity ----
Free == 0
VARIABLE x
vars == <<x>>
Init == x = 0
Live == {x}
Held(p) == p \in Live
Room(p) == Held(p)
Admit == x' = IF Room(2) THEN 2 ELSE 1
Next == Admit
Spec == Init /\ [][Next]_vars
Safe == x \in {0, 1}
====
",
        )
        .unwrap();
    let mut case = Case::new(
        "admit-over-share",
        "Identity.cfg",
        "Identity",
        "Identity.tla",
        &[],
    );
    case.expected = violation("Safe");
    let room = "Room(p) == Held(p)";
    case.mutation = Some((room.into(), "Room(p) == TRUE".into()));
    let admitted = kill_basis(&case, &scratch.0).unwrap();
    assert_eq!(admitted.get("definition"), Some(&value("Room")));
    assert_eq!(
        admitted.get("actions"),
        Some(&Value::Array(vec![value("Admit")]))
    );

    for (anchor, replacement, reason) in [
        (
            "Live == {x}\nHeld(p) ==",
            "Live == {}\nHeld(p) ==",
            "the mutation anchor spans the definitions ['Live', 'Held'] of Identity.tla",
        ),
        (
            "MODULE Identity ",
            "MODULE Identity ",
            "the mutation anchor spans the definitions [] of Identity.tla",
        ),
        (
            "Free == 0\nVARIABLE",
            "Free == 1\nVARIABLE",
            "the mutation anchor reaches module text of Identity.tla outside Free",
        ),
        (
            "\nFree == 0",
            "\nFree == 1",
            "the mutation anchor reaches module text of Identity.tla outside Free",
        ),
        (
            room,
            "    /\\ FALSE\nRoom(p) == Held(p)",
            "the mutation changes definitions of Identity.tla other than Room",
        ),
        (
            room,
            "SpareRoom(p) == Held(p)",
            "the mutation changes definitions of Identity.tla other than Room",
        ),
        (
            room,
            "Room(p) == TRUE\nExtra == TRUE",
            "the mutation changes definitions of Identity.tla other than Room",
        ),
        (
            room,
            "Room(p) == TRUE\nASSUME TRUE",
            "the mutation changes module text of Identity.tla outside its definitions",
        ),
    ] {
        case.mutation = Some((anchor.into(), replacement.into()));
        assert_eq!(
            kill_basis(&case, &scratch.0).map_err(|error| match error {
                crate::tla_check::Error::Refused(reason) => reason.to_string(),
                other => panic!("expected an edit refusal, got {other:?}"),
            }),
            Err(format!("admit-over-share: {reason}")),
            "{anchor:?} -> {replacement:?}"
        );
    }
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
