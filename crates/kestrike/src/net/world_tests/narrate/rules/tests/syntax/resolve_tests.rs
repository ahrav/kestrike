//! The scan attributes a rule to its resolved source or reports the use site.

use super::super::super::{assert_ast_refusal, assert_ast_refusals, ast_fixture};

#[test]
fn a_bare_constant_reads_its_import_and_never_its_ancestry() {
    let scan = |child: &str| {
        ast_fixture(
            &[
                ("lib.rs", "mod parent; mod sibling;"),
                (
                    "parent.rs",
                    "mod child; pub const RULE_TEXT: &str = \"ancestor\";",
                ),
                ("sibling.rs", "pub const RULE_TEXT: &str = \"imported\";"),
                ("parent/child.rs", child),
            ],
            false,
        )
        .scan()
    };
    for child in [
        "use crate::sibling::RULE_TEXT;\nfn run() { Failure::Violation(0, RULE_TEXT); }",
        "use super::super::sibling::{RULE_TEXT};\nfn run() { Failure::Violation(0, RULE_TEXT); }",
    ] {
        let report = scan(child);
        assert_eq!(
            report.rules,
            ["imported".into()].into(),
            "{child}: {report:?}"
        );
        assert!(report.failures.is_empty(), "{child}: {report:?}");
    }
    // A block import binds the name in its block, so the read fails the
    // scan.
    assert_ast_refusals(
        &scan("fn run() { use crate::sibling::RULE_TEXT; Failure::Violation(0, RULE_TEXT); }"),
        &["parent/child.rs:1:43: unsupported named rule source"],
    );
    assert_ast_refusals(
        &scan("fn run() { Failure::Violation(0, RULE_TEXT); }"),
        &["parent/child.rs:1:12: ambiguous rule constant RULE_TEXT"],
    );
    let child = "use crate::absent::RULE_TEXT;\nfn run() { Failure::Violation(0, RULE_TEXT); }";
    let report = scan(child);
    assert!(report.rules.is_empty(), "{child}: {report:?}");
    assert_eq!(report.failures.len(), 1, "{child}: {report:?}");
    assert!(
        report.failures[0].starts_with("parent/child.rs:2:12: cannot resolve")
            && report.failures[0].ends_with("imported rule constant RULE_TEXT"),
        "{child}: {report:?}"
    );
    assert_ast_refusals(
        &scan(
            "const RULE_TEXT: &str = concat!(\"own\");\nfn run() { Failure::Violation(0, RULE_TEXT); }",
        ),
        &["parent/child.rs:2:12: unsupported initializer for RULE_TEXT"],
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
    assert_ast_refusals(
        &report,
        &["fixture.rs:8:18: cannot resolve rule constant path labels::RULE_TEXT"],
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
    assert_ast_refusals(
        &report,
        &[
            "lib.rs:5:14: cannot resolve rule constant path ::labels::RULE_TEXT",
            "lib.rs:6:13: cannot resolve helper path ::labels::emit",
            "lib.rs:7:21: cannot resolve helper path ::labels::emit",
        ],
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

/// When `cfg(windows)` is false, `use crate::*` supplies the name `m`, and
/// `m::send` reaches the parent's helper.
#[test]
fn a_helper_path_through_a_conditional_module_a_glob_can_supply_fails_the_scan() {
    let scan = |child: &str| {
        let source = format!(
            "mod m {{ use crate::*; fn send(rule: &'static str) {{ Failure::Violation(0, rule); }} {child} pub fn run() {{ m::send(\"uncataloged\"); }} }}"
        );
        ast_fixture(&[("lib.rs", &source)], false).scan()
    };
    assert_ast_refusal(
        &scan("#[cfg(windows)] mod m { pub(super) fn send(_: &str) {} }"),
        "cannot resolve helper path m::send",
    );
    let report = scan("mod m { pub(super) fn send(_: &str) {} }");
    assert!(report.rules.is_empty(), "{report:?}");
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
        ["lib.rs:6:9: a block item can rebind the module of the rule path"]
    );
}
#[test]
fn an_import_cannot_credit_the_only_namesake_in_another_module() {
    for (text, reason) in [
        (
            r#"use crate::intended::RULE_TEXT; mod intended {} mod other { const RULE_TEXT: &str = "decoy"; } fn run() { Failure::Violation(0, RULE_TEXT); }"#,
            "cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            r#"const RULE_TEXT: &str = "ancestor"; mod source { pub const RULE_TEXT: &str = "imported"; } mod exporter { pub use crate::source::RULE_TEXT; } mod child { use crate::exporter as via; use via::*; fn run() { Failure::Violation(0, RULE_TEXT); } }"#,
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", text)], false).scan();
        assert_ast_refusal(&report, reason);
    }
    for text in [
        r#"use crate::intended::RULE_TEXT; mod intended { pub const RULE_TEXT: &str = "imported"; } fn run() { Failure::Violation(0, RULE_TEXT); }"#,
        r#"const RULE_TEXT: &str = "ancestor"; mod intended { pub const RULE_TEXT: &str = "imported"; } mod child { use super::intended::*; fn run() { Failure::Violation(0, RULE_TEXT); } }"#,
    ] {
        let scoped = ast_fixture(&[("lib.rs", text)], false).scan();
        assert_eq!(scoped.rules, ["imported".into()].into(), "{text}");
        assert!(scoped.failures.is_empty(), "{text}: {scoped:?}");
    }
}

/// Each read names its own crate root's items: lib.rs and main.rs share
/// module labels, and a qualified read, a bare read and a read from a
/// child file of one root each find that root's constant alone. A child
/// of one root finds no constant the other root declares.
#[test]
fn a_qualified_root_uses_its_own_source_file() {
    let binary = ("main.rs", r#"const RULE_TEXT: &str = "binary";"#);
    for (sources, rules) in [
        (
            vec![
                (
                    "lib.rs",
                    r#"type RULE_TEXT = u8; const RULE_TEXT: &str = "library"; fn run() { Failure::Violation(0, crate::RULE_TEXT); }"#,
                ),
                binary,
            ],
            &["library"][..],
        ),
        (
            vec![
                (
                    "lib.rs",
                    r#"type RULE_TEXT = u8; const RULE_TEXT: &str = "library"; fn run() { Failure::Violation(0, RULE_TEXT); }"#,
                ),
                binary,
            ],
            &["library"],
        ),
        (
            vec![
                ("lib.rs", r#"mod child; const RULE_TEXT: &str = "library";"#),
                (
                    "child.rs",
                    "pub fn run() { Failure::Violation(0, crate::RULE_TEXT); }",
                ),
                binary,
            ],
            &["library"],
        ),
        (
            vec![
                ("lib.rs", r#"mod child; const RULE_TEXT: &str = "library";"#),
                ("child.rs", "pub fn run() { send(\"library\"); }"),
                (
                    "main.rs",
                    "fn send(rule: &'static str) { Failure::Violation(0, rule); }",
                ),
            ],
            &[],
        ),
    ] {
        let report = ast_fixture(&sources, false).scan();
        let found: Vec<_> = report.rules.iter().map(String::as_str).collect();
        assert_eq!(found, rules, "{sources:?}: {report:?}");
        assert!(report.failures.is_empty(), "{sources:?}: {report:?}");
    }
    let report = ast_fixture(
        &[
            ("main.rs", "mod child;"),
            (
                "child.rs",
                "pub fn run() { Failure::Violation(0, crate::RULE_TEXT); }",
            ),
            ("lib.rs", r#"const RULE_TEXT: &str = "library";"#),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].ends_with("no string constant RULE_TEXT"),
        "{report:?}"
    );
}

#[test]
fn aliased_helper_paths_report_calls_and_references() {
    let report = ast_fixture(
        &[(
            "lib.rs",
            r#"
        mod producing { fn check(rule: &str) { Failure::Violation(0, rule); } }
        mod unrelated { pub fn check(_: &str) {} }
        mod observer { use crate::producing as via; fn run() {
            via::check("aliased"); let _ = via::check;
            { use crate::unrelated as via; via::check("shadowed"); let _ = via::check; }
        } }
    "#,
        )],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 2);
    assert!(
        report
            .failures
            .iter()
            .all(|failure| failure.ends_with("cannot resolve helper path via::check")),
        "{report:?}"
    );
    let method = ast_fixture(
        &[(
            "lib.rs",
            r#"
        struct Checker; type Alias = Checker;
        impl Checker { fn check(&self, rule: &str) { Failure::Violation(0, rule); } }
        fn run() { Alias::check(&Checker, "qualified alias"); }
    "#,
        )],
        false,
    )
    .scan();
    assert_ast_refusal(&method, "check used as a qualified method call");
}

#[test]
fn an_empty_glob_cannot_obstruct_another_known_glob() {
    let source = r#"
        const RULE_TEXT: &str = "parent";
        mod empty {}
        mod child {
            use super::*;
            use super::empty::*;
            fn run() { Failure::Violation(0, RULE_TEXT); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(report.rules, ["parent".into()].into());
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn a_glob_of_a_module_that_reexports_by_glob_ties_a_known_constant() {
    let source = r#"
        const RULE_TEXT: &str = "parent";
        mod empty {}
        mod bridge { pub use super::empty::*; }
        mod child {
            use super::*;
            use super::bridge::*;
            fn run() { Failure::Violation(0, RULE_TEXT); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "ambiguous rule constant RULE_TEXT");
}

#[test]
fn an_aliased_module_prefers_its_own_function_over_a_glob() {
    let source = r#"
        mod producing {
            fn check(rule: &str) { Failure::Violation(0, rule); }
            pub mod exporter {
                use super::*;
                pub fn check(_text: &str) {}
            }
        }
        mod caller {
            use crate::producing::exporter as via;
            fn run() { via::check("ordinary call"); let _ = via::check; }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn an_untracked_glob_obstructs_a_sole_remote_namesake() {
    let remote = "const RULE_TEXT: &str = \"remote namesake\";";
    for (source, reason) in [
        (
            "use ::untracked::*; fn run() { Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            r#"mod source { pub const OTHER: &str = "imported"; }
               mod bridge { pub use super::source::OTHER as RULE_TEXT; }
               use bridge::*;
               fn run() { Failure::Violation(0, RULE_TEXT); }"#,
            "unsupported initializer for RULE_TEXT",
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", source), ("other.rs", remote)], false).scan();
        assert_ast_refusal(&report, reason);
    }
}

#[test]
fn an_aliased_reexport_reports_the_helper_use() {
    let source = r#"
        mod producing { fn check(rule: &str) { Failure::Violation(0, rule); } }
        mod exporter { pub use crate::producing::check; }
        mod caller {
            use crate::exporter as via;
            fn run() { via::check("re-exported"); let _ = via::check; }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 2);
    assert!(
        report
            .failures
            .iter()
            .all(|failure| failure.ends_with("cannot resolve helper path via::check")),
        "{report:?}"
    );
}

#[test]
fn a_module_alias_past_the_first_segment_of_a_reexport_reports_the_helper_use() {
    let source = r#"
        mod producing { fn check(rule: &str) { Failure::Violation(0, rule); } }
        mod exporter { pub use crate::producing::check; }
        mod hub { pub use crate::exporter as relay; }
        mod caller { fn run() { crate::hub::relay::check("re-exported"); } }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(
        &report,
        "cannot resolve helper path crate::hub::relay::check",
    );
}

#[test]
fn a_module_alias_of_a_reexport_inside_the_helpers_module_reports_the_helper_use() {
    let source = r#"
        mod producing {
            fn check(rule: &str) { Failure::Violation(0, rule); }
            mod exporter { pub(super) use super::check; }
            mod hub { pub(super) use super::exporter as relay; }
            fn run() { hub::relay::check("re-exported"); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "cannot resolve helper path hub::relay::check");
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
    // The block import binds the name in the block, so the read credits
    // neither constant and fails the scan.
    assert_ast_refusals(&report, &["lib.rs:5:5: unsupported named rule source"]);
}

#[test]
fn a_type_parameter_cannot_credit_a_module_constant() {
    let source = r#"
        trait Labels { const RULE_TEXT: &'static str; }
        mod labels { pub const RULE_TEXT: &str = "unraised"; }
        fn run<labels: Labels>() { Failure::Violation(0, labels::RULE_TEXT); }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(
        &report,
        "a type parameter of the file can bind labels in rule constant path labels::RULE_TEXT",
    );
    let unbound = source.replace("<labels: Labels>", "<other: Labels>");
    let report = ast_fixture(&[("lib.rs", &unbound)], false).scan();
    assert_eq!(report.rules, ["unraised".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn an_item_macro_given_the_wrapper_s_name_cannot_supply_the_standard_constructor() {
    let source = r#"
        macro_rules! make { ($name:ident) => { fn $name(_: &str) -> Option<&'static str> { None } }; }
        make!(Some);
        impl Cluster {
            fn binding_rule(&self) -> Option<&'static str> { Some("unraised") }
            fn check(&self) {
                if let Option::Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }
            }
        }
    "#;
    let file = "net/world_tests/cluster.rs";
    let report = ast_fixture(&[(file, source)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(
        (report.failures.iter()).any(|error| error.ends_with("unsupported forwarded return")),
        "{report:?}"
    );
    let unnamed = source.replace("make!(Some);", "make!(Other);");
    let report = ast_fixture(&[(file, &unnamed)], false).scan();
    assert_eq!(report.rules, ["unraised".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn disabled_parameters_supply_no_pruning_words() {
    for holder in [
        "pub struct Row<#[cfg(any())] cold>(u8);",
        "pub type Ptr = fn(#[cfg(any())] cold: u8);",
    ] {
        let source = format!("fn cold() {{ Failure::Violation(0, \"unraised\"); }} {holder}");
        let report = ast_fixture(&[("lib.rs", &source)], true).scan();
        assert!(
            report.rules.is_empty() && report.failures.is_empty(),
            "{holder}: {report:?}"
        );
        let enabled = source.replace("#[cfg(any())] ", "");
        let report = ast_fixture(&[("lib.rs", &enabled)], true).scan();
        assert_eq!(
            report.rules,
            ["unraised".into()].into(),
            "{holder}: {report:?}"
        );
    }
}
