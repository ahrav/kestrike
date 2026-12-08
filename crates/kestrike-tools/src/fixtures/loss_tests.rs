use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Class, Refusal, STATE, left_out, plain};
use crate::heap;
use crate::json::{self, Integer, MAX_DEPTH, Object, Value};
use crate::paths::tests::on_main_thread_stack;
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

const CLASSES: [Class; 6] = [
    Class::KeyError,
    Class::TypeError,
    Class::ValueError,
    Class::IndexError,
    Class::AttributeError,
    Class::RecursionError,
];

fn class(name: &str) -> Class {
    CLASSES
        .into_iter()
        .find(|class| class.name() == name)
        .unwrap_or_else(|| panic!("one of the six classes the writer catches, not {name}"))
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
    assert_eq!(group("plain").count(), 73);
    let stated = [
        r##"{"#bigint": "\u0663"}"##,
        r##"{"#bigint": Infinity}"##,
        r##"{"#bigint": -Infinity}"##,
    ];
    let stated: Vec<_> = stated
        .iter()
        .map(|value| (value.to_string(), Err(Class::ValueError)))
        .collect();
    assert_eq!(differs, stated);
}

#[test]
fn each_recorded_history_beside_the_case_gets_its_recorded_sentence() {
    let (mut forms, mut differs) = ([0; 6], Vec::new());
    for row in group("rows").filter(|row| row.get("result").is_some()) {
        let got = left_out(items(at(row, "states")));
        if !agrees(row, &got) {
            differs.push((utf8(at(row, "name")), got.clone()));
        }
        if let Value::String(sentence) = at(row, "result") {
            forms[sentence_form(sentence).expect("one of the six sentences")] += 1;
        }
    }
    assert!(forms.iter().all(|&count| count > 0), "{forms:?}");
    let unassigned =
        "state 2: the attach of volume 3 precedes the retirement write of process (1, '\u{378}')";
    let stated = vec![(
        "a process keyed by a tuple of an unassigned code point is named so",
        Ok(Some(Text::from(unassigned))),
    )];
    assert_eq!(differs, stated);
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
        Class::KeyError,
        Class::TypeError,
        Class::ValueError,
        Class::IndexError,
        Class::AttributeError,
    ] {
        assert!(classes.contains(&class), "{class:?}");
    }
}

#[test]
fn a_value_nested_past_the_reader_s_depth_refuses_as_a_recursion() {
    on_main_thread_stack(|| {
        for row in group("deep") {
            assert_eq!(at(row, "depth"), &Value::Integer(Integer::from(5000u64)));
            assert_eq!(class(utf8(at(row, "raises"))), Class::RecursionError);
            let got = match row.get("states") {
                None => plain(&nested(5000)).map(|_| None),
                Some(states) => {
                    let mut states = items(states).to_vec();
                    let Some(Value::Object(state)) = members_mut(&mut states[1]).get_mut(STATE)
                    else {
                        panic!("a recorded loss state");
                    };
                    state.insert("deep", nested(5000));
                    left_out(&states)
                }
            };
            assert_eq!(
                got.map_err(|refusal| refusal.class()),
                Err(Class::RecursionError)
            );
        }
    });
}

#[test]
fn a_thousand_nested_containers_read_and_one_more_refuses() {
    let reads = std::thread::Builder::new().stack_size(2 << 20).spawn(|| {
        let scalar = |depth: usize| {
            (0..depth).fold(Value::Integer(Integer::from(7u64)), |inner, _| {
                Value::Array(vec![inner])
            })
        };
        for (containers, value) in [
            (MAX_DEPTH, nested(MAX_DEPTH - 1)),
            (MAX_DEPTH, scalar(MAX_DEPTH)),
            (MAX_DEPTH + 1, nested(MAX_DEPTH)),
            (MAX_DEPTH + 1, scalar(MAX_DEPTH + 1)),
        ] {
            let got = plain(&value).map(|_| ()).map_err(|refusal| refusal.class());
            let expected = if containers > MAX_DEPTH {
                Err(Class::RecursionError)
            } else {
                Ok(())
            };
            assert_eq!(got, expected, "{containers} containers");
        }
    });
    reads
        .expect("a thread starts")
        .join()
        .expect("the reads end");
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
            Class::KeyError,
            "no key 'lossCase::loss::st'",
        ),
        (
            "an acting process that is a map",
            Class::TypeError,
            "a dict is unhashable",
        ),
        (
            "a malformed later state comes ahead of a reason",
            Class::ValueError,
            "invalid literal for int() with base 10: 'x'",
        ),
        (
            "a process index past the processes",
            Class::IndexError,
            "the index 7 is outside a tuple of 3",
        ),
        (
            "processes as a sequence give no items",
            Class::AttributeError,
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
    on_main_thread_stack(|| {
        let refusal = plain(&nested(5000)).expect_err("a refusal");
        assert_eq!(
            refusal.to_string(),
            "a value nested deeper than 1000 levels"
        );
    });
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
    assert_eq!(counts, [33, 124, 2, 73, 118]);
}

#[test]
fn a_map_of_a_long_text_refuses_at_its_first_pair_and_copies_none_of_it() {
    let long = Text::from("a".repeat(1 << 20));
    let keyed = |keys: &[&Text]| {
        let mut object = Object::new();
        for (at, key) in keys.iter().enumerate() {
            object.insert((*key).clone(), Value::Integer(Integer::from(at)));
        }
        Value::Object(object)
    };
    let (two, three) = (Text::from("b"), Text::from("c"));
    for payload in [
        Value::Array(vec![Value::String(long.clone())]),
        Value::String(long.clone()),
        Value::Array(vec![keyed(&[&long, &two, &three])]),
        keyed(&[&long]),
    ] {
        let mut object = Object::new();
        object.insert("#map", payload);
        let value = Value::Object(object);
        let (got, asked) =
            heap::asked(|| plain(&value).map(|_| ()).map_err(|refusal| refusal.class()));
        assert_eq!(got, Err(Class::ValueError));
        assert!(asked < 1 << 12, "{asked} bytes asked");
    }
}

#[test]
fn a_tagged_payload_counts_as_a_level_of_nesting() {
    let reads = std::thread::Builder::new().stack_size(2 << 20).spawn(|| {
        let tagged = |tag: &str, inner: Value| {
            let mut object = Object::new();
            let payload = match tag {
                "#map" => vec![Value::Array(vec![
                    Value::Integer(Integer::from(0u64)),
                    inner,
                ])],
                _ => vec![inner],
            };
            object.insert(tag, Value::Array(payload));
            Value::Object(object)
        };
        let wrapped = |tag: &str, count: usize, arrays: usize| {
            let inner = (0..count).fold(Value::Integer(Integer::from(7u64)), |inner, _| {
                tagged(tag, inner)
            });
            (0..arrays).fold(inner, |inner, _| Value::Array(vec![inner]))
        };
        for (tag, count, arrays, containers) in [
            ("#set", 500, 0, 1000),
            ("#set", 500, 1, 1001),
            ("#map", 333, 1, 1000),
            ("#map", 333, 2, 1001),
        ] {
            let got = plain(&wrapped(tag, count, arrays))
                .map(|_| ())
                .map_err(|refusal| refusal.class());
            let expected = if containers > MAX_DEPTH {
                Err(Class::RecursionError)
            } else {
                Ok(())
            };
            assert_eq!(got, expected, "{tag}: {containers} containers");
        }
        for (arrays, expected) in [
            (998, Err(Class::TypeError)),
            (999, Err(Class::RecursionError)),
        ] {
            let mut object = Object::new();
            object.insert("#bigint", Value::Array(Vec::new()));
            let value =
                (0..arrays).fold(Value::Object(object), |inner, _| Value::Array(vec![inner]));
            let got = plain(&value).map(|_| ()).map_err(|refusal| refusal.class());
            assert_eq!(got, expected, "#bigint behind {arrays} arrays");
        }
    });
    reads
        .expect("a thread starts")
        .join()
        .expect("the reads end");
}
