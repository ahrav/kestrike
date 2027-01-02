//! The step summary of a lane: [`report`] prints the lane's heading, its revision and the lines
//! of its judgment from the files of the lane's evidence directory. A lane that was refused, or
//! whose judgment did not run, prints a red heading with the reason and no line of credit.
//!
//! [`Host`] holds what the summary reads beside the evidence: the directory its relative paths
//! start from, the environment and the commands it starts.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use super::checkers;
use super::suites;
use super::values::shown;
use crate::environ::Environ;
use crate::git::{Uncommunicated, is_object_id};
use crate::json::{self, Value};
use crate::python::{returncode, truthy};
use crate::text::{Text, newlines, text};
use crate::tools::json_field::document::{Stop, get, members, printing, utf8};
use crate::verify_receipts::walk;
use crate::verify_receipts::{Link, READ_LIMIT, Unread, bounded_read, open_named, open_nowait};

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
    /// The commit of the checkout that prints the summary. Where the run recorded none of its own, the
    /// line says so, and that the commit is this checkout's or is not known.
    pub(super) revision: Text,
    withheld: Cell<bool>,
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

impl<'h> Summary<'h> {
    pub(super) fn new(
        host: &'h Host<'h>,
        lane: &Text,
        evidence: PathBuf,
        module: &Text,
        failure: Option<Text>,
    ) -> Self {
        Self {
            host,
            lane: lane.clone(),
            evidence,
            module: module.clone(),
            failure,
            revision: Text::new(),
            withheld: Cell::new(false),
        }
    }

    fn refusal(&self, unopened: &Unopened, path: &Path) -> Stop {
        if unopened.withheld() {
            self.withheld.set(true);
        }
        unopened.stop(path)
    }

    /// `record` returns the bytes of the evidence file `name`, or `None` when [`recorded`]
    /// classifies the name as vacant.
    pub(super) fn record(&self, name: &str) -> Result<Option<Vec<u8>>, Stop> {
        recorded(&self.evidence, name, READ_LIMIT)
            .map_err(|unopened| self.refusal(&unopened, &self.evidence.join(name)))
    }

    pub(super) fn read(&self, name: &str) -> Result<Option<String>, Stop> {
        let Some(bytes) = self.record(name)? else {
            return Ok(None);
        };
        let path = self.evidence.join(name);
        String::from_utf8(bytes)
            .map(|text| Some(newlines(text)))
            .map_err(|_| Stop::refused(format!("{}: bytes that are no UTF-8", path.display())))
    }

    pub(super) fn load(&self, name: &str) -> Result<Option<Value>, Stop> {
        let path = self.evidence.join(name);
        let text = match opened(&path, Link::Refused, READ_LIMIT) {
            Ok(bytes) => String::from_utf8(bytes).map(newlines).ok(),
            Err(unopened) if unopened.withheld() => return Err(self.refusal(&unopened, &path)),
            Err(Unopened::Open(_)) if special(&path) => {
                self.withheld.set(true);
                let path = path.display();
                return Err(Stop::refused(format!("{path}: it is no regular file")));
            }
            Err(_) => None,
        };
        let Some(text) = text else {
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

    pub(super) fn source(&self, path: &Path) -> Result<String, Stop> {
        let bytes =
            opened(path, Link::Followed, READ_LIMIT).map_err(|unopened| match unopened {
                Unopened::Open(_) => unopened.stop(path),
                Unopened::Read(_) => self.refusal(&unopened, path),
            })?;
        String::from_utf8(bytes)
            .map(newlines)
            .map_err(|_| Stop::refused(format!("{}: bytes that are no UTF-8", path.display())))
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

    /// `ran_on` returns the commit that the lane recorded of its run, or `None` where it recorded
    /// none: the line of `commit.txt`, which a lane writes ahead of its first build in a checkout at
    /// one commit, as [`escaped`] gives it. The lane `quint` writes no such file, and its judge's
    /// receipt states the revision that the run's results name. A receipt without that member, or with
    /// `null` there, records none.
    ///
    /// # Errors
    ///
    /// `ran_on` refuses a receipt whose revision is another value than a whole object name.
    fn ran_on(&self) -> Result<Option<Text>, Stop> {
        if self.lane == "quint" {
            let receipt = self.load("receipt.json")?;
            let stated = match receipt.as_ref().filter(|receipt| truthy(receipt)) {
                Some(receipt) => get(receipt, "revision")?,
                None => None,
            };
            return match stated {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(name)) if name.to_str().is_some_and(is_object_id) => {
                    Ok(Some(name.clone()))
                }
                Some(_) => Err(Stop::refused(
                    "receipt.json: its revision is no whole object name",
                )),
            };
        }
        Ok(self
            .record("commit.txt")?
            .map(|record| escaped(record.strip_suffix(b"\n").unwrap_or(&record))))
    }

    /// The lines of the evidence's `pins.txt` without the white space behind them, where the
    /// file stands.
    pub(super) fn pins(&self, out: &mut String) -> Result<(), Stop> {
        if let Some(pins) = self.read("pins.txt")? {
            line(out, &rstrip(&Text::from(pins.as_str())))?;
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

/// `escaped` returns at most the first 80 bytes of `name` with its escapes, so a name that the evidence
/// states adds no line to the summary.
pub(super) fn escaped(name: &[u8]) -> Text {
    Text::from(name[..name.len().min(80)].escape_ascii().to_string())
}

/// [`failure`] returns at most `REASON_LIMIT` bytes of the reason in `failure.txt`, with a mark
/// behind a reason it cut.
const REASON_LIMIT: usize = 1 << 16;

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

enum Unopened {
    Open(io::Error),
    Read(Unread),
}

impl Unopened {
    fn withheld(&self) -> bool {
        match self {
            Self::Open(error) => error.raw_os_error() == Some(libc::ELOOP),
            Self::Read(unread) => matches!(unread, Unread::Refused(_) | Unread::NoRoom(_)),
        }
    }

    fn stop(&self, path: &Path) -> Stop {
        match self {
            Self::Open(error) => refused(path, error),
            Self::Read(unread) => Stop::refused(format!("{}: {unread}", path.display())),
        }
    }
}

fn opened(path: &Path, link: Link, limit: u64) -> Result<Vec<u8>, Unopened> {
    let file = open_nowait(path, link).map_err(Unopened::Open)?;
    bounded_read(file, limit).map_err(Unopened::Read)
}

fn special(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|status| !status.is_file() && !status.is_dir())
}

fn recorded(evidence: &Path, name: &str, limit: u64) -> Result<Option<Vec<u8>>, Unopened> {
    let path = evidence.join(name);
    match opened(&path, Link::Refused, limit) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Unopened::Open(error)) if vacant(evidence, &path, &error) => Ok(None),
        Err(unopened) => Err(unopened),
    }
}

fn failure(evidence: &Path) -> Result<Option<Text>, Stop> {
    let path = evidence.join("failure.txt");
    let file = match open_named(evidence, "failure.txt") {
        Ok(file) => file,
        Err(unopened) => {
            let error = match unopened {
                walk::Unopened::Linked(_) => io::Error::from_raw_os_error(libc::ELOOP),
                walk::Unopened::Unnamed => io::Error::from(io::ErrorKind::InvalidInput),
                walk::Unopened::System(error)
                | walk::Unopened::Status(error)
                | walk::Unopened::Reopened(error) => error,
            };
            if vacant(evidence, &path, &error) {
                return Ok(None);
            }
            return Err(Unopened::Open(error).stop(&path));
        }
    };
    let mut bytes =
        bounded_read(file, READ_LIMIT).map_err(|unread| Unopened::Read(unread).stop(&path))?;
    let held = bytes.len();
    if held > REASON_LIMIT {
        let mut end = REASON_LIMIT;
        while end > 0 && bytes[end] & 0xC0 == 0x80 {
            end -= 1;
        }
        bytes.truncate(end);
    }
    let text = String::from_utf8(bytes)
        .map(newlines)
        .map_err(|_| Stop::refused(format!("{}: bytes that are no UTF-8", path.display())))?;
    let reason = Text::from(text).strip();
    if held <= REASON_LIMIT {
        return Ok(Some(reason));
    }
    let mark = format!(
        " [the reason is cut here: failure.txt holds {held} bytes, and the summary prints at most \
         its first {REASON_LIMIT}]"
    );
    Ok(Some(text!(reason, mark.as_str())))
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
/// `module` as the lane's profile or module. A run that recorded another commit than that of the
/// checkout in the host's directory gets a red heading, both commits and no word of its result: the
/// descriptions that a lane's lines give are those of the checkout.
///
/// # Errors
///
/// `report` ends with exit 1 behind a red heading where the run recorded another commit and where
/// the declared inventory cannot be read,
/// and refuses, behind the lines it has printed, a file or a document of another form than the
/// lane's lines read.
pub fn report(
    host: &Host<'_>,
    lane: &Text,
    evidence: &OsStr,
    module: &Text,
) -> Result<String, Stop> {
    let evidence = host.top.join(spelled(Path::new(evidence)));
    let failure = failure(&evidence)?;
    let mut summary = Summary::new(host, lane, evidence, module, failure);
    let git = (host.run)(&[
        OsStr::new("git"),
        OsStr::new("rev-parse"),
        OsStr::new("HEAD"),
    ])?;
    let own = Some(Text::from(git.stdout.as_str()).strip())
        .filter(|commit| git.code == 0 && !commit.is_empty());
    let ran_on = summary.ran_on()?;
    summary.revision = match (&own, &ran_on) {
        (Some(own), Some(_)) => own.clone(),
        (Some(own), None) => text!(own, " is this checkout's commit: the run recorded none"),
        (None, _) => Text::from(
            "unknown: the run recorded no commit, and this checkout's commit is not known",
        ),
    };
    let printed = printing(|out| {
        if let Some(commit) = ran_on.filter(|commit| Some(commit) != own.as_ref()) {
            let heading = text!("### ", summary.lane, ": red\n- revision ", commit);
            let here = match &own {
                Some(own) => text!("this checkout stands at ", own),
                None => Text::from("this checkout's commit is not known"),
            };
            let reason = "\n- reason: the run recorded that commit, and ";
            let advice = "; print the summary from a checkout of the run's commit";
            line(out, &text!(heading, reason, here, advice))?;
            return Err(Stop::exit(1, ""));
        }
        if checkers::summarized(&summary, out)? {
            return Ok(());
        }
        suites::summarized(&summary, out)
    });
    printed.map_err(|stop| {
        if summary.withheld.get() {
            stop.after(String::new())
        } else {
            stop
        }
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
