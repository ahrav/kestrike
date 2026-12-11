//! The replay of a recorded document: [`replay`] gives each row's files to a directory of its
//! own, runs the Rust form on the row's words there and compares what it gives with what the
//! row's Python program gave on the same files.
//!
//! A recorded document holds under `recorded` the commit whose inline program each row ran, the
//! interpreter's release, the command and each program's text, and under `rows` one object for
//! each run: its `name`, the `program`, the `argv` the program got, the `files` and `dirs` of
//! its directory, the `tool` words of the Rust form, and the program's
//! `stdout`, `stderr` and `code` with the files it left under `written`. A row whose program
//! ended in a traceback holds the traceback's last line under `raised` in the place of
//! `stderr`. `{dir}` stands for the row's directory in every text.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::document::Stop;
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

/// `replay` runs `form` on each row of `recorded` in a new directory that holds the row's files
/// and directories, and fails where the form's exit code, its standard output, a line the
/// program itself wrote to standard error or a file the program left differs from the row's. A
/// row whose program ended in a traceback requires a named refusal of the form.
pub(crate) fn replay(recorded: &str, form: impl Fn(&Row<'_>) -> Result<String, Stop>) {
    let document = json::parse(recorded).expect("the recorded document is JSON");
    let Value::Object(document) = &document else {
        panic!("the recorded document is an object");
    };
    let Some(Value::Array(rows)) = document.get("rows") else {
        panic!("the recorded document holds rows");
    };
    assert!(!rows.is_empty(), "the recorded document holds a row");
    for row in rows {
        let Value::Object(row) = row else {
            panic!("a row is an object");
        };
        let Some(Value::String(name)) = row.get("name") else {
            panic!("a row has a name");
        };
        let name = name.to_str().expect("a row's name");
        let scratch = Scratch::new("recorded-row");
        let placed = Row {
            name,
            row,
            dir: &scratch.0,
        };
        if let Some(Value::Object(files)) = row.get("files") {
            for (path, content) in files.iter() {
                let path = scratch.0.join(path.to_str().expect("a recorded path"));
                fs::create_dir_all(path.parent().expect("a file stands in a directory"))
                    .expect("the file's directory is made");
                fs::write(&path, bytes(name, content)).expect("the row's file is written");
            }
        }
        for dir in placed.list("dirs") {
            fs::create_dir_all(scratch.0.join(dir)).expect("the row's directory is made");
        }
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
                let left = fs::read_to_string(scratch.0.join(path)).ok();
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
