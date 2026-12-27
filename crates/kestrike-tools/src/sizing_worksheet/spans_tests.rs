use super::{Spans, members};
use crate::heap::limited;
use crate::json::{self, MAX_DEPTH};

const LIMIT: usize = 64 << 10;

fn walked(text: &str, at: usize) -> Option<Spans> {
    members(text, at).unwrap_or_else(|refusal| panic!("{text:?} at {at}: {refusal}"))
}

fn deep(levels: usize) -> String {
    format!("{{\"a\": {}{}}}", "[".repeat(levels), "]".repeat(levels))
}

fn zeros(count: usize) -> String {
    format!("[{}]", vec!["0"; count].join(","))
}

fn keyed(count: usize) -> String {
    let pairs: Vec<String> = (0..count).map(|at| format!("\"k{at}\":null")).collect();
    format!("{{{}}}", pairs.join(","))
}

#[test]
fn members_gives_the_pairs_and_the_refusals_of_the_reader_s_walk() {
    let taken = deep(MAX_DEPTH);
    let refused = deep(MAX_DEPTH + 1);
    let digits = format!("{{\"a\": {}}}", "9".repeat(json::MAX_INTEGER_DIGITS + 1));
    let rows: Vec<(&str, usize)> = vec![
        (
            r#"{"a": 1, "b": "x\"}y", "c": [1, {"d": null}], "e": {"f": true}, "g": -1.5e3, "h": false, "i": null, "j": NaN}"#,
            0,
        ),
        (r#"{"a": 1, "e": {"f": true}}"#, 14),
        ("{}", 0),
        ("{ \t\r\n}", 0),
        ("{ \"a\" :\t[1]\r\n,\n\"b\"\n:\n\"v\" }", 0),
        (r#"{"k": 1, "j": 2, "k": {"k": 3}}"#, 0),
        ("\u{e9}{\"k\": 1, \"k\": 1, \"n\": {}}", 2),
        ("{\"\u{e9}\": \"\u{fc}\", \"p\\u0069ns\": 1}", 0),
        (r#"{"a": "\ud83d\ude00", "\ud800": 1}"#, 0),
        (r#"{"a": [1, 2}, "b": 1}"#, 0),
        (r#"{"a": {"b": 1]}"#, 0),
        (r#"{"a": 1 2}"#, 0),
        (r#"{"a": tru}"#, 0),
        (r#"{"a": "x}"#, 0),
        (r#"{"a": 01}"#, 0),
        (r#"{"\q": 1}"#, 0),
        ("{\"a\tb\": 1}", 0),
        ("{\"a\": \"\tb\"}", 0),
        ("{\"a\":\u{c}1}", 0),
        (r#"{"a": 1} trailing"#, 0),
        (r#" {"a": 1}"#, 0),
        (r#"[{"a": 1}]"#, 0),
        (r#"{"a": 1}"#, 8),
        (r#"{"a": 1}"#, 20),
        (r#"{"a": 1"#, 0),
        (r#"{"a""#, 0),
        (r#"{"a": "#, 0),
        (r#"{"a": }"#, 0),
        (r#"{"a": 1,}"#, 0),
        (r#"{"a" 1}"#, 0),
        (r#"{a: 1}"#, 0),
        (r#"{,}"#, 0),
        (r#"{"a": 1]"#, 0),
        ("{", 0),
        (&taken, 0),
        (&refused, 0),
        (&digits, 0),
    ];
    let mut read = 0;
    for (text, at) in rows {
        let reader = json::member_spans(text, at).ok();
        read += usize::from(reader.is_some());
        assert_eq!(walked(text, at), reader, "{:.60?} at {at}", text);
    }
    assert_eq!(read, 11, "the rows the reader's walk takes");
    assert_eq!(
        walked(r#"{"k": 1, "k": [2]}"#, 0).map(|spans| spans.len()),
        Some(2)
    );
    assert_eq!(
        walked(&taken, 0).map(|spans| spans.len()),
        Some(1),
        "a value of the deepest nesting"
    );
    assert_eq!(walked(&refused, 0), None, "a value one level deeper");
}

#[test]
fn a_reservation_that_fails_is_refused_as_unfit_and_a_syntax_error_is_not() {
    let valued = |items: usize| format!("{{\"a\": {}, \"b\": 1}}", zeros(items));
    for (name, text, smaller, pairs) in [
        (
            "the items of a member's value",
            valued(100_000),
            valued(1_000),
            2,
        ),
        ("the vector of pairs", keyed(20_000), keyed(400), 20_000),
    ] {
        let fitting = limited(LIMIT, || members(&smaller, 0));
        assert!(matches!(fitting, Ok(Some(_))), "{name}: {fitting:?}");
        let refusal = limited(LIMIT, || members(&text, 0)).expect_err(name);
        assert!(refusal.is_unfit(), "{name}: {refusal}");
        assert_eq!(
            walked(&text, 0).map(|spans| spans.len()),
            Some(pairs),
            "{name}, the limit lifted"
        );
    }
    for text in ["{\"a\": 1,}", "[]", "{\"a\": [1}"] {
        assert_eq!(limited(LIMIT, || members(text, 0)), Ok(None), "{text}");
    }
}

#[test]
fn both_walks_give_the_same_spans_on_the_checkout_s_worksheet_and_pin_records() {
    use crate::hit_gate::test_support::top;
    use crate::sizing_worksheet::WORKSHEET;
    use crate::sizing_worksheet::pins::{ACCEPTANCE, READINESS};

    for path in [WORKSHEET, ACCEPTANCE, READINESS] {
        let text = std::fs::read_to_string(top().join(path)).expect("the committed file reads");
        let outer = json::member_spans(&text, 0).expect("the committed file is one object");
        assert!(!outer.is_empty(), "{path}");
        assert_eq!(walked(&text, 0).as_ref(), Some(&outer), "{path}");
        let mut objects = 0;
        for (key, span) in &outer {
            if text.as_bytes()[span.start] != b'{' {
                continue;
            }
            objects += 1;
            let inner = json::member_spans(&text, span.start).expect("a member's object reads");
            assert_eq!(walked(&text, span.start), Some(inner), "{path}: {key}");
        }
        assert!(objects > 0, "{path} holds a member that is an object");
    }
}
