#![cfg(target_os = "linux")]

//! For tools outside [`UNANSWERED`] and [`STARTED`], `-h` and `--help` produce identical help: exit 0,
//! the help on standard output and an empty standard error.

use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::tools::NAMES;

use crate::paths::tests::Scratch;
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const RUN: Duration = Duration::from_secs(60);

const WORDS: [&str; 2] = ["-h", "--help"];

/// Each tool that ends `-h` and `--help` with the nonzero status beside its name.
const UNANSWERED: &[(&str, i32)] = &[
    ("baseline-executor", 2),
    ("cargo-config", 2),
    ("chaos-judge-figure", 2),
    ("chaos-judge-invariant", 2),
    ("chaos-judge-ordering-validity", 2),
    ("chaos-judge-reach", 2),
    ("chaos-judge-reach-validity", 2),
    ("chaos-judge-validity", 2),
    ("chaos-reach-probe", 2),
    ("chaos-run-scenario", 2),
    ("fuzz-credit", 2),
    ("genmc-record", 2),
    ("hardware-gate", 2),
    ("json-field", 2),
    ("kind-receipt", 2),
    ("lane-probe", 2),
    ("lane-quarantine", 2),
    ("lane-read", 2),
    ("lane-summary", 2),
    ("lane-supervise", 125),
    ("measure-drive", 2),
    ("measure-judge", 2),
    ("measure-pair", 2),
    ("measure-raw", 2),
    ("measure-raw-pair", 2),
    ("measure-tape", 2),
    ("measure-trace", 1),
    ("native-install", 2),
    ("peak-rss", 2),
    ("plants-due", 2),
    ("reach-measure", 2),
    ("verify-receipts-child", 2),
];

/// Tools in `STARTED` treat `-h` and `--help` as ordinary arguments and begin execution.
const STARTED: &[&str] = &[
    "chaos-receipt-replay",
    "pre-push-checks",
    "suite-with-selection",
];

fn asked(scratch: &Path, tool: &str, word: &str) -> Output {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let mut command = Command::new(BINARY);
    command
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .arg(tool)
        .arg(word)
        .current_dir(scratch)
        .env_clear()
        .env("PATH", path)
        .env("HOME", scratch);
    bounded(command, RUN)
}

fn listed(tool: &str) -> bool {
    STARTED.contains(&tool) || UNANSWERED.iter().any(|(name, _)| *name == tool)
}

#[test]
fn the_tables_ascend_name_tools_alone_and_share_no_name() {
    let unanswered: Vec<&str> = UNANSWERED.iter().map(|(name, _)| *name).collect();
    assert!(unanswered.is_sorted(), "{unanswered:?}");
    assert!(STARTED.is_sorted(), "{STARTED:?}");
    for name in unanswered.iter().chain(STARTED) {
        assert!(NAMES.contains(name), "{name} names no tool");
    }
    for name in STARTED {
        assert!(!unanswered.contains(name), "{name} stands in both tables");
    }
    for (name, status) in UNANSWERED {
        assert_ne!(*status, 0, "{name}: a help ends with status 0");
    }
}

/// A single failure reports every tool that violates the help contract.
#[test]
fn every_tool_outside_the_tables_answers_both_help_words_with_its_help() {
    let scratch = Scratch::within(scratch_root(), "first-words-help");
    let mut faults = Vec::new();
    for tool in NAMES.iter().filter(|tool| !listed(tool)) {
        let answers = WORDS.map(|word| asked(&scratch.0, tool, word));
        for (word, answer) in WORDS.iter().zip(&answers) {
            if answer.status.code() != Some(0) {
                faults.push(format!("{tool} {word}: ended {:?}", answer.status.code()));
            }
            if answer.stdout.is_empty() {
                faults.push(format!("{tool} {word}: no help on standard output"));
            }
            if !answer.stderr.is_empty() {
                let said = String::from_utf8_lossy(&answer.stderr);
                faults.push(format!("{tool} {word}: standard error holds {said:?}"));
            }
        }
        if answers[0].stdout != answers[1].stdout {
            faults.push(format!("{tool}: -h and --help print different helps"));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn a_tool_of_the_table_ends_both_help_words_with_its_row_s_status() {
    let scratch = Scratch::within(scratch_root(), "first-words-rows");
    let mut faults = Vec::new();
    for (tool, status) in UNANSWERED {
        for word in WORDS {
            let ended = asked(&scratch.0, tool, word).status.code();
            if ended != Some(*status) {
                faults.push(format!(
                    "{tool} {word}: ended {ended:?}, and its row holds {status}"
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
