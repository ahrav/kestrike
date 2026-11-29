//! The one child of a root and the exchange of requests and answers with it, in turn.
//!
//! The child's descriptor 1 is the caller's standard error from its exec, and its answers go to a pipe
//! it holds under a descriptor above 2, which its command line names. The module writes a request
//! whole while it reads the child's answer, by one poll of both pipes with the request pipe
//! non-blocking, so neither side waits on a write the other cannot take. It reads one answer a request
//! and refuses answer bytes that arrive before its request is whole, bytes after an answer's line, and
//! an answer whose number is another request's. The poll wakes at an interval to read the child's exit
//! apart from the end of its answers, which a process the child started can hold open. After every
//! way the child fails, the module asks nothing more and the child is reaped. The module signals the
//! child by its id, which is sound only while the handle holds the child unreaped and is its one
//! waiter: no other code of the process waits for any child, and SIGCHLD is neither ignored nor set
//! with `SA_NOCLDWAIT`, which [`start`] checks. The module installs no signal handler and sets no limit
//! on a call; where a signal ends the calling process, the child reads the end of its input and its
//! loop ends. The caller's process ignores SIGPIPE, as a Rust program does from its start, so a write
//! to a child that closed its input returns an error.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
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
const CHUNK: usize = 1 << 16;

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
    /// The load of `file` raised an error whose `str()` raised in turn; `class` and `text` are that
    /// second error's. The child has exited 0 and is reaped.
    Unrendered {
        file: &'static str,
        class: Text,
        text: Text,
    },
}

/// The handle of one child: the child and its pipes while it answers, `None` once a failure is kept
/// in `spent` or the handle closed. Dropping it without [`Links::close`] sends SIGKILL to a child it
/// still holds unreaped and reaps it.
#[derive(Debug)]
pub struct Links {
    live: Option<Live>,
    asked: u64,
    spent: Option<Failure>,
}

/// The child the handle holds, its status once the module's wait reaped it, the request pipe until it
/// is closed, and the answers pipe.
#[derive(Debug)]
struct Live {
    child: Child,
    status: Option<ExitStatus>,
    input: Option<ChildStdin>,
    answers: File,
}

/// How an exchange ended without an answer's line.
enum Broke {
    /// The answers reached their end. The grace runs from `from`, the failed write's instant where
    /// `write` holds that write's sentence, else the instant of the read that found the end.
    Closed { from: Instant, write: Option<Text> },
    /// The child exited, and the module's wait reaped it, while its answers stayed open and no answer
    /// was whole.
    Held(Option<Text>),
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
/// # Errors
///
/// SIGCHLD is ignored or carries `SA_NOCLDWAIT`, under which the kernel reaps the child and its id
/// could name another process; the child cannot be started, or fails before the load's answer is
/// whole and well formed; after a failed load, the child exits other than 0, and the sentence names
/// the file and its error too.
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
    nonblocking(answers.as_raw_fd()).map_err(failed)?;
    let writer = above_two(OwnedFd::from(writer)).map_err(failed)?;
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
    inherited(&mut command, writer.as_raw_fd());
    let mut child = command.spawn().map_err(failed)?;
    drop(writer);
    let input = child.stdin.take();
    let mut links = Links {
        live: Some(Live {
            child,
            status: None,
            input,
            answers,
        }),
        asked: 0,
        spent: None,
    };
    let input = links.live().input.as_ref().map(AsRawFd::as_raw_fd);
    if let Err(error) = input.map_or(Ok(()), nonblocking) {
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
            let (file, error) = match &started {
                Started::Refused { file, error } => (*file, error.clone()),
                Started::Unrendered { file, class, text } => (*file, text!(class, ": ", text)),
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

/// `refused` reads the object of a failed load: the file and `str(error)`, or the file with the class
/// and the text of the error its rendering raised.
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
        let answer = match self.ask("file", request)? {
            Reply::Ok(value) => members(value, ["code", "masked"]).and_then(|[code, masked]| {
                Some(Ok(Source {
                    code: string(code)?,
                    masked: string(masked)?,
                }))
            }),
            Reply::Failed(failed, Some(step)) => match step.to_str() {
                Some("read") => raised(failed).map(|failed| Err((Half::Read, failed))),
                Some("mask") => raised(failed).map(|failed| Err((Half::Mask, failed))),
                _ => None,
            },
            Reply::Failed(_, None) => None,
        };
        answer.ok_or_else(|| self.spend(text!(SHAPE)))
    }

    /// `close` closes the child's input, reads its answers to their end, which must hold no byte, and
    /// waits, with no limit, for its exit.
    ///
    /// # Errors
    ///
    /// The child failed earlier, which gives that sentence again; it writes past its last answer; it
    /// exits other than 0; or its exit cannot be read.
    pub fn close(mut self) -> Result<(), Failure> {
        if let Some(spent) = self.spent.take() {
            return Err(spent);
        }
        self.live_mut().input = None;
        match self.pump(&[], Until::End) {
            Ok(_) | Err(Broke::Closed { .. } | Broke::Held(_)) => {}
            Err(Broke::Other(reason)) => return Err(self.spend(reason)),
        }
        let mut live = self.live.take().expect("an open handle holds its child");
        let status = match live.status {
            Some(status) => Ok(status),
            None => live.child.wait(),
        };
        match status {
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
        value: impl FnOnce(Value) -> Option<T>,
    ) -> Result<Result<T, Failed>, Failure> {
        let answer = match reply {
            Reply::Ok(read) => value(read).map(Ok),
            Reply::Failed(failed, None) => raised(failed).map(Err),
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
        }
    }

    /// `broken` gives the sentence of `broke` and spends the handle.
    fn broken(&mut self, broke: Broke) -> Failure {
        match broke {
            Broke::Closed { from, write } => self.ended(from, write),
            Broke::Held(write) => {
                let status = self
                    .live()
                    .status
                    .expect("a held end follows the module's reap");
                self.spend(text!(led(write.as_ref(), HELD), " ", ending(status)))
            }
            Broke::Other(reason) => self.spend(reason),
        }
    }

    /// `pump` writes `request` whole, each write after a poll finds room for it, while it reads the
    /// answers. For [`Until::Line`] it returns the first line read without its line feed once `request`
    /// is written whole; for [`Until::End`] it reads to the end of the answers, where any byte is
    /// refused. The poll wakes every [`POLL`], and an idle wake reads the child's exit: once the child
    /// has exited, `pump` reads only what the answers hold without waiting, since another process can
    /// hold their write end open. After a failed write it writes nothing more and reads on for
    /// [`ENDING`], so a child that is exiting is reported by its answers' end or its exit, with the
    /// grace still counted from the failed write.
    fn pump(&mut self, mut request: &[u8], until: Until) -> Result<Vec<u8>, Broke> {
        let live = self.live.as_mut().expect("an open handle holds its child");
        let pause = libc::c_int::try_from(POLL.as_millis()).expect("the pause fits c_int");
        let mut read = Vec::new();
        let mut searched = 0;
        let mut chunk = vec![0; CHUNK];
        let mut broken: Option<(Text, Instant)> = None;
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
                if end + 1 != read.len() {
                    return Err(Broke::Other(text!(PAST)));
                }
                read.truncate(end);
                return Ok(read);
            }
            searched = read.len();
            let timeout = match (&live.status, &broken) {
                (Some(_), _) => 0,
                (None, None) => pause,
                (None, Some((reason, at))) => match left(*at) {
                    Some(left) => left.min(pause),
                    None => return Err(Broke::Other(reason.clone())),
                },
            };
            let writing = match &live.input {
                Some(input) if !request.is_empty() && broken.is_none() => Some(input.as_raw_fd()),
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
                    continue;
                }
                let reason = text!(
                    "the pipes of `python3` cannot be polled: ",
                    error.to_string()
                );
                return Err(Broke::Other(reason));
            }
            if fds[0].revents != 0 {
                match live.answers.read(&mut chunk) {
                    Ok(0) => {
                        let from = broken.as_ref().map_or_else(Instant::now, |(_, at)| *at);
                        return Err(Broke::Closed {
                            from,
                            write: write(),
                        });
                    }
                    Ok(count) => read.extend_from_slice(&chunk[..count]),
                    Err(error) if retried(&error) => {}
                    Err(error) => {
                        let reason =
                            text!("an answer of `python3` cannot be read: ", error.to_string());
                        return Err(Broke::Other(reason));
                    }
                }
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
            } else if live.status.is_some() {
                return Err(Broke::Held(write()));
            } else {
                match live.child.try_wait() {
                    Ok(status) => live.status = status,
                    Err(error) => {
                        let reason =
                            text!("the exit of `python3` cannot be read: ", error.to_string());
                        return Err(Broke::Other(reason));
                    }
                }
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
        let exit = loop {
            if live.status.is_some() {
                break Ok(live.status);
            }
            match live.child.try_wait() {
                Ok(Some(status)) => live.status = Some(status),
                Ok(None) => match ENDING.checked_sub(from.elapsed()) {
                    Some(left) if !left.is_zero() => std::thread::sleep(left.min(POLL)),
                    _ => break Ok(None),
                },
                Err(error) => break Err(error),
            }
        };
        let after = if write.is_some() { " that write" } else { "" };
        let reason = match exit {
            Ok(Some(status)) => text!(lead, " and ", ending(status)),
            Ok(None) => text!(
                lead,
                " and still ran ",
                ENDING.as_secs().to_string(),
                " s after",
                after
            ),
            Err(error) => text!(lead, " and its exit cannot be read: ", error.to_string()),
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
        let Some(mut live) = self.live.take() else {
            return Text::new();
        };
        if live.status.is_some() {
            return Text::new();
        }
        match live.child.try_wait() {
            Ok(Some(_)) => return Text::new(),
            Ok(None) => {}
            Err(error) => {
                return text!(
                    "; the exit of `python3` cannot be read, so the module did not signal it: ",
                    error.to_string()
                );
            }
        }
        if let Err(error) = live.child.kill() {
            return text!("; `python3` cannot be stopped: ", error.to_string());
        }
        match live.child.wait() {
            Ok(_) => text!("; the module sent SIGKILL to `python3` and reaped it"),
            Err(error) => text!(
                "; the module sent SIGKILL to `python3`, whose exit cannot be read: ",
                error.to_string()
            ),
        }
    }

    fn live(&self) -> &Live {
        self.live.as_ref().expect("an open handle holds its child")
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

/// Whether a read or a write that failed with `error` is tried again after the next poll.
fn retried(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

/// `ending` is the words for how the child ended: its exit status or the signal that ended it.
fn ending(status: ExitStatus) -> Text {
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
fn nonblocking(fd: RawFd) -> io::Result<()> {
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
    // SAFETY: `fcntl` with `F_DUPFD_CLOEXEC` takes a descriptor `fd` owns and an integer.
    let copy = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) };
    if copy == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `copy` is a new descriptor that nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

/// `inherited` makes the child keep `descriptor` open across its `exec`; the parent's copy stays
/// close-on-exec.
fn inherited(command: &mut Command, descriptor: RawFd) {
    // SAFETY: the hook runs in the forked child before `exec` and calls only `fcntl`, which is
    // async-signal-safe; the error path reads `errno` alone. The closure owns its one integer.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(descriptor, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
