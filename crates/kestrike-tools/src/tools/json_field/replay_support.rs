//! The replay of a recorded document: [`replay`] gives each row's files to a directory of its
//! own, runs the Rust form on the row's words there and compares what it gives with what the
//! row's Python program gave on the same files.
//!
//! A recorded document holds under `common` the files of every row's directory, which a row's
//! own file of the same path replaces, under `recorded` the commit whose inline program each row ran, the
//! interpreter's release, the command and each program's text, and under `rows` one object for
//! each run: its `name`, the `program`, the `argv` the program got, the `files` and `dirs` of
//! its directory, its `env`, the `tool` words of the Rust form, and the program's `stdout`,
//! `stderr` and `code` with the files it left under `written`. A file of a directory named `bin`
//! or `tools` whose name holds no dot is a stand-in for a command the program starts, made
//! executable. A row whose program
//! ended in a traceback holds the traceback's last line under `raised` in the place of
//! `stderr`. `{dir}` stands for the row's directory in every text.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::document::Stop;
use crate::fixtures::tests::script;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;

/// One row of a recorded document and the directory that holds its files.
pub(crate) struct Row<'r> {
    pub(crate) name: &'r str,
    pub(crate) row: &'r Object,
    pub(crate) dir: &'r Path,
}

impl Row<'_> {
    fn placed(&self, text: &str) -> String {
        text.replace(
            "{dir}",
            self.dir.to_str().expect("the scratch path is UTF-8"),
        )
    }

    /// The row's text at `key` with the row's directory in the place of `{dir}`.
    pub(crate) fn text(&self, key: &str) -> Option<String> {
        match self.row.get(key)? {
            Value::String(text) => Some(self.placed(text.to_str().expect("a recorded text"))),
            other => panic!("{}: {key} is {other:?}", self.name),
        }
    }

    /// The row's `tool` words with the row's directory in the place of `{dir}`.
    pub(crate) fn words(&self) -> Vec<OsString> {
        self.list("tool").into_iter().map(OsString::from).collect()
    }

    /// The texts of the row's list at `key`, or none where the row has no such member.
    pub(crate) fn list(&self, key: &str) -> Vec<String> {
        let Some(Value::Array(items)) = self.row.get(key) else {
            return Vec::new();
        };
        items
            .iter()
            .map(|item| match item {
                Value::String(text) => self.placed(text.to_str().expect("a recorded word")),
                other => panic!("{}: {key} holds {other:?}", self.name),
            })
            .collect()
    }

    /// The value of `name` in the row's `env`.
    pub(crate) fn env(&self, name: &str) -> Option<String> {
        let Some(Value::Object(env)) = self.row.get("env") else {
            return None;
        };
        match env.get(name)? {
            Value::String(text) => Some(self.placed(text.to_str().expect("a recorded value"))),
            other => panic!("{}: the variable {name} is {other:?}", self.name),
        }
    }
}

fn bytes(name: &str, content: &Value) -> Vec<u8> {
    match content {
        Value::String(text) => text.to_str().expect("a recorded file").as_bytes().to_vec(),
        Value::Object(coded) => {
            let Some(Value::String(hex)) = coded.get("hex") else {
                panic!("{name}: a file that is no text names its bytes as hex");
            };
            let hex = hex.to_str().expect("hex digits");
            (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("a hex byte"))
                .collect()
        }
        other => panic!("{name}: a file is {other:?}"),
    }
}

fn laid(common: Option<&Object>, row: &Object, name: &str) -> Scratch {
    let scratch = Scratch::new("recorded-row");
    let own = match row.get("files") {
        Some(Value::Object(files)) => Some(files),
        _ => None,
    };
    let shared = common
        .iter()
        .flat_map(|files| files.iter())
        .filter(|(path, _)| own.is_none_or(|own| own.get_text(path).is_none()));
    for (path, content) in shared.chain(own.iter().flat_map(|files| files.iter())) {
        let path = scratch.0.join(path.to_str().expect("a recorded path"));
        fs::create_dir_all(path.parent().expect("a file stands in a directory"))
            .expect("the file's directory is made");
        let stand_in = path
            .parent()
            .is_some_and(|held| held.ends_with("bin") || held.ends_with("tools"))
            && path.extension().is_none();
        // A stand-in is written by a child process, so no thread of this process holds
        // it open for writing while another forks: `execve` refuses such a file.
        match content {
            Value::String(text) if stand_in => {
                script(&path, text.to_str().expect("a recorded stand-in"));
            }
            _ => fs::write(&path, bytes(name, content)).expect("the row's file is written"),
        }
    }
    let placed = Row {
        name,
        row,
        dir: &scratch.0,
    };
    for dir in placed.list("dirs") {
        fs::create_dir_all(scratch.0.join(dir)).expect("the row's directory is made");
    }
    scratch
}

fn rows(document: &Value) -> (Option<&Object>, Vec<(&str, &Object)>) {
    let Value::Object(document) = document else {
        panic!("the recorded document is an object");
    };
    let Some(Value::Array(rows)) = document.get("rows") else {
        panic!("the recorded document holds rows");
    };
    let named = rows.iter().map(|row| {
        let Value::Object(row) = row else {
            panic!("a row is an object");
        };
        let Some(Value::String(name)) = row.get("name") else {
            panic!("a row has a name");
        };
        (name.to_str().expect("a row's name"), row)
    });
    let common = match document.get("common") {
        Some(Value::Object(files)) => Some(files),
        _ => None,
    };
    (common, named.collect())
}

pub(crate) fn with_row<T>(recorded: &str, name: &str, run: impl FnOnce(&Row<'_>) -> T) -> T {
    let document = json::parse(recorded).expect("the recorded document is JSON");
    let (common, rows) = rows(&document);
    let (_, row) = rows
        .into_iter()
        .find(|(named, _)| *named == name)
        .unwrap_or_else(|| panic!("the recorded document holds no row {name}"));
    let scratch = laid(common, row, name);
    run(&Row {
        name,
        row,
        dir: &scratch.0,
    })
}

/// The text of the file at `path`, and `None` where the directory holds no entry of that name.
/// The look at the entry follows no link, so a link that names nothing is an entry.
///
/// # Panics
///
/// `left` panics where the look fails for another reason than a missing entry, and at an entry
/// whose text does not read: a link that names nothing, a directory, bytes that are no UTF-8. A
/// file that a refused form left behind is therefore not compared as one that it did not write.
pub(crate) fn left(path: &Path) -> Option<String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("{}: the entry is not looked at: {error}", path.display()),
        Ok(_) => Some(fs::read_to_string(path).unwrap_or_else(|error| {
            panic!(
                "{}: an entry stands and is no text: {error}",
                path.display()
            )
        })),
    }
}

/// `replay` runs `form` on each row of `recorded` in a new directory that holds the row's files
/// and directories, and fails where the form's exit code, its standard output, a line the
/// program itself wrote to standard error or a file the program left differs from the row's. A
/// row whose program ended in a traceback requires a named refusal of the form. A file that the
/// program did not leave is compared with the directory's entry ([`left`]): the form left none
/// where no entry of that name stands.
pub(crate) fn replay(recorded: &str, form: impl Fn(&Row<'_>) -> Result<String, Stop>) {
    let document = json::parse(recorded).expect("the recorded document is JSON");
    let (common, rows) = rows(&document);
    assert!(!rows.is_empty(), "the recorded document holds a row");
    for (name, row) in rows {
        let scratch = laid(common, row, name);
        let placed = Row {
            name,
            row,
            dir: &scratch.0,
        };
        let (code, stdout, stderr, named) = match form(&placed) {
            Ok(stdout) => (0, stdout, String::new(), false),
            Err(stop) => (stop.code, stop.stdout, stop.stderr, stop.named),
        };
        let raised = placed.text("raised");
        assert_eq!(
            Some(&Value::Integer(u64::from(code).into())),
            row.get("code"),
            "{name}: the exit code; the form wrote {stderr:?}, the program raised {raised:?}"
        );
        assert_eq!(
            Some(stdout),
            placed.text("stdout"),
            "{name}: standard output"
        );
        match raised {
            Some(raised) => assert!(
                named && !stderr.is_empty(),
                "{name}: the program raised {raised}, and the form wrote {stderr:?}"
            ),
            None => assert_eq!(
                (Some(stderr), named),
                (placed.text("stderr"), false),
                "{name}: standard error"
            ),
        }
        if let Some(Value::Object(written)) = row.get("written") {
            for (path, content) in written.iter() {
                let path = path.to_str().expect("a recorded path");
                let left = left(&scratch.0.join(path));
                let expected = match content {
                    Value::Null => None,
                    Value::String(text) => {
                        Some(placed.placed(text.to_str().expect("a recorded file")))
                    }
                    other => panic!("{name}: the written file {path} is {other:?}"),
                };
                assert_eq!(left, expected, "{name}: the file {path}");
            }
        }
    }
}

/// [`rerun_with_open_input`] passes the start token's directory to the second run in `OPEN_INPUT`,
/// and a successful token claim through `restart::started_again` identifies the second run.
pub(crate) const OPEN_INPUT: &str = "KESTRIKE_TOOLS_OPEN_INPUT";

/// [`rerun_with_open_input`] kills the second run if a poll finds it still running and elapsed
/// time exceeds this limit.
const OPEN_INPUT_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// `rerun_with_open_input` reruns `module`'s test `name` in this test executable; `module` is a
/// value of `module_path!()`. The second run's standard input is an open, empty pipe.
/// The call returns `Some(Ok(()))` when the parent observes exit status 0 before taking the timeout branch, the
/// run's standard output holds `test result: ok. 1 passed` and `Start::taken` holds for that start.
/// Every other ending returns `Some(Err(report))`, where `report` holds the fault and both streams.
/// If `name` matches no test, the second run exits 0 with zero tests passed, so
/// `rerun_with_open_input` returns `Some(Err(report))`. In the second run itself the call
/// returns `None`, so the test can continue with the open input pipe.
/// When `restart::started_again(OPEN_INPUT)` returns `Some(_)`, the call first asserts that
/// standard input is a FIFO.
///
/// # Panics
///
/// The first run panics where it cannot make or read the files of the second run's streams, where
/// the test executable does not start, where a wait on the second run fails, and where the kill or
/// the reap at `OPEN_INPUT_LIMIT` fails.
pub(crate) fn rerun_with_open_input(module: &str, name: &str) -> Option<Result<(), String>> {
    use std::io::{Read as _, Seek as _};
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::FileTypeExt as _;
    use std::process::Stdio;
    use std::time::Instant;

    if crate::restart::started_again(OPEN_INPUT).is_some() {
        let input = std::io::stdin().as_fd().try_clone_to_owned();
        let kind = input.and_then(|input| fs::File::from(input).metadata());
        let piped = kind.is_ok_and(|kind| kind.file_type().is_fifo());
        assert!(piped, "the second run's standard input is a pipe");
        return None;
    }
    let start = crate::restart::Start::new(OPEN_INPUT);
    let test = crate::restart::case_id(module, name);
    // Output files let the parent poll for exit without having to drain stdout and stderr
    // concurrently.
    let scratch = Scratch::new("open-input");
    let stream =
        |file: &str| fs::File::create_new(scratch.0.join(file)).expect("the stream's file is made");
    let streams = [stream("stdout"), stream("stderr")];
    let executable = std::env::current_exe().expect("the test executable's path");
    let environ: crate::environ::Environ = std::env::vars_os()
        .filter(|(name, _)| name != "RUST_TEST_NOCAPTURE")
        .collect();
    // The start calls its settings once for each command it builds, so each call hands the
    // command a duplicate of the two files.
    let mut second = crate::git::spawned(&environ, executable, |second| {
        second
            .args([test.as_str(), "--exact", "--test-threads=1"])
            .env(OPEN_INPUT, start.place())
            .stdin(Stdio::piped())
            .stdout(streams[0].try_clone()?)
            .stderr(streams[1].try_clone()?);
        Ok(())
    })
    .expect("the test executable starts");
    let began = Instant::now();
    let ended = loop {
        if let Some(status) = second.try_wait().expect("the second run is waited for") {
            break Some(status);
        }
        if began.elapsed() > OPEN_INPUT_LIMIT {
            second.kill().expect("the second run is stopped");
            second.wait().expect("the second run is reaped");
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    // The second run wrote through duplicates of these descriptors, which share their offsets.
    let read = |mut file: &fs::File| {
        let mut bytes = Vec::new();
        file.rewind()
            .and_then(|()| file.read_to_end(&mut bytes))
            .expect("the stream's file is read");
        crate::restart::decoded(&bytes)
    };
    let (stdout, stderr) = (read(&streams[0]), read(&streams[1]));
    let fault = match ended {
        None => format!("ran past {OPEN_INPUT_LIMIT:?}"),
        Some(status) if !status.success() => format!("ended with {status}"),
        Some(_) if !stdout.contains("test result: ok. 1 passed") => {
            "passed another count of tests than one".to_owned()
        }
        Some(_) if !start.taken() => "left its start unclaimed".to_owned(),
        Some(_) => {
            start.expect_taken();
            return Some(Ok(()));
        }
    };
    let label = test.replace(|code: char| crate::text::is_line_break(code.into()), " ");
    #[cfg(target_os = "linux")]
    let streams = crate::restart::reported(&label, &stdout, &stderr);
    #[cfg(not(target_os = "linux"))]
    let streams = format!("standard output:\n{stdout}\nstandard error:\n{stderr}");
    Some(Err(format!("the second run of {label} {fault}\n{streams}")))
}
