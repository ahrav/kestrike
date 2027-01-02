//! The two children that answer the driver's asks of the volume's statistics page, one for the
//! open of the saturation's span and one for its close, and the form an answer is held to.
//!
//! Each child is `/bin/sh -c 'read -r go && exec "$0" "$@"' COMMAND EDGE RUN`: `COMMAND` is
//! the path the settings file names as `page_command`, `EDGE` is `open` or `close`, and `RUN`
//! is the plan's run. Its standard input is a pipe, its standard output one end of a socket
//! pair whose other end this program reads without blocking, and its standard error
//! `/dev/null`, since a shell that cannot run the command prints the command's path there.
//! An ask writes one line into its edge's pipe and closes the pipe. The waiting shell then
//! becomes the command, which finds its standard input at its end. The ask then looks at the
//! child until a look finds the command ended or its wait passes. A look reads the command's
//! status and then, without blocking, all that the socket holds, and the answer is what the
//! socket gave up to the look that finds the end: it is taken where that status is 0 and the
//! bytes are one reading of that edge in the form. The socket is read no more behind that
//! look. So a process that the command left behind with its standard output can write into
//! the socket behind the look, where nothing reads it, or ahead of it among the command's
//! own bytes, which spoils the group or passes as a part of it: a command leaves no other
//! writer of its standard output, and this module cannot tell one.
//!
//! The form is the raw volume case's own spelling, with no space, each line ended by a line
//! feed, and the edge's own word in `page`. A reading that returned a page is three lines,
//! `{"page":EDGE,"asked_us":N,"returned_us":N,"sequence":N,"read":{"ops":N,"bytes":N,
//! "time_us":N},"write":{"ops":N,"bytes":N,"time_us":N},"exceeded":{"volume_iops_us":N,
//! "volume_throughput_us":N,"instance_iops_us":N,"instance_throughput_us":N}}`,
//! `{"page_read_latency":[[N,N,C],...]}` and `{"page_write_latency":[[N,N,C],...]}`: each
//! number in its own digits within `u64`, and each histogram at most 64 bins of three
//! numbers, the count within `u32`. A reading that gave none is the one line
//! `{"page":EDGE,"state":STATE,"failed":REASON}`, with a state of the closed set and a reason
//! of one character or more that holds no quote, no backslash and no control character.
//!
//! Invariants owned by this module:
//!
//! - NO PROCESS BEHIND THE START: [`Children::start`] creates both children, and the program
//!   calls it ahead of its client's start. An ask creates none: the shell that waited becomes
//!   the command. So the program copies its address space at no time from that start on.
//! - A CHILD THAT A WAIT CAN READ: the program calls [`Children::start`] only behind a read
//!   of the disposition of `SIGCHLD` that shows it neither ignored nor set with
//!   `SA_NOCLDWAIT`, which its `started` makes ahead of the first child: under either the
//!   system reaps an ended child by itself, no wait reads its status, and its number can
//!   name another process. The read is of that instant. A disposition that is set behind
//!   it, and a child that another wait of the process reaped, leave a wait with no child to
//!   read, and [`waited`] states what an ask and a drop make of that answer.
//! - NO CHILD OUTLIVES ITS RUN: this holds for a run that returns or unwinds. A child whose
//!   ask gave no answer is killed, where a wait finds it running, and reaped as the ask
//!   returns. The drop of a child that was not asked closes its pipe, which ends a shell
//!   that waits, and kills and reaps the child where a wait finds it running; the drop of
//!   [`Children`] drops both. A child that a wait reaped or found gone is sent no signal,
//!   since the system may have given its number to another process. A signal whose action
//!   ends the program runs no drop: a shell that still waits then reads the end of its
//!   input, which closes with the program, and ends by itself, and a command that had begun
//!   runs on to its own end. The launcher of a measured run ends what such an end leaves. A
//!   process that the command itself started is the command's to end at every end: this
//!   program knows none.
//! - A BOUNDED ASK: an ask returns once a look finds the command ended, or once a look finds
//!   it running and the caller's clock then reads the wait or more behind its first reading,
//!   which stands behind the ask's line. The wait so bounds how long the program looks, and
//!   not which ended command it takes: a look reads the status ahead of the clock, so the
//!   answer of a command that ran longer than the wait is taken where a look finds it ended.
//!   A child that the system no longer holds counts as ended, with a status that nothing
//!   shows to be 0, as [`waited`] reads the wait's answer. Between two looks the thread parks
//!   for one millisecond, and what a command that still runs wrote is no answer once it is
//!   more than 16 KiB.
//! - ONLY THE FORM: an ask hands over an answer as the lines [`formed`] took and no other, so
//!   no line of a command reaches the samples file outside the form.
//! - NO BYTE OF THE PATH: no sentence and no line that this module itself forms holds a byte
//!   of the command's path, which is a value of the settings file. Two places hold the path
//!   all the same. The lines of an answer are handed over as the command gave them, so a
//!   command that names its own path in a reason puts it into the samples file. And the path
//!   is a word of each waiting shell's command line and of the command's own, which another
//!   user of the host can read under `/proc`.

use std::io::{self, Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use super::client::Bound;

/// The wait of an ask, in microseconds of the caller's clock: how long an ask looks at a
/// command that has not ended.
pub(crate) const WAIT_US: u64 = 20_000_000;

/// The most bytes an answer holds.
const ANSWER_MAX: usize = 16 * 1024;

/// The most bins a histogram of a page holds, the raw volume case's bound.
const BINS_MAX: usize = 64;

/// The states of a reading that gave no page, the closed set of the raw volume case's `state`.
const STATES: [&str; 5] = ["unanswered", "out-of-sequence", "unasked", "lost", "failed"];

/// The pause between two looks at a child that has not ended.
const PAUSE: Duration = Duration::from_millis(1);

/// What a waiting shell runs: it reads the ask's line and becomes the command, with the edge
/// and the run as the command's words. A pipe that closes with no line ends the shell.
const WAITS: &str = r#"read -r go && exec "$0" "$@""#;

/// A page's first line behind the word of its edge, with `#` in the place of each number.
const COUNTS: &str = r##"","asked_us":#,"returned_us":#,"sequence":#,"read":{"ops":#,"bytes":#,"time_us":#},"write":{"ops":#,"bytes":#,"time_us":#},"exceeded":{"volume_iops_us":#,"volume_throughput_us":#,"instance_iops_us":#,"instance_throughput_us":#}}"##;

/// No answer: the ask's line was not written.
const NO_ASK: &str = "page_command took no ask";

/// No answer: a look found the command running as the clock read the wait or more behind
/// its first reading.
const PASSED: &str = "page_command passed its wait";

/// No answer: the command ended with a status above 0 or by a signal, or the system holds no
/// status of it, which is not shown to be 0.
const STATUS: &str = "page_command ended with another status than 0";

/// No answer: the command's bytes are no reading of the edge in the form, more than
/// [`ANSWER_MAX`] bytes and bytes that are not read among them.
const FORM: &str = "page_command answered outside the form";

/// The word of the edge at `bound` of the saturation's span.
fn word(bound: Bound) -> &'static str {
    match bound {
        Bound::Begin => "open",
        Bound::End => "close",
    }
}

/// What stands behind the number that opens `text`, where it is one digit or more with no
/// zero ahead of another digit and spells a number at or under `max`.
fn number(text: &str, max: u64) -> Option<&str> {
    let rest = text.trim_start_matches(|digit: char| digit.is_ascii_digit());
    let number = &text[..text.len() - rest.len()];
    let own = number == "0" || !number.starts_with('0');
    let within = number.parse().is_ok_and(|number: u64| number <= max);
    (own && within).then_some(rest)
}

/// Whether `text` is `form` with a number in the place of each `#`, within `u64`, and of each
/// `%`, within `u32`, as [`number`] takes one.
fn numbered(text: &str, form: &str) -> bool {
    let mut rest = Some(text);
    for part in form.split_inclusive(['#', '%']) {
        let (spelled, max) = match (part.strip_suffix('#'), part.strip_suffix('%')) {
            (Some(spelled), _) => (spelled, Some(u64::MAX)),
            (_, Some(spelled)) => (spelled, Some(u64::from(u32::MAX))),
            _ => (part, None),
        };
        rest = rest.and_then(|rest| rest.strip_prefix(spelled));
        if let Some(max) = max {
            rest = rest.and_then(|rest| number(rest, max));
        }
    }
    rest == Some("")
}

/// Whether `line` is the line of the histogram `name`: at most [`BINS_MAX`] bins, each two
/// bounds within `u64` and a count within `u32`.
fn binned(line: &str, name: &str) -> bool {
    // A line that holds a bin opens `[[` once, and `],[` stands between each two bins.
    let bins = line.matches("[[").count() + line.matches("],[").count();
    let form = || format!("{{\"{name}\":[{}]}}", vec!["[#,#,%]"; bins].join(","));
    bins <= BINS_MAX && numbered(line, &form())
}

/// Whether `line` is the one line of a reading of the edge `word` that gave no page.
fn pageless(line: &str, word: &str) -> bool {
    let reason = STATES.iter().find_map(|state| {
        let opens = format!("{{\"page\":\"{word}\",\"state\":\"{state}\",\"failed\":\"");
        line.strip_prefix(&opens[..])?.strip_suffix("\"}")
    });
    let escaped = |held: char| held == '"' || held == '\\' || held.is_control();
    reason.is_some_and(|reason| !reason.is_empty() && !reason.contains(escaped))
}

/// ONLY THE FORM: the lines of `answer`, each without its line feed, where `answer` is at
/// most [`ANSWER_MAX`] bytes and one reading of the edge at `bound` in the form the module's
/// text states, and `None` for every other answer.
pub(crate) fn formed(answer: &[u8], bound: Bound) -> Option<Vec<String>> {
    let text = std::str::from_utf8(answer).ok();
    let text = text.filter(|_| answer.len() <= ANSWER_MAX)?;
    let lines: Vec<&str> = text.strip_suffix('\n')?.split('\n').collect();
    let word = word(bound);
    let taken = match lines[..] {
        [counts, read, write] => {
            numbered(counts, &format!("{{\"page\":\"{word}{COUNTS}"))
                && binned(read, "page_read_latency")
                && binned(write, "page_write_latency")
        }
        [line] => pageless(line, word),
        _ => false,
    };
    taken.then(|| lines.into_iter().map(str::to_owned).collect())
}

/// Appends to `answer` what `from` holds, without blocking, until `answer` holds more than
/// [`ANSWER_MAX`] bytes. Returns false where a read fails.
fn look(from: &mut UnixStream, answer: &mut Vec<u8>) -> bool {
    let mut bytes = [0; 4096];
    while answer.len() <= ANSWER_MAX {
        match from.read(&mut bytes) {
            Ok(0) => return true,
            Ok(count) => answer.extend_from_slice(&bytes[..count]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return true,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// What one wait that does not block makes of an ask.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Waited {
    /// Whether the system holds the child no more: the wait reaped it or found none. Its
    /// number may name another process from here on, so it is sent no signal.
    pub(super) reaped: bool,
    /// The ask's end by the command's status: none while the command runs, `Ok` behind an
    /// end with status 0, whose bytes are then read as the answer, and otherwise the reason
    /// of no answer.
    pub(super) ended: Option<Result<(), &'static str>>,
}

/// What `answer`, the answer of a child's wait that does not block, makes of an ask. A child
/// that the system no longer holds has ended, and its status, which nothing gives, is not
/// shown to be 0: the system reaps a child by itself where `SIGCHLD` is ignored or set with
/// `SA_NOCLDWAIT`, and the wait then answers that no child stands. The program makes its
/// children only where a read ahead of the first shows neither, so that answer is of a
/// disposition that was set behind the read, or of a child that another wait of the process
/// reaped. Every other status that is not read is none, and the command counts as running.
pub(super) fn waited(answer: io::Result<Option<ExitStatus>>) -> Waited {
    let (reaped, ended) = match answer {
        Ok(None) => (false, None),
        Ok(Some(status)) if status.success() => (true, Some(Ok(()))),
        Ok(Some(_)) => (true, Some(Err(STATUS))),
        Err(error) if error.raw_os_error() == Some(libc::ECHILD) => (true, Some(Err(STATUS))),
        Err(_) => (false, None),
    };
    Waited { reaped, ended }
}

/// One child, from its start to its end: the shell that waits, with the pipe of its ask as
/// its standard input, and this program's end of the socket pair that the child writes into.
struct Edge {
    child: Child,
    answer: UnixStream,
    /// Whether a wait reaped the child or found none, as [`Waited::reaped`] states it.
    reaped: bool,
}

impl Edge {
    /// Starts the shell that waits to become `command` with the words `word` and `run`.
    fn start(command: &Path, word: &str, run: &str) -> io::Result<Edge> {
        let (answer, written) = UnixStream::pair()?;
        answer.set_nonblocking(true)?;
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", WAITS]).arg(command).args([word, run]);
        shell.stdin(Stdio::piped()).stderr(Stdio::null());
        let child = shell.stdout(OwnedFd::from(written)).spawn()?;
        Ok(Edge {
            child,
            answer,
            reaped: false,
        })
    }

    /// A BOUNDED ASK: writes the ask's line, closes the pipe and looks at the child until a
    /// look finds the command ended, or finds it running with `now_us` at `wait_us` or more
    /// behind its first reading.
    ///
    /// # Errors
    ///
    /// The reason of no answer. The child is then killed, where a wait finds it running, and
    /// reaped as the call returns.
    fn asked(
        mut self,
        bound: Bound,
        wait_us: u64,
        now_us: impl Fn() -> u64,
    ) -> Result<Vec<String>, &'static str> {
        // The pipe closes behind the line, with the closure's return.
        let pipe = self.child.stdin.take();
        if !pipe.is_some_and(|mut pipe| pipe.write_all(b"go\n").is_ok()) {
            return Err(NO_ASK);
        }
        let (began_us, mut answer) = (now_us(), Vec::new());
        loop {
            // The status is read ahead of the socket, so the look that finds the command
            // ended holds every byte the command wrote.
            let Waited { reaped, ended } = waited(self.child.try_wait());
            self.reaped = reaped;
            let read = look(&mut self.answer, &mut answer);
            match ended {
                Some(Err(reason)) => return Err(reason),
                Some(Ok(())) => return formed(&answer, bound).filter(|_| read).ok_or(FORM),
                None if !read || answer.len() > ANSWER_MAX => return Err(FORM),
                None => {}
            }
            if now_us().saturating_sub(began_us) >= wait_us {
                return Err(PASSED);
            }
            std::thread::park_timeout(PAUSE);
        }
    }
}

impl Drop for Edge {
    /// NO CHILD OUTLIVES ITS RUN: closes the pipe where it is open, and kills and reaps the
    /// child where a wait finds it running. A child that a wait reaped or found gone is sent
    /// no signal: the system may have given its number to another process.
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        if !self.reaped && !waited(self.child.try_wait()).reaped {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The two children of one run, each until its ask, with the wait of an ask.
pub(crate) struct Children {
    open: Option<Edge>,
    close: Option<Edge>,
    wait_us: u64,
}

impl Children {
    /// NO PROCESS BEHIND THE START: starts the child of the open and the child of the close,
    /// each waiting to become `command` with its edge's word and `run`. An ask looks for
    /// `wait_us` at a command that has not ended.
    ///
    /// # Errors
    ///
    /// The system's word for a socket pair, a pipe or a child that is not made. A child that
    /// started ahead of the fault has ended.
    pub(crate) fn start(command: &Path, run: &str, wait_us: u64) -> io::Result<Children> {
        let open = Edge::start(command, word(Bound::Begin), run)?;
        let close = Edge::start(command, word(Bound::End), run)?;
        Ok(Children {
            open: Some(open),
            close: Some(close),
            wait_us,
        })
    }

    /// Asks the child of the edge at `bound` and returns the lines of its answer, on the
    /// clock `now_us`, as [`Edge::asked`] does. An edge takes one ask.
    ///
    /// # Errors
    ///
    /// The reason of no answer, in words that hold no byte of the command's path.
    pub(crate) fn ask(
        &mut self,
        bound: Bound,
        now_us: impl Fn() -> u64,
    ) -> Result<Vec<String>, &'static str> {
        let edge = match bound {
            Bound::Begin => self.open.take(),
            Bound::End => self.close.take(),
        };
        edge.ok_or(NO_ASK)?.asked(bound, self.wait_us, now_us)
    }
}
