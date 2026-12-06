use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use super::{
    CHECKED, CONFIG_KEYWORDS, Checked, PRUNING, Statement, checked, configuration, statements,
    unchecked, uncommented, words,
};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;
use crate::tla_check::recorded_support::{
    self, Raised, Row, member, named, object_of, replay, text_of, top, value, values,
};
use crate::tla_check::{Case, Error, cases};

const NAME: &str = "configuration_recorded.json";
const DOCUMENT: &str = include_str!("configuration_recorded.json");

fn recorded() -> Vec<Row> {
    recorded_support::rows(NAME, DOCUMENT)
}

fn listed(statements: Vec<Statement>) -> Value {
    Value::Array(
        statements
            .into_iter()
            .map(|(keyword, operands)| Value::Array(vec![value(&keyword), values(&operands)]))
            .collect(),
    )
}

fn lists(found: &Checked) -> Value {
    let mut lists = Object::new();
    lists.insert("invariants", values(&found.invariants));
    lists.insert("properties", values(&found.properties));
    Value::Object(lists)
}

fn text_argument(arguments: &[Value]) -> &str {
    match arguments {
        [text] => text_of(text),
        other => panic!(
            "a text's row holds one argument, not {}",
            json::line(&Value::Array(other.to_vec()))
        ),
    }
}

/// Python's `repr` writes U+0378, which Unicode 13.0 leaves unassigned, as the escape `\u0378`, and
/// [`Text::repr`] writes the code point itself, so a sentence that holds it differs in that escape alone.
fn as_written(row: &Row) -> Result<Value, Raised> {
    let holds = json::line(&Value::Array(row.arguments.clone())).contains("\\u0378");
    row.result.clone().map_err(|raised| Raised {
        sentence: raised.sentence.map(|sentence| {
            if holds {
                sentence.replace("\\u0378", "\u{378}")
            } else {
                sentence
            }
        }),
        ..raised
    })
}

#[test]
fn every_row_names_one_of_the_recorded_functions_and_constants() {
    let functions: BTreeSet<String> = recorded().into_iter().map(|row| row.function).collect();
    let expected = [
        "CHECKED",
        "CONFIG_KEYWORDS",
        "PRUNING",
        "checked",
        "configuration",
        "generated",
        "statements",
        "uncommented",
        "unchecked",
        "words",
    ];
    assert_eq!(functions, expected.into_iter().map(str::to_owned).collect());
}

#[test]
fn each_table_holds_its_recorded_value() {
    let mut checks = Object::new();
    for (keyword, list) in CHECKED {
        checks.insert(keyword, value(list));
    }
    let tables = [
        ("CONFIG_KEYWORDS", values(&CONFIG_KEYWORDS)),
        ("PRUNING", values(&PRUNING)),
        ("CHECKED", Value::Object(checks)),
    ];
    let rows = recorded();
    for (name, table) in tables {
        let count = replay(&rows, name, as_written, |arguments| {
            assert!(arguments.is_empty(), "{name} takes no arguments");
            Ok(table.clone())
        });
        assert_eq!(count, 1, "{name} has one row");
    }
}

/// Each row of `uncommented` holds its recorded text. Each output has the same code-point count as its
/// input, with every line feed at its input's offset, so a word of the output keeps its line and column.
#[test]
fn comments_are_blanked_in_place() {
    let rows = recorded();
    let count = replay(&rows, "uncommented", as_written, |arguments| {
        let text = text_argument(arguments);
        let blanked = uncommented(text);
        let feeds = |text: &str| -> Vec<Option<usize>> {
            text.chars()
                .enumerate()
                .map(|(at, c)| (c == '\n').then_some(at))
                .collect()
        };
        assert_eq!(feeds(&blanked), feeds(text), "{text:?} keeps its offsets");
        Ok(value(&blanked))
    });
    assert_eq!(count, 222);
}

/// Each row of `words` holds its recorded words or sentence. Two values that differ in their spacing
/// inside the quotes give different statements, since a string literal is one word with its quotes.
#[test]
fn configuration_words_keep_strings_whole() {
    let count = replay(&recorded(), "words", as_written, |arguments| {
        words(text_argument(arguments)).map(|found| values(&found))
    });
    assert_eq!(count, 236);
    let spaced = unchecked("CONSTANT L = \"a  b\"\n").expect("the configuration reads");
    let single = unchecked("CONSTANT L = \"a b\"\n").expect("the configuration reads");
    assert_ne!(spaced, single);
}

#[test]
fn statements_give_each_recorded_statement_or_sentence() {
    let count = replay(&recorded(), "statements", as_written, |arguments| {
        statements(text_argument(arguments)).map(listed)
    });
    assert_eq!(count, 219);
}

#[test]
fn checked_gives_each_recorded_list_or_sentence() {
    let count = replay(&recorded(), "checked", as_written, |arguments| {
        checked(text_argument(arguments)).map(|found| lists(&found))
    });
    assert_eq!(count, 19);
}

#[test]
fn unchecked_gives_each_recorded_statement_or_sentence() {
    let count = replay(&recorded(), "unchecked", as_written, |arguments| {
        unchecked(text_argument(arguments)).map(listed)
    });
    assert_eq!(count, 19);
}

/// The name that stands in a refusal's sentence where the case's source is a scratch directory.
const SOURCE: &str = "<source>";

/// `generated_from` runs [`configuration`] on the case that `named` builds from the first argument and,
/// when present, the second. A third argument is the base, written under the case's `base` into a scratch
/// directory that is then the source: a text as its UTF-8, a list as its bytes, or `null` for a source
/// that holds no base. With one or two arguments, `generated_from` uses the checkout's `tla/` directory as
/// the source.
fn generated_from(arguments: &[Value]) -> Result<Value, Error> {
    let (case, base) = match arguments {
        [_] | [_, _] => (named(arguments), None),
        [_, _, base] => (named(&arguments[..2]), Some(base)),
        other => panic!(
            "a configuration's row holds one to three arguments, not {}",
            json::line(&Value::Array(other.to_vec()))
        ),
    };
    let Some(base) = base else {
        return configuration(&case, &top().join("tla")).map(|text| value(&text));
    };
    let scratch = Scratch::new("tla-configuration");
    let bytes = match base {
        Value::Null => None,
        Value::String(text) => Some(text.as_bytes().to_vec()),
        Value::Array(items) => Some(items.iter().map(byte).collect()),
        other => panic!("the base {} is no text, list or null", json::line(other)),
    };
    if let Some(bytes) = bytes {
        let mut made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(scratch.0.join(&case.base))
            .expect("the made base is created");
        made.write_all(&bytes).expect("the made base is written");
    }
    let shown = scratch.0.display().to_string();
    configuration(&case, &scratch.0)
        .map(|text| value(&text))
        .map_err(|error| match error {
            Error::Refused(sentence) => {
                Error::Refused(Text::from(sentence.to_string().replace(&shown, SOURCE)))
            }
            other => other,
        })
}

fn byte(item: &Value) -> u8 {
    match item {
        Value::Integer(integer) => integer.to_string().parse().expect("a byte is below 256"),
        other => panic!("{} is no byte", json::line(other)),
    }
}

fn plain(name: &str) -> bool {
    crate::classes::compiled(r"\A[A-Za-z_][A-Za-z0-9_]*\z").is_match(name)
}

/// `as_generated` checks setting names in order, then the nonempty invariant. The first name outside
/// `[A-Za-z_][A-Za-z0-9_]*` produces a `Raised` with class `"error"` and `sentence: None`, unless the
/// recorded refusal comes from an earlier step: a failed read, the count of an earlier setting, or, ahead
/// of the invariant, symmetry with liveness. A `ValueError` recorded without a sentence takes the
/// library's sentence: when `case.base` contains NUL, `the path {repr} holds a NUL byte`, where `{repr}`
/// is the `repr` of the checkout's `tla/` path joined with `case.base`; otherwise the bytes of a third
/// argument of type `Value::Array` give the decoder's error for `{SOURCE}/{case.base}`.
fn as_generated(row: &Row) -> Result<Value, Raised> {
    let case = named(&row.arguments[..row.arguments.len().min(2)]);
    let turns: Vec<&str> = case
        .settings
        .iter()
        .map(|(name, _)| name.as_str())
        .chain(case.invariant.as_deref().filter(|held| !held.is_empty()))
        .collect();
    if let Some(first) = turns.iter().position(|name| !plain(name)) {
        let earlier = match &row.result {
            Ok(_) => false,
            Err(Raised { class, sentence }) => {
                class == "OSError"
                    || sentence.as_ref().is_none_or(|sentence| {
                        turns[..first.min(case.settings.len())].iter().any(|name| {
                            sentence.starts_with(&format!(
                                "{}: expected one setting for {name}, got ",
                                case.name
                            ))
                        })
                    })
                    || (first == case.settings.len() && case.symmetry && case.liveness)
            }
        };
        if !earlier {
            return Err(Raised {
                class: "error".to_owned(),
                sentence: None,
            });
        }
    }
    match &row.result {
        Err(Raised {
            class,
            sentence: None,
        }) if class == "ValueError" => {
            let sentence = if case.base.contains('\0') {
                let path: PathBuf = top().join("tla").join(&case.base).components().collect();
                format!(
                    "the path {} holds a NUL byte",
                    Text::from_os(path.as_os_str()).repr()
                )
            } else if let Some(Value::Array(items)) = row.arguments.get(2) {
                let bytes = items.iter().map(byte).collect();
                let error = String::from_utf8(bytes).expect_err("the made base is no UTF-8");
                format!(
                    "{SOURCE}/{} is not UTF-8: {}",
                    case.base,
                    error.utf8_error()
                )
            } else {
                panic!(
                    "no stated difference explains the row {}",
                    json::line(&Value::Array(row.arguments.clone()))
                );
            };
            Err(Raised {
                class: class.clone(),
                sentence: Some(sentence),
            })
        }
        _ => as_written(row),
    }
}

#[test]
fn configuration_gives_each_recorded_text_or_sentence() {
    let count = replay(&recorded(), "configuration", as_generated, generated_from);
    assert_eq!(count, 77);
}

#[test]
fn a_name_outside_the_class_and_a_failed_read_carry_their_sentence_and_path() {
    let put = named(&[value("put")]);
    let source = top().join("tla");
    let setting = Case {
        settings: vec![("a-b".to_owned(), "1".to_owned())],
        ..put.clone()
    };
    let invariant = Case {
        invariant: Some("A\\9".to_owned()),
        ..put.clone()
    };
    for (made, sentence) in [
        (
            setting,
            "put: the setting's name 'a-b' is no name of the class [A-Za-z_][A-Za-z0-9_]*",
        ),
        (
            invariant,
            "put: the invariant 'A\\\\9' is no name of the class [A-Za-z_][A-Za-z0-9_]*",
        ),
    ] {
        match configuration(&made, &source) {
            Err(Error::Pattern(found)) => assert_eq!(found.to_string(), sentence),
            other => panic!("the pattern kind, not {other:?}"),
        }
    }
    let scratch = Scratch::new("tla-configuration-absent");
    let absent = Case {
        base: "Absent.cfg".to_owned(),
        ..put
    };
    match configuration(&absent, &scratch.0) {
        Err(Error::Os { path, error }) => {
            assert_eq!(path, scratch.0.join("Absent.cfg"));
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("the read's failure, not {other:?}"),
    }
}

fn digest(text: &str) -> Result<Value, Error> {
    let mut digest = Object::new();
    digest.insert("sha256", value(&python::hexdigest(text.as_bytes())));
    digest.insert("checked", lists(&checked(text)?));
    Ok(Value::Object(digest))
}

#[test]
fn each_generated_configuration_has_its_recorded_digest_and_checked_lists() {
    let rows = recorded();
    let names: Vec<&str> = rows
        .iter()
        .filter(|row| row.function == "generated")
        .map(|row| text_argument(&row.arguments))
        .collect();
    let declared: Vec<String> = cases().into_iter().map(|case| case.name).collect();
    assert_eq!(names, declared);
    let count = replay(&rows, "generated", as_written, |arguments| {
        digest(&configuration(&named(arguments), &top().join("tla"))?)
    });
    assert_eq!(count, 161);
}

/// The test treats a missing registry `properties` field as an empty list.
#[test]
fn each_generated_configuration_checks_the_registry_s_lists() {
    let path = top().join("verification/tlc/expected.json");
    let read =
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let declaration =
        json::parse_unique(&read).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let entries = object_of(member(object_of(&declaration), "cases"));
    let declared = cases();
    assert_eq!(declared.len(), 161);
    for case in &declared {
        let entry = object_of(member(entries, &case.name));
        let names = |list: &Value| match list {
            Value::Array(items) => items.iter().map(|item| text_of(item).to_owned()).collect(),
            other => panic!("{}: {} is no list", case.name, json::line(other)),
        };
        let expected = Checked {
            invariants: names(member(entry, "invariants")),
            properties: entry.get("properties").map_or_else(Vec::new, names),
        };
        let found = configuration(case, &top().join("tla"))
            .and_then(|text| checked(&text))
            .unwrap_or_else(|error| panic!("{}: {error}", case.name));
        assert_eq!(found, expected, "{}: the checked lists differ", case.name);
    }
}
