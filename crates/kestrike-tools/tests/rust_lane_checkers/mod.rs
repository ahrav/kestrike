//! Checker lane cases for `scripts/rust-lane.sh`. [`private_top`] gives a lane its own copy of
//! the inputs at their checkout-relative paths. Each [`Lane`] owns the stand-ins, evidence and
//! process marker in its scratch directory.

#![cfg(target_os = "linux")]

mod genmc;
mod kani;
mod rc11;
mod tlc;

use std::collections::BTreeMap;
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
use crate::restart::bounded;
use crate::rust_lane::Lane;
use crate::rust_lane_workflows::workflow::{
    HARDWARE_WORKFLOW, Keyed, WORKFLOW, lane_commands, read,
};

const SCRIPT: &str = "scripts/rust-lane.sh";

const COPIED: [&str; 7] = [
    "scripts",
    "verification",
    "crates/kestrike",
    "crates/spdk-sys",
    GENMC_RECORD,
    "Cargo.toml",
    "Cargo.lock",
];

const GENMC_RECORD: &str = "crates/kestrike-tools/src/tools/genmc_record/record.rs";

/// `commands` reads the two workflows as one text, so a lane's step in either is found.
fn commands() -> Keyed {
    lane_commands(&format!("{}{}", read(WORKFLOW), read(HARDWARE_WORKFLOW)))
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
    for path in [link, lane.path("evidence/../archive")] {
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
                "{lane_name}: the evidence path is a symbolic link or holds a `..` step: {shown}\n"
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
        fs::copy(top().join(relative), &to)
            .unwrap_or_else(|error| panic!("{}: {error}", relative.display()));
    }
    root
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
