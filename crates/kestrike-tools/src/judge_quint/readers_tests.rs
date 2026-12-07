use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sha1::Sha1;

use super::readers::{
    finite, joined, read_below, read_bounded, read_json, read_sized, resolved, resolved_by,
    retried, write_output,
};
use crate::genmc::refusal::{Code, Error};
use crate::hit_gate::READ_LIMIT;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("readers_recorded.json");

const RULES: [&str; 18] = [
    "absent",
    "bound",
    "depth",
    "fault",
    "finite",
    "kind",
    "link",
    "loop",
    "nul",
    "object",
    "read",
    "repeat",
    "resolve",
    "root",
    "unreadable",
    "unresolvable",
    "write",
    "writer",
];

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| {
        panic!(
            "no member {key} in {}",
            json::line(&Value::Object(object.clone()))
        )
    })
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("{other:?} is no text"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn integer(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a small integer"),
        other => panic!("{other:?} is no integer"),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(get(&DOCUMENT, "rows")).iter().map(object)
}

fn ruled(rule: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .filter(|row| string(get(row, "rule")) == rule)
        .collect();
    assert!(!found.is_empty(), "no row holds the rule {rule}");
    found
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without a NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `mkfifo` reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
}

fn filled(text: &str, scratch: &Path) -> String {
    text.replace(
        "<scratch>",
        scratch.to_str().expect("the scratch path is UTF-8"),
    )
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("two hexadecimal digits"))
        .collect()
}

fn created(path: &Path) -> File {
    File::options()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn made(scratch: &Path, files: &Value) {
    for entry in array(files).iter().map(object) {
        let name = string(get(entry, "path"));
        assert!(
            name.split('/').all(|part| !matches!(part, "" | "." | "..")),
            "{name} is no relative path of plain names"
        );
        let path = scratch.join(name);
        match string(get(entry, "kind")) {
            "directory" => fs::create_dir(&path).expect("the directory is made"),
            "file" => {
                let bytes = match entry.get("hex") {
                    Some(hex) => unhex(string(hex)),
                    None => string(get(entry, "text")).as_bytes().to_vec(),
                };
                created(&path)
                    .write_all(&bytes)
                    .expect("the file is written");
            }
            "link" => symlink(filled(string(get(entry, "target")), scratch), &path)
                .expect("the link is made"),
            "fifo" => fifo(&path),
            "sparse" => {
                let size = u64::try_from(integer(get(entry, "size"))).expect("a size");
                crate::fixtures::fits(usize::try_from(size).expect("a size in memory"))
                    .expect("the soft RLIMIT_FSIZE admits the sparse file");
                created(&path)
                    .set_len(size)
                    .expect("the file takes its size");
            }
            other => panic!("no entry kind {other}"),
        }
    }
}

fn text_value(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

fn integer_value(number: impl ToString) -> Value {
    let digits = number.to_string();
    let (negative, digits) = match digits.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, digits.as_str()),
    };
    Value::Integer(json::Integer::from_digits(negative, digits).expect("decimal digits"))
}

fn members(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn raised(error: &Error) -> Value {
    let raised = match error {
        Error::Refusal(refusal) => members(vec![
            ("class", text_value("Refusal")),
            ("code", integer_value(refusal.code().exit())),
            ("completion", text_value(refusal.completion())),
            ("sentence", text_value(refusal.reason())),
        ]),
        Error::Os(error) => members(vec![
            ("class", text_value("OSError")),
            ("sentence", text_value(error.to_string())),
            (
                "errno",
                error.raw_os_error().map_or(Value::Null, integer_value),
            ),
        ]),
        Error::Value(sentence) => members(vec![
            ("class", text_value("ValueError")),
            ("sentence", text_value(sentence.as_str())),
        ]),
        other => members(vec![("class", text_value(format!("{other:?}")))]),
    };
    members(vec![("raised", raised)])
}

fn returned(value: Value) -> Value {
    members(vec![("returned", value)])
}

fn spelled(path: &Path) -> Value {
    text_value(Text::from_os(path.as_os_str()))
}

fn outcome(row: &Object, scratch: &Path) -> Value {
    let arguments = object(get(row, "arguments"));
    let argument = |key: &str| filled(string(get(arguments, key)), scratch);
    let path = |key: &str| PathBuf::from(argument(key));
    match string(get(row, "function")) {
        "read_json" => match read_json(&path("directory"), &path("below")) {
            Ok((value, digest)) => returned(members(vec![
                ("value", text_value(json::line(&Value::Object(value)))),
                ("digest", text_value(digest)),
            ])),
            Err(error) => raised(&error),
        },
        "read_below" => {
            let fifo = arguments.get("fifo_writes").map(|writes| {
                let mut held = held_open(&path("directory").join(argument("below")));
                let bytes = string(writes).as_bytes().to_vec();
                held.write_all(&bytes).expect("the FIFO takes the bytes");
                (held, bytes)
            });
            let found = match read_below(&path("directory"), &path("below")) {
                Ok(read) => {
                    assert_eq!(hexdigest(read.bytes()), read.digest());
                    returned(members(vec![("digest", text_value(read.digest()))]))
                }
                Err(error) => raised(&error),
            };
            if let Some((mut held, bytes)) = fifo {
                assert_eq!(drained(&mut held), bytes, "the FIFO's bytes stay unread");
            }
            found
        }
        "resolved" => match resolved(&path("path")) {
            Ok(resolved) => returned(spelled(&resolved)),
            Err(error) => raised(&error),
        },
        "finite" => {
            let value = json::parse(string(get(arguments, "value"))).expect("a recorded value");
            returned(Value::Bool(finite(&value)))
        }
        "write_output" => match write_output(&path("path"), string(get(arguments, "text"))) {
            Ok(()) => returned(Value::Null),
            Err(error) => raised(&error),
        },
        other => panic!("no function {other}"),
    }
}

fn state(path: &Path) -> Value {
    let kind = |kind: &str| ("kind", text_value(kind));
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => members(vec![kind("absent")]),
        Err(error) => panic!("{}: {error}", path.display()),
        Ok(found) if found.file_type().is_symlink() => {
            let target = fs::read_link(path).expect("the link reads");
            members(vec![kind("link"), ("target", spelled(&target))])
        }
        Ok(found) if found.is_dir() => members(vec![kind("directory")]),
        Ok(found) if found.is_file() => {
            let text = fs::read_to_string(path).expect("the file reads");
            members(vec![kind("file"), ("text", text_value(text))])
        }
        Ok(found) => panic!(
            "{}: an entry of type {:?}",
            path.display(),
            found.file_type()
        ),
    }
}

fn filled_value(value: &Value, scratch: &Path) -> Value {
    match value {
        Value::String(text) => text_value(filled(text.to_str().expect("UTF-8"), scratch)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| filled_value(item, scratch))
                .collect(),
        ),
        Value::Object(object) => {
            let mut filled = Object::new();
            for (key, item) in object.iter() {
                filled.insert(key.clone(), filled_value(item, scratch));
            }
            Value::Object(filled)
        }
        other => other.clone(),
    }
}

fn expected(row: &Object) -> Value {
    match row.get("library") {
        Some(Value::Null) | None => match (row.get("returned"), row.get("raised")) {
            (Some(value), None) => returned(value.clone()),
            (None, Some(error)) => members(vec![("raised", error.clone())]),
            _ => panic!("a row holds returned or raised"),
        },
        Some(library) => library.clone(),
    }
}

/// The text of `sentence` through its first `: `, where the script and the library both end the lead
/// of an error's sentence.
fn lead(sentence: &str) -> &str {
    let end = sentence.find(": ").expect("a sentence with a lead") + 2;
    &sentence[..end]
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    get(object(value), key)
}

fn replay(row: &Object) {
    let scratch = Scratch::new("judge-quint-readers");
    made(&scratch.0, get(row, "files"));
    let found = outcome(row, &scratch.0);
    let wanted = filled_value(&expected(row), &scratch.0);
    let label = format!(
        "{} of {} on {}",
        string(get(row, "function")),
        string(get(row, "case")),
        json::line(get(row, "arguments"))
    );
    let words = matches!(row.get("difference"), Some(Value::String(said)) if said.to_str() == Some("words"));
    let library = !matches!(row.get("library"), None | Some(Value::Null));
    let difference = match row.get("difference") {
        Some(Value::String(said)) => said.to_str(),
        Some(Value::Null) | None => None,
        Some(other) => panic!("{label}: the difference {other:?} is no text"),
    };
    assert!(
        matches!(
            difference,
            None | Some("words" | "read" | "verdict" | "writer" | "repr" | "fault")
        ),
        "{label}: {difference:?} is no stated difference"
    );
    assert!(
        row.get("returned").is_some() != row.get("raised").is_some(),
        "{label}: a row holds the script's result once"
    );
    assert!(
        !library || difference.is_some(),
        "{label}: a library result stands as a stated difference"
    );
    assert!(
        library
            || !matches!(
                difference,
                Some("read" | "verdict" | "writer" | "repr" | "fault")
            ),
        "{label}: a difference of this kind records the library's result"
    );
    match (raised_of(&found), raised_of(&wanted)) {
        _ if library => assert_eq!(found, wanted, "{label}"),
        (Some(found), Some(wanted)) if wanted.get("errno").is_some() => {
            assert!(
                words,
                "{label}: an operating-system error stands as a stated difference"
            );
            assert_eq!(string(get(found, "class")), "OSError", "{label}");
            assert_eq!(get(found, "errno"), get(wanted, "errno"), "{label}");
        }
        (Some(found), Some(wanted)) if words => {
            for key in ["class", "code", "completion"] {
                assert_eq!(get(found, key), get(wanted, key), "{label}: {key}");
            }
            let sentence = string(get(found, "sentence"));
            let recorded = string(get(object(get(row, "raised")), "sentence"));
            let lead = filled(lead(recorded), &scratch.0);
            assert!(
                sentence.starts_with(&lead) && sentence.len() > lead.len(),
                "{label}: {sentence} for {recorded}"
            );
        }
        _ => assert_eq!(found, wanted, "{label}"),
    }
    if string(get(row, "function")) == "write_output" {
        let found: Vec<Value> = array(get(object(get(row, "arguments")), "after"))
            .iter()
            .map(|after| state(&scratch.0.join(string(after))))
            .collect();
        let recorded = filled_value(get(row, "after"), &scratch.0);
        assert_eq!(Value::Array(found), recorded, "{label}: what stands after");
    }
}

fn raised_of(value: &Value) -> Option<&Object> {
    object(value).get("raised").map(object)
}

fn replayed(rule: &str) {
    for row in ruled(rule) {
        replay(row);
    }
}

#[test]
fn a_repeated_name_in_one_json_object_is_a_tool_failure() {
    replayed("repeat");
}

#[test]
fn a_registry_whose_root_is_not_an_object_is_a_tool_failure() {
    replayed("root");
}

#[test]
fn an_unreadable_file_is_a_tool_failure_whose_exit_is_2() {
    for row in ruled("unreadable") {
        assert_eq!(integer(member(member(&expected(row), "raised"), "code")), 2);
        replay(row);
    }
    assert_eq!(Code::ToolFailure.exit(), 2);
}

#[test]
fn read_json_returns_the_object_with_the_digest_of_its_bytes() {
    replayed("object");
}

#[test]
fn nesting_the_reader_takes_is_read_and_deeper_nesting_is_a_tool_failure() {
    replayed("depth");
}

#[test]
fn read_below_returns_the_bytes_of_one_read_with_their_digest() {
    replayed("read");
}

#[test]
fn an_absent_component_is_an_operating_system_error() {
    replayed("absent");
}

#[test]
fn an_entry_of_another_kind_is_refused_unread_or_fails_its_open() {
    replayed("kind");
}

#[test]
fn a_link_at_any_component_is_a_tool_failure() {
    replayed("link");
}

#[test]
fn a_file_above_the_bound_is_a_tool_failure() {
    replayed("bound");
}

#[test]
fn an_unresolvable_path_is_a_tool_failure() {
    replayed("loop");
    replayed("unresolvable");
}

#[test]
fn resolved_returns_the_path_with_its_links_resolved() {
    replayed("resolve");
}

#[test]
fn a_path_that_holds_a_nul_is_a_value_error() {
    replayed("nul");
}

#[test]
fn finite_holds_for_a_number_from_zero_through_the_largest_float() {
    replayed("finite");
}

#[test]
fn a_report_the_judge_cannot_write_is_a_tool_failure_with_the_writers_sentence() {
    replayed("writer");
}

#[test]
fn write_output_creates_or_replaces_the_file() {
    replayed("write");
}

#[test]
fn a_writers_fault_is_an_operating_system_error() {
    replayed("fault");
}

#[test]
fn every_row_replays_as_recorded() {
    for rule in RULES {
        replayed(rule);
    }
}

#[test]
fn the_rows_hold_exactly_the_listed_rules() {
    let mut found: Vec<&str> = rows().map(|row| string(get(row, "rule"))).collect();
    found.sort_unstable();
    found.dedup();
    assert_eq!(found, RULES);
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    assert!(
        top().join("crates/kestrike-tools/Cargo.toml").is_file(),
        "{} is the checkout's top",
        top().display()
    );
    let script = match fs::read(top().join("scripts/judge-quint.py")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("scripts/judge-quint.py: {error}"),
    };
    let blob = blob_id::<Sha1>(&script);
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/judge_quint");
    let mut names: Vec<OsString> = fs::read_dir(&directory)
        .expect("the module's directory lists")
        .map(|entry| entry.expect("the module's directory lists").file_name())
        .filter(|name| name.as_bytes().ends_with(b"_recorded.json"))
        .collect();
    names.sort();
    assert!(
        names.contains(&OsString::from("readers_recorded.json")),
        "{names:?}"
    );
    for name in names {
        let content = fs::read_to_string(directory.join(&name)).expect("a recorded document reads");
        let document = json::parse_unique(&content).expect("a recorded document is JSON");
        let (first, head) = object(&document)
            .iter()
            .next()
            .expect("a document has members");
        assert_eq!(*first, "recorded", "{name:?}");
        let blobs = object(get(object(head), "blobs"));
        assert_eq!(
            string(get(blobs, "scripts/judge-quint.py")),
            blob,
            "{name:?}"
        );
    }
}

#[test]
fn the_recorded_head_names_its_commit_release_command_and_blobs() {
    let head = object(get(&DOCUMENT, "recorded"));
    let keys: Vec<String> = head.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["commit", "python", "command", "blobs"]);
    let commit = string(get(head, "commit"));
    assert!(
        commit.len() == 40 && commit.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{commit}"
    );
    assert!(string(get(head, "python")).starts_with("3.9."));
    assert!(string(get(head, "command")).starts_with("python3 -I -B "));
    let blobs: Vec<String> = object(get(head, "blobs"))
        .iter()
        .map(|(path, _)| path.to_string())
        .collect();
    assert_eq!(
        blobs,
        [
            "scripts/judge-quint.py",
            "scripts/hit-gate.py",
            "scripts/test-judge-quint.py"
        ]
    );
}

fn held_open(path: &Path) -> File {
    File::options()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .expect("the FIFO opens for reading and writing")
}

fn drained(file: &mut File) -> Vec<u8> {
    let mut buffer = [0u8; 64];
    match file.read(&mut buffer) {
        Ok(count) => buffer[..count].to_vec(),
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => Vec::new(),
        Err(error) => panic!("the FIFO reads: {error}"),
    }
}

fn refused_with(found: &Result<super::Read, Error>, words: &str) -> bool {
    match found {
        Err(Error::Refusal(refusal)) => {
            refusal.reason() == words && refusal.code() == Code::ToolFailure
        }
        _ => false,
    }
}

#[test]
fn a_fifo_and_a_link_to_one_are_refused_unread() {
    let scratch = Scratch::new("judge-quint-readers");
    let pipe = scratch.0.join("p");
    fifo(&pipe);
    symlink("p", scratch.0.join("l")).expect("the link is made");
    for (below, words) in [("p", "p is no regular file"), ("l", "l is a symbolic link")] {
        let mut held = held_open(&pipe);
        held.write_all(b"held").expect("the FIFO takes the bytes");
        let found = read_below(&scratch.0, Path::new(below));
        assert!(refused_with(&found, words), "{below}: {found:?}");
        assert_eq!(drained(&mut held), b"held", "{below}");
    }
    let mut held = held_open(&pipe);
    held.write_all(b"held").expect("the FIFO takes the bytes");
    let mut reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .expect("the FIFO opens");
    let mut taken = [0u8; 4];
    reader
        .read_exact(&mut taken)
        .expect("the reader takes the bytes");
    assert_eq!(&taken, b"held");
    assert_eq!(drained(&mut held), b"");
}

#[test]
fn the_bound_reads_a_file_of_its_size_and_refuses_one_byte_more() {
    let scratch = Scratch::new("judge-quint-readers");
    created(&scratch.0.join("four"))
        .write_all(b"four")
        .expect("the file is written");
    created(&scratch.0.join("five"))
        .write_all(b"fives")
        .expect("the file is written");
    let read = read_bounded(&scratch.0, Path::new("four"), 4).expect("four bytes read");
    assert_eq!(read.bytes(), b"four");
    assert_eq!(read.digest(), hexdigest(b"four"));
    let found = read_bounded(&scratch.0, Path::new("five"), 4);
    assert!(
        refused_with(&found, "five is larger than 4 bytes"),
        "{found:?}"
    );
    assert_eq!(READ_LIMIT, 1 << 30);
}

#[test]
fn a_below_other_than_plain_names_is_a_value_error() {
    let scratch = Scratch::new("judge-quint-readers");
    created(&scratch.0.join("f"))
        .write_all(b"f")
        .expect("the file is written");
    for below in ["", "/f", "a//f", "./f", "a/..", "f/"] {
        let words = format!("{below} is no relative path of plain names");
        match read_below(&scratch.0, Path::new(below)) {
            Err(Error::Value(said)) => assert_eq!(said, words),
            other => panic!("{below}: {other:?}"),
        }
    }
    let read = read_below(&scratch.0, Path::new("f")).expect("a plain name reads");
    assert_eq!(read.into_bytes(), b"f");
}

#[test]
fn a_file_whose_read_passes_the_bound_its_status_reports_is_refused() {
    let found = read_bounded(Path::new("/proc/self"), Path::new("status"), 4);
    assert!(
        refused_with(&found, "status is larger than 4 bytes"),
        "{found:?}"
    );
    let read = read_bounded(Path::new("/proc/self"), Path::new("status"), 1 << 20)
        .expect("the status reads under a larger bound");
    assert!(read.bytes().len() > 4);
}

#[test]
fn a_fifo_with_no_writer_is_refused_without_waiting() {
    let scratch = Scratch::new("judge-quint-readers");
    fifo(&scratch.0.join("p"));
    let directory = scratch.0.clone();
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let found = read_below(&directory, Path::new("p"));
        sent.send(refused_with(&found, "p is no regular file"))
            .expect("the case waits for the result");
    });
    let refused = received
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("read_below returns within 30 seconds");
    assert!(refused);
}

struct Counted<'d> {
    data: &'d [u8],
    reads: usize,
}

impl io::Read for Counted<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        self.data.read(buffer)
    }
}

fn larger() -> Error {
    crate::genmc::refusal::tool_failure("larger".to_owned())
}

#[test]
fn a_reported_size_above_the_bound_is_refused_before_any_read() {
    let mut reader = Counted {
        data: b"fives",
        reads: 0,
    };
    assert!(matches!(
        read_sized(&mut reader, 5, 4, larger),
        Err(Error::Refusal(_))
    ));
    assert_eq!(reader.reads, 0);
    let mut reader = Counted {
        data: b"four",
        reads: 0,
    };
    assert_eq!(
        read_sized(&mut reader, 4, 4, larger).expect("four bytes"),
        b"four"
    );
    assert!(reader.reads > 0);
}

#[test]
fn a_stream_longer_than_its_reported_size_stops_past_the_bound() {
    let found = read_sized(&mut io::repeat(b'x'), 0, 4, larger);
    assert!(matches!(found, Err(Error::Refusal(_))), "{found:?}");
}

#[test]
fn a_failed_reservation_is_an_out_of_memory_error() {
    let bytes = vec![b' '; 1 << 16];
    let found = crate::heap::limited(1 << 12, || {
        read_sized(&mut &bytes[..], 1 << 16, READ_LIMIT, larger)
    });
    assert!(
        matches!(&found, Err(Error::Os(error)) if error.kind() == io::ErrorKind::OutOfMemory),
        "{found:?}"
    );
    let read = read_sized(&mut &bytes[..], 1 << 16, READ_LIMIT, larger).expect("the bytes read");
    assert_eq!(read.len(), 1 << 16);
}

#[test]
fn resolved_walks_again_where_the_first_walk_finds_no_entry() {
    let calls = std::cell::Cell::new(0);
    let walk = |_: &Path| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Err(io::ErrorKind::NotFound.into())
        } else {
            Ok(PathBuf::from("/again"))
        }
    };
    let found = resolved_by(Path::new("x"), walk).expect("the second walk's path");
    assert_eq!((found, calls.get()), (PathBuf::from("/again"), 2));
    let scratch = Scratch::new("judge-quint-readers");
    let missing = scratch.0.join("missing");
    let calls = std::cell::Cell::new(0);
    let walk = |_: &Path| {
        calls.set(calls.get() + 1);
        Ok(if calls.get() == 1 {
            missing.clone()
        } else {
            PathBuf::from("/again")
        })
    };
    let found = resolved_by(Path::new("x"), walk).expect("the second walk's path");
    assert_eq!((found, calls.get()), (PathBuf::from("/again"), 2));
    let walk = |_: &Path| Err(io::ErrorKind::NotFound.into());
    let found = resolved_by(Path::new("x"), walk);
    assert!(matches!(found, Err(Error::Os(_))), "{found:?}");
}

#[test]
fn retried_opens_again_after_an_interrupted_open() {
    let calls = std::cell::Cell::new(0);
    let opened = retried(|| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            File::open("/dev/null").map(OwnedFd::from)
        }
    });
    assert!(opened.is_ok() && calls.get() == 2);
    let calls = std::cell::Cell::new(0);
    let opened = retried(|| {
        calls.set(calls.get() + 1);
        Err(io::Error::from_raw_os_error(libc::EACCES))
    });
    assert!(opened.is_err() && calls.get() == 1);
}

#[test]
fn an_empty_directory_is_the_working_directory() {
    let here = read_below(Path::new("."), Path::new("Cargo.toml")).expect("the manifest reads");
    let empty = read_below(Path::new(""), Path::new("Cargo.toml")).expect("the manifest reads");
    assert_eq!(empty, here);
    let (_, digest) = read_json(Path::new(""), Path::new("Cargo.toml"))
        .map(|_| ((), String::new()))
        .unwrap_or_else(|error| ((), error.to_string()));
    assert!(digest.starts_with("unreadable Cargo.toml: "), "{digest}");
}

#[test]
fn a_nul_in_the_directory_is_a_value_error() {
    let directory = Path::new("a\0b");
    match read_below(directory, Path::new("f")) {
        Err(Error::Value(said)) => assert_eq!(said, "embedded null byte"),
        other => panic!("{other:?}"),
    }
    match read_json(directory, Path::new("f")) {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "unreadable a\0b/f: embedded null byte");
        }
        other => panic!("{other:?}"),
    }
}

fn unreadable(directory: &str, below: &str) -> String {
    match read_json(Path::new(directory), Path::new(below)) {
        Err(Error::Refusal(refusal)) => refusal.reason().to_owned(),
        other => panic!("{directory} {below}: {other:?}"),
    }
}

#[test]
fn read_json_names_the_path_as_pathlib_joins_it() {
    let name = "kestrike-judge-quint-readers-no-such-entry";
    let lead = |path: &str| format!("unreadable {path}: ");
    assert!(unreadable("/", name).starts_with(&lead(&format!("/{name}"))));
    assert!(unreadable("//", name).starts_with(&lead(&format!("//{name}"))));
    assert!(unreadable("/./", name).starts_with(&lead(&format!("/{name}"))));
    assert!(unreadable(".", name).starts_with(&lead(name)));
    assert_eq!(
        unreadable("/evidence", "/input.json"),
        "unreadable /input.json: /input.json is no relative path of plain names"
    );
}

#[test]
fn joined_spells_the_join_as_pathlib_does_and_read_json_names_it() {
    let name = "kestrike-judge-quint-readers-no-such-entry";
    for (directory, below, spelled) in [
        ("/", "x", "/x"),
        ("//", "x", "//x"),
        ("/./", "x", "/x"),
        (".", "x", "x"),
        ("", "x", "x"),
        ("/evidence", "/input.json", "/input.json"),
        ("a//b/.", "c", "a/b/c"),
        ("a/b/", "c/./d", "a/b/c/d"),
    ] {
        let text = joined(Path::new(directory), Path::new(below));
        assert_eq!(text.to_string(), spelled, "{directory:?} {below:?}");
    }
    let text = joined(Path::new("//"), Path::new(name));
    assert!(unreadable("//", name).starts_with(&format!("unreadable {text}: ")));
}

#[test]
fn a_join_of_path_max_bytes_is_too_long_to_open() {
    let scratch = Scratch::new("judge-quint-readers");
    let base = scratch.0.as_os_str().len() + 1;
    let below = |total: usize| {
        let mut names = Vec::new();
        let mut left = total - base;
        while left > 0 {
            let take = left.min(200);
            let name = "n".repeat(if left > take { take - 1 } else { take });
            left -= name.len() + usize::from(left > take);
            names.push(name);
        }
        PathBuf::from(names.join("/"))
    };
    for (total, errno) in [(4096, libc::ENAMETOOLONG), (4095, libc::ENOENT)] {
        let below = below(total);
        assert_eq!(base + below.as_os_str().len(), total);
        match read_below(&scratch.0, &below) {
            Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(errno), "{total}"),
            other => panic!("{total}: {other:?}"),
        }
    }
}
