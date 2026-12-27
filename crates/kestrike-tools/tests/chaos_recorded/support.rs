//! A recorded document holds what the frozen Python chaos scripts gave on a corpus: for each row
//! the inputs, the arguments, both streams, the exit code and the files the script wrote.
//! [`Document::read`] takes a document only where its head names the pinned commit and Python
//! release, each embedded text hashes to the blob the head names for it, each row names a script at
//! its pinned blob and holds every member, and the row count equals the pinned count.
//!
//! [`Tree::build`] writes a row's inputs into a scratch directory of its own. [`from_checkout`]
//! reads a base file marked `tree`: a path below [`RUNS`] as the commit [`COMMIT`] holds it in the
//! checkout's history, and any other path as the checkout's tree holds it. [`Tree::build`] rejects
//! the file if its blob differs from the blob named in the head. [`Outcome::differs`] compares what
//! a library entry gave with the row: both streams, the exit code and every entry the run created,
//! changed or removed below the tree.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{
    FileTypeExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _, symlink,
};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, PoisonError};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::judges;
use kestrike_tools::python::hexdigest;
use kestrike_tools::red_green::tree::blob_id;
use sha1::Sha1;

use crate::pre_push_checks::push::fresh;
use crate::scratch_support::scratch_root;
use crate::stand_in::{assert_written, install};

/// The commit of `main` whose scripts the recorder ran.
pub const COMMIT: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";

#[test]
fn the_recording_commit_is_present_in_the_checkout_history() {
    let output = Command::new("git")
        .args([
            "--no-replace-objects",
            "merge-base",
            "--is-ancestor",
            COMMIT,
            "HEAD",
        ])
        .current_dir(top())
        .env_clear()
        .envs(GIT)
        .output()
        .expect("git starts for the recording ancestry check");
    assert!(
        output.status.success(),
        "the checkout needs the recording commit {COMMIT} in HEAD's history; git returned {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The Python release the recorder used to run the scripts.
pub const PYTHON: &str = "3.9.25";

/// Each recorded script with its blob at [`COMMIT`].
pub const SCRIPTS: [(&str, &str); 12] = [
    (
        "chaos/tools/validate_contract.py",
        "d25884c62ff4a0389e8f8b58c4a849f9a544354f",
    ),
    (
        "chaos/judges/core/common.py",
        "a7facccc7f455507071019019c40569512ce19d2",
    ),
    (
        "chaos/judges/core/invariant.py",
        "5dda129624c021493096b8c0288b0818a6977de2",
    ),
    (
        "chaos/judges/core/validity.py",
        "e14cb77c58b2e268eae6242e28cec680886a5511",
    ),
    (
        "chaos/judges/ordering/figure.py",
        "07bade2b4c7cc950760561bd3515a360b3a8dcda",
    ),
    (
        "chaos/judges/ordering/records.py",
        "57b9d5b1535fbbc45561646ed023990ab3b0829a",
    ),
    (
        "chaos/judges/ordering/validity.py",
        "27bb80754e2c13f47714b918f47ce4f2a7ef9b75",
    ),
    (
        "chaos/judges/reach/reach.py",
        "29ef8782b531bf05d2af60112feae0cf8a18a853",
    ),
    (
        "chaos/judges/reach/shared.py",
        "a8dd3546ea840851d15ed9838a773baf9f57d0ee",
    ),
    (
        "chaos/judges/reach/validity.py",
        "8200870f6ed1ffdbaecb322b46eacddb291a1048",
    ),
    (
        "chaos/harness/reach.py",
        "d31b82b231dee3c8c5a040b1866f8f6c535ad40c",
    ),
    (
        "chaos/harness/run_scenario.py",
        "350ee72682d28e6dacebbe5c5711c64af4158c4f",
    ),
];

/// The word that stands for a row's tree in its arguments, its streams and its files.
pub const PLACE: &str = "<scratch>";

/// The members every row holds.
const MEMBERS: [&str; 10] = [
    "id", "rule", "tool", "base", "edits", "args", "stdout", "stderr", "exit", "written",
];

/// Each recorded file of this directory with its text and the count of its rows. The files named
/// `*_command_recorded.json` hold rows whose command line starts the script from the tree's top
/// with relative paths.
pub const DOCUMENTS: [(&str, &str, usize); 17] = [
    (
        "neutral_probe_recorded.json",
        include_str!("neutral_probe_recorded.json"),
        66,
    ),
    (
        "neutral_probe_command_recorded.json",
        include_str!("neutral_probe_command_recorded.json"),
        102,
    ),
    (
        "neutral_run_recorded.json",
        include_str!("neutral_run_recorded.json"),
        177,
    ),
    (
        "neutral_run_command_recorded.json",
        include_str!("neutral_run_command_recorded.json"),
        100,
    ),
    (
        "neutral_whole_recorded.json",
        include_str!("neutral_whole_recorded.json"),
        24,
    ),
    (
        "harness_stopper_recorded.json",
        include_str!("harness_stopper_recorded.json"),
        13,
    ),
    (
        "contract_recorded.json",
        include_str!("contract_recorded.json"),
        462,
    ),
    (
        "contract_command_recorded.json",
        include_str!("contract_command_recorded.json"),
        152,
    ),
    (
        "judge_core_invariant_recorded.json",
        include_str!("judge_core_invariant_recorded.json"),
        584,
    ),
    (
        "judge_core_validity_recorded.json",
        include_str!("judge_core_validity_recorded.json"),
        534,
    ),
    (
        "judge_ordering_figure_recorded.json",
        include_str!("judge_ordering_figure_recorded.json"),
        558,
    ),
    (
        "judge_ordering_validity_recorded.json",
        include_str!("judge_ordering_validity_recorded.json"),
        504,
    ),
    (
        "judge_reach_reach_recorded.json",
        include_str!("judge_reach_reach_recorded.json"),
        617,
    ),
    (
        "judge_reach_validity_recorded.json",
        include_str!("judge_reach_validity_recorded.json"),
        521,
    ),
    (
        "judges_command_recorded.json",
        include_str!("judges_command_recorded.json"),
        528,
    ),
    (
        "judges_limit_command_recorded.json",
        include_str!("judges_limit_command_recorded.json"),
        61,
    ),
    (
        "roots_command_recorded.json",
        include_str!("roots_command_recorded.json"),
        22,
    ),
];

/// `document` reads the recorded file `name` of [`DOCUMENTS`] and gives it with its pinned count
/// of rows. It panics with the refusal of [`Document::read`] and for a name outside the list.
pub fn document(name: &'static str) -> (Document, usize) {
    let listed = DOCUMENTS.iter().find(|(listed, _, _)| *listed == name);
    let (_, text, rows) = listed.unwrap_or_else(|| panic!("{name} is no recorded file"));
    let document = Document::read(name, text, *rows).unwrap_or_else(|why| panic!("{why}"));
    (document, *rows)
}

pub fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn string(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => text.to_str(),
        _ => None,
    }
}

pub fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(members) => Some(members),
        _ => None,
    }
}

pub fn array(value: &Value) -> Option<&[Value]> {
    match value {
        Value::Array(items) => Some(items),
        _ => None,
    }
}

/// Panics if `row` lacks `key` or its value is not a string representable as `&str`.
pub fn text_of<'a>(row: &'a Object, key: &str) -> &'a str {
    row.get(key)
        .and_then(string)
        .unwrap_or_else(|| panic!("a row holds its {key} as text"))
}

/// Panics if `row` lacks `key` or its value is not a list.
pub fn items_of<'a>(row: &'a Object, key: &str) -> &'a [Value] {
    row.get(key)
        .and_then(array)
        .unwrap_or_else(|| panic!("a row holds its {key} as a list"))
}

/// One recorded file that [`Document::read`] accepted.
pub struct Document {
    pub name: &'static str,
    value: Object,
}

fn member<'a>(holder: &'a Object, key: &str, what: &str) -> Result<&'a Value, String> {
    holder
        .get(key)
        .ok_or_else(|| format!("{what} lacks its {key}"))
}

fn members<'a>(holder: &'a Object, key: &str, what: &str) -> Result<&'a Object, String> {
    object(member(holder, key, what)?).ok_or_else(|| format!("{what} holds {key} as no object"))
}

fn is_blob(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

impl Document {
    /// `read` parses `text` as the recorded file `name` and checks it against `rows`, the pinned
    /// count of its rows. For ledger, project, approval policy and fence receipt inputs stored by
    /// blob ID, it checks the source path and the ID of the bytes at [`COMMIT`] before decoding them.
    ///
    /// # Errors
    ///
    /// `read` returns the first error it encounters. It requires `text` to parse as a JSON object
    /// and the `recorded` keys to appear in order: `commit`, `python`, `command`, `blobs`.
    /// `read` requires `commit` to equal `COMMIT`, `python` to equal `PYTHON`, and `command` to
    /// start with `python3 -I -B record.py `. Each `blobs` value must be a string of exactly 40
    /// lowercase hexadecimal digits. Each embedded text must hash to the blob `blobs` names for
    /// its `from` path, and `blobs` must name each `tree` file of a base. Each row must hold every
    /// member of [`MEMBERS`], an id of its own, a base of the document and a script of
    /// [`SCRIPTS`] at the pinned blob. The row count must equal `rows` and be above zero.
    pub fn read(name: &'static str, text: &str, rows: usize) -> Result<Self, String> {
        let parsed = json::parse_unique(text).map_err(|error| format!("{name}: {error:?}"))?;
        let Value::Object(mut value) = parsed else {
            return Err(format!("{name} is no JSON object"));
        };
        if let Some(Value::Object(texts)) = value.get_mut("texts") {
            for key in [
                "ledger",
                "chaos/project.yaml",
                "chaos/approval-policy.md",
                "chaos/receipts/fences/ks-fleet-compute-is-unreachable.json",
                "chaos/receipts/fences/ks-fleet-object-storage-is-unreachable.json",
                "chaos/receipts/fences/ks-no-new-paid-resource.json",
                "chaos/receipts/fences/ks-no-workflow-file-push.json",
                "chaos/receipts/fences/ks-run-keeps-earlier-runs.json",
            ] {
                let Some(Value::Object(held)) = texts.get_mut(key) else {
                    continue;
                };
                let Some(blob) = held.get("blob").and_then(string) else {
                    continue;
                };
                let path = if key == "ledger" {
                    "chaos/ledger.json"
                } else {
                    key
                };
                if held.get("from").and_then(string) != Some(path) {
                    return Err(format!("{name}: the blob for {key} must come from {path}"));
                }
                let output = Command::new("git")
                    .args(["--no-replace-objects", "show", &format!("{COMMIT}:{path}")])
                    .current_dir(top())
                    .output()
                    .map_err(|error| error.to_string())?;
                if !output.status.success() || blob_id::<Sha1>(&output.stdout) != blob {
                    return Err(format!("{name}: {path} at {COMMIT} does not supply {blob}"));
                }
                let source = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
                held.insert("text", Value::String(source.into()));
            }
        }
        let document = Self { name, value };
        document.checked(rows)?;
        Ok(document)
    }

    fn checked(&self, rows: usize) -> Result<(), String> {
        let name = self.name;
        let head = members(&self.value, "recorded", name)?;
        let keys: Vec<&str> = head.iter().filter_map(|(key, _)| key.to_str()).collect();
        if keys != ["commit", "python", "command", "blobs"] {
            return Err(format!("{name}: the head holds {keys:?}"));
        }
        let said = |key: &str| member(head, key, name).map(|value| string(value).unwrap_or(""));
        if said("commit")? != COMMIT {
            return Err(format!("{name} names the commit {}", said("commit")?));
        }
        if said("python")? != PYTHON {
            return Err(format!("{name} names Python {}", said("python")?));
        }
        let recorder = if name.starts_with("neutral_") {
            "python3 -I -B neutral.py "
        } else {
            "python3 -I -B record.py "
        };
        if !said("command")?.starts_with(recorder) {
            return Err(format!("{name} names the recorder {}", said("command")?));
        }
        let blobs = members(head, "blobs", name)?;
        for (path, blob) in blobs.iter() {
            if !string(blob).is_some_and(is_blob) {
                return Err(format!("{name}: {path} has no blob of 40 digits"));
            }
        }
        let blob_of = |path: &str| blobs.get(path).and_then(string);
        let texts = members(&self.value, "texts", name)?;
        for (key, held) in texts.iter() {
            let held =
                object(held).ok_or_else(|| format!("{name}: the text {key} is no object"))?;
            let from = string(member(held, "from", name)?).unwrap_or("");
            let text = string(member(held, "text", name)?)
                .ok_or_else(|| format!("{name}: the text {key} is no text"))?;
            if blob_of(from) != Some(blob_id::<Sha1>(text.as_bytes()).as_str()) {
                return Err(format!("{name}: the text {key} is not the blob of {from}"));
            }
        }
        let bases = members(&self.value, "bases", name)?;
        for (key, base) in bases.iter() {
            let base =
                object(base).ok_or_else(|| format!("{name}: the base {key} is no object"))?;
            for file in array(member(base, "files", name)?).unwrap_or_default() {
                let file = object(file).ok_or_else(|| format!("{name}: a file of {key}"))?;
                let named = file.get("use").and_then(string);
                if named.is_some_and(|text| texts.get(text).is_none()) {
                    return Err(format!("{name}: the base {key} uses an absent text"));
                }
                let tree = file.get("tree").and_then(string);
                if tree.is_some_and(|path| blob_of(path).is_none()) {
                    return Err(format!("{name}: the base {key} reads a file with no blob"));
                }
            }
        }
        let listed = array(member(&self.value, "rows", name)?)
            .ok_or_else(|| format!("{name}: rows is no list"))?;
        let mut ids = BTreeSet::new();
        for row in listed {
            let row = object(row).ok_or_else(|| format!("{name}: a row is no object"))?;
            let id = row.get("id").and_then(string).unwrap_or("?");
            let what = format!("{name}: the row {id}");
            for key in MEMBERS {
                member(row, key, &what)?;
            }
            if !ids.insert(id) {
                return Err(format!("{what} stands twice"));
            }
            let tool = text_of(row, "tool");
            let pinned = SCRIPTS.iter().find(|(path, _)| *path == tool);
            if pinned.map(|(_, blob)| *blob) != blob_of(tool) || pinned.is_none() {
                return Err(format!("{what} names {tool} at another blob"));
            }
            if bases.get(text_of(row, "base")).is_none() {
                return Err(format!("{what} names an absent base"));
            }
        }
        if listed.len() != rows || rows == 0 {
            let found = listed.len();
            return Err(format!("{name} holds {found} rows where {rows} are pinned"));
        }
        Ok(())
    }

    /// `member` gives what the file's top-level object holds under `key`.
    pub fn member(&self, key: &str) -> Option<&Value> {
        self.value.get(key)
    }

    pub fn rows(&self) -> impl Iterator<Item = &Object> {
        let listed = self.value.get("rows").and_then(array).unwrap_or_default();
        listed.iter().filter_map(object)
    }

    fn blob(&self, path: &str) -> &str {
        let head = self.value.get("recorded").and_then(object);
        let blobs = head.and_then(|head| head.get("blobs")).and_then(object);
        blobs
            .and_then(|blobs| blobs.get(path))
            .and_then(string)
            .unwrap_or_else(|| panic!("{}: the head names a blob for {path}", self.name))
    }

    fn text(&self, key: &str) -> &str {
        let texts = self.value.get("texts").and_then(object);
        let held = texts.and_then(|texts| texts.get(key)).and_then(object);
        held.and_then(|held| held.get("text"))
            .and_then(string)
            .unwrap_or_else(|| panic!("{}: the text {key} stands", self.name))
    }

    fn base(&self, key: &str) -> &Object {
        let bases = self.value.get("bases").and_then(object);
        bases
            .and_then(|bases| bases.get(key))
            .and_then(object)
            .unwrap_or_else(|| panic!("{}: the base {key} stands", self.name))
    }

    /// `tree_files` maps each `tree` path listed in `bases` to the blob the head names for that
    /// path.
    pub fn tree_files(&self) -> BTreeMap<&str, &str> {
        let bases = self.value.get("bases").and_then(object);
        let mut found = BTreeMap::new();
        for (_, base) in bases.into_iter().flat_map(Object::iter) {
            let files = object(base).and_then(|base| base.get("files"));
            for file in files.and_then(array).unwrap_or_default() {
                if let Some(path) = object(file)
                    .and_then(|file| file.get("tree"))
                    .and_then(string)
                {
                    found.insert(path, self.blob(path));
                }
            }
        }
        found
    }
}

/// The directory of the runs of record. A base reads a file below it as the recording commit
/// [`COMMIT`] holds it, from the checkout's history.
const RUNS: &str = "chaos/runs/";

/// [`STORED`] caches the bytes [`COMMIT`] holds, by path, for reads below [`RUNS`]. After a
/// successful read of a path, later reads of it in this process return the cached bytes.
static STORED: Mutex<BTreeMap<String, Vec<u8>>> = Mutex::new(BTreeMap::new());

/// `stored` returns the bytes of `path` as [`COMMIT`] holds it, read from the checkout's history.
///
/// # Errors
///
/// `stored` returns an error naming `path` if `git` fails to start or exits with a failure.
fn stored(path: &str) -> Result<Vec<u8>, String> {
    let mut held = STORED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(data) = held.get(path) {
        return Ok(data.clone());
    }
    let output = Command::new("git")
        .args(["--no-replace-objects", "show", &format!("{COMMIT}:{path}")])
        .current_dir(top())
        .env_clear()
        .envs(GIT)
        .output()
        .map_err(|error| format!("{path}: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{path}: git returned {} for {COMMIT}: {}",
            output.status,
            said.trim_end()
        ));
    }
    held.insert(path.to_owned(), output.stdout.clone());
    Ok(output.stdout)
}

/// `from_checkout` returns the bytes of `path`: a path below [`RUNS`] as [`COMMIT`] holds it, read
/// from the checkout's history, and any other path as the checkout's tree holds it.
///
/// # Errors
///
/// `from_checkout` returns an error naming `path` if the read fails or the file's SHA-1 blob ID
/// differs from `blob`.
pub fn from_checkout(path: &str, blob: &str) -> Result<Vec<u8>, String> {
    let data = if path.starts_with(RUNS) {
        stored(path)?
    } else {
        fs::read(top().join(path)).map_err(|error| format!("{path}: {error}"))?
    };
    if blob_id::<Sha1>(&data) != blob {
        return Err(format!(
            "{path} is not the blob {blob} the recorded file names"
        ));
    }
    Ok(data)
}

/// `spliced` returns `old` with each span `[offset, length, text]` of `spans` replaced by its
/// text. The offsets index `old` and ascend.
fn spliced(old: &[u8], spans: &[Value]) -> Vec<u8> {
    let mut out = Vec::with_capacity(old.len());
    let mut at = 0;
    for span in spans {
        let [
            Value::Integer(offset),
            Value::Integer(length),
            Value::String(text),
        ] = array(span).expect("a span is a list")
        else {
            panic!("a span holds an offset, a length and a text");
        };
        let number = |value: &json::Integer| -> usize {
            value.to_string().parse().expect("a span's number")
        };
        let (offset, length) = (number(offset), number(length));
        let ends = offset.checked_add(length);
        assert!(
            at <= offset && ends.is_some_and(|end| end <= old.len()),
            "a span lies in its file"
        );
        out.extend_from_slice(&old[at..offset]);
        out.extend_from_slice(text.to_str().expect("a span's text is UTF-8").as_bytes());
        at = offset + length;
    }
    out.extend_from_slice(&old[at..]);
    out
}

fn unhex(text: &str) -> Vec<u8> {
    let digit = |byte: u8| char::from(byte).to_digit(16).expect("a hexadecimal digit");
    let pair = |pair: &[u8]| u8::try_from(digit(pair[0]) * 16 + digit(pair[1])).expect("a byte");
    text.as_bytes().chunks(2).map(pair).collect()
}

fn mode_of(entry: &Object) -> u32 {
    let mode = entry.get("mode").and_then(string).unwrap_or("644");
    u32::from_str_radix(mode, 8).expect("a mode is octal digits")
}

/// A `Writer` writes an executable file of a tree: the path, the bytes and the mode.
pub type Writer<'a> = &'a mut dyn FnMut(&Path, &[u8], u32) -> io::Result<()>;

/// A child forked by another test thread inherits any writable descriptor the test process holds.
/// While the child holds that descriptor, the kernel rejects execution of the file.
fn written(path: &Path, data: &[u8], mode: u32, writer: Writer<'_>) {
    if mode & 0o111 == 0 {
        fs::write(path, data).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
    } else {
        assert_written(path, writer(path, data, mode));
    }
}

/// The environment of each `git` command that makes a base a repository. With the same files it
/// gives the same commit id on every host.
const GIT: [(&str, &str); 11] = [
    ("LC_ALL", "C.UTF-8"),
    ("PATH", "/usr/bin:/bin"),
    ("HOME", "/nonexistent"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_AUTHOR_NAME", "replay"),
    ("GIT_AUTHOR_EMAIL", "replay@example.invalid"),
    ("GIT_COMMITTER_NAME", "replay"),
    ("GIT_COMMITTER_EMAIL", "replay@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-11-20T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2026-11-20T00:00:00Z"),
];

fn git(root: &Path, words: &[&str]) -> String {
    let output =
        crate::git_support::unmaintained(&mut Command::new(crate::git_support::git_under(&GIT)))
            .arg("-C")
            .arg(root)
            .args(words)
            .env_clear()
            .envs(GIT)
            .output()
            .expect("git starts");
    assert!(output.status.success(), "git {words:?}: {output:?}");
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

fn copied(from: &Path, to: &Path) {
    let status = fs::symlink_metadata(from).expect("the copied entry stands");
    if status.is_dir() {
        fs::create_dir(to).expect("the copy's directory is made");
        for entry in fs::read_dir(from).expect("the copied directory lists") {
            let name = entry.expect("the copied directory lists").file_name();
            copied(&from.join(&name), &to.join(&name));
        }
    } else if status.is_symlink() {
        symlink(fs::read_link(from).expect("the link reads"), to).expect("the link is made");
    } else {
        fs::copy(from, to).expect("the file is copied");
    }
}

/// The scratch directory of one row, with the row's inputs under `root`. The drop removes it.
pub struct Tree {
    scratch: PathBuf,
    pub root: PathBuf,
    pub commit: Option<String>,
}

impl Tree {
    /// `build` writes the files of the row's base under a new directory and applies the base's
    /// edits. It makes the base a repository with one commit if the base contains the `git` key,
    /// and then applies the row's edits in their order.
    pub fn build(document: &Document, row: &Object) -> Self {
        Self::build_with(document, row, &mut |path, data, mode| {
            install(path, data, mode, |_| {})
        })
    }

    /// `build_with` is [`Tree::build`] with `writer` for each executable file.
    pub fn build_with(document: &Document, row: &Object, writer: Writer<'_>) -> Self {
        let mut tree = Self::empty();
        let base = document.base(text_of(row, "base"));
        for file in items_of(base, "files") {
            let file = object(file).expect("a base file is an object");
            let target = tree.target(text_of(file, "path"));
            if file.get("dir").is_some() {
                fs::create_dir_all(&target).expect("a base directory is made");
            } else if let Some(key) = file.get("use").and_then(string) {
                let data = document.text(key).as_bytes();
                written(&target, data, mode_of(file), writer);
            } else {
                let path = text_of(file, "tree");
                let data = from_checkout(path, document.blob(path));
                written(
                    &target,
                    &data.unwrap_or_else(|why| panic!("{why}")),
                    mode_of(file),
                    writer,
                );
            }
        }
        for edit in base.get("edits").and_then(array).unwrap_or_default() {
            tree.edit(object(edit).expect("an edit is an object"), writer);
        }
        if base.get("git").is_some() {
            git(&tree.root, &["init", "-q", "-b", "main"]);
            git(&tree.root, &["add", "-A"]);
            git(&tree.root, &["commit", "-q", "-m", "freeze"]);
            tree.commit = Some(git(&tree.root, &["rev-parse", "HEAD"]).trim().to_owned());
        }
        for edit in items_of(row, "edits") {
            tree.edit(object(edit).expect("an edit is an object"), writer);
        }
        tree
    }

    pub fn empty() -> Self {
        let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
        let scratch = fresh(&parent, "chaos-recorded-");
        let root = scratch.join("tree");
        fs::create_dir(&root).expect("the tree's directory is made");
        Self {
            scratch,
            root,
            commit: None,
        }
    }

    /// `plain` accepts `.hidden` and `a/./b` because `Path::components` yields only normal
    /// components for both. A leading `.` component, as in `./a`, makes `plain` return `false`.
    pub fn plain(path: &str) -> bool {
        let named = |part| matches!(part, std::path::Component::Normal(_));
        !path.is_empty() && Path::new(path).components().all(named)
    }

    /// # Panics
    ///
    /// `below` panics for a path that is not [`Tree::plain`], and for a path with a symbolic link
    /// at a component above its last as the tree stands at the call.
    pub fn below(&self, path: &str) -> PathBuf {
        assert!(Self::plain(path), "{path:?} names no entry below the tree");
        let mut above = self.root.clone();
        let mut parts = Path::new(path).components().peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            above.push(part);
            let linked = fs::symlink_metadata(&above).is_ok_and(|status| status.is_symlink());
            assert!(!linked, "{path:?} passes through a link below the tree");
        }
        self.root.join(path)
    }

    fn target(&self, path: &str) -> PathBuf {
        let target = self.below(path);
        fs::create_dir_all(target.parent().expect("a target has a parent"))
            .expect("the target's directory is made");
        target
    }

    pub fn fill(&self, text: &str) -> String {
        let root = self.root.to_str().expect("the scratch path is UTF-8");
        let text = text.replace(PLACE, root);
        match &self.commit {
            Some(commit) => text.replace("<commit>", commit),
            None => text,
        }
    }

    /// `sources` copies the files the build lists for `library`, resolving each path relative to
    /// `judges::PACKAGE`. Each existing target must hold the bytes of its checkout source.
    pub fn sources(&self, library: &str) {
        let files = judges::files(library).expect("the build hashes the library's directory");
        for file in files {
            let below = Path::new(judges::PACKAGE).join(file);
            let data = fs::read(top().join(&below)).expect("a library's source reads");
            let mut names = Vec::new();
            for part in below.components() {
                match part {
                    std::path::Component::Normal(name) => {
                        names.push(name.to_str().expect("a source's path is UTF-8"));
                    }
                    std::path::Component::ParentDir => {
                        names
                            .pop()
                            .expect("a source stands below the checkout's top");
                    }
                    other => panic!("{}: {other:?}", below.display()),
                }
            }
            let target = self.below(&names.join("/"));
            let folder = target.parent().expect("a source stands in a directory");
            fs::create_dir_all(folder).expect("the directories above a source are made");
            match fs::File::create_new(&target) {
                Ok(mut copy) => copy.write_all(&data).expect("a source's copy is written"),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let planted = fs::read(&target).expect("a planted source reads");
                    assert_eq!(planted, data, "{}", below.display());
                }
                Err(error) => panic!("{}: {error}", target.display()),
            }
        }
    }

    fn edit(&self, edit: &Object, writer: Writer<'_>) {
        let target = self.target(text_of(edit, "path"));
        let said = |key: &str| edit.get(key).and_then(string);
        if let Some(spans) = edit.get("splice").and_then(array) {
            let mode = fs::metadata(&target).expect("a spliced file stands").mode();
            let old = fs::read(&target).expect("a spliced file reads");
            written(&target, &spliced(&old, spans), mode & 0o7777, writer);
        } else if let Some(text) = said("text") {
            written(&target, self.fill(text).as_bytes(), mode_of(edit), writer);
        } else if let Some(digits) = said("hex") {
            written(&target, &unhex(digits), mode_of(edit), writer);
        } else if edit.get("remove").is_some() {
            let status = fs::symlink_metadata(&target).expect("a removed entry stands");
            let removed = if status.is_dir() {
                fs::remove_dir_all(&target)
            } else {
                fs::remove_file(&target)
            };
            removed.expect("the entry is removed");
        } else if let Some(to) = said("link") {
            symlink(self.fill(to), &target).expect("the link is made");
        } else if edit.get("dir").is_some() {
            fs::create_dir_all(&target).expect("the directory is made");
        } else if edit.get("fifo").is_some() {
            let named = std::ffi::CString::new(target.into_os_string().into_vec()).expect("a path");
            // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
            assert_eq!(
                unsafe { libc::mkfifo(named.as_ptr(), 0o644) },
                0,
                "the FIFO is made"
            );
        } else if let Some(from) = said("move") {
            fs::rename(self.below(from), &target).expect("the entry is moved");
        } else if let Some(from) = said("copy") {
            copied(&self.below(from), &target);
        } else if edit.get("mode").is_some() {
            fs::set_permissions(&target, fs::Permissions::from_mode(mode_of(edit)))
                .expect("the mode is set");
        } else {
            panic!("an edit of no kind: {edit:?}");
        }
    }
}

fn opened(folder: &Path) {
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            opened(&entry.path());
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        opened(&self.scratch);
        let removed = fs::remove_dir_all(&self.scratch);
        if !std::thread::panicking() {
            removed.expect("the row's scratch directory is removed");
        }
    }
}

/// What stands at one path below a tree: a regular file with the SHA-256 of its bytes, or
/// `unreadable`, a directory, a link with its target, or an entry of another kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    File(String),
    Directory,
    Link(String),
    Other,
}

pub type Snapshot = BTreeMap<String, Entry>;

fn listed(root: &Path, folder: &Path, found: &mut Snapshot) {
    for entry in fs::read_dir(folder).expect("a directory of the tree lists") {
        let entry = entry.expect("a directory of the tree lists");
        let path = entry.path();
        let below = path
            .strip_prefix(root)
            .expect("an entry lies below the tree");
        let name = below.to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let kind = entry.file_type().expect("an entry has a kind");
        let held = if kind.is_symlink() {
            let to = fs::read_link(&path).expect("a link reads");
            Entry::Link(to.to_string_lossy().into_owned())
        } else if kind.is_dir() {
            listed(root, &path, found);
            Entry::Directory
        } else if kind.is_file() {
            Entry::File(
                fs::read(&path)
                    .map_or_else(|_| String::from("unreadable"), |data| hexdigest(&data)),
            )
        } else {
            debug_assert!(
                kind.is_fifo()
                    || kind.is_socket()
                    || kind.is_char_device()
                    || kind.is_block_device()
            );
            Entry::Other
        };
        found.insert(name, held);
    }
}

/// `snapshot` lists every entry below `root` by its relative path, the top-level `.git` left out.
pub fn snapshot(root: &Path) -> Snapshot {
    let mut found = Snapshot::new();
    listed(root, root, &mut found);
    found
}

/// The part of a row an expected text belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part<'a> {
    Stdout,
    Stderr,
    File(&'a str),
}

/// `Adapt` computes the expected text for a part using the rules the row names under `compare`.
/// It receives the row, the part, the recorded text with the tree's path filled in and the actual
/// bytes. It returns `Ok(expected_text)` on success or `Err(reason)` when the actual bytes violate
/// a rule.
pub type Adapt<'a> = &'a dyn Fn(&Object, Part<'_>, String, &[u8]) -> Result<String, String>;

/// What one library entry gave on a row's tree.
pub struct Outcome {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit: u8,
}

fn shown(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let cut: String = text.chars().take(600).collect();
    format!("{cut:?}")
}

/// `descriptor` replaces the ASCII digits immediately following each
/// `IsADirectoryError: [Errno 21] Is a directory: ` in `text` with `<descriptor>`, because the
/// recording script and the test executable open the ledger at different descriptor numbers.
fn descriptor(text: &[u8]) -> Vec<u8> {
    const WORDS: &[u8] = b"IsADirectoryError: [Errno 21] Is a directory: ";
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if text[at..].starts_with(WORDS) {
            out.extend_from_slice(WORDS);
            at += WORDS.len();
            let digits = text[at..]
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if digits > 0 {
                out.extend_from_slice(b"<descriptor>");
                at += digits;
            }
            continue;
        }
        out.push(text[at]);
        at += 1;
    }
    out
}

impl Outcome {
    /// `differs` lists each difference between this outcome and `row`: a stream that is not the
    /// recorded text as `adapt` gives it, another exit code, and an entry below the tree that the
    /// run created, changed or removed where the row records another state for it. A written file
    /// matches an entry that holds `sha256` and `size` when its SHA-256 digest equals `sha256` and
    /// its byte length equals `size`. `before` is the tree's snapshot ahead of the run.
    pub fn differs(
        &self,
        tree: &Tree,
        before: &Snapshot,
        row: &Object,
        adapt: Adapt<'_>,
    ) -> Vec<String> {
        let mut found = Vec::new();
        let streams = [
            (Part::Stdout, "stdout", &self.stdout),
            (Part::Stderr, "stderr", &self.stderr),
        ];
        let harness = text_of(row, "tool") == "chaos/harness/run_scenario.py";
        let normal = |text: &[u8]| {
            if harness {
                descriptor(text)
            } else {
                text.to_vec()
            }
        };
        for (part, key, gave) in streams {
            match adapt(row, part, tree.fill(text_of(row, key)), gave) {
                Ok(owed) if normal(owed.as_bytes()) == normal(gave) => {}
                Ok(owed) => found.push(format!(
                    "{key}: owed {}, gave {}",
                    shown(owed.as_bytes()),
                    shown(gave)
                )),
                Err(why) => found.push(format!("{key}: {why}, gave {}", shown(gave))),
            }
        }
        let owed = match row.get("exit") {
            Some(Value::Integer(code)) => code.to_string(),
            other => panic!("a row's exit is an integer: {other:?}"),
        };
        if owed != self.exit.to_string() {
            found.push(format!("exit: owed {owed}, gave {}", self.exit));
        }
        let after = snapshot(&tree.root);
        let mut changed: BTreeSet<&str> = after
            .iter()
            .filter(|(path, held)| before.get(*path) != Some(held))
            .map(|(path, _)| path.as_str())
            .collect();
        for entry in items_of(row, "written") {
            let entry = object(entry).expect("a written entry is an object");
            let path = text_of(entry, "path");
            if !changed.remove(path) {
                found.push(format!("{path}: the run left it as it was or absent"));
                continue;
            }
            let held = &after[path];
            let read = || match held {
                Entry::File(_) => fs::read(tree.below(path)).map_err(|error| error.to_string()),
                other => Err(format!("the entry is {other:?}")),
            };
            if let Some(text) = entry.get("text").and_then(string) {
                let gave = match read() {
                    Ok(gave) => gave,
                    Err(why) => {
                        found.push(format!("{path}: owed a file that reads: {why}"));
                        continue;
                    }
                };
                match adapt(row, Part::File(path), tree.fill(text), &gave) {
                    Ok(owed) if owed.as_bytes() == gave.as_slice() => {}
                    Ok(owed) => found.push(format!(
                        "{path}: owed {}, gave {}",
                        shown(owed.as_bytes()),
                        shown(&gave)
                    )),
                    Err(why) => found.push(format!("{path}: {why}, gave {}", shown(&gave))),
                }
            } else if entry.get("dir").is_some() {
                if *held != Entry::Directory {
                    found.push(format!("{path}: owed a directory, gave {held:?}"));
                }
            } else if let Some(digest) = entry.get("sha256").and_then(string) {
                let size = match entry.get("size") {
                    Some(Value::Integer(size)) => size.to_string(),
                    other => panic!("a digest entry's size is an integer: {other:?}"),
                };
                let gave = match read() {
                    Ok(gave) => gave,
                    Err(why) => {
                        found.push(format!("{path}: owed a file that reads: {why}"));
                        continue;
                    }
                };
                let same = hexdigest(&gave) == digest && gave.len().to_string() == size;
                if !same {
                    found.push(format!(
                        "{path}: owed {size} bytes of the digest {digest}, gave {} bytes of {}",
                        gave.len(),
                        hexdigest(&gave)
                    ));
                }
            } else if *held != Entry::Link(tree.fill(text_of(entry, "link"))) {
                found.push(format!("{path}: owed a link, gave {held:?}"));
            }
        }
        found.extend(
            changed
                .iter()
                .map(|path| format!("{path}: the run wrote it and the row records none")),
        );
        let gone: Vec<&str> = before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .map(String::as_str)
            .collect();
        let owed: Vec<&str> = row
            .get("removed")
            .and_then(array)
            .unwrap_or_default()
            .iter()
            .filter_map(string)
            .collect();
        if gone != owed {
            found.push(format!("removed: owed {owed:?}, gave {gone:?}"));
        }
        found
    }
}

/// `rules` gives the names of the rules `row` is compared by, each a name of `known`. `rules`
/// panics on any other name.
pub fn rules<'a>(row: &'a Object, known: &[&str]) -> Vec<&'a str> {
    let named = row.get("compare").and_then(array).unwrap_or_default();
    let named: Vec<&str> = named.iter().filter_map(string).collect();
    for name in &named {
        assert!(known.contains(name), "{name} names no rule");
    }
    named
}

/// `unruled` gives a row's recorded text as the text the entry owes. It panics if the row names
/// a rule.
pub fn unruled(row: &Object, _: Part<'_>, recorded: String, _: &[u8]) -> Result<String, String> {
    assert_eq!(rules(row, &[]), [""; 0]);
    Ok(recorded)
}

const UNCOMPARED: &str = "claim: claim-not-compared: another finding stands, so the claim was not \
                          compared with what this contract renders\n";

pub fn uncompared(row: &Object, part: Part<'_>, recorded: String) -> String {
    match (part, rules(row, &["claim-not-compared"]).as_slice()) {
        (Part::Stdout, [_]) => recorded + UNCOMPARED,
        _ => recorded,
    }
}

/// The identity line owed under a login whose token lacks the scope `workflow`, as each recorded
/// stand-in's does.
const IDENTITY: &str = "unix user <user>; aws role <role>; github login, reduced: it may not write \
                        workflow files\n";

/// `probe_words` gives [`IDENTITY`] for a recorded identity line, and a recorded refusal by a token's
/// scopes behind the words that every refusal of that fence opens with. In any other text it writes
/// `<role>` for the bytes between `assumed-role/` and the next `/`, and then `<instance>` for each
/// `i-` followed by a maximal run of 8 or 17 lowercase hexadecimal digits.
pub fn probe_words(recorded: &[u8]) -> Vec<u8> {
    if recorded.starts_with(b"unix user ") {
        return IDENTITY.into();
    }
    if let Some(scopes) = recorded.strip_prefix(b"the token lacks the scope workflow") {
        let lead = b"the token may not write workflow files: it lacks the scope workflow";
        return [&lead[..], scopes].concat();
    }
    let lead = b"assumed-role/";
    let mut named = Vec::with_capacity(recorded.len());
    let mut rest = recorded;
    while let Some(at) = rest.windows(lead.len()).position(|bytes| bytes == lead) {
        let start = at + lead.len();
        let Some(length) = rest[start..].iter().position(|byte| *byte == b'/') else {
            break;
        };
        named.extend_from_slice(&rest[..start]);
        named.extend_from_slice(b"<role>");
        rest = &rest[start + length..];
    }
    named.extend_from_slice(rest);
    let mut owed = Vec::with_capacity(named.len());
    let mut rest = named.as_slice();
    while let Some(at) = rest.windows(2).position(|bytes| bytes == b"i-") {
        let behind = &rest[at + 2..];
        let hex = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let digits = behind.iter().take_while(|byte| hex(byte)).count();
        if matches!(digits, 8 | 17) {
            owed.extend_from_slice(&rest[..at]);
            owed.extend_from_slice(b"<instance>");
            rest = &behind[digits..];
        } else {
            owed.extend_from_slice(&rest[..at + 2]);
            rest = behind;
        }
    }
    owed.extend_from_slice(rest);
    owed
}

/// `unnamed` gives a row's recorded text with [`probe_words`] applied to standard output. It panics
/// if the row names a rule.
pub fn unnamed(
    row: &Object,
    part: Part<'_>,
    recorded: String,
    gave: &[u8],
) -> Result<String, String> {
    let recorded = unruled(row, part, recorded, gave)?;
    if part != Part::Stdout {
        return Ok(recorded);
    }
    String::from_utf8(probe_words(recorded.as_bytes())).map_err(|error| error.to_string())
}

pub fn with_text(row: &Object, key: &str, text: &str) -> Object {
    let mut row = row.clone();
    row.insert(key, Value::String(text.into()));
    row
}

pub fn with_exit(row: &Object, code: u8) -> Object {
    let mut row = row.clone();
    row.insert(
        "exit",
        json::parse(&code.to_string()).expect("a code is JSON"),
    );
    row
}

pub fn found(
    document: &Document,
    row: &Object,
    run: &dyn Fn(&Tree, &Object) -> Outcome,
    adapt: Adapt<'_>,
) -> Vec<String> {
    let tree = Tree::build(document, row);
    let before = snapshot(&tree.root);
    run(&tree, row).differs(&tree, &before, row, adapt)
}

/// `replayed` builds each row's tree, calls `run` on it and compares the outcome with the row.
/// It returns the count of rows it ran.
///
/// # Panics
///
/// `replayed` panics with each row that differs and its differences.
pub fn replayed(
    document: &Document,
    run: &dyn Fn(&Tree, &Object) -> Outcome,
    adapt: Adapt<'_>,
) -> usize {
    let mut executed = 0;
    let mut faults = Vec::new();
    for row in document.rows() {
        let id = text_of(row, "id");
        let found = found(document, row, run, adapt);
        executed += 1;
        if !found.is_empty() {
            faults.push(format!("{id}: {}", found.join("; ")));
        }
    }
    assert!(
        faults.is_empty(),
        "{}: {} rows differ\n{}",
        document.name,
        faults.len(),
        faults.join("\n")
    );
    executed
}

/// `regular` opens `path` once and returns an error if its final component is a symbolic link.
/// The nonblocking open lets `regular` reject a FIFO even before a writer connects. It reads
/// regular files of at most `bound` bytes and returns an error for a longer file and for every
/// other file type.
pub fn regular(path: &Path, bound: u64) -> io::Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    capped(file, bound)
}

/// `capped` uses the first byte beyond `bound` to detect oversized input.
pub fn capped(reader: impl io::Read, bound: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    reader
        .take(bound.saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() as u64 > bound {
        let error = format!("the file holds more than {bound} bytes");
        return Err(io::Error::other(error));
    }
    Ok(data)
}

/// An entry that already stands at `path`, a symbolic link included, makes `created` fail with
/// `AlreadyExists` and leaves that entry and any file it links to unchanged.
pub fn created(path: &Path, data: &[u8]) -> io::Result<()> {
    fs::File::create_new(path)?.write_all(data)
}
