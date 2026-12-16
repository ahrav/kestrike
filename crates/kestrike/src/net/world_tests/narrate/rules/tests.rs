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
    /// The named function's one-argument `Some` and `then_some` calls supply the rules.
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
    for header in [
        "Kind, const RULE_TEXT: &str",
        "< const RULE_TEXT: &str",
        "[tag] const RULE_TEXT: &str",
        "const RULE_TEXT",
        "'const RULE_TEXT",
    ] {
        let parent = format!(
            "wrap! {{ {header} = \"hidden\"; }}\nfn raise() {{ Failure::Violation(0, RULE_TEXT); }}"
        );
        let remote = "const RULE_TEXT: &str = \"remote\";";
        let input = [
            ("fixture.rs".into(), parent),
            ("remote.rs".into(), remote.into()),
        ];
        let report = syntax::Corpus::new(&input, false).scan();
        assert!(report.rules.is_empty(), "{header}: {report:?}");
        assert_eq!(
            report.failures,
            ["fixture.rs:1:1: opaque wrap can declare rule constant RULE_TEXT"]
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
            "macro_rules",
        ),
        (
            "macro_rules! declare { () => { const RULE_TEXT: ::text::Rule = \"hidden\"; }; }",
            "1:1",
            "macro_rules",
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
    for (block, rule) in [
        ("const RULE_TEXT: &str = \"inner\";", Some("inner")),
        (
            "const RULE_TEXT: &str = \"inner\"; show!(RULE_TEXT);",
            Some("inner"),
        ),
        (
            "#[cfg(any())] const RULE_TEXT: &str = \"inner\";",
            Some("own"),
        ),
        ("wrap! { const RULE_TEXT: &str = \"hidden\"; }", None),
        (
            "wrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; } }",
            None,
        ),
        (
            "wrap! { impl Kind { const RULE_TEXT: &str = \"hidden\"; } }",
            None,
        ),
        ("wrap! { static RULE_TEXT: &str = \"hidden\"; }", None),
        (
            "outer! { wrap! { const RULE_TEXT: &str = \"hidden\"; } }",
            None,
        ),
        ("wrap! { const RULE_TEXT = \"hidden\"; }", None),
        ("wrap!(Kind, const RULE_TEXT: &str = \"hidden\");", None),
        ("declare!(RULE_TEXT);", None),
        (
            "macro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            None,
        ),
        (
            "#[cfg(any())] wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            Some("own"),
        ),
        ("wrap! { fn inner() {} }", Some("own")),
        ("show!(OTHER_TEXT);", Some("own")),
        (
            "#[cfg(not(unix))] const RULE_TEXT: &str = \"other\"; #[cfg(unix)] declare!(RULE_TEXT);",
            None,
        ),
        (
            "#[cfg_attr(unix, cfg(any()))] const RULE_TEXT: &str = \"other\"; #[cfg(unix)] declare!(RULE_TEXT);",
            None,
        ),
        (
            "const RULE_TEXT: &str = \"inner\"; #[cfg(unix)] show!(RULE_TEXT);",
            Some("inner"),
        ),
        (
            "#[cfg(any())] macro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            Some("own"),
        ),
    ] {
        let source = format!(
            "const RULE_TEXT: &str = \"own\";\nfn caller() {{\n{block}\nFailure::Violation(0, RULE_TEXT);\n}}"
        );
        let report = scan(&[("fixture.rs", &source)], false);
        if let Some(rule) = rule {
            assert_eq!(report.rules, [String::from(rule)].into(), "{block}");
            assert!(report.failures.is_empty(), "{block}: {report:?}");
        } else {
            assert!(report.rules.is_empty(), "{block}: {report:?}");
            assert_eq!(
                report.failures,
                ["fixture.rs:4:1: a macro's input declares the rule constant"],
                "{block}"
            );
        }
    }
    for (source, failure) in [
        (
            "fn caller() {\nFailure::Violation(0, RULE_TEXT);\nwrap! { const RULE_TEXT: &str = \"hidden\"; }\n}",
            "fixture.rs:3:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nwrap! { const RULE_TEXT: &str = \"hidden\"; }\nfn inner() {\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "fixture.rs:5:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "fixture.rs:7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn inner() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "fixture.rs:7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst rule_text: &str = \"inner\";\n{\nwrap! { const rule_text: &str = \"hidden\"; }\nFailure::Violation(0, rule_text);\n}\n}",
            "fixture.rs:6:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst rule_text: &str = \"inner\";\n{\ndeclare!(rule_text);\nFailure::Violation(0, rule_text);\n}\n}",
            "fixture.rs:6:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nlet rule = \"old\";\n{\nwrap! { static rule: &str = \"hidden\"; }\nViolation { rule };\n}\n}",
            "fixture.rs:6:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nlet rule = \"old\";\n{\nwrap!([tag] static mut rule: &str = \"hidden\";);\nViolation { rule };\n}\n}",
            "fixture.rs:6:13: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nwrap! { macro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; } }\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "fixture.rs:7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            "fixture.rs:8:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn inner() {\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            "fixture.rs:8:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\ndefine!(hide, RULE_TEXT);\n{\nconst RULE_TEXT: &str = \"inner\";\n{\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}",
            "fixture.rs:8:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nFailure::Violation(0, RULE_TEXT);\n}",
            "fixture.rs:5:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\nwrap! { macro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; } }\nFailure::Violation(0, RULE_TEXT);\n}",
            "fixture.rs:5:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\n{\nconst RULE_TEXT: &str = \"inner\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "fixture.rs:6:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nfn inner() {\nconst RULE_TEXT: &str = \"inner\";\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "fixture.rs:6:1: a macro's input declares the rule constant",
        ),
    ] {
        let source = format!("const RULE_TEXT: &str = \"own\";\n{source}");
        let report = scan(&[("fixture.rs", &source)], false);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures, [failure], "{source}");
    }
    let source = "const RULE_TEXT: &str = \"own\";\nfn caller() {\nmacro_rules! hide { () => { const RULE_TEXT: &str = \"hidden\"; }; }\nmod inner {\nconst RULE_TEXT: &str = \"inner\";\nfn run() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}\n}";
    let report = scan(&[("fixture.rs", source)], false);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:8:1: a macro's input declares the rule constant"]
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
    let refusal = "a configuration attribute can remove the rule constant";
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
            "7:1: a macro's input declares the rule constant",
        ),
        (
            "fn caller() {\nconst RULE_TEXT: &str = \"inner\";\ndefine!(hide, RULE_TEXT);\nfn inner() {\nhide!();\nFailure::Violation(0, RULE_TEXT);\n}\n}",
            "7:1: a macro's input declares the rule constant",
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
            &[
                "fixture.rs:2:1: opaque macro_rules can declare rule constant RULE_TEXT",
                "fixture.rs:4:7: opaque macro definition can declare rule constant RULE_TEXT",
            ][..],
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
/// A sink of the declaring file that reads a constant of `inner.rs` fails at that constant, and
/// the scanner credits the same sink with `"inner"` in the `plain` fixture.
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
    let report = ast_fixture(&[("lib.rs", plain), ("inner.rs", gated)], false).scan();
    assert_eq!(report.rules, [String::from("inner")].into());
    assert!(report.failures.is_empty(), "{report:?}");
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
        ["b.rs:1:11: an enclosing block's macro can declare constants of this module"]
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
fn a_block_import_named_for_a_module_helper_fails_the_scan() {
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); } macro_rules! wrap { ($($t:tt)*) => {}; } mod provider { pub type other = u32; }";
    let fixture =
        |block: &str| format!("{send}\npub fn run() {{\nsend(\"kept\");\n{{\n{block}\n}}\n}}");
    for (block, failures) in [
        (
            "use crate::provider::other as send;\nsend(\"hidden call\");",
            &["fixture.rs:6:1: send may name a block import"][..],
        ),
        (
            "use crate::provider::other as send;\nlet _: send = 0;\nwrap! { const send: u8 = 0; }\nsend(\"hidden call\");",
            &[
                "fixture.rs:4:1: opaque block macro can call helper send",
                "fixture.rs:8:1: send may name a block import",
            ][..],
        ),
        (
            "use crate::provider::other as send;\n{\nwrap! { const send: u8 = 0; }\nsend(\"hidden call\");\n}",
            &["fixture.rs:6:1: opaque block macro can call helper send"][..],
        ),
        (
            "use crate::provider::other as send;\ntake(send);",
            &["fixture.rs:6:6: send used other than as a call"][..],
        ),
        (
            "let send = |_: &'static str| {};\n{\nuse crate::fixture::send;\nsend(\"missing\");\n}",
            &["fixture.rs:7:21: send used other than as a call"][..],
        ),
        (
            "let send = 0;\n{\nuse crate::fixture::send;\nsend(\"missing\");\n}",
            &["fixture.rs:7:21: send used other than as a call"][..],
        ),
        (
            "#[cfg(not(unix))] const send: fn(&'static str) = ignore;\nsend(\"uncataloged\");",
            &["fixture.rs:6:1: send may name a gated block constant"][..],
        ),
        (
            "#[cfg(not(unix))] const send: fn(&'static str) = ignore;\ntake(send);",
            &["fixture.rs:6:6: send used other than as a call"][..],
        ),
    ] {
        let report = ast_scan(&fixture(block));
        assert_eq!(report.rules, [String::from("kept")].into(), "{block}");
        assert_eq!(report.failures, failures, "{block}");
    }
    for (block, rules) in [
        (
            "use crate::provider::other as post;\nsend(\"imported\");",
            &["imported", "kept"][..],
        ),
        (
            "let send = pick();\n{\nuse crate::provider::other as send;\nsend(\"local\");\n}",
            &["kept"][..],
        ),
    ] {
        assert_ast_rules(ast_scan(&fixture(block)), rules);
    }
}

/// The scanner reports a failure when a block macro can declare a constant named `send` and the
/// block references `send`. The scanner attributes `send("kept")` outside the block to the
/// module helper. When a block's `macro_rules!` definition holds `const send` and the block
/// calls `send`, the scanner reports the block's failure and a failure at the definition.
#[test]
fn a_block_macro_item_named_for_a_module_helper_fails_the_scan() {
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); } macro_rules! wrap { ($($t:tt)*) => {}; }";
    let marker = "fixture.rs:4:1: opaque block macro can call helper send";
    for (block, failures) in [
        (
            "wrap! { const send: u8 = 0; }\nsend(\"hidden call\");",
            &[marker][..],
        ),
        ("wrap! { const send: u8 = 0; }\ntake(send);", &[marker][..]),
        (
            "wrap! { const send: u8 = 0; }\nfn inner() {\nsend(\"nested call\");\n}",
            &[marker][..],
        ),
        (
            "macro_rules! hide { () => { const send: u8 = 0; }; }\nsend(\"hidden call\");",
            &[
                marker,
                "fixture.rs:5:1: opaque macro_rules can call helper send",
            ][..],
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
            "1:1: opaque macro_rules can hide a rule sink or module declaration",
        ),
        (
            "const NOTE: &str = stringify!(#[path = r\"child.rs\"] mod real;);",
            "1:20: opaque stringify can hide a rule sink or module declaration",
        ),
        (
            "#[doc = stringify!(#[path = r\"child.rs\"] mod real;)] pub fn hold() {}",
            "1:9: opaque stringify can hide a rule sink or module declaration",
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

fn assert_ast_rules(report: syntax::Report, expected: &[&str]) {
    assert!(report.failures.is_empty(), "{report:#?}");
    let found: Vec<_> = report.rules.iter().map(String::as_str).collect();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(found, expected);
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
            }
            forward("closure again");
        }
        fn other() { forward("function"); }
    "#;
    assert_ast_rules(
        ast_scan(text),
        &["block item", "closure", "closure again", "function"],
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
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"fn raise() { wrap!([tag], Violation { r#rule: "hidden" }); }"#,
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"opaque!(#[path = "child.rs"] mod child; [trailing]);"#,
            "opaque opaque can hide a rule sink or module declaration",
        ),
        (
            r#"#[doc = stringify!(#[path = "child.rs"] mod child;)] fn mark() {}"#,
            "opaque stringify can hide a rule sink or module declaration",
        ),
        (
            r#"fn raise() { wrap!(use Failure::Violation; [tag]); }"#,
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"wrap!(Failure, Violation, "hidden");"#,
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"wrap!(tag, type Alias = Failure;);"#,
            "opaque wrap can hide a rule sink or module declaration",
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
        ("fn run() { use crate::rules::{r#SAVED as Kept}; }", true),
        ("fn run() { emit(r#SAVED); }", true),
        ("const SAVED_MORE: &str = \"different\";", false),
        (
            r#"fn run() { show(b"actual rule", c"actual rule", r"actual rule"); }"#,
            false,
        ),
        (r#"fn run() { emit("actual\x20rule"); }"#, true),
        (r#"fn run() { emit("actual rule"suffix); }"#, true),
    ] {
        let corpus = ast_fixture(&[("net/world_tests/histories/check.rs", source)], false);
        assert_eq!(
            corpus.writes(
                |path| path.starts_with("net/world_tests/histories"),
                "actual rule",
                &constants
            ),
            writes,
            "{source}"
        );
    }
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
                ready().then_some("rule from then_some")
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
            "let rule = match x { _ => { let rule = \"inner\"; rule } }; Violation { rule };",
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
fn trait_helpers_and_function_values_receive_diagnostics() {
    for source in [
        "trait T { fn send(&self, rule: &str) { Violation { rule }; } }",
        "impl Trait for Type { fn send(&self, rule: &str) { Violation { rule }; } }",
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
            "a configuration attribute can remove the rule binding",
        ),
        (
            r#"fn run() { wrap! { const rule: &str = "hidden"; } #[cfg(unix)] let rule = "old"; Violation { rule }; }"#,
            "a configuration attribute can remove the rule binding",
        ),
        (
            r#"fn run() { let rule = "old"; { #[cfg(unix)] let rule = "new"; Violation { rule }; } }"#,
            "a configuration attribute can remove the rule binding",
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
        [
            "fixture.rs:2:45: pattern macro bind_mut can bind a rule name",
            "fixture.rs:2:82: rule binding can be changed"
        ]
    );
    for (source, failures) in [
        (
            r#"fn run(found: Option<&str>) { let rule = "old"; match found { Some(bind_mut!(rule)) => { Violation { rule }; } None => {} } }"#,
            [
                "fixture.rs:2:102: rule binding can be changed",
                "fixture.rs:2:68: pattern macro bind_mut can bind a rule name",
            ],
        ),
        (
            r#"fn run(found: Option<&str>) { let rule = "old"; if let Some(bind_mut!(rule)) = found { Violation { rule }; } }"#,
            [
                "fixture.rs:2:100: rule binding can be changed",
                "fixture.rs:2:61: pattern macro bind_mut can bind a rule name",
            ],
        ),
        (
            r#"fn run() { let rule = "old"; for bind_mut!(rule) in list() { Violation { rule }; } }"#,
            [
                "fixture.rs:2:34: pattern macro bind_mut can bind a rule name",
                "fixture.rs:2:74: rule binding can be changed",
            ],
        ),
        (
            r#"fn run(bind_mut!(rule): &str) { Violation { rule }; } fn dispatch() { run("old"); }"#,
            [
                "fixture.rs:2:45: unresolved rule rule in run",
                "fixture.rs:2:8: pattern macro bind_mut can bind a rule name",
            ],
        ),
        (
            r#"fn run() { let rule = "old"; let send = |bind_mut!(rule): &str| Violation { rule }; send("new"); }"#,
            [
                "fixture.rs:2:42: pattern macro bind_mut can bind a rule name",
                "fixture.rs:2:77: rule binding can be changed",
            ],
        ),
    ] {
        let report = ast_scan(&format!(
            "macro_rules! bind_mut {{ ($p:ident) => {{ mut $p }}; }}\n{source}"
        ));
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures, failures, "{source}");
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
        b.then_some("y")"##,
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
    let scanned = forwarding("None");
    assert!(
        failed(&scanned, "the forwarded function returns no rule"),
        "{:?}",
        scanned.failures
    );
    let source = "fn binding_rule() -> Option<&'static str> { Some(\"decoy\") }\npub fn check() {\nmacro_rules! choose { () => { use self::provider::rule; }; }\nchoose!();\nlet _ = Violation { rule };\n}";
    let scanned = ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    assert!(scanned.rules.is_empty(), "{scanned:?}");
    assert_eq!(
        scanned.failures,
        ["net/world_tests/cluster.rs:5:21: a macro's input declares the rule constant"]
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
    for import in [
        "use {std::fmt::Debug, send as alias};",
        "use send as alias;",
    ] {
        let report = ast_scan(&format!(
            r#"fn outer() {{ fn send(rule: &str) {{ Violation {{ rule }}; }} {import} alias("actual"); }}"#
        ));
        assert!(report.rules.is_empty(), "{import}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{import}: {report:?}");
        assert!(
            report.failures[0].ends_with("send used other than as a call"),
            "{import}: {report:?}"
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
    for (source, rule) in [
        (
            "impl Type { wrap! { fn send(&self, rule: &str) { Violation { rule }; } } fn run(&self) { self.send(\"inherent\"); } }",
            "inherent",
        ),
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
        "static mut RULE_TEXT: &str = \"local\";",
        "use other::DEFAULT as RULE_TEXT;",
        "use other::{Marker, DEFAULT as RULE_TEXT};",
        "unsafe extern \"C\" { static RULE_TEXT: &'static str; }",
    ];
    let opaque = "opaque wrap can declare rule constant RULE_TEXT";
    let in_block = "a macro's input declares the rule constant";
    let refused = |local: &str, ending: &str| {
        let report = ast_fixture(&[("fixture.rs", local), ("remote.rs", remote)], false).scan();
        assert!(report.rules.is_empty(), "{local}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{local}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{local}: {report:?}");
    };
    for declaration in declarations {
        refused(
            &format!("fn run() {{ wrap! {{ {declaration} }} Failure::Violation(0, RULE_TEXT); }}"),
            in_block,
        );
        for local in [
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
        refused(
            &format!("{input}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}"),
            opaque,
        );
        refused(
            &format!("fn run() {{ {input} Failure::Violation(0, RULE_TEXT); }}"),
            in_block,
        );
    }
    // At module scope, the scanner treats `'static` as a lifetime and `RULE_TEXT::Type` as a
    // path, so it credits the remote constant. Inside `run`, either macro input blocks credit.
    for input in [
        "wrap!([tag] where &'static RULE_TEXT: Send);",
        "wrap!([tag] static RULE_TEXT::Type);",
    ] {
        let local = format!("{input}\nfn run() {{ Failure::Violation(0, RULE_TEXT); }}");
        assert_ast_rules(
            ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan(),
            &["remote"],
        );
        refused(
            &format!("fn run() {{ {input} Failure::Violation(0, RULE_TEXT); }}"),
            in_block,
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
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].ends_with("unsupported named rule source"),
        "{report:?}"
    );
    for source in [
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use crate::fixture::send; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use std::fmt::Debug; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use other::DEFAULT as _; send(\"imported\"); } }",
        "fn send(rule: &str) { Violation { rule }; } fn run() { { use crate::fixture::send as send; send(\"imported\"); } }",
        "fn run() { fn send(rule: &str) { Violation { rule }; } { use other::post; send(\"imported\"); } }",
    ] {
        assert_ast_rules(ast_scan(source), &["imported"]);
    }
    for source in [
        "fn run() { fn send(rule: &str) { Violation { rule }; } { use other::send; send(\"decoy\"); } }",
        "fn run() { let send = |rule: &str| { Violation { rule }; }; { use other::send; send(\"decoy\"); } }",
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(
            report.failures[0].ends_with("send may name a block import"),
            "{source}: {report:?}"
        );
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
/// that name, records the import's target as a use of the name.
#[test]
fn an_alias_of_its_own_spelling_records_the_import_target() {
    let helper = "fn send(rule: &str) { Violation { rule }; }";
    for (path, source, ending) in [
        (
            "fixture.rs",
            format!(
                "{helper}\nmod child {{ use super::send as send; pub fn run() {{ self::send(\"new rule\"); }} }}"
            ),
            "send used other than as a call",
        ),
        (
            "lib.rs",
            format!(
                "{helper}\nfn run() {{ fn send(_: u32) {{}} {{ use crate::send as send; send(\"actual\"); }} }}"
            ),
            "send used other than as a call",
        ),
        (
            "fixture.rs",
            "use model::Failure as Failure;\nfn run() { <Failure>::Violation(0, \"new rule\"); }"
                .to_owned(),
            "renames Failure or imports its variants",
        ),
        (
            "fixture.rs",
            "fn run() { use model::Failure as Failure; <Failure>::Violation(0, \"new rule\"); }"
                .to_owned(),
            "renames Failure or imports its variants",
        ),
    ] {
        let report = ast_fixture(&[(path, &source)], false).scan();
        assert!(report.rules.is_empty(), "{source}: {report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(report.failures[0].ends_with(ending), "{source}: {report:?}");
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
