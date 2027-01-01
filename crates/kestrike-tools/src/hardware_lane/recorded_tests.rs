//! Recorded cases check a document's head against the pins of its recording and check the library's
//! error suffix when the lane script raises an exception.
//!
//! A document's first member, `recorded`, names the script's source commit, the interpreter's release,
//! the machine, the command that records the document, the blob ID of each file the recorder loads and
//! the recorder's program text. [`provenance`] compares the commit with [`COMMIT`], the release with
//! [`INTERPRETER`] and each blob ID with the file's pin. A pin is the ID that
//! `git rev-parse <commit>:<path>` prints for the file at [`COMMIT`].

use crate::json::{self, Object, Value};
use crate::text::Text;

/// The commit of `main` at which the documents of the hardware lane, the hardware host and the
/// hardware run were recorded.
pub(crate) const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";

/// The interpreter release of every recorded document.
pub(crate) const INTERPRETER: &str = "3.9.25";

/// The three script files every recorder loads, each with its blob ID at [`COMMIT`].
pub(crate) const SCRIPTS: [(&str, &str); 3] = [
    (
        "scripts/hardware-lane.py",
        "1e353d5d2597a7036225570dbe0c15c9662eb969",
    ),
    (
        "scripts/reproduce-test.py",
        "628a70ce01803ebde8059e9edd6e02b53981e88a",
    ),
    (
        "scripts/select-tests.py",
        "84629a5c5fe63e1706d18a49f043febe83d628e3",
    ),
];

/// The hardware manifest, with its blob ID at [`COMMIT`].
pub(crate) const MANIFEST: (&str, &str) = (
    "scripts/hardware-profiles.json",
    "939154371143db0b9a543d999f5b7e5fae65ef62",
);

/// The blob ID of the manifest as the tree holds it: the bytes at [`COMMIT`] with the tracker
/// numbers in its `owner` and `excluded` texts replaced by names, with the profiles
/// `ena-failed-start`, `spdk-grant-shape`, `page-pin`, `owner-supervised`, `owner-supervised-sigkill`,
/// `owner-supervised-orderly`, `hosted-client-containment`, `end-to-end`, `owner-standby-takeover`,
/// `owner-standby-takeover-orderly` and `owner-standby-takeover-unstopped` added, with the input
/// `KESTRIKE_FIS_EXPECTED_VOLUME` behind the last input of the one case of `fis-read`, of
/// `fis-write` and of `fis-stop`, with the values of the envelope of the row `x86_64-nitro-ebs`,
/// with the profiles `prerequisites` and `ena-failed-start` reading `pending` on that row, and
/// with the two gated cases of the arena's fork advice in the role `host` of the profile
/// `prerequisites`. The recorded rows read neither text, name no role of an added profile, sum a
/// role's seconds from no input of a case and from no disposition, and write every field of that
/// envelope themselves where they read the row as supported, so they replay over these bytes; the
/// one row of the role `host` of `prerequisites` is a sum of seconds, and the case that holds it
/// adds what the two cases count.
pub(crate) const REPLAYED: &str = "16de9039ecf9c8dacda29ddb2755ef760ff2aa9a";

/// The SHA-256 of the manifest's bytes at [`COMMIT`].
pub(crate) const MANIFEST_SHA256: &str =
    "59c6fa29977e65a781ee3f9190e77f544563dc5175c35a59d716cd226e2c4f12";

/// The data files the judge's recorder lays beside the scripts, each with its blob ID at [`COMMIT`].
const DATA: [(&str, &str); 3] = [
    (
        "scripts/test-inventory.json",
        "f0c35d3f366f69e6a1480c6a960c8b08156a788c",
    ),
    (
        "scripts/test-registry.json",
        "7d959ff4a26270740422203ac080da32390c9bea",
    ),
    (
        "verification/obligations.json",
        "d3a8e515e78233e091e9b588bbc4998a564d92c4",
    ),
];

fn member<'v>(head: &'v Object, key: &str) -> Result<&'v str, String> {
    match head.get(key) {
        Some(Value::String(text)) => text
            .to_str()
            .ok_or_else(|| format!("the head's `{key}` is no UTF-8")),
        other => Err(format!("the head's `{key}` is a string, not {other:?}")),
    }
}

/// `provenance` checks the `recorded` header of `document` against the pins. `recorded` must be the
/// first member; its `commit` must equal [`COMMIT`]; its `interpreter` must equal [`INTERPRETER`]; its
/// `machine` must contain a nonempty UTF-8 string; its `command` must run the head's `recorder` on
/// `file` of this directory; the recorder's text must name each path of [`SCRIPTS`] and of `read`, the
/// data files the recorder lays beside the script; and `blobs` must hold exactly those paths in that
/// order, each with the blob ID that [`SCRIPTS`] or [`DATA`] pins for it.
pub(super) fn provenance(document: &Object, file: &str, read: &[&str]) -> Result<(), String> {
    let first = document.iter().next().map(|(key, _)| key.to_string());
    if first.as_deref() != Some("recorded") {
        return Err(format!("the first member is `recorded`, not {first:?}"));
    }
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("`recorded` is an object".to_owned());
    };
    let commit = member(head, "commit")?;
    if commit != COMMIT {
        return Err(format!("the commit is {COMMIT}, not {commit}"));
    }
    let interpreter = member(head, "interpreter")?;
    if interpreter != INTERPRETER {
        return Err(format!(
            "the interpreter is {INTERPRETER}, not {interpreter}"
        ));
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
    let loaded = SCRIPTS.iter().map(|(path, _)| *path);
    let paths: Vec<&str> = loaded.chain(read.iter().copied()).collect();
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
    for path in paths {
        let mut pins = SCRIPTS.iter().chain(&DATA);
        let Some((_, pinned)) = pins.find(|(known, _)| *known == path) else {
            return Err(format!("no blob is pinned for {path}"));
        };
        let recorded = member(blobs, path)?;
        if recorded != *pinned {
            return Err(format!(
                "{path} at {COMMIT} is the blob {pinned}, not {recorded}"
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
    });
    assert_eq!(refused, Err(format!("the commit is {COMMIT}, not {zeros}")));
    // The commit's first parent holds the same three blobs.
    let parent = "779398c7b6cd7a22cb1c55de0d5a919ff8acaae4";
    let refused = altered(|head| {
        head.insert("commit", word(parent));
    });
    assert_eq!(
        refused,
        Err(format!("the commit is {COMMIT}, not {parent}"))
    );
    let unpinned = ["scripts/rust-lane.sh"];
    let mut document = defects();
    let Some(Value::Object(head)) = document.get_mut("recorded") else {
        panic!("the recorded file holds its head");
    };
    let recorder = format!("{} {}", member(head, "recorder").unwrap(), unpinned[0]);
    head.insert("recorder", word(&recorder));
    let Some(Value::Object(blobs)) = head.get_mut("blobs") else {
        panic!("the head holds its blobs");
    };
    blobs.insert(unpinned[0], word(&zeros));
    assert_eq!(
        provenance(&document, "defects_recorded.json", &unpinned),
        Err("no blob is pinned for scripts/rust-lane.sh".to_owned())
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
