//! Replays definitions in module order. A body digest covers its UTF-8 bytes; its span counts code points.

use std::collections::BTreeMap;
use std::fs;
use std::sync::LazyLock;

use super::{definitions, identifiers, names, reached, safety, unquoted};
use crate::json::{self, Value};
use crate::red_green::tree::blob_id;
use crate::text;
use crate::tla_check::Error;
use crate::tla_check::recorded_support::{
    Raised, Row, member, object_of, replay, rows, text_of, top, unescaped, value, values,
};

const DOCUMENT: &str = include_str!("definitions_recorded.json");
const NAME: &str = "definitions_recorded.json";
static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| rows(NAME, DOCUMENT));
static MODULES: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    LazyLock::force(&ROWS);
    let document = json::parse_unique(DOCUMENT).unwrap();
    let head = object_of(member(object_of(&document), "recorded"));
    object_of(member(head, "inputs"))
        .iter()
        .map(|(path, id)| {
            let path = path.to_str().unwrap();
            let bytes = fs::read(top().join(path)).unwrap();
            assert_eq!(blob_id::<sha1::Sha1>(&bytes), text_of(id), "{NAME}: {path}");
            let name = path.strip_prefix("tla/").unwrap().to_owned();
            (name, text::newlines(String::from_utf8(bytes).unwrap()))
        })
        .collect()
});

fn expected(row: &Row) -> Result<Value, Raised> {
    row.result.clone().map_err(|mut error| {
        if let Some(sentence) = &mut error.sentence {
            *sentence = unescaped(sentence, &['\u{870}']);
        }
        error
    })
}

fn call(function: &str, args: &[Value]) -> Result<Value, Error> {
    let name = text_of(&args[1]);
    let file = MODULES.get(name);
    let input = file.map_or(name, String::as_str);
    match function {
        "unquoted" => Ok(value(&unquoted(input))),
        "identifiers" => Ok(values(&identifiers(input).collect::<Vec<_>>())),
        "names" => Ok(values(&names(input).collect::<Vec<_>>())),
        "reached" => Ok(values(
            &reached(&definitions(input)?.bodies(), text_of(&args[2]))
                .into_iter()
                .collect::<Vec<_>>(),
        )),
        "safety" => Ok(safety(input)?.map_or(Value::Null, |parts| values(&parts))),
        "definitions" => {
            let found = definitions(input)?;
            Ok(Value::Array(
                found
                    .ordered()
                    .iter()
                    .map(|def| {
                        assert!(
                            std::ptr::eq(found.get(&def.name).unwrap(), def),
                            "{}",
                            def.name
                        );
                        let digest = crate::python::hexdigest(def.body.as_bytes());
                        let mut fields = vec![
                            value(&def.name),
                            Value::Integer(def.start.into()),
                            Value::Integer(def.end.into()),
                            value(&digest),
                        ];
                        if file.is_none() || name == "DeviceMC.tla" {
                            fields.push(value(&def.body));
                        }
                        Value::Array(fields)
                    })
                    .collect(),
            ))
        }
        other => panic!("unknown recorded function {other}"),
    }
}

fn check_rows(rows: &[Row], function: &str) -> usize {
    replay(rows, function, expected, |args| call(function, args))
}

#[test]
fn each_function_matches_its_rows() {
    let mut total = 0;
    for (function, count) in [
        ("unquoted", 5),
        ("definitions", 156),
        ("identifiers", 9),
        ("names", 9),
        ("reached", 11),
        ("safety", 22),
    ] {
        assert_eq!(check_rows(&ROWS, function), count, "{function}");
        total += count;
    }
    assert_eq!(total, ROWS.len());
    for f in ["definitions", "safety"] {
        let recorded: Vec<_> = ROWS
            .iter()
            .filter(|r| r.function == f && text_of(&r.arguments[0]) == "tracked")
            .map(|r| text_of(&r.arguments[1]))
            .collect();
        assert_eq!(
            recorded,
            MODULES.keys().collect::<Vec<_>>(),
            "{f}: tracked modules"
        );
    }
}

fn group(label: &str, function: &str, count: usize) {
    let selected: Vec<_> = ROWS
        .iter()
        .filter(|r| text_of(&r.arguments[0]) == label)
        .cloned()
        .collect();
    assert_eq!(
        check_rows(&selected, function),
        count,
        "{function} of {label}"
    );
}

#[test]
fn a_string_holding_keywords_keeps_its_definition_whole() {
    group("strings", "definitions", 2);
}

#[test]
fn the_reader_takes_the_text_from_the_header_to_the_end_of_the_module() {
    group("limits", "definitions", 12);
    group("limits", "safety", 1);
}

#[test]
fn references_follow_every_identifier_through_definitions() {
    group("references", "reached", 1);
}

#[test]
fn a_subscript_names_its_definition() {
    group("subscripts", "reached", 7);
}

#[test]
fn local_definitions_stay_inside_their_definition() {
    group("locals", "definitions", 3);
}

#[test]
fn the_safety_reader_takes_both_layouts_and_bare_names_only() {
    group("layouts", "safety", 7);
}

#[test]
fn caller_bindings_override_module_bodies_for_reachability() {
    let parsed =
        definitions("---- MODULE M ----\nRoot == Alias\nAlias == Old\nOld == 1\n====").unwrap();
    assert!(parsed.get("Alias").is_some());
    assert!(parsed.get("alias").is_none());
    let mut bodies = parsed.bodies();
    bodies.insert("Alias", "New");
    bodies.insert("New", "1");
    assert_eq!(reached(&bodies, "Root"), ["Alias", "New", "Root"].into());
    assert_eq!(
        reached(&parsed.bodies(), "Root"),
        ["Alias", "Old", "Root"].into()
    );
}

#[test]
fn safety_matches_each_registered_model() {
    let registry = fs::read_to_string(top().join("verification/tlc/expected.json")).unwrap();
    let registry = json::parse_unique(&registry).unwrap();
    let models = object_of(member(object_of(&registry), "models"));
    assert!(models.iter().next().is_some());
    for (name, conjuncts) in models.iter() {
        let name = name.to_str().unwrap();
        let found = safety(&MODULES[name]).unwrap().unwrap();
        assert_eq!(values(&found), *conjuncts, "Safety of {name}");
    }
}
