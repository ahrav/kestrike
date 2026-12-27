//! Checker lane cases for `scripts/rust-lane.sh`. [`private_top`] gives a lane its own copy of
//! the inputs at their checkout-relative paths. Each [`Lane`] owns the stand-ins, evidence and
//! process marker in its scratch directory.

#![cfg(target_os = "linux")]

mod genmc;
mod kani;
mod rc11;
mod tlc;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::shell;
use kestrike_tools::text::Text;

use crate::fis_support::absent;
use crate::planted_support::{WORD, holding, note, token, url};
use crate::pre_push_checks::push::{Run, top};
use crate::restart::{bounded, executable};
use crate::rust_lane::Lane;
use crate::rust_lane_workflows::workflow::{Keyed, checkout_lane_commands};

const SCRIPT: &str = "scripts/rust-lane.sh";

const COPIED: [&str; 9] = [
    "scripts",
    "verification",
    KANI_PACKAGES[0],
    KANI_PACKAGES[1],
    KANI_PACKAGES[2],
    GENMC_RECORD,
    KANI_INCLUDED,
    "Cargo.toml",
    "Cargo.lock",
];

const GENMC_RECORD: &str = "crates/kestrike-tools/src/tools/genmc_record/record.rs";

const KANI_INCLUDED: &str = "crates/kestrike-tools/src/measure/sha256.rs";

const KANI_PACKAGES: [&str; 3] = kestrike_tools::kani::PACKAGES;

/// `commands` reads the two workflows as one text, so a lane's step in either is found.
#[track_caller]
fn commands() -> Keyed {
    checkout_lane_commands()
}

fn lane_run(
    lane: &Lane,
    cwd: &Path,
    words: &[&str],
    env: &[(&str, &OsStr)],
    limit: Duration,
) -> Run {
    let mut command = lane.lane(cwd, Path::new(SCRIPT), words);
    command.envs(env.iter().copied());
    lane.run_within(command, limit)
}

/// `env_dump` skips lines without `=` and keeps the last value for each name.
fn env_dump(path: &Path) -> BTreeMap<String, String> {
    read_file(path)
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn read_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn parsed(path: &Path) -> Value {
    json::parse(&read_file(path)).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `written` panics where a name stands at `path`, so a case writes only files it made.
fn written(path: &Path, text: impl AsRef<[u8]>) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(text.as_ref()))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn made(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn digest(path: &Path) -> String {
    hexdigest(&fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

fn refuse_evidence_aliases(lane: &Lane, name: &str, contents: &[u8], check: impl Fn()) {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    let artifact = lane.path(name);
    let same = lane.path("same-artifact-bytes");
    check();
    written(&same, contents);
    fs::remove_file(&artifact).unwrap();
    symlink(&same, &artifact).unwrap();
    let link = catch_unwind(AssertUnwindSafe(&check)).expect_err("accepted matching linked bytes");
    let link = link
        .downcast_ref::<String>()
        .expect("the read names the link");
    let loop_error = io::Error::from_raw_os_error(libc::ELOOP);
    assert_eq!(*link, format!("{name}: {loop_error}"));
    fs::remove_file(&artifact).unwrap();
    fs::remove_file(same).unwrap();

    let _socket = UnixListener::bind(lane.tree().for_child().join(name)).unwrap();
    let special = catch_unwind(AssertUnwindSafe(&check)).expect_err("accepted a socket");
    let special = special
        .downcast_ref::<String>()
        .expect("the read names the socket");
    assert_eq!(*special, format!("{name}: expected a bounded regular file"));
    fs::remove_file(&artifact).unwrap();
    written(&artifact, contents);
}

fn checkout(relative: &str) -> PathBuf {
    top().join(relative)
}

fn exists(path: &Path) -> bool {
    !absent(path)
}

fn quoted(path: &Path) -> String {
    shell::join([&Text::from(path.display().to_string())]).to_string()
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the object holds no member {key:?}")),
        other => panic!("{other:?} is no object"),
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => panic!("{other:?} is no string"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn text(value: impl Into<String>) -> Value {
    Value::String(Text::from(value.into()))
}

fn count(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn object(members: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn borrowed<'e>(env: &'e [(&'static str, OsString)]) -> Vec<(&'static str, &'e OsStr)> {
    env.iter()
        .map(|(name, value)| (*name, value.as_os_str()))
        .collect()
}

fn run_file(lane: &Lane, text: &str) -> PathBuf {
    let run = lane.path("run");
    fs::write(&run, text).unwrap_or_else(|error| panic!("{}: {error}", run.display()));
    run
}

/// `names` returns the entry names in `directory` that start with `prefix` and end with `suffix`, in
/// sorted order, and an empty vector when `fs::read_dir` reports `NotFound`. It panics on a matching
/// name that is no UTF-8.
fn names(directory: &Path, prefix: &str, suffix: &str) -> Vec<String> {
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    let mut found: Vec<String> = listing
        .map(|entry| entry.expect("the entry is listed").file_name())
        .filter(|name| {
            let bytes = name.as_bytes();
            bytes.starts_with(prefix.as_bytes()) && bytes.ends_with(suffix.as_bytes())
        })
        .map(|name| {
            name.into_string()
                .unwrap_or_else(|name| panic!("{}: {name:?} is no UTF-8", directory.display()))
        })
        .collect();
    found.sort();
    found
}

fn cleared(path: &Path) {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            panic!("{}: {error}", path.display())
        }
        _ => {}
    }
}

const ARCHIVED: &str = "{\"archived\":true}\n";

fn archive_kept(lane: &Lane, lane_name: &str, run: impl Fn(&OsStr) -> Run) {
    use std::os::unix::fs::symlink;

    let archive = lane.path("archive");
    made(&archive);
    let record = archive.join("cargo-config.json");
    written(&record, ARCHIVED);
    let link = lane.path("linked");
    symlink(&archive, &link).expect("the link is made");
    let spaced = lane.path("a linked name");
    symlink(&archive, &spaced).expect("the link whose name holds a space is made");
    for path in [link, lane.path("evidence/../archive"), spaced] {
        let ran = run(path.as_os_str());
        let shown = path.display();
        assert_eq!(
            fs::read(&record).ok().as_deref(),
            Some(ARCHIVED.as_bytes()),
            "{shown}: the archived record"
        );
        assert_eq!(names(&archive, "", ""), ["cargo-config.json"], "{shown}");
        assert!(absent(&lane.path("evidence")), "{shown}");
        assert_eq!((ran.code, ran.stdout.as_str()), (Some(2), ""), "{shown}");
        assert_eq!(
            ran.stderr,
            format!(
                "{lane_name}: the evidence path is a symbolic link or holds a `..` step: {}\n",
                lane.quoted(&path)
            )
        );
    }
}

/// `private_top` copies each file that Git tracks under [`COPIED`] from the checkout to the same
/// relative path under `lane.path("top")` and returns that directory. A lane started there writes
/// to the same relative paths as a lane started from the checkout's top.
///
/// # Panics
///
/// `private_top` panics where `git ls-files` fails or a listed file cannot be copied.
fn private_top(lane: &Lane) -> PathBuf {
    let root = lane.path("top");
    let mut listing = lane.command("git");
    listing
        .args(["ls-files", "-z", "--"])
        .args(COPIED)
        .current_dir(top());
    let listed = bounded(listing, Duration::from_secs(60));
    assert!(listed.status.success(), "{listed:?}");
    for name in listed.stdout.split(|byte| *byte == 0) {
        if name.is_empty() {
            continue;
        }
        let relative = Path::new(OsStr::from_bytes(name));
        let to = root.join(relative);
        made(to.parent().expect("a tracked file has a directory"));
        copied(&top().join(relative), &to);
    }
    root
}

/// Writing the bytes to `to` populates its page cache for subsequent reads.
///
/// # Panics
///
/// `copied` panics if reading the contents or metadata of `from`, writing `to`, or setting its
/// permissions fails.
#[track_caller]
fn copied(from: &Path, to: &Path) {
    fs::read(from)
        .and_then(|bytes| fs::write(to, bytes))
        .and_then(|()| fs::set_permissions(to, fs::metadata(from)?.permissions()))
        .unwrap_or_else(|error| panic!("{}: {error}", from.display()));
}

fn planted_config() -> String {
    format!(
        r#"{{"registry":{{"token":"{}"}},"registries":{{"internal":{{"token":"{}"}}}},"http":{{"proxy":"{}"}},"target":{{"cfg(target_arch = \"aarch64\")":{{"rustflags":["-C","target-feature=+lse"],"rustdocflags":["-C","target-feature=+lse"]}}}}}}"#,
        token("registry"),
        token("internal"),
        url("http", "alice", "proxy.example:3128")
    )
}

const PLANTED_RECORD: &str = "{\"target\":{\"cfg(target_arch = \\\"aarch64\\\")\":{\"rustdocflags\":[\"-C\",\"target-feature=+lse\"],\"rustflags\":[\"-C\",\"target-feature=+lse\"]}}}\n";

fn planted_note() -> String {
    format!(
        "note: The following environment variables may affect the loaded values.\n{}",
        note()
    )
}

/// The package's binary, which Cargo builds for this test executable and a stand-in
/// `scripts/tool.sh` starts.
const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// One start that a recording stand-in appended to its log: the stand-in's name, its physical
/// working directory and the `CARGO_HOME` it read, `None` where the variable was unset.
#[derive(Debug, PartialEq, Eq)]
struct Start {
    program: String,
    directory: PathBuf,
    home: Option<String>,
}

/// `recording` is the line of a stand-in named `program` that appends one [`Start`] to `log` and
/// ends the stand-in with 96 where the working directory or the append fails.
fn recording(program: &str, log: &Path) -> String {
    format!(
        "at=$(pwd -P) && printf '%s\\t%s\\t%s\\n' {program} \"$at\" \"${{CARGO_HOME+set:}}${{CARGO_HOME-unset}}\" >> {} || exit 96\n",
        quoted(log)
    )
}

/// `record_cargo` moves the stand-in `bin/cargo` of `lane` to `recorded-cargo` in the scratch
/// directory. The `bin/cargo` it writes appends its start to `log` and then runs the moved
/// stand-in with its own arguments.
fn record_cargo(lane: &Lane, log: &Path) {
    let cargo = lane.bin().join("cargo");
    let kept = lane.path("recorded-cargo");
    fs::rename(&cargo, &kept).unwrap_or_else(|error| panic!("{}: {error}", cargo.display()));
    executable(
        &cargo,
        &format!(
            "#!/usr/bin/env bash\n{}exec {} \"$@\"\n",
            recording("cargo", log),
            quoted(&kept)
        ),
    );
}

/// `record_launcher` replaces `scripts/tool.sh` under `root` with a stand-in that appends its
/// start to `log` and then starts [`BINARY`] with `top` as its checkout. It removes the name
/// first, so a launcher that is a link stays unwritten at its target.
fn record_launcher(root: &Path, top: &Path, log: &Path) {
    let launcher = root.join("scripts/tool.sh");
    cleared(&launcher);
    executable(
        &launcher,
        &format!(
            "#!/usr/bin/env bash\n{}exec {} {} \"$@\"\n",
            recording("launcher", log),
            quoted(Path::new(BINARY)),
            quoted(top)
        ),
    );
}

/// `starts` reads every [`Start`] of `log` in the order the stand-ins appended them.
///
/// # Panics
///
/// `starts` panics where `log` cannot be read, where its text ends without a line feed, and where
/// a line holds other than three tab-separated fields, a program other than `cargo` and
/// `launcher`, a directory that is no absolute path, or a third field other than `unset` and
/// `set:` with a value.
fn starts(log: &Path) -> Vec<Start> {
    let recorded = read_file(log);
    let lines = recorded
        .strip_suffix('\n')
        .unwrap_or_else(|| panic!("{}: the last line is cut: {recorded:?}", log.display()));
    lines
        .split('\n')
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            let [program, directory, home] = fields[..] else {
                panic!("{}: {line:?} holds no three fields", log.display())
            };
            assert!(
                ["cargo", "launcher"].contains(&program) && directory.starts_with('/'),
                "{}: {line:?} names no stand-in in an absolute directory",
                log.display()
            );
            let home = match home.strip_prefix("set:") {
                Some(value) => Some(value.to_owned()),
                None if home == "unset" => None,
                None => panic!("{}: {line:?} states no CARGO_HOME", log.display()),
            };
            Start {
                program: program.to_owned(),
                directory: PathBuf::from(directory),
                home,
            }
        })
        .collect()
}

/// `assert_one_home` requires that the stand-ins of `log` started in exactly the `places`, each a
/// program and its physical working directory, and that every start read `home` as its
/// `CARGO_HOME`.
#[track_caller]
fn assert_one_home(log: &Path, places: &[(&str, PathBuf)], home: &str, row: &str) {
    let recorded = starts(log);
    let seen: BTreeSet<(&str, &Path)> = recorded
        .iter()
        .map(|start| (start.program.as_str(), start.directory.as_path()))
        .collect();
    let expected: BTreeSet<(&str, &Path)> = places
        .iter()
        .map(|(program, directory)| (*program, directory.as_path()))
        .collect();
    assert_eq!(seen, expected, "{row}: the places of the recorded starts");
    let other: Vec<&Start> = recorded
        .iter()
        .filter(|start| start.home.as_deref() != Some(home))
        .collect();
    assert_eq!(
        other,
        Vec::<&Start>::new(),
        "{row}: starts that read another CARGO_HOME than {home:?}"
    );
}

/// `home_rows` gives the rows of a lane's `CARGO_HOME` case, each the value the lane starts with
/// and the value every start reads: a relative name joined to `physical`, the lane's physical
/// starting directory, and an empty and an absolute value as given.
fn home_rows(lane: &Lane, physical: &Path) -> [(String, String); 3] {
    let absolute = lane.path("absolute-home").display().to_string();
    [
        (
            "homes/cargo".to_owned(),
            format!("{}/homes/cargo", physical.display()),
        ),
        (String::new(), String::new()),
        (absolute.clone(), absolute),
    ]
}

/// `linked_start` makes `linked-top` in the scratch directory, a link to `top`, and returns the
/// link with the directory it resolves to. A lane that starts in the link with `PWD` naming it
/// has a logical working directory that differs from its physical one.
fn linked_start(lane: &Lane, top: &Path) -> (PathBuf, PathBuf) {
    let link = lane.path("linked-top");
    std::os::unix::fs::symlink(top, &link)
        .unwrap_or_else(|error| panic!("{}: {error}", link.display()));
    let physical =
        fs::canonicalize(&link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
    assert_ne!(link, physical, "the link is its own physical path");
    (link, physical)
}

/// `assert_unresolved_start_refused` starts the lane of `words` with a relative `CARGO_HOME` in a
/// directory that is removed ahead of the start, and requires the exit 2, one line of the lane on
/// standard error and no evidence directory. Bash writes lines of its own, each led by
/// `shell-init: `, for a working directory it cannot read.
fn assert_unresolved_start_refused(lane: &Lane, words: &[&str]) {
    let gone = lane.path("gone");
    made(&gone);
    let mut command = lane.command("bash");
    command
        .args(["-c", "rmdir -- \"$1\" && exec bash \"${@:2}\"", "-"])
        .arg(&gone)
        .arg(checkout(SCRIPT))
        .args(words)
        .env("CARGO_HOME", "homes/cargo")
        .current_dir(&gone);
    let ran = lane.run_within(command, Duration::from_secs(120));
    let own: Vec<&str> = ran
        .stderr
        .lines()
        .filter(|line| !line.starts_with("shell-init: "))
        .collect();
    assert_eq!(
        (ran.code, ran.stdout.as_str(), own),
        (
            Some(2),
            "",
            vec![
                format!(
                    "{}: the starting directory does not resolve, so the relative CARGO_HOME has no anchor: homes/cargo",
                    words[0]
                )
                .as_str()
            ]
        ),
        "{}",
        ran.stderr
    );
    assert!(absent(&gone), "the starting directory stands");
    assert!(
        absent(&lane.path("evidence")),
        "the refused lane made its evidence directory"
    );
}
