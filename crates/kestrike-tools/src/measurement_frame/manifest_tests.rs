use std::collections::BTreeSet;

use toml::de::DeTable;

use super::{Roots, manifest_roots};
use crate::json::Value;
use crate::measurement_frame::replay::recorded;

const DIFFERENCES: [&str; 18] = [
    "toml11_escape_x_bin",
    "toml11_escape_e_bin",
    "lowercase_datetime",
    "array_of_tables_dotted",
    "toml11_inline_newline",
    "toml11_inline_comma",
    "toml11_escape_e",
    "toml11_escape_x",
    "toml11_time",
    "second_60",
    "year_0000",
    "digits_4301",
    "nested_81",
    "dotted_81",
    "lone_carriage_return",
    "header_then_dotted",
    "crlf",
    "nested_1000",
];

fn texts(value: &Value) -> Vec<String> {
    let Value::Array(items) = value else {
        panic!("an array, not {value:?}");
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text.to_str().expect("a recorded path is UTF-8").to_owned(),
            other => panic!("a text, not {other:?}"),
        })
        .collect()
}

fn row(name: &str) -> (String, Option<Roots>) {
    let Value::Array(rows) = recorded("manifest_roots") else {
        panic!("the recorded manifests are an array");
    };
    for row in rows {
        let Value::Array(row) = row else {
            panic!("a recorded manifest is an array");
        };
        let [
            Value::String(given),
            Value::String(text),
            Value::Object(roots),
        ] = &row[..]
        else {
            panic!("a recorded manifest is a name, a text and its roots");
        };
        if *given != name {
            continue;
        }
        let text = text
            .to_str()
            .expect("a recorded manifest is UTF-8")
            .to_owned();
        if let Some(raised) = roots.get("raises") {
            assert!(
                matches!(raised, Value::String(class) if *class == "RecursionError")
                    && roots.len() == 1,
                "{name} records one raise of RecursionError, not {roots:?}"
            );
            return (text, None);
        }
        let flag = |key: &str| match roots.get(key) {
            Some(Value::Bool(flag)) => *flag,
            other => panic!("{key} is a boolean, not {other:?}"),
        };
        let inferred = match roots.get("inferred") {
            Some(Value::Array(places)) => places.iter().map(texts).collect(),
            other => panic!("inferred is an array, not {other:?}"),
        };
        let named = texts(roots.get("named").expect("the roots hold named"));
        return (
            text,
            Some(Roots {
                library: flag("library"),
                autobins: flag("autobins"),
                named: named.into_iter().collect(),
                inferred,
            }),
        );
    }
    panic!("the recorded manifests hold {name}");
}

fn agreed(name: &str) -> Roots {
    let (text, expected) = row(name);
    let expected = expected.unwrap_or_else(|| panic!("the interpreter gave {name} its roots"));
    assert_eq!(
        manifest_roots(&text).expect("the reader thread starts"),
        expected,
        "{name}"
    );
    expected
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

#[test]
fn every_recorded_manifest_outside_the_stated_differences_gives_the_recorded_roots() {
    let Value::Array(rows) = recorded("manifest_roots") else {
        panic!("the recorded manifests are an array");
    };
    let mut agreeing = 0;
    for row in rows {
        let Value::Array(row) = row else {
            panic!("a recorded manifest is an array");
        };
        let Some(Value::String(name)) = row.first() else {
            panic!("a recorded manifest is named");
        };
        let name = name.to_str().expect("a name is UTF-8");
        if !DIFFERENCES.contains(&name) {
            agreed(name);
            agreeing += 1;
        }
    }
    assert_eq!(agreeing, rows.len() - DIFFERENCES.len());
}

enum Member {
    Library,
    Autobins,
    Named,
    Inferred,
}

fn differ(one: &Roots, other: &Roots, member: Member) -> bool {
    match member {
        Member::Library => one.library() != other.library(),
        Member::Autobins => one.autobins() != other.autobins(),
        Member::Named => one.named() != other.named(),
        Member::Inferred => one.inferred() != other.inferred(),
    }
}

fn contrast(malformed: &str, taken: &str, read: Member) {
    let (one, other) = (agreed(malformed), agreed(taken));
    assert!(
        differ(&one, &other, read),
        "{malformed} beside {taken}: {one:?} and {other:?}"
    );
}

#[test]
fn a_lib_of_another_kind_than_a_table_leaves_no_library_root() {
    contrast("lib_integer", "lib_table", Member::Library);
    contrast("lib_text", "lib_table", Member::Library);
}

#[test]
fn a_lib_path_of_another_kind_than_a_text_leaves_no_library_root() {
    contrast("lib_path_integer", "lib_path_spelled", Member::Library);
    contrast("lib_path_date", "lib_path_spelled", Member::Library);
}

#[test]
fn a_lib_path_that_normalizes_elsewhere_leaves_no_library_root() {
    contrast("lib_path_other", "lib_path_spelled", Member::Library);
}

#[test]
fn autobins_other_than_the_boolean_true_stops_cargo_finding_binaries() {
    contrast("autobins_false", "autobins_true", Member::Autobins);
    contrast("autobins_text", "autobins_true", Member::Autobins);
    contrast("autobins_integer", "autobins_true", Member::Autobins);
    assert!(agreed("package").autobins());
}

#[test]
fn a_package_that_is_no_table_finds_no_binary_by_itself_and_gives_no_name() {
    for control in ["empty", "package_table_autobins_true", "no_package_name"] {
        assert!(agreed(control).autobins(), "{control}");
    }
    for name in [
        "package_integer",
        "package_text_alone",
        "package_array_autobins_false",
        "package_array_autobins_true",
        "package_text_autobins",
        "package_integer_bin_name",
    ] {
        let roots = agreed(name);
        assert!(!roots.autobins(), "{name}");
        assert!(
            roots.named().is_empty() && roots.inferred().is_empty(),
            "{name}"
        );
    }
    let own = agreed("own_name");
    assert!(own.autobins() && !own.inferred().is_empty());
    for name in ["package_text", "package_array_named"] {
        let roots = agreed(name);
        assert!(!roots.autobins() && roots.inferred().is_empty(), "{name}");
    }
    let pathed = agreed("package_integer_bin_path");
    assert!(!pathed.autobins() && pathed.inferred().is_empty());
    assert_eq!(*pathed.named(), set(&["src/bin/ab.rs"]));
}

#[test]
fn a_bin_that_is_no_array_of_tables_names_no_binary() {
    contrast("bin_text", "bin_path", Member::Named);
    contrast("bin_table", "bin_path", Member::Named);
    contrast("bin_member_integer", "bin_path", Member::Named);
    contrast("bin_member_mixed", "bin_path", Member::Named);
}

#[test]
fn a_bin_path_of_another_kind_than_a_text_names_no_binary() {
    contrast("bin_path_integer", "bin_path", Member::Named);
    assert_eq!(*agreed("bin_path_spelled").named(), set(&["src/x.rs"]));
}

#[test]
fn a_binary_name_is_matched_only_where_one_table_gives_it_without_a_slash() {
    contrast("bin_name_slash", "bin_name", Member::Inferred);
    contrast("bin_name_twice", "bin_name", Member::Inferred);
    contrast(
        "bin_name_with_and_without_path",
        "bin_name",
        Member::Inferred,
    );
    contrast("bin_name_integer", "bin_name", Member::Inferred);
}

#[test]
fn a_binary_name_is_matched_only_under_a_package_name_that_is_a_non_empty_text() {
    contrast("no_package_name", "bin_name", Member::Inferred);
    contrast("empty_package_name", "bin_name", Member::Inferred);
    contrast("package_name_integer", "bin_name", Member::Inferred);
}

#[test]
fn the_package_s_own_name_adds_src_main_rs_to_its_places() {
    let own = agreed("own_name");
    let other = agreed("bin_name");
    assert_eq!(own.inferred().iter().map(Vec::len).collect::<Vec<_>>(), [3]);
    assert_eq!(
        other.inferred().iter().map(Vec::len).collect::<Vec<_>>(),
        [2]
    );
    agreed("own_and_other");
    agreed("bin_name_dot");
    agreed("bin_name_empty");
}

#[test]
fn a_header_or_key_inside_a_string_a_comment_or_an_array_is_text() {
    for name in ["header_in_string", "key_in_string", "comment", "array"] {
        assert_eq!(agreed(name), agreed("package"), "{name}");
    }
}

#[test]
fn a_key_written_with_an_escape_dotted_or_inline_is_the_table_it_spells() {
    contrast("key_escaped", "package", Member::Library);
    contrast("key_dotted", "package", Member::Autobins);
    contrast("key_inline", "package", Member::Autobins);
    for name in ["key_dotted", "key_inline"] {
        let roots = agreed(name);
        assert!(!roots.library() && !roots.autobins(), "{name}");
        assert_eq!(*roots.named(), set(&["src/y.rs"]), "{name}");
        assert!(!roots.inferred().is_empty(), "{name}");
    }
    contrast("key_quoted_dotted", "package", Member::Autobins);
    contrast("bin_inline", "package", Member::Named);
}

#[test]
fn a_text_the_reader_refuses_gives_no_root() {
    for name in [
        "repeated_key",
        "repeated_table",
        "refused",
        "surrogate_escape",
    ] {
        assert!(DeTable::parse(&row(name).0).is_err(), "{name}");
        assert_eq!(agreed(name), Roots::none(), "{name}");
    }
    assert_eq!(agreed("empty"), agreed("package"));
}

#[test]
fn a_text_that_starts_with_u_feff_gives_no_root_though_the_reader_takes_it() {
    let (text, _) = row("bom");
    assert!(DeTable::parse(&text).is_ok());
    assert_eq!(agreed("bom"), Roots::none());
    let bare = text
        .strip_prefix('\u{feff}')
        .expect("the text starts with U+FEFF");
    assert_eq!(bare, row("lib_path_integer").0);
    assert_eq!(agreed("bom_inside"), agreed("lib_path_integer"));
}

fn differs(name: &str, parsed: bool, found: &Roots) {
    let (text, expected) = row(name);
    assert_eq!(DeTable::parse(&text).is_ok(), parsed, "{name}");
    assert_eq!(
        manifest_roots(&text).expect("the reader thread starts"),
        *found,
        "{name}"
    );
    assert_ne!(expected.as_ref(), Some(found), "{name}");
}

fn only_autobins() -> Roots {
    Roots {
        autobins: true,
        ..Roots::none()
    }
}

fn only_autobins_and_library() -> Roots {
    Roots {
        library: true,
        ..only_autobins()
    }
}

#[test]
fn a_form_of_toml_1_1_alone_gives_its_roots_where_the_interpreter_s_reader_gives_none() {
    for name in [
        "toml11_inline_newline",
        "toml11_inline_comma",
        "toml11_escape_e",
        "toml11_escape_x",
        "toml11_time",
    ] {
        assert_eq!(row(name).1, Some(Roots::none()), "{name}");
        differs(name, true, &only_autobins());
    }
}

#[test]
fn a_second_of_60_a_year_of_0000_and_an_integer_past_4300_digits_parse() {
    for name in ["second_60", "year_0000", "digits_4301"] {
        assert_eq!(row(name).1, Some(Roots::none()), "{name}");
        differs(name, true, &only_autobins());
    }
    assert_eq!(agreed("digits_4300"), only_autobins());
}

#[test]
fn nesting_or_a_dotted_key_past_80_levels_is_refused() {
    for name in ["nested_81", "dotted_81"] {
        assert_eq!(row(name).1, Some(only_autobins()), "{name}");
        differs(name, false, &Roots::none());
    }
    assert_eq!(agreed("nested_80"), only_autobins());
    assert_eq!(agreed("dotted_80"), only_autobins());
}

#[test]
fn a_lone_carriage_return_in_a_multi_line_string_is_refused() {
    assert_eq!(row("lone_carriage_return").1, Some(only_autobins()));
    differs("lone_carriage_return", false, &Roots::none());
}

#[test]
fn a_table_that_a_header_defines_and_a_later_dotted_key_extends_is_refused() {
    assert_eq!(row("header_then_dotted").1, Some(only_autobins()));
    differs("header_then_dotted", false, &Roots::none());
}

#[test]
fn a_carriage_return_and_line_feed_inside_a_multi_line_string_stay() {
    let (_, expected) = row("crlf");
    assert_eq!(
        expected.expect("the interpreter gave roots").named,
        set(&["a\nb.rs"])
    );
    let found = Roots {
        library: true,
        autobins: true,
        named: set(&["a\r\nb.rs"]),
        inferred: BTreeSet::new(),
    };
    differs("crlf", true, &found);
}

/// The text nests 1,000 arrays, so the case parses on a thread with an 8 MiB stack.
#[test]
fn nesting_past_the_interpreter_s_recursion_limit_gives_no_root() {
    assert_eq!(row("nested_1000").1, None);
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| differs("nested_1000", false, &Roots::none()))
        .expect("the case's thread starts")
        .join()
        .expect("the case's thread ends");
}

#[test]
fn a_carriage_return_with_its_line_feed_and_a_later_table_header_parse() {
    assert_eq!(agreed("carriage_return_line_feed"), only_autobins());
    assert_eq!(agreed("header_then_header"), only_autobins());
}

#[test]
fn an_integer_without_digits_or_with_a_digit_outside_ascii_gives_no_root() {
    for name in [
        "integer_prefix_without_digits",
        "integer_underscore_later_digit",
    ] {
        assert!(DeTable::parse(&row(name).0).is_ok(), "{name}");
        assert_eq!(agreed(name), Roots::none(), "{name}");
    }
    assert_eq!(agreed("digits_4300"), only_autobins());
}

#[test]
fn a_lowercase_datetime_parses() {
    assert_eq!(row("lowercase_datetime").1, Some(Roots::none()));
    differs("lowercase_datetime", true, &only_autobins());
}

#[test]
fn a_dotted_key_that_sets_a_key_of_the_last_element_of_an_array_of_tables_is_refused() {
    assert_eq!(row("array_of_tables_dotted").1, Some(only_autobins()));
    differs("array_of_tables_dotted", false, &Roots::none());
    assert_eq!(agreed("array_of_tables_header"), only_autobins());
    let child = row("array_of_tables_dotted")
        .0
        .replacen("arr.v = 1", "arr.t.v = 1", 1);
    assert!(child.contains("\narr.t.v = 1\n"), "{child}");
    assert!(DeTable::parse(&child).is_ok(), "{child}");
    assert_eq!(
        manifest_roots(&child).expect("the reader thread starts"),
        only_autobins()
    );
}

#[test]
fn autolib_false_leaves_the_library_in_place() {
    assert!(agreed("autolib_false").library());
}

#[test]
fn the_deepest_tree_the_reader_admits_gives_its_roots() {
    let (text, _) = row("deepest_tree");
    assert_eq!(agreed("deepest_tree"), only_autobins());
    let deeper =
        text.replacen("at = ", "at = { k = ", 1)
            .replacen("\n[package]", " }\n[package]", 1);
    std::thread::Builder::new()
        .stack_size(super::STACK)
        .spawn(move || {
            assert!(DeTable::parse(&text).is_ok());
            assert!(DeTable::parse(&deeper).is_err());
        })
        .expect("the case's thread starts")
        .join()
        .expect("the case's thread ends");
}

#[test]
fn a_binary_with_a_path_infers_no_place_from_its_name() {
    let roots = agreed("bin_name_path_once");
    assert!(roots.inferred().is_empty());
    assert!(!agreed("bin_name").inferred().is_empty());
}

#[test]
fn one_malformed_binary_empties_the_places_of_the_others() {
    for name in ["bin_name_beside_integer", "bin_name_beside_path_integer"] {
        assert!(agreed(name).inferred().is_empty(), "{name}");
    }
}

#[test]
fn signed_and_radix_integers_pass_and_a_prefix_without_digits_anywhere_gives_no_root() {
    assert_ne!(agreed("integers_valid"), Roots::none());
    for name in ["integer_in_nested_array", "integer_at_top"] {
        assert!(DeTable::parse(&row(name).0).is_ok(), "{name}");
        assert_eq!(agreed(name), Roots::none(), "{name}");
    }
}

#[test]
fn a_prefix_without_digits_behind_a_valid_integer_of_a_table_gives_no_root() {
    let (malformed, valid) = (
        "integer_behind_valid_key_of_table",
        "integer_behind_valid_key_of_table_valid",
    );
    let text = row(malformed).0;
    assert!(text.ends_with("[x]\na = 1\nb = 0x\n"), "{text}");
    assert_eq!(row(valid).0, text.replacen("b = 0x\n", "b = 0x1\n", 1));
    assert!(DeTable::parse(&text).is_ok());
    assert_eq!(agreed(malformed), Roots::none());
    assert_eq!(agreed(valid), only_autobins_and_library());
}

#[test]
fn an_escape_of_toml_1_1_decodes_to_its_character() {
    for (name, path) in [
        ("toml11_escape_x_bin", "src/x.rs"),
        ("toml11_escape_e_bin", "src/\u{1b}.rs"),
    ] {
        assert_eq!(row(name).1, Some(Roots::none()), "{name}");
        let found = Roots {
            library: true,
            autobins: true,
            named: set(&[path]),
            inferred: BTreeSet::new(),
        };
        differs(name, true, &found);
    }
}

#[test]
fn a_dotted_or_inline_key_decodes_to_the_table_its_header_gives() {
    assert_eq!(agreed("key_dotted_kept"), agreed("key_inline_kept"));
    assert_ne!(agreed("key_dotted_kept"), Roots::none());
}

#[test]
fn a_table_extended_by_a_header_after_its_dotted_definition_is_refused_by_both_readers() {
    assert!(DeTable::parse(&row("dotted_then_header").0).is_err());
    assert_eq!(agreed("dotted_then_header"), Roots::none());
}

#[test]
fn a_letter_in_a_decimal_integer_gives_no_root() {
    assert!(DeTable::parse(&row("integer_decimal_letter").0).is_ok());
    assert_eq!(agreed("integer_decimal_letter"), Roots::none());
}

#[test]
fn the_deepest_headers_keys_and_inline_tables_the_reader_admits_give_their_roots() {
    let (text, _) = row("deepest_headers");
    assert_eq!(agreed("deepest_headers"), agreed("package"));
    let header = vec!["h"; 80].join(".");
    let key = vec!["k"; 80].join(".");
    let deeper = [
        text.replacen(
            &format!("[[{header}]]\n"),
            &format!("[[{header}]]\n[[{header}.h]]\n"),
            1,
        ),
        text.replacen(&format!("{key} = "), &format!("{key}.k = "), 1),
        text.replacen("{}", "{ a = {} }", 1),
    ];
    std::thread::Builder::new()
        .stack_size(super::STACK)
        .spawn(move || {
            assert!(DeTable::parse(&text).is_ok());
            for deeper in &deeper {
                assert!(DeTable::parse(deeper).is_err());
            }
        })
        .expect("the case's thread starts")
        .join()
        .expect("the case's thread ends");
}

#[test]
fn a_thread_that_does_not_start_is_a_fault_that_names_it() {
    let found = super::on_stack(1 << 62, "the case's thread", || ());
    let Err(refusal) = found else {
        panic!("a stack of 2^62 bytes starts no thread");
    };
    assert_eq!(refusal.kind(), crate::hit_gate::Kind::Fault);
    assert!(
        refusal.sentence().starts_with(&crate::text::Text::from(
            "the case's thread does not start: "
        )),
        "{refusal:?}"
    );
    assert_eq!(
        super::on_stack(1 << 20, "the case's thread", || 7).ok(),
        Some(7)
    );
    let Err(refusal) = super::roots_on(1 << 62, "") else {
        panic!("a stack of 2^62 bytes starts no thread");
    };
    assert_eq!(refusal.kind(), crate::hit_gate::Kind::Fault);
    assert!(
        refusal.sentence().starts_with(&crate::text::Text::from(
            "the manifest's reader thread does not start: "
        )),
        "{refusal:?}"
    );
    assert_eq!(super::roots_on(1 << 20, "").ok(), Some(agreed("empty")));
}

#[test]
fn a_panic_on_the_started_thread_resumes_on_its_caller() {
    let caught = std::panic::catch_unwind(|| {
        super::on_stack(1 << 20, "the case's thread", || std::panic::panic_any(7_u8))
    });
    let payload = caught.expect_err("the panic reaches the caller");
    assert_eq!(payload.downcast_ref::<u8>(), Some(&7));
}
