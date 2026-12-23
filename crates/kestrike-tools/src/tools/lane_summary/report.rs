//! The step summary of a lane: [`report`] prints the lane's heading, its revision and the lines
//! of its judgment from the files of the lane's evidence directory. A lane that was refused, or
//! whose judgment did not run, prints a red heading with the reason and no line of credit.
//!
//! [`Host`] holds what the summary reads beside the evidence: the directory its relative paths
//! start from, the environment and the commands it starts.

use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::checkers;
use super::suites;
use super::values::shown;
use crate::environ::Environ;
use crate::git::Uncommunicated;
use crate::json::{self, Value};
use crate::python::{returncode, truthy};
use crate::text::{Text, newlines, text};
use crate::tools::json_field::document::{Stop, get, members, printing, utf8};
use crate::verify_receipts::bounded_read;

/// How a command the summary started ended.
pub struct Ran {
    /// The exit code, or a signal's number below zero.
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// The surroundings of a summary.
pub struct Host<'h> {
    /// The directory the summary's relative paths start from; the empty path is the working
    /// directory.
    pub top: &'h Path,
    pub env: &'h dyn Fn(&str) -> Option<OsString>,
    /// Starts the command of the given words and waits for it.
    pub run: &'h dyn Fn(&[&OsStr]) -> Result<Ran, Stop>,
}

/// `command` starts `words` in `top` with `environ` as its environment and the null device as its
/// standard input, and returns what [`captured`] returns for the started child. On Linux a `PATH`
/// search skips each entry of `libc::PATH_MAX` bytes or more and tries the remaining entries in
/// order, so a program in another entry starts.
///
/// The caller of `command` upholds [`captured`]'s preconditions: `captured` is the sole waiter of
/// the child from its spawn until `command` returns, and where SIGCHLD is ignored or has
/// `SA_NOCLDWAIT` set, the process defers further child creation until `command` returns.
///
/// # Errors
///
/// `command` returns a refusal for `words` that name no program, for a program that cannot start,
/// and where [`captured`] returns one.
pub fn command(top: &Path, environ: &Environ, words: &[&OsStr]) -> Result<Ran, Stop> {
    let Some((&program, arguments)) = words.split_first() else {
        return Err(Stop::refused("the command names no program"));
    };
    let shown = Path::new(program).display();
    let mut set = |command: &mut Command| {
        command
            .args(arguments)
            .current_dir(top)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    };
    #[cfg(target_os = "linux")]
    let started = crate::process::spawned(
        program,
        environ,
        crate::process::Overlong::Skipped,
        &mut set,
    );
    #[cfg(not(target_os = "linux"))]
    let started = crate::git::spawned(environ, program, &mut set);
    let child = started.map_err(|error| Stop::refused(format!("{shown} cannot start: {error}")))?;
    captured(&shown, child)
}

/// `captured` waits for `child` through `git::communicated` and returns its return code, the exit
/// code or minus the number of the signal that ended it, and both of its streams as text, with
/// `\r\n` and `\r` read as `\n`. `communicated` sets `status` to `None` where the wait failed with
/// `ECHILD`, as under an ignored SIGCHLD, and `captured` reports that child's code as 0.
///
/// From the spawn of `child` until `captured` returns, `captured` is the sole waiter of `child`, and
/// where SIGCHLD is ignored or has `SA_NOCLDWAIT` set, the process defers further child creation
/// until `captured` returns, as `communicated` requires of its caller.
///
/// # Errors
///
/// `captured` refuses each error of `communicated`, a failed poll, read or wait and a refused
/// reservation, and a stream that holds no UTF-8 text.
pub(super) fn captured(shown: &dyn Display, child: Child) -> Result<Ran, Stop> {
    let ended = crate::git::communicated(child).map_err(|fault| match fault {
        Uncommunicated::Io(error) => {
            Stop::refused(format!("{shown}'s output cannot be collected: {error}"))
        }
        Uncommunicated::Memory => {
            Stop::refused(format!("{shown}'s output takes more memory than there is"))
        }
    })?;
    let decoded = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .map(newlines)
            .map_err(|_| Stop::refused(format!("{shown} wrote bytes that are no UTF-8")))
    };
    Ok(Ran {
        code: ended.status.map_or(0, returncode),
        stdout: decoded(ended.stdout)?,
        stderr: decoded(ended.stderr)?,
    })
}

/// What one run of the summary read ahead of its lane's lines.
pub(super) struct Summary<'h> {
    pub(super) host: &'h Host<'h>,
    pub(super) lane: Text,
    pub(super) evidence: PathBuf,
    pub(super) module: Text,
    /// The text of the evidence's `failure.txt` without the white space around it, where the
    /// file stands.
    pub(super) failure: Option<Text>,
    pub(super) revision: Text,
}

pub(super) fn refused(path: &Path, error: &io::Error) -> Stop {
    Stop::refused(format!("{}: {error}", path.display()))
}

/// When [`crate::paths::pure_bytes`] returns `.`, `spelled` returns an empty base so joining a
/// relative name preserves the name's spelling.
pub(super) fn spelled(path: &Path) -> PathBuf {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    let pure = crate::paths::pure_bytes(path.as_os_str().as_bytes());
    if pure == b"." {
        PathBuf::new()
    } else {
        PathBuf::from(OsString::from_vec(pure))
    }
}

impl Summary<'_> {
    /// Whether an entry stands at `name` in the evidence directory, links followed.
    ///
    /// # Errors
    ///
    /// `exists` refuses a status the system denies for another reason than an absent entry.
    pub(super) fn exists(&self, name: &str) -> Result<bool, Stop> {
        let path = self.evidence.join(name);
        match fs::metadata(&path) {
            Ok(_) => Ok(true),
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(refused(&path, &error)),
        }
    }

    /// The text of the evidence file `name` as UTF-8, with `\r\n` and a lone `\r` read as `\n`.
    ///
    /// # Errors
    ///
    /// `read` refuses a file that cannot be read or is no UTF-8.
    pub(super) fn read(&self, name: &str) -> Result<String, Stop> {
        read_text(&self.evidence.join(name))
    }

    /// `load` returns `Ok(Some(value))` for the evidence file `name` when parsing yields a
    /// non-null JSON value. Read errors, invalid UTF-8, malformed JSON, and top-level `null`
    /// yield `Ok(None)`.
    ///
    /// # Errors
    ///
    /// `load` refuses a document nested past the reader's depth.
    pub(super) fn load(&self, name: &str) -> Result<Option<Value>, Stop> {
        let Ok(text) = self.read(name) else {
            return Ok(None);
        };
        match json::parse(&text) {
            Ok(Value::Null) => Ok(None),
            Ok(value) => Ok(Some(value)),
            Err(error) if error.reason() == json::DEPTH_REASON => {
                Err(Stop::refused(format!("{name}: {error}")))
            }
            Err(_) => Ok(None),
        }
    }

    /// The failure where it holds a character.
    pub(super) fn failed(&self) -> Option<&Text> {
        self.failure.as_ref().filter(|failure| !failure.is_empty())
    }

    /// The reason of a red heading: the failure, else the `reason` of `result` where that is
    /// true, else `otherwise`.
    ///
    /// # Errors
    ///
    /// `reason` refuses a `result` that is true and no object.
    pub(super) fn reason(&self, result: Option<&Value>, otherwise: &str) -> Result<Text, Stop> {
        if let Some(failure) = self.failed() {
            return Ok(failure.clone());
        }
        let stated = match result.filter(|result| truthy(result)) {
            Some(result) => get(result, "reason")?.filter(|reason| truthy(reason)),
            None => None,
        };
        Ok(stated.map_or_else(|| Text::from(otherwise), |reason| shown(Some(reason))))
    }

    /// The lines of the evidence's `pins.txt` without the white space behind them, where the
    /// file stands.
    ///
    /// # Errors
    ///
    /// `pins` refuses what [`Summary::exists`] and [`Summary::read`] refuse.
    pub(super) fn pins(&self, out: &mut String) -> Result<(), Stop> {
        if self.exists("pins.txt")? {
            let pins = Text::from(self.read("pins.txt")?.as_str());
            line(out, &rstrip(&pins))?;
        }
        Ok(())
    }

    /// Whether the judged `result` earns the lane's credited heading: no failure stands and the
    /// result is an object whose `credited` is true.
    ///
    /// # Errors
    ///
    /// `credited` refuses a result that is no object, where no failure stands.
    pub(super) fn credited(&self, result: Option<&Value>) -> Result<bool, Stop> {
        if self.failed().is_some() {
            return Ok(false);
        }
        match result {
            Some(result) => Ok(get(result, "credited")?.is_some_and(truthy)),
            None => Ok(false),
        }
    }
}

/// [`failure`] refuses a `failure.txt` of more than `FAILURE_LIMIT` bytes.
const FAILURE_LIMIT: u64 = 1 << 16;

/// `vacant` uses the open error and subsequent metadata lookups to distinguish a missing entry
/// from a missing evidence directory.
pub(super) fn vacant(evidence: &Path, path: &Path, error: &io::Error) -> bool {
    let directory = if evidence.as_os_str().is_empty() {
        Path::new(".")
    } else {
        evidence
    };
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
        && fs::symlink_metadata(path)
            .is_err_and(|lookup| lookup.raw_os_error() == Some(libc::ENOENT))
        && fs::metadata(directory).is_ok_and(|status| status.is_dir())
}

/// `failure` returns the trimmed text of `evidence/failure.txt`. It returns `None` when the open
/// fails and [`vacant`] returns true for the open's error. The open fails on a symbolic link at
/// the name, returns at once for a FIFO and keeps a terminal from becoming the process's
/// controlling terminal. [`bounded_read`] verifies that the opened file is regular before
/// reading any bytes.
///
/// # Errors
///
/// `failure` reports with the path every other open error, an opened file that fails the
/// regular-file check, a file larger than [`FAILURE_LIMIT`] bytes, and invalid UTF-8.
fn failure(evidence: &Path) -> Result<Option<Text>, Stop> {
    let path = evidence.join("failure.txt");
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if vacant(evidence, &path, &error) => return Ok(None),
        Err(error) => return Err(refused(&path, &error)),
    };
    let bytes = bounded_read(file, FAILURE_LIMIT)
        .map_err(|unread| Stop::refused(format!("{}: {unread}", path.display())))?;
    let text = String::from_utf8(bytes)
        .map(newlines)
        .map_err(|_| Stop::refused(format!("{}: bytes that are no UTF-8", path.display())))?;
    Ok(Some(Text::from(text).strip()))
}

/// The text of the file at `path` as UTF-8, with `\r\n` and a lone `\r` read as `\n`.
///
/// # Errors
///
/// `read_text` refuses a file that cannot be read or is no UTF-8.
pub(super) fn read_text(path: &Path) -> Result<String, Stop> {
    let bytes = fs::read(path).map_err(|error| refused(path, &error))?;
    String::from_utf8(bytes)
        .map(newlines)
        .map_err(|_| Stop::refused(format!("{}: bytes that are no UTF-8", path.display())))
}

/// The text of the file at `path` as UTF-8 with each ill-formed sequence replaced, and with
/// `\r\n` and a lone `\r` read as `\n`.
///
/// # Errors
///
/// `read_replaced` refuses a file that cannot be read.
pub(super) fn read_replaced(path: &Path) -> Result<String, Stop> {
    crate::genmc::input::read_replaced(path).map_err(|error| refused(path, &error))
}

/// `text` without the white space at its end, as Python's `str.rstrip()` leaves it.
pub(super) fn rstrip(text: &Text) -> Text {
    let codes: Vec<u32> = text.code_points().collect();
    let kept = codes
        .iter()
        .rposition(|&code| !crate::text::is_space(code))
        .map_or(0, |last| last + 1);
    Text::from_code_points(codes[..kept].iter().copied()).expect("code points of a text")
}

/// Appends `text` and a line feed to `out`, as one `print` writes them.
///
/// # Errors
///
/// `line` refuses a text that holds a lone surrogate.
pub(super) fn line(out: &mut String, text: &Text) -> Result<(), Stop> {
    out.push_str(&utf8(text)?);
    out.push('\n');
    Ok(())
}

/// The standard output of the summary of `lane` over the evidence directory `evidence`, with
/// `module` as the lane's profile or module.
///
/// # Errors
///
/// `report` ends with exit 1 behind a red heading where the declared inventory cannot be read,
/// and refuses, behind the lines it has printed, a file or a document of another form than the
/// lane's lines read.
pub fn report(
    host: &Host<'_>,
    lane: &Text,
    evidence: &OsStr,
    module: &Text,
) -> Result<String, Stop> {
    let evidence = host.top.join(spelled(Path::new(evidence)));
    let mut summary = Summary {
        host,
        lane: lane.clone(),
        evidence,
        module: module.clone(),
        failure: None,
        revision: Text::new(),
    };
    summary.failure = failure(&summary.evidence)?;
    let git = (host.run)(&[
        OsStr::new("git"),
        OsStr::new("rev-parse"),
        OsStr::new("HEAD"),
    ])?;
    let revision = Text::from(git.stdout.as_str()).strip();
    summary.revision = if revision.is_empty() {
        Text::from("unknown")
    } else {
        revision
    };
    printing(|out| {
        if checkers::summarized(&summary, out)? {
            return Ok(());
        }
        suites::summarized(&summary, out)
    })
}

/// The `### <title>: red` heading with the revision and `rest` behind `- `.
pub(super) fn red(summary: &Summary<'_>, title: &Text, rest: &Text) -> Text {
    text!(
        "### ",
        title,
        ": red\n- revision ",
        summary.revision,
        "\n- ",
        rest
    )
}

/// `value[key]` as a formatted line shows it.
///
/// # Errors
///
/// `at` refuses a value without the member.
pub(super) fn at(value: &Value, key: &str) -> Result<Text, Stop> {
    Ok(shown(Some(members(value, &[key])?)))
}
