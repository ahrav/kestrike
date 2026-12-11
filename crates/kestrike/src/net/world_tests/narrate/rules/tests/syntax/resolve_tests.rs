//! The scan attributes a rule to its resolved source or reports the use site.

use super::super::super::{assert_ast_refusal, assert_ast_refusals, ast_fixture};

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
    assert_ast_refusals(
        &report,
        &["parent/child.rs:2:12: ambiguous rule constant RULE_TEXT"],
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
fn an_import_cannot_credit_the_only_namesake_in_another_module() {
    for (text, reason) in [
        (
            r#"use crate::intended::RULE_TEXT; mod intended {} mod other { const RULE_TEXT: &str = "decoy"; } fn run() { Failure::Violation(0, RULE_TEXT); }"#,
            "cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            r#"const RULE_TEXT: &str = "ancestor"; mod intended { pub const RULE_TEXT: &str = "imported"; } mod child { use super::intended::*; fn run() { Failure::Violation(0, RULE_TEXT); } }"#,
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            r#"const RULE_TEXT: &str = "ancestor"; mod source { pub const RULE_TEXT: &str = "imported"; } mod exporter { pub use crate::source::RULE_TEXT; } mod child { use crate::exporter as via; use via::*; fn run() { Failure::Violation(0, RULE_TEXT); } }"#,
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", text)], false).scan();
        assert_ast_refusal(&report, reason);
    }
    let scoped = ast_fixture(&[("lib.rs", r#"use crate::intended::RULE_TEXT; mod intended { pub const RULE_TEXT: &str = "imported"; } fn run() { Failure::Violation(0, RULE_TEXT); }"#)], false).scan();
    assert_eq!(scoped.rules, ["imported".into()].into());
    assert!(scoped.failures.is_empty(), "{scoped:?}");
}

#[test]
fn a_qualified_root_uses_its_own_source_file() {
    let report = ast_fixture(&[
        ("lib.rs", r#"type RULE_TEXT = u8; const RULE_TEXT: &str = "library"; fn run() { Failure::Violation(0, crate::RULE_TEXT); Failure::Violation(0, RULE_TEXT); }"#),
        ("main.rs", r#"const RULE_TEXT: &str = "binary";"#),
    ], false).scan();
    assert_eq!(report.rules, ["library".into()].into());
    assert!(report.failures.is_empty(), "{report:?}");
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
fn a_nested_empty_glob_cannot_obstruct_a_known_constant() {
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
    assert_eq!(report.rules, ["parent".into()].into());
    assert!(report.failures.is_empty(), "{report:?}");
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
            "ambiguous rule constant RULE_TEXT",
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
    assert_ast_refusals(
        &report,
        &["lib.rs:5:5: cannot resolve imported rule constant RULE_TEXT"],
    );
}

#[test]
fn quoted_inline_modules_cannot_share_a_helper_with_another_body() {
    for bodies in [
        r#"pass! { #[cfg(option)] mod chosen { fn emit(rule: &str) { Failure::Violation(0, rule); } } }
           #[cfg(not(option))] mod chosen { fn emit(_: &str) {} fn run() { emit("unraised"); } }"#,
        r#"pass! { #[cfg(option)] mod chosen { fn emit(rule: &str) { Failure::Violation(0, rule); } } }
           pass! { #[cfg(not(option))] mod chosen { fn emit(_: &str) {} fn run() { emit("unraised"); } } }"#,
    ] {
        let source = format!("macro_rules! pass {{ ($item:item) => {{ $item }}; }}\n{bodies}");
        let report = ast_fixture(&[("lib.rs", &source)], false).scan();
        assert_ast_refusal(&report, "module chosen/ has multiple source bodies");
    }
}

#[test]
fn a_local_type_binding_cannot_name_an_outer_helper() {
    let source = r#"
        struct Checker;
        impl Checker { fn emit(rule: &str) { Failure::Violation(0, rule); } }
        struct Other;
        trait Emit { fn emit(text: &str); }
        impl Emit for Other { fn emit(_: &str) {} }
        fn generic<Checker: Emit>() { Checker::emit("type parameter"); }
        fn run() {
            { Checker::emit("block type"); struct Checker; impl Checker { fn emit(_: &str) {} } }
            { Checker::emit("grouped alias"); type Checker = (Other); use crate::Emit; }
            Checker::emit("actual");
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(report.rules, ["actual".into()].into(), "{report:?}");
}

#[test]
fn an_inner_import_cannot_credit_an_enclosing_block_item() {
    let source = r#"
        mod other { pub const RULE_TEXT: &str = "imported"; pub fn emit(_: &str) {} }
        fn run() {
            const RULE_TEXT: &str = "outer text";
            fn emit(rule: &str) { Failure::Violation(0, rule); }
            { Failure::Violation(0, RULE_TEXT); use crate::other::RULE_TEXT; }
            { emit("unraised"); use crate::other::emit; }
            { emit("actual"); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert!(report.rules.contains("actual"), "{report:?}");
    assert!(!report.rules.contains("outer text"), "{report:?}");
    assert!(!report.rules.contains("unraised"), "{report:?}");
    assert!(
        report.rules.contains("imported") || !report.failures.is_empty(),
        "{report:?}"
    );
}

#[test]
fn qualified_paths_use_the_callers_crate_root() {
    let report = ast_fixture(&[
        ("lib.rs", r#"const RULE_TEXT: &str = "library decoy"; fn emit(rule: &str) { Failure::Violation(0, rule); }"#),
        ("worker.rs", r#"mod child; const RULE_TEXT: &str = "worker"; fn emit(_: &str) {}"#),
        ("worker/child.rs", r#"fn run() { Failure::Violation(0, crate::RULE_TEXT); crate::emit("unraised"); }"#),
    ], false).scan();
    assert_eq!(report.rules, ["worker".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn a_bare_helper_path_stays_in_its_own_crate() {
    let report = ast_fixture(&[
        ("lib.rs", r#"mod inner { fn emit(rule: &str) { Failure::Violation(0, rule); } fn run() { emit("actual"); } }"#),
        ("main.rs", "mod inner;"),
        ("inner.rs", r#"fn emit(_: &str) {} fn run() { emit("unraised"); }"#),
    ], false).scan();
    assert_eq!(report.rules, ["actual".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}
#[test]
fn a_quoted_use_cannot_establish_credit() {
    let source = r#"
        macro_rules! pick { (use crate::decoy::$name:ident;) => { let $name = "actual"; } }
        mod decoy { pub const RULE_TEXT: &str = "unraised"; }
        fn run() {
            pick! { use crate::decoy::RULE_TEXT; }
            Failure::Violation(0, RULE_TEXT);
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "opaque pick can declare rule constant RULE_TEXT");
}

#[test]
fn a_nested_module_can_expand_a_block_macro_definition() {
    let source = r#"
        fn run() {
            macro_rules! declare { () => { const RULE_TEXT: &str = "actual"; }; }
            mod nested { declare!(); fn raise() { Failure::Violation(0, RULE_TEXT); } }
        }
    "#;
    let report = ast_fixture(
        &[
            ("lib.rs", source),
            ("other.rs", "const RULE_TEXT: &str = \"unraised\";"),
        ],
        false,
    )
    .scan();
    assert_ast_refusal(
        &report,
        "opaque declare can declare rule constant RULE_TEXT",
    );
}

#[test]
fn a_block_macro_can_obstruct_a_relative_module_path() {
    let source = r#"
        macro_rules! pass { (tag, $item:item) => { $item }; }
        mod labels { pub const RULE_TEXT: &str = "outer"; }
        fn run() {
            { pass!(tag, mod labels { pub const RULE_TEXT: &str = "actual"; });
              Failure::Violation(0, labels::RULE_TEXT); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "opaque pass can declare rule constant RULE_TEXT");
}

#[test]
fn raw_use_in_a_macro_can_obstruct_a_rule_constant() {
    let source = r#"
        macro_rules! pass { (tag, $item:item) => { $item }; }
        mod other { pub const RULE_TEXT: &str = "imported"; }
        const RULE_TEXT: &str = "unraised";
        fn run() {
            pass!(tag, use crate::other::RULE_TEXT;);
            Failure::Violation(0, RULE_TEXT);
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "opaque pass can declare rule constant RULE_TEXT");
}

#[test]
fn a_block_glob_can_obstruct_an_outer_constant() {
    let source = r#"
        mod other { pub const RULE_TEXT: &str = "imported"; }
        const RULE_TEXT: &str = "unraised";
        fn run() {
            use crate::other::*;
            Failure::Violation(0, RULE_TEXT);
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(
        &report,
        "cannot resolve glob-imported rule constant RULE_TEXT",
    );
}

#[test]
fn a_bare_module_helper_is_not_its_imported_namesake() {
    let source = r#"
        mod other { pub(crate) fn emit(_: &str) {} }
        fn emit(rule: &str) { Failure::Violation(0, rule); }
        fn run() { emit("actual"); { emit("unraised"); use crate::other::emit; } }
        mod child { fn emit(_: &str) {} fn run() { emit("also unraised"); let _ = emit; } }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(report.rules, ["actual".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}
#[test]
fn same_named_block_modules_keep_separate_bodies() {
    let source = r#"
        fn first() { mod child {
            fn emit(text: &str) { Failure::Violation(0, text); }
            fn run() { emit("first"); }
        } }
        fn second() { mod child {
            fn emit(_: &str) {}
            fn run() { emit("unraised"); Failure::Violation(0, "second"); }
        } }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(
        report.rules,
        ["first".into(), "second".into()].into(),
        "{report:?}"
    );
    assert!(report.failures.is_empty(), "{report:?}");
}

#[test]
fn a_macro_payload_helper_cannot_make_its_call_a_module_helper_call() {
    let source = r#"
        macro_rules! pass { ($item:item) => { $item }; }
        fn emit(text: &str) { Failure::Violation(0, text); }
        fn run() { pass! { fn emit(_: &str) {} } emit("unraised"); }
        fn outer() { emit("actual"); }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(report.rules, ["actual".into()].into(), "{report:?}");
    assert!(
        matches!(&report.failures[..], [failure]
        if failure.ends_with("opaque pass can shadow helper emit")),
        "{report:?}"
    );
}

#[test]
fn a_quoted_type_rename_is_a_possible_binding() {
    let source = r#"
        macro_rules! discard { ($item:item) => {}; }
        struct Checker;
        impl Checker { fn emit(text: &str) { Failure::Violation(0, text); } }
        struct Other;
        fn run() {
            discard! { use crate::Other as Checker; }
            Checker::emit("actual");
            let _ = Checker::emit;
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(
        &report,
        "opaque discard can shadow helper path Checker::emit",
    );
}

#[test]
fn a_crate_path_sees_the_root_body_it_includes() {
    let roots = [
        ("lib.rs", r#"::core::include!("mod.rs");"#),
        ("worker.rs", r#"::core::include!("mod.rs");"#),
    ];
    for (caller, include) in roots {
        let caller_source = format!(
            r#"{include} fn run() {{ Failure::Violation(0, crate::ROOT_TEXT); crate::emit("included helper"); }}"#
        );
        let report = ast_fixture(&[
            (caller, &caller_source),
            ("mod.rs", r#"const ROOT_TEXT: &str = "included constant"; fn emit(text: &str) { Failure::Violation(0, text); }"#),
        ], false).scan();
        assert_eq!(
            report.rules,
            ["included constant".into(), "included helper".into()].into(),
            "{report:?}"
        );
        assert!(report.failures.is_empty(), "{report:?}");
    }
}

#[test]
fn anchored_and_disjoint_reads_keep_their_rule_constant() {
    let source = r#"
        macro_rules! pass { (tag, $item:item) => { $item }; }
        mod labels { pub const RULE_TEXT: &str = "actual"; }
        fn run() {
            { pass!(tag, mod labels { pub const RULE_TEXT: &str = "inner"; });
              Failure::Violation(0, crate::labels::RULE_TEXT); }
            Failure::Violation(0, labels::RULE_TEXT);
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(report.rules, ["actual".into()].into(), "{report:?}");
    assert!(report.failures.is_empty(), "{report:?}");
}
#[test]
fn a_block_glob_can_shadow_a_relative_qualifier() {
    let source = r#"
        mod labels { pub const RULE_TEXT: &str = "unraised"; }
        mod other { pub mod labels { pub const RULE_TEXT: &str = "imported"; } }
        mod empty {}
        fn run() {
            { use crate::other::*; Failure::Violation(0, labels::RULE_TEXT); }
            { use crate::empty::*; Failure::Violation(0, crate::labels::RULE_TEXT); }
            { use crate::empty::*; Failure::Violation(0, labels::RULE_TEXT); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_eq!(report.rules, ["unraised".into()].into(), "{report:?}");
    assert!(
        matches!(&report.failures[..], [failure]
        if failure.ends_with("cannot resolve glob-imported rule constant RULE_TEXT")),
        "{report:?}"
    );
    let negative = source
        .lines()
        .filter(|line| !line.contains("empty::*"))
        .collect::<Vec<_>>()
        .join("\n");
    let report = ast_fixture(&[("lib.rs", &negative)], false).scan();
    assert_ast_refusal(
        &report,
        "cannot resolve glob-imported rule constant RULE_TEXT",
    );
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
        "cannot resolve rule constant path labels::RULE_TEXT",
    );
}

#[test]
fn a_conditional_import_cannot_prove_a_different_helper_owner() {
    let source = r#"
        struct Checker;
        impl Checker { fn emit(rule: &str) { Failure::Violation(0, rule); } }
        struct Other;
        impl Other { fn emit(_: &str) {} }
        fn run() { #[cfg(option)] use crate::Other as Checker; Checker::emit("possible"); }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "cannot resolve helper path Checker::emit");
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
            "{report:?}"
        );
    }
}

#[test]
fn a_namesake_stringify_can_write_its_operand() {
    let source = r#"
        mod tools { macro_rules! write { ($e:expr) => { $e }; } pub(crate) use write as stringify; }
        fn run() {
            let mut rule = "old";
            tools::stringify!(rule = "changed");
            Failure::Violation(0, rule);
        }
    "#;
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", source)], false).scan(),
        "rule binding can be changed",
    );
}

#[test]
fn macro_definitions_and_item_payloads_can_write_a_local() {
    for body in [
        r#"macro_rules! change { () => { rule = "new"; }; } change!();"#,
        r#"macro_rules! change { (static $name:ident: &str = $value:literal;) => { $name = $value; }; } change! { static rule: &str = "new"; }"#,
    ] {
        let source =
            format!(r#"fn run() {{ let mut rule = "old"; {body} Failure::Violation(0, rule); }}"#);
        assert_ast_refusal(
            &ast_fixture(&[("lib.rs", &source)], false).scan(),
            "rule binding can be changed",
        );
    }
}

#[test]
fn a_quoted_item_does_not_clear_the_local_write_mark() {
    let source = r#"
        macro_rules! discard { ($item:item) => {}; }
        mod other { pub fn rule() {} }
        fn run() {
            let mut rule = "old";
            discard! { use crate::other::rule; }
            rule.clone_from(&"changed");
            Failure::Violation(0, rule);
        }
    "#;
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", source)], false).scan(),
        "rule binding can be changed",
    );
}

#[test]
fn a_ref_mut_binding_can_be_changed_through_its_receiver() {
    let source = r#"fn run() { let ref mut rule = "old"; rule.clone_from(&"changed"); Failure::Violation(0, *rule); }"#;
    let source = source.replace("0, *rule", "0, rule");
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", &source)], false).scan(),
        "rule binding can be changed",
    );
}

#[test]
fn a_conditional_catalog_constant_with_an_alias_is_refused() {
    let source =
        r#"type Text = &'static str; #[cfg(option)] pub const RULE_TEXT: Text = "possible";"#;
    let result = ast_fixture(&[("lib.rs", source)], false).catalog_constants("lib.rs");
    assert!(
        matches!(&result, Err(message) if message.ends_with("conditional rule constant RULE_TEXT")),
        "{result:?}"
    );
}

#[test]
fn an_empty_inner_glob_keeps_the_outer_glob_in_the_search() {
    let source = r#"
        const RULE_TEXT: &str = "unraised";
        mod suppliers { pub const RULE_TEXT: &str = "actual"; }
        mod empty {}
        mod readers {
            use crate::suppliers::*;
            fn run() { use crate::empty::*; Failure::Violation(0, RULE_TEXT); }
        }
    "#;
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", source)], false).scan(),
        "cannot resolve glob-imported rule constant RULE_TEXT",
    );
}
#[test]
fn a_conditional_reexport_leaves_its_glob_in_the_search() {
    let source = r#"
        pub const RULE_TEXT: &str = "unraised";
        mod actual { pub const RULE_TEXT: &str = "actual"; }
        mod bridge { #[cfg(option)] pub use crate::RULE_TEXT; pub use crate::actual::*; }
        mod readers { use crate::bridge::*; fn run() { Failure::Violation(0, RULE_TEXT); } }
    "#;
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", source)], false).scan(),
        "cannot resolve glob-imported rule constant RULE_TEXT",
    );
}

#[test]
fn an_unindexed_glob_is_not_an_empty_module() {
    let source = r#"
        const RULE_TEXT: &str = "unraised";
        mod readers { use external::*; fn run() { Failure::Violation(0, RULE_TEXT); } }
    "#;
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", source)], false).scan(),
        "cannot resolve glob-imported rule constant RULE_TEXT",
    );
}

#[test]
fn a_cfg_consumed_by_a_macro_leaves_declaration_evidence() {
    let source = r#"
        macro_rules! live { (#[cfg(any())] $item:item) => { $item }; }
        mod remote { pub const RULE_TEXT: &str = "unraised"; }
        mod reader {
            use crate::remote::*;
            live! { #[cfg(any())] const RULE_TEXT: &str = "actual"; }
            fn run() { Failure::Violation(0, RULE_TEXT); }
        }
    "#;
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", source)], false).scan(),
        "opaque live can declare rule constant RULE_TEXT",
    );
}
#[test]
fn a_generated_wrapper_cannot_supply_the_standard_constructor() {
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
    let report = ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.forwarded.len(), 1, "{report:?}");
    for reason in [
        "declares the forwarded wrapper name Some",
        "unsupported forwarded return",
    ] {
        assert!(
            report.failures.iter().any(|error| error.ends_with(reason)),
            "{report:?}"
        );
    }
}

#[test]
fn a_written_macro_import_can_obstruct_its_introduced_name() {
    for body in [
        r#"macro_rules! declare { () => { use $crate::other::RULE_TEXT; }; } declare!();"#,
        r#"macro_rules! declare { (use $($source:tt)*) => { use $($source)*; }; } declare!(use crate::other::RULE_TEXT);"#,
    ] {
        let source = format!(
            r#"
            const RULE_TEXT: &str = "unraised";
            mod other {{ pub const RULE_TEXT: &str = "actual"; }}
            fn run() {{ {body} Failure::Violation(0, RULE_TEXT); }}
        "#
        );
        assert_ast_refusal(
            &ast_fixture(&[("lib.rs", &source)], false).scan(),
            "opaque declare can declare rule constant RULE_TEXT",
        );
    }
}
#[test]
fn attributes_keep_their_own_opaque_evidence() {
    let source = r#"
        #[allow(dead_code)]
        #[opaque(const RULE_TEXT: &str = "hidden";)]
        fn unused() {}
        pub fn run() { Failure::Violation(0, RULE_TEXT); }
    "#;
    let report = ast_fixture(
        &[
            ("lib.rs", source),
            ("remote.rs", "pub const RULE_TEXT: &str = \"decoy\";"),
        ],
        true,
    )
    .scan();
    assert_ast_refusal(
        &report,
        "opaque attribute opaque can declare rule constant RULE_TEXT",
    );
}

#[test]
fn a_scope_uses_the_selected_declaration_even_at_coincident_positions() {
    let source = r#"
        macro_rules! pass { (tag, $item:item) => { $item }; }
        fn run() {
            const RULE_TEXT: &str = "decoy";
            { pass!(tag, const RULE_TEXT: &str = "inner";); Failure::Violation(0, RULE_TEXT); }
        }
    "#;
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert_ast_refusal(&report, "opaque pass can declare rule constant RULE_TEXT");
}
