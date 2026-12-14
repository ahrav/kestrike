//! Each test builds its rows as JSON texts and its checkout as a scratch directory.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::register::Files;
use super::rows::{
    cause_gaps, cited_sources, disagreement_gaps, exclusion_gaps, regression_target, repo_file,
    site_gaps, tally_gaps,
};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn object(text: &str) -> Object {
    match value(text) {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn said(gaps: &[Text]) -> Vec<String> {
    gaps.iter().map(Text::to_string).collect()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn put(top: &Path, name: &str) {
    let path = top.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
}

#[test]
fn a_file_that_resolves_outside_the_checkout_is_no_file_of_it() {
    let scratch = Scratch::new("rows-file");
    let top = scratch.0.join("top");
    put(&top, "src/inside.rs");
    put(&scratch.0, "outside.rs");
    fs::create_dir(top.join("folder")).unwrap();
    symlink("inside.rs", top.join("src/near.rs")).unwrap();
    symlink("../../outside.rs", top.join("src/far.rs")).unwrap();
    symlink("missing/../inside.rs", top.join("src/through.rs")).unwrap();
    let file = |path: &str, roots: &[&str]| repo_file(&top, &text(path), roots);
    let inside = top.canonicalize().unwrap().join("src/inside.rs");
    assert_eq!(file("src/inside.rs", &[]), Some(inside.clone()));
    assert_eq!(file("./src//inside.rs/", &[]), Some(inside.clone()));
    assert_eq!(file("src/near.rs", &[]), Some(inside.clone()));
    assert_eq!(file("src/near.rs", &["src"]), Some(inside));
    for (path, roots) in [
        ("src/far.rs", &[][..]),
        ("src/through.rs", &[]),
        ("src/inside.rs/more", &[]),
        ("src/absent.rs", &[]),
        ("folder", &[]),
        (".", &[]),
        ("src/../src/inside.rs", &[]),
        (" ", &[]),
        ("src/inside.rs", &["tests"]),
    ] {
        assert_eq!(file(path, roots), None, "{path}");
    }
    let absolute = top.join("src/inside.rs");
    assert_eq!(file(absolute.to_str().unwrap(), &[]), None);
    assert_eq!(repo_file(&top, &Value::Null, &[]), None);
}

#[test]
fn a_regression_outside_a_workspace_package_has_no_target() {
    let scratch = Scratch::new("rows-target");
    let top = scratch.0.join("top");
    for name in [
        "crates/whole/Cargo.toml",
        "crates/whole/src/lib.rs",
        "crates/whole/src/main.rs",
        "crates/whole/src/deep/case.rs",
        "crates/whole/src/.rs",
        "crates/whole/src/notes.md",
        "crates/whole/src/note.txt",
        "crates/whole/benches/bench.rs",
        "crates/whole/tests/direct.rs",
        "crates/whole/tests/both/main.rs",
        "crates/whole/tests/both/case.rs",
        "crates/whole/tests/both.rs",
        "crates/whole/tests/sibling/case.rs",
        "crates/whole/tests/sibling.rs",
        "crates/whole/tests/neither/case.rs",
        "crates/binary/Cargo.toml",
        "crates/binary/src/main.rs",
        "crates/binary/src/case.rs",
        "crates/bare/src/lib.rs",
        "crates/odd/src/lib.rs",
    ] {
        put(&top, name);
    }
    fs::create_dir(top.join("crates/odd/Cargo.toml")).unwrap();
    symlink("note.txt", top.join("crates/whole/src/renamed.rs")).unwrap();
    let roots = |path: &str| {
        regression_target(&top, &text(path)).unwrap().map(|target| {
            assert_eq!(
                target.crate_dir,
                top.join(path.split('/').take(2).collect::<Vec<_>>().join("/"))
            );
            target
                .roots
                .iter()
                .map(|root| {
                    root.strip_prefix(&target.crate_dir)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        })
    };
    let found = |names: &[&str]| {
        Some(
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        roots("crates/whole/src/deep/case.rs"),
        found(&["src/lib.rs", "src/main.rs"])
    );
    assert_eq!(roots("crates/binary/src/case.rs"), found(&["src/main.rs"]));
    assert_eq!(
        roots("crates/whole/tests/direct.rs"),
        found(&["tests/direct.rs"])
    );
    assert_eq!(
        roots("crates/whole/tests/both/case.rs"),
        found(&["tests/both/main.rs", "tests/both.rs"])
    );
    assert_eq!(
        roots("crates/whole/tests/sibling/case.rs"),
        found(&["tests/sibling.rs"])
    );
    for path in [
        "crates/whole/tests/neither/case.rs",
        "crates/whole/benches/bench.rs",
        "crates/whole/src/notes.md",
        "crates/whole/src/.rs",
        "crates/whole/src/renamed.rs",
        "crates/whole/src",
        "crates/bare/src/lib.rs",
        "crates/odd/src/lib.rs",
        "crates/whole/src/absent.rs",
    ] {
        assert_eq!(roots(path), None, "{path}");
    }
    let target = regression_target(&top, &text("crates/whole/src/lib.rs"))
        .unwrap()
        .unwrap();
    assert_eq!(
        target.file,
        top.canonicalize().unwrap().join("crates/whole/src/lib.rs")
    );
}

#[test]
fn a_cause_without_its_evidence_is_refused() {
    let gaps = |row: &str| {
        let row = object(row);
        said(&cause_gaps(row.get("cause").unwrap(), &row))
    };
    assert_eq!(
        gaps(r#"{"cause": "weather"}"#),
        ["cause 'weather' is none of workload, environment, ordering, property"]
    );
    assert_eq!(
        gaps(r#"{"cause": ["workload"]}"#),
        ["cause ['workload'] is none of workload, environment, ordering, property"]
    );
    assert_eq!(
        gaps(r#"{"cause": "workload", "evidence": ["steps", "sweep"]}"#),
        [
            "cause workload lacks evidence key steps",
            "cause workload lacks evidence key sweep"
        ]
    );
    assert_eq!(
        gaps(
            r#"{"cause": "environment", "evidence": {"gap": " ", "standing_check": 1, "sweep": "x"}}"#
        ),
        [
            "cause environment lacks evidence key gap",
            "cause environment lacks evidence key standing_check"
        ]
    );
    let undigested = ["evidence.sweep names no archive digest of 64 hexadecimal characters"];
    let swept = |sweep: &str| {
        gaps(&format!(
            r#"{{"cause": "ordering", "evidence": {{"constraint": "c", "sweep": "{sweep}"}}}}"#
        ))
    };
    for sweep in [
        &DIGEST[1..],
        &format!("{DIGEST}0"),
        &format!("x{DIGEST}"),
        &format!("{DIGEST}Z"),
        &DIGEST.to_uppercase(),
    ] {
        assert_eq!(swept(sweep), undigested, "{sweep}");
    }
    for sweep in [
        DIGEST,
        &format!("archive {DIGEST}."),
        &format!("é{DIGEST}é"),
        &format!("-{DIGEST}_"),
    ] {
        assert!(swept(sweep).is_empty(), "{sweep}");
    }
}

#[test]
fn a_tally_without_its_build_digest_or_with_a_missed_run_is_refused() {
    let gaps = |tally: &str| {
        said(&tally_gaps(
            &object(&format!(r#"{{"tally": {tally}}}"#)),
            "catch",
        ))
    };
    assert!(said(&tally_gaps(&object("{}"), "catch")).is_empty());
    assert_eq!(gaps("[]"), ["catch.tally is no object"]);
    assert_eq!(gaps("{}"), ["catch.tally is empty"]);
    let whole = format!(
        r#"{{"build": "{DIGEST}", "history": {{"missed": 0, "runs": "1..200"}}, "runs": 7}}"#
    );
    assert!(gaps(&whole).is_empty());
    assert_eq!(
        gaps(r#"{"build": "abc", "missed": 0, "runs": 1}"#),
        ["catch.tally lacks its build digest: build holds 64 hexadecimal characters"]
    );
    let counted = |missed: &str, runs: &str| {
        gaps(&format!(
            r#"{{"build": "{DIGEST}", "controls": [{{"missed": {missed}}}, {{"runs": {runs}}}]}}"#
        ))
    };
    for (missed, written) in [
        ("1", "1"),
        ("true", "True"),
        ("0.0", "0.0"),
        ("\"0\"", "'0'"),
        ("null", "None"),
    ] {
        assert_eq!(
            counted(missed, "1"),
            [format!(
                "catch.tally holds missed {written}: each missed count of a catch is 0"
            )],
            "{missed}"
        );
    }
    let unrun = ["catch.tally records no run: each runs is a positive integer or first..last"];
    for runs in [
        "0",
        "true",
        "1.0",
        "\"3..2\"",
        "\"1..\"",
        "\"1..2 \"",
        "\"1234567890123456789..1234567890123456789\"",
    ] {
        assert_eq!(counted("0", runs), unrun, "{runs}");
    }
    assert!(counted("0", "\"3..3\"").is_empty());
    assert_eq!(
        gaps(&format!(r#"{{"build": "{DIGEST}"}}"#)),
        ["catch.tally holds no missed count", unrun[0]]
    );
}

#[test]
fn a_site_is_a_path_relative_to_the_checkout_and_a_function() {
    let scratch = Scratch::new("rows-site");
    put(&scratch.0, "src/file.rs");
    let gaps = |row: &str| {
        let row = object(row);
        said(&site_gaps(&scratch.0, row.get("site").unwrap(), &row))
    };
    let needs = ["site needs a path and a function, the path relative to the checkout"];
    for site in [
        r#""src/file.rs""#,
        r#"{"path": "src/file.rs"}"#,
        r#"{"path": "src/file.rs", "function": " "}"#,
        r#"{"path": "/src/file.rs", "function": "f"}"#,
        r#"{"path": "src/../src/file.rs", "function": "f"}"#,
        r#"{"path": 1, "function": "f"}"#,
    ] {
        assert_eq!(gaps(&format!(r#"{{"site": {site}}}"#)), needs, "{site}");
    }
    let absent = r#"{"path": "src/gone.rs", "function": "f"}"#;
    let present = r#"{"path": "src/file.rs", "function": "f"}"#;
    let undelivered = r#"{"state": "not-delivered"}"#;
    assert!(gaps(&format!(r#"{{"site": {absent}}}"#)).is_empty());
    assert!(
        gaps(&format!(
            r#"{{"site": {absent}, "fix": {{"state": "merged"}}}}"#
        ))
        .is_empty()
    );
    assert!(gaps(&format!(r#"{{"site": {present}, "fix": {undelivered}}}"#)).is_empty());
    assert_eq!(
        gaps(&format!(r#"{{"site": {absent}, "fix": {undelivered}}}"#)),
        ["site.path 'src/gone.rs' is no file of the repository"]
    );
}

#[test]
fn a_disagreement_without_both_sources_is_refused() {
    let gaps = |row: &str| said(&disagreement_gaps(&object(row)));
    let cited = r#""sources": ["spec 4.2", "code"]"#;
    assert!(gaps(&format!("{{{cited}}}")).is_empty());
    assert!(
        gaps(&format!(
            r#"{{{cited}, "holds": "the spec", "corrected": true}}"#
        ))
        .is_empty()
    );
    for sources in [
        r#"["a"]"#,
        r#"["a", " a "]"#,
        r#"["a", " "]"#,
        r#"["a", 1]"#,
        r#"["a", "b", "c"]"#,
        "\"ab\"",
    ] {
        let row = object(&format!(r#"{{"sources": {sources}}}"#));
        assert_eq!(cited_sources(&row), None, "{sources}");
        assert_eq!(
            said(&disagreement_gaps(&row)),
            ["sources needs two citations"]
        );
    }
    for corrected in [r#", "corrected": false"#, ""] {
        assert_eq!(
            gaps(&format!(r#"{{{cited}, "holds": "the spec"{corrected}}}"#)),
            ["holds and no corrected that reads true"],
            "{corrected:?}"
        );
    }
    assert_eq!(
        gaps(&format!(r#"{{{cited}, "holds": " ", "corrected": 12}}"#)),
        [
            "holds, when present, states the owner's answer",
            "holds and no corrected that reads true"
        ]
    );
    assert_eq!(
        gaps(&format!(
            r#"{{{cited}, "holds": ["x"], "corrected": true}}"#
        )),
        ["holds, when present, states the owner's answer"]
    );
    assert_eq!(
        gaps(&format!(r#"{{{cited}, "corrected": true}}"#)),
        ["holds corrected and no holds"]
    );
}

#[test]
fn an_exclusion_that_does_not_cover_its_rows_is_refused() {
    let rows: Files = [
        ("mine", r#"{"kind": "escape", "exclusion": "waiver"}"#),
        ("theirs", r#"{"kind": "escape", "exclusion": "other"}"#),
        ("unnamed", r#"{"kind": "escape"}"#),
        ("incident", r#"{"kind": "incident", "exclusion": "waiver"}"#),
    ]
    .into_iter()
    .map(|(name, row)| (Text::from(name), object(row)))
    .collect();
    let gaps = |exclusion: &str| said(&exclusion_gaps(&"waiver".into(), &object(exclusion), &rows));
    let whole =
        r#"{"id": "waiver", "reason": "why", "covers": ["mine"], "approval": "owner, 3 May"}"#;
    assert!(gaps(whole).is_empty());
    assert_eq!(
        gaps(r#"{"id": "other", "covers": "mine"}"#),
        [
            "id 'other' differs from its file name",
            "lacks reason",
            "covers needs the escape ids it excludes"
        ]
    );
    assert_eq!(
        gaps(
            r#"{"id": "waiver", "reason": "why", "covers": ["theirs", "mine", "unnamed", "incident", "absent", 7, "mine", "theirs"], "approval": " "}"#
        ),
        [
            "covers 'mine' more than once",
            "covers 'theirs' more than once",
            "covers 'theirs', which is no escape row naming waiver",
            "covers 'unnamed', which is no escape row naming waiver",
            "covers 'incident', which is no escape row naming waiver",
            "covers 'absent', which is no escape row naming waiver",
            "covers 7, which is no escape row naming waiver",
            "covers 'theirs', which is no escape row naming waiver",
            "approval, when present, cites the owner's approval"
        ]
    );
    assert_eq!(
        gaps(r#"{"id": "waiver", "reason": "why", "covers": ["mine"], "approval": null}"#),
        ["approval, when present, cites the owner's approval"]
    );
}
