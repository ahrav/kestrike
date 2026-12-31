//! `scan-document-figures` exits 1 if the diff from the merge base to `--head` contains a refused figure,
//! placeholder, or mark.

pub const NAME: &str = "scan-document-figures";

mod pages;
mod scan;
mod wording;

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::Path;

use crate::args::{Kind as Takes, Opt, Parsed, Prefixes, Reader, any};
use crate::environ::Environ;
use crate::git::{caller_environ, merge_base};
use crate::stream::{catch_file_size_signal, emit};
use crate::text::escaped;
use crate::tools::no_python::{started, unlaunched};
use crate::tools::record_places::top::Launch;
use crate::tools::tracker_references::{commit, shown};

use pages::Kind;
use scan::{Compared, PLACEHOLDERS, Verdict, compared};

const USAGE: &str = "usage: scan-document-figures [-h] --base BASE [--head HEAD]";

const OPTIONS: [Opt; 3] = [
    Opt {
        names: &["-h", "--help"],
        kind: Takes::Help,
    },
    Opt {
        names: &["--base"],
        kind: Takes::Value {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["--head"],
        kind: Takes::Value {
            required: false,
            check: any,
        },
    },
];

fn help() -> String {
    let kinds: Vec<String> = Kind::ALL.into_iter().map(Kind::mark).collect();
    format!(
        "{USAGE}\n\n\
         Refuse a page of docs/ to which HEAD adds a figure that a run read: of the product, of a\n\
         drive or of a host. The tool compares HEAD with its merge base with BASE. It judges each\n\
         sentence, heading, table row and line of a fenced block that HEAD adds under docs/. Text\n\
         that stands at the merge base, in any file under docs/ or in any .md file, is free, also\n\
         where it moved or is wrapped anew.\n\n\
         A sentence is refused where it holds a time, a rate or a share in digits and its wording\n\
         tells of a run: a verb of the past, or a word such as reading or percentile. A table row is\n\
         refused where a cell holds such a sentence, and where the head of a column or the sentence\n\
         ahead of the table tells of a run and the cell below it holds a time, a rate or a share or\n\
         opens with a number. Code spans, link targets, dates, ordinals and versions hold no\n\
         number.\n\n\
         A mark frees a figure that no run read. It stands on a line of its own directly ahead of a\n\
         paragraph or a table and holds to the next blank line. It is one of\n  \
         {}\n\
         and says that the figure is\n  \
         bound          a number that the code or a stated configuration fixes\n  \
         input          what a run or a case was given: how much, how long, how many\n  \
         tool-time      a time of a tool, a test or a build\n  \
         fault-outcome  the outcome of a fault test, such as how much a crash lost\n  \
         simulated      a number that the named committed case gives again, digit for digit, at\n                 \
         each start, with no drive and no host read\n\
         The tool cannot check a mark, so it lists each sentence and row that passes by one.\n\n\
         {} and {} are refused outside a code\n\
         span, and no mark frees them.\n\n\
         The tool misses a figure in words, a figure in a code span, a figure whose sentence tells\n\
         of no run by the words the tool knows, a count that a run read, and a figure in a picture.\n\n\
         Exit 0 where nothing is refused. Exit 1 with one line on standard output for each refused\n\
         and each marked part, as the verdict, path, line number and text, and the cure on standard\n\
         error. Exit 2 with one line on standard error where the range has no verdict, as where Git\n\
         fails or the two commits share no history, and where the command line is refused. Exit 120\n\
         where a write fails. A file with a NUL byte in its first 8000 bytes is listed as unread.\n\n\
         optional arguments:\n  \
         -h, --help   show this help message and exit\n  \
         --base BASE  the commit whose merge base with HEAD holds the text that is free\n  \
         --head HEAD  the commit to judge, HEAD by default\n",
        kinds.join("\n  "),
        PLACEHOLDERS[0],
        PLACEHOLDERS[1],
    )
}

fn fail(text: &str, code: u8) -> u8 {
    emit(io::stderr().as_fd(), text).map_or(120, |()| code)
}

pub fn scan_range(environ: &Environ, base: &OsStr, head: &OsStr, lines: BorrowedFd<'_>) -> u8 {
    let start = |args: &[&str], piped: bool| started(environ, args, piped);
    let read = commit(&start, "--base", base).and_then(|base| {
        let head = commit(&start, "--head", head)?;
        let fork = merge_base(environ, &base, &head)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("{base} and {head} share no history"))?;
        compared(&start, &fork, &head)
    });
    match read {
        Ok(read) => report(&read, lines),
        Err(sentence) => fail(&format!("{NAME}: {}\n", escaped(&sentence)), 2),
    }
}

fn cures(read: &Compared) -> Vec<String> {
    let refused = |verdict: Verdict| read.lines.iter().any(|line| line.verdict == verdict);
    let kinds: Vec<String> = Kind::ALL.into_iter().map(Kind::mark).collect();
    let mut cures = Vec::new();
    if refused(Verdict::Reading) {
        cures.push(format!(
            "take each figure that a run read out of the page and say what holds without it; for a \
             figure that no run read, set one of {} on a line of its own directly ahead of the \
             paragraph or the table; simulated names the committed case that gives the figure again, \
             digit for digit, at each start",
            kinds.join(", ")
        ));
    }
    if refused(Verdict::Placeholder) {
        cures.push(format!(
            "say in words what holds in the place of {} and {}; no mark frees them",
            PLACEHOLDERS[0], PLACEHOLDERS[1]
        ));
    }
    if refused(Verdict::Untaken) {
        cures.push(format!(
            "write a mark as one of {}, on a line of its own directly ahead of a paragraph or a table",
            kinds.join(", ")
        ));
    }
    cures
}

fn report(read: &Compared, lines: BorrowedFd<'_>) -> u8 {
    let mut text = String::new();
    for line in &read.lines {
        let said = match line.verdict {
            Verdict::Marked(kind) => format!("marked {}", kind.word()),
            Verdict::Reading => "refused figure".to_owned(),
            Verdict::Placeholder => "refused placeholder".to_owned(),
            Verdict::Untaken => "refused mark".to_owned(),
        };
        text.push_str(&format!(
            "{said} {}:{}: {}\n",
            shown(&line.path),
            line.line,
            escaped(&line.text)
        ));
    }
    for path in &read.unread {
        text.push_str(&format!("unread {}: it holds a NUL byte\n", shown(path)));
    }
    if let Err(error) = emit(lines, &text) {
        return fail(&format!("{NAME}: standard output: {error}\n"), 120);
    }
    let cures: String = cures(read)
        .iter()
        .map(|cure| format!("{NAME}: {cure}\n"))
        .collect();
    if cures.is_empty() {
        return 0;
    }
    fail(&cures, 1)
}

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
    let refused = |sentence: &str| fail(&format!("{NAME}: {}\n", escaped(sentence)), 2);
    let launch = match Launch::new(top, caller_environ()) {
        Ok(launch) => launch,
        Err(sentence) => return refused(&sentence),
    };
    if let Some(sentence) = unlaunched(&launch) {
        return refused(&sentence);
    }
    let rev = |name: &str, absent: &str| values.get(name).unwrap_or(OsStr::new(absent)).to_owned();
    scan_range(
        launch.environ(),
        &rev("--base", ""),
        &rev("--head", "HEAD"),
        io::stdout().as_fd(),
    )
}
