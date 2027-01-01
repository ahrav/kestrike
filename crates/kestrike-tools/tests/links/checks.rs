use kestrike_tools::json::{Object, Value};
use kestrike_tools::links::Outcome;

use super::support::{
    DEFINITIONS, MODEL, MODEL_PROBES, OUTSIDE, REGISTRY, Tree, abstraction_row, digest, ended,
    entry, lines, models_of, object, rows, string,
};

#[test]
fn sandbox_passes() {
    let tree = Tree::new("passes");
    assert_eq!(tree.check(), lines(&[]));
}

/// A definition emptied under its name models nothing of the item that its row cites. `Done` reaches `Finished` by
/// name, and the emptied helper moves its digest as an emptied action does.
#[test]
fn an_action_emptied_under_its_name_is_refused() {
    let vars = "vars == << stop , c , o >>";
    let emptied = [
        (
            "CBegin == c' = 1 /\\ UNCHANGED <<stop, o>>\n",
            "CBegin == TRUE\n",
            "CBegin",
            digest(&["CBegin == TRUE"]),
        ),
        (
            "Finished == stop\n",
            "Finished == TRUE\n",
            "Done",
            digest(&[
                "Done == ( Finished \\/ Held ) /\\ UNCHANGED vars",
                "Finished == TRUE",
                "Held == c > 0",
                vars,
            ]),
        ),
    ];
    for (old, new, action, current) in emptied {
        let tree = Tree::new("emptied");
        tree.edit(MODEL, old, new);
        let refusal = format!(
            "{DEFINITIONS}: {MODEL} {action}: its text, or one that it reaches by name, changed; read the old text \
             and the new one, then record the current digest {current}"
        );
        assert_eq!(tree.check(), lines(&[&refusal]));
    }
}

/// The outcome over the action `CExpire` written as `text`, where its entry records the digest of it as `recorded`.
fn rewritten(recorded: &str, text: &str) -> Outcome {
    let tree = Tree::new("rewritten");
    let old = "CExpire == stop' = TRUE /\\ UNCHANGED <<c, o>>\n";
    tree.edit(MODEL, old, recorded);
    tree.change_entries(|entries| {
        let entries = object(object(entries).get_mut(MODEL).expect("the model"));
        object(entries.get_mut("CExpire").expect("the action")).remove("digest");
    });
    let Outcome::Refused(refusals) = tree.check() else {
        panic!("an entry with no digest is refused");
    };
    let line = refusals[0].to_string();
    let named = format!("{DEFINITIONS}: {MODEL} CExpire: no entry records its digest; ");
    assert!(line.starts_with(&named), "{line}");
    let digest = line.rsplit(' ').next().expect("the digest ends it");
    tree.change_entries(|entries| {
        let entries = object(object(entries).get_mut(MODEL).expect("the model"));
        let entry = object(entries.get_mut("CExpire").expect("the action"));
        entry.insert("digest", string(digest));
    });
    assert_eq!(tree.check(), lines(&[]), "{recorded}");
    tree.edit(MODEL, recorded, text);
    tree.check()
}

/// Comments, blanks and a list laid out in other columns leave a definition what it was. The columns that nest a
/// list do not: with its bullet far to the right, `c' = c` joins what stands behind `ELSE` alone.
#[test]
fn a_digest_takes_the_nesting_of_a_list_and_none_of_its_layout() {
    let listed = "CExpire ==\n    /\\ stop' = TRUE\n    /\\ \\/ c = 1\n       \\/ c = 2\n    /\\ IF c = 1 THEN o' = 1 ELSE o' = 2\n    /\\ c' = c\n";
    let same = [
        "CExpire == (* a step *)\n\n        /\\ stop'   =   TRUE \\* ends it\n        /\\ \\/ c = 1\n           \\/ c = 2\n        /\\ IF c = 1\n              THEN o' = 1\n              ELSE o' = 2\n        /\\ c' = c\n",
        "CExpire == /\\ stop'=TRUE\n           /\\ \\/ c=1\n              \\/ c\n                 = 2\n           /\\ IF c=1 THEN o'=1 ELSE o'=2\n           /\\ c'=c\n",
    ];
    for text in same {
        assert_eq!(rewritten(listed, text), lines(&[]), "{text}");
    }
    let others = [
        (
            "    /\\ c' = c\n",
            "                                        /\\ c' = c\n",
        ),
        ("       \\/ c = 2\n", "    /\\ c = 2\n"),
        ("TRUE", "FALSE"),
        ("c = 2", "c = 12"),
        ("THEN o' = 1 ELSE o' = 2", "THEN o' = 2 ELSE o' = 1"),
    ];
    for (old, new) in others {
        let text = listed.replacen(old, new, 1);
        assert_ne!(text, listed, "premise");
        let Outcome::Refused(refusals) = rewritten(listed, &text) else {
            panic!("{text}");
        };
        let label = format!("{DEFINITIONS}: {MODEL} CExpire: its text, or one that it reaches by");
        let [refusal] = &refusals[..] else {
            panic!("{text}{refusals:?}");
        };
        assert!(refusal.to_string().starts_with(&label), "{text}{refusal}");
    }
}

/// An entry that was read names who read it, on which day and what he says, and behind a change of its definition the
/// digest that was. One that holds a part of a reading, another member, a digest that was with no reading, or its own
/// digest as the one that was is refused.
#[test]
fn an_entry_holds_a_whole_reading_or_none() {
    let was = "0".repeat(64);
    let whole = [
        ("reader", "a model of another maker"),
        ("read", "2027-01-01"),
        ("says", "The promise is the same."),
        ("was", &was),
    ];
    let read = |change: &dyn Fn(&mut Object)| {
        let tree = Tree::new("reading");
        tree.change_entries(|entries| {
            let entries = object(object(entries).get_mut(MODEL).expect("the model"));
            let entry = object(entries.get_mut("CBegin").expect("the action"));
            for (key, value) in whole {
                entry.insert(key, string(value));
            }
            change(entry);
        });
        tree.check()
    };
    assert_eq!(read(&|_| ()), lines(&[]));
    let first = read(&|entry| {
        entry.remove("was");
    });
    assert_eq!(first, lines(&[]), "a first reading");
    let refused = |reason: &str| {
        let line = format!("{DEFINITIONS}: {MODEL} CBegin: the entry{reason}");
        lines(&[&line])
    };
    let parts = " holds no whole reading: a reader, the day read and what he says, each a text beside the digest";
    for (key, _) in whole.into_iter().take(3) {
        let missing = read(&|entry| {
            entry.remove(key);
        });
        assert_eq!(missing, refused(parts), "{key}");
        let empty = read(&|entry| entry.insert(key, string(" ")));
        assert_eq!(empty, refused(parts), "{key}");
    }
    let alone = read(&|entry| {
        entry.remove("digest");
    });
    assert_eq!(alone, refused(parts));
    for day in ["1 January 2027", "2027-1-1", "2027-01-011"] {
        let other = read(&|entry| entry.insert("read", string(day)));
        let reason = "'s reading has no day in the form YYYY-MM-DD";
        assert_eq!(other, refused(reason), "{day}");
    }
    let another = " names no other digest that was, in 64 lowercase hex digits";
    let itself = read(&|entry| {
        let digest = entry.get("digest").expect("the digest").clone();
        entry.insert("was", digest);
    });
    assert_eq!(itself, refused(another));
    let short = read(&|entry| entry.insert("was", string("0")));
    assert_eq!(short, refused(another));
    let other = read(&|entry| entry.insert("file", string("f")));
    let reason = " holds a member beside its digests and the reading of it";
    assert_eq!(other, refused(reason));
    let short = read(&|entry| entry.insert("digest", string("0")));
    let reason = " holds a digest that is not 64 lowercase hex digits";
    assert_eq!(short, refused(reason));
}

/// A row whose words change while its entry stays would read as held, so the entry has their digest too. The digest of
/// a cited item is no word of its row: it moves with the code, and the check holds it to the item.
#[test]
fn a_row_whose_words_change_behind_its_entry_is_refused() {
    let tree = Tree::new("words");
    tree.edit(REGISTRY, "The case tree's row for CBegin.", "Other words.");
    let Outcome::Refused(refusals) = tree.check() else {
        panic!("the check reads the whole tree");
    };
    let [refusal] = &refusals[..] else {
        panic!("{refusals:?}");
    };
    let named = format!(
        "{DEFINITIONS}: {MODEL} CBegin: the words that cite it changed; hold them to the text, then record as words \
         the digest "
    );
    assert!(refusal.to_string().starts_with(&named), "{refusal}");
    tree.write_registry(&tree.registry());
    assert_eq!(tree.check(), lines(&[]), "the entry follows its row");
}

/// The entries stand in a file of their own, which has to be there, and each names an action of an enrolled model.
#[test]
fn entries_that_are_gone_or_name_nothing_are_refused() {
    let tree = Tree::new("entries");
    tree.change_entries(|entries| {
        let mut strange = object(entries).get(MODEL).expect("the model").clone();
        let begins = object(&mut strange)
            .get("CBegin")
            .expect("the action")
            .clone();
        object(object(entries).get_mut(MODEL).expect("the model")).insert("Absent", begins);
        object(entries).insert("tla/Absent.tla", Value::Object(Object::new()));
    });
    let refusals = [
        format!("{DEFINITIONS}: tla/Absent.tla: the model is not enrolled"),
        format!("{DEFINITIONS}: {MODEL} Absent: the entry names nothing that is cited"),
    ];
    assert_eq!(tree.check(), lines(&[&refusals[0], &refusals[1]]));
    std::fs::write(tree.path(DEFINITIONS), "[]").expect("the entries are written");
    let unread = format!("{DEFINITIONS} cannot be read: ");
    assert_eq!(tree.check(), ended(&(unread.clone() + "it is no object")));
    std::fs::write(tree.path(DEFINITIONS), r#"{"a": {}, "a": {}}"#).expect("they are written");
    let repeats = unread.clone() + "an object repeats a name";
    assert_eq!(tree.check(), ended(&repeats));
    std::fs::remove_file(tree.path(DEFINITIONS)).expect("the entries go");
    assert_eq!(
        tree.check(),
        ended(&(unread + "No such file or directory (os error 2)"))
    );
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
    tree.cases("runner-fresh", "Lifecycle.tla");
    assert_eq!(
        tree.check(),
        lines(&["tla/Lifecycle.tla action Fresh: the action has no row"])
    );
}

#[test]
fn quantifier_bounds_and_strings_name_no_action() {
    let tree = Tree::new("bounds");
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
    assert_eq!(tree.check(), lines(&[]));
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
    for (step, piece) in steps {
        let tree = Tree::new("disjunct");
        tree.edit(
            MODEL,
            "    \\/ Done\n\nSpec ==",
            &format!("    \\/ Done\n    {step}\n\nSpec =="),
        );
        let refusal = format!(
            "tla/Lifecycle.tla: the disjunct {piece} of Next names no definition or takes a step of its own"
        );
        assert_eq!(tree.check(), lines(&[&refusal]), "{step}");
    }
}

#[test]
fn quantifier_bound_that_never_ends() {
    let tree = Tree::new("never");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ Done\n    \\/ \\E k \\in {1\n\nSpec ==",
    );
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: a quantifier bound in Next reaches the end of Next without its ':'"
        ])
    );
}

#[test]
fn action_removed_from_next_keeps_its_definition() {
    let tree = Tree::new("removed");
    tree.edit(
        MODEL,
        "\\/ CExpire \\/ CAbandon \\/ CClose",
        "\\/ CExpire \\/ CClose",
    );
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: coverage name CAbandon in the TLC runner is no action of Next",
            "tla/Lifecycle.tla action CAbandon: the row names no action of tla/Lifecycle.tla",
        ])
    );
}

fn row_case(
    label: &str,
    name: &str,
    change: impl FnOnce(&mut Vec<Value>, usize),
    expected: &[&str],
) {
    let tree = Tree::new(label);
    tree.change_row(name, change);
    assert_eq!(tree.check(), lines(expected));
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
        "tla/NotEnrolled.fixture",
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
    let tree = Tree::new("moved");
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
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Recovery.tla action Done: the row names no action of tla/Recovery.tla",
            "tla/Identity.tla action Done: the action has no row",
        ])
    );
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
    let outside = super::support::scratch("outside");
    let tree = Tree::new("outside-link");
    std::fs::copy(tree.path(MODEL), outside.0.join("Lifecycle.tla")).expect("the model copies");
    std::fs::remove_file(tree.path(MODEL)).expect("the model is removed");
    std::os::unix::fs::symlink(outside.0.join("Lifecycle.tla"), tree.path(MODEL))
        .expect("the link is made");
    assert_eq!(tree.check(), lines(&[&format!("{MODEL}{OUTSIDE}")]));
    for model in [
        "docs/X.tla",
        "./tla/Lifecycle.tla",
        "tla//Lifecycle.tla",
        "tla/../tla/Lifecycle.tla",
        "quint/siblings.tla",
        "quint/.qnt",
        "quint/part/siblings.qnt",
    ] {
        let tree = Tree::new("outside");
        tree.enroll(string(model), false);
        assert_eq!(
            tree.check(),
            lines(&[&format!("{model}{OUTSIDE}")]),
            "{model}"
        );
    }
}

const SIBLINGS: &str = "quint/siblings.qnt";

fn quint_tree(label: &str, picks: &str) -> Tree {
    let tree = Tree::new(label);
    std::fs::create_dir(tree.path("quint")).expect("the directory is made");
    let defined = PICKS
        .split(", ")
        .map(|pick| format!("  action {pick} = true\n"));
    let model = format!(
        "module siblings {{\n{}  action step = any {{\n    nondet r = RANGES.oneOf()\n    any {{{picks}}}\n  }}\n}}\n",
        defined.collect::<String>()
    );
    std::fs::write(tree.path(SIBLINGS), model).expect("the model is written");
    tree.enroll(string(SIBLINGS), false);
    let mut data = tree.registry();
    for pick in PICKS.split(", ") {
        let action = pick.split('(').next().expect("a name");
        let row = abstraction_row(SIBLINGS, action);
        let written = format!("action {} = true", pick.replace("(r)", " ( r )"));
        tree.change_entries(|entries| entry(entries, &row, &[&written]));
        rows(&mut data).push(row);
    }
    tree.write_registry(&data);
    tree
}

const PICKS: &str = "start(r), submit(r), land(r), complete(r), hit(r), stop(r), poll(r), giveUp(r), \
                     overdue(r), outlived(r), lose, disable, keep, end, kill, connect";

#[test]
fn a_quint_model_s_step_its_family_s_reached_recipes_and_its_rows_name_the_same_actions() {
    assert_eq!(quint_tree("quint", PICKS).check(), lines(&[]));
    let added = quint_tree("quint-added", &format!("{PICKS}, fresh(r)"));
    assert_eq!(
        added.check(),
        lines(&[
            "quint/siblings.qnt: action fresh of step is in no reached recipe of the Quint runner",
            "quint/siblings.qnt action fresh: the action has no row",
        ])
    );
    let removed = quint_tree("quint-removed", &PICKS.replace(", keep", ""));
    assert_eq!(
        removed.check(),
        lines(&[
            "quint/siblings.qnt: recipe name keep in the Quint runner is no action of step",
            "quint/siblings.qnt action keep: the row names no action of quint/siblings.qnt",
        ])
    );
}

#[test]
fn a_quint_model_with_no_step_and_one_of_no_family_each_end_the_check() {
    let tree = quint_tree("quint-no-step", PICKS);
    tree.edit(SIBLINGS, "action step", "action walk");
    let refused =
        "'quint/siblings.qnt': the Quint runner refuses the model: the model has no `step` action";
    assert_eq!(tree.check(), ended(refused));
    let tree = quint_tree("quint-no-family", PICKS);
    std::fs::rename(tree.path(SIBLINGS), tree.path("quint/cousins.qnt")).expect("the model moves");
    tree.enroll(string("quint/cousins.qnt"), true);
    let refused = "'quint/cousins.qnt': the Quint runner refuses the model: cousins-typecheck: unknown family cousins";
    assert_eq!(tree.check(), ended(refused));
}

fn runner_case(label: &str, runner: &str, expected: &[&str]) {
    let mut tree = Tree::new(label);
    tree.cases(runner, "Lifecycle.tla");
    assert_eq!(tree.check(), lines(expected));
}

#[test]
fn runner_coverage_that_omits_an_action() {
    runner_case(
        "omits",
        "runner-omits",
        &[
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in the TLC runner",
        ],
    );
}

#[test]
fn runner_coverage_that_names_no_action() {
    runner_case(
        "ghost",
        "runner-ghost",
        &["tla/Lifecycle.tla: coverage name Ghost in the TLC runner is no action of Next"],
    );
}

#[test]
fn a_case_with_no_exit_status_ends_the_check_at_the_cases_line() {
    for target in ["Lifecycle.tla", "Identity.tla"] {
        let mut tree = Tree::new("unknown-status");
        let case = tree
            .runner_cases
            .iter_mut()
            .find(|case| case.target == target)
            .unwrap();
        case.expected = "unrecognized outcome".into();
        assert_eq!(
            tree.check(),
            ended(&format!(
                "'tla/{target}': TLC runner case 'made-0': no exit status opens the outcome 'unrecognized outcome'"
            ))
        );
        let model = tree.path(&format!("tla/{target}"));
        std::fs::write(model, b"Next == A\n").unwrap();
        assert_eq!(
            tree.check(),
            ended(&format!(
                "'tla/{target}': the TLC runner refuses the model: module line 'Next == A' precedes the module header"
            ))
        );
    }
}

#[test]
fn only_completed_safety_and_liveness_cases_contribute_coverage() {
    for (liveness, expected, completes) in [
        (false, "Error: Invariant Planted is violated.", false),
        (true, "Error: Temporal property Live was violated.", false),
        (false, "Model checking completed.", true),
        (true, "Model checking completed.", true),
    ] {
        let mut tree = Tree::new("completion-coverage");
        tree.cases("runner-omits", "Lifecycle.tla");
        let mut case = tree
            .runner_cases
            .iter()
            .find(|case| case.target == "Lifecycle.tla")
            .unwrap()
            .clone();
        case.name = "made-sole-coverage".into();
        case.coverage = vec!["CNicReturn".into()];
        case.expected = expected.into();
        case.liveness = liveness;
        tree.runner_cases.push(case);
        let missing = [
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in the TLC runner",
        ];
        assert_eq!(
            tree.check(),
            lines(if completes { &[] } else { &missing }),
            "{liveness}: {expected}"
        );
        if !completes {
            let mut later = tree.runner_cases.last().unwrap().clone();
            later.name = "made-later-coverage".into();
            later.expected = "Model checking completed.".into();
            tree.runner_cases.push(later);
            assert_eq!(
                tree.check(),
                lines(&[]),
                "the scan continues after {expected}"
            );
        }
    }
}

#[test]
fn only_a_completing_unmodified_case_covers_an_action() {
    let mut tree = Tree::new("mutated-coverage");
    tree.cases("runner-omits", "Lifecycle.tla");
    let mut case = tree
        .runner_cases
        .iter()
        .find(|case| case.target == "Lifecycle.tla")
        .unwrap()
        .clone();
    case.name = "made-mutated-coverage".into();
    case.coverage = vec!["CNicReturn".into()];
    let at = tree.runner_cases.len();
    tree.runner_cases.push(case);
    assert_eq!(tree.check(), lines(&[]));

    tree.runner_cases[at].mutation = Some(("TRUE".into(), "FALSE".into()));
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in the TLC runner",
        ])
    );
    tree.runner_cases[at].expected = "unknown mutation outcome".into();
    assert_eq!(
        tree.check(),
        ended(
            "'tla/Lifecycle.tla': TLC runner case 'made-mutated-coverage': no exit status opens the outcome 'unknown mutation outcome'"
        )
    );
}

#[test]
fn coverage_filters_by_target_before_reading_status_in_case_order() {
    let foreign = |label| {
        let mut tree = Tree::new(label);
        let mut case = tree.runner_cases[0].clone();
        case.target = "Unenrolled.fixture".into();
        case.expected = "unknown foreign status".into();
        tree.runner_cases.insert(0, case);
        tree
    };
    assert_eq!(foreign("unknown-foreign").check(), lines(&[]));
    let matching = |label| {
        let mut tree = foreign(label);
        let mut case = tree.runner_cases[1].clone();
        case.name = "z-invalid".into();
        case.expected = "z unknown status".into();
        let mut later = case.clone();
        later.name = "a-invalid".into();
        later.expected = "a unknown status".into();
        tree.runner_cases.splice(1..1, [case, later]);
        tree
    };
    assert_eq!(
        matching("status-order").check(),
        ended(
            "'tla/Lifecycle.tla': TLC runner case 'z-invalid': no exit status opens the outcome 'z unknown status'"
        )
    );
    let mut probes = 0;
    let stopped = matching("stop-before-status").check_with(&mut || {
        probes += 1;
        probes == 4
    });
    assert_eq!(stopped, Outcome::Stopped);
}

#[test]
fn a_definition_refusal_can_be_preempted_and_missing_next_skips_two_probes() {
    for stop in [false, true] {
        let tree = Tree::new("stop-before-definitions");
        std::fs::write(tree.path(MODEL), b"Next == A\n").unwrap();
        let mut probes = 0;
        let outcome = tree.check_with(&mut || {
            probes += 1;
            stop && probes == 2
        });
        let expected = if stop {
            Outcome::Stopped
        } else {
            ended(
                "'tla/Lifecycle.tla': the TLC runner refuses the model: module line 'Next == A' precedes the module header",
            )
        };
        assert_eq!(outcome, expected);
    }
    let tree = Tree::new("no-next-probes");
    tree.edit(MODEL, "\nNext ==\n", "\nAbsent ==\n");
    let mut probes = 0;
    let outcome = tree.check_with(&mut || {
        probes += 1;
        false
    });
    assert_eq!(
        outcome,
        lines(&["tla/Lifecycle.tla: the model defines no Next"])
    );
    assert_eq!(probes, MODEL_PROBES - 2);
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
    }
    super::support::passing_control("dropped-control");
}

#[test]
fn a_registry_breach_ends_the_check_before_the_probe_is_asked() {
    let tree = Tree::new("breach");
    let at = tree.index("Done");
    tree.change_row("Done", |rows, at| {
        object(&mut rows[at]).remove("note");
    });
    let line = format!(
        "verification/models/links.json: row {at} is not an object with ['kind', 'model', 'name', \
         'note'] among ['abstraction', 'anchors', 'kind', 'model', 'name', 'note']"
    );
    let mut calls = 0_usize;
    let outcome = tree.check_with(&mut || {
        calls += 1;
        true
    });
    assert_eq!((outcome, calls), (ended(&line), 0));
    let control = Tree::new("breach-control");
    let mut calls = 0_usize;
    let outcome = control.check_with(&mut || {
        calls += 1;
        true
    });
    assert_eq!((outcome, calls), (Outcome::Stopped, 1));
}

#[test]
fn the_path_rule_reads_dots_and_surrogates_as_the_name_test_and_the_encoding_give_them() {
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
        let tree = Tree::new("dots");
        tree.enroll(Value::String(path.clone()), false);
        assert_eq!(tree.check(), expected, "{path:?}");
    }
}

#[test]
fn refusals_of_several_models_and_names_come_sorted() {
    let tree = Tree::new("sorted-rows");
    let mut data = tree.registry();
    rows(&mut data).retain(|row| match row {
        Value::Object(row) => !matches!(row.get("name"), Some(name) if ["CExpire", "CAbandon", "Admit"].iter().any(|gone| *name == string(gone))),
        _ => true,
    });
    tree.write_registry(&data);
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Identity.tla action Admit: the action has no row",
            "tla/Lifecycle.tla action CAbandon: the action has no row",
            "tla/Lifecycle.tla action CExpire: the action has no row",
        ])
    );
    runner_case(
        "sorted-coverage",
        "runner-omits-two",
        &[
            "tla/Lifecycle.tla: action CAbandon of Next is in no completing case's coverage in the TLC runner",
            "tla/Lifecycle.tla: action CExpire of Next is in no completing case's coverage in the TLC runner",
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
    let tree = Tree::new("crlf");
    let text = std::fs::read_to_string(tree.path(MODEL)).expect("the model reads");
    std::fs::write(tree.path(MODEL), text.replace('\n', "\r\n")).expect("the model is written");
    assert_eq!(tree.check(), lines(&[]));
}

#[test]
fn literals_bounds_and_word_edges_of_next_read_as_their_rules_give() {
    let tree = Tree::new("edges");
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
    assert_eq!(tree.check(), lines(&[]));
}

#[test]
fn an_action_named_only_in_a_disjunct_that_takes_a_step_stays_an_action() {
    let tree = Tree::new("step-only");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ (Done /\\ UNCHANGED <<c, o>>)\n\nSpec ==",
    );
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: the disjunct '(Done /\\\\ UNCHANGED <<c, o>>)' of Next names no definition or takes a step of its own"
        ])
    );
}

#[test]
fn a_disjunct_of_braces_alone_is_asked_and_names_no_definition() {
    let tree = Tree::new("braces");
    tree.edit(
        MODEL,
        "    \\/ Done\n\nSpec ==",
        "    \\/ Done\n    \\/ {}\n\nSpec ==",
    );
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: the disjunct '{}' of Next names no definition or takes a step of its own"
        ])
    );
}

#[test]
fn refusals_of_several_rows_come_in_file_order_and_each_row_takes_every_rule() {
    let tree = Tree::new("several-rows");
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
    tree.cases("runner-omits", "Lifecycle.tla");
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla: action CNicReturn of Next is in no completing case's coverage in the TLC runner",
            "tla/Lifecycle.tla: coverage name CAbandon in the TLC runner is no action of Next",
            "tla/Lifecycle.tla action CAbandon: the row names no action of tla/Lifecycle.tla",
            "tla/Lifecycle.tla action CClose: the action has no row",
        ])
    );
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
    super::support::passing_control("two-breaches-control");
}

#[test]
fn a_model_behind_a_looping_link_is_outside_the_tree() {
    for (target, passes) in [
        ("loop/../Real.tla", false),
        ("loop//", false),
        ("Real.tla", true),
    ] {
        let tree = Tree::new("model-loop");
        std::fs::rename(tree.path(MODEL), tree.path("tla/Real.tla")).expect("the model moves");
        std::os::unix::fs::symlink("loop", tree.path("tla/loop")).expect("the loop is made");
        let mut link = std::ffi::OsString::from(target);
        if target.ends_with('/') {
            link.push(tree.path("tla/Real.tla"));
        }
        std::os::unix::fs::symlink(link, tree.path(MODEL)).expect("the link is made");
        let refusal = format!("{MODEL}{OUTSIDE}");
        let expected: &[&str] = if passes { &[] } else { &[&refusal] };
        assert_eq!(tree.check(), lines(expected), "{target}");
    }
}

/// `check` compares each resolved path with the root as spelled. Under the tree's root spelled with
/// two leading slashes or with a `..` part, every model and every anchor is outside the tree. Three
/// leading slashes compare as one, and the tree passes under that root as under its resolved root.
#[test]
fn a_root_spelled_with_two_slashes_or_a_dot_dot_part_reads_every_path_as_outside() {
    for spelling in ["//", "..", "///", "ancestor", "leaf"] {
        let mut tree = Tree::new("root-spelling");
        let resolved = tree.root.clone();
        tree.root = if spelling == ".." {
            resolved.join("../root")
        } else if spelling == "ancestor" {
            let parent = resolved.parent().unwrap();
            let alias = parent.join("branch-alias");
            std::os::unix::fs::symlink(parent, &alias).unwrap();
            alias.join(resolved.file_name().unwrap())
        } else if spelling == "leaf" {
            let alias = resolved.with_extension("alias");
            std::os::unix::fs::symlink(&resolved, &alias).unwrap();
            alias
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
            Vec::new()
        } else {
            outside.iter().map(String::as_str).collect()
        };
        assert_eq!(tree.check(), lines(&expected), "{spelling}");
    }
    super::support::passing_control("root-spelling-control");
}

/// The link's target names a missing directory and then `..`. Its resolved path names
/// `tla/Real.tla`, so the model passes the path rule, and the cited name opens no file, so the
/// model's read ends the check.
#[test]
fn a_model_link_through_a_missing_name_ends_the_check_at_its_read() {
    let tree = Tree::new("model-missing");
    std::fs::rename(tree.path(MODEL), tree.path("tla/Real.tla")).expect("the model moves");
    std::os::unix::fs::symlink("missing/../Real.tla", tree.path(MODEL)).expect("the link is made");
    let by_name = std::fs::read(tree.path(MODEL)).expect_err("the cited name opens no file");
    assert_eq!(by_name.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(
        tree.check(),
        ended(&format!(
            "{MODEL} cannot be read: No such file or directory (os error 2)"
        ))
    );
}

#[test]
fn a_model_that_links_to_itself_is_outside_the_tree() {
    let tree = Tree::new("self-link");
    std::os::unix::fs::symlink("Loop.tla", tree.path("tla/Loop.tla")).expect("the link is made");
    tree.enroll(string("tla/Loop.tla"), true);
    assert_eq!(tree.check(), lines(&[&format!("tla/Loop.tla{OUTSIDE}")]));
}

/// An absolute target of a model link counts as inside the tree only where its leading components
/// are the root's own, compared whole and in order, and no `..` component of it steps above the
/// root. The cases put the link at the model's name and behind one relative hop. `alias` is a link
/// beside the root that names the root, so its target reaches the tree's own file by another
/// spelling. `beside` is a directory whose path starts with the root's bytes and whose last
/// component is longer than the root's. `apart` shares the scratch directory alone. `parent`
/// spells the root, steps above it and comes back. Read by name, every target gives the model's
/// bytes, so the spelling alone decides each refusal.
#[test]
fn an_absolute_model_alias_spelled_outside_the_root_is_outside_the_tree() {
    use std::os::unix::fs::symlink;

    for (spelling, passes) in [
        ("root", true),
        ("alias", false),
        ("beside", false),
        ("apart", false),
        ("parent", false),
    ] {
        for hop in [false, true] {
            let tree = Tree::new("model-absolute-spelling");
            let real = tree.path("tla/Real.tla");
            std::fs::rename(tree.path(MODEL), &real).expect("the model moves");
            let model = std::fs::read(&real).expect("the model reads");
            let base = if spelling == "beside" {
                let mut longer = tree.root.clone().into_os_string();
                longer.push("-beside");
                assert!(!std::path::Path::new(&longer).starts_with(&tree.root));
                assert!(
                    longer
                        .as_encoded_bytes()
                        .starts_with(tree.root.as_os_str().as_encoded_bytes())
                );
                longer.into()
            } else {
                tree.scratch.0.join(spelling)
            };
            let target = match spelling {
                "root" => real,
                "parent" => tree.path("../root/tla/Real.tla"),
                "alias" => {
                    symlink(&tree.root, &base).expect("the alias of the root is made");
                    base.join("tla/Real.tla")
                }
                _ => {
                    std::fs::create_dir_all(base.join("tla")).expect("the directory is made");
                    std::fs::write(base.join("tla/Real.tla"), &model).expect("the copy is written");
                    base.join("tla/Real.tla")
                }
            };
            assert_eq!(
                std::fs::read(&target).expect("the target reads by name"),
                model,
                "{spelling}"
            );
            if hop {
                symlink(&target, tree.path("tla/Hop.tla")).expect("the absolute hop is made");
                symlink("Hop.tla", tree.path(MODEL)).expect("the relative hop is made");
            } else {
                symlink(&target, tree.path(MODEL)).expect("the link is made");
            }
            let refusal = format!("{MODEL}{OUTSIDE}");
            let expected: &[&str] = if passes { &[] } else { &[&refusal] };
            assert_eq!(tree.check(), lines(expected), "{spelling}, hop {hop}");
        }
    }
}
