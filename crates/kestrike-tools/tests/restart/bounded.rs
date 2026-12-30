//! A child that [`bounded`] starts leads a process group of its own and gets `SIGKILL` when its
//! starter ends: in a process that holds a guard ([`GUARD`]), when that process ends, and in any
//! other, when the thread that started it ends. The calling thread is the child's one waiter from the start to the
//! return: it reads both streams itself, holds the child unreaped while it signals the child's
//! group, and reaps the child before it returns or panics. The calling thread determines the
//! child's state solely through `waitid`. The integration tests and the library's unit tests both
//! include this file and `sigchld.rs`.

use std::fmt;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::process::{Signal, pidfd_send_signal};

use super::waitable;

/// The longest pause between two looks at the child.
const PAUSE: Duration = Duration::from_millis(10);

/// The longest wait for the end of a child whose group got `SIGKILL`.
const REAP: Duration = Duration::from_secs(10);

/// [`bounded`], [`bounded_by`] and [`bounded_started`] keep at most `KEPT` bytes of stdout and
/// stderr combined.
pub(super) const KEPT: usize = 256 << 20;

/// This process's end of the socket to its guard, or [`NO_GUARD`]. The test executable `tools`
/// stores the descriptor ahead of `main` where it started a guard: a process outside this one's
/// session that holds a pidfd of each child it is handed and sends each `SIGKILL` once this end
/// closes, which the kernel does where this process ends in any way. Under a guard
/// [`Held::start`] registers no `pre_exec` hook, so the standard library starts a command it can
/// start so through `posix_spawn` and the start copies no page table of this process.
pub(crate) static GUARD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(NO_GUARD);
const NO_GUARD: i32 = -1;

/// Room for one control message that carries one descriptor.
#[repr(C, align(8))]
struct Control([u8; 64]);

/// `handed` sends the guard at `guard` a copy of the pidfd `watch` in one message.
///
/// # Errors
///
/// The send fails, as it does with `EPIPE` where the guard has ended.
fn handed(guard: libc::c_int, watch: &OwnedFd) -> io::Result<()> {
    let mut byte = [0u8; 1];
    let mut part = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut control = Control([0; 64]);
    // SAFETY: the header names one part of one byte and a control buffer of 64 aligned bytes,
    // which holds one header and one descriptor; each pointer names a local that outlives the call.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut part;
        message.msg_iovlen = 1;
        message.msg_control = control.0.as_mut_ptr().cast();
        message.msg_controllen = libc::CMSG_SPACE(4) as _;
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(4) as _;
        std::ptr::write_unaligned(
            libc::CMSG_DATA(header).cast::<libc::c_int>(),
            watch.as_raw_fd(),
        );
        loop {
            if libc::sendmsg(guard, &raw const message, libc::MSG_NOSIGNAL) == 1 {
                return Ok(());
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

/// `bounded` starts `command` as a process-group leader and returns its output. The child must
/// exit and close both streams within `limit` of the monotonic clock reading taken before the
/// start. The child gets `SIGKILL` when its starter ends, as the module's first sentence states;
/// that signal reaches the
/// direct child alone. When the clock reads past the deadline, `bounded` stops the run through
/// [`Held::kill`]. `bounded` compares the clock with the deadline once `spawn` has returned, so a
/// start that stays inside `spawn` runs without a bound. `bounded` needs a kernel that opens a
/// process descriptor for the child (`pidfd_open`) and looks at the child through it (`waitid`
/// with `P_PIDFD`).
///
/// # Panics
///
/// `bounded` panics before it starts the child where [`waitable`] fails: the kernel would reap the
/// child, and the group's number could pass to other processes before the kill. It panics before
/// the start where the clock cannot represent the deadline, and where the child cannot start. It
/// panics when a stream read fails, waiting for the child fails, the run exceeds its time limit, or
/// the bytes read from both streams exceed [`KEPT`].
/// It panics where the child's process descriptor cannot be opened, a full descriptor table
/// (`EMFILE`, `ENFILE`) included, and where a look through it fails with an error other than
/// `ECHILD`: it then stops the child and its group by the child's id. Each of these panics says
/// what [`Held::kill`] and [`Held::reaped_within`] did.
pub(crate) fn bounded(command: Command, limit: Duration) -> Output {
    bounded_by(command, limit, &Instant::now)
}

/// `bounded_by` is [`bounded`] with `now` as its clock for the limit. It reads `now` once before it
/// starts the child. A stream error, a recorded wait failure or a failed look through the pidfd
/// ends the loop before its clock check.
/// After a successful read, the loop checks whether the child has exited only if both streams have
/// ended, then reads `now` if the wait check recorded no failure. A turn whose reading is at or
/// before the deadline returns output only if both streams have ended, the child has exited, and
/// `held.reap()` yields a status. When the clock reads past the deadline, `bounded_by` calls
/// [`Held::kill`], closes both streams and then calls [`Held::reaped_within`] with [`REAP`].
pub(crate) fn bounded_by(command: Command, limit: Duration, now: &dyn Fn() -> Instant) -> Output {
    bounded_with(command, limit, KEPT, now, &watch)
}

/// `bounded_with` is [`bounded_by`] with `open` as the call that opens the child's pidfd. Where
/// `open` fails, or a look through the descriptor it returned fails with an error other than
/// `ECHILD`, the run ends at once: [`Held::kill`] and [`Held::reaped_within`] stop the child by
/// its id, and the panic names the error. The child's stdout and stderr share a limit of `kept`
/// bytes.
pub(super) fn bounded_with(
    mut command: Command,
    limit: Duration,
    kept: usize,
    now: &dyn Fn() -> Instant,
    open: &dyn Fn(libc::pid_t) -> io::Result<OwnedFd>,
) -> Output {
    let shown = format!("{command:?}");
    if let Err(reason) = waitable() {
        panic!("{shown} is not started: {reason}");
    }
    let Some(deadline) = now().checked_add(limit) else {
        panic!("{shown} is not started: the clock cannot represent a deadline {limit:?} ahead");
    };
    let (held, streams) = Held::start(&mut command, open);
    finish(held, streams, &shown, limit, kept, deadline, now)
}

/// `bounded_started` collects the process-group leader's piped stdout and stderr under one deadline.
/// The caller transfers its sole wait right while the child remains unreaped.
pub(crate) fn bounded_started(child: Child, limit: Duration) -> Output {
    let shown = format!("child {}", child.id());
    let deadline = Instant::now()
        .checked_add(limit)
        .expect("capture deadline fits");
    let (held, streams) = Held::of(child, &watch);
    finish(held, streams, &shown, limit, KEPT, deadline, &Instant::now)
}

/// `finish` ends the run with "wrote more than `kept` bytes" when [`Streams::read`] returns
/// `Ok(false)`, before the turn's clock check.
fn finish(
    mut held: Held,
    mut streams: Streams,
    shown: &str,
    limit: Duration,
    kept: usize,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
) -> Output {
    let mut unread = streams.nonblocking().err();
    let unwatched = |held: &Held| {
        let gave = held.watch.as_ref().err();
        gave.map(|error| format!("is not supervised: its process descriptor gave {error}"))
    };
    let reason = loop {
        if let Some(reason) = unwatched(&held) {
            break reason;
        }
        match unread.take().map_or_else(|| streams.read(PAUSE, kept), Err) {
            Err(error) => break format!("was not read to its end: {error}"),
            Ok(false) => break format!("wrote more than {kept} bytes"),
            Ok(true) => {}
        }
        let ended = streams.ended() && held.ended();
        if let Some(reason) = unwatched(&held) {
            break reason;
        }
        if held.lost.is_some() {
            break "was not waited for".to_owned();
        }
        if now() > deadline {
            break format!("ran past {limit:?}");
        }
        if ended && let Some(status) = held.reap() {
            return Output {
                status,
                stdout: streams.stdout,
                stderr: streams.stderr,
            };
        }
    };
    let killed = held.kill();
    drop(streams);
    let reaped = held.reaped_within(REAP, &Instant::now);
    let reason = unwatched(&held).unwrap_or(reason);
    panic!("{shown} {reason}; {}", Cleanup { killed, reaped });
}

#[test]
fn an_already_started_child_drains_more_than_one_pipe_buffer_on_each_stream() {
    waitable().unwrap();
    let child = Command::new("/bin/sh")
        .args([
            "-c",
            "head -c 262144 /dev/zero && head -c 262144 /dev/zero >&2",
        ])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = bounded_started(child, Duration::from_secs(5));
    assert!(output.status.success());
    assert_eq!(output.stdout, vec![0u8; 262144]);
    assert_eq!(output.stderr, vec![0u8; 262144]);
}

/// A killed child that ends between a poll and the reading that passes the limit is reaped: the
/// reading stands ahead of the poll that finds the child ended. The clock's third reading sends
/// the child `SIGKILL`, waits for its end, which `NOWAIT` leaves for the poll, and passes the
/// limit. The wait's poll consumes the exit, so a second wait through the child's pidfd answers
/// `ECHILD`. The case rejects a wait that reads the clock behind its poll: that wait answers that
/// the child stood unreaped.
#[test]
fn a_killed_child_that_ends_inside_the_reading_past_the_limit_is_reaped() {
    use rustix::process::{Pid, WaitId, WaitIdOptions, kill_process, waitid};
    waitable().unwrap();
    let mut command = Command::new("/usr/bin/sleep");
    command.arg("600");
    let (mut held, _streams) = Held::start(&mut command, &watch);
    let child = Pid::from_raw(held.id()).expect("a child's id is positive");
    let (first, limit) = (Instant::now(), Duration::from_secs(1));
    let readings = std::cell::Cell::new(0);
    let now = || {
        let read = readings.replace(readings.get() + 1);
        if read < 2 {
            return first;
        }
        if read == 2 {
            kill_process(child, Signal::KILL).expect("the child gets its signal");
            let ended = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
            rustix::io::retry_on_intr(|| waitid(WaitId::Pid(child), ended))
                .expect("the child's end is waited for");
        }
        first + limit + Duration::from_nanos(1)
    };
    let reaped = held.reaped_within(limit, &now).expect("the wait returns");
    assert_eq!(
        reaped.and_then(|status| status.signal()),
        Some(libc::SIGKILL),
        "the child ended inside the reading past the limit"
    );
    assert_eq!(readings.get(), 3);
    let pidfd = held.watch.as_ref().expect("the child's pidfd is open");
    let asked = WaitIdOptions::EXITED | WaitIdOptions::NOHANG;
    let left = rustix::io::retry_on_intr(|| waitid(WaitId::PidFd(pidfd.as_fd()), asked));
    assert!(
        matches!(left, Err(rustix::io::Errno::CHILD)),
        "the wait left the child unreaped"
    );
}

/// A child that still runs at the poll behind a reading at or past the limit is given up: that
/// poll gives no report, and the wait answers `Ok(None)` and leaves `done` set. Each of the two
/// rows starts a child of its own and scripts three readings: the first, one a nanosecond short
/// of the limit, which keeps the wait going, and a last one, at the limit in the first row and
/// a nanosecond past it in the second. The clock panics at a fourth reading. The case rejects a
/// wait that never gives up, one that gives up short of the limit, one that gives up only past
/// the limit or only at a reading equal to it, and one that gives up with `done` unset.
#[test]
fn a_child_that_runs_at_the_reading_at_the_limit_is_given_up() {
    waitable().unwrap();
    let limit = Duration::from_secs(1);
    let rows = [
        ("the last reading at the limit", limit),
        (
            "the last reading one nanosecond past the limit",
            limit + Duration::from_nanos(1),
        ),
    ];
    for (row, last) in rows {
        let mut command = Command::new("/usr/bin/sleep");
        command.arg("600");
        let (mut held, _streams) = Held::start(&mut command, &watch);
        let first = Instant::now();
        let readings = std::cell::Cell::new(0);
        let now = || match readings.replace(readings.get() + 1) {
            0 => first,
            1 => first + limit - Duration::from_nanos(1),
            2 => first + last,
            _ => panic!("{row}: the wait read its clock behind that reading"),
        };
        let given_up = held.reaped_within(limit, &now);
        let done = held.done;
        // A wait that gave up leaves `done` set, and the drop of such a `Held` sends no signal.
        // Behind that answer alone, clearing the flag hands the child back to the drop, which
        // kills and reaps it. A child that the wait reaped, or one whose wait failed, stays as
        // the wait left it.
        if matches!(given_up, Ok(None)) {
            held.done = false;
        }
        drop(held);
        assert!(matches!(given_up, Ok(None)), "{row}: {given_up:?}");
        assert!(done, "{row}: a wait that gives up leaves `done` set");
        assert_eq!(readings.get(), 3, "{row}");
    }
}

/// `watch` opens a pidfd for the process `id` by its number. The kernel sets close-on-exec on
/// it. [`waitable`] has held that SIGCHLD keeps the child's status, and while the calling thread
/// is the child's one waiter the child stands unreaped at this open and the id names it. A second
/// waiter on another thread that reaps the child between `spawn` and this open is not excluded:
/// the id can then name another process.
pub(super) fn watch(id: libc::pid_t) -> io::Result<OwnedFd> {
    crate::process_support::opened(id)
}

/// `at_parent_death` makes the child that `command` starts get `SIGKILL` when the thread that
/// starts it ends. A child whose parent is no longer the process that started it fails its start.
fn at_parent_death(command: &mut Command) {
    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // `prctl` reads its four variadic operands as `unsigned long` values.
    let death = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number fits");
    let unused: libc::c_ulong = 0;
    // SAFETY: Between fork and exec, the closure uses the system calls `prctl` and `getppid`,
    // which are async-signal-safe and touch no memory of the parent.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

/// Only the starting thread waits for the child by PID. The id names the child, and its negation
/// the child's group, while the child stands unreaped and no wait for it has failed. `lost` holds
/// the error of a failed wait: from then on the id may name another process, so `Held` sends no
/// signal and waits no more. `watch` is a pidfd opened while the child stood unreaped, so it names
/// the child whatever process the id comes to name. Where the open failed, or a look through the
/// pidfd failed with an error other than `ECHILD`, `watch` holds the error, and the stop that
/// ends such a run goes by the child's id. Dropping a `Held` runs [`Held::kill`], and [`Held::reaped_within`] where that sent
/// its signals, so a panic between the start and the return stops a child that the recheck of
/// [`Held::kill`] reads unreaped. The `Held` owns the child before `open` runs, so a panic of
/// `open` stops the child by its id.
struct Held {
    child: Child,
    watch: io::Result<OwnedFd>,
    done: bool,
    lost: Option<io::Error>,
}

impl Held {
    /// `start` starts `command` as the leader of a new process group with standard input connected
    /// to `/dev/null` and both output streams piped, and takes the child's pidfd from `open`.
    /// Where the process holds a guard it hands the guard that pidfd; with no guard it registers
    /// the hook of [`at_parent_death`] ahead of the start. A hand-over that fails leaves its error
    /// in `watch`, so the run ends as one whose pidfd could not be opened: the child is stopped
    /// and no output is returned.
    ///
    /// # Panics
    ///
    /// The child cannot start.
    fn start(
        command: &mut Command,
        open: &dyn Fn(libc::pid_t) -> io::Result<OwnedFd>,
    ) -> (Self, Streams) {
        let guard = GUARD.load(std::sync::atomic::Ordering::Relaxed);
        if guard == NO_GUARD {
            at_parent_death(command);
        }
        let child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary starts");
        let (mut held, streams) = Self::of(child, open);
        if guard != NO_GUARD
            && let Ok(watch) = &held.watch
            && let Err(error) = handed(guard, watch)
        {
            held.watch = Err(error);
        }
        (held, streams)
    }

    fn of(mut child: Child, open: &dyn Fn(libc::pid_t) -> io::Result<OwnedFd>) -> (Self, Streams) {
        let streams = Streams {
            out: child.stdout.take(),
            err: child.stderr.take(),
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        let mut held = Self {
            child,
            watch: Err(io::ErrorKind::Unsupported.into()),
            done: false,
            lost: None,
        };
        held.watch = open(held.id());
        (held, streams)
    }

    fn id(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.child.id()).expect("a process id fits")
    }

    fn failed(&mut self, error: io::Error) {
        if error.kind() != io::ErrorKind::Interrupted {
            self.done = true;
            self.lost = Some(error);
        }
    }

    /// `report` asks `waitid` for the child's end with `options` beside `WEXITED`, through `watch`
    /// where it holds a pidfd and by the child's id otherwise, and returns the code and the status
    /// of a report that the child has exited or died by a signal. It retries an interrupted call.
    /// A child that is `done` returns `None`, and so do a call without a report and a report of a
    /// stop or of a continuation, which a traced child gives. A call through the pidfd that fails
    /// with an error other than `ECHILD` puts the error into `watch`; any other failed call puts
    /// it into `lost`. The cleanup of a refused run, which holds no pidfd, makes this `waitid`
    /// call by the child's id. Waiting and signaling by id both require this thread to be the
    /// child's one waiter.
    fn report(&mut self, options: libc::c_int) -> Option<(libc::c_int, libc::c_int)> {
        if self.done {
            return None;
        }
        let (kind, id) = match &self.watch {
            Ok(watch) => (libc::P_PIDFD, watch.as_raw_fd()),
            Err(_) => (libc::P_PID, self.id()),
        };
        let id = libc::id_t::try_from(id).expect("a process id or a descriptor is positive");
        let options = libc::WEXITED | options;
        let (waited, reported, code, status) = loop {
            // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills.
            // `si_pid` reads the field that `waitid` sets to 0 where it has no report, and
            // `si_status` the field it fills beside the code of a child's end.
            let looked = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let waited = libc::waitid(kind, id, &raw mut info, options);
                (waited, info.si_pid(), info.si_code, info.si_status())
            };
            let interrupted = io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
            if !(looked.0 == -1 && interrupted) {
                break looked;
            }
        };
        if waited == -1 {
            let error = io::Error::last_os_error();
            if self.watch.is_err() || error.raw_os_error() == Some(libc::ECHILD) {
                self.failed(error);
            } else {
                self.watch = Err(error);
            }
            return None;
        }
        let ended = matches!(code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED);
        (reported != 0 && ended).then_some((code, status))
    }

    /// `ended` returns `true` where the child has exited or died by a signal and stands unreaped.
    /// `WNOWAIT` keeps that report for [`Held::reap`].
    fn ended(&mut self) -> bool {
        self.report(libc::WNOHANG | libc::WNOWAIT).is_some()
    }

    /// `reap` waits through `watch` for the child, which [`Held::ended`] found ended, and returns
    /// its status. Where the wait fails, `reap` returns `None` with the error in `lost` or in
    /// `watch`, as [`Held::report`] puts it.
    fn reap(&mut self) -> Option<ExitStatus> {
        while !self.done && self.watch.is_ok() {
            if let Some((code, status)) = self.report(0) {
                self.done = true;
                return Some(ExitStatus::from_raw(raw(code, status)));
            }
        }
        None
    }

    /// `kill` rechecks the child's wait state with [`Held::ended`] before attempting `SIGKILL`,
    /// and once more by the child's id where the recheck through the pidfd put an error into
    /// `watch`.
    /// For an unreaped child, `kill` signals the original process group by its number, and the
    /// child itself through `watch`, or by the child's id where `watch` holds no pidfd. The
    /// child's own signal reaches it even if it changed groups. `kill` sends no signal and
    /// returns `None` when `done` is set after the recheck: the child was reaped, or a wait for
    /// it failed. The group's signal goes by the group's number behind a recheck that read the
    /// child unreaped: while this thread is the child's one waiter, the leader keeps that number
    /// until the signal. A second waiter on another thread that reaps the child between the
    /// recheck and the signal is not excluded, and the number can then name another group.
    fn kill(&mut self) -> Option<Sent> {
        let watched = self.watch.is_ok();
        let _ = self.ended();
        if watched && self.watch.is_err() {
            let _ = self.ended();
        }
        if self.done {
            return None;
        }
        let id = self.id();
        let send = |target: libc::pid_t| {
            // SAFETY: `kill` receives a process or group id and a signal number by value. The
            // recheck found the child unreaped and SIGCHLD was waitable at the start, so the id
            // names this child, and its negation the group the child led, while this thread is
            // the child's one waiter.
            match unsafe { libc::kill(target, libc::SIGKILL) } {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        };
        let through = |watch: &OwnedFd| Ok(pidfd_send_signal(watch, Signal::KILL)?);
        Some(Sent {
            group: send(-id),
            child: self.watch.as_ref().map_or_else(|_| send(id), through),
        })
    }

    /// `reaped_within` reads `now` once on entry. If `done` is set then, it takes `lost` and
    /// returns `Err(error)` or `Ok(None)`. Otherwise it polls [`Held::report`] without waiting
    /// and reads `now` once more ahead of each poll. It returns `Ok(Some(status))` for an exit
    /// or fatal signal and the error of a wait that put its error into `lost`. After a poll
    /// without a report, it returns `Ok(None)` if the reading taken ahead of that poll stood at
    /// least `limit` behind the first; otherwise it sleeps for [`PAUSE`]. A child that ends
    /// between a poll and the next reading is reaped by the poll behind that reading. A poll
    /// through the pidfd that put its error into `watch` triggers an immediate poll by the
    /// child's id, whatever time has passed. Every return leaves `done` set.
    fn reaped_within(
        &mut self,
        limit: Duration,
        now: &dyn Fn() -> Instant,
    ) -> io::Result<Option<ExitStatus>> {
        let begun = now();
        while !self.done {
            let watched = self.watch.is_ok();
            let late = now().saturating_duration_since(begun) >= limit;
            if let Some((code, status)) = self.report(libc::WNOHANG) {
                self.done = true;
                return Ok(Some(ExitStatus::from_raw(raw(code, status))));
            } else if self.done {
                break;
            } else if watched && self.watch.is_err() {
                continue;
            } else if late {
                self.done = true;
            } else {
                std::thread::sleep(PAUSE);
            }
        }
        self.lost.take().map_or(Ok(None), Err)
    }
}

/// `raw` makes the wait status that `waitpid` gives for a child's end from the code and the
/// status of its `waitid` report: an exit code in the second byte, a signal's number in the low
/// seven bits, and the flag `0x80` beside the number where the child left a core.
pub(super) fn raw(code: libc::c_int, status: libc::c_int) -> libc::c_int {
    match code {
        libc::CLD_EXITED => (status & 0xff) << 8,
        libc::CLD_DUMPED => status | 0x80,
        _ => status,
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.kill().is_some() {
            let _ = self.reaped_within(REAP, &Instant::now);
        }
    }
}

/// A stream is `None` once a read of it returned 0 bytes, and dropping a `Streams` closes each
/// stream that stands open.
struct Streams {
    out: Option<ChildStdout>,
    err: Option<ChildStderr>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// The most polls of one [`Streams::read`].
const ROUNDS: usize = 64;

/// `nonblocking` adds `O_NONBLOCK` to the status flags of `stream`'s open file description.
pub(crate) fn nonblocking(stream: &impl AsFd) -> io::Result<()> {
    let stream = stream.as_fd();
    let flags = fcntl_getfl(stream)?;
    Ok(fcntl_setfl(stream, flags | OFlags::NONBLOCK)?)
}

impl Streams {
    fn ended(&self) -> bool {
        self.out.is_none() && self.err.is_none()
    }

    /// `nonblocking` sets `O_NONBLOCK` on this process's end of each stream. The child's ends are
    /// other open file descriptions and keep their flags.
    fn nonblocking(&self) -> io::Result<()> {
        self.out.as_ref().map_or(Ok(()), nonblocking)?;
        self.err.as_ref().map_or(Ok(()), nonblocking)
    }

    /// `read` polls the open streams, for up to `pause` in its first round and without waiting in
    /// each later one, and reads once from each stream a poll reports. It returns after a poll
    /// that reports neither stream, after [`ROUNDS`] polls, or once both streams have ended;
    /// where both had ended at the call it sleeps for `pause` first.
    ///
    /// `read` returns immediately when [`read_once`] returns `Ok(false)` or an error.
    ///
    /// # Errors
    ///
    /// `read` propagates poll errors except `Interrupted` and read errors except `Interrupted`
    /// and `WouldBlock`.
    fn read(&mut self, pause: Duration, kept: usize) -> io::Result<bool> {
        if self.ended() {
            std::thread::sleep(pause);
            return Ok(true);
        }
        let mut wait = libc::c_int::try_from(pause.as_millis()).unwrap_or(libc::c_int::MAX);
        for _ in 0..ROUNDS {
            let entry = |descriptor: Option<i32>| libc::pollfd {
                fd: descriptor.unwrap_or(-1),
                events: libc::POLLIN,
                revents: 0,
            };
            let mut polled = [
                entry(self.out.as_ref().map(AsRawFd::as_raw_fd)),
                entry(self.err.as_ref().map(AsRawFd::as_raw_fd)),
            ];
            // SAFETY: `polled` holds two initialized records and outlives the call, which writes
            // each record's `revents` alone. `poll` skips a record whose descriptor is negative.
            if unsafe { libc::poll(polled.as_mut_ptr(), 2, wait) } == -1 {
                let error = io::Error::last_os_error();
                return match error.kind() {
                    io::ErrorKind::Interrupted => Ok(true),
                    _ => Err(error),
                };
            }
            // `stdout` and `stderr` share a limit of `kept` bytes.
            if polled[0].revents != 0 {
                let most = kept.saturating_sub(self.stderr.len());
                if !read_once(&mut self.out, &mut self.stdout, most)? {
                    return Ok(false);
                }
            }
            if polled[1].revents != 0 {
                let most = kept.saturating_sub(self.stdout.len());
                if !read_once(&mut self.err, &mut self.stderr, most)? {
                    return Ok(false);
                }
            }
            if self.ended() || (polled[0].revents == 0 && polled[1].revents == 0) {
                break;
            }
            wait = 0;
        }
        Ok(true)
    }
}

/// `read_once` appends the bytes of one read of `stream` to `bytes`, and sets `stream` to `None`
/// where the read returned 0 bytes. A read that fails with `EINTR` or `EAGAIN` changes neither.
/// Where `bytes` has room for fewer than 8192 bytes below `most`, the read asks for one byte
/// past the room, and a read that returns that byte leaves `bytes` unchanged and returns
/// `false`. When `bytes` needs more capacity, `read_once` requests space for the larger of
/// `bytes.len()` and `count` additional bytes, capped at `room`.
///
/// # Errors
///
/// `read_once` returns a read error other than `Interrupted` and `WouldBlock`, and maps a failed
/// reservation to `OutOfMemory`.
pub(crate) fn read_once(
    stream: &mut Option<impl Read>,
    bytes: &mut Vec<u8>,
    most: usize,
) -> io::Result<bool> {
    let Some(open) = stream else {
        return Ok(true);
    };
    let room = most.saturating_sub(bytes.len());
    let mut chunk = [0; 8192];
    let asked = chunk.len().min(room.saturating_add(1));
    match open.read(&mut chunk[..asked]) {
        Ok(0) => *stream = None,
        Ok(count) if count > room => return Ok(false),
        Ok(count) => {
            if bytes.capacity() - bytes.len() < count {
                let added = bytes.len().max(count).min(room);
                bytes.try_reserve_exact(added)?;
            }
            bytes.extend_from_slice(&chunk[..count]);
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) => {}
        Err(error) => return Err(error),
    }
    Ok(true)
}

/// `group` and `child` report separate `SIGKILL` attempts against the child's original process
/// group and the child itself.
pub(crate) struct Sent {
    pub(crate) group: io::Result<()>,
    pub(crate) child: io::Result<()>,
}

/// `killed` is `None` when `done` is true after the recheck of [`Held::kill`]; otherwise it holds
/// the [`Sent`] results. `reaped` is `Ok(Some(status))` when [`Held::reaped_within`] obtains the
/// child's exit status, `Ok(None)` when [`REAP`] expires before the wait yields a status, and
/// the error of a failed wait.
pub(crate) struct Cleanup {
    pub(crate) killed: Option<Sent>,
    pub(crate) reaped: io::Result<Option<ExitStatus>>,
}

impl fmt::Display for Cleanup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.killed {
            None => write!(f, "no signal was sent")?,
            Some(sent) => {
                match &sent.group {
                    Ok(()) => write!(f, "its group got SIGKILL")?,
                    Err(error) => write!(f, "the SIGKILL to its group failed ({error})")?,
                }
                match &sent.child {
                    Ok(()) if sent.group.is_ok() => {}
                    Ok(()) => write!(f, ", the child got SIGKILL")?,
                    Err(error) => write!(f, ", the SIGKILL to the child failed ({error})")?,
                }
            }
        }
        match &self.reaped {
            Ok(Some(status)) => write!(f, ", and the child was reaped: {status}"),
            Ok(None) => write!(f, ", and the child stood unreaped after {REAP:?}"),
            Err(error) => write!(f, ", and the wait for the child failed: {error}"),
        }
    }
}

/// The environment variable that marks the run of the case below in a process of its own.
const FILTERED: &str = "KESTRIKE_RESTART_WATCH_FILTERED";

/// A seccomp filter answers `pidfd_open` with 0 on the case's thread, so the case runs in a
/// process of its own. [`watch`] returns an error there and preserves the file referenced by
/// descriptor 0.
#[test]
fn a_watch_owns_no_descriptor_zero_from_pidfd_open() {
    use std::os::unix::fs::MetadataExt;
    let module = module_path!()
        .split_once("::")
        .map_or("", |(_, module)| module);
    let id = format!("{module}::a_watch_owns_no_descriptor_zero_from_pidfd_open");
    if std::env::var_os(FILTERED).is_none() {
        let output = Command::new(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", &id, "--nocapture", "--test-threads=1"])
            .env(FILTERED, "1")
            .stdin(Stdio::null())
            .output()
            .expect("premise: the test executable starts");
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
            "{output:?}"
        );
        return;
    }
    let zero = || std::fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
    let before = zero().expect("premise: descriptor 0 is open");
    let mut child = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .spawn()
        .expect("premise: `sleep` starts");
    let id = libc::pid_t::try_from(child.id()).expect("a process id fits");
    crate::process_support::call_answered(libc::SYS_pidfd_open, 0);
    let watched = watch(id);
    let after = zero().ok();
    let _ = child.kill();
    let _ = child.wait();
    let refused = watched.expect_err("a `pidfd_open` that returns 0 is owned");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert_eq!(
        after,
        Some(before),
        "the refused open closed or replaced descriptor 0"
    );
}
