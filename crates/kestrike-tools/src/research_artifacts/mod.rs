//! The research-artifact scan judges the tree of one commit, read through Git, by four classes:
//! `benches-path`, `bench-path`, `bench-line` and `profile-output`. [`command`] reads the tool's
//! arguments and calls [`scan`], which returns the exit code.

mod command;
mod rules;

use std::ffi::{OsStr, OsString};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;

pub use command::command;
pub use rules::{Finding, attribute_lines, findings, tree_paths};

use crate::environ::Environ;
use crate::git::{self, GitError};
use crate::stream::emit;
use crate::text::{Text, strip_str};

pub const TOOL: &str = "scan-research-artifacts";

const HINT: &str = "AGENTS.md states the rule under \"What gets committed\", and \
                    verification/end-to-end-benchmarks.json admits an end-to-end benchmark by name with \
                    its reason";

/// What `git grep` selects; [`attribute_lines`] then judges each selected line.
const ATTRIBUTE_LINES: &str = "^[[:space:]]*#.*(bench|feature)";

/// [`scan`] writes `{TOOL}: {text}` and a line feed to `summary`. It returns `code` if the write
/// succeeds and 120 if the write fails.
struct Unjudged {
    code: u8,
    text: String,
}

/// `scan` judges the tree of the commit `head` names and returns 0 for no refusal, 1 for a refusal, 2
/// for a Git command that failed, 1 for Git that cannot start or a `git grep` record of no form Git
/// writes, and 120 for a write that failed. It writes every `refuses` line in one write to
/// `refusals`, then the summary to `summary`. The line of a scan with no verdict goes to `summary`, and
/// so does the error of a failed write to `refusals`.
///
/// Git starts in `environ` and the process's working directory, with `--no-replace-objects`. `head`
/// peels to a commit even when it names a tag. The scan holds the tree's whole listing and the whole
/// output of `git grep` in memory, with no size limit. It judges every tree by the four classes, the
/// same for a tree with or without a manifest or an admissions file.
///
/// The caller catches or ignores SIGXFSZ, so a write past the soft file size limit fails with `EFBIG`
/// and `scan` returns 120.
pub fn scan(
    environ: &Environ,
    head: &OsStr,
    refusals: BorrowedFd<'_>,
    summary: BorrowedFd<'_>,
) -> u8 {
    let (commit, found) = match judged(environ, head) {
        Ok(judged) => judged,
        Err(Unjudged { code, text }) => {
            return emit(summary, &format!("{TOOL}: {text}\n")).map_or(120, |()| code);
        }
    };
    if found.is_empty() {
        return 0;
    }
    let lines: String = found.iter().map(Finding::line).collect();
    if let Err(error) = emit(refusals, &lines) {
        let _ = emit(summary, &format!("{TOOL}: the refusal lines: {error}\n"));
        return 120;
    }
    let short: String = commit.chars().take(12).collect();
    let line = format!("{TOOL}: {short} holds {} refused; {HINT}\n", found.len());
    emit(summary, &line).map_or(120, |()| 1)
}

fn judged(environ: &Environ, head: &OsStr) -> Result<(String, Vec<Finding>), Unjudged> {
    let mut revision = head.to_os_string();
    revision.push("^{commit}");
    let words = [
        OsStr::new("rev-parse"),
        OsStr::new("--verify"),
        OsStr::new("--end-of-options"),
        &revision,
    ];
    let named = read(environ, None, &words, &[0])?;
    let commit = strip_str(&String::from_utf8_lossy(&named)).to_owned();
    let listing = read(
        environ,
        None,
        &["ls-tree", "-r", "-z", "--full-tree", &commit].map(OsStr::new),
        &[0],
    )?;
    let cdup = read(
        environ,
        None,
        &[OsStr::new("rev-parse"), OsStr::new("--show-cdup")],
        &[0],
    )?;
    let top = Text::from_os(OsStr::from_bytes(&cdup)).strip();
    let top = (!top.is_empty()).then(|| top.to_os().expect("a decoded path encodes again"));
    let words = [
        "grep",
        "--no-color",
        "--no-column",
        "--text",
        "-z",
        "-n",
        "-E",
        "-e",
        ATTRIBUTE_LINES,
        &commit,
    ]
    .map(OsStr::new);
    let records = read(environ, top.as_deref(), &words, &[0, 1])?;
    let marked = attribute_lines(&records, &commit).map_err(|at| Unjudged {
        code: 1,
        text: format!("git grep: the record at byte {at} is of no form Git writes"),
    })?;
    Ok((commit, findings(&tree_paths(&listing), &marked)))
}

/// `read` returns the standard output of `git --no-replace-objects [-C top] <words>` where Git exits
/// with a code in `passing`. Git that cannot start is code 1 with the start's error; any other exit is
/// code 2 with the command named by `words` and Git's standard error.
fn read(
    environ: &Environ,
    top: Option<&OsStr>,
    words: &[&OsStr],
    passing: &[i32],
) -> Result<Vec<u8>, Unjudged> {
    let mut args: Vec<OsString> = vec!["--no-replace-objects".into()];
    if let Some(top) = top {
        args.extend(["-C".into(), top.to_os_string()]);
    }
    args.extend(words.iter().map(|&word| word.to_os_string()));
    let output = git::output(environ, &args).map_err(|error: GitError| Unjudged {
        code: 1,
        text: error.to_string(),
    })?;
    if output
        .status
        .code()
        .is_some_and(|code| passing.contains(&code))
    {
        Ok(output.stdout)
    } else {
        Err(Unjudged {
            code: 2,
            text: git::failed(words, &output.stderr).to_string(),
        })
    }
}
