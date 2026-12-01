//! Each case builds the trees of its rows of `reads_recorded.json` in its own scratch directory and checks
//! the function each row names against the row's recorded outcome, bytes or sentence, where `{root}`
//! denotes the root passed to the function. Each case checks a row beside its control, where the row
//! names one, and the two recorded results differ.

use std::cell::Cell;
use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::readiness::INPUT_LIMIT;

const RECORDED: &str = include_str!("reads_recorded.json");

/// Every row of `reads_recorded.json` names a case in `CASES`.
const CASES: [&str; 13] = [
    "a_runbook_or_optional_file_over_the_input_limit_is_refused_before_its_read",
    "an_optional_pinned_file_reads_absent_only_when_no_entry_stands_at_its_path",
    "a_runbook_whose_directory_becomes_a_link_as_it_is_opened_is_refused",
    "a_runbook_directory_that_is_a_link_at_every_read_but_the_path_resolution_is_refused",
    "a_runbook_file_is_named_in_its_own_spelling_inside_the_runbook_directory",
    "each_state_of_a_root_reads_as_the_walk_finds_it",
    "each_state_of_a_middle_component_reads_as_the_walk_finds_it",
    "each_state_of_a_last_component_reads_as_the_walk_finds_it",
    "an_empty_dot_or_dot_dot_component_is_other",
    "a_component_is_encoded_at_its_own_open",
    "each_refusal_fires_beside_its_control",
    "an_absent_always_pinned_file_is_refused_as_unreadable",
    "the_kept_behaviors_stand_as_the_script_has_them",
];

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is an object with distinct keys, not {other:?}"),
});

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn plain(value: &Value) -> &str {
    text(value).to_str().expect("the text holds no surrogate")
}

fn rows() -> &'static [Value] {
    items(DOCUMENT.get("rows").expect("the document holds rows"))
}

fn named(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| name_of(row) == name)
        .unwrap_or_else(|| panic!("a row is named {name}"))
}

fn os(text: &Text) -> std::ffi::OsString {
    text.to_os().expect("a recorded name has an encoding")
}

fn decoded(bytes: &[u8]) -> Value {
    Value::String(Text::from_os(OsStr::from_bytes(bytes)))
}

fn mode(value: &Value) -> u32 {
    u32::from_str_radix(plain(value), 8).expect("a mode is octal")
}

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds the member {key}"))
}

fn name_of(row: &Object) -> &str {
    plain(member(row, "name"))
}

fn object<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn privileged() -> bool {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    unsafe { libc::geteuid() == 0 }
}

fn fifo(at: &Path) {
    let name = CString::new(at.as_os_str().as_bytes()).expect("the path holds no NUL byte");
    // SAFETY: `name` is a NUL-terminated path that lives across the call.
    assert_eq!(
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
        0,
        "the FIFO is made"
    );
}

struct Tree {
    scratch: Scratch,
    folders: Vec<PathBuf>,
}

impl Drop for Tree {
    fn drop(&mut self) {
        for folder in &self.folders {
            let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
        }
    }
}

/// `built` creates the entries of `row`'s tree in order, then applies the recorded modes of directories,
/// files and FIFOs in reverse order, so an entry takes its mode before the directory that holds it.
fn built(row: &Object) -> Tree {
    let scratch = Scratch::new("readiness-reads");
    let tree = items(member(row, "tree"));
    let mut folders = Vec::new();
    for entry in tree {
        let entry = items(entry);
        let at = scratch.0.join(os(text(&entry[1])));
        match plain(&entry[0]) {
            "dir" => {
                fs::create_dir(&at).expect("the directory is made");
                folders.push(at);
            }
            "file" => fs::write(&at, os(text(&entry[2])).as_bytes()).expect("the file is written"),
            "link" => symlink(os(text(&entry[2])), &at).expect("the link is made"),
            "fifo" => fifo(&at),
            "socket" => drop(UnixListener::bind(&at).expect("the socket is bound")),
            kind => panic!("a tree holds no entry of kind {kind}"),
        }
    }
    for entry in tree.iter().rev().map(items) {
        if matches!(plain(&entry[0]), "dir" | "file" | "fifo") {
            let mode = mode(entry.last().expect("an entry ends with its mode"));
            fs::set_permissions(
                scratch.0.join(os(text(&entry[1]))),
                fs::Permissions::from_mode(mode),
            )
            .expect("the mode is set");
        }
    }
    Tree { scratch, folders }
}

fn refusal(refusal: Refusal) -> Value {
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    object([("refusal", Value::String(refusal.sentence().clone()))])
}

fn bytes_or_null(data: Option<Vec<u8>>) -> Value {
    data.map_or(Value::Null, |data| decoded(&data))
}

/// `called` returns the result of the function `row` names on `root`, in the shape of the row's
/// `expected` member. The walk and `runbook_walked` call `before` ahead of each open.
fn called(row: &'static Object, root: &Path, before: &dyn Fn(&Path)) -> Value {
    let limit = row.get("limit").map_or(INPUT_LIMIT, |limit| match limit {
        Value::Integer(limit) => limit.to_string().parse().expect("a limit fits a u64"),
        other => panic!("a limit is an integer, not {other:?}"),
    });
    let path = || text(member(row, "path"));
    let value = |value| object([("value", value)]);
    match plain(member(row, "function")) {
        "open_beneath" => match walked(root, path(), before, &File::metadata) {
            Ok(Reached::Opened(mut file, at)) => {
                let mut data = Vec::new();
                file.read_to_end(&mut data).expect("the opened file reads");
                object([
                    ("outcome", Value::String(Text::from("Opened"))),
                    ("path", Value::String(Text::from_os(at.as_os_str()))),
                    ("bytes", decoded(&data)),
                ])
            }
            Ok(Reached::Absent) => object([("outcome", Value::String(Text::from("Absent")))]),
            Ok(Reached::Other) => object([("outcome", Value::String(Text::from("Other")))]),
            Err(fault) => panic!("the walk of {} faults: {fault}", name_of(row)),
        },
        "optional_file" => optional_file(root, plain(member(row, "path")), limit)
            .map_or_else(refusal, |data| value(bytes_or_null(data))),
        "pinned_files" => {
            let pins: Vec<_> = items(member(row, "pins"))
                .iter()
                .map(|pin| match items(pin) {
                    [key, path, gate] => (
                        plain(key),
                        plain(path),
                        (*gate != Value::Null).then(|| plain(gate)),
                    ),
                    other => panic!("a pin is a key, a path and a gate, not {other:?}"),
                })
                .collect();
            pinned_files(root, &pins, limit).map_or_else(refusal, |files| {
                value(Value::Array(
                    files
                        .into_iter()
                        .map(|(key, data)| {
                            Value::Array(vec![Value::String(Text::from(key)), bytes_or_null(data)])
                        })
                        .collect(),
                ))
            })
        }
        "runbook_file" => {
            let name = text(member(row, "runbook"));
            runbook_walked(name, path(), root, limit, before).map_or_else(
                refusal,
                |(data, read)| {
                    value(Value::Array(vec![
                        decoded(&data),
                        Value::String(Text::from(read)),
                    ]))
                },
            )
        }
        "readme_text" => readme_text(root, limit).map_or_else(refusal, |read| {
            value(read.map_or(Value::Null, |read| Value::String(Text::from(read))))
        }),
        function => panic!("no function {function}"),
    }
}

/// `rooted` replaces `{root}` with `root` in every string value and keeps each object key.
fn rooted(value: &Value, root: &Text) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(&Text::from("{root}"), root)),
        Value::Array(items) => Value::Array(items.iter().map(|item| rooted(item, root)).collect()),
        Value::Object(object) => {
            let mut rooted_object = Object::new();
            for (key, item) in object.iter() {
                rooted_object.insert(key.clone(), rooted(item, root));
            }
            Value::Object(rooted_object)
        }
        other => other.clone(),
    }
}

/// For ` is no UTF-8 text: `, `stated` takes `<n>` from `in position <n>:` in `recorded` and expects
/// `found` to equal `the bytes are not UTF-8 from byte <n>`. For ` is unreadable: `, it expects `found`
/// to equal `<reason>` of `[Errno <code>] <reason>: '<path>'`.
fn stated(marker: &str, recorded: &str, found: &str) {
    if marker == " is no UTF-8 text: " {
        let (_, rest) = recorded
            .split_once(" in position ")
            .expect("the codec names the position");
        let (offset, _) = rest.split_once(':').expect("a colon ends the position");
        assert_eq!(found, format!("the bytes are not UTF-8 from byte {offset}"));
    } else {
        let (_, rest) = recorded
            .split_once("] ")
            .expect("the error names its number");
        let (reason, _) = rest.split_once(": '").expect("the error names its path");
        assert_eq!(found, reason);
    }
}

fn held(found: &Value, expected: &Value, name: &str) {
    let sentence = |value: &Value| match value {
        Value::Object(object) => object
            .get("refusal")
            .map(|sentence| plain(sentence).to_owned()),
        _ => None,
    };
    if let (Some(found_sentence), Some(recorded)) = (sentence(found), sentence(expected)) {
        for marker in [" is no UTF-8 text: ", " is unreadable: "] {
            if let Some((head, tail)) = recorded.split_once(marker) {
                let (found_head, found_tail) = found_sentence
                    .split_once(marker)
                    .unwrap_or_else(|| panic!("{name}: {found_sentence:?} holds {marker:?}"));
                assert_eq!(found_head, head, "{name}");
                stated(marker, tail, found_tail);
                return;
            }
        }
    }
    assert_eq!(found, expected, "{name}");
}

/// `swapped` runs `row` with a hook that replaces `swap.folder` with a symlink to `swap.to` before the
/// first open whose name matches the folder's or the file's. When `swap.every` is `true`, the hook puts
/// the symlink in place before each matching open and the directory back before each other open and
/// after the call.
fn swapped(row: &'static Object, root: &Path, swap: &Object) -> Value {
    let folder = root.join(os(text(member(swap, "folder"))));
    let original = root.join("original");
    let elsewhere = root.join(os(text(member(swap, "to"))));
    let every = *member(swap, "every") == Value::Bool(true);
    let path = PathBuf::from(os(text(member(row, "path"))));
    let names = [folder.file_name(), path.file_name()].map(|name| name.expect("a name"));
    let linked = Cell::new(false);
    let link = |put: bool| {
        let is_link = fs::symlink_metadata(&folder).is_ok_and(|info| info.file_type().is_symlink());
        if put && !is_link {
            fs::rename(&folder, &original).expect("the directory moves");
            symlink(&elsewhere, &folder).expect("the link is made");
            linked.set(true);
        } else if !put && is_link && every {
            fs::remove_file(&folder).expect("the link is removed");
            fs::rename(&original, &folder).expect("the directory moves back");
        }
    };
    let before = |name: &Path| {
        if every || !linked.get() {
            link(name.file_name().is_some_and(|name| names.contains(&name)));
        }
    };
    let found = called(row, root, &before);
    link(false);
    assert!(linked.get(), "{}: the link was put in place", name_of(row));
    found
}

/// `found_and_expected` returns the result from the row's tree first and its recorded result with
/// `{root}` expanded second. When the effective user is 0 and `permission` is `true`, the recorded result
/// is the control's.
fn found_and_expected(row: &'static Object) -> (Value, Value) {
    let tree = built(row);
    let root = row.get("root").map_or_else(
        || tree.scratch.0.clone(),
        |root| tree.scratch.0.join(os(text(root))),
    );
    let found = match row.get("swap") {
        Some(swap) => swapped(row, &root, members(swap)),
        None => called(row, &root, &|_| {}),
    };
    let recorded = if privileged() && row.get("permission") == Some(&Value::Bool(true)) {
        member(named(plain(member(row, "control"))), "expected")
    } else {
        member(row, "expected")
    };
    (found, rooted(recorded, &Text::from_os(root.as_os_str())))
}

fn checked(case: &str) {
    let rows: Vec<_> = rows()
        .iter()
        .map(members)
        .filter(|row| plain(member(row, "case")) == case)
        .collect();
    assert!(!rows.is_empty(), "the rows of {case}");
    for row in rows {
        let (found, expected) = found_and_expected(row);
        held(&found, &expected, name_of(row));
        if let Some(control) = row.get("control") {
            let control = named(plain(control));
            assert_ne!(
                member(control, "expected"),
                member(row, "expected"),
                "{} differs from its control",
                name_of(row)
            );
            let (found, expected) = found_and_expected(control);
            held(&found, &expected, name_of(control));
        }
    }
}

#[test]
fn every_row_names_a_case_and_every_case_has_rows() {
    for row in rows().iter().map(members) {
        let case = plain(member(row, "case"));
        assert!(CASES.contains(&case), "{}: {case}", name_of(row));
    }
    for case in CASES {
        assert!(
            rows()
                .iter()
                .any(|row| plain(member(members(row), "case")) == case),
            "{case} has rows"
        );
    }
}

#[test]
fn the_recording_names_its_commit_and_interpreter() {
    let recorded = members(
        DOCUMENT
            .get("recorded")
            .expect("the document holds recorded"),
    );
    let commit = plain(member(recorded, "commit"));
    assert_eq!(commit.len(), 40, "{commit}");
    assert!(
        commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
        "{commit}"
    );
    assert_eq!(plain(member(recorded, "python")), "3.9.25");
    assert!(plain(member(recorded, "command")).starts_with("python3 -I -B - "));
}

#[test]
fn a_runbook_or_optional_file_over_the_input_limit_is_refused_before_its_read() {
    checked("a_runbook_or_optional_file_over_the_input_limit_is_refused_before_its_read");
}

#[test]
fn an_optional_pinned_file_reads_absent_only_when_no_entry_stands_at_its_path() {
    checked("an_optional_pinned_file_reads_absent_only_when_no_entry_stands_at_its_path");
}

#[test]
fn a_runbook_whose_directory_becomes_a_link_as_it_is_opened_is_refused() {
    checked("a_runbook_whose_directory_becomes_a_link_as_it_is_opened_is_refused");
}

#[test]
fn a_runbook_directory_that_is_a_link_at_every_read_but_the_path_resolution_is_refused() {
    checked("a_runbook_directory_that_is_a_link_at_every_read_but_the_path_resolution_is_refused");
}

#[test]
fn a_runbook_file_is_named_in_its_own_spelling_inside_the_runbook_directory() {
    checked("a_runbook_file_is_named_in_its_own_spelling_inside_the_runbook_directory");
}

#[test]
fn each_state_of_a_root_reads_as_the_walk_finds_it() {
    checked("each_state_of_a_root_reads_as_the_walk_finds_it");
}

#[test]
fn each_state_of_a_middle_component_reads_as_the_walk_finds_it() {
    checked("each_state_of_a_middle_component_reads_as_the_walk_finds_it");
}

/// An absent last component is `Absent`; a link to a file, a dangling link, a directory, a FIFO, a
/// socket and a file without read permission are `Other`, the FIFO with no wait for a writer.
#[test]
fn each_state_of_a_last_component_reads_as_the_walk_finds_it() {
    checked("each_state_of_a_last_component_reads_as_the_walk_finds_it");
}

#[test]
fn an_empty_dot_or_dot_dot_component_is_other() {
    checked("an_empty_dot_or_dot_dot_component_is_other");
}

/// A component with a NUL byte, a surrogate that [`Text::to_os`] gives no encoding for or a name over
/// 255 bytes is `Other`, and `Absent` where the root or a component ahead of it is absent; U+DC80 names
/// the file whose name holds byte 0x80.
#[test]
fn a_component_is_encoded_at_its_own_open() {
    checked("a_component_is_encoded_at_its_own_open");
}

#[test]
fn each_refusal_fires_beside_its_control() {
    checked("each_refusal_fires_beside_its_control");
}

#[test]
fn an_absent_always_pinned_file_is_refused_as_unreadable() {
    checked("an_absent_always_pinned_file_is_refused_as_unreadable");
}

#[test]
fn the_kept_behaviors_stand_as_the_script_has_them() {
    checked("the_kept_behaviors_stand_as_the_script_has_them");
}

/// A failed status read of the opened file is a fault that names the joined path.
#[test]
fn a_failed_status_of_the_opened_file_is_a_fault() {
    let row = named("base");
    let tree = built(row);
    let root = &tree.scratch.0;
    let failed = walked(root, &Text::from("a/f"), &|_| {}, &|_| {
        Err(io::Error::from_raw_os_error(libc::EIO))
    });
    let fault = failed.expect_err("the walk faults");
    assert_eq!(fault.kind(), Kind::Fault);
    assert_eq!(
        fault.sentence(),
        &text!(
            Text::from_os(root.join("a/f").as_os_str()).repr(),
            " has no status to read: Input/output error"
        )
    );
    let read = walked(root, &Text::from("a/f"), &|_| {}, &File::metadata);
    assert!(
        matches!(read, Ok(Reached::Opened(..))),
        "the control reads: {read:?}"
    );
}
