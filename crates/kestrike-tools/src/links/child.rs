//! The one child of a root and the exchange of requests and answers with it, in turn.
//!
//! The child's descriptor 1 is the caller's standard error from its exec, and its answers go to a pipe
//! it holds under a descriptor above 2, which its command line names. The module writes a request
//! whole while it reads the child's answer, by one poll of both pipes with the request pipe
//! non-blocking, so neither side waits on a write the other cannot take. It reads one answer a request
//! and rejects answer bytes it reads before it finishes writing the request, bytes following the
//! answer line, and answers whose number differs from the request number. The module checks the
//! child's exit status at intervals of at most [`POLL`], regardless of the poll result, since a
//! process the child started can hold the answers open after the child exits. Once the module detects
//! child exit, it stops writing the request and reads only the answer bytes queued at that check.
//! After every
//! way the child fails, the module asks nothing more and the child is reaped. The module signals the
//! child by its id, which is sound only while the handle holds the child unreaped and is its one
//! waiter: each wait of the process that can take this child is the handle's, and `SIGCHLD` uses
//! its default action or a handler with `SA_NOCLDWAIT` clear, as [`start`] checks. The module
//! leaves the process's signal handlers as it finds them, and a call waits for its answer as long
//! as the child takes. Where a signal ends the calling process and that process held the last copy
//! of the request pipe's write end, the child reads the end of its input and its
//! loop ends. The interpreter then exits unless a loaded file keeps it running with a non-daemon
//! thread or an exit callback. The caller must ignore SIGPIPE (Rust's startup default) so a write to
//! a child that closed its input returns an error.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::answer::{
    Definitions, Failed, Half, Refused, Reply, Row, Source, fields, list, members, raised, reply,
    string, strings,
};
use super::question::QUESTION;
use crate::json::{Object, Value};
use crate::process::POLL;
use crate::text::{Text, text};

/// The program the module starts, found on the `PATH` of the environment its caller gives.
const PYTHON: &str = "python3";

/// The grace on the monotonic clock from a read that finds the answers at their end, or from a failed
/// write of a request, within which the child ends on its own; one that still runs then gets SIGKILL.
pub const ENDING: Duration = Duration::from_secs(5);

/// The bytes a read of the answers takes at most.
pub(super) const CHUNK: usize = 1 << 16;

/// After the child exits, the module waits up to `SETTLE` for the answers' pipe to reach its end,
/// since the reader sees the end only after every process closes its write end. A pipe already at
/// its end when the exit is read ends the wait at once.
pub(super) const SETTLE: Duration = Duration::from_secs(1);

fn settled() -> Instant {
    let now = Instant::now();
    now.checked_add(SETTLE).unwrap_or(now)
}

const RUNNER: &str = "tla/check.py";
const JUDGE: &str = "scripts/judge-verus.py";
const SHAPE: &str = "an answer of `python3` has another shape than its request reads";
const NUMBER: &str = "an answer of `python3` has another number than its request's";
const EARLY: &str = "`python3` answered before its request was whole";
const PAST: &str = "`python3` wrote more than one answer to a request";
const SURPLUS: &str = "`python3` wrote past its last answer";
const CLOSED: &str = "`python3` closed its answers before an answer was whole";
const HELD: &str =
    "`python3` ended before an answer was whole while another process held its answers open, and";
const PAIR: &str = "a request to `python3` holds a surrogate pair, which its JSON would read as one \
                    character, so nothing was written";
const ANSWERED_PAIR: &str = "an answer of `python3` holds a surrogate pair, which its JSON would \
                             read as one character";
const UNWAITED: &str = "the exit of `python3` cannot be read, so the module did not signal it: ";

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
    /// `SystemExit`; `error` is that error's text, rendered as [`Failed`] states. The child has
    /// exited 0 and is reaped.
    Refused { file: &'static str, error: Text },
    /// The load of `file` raised an error whose rendering raised in turn; `class` and `text` are that
    /// second error's, the text rendered as [`Failed`] states. The child has exited 0 and is reaped.
    Unrendered {
        file: &'static str,
        class: Text,
        text: Text,
    },
}

/// The handle of one child: the child and its pipes while it answers, `None` once a failure is kept
/// in `spent` or the handle closed. Dropping it without [`Links::close`] sends SIGKILL to a child it
/// still holds unreaped and reaps it.
///
/// The [`start`] requirements for waiters, `SIGCHLD`, and `SIGPIPE` apply for the handle's whole life.
#[derive(Debug)]
pub struct Links {
    live: Option<Live>,
    asked: u64,
    spent: Option<Failure>,
}

/// `input` is `None` once the module closed the request pipe.
#[derive(Debug)]
struct Live {
    child: Child,
    input: Option<ChildStdin>,
    answers: File,
}

/// How an exchange ended without an answer's line.
enum Broke {
    /// The answers reached their end. The grace runs from `from`, the failed write's instant where
    /// `write` holds that write's sentence, else the instant of the read that found the end.
    Closed { from: Instant, write: Option<Text> },
    /// The module collected the child's exit status while the answers pipe remained open.
    Held(ExitStatus),
    /// `Unwaited` stores the error message when waiting for the child's exit status fails.
    Unwaited(Text),
    /// Any other failure, with its sentence.
    Other(Text),
}

/// What [`Links::pump`] reads to: one answer's line, or the end of the answers with no byte before it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Until {
    Line,
    End,
}

/// `start` starts `python3 -I -B -c <question> <root> <answers>` with `env` as its whole environment,
/// its standard input a pipe of the module's, its descriptors 1 and 2 the descriptor `errors`, and
/// `<answers>` the number of the descriptor above 2 that holds the write end of the answers' pipe,
/// and reads the load's answer. `root` is the caller's resolved root. A pipe given as `errors` is the
/// caller's to drain: the child blocks on a full one.
///
/// From `start` until the handle is closed or dropped, each wait of the process that can take this
/// child is the handle's. `SIGCHLD` uses its default action or a
/// handler, with `SA_NOCLDWAIT` clear. The process
/// ignores SIGPIPE. `start` trusts the interpreter's site initialization, which runs before the
/// question's text, to leave standard input unread and standard output unwritten.
///
/// # Errors
///
/// SIGCHLD is ignored or carries `SA_NOCLDWAIT`, under which the kernel reaps the child and its id
/// could name another process; the child cannot be started, or fails before the load's answer is
/// whole and well formed; after the answer of a failed load, the close of the handle fails as
/// [`Links::close`] states, another process that holds the answers' pipe open among its cases, and
/// the sentence names the load's file and its error ahead of the close's sentence.
pub fn start(
    root: &Path,
    env: &[(OsString, OsString)],
    errors: OwnedFd,
) -> Result<Started, Failure> {
    crate::process::refuse_ignored_sigchld()
        .map_err(|reason| Failure(text!("`python3` is not started: ", reason)))?;
    let failed =
        |error: io::Error| Failure(text!("`python3` cannot be started: ", error.to_string()));
    let (reader, writer) = io::pipe().map_err(failed)?;
    let answers = File::from(OwnedFd::from(reader));
    nonblocking(answers.as_fd()).map_err(failed)?;
    let writer = above_two(OwnedFd::from(writer)).map_err(failed)?;
    let errors = if errors.as_raw_fd() > 2 {
        let copy = errors.try_clone().map_err(failed)?;
        drop(errors);
        copy
    } else {
        errors
    };
    let mut command = Command::new(PYTHON);
    command
        .args(["-I", "-B", "-c", QUESTION])
        .arg(root)
        .arg(writer.as_raw_fd().to_string())
        .env_clear();
    crate::environ::give(&mut command, env);
    command
        .stdin(Stdio::piped())
        .stdout(errors.try_clone().map_err(failed)?)
        .stderr(errors);
    let mut child = spawned(command, &writer).map_err(failed)?;
    drop(writer);
    let input = child.stdin.take().expect("the request pipe is piped");
    let set = nonblocking(input.as_fd());
    let mut links = Links {
        live: Some(Live {
            child,
            input: Some(input),
            answers,
        }),
        asked: 0,
        spent: None,
    };
    if let Err(error) = set {
        let reason = text!("`python3` cannot be started: ", error.to_string());
        return Err(links.spend(reason));
    }
    let failed = match links.exchange(&[])? {
        Reply::Ok(Value::Null) => return Ok(Started::Loaded(links)),
        Reply::Failed(failed, None) => failed,
        Reply::Ok(_) | Reply::Failed(..) => return Err(links.spend(text!(SHAPE))),
    };
    let Some(started) = refused(failed) else {
        return Err(links.spend(text!(SHAPE)));
    };
    match links.close() {
        Ok(()) => Ok(started),
        Err(Failure(after)) => {
            let (file, error) = match started {
                Started::Refused { file, error } => (file, error),
                Started::Unrendered { file, class, text } => (file, text!(class, ": ", text)),
                Started::Loaded(_) => unreachable!("a refused load holds no handle"),
            };
            Err(Failure(text!(
                "the load of ",
                file,
                " raised: ",
                error,
                "; ",
                after
            )))
        }
    }
}

/// `refused` reads the object of a failed load: the file and the error's text, or the file with the
/// class and the text of the error its rendering raised. [`Failed`] states how a text is rendered.
fn refused(failed: Object) -> Option<Started> {
    let file = |value: Value| {
        let file = string(value)?;
        [RUNNER, JUDGE].into_iter().find(|name| file == *name)
    };
    if failed.len() == 2 {
        let [named, error] = fields(failed, ["file", "text"])?;
        return Some(Started::Refused {
            file: file(named)?,
            error: string(error)?,
        });
    }
    let [named, kind, class, text] = fields(failed, ["file", "kind", "class", "text"])?;
    (string(kind)? == "rendering").then_some(())?;
    Some(Started::Unrendered {
        file: file(named)?,
        class: string(class)?,
        text: string(text)?,
    })
}

impl Links {
    /// `definitions` asks the runner's `definitions` for the model `text` and reads the runner's
    /// `IDENTIFIER` in the same step; later [`Links::identifiers`] requests use that pattern where the
    /// step gave a value, and no pattern after a step that failed.
    ///
    /// The question reads the entry, the body and the names of a result that holds `Next`. Python
    /// raises `TypeError` when hashing an unhashable name, before the question checks its type.
    ///
    /// # Errors
    ///
    /// The child fails, as [`Failure`] states.
    pub fn definitions(&mut self, text: &Text) -> Result<Result<Definitions, Failed>, Failure> {
        let reply = self.ask("definitions", vec![("text", Value::String(text.clone()))])?;
        self.answered(
            reply,
            |_| true,
            |value| {
                let [names, next] = members(value, ["names", "next"])?;
                let next = match next {
                    Value::Null => None,
                    next => Some(string(next)?),
                };
                let names = strings(names)?;
                (next.is_some() || names.is_empty()).then_some(Definitions { names, next })
            },
        )
    }

    /// `identifiers` gives, for each of `texts` in turn, the names that `findall` of the pattern of the
    /// last [`Links::definitions`] finds in it; the first call that fails ends the request. With no
    /// pattern, the question's `None`, `findall` raises `AttributeError`. An answer that holds another
    /// count of lists than `texts` is refused.
    ///
    /// Python raises `TypeError` when hashing an unhashable `findall` item, before the question
    /// checks its type.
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
        self.answered(
            reply,
            |failed| {
                asked != 0
                    && matches!(
                        failed,
                        Failed::Exception { .. } | Failed::Exit { .. } | Failed::Type { .. }
                    )
            },
            |value| list(value, strings).filter(|lists| lists.len() == asked),
        )
    }

    /// `cases` iterates the runner's `cases()` once and gives one row for each case, in order: the case's
    /// `coverage` where its `target` equals `name` and `exit_status` of its `expected` equals 0, both by
    /// Python's `==`, and `None` for every other case.
    ///
    /// The question answers the kind `type` for a `definitions` result that is no `Mapping`, a `Next`
    /// entry that is no `tuple` or `list`, a body or a name that is no `str` and a `findall` result
    /// that is no `list` of `str`, and raises a `TypeError` of its own for a coverage name that is no
    /// `str`. Python raises `TypeError` when hashing an unhashable coverage name, before the
    /// question checks its type.
    ///
    /// # Errors
    ///
    /// The child fails, as [`Failure`] states.
    pub fn cases(&mut self, name: &Text) -> Result<Result<Vec<Row>, Failed>, Failure> {
        let reply = self.ask("cases", vec![("name", Value::String(name.clone()))])?;
        self.answered(
            reply,
            |failed| {
                matches!(
                    failed,
                    Failed::Exception { .. } | Failed::Exit { .. } | Failed::Rendering { .. }
                )
            },
            |value| {
                list(value, |row| match row {
                    Value::Null => Some(None),
                    row => strings(row).map(Some),
                })
            },
        )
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
        let answer = match self.ask("file", request)? {
            Reply::Ok(value) => members(value, ["code", "masked"]).and_then(|[code, masked]| {
                Some(Ok(Source {
                    code: string(code)?,
                    masked: string(masked)?,
                }))
            }),
            Reply::Failed(failed, Some(step)) => {
                let half = match step.to_str() {
                    Some("read") => Some(Half::Read),
                    Some("mask") => Some(Half::Mask),
                    _ => None,
                };
                let failed =
                    raised(failed).filter(|failed| !matches!(failed, Failed::Reading { .. }));
                half.zip(failed).map(Err)
            }
            Reply::Failed(_, None) => None,
        };
        answer.ok_or_else(|| self.spend(text!(SHAPE)))
    }

    /// `close` closes the child's input, reads its answers to their end, which must hold no byte, and
    /// waits, with no limit, for its exit. A copy of the request pipe's write end in another process,
    /// such as a fork of the caller, keeps the child reading and this call waiting.
    ///
    /// # Errors
    ///
    /// The call returns the earlier child error if the child already failed. The call also fails if
    /// the child writes past its last answer; if the answers' pipe cannot be polled, read or counted;
    /// if the child exits, at any status, while another process holds its answers' pipe open; if it
    /// exits other than 0; or if its exit cannot be read. The pipe counts as held where, once the
    /// bytes queued at the read of the exit are read, it holds bytes or reads readable with no
    /// hangup, which fails at once, or has not reached its end 1 s after that read of the exit.
    pub fn close(mut self) -> Result<(), Failure> {
        if let Some(spent) = self.spent.take() {
            return Err(spent);
        }
        self.live_mut().input = None;
        match self.pump(&[], Until::End) {
            Ok(_) => unreachable!("a read to the end of the answers returns no line"),
            Err(Broke::Closed { .. }) => {}
            Err(Broke::Held(status)) => {
                self.live = None;
                return Err(Failure(text!(
                    "`python3` ",
                    ending(status),
                    " once its input closed while another process held its answers open"
                )));
            }
            Err(broke) => return Err(self.broken(broke)),
        }
        let mut live = self.live.take().expect("an open handle holds its child");
        match live.child.wait() {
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

    /// `ask` sends the request `kind` with `fields` under the next number and reads its answer. A text
    /// that holds a high surrogate directly followed by a low one is refused before any byte is
    /// written: JSON's `\u` escapes of the two read as the one character they encode.
    fn ask(&mut self, kind: &str, fields: Vec<(&str, Value)>) -> Result<Reply, Failure> {
        if let Some(spent) = &self.spent {
            return Err(spent.clone());
        }
        if fields.iter().any(|(_, value)| paired(value)) {
            return Err(self.spend(text!(PAIR)));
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
        takes: impl FnOnce(&Failed) -> bool,
        value: impl FnOnce(Value) -> Option<T>,
    ) -> Result<Result<T, Failed>, Failure> {
        let answer = match reply {
            Reply::Ok(read) => value(read).map(Ok),
            Reply::Failed(failed, None) => raised(failed).filter(takes).map(Err),
            Reply::Failed(_, Some(_)) => None,
        };
        answer.ok_or_else(|| self.spend(text!(SHAPE)))
    }

    /// `exchange` writes `request` whole and reads the answer to the request numbered `asked`.
    fn exchange(&mut self, request: &[u8]) -> Result<Reply, Failure> {
        let line = match self.pump(request, Until::Line) {
            Ok(line) => line,
            Err(broke) => return Err(self.broken(broke)),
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
            Err(Refused::Pair) => Err(self.spend(text!(ANSWERED_PAIR))),
        }
    }

    /// `broken` gives the sentence of `broke` and spends the handle.
    fn broken(&mut self, broke: Broke) -> Failure {
        match broke {
            Broke::Closed { from, write } => self.ended(from, write),
            Broke::Held(status) => self.spend(text!(HELD, " ", ending(status))),
            Broke::Unwaited(reason) => {
                self.live = None;
                self.spend(reason)
            }
            Broke::Other(reason) => self.spend(reason),
        }
    }

    /// `pump` writes `request` whole, each write after a poll finds room for it, while it reads the
    /// answers. For [`Until::Line`] it returns the first line read without its line feed once `request`
    /// is written whole; for [`Until::End`] it reads to the end of the answers, where any byte is
    /// refused.
    ///
    /// After `pump` observes the child's exit, it stops writing and reads only the bytes counted at
    /// that observation. Once they are read and the call goes on, `pump` polls for the pipe's end
    /// until [`SETTLE`] after the exit observation, because another process may keep the write end open.
    ///
    /// After a write fails, `pump` stops writing and continues reading during the [`ENDING`] grace
    /// period measured from the failure.
    fn pump(&mut self, mut request: &[u8], until: Until) -> Result<Vec<u8>, Broke> {
        let live = self.live.as_mut().expect("an open handle holds its child");
        let mut read = Vec::new();
        let mut searched = 0;
        let mut chunk = vec![0; CHUNK];
        let mut broken: Option<(Text, Instant)> = None;
        let mut exited: Option<(ExitStatus, usize, Instant)> = None;
        let mut check = Instant::now();
        loop {
            let write = || broken.as_ref().map(|(reason, _)| reason.clone());
            if until == Until::End && !read.is_empty() {
                return Err(Broke::Other(text!(SURPLUS)));
            }
            if !request.is_empty() && !read.is_empty() {
                return Err(Broke::Other(led(write().as_ref(), EARLY)));
            }
            if let Some(end) = read[searched..].iter().position(|&byte| byte == b'\n') {
                let end = searched + end;
                if past(end, read.len(), exited.map(|(_, left, _)| left)) {
                    return Err(Broke::Other(text!(PAST)));
                }
                read.truncate(end);
                return Ok(read);
            }
            searched = read.len();
            if exited.is_none() && Instant::now() >= check {
                match live.child.try_wait() {
                    Ok(Some(status)) => exited = Some((status, queued(&live.answers)?, settled())),
                    Ok(None) => check = Instant::now().checked_add(POLL).unwrap_or(check),
                    Err(error) => return Err(Broke::Unwaited(unwaited(write(), &error))),
                }
            }
            let timeout = match (&exited, &broken) {
                (Some((_, _, settled)), _) => millis(*settled),
                (None, None) => millis(check),
                (None, Some((reason, at))) => match left(*at) {
                    Some(left) => left.min(millis(check)),
                    None => match live.child.try_wait() {
                        Ok(Some(status)) => {
                            exited = Some((status, queued(&live.answers)?, settled()));
                            0
                        }
                        Ok(None) => return Err(Broke::Other(reason.clone())),
                        Err(error) => return Err(Broke::Unwaited(unwaited(write(), &error))),
                    },
                },
            };
            let writing = match &live.input {
                Some(input) if !request.is_empty() && broken.is_none() && exited.is_none() => {
                    Some(input.as_raw_fd())
                }
                _ => None,
            };
            let mut fds = [
                libc::pollfd {
                    fd: live.answers.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: writing.unwrap_or(-1),
                    events: libc::POLLOUT,
                    revents: 0,
                },
            ];
            // SAFETY: `fds` holds two initialized `pollfd` values that outlive the call; the first names
            // a descriptor the handle owns, and the second one it owns or -1, which `poll` passes over.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) } == -1 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    if let Some((status, 0, settled)) = exited
                        && Instant::now() >= settled
                    {
                        return Err(Broke::Held(status));
                    }
                    continue;
                }
                let reason = text!(
                    "the pipes of `python3` cannot be polled: ",
                    error.to_string()
                );
                return Err(Broke::Other(reason));
            }
            let events = fds[0].revents;
            let left = exited.map(|(_, left, _)| left);
            if readable(events, left) {
                match live.answers.read(&mut chunk[..share(left)]) {
                    Ok(0) => {
                        let from = broken.as_ref().map_or_else(Instant::now, |(_, at)| *at);
                        return Err(Broke::Closed {
                            from,
                            write: write(),
                        });
                    }
                    Ok(count) => {
                        read.extend_from_slice(&chunk[..count]);
                        if let Some((_, left, _)) = &mut exited {
                            *left = left.saturating_sub(count);
                        }
                    }
                    Err(error) if retried(&error) => {}
                    Err(error) => {
                        let reason =
                            text!("an answer of `python3` cannot be read: ", error.to_string());
                        return Err(Broke::Other(reason));
                    }
                }
            } else if let Some((status, 0, _)) = exited
                && events != 0
            {
                if over(events, || queued(&live.answers))? {
                    let from = broken.as_ref().map_or_else(Instant::now, |(_, at)| *at);
                    return Err(Broke::Closed {
                        from,
                        write: write(),
                    });
                }
                return Err(Broke::Held(status));
            } else if fds[1].revents != 0 {
                let input = live.input.as_mut().expect("a polled request pipe is open");
                match input.write(request) {
                    Ok(written) => request = &request[written..],
                    Err(error) if retried(&error) => {}
                    Err(error) => {
                        let reason = text!(
                            "a request to `python3` cannot be written: ",
                            error.to_string()
                        );
                        broken = Some((reason, Instant::now()));
                    }
                }
            } else if let Some((status, _, settled)) = exited
                && Instant::now() >= settled
            {
                return Err(Broke::Held(status));
            }
        }
    }

    /// `ended` closes the child's input once its answers reached their end, waits for its exit until
    /// [`ENDING`] after `from`, one instant that every read of the clock is compared with, and only
    /// then sends SIGKILL to a child that still runs. `write` is the sentence of a failed write that
    /// started the grace.
    fn ended(&mut self, from: Instant, write: Option<Text>) -> Failure {
        let lead = led(write.as_ref(), CLOSED);
        let live = self.live_mut();
        live.input = None;
        let exit = match crate::process::exited_by(&mut live.child, from.checked_add(ENDING)) {
            Ok(None) => live.child.try_wait(),
            exit => exit,
        };
        let after = if write.is_some() { " that write" } else { "" };
        let reason = match exit {
            Ok(Some(status)) => text!(CLOSED, " and ", ending(status)),
            Ok(None) => text!(
                lead,
                " and still ran ",
                ENDING.as_secs().to_string(),
                " s after",
                after
            ),
            Err(error) => {
                self.live = None;
                text!(lead, "; ", UNWAITED, error.to_string())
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

    /// `stop` closes both pipes and ends the child, and returns what a sentence adds. It reads the
    /// child's exit first: a child the module's wait reaped, or one whose exit cannot be read, gets no
    /// signal, since its id may name another process. A child that still runs gets SIGKILL and is
    /// reaped by a wait with no limit, for as long as the kernel takes to end a killed child.
    fn stop(&mut self) -> Text {
        let Some(Live {
            mut child,
            input,
            answers,
        }) = self.live.take()
        else {
            return Text::new();
        };
        drop((input, answers));
        match child.try_wait() {
            Ok(Some(_)) => return Text::new(),
            Ok(None) => {}
            Err(error) => return text!("; ", UNWAITED, error.to_string()),
        }
        if let Err(error) = child.kill() {
            let unstopped = text!("; `python3` cannot be stopped: ", error.to_string());
            return match crate::process::exited_within(&mut child, ENDING, None) {
                Ok(Some(status)) => text!(
                    unstopped,
                    ", and it ",
                    ending(status),
                    " once its pipes closed and was reaped"
                ),
                Ok(None) => text!(
                    unstopped,
                    ", and it still ran ",
                    ENDING.as_secs().to_string(),
                    " s after its pipes closed"
                ),
                Err(wait) => text!(unstopped, ", and ", UNWAITED, wait.to_string()),
            };
        }
        match child.wait() {
            Ok(_) => text!("; the module sent SIGKILL to `python3` and reaped it"),
            Err(error) => text!(
                "; the module sent SIGKILL to `python3`, whose exit cannot be read: ",
                error.to_string()
            ),
        }
    }

    fn live_mut(&mut self) -> &mut Live {
        self.live.as_mut().expect("an open handle holds its child")
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The caller reads the answers' pipe on any poll event, a hangup alone included, while `left` is
/// `None` or positive; a read of no byte is then the answers' end. Once `left` is 0, [`over`] reads
/// the event.
pub(super) fn readable(events: libc::c_short, left: Option<usize>) -> bool {
    events != 0 && left != Some(0)
}

/// `share` limits each read from the answers pipe to [`CHUNK`] bytes when `left` is `None`, or to
/// the smaller of [`CHUNK`] and `left`, the bytes still counted from the child's exit.
pub(super) fn share(left: Option<usize>) -> usize {
    left.map_or(CHUNK, |left| left.min(CHUNK))
}

/// `over` reports whether `events`, a poll event on the answers' pipe once the bytes counted at the
/// child's exit are read, signals the answers' end: `events` contains `POLLHUP` and `queued`, the
/// count of bytes in the pipe, gives zero. `over` calls `queued` only for an event that contains
/// `POLLHUP`. Bytes in the pipe reached it after the count.
pub(super) fn over<E>(
    events: libc::c_short,
    queued: impl FnOnce() -> Result<usize, E>,
) -> Result<bool, E> {
    Ok(events & libc::POLLHUP != 0 && queued()? == 0)
}

/// `past` reports whether bytes follow the answer line in the read buffer after `end` or remain
/// queued at the child's exit.
pub(super) fn past(end: usize, len: usize, left: Option<usize>) -> bool {
    end + 1 != len || left.is_some_and(|left| left != 0)
}

/// `led` is `sentence` behind the sentence of the failed write that came first, where there is one.
fn led(write: Option<&Text>, sentence: &str) -> Text {
    match write {
        Some(write) => text!(write, "; ", sentence),
        None => text!(sentence),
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

/// `millis` is the poll timeout in milliseconds until `at`, rounded up, 0 once `at` has passed.
fn millis(at: Instant) -> libc::c_int {
    let left = at.saturating_duration_since(Instant::now());
    let rounded = left.as_millis() + u128::from(!left.subsec_nanos().is_multiple_of(1_000_000));
    libc::c_int::try_from(rounded).unwrap_or(libc::c_int::MAX)
}

/// `queued` returns the number of unread bytes in the `answers` pipe.
fn queued(answers: &File) -> Result<usize, Broke> {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` through the pointer, which names a local that outlives the
    // call, and `answers` keeps the descriptor open throughout the call.
    if unsafe { libc::ioctl(answers.as_raw_fd(), libc::FIONREAD, &raw mut count) } == -1 {
        let error = io::Error::last_os_error();
        let reason = text!(
            "the answers of `python3` cannot be counted: ",
            error.to_string()
        );
        return Err(Broke::Other(reason));
    }
    Ok(counted(count))
}

/// `counted` is the count of bytes that `FIONREAD` wrote into a C `int`. The kernel sums a pipe's
/// bytes as an unsigned count of the same width, so `counted` reads the bits as unsigned before it
/// widens them: a count of 2^31 bytes or more, whose sign bit is set, keeps its value.
pub(super) fn counted(count: libc::c_int) -> usize {
    usize::try_from(count.cast_unsigned()).expect("a `usize` of Linux holds a count of 32 bits")
}

/// When `write` is `Some`, `unwaited` places the write error before the child wait error.
fn unwaited(write: Option<Text>, error: &io::Error) -> Text {
    led(write.as_ref(), &format!("{UNWAITED}{error}"))
}

/// Whether a read or a write that failed with `error` is tried again after the next poll.
fn retried(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

/// `ending` is the words for how the child ended: its exit status or the signal that ended it.
pub(super) fn ending(status: ExitStatus) -> Text {
    match (status.code(), status.signal()) {
        (Some(code), _) => text!("exited ", code),
        (None, Some(signal)) => text!("was ended by signal ", signal),
        (None, None) => unreachable!("a reaped child exited or was ended by a signal"),
    }
}

/// Whether `value`, a text or a list of texts, holds a high surrogate directly followed by a low one.
fn paired(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            let mut high = false;
            text.code_points().any(|code| {
                let pair = high && (0xdc00..=0xdfff).contains(&code);
                high = (0xd800..=0xdbff).contains(&code);
                pair
            })
        }
        Value::Array(items) => items.iter().any(paired),
        _ => false,
    }
}

/// `nonblocking` sets `O_NONBLOCK` on the open file description of `fd`, the module's end of a pipe.
/// The child's end is another description and stays blocking.
fn nonblocking(fd: BorrowedFd<'_>) -> io::Result<()> {
    let fd = fd.as_raw_fd();
    // SAFETY: `fcntl` with `F_GETFL` takes a descriptor its caller owns and touches no memory.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` with `F_SETFL` takes the same descriptor and an integer.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `above_two` is `fd`, or a close-on-exec duplicate of it at the lowest free number from 3 where
/// `fd` is a standard descriptor's number, which the child's own standard streams take.
fn above_two(fd: OwnedFd) -> io::Result<OwnedFd> {
    if fd.as_raw_fd() > 2 {
        return Ok(fd);
    }
    let copy = fd.try_clone()?;
    if copy.as_raw_fd() > 2 {
        Ok(copy)
    } else {
        Err(io::Error::other(
            "a copy of the answers' pipe took a standard descriptor",
        ))
    }
}

fn spawned(mut command: Command, answers: &OwnedFd) -> io::Result<Child> {
    let descriptor = answers.as_raw_fd();
    let handled = crate::process::handled_set();
    // SAFETY: this hook runs in the forked child ahead of the hook that `exec_last` registers below,
    // which runs the program. This hook calls `fcntl` directly and `sigaction` and `sigprocmask`
    // through `child_defaults`, each async-signal-safe; the error paths read `errno` alone. `answers`
    // is borrowed until `spawn` returns, so the number names its open descriptor in the forked child,
    // `handled` is an initialized set the closure owns, and `command` is consumed, so only this
    // `spawn` can run the two hooks.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(descriptor, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            crate::process::child_defaults(&handled)
        });
    }
    crate::process::exec_last(&mut command, crate::process::Environment::Cleared)?;
    command.spawn()
}
