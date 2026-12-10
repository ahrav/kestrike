//! The tool `no-python` fails a tree that holds Python.
//!
//! [`judged`] is the one rule: it fails a tree for each tracked path whose name ends in one of
//! [`ENDINGS`], for each regular file whose first line names a Python interpreter, and for each
//! line that starts one in a file [`scanned`] takes, outside the rows of the port list the tree
//! holds at [`LEFT_PATH`], which [`LEFT`] is in the tree this crate was built from. Each entry
//! calls it on its own tree: `--staged` on the index, which the pre-commit hook starts,
//! `--pushed` on the tip of each ref line of standard input, which the pre-push hook starts,
//! `--commit` on one commit, which the hosted job starts on its checkout's head, and the build
//! script of the package `no-python` on the index of the checkout that Cargo builds.

pub const NAME: &str = "no-python";

mod left;
mod rule;
mod tree;

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::path::Path;
use std::process::Stdio;

pub use left::LEFT;
pub use rule::{ENDINGS, Finding, faults, findings, listed, scanned, starts};
pub use tree::{Held, LEFT_PATH, Start, Tree, is_object_id, judged, output, read};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::{caller_environ, git_spawned};
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;

const USAGE: &str = "usage: no-python [-h] (--staged | --pushed | --commit COMMIT)";

const OPTIONS: [Opt; 4] = [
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
];

fn help() -> String {
    format!(
        "{USAGE}\n\n\
         Fail a tree that holds Python. A tree fails for each path whose name ends in .py, .pyi,\n\
         .pyw or .ipynb in any case, for each regular file whose first line opens with #! and a\n\
         word and holds the letters python in any case, and for each line that starts a Python\n\
         interpreter in a file whose name ends in .sh, a file whose first line opens with #! and\n\
         a word, a .yml or .yaml file under .github/, a Makefile, and a file under scripts/ other\n\
         than a .json or .jsonl file. Such a line is no comment line and holds python, alone or\n\
         followed by digits and dots, as a whole word. The port list, the file\n\
         {LEFT_PATH} of the tree, holds the lines that\n\
         start a Python interpreter today: a tree passes with exactly the lines of its own\n\
         list, and fails for each other such line and for each line of the list it lacks. A\n\
         tree with no such file is read by the list this tool was built with.\n\n\
         Exit 0 with one line on standard output for each tree read. Exit 1 with one line on\n\
         standard error for each fault. Exit 2 with one line on standard error where Git fails,\n\
         where a reply of Git has another form than the tool reads, where COMMIT names no\n\
         single commit and where a ref line has another form than Git writes.\n\n\
         optional arguments:\n  \
         -h, --help       show this help message and exit\n  \
         --staged         read the index\n  \
         --pushed         read the tip of each ref line Git gives a pre-push hook on standard\n                   \
         input, a deleted ref's line aside\n  \
         --commit COMMIT  read the tree of one commit\n"
    )
}

/// `tips` returns the local object id of each ref line of `input`, the lines Git writes to a
/// pre-push hook: `<local ref> <local id> <remote ref> <remote id>`. It leaves out a line whose
/// local id is all zeros, which deletes the remote ref, and a second line of one id.
///
/// # Errors
///
/// `tips` returns the sentence for a line of other than four fields, for an empty ref name and
/// for a local or remote id that is no full object id.
pub fn tips(input: &[u8]) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    if input.is_empty() {
        return Ok(found);
    }
    let lines = input.strip_suffix(b"\n").unwrap_or(input);
    for line in lines.split(|&byte| byte == b'\n') {
        let refused = || {
            format!(
                "the ref line {:?} is not a local ref, a full object id, a remote ref and a \
                 full object id",
                String::from_utf8_lossy(line)
            )
        };
        let fields: Vec<&[u8]> = line.split(|&byte| byte == b' ').collect();
        let [[_, ..], local, [_, ..], remote] = fields.as_slice() else {
            return Err(refused());
        };
        let (Ok(local), true, true) = (
            std::str::from_utf8(local),
            is_object_id(local),
            is_object_id(remote),
        ) else {
            return Err(refused());
        };
        if local.bytes().any(|byte| byte != b'0') && !found.iter().any(|tip| tip == local) {
            found.push(local.to_owned());
        }
    }
    Ok(found)
}

/// The trees one command line names.
enum Mode {
    Staged,
    Pushed,
    Commit(OsString),
}

/// `named` returns the trees of `mode`: `None` for the index, and the full id of each commit.
fn named(start: Start<'_>, mode: &Mode) -> Result<Vec<Option<String>>, String> {
    let rev = match mode {
        Mode::Staged => return Ok(vec![None]),
        Mode::Pushed => {
            let mut input = Vec::new();
            io::stdin()
                .lock()
                .read_to_end(&mut input)
                .map_err(|error| format!("standard input: {error}"))?;
            return Ok(tips(&input)?.into_iter().map(Some).collect());
        }
        Mode::Commit(rev) => rev.to_str().ok_or("--commit names no commit in UTF-8")?,
    };
    let peeled = format!("{rev}^{{commit}}");
    let reply = output(
        start,
        &["rev-parse", "--verify", "--end-of-options", &peeled],
    )?;
    match reply.strip_suffix(b"\n").map(std::str::from_utf8) {
        Some(Ok(id)) if is_object_id(id.as_bytes()) => Ok(vec![Some(id.to_owned())]),
        _ => Err(format!("--commit {rev:?} names no single commit")),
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
            let chosen = [
                values.flag("--staged").then_some(Mode::Staged),
                values.flag("--pushed").then_some(Mode::Pushed),
                values
                    .get("--commit")
                    .map(|rev| Mode::Commit(rev.to_owned())),
            ];
            let mut chosen = chosen.into_iter().flatten();
            match (chosen.next(), chosen.next()) {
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
    let trees = match named(&start, &mode) {
        Ok(trees) => trees,
        Err(sentence) => return refused(&sentence),
    };
    let (mut passed, mut failed) = (String::new(), String::new());
    for id in &trees {
        let words = id.as_deref().unwrap_or("the index");
        match judged(&start, id.as_deref().map_or(Tree::Staged, Tree::Commit)) {
            Ok(faults) if faults.is_empty() => {
                passed.push_str(&format!("{NAME}: {words}: the tree holds no Python\n"));
            }
            Ok(faults) => {
                for fault in faults {
                    failed.push_str(&format!("{NAME}: {words}: {fault}\n"));
                }
            }
            Err(sentence) => return refused(&sentence),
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
