use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::json::{self, Integer, Object, Value};

const TOP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORDED: &str = include_str!("../src/quint_check/tenure/writer_recorded.json");
const TRACES: &str = "crates/kestrike/src/failover/tenure_replay_fixtures";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let name =
            std::env::temp_dir().join(format!("tenure-writer-replay.{}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&name).unwrap();
        Self(name.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn object(value: &Value) -> &Object {
    let Value::Object(value) = value else {
        panic!("expected object")
    };
    value
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(value) = value else {
        panic!("expected array")
    };
    value
}

fn text(value: &Value) -> &str {
    let Value::String(value) = value else {
        panic!("expected text")
    };
    value.to_str().unwrap()
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key).unwrap()
}
fn word<'a>(row: &'a Object, key: &str) -> &'a str {
    text(field(row, key))
}

fn read_corpus(document: &str) -> Object {
    let Value::Object(data) = json::parse_unique(document).unwrap() else {
        panic!("expected corpus object")
    };
    let provenance = object(field(&data, "recorded"));
    assert_eq!(
        word(provenance, "commit"),
        "7592e8ab22ec6810fe3fce64e2ad1d23224842c1"
    );
    assert_eq!(
        word(provenance, "blob"),
        "62a9385853acef3664fb03952a1a6846fe038208"
    );
    assert_eq!(word(provenance, "python"), "3.9.25");
    assert_eq!(
        word(provenance, "command"),
        "python3 -I -B - < writer recorder"
    );
    let blobs = object(field(provenance, "blobs"));
    assert_eq!(blobs.len(), 4);
    for (path, id) in [
        (
            "quint/tenure_fixtures.py",
            "62a9385853acef3664fb03952a1a6846fe038208",
        ),
        (
            "quint/tenure_check.py",
            "58142041de519358e8daf0b15e22077888bfc561",
        ),
        (
            "quint/standbys_check.py",
            "d2058c622258a25b280daa90a234e10b947a906a",
        ),
    ] {
        assert_eq!(word(blobs, path), id);
    }
    let model = fs::read(Path::new(TOP).join("quint/tenure.qnt")).unwrap();
    assert_eq!(
        word(blobs, "quint/tenure.qnt"),
        kestrike_tools::red_green::tree::blob_id::<sha1::Sha1>(&model)
    );
    assert_eq!(array(field(&data, "rows")).len(), 22);
    assert_eq!(array(field(&data, "refusals")).len(), 6);
    data
}

fn run(quint: &Path, output: &Path, args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(TOP)
        .args(["tenure_fixtures", "--quint"])
        .arg(quint)
        .arg("--output")
        .arg(output)
        .args(args)
        .output()
        .unwrap()
}

fn stand_in(path: &Path) {
    let mut child = Command::new("sh")
        .args(["-c", "set -C; cat > \"$1\" && chmod 700 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(QUINT.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
}

const QUINT: &str = r#"#!/bin/sh
set -eu
name=${PWD##*/}
replies=../../replies
printf '%s\0' "$@" | cmp -s - "$replies/$name.argv" || { echo 'stand-in: incorrect argv' >&2; exit 3; }
cmp -s case.qnt "$replies/$name.case" || { echo 'stand-in: incorrect frame' >&2; exit 3; }
printf '%s\n' "$name" >> "$replies/calls"
printf 'discarded stdout\n'
cp "$replies/$name.raw" quint.itf.json
"#;
fn replay(data: &Object, scratch: &Path) -> Result<(), String> {
    DirBuilder::new().mode(0o700).create(scratch).unwrap();
    let replies = scratch.join("replies");
    fs::create_dir(&replies).unwrap();
    let quint = scratch.join("quint");
    stand_in(&quint);
    let committed = Path::new(TOP).join(TRACES);
    let mut traces = BTreeMap::new();
    for row in array(field(data, "rows")).iter().map(object) {
        let name = word(row, "name");
        assert!(kestrike_tools::paths::single(name.as_ref()));
        assert!(traces.insert(name, row).is_none());
        let args: String = array(field(row, "argv"))
            .iter()
            .map(|arg| format!("{}\0", text(arg)))
            .collect();
        fs::write(replies.join(format!("{name}.argv")), args).unwrap();
        fs::write(replies.join(format!("{name}.case")), word(row, "case")).unwrap();
        let bytes = fs::read_to_string(committed.join(format!("{name}.itf.json"))).unwrap();
        let Value::Object(mut data) = json::parse_unique(&bytes).unwrap() else {
            panic!("trace is no object")
        };
        let mut meta = Object::new();
        let meta_record = object(field(&data, "#meta"));
        meta.insert("format", field(meta_record, "format").clone());
        meta.insert("timestamp", Value::Integer(Integer::from(12u64)));
        data.insert("#meta", Value::Object(meta));
        fs::write(
            replies.join(format!("{name}.raw")),
            json::dump(&Value::Object(data)),
        )
        .unwrap();
    }
    let output = scratch.join("out");
    let args = ["--jobs", "1", "--timeout", "0"];
    assert!(fs::read_dir(&replies).unwrap().count() == 3 * 22);
    let result = run(&quint, &output, &args);
    let exits = object(field(data, "exits"));
    check_exit(exits, "run", &result)?;
    assert!(result.stderr.is_empty(), "{:?}", result.stderr);
    let called = fs::read_to_string(replies.join("calls")).unwrap();
    let expected_order: Vec<_> = array(field(data, "rows"))
        .iter()
        .map(|row| word(object(row), "name"))
        .collect();
    assert_eq!(called.lines().collect::<Vec<_>>(), expected_order);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 44);
    let model = fs::read(Path::new(TOP).join("quint/tenure.qnt")).unwrap();
    for (name, row) in traces {
        let leaf = format!("{name}.itf.json");
        assert_eq!(
            fs::read(output.join(&leaf)).unwrap(),
            fs::read(committed.join(&leaf)).unwrap()
        );
        assert_eq!(
            fs::read(output.join(name).join("tenure.qnt")).unwrap(),
            model
        );
        assert_eq!(
            fs::read_to_string(output.join(name).join("case.qnt")).unwrap(),
            word(row, "case")
        );
    }
    let absent = scratch.join("absent");
    let invalid = run(&quint, &absent, &["--jobs", "0"]);
    check_exit(exits, "invalid_jobs", &invalid)?;
    assert_eq!(
        String::from_utf8(invalid.stderr).unwrap().lines().last(),
        Some("tenure_fixtures: error: --jobs must be positive and --timeout must not be negative")
    );
    assert!(!absent.exists());
    for row in array(field(data, "refusals"))
        .iter()
        .map(object)
        .filter(|row| row.get("entry").is_some())
    {
        let kind = word(row, "entry");
        let denied = scratch.join(kind);
        fs::create_dir(&denied).unwrap();
        let entry = denied.join("entry");
        match kind {
            "file" => fs::write(&entry, b"sentinel").unwrap(),
            "directory" => fs::create_dir(&entry).unwrap(),
            "link" => std::os::unix::fs::symlink("absent", &entry).unwrap(),
            _ => panic!("unknown recorded entry {kind}"),
        }
        let refused = run(&quint, &denied, &args);
        check_exit(exits, "nonempty", &refused)?;
        assert_eq!(
            String::from_utf8(refused.stderr).unwrap(),
            format!("tenure_fixtures: {}\n", word(row, "error"))
        );
        assert_eq!(word(row, "class"), "ValueError");
        assert_eq!(fs::read_dir(&denied).unwrap().count(), 1);
        match kind {
            "file" => assert_eq!(fs::read(entry).unwrap(), b"sentinel"),
            "directory" => assert_eq!(fs::read_dir(entry).unwrap().count(), 0),
            _ => assert_eq!(fs::read_link(entry).unwrap(), Path::new("absent")),
        }
    }
    assert_eq!(fs::read_to_string(replies.join("calls")).unwrap(), called);
    Ok(())
}

fn check_exit(exits: &Object, key: &str, result: &Output) -> Result<(), String> {
    let code = result
        .status
        .code()
        .and_then(|code| u64::try_from(code).ok())
        .map(|code| Value::Integer(Integer::from(code)));
    if code.as_ref() != exits.get(key) || !result.stdout.is_empty() {
        return Err(format!("{key}: unexpected exit or stdout: {result:?}"));
    }
    Ok(())
}

#[test]
fn tenure_writer_replays_the_frozen_command_and_refusals() {
    let scratch = Scratch::new();
    replay(&read_corpus(RECORDED), &scratch.0.join("recorded")).unwrap();
    let changed = RECORDED.replace("\"nonempty\": 1", "\"nonempty\": 0");
    assert_ne!(changed, RECORDED);
    assert!(
        replay(&read_corpus(&changed), &scratch.0.join("control"))
            .unwrap_err()
            .starts_with("nonempty:")
    );
}
