//! The tool `no-python` fails a tree that holds Python.
//!
//! [`judged`] is the one rule: it fails a tree for each tracked path whose name ends in one of
//! [`ENDINGS`], for each regular file whose first line names a Python interpreter, for each
//! line of a Rust source that [`launches`] takes, and for each
//! line that starts one in a file [`scanned`] takes or that [`invokes`] takes in a Rust source,
//! outside the rows of the port list the tree
//! holds at [`LEFT_PATH`], which [`LEFT`] is in the tree this crate was built from. Each entry
//! calls it on its own tree: `--staged` on the index, which the pre-commit hook starts,
//! `--pushed` on the tip of each ref line of standard input, which the pre-push hook starts,
//! `--commit` on one commit, and the build
//! script of the package `no-python` on the index of the checkout that Cargo builds. With
//! `--since BASE`, [`ranged`] judges the head if `BASE` reaches it. Otherwise, it judges each
//! commit on the head's first-parent chain that `BASE` cannot reach. [`judged`] serves the
//! hooks, the build script and a bare `--commit`. [`ranged`] reads each commit's tree by the
//! same rule and compares its port list and its shell files with its first parent's.
//!
//! Where a doc or a comment of this tool says that a tree holds a file or a line at a path, the
//! listing of that tree gives an entry there, and no path is looked up in the tree.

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
use std::process::{Child, Stdio};
use std::time::Duration;

pub use left::LEFT;
pub use range::{beyond, chain, gained, ranged};
pub use rule::{
    ENDINGS, Finding, Spent, bounded, faults, faults_within, findings, invokes, launches, listed,
    matched, quoted, scanned, source, spread, starts, valued, word_end,
};
use rule::{LISTED, SCRATCH, taken};
pub use tree::{
    Entry, FOUND, Held, LEFT_PATH, LISTING, SETS, STORED, Start, Tree, WHOLE, entered, entered_of,
    is_object_id, judged, output, output_of, output_within, read, read_within, rows, verdict,
};
pub use tree::{PARENT_LISTING, started_of};
use tree::{STALL, full};

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::environ::Environ;
use crate::git::{caller_environ, git_spawned};
use crate::hook::Failure;
#[cfg(target_os = "linux")]
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::{Text, escaped};
use crate::tools::record_places::top::{LEVEL, Launch};

const USAGE: &str = "usage: no-python [-h] (--staged | --pushed | --commit COMMIT [--since BASE])";

/// [`PREVIEW`] caps the bytes of a malformed ref line that the refusal shows.
const PREVIEW: usize = 1024;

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
         word that does not open with [, and holds the letters python in any case, and for each\n\
         line that starts a Python interpreter in a file whose name ends in .sh, a file whose\n\
         first line opens with #! and such a word, a .yml or .yaml file under .github/, a\n\
         Makefile, and a file under scripts/ other than a .json or .jsonl file, where the file's\n\
         name does not end in .rs. A file whose\n\
         name ends in .rs and whose first line is a shell's, as a shell file's below, is a\n\
         shell text: it is read line by line as well, and as every file whose name ends in .rs\n\
         is read, by the two paragraphs below, where a line counts once, as a line of the first\n\
         of the two where that one takes it, and a comment line of the shell that holds a form\n\
         of theirs is a line of theirs. A line that starts a Python interpreter in the\n\
         reading by lines is no comment line and holds python as a\n\
         whole word, alone or followed by digits and dots, which one t may follow behind a\n\
         digit. In a .yml or .yaml file under .github/ the two bytes \\n end a word as a line\n\
         feed does, in every line and whatever holds them, and the bytes behind them are searched\n\
         for that word beside the whole line, also where the line or those bytes open with #. The\n\
         port list, the file\n\
         {LEFT_PATH} of the tree, holds the lines that\n\
         start a Python interpreter today: a tree passes with exactly the lines of its own\n\
         list, and fails for each other such line and for each line of the list it lacks. A\n\
         tree with no such file has no verdict.\n\n\
         A tree fails as well for each line of a file whose name ends in .rs that names a Python\n\
         interpreter as a program to start, whatever the port list holds: a Command::new whose\n\
         one argument is a string literal that spells python, alone or with a version, by\n\
         itself or as the last part of a path, or a constant or static of the file whose value\n\
         is such a literal; a constant or static whose value is a literal that spells an\n\
         absolute path to such a name; and a literal that spells a script's text, opening with\n\
         #! and a word that does not open with [, in which the word behind an exec on a later\n\
         line is such an absolute path. A comment of the Rust source\n\
         passes, and so can a start the file spells in no such form or whose name it spells in\n\
         pieces, with an escape or behind a backslash at a line's end.\n\n\
         A line of a file whose name ends in .rs, outside the rule's own directories\n\
         crates/kestrike-tools/src/tools/no_python/ and crates/kestrike-tools/tests/no_python/,\n\
         starts a Python interpreter as well, and passes on a row of the port list as every\n\
         starting line does, where it holds one of two forms in a string literal's text and\n\
         names no interpreter as a program to start: the opening of a literal whose first line\n\
         opens with #!, directly behind the quote, and a word that does not open with [, and\n\
         holds the letters python in any case; or exec or env,\n\
         spaces or tabs, and python, alone or with a version, as the executable's one shell\n\
         word, by itself or as the last part of a path. A form whose name the file spells in\n\
         pieces or with an escape can pass. The text is read one line at a time,\n\
         with the escapes \\n, \\r, \\t, \\0, \\\\, \\' and \\\" as the bytes they spell, and the\n\
         second form stands on the line of the file that holds it. A line of the text ends at\n\
         the escape \\n as at a line feed: of \"#!/bin/sh\\n\\, exec python3 \\\"$@\\\"\\n\\ and\n\
         echo done\\n\" on three lines of a file the second alone holds the form. A line of\n\
         the text that a backslash at a line's end carries on is one line of the text, and\n\
         its form stands on each line of the file that holds a byte of that line which the\n\
         literal spells, so each such line needs its own row of the port list. The second\n\
         form is read in the file's code as well, outside its comments: a word that ends in\n\
         exec or env, spaces or tabs behind it, and the executable's word. A line that holds\n\
         a quote mark followed by # can wait in no row of the port list, and its cure is its\n\
         removal.\n\n\
         With --since, the tool reads the tree of each commit on COMMIT's first-parent chain\n\
         that BASE does not reach, and COMMIT's own tree alone, compared with no parent, where\n\
         BASE reaches it. A commit of the range also fails for each row of its port list beyond\n\
         those its first parent allows, where that parent holds a list: of one path and line the\n\
         commit's list may hold as many rows as the parent's list holds, or as many as the file\n\
         that the listing of the parent's tree gives at that path holds lines that the reading\n\
         by lines or one of the two forms takes, where that is more, so a row enters only for a\n\
         line that file already holds. To tell, the tool reads those files for the rows that the\n\
         parent's list lacks. Such a commit fails\n\
         as well for each shell file it adds against its first parent: a path that ends in .sh,\n\
         or a file whose first line opens with #! and a word that does not open with [, and\n\
         holds a piece that ends in sh, cut at ASCII white space, /, = and quote marks. A piece\n\
         that ends in sh ahead of digits, dots and hyphens, or holds sh directly ahead of a\n\
         digit, as ksh93 does, makes a shell file as well, and a commit that turns such a file of\n\
         its parent into one by the first test adds a shell file. A commit\n\
         whose stored header names no parent\n\
         is read by its tree alone. A range that a shallow history cuts has no verdict: where the\n\
         repository leaves out a parent of a commit of the range, and where it cuts BASE's\n\
         history at a commit from which the range's oldest commit does not descend. Fetch the\n\
         history below the commit or below BASE and run again.\n\n\
         The tool reads the repository Git finds from the working directory. It takes each path\n\
         of a tree from Git's listing of the tree and looks none up in it. From a working\n\
         directory at or below the checkout's top, Git's search ends at that top, and the tool\n\
         exits 2 where Git then finds no repository, as in a copy of the tree that holds no\n\
         .git entry inside another checkout.\n\n\
         Exit 0 with one line on standard output for each tree judged. Exit 1 with one line on\n\
         standard error for each fault. Exit 2 with one line on standard error where Git fails\n\
         or gives no sign for {} seconds, where a reply of Git has another form than the tool\n\
         reads, where the rule would hold more than {WHOLE} bytes of one file, where the\n\
         pieces of one Rust source and the lists read from them take more than {SCRATCH}\n\
         bytes, where the findings of one tree take more than {FOUND} bytes, where the rows\n\
         read from port lists for one tree and the lists made of them take more than\n\
         {LISTED} bytes, where the fault lines of every tree the run reads take more than\n\
         {FOUND} bytes together, which can end a range whose files, sources and trees each\n\
         fit their own bound, where the repository's history is cut at a commit of the\n\
         range, or on BASE's side where a commit of the range may stand below the cut,\n\
         where the range's list of commits changed while the tool read it, where a commit that\n\
         Git lists with no parent, in the range or at an end of BASE's history in a shallow\n\
         repository, is stored with no whole header, where COMMIT or BASE names no single\n\
         commit, where a ref line has another form than Git writes and where the listing of a\n\
         pushed id holds ids of another length. Exit 120 where a write to standard output or\n\
         standard error fails.\n\n\
         optional arguments:\n  \
         -h, --help       show this help message and exit\n  \
         --staged         read the index\n  \
         --pushed         read the tree of each local id in the ref lines Git gives a pre-push\n                   \
         hook on standard input, each id once, a deleted ref's line aside\n  \
         --commit COMMIT  read the tree of one commit\n  \
         --since BASE     with --commit, read each commit of its first-parent chain above BASE\n",
        STALL.as_secs()
    )
}

pub(crate) fn started(environ: &Environ, args: &[&str], piped: bool) -> io::Result<Child> {
    git_spawned(environ, |git| {
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        git.args(STORED)
            .args(args)
            .envs(SETS)
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
}

pub(crate) fn unlaunched(launch: &Launch) -> Option<String> {
    unlaunched_within(launch, STALL)
}

pub(crate) fn unlaunched_within(launch: &Launch, limit: Duration) -> Option<String> {
    launch.refused(|given| {
        let start = |args: &[&str], piped: bool| started(given, args, piped);
        output_within(&start, &LEVEL, limit).ok()
    })
}

/// `tips` returns the local object id of each ref line of `input`, the lines Git writes to a
/// pre-push hook: the push source, the local id, the remote ref name and the remote id. Git
/// separates fields with one ASCII space and terminates each line with LF. `tips` returns each id in lowercase and skips an empty
/// line, a line whose local id is all zeros, which deletes the remote ref, and a second line
/// with the same local id.
pub fn tips(input: &[u8]) -> Result<Vec<String>, String> {
    let mut found: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for line in input.split(|&byte| byte == b'\n') {
        if line.is_empty() {
            continue;
        }
        let id = |field: &[u8]| {
            let digits = matches!(field.len(), 40 | 64).then(|| field.to_ascii_lowercase())?;
            is_object_id(&digits)
                .then(|| String::from_utf8(digits).ok())
                .flatten()
        };
        let named = |name: &[u8]| !name.is_empty() && !name.iter().any(u8::is_ascii_control);
        let mut fields = line.rsplitn(4, |&byte| byte == b' ');
        let fields = [fields.next(), fields.next(), fields.next(), fields.next()];
        let ids = match fields {
            [Some(remote), Some(name), Some(local), Some([_, ..])] if named(name) => {
                id(local).zip(id(remote))
            }
            _ => None,
        };
        let Some((local, _)) = ids.filter(|(local, remote)| local.len() == remote.len()) else {
            let cut = line.len().min(PREVIEW);
            let shown = Failure::Malformed(Text::from_os(OsStr::from_bytes(&line[..cut])));
            return Err(match line.len() - cut {
                0 => shown.to_string(),
                more => format!("{shown} and {more} more bytes"),
            });
        };
        if local.bytes().any(|byte| byte != b'0') && seen.insert(local.clone()) {
            found.push(local);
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

/// `verdicts` judges each tree of `mode` and returns its label, `the index` or the full object
/// ID that the tree was judged by, alongside that tree's faults. The ID is a commit's under
/// `--commit` and, under `--pushed`, one that [`tips`] returned, whatever object it names. The
/// fault lines of every tree are charged to `room`.
fn verdicts(
    start: Start<'_>,
    mode: &Mode,
    room: &mut u64,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut tree = |id: String| -> Result<(String, Vec<String>), String> {
        let faults = judged(start, Tree::Commit(&id), room)?;
        Ok((id, faults))
    };
    match mode {
        Mode::Staged => {
            let faults = judged(start, Tree::Staged, room)?;
            Ok(vec![("the index".to_owned(), faults)])
        }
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
            ranged(start, &head, &base, LISTED, room)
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
pub fn run(top: &Path, args: &[OsString]) -> u8 {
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
    let refused = |sentence: &str| fail(&format!("{NAME}: {}\n", escaped(sentence)), 2);
    #[cfg(target_os = "linux")]
    if let Err(sentence) = refuse_ignored_sigchld() {
        return refused(&sentence);
    }
    let launch = match Launch::new(top, caller_environ()) {
        Ok(launch) => launch,
        Err(sentence) => return refused(&sentence),
    };
    if let Some(sentence) = unlaunched(&launch) {
        return refused(&sentence);
    }
    let start = |args: &[&str], piped: bool| started(launch.environ(), args, piped);
    // One room holds the fault lines of every tree of the run, each with the words that name
    // its tree in the text below.
    let mut room = FOUND;
    let judged = match verdicts(&start, &mode, &mut room) {
        Ok(judged) => judged,
        Err(sentence) => return refused(&sentence),
    };
    let (mut passed, mut failed) = (String::new(), String::new());
    for (words, faults) in judged {
        if faults.is_empty() {
            passed.push_str(&format!("{NAME}: {words}: the tree holds no Python\n"));
        }
        for fault in faults {
            if let Err(spent) = taken(NAME.len() + words.len() + 5, &mut room) {
                return refused(&full(spent));
            }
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
