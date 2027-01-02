//! `lookups FILE [HEADER ...] --libraries [LIBRARY ...] --packages [PACKAGE ...]` asks the build
//! host for each development file its operands name and prints each probe that failed.
//!
//! `crates/spdk-sys/native/install.sh build` starts the word ahead of its clone with the lookups
//! of the pinned DPDK's configuration that the host of each install record answers with "found",
//! rows H1 to H3 of the script's head comment. One probe stands for each operand:
//!
//! - a HEADER: the compiler preprocesses the text of Meson's `cc.has_header`, which asks
//!   `__has_include("HEADER")` where the compiler defines that operator and includes
//!   `<HEADER>` where it does not. With the operator the probe tells whether the header is
//!   present and reads none of its contents, so a header that is found counts as held whatever
//!   its own text does, as the configuration counts it;
//! - a LIBRARY: the compiler links a program of no statement with `-lLIBRARY` into FILE, as
//!   `cc.find_library` does. FILE is an output: the link writes it in the place of a file that
//!   stands under that name, so a caller names a path of a scratch directory;
//! - a PACKAGE: `pkg-config --exists PACKAGE`.
//!
//! Each probe starts under the variables of [`KEPT`] alone, as the word `cleared` starts
//! `configure`. The compiler is the first word of `CC`, or `cc` where `CC` is unset or holds no
//! word, and the further words of `CC` follow it. The value's words are parted at spaces, tabs
//! and line feeds and no quoting is read: the pinned build's own first calls of the compiler
//! expand `$CC` unquoted, `scripts/detect_cc.sh` at line 87 to read the compiler's kind
//! (`$CC -v`) and `configure` at line 183 to read its machine (`$CC -dumpmachine`), so a probe
//! starts the compiler on the words those calls get. A `CC` that needs a quoted blank is not
//! served: that build fails at its first step whatever a probe does. A probe takes no word of
//! `CFLAGS` or of `LDFLAGS`: the probes stand for the lookups of the bundled DPDK's
//! configuration, which SPDK's `dpdkbuild/Makefile` starts at line 229 with `CC` and with
//! compile and link arguments of its own (`-Dc_args`, `-Dc_link_args`), so that configuration
//! reads neither variable, and a header or a library that the host reaches through one of them
//! alone is one the configuration does not find. The compiler reads a probe's text on standard
//! input and `pkg-config` reads nothing there.
//!
//! A probe asks the host for its operand byte for byte: a HEADER's bytes stand in the probe's
//! text as they were given, and the printed name alone is the lossy form of one that is no
//! UTF-8. An operand that no probe can carry, or that the word's one line of result cannot, is
//! the usage at exit 2, ahead of the first probe:
//! a HEADER that holds `>`, `"`, a line feed or a carriage return, each of which ends the name
//! inside the probe's text, since the preprocessor reads a carriage return as the end of a line
//! as well; a HEADER whose probe's text is longer than [`TEXT`] bytes; a LIBRARY or a PACKAGE
//! that holds a line feed or a carriage return, which would part the result's line where the
//! word names its probe; and a PACKAGE whose first byte is `-`, which `pkg-config` reads as an
//! option.
//!
//! Ahead of its first probe the word asks this host once whether it lets the word end a
//! probe's process group. [`stop_group`] holds a probe's program by a process descriptor and
//! asks the kernel through it, so on a host that refuses `pidfd_open`, or whose `waitid`
//! through a process descriptor reports no ended child, as a kernel older than Linux 5.4 or a
//! process policy that answers that wait with `ECHILD`, the stop ends ahead of any signal and
//! a probe's compiler runs on. The word therefore starts a witness, a child whose only call is
//! its own end: it opens a process descriptor on that child, waits by the child's id until the
//! child has ended, and asks `waitid` through the descriptor. The host passes only where that
//! wait reports that the child has ended. `ECHILD` for the ended child that the word holds
//! unreaped, a child reported as running, an error, and a wait that a signal interrupts 32
//! times in a row each refuse. The word reaps the witness on every road, behind a pass and
//! behind a refusal. The one signal of the question is SIGKILL to a witness that has not ended
//! within ten seconds, and it goes through the witness's descriptor: no signal goes to a
//! process group by its number ahead of the answer. Where the host refuses, the word starts no
//! probe and exits 1 with one line on standard error that names the failed step and Linux 5.4,
//! the least kernel of the stop. [`failed`] asks the question itself and [`probed`] takes its
//! answer, so no caller of either starts a probe on a host that has not passed.
//!
//! No probe holds the word. The word writes a probe's text in one write, and a text of at most
//! [`TEXT`] bytes fits the smallest buffer Linux gives a pipe, so the write returns whether or
//! not the probe reads. Each probe's program leads a session and a process group of its own
//! and runs under [`LIMIT`], which counts from a reading of the clock ahead of its start: its
//! standard output goes nowhere, and a thread of the word reads its standard error to its end
//! and keeps the first [`KEPT_BYTES`] bytes of it. The limit does not bound the start itself:
//! the call that starts a program returns only once the program is loaded, and the word reads
//! the clock and a recorded signal behind that return. The word waits for the program's exit, for
//! the limit or for a SIGINT, SIGTERM or SIGHUP, which it records, and then ends the probe's
//! process group through the crate's group stop, [`stop_group`], whichever of the three came:
//! SIGTERM and then SIGKILL to the group in immediate succession, and a reap of the program
//! bounded by [`REAP`]. The program stays unreaped until that stop, so its id names its group
//! when the signals go out. A compiler that the probe's program started and waits on, and a
//! process it left behind in its group, so end with the probe. The stop reaches the group's
//! members that the word may signal: a process that moved to a session or a group of its own,
//! or that took other credentials, can run on behind it.
//!
//! The word prints nothing and exits 0 where each probe exits 0. Where a probe exits
//! otherwise, the word prints each failed probe in the operands' order, parted by `; ` and
//! with no line feed, and exits 1 with nothing on standard error. A failed probe is named by
//! its kind, `the header NAME`, `the library NAME` or `the pkg-config metadata of NAME`, with
//! the program, its exit status and what it printed on standard error behind it in
//! parentheses. Where the program printed nothing the entry says so, and where the kept bytes
//! hold no visible character it says that of them, since the stream can hold text behind them.
//! A failed probe is not yet a file the host lacks: a link that cannot write FILE
//! exits as a link that finds no library does, and the program's own words tell the two apart.
//! A probe that does not start, whose end cannot be read, that a signal ends, that the word
//! does not see exit within [`LIMIT`] of its start, whose group the stop does not see end, or
//! whose wait a recorded signal ends has answered nothing: the word stops at it with exit 1,
//! nothing on standard output and one line on standard error that names the program and the
//! cause, which `build` reads as probes that did not run. So has a probe that exits otherwise
//! than 0 and whose standard error a process outside its group holds open to the limit; a
//! signal that the word records in that wait for the stream's end ends the wait as well.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, ChildStderr, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use self::witness::{Stoppable, stoppable};
use super::cleared::KEPT;
use super::command::USAGE;
use crate::environ::{Environ, get};
use crate::process::{
    GroupStop, GroupStopped, INTERRUPT, Interrupt, Leader, Overlong, POLL, install_handlers,
    leader_left_by, refuse_ignored_sigchld, session, spawned_hooked, stop_group,
};
use crate::tools::json_field::document::Stop;

/// The operand that opens the libraries.
const LIBRARIES: &str = "--libraries";
/// The operand that opens the packages.
const PACKAGES: &str = "--packages";
/// The program a link probe compiles.
const PROGRAM: &[u8] = b"int main(void) { return 0; }\n";
/// The longest run of one probe. A preprocessing, a link of one empty program and a query of
/// `pkg-config` each end within a second on a host that builds the pinned SPDK.
const LIMIT: Duration = Duration::from_secs(60);
/// The longest wait for the reap of a probe's program behind the SIGKILL to its group.
const REAP: Duration = Duration::from_secs(10);
/// The most bytes of a probe's text: one page of the smallest size Linux has, which the
/// buffer of every pipe holds whole.
const TEXT: usize = 4096;
/// The most bytes the word keeps of what a failed probe printed on standard error.
const KEPT_BYTES: usize = 512;

/// The witness of the group's stop: whether this host lets the word end a probe's process
/// group, read from a child of the word's own whose only call is its end.
///
/// The check stands twice in the crate: here, and as `stoppable` of `bounded_start.rs` with
/// that file's `asked`, `probed` and `reaped`. This module is a copy of that check and no call
/// of it because `crates/kestrike-tools/src/bounded_start.rs` and
/// `crates/kestrike-tools/src/process.rs` stand under `frozen_paths` of `chaos/project.yaml`,
/// and the word's file stands outside them. The row of the pair under "Rules held twice" of
/// `docs/agents/tools.md` states what both hold.
mod witness {
    use std::io;
    use std::os::fd::AsRawFd;
    use std::thread;
    use std::time::{Duration, Instant};

    use crate::process::{Held, answered, killed_through, pidfd};

    /// The longest wait for the witness's child to end, and the longest for its reap.
    const PATIENCE: Duration = Duration::from_secs(10);
    /// The most `waitid` calls of one question about the witness's child, and the most
    /// `waitpid` calls of its reap that fail with `EINTR`.
    const TRIES: usize = 32;
    /// The longest sleep between two readings of the witness's child.
    const SLEEP: Duration = Duration::from_millis(1);
    /// The least kernel on which the crate's group stop holds a probe's program: `pidfd_open`
    /// came with Linux 5.3 and `waitid` with `P_PIDFD` with Linux 5.4.
    const KERNEL: &str = "Linux 5.4";

    /// The answer of [`stoppable`] on a host that passed: a wait through a process descriptor
    /// reported an unreaped child of the word as ended. The field is private to this module,
    /// so [`stoppable`] alone makes the value, and a function that takes one starts its
    /// program behind the witness.
    pub(super) struct Stoppable(());

    /// Whether this host lets the word end a probe's process group. `stoppable` forks a child
    /// whose only call is `_exit`, calls [`ended`] on it and then [`reaped`] whatever `ended`
    /// gave, each with [`PATIENCE`]: the child is reaped behind a pass and behind a refusal.
    /// The one signal is SIGKILL through the child's descriptor to a child that has not ended;
    /// no signal goes to a process group.
    ///
    /// # Errors
    ///
    /// `stoppable` returns the sentence of a host that refuses: it says that no probe was
    /// started and names the fork's error, the error of [`ended`] or of [`reaped`], or both
    /// joined by `; `, and [`KERNEL`].
    pub(super) fn stoppable() -> Result<Stoppable, String> {
        let refused = |why: String| {
            format!(
                "this host does not let the word end a probe's process group, so no probe was \
                 started: {why}; the group's stop needs {KERNEL} or later and a process that \
                 may open a process descriptor and wait through it"
            )
        };
        // SAFETY: the child calls only the async-signal-safe `_exit` after `fork`: it
        // allocates nothing and takes no lock, so the state of this process's other threads
        // is immaterial.
        let forked = unsafe { libc::fork() };
        if forked == 0 {
            // SAFETY: `_exit` is async-signal-safe and terminates the child immediately.
            unsafe { libc::_exit(0) }
        }
        if forked < 0 {
            let error = io::Error::last_os_error();
            return Err(refused(format!("the witness cannot fork: {error}")));
        }
        match (ended(forked, PATIENCE), reaped(forked, PATIENCE)) {
            (Ok(()), Ok(())) => Ok(Stoppable(())),
            (Err(why), Ok(())) | (Ok(()), Err(why)) => Err(refused(why)),
            (Err(end), Err(reap)) => Err(refused(format!("{end}; {reap}"))),
        }
    }

    /// `asked` calls [`answered`] with `WNOHANG`, again while a call returns `EINTR`, up to
    /// [`TRIES`] calls in total, and returns the last call's answer.
    fn asked(kind: libc::idtype_t, id: libc::id_t) -> io::Result<Held> {
        let mut answer = answered(kind, id, libc::WNOHANG);
        for _ in 1..TRIES {
            match &answer {
                Err(error) if error.raw_os_error() == Some(libc::EINTR) => {
                    answer = answered(kind, id, libc::WNOHANG);
                }
                _ => break,
            }
        }
        answer
    }

    /// `ended` opens a process descriptor on `child`, then polls `child` by its id until the
    /// wait reports that `child` has ended, at pauses that double from 50 microseconds up to
    /// [`SLEEP`]. It then makes through the descriptor the wait that the stop makes first on a
    /// leader's descriptor, `waitid` with `WEXITED | WNOWAIT | WNOHANG`, and succeeds where
    /// that wait reports the end. The caller reaps `child`.
    ///
    /// # Errors
    ///
    /// `ended` returns the sentence of the failed step: a descriptor that does not open; a
    /// wait by the id that fails or finds `child` reaped; a `child` still running at
    /// `patience`, to which `ended` then sends SIGKILL through the descriptor; and a wait
    /// through the descriptor that fails, answers `ECHILD` or reports a running child. A wait
    /// that returns `EINTR` [`TRIES`] times in a row is a failed wait.
    fn ended(child: libc::pid_t, patience: Duration) -> Result<(), String> {
        const UNSTOPPABLE: &str = "so no stop could signal a probe";
        let id = child.unsigned_abs();
        let descriptor = pidfd(id).map_err(|error| {
            format!("a process descriptor cannot be opened, {UNSTOPPABLE}: {error}")
        })?;
        let killed = || match killed_through(&descriptor) {
            Ok(()) => String::new(),
            Err(error) => format!("; SIGKILL to it failed: {error}"),
        };
        let begun = Instant::now();
        let mut pause = Duration::from_micros(50);
        loop {
            match asked(libc::P_PID, id) {
                Ok(Held::Ended(_)) => break,
                Ok(Held::Gone) => return Err("another waiter reaped the witness".to_owned()),
                Ok(Held::Running) if begun.elapsed() < patience => {}
                Ok(Held::Running) => {
                    let (seconds, killed) = (patience.as_secs(), killed());
                    return Err(format!(
                        "the witness did not end within {seconds} seconds{killed}"
                    ));
                }
                Err(error) => {
                    let killed = killed();
                    return Err(format!("the wait for the witness failed: {error}{killed}"));
                }
            }
            thread::sleep(pause);
            pause = (pause * 2).min(SLEEP);
        }
        let through = "waitid on a process descriptor";
        let id = libc::id_t::try_from(descriptor.as_raw_fd()).expect("an open descriptor");
        match asked(libc::P_PIDFD, id) {
            Ok(Held::Ended(_)) => Ok(()),
            Ok(Held::Gone) => Err(format!(
                "{through} answered ECHILD for an ended child that is held unreaped, \
                 {UNSTOPPABLE}"
            )),
            Ok(Held::Running) => Err(format!(
                "{through} reported a running child for an ended one, {UNSTOPPABLE}"
            )),
            Err(error) => Err(format!("{through} failed, {UNSTOPPABLE}: {error}")),
        }
    }

    /// `reaped` calls `waitpid` with `WNOHANG` on `child`, a forked child of this process, at
    /// pauses that double from 50 microseconds up to [`SLEEP`], until a call reaps the child.
    ///
    /// # Errors
    ///
    /// `reaped` returns `Err` when `patience` expires with `child` unreaped or `waitpid` fails
    /// with an error other than `EINTR`. The stop reaps its leader through `waitpid`, so the
    /// refusal stands where the fallback reaps the child. A `waitpid` failure other than
    /// `ECHILD` or `EINTR` selects the fallback, and so does the last of [`TRIES`] failures
    /// with `EINTR`: `reaped` then polls a consuming `waitid` with `WEXITED | WNOHANG` on the
    /// child's id. `reaped` returns the saved `waitpid` error as soon as `waitid` reaps
    /// `child`; if the timeout check fires first, `reaped` appends the timeout message.
    fn reaped(child: libc::pid_t, patience: Duration) -> Result<(), String> {
        let begun = Instant::now();
        let mut pause = Duration::from_micros(50);
        let (mut failed, mut interrupted) = (None::<String>, 1);
        loop {
            if let Some(failed) = &failed {
                // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through
                // a pointer to a local that outlives the call; `si_pid` reads the id `waitid`
                // set for a reaped child, or the zero it left for a child with no end to
                // collect yet.
                let (found, reaped) = unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    let options = libc::WEXITED | libc::WNOHANG;
                    let found = libc::waitid(libc::P_PID, child.unsigned_abs(), &mut info, options);
                    (found, info.si_pid())
                };
                if found == 0 && reaped == child {
                    return Err(failed.clone());
                }
            } else {
                // SAFETY: a null status pointer makes `waitpid` store nothing, and `child` is
                // the id of a child that this process forked.
                let waited = unsafe { libc::waitpid(child, std::ptr::null_mut(), libc::WNOHANG) };
                if waited == child {
                    return Ok(());
                }
                let error = io::Error::last_os_error();
                if waited < 0 && error.kind() == io::ErrorKind::Interrupted && interrupted < TRIES {
                    interrupted += 1;
                } else if waited < 0 {
                    let refusal = format!("the witness cannot be reaped by waitpid: {error}");
                    if error.raw_os_error() == Some(libc::ECHILD) {
                        return Err(refusal);
                    }
                    failed = Some(refusal);
                }
            }
            if begun.elapsed() >= patience {
                let seconds = patience.as_secs();
                let stayed = format!("the witness stayed unreaped for {seconds} seconds");
                return Err(failed.map_or(stayed.clone(), |failed| format!("{failed}; {stayed}")));
            }
            thread::sleep(pause);
            pause = (pause * 2).min(SLEEP);
        }
    }
}

/// The text of the probe of `header`, as Meson's `cc.has_header` writes it for a header of no
/// prefix: a presence test where the compiler defines `__has_include`, and the header's
/// inclusion where it does not.
fn presence(header: &[u8]) -> Vec<u8> {
    [
        b"#ifdef __has_include\n #if !__has_include(\"".as_slice(),
        header,
        b"\")\n  #error \"Header '",
        header,
        b"' could not be found\"\n #endif\n#else\n #include <",
        header,
        b">\n#endif\n",
    ]
    .concat()
}

/// The words of the variable `name` of `environ`, parted at spaces, tabs and line feeds.
fn parted(environ: &Environ, name: &str) -> Vec<OsString> {
    let value = get(environ, name).map(OsString::as_os_str);
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\n');
    let words = value.unwrap_or_default().as_bytes().split(blank);
    let word = |word: &[u8]| OsStr::from_bytes(word).to_os_string();
    words.filter(|word| !word.is_empty()).map(word).collect()
}

/// What a failed probe printed on standard error, as the word shows it behind the probe's exit
/// status: the kept bytes on one line, each control character as a space and the blanks at
/// either end cut. A stream of no byte reads as the words that the probe printed nothing, and
/// kept bytes of no visible character as the words that say so of their count, since the
/// stream can hold text behind them.
fn printed(stderr: &[u8]) -> String {
    let shown = |letter: char| if letter.is_control() { ' ' } else { letter };
    let line: String = String::from_utf8_lossy(stderr).chars().map(shown).collect();
    match (stderr.len(), line.trim()) {
        (0, _) => " and printed nothing".to_owned(),
        (count, "") => format!(" and printed no visible character in its first {count} bytes"),
        (_, line) => format!(": {line}"),
    }
}

/// Reads `stream`, a probe's standard error, to its end on a thread of its own and sends its
/// first [`KEPT_BYTES`] bytes: the bytes behind them are read and dropped, so the probe meets
/// no full pipe and the word holds no more of the stream than those first bytes.
///
/// # Errors
///
/// `kept` returns the error of a thread that does not start.
fn kept(stream: Option<ChildStderr>) -> io::Result<Receiver<io::Result<Vec<u8>>>> {
    let (found, finds) = mpsc::channel();
    thread::Builder::new().spawn(move || {
        let mut first = Vec::new();
        let read = stream.map_or(Ok(0), |mut stream| {
            let bound = u64::try_from(KEPT_BYTES).unwrap_or(u64::MAX);
            let kept = stream.by_ref().take(bound).read_to_end(&mut first);
            kept.and_then(|_| io::copy(&mut stream, &mut io::sink()))
        });
        // The receiver is gone where the word took a probe's end without its text.
        let _ = found.send(read.map(|_| first));
    })?;
    Ok(finds)
}

/// Ends the process group that `child` leads, through the crate's group stop: SIGTERM and then
/// SIGKILL to the group in immediate succession, and a reap of the leader bounded by [`REAP`].
/// The status is the reap's, which is the leader's own where it exited ahead of the stop.
///
/// # Errors
///
/// `ended` returns the sentence of a stop that did not reap the leader: the group may still
/// hold a process.
fn ended(child: &mut Child, named: &str) -> Result<ExitStatus, String> {
    let stop = GroupStop::new(Duration::ZERO, None, Some(REAP), POLL);
    let left = match stop_group(child, &stop) {
        Ok(GroupStopped::Reaped(status)) => return Ok(status),
        Ok(GroupStopped::Running) => {
            format!("its program stayed unreaped {REAP:?} behind the group's SIGKILL")
        }
        Ok(GroupStopped::ReapedElsewhere) => "another waiter reaped its program".to_owned(),
        Err(error) => format!("the stop failed: {error}"),
    };
    Err(format!(
        "the process group of the probe {named} was not seen to end: {left}, so a process of \
         it may still run"
    ))
}

/// The exit status the word takes of the probe `named`, which began at `begun` under `limit`.
/// `exited` is the clock's reading behind the wait that found the probe's program exited,
/// `None` where the wait ended with the program running, and `status` is what the reap behind
/// the group's stop gave. `judged` reads no clock: an exit that the word saw more than `limit`
/// behind `begun` is no answer, whatever its status, since the group's stop has run by then
/// and a build that went on would count a probe past its limit as one that passed.
///
/// # Errors
///
/// `judged` returns the sentence of a probe not seen to exit within `limit` of `begun`, and of
/// one whose program a signal ended.
fn judged(
    named: &str,
    limit: Duration,
    begun: Instant,
    exited: Option<Instant>,
    status: ExitStatus,
) -> Result<i32, String> {
    if !exited.is_some_and(|seen| seen.duration_since(begun) <= limit) {
        return Err(format!(
            "the probe {named} ran past its limit of {limit:?} and its process group was ended"
        ));
    }
    let code = status.code();
    code.ok_or_else(|| format!("the probe {named} ended otherwise than by an exit: {status}"))
}

/// What the probe `program`, started with `arguments` under exactly the variables of `environ`,
/// failed with, or `None` where it exits 0: the program, its exit status and what it printed on
/// standard error, as [`printed`] shows the first [`KEPT_BYTES`] bytes of it. With a `text`, of
/// [`TEXT`] bytes at the most, the program reads it on standard input; one that ends without
/// reading it leaves a closed pipe, and its exit status alone counts.
///
/// `_host` is the witness's answer for this host, which [`stoppable`] alone gives: `probed` is
/// the one function of the word that starts a probe's program, so no program starts on a host
/// that has not passed the witness.
///
/// The program leads a session and a process group of its own, and `limit` counts from a
/// reading of the clock ahead of its start. The wait ends at the program's exit, at the limit
/// or at a signal that `interrupt` records, and every end then goes through [`ended`], with
/// the program held unreaped until that stop so that its id names its group: no process that
/// the program started and left in its group runs behind the probe, whichever way it ended.
/// Where the program exits otherwise than 0, the wait for the rest of its standard error ends
/// at the stream's end, at the limit or at a signal that `interrupt` records.
///
/// # Errors
///
/// `probed` returns the sentence of a probe that answered nothing: one that does not start,
/// whose end or whose standard error cannot be read, that [`judged`] refuses, whose group
/// [`ended`] did not see end, or whose wait a recorded signal ended.
fn probed(
    _host: &Stoppable,
    environ: &Environ,
    program: &OsStr,
    arguments: &[OsString],
    text: Option<&[u8]>,
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<Option<String>, String> {
    let named = program.to_string_lossy();
    let signalled = |signal: i32| format!("signal {signal} ended the wait for the probe {named}");
    if let Some(signal) = interrupt.recorded() {
        return Err(signalled(signal));
    }
    let input = || match text {
        Some(_) => Stdio::piped(),
        None => Stdio::null(),
    };
    let begun = Instant::now();
    let cutoff = begun.checked_add(limit);
    let cutoff = cutoff.ok_or_else(|| format!("the clock does not hold the limit {limit:?}"))?;
    let started = spawned_hooked(program, environ, Overlong::Skipped, &mut |command| {
        command.args(arguments).stdin(input());
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        session(command);
        Ok(())
    });
    let mut child =
        started.map_err(|error| format!("the probe {named} does not start: {error}"))?;
    if let (Some(mut pipe), Some(text)) = (child.stdin.take(), text) {
        // The pipe's buffer holds the whole text, so the write returns with the probe's read or
        // without it, and the pipe closes behind it.
        let _ = pipe.write_all(text);
    }
    let reader = kept(child.stderr.take());
    let recorded = || interrupt.recorded().is_some();
    let waited = leader_left_by(child.id(), Some(cutoff), POLL, &recorded);
    let seen = Instant::now();
    if matches!(waited, Ok(Leader::Reaped)) {
        return Err(format!(
            "another waiter reaped the probe {named}, so a process of its group may still run"
        ));
    }
    let status = ended(&mut child, &named)?;
    let waited =
        waited.map_err(|error| format!("the end of the probe {named} cannot be read: {error}"))?;
    if let Some(signal) = interrupt.recorded() {
        return Err(signalled(signal));
    }
    let exited = (waited == Leader::Exited).then_some(seen);
    let code = judged(&named, limit, begun, exited, status)?;
    if code == 0 {
        return Ok(None);
    }
    let unread = |why: &dyn Display| {
        format!("what the probe {named} printed on standard error cannot be read: {why}")
    };
    // A probe that exits 0 has answered above, with a reader of its standard error or without.
    let reader = reader.map_err(|error| {
        unread(&format_args!(
            "the thread that reads it did not start, and a probe that exits 0 keeps its answer \
             without it: {error}"
        ))
    })?;
    // Behind the group's stop the stream ends unless a process outside the group holds it. The
    // wait for its end reads the recorded signal at each pause, as the wait for the program does.
    let first = loop {
        let left = cutoff.saturating_duration_since(Instant::now());
        match reader.recv_timeout(left.min(POLL)) {
            Ok(first) => break first.map_err(|error| unread(&error))?,
            Err(RecvTimeoutError::Timeout) if !left.is_zero() => {}
            Err(_) => {
                return Err(unread(&format_args!(
                    "it did not end within the limit of {limit:?}"
                )));
            }
        }
        if let Some(signal) = interrupt.recorded() {
            return Err(signalled(signal));
        }
    };
    if let Some(signal) = interrupt.recorded() {
        return Err(signalled(signal));
    }
    Ok(Some(format!("{named} exited {code}{}", printed(&first))))
}

/// The probes of `headers`, `libraries` and `packages` that fail on a host that starts its
/// programs under `environ`, in that order, each by its kind and name with what [`probed`]
/// gives for it in parentheses. A link writes its program to `file`, and each probe runs under
/// `limit` and ends at a signal that `interrupt` records. `failed` asks [`stoppable`] once,
/// ahead of its first probe, and hands each probe the answer.
///
/// # Errors
///
/// `failed` returns the refusal of [`stoppable`], with no probe started, and the sentence of
/// the first probe that answered nothing, as [`probed`] gives it.
pub(crate) fn failed(
    environ: &Environ,
    file: &OsStr,
    headers: &[OsString],
    libraries: &[OsString],
    packages: &[OsString],
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<Vec<String>, String> {
    let mut compiler = parted(environ, "CC");
    if compiler.is_empty() {
        compiler.push("cc".into());
    }
    let host = stoppable()?;
    let compiled = |more: &[&[OsString]], text: &[u8]| {
        let mut arguments = compiler[1..].to_vec();
        arguments.extend(more.iter().flat_map(|words| words.iter().cloned()));
        probed(
            &host,
            environ,
            &compiler[0],
            &arguments,
            Some(text),
            limit,
            interrupt,
        )
    };
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    let mut failed = Vec::new();
    let preprocess = words(&["-E", "-x", "c", "-"]);
    for header in headers {
        if let Some(why) = compiled(&[&preprocess], &presence(header.as_bytes()))? {
            failed.push(format!("the header {} ({why})", header.to_string_lossy()));
        }
    }
    for library in libraries {
        let mut named = OsString::from("-l");
        named.push(library);
        let output = [OsString::from("-x"), "c".into(), "-o".into(), file.into()];
        if let Some(why) = compiled(&[&output, &words(&["-"]), &[named]], PROGRAM)? {
            failed.push(format!("the library {} ({why})", library.to_string_lossy()));
        }
    }
    for package in packages {
        let asked = [OsString::from("--exists"), package.clone()];
        let program = OsStr::new("pkg-config");
        if let Some(why) = probed(&host, environ, program, &asked, None, limit, interrupt)? {
            let package = package.to_string_lossy();
            failed.push(format!("the pkg-config metadata of {package} ({why})"));
        }
    }
    Ok(failed)
}

/// Whether a probe can carry each of `headers` and `packages` as it was given, and the word's
/// one line of result each of `libraries` and `packages`. A header's name
/// stands in the probe's text between quotes and between `<` and `>` on one line, so one that
/// holds `>`, `"`, a line feed or a carriage return, which the preprocessor reads as the end
/// of a line as well, asks for another file; a header whose probe's text is longer than
/// [`TEXT`] bytes is one that a probe could leave unread with the word's write of it waiting;
/// a library or a package that holds a line feed or a carriage return would part the line on
/// which the word names its failed probe;
/// and `pkg-config` takes a word that opens with `-` as an option and answers for no package.
fn carried(headers: &[OsString], libraries: &[OsString], packages: &[OsString]) -> bool {
    let parts = |byte: &u8| matches!(byte, b'\n' | b'\r');
    let ends = |byte: &u8| matches!(byte, b'>' | b'"') || parts(byte);
    let cut = |header: &OsString| {
        let name = header.as_bytes();
        name.iter().any(ends) || presence(name).len() > TEXT
    };
    let parted = |name: &OsString| name.as_bytes().iter().any(parts);
    let option = |package: &OsString| package.as_bytes().first() == Some(&b'-');
    !headers.iter().any(cut)
        && !libraries.iter().chain(packages).any(parted)
        && !packages.iter().any(option)
}

/// `lookups` answers the word for FILE and the operands behind it. Ahead of its first probe it
/// installs the crate's handlers of SIGINT, SIGTERM and SIGHUP, which record a signal: a probe
/// leads a session of its own, which a signal to the word's process group does not reach, and
/// the word ends the probe's group at the record. Behind the handlers [`failed`] asks
/// [`stoppable`] once, ahead of the first probe.
///
/// # Errors
///
/// `lookups` returns `Stop::exit(2, USAGE)` for operands without `--libraries` or without
/// `--packages` behind it and for an operand that no probe or no line of result can carry, a
/// refusal where SIGCHLD
/// is ignored, since the status of no probe could be read, or where the handlers are not
/// installed, the refusal of [`stoppable`] with no probe started, a refusal with the sentence of a
/// probe that answered nothing, and exit 1 with the failed probes on standard output where one
/// fails.
pub fn lookups(file: &OsStr, operands: &[OsString]) -> Result<String, Stop> {
    let usage = || Stop::exit(2, USAGE);
    let at = |mark: &str, words: &[OsString]| words.iter().position(|word| word == mark);
    let libraries = at(LIBRARIES, operands).ok_or_else(usage)?;
    let (headers, rest) = (&operands[..libraries], &operands[libraries + 1..]);
    let packages = at(PACKAGES, rest).ok_or_else(usage)?;
    let (libraries, packages) = (&rest[..packages], &rest[packages + 1..]);
    if !carried(headers, libraries, packages) {
        return Err(usage());
    }
    refuse_ignored_sigchld().map_err(Stop::refused)?;
    install_handlers().map_err(|error| {
        Stop::refused(format!("the signal handlers are not installed: {error}"))
    })?;
    let kept = |name: &&str| env::var_os(name).map(|value| (OsString::from(name), value));
    let environ: Environ = KEPT.iter().filter_map(kept).collect();
    let failed = failed(
        &environ, file, headers, libraries, packages, LIMIT, &INTERRUPT,
    )
    .map_err(Stop::refused)?;
    if failed.is_empty() {
        return Ok(String::new());
    }
    Err(Stop::exit(1, "").after(failed.join("; ")))
}

#[cfg(test)]
#[path = "lookups_tests.rs"]
mod tests;
