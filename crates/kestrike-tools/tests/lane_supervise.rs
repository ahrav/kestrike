//! `Case::tool` invokes `lane-supervise` through Cargo's test-built `kestrike-tools` binary in the
//! case's scratch directory.

#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::tools::lane_supervise::{GRACE, LAUNCH, PROBE, REAP, TIMED_OUT, UNREAD, USAGE};

use crate::process_support::{Pinned, Stat};
use crate::restart::own_proc;
use crate::rust_lane::scanned;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const HANG: Duration = Duration::from_secs(60);

/// The bound on one run of the tool to its end: the tool's grace and reap, and [`HANG`] for the
/// command's limit and the tool's lines.
const RUN: Duration = Duration::from_secs(GRACE.as_secs() + REAP.as_secs() + HANG.as_secs());

/// The command's limit, in seconds, of the drain-stop case, whose wait for its marker is
/// [`Case::awaited_beside`]. [`OUTLASTED`] holds this limit and no longer one.
const LIMIT: u64 = 600;

/// The bound of [`Case::awaited_beside`] on a run of the tool whose command's limit is [`LIMIT`]:
/// the sum of the tool's timed waits on such a run, which are its two probe waits ([`PROBE`]
/// each), the launch ([`LAUNCH`]), the command's limit, and the grace ([`GRACE`]) and the reap
/// ([`REAP`]) of the stop or the drain behind it, with [`HANG`] on top. [`HANG`] covers what the
/// sum leaves out: the tool's wait of up to a second for each line it writes outside those waits,
/// and its start, its fork and the steps between its waits, which no timer bounds. A run with
/// `--end` has further waits, which the sum does not hold.
const OUTLASTED: Duration = Duration::from_secs(
    2 * PROBE.as_secs()
        + LAUNCH.as_secs()
        + LIMIT
        + GRACE.as_secs()
        + REAP.as_secs()
        + HANG.as_secs(),
);

const LOOK: Duration = Duration::from_millis(10);

struct Case(PathBuf);

impl Drop for Case {
    fn drop(&mut self) {
        let marker = self.0.as_os_str();
        let carriers = marker.to_str().map(scanned).and_then(Result::ok);
        for pid in carriers.unwrap_or_default() {
            if let Ok(held) = Pinned::carrying(pid, "RUNNER_TRACKING_ID", marker) {
                let _ = held.signal(libc::SIGKILL);
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Dropping a `Tool` enters child cleanup when `try_wait()` returns `Ok(None)`.
struct Tool(Child);

impl Tool {
    fn started(mut command: Command) -> Self {
        Self(command.spawn().expect("the binary starts"))
    }

    fn id(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.0.id()).expect("a process id fits pid_t")
    }

    fn signal(&mut self, signal: libc::c_int) {
        let running = self.0.try_wait().expect("the tool is polled").is_none();
        assert!(running, "the tool ended ahead of its signal {signal}");
        // SAFETY: `kill` takes two integers, and the poll above found the tool unreaped.
        assert_eq!(unsafe { libc::kill(self.id(), signal) }, 0);
    }

    fn reaped(&mut self) -> Option<ExitStatus> {
        let began = Instant::now();
        loop {
            match self.0.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if began.elapsed() < HANG => thread::sleep(LOOK),
                _ => return None,
            }
        }
    }

    fn ended(&mut self) -> ExitStatus {
        let status = self.reaped();
        status.unwrap_or_else(|| panic!("the tool {} runs on {HANG:?}", self.id()))
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            // SAFETY: `kill` takes two integers, and the poll above found the tool unreaped.
            unsafe { libc::kill(self.id(), libc::SIGCONT) };
            let _ = self.0.kill();
            let _ = self.reaped();
        }
    }
}

struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
    took: Duration,
}

impl Case {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("lane-supervise-", &root).expect("the scratch is made"))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn text(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.path(name)).ok()
    }

    fn tool(&self, args: &[&str]) -> Command {
        let mut command = Command::new(BINARY);
        command
            .arg(".")
            .arg("lane-supervise")
            .args(args)
            .env("SCRATCH", &self.0)
            .env("RUNNER_TRACKING_ID", &self.0)
            .current_dir(&self.0)
            .stdin(Stdio::null());
        command
    }

    fn log(&self) -> File {
        File::create(self.path("err")).expect("the log is made")
    }

    fn ran(&self, args: &[&str]) -> Ran {
        self.ran_within(args, RUN)
    }

    /// `ran_within` runs the tool to its end and panics where the run outlasts `limit`: it then
    /// kills the tool, and the case's drop ends the command the tool left.
    fn ran_within(&self, args: &[&str], limit: Duration) -> Ran {
        let began = Instant::now();
        let output = crate::restart::bounded(self.tool(args), limit);
        Ran {
            code: output.status.code(),
            out: String::from_utf8(output.stdout).expect("standard output is UTF-8"),
            err: String::from_utf8(output.stderr).expect("standard error is UTF-8"),
            took: began.elapsed(),
        }
    }

    fn awaited(&self, name: &str) -> String {
        let began = Instant::now();
        loop {
            match self.text(name) {
                Some(text) if text.ends_with('\n') => return text,
                _ => assert!(began.elapsed() < HANG, "{name} was not written"),
            }
            thread::sleep(LOOK);
        }
    }

    /// `awaited_beside` reads the tool's state and the file `name` in turn, until a reading finds
    /// a line feed at the file's end. Its one cutoff is [`OUTLASTED`], above the sum of the tool's
    /// timed waits: where the command's setup never completes, a tool that keeps those waits and
    /// spends less than [`HANG`] outside them ends first, and the wait fails at that end.
    ///
    /// # Panics
    ///
    /// `awaited_beside` panics where a reading finds the tool ended and no such line feed, with the
    /// tool's status and the text of the case's log, and where [`OUTLASTED`] passes with the tool
    /// running and no such reading, with the text of that log. A reading that finds the line feed
    /// returns the file's text whatever the tool's state.
    fn awaited_beside(&self, tool: &mut Tool, name: &str) -> String {
        let began = Instant::now();
        loop {
            let ended = tool.0.try_wait().expect("the tool is polled");
            match (self.text(name), ended) {
                (Some(text), _) if text.ends_with('\n') => return text,
                (_, Some(status)) => panic!(
                    "the tool ended ahead of {name} with {status}: {:?}",
                    self.text("err")
                ),
                _ => assert!(
                    began.elapsed() < OUTLASTED,
                    "{name} was not written while the tool ran on {OUTLASTED:?}: {:?}",
                    self.text("err")
                ),
            }
            thread::sleep(LOOK);
        }
    }
}

/// `id` reads a marker that a command wrote as its process ID: decimal digits that start with `1`
/// to `9`, followed by one line feed.
///
/// # Panics
///
/// `id` panics if `marker` violates the format or its value exceeds `libc::pid_t::MAX`.
fn id(marker: &str) -> libc::pid_t {
    let digits = marker.strip_suffix('\n').filter(|digits| {
        !digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    digits
        .and_then(|digits| digits.parse().ok())
        .unwrap_or_else(|| panic!("{marker:?} is no process ID"))
}

/// `stat` returns `None` where the read of `/proc/<pid>/stat` fails with `ENOENT` or `ESRCH`.
///
/// # Panics
///
/// `stat` panics where [`own_proc`] refuses `/proc`, the read fails with another error, or the
/// record fails to parse or names another ID.
fn stat(pid: libc::pid_t) -> Option<Stat> {
    own_proc();
    Stat::read(pid).unwrap_or_else(|error| panic!("{error}"))
}

fn running(marker: &str) -> bool {
    stat(id(marker)).is_some_and(|stat| stat.state != b'Z')
}

fn ended(marker: &str) {
    let began = Instant::now();
    while running(marker) {
        assert!(began.elapsed() < HANG, "the process {marker:?} still runs");
        thread::sleep(LOOK);
    }
}

fn quiet(mut command: Command) -> (Option<i32>, Duration) {
    let began = Instant::now();
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let status = Tool::started(command).ended();
    (status.code(), began.elapsed())
}

#[test]
fn a_command_s_exit_status_is_the_tool_s() {
    let rows = [
        ("exit 0", 0),
        ("exit 7", 7),
        ("exit 124", 124),
        ("exit 255", 255),
        ("kill -SEGV $$", 128 + libc::SIGSEGV),
        ("kill -KILL $$", 128 + libc::SIGKILL),
        ("kill -TERM $$", 128 + libc::SIGTERM),
    ];
    for (text, code) in rows {
        let case = Case::new();
        let ran = case.ran(&["30s", "bash", "-c", &format!("echo printed; {text}")]);
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err.as_str()),
            (Some(code), "printed\n", ""),
            "{text}"
        );
    }
}

const TRAPPING: &str = "trap 'echo stopped > \"$SCRATCH/stopped\"; exit 3' TERM\n\
                        sleep 600 &\necho $! > \"$SCRATCH/member\"\necho $$ > \"$SCRATCH/leader\"\nwait\n";

#[test]
fn a_command_that_passes_its_limit_gets_term_and_the_tool_exits_124() {
    let case = Case::new();
    let ran = case.ran(&["0.5", "bash", "-c", TRAPPING]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            Some(i32::from(TIMED_OUT)),
            "deadline: bash passed 0.5; stopping it\n"
        ),
        "{}",
        ran.out
    );
    assert!(ran.took >= Duration::from_millis(500), "{:?}", ran.took);
    assert!(
        ran.took < GRACE,
        "the leader's exit ends the grace: {:?}",
        ran.took
    );
    assert_eq!(case.text("stopped").as_deref(), Some("stopped\n"));
    for name in ["leader", "member"] {
        assert!(!running(&case.awaited(name)), "the {name} runs on");
    }
}

const IGNORING: &str = "trap '' TERM\necho $$ > \"$SCRATCH/leader\"\nwhile :; do sleep 0.1; done\n";

#[test]
fn a_command_that_ignores_term_gets_kill_at_the_end_of_the_grace() {
    let case = Case::new();
    let ran = case.ran(&["0.2", "bash", "-c", IGNORING]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            Some(i32::from(TIMED_OUT)),
            "deadline: bash passed 0.2; stopping it\n"
        )
    );
    assert!(
        ran.took >= GRACE,
        "the KILL came ahead of the grace: {:?}",
        ran.took
    );
    assert!(ran.took < GRACE + REAP + REAP, "{:?}", ran.took);
    assert!(!running(&case.awaited("leader")), "the leader runs on");
}

#[test]
fn a_term_to_the_tool_stops_the_group_and_the_tool_exits_143() {
    let case = Case::new();
    let mut command = case.tool(&["600", "bash", "-c", TRAPPING]);
    command.stdout(Stdio::null()).stderr(case.log());
    let mut tool = Tool::started(command);
    let leader = case.awaited("leader");
    let began = Instant::now();
    tool.signal(libc::SIGTERM);
    let status = tool.ended();
    assert_eq!(
        (status.code(), status.signal(), case.text("err").as_deref()),
        (Some(128 + libc::SIGTERM), None, Some(""))
    );
    assert!(began.elapsed() < GRACE, "the leader's exit ends the grace");
    assert_eq!(case.text("stopped").as_deref(), Some("stopped\n"));
    assert!(!running(&leader), "the leader runs on");
    assert!(!running(&case.awaited("member")), "the member runs on");
}

#[test]
fn a_drained_command_leaves_no_member_and_an_undrained_one_keeps_its_member() {
    let leaving = "sleep 3 &\necho $! > \"$SCRATCH/member\"\nexit 5\n";
    for drain in [true, false] {
        let case = Case::new();
        let mut args = vec!["30s", "bash", "-c", leaving];
        if drain {
            args.insert(0, "--drain");
        }
        let (code, took) = quiet(case.tool(&args));
        assert_eq!(code, Some(5), "drain {drain}");
        assert!(took < Duration::from_secs(2), "drain {drain}: {took:?}");
        let member = case.awaited("member");
        assert_eq!(running(&member), !drain, "drain {drain}");
        ended(&member);
    }
}

#[test]
fn a_drained_member_that_ignores_term_gets_kill_at_the_end_of_the_drain() {
    let case = Case::new();
    let leaving = "bash -c 'trap \"\" TERM; echo $$ > \"$SCRATCH/member\"; while :; do sleep 0.1; done' &\n\
                   until [ -s \"$SCRATCH/member\" ]; do sleep 0.01; done\nexit 6\n";
    let (code, took) = quiet(case.tool(&["--drain", "30s", "bash", "-c", leaving]));
    assert_eq!(code, Some(6));
    assert!(
        took >= GRACE,
        "the KILL came ahead of the drain's bound: {took:?}"
    );
    assert!(took < GRACE + REAP, "{took:?}");
    ended(&case.awaited("member"));
}

const MARKING: &str = "echo ran > \"$SCRATCH/ran\"";

#[test]
fn a_limit_of_another_form_starts_no_command() {
    let refused = [
        "1line",
        "",
        ".5",
        "1e3",
        "inf",
        "-1",
        "1ms",
        "18446744073709551616",
        "9223372036854775807",
        "99999999999999999999d",
    ];
    for limit in refused {
        let case = Case::new();
        let ran = case.ran(&[limit, "bash", "-c", MARKING]);
        let line = format!(
            "deadline: the limit {limit} of bash is no count of seconds, minutes, hours or days; \
             bash is not started\n"
        );
        assert_eq!(
            (ran.code, ran.err),
            (Some(i32::from(UNREAD)), line),
            "{limit:?}"
        );
        assert_eq!(case.text("ran"), None, "{limit:?}");
    }
    for limit in ["000001", "1s", "1m", "1h", "1d", "0.5", "2.", "999999h"] {
        let case = Case::new();
        let ran = case.ran(&[limit, "bash", "-c", MARKING]);
        assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""), "{limit:?}");
        assert_eq!(case.text("ran").as_deref(), Some("ran\n"), "{limit:?}");
    }
}

#[test]
fn a_fractional_limit_counts_in_the_unit_of_its_number() {
    let case = Case::new();
    let ran = case.ran(&["0.02m", "sleep", "600"]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            Some(i32::from(TIMED_OUT)),
            "deadline: sleep passed 0.02m; stopping it\n"
        )
    );
    assert!(ran.took >= Duration::from_millis(1200), "{:?}", ran.took);
    assert!(ran.took < Duration::from_secs(20), "{:?}", ran.took);
}

#[test]
fn a_call_without_a_command_is_refused() {
    let rows: [&[&str]; 8] = [
        &[],
        &["5"],
        &["--drain"],
        &["--drain", "5"],
        &["--end"],
        &["--end", "end"],
        &["--end", "end", "5"],
        &["--drain", "--end", "end", "5"],
    ];
    for args in rows {
        let case = Case::new();
        let ran = case.ran(args);
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err),
            (Some(i32::from(UNREAD)), "", format!("deadline: {USAGE}\n")),
            "{args:?}"
        );
        assert_eq!(case.text("end"), None, "{args:?}");
    }
}

/// The end the lane tells apart at a wait of 137: the tool exits 137 for a command that SIGKILL
/// ended and for one that exited 137, and the end file states which.
#[test]
fn a_command_s_end_stands_in_the_end_file_apart_from_the_tool_s_exit() {
    let rows: [(&[&str], &str, i32, &str); 7] = [
        (&["30s"], "kill -KILL $$", 128 + libc::SIGKILL, "signal 9\n"),
        (&["30s"], "exit 137", 137, "exit 137\n"),
        (&["30s"], "exit 0", 0, "exit 0\n"),
        (&["30s"], "exit 255", 255, "exit 255\n"),
        (
            &["30s"],
            "kill -TERM $$",
            128 + libc::SIGTERM,
            "signal 15\n",
        ),
        (&["0.5"], TRAPPING, i32::from(TIMED_OUT), "exit 3\n"),
        (
            &["0.5"],
            "exec sleep 600",
            i32::from(TIMED_OUT),
            "signal 15\n",
        ),
    ];
    for (limit, text, code, end) in rows {
        for drain in [false, true] {
            let case = Case::new();
            let mut args = vec!["--end", "end"];
            if drain {
                args.insert(0, "--drain");
            }
            args.extend(limit);
            args.extend(["bash", "-c", text]);
            let ran = case.ran(&args);
            assert_eq!(
                (ran.code, case.text("end").as_deref()),
                (Some(code), Some(end)),
                "{args:?}: {}",
                ran.err
            );
        }
    }
}

#[test]
fn a_tool_that_sigkill_ends_leaves_an_empty_end_file_and_its_command_running() {
    let case = Case::new();
    let leading = "echo $$ > \"$SCRATCH/leader\"\nexec sleep 600\n";
    let mut command = case.tool(&["--end", "end", "600", "bash", "-c", leading]);
    command.stdout(Stdio::null()).stderr(case.log());
    let mut tool = Tool::started(command);
    let leader = case.awaited("leader");
    tool.signal(libc::SIGKILL);
    let status = tool.ended();
    assert_eq!(
        (
            status.code(),
            status.signal(),
            case.text("end").as_deref(),
            case.text("err").as_deref()
        ),
        (None, Some(libc::SIGKILL), Some(""), Some(""))
    );
    assert!(running(&leader), "the command ended with its supervisor");
}

#[test]
fn an_end_file_that_cannot_be_made_starts_no_command() {
    let case = Case::new();
    fs::write(case.path("kept"), "kept\n").expect("the file is written");
    std::os::unix::fs::symlink("target", case.path("link")).expect("the link is made");
    let rows = [
        ("kept", "File exists (os error 17)"),
        ("link", "File exists (os error 17)"),
        ("absent/end", "No such file or directory (os error 2)"),
        ("", "No such file or directory (os error 2)"),
    ];
    for (name, error) in rows {
        let ran = case.ran(&["--end", name, "30s", "bash", "-c", MARKING]);
        let line = format!(
            "deadline: the end file {name} of bash was not created: {error}; bash is not started\n"
        );
        assert_eq!(
            (ran.code, ran.err),
            (Some(i32::from(UNREAD)), line),
            "{name:?}"
        );
        assert_eq!(case.text("ran"), None, "{name:?}");
    }
    assert_eq!(case.text("kept").as_deref(), Some("kept\n"));
    assert!(!case.path("target").exists(), "the link's target was made");
    let ran = case.ran(&["--end", "end", "1line", "bash", "-c", MARKING]);
    assert_eq!(ran.code, Some(i32::from(UNREAD)), "{}", ran.err);
    assert_eq!((case.text("end"), case.text("ran")), (None, None));
}

#[test]
fn an_ignored_sigchld_is_refused_ahead_of_any_start() {
    let case = Case::new();
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("--ignore-signal=CHLD")
        .arg(BINARY)
        .args([".", "lane-supervise", "30s", "bash", "-c", MARKING])
        .env("SCRATCH", &case.0)
        .current_dir(&case.0)
        .stdin(Stdio::null());
    let output = crate::restart::bounded(command, HANG);
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).as_ref()
        ),
        (
            Some(i32::from(UNREAD)),
            "deadline: SIGCHLD is ignored, so the child's exit cannot be read; bash is not started\n"
        )
    );
    assert_eq!(case.text("ran"), None);
}

#[test]
fn a_program_that_does_not_start_exits_127_or_126_with_its_reason() {
    let case = Case::new();
    let plain = case.path("plain");
    fs::write(&plain, "#!/bin/sh\n").expect("the file is written");
    fs::set_permissions(&plain, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    let rows: [(&Path, i32); 3] = [
        (Path::new("/nonexistent/program"), 127),
        (&plain, 126),
        (&case.0, 126),
    ];
    for (program, code) in rows {
        let name = program.to_str().expect("the path is UTF-8");
        let ran = case.ran(&["30s", name]);
        assert_eq!(
            (ran.code, ran.out.as_str()),
            (Some(code), ""),
            "{name}: {}",
            ran.err
        );
        let opening = format!("deadline: {name} is not started: ");
        assert!(ran.err.starts_with(&opening), "{name}: {}", ran.err);
        assert_eq!(ran.err.matches('\n').count(), 1, "{name}: {}", ran.err);
    }
}

/// `full` returns the read and write ends of a full pipe. Keeping the read end open and idle
/// makes writes block.
fn full() -> (File, File) {
    let mut ends = [0; 2];
    // SAFETY: `ends` is storage for the two descriptors `pipe2` writes.
    assert_eq!(
        unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) },
        0
    );
    // SAFETY: `pipe2` returned two open descriptors that no other owner holds.
    let (read, mut write) = unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) };
    let block = [0_u8; 4096];
    loop {
        match write.write(&block) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("the pipe fills: {error}"),
        }
    }
    // SAFETY: `write` is an open descriptor, and `F_SETFL` with 0 clears `O_NONBLOCK` on it.
    assert_eq!(
        unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETFL, 0) },
        0
    );
    (read, write)
}

#[test]
fn a_standard_error_that_takes_no_byte_holds_no_stop() {
    let case = Case::new();
    let (held, taking) = full();
    let began = Instant::now();
    let mut command = case.tool(&["0.3", "sleep", "600"]);
    command.stdout(Stdio::null()).stderr(taking);
    let status = Tool::started(command).ended();
    assert_eq!(status.code(), Some(i32::from(TIMED_OUT)));
    assert!(began.elapsed() < GRACE, "{:?}", began.elapsed());
    drop(held);
}

fn until(what: &str, holds: impl Fn() -> bool) {
    let began = Instant::now();
    while !holds() {
        assert!(began.elapsed() < HANG, "{what}");
        thread::sleep(LOOK);
    }
}

/// The tool's line of the stop fails with `EFBIG` on a standard error at its file size limit, and
/// the stop goes on: the TERM reaches the leader, whose trap writes `stopped`, and the tool exits
/// 124. A leader that got the KILL and no TERM leaves no such file. The run also ends inside the
/// grace on the clock.
#[test]
fn a_standard_error_at_the_file_size_limit_holds_no_stop() {
    let case = Case::new();
    let log = case.path("stderr");
    fs::write(&log, vec![b'x'; 4096]).expect("the file is written");
    let stderr = fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .expect("the file opens");
    let mut command = case.tool(&["1", "bash", "-c", TRAPPING]);
    command.stdout(Stdio::null()).stderr(stderr);
    // SAFETY: the hook runs in the forked child ahead of `exec` and calls `getrlimit`, `setrlimit`,
    // `signal`, `sigemptyset`, `sigaddset` and `sigprocmask`, which are async-signal-safe, on
    // storage of its own.
    unsafe {
        command.pre_exec(|| {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            limit.rlim_cur = 4096;
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            libc::signal(libc::SIGXFSZ, libc::SIG_DFL);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGXFSZ);
            if libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let began = Instant::now();
    let status = Tool::started(command).ended();
    assert_eq!(
        (status.code(), status.signal()),
        (Some(i32::from(TIMED_OUT)), None)
    );
    assert!(began.elapsed() < GRACE, "{:?}", began.elapsed());
    assert_eq!(case.text("stopped").as_deref(), Some("stopped\n"));
    for name in ["leader", "member"] {
        assert!(!running(&case.awaited(name)), "the {name} runs on");
    }
    let held = fs::metadata(&log).expect("the file stands").len();
    assert_eq!(held, 4096, "the file took a byte past its limit");
}

#[test]
fn a_signal_recorded_while_the_leader_ends_still_reaches_the_group() {
    let case = Case::new();
    let leaving = "sleep 600 > /dev/null 2>&1 &\necho $! > \"$SCRATCH/member\"\n\
                   echo $$ > \"$SCRATCH/leader\"\n\
                   until [ -e \"$SCRATCH/go\" ]; do sleep 0.05; done\nexit 5\n";
    let mut command = case.tool(&["600", "bash", "-c", leaving]);
    command.stdout(Stdio::null()).stderr(case.log());
    let mut tool = Tool::started(command);
    let (leader, member) = (case.awaited("leader"), case.awaited("member"));
    let own = tool.id();
    tool.signal(libc::SIGSTOP);
    until("the tool stops", || {
        stat(own).is_some_and(|stat| stat.state == b'T')
    });
    tool.signal(libc::SIGTERM);
    fs::write(case.path("go"), "").expect("the leader is released");
    until("the leader ends unreaped", || {
        stat(id(&leader)).is_some_and(|stat| stat.state == b'Z')
    });
    assert!(running(&member), "the member ended ahead of the stop");
    tool.signal(libc::SIGCONT);
    let status = tool.ended();
    assert_eq!(
        (status.code(), case.text("err").as_deref()),
        (Some(128 + libc::SIGTERM), Some(""))
    );
    assert!(!running(&member), "the member runs on");
}

const MEMBER: &str = "#!/bin/bash\ntrap ': > \"$SCRATCH/termed\"' TERM\necho $$ > \"$SCRATCH/member\"\n\
                      while :; do sleep 0.1; done\n";

#[test]
fn a_stop_inside_a_drain_kills_the_group_at_once_with_the_leader_held_unreaped() {
    let case = Case::new();
    let member = case.path("member.sh");
    crate::stand_in::executable_private(&member, MEMBER);
    // `set +m` keeps the member in the leader's group under a shell whose job control an exported
    // `SHELLOPTS` turns on.
    let leaving = "set +m\n\"$SCRATCH/member.sh\" > /dev/null 2>&1 &\n\
                   until [ -s \"$SCRATCH/member\" ]; do sleep 0.01; done\n\
                   echo $$ > \"$SCRATCH/leader\"\nexit 6\n";
    let limit = LIMIT.to_string();
    let mut command = case.tool(&["--drain", &limit, "bash", "-c", leaving]);
    command.stdout(Stdio::null()).stderr(case.log());
    let mut tool = Tool::started(command);
    let leader = case.awaited_beside(&mut tool, "leader");
    let member = case.awaited_beside(&mut tool, "member");
    until("the drain's TERM reaches the member", || {
        case.path("termed").exists()
    });
    let own = tool.id();
    let group = id(&leader);
    assert_eq!(
        stat(group).map(|stat| (stat.state, stat.parent, stat.group)),
        Some((b'Z', own, group)),
        "the leader is the tool's unreaped child and leads its group while the group is signalled"
    );
    assert!(running(&member), "the member ended at the TERM");
    let began = Instant::now();
    tool.signal(libc::SIGTERM);
    let status = tool.ended();
    assert_eq!(status.code(), Some(6));
    assert!(began.elapsed() < GRACE / 2, "{:?}", began.elapsed());
    ended(&member);
}

#[test]
fn a_case_that_unwinds_with_its_tool_stopped_leaves_no_process_of_its_marker() {
    let mut started = Vec::new();
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let case = Case::new();
        let mut command = case.tool(&["600", "bash", "-c", TRAPPING]);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let mut tool = Tool::started(command);
        let own = tool.id();
        started.extend([own, id(&case.awaited("leader"))]);
        started.push(id(&case.awaited("member")));
        tool.signal(libc::SIGSTOP);
        until("the tool stops", || {
            stat(own).is_some_and(|stat| stat.state == b'T')
        });
        panic!("the case fails with its tool stopped");
    }));
    assert!(unwound.is_err());
    let [tool, leader, member] = started[..] else {
        panic!("the tool, the leader and the member started: {started:?}");
    };
    until("the guard reaps the tool", || stat(tool).is_none());
    for pid in [leader, member] {
        until(&format!("the process {pid} ends"), || {
            stat(pid).is_none_or(|stat| stat.state == b'Z')
        });
    }
}

#[test]
fn a_marker_that_is_no_process_id_fails_the_look_at_its_process() {
    let malformed = [
        "self\n",
        "\n",
        "1 \n",
        "01\n",
        "-1\n",
        "1/../self\n",
        "1",
        "99999999999\n",
    ];
    for marker in malformed {
        let looked = std::panic::catch_unwind(|| running(marker));
        assert!(looked.is_err(), "{marker:?} read as {looked:?}");
    }
    assert!(
        running(&format!("{}\n", std::process::id())),
        "this process reads as ended"
    );
    let mut child = Tool::started(Command::new("true"));
    let reaped = format!("{}\n", child.id());
    child.ended();
    assert!(!running(&reaped), "a reaped child reads as running");
}

/// The child stands in for the tool: it writes one line to the case's log, exits 23 where that
/// write succeeded, and writes no `leader`. The wait ends at the child's exit, and its failure is
/// the child's status and that line, whole. The failure comes inside [`HANG`], which a wait that
/// reads the child's state at its own bound alone does not keep; the time does not show which
/// reading of the wait found the exit.
#[test]
fn a_tool_that_ends_ahead_of_an_awaited_file_fails_the_wait_with_its_status_and_error_text() {
    let case = Case::new();
    let mut command = Command::new("sh");
    command
        .args(["-c", "echo kept >&2 && exit 23"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(case.log());
    let mut tool = Tool::started(command);
    let began = Instant::now();
    let wait = std::panic::AssertUnwindSafe(|| case.awaited_beside(&mut tool, "leader"));
    let failed = std::panic::catch_unwind(wait).expect_err("the wait fails");
    let took = began.elapsed();
    let said = failed
        .downcast_ref::<String>()
        .expect("the failure is a sentence");
    assert_eq!(
        said,
        "the tool ended ahead of leader with exit status: 23: Some(\"kept\\n\")"
    );
    assert!(took < HANG, "the wait failed {took:?} behind its start");
}

/// The run's bound is two seconds and the command's limit ten minutes. The case fails at the
/// bound with the tool killed, and the case's drop ends the command the tool left.
#[test]
fn a_run_of_the_tool_that_outlasts_its_bound_fails_its_case_and_leaves_no_process() {
    let case = Case::new();
    let marker = case
        .0
        .to_str()
        .expect("the scratch path is UTF-8")
        .to_owned();
    let began = Instant::now();
    let run = std::panic::AssertUnwindSafe(|| {
        case.ran_within(&["600", "sleep", "600"], Duration::from_secs(2))
    });
    let failed = std::panic::catch_unwind(run).err().expect("the run fails");
    let said = failed
        .downcast_ref::<String>()
        .expect("the failure is a sentence");
    assert!(said.contains("ran past 2s"), "{said}");
    assert!(began.elapsed() < HANG, "{:?}", began.elapsed());
    drop(case);
    until("a process of the case runs on", || {
        scanned(&marker).is_ok_and(|carriers| carriers.is_empty())
    });
}
