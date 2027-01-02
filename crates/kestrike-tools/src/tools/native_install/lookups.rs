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
//! asks the kernel through it, so on a host that refuses `pidfd_open`, or whose `waitid` takes
//! no `P_PIDFD`, as a kernel older than Linux 5.4, the stop refuses ahead of any signal and a
//! probe's compiler runs on. The word opens a process descriptor on itself and asks `waitid`
//! through it once: the word is no child of itself, so a kernel that takes the question answers
//! `ECHILD`. Where either call is refused the word starts no probe and exits 1 with one line
//! on standard error that names the call, its error and Linux 5.4, the least kernel of the
//! stop. The question starts no process and sends no signal. A child of the word that ends by
//! itself would show the two calls on a child as well, and would be a process started on a
//! host whose stop is not yet known to work, so the word asks of itself.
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
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, ChildStderr, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use super::cleared::KEPT;
use super::command::USAGE;
use crate::environ::{Environ, get};
use crate::process::{
    GroupStop, GroupStopped, Held, INTERRUPT, Interrupt, Leader, Overlong, POLL, answered,
    install_handlers, leader_left_by, pidfd, refuse_ignored_sigchld, session, spawned_hooked,
    stop_group,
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
/// The least kernel on which the crate's group stop holds a probe's program: `pidfd_open` came
/// with Linux 5.3 and `waitid` with `P_PIDFD` with Linux 5.4.
const KERNEL: &str = "Linux 5.4";

/// Whether this host lets the word end a probe's process group, asked of the word's own
/// process with the two calls that [`stop_group`] makes ahead of its first signal: the open of
/// a process descriptor and one `waitid` through it. The word is no child of itself, so
/// `ECHILD`, which reads as [`Held::Gone`], is the answer of a kernel that takes the question.
/// The question starts no process and sends no signal.
///
/// # Errors
///
/// `stoppable` returns the sentence of a host that refuses either call: it names the call, its
/// error and [`KERNEL`], and says that no probe was started.
fn stoppable() -> Result<(), String> {
    let refused = |call: &str, why: &dyn Display| {
        format!(
            "this host does not let the word end a probe's process group, so no probe was \
             started: {call}: {why}; the group's stop needs {KERNEL} or later and a process \
             that may open a process descriptor"
        )
    };
    let own = pidfd(std::process::id()).map_err(|error| refused("pidfd_open", &error))?;
    let id = libc::id_t::try_from(own.as_raw_fd()).expect("an open descriptor");
    let through = "waitid on a process descriptor";
    loop {
        match answered(libc::P_PIDFD, id, libc::WNOHANG) {
            Ok(Held::Gone) => return Ok(()),
            Ok(held) => {
                let why = format_args!("it answered {held:?} for a process that is no child");
                return Err(refused(through, &why));
            }
            Err(error) if error.raw_os_error() == Some(libc::EINTR) => {}
            Err(error) => return Err(refused(through, &error)),
        }
    }
}

/// What `probes` gives behind the question `stoppable`, which is asked once and ahead of
/// them: where it refuses, no probe starts.
///
/// # Errors
///
/// `behind` returns the refusal of `stoppable`, or the error of `probes`.
fn behind<T>(
    stoppable: impl FnOnce() -> Result<(), String>,
    probes: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    stoppable()?;
    probes()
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
/// `limit` and ends at a signal that `interrupt` records.
///
/// # Errors
///
/// `failed` returns the sentence of the first probe that answered nothing, as [`probed`]
/// gives it.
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
    let compiled = |more: &[&[OsString]], text: &[u8]| {
        let mut arguments = compiler[1..].to_vec();
        arguments.extend(more.iter().flat_map(|words| words.iter().cloned()));
        probed(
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
        if let Some(why) = probed(environ, program, &asked, None, limit, interrupt)? {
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
/// the word ends the probe's group at the record. Behind the handlers and ahead of the first
/// probe it asks [`stoppable`] once.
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
    let probes = || {
        failed(
            &environ, file, headers, libraries, packages, LIMIT, &INTERRUPT,
        )
    };
    let failed = behind(stoppable, probes).map_err(Stop::refused)?;
    if failed.is_empty() {
        return Ok(String::new());
    }
    Err(Stop::exit(1, "").after(failed.join("; ")))
}

#[cfg(test)]
#[path = "lookups_tests.rs"]
mod tests;
