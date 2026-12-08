//! The selection command reads the change from the merge base with HEAD.

use kestrike_tools::json::{self, Value};

use super::fixture::{Plants, SOURCE, STORE, store, updated};
use crate::rust_lane::scan::string;

const WHOLE: &str = "run: bash scripts/rust-lane.sh plants";
const NOT_DUE: &str = "not due: base...HEAD changes no plant, no file a plant names, no file of the runner or its self-tests, and not Cargo.lock";

fn named(ids: &str) -> String {
    format!("{WHOLE} {ids}")
}

#[test]
fn plants_due_takes_a_removed_proof_file_as_the_merge_base_held_it() {
    for declaration_removed in [false, true] {
        let f = Plants::new(&store(), false);
        change(&f);
        if declaration_removed {
            f.write(&format!("{SOURCE}/mod.rs"), "mod owner;\n");
        }
        f.remove(&format!("{SOURCE}/serve_tests.rs"));
        f.commit("the change");
        expect(
            &f,
            &["base"],
            &[
                format!("due, plant r01-caught: {SOURCE}/serve_tests.rs"),
                named("r01-caught"),
            ],
        );
    }
}

#[test]
fn plants_due_selects_a_plant_whose_proof_a_changed_declaration_moves_or_cuts_off() {
    let moved = format!("{SOURCE}/owner.rs");
    for (declaration, now) in [
        ("mod owner;\n", "none"),
        (
            "#[path = \"owner.rs\"]\nmod serve_tests;\nmod owner;\n",
            moved.as_str(),
        ),
    ] {
        let f = Plants::new(&store(), false);
        change(&f);
        f.write(&format!("{SOURCE}/mod.rs"), declaration);
        f.commit("the change");
        expect(
            &f,
            &["base"],
            &[
                format!(
                    "due, plant r01-caught: the proof's file was {SOURCE}/serve_tests.rs and is {now}"
                ),
                named("r01-caught"),
            ],
        );
    }
}

#[test]
fn plants_due_quotes_each_plant_s_name_for_the_shell() {
    let odd = "r 13;touch x";
    let mut records = store();
    records.insert(
        odd,
        updated(
            &records["r02-missed"],
            &[
                ("id", string(odd)),
                ("files", Value::Array(vec![string("crates/a/src/odd.rs")])),
            ],
        ),
    );
    let f = Plants::new(&records, false);
    change(&f);
    for path in ["crates/a/src/odd.rs", "crates/a/src/owner.rs"] {
        f.write(path, "changed\n");
    }
    f.commit("the change");
    expect(
        &f,
        &["base"],
        &[
            format!("due, plant {odd}: crates/a/src/odd.rs"),
            "due, plant r02-missed: crates/a/src/owner.rs".into(),
            named("'r 13;touch x' r02-missed"),
        ],
    );
}

fn expect(f: &Plants, base: &[&str], lines: &[impl AsRef<str>]) {
    let step = f.due(base);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(
        step.stdout.lines().collect::<Vec<_>>(),
        lines.iter().map(AsRef::as_ref).collect::<Vec<_>>(),
        "{step:?}"
    );
}

fn change(f: &Plants) {
    f.git(&["checkout", "--quiet", "-b", "change"]);
}

#[test]
fn plants_due_takes_the_whole_store_for_a_changed_path_of_fewer_than_four_parts_under_it() {
    let record = json::text(&updated(
        &store()["r02-missed"],
        &[("id", string("r03-new"))],
    ));
    let readme = "verification/plants/README.md";
    let plant = "verification/plants/r03-new";
    let rows = [
        (
            &[][..],
            STORE,
            &[(STORE, "no directory\n")][..],
            vec![format!("due, the whole store: {STORE}"), WHOLE.into()],
        ),
        (
            &[(readme, "the store\n")],
            readme,
            &[],
            vec![format!("due, the whole store: {readme}"), WHOLE.into()],
        ),
        (
            &[(plant, "a note\n")],
            plant,
            &[
                ("verification/plants/r03-new/plant.json", record.as_str()),
                ("verification/plants/r03-new/plant.patch", "changed\n"),
            ],
            vec![
                format!("due, the whole store: {plant}"),
                format!("due, plant r03-new: {plant}/plant.json, {plant}/plant.patch"),
                WHOLE.into(),
            ],
        ),
    ];
    for (held, removed, written, expected) in rows {
        let f = Plants::new(&store(), false);
        for (path, text) in held {
            f.write(path, text);
        }
        f.commit("the base holds the path");
        change(&f);
        f.remove(removed);
        for (path, text) in written {
            f.write(path, text);
        }
        f.commit("the change");
        expect(&f, &["base"], &expected);
    }
}

#[test]
fn plants_due_reads_the_change_from_the_merge_base_and_takes_origin_main_by_default() {
    let f = Plants::new(&store(), false);
    change(&f);
    f.write("crates/a/src/owner.rs", "changed\n");
    f.commit("the change");
    f.git(&["checkout", "--quiet", "base"]);
    f.write("crates/kestrike-tools/src/plants/run.rs", "changed\n");
    f.commit("the base moves on");
    f.git(&["checkout", "--quiet", "change"]);
    expect(
        &f,
        &["base"],
        &[
            "due, plant r02-missed: crates/a/src/owner.rs".into(),
            named("r02-missed"),
        ],
    );
    f.git(&["update-ref", "refs/remotes/origin/main", "change"]);
    let step = f.due(&[]);
    assert_eq!(
        (step.code, step.stdout.as_str()),
        (
            Some(0),
            format!("{}\n", NOT_DUE.replace("base...HEAD", "origin/main...HEAD")).as_str()
        ),
        "{step:?}"
    );
    let step = f.due(&["absent"]);
    assert_eq!(
        (step.code, step.stdout.as_str(), step.stderr.as_str()),
        (Some(2), "", "plants-due: absent names no commit\n")
    );
}

#[test]
fn plants_due_follows_a_path_attribute_to_the_file_that_holds_a_proof() {
    let mut records = store();
    for (name, proof) in [
        ("p-path", "a::tenure::tests::two"),
        ("p-up", "a::rollout::tests::rules::three"),
        ("p-twice", "a::checkpoint::tests::saturation::four"),
        ("p-mod", "a::deep::tests::five"),
    ] {
        let record = updated(
            &records["r02-missed"],
            &[
                ("id", string(name)),
                ("proof", string(proof)),
                (
                    "files",
                    Value::Array(vec![string(&format!("crates/a/src/{name}.rs"))]),
                ),
            ],
        );
        records.insert(name, record);
    }
    let f = Plants::new(&records, false);
    for (path, text) in [
        (
            "mod.rs",
            "mod serve_tests;\nmod owner;\nmod tenure;\nmod rollout;\nmod checkpoint;\nmod deep;\n",
        ),
        (
            "tenure.rs",
            "#[cfg(test)]\n#[path = \"tenure_tests.rs\"]\npub(crate) mod tests;\n",
        ),
        ("tenure_tests.rs", "#[test]\nfn two() {}\n"),
        (
            "rollout/mod.rs",
            "#[cfg(test)]\n#[path = \"../rollout_tests/mod.rs\"]\npub(crate) mod tests;\n",
        ),
        ("rollout_tests/mod.rs", "mod rules;\n"),
        ("rollout_tests/rules.rs", "#[test]\nfn three() {}\n"),
        (
            "checkpoint.rs",
            "#[path = \"checkpoint_tests.rs\"]\n#[cfg(test)]\nmod tests;\n",
        ),
        (
            "checkpoint_tests.rs",
            "#[path = \"saturation_tests.rs\"]\nmod saturation;\n",
        ),
        ("saturation_tests.rs", "#[test]\nfn four() {}\n"),
        (
            "deep/mod.rs",
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn five() {}\n}\n",
        ),
    ] {
        f.write(&format!("{SOURCE}/{path}"), text);
    }
    f.commit("the proofs");
    for (number, (path, plant)) in [
        ("tenure.rs", None),
        ("tenure_tests.rs", Some("p-path")),
        ("rollout/mod.rs", None),
        ("rollout_tests/mod.rs", None),
        ("rollout_tests/rules.rs", Some("p-up")),
        ("checkpoint.rs", None),
        ("checkpoint_tests.rs", None),
        ("saturation_tests.rs", Some("p-twice")),
        ("deep/mod.rs", Some("p-mod")),
    ]
    .into_iter()
    .enumerate()
    {
        f.git(&[
            "checkout",
            "--quiet",
            "-b",
            &format!("change-{number}"),
            "base",
        ]);
        let path = format!("{SOURCE}/{path}");
        f.append(&path, concat!("/", "/ changed\n"));
        f.commit("the change");
        let expected = plant.map_or_else(
            || vec![NOT_DUE.into()],
            |id| vec![format!("due, plant {id}: {path}"), named(id)],
        );
        expect(&f, &["base"], &expected);
    }
}

#[test]
fn the_plants_lane_is_due_for_the_plants_a_change_reaches() {
    let runner = [
        "crates/kestrike-tools/src/plants/proof.rs",
        "crates/kestrike-tools/src/plants_tests.rs",
        "crates/kestrike-tools/src/tools/plant_runner/mod.rs",
        "crates/kestrike-tools/tests/plant_runner/proofs.rs",
        "scripts/reproduce-test.py",
        "scripts/select-tests.py",
    ];
    let whole = |path: &str| format!("due, the whole store: {path}");
    let due = |id: &str, path: &str| format!("due, plant {id}: {path}");
    let first = "r01-caught";
    let second = "r02-missed";
    let note = "verification/plants/r01-caught/note";
    let patch = "verification/plants/r02-missed/plant.patch";
    let record = "verification/plants/r02-missed/plant.json";
    let owner = "crates/a/src/owner.rs";
    let serve = "crates/a/src/serve.rs";
    let store_note = "verification/plants/README.md";
    let runner_src = "crates/kestrike-tools/src/plants/run.rs";
    let proof_one = format!("{SOURCE}/serve_tests.rs");
    let proof_two = format!("{SOURCE}/owner.rs");
    type Row<'a> = (&'a [&'a str], &'a [&'a str], Vec<String>);
    let rows: [Row<'_>; 17] = [
        (
            &runner,
            &[],
            runner
                .iter()
                .map(|path| whole(path))
                .chain([WHOLE.into()])
                .collect(),
        ),
        (
            &["Cargo.lock"],
            &[],
            vec![whole("Cargo.lock"), WHOLE.into()],
        ),
        (&[patch], &[], vec![due(second, patch), named(second)]),
        (&[owner], &[], vec![due(second, owner), named(second)]),
        (
            &[serve, note],
            &[],
            vec![
                due(first, &format!("{serve}, {note}")),
                due(second, serve),
                named("r01-caught r02-missed"),
            ],
        ),
        (&[store_note], &[], vec![whole(store_note), WHOLE.into()]),
        (
            &[runner_src, owner],
            &[],
            vec![whole(runner_src), due(second, owner), WHOLE.into()],
        ),
        (
            &[
                "crates/kestrike-tools/src/plants.rs",
                "crates/kestrike-tools/src/red_green/record.rs",
                "crates/kestrike-tools/src/tools/plant_runner.rs",
                "crates/kestrike-tools/src/text.rs",
            ],
            &[],
            vec![NOT_DUE.into()],
        ),
        (
            &[&proof_one],
            &[],
            vec![due(first, &proof_one), named(first)],
        ),
        (
            &[&proof_two],
            &[],
            vec![due(second, &proof_two), named(second)],
        ),
        (&["crates/kestrike/src/a/mod.rs"], &[], vec![NOT_DUE.into()]),
        (
            &["crates/kestrike/src/a/owner_tests.rs"],
            &[],
            vec![NOT_DUE.into()],
        ),
        (&[record], &[], vec![whole(record), WHOLE.into()]),
        (
            &[],
            &["verification/plants/r02-missed"],
            vec![NOT_DUE.into()],
        ),
        (&[], &[record], vec![whole(record), WHOLE.into()]),
        (
            &["docs/plant.patch"],
            &[patch],
            vec![due(second, patch), named(second)],
        ),
        (
            &[
                "crates/a/src/other.rs",
                "scripts/hit-gate.py",
                "docs/notes/r01-caught/note.md",
                "crates/a/Cargo.lock",
            ],
            &[],
            vec![NOT_DUE.into()],
        ),
    ];
    for (paths, removed, lines) in rows {
        let f = Plants::new(&store(), false);
        change(&f);
        let changed = f.lane.path("changed");
        crate::rust_lane_hosts::new_file(&changed, b"changed\n");
        for path in paths {
            if path.ends_with(".py") {
                let (parent, leaf) = f.tree.parent(std::path::Path::new(path), false).unwrap();
                parent.link(&changed, &leaf).unwrap();
            } else {
                f.append(path, "changed\n");
            }
        }
        for path in removed {
            f.remove(path);
        }
        f.commit("the change");
        expect(&f, &["base"], &lines);
    }
}
