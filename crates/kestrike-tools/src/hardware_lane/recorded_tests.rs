//! Recorded cases check a document's head against the repository's objects and check the library's
//! error suffix when the lane script raises an exception.
//!
//! A document's first member, `recorded`, names the script's source commit, the interpreter's release,
//! the machine, the command that records the document, the blob ID of each file the recorder loads and
//! the recorder's program text. [`provenance`] reads each of those files from the commit with
//! `git --no-replace-objects cat-file blob` in the crate's checkout. The check rejects the document if
//! the repository lacks the commit or a recorded blob ID differs from the file's blob ID at that commit.

use std::ffi::OsString;
use std::path::Path;

use sha1::Sha1;

use crate::git::{caller_environ, output};
use crate::json::{self, Object, Value};
use crate::red_green::tree::blob_id;
use crate::text::Text;

/// The files the recorder loads, in the order the head's `blobs` names them.
const LOADED: [&str; 3] = [
    "scripts/hardware-lane.py",
    "scripts/reproduce-test.py",
    "scripts/select-tests.py",
];

/// The interpreter release of every recorded document.
const RELEASE: &str = "3.9.25";

fn member<'v>(head: &'v Object, key: &str) -> Result<&'v str, String> {
    match head.get(key) {
        Some(Value::String(text)) => text
            .to_str()
            .ok_or_else(|| format!("the head's `{key}` is no UTF-8")),
        other => Err(format!("the head's `{key}` is a string, not {other:?}")),
    }
}

/// `provenance` checks the `recorded` header of `document` against the repository. `recorded` must be
/// the first member; its `commit` must contain exactly forty lowercase hexadecimal digits; its
/// `interpreter` must equal [`RELEASE`]; its `machine` must contain a nonempty UTF-8 string; its
/// `command` must run the head's `recorder` on `file` of this directory; the recorder's text must name
/// each path of [`LOADED`] and of `read`, the data files the recorder lays beside the script; and
/// `blobs` must hold exactly those paths in that order, each with the blob ID of the bytes Git reads
/// for it at the commit.
pub(super) fn provenance(document: &Object, file: &str, read: &[&str]) -> Result<(), String> {
    let first = document.iter().next().map(|(key, _)| key.to_string());
    if first.as_deref() != Some("recorded") {
        return Err(format!("the first member is `recorded`, not {first:?}"));
    }
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("`recorded` is an object".to_owned());
    };
    let commit = member(head, "commit")?;
    let hexadecimal = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if commit.len() != 40 || !commit.bytes().all(hexadecimal) {
        return Err(format!("the commit {commit} is no object id"));
    }
    let interpreter = member(head, "interpreter")?;
    if interpreter != RELEASE {
        return Err(format!("the interpreter is {RELEASE}, not {interpreter}"));
    }
    if member(head, "machine")?.is_empty() {
        return Err("the head names no machine".to_owned());
    }
    let command = format!(
        "python3 -I -B -c 'import json, sys; \
         exec(json.load(open(sys.argv[1]))[\"recorded\"][\"recorder\"])' \
         crates/kestrike-tools/src/hardware_lane/{file}"
    );
    if member(head, "command")? != command {
        return Err(format!("the command is `{command}`"));
    }
    let recorder = member(head, "recorder")?;
    let paths: Vec<&str> = LOADED.iter().chain(read).copied().collect();
    if let Some(path) = paths.iter().find(|path| !recorder.contains(*path)) {
        return Err(format!("the recorder's text names no {path}"));
    }
    let Some(Value::Object(blobs)) = head.get("blobs") else {
        return Err("the head's `blobs` is an object".to_owned());
    };
    let named: Vec<String> = blobs.iter().map(|(path, _)| path.to_string()).collect();
    if named != paths {
        return Err(format!("the blobs are of {paths:?}, not of {named:?}"));
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for path in paths {
        let args = [
            OsString::from("--no-replace-objects"),
            OsString::from("-C"),
            top.clone().into_os_string(),
            OsString::from("cat-file"),
            OsString::from("blob"),
            OsString::from(format!("{commit}:{path}")),
        ];
        let read = output(&caller_environ(), &args).map_err(|error| error.to_string())?;
        if !read.status.success() {
            let said = String::from_utf8_lossy(&read.stderr);
            return Err(format!("git reads no {path} at {commit}: {said}"));
        }
        let (found, recorded) = (blob_id::<Sha1>(&read.stdout), member(blobs, path)?);
        if found != recorded {
            return Err(format!(
                "{path} at {commit} is the blob {found}, not {recorded}"
            ));
        }
    }
    Ok(())
}

const KEYED: &str = "an object is read by key";
const ITERATED: &str = "items are read";
const HASHED: &str = "a key or a set member is read";
const COUNTED: &str = "items are counted";
const STRING: &str = "a string is read";
const ADDED: &str = "a number is added";

/// The library's kind for the interpreter's type name.
fn kind(python: &str) -> &'static str {
    match python {
        "NoneType" => "null",
        "bool" => "a boolean",
        "int" => "an integer",
        "float" => "a float",
        "str" => "a string",
        "list" => "an array",
        "dict" => "an object",
        other => panic!("no kind for the type {other}"),
    }
}

/// The text between `open` and `close` of `message`, where both stand at its ends.
fn between<'m>(message: &'m str, open: &str, close: &str) -> Option<&'m str> {
    message.strip_prefix(open)?.strip_suffix(close)
}

/// `type_error_words` maps a `TypeError` message to the value's kind and the operation that reads it.
fn type_error_words(message: &str) -> (&'static str, &'static str) {
    if let Some(python) = between(message, "'", "' object is not iterable")
        .or_else(|| between(message, "argument of type '", "' is not iterable"))
        .or_else(|| message.strip_prefix("Value after * must be an iterable, not "))
    {
        return (kind(python), ITERATED);
    }
    if let Some(python) = between(message, "'", "' object is not subscriptable") {
        return (kind(python), KEYED);
    }
    if message.starts_with("list indices must be integers or slices, not ") {
        return (kind("list"), KEYED);
    }
    if message == "string indices must be integers" {
        return (kind("str"), KEYED);
    }
    if let Some(python) = between(message, "unhashable type: '", "'") {
        return (kind(python), HASHED);
    }
    if let Some(python) = between(message, "object of type '", "' has no len()") {
        return (kind(python), COUNTED);
    }
    if let Some(python) = message
        .strip_prefix("'in <string>' requires string as left operand, not ")
        .or_else(|| message.strip_prefix("expected str, bytes or os.PathLike object, not "))
    {
        return (kind(python), STRING);
    }
    if let Some(operands) = message.strip_prefix("unsupported operand type(s) for +: ") {
        let (left, right) = between(operands, "'", "'")
            .and_then(|operands| operands.split_once("' and '"))
            .unwrap_or_else(|| panic!("two operands in {message}"));
        let other = if ["int", "float"].contains(&left) {
            right
        } else {
            left
        };
        return (kind(other), ADDED);
    }
    if let Some(rest) = message.strip_prefix("can only concatenate ") {
        let (python, _) = rest.split_once(' ').expect("a type name");
        return (kind(python), ADDED);
    }
    panic!("no library words for the TypeError {message}")
}

/// `fault_words` returns the suffix of the library's fault for the exception a raised row records. A
/// `KeyError` row holds the absent `key`, whose repr is its `message`. An `AttributeError` or a
/// `TypeError` names the type of the value the interpreter could not read and the operation; the
/// suffix names that value's kind and that operation.
pub(super) fn fault_words(row: &Object) -> String {
    let read = |key: &str| member(row, key).unwrap_or_else(|error| panic!("{row:?}: {error}"));
    exception_words(read("raised"), read("message"), row.get("key"))
}

/// `exception_words` returns the suffix [`fault_words`] states for an exception of `class` with
/// `message` and, for a `KeyError`, the absent `key`.
pub(super) fn exception_words(class: &str, message: &str, key: Option<&Value>) -> String {
    let row = (class, message, key);
    match class {
        "KeyError" => {
            let key = match key {
                Some(Value::String(key)) => {
                    assert_eq!(key.repr(), message, "{row:?}");
                    key.to_string()
                }
                Some(Value::Integer(index)) => index.to_string(),
                other => panic!("a KeyError row records its key, not {other:?}"),
            };
            format!(" holds no `{key}`")
        }
        "AttributeError" => {
            let (python, attribute) = between(message, "'", "'")
                .and_then(|named| named.split_once("' object has no attribute '"))
                .unwrap_or_else(|| panic!("a type and an attribute in {message}"));
            let read = match attribute {
                "get" | "items" | "values" | "setdefault" => KEYED,
                "splitlines" | "partition" | "format" => STRING,
                other => panic!("no library words for the attribute {other}"),
            };
            format!(": {} stands where {read}", kind(python))
        }
        "TypeError" if message.starts_with("'<' not supported between instances of ") => {
            " stand where items are sorted".to_owned()
        }
        "TypeError" => {
            let (kind, read) = type_error_words(message);
            format!(": {kind} stands where {read}")
        }
        "OverflowError" => {
            assert_eq!(message, "int too large to convert to float", "{row:?}");
            ": an integer too large for a float stands where a finite number is read".to_owned()
        }
        "ValueError" => {
            let digits = between(
                message,
                "Exceeds the limit (4300) for integer string conversion: value has ",
                " digits; use sys.set_int_max_str_digits() to increase the limit",
            )
            .unwrap_or_else(|| panic!("a count of digits in {message}"));
            format!(": a string of {digits} digits passes the limit of 4300 for integer conversion")
        }
        other => panic!("no library words for the class {other}"),
    }
}

fn defects() -> Object {
    match json::parse(include_str!("defects_recorded.json")) {
        Ok(Value::Object(document)) => document,
        other => panic!("the recorded file is an object, not {other:?}"),
    }
}

/// `altered` applies `edit` to the head of a recorded document and returns the check's result.
fn altered(edit: impl FnOnce(&mut Object)) -> Result<(), String> {
    let mut document = defects();
    let Some(Value::Object(head)) = document.get_mut("recorded") else {
        panic!("the recorded file holds its head");
    };
    edit(head);
    provenance(&document, "defects_recorded.json", &[])
}

fn word(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// The unaltered head passes, so each refusal below comes from the one member its edit changes.
#[test]
fn a_head_passes_only_with_its_own_commit_blobs_command_and_recorder() {
    assert_eq!(altered(|_| {}), Ok(()));
    let zeros = "0".repeat(40);
    let refused = altered(|head| {
        let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
            panic!("the head holds its blobs");
        };
        blobs.insert("scripts/select-tests.py", word(&zeros));
    })
    .expect_err("another blob is refused");
    assert!(
        refused.starts_with("scripts/select-tests.py at ") && refused.ends_with(&zeros),
        "{refused}"
    );
    let refused = altered(|head| {
        head.insert("commit", word(&zeros));
    })
    .expect_err("a commit the repository lacks is refused");
    assert!(
        refused.starts_with("git reads no scripts/hardware-lane.py at "),
        "{refused}"
    );
    let refused = altered(|head| {
        head.insert("interpreter", word("3.9.24"));
    });
    assert_eq!(
        refused,
        Err("the interpreter is 3.9.25, not 3.9.24".to_owned())
    );
    let refused = altered(|head| {
        head.remove("recorder")
            .expect("the head holds its recorder");
    })
    .expect_err("a head without its recorder is refused");
    assert!(
        refused.starts_with("the head's `recorder` is a string"),
        "{refused}"
    );
    let refused = altered(|head| {
        head.insert("recorder", word("print()"));
    });
    let unnamed = "the recorder's text names no scripts/hardware-lane.py";
    assert_eq!(refused, Err(unnamed.to_owned()));
    let unread = ["scripts/test-registry.json"];
    let refused = provenance(&defects(), "defects_recorded.json", &unread);
    let unnamed = "the recorder's text names no scripts/test-registry.json";
    assert_eq!(refused, Err(unnamed.to_owned()));
    let refused = provenance(&defects(), "order_recorded.json", &[])
        .expect_err("the command of another document is refused");
    assert!(refused.starts_with("the command is `"), "{refused}");
    let mut moved = Object::new();
    moved.insert("rows", Value::Array(Vec::new()));
    for (key, value) in defects().iter() {
        moved.insert(key.clone(), value.clone());
    }
    let refused = provenance(&moved, "defects_recorded.json", &[]);
    let first = "the first member is `recorded`, not Some(\"rows\")";
    assert_eq!(refused, Err(first.to_owned()));
}
