#![cfg(target_os = "linux")]

//! The built tool `suite-shards` over a stand-in for a libtest executable. The stand-in answers a
//! listing with seven cases and a benchmark, and writes the words of every other start into a
//! file of that start and the start's process group into another, so a case reads which shard
//! got which words and which group it stood in.

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use crate::paths::tests::Scratch;
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The stand-in. A start that holds the case `delta` counts it as failed and exits 101 where the
/// file `fails` stands beside the stand-in; every other start counts its cases as passed. Where
/// the file `waits` stands there, a start becomes a `sleep` of a minute behind its two records.
const STAND_IN: &str = r#"#!/bin/sh
here=${0%/*}
if [ "$1" = --list ]; then
  printf '%s: test\n' alpha beta gamma delta epsilon zeta eta
  printf 'speed: benchmark\n'
  exit 0
fi
printf '%s\n' "$@" > "$here/runs/$$"
read -r _ _ _ _ group _ < "/proc/$$/stat"
echo "$group" > "$here/groups/$$"
if [ -e "$here/waits" ]; then exec sleep 60; fi
passed=0 failed=0
for word in "$@"; do
  case $word in
    -*) ;;
    delta) if [ -e "$here/fails" ]; then failed=1; else passed=$((passed + 1)); fi ;;
    *) passed=$((passed + 1)) ;;
  esac
done
if [ "$failed" = 1 ]; then
  echo "test result: FAILED. $passed passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"
  exit 101
fi
echo "test result: ok. $passed passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"
"#;

/// `made` returns a scratch directory that holds the stand-in as `suite` and the empty
/// directories `runs` and `groups`.
fn made() -> Scratch {
    let scratch = Scratch::within(scratch_root(), "suite-shards");
    for name in ["runs", "groups"] {
        fs::create_dir(scratch.0.join(name)).expect("a directory of the starts is made");
    }
    executable(&scratch.0.join("suite"), STAND_IN);
    scratch
}

/// `ran` starts the tool with `words` behind its name, in `top`.
fn ran(top: &Path, words: &[&str]) -> Output {
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("suite-shards")
        .args(words)
        .current_dir(top);
    bounded(command, Duration::from_secs(60))
}

/// `starts` returns the words of each start the stand-in recorded, the starts in the order of
/// their first case.
fn starts(top: &Path) -> Vec<Vec<String>> {
    let mut starts: Vec<Vec<String>> = fs::read_dir(top.join("runs"))
        .expect("the directory of the starts lists")
        .map(|entry| {
            let path = entry.expect("the directory of the starts lists").path();
            let text = fs::read_to_string(path).expect("a start's words read");
            text.lines().map(str::to_owned).collect()
        })
        .collect();
    starts.sort_by(|a, b| a.get(2).cmp(&b.get(2)));
    starts
}

/// Three shards of two test threads over the seven listed cases: three starts, each with the
/// thread count and `--exact` ahead of its cases, and the cases dealt in turns, so each case runs
/// once and the benchmark's line gives no case. The report's last line sums seven passed cases.
#[test]
fn every_listed_case_runs_in_one_shard_with_the_asked_test_threads() {
    let scratch = made();
    let output = ran(&scratch.0, &["3", "2", "./suite"]);
    let shown = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{shown}");
    let words = |cases: &[&str]| -> Vec<String> {
        let ahead = ["--test-threads=2", "--exact"];
        ahead
            .iter()
            .chain(cases)
            .map(|&word| word.to_owned())
            .collect()
    };
    assert_eq!(
        starts(&scratch.0),
        [
            words(&["alpha", "delta", "eta"]),
            words(&["beta", "epsilon"]),
            words(&["gamma", "zeta"]),
        ]
    );
    let last = shown.lines().last().expect("the report holds a line");
    assert!(
        last.starts_with(
            "suite-shards: 3 shards of 2 test threads: 7 passed; 0 failed; 0 ignored; 7 listed; "
        ),
        "{shown}"
    );
}

/// The shard that holds the failing case exits 101, and so does the tool, behind a report that
/// counts the failure. The other two shards have run their cases.
#[test]
fn a_failed_shard_makes_the_exit_101_beside_the_shards_that_passed() {
    let scratch = made();
    fs::write(scratch.0.join("fails"), "").expect("the mark of the failing case is written");
    let output = ran(&scratch.0, &["3", "2", "./suite"]);
    let shown = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(101), "{shown}");
    assert_eq!(starts(&scratch.0).len(), 3, "{shown}");
    let last = shown.lines().last().expect("the report holds a line");
    assert!(
        last.starts_with(
            "suite-shards: 3 shards of 2 test threads: 6 passed; 1 failed; 0 ignored; 7 listed; "
        ),
        "{shown}"
    );
}

/// Each of the three shards leads a process group of its own: the group it reads in its own
/// `/proc` entry is its process id. Shards that stood in the tool's group would all read the
/// group of the process that started the tool.
#[test]
fn each_shard_leads_a_process_group_of_its_own() {
    let scratch = made();
    let output = ran(&scratch.0, &["3", "2", "./suite"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let groups: Vec<(String, String)> = fs::read_dir(scratch.0.join("groups"))
        .expect("the directory of the groups lists")
        .map(|entry| {
            let entry = entry.expect("the directory of the groups lists");
            let id = entry.file_name().into_string().expect("a process id");
            let group = fs::read_to_string(entry.path()).expect("a start's group reads");
            (id, group.trim().to_owned())
        })
        .collect();
    assert_eq!(groups.len(), 3, "{groups:?}");
    for (id, group) in &groups {
        assert_eq!(id, group, "{groups:?}");
    }
}

/// `ended` holds where no process stands at `id` or the one that does has ended and waits for its
/// parent's read of its status.
fn ended(id: &str) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{id}/stat")) else {
        return true;
    };
    let state = stat.rsplit_once(") ").map(|(_, rest)| rest.as_bytes()[0]);
    state == Some(b'Z')
}

/// `within` reads `look` every 10 ms until it returns a value or `limit` has passed.
fn within<T>(limit: Duration, look: impl Fn() -> Option<T>) -> Option<T> {
    let begun = Instant::now();
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        if begun.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The tool dies by `SIGKILL` while its three shards sleep. Each shard asked for `SIGKILL` at
/// the end of the thread that started it, so each has ended within ten seconds. Shards that asked
/// for nothing would sleep out their minute as children of another process.
#[test]
fn a_tool_that_is_killed_takes_its_shards_with_it() {
    let scratch = made();
    fs::write(scratch.0.join("waits"), "").expect("the mark of the waiting starts is written");
    let mut tool = Command::new(BINARY);
    tool.arg(&scratch.0)
        .args(["suite-shards", "3", "2", "./suite"])
        .current_dir(&scratch.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut tool = tool.spawn().expect("the tool starts");
    let shards = within(Duration::from_secs(10), || {
        let listed = fs::read_dir(scratch.0.join("groups")).expect("the groups list");
        let ids: Vec<String> = listed
            .map(|entry| entry.expect("the groups list").file_name())
            .map(|name| name.into_string().expect("a process id"))
            .collect();
        (ids.len() == 3).then_some(ids)
    });
    tool.kill().expect("the tool takes SIGKILL");
    tool.wait().expect("the tool is reaped");
    let shards = shards.expect("three shards started within ten seconds");
    let gone = within(Duration::from_secs(10), || {
        shards.iter().all(|id| ended(id)).then_some(())
    });
    if gone.is_none() {
        for id in &shards {
            let id: libc::pid_t = id.parse().expect("a process id");
            // SAFETY: `kill` receives a process id and a signal number by value. The id names a
            // shard that this case started and found alive at its last read.
            unsafe { libc::kill(id, libc::SIGKILL) };
        }
    }
    assert!(gone.is_some(), "the shards {shards:?} outlive the tool");
}

/// `--skip` takes a value, which the tool cannot tell from a filter, so the word is refused with
/// exit 2 ahead of any start; a shard count of 0 is refused the same way.
#[test]
fn a_word_the_tool_cannot_place_and_a_count_of_zero_start_nothing() {
    let scratch = made();
    for words in [
        &["3", "2", "./suite", "--skip", "alpha"][..],
        &["0", "2", "./suite"],
    ] {
        let output = ran(&scratch.0, words);
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{words:?}: {said}");
        assert!(said.starts_with("suite-shards: "), "{words:?}: {said}");
        assert!(starts(&scratch.0).is_empty(), "{words:?}");
    }
}
