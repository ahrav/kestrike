use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::LazyLock;

use super::{
    CHECKED, CONFIG_KEYWORDS, Checked, PRUNING, Statement, checked, configuration, joined,
    read_closing, statements, unchecked, uncommented, words,
};
use crate::fixtures;
use crate::json::{self, Object, Value};
use crate::paths::tests::{Scratch, private_dir};
use crate::text::Text;
use crate::tla_check::recorded_support::{
    self, Raised, Row, assert_refused, member, named, object_of, replay, text_of, top, unescaped,
    value, values, write_fixture,
};
use crate::tla_check::{Case, Error, cases};

const NAME: &str = "configuration_recorded.json";
const DOCUMENT: &str = include_str!("configuration_recorded.json");

static ROWS: LazyLock<Result<Vec<Row>, String>> =
    LazyLock::new(|| recorded_support::read(NAME, DOCUMENT, &top()));

fn recorded() -> &'static [Row] {
    ROWS.as_deref()
        .unwrap_or_else(|refusal| panic!("{refusal}"))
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

/// The code point that Unicode 13.0 leaves unassigned in the recorded sentences: Python's `repr` writes
/// it as the escape `\u0378`, and [`Text::repr`] writes the code point itself.
const UNASSIGNED: [char; 1] = ['\u{378}'];

fn turned(row: &Row, turn: impl Fn(&str) -> String) -> Result<Value, Raised> {
    row.result.clone().map_err(|raised| Raised {
        sentence: raised.sentence.map(|sentence| turn(&sentence)),
        ..raised
    })
}

/// A refusal of a text reader is fixed words around one `repr`, so `as_written` reads the whole recorded
/// sentence as `repr` writes escapes: `\\` is one escaped backslash, and only a `\u0378` that no such pair
/// consumes becomes U+0378.
fn as_written(row: &Row) -> Result<Value, Raised> {
    turned(row, |sentence| unescaped(sentence, &UNASSIGNED))
}

/// A refusal of [`configuration`] opens with the case's name, or with its name and its base where it
/// carries a refusal of [`statements`], and the refusal of its selectors ends with the case's
/// specification. `as_refused` keeps those three as they stand and reads the sentence between them as
/// [`as_written`] reads a whole one.
fn as_refused(case: &Case, row: &Row) -> Result<Value, Raised> {
    turned(row, |sentence| {
        let name = format!("{}: ", case.name);
        let from = format!("{name}the configuration from {}: ", case.base);
        let selects = format!("{name}the configuration selects ");
        let alone = format!(", not SPECIFICATION {} alone", case.spec);
        let (opening, closing) = if sentence.starts_with(&from) {
            (from.as_str(), "")
        } else if sentence.starts_with(&selects) && sentence.ends_with(&alone) {
            (selects.as_str(), alone.as_str())
        } else {
            (name.as_str(), "")
        };
        let between = sentence
            .strip_prefix(opening)
            .and_then(|rest| rest.strip_suffix(closing))
            .unwrap_or_else(|| panic!("the sentence {sentence:?} opens with no {name:?}"));
        format!("{opening}{}{closing}", unescaped(between, &UNASSIGNED))
    })
}

fn value_error(sentence: &str) -> Result<Value, Raised> {
    Err(Raised {
        class: "ValueError".to_owned(),
        sentence: Some(sentence.to_owned()),
    })
}

#[test]
fn as_written_turns_the_escape_of_the_code_point_and_keeps_an_escaped_backslash() {
    let row = Row {
        function: "statements".to_owned(),
        arguments: vec![value("\u{378}\\u0378\\\u{378}\\\\u0378")],
        result: value_error(
            r"configuration text '\u0378\\u0378\\\u0378\\\\u0378' precedes every keyword",
        ),
    };
    assert_eq!(
        as_written(&row),
        value_error(&format!(
            "configuration text '\u{378}{}{}\u{378}{}' precedes every keyword",
            r"\\u0378", r"\\", r"\\\\u0378"
        ))
    );
}

fn made_case(replaced: &[(&str, Value)], base: Option<Value>, sentence: &str) -> Row {
    let mut fields = Object::new();
    for &(field, ref held) in replaced {
        fields.insert(field, held.clone());
    }
    let mut arguments = vec![value("put"), Value::Object(fields)];
    arguments.extend(base);
    Row {
        function: "configuration".to_owned(),
        arguments,
        result: value_error(sentence),
    }
}

/// The made case's name and specification hold the six characters `\u0378` and its `extra` holds
/// U+0378: the recorded sentence writes the name and the closing specification as they stand and
/// escapes the code point inside the list's `repr`, where the specification stands as the two words
/// `\` and `u0378` with its backslash doubled.
#[test]
fn as_generated_keeps_the_name_the_base_and_the_specification_as_they_stand() {
    let literal = r"\u0378";
    let row = made_case(
        &[
            ("name", value(literal)),
            ("spec", value(literal)),
            ("extra", value("NEXT \u{378}\n")),
        ],
        None,
        &format!(
            "{literal}: the configuration selects ['SPECIFICATION \\\\ u0378', 'NEXT {literal}'], \
             not SPECIFICATION {literal} alone"
        ),
    );
    let written = value_error(&format!(
        "{literal}: the configuration selects ['SPECIFICATION \\\\ u0378', 'NEXT \u{378}'], \
         not SPECIFICATION {literal} alone"
    ));
    assert_eq!(as_generated(&row), written);
    assert_eq!(
        replay(&[row], "configuration", as_generated, generated_from),
        1
    );
}

/// One refusal of a made base, given once as text and once as the bytes of its UTF-8: the two rows hold
/// one recorded sentence and the library gives both the same one.
#[test]
fn a_made_base_given_as_text_and_as_bytes_gives_one_refusal() {
    let bare = [
        ("settings", Value::Object(Object::new())),
        ("invariant", Value::Null),
    ];
    let sentence = r"put: the configuration from Lifecycle.cfg: configuration text '\u0378' precedes every keyword";
    let text = "\u{378} SPECIFICATION Spec\n";
    let bytes = text
        .bytes()
        .map(|byte| Value::Integer(json::Integer::from(u64::from(byte))))
        .collect();
    let rows = [
        made_case(&bare, Some(value(text)), sentence),
        made_case(&bare, Some(Value::Array(bytes)), sentence),
    ];
    for row in &rows {
        assert_eq!(
            as_generated(row),
            value_error(
                "put: the configuration from Lifecycle.cfg: configuration text '\u{378}' precedes every \
                 keyword"
            )
        );
    }
    assert_eq!(
        replay(&rows, "configuration", as_generated, generated_from),
        2
    );
}

#[test]
fn every_row_names_one_of_the_recorded_functions_and_constants() {
    let functions: BTreeSet<&str> = recorded().iter().map(|row| row.function.as_str()).collect();
    let expected = [
        "CHECKED",
        "CONFIG_KEYWORDS",
        "PRUNING",
        "checked",
        "statements",
        "uncommented",
        "unchecked",
        "words",
    ];
    assert_eq!(functions, expected.into_iter().collect());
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
        let count = replay(rows, name, as_written, |arguments| {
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
    let count = replay(rows, "uncommented", as_written, |arguments| {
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
    assert_eq!(count, 220);
}

/// Each row of `words` holds its recorded words or sentence. Two values that differ in their spacing
/// inside the quotes give different statements, since a string literal is one word with its quotes.
#[test]
fn configuration_words_keep_strings_whole() {
    let count = replay(recorded(), "words", as_written, |arguments| {
        words(text_argument(arguments)).map(|found| values(&found))
    });
    assert_eq!(count, 235);
    let spaced = unchecked("CONSTANT L = \"a  b\"\n").expect("the configuration reads");
    let single = unchecked("CONSTANT L = \"a b\"\n").expect("the configuration reads");
    assert_ne!(spaced, single);
}

#[test]
fn statements_give_each_recorded_statement_or_sentence() {
    let count = replay(recorded(), "statements", as_written, |arguments| {
        statements(text_argument(arguments)).map(listed)
    });
    assert_eq!(count, 216);
}

#[test]
fn checked_gives_each_recorded_list_or_sentence() {
    let count = replay(recorded(), "checked", as_written, |arguments| {
        checked(text_argument(arguments)).map(|found| lists(&found))
    });
    assert_eq!(count, 216);
}

#[test]
fn unchecked_gives_each_recorded_statement_or_sentence() {
    let count = replay(recorded(), "unchecked", as_written, |arguments| {
        unchecked(text_argument(arguments)).map(listed)
    });
    assert_eq!(count, 216);
}

/// The name that stands in a refusal's sentence where the case's source is a scratch directory.
const SOURCE: &str = "<source>";

/// `generated_from` runs [`configuration`] on the case that `named` builds from the first argument and,
/// when present, the second. A third argument is the base, written under the case's `base` into a scratch
/// directory that is then the source: a text as its UTF-8, a list as its bytes, or `null` for a source
/// that holds no base. A written base must name one scratch leaf after path normalization skips `.`
/// components and collapses repeated separators. The reader receives the original spelling. With one
/// or two arguments, the source is the checkout's `tla/` directory.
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
        let leaf = crate::paths::pure(&case.base);
        assert!(
            crate::paths::single(leaf.as_ref()),
            "a made base names one scratch leaf: {:?}",
            case.base
        );
        write_fixture(&scratch.0.join(leaf), &bytes);
    }
    let shown = Text::from_os(scratch.0.as_os_str()).to_string();
    configuration(&case, &scratch.0)
        .map(|text| value(&text))
        .map_err(|error| match error {
            Error::Refused(sentence) => {
                Error::Refused(Text::from(sentence.to_string().replace(&shown, SOURCE)))
            }
            other => other,
        })
}

#[test]
fn a_made_base_keeps_its_read_spelling_and_writes_one_owned_leaf() {
    let row = made_case(
        &[("base", value(".//Malformed.cfg"))],
        Some(Value::Array(vec![Value::Integer(255_u64.into())])),
        "unused",
    );
    assert_refused(
        "malformed made base behind dot components",
        generated_from(&row.arguments),
        "<source>/Malformed.cfg is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0",
    );

    let scratch = Scratch::new("tlc-config-leaf");
    let outside = scratch.0.join("Outside.cfg");
    let row = made_case(
        &[("base", value(outside.to_str().unwrap()))],
        Some(value("SPECIFICATION Spec\n")),
        "unused",
    );
    let result = std::panic::catch_unwind(|| generated_from(&row.arguments))
        .expect_err("an absolute base refuses fixture setup");
    assert!(
        result
            .downcast_ref::<String>()
            .unwrap()
            .starts_with("a made base names one scratch leaf:")
    );
    assert_eq!(
        fs::symlink_metadata(outside).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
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
/// is the `repr` of `<top>/tla/<case.base>`; otherwise the bytes of a third argument of type
/// `Value::Array` give the decoder's error for the path as the join spells it under `{SOURCE}`, with the
/// empty and `.` components of `case.base` dropped.
fn as_generated(row: &Row) -> Result<Value, Raised> {
    let case = named(&row.arguments[..row.arguments.len().min(2)]);
    let turns: Vec<&str> = case
        .settings
        .iter()
        .map(|(name, _)| name.as_str())
        .chain(case.invariant.as_deref().filter(|held| !held.is_empty()))
        .collect();
    if let Some(first) = turns.iter().position(|name| !plain(name))
        && !refused_earlier(&case, &turns[..first], &row.result)
    {
        return Err(Raised {
            class: "error".to_owned(),
            sentence: None,
        });
    }
    match &row.result {
        Err(Raised {
            class,
            sentence: None,
        }) if class == "ValueError" => Err(Raised {
            class: class.clone(),
            sentence: Some(library_sentence(&case, row)),
        }),
        _ => as_refused(&case, row),
    }
}

/// `earlier` contains the plain names preceding the first invalid name. `refused_earlier` returns `true`
/// when `result` records an `OSError` or `ValueError` with `sentence: None`, the sentence
/// `"{case.name}: expected one setting for {name}, got {count}"` for an earlier setting with one or more
/// ASCII digits in `{count}`, or an error with a sentence when the invariant is the first invalid name and
/// both `case.symmetry` and `case.liveness` are true.
fn refused_earlier(case: &Case, earlier: &[&str], result: &Result<Value, Raised>) -> bool {
    let Err(Raised { class, sentence }) = result else {
        return false;
    };
    let Some(sentence) = sentence else {
        return class == "OSError" || class == "ValueError";
    };
    let counted = earlier.iter().take(case.settings.len()).any(|name| {
        sentence
            .strip_prefix(&format!(
                "{}: expected one setting for {name}, got ",
                case.name
            ))
            .is_some_and(|count| {
                !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit())
            })
    });
    counted || (earlier.len() == case.settings.len() && case.symmetry && case.liveness)
}

fn library_sentence(case: &Case, row: &Row) -> String {
    if case.base.contains('\0') {
        let path = format!("{}/tla/{}", top().display(), case.base);
        format!("the path {} holds a NUL byte", Text::from(path).repr())
    } else if let Some(Value::Array(items)) = row.arguments.get(2) {
        let bytes = items.iter().map(byte).collect();
        let error = String::from_utf8(bytes).expect_err("the made base is no UTF-8");
        let shown = match case.base.as_str() {
            "Lifecycle.cfg" => "Lifecycle.cfg",
            ".//Malformed.cfg" => "Malformed.cfg",
            other => panic!("no spelling is written for the base {other:?}"),
        };
        format!("{SOURCE}/{shown} is not UTF-8: {}", error.utf8_error())
    } else {
        panic!(
            "no stated difference explains the row {}",
            json::line(&Value::Array(row.arguments.clone()))
        );
    }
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

#[test]
fn plain_admits_underscores_and_later_digits_and_refuses_other_first_code_points() {
    let put = named(&[value("put")]);
    let source = top().join("tla");
    for name in ["9b", "\u{e9}t", "t\u{e9}"] {
        let made = Case {
            settings: vec![(name.to_owned(), "1".to_owned())],
            ..put.clone()
        };
        let found = configuration(&made, &source);
        assert!(
            matches!(found, Err(Error::Pattern(_))),
            "{name:?}: {found:?}"
        );
    }
    let scratch = Scratch::new("tla-configuration-plain");
    for name in ["_a1_", "a_9"] {
        let made = Case {
            settings: vec![(name.to_owned(), "5".to_owned())],
            ..put.clone()
        };
        let directory = scratch.0.join(name);
        private_dir(&directory).expect("the made directory is created");
        let bound = format!("CONSTANTS\n    {name}Long = 7\n    {name} = 0\nSPECIFICATION Spec\n");
        write_base(&directory, "Lifecycle.cfg", &bound);
        assert_eq!(
            configuration(&made, &directory).expect("the configuration generates"),
            format!("CONSTANTS\n    {name}Long = 7\n    {name} = 5\nSPECIFICATION Spec\n"),
            "{name:?}"
        );
    }
}

const MADE_BASE: &str =
    "CONSTANTS\n    Window = 1\n    Chunks = 2\nSPECIFICATION Spec\nINVARIANTS TypeOK Safety\n";

fn write_base(directory: &Path, name: &str, text: &str) {
    write_fixture(&directory.join(name), text.as_bytes());
}

#[test]
fn a_setting_name_of_a_mebibyte_reads_as_any_other_name() {
    let put = named(&[value("put")]);
    let name = "A".repeat(1 << 20);
    let made = Case {
        settings: vec![(name.clone(), "2".to_owned())],
        ..put
    };
    match configuration(&made, &top().join("tla")) {
        Err(Error::Refused(sentence)) => {
            let found = sentence.to_string();
            let expected = format!("put: expected one setting for {name}, got 0");
            let first = found
                .bytes()
                .zip(expected.bytes())
                .position(|(found, expected)| found != expected)
                .unwrap_or(found.len().min(expected.len()));
            assert!(
                found == expected,
                "the sentence of {} bytes differs from the expected {} bytes at byte {first}",
                found.len(),
                expected.len()
            );
        }
        other => panic!(
            "the count's refusal, not {:?}",
            other.map(|text| text.len())
        ),
    }
    let scratch = Scratch::new("tla-configuration-long");
    let named = MADE_BASE.replace("    Window = 1\n", &format!("    {name} = 1\n"));
    assert_ne!(named, MADE_BASE);
    write_base(&scratch.0, "Lifecycle.cfg", &named);
    let text = configuration(&made, &scratch.0).expect("the configuration generates");
    assert!(text == named.replace(&format!("    {name} = 1\n"), &format!("    {name} = 2\n")));
}

#[test]
fn a_failed_close_outranks_the_read_and_the_decoder() {
    let scratch = Scratch::new("tla-configuration-close");
    for (name, bytes) in [
        ("good.cfg", &b"SPECIFICATION Spec\n"[..]),
        ("bad.cfg", &[0xff][..]),
    ] {
        write_fixture(&scratch.0.join(name), bytes);
        let failing = |file: File| {
            fixtures::close(file)?;
            Err(io::Error::from_raw_os_error(libc::EIO))
        };
        match read_closing(&scratch.0, name, File::read_to_end, failing) {
            Err(Error::Os { path, error }) => {
                assert_eq!(path, scratch.0.join(name));
                assert_eq!(error.raw_os_error(), Some(libc::EIO));
            }
            other => panic!("{name}: the close's failure, not {other:?}"),
        }
        assert_eq!(
            read_closing(&scratch.0, name, File::read_to_end, fixtures::close).is_ok(),
            name == "good.cfg",
            "{name}: the control arm closes cleanly"
        );
    }
    private_dir(&scratch.0.join("directory.cfg")).expect("the made directory is created");
    let failing = |file: File| {
        fixtures::close(file)?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    for (close_fails, raw) in [(true, libc::EIO), (false, libc::EISDIR)] {
        let found = if close_fails {
            read_closing(&scratch.0, "directory.cfg", File::read_to_end, failing)
        } else {
            read_closing(
                &scratch.0,
                "directory.cfg",
                File::read_to_end,
                fixtures::close,
            )
        };
        match found {
            Err(Error::Os { path, error }) => {
                assert_eq!(path, scratch.0.join("directory.cfg"));
                assert_eq!(
                    error.raw_os_error(),
                    Some(raw),
                    "close fails: {close_fails}"
                );
            }
            other => panic!("the failed read of a directory, not {other:?}"),
        }
    }
}

#[test]
fn a_read_that_would_block_behind_bytes_gives_those_bytes() {
    let scratch = Scratch::new("tla-configuration-block");
    write_base(&scratch.0, "made.cfg", MADE_BASE);
    let stopping = |given: &'static [u8], kind: io::ErrorKind| {
        move |_: &mut File, bytes: &mut Vec<u8>| {
            bytes.extend_from_slice(given);
            Err(io::Error::from(kind))
        }
    };
    let part = b"SPECIFICATION Spec\r\nINIT";
    assert_eq!(
        read_closing(
            &scratch.0,
            "made.cfg",
            stopping(part, io::ErrorKind::WouldBlock),
            fixtures::close
        )
        .expect("the bytes ahead of the block are decoded"),
        "SPECIFICATION Spec\nINIT"
    );
    for (given, kind) in [
        (&b""[..], io::ErrorKind::WouldBlock),
        (&part[..], io::ErrorKind::Interrupted),
    ] {
        match read_closing(
            &scratch.0,
            "made.cfg",
            stopping(given, kind),
            fixtures::close,
        ) {
            Err(Error::Os { path, error }) => {
                assert_eq!(path, scratch.0.join("made.cfg"));
                assert_eq!(error.kind(), kind);
            }
            other => panic!(
                "{kind:?} behind {} bytes: the read's failure, not {other:?}",
                given.len()
            ),
        }
    }
}

#[test]
fn a_base_named_above_u007f_is_read_under_its_utf_8_bytes() {
    let put = named(&[value("put")]);
    let made = Case {
        base: "Lebenszyklus-\u{e4}\u{3b1}.cfg".to_owned(),
        ..put
    };
    let scratch = Scratch::new("tla-configuration-name");
    let base = format!("{MADE_BASE}CONSTANT Named = 1\n");
    write_base(&scratch.0, &made.base, &base);
    assert_eq!(
        configuration(&made, &scratch.0).expect("the configuration generates"),
        base
    );
}

#[test]
fn a_parent_step_behind_a_link_is_left_to_the_kernel() {
    let put = named(&[value("put")]);
    let made = Case {
        base: "link/../Choice.cfg".to_owned(),
        ..put
    };
    let scratch = Scratch::new("tla-configuration-parent");
    let real = scratch.0.join("real");
    private_dir(&real).unwrap();
    private_dir(&real.join("deep")).unwrap();
    std::os::unix::fs::symlink("real/deep", scratch.0.join("link")).expect("the link is made");
    let through = format!("{MADE_BASE}CONSTANT Through = 1\n");
    let beside = format!("{MADE_BASE}CONSTANT Beside = 1\n");
    write_base(&scratch.0.join("real"), "Choice.cfg", &through);
    write_base(&scratch.0, "Choice.cfg", &beside);
    assert_eq!(
        configuration(&made, &scratch.0).expect("the configuration generates"),
        through
    );
}

#[test]
fn a_base_named_by_its_absolute_path_is_read_in_place_of_the_source() {
    let scratch = Scratch::new("tla-configuration-absolute");
    let base = format!("{MADE_BASE}CONSTANT Absolute = 1\n");
    write_base(&scratch.0, "Lifecycle.cfg", &base);
    let put = named(&[value("put")]);
    let made = Case {
        base: scratch
            .0
            .join("Lifecycle.cfg")
            .to_str()
            .expect("the scratch path is UTF-8")
            .to_owned(),
        ..put
    };
    assert!(made.base.starts_with('/'));
    assert_eq!(
        configuration(&made, &top().join("tla")).expect("the configuration generates"),
        base
    );
}

#[test]
fn the_join_spells_each_root_and_an_absolute_name_as_pathlib_does() {
    for (source, name, spelled) in [
        ("/", "name", "/name"),
        ("//", "name", "//name"),
        ("///", "name", "/name"),
        ("/", "//srv/x", "//srv/x"),
        ("//", "/srv/Lifecycle.cfg", "/srv/Lifecycle.cfg"),
        ("/work/tla", "/srv/Lifecycle.cfg", "/srv/Lifecycle.cfg"),
        ("/work/tla", "//srv/x", "//srv/x"),
        ("/work/tla", "name", "/work/tla/name"),
        ("tla/", "name", "tla/name"),
        ("", "name", "name"),
    ] {
        assert_eq!(
            joined(Path::new(source), name).as_os_str().as_bytes(),
            spelled.as_bytes(),
            "{source:?} / {name:?}"
        );
    }
}

#[test]
fn an_empty_source_and_an_empty_base_read_the_working_directory() {
    assert_eq!(joined(Path::new(""), ""), Path::new("."));
    let put = named(&[value("put")]);
    let made = Case {
        base: String::new(),
        ..put
    };
    let scratch = Scratch::new("tla-configuration-empty");
    match configuration(&made, &scratch.0) {
        Err(Error::Os { path, error }) => {
            assert_eq!(path, scratch.0);
            assert_eq!(error.kind(), io::ErrorKind::IsADirectory);
        }
        other => panic!("the read's failure, not {other:?}"),
    }
}

#[test]
fn made_configurations_check_selectors_and_pruning() {
    let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
    let base = "SPECIFICATION Spec\nINVARIANT Safe\n";
    let derive = |case: &Case| super::from_text(case, base.to_owned());
    assert_eq!(derive(&case).unwrap(), base);
    case.extra = "CONSTRAINT x\n".into();
    assert_refused(
        "extra constraint",
        derive(&case),
        "made: search pruning, a view or a deadlock override is not allowed: ['CONSTRAINT']",
    );
    case.extra = "NEXT Next\n".into();
    assert_refused(
        "extra selector",
        derive(&case),
        "made: the configuration selects ['SPECIFICATION Spec', 'NEXT Next'], not SPECIFICATION Spec alone",
    );
    case.extra.clear();
    case.symmetry = true;
    case.liveness = true;
    assert_refused(
        "liveness under symmetry",
        derive(&case),
        "made: a liveness check under symmetry can miss a violating cycle",
    );
}

#[test]
fn made_configurations_hold_the_setting_symmetry_and_search_rules() {
    let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
    let derive = |case: &Case, base: &str| super::from_text(case, base.to_owned());
    let base = "SPECIFICATION Spec\nINVARIANT Safe\n";
    let symmetric = format!("{base}SYMMETRY Permute\n");
    assert_eq!(derive(&case, &symmetric).unwrap(), base);
    case.symmetry = true;
    assert_eq!(derive(&case, &symmetric).unwrap(), symmetric);
    case.symmetry = false;
    case.extra = "SYMMETRY Permute\n".into();
    assert_refused(
        "undeclared symmetry",
        derive(&case, base),
        "made: the configuration holds a SYMMETRY statement the case does not declare",
    );
    for extra in ["INIT Init", "SPECIFICATION Other"] {
        case.extra = format!("{extra}\n");
        assert_refused(
            extra,
            derive(&case, base),
            format!(
                "made: the configuration selects ['SPECIFICATION Spec', '{extra}'], not SPECIFICATION Spec alone"
            ),
        );
    }
    for keyword in [
        "ACTION_CONSTRAINT",
        "ACTION_CONSTRAINTS",
        "CHECK_DEADLOCK",
        "CONSTRAINTS",
        "VIEW",
    ] {
        case.extra = format!("{keyword} TRUE\n");
        assert_refused(
            keyword,
            derive(&case, base),
            format!(
                "made: search pruning, a view or a deadlock override is not allowed: ['{keyword}']"
            ),
        );
    }
    case.extra.clear();
    case.settings = vec![("Bound".into(), "3".into())];
    let once = format!("{base}CONSTANTS\nBound = 1\n");
    assert_eq!(
        derive(&case, &once).unwrap(),
        format!("{base}CONSTANTS\nBound = 3\n")
    );
    assert_refused(
        "missing setting",
        derive(&case, base),
        "made: expected one setting for Bound, got 0",
    );
    assert_refused(
        "duplicate setting",
        derive(&case, &format!("{once}Bound = 2\n")),
        "made: expected one setting for Bound, got 2",
    );
    case.settings = vec![
        ("Alias".into(), "Earlier".into()),
        ("Alias".into(), "Later".into()),
    ];
    let substitution = format!("{base}CONSTANTS\nAlias <- Original\n");
    assert_eq!(
        derive(&case, &substitution).unwrap(),
        format!("{base}CONSTANTS\nAlias <- Later\n")
    );
}

#[test]
fn made_configuration_refuses_the_recorded_directive_spellings() {
    let case = Case::new("put", "Small.cfg", "Small", "Small.tla", &[]);
    let base = "SPECIFICATION Spec\nINVARIANT Safe\nCONSTANTS\n    Frags = {0, 1}";
    let derive = |suffix| super::from_text(&case, format!("{base}{suffix}"));
    assert_eq!(derive("\nSYMMETRY Perms\n").unwrap(), format!("{base}\n"));
    for suffix in [
        "\n  SYMMETRY Perms\n",
        "\nSYMMETRY\tPerms\n",
        "\nSYMMETRY Perms",
    ] {
        assert_refused(
            format!("{suffix:?}"),
            derive(suffix),
            "put: the configuration holds a SYMMETRY statement the case does not declare",
        );
    }
    for (suffix, keyword) in [
        ("\n  CONSTRAINTS Bound\n", "CONSTRAINTS"),
        ("CONSTRAINT Bound\n", "CONSTRAINT"),
    ] {
        assert_refused(
            format!("{suffix:?}"),
            derive(suffix),
            format!(
                "put: search pruning, a view or a deadlock override is not allowed: ['{keyword}']"
            ),
        );
    }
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
    assert_eq!(declared.len(), 162);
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
