//! The set tests, the iteration and an item's reads over values of each kind.

use super::{Fault, Item, items, keys, members};
use crate::json::{self, Value};
use crate::text::Text;

fn value(text: &str) -> Value {
    json::parse(text).expect("the row's value is JSON")
}

/// For each value and names: whether every name is a member of the value's set, and whether every member
/// is a name. A string's members are its code points, so a name of two code points is no member of one
/// and a lone surrogate equals no name; an array's member that is no string equals no name; an empty value
/// holds no name and lies within every list of names.
#[test]
fn a_set_test_reads_keys_items_and_code_points() {
    let rows: [(&str, &[&str], bool, bool); 23] = [
        (r#""ab""#, &["a"], true, false),
        (r#""ab""#, &["a", "b"], true, true),
        (r#""ab""#, &["ab"], false, false),
        (r#""ab""#, &["c"], false, false),
        (r#""ab""#, &["a", "b", "c"], false, true),
        (r#""aaaa""#, &["a"], true, true),
        (r#""""#, &[], true, true),
        (r#""""#, &["a"], false, true),
        (r#""d\u00e9""#, &["\u{e9}"], true, false),
        (r#""d\u00e9""#, &["d", "\u{e9}"], true, true),
        (r#""\ud800a""#, &["a"], true, false),
        (r#""\ud800""#, &["a"], false, false),
        (r#"[1, "a", true, null, 1.5]"#, &["a"], true, false),
        (r#"["a", "a"]"#, &["a"], true, true),
        (r#"["a", "b"]"#, &["a", "b"], true, true),
        (r#"["a", "b"]"#, &["a"], true, false),
        ("[]", &[], true, true),
        ("[]", &["a"], false, true),
        (r#"{"a": 1, "b": 2}"#, &["a"], true, false),
        (r#"{"a": 1, "b": 2}"#, &["a", "b"], true, true),
        (r#"{"a": 1, "b": 2}"#, &["a", "b", "c"], false, true),
        ("{}", &[], true, true),
        ("{}", &["a"], false, true),
    ];
    for (text, names, holds_all, within) in rows {
        let value = value(text);
        let set = members(&value).unwrap_or_else(|fault| panic!("{text}: {fault}"));
        assert_eq!(set.holds_all(names), holds_all, "{names:?} <= set({text})");
        assert_eq!(set.within(names), within, "set({text}) <= {names:?}");
        if let Value::Object(object) = &value {
            let set = keys(object);
            assert_eq!(
                set.holds_all(names),
                holds_all,
                "{names:?} <= the keys of {text}"
            );
            assert_eq!(set.within(names), within, "the keys of {text} <= {names:?}");
        }
    }
}

/// A set of an array is refused for its first item that is an array or an object, wherever a string
/// stands beside it, and a set of a number, a boolean or null for the value's kind.
#[test]
fn a_set_is_refused_for_the_first_item_it_cannot_hold_and_for_a_value_it_cannot_iterate() {
    let rows = [
        (r#"["a", [1], {}]"#, Fault::Hashed("an array")),
        ("[{}, [1]]", Fault::Hashed("an object")),
        ("[1, [2]]", Fault::Hashed("an array")),
        ("5", Fault::Iterated("an integer")),
        ("1.5", Fault::Iterated("a float")),
        ("true", Fault::Iterated("a boolean")),
        ("null", Fault::Iterated("null")),
    ];
    for (text, fault) in rows {
        assert_eq!(members(&value(text)).err(), Some(fault), "set({text})");
    }
}

/// An iteration gives an object's keys, an array's items and a string's code points in the order the
/// value holds them, with each repeat: keys in document order where that differs from sorted order, an
/// array's equal items side by side, and a string's code points out of ascending order. An empty value
/// gives none, and a number or null is a fault.
#[test]
fn an_iteration_gives_keys_items_and_code_points_in_order() {
    fn listed(value: &Value) -> Result<Vec<Item<'_>>, Fault> {
        items(value).map(Iterator::collect)
    }
    let (a, b, c) = (Text::from("a"), Text::from("b"), Text::from("c"));
    assert_eq!(
        listed(&value(r#"{"b": 1, "c": 2, "a": 3}"#)),
        Ok(vec![Item::Key(&b), Item::Key(&c), Item::Key(&a)])
    );
    let entries = [
        value(r#""b""#),
        value(r#""b""#),
        value("1"),
        value(r#""a""#),
        value("[2]"),
        value("1"),
    ];
    assert_eq!(
        listed(&value(r#"["b", "b", 1, "a", [2], 1]"#)),
        Ok(entries.iter().map(Item::Entry).collect())
    );
    assert_eq!(
        listed(&value(r#""\u00e9dd\u00e9a""#)),
        Ok([0xe9, 0x64, 0x64, 0xe9, 0x61]
            .into_iter()
            .map(Item::CodePoint)
            .collect())
    );
    for empty in [r#""""#, "[]", "{}"] {
        assert_eq!(listed(&value(empty)), Ok(Vec::new()), "{empty}");
    }
    assert_eq!(listed(&value("5")), Err(Fault::Iterated("an integer")));
    assert_eq!(listed(&value("null")), Err(Fault::Iterated("null")));
}

/// An item read by key is an array's item that is an object. A key and a code point are strings, and a
/// string read by key is a fault, as an array's item of another kind is.
#[test]
fn an_item_is_read_by_key_where_it_is_an_object() {
    let (key, entry) = (Text::from("a"), value(r#"{"a": 1}"#));
    let Value::Object(object) = &entry else {
        unreachable!()
    };
    assert_eq!(Item::Entry(&entry).object(), Ok(object));
    let string = Fault::Keyed("a string");
    assert_eq!(Item::Key(&key).object(), Err(string.clone()));
    assert_eq!(Item::CodePoint(0x61).object(), Err(string.clone()));
    assert_eq!(Item::Entry(&value(r#""a""#)).object(), Err(string));
    assert_eq!(
        Item::Entry(&value("[]")).object(),
        Err(Fault::Keyed("an array"))
    );
    assert_eq!(
        Item::Entry(&value("5")).object(),
        Err(Fault::Keyed("an integer"))
    );
}

/// A prefix starts a key and an array's string by their code points, a lone surrogate after the prefix
/// included, and a code point where the prefix is empty or is that code point. An array's item that is no
/// string is a fault of its kind.
#[test]
fn a_prefix_starts_a_string_item_and_a_code_point_that_equals_it() {
    let text = |text: &str| Text::from(text);
    let string = |text: &str| Value::String(Text::from(text));
    let surrogate = value(r#""KE\ud800""#);
    let Value::String(lone) = &surrogate else {
        unreachable!()
    };
    let rows = [
        (Item::CodePoint(0x4b), "K", Ok(true)),
        (Item::CodePoint(0x4b), "KE", Ok(false)),
        (Item::CodePoint(0x4b), "", Ok(true)),
        (Item::CodePoint(0x6b), "K", Ok(false)),
        (Item::CodePoint(0xd800), "K", Ok(false)),
        (Item::Key(&text("KE")), "K", Ok(true)),
        (Item::Key(&text("KEY")), "KE", Ok(true)),
        (Item::Key(&text("key")), "KE", Ok(false)),
        (Item::Key(&text("")), "K", Ok(false)),
        (Item::Key(lone), "KE", Ok(true)),
        (Item::Entry(&surrogate), "KE", Ok(true)),
        (Item::Key(lone), "KEY", Ok(false)),
        (Item::Entry(&string("KE")), "K", Ok(true)),
        (Item::Entry(&string("KEY")), "KE", Ok(true)),
        (Item::Entry(&string("key")), "KE", Ok(false)),
        (Item::Entry(&string("")), "K", Ok(false)),
        (
            Item::Entry(&value("5")),
            "K",
            Err(Fault::Text("an integer")),
        ),
        (Item::Entry(&value("null")), "K", Err(Fault::Text("null"))),
        (Item::Entry(&value("[]")), "K", Err(Fault::Text("an array"))),
        (
            Item::Entry(&value("{}")),
            "K",
            Err(Fault::Text("an object")),
        ),
    ];
    for (item, prefix, starts) in rows {
        assert_eq!(item.starts_with(prefix), starts, "{item:?} and {prefix:?}");
    }
}
