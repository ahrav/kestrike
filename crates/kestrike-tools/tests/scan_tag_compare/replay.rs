//! The replay checks the tools binary against `scripts/scan-tag-compare.py` at [`BASE`]. Each case of
//! `replay_recorded.json` holds the script's words, standard input, environment and files, and the
//! standard output, standard error, exit code and written files that were recorded from the script
//! under `/usr/bin/python3 -B`, in a top whose `root/` held the script's files at [`BASE`]. No code of
//! the tree records the file again. A new expectation stands as a stated difference of its case or
//! in a case of its own, and never in a case's recorded output fields. The replay starts the binary
//! as the last line of
//! `scripts/tool.sh` starts it, `<binary> <root> scan-tag-compare <words>`, for each case in a fresh
//! top with the recording's layout, and checks the binary's results against the recorded ones.
//!
//! The comparison replaces the top's path with `{top}` in each stream and file. For a receipt, the
//! comparison filters digests for the paths in `COMMITTED` from `inputs` and `judges` from `tool`.
//!
//! `replay_recorded.json` contains only cases for script rules the tool preserves.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

pub(super) const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
pub(super) const BASE: &str = "53330bfb84ff594f1984250016f5820057672d2f";
pub(super) const SCRIPT_BLOB: &str = "f0321215cd31768148d112e7dc3f3d1e4d63d231";
pub(super) const SCRIPT: &str = "scripts/scan-tag-compare.py";
pub(super) const DECLARATION: &str = "verification/tag-compare/expected.json";
const COMMITTED: [&str; 5] = [
    "scripts/scan-tag-compare.py",
    "scripts/scan-barriers.py",
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];
pub(super) const SOURCES: [&str; 4] = ["self-test", "lane", "verifier", "generated"];

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("replay_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(super) fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the member {key} is missing"))
}

pub(super) fn text<'a>(object: &'a Object, key: &str) -> &'a str {
    match member(object, key) {
        Value::String(value) => value.to_str().expect("the text is UTF-8"),
        other => panic!("{key} is a text, not {other:?}"),
    }
}

pub(super) fn object<'a>(object: &'a Object, key: &str) -> &'a Object {
    match member(object, key) {
        Value::Object(value) => value,
        other => panic!("{key} is an object, not {other:?}"),
    }
}

pub(super) fn list<'a>(object: &'a Object, key: &str) -> &'a [Value] {
    match member(object, key) {
        Value::Array(items) => items,
        other => panic!("{key} is a list, not {other:?}"),
    }
}

/// `bytes` reads a file or a stream spelled as `{"text": ...}` or `{"hex": ...}`.
pub(super) fn bytes(spelled: &Object) -> Vec<u8> {
    if let Some(Value::String(value)) = spelled.get("text") {
        return value
            .to_str()
            .expect("the text is UTF-8")
            .as_bytes()
            .to_vec();
    }
    let digits = text(spelled, "hex").as_bytes();
    digits
        .chunks(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("hex digits"), 16)
                .expect("hex digits")
        })
        .collect()
}

/// `spelled` writes UTF-8 `bytes` as `{"text": ...}` and any other bytes as `{"hex": ...}`.
pub(super) fn spelled(bytes: &[u8]) -> Value {
    let mut spelled = Object::new();
    match std::str::from_utf8(bytes) {
        Ok(value) => spelled.insert("text", Value::String(value.into())),
        Err(_) => {
            let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            spelled.insert("hex", Value::String(digits.as_str().into()));
        }
    }
    Value::Object(spelled)
}

/// `Top` owns one case's directory under the scratch root. On drop, `Top` attempts to remove the tree
/// and ignores a failed removal.
pub(super) struct Top(pub(super) PathBuf);

impl Drop for Top {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn top_text(top: &Path) -> &str {
    top.to_str().expect("the top's path is UTF-8")
}

pub(super) fn placed(value: &str, top: &Path) -> String {
    value.replace("{top}", top_text(top))
}

/// `unplaced` writes `{top}` in place of each occurrence of the top's path in `bytes`.
fn unplaced(bytes: &[u8], top: &Path) -> Vec<u8> {
    let needle = top_text(top).as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(needle) {
            out.extend_from_slice(b"{top}");
            at += needle.len();
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// When `mode & 0o111 != 0`, `written` passes `contents` as UTF-8 text to `super::script`, which writes
/// the executable in a child process. The writer child holds the executable's only writable descriptor
/// and exits before `super::script` returns, so a run can start the executable. Otherwise, `written`
/// supplies `mode` to `OpenOptions`.
pub(super) fn written(path: &Path, contents: &[u8], mode: u32) {
    let parent = path.parent().expect("a file's path has a parent");
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .unwrap_or_else(|error| panic!("{}: {error}", parent.display()));
    if mode & 0o111 != 0 {
        super::script(
            path,
            std::str::from_utf8(contents).expect("an executable stand-in is a text"),
        );
        return;
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .and_then(|mut file| file.write_all(contents))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `case_files` returns each file's path, contents and mode. The contents are a text with `{top}`
/// replaced by the top's path, or the bytes that its hexadecimal digits spell.
fn case_files(case: &Object, top: &Path) -> Vec<(String, Vec<u8>, u32)> {
    object(case, "files")
        .iter()
        .map(|(path, spec)| {
            let Value::Object(spec) = spec else {
                panic!("a file is an object, not {spec:?}")
            };
            let contents = match spec.get("text") {
                Some(_) => placed(text(spec, "text"), top).into_bytes(),
                None => bytes(spec),
            };
            let mode = if spec.get("mode").is_some() {
                0o700
            } else {
                0o600
            };
            (
                path.to_str().expect("a UTF-8 path").to_owned(),
                contents,
                mode,
            )
        })
        .collect()
}

/// `staged` makes a fresh top that holds `root` under `root/`, where the case's own `root` files take
/// the place of those of the same path. `staged` creates `home/` before writing the case's files
/// relative to the top.
pub(super) fn staged(root: &[(String, Vec<u8>)], case: &Object) -> Top {
    let top = Top(make_temp_dir("replay-", scratch_root()).expect("the case's top is made"));
    DirBuilder::new()
        .mode(0o700)
        .create(top.0.join("home"))
        .expect("the home is made");
    let replaced = object(case, "root");
    for (path, contents) in root {
        if replaced.get(path).is_none() {
            written(&top.0.join("root").join(path), contents, 0o600);
        }
    }
    for (path, spec) in replaced.iter() {
        let Value::Object(spec) = spec else {
            panic!("a root file is an object, not {spec:?}")
        };
        let path = path.to_str().expect("a UTF-8 path");
        written(&top.0.join("root").join(path), &bytes(spec), 0o600);
    }
    for (path, contents, mode) in case_files(case, &top.0) {
        written(&top.0.join(path), &contents, mode);
    }
    if case.get("repository").is_some() {
        committed(&top.0);
    }
    top
}

/// `committed` makes the top's `root/` a Git repository whose `HEAD` is one empty commit of a fixed
/// author, committer, date and message, so its object id is the same at every run.
fn committed(top: &Path) {
    let stamp = "2026-12-08T00:00:00+00:00";
    for words in [
        &["init", "-q", "."][..],
        &[
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "replay",
        ][..],
    ] {
        let status = crate::git_support::unmaintained(&mut Command::new("/usr/bin/git"))
            .args(words)
            .current_dir(top.join("root"))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", top.join("home"))
            .env("GIT_CEILING_DIRECTORIES", top)
            .envs(["GIT_AUTHOR", "GIT_COMMITTER"].iter().flat_map(|who| {
                [
                    (format!("{who}_NAME"), "replay"),
                    (format!("{who}_EMAIL"), "replay@example.invalid"),
                    (format!("{who}_DATE"), stamp),
                ]
            }))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git starts");
        assert!(status.success(), "git {words:?} in the case's root");
    }
}

/// One run's standard output and standard error, each with `{top}` in place of the top's path, and
/// its exit.
pub(super) struct Ran {
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    pub(super) exit: String,
}

/// `ran` starts `program` with `leading` followed by the case's words. `timeout` sends `SIGTERM` after
/// 120 seconds and `SIGKILL` if the program still runs 10 seconds later. The run's working directory
/// is the top, its standard input the case's, and its environment `PATH`, `LANG`, `HOME`,
/// `GIT_CEILING_DIRECTORIES` at the top, `PYTHONDONTWRITEBYTECODE` and the case's own variables.
pub(super) fn ran(program: &str, leading: &[OsString], case: &Object, top: &Path) -> Ran {
    let mut command = Command::new("/usr/bin/timeout");
    command
        .args(["--kill-after=10", "120", program])
        .args(leading);
    for word in list(case, "args") {
        let Value::String(word) = word else {
            panic!("a word is a text, not {word:?}")
        };
        command.arg(placed(word.to_str().expect("a UTF-8 word"), top));
    }
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("HOME", top.join("home"))
        .env("GIT_CEILING_DIRECTORIES", top)
        .env("PYTHONDONTWRITEBYTECODE", "1");
    for (name, value) in object(case, "env").iter() {
        let Value::String(value) = value else {
            panic!("a variable is a text, not {value:?}")
        };
        command.env(
            name.to_str().expect("a UTF-8 name"),
            placed(value.to_str().expect("a UTF-8 value"), top),
        );
    }
    let mut child = command
        .current_dir(top)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the run starts");
    let mut stdin = child.stdin.take().expect("the input is piped");
    let input = text(case, "stdin").as_bytes().to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child.wait_with_output().expect("the run ends");
    match writer.join().expect("the writer returns") {
        Err(error) if error.kind() != std::io::ErrorKind::BrokenPipe => {
            panic!("the input: {error}")
        }
        _ => {}
    }
    let exit = match output.status.code() {
        Some(code) => code.to_string(),
        None => format!("{:?}", output.status),
    };
    Ran {
        stdout: unplaced(&output.stdout, top),
        stderr: unplaced(&output.stderr, top),
        exit,
    }
}

/// For a UTF-8 JSON object, `receipt_digest` removes `COMMITTED` keys from `inputs`, updates each
/// remaining entry whose file it can read in `directory` to that file's digest with `{top}` in place
/// of the top's path, then removes `tool.judges` before hashing the `json::line_sorted`
/// serialization. For all other bytes, `receipt_digest` hashes the bytes themselves.
fn receipt_digest(bytes: &[u8], directory: &Path, top: &Path, case: &Object) -> String {
    let Some(Ok(Value::Object(mut receipt))) = std::str::from_utf8(bytes).ok().map(json::parse)
    else {
        return hexdigest(bytes);
    };
    if let Some(Value::Object(inputs)) = receipt.get_mut("inputs") {
        for path in COMMITTED {
            inputs.remove(path);
        }
        let names: Vec<String> = inputs
            .iter()
            .filter_map(|(name, _)| name.to_str().map(str::to_owned))
            .collect();
        for name in names {
            if let Ok(contents) = fs::read(directory.join(&name)) {
                inputs.insert(
                    name.as_str(),
                    Value::String(
                        hexdigest(&compared(case, &unplaced(&contents, top)))
                            .as_str()
                            .into(),
                    ),
                );
            }
        }
    }
    if let Some(Value::Object(tool)) = receipt.get_mut("tool") {
        tool.remove("judges");
    }
    hexdigest(json::line_sorted(&Value::Object(receipt)).as_bytes())
}

/// `outputs` digests each regular file under the top, outside `root/` and `home/`, that the case's
/// files omit or whose contents differ from the case's copy. Paths from the top key the digests and
/// name each such file's text, which `outputs` returns beside them.
pub(super) fn outputs(case: &Object, top: &Path) -> (Object, Vec<(String, String)>) {
    let inputs = case_files(case, top);
    let (mut digests, mut texts, mut pending) =
        (Object::new(), Vec::new(), vec![top.to_path_buf()]);
    while let Some(directory) = pending.pop() {
        let mut entries: Vec<_> = fs::read_dir(&directory)
            .expect("the directory is read")
            .map(|entry| entry.expect("the entry is read").path())
            .collect();
        entries.sort();
        for path in entries {
            let relative = path
                .strip_prefix(top)
                .expect("under the top")
                .to_str()
                .expect("UTF-8")
                .to_owned();
            let kind = fs::symlink_metadata(&path)
                .expect("the entry's type is read")
                .file_type();
            if kind.is_dir() && relative != "root" && relative != "home" {
                pending.push(path);
            } else if kind.is_file() {
                let contents = fs::read(&path).expect("the file is read");
                if inputs
                    .iter()
                    .any(|(name, held, _)| *name == relative && *held == contents)
                {
                    continue;
                }
                let contents = compared(case, &unplaced(&contents, top));
                let digest = if relative.ends_with("receipt.json") {
                    receipt_digest(
                        &contents,
                        path.parent().expect("a file has a parent"),
                        top,
                        case,
                    )
                } else {
                    hexdigest(&contents)
                };
                texts.push((
                    relative.clone(),
                    String::from_utf8_lossy(&contents).into_owned(),
                ));
                digests.insert(relative.as_str(), Value::String(digest.as_str().into()));
            }
        }
    }
    (digests, texts)
}

/// For `difference == "usage"`, `USAGE` updates the recorded program name and lists the two commands
/// the tool adds.
const USAGE: [(&str, &str); 3] = [
    ("scan-tag-compare.py", "scan-tag-compare"),
    (
        "{limits,select,identity,scan,judge}",
        "{limits,select,identity,scan,judge,derive,callers-gaps}",
    ),
    (
        "'scan', 'judge')",
        "'scan', 'judge', 'derive', 'callers-gaps')",
    ),
];

/// For UTF-8 input with `difference == "usage"`, `compared` joins whitespace-separated tokens with one
/// ASCII space. For `json-statement`, `compared` replaces each `STATEMENT` match with `{json}`. For
/// `write-refusal`, `compared` removes the first `refused: ` and everything after it on each line
/// that holds it, then joins the lines with a line feed.
fn compared(case: &Object, bytes: &[u8]) -> Vec<u8> {
    let (Some(Value::String(name)), Ok(text)) =
        (case.get("difference"), std::str::from_utf8(bytes))
    else {
        return bytes.to_vec();
    };
    match name.to_str() {
        Some("usage") => text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .into_bytes(),
        Some("json-statement") => STATEMENT
            .replace_all(text, "{json}")
            .into_owned()
            .into_bytes(),
        Some("write-refusal") => text
            .lines()
            .map(|line| line.split_once("refused: ").map_or(line, |(head, _)| head))
            .collect::<Vec<_>>()
            .join("\n")
            .into_bytes(),
        _ => bytes.to_vec(),
    }
}

static STATEMENT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"(Expecting [^:\n]*|Extra data|Unterminated string starting at|Invalid control character at",
        r"|Invalid \\escape|Invalid \\uXXXX escape): line \d+ column \d+ \(char \d+\)",
        r"|expected [^\n]*? at byte \d+",
    ))
    .expect("the pattern compiles")
});

/// `stream` returns the recorded bytes for `key`, adjusted according to `case["difference"]`. For
/// `usage`, `stream` applies `USAGE`. For `traceback` on `stderr`, it replaces the traceback with a
/// line starting with `scan-tag-compare: `, followed by the text after the first `: ` on the last
/// line, or the whole last line if it lacks `: `.
fn stream(case: &Object, key: &str) -> Vec<u8> {
    let recorded = spelled_bytes(member(case, key));
    let difference = match case.get("difference") {
        Some(Value::String(name)) => name.to_str().expect("a UTF-8 name"),
        _ => return recorded,
    };
    let text = String::from_utf8(recorded).expect("a stream under a stated difference is UTF-8");
    match difference {
        "usage" => USAGE
            .iter()
            .fold(text, |text, (from, to)| text.replace(from, to))
            .into_bytes(),
        "traceback" if key == "stderr" => {
            let at = text
                .find("Traceback (most recent call last):\n")
                .expect("the stream holds a traceback");
            let last = text.trim_end().lines().last().expect("a last line");
            let message = last.split_once(": ").map_or(last, |(_, message)| message);
            format!("{}scan-tag-compare: {message}\n", &text[..at]).into_bytes()
        }
        "traceback" | "json-statement" | "write-refusal" => text.into_bytes(),
        other => panic!("an unknown stated difference {other}"),
    }
}

fn spelled_bytes(value: &Value) -> Vec<u8> {
    match value {
        Value::Object(spelled) => bytes(spelled),
        other => panic!("a stream is an object, not {other:?}"),
    }
}

/// `mismatches` names each of the run's standard output, standard error, exit and written files that
/// differs from the case's expected one.
pub(super) fn mismatches(case: &Object, ran: &Ran, written: &Object) -> Vec<String> {
    let mut found = Vec::new();
    for (key, got) in [("stdout", &ran.stdout), ("stderr", &ran.stderr)] {
        let (want, got) = (compared(case, &stream(case, key)), compared(case, got));
        if want != got {
            found.push(format!(
                "{key}: the script {:?}, the tool {:?}",
                String::from_utf8_lossy(&want),
                String::from_utf8_lossy(&got)
            ));
        }
    }
    match member(case, "exit") {
        Value::String(want) if want.to_str() == Some(ran.exit.as_str()) => {}
        want => found.push(format!("exit: the script {want:?}, the tool {}", ran.exit)),
    }
    match member(case, "written") {
        Value::Object(want) if want == written => {}
        want => found.push(format!(
            "written: the script {want:?}, the tool {written:?}"
        )),
    }
    found
}

fn got<'a>(object: &'a Object, key: &str) -> Result<&'a Value, String> {
    object
        .get(key)
        .ok_or_else(|| format!("the member {key} is missing"))
}

/// The members every recorded case holds.
const CASE_MEMBERS: [&str; 11] = [
    "name", "source", "args", "stdin", "env", "files", "root", "stdout", "stderr", "exit",
    "written",
];

/// `checked` returns the count of cases of `document`, or why the replay refuses it: a provenance
/// other than [`BASE`] and [`SCRIPT_BLOB`], no case, a case short of a member of `CASE_MEMBERS`, a
/// repeated name, or a source whose count of cases differs from the count `recorded.counts` gives.
pub(super) fn checked(document: &Object) -> Result<usize, String> {
    let Value::Object(recorded) = got(document, "recorded")? else {
        return Err("recorded is no object".to_owned());
    };
    if got(recorded, "base")? != &Value::String(BASE.into()) {
        return Err(format!("the record names another base than {BASE}"));
    }
    match got(recorded, "blobs")? {
        Value::Object(blobs) if blobs.get(SCRIPT) == Some(&Value::String(SCRIPT_BLOB.into())) => {}
        _ => {
            return Err(format!(
                "the record names another blob of {SCRIPT} than {SCRIPT_BLOB}"
            ));
        }
    }
    let Value::Array(cases) = got(document, "cases")? else {
        return Err("cases is no list".to_owned());
    };
    if cases.is_empty() {
        return Err("the record holds no case".to_owned());
    }
    let mut names = std::collections::BTreeSet::new();
    let mut counts = std::collections::BTreeMap::new();
    for case in cases {
        let Value::Object(case) = case else {
            return Err("a case is no object".to_owned());
        };
        for key in CASE_MEMBERS {
            got(case, key).map_err(|missing| format!("a case: {missing}"))?;
        }
        if !names.insert(json::line(got(case, "name")?)) {
            return Err(format!(
                "the name {} repeats",
                json::line(got(case, "name")?)
            ));
        }
        *counts
            .entry(json::line(got(case, "source")?))
            .or_insert(0_usize) += 1;
    }
    let Value::Object(declared) = got(recorded, "counts")? else {
        return Err("counts is no object".to_owned());
    };
    for source in SOURCES {
        let held = counts
            .remove(&json::line(&Value::String(source.into())))
            .unwrap_or(0);
        if got(declared, source)? != &Value::String(held.to_string().as_str().into()) {
            return Err(format!(
                "the source {source} holds {held} cases, not the count recorded"
            ));
        }
    }
    if !counts.is_empty() {
        return Err(format!("cases of another source: {counts:?}"));
    }
    Ok(cases.len())
}

pub(super) fn document() -> &'static Object {
    &RECORDED
}

pub(super) fn replay_root() -> Vec<(String, Vec<u8>)> {
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut root = vec![(
        DECLARATION.to_owned(),
        spelled_bytes(member(object(&RECORDED, "recorded"), "declaration")),
    )];
    for path in COMMITTED {
        if let Ok(contents) = fs::read(tree.join(path)) {
            root.push((path.to_owned(), contents));
        }
    }
    root
}

fn cases(document: &Object) -> impl Iterator<Item = &Object> {
    list(document, "cases").iter().map(|case| match case {
        Value::Object(case) => case,
        other => panic!("a case is an object, not {other:?}"),
    })
}

/// `replayed` runs the tool on `case` and returns what differs from the case's expected results.
fn replayed(root: &[(String, Vec<u8>)], case: &Object) -> Vec<String> {
    let top = staged(root, case);
    let leading = [
        top.0.join("root").into_os_string(),
        OsString::from("scan-tag-compare"),
    ];
    let run = ran(BINARY, &leading, case, &top.0);
    let (written, texts) = outputs(case, &top.0);
    let mut found = mismatches(case, &run, &written);
    if !found.is_empty() {
        found.extend(
            texts
                .into_iter()
                .map(|(path, text)| format!("the tool wrote {path}: {text:.2000}")),
        );
    }
    found
}

#[test]
fn the_tool_replays_every_recorded_case_of_the_script() {
    let recorded_text = include_str!("replay_recorded.json");
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            recorded_text.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    let count = checked(&RECORDED).expect("the record holds a replay");
    let root = replay_root();
    let mut executed = 0;
    let mut failed = Vec::new();
    for case in cases(&RECORDED) {
        let found = replayed(&root, case);
        executed += 1;
        if !found.is_empty() {
            failed.push(format!("{}:\n  {}", text(case, "name"), found.join("\n  ")));
        }
    }
    assert_eq!(executed, count);
    assert!(
        failed.is_empty(),
        "{} of {count} cases differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

fn named(name: &str) -> Object {
    cases(&RECORDED)
        .find(|case| text(case, "name") == name)
        .unwrap_or_else(|| panic!("the record holds the case {name}"))
        .clone()
}

#[test]
fn the_replay_fails_where_a_verdict_changes_or_a_refusal_is_removed() {
    let root = replay_root();
    let (credited, refused) = (
        named("fixture-aarch64-decision-early-return"),
        named("callers-101"),
    );
    assert_eq!(
        (replayed(&root, &credited), replayed(&root, &refused)),
        (Vec::<String>::new(), Vec::new())
    );
    let mut changed = credited.clone();
    changed.insert("exit", Value::String("1".into()));
    assert_eq!(text(&credited, "exit"), "0");
    assert!(!replayed(&root, &changed).is_empty());
    let mut removed = refused.clone();
    assert!(
        String::from_utf8_lossy(&bytes(object(&refused, "stderr")))
            .contains("the callers exited 101")
    );
    removed.insert("stderr", spelled(b""));
    assert!(!replayed(&root, &removed).is_empty());
}

fn edited(edit: impl Fn(&mut Vec<Value>, &mut Object)) -> Result<usize, String> {
    let mut document = RECORDED.clone();
    let Some(Value::Array(mut held)) = document.remove("cases") else {
        panic!("the record holds cases")
    };
    let Some(Value::Object(mut recorded)) = document.remove("recorded") else {
        panic!("the record holds its provenance")
    };
    edit(&mut held, &mut recorded);
    document.insert("recorded", Value::Object(recorded));
    document.insert("cases", Value::Array(held));
    checked(&document)
}

#[test]
fn the_replay_refuses_a_missing_row_or_output_another_provenance_and_no_case() {
    assert!(checked(&RECORDED).is_ok());
    let refusals = [
        edited(|held, _| drop(held.pop())),
        edited(|held, _| held.clear()),
        edited(|held, _| {
            if let Some(Value::Object(case)) = held.first_mut() {
                case.remove("stdout");
            }
        }),
        edited(|_, recorded| {
            recorded.insert("base", Value::String("0".repeat(40).as_str().into()))
        }),
        edited(|_, recorded| {
            if let Some(Value::Object(blobs)) = recorded.get_mut("blobs") {
                blobs.insert(SCRIPT, Value::String("0".repeat(40).as_str().into()));
            }
        }),
    ];
    assert!(refusals.iter().all(Result::is_err), "{refusals:?}");
}
