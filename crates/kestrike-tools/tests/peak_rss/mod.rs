//! Each invocation runs in a process of its own so its group and signal dispositions belong to that case.

#![cfg(target_os = "linux")]

mod checks;
mod corpus;
mod errors;
mod fixture;
mod group;
mod hold;
mod raw;
mod recorder;
mod replay;
mod roles;
mod runs;
mod start;
mod tool;

use crate::{
    paths::tests::Scratch,
    restart::{bounded, executable, shell_token, shell_word},
    weaken_orderings::scratch,
};
use kestrike_tools::json as crate_json;
use std::os::unix::{ffi::OsStrExt, fs::symlink};
use std::{
    env, fs,
    path::Path,
    process::{Command, Output},
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(60);
const PLACE: &str = "KESTRIKE_PEAK_CASE";

pub(crate) fn files() -> Scratch {
    let root = scratch("peak");
    for role in ["runner", "memory", "prober", "changer"] {
        let script = format!(
            "#!/bin/sh\n{PLACE}={}\nexport {PLACE}\n{}: > \"${{{PLACE}}}/{role}.args\" || exit 125\nfor arg do printf '%s\\0' \"$arg\" >> \"${{{PLACE}}}/{role}.args\" || exit 125; done\nexec {} --exact peak_rss::roles::{role} --nocapture 3>&1 >/dev/null\n",
            shell_word(&root.0),
            shell_token(PLACE),
            shell_word(&env::current_exe().unwrap())
        );
        executable(&root.0.join(role), &script);
    }
    symlink("memory", root.0.join("kestrike-0123abcd")).unwrap();
    root
}

fn launcher(dir: &Path, program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(dir)
        .env_clear()
        .env("PEAK_RSS_RECORD", "peak-rss.txt");
    cmd
}

fn command(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = launcher(dir, dir.join("runner"));
    cmd.env("PATH", dir).args(args);
    cmd
}

fn run(cmd: Command) -> Output {
    bounded(cmd, LIMIT)
}

fn outcome(out: &Output, code: i32, stdout: &[u8]) {
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    assert_eq!(out.stdout, stdout, "{out:?}");
    assert_eq!(out.stderr, b"", "{out:?}");
}

pub(crate) fn leave_own() {
    let (Some(place), Ok(runner)) = (env::var_os("PEAK_RSS_OWN"), env::var("PEAK_RSS_RUNNER"))
    else {
        return;
    };
    if runner.parse() != Ok(std::os::unix::process::parent_id()) {
        return;
    }
    // SAFETY: zero initializes the integer counters and timeval fields of rusage, and getrusage
    // writes one rusage through the pointer.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    assert_eq!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) },
        0
    );
    fs::write(place, format!("{}\n", usage.ru_maxrss)).expect("the runner's file takes the peak");
}

fn own_record(dir: &Path) -> Vec<(String, String, u64, Option<u64>)> {
    let text = fs::read_to_string(dir.join("peak-rss.txt")).unwrap();
    text.strip_suffix('\n')
        .unwrap()
        .split('\n')
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            let (own, [binary, end, peak]) = match fields[..] {
                [binary, end, peak] => (None, [binary, end, peak]),
                [binary, end, peak, own] => (Some(own.parse().unwrap()), [binary, end, peak]),
                _ => panic!("bad row: {line}"),
            };
            (binary.into(), end.into(), peak.parse().unwrap(), own)
        })
        .collect()
}

fn record(dir: &Path) -> Vec<(String, String, u64)> {
    let text = fs::read_to_string(dir.join("peak-rss.txt")).unwrap();
    text.strip_suffix('\n')
        .unwrap()
        .split('\n')
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            let [binary, end, peak] = fields[..] else {
                panic!("bad row: {line}")
            };
            (binary.into(), end.into(), peak.parse().unwrap())
        })
        .collect()
}
