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
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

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
