//! A report with zero faults yields exit status 0; a report with faults yields status 1. An
//! error of `judged` yields status 2 and one line on standard error.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

use super::NAME;
use super::judge::{KEPT, Reading, judged};
use super::top::{ALTERNATES, CEILING, LEVEL, apart, ceiling, unredirected};
use crate::args::{Commands, Kind, Opt, Parsed, Prefixes, Reader, Word};
use crate::git::{caller_environ, git_spawned};
#[cfg(target_os = "linux")]
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;
use crate::tools::no_python::{SETS, STORED, WHOLE, output};

const USAGE: &str = "usage: record-places [-h] {pinned,moved} ...";
const PINNED_USAGE: &str = "usage: record-places pinned [-h]";
const MOVED_USAGE: &str = "usage: record-places moved [-h]";

const HELP: [Opt; 1] = [Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
}];

const OPTIONS: &str = "\noptional arguments:\n  -h, --help  show this help message and exit\n";

/// Git configuration can direct Trace2 output to a file or to a descriptor of the child. Each
/// of these variables outranks its configured target, and the value `0` turns the target off.
const UNTRACED: [(&str, &str); 3] = [
    ("GIT_TRACE2", "0"),
    ("GIT_TRACE2_EVENT", "0"),
    ("GIT_TRACE2_PERF", "0"),
];

const OWN: [&str; 3] = ["rev-parse", "--resolve-git-dir", ".git"];

/// `run` returns 120 where a write to a stream fails.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = format!(
        "{USAGE}\n\n{}\npositional arguments:\n  {{pinned,moved}}\n    pinned    hold each \
         place to the commit its record names\n    moved     report each quotation that stands \
         on no line of its path in the working tree\n{OPTIONS}",
        include_str!("help.md")
    );
    let (pinned_help, moved_help) = (
        format!("{PINNED_USAGE}\n{OPTIONS}"),
        format!("{MOVED_USAGE}\n{OPTIONS}"),
    );
    let word = |word, usage, help| Word {
        word,
        reader: Reader::new(NAME, usage, help, Prefixes::Refuse, &HELP),
    };
    let words = [
        word("pinned", PINNED_USAGE, &pinned_help),
        word("moved", MOVED_USAGE, &moved_help),
    ];
    let reading = match Commands::new(NAME, USAGE, &help, &words).parse(args) {
        Parsed::Run((0, _)) => Reading::Pinned,
        Parsed::Run(_) => Reading::Moved,
        Parsed::Help(text) => {
            return match emit(stdout.as_fd(), &text) {
                Ok(()) => 0,
                Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
            };
        }
        Parsed::Refused { code, text } => return fail(&text, code),
    };
    let refused = |sentence: &str| fail(&format!("{NAME}: {}\n", escaped(sentence)), 2);
    #[cfg(target_os = "linux")]
    if reading == Reading::Pinned
        && let Err(sentence) = refuse_ignored_sigchld()
    {
        return refused(&sentence);
    }
    let mut environ = caller_environ();
    environ.retain(|(name, _)| !name.as_bytes().starts_with(b"GIT_TRACE"));
    let ceiling = match reading {
        Reading::Pinned => ceiling(top, &environ).ok().flatten(),
        Reading::Moved => None,
    };
    let start = |args: &[&str], piped: bool| {
        git_spawned(&environ, |git| {
            let input = if piped { Stdio::piped() } else { Stdio::null() };
            git.args(STORED)
                .args(args)
                .envs(SETS)
                .envs(UNTRACED)
                .current_dir(top)
                .stdin(input)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            unredirected(git);
            git.env_remove(ALTERNATES);
            if let Some(ceiling) = &ceiling {
                git.env(CEILING, ceiling);
            }
            Ok(())
        })
    };
    if reading == Reading::Pinned {
        // A repository whose `core.worktree` names `top` prints `top` as its top level, so `OWN`
        // holds `top` to its own `.git` entry.
        let strayed = match output(&start, &LEVEL) {
            Ok(printed) => apart(top, &printed),
            Err(sentence) => Some(sentence),
        };
        let strayed = strayed.or_else(|| {
            let own = output(&start, &OWN).err()?;
            Some(format!(
                "{} holds no repository of its own: {own}",
                top.display()
            ))
        });
        if let Some(sentence) = strayed {
            return refused(&sentence);
        }
    }
    let verdict = match judged(&start, top, reading, WHOLE, KEPT) {
        Ok(verdict) => verdict,
        Err(sentence) => return refused(&sentence),
    };
    let report: String = verdict
        .lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    if let Err(error) = emit(stdout.as_fd(), &report) {
        return fail(&format!("{NAME}: standard output: {error}\n"), 120);
    }
    let advice = match reading {
        Reading::Pinned => {
            "bring each quotation to the words its path holds where the record reads it"
        }
        Reading::Moved => {
            "read each place and its row, bring the row to the tree's words and name a commit \
             that holds them"
        }
    };
    match verdict.faults {
        0 => 0,
        1 => fail(&format!("{NAME}: 1 line states a fault; {advice}\n"), 1),
        faults => fail(
            &format!("{NAME}: {faults} lines state a fault; {advice}\n"),
            1,
        ),
    }
}
