//! The CLI reports three range outcomes: one line on standard output for a range that passes,
//! one line on standard error for each fault, and one line on standard error for a range with no
//! verdict.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use super::NAME;
use super::range::{Range, Refusal, read};
use super::rows::ROWS;
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::caller_environ;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;

const USAGE: &str = "usage: python-rise [-h] --base BASE [--head HEAD]";

const OPTIONS: [Opt; 3] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--base"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["--head"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

fn help() -> String {
    format!(
        "{USAGE}\n\n\
         Fail a range of commits in which a Python file is new or grows.\n\n\
         The tool reads each commit on the first-parent line from BASE, not included, to HEAD,\n\
         included, and compares it with its first parent, with renames turned off. In a commit, a\n\
         path whose name ends in .py fails where the commit adds it, where the commit adds more\n\
         lines to it than it removes, and where Git counts no lines for it, as for a file Git\n\
         reads as binary. A commit passes for the Python file at PATH where it also adds the row\n\
         file {ROWS}PATH.lines\n\
         or raises the count its first parent holds there, both are regular files at the commit,\n\
         and that row file holds the file's count of line feed bytes at the commit.\n\n\
         Exit 0 with one line on standard output: the base, the head, the count of commits read\n\
         and the count of Python files they add, change or delete. Exit 1 with one line on\n\
         standard error for each failing file of each commit: the commit, the path, the lines\n\
         added and removed, and the fault. Exit 2 with one line on standard error where BASE or\n\
         HEAD names no single commit, where BASE is off the first-parent line of HEAD, where Git\n\
         fails, and where a reply of Git has another form than the tool reads.\n\n\
         optional arguments:\n  \
         -h, --help   show this help message and exit\n  \
         --base BASE  the commit ahead of the first commit read\n  \
         --head HEAD  the last commit read, HEAD by default\n"
    )
}

fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
}

/// `ended` returns the exit code, the text for standard output, and the text for standard error.
/// Control characters of a path and of Git's error text are written as escapes, so each line of
/// the text is one fault or one refusal.
fn ended(read: &Result<Range, Refusal>) -> (u8, String, String) {
    match read {
        Err(refusal) => {
            let line = format!("{NAME}: {}\n", escaped(&refusal.to_string()));
            (2, String::new(), line)
        }
        Ok(range) if range.faults.is_empty() => {
            let line = format!(
                "{NAME}: {}..{}: {} read, {} changed\n",
                range.base,
                range.head,
                counted(range.commits, "commit"),
                counted(range.files, "Python file"),
            );
            (0, line, String::new())
        }
        Ok(range) => {
            let lines = range
                .faults
                .iter()
                .map(|fault| format!("{NAME}: {fault}\n"))
                .collect();
            (1, String::new(), lines)
        }
    }
}

/// `run` reads the range of `--base` and `--head`, `HEAD` by default, in this process's
/// environment and working directory, and returns the code of [`ended`]. The help goes to
/// standard output with exit 0, and a refused command line to standard error with exit 2. It
/// returns 120 where a write to a stream fails. `run` installs the SIGXFSZ handler before
/// parsing arguments and returns 2 if handler installation fails and the diagnostic reaches
/// standard error.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = help();
    let reader = Reader::new(NAME, USAGE, &help, Prefixes::Refuse, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => {
            return match emit(stdout.as_fd(), &text) {
                Ok(()) => 0,
                Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
            };
        }
        Parsed::Refused { code, text } => return fail(&text, code),
    };
    let base = values.get("--base").unwrap_or(OsStr::new(""));
    let head = values.get("--head").unwrap_or(OsStr::new("HEAD"));
    let (code, out, err) = ended(&read(&caller_environ(), base, head));
    if let Err(error) = emit(stdout.as_fd(), &out) {
        return fail(&format!("{NAME}: standard output: {error}\n"), 120);
    }
    fail(&err, code)
}
