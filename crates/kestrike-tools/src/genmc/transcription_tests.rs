use std::fs;

use super::{calls, package_path, transcription_drift};
use crate::genmc::case::tests::root;
use crate::genmc::refusal::{Code, Error};
use crate::json::parse;
use crate::paths::tests::Scratch;

#[test]
fn a_kernel_path_joins_the_package_as_a_path_join_does() {
    assert_eq!(package_path("", "src/k.rs"), "src/k.rs");
    assert_eq!(package_path("/", "src/k.rs"), "/src/k.rs");
    assert_eq!(
        package_path("verification/genmc/packages/kernels", "src/k.rs"),
        "verification/genmc/packages/kernels/src/k.rs"
    );
}

#[test]
fn an_empty_package_reads_kernel_files_under_the_root_and_a_root_package_is_refused() {
    let scratch = Scratch::new("transcription-package");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    fs::copy(
        root().join("verification/genmc/packages/kernels/src/grace_kernel.rs"),
        scratch.0.join("src/grace_kernel.rs"),
    )
    .expect("the kernel copies");
    let declared = |package: &str| {
        parse(&format!(
            r#"{{"package": "{package}", "transcribed": [], "bindings": [],
                "strengths": [{{"file": "src/grace_kernel.rs", "impl": "impl ModelStrength for Sequential"}}]}}"#
        ))
        .expect("JSON")
    };
    let unbound: Vec<String> = ["BOUND_LOAD", "CLAIM_LOAD", "CLAIM_RAISE", "COMMIT", "OBSERVE"]
        .iter()
        .map(|constant| {
            format!(
                "src/grace_kernel.rs transcribes {constant} in its strength and no binding entry binds it"
            )
        })
        .collect();
    assert_eq!(
        transcription_drift(&declared(""), &scratch.0).expect("the kernel reads"),
        unbound
    );
    match transcription_drift(&declared("/"), &scratch.0) {
        Err(Error::Refusal(refusal)) => assert_eq!(
            (refusal.code(), refusal.reason()),
            (
                Code::ToolFailure,
                "the declared file '/src/grace_kernel.rs' is absolute"
            )
        ),
        other => panic!("the file /src/grace_kernel.rs is refused, not {other:?}"),
    }
}

/// A declared file of a strength or of a binding's production or kernel side that is absolute, holds a
/// `..` component or is a link to a file outside the checkout is refused before it is read: the file
/// outside holds bytes that are no UTF-8, which a read would report as a value error, and the check
/// returns the tool failure that names the path it joined. In each control the declaration names the
/// same bytes inside the checkout, and the read reports them.
#[test]
fn a_declared_file_out_of_the_checkout_is_refused_unread() {
    let scratch = Scratch::new("transcription-outside");
    let root = scratch.0.join("top");
    fs::create_dir_all(root.join("package/src")).expect("the package is made");
    fs::create_dir_all(root.join("crates")).expect("the crate is made");
    let outside = scratch.0.join("outside.rs");
    fs::write(&outside, b"\xff\n").expect("the file writes");
    for inside in ["package/src/in.rs", "crates/in.rs"] {
        fs::write(root.join(inside), b"\xff\n").expect("the file writes");
    }
    for link in ["package/src/link.rs", "crates/link.rs"] {
        std::os::unix::fs::symlink(&outside, root.join(link)).expect("the link is made");
    }
    let strength = |file: &str| {
        format!(
            r#"{{"package": "package", "transcribed": [], "bindings": [],
                "strengths": [{{"file": "{file}", "impl": "impl S for T"}}]}}"#
        )
    };
    let binding = |side: &str, file: &str| {
        format!(
            r#"{{"package": "package", "transcribed": ["{file}"], "bindings": [
                {{"id": "b", "kind": "load", "operands": [], "orderings": [],
                  "{side}": {{"file": "{file}", "scope": [], "call": "x.load"}}}}]}}"#
        )
    };
    let absolute = outside.display().to_string();
    let rows: [(String, String, &str); 9] = [
        (strength(&absolute), absolute.clone(), "is absolute"),
        (
            strength("../../outside.rs"),
            "package/../../outside.rs".to_owned(),
            "holds a .. component",
        ),
        (
            strength("src/link.rs"),
            "package/src/link.rs".to_owned(),
            "leaves the checkout through a link",
        ),
        (
            binding("kernel", &absolute),
            absolute.clone(),
            "is absolute",
        ),
        (
            binding("kernel", "src/../src/in.rs"),
            "package/src/../src/in.rs".to_owned(),
            "holds a .. component",
        ),
        (
            binding("kernel", "src/link.rs"),
            "package/src/link.rs".to_owned(),
            "leaves the checkout through a link",
        ),
        (
            binding("production", &absolute),
            absolute.clone(),
            "is absolute",
        ),
        (
            binding("production", "../outside.rs"),
            "../outside.rs".to_owned(),
            "holds a .. component",
        ),
        (
            binding("production", "crates/link.rs"),
            "crates/link.rs".to_owned(),
            "leaves the checkout through a link",
        ),
    ];
    for (declared, named, reason) in rows {
        match transcription_drift(&parse(&declared).expect("JSON"), &root) {
            Err(Error::Refusal(refusal)) => assert_eq!(
                (refusal.code(), refusal.reason()),
                (
                    Code::ToolFailure,
                    format!("the declared file '{named}' {reason}").as_str()
                ),
                "{declared}"
            ),
            other => panic!("{declared}: a refusal, not {other:?}"),
        }
    }
    for declared in [
        strength("src/in.rs"),
        binding("kernel", "src/in.rs"),
        binding("production", "crates/in.rs"),
    ] {
        assert!(
            matches!(
                transcription_drift(&parse(&declared).expect("JSON"), &root),
                Err(Error::Value(_))
            ),
            "{declared} is read"
        );
    }
}

const PRODUCTION: &str = "use core::sync::atomic::compiler_fence as fence;

fn nested_generic() {
    cell.load::<A<B>>(Ordering::SeqCst);
    cell.load(Ordering::SeqCst);
}

fn named_ordering() {
    word.compare_exchange(old, new, OTHER, Ordering::Acquire);
}

fn two_loads() {
    cell.load(Ordering::SeqCst);
    cell.load(Ordering::Relaxed);
}

fn qualified() {
    other::claim(record);
}

fn aliased() {
    fence(Ordering::Release);
}

fn outer() {
    fn inner() {
        cell.load(Ordering::SeqCst);
    }
}

fn own_anchor() {
    cell.store(v, Ordering::Release);
}

fn weakened() {
    cell.load(Ordering::SeqCst);
}
";

const STRENGTH: &str = "struct Sequential;

impl ModelStrength for Sequential {
    const LOAD: Ordering = Ordering::Relaxed;
    const LOAD: Ordering = Ordering::SeqCst;
}

fn read() {
    CELL.load(S::LOAD);
}
";

const STRENGTHS: &str = r#"[{"file": "src/k.rs", "impl": "impl ModelStrength for Sequential"}]"#;

/// A scratch checkout with one production file `src/p.rs` and one kernel file `kernels/src/k.rs`.
fn planted() -> Scratch {
    let scratch = Scratch::new("transcription-rules");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    fs::create_dir_all(scratch.0.join("kernels/src")).expect("the directory is made");
    fs::write(scratch.0.join("src/p.rs"), PRODUCTION).expect("the source writes");
    fs::write(scratch.0.join("kernels/src/k.rs"), STRENGTH).expect("the kernel writes");
    scratch
}

/// The drift of a declaration that holds `binding` alone, with the production file listed as
/// `src/p.rs/`, and the strength of `kernels/src/k.rs` when `strengths` holds.
fn drift_of(root: &std::path::Path, binding: &str, strengths: bool) -> Vec<String> {
    let strengths = if strengths { STRENGTHS } else { "[]" };
    let declared = parse(&format!(
        r#"{{"package": "kernels", "transcribed": ["src/p.rs/"], "strengths": {strengths},
            "bindings": [{binding}]}}"#
    ))
    .expect("JSON");
    transcription_drift(&declared, root).expect("the sources read")
}

fn production(id: &str, kind: &str, operands: &str, orderings: &str, site: &str) -> String {
    format!(
        r#"{{"id": "{id}", "kind": "{kind}", "operands": {operands}, "orderings": {orderings},
            "production": {{"file": "src/p.rs/", {site}}}}}"#
    )
}

/// Each binding below resolves against the planted sources with no drift: the check reads callees,
/// operands and anchors as text, so each row stands where the source differs from the binding in a way
/// that text does not show.
#[test]
fn the_text_rules_accept_what_the_spelling_of_a_call_does_not_show() {
    let scratch = planted();
    #[rustfmt::skip]
    let rows = [
        ("a call with a nested generic argument is no occurrence",
         production("nested-generic", "load", "[]", r#"["SeqCst"]"#, r#""scope": ["fn nested_generic"], "call": "cell.load""#)),
        ("a named ordering in an ordering slot is an operand",
         production("named-ordering", "cas", r#"["old", "new", "OTHER"]"#, r#"["Acquire"]"#,
                    r#""scope": ["fn named_ordering"], "call": "word.compare_exchange""#)),
        ("the first operand-matching occurrence gives the orderings",
         production("first-match", "load", "[]", r#"["SeqCst"]"#,
                    r#""scope": ["fn two_loads"], "call": "cell.load", "among": 2, "matching": 2"#)),
        ("a callee matches as the last segment of another path",
         production("qualified", "call", r#"["record"]"#, "[]", r#""scope": ["fn qualified"], "call": "claim""#)),
        ("a fence is its callee's name whatever the import binds",
         production("aliased", "fence", "[]", r#"["Release"]"#, r#""scope": ["fn aliased"], "call": "fence""#)),
        ("a call inside a nested fn counts in the outer scope",
         production("nested-fn", "load", "[]", r#"["SeqCst"]"#, r#""scope": ["fn outer"], "call": "cell.load""#)),
        ("an after anchor at the operation's own offset holds",
         production("own-anchor", "store", r#"["v"]"#, r#"["Release"]"#,
                    r#""scope": ["fn own_anchor"], "call": "cell.store", "after": ["own-anchor"]"#)),
        ("a binding with neither side checks nothing",
         r#"{"id": "no-side", "kind": "load", "operands": [], "orderings": ["SeqCst"]}"#.to_owned()),
    ];
    for (rule, binding) in rows {
        assert_eq!(
            drift_of(&scratch.0, &binding, false),
            Vec::<String>::new(),
            "{rule}"
        );
    }
}

/// A strength that defines one constant twice resolves it by its last definition.
#[test]
fn a_strength_constant_defined_twice_takes_its_last_definition() {
    let scratch = planted();
    let binding = r#"{"id": "strength", "kind": "load", "operands": [], "orderings": ["SeqCst"],
        "kernel": {"file": "src/k.rs", "scope": ["fn read"], "call": "CELL.load"}}"#;
    assert_eq!(drift_of(&scratch.0, binding, true), Vec::<String>::new());
    fs::write(
        scratch.0.join("kernels/src/k.rs"),
        STRENGTH
            .replace("Relaxed", "Other")
            .replace("SeqCst", "Relaxed")
            .replace("Other", "SeqCst"),
    )
    .expect("the kernel writes");
    assert_eq!(
        drift_of(&scratch.0, binding, true),
        ["strength: the kernel orderings are ['Relaxed'], bound ['SeqCst']"]
    );
}

/// The sources come from the root the caller names, and a path with a trailing `/` reads its file:
/// weakening the planted source alone drifts the binding.
#[test]
fn the_sources_are_read_under_the_given_root() {
    let scratch = planted();
    let binding = production(
        "weakened",
        "load",
        "[]",
        r#"["SeqCst"]"#,
        r#""scope": ["fn weakened"], "call": "cell.load""#,
    );
    assert_eq!(drift_of(&scratch.0, &binding, false), Vec::<String>::new());
    fs::write(
        scratch.0.join("src/p.rs"),
        PRODUCTION.replace(
            "fn weakened() {\n    cell.load(Ordering::SeqCst)",
            "fn weakened() {\n    cell.load(Ordering::Acquire)",
        ),
    )
    .expect("the source writes");
    assert_eq!(
        drift_of(&scratch.0, &binding, false),
        ["weakened: the production orderings are ['Acquire'], bound ['SeqCst']"]
    );
}

/// A callee is found as literal text at each start that no word character, `.` or `$` precedes, with an
/// optional `::<...>` before its `(`; each offset is the byte offset of that `(`. A rejected start moves
/// one code point on, so an overlapping occurrence is still found, and a callee of any length is text:
/// one of a million characters, past the size a pattern compiled from it may take, is found 0 times.
#[test]
fn a_callee_is_found_as_literal_text_at_its_boundaries() {
    #[rustfmt::skip]
    let rows: [(&str, &str, &[usize]); 6] = [
        ("f(a);g.f(b);$f(c);\u{e9}f(d);f::<A,B>(e);f::<A(", "f", &[1, 33]),
        ("f::f::f(x)", "f::f", &[7]),
        ("a(b)(c)", "", &[4]),
        ("xf(1) f (2) f(3)", "f", &[13]),
        ("\u{e9}(f(", "f", &[4]),
        ("f::<x>y(", "f", &[]),
    ];
    for (scope, call, wanted) in rows {
        assert_eq!(calls(scope, call), wanted, "{scope} {call}");
    }
    assert_eq!(
        calls("call(a)", &"x".repeat(1_000_000)),
        Vec::<usize>::new()
    );
    let scratch = planted();
    let long = "x".repeat(1_000_000);
    let binding = production(
        "long",
        "call",
        "[]",
        "[]",
        &format!(r#""scope": ["fn weakened"], "call": "{long}""#),
    );
    assert_eq!(
        drift_of(&scratch.0, &binding, false),
        [format!(
            "long: the production {long} appears 0 times in fn weakened"
        )]
    );
}

/// The production file of a binding is looked up in `transcribed` as Python's `in` looks: an object's keys
/// stand for the files and a text holds each file it spells; a container without a bound file drifts, and
/// a number is no container.
#[test]
fn the_transcribed_files_are_a_membership_as_python_reads_one() {
    let declared = crate::genmc::case::tests::declaration();
    let crate::json::Value::Object(object) = &declared else {
        panic!("the declaration is an object");
    };
    let Some(crate::json::Value::Array(files)) = object.get("transcribed") else {
        panic!("the declaration lists its transcribed files");
    };
    let names: Vec<String> = files
        .iter()
        .map(|file| crate::python::str_of(file).to_string())
        .collect();
    let keyed = |names: &[String]| {
        let members: Vec<String> = names.iter().map(|name| format!("\"{name}\": 0")).collect();
        format!("{{{}}}", members.join(", "))
    };
    let replaced = |transcribed: &str| {
        let mut changed = declared.clone();
        let crate::json::Value::Object(object) = &mut changed else {
            panic!("the declaration is an object");
        };
        object.insert("transcribed", parse(transcribed).expect("JSON"));
        changed
    };
    let checked = |transcribed: &str| super::check_transcription(&root(), &replaced(transcribed));
    assert!(checked(&keyed(&names)).is_ok());
    assert!(checked(&format!("\"{}\"", names.join(" "))).is_ok());
    let missing = checked(&keyed(&names[1..]));
    match missing {
        Err(Error::Refusal(refusal)) => assert!(
            refusal
                .reason()
                .contains("is not among the transcribed files"),
            "{}",
            refusal.reason()
        ),
        other => panic!("a drift, not {other:?}"),
    }
    assert!(matches!(checked("7"), Err(Error::Type(_))));
}

/// The counts `among` and `matching` compare with the occurrences as Python's `!=` compares numbers:
/// a float or a boolean of the count's value is that count, and a text, a `NaN` or another value is
/// not. Each row is the drift of one binding of the planted source; over the one call of `fn weakened`
/// each count is tried alone, the other at its default of 1.
#[test]
fn an_occurrence_count_is_a_number_by_its_value_whatever_its_json_kind() {
    let scratch = planted();
    let two_loads = |counts: &str| {
        let site = format!(r#""scope": ["fn two_loads"], "call": "cell.load", {counts}"#);
        drift_of(
            &scratch.0,
            &production("first-match", "load", "[]", r#"["SeqCst"]"#, &site),
            false,
        )
    };
    let one_load = |counts: &str| {
        let site = format!(r#""scope": ["fn weakened"], "call": "cell.load", {counts}"#);
        drift_of(
            &scratch.0,
            &production("weakened", "load", "[]", r#"["SeqCst"]"#, &site),
            false,
        )
    };
    let appears = ["first-match: the production cell.load appears 2 times in fn two_loads"];
    let operands = ["first-match: the production cell.load operands are [[], []], bound []"];
    let none: [&str; 0] = [];
    #[rustfmt::skip]
    let rows: [(&str, &[&str]); 11] = [
        (r#""among": 2, "matching": 2"#, &none),
        (r#""among": 2.0, "matching": 2.0"#, &none),
        (r#""among": 2.0, "matching": 2"#, &none),
        (r#""among": 2e0, "matching": 2"#, &none),
        (r#""among": 2, "matching": true"#, &operands),
        (r#""among": 2, "matching": 1.0"#, &operands),
        (r#""among": 1, "matching": 2"#, &appears),
        (r#""among": true, "matching": 2"#, &appears),
        (r#""among": "2", "matching": 2"#, &appears),
        (r#""among": NaN, "matching": 2"#, &appears),
        (r#""among": 2.5, "matching": 2"#, &appears),
    ];
    for (counts, wanted) in rows {
        assert_eq!(two_loads(counts), wanted, "{counts}");
    }
    let once = ["weakened: the production cell.load appears 1 times in fn weakened"];
    let one_match = ["weakened: the production cell.load operands are [[]], bound []"];
    #[rustfmt::skip]
    let rows: [(&str, &[&str]); 10] = [
        (r#""among": 1"#, &none),
        (r#""among": 1.0"#, &none),
        (r#""among": true"#, &none),
        (r#""among": false"#, &once),
        (r#""among": 0"#, &once),
        (r#""matching": true"#, &none),
        (r#""matching": 1.0"#, &none),
        (r#""matching": false"#, &one_match),
        (r#""matching": 0.0"#, &one_match),
        (r#""matching": 0"#, &one_match),
    ];
    for (counts, wanted) in rows {
        assert_eq!(one_load(counts), wanted, "{counts}");
    }
    // A `matching` of false or 0.0 is the count of a callee whose calls all carry other operands, and
    // leaves no call to read.
    for counts in [r#""matching": false"#, r#""matching": 0.0"#] {
        let site = format!(r#""scope": ["fn weakened"], "call": "cell.load", {counts}"#);
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/p.rs/"], "strengths": [], "bindings": [{}]}}"#,
            production("weakened", "load", r#"["x"]"#, r#"["SeqCst"]"#, &site)
        ))
        .expect("JSON");
        let found = transcription_drift(&declared, &scratch.0);
        assert!(matches!(found, Err(Error::Index(_))), "{counts}: {found:?}");
    }
}

/// A production file is among the transcribed files where a member equals it as a Python value: a
/// number of another JSON kind, `null`, and the reader's one `NaN` are members, after which the file,
/// being no text, is a type error; a file equal to no member drifts.
#[test]
fn a_transcribed_file_is_a_member_by_the_equality_of_python_values() {
    let scratch = planted();
    let drift = |transcribed: &str, file: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": {transcribed}, "strengths": [], "bindings": [
                {{"id": "weakened", "kind": "load", "operands": [], "orderings": ["SeqCst"],
                  "production": {{"file": {file}, "scope": ["fn weakened"], "call": "cell.load"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0)
    };
    assert_eq!(
        drift(r#"["src/p.rs/"]"#, r#""src/p.rs/""#).expect("the source reads"),
        Vec::<String>::new()
    );
    for (transcribed, file) in [
        ("[1.0]", "1"),
        ("[true]", "1"),
        ("[1]", "true"),
        ("[NaN]", "NaN"),
        ("[null]", "null"),
    ] {
        let found = drift(transcribed, file);
        assert!(
            matches!(found, Err(Error::Type(_))),
            "{file} in {transcribed}: {found:?}"
        );
    }
    for (transcribed, file) in [("[2]", "1"), (r#"["1"]"#, "1")] {
        assert_eq!(
            drift(transcribed, file).expect("the declaration is read"),
            ["weakened: 1 is not among the transcribed files"],
            "{file} in {transcribed}"
        );
    }
}

/// The repository's declaration resolves with no drift. Each `among` and `matching` it writes is a JSON
/// integer, so its counts compare as they are written; its first `"among": 2` raised to 3 drifts, and
/// the same one written `2.0` does not.
#[test]
fn the_repository_s_declaration_resolves_with_its_counts_as_written() {
    use crate::json::Value;
    let declared = crate::genmc::case::tests::declaration();
    assert_eq!(
        transcription_drift(&declared, &root()).expect("the sources read"),
        Vec::<String>::new()
    );
    let Value::Object(object) = &declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Array(bindings)) = object.get("bindings") else {
        panic!("the declaration lists its bindings");
    };
    let mut counts = Vec::new();
    for site in bindings
        .iter()
        .flat_map(|entry| ["production", "kernel"].map(|side| super::present(entry, side)))
        .filter_map(|site| site.expect("a binding is an object"))
    {
        let Value::Object(site) = site else {
            panic!("a site is an object");
        };
        counts.extend(["among", "matching"].map(|key| site.get(key)));
    }
    let counts: Vec<&Value> = counts.into_iter().flatten().collect();
    assert!(!counts.is_empty());
    assert!(
        counts
            .iter()
            .all(|count| matches!(count, Value::Integer(_))),
        "{counts:?}"
    );
    let text = fs::read_to_string(root().join("verification/genmc/expected.json"))
        .expect("the declaration reads");
    assert!(text.contains(r#""among": 2"#));
    let raised = parse(&text.replacen(r#""among": 2"#, r#""among": 3"#, 1)).expect("JSON");
    assert_eq!(
        transcription_drift(&raised, &root())
            .expect("the sources read")
            .len(),
        1
    );
    let float = parse(&text.replacen(r#""among": 2"#, r#""among": 2.0"#, 1)).expect("JSON");
    assert_eq!(
        transcription_drift(&float, &root()).expect("the sources read"),
        Vec::<String>::new()
    );
}

/// A lone surrogate in a scope header, an operand, a text anchor or a strength's `impl`, written in the
/// declaration as the escape `\ud800`, is read as a code point of the text. One inside a comment of
/// the field is removed with the comment and the binding resolves; one in a string literal is emptied
/// with the literal; one that stays in the normalized text equals no text of a source, so the scope,
/// the operand, the anchor or the `impl` is found 0 times and the binding drifts. A drift line writes a
/// surrogate of a scope or an `impl` as `\ud800`, and Python's repr of an operand or an anchor writes
/// the same six characters. U+FFFD and a private-use code point in a header are themselves and drift
/// the same way.
#[test]
fn a_lone_surrogate_in_a_declared_text_is_a_code_point_that_no_source_holds() {
    let scratch = planted();
    let weakened = |scope: &str| {
        let site = format!(r#""scope": [{scope}], "call": "cell.load""#);
        production("weakened", "load", "[]", r#"["SeqCst"]"#, &site)
    };
    let store = |operands: &str, rest: &str| {
        let site = format!(r#""scope": ["fn own_anchor"], "call": "cell.store"{rest}"#);
        production("own-anchor", "store", operands, r#"["Release"]"#, &site)
    };
    let appears = |where_: &str| {
        vec![format!(
            "weakened: the production scope {where_} in src/p.rs/ appears 0 times"
        )]
    };
    let none = Vec::<String>::new;
    #[rustfmt::skip]
    let rows: Vec<(&str, String, Vec<String>)> = vec![
        ("a scope header", weakened(r#""fn weakened""#), none()),
        ("a scope header, in a block comment", weakened(r#""fn weakened /*\ud800*/""#), none()),
        ("a scope header, in a line comment", weakened(r#""fn weakened //\ud800""#), none()),
        ("a scope header, in a string literal", weakened(r#""fn weakened", "\"\ud800\"""#),
         appears(r#"fn weakened > "\ud800""#)),
        ("a scope header, bare", weakened(r#""fn weakened\ud800""#), appears(r"fn weakened\ud800")),
        ("a scope header, bare between spaces", weakened(r#""fn weakened \ud800 ""#), appears(r"fn weakened \ud800 ")),
        ("a scope header, a low surrogate at its start", weakened(r#""\udfff fn weakened""#), appears(r"\udfff fn weakened")),
        ("a second scope header that is the surrogate", weakened(r#""fn weakened", "\ud800""#), appears(r"fn weakened > \ud800")),
        ("a scope header, U+FFFD", weakened(r#""fn weakened\ufffd""#), appears("fn weakened\u{fffd}")),
        ("a scope header, U+E000", weakened(r#""fn weakened\ue000""#), appears("fn weakened\u{e000}")),
        ("an operand", store(r#"["v"]"#, ""), none()),
        ("an operand, in a comment", store(r#"["v /*\ud800*/"]"#, ""), none()),
        ("an operand, bare", store(r#"["v\ud800"]"#, ""),
         vec![r"own-anchor: the production cell.store operands are [['v']], bound ['v\ud800']".to_owned()]),
        ("the site's own operand, bare before a space", store(r#"["v"]"#, r#", "operands": ["\ud800 v"]"#),
         vec![r"own-anchor: the production cell.store operands are [['v']], bound ['\ud800v']".to_owned()]),
        ("a second operand that is a comment", store(r#"["v", "/*\ud800*/"]"#, ""),
         vec!["own-anchor: the production cell.store operands are [['v']], bound ['v', '']".to_owned()]),
        ("a text anchor", store(r#"["v"]"#, r#", "before": ["Ordering::Release"]"#), none()),
        ("a text anchor, in a comment", store(r#"["v"]"#, r#", "before": ["Ordering::Release /*\ud800*/"]"#), none()),
        ("a text anchor, bare", store(r#"["v"]"#, r#", "before": ["Ordering::Release\ud800"]"#),
         vec![r"own-anchor: the production anchor 'Ordering::Release\ud800' appears 0 times in its scope".to_owned()]),
        ("an after anchor that is the surrogate", store(r#"["v"]"#, r#", "after": ["\ud800"]"#),
         vec![r"own-anchor: the production anchor '\ud800' appears 0 times in its scope".to_owned()]),
        ("a text anchor that is a comment", store(r#"["v"]"#, r#", "before": ["/*\ud800*/"]"#),
         vec![r"own-anchor: the production anchor '/*\ud800*/' appears 35 times in its scope".to_owned()]),
    ];
    for (row, binding, wanted) in rows {
        assert_eq!(drift_of(&scratch.0, &binding, false), wanted, "{row}");
    }
    let kernel = r#"{"id": "strength", "kind": "load", "operands": [], "orderings": ["SeqCst"],
        "kernel": {"file": "src/k.rs", "scope": ["fn read"], "call": "CELL.load"}}"#;
    let strength = |implementation: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": [], "bindings": [{kernel}],
                "strengths": [{{"file": "src/k.rs", "impl": {implementation}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the sources read")
    };
    assert_eq!(strength(r#""impl ModelStrength for Sequential""#), none());
    assert_eq!(
        strength(r#""impl ModelStrength /*\ud800*/ for Sequential""#),
        none()
    );
    assert_eq!(
        strength(r#""impl ModelStrength for Sequential\ud800""#),
        [
            r"src/k.rs declares impl ModelStrength for Sequential\ud800 0 times",
            "strength: the kernel names S::LOAD, which no declared strength of kernels/src/k.rs defines"
        ]
    );
    for binding in [
        weakened("7"),
        store("[7]", ""),
        store(r#"["v"]"#, r#", "before": [7]"#),
    ] {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/p.rs/"], "strengths": [], "bindings": [{binding}]}}"#
        ))
        .expect("JSON");
        let found = transcription_drift(&declared, &scratch.0);
        assert!(matches!(found, Err(Error::Type(_))), "{binding}: {found:?}");
    }
}

/// The normalized form of a text with lone surrogates keeps each surrogate that stands outside a
/// comment and a literal as itself, beside a private-use code point of either range that stands in for
/// surrogates, and removes the white space around it as around any code point that is no word
/// character.
#[test]
fn a_text_normalizes_with_its_surrogates_as_code_points() {
    use crate::json::Text;
    let text = |codes: &[u32]| Text::from_code_points(codes.iter().copied()).expect("code points");
    let spelled = |text: &str| -> Vec<u32> { text.chars().map(u32::from).collect() };
    let normalized = |codes: Vec<u32>| -> Vec<u32> {
        super::normalized_text(&text(&codes))
            .code_points()
            .collect()
    };
    assert_eq!(normalized(spelled("fn  f ( x )")), spelled("fn f(x)"));
    let mut mixed = spelled("a ");
    mixed.extend([0xd800, 0xe000, 0xe800, 0xdfff]);
    mixed.extend(spelled(" b /* "));
    mixed.push(0xdc00);
    mixed.extend(spelled(" */ c"));
    let mut wanted = spelled("a");
    wanted.extend([0xd800, 0xe000, 0xe800, 0xdfff]);
    wanted.extend(spelled("b c"));
    assert_eq!(normalized(mixed), wanted);
    // A code point of the two planes that stand in for surrogates is itself beside a surrogate that
    // stays, whichever surrogate it would stand for.
    let planes = vec![
        0xd800, 0xf0000, 0x10_0000, 0xdfff, 0xf07ff, 0x10_07ff, 0xf0000, 0xd800, 0x10_0000,
    ];
    assert_eq!(normalized(planes.clone()), planes);
    // A string literal and a char literal that hold a surrogate are emptied with it.
    for (quote, prefix) in [('"', ""), ('\'', ""), ('"', "x "), ('\'', "x "), ('"', "b")] {
        let mut literal = spelled(prefix);
        literal.extend([u32::from(quote), 0xd800, u32::from(quote)]);
        let emptied = spelled(&format!("{}{quote}{quote}", prefix.trim_end()));
        assert_eq!(normalized(literal), emptied, "{prefix}{quote}");
    }
}

/// A surrogate of a declared text is itself and no code point that resembles it. The source holds a
/// header, an operand and an anchor with U+FFFD, with U+E000 and with the six ASCII characters
/// `\ud800`: the declaration that spells each of those resolves, so the source is read as it stands,
/// and the declaration that holds the surrogate finds its scope and its anchor 0 times and no call
/// with its operand.
#[test]
fn a_declared_surrogate_matches_no_look_alike_of_a_source() {
    let scratch = Scratch::new("transcription-alike");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    fs::write(
        scratch.0.join("src/l.rs"),
        "fn alike\u{fffd}() {\n    cell.load(Ordering::SeqCst);\n}\n\n\
         fn alike\u{e000}() {\n    cell.load(Ordering::SeqCst);\n}\n\n\
         fn alike\\ud800() {\n    cell.load(Ordering::SeqCst);\n}\n\n\
         fn alike\u{f0000}\u{f0000}() {\n    cell.load(Ordering::SeqCst);\n}\n\n\
         fn alike\u{100000}\u{100000}() {\n    cell.load(Ordering::SeqCst);\n}\n\n\
         fn operands() {\n    cell.store(v\u{fffd}, Ordering::Release);\n    \
         cell.store(v\u{e000}, Ordering::Release);\n    cell.store(v\\ud800, Ordering::Release);\n}\n\n\
         fn anchored() {\n    cell.store(v, Ordering::Release);\n    mark\u{fffd};\n    mark\u{e000};\n    \
         mark\\ud800;\n}\n",
    )
    .expect("the source writes");
    let drift = |kind: &str, operands: &str, orderings: &str, site: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/l.rs"], "strengths": [], "bindings": [
                {{"id": "alike", "kind": "{kind}", "operands": {operands}, "orderings": {orderings},
                  "production": {{"file": "src/l.rs", {site}}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the source reads")
    };
    let none = Vec::<String>::new;
    let scope = |header: &str| {
        let site = format!(r#""scope": ["fn alike{header}"], "call": "cell.load""#);
        drift("load", "[]", r#"["SeqCst"]"#, &site)
    };
    let operand = |text: &str| {
        let site = r#""scope": ["fn operands"], "call": "cell.store", "among": 3"#;
        drift("store", &format!(r#"["v{text}"]"#), r#"["Release"]"#, site)
    };
    let anchor = |text: &str| {
        let site =
            format!(r#""scope": ["fn anchored"], "call": "cell.store", "before": ["mark{text}"]"#);
        drift("store", r#"["v"]"#, r#"["Release"]"#, &site)
    };
    for alike in [r"\ufffd", r"\ue000", r"\\ud800"] {
        assert_eq!(scope(alike), none(), "scope {alike}");
        assert_eq!(operand(alike), none(), "operand {alike}");
        assert_eq!(anchor(alike), none(), "anchor {alike}");
    }
    assert_eq!(
        scope(r"\ud800"),
        [r"alike: the production scope fn alike\ud800 in src/l.rs appears 0 times"]
    );
    assert_eq!(
        scope(r"\udfff"),
        [r"alike: the production scope fn alike\udfff in src/l.rs appears 0 times"]
    );
    // A private-use code point of either plane that stands in for surrogates is itself in a header:
    // twice it names the source's header, and beside a surrogate it names none.
    for plane in ['\u{f0000}', '\u{100000}'] {
        assert_eq!(
            scope(&format!("{plane}{plane}")),
            none(),
            "U+{:X} twice",
            u32::from(plane)
        );
        for header in [format!(r"{plane}\ud800"), format!(r"\ud800{plane}")] {
            assert_eq!(
                scope(&header),
                [format!(
                    "alike: the production scope fn alike{header} in src/l.rs appears 0 times"
                )],
                "U+{:X} beside a surrogate",
                u32::from(plane)
            );
        }
    }
    assert_eq!(
        operand(r"\ud800"),
        [format!(
            "alike: the production cell.store operands are [['v{}'], ['v{}'], ['v{}']], bound ['v{}']",
            "\u{fffd}", r"\ue000", r"\\ud800", r"\ud800"
        )]
    );
    assert_eq!(
        anchor(r"\ud800"),
        [r"alike: the production anchor 'mark\ud800' appears 0 times in its scope"]
    );
}

/// A production file that is an array or an object and equals a member of the transcribed files is a
/// type error once its call has passed the kind's rule, before the site's scope is read: a site without
/// a scope gives the type error and not the missing key. A file of those kinds that is no member
/// drifts, one whose call is not of the kind drifts on the call, and a number, `null` or the reader's
/// `NaN` that is a member goes on to the scope, whose absence is the missing key.
#[test]
fn a_member_file_that_is_an_array_or_an_object_is_a_type_error_before_its_scope() {
    let scratch = planted();
    let drift = |transcribed: &str, file: &str, call: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": {transcribed}, "strengths": [], "bindings": [
                {{"id": "w", "kind": "load", "operands": [], "orderings": ["SeqCst"],
                  "production": {{"file": {file}, "call": "{call}"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0)
    };
    for (transcribed, file) in [("[[true]]", "[1]"), (r#"[{"a": 1.0}]"#, r#"{"a": 1}"#)] {
        let found = drift(transcribed, file, "cell.load");
        assert!(matches!(found, Err(Error::Type(_))), "{file}: {found:?}");
    }
    assert_eq!(
        drift("[[2]]", "[1]", "cell.load").expect("the declaration is read"),
        ["w: [1] is not among the transcribed files"]
    );
    assert_eq!(
        drift("[[1]]", "[1]", "cell.store").expect("the declaration is read"),
        ["w: the production cell.store is no load"]
    );
    for (transcribed, file) in [("[1.0]", "1"), ("[null]", "null"), ("[NaN]", "NaN")] {
        let found = drift(transcribed, file, "cell.load");
        assert!(matches!(found, Err(Error::Key(_))), "{file}: {found:?}");
    }
}

/// An anchor names a binding where it equals a binding's id as a Python value: the anchors `1.0` and
/// `true` name the binding `1` and the anchor `NaN` the binding `NaN`, which the reader gives as one
/// object; neither binding is located, so each anchor is an entry that was not located. A number that
/// equals no id is read as source text and is a type error, as an array is. Two sites whose scopes are
/// objects of one key with the values `1` and `1.0` stand in one scope, and with `1` and `2` in two.
#[test]
fn an_anchor_names_a_binding_by_the_equality_of_python_values() {
    let scratch = planted();
    let declared = |bindings: &str| {
        parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/p.rs/"], "strengths": [], "bindings": [{bindings}]}}"#
        ))
        .expect("JSON")
    };
    let anchored = |anchors: &str| {
        let site = format!(r#""scope": ["fn weakened"], "call": "cell.load", "before": {anchors}"#);
        let located = production("weakened", "load", "[]", r#"["SeqCst"]"#, &site);
        let bindings = format!(
            r#"{{"id": 1, "kind": "nothing"}}, {{"id": NaN, "kind": "nothing"}}, {located}"#
        );
        transcription_drift(&declared(&bindings), &scratch.0)
    };
    let unknown = ["1: unknown kind 'nothing'", "nan: unknown kind 'nothing'"];
    let lines = |rest: &[&str]| -> Vec<String> {
        unknown
            .iter()
            .chain(rest)
            .map(|&line| line.to_owned())
            .collect()
    };
    assert_eq!(
        anchored("[1.0, true, NaN]").expect("the sources read"),
        lines(&[
            "weakened: the production anchor entry 1.0 was not located",
            "weakened: the production anchor entry True was not located",
            "weakened: the production anchor entry nan was not located",
        ])
    );
    assert_eq!(
        anchored("[1]").expect("the sources read"),
        lines(&["weakened: the production anchor entry 1 was not located"])
    );
    assert_eq!(
        anchored(r#"["no such text"]"#).expect("the sources read"),
        lines(&["weakened: the production anchor 'no such text' appears 0 times in its scope"])
    );
    for anchors in ["[2]", "[[7]]", "[null]"] {
        let found = anchored(anchors);
        assert!(matches!(found, Err(Error::Type(_))), "{anchors}: {found:?}");
    }
    let scoped = |other: &str| {
        let site = |scope: &str, after: &str| {
            format!(
                r#""scope": {{"fn two_loads": {scope}}}, "call": "cell.load", "among": 2, "matching": 2, "after": ["{after}"]"#
            )
        };
        let bindings = format!(
            "{}, {}",
            production("a", "load", "[]", r#"["SeqCst"]"#, &site("1", "b")),
            production("b", "load", "[]", r#"["SeqCst"]"#, &site(other, "a"))
        );
        transcription_drift(&declared(&bindings), &scratch.0).expect("the sources read")
    };
    assert_eq!(scoped("1.0"), Vec::<String>::new());
    assert_eq!(
        scoped("2"),
        [
            "a: the production anchor entry b sits in another scope",
            "b: the production anchor entry a sits in another scope"
        ]
    );
}

/// An empty scope header stands at every place of a text that no word character adjoins, and its body
/// is the next brace block, so each empty header after `fn f` multiplies the scopes: over `n` nested
/// blocks, `n` empty headers give C(2n-1, n) scopes, each held as its own text before the count is
/// read. One block and one header is the one scope that holds the call.
#[test]
fn empty_scope_headers_expand_to_every_nested_block_before_the_count_is_read() {
    let scratch = Scratch::new("transcription-expansion");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    let drift = |blocks: usize| {
        let source = format!(
            "fn f() {}g(); {}\n",
            "{ ".repeat(blocks),
            "} ".repeat(blocks)
        );
        fs::write(scratch.0.join("src/n.rs"), source).expect("the source writes");
        let scope = format!(r#"["fn f"{}]"#, r#", """#.repeat(blocks));
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/n.rs"], "strengths": [], "bindings": [
                {{"id": "deep", "kind": "call", "operands": [], "orderings": [],
                  "production": {{"file": "src/n.rs", "scope": {scope}, "call": "g"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the source reads")
    };
    assert_eq!(drift(1), Vec::<String>::new());
    for (blocks, scopes) in [(2, 3), (3, 10), (4, 35), (5, 126), (6, 462), (8, 6435)] {
        assert_eq!(
            drift(blocks),
            [format!(
                "deep: the production scope fn f{} in src/n.rs appears {scopes} times",
                " > ".repeat(blocks)
            )],
            "{blocks}"
        );
    }
    let planted = planted();
    let weakened = |scope: &str| {
        let site = format!(r#""scope": {scope}, "call": "cell.load""#);
        drift_of(
            &planted.0,
            &production("weakened", "load", "[]", r#"["SeqCst"]"#, &site),
            false,
        )
    };
    #[rustfmt::skip]
    let rows = [
        (r#"[""]"#, "weakened: the production scope the file in src/p.rs/ appears 26 times"),
        (r#"["", ""]"#, "weakened: the production scope  >  in src/p.rs/ appears 32 times"),
        ("[]", "weakened: the production cell.load appears 5 times in the file"),
    ];
    for (scope, wanted) in rows {
        assert_eq!(weakened(scope), [wanted], "{scope}");
    }
    assert_eq!(weakened(r#"["fn weakened", ""]"#), Vec::<String>::new());
}

/// The method rule of each binding kind reads the last segment of the callee, after its last `.` and
/// then its last `::`: a row holds where the kind takes the method and the binding goes on to its
/// scope, and fails with the drift `is no <kind>`. `rmw` takes `swap` and every `fetch_` method,
/// `fetch_update` included, which `cas` takes too.
#[test]
fn each_binding_kind_takes_the_methods_its_rule_names() {
    let scratch = planted();
    let methods = [
        "load",
        "store",
        "swap",
        "fetch_add",
        "fetch_update",
        "fetch_",
        "compare_exchange",
        "compare_exchange_weak",
        "try_update",
        "fence",
        "$fence",
        "fence_release",
        "compiler_fence",
        "Load",
        "loads",
    ];
    let drift = |kind: &str, call: &str| {
        let site = format!(r#""scope": ["fn weakened"], "call": "{call}""#);
        drift_of(&scratch.0, &production("k", kind, "[]", "[]", &site), false)
    };
    #[rustfmt::skip]
    let rows: [(&str, &[&str]); 6] = [
        ("load", &["load"]),
        ("store", &["store"]),
        ("rmw", &["swap", "fetch_add", "fetch_update", "fetch_"]),
        ("cas", &["fetch_update", "compare_exchange", "compare_exchange_weak", "try_update"]),
        ("fence", &["fence", "$fence", "fence_release"]),
        ("call", &methods),
    ];
    for (kind, taken) in rows {
        for method in methods {
            let call = format!("x.{method}");
            let wanted = if taken.contains(&method) {
                format!("k: the production {call} appears 0 times in fn weakened")
            } else {
                format!("k: the production {call} is no {kind}")
            };
            assert_eq!(drift(kind, &call), [wanted], "{kind} {method}");
        }
    }
    #[rustfmt::skip]
    let rows = [
        ("a::b.c::load", "k: the production a::b.c::load appears 0 times in fn weakened"),
        ("load", "k: the production load appears 0 times in fn weakened"),
        ("x.y::store", "k: the production x.y::store is no load"),
        ("a.load.b", "k: the production a.load.b is no load"),
    ];
    for (call, wanted) in rows {
        assert_eq!(drift("load", call), [wanted], "{call}");
    }
}

/// Where several calls of one callee stand in a scope, the first whose operands are the bound ones gives
/// the orderings: here the first call has other operands and the second and third have the bound one,
/// so the binding holds with the second call's ordering and drifts with the first's or the third's.
#[test]
fn the_first_call_with_the_bound_operands_gives_the_orderings() {
    let scratch = planted();
    fs::write(
        scratch.0.join("src/m.rs"),
        "fn mixed() {\n    cell.store(a, Ordering::Relaxed);\n    cell.store(b, Ordering::Release);\n    \
         cell.store(b, Ordering::SeqCst);\n}\n",
    )
    .expect("the source writes");
    let drift = |orderings: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/m.rs"], "strengths": [], "bindings": [
                {{"id": "second", "kind": "store", "operands": ["b"], "orderings": {orderings},
                  "production": {{"file": "src/m.rs", "scope": ["fn mixed"], "call": "cell.store",
                                  "among": 3, "matching": 2}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the source reads")
    };
    assert_eq!(drift(r#"["Release"]"#), Vec::<String>::new());
    assert_eq!(
        drift(r#"["Relaxed"]"#),
        ["second: the production orderings are ['Release'], bound ['Relaxed']"]
    );
    assert_eq!(
        drift(r#"["SeqCst"]"#),
        ["second: the production orderings are ['Release'], bound ['SeqCst']"]
    );
}

/// The drift of six bindings that hold `c` in a place the word class of an ordering or a constant
/// reads: a production ordering's path and its name, a strength constant passed by name, the ordering
/// of a constant's only definition, the ordering of its second definition, and the name of a second
/// constant. Each resolves or drifts by whether `c` is a word character.
fn word_class_drift(c: char) -> [Vec<String>; 6] {
    let scratch = Scratch::new("transcription-word-class");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    fs::create_dir_all(scratch.0.join("kernels/src")).expect("the directory is made");
    fs::write(
        scratch.0.join("src/d.rs"),
        format!(
            "fn path() {{\n    cell.load(m{c}::Ordering::SeqCst);\n}}\n\n\
             fn name() {{\n    cell.load(Ordering::SeqCst{c});\n}}\n"
        ),
    )
    .expect("the source writes");
    let production = |scope: &str, ordering: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/d.rs"], "strengths": [], "bindings": [
                {{"id": "{scope}", "kind": "load", "operands": [], "orderings": ["{ordering}"],
                  "production": {{"file": "src/d.rs", "scope": ["fn {scope}"], "call": "cell.load"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the source reads")
    };
    let kernel = |constants: &str, named: &str, ordering: &str| {
        fs::write(
            scratch.0.join("kernels/src/k.rs"),
            format!(
                "struct Sequential;\n\nimpl ModelStrength for Sequential {{\n{constants}}}\n\n\
                 fn read() {{\n    CELL.load(S::{named});\n}}\n"
            ),
        )
        .expect("the kernel writes");
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": [], "strengths": {STRENGTHS}, "bindings": [
                {{"id": "strength", "kind": "load", "operands": [], "orderings": ["{ordering}"],
                  "kernel": {{"file": "src/k.rs", "scope": ["fn read"], "call": "CELL.load"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the kernel reads")
    };
    let constant = |name: &str, ordering: &str| {
        format!("    const {name}: Ordering = Ordering::{ordering};\n")
    };
    let load = constant("LOAD", "SeqCst");
    [
        production("path", "SeqCst"),
        production("name", &format!("SeqCst{c}")),
        kernel(
            &constant(&format!("L{c}"), "SeqCst"),
            &format!("L{c}"),
            "SeqCst",
        ),
        kernel(
            &constant("LOAD", &format!("SeqCst{c}")),
            "LOAD",
            &format!("SeqCst{c}"),
        ),
        kernel(
            &(load.clone() + &constant("LOAD", &format!("Relaxed{c}"))),
            "LOAD",
            "SeqCst",
        ),
        kernel(
            &(load + &constant(&format!("X{c}"), "Relaxed")),
            "LOAD",
            "SeqCst",
        ),
    ]
}

/// What [`word_class_drift`] gives for a `c` that is no word character: an argument that holds it is an
/// operand, a definition whose ordering holds it defines nothing, and a constant whose name holds it
/// is none.
fn drift_of_no_word_character(c: char) -> [Vec<String>; 6] {
    [
        vec![format!(
            "path: the production cell.load operands are [['m{c}::Ordering::SeqCst']], bound []"
        )],
        vec![format!(
            "name: the production cell.load operands are [['Ordering::SeqCst{c}']], bound []"
        )],
        vec![format!(
            "strength: the kernel CELL.load operands are [['S::L{c}']], bound []"
        )],
        vec![
            "strength: the kernel names S::LOAD, which no declared strength of kernels/src/k.rs defines"
                .to_owned(),
        ],
        Vec::new(),
        Vec::new(),
    ]
}

/// What [`word_class_drift`] gives for a word character `c`: the first four bindings resolve, the
/// second definition is the last and gives its ordering, and the second constant is bound by no entry.
fn drift_of_a_word_character(c: char) -> [Vec<String>; 6] {
    [
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        vec![format!(
            "strength: the kernel orderings are ['Relaxed{c}'], bound ['SeqCst']"
        )],
        vec![format!(
            "kernels/src/k.rs transcribes X{c} in its strength and no binding entry binds it"
        )],
    ]
}

/// A decimal digit that Unicode assigned after 13.0 is no word character of an ordering's path or
/// name, of a strength constant or of a constant's definition: an argument that holds one is an
/// operand, and a definition that holds one defines nothing. A digit of Unicode 13.0 in the same place
/// is a word character. U+11F50 is the later digit and U+0663 the earlier one.
#[test]
fn a_digit_assigned_after_unicode_13_is_no_word_character_of_an_ordering_or_a_constant() {
    let (later, earlier) = ('\u{11f50}', '\u{663}');
    assert_eq!(word_class_drift(later), drift_of_no_word_character(later));
    assert_eq!(
        word_class_drift(earlier),
        drift_of_a_word_character(earlier)
    );
}

/// A number that is no decimal digit and a letter, each assigned after Unicode 13.0, are no word
/// characters of an ordering's path or name, of a strength constant or of a constant's definition; a
/// number of Unicode 13.0 is one. U+1D2C0 is the later number, U+1E4D0 the later letter and U+2160 the
/// earlier number.
#[test]
fn a_number_or_a_letter_assigned_after_unicode_13_is_no_word_character_of_an_ordering_or_a_constant()
 {
    for later in ['\u{1d2c0}', '\u{1e4d0}'] {
        assert_eq!(
            word_class_drift(later),
            drift_of_no_word_character(later),
            "U+{:X}",
            u32::from(later)
        );
    }
    let earlier = '\u{2160}';
    assert_eq!(
        word_class_drift(earlier),
        drift_of_a_word_character(earlier)
    );
}

/// The drift of six `load` bindings of `cell.load` over a source that holds `c` beside a place whose
/// edge the check reads as a word edge: directly ahead of a second spelling of the callee, directly
/// behind a second header of the scope's spelling, directly ahead of the scope's only header, and
/// between spaces in a header that the scope spells without them; then, with the space on the declared
/// side alone, in a scope and in an operand that the source spells without it.
fn word_edge_drift(c: char) -> [Vec<String>; 6] {
    let scratch = Scratch::new("transcription-word-edge");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    let load = "cell.load(Ordering::SeqCst);";
    let bound = |source: String, scope: String, operands: String| {
        fs::write(scratch.0.join("src/s.rs"), source).expect("the source writes");
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/s.rs"], "strengths": [], "bindings": [
                {{"id": "k", "kind": "load", "operands": [{operands}], "orderings": ["SeqCst"],
                  "production": {{"file": "src/s.rs", "scope": ["{scope}"], "call": "cell.load"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the source reads")
    };
    let drift = |source: String, scope: String| bound(source, scope, String::new());
    [
        drift(format!("fn f() {{ a{c}{load} {load} }}\n"), "fn f".into()),
        drift(
            format!("fn f{c}() {{ {load} }}\nfn f() {{ {load} }}\n"),
            "fn f".into(),
        ),
        drift(format!("m{c}fn f() {{ {load} }}\n"), "fn f".into()),
        drift(format!("fn f {c} g() {{ {load} }}\n"), format!("fn f{c}g")),
        drift(format!("fn f{c}g() {{ {load} }}\n"), format!("fn f{c} g")),
        bound(
            format!("fn f() {{ cell.load(v{c}as u64, Ordering::SeqCst); }}\n"),
            "fn f".into(),
            format!(r#""v{c} as u64""#),
        ),
    ]
}

/// A code point that Unicode assigned after 13.0 is no word character at the left edge of a callee, at
/// either edge of a scope's header or in the normalization: a callee behind one is a call, so the
/// callee appears twice; a header ahead of one or behind one is a header, so the scope appears twice
/// in the one source and once in the other; and the spaces around one close, in a source and in a
/// declared scope or operand alike, so a scope or an operand spelled with a space on one side alone
/// resolves. A word character of Unicode 13.0 in the same place hides the callee and the header and
/// keeps its spaces. U+11F50 is a later decimal digit, U+1D2C0 a later number that is no
/// decimal digit and U+1E4D0 a later letter; U+0663 is a digit and U+2160 a number of Unicode 13.0.
#[test]
fn a_code_point_assigned_after_unicode_13_is_no_word_character_at_an_edge_or_in_the_normalization()
{
    for later in ['\u{11f50}', '\u{1d2c0}', '\u{1e4d0}'] {
        assert_eq!(
            word_edge_drift(later),
            [
                vec!["k: the production cell.load appears 2 times in fn f".to_owned()],
                vec!["k: the production scope fn f in src/s.rs appears 2 times".to_owned()],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ],
            "U+{:X}",
            u32::from(later)
        );
    }
    for earlier in ['\u{663}', '\u{2160}'] {
        assert_eq!(
            word_edge_drift(earlier),
            [
                Vec::new(),
                Vec::new(),
                vec!["k: the production scope fn f in src/s.rs appears 0 times".to_owned()],
                vec![format!(
                    "k: the production scope fn f{earlier}g in src/s.rs appears 0 times"
                )],
                vec![format!(
                    "k: the production scope fn f{earlier} g in src/s.rs appears 0 times"
                )],
                vec![format!(
                    "k: the production cell.load operands are [['v{earlier}as u64']], bound \
                     ['v{earlier} as u64']"
                )],
            ],
            "U+{:X}",
            u32::from(earlier)
        );
    }
}

/// The rule of a binding's kind reads the last segment of the call as it is declared, and the count of
/// the call reads its normalized form. A method the kind names, declared with a comment behind it or a
/// space ahead of it, is another segment and no operation of the kind, though its normalized form
/// stands in the scope. A call whose comment holds a `.` ahead of a prefix the kind takes passes the
/// rule by that comment's text, and its normalized form, which ends ahead of the method, is then
/// counted 0 times. A method the kind takes by its prefix passes the rule with a comment behind it,
/// and is found by its normalized form, which the source spells.
#[test]
fn the_kind_rule_reads_the_declared_call_and_the_count_its_normalized_form() {
    let scratch = Scratch::new("transcription-kind");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    fs::write(
        scratch.0.join("src/h.rs"),
        "fn h() {\n    self.observers.fetch_sub(1, Ordering::Release);\n}\n\n\
         fn l() {\n    cell.load(Ordering::SeqCst);\n}\n",
    )
    .expect("the source writes");
    let drift = |kind: &str, scope: &str, call: &str, operands: &str, ordering: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/h.rs"], "strengths": [], "bindings": [
                {{"id": "h", "kind": "{kind}", "operands": {operands}, "orderings": ["{ordering}"],
                  "production": {{"file": "src/h.rs", "scope": ["fn {scope}"], "call": "{call}"}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0).expect("the source reads")
    };
    let load = |call: &str| drift("load", "l", call, "[]", "SeqCst");
    let rmw = |call: &str| drift("rmw", "h", call, r#"["1"]"#, "Release");
    let none = Vec::<String>::new;
    assert_eq!(load("cell.load"), none());
    assert_eq!(
        load("cell.load/* c */"),
        ["h: the production cell.load/* c */ is no load"]
    );
    assert_eq!(
        load("cell. load"),
        ["h: the production cell. load is no load"]
    );
    assert_eq!(rmw("self.observers.fetch_sub"), none());
    assert_eq!(rmw("self.observers.fetch_sub/* c */"), none());
    assert_eq!(
        rmw("self.observers./* c */fetch_sub"),
        ["h: the production self.observers./* c */fetch_sub is no rmw"]
    );
    assert_eq!(
        rmw("self.observers/*.fetch_*/"),
        ["h: the production self.observers/*.fetch_*/ appears 0 times in fn h"]
    );
}

/// A site's call is normalized as its source is, with a lone surrogate as a code point: a comment of
/// the call goes with what it holds, so the call it leaves is found, and a surrogate that stays stands
/// in no source, so the call appears 0 times. The kind's rule reads the last segment of the call as it
/// is declared, comment and surrogate included. A drift line writes a surrogate as `\ud800`, and a
/// source that spells those six characters holds no surrogate.
#[test]
fn a_site_s_call_is_normalized_with_its_surrogates_as_code_points() {
    let scratch = Scratch::new("transcription-call");
    fs::create_dir_all(scratch.0.join("src")).expect("the directory is made");
    fs::write(
        scratch.0.join("src/h.rs"),
        "fn h() {\n    self.observers.fetch_sub(1, Ordering::Release);\n}\n\n\
         fn escaped() {\n    self.observers\\ud800.fetch_sub(1, Ordering::Release);\n}\n",
    )
    .expect("the source writes");
    let drift_in = |scope: &str, kind: &str, call: &str| {
        let declared = parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/h.rs"], "strengths": [], "bindings": [
                {{"id": "h", "kind": "{kind}", "operands": ["1"], "orderings": ["Release"],
                  "production": {{"file": "src/h.rs", "scope": ["fn {scope}"], "call": {call}}}}}]}}"#
        ))
        .expect("JSON");
        transcription_drift(&declared, &scratch.0)
    };
    let drift = |kind: &str, call: &str| drift_in("h", kind, call);
    let absent = |call: &str| vec![format!("h: the production {call} appears 0 times in fn h")];
    let none = Vec::<String>::new;
    #[rustfmt::skip]
    let rows: Vec<(&str, &str, &str, Vec<String>)> = vec![
        ("the call as the source spells it", "rmw", r#""self.observers.fetch_sub""#, none()),
        ("a surrogate in a block comment of the call", "rmw", r#""self.observers/*\ud800*/.fetch_sub""#, none()),
        ("a surrogate in a line comment that ends the call", "rmw", r#""self.observers.fetch_sub//\ud800""#, none()),
        ("a surrogate in a comment that ends the method", "rmw", r#""self.observers.fetch_sub/*\ud800*/""#, none()),
        ("the same call under a kind whose rule reads the whole segment", "store", r#""self.observers.fetch_sub/*\ud800*/""#,
         vec![r"h: the production self.observers.fetch_sub/*\ud800*/ is no store".to_owned()]),
        ("a bare surrogate in the call", "rmw", r#""self.observers\ud800.fetch_sub""#, absent(r"self.observers\ud800.fetch_sub")),
        ("a bare surrogate that ends a method of the kind's prefix", "rmw", r#""self.observers.fetch_sub\ud800""#,
         absent(r"self.observers.fetch_sub\ud800")),
        ("a bare surrogate that ends a method the kind names whole", "load", r#""self.observers.load\ud800""#,
         vec![r"h: the production self.observers.load\ud800 is no load".to_owned()]),
        ("a surrogate as the last segment, under the kind that takes every method", "call", r#""self.observers.\ud800""#,
         absent(r"self.observers.\ud800")),
        ("a surrogate ahead of a fence's name", "fence", r#""atomic::\ud800fence""#,
         vec![r"h: the production atomic::\ud800fence is no fence".to_owned()]),
        ("a call that is the surrogate", "call", r#""\ud800""#, absent(r"\ud800")),
    ];
    for (row, kind, call, wanted) in rows {
        assert_eq!(
            drift(kind, call).expect("the source reads"),
            wanted,
            "{row}"
        );
    }
    // Over a source that spells the six ASCII characters of the escape, the call that spells them
    // is found and the call that holds the surrogate is not.
    let escaped = |call: &str| drift_in("escaped", "rmw", call).expect("the source reads");
    assert_eq!(escaped(r#""self.observers\\ud800.fetch_sub""#), none());
    assert_eq!(
        escaped(r#""self.observers\ud800.fetch_sub""#),
        [r"h: the production self.observers\ud800.fetch_sub appears 0 times in fn escaped"]
    );
    let number = drift("rmw", "7");
    assert!(matches!(number, Err(Error::Type(_))), "{number:?}");
}

#[test]
fn a_declared_file_with_a_lone_carriage_return_is_refused_beside_its_crlf_control() {
    let binding = production(
        "weakened",
        "load",
        "[]",
        r#"["SeqCst"]"#,
        r#""scope": ["fn weakened"], "call": "cell.load""#,
    );
    let declared = |strengths: &str| {
        parse(&format!(
            r#"{{"package": "kernels", "transcribed": ["src/p.rs/"], "strengths": {strengths},
                "bindings": [{binding}]}}"#
        ))
        .expect("JSON")
    };
    let hidden = PRODUCTION.replace(
        "fn weakened() {\n",
        "fn weakened() {\n    // note\r/*\n    cell.load(Ordering::Relaxed);\n    // */\n",
    );
    let line = hidden
        .split('\r')
        .next()
        .expect("a text")
        .matches('\n')
        .count()
        + 1;
    let rows = [
        ("src/p.rs", hidden, "[]", format!("src/p.rs/:{line}: ")),
        (
            "kernels/src/k.rs",
            format!("{STRENGTH}\r"),
            STRENGTHS,
            format!("kernels/src/k.rs:{}: ", STRENGTH.matches('\n').count() + 1),
        ),
    ];
    for (file, text, strengths, place) in rows {
        let drift = |end: &str| {
            let scratch = planted();
            fs::write(scratch.0.join(file), text.replace('\r', end)).expect("the source writes");
            transcription_drift(&declared(strengths), &scratch.0)
        };
        match drift("\r") {
            Err(Error::Refusal(refusal)) => assert_eq!(
                (refusal.code(), refusal.reason()),
                (
                    Code::ToolFailure,
                    format!("{place}a carriage return with no line feed behind it").as_str()
                ),
                "{file}"
            ),
            other => panic!("{file}: a refusal, not {other:?}"),
        }
        let fed = drift("\n").expect("the sources read");
        assert_eq!(fed.is_empty(), file == "src/p.rs", "{file}: {fed:?}");
        assert_eq!(drift("\r\n").expect("the sources read"), fed, "{file}");
    }
}

#[test]
fn a_raw_text_with_a_lone_carriage_return_counts_the_commented_load_as_code() {
    let raw = "fn weakened() {\n    // note\r/*\n    cell.load(Ordering::Relaxed);\n    // */\n    cell.load(Ordering::SeqCst);\n}\n";
    let entry = parse(
        r#"{"id": "weakened", "kind": "load", "operands": [], "orderings": ["SeqCst"],
            "production": {"file": "src/p.rs/", "scope": ["fn weakened"], "call": "cell.load"}}"#,
    )
    .expect("JSON");
    let site = crate::genmc::refusal::member(&entry, "production").expect("a production side");
    let file = crate::genmc::refusal::member(site, "file").expect("a file");
    let root = root();
    let fed = raw.replace('\r', "\n");
    let rows = [
        (
            raw,
            Some("weakened: the production cell.load appears 2 times in fn weakened"),
        ),
        (fed.as_str(), None),
    ];
    for (text, drift) in rows {
        let mut sources = super::Sources {
            root: &root,
            read: std::collections::HashMap::from([(
                "src/p.rs/".to_owned(),
                crate::genmc::normalized(text),
            )]),
        };
        let located = super::locate(&entry, "production", site, file, &mut sources, None)
            .expect("the seeded text is read");
        match (located, drift) {
            (Err(line), Some(drift)) => assert_eq!(line, drift, "{text:?}"),
            (Ok(_), None) => {}
            (Err(line), None) => panic!("{text:?}: one occurrence, not {line}"),
            (Ok(_), Some(drift)) => panic!("{text:?}: {drift}, not one occurrence"),
        }
    }
}
