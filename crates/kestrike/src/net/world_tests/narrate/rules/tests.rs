//! The rule catalog checks require every raised text and every declared
//! forwarding site to appear in the source scan.

mod syntax;

use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

use super::{
    CLUSTER, CLUSTER_SHARED, HISTORY_SHARED, ORACLE, WORLD, listing, resolve, scoped, texts,
};

/// How a rule a scanned site forwards reaches it, for a site whose rule is
/// neither written there nor a parameter of its helper.
enum Forward {
    /// The site re-raises a rule another scanned producer raised, or one a
    /// history or reduction catalog declares from them.
    Raised,
    /// The named function supplies rules through explicit returns and tail expressions.
    Returns(&'static str),
}

/// Every forwarding site: its file, enclosing function and argument.
const FORWARDS: [(&str, &str, &str, Forward); 14] = [
    (
        "net/world_tests/histories/restarts.rs",
        "judge_recovered",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/warm_loads.rs",
        "judged",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/silent_owners.rs",
        "judge_result",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/incidents/unknowns.rs",
        "u3_judge",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/incidents.rs",
        "judge_record",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/bundle.rs",
        "judge_recovery",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories.rs",
        "failure",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories.rs",
        "ends_as_declared",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories.rs",
        "misread_failed",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/replay.rs",
        "conditions",
        "rule",
        Forward::Raised,
    ),
    ("net/world_tests/schedule.rs", "of", "rule", Forward::Raised),
    (
        "net/world_tests/cluster.rs",
        "collected",
        "rule",
        Forward::Returns("binding_rule"),
    ),
    (
        "net/world_tests/cluster.rs",
        "check",
        "rule",
        Forward::Returns("binding_rule"),
    ),
    (
        "net/world_tests/cluster.rs",
        "take_acknowledgments",
        "rule",
        Forward::Returns("binding_rule"),
    ),
];

/// Every difference between `rules` and `catalog`, each side named.
fn differences(rules: &BTreeSet<String>, catalog: &BTreeSet<String>) -> Vec<String> {
    let mut out: Vec<String> = rules
        .difference(catalog)
        .map(|rule| format!("raised but not cataloged: {rule:?}"))
        .collect();
    out.extend(
        catalog
            .difference(rules)
            .map(|rule| format!("cataloged but never raised: {rule:?}")),
    );
    out
}

fn corpus() -> &'static syntax::Corpus {
    static CORPUS: std::sync::LazyLock<syntax::Corpus> =
        std::sync::LazyLock::new(|| syntax::Corpus::new(&syntax::read(), true));
    &CORPUS
}

/// Every violation a non-test source can raise resolves to texts, and
/// those texts are exactly the catalog's, and every forwarding entry
/// names a site. The scan reaches every producer
/// family: the observer's, the oracle's, the mixed world's and histories'
/// and the cluster checker's, each through its own helper, so a scan that
/// finds nothing cannot pass.
#[test]
fn every_violation_rule_producer_is_cataloged() {
    let scan = corpus().scan();
    assert!(scan.failures.is_empty(), "{:#?}", scan.failures);
    assert_eq!(
        scan.forwarded.len(),
        FORWARDS.len(),
        "a forwarding entry names no site"
    );
    let catalog: BTreeSet<String> = texts().map(str::to_owned).collect();
    assert_eq!(catalog.len(), texts().count(), "a text is cataloged twice");
    let found = differences(&scan.rules, &catalog);
    assert!(found.is_empty(), "{found:#?}");
    for (group, name) in [
        ("net/world_tests/histories/", "fail"),
        ("net/world_tests/cluster/", "violation"),
        ("net/world_tests/cluster/", "foreign"),
        ("oracle/custody/", "fail"),
        ("oracle/clients/", "fail"),
    ] {
        assert!(
            scan.helpers
                .iter()
                .any(|helper| helper.0 == group && helper.1 == name),
            "no helper {name} in {group}: {:?}",
            scan.helpers
        );
    }
    for rule in [
        "a bound slot's record fails its header or chunk checks",
        "a lost fragment's source was released before its receipt",
        "unrelated work stalled or read bytes outside the visible versions",
        "a PUT frame naming a GET changed more than its counter",
        "an owner binds a version it reported as not published",
        "host loss replaced a retained cut with a cold start",
        "no legal order of the key's operations",
        "an upload collected as published without its result",
    ] {
        assert!(scan.rules.contains(rule), "{rule}");
    }
}

#[test]
fn opaque_constant_headers_block_remote_rule_credit() {
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let sink = "fn raise() { Failure::Violation(0, RULE_TEXT); }";
    for header in [
        "Kind, const RULE_TEXT: &str",
        "< const RULE_TEXT: &str",
        "[tag] const RULE_TEXT: &str",
        "const RULE_TEXT",
        "'const RULE_TEXT",
    ] {
        let hidden = format!("wrap! {{ {header} = \"hidden\"; }}");
        let local = format!("{hidden}\n{sink}");
        for (inputs, file) in [
            (
                vec![("fixture.rs", local.as_str()), ("remote.rs", remote)],
                "fixture.rs",
            ),
            (
                vec![
                    ("fixture.rs", sink),
                    ("remote.rs", remote),
                    ("third.rs", hidden.as_str()),
                ],
                "third.rs",
            ),
        ] {
            let mut inputs = inputs;
            for _ in 0..2 {
                let report = ast_fixture(&inputs, false).scan();
                assert!(report.rules.is_empty(), "{header}: {report:?}");
                assert_eq!(
                    report.failures,
                    [format!(
                        "{file}:1:1: opaque wrap can declare rule constant RULE_TEXT"
                    )]
                );
                inputs.reverse();
            }
        }
        let own = format!("{local}\nconst RULE_TEXT: &str = \"own\";");
        assert_ast_rules(
            ast_fixture(&[("fixture.rs", &own), ("remote.rs", remote)], false).scan(),
            &["own"],
        );
    }
}

#[test]
fn same_module_labels_in_different_files_do_not_waive_the_opaque_header() {
    let sink = r#"wrap! { tag, const RULE_TEXT: &str = "hidden"; } fn run() { Violation { rule: RULE_TEXT }; }"#;
    let remote = "const RULE_TEXT: &str = \"separate root\";";
    let report = ast_fixture(&[("lib.rs", sink), ("main.rs", remote)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["lib.rs:1:1: opaque wrap can declare rule constant RULE_TEXT"]
    );
    let own = format!("{sink}\nconst RULE_TEXT: &str = \"same source\";");
    assert_ast_rules(
        ast_fixture(&[("lib.rs", &own), ("main.rs", remote)], false).scan(),
        &["same source"],
    );
}

#[test]
fn equal_module_labels_do_not_break_a_nonlocal_constant_tie() {
    let report = ast_fixture(
        &[
            ("lib.rs", "fn raise() { Failure::Violation(0, RULE_TEXT); }"),
            ("main.rs", "const RULE_TEXT: &str = \"other root\";"),
            ("x.rs", "const RULE_TEXT: &str = \"other file\";"),
        ],
        false,
    )
    .scan();
    assert_ast_refusal(&report, "ambiguous rule constant RULE_TEXT");
}

#[test]
fn item_macro_arguments_and_block_macros_can_obstruct_a_constant() {
    let definition =
        r#"macro_rules! declare { ($name:ident) => { const $name: &str = "hidden"; }; }"#;
    let sink = "fn raise() { Violation { rule: RULE_TEXT }; }";
    let remote = "const RULE_TEXT: &str = \"visible\";";
    let other = format!("{definition}\ndeclare!(RULE_TEXT);\n{sink}");
    let report = ast_fixture(&[("fixture.rs", &other), ("remote.rs", remote)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:2:1: opaque declare can declare rule constant RULE_TEXT"]
    );
    let control = format!("{definition}\nfn ordinary() {{ assert_eq!(text, RULE_TEXT); }}\n{sink}");
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", &control), ("remote.rs", remote)], false).scan(),
        &["visible"],
    );
    let child = format!("{definition}\ndeclare!(RULE_TEXT);\nmod child {{ use super::*; {sink} }}");
    assert_ast_refusal(
        &ast_fixture(&[("fixture.rs", &child), ("remote.rs", remote)], false).scan(),
        "opaque declare can declare rule constant RULE_TEXT",
    );

    let unrelated = r#"fn before() { wrap! { const RULE_TEXT: &str = "hidden elsewhere"; } }"#;
    let same_file = format!("{remote}\n{unrelated}\n{sink}");
    assert_ast_rules(ast_scan(&same_file), &["visible"]);
    let disjoint = format!("{unrelated}\n{sink}");
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", &disjoint), ("remote.rs", remote)], false).scan(),
        &["visible"],
    );
    let sibling_block = r#"fn raise() { { wrap! { const RULE_TEXT: &str = "sibling"; } } Violation { rule: RULE_TEXT }; }"#;
    assert_ast_rules(
        ast_fixture(
            &[("fixture.rs", sibling_block), ("remote.rs", remote)],
            false,
        )
        .scan(),
        &["visible"],
    );
    let in_block = format!(
        "{remote}\nfn raise() {{ wrap! {{ const RULE_TEXT: &str = \"hidden here\"; }} Violation {{ rule: RULE_TEXT }}; }}"
    );
    let report = ast_scan(&in_block);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(report.failures[0].ends_with("opaque wrap can declare rule constant RULE_TEXT"));
    for invocation in ["declare!();", "declare!(pub);", "crate::declare!();"] {
        let block_definition = format!(
            "const RULE_TEXT: &str = \"cataloged\";\nmacro_rules! declare {{ ($($v:vis)?) => {{ $($v)? const RULE_TEXT: &str = \"uncataloged\"; }}; }}\npub fn run() {{ {invocation} Failure::Violation(0, RULE_TEXT); }}"
        );
        assert_ast_refusal(
            &ast_scan(&block_definition),
            "opaque declare can declare rule constant RULE_TEXT",
        );
    }
    let elsewhere = "const RULE_TEXT: &str = \"cataloged\";\nmacro_rules! declare { () => { const RULE_TEXT: &str = \"uncataloged\"; }; }\nfn other() { declare!(); }\npub fn run() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_rules(ast_scan(elsewhere), &["cataloged"]);
}

#[test]
fn opaque_block_declarations_obstruct_the_constant_read() {
    let declared = "opaque wrap can declare rule constant RULE_TEXT";
    for (source, refusal) in [
        (
            r#"const RULE_TEXT: &str = "module decoy";
            fn raise() { Failure::Violation(0, RULE_TEXT); wrap!(RULE_TEXT); }"#,
            declared,
        ),
        (
            r#"fn raise() { const RULE_TEXT: &str = "outer decoy";
            { Failure::Violation(0, RULE_TEXT); wrap! { const RULE_TEXT: &str = "generated"; } }
        }"#,
            "unsupported named rule source",
        ),
        (
            r#"fn outer() { const RULE_TEXT: &str = "outer decoy";
            fn raise() { wrap! { words, const RULE_TEXT: &str = "generated"; }
                Failure::Violation(0, RULE_TEXT); }
            raise();
        }"#,
            "unsupported named rule source",
        ),
        (
            r#"const RULE_TEXT: &str = "before shadow";
        fn raise() {
            let saved = RULE_TEXT;
            { wrap! { const RULE_TEXT: &str = "generated"; } Failure::Violation(0, saved); }
        }"#,
            declared,
        ),
        (
            r#"fn raise() {
        wrap!(RULE_TEXT);
        { const RULE_TEXT: &str = "own block"; Failure::Violation(0, RULE_TEXT); }
    }"#,
            declared,
        ),
    ] {
        assert_ast_refusal(&ast_scan(source), refusal);
    }
    assert_ast_refusal(
        &ast_scan(
            r#"wrap! { fn raise() { const RULE_TEXT: &str = "quoted"; Failure::Violation(0, RULE_TEXT); } }"#,
        ),
        "a macro's input declares the rule constant",
    );
}

#[test]
fn opaque_declarations_block_remote_and_ancestor_fallback() {
    let remote = "const RULE_TEXT: &str = \"remote decoy\";";
    for macro_call in [
        r#"wrap! { trait Example { const RULE_TEXT: &str = "marked"; } }"#,
        r#"wrap!(tag, static mut RULE_TEXT: &str = "marked";);"#,
        r#"wrap!(tag, use other::{VALUE as RULE_TEXT};);"#,
    ] {
        let root = format!("{macro_call}\nfn raise() {{ Failure::Violation(0, RULE_TEXT); }}");
        let report = ast_fixture(&[("lib.rs", &root), ("remote.rs", remote)], false).scan();
        assert_ast_refusal(&report, "opaque wrap can declare rule constant RULE_TEXT");
    }
    let root = r#"wrap!(RULE_TEXT);
        mod child { use super::*; fn raise() { Failure::Violation(0, RULE_TEXT); } }"#;
    let report = ast_fixture(&[("lib.rs", root), ("remote.rs", remote)], false).scan();
    assert_ast_refusal(&report, "opaque wrap can declare rule constant RULE_TEXT");
    let own = format!("const RULE_TEXT: &str = \"parent\";\n{root}");
    assert_ast_refusal(
        &ast_scan(&own),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
}

#[test]
fn a_conditional_constant_cannot_waive_an_opaque_alternative() {
    let source = r#"
        #[cfg(option)] const RULE_TEXT: &str = "unavailable to caller";
        #[cfg(not(option))] wrap! { const RULE_TEXT: &str = "generated"; }
        #[cfg(not(option))] fn raise() { Failure::Violation(0, RULE_TEXT); }
    "#;
    assert_ast_refusal(&ast_scan(source), "conditional rule binding");
    let nested = r#"
        #[cfg(option)] mod outer { pub mod inner { pub const RULE_TEXT: &str = "possible"; } }
        fn raise() { Failure::Violation(0, outer::inner::RULE_TEXT); }
    "#;
    assert_ast_refusal(&ast_scan(nested), "conditional rule binding");
    let file = "#![cfg(option)]\nconst RULE_TEXT: &str = \"possible\";\nfn raise() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_refusal(&ast_scan(file), "conditional rule binding");
    for catalog in [
        r#"#[cfg(option)] const SAVED: &str = "possible";"#,
        r#"#[cfg(option)] mod gated { pub const SAVED: &str = "possible"; }"#,
        r#"#![cfg(option)] const SAVED: &str = "possible";"#,
        r#"type Rule = &'static str; #[cfg(option)] const SAVED: Rule = "possible";"#,
    ] {
        let corpus = ast_fixture(&[("catalog.rs", catalog)], false);
        let refusal = corpus.catalog_constants("catalog.rs").unwrap_err();
        assert!(
            refusal.ends_with("conditional rule constant SAVED"),
            "{refusal}"
        );
    }
}

#[test]
fn macro_definition_markers_cover_variant_and_attribute_parameters() {
    for (name, marker, text) in [
        (
            "raise",
            "a rule sink",
            r#"macro_rules! raise { ($variant:ident) => { Failure::$variant(0, "hidden") }; } fn run() { raise!(Violation); }"#,
        ),
        (
            "load",
            "a module declaration",
            r#"macro_rules! load { ($attr:meta) => { #[$attr] pub mod child; }; } load!(path = "elsewhere.rs");"#,
        ),
    ] {
        let report = ast_scan(text);
        assert_ast_refusals(
            &report,
            &[&format!("fixture.rs:1:1: opaque {name} can hide {marker}")],
        );
    }
}

#[test]
fn constant_headers_in_macro_input_block_remote_rule_credit() {
    let sink = "fn caller() { Failure::Violation(0, RULE_TEXT); }";
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let scan = |files: &[(&str, &str)], reversed: bool| {
        let mut input: Vec<_> = files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect();
        if reversed {
            input.reverse();
        }
        syntax::Corpus::new(&input, false).scan()
    };
    for (hidden, expected) in [
        (
            "wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            &[("1:15", "wrap", true)][..],
        ),
        (
            "wrap! { impl Kind { const RULE_TEXT: &str = \"hidden\"; } }",
            &[("1:27", "wrap", true)],
        ),
        (
            "wrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; } }",
            &[("1:28", "wrap", true)],
        ),
        (
            "outer! { wrap! { const RULE_TEXT: &str = \"hidden\"; } }",
            &[("1:1", "outer", false), ("1:24", "wrap", true)],
        ),
        (
            "macro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            &[("1:1", "declare", true)],
        ),
        (
            "macro_rules! declare { () => { const RULE_TEXT: ::text::Rule = \"hidden\"; }; }",
            &[("1:1", "declare", true)],
        ),
        (
            "#[doc = stringify!(const RULE_TEXT: &str = \"hidden\";)] fn note() {}",
            &[("1:9", "stringify", true)],
        ),
    ] {
        let own = format!("{hidden}\n{sink}");
        let bare = format!("\n{sink}");
        for (files, at) in [
            (
                &[("fixture.rs", own.as_str()), ("remote.rs", remote)][..],
                "fixture.rs",
            ),
            (
                &[
                    ("fixture.rs", bare.as_str()),
                    ("remote.rs", remote),
                    ("z.rs", hidden),
                ][..],
                "z.rs",
            ),
        ] {
            for reversed in [false, true] {
                let report = scan(files, reversed);
                assert!(report.rules.is_empty(), "{hidden}: {report:?}");
                // A word marker obstructs a read of its own module alone, and a
                // header obstructs a remote read as well.
                let failures: Vec<String> = expected
                    .iter()
                    .filter(|(_, _, remote)| *remote || at == "fixture.rs")
                    .map(|(place, origin, _)| {
                        format!("{at}:{place}: opaque {origin} can declare rule constant RULE_TEXT")
                    })
                    .collect();
                assert_eq!(report.failures, failures, "{hidden}");
            }
        }
        let declared = format!("const RULE_TEXT: &str = \"own\";\n{sink}");
        let report = scan(&[("z.rs", hidden), ("fixture.rs", &declared)], false);
        assert_eq!(report.rules, [String::from("own")].into(), "{hidden}");
        assert!(report.failures.is_empty(), "{hidden}: {report:?}");
    }
    let read = format!("const RULE_TEXT: &str = \"own\";\nwrap! {{ {sink} }}");
    let report = scan(&[("fixture.rs", &read)], false);
    assert_eq!(report.rules, [String::from("own")].into());
    assert!(report.failures.is_empty(), "{report:?}");
    let shadowed = "const RULE_TEXT: &str = \"own\";\nwrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; Failure::Violation(0, RULE_TEXT); } }";
    let report = scan(&[("fixture.rs", shadowed)], false);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:2:56: a macro's input declares the rule constant"]
    );
    for (block, outcome) in [
        ("const RULE_TEXT: &str = \"inner\";", Ok("inner")),
        (
            "const RULE_TEXT: &str = \"inner\"; show!(RULE_TEXT);",
            Ok("inner"),
        ),
        (
            "#[cfg(any())] const RULE_TEXT: &str = \"inner\";",
            Ok("own"),
        ),
        (
            "wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            Err(&["3:15: opaque wrap can declare rule constant RULE_TEXT"][..]),
        ),
        (
            "wrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; } }",
            Err(&["3:28: opaque wrap can declare rule constant RULE_TEXT"]),
        ),
        (
            "wrap! { impl Kind { const RULE_TEXT: &str = \"hidden\"; } }",
            Err(&["3:27: opaque wrap can declare rule constant RULE_TEXT"]),
        ),
        (
            "wrap! { static RULE_TEXT: &str = \"hidden\"; }",
            Err(&["3:16: opaque wrap can declare rule constant RULE_TEXT"]),
        ),
        (
            "outer! { wrap! { const RULE_TEXT: &str = \"hidden\"; } }",
            Err(&[
                "3:1: opaque outer can declare rule constant RULE_TEXT",
                "3:24: opaque wrap can declare rule constant RULE_TEXT",
            ]),
        ),
        (
            "wrap! { const RULE_TEXT = \"hidden\"; }",
            Err(&["3:1: opaque wrap can declare rule constant RULE_TEXT"]),
        ),
        (
            "wrap!(Kind, const RULE_TEXT: &str = \"hidden\");",
            Err(&["3:1: opaque wrap can declare rule constant RULE_TEXT"]),
        ),
        (
            "declare!(RULE_TEXT);",
            Err(&["3:1: opaque declare can declare rule constant RULE_TEXT"]),
        ),
        (
            "macro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            Err(&["3:1: opaque declare can declare rule constant RULE_TEXT"]),
        ),
        (
            "#[cfg(any())] wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            Ok("own"),
        ),
        ("wrap! { fn inner() {} }", Ok("own")),
        ("show!(OTHER_TEXT);", Ok("own")),
        (
            "#[cfg(not(unix))] const RULE_TEXT: &str = \"other\"; #[cfg(unix)] declare!(RULE_TEXT);",
            Err(&["3:65: opaque declare can declare rule constant RULE_TEXT"]),
        ),
        (
            "#[cfg_attr(unix, cfg(any()))] const RULE_TEXT: &str = \"other\"; #[cfg(unix)] declare!(RULE_TEXT);",
            Err(&["3:77: opaque declare can declare rule constant RULE_TEXT"]),
        ),
        (
            "const RULE_TEXT: &str = \"inner\"; #[cfg(unix)] show!(RULE_TEXT);",
            Ok("inner"),
        ),
        (
            "#[cfg(any())] macro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            Ok("own"),
        ),
    ] {
        let source = format!(
            "const RULE_TEXT: &str = \"own\";\nfn caller() {{\n{block}\nFailure::Violation(0, RULE_TEXT);\n}}"
        );
        let report = scan(&[("fixture.rs", &source)], false);
        match outcome {
            Ok(rule) => {
                assert_eq!(report.rules, [String::from(rule)].into(), "{block}");
                assert!(report.failures.is_empty(), "{block}: {report:?}");
            }
            Err(failures) => {
                assert!(report.rules.is_empty(), "{block}: {report:?}");
                let failures: Vec<_> = failures
                    .iter()
                    .map(|failure| format!("fixture.rs:{failure}"))
                    .collect();
                assert_eq!(report.failures, failures, "{block}");
            }
        }
    }
    for (source, failures) in [
        (
            "fn caller() {\nFailure::Violation(0, RULE_TEXT);\nwrap! { const RULE_TEXT: &str = \"hidden\"; }\n}",
            &["fixture.rs:4:15: opaque wrap can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nwrap! { const RULE_TEXT: &str = \"hidden\"; }\nfn inner() {\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            &["fixture.rs:3:15: opaque wrap can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            &["fixture.rs:4:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn inner() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            &["fixture.rs:4:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nconst rule_text: &str = \"inner\";\n{\nwrap! { const rule_text: &str = \"hidden\"; }\nFailure::Violation(0, rule_text);\n}\n}",
            &["fixture.rs:6:1: a macro's input declares the rule constant"][..],
        ),
        (
            "fn caller() {\nconst rule_text: &str = \"inner\";\n{\ndeclare!(rule_text);\nFailure::Violation(0, rule_text);\n}\n}",
            &["fixture.rs:6:1: a macro's input declares the rule constant"][..],
        ),
        (
            "fn caller() {\nlet rule = \"old\";\n{\nwrap! { static rule: &str = \"hidden\"; }\nViolation { rule };\n}\n}",
            &["fixture.rs:6:13: a macro's input declares the rule constant"][..],
        ),
        (
            "fn caller() {\nlet rule = \"old\";\n{\nwrap!([tag] static mut rule: &str = \"hidden\";);\nViolation { rule };\n}\n}",
            &["fixture.rs:6:13: a macro's input declares the rule constant"][..],
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nwrap! { macro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; } }\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            &[
                "fixture.rs:4:1: opaque wrap can declare rule constant RULE_TEXT",
                "fixture.rs:4:9: opaque hide can declare rule constant RULE_TEXT",
            ][..],
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            &["fixture.rs:3:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn inner() {\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            &["fixture.rs:3:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\ndefine!(hide, RULE_TEXT);\n{\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            &["fixture.rs:3:1: opaque define can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nFailure::Violation(0, RULE_TEXT);\n}",
            &["fixture.rs:4:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nwrap! { macro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; } }\nFailure::Violation(0, RULE_TEXT);\n}",
            &[
                "fixture.rs:4:1: opaque wrap can declare rule constant RULE_TEXT",
                "fixture.rs:4:9: opaque hide can declare rule constant RULE_TEXT",
            ][..],
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\nconst RULE_TEXT: &str = \"inner\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            &["fixture.rs:3:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn inner() {\nconst RULE_TEXT: &str = \"inner\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            &["fixture.rs:3:1: opaque hide can declare rule constant RULE_TEXT"][..],
        ),
    ] {
        let source = format!("const RULE_TEXT: &str = \"own\";\n{source}");
        let report = scan(&[("fixture.rs", &source)], false);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures, failures, "{source}");
    }
    let source = "const RULE_TEXT: &str = \"own\";\nfn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nmod inner {\nconst RULE_TEXT: &str = \"inner\";\nfn run() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}";
    let report = scan(&[("fixture.rs", source)], false);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:3:1: opaque hide can declare rule constant RULE_TEXT"]
    );
    for source in [
        "fn caller() {\n{\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n}\n{\nconst RULE_TEXT: &str = \"inner\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
        "fn caller() {\n{\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n}\nfn inner() {\nconst RULE_TEXT: &str = \"inner\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
        "fn caller() {\nconst rule_text: &str = \"inner\";\n{\ndeclare!(rule_text);\ntake(&mut rule_text);\n}\nFailure::Violation(0, rule_text);\n}",
    ] {
        let source = format!("const RULE_TEXT: &str = \"own\";\n{source}");
        let report = scan(&[("fixture.rs", &source)], false);
        assert_eq!(report.rules, [String::from("inner")].into(), "{source}");
        assert!(report.failures.is_empty(), "{source}: {report:?}");
    }
}

#[test]
fn a_block_constant_under_a_configuration_attribute_fails_the_scan() {
    let refusal = "conditional rule binding";
    for block in [
        "#[cfg(unix)] const RULE_TEXT: &str = \"unix\"; #[cfg(not(unix))] const RULE_TEXT: &str = \"other\";",
        "#[cfg(not(unix))] const RULE_TEXT: &str = \"other\"; #[cfg(unix)] const RULE_TEXT: &str = \"unix\";",
        "#[cfg(unix)] static RULE_TEXT: &str = \"unix\"; #[cfg(not(unix))] const RULE_TEXT: &str = \"other\";",
        "#[cfg(unix)] use remote::RULE_TEXT; #[cfg(not(unix))] const RULE_TEXT: &str = \"other\";",
        "#[cfg(unix)] use remote::HIDDEN as RULE_TEXT; #[cfg(not(unix))] const RULE_TEXT: &str = \"other\";",
        "#[cfg(unix)] unsafe extern \"C\" { static RULE_TEXT: &'static str; } #[cfg(not(unix))] const RULE_TEXT: &str = \"other\";",
        "#[cfg(not(unix))] const RULE_TEXT: &str = \"other\";",
        "#[cfg_attr(unix, cfg(any()))] const RULE_TEXT: &str = \"other\";",
    ] {
        let source = format!(
            "const RULE_TEXT: &str = \"own\";\nfn caller() {{\n{block}\nFailure::Violation(0, RULE_TEXT);\n}}"
        );
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{block}: {report:?}");
        assert_eq!(
            report.failures,
            [format!("fixture.rs:4:1: {refusal}")],
            "{block}"
        );
    }
    for (source, place) in [
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"outer text\";\n{\n#[cfg(not(unix))] const RULE_TEXT: &str = \"inner text\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "5:1",
        ),
        (
            "fn caller() {\n#[cfg(unix)] use remote::rule_text; #[cfg(not(unix))] const rule_text: &str = \"other\";\nFailure::Violation(0, rule_text);\n}",
            "3:1",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(
            report.failures,
            [format!("fixture.rs:{place}: {refusal}")],
            "{source}"
        );
    }
    for block in [
        "use remote::OTHER_TEXT; const RULE_TEXT: &str = \"inner\";",
        "#[cfg(unix)] const OTHER_TEXT: &str = \"else\"; const RULE_TEXT: &str = \"inner\";",
    ] {
        let source = format!(
            "const RULE_TEXT: &str = \"own\";\nfn caller() {{\n{block}\nFailure::Violation(0, RULE_TEXT);\n}}"
        );
        assert_ast_rules(ast_scan(&source), &["inner"]);
    }
}

/// The scanner rejects a rule constant when a nested block, nested function, or inline module
/// invokes an enclosing macro that can declare the constant.
#[test]
fn macro_constants_reach_the_scopes_that_invoke_a_macro() {
    let macros = "macro_rules! define { ($m:ident, $c:ident) => { macro_rules! $m { () => { const $c: &str = \"hidden\"; }; } }; } macro_rules! declare { ($c:ident) => { const $c: &str = \"hidden\"; }; } macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }";
    let scan = |source: &str| {
        let source = format!("const RULE_TEXT: &str = \"own\"; {macros}\n{source}");
        ast_fixture(&[("fixture.rs", &source)], false).scan()
    };
    for (source, failure) in [
        (
            "fn caller() {\ndefine!(hide, R);\nconst R: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, R);\n}\n}",
            "7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst R: &str = \"inner\";\ndefine!(hide, R);\n{\nhide!();\nFailure::Violation(0, R);\n}\n}",
            "7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { declare!(rule_text); }; }\nconst rule_text: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, rule_text);\n}\n}",
            "7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst rule_text: &str = \"inner\";\nmacro_rules! hide { () => { declare!(rule_text); }; }\n{\nhide!();\nFailure::Violation(0, rule_text);\n}\n}",
            "7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\ndefine!(hide, RULE_TEXT);\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "4:1: opaque define can declare rule constant RULE_TEXT",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\ndefine!(hide, RULE_TEXT);\nfn inner() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "4:1: opaque define can declare rule constant RULE_TEXT",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\ndefine!(hide, RULE_TEXT);\nmod inner {\nfn run() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            "8:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const rule: &str = \"hidden\"; }; }\nlet rule = \"old\";\n{\nhide!();\nViolation { rule };\n}\n}",
            "7:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const rule: &str = \"hidden\"; }; }\nlet rule = \"old\";\n{\nother!();\nViolation { rule };\n}\n}",
            "7:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { declare!(rule); }; }\nlet rule = \"old\";\n{\nhide!();\nViolation { rule };\n}\n}",
            "7:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nwrap! { macro_rules! hide { () => { declare!(rule); }; } }\nlet rule = \"old\";\n{\nhide!();\nViolation { rule };\n}\n}",
            "7:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { use remote::HIDDEN as rule; }; }\nfn inner(rule: &str) {\nhide!();\nViolation { rule };\n}\ninner(\"old\");\n}",
            "6:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! choose { () => { use crate::names::rule; }; }\nlet rule = \"old\";\n{\nchoose!();\nFailure::Violation(0, rule);\n}\n}",
            "7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\ninstall!(RULE_TEXT);\nmod inner {\nemit!(tag);\npub fn raise() -> Failure {\nFailure::Violation(0, RULE_TEXT)\n}\n}\n}",
            "5:1: opaque emit can declare rule constant RULE_TEXT",
        ),
        (
            "fn caller() {\ninstall!(RULE_TEXT);\nmod inner {\nimpl Kind {\nemit!(tag);\npub fn raise() -> Failure {\nFailure::Violation(0, RULE_TEXT)\n}\n}\n}\n}",
            "6:1: opaque emit can declare rule constant RULE_TEXT",
        ),
        (
            "fn caller() {\ninstall!(RULE_TEXT);\nmod inner {\ntrait Kind {\nemit!(tag);\nfn raise() -> Failure {\nFailure::Violation(0, RULE_TEXT)\n}\n}\n}\n}",
            "6:1: opaque emit can declare rule constant RULE_TEXT",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const rule: &str = \"hidden\"; }; }\nfn inner(rule: &str) {\n{\nhide!();\nViolation { rule };\n}\n}\ninner(\"old\");\n}",
            "7:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const rule: &str = \"hidden\"; }; }\nlet send = |rule: &str| {\n{\nhide!();\nViolation { rule };\n}\n};\nsend(\"old\");\n}",
            "7:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const send: fn(&str) = other; }; }\nlet send = |rule: &str| Violation { rule };\n{\nhide!();\nsend(\"old\");\n}\n}",
            "4:37: send can be reassigned",
        ),
    ] {
        let report = scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(
            report.failures,
            [format!("fixture.rs:{failure}")],
            "{source}"
        );
    }
    let report = scan(
        "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\ndefine!(hide, RULE_TEXT);\n{\nFailure::Violation(0, RULE_TEXT);\n}\n}",
    );
    assert_eq!(report.rules, [String::from("inner")].into());
    assert!(report.failures.is_empty(), "{report:?}");
}

/// The scanner refuses `RULE_TEXT` in an inline module where a macro can declare it, when a
/// same-named inline module of another block declares it.
#[test]
fn twin_inline_modules_keep_a_macro_constant_in_the_ranking() {
    let twin = "fn second() {\nmod inner {\nconst RULE_TEXT: &str = \"twin\";\n}\n}";
    for (first, failures) in [
        (
            "fn first() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nmod inner {\nconst RULE_TEXT: &str = \"inner\";\nfn run() {\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            &["fixture.rs:4:7: opaque macro definition can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn first() {\nmod inner {\nwrap! { const RULE_TEXT: &str = \"hidden\"; }\nfn run() {\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            &["fixture.rs:3:15: opaque wrap can declare rule constant RULE_TEXT"][..],
        ),
        (
            "fn first() {\nmod inner {\nwrap!(Kind, const RULE_TEXT: &str = \"hidden\");\nfn run() {\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            &["fixture.rs:3:1: opaque wrap can declare rule constant RULE_TEXT"][..],
        ),
    ] {
        let source = format!("{first}\n{twin}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{first}: {report:?}");
        assert_eq!(report.failures, failures, "{first}");
    }
}

#[test]
fn a_gated_constant_of_an_inline_module_beside_a_macro_declaration_fails_the_scan() {
    for (declaration, place) in [
        (
            "#[cfg(not(unix))] wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            "4:33",
        ),
        (
            "#[cfg(not(unix))] wrap!(Kind, const RULE_TEXT: &str = \"hidden\");",
            "4:19",
        ),
    ] {
        let source = format!(
            "fn first() {{\nmod inner {{\n#[cfg(unix)] const RULE_TEXT: &str = \"unix\";\n{declaration}\nfn run() {{\nFailure::Violation(0, RULE_TEXT);\n}}\n}}\n}}"
        );
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{declaration}: {report:?}");
        assert_eq!(
            report.failures,
            [format!(
                "fixture.rs:{place}: opaque wrap can declare rule constant RULE_TEXT"
            )],
            "{declaration}"
        );
    }
}

#[test]
fn a_macro_constant_at_file_level_or_in_a_block_module_leaves_the_file_constant_credited() {
    for source in [
        "const RULE_TEXT: &str = \"own\";\nmacro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn caller() {\nFailure::Violation(0, RULE_TEXT);\n}",
        "fn first() {\nmod inner {\nwrap! { const RULE_TEXT: &str = \"hidden\"; }\n}\n}\nconst RULE_TEXT: &str = \"own\";\nfn caller() {\nFailure::Violation(0, RULE_TEXT);\n}",
    ] {
        assert_ast_rules(ast_scan(source), &["own"]);
    }
}

/// In either file order, the scanner rejects the `Failure::Violation` rule in `inner.rs` when
/// `inner` invokes an enclosing block macro that can declare `RULE_TEXT`. The scanner also
/// rejects the rule in `leaf.rs`, a child module of `inner`, in `inner.rs` when `parent.rs`
/// declares `inner`, and in `inner.rs` when a block nested in the macro's block declares it.
#[test]
fn an_out_of_line_module_under_a_block_macro_fails_the_scan() {
    let guarded = "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n#[path = \"inner.rs\"]\nmod inner;\n}";
    let nested = "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\n#[path = \"inner.rs\"]\nmod inner;\n}\n}";
    let invoking = "const RULE_TEXT: &str = \"inner\";\nfn run() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}";
    for (files, failure) in [
        (
            &[
                ("lib.rs", guarded),
                ("inner.rs", "mod leaf;"),
                ("leaf.rs", invoking),
            ][..],
            "leaf.rs:4:1",
        ),
        (
            &[("parent.rs", guarded), ("inner.rs", invoking)][..],
            "inner.rs:4:1",
        ),
        (
            &[("lib.rs", nested), ("inner.rs", invoking)][..],
            "inner.rs:4:1",
        ),
    ] {
        let report = ast_fixture(files, false).scan();
        assert!(report.rules.is_empty(), "{failure}: {report:?}");
        assert_eq!(
            report.failures,
            [format!(
                "{failure}: an enclosing block's macro can declare constants of this module"
            )],
            "{files:?}"
        );
    }
    for (child, failure) in [
        (
            "const RULE_TEXT: &str = \"inner\";\nfn run() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}",
            "inner.rs:4:1",
        ),
        (
            "fn run() {\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "inner.rs:5:1",
        ),
    ] {
        for files in [
            [("lib.rs", guarded), ("inner.rs", child)],
            [("inner.rs", child), ("lib.rs", guarded)],
        ] {
            let report = ast_fixture(&files, false).scan();
            assert!(report.rules.is_empty(), "{child}: {report:?}");
            assert_eq!(
                report.failures,
                [format!(
                    "{failure}: an enclosing block's macro can declare constants of this module"
                )],
                "{child}"
            );
        }
    }
    let top = "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n}\n#[path = \"inner.rs\"]\nmod inner;";
    let child =
        "const RULE_TEXT: &str = \"inner\";\nfn run() {\nFailure::Violation(0, RULE_TEXT);\n}";
    let report = ast_fixture(&[("lib.rs", top), ("inner.rs", child)], false).scan();
    assert_eq!(report.rules, [String::from("inner")].into());
    assert!(report.failures.is_empty(), "{report:?}");
    let define = "macro_rules! define { ($m:ident, $c:ident) => { macro_rules! $m { () => { pub const $c: &str = \"hidden\"; }; } }; }";
    let reader = format!(
        "{define}\nfn caller() {{\ndefine!(hide, RULE_TEXT);\n#[path = \"inner.rs\"]\nmod inner;\nFailure::Violation(0, inner::RULE_TEXT);\n}}"
    );
    let gated = "#[cfg(unix)]\nhide!();\n#[cfg(not(unix))]\npub const RULE_TEXT: &str = \"inner\";";
    for files in [
        [("lib.rs", reader.as_str()), ("inner.rs", gated)],
        [("inner.rs", gated), ("lib.rs", reader.as_str())],
    ] {
        let report = ast_fixture(&files, false).scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(
            report.failures,
            ["inner.rs:4:11: an enclosing block's macro can declare constants of this module"]
        );
    }
    let plain = "fn caller() {\n#[path = \"inner.rs\"]\nmod inner;\nFailure::Violation(0, inner::RULE_TEXT);\n}";
    // The constant under a `cfg` predicate the scan cannot decide fails the read.
    assert_ast_refusals(
        &ast_fixture(&[("lib.rs", plain), ("inner.rs", gated)], false).scan(),
        &["lib.rs:4:1: conditional rule binding"],
    );
    let twins = "macro_rules! declare { ($c:ident) => { pub const $c: &str = \"actual\"; }; }\nfn first() {\nmacro_rules! expose { () => { declare!(RULE_TEXT); }; }\n#[path = \"a.rs\"]\nmod inner;\nViolation { rule: inner::RULE_TEXT };\n}\nfn second() {\n#[path = \"b.rs\"]\nmod inner;\n}";
    let report = ast_fixture(
        &[
            ("lib.rs", twins),
            ("a.rs", "expose!();"),
            ("b.rs", "pub const RULE_TEXT: &str = \"twin\";"),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["lib.rs:10:5: module inner/ has multiple source bodies"]
    );
    let importing = "fn caller() {\nmacro_rules! choose { () => { use crate::names::rule; }; }\n#[path = \"inner.rs\"]\nmod inner;\n}";
    let called =
        "fn send(rule: &str) {\nchoose!();\nViolation { rule };\n}\nfn run() {\nsend(\"old\");\n}";
    let report = ast_fixture(&[("lib.rs", importing), ("inner.rs", called)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["inner.rs:3:13: an enclosing block's macro can declare constants of this module"]
    );
    let decoy = "mod unrelated { pub mod inner { pub const RULE_TEXT: &str = \"decoy\"; } }\nfn caller() {\nmacro_rules! expose { () => { pub use crate::SOURCE as RULE_TEXT; }; }\n#[path = \"child.rs\"]\nmod inner;\nViolation { rule: inner::RULE_TEXT };\n}";
    let report = ast_fixture(&[("lib.rs", decoy), ("child.rs", "expose!();")], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["lib.rs:6:13: an enclosing block's macro can declare constants of this module"]
    );
    let parent = "pub const RULE_TEXT: &str = \"decoy\";\nfn caller() {\nmacro_rules! declare { () => { pub fn marker() {} }; }\n#[path = \"child.rs\"]\nmod inner;\nViolation { rule: inner::RULE_TEXT };\n}";
    let child = "declare!();\npub const RULE_TEXT: &str = \"actual\";";
    let report = ast_fixture(
        &[
            ("lib.rs", "pub mod inner;"),
            ("inner.rs", parent),
            ("child.rs", child),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["child.rs:2:11: an enclosing block's macro can declare constants of this module"]
    );
}

#[test]
fn a_rule_path_through_a_block_import_or_macro_name_fails_the_scan() {
    let modules = "mod chosen { pub const RULE_TEXT: &str = \"decoy\"; }\nmod real { pub const RULE_TEXT: &str = \"actual\"; }";
    for (body, place) in [
        (
            "{\nuse crate::real as chosen;\nlet _ = Violation { rule: chosen::RULE_TEXT };\n}",
            "6:21",
        ),
        (
            "macro_rules! choose { () => { use crate::real as chosen; }; }\n{\nchoose!();\nlet _ = Violation { rule: chosen::RULE_TEXT };\n}",
            "7:21",
        ),
    ] {
        let source = format!("{modules}\nfn run() {{\n{body}\n}}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{body}: {report:?}");
        assert_eq!(
            report.failures,
            [format!(
                "fixture.rs:{place}: a block item can rebind the module of the rule path"
            )],
            "{body}"
        );
    }
    let source = format!(
        "{modules}\nfn run() {{\nlet chosen = 0;\nlet _ = Violation {{ rule: chosen::RULE_TEXT }};\n}}"
    );
    assert_ast_rules(ast_scan(&source), &["decoy"]);
}

#[test]
fn a_macro_import_named_for_a_block_module_fails_a_path_through_it() {
    let macros = "mod real { pub const RULE_TEXT: &str = \"actual\"; pub fn send(_: &'static str) {} }\nfn run() {\nmacro_rules! choose { () => { use crate::real as chosen; }; }";
    for body in [
        "mod chosen { pub const RULE_TEXT: &str = \"decoy\"; }\n{\nchoose!();\nlet _ = Violation { rule: chosen::RULE_TEXT };\n}",
        "{\nmod chosen { pub const RULE_TEXT: &str = \"decoy\"; }\nchoose!();\nlet _ = Violation { rule: chosen::RULE_TEXT };\n}",
    ] {
        assert_ast_refusals(
            &ast_scan(&format!("{macros}\n{body}\n}}")),
            &["fixture.rs:7:21: a block item can rebind the module of the rule path"],
        );
    }
    let call = format!(
        "{macros}\nmod chosen {{ fn send(rule: &'static str) {{ Failure::Violation(0, rule); }} }}\nchosen::send(\"kept\");\n{{\nchoose!();\nchosen::send(\"hidden\");\n}}\n}}"
    );
    let report = ast_scan(&call);
    assert_eq!(report.rules, [String::from("kept")].into(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:8:1: send may name a helper of a rebound module"]
    );
}

#[test]
fn a_qualified_helper_use_through_a_block_import_of_its_module_name_fails_the_scan() {
    let modules = "mod provider { fn send(rule: &'static str) { Failure::Violation(0, rule); } }\nmod real { pub fn send(_: &'static str) {} }";
    for (body, place) in [
        ("provider::send(\"hidden\");", "7:1"),
        ("let f = provider::send;", "7:9"),
    ] {
        let source = format!(
            "{modules}\npub fn run() {{\nprovider::send(\"kept\");\n{{\nuse crate::real as provider;\n{body}\n}}\n}}"
        );
        let report = ast_scan(&source);
        assert_eq!(report.rules, [String::from("kept")].into(), "{body}");
        assert_eq!(
            report.failures,
            [format!(
                "fixture.rs:{place}: send may name a helper of a rebound module"
            )],
            "{body}"
        );
    }
}

#[test]
fn a_rebound_qualifier_in_the_helpers_own_group_fails_the_scan() {
    let owner = "struct S;\nimpl S { fn send(&self, rule: &'static str) { Failure::Violation(0, rule); } fn make(rule: &'static str) { Failure::Violation(0, rule); } }\nmod real { pub fn send(_: &'static str) {} }\nmod provider {\nfn send(rule: &'static str) { Failure::Violation(0, rule); }\npub fn run() {\nmacro_rules! alias { () => { use crate::provider as other; }; }\nalias!();\nother::send(\"module\");\n}\n}\npub fn run() {\nmacro_rules! alias { () => { use self::S as Alias; }; }\nalias!();";
    for (body, failure) in [
        (
            "Alias::send(&S, \"method\");",
            "fixture.rs:15:1: send may name a helper of a rebound module",
        ),
        (
            "Alias::make(\"associated\");",
            "fixture.rs:15:1: make may name a helper of a rebound module",
        ),
        (
            "let f = Alias::send;",
            "fixture.rs:15:9: send may name a helper of a rebound module",
        ),
    ] {
        assert_ast_refusals(
            &ast_scan(&format!("{owner}\n{body}\n}}")),
            &[
                failure,
                "fixture.rs:9:1: send may name a helper of a rebound module",
            ],
        );
    }
    let renamed = "struct Checker; impl Checker { fn send(rule: &'static str) { Failure::Violation(0, rule); } } mod names { pub(super) type Actual = crate::Checker; } pub fn run() { use crate::names::Actual as Checker; Checker::send(\"lost\"); }";
    assert_ast_refusals(
        &ast_scan(renamed),
        &["fixture.rs:1:202: send may name a helper of a rebound module"],
    );
}

#[test]
fn an_import_source_through_a_rebound_module_fails_the_scan() {
    let provider = "mod other { pub fn thing() {} } mod provider { fn send(rule: &'static str) { let _ = crate::Failure::Violation(0, rule); } pub fn run() { use crate::provider;";
    for (block, failures) in [
        (
            "{ use crate::other::thing as provider; use provider::send as relay; relay(\"hidden\"); }",
            &["lib.rs:1:213: send may name a helper of a rebound module"][..],
        ),
        (
            "fn send(_: &'static str) {} { use crate::other::thing as provider; use provider::send; send(\"hidden\"); }",
            &[
                "lib.rs:1:241: send may name a helper of a rebound module",
                "lib.rs:1:247: an import can rebind send",
            ][..],
        ),
    ] {
        let root = format!("{provider} {block} }} }}");
        assert_ast_refusals(&ast_fixture(&[("lib.rs", &root)], false).scan(), failures);
    }
}

#[test]
fn a_type_alias_of_a_projection_or_a_reference_leaves_a_helper_path_through_it_unresolved() {
    let owner = "struct Checker;\ntrait Identity { type Output; }\nimpl Identity for Checker { type Output = Checker; }\nimpl Checker { fn check(&self, rule: &'static str) { Failure::Violation(0, rule); } fn make(rule: &'static str) { Failure::Violation(0, rule); } }";
    for (alias, body, failure) in [
        (
            "<Checker as Identity>::Output",
            "Alias::check(&Checker, \"uncataloged\");",
            "fixture.rs:6:16: cannot resolve helper path Alias::check",
        ),
        (
            "(<Checker as Identity>::Output)",
            "Alias::check(&Checker, \"uncataloged\");",
            "fixture.rs:6:16: cannot resolve helper path Alias::check",
        ),
        (
            "<Checker as Identity>::Output",
            "Alias::make(\"uncataloged\");",
            "fixture.rs:6:16: cannot resolve helper path Alias::make",
        ),
        (
            "<Checker as Identity>::Output",
            "let f = Alias::check;",
            "fixture.rs:6:24: cannot resolve helper path Alias::check",
        ),
        (
            "&'static Checker",
            "Alias::check(&Checker, \"uncataloged\");",
            "fixture.rs:6:16: cannot resolve helper path Alias::check",
        ),
    ] {
        let source = format!("{owner}\ntype Alias = {alias};\npub fn run() {{ {body} }}");
        assert_ast_refusals(&ast_scan(&source), &[failure]);
    }
}

/// The scan refuses a helper path through a type alias whose target
/// carries generic arguments: an impl of the generic type can hold a helper
/// with the requested name.
#[test]
fn a_type_alias_with_generic_arguments_leaves_a_helper_path_through_it_unresolved() {
    let owner = "struct Checker;\nimpl Checker { fn check(&self, rule: &'static str) { Failure::Violation(0, rule); } fn make(rule: &'static str) { Failure::Violation(0, rule); } }";
    for (alias, body, failure) in [
        (
            "Vec<Checker>",
            "Alias::check(&Checker, \"uncataloged\");",
            "fixture.rs:4:16: cannot resolve helper path Alias::check",
        ),
        (
            "(Vec<Checker>)",
            "Alias::check(&Checker, \"uncataloged\");",
            "fixture.rs:4:16: cannot resolve helper path Alias::check",
        ),
        (
            "std::vec::Vec<Checker>",
            "Alias::check(&Checker, \"uncataloged\");",
            "fixture.rs:4:16: cannot resolve helper path Alias::check",
        ),
        (
            "Vec<Checker>",
            "Alias::make(\"uncataloged\");",
            "fixture.rs:4:16: cannot resolve helper path Alias::make",
        ),
        (
            "Vec<Checker>",
            "let f = Alias::check;",
            "fixture.rs:4:24: cannot resolve helper path Alias::check",
        ),
    ] {
        let source = format!("{owner}\ntype Alias = {alias};\npub fn run() {{ {body} }}");
        assert_ast_refusals(&ast_scan(&source), &[failure]);
    }
}

/// The scan refuses `module::Alias::helper` when `module` declares a type
/// alias named `Alias` or imports the helper's type as `Alias`.
#[test]
fn a_helper_path_through_a_type_alias_of_another_module_fails_the_scan() {
    let owner = "struct Checker;\nimpl Checker { fn check(&self, rule: &'static str) { Failure::Violation(0, rule); } fn make(rule: &'static str) { Failure::Violation(0, rule); } }";
    for (aliases, body, failure) in [
        (
            "pub(super) type Alias = super::Checker;",
            "aliases::Alias::check(&Checker, \"uncataloged\");",
            "lib.rs:4:16: check used as a qualified method call",
        ),
        (
            "pub(super) type Alias = super::Checker;",
            "aliases::Alias::make(\"uncataloged\");",
            "lib.rs:4:16: cannot resolve helper path aliases::Alias::make",
        ),
        (
            "pub(super) type Alias = super::Checker;",
            "let f = aliases::Alias::check;",
            "lib.rs:4:24: cannot resolve helper path aliases::Alias::check",
        ),
        (
            "pub(super) type Alias = crate::Checker;",
            "crate::aliases::Alias::check(&Checker, \"uncataloged\");",
            "lib.rs:4:16: check used as a qualified method call",
        ),
        (
            "pub(super) use super::Checker as Alias;",
            "aliases::Alias::check(&Checker, \"uncataloged\");",
            "lib.rs:4:16: check used as a qualified method call",
        ),
        (
            "pub(super) type Alias = Vec<super::Checker>;",
            "aliases::Alias::check(&Checker, \"uncataloged\");",
            "lib.rs:4:16: check used as a qualified method call",
        ),
    ] {
        let root = format!("{owner}\nmod aliases {{ {aliases} }}\npub fn run() {{ {body} }}");
        assert_ast_refusals(&ast_fixture(&[("lib.rs", &root)], false).scan(), &[failure]);
    }
    let other = "pub(super) type Alias = super::Checker;";
    let root =
        format!("{owner}\nmod aliases;\npub fn run() {{ aliases::Alias::make(\"uncataloged\"); }}");
    assert_ast_refusals(
        &ast_fixture(&[("lib.rs", &root), ("aliases.rs", other)], false).scan(),
        &["lib.rs:4:16: cannot resolve helper path aliases::Alias::make"],
    );
}

#[test]
fn a_qualified_impl_helper_name_fails_the_scan_unless_its_prefix_names_a_namesake() {
    let owner = "struct Checker;\nimpl Checker { fn check(&self, rule: &'static str) { Failure::Violation(0, rule); } fn make(rule: &'static str) { Failure::Violation(0, rule); } }";
    let chain = "mod aliases { pub(super) type First = super::Checker; pub(super) type Alias = self::First; }";
    let single = "mod aliases { pub(super) type Alias = super::Checker; }";
    let wrap = "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }";
    let method = "aliases::Alias::check(&Checker, \"uncataloged\");";
    let refused = "lib.rs:4:16: check used as a qualified method call";
    for (items, body, failure) in [
        (chain.to_owned(), method, refused),
        (
            chain.to_owned(),
            "aliases::Alias::make(\"uncataloged\");",
            "lib.rs:4:16: cannot resolve helper path aliases::Alias::make",
        ),
        (
            chain.to_owned(),
            "let f = aliases::Alias::check;",
            "lib.rs:4:24: cannot resolve helper path aliases::Alias::check",
        ),
        (
            format!("use aliases as al; {single}"),
            "al::Alias::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            format!("use aliases::Alias as Renamed; {single}"),
            "Renamed::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            "type First = self::Checker; type Alias = self::First;".to_owned(),
            "Alias::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            "mod aliases { pub(super) use super::*; }".to_owned(),
            "aliases::Checker::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            format!("use aliases::*; {single}"),
            "Alias::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            "mod aliases { use super::*; pub(super) type Alias = Checker; }".to_owned(),
            method,
            refused,
        ),
        (
            format!("{wrap} mod aliases {{ wrap! {{ pub(super) type Alias = super::Checker; }} }}"),
            method,
            refused,
        ),
        (
            "trait Named { type Out; } struct Wrapper; impl Named for Wrapper { type Out = Checker; }".to_owned(),
            "<Wrapper as Named>::Out::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            "extern crate self as me;".to_owned(),
            "::me::Checker::check(&Checker, \"uncataloged\");",
            refused,
        ),
        (
            format!("{single} impl aliases::Alias {{ fn other(&self) {{ Self::check(self, \"uncataloged\"); }} }}"),
            "",
            "lib.rs:3:97: check used as a qualified method call",
        ),
        (
            format!("mod other {{ pub struct Other; impl Other {{ pub fn make(_rule: &str) {{}} }} }} #[cfg(unix)] use other::Other as Either; #[cfg(not(unix))] use aliases::Alias as Either; {single}"),
            "Either::make(\"uncataloged\");",
            "lib.rs:4:16: cannot resolve helper path Either::make",
        ),
        (
            format!("trait Probe {{ fn check(&self, _rule: &str); }} {chain} impl Probe for aliases::Alias {{ fn check(&self, _rule: &str) {{}} }}"),
            method,
            refused,
        ),
        (
            format!("{chain} #[cfg(feature = \"never\")] impl aliases::Alias {{ fn check(&self, _rule: &str) {{}} }}"),
            method,
            refused,
        ),
        (
            format!("{chain} impl aliases::Alias {{ #[cfg(feature = \"never\")] fn check(&self, _rule: &str) {{}} }}"),
            method,
            refused,
        ),
        (
            format!("{chain} #[cfg(feature = \"never\")] mod twins {{ impl super::aliases::Alias {{ fn check(&self, _rule: &str) {{}} }} }}"),
            method,
            refused,
        ),
        (
            format!("{chain} #[cfg(feature = \"never\")] fn twin() {{ impl aliases::Alias {{ fn check(&self, _rule: &str) {{}} }} }}"),
            method,
            refused,
        ),
    ] {
        let root = format!("{owner}\n{items}\npub fn run() {{ {body} }}");
        assert_ast_refusals(&ast_fixture(&[("lib.rs", &root)], false).scan(), &[failure]);
    }
    let namesake = "struct Other; impl Other { fn check(&self, _rule: &str) {} fn make(_rule: &str) {} } mod other { pub struct Third; impl Third { pub fn make(_rule: &str) {} } } use other::Third as Renamed;";
    let root = format!(
        "{owner}\n{namesake}\npub fn run() {{ Other::check(&Other, \"plain\"); Other::make(\"plain\"); Renamed::make(\"plain\"); Checker::make(\"cataloged\"); }}"
    );
    let report = ast_fixture(&[("lib.rs", &root)], false).scan();
    let helpers: Vec<_> = report
        .helpers
        .iter()
        .map(|(_, name, _, method)| (name.as_str(), *method))
        .collect();
    assert_eq!(helpers, [("check", true), ("make", false)]);
    assert_ast_rules(report, &["cataloged"]);
}

#[test]
fn a_block_import_named_for_a_module_helper_fails_the_scan() {
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); } macro_rules! wrap { ($($t:tt)*) => {}; } mod provider { pub type other = u32; }";
    let fixture =
        |block: &str| format!("{send}\npub fn run() {{\nsend(\"kept\");\n{{\n{block}\n}}\n}}");
    for (block, failures) in [
        (
            "use crate::provider::other as send;\nsend(\"hidden call\");",
            &["fixture.rs:6:1: an import can rebind send"][..],
        ),
        (
            "use crate::provider::other as send;\nlet _: send = 0;\nwrap! { const send: u8 = 0; }\nsend(\"hidden call\");",
            &[
                "fixture.rs:4:1: opaque block macro can call helper send",
                "fixture.rs:7:15: opaque wrap can call helper send",
                "fixture.rs:8:1: an import can rebind send",
            ][..],
        ),
        (
            "use crate::provider::other as send;\n{\nwrap! { const send: u8 = 0; }\nsend(\"hidden call\");\n}",
            &[
                "fixture.rs:6:1: opaque block macro can call helper send",
                "fixture.rs:7:15: opaque wrap can call helper send",
            ][..],
        ),
        (
            "use crate::provider::other as send;\ntake(send);",
            &["fixture.rs:6:6: an import can rebind send"][..],
        ),
        (
            "let send = |_: &'static str| {};\n{\nuse crate::fixture::send;\nsend(\"missing\");\n}",
            &[
                "fixture.rs:7:21: send used other than as a call",
                "fixture.rs:8:1: send may name a block import",
            ][..],
        ),
        (
            "let send = 0;\n{\nuse crate::fixture::send;\nsend(\"missing\");\n}",
            &[
                "fixture.rs:7:21: send used other than as a call",
                "fixture.rs:8:1: send may name a block import",
            ][..],
        ),
        (
            "#[cfg(not(unix))] const send: fn(&'static str) = ignore;\nsend(\"uncataloged\");",
            &["fixture.rs:6:1: send may name a gated block constant"][..],
        ),
        (
            "#[cfg(not(unix))] const send: fn(&'static str) = ignore;\ntake(send);",
            &["fixture.rs:6:6: send used other than as a call"][..],
        ),
        // The scan reads a renamed block import over a local binding as a
        // possible value of the name, so it refuses `send("local")`.
        (
            "let send = pick();\n{\nuse crate::provider::other as send;\nsend(\"local\");\n}",
            &["fixture.rs:8:1: an import can rebind send"][..],
        ),
    ] {
        let report = ast_scan(&fixture(block));
        assert_eq!(report.rules, [String::from("kept")].into(), "{block}");
        assert_eq!(report.failures, failures, "{block}");
    }
    assert_ast_rules(
        ast_scan(&fixture(
            "use crate::provider::other as post;\nsend(\"imported\");",
        )),
        &["imported", "kept"],
    );
}

#[test]
fn a_renamed_rule_shaped_block_import_can_leave_a_call_on_the_module_helper() {
    let source = "#[allow(non_snake_case)]\nfn SEND(rule: &'static str) { Failure::Violation(0, rule); }\nmod provider { pub type Other = u32; }\npub fn run() {\nSEND(\"kept\");\n{\nuse crate::provider::Other as SEND;\nSEND(\"hidden\");\n}\n}";
    let report = ast_scan(source);
    assert_eq!(report.rules, [String::from("kept")].into(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:8:1: an import can rebind SEND"]
    );
}

#[test]
fn a_binding_after_a_conditional_block_helper_keeps_its_refusal() {
    let helper = "mod other { pub fn send(_: &'static str) {} }\npub fn run() {\n#[cfg(unix)] fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    for (binding, place) in [
        (
            "#[cfg(not(unix))] const send: fn(&'static str) = ignore;",
            "5:1",
        ),
        (
            "#[cfg(not(unix))] static send: fn(&'static str) = ignore;",
            "5:1",
        ),
        (
            "extern \"C\" { #[cfg(not(unix))] static send: fn(&'static str); }",
            "5:1",
        ),
        ("#[cfg(not(unix))] let send = |_: &'static str| {};", "5:1"),
        ("#[cfg(not(unix))] let send: fn(&'static str);", "5:1"),
        ("{\nuse crate::other::send;", "6:1"),
    ] {
        let close = if binding.starts_with('{') { "\n}" } else { "" };
        let source = format!("{helper}\n{binding}\nsend(\"hidden\");{close}\n}}");
        assert_ast_refusals(
            &ast_scan(&source),
            &[&format!(
                "fixture.rs:{place}: send may name a conditional item"
            )],
        );
    }
}

#[test]
fn a_block_binding_beside_a_conditional_function_can_rebind_a_module_path() {
    let modules = "mod real { pub const RULE_TEXT: &str = \"actual\"; pub fn send(_: &'static str) {} }\nmod chosen { pub const RULE_TEXT: &str = \"decoy\"; fn send(rule: &'static str) { Failure::Violation(0, rule); } }\npub fn run() {\nmacro_rules! pick { () => { use crate::real as chosen; }; }\n#[cfg(unix)] fn chosen() {}\nchosen::send(\"kept\");";
    for binding in [
        "const chosen: () = (); pick!();",
        "use crate::real as chosen;",
    ] {
        let source = format!(
            "{modules}\n{{\n{binding}\nlet _ = Failure::Violation(0, chosen::RULE_TEXT);\nchosen::send(\"hidden\");\n}}\n}}"
        );
        let report = ast_scan(&source);
        assert_eq!(report.rules, [String::from("kept")].into(), "{binding}");
        assert_eq!(
            report.failures,
            [
                "fixture.rs:10:1: send may name a helper of a rebound module",
                "fixture.rs:9:9: a block item can rebind the module of the rule path",
            ],
            "{binding}"
        );
    }
}

/// The scanner rejects `RULES::TEXT` when a statement macro's input names
/// `RULES`: the macro can rebind the module. A parameter named `RULES`
/// alone preserves the path to the outer module.
#[test]
fn a_block_macro_rebinds_a_module_path_beside_an_earlier_binding_of_its_name() {
    let module = "mod RULES { pub const TEXT: &str = \"decoy\"; }";
    for (run, place) in [
        (
            "pub fn run(RULES: u8) { declare!(RULES); Failure::Violation(0, RULES::TEXT); }",
            "2:42",
        ),
        (
            "pub fn run() { declare!(let RULES); Failure::Violation(0, RULES::TEXT); }",
            "2:37",
        ),
        (
            "pub fn run() { let RULES = 0; { declare!(RULES); Failure::Violation(0, RULES::TEXT); } }",
            "2:50",
        ),
        (
            "pub fn run() { declare!(RULES); Failure::Violation(0, RULES::TEXT); }",
            "2:33",
        ),
        (
            "pub fn run() { declare!(RULES); let RULES = 0; Failure::Violation(0, RULES::TEXT); }",
            "2:48",
        ),
        (
            "pub fn run() { declare!(RULES); { let RULES = 0; Failure::Violation(0, RULES::TEXT); } }",
            "2:50",
        ),
        (
            "pub fn run() { declare!(RULES); let f = |RULES: u8| { Failure::Violation(0, RULES::TEXT); }; }",
            "2:55",
        ),
        (
            "pub fn run() { declare!(RULES); for RULES in 0..1 { Failure::Violation(0, RULES::TEXT); } }",
            "2:53",
        ),
    ] {
        assert_ast_refusals(
            &ast_scan(&format!("{module}\n{run}")),
            &[&format!(
                "fixture.rs:{place}: a block item can rebind the module of the rule path"
            )],
        );
    }
    let plain =
        format!("{module}\npub fn run(RULES: u8) {{ Failure::Violation(0, RULES::TEXT); }}");
    assert_ast_rules(ast_scan(&plain), &["decoy"]);
}

/// The scanner reports a failure when a block macro can declare a constant named `send` and the
/// block references `send`. The scanner attributes `send("kept")` outside the block to the
/// module helper. When a block's `macro_rules!` definition holds `const send` and the block
/// calls `send`, the scanner reports the block's failure and a failure at the definition. For
/// `wrap!`, the scanner reports failures at the block and at `send` in the macro input.
#[test]
fn a_block_macro_item_named_for_a_module_helper_fails_the_scan() {
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); } macro_rules! wrap { ($($t:tt)*) => {}; }";
    let marker = "fixture.rs:4:1: opaque block macro can call helper send";
    let input = "fixture.rs:5:15: opaque wrap can call helper send";
    for (block, failures) in [
        (
            "wrap! { const send: u8 = 0; }\nsend(\"hidden call\");",
            &[marker, input][..],
        ),
        (
            "wrap! { const send: u8 = 0; }\ntake(send);",
            &[marker, input][..],
        ),
        (
            "wrap! { const send: u8 = 0; }\nfn inner() {\nsend(\"nested call\");\n}",
            &[marker, input][..],
        ),
        (
            "macro_rules! hide { () => { const send: u8 = 0; }; }\nsend(\"hidden call\");",
            &[marker, "fixture.rs:5:1: opaque hide can call helper send"][..],
        ),
    ] {
        let source = format!("{send}\npub fn run() {{\nsend(\"kept\");\n{{\n{block}\n}}\n}}");
        for prune in [false, true] {
            let report = ast_fixture(&[("fixture.rs", &source)], prune).scan();
            assert_eq!(
                report.rules,
                [String::from("kept")].into(),
                "{block}: {prune}"
            );
            assert_eq!(report.failures, failures, "{block}");
        }
    }
}

#[test]
fn path_attributes_in_macro_input_fail_the_scan() {
    let child = "pub fn run() { super::send(\"child rule\"); }";
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); }";
    let corpus = |files: &[(&str, String)]| {
        let input: Vec<_> = files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), text.clone()))
            .collect();
        syntax::Corpus::new(&input, false)
    };
    for (hidden, failure) in [
        (
            "wrap! { #[path = \"child.rs\"] mod real; }",
            "1:34: opaque wrap can hide a module declaration",
        ),
        (
            "wrap! { mod near { #[path = \"../child.rs\"] mod real; } }",
            "1:48: opaque wrap can hide a module declaration",
        ),
        (
            "wrap! { #[path = \"child.rs\"] mod real { fn inner() {} } }",
            "1:34: opaque wrap can hide a module declaration",
        ),
        (
            "macro_rules! declare { () => { #[path = \"child.rs\"] mod real; }; }",
            "1:1: opaque declare can hide a module declaration",
        ),
        (
            "const NOTE: &str = stringify!(#[path = r\"child.rs\"] mod real;);",
            "1:20: opaque stringify can hide a module declaration",
        ),
        (
            "#[doc = stringify!(#[path = r\"child.rs\"] mod real;)] pub fn hold() {}",
            "1:9: opaque stringify can hide a module declaration",
        ),
    ] {
        let own = corpus(&[
            ("parent.rs", format!("{hidden}\n{send}")),
            ("child.rs", child.into()),
        ]);
        assert_eq!(own.modules["child.rs"], "child/", "{hidden}");
        let report = own.scan();
        assert!(report.rules.is_empty(), "{hidden}: {report:?}");
        assert_eq!(
            report.failures,
            [format!("parent.rs:{failure}")],
            "{hidden}"
        );
        let third = corpus(&[
            (
                "parent.rs",
                format!("#[path = \"child.rs\"] mod real;\n{send}"),
            ),
            ("child.rs", child.into()),
            ("z.rs", hidden.into()),
        ]);
        assert_eq!(third.modules["child.rs"], "parent/real/", "{hidden}");
        let report = third.scan();
        assert_eq!(
            report.rules,
            [String::from("child rule")].into(),
            "{hidden}"
        );
        assert_eq!(report.failures, [format!("z.rs:{failure}")], "{hidden}");
    }
}

/// A source that raises a rule the catalog lacks, a catalog that lacks a
/// raised rule, and a catalog that holds a rule no source raises, each
/// fail the comparison and name the rule.
#[test]
fn an_omitted_rule_fails_the_catalog() {
    let scan = ast_scan(r#"fn added() { Failure::Violation(0, "a rule no catalog holds"); }"#);
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    let catalog: BTreeSet<String> = texts().map(str::to_owned).collect();
    let found = differences(&scan.rules, &catalog);
    assert!(
        found
            .iter()
            .any(|line| line == "raised but not cataloged: \"a rule no catalog holds\""),
        "{found:?}"
    );
    let full = corpus().scan().rules;
    let omitted = "a lost fragment's source was released before its receipt";
    let mut short = catalog.clone();
    assert!(short.remove(omitted));
    assert_eq!(
        differences(&full, &short),
        [format!("raised but not cataloged: {omitted:?}")]
    );
    let mut extra = catalog.clone();
    extra.insert("a rule no producer raises".to_owned());
    assert_eq!(
        differences(&full, &extra),
        ["cataloged but never raised: \"a rule no producer raises\"".to_owned()]
    );
}

fn ast_fixture(sources: &[(&str, &str)], prune: bool) -> syntax::Corpus {
    let sources: Vec<_> = sources
        .iter()
        .map(|&(path, text)| (path.into(), text.into()))
        .collect();
    syntax::Corpus::new(&sources, prune)
}

fn ast_scan(text: &str) -> syntax::Report {
    ast_fixture(&[("fixture.rs", text)], false).scan()
}

fn assert_ast_refusals(report: &syntax::Report, failures: &[&str]) {
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures, failures);
}

fn assert_ast_refusal(report: &syntax::Report, reason: &str) {
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(
        matches!(&report.failures[..], [failure] if failure.ends_with(reason)),
        "{report:?}"
    );
}

fn assert_refusal_includes(report: &syntax::Report, reason: &str) {
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with(reason)),
        "{report:?}"
    );
}

fn assert_ast_rules(report: syntax::Report, expected: &[&str]) {
    assert!(report.failures.is_empty(), "{report:#?}");
    let found: Vec<_> = report.rules.iter().map(String::as_str).collect();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(found, expected);
}

#[test]
fn a_multi_name_closure_pattern_replaces_the_older_callable() {
    let source = r#"fn run() {
        let inner = |rule| Failure::Violation(0, rule);
        let ref outer @ ref inner = |_: &str| {};
        inner("older closure argument");
    }"#;
    assert_ast_rules(ast_scan(source), &[]);
    let source = r#"fn run() {
        let inner = |_: &str| {};
        let ref outer @ ref inner = |rule| Failure::Violation(0, rule);
        inner("unsupported new closure argument");
    }"#;
    assert_ast_refusal(&ast_scan(source), "unresolved rule rule in run");
}

#[test]
fn a_mutable_borrow_of_a_temporary_leaves_the_rule_binding() {
    let source = r#"fn run() {
        let rule = "copied text";
        struct Wrap(&'static str);
        inspect(&mut Wrap(rule));
        Failure::Violation(0, rule);
    }"#;
    assert_ast_rules(ast_scan(source), &["copied text"]);
}

#[test]
fn active_foreign_statics_block_remote_constants() {
    let remote = "const RULE_TEXT: &str = \"remote text\";";
    let scanned = |text: &str| ast_fixture(&[("lib.rs", text), ("other.rs", remote)], false).scan();
    let declaration = r#"unsafe extern "C" { static RULE_TEXT: &str; }"#;
    let root = format!("{declaration} fn raise() {{ Failure::Violation(0, RULE_TEXT); }}");
    assert_ast_refusal(&scanned(&root), "unsupported initializer for RULE_TEXT");
    let local = format!("fn raise() {{ Failure::Violation(0, RULE_TEXT); {declaration} }}");
    assert_ast_refusal(&scanned(&local), "unsupported named rule source");
    let disjoint = format!(
        "fn setup() {{ {declaration} }} fn raise() {{ Failure::Violation(0, RULE_TEXT); }}"
    );
    assert_ast_rules(scanned(&disjoint), &["remote text"]);
    for declaration in [
        format!("#[cfg(any())] {declaration}"),
        r#"unsafe extern "C" { #[cfg(any())] static RULE_TEXT: &str; }"#.into(),
    ] {
        let source = format!("{declaration} fn raise() {{ Failure::Violation(0, RULE_TEXT); }}");
        assert_ast_rules(scanned(&source), &["remote text"]);
    }
}

#[test]
fn named_block_imports_mask_enclosing_rule_bindings() {
    for import in ["TEXT as rule", "rule"] {
        let source = format!(
            r#"mod actual {{ pub const TEXT: &str = "import"; pub const rule: &str = "import"; }}
               fn emit(rule: &str) {{ {{ Failure::Violation(0, rule); use crate::actual::{import}; }} }}
               fn run() {{ emit("argument hidden by import"); }}"#,
        );
        assert_ast_refusal(&ast_scan(&source), "unsupported named rule source");
    }
    let source = r#"fn send(rule: &str) { Failure::Violation(0, rule); }
        mod child { fn run() { use super::send; send("imported helper"); } }"#;
    assert_ast_rules(ast_scan(source), &["imported helper"]);
}

#[test]
fn named_statics_and_import_aliases_block_remote_constant_credit() {
    let remote = "const RULE_TEXT: &str = \"remote\";";
    for declaration in [
        "static RULE_TEXT: &str = \"static\";",
        "static mut RULE_TEXT: &str = \"mutable static\";",
        "use other::{DEFAULT as r#RULE_TEXT};",
    ] {
        let local = format!("{declaration}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}");
        let report = ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(
            report.failures[0].ends_with("unsupported initializer for RULE_TEXT"),
            "{report:?}"
        );
    }
    let local_static = r#"fn run() { Failure::Violation(0, RULE_TEXT); static RULE_TEXT: &str = "local static"; }"#;
    let report = ast_fixture(
        &[("fixture.rs", local_static), ("remote.rs", remote)],
        false,
    )
    .scan();
    assert_ast_refusal(&report, "unsupported named rule source");
    let local = r#"
        fn run() {
            {
                #![allow(unused)]
                fn call() { Failure::Violation(0, RULE_TEXT); }
                const RULE_TEXT: &str = "block\x20constant"suffix;
                call();
            }
            Failure::Violation(0, RULE_TEXT);
        }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", local), ("remote.rs", remote)], false).scan(),
        &["block constant", "remote"],
    );
    let method = r#"fn run() { impl Inside { fn raise(&self) { Failure::Violation(0, RULE_TEXT); } } const RULE_TEXT: &str = "method-local constant"; }"#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", method), ("remote.rs", remote)], false).scan(),
        &["method-local constant"],
    );
    let catalog = ast_fixture(
        &[("catalog.rs", "const RULE_TEXT: &'static str = lookup();")],
        false,
    );
    assert!(
        catalog
            .catalog_constants("catalog.rs")
            .unwrap_err()
            .ends_with("unsupported initializer for RULE_TEXT")
    );
}

#[test]
fn call_and_tuple_slots_require_the_declared_arity() {
    assert_ast_rules(
        ast_scan(
            r#"
        fn send<T>(_: T, rule: &str) { Failure::Violation(0, rule); }
        fn café(rule: &str) { Violation { rule }; }
        fn cafétéria(_: &str) {}
        fn run() {
            send(x as Pair<A, B>, "cast");
            send(a + <Type as Trait<A, B>>::VALUE, "binary operand");
            send(*<Type as Trait<A, B>>::VALUE, "deref operand");
            send(!<Type as Trait<A, B>>::VALUE, "negated operand");
            send(move |a: A, b: B| choose(a, b), "closure head");
            r#café("exact Unicode name");
            cafétéria("longer name");
        }
    "#,
        ),
        &[
            "cast",
            "binary operand",
            "deref operand",
            "negated operand",
            "closure head",
            "exact Unicode name",
        ],
    );
    for (source, diagnostic) in [
        (
            r#"fn send(_: usize, rule: &str) { Violation { rule }; } fn run() { send(0, "decoy", "extra"); }"#,
            "send expects 2 arguments",
        ),
        (
            r#"fn send(_: usize, rule: &str) { Violation { rule }; } fn run() { send(0); }"#,
            "send without its rule argument",
        ),
        (
            r#"fn run() { let (_, rule) = match x { _ => (0, "decoy", "extra") }; Violation { rule }; }"#,
            "rule tuple has the wrong arity",
        ),
        (
            r#"fn send(rule: &str) { Violation { rule }; } fn run() { let _ = 0..send::<T>("generic"); }"#,
            "send uses explicit generic arguments",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].ends_with(diagnostic), "{report:?}");
    }
}

#[test]
fn closure_input_types_and_captured_rules_read_the_outer_scope() {
    let source = r##"
        fn run(rule: &str) {
            let _ = r#"let rule = decoy(); let bound = |rule| send(\"decoy\");"#;
            let bound @ _ = move |rule: [u8; { Violation { rule }; 1 }]| use_data(rule);
            bound([0]);
            let ref other @ _ = move |rule: &str| {
                let inner = || Violation { rule };
                inner();
            };
            other("captured");
        }
        fn call() { run("outer scope"); }
    "##;
    assert_ast_rules(ast_scan(source), &["outer scope", "captured"]);
}

#[test]
fn fields_bindings_and_call_slots_follow_their_ast() {
    let text = r#"
        fn send(_: [u8; { 2 }], r#rule: &str) { Violation { r#rule }; }
        fn caller(rule: &str) {
            let mut inside = move |ref r#rule: &str| Violation { r#rule };
            inside("closure");
            let (mut i, rule): (usize, &str) = match check() {
                0 if pair::<A, B>() => (0, "guarded tuple }"),
                _ => return,
            };
            send(&mut <Type as Trait<A, B>>::VALUE, rule);
            let _ = 0..send(create::<A, B, C>(), "range");
            send(-<Type as Trait<A, B>>::VALUE, "negated operand");
            let ref rule @ _ = if choose() { "yes" } else { "no" };
            Failure::Violation(0, rule);
            Violation { r#rule: "named" };
        }
        fn second() { caller("shadowed"); }
    "#;
    assert_ast_rules(
        ast_scan(text),
        &[
            "closure",
            "guarded tuple }",
            "range",
            "negated operand",
            "yes",
            "no",
            "named",
        ],
    );
}

#[test]
fn initializer_scrutinee_and_condition_read_the_outer_scope() {
    let text = r#"
        fn caller(rule: &str) {
            let rule = if { Failure::Violation(0, rule); check() } { rule } else { "else" };
            let rule: Alias<{ let _ = "type-only"; 0 }> = match { Failure::Violation(0, "scrutinee"); select() } {
                1 => rule,
                _ => "other arm",
            };
            let rule = if !{ if check() { true } else { false } } { rule } else { "outer branch" };
            let unused;
            Failure::Violation(0, rule);
        }
        fn dispatch() { caller("outer"); }
    "#;
    assert_ast_rules(
        ast_scan(text),
        &["outer", "scrutinee", "else", "other arm", "outer branch"],
    );
}

#[test]
fn same_named_closure_and_function_have_separate_callers() {
    let text = r#"
        fn forward(rule: &str) { Failure::Violation(0, rule); }
        fn dispatch() {
            let forward = |r#rule: &str| Violation { r#rule };
            forward("closure");
            { let forward = |_| (); forward("unrelated"); }
            {
                dispatch_local();
                fn dispatch_local() { forward("block item"); }
                fn forward(rule: &str) { Failure::Violation(0, rule); }
                forward("after declaration");
                let forward = |_| ();
                fn after_shadow() { forward("item under shadow"); }
                after_shadow();
                forward("closure decoy");
            }
            { fn forward(_: &str) {} forward("sibling decoy"); }
            forward("closure again");
        }
        fn other() { forward("function"); }
    "#;
    assert_ast_rules(
        ast_scan(text),
        &[
            "block item",
            "after declaration",
            "item under shadow",
            "closure",
            "closure again",
            "function",
        ],
    );
}

#[test]
fn helpers_refuse_visibility_generic_calls_and_function_values() {
    for space in [" ", "\n", "\u{200e}", "\u{200f}"] {
        for head in [
            "pub(crate) async",
            "pub(super) const",
            "pub unsafe",
            "pub extern \"C\"",
        ] {
            let report = ast_scan(&format!(
                "{head}{space}fn send(rule: &str) {{ Failure::Violation(0, rule); }}"
            ));
            assert!(report.helpers.is_empty());
            assert_eq!(report.failures.len(), 1);
            assert!(
                report.failures[0].ends_with("send is a visible helper"),
                "{report:?}"
            );
        }
    }
    let report = ast_scan(
        r#"
        fn send<T>(rule: &str) { Failure::Violation(0, rule); }
        fn run() { send::<Pair<A, B>>("generic"); take(send); }
    "#,
    );
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 2);
    assert!(
        report.failures[0].ends_with("send uses explicit generic arguments"),
        "{report:?}"
    );
    assert!(
        report.failures[1].ends_with("send used other than as a call"),
        "{report:?}"
    );
}

#[test]
fn type_syntax_and_const_parameters_do_not_displace_a_declaration() {
    let source = r#"
        #![allow(dead_code)]
        type Alias = <T as Rule<{ let _ = "type decoy"; 0 }>>::Label;
        const r#RULE_TEXT: Alias = "actual";
        fn buffer<const N: usize, #[allow(unused)] const RULE_TEXT: usize>() {}
        fn raise() { Failure::Violation(0, r#RULE_TEXT); }
    "#;
    let corpus = ast_fixture(&[("fixture.rs", source)], false);
    assert_eq!(
        corpus.catalog_constants("fixture.rs").unwrap(),
        [("RULE_TEXT".into(), "actual".into())]
    );
    assert_ast_rules(corpus.scan(), &["actual"]);
    for expr in ["lookup()", r#"r"raw""#, r#""prefix".trim()"#] {
        let local = format!(
            "type Rule = &'static str; const RULE_TEXT: Rule = {expr}; fn raise() {{ Failure::Violation(0, RULE_TEXT); }}"
        );
        let remote = "const RULE_TEXT: &str = \"fallback\";";
        let report = ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(
            report.failures[0].ends_with("unsupported initializer for RULE_TEXT"),
            "{report:?}"
        );
    }
}

#[test]
fn configuration_and_test_attributes_attach_to_their_own_items() {
    // `ast_scan` receives the complete qualified test attribute; the lane's text check reads its path in two pieces.
    let source = concat!(
        r##"
        wrap!(
            #[test]
        );
        #[::core::prelude::"##,
        r##"v1::test] fn qualified_unit() { Violation { rule: "qualified test" }; }
        #[opaque(Failure::Violation(0, "attribute of test"))]
        #[doc = "{ attribute brace }"]
        #[test] fn unit() {
            let _ = r#"first \" } \" then #[test]"#;
            Violation { rule: "test" };
        }
        #[cfg(false)] const RULE_TEXT: &str = "disabled";
        #[cfg_attr(true, cfg(not(true)))] const RULE_TEXT: &str = "nested cfg";
        mod inactive { #![cfg(false)] const RULE_TEXT: &str = "inactive module"; }
        const RULE_TEXT: &str = "enabled";
        fn run() {
            Failure::Violation(0, RULE_TEXT);
            if macro_rules != { const DIFFERENT: &str = "ordinary block"; Failure::Violation(0, DIFFERENT); 0 } {}
            if !{ const DIFFERENT: &str = "negated block"; Failure::Violation(0, DIFFERENT); false } {}
            let _ = 'scope: { const DIFFERENT: &str = "labelled block"; Failure::Violation(0, DIFFERENT); };
        }
    "##
    );
    assert_ast_rules(
        ast_scan(source),
        &[
            "enabled",
            "ordinary block",
            "negated block",
            "labelled block",
        ],
    );
}

#[test]
fn attached_paths_require_one_normalized_owner() {
    let first = r#"#[path = "./x/../child.rs"] mod actual;"#;
    for (decl, diagnostic) in [
        (r#"mod child;"#, "conflicting module owners"),
        (
            r#"#[path = "child.rs"] #[path = "other.rs"] mod repeated;"#,
            "duplicate module path",
        ),
        (
            r#"#[cfg_attr(test, cfg_attr(true, r#path = "child.rs"))] mod inline {}"#,
            "conditional module path",
        ),
        (
            r#"#[path = lookup!()] mod bad;"#,
            "expected a module path literal",
        ),
        (
            r#"#[path = "child.rs"tag] mod bad;"#,
            "expected a module path literal",
        ),
    ] {
        let text = format!("{first}\n{decl}");
        let report = ast_fixture(
            &[("lib.rs", &text), ("child.rs", ""), ("other.rs", "")],
            false,
        )
        .scan();
        assert_eq!(report.failures.len(), 1, "{decl}: {report:?}");
        assert!(
            report.failures[0].contains(diagnostic),
            "{decl}: {report:?}"
        );
    }
    let text = format!(
        "{first}\n#[path = \"child.rs\"] fn unrelated() {{}}\n#[cfg_attr(false, path = \"child.rs\")] mod decoy;"
    );
    let corpus = ast_fixture(&[("lib.rs", &text), ("child.rs", "")], false);
    assert_eq!(corpus.modules["child.rs"], "actual/");
    assert_ast_rules(corpus.scan(), &[]);
    let default_inline = r#"mod outer { #[path = "\x63hild.rs"] mod r#type; }"#;
    let corpus = ast_fixture(
        &[("parent.rs", default_inline), ("parent/outer/child.rs", "")],
        false,
    );
    assert_eq!(
        corpus.modules["parent/outer/child.rs"],
        "parent/outer/type/"
    );
    assert_ast_rules(corpus.scan(), &[]);
}

#[test]
fn private_item_pruning_uses_item_kind_and_exact_name() {
    let text = r#"
        const fn cold_const() { Violation { rule: "unused const fn" }; }
        async fn cold_async() { Violation { rule: "unused async fn" }; }
        unsafe extern "C" fn cold_ffi() { Violation { rule: "unused qualified fn" }; }
        static mut PRIVATE: Failure = Failure::Violation(0, "unused static");
        fn r() { Violation { rule: "raw call" }; }
        fn suffix() { Violation { rule: "literal suffix name" }; }
        #[doc = stringify!(mod noise)]
        impl Holder { fn finish(&mut self) { Violation { rule: "impl member" }; } }
        mod quiet { fn hidden() { Violation { rule: "unused inline member" }; } }
        pub fn run() { r#r(); preserve("marker"suffix); }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", text)], true).scan(),
        &["raw call", "literal suffix name", "impl member"],
    );
    let corpus = ast_fixture(
        &[
            (
                "owner.rs",
                "pub(crate)\nfn send(rule: &str) { Violation { rule }; }",
            ),
            (
                "caller.rs",
                "pub fn run() { super::owner::send(\"other module\"); }",
            ),
        ],
        true,
    );
    let report = corpus.scan();
    assert!(report.helpers.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].starts_with("owner.rs:2:"), "{report:?}");
    assert!(
        report.failures[0].ends_with("send is a visible helper"),
        "{report:?}"
    );
}

#[test]
fn nested_modules_use_their_path_directory_and_active_attributes() {
    let parent = concat!(
        r##"
        #![allow(dead_code)]
        const NOTE: &str = r#"#[path = "child.rs"] mod decoy;"#;
        #[path = "generated"]
        mod inline {
            "##,
        r##"#[cfg_attr(all(not(any()), any(test, all())), path = r"child.rs")]
            #[doc = stringify!(mod not_the_owner)]
            pub(crate) mod r#owner;
            #[cfg(not(all()))]
            #[path = "child.rs"]
            mod never;
            fn send(rule: &str) { Violation { rule }; }
        }
    "##
    );
    let child = "mod leaf;";
    let leaf = "pub fn run() { super::super::send(\"nested\"); }";
    let corpus = ast_fixture(
        &[
            ("parent.rs", parent),
            ("generated/child.rs", child),
            ("generated/leaf.rs", leaf),
        ],
        true,
    );
    assert_eq!(corpus.modules["generated/child.rs"], "parent/inline/owner/");
    assert_eq!(
        corpus.modules["generated/leaf.rs"],
        "parent/inline/owner/leaf/"
    );
    assert_ast_rules(corpus.scan(), &["nested"]);
}

#[test]
fn intentionally_excluded_modules_do_not_supply_owners_or_rules() {
    let explicit = r#"#[cfg(test)] #[path = "fixture/tests.rs"] mod checks;"#;
    let excluded = r#"pub fn raise() { Failure::Violation(0, "excluded source"); }"#;
    let corpus = ast_fixture(
        &[("lib.rs", explicit), ("fixture/tests.rs", excluded)],
        false,
    );
    assert!(!corpus.modules.contains_key("fixture/tests.rs"));
    assert_ast_rules(corpus.scan(), &[]);
    let plain = ast_fixture(
        &[("lib.rs", "mod tests;"), ("tests/mod.rs", excluded)],
        false,
    );
    assert!(!plain.modules.contains_key("tests/mod.rs"));
    assert_ast_rules(plain.scan(), &[]);
    let absent = ast_fixture(&[("lib.rs", explicit)], false).scan();
    assert_ast_refusal(&absent, "has no scanned source");
}

#[test]
fn module_identity_refuses_cycles_conflicts_and_unknown_paths() {
    let first = r#"#[path = "b.rs"] mod b;"#;
    for (other, diagnostic) in [
        (r#"#[path = "a.rs"] mod a;"#, "cycle in module declarations"),
        (
            r#"#[path = "b.rs"] mod different;"#,
            "conflicting module owners",
        ),
        (
            r#"#[cfg_attr(test, cfg_attr(not(any()), path = "a.rs"))] mod a;"#,
            "conditional module path",
        ),
        (
            r#"#[path = "../outside.rs"] mod outside;"#,
            "module path ../outside.rs has no scanned source",
        ),
        (
            r#"#[path = "/outside.rs"] mod outside;"#,
            "module path leaves the source root",
        ),
        (
            r#"#[path = "absent.rs"] mod absent;"#,
            "has no scanned source",
        ),
        (
            r#"#[path = "a.rs"suffix] mod a;"#,
            "expected a module path literal",
        ),
        (
            r#"#[path = concat!("a.rs")] mod a;"#,
            "expected a module path literal",
        ),
        (
            r#"#[path = b"a.rs"] mod a;"#,
            "expected a module path literal",
        ),
    ] {
        let report = ast_fixture(&[("a.rs", first), ("b.rs", other)], false).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.contains(diagnostic)),
            "{report:?}"
        );
    }
    // A path that leaves the source root names a file by its place against
    // the root, and the file's plain child stands beside it.
    let outside = ast_fixture(
        &[
            (
                "bin/tool.rs",
                r#"#[path = "../../benches/tool/mod.rs"] mod tool;"#,
            ),
            ("../benches/tool/mod.rs", "mod inner;"),
            (
                "../benches/tool/inner.rs",
                r#"pub fn raise() { Failure::Violation(0, "outside source"); }"#,
            ),
        ],
        false,
    );
    assert_eq!(
        outside.modules["../benches/tool/inner.rs"],
        "bin/tool/tool/inner/"
    );
    assert_ast_rules(outside.scan(), &["outside source"]);
}

/// An `include!` whose path leaves the source root is unsupported, where
/// the corpus holds no such file and where a module declaration names the
/// same file: a module's path can leave the root, and an include's cannot.
/// A join shared with the module's path would record the include, and the
/// scan would fail with another text or read the file a second way.
#[test]
fn an_include_that_leaves_the_source_root_is_unsupported() {
    let raise = r#"pub fn raise() { Failure::Violation(0, "outside source"); }"#;
    let alone = ast_fixture(&[("lib.rs", r#"include!("../outside.rs");"#)], false).scan();
    let root = "#[path = \"../outside.rs\"] mod outside;\ninclude!(\"../outside.rs\");";
    let declared = ast_fixture(&[("lib.rs", root), ("../outside.rs", raise)], false).scan();
    assert_eq!(
        [alone.failures, declared.failures],
        [
            ["lib.rs:1:1: unsupported include"],
            ["lib.rs:2:1: unsupported include"]
        ]
    );
}

#[test]
fn configured_parameters_and_arguments_use_live_slots() {
    let text = r#"
        #[cfg(true)] fn from_parameter(#[cfg(any())] _: u8, rule: &str) { Violation { rule }; }
        #[cfg(all(),)] fn from_argument(rule: &str) { Violation { rule }; }
        #[cfg(false)] fn excluded() { Violation { rule: "disabled" }; }
        #[cfg(r#false)] fn unknown() { Violation { rule: "raw config name" }; }
        impl Checker { fn note(&self, rule: &str) { Violation { rule }; } }
        #[cfg_attr(true, allow(dead_code))]
        pub fn run() {
            from_parameter("configured parameter");
            unknown();
            from_argument(#[cfg(any())] "dropped argument", "configured argument");
            checker.note(#[cfg(any())] "dropped method argument", "configured method");
            let closure = |#[cfg(any())] _: u8, rule| Violation { rule };
            closure("configured closure");
            let (_, rule) = (0, #[cfg(any())] "dropped tuple slot", "configured tuple");
            Failure::Violation(0, #[cfg(any())] "dropped sink argument", rule);
        }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", text)], true).scan(),
        &[
            "configured parameter",
            "configured argument",
            "configured method",
            "configured closure",
            "configured tuple",
            "raw config name",
        ],
    );
    let invalid = ast_fixture(
        &[(
            "fixture.rs",
            "#[cfg()] fn broken() { Violation { rule: \"invalid\" }; } pub fn run() { broken(); }",
        )],
        true,
    )
    .scan();
    assert!(invalid.rules.is_empty());
    assert_eq!(invalid.failures.len(), 1);
    assert!(invalid.failures[0].ends_with("cfg takes one predicate"));
    let missing = ast_scan(
        "fn emit(#[cfg(false)] _disabled: u8, rule: &str) { Violation { rule }; } fn run() { emit(); }",
    );
    assert!(missing.rules.is_empty());
    assert_eq!(missing.failures.len(), 1);
    assert!(missing.failures[0].ends_with("emit without its rule argument"));
}

#[test]
fn configuration_cannot_guess_a_rule_slot() {
    for (source, failure) in [
        (
            r#"fn emit(#[cfg(option)] _note: &str, rule: &str) { Violation { rule }; } fn run() { emit("optional", "live"); }"#,
            "conditional rule parameter slot",
        ),
        (
            r#"fn emit(_note: &str, rule: &str) { Violation { rule }; } fn run() { emit(#[cfg(option)] "optional", "live"); }"#,
            "conditional rule argument slot",
        ),
        (
            r#"fn run() { Failure::Violation(0, #[cfg(option)] "maybe"); }"#,
            "conditional rule argument slot",
        ),
        (
            r#"fn run() { let (_, rule) = (0, #[cfg(option)] "maybe"); Violation { rule }; }"#,
            "conditional tuple rule slot",
        ),
        (
            r#"fn run() { let emit = |#[cfg(option)] _note, rule| Violation { rule }; emit("optional", "live"); }"#,
            "conditional rule parameter slot",
        ),
    ] {
        assert_ast_refusal(&ast_scan(source), failure);
    }
}

#[test]
fn a_conditional_suffix_preserves_earlier_rule_slots() {
    assert_ast_rules(
        ast_scan(
            r#"
        fn parameter(rule: &str, #[cfg(option)] _extra: u32) { Violation { rule }; }
        fn argument(rule: &str) { Violation { rule }; }
        fn run() {
            parameter("fixed parameter");
            argument("fixed argument", #[cfg(option)] 0);
            Failure::Violation(0, "fixed sink", #[cfg(option)] 0);
            let (rule, _) = ("fixed tuple", 1, #[cfg(option)] 2);
            Violation { rule };
        }
    "#,
        ),
        &[
            "fixed parameter",
            "fixed argument",
            "fixed sink",
            "fixed tuple",
        ],
    );
}

#[test]
fn match_guards_shadow_only_in_their_arm() {
    for body in [
        "match check() { _ if let Some(rule) = pick() && flag => Violation { rule }, _ => other() };",
        "let rule = match check() { _ if let Some(rule) = pick() => rule, _ => \"sibling\" }; Violation { rule };",
    ] {
        let source =
            format!("fn run(rule: &str) {{ {body} }} fn call() {{ run(\"outer decoy\"); }}");
        let report = ast_scan(&source);
        assert!(!report.rules.contains("outer decoy"), "{report:?}");
        assert_eq!(report.rules.contains("sibling"), body.starts_with("let"));
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].ends_with("unresolved rule rule in run"));
    }
    assert_ast_rules(
        ast_scan(
            r#"
        fn run(rule: &str) {
            match check() { _ if let Some(rule) = { Violation { rule }; pick() } => consume(rule), _ => other() };
            Violation { rule };
        }
        fn call() { run("outer at guard initializer and after match"); }
    "#,
        ),
        &["outer at guard initializer and after match"],
    );
}

#[test]
fn rule_block_labels_and_escaping_breaks_are_distinct() {
    let report =
        ast_scan(r#"fn run() { Failure::Violation(0, 'value: { break 'value "yielded"; }); }"#);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("unsupported labeled rule block"));
    assert_ast_rules(
        ast_scan(
            r#"
        fn run() { 'outer: loop { let rule = match x {
            0 => break 'outer,
            1 => ::core::panic!("panic arm"),
            2 => ::std::unreachable!("unreachable arm"),
            _ => "still a rule",
        }; Violation { rule }; } }
    "#,
        ),
        &["still a rule"],
    );
}

#[test]
fn disabled_members_leave_attributes_and_initializers_out() {
    let text = r#"
        trait Mode {
            #[cfg(any())] const HIDDEN: Failure = Failure::Violation(0, "disabled const");
            const LIVE: Failure = Failure::Violation(0, "live const");
            #[cfg(any())] wrap!(Failure::Violation(0, "disabled trait macro"));
        }
        impl Shape {
            #[cfg(any())] wrap! { fn child() { Failure::Violation(0, "disabled impl item macro"); } }
            #[cfg(any())] wrap!(Failure::Violation(0, "disabled opaque impl macro"));
        }
        unsafe extern "C" { #[cfg(any())] wrap!(Failure::Violation(0, "disabled extern macro")); }
    "#;
    assert_ast_rules(ast_scan(text), &["live const"]);
    // An impl member macro can discard the members it receives.
    let enabled_member = ast_scan(
        r#"impl Shape { wrap! { fn enabled() { Failure::Violation(0, "enabled impl macro"); } } }"#,
    );
    assert_failure_contains(&enabled_member, "opaque wrap can hide a rule sink");
    let enabled_opaque =
        ast_scan(r#"trait Mode { wrap!(Failure::Violation(0, "enabled opaque macro")); }"#);
    assert_ast_refusal(&enabled_opaque, "opaque wrap can hide a rule sink");
}

#[test]
fn associated_aliases_and_qualified_failure_constructors_are_covered() {
    for text in [
        "impl T for Thing { type Error = (Failure); fn run() { Self::Error::Violation(0, \"alias\"); } }",
        "trait T { type Error = (crate::Failure); }",
        "type Other = oracle::Violation;",
        "use oracle::Violation as Other;",
    ] {
        let report = ast_scan(text);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{text}: {report:?}");
        assert!(report.failures[0].ends_with("renames Failure or imports its variants"));
    }
    let report = ast_scan("fn run() { Failure::Violation { 0: 0, 1: \"struct spelling\" }; }");
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("Failure::Violation not called"));
    assert_ast_rules(
        ast_scan(
            r#"
        trait Mode { #[cfg(any())] type Error = Failure; }
        fn run() { match x { Failure::Violation { 0: _, .. } => (), _ => () } <Failure>::Violation(0, "qualified"); }
        impl (Failure) { fn own() { Self::Violation(0, "inside impl"); } }
    "#,
        ),
        &["qualified", "inside impl"],
    );
}

#[test]
fn cfg_applies_to_test_functions_statements_arms_and_fields() {
    let source = r#"
        #[test] fn test() { Failure::Violation(0, "test"); }
        #[cfg_attr(not(any()), test)] fn conditional_test() { Failure::Violation(0, "test attr"); }
        #[cfg(test)] pub mod harness {
            pub fn run() {
                #[cfg(all(test, not(true)))]
                Failure::Violation(0, "disabled");
                let rule = match value() {
                    #[cfg(not(any(test, all())))] _ => "disabled arm",
                    _ => "active arm",
                };
                let _ = Tuple { #[cfg(all(not(any()), any()))] 0: Failure::Violation(0, "disabled numbered field"), 1: ok() };
                Violation { #[cfg(not(all()))] rule: "disabled field", r#rule };
            }
        }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", source)], true).scan(),
        &["active arm"],
    );
}

#[test]
fn conditional_and_pruned_outer_attributes_keep_opaque_headers() {
    let sink = "pub fn raise() { Failure::Violation(0, RULE_TEXT); }";
    let remote = "pub const RULE_TEXT: &str = \"remote\";";
    let marker = r#"opaque(const RULE_TEXT: &str = "hidden";)"#;
    for meta in [
        marker.to_owned(),
        format!("cfg_attr(true, {marker})"),
        format!("cfg_attr(test, cfg_attr(true, {marker}))"),
        r#"cfg_attr(true, doc = stringify!(const RULE_TEXT: &str = "hidden";))"#.into(),
    ] {
        for item in [
            "fn unused() {}",
            "const UNUSED: u32 = 0;",
            "static UNUSED: u8 = 0;",
        ] {
            let other = format!("mod inner {{ #[{meta}] {item} }}");
            let report = ast_fixture(
                &[
                    ("sink.rs", sink),
                    ("remote.rs", remote),
                    ("marked.rs", &other),
                ],
                true,
            )
            .scan();
            assert!(report.rules.is_empty(), "{report:?}");
            assert_eq!(report.failures.len(), 1, "{report:?}");
            assert!(report.failures[0].starts_with("marked.rs:1:"));
            assert!(report.failures[0].ends_with("can declare rule constant RULE_TEXT"));
            let same = format!("{other}\n{sink}");
            let report = ast_fixture(&[("marked.rs", &same), ("remote.rs", remote)], true).scan();
            assert!(report.rules.is_empty(), "{report:?}");
            assert_eq!(report.failures.len(), 1, "{report:?}");
            assert!(report.failures[0].starts_with("marked.rs:1:"));
            assert!(report.failures[0].ends_with("can declare rule constant RULE_TEXT"));
        }
    }
    for other in [
        format!("#[cfg_attr(false, {marker})] fn off() {{}}"),
        format!("#[cfg(false)] #[{marker}] fn off() {{}}"),
        "fn disjoint() {}".into(),
    ] {
        assert_ast_rules(
            ast_fixture(
                &[
                    ("sink.rs", sink),
                    ("remote.rs", remote),
                    ("other.rs", &other),
                ],
                true,
            )
            .scan(),
            &["remote"],
        );
    }
    for other in [
        format!("trait T {{ #[{marker}] fn method(); }}"),
        format!("fn other() {{ #[{marker}] while ready() {{}} }}"),
        format!("fn other() {{ #[{marker}] for entry in values {{}} }}"),
    ] {
        let report = ast_fixture(
            &[
                ("sink.rs", sink),
                ("remote.rs", remote),
                ("marked.rs", &other),
            ],
            false,
        )
        .scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].starts_with("marked.rs:1:"));
        assert!(
            report.failures[0]
                .ends_with("opaque attribute opaque can declare rule constant RULE_TEXT")
        );
    }
}

#[test]
fn opaque_verbatim_and_failure_impl_markers_are_located() {
    for text in [
        r#"wrap! { trait T { pub const ERROR: Failure = Failure::Violation(0, "hidden"); } }"#,
        r#"impl Failure { fn run() { wrap!(Self::Violation(0, "hidden")); } }"#,
        r#"fn run() { wrap!(<Failure>::Violation(0, "qualified opaque")); }"#,
        r#"fn run() { wrap!(return <Failure>::Violation(0, "qualified after return")); }"#,
        r#"fn run() { wrap!('outer: loop { break 'outer <Failure>::Violation(0, "qualified after label"); }); }"#,
        r#"fn run() { wrap!(match <Failure>::Violation(0, "qualified scrutinee") { _ => () }); }"#,
        r#"fn run() { wrap!(for _ in <Failure>::Violation(0, "qualified iterator").items() {}); }"#,
        r#"fn run() { wrap!(if <Failure>::Violation(0, "qualified if").is_bad() {}); }"#,
        r#"fn run() { wrap!(while <Failure>::Violation(0, "qualified while").is_bad() {}); }"#,
        r#"wrap!(tokens, type E = crate::Failure;);"#,
    ] {
        let report = ast_scan(text);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].starts_with("fixture.rs:1:"));
        assert!(report.failures[0].contains("opaque wrap"));
    }
    assert_ast_rules(
        ast_scan(r#"impl Other { fn run() { wrap!(Self::Violation(0, "ordinary variant")); } }"#),
        &[],
    );
    assert_ast_rules(
        ast_scan("impl Failure { fn run() { wrap!(<Self as Trait>::method()); } }"),
        &[],
    );
    let loop_pattern = ast_scan("fn run() { for box Failure::Violation(_, _) in values {} }");
    assert_ast_refusals(
        &loop_pattern,
        &[
            "fixture.rs:1:16: opaque unparsed syntax can hide a rule sink",
            "fixture.rs:1:16: unparsed pattern can bind a rule name",
        ],
    );
    // Opaque tokens that hold `Failure` with `Violation` can build a sink
    // in any arrangement, a generic argument's included.
    assert_ast_refusal(
        &ast_scan(r#"fn run() { wrap!(Wrapper::<Failure>::Violation(0, "unrelated variant")); }"#),
        "opaque wrap can hide a rule sink",
    );
    let qualified =
        ast_scan(r#"fn run() { wrap!(<crate::Failure>::Violation(0, "hidden variant")); }"#);
    assert_ast_refusal(&qualified, "opaque wrap can hide a rule sink");
    let marked = r#"wrap! { trait T { pub const RULE_TEXT: &str = "hidden"; } }"#;
    let sink = "fn run() { Violation { rule: RULE_TEXT }; }";
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let report = ast_fixture(
        &[
            ("macro.rs", marked),
            ("sink.rs", sink),
            ("remote.rs", remote),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].starts_with("macro.rs:1:"));
    assert!(report.failures[0].contains("opaque wrap"));
    assert!(report.failures[0].ends_with("can declare rule constant RULE_TEXT"));
}

#[test]
fn parsed_macro_declarations_supply_obstructions_instead_of_bindings() {
    assert_ast_rules(
        ast_scan(
            r#"wrap! { mod inline { fn producer() { Failure::Violation(0, "inline payload rule"); } } }"#,
        ),
        &["inline payload rule"],
    );
    let sink = "fn run() { Failure::Violation(0, RULE_TEXT); }";
    let remote = "pub const RULE_TEXT: &str = \"remote\";";
    let payload = r#"const RULE_TEXT: &str = "hidden";"#;
    for wrapper in [
        "wrap",
        "stringify",
        "std::stringify",
        "core::stringify",
        "::core::stringify",
        "r#stringify",
    ] {
        let source = format!("{wrapper}! {{ {payload} }}\n{sink}");
        let report = ast_fixture(&[("sink.rs", &source), ("remote.rs", remote)], false).scan();
        assert_refusal_includes(&report, "can declare rule constant RULE_TEXT");
    }
    let block = format!("fn run() {{ wrap! {{ {payload} }} Failure::Violation(0, RULE_TEXT); }}");
    let report = ast_fixture(&[("sink.rs", &block), ("remote.rs", remote)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("opaque wrap can declare rule constant RULE_TEXT"));
    let third = format!("wrap! {{ {payload} }}");
    let report = ast_fixture(
        &[
            ("sink.rs", sink),
            ("remote.rs", remote),
            ("third.rs", &third),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].starts_with("third.rs:1:"));
    assert!(report.failures[0].ends_with("opaque wrap can declare rule constant RULE_TEXT"));
    let own = format!("{sink}\nconst RULE_TEXT: &str = \"own\";");
    assert_ast_rules(
        ast_fixture(
            &[
                ("sink.rs", &own),
                ("remote.rs", remote),
                ("third.rs", &third),
            ],
            false,
        )
        .scan(),
        &["own"],
    );
    for wrapper in ["wrap", "::core::stringify"] {
        let source = format!("{wrapper}! {{ #[path = \"child.rs\"] mod false_owner; }}");
        let corpus = ast_fixture(&[("parent.rs", &source), ("child.rs", "")], false);
        assert_eq!(corpus.modules["child.rs"], "child/");
        let report = corpus.scan();
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].contains("can hide a"), "{report:?}");
        assert!(
            report.failures[0].contains("module declaration"),
            "{report:?}"
        );
    }
}

#[test]
fn opaque_token_trees_cannot_credit_or_hide_marked_sinks() {
    let report = ast_scan(
        r#"
        passthrough! { fn raise() { Failure::Violation(0, "parsed item"); } }
    "#,
    );
    assert_ast_rules(report, &["parsed item"]);
    for (source, message) in [
        (
            r#"fn raise() { wrap!([tag], Failure::Violation(0, "hidden")); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"fn raise() { wrap!([tag], Violation { r#rule: "hidden" }); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"opaque!(#[path = "child.rs"] mod child; [trailing]);"#,
            "opaque opaque can hide a module declaration",
        ),
        (
            r#"#[doc = stringify!(#[path = "child.rs"] mod child;)] fn mark() {}"#,
            "opaque stringify can hide a module declaration",
        ),
        (
            r#"fn raise() { wrap!(use Failure::Violation; [tag]); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"wrap!(Failure, Violation, "hidden");"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"wrap!(Failure, obligation, Violation, "hidden");"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"wrap!(tag, type Alias = Failure;);"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"fn send(rule: &str) { Violation { rule }; } fn raise() { wrap!(send("hidden")); }"#,
            "opaque wrap can call helper send",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].starts_with("fixture.rs:1:"));
        assert!(report.failures[0].ends_with(message), "{report:?}");
    }
    for source in [
        r#"macro_rules! phantom { () => { const RULE_TEXT: &str = "candidate"; }; }"#,
        r#"#[doc = stringify!(const RULE_TEXT: &str = "candidate";)] fn mark() {}"#,
        r#"#[opaque(const RULE_TEXT: &str = "candidate";)] fn mark() {}"#,
    ] {
        let corpus = ast_fixture(
            &[
                (
                    "fixture.rs",
                    "fn raise() { Failure::Violation(0, RULE_TEXT); }",
                ),
                ("b.rs", "const RULE_TEXT: &str = \"remote\";"),
                ("c.rs", source),
            ],
            false,
        );
        let report = corpus.scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].starts_with("c.rs:1:"));
        assert!(report.failures[0].ends_with("can declare rule constant RULE_TEXT"));
    }
}

#[test]
fn aliases_and_constructor_values_fail_while_patterns_and_literals_stay_inert() {
    assert_ast_rules(
        ast_scan(
            r###"
        fn run() {
            let _ = r##"Failure::Violation(0, "inside a raw string"); use Failure::*;"##;
            let _: (char, char) = ('\'', '"');
            let _ = match check() { Failure::Violation(_, _) => true, _ => false };
            let Failure::Violation(_, "pattern")=check() else { return; };
            let Failure::Violation(_, "another pattern")
                =check() else { return; };
            assert!(matches!(check(), Verdict::Violation(_)));
            r#Failure::r#Violation(0, "raw tuple");
            if check() == Failure::Violation(0, "a real comparison") { return; }
            Violation { rule: "suffixed\x20value"suffix };
        }
    "###,
        ),
        &["a real comparison", "raw tuple", "suffixed value"],
    );
    for text in [
        "use crate::r#Failure as F;",
        "use crate::{self as root, r#Failure::{Violation as V}};",
        "use root::Failure::*;",
        "type F = crate::world::Failure;",
        "fn run() { let _ = Failure::Violation; }",
        "fn run() { Failure::Violation(0); }",
    ] {
        let report = ast_scan(text);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{text}: {report:?}");
    }
    let report = ast_scan("fn complete() {}\nfn bad() { let _ = r#\"unterminated; }");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].starts_with("fixture.rs:2:"),
        "{report:?}"
    );
    assert!(report.failures[0].contains("cannot parse Rust source"));
}

#[test]
fn pruning_uses_identifiers_and_literal_values_without_prefixes() {
    let text = r#"
        fn r() { Failure::Violation(0, "raw prefix"); }
        fn b() { Failure::Violation(0, "byte prefix"); }
        fn c() { Failure::Violation(0, "C prefix"); }
        fn used_only_by_test() { Failure::Violation(0, "test dependency"); }
        fn uses_literal_name() { Failure::Violation(0, "retained by name"); }
        #[test] fn test() { used_only_by_test(); }
        pub fn run<'r#longer>() { take(r#arg, r"", b"", c"", "uses_literal_name"); }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", text)], true).scan(),
        &["retained by name"],
    );
}

#[test]
fn history_names_exempt_unrenamed_imports_and_declared_endings() {
    let constants = [("SAVED".into(), "actual rule".into())];
    for (source, writes) in [
        (
            r##"fn run() { use crate::rules::{r#SAVED}; let _ = r#Expect::r#Violation(0, (&r#SAVED,)); let _ = r#"SAVED and \"actual rule\""#; }"##,
            false,
        ),
        ("fn run() { use crate::rules::{r#SAVED as Kept}; }", false),
        (
            "fn run() { Expect::Violation(0, { use crate::rules::{r#SAVED as Kept}; Kept }); }",
            false,
        ),
        ("fn run() { emit(r#SAVED); }", true),
        ("const SAVED_MORE: &str = \"different\";", false),
        (
            r#"fn run() { show(b"actual rule", c"actual rule", r"actual rule"); }"#,
            false,
        ),
        (r#"fn run() { emit("actual\x20rule"); }"#, true),
        (r#"fn run() { emit("actual rule"suffix); }"#, true),
        ("fn run() { assert_eq!(observed, r#SAVED); }", false),
        ("fn run() { pass!(use, r#SAVED); }", false),
        ("fn run() { pass!(Expect : : Violation(r#SAVED)); }", false),
        (r#"fn run() { notice!("actual\x20rule"); }"#, true),
        ("fn run() { vec![Expect::Violation(0, r#SAVED)]; }", false),
        ("fn run() { Expect::Violation(0, pass!(r#SAVED)); }", false),
        (
            "fn run() { pass!(@tokens; use crate::rules::{r#SAVED};); }",
            false,
        ),
        (
            "fn run() { pass!(@tokens; use crate::rules::{r#SAVED as Defined};); }",
            false,
        ),
        (
            r#"fn run() { notice!("SAVED", b"actual rule", c"actual rule", r"actual rule"); }"#,
            false,
        ),
    ] {
        let corpus = ast_fixture(&[("net/world_tests/histories/check.rs", source)], false);
        assert_eq!(
            corpus.writes(
                |path| path == "net/world_tests/histories/check.rs",
                "actual rule",
                &constants
            ),
            writes,
            "{source}"
        );
    }
    let cooked = ast_fixture(
        &[(
            "net/world_tests/histories/cooked.rs",
            r#"pub fn raise() { Failure::Violation(0, "actual\x20rule"); }"#,
        )],
        true,
    );
    assert_ast_rules(cooked.scan(), &["actual rule"]);
    assert!(cooked.writes(
        |path| path == "net/world_tests/histories/cooked.rs",
        "actual rule",
        &[]
    ));
    let punctuation = r#"fn run() { emit("other", ", "); }"#;
    assert!(ast_fixture(&[("history.rs", punctuation)], false).writes(|_| true, ", ", &[]));
    let elsewhere = ast_fixture(&[("elsewhere.rs", r#"fn run() { emit(r#SAVED); }"#)], false);
    assert!(!elsewhere.writes(
        |path| path.starts_with("net/world_tests/histories"),
        "actual rule",
        &constants
    ));
}

#[test]
fn declared_forwarding_uses_wrapper_arguments_in_the_named_function() {
    let source = r##"
        const ONE: &str = "rule from a constant";
        impl Cluster {
            fn binding_rule(&self) -> Option<&str> {
                let _ = r#"Some(\"literal decoy\") and then_some(\"decoy\")"#;
                if check() { return Some(ONE); }
                (ready() == Ready::Now).then_some("rule from then_some")
            }
            fn check(&self) {
                if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }
            }
        }
    "##;
    let report = ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    assert_eq!(report.forwarded.len(), 1);
    assert_ast_rules(report, &["rule from a constant", "rule from then_some"]);
}

#[test]
fn unsupported_binders_mask_same_named_outer_rule() {
    assert_ast_rules(
        ast_scan(
            r#"
        fn run() {
            let (rule, ..) = match item { _ => ("fixed tuple prefix", 42) };
            Violation { rule };
        }
    "#,
        ),
        &["fixed tuple prefix"],
    );
    for (body, expected) in [
        (
            "let (_, .., rule) = match x { _ => (0, 1, \"inner\") }; Violation { rule };",
            "unsupported binding pattern",
        ),
        (
            "if let (rule, _) = pick() { Violation { rule }; }",
            "unresolved rule rule in run",
        ),
        (
            "while let (rule, _) = pick() { Violation { rule }; }",
            "unresolved rule rule in run",
        ),
        (
            "if good && let (rule, _) = pick() { Violation { rule }; }",
            "unresolved rule rule in run",
        ),
        (
            "for rule in values { Violation { rule }; }",
            "unresolved rule rule in run",
        ),
        (
            "match x { (rule, _) => Violation { rule } }",
            "unresolved rule rule in run",
        ),
        (
            "let nested = |(rule, _)| Violation { rule }; nested((\"inner\", 0));",
            "unsupported closure parameter",
        ),
        (
            "let rule = match x { _ => { let mut rule = \"inner\"; rule = pick(); rule } }; Violation { rule };",
            "unsupported rule block",
        ),
        (
            "let rule = match x { _ => { \"receiver\" }.pick() }; Violation { rule };",
            "unsupported rule expression",
        ),
        (
            "let rule = match x { _ => { \"receiver\" }? }; Violation { rule };",
            "unsupported rule expression",
        ),
        (
            "let rule = match x {}; Violation { rule };",
            "match binds no rule",
        ),
    ] {
        let source = format!("fn run(rule: &str) {{ {body} }} fn caller() {{ run(\"outer\"); }}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{body}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{body}: {report:?}");
        assert!(report.failures[0].ends_with(expected), "{body}: {report:?}");
    }
}

#[test]
fn rule_block_tails_use_their_lexical_bindings() {
    assert_ast_rules(
        ast_scan(
            r#"
        fn caller(rule: &str) {
            let rule = match choose { _ => { Failure::Violation(0, rule); "initializer" } };
            Failure::Violation(0, rule);
        }
        fn other() { caller("argument"); }
    "#,
        ),
        &["argument", "initializer"],
    );
    assert_ast_rules(
        ast_scan(
            r#"
        fn caller(rule: &str) {
            let rule = match x { _ => { let rule = "inner"; rule } };
            Violation { rule };
        }
        fn other() { caller("outer decoy"); }
    "#,
        ),
        &["inner"],
    );
}

#[test]
fn a_macro_that_names_an_immutable_rule_binding_fails_the_scan() {
    for operand in [
        r#"core::stringify!(rule = "quoted")"#,
        r#"wrap!(rule == "compared")"#,
        "wrap!(&rule)",
        "wrap!(rule, consume(0))",
    ] {
        let source = format!(
            r#"fn run() {{ let rule = "initial text"; {operand}; Failure::Violation(0, rule); }}"#,
        );
        assert_refusal_includes(&ast_scan(&source), "rule binding can be changed");
    }
}

#[test]
fn ref_patterns_beside_an_immutable_rule_binding_keep_or_refuse_its_credit() {
    for inert in [
        "match rule { ref slot => consume(slot) }",
        "if let ref slot = rule { consume(slot); }",
        "match other { ref mut slot => *slot = replace() }",
        "for ref mut slot in [rule] { *slot = replace(); }",
        "#[cfg(any())] let ref mut slot = rule;",
    ] {
        let source = format!("fn run() {{ let rule = \"kept\"; {inert} Violation {{ rule }}; }}");
        assert_ast_rules(ast_scan(&source), &["kept"]);
    }
    let arm = "match rule { #[cfg(any())] ref mut slot => *slot = replace(), _ => {} }";
    let source = format!("fn run() {{ let rule = \"kept\"; {arm} Violation {{ rule }}; }}");
    assert_ast_refusal(&ast_scan(&source), "rule binding can be changed");
}

#[test]
fn a_rule_binding_keeps_its_credit_unless_its_pattern_declares_it_mutable() {
    for source in [
        r#"fn run() { let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let mut rule = "shadowed"; let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; { let mut rule = "inner"; rule.clone_from(&replace()); } Violation { rule }; }"#,
        r#"fn run(rule: &str) { consume(rule.len()); Violation { rule }; } fn dispatch() { run("kept"); }"#,
        r#"fn run() { let rule = "kept"; if choose() { return; } Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; let quoted = stringify!(rule); Violation { rule }; }"#,
    ] {
        assert_ast_rules(ast_scan(source), &["kept"]);
    }
    for (source, sink) in [
        (
            r#"fn run() { let mut rule = "kept"; if choose() { return; } Violation { rule }; }"#,
            "1:71",
        ),
        (
            r#"fn run() { let mut rule = "kept"; let quoted = stringify!(rule); Violation { rule }; }"#,
            "1:78",
        ),
    ] {
        assert_ast_refusals(
            &ast_scan(source),
            &[&format!("fixture.rs:{sink}: rule binding can be changed")],
        );
    }
}

#[test]
fn mutable_locals_of_rule_blocks_receive_no_credit() {
    for source in [
        r#"fn run() { Failure::Violation(0, { let mut rule = "old"; match { rule = "new"; 0 } { _ => rule } }); }"#,
        r#"fn run() { Failure::Violation(0, { let mut rule = "old"; match 0 { _ if { rule = "new"; true } => rule, _ => rule } }); }"#,
        r#"fn run() { Failure::Violation(0, { let mut rule = "old"; if { rule = "new"; true } { rule } else { rule } }); }"#,
        r#"fn run() { Failure::Violation(0, { let mut rule = "old"; if { update(&mut rule); true } { rule } else { rule } }); }"#,
        r#"fn run() { let rule = { let mut rule = "old"; match { rule = "new"; 0 } { _ => rule } }; Violation { rule }; }"#,
        r#"fn run() { let rule = { let (mut rule, _) = ("old", 0); match { rule = "new"; 0 } { _ => rule } }; Violation { rule }; }"#,
        r#"fn run() { Failure::Violation(0, { let mut rule = "old"; #[cfg(option)] let ref mut slot = rule; rule }); }"#,
        r#"fn send(rule: &str) { Violation { rule }; }
           fn run() { send({ let ref mut rule = "old"; match { *rule = "new"; 0 } { _ => rule } }); }"#,
    ] {
        assert_ast_refusal(&ast_scan(source), "rule binding can be changed");
    }
    assert_ast_rules(
        ast_scan(
            r#"fn run() {
                Failure::Violation(0, { let rule = "kept"; match { consume(rule); 0 } { _ => rule } });
                let outer = "captured";
                let rule = { let (rule, _) = (outer, 0); if ready() { rule } else { "other" } };
                Violation { rule };
            }"#,
        ),
        &["captured", "kept", "other"],
    );
}

#[test]
fn trait_helpers_and_function_values_receive_diagnostics() {
    for source in [
        "trait T { fn send(&self, rule: &str) { Violation { rule }; } }",
        "impl Trait for Type { fn send(&self, rule: &str) { Violation { rule }; } }",
        r#"pub trait Trait { fn send(&self, rule: &str); }
            mod child { pub struct Type; impl super::Trait for Type {
                fn send(&self, rule: &str) { Failure::Violation(0, rule); }
            } }
            fn run() { child::Type.send("parent argument"); }"#,
    ] {
        let report = ast_scan(source);
        assert!(report.helpers.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(
            report.failures[0].ends_with("send is a visible helper"),
            "{report:?}"
        );
    }
    for value in [
        "[send]",
        "{ send }",
        "S { apply: send }",
        "match x { _ =>send }",
        "return send",
        "if a { send } else { send }",
        "loop { break send; }",
    ] {
        let source = format!(
            "fn send(rule: &str) {{ Violation {{ rule }}; }} fn caller() {{ let _ = {value}; }}"
        );
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(
            report.failures.len(),
            1 + usize::from(value.starts_with("if a")),
            "{report:?}"
        );
        assert!(
            report
                .failures
                .iter()
                .all(|failure| failure.ends_with("send used other than as a call")),
            "{report:?}"
        );
    }
    assert_ast_rules(
        ast_scan(
            r#"unsafe extern "C" fn send(rule: &str) { Violation { rule }; } fn run() { send("private"); }"#,
        ),
        &["private"],
    );
}

#[test]
fn configured_bindings_and_writes_refuse_uncertain_values() {
    for body in [
        r#"#[cfg(option)] let rule = "one"; #[cfg(not(option))] let rule = "two"; Violation { rule };"#,
        r#"#[cfg(option)] const RULE_TEXT: &str = "one"; #[cfg(not(option))] const RULE_TEXT: &str = "two"; Violation { rule: RULE_TEXT };"#,
    ] {
        let report = ast_scan(&format!("fn run() {{ {body} }}"));
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].ends_with("conditional rule binding"));
    }
    for source in [
        r#"const RULE_TEXT: &str = "default"; mod child { use super::*; #[cfg(feature = "x")] const RULE_TEXT: &str = "feature"; fn raise() { Failure::Violation(0, RULE_TEXT); } }"#,
        r#"#[cfg(feature = "x")] const RULE_TEXT: &str = "feature"; fn raise() { Failure::Violation(0, RULE_TEXT); }"#,
    ] {
        assert_ast_refusal(&ast_scan(source), "conditional rule binding");
    }
    assert_ast_rules(
        ast_scan(
            r#"#[cfg(not(any()))] const RULE_TEXT: &str = "live"; fn raise() { Failure::Violation(0, RULE_TEXT); }"#,
        ),
        &["live"],
    );
    let report = ast_scan(
        r#"fn run(mut rule: &str) { rule = "updated"; Violation { rule }; } fn dispatch() { run("previous"); }"#,
    );
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("rule binding can be changed"));
    let shadowed = |outer: &str| {
        ast_scan(&format!(
            r#"
        fn run() {{
            #[cfg(option)] let rule = "conditional";
            let {outer} = match selected() {{ _ => "never written" }};
            {{ let mut rule = "shadow"; rule = "other assignment"; }}
            Violation {{ rule }};
        }}
    "#
        ))
    };
    let report = shadowed("mut rule");
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:6:25: rule binding can be changed"]
    );
    assert_ast_rules(shadowed("rule"), &["never written"]);
    let rest = |pattern: &str, tuple: &str| {
        ast_scan(&format!(
            "fn run() {{ let {pattern} = {tuple}; Violation {{ rule }}; }}"
        ))
    };
    for (pattern, tuple) in [
        (
            "(rule, ..)",
            r#"(#[cfg(debug_assertions)] "debug rule", "release rule", 0)"#,
        ),
        (
            "(_, rule, ..)",
            r#"(#[cfg(feature = "x")] 0, "first", "second")"#,
        ),
    ] {
        assert_one_failure(&rest(pattern, tuple), "conditional rule slot");
    }
    for (tuple, rule) in [
        (r#"("fixed", #[cfg(debug_assertions)] 1, 0)"#, "fixed"),
        (r#"(#[cfg(any())] "dropped", "live", 0)"#, "live"),
    ] {
        assert_ast_rules(rest("(rule, ..)", tuple), &[rule]);
    }
}

#[test]
fn renamed_helper_imports_preserve_the_source_path() {
    let helper = "fn emit(rule: &str) { Violation { rule }; }";
    for import in [
        r#"use self::emit as send; fn run() { send("same module"); }"#,
        r#"use self::{emit as send}; fn run() { send("grouped"); }"#,
        r#"mod child { use super::{emit as send}; fn run() { send("child"); } }"#,
    ] {
        let report = ast_scan(&format!("{helper}\n{import}"));
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].ends_with("emit used other than as a call"));
    }
    let unrelated = format!(
        r#"{helper}
        mod other {{ pub fn emit(_: &str) {{}} }}
        use other::{{emit as send}};
        fn run() {{ emit("direct"); send("unrelated"); }}
    "#
    );
    assert_ast_rules(ast_scan(&unrelated), &["direct"]);
    let local = ast_scan(
        r#"
        fn run() {
            fn emit(rule: &str) { Violation { rule }; }
            use emit as send;
            send("local alias");
        }
    "#,
    );
    assert_ast_refusal(&local, "emit used other than as a call");
}

#[test]
fn a_block_function_alias_cannot_credit_a_module_namesake() {
    for import in ["ordinary as alias", "{ordinary as alias}"] {
        let source = format!(
            r#"fn alias(rule: &str) {{ Failure::Violation(0, rule); }}
               fn run() {{
                   alias("not a rule");
                   use {import};
                   fn ordinary(_: &str) {{}}
               }}
               fn outside() {{ alias("module argument"); }}"#,
        );
        let report = ast_scan(&source);
        assert_eq!(report.rules, ["module argument".to_owned()].into());
        assert_eq!(
            report.failures,
            ["fixture.rs:3:20: an import can rebind alias"]
        );
    }
}

#[test]
fn block_function_identity_rejects_namesake_credit() {
    let source = r#"
        fn run() {
            first("selected argument");
            second("non-rule argument");
            fn first(rule: &str) { Failure::Violation(0, rule); }
            fn second(_: &str) {}
        }
    "#;
    assert_ast_rules(ast_scan(source), &["selected argument"]);
}

#[test]
fn conditional_block_functions_refuse_unproved_callers() {
    let producing = "#[cfg(option)] fn send(rule: &str) { Failure::Violation(0, rule); }";
    let ordinary = "#[cfg(not(option))] fn send(_: &str) {}";
    for (first, second) in [(ordinary, producing), (producing, ordinary)] {
        let source = format!(
            r#"fn run() {{
                #[cfg(not(option))] fn caller() {{ send("not a rule"); }}
                {first}
                {second}
                #[cfg(not(option))] caller();
            }}"#,
        );
        assert_ast_refusals(
            &ast_scan(&source),
            &[
                "fixture.rs:2:51: send may name a conditional item",
                "fixture.rs:5:37: caller may name a conditional item",
            ],
        );
    }
    for (gate, expected) in [("option", None), ("any()", Some("module argument"))] {
        let source = format!(
            r#"fn send(rule: &str) {{ Failure::Violation(0, rule); }}
               fn run() {{ #[cfg({gate})] fn send(_: &str) {{}} send("module argument"); }}"#,
        );
        let report = ast_scan(&source);
        if let Some(rule) = expected {
            assert_ast_rules(report, &[rule]);
        } else {
            assert_ast_refusal(&report, "send may name a conditional item");
        }
    }
    let constant = r#"fn run() {
        #[cfg(option)] const RULE_TEXT: &str = "one";
        #[cfg(not(option))] const RULE_TEXT: &str = "two";
        Failure::Violation(0, RULE_TEXT);
    }"#;
    assert_ast_refusal(&ast_scan(constant), "conditional rule binding");
}

#[test]
fn helpers_in_local_impls_are_reported_when_their_calls_are_unresolved() {
    let report = ast_scan(
        r#"
        fn run() {
            struct Local;
            impl Local { fn send(&self, rule: &str) { Violation { rule }; } }
            Local.send("local receiver");
        }
    "#,
    );
    assert_ast_refusal(&report, "local impl helper calls are unresolved");
}

#[test]
fn unresolved_values_and_calls_cannot_credit_rules() {
    for (source, expected) in [
        (
            r#"fn run() { let mut rule = "old"; loop { Violation { rule }; rule = "new"; } }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; update(&mut rule); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; let ref mut alias = rule; *alias = "new"; Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; rule.clone_from(&"new"); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"struct W(&'static str); fn run() { let mut rule = "old"; W(rule) = W("new"); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; let slot = &raw mut rule; unsafe { *slot = "new" }; Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"macro_rules! set { ($place:ident) => { $place = "new" }; }
               fn run() { let mut rule = "old"; set!(rule); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; macro_rules! set { () => { rule = "new" }; } set!(); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let (i, mut rule): (usize, &str) = (0, "old"); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run(mut rule: &str) { rule.clone_from(&"new"); Violation { rule }; } fn dispatch() { run("old"); }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let send = |mut rule: &str| { rule.clone_from(&"new"); Violation { rule }; }; send("old"); }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { match pick() { Some(mut rule) => { Violation { rule }; } None => {} } }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut send = |rule| Violation { rule }; send = replace(); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; update(&mut send); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; let slot = &raw mut send; send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; let ref mut slot = send; send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; W(send) = W(other); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; send.clone_from(&other); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; if let ref mut slot = send {} send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; match send { ref mut slot => {} } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; match send { _ if skip() => {} ref mut slot => {} } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; let (ref mut slot | ref mut slot) = send; send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; (send, _) = (other, 0); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; [send] = [other]; send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; Holder { slot: send } = holder(); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let ref mut send: fn(&str) = |rule| Violation { rule }; *send = other; send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"macro_rules! set { ($place:ident) => { $place = replace() }; }
               fn run() { let mut send = |rule| Violation { rule }; set!(send); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"macro_rules! rebind { ($p:ident) => { let $p = "new"; }; }
               fn run() { let rule = "old"; rebind!(rule); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut send = |rule| Violation { rule }; macro_rules! swap { () => { send = replace() }; } swap!(); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"macro_rules! rebind { ($p:ident) => { let $p = |_: &str| {}; }; }
               fn run() { fn send(rule: &str) { Violation { rule }; } rebind!(send); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"macro_rules! rebind { ($p:ident) => { let $p = |_: &str| {}; }; }
               fn run() { let send = |rule| Violation { rule }; rebind!(send); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; { wrap! { const send: u8 = 0; } send = other; } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let send = |rule| Violation { rule }; send("kept"); { wrap! { const send: u8 = 0; } send(unknown()); } }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { fn send(rule: &str) { Violation { rule }; } send("kept"); { wrap! { const send: u8 = 0; } send(unknown()); } }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let send = |rule| Violation { rule }; send("kept"); { macro_rules! hide { () => { const send: u8 = 0; }; } send(unknown()); } }"#,
            "send can be reassigned",
        ),
        (
            r#"macro_rules! set { ($place:ident) => { $place = replace() }; }
               fn run() { let mut send = |rule| Violation { rule }; let _ = set!(send); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send = |rule| Violation { rule }; let _ = swap! { use send as other; }; send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send = |rule| Violation { rule }; consume(set!(send)); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let mut send: fn(&str) = |rule| Violation { rule }; let slot = &raw mut place!(fn send() {}); unsafe { *slot = replacement; } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { let ref mut send: fn(&str) = |rule| Violation { rule }; (*send).clone_from(&other); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"mod names { pub type Alias = u32; }
               fn run() { let mut send: fn(&str) = |rule| Violation { rule }; { use crate::names::Alias as send; let _ = swap!(fn send() {}); } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run() { #[cfg(unix)] let rule = "unix"; #[cfg(not(unix))] let rule = "other"; Violation { rule }; }"#,
            "conditional rule binding",
        ),
        (
            r#"fn run() { wrap! { const rule: &str = "hidden"; } #[cfg(unix)] let rule = "old"; Violation { rule }; }"#,
            "conditional rule binding",
        ),
        (
            r#"fn run() { let rule = "old"; { #[cfg(unix)] let rule = "new"; Violation { rule }; } }"#,
            "conditional rule binding",
        ),
        (
            r#"fn run() { let mut send: fn(&'static str) = |rule| Violation { rule }; { #[cfg(not(unix))] const send: () = (); send("actual"); send = |_| {}; } send("stale"); }"#,
            "send can be reassigned",
        ),
        (
            r#"macro_rules! set { ($place:ident) => { $place = replace() }; }
               mod provider { pub type send = u32; }
               fn run() { let mut send = |rule| Violation { rule }; { use crate::provider::send; let _ = set!(send); } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"mod provider { pub type send = u32; }
               fn run() { let mut send: fn(&str) = |rule| Violation { rule }; { use crate::provider::send; send.clone_from(&other); } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"mod provider { pub type send = u32; }
               fn run() { let mut send = |rule| Violation { rule }; { use crate::provider::send; send = replace(); } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"mod provider { pub type send = u32; }
               fn run() { let mut send: fn(&str) = |rule| Violation { rule }; { use crate::provider::send; update(&mut send); } send("old"); }"#,
            "send can be reassigned",
        ),
        (
            r#"fn run(found: Option<&str>) { let rule = "old"; match found { _ if let Some(rule) = found => { Violation { rule }; } _ => {} } }"#,
            "unresolved rule rule in run",
        ),
        (
            "fn show() { Failure::Violation(0, list()[i]); }",
            "unsupported rule expression",
        ),
        (
            "fn show(rule: &str) { let rule = lookup(); Failure::Violation(0, rule); }",
            "unsupported rule expression",
        ),
        (
            "fn show() { Violation { rule: if yes { \"one\" } }; }",
            "if rule expression has no else",
        ),
        (
            "fn other() { let rule = \"decoy\"; } fn show() { Failure::Violation(0, rule); }",
            "unresolved rule rule in show",
        ),
        (
            "fn show() { Failure::Violation(0, RULE_NOT_DECLARED); }",
            "no string constant RULE_NOT_DECLARED",
        ),
        (
            "const R: &str = \"decoy\"; fn show() { Failure::Violation(0, R); }",
            "unresolved rule R in show",
        ),
        (
            "fn show() { Failure::Violation(0, r\"raw rule\"); }",
            "unsupported rule expression",
        ),
        (
            "impl Checker { fn send(&self, rule: &str) { Violation { rule }; } fn run(&self) { Self::send(self, \"method rule\"); } }",
            "send used as a qualified method call",
        ),
        (
            r#"fn send(rule: &str) { Violation { rule }; } use self::send as alias;"#,
            "send used other than as a call",
        ),
        (
            r#"fn send(rule: &str) { Violation { rule }; } use self::{inner::Marker, send as alias};"#,
            "send used other than as a call",
        ),
        (
            r#"fn outer() { let rule = "captured"; fn inner() { Failure::Violation(0, rule); } }"#,
            "unresolved rule rule in inner",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with(expected),
            "{source}: {report:?}"
        );
    }
    for op in ["+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "<<=", ">>="] {
        let report = ast_scan(&format!(
            "fn run() {{ let mut send: fn(&str) = |rule| Violation {{ rule }}; send {op} other; send(\"old\"); }}"
        ));
        assert!(report.rules.is_empty(), "{op}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{op}: {report:?}");
        assert!(
            report.failures[0].ends_with("send can be reassigned"),
            "{op}: {report:?}"
        );
    }
    for source in [
        r#"fn run() { let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let mut rule = "shadowed"; let rule = "kept"; Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; { let mut rule = "inner"; rule = "other"; } Violation { rule }; }"#,
        r#"fn run() { let mut send = |rule| Violation { rule }; send("kept"); }"#,
        r#"fn run() { let send = |rule| Violation { rule }; let slot = &raw mut SLOT; let ref mut held = SLOT; W(SLOT) = W(next()); SLOT.clone_from(&next()); SLOT += next(); send("kept"); }"#,
        r#"fn run() { let rule = "kept"; let p = &raw const rule; let ref view = rule; if let ref r = rule {} match rule { ref r => {} } Violation { rule }; }"#,
        r#"fn run() { show!(rule); let rule = "kept"; let other = 0; show!(other); Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; let text = format!("{}", rule); Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; #[cfg(unix)] let other = "else"; Violation { rule }; }"#,
        r#"fn run(found: Option<&str>) { let rule = "kept"; match found { _ if let Some(rule) = found => {} _ => { Violation { rule }; } } Violation { rule }; }"#,
        r#"macro_rules! rebind { ($p:ident) => { let $p = "new"; }; }
           fn run() { let rule = "kept"; #[cfg(any())] rebind!(rule); Violation { rule }; }"#,
    ] {
        assert_ast_rules(ast_scan(source), &["kept"]);
    }
    let report = ast_scan(
        r#"mod provider { pub type send = u32; }
           fn run() { let send = |rule| Violation { rule }; { use crate::provider::send; let _ = show!(send); } send("old"); }"#,
    );
    assert_eq!(report.rules, [String::from("old")].into(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:2:98: opaque show can call helper send"]
    );
    let report = ast_scan(
        r#"fn run(found: Option<&str>) { let rule = "old"; Violation { rule: match found { _ if let Some(rule) = found => rule, _ => "other" } }; }"#,
    );
    assert_eq!(report.rules, [String::from("other")].into(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].ends_with("unresolved rule rule in run"),
        "{report:?}"
    );
    let report = ast_scan(
        r#"macro_rules! bind_mut { ($p:ident) => { mut $p }; }
           fn run() { let rule = "old"; let bind_mut!(rule) = "new"; Violation { rule }; }"#,
    );
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:2:82: a macro pattern can bind the rule"]
    );
    for (source, place) in [
        (
            r#"fn run(found: Option<&str>) { let rule = "old"; match found { Some(bind_mut!(rule)) => { Violation { rule }; } None => {} } }"#,
            "2:102",
        ),
        (
            r#"fn run(found: Option<&str>) { let rule = "old"; if let Some(bind_mut!(rule)) = found { Violation { rule }; } }"#,
            "2:100",
        ),
        (
            r#"fn run() { let rule = "old"; for bind_mut!(rule) in list() { Violation { rule }; } }"#,
            "2:74",
        ),
        (
            r#"fn run(bind_mut!(rule): &str) { Violation { rule }; } fn dispatch() { run("old"); }"#,
            "2:45",
        ),
        (
            r#"fn run() { let rule = "old"; let send = |bind_mut!(rule): &str| Violation { rule }; send("new"); }"#,
            "2:77",
        ),
    ] {
        let report = ast_scan(&format!(
            "macro_rules! bind_mut {{ ($p:ident) => {{ mut $p }}; }}\n{source}"
        ));
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(
            report.failures,
            [format!(
                "fixture.rs:{place}: a macro pattern can bind the rule"
            )],
            "{source}"
        );
    }
    let report = ast_scan(
        r#"fn run() { let rule = "old"; let box mut rule = Box::new("new"); Violation { rule }; }"#,
    );
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        [
            "fixture.rs:1:34: unparsed pattern can bind a rule name",
            "fixture.rs:1:78: rule binding can be changed"
        ]
    );
    let report = ast_scan(
        r#"fn run() { let send = |rule| Violation { rule }; send.clone(); send("kept"); }"#,
    );
    assert_eq!(report.rules, [String::from("kept")].into(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].ends_with("send used other than as a call"),
        "{report:?}"
    );
    let report = ast_scan(
        "fn run() { let rule = match choice() { 1 => return_rule(), _ => \"real\" }; Failure::Violation(0, rule); }",
    );
    assert_eq!(report.rules.into_iter().collect::<Vec<_>>(), ["real"]);
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("unsupported rule expression"));
}

#[test]
fn forwarded_rules_resolve_each_returned_value() {
    let forwarding = |body: &str| {
        let source = format!(
            "impl Cluster {{
            fn binding_rule(&self) -> Option<&str> {{ {body} }}
            fn check(&self) {{
                let rule = match self.binding_rule() {{ Some(rule) => rule, None => return }};
                Failure::Violation(0, rule);
            }}
        }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    let scanned = forwarding(
        r##"    let note = r#"Some("decoy")"#;
        if a { return Some("x"); }
        if c { return r#Some("raw wrapper"); }
        (b > 0).then_some("y")"##,
    );
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(
        scanned.rules,
        ["x", "raw wrapper", "y"].map(String::from).into()
    );
    let scanned = forwarding("if a { return Some(\"x\"); } Some(pick())");
    let failed =
        |scanned: &syntax::Report, end: &str| scanned.failures.iter().any(|f| f.ends_with(end));
    assert!(
        failed(&scanned, "unsupported rule expression"),
        "{:?}",
        scanned.failures
    );
    for body in [
        "None",
        r#"let _ = Some("discarded"); None"#,
        r#"let _ = true.then_some("discarded"); None"#,
        r#"let nested = || { return Some("nested return"); }; nested(); None"#,
        r#"let nested = async { return Some("async return"); }; consume(nested); None"#,
    ] {
        let scanned = forwarding(body);
        assert!(scanned.rules.is_empty(), "{body}: {scanned:?}");
        assert_eq!(scanned.failures.len(), 1, "{body}: {scanned:?}");
        assert!(
            failed(&scanned, "the forwarded function returns no rule"),
            "{body}: {scanned:?}"
        );
    }
    let scoped = forwarding(
        r#"
        Some("discarded");
        match mode {
            0 => { let tail = "local return value"; Some(#[cfg(false)] "disabled", tail) },
            _ => (mode > ready).then_some(#[cfg(false)] "disabled", "method return"),
        }
    "#,
    );
    assert_ast_rules(scoped, &["local return value", "method return"]);
    let unresolved = forwarding(r#"if active { Some("supported return") } else { pickup() }"#);
    assert_eq!(
        unresolved.rules,
        BTreeSet::from(["supported return".into()])
    );
    assert_eq!(unresolved.failures.len(), 1);
    assert!(failed(&unresolved, "unsupported forwarded return"));
    let conditional = forwarding(r#"Some(#[cfg(option)] "possibly absent")"#);
    assert!(conditional.rules.is_empty());
    assert_eq!(conditional.failures.len(), 1);
    assert!(failed(&conditional, "conditional returned rule operand"));
    let source = "fn binding_rule() -> Option<&'static str> { Some(\"decoy\") }\npub fn check() {\nmacro_rules! choose { () => { use self::provider::rule; }; }\nchoose!();\nlet _ = Violation { rule };\n}";
    let scanned = ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    assert!(scanned.rules.is_empty(), "{scanned:?}");
    assert_eq!(
        scanned.failures,
        ["net/world_tests/cluster.rs:5:21: a macro's input declares the rule constant"]
    );
}

#[test]
fn a_cfg_on_the_last_statement_of_a_forwarded_block_fails_the_scan() {
    let cluster = |body: &str| {
        format!(
            "impl Cluster {{
                fn binding_rule(&self, early: bool, ready: bool, mode: u8) -> Option<&'static str> {{
                    {body}
                }}
                fn count(&self, ready: bool) -> u8 {{ if ready {{ 1 }} else {{ 2 }} #[cfg(any())] 3 }}
                fn check(&self) {{
                    if let Some(rule) = self.binding_rule() {{ Failure::Violation(0, rule); }}
                }}
            }}"
        )
    };
    let scan =
        |body: &str| ast_fixture(&[("net/world_tests/cluster.rs", &cluster(body))], false).scan();
    let live = r#"if early { return Some("early"); } if ready { Some("live") } else { None }"#;
    for (tail, absent) in [
        (r#"#[cfg(any())] Some("disabled")"#, "disabled"),
        (r#"#[cfg(feature = "x")] Some("maybe")"#, "maybe"),
        ("#[cfg(any())] let _unused = 0;", "live"),
        ("#[cfg(option)] fn unused() {}", "live"),
        ("#[cfg_attr(option, cfg(any()))] None", "live"),
    ] {
        for body in [
            format!("{live} {tail}"),
            format!(r#"if early {{ return Some("early"); }} {{ {live} {tail} }}"#),
            format!("if mode == 0 {{ {live} {tail} }} else {{ None }}"),
            format!("match mode {{ 0 => {{ {live} {tail} }} _ => None }}"),
        ] {
            let report = scan(&body);
            assert!(!report.rules.contains(absent), "{body}: {report:?}");
            assert_eq!(
                report.rules,
                BTreeSet::from(["early".to_owned()]),
                "{body}: {report:?}"
            );
            assert!(
                matches!(&report.failures[..], [failure] if failure.ends_with("a cfg can remove a forwarded tail")),
                "{body}: {report:?}"
            );
        }
    }
    for (body, rules) in [
        (
            format!(r#"{live} #[cfg(all())] Some("enabled")"#),
            &["early", "enabled"][..],
        ),
        (
            format!("#[cfg(any())] let _unused = 0; {live}"),
            &["early", "live"],
        ),
        (
            format!("#[cfg(option)] let _unused = 0; {live}"),
            &["early", "live"],
        ),
        (
            format!("let _count = {{ if ready {{ 1 }} else {{ 2 }} #[cfg(any())] 3 }}; {live}"),
            &["early", "live"],
        ),
    ] {
        assert_ast_rules(scan(&body), rules);
    }
}

#[test]
fn a_generic_parameter_named_for_the_option_fails_a_forwarded_return() {
    let cluster = |generics: &str, owner: &str, tail: &str| {
        format!(
            "impl{owner} {{
                fn binding_rule{generics}(&self, a: bool) -> ::core::option::Option<&'static str> {{
                    if a {{ return Some(\"x\"); }}
                    {tail}
                }}
                fn check(&self) {{
                    if let Some(rule) = self.binding_rule() {{ Failure::Violation(0, rule); }}
                }}
            }}"
        )
    };
    let scan = |source: &str| ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    for source in [
        cluster("<Option: Empty>", " Cluster", "Option::None"),
        cluster("", "<Option: Empty> Cluster<Option>", "Option::None"),
        cluster("<const None: u8>", " Cluster", "None"),
    ] {
        let report = scan(&source);
        assert!(
            matches!(&report.failures[..], [failure] if failure.ends_with("unsupported forwarded return")),
            "{source}: {report:?}"
        );
    }
    assert_ast_rules(
        scan(&cluster("<T: Empty>", " Cluster", "Option::None")),
        &["x"],
    );
}

#[test]
fn forwarded_returns_refuse_wrappers_the_corpus_can_redefine() {
    let cluster = |items: &str, body: &str| {
        format!(
            "{items}
            impl Cluster {{
                fn binding_rule(&self) -> Option<&'static str> {{ {body} }}
                fn check(&self) {{
                    if let Option::Some(rule) = self.binding_rule() {{ Failure::Violation(0, rule); }}
                }}
            }}"
        )
    };
    let failed =
        |scanned: &syntax::Report, end: &str| scanned.failures.iter().any(|f| f.ends_with(end));
    let quiet = "fn quiet(_: &str) -> Option<&'static str> { None }";
    let picker = r#"pub(super) struct Picker;
        impl Picker {
            pub(super) fn any(self, _: impl Fn(u8) -> bool) -> Self { self }
            pub(super) fn then_some(self, _: &str) -> Option<&'static str> {
                Option::Some("the text the wrapper returns")
            }
        }"#;
    let unsupported = "unsupported forwarded return";
    let scanned_method = "a scanned then_some can stand for the library's";
    for (items, body, refusals) in [
        (
            "",
            r#"fn Some(_: &str) -> Option<&'static str> { None } Some("decoy")"#,
            &[unsupported][..],
        ),
        (
            "fn Some(_: &str) -> Option<&'static str> { None }",
            r#"Some("decoy")"#,
            &[unsupported],
        ),
        (quiet, r#"use quiet as Some; Some("decoy")"#, &[unsupported]),
        (
            quiet,
            r#"const Some: fn(&str) -> Option<&'static str> = quiet; Some("decoy")"#,
            &[unsupported],
        ),
        (
            "struct Decoy; impl Decoy { fn Some(_: &str) -> Option<&'static str> { None } }",
            r#"Decoy::Some("decoy")"#,
            &[unsupported],
        ),
        ("", r#"decoys::Some("decoy")"#, &[unsupported]),
        (picker, r#"Picker.then_some("decoy")"#, &[unsupported]),
        (
            picker,
            r#"Picker.any(|_| true).then_some("decoy")"#,
            &[scanned_method],
        ),
        (
            "",
            r#"wrap! { fn Some(_: &str) -> Option<&'static str> { None } } Some("decoy")"#,
            &[unsupported, "a macro can return a forwarded rule"],
        ),
        (
            "wrap! { impl Picker { fn then_some(self, _: &str) -> Option<&'static str> { None } } }",
            r#"Picker.any(|_| true).then_some("decoy")"#,
            &[scanned_method],
        ),
        ("", r#"pick().then_some("decoy")"#, &[unsupported]),
        ("", r#"(!pick()).then_some("decoy")"#, &[unsupported]),
    ] {
        let scanned = ast_fixture(
            &[("net/world_tests/cluster.rs", &cluster(items, body))],
            false,
        )
        .scan();
        assert_eq!(
            scanned.failures.len(),
            refusals.len(),
            "{body}: {scanned:?}"
        );
        for refusal in refusals {
            assert!(failed(&scanned, refusal), "{body}: {scanned:?}");
        }
        if refusals.contains(&unsupported) {
            assert!(scanned.rules.is_empty(), "{body}: {scanned:?}");
        }
    }
    let remote = cluster(
        "",
        r#"super::picker::Picker.any(|_| true).then_some("decoy")"#,
    );
    let scanned = ast_fixture(
        &[
            ("net/world_tests/cluster.rs", &remote),
            ("net/world_tests/picker.rs", picker),
        ],
        false,
    )
    .scan();
    assert_eq!(
        scanned.failures,
        [format!(
            "net/world_tests/cluster.rs:3:102: {scanned_method}"
        )]
    );
}

/// A forwarded `then_some` credits its operand on each boolean receiver
/// form: a literal, a comparison, a lazy boolean operation, a negation of
/// one of those, and the `any` call the cluster checker's receiver ends in.
#[test]
fn forwarded_then_some_reads_boolean_receivers() {
    let source = r#"
        impl Cluster {
            fn binding_rule(&self, mode: u8) -> Option<&'static str> {
                match mode {
                    0 => true.then_some("literal receiver"),
                    1 => (mode != self.mode).then_some("comparison receiver"),
                    2 => (self.ready() || mode > 7).then_some("lazy receiver"),
                    3 => (!(mode < self.mode)).then_some("negated receiver"),
                    4 => ((mode >= 9)).then_some("nested receiver"),
                    _ => self
                        .uploads
                        .range((Excluded(mode), Unbounded))
                        .any(|(_, newer)| newer.published && newer.owner == mode)
                        .then_some("any receiver"),
                }
            }
            fn check(&self) {
                if let Option::Some(rule) = self.binding_rule(0) { Failure::Violation(0, rule); }
            }
        }
    "#;
    assert_ast_rules(
        ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan(),
        &[
            "literal receiver",
            "comparison receiver",
            "lazy receiver",
            "negated receiver",
            "nested receiver",
            "any receiver",
        ],
    );
}

#[test]
fn a_disabled_declaration_of_some_fails_a_forwarded_return_through_it() {
    let source = r#"
        #[cfg(any())] fn Some(_: &str) -> Option<&'static str> { None }
        enum Choices { #[cfg(any())] Some }
        impl Choices {
            #[cfg(any())] fn then_some(&self, _: &str) -> Option<&'static str> { None }
        }
        impl Cluster {
            fn binding_rule(&self) -> Option<&'static str> {
                #[cfg(any())] wrap! { fn Some(_: &str) {} }
                if active { Some("prelude rule") } else { true.then_some("boolean rule") }
            }
            fn check(&self) {
                if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }
            }
        }
    "#;
    let report = ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    assert_eq!(report.rules, ["boolean rule".to_owned()].into());
    assert_eq!(
        report.failures,
        ["net/world_tests/cluster.rs:10:29: unsupported forwarded return"]
    );
}

/// A cataloged rule resolves from its full hash, a short and a long rule
/// alike, and a longer rule that shares a cataloged rule's first 41 bytes
/// resolves to nothing: no prefix selects a text. The failure view's tests
/// judge length, prefix, variant and obligation against the resolved text.
#[test]
fn rules_resolve_by_their_full_hash_alone() {
    let hash = |rule: &str| Sha256::digest(rule.as_bytes()).to_vec();
    let long = "unrelated work stalled or read bytes outside the visible versions";
    for rule in ["an unexpected binding", long] {
        assert_eq!(resolve(&hash(rule)), Some(rule));
    }
    assert_eq!(resolve(&hash(&format!("{long} and more"))), None);
    assert_eq!(resolve(&hash(&long[..41])), None);
}

/// A block function binds its name in its block, and a call through that
/// binding credits the rule: `caller` reaches `block_only`, the one
/// function of that name in the file.
#[test]
fn a_block_function_with_an_unshared_name_credits_its_callers() {
    let text = r#"
        fn dispatch() {
            {
                fn block_only(rule: &str) { Failure::Violation(0, rule); }
                fn caller() { block_only("block only"); }
            }
        }
    "#;
    assert_ast_rules(ast_scan(text), &["block only"]);
}

/// Inside a nested function, an enclosing block's constant shadows a
/// module constant of the same name.
#[test]
fn a_nested_function_reads_a_constant_of_its_enclosing_block() {
    let text = r#"
        const RULE_TEXT: &str = "decoy";
        fn dispatch() {
            const RULE_TEXT: &str = "actual";
            fn forward(rule: &str) { Failure::Violation(0, rule); }
            fn caller() { forward(RULE_TEXT); }
        }
    "#;
    assert_ast_rules(ast_scan(text), &["actual"]);
}

#[test]
fn a_renamed_import_of_another_path_leaves_a_same_named_helper_its_calls() {
    let text = r#"
        use unrelated::{send as other, Marker};
        fn send(rule: &str) { Failure::Violation(0, rule); }
        fn run() { send("actual"); }
    "#;
    assert_ast_rules(ast_scan(text), &["actual"]);
}

/// Calls to a function of an `impl` that a block or a closure body
/// declares stay unresolved, so the rule such a function takes as a
/// parameter is unknown and the scan fails at its sink.
#[test]
fn a_parameter_rule_of_a_local_impl_function_fails_the_scan() {
    for source in [
        r#"static CHECK: LazyLock<()> = LazyLock::new(|| {
            struct Checker;
            impl Checker { fn send(&self, rule: &str) { let _ = Violation { rule }; } }
            Checker.send("actual");
        });"#,
        r#"fn run() {
            struct Local;
            impl Local { fn send(rule: &str) { Violation { rule }; } }
            Local::send("actual");
        }"#,
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("local impl helper calls are unresolved"),
            "{report:?}"
        );
    }
}

#[test]
fn a_renamed_import_of_a_block_function_fails_the_scan() {
    for body in [
        "use {std::fmt::Debug, send as alias}; alias(\"actual\");",
        "use send as alias; alias(\"actual\");",
        "let send = 0; use {std::fmt::Debug, send as alias}; alias(\"actual\");",
        "{ let send = 0; use {std::fmt::Debug, send as alias}; alias(\"actual\"); }",
        "{ use crate::types::Kind as send; use {send as alias}; alias(\"actual\"); }",
    ] {
        let report = ast_scan(&format!(
            r#"fn outer() {{ fn send(rule: &str) {{ Violation {{ rule }}; }} {body} }}"#
        ));
        assert!(report.rules.is_empty(), "{body}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{body}: {report:?}");
        assert!(
            report.failures[0].ends_with("send used other than as a call"),
            "{body}: {report:?}"
        );
    }
    for source in [
        r#"fn outer() { fn send(rule: &str) { Violation { rule }; } use unrelated::send as other; send("actual"); }"#,
        r#"fn outer() { let send = |rule: &str| Violation { rule }; use send as other; send("actual"); }"#,
    ] {
        assert_ast_rules(ast_scan(source), &["actual"]);
    }
}

#[test]
fn a_block_function_of_a_macro_input_fails_the_scan_at_its_parameter_rule() {
    for source in [
        r#"fn outer() { wrap! { fn send(rule: &str) { Violation { rule }; } } send("actual"); }"#,
        r#"wrap! { fn outer() { fn send(rule: &str) { Violation { rule }; } send("actual"); } }"#,
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("opaque block helper binding"),
            "{source}: {report:?}"
        );
    }
    for (source, rule) in [
        (
            r#"wrap! { fn send(rule: &str) { Violation { rule }; } } fn outer() { send("module"); }"#,
            "module",
        ),
        (
            r#"fn outer() { fn send(rule: &str) { Violation { rule }; } wrap! { fn other() {} } send("beside"); }"#,
            "beside",
        ),
        (
            r#"fn outer() { wrap! { fn raise() { Violation { rule: "literal" }; } } }"#,
            "literal",
        ),
    ] {
        assert_ast_rules(ast_scan(source), &[rule]);
    }
}

#[test]
fn a_constant_of_the_group_in_another_file_keeps_an_opaque_header_blocking() {
    let report = ast_fixture(
        &[
            ("a.rs", "fn raise() { Failure::Violation(0, RULE_TEXT); }"),
            ("a/mod.rs", "const RULE_TEXT: &str = \"decoy\";"),
            ("z.rs", "wrap! { const RULE_TEXT: &str = \"hidden\"; }"),
        ],
        false,
    )
    .scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["z.rs:1:15: opaque wrap can declare rule constant RULE_TEXT"]
    );
}

#[test]
fn a_history_writes_the_text_of_a_catalog_constant_an_expression_names() {
    let catalog = corpus()
        .catalog_constants("net/world_tests/narrate/rules.rs")
        .unwrap();
    assert!(
        catalog
            .iter()
            .any(|(name, text)| name == "COMPLETE_MISREAD" && text == super::COMPLETE_MISREAD),
        "{catalog:?}"
    );
    let constants = [("SAVED".into(), "actual rule".into())];
    let history = "net/world_tests/histories/check.rs";
    let raising = "fn judge(first: &FirstFailure) { first.record(Failure::Violation(0, SAVED)); }";
    for (path, source, writes) in [
        (history, raising, true),
        (history, "const MISREAD: &str = SAVED;", true),
        ("net/world_tests/check.rs", raising, false),
        (
            history,
            "fn judge() -> u64 { let count = SAVED_COUNT; mark(\"SAVED\") }",
            false,
        ),
        (
            history,
            "//! The control fails through SAVED.\nfn judge() {}",
            false,
        ),
    ] {
        let corpus = ast_fixture(&[(path, source)], false);
        assert_eq!(
            corpus.writes(
                |path| path.starts_with("net/world_tests/histories"),
                "actual rule",
                &constants
            ),
            writes,
            "{path}: {source}"
        );
    }
}

#[test]
fn a_method_in_a_macro_of_a_trait_impl_is_a_visible_helper() {
    for source in [
        "impl Trait for Type { wrap! { fn send(&self, rule: &str) { Violation { rule }; } } fn run(&self) { self.send(\"caller\"); } }",
        "trait T { wrap! { fn send(&self, rule: &str) { Violation { rule }; } } fn run(&self) { self.send(\"caller\"); } }",
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert!(report.helpers.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("send is a visible helper"),
            "{source}: {report:?}"
        );
    }
    let source = "impl Trait for Type { const C: u8 = { wrap! { fn send(rule: &str) { Violation { rule }; } } 0 }; }";
    let report = ast_scan(source);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].ends_with("opaque block helper binding"),
        "{report:?}"
    );
    let inherent = "impl Type { wrap! { fn send(&self, rule: &str) { Violation { rule }; } } fn run(&self) { self.send(\"inherent\"); } }";
    assert_failure_contains(&ast_scan(inherent), "opaque wrap can hide a rule sink");
    for (source, rule) in [
        (
            "impl Trait for Type { fn run(&self) { mod inner { fn send(rule: &str) { Violation { rule }; } fn call() { send(\"inner\"); } } } }",
            "inner",
        ),
        (
            "impl Trait for Type { wrap! { mod inner { fn send(rule: &str) { Violation { rule }; } fn call() { send(\"module\"); } } } }",
            "module",
        ),
    ] {
        assert_ast_rules(ast_scan(source), &[rule]);
    }
}

#[test]
fn a_static_of_an_extern_block_blocks_remote_constant_credit() {
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let sink = "Failure::Violation(0, RULE_TEXT);";
    for (local, ending) in [
        (
            format!(
                "unsafe extern \"Rust\" {{ static RULE_TEXT: &'static str; }}\nfn run() {{ {sink} }}"
            ),
            "unsupported initializer for RULE_TEXT",
        ),
        (
            format!(
                "extern \"C\" {{ static mut RULE_TEXT: &'static str; }}\nfn run() {{ {sink} }}"
            ),
            "unsupported initializer for RULE_TEXT",
        ),
        (
            format!(
                "fn run() {{ {sink} unsafe extern \"C\" {{ static RULE_TEXT: &'static str; }} }}"
            ),
            "unsupported named rule source",
        ),
    ] {
        let report = ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan();
        assert!(report.rules.is_empty(), "{local}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{local}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{local}: {report:?}");
    }
    for local in [
        format!(
            "#[cfg(false)] unsafe extern \"C\" {{ static RULE_TEXT: &'static str; }}\nfn run() {{ {sink} }}"
        ),
        format!(
            "unsafe extern \"C\" {{ #[cfg(false)] static RULE_TEXT: &'static str; }}\nfn run() {{ {sink} }}"
        ),
        format!(
            "fn run() {{ {sink} #[cfg(false)] unsafe extern \"C\" {{ static RULE_TEXT: &'static str; }} }}"
        ),
        format!(
            "fn run() {{ {sink} }}\nfn other() {{ unsafe extern \"C\" {{ static RULE_TEXT: &'static str; }} }}"
        ),
    ] {
        assert_ast_rules(
            ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan(),
            &["remote"],
        );
    }
}

#[test]
fn a_static_or_rule_alias_in_macro_input_blocks_remote_constant_credit() {
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let declarations = [
        "static RULE_TEXT: &str = \"local\";",
        "#[cfg(any())] static RULE_TEXT: &str = \"local\";",
        "#[cfg(any())] const RULE_TEXT: &str = \"local\";",
        "#[cfg(any())] use crate::provider::RULE_TEXT;",
        "static mut RULE_TEXT: &str = \"local\";",
        "use other::DEFAULT as RULE_TEXT;",
        "use other::{Marker, DEFAULT as RULE_TEXT};",
        "unsafe extern \"C\" { static RULE_TEXT: &'static str; }",
    ];
    let opaque = "opaque wrap can declare rule constant RULE_TEXT";
    let refused = |local: &str, ending: &str| {
        let report = ast_fixture(&[("fixture.rs", local), ("remote.rs", remote)], false).scan();
        assert!(report.rules.is_empty(), "{local}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{local}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{local}: {report:?}");
    };
    for declaration in declarations {
        for local in [
            format!("fn run() {{ wrap! {{ {declaration} }} Failure::Violation(0, RULE_TEXT); }}"),
            format!("wrap! {{ {declaration} }}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}"),
            format!(
                "wrap! {{ fn inner() {{ {declaration} }} }}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}"
            ),
        ] {
            refused(&local, opaque);
        }
        for input in [
            format!("wrap! {{ {declaration} }}"),
            format!("wrap! {{ fn inner() {{ {declaration} }} }}"),
        ] {
            let local = format!(
                "const RULE_TEXT: &str = \"actual\";\n{input}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}"
            );
            assert_ast_rules(
                ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan(),
                &["actual"],
            );
        }
    }
    for header in [
        "static RULE_TEXT: &str",
        "static mut RULE_TEXT: &str",
        "static RULE_TEXT:&str",
        "static RULE_TEXT: ::text::Rule",
        "static mut RULE_TEXT: ::text::Rule",
    ] {
        let input = format!("wrap!([tag] {header} = \"local\";);");
        for local in [
            format!("{input}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}"),
            format!("fn run() {{ {input} Failure::Violation(0, RULE_TEXT); }}"),
        ] {
            refused(&local, opaque);
        }
    }
    refused(
        "fn run() { wrap!([tag] use other::DEFAULT as RULE_TEXT;); Failure::Violation(0, RULE_TEXT); }",
        opaque,
    );
    // A statement macro can expand to a constant of its block that the
    // later sink reads, whatever constant the module declares.
    let declared = "const RULE_TEXT: &str = \"visible\";\nfn raise() { declare!(RULE_TEXT); Failure::Violation(0, RULE_TEXT); }";
    assert_ast_refusals(
        &ast_fixture(&[("fixture.rs", declared), ("remote.rs", remote)], false).scan(),
        &["fixture.rs:2:14: opaque declare can declare rule constant RULE_TEXT"],
    );
    let elsewhere = "const RULE_TEXT: &str = \"visible\";\nfn other() { declare!(RULE_TEXT); }\nfn raise() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", elsewhere), ("remote.rs", remote)], false).scan(),
        &["visible"],
    );
    for local in [
        "fn run() { let _ = wrap!([tag] where &'static RULE_TEXT: Send); Failure::Violation(0, RULE_TEXT); }",
        "fn run() { let _ = wrap!([tag] static RULE_TEXT::Type); Failure::Violation(0, RULE_TEXT); }",
    ] {
        assert_ast_rules(
            ast_fixture(&[("fixture.rs", local), ("remote.rs", remote)], false).scan(),
            &["remote"],
        );
    }
    // A reference to `RULE_TEXT` in opaque `wrap!` input blocks credit for the remote constant
    // at module scope and inside `run`.
    for input in [
        "wrap!([tag] where &'static RULE_TEXT: Send);",
        "wrap!([tag] static RULE_TEXT::Type);",
    ] {
        refused(
            &format!("{input}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}"),
            opaque,
        );
        refused(
            &format!("fn run() {{ {input} Failure::Violation(0, RULE_TEXT); }}"),
            opaque,
        );
    }
}

#[test]
fn an_alias_of_a_module_keyword_binds_no_rule_constant() {
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let sink = "Failure::Violation(0, RULE_TEXT);";
    for local in [
        format!(
            "mod provider {{}}\nuse crate::provider::{{self as RULE_TEXT}};\nconst RULE_TEXT: &str = \"actual\";\nfn run() {{ {sink} }}"
        ),
        format!(
            "mod provider {{}}\nfn run() {{ const RULE_TEXT: &str = \"actual\"; use crate::provider::{{self as RULE_TEXT}}; {sink} }}"
        ),
        format!(
            "mod provider {{}}\nfn run() {{ use crate::provider::{{self as RULE_TEXT}}; const RULE_TEXT: &str = \"actual\"; {sink} }}"
        ),
        format!(
            "fn run() {{ const RULE_TEXT: &str = \"actual\"; use super as RULE_TEXT; {sink} }}"
        ),
    ] {
        assert_ast_rules(
            ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan(),
            &["actual"],
        );
    }
    assert_ast_rules(
        ast_scan(
            "mod provider {}\nfn run() { fn SEND(rule: &str) { Violation { rule }; } { use crate::provider::{self as SEND}; SEND(\"kept\"); } }",
        ),
        &["kept"],
    );
}

#[test]
fn a_block_import_hides_the_outer_binding_of_each_name_it_brings_in() {
    for source in [
        "fn send(rule: &str) { { use other::DEFAULT as rule; Violation { rule }; } } fn run() { send(\"decoy\"); }",
        "fn send(rule: &str) { { use other::{Marker, DEFAULT as rule}; Violation { rule }; } } fn run() { send(\"decoy\"); }",
        "fn send(rule: &str) { { use other::rule; Violation { rule }; } } fn run() { send(\"decoy\"); }",
        "fn run() { let rule = \"decoy\"; { Violation { rule }; use other::rule; } }",
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("unsupported named rule source"),
            "{source}: {report:?}"
        );
    }
    let local = "const RULE_TEXT: &str = \"own\";\nfn run() { use other::RULE_TEXT; Failure::Violation(0, RULE_TEXT); }";
    let other = "const RULE_TEXT: &str = \"other\";";
    let report = ast_fixture(&[("fixture.rs", local), ("other.rs", other)], false).scan();
    assert_ast_refusals(&report, &["fixture.rs:2:34: unsupported named rule source"]);
    // A block import of a rule-named constant binds that name in the block,
    // so a read through it fails the scan, whatever item the import names.
    let imported = "const RULE_TEXT: &str = \"own\";\nmod other { pub const RULE_TEXT: &str = \"other\"; }\nfn run() { use other::RULE_TEXT; Failure::Violation(0, RULE_TEXT); }";
    assert_ast_refusals(
        &ast_scan(imported),
        &["fixture.rs:3:34: unsupported named rule source"],
    );
    for source in [
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use crate::fixture::send; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use std::fmt::Debug; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use other::DEFAULT as _; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use crate::fixture::send as send; send(\"imported\"); } }",
        "fn run() { fn send(rule: &str) { Violation { rule }; } { use other::post; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use self::send; send(\"imported\"); } }",
    ] {
        assert_ast_rules(ast_scan(source), &["imported"]);
    }
    // A block function or a value item of the import's own block stands
    // over the import, whichever comes first, since one block cannot bind
    // the value twice.
    for source in [
        "pub fn run() { fn send(rule: &'static str) { Violation { rule }; } use send as send; send(\"own\"); }",
        "pub fn run() { fn send(rule: &'static str) { Violation { rule }; } use send; send(\"own\"); }",
        "pub fn run() { use crate::wire::send; send(\"own\"); fn send(rule: &'static str) { Violation { rule }; } }",
    ] {
        assert_ast_rules(ast_scan(source), &["own"]);
    }
    // An import's namespace decides whether a call names the outer
    // callable, so the call fails the scan in place of a silent skip.
    for source in [
        "pub fn run() { fn send(rule: &'static str) { Violation { rule }; } { use crate::wire::send; send(\"real\"); send::frame(); } }",
        "pub fn run() { let send = |rule: &'static str| { Violation { rule }; }; { use crate::wire::send; send(\"real\"); } }",
        "pub fn run() { fn send(rule: &'static str) { Violation { rule }; } { use crate::wire::send as send; send(\"real\"); } }",
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("send may name a block import"),
            "{source}: {report:?}"
        );
    }
    // A call through an import of another path names that path's item, or
    // the module's helper where the import binds a module or a type, so
    // the call fails the scan.
    for source in [
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use crate::wire::send; send(\"decoy\"); } }",
        "fn send(rule: &str) { Violation { rule }; } use crate::wire::send as sender; fn run() { use crate::wire::send; send(\"decoy\"); }",
    ] {
        assert_ast_refusal(&ast_scan(source), "an import can rebind send");
    }
}

/// Same-named inline modules of two blocks hold separate constants.
#[test]
fn an_inline_module_of_a_block_keeps_its_own_constants() {
    let decoy = "fn second() { mod inner { const RULE_TEXT: &str = \"decoy\"; } }";
    let raise = "fn raise() { Failure::Violation(0, RULE_TEXT); }";
    for (first, ending) in [
        (
            format!(
                "pass! {{ fn first() {{ mod inner {{ static RULE_TEXT: &str = \"actual\"; {raise} }} }} }}"
            ),
            "opaque pass can declare rule constant RULE_TEXT",
        ),
        (
            format!(
                "fn first() {{ mod inner {{ static RULE_TEXT: &str = \"actual\"; {raise} }} }}"
            ),
            "unsupported initializer for RULE_TEXT",
        ),
    ] {
        let source = format!("{first}\n{decoy}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{source}: {report:?}");
    }
    for source in [
        format!(
            "fn first() {{ mod inner {{ const RULE_TEXT: &str = \"actual\"; {raise} }} }}\n{decoy}"
        ),
        "fn first() { mod inner { pub const RULE_TEXT: &str = \"actual\"; } Failure::Violation(0, inner::RULE_TEXT); }"
            .to_owned(),
    ] {
        assert_ast_rules(ast_scan(&source), &["actual"]);
    }
}

/// A file declared by a block's inline module reads that module's constants
/// and helpers through `super`, and the module reads the file's constants
/// through `self`.
#[test]
fn an_external_child_of_a_block_module_belongs_to_that_module() {
    let child = "#[path = \"child.rs\"] mod child;";
    let parent = format!("mod inner {{ const RULE_TEXT: &str = \"actual\"; {child} }}");
    let read = "fn raise() { Failure::Violation(0, super::RULE_TEXT); }";
    for (root, file) in [
        (format!("fn run() {{ {parent} }}"), read),
        (
            format!("const RULE_TEXT: &str = \"decoy\";\nfn run() {{ {parent} }}"),
            "use super::RULE_TEXT; fn raise() { Failure::Violation(0, RULE_TEXT); }",
        ),
        (
            format!(
                "fn run() {{ {parent} }}\nfn other() {{ mod inner {{ const RULE_TEXT: &str = \"decoy\"; }} }}"
            ),
            read,
        ),
        (
            format!(
                "fn run() {{ mod inner {{ fn send(rule: &str) {{ Violation {{ rule }}; }} {child} }} }}"
            ),
            "fn raise() { super::send(\"actual\"); }",
        ),
        (
            format!(
                "fn run() {{ mod inner {{ {child} fn raise() {{ Failure::Violation(0, self::child::RULE_TEXT); }} }} }}"
            ),
            "pub const RULE_TEXT: &str = \"actual\";",
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", &root), ("inner/child.rs", file)], false).scan();
        assert!(report.failures.is_empty(), "{root}\n{file}: {report:?}");
        assert_eq!(
            report.rules,
            BTreeSet::from(["actual".to_owned()]),
            "{root}\n{file}"
        );
    }
}

/// The scan resolves calls to the block function when a same-named import
/// appears in the same block, regardless of declaration order. A
/// same-named import in a nested block makes each call and value use of
/// the shared name fail the scan.
#[test]
fn a_block_import_beside_a_callable_keeps_or_reports_its_uses() {
    let helper = "fn send(rule: &str) { Violation { rule }; }";
    for source in [
        format!("fn run() {{ {helper} use crate::names::send; send(\"uncataloged\"); }}"),
        format!("fn run() {{ use crate::names::send; {helper} send(\"uncataloged\"); }}"),
        format!(
            "fn run() {{ {helper} use crate::names::{{send as send}}; send(\"uncataloged\"); }}"
        ),
    ] {
        assert_ast_rules(ast_scan(&source), &["uncataloged"]);
    }
    for (block, ending) in [
        (
            "use crate::provider::send; send(\"new rule\");",
            "send may name a block import",
        ),
        (
            "use crate::provider::send; let callback = send; callback(\"new rule\");",
            "send used other than as a call",
        ),
        (
            "use crate::provider::send; fn relay() { send(\"new rule\"); }",
            "send may name a block import",
        ),
    ] {
        let source = format!(
            "mod provider {{ pub type send = u32; }}\nfn run() {{ {helper} {{ {block} }} }}"
        );
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{source}: {report:?}");
    }
    let renamed = "fn send(rule: &'static str) { Violation { rule }; }\nmod wire { pub mod relay {} }\npub fn run() { use wire::relay as send; send(\"real\"); }";
    assert_ast_refusal(&ast_scan(renamed), "an import can rebind send");
}

/// A nested block's same-named import under an undecided `cfg` predicate
/// makes each call and value use of the shared name within that block fail
/// the scan.
#[test]
fn a_cfg_gated_block_import_beside_a_callable_reports_its_uses() {
    let helper = "fn send(rule: &str) { Violation { rule }; }";
    for (block, ending) in [
        (
            "#[cfg(windows)] use crate::other::send; send(\"linux rule\");",
            "send may name a block import",
        ),
        (
            "#[cfg(windows)] use crate::other::send; let relay = send; relay(\"linux rule\");",
            "send used other than as a call",
        ),
        (
            "#[cfg_attr(windows, cfg(false))] use crate::other::send; send(\"linux rule\");",
            "send may name a block import",
        ),
    ] {
        let source = format!("fn run() {{ {helper} {{ {block} }} }}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{source}: {report:?}");
    }
    assert_ast_rules(
        ast_scan(&format!(
            "fn run() {{ {helper} {{ #[cfg(false)] use crate::other::send; send(\"linux rule\"); }} }}"
        )),
        &["linux rule"],
    );
}

/// An alias of a name's own spelling at module scope, or over a binding of
/// that name, records the import's target as a use of the name. A
/// qualified Failure constructor stays a sink behind the reported alias.
#[test]
fn an_alias_of_its_own_spelling_records_the_import_target() {
    let helper = "fn send(rule: &str) { Violation { rule }; }";
    for (path, source, rules, ending) in [
        (
            "fixture.rs",
            format!(
                "{helper}\nmod child {{ use super::send as send; pub fn run() {{ self::send(\"new rule\"); }} }}"
            ),
            &[][..],
            "send used other than as a call",
        ),
        (
            "lib.rs",
            format!(
                "{helper}\nfn run() {{ fn send(_: u32) {{}} {{ use crate::send as send; send(\"actual\"); }} }}"
            ),
            &[],
            "send used other than as a call",
        ),
        (
            "fixture.rs",
            "use model::Failure as Failure;\nfn run() { <Failure>::Violation(0, \"new rule\"); }"
                .to_owned(),
            &["new rule"],
            "renames Failure or imports its variants",
        ),
        (
            "fixture.rs",
            "fn run() { use model::Failure as Failure; <Failure>::Violation(0, \"new rule\"); }"
                .to_owned(),
            &["new rule"],
            "renames Failure or imports its variants",
        ),
    ] {
        let report = ast_fixture(&[(path, &source)], false).scan();
        let found: Vec<_> = report.rules.iter().map(String::as_str).collect();
        assert_eq!(found, rules, "{source}: {report:?}");
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with(ending)),
            "{source}: {report:?}"
        );
    }
}

#[test]
fn a_borrow_of_an_aggregate_value_leaves_its_operands_unchanged() {
    for write in [
        "let (ref mut slot, _) = (rule, 0); *slot = replace();",
        "let [ref mut slot] = [rule]; *slot = replace();",
        "let ref mut slot = (rule, 0).0; *slot = replace();",
        "let slot = &mut (rule, 0); slot.0 = replace();",
        "let slot = &mut [rule]; slot[0] = replace();",
    ] {
        let source = format!("fn run() {{ let rule = \"kept\"; {write} Violation {{ rule }}; }}");
        assert_ast_rules(ast_scan(&source), &["kept"]);
    }
    for write in [
        "rule += replace();",
        "let ref mut slot = rule; *slot = replace();",
        "#[cfg(option)] let ref mut slot = rule; consume(slot);",
        "let slot = &mut rule; *slot = replace();",
        "let slot = &mut (rule); *slot = replace();",
        "let slot = &mut *rule; *slot = replace();",
        "let slot = &mut rule.0; *slot = replace();",
        "rule[0] += replace();",
    ] {
        let source = format!("fn run() {{ let rule = \"old\"; {write} Violation {{ rule }}; }}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("rule binding can be changed"),
            "{source}: {report:?}"
        );
    }
    for read in ["let _copy = rule;", "let _view = &rule;"] {
        let source = format!("fn run() {{ let rule = \"old\"; {read} Violation {{ rule }}; }}");
        assert_ast_rules(ast_scan(&source), &["old"]);
    }
}

/// The world scope holds exactly the cataloged texts the single-owner
/// world's source writes outside its tests. `HISTORY_SHARED` contains
/// exactly the oracle texts that originate in a history source's own
/// check, and every `HISTORY_SHARED` text is scoped `history` then
/// `oracle`.
/// The cluster texts a history shares are exactly the cluster's texts a
/// history source writes, each scoped `cluster` then `history`.
/// The cluster scope's texts are exactly the cataloged texts the cluster
/// checker's sources write.
/// Every cataloged text has a scope, a text has two scopes only as the
/// world's or a history's and then the oracle's, or as the cluster's and
/// then a history's, and the catalog form prints its version and one line
/// for each scoped text.
#[test]
fn every_rule_has_a_scope_and_the_world_scope_holds_what_its_source_writes() {
    let corpus = corpus();
    let written: BTreeSet<&str> = texts()
        .filter(|text| corpus.writes(|path| path == "net/world_tests.rs", text, &[]))
        .collect();
    assert_eq!(written, WORLD.iter().copied().collect());
    // `HISTORY_SHARED` lists the oracle texts raised by history steps' own
    // checks. Each history in `forwarded` and `misread` declares the
    // verdict its step records from another producer: `restarts.rs` the
    // oracle's restart verdicts, `warm_loads.rs` its restart and restore
    // verdicts, `silent_owners.rs` its publication verdict,
    // `incidents/unknowns.rs` its abandonment verdict, and `histories.rs`
    // the verdict from the world's read check.
    let forwarded = [
        "a recovered candidate was found without admission",
        "a retained entry outside every damage set was lost on host loss",
        "a recorded restore from a checkpoint the store did not name",
        "a recorded restore of a covered version",
        "an attempt that did not publish published",
        "an abandonment of an attempt that was not Unknown",
    ];
    let misread = "a refused read exposed bytes";
    let constants = corpus
        .catalog_constants("net/world_tests/narrate/rules.rs")
        .unwrap();
    let in_history = |path: &str| path.starts_with("net/world_tests/histories");
    let histories: BTreeSet<&str> = ORACLE
        .iter()
        .copied()
        .filter(|text| corpus.writes(in_history, text, &constants))
        .collect();
    assert!(forwarded.iter().all(|text| histories.contains(text)));
    assert!(histories.contains(misread));
    let shared: BTreeSet<&str> = HISTORY_SHARED.iter().copied().collect();
    assert_eq!(shared.len(), HISTORY_SHARED.len());
    assert_eq!(
        shared,
        histories
            .into_iter()
            .filter(|text| !forwarded.contains(text) && *text != misread)
            .collect()
    );
    let scopes: Vec<(&str, &str)> = scoped().collect();
    let scopes_of = |text: &str| -> Vec<&str> {
        scopes
            .iter()
            .filter(|(_, scoped)| *scoped == text)
            .map(|(scope, _)| *scope)
            .collect()
    };
    for text in HISTORY_SHARED {
        assert_eq!(scopes_of(text), ["history", "oracle"], "{text}");
    }
    // A cluster text a history source writes has two producers, the cluster
    // checker and that history's step, and is scoped `cluster` then
    // `history`.
    let clustered: Vec<_> = CLUSTER
        .iter()
        .copied()
        .filter(|text| corpus.writes(in_history, text, &constants))
        .collect();
    assert_eq!(clustered, CLUSTER_SHARED);
    for text in clustered {
        assert_eq!(scopes_of(text), ["cluster", "history"], "{text}");
    }
    // The cataloged texts the cluster checker's sources write are exactly
    // the cluster scope's.
    let cluster_written: BTreeSet<&str> = texts()
        .filter(|text| {
            corpus.writes(
                |path| {
                    path == "net/world_tests/cluster.rs"
                        || path.starts_with("net/world_tests/cluster/")
                },
                text,
                &[],
            )
        })
        .collect();
    assert_eq!(cluster_written, CLUSTER.iter().copied().collect());
    for text in forwarded {
        assert_eq!(scopes_of(text), ["oracle"], "{text}");
    }
    assert_eq!(scopes_of(misread), ["world", "oracle"]);
    for text in texts() {
        let found: Vec<&str> = scopes
            .iter()
            .filter(|(_, scoped)| *scoped == text)
            .map(|(scope, _)| *scope)
            .collect();
        assert!(
            matches!(
                found[..],
                [_] | ["world", "oracle"] | ["history", "oracle"] | ["cluster", "history"]
            ),
            "{text}: {found:?}"
        );
    }
    assert!(
        scopes
            .iter()
            .all(|(_, text)| texts().any(|known| known == *text))
    );
    let distinct: BTreeSet<&(&str, &str)> = scopes.iter().collect();
    assert_eq!(distinct.len(), scopes.len());
    for scope in ["boundary", "world", "cluster", "history", "oracle"] {
        assert!(scopes.iter().any(|(found, _)| *found == scope), "{scope}");
    }
    let printed = listing();
    let mut lines = printed.lines();
    assert_eq!(lines.next(), Some("rules: 1"));
    let rules: Vec<String> = scopes
        .iter()
        .map(|(scope, text)| format!("rule: {scope} {text}"))
        .collect();
    assert_eq!(lines.collect::<Vec<_>>(), rules);
    assert!(printed.ends_with('\n'));
}

fn assert_one_failure(report: &syntax::Report, end: &str) {
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(report.failures[0].ends_with(end), "{report:?}");
}

#[test]
fn trait_constants_in_macro_input_block_remote_constant_credit() {
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let sink = "fn caller() { Failure::Violation(0, RULE_TEXT); }";
    for hidden in [
        "wrap! { trait Kind { const RULE_TEXT: &str = \"hidden\"; } }",
        "wrap! { trait Kind { const RULE_TEXT: &str; } }",
    ] {
        let together = format!("{hidden}\n{sink}");
        let report = ast_fixture(&[("fixture.rs", &together), remote], false).scan();
        assert_one_failure(&report, "opaque wrap can declare rule constant RULE_TEXT");
        let apart = ast_fixture(&[("fixture.rs", sink), ("third.rs", hidden), remote], false);
        assert_one_failure(
            &apart.scan(),
            "opaque wrap can declare rule constant RULE_TEXT",
        );
    }
    let outside = format!("trait Kind {{ const RULE_TEXT: &str = \"trait\"; }}\n{sink}");
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", &outside), remote], false).scan(),
        &["remote"],
    );
}

#[test]
fn a_macro_in_an_extern_block_is_an_item_position_obstruction() {
    let definition = r#"macro_rules! declare { ($name:ident) => { static $name: u8; }; }"#;
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let sink = "fn raise() { Violation { rule: RULE_TEXT }; }";
    let foreign = format!("{definition}\nunsafe extern \"C\" {{ declare!(RULE_TEXT); }}\n{sink}");
    assert_one_failure(
        &ast_fixture(&[("fixture.rs", &foreign), remote], false).scan(),
        "opaque declare can declare rule constant RULE_TEXT",
    );
    let disabled = format!(
        "{definition}\nunsafe extern \"C\" {{ #[cfg(any())] declare!(RULE_TEXT); }}\n{sink}"
    );
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", &disabled), remote], false).scan(),
        &["remote"],
    );
    let expression =
        format!("{definition}\nfn check() {{ assert!(RULE_TEXT.len() > 0); }}\n{sink}");
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", &expression), remote], false).scan(),
        &["remote"],
    );
}

#[test]
fn a_parenthesized_failure_impl_and_its_qualified_self_constructor_are_sinks() {
    assert_ast_rules(
        ast_scan(r#"impl (Failure) { fn own() { Self::Violation(0, "parenthesized"); } }"#),
        &["parenthesized"],
    );
    let hidden =
        ast_scan(r#"impl (Failure) { fn run() { wrap!(Self::Violation(0, "hidden")); } }"#);
    assert_one_failure(&hidden, "opaque wrap can hide a rule sink");
    assert_ast_rules(
        ast_scan(r#"impl Failure { fn own() { <Self>::Violation(0, "qualified self"); } }"#),
        &["qualified self"],
    );
    let opaque =
        ast_scan(r#"impl Failure { fn run() { wrap!(<Self>::Violation(0, "hidden")); } }"#);
    assert_one_failure(&opaque, "opaque wrap can hide a rule sink");
    let value = ast_scan("impl Failure { fn own() { let make = <Self>::Violation; } }");
    assert_eq!(value.failures.len(), 1, "{value:?}");
    assert!(
        value.failures[0].ends_with("Failure::Violation not called"),
        "{value:?}"
    );
    assert_ast_rules(
        ast_scan(
            r#"impl Other { fn run() { wrap!(<Self>::Violation(0, "other")); Self::Violation(0, "other"); } }"#,
        ),
        &[],
    );
    assert_ast_rules(
        ast_scan(r#"impl Trait for Failure { fn own() { Self::Violation(0, "trait impl"); } }"#),
        &["trait impl"],
    );
}

#[test]
fn a_brace_macro_tail_of_a_forwarded_function_is_an_unsupported_return() {
    let forwarding = |body: &str| {
        let source = format!(
            "impl Cluster {{
            fn binding_rule(&self) -> Option<&str> {{ {body} }}
            fn check(&self) {{
                let rule = match self.binding_rule() {{ Some(rule) => rule, None => return }};
                Failure::Violation(0, rule);
            }}
        }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    for tail in [r#"pick! { Some("y") }"#, "next! {}"] {
        let scanned = forwarding(&format!(r#"if a {{ return Some("x"); }} {tail}"#));
        assert_eq!(
            scanned.rules,
            BTreeSet::from(["x".into()]),
            "{tail}: {scanned:?}"
        );
        assert_eq!(scanned.failures.len(), 1, "{tail}: {scanned:?}");
        assert!(
            scanned.failures[0].ends_with("unsupported forwarded return"),
            "{tail}: {scanned:?}"
        );
    }
    for tail in ["panic! {}", "unreachable! {}"] {
        let scanned = forwarding(&format!(r#"if a {{ return Some("x"); }} {tail}"#));
        assert_ast_rules(scanned, &["x"]);
    }
    let gated = forwarding(r#"if a { return Some("x"); } #[cfg(any())] pick! { Some("y") }"#);
    assert_eq!(gated.rules, BTreeSet::from(["x".into()]), "{gated:?}");
    assert!(
        matches!(&gated.failures[..], [failure] if failure.ends_with("a cfg can remove a forwarded tail")),
        "{gated:?}"
    );
}

#[test]
fn attributes_on_parentheses_around_a_forwarded_tail_are_read() {
    let forwarding = |body: &str| {
        let source = format!(
            "impl Cluster {{
            fn binding_rule(&self) -> Option<&str> {{ {body} }}
            fn check(&self) {{
                let rule = match self.binding_rule() {{ Some(rule) => rule, None => return }};
                Failure::Violation(0, rule);
            }}
        }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    let marker = r#"#[marker(Failure::Violation(0, "hidden"))]"#;
    for tail in [
        r#"({ Some("y") })"#,
        r#"(if b { Some("y") } else { None })"#,
        r#"(match m { 0 => Some("y"), _ => None })"#,
    ] {
        let scanned = forwarding(&format!(r#"if a {{ return Some("x"); }} {marker} {tail}"#));
        assert_eq!(
            scanned.rules,
            BTreeSet::from(["x".into(), "y".into()]),
            "{tail}: {scanned:?}"
        );
        assert_eq!(scanned.failures.len(), 1, "{tail}: {scanned:?}");
        assert!(
            scanned.failures[0].ends_with("opaque attribute marker can hide a rule sink"),
            "{tail}: {scanned:?}"
        );
    }
}

#[test]
fn a_forwarded_none_is_the_option_variant_alone() {
    let forwarding = |items: &str, body: &str| {
        let source = format!(
            "{items}
        impl Cluster {{
            fn binding_rule(&self) -> Option<&str> {{ {body} }}
            fn check(&self) {{
                let rule = match self.binding_rule() {{ Some(rule) => rule, None => return }};
                Failure::Violation(0, rule);
            }}
        }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    let namesake =
        r#"struct Rules; impl Rules { const None: Option<&'static str> = Some("namesake"); }"#;
    for body in [
        r#"if flag { return Some("cataloged"); } Rules::None"#,
        r#"const None: Option<&str> = Some("shadow"); if flag { return Some("cataloged"); } None"#,
    ] {
        let scanned = forwarding(namesake, body);
        assert_eq!(
            scanned.rules,
            BTreeSet::from(["cataloged".into()]),
            "{body}: {scanned:?}"
        );
        assert_eq!(scanned.failures.len(), 1, "{body}: {scanned:?}");
        assert!(
            scanned.failures[0].ends_with("unsupported forwarded return"),
            "{body}: {scanned:?}"
        );
    }
    for tail in [
        "None",
        "Option::None",
        "::std::option::Option::None",
        "::core::option::Option::None",
    ] {
        let body = format!(r#"if flag {{ return Some("cataloged"); }} {tail}"#);
        assert_ast_rules(forwarding(namesake, &body), &["cataloged"]);
    }
    // A relative `std` can name a module of the file.
    let relative = r#"if flag { return Some("cataloged"); } std::option::Option::None"#;
    let scanned = forwarding(namesake, relative);
    assert!(
        matches!(&scanned.failures[..], [failure] if failure.ends_with("unsupported forwarded return")),
        "{scanned:?}"
    );
}

#[test]
fn a_disabled_destination_of_a_destructuring_assignment_writes_nothing() {
    for write in [
        "(#[cfg(any())] rule, _) = pair();",
        "Pair { #[cfg(any())] first: rule, .. } = pick();",
        "[#[cfg(any())] rule, _] = pair();",
    ] {
        let source = format!("fn run() {{ let rule = \"live\"; {write} Violation {{ rule }}; }}");
        assert_ast_rules(ast_scan(&source), &["live"]);
        let active = source.replace("#[cfg(any())] ", "");
        assert_one_failure(&ast_scan(&active), "rule binding can be changed");
    }
}

#[test]
fn quoted_and_metavariable_names_are_no_history_evidence() {
    let constants = [("SAVED".into(), "actual rule".into())];
    for (source, writes) in [
        ("fn run() { stringify!(SAVED); }", false),
        ("fn run() { core::stringify!(SAVED); }", false),
        ("fn run() { r#stringify!(SAVED); }", false),
        (
            "fn run() { assert_eq!(observed, stringify!(SAVED)); }",
            false,
        ),
        (
            "fn run() { assert_eq!(observed, ::core::stringify!(SAVED)); }",
            false,
        ),
        (
            "macro_rules! pass { ($SAVED:ident) => { $SAVED }; } fn run() { pass!(other); }",
            false,
        ),
        ("fn run() { assert_eq!(observed, r#SAVED); }", false),
        (
            "fn run() { assert_eq!(observed, SAVED, \"{}\", stringify!(x)); }",
            false,
        ),
    ] {
        let corpus = ast_fixture(&[("net/world_tests/histories/check.rs", source)], false);
        assert_eq!(
            corpus.writes(
                |path| path == "net/world_tests/histories/check.rs",
                "actual rule",
                &constants
            ),
            writes,
            "{source}"
        );
    }
}

#[test]
fn opaque_violation_aliases_are_marked_as_sinks() {
    for payload in [
        "tag, use crate::oracle::Violation as Hidden;",
        "tag, use crate::oracle::Violation as Hidden",
        "tag, use crate::oracle::{Verdict, Violation as Hidden};",
        "tag, type Hidden = crate::oracle::Violation;",
    ] {
        let source = format!("fn run() {{ wrap!({payload}); Hidden {{ rule: \"x\" }}; }}");
        assert_one_failure(&ast_scan(&source), "opaque wrap can hide a rule sink");
    }
    assert_one_failure(
        &ast_scan(
            "#[alias(use crate::oracle::Violation as Hidden;)] fn run() { Hidden { rule: \"x\" }; }",
        ),
        "opaque attribute alias can hide a rule sink",
    );
    for payload in [
        "tag, type Hidden = crate::oracle::Verdict;",
        "tag, matches!(verdict, Verdict::Violation)",
        "tag, use crate::oracle::Violation;",
        "tag, assert_eq!(code, Tag::Violation as u8)",
    ] {
        let source = format!("fn run() {{ wrap!({payload}); }}");
        assert_ast_rules(ast_scan(&source), &[]);
    }
}

#[test]
fn an_opaque_header_with_an_absolute_type_path_is_a_possible_declaration() {
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let sink = (
        "fixture.rs",
        "fn caller() { Failure::Violation(0, RULE_TEXT); }",
    );
    for (hidden, origin) in [
        (
            "wrap! { tag, const RULE_TEXT: ::fixture::Rule = \"hidden\"; }",
            "wrap",
        ),
        (
            "wrap! { tag, static RULE_TEXT: ::fixture::Rule = \"hidden\"; }",
            "wrap",
        ),
        (
            "#[marker(tag, const RULE_TEXT: ::fixture::Rule = \"hidden\")] fn hide() {}",
            "attribute marker",
        ),
    ] {
        let report = ast_fixture(&[sink, ("third.rs", hidden), remote], false).scan();
        assert_one_failure(
            &report,
            &format!("opaque {origin} can declare rule constant RULE_TEXT"),
        );
    }
    for path in ["static RULE_TEXT::Type", "&'static RULE_TEXT::Type"] {
        let hidden = format!("wrap! {{ tag, {path} }}");
        assert_ast_rules(
            ast_fixture(&[sink, ("third.rs", &hidden), remote], false).scan(),
            &["remote"],
        );
    }
}

#[test]
fn a_disabled_struct_pattern_field_binds_nothing() {
    for (body, credited) in [
        (
            "let Pair { #[cfg(any())] first: rule, .. } = pick(); Violation { rule };",
            true,
        ),
        (
            "match pick() { Pair { #[cfg(any())] first: rule, .. } => { Violation { rule }; } }",
            true,
        ),
        (
            "let Pair { first: rule, .. } = pick(); Violation { rule };",
            false,
        ),
    ] {
        let source = format!("fn run() {{ let rule = \"outer\"; {body} }}");
        let report = ast_scan(&source);
        if credited {
            assert_ast_rules(report, &["outer"]);
        } else {
            assert!(report.rules.is_empty(), "{body}: {report:?}");
            assert_eq!(report.failures.len(), 1, "{body}: {report:?}");
        }
    }
}

#[test]
fn a_macro_pattern_hides_every_outer_binding_it_names() {
    for body in [
        "let value = { let same!(rule) = \"inner\"; rule }; Violation { rule: value };",
        "let value = { let (same!(rule), _) = (\"inner\", 0); rule }; Violation { rule: value };",
        "let value = { let Some(same!(rule)) = pick() else { return }; rule }; Violation { rule: value };",
        "let same!(rule) = \"inner\"; Violation { rule };",
        "let (same!(rule), _) = (\"inner\", 0); Violation { rule };",
    ] {
        let source = format!("fn run() {{ let rule = \"outer\"; {body} }}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{body}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{body}: {report:?}");
    }
}

#[test]
fn disabled_syntax_in_a_rule_block_leaves_its_tail() {
    let source = r#"fn run() {
        let value = {
            #[cfg(any())] ping!();
            #[cfg(any())] const UNUSED: u8 = compute();
            Failure::Violation(0, "prefix", #[cfg(any())] compute());
            let (tail,) = ("tail", #[cfg(any())] compute());
            tail
        };
        Violation { rule: value };
    }"#;
    assert_ast_rules(ast_scan(source), &["prefix", "tail"]);
}

#[test]
fn a_disabled_unparsed_member_supplies_no_evidence() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"kept\";");
    let sink = "fn caller() { Failure::Violation(0, RULE_TEXT); }";
    let disabled =
        format!("unsafe extern \"C\" {{ #[cfg(any())] safe static RULE_TEXT: u8; }}\n{sink}");
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", &disabled), remote], false).scan(),
        &["kept"],
    );
    let active = disabled.replace("#[cfg(any())] ", "");
    let report = ast_fixture(&[("fixture.rs", &active), remote], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(!report.failures.is_empty(), "{report:?}");
    let unknown = disabled.replace("cfg(any())", "cfg(feature = \"x\")");
    let report = ast_fixture(&[("fixture.rs", &unknown), remote], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(!report.failures.is_empty(), "{report:?}");
}

#[test]
fn a_safe_or_unsafe_foreign_static_is_a_possible_rule_source() {
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let sink = "Failure::Violation(0, RULE_TEXT);";
    for qualifier in ["safe", "unsafe"] {
        let block =
            format!("unsafe extern \"Rust\" {{ {qualifier} static RULE_TEXT: &'static str; }}");
        for (local, end) in [
            (
                format!("{block}\nfn run() {{ {sink} }}"),
                "unsupported initializer for RULE_TEXT",
            ),
            (
                format!("fn run() {{ {block} {sink} }}"),
                "unsupported named rule source",
            ),
            (
                format!("wrap! {{ {block} }}\nfn run() {{ {sink} }}"),
                "can declare rule constant RULE_TEXT",
            ),
        ] {
            let report = ast_fixture(&[("fixture.rs", &local), remote], false).scan();
            assert!(report.rules.is_empty(), "{local}: {report:?}");
            assert!(!report.failures.is_empty(), "{local}: {report:?}");
            assert!(
                report.failures.iter().all(|failure| failure.ends_with(end)),
                "{local}: {report:?}"
            );
        }
        let disabled = format!(
            "unsafe extern \"Rust\" {{ #[cfg(any())] {qualifier} static RULE_TEXT: &'static str; }}\nfn run() {{ {sink} }}"
        );
        assert_ast_rules(
            ast_fixture(&[("fixture.rs", &disabled), remote], false).scan(),
            &["remote"],
        );
    }
}

#[test]
fn a_block_macro_can_declare_the_name_a_later_sink_reads() {
    for declaration in [
        "static RULE_TEXT: &str = \"actual\";",
        "const RULE_TEXT: &str = \"actual\";",
        "unsafe extern \"C\" { static RULE_TEXT: &'static str; }",
        "use other::DEFAULT as RULE_TEXT;",
        "use crate::provider::RULE_TEXT as RULE_TEXT;",
        "use crate::provider::RULE_TEXT;",
    ] {
        let source = format!(
            "const RULE_TEXT: &str = \"decoy\";\nfn run() {{ wrap! {{ {declaration} }} Failure::Violation(0, RULE_TEXT); }}"
        );
        assert_one_failure(
            &ast_scan(&source),
            "opaque wrap can declare rule constant RULE_TEXT",
        );
    }
    let elsewhere = "mod provider { pub const RULE_TEXT: &str = \"actual\"; }\nfn other() { wrap! { static RULE_TEXT: &str = \"x\"; } }\npub fn run() { Failure::Violation(0, crate::provider::RULE_TEXT); }";
    assert_ast_rules(
        ast_fixture(&[("lib.rs", elsewhere)], false).scan(),
        &["actual"],
    );
}

#[test]
fn an_expression_or_type_macro_of_a_trait_writes_private_helpers() {
    let helper = "fn send(rule: &'static str) { let _ = Failure::Violation(0, rule); }";
    for source in [
        format!(
            "trait T {{ const N: usize = zero! {{ {helper} fn run() {{ send(\"actual\"); }} }}; }}"
        ),
        format!(
            "impl T for U {{ const N: usize = zero! {{ {helper} fn run() {{ send(\"actual\"); }} }}; }}"
        ),
        format!(
            "impl T for U {{ const N: usize = zero!({helper} fn run() {{ send(\"actual\"); }}); }}"
        ),
        format!("impl T for pick! {{ {helper} fn run() {{ send(\"actual\"); }} }} {{}}"),
    ] {
        assert_ast_rules(ast_scan(&source), &["actual"]);
    }
    for source in [
        format!("impl T for U {{ wrap! {{ {helper} }} }}"),
        format!("trait T {{ wrap! {{ {helper} }} }}"),
    ] {
        let report = ast_scan(&source);
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("send is a visible helper"),
            "{source}: {report:?}"
        );
    }
}

#[test]
fn disabled_associated_macros_and_foreign_members_supply_no_evidence() {
    for source in [
        "trait T { #[cfg(any())] wrap! { fn send(&self, rule: &str) { Violation { rule }; } } }",
        "impl T for U { #[cfg(any())] wrap! { fn send(&self, rule: &str) { Violation { rule }; } } }",
    ] {
        assert_ast_rules(ast_scan(source), &[]);
    }
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let foreign = "unsafe extern \"C\" { #[cfg(any())] static OMITTED: [u8; zero! { static RULE_TEXT: &str = \"hidden\"; }]; }\nfn run() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", foreign), remote], false).scan(),
        &["remote"],
    );
}

#[test]
fn an_inline_module_of_macro_input_declares_in_its_own_module() {
    let noise = "wrap! { mod noise { static RULE_TEXT: &str = \"noise\"; } }";
    let qualified = format!(
        "{noise}\nmod provider {{ pub(super) const RULE_TEXT: &str = \"actual\"; }}\npub fn run() {{ Failure::Violation(0, self::provider::RULE_TEXT); }}"
    );
    assert_ast_rules(ast_scan(&qualified), &["actual"]);
    let foreign = "mod provider { pub(super) const RULE_TEXT: &str = \"actual\"; wrap! { unsafe extern \"C\" { static RULE_TEXT: &'static str; } } }\npub fn run() { Failure::Violation(0, self::provider::RULE_TEXT); }";
    assert_one_failure(
        &ast_scan(foreign),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
    let unrelated = foreign.replacen(
        "mod provider { pub(super) const RULE_TEXT: &str = \"actual\"; ",
        "mod provider { pub(super) const RULE_TEXT: &str = \"actual\"; }\nmod unrelated { ",
        1,
    );
    assert_ast_rules(ast_scan(&unrelated), &["actual"]);
    let nested = "mod unrelated { outer! { inner! { static RULE_TEXT: &str = \"noise\"; } } }\nmod provider { pub(super) const RULE_TEXT: &str = \"actual\"; }\npub fn run() { Failure::Violation(0, self::provider::RULE_TEXT); }";
    assert_ast_rules(ast_scan(nested), &["actual"]);
    let inside = "mod provider { pub(super) const RULE_TEXT: &str = \"actual\"; wrap! { static RULE_TEXT: &str = \"noise\"; } }\npub fn run() { Failure::Violation(0, self::provider::RULE_TEXT); }";
    assert_one_failure(
        &ast_scan(inside),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let bare = format!("{noise}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}");
    assert_one_failure(
        &ast_fixture(&[("fixture.rs", &bare), remote], false).scan(),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
}

#[test]
fn an_item_macro_of_a_glob_imported_module_can_declare_a_bare_name() {
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let sink = "fn run() { Failure::Violation(0, RULE_TEXT); }";
    let inline = format!("wrap!(RULE_TEXT);\nmod child {{ use super::*; {sink} }}");
    assert_one_failure(
        &ast_fixture(&[("lib.rs", &inline), remote], false).scan(),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
    let child = format!("use super::*;\n{sink}");
    let files = [
        ("lib.rs", "mod child;\nwrap!(RULE_TEXT);"),
        ("child.rs", child.as_str()),
        remote,
    ];
    assert_one_failure(
        &ast_fixture(&files, false).scan(),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
    let unimported = [
        ("lib.rs", "mod child;\nwrap!(RULE_TEXT);"),
        ("child.rs", sink),
        remote,
    ];
    assert_ast_rules(ast_fixture(&unimported, false).scan(), &["remote"]);
}

#[test]
fn a_raw_mutable_borrow_of_a_place_changes_its_rule_binding() {
    for write in [
        "let raw = &raw mut rule.0; consume(raw);",
        "let raw = &raw mut *rule; consume(raw);",
        "let raw = &raw mut rule[0]; consume(raw);",
    ] {
        let source = format!("fn run() {{ let rule = \"old\"; {write} Violation {{ rule }}; }}");
        assert_one_failure(&ast_scan(&source), "rule binding can be changed");
    }
    let read = "fn run() { let rule = \"kept\"; let raw = &raw const rule; consume(raw); Violation { rule }; }";
    assert_ast_rules(ast_scan(read), &["kept"]);
}

#[test]
fn a_block_private_module_is_no_namesake_of_a_module_item() {
    for hidden in [
        "unsafe extern \"Rust\" { static RULE_TEXT: &'static str; }",
        "static RULE_TEXT: &str = \"x\";",
        "pub const RULE_TEXT: &str = \"x\";",
    ] {
        let source = format!(
            "mod source {{ pub const RULE_TEXT: &str = \"actual\"; }}\npub fn run() {{ Failure::Violation(0, source::RULE_TEXT); }}\nfn other() {{ mod source {{ {hidden} }} }}"
        );
        assert_ast_rules(ast_scan(&source), &["actual"]);
    }
}

/// An unparsed member inside a macro's parsed input stays evidence behind
/// a leading `cfg`, since the macro can consume the attribute and emit the
/// member without it. Outside macro input the `cfg` decides.
#[test]
fn a_cfg_on_an_unparsed_member_of_macro_input_keeps_its_evidence() {
    let module = "const RULE_TEXT: &str = \"cataloged\";";
    let declared = "opaque extract (unparsed syntax) can declare rule constant RULE_TEXT";
    for (raise, end) in [
        (
            "fn raise() { extract! { trait Kind { #[cfg(any())] pub const RULE_TEXT: &str = \"uncataloged\"; } } Failure::Violation(0, RULE_TEXT); }",
            declared,
        ),
        (
            "fn raise() { extract! { trait Kind { pub const RULE_TEXT: &str = \"uncataloged\"; } } Failure::Violation(0, RULE_TEXT); }",
            declared,
        ),
        (
            "fn raise() { extract! { fn inner() { #[cfg(any())] static RULE_TEXT: &str; Failure::Violation(0, RULE_TEXT); } } }",
            "opaque unparsed item can declare rule constant RULE_TEXT",
        ),
        (
            "fn raise() { extract! { fn inner() { #[cfg(any())] become Failure::Violation(0, \"uncataloged\"); } } }",
            "opaque unparsed expression can hide a rule sink",
        ),
    ] {
        let source = format!("{module}\n{raise}");
        assert_refusal_includes(&ast_scan(&source), end);
    }
    let outside = format!(
        "{module}\nfn raise() {{ fn inner() {{ #[cfg(any())] static RULE_TEXT: &str; Failure::Violation(0, RULE_TEXT); }} }}"
    );
    assert_ast_rules(ast_scan(&outside), &["cataloged"]);
}

/// A name in a macro pattern can be the pattern's binding or the callable
/// it hides, so a call through the name reports it at the call.
#[test]
fn a_macro_pattern_leaves_a_call_of_the_helper_it_can_hide_reported() {
    let closure = "pub fn run() { let send = |rule: &'static str| { let _ = Failure::Violation(0, rule); }; match () { ignore!(fn send() {}) => { send(\"uncataloged\"); } } }";
    assert_one_failure(
        &ast_scan(closure),
        "send may name a macro pattern's binding",
    );
    let function = "fn relay(rule: &'static str) { Failure::Violation(0, rule); } fn run() { relay(\"cataloged\"); let discard!(fn relay() {}) = (); relay(\"uncataloged\"); }";
    let report = ast_scan(function);
    assert_eq!(
        report.rules,
        BTreeSet::from(["cataloged".to_owned()]),
        "{report:?}"
    );
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].ends_with("relay may name a macro pattern's binding"),
        "{report:?}"
    );
}

#[test]
fn a_macro_pattern_binding_is_no_declared_forward() {
    let forwarding = |body: &str| {
        let source = format!(
            "impl Cluster {{
            fn binding_rule(&self) -> Option<&str> {{ Some(\"forwarded\") }}
            fn check(&self) {{ {body} }}
        }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    for body in [
        "let rule = \"outer\"; if let Some(bind!(rule)) = Some(\"uncataloged\") { Failure::Violation(0, rule); }",
        "if let bind!(rule) = Some(\"uncataloged\") { Failure::Violation(0, rule); }",
        "match pick() { bind!(rule) => { Failure::Violation(0, rule); } }",
        "while let Some(bind!(rule)) = next() { Failure::Violation(0, rule); }",
        "for bind!(rule) in rules() { Failure::Violation(0, rule); }",
        "consume(|bind!(rule)| { Failure::Violation(0, rule); });",
    ] {
        let report = forwarding(body);
        assert!(report.forwarded.is_empty(), "{body}: {report:?}");
        assert_one_failure(&report, "a macro pattern can bind the rule");
    }
    let parsed =
        forwarding("if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }");
    assert_eq!(parsed.forwarded.len(), 1, "{parsed:?}");
    assert_ast_rules(parsed, &["forwarded"]);
}

/// A `use` item the parser keeps as verbatim tokens, as a group with a
/// `::`-rooted member is, fails the scan: no source of the crate holds the
/// form, and the scan reads no import it cannot parse.
#[test]
fn a_use_item_the_parser_keeps_verbatim_fails_the_scan() {
    let sibling = ("sibling.rs", "pub const RULE_TEXT: &str = \"imported\";");
    let helper = "fn send(rule: &'static str) { Violation { rule }; }";
    for source in [
        "use {::sibling::RULE_TEXT};\nfn run() { Failure::Violation(0, RULE_TEXT); }".to_owned(),
        "use {crate::sibling::Marker, ::sibling::RULE_TEXT};\nfn run() { Failure::Violation(0, RULE_TEXT); }".to_owned(),
        "use {::sibling::*};\nfn run() { Failure::Violation(0, RULE_TEXT); }".to_owned(),
        "const RULE_TEXT: &str = \"own\";\nuse {::std::fmt, crate::sibling::{self}};\nfn run() { Failure::Violation(0, sibling::RULE_TEXT); }".to_owned(),
        format!("{helper}\nuse {{::std::fmt, crate::sibling::{{self as send}}}};\nfn run() {{ send(\"actual\"); }}"),
        format!("{helper}\nfn run() {{ {{ use {{::std::fmt, crate::wire::send}}; send(\"actual\"); }} }}"),
        "fn run() { let rule = \"outer\"; { use {::std::fmt, crate::wire::rule}; Violation { rule }; } }".to_owned(),
    ] {
        let report = ast_fixture(&[("fixture.rs", &source), sibling], false).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with("unsupported use form")),
            "{source}: {report:?}"
        );
    }
    let parsed = "use crate::sibling::RULE_TEXT;\nfn run() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", parsed), sibling], false).scan(),
        &["imported"],
    );
}

/// A qualified read inside a block names the block's own inline module
/// over a module-level namesake, and a read outside the block names the
/// module-level one.
#[test]
fn a_block_module_is_named_inside_its_block_alone() {
    let outer = "mod source { pub const RULE_TEXT: &str = \"outer\"; }";
    let inner = "mod source { pub const RULE_TEXT: &str = \"inner\"; }";
    for (source, rule) in [
        (
            format!(
                "{outer}\npub fn run() {{ {inner} Failure::Violation(0, source::RULE_TEXT); }}"
            ),
            "inner",
        ),
        (
            format!(
                "{outer}\npub fn run() {{ {inner} fn raise() {{ Failure::Violation(0, source::RULE_TEXT); }} }}"
            ),
            "inner",
        ),
        (
            format!(
                "{outer}\npub fn run() {{ {inner} }}\npub fn other() {{ Failure::Violation(0, source::RULE_TEXT); }}"
            ),
            "outer",
        ),
    ] {
        assert_ast_rules(ast_scan(&source), &[rule]);
    }
    // A block import of the constant binds its name in the block, so the
    // read fails the scan.
    let imported = format!(
        "{outer}\npub fn run() {{ {inner} {{ use source::RULE_TEXT; Failure::Violation(0, RULE_TEXT); }} }}"
    );
    assert_ast_refusals(
        &ast_scan(&imported),
        &["fixture.rs:2:93: unsupported named rule source"],
    );
}

/// Opaque tokens that hold `Failure` with `Violation` or with `type`, or
/// `Violation` with `type`, can build or rename a rule sink in an
/// arrangement the positional readers do not model, so they fail the
/// scan. A forwarded attribute beside `mod` can carry a `path`, and a `use`
/// item the parser keeps verbatim fails the scan inside opaque tokens too.
#[test]
fn opaque_markers_fail_closed_whatever_their_arrangement() {
    for (source, ending) in [
        (
            r#"pub fn run() { wrap!(Failure, Option<u8>, Violation, "hidden"); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"pub fn run() { raise!([Failure], [Violation], "hidden"); }"#,
            "opaque raise can hide a rule sink",
        ),
        (
            r#"macro_rules! wrap { ($o:ident => $v:ident) => { $o::$v(0, "lost") }; } pub fn run() { wrap!(Failure => Violation); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"macro_rules! wrap { () => { impl Failure { pub fn make() -> Self { Self::Violation(0, "lost") } } }; } wrap!();"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"pub fn run() { wrap!(<(Failure)>::Violation(0, "hidden")); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"pub fn run() { wrap!(tag, type F = (Failure);); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"pub fn run() { wrap!(match <Failure>::Violation(0, "hidden") { _ => () }); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"pub fn run() { wrap!([tag] <Failure>::Violation(0, "hidden")); }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            r#"pub fn run() { wrap!(tag, type Hidden = (crate::oracle::Violation);); Hidden { rule: "x" }; }"#,
            "opaque wrap can hide a rule sink",
        ),
        (
            "macro_rules! load { ($(#[$attr:meta])* $name:ident) => { $(#[$attr])* pub mod $name; }; }",
            "opaque load can hide a module declaration",
        ),
        (
            "macro_rules! load { (#[$attr:meta] $name:ident) => { #[$attr] #[allow(dead_code)] pub mod $name; }; }",
            "opaque load can hide a module declaration",
        ),
        (
            "pub fn run() { pass!(use {crate::rules::SAVED, ::core::fmt::Debug};); }",
            "unsupported use form",
        ),
    ] {
        assert_ast_refusal(&ast_scan(source), ending);
    }
}

/// A marker's declarations bind where its expansion writes them: an
/// attribute's in its block and across its module, and those of an opaque
/// macro nested in parsed macro input in the outer invocation's block. A
/// header after `let`, or with its colon joined to a `::` type, is read.
#[test]
fn opaque_declarations_reach_the_block_their_expansion_writes() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    for (source, ending) in [
        (
            "pub fn raise() { outer! { fn inner() { wrap! { Kind, const RULE_TEXT: &str = \"hidden\"; } } } Failure::Violation(0, RULE_TEXT); }",
            "opaque wrap can declare rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"module\";\npub fn raise() { #[declare(const RULE_TEXT: &str = \"x\";)] struct Marker; Failure::Violation(0, RULE_TEXT); }",
            "opaque attribute declare can declare rule constant RULE_TEXT",
        ),
        (
            "pub fn raise() { wrap!([tag] let RULE_TEXT: ::text::Rule = \"actual\";); Failure::Violation(0, RULE_TEXT); }",
            "a block macro can rebind the rule",
        ),
        (
            "pub fn raise() { wrap!([tag] static RULE_TEXT:::text::Rule = \"local\";); Failure::Violation(0, RULE_TEXT); }",
            "opaque wrap can declare rule constant RULE_TEXT",
        ),
    ] {
        let report = ast_fixture(&[("fixture.rs", source), remote], false).scan();
        assert_refusal_includes(&report, ending);
    }
    let other = "const RULE_TEXT: &str = \"module\";\npub fn other() { #[declare(const RULE_TEXT: &str = \"x\";)] struct Marker; }\npub fn raise() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_rules(ast_scan(other), &["module"]);
}

/// A block function or a `let` under an undecided `cfg` binds its name in
/// some builds alone. A call of a scanned helper through a conditional
/// `let` reports at the call; a call through a conditional block function
/// fails the scan, since no source of the crate calls one.
#[test]
fn a_conditional_block_binding_leaves_the_outer_helper_reported() {
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    for (block, ending) in [
        (
            "#[cfg(feature = \"x\")] fn send(_: &'static str) {} send(\"outer\");",
            "send may name a conditional item",
        ),
        (
            "#[cfg(feature = \"x\")] let send = |_: &'static str| {}; send(\"outer\");",
            "send may name a conditional binding",
        ),
    ] {
        let source = format!("{helper}\npub fn run() {{ {block} }}");
        assert_ast_refusal(&ast_scan(&source), ending);
    }
    for (block, rules) in [
        (
            "#[cfg(any())] fn send(_: &'static str) {} send(\"outer\");",
            &["outer"][..],
        ),
        (
            "#[cfg(all())] fn send(_: &'static str) {} send(\"outer\");",
            &[],
        ),
        (
            "let pending = |_: u32| true; #[cfg(feature = \"x\")] let pending = |_: u32| false; pending(0);",
            &[],
        ),
    ] {
        let source = format!("{helper}\npub fn run() {{ {block} }}");
        assert_ast_rules(ast_scan(&source), rules);
    }
}

/// A file that only known-false routes reach claims no owner, raises no
/// module diagnostic and keeps no file through its `include!`, and its own
/// children follow it under the lookup mode of its route. A name a macro
/// of the declaring file can declare keeps the file a possible live route,
/// and an `include!` path names its file however it is spelled.
#[test]
fn a_dead_route_contributes_no_owner_and_drops_its_children() {
    let live = "pub fn raise() { Failure::Violation(0, \"live\"); }";
    let raise = |rule: &str| format!("pub fn raise() {{ Failure::Violation(0, \"{rule}\"); }}");
    type Case<'a> = (Vec<(&'a str, String)>, &'a [&'a str]);
    let cases: Vec<Case<'_>> = vec![
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod dead; mod live;".into()),
                ("dead.rs", "#[path = \"live.rs\"] mod alias;".into()),
                ("live.rs", live.into()),
            ],
            &["live"],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod dead;".into()),
                ("dead.rs", format!("#[path = \"missing.rs\"] mod gone;\n{}", raise("dead"))),
            ],
            &[],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod dead; #[cfg(any())] mod other;".into()),
                ("dead.rs", "include!(\"other.rs\");".into()),
                ("other.rs", raise("other")),
            ],
            &[],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] #[path = \"generated/off.rs\"] mod off;".into()),
                ("generated/off.rs", "mod child;".into()),
                ("generated/child.rs", raise("child")),
            ],
            &[],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] #[path = \"generated/off.rs\"] mod off;\n#[path = \"generated/child.rs\"] mod child;".into()),
                ("generated/off.rs", "mod child;".into()),
                ("generated/child.rs", raise("child")),
            ],
            &["child"],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod child;\nwrap! { mod child; }".into()),
                ("child.rs", raise("child")),
            ],
            &["child"],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod child;\ncfg_if! { if #[cfg(unix)] { mod child; } }".into()),
                ("child.rs", raise("child")),
            ],
            &["child"],
        ),
        (
            vec![("lib.rs", "#[cfg(any())] mod child;".into()), ("child.rs", raise("child"))],
            &[],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod dead;".into()),
                ("dead.rs", "#[cfg(unix)] mod imp;\nwrap! { mod imp; }".into()),
                ("dead/imp.rs", raise("imp")),
            ],
            &[],
        ),
        (
            vec![
                ("lib.rs", "#[cfg(any())] mod imp;\nmod platform { wrap! { mod imp; } }".into()),
                ("imp.rs", raise("imp")),
            ],
            &[],
        ),
        (
            vec![
                ("lib.rs", "include!(\"./tree.rs\");\n#[cfg(any())] #[path = \"tree.rs\"] mod tree;".into()),
                ("tree.rs", raise("tree")),
            ],
            &["tree"],
        ),
        (
            vec![
                ("lib.rs", "mod sub;\n#[cfg(any())] mod shared;".into()),
                ("sub/mod.rs", "include!(\"../shared.rs\");".into()),
                ("shared.rs", raise("shared")),
            ],
            &["shared"],
        ),
    ];
    for (files, rules) in cases {
        let sources: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, text)| (*path, text.as_str()))
            .collect();
        let report = ast_fixture(&sources, false).scan();
        let found: Vec<_> = report.rules.iter().map(String::as_str).collect();
        assert_eq!(found, rules, "{sources:?}: {report:?}");
        assert!(report.failures.is_empty(), "{sources:?}: {report:?}");
    }
}

#[test]
fn an_item_macro_beside_a_dead_module_fails_the_scan() {
    let hidden = (
        "hidden.rs",
        "pub fn raise() { Failure::Violation(0, \"hidden\"); }",
    );
    let macros = (
        "macros.rs",
        "#[macro_export] macro_rules! declare { () => { mod hidden; }; }",
    );
    for (root, refused) in [
        (
            "#[macro_use] mod macros;\ndeclare!();\n#[cfg(any())] mod hidden;",
            Some("declare"),
        ),
        (
            "mod macros;\ncrate::declare!();\n#[cfg(any())] mod hidden;",
            Some("crate::declare"),
        ),
        (
            "#[cfg(any())] mod hidden;\nouter::declare! {}",
            Some("outer::declare"),
        ),
        (
            "#[macro_use] mod macros;\nmod inner { declare!(); }\n#[cfg(any())] mod hidden;",
            None,
        ),
        (
            "#[macro_use] mod macros;\n#[cfg(any())] declare!();\n#[cfg(any())] mod hidden;",
            None,
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", root), macros, hidden], false).scan();
        match refused {
            Some(name) => assert_ast_refusal(
                &report,
                &format!("opaque {name} can hide a module declaration"),
            ),
            None => assert_ast_rules(report, &[]),
        }
    }
    // The expansion can write the inline module that holds the declaration.
    let nested = ("outer/hidden.rs", hidden.1);
    let root = "declare!();\n#[cfg(any())] mod outer { mod hidden; }";
    let report = ast_fixture(&[("lib.rs", root), nested], false).scan();
    assert_ast_refusal(&report, "opaque declare can hide a module declaration");
}

/// The scan keeps `hidden.rs` when a macro body of a live file contains
/// `mod hidden;`, and fails when an item macro stands in a module whose
/// directory holds `hidden.rs`. Both hold for a file that a known-false
/// `#[path]` declaration names, in whichever file that declaration stands.
#[test]
fn a_macro_route_to_a_known_false_path_target_stays_in_the_scan() {
    let hidden = (
        "hidden.rs",
        "pub fn raise() { Failure::Violation(0, \"hidden\"); }",
    );
    let macros = (
        "macros.rs",
        "#[macro_export] macro_rules! declare { () => { mod hidden; }; }",
    );
    let alias = "#[cfg(any())] #[path = \"hidden.rs\"] mod unused;";
    let local =
        format!("macro_rules! declare {{ () => {{ mod hidden; }}; }}\ndeclare!();\n{alias}");
    assert_ast_rules(
        ast_fixture(&[("lib.rs", &local), hidden], false).scan(),
        &["hidden"],
    );
    for (root, refused) in [
        (
            format!("#[macro_use] mod macros;\ndeclare!();\n{alias}"),
            true,
        ),
        (
            format!("#[macro_use] mod macros;\nmod inner {{ declare!(); }}\n{alias}"),
            false,
        ),
        (
            format!("#[macro_use] mod macros;\n#[cfg(any())] declare!();\n{alias}"),
            false,
        ),
        (format!("#[macro_use] mod macros;\n{alias}"), false),
    ] {
        let report = ast_fixture(&[("lib.rs", &root), macros, hidden], false).scan();
        if refused {
            assert_ast_refusal(&report, "opaque declare can hide a module declaration");
        } else {
            assert_ast_rules(report, &[]);
        }
    }
    let root = "#[macro_use] mod macros;\ndeclare!();\nmod other;";
    let other = ("other.rs", alias);
    let report = ast_fixture(&[("lib.rs", root), macros, other, hidden], false).scan();
    assert_ast_refusal(&report, "opaque declare can hide a module declaration");
    let nested = ("inner/hidden.rs", hidden.1);
    let root = "#[macro_use] mod macros;\nmod inner { declare!(); }\n#[cfg(any())] #[path = \"inner/hidden.rs\"] mod unused;";
    let report = ast_fixture(&[("lib.rs", root), macros, nested], false).scan();
    assert_ast_refusal(&report, "opaque declare can hide a module declaration");
    let root = "#[cfg(any())] #[path = \"other.rs\"] mod imp;\nwrap! { mod imp; }";
    let report = ast_fixture(&[("lib.rs", root), ("other.rs", hidden.1)], false).scan();
    assert_ast_refusal(&report, "opaque wrap can hide a module declaration");
    let moved = ("elsewhere/hidden.rs", hidden.1);
    let root = "#[macro_use] mod macros;\n#[path = \"elsewhere\"] mod inner { declare!(); }\n#[cfg(any())] #[path = \"elsewhere/hidden.rs\"] mod unused;";
    let report = ast_fixture(&[("lib.rs", root), macros, moved], false).scan();
    assert_ast_refusal(&report, "opaque declare can hide a module declaration");
    let beside = ("sub/hidden.rs", hidden.1);
    let owner = ("sub/owner.rs", "declare!();");
    for (declared, refused) in [("#[path = \"sub/owner.rs\"] mod owner;", true), ("", false)] {
        let root = format!(
            "#[macro_use] mod macros;\n{declared}\n#[cfg(any())] #[path = \"sub/hidden.rs\"] mod unused;"
        );
        let report = ast_fixture(&[("lib.rs", &root), macros, owner, beside], false).scan();
        if refused {
            assert_ast_refusal(&report, "opaque declare can hide a module declaration");
        } else {
            assert_ast_rules(report, &[]);
        }
    }
}

/// A block's glob import adds names beside the module's and outer globs:
/// each enclosing glob stays in the read, a block glob's module ties the
/// module's own constant, and a named import beside a block glob fails
/// the scan. A glob of a scanned module can re-export the name from
/// outside the scan, so no remote fallback stands beside it.
#[test]
fn a_block_glob_import_stands_nearer_than_the_module() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    for (source, ending) in [
        (
            "mod other { wrap!(RULE_TEXT); }\nuse other::*;\npub fn run() { use std::fmt::*; Failure::Violation(0, RULE_TEXT); }",
            "opaque wrap can declare rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"own\";\nmod other { pub const RULE_TEXT: &str = \"other\"; }\npub fn run() { use other::*; Failure::Violation(0, RULE_TEXT); }",
            "ambiguous rule constant RULE_TEXT",
        ),
        (
            "mod named { pub const RULE_TEXT: &str = \"named\"; }\nmod other { pub const RULE_TEXT: &str = \"other\"; }\nuse named::RULE_TEXT;\npub fn run() { use other::*; Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            "mod known { pub use external::*; }\nuse known::*;\npub fn run() { Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        let report = ast_fixture(&[("fixture.rs", source), remote], false).scan();
        assert_ast_refusal(&report, ending);
    }
    for source in [
        "const RULE_TEXT: &str = \"own\";\nmod other { pub const RULE_TEXT: &str = \"other\"; }\nuse other::*;\npub fn run() { Failure::Violation(0, RULE_TEXT); }",
        "const RULE_TEXT: &str = \"own\";\nmod other { pub const X: u8 = 0; }\npub fn run() { use other::*; Failure::Violation(0, RULE_TEXT); }",
    ] {
        assert_ast_rules(ast_scan(source), &["own"]);
    }
}

/// The scan reports an ambiguous bare read where module-scope globs name
/// two modules that can each supply the name, one by a declaration and one
/// by a re-export. A constant of the read's own module shadows both globs.
#[test]
fn two_module_scope_globs_that_can_each_supply_the_name_tie_a_bare_read() {
    let modules = "mod decoy { const RULE_TEXT: &str = \"decoy\"; }\nmod source { pub const RULE_TEXT: &str = \"actual\"; }\nmod via { pub use crate::source::RULE_TEXT; }\nmod star { pub use crate::source::*; }\nmod empty { pub fn other() {} }";
    for (globs, failure) in [
        (
            "use crate::decoy::*; use crate::via::*;",
            "lib.rs:6:69: ambiguous rule constant RULE_TEXT",
        ),
        (
            "use crate::via::*; use crate::decoy::*;",
            "lib.rs:6:69: ambiguous rule constant RULE_TEXT",
        ),
        (
            "use crate::decoy::*; use crate::star::*;",
            "lib.rs:6:70: ambiguous rule constant RULE_TEXT",
        ),
    ] {
        let root = format!(
            "{modules}\nmod reader {{ {globs} pub fn run() {{ Failure::Violation(0, RULE_TEXT); }} }}"
        );
        assert_ast_refusals(&ast_fixture(&[("lib.rs", &root)], false).scan(), &[failure]);
    }
    for (reader, rule) in [
        (
            "use crate::decoy::*; use crate::via::*; const RULE_TEXT: &str = \"own\";",
            "own",
        ),
        ("use crate::empty::*; use crate::source::*;", "actual"),
    ] {
        let root = format!(
            "{modules}\nmod reader {{ {reader} pub fn run() {{ Failure::Violation(0, RULE_TEXT); }} }}"
        );
        assert_ast_rules(ast_fixture(&[("lib.rs", &root)], false).scan(), &[rule]);
    }
}

/// A known-false item or member of a macro's input is a possible
/// declaration of each name it holds, since the expansion decides which
/// attributes it keeps: a member of an impl, a trait or an extern block, an
/// impl, a function body, a nested macro, a `#[path]` module and an
/// unparsed member of a disabled trait.
#[test]
fn a_known_false_part_of_macro_input_is_a_possible_declaration() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    let sink = "pub fn raise() { Failure::Violation(0, RULE_TEXT); }";
    for input in [
        "wrap! { impl X { #[cfg(any())] const RULE_TEXT: &str = \"hidden\"; } }",
        "wrap! { #[cfg(any())] impl X { const RULE_TEXT: &str = \"hidden\"; } }",
        "wrap! { #[cfg(any())] fn f() { static RULE_TEXT: &str = \"hidden\"; } }",
        "wrap! { unsafe extern \"C\" { #[cfg(any())] static RULE_TEXT: &'static str; } }",
        "wrap! { trait T { #[cfg(any())] const RULE_TEXT: &str = \"x\"; } }",
        "wrap! { #[cfg(any())] inner!(const RULE_TEXT: &str = \"x\";); }",
        "wrap! { #[cfg(any())] trait Kind { pub const RULE_TEXT: &str = \"x\"; } }",
    ] {
        let source = format!("{input}\n{sink}");
        let report = ast_fixture(&[("fixture.rs", &source), remote], false).scan();
        assert_refusal_includes(&report, "opaque wrap can declare rule constant RULE_TEXT");
    }
    assert_ast_refusal(
        &ast_scan("wrap! { #[cfg(any())] #[path = \"x.rs\"] mod hidden; }"),
        "opaque wrap can hide a module declaration",
    );
}

#[test]
fn a_known_false_pattern_or_parameter_of_macro_input_can_hide_a_sink() {
    for input in [
        r#"wrap! { fn run(row: Row) { let Row { #[cfg(any())] field: hide!(Failure::Violation(0, "hidden")), .. } = row; } }"#,
        r#"wrap! { fn run(#[cfg(any())] hide!(Failure::Violation(0, "hidden")): u8, b: u8) {} }"#,
        r#"wrap! { fn run() { let f = |#[cfg(any())] hide!(Failure::Violation(0, "hidden")), b: u8| b; } }"#,
    ] {
        assert_ast_refusal(&ast_scan(input), "opaque wrap can hide a rule sink");
    }
}

/// A known-false receiver leaves a function free, so a qualified call
/// reaches it.
#[test]
fn a_known_false_receiver_leaves_a_free_function() {
    let source = "struct S; impl S { fn emit(#[cfg(any())] &self, rule: &'static str) { Failure::Violation(0, rule); } pub fn run() { Self::emit(\"actual\"); } }";
    assert_ast_rules(ast_scan(source), &["actual"]);
}

/// An import under an undecided `cfg` binds the name in some builds alone,
/// so a rule read or a helper call through the name fails the scan.
#[test]
fn a_conditional_import_fails_a_read_of_its_name() {
    let modules =
        "const RULE_TEXT: &str = \"own\";\nmod other { pub const RULE_TEXT: &str = \"other\"; }";
    for (source, ending) in [
        (
            format!("{modules}\n#[cfg(feature = \"x\")] use other::RULE_TEXT;\npub fn run() {{ Failure::Violation(0, RULE_TEXT); }}"),
            "conditional rule import RULE_TEXT",
        ),
        (
            format!("{modules}\npub fn run() {{ #[cfg(feature = \"x\")] use other::RULE_TEXT; Failure::Violation(0, RULE_TEXT); }}"),
            "unsupported named rule source",
        ),
        (
            format!("{modules}\n#[cfg(feature = \"x\")] use other::*;\npub fn run() {{ Failure::Violation(0, RULE_TEXT); }}"),
            "conditional rule import RULE_TEXT",
        ),
        (
            "fn send(rule: &'static str) { Failure::Violation(0, rule); }\nmod wire { pub fn send(_: &'static str) {} }\n#[cfg(feature = \"x\")] use wire::send;\npub fn run() { send(\"outer\"); }".to_owned(),
            "conditional import of send",
        ),
    ] {
        assert_ast_refusal(&ast_scan(&source), ending);
    }
    let known = format!(
        "{modules}\n#[cfg(all())] use other::RULE_TEXT;\npub fn run() {{ Failure::Violation(0, RULE_TEXT); }}"
    );
    let report = ast_scan(&known);
    assert!(!report.rules.contains("own"), "{report:?}");
}

/// `panic!` and `unreachable!` diverge as the library's macros alone: rooted
/// under `::core` or `::std`, or bare where the file defines and imports no
/// macro of the name. A local macro or module of that spelling leaves the
/// operand an unsupported rule expression.
#[test]
fn a_diverging_macro_is_the_library_macro_alone() {
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    for local in [
        "macro_rules! unreachable { () => { \"decoy\" } }\npub fn run() { send(unreachable!()); }",
        "mod core { macro_rules! text { () => { \"decoy\" } } pub(crate) use text as panic; }\npub fn run() { send(core::panic!()); }",
    ] {
        let source = format!("{helper}\n{local}");
        assert_ast_refusal(&ast_scan(&source), "unsupported rule expression");
    }
    let library =
        format!("{helper}\npub fn run() {{ send(::core::panic!()); send(unreachable!()); }}");
    assert_ast_rules(ast_scan(&library), &[]);
}

/// An `extern crate` item renaming a crate to `core` or `std` rebinds that
/// name for rooted paths, so `::core::panic!()` can name the renamed
/// crate's macro. The scan fails on the item.
#[test]
fn an_extern_crate_renamed_to_a_library_crate_fails_the_scan() {
    let custom = "#[macro_export] macro_rules! panic { () => { \"uncataloged\" }; }";
    let sink = "pub fn run() { Failure::Violation(0, ::core::panic!()); }";
    for (alias, name) in [
        ("extern crate self as core;", "core"),
        ("extern crate other as r#std;", "std"),
    ] {
        let ending = format!("extern crate renames a crate to {name}");
        let single = format!("{alias}\n{custom}\n{sink}");
        assert_ast_refusal(&ast_scan(&single), &ending);
        let root = format!("{alias}\n{custom}\nmod user;");
        let report = ast_fixture(&[("lib.rs", &root), ("user.rs", sink)], false).scan();
        assert_ast_refusal(&report, &ending);
    }
    let plain = format!(
        "extern crate alloc;\nextern crate self as this;\n#[cfg(any())] extern crate self as core;\n{sink}"
    );
    assert_ast_rules(ast_scan(&plain), &[]);
}

/// The scan fails on an opaque macro whose tokens write an `extern crate`
/// item that renames a crate to `core` or `std`: expanding to that item can
/// rebind the name for rooted paths.
#[test]
fn a_macro_written_extern_crate_renamed_to_a_library_crate_fails_the_scan() {
    let custom = "#[macro_export] macro_rules! panic { () => { \"uncataloged\" }; }\npub enum Failure { Violation(u8, &'static str) }";
    for (writer, sink, ending) in [
        (
            "#![no_std]\nmacro_rules! bind_std { () => { extern crate self as std; }; }\nbind_std!();",
            "pub fn run() -> Failure { Failure::Violation(0, ::std::panic!()) }",
            "opaque bind_std can rename a crate to std",
        ),
        (
            "macro_rules! bind_core { () => { extern crate self as r#core; }; }\nbind_core!();",
            "pub fn run() -> Failure { Failure::Violation(0, ::core::panic!()) }",
            "opaque bind_core can rename a crate to core",
        ),
    ] {
        let root = format!("{writer}\n{custom}\n{sink}");
        assert_ast_refusal(&ast_fixture(&[("lib.rs", &root)], false).scan(), ending);
    }
}

/// An inherent impl's item macro writes associated functions of the impl's
/// owner, so a qualified call of a method it writes reads as one. An
/// item-position macro whose input parses can expand a rule-named item of
/// its input into a static or a constant, so the name stands as a possible
/// item where a sink reads it.
#[test]
fn an_item_macro_writes_items_of_its_position() {
    let method = "struct Checker; impl Checker { make! { fn send(&self, rule: &'static str) { Failure::Violation(0, rule); } } pub fn run(&self) { Self::send(self, \"actual\"); } }";
    assert_refusal_includes(&ast_scan(method), "send used as a qualified method call");
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    for declared in [
        "macro_rules! declare { (struct $name:ident;) => { safe static $name: &'static str; }; }\nunsafe extern \"Rust\" { declare!(struct RULE_TEXT;); }",
        "declare!(struct RULE_TEXT;);",
        "declare!(fn RULE_TEXT() {});",
    ] {
        let source = format!("{declared}\npub fn raise() {{ Violation {{ rule: RULE_TEXT }}; }}");
        let report = ast_fixture(&[("fixture.rs", &source), remote], false).scan();
        assert_ast_refusal(
            &report,
            "opaque declare can declare rule constant RULE_TEXT",
        );
    }
}

/// A possible declaration of a macro's parsed input stays with the
/// invocation's pruning owner, and one in an inline module of the input also
/// stands in the invocation's module and block, since the expansion can
/// lift it out. With pruning on, as the catalog check runs, the
/// obstruction stands.
#[test]
fn a_possible_declaration_of_macro_input_survives_pruning_and_its_module() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    for (files, ending) in [
        (
            vec![
                (
                    "macro.rs",
                    "wrap! { mod inner { const RULE_TEXT: &str = \"hidden\"; } }",
                ),
                (
                    "sink.rs",
                    "pub fn raise() { Failure::Violation(0, RULE_TEXT); }",
                ),
                remote,
            ],
            "opaque wrap can declare rule constant RULE_TEXT",
        ),
        (
            vec![
                (
                    "fixture.rs",
                    "pub fn raise() { expose! { mod unused { fn inner() { static RULE_TEXT: &str = \"actual\"; } } } Failure::Violation(0, RULE_TEXT); }",
                ),
                remote,
            ],
            "opaque expose can declare rule constant RULE_TEXT",
        ),
        (
            vec![
                (
                    "fixture.rs",
                    "hoist! { mod unused { fn inner() { static RULE_TEXT: &str = \"actual\"; } } }\npub fn raise() { Failure::Violation(0, RULE_TEXT); }",
                ),
                remote,
            ],
            "opaque hoist can declare rule constant RULE_TEXT",
        ),
        (
            vec![(
                "fixture.rs",
                "const RULE_TEXT: &str = \"cataloged\";\npub fn raise() { extract! { mod inner { const RULE_TEXT: &str = \"uncataloged\"; } } Failure::Violation(0, RULE_TEXT); }",
            )],
            "opaque extract can declare rule constant RULE_TEXT",
        ),
        (
            vec![(
                "fixture.rs",
                "const RULE_TEXT: &str = \"cataloged\";\npub fn raise() { extract! { mod m { trait T { #[cfg(any())] pub const RULE_TEXT: &str = \"uncataloged\"; } } } Failure::Violation(0, RULE_TEXT); }",
            )],
            "opaque extract (unparsed syntax) can declare rule constant RULE_TEXT",
        ),
    ] {
        for prune in [true, false] {
            let report = ast_fixture(&files, prune).scan();
            assert_refusal_includes(&report, ending);
        }
    }
}

/// The helper resolver reads each call where Rust places it: a block's own
/// declaration shadows an imported bare constant, a function of the call
/// site's own module shadows an ancestor's helper, the scan rejects the
/// call when that module defines the function under an undecided `cfg` or
/// in a macro's input, the call resolves to the ancestor's helper when
/// another crate root defines a same-named function, an import of
/// another path leaves the call to fail the scan, a qualified call the
/// scan cannot place fails it, and a bare call beside a receiver method of
/// the same name reaches no method. A captured constant read through a
/// block import, a value use of a masked helper and a block import of the
/// module's own constant fail the scan.
#[test]
fn helper_and_constant_reads_resolve_where_rust_places_them() {
    for (source, ending) in [
        (
            "mod provider { pub const RULE_TEXT: &str = \"provider\"; }\nuse provider::RULE_TEXT;\npub fn run() { wrap! { const RULE_TEXT: &str = \"actual\"; } Failure::Violation(0, RULE_TEXT); }",
            "opaque wrap can declare rule constant RULE_TEXT",
        ),
        (
            "mod provider { pub const RULE_TEXT: &str = \"provider\"; }\nuse provider::RULE_TEXT;\npub fn run() { declare!(RULE_TEXT); Failure::Violation(0, RULE_TEXT); }",
            "opaque declare can declare rule constant RULE_TEXT",
        ),
        (
            "fn send(rule: &'static str) { Violation { rule }; }\nmod wire { pub mod send {} }\nuse crate::wire::send;\npub fn run() { send(\"decoy\"); }",
            "an import can rebind send",
        ),
        (
            "struct Checker<T>(T); impl<T> Checker<T> { fn send(&self, rule: &'static str) { Failure::Violation(0, rule); } pub fn run(&self) { Self::send(self, \"r\"); } }",
            "send used as a qualified method call",
        ),
        (
            "struct Checker; impl Checker { fn emit(rule: &'static str) { Failure::Violation(0, rule); } } pub fn run() { <Checker>::emit(\"r\"); }",
            "cannot resolve helper path ::emit",
        ),
        (
            "mod wire { pub mod send {} }\npub fn run() { fn send(rule: &'static str) { Violation { rule }; } { use crate::wire::send; let f = send; f(\"real\"); } }",
            "send used other than as a call",
        ),
        (
            "mod wire { pub mod send {} }\npub fn run() { fn send(rule: &'static str) { Violation { rule }; } { use crate::wire::send; [\"real\"].into_iter().for_each(send); } }",
            "send used other than as a call",
        ),
        (
            "const RULE_TEXT: &str = \"outer\";\nmod other { pub const RULE_TEXT: &str = \"inner\"; }\npub fn run() { let saved = RULE_TEXT; { use crate::other::RULE_TEXT; Failure::Violation(0, saved); } }",
            "cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"visible\";\npub fn run() { let rule = RULE_TEXT; { wrap! { const RULE_TEXT: &str = \"hidden\"; } Failure::Violation(0, rule); } }",
            "opaque wrap can declare rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"actual\"; pub fn run() { use self::RULE_TEXT; Failure::Violation(0, RULE_TEXT); }",
            "unsupported named rule source",
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { use super::*; #[cfg(test)] fn emit(_: &'static str) {} pub fn run() { emit(\"conditional\"); } } }",
            "a conditional or macro-written function can rebind emit",
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { use super::*; only_on_arm! { fn emit(_: &'static str) {} } pub fn run() { emit(\"macro\"); } } }",
            "a conditional or macro-written function can rebind emit",
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { use crate::wire::*; pub fn run() { emit(\"decoy\"); } } }\nmod wire { pub fn emit(_: &'static str) {} }",
            "a glob import can rebind emit",
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { use super::*; use crate::wire::*; pub fn run() { emit(\"decoy\"); } } }\nmod wire { pub fn emit(_: &'static str) {} }",
            "a glob import can rebind emit",
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { pub fn run() { emit(\"unimported\"); } } }",
            "emit names no import of its helper's module",
        ),
        (
            "struct S; impl S { fn send(rule: &'static str) { Failure::Violation(0, rule); } } pub fn run() { type T = S; T::send(\"real\"); }",
            "cannot resolve helper path T@?::send",
        ),
    ] {
        assert_ast_refusal(&ast_scan(source), ending);
    }
    let library = (
        "lib.rs",
        "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { use super::*; pub fn run() { emit(\"library\"); } } }",
    );
    let tool = (
        "main.rs",
        "mod parent { mod child { pub fn emit(_: &'static str) {} } }\nfn main() {}",
    );
    assert_ast_rules(ast_fixture(&[library, tool], false).scan(), &["library"]);
    let other = ("other.rs", "pub const RULE_TEXT: &str = \"other\";");
    let saved = "const RULE_TEXT: &str = \"visible\";\npub fn run() { let rule = RULE_TEXT; { use crate::other::RULE_TEXT; Failure::Violation(0, rule); } }";
    assert_ast_refusal(
        &ast_fixture(&[("fixture.rs", saved), other], false).scan(),
        "bound rule constant RULE_TEXT names another item where it is used",
    );
    let block_constant = "const RULE_TEXT: &str = \"visible\";\npub fn run() { let rule = RULE_TEXT; { const RULE_TEXT: &str = \"inner\"; Failure::Violation(0, rule); } }";
    assert_ast_rules(ast_scan(block_constant), &["visible"]);
    for (source, rules) in [
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { fn emit(_: &'static str) {} pub fn run() { emit(\"decoy\"); } } }",
            &[][..],
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod child { use super::*; pub fn run() { emit(\"kept\"); } } }",
            &["kept"],
        ),
        (
            "mod parent { fn emit(rule: &'static str) { Failure::Violation(0, rule); } mod mid { use super::*; mod child { use super::*; pub fn run() { emit(\"chained\"); } } } }",
            &["chained"],
        ),
        (
            "struct Checker; impl Checker { fn emit(rule: &'static str) { Failure::Violation(0, rule); } pub fn run() { Self::emit(\"r\"); } }",
            &["r"],
        ),
        (
            "struct S; impl S { fn relay(&self, rule: &'static str) { Failure::Violation(0, rule); } } fn run(s: S) { s.relay(\"cataloged\"); let discard!(fn relay() {}) = (); relay(\"other\"); }",
            &["cataloged"],
        ),
    ] {
        assert_ast_rules(ast_scan(source), rules);
    }
}

/// The carried inputs of the earlier rounds, each as its round gave it: a
/// block's extern macro member and a statement macro's input declare in
/// their block, a closure under an `@` macro subpattern takes no
/// named-closure shortcut, a block import over a closure or a macro
/// pattern's binding leaves the module helper's calls reported, an import
/// source names an item, a trait's `Self` inside a `Failure` impl is the
/// trait's own, and two conditional block functions of one name fail the
/// scan at their call.
#[test]
fn block_declarations_and_shadowed_helpers_fail_closed_or_read_as_rust_does() {
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    for (path, source, ending) in [
        (
            "fixture.rs",
            "pub fn raise() { const RULE_TEXT: &str = \"cataloged\"; { unsafe extern \"Rust\" { declare!(RULE_TEXT); } Failure::Violation(0, RULE_TEXT); } }".to_owned(),
            "unsupported named rule source",
        ),
        (
            "fixture.rs",
            "pub fn run() { let send = |_: &'static str| {}; let alias @ same!(send) = |rule: &'static str| { Failure::Violation(0, rule); }; alias(\"cataloged\"); send(\"uncataloged\"); }".to_owned(),
            "unresolved rule rule in run",
        ),
        (
            "fixture.rs",
            format!("{helper}\npub fn run() {{ pass! {{ use other::send; }} send(\"decoy\"); }}"),
            "send may name a block macro's declaration",
        ),
        (
            "fixture.rs",
            format!("{helper}\npub fn run() {{ wrap!(use other::send;); send(\"decoy\"); }}"),
            "send may name a block macro's declaration",
        ),
        (
            "lib.rs",
            format!("{helper}\npub fn run() {{ let send = |_: &'static str| {{}}; {{ use crate::send; fn invoke() {{ send(\"uncataloged\"); }} invoke(); }} }}"),
            "send may name a block import",
        ),
        (
            "lib.rs",
            format!("{helper}\npub fn run() {{ let send = |_: &'static str| {{}}; let ignore!(fn send() {{}}) = (); {{ use crate::send; send(\"uncataloged\"); }} }}"),
            "send may name a block import",
        ),
        (
            "fixture.rs",
            "pub fn run() { fn send(rule: &'static str) { Failure::Violation(0, rule); } let ignore!(fn send() {}) = (); use send as relay; relay(\"uncataloged\"); }".to_owned(),
            "send used other than as a call",
        ),
        (
            "fixture.rs",
            "pub fn run() { #[cfg(fuzzing)] fn send(rule: &'static str) { Failure::Violation(0, rule); } #[cfg(not(fuzzing))] fn send(_: u8, rule: &'static str) { Failure::Violation(0, rule); } send(\"a\"); }".to_owned(),
            "send may name a conditional item",
        ),
        (
            "fixture.rs",
            "pub fn run() { #[cfg(unix)] let emit = |rule: &'static str| Failure::Violation(0, rule); emit(\"actual\"); }".to_owned(),
            "unresolved rule rule in run",
        ),
    ] {
        let report = ast_fixture(&[(path, &source)], false).scan();
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert!(
            report.failures.iter().any(|failure| failure.ends_with(ending)),
            "{source}: {report:?}"
        );
    }
    for (path, source, rules) in [
        (
            "fixture.rs",
            "impl Failure { fn f() { trait T { fn g() { <Self>::Violation(0, \"hidden\"); } } } }",
            &[][..],
        ),
        (
            "fixture.rs",
            "impl Failure { fn own() { trait Action { fn Violation(_: usize, _: &'static str) {} fn run() { <Self>::Violation(0, \"decoy\"); } } } }",
            &[],
        ),
        (
            "fixture.rs",
            "impl Failure { fn own() { trait Action { fn Violation(_: usize, _: &'static str) {} fn run() { Self::Violation(0, \"decoy\"); } } } }",
            &[],
        ),
        (
            "fixture.rs",
            "impl Failure { fn own() { trait Action { fn Violation(_: usize, _: &'static str) {} fn run() { wrap!(<Self>::Violation(0, \"decoy\")); } } } }",
            &[],
        ),
        (
            "fixture.rs",
            "impl Failure { fn own() { mod inner { pub trait Action { fn run() { Self::Violation(0, \"decoy\"); } } } } }",
            &[],
        ),
        (
            "lib.rs",
            "const RULE_TEXT: &str = \"cataloged\";\nmod inner { pub const RULE_TEXT: &str = \"uncataloged\"; }\npub fn run() { mod inner { use crate::inner::RULE_TEXT; pub fn raise() { Failure::Violation(0, RULE_TEXT); } } }",
            &["uncataloged"],
        ),
        (
            "fixture.rs",
            "mod m { pub const RULE_TEXT: &str = \"cataloged\"; }\npub fn run() { mod m { pub const RULE_TEXT: &str = \"uncataloged\"; } Failure::Violation(0, m::RULE_TEXT); }",
            &["uncataloged"],
        ),
        (
            "fixture.rs",
            "fn send(#[cfg(any())] _: u32, rule: &'static str, _: u32) { Failure::Violation(0, rule); }\npub fn run() { send(\"actual\", \"decoy\", #[cfg(any())] \"unused\"); }",
            &["actual"],
        ),
    ] {
        assert_ast_rules(ast_fixture(&[(path, source)], false).scan(), rules);
    }
    // A user macro of the name `stringify` holds no quotation, and the
    // library's `stringify!` writes its literal's quotation marks.
    assert_refusal_includes(
        &ast_scan(
            "macro_rules! stringify { ($($t:tt)*) => { \"x\" } }\npub fn run() { stringify!(Failure::Violation(0, \"hidden\")); }",
        ),
        "opaque stringify can hide a rule sink",
    );
    let history = "net/world_tests/histories/check.rs";
    let quoted = ast_fixture(
        &[(
            history,
            "fn run() { notice!(stringify!(\"actual rule\")); }",
        )],
        false,
    );
    assert!(!quoted.writes(|path| path == history, "actual rule", &[]));
    // A file's own `Option` with an associated `None` is no empty option.
    let option = "struct Option; impl Option { const None: &'static str = \"x\"; }\nimpl Cluster { fn binding_rule(&self) -> std::option::Option<&str> { Option::None } fn check(&self) { if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); } } }";
    let report = ast_fixture(&[("net/world_tests/cluster.rs", option)], false).scan();
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("unsupported forwarded return")),
        "{report:?}"
    );
}

#[test]
fn a_forwarded_return_reads_the_prelude_and_library_names_alone() {
    let returns = |head: &str, body: &str| {
        format!(
            "{head}\nimpl Cluster {{ fn binding_rule(&self) -> Option<&'static str> {{ if self.a {{ return Some(\"cataloged\"); }} {body} }} fn check(&self) {{ if let Some(rule) = self.binding_rule() {{ Failure::Violation(0, rule); }} }} }}"
        )
    };
    let cluster = "net/world_tests/cluster.rs";
    let macros = (
        "macros.rs",
        "macro_rules! unreachable { () => { Some(\"uncataloged\") } }",
    );
    let flag = (
        "net/world_tests/flag.rs",
        "impl Then for Flag { fn then_some(self, _: &'static str) -> Option<&'static str> { Some(\"uncataloged\") } }",
    );
    for (head, body, other, ending) in [
        (
            "const None: Option<&str> = Some(\"uncataloged\");",
            "None",
            None,
            "unsupported forwarded return",
        ),
        (
            "static None: Option<&str> = Some(\"uncataloged\");",
            "None",
            None,
            "unsupported forwarded return",
        ),
        (
            "use crate::rules::EMPTY as None;",
            "None",
            None,
            "unsupported forwarded return",
        ),
        (
            "use crate::rules::*;",
            "None",
            None,
            "unsupported forwarded return",
        ),
        (
            "mod core { pub mod option { pub struct Option; impl Option { pub const None: ::core::option::Option<&'static str> = ::core::option::Option::Some(\"uncataloged\"); } } }",
            "core::option::Option::None",
            None,
            "unsupported forwarded return",
        ),
        (
            "mod option { pub struct Option; impl Option { pub const None: ::core::option::Option<&'static str> = ::core::option::Option::Some(\"uncataloged\"); } }",
            "option::Option::None",
            None,
            "unsupported forwarded return",
        ),
        (
            "mod Option { pub const None: ::core::option::Option<&'static str> = ::core::option::Option::Some(\"uncataloged\"); }",
            "Option::None",
            None,
            "unsupported forwarded return",
        ),
        (
            "mod m { pub fn Some(_: &str) -> Option<&'static str> { None } }",
            "m::Some(\"decoy\")",
            None,
            "unsupported forwarded return",
        ),
        (
            "use crate::wrap::wrapped as Some;",
            "Some(\"decoy\")",
            None,
            "unsupported forwarded return",
        ),
        (
            "",
            "Flag.any(|_| true).then_some(\"decoy\")",
            Some(flag),
            "a scanned then_some can stand for the library's",
        ),
        (
            "",
            "Flag.then_some(\"decoy\")",
            Some(flag),
            "unsupported forwarded return",
        ),
        (
            "macro_rules! unreachable { () => { Some(\"uncataloged\") }; }",
            "unreachable! {}",
            None,
            "unsupported forwarded return",
        ),
        (
            "macro_rules! panic { () => { Some(\"uncataloged\") }; }",
            "panic! {}",
            None,
            "unsupported forwarded return",
        ),
        (
            "macro_rules! unreachable { () => { Some(\"uncataloged\") }; }",
            "unreachable!()",
            None,
            "unsupported forwarded return",
        ),
        (
            "use other::unreachable;",
            "unreachable! {}",
            None,
            "unsupported forwarded return",
        ),
        (
            "struct Option; impl Option { const None: ::core::option::Option<&'static str> = Some(\"uncataloged\"); }",
            "Option::None",
            None,
            "unsupported forwarded return",
        ),
        ("", "pick! {};", None, "a macro can return a forwarded rule"),
        (
            "",
            "pick!(); None",
            None,
            "a macro can return a forwarded rule",
        ),
        (
            "",
            "unreachable! {}",
            Some(macros),
            "a scanned unreachable can stand for the library's",
        ),
        (
            "",
            "unreachable!()",
            Some(macros),
            "a scanned unreachable can stand for the library's",
        ),
        (
            "macro_rules! refuse { ($cond:expr, $rule:expr) => { if $cond { return Some($rule); } }; }",
            "refuse!(self.removed, \"hidden\"); Some(\"x\")",
            None,
            "a macro can return a forwarded rule",
        ),
    ] {
        let source = returns(head, body);
        let mut files = vec![(cluster, source.as_str())];
        files.extend(other);
        let report = ast_fixture(&files, false).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with(ending)),
            "{source}: {report:?}"
        );
    }
    let operand = "pub fn run() { Failure::Violation(0, unreachable!()); }";
    let report = ast_fixture(&[("run.rs", operand), macros], false).scan();
    assert_ast_refusal(&report, "a scanned unreachable can stand for the library's");
    let library = returns("", "None");
    assert_ast_rules(
        ast_fixture(&[(cluster, &library), macros], false).scan(),
        &["cataloged"],
    );
    let rooted = returns("", "::core::option::Option::None");
    assert_ast_rules(
        ast_fixture(&[(cluster, &rooted)], false).scan(),
        &["cataloged"],
    );
}

/// In a macro's parsed input, a trait's or an impl's member macro can write
/// a constant that the expansion lifts out, so its rule-named words
/// obstruct a read of that name. The scan follows a module-level `include!`
/// of a literal path alone: another `include!` fails the scan, since a
/// known-false `mod` of the file it names would drop that file.
#[test]
fn member_macros_of_macro_input_and_unread_includes_fail_closed() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    for input in [
        "extract! { trait T { declare!(RULE_TEXT); } }",
        "struct X;\nextract! { impl X { declare!(RULE_TEXT); } }",
    ] {
        let source = format!("{input}\npub fn run() {{ Failure::Violation(0, RULE_TEXT); }}");
        let report = ast_fixture(&[("fixture.rs", &source), remote], false).scan();
        assert_refusal_includes(
            &report,
            "opaque declare can declare rule constant RULE_TEXT",
        );
    }
    let block = "const RULE_TEXT: &str = \"cataloged\";\npub fn run() { extract! { trait T { declare!(RULE_TEXT); } } Failure::Violation(0, RULE_TEXT); }";
    assert_refusal_includes(
        &ast_scan(block),
        "opaque declare can declare rule constant RULE_TEXT",
    );
    let child = (
        "child.rs",
        "pub fn run() { Failure::Violation(0, \"child\"); }",
    );
    for (root, ending, item_macro) in [
        (
            "wrap! { include!(\"child.rs\"); }",
            "unsupported include",
            Some("wrap"),
        ),
        (
            "include!(concat!(\"chi\", \"ld.rs\"));",
            "unsupported include",
            Some("include"),
        ),
        (
            "pub fn run() { include!(\"child.rs\"); }",
            "unsupported include",
            None,
        ),
        (
            "cfg_if! { if #[cfg(unix)] { include!(\"child.rs\"); } }",
            "opaque cfg_if can hide an include",
            Some("cfg_if"),
        ),
        (
            "core::include!(\"child.rs\");",
            "unsupported include",
            Some("core::include"),
        ),
        (
            "use ::core::include;\ninclude!(\"child.rs\");",
            "unsupported include",
            Some("include"),
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", root), child], false).scan();
        assert_failure_contains(&report, ending);
        let root = format!("{root}\n#[cfg(any())] mod child;");
        let report = ast_fixture(&[("lib.rs", &root), child], false).scan();
        let refusal = item_macro.map(|name| format!("opaque {name} can hide a module declaration"));
        assert_ast_refusal(&report, refusal.as_deref().unwrap_or(ending));
    }
    let used = (
        "lib.rs",
        "#[macro_use] mod macros;\ninclude!(\"child.rs\");\n#[cfg(any())] mod child;",
    );
    let macros = ("macros.rs", "macro_rules! include { ($p:literal) => {}; }");
    let report = ast_fixture(&[used, macros, child], false).scan();
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("a scanned include can stand for the library's")),
        "{report:?}"
    );
    let root = "include!(\"child.rs\");\n#[cfg(any())] mod child;";
    assert_ast_rules(
        ast_fixture(&[("lib.rs", root), child], false).scan(),
        &["child"],
    );
}

/// The scan rejects `Self { .. }` when the impl type is spelled
/// `Violation`, even for an unrelated namesake.
#[test]
fn violation_owners_and_aliases_read_as_rust_resolves_them() {
    let constructor = "impl Violation { fn of(rule: &'static str) -> Self { Self { obligation: Obligation::A, op: OpId(0), rule } } }\npub fn run() { Violation::of(\"hidden\"); }";
    let namesake = "mod unrelated { struct Violation { rule: &'static str } impl Violation { fn make() -> Self { Self { rule: \"namesake\" } } } pub fn run() { let _ = Violation::make(); } }";
    for source in [constructor, namesake] {
        assert_ast_refusal(
            &ast_scan(source),
            "unsupported Self constructor in a Violation impl",
        );
    }
    for (source, ending) in [
        (
            "impl T for Failure { type Error = Self; fn f() { Self::Error::Violation(0, \"alias\"); } }",
            "renames Failure or imports its variants",
        ),
        (
            "impl T for Failure { fn f() { <<Self as T>::Error>::Violation(0, \"hidden\"); } }",
            "unsupported Violation path",
        ),
        (
            "macro_rules! raise { ($rule:literal) => { Self::Violation(0, $rule) }; }\nimpl Failure { fn f() { raise!(\"hidden\"); } }",
            "opaque raise can hide a rule sink",
        ),
        (
            "macro_rules! alias { () => { type Hidden = (Violation); } }\nalias!();\npub fn run() { Hidden { rule: \"hidden\" }; }",
            "opaque alias can hide a rule sink",
        ),
        (
            "macro_rules! alias { () => { type Hidden = Violation<'static>; } }\nalias!();\npub fn run() { Hidden { rule: \"hidden\" }; }",
            "opaque alias can hide a rule sink",
        ),
        (
            "macro_rules! alias { ($($t:tt)*) => { $($t)*; } }\nalias!(type Hidden = Violation);\npub fn run() { Hidden { rule: \"hidden\" }; }",
            "opaque alias can hide a rule sink",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with(ending)),
            "{source}: {report:?}"
        );
    }
    // A macro definition's `Self::$variant` names the expansion's own type.
    let variants = "macro_rules! kinds { ($first:ident $(, $kind:ident)*) => { const ALL: [Self; 1] = [Self::$first]; } }";
    assert_ast_rules(ast_scan(variants), &[]);
}

/// A block's own type is private to the block, so a path through it names
/// the block's item and leaves the module's type of that name its own
/// callers. A block's glob import stands nearer than the module's items, so
/// beside one a module constant is no sure reading: a possible declaration
/// of the glob's module and a glob of a module outside the scan each fail
/// the scan.
#[test]
fn block_types_and_block_globs_stand_nearer_than_the_module() {
    let module = "struct S;\nimpl S { fn send(rule: &'static str) { Failure::Violation(0, rule); } }\npub fn other() { S::send(\"module\"); }";
    for block in [
        "pub fn run() { struct S; impl S { fn send(_: &'static str) {} } S::send(\"real\"); }",
        "pub fn run() { enum S { A } impl S { fn send(_: &'static str) {} } fn inner() { S::send(\"real\"); } inner(); }",
    ] {
        assert_ast_rules(ast_scan(&format!("{module}\n{block}")), &["module"]);
    }
    for (source, ending) in [
        (
            "const RULE_TEXT: &str = \"cataloged\";\nmod other { declare!(RULE_TEXT); }\npub fn run() { use other::*; Failure::Violation(0, RULE_TEXT); }",
            "opaque declare can declare rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"cataloged\";\npub fn run() { use ::outside::*; Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"cataloged\";\npub fn run() { use outside::*; Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        assert_ast_refusal(&ast_scan(source), ending);
    }
}

/// A block import names its own target over an outer block's module of
/// the same name, and a nearer glob or an undecided `cfg` leaves the
/// qualifier's module undetermined, so each read fails the scan.
#[test]
fn a_qualified_read_takes_the_nearest_binding_of_its_first_segment() {
    let provider = (
        "provider.rs",
        "pub mod m { pub const RULE_TEXT: &str = \"actual\"; }",
    );
    for (source, ending) in [
        (
            "mod other { pub const RULE_TEXT: &str = \"uncataloged\"; }\npub fn run() { mod m { pub const RULE_TEXT: &str = \"cataloged\"; } { use self::other as m; Failure::Violation(0, m::RULE_TEXT); } }",
            "a block item can rebind the module of the rule path",
        ),
        (
            "mod m { pub const RULE_TEXT: &str = \"actual\"; }\npub fn run() { #[cfg(unix)] mod m { pub const RULE_TEXT: &str = \"decoy\"; } Failure::Violation(0, m::RULE_TEXT); }",
            "no string constant RULE_TEXT",
        ),
        (
            "pub fn run() { mod m { pub const RULE_TEXT: &str = \"decoy\"; } { use crate::provider::*; Failure::Violation(0, m::RULE_TEXT); } }",
            "no string constant RULE_TEXT",
        ),
    ] {
        assert_ast_refusal(
            &ast_fixture(&[("fixture.rs", source), provider], false).scan(),
            ending,
        );
    }
    let block = "pub fn run() { mod m { pub const RULE_TEXT: &str = \"cataloged\"; } { Failure::Violation(0, m::RULE_TEXT); } }";
    assert_ast_rules(ast_scan(block), &["cataloged"]);
}

/// The scanner refuses a rule in `inner` when an enclosing block's glob
/// import can rebind the module, constant or function that identifies the
/// rule.
#[test]
fn a_nested_function_reads_a_block_glob_nearer_than_an_outer_block_item() {
    let provider = (
        "provider.rs",
        "pub mod m { pub const RULE_TEXT: &str = \"actual\"; }",
    );
    for (source, ending) in [
        (
            "pub fn run() { mod m { pub const RULE_TEXT: &str = \"decoy\"; } { use crate::provider::*; fn inner() { Failure::Violation(0, m::RULE_TEXT); } } }",
            "no string constant RULE_TEXT",
        ),
        (
            "mod other { pub const RULE_TEXT: &str = \"actual\"; }\npub fn run() { const RULE_TEXT: &str = \"decoy\"; { use other::*; fn inner() { Failure::Violation(0, RULE_TEXT); } } }",
            "a block glob import can rebind the rule",
        ),
        (
            "fn send(rule: &'static str) { Failure::Violation(0, rule); }\npub fn run() { fn send(_: &'static str) {} { use crate::*; fn inner() { send(\"actual\"); } } }",
            "send may name a block import",
        ),
    ] {
        assert_ast_refusal(
            &ast_fixture(&[("fixture.rs", source), provider], false).scan(),
            ending,
        );
    }
    let outer = "pub fn run() { const RULE_TEXT: &str = \"outer\"; { fn inner() { Failure::Violation(0, RULE_TEXT); } } }";
    assert_ast_rules(ast_scan(outer), &["outer"]);
}

/// A statement macro can declare a rule-named constant or a module in its
/// block, and a block glob can shadow an enclosing scope's binding or
/// import a re-exported `RULE_TEXT`. The scan rejects references that may
/// resolve through a statement macro or block glob, and the glob block's
/// own constant takes precedence over the glob import.
#[test]
fn block_macros_and_block_globs_stand_over_enclosing_bindings() {
    let definition =
        "macro_rules! declare { ($name:ident) => { const $name: &str = \"uncataloged\"; }; }\n";
    for (source, ending) in [
        (
            format!("{definition}pub fn raise() {{ const RULE_TEXT: &str = \"cataloged\"; {{ declare!(RULE_TEXT); Failure::Violation(0, RULE_TEXT); }} }}"),
            "unsupported named rule source",
        ),
        (
            "pub fn raise() { const RULE_TEXT: &str = \"cataloged\"; { wrap! { const RULE_TEXT: &str = \"uncataloged\"; } Failure::Violation(0, RULE_TEXT); } }".to_owned(),
            "unsupported named rule source",
        ),
        (
            "mod provider { pub const RULE_TEXT: &str = \"decoy\"; }\npub fn run() { wrap! { mod provider { pub const RULE_TEXT: &str = \"actual\"; } } Failure::Violation(0, provider::RULE_TEXT); }".to_owned(),
            "no string constant RULE_TEXT",
        ),
        (
            "mod other { pub const RULE_TEXT: &str = \"actual\"; }\npub fn run() { const RULE_TEXT: &str = \"decoy\"; { use other::*; Failure::Violation(0, RULE_TEXT); } }".to_owned(),
            "a block glob import can rebind the rule",
        ),
        (
            "const RULE_TEXT: &str = \"own\";\nmod third { pub const RULE_TEXT: &str = \"third\"; }\nmod other { pub use super::third::RULE_TEXT; }\npub fn run() { use other::*; Failure::Violation(0, RULE_TEXT); }".to_owned(),
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"own\";\nmod third { pub const RULE_TEXT: &str = \"third\"; }\nmod other { pub use super::third::*; }\npub fn run() { use other::*; Failure::Violation(0, RULE_TEXT); }".to_owned(),
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        assert_ast_refusal(&ast_scan(&source), ending);
    }
    let own = "mod other { pub const RULE_TEXT: &str = \"other\"; }\npub fn run() { { use other::*; const RULE_TEXT: &str = \"own block\"; Failure::Violation(0, RULE_TEXT); } }";
    assert_ast_rules(ast_scan(own), &["own block"]);
    let provider = (
        "provider.rs",
        "pub const RULE_TEXT: &str = \"provider\";\npub fn send(_: &str) {}",
    );
    for (source, ending) in [
        (
            "const RULE_TEXT: &str = \"module\";\npub fn run() { pass! { use crate::provider::*; } Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"module\";\npub fn run() { pass! { [tag] use crate::provider::*; } Failure::Violation(0, RULE_TEXT); }",
            "cannot resolve glob-imported rule constant RULE_TEXT",
        ),
        (
            "fn send(rule: &'static str) { Failure::Violation(0, rule); }\npub fn run() { pass! { use crate::provider::*; } send(\"decoy\"); }",
            "a block glob import can rebind send",
        ),
    ] {
        assert_ast_refusal(
            &ast_fixture(&[("fixture.rs", source), provider], false).scan(),
            ending,
        );
    }
    let module = "const RULE_TEXT: &str = \"module\";\npass! { use crate::provider::*; }\npub fn run() { Failure::Violation(0, RULE_TEXT); }";
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", module), provider], false).scan(),
        &["module"],
    );
}

/// A file under `bin/` that no declaration owns is a binary's crate root,
/// so its `crate::` path names none of the library's items. A forwarding
/// entry names one function, so a second function it matches fails the
/// scan.
#[test]
fn binary_roots_and_forwarding_entries_name_one_item() {
    let library = ("lib.rs", "pub const RULE_TEXT: &str = \"library\";");
    let tool = (
        "bin/tool.rs",
        "const RULE_TEXT: &str = \"tool\";\nfn main() { Failure::Violation(0, crate::RULE_TEXT); }",
    );
    assert_ast_refusal(
        &ast_fixture(&[library, tool], false).scan(),
        "no string constant RULE_TEXT",
    );
    let module = |rule: &str| {
        format!(
            "mod inner {{ pub fn binding_rule() -> Option<&'static str> {{ Some(\"{rule}\") }} pub fn check() {{ if let Some(rule) = binding_rule() {{ Failure::Violation(0, rule); }} }} }} inner::check();"
        )
    };
    let source = format!(
        "pub fn first() {{ {} }}\npub fn second() {{ {} }}",
        module("cataloged"),
        module("uncataloged")
    );
    let report = ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan();
    assert!(
        report.failures.iter().any(|failure| failure
            .ends_with("the forwarding entry for rule in check names more than one function")),
        "{report:?}"
    );
}

/// In `bin/tool.rs`, `crate::rules::send` resolves to the binary's
/// `send`, so the scan attributes only `"actual"` to the library's helper.
#[test]
fn a_binary_root_import_names_the_binary_item() {
    let library = (
        "lib.rs",
        "mod rules { fn send(rule: &'static str) { Failure::Violation(0, rule); } pub fn run() { send(\"actual\"); } }",
    );
    let tool = (
        "bin/tool.rs",
        "mod rules { pub(super) fn send(_: &str) {} }\nuse crate::rules::send;\nfn main() { send(\"decoy\"); }",
    );
    assert_ast_rules(ast_fixture(&[library, tool], false).scan(), &["actual"]);
}

#[test]
fn a_receiver_call_reaches_its_typed_helper() {
    let types = "struct A; struct B;\nimpl A { fn emit(&self, rule: &'static str) { Failure::Violation(0, rule); } pub fn own(&self) { self.emit(\"own\"); } }\nimpl B { fn emit(&self, _: &'static str) {} }\n";
    for (body, rules) in [
        (
            "pub fn run(a: &A) { a.emit(\"typed\"); }",
            &["own", "typed"][..],
        ),
        (
            "pub fn run(a: &mut A) { let b: &A = a; b.emit(\"let\"); }",
            &["own", "let"][..],
        ),
    ] {
        assert_ast_rules(ast_scan(&format!("{types}{body}")), rules);
    }
    for body in [
        "pub fn run() { B.emit(\"decoy\"); }",
        "pub fn run(a: &A) { let a = pick(); a.emit(\"shadowed\"); }",
        "pub fn run(a: &A) { for a in all() { a.emit(\"loop\"); } }",
        "pub fn run() { let b: &B = &B; let b: &A = { b.emit(\"init\"); &A }; }",
    ] {
        let report = ast_scan(&format!("{types}{body}"));
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with("emit may name another type's method")),
            "{body}: {report:?}"
        );
    }
}

/// The library's `stringify!` quotes its tokens, so a `mod` it writes
/// counts as string content; the scan treats `wrap!(mod hidden)` as a
/// possible route to `hidden.rs`.
#[test]
fn a_quoted_module_keeps_no_disabled_file_live() {
    let hidden = (
        "hidden.rs",
        "pub fn run() { Failure::Violation(0, \"hidden\"); }",
    );
    for quote in [
        "pub fn note() { let _ = ::core::stringify!(mod hidden); }",
        "pub fn note() { let _ = stringify!(mod hidden;); }",
        "const NOTE: &str = ::core::stringify!(mod hidden);",
    ] {
        let root = format!("#[cfg(any())] mod hidden;\n{quote}");
        assert_ast_rules(ast_fixture(&[("lib.rs", &root), hidden], false).scan(), &[]);
    }
    let root = "#[cfg(any())] mod hidden;\nwrap!(mod hidden);";
    assert_ast_rules(
        ast_fixture(&[("lib.rs", root), hidden], false).scan(),
        &["hidden"],
    );
}

/// The scan refuses a bare `send` call inside the block of a glob import,
/// since the glob can rebind `send` over the module's or an outer block's
/// function. The scan credits a bare `send` call outside the importing
/// block or beside a module-scope glob, and a method call `s.send(..)`.
#[test]
fn a_block_glob_import_can_rebind_a_helper_call() {
    let other = ("other.rs", "pub fn send(_: &str) {}");
    for source in [
        "mod other { pub fn send(_: &str) {} }\nfn run() { fn send(rule: &str) { Violation { rule }; } { use other::*; send(\"decoy\"); } }",
        "fn run() { fn send(rule: &str) { Violation { rule }; } { use other::*; send(\"decoy\"); } }",
        "fn send(rule: &str) { Violation { rule }; }\nfn run() { use other::*; send(\"decoy\"); }",
        "fn send(rule: &str) { Violation { rule }; }\nfn run() { { use other::*; send(\"decoy\"); } }",
    ] {
        assert_ast_refusal(&ast_scan(source), "a block glob import can rebind send");
    }
    let lib = "mod other;\nfn run() { fn send(rule: &str) { Violation { rule }; } { use other::*; send(\"decoy\"); } }";
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", lib), other], false).scan(),
        "a block glob import can rebind send",
    );
    for source in [
        "fn send(rule: &str) { Violation { rule }; }\nfn run() { { use other::*; } send(\"module\"); }",
        "use other::*;\nfn send(rule: &str) { Violation { rule }; }\nfn run() { send(\"module\"); }",
        "struct S;\nimpl S { fn send(&self, rule: &'static str) { Violation { rule }; } }\nfn run(s: S) { use other::*; s.send(\"module\"); }",
    ] {
        assert_ast_rules(ast_scan(source), &["module"]);
    }
}

/// The scan refuses a bare `send` call when `send` may name a block
/// import. The scan refuses to resolve `RULE_TEXT` to another file's
/// constant when `wrap!` input contains a `use` that can bind `RULE_TEXT`.
/// The scan matches `"actual"` to `rule` after `#[cfg(any())]` removes
/// `extra` from the parameter list.
#[test]
fn prefix_free_imports_macro_input_imports_and_removed_parameters_read_as_rust_does() {
    for source in [
        "fn outer() { fn send(rule: &str) { Violation { rule }; } { use send; send(\"x\"); } }",
        "fn outer() { fn send(rule: &str) { Violation { rule }; } { use send as send; send(\"x\"); } }",
        "fn outer() { fn send(rule: &str) { Violation { rule }; } fn inner() { use send; send(\"x\"); } }",
    ] {
        assert_ast_refusal(&ast_scan(source), "send may name a block import");
    }
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    for source in [
        "fn run() { wrap! { use other::RULE_TEXT; } Failure::Violation(0, RULE_TEXT); }",
        "fn run() { wrap! { use other::RULE_TEXT as RULE_TEXT; } Failure::Violation(0, RULE_TEXT); }",
        "fn run() { wrap!([tag] use other::RULE_TEXT;); Failure::Violation(0, RULE_TEXT); }",
        "fn run() { wrap!([tag] use other::DEFAULT as RULE_TEXT;); Failure::Violation(0, RULE_TEXT); }",
    ] {
        assert_ast_refusal(
            &ast_fixture(&[("fixture.rs", source), remote], false).scan(),
            "opaque wrap can declare rule constant RULE_TEXT",
        );
    }
    for source in [
        "fn send(rule: &str, #[cfg(any())] extra: u8) { Failure::Violation(0, rule); }\npub fn run() { send(\"actual\"); }",
        "fn send(#[cfg(any())] extra: u8, rule: &str) { Failure::Violation(0, rule); }\npub fn run() { send(\"actual\"); }",
    ] {
        assert_ast_rules(ast_scan(source), &["actual"]);
    }
}

#[test]
fn a_disabled_module_drops_each_file_layout_it_names() {
    let root = ("lib.rs", "#[cfg(any())] mod off;");
    let flat = (
        "off.rs",
        "pub fn run() { Failure::Violation(0, \"flat\"); }",
    );
    let nested = (
        "off/mod.rs",
        "pub fn run() { Failure::Violation(0, \"nested\"); }",
    );
    assert_ast_rules(ast_fixture(&[root, flat, nested], false).scan(), &[]);
    let live = ("lib.rs", "mod off;");
    assert_ast_refusal(
        &ast_fixture(&[live, flat, nested], false).scan(),
        "ambiguous module file",
    );
}

#[test]
fn an_uninitialized_conditional_let_leaves_the_call_undetermined() {
    let source = "fn send(rule: &'static str) { Failure::Violation(0, rule); }\nfn ignore(_: &'static str) {}\npub fn run() { #[cfg(unix)] let send: fn(&'static str); #[cfg(unix)] { send = ignore; } send(\"actual\"); }";
    let report = ast_scan(source);
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("send may name a conditional binding")),
        "{report:?}"
    );
    let rule = "pub fn run() { #[cfg(unix)] let rule: &str; #[cfg(unix)] { rule = \"unix\"; } Violation { rule }; }";
    let report = ast_scan(rule);
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(!report.failures.is_empty(), "{report:?}");
}

#[test]
fn a_disabled_function_drops_the_module_files_it_declares() {
    let dead = (
        "dead.rs",
        "pub fn run() { Failure::Violation(0, \"dead rule\"); }",
    );
    for root in [
        "#[cfg(any())] fn unused() { #[path = \"dead.rs\"] mod dead; }",
        "#[cfg(any())] fn unused() { if true { #[path = \"dead.rs\"] mod dead; } }",
        "struct S;\n#[cfg(any())] impl S { fn unused() { #[path = \"dead.rs\"] mod dead; } }",
    ] {
        assert_ast_rules(ast_fixture(&[("lib.rs", root), dead], false).scan(), &[]);
    }
    for live in [
        "fn used() { #[path = \"dead.rs\"] mod dead; }",
        "fn used() { if true { #[path = \"dead.rs\"] mod dead; } }",
        "struct S;\nimpl S { fn used() { #[path = \"dead.rs\"] mod dead; } }",
    ] {
        assert_ast_rules(
            ast_fixture(&[("lib.rs", live), dead], false).scan(),
            &["dead rule"],
        );
    }
}

#[test]
fn a_binary_root_loads_its_child_modules_from_its_own_directory() {
    let child = "pub fn run() { Failure::Violation(0, \"uncataloged\"); }";
    for (root, file) in [
        ("bin/tool/main.rs", "bin/tool/child.rs"),
        ("bin/tool.rs", "bin/child.rs"),
    ] {
        let disabled = format!("#[cfg(any())] #[path = \"{file}\"] mod unused;");
        for prune in [false, true] {
            let sources = [
                ("lib.rs", disabled.as_str()),
                (root, "mod child;"),
                (file, child),
            ];
            assert_ast_rules(ast_fixture(&sources, prune).scan(), &["uncataloged"]);
        }
    }
    let owned = [
        (
            "lib.rs",
            "mod bin;\n#[cfg(any())] #[path = \"bin/tool/child.rs\"] mod unused;",
        ),
        ("bin.rs", "mod tool;"),
        ("bin/tool.rs", "mod child;"),
        ("bin/tool/child.rs", child),
    ];
    assert_ast_rules(ast_fixture(&owned, false).scan(), &["uncataloged"]);
    let both = "mod bin { mod tool { mod main; } }\n#[cfg(any())] #[path = \"bin/tool/child.rs\"] mod unused;";
    let dual = [
        ("lib.rs", both),
        ("bin/tool/main.rs", "mod child;"),
        ("bin/tool/child.rs", child),
    ];
    for prune in [false, true] {
        assert_ast_rules(ast_fixture(&dual, prune).scan(), &["uncataloged"]);
    }
    let two = [
        ("lib.rs", both),
        ("bin/tool/main.rs", "mod child;"),
        ("bin/tool/child.rs", child),
        ("bin/tool/main/child.rs", child),
    ];
    assert_ast_refusals(
        &ast_fixture(&two, false).scan(),
        &["bin/tool/main.rs:1:5: ambiguous module file"],
    );
}

#[test]
fn an_included_file_stands_in_its_invocation_module() {
    for (root, included, rule) in [
        (
            "const RULE_TEXT: &str = \"decoy\";\nmod outer { pub const RULE_TEXT: &str = \"actual\"; mod inner { ::core::include!(\"fragment.rs\"); } }",
            (
                "fragment.rs",
                "pub fn run() { Failure::Violation(0, super::RULE_TEXT); }",
            ),
            "actual",
        ),
        (
            "mod included { pub const RULE_TEXT: &str = \"decoy\"; }\nmod chosen { pub const RULE_TEXT: &str = \"actual\"; include!(\"included.rs\"); }",
            (
                "included.rs",
                "pub fn run() { Failure::Violation(0, self::RULE_TEXT); }",
            ),
            "actual",
        ),
        (
            "pub const RULE_TEXT: &str = \"root\";\ninclude!(\"part.rs\");",
            (
                "part.rs",
                "pub fn run() { Failure::Violation(0, crate::RULE_TEXT); }",
            ),
            "root",
        ),
    ] {
        assert_ast_rules(
            ast_fixture(&[("lib.rs", root), included], false).scan(),
            &[rule],
        );
    }
    let twice = "mod a { include!(\"part.rs\"); }\nmod b { include!(\"part.rs\"); }";
    let part = (
        "part.rs",
        "pub fn run() { Failure::Violation(0, \"part\"); }",
    );
    let report = ast_fixture(&[("lib.rs", twice), part], false).scan();
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("an included file stands in more than one module")),
        "{report:?}"
    );
}

#[test]
fn an_included_file_that_includes_or_declares_a_module_fails_the_scan() {
    let root = (
        "lib.rs",
        "mod first { pub const RULE_TEXT: &str = \"decoy\"; }\nmod chosen { pub const RULE_TEXT: &str = \"actual\"; include!(\"first.rs\"); }",
    );
    let second = (
        "second.rs",
        "pub fn run() { Failure::Violation(0, self::RULE_TEXT); }",
    );
    for (first, failure) in [
        (
            "include!(\"second.rs\");",
            "first.rs: an included file issues an include",
        ),
        (
            "mod second;",
            "first.rs: an included file declares an out-of-line module",
        ),
    ] {
        assert_ast_refusals(
            &ast_fixture(&[root, ("first.rs", first), second], false).scan(),
            &[failure],
        );
    }
}

/// The scan refuses a file that an external `mod` declaration and an
/// `include!` both name: each loads the file's items into its own module.
#[test]
fn a_file_that_a_module_declaration_and_an_include_both_name_fails_the_scan() {
    for (root, file, source) in [
        (
            "mod frag; mod other { pub const RULE_TEXT: &str = \"glob\"; } use other::*; include!(\"frag.rs\"); pub fn run() -> Failure { Failure::Violation(0, RULE_TEXT) }",
            "frag.rs",
            "pub const RULE_TEXT: &str = \"fragment\";",
        ),
        (
            "pub const RULE_TEXT: &str = \"root\";\nmod part;\nmod outer { pub const RULE_TEXT: &str = \"outer\"; mod inner { include!(\"part.rs\"); } }",
            "part.rs",
            "pub fn raise() { Failure::Violation(0, super::RULE_TEXT); }",
        ),
    ] {
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", root), (file, source)], false).scan(),
            &[&format!(
                "{file}: an included file stands in more than one module"
            )],
        );
    }
}

/// The scan refuses a file that two modules of one crate root include at
/// file scope: the crate builds the file's items in both modules.
#[test]
fn a_file_two_modules_of_one_crate_include_fails_the_scan() {
    let sources = [
        ("lib.rs", "mod a; mod b;"),
        (
            "a.rs",
            "include!(\"part.rs\"); pub fn run() { emit(\"uncataloged\"); }",
        ),
        ("b.rs", "include!(\"part.rs\");"),
        (
            "part.rs",
            "fn emit(rule: &'static str) { Failure::Violation(0, rule); }",
        ),
    ];
    for prune in [false, true] {
        assert_ast_refusals(
            &ast_fixture(&sources, prune).scan(),
            &["part.rs: an included file stands in more than one module"],
        );
    }
    let root = [
        ("lib.rs", "include!(\"mod.rs\"); mod x;"),
        (
            "x.rs",
            "include!(\"mod.rs\"); pub fn run() { emit(\"uncataloged\"); }",
        ),
        (
            "mod.rs",
            "fn emit(rule: &'static str) { Failure::Violation(0, rule); }",
        ),
    ];
    for prune in [false, true] {
        assert_ast_refusals(
            &ast_fixture(&root, prune).scan(),
            &["mod.rs: an included file stands in more than one module"],
        );
    }
}

#[test]
fn a_file_its_includers_place_under_labels_other_than_its_own_fails_the_scan() {
    let part = (
        "part.rs",
        "fn emit(rule: &'static str) { Failure::Violation(0, rule); }",
    );
    let a = (
        "a.rs",
        "include!(\"part.rs\"); pub fn run() { emit(\"uncataloged\"); }",
    );
    let b = ("b.rs", "include!(\"part.rs\");");
    for (file, sources) in [
        (
            "part.rs",
            vec![
                ("lib.rs", "include!(\"mod.rs\"); mod a;"),
                ("mod.rs", "mod b;"),
                a,
                b,
                part,
            ],
        ),
        (
            "part.rs",
            vec![("lib.rs", "mod a;"), ("main.rs", "mod b;"), a, b, part],
        ),
        (
            "part.rs",
            vec![
                (
                    "lib.rs",
                    "include!(\"part.rs\"); pub fn run() { emit(\"uncataloged\"); }",
                ),
                ("main.rs", "mod b;"),
                b,
                part,
            ],
        ),
        (
            "part.rs",
            vec![
                (
                    "one.rs",
                    "include!(\"part.rs\"); pub fn run() { emit(\"uncataloged\"); }",
                ),
                ("two.rs", "include!(\"part.rs\");"),
                part,
            ],
        ),
        (
            "mod.rs",
            vec![
                (
                    "lib.rs",
                    "fn emit(_: &'static str) {} include!(\"mod.rs\");",
                ),
                ("main.rs", "mod b;"),
                (
                    "b.rs",
                    "fn emit(rule: &'static str) { Failure::Violation(0, rule); } include!(\"mod.rs\");",
                ),
                ("mod.rs", "pub fn run() { emit(\"uncataloged\"); }"),
            ],
        ),
    ] {
        for prune in [false, true] {
            assert_ast_refusals(
                &ast_fixture(&sources, prune).scan(),
                &[&format!(
                    "{file}: an included file stands in more than one module"
                )],
            );
        }
    }
    let shared = [
        ("lib.rs", "include!(\"mod.rs\");"),
        ("unit.rs", "include!(\"mod.rs\");"),
        (
            "mod.rs",
            "fn emit(rule: &'static str) { Failure::Violation(0, rule); }\npub fn run() { emit(\"kept\"); }",
        ),
    ];
    assert_ast_rules(ast_fixture(&shared, false).scan(), &["kept"]);
}

/// The scan refuses a cross-file read of `crate::labels::RULE_TEXT` when a
/// macro invocation in the crate root, or a `macro_rules!` definition
/// invoked there, holds tokens that declare `mod labels` with
/// `const RULE_TEXT`. Such tokens in a sibling module declare that
/// sibling's child, so the read takes the constant of `labels`.
#[test]
fn a_macro_that_can_write_the_target_module_obstructs_a_qualified_read() {
    let consumer = (
        "consumer.rs",
        "pub fn run() { Failure::Violation(0, crate::labels::RULE_TEXT); }",
    );
    let definition = "macro_rules! alternate { () => { mod labels { pub const RULE_TEXT: &str = \"actual\"; } }; }";
    let decoy = "#[cfg(not(unix))] mod labels { pub const RULE_TEXT: &str = \"decoy\"; }";
    for (root, failure) in [
        (
            format!("{definition}\n#[cfg(unix)] alternate!();\n{decoy}\nmod consumer;"),
            "lib.rs:1:1: opaque alternate can declare rule constant RULE_TEXT",
        ),
        (
            format!("{definition}\nalternate!();\nmod consumer;"),
            "lib.rs:1:1: opaque alternate can declare rule constant RULE_TEXT",
        ),
        (
            format!(
                "#[macro_use] mod macros {{ {definition} }}\n#[cfg(unix)] alternate!();\n{decoy}\nmod consumer;"
            ),
            "lib.rs:1:27: opaque alternate can declare rule constant RULE_TEXT",
        ),
        (
            format!(
                "#[cfg(unix)] wrap! {{ mod labels {{ pub const RULE_TEXT: &str = \"actual\"; }} }}\n{decoy}\nmod consumer;"
            ),
            "lib.rs:1:45: opaque wrap can declare rule constant RULE_TEXT",
        ),
    ] {
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", &root), consumer], false).scan(),
            &[failure],
        );
    }
    let sibling = "mod other { wrap! { mod labels { pub const RULE_TEXT: &str = \"other\"; } } }\nmod labels { pub const RULE_TEXT: &str = \"kept\"; }\nmod consumer;";
    assert_ast_rules(
        ast_fixture(&[("lib.rs", sibling), consumer], false).scan(),
        &["kept"],
    );
}

#[test]
fn the_declarations_of_a_conditional_include_stand_in_some_builds_alone() {
    let fragment = ("frag.rs", "pub const RULE_TEXT: &str = \"fragment\";");
    let root = "#[cfg(unix)] include!(\"frag.rs\");\npub fn run() { Failure::Violation(0, self::RULE_TEXT); }";
    assert_ast_refusals(
        &ast_fixture(&[("lib.rs", root), fragment], false).scan(),
        &["lib.rs:2:16: conditional rule binding"],
    );
    let plain = "include!(\"frag.rs\");\npub fn run() { Failure::Violation(0, self::RULE_TEXT); }";
    assert_ast_rules(
        ast_fixture(&[("lib.rs", plain), fragment], false).scan(),
        &["fragment"],
    );
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }\nmod inner {\nuse super::*;\n#[cfg(unix)] include!(\"frag.rs\");\npub fn run() { send(\"hidden\"); }\n}";
    let shadow = ("frag.rs", "fn send(_: &'static str) {}");
    assert_ast_refusals(
        &ast_fixture(&[("lib.rs", helper), shadow], false).scan(),
        &["lib.rs:5:16: a conditional or macro-written function can rebind send"],
    );
}

/// The scan reports `chosen::RULE_TEXT` as ambiguous where a module
/// `chosen` under an undecided `cfg` stands beside a glob that imports
/// another `chosen`.
#[test]
fn a_conditional_module_ties_with_a_glob_module_of_its_name() {
    let root = "mod alternatives { pub mod chosen { pub const RULE_TEXT: &str = \"actual\"; } } use alternatives::*;\n#[cfg(unix)] pub fn run() -> Failure { Failure::Violation(0, chosen::RULE_TEXT) }";
    let decoy = "pub const RULE_TEXT: &str = \"decoy\";";
    for (declaration, files) in [
        (
            "#[cfg(not(unix))] mod chosen { include!(\"frag.rs\"); }",
            vec![("frag.rs", decoy)],
        ),
        (
            "#[cfg(not(unix))] include!(\"mod.rs\");",
            vec![
                ("mod.rs", "#[path = \"child.rs\"] mod chosen;"),
                ("child.rs", decoy),
            ],
        ),
        (
            "#[cfg(not(unix))] mod chosen { pub const RULE_TEXT: &str = \"decoy\"; }",
            Vec::new(),
        ),
    ] {
        let source = format!("{root}\n{declaration}");
        let mut sources = vec![("lib.rs", source.as_str())];
        sources.extend(files);
        assert_ast_refusals(
            &ast_fixture(&sources, false).scan(),
            &["lib.rs:2:40: ambiguous rule constant RULE_TEXT"],
        );
    }
    let globs = "mod alternatives { pub mod chosen { pub const RULE_TEXT: &str = \"actual\"; } } use alternatives::*;";
    let declaration = "#[cfg(not(unix))] mod chosen { include!(\"frag.rs\"); }";
    for (run, place) in [
        (
            "#[cfg(unix)] pub fn run() -> Failure { Failure::Violation(0, self::chosen::RULE_TEXT) }",
            "2:40",
        ),
        (
            "#[cfg(unix)] pub fn run() -> Failure { Failure::Violation(0, crate::chosen::RULE_TEXT) }",
            "2:40",
        ),
        (
            "#[cfg(unix)] mod child { pub fn run() -> Failure { Failure::Violation(0, super::chosen::RULE_TEXT) } }",
            "2:52",
        ),
        (
            "#[cfg(unix)] mod child { use super::chosen::RULE_TEXT; pub fn run() -> Failure { Failure::Violation(0, RULE_TEXT) } }",
            "2:82",
        ),
    ] {
        let source = format!("{globs}\n{run}\n{declaration}");
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", source.as_str()), ("frag.rs", decoy)], false).scan(),
            &[&format!(
                "lib.rs:{place}: ambiguous rule constant RULE_TEXT"
            )],
        );
    }
}

#[test]
fn a_conditional_module_ties_with_a_named_import_of_its_name() {
    let actual = "mod alternatives { pub mod chosen { pub const RULE_TEXT: &str = \"actual\"; } }";
    let decoy = "#[cfg(not(unix))] pub mod chosen { pub const RULE_TEXT: &str = \"decoy\"; }";
    let import = "#[cfg(unix)] pub use super::alternatives::chosen;";
    let written = "pick!(use super::alternatives::chosen;);";
    for read in [
        "use m::chosen::RULE_TEXT;\npub fn run() -> Failure { Failure::Violation(0, RULE_TEXT) }",
        "pub fn run() -> Failure { Failure::Violation(0, m::chosen::RULE_TEXT) }",
    ] {
        let macro_import = format!("{actual}\nmod m {{ {written} {decoy} }}\n{read}");
        assert_ast_refusal(
            &ast_fixture(&[("lib.rs", macro_import.as_str())], false).scan(),
            "conditional rule binding",
        );
        let source = format!("{actual}\nmod m {{ {import} {decoy} }}\n{read}");
        for prune in [false, true] {
            assert_ast_refusal(
                &ast_fixture(&[("lib.rs", source.as_str())], prune).scan(),
                "ambiguous rule constant RULE_TEXT",
            );
        }
        let alone = format!("{actual}\nmod m {{ {decoy} }}\n{read}");
        assert_ast_refusal(
            &ast_fixture(&[("lib.rs", alone.as_str())], false).scan(),
            "conditional rule binding",
        );
    }
    let helper = format!(
        "mod alternatives {{ pub mod chosen {{ fn send(rule: &'static str) {{ Failure::Violation(0, rule); }} pub fn run() {{ crate::m::chosen::send(\"uncataloged\"); }} }} }}\nmod m {{ {import} #[cfg(not(unix))] pub mod chosen {{ pub fn send(_: &'static str) {{}} }} }}"
    );
    assert_ast_refusal(
        &ast_fixture(&[("lib.rs", helper.as_str())], false).scan(),
        "cannot resolve helper path crate::m::chosen::send",
    );
}

#[test]
fn a_constant_another_file_of_the_module_declares_ties_every_other_reading() {
    let fragment = ("frag.rs", "const RULE_TEXT: &str = \"fragment\";");
    for (root, failure) in [
        (
            "mod other { pub const RULE_TEXT: &str = \"glob\"; }\nuse other::*;\ninclude!(\"frag.rs\");\npub fn run() { Failure::Violation(0, RULE_TEXT); }",
            "lib.rs:4:16: ambiguous rule constant RULE_TEXT",
        ),
        (
            "const RULE_TEXT: &str = \"own\";\ninclude!(\"frag.rs\");\npub fn run() { Failure::Violation(0, self::RULE_TEXT); }",
            "lib.rs:3:16: ambiguous rule constant RULE_TEXT",
        ),
    ] {
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", root), fragment], false).scan(),
            &[failure],
        );
    }
    for (root, module, place) in [
        (
            "#[cfg(unix)] mod chosen { pub const RULE_TEXT: &str = \"unix\"; }\ninclude!(\"frag.rs\");\npub fn run() -> Failure { Failure::Violation(0, chosen::RULE_TEXT) }",
            "#[cfg(not(unix))] mod chosen { pub const RULE_TEXT: &str = \"other\"; }",
            "3:27",
        ),
        (
            "#[cfg(not(unix))] mod chosen { pub const RULE_TEXT: &str = \"decoy\"; }\npub fn run() -> Failure { Failure::Violation(0, chosen::RULE_TEXT) }\n#[cfg(unix)] include!(\"frag.rs\");",
            "mod chosen { pub const RULE_TEXT: &str = \"actual\"; }",
            "2:27",
        ),
        (
            "#[cfg(not(unix))] mod chosen { pub const RULE_TEXT: &str = \"decoy\"; }\npub fn run() -> Failure { Failure::Violation(0, chosen::RULE_TEXT) }\ninclude!(\"frag.rs\");",
            "#[cfg(unix)] mod chosen { pub const RULE_TEXT: &str = \"actual\"; }",
            "2:27",
        ),
    ] {
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", root), ("frag.rs", module)], false).scan(),
            &[&format!(
                "lib.rs:{place}: ambiguous rule constant RULE_TEXT"
            )],
        );
    }
    let root = "mod m {\npub const RULE_TEXT: &str = \"own\";\ninclude!(\"frag.rs\");\npub fn run() { Failure::Violation(0, RULE_TEXT); }\n}";
    let opaque = ("frag.rs", "wrap! { const RULE_TEXT: &str = \"hidden\"; }");
    assert_ast_refusals(
        &ast_fixture(&[("lib.rs", root), opaque], false).scan(),
        &["frag.rs:1:15: opaque wrap can declare rule constant RULE_TEXT"],
    );
    let constants = [("SAVED".into(), "actual rule".into())];
    let history = (
        "net/world_tests/histories/check.rs",
        "include!(\"part.rs\");\nfn judge(first: &FirstFailure) { first.record(Failure::Violation(0, SAVED)); }",
    );
    let part = (
        "net/world_tests/histories/part.rs",
        "const SAVED: &str = \"other rule\";",
    );
    let corpus = ast_fixture(&[history, part], false);
    assert!(!corpus.writes(
        |path| path.starts_with("net/world_tests/histories"),
        "actual rule",
        &constants
    ));
}

#[test]
fn an_import_another_file_of_the_module_holds_fails_a_bare_read() {
    let fragment = (
        "frag.rs",
        "pub fn run() { Failure::Violation(0, RULE_TEXT); }",
    );
    for (import, failure) in [
        (
            "use external::RULE_TEXT;",
            "frag.rs:1:16: cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            "#[cfg(unix)] use external::RULE_TEXT;",
            "frag.rs:1:16: cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            "use external::*;",
            "frag.rs:1:16: cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        let root = format!(
            "{import}\nmod m {{ pub const RULE_TEXT: &str = \"decoy\"; }}\ninclude!(\"frag.rs\");"
        );
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", &root), fragment], false).scan(),
            &[failure],
        );
    }
    let root = "fn send(rule: &'static str) { Failure::Violation(0, rule); }\nmod inner {\nuse crate::other::send;\ninclude!(\"frag.rs\");\n}\nmod other { pub fn send(_: &'static str) {} }";
    let caller = (
        "frag.rs",
        "use super::*;\npub fn run() { send(\"hidden\"); }",
    );
    assert_ast_refusals(
        &ast_fixture(&[("lib.rs", root), caller], false).scan(),
        &["frag.rs:2:16: an import can rebind send"],
    );
}

/// A fragment that two crate roots include reads `self::RULE_TEXT` and
/// `crate::RULE_TEXT` in each includer's module, so an import of the name
/// or a glob in one includer fails the read as it fails a bare read.
#[test]
fn an_import_another_file_of_the_module_holds_fails_a_read_of_its_own_module() {
    let library = (
        "lib.rs",
        "pub const RULE_TEXT: &str = \"library\";\ninclude!(\"shared.rs\");",
    );
    for (import, read, failure) in [
        (
            "use other::RULE_TEXT;",
            "self::RULE_TEXT",
            "shared.rs:1:16: cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            "use other::RULE_TEXT;",
            "crate::RULE_TEXT",
            "shared.rs:1:16: cannot resolve imported rule constant RULE_TEXT",
        ),
        (
            "use other::*;",
            "self::RULE_TEXT",
            "shared.rs:1:16: cannot resolve glob-imported rule constant RULE_TEXT",
        ),
    ] {
        let tool = format!(
            "mod other {{ pub const RULE_TEXT: &str = \"other\"; }}\n{import}\ninclude!(\"shared.rs\");"
        );
        let shared = format!("pub fn run() {{ Failure::Violation(0, {read}); }}");
        assert_ast_refusals(
            &ast_fixture(
                &[library, ("main.rs", &tool), ("shared.rs", &shared)],
                false,
            )
            .scan(),
            &[failure],
        );
    }
}

/// The scan reads a module-scope constant or import of `failover_unit.rs`
/// as a binding in scope at the `RULE_TEXT` read in the included `mod.rs`.
#[test]
fn an_includer_under_another_label_holds_a_constant_or_import_beside_the_read() {
    let shared = (
        "mod.rs",
        "mod m { pub const RULE_TEXT: &str = \"decoy\"; } use m::*; pub fn run() -> Failure { Failure::Violation(0, RULE_TEXT) }",
    );
    let library = ("lib.rs", "::core::include!(\"mod.rs\");");
    for (item, failure) in [
        (
            "const RULE_TEXT: &str = \"unit\";",
            "mod.rs:1:84: ambiguous rule constant RULE_TEXT",
        ),
        (
            "use external::RULE_TEXT;",
            "mod.rs:1:84: cannot resolve imported rule constant RULE_TEXT",
        ),
    ] {
        let unit = format!("::core::include!(\"mod.rs\");\n{item}");
        assert_ast_refusals(
            &ast_fixture(&[shared, library, ("failover_unit.rs", &unit)], false).scan(),
            &[failure],
        );
    }
}

#[test]
fn a_qualified_helper_use_through_an_alias_of_another_file_of_the_module_fails_the_scan() {
    let free = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    let method =
        "struct S;\nimpl S { fn send(rule: &'static str) { Failure::Violation(0, rule); } }";
    for (root, fragment, failure) in [
        (
            format!("{free}\nmod inner {{ use crate as c; include!(\"frag.rs\"); }}"),
            "pub fn run() { c::send(\"hidden\"); }",
            "frag.rs:1:16: cannot resolve helper path c::send",
        ),
        (
            format!("{free}\nmod inner {{ use crate as c; include!(\"frag.rs\"); }}"),
            "pub fn run() { let f = c::send; }",
            "frag.rs:1:24: cannot resolve helper path c::send",
        ),
        (
            format!("{method}\nmod inner {{ use crate::S as T; include!(\"frag.rs\"); }}"),
            "pub fn run() { T::send(\"hidden\"); }",
            "frag.rs:1:16: cannot resolve helper path T::send",
        ),
        (
            format!("{method}\nmod inner {{ type T = crate::S; include!(\"frag.rs\"); }}"),
            "pub fn run() { T::send(\"hidden\"); }",
            "frag.rs:1:16: cannot resolve helper path T::send",
        ),
        (
            format!("{free}\nuse crate as via;\ninclude!(\"frag.rs\");"),
            "pub fn run() { via::send(\"missing\"); }",
            "frag.rs:1:16: cannot resolve helper path via::send",
        ),
        (
            format!(
                "mod m {{ {free} pub mod child {{ use crate::m as via; include!(\"frag.rs\"); }} }}"
            ),
            "pub fn run() { via::send(\"missing\"); }",
            "frag.rs:1:16: cannot resolve helper path via::send",
        ),
        (
            format!(
                "{free}\nmod inner {{ include!(\"frag.rs\"); pub fn run() {{ c::send(\"hidden\"); }} }}"
            ),
            "use crate as c;",
            "lib.rs:2:49: cannot resolve helper path c::send",
        ),
    ] {
        assert_ast_refusals(
            &ast_fixture(&[("lib.rs", &root), ("frag.rs", fragment)], false).scan(),
            &[failure],
        );
    }
    let root = format!("{free}\nmod inner {{ use crate as c; include!(\"frag.rs\"); }}");
    let spelled = ("frag.rs", "pub fn run() { crate::send(\"kept\"); }");
    assert_ast_rules(
        ast_fixture(&[("lib.rs", &root), spelled], false).scan(),
        &["kept"],
    );
}

#[test]
fn an_include_cycle_fails_the_scan() {
    let root = (
        "lib.rs",
        "#[cfg(any())] mod hidden;\n#[cfg(any())] mod first;",
    );
    let hidden = (
        "hidden.rs",
        "::core::include!(\"hidden.rs\");\npub fn run() { Failure::Violation(0, \"hidden\"); }",
    );
    let first = (
        "first.rs",
        "::core::include!(\"second.rs\");\npub fn run() { Failure::Violation(0, \"first\"); }",
    );
    let second = ("second.rs", "::core::include!(\"first.rs\");");
    let report = ast_fixture(&[root, hidden, first, second], false).scan();
    for path in ["first.rs", "hidden.rs", "second.rs"] {
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure
                    .ends_with(&format!("{path}: an include! cycle reaches the file"))),
            "{report:?}"
        );
    }
}

#[test]
fn a_deeply_nested_source_fails_the_scan_before_parsing() {
    let depth = 100_000;
    let source = format!(
        "pub fn run() {{ Failure::Violation(0, \"deep\"); let _ = {}{}; }}",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    assert_ast_refusal(
        &ast_scan(&source),
        "source nests delimiters deeper than 128",
    );
    let shallow = format!(
        "pub fn run() {{ Failure::Violation(0, \"shallow\"); let _ = {}{}; }}",
        "(".repeat(100),
        ")".repeat(100)
    );
    assert_ast_rules(ast_scan(&shallow), &["shallow"]);
}

#[test]
fn a_dead_module_whose_path_the_scan_cannot_read_fails_the_scan() {
    let raise = "pub fn raise() { Failure::Violation(0, \"legacy\"); }";
    for (root, reason) in [
        (
            "#[cfg(any())] #[cfg_attr(feature = \"x\", path = \"legacy_impl.rs\")] mod legacy;",
            "conditional module path",
        ),
        (
            "#![cfg(any())]\n#[cfg_attr(feature = \"x\", path = \"legacy_impl.rs\")] mod legacy;",
            "conditional module path",
        ),
        (
            "#[cfg(any())] #[path = \"legacy.rs\"] #[path = \"legacy_impl.rs\"] mod legacy;",
            "duplicate module path",
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", root), ("legacy_impl.rs", raise)], true).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with(reason)),
            "{root}: {report:?}"
        );
    }
    let dead = "#[cfg(any())] #[path = \"legacy_impl.rs\"] mod legacy;";
    assert_ast_rules(
        ast_fixture(&[("lib.rs", dead), ("legacy_impl.rs", raise)], true).scan(),
        &[],
    );
}

/// A macro's expansion decides which attributes its input keeps and where
/// the input's modules stand, so an external `mod` that the scan cannot
/// place under a label fails the scan beside a known-false declaration of
/// the same name.
#[test]
fn a_module_of_macro_input_the_scan_cannot_place_fails_the_scan() {
    let child = (
        "child.rs",
        "pub fn raise() { Failure::Violation(0, \"child\"); }",
    );
    for (input, alone) in [
        (
            "wrap! { #[cfg(any())] mod child; }",
            "lib.rs:1:27: opaque wrap can hide a module declaration",
        ),
        (
            "wrap! { mod wrapper { mod child; } }",
            "lib.rs:1:27: opaque wrap can hide a module declaration",
        ),
        (
            "wrap! { mod wrapper { inner!(+ mod child); } }",
            "lib.rs:1:23: opaque inner can hide a module declaration",
        ),
    ] {
        let report = ast_fixture(&[("lib.rs", input), child], true).scan();
        assert_eq!(report.failures, [alone], "{input}");
        let root = format!("#[cfg(any())] mod child;\n{input}");
        let report = ast_fixture(&[("lib.rs", &root), child], true).scan();
        assert_ast_refusals(
            &report,
            &["lib.rs:1:19: opaque wrap can hide a module declaration"],
        );
    }
    let dead = ast_fixture(&[("lib.rs", "#[cfg(any())] mod child;"), child], true).scan();
    assert_ast_rules(dead, &[]);
}

/// A known-false part of a macro's input can reach the expansion, so a
/// rule sink there fails the scan and its literal earns no credit.
#[test]
fn a_known_false_sink_of_macro_input_fails_the_scan() {
    for input in [
        "strip! { #[cfg(any())] fn run() { Failure::Violation(0, \"missed\"); } }",
        "strip! { fn run() { #[cfg(any())] Failure::Violation(0, \"missed\"); } }",
        "strip! { fn run() { #[cfg(any())] let _ = Failure::Violation(0, \"missed\"); } }",
        "strip! { fn run() { #[cfg(any())] emit!(Failure::Violation(0, \"missed\")); } }",
        "strip! { fn run() { let _ = Violation { #[cfg(any())] rule: \"missed\" }; } }",
        "strip! { fn run(k: u8) { match k { #[cfg(any())] _ => Failure::Violation(0, \"missed\"), _ => {} } } }",
        "strip! { fn run() -> u8 { #[cfg(any())] { Failure::Violation(0, \"missed\") } } }",
    ] {
        assert_refusal_includes(&ast_scan(input), "opaque strip can hide a rule sink");
    }
    assert_ast_rules(
        ast_scan("fn run() { #[cfg(any())] Failure::Violation(0, \"missed\"); }"),
        &[],
    );
}

/// A macro of a known-false part of a macro's input can declare each
/// rule-named word it writes, so a bare read of the word in the
/// invocation's block fails the scan.
#[test]
fn a_known_false_macro_of_macro_input_declares_its_words() {
    let module = "const RULE_TEXT: &str = \"decoy\";\nmod provider { pub const RULE_TEXT: &str = \"provided\"; }";
    for nested in [
        "#[cfg(any())] declare!(RULE_TEXT);",
        "#[cfg(any())] inner!([tag] use crate::provider::RULE_TEXT;);",
        "#[cfg(any())] inner!([tag] use crate::provider::OTHER as RULE_TEXT;);",
        "declare!(RULE_TEXT);",
    ] {
        let source = format!(
            "{module}\npub fn raise() {{ lift! {{ {nested} }} Failure::Violation(0, RULE_TEXT); }}"
        );
        assert_refusal_includes(&ast_scan(&source), "can declare rule constant RULE_TEXT");
    }
    let disjoint = format!(
        "{module}\npub fn other() {{ lift! {{ #[cfg(any())] declare!(RULE_TEXT); }} }}\npub fn raise() {{ Failure::Violation(0, RULE_TEXT); }}"
    );
    assert_ast_rules(ast_scan(&disjoint), &["decoy"]);
}

/// A declaration or an import in a block of a macro's parsed input stands
/// in that block beside the invocation's, so a read or a call of its name
/// in the block fails the scan where the module declares its own item.
#[test]
fn a_declaration_in_a_block_of_macro_input_obstructs_its_block() {
    let module =
        "const RULE_TEXT: &str = \"own\";\nmod other { pub const RULE_TEXT: &str = \"other\"; }";
    for (body, reason) in [
        (
            "declare!(const RULE_TEXT: &str = \"hidden\";);",
            "can declare rule constant RULE_TEXT",
        ),
        (
            "inner! { const RULE_TEXT: &str = \"hidden\"; }",
            "can declare rule constant RULE_TEXT",
        ),
        ("use other::RULE_TEXT;", "unsupported named rule source"),
        ("use other::*;", "conditional rule import RULE_TEXT"),
    ] {
        let source = format!(
            "{module}\nwrap! {{ pub fn run() {{ {body} Failure::Violation(0, RULE_TEXT); }} }}"
        );
        assert_refusal_includes(&ast_scan(&source), reason);
    }
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }\nmod other { pub fn send(_: &str) {} }\nwrap! { pub fn run() { use other::send; send(\"decoy\"); } }";
    let report = ast_scan(helper);
    assert!(!report.rules.contains("decoy"), "{report:?}");
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("conditional import of send")),
        "{report:?}"
    );
    let other = format!(
        "{module}\nwrap! {{ fn inner() {{ declare!(const RULE_TEXT: &str = \"hidden\";); }} }}\npub fn run() {{ Failure::Violation(0, RULE_TEXT); }}"
    );
    assert_ast_rules(ast_scan(&other), &["own"]);
}

/// A private item of a macro's parsed input takes a pruning owner of its
/// own, so pruning drops the sinks of one the file never names again, and
/// a possible declaration in it stays with the invocation.
#[test]
fn a_private_item_of_macro_input_is_pruned_without_its_declarations() {
    let source = "macro_rules! discard { ($i:item) => {}; }\ndiscard! { mod spare { fn unused() { let _ = Failure::Violation(0, \"decoy\"); } } }";
    assert_ast_rules(ast_fixture(&[("lib.rs", source)], true).scan(), &[]);
    let called =
        "wrap! { fn helper() { Failure::Violation(0, \"kept\"); } }\npub fn run() { helper(); }";
    assert_ast_rules(ast_fixture(&[("lib.rs", called)], true).scan(), &["kept"]);
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    let hidden = "hoist! { mod spare { fn unused() { static RULE_TEXT: &str = \"x\"; } } }\npub fn raise() { Failure::Violation(0, RULE_TEXT); }";
    assert_refusal_includes(
        &ast_fixture(&[("fixture.rs", hidden), remote], true).scan(),
        "opaque hoist can declare rule constant RULE_TEXT",
    );
}

/// An item-position macro's words stand as possible items beside the
/// words of its nested macros.
#[test]
fn an_item_macro_keeps_the_words_its_nested_macros_repeat() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    let source = "emit! { struct RULE_TEXT; const NOTE: &str = stringify!(RULE_TEXT); }\npub fn raise() { Failure::Violation(0, RULE_TEXT); }";
    assert_refusal_includes(
        &ast_fixture(&[("fixture.rs", source), remote], false).scan(),
        "opaque emit can declare rule constant RULE_TEXT",
    );
}

/// A literal `include!` of a live file reads text the scan holds only
/// where its path names a scanned source, so another path fails the scan.
#[test]
fn an_include_of_an_unscanned_path_fails_the_scan() {
    let shared = (
        "tests/shared.rs",
        "pub fn raise() { Failure::Violation(0, \"shared\"); }",
    );
    for (root, path) in [
        ("include!(\"observe_rules.inc\");", "observe_rules.inc"),
        ("include!(\"tests/shared.rs\");", "tests/shared.rs"),
    ] {
        let report = ast_fixture(&[("lib.rs", root), shared], true).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.ends_with(&format!(
                    "lib.rs: include path {path} has no scanned source"
                ))),
            "{root}: {report:?}"
        );
    }
    let dead = "#[cfg(any())] mod dead;";
    let dead_file = ("dead.rs", "include!(\"observe_rules.inc\");");
    assert_ast_rules(
        ast_fixture(&[("lib.rs", dead), dead_file], true).scan(),
        &[],
    );
    let child = (
        "child.rs",
        "pub fn raise() { Failure::Violation(0, \"child\"); }",
    );
    assert_ast_rules(
        ast_fixture(&[("lib.rs", "include!(\"child.rs\");"), child], true).scan(),
        &["child"],
    );
}

/// The scan fails on a declaration whose explicit path names a file the
/// corpus filter omits. It passes where the declaration, an enclosing
/// module or the file stands under a `cfg` that is false in every build
/// without `test`.
#[test]
fn an_ungated_path_into_an_omitted_file_fails_the_scan() {
    let omitted = (
        "helper/tests.rs",
        "pub fn raise() { Failure::Violation(0, \"omitted\"); }",
    );
    for ungated in [
        "#[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg(not(test))] #[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg(any(test, unix))] #[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg(all(unix, not(test)))] mod outer { #[path = \"../helper/tests.rs\"] mod helper; }",
        "#![cfg(not(test))]\n#[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg_attr(test, allow(dead_code))] #[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg_attr(test, cfg(all()))] #[path = \"helper/tests.rs\"] mod helper;",
    ] {
        let report = ast_fixture(&[("lib.rs", ungated), omitted], true).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure
                    .ends_with("module path helper/tests.rs has no scanned source")),
            "{ungated}: {report:?}"
        );
    }
    for gated in [
        "#[cfg(test)] #[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg(all(test, unix))] mod outer { #[path = \"../helper/tests.rs\"] mod helper; }",
        "#![cfg(test)]\n#[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg(not(not(test)))] #[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg(unix)] #[cfg(test)] #[path = \"helper/tests.rs\"] mod helper;",
        "#[cfg_attr(not(test), cfg(any()))] #[path = \"helper/tests.rs\"] mod helper;",
    ] {
        let report = ast_fixture(&[("lib.rs", gated), omitted], true).scan();
        assert!(report.failures.is_empty(), "{gated}: {report:?}");
    }
}

/// Each scanned source stands under one path, and a path that a lossy
/// conversion wrote fails the scan.
#[test]
fn a_shared_or_lossy_source_path_fails_the_scan() {
    let raise = "pub fn raise() { Failure::Violation(0, \"one\"); }";
    let report = ast_fixture(&[("lib.rs", raise), ("lib.rs", raise)], true).scan();
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("lib.rs: two sources share the path")),
        "{report:?}"
    );
    let lossy = "a\u{FFFD}.rs";
    let report = ast_fixture(&[("lib.rs", "mod other;"), (lossy, raise)], true).scan();
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.ends_with("source path is not valid UTF-8")),
        "{report:?}"
    );
}

fn assert_failure_contains(report: &syntax::Report, part: &str) {
    assert!(
        report.failures.iter().any(|failure| failure.contains(part)),
        "{part}: {report:?}"
    );
}

/// A block glob can bind the first segment of a relative path that no
/// enclosing block declares, so a qualified read or call under it fails
/// the scan.
#[test]
fn a_block_glob_leaves_a_qualified_first_segment_undetermined() {
    let module = "mod labels { pub const RULE_TEXT: &str = \"decoy\"; }\nmod other { pub mod labels { pub const RULE_TEXT: &str = \"other\"; } }";
    let glob = format!(
        "{module}\npub fn run() {{ use other::*; Failure::Violation(0, labels::RULE_TEXT); }}"
    );
    let report = ast_scan(&glob);
    assert!(report.rules.is_empty(), "{report:?}");
    assert!(!report.failures.is_empty(), "{report:?}");
    let plain = format!("{module}\npub fn run() {{ Failure::Violation(0, labels::RULE_TEXT); }}");
    assert_ast_rules(ast_scan(&plain), &["decoy"]);
    let helper = "struct S;\nimpl S { fn send(rule: &'static str) { Failure::Violation(0, rule); } }\nmod other { pub struct S; impl S { pub fn send(_: &str) {} } }";
    let glob = format!("{helper}\npub fn run() {{ use other::*; S::send(\"decoy\"); }}");
    let report = ast_scan(&glob);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_failure_contains(&report, "cannot resolve helper path");
    let plain = format!("{helper}\npub fn run() {{ S::send(\"decoy\"); }}");
    assert_ast_rules(ast_scan(&plain), &["decoy"]);
}

/// A nearer block glob can bind a name in place of an enclosing block's
/// function, so a call or a value use through the name reports it.
#[test]
fn a_block_glob_over_a_block_function_reports_its_uses() {
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    for body in ["send(\"actual\");", "let relay = send; relay(\"actual\");"] {
        let source = format!(
            "{helper}\npub fn run() {{ fn send(_: &'static str) {{}} {{ use crate::*; {body} }} }}"
        );
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{body}: {report:?}");
        assert!(!report.failures.is_empty(), "{body}: {report:?}");
    }
    let plain = format!(
        "{helper}\npub fn run() {{ fn send(_: &'static str) {{}} {{ send(\"actual\"); }} }}"
    );
    assert_ast_rules(ast_scan(&plain), &[]);
}

/// A value use of a block function under an undecided `cfg`, or of a name
/// a block import can rebind, reports at the use as a call does.
#[test]
fn a_value_use_of_a_rebindable_name_reports_it() {
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    let conditional = format!(
        "{helper}\npub fn run() {{ #[cfg(feature = \"x\")] fn send(_: &'static str) {{}} let relay = send; relay(\"decoy\"); }}"
    );
    let report = ast_scan(&conditional);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_failure_contains(&report, "send may name a conditional item");
    let imported = format!(
        "{helper}\nmod other {{ pub fn send(_: &str) {{}} }}\npub fn run() {{ let send = |_: &'static str| {{}}; {{ use crate::send; let relay = send; relay(\"decoy\"); }} }}"
    );
    let report = ast_scan(&imported);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_failure_contains(&report, "send");
}

/// A call that an import decides reads the import's `cfg` and the
/// helper's same-named rivals wherever the caller stands, and a bare call
/// beside a rival of the helper's namespace fails the scan.
#[test]
fn a_call_beside_a_rival_or_a_conditional_import_fails_the_scan() {
    let helpers = "mod helpers { #[cfg(unix)] fn send(rule: &'static str) { Failure::Violation(0, rule); } #[cfg(not(unix))] pub fn send(_: &'static str) {} }";
    for (import, reason) in [
        (
            "#[cfg(not(unix))] use crate::helpers::send;",
            Some("conditional import of send"),
        ),
        (
            "use crate::helpers::send;",
            Some("ambiguous helper path send"),
        ),
    ] {
        for body in ["send(\"decoy\");", "let relay = send; relay(\"decoy\");"] {
            let source = format!("{helpers}\nmod caller {{ {import} pub fn run() {{ {body} }} }}");
            let report = ast_fixture(&[("lib.rs", &source)], false).scan();
            assert!(report.rules.is_empty(), "{import} {body}: {report:?}");
            if let Some(reason) = reason {
                assert_failure_contains(&report, reason);
            }
        }
    }
    let twins = "#[cfg(unix)] fn send(rule: &'static str) { Failure::Violation(0, rule); }\n#[cfg(not(unix))] fn send(_: &'static str) {}\npub fn run() { send(\"decoy\"); }";
    let report = ast_scan(twins);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_failure_contains(&report, "ambiguous helper path send");
}

/// A qualified use of a module that imports the helper's name can reach
/// the helper through that import, so the scan fails on it.
#[test]
fn a_qualified_use_through_an_import_of_the_helper_fails_the_scan() {
    let helper = "fn send(rule: &'static str) { Failure::Violation(0, rule); }";
    for body in [
        "self::send(\"decoy\");",
        "let relay = self::send; relay(\"decoy\");",
    ] {
        let source =
            format!("{helper}\nmod child {{ use super::send; pub fn run() {{ {body} }} }}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{body}: {report:?}");
        assert_failure_contains(&report, "cannot resolve helper path self::send");
    }
}

/// A `stringify` path that a local definition or a qualifier can point at
/// another macro fails the scan, outside and inside other macros' tokens.
#[test]
fn a_stringify_path_the_scan_cannot_place_fails_the_scan() {
    let local = "macro_rules! stringify { ($($t:tt)*) => { \"x\" }; }";
    for source in [
        format!("{local}\npub fn note() {{ let _ = ::core::stringify!(SAVED); }}"),
        format!("{local}\npub fn note() {{ let _ = stringify!(SAVED); }}"),
        format!("{local}\npub fn note() {{ let _ = wrap!(1, stringify!(SAVED)); }}"),
        "pub fn note() { let _ = x::stringify!(SAVED); }".to_owned(),
        "pub fn note() { let _ = wrap!(1, x::stringify!(SAVED)); }".to_owned(),
    ] {
        let report = ast_scan(&source);
        assert_failure_contains(&report, "a stringify path the scan cannot place");
    }
    for source in [
        "pub fn note() { let _ = ::core::stringify!(SAVED); }",
        "pub fn note() { let _ = stringify!(SAVED); }",
        "pub fn note() { let _ = wrap!(1, stringify!(SAVED)); }",
    ] {
        assert_ast_rules(ast_scan(source), &[]);
    }
}

/// A `use` that opaque tokens write is a possible declaration of each
/// rule-named word it binds, as a definition's body or an attribute's
/// tokens.
#[test]
fn an_opaque_use_declares_its_rule_named_words() {
    let remote = ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";");
    for (source, reason) in [
        (
            "macro_rules! declare { () => { use crate::provider::OTHER as RULE_TEXT; }; }\npub fn raise() { declare!(); Failure::Violation(0, RULE_TEXT); }",
            "opaque declare can declare rule constant RULE_TEXT",
        ),
        (
            "macro_rules! declare { () => { use crate::provider::RULE_TEXT; }; }\npub fn raise() { declare!(); Failure::Violation(0, RULE_TEXT); }",
            "opaque declare can declare rule constant RULE_TEXT",
        ),
        (
            "#[declare(use crate::provider::RULE_TEXT;)] struct Marker;\npub fn raise() { Failure::Violation(0, RULE_TEXT); }",
            "can declare rule constant RULE_TEXT",
        ),
    ] {
        let report = ast_fixture(&[("fixture.rs", source), remote], false).scan();
        assert_refusal_includes(&report, reason);
    }
}

/// A statement macro that imports a rule-named name can import a
/// function of the helper's name, so a call of it fails the scan.
#[test]
fn a_macro_import_of_a_rule_named_helper_fails_its_call() {
    let source = "fn SEND(rule: &'static str) { Failure::Violation(0, rule); }\nmod wire { pub fn SEND(_: &str) {} }\npub fn run() { pass! { use crate::wire::SEND; } SEND(\"decoy\"); }";
    let report = ast_scan(source);
    assert_failure_contains(&report, "opaque pass can call helper SEND");
}

/// A history read credits a catalog constant's text only through a bare
/// name that neither an enclosing block nor the file's own constant binds;
/// a qualified read, a renamed import and an opaque word credit nothing.
#[test]
fn a_history_read_credits_only_the_catalog_constant_it_names() {
    let constants = [("SAVED".to_owned(), "saved rule".to_owned())];
    let history = "net/world_tests/histories/check.rs";
    for (source, credited) in [
        ("fn run() { let _ = SAVED; }", true),
        (
            "fn run() { const SAVED: &str = \"other\"; let _ = SAVED; }",
            false,
        ),
        (
            "const SAVED: &str = \"other\";\nfn run() { let _ = SAVED; }",
            false,
        ),
        ("fn run() { let _ = other::SAVED; }", false),
        (
            "use other::SAVED as KEPT;\nfn run() { let _ = KEPT; }",
            false,
        ),
        ("fn run() { note!(SAVED); }", false),
    ] {
        let corpus = ast_fixture(&[(history, source)], false);
        assert_eq!(
            corpus.writes(|path| path == history, "saved rule", &constants),
            credited,
            "{source}"
        );
    }
}

/// An impl member macro can discard or rewrite the members it receives,
/// so a rule sink among them fails the scan.
#[test]
fn a_rule_sink_of_an_impl_member_macro_fails_the_scan() {
    let source =
        "struct S;\nimpl S { discard! { fn emit() { Failure::Violation(0, \"decoy\"); } } }";
    assert_failure_contains(&ast_scan(source), "opaque discard can hide a rule sink");
    let plain = "struct S;\nimpl S { fn emit() { Failure::Violation(0, \"kept\"); } }";
    assert_ast_rules(ast_scan(plain), &["kept"]);
}

/// A forwarding entry credits its producer's returns only where an
/// `if let` or `match` binder whose scrutinee reads the producer binds
/// the forwarded name.
#[test]
fn a_forwarded_rule_reads_its_producer() {
    let forwarding = |check: &str| {
        let source = format!(
            "impl Cluster {{ fn binding_rule(&self) -> Option<&str> {{ Some(\"bound\") }} fn check(&self) {{ {check} }} }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    for check in [
        "if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }",
        "let found = self.binding_rule(); if let Some(rule) = found { Failure::Violation(0, rule); }",
        "let found = self.binding_rule(); { let found = Some(\"other\"); } if let Some(rule) = found { Failure::Violation(0, rule); }",
    ] {
        assert_ast_rules(forwarding(check), &["bound"]);
    }
    for check in [
        "if let Some(rule) = Some(\"uncataloged\") { Failure::Violation(0, rule); }",
        "for rule in [\"uncataloged\"] { Failure::Violation(0, rule); }",
        "let found = self.binding_rule(); for found in [Some(\"uncataloged\")] { if let Some(rule) = found { Failure::Violation(0, rule); } }",
        "let found = self.binding_rule(); let (found, _) = (Some(\"uncataloged\"), 0); if let Some(rule) = found { Failure::Violation(0, rule); }",
        "let found = Some(\"uncataloged\"); { let found = self.binding_rule(); } if let Some(rule) = found { Failure::Violation(0, rule); }",
        "let found = Some(\"uncataloged\"); #[cfg(unix)] let found = self.binding_rule(); if let Some(rule) = found { Failure::Violation(0, rule); }",
        "let mut found = self.binding_rule(); found = Some(\"uncataloged\"); if let Some(rule) = found { Failure::Violation(0, rule); }",
    ] {
        let report = forwarding(check);
        assert!(!report.rules.contains("bound"), "{check}: {report:?}");
        assert_failure_contains(
            &report,
            "cannot establish that rule holds a rule of binding_rule",
        );
    }
    let producer = "if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }";
    for other in [
        "for rule in [\"uncataloged\"] { Failure::Violation(0, rule); }",
        "match Some(\"uncataloged\") { Some(rule) => { Failure::Violation(0, rule); } None => {} }",
        "if let Some(rule) = Some(\"uncataloged\") { Failure::Violation(0, rule); }",
        "[\"uncataloged\"].iter().for_each(|rule| { Failure::Violation(0, rule); });",
    ] {
        let report = forwarding(&format!("{producer} {other}"));
        assert!(!report.rules.contains("uncataloged"), "{other}: {report:?}");
        assert_failure_contains(
            &report,
            "cannot establish that rule holds a rule of binding_rule",
        );
    }
}

/// The source read ends at a linked source root, and at a directory moved
/// out from under its name while the walk read its entries.
#[test]
fn the_source_read_ends_at_a_linked_root_or_a_directory_replaced_during_its_listing() {
    use crate::oracle::guard_tests::TYPED;
    use std::path::Path;
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "narrate-sources", 0o700);
    let aside = crate::scratch::own_dir(&std::env::temp_dir(), "narrate-sources-aside", 0o700);
    let src = dir.join("src");
    std::fs::create_dir(&src).unwrap();
    std::fs::write(src.join("kept.rs"), "fn a(){}").unwrap();
    std::os::unix::fs::symlink(&src, dir.join("linked")).unwrap();
    let linked = std::panic::catch_unwind(|| syntax::read_within(&dir.join("linked")));
    let message = linked.unwrap_err();
    assert!(
        message
            .downcast_ref::<String>()
            .unwrap()
            .ends_with("linked: a symbolic link")
    );
    assert_eq!(
        syntax::read_within(&src),
        [("kept.rs".to_owned(), "fn a(){}".to_owned())]
    );
    std::fs::remove_file(src.join("kept.rs")).unwrap();
    std::fs::create_dir(src.join("inner")).unwrap();
    std::fs::write(src.join("inner/child.rs"), "fn b(){}").unwrap();
    let (moved, held) = (src.clone(), aside.join("old"));
    TYPED.set(Some(Box::new(move |_: &Path| {
        TYPED.set(Some(Box::new(move |_: &Path| {
            let inner = moved.join("inner");
            std::fs::rename(&inner, &held).unwrap();
            std::fs::create_dir(&inner).unwrap();
            std::fs::rename(held.join("child.rs"), inner.join("child.rs")).unwrap();
        })));
    })));
    let replaced = std::panic::catch_unwind(|| syntax::read_within(&src));
    assert!(TYPED.take().is_none());
    let message = replaced.unwrap_err();
    assert_eq!(
        message.downcast_ref::<String>().unwrap(),
        "inner: replaced during its listing"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&aside).unwrap();
}

/// A block macro can declare a type of each name its input writes after a
/// type keyword and rebind each local its input names beside a `let`, so a
/// helper path through such a type and a read of such a local fail the
/// scan.
#[test]
fn a_block_macro_can_declare_a_type_or_rebind_a_local() {
    let typed = "struct Checker;\nimpl Checker { fn send(rule: &'static str) { Failure::Violation(0, rule); } }\npub fn run() { build! { struct Checker; impl Checker { fn send(_: &'static str) {} } } Checker::send(\"decoy\"); }";
    let report = ast_scan(typed);
    assert!(!report.rules.contains("decoy"), "{report:?}");
    assert_failure_contains(&report, "cannot resolve helper path");
    let plain = "struct Checker;\nimpl Checker { fn send(rule: &'static str) { Failure::Violation(0, rule); } }\npub fn run() { Checker::send(\"kept\"); }";
    assert_ast_rules(ast_scan(plain), &["kept"]);
    let local = "pub fn run() { let rule = \"kept\"; shadow! { let rule = \"other\"; } Failure::Violation(0, rule); }";
    let report = ast_scan(local);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_failure_contains(&report, "a block macro can rebind the rule");
    let unrelated = "pub fn run() { let rule = \"kept\"; note! { let other = 1; } Failure::Violation(0, rule); }";
    assert_ast_rules(ast_scan(unrelated), &["kept"]);
}

/// A renamed `include` reads a file through a macro name the scan reads as
/// opaque, so the import fails the scan.
#[test]
fn a_renamed_include_fails_the_scan() {
    let child = (
        "child.rs",
        "pub fn raise() { Failure::Violation(0, \"child\"); }",
    );
    for import in ["use core::include as inc;", "use ::std::{include as inc};"] {
        let root = format!("{import}\ninc!(\"child.rs\");");
        let report = ast_fixture(&[("lib.rs", &root), child], true).scan();
        assert_failure_contains(&report, "unsupported include");
        let root = format!("{root}\n#[cfg(any())] mod child;");
        let report = ast_fixture(&[("lib.rs", &root), child], true).scan();
        assert_ast_refusal(&report, "opaque inc can hide a module declaration");
    }
}

#[test]
fn macro_tokens_that_hold_the_identifier_include_fail_the_scan() {
    let hidden = ("hidden.rs", "{ Failure::Violation(0, \"uncataloged\"); }");
    let scan = |definition: &str, body: &str, prune: bool| {
        let root = format!("{definition}\n#[cfg(any())] mod hidden;\npub fn run() {{ {body} }}");
        ast_fixture(&[("lib.rs", &root), hidden], prune).scan()
    };
    for (definition, body, name) in [
        (
            "macro_rules! bind { () => { use ::core::include as inc; }; }",
            "bind!(); inc!(\"hidden.rs\");",
            "bind",
        ),
        (
            "macro_rules! bind { () => { use ::core::{include as inc}; }; }",
            "bind!(); inc!(\"hidden.rs\");",
            "bind",
        ),
        (
            "macro_rules! bind { ($b:tt) => { include $b (\"hidden.rs\") }; }",
            "bind!(!);",
            "bind",
        ),
        (
            "macro_rules! invoke { ($m:ident) => { $m!(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($m:ident) => { ::core::$m!(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($m:ident) => { std::$m!(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($k:ident, $m:ident) => { $k::$m!(\"hidden.rs\") }; }",
            "invoke!(core, include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($m:ident) => { ::std::prelude::v1::$m!(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($m:ident) => { crate::arch::$m!(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($($m:ident)*) => { $($m)*!(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($($m:ident)*) => { $($m)::*!(\"hidden.rs\") }; }",
            "invoke!(core include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($m:ident, $args:tt) => { $m!$args }; }",
            "invoke!(include, (\"hidden.rs\"));",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($($m:ident)*, $args:tt) => { $($m)*!$args }; }",
            "invoke!(include, (\"hidden.rs\"));",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($($m:ident)*) => { $($m!)*(\"hidden.rs\") }; }",
            "invoke!(include);",
            "invoke",
        ),
        (
            "macro_rules! invoke { ($m:ident, $b:tt) => { $m $b (\"hidden.rs\") }; }",
            "invoke!(include, !);",
            "invoke",
        ),
        (
            "macro_rules! wrap { (fn $m:ident() {}) => { $m!(\"hidden.rs\") }; }",
            "wrap! { fn include() {} }",
            "wrap",
        ),
        (
            "macro_rules! strip { (stringify!($($t:tt)*)) => { $($t)* }; }",
            "strip!(stringify!(include!(\"hidden.rs\")));",
            "strip",
        ),
    ] {
        for prune in [false, true] {
            assert_ast_refusal(
                &scan(definition, body, prune),
                &format!("opaque {name} can hide an include"),
            );
        }
    }
    let shadowed = "mod m {\n    mod std { pub mod arch { pub use ::core::include; } }\n    macro_rules! invoke { ($m:ident) => { std::arch::$m!(\"hidden.rs\") }; }\n    pub fn run() { invoke!(include); }\n}\n#[cfg(any())] mod hidden;";
    for prune in [false, true] {
        assert_ast_refusal(
            &ast_fixture(&[("lib.rs", shadowed), hidden], prune).scan(),
            "opaque invoke can hide an include",
        );
    }
    let quoted = [
        (
            "lib.rs",
            "#[macro_use] mod quote; mod user; #[cfg(any())] mod hidden;",
        ),
        (
            "quote.rs",
            "macro_rules! stringify { ($($t:tt)*) => { $($t)* }; }",
        ),
        (
            "user.rs",
            "pub fn run() { stringify!(include!(\"hidden.rs\")); }",
        ),
        hidden,
    ];
    for prune in [false, true] {
        assert_ast_refusal(
            &ast_fixture(&quoted, prune).scan(),
            "opaque stringify can hide an include",
        );
    }
    for (definition, body) in [
        (
            "macro_rules! bind { () => { use ::core::concat as inc; }; }",
            "bind!(); inc!(\"hidden.rs\");",
        ),
        (
            "macro_rules! invoke { ($m:ident) => { std::arch::$m!(\"neon\") }; }",
            "invoke!(is_aarch64_feature_detected);",
        ),
        (
            "macro_rules! invoke { ($a:ident, $b:ident) => { $a != $b }; }",
            "invoke!(left, right);",
        ),
    ] {
        assert_ast_rules(scan(definition, body, false), &[]);
    }
}

/// A trait's default method stands in the trait, outside the module's free
/// functions, so a bare call of its name beside it fails the scan.
#[test]
fn a_trait_default_method_shadows_no_helper_for_certain() {
    let source = "fn send(rule: &'static str) { Failure::Violation(0, rule); }\nmod child { use super::*; trait T { fn send(&self, _: &'static str) {} } pub fn run() { send(\"actual\"); } }";
    let report = ast_fixture(&[("lib.rs", source)], false).scan();
    assert!(report.rules.is_empty(), "{report:?}");
    assert_failure_contains(&report, "can rebind send");
}

#[test]
fn a_let_else_pattern_that_can_name_a_constant_fails_the_scan() {
    for source in [
        r#"fn run() { declare!(RULE_TEXT); let RULE_TEXT = "decoy" else { return; }; Violation { rule: RULE_TEXT }; }"#,
        r#"fn run() { const RULE_TEXT: &str = "actual"; { let RULE_TEXT = "decoy" else { return; }; Violation { rule: RULE_TEXT }; } }"#,
        r#"const RULE_TEXT: &str = "actual"; fn run() { let RULE_TEXT = "decoy" else { return; }; Violation { rule: RULE_TEXT }; }"#,
        r#"fn run() { const rule: &str = "actual"; { let (rule, 0) = ("decoy", 0) else { return; }; Violation { rule }; } }"#,
    ] {
        assert_ast_refusal(
            &ast_scan(source),
            "a let-else pattern can match a constant of the name",
        );
    }
    let bound = r#"fn run() { let RULE_TEXT = "bound"; Violation { rule: RULE_TEXT }; let (ref rule, 0) = ("held", 0) else { return; }; Violation { rule }; }"#;
    assert_ast_rules(ast_scan(bound), &["bound", "held"]);
}

#[test]
fn a_gated_block_static_leaves_the_enclosing_callable_reported() {
    let helper = "fn send(rule: &'static str) { Violation { rule }; }";
    let closure = "let mut send = |rule: &'static str| { Violation { rule }; };";
    let gated = "send may name a gated block constant";
    for (source, refusal) in [
        (
            format!(
                "fn run() {{ {closure} {{ #[cfg(windows)] static send: u8 = 0; send = |_| {{}}; }} send(\"uncalled\"); }}"
            ),
            "send can be reassigned",
        ),
        (
            format!(
                "fn run() {{ {closure} {{ #[cfg(windows)] static send: fn(&str) = ignore; send(\"missing\"); }} }}"
            ),
            gated,
        ),
        (
            format!(
                "{helper} fn run() {{ #[cfg(windows)] static send: fn(&str) = ignore; send(\"missing\"); }}"
            ),
            gated,
        ),
        (
            format!(
                "{helper} fn run() {{ unsafe extern \"C\" {{ #[cfg(windows)] static send: fn(&str); }} send(\"missing\"); }}"
            ),
            gated,
        ),
        (
            format!(
                "{helper} fn run() {{ #[cfg(windows)] unsafe extern \"C\" {{ static send: fn(&str); }} send(\"missing\"); }}"
            ),
            gated,
        ),
    ] {
        assert_ast_refusal(&ast_scan(&source), refusal);
    }
    let every_build =
        format!("{helper} fn run() {{ static send: fn(&str) = ignore; send(\"hidden\"); }}");
    assert_ast_rules(ast_scan(&every_build), &[]);
}

#[test]
fn a_statement_macro_can_declare_each_name_its_definition_holds() {
    let refusal = "a macro's input declares the rule constant";
    let caller = r#"fn caller() { let rule = "old"; { hide!(); Violation { rule }; } }"#;
    for definition in [
        "macro_rules! hide { () => { declare!(rule); }; }",
        r#"macro_rules! hide { () => { const rule: &str = "hidden"; }; }"#,
    ] {
        assert_ast_refusal(&ast_scan(&format!("{definition}\n{caller}")), refusal);
        let files = [
            ("lib.rs", "mod a; mod b;"),
            ("a.rs", definition),
            ("b.rs", caller),
        ];
        assert_ast_refusal(&ast_fixture(&files, false).scan(), refusal);
    }
    for source in [
        r#"macro_rules! hide { () => { declare!(rule); }; } macro_rules! outer { () => { hide!(); }; } fn caller() { let rule = "old"; { outer!(); Violation { rule }; } }"#,
        r#"macro_rules! hide { () => { const r#type: &str = "hidden"; }; } fn caller() { let r#type = "old"; { hide!(); Violation { rule: r#type }; } }"#,
        r#"fn caller() { define!(hide, r#type); let r#type = "old"; { hide!(); Violation { rule: r#type }; } }"#,
        r#"const RULE_TEXT: &str = "own"; macro_rules! hide { () => { declare!(RULE_TEXT); }; } fn caller() { hide!(); Violation { rule: RULE_TEXT }; }"#,
        r#"fn caller() { #[macro_use] mod m { macro_rules! hide { () => { declare!(rule); }; } } let rule = "old"; { hide!(); Violation { rule }; } }"#,
        r#"fn caller() { define!(hide, rule); let rule = "old"; { hide!(); Violation { rule }; } }"#,
    ] {
        assert_ast_refusal(&ast_scan(source), refusal);
    }
    let unrelated = r#"macro_rules! note { () => { log(1); }; } fn caller() { let rule = "old"; { note!(); Violation { rule }; } }"#;
    assert_ast_rules(ast_scan(unrelated), &["old"]);
}

#[test]
fn a_name_handed_to_a_statement_macro_is_no_forwarded_rule() {
    let schedule = |body: &str| {
        let source = format!("fn of() {{ {body} }}");
        ast_fixture(&[("net/world_tests/schedule.rs", &source)], false).scan()
    };
    for body in [
        "wrap!(rule); Violation { rule };",
        "wrap!(rule); { Violation { rule }; }",
    ] {
        assert_ast_refusal(
            &schedule(body),
            "a macro's input declares the rule constant",
        );
    }
    let report = schedule("let _ = wrap!(rule); Violation { rule };");
    assert!(report.failures.is_empty(), "{report:?}");
    assert_eq!(report.forwarded.len(), 1);
}

#[test]
fn a_macro_whose_input_parses_as_items_can_call_a_helper_it_names() {
    let helper = "fn send(rule: &'static str) { Violation { rule }; }";
    let closure = "let send = |rule: &'static str| { Violation { rule }; };";
    for source in [
        format!("{helper} fn run() {{ send(\"cataloged\"); invoke!(mod send {{}}); }}"),
        format!("{helper} fn run() {{ send(\"cataloged\"); let _ = invoke!(mod send {{}}); }}"),
        format!("{helper} fn run() {{ send(\"cataloged\"); }} invoke!(mod send {{}});"),
        format!("fn run() {{ {closure} send(\"cataloged\"); let _ = invoke!(mod send {{}}); }}"),
        format!(
            "fn run() {{ {helper} send(\"cataloged\"); let _ = invoke!(struct Marker {{ send: u8 }}); }}"
        ),
        format!(
            "{helper} mod other {{ pub fn send(_: &str) {{}} }} fn run() {{ send(\"cataloged\"); let _ = invoke!(fn stub() {{ other::send(\"decoy\"); }}); }}"
        ),
        format!(
            "{helper} fn run(x: &Other) {{ send(\"cataloged\"); let _ = invoke!(fn stub(x: &Other) {{ x.send(\"decoy\"); }}); }}"
        ),
        format!(
            "{helper} fn run() {{ send(\"cataloged\"); let _ = invoke!(mod inner {{ fn send() {{}} }}); }}"
        ),
        format!(
            "{helper} struct Maker; impl Maker {{ invoke!(type Slot = send;); }} fn run() {{ send(\"cataloged\"); }}"
        ),
        format!("{helper} invoke! {{ fn run() {{ send(\"cataloged\"); }} mod send {{}} }}"),
        format!("invoke! {{ {helper} mod send {{}} }} fn run() {{ send(\"cataloged\"); }}"),
    ] {
        let report = ast_scan(&source);
        assert!(
            matches!(&report.failures[..], [failure] if failure.ends_with("opaque invoke can call helper send")),
            "{source}: {report:?}"
        );
    }
    let upper = "fn SEND(rule: &'static str) { Violation { rule }; }";
    for source in [
        format!("{upper} fn run() {{ SEND(\"cataloged\"); let _ = invoke!(mod SEND {{}}); }}"),
        format!(
            "{upper} struct Maker; impl Maker {{ invoke!(type Slot = SEND;); }} fn run() {{ SEND(\"cataloged\"); }}"
        ),
    ] {
        let report = ast_scan(&source);
        assert!(
            matches!(&report.failures[..], [failure] if failure.ends_with("opaque invoke can call helper SEND")),
            "{source}: {report:?}"
        );
    }
    for source in [
        format!("{helper} wrap! {{ fn run() {{ send(\"cataloged\"); }} }}"),
        format!("wrap! {{ {helper} }} fn run() {{ send(\"cataloged\"); }}"),
    ] {
        assert_ast_rules(ast_scan(&source), &["cataloged"]);
    }
}

#[test]
fn an_attribute_of_a_block_item_can_declare_each_name_it_holds() {
    let remote = ("remote.rs", "const RULE_TEXT: &str = \"remote\";");
    let declared = "opaque attribute declare can declare rule constant RULE_TEXT";
    for (source, refusal) in [
        (
            r#"const RULE_TEXT: &str = "own"; fn run() { #[declare(RULE_TEXT)] struct Marker; Violation { rule: RULE_TEXT }; }"#,
            declared,
        ),
        (
            r#"fn run() { #[declare(RULE_TEXT)] struct Marker; Violation { rule: RULE_TEXT }; }"#,
            declared,
        ),
        (
            r#"fn run() { const RULE_TEXT: &str = "outer"; { #[declare(RULE_TEXT)] struct Marker; Violation { rule: RULE_TEXT }; } }"#,
            declared,
        ),
        (
            r#"#[declare(RULE_TEXT)] struct Marker; fn run() { Violation { rule: RULE_TEXT }; }"#,
            declared,
        ),
        (
            r#"fn run() { let rule = "old"; { #[declare(rule)] struct Marker; Violation { rule }; } }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { const RULE_TEXT: &str = "outer"; { #[declare(RULE_TEXT)] macro_rules! m { () => {}; } Violation { rule: RULE_TEXT }; } }"#,
            declared,
        ),
        (
            r#"fn run() { const rule: &str = "outer"; { #[declare(rule)] macro_rules! m { () => {}; } Violation { rule }; } }"#,
            "a macro's input declares the rule constant",
        ),
        (
            r#"const RULE_TEXT: &str = "own"; fn run() { #[cfg_attr(windows, declare(RULE_TEXT))] struct Marker; Violation { rule: RULE_TEXT }; }"#,
            declared,
        ),
        (
            r#"fn caller() { #[define(hide, rule)] struct Marker; let rule = "old"; { hide!(); Violation { rule }; } }"#,
            "a macro's input declares the rule constant",
        ),
    ] {
        let report = ast_fixture(&[("fixture.rs", source), remote], false).scan();
        assert_ast_refusal(&report, refusal);
    }
    let forwarded = "fn of() { #[wrap(rule)] struct Marker; Violation { rule }; }";
    assert_ast_refusal(
        &ast_fixture(&[("net/world_tests/schedule.rs", forwarded)], false).scan(),
        "a macro's input declares the rule constant",
    );
    let unapplied = r#"const RULE_TEXT: &str = "own"; fn run() { #[cfg_attr(any(), declare(RULE_TEXT))] struct Marker; Violation { rule: RULE_TEXT }; }"#;
    assert_ast_rules(ast_scan(unapplied), &["own"]);
    let derive = r#"const RULE_TEXT: &str = "own"; fn run() { #[derive(Debug)] struct Marker; Violation { rule: RULE_TEXT }; }"#;
    assert_ast_rules(ast_scan(derive), &["own"]);
}

#[test]
fn a_renamed_import_beside_a_method_helper_of_its_name_fails_the_scan() {
    let source = "impl Checker { fn send(&self, rule: &str) { Violation { rule }; } fn run(&self) { self.send(\"actual\"); } }\nuse unrelated::{send as other, Marker};";
    assert_eq!(
        ast_scan(source).failures,
        ["fixture.rs:2:17: cannot resolve helper path unrelated::send"]
    );
}

#[test]
fn rebound_gated_and_guarded_names_fail_the_scan() {
    for row in [
        r#"conditional rule binding | fixture.rs: #[cfg(windows)] const RULE_TEXT: &str = "decoy"; wrap!(Kind, const RULE_TEXT: &str = "actual"); fn raise() { Failure::Violation(0, RULE_TEXT); }"#,
        r#"conditional rule binding | fixture.rs: #[cfg(not(unix))] const RULE_TEXT: &str = "old"; #[cfg(unix)] pass! { const RULE_TEXT: &str = "new"; } fn raise() { Failure::Violation(0, RULE_TEXT); }"#,
        r#"conditional rule binding | fixture.rs: const RULE_TEXT: &str = "parent"; mod child { use super::*; #[cfg(windows)] const RULE_TEXT: &str = "gated"; fn raise() { Failure::Violation(0, RULE_TEXT); } }"#,
        r#"opaque wrap can declare rule constant RULE_TEXT | fixture.rs: wrap! { static RULE_TEXT = "hidden"; } fn raise() { Failure::Violation(0, RULE_TEXT); } | remote.rs: const RULE_TEXT: &str = "remote";"#,
        r#"send may name a block import | fixture.rs: mod other { pub fn send(_: &str) {} } fn run() { let send = |rule: &'static str| { Violation { rule }; }; { use other::send; send("uncalled"); } }"#,
        r#"a block item can rebind the module of the rule path | fixture.rs: mod real { pub const RULE_TEXT: &str = "actual"; } mod chosen { pub const RULE_TEXT: &str = "decoy"; } fn run() { use crate::real as chosen; let chosen = 0; Violation { rule: chosen::RULE_TEXT }; }"#,
        r#"a block item can rebind the module of the rule path | fixture.rs: mod real { pub const RULE_TEXT: &str = "actual"; } mod chosen { pub const RULE_TEXT: &str = "decoy"; } fn run() { let chosen = 0; { use crate::real as chosen; Violation { rule: chosen::RULE_TEXT }; } }"#,
        r#"cannot resolve rule constant path chosen::RULE_TEXT | fixture.rs: mod real { pub const RULE_TEXT: &str = "actual"; } mod chosen { pub const RULE_TEXT: &str = "decoy"; } fn run() { use crate::real::{self as chosen}; Violation { rule: chosen::RULE_TEXT }; }"#,
        r#"no string constant RULE_TEXT | fixture.rs: mod chosen { pub const RULE_TEXT: &str = "decoy"; } fn run() { struct chosen; impl chosen { const RULE_TEXT: &str = "actual"; } Violation { rule: chosen::RULE_TEXT }; }"#,
        r#"send may name a helper of a rebound module | fixture.rs: mod real { pub fn send(_: &str) {} } mod chosen { fn send(rule: &'static str) { Violation { rule }; } } fn run() { use crate::real as chosen; let chosen = 0; chosen::send("uncalled"); }"#,
        r#"send may name a conditional binding | fixture.rs: fn run() { let send = |rule| Violation { rule }; { #[cfg(windows)] let send = |_: &str| {}; send("missing"); } }"#,
        r#"send may name a conditional binding | fixture.rs: fn send(rule: &'static str) { Violation { rule }; } fn run() { #[cfg(windows)] let send = |_: &str| {}; send("missing"); }"#,
        r#"send may name a conditional item | fixture.rs: fn send(rule: &'static str) { Violation { rule }; } fn run() { #[cfg(windows)] fn send(_: &str) {} send("missing"); }"#,
        r#"send may name a conditional item | fixture.rs: fn run() { let send = |rule: &'static str| { Violation { rule }; }; { #[cfg(windows)] fn send(rule: &'static str) { Violation { rule }; } send("either"); } }"#,
        r#"unsupported named rule source | net/world_tests/schedule.rs: fn of() { wrap!(use other::TEXT as rule;); Violation { rule }; }"#,
        r#"no string constant RULE_TEXT | lib.rs: fn caller() { macro_rules! expose { () => { pub const RULE_TEXT: &str = "hidden"; }; } #[path = "child.rs"] mod inner; Violation { rule: inner::deep::RULE_TEXT }; } | child.rs: pub mod deep { expose!(); }"#,
        r#"cannot resolve helper path ::send | fixture.rs: struct Maker; impl Maker { fn send(rule: &'static str) { Violation { rule }; } } fn run() { macro_rules! m { ($send:ident) => { let $send = 0; }; } m!(x); <Maker>::send("missing"); }"#,
        r#"unsupported forwarded return | net/world_tests/cluster.rs: impl Cluster { fn binding_rule(&self) -> Option<&'static str> { use crate::provider::{pick as Some}; Some("credited") } fn check(&self) { if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); } } }"#,
    ] {
        let mut parts = row.split(" | ");
        let refusal = parts.next().unwrap();
        let files: Vec<_> = parts.map(|file| file.split_once(": ").unwrap()).collect();
        assert_refusal_includes(&ast_fixture(&files, false).scan(), refusal);
    }
    let child = [
        ("lib.rs", "pub mod inner;"),
        (
            "inner.rs",
            "pub const RULE_TEXT: &str = \"decoy\";\nfn caller() { #[path = \"child.rs\"] mod inner; Violation { rule: inner::RULE_TEXT }; }",
        ),
        ("child.rs", "pub const RULE_TEXT: &str = \"actual\";"),
    ];
    assert_ast_rules(ast_fixture(&child, false).scan(), &["actual"]);
}

#[test]
fn a_refutable_pattern_that_can_name_a_constant_is_no_forwarded_rule() {
    let refusal = "a pattern can match a constant of the name";
    let constant = r#"const rule: &str = "uncataloged";"#;
    for body in [
        "match fate { rule => { Violation { rule }; } }",
        "if let rule = fate { Violation { rule }; }",
        "while let rule = fate { Violation { rule }; }",
    ] {
        let source = format!("{constant} fn of(fate: &str) {{ {body} }}");
        let report = ast_fixture(&[("net/world_tests/schedule.rs", &source)], false).scan();
        assert!(report.forwarded.is_empty(), "{body}: {report:?}");
        assert_ast_refusal(&report, refusal);
    }
    let cluster = |head: &str, check: &str| {
        let source = format!(
            "{head} impl Cluster {{ fn binding_rule(&self) -> Option<&str> {{ Some(\"bound\") }} fn check(&self) {{ {check} }} }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    let read = "if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }";
    let arm =
        "match self.binding_rule() { Some(rule) => { Failure::Violation(0, rule); } None => {} }";
    for report in [
        cluster(constant, read),
        cluster(constant, arm),
        cluster("", &format!("{constant} {read}")),
    ] {
        assert_ast_refusal(&report, refusal);
    }
    assert_ast_rules(cluster("", read), &["bound"]);
    let held = "if let Some(ref rule) = self.binding_rule() { Failure::Violation(0, rule); }";
    assert_ast_rules(cluster(constant, held), &["bound"]);
}

#[test]
fn a_block_tuple_struct_or_foreign_function_hides_the_helper_of_its_name() {
    let helper = "fn send(rule: &'static str) { Violation { rule }; }";
    let closure = "let send = |rule: &'static str| { Violation { rule }; };";
    let foreign = "unsafe extern \"C\" { fn send(rule: &'static str); }";
    for item in ["struct send(&'static str);", foreign] {
        let module = format!("{helper} fn run() {{ {item} send(\"hidden\"); }}");
        assert_ast_rules(ast_scan(&module), &[]);
        let block = format!("fn run() {{ {closure} {{ {item} send(\"hidden\"); }} }}");
        assert_ast_rules(ast_scan(&block), &[]);
        let gated = "send may name a gated block constant";
        let module = format!("{helper} fn run() {{ #[cfg(windows)] {item} send(\"either\"); }}");
        assert_ast_refusal(&ast_scan(&module), gated);
        let block =
            format!("fn run() {{ {closure} {{ #[cfg(windows)] {item} send(\"either\"); }} }}");
        assert_ast_refusal(&ast_scan(&block), gated);
    }
    let member = format!(
        "{helper} fn run() {{ unsafe extern \"C\" {{ #[cfg(windows)] fn send(rule: &'static str); }} send(\"either\"); }}"
    );
    assert_ast_refusal(&ast_scan(&member), "send may name a gated block constant");
    let named = format!("{helper} fn run() {{ struct send {{ x: u8 }} send(\"kept\"); }}");
    assert_ast_rules(ast_scan(&named), &["kept"]);
}
