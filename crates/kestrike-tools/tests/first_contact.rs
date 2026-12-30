#![cfg(target_os = "linux")]

//! A help word as a tool's one word. An operator who meets a tool asks it what it takes, as
//! `bash scripts/tool.sh <tool> -h`, and the launcher hands the word to the tool as it stands.
//! The case starts every tool of the table with `-h` and with `--help`, each as its one word, and
//! holds what such a start shows.

use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::tools::NAMES;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const WORDS: [&str; 2] = ["-h", "--help"];

/// The seconds `timeout` gives one start. A tool that prints its usage ends within a second on a
/// loaded host, and a tool that waits for standard input is cut here.
const LIMIT: &str = "60";

/// The status of a start that `timeout` cut at [`LIMIT`]. A start that outlasts the cut's SIGTERM
/// ends by SIGKILL, and `timeout` then ends by that signal, with no status.
const CUT: i32 = 124;

/// The tools that print no usage for a help word, each with what it does with the word.
const UNANSWERED: &[(&str, &str)] = &[
    (
        "chaos-receipt-replay",
        "reads no word and replays the receipts of the working directory's chaos tree",
    ),
    (
        "verify-receipts-child",
        "is started by `verify-receipts` alone and refuses the word as no child's name",
    ),
];

struct Answer {
    code: Option<i32>,
    text: String,
    made: Vec<String>,
}

/// `asked` starts `tool` with `word` as its one word and returns its status, its two streams joined,
/// and the names it left in its working directory, which `asked` removes.
///
/// The tool runs in the empty directory `root/made`, with a `PATH` of the one empty directory
/// `root/nowhere`, so a tool that takes the word as a name makes its entries where the case counts
/// them and finds no program to start. Its standard input is a pipe that the case holds open and
/// writes nothing to, as a terminal holds it: a tool that reads there does not end.
fn asked(root: &Path, tool: &str, word: &str) -> Answer {
    let made = root.join("made");
    let mut path = std::ffi::OsString::from("PATH=");
    path.push(root.join("nowhere"));
    let (input, held) = io::pipe().expect("a pipe is made");
    let output = Command::new("timeout")
        .args(["-k", "5", LIMIT, "env"])
        .arg(path)
        .arg(BINARY)
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args([tool, word])
        .current_dir(&made)
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the tools binary starts");
    drop(held);
    let mut names: Vec<String> = fs::read_dir(&made)
        .expect("the working directory lists")
        .map(|entry| {
            let entry = entry.expect("an entry of the working directory reads");
            entry.file_name().to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    if !names.is_empty() {
        fs::remove_dir_all(&made).expect("the working directory is removed");
        fs::create_dir(&made).expect("the working directory is made again");
    }
    Answer {
        code: output.status.code(),
        text: [output.stdout, output.stderr]
            .iter()
            .map(|stream| String::from_utf8_lossy(stream))
            .collect(),
        made: names,
    }
}

/// Whether `text` holds a usage: a line that opens with `usage:` in either case of its first
/// letter, or that holds `: usage:` behind the name of the tool or of its part.
fn states_usage(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("usage:") || line.starts_with("Usage:") || line.contains(": usage:")
    })
}

/// The first line of `text`, for a failure's sentence.
fn opening(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

/// Each tool, started with a help word as its one word, ends inside [`LIMIT`] with standard input
/// held open and leaves its working directory empty. Each tool outside [`UNANSWERED`] prints its
/// usage, and each tool of that table still prints none, so a row goes when its tool answers.
///
/// The case rejects three implementations that take a help word as an operand: one that makes a
/// directory of the word's name and starts a fetch into it, one that hands the word to the build it
/// starts, and one that takes the word as a name and reads standard input to its end.
#[test]
fn a_help_word_as_the_one_word_ends_promptly_makes_nothing_and_prints_the_usage() {
    let scratch = Scratch::within(scratch_root(), "first-contact");
    for directory in ["made", "nowhere"] {
        fs::create_dir(scratch.0.join(directory)).expect("a scratch directory is made");
    }
    let unanswered = |tool: &str| UNANSWERED.iter().any(|(name, _)| *name == tool);
    let mut failures = Vec::new();
    for tool in NAMES {
        for word in WORDS {
            let answer = asked(&scratch.0, tool, word);
            if answer.code.is_none_or(|code| code == CUT) {
                failures.push(format!("{tool} {word}: no end inside {LIMIT} s"));
                continue;
            }
            if !answer.made.is_empty() {
                failures.push(format!(
                    "{tool} {word}: made {:?} in its working directory",
                    answer.made
                ));
            }
            match (states_usage(&answer.text), unanswered(tool)) {
                (false, false) => failures.push(format!(
                    "{tool} {word}: no usage, exit {:?}, and its first line reads {:?}",
                    answer.code,
                    opening(&answer.text)
                )),
                (true, true) => failures.push(format!(
                    "{tool} {word}: prints a usage, so its row of UNANSWERED goes"
                )),
                _ => {}
            }
        }
    }
    for (name, _) in UNANSWERED {
        if !NAMES.contains(name) {
            failures.push(format!("{name}: a row of UNANSWERED names no tool"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} lines over {} tools:\n{}",
        failures.len(),
        NAMES.len(),
        failures.join("\n")
    );
}
