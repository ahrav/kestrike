//! The lane cases' bench: a scratch directory that holds a lane's evidence, the two pinned files and
//! a stand-in image, and the adapter that credits that evidence.
//!
//! The stand-in image is the executable `tools`, a `/bin/sh` script that the recorded document
//! `lane_recorded.json` holds: it appends each start to `log`, prints `stdout` and `stderr`, and
//! sources `act`.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use super::{LaneAdapter, lane_judge};
use crate::fixtures::tests::script;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::Text;

pub(crate) static DOCUMENT: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("lane_recorded.json")).expect("the recorded document is JSON")
});

pub(crate) const REPORT: &str = "{\"obligations\": [], \"refusals\": []}\n";

/// The name of the stand-in image in a bench.
pub(crate) const IMAGE: &str = "tools";

/// The text that stands in a recorded row for the digest of [`lane_judge`].
pub(crate) const JUDGE: &str = "<judge>";

/// `judge` is the digest the adapter writes as `judge_sha256`.
pub(crate) fn judge() -> Text {
    lane_judge().expect("the lane's judges are judges of the build")
}

pub(crate) fn string_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

pub(crate) fn verifier() -> &'static str {
    let Value::Object(document) = &*DOCUMENT else {
        unreachable!("the document is an object")
    };
    string_of(document.get("verifier")).expect("the document holds the verifier")
}

pub(crate) fn made(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(crate) fn directory(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub(crate) fn populate(top: &Path) {
    directory(&top.join("lane"));
    for (name, bytes) in [
        ("lane/receipt.json", "{}"),
        ("catalog.json", "{\"records\": []}"),
        ("expected.json", "{\"cases\": []}"),
        ("stdout", REPORT),
        ("stderr", ""),
        ("act", "exit 0\n"),
    ] {
        made(&top.join(name), bytes.as_bytes());
    }
    script(&top.join(IMAGE), verifier());
}

pub(crate) fn pinned_at(top: &Path) -> [Text; 2] {
    ["catalog.json", "expected.json"].map(|name| {
        fs::read(top.join(name)).map_or_else(
            |_| Text::from("0".repeat(64)),
            |data| hexdigest(&data).into(),
        )
    })
}

pub(crate) fn adapter_at(top: &Path, limit: Duration) -> LaneAdapter {
    LaneAdapter {
        image: top.join(IMAGE),
        catalog: top.join("catalog.json"),
        quint: top.join("expected.json"),
        top: top.to_path_buf(),
        limit,
        pinned: pinned_at(top),
        environ: Vec::new(),
    }
}

/// `Bench` keeps one case's lane files in a private scratch directory, which the child uses as its
/// working directory.
pub(crate) struct Bench {
    scratch: Scratch,
}

impl Bench {
    pub(crate) fn new(label: &str) -> Self {
        let bench = Self {
            scratch: Scratch::new(label),
        };
        populate(bench.top());
        bench
    }

    pub(crate) fn top(&self) -> &Path {
        &self.scratch.0
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.top().join(name)
    }

    pub(crate) fn text(&self, name: &str) -> Text {
        Text::from_os(self.path(name).as_os_str())
    }

    pub(crate) fn put(&self, name: &str, bytes: &[u8]) {
        let new = self.path(&format!("{name}.put"));
        made(&new, bytes);
        fs::rename(&new, self.path(name)).expect("the new file takes the name");
    }

    pub(crate) fn remove(&self, name: &str) {
        fs::remove_file(self.path(name)).expect("the file is removed");
    }

    pub(crate) fn adapter(&self, limit: Duration) -> LaneAdapter {
        adapter_at(self.top(), limit)
    }

    /// `starts` holds one list for each `start` line of the log: the lines behind it, which the
    /// stand-in writes as its working directory, its own path and its arguments.
    pub(crate) fn starts(&self) -> Vec<Vec<OsString>> {
        let log = match fs::read(self.path("log")) {
            Ok(log) => log,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
            Err(error) => panic!("the log is read: {error}"),
        };
        let mut starts: Vec<Vec<OsString>> = Vec::new();
        for line in log
            .strip_suffix(b"\n")
            .unwrap_or(&log)
            .split(|&byte| byte == b'\n')
        {
            match starts.last_mut() {
                _ if line == b"start" => starts.push(Vec::new()),
                Some(start) => start.push(OsString::from_vec(line.to_vec())),
                None => panic!("the log opens with a start"),
            }
        }
        starts
    }
}
