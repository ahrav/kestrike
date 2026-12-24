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

pub use rule::{binary, exempt, found, known, listing};
pub use tree::{Mode, entries, frozen, texts};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::{caller_environ, git_spawned};
#[cfg(target_os = "linux")]
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::{Text, escaped, push_repr};
use crate::tools::no_python::{SETS, STORED, Start, is_object_id, output};
use crate::tools::record_places::top::launched;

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
         behind a number sign that opens a word: the sign stands at the line's start, behind\n\
         an escaped tab or line feed, or behind a character other than a letter, a digit, an\n\
         underscore, an ampersand, a dollar sign, a number sign and a slash, and no letter,\n\
         digit or underscore follows the number; for a number behind the word issue, ticket, pull request, PR or\n\
         merge request, with white space, a number sign or, for every word but issue, a colon\n\
         between them; for the word blotter in front of issue, pull request or PR; for\n\
         owner/name joined to a number by a number sign, and for kestrike or blotter joined to\n\
         one; for a link to an issue or a pull request; and for a member named issue or\n\
         pull_request whose value starts with a number. One lowercase letter behind a number\n\
         of three digits or more belongs to the number. A reference split over two adjacent\n\
         lines fails at its second line; a number of one or two digits that opens a list item\n\
         there passes.\n\n\
         A number behind a number sign passes in these places: as an AArch64 immediate in a\n\
         memory operand, behind a shift or an extend, behind a trap mnemonic or msr where an\n\
         instruction may start, and in the operand list of a mnemonic the rule names; as the\n\
         number of a protocol Report, also wrapped, and behind DMB, DSB, ISB, PASS and FAIL,\n\
         each of one or two digits; behind PKCS and element; in front of SMP; in a frame of a\n\
         Rust backtrace, in a sanitizer's or a debugger's frame of one or two digits, and in a\n\
         line of the fuzzer's log; in a numeric character reference; in a version or an\n\
         address; as the length of a positional parameter; in a Markdown link to a heading\n\
         whose slug starts with the number and a hyphen; as a colour value of a paint\n\
         attribute, or of a paint property of a style attribute, in an SVG file; and in the\n\
         recorded disassembly of the tag-compare scan.\n\n\
         The tool checks no file for references under these paths: the chaos contract's\n\
         readiness claim, ledger, receipts, run evidence and judges' cases under chaos/, each\n\
         path the tree's chaos/project.yaml lists under frozen_paths, and the chaos tools'\n\
         recorded cases under crates/kestrike-tools/tests/. It reads chaos/project.yaml of the tree it\n\
         scans for that list, and a tree with no such file freezes no path. In the campaign\n\
         supervisor's known-findings rows the member issue passes. A file with a NUL byte in\n\
         its first 8000 bytes is unchecked.\n\n\
         The tool reads the repository whose top level is the checkout's top. From a working\n\
         directory at or below that top, it exits 2 where the top stands below the top level\n\
         of the repository Git finds, as in a copy of the tree that holds no .git entry inside\n\
         another checkout.\n\n\
         Exit 0 with no output for a tree that passes. Exit 1 with one line on standard output\n\
         for each failing line, as path, line number and the fragments found, and one line on\n\
         standard error. Exit 2 with one line on standard error where the tree has no\n\
         verdict, as where Git fails, where a reply of Git has another form than the tool\n\
         reads, where chaos/project.yaml is no text and where COMMIT names no single commit,\n\
         and with the usage line and the refusal where the command line is refused.\n\n\
         optional arguments:\n  \
         -h, --help       show this help message and exit\n  \
         --staged         read each file of the index that differs from HEAD, whole; with no\n                   \
         commit yet, every file of the index\n  \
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

/// `shown` writes a path for a finding's line: each printable character as it is, a backslash
/// doubled, and each other character and each byte outside UTF-8 as an escape, so two paths print
/// alike only where their bytes are alike.
fn shown(path: &[u8]) -> String {
    let mut out = String::with_capacity(path.len());
    for code in Text::from_os(OsStr::from_bytes(path)).code_points() {
        push_repr(code, &mut out);
    }
    out
}

/// `judged` returns one line for each failing line of the tree `mode` names, in the listing's
/// order. It holds the bytes of one file at a time.
fn judged(start: Start<'_>, mode: &Mode) -> Result<Vec<String>, String> {
    let listed = entries(start, mode)?;
    let frozen = frozen(start, &listed)?;
    let read: Vec<&tree::Entry> = listed
        .iter()
        .filter(|entry| entry.judged && !exempt(&entry.path, &frozen))
        .collect();
    let ids: Vec<&str> = read.iter().map(|entry| entry.id.as_str()).collect();
    let mut lines = Vec::new();
    texts(start, &ids, &mut |at, bytes| {
        let path = &read[at].path;
        for (line, fragments) in found(path, bytes) {
            let fragments = escaped(&fragments.join(", "));
            lines.push(format!("{}:{line}: {fragments}\n", shown(path)));
        }
    })?;
    Ok(lines)
}

/// `run` reads the tree its arguments name in this process's environment and working directory.
/// It returns 0 with no output where the tree passes, 1 with one line on standard output for each
/// failing line and [`FOUND`] on standard error, and 2 with one line on standard error where the
/// tree has no verdict, or with the usage line and the refusal there where the command line is
/// refused. The help goes to standard output with exit 0. It returns 120 where a write to a
/// stream fails.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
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
    if let Err(error) = launched(top, &environ) {
        return refused(&error.to_string());
    }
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

#[cfg(test)]
mod tests {
    use super::shown;

    /// An ordinary path prints as it is, and two paths print alike only where their bytes are
    /// alike: a line feed and a backslash with `n`, and two bytes outside UTF-8.
    #[test]
    fn a_path_prints_so_that_two_paths_differ_where_their_bytes_do() {
        assert_eq!(shown("docs/a b/é.md".as_bytes()), "docs/a b/é.md");
        assert_eq!(shown(b"notes\nchaos"), "notes\\nchaos");
        assert_eq!(shown(b"notes\\nchaos"), "notes\\\\nchaos");
        let (one, other) = (shown(b"a\xffb"), shown(b"a\xfeb"));
        assert_ne!(one, other);
        assert_ne!(one, shown("a\u{fffd}b".as_bytes()));
        assert!(one.is_ascii() && !one.contains('\n'), "{one}");
    }
}
