//! The validator checks its arguments and runs the contract checks in order. It writes findings, a
//! claim, or a refusal and returns the corresponding exit status.

use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::chaos_contract::project::{claim, resolved};
use crate::chaos_contract::reads::{Refusal, load, read_text};
use crate::chaos_contract::{Arguments, Checker};
use crate::classes::compiled;
use crate::environ::Environ;
use crate::json::{Object, Text};
use crate::ownership;
use crate::text::text;

static COMMIT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A(?:[0-9a-f]{40}|[0-9a-f]{64})\n?\z"));

const OPTIONS: [Opt; 10] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--root"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--project"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--receipts"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--build"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--freeze-commit"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--frozen"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
    Opt {
        names: &["--claim"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--check-claim"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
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

/// `conflict` names the second option of an [`EXCLUSIVE`] pair, in command-line order, and the first.
fn conflict(args: &[OsString]) -> Option<(&'static str, &'static str)> {
    let mut seen: Vec<&'static str> = Vec::new();
    let mut words = args.iter();
    while let Some(word) = words.next() {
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
            return Some((name, first));
        }
        seen.push(name);
        if !attached && !matches!(name, "--claim" | "--help") {
            words.next();
        }
    }
    None
}

fn given(value: &Option<Text>) -> bool {
    value.as_ref().is_some_and(|value| !value.is_empty())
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
    let project = if given(&checker.args.project) {
        Some(checker.project()?)
    } else {
        None
    };
    if given(&checker.args.receipts) {
        checker.receipts()?;
    }
    if given(&checker.args.frozen) || given(&checker.args.freeze_commit) {
        checker.freeze(environ)?;
    }
    Ok((checker, project))
}

fn written(stream: &mut dyn Write, text: &str) -> Result<(), Refusal> {
    stream
        .write_all(text.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|error| Refusal::failed(text!("OSError: ", error.to_string())))
}

fn inside_root(root: &Path, path: &Text) -> Result<bool, Refusal> {
    let Some(name) = path.to_os() else {
        return Err(Refusal::failed(Text::from(
            "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
        )));
    };
    let found = resolved(Path::new(&name))?;
    Ok(found != root && found.starts_with(root))
}

/// `run` uses `prog` in usage text and diagnostics and returns these exit codes: 0 for a contract
/// without findings, 1 with its findings on standard output, or on standard error under `--claim`, and
/// 2 for a refused command line or a refusal, whose line goes to standard error.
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
    let conflicted = conflict(args).map(|(second, first)| {
        reader.refuse::<()>(format!(
            "argument {second}: not allowed with argument {first}"
        ))
    });
    let late = |text: &str| {
        text.contains(": error: the following arguments are required")
            || text.contains(": error: unrecognized arguments")
    };
    let values = match (reader.parse(args), conflicted) {
        (Parsed::Help(text), _) => {
            return if out.write_all(text.as_bytes()).is_ok() {
                0
            } else {
                2
            };
        }
        (Parsed::Refused { text, .. }, Some(Parsed::Refused { code, text: first }))
            if late(&text) =>
        {
            let _ = err.write_all(first.as_bytes());
            return code;
        }
        (Parsed::Run(_), Some(Parsed::Refused { code, text }))
        | (Parsed::Refused { code, text }, _) => {
            let _ = err.write_all(text.as_bytes());
            return code;
        }
        (Parsed::Run(values), _) => values,
    };
    let text_of = |name: &str| values.get(name).map(Text::from_os);
    let args = Arguments {
        ledger: text_of("ledger"),
        root: text_of("--root"),
        project: text_of("--project"),
        receipts: text_of("--receipts"),
        build: text_of("--build"),
        freeze_commit: text_of("--freeze-commit"),
        frozen: text_of("--frozen"),
    };
    let shows_claim = values.flag("--claim");
    let check_claim = text_of("--check-claim");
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
    if given(&args.freeze_commit) && !(given(&args.root) && given(&args.project)) {
        return fatal(
            "--freeze-commit needs --root and --project: the frozen paths are read from the project file",
        );
    }
    let commit = args.freeze_commit.clone().unwrap_or_default();
    if given(&args.freeze_commit)
        && !commit
            .to_str()
            .is_some_and(|commit| COMMIT.is_match(commit))
    {
        return fatal(
            "--freeze-commit takes the full id of the freeze commit, 40 or 64 hexadecimal digits: a tag, a branch \
             and a short id can each come to name another commit",
        );
    }
    if (shows_claim || given(&check_claim)) && !given(&args.project) {
        return fatal(
            "a claim needs --project: it prints the differences from production and the trusted base",
        );
    }
    if let Some(receipts) = args
        .receipts
        .as_ref()
        .filter(|receipts| !receipts.is_empty())
    {
        let directory = match receipts.to_os() {
            Some(name) => ownership::is_dir(Path::new(&name))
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
    if let Some(root) = args.root.as_ref().filter(|root| !root.is_empty()) {
        let Some(name) = root.to_os() else {
            return Err(Refusal::failed(Text::from(
                "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
            )));
        };
        let root = resolved(Path::new(&name))?;
        for (label, path) in [("the ledger", &args.ledger), ("--project", &args.project)] {
            if let Some(path) = path.as_ref().filter(|path| !path.is_empty())
                && !inside_root(&root, path)?
            {
                return Err(Refusal::fatal(text!(
                    label,
                    " must be a file inside --root: ",
                    path
                )));
            }
        }
        if let Some(receipts) = args
            .receipts
            .as_ref()
            .filter(|receipts| !receipts.is_empty())
            && !inside_root(&root, receipts)?
        {
            return Err(Refusal::fatal(text!(
                "--receipts must name a directory inside --root, reached through no link that leaves it: ",
                receipts
            )));
        }
    }
    let (doc, _) = load(&args.ledger.clone().unwrap_or_default())?;
    let (mut checker, project) = validate(args, doc.clone(), environ)?;
    let project = project.unwrap_or_default();
    if let (true, Some(path)) = (
        checker.findings().is_empty(),
        check_claim.as_ref().filter(|path| !path.is_empty()),
    ) {
        let found = read_text(path)?
            .replace(&Text::from("\r\n"), &Text::from("\n"))
            .replace(&Text::from("\r"), &Text::from("\n"));
        if found != claim(&project, &doc, checker.summaries())? {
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
        written(if shows_claim { err } else { out }, &lines)?;
        return Ok(1);
    }
    if shows_claim {
        let rendered = claim(&project, &doc, checker.summaries())?;
        let Some(rendered) = rendered.to_str() else {
            return Err(Refusal::failed(Text::from(
                "UnicodeEncodeError: the claim holds a surrogate that UTF-8 does not encode",
            )));
        };
        written(out, rendered)?;
    }
    Ok(0)
}

#[cfg(test)]
#[path = "entry_tests.rs"]
mod tests;
