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

/// The tools whose usage for a help word stands on standard error or comes at a failing status,
/// for one of the two words or for both. The rule for a help word as the one word is the usage on
/// standard output at status 0, and a row goes when its tool meets it. A row that goes takes one
/// question with it: who starts the tool with one word that is data and no choice, and what
/// status 0 lets through there. A tool with such a caller belongs in [`NEVER_AT_ZERO`].
const NOT_AT_ZERO: &[&str] = &[
    "baseline-executor",
    "cargo-config",
    "chaos-judge-figure",
    "chaos-judge-invariant",
    "chaos-judge-ordering-validity",
    "chaos-judge-reach",
    "chaos-judge-reach-validity",
    "chaos-judge-validity",
    "chaos-reach-probe",
    "chaos-run-scenario",
    "fuzz-credit",
    "genmc-record",
    "hardware-gate",
    "json-field",
    "kind-receipt",
    "lane-probe",
    "lane-quarantine",
    "lane-read",
    "lane-summary",
    "lane-supervise",
    "measure-compare",
    "measure-composed",
    "measure-drive",
    "measure-host",
    "measure-judge",
    "measure-pair",
    "measure-raw",
    "measure-raw-pair",
    "measure-tape",
    "measure-trace",
    "native-install",
    "peak-rss",
    "plants-due",
    "probe-fence",
    "reach-measure",
    "rename-noreplace",
];

/// The tools that stand outside the rule, each with what its status 0 lets through. Such a tool
/// prints its usage for a help word at a status other than 0, for both words.
const NEVER_AT_ZERO: &[(&str, &str)] = &[(
    "pre-push-checks",
    "the pre-push hook starts it with the remote's name as its one word, and status 0 passes the push",
)];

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
    out: String,
    err: String,
    made: Vec<String>,
}

/// `asked` starts `tool` with `word` as its one word and returns its status, its two streams and the
/// names it left in its working directory, which `asked` removes.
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
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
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
/// usage, and each tool of that table still prints none, so a row goes when its tool answers. Each
/// tool outside the three tables prints the usage on standard output and ends 0 for both words, and
/// each tool of [`NOT_AT_ZERO`] still does not. Each tool of [`NEVER_AT_ZERO`] ends with another
/// status than 0 for both words.
///
/// The case rejects three implementations that take a help word as an operand: one that makes a
/// directory of the word's name and starts a fetch into it, one that hands the word to the build it
/// starts, and one that takes the word as a name and reads standard input to its end. For a tool
/// outside the tables it rejects a fourth, which answers the word as a usage fault, on standard
/// error or at a failing status. For a tool of [`NEVER_AT_ZERO`] it rejects a fifth, which answers
/// the word at status 0.
#[test]
fn a_help_word_as_the_one_word_ends_promptly_makes_nothing_and_prints_the_usage() {
    let scratch = Scratch::within(scratch_root(), "first-contact");
    for directory in ["made", "nowhere"] {
        fs::create_dir(scratch.0.join(directory)).expect("a scratch directory is made");
    }
    let unanswered = |tool: &str| UNANSWERED.iter().any(|(name, _)| *name == tool);
    let gate = |tool: &str| NEVER_AT_ZERO.iter().find(|(name, _)| *name == tool);
    let mut failures = Vec::new();
    for tool in NAMES {
        let mut at_zero = true;
        let mut ended = true;
        for word in WORDS {
            let answer = asked(&scratch.0, tool, word);
            if answer.code.is_none_or(|code| code == CUT) {
                failures.push(format!("{tool} {word}: no end inside {LIMIT} s"));
                ended = false;
                continue;
            }
            at_zero &= answer.code == Some(0) && states_usage(&answer.out);
            if let (Some(0), Some((_, reason))) = (answer.code, gate(tool)) {
                failures.push(format!("{tool} {word}: ends 0, and {reason}"));
            }
            if !answer.made.is_empty() {
                failures.push(format!(
                    "{tool} {word}: made {:?} in its working directory",
                    answer.made
                ));
            }
            let usage = states_usage(&answer.out) || states_usage(&answer.err);
            match (usage, unanswered(tool)) {
                (false, false) => failures.push(format!(
                    "{tool} {word}: no usage, exit {:?}, and its first line reads {:?}",
                    answer.code,
                    opening(&[answer.out.as_str(), answer.err.as_str()].concat())
                )),
                (true, true) => failures.push(format!(
                    "{tool} {word}: prints a usage, so its row of UNANSWERED goes"
                )),
                _ => {}
            }
        }
        if !ended || gate(tool).is_some() {
            continue;
        }
        match (at_zero, NOT_AT_ZERO.contains(tool), unanswered(tool)) {
            (false, false, false) => failures.push(format!(
                "{tool}: a help word's usage stands on standard error or comes at a failing status"
            )),
            (true, true, _) => failures.push(format!(
                "{tool}: prints the usage on standard output at 0, so its row of NOT_AT_ZERO goes"
            )),
            _ => {}
        }
    }
    let listed = (UNANSWERED.iter().chain(NEVER_AT_ZERO))
        .map(|(name, _)| name)
        .chain(NOT_AT_ZERO);
    for name in listed {
        if !NAMES.contains(name) {
            failures.push(format!("{name}: a row of a table names no tool"));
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
