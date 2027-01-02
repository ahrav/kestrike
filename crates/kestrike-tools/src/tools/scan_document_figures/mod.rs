//! `scan-document-figures` exits 1 if the pages of a commit hold a refused figure, placeholder or mark that
//! no earlier commit of the comparison holds, or if a changed page cannot be read as text.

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
use crate::tools::no_python::{Start, output, started, unlaunched};
use crate::tools::record_places::top::Launch;
use crate::tools::tracker_references::{commit, shown};

use pages::Kind;
pub use pages::marks;
use scan::{Compared, Free, PLACEHOLDERS, Verdict, compared};

const USAGE: &str = "usage: scan-document-figures [-h] [--base BASE] [--head HEAD] [--at COMMIT]";

/// The ends of the names of the pictures that a page shows. A picture has a NUL byte and no line to judge.
const PICTURES: [&str; 5] = [".png", ".jpg", ".jpeg", ".gif", ".webp"];

const OPTIONS: [Opt; 4] = [
    Opt {
        names: &["-h", "--help"],
        kind: Takes::Help,
    },
    Opt {
        names: &["--base"],
        kind: Takes::Value {
            required: false,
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
    Opt {
        names: &["--at"],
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
         where it moved or is wrapped anew. With no BASE no text is free.\n\n\
         A push publishes each of its commits. With --at the tool judges COMMIT, a commit on the way\n\
         to HEAD, in the place of HEAD: the figures that its parents, the merge base and HEAD do not\n\
         hold under docs/, so one that a later commit took out again. A table row held by a\n\
         parent or HEAD frees it only under the same head and behind the same sentence ahead of the\n\
         table, and a figure of a parent frees it only under the same mark.\n\n\
         A sentence is refused where it holds a time, a rate or a share in digits and its wording\n\
         tells of a run: a verb of the past, or a word such as reading or percentile. A table row is\n\
         refused where a cell holds such a sentence, and where the head of a column or the sentence\n\
         ahead of the table tells of a run and the cell below it holds a time, a rate or a share or\n\
         opens with a number. A number with no unit beside percentile, median, ratio, fraction, hit\n\
         rate or miss rate is one too, where it counts nothing. Code spans, link targets, dates,\n\
         ordinals and versions hold no number; a unit alone in a code span is read as a unit.\n\n\
         A mark frees a figure that no run read. It stands alone on its line, with a blank line or\n\
         the page's start above it, at most three columns in, outside a quote and a fenced block. It\n\
         covers the one block directly below it, at its own column: the lines up to the next blank\n\
         line, or a fenced block up to its closing line. Where another block begins inside that one,\n\
         as a list item, a heading or a quote does, and where a mark stands in any other place, the\n\
         mark is refused and frees nothing. It is one of\n  \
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
         span, and no mark frees them. A fenced block ends at a line left of its opening line, and\n\
         that line is judged as text. A block that the page's end leaves open is refused, and so is\n\
         one that opens behind the sign of a list item.\n\n\
         The tool misses a figure in words, a figure in a code span, a figure whose sentence tells\n\
         of no run by the words the tool knows, a count that a run read, a figure in a picture, and a\n\
         unit that a page stores in another encoding than UTF-8. Of the shares it misses those that\n\
         read as another thing as well: 3 in 4 rows, the 12 behind a month in May 12 of 100 reads, a\n\
         number of four digits behind a day and a month, 12 of them with no verb of a run behind it,\n\
         400 out of the profile, and a fraction behind the name of a place, such as page 2/3, or ahead\n\
         of a word that does not end in s.\n\n\
         Exit 0 where nothing is refused. Exit 1 with one line on standard output for each refused\n\
         and each marked part, as the verdict, path, line number and text, and the cure on standard\n\
         error. Exit 2 with one line on standard error where the range has no verdict, as where Git\n\
         fails or the two commits share no history, and where the command line is refused. Exit 120\n\
         where a write fails. A file with a NUL byte in its first 8000 bytes is no text: a picture\n\
         ({}) is listed as unread, and any other such file is refused,\n\
         also where it only moved.\n\n\
         optional arguments:\n  \
         -h, --help   show this help message and exit\n  \
         --base BASE  the commit whose merge base with HEAD holds the text that is free\n  \
         --head HEAD  the commit to judge, HEAD by default\n  \
         --at COMMIT  judge this commit in the place of HEAD\n",
        kinds.join("\n  "),
        PLACEHOLDERS[0],
        PLACEHOLDERS[1],
        PICTURES.join(", "),
    )
}

fn fail(text: &str, code: u8) -> u8 {
    emit(io::stderr().as_fd(), text).map_or(120, |()| code)
}

/// What one scan compares. The scan judges `at`, or `head` where `at` is absent.
pub struct Range<'a> {
    pub base: Option<&'a OsStr>,
    pub head: &'a OsStr,
    pub at: Option<&'a OsStr>,
}

/// `parents` returns the full object ID of each parent of the commit `id`.
fn parents(start: Start<'_>, id: &str) -> Result<Vec<String>, String> {
    let listed = output(start, &["rev-list", "--max-count=1", "--parents", id])?;
    let listed = String::from_utf8_lossy(&listed);
    Ok(listed
        .split_whitespace()
        .skip(1)
        .map(str::to_owned)
        .collect())
}

fn compare(environ: &Environ, range: &Range<'_>) -> Result<Compared, String> {
    let start = |args: &[&str], piped: bool| started(environ, args, piped);
    let base = range.base.map(|base| commit(&start, "--base", base));
    let base = base.transpose()?;
    let head = commit(&start, "--head", range.head)?;
    let mut free = Free::default();
    if let Some(base) = base {
        let fork = merge_base(environ, &base, &head)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("{base} and {head} share no history"))?;
        free.fork = Some(fork);
    }
    let Some(at) = range.at else {
        return compared(&start, &free, &head);
    };
    let at = commit(&start, "--at", at)?;
    free.parents = parents(&start, &at)?;
    free.tip = Some(head);
    compared(&start, &free, &at)
}

pub fn scan(environ: &Environ, range: &Range<'_>, lines: BorrowedFd<'_>) -> u8 {
    match compare(environ, range) {
        Ok(read) => report(&read, range.at.is_some(), lines),
        Err(sentence) => fail(&format!("{NAME}: {}\n", escaped(&sentence)), 2),
    }
}

fn picture(path: &[u8]) -> bool {
    let path = path.to_ascii_lowercase();
    PICTURES.iter().any(|end| path.ends_with(end.as_bytes()))
}

fn cures(read: &Compared, passing: bool) -> Vec<String> {
    let refused = |verdict: Verdict| read.lines.iter().any(|line| line.verdict == verdict);
    let kinds: Vec<String> = Kind::ALL.into_iter().map(Kind::mark).collect();
    let mut cures = Vec::new();
    if refused(Verdict::Reading) {
        cures.push(format!(
            "take each figure that a run read out of the page and say what holds without it; for a \
             figure that no run read, set one of {} directly above its paragraph, its table or its \
             fenced block; simulated names the committed case that gives the figure again, digit for \
             digit, at each start",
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
            "write a mark as one of {}; it stands alone on its line, with a blank line or the page's \
             start above it, at most three columns in, outside a quote and a fenced block, and covers \
             the one block directly below it, at its own column",
            kinds.join(", ")
        ));
    }
    if refused(Verdict::Unclosed) {
        cures.push(
            "open each fenced block on a line of its own, and close it with a line at the same column"
                .to_owned(),
        );
    }
    if read.unread.iter().any(|path| !picture(path)) {
        cures.push("store each page as UTF-8 text".to_owned());
    }
    if passing && !cures.is_empty() {
        cures.push(
            "a later commit holds none of these lines as they stand here, and a push still publishes this \
             one: rewrite the commit, or join it with the later one"
                .to_owned(),
        );
    }
    cures
}

fn report(read: &Compared, passing: bool, lines: BorrowedFd<'_>) -> u8 {
    let mut text = String::new();
    for line in &read.lines {
        let said = match &line.verdict {
            Verdict::Marked((kind, _)) => format!("marked {}", kind.word()),
            Verdict::Reading => "refused figure".to_owned(),
            Verdict::Placeholder => "refused placeholder".to_owned(),
            Verdict::Untaken => "refused mark".to_owned(),
            Verdict::Unclosed => "refused fence".to_owned(),
        };
        text.push_str(&format!(
            "{said} {}:{}: {}\n",
            shown(&line.path),
            line.line,
            escaped(&line.text)
        ));
    }
    for path in &read.unread {
        let said = if picture(path) {
            "unread"
        } else {
            "refused page"
        };
        text.push_str(&format!("{said} {}: it holds a NUL byte\n", shown(path)));
    }
    if let Err(error) = emit(lines, &text) {
        return fail(&format!("{NAME}: standard output: {error}\n"), 120);
    }
    let cures: String = cures(read, passing)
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
    let range = Range {
        base: values.get("--base"),
        head: values.get("--head").unwrap_or(OsStr::new("HEAD")),
        at: values.get("--at"),
    };
    scan(launch.environ(), &range, io::stdout().as_fd())
}
