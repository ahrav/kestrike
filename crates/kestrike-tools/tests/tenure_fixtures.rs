use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kestrike_tools::json::{self, Integer, Object, Value};

use crate::paths::tests::{Scratch, private_dir};
use crate::scratch_support::scratch_root;

const TOP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const RECORDED: &str = include_str!("../src/quint_check/tenure/writer_recorded.json");
const TRACES: &str = "crates/kestrike/src/failover/tenure_replay_fixtures";

/// A directory the checked helper made under the scratch root, with a handle on it that is opened
/// while the helper's value still holds the directory. The helper then gives its path up to
/// `Kept`, whose own drop removes the directory only where the name still reads as the directory
/// the handle holds, by device and inode: while the handle is open no other directory takes that
/// pair, one made at the name behind the original's removal among them. Nothing holds the name
/// between that reading and the removal, so a directory put at the name in that instant is
/// removed in the original's place.
struct Kept(PathBuf, fs::File);

impl Kept {
    fn new() -> Self {
        let parent = scratch_root().canonicalize().unwrap();
        assert!(
            kestrike_tools::ownership::shared_directories(&parent)
                .unwrap()
                .is_empty()
        );
        let made = Scratch::within(&parent, "tenure-writer-replay");
        let mut directory = fs::OpenOptions::new();
        let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
        directory.read(true).custom_flags(flags);
        let held = directory.open(&made.0).unwrap();
        Self(made.released(), held)
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let named = |held: fs::Metadata| {
            let status = self.0.symlink_metadata();
            status.is_ok_and(|status| {
                status.is_dir() && (status.dev(), status.ino()) == (held.dev(), held.ino())
            })
        };
        if self.1.metadata().is_ok_and(named) {
            let _ = fs::remove_dir_all(&self.0);
        }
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
        match fs::read(Path::new(TOP).join(path)) {
            Ok(bytes) => assert_eq!(
                kestrike_tools::red_green::tree::blob_id::<sha1::Sha1>(&bytes),
                id,
                "{path}"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => panic!("{path}: {error}"),
        }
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

fn writer(quint: &Path, output: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(TOP)
        .args(["tenure_fixtures", "--quint"])
        .arg(quint)
        .arg("--output")
        .arg(output)
        .args(args);
    command
}

fn run(quint: &Path, output: &Path, args: &[&str]) -> Output {
    writer(quint, output, args).output().unwrap()
}

fn stand_in(path: &Path) {
    crate::stand_in::executable_private(path, QUINT);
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
fn replay(data: &Object, scratch: &Path, synthetic: bool) -> Result<(), String> {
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
        let (mut data, format) = if synthetic {
            let metadata = object(field(row, "meta"));
            let count = array(field(metadata, "recipe")).len() + 1;
            let mut state = Object::new();
            state.insert("name", Value::String(name.into()));
            let mut data = Object::new();
            data.insert("#meta", Value::Null);
            data.insert("states", Value::Array(vec![Value::Object(state); count]));
            (data, Value::String("ITF".into()))
        } else {
            let bytes = fs::read_to_string(committed.join(format!("{name}.itf.json"))).unwrap();
            let Value::Object(data) = json::parse_unique(&bytes).unwrap() else {
                panic!("trace is no object")
            };
            let format = field(object(field(&data, "#meta")), "format").clone();
            (data, format)
        };
        let mut meta = Object::new();
        meta.insert("format", format);
        meta.insert("timestamp", Value::Integer(Integer::from(12u64)));
        data.insert("#meta", Value::Object(meta));
        fs::write(
            replies.join(format!("{name}.raw")),
            json::dump(&Value::Object(data)),
        )
        .unwrap();
    }
    let output = scratch.join("out");
    if synthetic {
        fs::create_dir(&output).unwrap();
    }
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
        let bytes = fs::read(output.join(&leaf)).unwrap();
        if synthetic {
            let digest = kestrike_tools::measure::sha256::hex(&bytes);
            if digest != word(row, "sha256") {
                return Err(format!("{name}: output digest differs"));
            }
        } else {
            assert_eq!(bytes, fs::read(committed.join(&leaf)).unwrap());
        }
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
        if !matches!(kind, "file" | "directory" | "link") {
            return Err(format!("unknown recorded entry {kind}"));
        }
        let denied = scratch.join(kind);
        fs::create_dir(&denied).unwrap();
        let entry = denied.join("entry");
        match kind {
            "file" => fs::write(&entry, b"sentinel").unwrap(),
            "directory" => fs::create_dir(&entry).unwrap(),
            "link" => std::os::unix::fs::symlink("absent", &entry).unwrap(),
            _ => panic!("unknown recorded entry {kind}"),
        }
        let spelling = if kind == "file" {
            denied.join("missing/..")
        } else {
            denied.clone()
        };
        let refused = run(&quint, &spelling, &args);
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
    if code.is_none() || code.as_ref() != exits.get(key) || !result.stdout.is_empty() {
        return Err(format!("{key}: unexpected exit or stdout: {result:?}"));
    }
    Ok(())
}

#[test]
fn tenure_writer_replays_the_frozen_command_and_refusals() {
    let scratch = Kept::new();
    let data = read_corpus(RECORDED);
    replay(&data, &scratch.0.join("recorded"), true).unwrap();
    replay(&data, &scratch.0.join("committed"), false).unwrap();
    let digest = word(object(&array(field(&data, "rows"))[0]), "sha256");
    let bad_bytes = RECORDED.replacen(digest, &"0".repeat(64), 1);
    assert!(
        replay(&read_corpus(&bad_bytes), &scratch.0.join("bad-bytes"), true)
            .unwrap_err()
            .ends_with("output digest differs")
    );
    let changed = RECORDED.replace("\"nonempty\": 1", "\"nonempty\": 0");
    assert_ne!(changed, RECORDED);
    assert!(
        replay(&read_corpus(&changed), &scratch.0.join("control"), true)
            .unwrap_err()
            .starts_with("nonempty:")
    );
}

/// With an empty `PATH`, the writer resolves a bare `q` relative to the job's trace directory.
#[test]
fn empty_path_refuses_a_bare_quint_even_when_the_lookup_directory_has_it() {
    const FIRST: &str = "fresh_activates";
    let scratch = Kept::new();
    crate::restart::executable(
        &scratch.0.join("q"),
        "#!/bin/sh\necho ran-local-q >&2\nexit 7\n",
    );
    let output = scratch.0.join("out");
    let refused = Command::new(BINARY)
        .arg(TOP)
        .args([
            "tenure_fixtures",
            "--quint",
            "q",
            "--jobs",
            "1",
            "--timeout",
            "5",
            "--output",
        ])
        .arg(&output)
        .current_dir(&scratch.0)
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    let start = format!("tenure_fixtures: {FIRST}: Quint did not start: ");
    assert!(stderr.starts_with(&start), "{stderr}");
    assert!(
        !stderr.contains("ran-local-q"),
        "the writer's own q ran: {stderr}"
    );
    assert!(
        !output.join(format!("{FIRST}.itf.json")).exists(),
        "the writer published a trace"
    );
    if cfg!(target_os = "linux") {
        assert_eq!(
            stderr,
            format!("{start}No such file or directory (os error 2)\n")
        );
        let entries: Vec<_> = fs::read_dir(&output)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, [FIRST]);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sealed_quint_receives_the_callers_environment() {
    let scratch = Kept::new();
    let quint = scratch.0.join("quint");
    crate::restart::executable(
        &quint,
        "#!/bin/sh\nprintf '%s' \"${KESTRIKE_TEST_QUINT_ENV-}\" > ../../received\nexit 7\n",
    );
    let value = "Quint test = caller value";
    let result = writer(
        &quint,
        &scratch.0.join("out"),
        &["--jobs", "1", "--timeout", "5"],
    )
    .env("KESTRIKE_TEST_QUINT_ENV", value)
    .output()
    .unwrap();
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert_eq!(
        fs::read(scratch.0.join("received")).unwrap(),
        value.as_bytes()
    );
}

#[test]
fn scratch_cleanup_preserves_a_replacement_directory() {
    let scratch = Kept::new();
    let moved = scratch.0.with_extension("moved");
    fs::rename(&scratch.0, &moved).unwrap();
    let (replacement, sentinel) = replaced(&scratch.0);
    drop(scratch);
    assert_eq!(fs::read(sentinel).unwrap(), b"kept");
    fs::remove_dir_all(replacement).unwrap();
    fs::remove_dir_all(moved).unwrap();
}

/// A directory made again at the name, behind the original's removal, is another directory than
/// the one `Kept` holds a handle on, and the drop leaves it with its file. The handle is what
/// tells the two apart, and the case holds its effect by a reading of its own: while the handle
/// is open, the new directory's device and inode differ from the pair the handle reads, which a
/// file system can otherwise hand out again. The survival alone shows less: a drop that compared
/// numbers it had stored passes it wherever the new directory happens to take another inode.
#[test]
fn scratch_cleanup_preserves_a_directory_made_again_at_the_name() {
    let scratch = Kept::new();
    let (held, original) = (
        scratch.1.metadata().unwrap(),
        scratch.0.symlink_metadata().unwrap(),
    );
    assert_eq!(
        (original.dev(), original.ino()),
        (held.dev(), held.ino()),
        "the handle holds the directory that was made"
    );
    fs::remove_dir(&scratch.0).unwrap();
    let (again, sentinel) = replaced(&scratch.0);
    let named = again.symlink_metadata().unwrap();
    assert_ne!((named.dev(), named.ino()), (held.dev(), held.ino()));
    drop(scratch);
    assert_eq!(fs::read(sentinel).unwrap(), b"kept");
    fs::remove_dir_all(again).unwrap();
}

/// A directory that still stands at its name when `Kept` drops is the one its handle holds, and
/// the drop removes it with what it holds.
#[test]
fn scratch_cleanup_removes_the_directory_it_made_where_it_still_stands() {
    let scratch = Kept::new();
    let made = scratch.0.clone();
    fs::write(made.join("left"), b"left").unwrap();
    drop(scratch);
    let after = made.symlink_metadata().map_err(|error| error.kind());
    assert_eq!(after.err(), Some(std::io::ErrorKind::NotFound));
}

/// `replaced` makes a directory at the free name `path` by the helper's `private_dir`, whose
/// reading of the made entry refuses any mode but 0700, and creates a file in it by an exclusive
/// creation, which fails where the name stands. It returns the directory's path and the file's.
fn replaced(path: &Path) -> (PathBuf, PathBuf) {
    private_dir(path).unwrap();
    let sentinel = path.join("sentinel");
    let mut file = fs::File::create_new(&sentinel).unwrap();
    file.write_all(b"kept").unwrap();
    (path.to_owned(), sentinel)
}
