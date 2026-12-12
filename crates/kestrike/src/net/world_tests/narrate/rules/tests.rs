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
    for prefix in ["Kind,", "<", "[tag]"] {
        let hidden = format!("wrap! {{ {prefix} const RULE_TEXT: &str = \"hidden\"; }}");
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
                assert!(report.rules.is_empty(), "{prefix}: {report:?}");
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
}

#[test]
fn opaque_block_declarations_obstruct_the_constant_read() {
    for source in [
        r#"const RULE_TEXT: &str = "module decoy";
            fn raise() { Failure::Violation(0, RULE_TEXT); wrap!(RULE_TEXT); }"#,
        r#"fn raise() { const RULE_TEXT: &str = "outer decoy";
            { Failure::Violation(0, RULE_TEXT); wrap! { const RULE_TEXT: &str = "generated"; } }
        }"#,
        r#"fn outer() { const RULE_TEXT: &str = "outer decoy";
            fn raise() { wrap! { words, const RULE_TEXT: &str = "generated"; }
                Failure::Violation(0, RULE_TEXT); }
            raise();
        }"#,
    ] {
        assert_ast_refusal(
            &ast_scan(source),
            "opaque wrap can declare rule constant RULE_TEXT",
        );
    }
    assert_ast_refusal(
        &ast_scan(
            r#"wrap! { fn raise() { const RULE_TEXT: &str = "quoted"; Failure::Violation(0, RULE_TEXT); } }"#,
        ),
        "a macro's input declares the rule constant",
    );
    let saved = r#"const RULE_TEXT: &str = "before shadow";
        fn raise() {
            let saved = RULE_TEXT;
            { wrap! { const RULE_TEXT: &str = "generated"; } Failure::Violation(0, saved); }
        }"#;
    assert_ast_rules(ast_scan(saved), &["before shadow"]);
    let protected = r#"fn raise() {
        wrap!(RULE_TEXT);
        { const RULE_TEXT: &str = "own block"; Failure::Violation(0, RULE_TEXT); }
    }"#;
    assert_ast_rules(ast_scan(protected), &["own block"]);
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
    assert_ast_rules(ast_scan(&own), &["parent"]);
}

#[test]
fn a_conditional_constant_cannot_waive_an_opaque_alternative() {
    let source = r#"
        #[cfg(option)] const RULE_TEXT: &str = "unavailable to caller";
        #[cfg(not(option))] wrap! { const RULE_TEXT: &str = "generated"; }
        #[cfg(not(option))] fn raise() { Failure::Violation(0, RULE_TEXT); }
    "#;
    assert_ast_refusal(
        &ast_scan(source),
        "opaque wrap can declare rule constant RULE_TEXT",
    );
    let nested = r#"
        #[cfg(option)] mod outer { pub mod inner { pub const RULE_TEXT: &str = "possible"; } }
        fn raise() { Failure::Violation(0, outer::inner::RULE_TEXT); }
    "#;
    assert_ast_refusal(&ast_scan(nested), "conditional rule constant RULE_TEXT");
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
    for (hidden, place, origin) in [
        (
            "wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            "1:15",
            "wrap",
        ),
        (
            "wrap! { impl Kind { const RULE_TEXT: &str = \"hidden\"; } }",
            "1:27",
            "wrap",
        ),
        (
            "wrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; } }",
            "1:28",
            "wrap",
        ),
        (
            "outer! { wrap! { const RULE_TEXT: &str = \"hidden\"; } }",
            "1:24",
            "wrap",
        ),
        (
            "macro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            "1:1",
            "declare",
        ),
        (
            "#[doc = stringify!(const RULE_TEXT: &str = \"hidden\";)] fn note() {}",
            "1:9",
            "stringify",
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
                assert_eq!(
                    report.failures,
                    [format!(
                        "{at}:{place}: opaque {origin} can declare rule constant RULE_TEXT"
                    )],
                    "{hidden}"
                );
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
    assert_ast_refusal(&ast_scan(source), "unsupported closure aliases");
}

#[test]
fn tuple_struct_assignees_invalidate_locals_but_borrowed_temporaries_do_not() {
    let source = r#"fn run() {
        let mut rule = "old text";
        struct Wrap(&'static str);
        (Wrap(rule), _) = (Wrap("new text"), ());
        Failure::Violation(0, rule);
    }"#;
    assert_ast_refusal(&ast_scan(source), "rule binding can be changed");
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
        assert_ast_refusal(&ast_scan(&source), "cannot resolve imported rule binding");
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
    let source = r##"
        wrap!(
            #[test]
        );
        #[::core::prelude::v1::test] fn qualified_unit() { Violation { rule: "qualified test" }; }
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
    "##;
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
    let explicit = r#"#[path = "fixture/tests.rs"] mod checks;"#;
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
            2 => std::unreachable!("unreachable arm"),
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
            wrap! { fn enabled() { Failure::Violation(0, "enabled impl macro"); } }
        }
        unsafe extern "C" { #[cfg(any())] wrap!(Failure::Violation(0, "disabled extern macro")); }
    "#;
    assert_ast_rules(ast_scan(text), &["live const", "enabled impl macro"]);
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
    assert_ast_refusal(&loop_pattern, "opaque unparsed syntax can hide a rule sink");
    assert_ast_rules(
        ast_scan(r#"fn run() { wrap!(Wrapper::<Failure>::Violation(0, "unrelated variant")); }"#),
        &[],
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
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(report.failures[0].ends_with("can declare rule constant RULE_TEXT"));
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
fn a_pruned_item_takes_its_attribute_words_with_it() {
    let cold = r#"fn cold() { Failure::Violation(0, "not raised"); }"#;
    let scan = |text: &str| ast_fixture(&[("fixture.rs", text)], true).scan();
    for marked in [
        "#[doc = stringify!(cold)] fn unused() {}",
        "#[opaque(cold)] fn unused() {}",
        "#[opaque(\"cold\")] fn unused() {}",
        "#[cfg_attr(true, opaque(cold))] fn unused() {}",
        "#[cfg_attr(option, cfg_attr(true, opaque(cold)))] fn unused() {}",
        "#[opaque(cold)] const UNUSED: u32 = 0;",
        "#[opaque(cold)] static UNUSED: u8 = 0;",
        "#[opaque(cold)] fn first() {} #[opaque(first)] fn second() {}",
    ] {
        let report = scan(&format!("{cold}\n{marked}"));
        assert!(report.failures.is_empty(), "{marked}: {report:?}");
        assert!(report.rules.is_empty(), "{marked}: {report:?}");
    }
    for marked in [
        "#[opaque(cold)] fn used() {} pub fn run() { used(); }",
        "#[opaque(cold)] pub fn visible() {}",
        "#[opaque(cold)] impl Holder {}",
    ] {
        assert_ast_rules(scan(&format!("{cold}\n{marked}")), &["not raised"]);
    }
    let report = ast_fixture(
        &[
            (
                "sink.rs",
                "pub fn raise() { Failure::Violation(0, RULE_TEXT); }",
            ),
            ("remote.rs", "pub const RULE_TEXT: &str = \"remote\";"),
            (
                "marked.rs",
                &format!(
                    "{cold}\n#[opaque(cold, const RULE_TEXT: &str = \"hidden\";)] fn unused() {{}}"
                ),
            ),
        ],
        true,
    )
    .scan();
    assert_ast_refusals(
        &report,
        &["marked.rs:2:1: opaque attribute opaque can declare rule constant RULE_TEXT"],
    );
}

#[test]
fn disabled_fields_and_variants_do_not_retain_a_private_item() {
    let cold = r#"fn cold() { Failure::Violation(0, "not raised"); }"#;
    let scan = |text: &str| ast_fixture(&[("fixture.rs", text)], true).scan();
    let holders = [
        "pub struct Row { #[GATE] cold: u8 }",
        "pub struct Row { #[GATE] field: [u8; cold()] }",
        "pub struct Row(#[GATE] [u8; cold()]);",
        "pub struct Row { #[GATE] #[note(\"cold\")] field: u8 }",
        "pub union Raw { #[GATE] cold: u8, other: u8 }",
        "pub enum Kind { #[GATE] Named { cold: u8 }, Other }",
        "pub enum Kind { #[GATE] Sized = cold() as isize, Other }",
        "pub enum Kind { Named { #[GATE] field: [u8; cold()] } }",
        "pub fn run(row: Row) { let Row { #[GATE] field: cold, .. } = row; }",
        "pub fn run(row: Row) { match row { Row { #[GATE] field: \"cold\", .. } => (), } }",
    ];
    for holder in holders {
        for gate in ["cfg(any())", "cfg(false)", "cfg_attr(true, cfg(any()))"] {
            let text = format!("{cold}\n{}", holder.replace("GATE", gate));
            let report = scan(&text);
            assert!(report.failures.is_empty(), "{text}: {report:?}");
            assert!(report.rules.is_empty(), "{text}: {report:?}");
        }
        for gate in ["cfg(all())", "cfg(option)", "allow(unused)"] {
            let text = format!("{cold}\n{}", holder.replace("GATE", gate));
            assert_ast_rules(scan(&text), &["not raised"]);
        }
        let text = format!("{cold}\n{}", holder.replace("GATE", "cfg()"));
        let report = scan(&text);
        assert!(report.rules.is_empty(), "{text}: {report:?}");
        assert!(
            matches!(&report.failures[..], [failure] if failure.starts_with("fixture.rs:2:") && failure.ends_with("cfg takes one predicate")),
            "{text}: {report:?}"
        );
    }
}

#[test]
fn history_names_exempt_unrenamed_imports_and_declared_endings() {
    let constants = [("SAVED".into(), "actual rule".into())];
    for (source, writes) in [
        (
            r##"fn run() { use crate::rules::{r#SAVED}; let _ = r#Expect::r#Violation(0, (&r#SAVED,)); let _ = r#"SAVED and \"actual rule\""#; }"##,
            false,
        ),
        ("fn run() { use crate::rules::{r#SAVED as Kept}; }", true),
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
        ("fn run() { assert_eq!(observed, r#SAVED); }", true),
        ("fn run() { pass!(use, r#SAVED); }", true),
        ("fn run() { pass!(Expect : : Violation(r#SAVED)); }", true),
        (r#"fn run() { notice!("actual\x20rule"); }"#, true),
        ("fn run() { vec![Expect::Violation(0, r#SAVED)]; }", false),
        ("fn run() { Expect::Violation(0, pass!(r#SAVED)); }", false),
        (
            "fn run() { pass!(@tokens; use crate::rules::{r#SAVED};); }",
            false,
        ),
        (
            "fn run() { pass!(@tokens; use crate::rules::{r#SAVED as Defined};); }",
            true,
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
fn mutable_borrows_and_compound_assignments_invalidate_rule_bindings() {
    for write in [
        "rule += replace();",
        "rule = replace();",
        "if active { rule = replace(); }",
        "(_, rule) = replace_pair();",
        "let raw = &raw mut rule; consume(raw);",
        "let ref mut slot = rule; *slot = replace();",
        "#[cfg(option)] let ref mut slot = rule; consume(slot);",
    ] {
        let source =
            format!("fn run() {{ let mut rule = \"old\"; {write} Violation {{ rule }}; }}");
        let report = ast_scan(&source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(
            report.failures[0].ends_with("rule binding can be changed"),
            "{report:?}"
        );
    }
}

#[test]
fn opaque_expression_operands_can_change_a_rule_binding() {
    for operand in [
        r#"rule = "replacement""#,
        r#"(_, rule) = (0, "replacement")"#,
        "&mut rule",
        "&raw mut rule",
    ] {
        let source = format!(
            r#"macro_rules! update {{ ($body:expr) => {{ $body }}; }}
               fn run() {{
                   let mut rule = "initial text";
                   update!({operand});
                   Failure::Violation(0, rule);
               }}"#,
        );
        assert_ast_refusal(&ast_scan(&source), "rule binding can be changed");
    }
    for inert in [
        r#"core::stringify!(rule = "quoted")"#,
        r#"wrap!(rule == "compared")"#,
        "wrap!(&rule)",
    ] {
        let source = format!(
            r#"fn run() {{ let rule = "initial text"; {inert}; Failure::Violation(0, rule); }}"#,
        );
        assert_ast_rules(ast_scan(&source), &["initial text"]);
    }
}

#[test]
fn ref_mut_patterns_invalidate_the_borrowed_rule_binding() {
    for write in [
        "match rule { ref mut slot => *slot = replace() }",
        "if let ref mut slot = rule { *slot = replace(); }",
        "while let ref mut slot = rule { *slot = replace(); break; }",
        "if ready && let ref mut slot = rule { *slot = replace(); }",
        "match 0 { _ if let ref mut slot = rule && { *slot = replace(); true } => {} _ => {} }",
        "match rule { #[cfg(option)] ref mut slot => *slot = replace(), _ => {} }",
        "match rule { ref mut rule => *rule = replace() }",
        "let other = match rule { ref mut slot => { *slot = replace(); \"other\" } }; consume(other);",
        "#[cfg(option)] let ref mut slot = rule; #[cfg(option)] { *slot = replace(); }",
    ] {
        let source =
            format!("fn run() {{ let mut rule = \"old\"; {write} Violation {{ rule }}; }}");
        assert_ast_refusal(&ast_scan(&source), "rule binding can be changed");
    }
    let returned = ast_fixture(
        &[(
            "net/world_tests/cluster.rs",
            r#"impl Cluster {
                fn binding_rule(&self) -> Option<&str> {
                    let mut rule = "old";
                    match rule { ref mut slot => { *slot = replace(); Some(rule) } }
                }
                fn check(&self) {
                    let rule = match self.binding_rule() { Some(rule) => rule, None => return };
                    Failure::Violation(0, rule);
                }
            }"#,
        )],
        false,
    )
    .scan();
    assert_ast_refusal(&returned, "rule binding can be changed");
    for inert in [
        "match rule { ref slot => consume(slot) }",
        "match rule { #[cfg(any())] ref mut slot => *slot = replace(), _ => {} }",
        "if let ref slot = rule { consume(slot); }",
        "match other { ref mut slot => *slot = replace() }",
        "for ref mut slot in [rule] { *slot = replace(); }",
        "#[cfg(any())] let ref mut slot = rule;",
    ] {
        let source = format!("fn run() {{ let rule = \"kept\"; {inert} Violation {{ rule }}; }}");
        assert_ast_rules(ast_scan(&source), &["kept"]);
    }
}

#[test]
fn methods_on_mutable_bindings_invalidate_rule_bindings() {
    for source in [
        r#"fn run() { let mut rule = "old"; rule.clone_from(&replace()); Violation { rule }; }"#,
        r#"fn run() { let mut rule = "old"; (rule).clone_from(&replace()); Violation { rule }; }"#,
        r#"fn run(mut rule: &str) { rule.clone_from(&"new"); Violation { rule }; }
           fn dispatch() { run("old"); }"#,
        r#"macro_rules! update { ($body:expr) => { $body }; }
           fn run() { let mut rule = "old"; update!(rule.clone_from(&"new")); Violation { rule }; }"#,
        r#"fn run() {
               let mut rule = "old";
               let slot = std::ptr::addr_of_mut!(rule);
               unsafe { *slot = "new" };
               Violation { rule };
           }"#,
        r#"macro_rules! set { ($place:ident) => { $place = "new" }; }
           fn run() { let mut rule = "old"; set!(rule); Violation { rule }; }"#,
        r#"macro_rules! both { ($first:expr, $second:expr) => { $first; $second }; }
           fn run() { let mut rule = "old"; both!(rule = "new", consume(0)); Violation { rule }; }"#,
    ] {
        assert_ast_refusal(&ast_scan(source), "rule binding can be changed");
    }
    for source in [
        r#"fn run() { let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let mut rule = "shadowed"; let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; { let mut rule = "inner"; rule.clone_from(&replace()); } Violation { rule }; }"#,
        r#"fn run(rule: &str) { consume(rule.len()); Violation { rule }; } fn dispatch() { run("kept"); }"#,
        r#"fn run() { let rule = "kept"; if choose() { return; } Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; wrap!(rule, consume(0)); Violation { rule }; }"#,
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
        assert_ast_refusal(&ast_scan(source), "unsupported rule block");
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
        assert_ast_rules(ast_scan(&source), &["module argument"]);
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
                "fixture.rs:2:51: conditional block function send",
                "fixture.rs:5:37: conditional block function caller",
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
            assert_ast_refusal(&report, "conditional block function send");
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
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(report.failures[0].ends_with(expected), "{report:?}");
    }
    for source in [
        r#"fn run() { let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let mut rule = "shadowed"; let rule = "kept"; Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; { let mut rule = "inner"; rule = "other"; } Violation { rule }; }"#,
    ] {
        assert_ast_rules(ast_scan(source), &["kept"]);
    }
    let report = ast_scan(
        "fn run() { let rule = match choice() { 1 => return_rule(), _ => \"real\" }; Failure::Violation(0, rule); }",
    );
    assert_eq!(report.rules.into_iter().collect::<Vec<_>>(), ["real"]);
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("unsupported rule expression"));
}

/// A forwarded function's rules are each value it returns in `Some(..)`
/// or `then_some(..)`; a returned helper call fails the scan, and so does
/// a forwarded function that returns no such value.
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
}

/// A forwarded return credits an operand only where its wrapper is the
/// prelude's `Some` or `bool::then_some`. A `Some` the file declares,
/// imports or reaches through a path, and a `then_some` on a receiver with
/// no boolean form, fail the scan at the return and credit no operand. A
/// macro whose tokens declare a wrapper name counts as a declaration. A
/// wrapper name another file declares fails the scan at its declaration.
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
    let some = "declares the forwarded wrapper name Some";
    let then_some = "declares the forwarded wrapper name then_some";
    for (items, body, declared) in [
        (
            "",
            r#"fn Some(_: &str) -> Option<&'static str> { None } Some("decoy")"#,
            Some(some),
        ),
        (
            "fn Some(_: &str) -> Option<&'static str> { None }",
            r#"Some("decoy")"#,
            Some(some),
        ),
        (quiet, r#"use quiet as Some; Some("decoy")"#, Some(some)),
        (
            quiet,
            r#"const Some: fn(&str) -> Option<&'static str> = quiet; Some("decoy")"#,
            Some(some),
        ),
        (
            "struct Decoy; impl Decoy { fn Some(_: &str) -> Option<&'static str> { None } }",
            r#"Decoy::Some("decoy")"#,
            Some(some),
        ),
        ("", r#"decoys::Some("decoy")"#, None),
        (picker, r#"Picker.then_some("decoy")"#, Some(then_some)),
        (
            picker,
            r#"Picker.any(|_| true).then_some("decoy")"#,
            Some(then_some),
        ),
        (
            "",
            r#"wrap! { fn Some(_: &str) -> Option<&'static str> { None } } Some("decoy")"#,
            Some(some),
        ),
        (
            "wrap! { impl Picker { fn then_some(self, _: &str) -> Option<&'static str> { None } } }",
            r#"Picker.any(|_| true).then_some("decoy")"#,
            Some(then_some),
        ),
        ("", r#"pick().then_some("decoy")"#, None),
        ("", r#"(!pick()).then_some("decoy")"#, None),
    ] {
        let scanned = ast_fixture(
            &[("net/world_tests/cluster.rs", &cluster(items, body))],
            false,
        )
        .scan();
        assert!(scanned.rules.is_empty(), "{body}: {scanned:?}");
        assert!(
            failed(&scanned, "unsupported forwarded return"),
            "{body}: {scanned:?}"
        );
        assert_eq!(
            scanned.failures.len(),
            1 + usize::from(declared.is_some()),
            "{body}: {scanned:?}"
        );
        if let Some(declared) = declared {
            assert!(failed(&scanned, declared), "{body}: {scanned:?}");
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
    assert_eq!(scanned.failures.len(), 1, "{scanned:?}");
    assert!(
        scanned.failures[0].starts_with("net/world_tests/picker.rs:4:27: "),
        "{scanned:?}"
    );
    assert!(failed(&scanned, then_some), "{scanned:?}");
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
fn disabled_wrapper_declarations_leave_forwarding_in_scope() {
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
    assert_ast_rules(
        ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan(),
        &["boolean rule", "prelude rule"],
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
