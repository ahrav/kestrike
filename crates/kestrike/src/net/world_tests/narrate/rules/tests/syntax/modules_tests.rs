//! The scan requires one active source body for each declared module.

use super::super::super::ast_fixture;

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
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(
            report.failures,
            [format!(
                "lib.rs:2:{}: module chosen/ has multiple source bodies",
                if second.starts_with('#') { 45 } else { 23 }
            )]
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
    assert!(mixed.rules.is_empty(), "{mixed:?}");
    assert_eq!(mixed.failures, ["chosen.rs:1:5: ambiguous module file"]);
}

#[test]
fn inline_and_external_alternatives_cannot_share_rule_credit() {
    let posix = "fn emit(rule: &str) { Failure::Violation(0, rule); }";
    let portable = "fn emit(_: &str) {} fn run() { emit(\"decoy\"); }";
    for second in [format!("mod chosen {{ {portable} }}"), "mod chosen;".into()] {
        let root = format!("#[cfg(unix)] mod chosen {{ {posix} }}\n#[cfg(not(unix))] {second}");
        let report = ast_fixture(&[("lib.rs", &root), ("chosen.rs", portable)], false).scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(
            report.failures,
            ["lib.rs:2:23: module chosen/ has multiple source bodies"]
        );
    }
}
