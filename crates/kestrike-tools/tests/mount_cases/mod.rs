#![cfg(target_os = "linux")]

mod credit;
mod lane;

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
        .find("\nMOUNT_CASES=(\n")
        .expect("the lane script declares MOUNT_CASES")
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

fn passed(case: &str) -> String {
    format!("test {case} ... ok")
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
    let (out, err) = (dir.join("out"), dir.join("err"));
    let mut child = command
        .stdout(File::create(&out).expect("the output file is made"))
        .stderr(File::create(&err).expect("the error file is made"))
        .spawn()
        .expect("the child starts");
    let until = Instant::now() + LIMIT;
    let status = loop {
        match child.try_wait().expect("the child is waited for") {
            Some(status) => break status,
            None if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the child ran past {LIMIT:?}");
            }
        }
    };
    let read = |path: &Path| {
        String::from_utf8_lossy(&fs::read(path).expect("a stream's file reads")).into_owned()
    };
    Ran {
        code: status.code(),
        out: read(&out),
        err: read(&err),
    }
}
