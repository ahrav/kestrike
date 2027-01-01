#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;
use rustix::fs::OFlags;

use crate::chaos_receipt_replay::streams::{polling, watchable};
use crate::process_support::{Pinned, Stat, report};
use crate::restart::own_proc;
use crate::rust_lane::scanned;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const ESCALATE: Duration = Duration::from_secs(60);

const REAP: Duration = Duration::from_secs(10);

/// `PREMISE` bounds a wait for a test precondition. Three consecutive waits have a combined
/// budget shorter than `ESCALATE`.
const PREMISE: Duration = Duration::from_secs(15);

const _: () = assert!(PREMISE.as_nanos() * 3 < ESCALATE.as_nanos());

/// `PROMPT` bounds a wait for the tool's response or the effect of a signal it sends. It stays
/// below `REAP`, so a response that waits out the tool's reap bound fails its case.
const PROMPT: Duration = Duration::from_secs(5);

const _: () = assert!(PROMPT.as_nanos() < REAP.as_nanos());

const WALK: Duration = Duration::from_secs(10);

const STEP: Duration = Duration::from_millis(10);

const STOPS: u32 = 100_000;

const LOOK: Duration = Duration::from_millis(10);

const HELD: Duration = Duration::from_millis(300);

const WORD: libc::c_long = 0;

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

impl Case {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("reach-hold-", &root).expect("the scratch is made"))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn written(&self, name: &str) -> u32 {
        let mut pid = None;
        let read = within(PREMISE, || {
            pid = fs::read_to_string(self.path(name))
                .ok()
                .and_then(|text| text.trim().parse().ok());
            pid.is_some()
        });
        assert!(read, "the command wrote no process ID to {name}");
        pid.unwrap_or_default()
    }

    /// `logged` decodes the case's `err` log as UTF-8, substituting U+FFFD for each invalid
    /// sequence. A log that cannot be read fails the case.
    fn logged(&self) -> String {
        let path = self.path("err");
        let bytes = fs::read(&path)
            .unwrap_or_else(|error| panic!("the log {} cannot be read: {error}", path.display()));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[test]
fn a_log_keeps_its_lines_beside_a_byte_that_is_no_utf_8() {
    let case = Case::new();
    fs::write(case.path("err"), b"before\n\xff\nbehind\n").expect("the log is written");
    assert_eq!(case.logged(), "before\n\u{fffd}\nbehind\n");
}

#[test]
#[should_panic(expected = "cannot be read")]
fn a_log_that_cannot_be_read_fails_its_case() {
    let case = Case::new();
    case.logged();
}

fn within(bound: Duration, mut done: impl FnMut() -> bool) -> bool {
    let began = Instant::now();
    while !done() {
        if began.elapsed() >= bound {
            return false;
        }
        thread::sleep(LOOK);
    }
    true
}

fn state(pid: u32) -> Option<u8> {
    let record = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let close = record.iter().rposition(|&byte| byte == b')')?;
    record.get(close + 2).copied()
}

fn finished(pid: u32) -> bool {
    let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    match Stat::read(id) {
        Ok(record) => record.is_none_or(|record| record.state == b'Z'),
        Err(_) => false,
    }
}

fn described(tool: u32, child: u32) -> bool {
    let Ok(entries) = fs::read_dir(format!("/proc/{tool}/fd")) else {
        return false;
    };
    let line = format!("Pid:\t{child}");
    entries.flatten().any(|entry| {
        let link = fs::read_link(entry.path());
        let record = PathBuf::from(format!("/proc/{tool}/fdinfo")).join(entry.file_name());
        link.is_ok_and(|link| names_a_pidfd(link.as_os_str()))
            && fs::read_to_string(record).is_ok_and(|text| text.lines().any(|read| read == line))
    })
}

/// A process descriptor's link reads `anon_inode:[pidfd]`, or `pidfd:[N]` with the decimal inode
/// number `N` on kernels whose process descriptors live in pidfs.
fn names_a_pidfd(link: &std::ffi::OsStr) -> bool {
    let link = link.as_encoded_bytes();
    let inode = link
        .strip_prefix(b"pidfd:[")
        .and_then(|rest| rest.strip_suffix(b"]"));
    link == b"anon_inode:[pidfd]"
        || inode.is_some_and(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
}

#[test]
fn a_process_descriptor_link_of_an_anonymous_inode_names_a_pidfd() {
    assert!(names_a_pidfd("anon_inode:[pidfd]".as_ref()));
    assert!(!names_a_pidfd("anon_inode:[eventfd]".as_ref()));
    assert!(!names_a_pidfd("anon_inode:[pidfd] ".as_ref()));
}

#[test]
fn a_process_descriptor_link_of_pidfs_names_a_pidfd() {
    assert!(names_a_pidfd("pidfd:[12605462]".as_ref()));
    assert!(!names_a_pidfd("pidfd:[]".as_ref()));
    assert!(!names_a_pidfd("pidfd:[1260x]".as_ref()));
    assert!(!names_a_pidfd("pipe:[12605462]".as_ref()));
}

fn pipe() -> (OwnedFd, OwnedFd) {
    let (read, write) = io::pipe().expect("a pipe");
    (OwnedFd::from(read), OwnedFd::from(write))
}

fn fill(end: &OwnedFd) {
    // SAFETY: `F_GETFL` and `F_SETFL` use the live descriptor from `end` and an integer.
    let set = unsafe {
        let flags = libc::fcntl(end.as_raw_fd(), libc::F_GETFL, WORD);
        let nonblocking = libc::c_long::from(flags | libc::O_NONBLOCK);
        flags != -1 && libc::fcntl(end.as_raw_fd(), libc::F_SETFL, nonblocking) != -1
    };
    assert!(set, "premise: the end writes without blocking");
    let mut file = File::from(end.try_clone().expect("a copy of the end"));
    loop {
        match file.write(&[b'x'; 4096]) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => panic!("premise: the pipe takes its capacity: {error}"),
        }
    }
}

struct Hold {
    tool: Child,
    stop: Option<File>,
    status: File,
    writer: Option<OwnedFd>,
    read: Vec<u8>,
}

fn answer(bytes: &[u8]) -> Option<&[u8]> {
    let start = bytes.iter().position(|&byte| byte != b'\n')?;
    let end = bytes[start..].iter().position(|&byte| byte == b'\n')?;
    Some(&bytes[start..=start + end])
}

impl Hold {
    fn started(case: &Case, words: &[&str], writer: bool, err: Stdio) -> Self {
        Self::started_with(case, words, writer, err, |_| {})
    }

    fn started_with(
        case: &Case,
        words: &[&str],
        writer: bool,
        err: Stdio,
        prepare: impl FnOnce(&mut Command),
    ) -> Self {
        let mut hold = Self::ungranted(case, words, writer, err, prepare);
        hold.grant();
        hold
    }

    fn ungranted(
        case: &Case,
        words: &[&str],
        writer: bool,
        err: Stdio,
        prepare: impl FnOnce(&mut Command),
    ) -> Self {
        let mut command = Command::new(BINARY);
        command.args([".", "reach-measure", "hold"]).args(words);
        Self::through(case, command, (writer, err), pipe(), prepare)
    }

    fn through(
        case: &Case,
        mut command: Command,
        (writer, err): (bool, Stdio),
        (stop_read, stop_write): (OwnedFd, OwnedFd),
        prepare: impl FnOnce(&mut Command),
    ) -> Self {
        let (status_read, status_write) = pipe();
        command
            .env("RUNNER_TRACKING_ID", &case.0)
            .current_dir(&case.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(err);
        placed(
            &mut command,
            [stop_read.as_raw_fd(), status_write.as_raw_fd()],
        );
        prepare(&mut command);
        let tool = command.spawn().expect("the tool starts");
        Self {
            tool,
            stop: Some(File::from(stop_write)),
            status: File::from(status_read),
            writer: writer.then_some(status_write),
            read: Vec::new(),
        }
    }

    fn stop(&mut self) {
        self.stop = None;
    }

    /// The `Pid:` value of a process descriptor's fdinfo record uses the PID namespace of the procfs
    /// mount.
    fn handed(&self, case: &Case, name: &str) -> u32 {
        own_proc();
        let child = case.written(name);
        let tool = self.tool.id();
        assert!(
            within(PREMISE, || described(tool, child)),
            "premise: the tool holds a process descriptor of the child {child}, so its start returned"
        );
        child
    }

    fn grant(&mut self) {
        let tick = self.read_within(PREMISE, |bytes| !bytes.is_empty());
        assert_eq!(
            tick.as_deref(),
            Some(&b"\n"[..]),
            "premise: the tool's first line feed"
        );
    }

    fn name(&mut self, bytes: &[u8]) {
        let stop = self.stop.as_mut().expect("the stop end");
        stop.write_all(bytes).expect("a byte on the stop end");
    }

    fn signal(&mut self, signal: libc::c_int) {
        let running = self.tool.try_wait().expect("the tool is polled").is_none();
        assert!(running, "the tool ended before its signal {signal}");
        let pid = libc::pid_t::try_from(self.tool.id()).expect("a process id fits pid_t");
        // SAFETY: `kill` takes the PID and signal number by value, and the poll above found the
        // tool unreaped.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    }

    fn hung_up_within(&self, bound: Duration) -> bool {
        within(bound, || {
            let mut polled = libc::pollfd {
                fd: self.status.as_raw_fd(),
                events: 0,
                revents: 0,
            };
            // SAFETY: `polled` is one initialized `pollfd` that outlives the call.
            let answered = unsafe { libc::poll(&raw mut polled, 1, 0) };
            answered == 1 && polled.revents & libc::POLLHUP != 0
        })
    }

    fn read_within(&mut self, bound: Duration, done: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        let began = Instant::now();
        while !done(&self.read) {
            let left = bound.checked_sub(began.elapsed())?;
            let mut polled = libc::pollfd {
                fd: self.status.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let wait = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
            // SAFETY: `polled` is one initialized `pollfd` that outlives the call.
            if unsafe { libc::poll(&raw mut polled, 1, wait) } != 1 {
                continue;
            }
            let mut chunk = [0_u8; 4096];
            match self.status.read(&mut chunk) {
                Ok(0) => return Some(self.read.clone()),
                Ok(count) => self.read.extend_from_slice(&chunk[..count]),
                Err(error) => panic!("the status end cannot be read: {error}"),
            }
        }
        Some(self.read.clone())
    }

    fn line_within(&mut self, bound: Duration) -> Option<String> {
        let bytes = self.read_within(bound, |bytes| answer(bytes).is_some())?;
        let ticks = bytes.iter().take_while(|&&byte| byte == b'\n').count();
        let line = answer(&bytes).unwrap_or(&bytes[ticks..]).to_vec();
        self.read.drain(..ticks + line.len());
        Some(String::from_utf8_lossy(&line).into_owned())
    }

    fn answered_now(&mut self) -> bool {
        loop {
            let mut polled = libc::pollfd {
                fd: self.status.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `polled` is one initialized `pollfd` that outlives the call.
            if unsafe { libc::poll(&raw mut polled, 1, 0) } != 1 {
                break;
            }
            let mut chunk = [0_u8; 4096];
            match self.status.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => self.read.extend_from_slice(&chunk[..count]),
                Err(error) => panic!("the status end cannot be read: {error}"),
            }
        }
        self.read.iter().any(|&byte| byte != b'\n')
    }

    fn exit_within(&mut self, bound: Duration) -> Option<ExitStatus> {
        let mut status = None;
        within(bound, || {
            status = self.tool.try_wait().expect("the tool is polled");
            status.is_some()
        });
        status
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if matches!(self.tool.try_wait(), Ok(None)) {
            let _ = self.tool.kill();
            let _ = within(REAP, || !matches!(self.tool.try_wait(), Ok(None)));
        }
    }
}

fn placed(command: &mut Command, ends: [RawFd; 2]) {
    // SAFETY: `pre_exec` runs the hook in the forked child before `exec`. The hook calls the
    // async-signal-safe `signal`, `fcntl` and `dup2` and the `prctl` system call.
    unsafe {
        command.pre_exec(move || {
            let resume = libc::c_long::from(libc::SIGCONT);
            if libc::prctl(libc::PR_SET_PDEATHSIG, resume, WORD, WORD, WORD) != 0 {
                return Err(io::Error::last_os_error());
            }
            for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
                if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            let mut copies = [0; 2];
            for (copy, end) in copies.iter_mut().zip(ends) {
                *copy = libc::fcntl(end, libc::F_DUPFD_CLOEXEC, libc::c_long::from(10_u8));
                if *copy < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            for (copy, target) in copies.into_iter().zip([3, 4]) {
                if libc::dup2(copy, target) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
}

fn program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").expect("a search path");
    std::env::split_paths(&path)
        .map(|entry| entry.join(name))
        .find(|program| program.is_file())
        .unwrap_or_else(|| panic!("premise: the search path holds {name}"))
}

fn text(path: &std::path::Path) -> &str {
    path.to_str().expect("a path of UTF-8")
}

struct Lease {
    file: File,
    /// `taken` marks the grant of the lease, from which `holds_for` counts. The kernel's break
    /// timer starts later, at the launch's open.
    taken: Instant,
    breaks: Duration,
}

impl Lease {
    fn taken(path: &std::path::Path) -> Self {
        let time = fs::read_to_string("/proc/sys/fs/lease-break-time").unwrap_or_default();
        let time: u64 = time.trim().parse().unwrap_or_default();
        assert!(
            time >= 20,
            "premise: a lease break waits 20 seconds or more: {time}"
        );
        let file = File::open(path).expect("the leased file opens");
        let fd = file.as_raw_fd();
        let taken = within(PREMISE, || {
            // SAFETY: `F_SETLEASE` and `F_SETOWN` take the live descriptor of `file` and an
            // integer.
            unsafe {
                libc::fcntl(fd, libc::F_SETLEASE, libc::c_long::from(libc::F_WRLCK)) == 0
                    && libc::fcntl(fd, libc::F_SETOWN, WORD) == 0
            }
        });
        assert!(
            taken,
            "premise: a write lease: {}",
            io::Error::last_os_error()
        );
        Self {
            file,
            taken: Instant::now(),
            breaks: Duration::from_secs(time),
        }
    }

    fn breaking(&self) -> bool {
        // SAFETY: `F_GETLEASE` uses the live descriptor of the file and ignores the third argument.
        let held = unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE, WORD) };
        assert_ne!(
            held,
            -1,
            "premise: the lease's state reads: {}",
            io::Error::last_os_error()
        );
        held != libc::F_WRLCK
    }

    fn awaited(&self, leg: &str) {
        assert!(
            within(PREMISE, || self.breaking()),
            "{leg}premise: the launch waits in execve on the lease"
        );
    }

    /// `holds_for` asserts that the remaining time before the forced lease break exceeds `needs`.
    fn holds_for(&self, needs: Duration) {
        let (spent, breaks) = (self.taken.elapsed(), self.breaks);
        assert!(
            pending(spent, needs, breaks),
            "premise: the kernel breaks the lease {breaks:?} behind the launch's open, which \
             follows the grant, and the case spent {spent:?} since the grant and needs {needs:?} \
             more"
        );
    }
}

fn pending(spent: Duration, needs: Duration, breaks: Duration) -> bool {
    spent.checked_add(needs).is_some_and(|ends| ends < breaks)
}

#[test]
fn a_launch_is_pending_while_the_time_spent_and_the_time_needed_end_ahead_of_the_break() {
    let seconds = Duration::from_secs;
    assert!(pending(seconds(10), seconds(15), seconds(45)));
    assert!(pending(Duration::ZERO, seconds(15), seconds(20)));
    assert!(!pending(seconds(30), seconds(15), seconds(45)));
    assert!(!pending(seconds(44), seconds(15), seconds(45)));
    assert!(!pending(seconds(45), Duration::ZERO, seconds(45)));
    assert!(!pending(Duration::MAX, seconds(1), seconds(45)));
}

impl Drop for Lease {
    fn drop(&mut self) {
        // SAFETY: `F_SETLEASE` takes the live descriptor of the file and an integer.
        unsafe {
            libc::fcntl(
                self.file.as_raw_fd(),
                libc::F_SETLEASE,
                libc::c_long::from(libc::F_UNLCK),
            )
        };
    }
}

#[test]
fn a_stop_during_a_launch_held_in_execve_kills_the_child_and_writes_one_status_line() {
    own_proc();
    for leg in ["close", "signal", "group"] {
        let case = Case::new();
        let leased = case.path("leased");
        fs::copy(program("sleep"), &leased).expect("a copy of sleep");
        let lease = Lease::taken(&leased);
        let err = File::create(case.path("err")).expect("the log");
        let mut words = if leg == "group" {
            vec!["--group"]
        } else {
            vec![]
        };
        words.extend(["3", "4", text(&leased), "30"]);
        let mut hold = Hold::started(&case, &words, false, err.into());
        lease.awaited(&format!("{leg}: "));
        let child = only_child(hold.tool.id(), "the tool");
        lease.holds_for(PROMPT);
        if leg == "signal" {
            hold.signal(libc::SIGTERM);
        } else {
            hold.stop();
        }
        let line = hold.line_within(PROMPT);
        let gone = finished(child);
        lease.holds_for(Duration::ZERO);
        drop(lease);
        let log = case.logged();
        let answer = if leg == "group" { 143 } else { 125 };
        assert_eq!(line, Some(format!("{answer}\n")), "{leg}: {log}");
        assert!(
            gone,
            "{leg}: the child {child} runs at the status line: {log}"
        );
        hold.stop();
        let code = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(code, Some(answer), "{leg}: {log}");
        let rest = hold.read_within(PROMPT, |_| false);
        assert_eq!(
            rest.as_deref(),
            Some(&b""[..]),
            "{leg}: the status end closes behind its one line: {log}"
        );
    }
}

#[test]
fn a_child_that_job_control_stopped_takes_its_stop_signal() {
    own_proc();
    for group in [false, true] {
        let case = Case::new();
        let pid = case.path("pid");
        let mut words = if group { vec!["--group"] } else { vec![] };
        let lines = "echo $$ > \"$1\"; kill -STOP $$; exec sleep 30";
        words.extend(["3", "4", "sh", "-c", lines, "sh", text(&pid)]);
        let mut hold = Hold::started(&case, &words, false, Stdio::null());
        let child = hold.handed(&case, "pid");
        assert!(
            within(PREMISE, || state(child) == Some(b'T')),
            "group {group}: premise: the child stops itself"
        );
        hold.stop();
        let line = hold.line_within(PROMPT);
        assert_eq!(line.as_deref(), Some("143\n"), "group {group}");
        let code = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(code, Some(143), "group {group}");
    }
}

#[test]
fn a_child_that_outlasts_its_stop_signal_gets_sigkill_at_the_tool_s_bound() {
    let case = Case::new();
    let (pid, member) = (case.path("pid"), case.path("member"));
    let lines = "trap '' HUP INT TERM; sleep 120 & echo $! > \"$2\"; echo $$ > \"$1\"; wait; wait";
    let words = [
        "--group",
        "3",
        "4",
        "sh",
        "-c",
        lines,
        "sh",
        text(&pid),
        text(&member),
    ];
    let mut hold = Hold::started(&case, &words, false, Stdio::null());
    hold.handed(&case, "pid");
    let member = case.written("member");
    let began = Instant::now();
    hold.stop();
    let line = hold.line_within(ESCALATE + REAP + PROMPT);
    let took = began.elapsed();
    assert_eq!(line.as_deref(), Some("143\n"), "{took:?}");
    assert!(
        took >= ESCALATE - LOOK,
        "the SIGKILL came {took:?} after the stop"
    );
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
    let ended = within(PROMPT, || finished(member));
    assert!(ended, "the group's member {member} outlives the SIGKILL");
}

#[test]
fn a_status_write_that_fails_closes_the_status_end_and_ends_the_tool_with_125() {
    let case = Case::new();
    let go = case.path("go");
    let pid = case.path("pid");
    let lines = "echo $$ > \"$2\"; until [ -e \"$1\" ]; do sleep 0.05; done";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&go), text(&pid)];
    let mut hold = Hold::started(&case, &words, true, Stdio::null());
    case.written("pid");
    let writer = hold.writer.take().expect("the status end's writer");
    fill(&writer);
    drop(writer);
    File::create(&go).expect("the command's release");
    assert!(
        hold.hung_up_within(PROMPT),
        "the tool holds the status end of a full pipe"
    );
    let read = hold.read_within(PROMPT, |_| false);
    let unread = read
        .as_ref()
        .map(|bytes| bytes.iter().any(|&byte| byte != b'x' && byte != b'\n'));
    assert_eq!(
        unread,
        Some(false),
        "the status end stays open or holds a status"
    );
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125));
}

#[test]
fn a_standard_error_that_takes_no_byte_holds_neither_the_status_nor_the_stop() {
    let case = Case::new();
    let (err_read, err_write) = pipe();
    fill(&err_write);
    let absent = case.path("absent");
    let words = ["3", "4", text(&absent)];
    let mut hold = Hold::started(&case, &words, false, Stdio::from(err_write));
    let line = hold.line_within(PROMPT);
    drop(err_read);
    assert_eq!(line.as_deref(), Some("127\n"));
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(127));
}

#[test]
fn the_stop_signal_is_the_first_of_term_hup_and_int_that_the_tool_did_not_inherit_as_ignored() {
    for (ignored, code) in [
        (&[][..], 143),
        (&[libc::SIGTERM][..], 129),
        (&[libc::SIGTERM, libc::SIGHUP][..], 130),
    ] {
        let case = Case::new();
        let pid = case.path("pid");
        let words = [
            "3",
            "4",
            "sh",
            "-c",
            "echo $$ > \"$1\"; exec sleep 30",
            "sh",
            text(&pid),
        ];
        let ignored = ignored.to_vec();
        let mut hold = Hold::started_with(&case, &words, false, Stdio::null(), |command| {
            // SAFETY: the hook runs in the forked child before `exec` and calls only the
            // async-signal-safe `signal`.
            unsafe {
                command.pre_exec(move || {
                    for &signal in &ignored {
                        if libc::signal(signal, libc::SIG_IGN) == libc::SIG_ERR {
                            return Err(io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
        });
        hold.handed(&case, "pid");
        hold.stop();
        let line = hold.line_within(PROMPT);
        assert_eq!(line, Some(format!("{code}\n")), "{code}");
        let status = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(status, Some(code));
    }
}

#[test]
fn a_byte_on_the_stop_end_after_the_status_leaves_the_tool_waiting_for_the_close() {
    let case = Case::new();
    let mut hold = Hold::started(&case, &["3", "4", "true"], false, Stdio::null());
    assert_eq!(hold.line_within(PROMPT).as_deref(), Some("0\n"));
    let mut stop = hold.stop.take().expect("the stop end");
    stop.write_all(b"x").expect("a byte on the stop end");
    let early = hold.exit_within(Duration::from_millis(300));
    assert_eq!(early, None, "the tool exits at a byte on the stop end");
    drop(stop);
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(0));
}

fn refused(ends: [RawFd; 2]) -> (Option<ExitStatus>, String) {
    let case = Case::new();
    let err = File::create(case.path("err")).expect("the log");
    let mut command = Command::new(BINARY);
    command
        .args([".", "reach-measure", "hold", "3", "4", "true"])
        .env("RUNNER_TRACKING_ID", &case.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(err);
    placed(&mut command, ends);
    let mut tool = command.spawn().expect("the tool starts");
    let mut status = None;
    within(PROMPT, || {
        status = tool.try_wait().expect("the tool is polled");
        status.is_some()
    });
    if status.is_none() {
        let _ = tool.kill();
        let _ = within(REAP, || !matches!(tool.try_wait(), Ok(None)));
    }
    (status, case.logged())
}

#[test]
fn a_stop_end_opened_by_path_or_the_two_ends_of_one_pipe_end_the_tool_with_2() {
    let case = Case::new();
    let by_path = Gate::made(&case.path("fifo")).0;
    let (_, write) = pipe();
    let (read, same) = pipe();
    for (leg, ends) in [
        ("O_PATH", [by_path.as_raw_fd(), write.as_raw_fd()]),
        ("one pipe", [read.as_raw_fd(), same.as_raw_fd()]),
    ] {
        let (status, err) = refused(ends);
        assert_eq!(
            status.and_then(|status| status.code()),
            Some(2),
            "{leg}: {err}"
        );
        assert!(err.starts_with("reach-measure: descriptor"), "{leg}: {err}");
    }
}

/// A process that owns the two pipe ends its command line names for a hold calls the tool's
/// entry, a safe function, with that command line's words. The entry closes no descriptor of
/// its caller: it ends with 2 and its line, the caller's status end is still open, and the pipe
/// holds no byte of the tool's. The case runs that process as a run of the test executable of
/// its own, whose command line is a hold's and names the case as the hold's command.
#[test]
fn the_tool_s_entry_in_a_process_with_a_hold_s_command_line_leaves_its_caller_s_status_end_open() {
    const NAME: &str = "the_tool_s_entry_in_a_process_with_a_hold_s_command_line_leaves_its_caller_s_status_end_open";
    const REFUSAL: &str =
        "reach-measure: hold starts from the main function of the tool's own process alone\n";
    let line: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if matches!(line.get(2..4), Some([tool, word]) if tool == "reach-measure" && word == "hold") {
        // SAFETY: The parent placed the two ends at descriptors 3 and 4 of this process, and
        // these two values alone own them.
        let (_stop, status) = unsafe { (OwnedFd::from_raw_fd(3), OwnedFd::from_raw_fd(4)) };
        let entry = kestrike_tools::tools::entry("reach-measure").expect("the tool has an entry");
        let code = entry(std::path::Path::new("."), &line[3..]);
        // SAFETY: `F_GETFD` takes the descriptor number by value and reads its flags.
        let open = unsafe { libc::fcntl(4, libc::F_GETFD, WORD) } != -1;
        if !open {
            std::mem::forget(status);
        }
        assert!(
            open,
            "the entry closed its caller's status end and ended with {code}"
        );
        assert_eq!(code, 2);
        return;
    }
    let case = Case::new();
    let (stop_read, stop_write) = pipe();
    let (status_read, status_write) = pipe();
    let id = crate::case_id(module_path!(), NAME);
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([".", "reach-measure", "hold", "3", "4", &id, "--exact"])
        .env("RUNNER_TRACKING_ID", &case.0)
        .stdin(Stdio::null())
        .stdout(File::create(case.path("out")).expect("the output log"))
        .stderr(File::create(case.path("err")).expect("the log"));
    placed(
        &mut command,
        [stop_read.as_raw_fd(), status_write.as_raw_fd()],
    );
    let mut caller = command.spawn().expect("the test executable starts");
    drop((stop_read, stop_write, status_write));
    let mut status = None;
    within(PREMISE, || {
        status = caller.try_wait().expect("the caller is polled");
        status.is_some()
    });
    if status.is_none() {
        let _ = caller.kill();
        let _ = within(REAP, || !matches!(caller.try_wait(), Ok(None)));
    }
    let out = fs::read_to_string(case.path("out")).expect("the output log is read");
    let report = format!("{status:?}\n{out}\n{}", case.logged());
    assert!(status.is_some_and(|status| status.success()), "{report}");
    assert!(out.contains(&format!("test {id} ... ok\n")), "{report}");
    assert!(out.contains("test result: ok. 1 passed;"), "{report}");
    assert_eq!(case.logged(), REFUSAL, "{report}");
    let mut written = Vec::new();
    File::from(status_read)
        .read_to_end(&mut written)
        .expect("the status pipe is read");
    assert_eq!(written, b"", "the tool wrote to its caller's status end");
}

fn masked(pid: u32, field: &str, signal: libc::c_int) -> bool {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
    mask.is_some_and(|mask| mask & (1 << (signal - 1)) != 0)
}

fn catches(pid: u32, signal: libc::c_int) -> bool {
    masked(pid, "SigCgt:", signal)
}

#[test]
fn a_stop_before_the_grant_ends_the_tool_with_the_command_unstarted() {
    for (leg, answer) in [
        ("close", 143),
        ("copy", 143),
        ("byte", 130),
        ("signal", 143),
    ] {
        let case = Case::new();
        let pid = case.path("pid");
        let words = [
            "3",
            "4",
            "sh",
            "-c",
            "echo $$ > \"$1\"; exec sleep 30",
            "sh",
            text(&pid),
        ];
        let mut hold = Hold::ungranted(&case, &words, false, Stdio::null(), |_| {});
        let tool = hold.tool.id();
        assert!(
            within(PREMISE, || catches(tool, libc::SIGTERM)),
            "{leg}: premise: the tool handles SIGTERM"
        );
        thread::sleep(Duration::from_millis(500));
        assert!(!pid.exists(), "{leg}: the command started with no grant");
        let held = match leg {
            "signal" => {
                hold.signal(libc::SIGTERM);
                None
            }
            "byte" => {
                hold.name(b"I");
                None
            }
            _ => {
                let copy = (leg == "copy").then(|| {
                    let stop = hold.stop.as_ref().expect("the stop end");
                    stop.try_clone().expect("a copy of the stop end")
                });
                hold.stop();
                copy.map(|copy| {
                    thread::spawn(move || {
                        thread::sleep(HELD);
                        drop(copy);
                    })
                })
            }
        };
        assert!(
            hold.hung_up_within(PROMPT + HELD),
            "{leg}: the status end did not hang up ahead of the grant"
        );
        let line = hold.line_within(PROMPT);
        assert_eq!(line, Some(format!("{answer}\n")), "{leg}");
        hold.stop();
        let code = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(code, Some(answer), "{leg}");
        assert!(!pid.exists(), "{leg}: the command started after the stop");
        if let Some(holder) = held {
            holder.join().expect("the copy of the stop end is closed");
        }
    }
}

/// The member writes its process ID file once its shell ignores HUP, INT and TERM, so the stop
/// ends the leader and the member runs until the tool's SIGKILL. `$$` in the subshell names the
/// leader, so the member execs a shell that writes its own ID.
#[test]
fn a_group_member_that_outlives_its_leader_ends_before_the_status_line() {
    own_proc();
    let case = Case::new();
    let (pid, member) = (case.path("pid"), case.path("member"));
    let lines = "(trap '' HUP INT TERM; exec sh -c 'echo $$ > \"$1\" && exec sleep 120' sh \"$2\") & echo $$ > \"$1\"; wait";
    let words = [
        "--group",
        "3",
        "4",
        "sh",
        "-c",
        lines,
        "sh",
        text(&pid),
        text(&member),
    ];
    let mut hold = Hold::started(&case, &words, false, Stdio::null());
    let leader = hold.handed(&case, "pid");
    let member = case.written("member");
    let stops = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM];
    assert!(
        stops
            .iter()
            .all(|&signal| masked(member, "SigIgn:", signal)),
        "premise: the member {member} ignores HUP, INT and TERM"
    );
    let began = Instant::now();
    hold.stop();
    let ended = within(PROMPT, || finished(leader));
    let runs = state(member).is_some_and(|state| state != b'Z');
    assert!(
        ended && runs,
        "the leader {leader} ends at the stop while the member {member} runs: ended {ended}, runs {runs}"
    );
    let line = hold.line_within((ESCALATE + REAP + PROMPT).saturating_sub(began.elapsed()));
    let took = began.elapsed();
    let gone = finished(member);
    assert_eq!(line.as_deref(), Some("143\n"), "{took:?}");
    assert!(
        gone,
        "the member {member} runs at the status line, {took:?} after the stop"
    );
    assert!(
        took >= ESCALATE - LOOK,
        "the member's SIGKILL came {took:?} after the stop"
    );
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
}

#[test]
fn a_tool_that_wakes_past_both_bounds_still_waits_the_reap_behind_its_sigkill() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "trap '' TERM; echo $$ > \"$1\"; exec sleep 300";
    let words = ["--group", "3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let mut hold = Hold::started(&case, &words, false, Stdio::null());
    let child = hold.handed(&case, "pid");
    hold.stop();
    let short = Duration::from_secs(5);
    thread::sleep(ESCALATE - short);
    hold.signal(libc::SIGSTOP);
    thread::sleep(REAP + short + Duration::from_secs(1));
    hold.signal(libc::SIGCONT);
    let line = hold.line_within(short + REAP + PROMPT);
    assert_eq!(line.as_deref(), Some("143\n"), "the child {child}");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
}

#[test]
fn a_tool_that_a_job_control_stop_holds_past_its_bound_sends_sigkill_at_its_resume() {
    own_proc();
    let case = Case::new();
    let (pid, taken) = (case.path("pid"), case.path("taken"));
    let lines = "trap ': > \"$2\"' TERM; echo $$ > \"$1\"; while :; do sleep 0.1; done";
    let words = [
        "--group",
        "3",
        "4",
        "sh",
        "-c",
        lines,
        "sh",
        text(&pid),
        text(&taken),
    ];
    let mut hold = Hold::started(&case, &words, false, Stdio::null());
    let child = hold.handed(&case, "pid");
    let tool = hold.tool.id();
    hold.stop();
    assert!(
        within(PROMPT, || taken.exists()),
        "premise: the child {child} takes the stop signal"
    );
    let polls = watchable(tool).unwrap_or_else(|reason| panic!("premise: {reason}"));
    assert!(
        within(PREMISE, || polling(tool, polls).is_ok_and(|one| one)),
        "premise: the tool waits on the child {child} alone behind the stop signal"
    );
    let armed = Instant::now();
    hold.signal(libc::SIGSTOP);
    assert!(
        within(PREMISE, || state(tool) == Some(b'T')),
        "premise: the tool stops"
    );
    thread::sleep((ESCALATE + Duration::from_secs(1)).saturating_sub(armed.elapsed()));
    let resumed = Instant::now();
    hold.signal(libc::SIGCONT);
    let line = hold.line_within(ESCALATE + REAP + PROMPT);
    let took = resumed.elapsed();
    assert_eq!(line.as_deref(), Some("143\n"), "the child {child}");
    assert!(
        took < REAP - Duration::from_secs(1),
        "the answer came {took:?} after the tool's resume"
    );
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
}

#[test]
fn a_stopped_tool_ends_its_command_once_the_thread_that_started_it_is_gone() {
    own_proc();
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 300";
    let words = ["--group", "3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let (mut hold, child) = thread::scope(|scope| {
        let started = scope.spawn(|| {
            let mut hold = Hold::started(&case, &words, false, Stdio::null());
            let child = hold.handed(&case, "pid");
            let tool = hold.tool.id();
            hold.signal(libc::SIGSTOP);
            assert!(
                within(PREMISE, || state(tool) == Some(b'T')),
                "premise: the tool stops"
            );
            hold.stop();
            (hold, child)
        });
        started.join().expect("the starting thread ends")
    });
    let line = hold.line_within(PROMPT);
    assert_eq!(line.as_deref(), Some("143\n"), "the child {child}");
    assert!(finished(child), "the child {child} runs");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
}

#[test]
fn a_direct_child_that_the_tool_s_sigkill_ends_reads_125() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "trap '' TERM; echo $$ > \"$1\"; exec sleep 300";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let mut hold = Hold::started(&case, &words, false, Stdio::null());
    let child = hold.handed(&case, "pid");
    let began = Instant::now();
    hold.name(b"I");
    let line = hold.line_within(ESCALATE + REAP + PROMPT);
    let took = began.elapsed();
    assert_eq!(
        line.as_deref(),
        Some("125\n"),
        "the child {child}, {took:?}"
    );
    assert!(
        took >= ESCALATE - LOOK,
        "the SIGKILL came {took:?} after the stop"
    );
    let gone = finished(child);
    assert!(gone, "the child {child} outlives the SIGKILL");
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125));
}

/// `pauses` returns whether the first thread of `pid` stands in a sleep, the call of the pause
/// between two scans of a group. The tool's waits for a stop are `ppoll` calls.
fn pauses(pid: u32) -> bool {
    let record = fs::read_to_string(format!("/proc/{pid}/syscall")).unwrap_or_default();
    let call = record.split_whitespace().next();
    let call = call.and_then(|number| number.parse::<libc::c_long>().ok());
    matches!(call, Some(libc::SYS_clock_nanosleep | libc::SYS_nanosleep))
}

/// The member ignores HUP, INT and TERM and ends by itself 4 seconds behind its start, and the
/// leader exits with 0 once the member runs. The drain of the group so lasts until the member's
/// end, with the three signals blocked in the tool and no `ppoll` that admits them.
#[test]
fn a_signal_to_the_tool_during_a_group_s_drain_gets_the_stop_s_code() {
    own_proc();
    let lines = "(trap '' HUP INT TERM; exec sh -c 'echo $$ > \"$1\" && exec sleep 4' sh \"$2\") & \
                 echo $$ > \"$1\"; until [ -s \"$2\" ]; do sleep 0.05; done; exit 0";
    let rows = [
        (None, libc::SIGTERM, 143),
        (Some(libc::SIGHUP), libc::SIGHUP, 0),
    ];
    for (ignored, signal, code) in rows {
        let case = Case::new();
        let (pid, member) = (case.path("pid"), case.path("member"));
        let words = [
            "--group",
            "3",
            "4",
            "sh",
            "-c",
            lines,
            "sh",
            text(&pid),
            text(&member),
        ];
        let err = File::create(case.path("err")).expect("the log");
        let mut hold = Hold::started_with(&case, &words, false, err.into(), |command| {
            // SAFETY: Between `fork` and `exec`, the hook uses async-signal-safe `libc::signal`
            // and captures `errno` with `io::Error::last_os_error()` on `SIG_ERR`.
            unsafe {
                command.pre_exec(move || match ignored {
                    Some(signal) if libc::signal(signal, libc::SIG_IGN) == libc::SIG_ERR => {
                        Err(io::Error::last_os_error())
                    }
                    _ => Ok(()),
                });
            }
        });
        let (leader, member) = (case.written("pid"), case.written("member"));
        let tool = hold.tool.id();
        let runs = || state(member).is_some_and(|state| state != b'Z');
        let mut draining = false;
        within(PREMISE, || {
            draining = state(leader) == Some(b'Z') && pauses(tool);
            draining || finished(member)
        });
        let running = runs();
        assert!(
            draining,
            "premise: the leader {leader} ended and the tool pauses between two scans: {}",
            case.logged()
        );
        assert!(
            running,
            "premise: the member {member} runs at the signal: {}",
            case.logged()
        );
        hold.signal(signal);
        let line = hold.line_within(PROMPT + Duration::from_secs(4));
        let gone = finished(member);
        assert_eq!(
            line,
            Some(format!("{code}\n")),
            "the signal {signal} with {ignored:?} ignored: {}",
            case.logged()
        );
        assert!(
            gone,
            "the member {member} outlives the tool's answer: {}",
            case.logged()
        );
        hold.stop();
        let exit = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(exit, Some(code), "{}", case.logged());
    }
}

fn children(pid: u32) -> Vec<u32> {
    let tasks = fs::read_dir(format!("/proc/{pid}/task"))
        .into_iter()
        .flatten();
    let lists =
        tasks.filter_map(|task| fs::read_to_string(task.ok()?.path().join("children")).ok());
    lists
        .flat_map(|list| {
            let ids = list.split_whitespace().filter_map(|id| id.parse().ok());
            ids.collect::<Vec<u32>>()
        })
        .collect()
}

fn only_child(pid: u32, what: &str) -> u32 {
    let mut found = Vec::new();
    let listed = within(PREMISE, || {
        found = children(pid);
        found.len() == 1
    });
    assert!(listed, "premise: {what} ({pid}) has one child: {found:?}");
    found[0]
}

struct Spawned(Child);

impl Spawned {
    fn signal(&mut self, signal: libc::c_int) {
        let running = self.0.try_wait().expect("the process is polled").is_none();
        assert!(
            running,
            "premise: {} ran until its signal {signal}",
            self.0.id()
        );
        let pid = libc::pid_t::try_from(self.0.id()).expect("a process id fits pid_t");
        // SAFETY: `kill` takes the PID and signal number by value, and the poll above found the
        // process unreaped.
        assert_eq!(unsafe { libc::kill(pid, signal) }, 0);
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
        }
        let _ = within(REAP, || !matches!(self.0.try_wait(), Ok(None)));
    }
}

#[test]
fn a_member_that_outlives_the_group_sigkill_of_a_cut_launch_ends_before_the_status_line() {
    own_proc();
    let unshared = ["--user", "--map-root-user", "--pid", "--fork"];
    let probe = Command::new("unshare")
        .args(unshared)
        .arg("true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    if !probe.as_ref().is_ok_and(|probe| probe.status.success()) {
        let refusal = match &probe {
            Ok(probe) => String::from_utf8_lossy(&probe.stderr).trim().to_owned(),
            Err(error) => error.to_string(),
        };
        eprintln!(
            "not run: `unshare {}` makes no namespace on this host: {refusal}",
            unshared.join(" ")
        );
        return;
    }
    let case = Case::new();
    let leased = case.path("leased");
    fs::copy(program("sleep"), &leased).expect("a copy of sleep");
    let lease = Lease::taken(&leased);
    let err = File::create(case.path("err")).expect("the log");
    let words = ["--group", "3", "4", text(&leased), "30"];
    let mut hold = Hold::started(&case, &words, false, err.into());
    lease.awaited("");
    let leader = only_child(hold.tool.id(), "the tool");
    let group = libc::pid_t::try_from(leader).expect("a process id fits pid_t");
    let mut joiner = Command::new("unshare");
    joiner
        .args(unshared)
        .args(["sleep", "120"])
        .env("RUNNER_TRACKING_ID", &case.0)
        .stdin(Stdio::null());
    // SAFETY: Between `fork` and `exec`, the hook calls the async-signal-safe `setpgid` and
    // reads `errno` through `io::Error::last_os_error()` on failure.
    unsafe {
        joiner.pre_exec(move || {
            if libc::setpgid(0, group) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
    let joiner = Spawned(
        joiner
            .spawn()
            .expect("premise: unshare joins the leader's group"),
    );
    let init = only_child(joiner.0.id(), "unshare");
    let mut holder = Command::new("nsenter");
    holder
        .args(["--target", &init.to_string(), "--user", "--pid"])
        .args(["--preserve-credentials", "--", "sleep", "120"])
        .env("RUNNER_TRACKING_ID", &case.0)
        .stdin(Stdio::null());
    let mut holder = Spawned(holder.spawn().expect("premise: nsenter starts"));
    only_child(holder.0.id(), "nsenter");
    holder.signal(libc::SIGSTOP);
    let stopped = within(PREMISE, || state(holder.0.id()) == Some(b'T'));
    assert!(stopped, "premise: nsenter stops");
    let (kept, answer) = (Duration::from_secs(1), REAP + PROMPT);
    lease.holds_for(kept + answer);
    hold.stop();
    thread::sleep(kept);
    let held = state(init).is_some_and(|state| state != b'Z');
    let early = hold.answered_now();
    holder.signal(libc::SIGCONT);
    let line = hold.line_within(answer);
    drop(lease);
    let gone = finished(init);
    let log = case.logged();
    assert!(
        held,
        "premise: the namespace's init {init} outlives the group's SIGKILL"
    );
    assert!(
        !early,
        "the status line came while the member {init} ran: {log}"
    );
    assert_eq!(line.as_deref(), Some("143\n"), "{log}");
    assert!(gone, "the member {init} runs at the status line");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143), "{log}");
    drop(joiner);
}

fn statement(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf,
        k,
    }
}

/// The child installs `filter` as its seccomp filter before `exec`.
fn filtered(command: &mut Command, mut filter: Vec<libc::sock_filter>) {
    let len = u16::try_from(filter.len()).expect("a filter length");
    // SAFETY: Between `fork` and `exec`, the hook calls the async-signal-safe `prctl` and
    // `syscall`; `filter` was allocated before the fork and lives in the hook.
    unsafe {
        command.pre_exec(move || {
            let program = libc::sock_fprog {
                len,
                filter: filter.as_mut_ptr(),
            };
            let (on, none): (libc::c_long, libc::c_long) = (1, 0);
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, on, none, none, none) != 0 {
                return Err(io::Error::last_os_error());
            }
            let mode = libc::c_long::from(libc::SECCOMP_SET_MODE_FILTER);
            let read = &raw const program;
            if libc::syscall(libc::SYS_seccomp, mode, none, read, none, none, none) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The child's seccomp filter returns `EPERM` for `pidfd_send_signal` and allows all other system
/// calls.
fn descriptor_signals_fail(command: &mut Command) {
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let send = u32::try_from(libc::SYS_pidfd_send_signal).expect("a call number");
    let failed = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).expect("an error number");
    let filter = vec![
        statement(load, 0, 0, 0),
        statement(equal, 0, 1, send),
        statement(libc::BPF_RET, 0, 0, failed),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    filtered(command, filter);
}

/// `timed_polls_fail` adds to `command` a hook that installs a seccomp filter under which each
/// `ppoll` of one descriptor with a timeout fails with `ENOMEM`; every other call runs.
fn timed_polls_fail(command: &mut Command) {
    let args = std::mem::offset_of!(libc::seccomp_data, args);
    let word = |at: usize, half: usize| u32::try_from(args + at * 8 + half * 4).expect("an offset");
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let ppoll = u32::try_from(libc::SYS_ppoll).expect("a call number");
    let failed = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ENOMEM).expect("an error number");
    let filter = vec![
        statement(load, 0, 0, 0),
        statement(equal, 0, 7, ppoll),
        statement(load, 0, 0, word(1, 0)),
        statement(equal, 0, 5, 1),
        statement(load, 0, 0, word(2, 0)),
        statement(equal, 0, 2, 0),
        statement(load, 0, 0, word(2, 1)),
        statement(equal, 1, 0, 0),
        statement(libc::BPF_RET, 0, 0, failed),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    filtered(command, filter);
}

#[test]
fn a_wait_that_fails_behind_the_stop_keeps_the_deadline_of_the_sigkill() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "trap '' TERM; echo $$ > \"$1\"; exec sleep 300";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::started_with(&case, &words, false, err.into(), timed_polls_fail);
    let child = hold.handed(&case, "pid");
    let began = Instant::now();
    hold.signal(libc::SIGTERM);
    let late = Duration::from_secs(20);
    thread::sleep(late);
    hold.stop();
    let line = hold.line_within((ESCALATE + PROMPT).saturating_sub(began.elapsed()));
    let took = began.elapsed();
    let log = case.logged();
    assert!(
        log.contains("reach-measure: the wait for sh"),
        "premise: the wait fails behind the close of the stop end: {log}"
    );
    assert_eq!(
        line.as_deref(),
        Some("125\n"),
        "the child {child}, {took:?}: {log}"
    );
    assert!(
        took >= ESCALATE - LOOK,
        "the SIGKILL came {took:?} after the stop"
    );
    let gone = finished(child);
    assert!(gone, "the child {child} outlives the SIGKILL");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125));
}

#[test]
fn a_stop_during_a_launch_signals_the_child_through_its_descriptor_alone_until_the_start_returns() {
    own_proc();
    let case = Case::new();
    let leased = case.path("leased");
    fs::copy(program("sleep"), &leased).expect("a copy of sleep");
    let lease = Lease::taken(&leased);
    let err = File::create(case.path("err")).expect("the log");
    let words = ["--group", "3", "4", text(&leased), "30"];
    let mut hold = Hold::started_with(&case, &words, false, err.into(), descriptor_signals_fail);
    lease.awaited("");
    let leader = only_child(hold.tool.id(), "the tool");
    let answer = REAP + PROMPT;
    lease.holds_for(answer);
    let began = Instant::now();
    hold.stop();
    let line = hold.line_within(answer);
    let took = began.elapsed();
    let runs = state(leader).is_some_and(|state| state != b'Z');
    let held = lease.breaking();
    lease.holds_for(Duration::ZERO);
    drop(lease);
    let log = case.logged();
    assert_eq!(line.as_deref(), Some("125\n"), "{took:?}: {log}");
    assert!(
        runs && held,
        "the child {leader} left its execve ahead of the start's return: {log}"
    );
    assert!(
        took >= REAP - LOOK,
        "the status line came {took:?} after the stop"
    );
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

#[test]
fn a_line_feed_comes_on_an_empty_status_end_and_one_alone_stands_unread() {
    own_proc();
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 30";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let mut hold = Hold::started(&case, &words, false, Stdio::null());
    let began = Instant::now();
    let read = hold.read_within(PROMPT, |bytes| bytes.len() >= 6);
    let took = began.elapsed();
    assert_eq!(
        read.as_deref(),
        Some(&b"\n\n\n\n\n\n"[..]),
        "five line feeds behind the first, in {took:?}"
    );
    assert!(
        took >= Duration::from_millis(300),
        "five line feeds came in {took:?}"
    );
    thread::sleep(Duration::from_secs(1));
    // One read takes what stands. A second read could take a line feed that the tool writes behind the first.
    let read = hold.read_within(PROMPT, |bytes| bytes.len() >= 7);
    assert_eq!(
        read.as_deref(),
        Some(&b"\n\n\n\n\n\n\n"[..]),
        "one line feed stood unread behind the six, and no answer"
    );
    hold.handed(&case, "pid");
    hold.stop();
    assert_eq!(hold.line_within(PROMPT).as_deref(), Some("143\n"));
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
}

#[test]
fn the_status_end_takes_no_blocking_write_once_its_first_line_feed_stands() {
    own_proc();
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 30";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let mut hold = Hold::started(&case, &words, true, Stdio::null());
    let read = hold.read_within(PROMPT, |bytes| !bytes.is_empty());
    assert_eq!(
        read.as_deref().and_then(<[u8]>::first),
        Some(&b'\n'),
        "the first line feed"
    );
    let writer = hold.writer.as_ref().expect("the status end's writer");
    // SAFETY: `F_GETFL` reads the status flags of the live descriptor in `writer`.
    let flags = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETFL, WORD) };
    assert!(
        flags != -1 && flags & libc::O_NONBLOCK != 0,
        "a write of the tool to its status end can block: its flags are {flags:#o}"
    );
    // A stop inside the launch kills the child, and the tool then answers 125.
    hold.handed(&case, "pid");
    hold.stop();
    assert_eq!(hold.line_within(PROMPT).as_deref(), Some("143\n"));
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143));
}

#[test]
fn a_byte_on_the_stop_end_names_the_signal_of_the_answer() {
    own_proc();
    let legs: [(&[u8], i32); 5] = [
        (b"H", 129),
        (b"I", 130),
        (b"T", 143),
        (b"TI", 143),
        (b"xI", 130),
    ];
    for (bytes, code) in legs {
        let case = Case::new();
        let pid = case.path("pid");
        let lines = "echo $$ > \"$1\"; exec sleep 30";
        let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
        let mut hold = Hold::started(&case, &words, false, Stdio::null());
        let child = hold.handed(&case, "pid");
        hold.name(bytes);
        let line = hold.line_within(PROMPT);
        assert_eq!(line, Some(format!("{code}\n")), "{bytes:?}");
        let gone = finished(child);
        assert!(gone, "{bytes:?}: the child {child} runs at the answer");
        assert!(
            hold.hung_up_within(PROMPT),
            "{bytes:?}: the status end stays open behind the answer to a stop"
        );
        hold.stop();
        let status = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(status, Some(code), "{bytes:?}");
    }
}

#[test]
fn a_signal_named_behind_a_command_s_own_status_gets_a_second_answer() {
    for (lines, first, second) in [
        ("exit 0", 0, 130),
        ("exit 3", 3, 130),
        ("exit 125", 125, 125),
    ] {
        let case = Case::new();
        let words = ["3", "4", "sh", "-c", lines];
        let mut hold = Hold::started(&case, &words, false, Stdio::null());
        let line = hold.line_within(PROMPT);
        assert_eq!(line, Some(format!("{first}\n")), "{lines}");
        assert!(
            !hold.hung_up_within(Duration::from_millis(300)),
            "{lines}: the status end closed behind the command's own status"
        );
        hold.name(b"I");
        let line = hold.line_within(PROMPT);
        assert_eq!(line, Some(format!("{second}\n")), "{lines}");
        assert!(
            hold.hung_up_within(PROMPT),
            "{lines}: the status end stays open behind the second answer"
        );
        hold.stop();
        let status = hold.exit_within(PROMPT).and_then(|status| status.code());
        assert_eq!(status, Some(second), "{lines}");
    }
}

/// `calls_fail` adds to `command` a hook that installs a seccomp filter under which each call
/// that `failing` names fails with the error number beside it; every other call runs.
fn calls_fail(command: &mut Command, failing: &[(libc::c_long, libc::c_int)]) {
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let mut filter = vec![statement(load, 0, 0, 0)];
    for &(call, errno) in failing {
        let number = u32::try_from(call).expect("a call number");
        let failed = libc::SECCOMP_RET_ERRNO | u32::try_from(errno).expect("an error number");
        filter.push(statement(equal, 0, 1, number));
        filter.push(statement(libc::BPF_RET, 0, 0, failed));
    }
    filter.push(statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW));
    filtered(command, filter);
}

/// `polls_with_a_timeout_fail` adds to `command` a hook that installs a seccomp filter under
/// which each `ppoll` with a timeout fails with `ENOMEM`; every other call runs.
fn polls_with_a_timeout_fail(command: &mut Command) {
    let args = std::mem::offset_of!(libc::seccomp_data, args);
    let word = |at: usize, half: usize| u32::try_from(args + at * 8 + half * 4).expect("an offset");
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let ppoll = u32::try_from(libc::SYS_ppoll).expect("a call number");
    let failed = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ENOMEM).expect("an error number");
    let filter = vec![
        statement(load, 0, 0, 0),
        statement(equal, 0, 5, ppoll),
        statement(load, 0, 0, word(2, 0)),
        statement(equal, 0, 2, 0),
        statement(load, 0, 0, word(2, 1)),
        statement(equal, 1, 0, 0),
        statement(libc::BPF_RET, 0, 0, failed),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    filtered(command, filter);
}

/// `status_writes_fail` adds to `command` a hook that installs a seccomp filter under which each
/// `write` to descriptor 4, the tool's status end, fails with `EIO`; every other call runs.
fn status_writes_fail(command: &mut Command) {
    let args = std::mem::offset_of!(libc::seccomp_data, args);
    let low = u32::try_from(args).expect("an offset");
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let write = u32::try_from(libc::SYS_write).expect("a call number");
    let failed = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EIO).expect("an error number");
    let filter = vec![
        statement(load, 0, 0, 0),
        statement(equal, 0, 3, write),
        statement(load, 0, 0, low),
        statement(equal, 0, 1, 4),
        statement(libc::BPF_RET, 0, 0, failed),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    filtered(command, filter);
}

#[test]
fn a_direct_child_that_the_start_returns_running_into_a_cut_reads_125() {
    own_proc();
    let case = Case::new();
    let leased = case.path("leased");
    fs::copy(program("sleep"), &leased).expect("a copy of sleep");
    let lease = Lease::taken(&leased);
    let err = File::create(case.path("err")).expect("the log");
    let words = ["3", "4", text(&leased), "30"];
    let mut hold = Hold::started_with(&case, &words, false, err.into(), descriptor_signals_fail);
    lease.awaited("");
    let tool = hold.tool.id();
    let child = only_child(tool, "the tool");
    let polls = watchable(tool).unwrap_or_else(|reason| panic!("premise: {reason}"));
    lease.holds_for(PREMISE);
    hold.stop();
    let taken = within(PREMISE, || polling(tool, polls).is_ok_and(|one| one));
    let early = hold.answered_now();
    drop(lease);
    let line = hold.line_within(REAP + PROMPT);
    let log = case.logged();
    assert!(
        taken,
        "premise: the tool waits on the start alone, behind the stop it took: {log}"
    );
    assert!(!early, "premise: the start held its child in execve: {log}");
    assert_eq!(line.as_deref(), Some("125\n"), "the child {child}: {log}");
    let gone = finished(child);
    assert!(gone, "the child {child} outlives the cut");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

/// `cut` starts the tool with `--group` over a copy of `sleep` whose `execve` waits on a write
/// lease, and returns the tool, the lease and the leader's process ID once the launch waits.
/// The tool's filter answers each `kill` and each `getpgid` with `EPERM`: its SIGKILL of the
/// group fails, and a scan of `/proc` for the group's members fails at its first `getpgid`.
fn cut(case: &Case, err: Stdio, prepare: impl FnOnce(&mut Command)) -> (Hold, Lease, u32) {
    let leased = case.path("leased");
    fs::copy(program("sleep"), &leased).expect("a copy of sleep");
    let lease = Lease::taken(&leased);
    let words = ["--group", "3", "4", text(&leased), "30"];
    let failing = [
        (libc::SYS_kill, libc::EPERM),
        (libc::SYS_getpgid, libc::EPERM),
    ];
    let hold = Hold::started_with(case, &words, false, err, |command| {
        calls_fail(command, &failing);
        prepare(command);
    });
    lease.awaited("");
    let leader = only_child(hold.tool.id(), "the tool");
    lease.holds_for(PROMPT);
    (hold, lease, leader)
}

/// The stop is a byte on the stop end, so the tool waits for that end's close behind its answer
/// and the leader's record shows whether the tool reaped it. A scan behind the failed send
/// would fail under the filter of `cut`, hold the answer to the drain's deadline and add a line.
#[test]
fn a_cut_launch_whose_group_sigkill_fails_reads_125() {
    own_proc();
    let case = Case::new();
    let err = File::create(case.path("err")).expect("the log");
    let (mut hold, lease, leader) = cut(&case, err.into(), |_| {});
    hold.name(b"T");
    let line = hold.line_within(PROMPT);
    let id = libc::pid_t::try_from(leader).expect("a process id fits pid_t");
    let reaped = matches!(Stat::read(id), Ok(None));
    let waits = hold.exit_within(Duration::ZERO).is_none();
    drop(lease);
    let log = case.logged();
    assert_eq!(line.as_deref(), Some("125\n"), "{log}");
    let failed = format!(
        "reach-measure: the SIGKILL of the group of {} ({leader}) failed: ",
        text(&case.path("leased"))
    );
    assert!(
        log.starts_with(&failed) && log.contains("(os error 1)") && log.lines().count() == 1,
        "the tool's one line names the group's SIGKILL that failed with EPERM, and no line of \
         a scan follows it: {log}"
    );
    assert!(
        waits,
        "premise: the tool waits for the close of its stop end: {log}"
    );
    assert!(
        reaped,
        "the tool answers with the leader {leader} unreaped: {log}"
    );
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

/// `limited` adds to `command` a hook that sets the soft file size limit to `length` bytes and
/// SIGXFSZ to its default action, unblocked.
fn limited(command: &mut Command, length: libc::rlim_t) {
    // SAFETY: the hook runs in the forked child ahead of `exec` and calls `getrlimit`,
    // `setrlimit`, `signal`, `sigemptyset`, `sigaddset` and `sigprocmask`, which are
    // async-signal-safe, on storage of its own.
    unsafe {
        command.pre_exec(move || {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            limit.rlim_cur = length;
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGXFSZ);
            if libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// The tool's line on the failed SIGKILL of the group meets a standard error at its file size
/// limit while SIGXFSZ has its default action, which ends a process whose writing thread
/// leaves the signal unblocked. The tool's own record shows SIGXFSZ neither ignored nor blocked
/// on its first thread, so the command starts with the signal as the tool inherited it.
#[test]
fn a_diagnostic_to_a_standard_error_at_its_file_size_limit_leaves_the_tool_s_125() {
    own_proc();
    let case = Case::new();
    let log = case.path("err");
    fs::write(&log, [b'x'; 4096]).expect("the file is written");
    let err = fs::OpenOptions::new()
        .append(true)
        .open(&log)
        .expect("the file opens");
    let (mut hold, lease, leader) = cut(&case, err.into(), |command| limited(command, 4096));
    let tool = hold.tool.id();
    hold.name(b"T");
    let line = hold.line_within(PROMPT);
    let handles = catches(tool, libc::SIGTERM);
    let ignored = masked(tool, "SigIgn:", libc::SIGXFSZ);
    let blocked = masked(tool, "SigBlk:", libc::SIGXFSZ);
    drop(lease);
    assert_eq!(line.as_deref(), Some("125\n"), "the leader {leader}");
    assert!(handles, "premise: the record of the tool {tool} is read");
    assert!(
        !ignored && !blocked,
        "the tool ignores SIGXFSZ ({ignored}) or blocks it on its first thread ({blocked})"
    );
    let held = fs::metadata(&log).expect("the file stands").len();
    assert_eq!(held, 4096, "the file took a byte past its limit");
    hold.stop();
    let status = hold.exit_within(PROMPT);
    let code = status.and_then(|status| status.code());
    assert_eq!(code, Some(125), "{status:?}");
}

#[test]
fn a_last_poll_of_the_grant_that_fails_starts_no_command_and_reads_125() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 30";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::started_with(&case, &words, false, err.into(), polls_with_a_timeout_fail);
    let line = hold.line_within(PROMPT);
    let log = case.logged();
    assert_eq!(line.as_deref(), Some("125\n"), "{log}");
    assert!(
        !pid.exists(),
        "the command started behind a failed poll: {log}"
    );
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

#[test]
fn a_status_end_that_takes_no_line_feed_starts_no_command_and_ends_the_tool_with_125() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 30";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::ungranted(&case, &words, false, err.into(), status_writes_fail);
    let closed = hold.hung_up_within(PROMPT);
    let read = hold.read_within(PROMPT, |_| false);
    let log = case.logged();
    assert!(
        closed,
        "the tool holds a status end that takes no byte: {log}"
    );
    assert_eq!(read.as_deref(), Some(&b""[..]), "{log}");
    assert!(!pid.exists(), "the command started with no grant: {log}");
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

fn packets() -> (OwnedFd, OwnedFd) {
    let mut ends = [0; 2];
    // SAFETY: `pipe2` writes two descriptors into `ends`, which lives through the call.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_DIRECT) };
    assert_eq!(
        made,
        0,
        "premise: a pipe in packet mode: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `pipe2` returned two open descriptors, and the returned values alone own them.
    unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) }
}

#[test]
fn a_stop_byte_behind_64_bytes_of_one_packet_names_the_signal_of_the_answer() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 30";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let mut command = Command::new(BINARY);
    command.args([".", "reach-measure", "hold"]).args(words);
    let mut hold = Hold::through(&case, command, (false, Stdio::null()), packets(), |_| {});
    hold.grant();
    let child = hold.handed(&case, "pid");
    let mut packet = vec![b'x'; 100];
    packet.push(b'I');
    hold.name(&packet);
    let line = hold.line_within(PROMPT);
    assert_eq!(line.as_deref(), Some("130\n"), "the child {child}");
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(130));
}

#[test]
fn a_direct_child_that_ends_by_its_own_sigkill_behind_a_failed_one_reads_the_stop_s_code() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "trap '' TERM; echo $$ > \"$1\"; sleep 62; kill -s KILL $$";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::started_with(&case, &words, false, err.into(), descriptor_signals_fail);
    let child = hold.handed(&case, "pid");
    let began = Instant::now();
    hold.stop();
    let line = hold.line_within(ESCALATE + REAP + PROMPT);
    let took = began.elapsed();
    let log = case.logged();
    assert!(
        log.contains("reach-measure: the SIGKILL of sh failed"),
        "premise: the tool's SIGKILL fails: {log}"
    );
    assert_eq!(
        line.as_deref(),
        Some("143\n"),
        "the child {child}, {took:?}: {log}"
    );
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(143), "{log}");
}

/// `Gate` pins the FIFO found when `made` opens `path`. [`Gate::opened`] uses that FIFO even if
/// the directory entry changes.
struct Gate(File);

impl Gate {
    /// When the final component of `path` is a symbolic link, `O_PATH | O_NOFOLLOW` pins the link
    /// itself. The FIFO assertion then rejects the pinned link.
    fn made(path: &std::path::Path) -> Self {
        let kind = rustix::fs::FileType::Fifo;
        let made = rustix::fs::mknodat(rustix::fs::CWD, path, kind, 0o600.into(), 0);
        assert!(made.is_ok(), "premise: a FIFO: {made:?}");
        let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let pinned = rustix::fs::open(path, flags, rustix::fs::Mode::empty());
        let pinned = File::from(pinned.expect("premise: the FIFO opens by path"));
        let kind = pinned.metadata().map(|entry| entry.file_type());
        assert!(
            kind.is_ok_and(|kind| kind.is_fifo()),
            "premise: the entry at the gate's name is a FIFO"
        );
        Self(pinned)
    }

    /// With `O_NONBLOCK` the open fails with `ENXIO` while the FIFO has no reader.
    fn opened(&self) -> bool {
        let pinned = format!("/proc/self/fd/{}", self.0.as_raw_fd());
        let gate = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(pinned);
        gate.is_ok_and(|mut gate| gate.write_all(b"go\n").is_ok())
    }
}

#[test]
fn a_gate_takes_its_line_through_the_fifo_it_pinned_behind_a_change_of_its_name() {
    let case = Case::new();
    let (gate, aside) = (case.path("gate"), case.path("aside"));
    let held = Gate::made(&gate);
    assert!(!held.opened(), "the gate takes a line with no reader");
    fs::rename(&gate, &aside).expect("the FIFO takes another name");
    fs::write(&gate, b"").expect("a regular file at the gate's name");
    let mut ends = fs::OpenOptions::new();
    ends.read(true).write(true).custom_flags(libc::O_NONBLOCK);
    let mut reader = ends.open(&aside).expect("a reader of the FIFO");
    fs::remove_file(&aside).expect("the FIFO loses its name");
    assert!(held.opened(), "the gate takes no line");
    let mut read = [0; 4];
    let count = loop {
        match reader.read(&mut read) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break 0,
            count => break count.expect("the FIFO reads"),
        }
    };
    assert_eq!(&read[..count], b"go\n", "the line left the pinned FIFO");
    let named = fs::read(&gate).expect("the file at the gate's name reads");
    assert_eq!(named, b"", "the line went to the gate's name");
}

struct Traced(libc::pid_t);

impl Traced {
    fn seized(pid: u32) -> Self {
        let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
        let none = std::ptr::null_mut::<libc::c_void>();
        // SAFETY: `PTRACE_SEIZE` ignores `addr` and reads a null `data` as no options.
        let seized = unsafe { libc::ptrace(libc::PTRACE_SEIZE, id, none, none) };
        assert_eq!(
            seized,
            0,
            "premise: a seize: {}",
            io::Error::last_os_error()
        );
        Self(id)
    }

    fn end(&self, options: libc::c_int) -> Option<(i32, i32)> {
        let id = u32::try_from(self.0).expect("a process id is positive");
        let read = report(id, libc::WEXITED | libc::__WALL | options);
        read.ok().flatten().filter(|(code, _)| {
            matches!(
                *code,
                libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED
            )
        })
    }

    fn ended(&self) -> Option<(i32, i32)> {
        self.end(libc::WNOWAIT)
    }

    fn released(&self) -> bool {
        self.end(0).is_some()
    }

    fn halted(&self) -> bool {
        let none = std::ptr::null_mut::<libc::c_void>();
        // SAFETY: `PTRACE_INTERRUPT` ignores `addr` and `data`.
        let asked = unsafe { libc::ptrace(libc::PTRACE_INTERRUPT, self.0, none, none) };
        if asked != 0 {
            return false;
        }
        let mut status = 0;
        // SAFETY: `waitpid` writes one `c_int` into `status`, which outlives the call.
        let read = unsafe { libc::waitpid(self.0, &raw mut status, libc::__WALL) };
        read == self.0 && libc::WIFSTOPPED(status)
    }

    fn resumed(&self) -> bool {
        let none = std::ptr::null_mut::<libc::c_void>();
        // SAFETY: `PTRACE_DETACH` ignores `addr`, and a null `data` resumes the thread with
        // signal number 0.
        unsafe { libc::ptrace(libc::PTRACE_DETACH, self.0, none, none) == 0 }
    }

    /// On `Some(index)`, the thread remains stopped at entry to the system call matching
    /// `calls[index]`, so the caller acts before the kernel runs that call. On `None`, the thread
    /// is stopped, running or gone. A signal-delivery stop on the way passes its signal to the
    /// thread.
    fn entered(&self, calls: &[(libc::c_long, libc::pid_t)], bound: Duration) -> Option<usize> {
        let none = std::ptr::null_mut::<libc::c_void>();
        let marked = usize::try_from(libc::PTRACE_O_TRACESYSGOOD).unwrap_or_default();
        let marked = marked as *mut libc::c_void;
        // SAFETY: `PTRACE_SETOPTIONS` ignores `addr` and reads `data` as the option bits.
        if unsafe { libc::ptrace(libc::PTRACE_SETOPTIONS, self.0, none, marked) } != 0 {
            return None;
        }
        let began = Instant::now();
        let mut signal = 0;
        let mut stops = 0;
        while stops < STOPS && began.elapsed() < bound + STEP * stops {
            stops += 1;
            let passed = usize::try_from(signal).unwrap_or_default() as *mut libc::c_void;
            // SAFETY: `PTRACE_SYSCALL` ignores `addr` and reads `data` as a signal number.
            if unsafe { libc::ptrace(libc::PTRACE_SYSCALL, self.0, none, passed) } != 0 {
                return None;
            }
            let mut status = 0;
            let mut read = 0;
            while read == 0 && began.elapsed() < bound + STEP * stops {
                // SAFETY: `waitpid` writes one `c_int` into `status`, which outlives the call.
                read =
                    unsafe { libc::waitpid(self.0, &raw mut status, libc::__WALL | libc::WNOHANG) };
                if read == 0 {
                    thread::sleep(Duration::from_micros(100));
                }
            }
            if read != self.0 || !libc::WIFSTOPPED(status) {
                return None;
            }
            let stop = libc::WSTOPSIG(status);
            if stop != libc::SIGTRAP | 0x80 {
                signal = if status >> 16 == 0 { stop } else { 0 };
                continue;
            }
            signal = 0;
            let mut call = std::mem::MaybeUninit::<Call>::zeroed();
            let size = size_of::<Call>() as *mut libc::c_void;
            // SAFETY: `PTRACE_GET_SYSCALL_INFO` reads `addr` as the size of the buffer at `data`
            // and writes at most that many bytes into `call`, which outlives the call.
            let filled =
                unsafe { libc::ptrace(SYSCALL_INFO.into(), self.0, size, call.as_mut_ptr()) };
            // SAFETY: every bit pattern is a valid `Call`, and `call` began zeroed.
            let call = unsafe { call.assume_init() };
            let [b0, b1, b2, b3, ..] = call.arguments[0].to_le_bytes();
            let first = libc::pid_t::from_le_bytes([b0, b1, b2, b3]);
            let found = calls.iter().position(|&(number, pid)| {
                u64::try_from(number).is_ok_and(|number| number == call.number) && pid == first
            });
            if filled > 0 && call.op == 1 && found.is_some() {
                return found;
            }
        }
        None
    }
}

/// `u16` lets the kernel's `PTRACE_GET_SYSCALL_INFO` request number convert to GNU libc's
/// `c_uint` or musl's `c_int`.
const SYSCALL_INFO: u16 = 0x420e;

/// `Call` holds the head of the kernel's `ptrace_syscall_info` for a stop at a system call's
/// entry: `op` is 1 at syscall entry and 2 at syscall exit.
#[repr(C)]
struct Call {
    op: u8,
    pad: [u8; 3],
    arch: u32,
    instruction: u64,
    stack: u64,
    number: u64,
    arguments: [u64; 6],
}

/// Linux tracks children per thread, so the `children` entry identifies the thread that forked
/// `child`.
fn forker(pid: u32, child: u32) -> Option<u32> {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).ok()?;
    tasks.flatten().find_map(|task| {
        let list = fs::read_to_string(task.path().join("children")).ok()?;
        let listed = list.split_whitespace().any(|id| id.parse() == Ok(child));
        listed.then(|| task.file_name().to_str()?.parse().ok())?
    })
}

/// The ptrace stop keeps the starting thread suspended while the child completes `execve` and the
/// tool's SIGKILL ends the child.
#[test]
fn a_direct_child_that_the_tool_s_sigkill_ends_behind_its_execve_and_ahead_of_the_start_s_return_reads_125()
 {
    own_proc();
    let case = Case::new();
    let leased = case.path("leased");
    fs::copy(program("sleep"), &leased).expect("a copy of sleep");
    let lease = Lease::taken(&leased);
    let err = File::create(case.path("err")).expect("the log");
    let words = ["3", "4", text(&leased), "30"];
    let mut hold = Hold::started(&case, &words, false, err.into());
    lease.awaited("");
    let child = only_child(hold.tool.id(), "the tool");
    let thread = forker(hold.tool.id(), child).expect("premise: the thread that forked the child");
    let starter = Traced::seized(thread);
    assert!(
        starter.halted(),
        "premise: the starting thread {thread} stops"
    );
    lease.holds_for(Duration::ZERO);
    drop(lease);
    let mut line = leased.as_os_str().as_encoded_bytes().to_vec();
    line.extend_from_slice(b"\x0030\0");
    let ran = within(PREMISE, || {
        fs::read(format!("/proc/{child}/cmdline")).is_ok_and(|read| read == line)
    });
    assert!(ran, "premise: the child {child} runs its command");
    hold.stop();
    let ended = within(PROMPT, || state(child) == Some(b'Z'));
    let early = hold.answered_now();
    let resumed = starter.resumed();
    let answer = hold.line_within(REAP + PROMPT);
    let log = case.logged();
    assert!(
        ended && !early && resumed,
        "premise: the tool's SIGKILL ends the child {child} ahead of the start's return: \
         ended {ended}, answered {early}, resumed {resumed}: {log}"
    );
    assert_eq!(answer.as_deref(), Some("125\n"), "the child {child}: {log}");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

#[test]
fn a_child_that_a_tracer_holds_as_a_zombie_reads_125_at_the_reap_bound() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "echo $$ > \"$1\"; exec sleep 2";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::started(&case, &words, false, err.into());
    let child = case.written("pid");
    let traced = Traced::seized(child);
    assert!(
        within(PREMISE, || traced.ended().is_some()),
        "premise: the traced child {child} ends"
    );
    let began = Instant::now();
    let line = hold.line_within(REAP + PROMPT);
    let took = began.elapsed();
    let released = traced.released();
    let log = case.logged();
    assert!(released, "premise: the tracer reaps its tracee {child}");
    assert_eq!(line.as_deref(), Some("125\n"), "{took:?}: {log}");
    assert!(
        took >= REAP - Duration::from_secs(1),
        "the answer came {took:?} after the child's end"
    );
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

/// The scanner pauses at `getpgid(member)`, inside the pass's reading of `/proc`, while the member
/// starts a child and exits. `late_child` returns `true` when the pass finishes having missed the
/// running child.
fn late_child() -> bool {
    let case = Case::new();
    let (pid, gate, started) = (case.path("pid"), case.path("gate"), case.path("started"));
    let held = Gate::made(&gate);
    let member = "echo $$ > \"$1\"; read line < \"$2\"; sleep 300 & echo $! > \"$3\"";
    let words = [
        "--group",
        "3",
        "4",
        "sh",
        "-c",
        "trap '' HUP INT TERM; \"$@\" & exit 0",
        "sh",
        "sh",
        "-c",
        member,
        "sh",
        text(&pid),
        text(&gate),
        text(&started),
    ];
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::started(&case, &words, false, err.into());
    let member = case.written("pid");
    let id = |pid: u32| libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    let group = Stat::read(id(member))
        .ok()
        .flatten()
        .map(|record| record.group);
    let group = group.expect("premise: the member's record reads");
    let tool = Traced::seized(hold.tool.id());
    assert!(tool.halted(), "premise: the tool's first thread stops");
    assert_eq!(
        tool.entered(&[(libc::SYS_getpgid, id(member))], WALK),
        Some(0),
        "premise: a pass reads the process group of the member {member} behind its listing"
    );
    let opened = within(PREMISE, || held.opened());
    assert!(opened, "premise: the member {member} reads the FIFO");
    let child = case.written("started");
    let ended = within(PREMISE, || finished(member));
    let runs = state(child).is_some_and(|state| state != b'Z');
    let status = (libc::SYS_write, 4);
    let next = tool.entered(
        &[
            (libc::SYS_getpgid, id(child)),
            (libc::SYS_kill, -group),
            status,
        ],
        WALK,
    );
    let stands = state(child).is_some_and(|state| state != b'Z');
    assert!(
        ended && runs,
        "premise: the member {member} ends and its child {child} runs behind the listing: \
         ended {ended}, runs {runs}"
    );
    assert!(
        next.is_some(),
        "the pass reads the child's group or the tool sends the group's SIGKILL inside the \
         walk's bound: {}",
        case.logged()
    );
    if next == Some(0) {
        return false;
    }
    assert_eq!(
        next,
        Some(1),
        "the tool writes its status line ahead of the group's SIGKILL: {}",
        case.logged()
    );
    let written = tool.entered(&[status], REAP);
    let gone = finished(child);
    assert!(tool.resumed(), "premise: the tool's first thread resumes");
    let line = hold.line_within(PROMPT);
    let log = case.logged();
    assert_eq!(written, Some(0), "the tool writes its status line: {log}");
    assert!(gone, "the child {child} runs at the status line: {log}");
    assert_eq!(line.as_deref(), Some("0\n"), "{log}");
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(0), "{log}");
    stands
}

#[test]
fn a_child_that_a_member_starts_behind_a_pass_s_listing_ends_before_the_status_line() {
    own_proc();
    // The kernel returns `/proc` entries in blocks, so the member's offset affects which entries
    // the pass has buffered at `getpgid(member)`. The processes in `ahead` raise that offset.
    let mut ahead = Vec::new();
    let missed = (0..3).any(|run| {
        if run > 0 {
            ahead.extend((0..128).map(|_| {
                let mut sleep = Command::new("sleep");
                sleep.arg("300").stdout(Stdio::null()).stderr(Stdio::null());
                Spawned(sleep.spawn().expect("premise: sleep starts"))
            }));
        }
        late_child()
    });
    assert!(
        missed,
        "premise: in one run of three, the pass that stood at the member's getpgid ends with \
         the running child out of its listing"
    );
}

#[test]
fn a_failed_wait_whose_state_reads_fail_still_sends_sigkill_at_the_tool_s_bound() {
    let case = Case::new();
    let pid = case.path("pid");
    let lines = "trap '' TERM; echo $$ > \"$1\"; exec sleep 300";
    let words = ["3", "4", "sh", "-c", lines, "sh", text(&pid)];
    let err = File::create(case.path("err")).expect("the log");
    let failing = [(libc::SYS_waitid, libc::ENOMEM)];
    let mut hold = Hold::started_with(&case, &words, false, err.into(), |command| {
        timed_polls_fail(command);
        calls_fail(command, &failing);
    });
    let written = within(PREMISE, || pid.exists());
    let log = case.logged();
    assert!(written, "premise: the command starts: {log}");
    let child = hold.handed(&case, "pid");
    let began = Instant::now();
    hold.stop();
    let line = hold.line_within(ESCALATE + REAP + PROMPT);
    let took = began.elapsed();
    let log = case.logged();
    assert!(
        log.contains("reach-measure: the wait for sh"),
        "premise: the wait on the process descriptor fails: {log}"
    );
    assert_eq!(line.as_deref(), Some("125\n"), "{took:?}: {log}");
    assert!(
        took >= ESCALATE - LOOK,
        "the answer came {took:?} after the stop"
    );
    let gone = finished(child);
    assert!(gone, "the child {child} outlives the tool's answer: {log}");
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
}

fn unshared(words: &[&str]) -> bool {
    let probe = Command::new("unshare")
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    if probe.as_ref().is_ok_and(|probe| probe.status.success()) {
        return true;
    }
    let refusal = match &probe {
        Ok(probe) => String::from_utf8_lossy(&probe.stderr).trim().to_owned(),
        Err(error) => error.to_string(),
    };
    eprintln!(
        "not run: `unshare {}` fails on this host: {refusal}",
        words.join(" ")
    );
    false
}

/// `shows` returns whether `table` holds exactly one mount-table row whose source is `source`,
/// and that row is a `proc` mount at `/proc` with one of `options` among its super options.
fn shows(table: &str, source: &str, options: &[&str]) -> bool {
    let mut rows = table.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split(' ').collect();
        let at = 6 + fields.iter().skip(6).position(|field| *field == "-")?;
        let row = (*fields.get(4)?, *fields.get(at + 1)?, *fields.get(at + 3)?);
        (fields.get(at + 2) == Some(&source)).then_some(row)
    });
    let Some((point, kind, shown)) = rows.next() else {
        return false;
    };
    rows.next().is_none()
        && point == "/proc"
        && kind == "proc"
        && shown.split(',').any(|option| options.contains(&option))
}

#[test]
fn a_mount_case_reads_its_option_on_the_row_of_its_own_mount_alone() {
    let inherited = "281 259 0:24 / /proc rw,nosuid - proc proc rw,hidepid=noaccess";
    let own = |point: &str, kind: &str, options: &str| {
        format!("671 281 0:54 / {point} rw,relatime - {kind} reach-hold-own {options}")
    };
    let shared = "671 281 0:54 / /proc rw shared:13 master:2 - proc reach-hold-own rw,hidepid=1";
    let legs = [
        (
            vec![inherited.to_owned(), own("/proc", "proc", "rw")],
            false,
        ),
        (vec![inherited.to_owned()], false),
        (
            vec![
                inherited.to_owned(),
                own("/proc", "proc", "rw,hidepid=noaccess"),
            ],
            true,
        ),
        (vec![own("/proc", "proc", "rw,hidepid=1")], true),
        (vec![shared.to_owned()], true),
        (vec![own("/proc", "proc", "rw,hidepid=10")], false),
        (vec![own("/mnt", "proc", "rw,hidepid=1")], false),
        (vec![own("/proc", "tmpfs", "rw,hidepid=1")], false),
        (
            vec![
                own("/proc", "proc", "rw,hidepid=1"),
                own("/proc", "proc", "rw"),
            ],
            false,
        ),
    ];
    for (rows, shown) in legs {
        let table = rows.join("\n") + "\n";
        let read = shows(&table, "reach-hold-own", &["hidepid=noaccess", "hidepid=1"]);
        assert_eq!(read, shown, "{table}");
    }
}

const SPACES: [&str; 5] = ["--user", "--map-root-user", "--mount", "--pid", "--fork"];

/// `spaced` probes whether `unshare` can run `true` with [`SPACES`].
fn spaced() -> bool {
    let mut probe = SPACES.to_vec();
    probe.push("true");
    unshared(&probe)
}

/// A mount that fails, and a row of the case's own mount that shows none of `shown`, fail the
/// case.
fn drained_under(
    option: &str,
    shown: &[&str],
) -> Option<(Option<String>, Duration, String, Option<i32>)> {
    if !spaced() {
        return None;
    }
    let case = Case::new();
    let source = case.0.file_name().and_then(|name| name.to_str());
    let source = source.expect("the name of the scratch directory is UTF-8");
    let mounted = format!(
        "mount -t proc -o {option} {source} /proc && grep ' /proc ' /proc/self/mountinfo >&2 && \
         exec \"$0\" \"$@\""
    );
    let mut command = Command::new("unshare");
    command.args(SPACES).args(["sh", "-c", &mounted, BINARY]);
    command.args([".", "reach-measure", "hold", "--group", "3", "4"]);
    command.args(["sh", "-c", "exit 3"]);
    let err = File::create(case.path("err")).expect("the log");
    let mut hold = Hold::through(&case, command, (false, err.into()), pipe(), |_| {});
    let tick = hold.read_within(PREMISE, |bytes| !bytes.is_empty());
    assert_eq!(
        tick.as_deref(),
        Some(&b"\n"[..]),
        "premise: the fixture mounts a procfs with {option} and the tool writes its first line \
         feed: {}",
        case.logged()
    );
    let began = Instant::now();
    let line = hold.line_within(ESCALATE + REAP + PROMPT);
    let took = began.elapsed();
    hold.stop();
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    let log = case.logged();
    assert!(
        shows(&log, source, shown),
        "premise: the row of the case's own mount {source} at `/proc` shows one of {shown:?}: {log}"
    );
    Some((line, took, log, code))
}

#[test]
fn a_mount_case_whose_mount_fails_fails_where_unshare_makes_its_namespaces() {
    if !spaced() {
        return;
    }
    let drained = std::panic::catch_unwind(|| drained_under("hidepid=none-such", &[]).is_some());
    let ended = match drained {
        Ok(true) => "a drain".to_owned(),
        Ok(false) => "no drain and no failure".to_owned(),
        Err(panic) => panic
            .downcast::<String>()
            .map_or_else(|_| "a panic with no text".to_owned(), |text| *text),
    };
    assert!(
        ended.contains("premise: the fixture mounts a procfs with hidepid=none-such"),
        "a fixture whose mount fails ends its case with {ended}"
    );
}

#[test]
fn a_group_drain_under_a_procfs_that_hides_processes_reads_125() {
    let shown = ["hidepid=invisible"];
    let Some((line, took, log, code)) = drained_under("hidepid=invisible", &shown) else {
        return;
    };
    assert_eq!(line.as_deref(), Some("125\n"), "{took:?}: {log}");
    assert!(log.contains("mounted with hidepid=invisible"), "{log}");
    assert!(
        took >= ESCALATE - LOOK,
        "the drain ended {took:?} after the leader's end"
    );
    assert_eq!(code, Some(125), "{log}");
}

#[test]
fn a_group_drain_under_a_noaccess_procfs_reads_the_command_s_status() {
    let shown = ["hidepid=noaccess", "hidepid=1"];
    let Some((line, took, log, code)) = drained_under("hidepid=1", &shown) else {
        return;
    };
    assert_eq!(line.as_deref(), Some("3\n"), "{took:?}: {log}");
    assert_eq!(code, Some(3), "{log}");
}

#[test]
fn a_cut_launch_keeps_one_deadline_from_its_first_sigkill_through_the_drain() {
    own_proc();
    let spaces = ["--user", "--map-root-user", "--pid", "--fork"];
    let mut probe = spaces.to_vec();
    probe.push("true");
    if !unshared(&probe) {
        return;
    }
    let case = Case::new();
    let leased = case.path("leased");
    fs::copy(program("sleep"), &leased).expect("a copy of sleep");
    let lease = Lease::taken(&leased);
    let err = File::create(case.path("err")).expect("the log");
    let words = ["--group", "3", "4", text(&leased), "30"];
    let mut hold = Hold::started(&case, &words, false, err.into());
    lease.awaited("");
    let leader = only_child(hold.tool.id(), "the tool");
    let traced = Traced::seized(leader);
    let group = libc::pid_t::try_from(leader).expect("a process id fits pid_t");
    let mut joiner = Command::new("unshare");
    joiner
        .args(spaces)
        .args(["sleep", "120"])
        .env("RUNNER_TRACKING_ID", &case.0)
        .stdin(Stdio::null());
    // SAFETY: Between `fork` and `exec`, the hook calls the async-signal-safe `setpgid` and
    // reads `errno` through `io::Error::last_os_error()` on failure.
    unsafe {
        joiner.pre_exec(move || {
            if libc::setpgid(0, group) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
    let joiner = Spawned(
        joiner
            .spawn()
            .expect("premise: unshare joins the leader's group"),
    );
    let init = only_child(joiner.0.id(), "unshare");
    let mut holder = Command::new("nsenter");
    holder
        .args(["--target", &init.to_string(), "--user", "--pid"])
        .args(["--preserve-credentials", "--", "sleep", "120"])
        .env("RUNNER_TRACKING_ID", &case.0)
        .stdin(Stdio::null());
    let mut holder = Spawned(holder.spawn().expect("premise: nsenter starts"));
    only_child(holder.0.id(), "nsenter");
    holder.signal(libc::SIGSTOP);
    let stopped = within(PREMISE, || state(holder.0.id()) == Some(b'T'));
    assert!(stopped, "premise: nsenter stops");
    let (kept, answer) = (Duration::from_secs(6), REAP + PROMPT);
    lease.holds_for(PROMPT);
    hold.stop();
    let by_kill = Some((libc::CLD_KILLED, libc::SIGKILL));
    let killed = within(PROMPT, || traced.ended() == by_kill);
    let ended = Instant::now();
    thread::sleep(kept.saturating_sub(ended.elapsed()));
    let released = killed && traced.released();
    let early = hold.answered_now();
    let line = hold.line_within(answer);
    let took = ended.elapsed();
    holder.signal(libc::SIGCONT);
    drop(lease);
    let log = case.logged();
    assert!(
        killed && released,
        "premise: the tracer holds the end of the leader that SIGKILL ended: {log}"
    );
    assert!(
        !early,
        "the answer came while the case held the member {init}: {log}"
    );
    assert_eq!(line.as_deref(), Some("125\n"), "{took:?}: {log}");
    assert!(
        took >= REAP - Duration::from_secs(1) && took <= REAP + Duration::from_millis(1500),
        "the answer came {took:?} after the leader's end"
    );
    let code = hold.exit_within(PROMPT).and_then(|status| status.code());
    assert_eq!(code, Some(125), "{log}");
    drop(joiner);
}
