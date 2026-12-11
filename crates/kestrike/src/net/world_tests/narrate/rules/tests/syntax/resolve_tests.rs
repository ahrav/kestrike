//! The scan attributes a rule to its resolved source or reports the use site.

use super::super::super::ast_fixture;

#[test]
fn a_bare_constant_cannot_choose_between_other_files_by_ancestry() {
    let report = ast_fixture(
        &[
            ("lib.rs", "mod parent; mod sibling;"),
            (
                "parent.rs",
                "mod child; const RULE_TEXT: &str = \"ancestor\";",
            ),
            ("sibling.rs", "const RULE_TEXT: &str = \"imported\";"),
            (
                "parent/child.rs",
                "use crate::sibling::RULE_TEXT;\nfn run() { Failure::Violation(0, RULE_TEXT); }",
            ),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["parent/child.rs:2:12: ambiguous rule constant RULE_TEXT"]
    );

    let report = ast_fixture(
        &[
            ("parent.rs", "const RULE_TEXT: &str = \"local\"; mod child { use super::*; fn run() { Failure::Violation(0, RULE_TEXT); } }"),
            ("sibling.rs", "const RULE_TEXT: &str = \"decoy\";"),
        ],
        false,
    )
    .scan();
    assert_eq!(report.rules, ["local".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn a_relative_qualifier_names_the_child_and_never_a_suffix() {
    let report = ast_fixture(
        &[(
            "lib.rs",
            r#"
mod rules {
    const RULE_TEXT: &str = "outer decoy";
    mod runner {
        mod rules { const RULE_TEXT: &str = "child"; }
        fn raise() { Failure::Violation(0, rules::RULE_TEXT); }
    }
}
mod sibling { mod rules { const RULE_TEXT: &str = "sibling decoy"; } }
"#,
        )],
        false,
    )
    .scan();
    assert_eq!(report.rules, ["child".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn an_unresolved_qualified_path_cannot_credit_a_suffix_namesake() {
    let report = ast_fixture(
        &[(
            "fixture.rs",
            r#"mod real { const RULE_TEXT: &str = "actual"; fn emit(_: &str) {} }
mod elsewhere { mod labels {
    const RULE_TEXT: &str = "decoy constant";
    fn emit(rule: &str) { Failure::Violation(0, rule); }
}}
mod runner {
    use super::real as labels;
    fn raise() { Failure::Violation(0, labels::RULE_TEXT); }
    fn send() { labels::emit("decoy argument"); }
    fn take() { let _ = labels::emit; }
}
"#,
        )],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        [
            "fixture.rs:10:25: cannot resolve helper path labels::emit",
            "fixture.rs:8:18: cannot resolve rule constant path labels::RULE_TEXT",
            "fixture.rs:9:17: cannot resolve helper path labels::emit",
        ]
    );
}
#[test]
fn an_associated_helper_matches_its_type_and_reports_function_values() {
    let report = ast_fixture(
        &[(
            "fixture.rs",
            r#"struct Checker;
struct Other;
impl Checker {
    fn emit(rule: &str) { Failure::Violation(0, rule); }
    fn run() { Self::emit("self"); Checker::emit("typed"); Other::emit("decoy"); }
    fn take() { let _ = entries.map(Self::emit); }
}
impl Other {
    fn emit(_: &str) {}
    fn run() { Self::emit("other self"); let _ = entries.map(Self::emit); }
}
"#,
        )],
        false,
    )
    .scan();
    assert_eq!(
        report.rules,
        ["self".into(), "typed".into()].into(),
        "{report:?}"
    );
    assert_eq!(
        report.failures,
        ["fixture.rs:6:37: emit used other than as a call"]
    );
}
#[test]
fn an_extern_qualifier_cannot_name_the_local_module() {
    let report = ast_fixture(
        &[(
            "lib.rs",
            r#"mod labels {
    const RULE_TEXT: &str = "decoy constant";
    fn emit(rule: &str) { Failure::Violation(0, rule); }
}
fn raise() { Failure::Violation(0, ::labels::RULE_TEXT); }
fn send() { ::labels::emit("decoy argument"); }
fn take() { let _ = ::labels::emit; }
"#,
        )],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        [
            "lib.rs:5:14: cannot resolve rule constant path ::labels::RULE_TEXT",
            "lib.rs:6:13: cannot resolve helper path ::labels::emit",
            "lib.rs:7:21: cannot resolve helper path ::labels::emit",
        ]
    );
}

#[test]
fn a_resolved_unrelated_helper_path_and_reference_stay_inert() {
    let report = ast_fixture(
        &[(
            "lib.rs",
            r#"mod outer { mod labels {
    pub(crate) fn run() { self::emit("actual"); }
    fn emit(rule: &str) { Failure::Violation(0, rule); }
}}
mod runner {
    mod labels { pub(crate) fn emit(_: &str) {} }
    fn send() { labels::emit("decoy argument"); }
    fn take() { let _ = labels::emit; }
}
"#,
        )],
        false,
    )
    .scan();
    assert_eq!(report.rules, ["actual".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}
#[test]
fn an_import_masks_relative_qualification_only_in_its_scope() {
    let report = ast_fixture(
        &[(
            "lib.rs",
            r#"mod labels { const RULE_TEXT: &str = "local"; }
mod different { const RULE_TEXT: &str = "imported"; }
fn raise() {
    {
        use self::different as labels;
        Failure::Violation(0, labels::RULE_TEXT);
    }
    Failure::Violation(0, labels::RULE_TEXT);
}
"#,
        )],
        false,
    )
    .scan();
    assert_eq!(report.rules, ["local".into()].into(), "{report:?}");
    assert_eq!(
        report.failures,
        ["lib.rs:6:9: cannot resolve rule constant path labels::RULE_TEXT"]
    );
}
#[test]
fn a_scoped_import_blocks_a_bare_constant_namesake() {
    let report = ast_fixture(
        &[(
            "lib.rs",
            r#"const RULE_TEXT: &str = "local decoy";
mod other { pub const RULE_TEXT: &str = "imported"; }
fn raise() {
    use other::RULE_TEXT;
    Failure::Violation(0, RULE_TEXT);
}
"#,
        )],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["lib.rs:5:5: cannot resolve imported rule constant RULE_TEXT"]
    );
}
