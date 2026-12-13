//! The tool `tracker-references` fails a tree that names a tracker item or a code review.
//!
//! [`rule::found`] is the one rule. `--staged` reads each file of the index that differs from
//! `HEAD`, whole, which the pre-commit hook starts; `--commit` reads every file of one commit's
//! tree, which the `tracker-references` workflow starts on its checkout's head. Both read the
//! tree's own `chaos/project.yaml` for the paths the chaos contract freezes, and both read a file
//! from Git's object store, so neither depends on a path's attributes or on the work tree.

pub const NAME: &str = "tracker-references";

mod rule;
mod tree;

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

pub use rule::{exempt, found, known, listing};
pub use tree::{Mode, entries, frozen, texts};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::{caller_environ, git_spawned};
#[cfg(target_os = "linux")]
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;
use crate::tools::no_python::{SETS, STORED, Start, is_object_id, output};

const USAGE: &str = "usage: tracker-references [-h] (--staged | --commit COMMIT)";

/// The line that follows the findings on standard error.
const FOUND: &str =
    "tracker references found; state what the code, document or record holds instead.";

const OPTIONS: [Opt; 3] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--staged"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--commit"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

fn help() -> String {
    format!(
        "{USAGE}\n\n\
         Fail a tree that names a tracker item or a code review. A line fails for a number\n\
         behind the character number sign, for a number behind the word issue, ticket, pull\n\
         request, PR or merge request, for the word blotter in front of one of those words, for\n\
         a repository's name joined to a number by a number sign, for a link to an issue or a\n\
         pull request, and for a member named issue or pull_request that holds a number. A\n\
         reference split over two adjacent lines fails at its second line.\n\n\
         A number behind a number sign passes as an AArch64 immediate in an instruction, as\n\
         the number of a protocol Report, behind PKCS, element, DMB, DSB, ISB, PASS and FAIL,\n\
         in front of SMP, in a stack frame or a fuzzer log line, in a numeric character\n\
         reference, in a version or an address, as a colour value of an SVG file, and in the\n\
         recorded disassembly of the tag-compare scan.\n\n\
         The tool leaves these paths unread: chaos/, each path the tree's\n\
         chaos/project.yaml lists under frozen_paths, and the chaos tools' recorded cases\n\
         under crates/kestrike-tools/tests/. In the campaign supervisor's known-findings rows\n\
         the member issue passes. A file with a NUL byte in its first 8000 bytes is unread.\n\n\
         Exit 0 with no output for a tree that passes. Exit 1 with one line on standard output\n\
         for each failing line, as path, line number and the fragments found, and one line on\n\
         standard error. Exit 2 with one line on standard error where Git fails, where a\n\
         reply of Git has another form than the tool reads and where COMMIT names no single\n\
         commit.\n\n\
         optional arguments:\n  \
         -h, --help       show this help message and exit\n  \
         --staged         read each file of the index that differs from HEAD\n  \
         --commit COMMIT  read every file of one commit's tree\n"
    )
}

/// `commit` resolves `rev` to a single commit's full object ID.
fn commit(start: Start<'_>, rev: &OsStr) -> Result<String, String> {
    let rev = rev
        .to_str()
        .ok_or("--commit names no commit in UTF-8".to_owned())?;
    let peeled = format!("{rev}^{{commit}}");
    let reply = output(
        start,
        &["rev-parse", "--verify", "--end-of-options", &peeled],
    )?;
    match reply.strip_suffix(b"\n").map(std::str::from_utf8) {
        Some(Ok(id)) if is_object_id(id.as_bytes()) => Ok(id.to_owned()),
        _ => Err(format!("--commit {rev:?} names no single commit")),
    }
}

/// `judged` returns one line for each failing line of the tree `mode` names, in the listing's
/// order.
fn judged(start: Start<'_>, mode: &Mode) -> Result<Vec<String>, String> {
    let listed = entries(start, mode)?;
    let frozen = frozen(start, &listed)?;
    let read: Vec<&tree::Entry> = listed
        .iter()
        .filter(|entry| entry.judged && !exempt(&entry.path, &frozen))
        .collect();
    let ids: Vec<&str> = read.iter().map(|entry| entry.id.as_str()).collect();
    let mut lines = Vec::new();
    for (entry, bytes) in read.iter().zip(texts(start, &ids)?) {
        let path = String::from_utf8_lossy(&entry.path);
        for (line, fragments) in found(&entry.path, &bytes) {
            lines.push(format!(
                "{}:{line}: {}\n",
                escaped(&path),
                fragments.join(", ")
            ));
        }
    }
    Ok(lines)
}

/// `run` reads the tree its arguments name in this process's environment and working directory.
/// It returns 0 with no output where the tree passes, 1 with one line on standard output for each
/// failing line and [`FOUND`] on standard error, and 2 with one line on standard error where the
/// tree has no verdict or the command line is refused. The help goes to standard output with exit
/// 0. It returns 120 where a write to a stream fails.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = help();
    let reader = Reader::new(NAME, USAGE, &help, Prefixes::Refuse, &OPTIONS);
    let parsed = match reader.parse(args) {
        Parsed::Run(values) => match (values.flag("--staged"), values.get("--commit")) {
            (true, None) => Parsed::Run(None),
            (false, Some(rev)) => Parsed::Run(Some(rev.to_owned())),
            _ => reader.refuse("exactly one of --staged and --commit is required".into()),
        },
        Parsed::Help(text) => Parsed::Help(text),
        Parsed::Refused { code, text } => Parsed::Refused { code, text },
    };
    let rev = match parsed {
        Parsed::Run(rev) => rev,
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
    if let Err(sentence) = refuse_ignored_sigchld() {
        return refused(&sentence);
    }
    let environ = caller_environ();
    let start = |args: &[&str], piped: bool| {
        git_spawned(&environ, |git| {
            let input = if piped { Stdio::piped() } else { Stdio::null() };
            git.args(STORED)
                .args(args)
                .envs(SETS)
                .stdin(input)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
    };
    let lines = rev
        .map_or(Ok(Mode::Staged), |rev| {
            commit(&start, &rev).map(Mode::Commit)
        })
        .and_then(|mode| judged(&start, &mode));
    let lines = match lines {
        Ok(lines) => lines,
        Err(sentence) => return refused(&sentence),
    };
    if lines.is_empty() {
        return 0;
    }
    match emit(stdout.as_fd(), &lines.concat()) {
        Ok(()) => fail(&format!("{FOUND}\n"), 1),
        Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
    }
}

/// `bytes_of` is the path of `name` as Git lists it.
pub(crate) fn bytes_of(name: &OsStr) -> &[u8] {
    name.as_bytes()
}
