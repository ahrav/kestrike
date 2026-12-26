//! The cases that `cases!` lists build the trees of their rows of `reads_recorded.json`, one scratch
//! directory for each row, and check the function each row names against the row's recorded outcome,
//! bytes or sentence, where `{root}` denotes the root passed to the function. Each such case checks a row
//! beside its control, where the row names one, and the two recorded results differ.

use std::cell::{Cell, RefCell};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::*;
use crate::genmc::case::tests::socket_at;
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::string as string_of;
use crate::measurement_frame::test_support::{items, members};
use crate::paths::tests::{Scratch, held_beneath};
use crate::python::hexdigest;
use crate::readiness::INPUT_LIMIT;
use crate::readiness::sources::tests::respelled;
use crate::recovery_packages::repeat_support::object;

const RECORDED: &str = include_str!("reads_recorded.json");

/// The longest wait for one call, past which a case opens each FIFO of its tree for writing and fails.
const DEADLINE: Duration = Duration::from_secs(10);

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is an object with distinct keys, not {other:?}"),
});

fn plain(value: &Value) -> &str {
    string_of(value)
        .to_str()
        .expect("the text holds no surrogate")
}

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row holds the member {key}"))
}

/// `flagged` returns the Boolean member `key` of `row`, or `absent` where `row` lacks it, and panics on a
/// member of another type, so a mistyped flag fails its row.
fn flagged(row: &Object, key: &str, absent: bool) -> bool {
    match row.get(key) {
        None => absent,
        Some(Value::Bool(flag)) => *flag,
        Some(other) => panic!("the member {key} is a Boolean, not {other:?}"),
    }
}

fn name_of(row: &Object) -> &str {
    plain(member(row, "name"))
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

fn os(string: &Text) -> OsString {
    string.to_os().expect("a recorded name has an encoding")
}

/// `shown` returns the bytes' SHA-256 as `sha256:<hex>` when the row's `digest` is `true`, and their
/// text otherwise.
fn shown(row: &Object, bytes: &[u8]) -> Value {
    if flagged(row, "digest", false) {
        Value::String(Text::from(format!("sha256:{}", hexdigest(bytes))))
    } else {
        Value::String(Text::from_os(OsStr::from_bytes(bytes)))
    }
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count fits a u64"),
        other => panic!("a count is an integer, not {other:?}"),
    }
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
    fifos: Vec<PathBuf>,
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
    built_in(row, Scratch::new("readiness-reads"))
}

fn built_in(row: &Object, scratch: Scratch) -> Tree {
    let tree = items(member(row, "tree"));
    let (mut folders, mut fifos) = (Vec::new(), Vec::new());
    for entry in tree {
        let entry = items(entry);
        let at = scratch.0.join(os(string_of(&entry[1])));
        match plain(&entry[0]) {
            "dir" => {
                fs::create_dir(&at).expect("the directory is made");
                folders.push(at);
            }
            "file" => {
                fs::write(&at, os(string_of(&entry[2])).as_bytes()).expect("the file is written")
            }
            "sized" => {
                let size = usize::try_from(count(&entry[2])).expect("a size fits a usize");
                fs::write(&at, vec![b'x'; size]).expect("the file is written");
            }
            "link" => symlink(os(string_of(&entry[2])), &at).expect("the link is made"),
            "fifo" => {
                fifo(&at);
                fifos.push(at);
            }
            "socket" => socket_at(&at),
            kind => panic!("a tree holds no entry of kind {kind}"),
        }
    }
    for entry in tree.iter().rev().map(items) {
        if matches!(plain(&entry[0]), "dir" | "file" | "sized" | "fifo") {
            let mode = plain(entry.last().expect("an entry ends with its mode"));
            let mode = u32::from_str_radix(mode, 8).expect("a mode is octal");
            fs::set_permissions(
                scratch.0.join(os(string_of(&entry[1]))),
                fs::Permissions::from_mode(mode),
            )
            .expect("the mode is set");
        }
    }
    Tree {
        scratch,
        folders,
        fifos,
    }
}

fn refusal_value(refusal: Refusal) -> Value {
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal}");
    object([("refusal", Value::String(refusal.sentence().clone()))])
}

/// `called` returns the result of the function `row` names on `root`, in the shape of the row's
/// `expected` member. With `walk`, it calls `walk` for `open_beneath` and the private form of
/// `optional_file`, `runbook_file` or `readme_text` with `walk` in place of `open_beneath`; otherwise, the
/// public function.
fn called(row: &'static Object, root: &Path, walk: Option<Walk<'_>>) -> Value {
    let limit = row.get("limit").map_or(INPUT_LIMIT, count);
    let path = || string_of(member(row, "path"));
    let value = |value| object([("value", value)]);
    let bytes_or_null = |data: Option<Vec<u8>>| data.map_or(Value::Null, |data| shown(row, &data));
    match plain(member(row, "function")) {
        "open_beneath" => {
            match walk.map_or_else(|| open_beneath(root, path()), |walk| walk(root, path())) {
                Ok(Reached::Opened(mut file, at)) => {
                    let mut data = Vec::new();
                    file.read_to_end(&mut data).expect("the opened file reads");
                    let outcome = Value::String(Text::from("Opened"));
                    let at = Value::String(Text::from_os(at.as_os_str()));
                    if flagged(row, "bytes", true) {
                        object([
                            ("outcome", outcome),
                            ("path", at),
                            ("bytes", shown(row, &data)),
                        ])
                    } else {
                        object([("outcome", outcome), ("path", at)])
                    }
                }
                Ok(Reached::Absent) => object([("outcome", Value::String(Text::from("Absent")))]),
                Ok(Reached::Other) => object([("outcome", Value::String(Text::from("Other")))]),
                Err(fault) => panic!("the walk of {} faults: {fault}", name_of(row)),
            }
        }
        "optional_file" => walk
            .map_or_else(
                || optional_file(root, plain(member(row, "path")), limit),
                |walk| optional_walked(root, plain(member(row, "path")), limit, walk),
            )
            .map_or_else(refusal_value, |data| value(bytes_or_null(data))),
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
            pinned_files(root, &pins, limit).map_or_else(refusal_value, |files| {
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
            let name = string_of(member(row, "runbook"));
            walk.map_or_else(
                || runbook_file(name, path(), root, limit),
                |walk| runbook_walked(name, path(), root, limit, walk),
            )
            .map_or_else(refusal_value, |(data, read)| {
                value(Value::Array(vec![
                    shown(row, &data),
                    Value::String(Text::from(read)),
                ]))
            })
        }
        "readme_text" => walk
            .map_or_else(
                || readme_text(root, limit),
                |walk| readme_walked(root, limit, walk),
            )
            .map_or_else(refusal_value, |read| {
                value(read.map_or(Value::Null, |read| Value::String(Text::from(read))))
            }),
        function => panic!("no function {function}"),
    }
}

/// `mapped` gives `value` with `rewrite` applied to every string value; each object key stays.
fn mapped(value: &Value, rewrite: &dyn Fn(&Text) -> Text) -> Value {
    match value {
        Value::String(string) => Value::String(rewrite(string)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| mapped(item, rewrite)).collect())
        }
        Value::Object(object) => {
            let mut mapped_object = Object::new();
            for (key, item) in object.iter() {
                mapped_object.insert(key.clone(), mapped(item, rewrite));
            }
            Value::Object(mapped_object)
        }
        other => other.clone(),
    }
}

/// `replaced` replaces `from` with `to` in every string value and keeps each object key.
fn replaced(value: &Value, from: &Text, to: &Text) -> Value {
    mapped(value, &|string| string.replace(from, to))
}

/// For ` is no UTF-8 text: `, the recorded reason names the offset as `in position <n>:` or, for a
/// sequence of several bytes, `in position <n>-<m>:`, and the crate writes
/// `the bytes are not UTF-8 from byte <n>`.
fn utf8_reason(recorded: &str) -> String {
    let (_, rest) = recorded
        .split_once(" in position ")
        .expect("the codec names the position");
    let (position, _) = rest.split_once(':').expect("a colon ends the position");
    let offset = position
        .split_once('-')
        .map_or(position, |(start, _)| start);
    format!("the bytes are not UTF-8 from byte {offset}")
}

/// For ` is unreadable: `, the recorded reason is `[Errno <code>] <reason>: <path>`, with `<path>` in
/// single or double quotes, and the crate writes `<reason>`. A reason without `] ` stays as recorded.
fn unreadable_reason(recorded: &str) -> String {
    let Some((_, rest)) = recorded.split_once("] ") else {
        return recorded.to_owned();
    };
    let reason = [": '", ": \""]
        .iter()
        .find_map(|quote| rest.split_once(quote))
        .map_or(rest, |(reason, _)| reason);
    reason.to_owned()
}

type Worded = fn(&str) -> String;

/// `STATED` pairs each refusal marker with a function that converts the script's reason after the
/// marker to the crate's wording.
const STATED: [(&str, Worded); 2] = [
    (" is no UTF-8 text: ", utf8_reason),
    (" is unreadable: ", unreadable_reason),
];

/// `marked` splits `sentence` at the first `marker`. A sentence is compared by its bytes, which hold a
/// lone surrogate as well, and an ASCII marker matches only whole code points of those bytes.
fn marked<'a>(sentence: &'a [u8], marker: &str) -> Option<(&'a [u8], &'a [u8])> {
    let at = sentence
        .windows(marker.len())
        .position(|window| window == marker.as_bytes())?;
    Some((&sentence[..at], &sentence[at + marker.len()..]))
}

/// `stated` selects the first marker in [`STATED`] order that occurs in `sentence` and rewrites the
/// reason after that marker's first occurrence in the crate's wording. The head keeps its bytes, a
/// lone surrogate among them, and a sentence with no marker stays as it is.
fn stated(sentence: &Text) -> Text {
    for (marker, worded) in STATED {
        if let Some((head, tail)) = marked(sentence.as_bytes(), marker) {
            let tail = std::str::from_utf8(tail).expect("the recorded reason is UTF-8");
            let mut stated = Text::new();
            stated.push_range(sentence, 0..head.len());
            stated.push_str(marker);
            stated.push_str(&worded(tail));
            return stated;
        }
    }
    sentence.clone()
}

fn held(found: &Value, expected: &Value, name: &str) {
    assert_eq!(found, expected, "{name}");
}

/// `Swap` is a row's `swap`: `folder` becomes a symlink to `elsewhere` before the first open whose name
/// is one of `names`, the folder's and the file's or, where `swap.on` is `"file"`, the file's alone.
/// Where `every` holds, the symlink goes in place before each such open and the directory comes back
/// before each other open and after the call.
struct Swap {
    folder: PathBuf,
    original: PathBuf,
    elsewhere: PathBuf,
    every: bool,
    names: Vec<OsString>,
    linked: Cell<bool>,
}

impl Swap {
    fn of(swap: &Object, root: &Path, file: &OsStr) -> Self {
        let folder = root.join(os(string_of(member(swap, "folder"))));
        let names = match swap.get("on") {
            None => vec![
                folder
                    .file_name()
                    .expect("the folder has a name")
                    .to_owned(),
                file.to_owned(),
            ],
            Some(Value::String(on)) if *on == "file" => vec![file.to_owned()],
            Some(other) => panic!("swap.on is absent or \"file\", not {other:?}"),
        };
        Self {
            folder,
            original: root.join("original"),
            elsewhere: root.join(os(string_of(member(swap, "to")))),
            every: flagged(swap, "every", false),
            names,
            linked: Cell::new(false),
        }
    }

    fn link(&self, put: bool) {
        let is_link =
            fs::symlink_metadata(&self.folder).is_ok_and(|info| info.file_type().is_symlink());
        if put && !is_link {
            fs::rename(&self.folder, &self.original).expect("the directory moves");
            symlink(&self.elsewhere, &self.folder).expect("the link is made");
            self.linked.set(true);
        } else if !put && is_link && self.every {
            fs::remove_file(&self.folder).expect("the link is removed");
            fs::rename(&self.original, &self.folder).expect("the directory moves back");
        }
    }

    fn before(&self, name: &Path) {
        if self.every || !self.linked.get() {
            self.link(
                name.file_name()
                    .is_some_and(|name| self.names.iter().any(|named| named == name)),
            );
        }
    }
}

/// `replace` renames a new file of `bytes` over `leaf` in `leaf`'s directory, so a descriptor open on
/// `leaf` before the rename reads the earlier file.
fn replace(leaf: &Path, bytes: &[u8]) {
    let made = leaf.with_file_name("replacement");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&made)
        .and_then(|mut file| file.write_all(bytes))
        .expect("the replacement is written");
    fs::rename(&made, leaf).expect("the replacement takes the name");
}

/// `hooked` runs `row` through [`walked`] with the steps its members name: `swap` as [`Swap`] states;
/// `grown`, a file of that many bytes renamed over the leaf before the leaf's open; and `replaced`, a
/// file of that text renamed over the leaf at the status read that follows the leaf's open.
fn hooked(row: &'static Object, root: &Path) -> Value {
    let path = row.get("path").map_or_else(
        || PathBuf::from(README),
        |path| PathBuf::from(os(string_of(path))),
    );
    let leaf = root.join(&path);
    let file = path.file_name().expect("the path names a file");
    let swap = row
        .get("swap")
        .map(|swap| Swap::of(members(swap), root, file));
    let grown = row
        .get("grown")
        .map(|size| vec![b'x'; usize::try_from(count(size)).expect("a size fits a usize")]);
    let replacement = row.get("replaced").map(|bytes| os(string_of(bytes)));
    let (grew, replaced) = (Cell::new(false), Cell::new(false));
    let before = |name: &Path| {
        if let Some(swap) = &swap {
            swap.before(name);
        }
        if let Some(bytes) = &grown
            && !grew.get()
            && name.file_name() == Some(file)
        {
            replace(&leaf, bytes);
            grew.set(true);
        }
    };
    let status = |opened: &File| {
        if let Some(bytes) = &replacement
            && !replaced.get()
        {
            replace(&leaf, bytes.as_bytes());
            replaced.set(true);
        }
        opened.metadata()
    };
    let walk = |root: &Path, path: &Text| walked(root, path, &before, &status);
    let found = called(row, root, Some(&walk));
    if let Some(swap) = &swap {
        swap.link(false);
        assert!(
            swap.linked.get(),
            "{}: the link was put in place",
            name_of(row)
        );
    }
    assert_eq!(
        grew.get(),
        grown.is_some(),
        "{}: the leaf grew",
        name_of(row)
    );
    assert_eq!(
        replaced.get(),
        replacement.is_some(),
        "{}: the leaf was replaced",
        name_of(row)
    );
    found
}

/// `bounded` runs `row` on its own thread and fails the case where the call runs past [`DEADLINE`],
/// first attempting a nonblocking write-only open of each of `fifos` to release a reader waiting for a
/// writer.
fn bounded(row: &'static Object, root: PathBuf, fifos: &[PathBuf]) -> Value {
    let (sender, receiver) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = sender.send(called(row, &root, None));
    });
    match receiver.recv_timeout(DEADLINE) {
        Ok(found) => {
            worker.join().expect("the call's thread ends");
            found
        }
        Err(RecvTimeoutError::Disconnected) => match worker.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            Ok(()) => panic!("{}: the call's thread sent no result", name_of(row)),
        },
        Err(RecvTimeoutError::Timeout) => {
            for fifo in fifos {
                let _ = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(fifo);
            }
            panic!("{}: the call runs past {DEADLINE:?}", name_of(row));
        }
    }
}

/// `found_and_expected` returns the result from the row's tree first and its recorded result second.
/// For a row without `cwd`, [`stated`] rewords the recorded refusal's reason and then [`respelled`]
/// writes the root for each `{root}` of the recorded result, so a refusal's marker is found in the
/// recorded text alone and the result from the tree is compared as returned. A row with `cwd` and
/// `root` names its root relative to the
/// test's working directory, whose path ends with `cwd`. A row's `spelled` pairs
/// replace a text of the recorded result with the crate's text for it. The recorded `path` of an opened
/// file is compared by the bytes of its encoding. A row's `permission` names a regular file under the
/// root that an open probes after the modes are set: where the probe opens it, as it does for a process
/// that bypasses the modes, the recorded result is the control's. After each call on a scratch tree, no
/// descriptor of the tree stays open.
fn found_and_expected(row: &'static Object) -> (Value, Value) {
    found_and_expected_in(row, built(row))
}

fn found_and_expected_in(row: &'static Object, tree: Tree) -> (Value, Value) {
    flagged(row, "digest", false);
    flagged(row, "bytes", true);
    let root = match (row.get("cwd"), row.get("root")) {
        (Some(cwd), Some(root)) => {
            let here = std::env::current_dir().expect("the test has a working directory");
            assert!(
                here.ends_with(plain(cwd)),
                "{}: the test runs in {cwd:?}",
                name_of(row)
            );
            PathBuf::from(os(string_of(root)))
        }
        (None, Some(root)) => tree.scratch.0.join(os(string_of(root))),
        (_, None) => tree.scratch.0.clone(),
    };
    let found = if ["swap", "grown", "replaced"]
        .iter()
        .any(|key| row.get(key).is_some())
    {
        hooked(row, &root)
    } else {
        bounded(row, root.clone(), &tree.fifos)
    };
    if row.get("cwd").is_none() {
        assert_eq!(
            held_beneath(&tree.scratch.0),
            0,
            "{}: no descriptor of the tree stays open",
            name_of(row)
        );
    }
    let recorded = match row.get("permission") {
        None => member(row, "expected"),
        Some(probe) => match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(root.join(os(string_of(probe))))
        {
            Ok(opened) => {
                assert!(
                    opened.metadata().is_ok_and(|info| info.is_file()),
                    "{}: the probe opens a regular file",
                    name_of(row)
                );
                member(named(plain(member(row, "control"))), "expected")
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                member(row, "expected")
            }
            Err(error) => panic!("{}: the open of {probe:?} fails: {error}", name_of(row)),
        },
    };
    let mut expected = recorded.clone();
    for pair in row.get("spelled").map_or(&[][..], items) {
        let [from, to] = items(pair) else {
            panic!("{}: a spelled pair holds two texts", name_of(row));
        };
        expected = replaced(&expected, string_of(from), string_of(to));
    }
    if let Value::Object(fields) = &mut expected
        && let Some(Value::String(sentence)) = fields.get_mut("refusal")
    {
        *sentence = stated(sentence);
    }
    if row.get("cwd").is_none() {
        let (marker, root) = (Text::from("{root}"), Text::from_os(root.as_os_str()));
        expected = mapped(&expected, &|string| respelled(string, &marker, &root));
    }
    if let Value::Object(fields) = &mut expected
        && let Some(Value::String(at)) = fields.get_mut("path")
    {
        *at = Text::from_os(&os(at));
    }
    (found, expected)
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

/// The `it's` parent puts an apostrophe in the runbook path to exercise the library's choice of quote
/// character. The `PosixPath('x')` parent puts path-literal syntax inside the scratch root's path.
/// When the scratch root contains only printable ASCII other than `"` and `\`, the test checks that
/// the over-limit refusal matches the explicit `PosixPath("…")` form.
#[test]
fn the_rows_replay_under_a_root_with_an_apostrophe_and_under_one_named_as_a_path_literal() {
    const OVER: &str = "a runbook a byte over the limit";
    let outer = Scratch::new("readiness-reads");
    let under = |parent: &str| {
        let parent = outer.0.join(parent);
        match fs::DirBuilder::new().mode(0o700).create(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("{}: {error}", parent.display()),
        }
        Scratch::under(&parent, "readiness-reads")
    };
    for parent in ["it's", "PosixPath('x')"] {
        for name in [OVER, "a runbook at the limit", "base"] {
            let row = named(name);
            let (found, expected) = found_and_expected_in(row, built_in(row, under(parent)));
            held(&found, &expected, name);
        }
    }
    let tree = built_in(named(OVER), under("it's"));
    let root = tree.scratch.0.clone();
    let (found, expected) = found_and_expected_in(named(OVER), tree);
    assert_eq!(found, expected);
    let written = root.to_str().filter(|root| {
        root.bytes()
            .all(|byte| matches!(byte, b' '..=b'~') && !matches!(byte, b'"' | b'\\'))
    });
    if let Some(root) = written {
        let path = format!("{root}/docs/runbooks/failover/hold-device.md");
        let refusal = |quote: char| {
            object([(
                "refusal",
                Value::String(Text::from(format!(
                    "runbook hold-device PosixPath({quote}{path}{quote}) exceeds 13 bytes"
                ))),
            )])
        };
        assert_eq!(found, refusal('"'));
        assert_ne!(expected, refusal('\''));
    }
}

#[test]
fn every_row_names_a_case() {
    for row in rows().iter().map(members) {
        let case = plain(member(row, "case"));
        assert!(CASES.contains(&case), "{}: {case}", name_of(row));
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
    assert!(plain(member(recorded, "command")).starts_with("python3 -I -B -X utf8 - "));
}

/// A failed status read of the opened file is a fault that names the joined path.
#[test]
fn a_failed_status_of_the_opened_file_is_a_fault() {
    let tree = built(named("base"));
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
    assert_eq!(held_beneath(root), 0, "the fault keeps no descriptor");
    let read = walked(root, &Text::from("a/f"), &|_| {}, &File::metadata);
    assert!(
        matches!(read, Ok(Reached::Opened(..))),
        "the control reads: {read:?}"
    );
}

#[test]
fn an_empty_dot_or_dot_dot_component_ends_the_walk_ahead_of_every_open() {
    let tree = built(named("base"));
    let opens = Cell::new(0);
    let counted = |_: &Path| opens.set(opens.get() + 1);
    for path in ["", "/a/f", "a//f", "a/f/", "./a/f", "a/./f", "a/../f"] {
        let read = walked(
            &tree.scratch.0,
            &Text::from(path),
            &counted,
            &File::metadata,
        );
        assert!(matches!(read, Ok(Reached::Other)), "{path:?}: {read:?}");
        assert_eq!(opens.get(), 0, "{path:?}");
    }
    let read = walked(
        &tree.scratch.0,
        &Text::from("a/f"),
        &counted,
        &File::metadata,
    );
    assert!(matches!(read, Ok(Reached::Opened(..))), "{read:?}");
    assert_eq!(opens.get(), 3);
}

#[test]
fn an_interrupted_open_is_made_again() {
    let tree = built(named("base"));
    let calls = Cell::new(0);
    let interrupted_once = || {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Err(io::Error::from_raw_os_error(libc::EINTR))
        } else {
            File::open(tree.scratch.0.join("a/f")).map(OwnedFd::from)
        }
    };
    assert!(opened_retrying(&interrupted_once).is_ok());
    assert_eq!(calls.get(), 2);
    calls.set(0);
    let refused = || {
        calls.set(calls.get() + 1);
        Err(io::Error::from_raw_os_error(libc::ENOTDIR))
    };
    let error = opened_retrying(&refused).expect_err("the open fails");
    assert_eq!(error.raw_os_error(), Some(libc::ENOTDIR));
    assert_eq!(calls.get(), 1);
}

#[test]
fn the_walk_keeps_open_no_descriptor_of_the_tree_but_the_file_it_returns() {
    let tree = built(named("base"));
    let root = &tree.scratch.0;
    let folder = File::open(root.join("a")).expect("the directory opens");
    assert_eq!(
        held_beneath(root),
        1,
        "the count sees an open directory of the tree"
    );
    drop(folder);
    for path in ["b/f", "a/x/f", "a/x", "a"] {
        let read = open_beneath(root, &Text::from(path));
        assert!(
            matches!(read, Ok(Reached::Absent | Reached::Other)),
            "{path}: {read:?}"
        );
        assert_eq!(held_beneath(root), 0, "{path}");
    }
    let refused = optional_file(root, "a", INPUT_LIMIT);
    assert!(refused.is_err(), "a directory is refused");
    assert_eq!(held_beneath(root), 0, "the refusal");
    let read = open_beneath(root, &Text::from("a/f"));
    assert!(matches!(read, Ok(Reached::Opened(..))), "{read:?}");
    assert_eq!(held_beneath(root), 1, "the returned file");
    drop(read);
    assert_eq!(held_beneath(root), 0, "the returned file dropped");
}

#[test]
fn the_walk_returns_the_file_it_opened_after_its_name_is_replaced() {
    let tree = built(named("base"));
    let root = &tree.scratch.0;
    let replaced = Cell::new(false);
    let replacing = |file: &File| {
        replace(&root.join("a/f"), b"other\n");
        replaced.set(true);
        file.metadata()
    };
    let read = walked(root, &Text::from("a/f"), &|_| {}, &replacing);
    assert!(replaced.get(), "the name was replaced");
    let Ok(Reached::Opened(mut file, at)) = read else {
        panic!("the walk opens the file: {read:?}");
    };
    let mut data = Vec::new();
    file.read_to_end(&mut data).expect("the opened file reads");
    assert_eq!(data, b"bytes\n");
    assert_eq!(
        fs::read(&at).expect("the joined path reads"),
        b"other\n",
        "the joined path names the replacement"
    );
}

/// A middle component opens as a directory: where it is a regular file, the walk ends at its open and
/// calls the step with no name below it.
#[test]
fn a_middle_component_that_is_no_directory_ends_the_walk_at_its_own_open() {
    for (row, reached) in [("middle a regular file", &["a"][..]), ("base", &["a", "f"])] {
        let tree = built(named(row));
        let root = &tree.scratch.0;
        let names = RefCell::new(Vec::new());
        let read = walked(
            root,
            &Text::from("a/f"),
            &|name| names.borrow_mut().push(name.to_owned()),
            &File::metadata,
        );
        let names = names.into_inner();
        assert_eq!(names.first(), Some(root), "{row}: the root comes first");
        let below: Vec<PathBuf> = reached.iter().map(PathBuf::from).collect();
        assert_eq!(names[1..], below, "{row}");
        assert_eq!(
            matches!(read, Ok(Reached::Opened(..))),
            row == "base",
            "{row}: {read:?}"
        );
    }
}

/// The walk of a path of 524,288 `a/` parts and a closing `..` returns `Other` within [`DEADLINE`] and
/// calls no step. The case waits [`DEADLINE`] for the answer from the return of `thread::spawn`, so
/// the wait holds the thread's first run as well as its walk.
#[test]
fn a_long_path_is_split_within_the_deadline() {
    let path = Text::from(format!("{}..", "a/".repeat(1 << 19)).as_str());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let steps = Cell::new(0);
        let read = walked(
            Path::new("."),
            &path,
            &|_| steps.set(steps.get() + 1),
            &File::metadata,
        );
        let _ = sender.send((matches!(read, Ok(Reached::Other)), steps.get()));
    });
    assert_eq!(
        receiver
            .recv_timeout(DEADLINE)
            .expect("the walk returns within the deadline"),
        (true, 0)
    );
}

macro_rules! cases {
    ($($(#[$meta:meta])* $name:ident),+ $(,)?) => {
        const CASES: &[&str] = &[$(stringify!($name)),+];
        $(
            $(#[$meta])*
            #[test]
            fn $name() {
                checked(stringify!($name));
            }
        )+
    };
}

cases! {
    a_runbook_or_optional_file_over_the_input_limit_is_refused_before_its_read,
    an_optional_pinned_file_reads_absent_only_when_no_entry_stands_at_its_path,
    a_runbook_whose_directory_becomes_a_link_as_it_is_opened_is_refused,
    a_runbook_directory_that_is_a_link_at_every_read_but_the_path_resolution_is_refused,
    a_runbook_file_is_named_in_its_own_spelling_inside_the_runbook_directory,
    each_state_of_a_root_reads_as_the_walk_finds_it,
    each_state_of_a_middle_component_reads_as_the_walk_finds_it,
    /// An absent last component is `Absent`; a link to a file, a dangling link, a directory, a FIFO, a
    /// socket and a file without read permission are `Other`, the FIFO with no wait for a writer.
    each_state_of_a_last_component_reads_as_the_walk_finds_it,
    an_empty_dot_or_dot_dot_component_is_other,
    /// A component with a NUL byte, a surrogate that [`Text::to_os`] gives no encoding for or a name over
    /// 255 bytes is `Other`, and `Absent` where the root or a component ahead of it is absent; U+DC80 names
    /// the file whose name holds byte 0x80.
    a_component_is_encoded_at_its_own_open,
    each_refusal_fires_beside_its_control,
    an_absent_always_pinned_file_is_refused_as_unreadable,
    the_kept_behaviors_stand_as_the_script_has_them,
    /// Each reader returns the bytes of the file the walk opened where another file takes the leaf's name
    /// after its open.
    each_reader_returns_the_bytes_of_the_file_the_walk_opened,
}

#[test]
fn an_absent_optional_file_and_an_absent_readme_are_recorded_as_reads_that_found_no_file() {
    let scratch = Scratch::new("reads-absent");
    fs::write(scratch.0.join("held.json"), b"{}\n").expect("the file is written");
    let watch = crate::hit_gate::Watch::over(&scratch.0);
    assert_eq!(
        optional_file(&scratch.0, "pins/absent.json", INPUT_LIMIT),
        Ok(None)
    );
    assert_eq!(readme_text(&scratch.0, INPUT_LIMIT), Ok(None));
    let held = optional_file(&scratch.0, "held.json", INPUT_LIMIT);
    assert_eq!(held, Ok(Some(b"{}\n".to_vec())));
    let seen = watch.seen();
    let found: Vec<(&Path, bool)> = seen
        .iter()
        .map(|(path, blob)| (path.as_path(), blob.is_some()))
        .collect();
    let wanted = [
        (Path::new("pins/absent.json"), false),
        (Path::new(README), false),
        (Path::new("held.json"), true),
    ];
    assert_eq!(found, wanted);
}
