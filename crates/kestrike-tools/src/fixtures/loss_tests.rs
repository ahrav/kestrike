use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Class, Refusal, STATE, left_out, plain};
use crate::json::{self, Object, Value};
use crate::red_green::tree::blob_id;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("loss_recorded.json")).expect("the recorded document is JSON")
});

const TRACES: &str = "crates/kestrike/src/failover/loss_replay_fixtures";

const SENTENCES: [(&str, &str); 6] = [
    (
        "the attach of volume ",
        " precedes the retirement write of process ",
    ),
    (
        "the attach of volume ",
        " precedes the naming write of process ",
    ),
    ("a provision read of volume ", ", whose attach is written"),
    ("a shard write precedes the settling write of process ", ""),
    (
        "the settling write of process ",
        " clears the spare it retired",
    ),
    (
        "the settling write of process ",
        " precedes a shard write of process ",
    ),
];

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("a recorded object, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("a recorded array, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("a recorded member {key}"))
}

fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a recorded text, not {other:?}"),
    }
}

fn group(name: &str) -> impl Iterator<Item = &'static Object> {
    items(at(members(&RECORDED), name)).iter().map(members)
}

fn class(name: &str) -> Class {
    match name {
        "KeyError" => Class::Key,
        "TypeError" => Class::Type,
        "ValueError" => Class::Value,
        "IndexError" => Class::Index,
        "AttributeError" => Class::Attribute,
        "RecursionError" => Class::Recursion,
        other => panic!("one of the six classes the writer catches, not {other}"),
    }
}

fn row(name: &str) -> &'static Object {
    group("rows")
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("a recorded row {name}"))
}

fn sentence_form(sentence: &Text) -> Option<usize> {
    let sentence = sentence.to_str()?;
    let (_, words) = sentence.split_once(": ")?;
    SENTENCES.iter().position(|(opening, middle)| {
        words.starts_with(opening) && words[opening.len()..].contains(middle)
    })
}

fn agrees(row: &Object, got: &Result<Option<Text>, Refusal>) -> bool {
    match (row.get("result"), row.get("raises"), got) {
        (Some(Value::Null), None, Ok(None)) => true,
        (Some(Value::String(sentence)), None, Ok(Some(reason))) => sentence == reason,
        (None, Some(raised), Err(refusal)) => refusal.class() == class(utf8(raised)),
        _ => false,
    }
}

fn nested(depth: usize) -> Value {
    (0..depth).fold(Value::Array(Vec::new()), |inner, _| {
        Value::Array(vec![inner])
    })
}

#[test]
fn each_left_out_interleaving_is_named_and_its_neighbour_is_kept() {
    let (mut named, mut kept, mut forms) = (0, 0, [0; 6]);
    for (index, call) in group("calls").enumerate() {
        let got = left_out(items(at(call, "states")));
        assert!(agrees(call, &got), "call {index}: {got:?}");
        match at(call, "result") {
            Value::String(sentence) => {
                named += 1;
                forms[sentence_form(sentence).expect("one of the six sentences")] += 1;
            }
            _ => kept += 1,
        }
    }
    assert_eq!((named, kept), (15, 18));
    assert_eq!(forms, [6, 3, 1, 2, 1, 2]);
}

#[test]
fn each_committed_trace_holds_no_left_out_interleaving() {
    let mut names: Vec<String> = fs::read_dir(top().join(TRACES))
        .expect("the committed traces list")
        .map(|entry| entry.expect("the committed traces list").file_name())
        .map(|name| name.into_string().expect("a trace's name is UTF-8"))
        .filter(|name| name.ends_with(".itf.json"))
        .collect();
    names.sort();
    let recorded: Vec<&str> = group("traces")
        .map(|trace| utf8(at(trace, "name")))
        .collect();
    assert_eq!(names, recorded);
    assert_eq!(names.len(), 118);
    for (name, trace) in names.iter().zip(group("traces")) {
        let text = fs::read_to_string(top().join(TRACES).join(name)).expect("a trace reads");
        let document = json::parse(&text).expect("a trace is JSON");
        let got = left_out(items(at(members(&document), "states")));
        assert_eq!(got, Ok(None), "{name}");
        assert!(agrees(trace, &got), "{name}");
    }
}

#[test]
fn each_recorded_value_reads_as_the_script_reads_it() {
    let mut differs = Vec::new();
    for row in group("plain") {
        let value = at(row, "value");
        match (row.get("repr"), row.get("raises"), plain(value)) {
            (Some(repr), None, Ok(read)) if read.repr() == utf8(repr) => {}
            (None, Some(raised), Err(refusal)) if refusal.class() == class(utf8(raised)) => {}
            (_, _, got) => differs.push((
                json::line(value),
                got.map(|read| read.repr())
                    .map_err(|refusal| refusal.class()),
            )),
        }
    }
    assert_eq!(group("plain").count(), 72);
    let stated = [
        r##"{"#bigint": "\u0663"}"##,
        r##"{"#bigint": Infinity}"##,
        r##"{"#bigint": -Infinity}"##,
    ];
    let stated: Vec<_> = stated
        .iter()
        .map(|value| (value.to_string(), Err(Class::Value)))
        .collect();
    assert_eq!(differs, stated);
}

#[test]
fn each_recorded_history_beside_the_case_gets_its_recorded_sentence() {
    let mut forms = [0; 6];
    for row in group("rows").filter(|row| row.get("result").is_some()) {
        let got = left_out(items(at(row, "states")));
        assert!(agrees(row, &got), "{}: {got:?}", utf8(at(row, "name")));
        if let Value::String(sentence) = at(row, "result") {
            forms[sentence_form(sentence).expect("one of the six sentences")] += 1;
        }
    }
    assert!(forms.iter().all(|&count| count > 0), "{forms:?}");
}

#[test]
fn each_recorded_refusal_holds_its_class_in_the_script_s_order() {
    let mut classes = Vec::new();
    for row in group("rows").filter(|row| row.get("result").is_none()) {
        let got = left_out(items(at(row, "states")));
        assert!(agrees(row, &got), "{}: {got:?}", utf8(at(row, "name")));
        classes.push(class(utf8(at(row, "raises"))));
    }
    for class in [
        Class::Key,
        Class::Type,
        Class::Value,
        Class::Index,
        Class::Attribute,
    ] {
        assert!(classes.contains(&class), "{class:?}");
    }
}

#[test]
fn a_value_nested_past_the_reader_s_depth_refuses_as_a_recursion() {
    for row in group("deep") {
        let depth = match at(row, "depth") {
            Value::Integer(depth) => depth.to_string().parse().expect("a depth"),
            other => panic!("a recorded depth, not {other:?}"),
        };
        assert_eq!(class(utf8(at(row, "raises"))), Class::Recursion);
        let got = match row.get("states") {
            None => plain(&nested(depth)).map(|_| None),
            Some(states) => {
                let mut states = items(states).to_vec();
                let Some(Value::Object(state)) = members_mut(&mut states[1]).get_mut(STATE) else {
                    panic!("a recorded loss state");
                };
                state.insert("deep", nested(depth));
                left_out(&states)
            }
        };
        assert_eq!(
            got.map_err(|refusal| refusal.class()),
            Err(Class::Recursion)
        );
    }
}

fn members_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("a recorded object, not {other:?}"),
    }
}

#[test]
fn each_class_of_refusal_carries_the_module_s_words() {
    let named = [
        (
            "a state without the loss member",
            Class::Key,
            "no key 'lossCase::loss::st'",
        ),
        (
            "an acting process that is a map",
            Class::Type,
            "a dict is unhashable",
        ),
        (
            "a malformed later state comes ahead of a reason",
            Class::Value,
            "invalid literal for int() with base 10: 'x'",
        ),
        (
            "a process index past the processes",
            Class::Index,
            "the index 7 is outside a tuple of 3",
        ),
        (
            "processes as a sequence give no items",
            Class::Attribute,
            "a tuple holds no items",
        ),
    ];
    for (name, class_of, words) in named {
        let row = row(name);
        assert_eq!(class(utf8(at(row, "raises"))), class_of, "{name}");
        let refusal = left_out(items(at(row, "states"))).expect_err(name);
        assert_eq!(
            (refusal.class(), refusal.to_string()),
            (class_of, words.to_owned()),
            "{name}"
        );
    }
    let refusal = plain(&nested(5000)).expect_err("a refusal");
    assert_eq!(
        refusal.to_string(),
        "a value nested deeper than 1000 levels"
    );
}

#[test]
fn the_recorded_document_names_the_blob_of_the_tree_s_loss_writer() {
    let head = members(at(members(&RECORDED), "recorded"));
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "C.UTF-8");
    assert!(utf8(at(head, "command")).contains("python3 -I -B"));
    let script = fs::read(top().join("quint/loss_fixtures.py")).expect("the loss writer reads");
    let blobs = members(at(head, "blobs"));
    assert_eq!(
        blob_id::<Sha1>(&script),
        utf8(at(blobs, "quint/loss_fixtures.py"))
    );
    let counts: Vec<usize> = ["calls", "rows", "deep", "plain", "traces"]
        .iter()
        .map(|name| group(name).count())
        .collect();
    assert_eq!(counts, [33, 85, 2, 72, 118]);
}
