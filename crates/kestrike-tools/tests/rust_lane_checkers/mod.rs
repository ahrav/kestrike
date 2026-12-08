//! The cases of the checker lanes of `scripts/rust-lane.sh`: `tlc`, `genmc`, `kani`, `kani-compare`
//! and `rc11`. Each case builds a [`Lane`] and starts the lane script from the checkout's top or
//! from a fixture tree under the `Lane`'s scratch directory, with stand-ins in that directory ahead of
//! the host's `PATH`. The lane script starts the host's `python3` for its judges and its inline
//! programs; the stand-ins are shell files. The `Lane` lives to the case's last assertion, so its drop
//! runs behind every read and sends `SIGKILL` to each process its scans find carrying its marker.

#![cfg(target_os = "linux")]

mod genmc;
mod kani;
mod rc11;
mod tlc;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::text::Text;

use crate::pre_push_checks::push::{Run, top};
use crate::rust_lane::Lane;
use crate::rust_lane_workflows::workflow::{
    HARDWARE_WORKFLOW, Keyed, WORKFLOW, lane_commands, read,
};

const SCRIPT: &str = "scripts/rust-lane.sh";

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

fn checkout(relative: &str) -> PathBuf {
    top().join(relative)
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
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

fn integer(value: &Value) -> i64 {
    match value {
        Value::Integer(number) => number
            .to_string()
            .parse()
            .unwrap_or_else(|error| panic!("{number} fits an i64: {error}")),
        other => panic!("{other:?} is no integer"),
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

/// `names` returns the UTF-8 entry names in `directory` that start with `prefix` and end with
/// `suffix`, in sorted order, and an empty vector when `fs::read_dir` reports `NotFound`.
fn names(directory: &Path, prefix: &str, suffix: &str) -> Vec<String> {
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    let mut found: Vec<String> = listing
        .map(|entry| entry.expect("the entry is listed").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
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
