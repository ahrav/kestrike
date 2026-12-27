//! `replay_recorded.json` holds the cases that ran through the base commit's
//! `scripts/scan-barriers.py`: each case's words, the files of its working directory, its environment
//! beside the shared one, whether its top is a Git repository, and the script's standard output,
//! standard error, exit code and working directory afterwards. The replay lays each case out again in
//! a scratch directory of its own, runs the tools binary's `scan-barriers` with the same words in the
//! case's working directory, and holds the binary to the recorded streams, exit code and files. A
//! case's `difference` names the difference and identifies the outputs it covers, which the replay
//! leaves uncompared; the replay compares the exit code in every case.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::red_green::tree::blob_id;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;
use sha1::Sha1;

use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
pub(super) const WITHIN: Duration = Duration::from_secs(120);

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("replay_recorded.json")).expect("the record is JSON") {
        Value::Object(document) => document,
        other => panic!("the record is an object, not {other:?}"),
    }
});

pub(super) fn document() -> &'static Object {
    &DOCUMENT
}

pub(super) fn object(value: Option<&Value>) -> &Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(super) fn string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.to_string(),
        other => panic!("a text, not {other:?}"),
    }
}

pub(super) fn array(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| {
            u8::from_str_radix(&text[at..at + 2], 16).expect("a recorded byte is hexadecimal")
        })
        .collect()
}

pub(super) fn entry(bytes: &[u8]) -> Value {
    let mut entry = Object::new();
    match std::str::from_utf8(bytes) {
        Ok(text) => entry.insert("text", Value::String(Text::from(text))),
        Err(_) => entry.insert("hex", Value::String(Text::from(hex(bytes)))),
    }
    Value::Object(entry)
}

pub(super) fn entry_bytes(value: Option<&Value>) -> Vec<u8> {
    let entry = object(value);
    match (entry.get("text"), entry.get("hex")) {
        (Some(_), None) => string(entry.get("text")).into_bytes(),
        (None, Some(_)) => unhex(&string(entry.get("hex"))),
        _ => panic!("an entry holds one of text and hex: {entry:?}"),
    }
}

pub(super) fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(super) fn plant(directory_path: &Path, files: &Object) {
    for (name, value) in files.iter() {
        let path = directory_path.join(name.to_string());
        let entry = object(Some(value));
        if let Some(parent) = path.parent() {
            directory(parent);
        }
        if entry.get("dir").is_some() {
            directory(&path);
        } else if entry.get("link").is_some() {
            symlink(string(entry.get("link")), &path).expect("the link is made");
        } else if let Some(Value::Integer(mode)) = entry.get("mode") {
            let mode = mode.to_string().parse().expect("a mode fits a u32");
            crate::stand_in::executable_mode(&path, entry_bytes(Some(value)), mode);
        } else {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            file.write_all(&entry_bytes(Some(value)))
                .expect("the planted file takes its bytes");
        }
    }
}

fn walk(top: &Path, at: &Path, found: &mut Vec<(String, Value)>) {
    let mut names: Vec<PathBuf> = fs::read_dir(at)
        .expect("the directory lists")
        .map(|item| item.expect("the directory lists").path())
        .collect();
    names.sort();
    for path in names {
        let name = path
            .strip_prefix(top)
            .expect("a walked path lies under its top")
            .to_str()
            .expect("a walked name is UTF-8")
            .to_owned();
        let kind = fs::symlink_metadata(&path).expect("the entry's type reads");
        let mut entry = Object::new();
        if kind.file_type().is_symlink() {
            let target = fs::read_link(&path).expect("the link reads");
            entry.insert("link", Value::String(Text::from_os(target.as_os_str())));
            found.push((name, Value::Object(entry)));
        } else if kind.is_dir() {
            entry.insert("dir", Value::Bool(true));
            found.push((name, Value::Object(entry)));
            walk(top, &path, found);
        } else if !kind.is_file() {
            entry.insert("special", Value::Bool(true));
            found.push((name, Value::Object(entry)));
        } else {
            let Value::Object(mut entry) = self::entry(&fs::read(&path).expect("the file reads"))
            else {
                unreachable!("an entry is an object")
            };
            let mode = kind.permissions().mode() & 0o777;
            if mode & 0o100 != 0 {
                entry.insert("mode", Value::Integer(Integer::from(u64::from(mode))));
            }
            found.push((name, Value::Object(entry)));
        }
    }
}

pub(super) fn snapshot(top: &Path) -> Object {
    let mut found = Vec::new();
    walk(top, top, &mut found);
    let mut listed = Object::new();
    for (name, entry) in found {
        listed.insert(name, entry);
    }
    listed
}

/// `shared` sets `PATH` to `/usr/bin:/bin` and both `HOME` and `GIT_CEILING_DIRECTORIES` to `case`.
/// It sets `LC_ALL=C.UTF-8`, disables Git's system configuration, and selects `/dev/null` as Git's
/// global configuration file.
pub(super) fn shared(case: &Path) -> Vec<(OsString, OsString)> {
    [
        ("PATH", OsString::from("/usr/bin:/bin")),
        ("HOME", case.as_os_str().to_owned()),
        ("GIT_CEILING_DIRECTORIES", case.as_os_str().to_owned()),
        ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
        ("GIT_CONFIG_GLOBAL", OsString::from("/dev/null")),
        ("LC_ALL", OsString::from("C.UTF-8")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect()
}

/// `repository` makes `top` a Git repository whose `HEAD` is one commit of the empty tree with a fixed
/// author, committer and date, so every run of a case reads the same revision.
pub(super) fn repository(case: &Path, top: &Path) {
    let fixed = [
        ("GIT_AUTHOR_NAME", "replay"),
        ("GIT_AUTHOR_EMAIL", "replay@example.invalid"),
        ("GIT_AUTHOR_DATE", "2000-01-01T00:00:00+0000"),
        ("GIT_COMMITTER_NAME", "replay"),
        ("GIT_COMMITTER_EMAIL", "replay@example.invalid"),
        ("GIT_COMMITTER_DATE", "2000-01-01T00:00:00+0000"),
    ];
    for words in [
        &["init", "-q"][..],
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "replay",
        ][..],
    ] {
        let mut command = Command::new("/usr/bin/git");
        crate::git_support::unmaintained(&mut command)
            .arg("-C")
            .arg(top)
            .args(words)
            .env_clear()
            .envs(shared(case))
            .envs(fixed)
            .stdin(Stdio::null());
        let output = bounded(command, WITHIN);
        assert!(output.status.success(), "git {words:?}: {output:?}");
    }
}

/// `Laid` names a case's scratch directory, the top the command reads its declaration and revision
/// from, and the working directory it starts in.
pub(super) struct Laid {
    pub(super) case: PathBuf,
    pub(super) top: PathBuf,
    pub(super) work: PathBuf,
}

pub(super) fn laid(row: &Object, top_files: &Object) -> Laid {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let case = make_temp_dir("scan-barriers-replay-", &root).expect("the case's directory is made");
    let (top, work) = (case.join("top"), case.join("work"));
    directory(&top);
    directory(&work);
    plant(&top, top_files);
    if row.get("repository") == Some(&Value::Bool(true)) {
        repository(&case, &top);
    }
    plant(&work, object(row.get("files")));
    Laid { case, top, work }
}

/// `changed` keeps the entries of `after` that differ from the entry `planted` holds under the same
/// name, and marks each planted name `after` lacks as `removed`, so each case record contains only
/// new, modified or removed entries.
pub(super) fn changed(after: Object, planted: &Object) -> Object {
    let mut kept = Object::new();
    for (name, _) in planted.iter() {
        if after.get_text(name).is_none() {
            let mut removed = Object::new();
            removed.insert("removed", Value::Bool(true));
            kept.insert(name.clone(), Value::Object(removed));
        }
    }
    for (name, entry) in after.into_members() {
        if planted.get_text(&name) != Some(&entry) {
            kept.insert(name, entry);
        }
    }
    kept
}

#[test]
fn the_delta_names_a_planted_entry_the_run_removed_and_none_it_kept() {
    let mut planted = Object::new();
    planted.insert("kept", entry(b"a"));
    planted.insert("gone", entry(b"b"));
    let mut after = Object::new();
    after.insert("kept", entry(b"a"));
    let delta = changed(after.clone(), &planted);
    assert_eq!(
        json::text(&Value::Object(delta)),
        r#"{"gone":{"removed":true}}"#
    );
    after.insert("gone", entry(b"b"));
    assert!(changed(after, &planted).is_empty());
}

pub(super) fn words(row: &Object) -> Vec<String> {
    array(row.get("words"))
        .iter()
        .map(|word| string(Some(word)))
        .collect()
}

pub(super) fn environment(row: &Object) -> Vec<(String, String)> {
    object(row.get("env"))
        .iter()
        .map(|(name, value)| (name.to_string(), string(Some(value))))
        .collect()
}

fn differing(row: &Object) -> Vec<String> {
    match row.get("difference") {
        Some(difference) => array(object(Some(difference)).get("outputs"))
            .iter()
            .map(|name| string(Some(name)))
            .collect(),
        None => Vec::new(),
    }
}

/// `replayed` runs the binary on `row` laid out afresh, with the top `top_files` fills, and returns
/// its output with the entries of the working directory the run made or changed.
fn replayed(row: &Object, top_files: &Object) -> (std::process::Output, Object) {
    let laid = laid(row, top_files);
    let mut command = Command::new(BINARY);
    command
        .arg(&laid.top)
        .arg("scan-barriers")
        .args(words(row))
        .env_clear()
        .envs(shared(&laid.case))
        .envs(environment(row))
        .current_dir(&laid.work)
        .stdin(Stdio::null());
    let mut output = bounded(command, WITHIN);
    output.stdout = marked_stream(&output.stdout, &laid.case);
    output.stderr = marked_stream(&output.stderr, &laid.case);
    let after = changed(snapshot(&laid.work), object(row.get("files")));
    let _ = fs::remove_dir_all(&laid.case);
    (output, after)
}

pub(super) fn marked_stream(bytes: &[u8], scratch: &Path) -> Vec<u8> {
    match std::str::from_utf8(bytes) {
        Ok(text) => text
            .replace(
                scratch.to_str().expect("the case path is UTF-8"),
                "<scratch>",
            )
            .into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

/// `compared` returns one line for each mismatch of `row` against the run: the exit code, and each
/// stream and each entry of `after` or of the recorded `after` whose name `difference.outputs` lacks.
/// A name `difference.outputs` holds is a mismatch where the run's output equals the recorded one.
pub(super) fn compared(row: &Object, output: &std::process::Output, after: &Object) -> Vec<String> {
    let name = string(row.get("name"));
    let skipped = differing(row);
    let mut failed = Vec::new();
    let code = output.status.code().map(i64::from);
    let recorded: i64 = match row.get("exit") {
        Some(Value::Integer(exit)) => exit.to_string().parse().expect("an exit fits an i64"),
        other => panic!("{name}: an exit, not {other:?}"),
    };
    if code != Some(recorded) {
        failed.push(format!("{name}: exit {code:?}, recorded {recorded}"));
    }
    for (stream, bytes) in [("stdout", &output.stdout), ("stderr", &output.stderr)] {
        let expected = swapped(row, &entry_bytes(row.get(stream)));
        let skips = skipped.iter().any(|name| name == stream);
        if !skips && *bytes != expected {
            failed.push(format!(
                "{name}: {stream} {:?}, recorded {:?}",
                String::from_utf8_lossy(bytes),
                String::from_utf8_lossy(&expected)
            ));
        } else if skips && *bytes == expected {
            failed.push(format!(
                "{name}: {stream} is equal, where its difference names it"
            ));
        }
    }
    let recorded_after = object(row.get("after"));
    let mut files: Vec<String> = recorded_after
        .iter()
        .chain(after.iter())
        .map(|(file, _)| file.to_string())
        .collect();
    files.sort();
    files.dedup();
    for file in files {
        let right = recorded_after
            .get(&file)
            .map(|entry| match object(Some(entry)).get("text") {
                Some(_) => super::replay::entry(&swapped(row, &entry_bytes(Some(entry)))),
                None => entry.clone(),
            });
        let (left, right) = (after.get(&file), right.as_ref());
        if !skipped.contains(&file) && left != right {
            failed.push(format!("{name}: {file} {left:?}, recorded {right:?}"));
        } else if skipped.contains(&file) && left == right {
            failed.push(format!(
                "{name}: {file} is equal, where its difference names it"
            ));
        }
    }
    failed
}

/// `swapped` applies `row`'s `difference.words` pairs in order to `recorded`, replacing each pair's
/// script text with its tool text.
fn swapped(row: &Object, recorded: &[u8]) -> Vec<u8> {
    let Some(difference) = row.get("difference") else {
        return recorded.to_vec();
    };
    let Some(Value::Array(pairs)) = object(Some(difference)).get("words") else {
        return recorded.to_vec();
    };
    let mut text = String::from_utf8_lossy(recorded).into_owned();
    for pair in pairs {
        let pair = array(Some(pair));
        text = text.replace(&string(pair.first()), &string(pair.get(1)));
    }
    text.into_bytes()
}

/// `BASE` identifies the Git commit used to produce the record.
pub(super) const BASE: &str = "e2fd2386a1cbab54c08e3cf25c27a15f8b7832f5";
pub(super) const SCRIPT_BLOB: &str = "6c6ed5860891f8249dce441bfd862da8540253dd";
const DECLARATION_BLOB: &str = "46d4efd1279c4142d5dbb8fb621af3a5971c9df8";
/// The Git blob ID of the record, as
/// `git hash-object crates/kestrike-tools/tests/scan_barriers/replay_recorded.json` prints it from
/// the repository's top. The record holds each case's name beside the words, files and environment
/// that the replay runs and the outputs it compares, so the one ID binds a name to its inputs. A
/// change that states a difference of a case or adds a case states the new ID with it.
const RECORD_BLOB: &str = "8634433a24732644f80e24abccede4114b084356";

/// The record names the base's script and declaration, counts as many cases as its sources state,
/// and has the Git blob ID [`RECORD_BLOB`]. A record in which the case `demangler crlf` keeps its
/// name and its words while its stand-in `crlf` holds the script of `demangler suffix`, or no
/// longer appends a carriage return to each line, keeps every count and every name and passes the
/// replay of each case; it has another blob ID.
#[test]
fn the_record_names_the_base_s_script_and_declaration_and_counts_its_cases() {
    let text = include_str!("replay_recorded.json");
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            text.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    let recorded = object(document().get("recorded"));
    assert_eq!(string(recorded.get("base")), BASE);
    assert_eq!(string(recorded.get("script")), SCRIPT_BLOB);
    let declaration = "verification/barriers/expected.json";
    assert_eq!(
        blob_id::<Sha1>(&entry_bytes(object(document().get("top")).get(declaration))).to_string(),
        DECLARATION_BLOB
    );
    let counted: u64 = object(recorded.get("sources"))
        .iter()
        .map(|(_, count)| match count {
            Value::Integer(count) => count
                .to_string()
                .parse::<u64>()
                .expect("a count fits a u64"),
            other => panic!("a count is an integer, not {other:?}"),
        })
        .sum();
    let cases = array(document().get("cases"));
    assert!(counted > 0);
    assert_eq!(u64::try_from(cases.len()).expect("a count fits"), counted);
    assert_eq!(
        blob_id::<Sha1>(text.as_bytes()).to_string(),
        RECORD_BLOB,
        "the record's bytes"
    );
}

#[test]
fn the_tool_gives_each_recorded_case_the_script_s_streams_exit_code_and_files() {
    let top_files = object(document().get("top"));
    let cases = array(document().get("cases"));
    assert!(!cases.is_empty(), "the record holds cases");
    let mut failed = Vec::new();
    for row in cases {
        let row = object(Some(row));
        let (output, after) = replayed(row, top_files);
        failed.extend(compared(row, &output, &after));
    }
    assert!(
        failed.is_empty(),
        "{} outputs differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn an_altered_exit_or_a_removed_refusal_fails_the_comparison() {
    let top_files = object(document().get("top"));
    let row = array(document().get("cases"))
        .iter()
        .map(|row| object(Some(row)))
        .find(|row| string(row.get("name")) == "declaration refused")
        .expect("the record holds the refused declaration");
    let (output, after) = replayed(row, top_files);
    assert_eq!(compared(row, &output, &after), Vec::<String>::new());
    let mut exited = row.clone();
    exited.insert("exit", Value::Integer(Integer::from(0u64)));
    assert_eq!(compared(&exited, &output, &after).len(), 1);
    let mut silent = row.clone();
    silent.insert("stderr", entry(b""));
    assert_eq!(compared(&silent, &output, &after).len(), 1);
}
