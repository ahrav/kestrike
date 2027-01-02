//! The tool `abi-generation` compares two commits for the rule on the C interface's version
//! number: where a pin differs between the head and its merge base with the base, the head's
//! `KESTRIKE_ABI_VERSION` is greater than the merge base's, and a pin that does not read at each
//! of the two commits is no pass.
//!
//! The pins stand in three files. The committed layout rows are compared byte for byte. The header
//! is compared in the normal form of [`header::read`], in which the number's own line stands at
//! its place without its digits. Of the `abi` target's file the four items of [`table::ITEMS`] are
//! compared, each as the tokens of [`table::read`]: the table of values, the rows no Rust item
//! reads, the calls' types and the list of exported names.
//!
//! The tool reads each file from Git's object store, as the regular file a commit's tree lists at
//! the path and by that file's blob, so its verdict is on the two commits and on no file of the
//! work tree. Every Git it starts runs under the settings of `no-python`'s reads, which give each
//! object and each commit's parents as the repository stores them.

pub const NAME: &str = "abi-generation";

mod header;
mod table;

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::Path;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::git::caller_environ;
#[cfg(target_os = "linux")]
use crate::process::refuse_ignored_sigchld;
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;
use crate::tools::chaos_validate_contract::closed_at_start;
use crate::tools::no_python::{Start, Tree, entered, is_object_id, output, started, unlaunched};
use crate::tools::record_places::top::Launch;
use crate::tools::tracker_references::{commit, texts};

use header::{GENERATION, Header};
use table::{ITEMS, Item};

/// The committed layout rows, from the top of a tree.
const ROWS: &str = "crates/kestrike-c/tests/abi/layout.aarch64";

/// The header, from the top of a tree.
const HEADER: &str = "crates/kestrike-c/include/kestrike.h";

/// The file of the `abi` target's table, from the top of a tree.
const TABLE: &str = "crates/kestrike-c/tests/abi.rs";

/// The guide's section that states the rule.
const RULE: &str = "\"Changing the interface\" of docs/agents/c-interface.md";

const OPTIONS: [Opt; 2] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--base"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

fn usage() -> String {
    format!("usage: {NAME} [-h] [--base BASE]")
}

fn help() -> String {
    format!(
        "{}\n\n\
         Compare two commits for the rule that the C interface's version number moves with its\n\
         pins. The tool compares HEAD with its merge base with BASE, in three files:\n  \
         {ROWS}, byte for byte\n  \
         {HEADER}, as a compiler takes its text\n  \
         {TABLE}, in its items EXPORTS, VALUES, LITERAL and CALLS\n\
         Where a pin differs, {GENERATION} of the header is greater at HEAD than at the\n\
         merge base, or the tool exits 1 and names each pin that differs with the two numbers.\n\
         A number that is lower at HEAD exits 1 whatever else holds. A number that moves up with\n\
         no pin changed passes, and the tool says so: a generation may move for a change of\n\
         meaning that no pin shows.\n\n\
         The header is read without its comments, with each backslash at a line's end and the\n\
         line end behind it taken out, and with each run of blanks as one blank. A directive ends\n\
         at its line's end, and every other line end is a blank. The line that defines the number\n\
         stays in the comparison at its place, without its digits. A blank that joins or leaves\n\
         between two tokens is a difference, though a compiler reads both texts alike: the number\n\
         does not move for a change of spacing alone, and the cure is to put the spacing back.\n\n\
         Each of the four items is read as its tokens, from const to the ; that ends it: a\n\
         comment and a blank are no token, and a doc comment is one. The rest of that file is not\n\
         compared, and neither is what a row's Rust reading returns: a change of meaning that\n\
         moves no row is the reviewer's to see.\n\n\
         A pin that the tool cannot read at each of the two commits is no pass, also where both\n\
         commits hold the same. The tool exits 1 and names the file and the commit for:\n  \
         a path at which the commit's tree lists no regular file, and a file that is no text;\n  \
         a header with a carriage return, a trigraph, a backslash with blanks behind it at a\n  \
         line's end, a quote directly behind a name or a number, a comment or a literal that\n  \
         is not closed, a directive opened with %:, a file named otherwise than by #include\n  \
         with one plain name, or a condition that is not closed;\n  \
         a header in which no line or more than one defines the number, in which the one line\n  \
         defines it as a function-like macro, under a condition that is not the header's\n  \
         guard, or as another value than one number from 1 to {} in plain decimal\n  \
         digits, and a header that undefines it;\n  \
         a table's file that is no UTF-8 text, that holds a carriage return or that does not\n  \
         lex, and an item of which the file holds no const or more than one, that stands\n  \
         inside a module or under an attribute, or whose value is no list of string literals\n  \
         and, for VALUES, no values! of rows.\n\n\
         The tool reads the repository Git finds from the working directory. From a working\n\
         directory at or below the checkout's top, Git's search ends at that top, and the tool\n\
         exits 2 where Git then finds no repository, as in a copy of the tree that holds no\n\
         .git entry inside another checkout. It reads each object as the repository stores it,\n\
         whatever replace ref or graft file stands there.\n\n\
         Exit 0 with the report on standard output for two commits that pass. Exit 1 with the\n\
         report on standard output and one line on standard error for two commits that do not.\n\
         Exit 2 with one line on standard error where Git fails, where BASE names no single\n\
         commit and where the tool starts with SIGCHLD ignored, and where the command line is\n\
         refused.\n\
         A command line that is refused gets two lines on standard error, the usage line and\n\
         the refusal, as a --base with no value does. Exit 3 with one line on standard error\n\
         where the two commits share no history: the tool then gives no verdict. Exit 120 where\n\
         a write fails, and where standard output does not take the report or the help or stood\n\
         closed at the start: a report that is not delivered is no pass.\n\n\
         optional arguments:\n  \
         -h, --help   show this help message and exit\n  \
         --base BASE  the commit whose merge base with HEAD is compared, origin/main by default\n",
        usage(),
        u32::MAX
    )
}

fn fail(text: &str, code: u8) -> u8 {
    emit(io::stderr().as_fd(), text).map_or(120, |()| code)
}

/// `delivered` writes `text`, the report or the help, to standard output through a duplicate of
/// its descriptor, so each write's error is that call's own.
///
/// # Errors
///
/// `delivered` returns an error where the process started with descriptor 1 closed, which the
/// Rust runtime then opened on the null device, where descriptor 1 is closed now, and where a
/// write fails.
fn delivered(text: &str) -> io::Result<()> {
    if closed_at_start(1) {
        return Err(io::Error::other("the stream stood closed at the start"));
    }
    let mut out = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    out.write_all(text.as_bytes())
}

/// What one commit holds at a pin's path: the file's bytes, or the words that say why it holds
/// none the tool can read.
type Pin = Result<Vec<u8>, &'static str>;

/// `pins` returns the rows, the header and the table's file of `commit`, in that order: each the
/// bytes of the blob that the commit's tree lists as a regular file at the path. A path that the
/// listing holds no regular file at, as an absent one, a directory, a link and a submodule, is no
/// pin, and neither is a blob with a NUL byte among its first bytes, which [`texts`] passes over.
///
/// # Errors
///
/// `pins` returns one sentence where a Git child fails, where the listing holds a record of
/// another form, repeats a path or breaks Git's order, and where a reply of the batch is not the
/// blob asked for.
fn pins(start: Start<'_>, commit: &str) -> Result<[Pin; 3], String> {
    let listed = entered(start, Tree::Commit(commit))?;
    let blob = |path: &str| {
        let entry = listed.iter().find(|(held, _)| held == path.as_bytes());
        let id = entry.and_then(|(_, id)| id.as_deref());
        id.and_then(|id| std::str::from_utf8(id).ok())
    };
    let blobs = [ROWS, HEADER, TABLE].map(blob);
    let ids: Vec<&str> = blobs.iter().flatten().copied().collect();
    let mut read: Vec<Option<Vec<u8>>> = vec![None; ids.len()];
    texts(start, &ids, &mut |at, bytes| {
        read[at] = Some(bytes.to_vec())
    })?;
    let mut read = read.into_iter();
    Ok(blobs.map(|blob| match blob {
        None => Err("holds no regular file there"),
        Some(_) => read.next().flatten().ok_or("holds no text there"),
    }))
}

/// `fork` returns the merge base of the commits `base` and `head`, and `None` where Git finds
/// none: it then exits 1 and writes nothing.
///
/// # Errors
///
/// `fork` returns one sentence where Git fails otherwise and where its reply is no object id.
fn fork(start: Start<'_>, base: &str, head: &str) -> Result<Option<String>, String> {
    let reply = match output(start, &["merge-base", base, head]) {
        Ok(reply) => reply,
        Err(sentence) if sentence.ends_with(": exit status: 1: ") => return Ok(None),
        Err(sentence) => return Err(sentence),
    };
    match reply.strip_suffix(b"\n").map(std::str::from_utf8) {
        Some(Ok(id)) if is_object_id(id.as_bytes()) => Ok(Some(id.to_owned())),
        _ => Err("git merge-base: the reply is no commit's id".to_owned()),
    }
}

/// What a comparison of two commits gives.
enum Compared {
    /// The two commits share no history: the sentence that says so.
    Apart(String),
    /// The report's lines and, where the two commits do not pass, the reason.
    Judged(Vec<String>, Option<String>),
}

/// What the tool reads of one commit: the rows' bytes, the header and the table's four items.
type Side = (Vec<u8>, Header, [Vec<String>; 4]);

/// `pinned` reads the three pins of the `side` named `commit`, or returns one line for each pin
/// that does not read there.
fn pinned((side, commit): (&str, &str), pins: &[Pin; 3]) -> Result<Side, Vec<String>> {
    let unread = |path: &str, reason: &str| format!("{path}: the {side} {commit} {reason}");
    let parsed = |reason: String| format!("cannot be read: {reason}");
    let [rows, header, table] = pins;
    let rows = rows.as_ref().map_err(|reason| vec![unread(ROWS, reason)]);
    let header = header.as_ref().map_err(|&reason| reason.to_owned());
    let header = header.and_then(|bytes| header::read(bytes).map_err(parsed));
    let header = header.map_err(|reason| vec![unread(HEADER, &reason)]);
    let table = table.as_ref().map_err(|&reason| vec![reason.to_owned()]);
    let table = table.and_then(|bytes| table::read(bytes).map_err(|reason| vec![parsed(reason)]));
    let table = table.and_then(|items| {
        let named = ITEMS.iter().zip(&items);
        let refused = |(name, item): (&&str, &Item)| {
            let reason = item.as_ref().err()?;
            Some(parsed(format!("{name}: {reason}")))
        };
        let refused: Vec<String> = named.filter_map(refused).collect();
        match refused.is_empty() {
            true => Ok(items.map(|item| item.unwrap_or_default())),
            false => Err(refused),
        }
    });
    let table = table.map_err(|reasons| {
        let lines = reasons.iter().map(|reason| unread(TABLE, reason));
        lines.collect::<Vec<String>>()
    });
    match (rows, header, table) {
        (Ok(rows), Ok(header), Ok(table)) => Ok((rows.clone(), header, table)),
        (rows, header, table) => Err([rows.err(), header.err(), table.err()]
            .into_iter()
            .flatten()
            .flatten()
            .collect()),
    }
}

/// `judged` checks the number against the pins. `sides` names the merge base and the head, each
/// with its commit, and `pins` holds what [`pins`] gave for the first and then for the second.
fn judged(sides: [(&str, &str); 2], pins: &[[Pin; 3]; 2]) -> Compared {
    let [was, is] = [0, 1].map(|at| pinned(sides[at], &pins[at]));
    let (was, is) = match (was, is) {
        (Ok(was), Ok(is)) => (was, is),
        (was, is) => {
            let unread = [was.err(), is.err()].into_iter().flatten().flatten();
            let reason = "a pin that does not read at each of the two commits is no pass";
            return Compared::Judged(unread.collect(), Some(reason.to_owned()));
        }
    };
    let [(_, fork), (_, head)] = sides;
    let between = format!("between the base {fork} and the head {head}");
    let items = ITEMS.iter().zip(was.2.iter().zip(&is.2));
    let items = items.map(|(name, (was, is))| (format!("{name} of {TABLE}"), was != is));
    let files = [
        (ROWS.to_owned(), was.0 != is.0),
        (HEADER.to_owned(), was.1.pins != is.1.pins),
    ];
    let differs: Vec<(String, bool)> = files.into_iter().chain(items).collect();
    let moved = differs.iter().any(|&(_, differs)| differs);
    let (was, is) = (was.1.generation, is.1.generation);
    let (number, reason) = match (is.cmp(&was), moved) {
        (Ordering::Less, _) => (
            format!("moves down from {was} to {is}"),
            Some("the generation of the C interface does not move down".to_owned()),
        ),
        (Ordering::Equal, true) => (
            format!("reads {is} at both"),
            Some(format!(
                "a pin of the C interface differs and {GENERATION} does not: the number moves up \
                 in the change that moves a pin, as {RULE} states"
            )),
        ),
        (Ordering::Equal, false) => (format!("reads {is} at both"), None),
        (Ordering::Greater, true) => (format!("moves from {was} to {is}"), None),
        (Ordering::Greater, false) => (
            format!(
                "moves from {was} to {is}: a generation may move for a change of meaning that no \
                 pin shows"
            ),
            None,
        ),
    };
    let mut lines = Vec::new();
    for (pin, _) in differs.iter().filter(|&&(_, differs)| differs) {
        // A header that differs while the number stays may differ by its spacing alone, which
        // the normal form tells from no other change: the line names that change's cure.
        let spaced = match was == is && pin == HEADER {
            true => "; where its spacing alone changed, put the spacing back",
            false => "",
        };
        lines.push(format!("{pin} differs {between}{spaced}"));
    }
    if !moved {
        lines.push(format!("no pin differs {between}"));
    }
    lines.push(format!("{GENERATION} {number}"));
    Compared::Judged(lines, reason)
}

/// `compared` resolves `base` and `HEAD` in the repository that `start`'s Git finds, and judges
/// `HEAD` against the merge base of the two.
///
/// # Errors
///
/// `compared` returns one sentence where `base` or `HEAD` names no single commit and where a Git
/// child fails.
fn compared(start: Start<'_>, base: &OsStr) -> Result<Compared, String> {
    let base = commit(start, "--base", base)?;
    let head = commit(start, "the head", OsStr::new("HEAD"))?;
    let Some(fork) = fork(start, &base, &head)? else {
        return Ok(Compared::Apart(format!(
            "the base {base} and the head {head} share no history, so the check gives no verdict"
        )));
    };
    let pins = [pins(start, &fork)?, pins(start, &head)?];
    let sides = [("base", fork.as_str()), ("head", head.as_str())];
    Ok(judged(sides, &pins))
}

/// `run` compares `HEAD` with its merge base with the commit its arguments name, in this process's
/// environment and working directory. It returns 0 with the report on standard output where the
/// two pass, 1 with the report there and one line on standard error where they do not, 2 with one
/// line on standard error where Git fails, where the operand names no single commit and where the
/// process started with SIGCHLD ignored, 2 with the usage line and the refusal there where the
/// command line is refused, and 3 with one line on standard error where the two commits share no
/// history. The help goes to standard output with exit 0. It returns 120 where a write to a
/// stream fails and where standard output does not take the report or the help.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let (usage, help) = (usage(), help());
    let reader = Reader::new(NAME, &usage, &help, Prefixes::Refuse, &OPTIONS);
    let printed = |text: &str, code: u8| match delivered(text) {
        Ok(()) => code,
        Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
    };
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return printed(&text, 0),
        Parsed::Refused { code, text } => return fail(&text, code),
    };
    let said = |sentence: &str, code: u8| fail(&format!("{NAME}: {}\n", escaped(sentence)), code);
    // The kernel reaps each child of a process that ignores SIGCHLD, so no Git's exit could be
    // read: the refusal stands ahead of the first child.
    #[cfg(target_os = "linux")]
    if let Err(sentence) = refuse_ignored_sigchld() {
        return said(&sentence, 2);
    }
    let launch = match Launch::new(top, caller_environ()) {
        Ok(launch) => launch,
        Err(sentence) => return said(&sentence, 2),
    };
    if let Some(sentence) = unlaunched(&launch) {
        return said(&sentence, 2);
    }
    let start = |args: &[&str], piped: bool| started(launch.environ(), args, piped);
    let base = values.get("--base").unwrap_or(OsStr::new("origin/main"));
    let (lines, reason) = match compared(&start, base) {
        Ok(Compared::Judged(lines, reason)) => (lines, reason),
        Ok(Compared::Apart(sentence)) => return said(&sentence, 3),
        Err(sentence) => return said(&sentence, 2),
    };
    let report: String = lines.iter().map(|line| format!("{line}\n")).collect();
    match printed(&report, 0) {
        0 => reason.map_or(0, |reason| said(&reason, 1)),
        code => code,
    }
}
