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
//! commit on the head's first-parent chain that `BASE` cannot reach. [`judged`] serves the
//! hooks, the build script and a bare `--commit`. [`ranged`] reads each commit's tree by the
//! same rule and compares its port list and its shell files with its first parent's.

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
pub use tree::{
    Held, LEFT_PATH, SETS, STALL, Start, Tree, WHOLE, is_object_id, judged, output, output_within,
    read, read_within, rows, verdict,
};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::{caller_environ, git_spawned};
use crate::hook::Failure;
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
         standard error for each fault. Exit 2 with one line on standard error where Git fails\n\
         or gives no sign for 120 seconds, where a reply of Git has another form than the tool\n\
         reads, where the rule would hold more than 134217728 bytes of one file, where COMMIT\n\
         or BASE names no single commit, where a ref line has another form than Git writes and\n\
         where a pushed id has another length than the repository's object ids.\n\n\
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
/// pre-push hook: a local ref name, the local id, a remote ref name and the remote id. Git
/// separates fields with one ASCII space and ends each line with LF, so a ref name that holds
/// other white space is one field. `tips` returns each id in lowercase and skips an empty
/// line, a line whose local id is all zeros, which deletes the remote ref, and a second line
/// with the same local id.
///
/// # Errors
///
/// `tips` reports the offending line when validation fails: a line of other than four fields,
/// an empty ref name, an id that is no full object id, or two ids of different lengths.
pub fn tips(input: &[u8]) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for line in input.split(|&byte| byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let id = |field: &[u8]| {
            let id = field.to_ascii_lowercase();
            is_object_id(&id)
                .then(|| String::from_utf8(id).ok())
                .flatten()
        };
        let fields: Vec<&[u8]> = line.split(|&byte| byte == b' ').collect();
        let ids = match fields.as_slice() {
            [[_, ..], local, [_, ..], remote] => id(local).zip(id(remote)),
            _ => None,
        };
        let Some((local, _)) = ids.filter(|(local, remote)| local.len() == remote.len()) else {
            let line = Text::from_os(OsStr::from_bytes(line));
            return Err(Failure::Malformed(line).to_string());
        };
        if local.bytes().any(|byte| byte != b'0') && seen.insert(local.clone()) {
            found.push(local);
        }
    }
    Ok(found)
}

/// `digits` returns the length of this repository's object ids, 40 for SHA-1 and 64 for
/// SHA-256. The push check requires ids of that length because Git can interpret a hexadecimal
/// string of another length as a ref name or an abbreviated object id.
fn digits(start: Start<'_>) -> Result<usize, String> {
    let args = ["rev-parse", "--show-object-format"];
    match output(start, &args)?.as_slice() {
        b"sha1\n" => Ok(40),
        b"sha256\n" => Ok(64),
        _ => Err("git rev-parse --show-object-format: the reply names no known format".to_owned()),
    }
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
            let tips = tips(&input)?;
            if !tips.is_empty() {
                let digits = digits(start)?;
                if let Some(tip) = tips.iter().find(|tip| tip.len() != digits) {
                    return Err(format!(
                        "the pushed id {tip} has {} digits and an object id of this repository \
                         has {digits}",
                        tip.len()
                    ));
                }
            }
            tips.into_iter().map(tree).collect()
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
/// directory. With [`SETS`], Git treats a missing object in a partial clone as a read
/// failure. The tool returns 0 when every tree passes, with one line on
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
                .envs(SETS)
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
