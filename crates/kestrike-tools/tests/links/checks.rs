use kestrike_tools::json::Value;

use super::support::{MODEL, Tree, lines, runner, string};

const ALL: [&str; 3] = ["Lifecycle", "Identity", "Recovery"];

fn object(value: &mut Value) -> &mut kestrike_tools::json::Object {
    match value {
        Value::Object(object) => object,
        _ => panic!("an object"),
    }
}

#[test]
fn sandbox_passes() {
    let mut tree = Tree::new("passes");
    tree.models(&runner(), &ALL);
    assert_eq!(tree.check(), lines(&[]));
    tree.asked();
}

#[test]
fn new_next_disjunct_without_a_row() {
    let mut tree = Tree::new("fresh");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ Done \\/ Fresh\n\nSpec ==",
    );
    tree.edit(
        MODEL,
        "Done == (Finished",
        "Fresh == UNCHANGED vars\nDone == (Finished",
    );
    let mut cases = runner();
    cases[1].coverage.push("Fresh");
    tree.model("fresh");
    tree.cases(&cases, "Lifecycle.tla");
    tree.models(&cases, &ALL[1..]);
    assert_eq!(
        tree.check(),
        lines(&["tla/Lifecycle.tla action Fresh: the action has no row"])
    );
    tree.asked();
}

#[test]
fn quantifier_bounds_and_strings_name_no_action() {
    let mut tree = Tree::new("bounds");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        concat!(
            "    \\/ \\E k \\in {j \\in Lim : j < Cap} : Done\n",
            "    \\/ \\A k \\in All,\n           m \\in All : \\E n \\in All : Done\n",
            "    \\/ \\E k \\in {j \\in Lim : \\E q \\in All : q < Cap} : Done\n",
            "    \\/ \\E t \\in [a : Lim] : Done\n",
            "    \\/ \\E k \\in DOMAIN <<CHOOSE x \\in All : x < Cap>> : Done\n",
            "    \\/ \\E k \\in (CHOOSE s \\in {All, Lim} : Cap \\notin s) : Done\n",
            "    \\/ (Done /\\ \"Held\" # \"x\")\n\nSpec ==",
        ),
    );
    tree.edit(
        MODEL,
        "Done == (Finished",
        "Lim == {1}\nCap == 2\nAll == {1}\nDone == (Finished",
    );
    tree.model("bounds");
    tree.cases(&runner(), "Lifecycle.tla");
    tree.models(&runner(), &ALL[1..]);
    assert_eq!(tree.check(), lines(&[]));
    tree.asked();
}

#[test]
fn next_disjunct_that_names_no_definition() {
    let steps = [
        (
            "\\/ (stop' = stop /\\ UNCHANGED <<c, o>>)",
            "\"(stop' = stop /\\\\ UNCHANGED <<c, o>>)\"",
        ),
        (
            "\\/ LET k == 1 IN stop' = stop /\\ UNCHANGED <<c, o>>",
            "\"LET k == 1 IN stop' = stop /\\\\ UNCHANGED <<c, o>>\"",
        ),
        ("\\/ (1 = 1)", "'(1 = 1)'"),
        (
            "\\lor (Done /\\ UNCHANGED <<c, o>>)",
            "'(Done /\\\\ UNCHANGED <<c, o>>)'",
        ),
        (
            "∨ (ENABLED Done /\\ stop' = stop)",
            "\"(ENABLED Done /\\\\ stop' = stop)\"",
        ),
        ("\\/ \\E k \\in Credited : (k = k)", "'(k = k)'"),
    ];
    for (at, (step, piece)) in steps.into_iter().enumerate() {
        let mut tree = Tree::new("disjunct");
        tree.edit(
            MODEL,
            "    \\/ Done\n\nSpec ==",
            &format!("    \\/ Done\n    {step}\n\nSpec =="),
        );
        tree.model(&format!("disjunct-{at}"));
        tree.cases(&runner(), "Lifecycle.tla");
        tree.models(&runner(), &ALL[1..]);
        let refusal = format!(
            "tla/Lifecycle.tla: the disjunct {piece} of Next names no definition or takes a step of its own"
        );
        assert_eq!(tree.check(), lines(&[&refusal]), "{step}");
        tree.asked();
    }
}

#[test]
fn quantifier_bound_that_never_ends() {
    let mut tree = Tree::new("never");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ Done\n    \\/ \\E k \\in {1\n\nSpec ==",
    );
    tree.model("never-ends");
    tree.models(&runner(), &ALL[1..]);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: a quantifier bound in Next reaches the end of Next without its ':'"
        ])
    );
    tree.asked();
}

#[test]
fn action_removed_from_next_keeps_its_definition() {
    let mut tree = Tree::new("removed");
    tree.edit(
        MODEL,
        "\\/ CExpire \\/ CAbandon \\/ CClose",
        "\\/ CExpire \\/ CClose",
    );
    tree.model("removed");
    tree.cases(&runner(), "Lifecycle.tla");
    tree.models(&runner(), &ALL[1..]);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: coverage name CAbandon in tla/check.py is no action of Next",
            "tla/Lifecycle.tla action CAbandon: the row names no action of tla/Lifecycle.tla",
        ])
    );
    tree.asked();
}

fn row_case(
    label: &str,
    name: &str,
    change: impl FnOnce(&mut Vec<Value>, usize),
    expected: &[&str],
) {
    let mut tree = Tree::new(label);
    tree.change_row(name, change);
    tree.models(&runner(), &ALL);
    assert_eq!(tree.check(), lines(expected));
    tree.asked();
}

#[test]
fn two_rows_for_one_action() {
    row_case(
        "twice",
        "CBegin",
        |rows, at| rows.push(rows[at].clone()),
        &["tla/Lifecycle.tla action CBegin: two rows name this action"],
    );
}

#[test]
fn row_without_anchor_or_abstraction() {
    row_case(
        "neither",
        "CBegin",
        |rows, at| {
            object(&mut rows[at]).remove("anchors");
        },
        &[
            "tla/Lifecycle.tla action CBegin: the row holds neither of an anchor and an abstraction text",
        ],
    );
}

#[test]
fn row_with_anchor_and_abstraction() {
    row_case(
        "both",
        "CBegin",
        |rows, at| object(&mut rows[at]).insert("abstraction", string("no code site")),
        &[
            "tla/Lifecycle.tla action CBegin: the row holds both of an anchor and an abstraction text",
        ],
    );
}

#[test]
fn row_for_an_unknown_action() {
    row_case(
        "unknown",
        "Done",
        |rows, at| {
            let mut row = rows[at].clone();
            object(&mut row).insert("name", string("Bogus"));
            rows.push(row);
        },
        &["tla/Lifecycle.tla action Bogus: the row names no action of tla/Lifecycle.tla"],
    );
}

#[test]
fn row_of_a_model_that_is_not_enrolled() {
    for model in [
        "tla/NotEnrolled.tla",
        "tla//Lifecycle.tla",
        "./tla/Lifecycle.tla",
    ] {
        let refusal = format!("{model} action Planted: the row's model is not enrolled");
        row_case(
            "unenrolled",
            "Done",
            |rows, at| {
                let mut row = rows[at].clone();
                object(&mut row).insert("model", string(model));
                object(&mut row).insert("name", string("Planted"));
                rows.push(row);
            },
            &[&refusal],
        );
    }
}

#[test]
fn rows_are_matched_to_actions_of_their_own_model() {
    let mut tree = Tree::new("moved");
    let mut data = tree.registry();
    let rows = match object(&mut data).get_mut("rows") {
        Some(Value::Array(rows)) => rows,
        _ => panic!("the registry holds rows"),
    };
    let done = rows
        .iter_mut()
        .find(|row| match row {
            Value::Object(row) => {
                row.get("model") == Some(&string("tla/Identity.tla"))
                    && row.get("name") == Some(&string("Done"))
            }
            _ => false,
        })
        .expect("Identity's Done row stands");
    object(done).insert("model", string("tla/Recovery.tla"));
    tree.write_registry(&data);
    tree.models(&runner(), &ALL);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Recovery.tla action Done: the row names no action of tla/Recovery.tla",
            "tla/Identity.tla action Done: the action has no row",
        ])
    );
    tree.asked();
}

#[test]
fn row_of_a_kind_the_model_does_not_enroll() {
    row_case(
        "kind",
        "Done",
        |rows, at| {
            let mut row = rows[at].clone();
            object(&mut row).insert("kind", string("no-such-kind"));
            object(&mut row).insert("name", string("c"));
            rows.push(row);
        },
        &["tla/Lifecycle.tla no-such-kind c: tla/Lifecycle.tla does not enroll no-such-kind rows"],
    );
}

const OUTSIDE: &str = ": an enrolled model must be named tla/<file> and lie in tla/ of the tree, where tla/check.py reads its models";

#[test]
fn model_outside_tla() {
    let outside = super::support::Scratch::new("outside");
    let mut tree = Tree::new("outside-link");
    std::fs::copy(tree.path(MODEL), outside.0.join("Lifecycle.tla")).expect("the model copies");
    std::fs::remove_file(tree.path(MODEL)).expect("the model is removed");
    std::os::unix::fs::symlink(outside.0.join("Lifecycle.tla"), tree.path(MODEL))
        .expect("the link is made");
    tree.models(&runner(), &ALL[1..]);
    assert_eq!(tree.check(), lines(&[&format!("{MODEL}{OUTSIDE}")]));
    tree.asked();
    for model in [
        "docs/X.tla",
        "./tla/Lifecycle.tla",
        "tla//Lifecycle.tla",
        "tla/../tla/Lifecycle.tla",
    ] {
        let mut tree = Tree::new("outside");
        let mut data = tree.registry();
        match object(&mut data).get_mut("models") {
            Some(Value::Array(models)) => {
                let mut enrolled = kestrike_tools::json::Object::new();
                enrolled.insert("path", string(model));
                enrolled.insert("kinds", Value::Array(vec![string("action")]));
                models.push(Value::Object(enrolled));
            }
            _ => panic!("the registry holds models"),
        }
        tree.write_registry(&data);
        tree.models(&runner(), &ALL);
        assert_eq!(
            tree.check(),
            lines(&[&format!("{model}{OUTSIDE}")]),
            "{model}"
        );
        tree.asked();
    }
}

fn runner_case(
    label: &str,
    change: impl FnOnce(&mut Vec<super::support::Case>),
    expected: &[&str],
) {
    let mut tree = Tree::new(label);
    let mut cases = runner();
    change(&mut cases);
    tree.models(&cases, &ALL);
    assert_eq!(tree.check(), lines(expected));
    tree.asked();
}

#[test]
fn runner_coverage_that_omits_an_action() {
    runner_case(
        "omits",
        |cases| cases[0].coverage.retain(|action| *action != "CNicReturn"),
        &[
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in tla/check.py",
        ],
    );
}

#[test]
fn runner_coverage_that_names_no_action() {
    runner_case(
        "ghost",
        |cases| cases[2].coverage.push("Ghost"),
        &["tla/Lifecycle.tla: coverage name Ghost in tla/check.py is no action of Next"],
    );
}

#[test]
fn coverage_of_a_violation_case_is_outside_the_union() {
    runner_case(
        "violation",
        |cases| {
            let ghost = super::support::Case {
                target: "Lifecycle.tla",
                completes: false,
                coverage: vec!["Ghost"],
            };
            cases.insert(1, ghost);
        },
        &[],
    );
}

#[test]
fn empty_anchor_list() {
    for name in ["CAbandon", "Done"] {
        let tree = Tree::new("empty");
        tree.change_row(name, |rows, at| {
            object(&mut rows[at]).insert("anchors", Value::Array(Vec::new()))
        });
        let refusal = format!(
            "verification/models/links.json: row {} (tla/Lifecycle.tla action {name}) anchors are not a non-empty list",
            tree.index(name)
        );
        assert_eq!(tree.check(), super::support::ended(&refusal), "{name}");
        tree.unstarted();
    }
}

#[test]
fn registry_that_drops_the_lifecycle_enrollment() {
    let identity = {
        let mut enrolled = kestrike_tools::json::Object::new();
        enrolled.insert("path", string("tla/Identity.tla"));
        enrolled.insert("kinds", Value::Array(vec![string("action")]));
        Value::Object(enrolled)
    };
    for models in [Vec::new(), vec![identity]] {
        let tree = Tree::new("dropped");
        let mut data = kestrike_tools::json::Object::new();
        data.insert("models", Value::Array(models));
        data.insert("rows", Value::Array(Vec::new()));
        tree.write_registry(&Value::Object(data));
        assert_eq!(
            tree.check(),
            super::support::ended(
                "verification/models/links.json: tla/Lifecycle.tla is not enrolled for action rows"
            )
        );
        tree.unstarted();
    }
}

#[test]
fn a_registry_breach_starts_no_child() {
    let tree = Tree::new("breach");
    tree.change_row("Done", |rows, at| {
        object(&mut rows[at]).remove("note");
    });
    assert!(matches!(
        tree.check(),
        kestrike_tools::links::Outcome::Ended(_)
    ));
    tree.unstarted();
    let mut control = Tree::new("breach-control");
    control.models(&runner(), &ALL);
    assert_eq!(control.check(), lines(&[]));
    control.asked();
}
