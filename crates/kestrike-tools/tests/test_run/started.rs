//! Each row of `started_recorded.json` holds a start of `scripts/reproduce-test.py`, recorded from
//! the script at the commit named in the recording header, or a reading of the script's parser for
//! the key query. The cases start `bash scripts/tool.sh reproduce-test` in a Git tree of their own,
//! whose launcher execs the test binary, using the recorded stand-ins, and compare standard output,
//! standard error, the exit code and the generated files with the row's expectations.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};

use super::recorded::{array, object, string};
use crate::pre_push_checks::push::{fresh, top};
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(300);
const SCRIPT: &str = "scripts/reproduce-test.py";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("started_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

fn head() -> &'static Object {
    object(DOCUMENT.get("recorded"))
}

const GIT_ENV: [(&str, &str); 4] = [
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z"),
];

/// A scratch directory with the document's stand-ins, the package root `pkg` and the Git tree
/// `tree`, which holds the launcher in one commit. Its drop removes the directory.
struct State(PathBuf);

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl State {
    fn new() -> Self {
        let state = State(fresh(scratch_root(), "started-"));
        let dir = &state.0;
        for sub in ["pkg", "bin", "tree/scripts"] {
            fs::create_dir_all(dir.join(sub)).expect("the state's directories are made");
        }
        executable(&dir.join("bin/cargo"), &string(head().get("cargo")));
        executable(&dir.join("bin/rustc"), &string(head().get("rustc")));
        for name in ["kestrike", "store_history"] {
            executable(&dir.join(name), &string(head().get("executable")));
        }
        executable(
            &dir.join("tree/scripts/tool.sh"),
            &string(head().get("launcher")),
        );
        for words in [
            &["init", "-q"][..],
            &["add", "scripts/tool.sh"],
            &["commit", "-q", "-m", "init"],
        ] {
            let mut git = Command::new("git");
            git.args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
                "-C",
            ])
            .arg(dir.join("tree"))
            .args(words)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .envs(GIT_ENV)
            .stdin(Stdio::null());
            let done = bounded(git, LIMIT);
            assert!(
                done.status.success(),
                "git {words:?}: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        }
        state
    }

    /// `start` runs `bash scripts/tool.sh reproduce-test` with `words` in the tree, under the
    /// recorder's environment with `TOOL_UNDER_TEST` set to the test binary, and returns the exit
    /// and both streams with the state's path written as `<state>`.
    fn start(&self, words: &[String]) -> (Option<i32>, String, String) {
        let mut command = Command::new("bash");
        command
            .arg("scripts/tool.sh")
            .arg("reproduce-test")
            .args(
                words
                    .iter()
                    .map(|word| word.replace("<state>", &self.0.to_string_lossy())),
            )
            .current_dir(self.0.join("tree"))
            .env_clear()
            .envs(GIT_ENV)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.0.join("bin").display()),
            )
            .env("FAKE_STATE", &self.0)
            .env("HOME", &self.0)
            .env("TOOL_UNDER_TEST", TOOL)
            .stdin(Stdio::null());
        let done = bounded(command, LIMIT);
        let text = |bytes: &[u8]| self.marked(&String::from_utf8_lossy(bytes));
        (done.status.code(), text(&done.stdout), text(&done.stderr))
    }

    /// `marked` replaces the state's path with `<state>` and maps the values of `started` and
    /// `seconds` to `<clock>` and those of `cpu` and `uname` to `<host>`, matching the recorder's
    /// markers.
    fn marked(&self, text: &str) -> String {
        let text = text.replace(&*self.0.to_string_lossy(), "<state>");
        let mut lines = Vec::new();
        for line in text.split_inclusive('\n') {
            let indent = line.len() - line.trim_start().len();
            let key = [
                ("\"started\": ", "<clock>"),
                ("\"seconds\": ", "<clock>"),
                ("\"cpu\": ", "<host>"),
                ("\"uname\": ", "<host>"),
            ]
            .into_iter()
            .find(|(key, _)| line.trim_start().starts_with(key));
            match key {
                Some((key, mark)) => {
                    let tail = if line.trim_end().ends_with(',') {
                        ","
                    } else {
                        ""
                    };
                    let end = if line.ends_with('\n') { "\n" } else { "" };
                    lines.push(format!("{}{key}\"{mark}\"{tail}{end}", &line[..indent]));
                }
                None => lines.push(line.to_owned()),
            }
        }
        lines.concat()
    }

    fn files(&self) -> Vec<(String, String)> {
        let artifacts = self.0.join("artifacts");
        let mut found = Vec::new();
        let Ok(directories) = fs::read_dir(&artifacts) else {
            return found;
        };
        for directory in directories {
            let directory = directory.expect("the artifacts directory lists").path();
            for file in fs::read_dir(&directory).expect("the run directory lists") {
                let path = file.expect("the run directory lists").path();
                let name = format!(
                    "{}/{}",
                    directory.file_name().expect("a name").to_string_lossy(),
                    path.file_name().expect("a name").to_string_lossy()
                );
                let text =
                    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"));
                found.push((name, self.marked(&text)));
            }
        }
        found.sort();
        found
    }
}

fn words(value: Option<&Value>) -> Vec<String> {
    array(value).iter().map(|word| string(Some(word))).collect()
}

fn exit_of(value: Option<&Value>) -> Option<i32> {
    match value {
        Some(Value::Integer(code)) => code.to_string().parse().ok(),
        other => panic!("an exit is an integer, not {other:?}"),
    }
}

fn refused_words(stderr: &str) -> Option<&str> {
    stderr
        .trim_end()
        .lines()
        .last()?
        .strip_prefix("reproduce-test.py: error: ")
}

/// `replayed_start` compares the tool's exit code, output streams and generated files with `row`.
/// When the script rejects the arguments, `replayed_start` checks for the tool's usage prefix and
/// the recorded error message. It applies the header's `library.replace` pairs to the expected text
/// of each file whose path ends in `/artifact.json`.
fn replayed_start(state: &State, row: &Object) {
    let name = string(row.get("name"));
    fs::write(state.0.join("known"), string(row.get("known"))).expect("the listed test is written");
    let _ = fs::remove_dir_all(state.0.join("artifacts"));
    let (code, stdout, stderr) = state.start(&words(row.get("argv")));
    assert_eq!(code, exit_of(row.get("exit")), "{name}: {stdout}{stderr}");
    assert_eq!(stdout, string(row.get("stdout")), "{name}");
    let recorded = string(row.get("stderr"));
    match refused_words(&recorded) {
        Some(words) => {
            assert!(
                stderr.starts_with("usage: reproduce-test [-h] "),
                "{name}: {stderr}"
            );
            let line = format!("\nreproduce-test: error: {words}\n");
            assert!(stderr.ends_with(&line), "{name}: {stderr}");
        }
        None => assert_eq!(stderr, recorded, "{name}"),
    }
    let pairs = array(object(head().get("library")).get("replace"));
    let mut wanted: Vec<(String, String)> = object(row.get("files"))
        .iter()
        .map(|(file, text)| {
            let mut text = string(Some(text));
            if file.to_string().ends_with("/artifact.json") {
                for pair in pairs {
                    if let [from, to] = array(Some(pair)) {
                        text = text.replace(&string(Some(from)), &string(Some(to)));
                    }
                }
            }
            (file.to_string(), text)
        })
        .collect();
    wanted.sort();
    assert_eq!(state.files(), wanted, "{name}");
}

/// `replayed_query` prepends `--registry-key` to the row's `argv`. A row with `key` expects exit 0,
/// stdout holding the JSON object of the key's `target` and `id` and the document's `reported`,
/// and an empty stderr. A row without `key` expects the row's `exit` and an empty stdout, and a
/// stderr that starts with the usage and ends with the error line of `refusal`.
fn replayed_query(state: &State, row: &Object) {
    let name = string(row.get("name"));
    let mut argv = vec!["--registry-key".to_owned()];
    argv.extend(words(row.get("argv")));
    let (code, stdout, stderr) = state.start(&argv);
    match row.get("key") {
        Some(key) => {
            let [target, id] = array(Some(key)) else {
                panic!("{name}: a key is a pair");
            };
            let mut wanted = Object::new();
            wanted.insert("target", target.clone());
            wanted.insert("id", id.clone());
            wanted.insert(
                "reported",
                Value::Object(object(DOCUMENT.get("reported")).clone()),
            );
            let wanted = json::dump(&Value::Object(wanted));
            assert_eq!(
                (code, stdout, stderr),
                (Some(0), wanted, String::new()),
                "{name}"
            );
        }
        None => {
            assert_eq!(
                (code, stdout.as_str()),
                (exit_of(row.get("exit")), ""),
                "{name}"
            );
            assert!(
                stderr.starts_with("usage: reproduce-test [-h] "),
                "{name}: {stderr}"
            );
            let line = format!("\nreproduce-test: error: {}\n", string(row.get("refusal")));
            assert!(stderr.ends_with(&line), "{name}: {stderr}");
        }
    }
}

const STARTS: [&str; 3] = [
    "a usable recipe in the lane's form",
    "a recipe whose test the listing does not name",
    "a recipe with no attempts option",
];

const QUERIES: [&str; 4] = [
    "an integration target",
    "a library target of a package with a dash",
    "a recipe with no attempts option",
    "an attempts value that int refuses",
];

fn rows(member: &str) -> Vec<&'static Object> {
    array(DOCUMENT.get(member))
        .iter()
        .map(|row| object(Some(row)))
        .collect()
}

/// The test requires the recorded names to match `STARTS` and `QUERIES` in order, so an empty or
/// truncated corpus fails here.
#[test]
fn each_recorded_start_and_query_stands_in_the_replay() {
    for (member, named) in [("starts", &STARTS[..]), ("queries", &QUERIES[..])] {
        let recorded: Vec<String> = rows(member)
            .iter()
            .map(|row| string(row.get("name")))
            .collect();
        assert_eq!(recorded, named, "{member}");
    }
}

#[test]
fn each_recorded_start_gives_the_script_s_streams_exit_and_files() {
    let state = State::new();
    for row in rows("starts") {
        replayed_start(&state, row);
    }
}

#[test]
fn each_recorded_query_gives_the_script_s_key_or_refusal() {
    let state = State::new();
    for row in rows("queries") {
        replayed_query(&state, row);
    }
}

fn with_member(row: &Object, key: &str, value: Value) -> Object {
    let mut row = row.clone();
    row.insert(key, value);
    row
}

#[test]
fn the_replay_refuses_a_row_whose_recorded_member_differs() {
    let state = State::new();
    let usable = rows("starts")[0];
    let mut files = object(usable.get("files")).clone();
    let (file, _) = files.iter().next().expect("the row writes a file").clone();
    files.insert(file, Value::String("another text\n".into()));
    let starts = [
        with_member(usable, "exit", Value::Integer(1u64.into())),
        with_member(
            usable,
            "stdout",
            Value::String("reproduced: on attempt 1\n".into()),
        ),
        with_member(usable, "files", Value::Object(files)),
    ];
    for row in &starts {
        let replay = catch_unwind(AssertUnwindSafe(|| replayed_start(&state, row)));
        assert!(
            replay.is_err(),
            "the replay refuses {}",
            json::text(&Value::Object(row.clone()))
        );
    }
    let key = rows("queries")[0];
    let changed = with_member(
        key,
        "key",
        Value::Array(vec![
            Value::String("store_history".into()),
            Value::String("another".into()),
        ]),
    );
    let replay = catch_unwind(AssertUnwindSafe(|| replayed_query(&state, &changed)));
    assert!(replay.is_err(), "the replay refuses a key of another id");
    replayed_start(&state, usable);
    replayed_query(&state, key);
}

/// `git` runs Git in the checkout with `words` and returns whether it exited 0 and its trimmed
/// standard output.
fn git(words: &[&str]) -> (bool, String) {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(top())
        .args(words)
        .stdin(Stdio::null());
    let done = bounded(command, LIMIT);
    (
        done.status.success(),
        String::from_utf8_lossy(&done.stdout).trim().to_owned(),
    )
}

/// `truncated` holds where the checkout is a shallow repository whose object store lacks the
/// commit `commit`. A checkout with its whole history is no shallow repository, so `truncated` is
/// false there for every commit.
fn truncated(commit: &str) -> bool {
    git(&["rev-parse", "--is-shallow-repository"]) == (true, "true".to_owned())
        && !git(&["cat-file", "-e", &format!("{commit}^{{commit}}")]).0
}

/// `provenance` accepts `HEAD` or any ancestor of `HEAD` as `commit`, provided that, when `blob`
/// is `Some(id)`, `commit` has blob `id` at `scripts/reproduce-test.py`.
///
/// # Errors
///
/// `provenance` returns its own message where the ancestry check fails, and on a failed blob lookup
/// or a mismatch a message with the path, Git's trimmed stdout and the expected blob id.
fn provenance(commit: &str, blob: Option<&str>) -> Result<(), String> {
    if !git(&["merge-base", "--is-ancestor", commit, "HEAD"]).0 {
        return Err(format!("{commit} is no ancestor of the checkout's head"));
    }
    match blob {
        None => Ok(()),
        Some(blob) => match git(&["rev-parse", &format!("{commit}:{SCRIPT}")]) {
            (true, found) if found == blob => Ok(()),
            (_, found) => Err(format!(
                "{commit} holds {found:?} at {SCRIPT}, where the document names {blob}"
            )),
        },
    }
}

fn document(text: &str) -> Object {
    match json::parse(text).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
}

#[test]
fn each_recorded_document_names_a_commit_of_the_history_and_the_script_s_blob_there() {
    let documents = [
        include_str!("../../src/test_run/command_recorded.json"),
        include_str!("attempts_recorded.json"),
        include_str!("endings_recorded.json"),
        include_str!("test_run_recorded.json"),
        include_str!("started_recorded.json"),
    ];
    for text in documents {
        let document = document(text);
        let head = object(document.get("recorded"));
        let commit = string(head.get("commit"));
        if truncated(&commit) {
            eprintln!("{commit}: left out, the shallow checkout holds no such commit");
            continue;
        }
        let blob = ["blobs", "loaded"]
            .iter()
            .find_map(|member| head.get(member))
            .map(|blobs| string(object(Some(blobs)).get(SCRIPT)))
            .or_else(|| head.get("script_blob").map(|blob| string(Some(blob))));
        assert_eq!(provenance(&commit, blob.as_deref()), Ok(()), "{commit}");
        if let Some(blob) = blob {
            let first = if blob.starts_with('0') { "1" } else { "0" };
            let wrong = format!("{first}{}", &blob[1..]);
            assert!(
                provenance(&commit, Some(&wrong)).is_err(),
                "{commit} {wrong}"
            );
        }
    }
    assert!(
        provenance(&"0".repeat(40), None).is_err(),
        "a commit outside the history"
    );
}
