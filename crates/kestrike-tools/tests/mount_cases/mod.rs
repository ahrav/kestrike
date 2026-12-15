#![cfg(target_os = "linux")]
//! Cases on the workspace lane's run of the cases that mount outside the hold, in `lane`, and on
//! the credit of the `unheld.txt` that run writes, in `credit`. Both read the `MOUNT_CASE`
//! declaration from the text of `scripts/rust-lane.sh`.

mod credit;
pub(crate) mod lane;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

/// If [`ran`] finds the child still running at or after `LIMIT`, it attempts to kill and reap the child,
/// then panics.
const LIMIT: Duration = Duration::from_secs(300);

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

fn lane_script() -> String {
    fs::read_to_string(top().join("scripts/rust-lane.sh")).expect("the lane script reads")
}

fn declaration(script: &str) -> &str {
    let start = script
        .find("\nMOUNT_CASE=(\n")
        .expect("the lane script declares MOUNT_CASE")
        + 1;
    let length = script[start..]
        .find("\n)\n")
        .expect("the declaration closes")
        + 2;
    &script[start..start + length]
}

fn listed(script: &str) -> Vec<String> {
    declaration(script)
        .lines()
        .filter_map(|line| line.strip_prefix("  "))
        .map(str::to_owned)
        .collect()
}

fn body(case: &str) -> String {
    format!("body ran {case}")
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("mount-cases-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

/// Each `ran` call overwrites `out` and `err` in `dir`; concurrent calls need separate directories to
/// preserve their output.
fn ran(command: &mut Command, dir: &Path) -> Ran {
    ran_within(command, dir, LIMIT).unwrap_or_else(|| panic!("the child ran past {LIMIT:?}"))
}

/// `ran_within` is [`ran`] under `limit`: for a child that still runs at or after `limit` it
/// attempts to kill and reap the child and returns `None`.
fn ran_within(command: &mut Command, dir: &Path, limit: Duration) -> Option<Ran> {
    let (out, err) = (dir.join("out"), dir.join("err"));
    let mut child = command
        .stdout(File::create(&out).expect("the output file is made"))
        .stderr(File::create(&err).expect("the error file is made"))
        .spawn()
        .expect("the child starts");
    let until = Instant::now() + limit;
    let status = loop {
        match child.try_wait().expect("the child is waited for") {
            Some(status) => break status,
            None if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let read = |path: &Path| {
        String::from_utf8_lossy(&fs::read(path).expect("a stream's file reads")).into_owned()
    };
    Some(Ran {
        code: status.code(),
        out: read(&out),
        err: read(&err),
    })
}
