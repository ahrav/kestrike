//! The one child of a root and the exchange of requests and answers with it, in turn.
//!
//! The module writes a request whole while it reads the child's answer, by one poll of both pipes, so
//! neither side waits on a write the other cannot take. It reads one answer a request and refuses
//! answer bytes that arrive before its request is whole, bytes after an answer's line, and an answer
//! whose number is another request's. After every way the child fails, the module asks nothing more
//! and the child is reaped: SIGKILL goes to it only while the module holds it unreaped. The module
//! installs no signal handler and sets no limit on a call; where a signal ends the calling process,
//! the child reads the end of its input and its loop ends.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::answer::{
    Definitions, Failed, Half, Refused, Reply, Row, Source, fields, list, members, raised, reply,
    string, strings,
};
use super::question::QUESTION;
use crate::json::{Object, Value};
use crate::process::exited_within;
use crate::text::{Text, text};

/// The program the module starts, found on the `PATH` of the environment its caller gives.
const PYTHON: &str = "python3";

/// The grace on the monotonic clock from a read that finds the answers at their end, or from a failed
/// write of a request, within which the child ends on its own; one that still runs then gets SIGKILL.
pub const ENDING: Duration = Duration::from_secs(5);

/// The bytes a read of the answers takes at most.
const CHUNK: usize = 1 << 16;

const RUNNER: &str = "tla/check.py";
const JUDGE: &str = "scripts/judge-verus.py";
const SHAPE: &str = "an answer of `python3` has another shape than its request reads";
const NUMBER: &str = "an answer of `python3` has another number than its request's";
const EARLY: &str = "`python3` answered before its request was whole";
const PAST: &str = "`python3` wrote more than one answer to a request";
const CLOSED: &str = "`python3` closed its answers before an answer was whole";

/// The sentence for a way the child itself failed. The handle that returned it asks nothing more and
/// returns the same sentence for each later request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure(pub Text);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// The outcome of a start whose child gave the load's answer.
#[derive(Debug)]
pub enum Started {
    /// Both files loaded; the handle asks the child.
    Loaded(Links),
    /// The load of `file`, `tla/check.py` or `scripts/judge-verus.py`, raised an `Exception` or a
    /// `SystemExit` whose `str(error)` is `error`. The child has exited 0 and is reaped.
    Refused { file: &'static str, error: Text },
}

/// The handle of one child. Dropping it without [`Links::close`] sends SIGKILL to a child it still
/// holds and reaps it.
#[derive(Debug)]
pub struct Links {
    child: Option<Child>,
    input: Option<ChildStdin>,
    answers: Option<ChildStdout>,
    asked: u64,
    spent: Option<Failure>,
}

/// How an exchange ended without an answer's line.
enum Broke {
    /// The answers reached their end; the grace runs from the instant given.
    Closed(Instant),
    /// Any other failure, with its sentence.
    Other(Text),
}

/// `start` starts `python3 -I -B -c <question> <root>` with `env` as its whole environment, its
/// standard input and output pipes of the module's and its standard error the descriptor `errors`,
/// and reads the load's answer. `root` is the caller's resolved root.
///
/// # Errors
///
/// SIGCHLD is ignored or carries `SA_NOCLDWAIT`, under which the kernel reaps the child and its id
/// could name another process; the child cannot be started, or fails before the load's answer is whole and well formed; after a
/// failed load, the child exits other than 0, and the sentence names the file and its error too.
pub fn start(
    root: &Path,
    env: &[(OsString, OsString)],
    errors: OwnedFd,
) -> Result<Started, Failure> {
    crate::process::refuse_ignored_sigchld()
        .map_err(|reason| Failure(text!("`python3` is not started: ", reason)))?;
    let mut command = Command::new(PYTHON);
    command
        .args(["-I", "-B", "-c", QUESTION])
        .arg(root)
        .env_clear();
    crate::environ::give(&mut command, env);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(errors)
        .spawn()
        .map_err(|error| Failure(text!("`python3` cannot be started: ", error.to_string())))?;
    let mut links = Links {
        input: child.stdin.take(),
        answers: child.stdout.take(),
        child: Some(child),
        asked: 0,
        spent: None,
    };
    let failed = match links.exchange(&[])? {
        Reply::Ok(Value::Null) => return Ok(Started::Loaded(links)),
        Reply::Failed(failed, None) => failed,
        Reply::Ok(_) | Reply::Failed(..) => return Err(links.spend(text!(SHAPE))),
    };
    let refused = match fields(&failed, ["file", "text"]) {
        Some([Value::String(file), Value::String(error)]) => [RUNNER, JUDGE]
            .into_iter()
            .find(|name| file == name)
            .map(|file| (file, error.clone())),
        _ => None,
    };
    let Some((file, error)) = refused else {
        return Err(links.spend(text!(SHAPE)));
    };
    match links.close() {
        Ok(()) => Ok(Started::Refused { file, error }),
        Err(Failure(after)) => Err(Failure(text!(
            "the load of ",
            file,
            " raised: ",
            error,
            "; ",
            after
        ))),
    }
}

impl Links {
    /// `definitions` asks the runner's `definitions` for the model `text` and reads the runner's
    /// `IDENTIFIER` in the same step; later [`Links::identifiers`] requests use that pattern where the
    /// step gave a value, and no pattern after a step that failed.
    ///
    /// # Errors
    ///
    /// The child fails, as [`Failure`] states.
    pub fn definitions(&mut self, text: &Text) -> Result<Result<Definitions, Failed>, Failure> {
        let reply = self.ask("definitions", vec![("text", Value::String(text.clone()))])?;
        self.answered(reply, |value| {
            let [names, next] = members(value, ["names", "next"])?;
            let next = match next {
                Value::Null => None,
                next => Some(string(next)?),
            };
            Some(Definitions {
                names: strings(names)?,
                next,
            })
        })
    }

    /// `identifiers` gives, for each of `texts` in turn, the names that `findall` of the pattern of the
    /// last [`Links::definitions`] finds in it; the first call that fails ends the request. With no
    /// pattern, the question's `None`, `findall` raises `AttributeError`. An answer that holds another
    /// count of lists than `texts` is refused.
    ///
    /// # Errors
    ///
    /// The child fails, as [`Failure`] states.
    pub fn identifiers(
        &mut self,
        texts: &[Text],
    ) -> Result<Result<Vec<Vec<Text>>, Failed>, Failure> {
        let asked = texts.len();
        let texts = texts.iter().cloned().map(Value::String).collect();
        let reply = self.ask("identifiers", vec![("texts", Value::Array(texts))])?;
        self.answered(reply, |value| {
            list(value, strings).filter(|lists| lists.len() == asked)
        })
    }

    /// `cases` iterates the runner's `cases()` once and gives one row for each case, in order: the case's
    /// `coverage` where its `target` equals `name` and `exit_status` of its `expected` equals 0, both by
    /// Python's `==`, and `None` for every other case.
    ///
    /// # Errors
    ///
    /// The child fails, as [`Failure`] states.
    pub fn cases(&mut self, name: &Text) -> Result<Result<Vec<Row>, Failed>, Failure> {
        let reply = self.ask("cases", vec![("name", Value::String(name.clone()))])?;
        self.answered(reply, |value| {
            list(value, |row| match row {
                Value::Null => Some(None),
                row => strings(row).map(Some),
            })
        })
    }

    /// `file` asks the judge for `code_text(source_text(resolved), cited)` and then `masked_literals` of
    /// that text; a failed step names which of the two failed. The child opens the bytes of `resolved`.
    ///
    /// # Errors
    ///
    /// The child fails, as [`Failure`] states.
    pub fn file(
        &mut self,
        cited: &Text,
        resolved: &Path,
    ) -> Result<Result<Source, (Half, Failed)>, Failure> {
        let request = vec![
            ("cited", Value::String(cited.clone())),
            (
                "resolved",
                Value::String(Text::from_os(resolved.as_os_str())),
            ),
        ];
        let half = match self.ask("file", request)? {
            Reply::Ok(value) => {
                let source = members(&value, ["code", "masked"]).and_then(|[code, masked]| {
                    Some(Source {
                        code: string(code)?,
                        masked: string(masked)?,
                    })
                });
                return source.map(Ok).ok_or_else(|| self.spend(text!(SHAPE)));
            }
            Reply::Failed(failed, Some(step)) => match step.to_str() {
                Some("read") => raised(&failed).map(|failed| (Half::Read, failed)),
                Some("mask") => raised(&failed).map(|failed| (Half::Mask, failed)),
                _ => None,
            },
            Reply::Failed(_, None) => None,
        };
        half.map(Err).ok_or_else(|| self.spend(text!(SHAPE)))
    }

    /// `close` closes the child's input and its answers and waits, with no limit, for its exit.
    ///
    /// # Errors
    ///
    /// The child failed earlier, which gives that sentence again, or it exits other than 0, or its
    /// exit cannot be read.
    pub fn close(mut self) -> Result<(), Failure> {
        if let Some(spent) = self.spent.take() {
            return Err(spent);
        }
        self.input = None;
        self.answers = None;
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        match child.wait() {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(Failure(text!(
                "`python3` ",
                ending(status),
                " once its input closed"
            ))),
            Err(error) => Err(Failure(text!(
                "the exit of `python3` cannot be read: ",
                error.to_string()
            ))),
        }
    }

    /// `ask` sends the request `kind` with `fields` under the next number and reads its answer.
    fn ask(&mut self, kind: &str, fields: Vec<(&str, Value)>) -> Result<Reply, Failure> {
        if let Some(spent) = &self.spent {
            return Err(spent.clone());
        }
        self.asked = self
            .asked
            .checked_add(1)
            .expect("a handle asks fewer than 2^64 requests");
        let mut request = Object::new();
        request.insert("n", Value::Integer(self.asked.into()));
        request.insert("ask", Value::String(Text::from(kind)));
        for (key, value) in fields {
            request.insert(key, value);
        }
        let mut line = crate::json::line(&Value::Object(request));
        line.push('\n');
        self.exchange(line.as_bytes())
    }

    /// `answered` reads `reply` as a value of the shape `value` takes, or as a failed step without a
    /// `step` member.
    fn answered<T>(
        &mut self,
        reply: Reply,
        value: impl FnOnce(&Value) -> Option<T>,
    ) -> Result<Result<T, Failed>, Failure> {
        let answer = match reply {
            Reply::Ok(read) => value(&read).map(Ok),
            Reply::Failed(failed, None) => raised(&failed).map(Err),
            Reply::Failed(_, Some(_)) => None,
        };
        answer.ok_or_else(|| self.spend(text!(SHAPE)))
    }

    /// `exchange` writes `request` whole and reads the answer to the request numbered `asked`.
    fn exchange(&mut self, request: &[u8]) -> Result<Reply, Failure> {
        let line = match self.line(request) {
            Ok(line) => line,
            Err(Broke::Closed(at)) => return Err(self.ended(at)),
            Err(Broke::Other(reason)) => return Err(self.spend(reason)),
        };
        let parsed = std::str::from_utf8(&line)
            .map_err(|error| error.to_string())
            .and_then(|line| crate::json::parse_unique(line).map_err(|error| error.to_string()));
        let value = match parsed {
            Ok(value) => value,
            Err(reason) => {
                return Err(self.spend(text!("an answer of `python3` is no JSON: ", reason)));
            }
        };
        match reply(value, self.asked) {
            Ok(reply) => Ok(reply),
            Err(Refused::Shape) => Err(self.spend(text!(SHAPE))),
            Err(Refused::Number) => Err(self.spend(text!(NUMBER))),
        }
    }

    /// `line` writes `request` in slices of at most [`crate::stream::SLICE`] bytes, each after a poll
    /// finds room for it, while it reads the answers, and returns the first line read without its line
    /// feed once `request` is written whole. After a failed write it writes nothing more and reads on
    /// for [`ENDING`], so a child that is exiting is reported by its answers' end, with the grace still
    /// counted from the failed write.
    fn line(&mut self, mut request: &[u8]) -> Result<Vec<u8>, Broke> {
        let (Some(input), Some(answers)) = (&mut self.input, &mut self.answers) else {
            return Err(Broke::Other(text!("the pipes of `python3` are closed")));
        };
        let mut read = Vec::new();
        let mut searched = 0;
        let mut chunk = vec![0; CHUNK];
        let mut broken: Option<(Text, Instant)> = None;
        loop {
            if !request.is_empty() && !read.is_empty() {
                return Err(Broke::Other(match &broken {
                    Some((reason, _)) => text!(reason, "; ", EARLY),
                    None => text!(EARLY),
                }));
            }
            if let Some(end) = read[searched..].iter().position(|&byte| byte == b'\n') {
                let end = searched + end;
                if end + 1 != read.len() {
                    return Err(Broke::Other(text!(PAST)));
                }
                read.truncate(end);
                return Ok(read);
            }
            searched = read.len();
            let timeout = match &broken {
                None => -1,
                Some((reason, at)) => match left(*at) {
                    Some(left) => left,
                    None => return Err(Broke::Other(reason.clone())),
                },
            };
            let mut fds = [
                libc::pollfd {
                    fd: answers.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: input.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                },
            ];
            let writing = !request.is_empty() && broken.is_none();
            let count: libc::nfds_t = if writing { 2 } else { 1 };
            // SAFETY: `fds` holds two initialized `pollfd` values that outlive the call, of which `poll`
            // reads the first `count`, each naming a descriptor the handle owns.
            if unsafe { libc::poll(fds.as_mut_ptr(), count, timeout) } == -1 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                let reason = text!(
                    "the pipes of `python3` cannot be polled: ",
                    error.to_string()
                );
                return Err(Broke::Other(reason));
            }
            if fds[0].revents != 0 {
                match answers.read(&mut chunk) {
                    Ok(0) => {
                        let at = broken.map_or_else(Instant::now, |(_, at)| at);
                        return Err(Broke::Closed(at));
                    }
                    Ok(count) => read.extend_from_slice(&chunk[..count]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        let reason =
                            text!("an answer of `python3` cannot be read: ", error.to_string());
                        return Err(Broke::Other(reason));
                    }
                }
            } else if writing && fds[1].revents != 0 {
                match input.write(&request[..request.len().min(crate::stream::SLICE)]) {
                    Ok(written) => request = &request[written..],
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => {
                        let reason = text!(
                            "a request to `python3` cannot be written: ",
                            error.to_string()
                        );
                        broken = Some((reason, Instant::now()));
                    }
                }
            }
        }
    }

    /// `ended` closes the child's input once its answers reached their end, waits for its exit until
    /// [`ENDING`] after `at`, and only then sends SIGKILL to a child that still runs.
    fn ended(&mut self, at: Instant) -> Failure {
        self.input = None;
        let Some(child) = self.child.as_mut() else {
            return self.spend(text!(CLOSED));
        };
        let reason = match exited_within(child, ENDING.saturating_sub(at.elapsed()), None) {
            Ok(Some(status)) => {
                self.child = None;
                text!(CLOSED, " and ", ending(status))
            }
            Ok(None) => text!(
                CLOSED,
                " and still ran ",
                ENDING.as_secs().to_string(),
                " s after"
            ),
            Err(error) => {
                // A failed `waitpid` with `WNOHANG` means the process is no child of this one any more,
                // so no signal may go to its id.
                self.child = None;
                text!(
                    CLOSED,
                    " and its exit cannot be read: ",
                    error.to_string(),
                    "; the module did not signal it"
                )
            }
        };
        self.spend(reason)
    }

    /// `spend` stops and reaps the child the handle still holds, keeps the sentence of `reason` for
    /// every later request, and returns it.
    fn spend(&mut self, reason: Text) -> Failure {
        let failure = Failure(text!(reason, self.stop()));
        self.spent = Some(failure.clone());
        failure
    }

    /// `stop` closes both pipes, sends SIGKILL to the child the handle holds unreaped and reaps it, and
    /// returns what a sentence adds: that the module stopped the child, or the step that failed. The
    /// reap waits with no limit, for as long as the kernel takes to end a killed child. The signal goes
    /// by the child's id, which is sound only while the handle holds the child unreaped and is its one
    /// waiter: no other code of the process waits for this child, and [`start`] refused a SIGCHLD that
    /// is ignored or carries `SA_NOCLDWAIT`.
    fn stop(&mut self) -> Text {
        self.input = None;
        self.answers = None;
        let Some(mut child) = self.child.take() else {
            return Text::new();
        };
        if let Err(error) = child.kill() {
            let reaped = matches!(child.try_wait(), Ok(Some(_)));
            let state = if reaped { "; it was reaped" } else { "" };
            return text!("; `python3` cannot be stopped: ", error.to_string(), state);
        }
        match child.wait() {
            Ok(_) => text!("; the module sent SIGKILL to `python3` and reaped it"),
            Err(error) => text!(
                "; the module sent SIGKILL to `python3`, whose exit cannot be read: ",
                error.to_string()
            ),
        }
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `left` is the poll timeout in milliseconds until [`ENDING`] after `at`, at least 1, or `None` once
/// the grace has passed.
fn left(at: Instant) -> Option<libc::c_int> {
    let left = ENDING
        .checked_sub(at.elapsed())
        .filter(|left| !left.is_zero())?;
    Some(libc::c_int::try_from(left.as_millis().max(1)).unwrap_or(libc::c_int::MAX))
}

/// `ending` is the words for how the child ended: its exit status or the signal that ended it.
fn ending(status: ExitStatus) -> Text {
    match (status.code(), status.signal()) {
        (Some(code), _) => text!("exited ", code),
        (None, Some(signal)) => text!("was ended by signal ", signal),
        (None, None) => text!("ended"),
    }
}
