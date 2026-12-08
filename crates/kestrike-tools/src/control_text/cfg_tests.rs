//! Each row of `cfg_recorded.json` pairs a predicate with its expected formula or refusal, or with
//! the answers for the options it names and the expected truth or refusal. The `rule` of a formula
//! row names the test that compares the library's result with that row.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::json::{self, Object, Value};

use super::cfg::{Node, name_of};
use super::recorded_tests::{Pinned, pinned_text};
use super::{Formula, Refusal, cfg_formula, cfg_truth};

const SCRIPT: &str = "scripts/verify-receipts.py";
const RECORDED: &str = include_str!("cfg_recorded.json");
const _: () = assert!(RECORDED.len() <= 1 << 20);
const SURROGATE: &str = "a text that holds a lone surrogate has no form the library takes";
const LATER: &str = "the library's NFC tables are Unicode 18.0, where the script's are 13.0";

type Pair = (String, Option<String>);

fn recorded() -> Value {
    json::parse_unique(RECORDED).unwrap()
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
    node_json(&formula.0)
}

fn node_json(node: &Node) -> Value {
    let list = |parts: &[Node]| Value::Array(parts.iter().map(node_json).collect());
    let word = |word: &str| Value::String(word.into());
    Value::Array(match node {
        Node::All(parts) => vec![word("all"), list(parts)],
        Node::Any(parts) => vec![word("any"), list(parts)],
        Node::Not(part) => vec![word("not"), node_json(part)],
        Node::Is { word: name, value } => vec![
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
    let members = object(row);
    assert!(
        members.get("formula").is_some() != members.get("class").is_some(),
        "{row:?}"
    );
    assert_eq!(
        members.get("class").is_some(),
        members.get("sentence").is_some(),
        "{row:?}"
    );
    let difference = members.get("difference").map(string);
    let Value::String(text) = field(row, "predicate") else {
        panic!("expected a predicate: {row:?}")
    };
    if difference == Some(SURROGATE) {
        assert!(text.to_str().is_none(), "{row:?}");
        return;
    }
    let predicate = string(field(row, "predicate"));
    match difference {
        None => {}
        Some(LATER) => assert_ne!(name_of(predicate), string(field(row, "nfc")), "{row:?}"),
        Some(other) => panic!("unknown difference {other:?}"),
    }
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
    let recorded = pairs(field(row, "asked"));
    for pair in holds.iter().chain(&refuses) {
        assert!(recorded.contains(pair), "{predicate:?} {pair:?}");
    }
    assert!(
        holds.iter().all(|pair| !refuses.contains(pair)),
        "{predicate:?}"
    );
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
    assert_eq!(asked, recorded, "{predicate:?}");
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
    let mut differences: Vec<_> = rows(&doc, "formulas")
        .filter_map(|row| object(row).get("difference").map(string))
        .collect();
    differences.sort_unstable();
    assert_eq!(differences, [SURROGATE, SURROGATE, SURROGATE, LATER]);
    assert_eq!(name_of("\u{105d2}\u{307}"), "\u{105c9}");
    assert_eq!(
        cfg_formula("cafe\u{301}"),
        Ok(Formula(Node::Is {
            word: "caf\u{e9}".to_owned(),
            value: None
        }))
    );
}

const PINNED: [(&str, Pinned, &[&str]); 3] = [
    (
        "functions",
        Pinned::Function,
        &[
            "cfg_formula",
            "cfg_truth",
            "cfg_value",
            "name_of",
            "word_of",
        ],
    ),
    (
        "assignments",
        Pinned::Assignment,
        &[
            "CFG_DEPTH",
            "CFG_ESCAPE",
            "CFG_KEYWORDS",
            "CFG_TOKEN",
            "NAME_CHARACTER",
            "NEVER_RAW",
        ],
    ),
    ("classes", Pinned::Class, &["Unparsed"]),
];

fn pins<'a>(pinned: &'a Value, member: &str) -> Vec<(&'a str, &'a str)> {
    let held = field(pinned, member);
    let names = array(field(held, "names"));
    let digests = array(field(held, "digests"));
    assert_eq!(names.len(), digests.len(), "{member}");
    names
        .iter()
        .map(string)
        .zip(digests.iter().map(string))
        .collect()
}

fn changed_in(doc: &Value, source: &str) -> Vec<String> {
    let pinned = field(field(field(doc, "recording"), "texts"), SCRIPT);
    let mut changed = Vec::new();
    for (member, kind, names) in PINNED {
        let held = pins(pinned, member);
        for &name in names {
            let (_, recorded) = held.iter().find(|(pin, _)| *pin == name).unwrap();
            let item = pinned_text(source, kind, name);
            let decorated = source[..source.find(item).unwrap()]
                .lines()
                .rev()
                .find(|line| !(line.trim().is_empty() || line.starts_with(['#', ' ', '\t'])))
                .is_some_and(|line| line.starts_with('@'));
            let digest = crate::python::hexdigest(item.as_bytes());
            if digest != *recorded || decorated {
                changed.push(name.to_owned());
            }
        }
    }
    changed
}

fn read_script(opened: io::Result<File>) -> Option<String> {
    let mut file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(error) => panic!("{SCRIPT}: {error}"),
    };
    assert!(file.metadata().unwrap().is_file(), "{SCRIPT}");
    let mut source = String::new();
    file.read_to_string(&mut source).unwrap();
    Some(source)
}

fn planted(source: &str, kind: Pinned, name: &str) -> String {
    let item = pinned_text(source, kind, name);
    let last = item.trim_end().len();
    let changed = format!("{} {}", &item[..last], &item[last..]);
    source.replacen(item, &changed, 1)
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
    let mut held: Vec<&str> = Vec::new();
    for (member, _, names) in PINNED {
        let mut recorded: Vec<_> = pins(pinned, member)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        recorded.sort_unstable();
        assert_eq!(recorded, names, "{member}");
        held.extend(names);
    }
    held.sort_unstable();
    walked.sort_unstable();
    assert_eq!(held, walked);

    assert_eq!(read_script(Err(ErrorKind::NotFound.into())), None);
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(checkout().join(SCRIPT));
    let Some(source) = read_script(opened) else {
        return;
    };
    assert_eq!(changed_in(&doc, &source), Vec::<String>::new());
    for (_, kind, names) in PINNED {
        for &name in names {
            let changed = planted(&source, kind, name);
            assert_eq!(changed_in(&doc, &changed), [name]);
        }
    }
    let decorated = source.replacen("class Unparsed(", "@final\n# kept\nclass Unparsed(", 1);
    assert_eq!(changed_in(&doc, &decorated), ["Unparsed"]);
    for gap in ["# kept\n", "\n"] {
        let decorated =
            source.replacen("def cfg_value(", &format!("@cache\n{gap}def cfg_value("), 1);
        assert_eq!(changed_in(&doc, &decorated), ["cfg_value"], "{gap:?}");
    }
    let other = format!("{source}\ndef unpinned_probe():\n    return 0\n");
    assert_eq!(changed_in(&doc, &other), Vec::<String>::new());
}
