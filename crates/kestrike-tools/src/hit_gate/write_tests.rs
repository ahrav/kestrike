//! Each case builds one `write_recorded.json` row's tree in its own scratch directory, sets each
//! directory, file and FIFO mode, and calls `write_receipt` in a thread that uses the row's umask and
//! working directory in a private file system context. The case compares the full refusal sentence,
//! fault sentence, or written mode against the row's expected value, and the tree after the call against
//! the row's tree, with `{dir}` standing for the scratch directory.

use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::{staged, write_receipt};
use crate::fixtures::fits;
use crate::hit_gate::run_support::as_object as object;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::paths::tests::{Scratch, names_in};
use crate::plants::files::strerror;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("write_recorded.json")).expect("the recorded file is JSON")
});

fn row(name: &str) -> &'static Object {
    let rows = object(&RECORDED).get("rows").expect("the file holds rows");
    object(
        object(rows)
            .get(name)
            .unwrap_or_else(|| panic!("the row {name} is recorded")),
    )
}

fn member<'r>(row: &'r Object, key: &str) -> &'r Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds {key}"))
}

fn text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        Value::Null => None,
        other => panic!("a string or null, not {other:?}"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn number(value: &Value) -> Option<u32> {
    match value {
        Value::Integer(number) => Some(number.to_string().parse().expect("a 32-bit number")),
        Value::Null => None,
        other => panic!("an integer or null, not {other:?}"),
    }
}

/// `placed` replaces each `{dir}` in `recorded`'s bytes with `top`'s path bytes.
fn placed(recorded: &Text, top: &Path) -> OsString {
    let bytes = recorded.to_os().expect("the text encodes").into_vec();
    let mut out = Vec::new();
    let mut rest = &bytes[..];
    while let Some(at) = rest.windows(5).position(|window| window == b"{dir}") {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(top.as_os_str().as_bytes());
        rest = &rest[at + 5..];
    }
    out.extend_from_slice(rest);
    OsString::from_vec(out)
}

fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .expect("the directory is made");
}

fn file(path: &Path, text: &[u8], mode: u32) {
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    made.write_all(text).expect("the file is written");
    made.set_permissions(Permissions::from_mode(mode))
        .expect("the file takes its mode");
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `name` is a NUL-terminated path that lives across the call, which reads it alone.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "the FIFO is made: {}", io::Error::last_os_error());
    fs::set_permissions(path, Permissions::from_mode(0o600)).expect("the FIFO takes its mode");
}

/// `build` processes `steps` in array order. Each step creates, below `top`, a directory, a file with
/// its text and mode, a symbolic link with its target, or a FIFO.
fn build(top: &Path, steps: &Value) {
    for step in array(steps) {
        let step = array(step);
        let at = |index: usize| placed(text(&step[index]).expect("a text"), top);
        let path = top.join(at(1));
        match text(&step[0]).expect("a kind").to_string().as_str() {
            "dir" => directory(&path),
            "file" => {
                let mode = step.get(3).and_then(number).unwrap_or(0o600);
                file(&path, at(2).as_bytes(), mode);
            }
            "link" => symlink(at(2), &path).expect("the link is made"),
            "fifo" => fifo(&path),
            other => panic!("a step of kind {other}"),
        }
    }
}

/// `Entry` holds a scratch-relative path, the entry kind, and a file's text or a link's target.
type Entry = (Text, &'static str, Option<Text>);

/// `tree` returns sorted entries below `top`, recording symlinks by target and descending only into
/// directories.
fn tree(top: &Path) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(below) = pending.pop() {
        for entry in fs::read_dir(top.join(&below)).expect("the directory lists") {
            let name = below.join(entry.expect("the entry lists").file_name());
            let path = top.join(&name);
            let kind = fs::symlink_metadata(&path)
                .expect("the entry stats")
                .file_type();
            let (kind, detail) = if kind.is_symlink() {
                let target = fs::read_link(&path).expect("the link reads");
                ("link", Some(Text::from_os(target.as_os_str())))
            } else if kind.is_dir() {
                pending.push(name.clone());
                ("dir", None)
            } else if kind.is_fifo() {
                ("fifo", None)
            } else {
                let bytes = fs::read(&path).expect("the file reads");
                ("file", Some(Text::from_os(OsStr::from_bytes(&bytes))))
            };
            found.push((Text::from_os(name.as_os_str()), kind, detail));
        }
    }
    found.sort();
    found
}

/// `recorded_tree` returns `row`'s sorted `after` entries and replaces each `{dir}` in link targets
/// with `top`'s path bytes.
fn recorded_tree(row: &Object, top: &Path) -> Vec<Entry> {
    let mut found: Vec<Entry> = array(member(row, "after"))
        .iter()
        .map(|entry| {
            let entry = array(entry);
            let name = text(&entry[0]).expect("a name").clone();
            let (kind, detail) = match text(&entry[1]).expect("a kind").to_string().as_str() {
                "link" => {
                    let target = placed(text(&entry[2]).expect("a target"), top);
                    ("link", Some(Text::from_os(&target)))
                }
                "file" => ("file", text(&entry[2]).cloned()),
                "dir" => ("dir", None),
                "fifo" => ("fifo", None),
                other => panic!("an entry of kind {other}"),
            };
            (name, kind, detail)
        })
        .collect();
    found.sort();
    found
}

/// `alone` gives the calling thread a file system context of its own, sets that context's umask to
/// `mask` and, where `cwd` names a directory, its working directory, so the process's umask and working
/// directory stay as they are.
fn alone(mask: u32, cwd: Option<&Path>) {
    // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds its own umask
    // and working directory.
    let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
    assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
    // SAFETY: `umask` takes no pointer and sets the mask of the context that `unshare` gave this thread.
    unsafe { libc::umask(mask) };
    if let Some(cwd) = cwd {
        std::env::set_current_dir(cwd).expect("the thread enters its directory");
    }
}

/// `Called::before` records the scratch tree before `write_receipt`. On success, `Called::mode` holds
/// the receipt's mode masked with `0o7777`.
struct Called {
    scratch: Scratch,
    argument: OsString,
    before: Vec<Entry>,
    outcome: Result<(), Refusal>,
    mode: Option<u32>,
}

fn call(name: &str) -> Called {
    let row = row(name);
    let scratch = Scratch::new("write");
    let top = scratch.0.clone();
    assert!(
        top.as_os_str()
            .as_bytes()
            .iter()
            .all(|byte| byte.is_ascii() && !b"'\"\\".contains(byte)),
        "the scratch root {} writes as itself between quotes",
        top.display()
    );
    build(&top, member(row, "steps"));
    let before = tree(&top);
    let argument = placed(text(member(row, "argument")).expect("an argument"), &top);
    let written = text(member(row, "text")).expect("a text").to_string();
    let mask = number(member(row, "mask")).expect("a mask");
    let cwd = text(member(row, "cwd")).map(|cwd| top.join(placed(cwd, &top)));
    let given = argument.clone();
    let (outcome, mode) = std::thread::spawn(move || {
        alone(mask, cwd.as_deref());
        let outcome = write_receipt(Path::new(&given), &written);
        let mode = outcome.is_ok().then(|| {
            let folded: PathBuf = Path::new(&given).components().collect();
            let found = fs::symlink_metadata(folded).expect("the receipt stats");
            found.permissions().mode() & 0o7777
        });
        (outcome, mode)
    })
    .join()
    .expect("the thread ends");
    Called {
        scratch,
        argument,
        before,
        outcome,
        mode,
    }
}

fn faulted(argument: &OsStr, step: &str, error: &str) -> String {
    let given = Text::from_os(argument).repr();
    format!("--output {given} is not written: {step}: {error}")
}

/// `agrees` calls the row `name` and asserts the row's outcome: the refusal's whole sentence with the
/// tree as it stood before the call, the sentence of a fault at `step` with the row's system text, or
/// the recorded mode; and in each case the row's tree after the call.
fn agrees(name: &str, step: Option<&str>) -> Called {
    let row = row(name);
    let called = call(name);
    let top = &called.scratch.0;
    let dir = top.to_str().expect("the scratch root is ASCII");
    let sentence = text(member(row, "sentence"));
    let raised = member(row, "raised");
    match (sentence, raised, number(member(row, "mode"))) {
        (Some(sentence), Value::Null, None) => {
            assert_eq!(step, None, "{name}: a refusal names no step");
            let refusal = called.outcome.as_ref().expect_err(name);
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            let expected = sentence.to_string().replace("{dir}", dir);
            assert_eq!(refusal.sentence().to_string(), expected, "{name}");
            assert_eq!(
                tree(top),
                called.before,
                "{name}: the refusal leaves the tree"
            );
        }
        (None, Value::Array(raised), None) => {
            let refusal = called.outcome.as_ref().expect_err(name);
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
            let error = text(&raised[2]).expect("the system's text").to_string();
            let step = step.expect("a fault's step");
            let expected = faulted(&called.argument, step, &error);
            assert_eq!(refusal.sentence().to_string(), expected, "{name}");
        }
        (None, Value::Null, Some(mode)) => {
            assert_eq!(step, None, "{name}: a write names no step");
            assert_eq!(called.outcome, Ok(()), "{name}");
            assert_eq!(called.mode, Some(mode), "{name}");
        }
        other => panic!("the row {name} records one outcome, not {other:?}"),
    }
    assert_eq!(tree(top), recorded_tree(row, top), "{name}: the tree after");
    called
}

/// `creates` asserts the row's recorded outcome and that the tree after the call differs from the tree
/// before it: the control arm of a refusal's unchanged tree.
fn creates(name: &str) {
    let called = agrees(name, None);
    assert_ne!(
        tree(&called.scratch.0),
        called.before,
        "{name}: the call writes a file"
    );
}

/// The control row isolates the `..` step as the cause of each refusal: the same tree accepts the
/// receipt at a path without the step.
#[test]
fn a_receipt_whose_path_holds_a_parent_step_is_refused_before_anything_is_created() {
    for name in [
        "parent_step_absolute_through_link",
        "parent_step_relative_through_link",
        "parent_step_absolute",
        "parent_step_from_the_child",
    ] {
        agrees(name, None);
    }
    creates("parent_step_control");
}

/// `beside` asserts that `names` holds the receipt and one sibling under the receipt's prefix, the
/// listing that shows the sibling stood when a later step failed.
fn beside(names: &[String]) {
    let [first, second] = names else {
        panic!("the receipt and one sibling: {names:?}");
    };
    assert!(first.starts_with(".report.json."), "{names:?}");
    assert_eq!(second, "report.json");
}

/// When `staged` attempts the rename, the sibling stands beside the receipt under a name that starts
/// with `.report.json.`, so the listing after each failed step shows that its removal ran.
#[test]
fn a_failed_sync_or_rename_leaves_the_earlier_receipt_and_no_staged_file() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("report.json");
    let given = Text::from_os(path.as_os_str()).repr();
    write_receipt(&path, "first\n").expect("the first receipt is written");
    let failed = |what: &str| io::Error::other(format!("the {what} failed"));
    let rename = |from: &Path, to: &Path| fs::rename(from, to);
    let mut at_sync = Vec::new();
    let sync = staged(
        &given,
        &path,
        "second\n",
        fits,
        |_: &File| {
            at_sync = names_in(&scratch.0);
            Err(failed("sync"))
        },
        rename,
    );
    let expected = faulted(path.as_os_str(), "the sync", "the sync failed");
    assert_eq!(
        sync.map_err(|refusal| refusal.sentence().to_string()),
        Err(expected)
    );
    beside(&at_sync);
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read_to_string(&path).expect("reads"), "first\n");
    let mut seen = Vec::new();
    let refuse = |from: &Path, _: &Path| {
        let source = from
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        seen.push((names_in(&scratch.0), source));
        Err(failed("rename"))
    };
    let renamed = staged(&given, &path, "second\n", fits, File::sync_all, refuse);
    let expected = faulted(path.as_os_str(), "the rename", "the rename failed");
    assert_eq!(
        renamed.map_err(|refusal| refusal.sentence().to_string()),
        Err(expected)
    );
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read_to_string(&path).expect("reads"), "first\n");
    let [(staged_names, source)] = &seen[..] else {
        panic!("one rename is attempted: {seen:?}");
    };
    let mut expected = vec![source.clone(), "report.json".to_owned()];
    expected.sort();
    assert_eq!(staged_names, &expected);
    assert!(source.starts_with(".report.json."), "{source}");
    write_receipt(&path, "third\n").expect("the third receipt is written");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
    assert_eq!(fs::read_to_string(&path).expect("reads"), "third\n");
}

/// When the path contains both a `..` step and a link at the receipt's directory, the parent-step
/// check determines the refusal; a link above the directory is part of the location the caller names.
#[test]
fn a_link_at_the_outputs_directory_is_refused_and_a_link_above_it_is_followed() {
    agrees("link_at_the_directory", None);
    agrees("link_at_the_directory_parent_step", None);
    creates("link_above_the_directory");
}

/// When a path triggers all three checks or just the last two, the writer returns the earliest
/// refusal's sentence. Bypassing the link on the same tree isolates the third refusal.
#[test]
fn each_refusal_fires_ahead_of_the_later_ones() {
    agrees("order_first_of_three", None);
    agrees("order_second_beside_the_third", None);
    agrees("order_third_alone", None);
}

/// The directory check tests the link itself, so the target's existence does not affect the refusal.
#[test]
fn a_link_or_a_dangling_link_at_the_directory_is_refused() {
    agrees("parent_link", None);
    agrees("parent_dangling_link", None);
    agrees("parent_link_with_a_dot_step", None);
    creates("parent_link_control");
}

/// The status check inspects the entry itself, so the writer refuses a link to a regular file and its
/// target keeps its text. The writer replaces the control row's regular file. A trailing slash leaves
/// the link's name as the entry.
#[test]
fn an_entry_other_than_a_regular_file_is_refused_and_left_as_it_is() {
    for name in [
        "entry_link_to_a_file",
        "entry_dangling_link",
        "entry_directory",
        "entry_fifo",
        "entry_link_with_a_trailing_slash",
    ] {
        agrees(name, None);
    }
    creates("entry_regular_control");
}

/// `/` and the empty path, read as `.`, name directories, which the third check refuses.
#[test]
fn the_root_and_the_empty_path_are_refused_as_directories() {
    agrees("entry_root", None);
    agrees("entry_empty", None);
}

#[test]
fn a_receipt_takes_0666_less_the_threads_mask_whatever_it_replaces() {
    for mask in ["022", "002"] {
        for kind in ["created", "replaced", "bare_name"] {
            let name = format!("{kind}_under_{mask}");
            let called = agrees(&name, None);
            let mask = u32::from_str_radix(mask, 8).expect("an octal mask");
            assert_eq!(called.mode, Some(0o666 & !mask), "{name}");
        }
    }
}

#[test]
fn an_absent_directory_is_a_fault_of_the_siblings_create() {
    let called = agrees("parent_absent", Some("the sibling's create"));
    assert_eq!(called.before, Vec::new());
}

/// A file in the directory's place passes the link check and fails the entry's status.
#[test]
fn a_file_in_the_directorys_place_is_a_fault_of_the_entrys_status() {
    agrees("parent_a_file", Some("the entry's status"));
    agrees("parent_below_a_loop", Some("the entry's status"));
}

#[test]
fn a_sibling_an_earlier_run_left_stays() {
    creates("sibling_left_by_an_earlier_run");
}

#[test]
fn an_empty_text_writes_an_empty_file() {
    creates("empty_text");
}

#[test]
fn a_doubled_slash_a_dot_step_and_a_trailing_slash_name_the_same_receipt() {
    creates("doubled_slash");
    creates("dot_step");
    creates("trailing_slash_on_a_free_name");
}

/// A byte outside a UTF-8 sequence names the receipt as it is and stands as `\udcXX` in a sentence.
#[test]
fn an_argument_that_is_no_utf_8_is_written_and_escaped_in_a_sentence() {
    creates("no_utf_8");
    agrees("parent_step_no_utf_8", None);
}

#[test]
fn the_judge_commands_output_over_an_earlier_receipt_takes_the_masked_mode() {
    agrees("judge_output_replaced", None);
}

#[test]
fn the_judge_commands_output_at_a_link_is_refused_and_the_link_kept() {
    agrees("judge_output_link", None);
}

#[test]
fn the_judge_commands_output_in_an_absent_directory_is_a_fault() {
    agrees(
        "judge_output_absent_directory",
        Some("the sibling's create"),
    );
}

#[test]
fn the_judge_commands_output_with_a_parent_step_is_refused() {
    agrees("judge_output_parent_step", None);
}

/// If the length check returns `EFBIG`, `staged` reports a write fault before writing any bytes and
/// removes the sibling; the same call with a check that passes writes the receipt.
#[test]
fn a_text_over_the_file_size_limit_fails_the_write_and_leaves_no_sibling() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("report.json");
    let given = Text::from_os(path.as_os_str()).repr();
    let rename = |from: &Path, to: &Path| fs::rename(from, to);
    let mut at_check = Vec::new();
    let large = |length: usize| {
        assert_eq!(length, "large\n".len(), "the check reads the text's length");
        at_check = names_in(&scratch.0);
        let sibling = scratch
            .0
            .join(at_check.first().expect("the sibling stands"));
        let found = fs::symlink_metadata(sibling).expect("the sibling stats");
        assert_eq!(found.len(), 0, "the check runs ahead of the first byte");
        Err(io::Error::from_raw_os_error(libc::EFBIG))
    };
    let refused = staged(&given, &path, "large\n", large, File::sync_all, rename);
    let error = io::Error::from_raw_os_error(libc::EFBIG);
    let expected = faulted(path.as_os_str(), "the write", &strerror(&error));
    assert_eq!(
        refused.map_err(|refusal| refusal.sentence().to_string()),
        Err(expected)
    );
    assert_eq!(at_check.len(), 1, "{at_check:?}");
    assert!(at_check[0].starts_with(".report.json."), "{at_check:?}");
    assert_eq!(names_in(&scratch.0), Vec::<String>::new());
    let written = staged(&given, &path, "large\n", |_| Ok(()), File::sync_all, rename);
    assert_eq!(written, Ok(()));
    assert_eq!(names_in(&scratch.0), ["report.json"]);
}

/// A rename that removes the sibling before it fails makes the removal fail, and the sentence joins
/// that removal's error behind the rename's.
#[test]
fn a_failed_removal_joins_the_sentence() {
    let scratch = Scratch::new("write");
    let path = scratch.0.join("report.json");
    let given = Text::from_os(path.as_os_str()).repr();
    let mut sibling = PathBuf::new();
    let removing = |from: &Path, _: &Path| {
        sibling = from.to_path_buf();
        fs::remove_file(from).expect("the sibling is removed");
        Err(io::Error::other("the rename failed"))
    };
    let refused = staged(&given, &path, "text\n", fits, File::sync_all, removing);
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let expected = format!(
        "{}; the sibling {} is not removed: {}",
        faulted(path.as_os_str(), "the rename", "the rename failed"),
        Text::from_os(sibling.as_os_str()).repr(),
        strerror(&absent)
    );
    assert_eq!(
        refused.map_err(|refusal| refusal.sentence().to_string()),
        Err(expected)
    );
    assert_eq!(names_in(&scratch.0), Vec::<String>::new());
}
