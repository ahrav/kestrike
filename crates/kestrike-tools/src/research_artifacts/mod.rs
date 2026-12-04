//! The research-artifact scan judges the tree of one commit, read through Git, by four classes:
//! `benches-path`, `bench-path`, `bench-line` and `profile-output`. [`command`] reads the tool's
//! arguments and calls [`scan`], which returns the exit code.

mod command;
mod rules;

use std::ffi::{CString, OsStr, OsString};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;

pub use command::command;
use rules::{Finding, attribute_lines, findings, tree_paths};

use crate::environ::{Environ, get, set};
use crate::git;
use crate::stream::emit;
use crate::text::strip_str;

pub const TOOL: &str = "scan-research-artifacts";

const HINT: &str = "AGENTS.md states the rule under \"What gets committed\", and \
                    verification/end-to-end-benchmarks.json admits an end-to-end benchmark by name with \
                    its reason";

/// What `git grep` selects; [`attribute_lines`] then judges each selected line.
const ATTRIBUTE_LINES: &str = "^[[:space:]]*#.*(bench|feature)";

/// Why a scan ends with no verdict, and so its exit code.
enum Fault {
    /// Exit 1: Git that cannot start, or a `git grep` record of no form Git writes.
    Uncaught,
    /// Exit 2: a Git command that exits with a status the step does not pass.
    Failed,
}

/// [`scan`] writes `{TOOL}: {text}` and a line feed to `summary`, and returns the exit of `fault` if
/// the write succeeds and 120 if it fails.
struct Unjudged {
    fault: Fault,
    text: String,
}

/// `scan` judges the tree of the commit `head` names and returns 0 for no refusal, 1 for a refusal, 2
/// for a Git command that failed, 1 for Git that cannot start or a `git grep` record of no form Git
/// writes, and 120 for a write that failed. When the tree holds no refusal, `scan` returns 0 without
/// writing. Otherwise it joins the refusal lines, writes them to `refusals`, then writes the summary
/// to `summary`. The line of a scan with no verdict goes to `summary`, and so does the error of a
/// failed write to `refusals`.
///
/// Git starts in [`with_utf8_ctype`] of `environ` and the process's working directory, with
/// `--no-replace-objects`. `head` peels to a commit even when it names a tag. The scan holds the tree's
/// whole listing and the whole output of `git grep` in memory, with no size limit. It judges every tree
/// by the four classes, the same for a tree with or without a manifest or an admissions file.
///
/// The caller catches or ignores SIGXFSZ, so a write past the soft file size limit fails with `EFBIG`
/// and `scan` returns 120.
pub fn scan(
    environ: &Environ,
    head: &OsStr,
    refusals: BorrowedFd<'_>,
    summary: BorrowedFd<'_>,
) -> u8 {
    let (commit, found) = match judged(&with_utf8_ctype(environ), head) {
        Ok(judged) => judged,
        Err(Unjudged { fault, text }) => {
            let code = match fault {
                Fault::Uncaught => 1,
                Fault::Failed => 2,
            };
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

/// `with_utf8_ctype` returns a copy of `environ`. Where `LC_ALL` is unset or empty and the first
/// nonempty value among `LC_CTYPE` and `LANG` is absent, `C`, `POSIX` or a name [`loads`] refuses, the
/// copy sets `LC_CTYPE` to the first of [`UTF8_CTYPES`] that [`loads`] accepts; where none loads, the
/// copy is unchanged. `git grep` reads `[[:space:]]` by the character type of its locale.
fn with_utf8_ctype(environ: &Environ) -> Environ {
    let value = |name| get(environ, name).filter(|value| !value.is_empty());
    let mut given = environ.clone();
    let legacy = value("LC_ALL").is_none()
        && value("LC_CTYPE")
            .or_else(|| value("LANG"))
            .is_none_or(|name| name == "C" || name == "POSIX" || !loads(name));
    if legacy && let Some(utf8) = UTF8_CTYPES.into_iter().find(|name| loads(OsStr::new(name))) {
        set(&mut given, "LC_CTYPE", OsString::from(utf8));
    }
    given
}

/// `with_utf8_ctype` tries these `LC_CTYPE` names in array order and uses the first that loads.
const UTF8_CTYPES: [&str; 3] = ["C.UTF-8", "C.utf8", "UTF-8"];

/// `loads` holds where the C library loads a locale named `name` for its character class. It asks
/// `newlocale` for a handle of its own, so the process's locale and every other thread's stay as they
/// are.
fn loads(name: &OsStr) -> bool {
    let Ok(name) = CString::new(name.as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is a NUL-terminated string that outlives both calls. `newlocale` with a null base
    // reads `name` and returns a new handle or null; it reads and changes no locale of the process. A
    // handle it returns is passed to `freelocale` once, before the block ends, and used for nothing else.
    unsafe {
        let handle = libc::newlocale(libc::LC_CTYPE_MASK, name.as_ptr(), std::ptr::null_mut());
        if handle.is_null() {
            return false;
        }
        libc::freelocale(handle);
    }
    true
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
        &["ls-tree", "-r", "-z", "--full-tree", &commit],
        &[0],
    )?;
    let cdup = read(environ, None, &["rev-parse", "--show-cdup"], &[0])?;
    let top = strip_str(&String::from_utf8_lossy(&cdup)).to_owned();
    let top = (!top.is_empty()).then(|| OsString::from(top));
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
    ];
    let records = read(environ, top.as_deref(), &words, &[0, 1])?;
    let marked = attribute_lines(&records, &commit).map_err(|at| Unjudged {
        fault: Fault::Uncaught,
        text: format!("git grep: the record at byte {at} is of no form Git writes"),
    })?;
    Ok((commit, findings(&tree_paths(&listing), &marked)))
}

/// `read` returns the standard output of `git --no-replace-objects [-C top] <words>` where Git exits
/// with a code in `passing`. Git that cannot start is [`Fault::Uncaught`] with the start's error; any
/// other exit is [`Fault::Failed`] with the command named by `words` and Git's standard error.
fn read<S: AsRef<OsStr>>(
    environ: &Environ,
    top: Option<&OsStr>,
    words: &[S],
    passing: &[i32],
) -> Result<Vec<u8>, Unjudged> {
    let mut args: Vec<OsString> = vec!["--no-replace-objects".into()];
    if let Some(top) = top {
        args.extend(["-C".into(), top.to_os_string()]);
    }
    args.extend(words.iter().map(|word| word.as_ref().to_os_string()));
    let output = git::output(environ, &args).map_err(|error| Unjudged {
        fault: Fault::Uncaught,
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
            fault: Fault::Failed,
            text: git::failed(words, &output.stderr).to_string(),
        })
    }
}
