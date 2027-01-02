//! The tool `abi-generation` holds the C interface's version number to its pins between two
//! commits: where a pin differs between the head and its merge base with the base, the head's
//! `KESTRIKE_ABI_VERSION` is greater than the merge base's.
//!
//! The pins are two files: the committed layout rows, compared byte for byte, and the header,
//! compared in the normal form of [`header::read`] without the line that defines the number. The
//! tool reads both from Git's object store, so its verdict is on the two commits and on no file of
//! the work tree. It compares no table of the crate's `abi` target: that target holds its tables of
//! values and calls and its list of exported names to the header at every commit.

pub const NAME: &str = "abi-generation";

mod header;

use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::environ::Environ;
use crate::git::{blob_bytes, caller_environ, merge_base};
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;
use crate::tools::no_python::{started, unlaunched};
use crate::tools::record_places::top::Launch;
use crate::tools::tracker_references::commit;

use header::{GENERATION, Header};

const USAGE: &str = "usage: abi-generation [-h] [--base BASE]";

/// The committed layout rows, from the top of a tree.
const ROWS: &str = "crates/kestrike-c/tests/abi/layout.aarch64";

/// The header, from the top of a tree.
const HEADER: &str = "crates/kestrike-c/include/kestrike.h";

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

fn help() -> String {
    format!(
        "{USAGE}\n\n\
         Hold the C interface's version number to its pins between two commits. The tool compares\n\
         HEAD with its merge base with BASE, in two files:\n  \
         {ROWS}, byte for byte\n  \
         {HEADER}, as a compiler takes its text\n\
         Where a file differs, {GENERATION} of the header is greater at HEAD than at the\n\
         merge base, or the tool exits 1 and names each file that differs with the two numbers.\n\
         A number that is lower at HEAD exits 1 whatever else holds. A number that moves up with\n\
         no file changed passes, and the tool says so: a generation may move for a change of\n\
         meaning that no pin shows.\n\n\
         The header is read without its comments, with each backslash at a line's end and the\n\
         line end behind it taken out, and with each run of blanks as one blank. A directive ends\n\
         at its line's end, and every other line end is a blank. The line that defines the number\n\
         is no part of the comparison. A blank that joins or leaves between two tokens is a\n\
         difference, though a compiler reads both texts alike: the number does not move for a\n\
         change of spacing alone, and the cure is to put the spacing back. The tool compares no\n\
         table of the abi target of crates/kestrike-c: that target holds its tables and its list\n\
         of exported names to the header at every commit.\n\n\
         A file the tool cannot read is no pass. It exits 1 and names the file and the commit for\n\
         a header that one of the two commits lacks, a header whose comment or literal is not\n\
         closed, a header in which no line or more than one defines the number or the one line\n\
         gives it another value than one decimal number, and for rows that one commit holds and\n\
         the other lacks.\n\n\
         The tool reads the repository Git finds from the working directory. From a working\n\
         directory at or below the checkout's top, Git's search ends at that top, and the tool\n\
         exits 2 where Git then finds no repository, as in a copy of the tree that holds no\n\
         .git entry inside another checkout.\n\n\
         Exit 0 with the report on standard output for two commits that pass. Exit 1 with the\n\
         report on standard output and one line on standard error for two commits that do not.\n\
         Exit 2 with one line on standard error where Git fails or BASE names no single commit,\n\
         and where the command line is refused. Exit 3 with one line on standard error where the\n\
         two commits share no history: the tool then gives no verdict. Exit 120 where a write\n\
         fails.\n\n\
         optional arguments:\n  \
         -h, --help   show this help message and exit\n  \
         --base BASE  the commit whose merge base with HEAD is compared, origin/main by default\n"
    )
}

fn fail(text: &str, code: u8) -> u8 {
    emit(io::stderr().as_fd(), text).map_or(120, |()| code)
}

/// What a comparison of two commits gives.
enum Compared {
    /// The two commits share no history: the sentence that says so.
    Apart(String),
    /// The report's lines and, where the two commits do not pass, the reason.
    Judged(Vec<String>, Option<String>),
}

/// `judged` holds the number to the pins. `sides` names the merge base and the head, each with its
/// commit, and `blobs` holds the rows and the header of the first and then of the second, each
/// absent where its commit holds no such file.
fn judged(sides: [(&str, &str); 2], blobs: &[Option<Vec<u8>>]) -> Compared {
    let rows = [&blobs[0], &blobs[2]];
    let headers = [&blobs[1], &blobs[3]];
    let mut unread = Vec::new();
    let mut read: Vec<Header> = Vec::new();
    for (at, (side, commit)) in sides.into_iter().enumerate() {
        if rows[at].is_none() && rows[1 - at].is_some() {
            unread.push(format!("{ROWS}: the {side} {commit} holds no such file"));
        }
        let header = headers[at]
            .as_deref()
            .ok_or_else(|| "holds no such file".to_owned());
        let header = header.and_then(|bytes| {
            header::read(bytes).map_err(|reason| format!("cannot be read: {reason}"))
        });
        match header {
            Ok(header) => read.push(header),
            Err(reason) => unread.push(format!("{HEADER}: the {side} {commit} {reason}")),
        }
    }
    if !unread.is_empty() {
        let reason = "a pin that cannot be read at both commits is no pass";
        return Compared::Judged(unread, Some(reason.to_owned()));
    }
    let (was, is) = (&read[0], &read[1]);
    let [(_, fork), (_, head)] = sides;
    let between = format!("between the base {fork} and the head {head}");
    let differs = [rows[0] != rows[1], was.pins != is.pins];
    let moved = differs.contains(&true);
    let (was, is) = (was.generation, is.generation);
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
    // A header that differs while the number stays may differ by its spacing alone, which the
    // normal form tells from no other change: the line names that change's cure.
    let spaced = match (was == is, differs[1]) {
        (true, true) => "; where its spacing alone changed, put the spacing back",
        _ => "",
    };
    let mut lines = Vec::new();
    if differs[0] {
        lines.push(format!("{ROWS} differs {between}"));
    }
    if differs[1] {
        lines.push(format!("{HEADER} differs {between}{spaced}"));
    }
    if !moved {
        lines.push(format!("no pin differs {between}"));
    }
    lines.push(format!("{GENERATION} {number}"));
    Compared::Judged(lines, reason)
}

/// `compared` resolves `base` and `HEAD` in the repository that Git finds under `environ`, and
/// judges `HEAD` against the merge base of the two.
///
/// # Errors
///
/// `compared` returns one sentence where `base` or `HEAD` names no single commit and where a Git
/// child fails.
fn compared(environ: &Environ, base: &OsStr) -> Result<Compared, String> {
    let start = |args: &[&str], piped: bool| started(environ, args, piped);
    let base = commit(&start, "--base", base)?;
    let head = commit(&start, "the head", OsStr::new("HEAD"))?;
    let fork = merge_base(environ, &base, &head).map_err(|error| error.to_string())?;
    let Some(fork) = fork else {
        return Ok(Compared::Apart(format!(
            "the base {base} and the head {head} share no history, so the check gives no verdict"
        )));
    };
    let sides = [("base", fork.as_str()), ("head", head.as_str())];
    let names = sides.map(|(_, commit)| [ROWS, HEADER].map(|path| format!("{commit}:{path}")));
    let blobs = blob_bytes(environ, names.as_flattened()).map_err(|error| error.to_string())?;
    Ok(judged(sides, &blobs))
}

/// `run` compares `HEAD` with its merge base with the commit its arguments name, in this process's
/// environment and working directory. It returns 0 with the report on standard output where the
/// two pass, 1 with the report there and one line on standard error where they do not, 2 with one
/// line on standard error where Git fails, where the operand names no single commit and where the
/// command line is refused, and 3 with one line on standard error where the two commits share no
/// history. The help goes to standard output with exit 0. It returns 120 where a write to a
/// stream fails.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return fail(&format!("{NAME}: SIGXFSZ cannot be caught: {error}\n"), 2);
    }
    let help = help();
    let reader = Reader::new(NAME, USAGE, &help, Prefixes::Refuse, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) => {
            return match emit(io::stdout().as_fd(), &text) {
                Ok(()) => 0,
                Err(error) => fail(&format!("{NAME}: standard output: {error}\n"), 120),
            };
        }
        Parsed::Refused { code, text } => return fail(&text, code),
    };
    let said = |sentence: &str, code: u8| fail(&format!("{NAME}: {}\n", escaped(sentence)), code);
    let launch = match Launch::new(top, caller_environ()) {
        Ok(launch) => launch,
        Err(sentence) => return said(&sentence, 2),
    };
    if let Some(sentence) = unlaunched(&launch) {
        return said(&sentence, 2);
    }
    let base = values.get("--base").unwrap_or(OsStr::new("origin/main"));
    let (lines, reason) = match compared(launch.environ(), base) {
        Ok(Compared::Judged(lines, reason)) => (lines, reason),
        Ok(Compared::Apart(sentence)) => return said(&sentence, 3),
        Err(sentence) => return said(&sentence, 2),
    };
    let report: String = lines.iter().map(|line| format!("{line}\n")).collect();
    if let Err(error) = emit(io::stdout().as_fd(), &report) {
        return fail(&format!("{NAME}: standard output: {error}\n"), 120);
    }
    reason.map_or(0, |reason| said(&reason, 1))
}
