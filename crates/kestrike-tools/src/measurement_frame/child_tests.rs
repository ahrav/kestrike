use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::marker::PhantomData;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use super::{
    Drained, Ended, LOOKING, Pipes, Unstopped, milliseconds, nonblocking, output_within, read,
    undrained, within,
};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::heap::{asked, limited, refusals};
use crate::hit_gate::Refusal;
use crate::measurement_frame::test_support::shell_word;
use crate::paths::tests::Scratch;
use crate::restart::{Start, started_again};
use crate::text::Text;

const LONG: Duration = Duration::from_secs(60);

const ROLE: &str = "KESTRIKE_MEASUREMENT_CHILD_ROLE";
const STARTED: &str = "KESTRIKE_MEASUREMENT_CHILD_STARTED";

fn caller() -> Environ {
    std::env::vars_os().collect()
}

fn run(program: &Path, input: Option<&[u8]>, limit: Duration) -> Ended {
    output_within(
        program.as_os_str(),
        &[] as &[&str],
        program.parent().expect("a stand-in stands in a directory"),
        &caller(),
        input,
        limit,
    )
    .expect("the start returns an outcome")
}

fn run_on(program: &Path, limit: Duration, now: impl FnMut() -> Instant) -> Ended {
    within(
        program.as_os_str(),
        &[] as &[&OsStr],
        program.parent().expect("a stand-in stands in a directory"),
        &caller(),
        None,
        limit,
        now,
    )
    .expect("the start returns an outcome")
}

/// The clock stands at its origin until `recorded` names a process, then runs with the real clock.
/// `counted` holds how far the last reading stood past the origin.
fn from_pid<'a>(recorded: &'a Path, counted: &'a Cell<Duration>) -> impl FnMut() -> Instant + 'a {
    let origin = Instant::now();
    let mut seen: Option<Instant> = None;
    move || {
        if seen.is_none()
            && fs::read_to_string(recorded).is_ok_and(|text| text.trim().parse::<u32>().is_ok())
        {
            seen = Some(Instant::now());
        }
        counted.set(seen.map_or(Duration::ZERO, |seen| seen.elapsed()));
        origin + counted.get()
    }
}

/// The first reading waits until the process `recorded` names is in one of `states`, and the clock
/// runs with the real clock from that instant. `counted` holds how far the last reading stood past
/// the origin.
fn once_seen<'a>(
    recorded: &'a Path,
    states: libc::c_int,
    counted: &'a Cell<Duration>,
) -> impl FnMut() -> Instant + 'a {
    let origin = Instant::now();
    let mut seen: Option<Instant> = None;
    move || {
        let seen = *seen.get_or_insert_with(|| {
            seen_unreaped(read_pid(recorded), states);
            Instant::now()
        });
        counted.set(seen.elapsed());
        origin + counted.get()
    }
}

/// `Looking` installs `hook` as this thread's look hook and removes it when dropped. The guard
/// uses `PhantomData<Rc<()>>` to stay on the thread that installed the hook.
pub(in crate::measurement_frame) struct Looking(PhantomData<Rc<()>>);

impl Looking {
    /// # Panics
    ///
    /// `with` panics when this thread already holds a look hook, and leaves that hook installed.
    pub(in crate::measurement_frame) fn with(
        hook: impl FnMut(u32) -> Option<io::Error> + 'static,
    ) -> Self {
        LOOKING.with_borrow(|held| {
            assert!(held.is_none(), "this thread already holds a look hook");
        });
        LOOKING.set(Some(Box::new(hook)));
        Self(PhantomData)
    }

    /// `failing` fails every look with the error `number` and records the id of the child each look
    /// asks about, which the runner holds unreaped when it looks.
    pub(in crate::measurement_frame) fn failing(number: i32) -> (Self, Rc<Cell<Option<u32>>>) {
        let seen = Rc::new(Cell::new(None));
        let recorded = Rc::clone(&seen);
        let looking = Self::with(move |child| {
            recorded.set(Some(child));
            Some(io::Error::from_raw_os_error(number))
        });
        (looking, seen)
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        LOOKING.set(None);
    }
}

/// `Held` kills its child and waits for it when dropped, whether or not the kill succeeded, so a
/// panicking case still attempts to reap its child. For an already-reaped child, `Child::wait`
/// returns the cached exit status. `Held` ignores cleanup errors during unwinding.
struct Held(std::process::Child);

impl Drop for Held {
    fn drop(&mut self) {
        let killed = self.0.kill();
        let waited = self.0.wait();
        if !thread::panicking() {
            killed.expect("the held child is killed");
            waited.expect("the held child is reaped");
        }
    }
}

fn released(release: &Path) -> String {
    format!(
        "n=0; while [ ! -e {} ] && [ $n -lt 400 ]; do /usr/bin/sleep 0.05; n=$((n+1)); done",
        shell_word(release)
    )
}

fn awaited(marker: &Path) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "the descendant ends by itself and writes its marker"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn exited(ended: Ended) -> std::process::Output {
    match ended {
        Ended::Exited(output) => output,
        other => panic!("the child exited, not {other:?}"),
    }
}

fn unreaped(pid: u32) -> bool {
    status_of(pid).is_some()
}

/// `status_of` looks at the child `pid` and leaves it unreaped: `None` once a wait has reaped it,
/// else whether it has exited or died by a signal. `__WNOTHREAD` limits the look to children that
/// the calling thread started, so a process id that another thread's child took after the reap
/// reads as `None`.
pub(in crate::measurement_frame) fn status_of(pid: u32) -> Option<bool> {
    let id = libc::id_t::try_from(pid).expect("a process id fits id_t");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` overwrites; the pointer outlives the
    // call.
    let (found, info) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(
            libc::P_PID,
            id,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT | libc::__WNOTHREAD,
        );
        (found, info)
    };
    if found == 0 {
        let ends = [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED];
        return Some(info.si_signo != 0 && ends.contains(&info.si_code));
    }
    let error = io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "waitid: {error}");
    None
}

fn uninterrupted<T>(mut call: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match call() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

/// `sent` uses `kill` semantics: a positive `to` selects that process, and `to < -1` selects
/// process group `-to`. The caller holds the process, or a member of the group, as an unreaped
/// child, so the id names that child or its group.
fn sent(to: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `kill` takes a process id and a signal by value.
    match unsafe { libc::kill(to, signal) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `halt_state` polls the calling thread's child `pid` once without blocking and leaves the
/// child unreaped. It returns the `si_code` of a stop or an end, and `None` while the child
/// shows neither.
fn halt_state(pid: u32) -> io::Result<Option<libc::c_int>> {
    let id = libc::id_t::try_from(pid).expect("a process id fits id_t");
    let states = libc::WSTOPPED | libc::WEXITED | libc::WNOHANG | libc::WNOWAIT | libc::__WNOTHREAD;
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` overwrites; the pointer outlives the
    // call.
    let (found, info) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(libc::P_PID, id, &mut info, states);
        (found, info)
    };
    if found != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((info.si_signo != 0).then_some(info.si_code))
}

/// `halted` sends SIGSTOP to child `pid` and then calls `observe`. It spaces successive sends at
/// least one millisecond apart and repeats them until `observe` reports a stop or an end, and
/// returns whether it reported a stop. It leaves the child unreaped. SIGSTOP takes effect on a
/// live child under every inherited signal disposition and signal mask. A child that a fatal
/// signal reached ahead of the first SIGSTOP ends by that signal and `observe` then reports its
/// end. A SIGCONT from another process can cancel one stop, and the next SIGSTOP stops the child
/// again.
///
/// # Errors
///
/// `halted` propagates send errors and retries `observe` on `Interrupted`. It propagates other
/// `observe` errors and returns `TimedOut` when `observe` returns `None` and the subsequent time
/// check reaches or passes the 30-second deadline set before the first send.
fn halted(
    pid: u32,
    observe: &mut dyn FnMut() -> io::Result<Option<libc::c_int>>,
) -> io::Result<bool> {
    let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        sent(id, libc::SIGSTOP)?;
        if let Some(state) = uninterrupted(&mut *observe)? {
            return Ok(state == libc::CLD_STOPPED);
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(1));
    }
}

/// `stopped_then_killed` calls [`halted`] to attempt the stop, then sends SIGKILL and reaps
/// `pid`. On success, it returns the boolean from [`halted`] and the terminating signal, if any.
/// The calling thread must have started `pid` and must hold it unreaped, with SIGCHLD at an
/// action that keeps an ended child waitable.
///
/// # Panics
///
/// `stopped_then_killed` panics ahead of its first signal when [`status_of`] finds no unreaped
/// child `pid` of the calling thread. It panics after reaping if [`halted`] returned `Err`.
pub(in crate::measurement_frame) fn stopped_then_killed(pid: u32) -> (bool, Option<i32>) {
    let (stopped, signal) = stopped_then_killed_by(pid, &mut || halt_state(pid));
    let stopped = stopped.unwrap_or_else(|error| panic!("the stop of {pid} is observed: {error}"));
    (stopped, signal)
}

/// `stopped_then_killed_by` uses `observe` to read the child's state. It sends SIGKILL and reaps
/// the child whatever [`halted`] returned, and returns that result beside the signal of the
/// final status.
fn stopped_then_killed_by(
    pid: u32,
    observe: &mut dyn FnMut() -> io::Result<Option<libc::c_int>>,
) -> (io::Result<bool>, Option<i32>) {
    assert!(
        status_of(pid).is_some(),
        "the calling thread holds the child {pid} unreaped"
    );
    let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    let stopped = halted(pid, observe);
    let mut status: libc::c_int = 0;
    let reaped = sent(id, libc::SIGKILL).and_then(|()| {
        uninterrupted(|| {
            // SAFETY: `status` outlives the call, which reaps the child `id` of the calling thread.
            match unsafe { libc::waitpid(id, &mut status, libc::__WNOTHREAD) } {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            }
        })
    });
    if let Err(error) = reaped {
        panic!("the child {pid} is killed and reaped: {error}");
    }
    (stopped, std::process::ExitStatus::from_raw(status).signal())
}

/// `group_of` returns the process group of the child `pid`, which the caller holds unreaped.
fn group_of(pid: u32) -> io::Result<libc::pid_t> {
    let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    // SAFETY: `getpgid` takes a process id by value.
    match unsafe { libc::getpgid(id) } {
        -1 => Err(io::Error::last_os_error()),
        group => Ok(group),
    }
}

fn exited_unreaped(pid: u32) {
    seen_unreaped(pid, libc::WEXITED);
}

fn seen_unreaped(pid: u32, states: libc::c_int) {
    let id = libc::id_t::try_from(pid).expect("a process id fits id_t");
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` overwrites; the pointer outlives the
    // call.
    let found = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, id, &mut info, states | libc::WNOWAIT)
    };
    assert_eq!(found, 0, "waitid: {}", io::Error::last_os_error());
}

fn read_pid(path: &Path) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(pid) = text.trim().parse()
        {
            return pid;
        }
        assert!(
            Instant::now() < deadline,
            "{} names a process",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_missing_program_is_a_failed_start_beside_one_that_runs() {
    let scratch = Scratch::new("child-missing");
    let missing = scratch.0.join("absent");
    match run(&missing, None, LONG) {
        Ended::Unstarted(error) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
        other => panic!("the start failed, not {other:?}"),
    }
    script(&missing, "#!/bin/sh\nexit 0\n");
    assert!(exited(run(&missing, None, LONG)).status.success());
}

#[test]
fn a_program_without_the_execute_bit_is_a_failed_start_beside_one_with_it() {
    let scratch = Scratch::new("child-mode");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexit 0\n");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o644)).expect("the mode is set");
    match run(&program, None, LONG) {
        Ended::Unstarted(error) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        other => panic!("the start failed, not {other:?}"),
    }
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("the mode is set");
    assert!(exited(run(&program, None, LONG)).status.success());
}

#[test]
fn an_exit_other_than_0_returns_its_code_and_both_streams_with_or_without_standard_error() {
    let scratch = Scratch::new("child-exit");
    let program = scratch.0.join("program");
    for (text, code, stdout, stderr) in [
        ("echo out; echo err >&2; exit 3", 3, "out\n", "err\n"),
        ("echo out; exit 4", 4, "out\n", ""),
        ("echo out; echo err >&2; exit 0", 0, "out\n", "err\n"),
    ] {
        script(&program, &format!("#!/bin/sh\n{text}\n"));
        let output = exited(run(&program, None, LONG));
        assert_eq!(output.status.code(), Some(code), "{text}");
        assert_eq!(output.stdout, stdout.as_bytes(), "{text}");
        assert_eq!(output.stderr, stderr.as_bytes(), "{text}");
    }
}

#[test]
fn a_child_past_its_limit_ends_by_signal_9_and_is_reaped_beside_one_that_exits_in_time() {
    let scratch = Scratch::new("child-limit");
    let program = scratch.0.join("program");
    let recorded = scratch.0.join("pid");
    script(
        &program,
        &format!(
            "#!/bin/sh\necho $$ > {}\nexec /usr/bin/sleep 30\n",
            shell_word(&recorded)
        ),
    );
    let limit = Duration::from_secs(1);
    let counted = Cell::new(Duration::ZERO);
    let start = Instant::now();
    let ended = run_on(&program, limit, from_pid(&recorded, &counted));
    let elapsed = start.elapsed();
    match ended {
        Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(
        counted.get() >= limit,
        "the last clock reading stood {:?} past the first",
        counted.get()
    );
    assert!(
        elapsed < Duration::from_secs(20),
        "the call returned after {elapsed:?}"
    );
    assert!(
        !unreaped(read_pid(&recorded)),
        "the killed child was reaped"
    );

    let mut held = Held(
        std::process::Command::new("/usr/bin/sleep")
            .arg("30")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the held child starts"),
    );
    held.0.kill().expect("the held child is killed");
    exited_unreaped(held.0.id());
    assert!(
        unreaped(held.0.id()),
        "a killed child that no wait has reaped reads as unreaped"
    );
    held.0.wait().expect("the held child is reaped");
    assert!(!unreaped(held.0.id()), "the reaped child reads as reaped");

    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 0.05\n");
    assert!(exited(run(&program, None, LONG)).status.success());
}

#[test]
fn a_child_that_waits_on_its_descendant_is_killed_at_the_limit_and_the_descendant_lives() {
    let scratch = Scratch::new("child-descendant");
    let program = scratch.0.join("program");
    let recorded = scratch.0.join("pid");
    let marker = scratch.0.join("marker");
    let release = scratch.0.join("release");
    script(
        &program,
        &format!(
            "#!/bin/sh\n(echo $$ > {}; {}; echo lived > {}) &\nwait\n",
            shell_word(&recorded),
            released(&release),
            shell_word(&marker)
        ),
    );
    let limit = Duration::from_millis(500);
    let counted = Cell::new(Duration::ZERO);
    let ended = run_on(&program, limit, from_pid(&recorded, &counted));
    match ended {
        Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(
        counted.get() >= limit,
        "the last clock reading stood {:?} past the first",
        counted.get()
    );
    assert!(
        !marker.exists(),
        "the descendant still waits when the call returns"
    );
    fs::write(&release, b"").expect("the release is written");
    awaited(&marker);
}

#[test]
fn the_input_reaches_the_child_and_no_input_is_the_null_device() {
    let scratch = Scratch::new("child-input");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/cat\n");
    let input: Vec<u8> = (0..1 << 20).map(|at: u32| (at % 251) as u8).collect();
    assert_eq!(exited(run(&program, Some(&input), LONG)).stdout, input);
    assert_eq!(exited(run(&program, Some(b""), LONG)).stdout, b"");
    script(
        &program,
        "#!/bin/sh\nexec /usr/bin/readlink /proc/self/fd/0\n",
    );
    assert_eq!(exited(run(&program, None, LONG)).stdout, b"/dev/null\n");
    assert_ne!(
        exited(run(&program, Some(b"x"), LONG)).stdout,
        b"/dev/null\n"
    );
}

#[test]
fn a_child_that_exits_without_reading_an_input_past_a_pipe_buffer_exits_without_a_fault() {
    let scratch = Scratch::new("child-unread");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\necho done\nexit 0\n");
    let input = vec![b'x'; 1 << 20];
    let output = exited(run(&program, Some(&input), LONG));
    assert!(output.status.success());
    assert_eq!(output.stdout, b"done\n");
}

#[test]
fn the_limit_covers_the_write_of_an_input_the_child_never_reads() {
    let scratch = Scratch::new("child-blocked");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let input = vec![b'x'; 1 << 20];
    let limit = Duration::from_millis(300);
    let start = Instant::now();
    let ended = run(&program, Some(&input), limit);
    let elapsed = start.elapsed();
    assert!(
        matches!(ended, Ended::Passed(_)),
        "the limit passed, not {ended:?}"
    );
    assert!(
        elapsed >= limit && elapsed < Duration::from_secs(20),
        "{elapsed:?}"
    );
}

fn children_past_exec() -> Vec<u32> {
    let listed =
        fs::read_to_string("/proc/thread-self/children").expect("the thread's children are listed");
    let this = fs::read_link("/proc/self/exe").expect("this process's executable is named");
    listed
        .split_whitespace()
        .map(|pid| pid.parse().expect("a listed child is a process id"))
        .filter(|pid: &u32| fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| exe != this))
        .collect()
}

#[test]
fn the_limit_counts_from_a_clock_first_read_once_the_child_has_executed_its_program() {
    let scratch = Scratch::new("child-clock");
    let program = scratch.0.join("program");
    let recorded = scratch.0.join("pid");
    script(
        &program,
        &format!(
            "#!/bin/sh\necho $$ > {}\nexec /usr/bin/sleep 30\n",
            shell_word(&recorded)
        ),
    );
    assert!(
        children_past_exec().is_empty(),
        "no child of this thread runs before the call"
    );
    let mut readings: Vec<(Instant, Vec<u32>)> = Vec::new();
    let limit = Duration::from_secs(1);
    let ended = within(
        program.as_os_str(),
        &[] as &[&OsStr],
        &scratch.0,
        &caller(),
        None,
        limit,
        || {
            let now = Instant::now();
            if readings.is_empty() {
                readings.push((now, children_past_exec()));
            }
            now
        },
    )
    .expect("the start returns an outcome");
    let returned = Instant::now();
    assert!(
        matches!(ended, Ended::Passed(_)),
        "the limit passed, not {ended:?}"
    );
    let (first, running) = &readings[0];
    assert_eq!(
        running,
        &[read_pid(&recorded)],
        "the child has left this executable for its program at the first reading"
    );
    assert!(
        returned.duration_since(*first) >= limit,
        "the limit counts from the first reading"
    );
}

fn listed_environ(environ: &Environ) -> Vec<String> {
    let output = exited(
        output_within(
            OsStr::new("/usr/bin/env"),
            &[] as &[&str],
            Path::new("/"),
            environ,
            None,
            LONG,
        )
        .expect("the start returns an outcome"),
    );
    let text = String::from_utf8(output.stdout).expect("the listing is UTF-8");
    text.lines().map(str::to_owned).collect()
}

#[test]
fn the_child_gets_the_given_environment_alone_with_the_first_of_a_repeated_name() {
    let given: Environ = [("ONE", "1"), ("TWO", "2"), ("ONE", "3")]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .to_vec();
    let mut listed = listed_environ(&given);
    listed.sort();
    assert_eq!(listed, ["ONE=1", "TWO=2"]);
    let mut wider = given.clone();
    wider.push(("HOME".into(), "/case-home".into()));
    assert!(listed_environ(&wider).contains(&"HOME=/case-home".to_owned()));
}

#[test]
fn the_child_starts_in_the_given_directory() {
    let scratch = Scratch::new("child-directory");
    let output = exited(
        output_within(
            OsStr::new("/usr/bin/pwd"),
            &["-P"],
            &scratch.0,
            &caller(),
            None,
            LONG,
        )
        .expect("the start returns an outcome"),
    );
    let expected = format!("{}\n", scratch.0.display());
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
}

/// The role runs `held_stream` in a dedicated process so `run_on` retains sole ownership of the pipe's
/// read end. After `run_on` returns, the descendant writes `late` to the pipe, records the result in
/// `status`, and writes the `lived` marker. The pipe write fails when `run_on` closed its end.
fn held_stream(directory: &Path, other: &str) -> String {
    let to = if other == "1" { " >&2" } else { "" };
    let program = directory.join("held");
    let recorded = directory.join("pid");
    let marker = directory.join("lived");
    let status = directory.join("status");
    let release = directory.join("release");
    script(
        &program,
        &format!(
            "#!/bin/sh\necho $$ > {}\n(exec {other}>/dev/null; trap '' PIPE; {}; if echo late{to}; then r=written; else r=failed; fi; echo $r > {}; echo lived > {}) &\nexit 0\n",
            shell_word(&recorded),
            released(&release),
            shell_word(&status),
            shell_word(&marker)
        ),
    );
    let limit = Duration::from_millis(500);
    let counted = Cell::new(Duration::ZERO);
    let ended = run_on(
        &program,
        limit,
        once_seen(&recorded, libc::WEXITED, &counted),
    );
    let passed = match ended {
        Ended::Passed(status) => format!("code {:?}", status.code()),
        other => format!("{other:?}"),
    };
    let reaped = !unreaped(read_pid(&recorded));
    let waiting = !marker.exists();
    fs::write(&release, b"").expect("the release is written");
    awaited(&marker);
    let written = fs::read_to_string(&status).expect("the descendant records its write");
    format!(
        "{passed}, limit counted {}, reaped {reaped}, descendant waiting {waiting}, late write {}",
        counted.get() >= limit,
        written.trim()
    )
}

#[test]
fn a_child_that_exits_while_its_descendant_holds_one_stream_is_reaped_at_the_limit() {
    let scratch = Scratch::new("child-held-stream");
    let program = scratch.0.join("program");
    for (other, to) in [("2", ""), ("1", " >&2")] {
        let (role, _) = in_role(&format!("held-{other}"), Stdio::null());
        assert_eq!(
            result(&role),
            "code Some(0), limit counted true, reaped true, descendant waiting true, late write failed",
            "{other}"
        );

        let early = scratch.0.join(format!("early{other}"));
        script(
            &program,
            &format!(
                "#!/bin/sh\n(exec {other}>/dev/null; trap '' PIPE; echo early{to}; echo $? > {}) &\nexit 0\n",
                shell_word(&early)
            ),
        );
        let output = exited(run(&program, None, LONG));
        let (held, closed) = if other == "2" {
            (output.stdout, output.stderr)
        } else {
            (output.stderr, output.stdout)
        };
        assert_eq!(held, b"early\n", "{other}");
        assert_eq!(closed, b"", "{other}");
        awaited(&early);
        let written = fs::read_to_string(&early).expect("the descendant records its write");
        assert_eq!(written.trim(), "0", "a write the call still reads succeeds");
    }
}

/// The clock stands at its origin until the look hook runs, which the runner calls first once both
/// streams have ended, and then returns `origin + limit`.
#[test]
fn a_child_that_closes_both_streams_and_outlives_its_limit_is_killed_and_reaped() {
    let scratch = Scratch::new("child-closed");
    let program = scratch.0.join("program");
    script(
        &program,
        "#!/bin/sh\nexec </dev/null >/dev/null 2>/dev/null\nexec /usr/bin/sleep 30\n",
    );
    let seen = Rc::new(Cell::new(None));
    let looked = Rc::clone(&seen);
    let _looking = Looking::with(move |child| {
        looked.set(Some(child));
        None
    });
    let limit = Duration::from_secs(1);
    let origin = Instant::now();
    let start = Instant::now();
    let ended = run_on(&program, limit, || {
        if seen.get().is_some() {
            origin + limit
        } else {
            origin
        }
    });
    let elapsed = start.elapsed();
    match ended {
        Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
        other => panic!("the limit passed, not {other:?}"),
    }
    assert!(elapsed < Duration::from_secs(20), "{elapsed:?}");
    let child = seen.get().expect("the wait behind the streams looked");
    assert!(!unreaped(child), "the killed child was reaped");
}

#[test]
fn the_limit_ends_the_call_at_the_clock_reading_that_reaches_it() {
    let scratch = Scratch::new("child-fake-clock");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let limit = Duration::from_secs(60);
    let origin = Instant::now();
    let mut readings = 0_u32;
    let start = Instant::now();
    let ended = within(
        program.as_os_str(),
        &[] as &[&OsStr],
        &scratch.0,
        &caller(),
        None,
        limit,
        || {
            readings += 1;
            match readings {
                1 => origin,
                2..=4 => origin + limit - Duration::from_nanos(1),
                _ => origin + limit,
            }
        },
    )
    .expect("the start returns an outcome");
    assert!(
        matches!(ended, Ended::Passed(_)),
        "the limit passed, not {ended:?}"
    );
    assert!(
        readings >= 5,
        "the call read the clock until it reached the limit: {readings}"
    );
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
}

/// `joined_then_reaped` starts a member in the process group that `leader` leads and then reaps
/// `leader`, an unreaped child of the calling thread. The member reads a pipe whose writing end
/// its guard keeps open, and its group holds the id of `leader` in use until the guard kills and
/// reaps it.
///
/// # Errors
///
/// `joined_then_reaped` returns the spawn's error, the error of reading the member's group, or an
/// error that names another group than `leader`; each leaves `leader` unreaped. It returns the
/// wait's error when the reap of `leader` fails.
fn joined_then_reaped(leader: u32) -> io::Result<Held> {
    let group = libc::pid_t::try_from(leader).map_err(io::Error::other)?;
    let member = Held(
        Command::new("/usr/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(group)
            .spawn()?,
    );
    let joined = group_of(member.0.id())?;
    if joined != group {
        return Err(io::Error::other(format!("the member's group is {joined}")));
    }
    uninterrupted(|| {
        // SAFETY: `waitpid` takes a null status pointer and reaps the child `group` of the calling
        // thread.
        match unsafe { libc::waitpid(group, std::ptr::null_mut(), libc::__WNOTHREAD) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    })?;
    Ok(member)
}

/// The stand-in leads a process group of its own. At the runner's look, the hook starts a second
/// member of that group, reaps the leader and returns `None`, so the runner's own `waitid` by the
/// leader's id follows and returns `ECHILD`. The group holds that id in use until the case reaps
/// the member behind the call. A kill by the reaped id fails with `ESRCH`, and the runner reports
/// a failed kill in its sentence, so the comparison of the whole sentence shows that the runner
/// returned ahead of its kill path. The member's group shows that the id stayed in use through
/// the look, and the member's stop shows that no SIGKILL reached that group.
#[test]
fn a_child_another_wait_reaped_is_a_wait_fault_at_the_limit_and_gets_no_signal() {
    let program = OsStr::new("/usr/bin/true");
    let mut command = Command::new(program);
    command.process_group(0);
    let joined = Rc::new(Cell::new(None));
    let record = Rc::clone(&joined);
    let mut looked = false;
    let looking = Looking::with(move |leader| {
        if !std::mem::replace(&mut looked, true) {
            record.set(Some((leader, joined_then_reaped(leader))));
        }
        None
    });
    let origin = Instant::now();
    let mut readings = 0_u32;
    let start = |streams: &dyn Fn(&mut Command)| {
        streams(&mut command);
        command.spawn()
    };
    let outcome = super::run(start, program, None, LONG, || {
        readings += 1;
        if readings == 1 { origin } else { origin + LONG }
    });
    drop(looking);
    assert_eq!(
        readings, 2,
        "a count other than two shows that the drain of the child's streams did not read the \
         clock exactly once, as it does where the start gave the child no pipe"
    );
    let (leader, member) = joined.take().expect("the runner looked at its child");
    let member = member.expect("the member joins the leader's group and the leader is reaped");
    let refusal = outcome.expect_err("a child another wait reaped cannot be waited for");
    assert_eq!(
        format!("{:?}: {}", refusal.kind(), refusal.sentence()),
        "Fault: `/usr/bin/true`: it cannot be waited for: No child processes (os error 10)"
    );
    let held = member.0.id();
    let group = group_of(held).expect("the member's group is read");
    assert_eq!(
        u32::try_from(group).ok(),
        Some(leader),
        "the member holds the reaped leader's id as its group behind the runner's look"
    );
    let stopped = halted(held, &mut || halt_state(held));
    assert!(
        matches!(stopped, Ok(true)),
        "the member stops at the case's SIGSTOP, so no SIGKILL reached its group: {stopped:?}"
    );
}

#[test]
fn an_end_of_both_streams_first_read_at_the_limit_passes_it_beside_one_read_before() {
    for late in [true, false] {
        let scratch = Scratch::new("child-late-end");
        let program = scratch.0.join("program");
        let recorded = scratch.0.join("pid");
        script(
            &program,
            &format!("#!/bin/sh\necho $$ > {}\nexit 0\n", shell_word(&recorded)),
        );
        let origin = Instant::now();
        let mut readings = 0_u32;
        let ended = run_on(&program, LONG, || {
            readings += 1;
            match readings {
                1 => origin,
                2 => {
                    exited_unreaped(read_pid(&recorded));
                    origin
                }
                _ if late => origin + LONG,
                _ => origin,
            }
        });
        match (late, ended) {
            (true, Ended::Passed(status)) => assert_eq!(status.code(), Some(0)),
            (false, Ended::Exited(output)) => assert!(output.status.success()),
            (late, other) => panic!("late {late}: {other:?}"),
        }
        assert!(!unreaped(read_pid(&recorded)), "the child was reaped");
    }
}

#[test]
fn a_limit_past_the_clock_s_range_runs_with_no_deadline_beside_one_within_it() {
    let scratch = Scratch::new("child-overflow");
    let program = scratch.0.join("program");
    script(&program, "#!/bin/sh\nexec /usr/bin/sleep 0.2\n");
    for (limit, deadline) in [(Duration::MAX, false), (LONG, true)] {
        let origin = Instant::now();
        assert_eq!(origin.checked_add(limit).is_some(), deadline, "{limit:?}");
        let mut readings = 0_u32;
        let ended = run_on(&program, limit, || {
            readings += 1;
            origin
        });
        assert!(exited(ended).status.success(), "{limit:?}");
        assert_eq!(readings > 1, deadline, "{limit:?}: {readings} readings");
    }
}

/// The role runs `exit_first` in a dedicated process, where the child's exit ends both streams at
/// once, so the drain reads the clock twice. The second reading waits for the child's exit and
/// every reading behind the third returns `origin + LONG`.
fn exit_first(directory: &Path) -> String {
    let program = directory.join("exits");
    let recorded = directory.join("pid");
    script(
        &program,
        &format!("#!/bin/sh\necho $$ > {}\nexit 0\n", shell_word(&recorded)),
    );
    let origin = Instant::now();
    let mut readings = 0_u32;
    let ended = run_on(&program, LONG, || {
        readings += 1;
        match readings {
            1 | 3 => origin,
            2 => {
                exited_unreaped(read_pid(&recorded));
                origin
            }
            _ => origin + LONG,
        }
    });
    match ended {
        Ended::Exited(output) => format!(
            "exited {:?} behind {readings} readings",
            output.status.code()
        ),
        other => format!("{other:?} behind {readings} readings"),
    }
}

/// The stand-in records its id, closes both streams and exits once `release` stands, or sleeps
/// when `exits` is false. The clock stands at its origin through the first look, which finds the
/// child running. The reading behind that look releases the child and waits for its exit only
/// when `exits` is true. In both cases the reading returns `origin`; every later reading returns
/// `origin + LONG`. When the next look finds the exit, `run_on` returns `Ended::Exited`; when the
/// child keeps running, `run_on` reads the clock once more and returns `Ended::Passed`. The role's
/// row finds the child exited on the first look. `run_on` returns after three readings; a fourth
/// would return `origin + LONG`.
#[test]
fn an_exit_seen_before_the_next_clock_reading_is_exited_beside_a_child_that_runs_at_the_limit() {
    let (role, _) = in_role("exit-first", Stdio::null());
    assert_eq!(result(&role), "exited Some(0) behind 3 readings");
    for exits in [true, false] {
        let scratch = Scratch::new("child-late-exit");
        let program = scratch.0.join("program");
        let recorded = scratch.0.join("pid");
        let release = scratch.0.join("release");
        let rest = if exits {
            format!("{}\nexit 0", released(&release))
        } else {
            "exec /usr/bin/sleep 60".to_owned()
        };
        script(
            &program,
            &format!(
                "#!/bin/sh\necho $$ > {}\nexec >/dev/null 2>/dev/null\n{rest}\n",
                shell_word(&recorded)
            ),
        );
        let looks = Rc::new(Cell::new(0_u32));
        let counter = Rc::clone(&looks);
        let _looking = Looking::with(move |_| {
            counter.set(counter.get() + 1);
            None
        });
        let origin = Instant::now();
        let mut released_at: Option<u32> = None;
        let mut later = 0_u32;
        let ended = run_on(&program, LONG, || {
            if released_at.is_some() {
                later += 1;
                return origin + LONG;
            }
            if looks.get() > 0 {
                released_at = Some(looks.get());
                if exits {
                    fs::write(&release, b"").expect("the release is written");
                    exited_unreaped(read_pid(&recorded));
                }
            }
            origin
        });
        assert_eq!(released_at, Some(1), "the reading behind the first look");
        match (exits, ended) {
            (true, Ended::Exited(output)) => {
                assert!(output.status.success());
                assert_eq!(later, 0, "the call read the clock behind the exit");
            }
            (false, Ended::Passed(status)) => {
                assert_eq!(status.signal(), Some(libc::SIGKILL));
                assert_eq!(later, 1, "one reading reached the limit");
            }
            (exits, other) => panic!("exits {exits}: {other:?}"),
        }
        assert!(!unreaped(read_pid(&recorded)), "the child was reaped");
    }
}

/// Each row scripts one failed look: at the limit, where `stopped` looks first, or behind the end
/// of both streams, where the wait loop does. The hook records the id of the child the runner
/// holds. The case sends SIGSTOP and then SIGKILL to any child the runner leaves running. A child
/// that the runner's SIGKILL reached first ends by it and reads as ended in place of stopped.
#[test]
fn a_look_that_fails_stops_and_reaps_the_child_beside_echild_which_leaves_it_running() {
    for (at_limit, number, text) in [
        (true, libc::EPERM, "Operation not permitted (os error 1)"),
        (false, libc::EPERM, "Operation not permitted (os error 1)"),
        (true, libc::ECHILD, "No child processes (os error 10)"),
        (false, libc::ECHILD, "No child processes (os error 10)"),
    ] {
        let row = format!("at the limit {at_limit}, error {number}");
        let scratch = Scratch::new("child-look");
        let program = scratch.0.join("program");
        let streams = if at_limit {
            ""
        } else {
            "exec >/dev/null 2>/dev/null\n"
        };
        script(
            &program,
            &format!("#!/bin/sh\n{streams}exec /usr/bin/sleep 60\n"),
        );
        let (looking, seen) = Looking::failing(number);
        let origin = Instant::now();
        let mut readings = 0_u32;
        let start = Instant::now();
        let outcome = within(
            program.as_os_str(),
            &[] as &[&OsStr],
            &scratch.0,
            &caller(),
            None,
            LONG,
            || {
                readings += 1;
                if at_limit && readings > 1 {
                    return origin + LONG;
                }
                origin
            },
        );
        let elapsed = start.elapsed();
        drop(looking);
        let child = seen.get().expect("the runner looked at its child");
        let left = status_of(child);
        let ended = left.map(|_| stopped_then_killed(child));
        let refusal = outcome.expect_err("a failed look is a fault");
        assert_eq!(
            format!("{:?}: {}", refusal.kind(), refusal.sentence()),
            format!(
                "Fault: `{}`: it cannot be waited for: {text}",
                program.display()
            ),
            "{row}"
        );
        if number == libc::ECHILD {
            assert_eq!(left, Some(false), "{row}: the child runs on");
            assert_eq!(
                ended,
                Some((true, Some(libc::SIGKILL))),
                "{row}: the child stopped at the case's SIGSTOP, so the runner sent it no SIGKILL"
            );
        } else {
            assert_eq!(left, None, "{row}: the child was reaped");
            assert!(
                elapsed < Duration::from_secs(30),
                "{row}: the kill ended the child ahead of its 60 seconds: {elapsed:?}"
            );
        }
    }
}

/// `held_reader` starts `/usr/bin/cat` as the leader of a process group of its own and returns
/// its id beside the writing end of the pipe it reads, so the stand-in lives until a signal ends
/// it or the caller drops that end. With `action` the child sets SIGTERM to it between its fork
/// and its exec. `exec` preserves `SIG_IGN` and `SIG_DFL`.
///
/// # Panics
///
/// `held_reader` panics ahead of the spawn under a SIGCHLD action that `refuse_ignored_sigchld`
/// refuses, where an ended child would give its id up with no wait.
fn held_reader(action: Option<libc::sighandler_t>) -> (u32, io::PipeWriter) {
    if let Err(reason) = crate::process::refuse_ignored_sigchld() {
        panic!("the stand-in is not started: {reason}");
    }
    let (reader, writer) = io::pipe().expect("a pipe is made");
    let mut command = Command::new("/usr/bin/cat");
    command
        .stdin(reader)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    if let Some(action) = action {
        // SAFETY: The hook runs in the forked child before `exec`. `signal` is async-signal-safe
        // and touches no memory of the parent, and the hook reads errno with
        // `io::Error::last_os_error()` if it returns `SIG_ERR`.
        unsafe {
            command.pre_exec(move || match libc::signal(libc::SIGTERM, action) {
                libc::SIG_ERR => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
    }
    let child = command.spawn().expect("the stand-in starts").id();
    (child, writer)
}

/// The `default` and `ignored` rows both send SIGTERM before the call. The `default` child ends
/// by it, so the stop of the `ignored` row is that of a stand-in SIGTERM cannot end.
#[test]
fn a_child_stops_and_ends_by_signal_9_also_where_it_ignores_sigterm_beside_one_killed_first() {
    let (term, kill) = (libc::SIGTERM, libc::SIGKILL);
    for (row, action, first, expected) in [
        ("inherited", None, None, (true, Some(kill))),
        (
            "ignored",
            Some(libc::SIG_IGN),
            Some((term, 1)),
            (true, Some(kill)),
        ),
        (
            "default",
            Some(libc::SIG_DFL),
            Some((term, 1)),
            (false, Some(term)),
        ),
        ("killed", None, Some((kill, 1)), (false, Some(kill))),
        ("group killed", None, Some((kill, -1)), (false, Some(kill))),
    ] {
        let (child, _input) = held_reader(action);
        let id = libc::pid_t::try_from(child).expect("a process id fits pid_t");
        let first = first.map(|(signal, to)| sent(to * id, signal));
        let ended = stopped_then_killed(child);
        assert!(matches!(first, None | Some(Ok(()))), "{row}: {first:?}");
        assert_eq!(ended, expected, "{row}");
        assert_eq!(status_of(child), None, "{row}: the call reaped it");
    }
}

#[test]
fn a_stop_lost_to_sigcont_is_sent_again_and_a_failed_look_still_kills_and_reaps() {
    let (child, _input) = held_reader(None);
    let id = libc::pid_t::try_from(child).expect("a process id fits pid_t");
    let (mut looks, mut continued) = (0_u32, None);
    let (stopped, signal) = stopped_then_killed_by(child, &mut || {
        looks += 1;
        if looks == 1 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let state = halt_state(child)?;
        if state == Some(libc::CLD_STOPPED) && continued.is_none() {
            continued = Some(sent(id, libc::SIGCONT));
            return Ok(None);
        }
        Ok(state)
    });
    assert!(matches!(continued, Some(Ok(()))), "{continued:?}");
    assert!(matches!(stopped, Ok(true)), "{stopped:?}");
    assert_eq!(signal, Some(libc::SIGKILL));
    assert_eq!(status_of(child), None, "the call reaped the stand-in");

    let (child, _input) = held_reader(None);
    let (stopped, signal) = stopped_then_killed_by(child, &mut || {
        Err(io::Error::from_raw_os_error(libc::EINVAL))
    });
    assert_eq!(
        stopped.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EINVAL))
    );
    assert_eq!(signal, Some(libc::SIGKILL));
    assert_eq!(status_of(child), None, "the call reaped the stand-in");
}

/// The case of a failed look passes in a test process that ignores `SIGTERM` and in one that
/// blocks it: the case sends its stand-in SIGSTOP and SIGKILL alone.
#[test]
fn the_case_of_a_failed_look_passes_under_an_ignored_and_under_a_blocked_sigterm() {
    let name = "a_look_that_fails_stops_and_reaps_the_child_beside_echild_which_leaves_it_running";
    for option in ["--ignore-signal=TERM", "--block-signal=TERM"] {
        crate::restart::passes_under(module_path!(), name, &[option]);
    }
}

#[test]
fn a_child_of_another_thread_reads_as_no_child_of_the_looking_thread() {
    let mut held = Command::new("/usr/bin/sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the held child starts");
    let child = held.id();
    let own = status_of(child);
    let other = thread::spawn(move || status_of(child)).join();
    held.kill().expect("the held child is killed");
    held.wait().expect("the held child is reaped");
    assert_eq!(
        own,
        Some(false),
        "the thread that started the child sees it"
    );
    assert_eq!(
        other.expect("the other thread looked"),
        None,
        "another thread sees no child under that id"
    );
}

/// A payload of this size passes the largest capacity an unprivileged process may give a pipe and
/// the 16 pages a new pipe holds.
///
/// # Panics
///
/// `past_a_pipe` panics on a host whose `fs.pipe-max-size` is above [`CAPTURED`], naming the
/// setting and its value.
fn past_a_pipe() -> usize {
    let setting = "/proc/sys/fs/pipe-max-size";
    let read = fs::read_to_string(setting).unwrap_or_else(|error| panic!("{setting}: {error}"));
    let largest: usize = read
        .trim()
        .parse()
        .unwrap_or_else(|error| panic!("{setting} holds {read:?}: {error}"));
    assert!(
        largest <= CAPTURED,
        "fs.pipe-max-size is {largest}, above the {CAPTURED} bytes this case captures of a stream"
    );
    // SAFETY: `sysconf` takes a name by value and returns a number.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page = usize::try_from(page).expect("the page size is a positive number");
    largest.max(16 * page) + 1
}

const CAPTURED: usize = 1 << 28;

fn filled(stream: &[u8], length: usize, byte: u8) -> bool {
    stream.len() == length && stream.iter().all(|&held| held == byte)
}

#[test]
fn both_streams_are_read_whole_while_either_passes_a_pipes_capacity() {
    let scratch = Scratch::new("child-capacity");
    let program = scratch.0.join("program");
    let big = past_a_pipe();
    for (text, large) in [
        (
            format!("/usr/bin/head -c {big} /dev/zero | /usr/bin/tr '\\0' e >&2; printf out"),
            b'e',
        ),
        (
            format!("/usr/bin/head -c {big} /dev/zero | /usr/bin/tr '\\0' o; printf err >&2"),
            b'o',
        ),
    ] {
        script(&program, &format!("#!/bin/sh\n{text}\nexit 5\n"));
        let output = exited(run(&program, None, LONG));
        assert_eq!(output.status.code(), Some(5), "{text}");
        if large == b'e' {
            assert_eq!(output.stdout, b"out", "{text}");
            assert!(filled(&output.stderr, big, large), "{text}: stderr");
        } else {
            assert!(filled(&output.stdout, big, large), "{text}: stdout");
            assert_eq!(output.stderr, b"err", "{text}");
        }
    }
}

struct Scripted {
    answers: Vec<io::Result<Vec<u8>>>,
    calls: usize,
}

impl Read for Scripted {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        let bytes = self.answers.remove(0)?;
        into[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }
}

fn scripted(answers: Vec<io::Result<Vec<u8>>>) -> Option<Scripted> {
    Some(Scripted { answers, calls: 0 })
}

#[test]
fn a_read_appends_ends_passes_over_or_faults_by_what_the_pipe_answers() {
    let program = OsStr::new("prog");
    let mut chunk = vec![0; 16];
    let mut into = Vec::new();
    let mut stream = scripted(vec![Ok(b"never".to_vec())]);
    read(&mut stream, &mut into, 0, program, &mut chunk).expect("no event reads nothing");
    assert_eq!(stream.as_ref().map(|stream| stream.calls), Some(0));
    for kind in [io::ErrorKind::Interrupted, io::ErrorKind::WouldBlock] {
        let mut stream = scripted(vec![Err(kind.into())]);
        read(&mut stream, &mut into, libc::POLLIN, program, &mut chunk).expect("passed over");
        assert!(stream.is_some(), "{kind:?} keeps the stream");
        assert!(into.is_empty(), "{kind:?} appends nothing");
    }
    let mut stream = scripted(vec![Ok(b"bytes".to_vec()), Ok(Vec::new())]);
    read(&mut stream, &mut into, libc::POLLIN, program, &mut chunk).expect("read");
    assert_eq!(into, b"bytes");
    read(&mut stream, &mut into, libc::POLLHUP, program, &mut chunk).expect("ended");
    assert!(stream.is_none(), "an empty read ends the stream");
    let mut stream = scripted(vec![Err(io::Error::other("boom"))]);
    let fault = read(&mut stream, &mut into, libc::POLLIN, program, &mut chunk)
        .expect_err("a failed read is a fault");
    assert_eq!(fault.kind(), crate::hit_gate::Kind::Fault);
    assert_eq!(
        fault.sentence().to_string(),
        "`prog`: its output cannot be read: boom"
    );
}

/// Under a limit that refuses every request of the allocator, a read's bytes that find no room in
/// the stream's buffer are the marked fault behind exactly one refused request, the buffer's: a
/// sentence for the fault, kept or dropped, would be a second request, which cannot fail and ends
/// the test executable.
#[test]
fn a_read_whose_bytes_find_no_room_is_the_marked_fault_behind_one_request() {
    let program = OsStr::new("prog");
    let mut chunk = vec![0; 16];
    let mut into = Vec::new();
    let mut stream: Option<&[u8]> = Some(b"bytes");
    let (outcome, refused) = limited(0, || {
        refusals(|| read(&mut stream, &mut into, libc::POLLIN, program, &mut chunk))
    });
    assert!(outcome.is_err_and(|fault| fault.is_unfit()));
    assert_eq!(refused, 1, "refused requests");
    assert!(into.is_empty());
}

/// Under the same limit the drain of a child's pipes ends at its first act, the reservation of the
/// read buffer, with the marked fault behind that one refused request.
#[test]
fn a_drain_whose_read_buffer_finds_no_room_is_the_marked_fault_behind_one_request() {
    let pipes = Pipes {
        stdin: None,
        input: &[],
        stdout: None,
        stderr: None,
        out: Vec::new(),
        err: Vec::new(),
    };
    let mut now = Instant::now;
    let (drained, refused) = limited(0, || {
        refusals(|| pipes.drain(OsStr::new("prog"), None, &mut now))
    });
    assert!(matches!(drained, Drained::Failed(fault) if fault.is_unfit()));
    assert_eq!(refused, 1, "refused requests");
}

/// Behind a drain that ended in the marked fault, a stop whose look fails kills and reaps the
/// child and returns the marked fault with nothing asked of the allocator: an arm that words the
/// stop ahead of its test of the mark asks for the stop's sentence. Behind a worded fault the same
/// stop adds its sentence, with `; ` between the two.
#[test]
fn a_failed_stop_behind_a_drain_s_fault_is_the_mark_unworded_or_both_sentences() {
    let program = OsStr::new("prog");
    let unread = "`prog`: its output cannot be read: boom";
    let unlooked = "`prog`: it cannot be waited for: Operation not permitted (os error 1)";
    crate::process::tests::sole_waiter();
    for (drain, sentence) in [
        (Refusal::unfit(), None),
        (
            Refusal::fault(Text::from(unread)),
            Some(format!("{unread}; {unlooked}")),
        ),
    ] {
        let sleep = Command::new("/usr/bin/sleep")
            .arg("60")
            .stdin(Stdio::null())
            .spawn();
        let mut child = Held(sleep.expect("sleep starts"));
        let id = child.0.id();
        let (looking, seen) = Looking::failing(libc::EPERM);
        let (fault, bytes) = asked(|| undrained(&mut child.0, program, drain));
        drop(looking);
        assert_eq!(seen.get(), Some(id), "the stop looked at the child");
        assert_eq!(status_of(id), None, "the child is reaped");
        let status = child.0.try_wait().expect("the status is held");
        assert_eq!(
            status.and_then(|status| status.signal()),
            Some(libc::SIGKILL),
            "the child is killed"
        );
        match sentence {
            None => {
                assert!(fault.is_unfit());
                assert_eq!(bytes, 0, "bytes asked");
            }
            Some(sentence) => {
                assert!(!fault.is_unfit());
                assert_eq!(fault.sentence().to_string(), sentence);
            }
        }
    }
}

/// The words of a failed stop, over values built by hand: the look's sentence, the kill's and the
/// wait's in that order, with `; ` between two. No case makes a kill or a wait of a real child
/// fail, since the look hook scripts the look alone.
#[test]
fn a_failed_stop_is_worded_look_then_kill_then_wait() {
    let look = "`prog`: it cannot be waited for: Operation not permitted (os error 1)";
    let kill = "`prog`: it cannot be killed: No such process (os error 3)";
    let wait = "`prog`: it cannot be waited for: No child processes (os error 10)";
    for (held, sentence) in [
        ([true, false, false], look.to_owned()),
        ([false, true, false], kill.to_owned()),
        ([false, false, true], wait.to_owned()),
        ([true, true, false], format!("{look}; {kill}")),
        ([true, false, true], format!("{look}; {wait}")),
        ([false, true, true], format!("{kill}; {wait}")),
        ([true, true, true], format!("{look}; {kill}; {wait}")),
    ] {
        let error = |held: bool, number| held.then(|| io::Error::from_raw_os_error(number));
        let stop = Unstopped {
            look: error(held[0], libc::EPERM),
            kill: error(held[1], libc::ESRCH),
            wait: error(held[2], libc::ECHILD),
        };
        let fault = stop.worded(OsStr::new("prog"));
        assert!(!fault.is_unfit(), "{held:?}");
        assert_eq!(fault.sentence().to_string(), sentence, "{held:?}");
    }
}

#[test]
fn a_poll_timeout_rounds_up_to_a_millisecond_and_saturates_at_the_largest_int() {
    for (left, expected) in [
        (Duration::ZERO, 0),
        (Duration::from_nanos(1), 1),
        (Duration::from_millis(1), 1),
        (Duration::from_millis(1) + Duration::from_nanos(1), 2),
        (Duration::from_secs(u64::MAX), libc::c_int::MAX),
    ] {
        assert_eq!(milliseconds(left), expected, "{left:?}");
    }
}

fn flags(fd: i32) -> libc::c_int {
    // SAFETY: The caller's pipe keeps `fd` open, and `F_GETFL` returns its flags as an integer.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    assert_ne!(flags, -1, "fcntl: {}", io::Error::last_os_error());
    flags
}

#[test]
fn nonblocking_sets_the_flag_on_the_one_end_it_is_given() {
    let (reader, writer) = io::pipe().expect("a pipe is made");
    assert_eq!(flags(reader.as_raw_fd()) & libc::O_NONBLOCK, 0);
    nonblocking(reader.as_fd()).expect("the flag is set");
    assert_ne!(flags(reader.as_raw_fd()) & libc::O_NONBLOCK, 0);
    assert_eq!(flags(writer.as_raw_fd()) & libc::O_NONBLOCK, 0);
}

#[test]
fn the_three_pipe_ends_of_a_started_child_are_set_nonblocking_beside_their_flags_before() {
    let mut child = Held(
        Command::new("/usr/bin/sleep")
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the child starts"),
    );
    let pipes = Pipes::of(&mut child.0, b"input");
    let ends = [
        pipes.stdin.as_ref().map(AsRawFd::as_raw_fd),
        pipes.stdout.as_ref().map(AsRawFd::as_raw_fd),
        pipes.stderr.as_ref().map(AsRawFd::as_raw_fd),
    ]
    .map(|end| end.expect("the call holds the end"));
    for end in ends {
        assert_eq!(flags(end) & libc::O_NONBLOCK, 0, "{end}");
    }
    pipes.nonblocking().expect("the flags are set");
    for end in ends {
        assert_ne!(flags(end) & libc::O_NONBLOCK, 0, "{end}");
    }
    drop(pipes);
    child.0.kill().expect("the child is killed");
    child.0.wait().expect("the child is reaped");
}

#[test]
fn a_child_stopped_under_trace_is_no_exit_and_ends_by_signal_9_at_the_limit() {
    for mode in ["traced", "traced-closed"] {
        let scratch = Scratch::new("child-traced");
        fs::write(scratch.0.join("mode"), mode).expect("the mode is written");
        let recorded = scratch.0.join("pid");
        let start = Start::new(STARTED);
        let mut environ: Environ = vec![
            (STARTED.into(), start.place().into()),
            (ROLE.into(), scratch.0.clone().into_os_string()),
        ];
        environ.extend(caller());
        let ended = within(
            std::env::current_exe()
                .expect("the test executable is named")
                .as_os_str(),
            &[
                "--exact",
                "measurement_frame::child::tests::role_of_the_isolated_cases",
                "--test-threads=1",
            ],
            &scratch.0,
            &environ,
            None,
            Duration::from_millis(500),
            once_seen(
                &recorded,
                libc::WSTOPPED | libc::WEXITED,
                &Cell::new(Duration::ZERO),
            ),
        )
        .expect("the start returns an outcome");
        match ended {
            Ended::Passed(status) => assert_eq!(status.signal(), Some(libc::SIGKILL), "{mode}"),
            other => panic!("{mode}: the limit passed, not {other:?}"),
        }
        start.expect_taken();
        assert!(
            !unreaped(read_pid(&recorded)),
            "{mode}: the killed child was reaped"
        );
    }
}

/// With no deadline, a child that closes both streams and then stands stopped under trace ends the
/// call: the runner kills and reaps it and returns its status with the streams read. Nothing else
/// ends that wait, since the child stays stopped until its tracer acts. A runner that reads such a
/// child as running waits for ever; the case's watchdog then kills the child, which ends the call
/// behind the case's own bound, and the case fails.
#[test]
fn a_child_stopped_under_trace_behind_both_streams_ends_a_call_with_no_deadline() {
    const WATCHDOG: Duration = Duration::from_secs(15);
    crate::process::tests::sole_waiter();
    let scratch = Scratch::new("child-traced");
    fs::write(scratch.0.join("mode"), "traced-closed").expect("the mode is written");
    let recorded = scratch.0.join("pid");
    let start = Start::new(STARTED);
    let mut environ: Environ = vec![
        (STARTED.into(), start.place().into()),
        (ROLE.into(), scratch.0.clone().into_os_string()),
    ];
    environ.extend(caller());
    let (directory, written) = (scratch.0.clone(), recorded.clone());
    let (sender, receiver) = std::sync::mpsc::channel();
    let runner = thread::spawn(move || {
        let ended = within(
            std::env::current_exe()
                .expect("the test executable is named")
                .as_os_str(),
            &[
                "--exact",
                "measurement_frame::child::tests::role_of_the_isolated_cases",
                "--test-threads=1",
            ],
            &directory,
            &environ,
            None,
            Duration::MAX,
            Instant::now,
        );
        let reaped = !unreaped(read_pid(&written));
        sender
            .send((Instant::now(), ended, reaped))
            .expect("the case takes the outcome");
    });
    let begun = Instant::now();
    let outcome = receiver.recv_timeout(WATCHDOG);
    if outcome.is_err() {
        let pid = libc::pid_t::try_from(read_pid(&recorded)).expect("a process id fits pid_t");
        sent(pid, libc::SIGKILL).expect("the watchdog kills the stopped child");
    }
    runner.join().expect("the runner's thread ends");
    let (ended_at, ended, reaped) = outcome.expect("the call ends with no deadline");
    assert!(ended_at.duration_since(begun) < WATCHDOG);
    match ended.expect("the start returns an outcome") {
        Ended::Exited(output) => {
            assert_eq!(output.status.signal(), Some(libc::SIGKILL));
        }
        other => panic!("the child ended, not {other:?}"),
    }
    assert!(reaped, "the killed child was reaped");
    start.expect_taken();
}

fn in_role(mode: &str, stdin: Stdio) -> (Scratch, std::process::Output) {
    let scratch = Scratch::new("child-role");
    fs::write(scratch.0.join("mode"), mode).expect("the mode is written");
    let marker = scratch.0.join("marker");
    script(
        &scratch.0.join("program"),
        &format!("#!/bin/sh\necho started > {}\n", shell_word(&marker)),
    );
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args([
            "--exact",
            "measurement_frame::child::tests::role_of_the_isolated_cases",
            "--test-threads=1",
        ])
        .env(ROLE, &scratch.0)
        .stdin(stdin);
    let start = Start::of(&mut command, STARTED);
    let output = command.output().expect("the role starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    start.expect_taken();
    (scratch, output)
}

fn result(scratch: &Scratch) -> String {
    fs::read_to_string(scratch.0.join("result")).expect("the role ran and wrote its result")
}

#[test]
fn role_of_the_isolated_cases() {
    if started_again(STARTED).is_none() {
        return;
    }
    let directory = std::env::var_os(ROLE).expect("the role is given a directory");
    let directory = PathBuf::from(directory);
    let mode = fs::read_to_string(directory.join("mode")).expect("the mode is read");
    let outcome = match mode.as_str() {
        "stdin" => {
            let own = fs::read_link("/proc/self/fd/0").expect("standard input is named");
            fs::write(directory.join("own"), own.as_os_str().as_encoded_bytes())
                .expect("the role's own input is recorded");
            output_within(
                OsStr::new("/usr/bin/readlink"),
                &["/proc/self/fd/0"],
                &directory,
                &caller(),
                None,
                LONG,
            )
        }
        mode @ ("traced" | "traced-closed") => {
            crate::restart::trace_me();
            fs::write(directory.join("pid"), std::process::id().to_string())
                .expect("the role's id is recorded");
            let mut held = Command::new("/usr/bin/sleep");
            held.arg("30");
            if mode == "traced-closed" {
                held.stdout(Stdio::null()).stderr(Stdio::null());
            }
            panic!("the role is replaced: {}", held.exec());
        }
        mode @ ("held-1" | "held-2") => {
            let held = held_stream(&directory, mode.trim_start_matches("held-"));
            fs::write(directory.join("result"), held).expect("the result is written");
            return;
        }
        "exit-first" => {
            let exited = exit_first(&directory);
            fs::write(directory.join("result"), exited).expect("the result is written");
            return;
        }
        mode => {
            let (disposition, program) = match mode.strip_suffix("-nul") {
                Some(disposition) => (disposition, OsString::from("pro\0gram")),
                None => (mode, directory.join("program").into_os_string()),
            };
            let (mut reader, writer) = io::pipe().expect("a pipe is made");
            // SAFETY: `writer` is open, and `F_SETFD` with no flag clears its close-on-exec flag.
            let kept = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFD, 0) };
            assert_eq!(kept, 0, "fcntl: {}", io::Error::last_os_error());
            if disposition == "ignored" {
                // SAFETY: This process runs the role alone, and `SIG_IGN` is a valid signal disposition.
                let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
                assert_ne!(previous, libc::SIG_ERR);
            }
            if disposition == "nocldwait" {
                // SAFETY: This process runs the role alone, and all-zero bytes are a valid `sigaction`
                // whose action is the default.
                let set = unsafe {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_flags = libc::SA_NOCLDWAIT;
                    libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
                };
                assert_eq!(set, 0, "sigaction: {}", io::Error::last_os_error());
            }
            let outcome =
                output_within(&program, &[] as &[&str], &directory, &caller(), None, LONG);
            drop(writer);
            reader
                .read_to_end(&mut Vec::new())
                .expect("each program the call started has ended");
            outcome
        }
    };
    let written = match outcome {
        Ok(Ended::Exited(output)) => String::from_utf8(output.stdout).expect("UTF-8"),
        Ok(other) => format!("{other:?}"),
        Err(refusal) => format!("{:?}: {}", refusal.kind(), refusal.sentence()),
    };
    fs::write(directory.join("result"), written).expect("the result is written");
}

#[test]
fn a_program_name_that_holds_a_nul_is_named_whole_in_the_fault_beside_its_failed_start() {
    let (scratch, _) = in_role("ignored-nul", Stdio::null());
    assert_eq!(
        result(&scratch),
        format!(
            "Fault: `pro\0gram` is not started: {}",
            crate::process::SIGCHLD_IGNORED
        )
    );
    let (scratch, _) = in_role("default-nul", Stdio::null());
    let unstarted = result(&scratch);
    assert!(
        unstarted.starts_with("Unstarted(") && unstarted.contains("InvalidInput"),
        "{unstarted}"
    );
}

#[test]
fn an_ignored_sigchld_is_a_fault_before_the_spawn_beside_the_default_that_starts() {
    for (mode, reason) in [
        ("ignored", crate::process::SIGCHLD_IGNORED),
        ("nocldwait", crate::process::SIGCHLD_NOCLDWAIT),
    ] {
        let (scratch, _) = in_role(mode, Stdio::null());
        let program = scratch.0.join("program");
        assert_eq!(
            result(&scratch),
            format!("Fault: `{}` is not started: {reason}", program.display())
        );
        assert!(
            !scratch.0.join("marker").exists(),
            "{mode}: no child started"
        );
    }
    let (scratch, _) = in_role("default", Stdio::null());
    assert_eq!(result(&scratch), "");
    assert!(scratch.0.join("marker").exists(), "the child started");
}

#[test]
fn a_caller_whose_input_is_a_file_gives_a_child_without_input_the_null_device() {
    let holder = Scratch::new("child-role-input");
    let file = holder.0.join("input");
    fs::write(&file, b"bytes").expect("the input is written");
    let opened = fs::File::open(&file).expect("the input opens");
    let (scratch, _) = in_role("stdin", Stdio::from(opened));
    let own = fs::read_to_string(scratch.0.join("own")).expect("the role recorded its input");
    assert_eq!(
        own,
        file.display().to_string(),
        "the role's input is the file"
    );
    assert_eq!(result(&scratch), "/dev/null\n");
}

#[test]
fn the_isolated_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "role_of_the_isolated_cases",
        STARTED,
        &[ROLE],
        &|directory| {
            fs::write(directory.join("mode"), "default").expect("the mode is written");
            std::os::unix::fs::symlink("/bin/true", directory.join("program"))
                .expect("the program is linked");
        },
        "the mode is read",
    );
    for (name, claims) in [
        (
            "a_child_stopped_under_trace_is_no_exit_and_ends_by_signal_9_at_the_limit",
            2,
        ),
        (
            "a_child_stopped_under_trace_behind_both_streams_ends_a_call_with_no_deadline",
            1,
        ),
        (
            "an_ignored_sigchld_is_a_fault_before_the_spawn_beside_the_default_that_starts",
            3,
        ),
        (
            "a_caller_whose_input_is_a_file_gives_a_child_without_input_the_null_device",
            1,
        ),
        (
            "a_child_that_exits_while_its_descendant_holds_one_stream_is_reaped_at_the_limit",
            2,
        ),
        (
            "an_exit_seen_before_the_next_clock_reading_is_exited_beside_a_child_that_runs_at_the_limit",
            1,
        ),
        (
            "a_program_name_that_holds_a_nul_is_named_whole_in_the_fault_beside_its_failed_start",
            2,
        ),
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, STARTED, &[ROLE], claims);
    }
}

/// A searched program whose first candidate is an executable text with no interpreter line fails
/// its start with the kernel's `ENOEXEC`, and the text never runs. The control gives the same text
/// an interpreter line: the start runs it and it writes its marker.
#[test]
fn a_searched_program_the_kernel_refuses_fails_its_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let scratch = Scratch::new("child-refused");
        let line = if interpreter { "#!/bin/sh\n" } else { "" };
        script(
            &scratch.0.join("tool"),
            &format!("{line}echo ran > \"${{0%/*}}/ran\"\n"),
        );
        let environ: Environ = vec![("PATH".into(), scratch.0.clone().into_os_string())];
        let ended = output_within(
            OsStr::new("tool"),
            &[] as &[&OsStr],
            &scratch.0,
            &environ,
            None,
            LONG,
        )
        .expect("the start returns an outcome");
        let ran = scratch.0.join("ran").try_exists().expect("the entry reads");
        assert_eq!(ran, interpreter, "{ended:?}");
        match ended {
            Ended::Unstarted(error) => {
                assert!(!interpreter, "{error}");
                assert_eq!(error.raw_os_error(), Some(libc::ENOEXEC));
            }
            Ended::Exited(output) => {
                assert!(interpreter && output.status.success(), "{output:?}");
            }
            Ended::Passed(status) => panic!("the start ran past its limit: {status}"),
        }
    }
}
