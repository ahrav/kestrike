use super::{check_names, is_case_name, name_refusal};
use crate::json::{Text, Value, parse};

const SHAPE: &str = "a case name is a lowercase ASCII letter followed by lowercase ASCII letters, \
                     digits, _ or -";

/// Every case name the committed declaration holds, under `cases` and in each profile, has the shape.
#[test]
fn every_committed_case_name_has_the_shape() {
    let declared = crate::genmc::case::tests::declaration();
    assert_eq!(check_names(&declared), Ok(()));
    let Value::Object(object) = &declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = object.get("cases") else {
        panic!("the declaration holds cases");
    };
    assert!(cases.len() > 40, "the committed cases are read");
    for name in [
        "intrinsic_boundaries",
        "join-production",
        "sb_sc",
        "grace2-seq",
    ] {
        assert!(cases.get(name).is_some(), "{name} is committed");
        assert!(is_case_name(&Text::from(name)), "{name}");
    }
}

/// A name is one plain file-name component of lowercase letters, digits, `_` and `-` that a letter
/// leads: the empty name, `.`, `..`, a `/`, a NUL byte, a leading `-` or digit, an uppercase letter, a
/// letter outside ASCII and a lone surrogate are each no case name.
#[test]
fn a_name_that_is_no_plain_component_is_no_case_name() {
    for name in [
        "",
        ".",
        "..",
        "a/b",
        "/a",
        "a/",
        "join/../../zq-outside",
        "a\0b",
        "-a",
        "--config=x",
        "1a",
        "_a",
        "A",
        "aB",
        "a.b",
        "a b",
        "a\n",
        "\u{e9}",
        "a\u{e9}",
    ] {
        assert!(!is_case_name(&Text::from(name)), "{name:?}");
    }
    let surrogate = Text::from_code_points([u32::from(b'a'), 0xd800]).expect("code points");
    assert!(!is_case_name(&surrogate));
    for name in ["a", "a-", "a_", "a0", "z9-_"] {
        assert!(is_case_name(&Text::from(name)), "{name:?}");
    }
}

/// The declaration's case names are refused under `cases` and in each profile, the cases first, and the
/// sentence names the place and the name as the declaration wrote it. A profile's members are the ones a
/// Python iteration gives: an array's elements, an object's keys and a text's code points; a member that
/// is no text, and a declaration without the two members, are left to the rules that read them.
#[test]
fn a_declared_name_of_another_shape_is_refused_where_it_stands() {
    let refused = |declared: &str| {
        check_names(&parse(declared).expect("JSON")).expect_err("the name is refused")
    };
    assert_eq!(
        refused(
            r#"{"cases": {"ok": {}, "join/../../zq-outside": {}}, "profiles": {"pr": ["../x"]}}"#
        ),
        format!("the GenMC declaration names the case 'join/../../zq-outside', and {SHAPE}")
    );
    for (declared, profile, name) in [
        (
            r#"{"cases": {"ok": {}}, "profiles": {"pr": ["ok", "../x"]}}"#,
            "'pr'",
            "'../x'",
        ),
        (
            r#"{"profiles": {"pr": [], "scheduled": {"a/b": 1}}}"#,
            "'scheduled'",
            "'a/b'",
        ),
        (r#"{"profiles": {"pr": "a/"}}"#, "'pr'", "'/'"),
        (r#"{"profiles": {"pr": [""]}}"#, "'pr'", "''"),
        (r#"{"profiles": {"pr": ["-x"]}}"#, "'pr'", "'-x'"),
    ] {
        assert_eq!(
            refused(declared),
            format!("the GenMC declaration's profile {profile} names the case {name}, and {SHAPE}"),
            "{declared}"
        );
    }
    for declared in [
        "{}",
        "[]",
        r#"{"cases": [], "profiles": []}"#,
        r#"{"cases": {"a": 1}, "profiles": {"pr": 7, "scheduled": [1, null, ["../x"], {"../y": 1}]}}"#,
        r#"{"profiles": {"pr": "ab"}}"#,
    ] {
        assert_eq!(
            check_names(&parse(declared).expect("JSON")),
            Ok(()),
            "{declared}"
        );
    }
    assert_eq!(
        name_refusal("a catalog entry", &Text::from("..")),
        format!("a catalog entry names the case '..', and {SHAPE}")
    );
}
