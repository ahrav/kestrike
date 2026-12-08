use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{Class, Owed, Plain, Refusal, STATE, Version, commits, flip_reason, left_out, plain};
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
        let wrap = |depth, value| (0..depth).fold(value, |inner, _| Value::Array(vec![inner]));
        let scalar = |depth| wrap(depth, Value::Integer(Integer::from(7u64)));
        let object = || Value::Object(Object::new());
        let member = || {
            let mut object = Object::new();
            object.insert("member", Value::Array(Vec::new()));
            Value::Object(object)
        };
        for (containers, value) in [
            (MAX_DEPTH, nested(MAX_DEPTH - 1)),
            (MAX_DEPTH, scalar(MAX_DEPTH)),
            (MAX_DEPTH, wrap(MAX_DEPTH - 1, object())),
            (MAX_DEPTH, wrap(MAX_DEPTH - 2, member())),
            (MAX_DEPTH + 1, nested(MAX_DEPTH)),
            (MAX_DEPTH + 1, scalar(MAX_DEPTH + 1)),
            (MAX_DEPTH + 1, wrap(MAX_DEPTH, object())),
            (MAX_DEPTH + 1, wrap(MAX_DEPTH - 1, member())),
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

fn event_mut(state: &mut Value) -> &mut Object {
    let state = members_mut(state).get_mut(STATE).unwrap();
    members_mut(members_mut(state).get_mut("ev").unwrap())
}

#[test]
fn retirement_scan_counts_the_write_at_retire_or_a_changed_record_after_an_unknown_reply() {
    let write = "two processes meet the retirement test and the earlier in the map is named";
    let lost = "a lost retirement reply over a record whose sequence is in another order";
    for (source, step, member, replacement) in [(write, 3, "pc", "named"), (lost, 3, "act", "read")]
    {
        let recorded = row(source);
        let mut states = items(at(recorded, "states"))[..=step].to_vec();
        assert!(agrees(recorded, &left_out(&states)), "{source}");
        event_mut(&mut states[step]).insert(member, Value::String(replacement.into()));
        assert_eq!(left_out(&states), Ok(None), "{source}: {member}");
    }
}

#[test]
fn a_flip_scan_stops_at_its_candidate_s_reread_and_continues_past_other_events() {
    let source = row("a settling write ahead of a flip's lost spare reply");
    let states = items(at(source, "states"));
    assert!(agrees(source, &left_out(states)));
    let reason = "state 4: the settling write of process 1 precedes a shard write of process 2";
    for (process, act, pc, found) in [
        (2u64, "read", "reread", None),
        (0, "read", "reread", Some(reason)),
        (2, "read", "shard", Some(reason)),
        (2, "write", "reread", Some(reason)),
    ] {
        let mut history = states.to_vec();
        history.insert(5, states[5].clone());
        let event = event_mut(&mut history[5]);
        event.insert("proc", Value::Integer(Integer::from(process)));
        event.insert("act", Value::String(act.into()));
        event.insert("pc", Value::String(pc.into()));
        assert_eq!(
            left_out(&history),
            Ok(found.map(Text::from)),
            "{process} {act} {pc}"
        );
    }
    let mut history = states.to_vec();
    event_mut(&mut history[5]).insert("act", Value::String("read".into()));
    assert_eq!(left_out(&history), Ok(None));
}

fn process_mut(state: &mut Value, process: usize) -> &mut Object {
    let state = members_mut(state).get_mut(STATE).unwrap();
    let procs = members_mut(state).get_mut("procs").unwrap();
    let Value::Array(entries) = members_mut(procs).get_mut("#map").unwrap() else {
        panic!("the processes are a map");
    };
    let Value::Array(pair) = &mut entries[process] else {
        panic!("a process entry is a pair");
    };
    assert_eq!(utf8(at(members(&pair[0]), "#bigint")), process.to_string());
    members_mut(&mut pair[1])
}

#[test]
fn the_naming_scan_continues_only_while_the_candidate_flips() {
    let source = row("a displacing flip that leaves its flip ahead of its naming write");
    let mut states = items(at(source, "states")).to_vec();
    assert_eq!(left_out(&states), Ok(None));
    process_mut(&mut states[3], 2).insert("op", Value::String("flip".into()));
    assert_eq!(
        left_out(&states),
        Ok(Some(Text::from(
            "state 2: the attach of volume 1 precedes the naming write of process 2"
        )))
    );
    process_mut(&mut states[3], 2).insert("op", Value::String("abandon".into()));
    assert_eq!(left_out(&states), Ok(None));
}

#[test]
fn an_attach_ignores_its_own_process_s_retirement() {
    let source = row("one process meets both attach tests");
    let mut states = items(at(source, "states")).to_vec();
    assert!(agrees(source, &left_out(&states)));
    event_mut(&mut states[2]).insert("proc", Value::Integer(Integer::from(2u64)));
    assert_eq!(
        left_out(&states),
        Ok(Some(Text::from(
            "state 3: a shard write precedes the settling write of process 2"
        )))
    );
}

#[test]
fn a_settling_write_ignores_its_own_process_s_later_shard_write() {
    let source = row("a settling write ahead of a flip's lost spare reply");
    let mut states = items(at(source, "states")).to_vec();
    assert!(agrees(source, &left_out(&states)));
    process_mut(&mut states[3], 2).insert("op", Value::String("idle".into()));
    let own = process_mut(&mut states[3], 1);
    own.insert("op", Value::String("flip".into()));
    own.insert("pc", Value::String("spare".into()));
    event_mut(&mut states[5]).insert("proc", Value::Integer(Integer::from(1u64)));
    assert_eq!(left_out(&states), Ok(None));
}

#[test]
fn the_lookahead_scans_return_their_first_fault() {
    let number = |n: u64| Plain::Atom(Value::Integer(Integer::from(n)));
    let states = |source| {
        items(at(row(source), "states"))
            .iter()
            .map(plain)
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let q = number(2);
    for (source, owed, words) in [
        (
            "a lost retirement reply whose post-state lacks the volume records",
            Owed::Retirement,
            "no key 'vrecs'",
        ),
        (
            "a retiring abandon whose process lacks its operation ahead of its write",
            Owed::Retirement,
            "no key 'op'",
        ),
        (
            "a state without an event ahead of a retirement write",
            Owed::Retirement,
            "no key 'ev'",
        ),
        (
            "a lost naming reply whose post-state lacks the volume records",
            Owed::Naming,
            "no key 'vrecs'",
        ),
    ] {
        let error = commits(&states(source), 2, &q, owed).unwrap_err();
        assert_eq!(
            (error.class(), error.to_string().as_str()),
            (Class::KeyError, words),
            "{source}"
        );
    }
    let source = "a flip scan over a state without processes";
    let error = flip_reason(&states(source), 4, &number(1), &number(1)).unwrap_err();
    assert_eq!(
        (error.class(), error.to_string().as_str()),
        (Class::KeyError, "no key 'procs'")
    );
}

#[test]
fn overflowed_version_sums_compare_by_value_with_either_operand_holding_the_larger_count() {
    let number =
        |digits: &str| Plain::Atom(Value::Integer(Integer::from_digits(false, digits).unwrap()));
    let high = number(&"9".repeat(4300));
    let low = number(&format!("{}8", "9".repeat(4299)));
    let named = high.plus(1).unwrap();
    let same = low.plus(2).unwrap();
    assert!(matches!(
        (&named, &same),
        (Version::Past(..), Version::Past(..))
    ));
    assert!(named.equal(&same));
    assert!(same.equal(&named));
    for later in [high.plus(2).unwrap(), low.plus(3).unwrap()] {
        assert!(matches!(later, Version::Past(..)));
        assert!(!named.equal(&later));
        assert!(!later.equal(&named));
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
        for (arrays, expected) in [(996, Ok(())), (997, Err(Class::RecursionError))] {
            let mut object = Object::new();
            object.insert(
                "#map",
                Value::Array(vec![Value::Array(vec![
                    Value::Array(Vec::new()),
                    Value::Null,
                ])]),
            );
            let value =
                (0..arrays).fold(Value::Object(object), |inner, _| Value::Array(vec![inner]));
            let got = plain(&value).map(|_| ()).map_err(|refusal| refusal.class());
            assert_eq!(got, expected, "#map key behind {arrays} arrays");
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
