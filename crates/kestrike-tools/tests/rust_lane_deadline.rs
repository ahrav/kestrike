//! The `step`, `deadline`, and `on_signal` tests run selected function bodies from `scripts/rust-lane.sh` under
//! `bash -c` with the environment from [`Lane::command`].
//! Past its bound a shell gets `SIGKILL`
//! by its own id alone. The [`Lane`] of a case lives until its last assertion, and its drop ends
//! each process its scans find and pin with the case's marker. The other cases drive this file's
//! helpers on planted inputs, and one starts the `toolchains` lane through [`Lane::start`], whose
//! runner sends the lane's group `SIGKILL` once the lane has ended, with `COPY_PID` naming an
//! unmarked bystander that the case holds, releases and reaps itself.

#![cfg(target_os = "linux")]

use std::cell::Cell;
use std::ffi::OsStr;
use std::fmt::{self, Display};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use kestrike_tools::shell;
use kestrike_tools::text::Text;

use crate::pre_push_checks::push::{Run, signal, top, which};
use crate::process_support::{Pinned, Stat};
use crate::restart::{Start, bounded, executable, own_proc, started_again, waitable};
use crate::rust_lane::tool::{staying, supervising, unread};
use crate::rust_lane::tree::{EVIDENCE_LIMIT, Tree};
use crate::rust_lane::{Lane, scanned};

/// A single monotonic timeout bounds a stopped shell's run, the compile of [`threaded`],
/// [`await_untracked`], the timer control's wait for `timing`, and the `COPY_PID` case
/// from one reading before the lane's start through the bystander's end. Each wait passes or
/// fails by the event it waits for, and the bound ends a hang.
const HANG: Duration = Duration::from_secs(120);

/// The bound of the steps' shell, on the monotonic clock from a reading before its start.
const STEPS: Duration = Duration::from_secs(120);

/// The pause between two looks of this file's polls: at a shell, a child, a file or the scan.
const LOOK: Duration = Duration::from_millis(10);

/// Where a shell's standard output and standard error go.
#[derive(Clone, Copy)]
enum Streams {
    Piped,
    Null,
}

pub(crate) fn lane_script() -> String {
    let path = top().join("scripts/rust-lane.sh");
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `cut` returns each function `names` lists, in that order, from the text `\nNAME() {` of
/// `script` through the next `\n}\n`. It panics if either delimiter is missing.
pub(crate) fn cut(script: &str, names: &[&str]) -> String {
    names
        .iter()
        .map(|name| {
            let opening = format!("\n{name}() {{");
            let (_, after) = script
                .split_once(&opening)
                .unwrap_or_else(|| panic!("the lane script defines {name}"));
            let (body, _) = after
                .split_once("\n}\n")
                .unwrap_or_else(|| panic!("{name} of the lane script ends at a line `}}` alone"));
            format!("{name}() {{{body}\n}}\n")
        })
        .collect()
}

/// `quoted` writes `word` as one word of a shell program, inside `'...'` where it holds a code
/// point outside `_@%+=:,./-`, ASCII letters and digits.
fn quoted(word: &str) -> String {
    shell::join(&[Text::from(word)]).to_string()
}

/// `quoted_path` writes `path` as one word of a shell program. It panics where `path` is not
/// UTF-8, since the program it joins is a `String`.
fn quoted_path(path: &Path) -> String {
    let text = path
        .to_str()
        .unwrap_or_else(|| panic!("{} is not UTF-8", path.display()));
    quoted(text)
}

/// `lines_of` splits `text` at each line boundary that Python's `str.splitlines` names.
fn lines_of(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(Text::to_string)
        .collect()
}

fn directory(lane: &Lane, name: &str) -> PathBuf {
    let path = lane.path(name);
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path
}

fn bash(lane: &Lane, program: &str) -> Command {
    let mut command = lane.command("bash");
    command.args(["-c", program]).stdin(Stdio::null());
    command
}

fn drained(stream: Option<impl Read + Send + 'static>) -> Option<JoinHandle<Vec<u8>>> {
    stream.map(|mut stream| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream
                .read_to_end(&mut bytes)
                .expect("the shell's stream reads");
            bytes
        })
    })
}

fn joined(reader: Option<JoinHandle<Vec<u8>>>) -> String {
    let bytes = reader.map_or_else(Vec::new, |reader| {
        reader.join().expect("the stream's reader ends")
    });
    String::from_utf8(bytes).expect("the shell's stream is UTF-8")
}

/// `waited` starts `command` and returns once the shell has exited and both stream readers have
/// finished. Each poll reads the shell's status and the readers' state and then compares the time
/// elapsed since a reading taken before the start with `limit`. When a poll reads `limit` as
/// elapsed, `waited` panics with `reason`, a run that poll found complete included, and the
/// unwinding drops the [`HeldChild`].
///
/// # Panics
///
/// `waited` panics where [`waitable`] fails, where the shell cannot start or be waited for, where
/// a stream contains invalid UTF-8, and when a poll reads `limit` as elapsed.
fn waited(
    command: Command,
    streams: Streams,
    limit: Duration,
    reason: &(impl Display + ?Sized),
) -> Run {
    watched(command, streams, limit, reason, None)
}

/// `stopped` sends the shell `TERM` at the first poll that finds `ready` and otherwise waits as
/// [`waited`] does. Each poll calls `try_wait` before checking `ready`, and the `TERM` follows a
/// `try_wait` that found the shell unreaped, so its ID still names the shell.
///
/// # Panics
///
/// `stopped` panics as [`waited`] does. It also panics if `try_wait` reports that the shell exited
/// before `stopped` sent `TERM`, and if `ready` is missing once [`PAUSED`] has elapsed.
fn stopped(command: Command, ready: &Path, reason: &str) -> Run {
    watched(command, Streams::Piped, PAUSED, reason, Some(ready))
}

/// Where `ready` is `Some`, the first poll that finds that file sends the shell one `TERM`.
/// A wait that fails formats `reason` at that poll, so a `reason` that reads a file of the case
/// shows what the file holds by then.
fn watched(
    mut command: Command,
    streams: Streams,
    limit: Duration,
    reason: &(impl Display + ?Sized),
    mut ready: Option<&Path>,
) -> Run {
    let (out, err) = match streams {
        Streams::Piped => (Stdio::piped(), Stdio::piped()),
        Streams::Null => (Stdio::null(), Stdio::null()),
    };
    let begun = Instant::now();
    let mut shell = started(command.stdout(out).stderr(err));
    let child = &mut shell.0;
    let stdout = drained(child.stdout.take());
    let stderr = drained(child.stderr.take());
    loop {
        let status = child.try_wait().expect("the shell is waited for");
        if let Some(marker) = ready {
            if let Some(status) = status {
                panic!("{reason}: the shell ended at {status} ahead of its stop");
            }
            let seen = settled(
                present(marker).then_some(()),
                begun.elapsed(),
                limit,
                reason,
            );
            if seen.is_some() {
                signal(child.id(), libc::SIGTERM);
                ready = None;
            }
        }
        let read = [&stdout, &stderr]
            .iter()
            .all(|reader| reader.as_ref().is_none_or(JoinHandle::is_finished));
        let complete = status.filter(|_| read);
        if let Some(status) = settled(complete, begun.elapsed(), limit, reason) {
            return Run {
                code: status.code(),
                stdout: joined(stdout),
                stderr: joined(stderr),
            };
        }
        thread::sleep(LOOK);
    }
}

/// `settled` returns `sample`, a poll's reading, where `elapsed`, measured after that reading, is
/// under `limit`, and panics with `reason` otherwise. A poll that calls it accepts an event only
/// when it observes the event inside the bound.
fn settled<T>(
    sample: Option<T>,
    elapsed: Duration,
    limit: Duration,
    reason: &(impl Display + ?Sized),
) -> Option<T> {
    assert!(elapsed < limit, "{reason}: the wait passed {limit:?}");
    sample
}

/// `SETTLE` gives the shell time to exit after [`continued`] first observes the stand-in stopped.
const SETTLE: Duration = Duration::from_secs(1);

/// `continued` pins the stand-in by the ID in `tool` through a pidfd, then sends the shell `TERM`
/// once `ready` exists. At a poll that reads the stand-in stopped and the shell unreaped, with
/// [`SETTLE`] passed since the first poll that read the stand-in stopped, `continued` sends the
/// stand-in `CONT` through the pidfd. It returns once the shell has exited and both stream readers
/// have finished.
///
/// # Panics
///
/// `continued` panics if shell startup or polling fails, if a poll reports shell exit before its
/// `TERM`, if a poll reads [`PAUSED`] as elapsed, if the stand-in cannot be pinned or its record
/// read, and if the pidfd's `CONT` reaches no process or fails.
fn continued(lane: &Lane, mut command: Command, ready: &Path, reason: &str) -> Run {
    let begun = Instant::now();
    let mut shell = started(command.stdout(Stdio::piped()).stderr(Stdio::piped()));
    let child = &mut shell.0;
    let stdout = drained(child.stdout.take());
    let stderr = drained(child.stderr.take());
    let mut tool: Option<(libc::pid_t, Pinned)> = None;
    let mut halted: Option<Instant> = None;
    let mut resumed = false;
    loop {
        let status = child.try_wait().expect("the shell is waited for");
        match (&tool, status) {
            (None, Some(status)) => {
                panic!("{reason}: the shell ended at {status} ahead of its stop")
            }
            (None, None) => {
                let seen = settled(
                    present(ready).then_some(()),
                    begun.elapsed(),
                    PAUSED,
                    reason,
                );
                if seen.is_some() {
                    let id: libc::pid_t =
                        lane.read("tool").trim().parse().expect("the tool's number");
                    let marker = OsStr::new(lane.marker());
                    let pinned = Pinned::carrying(id, "RUNNER_TRACKING_ID", marker)
                        .unwrap_or_else(|error| panic!("{reason}: the tool is pinned: {error}"));
                    signal(child.id(), libc::SIGTERM);
                    tool = Some((id, pinned));
                }
            }
            (Some((id, pinned)), None) if !resumed => {
                let record = Stat::read(*id).unwrap_or_else(|error| panic!("{reason}: {error}"));
                let stands = !pinned.ended() && record.is_some_and(|record| record.state == b'T');
                if stands && halted.get_or_insert_with(Instant::now).elapsed() >= SETTLE {
                    let sent = pinned.signal(libc::SIGCONT);
                    assert!(
                        matches!(sent, Ok(true)),
                        "{reason}: the tool took CONT: {sent:?}"
                    );
                    resumed = true;
                }
            }
            _ => {}
        }
        let read = [&stdout, &stderr]
            .iter()
            .all(|reader| reader.as_ref().is_none_or(JoinHandle::is_finished));
        let complete = status.filter(|_| read);
        if let Some(status) = settled(complete, begun.elapsed(), PAUSED, reason) {
            return Run {
                code: status.code(),
                stdout: joined(stdout),
                stderr: joined(stderr),
            };
        }
        thread::sleep(LOOK);
    }
}

/// `HeldChild` owns cleanup of a child started by a test case. Its drop sends `SIGKILL` after a
/// `try_wait` that returns `Ok(None)` and calls `try_wait` every [`LOOK`] until the child is
/// reaped or [`HANG`] has passed. A failed `kill`, a failed `try_wait` or a child still unreaped
/// at [`HANG`] panics; during an unwind the drop prints that failure to standard error, since a
/// second panic aborts the test executable.
struct HeldChild(Child);

impl Drop for HeldChild {
    fn drop(&mut self) {
        let Err(failure) = reaped(&mut self.0) else {
            return;
        };
        if thread::panicking() {
            eprintln!("{failure}");
        } else {
            panic!("{failure}");
        }
    }
}

/// `reaped` sends its one `kill` after a `try_wait` that found `child` unreaped, so the ID it
/// names is still the child's.
fn reaped(child: &mut Child) -> Result<(), String> {
    let begun = Instant::now();
    let mut killed = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) => {}
            Err(error) => return Err(format!("the child {} is waited for: {error}", child.id())),
        }
        if !killed {
            child
                .kill()
                .map_err(|error| format!("SIGKILL to the child {}: {error}", child.id()))?;
            killed = true;
        }
        if begun.elapsed() >= HANG {
            return Err(format!(
                "the child {} is unreaped {HANG:?} behind its SIGKILL",
                child.id()
            ));
        }
        thread::sleep(LOOK);
    }
}

/// `started` checks [`waitable`] ahead of the spawn, so the child stays unreaped until its
/// [`HeldChild`] waits for it.
fn started(command: &mut Command) -> HeldChild {
    waitable().unwrap_or_else(|why| panic!("the child is not started: {why}"));
    HeldChild(command.spawn().expect("the child starts"))
}

/// `tracked` is each process [`scanned`] finds with `lane`'s marker, with its command line: the
/// arguments joined by spaces and trimmed by the rules of Python's `str.strip`. For each id it
/// opens `/proc/<id>` once and reads `environ` and `cmdline` through that descriptor, which keeps
/// naming the process the open found when the kernel gives its id to another, so [`listed`] judges
/// the marker and the command line of one process. An open that fails with an error [`left`]
/// names skips the id; any other failed open panics.
pub(crate) fn tracked(lane: &Lane) -> Vec<(libc::pid_t, String)> {
    let token = format!("RUNNER_TRACKING_ID={}", lane.marker()).into_bytes();
    let found = scanned(lane.marker()).expect("/proc lists");
    found
        .into_iter()
        .filter_map(|pid| {
            let path = format!("/proc/{pid}");
            let held = match File::open(&path) {
                Ok(held) => held,
                Err(error) if left(&error) => return None,
                Err(error) => panic!("{path}: {error}"),
            };
            let through =
                |name: &str| fs::read(format!("/proc/self/fd/{}/{name}", held.as_raw_fd()));
            listed(&path, through("environ"), || through("cmdline"), &token)
                .map(|listed| (pid, listed))
        })
        .collect()
}

/// `left` is true for `ENOENT` and `ESRCH`, the errors of a read of a process that has left.
fn left(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

/// `listed` is the command line of the process at `path` from its `environ` read and its
/// `cmdline` read, where `environ` holds the whole entry `token`. It calls `cmdline` only behind
/// a found `token`. It returns `None` for an `environ` without `token`, for a read error [`left`]
/// names, and for `EACCES` or `EPERM` on `environ`, the errors a process of another user gives;
/// it panics on any other read error.
fn listed(
    path: &str,
    environ: io::Result<Vec<u8>>,
    cmdline: impl FnOnce() -> io::Result<Vec<u8>>,
    token: &[u8],
) -> Option<String> {
    let environ = match environ {
        Ok(environ) => environ,
        Err(error)
            if left(&error) || matches!(error.raw_os_error(), Some(libc::EACCES | libc::EPERM)) =>
        {
            return None;
        }
        Err(error) => panic!("{path}/environ: {error}"),
    };
    if !environ.split(|&byte| byte == 0).any(|entry| entry == token) {
        return None;
    }
    let listed = match cmdline() {
        Ok(listed) => listed,
        Err(error) if left(&error) => return None,
        Err(error) => panic!("{path}/cmdline: {error}"),
    };
    let spaced: Vec<u8> = listed
        .iter()
        .map(|&byte| if byte == 0 { b' ' } else { byte })
        .collect();
    let text = String::from_utf8(spaced).expect("a command line is UTF-8");
    Some(Text::from(text).strip().to_string())
}

/// `await_untracked` looks every [`LOOK`] until [`scanned`] finds at most `left` processes with
/// `lane`'s marker or [`HANG`] has passed on the monotonic clock from its first look. A process sent
/// `TERM` or `KILL` can stand in `/proc` for as long as the host takes to run it once, so the caller
/// judges the processes that remain behind this wait.
pub(crate) fn await_untracked(lane: &Lane, left: usize) {
    let begun = Instant::now();
    while scanned(lane.marker()).expect("/proc lists").len() > left && begun.elapsed() < HANG {
        thread::sleep(LOOK);
    }
}

fn took(line: &str, name: &str, limit: Option<&str>) -> Option<u64> {
    let rest = line.strip_prefix(name)?.strip_prefix(" took ")?;
    let figure = match limit {
        None => rest.strip_suffix(" s")?,
        Some(limit) => rest.strip_suffix(&format!(" s of its {limit} deadline"))?,
    };
    let digits = digits(figure);
    digits.then(|| figure.parse().ok()).flatten()
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The line that the launcher of the steps' case writes into a step's file ahead of the tool's
/// start.
const LAUNCHED: &str = "the launcher starts the tool";

/// Each step prints its own whole seconds, with its deadline where its command is `deadline`, and
/// the step whose deadline passes fails the shell with `124` in `exit.txt`. The `EXIT` trap prints
/// the shell's own `$SECONDS`, so the five figures, read from the same counter, sum to no more
/// than that last figure, which the case takes as the bound of the sum.
///
/// A step that fails prints its seconds ahead of the last lines of its file. The steps' launcher
/// is a stand-in that writes [`LAUNCHED`] to its standard output, the step's file, and then runs
/// the checkout's launcher in its own process, so the stopped step's file holds that line ahead
/// of the tool's start. The tool gives the write of each of its lines one second and goes on to
/// its stop, so its limit line stands behind [`LAUNCHED`] or is absent.
#[test]
fn a_step_states_the_seconds_it_took_beside_its_deadline() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let functions = cut(&lane_script(), &["on_signal", "deadline", "fail", "step"]);
    let launcher = lane.path("launcher");
    executable(
        &launcher,
        &format!(
            "#!/bin/bash\necho {}\nexec bash {} \"$@\"\n",
            quoted(LAUNCHED),
            quoted_path(&top().join("scripts/tool.sh"))
        ),
    );
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nCHILD= STARTING= LAUNCHER={}\n{functions}trap on_signal TERM INT\n\
         trap 'echo \"lines took $SECONDS s\"' EXIT\n\
         step slept sleep 5\nstep bounded deadline 20s true\nstep plain true\n\
         step drained deadline --drain 30s true\nstep stopped deadline 1s sleep 60\n",
        quoted_path(&launcher)
    );
    let mut command = bash(&lane, &program);
    command.current_dir(top());
    let ran = waited(command, Streams::Piped, STEPS, "the steps' shell");
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (Some(1), ""),
        "{}",
        ran.stdout
    );
    let lines = lines_of(&ran.stdout);
    let written = [LAUNCHED, "deadline: sleep passed 1s; stopping it"];
    let tail = match lines.len() {
        9 => &written[..],
        8 => &written[..1],
        _ => panic!("{}", ran.stdout),
    };
    let last = lines.len() - 1;
    let forms = [
        ("slept", None),
        ("bounded", Some("20s")),
        ("plain", None),
        ("drained", Some("30s")),
        ("stopped", Some("1s")),
    ];
    let seconds: Vec<u64> = forms
        .iter()
        .zip(&lines)
        .map(|(&(name, limit), line)| {
            took(line, name, limit).unwrap_or_else(|| panic!("{line:?}: {}", ran.stdout))
        })
        .collect();
    assert!(
        seconds[0] >= 5,
        "the step's figure holds its command's five seconds"
    );
    let whole = took(&lines[last], "lines", None)
        .unwrap_or_else(|| panic!("{:?}: {}", lines[last], ran.stdout));
    let sum = seconds
        .iter()
        .try_fold(0u64, |sum, &figure| sum.checked_add(figure))
        .expect("the figures' sum fits");
    assert!(sum <= whole, "a step states its own seconds");
    assert!(
        seconds[4] >= 1,
        "the stopped step's figure holds its deadline"
    );
    assert_eq!(
        lines[5..last - 1],
        *tail,
        "the last lines of the stopped step's file stand behind its figure: {}",
        ran.stdout
    );
    assert_eq!(
        lines[last - 1],
        "::error::stopped failed; see stopped.txt in the evidence"
    );
    assert_eq!(lane.read("evidence/exit.txt"), "124\n");
}

/// The line a stopped step prints behind its tail.
const STOPPED: &str = "::error::stopped failed; see stopped.txt in the evidence";

/// `stopped_step` runs the one step `stopped`, whose command `sleep 60` passes a deadline of one
/// second, through `step` and `deadline` of the lane script with `launcher` as the lane's
/// launcher, and returns the shell's run. The `EXIT` trap prints the shell's own seconds.
fn stopped_step(lane: &Lane, launcher: &Path) -> Run {
    let functions = cut(&lane_script(), &["on_signal", "deadline", "fail", "step"]);
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nCHILD= STARTING= LAUNCHER={}\n{functions}trap on_signal TERM INT\n\
         trap 'echo \"lines took $SECONDS s\"' EXIT\nstep stopped deadline 1s sleep 60\n",
        quoted_path(launcher)
    );
    let mut command = bash(lane, &program);
    command.current_dir(top());
    let ran = waited(command, Streams::Piped, STEPS, "the stopped step's shell");
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (Some(1), ""),
        "{}",
        ran.stdout
    );
    ran
}

/// `stopped_lines` holds the lines of [`stopped_step`]'s shell to the step's figure of a second
/// or more beside its deadline, then `tail`, then [`STOPPED`] and the shell's own seconds.
fn stopped_lines(ran: &Run, tail: &[&str]) {
    let lines = lines_of(&ran.stdout);
    assert_eq!(lines.len(), tail.len() + 3, "{}", ran.stdout);
    let figure = took(&lines[0], "stopped", Some("1s"))
        .unwrap_or_else(|| panic!("{:?}: {}", lines[0], ran.stdout));
    assert!(figure >= 1, "the stopped step's figure holds its deadline");
    let last = lines.len() - 1;
    assert_eq!(
        lines[1..last - 1],
        *tail,
        "the last lines of the stopped step's file stand behind its figure: {}",
        ran.stdout
    );
    assert_eq!(lines[last - 1], STOPPED);
    assert!(
        took(&lines[last], "lines", None).is_some(),
        "{:?}: {}",
        lines[last],
        ran.stdout
    );
}

/// A step that its deadline stops prints the tool's limit line, whole, as the last line of its
/// file, behind its figure and ahead of its error line, where the tool's write can succeed. The
/// step's file is a regular file, and the step's command is the case's own `sleep`, which stays
/// at its `TERM` until that file holds a line of the tool's, as [`staying`] states, so the tool
/// lives until its line is written. The launcher is the checkout's. A tool that writes no limit
/// line fails the case at the step's tail.
#[test]
fn a_stopped_step_prints_the_tool_s_limit_line_where_the_write_of_it_can_succeed() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    executable(&lane.bin().join("sleep"), &staying());
    let ran = stopped_step(&lane, &top().join("scripts/tool.sh"));
    stopped_lines(&ran, &["deadline: sleep passed 1s; stopping it"]);
    assert_eq!(lane.read("evidence/exit.txt"), "124\n");
}

/// A step whose tool writes its limit line where nobody reads still fails at its deadline: the
/// launcher of [`unread_launcher`] gives the tool a standard error that is a full pipe with an
/// idle reader, so the tool's write of the line does not return, the tool goes on to its
/// stop behind the second it waits, and the step's file holds no line. The step prints its
/// figure and its error line, and `exit.txt` holds `124`.
#[test]
fn a_stopped_step_whose_tool_writes_where_nobody_reads_fails_with_124_and_no_line_of_the_tool() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let (_held, taking) = crate::lane_supervise::full();
    let launcher = unread_launcher(&lane, &taking);
    let ran = stopped_step(&lane, &launcher);
    stopped_lines(&ran, &[]);
    assert_eq!(lane.read("evidence/exit.txt"), "124\n");
}

/// `unread_launcher` writes a launcher of `lane` that starts the checkout's launcher behind the
/// lines of [`unread`], so a tool it starts writes its lines to the full pipe of `taking`.
pub(crate) fn unread_launcher(lane: &Lane, taking: &File) -> PathBuf {
    let launcher = lane.path("launcher");
    executable(
        &launcher,
        &format!(
            "#!/bin/bash\n{}exec bash {} \"$@\"\n",
            unread(taking),
            quoted_path(&top().join("scripts/tool.sh"))
        ),
    );
    launcher
}

fn present(path: &Path) -> bool {
    path.try_exists()
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// `logged` is what the file `name` of `tree` holds, as a wait's reason shows it: its text, its
/// absence, or the refusal of the lane's reader. That reader takes a regular file of at most
/// [`EVIDENCE_LIMIT`] bytes and waits on no FIFO, so a reason that calls `logged` ends.
fn logged(tree: &Tree, name: &Path) -> String {
    match tree.optional(name, EVIDENCE_LIMIT) {
        Ok(Some(bytes)) => format!("the text {:?}", String::from_utf8_lossy(&bytes)),
        Ok(None) => "no file".to_owned(),
        Err(error) => format!("a file the lane's reader refuses: {error}"),
    }
}

/// `LOGGED` names the environment variable for the start's directory of the process that reads
/// the FIFO in [`a_log_that_is_a_fifo_reads_as_a_refusal_in_a_wait_s_reason`].
const LOGGED: &str = "KESTRIKE_TOOLS_RUST_LANE_LOGGED_FIFO";

/// A FIFO at a log's name reads as the reader's refusal. The read runs in a restart of this case
/// under [`Lane::run`], whose bound ends a read that waits for a writer. The restart is the
/// process that claims the start [`LOGGED`] names, so a run that inherits the two words of the
/// tree and no such start runs the case's own rows.
#[test]
fn a_log_that_is_a_fifo_reads_as_a_refusal_in_a_wait_s_reason() {
    if started_again(LOGGED).is_some() {
        let root = std::env::var_os("LOGGED_TREE").expect("the tree's place");
        let identity = std::env::var_os("LOGGED_TREE_ID").expect("the tree's identity");
        let tree = Tree::from_parent_fd(Path::new(&root), &identity).expect("the tree is held");
        println!("logged: {}", logged(&tree, Path::new("said")));
        return;
    }
    let lane = Lane::new();
    let mut fifo = lane.command("mkfifo");
    fifo.arg(lane.path("said"));
    assert_eq!(lane.run(fifo).code, Some(0));
    let mut restart = lane.command(std::env::current_exe().expect("the test's own program"));
    restart
        .args([
            "--exact",
            "rust_lane_deadline::a_log_that_is_a_fifo_reads_as_a_refusal_in_a_wait_s_reason",
            "--nocapture",
        ])
        .env("LOGGED_TREE", lane.tree().for_child())
        .env(
            "LOGGED_TREE_ID",
            lane.tree().identity().expect("the tree's identity"),
        );
    let start = Start::of(&mut restart, LOGGED);
    let run = lane.run(restart);
    assert_eq!(run.code, Some(0), "{run:?}");
    assert!(start.taken(), "the restart claimed no start: {run:?}");
    assert!(
        run.stdout
            .contains("logged: a file the lane's reader refuses: "),
        "{run:?}"
    );
}

/// A `slow/sleep 600` stand-in appears in [`tracked`]'s list under its own `Lane`'s marker with a
/// command line ending in `/sleep 600`. A second `Lane` checks marker isolation. The case waits for `timing`, which the
/// stand-in writes once its script runs, and requires the timer unreaped behind both scans, so
/// both scans read one live process.
#[test]
fn tracked_lists_a_marked_process_by_its_command_line() {
    let lane = Lane::new();
    let control = Lane::new();
    let stand_in = directory(&lane, "slow").join("sleep");
    executable(
        &stand_in,
        &format!(
            "#!/bin/bash\n: > \"$EVIDENCE/timing\"\nexec {} \"$@\"\n",
            quoted_path(&which("sleep"))
        ),
    );
    let mut command = lane.command(&stand_in);
    command
        .arg("600")
        .env("EVIDENCE", lane.dir())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let begun = Instant::now();
    let mut timer = started(&mut command);
    let pid = libc::pid_t::try_from(timer.0.id()).expect("a process id fits pid_t");
    let running = |timer: &mut HeldChild| {
        timer
            .0
            .try_wait()
            .expect("the timer is waited for")
            .is_none()
    };
    loop {
        let alive = running(&mut timer);
        let ready = present(&lane.path("timing")).then_some(());
        if settled(ready, begun.elapsed(), HANG, "the timer wrote `timing`").is_some() {
            break;
        }
        assert!(alive, "the timer ended ahead of `timing`");
        thread::sleep(LOOK);
    }
    let listed = tracked(&lane)
        .into_iter()
        .find(|&(id, _)| id == pid)
        .map(|(_, listed)| listed)
        .unwrap_or_else(|| panic!("the scan lists {pid}"));
    assert!(listed.ends_with("/sleep 600"), "{listed:?}");
    assert!(
        tracked(&control).iter().all(|&(id, _)| id != pid),
        "the second marker lists {pid}"
    );
    assert!(running(&mut timer), "the timer runs through both scans");
    drop(timer);
}

/// A lane started with `COPY_PID` naming a process of the case's own and stopped by `TERM` during
/// its `toolchains` step ends at 143, and that process still runs. The lane clears an inherited
/// `COPY_PID` at startup, so the stop handler targets only a copier the lane started. The
/// `mark`/`go` handshake lets the case send `TERM` during `toolchains`; the stand-in `rustup`
/// waits for `go` until the runner's bound ends the lane. The bystander is one `bash` blocked in
/// its `read` builtin on a pipe the case holds, and it exits 0 once it reads `go`, which the case
/// writes behind the lane's end; a `TERM` or a `KILL` from the lane ends it with a signal status
/// instead.
#[test]
fn a_stop_kills_no_process_an_inherited_copy_pid_names() {
    let lane = Lane::new();
    let mut waiting = Command::new(which("bash"));
    waiting
        .args(["-c", "read -r word && [ \"$word\" = go ]"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut bystander = started(&mut waiting);
    let mut release = bystander
        .0
        .stdin
        .take()
        .expect("the bystander's input is piped");
    let copied = bystander.0.id().to_string();
    executable(
        &lane.bin().join("rustup"),
        "#!/usr/bin/env bash\ntouch \"$LANE_MARK\"\n\
         until [ -e \"$LANE_GO\" ]; do sleep 0.05; done\n",
    );
    let root = directory(&lane, "root");
    let mut command = lane.lane(&root, &top().join("scripts/rust-lane.sh"), &["toolchains"]);
    command
        .env("COPY_PID", &copied)
        .env("LANE_MARK", lane.path("mark"))
        .env("LANE_GO", lane.path("go"));
    let begun = Instant::now();
    let running = lane.start(command);
    let mark = lane.path("mark");
    loop {
        let ended = running.ended();
        let ready = present(&mark).then_some(());
        let ready = settled(ready, begun.elapsed(), HANG, "the stand-in rustup started");
        if ended {
            let (status, stdout, stderr) = running.wait(HANG.saturating_sub(begun.elapsed()));
            panic!("the lane ended at {status} ahead of its stop: {stdout}{stderr}");
        }
        if ready.is_some() {
            break;
        }
        thread::sleep(LOOK);
    }
    let environ =
        fs::read(format!("/proc/{}/environ", running.pid())).expect("the lane's environment reads");
    let entry = format!("COPY_PID={copied}").into_bytes();
    assert!(
        environ.split(|&byte| byte == 0).any(|held| held == entry),
        "the lane starts with COPY_PID naming the bystander"
    );
    signal(running.pid(), libc::SIGTERM);
    fs::File::create_new(lane.path("go")).expect("go is made");
    let (status, stdout, stderr) = running.wait(HANG.saturating_sub(begun.elapsed()));
    settled(
        Some(()),
        begun.elapsed(),
        HANG,
        "the lane ended on its TERM",
    );
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert_eq!(lane.read("evidence/exit.txt"), "143\n");
    let killed = "the stop killed the process COPY_PID named";
    let ended = bystander.0.try_wait().expect("the bystander is waited for");
    assert!(ended.is_none(), "{killed}: {ended:?}");
    release
        .write_all(b"go\n")
        .unwrap_or_else(|error| panic!("{killed}: {error}"));
    drop(release);
    let ended = loop {
        let ended = bystander.0.try_wait().expect("the bystander is waited for");
        if let Some(ended) = settled(ended, begun.elapsed(), HANG, "the bystander read `go`") {
            break ended;
        }
        thread::sleep(LOOK);
    };
    assert_eq!(ended.code(), Some(0), "{killed}: {ended}");
}

/// `/proc/thread-self/children` lists the unreaped children of the test's own thread, a zombie
/// among them, so an equal list behind the panic shows the guard's reap of the shell. The reason
/// records the first time it is formatted: the wait formats it at the poll that fails and at no
/// earlier one, past the limit from a reading ahead of the start, so a reason that reads a
/// case's state shows that state as it stands at the failure. The case calls [`waited`], whose
/// limit is the caller's: under a longer one the shell runs to its own end and no wait fails.
#[test]
fn a_shell_past_its_limit_fails_with_its_reason_and_is_reaped() {
    let lane = Lane::new();
    let children = || {
        fs::read_to_string("/proc/thread-self/children").expect("/proc lists the thread's children")
    };
    let before = children();
    let mut command = lane.command(which("sleep"));
    command.arg("30").stdin(Stdio::null());
    let limit = Duration::from_millis(200);
    let begun = Instant::now();
    let formatted = Cell::new(None);
    let reason = fmt::from_fn(|formatter| {
        if formatted.get().is_none() {
            formatted.set(Some(begun.elapsed()));
        }
        formatter.write_str("the planted hang")
    });
    let failed = panic::catch_unwind(AssertUnwindSafe(|| {
        waited(command, Streams::Null, limit, &reason)
    }));
    let Err(payload) = failed else {
        panic!("the shell past its limit fails the wait");
    };
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(message.starts_with("the planted hang: "), "{message:?}");
    assert!(
        formatted.get().is_some_and(|at| at >= limit),
        "the wait first formats its reason at its failure: {:?}",
        formatted.get()
    );
    assert!(
        begun.elapsed() < Duration::from_secs(30),
        "the shell ran to its own end"
    );
    assert_eq!(children(), before, "the shell past its limit is reaped");
}

#[test]
fn cut_takes_each_function_through_its_first_closing_line() {
    let script = "\nfirst() {\n  one\n}\nsecond() {\n  two\n}\n}\n";
    assert_eq!(
        cut(script, &["second", "first"]),
        "second() {\n  two\n}\nfirst() {\n  one\n}\n"
    );
}

#[test]
#[should_panic(expected = "ends at a line")]
fn cut_refuses_a_function_with_no_closing_line() {
    cut("\nfirst() {\n  one\n}\nsecond() {\n  two\n", &["second"]);
}

#[test]
fn took_reads_a_step_line_whole() {
    assert_eq!(took("slept took 5 s", "slept", None), Some(5));
    assert_eq!(
        took(
            "bounded took 0 s of its 20s deadline",
            "bounded",
            Some("20s")
        ),
        Some(0)
    );
    for line in [
        "slept took 5 s ",
        " slept took 5 s",
        "slept took  s",
        "slept took +5 s",
        "slept took \u{0665} s",
        "slept took 5 s of its 20s deadline",
    ] {
        assert_eq!(took(line, "slept", None), None, "{line:?}");
    }
    assert_eq!(took("bounded took 0 s", "bounded", Some("20s")), None);
}

#[test]
#[should_panic(expected = "the lane script defines absent")]
fn cut_refuses_a_name_the_script_lacks() {
    cut("\nfirst() {\n  one\n}\n", &["absent"]);
}

#[test]
#[should_panic(expected = "is not UTF-8")]
fn quoted_path_refuses_a_path_that_is_not_utf_8() {
    use std::os::unix::ffi::OsStrExt;
    quoted_path(Path::new(std::ffi::OsStr::from_bytes(b"/scratch/\xff")));
}

#[test]
fn settled_takes_a_sample_observed_inside_its_limit_alone() {
    let limit = Duration::from_secs(1);
    let inside = limit - Duration::from_millis(1);
    assert_eq!(settled(Some(3), inside, limit, "early"), Some(3));
    assert_eq!(settled(None::<u8>, inside, limit, "early"), None);
    let late = panic::catch_unwind(|| settled(Some(3), limit, limit, "late"));
    assert!(
        late.is_err(),
        "a sample observed at the limit fails the wait"
    );
}

#[test]
fn listed_judges_the_marker_and_the_command_line_of_one_read() {
    let token = b"RUNNER_TRACKING_ID=ours";
    let marked = b"A=1\0RUNNER_TRACKING_ID=ours\0".to_vec();
    let named = || Ok(b"/bin/sleep\x00600\x00".to_vec());
    assert_eq!(
        listed("/proc/1", Ok(marked.clone()), named, token),
        Some("/bin/sleep 600".to_owned())
    );
    let other = b"RUNNER_TRACKING_ID=theirs\0".to_vec();
    let unread = || -> io::Result<Vec<u8>> { panic!("an unmarked process's command line is read") };
    assert_eq!(listed("/proc/1", Ok(other), unread, token), None);
    for code in [libc::ENOENT, libc::ESRCH, libc::EACCES, libc::EPERM] {
        let environ = Err(io::Error::from_raw_os_error(code));
        assert_eq!(listed("/proc/1", environ, unread, token), None, "{code}");
    }
    let failed = panic::catch_unwind(|| {
        listed(
            "/proc/1",
            Ok(marked.clone()),
            || Err(io::Error::from_raw_os_error(libc::EMFILE)),
            token,
        )
    });
    assert!(
        failed.is_err(),
        "a failed read of a marked process fails the scan"
    );
    let failed = panic::catch_unwind(|| {
        listed(
            "/proc/1",
            Err(io::Error::from_raw_os_error(libc::EMFILE)),
            unread,
            token,
        )
    });
    assert!(failed.is_err(), "a failed environment read fails the scan");
}

#[test]
fn a_process_that_leaves_between_two_reads_of_it_is_not_listed() {
    let token = b"RUNNER_TRACKING_ID=ours";
    let marked = b"RUNNER_TRACKING_ID=ours\0";
    for code in [libc::ENOENT, libc::ESRCH] {
        let mut read_cmdline = false;
        let gone = || {
            read_cmdline = true;
            Err(io::Error::from_raw_os_error(code))
        };
        let entry = listed("/proc/1", Ok(marked.to_vec()), gone, token);
        assert!(read_cmdline, "the marker matched before the process left");
        assert_eq!(entry, None, "cmdline failed with {code}");
    }
}

/// The bound of a shell of the pause's cases, on the monotonic clock from a reading before its
/// start.
const PAUSED: Duration = Duration::from_secs(30);

fn prelude(lane: &Lane, bodies: &str) -> String {
    format!(
        "set -Eeuo pipefail\nEVIDENCE={}\nCHILD= STARTING= LAUNCHER={}\n{bodies}trap on_signal TERM INT\n",
        quoted_path(lane.dir()),
        quoted_path(&top().join("scripts/tool.sh"))
    )
}

/// The source of a program whose first thread exits at once and whose second thread ends the
/// process with code 7 after as many milliseconds as its first argument names. With a second
/// argument the program ignores SIGTERM. From the first thread's exit to the process's end, the
/// program's record shows the state `Z` and two threads.
const THREADED: &str = r#"use std::{env, process, thread, time::Duration};

extern "C" {
    fn syscall(number: i64, ...) -> i64;
    fn signal(number: i32, handler: usize) -> usize;
}

fn main() {
    let millis: u64 = env::args().nth(1).expect("a count").parse().expect("a count");
    if env::args().nth(2).is_some() {
        unsafe { signal(15, 1) };
    }
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(millis));
        process::exit(7)
    });
    let exit = if cfg!(target_arch = "x86_64") { 60 } else { 93 };
    unsafe { syscall(exit, 0) };
    unreachable!("the exit call ends the thread")
}
"#;

/// `threaded` compiles [`THREADED`] with the `rustc` beside the test run's `cargo` and returns
/// the program's path. The compile runs through [`bounded`], which starts the compiler at the
/// head of a process group of its own and, past [`HANG`], kills that group, a helper of the
/// compiler's with it. The compiler ends by its own work, so its wait takes the file's bound
/// for a hang: a cold compiler on a loaded runner ends well inside it.
fn threaded(lane: &Lane) -> PathBuf {
    let (source, program) = (lane.path("threaded.rs"), lane.path("threaded"));
    fs::write(&source, THREADED).expect("the source is written");
    let rustc = crate::plant_runner::roots::pinned_cargo().with_file_name("rustc");
    let mut compile = Command::new(&rustc);
    compile
        .args(["--edition", "2021", "-o"])
        .arg(&program)
        .arg(&source);
    let built = bounded(compile, HANG);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    program
}

#[test]
fn a_command_whose_first_thread_has_exited_is_waited_for_once_its_last_thread_has() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let program = threaded(&lane);
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    let text = format!(
        "{}code=0\nbegan=$EPOCHREALTIME\ndeadline 30 {} 1500 || code=$?\n\
         echo \"$began $EPOCHREALTIME\"\nexit \"$code\"\n",
        prelude(&lane, &bodies),
        quoted_path(&program)
    );
    let ran = waited(bash(&lane, &text), Streams::Piped, PAUSED, "deadline");
    assert_eq!(ran.code, Some(7), "{}", ran.stderr);
    let stamps: Vec<f64> = ran
        .stdout
        .split_whitespace()
        .map(|stamp| stamp.parse().expect("a stamp is a count of seconds"))
        .collect();
    let [began, ended] = stamps[..] else {
        panic!("the shell printed two stamps: {}", ran.stdout)
    };
    assert!(
        ended - began >= 1.5,
        "deadline returned {} s behind its start, ahead of the second thread's end",
        ended - began
    );
}

#[test]
fn a_limit_in_another_form_than_the_tool_s_starts_no_command() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    let mark = lane.path("ran");
    let text = format!(
        "{}code=0\ndeadline 1line bash -c {} || code=$?\nexit \"$code\"\n",
        prelude(&lane, &bodies),
        quoted(&format!(": > {}", quoted_path(&mark)))
    );
    let ran = waited(bash(&lane, &text), Streams::Piped, PAUSED, "deadline");
    assert_eq!(
        (ran.code, ran.stderr.as_str()),
        (
            Some(125),
            "deadline: the limit 1line of bash is no count of seconds, minutes, hours or days; \
             bash is not started\n"
        ),
        "{}",
        ran.stdout
    );
    assert!(!mark.exists(), "the command ran");
}

/// The line that the grace case's command writes, from its `TERM` action, to the standard error
/// it inherits.
const SPOKEN: &str = "the command wrote to the standard error it was given";

/// Each row's command marks the tool's `TERM` in `termed`, which shows that `TERM` reached the
/// command, and [`watched`] sends the lane its stop at the first poll that finds that mark.
///
/// The stubborn command then runs on to the tool's `KILL` and ends by no clock of its own, so
/// each of its two rows lasts the tool's grace of thirty seconds: a command that left at a sign
/// of the stop would leave by itself, and the row would pass a tool that drops its group at the
/// lane's `TERM`. One stubborn row calls `deadline` bare and holds the stop of a tool that
/// writes no end record; the other asks for the tool's end record, `end`, as a lane's step does,
/// and requires `signal 9` there. The cooperative command waits for `forwarded`, which the
/// fixture's `kill` writes once the lane's handler has sent the tool's job its `TERM`, and then
/// exits 0. The tool's grace so ends early, at the command's own end with the lane's stop
/// pending, and a process that the tool leaves behind that early end stands in the scan for
/// what remains. That row's end record reads `exit 0`. The cooperative row shows the command's
/// own end and not that the tool returned early: a tool that waited its whole grace on an empty
/// group would pass it, and the cases of `lane_supervise` hold that early return.
///
/// The fixture's `kill` returns what the builtin returned whether the write of its mark
/// succeeds or fails, so the lane's handler takes the branch it takes in a lane; the case checks
/// the mark by itself. A write of the mark that does not return, as at a FIFO of its name,
/// holds the handler.
///
/// The shell's `EXIT` trap writes `leaving`: whether the tool's job still runs as the lane
/// exits. That record is the case's observation at the lane's exit. The scan follows
/// [`watched`]'s return and finds what remains of the lane by then.
///
/// The trap's action names its files through the exported `EVIDENCE`. That directory's name
/// holds a space, and `with`, the sibling of `with space`, keeps its bytes. The
/// case's launcher hands `lane-supervise` to Cargo's own build of the tool, so the row's shell
/// starts no build of the checkout's launcher, which would carry no marker of the lane. The
/// fixture's own warm-up, ahead of the row and outside its bound, still starts the checkout's
/// launcher once.
///
/// The call of `deadline` gives its two streams two regular files: its standard output to `out`
/// and its standard error to `said`. The command keeps the standard error it inherits on a
/// third descriptor and sends its own two streams to `/dev/null` at its start, so a line of
/// the shell's own, as the `Terminated` it writes for a `sleep` that `TERM` ended, reaches no
/// file of the case. Its `TERM` action writes [`SPOKEN`] to the kept descriptor, closes it and
/// then publishes `termed`, so the command writes the line once, and the write stands ahead of
/// the lane's stop and outside the trap's setup. No process of a row holds a pipe of the shell,
/// so [`watched`] returns at the shell's exit. The case requires `out` empty and compares the
/// bytes of `said` at the end with three texts: [`SPOKEN`] alone, the limit line and then
/// [`SPOKEN`], and [`SPOKEN`] and then the limit line. [`SPOKEN`] in `said` shows that the tool
/// handed its command the lane's standard error: a launch that hands the command its own
/// standard output in that place puts the line in `out`. The tool reports its limit ahead of
/// its `TERM`, through a write that it gives one second and then leaves behind, so the limit
/// line stands ahead of the command's line, behind it or nowhere, and the case holds no order
/// of the two. One reading of the clock ahead of the shell's start bounds, by [`HANG`], the
/// wait for `termed` and the wait for the shell's end, and a wait that fails shows what `said`
/// holds by then, as [`logged`] reads it.
#[test]
fn a_stop_inside_the_grace_of_a_command_past_its_limit_leaves_no_process_behind_the_lane() {
    let spoken = format!("{SPOKEN}\n");
    let accepted = [
        spoken.clone(),
        format!("{GRACE_LIMIT}{spoken}"),
        format!("{spoken}{GRACE_LIMIT}"),
    ];
    stopped_in_the_grace(&GRACE_ROWS, "", &accepted);
}

/// The tool's limit line for the command of the grace cases, with its line feed.
const GRACE_LIMIT: &str = "deadline: bash passed 1; stopping it\n";

/// A row of the grace cases: its name, its call of `deadline`, the words of the command's `TERM`
/// action behind its marks, and the end record the tool leaves, `None` for a bare `deadline`.
type GraceRow = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const GRACE_ROWS: [GraceRow; 3] = [
    (
        "a command that runs on to the tool's KILL, under a bare `deadline`",
        "deadline 1",
        "",
        None,
    ),
    (
        "a command that runs on to the tool's KILL, under a `deadline` that records its end",
        "deadline --end \"$EVIDENCE/end\" 1",
        "",
        Some("signal 9\n"),
    ),
    (
        "a command that leaves once the lane has sent the tool its TERM",
        "deadline --end \"$EVIDENCE/end\" 1",
        "; until [ -e \"$EVIDENCE/forwarded\" ]; do sleep 0.05; done; exit 0",
        Some("exit 0\n"),
    ),
];

/// `stopped_in_the_grace` runs each row of `rows`, as the case above states it, with `ahead` as
/// the lines of the launcher ahead of its own, and holds `said` at a row's end to one of the
/// texts of `accepted`.
fn stopped_in_the_grace(rows: &[GraceRow], ahead: &str, accepted: &[String]) {
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    for &(name, deadline, then, ended) in rows {
        let lane = Lane::new();
        let evidence = directory(&lane, "with space");
        fs::write(lane.path("with"), "kept\n").expect("the neighbor is written");
        let launcher = lane.path("launcher.sh");
        fs::write(&launcher, format!("{ahead}{}", supervising("exit 97\n")))
            .expect("the launcher is written");
        let termed = evidence.join("termed");
        let command = format!(
            "exec 3>&2 > /dev/null 2>&1; \
             trap 'echo {SPOKEN} >&3; exec 3>&-; : > \"$EVIDENCE/termed\"{then}' TERM; \
             while :; do sleep 0.1; done"
        );
        let text = format!(
            "{}EVIDENCE={}\nLAUNCHER={}\n\
             kill() {{ local status=0; builtin kill \"$@\" || status=$?; \
             if [ \"$status\" = 0 ] && [ \"$*\" = '-TERM %?lane-supervise' ]; then \
             true 2>/dev/null > \"$EVIDENCE/forwarded\" || :; fi; return \"$status\"; }}\n\
             leaving() {{ if builtin kill -0 '%?lane-supervise' 2>/dev/null; then echo running; \
             else echo ended; fi > \"$EVIDENCE/leaving\"; }}\ntrap leaving EXIT\n\
             {deadline} bash -c {} > \"$EVIDENCE/out\" 2> \"$EVIDENCE/said\"\n",
            prelude(&lane, &bodies),
            quoted_path(&evidence),
            quoted_path(&launcher),
            quoted(&command)
        );
        let reason = fmt::from_fn(|formatter| {
            let held = logged(lane.tree(), Path::new("with space/said"));
            write!(formatter, "{name}, with `said` holding {held}")
        });
        let ran = watched(
            bash(&lane, &text),
            Streams::Piped,
            HANG,
            &reason,
            Some(&termed),
        );
        assert_eq!(
            tracked(&lane),
            Vec::new(),
            "{name}: a process of the lane remains behind it"
        );
        assert_eq!(
            lane.read("with space/leaving"),
            "ended\n",
            "{name}: the tool's job as the lane exits"
        );
        assert_eq!(
            (ran.code, ran.stdout.as_str(), ran.stderr.as_str()),
            (Some(143), "", ""),
            "{name}"
        );
        assert!(
            evidence.join("forwarded").is_file(),
            "{name}: the fixture's `kill` wrote no mark behind the `TERM` to the tool's job"
        );
        match ended {
            Some(ended) => assert_eq!(
                lane.read("with space/end"),
                ended,
                "{name}: the command's end as the tool recorded it"
            ),
            None => assert!(
                !present(&evidence.join("end")),
                "{name}: a bare `deadline` asks for no end record"
            ),
        }
        let (said, out) = (lane.read("with space/said"), lane.read("with space/out"));
        assert!(
            accepted.contains(&said) && out.is_empty(),
            "{name}: the standard error holds {said:?} and the standard output {out:?}"
        );
        assert_eq!(lane.read("with space/exit.txt"), "143\n", "{name}");
        assert_eq!(
            lane.read("with"),
            "kept\n",
            "{name}: the sibling of the evidence's directory"
        );
    }
}

/// Where the write of the tool's limit line can succeed, the lane's standard error holds that
/// line whole. The row is the command that runs on to the tool's `KILL` under a bare
/// `deadline`: the tool lives its grace of thirty seconds behind the limit, and the thread that
/// writes its line with it, and `said` is a regular file, so the line stands in `said` by the
/// lane's end, ahead of the command's own line or behind it. A tool that writes no limit line
/// fails the case at `said`.
#[test]
fn a_stop_inside_the_grace_leaves_the_tool_s_limit_line_where_the_write_of_it_can_succeed() {
    let spoken = format!("{SPOKEN}\n");
    let accepted = [
        format!("{GRACE_LIMIT}{spoken}"),
        format!("{spoken}{GRACE_LIMIT}"),
    ];
    stopped_in_the_grace(&GRACE_ROWS[..1], "", &accepted);
}

/// A stop inside the grace of a tool that writes its limit line where nobody reads leaves no
/// process behind the lane. The launcher gives the tool a standard error that is a full pipe
/// with an idle reader, as [`unread`] states, so the tool's write of the line does not return
/// and `said` holds the command's own line alone. The row is the command that leaves once the
/// lane has sent the tool its `TERM`, and the stop is held as the case above holds it: no
/// process of the lane, the tool's job ended, `143`, and the command's end in its record.
#[test]
fn a_stop_inside_the_grace_of_a_tool_that_writes_where_nobody_reads_leaves_no_process() {
    let (_held, taking) = crate::lane_supervise::full();
    let spoken = format!("{SPOKEN}\n");
    stopped_in_the_grace(&GRACE_ROWS[2..], &unread(&taking), &[spoken]);
}

#[test]
fn a_stop_signals_and_waits_for_no_number_that_names_no_child_of_the_shell() {
    own_proc();
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    let rows = [
        (
            "a process of another parent",
            "( sleep 600 & echo $! > \"$EVIDENCE/other\"; wait ) > /dev/null 2>&1 &\n\
             until [ -s \"$EVIDENCE/other\" ]; do sleep 0.05; done\nCHILD=$(< \"$EVIDENCE/other\")\n",
        ),
        (
            "a child the shell has reaped",
            "true &\nCHILD=$!\nwait \"$CHILD\"\necho \"$CHILD\" > \"$EVIDENCE/other\"\n",
        ),
    ];
    for (name, named) in rows {
        let lane = Lane::new();
        let text = format!(
            "{}kill() {{ echo \"$*\" >> \"$EVIDENCE/signalled\"; return 1; }}\n\
             {named}builtin kill -TERM $$\nsleep 60\n",
            prelude(&lane, &bodies)
        );
        let ran = waited(bash(&lane, &text), Streams::Piped, PAUSED, name);
        let other = lane.read("other");
        let said = format!(
            "rust-lane.sh: the ID {} that the shell holds for its job %?lane-supervise names no \
             child of this shell: the lane sends no signal there\n",
            other.trim()
        );
        assert_eq!(
            (ran.code, ran.stderr.as_str()),
            (Some(143), &*said),
            "{name}"
        );
        assert_eq!(lane.read("exit.txt"), "143\n", "{name}");
        let signalled = match fs::read_to_string(lane.path("signalled")) {
            Ok(words) => Some(words),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => panic!("{name}: signalled: {error}"),
        };
        assert_eq!(signalled, None, "{name}: the handler called kill");
        let stands = Path::new("/proc").join(other.trim()).exists();
        assert_eq!(stands, name == "a process of another parent", "{name}");
    }
}

#[test]
fn a_stop_unlinks_a_fifo_or_a_linked_file_at_exit_txt_and_writes_143_to_a_file_of_its_own() {
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    let rows = [
        ("a FIFO", "mkfifo \"$EVIDENCE/exit.txt\"\n", None),
        (
            "a regular file",
            "echo 0 > \"$EVIDENCE/exit.txt\"\nln \"$EVIDENCE/exit.txt\" \"$EVIDENCE/second\"\n",
            Some("0\n"),
        ),
    ];
    for (name, planted, second) in rows {
        let lane = Lane::new();
        let text = format!(
            "{}{planted}builtin kill -TERM $$\nsleep 60\n",
            prelude(&lane, &bodies)
        );
        let ran = waited(bash(&lane, &text), Streams::Piped, PAUSED, name);
        assert_eq!((ran.code, ran.stderr.as_str()), (Some(143), ""), "{name}");
        let record = fs::symlink_metadata(lane.path("exit.txt")).expect("the exit record stands");
        assert!(record.file_type().is_file(), "{name}");
        assert_eq!(lane.read("exit.txt"), "143\n", "{name}");
        let linked = fs::read_to_string(lane.path("second")).ok();
        assert_eq!(linked.as_deref(), second, "{name}: the entry's second name");
    }
}

#[test]
fn a_stop_names_the_tool_and_the_copier_to_a_signal_by_their_jobs() {
    own_proc();
    let script = lane_script();
    let (head, _) = script
        .split_once("\nset -Eeuo pipefail\n")
        .expect("the lane script sets its options");
    let bodies = cut(&script, &["on_signal", "deadline"]);
    let unread = bodies
        .replace("/proc/self/status", "/dev/null")
        .replace("/proc/$held/stat", "/dev/null");
    assert_eq!(unread.matches("/proc/").count(), 0, "{bodies}");
    let views = [
        ("the host's /proc", &bodies, false),
        ("records that read empty", &unread, true),
    ];
    for (name, bodies, probed) in views {
        let lane = Lane::new();
        let launcher = lane.path("launcher.sh");
        // The marks stand under a directory whose name holds a space, which the quoted action of
        // the stand-in's trap must carry whole.
        let marks = directory(&lane, "with space");
        let (ready, termed) = (marks.join("ready"), marks.join("termed"));
        let standing = format!(
            "exec > /dev/null 2>&1\necho $$ > {}\ntrap {} TERM\n: > {}\n\
             while :; do sleep 0.05; [ -d \"$EVIDENCE\" ] || exit; done\n",
            quoted_path(&lane.path("tool")),
            quoted(&format!(": > {}; exit 143", quoted_path(&termed))),
            quoted_path(&ready)
        );
        fs::write(&launcher, standing).expect("the stand-in launcher is written");
        let text = format!(
            "{head}\nset -Eeuo pipefail\nexport EVIDENCE={}\nCHILD= STARTING= LAUNCHER={}\n{bodies}\
             kill() {{ printf '%s\\n' \"$*\" >> \"$EVIDENCE/kills\"; builtin kill \"$@\"; }}\n\
             trap on_signal TERM INT\ncoproc COPY {{ exec cat > /dev/null; }}\n\
             echo \"$COPY_PID\" > \"$EVIDENCE/copier\"\ndeadline 600 sleep 600\n",
            quoted_path(lane.dir()),
            quoted_path(&launcher)
        );
        let ran = stopped(bash(&lane, &text), &ready, name);
        assert_eq!((ran.code, ran.stderr.as_str()), (Some(143), ""), "{name}");
        assert_eq!(lane.read("exit.txt"), "143\n", "{name}");
        assert!(termed.exists(), "{name}: the tool got no TERM");
        let (tool, copier) = (lane.read("tool"), lane.read("copier"));
        let mut calls = Vec::new();
        for (id, call) in [
            (tool.trim(), "-TERM %?lane-supervise"),
            (copier.trim(), "-KILL %?COPY"),
        ] {
            if probed {
                calls.push(format!("-0 {id}"));
            }
            calls.push(call.to_owned());
        }
        assert_eq!(lines_of(&lane.read("kills")), calls, "{name}");
        await_untracked(&lane, 0);
        assert_eq!(tracked(&lane), Vec::new(), "{name}");
    }
}

#[test]
fn a_stop_signals_the_lane_s_jobs_beside_a_job_the_startup_file_left() {
    own_proc();
    let script = lane_script();
    let (head, _) = script
        .split_once("\nset -Eeuo pipefail\n")
        .expect("the lane script sets its options");
    let bodies = cut(&script, &["on_signal", "deadline"]);
    let lane = Lane::new();
    let (launcher, startup) = (lane.path("launcher.sh"), lane.path("startup.sh"));
    // The marks stand under a directory whose name holds a space, which the quoted actions of
    // the two traps must carry whole.
    let marks = directory(&lane, "with space");
    let (ready, termed) = (marks.join("ready"), marks.join("termed"));
    let (struck, beat) = (marks.join("struck"), marks.join("beat"));
    let standing = format!(
        "exec > /dev/null 2>&1\ntrap {} TERM\n: > {}\n\
         while :; do sleep 0.05; [ -d \"$EVIDENCE\" ] || exit; done\n",
        quoted(&format!(": > {}; exit 143", quoted_path(&termed))),
        quoted_path(&ready)
    );
    fs::write(&launcher, standing).expect("the stand-in launcher is written");
    let left = format!(
        "disown() {{ return 0; }}\n\
         ( : lane-supervise COPY; exec > /dev/null 2>&1; trap {} TERM\n\
         echo \"$BASHPID\" > {}; while :; do : > {}; sleep 0.05; done ) &\n",
        quoted(&format!(": > {}; exit", quoted_path(&struck))),
        quoted_path(&lane.path("left")),
        quoted_path(&beat)
    );
    fs::write(&startup, left).expect("the startup file is written");
    let text = format!(
        "{head}\nset -Eeuo pipefail\nexport EVIDENCE={}\nCHILD= STARTING= LAUNCHER={}\n{bodies}\
         kill() {{ printf '%s\\n' \"$*\" >> \"$EVIDENCE/kills\"; builtin kill \"$@\"; }}\n\
         trap on_signal TERM INT\ncoproc COPY {{ exec cat > /dev/null; }}\n\
         deadline 600 sleep 600\n",
        quoted_path(lane.dir()),
        quoted_path(&launcher)
    );
    let mut command = bash(&lane, &text);
    command.env("BASH_ENV", &startup);
    let ran = stopped(command, &ready, "a job of the startup file");
    assert_eq!((ran.code, ran.stderr.as_str()), (Some(143), ""));
    assert!(termed.exists(), "the tool got no TERM");
    assert_eq!(
        lines_of(&lane.read("kills")),
        ["-TERM %?lane-supervise", "-KILL %?COPY"]
    );
    // The job's loop writes `beat` behind its published number, and Bash runs a pending trap ahead
    // of the loop's next command. A fresh beat behind each of two removals, with no `struck`, so
    // shows the number published and the job at its loop with no `TERM` of the lane's pending.
    for _ in 0..2 {
        beaten(&beat, &struck, "the startup file's job behind the lane");
    }
    let other = lane.read("left");
    assert!(
        Path::new("/proc").join(other.trim()).exists() && !struck.exists(),
        "the stop reached the startup file's job"
    );
    // The job's own trap is tried behind that observation: its `TERM` creates `struck` under the
    // spaced directory, and the job exits.
    let job: libc::pid_t = other.trim().parse().expect("the job's number");
    let pinned = Pinned::carrying(job, "RUNNER_TRACKING_ID", OsStr::new(lane.marker()))
        .expect("the startup file's job is pinned");
    let sent = pinned.signal(libc::SIGTERM);
    assert!(matches!(sent, Ok(true)), "the job took TERM: {sent:?}");
    let begun = Instant::now();
    while settled(
        present(&struck).then_some(()),
        begun.elapsed(),
        PAUSED,
        "the trap of the startup file's job",
    )
    .is_none()
    {
        thread::sleep(LOOK);
    }
    await_untracked(&lane, 0);
    assert_eq!(tracked(&lane), Vec::new());
}

#[test]
fn judge_names_the_copier_to_a_signal_by_its_job_and_waits_only_behind_a_signal_it_sent() {
    let script = lane_script();
    let body = cut(&script, &["judge"]);
    let short = body.replace("read -r -t 30 -u", "read -r -t 1 -u");
    assert_ne!(short, body, "judge waits 30 seconds for the copier");
    let held = "judge: a process holds the suite's output open 30 seconds after the suite ended; \
                run.txt holds what the suite printed until now\n";
    for (name, sends) in [
        ("a signal that is sent", true),
        ("a signal that fails", false),
    ] {
        let lane = Lane::new();
        let signal = if sends {
            "builtin kill \"$@\""
        } else {
            "return 1"
        };
        let text = format!(
            "set -Eeuo pipefail\nexport EVIDENCE={}\n{short}{RUNS}\ncommit_check() {{ :; }}\n\
             fail() {{ echo \"fail: $1\" >&2; exit 1; }}\n\
             bash() {{ if [ \"$1\" = scripts/tool.sh ]; then echo judged; else command bash \"$@\"; fi; }}\n\
             kill() {{ printf '%s %s\\n' \"${{COPY_PID-}}\" \"$*\" >> \"$EVIDENCE/kills\"; {signal}; }}\n\
             wait() {{ printf '%s\\n' \"$*\" >> \"$EVIDENCE/waits\"; builtin wait \"$@\"; }}\n\
             RUN=(bash -c 'echo printed; {{ exec 2>&1; until [ -e \"$EVIDENCE/report.json\" ]; \
             do sleep 0.05; done; }} &')\njudge 600\n",
            quoted_path(lane.dir())
        );
        let ran = waited(bash(&lane, &text), Streams::Piped, PAUSED, name);
        let kills = lane.read("kills");
        let copier = kills
            .strip_suffix(" -KILL %?COPY\n")
            .unwrap_or_else(|| panic!("{name}: judge's one signal names the job: {kills:?}"));
        assert!(digits(copier), "{name}: {kills:?}");
        let (said, waits) = if sends {
            (held.to_owned(), format!("{copier}\n"))
        } else {
            let failed = format!(
                "{held}judge: the signal KILL to the job %?COPY, which the shell holds under \
                 the ID {copier}, failed: the lane waits for no end of that job\n"
            );
            (failed, String::new())
        };
        assert_eq!((ran.code, ran.stderr), (Some(0), said), "{name}");
        let waited = match fs::read_to_string(lane.path("waits")) {
            Ok(words) => words,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => panic!("{name}: waits: {error}"),
        };
        assert_eq!(waited, waits, "{name}");
        assert_eq!(lane.read("run.txt"), "printed\n", "{name}");
        assert_eq!(lane.read("exit.txt"), "0\n", "{name}");
        assert_eq!(lane.read("report.json"), "judged\n", "{name}");
        await_untracked(&lane, 0);
        assert_eq!(tracked(&lane), Vec::new(), "{name}");
    }
}

#[test]
fn a_stop_whose_tool_returns_125_ends_the_lane_with_125_and_the_interrupted_record() {
    own_proc();
    let script = lane_script();
    let (head, _) = script
        .split_once("\nset -Eeuo pipefail\n")
        .expect("the lane script sets its options");
    let bodies = cut(&script, &["on_signal", "deadline"]);
    let unread = bodies
        .replace("/proc/self/status", "/dev/null")
        .replace("/proc/$held/stat", "/dev/null");
    assert_eq!(
        (
            bodies.matches("/proc/").count(),
            unread.matches("/proc/").count()
        ),
        (2, 0),
        "{bodies}"
    );
    let views = [
        ("the host's /proc", &bodies),
        ("records that read empty", &unread),
    ];
    let rows = [
        ("a tool that exits 125", "", 125, 125, false, false),
        (
            "a tool that exits 143",
            "sleep 0.5; ",
            143,
            143,
            false,
            false,
        ),
        (
            "a tool that exits 124",
            "sleep 0.5; ",
            124,
            143,
            false,
            false,
        ),
        ("a tool that exits 1", "sleep 0.5; ", 1, 143, false, false),
        (
            "a tool that stops at TERM under job control and exits 125 once continued",
            "kill -STOP $$; ",
            125,
            125,
            true,
            false,
        ),
        (
            "a tool that exits 125 behind a second child of the shell that ends first",
            "",
            125,
            125,
            false,
            true,
        ),
    ];
    let passes = views
        .iter()
        .flat_map(|view| rows.iter().map(move |row| (view, row)));
    for (&(view, bodies), &(row, pause, code, ended, monitor, second)) in passes {
        let name = &format!("{row}, on {view}");
        let lane = Lane::new();
        let launcher = lane.path("launcher.sh");
        let ready = lane.path("ready");
        let (termed, finished) = (lane.path("termed"), lane.path("finished"));
        let (beat, ahead) = (lane.path("beat"), lane.path("ahead"));
        let held = if second {
            format!(
                "until [ -e {} ] && [ ! -e \"/proc/$SECOND\" ]; do sleep 0.01; : > {} || exit; done; ",
                quoted_path(&ahead),
                quoted_path(&beat)
            )
        } else {
            String::new()
        };
        let standing = format!(
            "exec > /dev/null 2>&1\necho $$ > {}\nstop() {{ : > {}; {held}{pause}: > {}; exit {code}; }}\n\
             trap stop TERM\n: > {}\nwhile :; do sleep 0.05; : > {} || exit; done\n",
            quoted_path(&lane.path("tool")),
            quoted_path(&termed),
            quoted_path(&finished),
            quoted_path(&ready),
            quoted_path(&beat)
        );
        fs::write(&launcher, standing).expect("the stand-in launcher is written");
        let text = format!(
            "{head}\nset -Eeuo pipefail\nEVIDENCE={}\nCHILD= STARTING= LAUNCHER={}\n{bodies}\
             trap on_signal TERM INT\n{}\
             leaving() {{ for marker in termed finished; do [ ! -e \"$EVIDENCE/$marker\" ] || echo \"$marker\"; done > \"$EVIDENCE/leaving\"; }}\n\
             trap leaving EXIT\ndeadline 600 sleep 600\n",
            quoted_path(lane.dir()),
            quoted_path(&launcher),
            if second {
                format!(
                    "( until [ -e {} ]; do sleep 0.01; [ -d \"$EVIDENCE\" ] || exit; done; : > {} ) &\n\
                     export SECOND=$!\n[ -e \"/proc/$SECOND\" ]\n",
                    quoted_path(&termed),
                    quoted_path(&ahead)
                )
            } else {
                String::new()
            }
        );
        let mut shell = bash(&lane, &text);
        let ran = if monitor {
            shell.env("SHELLOPTS", "monitor");
            continued(&lane, shell, &ready, name)
        } else {
            stopped(shell, &ready, name)
        };
        assert_eq!((ran.code, ran.stderr.as_str()), (Some(ended), ""), "{name}");
        assert_eq!(lane.read("exit.txt"), "143\n", "{name}");
        assert_eq!(
            lane.read("leaving"),
            "termed\nfinished\n",
            "{name}: the tool's markers at the lane's exit"
        );
        await_untracked(&lane, 0);
        assert_eq!(tracked(&lane), Vec::new(), "{name}");
    }
}

/// Bash runs a pending trap before the script's next command. The stand-in can finish writing a
/// beat after a `TERM` arrives, so a case calls `beaten` twice. A fresh beat after the second
/// removal shows that the stand-in reached its next command.
fn beaten(beat: &Path, stopped: &Path, reason: &str) {
    let begun = Instant::now();
    match fs::remove_file(beat) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", beat.display()),
    }
    loop {
        let written = [beat, stopped].into_iter().any(|path| {
            path.try_exists()
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        });
        if settled(written.then_some(()), begun.elapsed(), PAUSED, reason).is_some() {
            return;
        }
        thread::sleep(LOOK);
    }
}

#[test]
fn a_stop_trusts_the_tool_s_record_only_where_nstgid_holds_the_shell_s_number_alone() {
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    assert_eq!(bodies.matches("/proc/").count(), 2, "{bodies}");
    let one = r#"printf "Name:\tbash\nNStgid:\t$BASHPID\nNSpgid:\t1\n" > "$FIX/self/status""#;
    let two =
        r#"printf "Name:\tbash\nNStgid:\t$BASHPID\t$BASHPID\nNSpgid:\t1\n" > "$FIX/self/status""#;
    let other = r#"printf "Name:\tbash\nNStgid:\t1\nNSpgid:\t1\n" > "$FIX/self/status""#;
    let first = r#"printf "Name:\tbash\nNStgid:\t$BASHPID\t1\nNSpgid:\t1\n" > "$FIX/self/status""#;
    let last = r#"printf "Name:\tbash\nNStgid:\t1\t$BASHPID\nNSpgid:\t1\n" > "$FIX/self/status""#;
    let lineless = r#"printf "Name:\tbash\nNSpid:\t$BASHPID\nNSpgid:\t1\n" > "$FIX/self/status""#;
    let planted = |plant: &str| format!(r#"mkdir -m 700 "$FIX/$$" && {plant} || exit 3"#);
    let record = |parent: &str| {
        planted(&format!(
            r#"printf '%s (bash) S %s 1\n' "$$" {parent} > "$FIX/$$/stat""#
        ))
    };
    let rows = [
        (
            "one entry, the shell's, no record of the tool",
            one,
            String::new(),
            None,
        ),
        (
            "one entry, the shell's, a record that names the shell",
            one,
            record("\"$PPID\""),
            Some(143),
        ),
        (
            "one entry, the shell's, a record that names the shell, a tool that exits 125",
            one,
            record("\"$PPID\""),
            Some(125),
        ),
        (
            "one entry, the shell's, a record that names the shell, a tool that exits 126",
            one,
            record("\"$PPID\""),
            Some(126),
        ),
        (
            "one entry, the shell's, a record of another parent with the shell's number in its \
             name and its group",
            one,
            planted(r#"printf '%s (a) S %s (b) S 1 %s 1\n' "$$" "$PPID" "$PPID" > "$FIX/$$/stat""#),
            None,
        ),
        (
            "one entry, the shell's, a record whose parent's number starts with the shell's",
            one,
            record("\"${PPID}0\""),
            None,
        ),
        (
            "two entries, both the shell's",
            two,
            String::new(),
            Some(143),
        ),
        (
            "two entries, both the shell's, a record of another parent",
            two,
            record("1"),
            Some(143),
        ),
        (
            "two entries, both the shell's, a record whose open blocks",
            two,
            planted(r#"mkfifo -m 600 "$FIX/$$/stat""#),
            Some(143),
        ),
        (
            "two entries, both the shell's, a tool that exits 125",
            two,
            String::new(),
            Some(125),
        ),
        (
            "two entries, both the shell's, a tool that exits 126",
            two,
            String::new(),
            Some(126),
        ),
        (
            "two entries that differ, the shell's first",
            first,
            String::new(),
            Some(143),
        ),
        (
            "two entries that differ, the shell's first, a record of another parent",
            first,
            record("1"),
            Some(143),
        ),
        (
            "two entries that differ, the shell's last",
            last,
            String::new(),
            Some(143),
        ),
        (
            "two entries that differ, the shell's last, a record of another parent",
            last,
            record("1"),
            Some(143),
        ),
        (
            "one entry of another number",
            other,
            String::new(),
            Some(143),
        ),
        (
            "one entry of another number that starts and ends with the shell's",
            r#"printf "Name:\tbash\nNStgid:\t${BASHPID}0$BASHPID\nNSpgid:\t1\n" > "$FIX/self/status""#,
            String::new(),
            Some(143),
        ),
        (
            "one entry of another number, a record whose open blocks",
            other,
            planted(r#"mkfifo -m 600 "$FIX/$$/stat""#),
            Some(143),
        ),
        (
            "no NStgid line, a Name line that ends as the entry would",
            r#"printf "Name:\tNStgid:\t$BASHPID\nNSpid:\t$BASHPID\nNSpgid:\t1\n" > "$FIX/self/status""#,
            String::new(),
            Some(143),
        ),
        (
            "a readable status record with no NStgid line",
            lineless,
            String::new(),
            Some(143),
        ),
        (
            "a readable status record with no NStgid line, a record of another parent",
            lineless,
            record("1"),
            Some(143),
        ),
        (
            "a status record whose read fails",
            r#"mkdir -m 700 "$FIX/self/status""#,
            String::new(),
            Some(143),
        ),
        ("an absent status record", ":", String::new(), Some(143)),
    ];
    for (name, status, own, termed) in rows {
        let lane = Lane::new();
        directory(&lane, "proc");
        directory(&lane, "proc/self");
        let (tool, stop_mark, beat) = (lane.path("tool"), lane.path("stopped"), lane.path("beat"));
        let ready = lane.path("ready");
        let launcher = lane.path("launcher.sh");
        let standing = format!(
            "exec > /dev/null 2>&1\nFIX=proc\necho $$ > {}\n{own}\nstop() {{ : > {}; exit {}; }}\n\
             trap stop TERM\n: > {}\nwhile :; do sleep 0.05; : > {} || exit; done\n",
            quoted_path(&tool),
            quoted_path(&stop_mark),
            termed.unwrap_or(143),
            quoted_path(&ready),
            quoted_path(&beat)
        );
        fs::write(&launcher, standing).expect("the stand-in launcher is written");
        // A `/proc` of another PID namespace can show the shell's number in `self/stat`. Each row
        // plants that match to isolate the `NStgid` check of `self/status`.
        let text = format!(
            "set -Eeuo pipefail\nEVIDENCE={}\nCHILD= STARTING= LAUNCHER={}\n{}\
             trap on_signal TERM INT\nFIX=proc\n\
             printf '%s (bash) S 1\\n' \"$BASHPID\" > \"$FIX/self/stat\"\n{status}\n\
             deadline 600 sleep 600\n",
            quoted_path(lane.dir()),
            quoted_path(&launcher),
            bodies.replace("/proc/", "proc/")
        );
        // Planted records model the `/proc` of another PID namespace for an unprivileged case.
        let mut shell = bash(&lane, &text);
        shell.current_dir(lane.dir());
        let ran = stopped(shell, &ready, name);
        let ended = if termed == Some(125) { 125 } else { 143 };
        let said = match termed {
            Some(_) => String::new(),
            None => format!(
                "rust-lane.sh: the ID {} that the shell holds for its job %?lane-supervise names \
                 no child of this shell: the lane sends no signal there\n",
                lane.read("tool").trim()
            ),
        };
        assert_eq!(
            (ran.code, ran.stderr.as_str()),
            (Some(ended), &*said),
            "{name}"
        );
        assert_eq!(lane.read("exit.txt"), "143\n", "{name}");
        let marked = || stop_mark.try_exists().expect("the marker's path reads");
        if termed.is_some() {
            assert!(marked(), "{name}: the tool got no TERM");
            await_untracked(&lane, 0);
            assert_eq!(tracked(&lane), Vec::new(), "{name}");
        } else {
            beaten(&beat, &stop_mark, name);
            beaten(&beat, &stop_mark, name);
            assert!(!marked(), "{name}: the tool got TERM");
            let pid: libc::pid_t = lane.read("tool").trim().parse().expect("the tool's number");
            assert!(tracked(&lane).iter().any(|&(id, _)| id == pid), "{name}");
        }
    }
}

#[test]
fn a_stop_that_arrives_while_deadline_starts_the_tool_runs_once_child_names_the_tool() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    let watching = "set -T\ntrap 'echo \"${STARTING:-empty}\" >> \"$EVIDENCE/starting\"; \
                    [ -z \"$STARTING\" ] || [ -n \"${sent-}\" ] || { sent=1; kill -TERM $$; }' DEBUG\n";
    let text = format!(
        "{}{watching}deadline 600 sleep 600\n",
        prelude(&lane, &bodies)
    );
    let ran = waited(
        bash(&lane, &text),
        Streams::Piped,
        PAUSED,
        "the starting shell",
    );
    assert_eq!(ran.code, Some(143), "{}", ran.stderr);
    assert_eq!(lane.read("exit.txt"), "143\n");
    let starting = lane.read("starting");
    assert!(
        starting.lines().any(|line| line == "stopped"),
        "the handler ran its stop while STARTING was set: {starting}"
    );
    await_untracked(&lane, 0);
    assert_eq!(tracked(&lane), Vec::new(), "a process outlived the lane");
}

/// `clocked` runs `deadline 1 sleep 600` in a shell whose `SECONDS` stands one below its largest
/// value, with `ahead` as the lines between the prelude and that count, and returns the shell's
/// run. It holds the stop: the shell's exit status 124, and two stamps of the shell's own clock
/// around the call that stand a second or more apart.
fn clocked(lane: &Lane, ahead: &str) -> Run {
    let bodies = cut(&lane_script(), &["on_signal", "deadline"]);
    let text = format!(
        "{}{ahead}SECONDS=9223372036854775806\ncode=0\nbegan=$EPOCHREALTIME\n\
         deadline 1 sleep 600 || code=$?\necho \"$began $EPOCHREALTIME\"\nexit \"$code\"\n",
        prelude(lane, &bodies)
    );
    let ran = waited(bash(lane, &text), Streams::Piped, PAUSED, "deadline");
    assert_eq!(ran.code, Some(124), "{}", ran.stderr);
    let stamps: Vec<f64> = ran
        .stdout
        .split_whitespace()
        .map(|stamp| stamp.parse().expect("a stamp is a count of seconds"))
        .collect();
    let [began, ended] = stamps[..] else {
        panic!("the shell printed two stamps: {}", ran.stdout)
    };
    assert!(ended - began >= 1.0, "{}", ended - began);
    ran
}

#[test]
fn a_limit_counts_on_no_clock_of_the_shell() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let ran = clocked(&lane, "");
    // The tool gives the write of its limit line one second and goes on to its stop, so the
    // shell's standard error holds that line or nothing. The shell's exit status holds the stop.
    assert!(
        ["", "deadline: sleep passed 1; stopping it\n"].contains(&ran.stderr.as_str()),
        "{}",
        ran.stderr
    );
}

/// Where the write of the tool's limit line can succeed, the shell's standard error holds that
/// line and no other. The shell sends its standard error to the regular file `said`, and the
/// command is the case's own `sleep`, which stays at its `TERM` until that file holds a line of
/// the tool's, as [`staying`] states, so the tool lives until its line is written. A tool that
/// writes no limit line fails the case at `said`.
#[test]
fn a_limit_on_no_clock_of_the_shell_leaves_the_tool_s_line_where_the_write_of_it_can_succeed() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    executable(&lane.bin().join("sleep"), &staying());
    let ran = clocked(&lane, "exec 2> \"$EVIDENCE/said\"\n");
    assert_eq!(
        (ran.stderr.as_str(), lane.read("said").as_str()),
        ("", "deadline: sleep passed 1; stopping it\n")
    );
}

/// A limit on no clock of the shell stops its command where the tool writes its limit line to a
/// reader that takes nothing: the launcher of [`unread_launcher`] gives the tool a full pipe as
/// its standard error, the shell's own standard error stays empty, and [`clocked`] holds the
/// stop as it does where the line is written.
#[test]
fn a_limit_on_no_clock_of_the_shell_stops_a_command_whose_tool_writes_where_nobody_reads() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let (_held, taking) = crate::lane_supervise::full();
    let launcher = unread_launcher(&lane, &taking);
    let ran = clocked(&lane, &format!("LAUNCHER={}\n", quoted_path(&launcher)));
    assert_eq!(ran.stderr, "");
}

type Started<'a> = &'a [(&'a str, &'a str)];

fn started_lane(lane: &Lane, env: Started) -> (Run, Option<Vec<String>>) {
    let dump = lane.path("rustup-env");
    executable(
        &lane.bin().join("rustup"),
        "#!/usr/bin/env bash\n[ -e \"$LANE_ENV\" ] || env > \"$LANE_ENV\"\n",
    );
    let root = directory(lane, "root");
    let mut command = lane.lane(&root, &top().join("scripts/rust-lane.sh"), &["toolchains"]);
    command.envs(env.iter().copied()).env("LANE_ENV", &dump);
    let ran = lane.run(command);
    let lines = present(&dump)
        .then(|| lines_of(&fs::read_to_string(&dump).expect("the stand-in's environment reads")));
    fs::remove_dir_all(&root).expect("the lane's starting directory is removed");
    let _ = fs::remove_file(&dump);
    (ran, lines)
}

#[test]
fn a_lane_started_in_posix_mode_runs_its_commands_outside_it() {
    let lane = Lane::new();
    let rows: [Started; 2] = [
        &[("POSIXLY_CORRECT", "y"), ("SHELLOPTS", "braceexpand")],
        &[("SHELLOPTS", "posix")],
    ];
    for env in rows {
        let (ran, lines) = started_lane(&lane, env);
        assert_eq!(ran.code, Some(0), "{env:?}: {}", ran.stderr);
        let lines = lines.unwrap_or_else(|| panic!("{env:?}: the stand-in rustup did not run"));
        let options = lines
            .iter()
            .find_map(|line| line.strip_prefix("SHELLOPTS="))
            .unwrap_or_else(|| panic!("{env:?}: the lane exports SHELLOPTS: {lines:?}"));
        assert!(
            options.split(':').any(|option| option == "errexit"),
            "{env:?}: {options}"
        );
        assert!(
            !options.split(':').any(|option| option == "posix"),
            "{env:?}: {options}"
        );
        let exported: Vec<&String> = lines
            .iter()
            .filter(|line| line.starts_with("POSIXLY_CORRECT="))
            .collect();
        assert_eq!(exported, Vec::<&String>::new(), "{env:?}");
    }
}

#[test]
fn a_lane_whose_posix_mode_stays_on_refuses_to_run() {
    let lane = Lane::new();
    let script = lane_script();
    let (head, _) = script
        .split_once("\nset -Eeuo pipefail\n")
        .expect("the lane script sets its options");
    assert_eq!(head.matches("\nset +o posix\n").count(), 1, "{head}");
    let rows = [
        (head.to_owned(), 0, "posix 1\n", ""),
        (
            head.replace("\nset +o posix\n", "\n:\n"),
            2,
            "",
            "rust-lane.sh: POSIX mode stays on behind `set +o posix`; \
             a timed read of the lane can lose its timeout there\n",
        ),
    ];
    for (head, code, stdout, stderr) in rows {
        let program = format!("{head}\nshopt -qo posix\necho \"posix $?\"\n");
        let mut command = bash(&lane, &program);
        command.env("POSIXLY_CORRECT", "y");
        let ran = waited(
            command,
            Streams::Piped,
            PAUSED,
            "the head of the lane script",
        );
        assert_eq!(ran.code, Some(code), "{}", ran.stderr);
        assert_eq!(ran.stdout, stdout, "{}", ran.stderr);
        assert_eq!(ran.stderr, stderr);
    }
}

const TOKEN: &str = "token-of-the-link-s-target";

const UNSHOWN: &str = "list: list.txt in the evidence is a link or a file this step did not create; \
                       the lane prints none of its lines";

const FAILURE: &str = "::error::list failed; see list.txt in the evidence";

fn step_program(body: &str) -> String {
    let functions = cut(&lane_script(), &["fail", "step"]);
    format!("set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n{functions}{body}")
}

fn unshown(row: &str, body: &str, line: &str) {
    kept_behind(row, &step_program(body), &[line, FAILURE]);
}

fn kept_behind(row: &str, program: &str, shown: &[&str]) {
    let lane = Lane::new();
    let kept = lane.path("kept.txt");
    fs::write(&kept, format!("{TOKEN}\n")).expect("the link's target is written");
    let mut command = bash(&lane, program);
    command.env("KEPT", &kept);
    let ran = waited(command, Streams::Piped, PAUSED, "the step's shell");
    assert_eq!(ran.code, Some(1), "{row}: {}", ran.stderr);
    assert!(
        !ran.stdout.contains(TOKEN) && !ran.stderr.contains(TOKEN),
        "{row}: {}{}",
        ran.stdout,
        ran.stderr
    );
    let lines = lines_of(&ran.stdout);
    assert_eq!(
        lines[lines.len() - shown.len()..],
        *shown,
        "{row}: {}",
        ran.stdout
    );
    let target = fs::read_to_string(&kept).expect("the link's target reads");
    assert_eq!(
        target,
        format!("{TOKEN}\n"),
        "{row}: the step wrote the target"
    );
}

#[test]
fn a_failed_step_prints_no_line_of_a_file_that_a_link_at_its_log_name_reaches() {
    let made = "rm -f \"$EVIDENCE/list.txt\"; ln -s \"$KEPT\" \"$EVIDENCE/list.txt\"; exit 3";
    let rows = [
        (
            "a symbolic link under noclobber",
            "ln -s \"$KEPT\" \"$EVIDENCE/list.txt\"\nset -o noclobber\nstep list false\n"
                .to_owned(),
        ),
        (
            "a hard link under noclobber",
            "ln \"$KEPT\" \"$EVIDENCE/list.txt\"\nset -o noclobber\nstep list false\n".to_owned(),
        ),
        (
            "a symbolic link",
            "ln -s \"$KEPT\" \"$EVIDENCE/list.txt\"\nstep list false\n".to_owned(),
        ),
        (
            "a link the command makes under noclobber",
            format!("set -o noclobber\nstep list bash -c '{made}'\n"),
        ),
        (
            "a link the command makes",
            format!("step list bash -c '{made}'\n"),
        ),
    ];
    for (row, body) in rows {
        unshown(row, &body, UNSHOWN);
    }
    let lane = Lane::new();
    let body = "set -o noclobber\nstep list bash -c 'echo printed; exit 3'\n";
    let command = bash(&lane, &step_program(body));
    let ran = waited(command, Streams::Piped, PAUSED, "the step's shell");
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    let lines = lines_of(&ran.stdout);
    assert_eq!(lines[1..], ["printed", FAILURE], "{}", ran.stdout);
}

#[test]
fn a_step_and_a_judged_read_write_through_no_link_left_at_their_record_s_name() {
    let body = "ln \"$KEPT\" \"$EVIDENCE/list.txt\"\nstep list bash -c 'echo printed; exit 3'\n";
    kept_behind("a hard link", &step_program(body), &["printed", FAILURE]);
    let functions = cut(&lane_script(), &["fail", "judged"]);
    let judged =
        |body: &str| format!("set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n{functions}{body}");
    let link = "ln -s \"$KEPT\" \"$EVIDENCE/judged.txt\"\njudged read printf 'read\\n'\n";
    let lane = Lane::new();
    let kept = lane.path("kept.txt");
    fs::write(&kept, format!("{TOKEN}\n")).expect("the link's target is written");
    let mut command = bash(&lane, &judged(link));
    command.env("KEPT", &kept);
    let ran = waited(command, Streams::Piped, PAUSED, "the read's shell");
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    let refused = "::error::printf read\\n refused: ";
    assert!(ran.stdout.starts_with(refused), "{}", ran.stdout);
    let stands = "the lane could not create judged.txt in the evidence, where an entry stands";
    assert!(ran.stdout.contains(stands), "{}", ran.stdout);
    let fifo = "rm -f \"$EVIDENCE/judged.txt\"\nmkfifo \"$EVIDENCE/judged.txt\"\njudged read printf 'read\\n'\n";
    let ran = waited(
        bash(&lane, &judged(fifo)),
        Streams::Piped,
        PAUSED,
        "the read's shell",
    );
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    assert!(ran.stdout.contains(stands), "{}", ran.stdout);
    let target = fs::read_to_string(&kept).expect("the link's target reads");
    assert_eq!(target, format!("{TOKEN}\n"), "the read wrote the target");
    let earlier = "rm -f \"$EVIDENCE/judged.txt\"\nprintf 'earlier\\n' > \"$EVIDENCE/judged.txt\"\n\
                   judged read printf 'read\\n'\nprintf '%s\\n' \"${read[@]}\"\n";
    let ran = waited(
        bash(&lane, &judged(earlier)),
        Streams::Piped,
        PAUSED,
        "the read's shell",
    );
    assert_eq!(
        (ran.code, ran.stdout.as_str()),
        (Some(0), "read\n"),
        "{}",
        ran.stderr
    );
    let swapped = "judged read bash -c 'rm -f \"$EVIDENCE/judged.txt\"; ln -s \"$KEPT\" \"$EVIDENCE/judged.txt\"; echo read'\n\
                   printf '%s\\n' \"${read[@]}\"\n";
    let mut command = bash(&lane, &judged(swapped));
    command.env("KEPT", &kept);
    let ran = waited(command, Streams::Piped, PAUSED, "the read's shell");
    assert_eq!(
        (ran.code, ran.stdout.as_str()),
        (Some(0), "read\n"),
        "{}",
        ran.stderr
    );
    let target = fs::read_to_string(&kept).expect("the link's target reads");
    assert_eq!(target, format!("{TOKEN}\n"), "the read removed the target");
    assert!(
        fs::symlink_metadata(lane.path("evidence/judged.txt")).is_err(),
        "the link stands behind the read"
    );
}

#[test]
fn a_refusal_whose_staging_name_cannot_be_unlinked_stands_in_failure_txt_and_says_so() {
    let lane = Lane::new();
    let functions = cut(&lane_script(), &["fail"]);
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n\
         command() {{\n  case \"$*\" in\n    '-p rm -f -- '*/failure.txt.*) echo 'rm: refused' >&2; return 1 ;;\n  esac\n  \
         builtin command \"$@\"\n}}\n{functions}fail 'the reason'\n"
    );
    let ran = waited(
        bash(&lane, &program),
        Streams::Piped,
        PAUSED,
        "the refusal's shell",
    );
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    assert_eq!(lane.read("evidence/failure.txt"), "the reason\n");
    let said = "rust-lane.sh: the lane wrote failure.txt in the evidence and could not unlink its staging name: rm: refused\n";
    assert_eq!(ran.stderr, said, "{}", ran.stdout);
}

#[test]
fn a_step_that_returns_124_replaces_a_link_left_at_exit_txt_outside_noclobber() {
    let lane = Lane::new();
    let kept = lane.path("kept.txt");
    fs::write(&kept, format!("{TOKEN}\n")).expect("the link's target is written");
    let body = "ln -s \"$KEPT\" \"$EVIDENCE/exit.txt\"\nstep list bash -c 'exit 124'\n";
    let mut command = bash(&lane, &step_program(body));
    command.env("KEPT", &kept);
    let ran = waited(command, Streams::Piped, PAUSED, "the step's shell");
    assert_eq!(ran.code, Some(1), "{}", ran.stderr);
    let target = fs::read_to_string(&kept).expect("the link's target reads");
    assert_eq!(target, format!("{TOKEN}\n"), "{}", ran.stdout);
    let exit = lane.path("evidence/exit.txt");
    let entry = fs::symlink_metadata(&exit).expect("the record stands");
    assert!(entry.file_type().is_file(), "{}", ran.stdout);
    assert_eq!(lane.read_path(&exit), "124\n");
}

#[test]
fn a_suite_called_in_an_or_list_ends_the_lane_at_a_record_it_cannot_unlink() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let functions = cut(&lane_script(), &["on_signal", "deadline", "fail", "judge"]);
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE/exit.txt/kept\"\nCHILD= STARTING= LAUNCHER=$PWD/scripts/tool.sh\n\
         {functions}trap on_signal TERM INT\nRUN=(echo ran)\njudge 30s --cfg ordinary || echo ignored\n"
    );
    let mut command = bash(&lane, &program);
    command.current_dir(top());
    let ran = waited(command, Streams::Piped, STEPS, "the suite's shell");
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    let refusal = "::error::the lane could not unlink run.txt, exit.txt, report.json or an outcome \
                   record in the evidence and starts no suite\n";
    assert_eq!(ran.stdout, refusal, "{}", ran.stderr);
    assert!(!lane.path("evidence/run.txt").exists(), "the suite started");
}

#[test]
fn a_suite_that_makes_a_link_at_exit_txt_gets_its_code_in_a_file_of_the_lane_s_own() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let kept = lane.path("kept.txt");
    fs::write(&kept, format!("{TOKEN}\n")).expect("the link's target is written");
    let functions = cut(
        &lane_script(),
        &["on_signal", "deadline", "fail", "commit_check", "judge"],
    );
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nCHILD= STARTING= LANE_COMMIT= LAUNCHER=$PWD/scripts/tool.sh\n\
         {functions}trap on_signal TERM INT\n\
         RUN=(bash -c 'ln -s \"$KEPT\" \"$EVIDENCE/exit.txt\"; echo ran')\njudge 30s --cfg ordinary\n"
    );
    let mut command = bash(&lane, &program);
    command.current_dir(top()).env("KEPT", &kept);
    let ran = waited(command, Streams::Piped, STEPS, "the suite's shell");
    let target = fs::read_to_string(&kept).expect("the link's target reads");
    assert_eq!(target, format!("{TOKEN}\n"), "{}{}", ran.stdout, ran.stderr);
    let exit = lane.path("evidence/exit.txt");
    let entry = fs::symlink_metadata(&exit).expect("the record stands");
    assert!(entry.file_type().is_file(), "{}{}", ran.stdout, ran.stderr);
    assert_eq!(lane.read_path(&exit), "0\n");
}

#[test]
fn a_judged_suite_writes_its_output_and_its_exit_through_no_link_left_at_their_names() {
    if crate::rust_lane::tool::host().is_none() {
        return;
    }
    let lane = Lane::new();
    let kept = lane.path("kept.txt");
    fs::write(&kept, format!("{TOKEN}\n")).expect("the link's target is written");
    let functions = cut(
        &lane_script(),
        &["on_signal", "deadline", "fail", "commit_check", "judge"],
    );
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nCHILD= STARTING= LANE_COMMIT= LAUNCHER=$PWD/scripts/tool.sh\n\
         {functions}trap on_signal TERM INT\n\
         for name in run.txt exit.txt report.json; do ln -s \"$KEPT\" \"$EVIDENCE/$name\"; done\n\
         RUN=(echo ran)\njudge 30s --cfg ordinary\n"
    );
    let mut command = bash(&lane, &program);
    command.current_dir(top()).env("KEPT", &kept);
    let ran = waited(command, Streams::Piped, STEPS, "the suite's shell");
    let target = fs::read_to_string(&kept).expect("the link's target reads");
    assert_eq!(target, format!("{TOKEN}\n"), "{}{}", ran.stdout, ran.stderr);
    for (name, text) in [("run.txt", "ran\n"), ("exit.txt", "0\n")] {
        let record = lane.path("evidence").join(name);
        let entry = fs::symlink_metadata(&record).expect("the record stands");
        assert!(
            entry.file_type().is_file(),
            "{name}: {}{}",
            ran.stdout,
            ran.stderr
        );
        assert_eq!(lane.read_path(&record), text, "{name}");
    }
    let report =
        fs::symlink_metadata(lane.path("evidence/report.json")).expect("the report stands");
    assert!(report.file_type().is_file(), "{}{}", ran.stdout, ran.stderr);
}

#[test]
fn a_failed_step_whose_log_is_a_fifo_or_whose_tail_fails_ends_with_one_line() {
    let rows = [
        (
            "a FIFO under noclobber",
            "mkfifo \"$EVIDENCE/list.txt\"\nset -o noclobber\n\
             step list bash -c 'echo printed; exit 3'\n",
            UNSHOWN,
        ),
        (
            "a FIFO with no reader",
            "mkfifo \"$EVIDENCE/list.txt\"\nstep list bash -c 'echo printed; exit 3'\n",
            UNSHOWN,
        ),
        (
            "a tail that fails",
            "tail() { return 1; }\nset -o noclobber\nstep list bash -c 'echo printed; exit 3'\n",
            "list: the lane could not read the log it opened",
        ),
    ];
    for (row, body, line) in rows {
        unshown(row, body, line);
    }
}

/// The words of the stand-in's lab line, which the stand-in lane gives the probe of the start.
const LAB_LINE: &str = "owner: a lab build patches=";

/// A pair of digests in the form the tool `lane-probe` holds behind the words of a lab line, with `null` in
/// the install's place.
pub(crate) const PAIR: &str = r#"{"install":null,"commit":"a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5"}"#;

/// The message the stand-in builds of the probe cases state.
const GUARD: &str = "the guard [refuses] a.c";

/// A stand-in for the start of the lab-built owner binary: the lab line first, its words and a pair behind
/// them, a second line, a line on standard output and exit status 2.
const OWNER: &str = "echo \"$LAB_LINE$PAIR\" >&2; echo refused >&2; echo out; exit 2";

/// A stand-in for a build the lab guard refuses: the line `env!` gives where the lane's marker is unset and the
/// assertion's line where it is set, behind a line of progress and ahead of a quoted line and Cargo's closing
/// error, and Cargo's status for a failed build.
const BUILD: &str = "line=\"error: $GUARD\"\n\
     [ \"${LANE_MARKER+set}\" != set ] || line=\"error[E0080]: evaluation panicked: $GUARD\"\n\
     echo Compiling >&2; echo \"$line\" >&2; echo \"  | $line\" >&2; echo \"error: could not compile\" >&2; exit 101";

/// The log of the lab step's test command, which [`probes`] leaves in the evidence ahead of the probes.
const LAB_LOG: &str = "test lab::one ... ok\n";

/// `probes` runs the four probes of the workspace lane's lane case and, behind them, the lane's write of the
/// end line, the line by which the lane says that each of its lab commands returned 0: the lines from the one
/// that turns `noclobber` on ahead of the probes to the one ahead of
/// `unheld_kept`, taken from the lane's text, behind the lane's `fail` and `step`, a lab-test.txt that holds
/// [`LAB_LOG`] and `before`. The lane's `deadline` is `deadline`, a function's text. The launcher is a
/// stand-in that starts the tools' binary Cargo built for this test executable. The start of the owner binary
/// runs `owner` and each build `build`, as programs of `bash`, in place of Cargo, with `KEPT` as the path of a
/// file that holds `kept`. It returns the run, the lane and that path.
fn probes(
    deadline: &str,
    before: &str,
    owner: &str,
    build: &str,
    kept: &str,
) -> (Run, Lane, PathBuf) {
    let script = lane_script();
    let opening = "  set -o noclobber\n  rm -f -- \"$EVIDENCE/lab-line.txt\" ";
    let closing = "  unheld_kept\n";
    let (_, rest) = script
        .split_once(&format!("\n{opening}"))
        .expect("the lane turns noclobber on ahead of the lane case's probes");
    let (lines, _) = rest
        .split_once(closing)
        .expect("the lane checks the kept output behind the lane case's probes");
    let functions = cut(&script, &["fail", "step"]);
    let program = format!(
        "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\nprintf '%s' \"$LAB_LOG\" > \"$EVIDENCE/lab-test.txt\"\n\
         {functions}{deadline}\nRUNNER=LANE_RUNNER\n\
         lab_flags='--cfg lab'\nlab_marker=LANE_MARKER=lane\nlab_line=$LAB_LINE\nlab_guard=$GUARD\n\
         lab_encoded=encoded\nlab=(bash -c \"$OWNER\" owner)\nlab_cargo=(bash -c \"$BUILD\" build)\n\
         {before}{opening}{lines}"
    );
    let lane = Lane::new();
    let path = lane.path("kept.txt");
    fs::write(&path, kept).expect("the kept file is written");
    let launcher = directory(&lane, "scripts").join("tool.sh");
    let binary = quoted_path(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")));
    executable(&launcher, &format!("#!/bin/bash\nexec {binary} . \"$@\"\n"));
    let mut command = bash(&lane, &program);
    command
        .current_dir(lane.dir())
        .env("LAB_LINE", LAB_LINE)
        .env("LAB_LOG", LAB_LOG)
        .env("PAIR", PAIR)
        .env("GUARD", GUARD)
        .env("OWNER", owner)
        .env("BUILD", build)
        .env("KEPT", &path);
    let ran = waited(command, Streams::Piped, PAUSED, "the probes' shell");
    (ran, lane, path)
}

/// A `deadline` that runs its command and returns the command's status.
const RUNS: &str = "deadline() { shift; \"$@\"; }";

/// The four probes of the lane case pass over a start that ends with status 2 behind the lab line, its words
/// with a pair of digests behind them, and over
/// builds that end with status 101 and state the guard's line as their first error, each build its own line:
/// the lane prints one `took` line a probe, and each log holds its command's standard error alone. A start or a
/// build that ends another way fails its step with the tool's line last in the step's log, a start that states
/// the words and no pair behind them, as an owner binary without the pair does, among them. A probe that its
/// deadline stopped leaves 124 in exit.txt, over an exit.txt left there as well, and fails its step.
#[test]
fn the_lane_case_s_probes_pass_the_lab_line_and_the_guard_s_refusals_and_fail_every_other_ending() {
    let names = [
        "lab-line",
        "lab-refused-flags",
        "lab-refused-encoded",
        "lab-refused-empty",
    ];
    let took = |line: &str, name: &str| {
        line.starts_with(&format!("{name} took ")) && line.ends_with(" s of its 1m deadline")
    };
    let (ran, lane, _) = probes(RUNS, "", OWNER, BUILD, "");
    assert_eq!(ran.code, Some(0), "{}{}", ran.stdout, ran.stderr);
    let lines = lines_of(&ran.stdout);
    assert_eq!(lines.len(), names.len(), "{}", ran.stdout);
    for (line, name) in lines.iter().zip(names) {
        assert!(took(line, name), "{}", ran.stdout);
    }
    let unset = format!("error: {GUARD}");
    let empty = format!("error[E0080]: evaluation panicked: {GUARD}");
    let stated = |line: &str| format!("Compiling\n{line}\n  | {line}\nerror: could not compile\n");
    let logs = [
        format!("{LAB_LINE}{PAIR}\nrefused\n"),
        stated(&unset),
        stated(&unset),
        stated(&empty),
    ];
    for (name, log) in names.iter().zip(logs) {
        assert_eq!(lane.read(&format!("evidence/{name}.txt")), log, "{name}");
    }
    assert!(!lane.path("evidence/exit.txt").exists());
    let other = format!(
        "lane-probe: the first line of its standard error is not '{LAB_LINE}' with a pair of digests as the \
         rest of the line, {{\"install\":H,\"commit\":H}}, each H 64 lowercase hexadecimal digits in double \
         quotes or null in the install's place"
    );
    let failing = [
        (
            "a binary that prints the line first and exits 0",
            "echo \"$LAB_LINE$PAIR\" >&2",
            BUILD,
            0,
            "lane-probe: the command exited 0, where it exits 2".to_owned(),
        ),
        (
            "a binary that prints another line first",
            "echo refused >&2; echo \"$LAB_LINE$PAIR\" >&2; exit 2",
            BUILD,
            0,
            other.clone(),
        ),
        (
            "a binary that prints the line's words and no pair behind them",
            "echo \"$LAB_LINE\" >&2; echo refused >&2; exit 2",
            BUILD,
            0,
            other,
        ),
        (
            "a build that passes",
            OWNER,
            "echo Compiling >&2",
            1,
            format!(
                "lane-probe: the command exited 0, where it exits 101, and its standard error holds no line \
                 that starts with 'error', where the first is '{unset}'"
            ),
        ),
        (
            "a build that states another error ahead of the guard's",
            OWNER,
            "echo \"error[E0308]: mismatched types\" >&2; echo \"error: $GUARD\" >&2; exit 101",
            1,
            format!(
                "lane-probe: the first line of its standard error that starts with 'error' is not '{unset}'"
            ),
        ),
        (
            "a build that states the unset marker's line for an empty marker",
            OWNER,
            "echo \"error: $GUARD\" >&2; exit 101",
            3,
            format!(
                "lane-probe: the first line of its standard error that starts with 'error' is not '{empty}'"
            ),
        ),
    ];
    for (row, owner, build, at, said) in failing {
        let (ran, lane, _) = probes(RUNS, "", owner, build, "");
        assert_eq!(ran.code, Some(1), "{row}: {}{}", ran.stdout, ran.stderr);
        let lines = lines_of(&ran.stdout);
        let name = names[at];
        for (line, name) in lines.iter().zip(&names[..=at]) {
            assert!(took(line, name), "{row}: {}", ran.stdout);
        }
        let failure = format!("::error::{name} failed; see {name}.txt in the evidence");
        assert_eq!(
            lines[lines.len() - 2..],
            [said, failure],
            "{row}: {}",
            ran.stdout
        );
        assert!(!lane.path("evidence/exit.txt").exists(), "{row}");
    }
    for before in ["", ": > \"$EVIDENCE/exit.txt\"\n"] {
        let (ran, lane, _) = probes("deadline() { return 124; }", before, OWNER, BUILD, "");
        assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
        let lines = lines_of(&ran.stdout);
        assert!(took(&lines[0], names[0]), "{}", ran.stdout);
        assert_eq!(
            lines.last().map(String::as_str),
            Some("::error::lab-line failed; see lab-line.txt in the evidence"),
            "{}",
            ran.stdout
        );
        assert_eq!(lane.read("evidence/exit.txt"), "124\n");
    }
}

/// Behind the lane case's last probe the lane appends the end line to lab-test.txt, the line by which it says
/// that each of its lab commands returned 0, one line behind
/// what the test command wrote, and it writes none in a run whose first or last probe failed or whose probe
/// a deadline stopped: the log of such a run holds the test command's bytes alone. The line is the one the
/// cases on the receipt's credit end a whole log with. The lane writes through no link left at the log's name
/// and makes no file where the log is absent: each fails the lane with its own sentence, the link's target
/// keeps its bytes, and no file stands at an absent log's name.
#[test]
fn the_lane_writes_the_end_line_behind_the_last_probe_alone_and_through_no_link() {
    let end = crate::mount_cases::END;
    let (ran, lane, _) = probes(RUNS, "", OWNER, BUILD, "");
    assert_eq!(ran.code, Some(0), "{}{}", ran.stdout, ran.stderr);
    assert_eq!(
        lane.read("evidence/lab-test.txt"),
        format!("{LAB_LOG}{end}\n")
    );
    let failing = [
        (
            "a first probe that fails",
            RUNS,
            "echo \"$LAB_LINE$PAIR\" >&2",
            BUILD,
        ),
        (
            "a last probe that fails",
            RUNS,
            OWNER,
            "echo \"error: $GUARD\" >&2; exit 101",
        ),
        (
            "a probe that its deadline stopped",
            "deadline() { return 124; }",
            OWNER,
            BUILD,
        ),
    ];
    for (row, deadline, owner, build) in failing {
        let (ran, lane, _) = probes(deadline, "", owner, build, "");
        assert_eq!(ran.code, Some(1), "{row}: {}{}", ran.stdout, ran.stderr);
        assert_eq!(lane.read("evidence/lab-test.txt"), LAB_LOG, "{row}");
    }
    let unwritten = "::error::the lane could not write the end of its lab commands into lab-test.txt in the evidence";
    let linked = "rm -f \"$EVIDENCE/lab-test.txt\"; ln -s \"$KEPT\" \"$EVIDENCE/lab-test.txt\"\n";
    let (ran, lane, path) = probes(RUNS, linked, OWNER, BUILD, LAB_LOG);
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    assert_eq!(
        lines_of(&ran.stdout).last().map(String::as_str),
        Some(unwritten),
        "{}",
        ran.stdout
    );
    let target = fs::read_to_string(&path).expect("the kept file reads");
    assert_eq!(target, LAB_LOG, "the lane wrote the link's target");
    let kind = fs::symlink_metadata(lane.path("evidence/lab-test.txt")).expect("the link stands");
    assert!(kind.file_type().is_symlink());
    let (ran, lane, _) = probes(RUNS, "rm -f \"$EVIDENCE/lab-test.txt\"\n", OWNER, BUILD, "");
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    assert_eq!(
        lines_of(&ran.stdout).last().map(String::as_str),
        Some(unwritten),
        "{}",
        ran.stdout
    );
    assert!(!lane.path("evidence/lab-test.txt").exists());
}

/// A probe's log is the step's, opened under `noclobber` behind a removal of its name, and the tool's verdict
/// rests on the bytes its command wrote and on no file. A link or a FIFO left at the name is removed ahead of
/// the open, so the link's target keeps its bytes and the open waits on no reader. A command that states
/// another line and puts a link at the name fails its step, though the link's target holds the expected line,
/// and the lane prints no line of the target. A command that states the expected line and then puts a link at
/// the name passes: the tool judged what the command wrote. Where the step cannot create its log, a directory at
/// the name here, the step fails and its command does not run.
#[test]
fn a_probe_s_verdict_rests_on_what_its_command_wrote_and_on_no_file_at_its_log_s_name() {
    let kept = format!("{LAB_LINE}{PAIR}\n{TOKEN}\n");
    let rows = [
        (
            "a symbolic link left at the name",
            "ln -s \"$KEPT\" \"$EVIDENCE/lab-line.txt\"\n",
        ),
        (
            "a hard link left at the name",
            "ln \"$KEPT\" \"$EVIDENCE/lab-line.txt\"\n",
        ),
        (
            "a FIFO left at the name",
            "mkfifo \"$EVIDENCE/lab-line.txt\"\n",
        ),
    ];
    for (row, left) in rows {
        let (ran, lane, path) = probes(RUNS, left, OWNER, BUILD, &kept);
        assert_eq!(ran.code, Some(0), "{row}: {}{}", ran.stdout, ran.stderr);
        let target = fs::read_to_string(&path).expect("the kept file reads");
        assert_eq!(target, kept, "{row}: the probe wrote the link's target");
        let log = lane.path("evidence/lab-line.txt");
        let kind = fs::symlink_metadata(&log).expect("the log's name stands");
        assert!(kind.file_type().is_file(), "{row}");
        let written = fs::read_to_string(&log).expect("the probe's log reads");
        assert_eq!(written, format!("{LAB_LINE}{PAIR}\nrefused\n"), "{row}");
    }
    let linked =
        "rm -f \"$EVIDENCE/lab-line.txt\"; ln -s \"$KEPT\" \"$EVIDENCE/lab-line.txt\"; exit 2";
    for (wrote, code) in [("wrong", 1), ("$LAB_LINE$PAIR", 0)] {
        let owner = format!("echo \"{wrote}\" >&2; {linked}");
        let (ran, _lane, path) = probes(RUNS, "", &owner, BUILD, &kept);
        assert_eq!(
            ran.code,
            Some(code),
            "{wrote}: {}{}",
            ran.stdout,
            ran.stderr
        );
        assert!(
            !ran.stdout.contains(TOKEN) && !ran.stderr.contains(TOKEN),
            "{wrote}: {}{}",
            ran.stdout,
            ran.stderr
        );
        let target = fs::read_to_string(&path).expect("the kept file reads");
        assert_eq!(target, kept, "{wrote}: the probe wrote the link's target");
        if code == 1 {
            assert_eq!(
                lines_of(&ran.stdout)[1..],
                [
                    "lab-line: lab-line.txt in the evidence is a link or a file this step did not create; the lane prints none of its lines",
                    "::error::lab-line failed; see lab-line.txt in the evidence",
                ],
                "{wrote}: {}",
                ran.stdout
            );
        }
    }
    let before = "mkdir \"$EVIDENCE/lab-line.txt\"\n";
    let owner = ": > \"$EVIDENCE/ran\"; exit 2";
    let (ran, lane, _) = probes(RUNS, before, owner, BUILD, &kept);
    assert_eq!(ran.code, Some(1), "{}{}", ran.stdout, ran.stderr);
    assert_eq!(
        lines_of(&ran.stdout)[1..],
        [
            "lab-line: lab-line.txt in the evidence is a link or a file this step did not create; the lane prints none of its lines",
            "::error::lab-line failed; see lab-line.txt in the evidence",
        ],
        "{}",
        ran.stdout
    );
    assert!(
        !lane.path("evidence/ran").exists(),
        "the step ran its command with no log"
    );
}

/// The workspace lane builds the owner binary under the lab step's environment through `step` under
/// `noclobber`, behind a removal of the log's name: the lines from that removal to the line that turns
/// `noclobber` off, taken from the lane's text. Over a stand-in build that prints a line and fails, a link or a
/// FIFO left at the log's name is removed ahead of the open, the link's target keeps its bytes, and the lane
/// prints the build's own line.
#[test]
fn the_owner_binary_s_lab_build_writes_a_log_of_its_own_and_no_file_that_a_link_at_its_name_reaches()
 {
    let script = lane_script();
    let opening = "  rm -f -- \"$EVIDENCE/lab-owner.txt\" ";
    let closing = "  set +o noclobber\n";
    let (_, rest) = script
        .split_once(&format!("\n{opening}"))
        .expect("the lane removes the name of the owner build's log");
    let (lines, _) = rest
        .split_once(closing)
        .expect("the lane turns noclobber off behind the owner build");
    let functions = cut(&script, &["fail", "step"]);
    let kept = format!("{TOKEN}\n");
    let rows = [
        (
            "a symbolic link left at the name",
            "ln -s \"$KEPT\" \"$EVIDENCE/lab-owner.txt\"\n",
        ),
        (
            "a hard link left at the name",
            "ln \"$KEPT\" \"$EVIDENCE/lab-owner.txt\"\n",
        ),
        (
            "a FIFO left at the name",
            "mkfifo \"$EVIDENCE/lab-owner.txt\"\n",
        ),
    ];
    for (row, left) in rows {
        let program = format!(
            "set -Eeuo pipefail\nmkdir -p \"$EVIDENCE\"\n{functions}deadline() {{ shift; \"$@\"; }}\n\
             lab=(bash -c 'echo built; exit 3' bash)\n{left}{opening}{lines}{closing}"
        );
        let lane = Lane::new();
        let path = lane.path("kept.txt");
        fs::write(&path, &kept).expect("the kept file is written");
        let mut command = bash(&lane, &program);
        command.env("KEPT", &path);
        let ran = waited(command, Streams::Piped, PAUSED, "the owner build's shell");
        assert_eq!(ran.code, Some(1), "{row}: {}{}", ran.stdout, ran.stderr);
        let shown = lines_of(&ran.stdout);
        assert_eq!(
            shown[1..],
            [
                "built",
                "::error::lab-owner failed; see lab-owner.txt in the evidence"
            ],
            "{row}: {}",
            ran.stdout
        );
        let target = fs::read_to_string(&path).expect("the kept file reads");
        assert_eq!(target, kept, "{row}: the build wrote the link's target");
        let log = lane.path("evidence/lab-owner.txt");
        let kind = fs::symlink_metadata(&log).expect("the log's name stands");
        assert!(kind.file_type().is_file(), "{row}");
        let written = fs::read_to_string(&log).expect("the build's log reads");
        assert_eq!(written, "built\n", "{row}");
    }
}
