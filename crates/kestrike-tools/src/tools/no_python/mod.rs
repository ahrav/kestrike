//! The tool `no-python` fails a tree that holds Python.
//!
//! [`judged`] is the one rule: it fails a tree for each tracked path whose name ends in one of
//! [`ENDINGS`], for each regular file whose first line names a Python interpreter, and for each
//! line that starts one in a file [`scanned`] takes, outside the rows of the port list the tree
//! holds at [`LEFT_PATH`], which [`LEFT`] is in the tree this crate was built from. Each entry
//! calls it on its own tree: `--staged` on the index, which the pre-commit hook starts,
//! `--pushed` on the tip of each ref line of standard input, which the pre-push hook starts,
//! `--commit` on one commit, which the hosted job starts on its checkout's head, and the build
//! script of the package `no-python` on the index of the checkout that Cargo builds. With
//! `--since BASE`, [`ranged`] judges the head if `BASE` reaches it. Otherwise, it judges each
//! commit on the head's first-parent chain that `BASE` cannot reach.

pub const NAME: &str = "no-python";

mod left;
mod range;
mod rule;
mod tree;

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

pub use left::LEFT;
pub use range::{chain, gained, ranged};
pub use rule::{ENDINGS, Finding, faults, findings, listed, scanned, starts};
pub use tree::{Held, LEFT_PATH, Start, Tree, is_object_id, judged, output, read, rows, verdict};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::{caller_environ, git_spawned};
use crate::hook::{Plan, argument};
use crate::stream::{catch_file_size_signal, emit};
use crate::text::{Text, escaped};

const USAGE: &str = "usage: no-python [-h] (--staged | --pushed | --commit COMMIT [--since BASE])";

const OPTIONS: [Opt; 5] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--staged"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--pushed"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--commit"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--since"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

fn help() -> String {
    format!(
        "{USAGE}\n\n\
         Fail a tree that holds Python. A tree fails for each path whose name ends in .py, .pyi,\n\
         .pyw or .ipynb in any case, for each regular file whose first line opens with #! and a\n\
         word and holds the letters python in any case, and for each line that starts a Python\n\
         interpreter in a file whose name ends in .sh, a file whose first line opens with #! and\n\
         a word, a .yml or .yaml file under .github/, a Makefile, and a file under scripts/ other\n\
         than a .json or .jsonl file. Such a line is no comment line and holds python as a\n\
         whole word, alone or followed by digits and dots, which one t may follow behind a\n\
         digit. The port list, the file\n\
         {LEFT_PATH} of the tree, holds the lines that\n\
         start a Python interpreter today: a tree passes with exactly the lines of its own\n\
         list, and fails for each other such line and for each line of the list it lacks. A\n\
         tree with no such file has no verdict.\n\n\
         With --since, the tool reads the tree of each commit on COMMIT's first-parent chain\n\
         that BASE does not reach, and COMMIT's own tree where BASE reaches it. Such a commit\n\
         also fails for each row of its port list that the list of its first parent lacks,\n\
         where that parent holds a list, and for each shell file it adds against its first\n\
         parent: a path that ends in .sh, or a file whose first line opens with #! and a word\n\
         and holds a piece that ends in sh, cut at white space, /, = and quote marks. A\n\
         commit with no parent is read by its tree alone.\n\n\
         Exit 0 with one line on standard output for each tree read. Exit 1 with one line on\n\
         standard error for each fault. Exit 2 with one line on standard error where Git fails,\n\
         where a reply of Git has another form than the tool reads, where COMMIT or BASE names\n\
         no single commit and where a ref line has another form than Git writes.\n\n\
         optional arguments:\n  \
         -h, --help       show this help message and exit\n  \
         --staged         read the index\n  \
         --pushed         read the tip of each ref line Git gives a pre-push hook on standard\n                   \
         input, a deleted ref's line aside\n  \
         --commit COMMIT  read the tree of one commit\n  \
         --since BASE     with --commit, read each commit of its first-parent chain above BASE\n"
    )
}

/// `tips` returns the local object id of each ref line of `input`, the lines Git writes to a
/// pre-push hook, as [`Plan::object_ids`] reads a line for the tool `pre-push-checks`, so the
/// hook's two readers take and refuse the same lines. It leaves out a blank line, a line whose
/// local id is all zeros, which deletes the remote ref, and a second line of one id.
///
/// # Errors
///
/// `tips` returns the sentence of [`Plan::object_ids`] for a line of other than four fields and
/// for a local or remote field that is no full object id.
pub fn tips(input: &[u8]) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for line in Text::from_os(OsStr::from_bytes(input)).splitlines() {
        let ids = Plan::object_ids(&argument(&line)).map_err(|failure| failure.to_string())?;
        let Some(local) = ids.as_ref().and_then(|(local, _)| local.to_str()) else {
            continue;
        };
        if local.bytes().any(|byte| byte != b'0') && seen.insert(local.to_owned()) {
            found.push(local.to_owned());
        }
    }
    Ok(found)
}

/// The trees one command line names.
enum Mode {
    Staged,
    Pushed,
    Commit(OsString, Option<OsString>),
}

/// `commit` resolves `rev` to a single commit's full object ID and uses `option` to label
/// invalid revisions.
fn commit(start: Start<'_>, option: &str, rev: &OsStr) -> Result<String, String> {
    let rev = rev
        .to_str()
        .ok_or_else(|| format!("{option} names no commit in UTF-8"))?;
    let peeled = format!("{rev}^{{commit}}");
    let reply = output(
        start,
        &["rev-parse", "--verify", "--end-of-options", &peeled],
    )?;
    match reply.strip_suffix(b"\n").map(std::str::from_utf8) {
        Some(Ok(id)) if is_object_id(id.as_bytes()) => Ok(id.to_owned()),
        _ => Err(format!("{option} {rev:?} names no single commit")),
    }
}

/// `verdicts` judges each tree of `mode` and returns its label, `the index` or the commit's
/// full object ID, alongside that tree's faults.
fn verdicts(start: Start<'_>, mode: &Mode) -> Result<Vec<(String, Vec<String>)>, String> {
    let tree = |id: String| -> Result<(String, Vec<String>), String> {
        let faults = judged(start, Tree::Commit(&id))?;
        Ok((id, faults))
    };
    match mode {
        Mode::Staged => Ok(vec![("the index".to_owned(), judged(start, Tree::Staged)?)]),
        Mode::Pushed => {
            let mut input = Vec::new();
            io::stdin()
                .lock()
                .read_to_end(&mut input)
                .map_err(|error| format!("standard input: {error}"))?;
            tips(&input)?.into_iter().map(tree).collect()
        }
        Mode::Commit(rev, None) => Ok(vec![tree(commit(start, "--commit", rev)?)?]),
        Mode::Commit(rev, Some(base)) => {
            let head = commit(start, "--commit", rev)?;
            let base = commit(start, "--since", base)?;
            ranged(start, &head, &base)
        }
    }
}

/// `run` reads the trees its arguments name in this process's environment and working
/// directory. Its Git children run with `GIT_NO_LAZY_FETCH=1`, so an object a partial clone
/// lacks is a failed read and no fetch. It returns 0 where every tree passes, with one line on
/// standard output for each, 1 with one line on standard error for each fault, and 2 where a
/// tree has no verdict, with one line on standard error, or the command line is refused, with
/// the usage line and the refusal there. The help goes to standard output with exit 0. It
/// returns 120 where a write to a stream fails.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let fail = |text: &str, code: u8| emit(stderr.as_fd(), text).map_or(120, |()| code);
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = help();
    let reader = Reader::new(NAME, USAGE, &help, Prefixes::Refuse, &OPTIONS);
    let parsed = match reader.parse(args) {
        Parsed::Run(values) => {
            let since = values.get("--since");
            let chosen = [
                values.flag("--staged").then_some(Mode::Staged),
                values.flag("--pushed").then_some(Mode::Pushed),
                values
                    .get("--commit")
                    .map(|rev| Mode::Commit(rev.to_owned(), since.map(OsStr::to_owned))),
            ];
            let mut chosen = chosen.into_iter().flatten();
            match (chosen.next(), chosen.next()) {
                (Some(Mode::Staged | Mode::Pushed), None) if since.is_some() => {
                    reader.refuse("--since goes with --commit".into())
                }
                (Some(mode), None) => Parsed::Run(mode),
                _ => reader
                    .refuse("exactly one of --staged, --pushed and --commit is required".into()),
            }
        }
        Parsed::Help(text) => Parsed::Help(text),
        Parsed::Refused { code, text } => Parsed::Refused { code, text },
    };
    let mode = match parsed {
        Parsed::Run(mode) => mode,
        Parsed::Help(text) => {
            return match emit(stdout.as_fd(), &text) {
                Ok(()) => 0,
                Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
            };
        }
        Parsed::Refused { code, text } => return fail(&text, code),
    };
    let environ = caller_environ();
    let start = |args: &[&str], piped: bool| {
        git_spawned(&environ, |git| {
            let input = if piped { Stdio::piped() } else { Stdio::null() };
            git.args(args)
                .env("GIT_NO_LAZY_FETCH", "1")
                .stdin(input)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
    };
    let refused = |sentence: &str| fail(&format!("{NAME}: {}\n", escaped(sentence)), 2);
    let judged = match verdicts(&start, &mode) {
        Ok(judged) => judged,
        Err(sentence) => return refused(&sentence),
    };
    let (mut passed, mut failed) = (String::new(), String::new());
    for (words, faults) in &judged {
        if faults.is_empty() {
            passed.push_str(&format!("{NAME}: {words}: the tree holds no Python\n"));
        }
        for fault in faults {
            failed.push_str(&format!("{NAME}: {words}: {fault}\n"));
        }
    }
    if !failed.is_empty() {
        return fail(&failed, 1);
    }
    match emit(stdout.as_fd(), &passed) {
        Ok(()) => 0,
        Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
    }
}
