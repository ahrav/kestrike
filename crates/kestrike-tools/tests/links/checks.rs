use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;

use kestrike_tools::json::Value;

use super::support::{ALL, MODEL, OUTSIDE, Tree, ended, lines, models_of, object, rows, string};

#[test]
fn sandbox_passes() {
    let mut tree = Tree::new("passes");
    tree.models("runner", &ALL);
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
    tree.model("fresh");
    tree.cases("runner-fresh", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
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
    tree.cases("runner", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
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
        tree.cases("runner", "Lifecycle.tla");
        tree.models("runner", &ALL[1..]);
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
    tree.models("runner", &ALL[1..]);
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
    tree.cases("runner", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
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
    tree.models("runner", &ALL);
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
    let done = rows(&mut data)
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
    tree.models("runner", &ALL);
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

#[test]
fn model_outside_tla() {
    let outside = super::support::Scratch::new("outside");
    let mut tree = Tree::new("outside-link");
    std::fs::copy(tree.path(MODEL), outside.0.join("Lifecycle.tla")).expect("the model copies");
    std::fs::remove_file(tree.path(MODEL)).expect("the model is removed");
    std::os::unix::fs::symlink(outside.0.join("Lifecycle.tla"), tree.path(MODEL))
        .expect("the link is made");
    tree.models("runner", &ALL[1..]);
    assert_eq!(tree.check(), lines(&[&format!("{MODEL}{OUTSIDE}")]));
    tree.asked();
    for model in [
        "docs/X.tla",
        "./tla/Lifecycle.tla",
        "tla//Lifecycle.tla",
        "tla/../tla/Lifecycle.tla",
    ] {
        let mut tree = Tree::new("outside");
        tree.enroll(string(model), false);
        tree.models("runner", &ALL);
        assert_eq!(
            tree.check(),
            lines(&[&format!("{model}{OUTSIDE}")]),
            "{model}"
        );
        tree.asked();
    }
}

fn runner_case(label: &str, runner: &str, expected: &[&str]) {
    let mut tree = Tree::new(label);
    tree.model("Lifecycle");
    tree.cases(runner, "Lifecycle.tla");
    tree.models(runner, &ALL[1..]);
    assert_eq!(tree.check(), lines(expected));
    tree.asked();
}

#[test]
fn runner_coverage_that_omits_an_action() {
    runner_case(
        "omits",
        "runner-omits",
        &[
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in tla/check.py",
        ],
    );
}

#[test]
fn runner_coverage_that_names_no_action() {
    runner_case(
        "ghost",
        "runner-ghost",
        &["tla/Lifecycle.tla: coverage name Ghost in tla/check.py is no action of Next"],
    );
}

#[test]
fn a_coverage_name_that_is_no_text_ends_the_check_at_the_cases_line() {
    let mut tree = Tree::new("number");
    tree.model("Lifecycle");
    tree.cases("runner-number", "Lifecycle.tla");
    assert_eq!(
        tree.check(),
        ended("tla/check.py cannot list its cases: a coverage name is a int")
    );
    tree.asked();
}

#[test]
fn coverage_of_a_violation_case_is_outside_the_union() {
    runner_case("violation", "runner-violation", &[]);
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
        assert_eq!(tree.check(), ended(&refusal), "{name}");
        tree.unstarted();
    }
    super::support::passing_control("empty-control");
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
            ended(
                "verification/models/links.json: tla/Lifecycle.tla is not enrolled for action rows"
            )
        );
        tree.unstarted();
    }
    super::support::passing_control("dropped-control");
}

#[test]
fn a_registry_breach_starts_no_child() {
    let tree = Tree::new("breach");
    let at = tree.index("Done");
    tree.change_row("Done", |rows, at| {
        object(&mut rows[at]).remove("note");
    });
    assert_eq!(
        tree.check(),
        ended(&format!(
            "verification/models/links.json: row {at} is not an object with ['kind', 'model', 'name', \
             'note'] among ['abstraction', 'anchors', 'kind', 'model', 'name', 'note']"
        ))
    );
    tree.unstarted();
    super::support::passing_control("breach-control");
}

#[test]
fn the_path_rule_reads_dots_and_surrogates_as_the_name_test_and_the_encoding_give_them() {
    use kestrike_tools::links::Outcome;
    use kestrike_tools::text::Text;
    let outside = |path: &Text| {
        Outcome::Refused(vec![kestrike_tools::text::Text::join(
            "",
            [path, &Text::from(OUTSIDE)],
        )])
    };
    let unread = |path: &Text, reason: &str| {
        Outcome::Ended(Text::join(
            "",
            [path, &Text::from(" cannot be read: "), &Text::from(reason)],
        ))
    };
    let high = super::support::text(&["tla/", ".tla"], 0xd800);
    let escaped = super::support::text(&["tla/", ".tla"], 0xdc80);
    let rows = [
        (Text::from("tla/."), outside(&Text::from("tla/."))),
        (Text::from("tla/"), outside(&Text::from("tla/"))),
        (
            Text::from("tla/.."),
            unread(&Text::from("tla/.."), "Is a directory (os error 21)"),
        ),
        (high.clone(), outside(&high)),
        (
            escaped.clone(),
            unread(&escaped, "No such file or directory (os error 2)"),
        ),
    ];
    for (path, expected) in rows {
        let mut tree = Tree::new("dots");
        tree.enroll(Value::String(path.clone()), false);
        tree.models("runner", &ALL);
        assert_eq!(tree.check(), expected, "{path:?}");
        tree.asked();
    }
}

#[test]
fn refusals_of_several_models_and_names_come_sorted() {
    let mut tree = Tree::new("sorted-rows");
    let mut data = tree.registry();
    rows(&mut data).retain(|row| match row {
        Value::Object(row) => !matches!(row.get("name"), Some(name) if ["CExpire", "CAbandon", "Admit"].iter().any(|gone| *name == string(gone))),
        _ => true,
    });
    tree.write_registry(&data);
    tree.models("runner", &ALL);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Identity.tla action Admit: the action has no row",
            "tla/Lifecycle.tla action CAbandon: the action has no row",
            "tla/Lifecycle.tla action CExpire: the action has no row",
        ])
    );
    tree.asked();
    runner_case(
        "sorted-coverage",
        "runner-omits-two",
        &[
            "tla/Lifecycle.tla: action CAbandon of Next is in no completing case's coverage in tla/check.py",
            "tla/Lifecycle.tla: action CExpire of Next is in no completing case's coverage in tla/check.py",
        ],
    );
}

#[test]
fn a_third_row_of_one_action_adds_no_line() {
    row_case(
        "thrice",
        "CBegin",
        |rows, at| {
            let row = rows[at].clone();
            rows.push(row.clone());
            rows.push(row);
        },
        &["tla/Lifecycle.tla action CBegin: two rows name this action"],
    );
}

#[test]
fn a_model_read_with_carriage_returns_asks_the_text_with_line_feeds() {
    let mut tree = Tree::new("crlf");
    let text = std::fs::read_to_string(tree.path(MODEL)).expect("the model reads");
    std::fs::write(tree.path(MODEL), text.replace('\n', "\r\n")).expect("the model is written");
    tree.models("runner", &ALL);
    assert_eq!(tree.check(), lines(&[]));
    tree.asked();
}

#[test]
fn literals_bounds_and_word_edges_of_next_read_as_their_rules_give() {
    let mut tree = Tree::new("edges");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        concat!(
            "    \\/ Done\n",
            "    \\/ ( [ ] )\n",
            "    \\/\t\n",
            "    \\/ (Done /\\ \"a\\\\\" # \"x\")\n",
            "    \\/ (Done /\\ \"a\n       b\" # \"x\")\n",
            "    \\/ (Done /\\ Next # Next)\n",
            "    \\/ (Done /\\ \"a\\\"b\" # \"x\")\n",
            "    \\/ (Done /\\ \"a\\\n       \" # \"x\")\n",
            "    \\/ (Done /\\ \\lorx = \\Ex)\n",
            "    \\/ (Done /\\ xUNCHANGED = UNCHANGEDx)\n",
            "    \\/ \\E k \\in S) : Done\n",
            "    \\/ \\Eé \\in S : Done\n",
            "    \\/ (Done /\\ éUNCHANGED)\n\nSpec ==",
        ),
    );
    tree.model("edges");
    tree.cases("runner", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
    assert_eq!(tree.check(), lines(&[]));
    tree.asked();
}

#[test]
fn an_action_named_only_in_a_disjunct_that_takes_a_step_stays_an_action() {
    let mut tree = Tree::new("step-only");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ (Done /\\ UNCHANGED <<c, o>>)\n\nSpec ==",
    );
    tree.model("step-only");
    tree.cases("runner", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: the disjunct '(Done /\\\\ UNCHANGED <<c, o>>)' of Next names no definition or takes a step of its own"
        ])
    );
    tree.asked();
}

#[test]
fn a_disjunct_of_braces_alone_is_asked_and_names_no_definition() {
    let mut tree = Tree::new("braces");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ Done\n    \\/ {}\n\nSpec ==",
    );
    tree.model("braces");
    tree.cases("runner", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: the disjunct '{}' of Next names no definition or takes a step of its own"
        ])
    );
    tree.asked();
}

#[test]
fn refusals_of_several_rows_come_in_file_order_and_each_row_takes_every_rule() {
    let mut tree = Tree::new("several-rows");
    tree.change_row("CSend", |rows, at| {
        let mut bogus = rows[at].clone();
        object(&mut bogus).insert("name", string("Bogus"));
        object(&mut bogus).remove("abstraction");
        let mut aardvark = rows[at].clone();
        object(&mut aardvark).insert("name", string("Aardvark"));
        rows.push(bogus.clone());
        rows.push(bogus);
        rows.push(aardvark);
    });
    tree.models("runner", &ALL);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla action Bogus: the row names no action of tla/Lifecycle.tla",
            "tla/Lifecycle.tla action Bogus: the row holds neither of an anchor and an abstraction text",
            "tla/Lifecycle.tla action Bogus: the row names no action of tla/Lifecycle.tla",
            "tla/Lifecycle.tla action Bogus: two rows name this action",
            "tla/Lifecycle.tla action Bogus: the row holds neither of an anchor and an abstraction text",
            "tla/Lifecycle.tla action Aardvark: the row names no action of tla/Lifecycle.tla",
        ])
    );
    tree.asked();
}

#[test]
fn refusals_of_one_model_come_in_the_order_of_its_rules_and_the_rows_follow() {
    let mut tree = Tree::new("several-rules");
    tree.edit(
        MODEL,
        "\\/ CExpire \\/ CAbandon \\/ CClose",
        "\\/ CExpire \\/ CClose",
    );
    tree.change_row("CClose", |rows, at| {
        rows.remove(at);
    });
    tree.model("removed");
    tree.cases("runner-omits", "Lifecycle.tla");
    tree.models("runner", &ALL[1..]);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in tla/check.py",
            "tla/Lifecycle.tla: coverage name CAbandon in tla/check.py is no action of Next",
            "tla/Lifecycle.tla action CAbandon: the row names no action of tla/Lifecycle.tla",
            "tla/Lifecycle.tla action CClose: the action has no row",
        ])
    );
    tree.asked();
}

#[test]
fn a_registry_with_two_breaches_ends_at_the_first_rule() {
    let tree = Tree::new("two-breaches");
    let mut data = tree.registry();
    models_of(&mut data).retain(|model| match model {
        Value::Object(model) => model.get("path") != Some(&string(MODEL)),
        _ => true,
    });
    object(&mut rows(&mut data)[0]).remove("note");
    tree.write_registry(&data);
    assert_eq!(
        tree.check(),
        ended("verification/models/links.json: tla/Lifecycle.tla is not enrolled for action rows")
    );
    tree.unstarted();
    super::support::passing_control("two-breaches-control");
}

#[test]
fn a_model_behind_a_looping_link_is_outside_the_tree() {
    for (target, passes) in [
        ("loop/../Real.tla", false),
        ("loop//", false),
        ("Real.tla", true),
    ] {
        let mut tree = Tree::new("model-loop");
        std::fs::rename(tree.path(MODEL), tree.path("tla/Real.tla")).expect("the model moves");
        std::os::unix::fs::symlink("loop", tree.path("tla/loop")).expect("the loop is made");
        let mut link = std::ffi::OsString::from(target);
        if target.ends_with('/') {
            link.push(tree.path("tla/Real.tla"));
        }
        std::os::unix::fs::symlink(link, tree.path(MODEL)).expect("the link is made");
        let refusal = format!("{MODEL}{OUTSIDE}");
        let expected: &[&str] = if passes { &[] } else { &[&refusal] };
        tree.models("runner", if passes { &ALL } else { &ALL[1..] });
        assert_eq!(tree.check(), lines(expected), "{target}");
        tree.asked();
    }
}

/// `check` compares each resolved path with the root as spelled. Under the tree's root spelled with
/// two leading slashes or with a `..` part, every model and every anchor is outside the tree. Three
/// leading slashes compare as one, and the tree passes under that root as under its resolved root.
#[test]
fn a_root_spelled_with_two_slashes_or_a_dot_dot_part_reads_every_path_as_outside() {
    for spelling in ["//", "..", "///"] {
        let mut tree = Tree::new("root-spelling");
        let resolved = tree.root.clone();
        tree.root = if spelling == ".." {
            resolved.join("../root")
        } else {
            let mut spelled = std::ffi::OsString::from(&spelling[1..]);
            spelled.push(&resolved);
            spelled.into()
        };
        assert_eq!(
            std::fs::canonicalize(&tree.root).expect("the spelled root resolves"),
            resolved,
            "{spelling}"
        );
        let anchor = |name: &str| {
            format!("{MODEL} action {name} anchor 0: docs/anchors.txt is no file of the tree")
        };
        let outside = [
            format!("{MODEL}{OUTSIDE}"),
            format!("tla/Identity.tla{OUTSIDE}"),
            format!("tla/Recovery.tla{OUTSIDE}"),
            anchor("CBegin"),
            anchor("CAbandon"),
        ];
        let expected: Vec<&str> = if spelling == "///" {
            tree.models("runner", &ALL);
            Vec::new()
        } else {
            outside.iter().map(String::as_str).collect()
        };
        assert_eq!(tree.check(), lines(&expected), "{spelling}");
        tree.asked();
    }
    super::support::passing_control("root-spelling-control");
}

/// The link's target names a missing directory and then `..`, so the cited name opens no file. Its
/// resolved path names `tla/Real.tla`, where `check` reads the model.
#[test]
fn a_model_link_through_a_missing_name_is_read_at_its_resolved_path() {
    let mut tree = Tree::new("model-missing");
    std::fs::rename(tree.path(MODEL), tree.path("tla/Real.tla")).expect("the model moves");
    std::os::unix::fs::symlink("missing/../Real.tla", tree.path(MODEL)).expect("the link is made");
    let by_name = std::fs::read(tree.path(MODEL)).expect_err("the cited name opens no file");
    assert_eq!(by_name.kind(), std::io::ErrorKind::NotFound);
    tree.models("runner", &ALL);
    assert_eq!(tree.check(), lines(&[]));
    tree.asked();
}

fn made_below(at: &OwnedFd, name: &str) -> OwnedFd {
    let name = CString::new(name).expect("a name holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives both calls, and `at` is open.
    let opened = unsafe {
        assert_eq!(libc::mkdirat(at.as_raw_fd(), name.as_ptr(), 0o700), 0);
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
        libc::openat(at.as_raw_fd(), name.as_ptr(), flags)
    };
    assert!(opened >= 0, "{}", std::io::Error::last_os_error());
    // SAFETY: `opened` is a descriptor that `openat` just returned and that nothing else owns.
    unsafe { OwnedFd::from_raw_fd(opened) }
}

fn linked_below(at: &OwnedFd, name: &str, target: &[u8]) {
    let name = CString::new(name).expect("a name holds no NUL");
    let target = CString::new(target).expect("a target holds no NUL");
    // SAFETY: both are NUL-terminated paths that outlive the call, and `at` is open.
    let made = unsafe { libc::symlinkat(target.as_ptr(), at.as_raw_fd(), name.as_ptr()) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

const NEXTLESS: &str = "---- MODULE Lifecycle ----\nInit == TRUE\n====\n";

/// The enrolled model links through six hops, each four directories down `tla/deep`, to `esc`, a
/// link out of the tree, and back up to a model that defines no `Next`. Under directory names of
/// 200 bytes `esc` stands past the system's limit on a path's length, so the walk keeps it as
/// written and the `..` parts cancel it: the resolved path stands in the tree, names no file, and
/// the read ends the check there. Under names of three bytes the walk follows `esc`, and the model
/// is outside the tree. In both arms the cited name opens the model outside the tree.
#[test]
fn a_model_link_through_a_link_too_deep_to_inspect_is_read_at_its_resolved_path() {
    for width in [200, 3] {
        let mut tree = Tree::new("model-deep");
        std::fs::rename(tree.path(MODEL), tree.path("tla/Real.tla")).expect("the model moves");
        let outside = tree.scratch.0.join("outside");
        let mut away = outside.clone();
        away.extend((0..25).map(|level| format!("o{level}")));
        std::fs::create_dir_all(&away).expect("the outside directories are made");
        std::fs::write(outside.join("Real.tla"), NEXTLESS).expect("the outside model is written");
        let name = "d".repeat(width);
        let tla = OwnedFd::from(std::fs::File::open(tree.path("tla")).expect("tla opens"));
        let mut levels = vec![made_below(&tla, "deep")];
        for _ in 0..24 {
            let below = made_below(levels.last().expect("a level"), &name);
            levels.push(below);
        }
        linked_below(&levels[24], "esc", away.as_os_str().as_bytes());
        let four = [name.as_str(); 4].join("/");
        let up = "../".repeat(25);
        linked_below(
            &levels[20],
            "hop5",
            format!("{four}/esc/{up}Real.tla").as_bytes(),
        );
        for hop in (1..5).rev() {
            let target = format!("{four}/hop{}", hop + 1);
            linked_below(&levels[4 * hop], &format!("hop{hop}"), target.as_bytes());
        }
        linked_below(&tla, "hop", format!("deep/{four}/hop1").as_bytes());
        linked_below(&tla, "Lifecycle.tla", b"hop");
        let by_name = std::fs::read_to_string(tree.path(MODEL)).expect("the cited name opens");
        assert_eq!(
            by_name, NEXTLESS,
            "{width}: the cited name leads out of the tree"
        );
        let expected = if width == 200 {
            ended(&format!(
                "{MODEL} cannot be read: No such file or directory (os error 2)"
            ))
        } else {
            tree.models("runner", &ALL[1..]);
            lines(&[&format!("{MODEL}{OUTSIDE}")])
        };
        assert_eq!(tree.check(), expected, "{width}");
        tree.asked();
    }
}

#[test]
fn a_model_that_links_to_itself_is_outside_the_tree() {
    let mut tree = Tree::new("self-link");
    std::os::unix::fs::symlink("Loop.tla", tree.path("tla/Loop.tla")).expect("the link is made");
    tree.enroll(string("tla/Loop.tla"), true);
    tree.models("runner", &ALL);
    assert_eq!(tree.check(), lines(&[&format!("tla/Loop.tla{OUTSIDE}")]));
    tree.asked();
}
