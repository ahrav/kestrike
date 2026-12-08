//! The validator checks its arguments and runs the contract checks in order. It writes findings, a
//! claim, or a refusal and returns the corresponding exit status.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read as _, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::chaos_contract::checker::given;
use crate::chaos_contract::project::claim;
use crate::chaos_contract::reads::{LEDGER_BOUND, Refusal, load, resolved};
use crate::chaos_contract::{Arguments, Checker};
use crate::chaos_judges::core::ParseError;
use crate::classes::compiled;
use crate::environ::Environ;
use crate::json::{Object, Text};
use crate::ownership;
use crate::paths::pure_os;
use crate::text::{newlines, text};

static COMMIT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(?:[0-9a-f]{40}|[0-9a-f]{64})\n?\z"));

const fn optional(names: &'static [&'static str]) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check: any,
        },
    }
}

const OPTIONS: [Opt; 10] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    optional(&["--root"]),
    optional(&["--project"]),
    optional(&["--receipts"]),
    optional(&["--build"]),
    optional(&["--freeze-commit"]),
    optional(&["--frozen"]),
    Opt {
        names: &["--claim"],
        kind: Kind::Flag,
    },
    optional(&["--check-claim"]),
    Opt {
        names: &["ledger"],
        kind: Kind::Positional,
    },
];

const EXCLUSIVE: [[&str; 2]; 2] = [
    ["--freeze-commit", "--frozen"],
    ["--claim", "--check-claim"],
];

fn usage(prog: &str) -> String {
    let pad = " ".repeat(prog.len() + 8);
    format!(
        "usage: {prog} [-h] [--root ROOT] [--project PROJECT]\n{pad}[--receipts RECEIPTS] [--build BUILD]\n\
         {pad}[--freeze-commit FULL-ID | --frozen FROZEN]\n{pad}[--claim | --check-claim FILE]\n{pad}ledger"
    )
}

const HELP: &str = "
Validate a chaos campaign contract and render its readiness claim.

positional arguments:
  ledger

optional arguments:
  -h, --help            show this help message and exit
  --root ROOT           repository root: check judge scripts, receipt digests
                        and frozen paths against the tree
  --project PROJECT     chaos/project.yaml
  --receipts RECEIPTS   directory of judge and probe receipts: check every
                        status against them
  --build BUILD         full digest of the build now on the copy, as the
                        harness records it: a status about another build is a
                        finding

freeze:
  --freeze-commit FULL-ID
                        compare rows and frozen paths with this commit, which
                        the owner names by its full id
  --frozen FROZEN       compare rows with a saved copy of the frozen ledger

claim:
  --claim               print READINESS.md for a valid contract
  --check-claim FILE    report a READINESS.md that differs from what --claim
                        prints
";

/// `long_name` gives the option of `OPTIONS` that `word` names in full or by a unique prefix, and
/// whether `word` holds its value behind `=`.
fn long_name(word: &[u8]) -> Option<(&'static str, bool)> {
    let (name, attached) = match word.iter().position(|&byte| byte == b'=') {
        Some(at) => (&word[..at], true),
        None => (word, false),
    };
    let longs = OPTIONS
        .iter()
        .flat_map(|option| option.names.iter().copied())
        .filter(|name| name.starts_with("--"));
    let matching: Vec<&'static str> = longs
        .filter(|long| long.as_bytes().starts_with(name))
        .collect();
    match matching.as_slice() {
        [one] => Some((one, attached)),
        _ => matching
            .iter()
            .find(|long| long.as_bytes() == name)
            .map(|long| (*long, attached)),
    }
}

/// `conflict` gives the index in `args` of the second option of an [`EXCLUSIVE`] pair, in
/// command-line order, with that option and the first.
fn conflict(args: &[OsString]) -> Option<(usize, &'static str, &'static str)> {
    let mut seen: Vec<&'static str> = Vec::new();
    let mut words = args.iter().enumerate();
    while let Some((at, word)) = words.next() {
        let bytes = word.as_bytes();
        if bytes == b"--" {
            break;
        }
        let Some((name, attached)) = bytes.starts_with(b"--").then(|| long_name(bytes)).flatten()
        else {
            continue;
        };
        if let Some(pair) = EXCLUSIVE.iter().find(|pair| pair.contains(&name))
            && let Some(first) = pair
                .iter()
                .find(|other| **other != name && seen.contains(other))
        {
            return Some((at, name, first));
        }
        seen.push(name);
        if !attached && !matches!(name, "--claim" | "--help") {
            words.next();
        }
    }
    None
}

/// `validate` returns the checker and, when `args.project` is nonempty, the text of the project file
/// that [`Checker::project`] read.
///
/// # Errors
///
/// `validate` stops at the first [`Refusal`] of a check.
pub fn validate(
    args: Arguments,
    doc: Object,
    environ: &Environ,
) -> Result<(Checker, Option<Text>), Refusal> {
    let mut checker = Checker::new(doc, args);
    checker.shape();
    checker.fences();
    checker.invariant_rows()?;
    checker.scenario_rows()?;
    checker.excluded();
    let project = if given(&checker.args.project).is_some() {
        Some(checker.project()?)
    } else {
        None
    };
    if given(&checker.args.receipts).is_some() {
        checker.receipts()?;
    }
    if given(&checker.args.frozen).is_some() || given(&checker.args.freeze_commit).is_some() {
        checker.freeze(environ)?;
    }
    Ok((checker, project))
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> Result<(), Refusal> {
    stream
        .write_all(bytes)
        .and_then(|()| stream.flush())
        .map_err(|error| Refusal::failed(text!("OSError: ", error.to_string())))
}

fn unencodable() -> Refusal {
    Refusal::failed(Text::from(
        "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
    ))
}

fn inside_root(root: &Path, path: &Text) -> Result<bool, Refusal> {
    let name = path.to_os().ok_or_else(unencodable)?;
    let found = resolved(Path::new(&name))?;
    Ok(found != root && found.starts_with(root))
}

/// `claim_file` reads the file `path` names through its pure path, following links, as strict
/// UTF-8 with `\r\n` and `\r` read as `\n`. It reads a file of any kind up to one byte beyond
/// [`LEDGER_BOUND`].
///
/// # Errors
///
/// `claim_file` refuses a path no file name encodes, an open or read error, a file over
/// [`LEDGER_BOUND`] bytes and bytes that are no UTF-8.
fn claim_file(path: &Text) -> Result<Text, Refusal> {
    let cannot = |words: Text| Refusal::fatal(text!("cannot read ", path, ": ", words));
    let Some(name) = path.to_os() else {
        return Err(cannot(Text::from(
            "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
        )));
    };
    if name.as_bytes().contains(&0) {
        return Err(cannot(Text::from("ValueError: embedded null byte")));
    }
    let system = |error: io::Error| cannot(text!("OSError: ", error.to_string()));
    let file = File::open(OsStr::from_bytes(&pure_os(name.as_bytes()))).map_err(system)?;
    let mut data = Vec::new();
    file.take(LEDGER_BOUND.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(system)?;
    if u64::try_from(data.len()).map_or(true, |length| length > LEDGER_BOUND) {
        return Err(Refusal::fatal(text!(
            path,
            " holds more than ",
            LEDGER_BOUND.to_string(),
            " bytes"
        )));
    }
    match String::from_utf8(data) {
        Ok(decoded) => Ok(Text::from(newlines(decoded))),
        Err(error) => {
            let error = ParseError::Unicode(error.utf8_error().valid_up_to());
            Err(cannot(text!(error.class(), ": ", error.to_string())))
        }
    }
}

/// `run` uses `prog` in the usage text and in the parser's refusals. It returns 0 after the help on
/// `out`, before reading the ledger, and for a contract with zero findings, with the claim on `out`
/// under `--claim`; 1 with the findings on `out`, or on `err` under `--claim`; and 2 for a refused
/// command line, a refusal whose line opens with `validate_contract: ` on `err`, or a failed write
/// or flush of the help.
pub fn run(
    prog: &str,
    args: &[OsString],
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let usage = usage(prog);
    let help = format!("{usage}\n{HELP}");
    let reader = Reader::new(prog, &usage, &help, Prefixes::Select, &OPTIONS);
    let conflicted = conflict(args).and_then(|(at, second, first)| {
        match reader.refuse::<()>(format!(
            "argument {second}: not allowed with argument {first}"
        )) {
            Parsed::Refused { code, text } => Some((at, code, text)),
            Parsed::Help(_) | Parsed::Run(_) => None,
        }
    });
    let lead = format!("{usage}\n{prog}: error: ");
    let late = |text: &str| {
        text.strip_prefix(lead.as_str()).is_some_and(|message| {
            message.starts_with("the following arguments are required")
                || message.starts_with("unrecognized arguments")
        })
    };
    let parsed = reader.parse(args);
    let conflicted = conflicted.filter(|(at, _, _)| {
        !matches!(parsed, Parsed::Help(_)) || !matches!(reader.parse(&args[..*at]), Parsed::Help(_))
    });
    let values = match (parsed, conflicted) {
        (Parsed::Help(text), None) => {
            return match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                Ok(()) => 0,
                Err(_) => 2,
            };
        }
        (Parsed::Refused { text, .. }, Some((_, code, first))) if late(&text) => {
            let _ = err.write_all(first.as_bytes());
            return code;
        }
        (Parsed::Help(_) | Parsed::Run(_), Some((_, code, text)))
        | (Parsed::Refused { code, text }, _) => {
            let _ = err.write_all(text.as_bytes());
            return code;
        }
        (Parsed::Run(values), None) => values,
    };
    let text_of = |name: &str| values.get(name).map(Text::from_os);
    let option = |name: &str| {
        values
            .get(name)
            .filter(|value| value.as_bytes() != b"--")
            .map(Text::from_os)
    };
    let args = Arguments {
        ledger: text_of("ledger"),
        root: option("--root"),
        project: option("--project"),
        receipts: option("--receipts"),
        build: option("--build"),
        freeze_commit: option("--freeze-commit"),
        frozen: option("--frozen"),
    };
    let shows_claim = values.flag("--claim");
    let check_claim = option("--check-claim");
    match checked(args, shows_claim, check_claim, environ, out, err) {
        Ok(code) => code,
        Err(refusal) => {
            let _ = err.write_all(format!("{}\n", refusal.line()).as_bytes());
            2
        }
    }
}

/// # Errors
///
/// `checked` returns the refusals of the argument checks, the ledger's read, the checks, the claim
/// file's read and the writes.
fn checked(
    args: Arguments,
    shows_claim: bool,
    check_claim: Option<Text>,
    environ: &Environ,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, Refusal> {
    let fatal = |words: &str| Err(Refusal::fatal(Text::from(words)));
    if given(&args.freeze_commit).is_some()
        && !(given(&args.root).is_some() && given(&args.project).is_some())
    {
        return fatal(
            "--freeze-commit needs --root and --project: the frozen paths are read from the project file",
        );
    }
    if given(&args.freeze_commit).is_some_and(|commit| {
        !commit
            .to_str()
            .is_some_and(|commit| COMMIT.is_match(commit))
    }) {
        return fatal(
            "--freeze-commit takes the full id of the freeze commit, 40 or 64 hexadecimal digits: a tag, a branch \
             and a short id can each come to name another commit",
        );
    }
    if (shows_claim || given(&check_claim).is_some()) && given(&args.project).is_none() {
        return fatal(
            "a claim needs --project: it prints the differences from production and the trusted base",
        );
    }
    if let Some(receipts) = given(&args.receipts) {
        let directory = match receipts.to_os() {
            Some(name) => ownership::is_dir(Path::new(OsStr::from_bytes(&pure_os(
                name.as_bytes(),
            ))))
            .map_err(|error| Refusal::failed(text!("OSError: ", error.error().to_string())))?,
            None => false,
        };
        if !directory {
            return Err(Refusal::fatal(text!(
                "--receipts must name a directory: ",
                receipts
            )));
        }
    }
    if let Some(root) = given(&args.root) {
        let name = root.to_os().ok_or_else(unencodable)?;
        let root = resolved(Path::new(&name))?;
        for (label, path) in [("the ledger", &args.ledger), ("--project", &args.project)] {
            if let Some(path) = given(path)
                && !inside_root(&root, path)?
            {
                return Err(Refusal::fatal(text!(
                    label,
                    " must be a file inside --root: ",
                    path
                )));
            }
        }
        if let Some(receipts) = given(&args.receipts)
            && !inside_root(&root, receipts)?
        {
            return Err(Refusal::fatal(text!(
                "--receipts must name a directory inside --root, reached through no link that leaves it: ",
                receipts
            )));
        }
    }
    let (doc, _) = load(&args.ledger.clone().unwrap_or_default())?;
    let (mut checker, project) = validate(args, doc, environ)?;
    let project = project.unwrap_or_default();
    if let (true, Some(path)) = (checker.findings().is_empty(), given(&check_claim)) {
        let found = claim_file(path)?;
        if found != claim(&project, checker.doc(), checker.summaries())? {
            let detail = text!(path, " differs from the claim this contract renders");
            checker.add(Some(&Text::from("claim")), "stale-claim", detail);
        }
    }
    if !checker.findings().is_empty() {
        let lines: String = checker
            .findings()
            .iter()
            .map(|line| format!("{line}\n"))
            .collect();
        written(if shows_claim { err } else { out }, lines.as_bytes())?;
        return Ok(1);
    }
    if shows_claim {
        let rendered = claim(&project, checker.doc(), checker.summaries())?;
        let Some(rendered) = rendered.to_os() else {
            return Err(Refusal::failed(Text::from(
                "UnicodeEncodeError: the claim holds a surrogate that UTF-8 does not encode",
            )));
        };
        written(out, rendered.as_bytes())?;
    }
    Ok(0)
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
