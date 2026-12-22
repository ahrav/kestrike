//! The scan requires one active source body for each declared module.

use super::super::super::{assert_ast_refusals, ast_fixture};

#[test]
fn external_alternatives_cannot_share_rule_credit() {
    let posix =
        "fn emit(rule: &str) { Failure::Violation(0, rule); } fn run() { emit(\"posix\"); }";
    let portable = "fn emit(_: &str) {} fn run() { emit(\"decoy\"); }";
    for second in ["#[path = \"chosen.rs\"] mod chosen;", "mod chosen;"] {
        let root =
            format!("#[cfg(unix)] #[path = \"posix.rs\"] mod chosen;\n#[cfg(not(unix))] {second}");
        let corpus = ast_fixture(
            &[
                ("lib.rs", &root),
                ("posix.rs", posix),
                ("chosen.rs", portable),
            ],
            false,
        );
        let report = corpus.scan();
        assert_ast_refusals(
            &report,
            &[&format!(
                "lib.rs:2:{}: module chosen/ has multiple source bodies",
                if second.starts_with('#') { 45 } else { 23 }
            )],
        );
        assert_eq!(
            corpus.catalog_constants("posix.rs").unwrap_err(),
            report.failures[0]
        );
        assert!(!corpus.writes(|path| path == "posix.rs", "posix", &[]));
    }

    let root = "#[cfg(unix)] mod chosen; #[cfg(not(unix))] mod chosen; #[cfg(false)] #[path = \"posix.rs\"] mod chosen;";
    let report = ast_fixture(
        &[("lib.rs", root), ("chosen.rs", posix), ("posix.rs", "")],
        false,
    )
    .scan();
    assert_eq!(report.rules, ["posix".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn explicit_and_plain_owners_can_share_one_source_body() {
    let root =
        r#"#[cfg(option)] #[path = "chosen.rs"] mod chosen; #[cfg(not(option))] mod chosen;"#;
    let rule = r#"pub fn raise() { Failure::Violation(0, "same source"); }"#;
    let report = ast_fixture(&[("lib.rs", root), ("chosen.rs", rule)], false).scan();
    assert_eq!(report.rules, ["same source".into()].into());
    assert!(report.failures.is_empty(), "{report:?}");
    let mixed = ast_fixture(
        &[
            ("lib.rs", root),
            ("chosen.rs", "mod leaf;"),
            ("leaf.rs", rule),
            ("chosen/leaf.rs", ""),
        ],
        false,
    )
    .scan();
    assert_ast_refusals(&mixed, &["chosen.rs:1:5: ambiguous module file"]);
}

#[test]
fn inline_and_external_alternatives_cannot_share_rule_credit() {
    let posix = "fn emit(rule: &str) { Failure::Violation(0, rule); }";
    let portable = "fn emit(_: &str) {} fn run() { emit(\"decoy\"); }";
    for second in [format!("mod chosen {{ {portable} }}"), "mod chosen;".into()] {
        let root = format!("#[cfg(unix)] mod chosen {{ {posix} }}\n#[cfg(not(unix))] {second}");
        let report = ast_fixture(&[("lib.rs", &root), ("chosen.rs", portable)], false).scan();
        assert_ast_refusals(
            &report,
            &["lib.rs:2:23: module chosen/ has multiple source bodies"],
        );
    }
}

#[test]
fn a_file_every_route_reaches_through_a_false_cfg_holds_no_rule_evidence() {
    let raise = |rule: &str| format!("pub fn raise() {{ Failure::Violation(0, \"{rule}\"); }}");
    let (active, shared, tested, orphan) = (
        raise("active"),
        raise("shared"),
        raise("tested"),
        raise("orphan"),
    );
    let disabled = format!("mod child;\n{}", raise("disabled"));
    let off = format!("#![cfg(false)]\nmod nested;\n{}", raise("inner off"));
    let (child, nested) = (raise("disabled child"), raise("nested off"));
    let active = format!("#[cfg(any())] #[path = \"shared.rs\"] mod alias;\n{active}");
    // The crate root's `include!` reaches its tree with no `mod` edge, and
    // the tree's known-false declaration leaves that route standing.
    let root = "::core::include!(\"tree.rs\");\n#[cfg(any())] #[path = \"tree.rs\"] mod tree;\nmod active;\n#[cfg(any())] mod disabled;\nmod shared;\n#[cfg(test)] mod tested;\nmod off;";
    let tree = raise("included");
    let corpus = ast_fixture(
        &[
            ("lib.rs", root),
            ("active.rs", &active),
            ("disabled.rs", &disabled),
            ("disabled/child.rs", &child),
            ("shared.rs", &shared),
            ("tested.rs", &tested),
            ("off.rs", &off),
            ("off/nested.rs", &nested),
            ("orphan.rs", &orphan),
            ("tree.rs", &tree),
        ],
        false,
    );
    let report = corpus.scan();
    assert!(report.failures.is_empty(), "{report:?}");
    assert_eq!(
        report.rules,
        ["active", "included", "orphan", "shared", "tested"]
            .map(String::from)
            .into(),
        "{report:?}"
    );
    for (path, rule) in [
        ("disabled.rs", "disabled"),
        ("disabled/child.rs", "disabled child"),
        ("off.rs", "inner off"),
        ("off/nested.rs", "nested off"),
    ] {
        assert!(!corpus.writes(|found| found == path, rule, &[]), "{path}");
        assert_eq!(
            corpus.modules.contains_key(path),
            path == "off.rs",
            "{path}"
        );
    }
    assert!(corpus.writes(|found| found == "shared.rs", "shared", &[]));
}

#[test]
fn a_known_false_declaration_leaves_a_crate_root_in_the_scan() {
    let raise = |rule: &str| format!("pub fn raise() {{ Failure::Violation(0, \"{rule}\"); }}");
    for (path, kept) in [
        ("main.rs", true),
        ("bin/tool.rs", true),
        ("bin/tool/main.rs", true),
        ("tool.rs", false),
        ("bin/tool/part.rs", false),
    ] {
        let library = format!(
            "#[cfg(any())] #[path = \"{path}\"] mod unused;\n{}",
            raise("library")
        );
        let corpus = ast_fixture(&[("lib.rs", &library), (path, &raise("other"))], false);
        let report = corpus.scan();
        assert!(report.failures.is_empty(), "{path}: {report:?}");
        assert_eq!(report.rules.contains("other"), kept, "{path}: {report:?}");
        assert!(report.rules.contains("library"), "{path}: {report:?}");
        assert_eq!(corpus.modules.contains_key(path), kept, "{path}");
    }
    let binary = format!(
        "#[cfg(any())] #[path = \"lib.rs\"] mod unused;\n{}",
        raise("binary")
    );
    let report = ast_fixture(
        &[("main.rs", &binary), ("lib.rs", &raise("library"))],
        false,
    )
    .scan();
    assert!(report.failures.is_empty(), "{report:?}");
    assert_eq!(
        report.rules,
        ["binary", "library"].map(String::from).into(),
        "{report:?}"
    );
}

/// A module's path keeps each `..` it cannot apply, so a path from a file
/// outside the source root to a file of another tree keeps both of its
/// leading `..`; an include's join refuses a path out of the root. A join
/// that pops a `..` off a key that ends in one gives `other/src/x.rs` for
/// the first row, a key under the root.
#[test]
fn a_module_s_path_keeps_each_parent_it_cannot_apply_and_an_include_s_join_refuses_one() {
    use std::path::Path;
    for (dir, path, key) in [
        (
            "../benches/tool",
            "../../../other/src/x.rs",
            Some("../../other/src/x.rs"),
        ),
        (
            "bin",
            "../../benches/tool/mod.rs",
            Some("../benches/tool/mod.rs"),
        ),
        ("", "../..", Some("../..")),
        ("a/b", "./../c.rs", Some("a/c.rs")),
        ("a", "/c.rs", None),
    ] {
        let reached = super::reached(Path::new(dir), path);
        assert_eq!(reached.as_deref(), key.map(Path::new), "{dir} {path}");
    }
    let joined = |dir: &str, path: &str| super::joined(Path::new(dir), path);
    assert_eq!(joined("bin", "../../benches/tool/mod.rs"), None);
    assert_eq!(
        joined("a/b", "../c.rs").as_deref(),
        Some(Path::new("a/c.rs"))
    );
}
