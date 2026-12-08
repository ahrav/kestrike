//! Each row of `cfg_recorded.json` pairs a predicate with its expected formula or refusal, or with
//! the answers for the options it names and the expected truth or refusal. The `rule` of a formula
//! row names the test that compares the library's result with that row.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::json::{self, Object, Value};

use super::recorded_tests::{Pinned, pinned_text};
use super::{Formula, Refusal, cfg_formula, cfg_truth};
use crate::paths::tests::Scratch;

const SCRIPT: &str = "scripts/verify-receipts.py";

type Pair = (String, Option<String>);

fn recorded() -> Value {
    json::parse_unique(include_str!("cfg_recorded.json")).unwrap()
}

fn object(value: &Value) -> &Object {
    let Value::Object(members) = value else {
        panic!("expected an object: {value:?}")
    };
    members
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("expected an array: {value:?}")
    };
    items
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    object(value)
        .get(name)
        .unwrap_or_else(|| panic!("no {name} in {value:?}"))
}

fn string(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected a string: {value:?}")
    };
    text.to_str().unwrap()
}

fn rows<'a>(doc: &'a Value, member: &str) -> impl Iterator<Item = &'a Value> {
    array(field(doc, member)).iter()
}

fn pairs(value: &Value) -> Vec<Pair> {
    array(value)
        .iter()
        .map(|pair| match array(pair) {
            [word, Value::Null] => (string(word).to_owned(), None),
            [word, value] => (string(word).to_owned(), Some(string(value).to_owned())),
            other => panic!("expected a pair: {other:?}"),
        })
        .collect()
}

fn json_of(formula: &Formula) -> Value {
    let list = |parts: &[Formula]| Value::Array(parts.iter().map(json_of).collect());
    let word = |word: &str| Value::String(word.into());
    Value::Array(match formula {
        Formula::All(parts) => vec![word("all"), list(parts)],
        Formula::Any(parts) => vec![word("any"), list(parts)],
        Formula::Not(part) => vec![word("not"), json_of(part)],
        Formula::Is { word: name, value } => vec![
            word("is"),
            word(name),
            value.as_deref().map_or(Value::Null, word),
        ],
    })
}

fn checkout() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn check_formula(row: &Value) {
    if object(row).get("difference").is_some() {
        let Value::String(text) = field(row, "predicate") else {
            panic!("expected a predicate: {row:?}")
        };
        assert!(text.to_str().is_none(), "{row:?}");
        return;
    }
    let predicate = string(field(row, "predicate"));
    let found = cfg_formula(predicate);
    match object(row).get("class").map(string) {
        None => assert_eq!(
            found.as_ref().map(json_of),
            Ok(field(row, "formula").clone()),
            "{predicate:?}"
        ),
        Some(class) => {
            let refusal = found.expect_err(predicate);
            let named = match refusal {
                Refusal::Unparsed(_) => "Unparsed",
                Refusal::Depth(_) => "ValueError",
            };
            assert_eq!(
                (named, refusal.to_string().as_str()),
                (class, string(field(row, "sentence"))),
                "{predicate:?}"
            );
        }
    }
}

const RULES: [&str; 6] = ["tokens", "values", "keywords", "unparsed", "depth", "names"];

fn check_rule(wanted: &str) {
    let doc = recorded();
    let mut held = 0;
    for row in rows(&doc, "formulas") {
        let rule = string(field(row, "rule"));
        assert!(RULES.contains(&rule), "{row:?}");
        if rule == wanted {
            check_formula(row);
            held += 1;
        }
    }
    assert!(held > 0, "no row of {wanted:?}");
}

fn row_of<'a>(doc: &'a Value, member: &str, predicate: &str) -> &'a Value {
    rows(doc, member)
        .find(|row| field(row, "predicate") == &Value::String(predicate.into()))
        .unwrap_or_else(|| panic!("no row of {predicate:?} in {member}"))
}

fn check_truth(row: &Value) {
    let predicate = string(field(row, "predicate"));
    let formula = cfg_formula(predicate).unwrap();
    assert_eq!(&json_of(&formula), field(row, "formula"), "{predicate:?}");
    let (holds, refuses) = (pairs(field(row, "holds")), pairs(field(row, "refuses")));
    let mut asked = Vec::new();
    let truth = cfg_truth(&formula, |word, value| {
        let pair = (word.to_owned(), value.map(str::to_owned));
        asked.push(pair.clone());
        if refuses.contains(&pair) {
            Err(pair)
        } else {
            Ok(holds.contains(&pair))
        }
    });
    assert_eq!(asked, pairs(field(row, "asked")), "{predicate:?}");
    match field(row, "truth") {
        &Value::Bool(expected) => assert_eq!(truth, Ok(expected), "{predicate:?}"),
        Value::Null => {
            assert_eq!(refuses.len(), 1, "{predicate:?}");
            assert_eq!(truth, Err(refuses[0].clone()), "{predicate:?}");
        }
        other => panic!("expected a truth: {other:?}"),
    }
}

fn nested(depth: usize) -> String {
    format!("{}a{}", "not(".repeat(depth), ")".repeat(depth))
}

#[test]
fn a_predicate_is_read_token_by_token() {
    check_rule("tokens");
}

#[test]
fn a_value_is_its_text_with_each_escape_taken() {
    check_rule("values");
}

#[test]
fn a_keyword_names_no_option() {
    check_rule("keywords");
}

#[test]
fn a_predicate_that_does_not_parse_is_refused_by_its_text() {
    check_rule("unparsed");
    let doc = recorded();
    for predicate in [
        "all(test",
        "not(test, miri)",
        "test miri",
        "all(test miri)",
        "all(test))",
        "target_os = linux",
        "target_os =",
        "",
    ] {
        let row = row_of(&doc, "formulas", predicate);
        assert_eq!(string(field(row, "class")), "Unparsed", "{predicate:?}");
        check_formula(row);
    }
}

#[test]
fn a_predicate_nested_past_the_bound_is_refused() {
    check_rule("depth");
    let doc = recorded();
    let inside = row_of(&doc, "formulas", &nested(64));
    assert!(object(inside).get("formula").is_some());
    check_formula(inside);
    let past = nested(65);
    assert_eq!(
        string(field(row_of(&doc, "formulas", &past), "class")),
        "ValueError"
    );
    assert_eq!(cfg_formula(&past), Err(Refusal::Depth(past.clone())));
}

#[test]
fn every_part_of_a_list_is_asked() {
    let doc = recorded();
    rows(&doc, "truths").for_each(check_truth);
    for predicate in ["kani", "feature = \"wide\""] {
        assert!(
            rows(&doc, "truths").any(|row| field(row, "predicate")
                == &Value::String(predicate.into())
                && !array(field(row, "refuses")).is_empty()),
            "{predicate:?}"
        );
    }
}

#[test]
fn a_name_outside_ascii_is_read_in_its_nfc_form() {
    check_rule("names");
    let doc = recorded();
    let different = rows(&doc, "formulas")
        .filter(|row| object(row).get("difference").is_some())
        .count();
    assert_eq!(different, 3);
    assert_eq!(
        cfg_formula("cafe\u{301}"),
        Ok(Formula::Is {
            word: "caf\u{e9}".to_owned(),
            value: None
        })
    );
}

const PINNED: [(&str, Pinned, usize); 3] = [
    ("functions", Pinned::Function, 5),
    ("assignments", Pinned::Assignment, 6),
    ("classes", Pinned::Class, 1),
];

fn changed_in(source: &str) -> Vec<String> {
    let doc = recorded();
    let pinned = field(field(field(&doc, "recording"), "texts"), SCRIPT);
    PINNED
        .iter()
        .flat_map(|&(member, kind, _)| {
            object(field(pinned, member))
                .iter()
                .map(move |(name, digest)| (kind, name.to_str().unwrap(), string(digest)))
        })
        .filter(|&(kind, name, digest)| {
            crate::python::hexdigest(pinned_text(source, kind, name).as_bytes()) != digest
        })
        .map(|(_, name, _)| name.to_owned())
        .collect()
}

fn changed_texts(path: &Path) -> Option<Vec<String>> {
    match fs::read_to_string(path) {
        Ok(source) => Some(changed_in(&source)),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

fn planted(source: &str, kind: Pinned, name: &str, from: &str, to: &str) -> String {
    let item = pinned_text(source, kind, name);
    assert_eq!(item.matches(from).count(), 1, "{from}");
    source.replacen(item, &item.replacen(from, to, 1), 1)
}

#[test]
fn the_script_s_cfg_texts_hold_their_recorded_digests() {
    let doc = recorded();
    let head = field(&doc, "recording");
    assert_eq!(string(field(head, "interpreter")), "3.9.25");
    let pinned = field(field(head, "texts"), SCRIPT);
    assert_eq!(field(pinned, "blob"), field(field(head, "loaded"), SCRIPT));
    let mut walked: Vec<_> = object(field(head, "walk"))
        .iter()
        .filter(|(_, kind)| string(kind) != "imports")
        .map(|(name, _)| name.to_str().unwrap())
        .collect();
    let mut held = Vec::new();
    for (member, _, count) in PINNED {
        let digests = object(field(pinned, member));
        assert_eq!(digests.len(), count, "{member}");
        held.extend(digests.iter().map(|(name, _)| name.to_str().unwrap()));
    }
    held.sort_unstable();
    walked.sort_unstable();
    assert_eq!(held, walked);

    let scratch = Scratch::new("cfg-pins");
    assert_eq!(changed_texts(&scratch.0.join("verify-receipts.py")), None);
    let Some(changed) = changed_texts(&checkout().join(SCRIPT)) else {
        return;
    };
    assert_eq!(changed, Vec::<String>::new());
    let source = fs::read_to_string(checkout().join(SCRIPT)).unwrap();
    let pattern = planted(
        &source,
        Pinned::Assignment,
        "CFG_TOKEN",
        "re.compile(",
        "re.compile( ",
    );
    assert_eq!(changed_in(&pattern), ["CFG_TOKEN"]);
    let function = planted(
        &source,
        Pinned::Function,
        "word_of",
        "return name",
        "return  name",
    );
    assert_eq!(changed_in(&function), ["word_of"]);
    let other = format!("{source}\ndef unpinned_probe():\n    return 0\n");
    assert_eq!(changed_in(&other), Vec::<String>::new());
}
