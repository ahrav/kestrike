//! Tests that inject a clock into [`bounded_by`] can trigger expiry after observing a test
//! condition.

use std::cell::{Cell, RefCell};
use std::ffi::CString;
use std::fs;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::bounded::{
    Cleanup, KEPT, Sent, bounded, bounded_by, bounded_started, bounded_with, nonblocking, raw,
    read_once, watch,
};
use super::run::{Removed, Start};
use super::token::started_again;
use super::traced::trace_me;

const LIMIT: Duration = Duration::from_secs(60);

/// [`AHEAD`] exceeds [`LIMIT`], so switching from the baseline to the late reading crosses the
/// limit.
const AHEAD: Duration = Duration::from_secs(3600);

/// Readiness polling uses this elapsed-time threshold even when [`bounded_by`] uses an injected
/// clock.
const SEEN: Duration = Duration::from_secs(120);

/// The seconds a case's sleeper sleeps. A sleeper that ends in less time ended by a signal.
const SLEEPS: u64 = 120;

/// The limit of a case that runs alone in a test executable started again.
const WINDOW: Duration = Duration::from_secs(300);

/// The time a case watches a process that a `SIGKILL` already sent would end. A process that
/// runs at the end of it got none.
const SETTLE: Duration = Duration::from_secs(2);

const KILLED: &str = "its group got SIGKILL, and the child was reaped: signal: 9 (SIGKILL)";

/// Each reading calls `late` with its index, 0 for the pre-start reading. The returned clock uses
/// the instant captured at construction as its baseline and returns baseline + [`AHEAD`] when
/// `late(index)` is true. Otherwise the clock returns the baseline.
fn clock<'a>(late: impl Fn(usize) -> bool + 'a) -> impl Fn() -> Instant + 'a {
    let first = Instant::now();
    let readings = Cell::new(0);
    move || {
        let index = readings.get();
        readings.set(index + 1);
        if late(index) { first + AHEAD } else { first }
    }
}

/// The pre-start reading is early. The first later reading calls `seen`, stores its value in
/// `kept` and is early where the value is `Some`. The next `early` readings are early too, and
/// each reading after them is late. Where `seen` returned `None`, its reading and each later one
/// are late.
fn late_after<'a, T: Copy>(
    kept: &'a Cell<Option<T>>,
    early: usize,
    seen: impl Fn() -> Option<T> + 'a,
) -> impl Fn() -> Instant + 'a {
    let asked = Cell::new(0);
    clock(move |index| {
        if index == 0 {
            return false;
        }
        let before = asked.replace(asked.get() + 1);
        if before == 0 {
            kept.set(seen());
        }
        kept.get().is_none() || before > early
    })
}

fn refused(command: Command, now: &dyn Fn() -> Instant) -> String {
    refused_through(command, now, &watch)
}

/// `refused_through` runs `command` under [`LIMIT`] with `open` as the call that opens the
/// child's pidfd, and returns the message of the run's panic.
fn refused_through(
    command: Command,
    now: &dyn Fn() -> Instant,
    open: &dyn Fn(libc::pid_t) -> io::Result<OwnedFd>,
) -> String {
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded_with(command, LIMIT, KEPT, now, open)
    }))
    .expect_err("the run is refused");
    payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message")
        .clone()
}

fn restarted(case: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.args(["--exact", case, "--nocapture", "--test-threads", "1"]);
    command
}

/// `alone` returns `true` in a test executable that claims the start `at` names: the one case of
/// that process. In any other process it starts this executable again for `case` within
/// [`WINDOW`], fails unless that run passes and claims its start, and returns `false`. A case
/// runs its body behind `alone` so that no other test thread forks while the body's child holds
/// its pipes.
fn alone(case: &str, at: &str) -> bool {
    alone_as(case, at, |_| ())
}

/// `alone_as` is [`alone`] with `prepare` called on the command that starts this executable
/// again, ahead of its start.
fn alone_as(case: &str, at: &str, prepare: impl FnOnce(&mut Command)) -> bool {
    if started_again(at).is_some() {
        return true;
    }
    let mut command = restarted(case);
    prepare(&mut command);
    let start = Start::of(&mut command, at);
    let output = bounded(command, WINDOW);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    assert!(start.taken(), "{shown}");
    false
}

/// `waited_for` returns the first read of `path` that gives UTF-8 text ending in a line feed. After
/// any other read, it returns `None` if elapsed time exceeds [`SEEN`]; otherwise it sleeps for 5 ms
/// before retrying.
fn waited_for(path: &Path) -> Option<String> {
    let begun = Instant::now();
    loop {
        if let Some(text) = fs::read_to_string(path)
            .ok()
            .filter(|text| text.ends_with('\n'))
        {
            return Some(text);
        }
        if begun.elapsed() > SEEN {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn id_in(text: &str) -> libc::pid_t {
    text.trim().parse().expect("a process id")
}

/// `marks_its_start` makes the child that `command` starts create the file `marker` between fork
/// and exec, so the file stands once `spawn` has returned for a child that started.
pub(super) fn marks_its_start(command: &mut Command, marker: &Path) {
    let name = CString::new(marker.as_os_str().as_bytes()).expect("a path holds no NUL");
    // SAFETY: Between fork and exec, the closure uses the system calls `open` and `close`, which
    // are async-signal-safe. `open` reads the closure's owned path; `close` takes the returned
    // descriptor.
    unsafe {
        command.pre_exec(move || {
            let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC;
            let made = libc::open(name.as_ptr(), flags, 0o600);
            if made == -1 {
                return Err(io::Error::last_os_error());
            }
            libc::close(made);
            Ok(())
        });
    }
}

/// `Watched` holds a pidfd, which polls as readable once the process it was opened for has ended.
struct Watched(OwnedFd);

impl Watched {
    /// The value `pidfd_open` returns is owned once `/proc` shows it as a pidfd of the process
    /// that holds `id`.
    fn of(id: libc::pid_t) -> Self {
        Self(watch(id).unwrap_or_else(|error| panic!("pidfd_open({id}): {error}")))
    }

    /// `ended_within` polls the pidfd until it is readable or `limit` has passed since the call,
    /// and polls again with the time left where a signal interrupts a poll.
    fn ended_within(&self, limit: Duration) -> bool {
        let begun = Instant::now();
        loop {
            let mut polled = libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let left = limit.saturating_sub(begun.elapsed());
            let wait = libc::c_int::try_from(left.as_millis()).expect("a wait fits");
            // SAFETY: `polled` is one initialized record that outlives the call.
            let ready = unsafe { libc::poll(&raw mut polled, 1, wait) };
            if ready != -1 {
                return ready == 1;
            }
            let error = io::Error::last_os_error();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted, "poll: {error}");
        }
    }

    /// `ended_early` returns `true` where the process ends within 30 s of the call and less than
    /// [`SLEEPS`] seconds after `begun`, an instant from before the process started.
    fn ended_early(&self, begun: Instant) -> bool {
        self.ended_within(Duration::from_secs(30)) && begun.elapsed().as_secs() < SLEEPS
    }

    /// `reaped` returns `true` where a look through the pidfd reads that the process is no
    /// child of this process that a wait can still report.
    fn reaped(&self) -> bool {
        let watched = libc::id_t::try_from(self.0.as_raw_fd()).expect("a descriptor is positive");
        // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_PIDFD, watched, &raw mut info, options)
        };
        waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }

    /// `kill` sends `SIGKILL` to the process the pidfd was opened for.
    fn kill(&self) {
        let sent = rustix::process::pidfd_send_signal(&self.0, rustix::process::Signal::KILL);
        assert_eq!(sent, Ok(()), "pidfd_send_signal");
    }
}

/// `peeked` polls the child `id` of this process every 5 ms for up to [`SEEN`] and returns the
/// `si_code` of its first report of an end or a stop. `WNOWAIT` keeps the report for the child's
/// next waiter.
fn peeked(id: libc::pid_t) -> Option<libc::c_int> {
    let child = libc::id_t::try_from(id).expect("a process id is positive");
    let options = libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT | libc::WNOHANG;
    let begun = Instant::now();
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills, and
        // `si_pid` reads the field that `waitid` sets to 0 where it has no report.
        let (waited, reported, code) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let waited = libc::waitid(libc::P_PID, child, &raw mut info, options);
            (waited, info.si_pid(), info.si_code)
        };
        if waited == 0 && reported != 0 {
            return Some(code);
        }
        let interrupted = io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
        if (waited == -1 && !interrupted) || begun.elapsed() > SEEN {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_limit_counts_from_a_reading_ahead_of_the_start() {
    let scratch = Removed::new("ahead");
    let marker = scratch.0.join("started");
    let mut command = Command::new("/bin/true");
    marks_its_start(&mut command, &marker);
    let started = RefCell::new(Vec::new());
    let now = clock(|_| {
        started.borrow_mut().push(marker.exists());
        marker.exists()
    });
    let message = refused(command, &now);
    let started = started.take();
    assert_eq!(
        started.first(),
        Some(&false),
        "the first reading comes ahead of the start: {started:?}"
    );
    assert!(
        started.len() > 1 && started[1..].iter().all(|&seen| seen),
        "each later reading follows the start: {started:?}"
    );
    assert!(message.contains(" ran past 60s; "), "{message}");
}

#[test]
fn a_limit_that_the_clock_cannot_represent_starts_no_child() {
    let scratch = Removed::new("unrepresentable");
    let marker = scratch.0.join("started");
    let mut command = Command::new("/bin/true");
    marks_its_start(&mut command, &marker);
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded(command, Duration::MAX)
    }))
    .expect_err("the run is refused");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.contains(" is not started: the clock cannot represent a deadline "),
        "{message}"
    );
    assert!(!marker.exists(), "no child started");
}

/// The child writes `KEPT + 1` bytes across stdout and stderr to exercise `bounded`'s combined
/// output limit.
#[test]
fn a_child_that_writes_past_the_kept_bytes_is_killed_and_named() {
    let (out, err) = (KEPT / 2, KEPT - KEPT / 2 + 1);
    let script =
        format!("head -c {out} /dev/zero; head -c {err} /dev/zero >&2; exec sleep {SLEEPS}");
    assert_eq!(KEPT, 268_435_456);
    let said = format!(" wrote more than 268435456 bytes; {KILLED}");
    let started = |mut command: Command| {
        super::waitable().expect("SIGCHLD keeps a child's status");
        command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        bounded_started(command.spawn().expect("the shell starts"), LIMIT)
    };
    let runs: [(&str, &dyn Fn(Command) -> std::process::Output); 2] = [
        ("bounded", &|command| bounded(command, LIMIT)),
        ("bounded_started", &started),
    ];
    for (entry, run) in runs {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &script]);
        let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(command)))
            .expect_err("the run is refused");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        assert!(message.ends_with(&said), "{entry}: {message}");
    }
}

#[test]
fn a_process_descriptor_of_no_positive_id_is_refused_as_invalid() {
    for id in [0, -1, libc::pid_t::MIN] {
        let refused = watch(id).err().map(|error| error.kind());
        assert_eq!(refused, Some(io::ErrorKind::InvalidInput), "{id}");
    }
}

/// With 8192-byte reads, `HELD` spans 12 full reads and a final 1696 bytes.
const HELD: usize = 100_000;

/// The child sleeps after writing past [`HELD`] so the test can distinguish limit enforcement
/// from normal exit.
#[test]
fn a_run_returns_output_at_the_limit_and_ends_one_byte_past_it_on_either_stream() {
    let run = |out: usize, err: usize, first: char, then: &str| {
        let mut writes = [
            format!("head -c {out} /dev/zero | tr '\\0' o"),
            format!("head -c {err} /dev/zero | tr '\\0' e >&2"),
        ];
        if first == 'e' {
            writes.reverse();
        }
        let script = format!("{}{then}", writes.join("; "));
        let mut command = Command::new("/bin/sh");
        command.args(["-c", &script]);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bounded_with(command, LIMIT, HELD, &Instant::now, &watch)
        }))
    };
    let fits = [
        (60_000, HELD - 60_000, 'o'),
        (60_000, HELD - 60_000, 'e'),
        (HELD, 0, 'o'),
        (0, HELD, 'e'),
    ];
    for (out, err, first) in fits {
        let output = run(out, err, first, "").unwrap_or_else(|_| panic!("{out} {err} {first}"));
        assert!(output.status.success(), "{out} {err} {first}");
        assert!(
            output.stdout == vec![b'o'; out],
            "{out} {err} {first}: stdout"
        );
        assert!(
            output.stderr == vec![b'e'; err],
            "{out} {err} {first}: stderr"
        );
    }
    let sleeps = format!("; exec sleep {SLEEPS}");
    let past = [
        (60_000, HELD - 59_999, 'o'),
        (60_001, HELD - 60_000, 'e'),
        (HELD + 1, 0, 'o'),
        (0, HELD + 1, 'e'),
    ];
    for (out, err, first) in past {
        let payload = run(out, err, first, &sleeps).expect_err("the run is refused");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        assert!(
            message.ends_with(&format!(" wrote more than {HELD} bytes; {KILLED}")),
            "{out} {err} {first}: {message}"
        );
    }
}

#[test]
fn a_read_past_the_room_appends_nothing_and_a_reservation_stops_at_the_limit() {
    let (reader, mut writer) = io::pipe().expect("a pipe is made");
    nonblocking(&reader).expect("the flag is set");
    let flags = rustix::fs::fcntl_getfl(&reader).expect("the flags read");
    assert!(flags.contains(rustix::fs::OFlags::NONBLOCK), "{flags:?}");
    let mut stream = Some(reader);
    let mut read = |written: &[u8], bytes: &mut Vec<u8>, most: usize| {
        writer.write_all(written).expect("the bytes are written");
        let fits = read_once(&mut stream, bytes, most).expect("the pipe reads");
        assert!(stream.is_some(), "the pipe stands open");
        fits
    };
    let mut bytes = Vec::new();
    assert!(!read(&[7; 10], &mut bytes, 4), "five of ten bytes pass 4");
    assert_eq!((bytes.len(), bytes.capacity()), (0, 0));
    assert!(read(&[], &mut bytes, 5), "the five bytes left fill 5");
    assert_eq!((bytes.as_slice(), bytes.capacity()), (&[7; 5][..], 5));
    assert!(
        read(&[], &mut bytes, 5),
        "an empty pipe reads as no progress"
    );
    assert!(!read(&[8], &mut bytes, 5), "one byte passes a full 5");
    assert!(!read(&[8], &mut bytes, 3), "one byte passes 3 below 5 held");
    assert_eq!((bytes.as_slice(), bytes.capacity()), (&[7; 5][..], 5));
    let mut bytes = Vec::with_capacity(6000);
    bytes.resize(6000, 1);
    assert!(read(&[2; 100], &mut bytes, 1 << 20));
    assert_eq!((bytes.len(), bytes.capacity()), (6100, 12_000), "doubled");
    let mut bytes = Vec::with_capacity(6000);
    bytes.resize(6000, 1);
    assert!(read(&[2; 100], &mut bytes, 6150));
    assert_eq!((bytes.len(), bytes.capacity()), (6100, 6150), "capped");
    assert!(
        !read(&[2; 100], &mut bytes, 6150),
        "51 of 100 bytes pass 6150"
    );
    assert_eq!((bytes.len(), bytes.capacity()), (6100, 6150));
}

#[test]
fn a_child_that_outlasts_a_real_limit_is_killed_and_named() {
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(SLEEPS.to_string());
    let limit = Duration::from_millis(200);
    let begun = Instant::now();
    let payload =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bounded(command, limit)))
            .expect_err("the sleeper outlasts the limit");
    let lasted = begun.elapsed();
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.ends_with(&format!(" ran past 200ms; {KILLED}")),
        "{message}"
    );
    assert!(lasted >= limit && lasted.as_secs() < SLEEPS, "{lasted:?}");
}

/// The background sleeper shares the shell's process group and inherits its redirected stdout
/// and stderr.
const WAITS: &str = "exec > /dev/null 2>&1; /usr/bin/sleep \"$3\" & echo \"$$ $!\" > \"$1\"; n=0; \
    while [ ! -e \"$2\" ] && [ $n -lt 6000 ]; do /usr/bin/sleep 0.01; n=$((n+1)); done";

const LATE: &str = "restart::limits::a_child_first_seen_ended_past_the_limit_is_refused";
const LATE_AT: &str = "KESTRIKE_TOOLS_LATE";

#[test]
fn a_child_first_seen_ended_past_the_limit_is_refused() {
    if !alone(LATE, LATE_AT) {
        return;
    }
    let scratch = Removed::new("late");
    let (ids, release) = (scratch.0.join("ids"), scratch.0.join("release"));
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", WAITS, "sh"])
        .args([&ids, &release])
        .arg(SLEEPS.to_string());
    let member = RefCell::new(None);
    let ended = Cell::new(None);
    let begun = Instant::now();
    // The shell closes both streams ahead of writing its ids, so the turn behind the first later
    // reading reads both streams ended and looks at a child that runs. The child ends inside the
    // second later reading, which is early, and the look behind it first sees the child ended.
    let now = clock(|index| {
        if index == 2
            && let Some(written) = waited_for(&ids)
        {
            let (leader, id) = written.trim().split_once(' ').expect("two ids");
            let watched = Watched::of(id_in(id));
            let ran = !watched.ended_within(Duration::ZERO);
            member.replace(Some((watched, ran)));
            fs::File::create_new(&release).expect("the release is made");
            ended.set(peeked(id_in(leader)));
        }
        index > 2 || (index > 0 && waited_for(&ids).is_none())
    });
    let message = refused(command, &now);
    assert_eq!(
        ended.get(),
        Some(libc::CLD_EXITED),
        "the child had ended at the reading ahead of the late one"
    );
    let killed = "its group got SIGKILL, and the child was reaped: exit status: 0";
    assert!(
        message.ends_with(&format!(" ran past 60s; {killed}")),
        "{message}"
    );
    let (watched, ran) = member.take().expect("the shell wrote both ids");
    assert!(ran, "the sleeper ran at the reading ahead of the late one");
    assert!(
        watched.ended_early(begun),
        "the sleeper of the refused child's group ends"
    );
}

#[test]
fn a_child_past_its_limit_is_killed_with_its_group_and_named() {
    let scratch = Removed::new("group");
    let ids = scratch.0.join("ids");
    let mut command = Command::new("/bin/sh");
    command
        .args([
            "-c",
            "/usr/bin/sleep \"$2\" & echo \"$$ $!\" > \"$1\"; wait",
        ])
        .arg("sh")
        .arg(&ids)
        .arg(SLEEPS.to_string());
    let member = RefCell::new(None);
    let begun = Instant::now();
    let now = clock(|index| {
        if index > 0
            && member.borrow().is_none()
            && let Some(written) = waited_for(&ids)
        {
            let (leader, id) = written.trim().split_once(' ').expect("two ids");
            let watched = Watched::of(id_in(id));
            // SAFETY: `getpgid` takes a process id and touches no memory.
            let group = unsafe { libc::getpgid(id_in(id)) };
            let ran = !watched.ended_within(Duration::ZERO);
            member.replace(Some((watched, group == id_in(leader), ran)));
        }
        index > 0
    });
    let message = refused(command, &now);
    assert!(message.starts_with("\"/bin/sh\" \"-c\""), "{message}");
    assert!(
        message.ends_with(&format!(" ran past 60s; {KILLED}")),
        "{message}"
    );
    let (watched, grouped, ran) = member.take().expect("the shell wrote both ids");
    assert!(
        grouped,
        "the sleeper stood in the child's group at the stop"
    );
    assert!(ran, "the sleeper ran at the reading ahead of the stop");
    assert!(
        watched.ended_early(begun),
        "the sleeper of the killed group ends"
    );
}

/// The holder ignores SIGPIPE and attempts to write `x` plus a newline to each stream per round.
/// It sleeps 10 ms between rounds. It records `released` once both writes fail in one round, and
/// `held` with each stream's state after 3000 rounds.
const HOLDS: &str = "trap '' PIPE; echo started > \"$1/started\"; n=0; \
    while [ $n -lt 3000 ]; do out=open; err=open; \
    echo x 2>/dev/null || out=closed; echo x >&2 2>/dev/null || err=closed; \
    if [ $out$err = closedclosed ]; then echo released > \"$1/outcome\"; exit 0; fi; \
    n=$((n+1)); /usr/bin/sleep 0.01; done; echo \"held $out $err\" > \"$1/outcome\"";

#[test]
fn a_run_past_its_limit_closes_both_streams() {
    let scratch = Removed::new("streams");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "/usr/bin/setsid /bin/sh -c \"$1\" sh \"$2\" & wait"])
        .args(["sh", HOLDS])
        .arg(&scratch.0);
    let started = scratch.0.join("started");
    let stood = Cell::new(false);
    let now = clock(|index| {
        if index > 0 && !stood.get() {
            stood.set(waited_for(&started).is_some());
        }
        index > 0
    });
    let message = refused(command, &now);
    assert!(
        stood.get(),
        "the holder stood with both streams at the stop"
    );
    assert!(
        message.ends_with(&format!(" ran past 60s; {KILLED}")),
        "{message}"
    );
    let outcome = waited_for(&scratch.0.join("outcome"));
    assert_eq!(
        outcome.as_deref(),
        Some("released\n"),
        "a holder outside the killed group meets two closed pipes"
    );
}

const TRACED: &str = "restart::limits::a_traced_stop_is_no_end_of_the_child";
const TRACED_AT: &str = "KESTRIKE_TOOLS_TRACED";
const TRACED_ALONE: &str = "KESTRIKE_TOOLS_TRACED_ALONE";

/// `traced_role` makes this process's parent its tracer and replaces the process with a sleeper
/// whose two streams are the null device. The `execve` of a traced process stops it with SIGTRAP,
/// which the role's thread unblocks first.
fn traced_role(place: &Path) {
    let id = format!("{}\n", std::process::id());
    fs::write(place.join("id"), id).expect("the id is written");
    trace_me();
    let mut held = Command::new("/usr/bin/sleep");
    held.arg("30").stdout(Stdio::null()).stderr(Stdio::null());
    panic!("the role is replaced: {}", held.exec());
}

#[test]
fn a_traced_stop_is_no_end_of_the_child() {
    if let Some(place) = started_again(TRACED_AT) {
        traced_role(&place);
    }
    if !alone(TRACED, TRACED_ALONE) {
        return;
    }
    let mut command = restarted(TRACED);
    let start = Start::of(&mut command, TRACED_AT);
    let id = start.place().join("id");
    let seen = Cell::new(None);
    let now = late_after(&seen, 1, || peeked(id_in(&waited_for(&id)?)));
    let open = || {
        let listed = fs::read_dir("/proc/self/fd").expect("the descriptors list");
        let listed: io::Result<Vec<_>> = listed.collect();
        listed.expect("each descriptor lists").len()
    };
    let before = open();
    let message = refused(command, &now);
    assert_eq!(open(), before, "the refused run closed its descriptors");
    assert_eq!(
        seen.get(),
        Some(libc::CLD_TRAPPED),
        "the child stood stopped under trace at the reading ahead of the late one"
    );
    assert!(
        message.ends_with(&format!(" ran past 60s; {KILLED}")),
        "{message}"
    );
    assert!(start.taken(), "{message}");
}

const ORPHAN: &str = "restart::limits::a_child_gets_sigkill_when_its_starter_ends";
const ORPHAN_AT: &str = "KESTRIKE_TOOLS_ORPHAN";

/// The role's process exits while its sleeper runs, and the watcher of the role then sends the
/// sleeper `SIGKILL`. The role exits once the case has seen the sleeper and the role's clock has
/// given its first reading behind the start: `bounded_by` takes that reading once the handoff to
/// the watcher has returned, so the watcher holds the sleeper at the exit. The
/// sleeper ignores every signal it can ignore, so SIGKILL alone ends it ahead of its own end.
/// `env` sets the ignored signal dispositions before the shell publishes its PID. The case
/// rejects a `bounded` that hands the watcher no descriptor of its child: that sleeper runs on
/// behind the role.
#[test]
fn a_child_gets_sigkill_when_its_starter_ends() {
    if let Some(place) = started_again(ORPHAN_AT) {
        let seen = place.join("seen");
        let (reads, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let seen = waited_for(&seen);
            let handed = seen.is_some() && read.recv().is_ok();
            std::process::exit(if handed { 0 } else { 3 });
        });
        let sleeps = "echo $$ > \"$1\" && exec /usr/bin/sleep \"$2\"";
        let mut sleeper = Command::new("/usr/bin/env");
        sleeper
            .args(["--ignore-signal", "/bin/sh", "-c", sleeps, "sh"])
            .arg(place.join("id"))
            .arg(SLEEPS.to_string());
        let readings = Cell::new(0);
        let now = || {
            if readings.replace(readings.get() + 1) == 1 {
                reads.send(()).expect("the exit waits for the reading");
            }
            Instant::now()
        };
        let output = bounded_by(sleeper, AHEAD, &now);
        panic!("the sleeper ended: {output:?}");
    }
    let mut command = restarted(ORPHAN);
    let start = Start::of(&mut command, ORPHAN_AT);
    let (id, seen) = (start.place().join("id"), start.place().join("seen"));
    let sleeper = RefCell::new(None);
    let begun = Instant::now();
    let now = clock(|index| {
        if index > 0
            && sleeper.borrow().is_none()
            && let Some(written) = waited_for(&id)
        {
            let watched = Watched::of(id_in(&written));
            let ran = !watched.ended_within(Duration::ZERO);
            sleeper.replace(Some((watched, ran)));
            fs::write(&seen, "seen\n").expect("the mark is written");
        }
        begun.elapsed() > SEEN
    });
    let output = bounded_by(command, LIMIT, &now);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(start.taken(), "{output:?}");
    let (watched, ran) = sleeper.take().expect("the sleeper wrote its id");
    assert!(ran, "the sleeper ran while the role stood");
    assert!(
        watched.ended_early(begun),
        "the sleeper ends with the process that started it"
    );
}

const UNFORKED: &str =
    "restart::limits::a_bounded_start_forks_this_process_as_a_start_with_no_hook_does";
const UNFORKED_AT: &str = "KESTRIKE_TOOLS_UNFORKED";

/// A bounded start adds to the executable's count of forks what a start with no hook adds, where
/// a start behind an empty hook adds one. The case runs in a process of its own, where no other
/// thread forks. It rejects a `bounded` that registers a `pre_exec` hook on its command.
#[cfg(target_env = "gnu")]
#[test]
fn a_bounded_start_forks_this_process_as_a_start_with_no_hook_does() {
    if !alone(UNFORKED, UNFORKED_AT) {
        return;
    }
    let forks = |start: &mut dyn FnMut()| {
        let before = crate::FORKS.load(std::sync::atomic::Ordering::Relaxed);
        start();
        crate::FORKS.load(std::sync::atomic::Ordering::Relaxed) - before
    };
    let (mut plain, mut hooked) = (Command::new("/bin/true"), Command::new("/bin/true"));
    // SAFETY: the hook runs nothing in the child.
    unsafe { hooked.pre_exec(|| Ok(())) };
    let unhooked = forks(&mut || assert!(plain.status().unwrap().success()));
    let behind = forks(&mut || assert!(hooked.status().unwrap().success()));
    let started = forks(&mut || {
        let output = bounded(Command::new("/bin/true"), LIMIT);
        assert!(output.status.success(), "{output:?}");
    });
    assert_eq!((behind, started), (1, unhooked));
}

const UNWATCHED: &str =
    "restart::limits::a_start_in_a_process_that_holds_no_watcher_is_refused_and_its_child_stopped";
const UNWATCHED_AT: &str = "KESTRIKE_TOOLS_UNWATCHED";

/// In a process that holds no socket of a watcher, `bounded` stops the child it started and
/// returns no output. The case runs in a process of its own and takes the socket away for its
/// one start. It rejects a `bounded` that runs on with a child that no watcher holds.
#[test]
fn a_start_in_a_process_that_holds_no_watcher_is_refused_and_its_child_stopped() {
    use std::sync::atomic::Ordering;

    use super::watched::REPORT;

    if !alone(UNWATCHED, UNWATCHED_AT) {
        return;
    }
    let report = REPORT.swap(-1, Ordering::SeqCst);
    assert!(
        report >= 0,
        "premise: a watcher answered at the start of this process"
    );
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(SLEEPS.to_string());
    let begun = Instant::now();
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bounded(command, LIMIT)));
    let lasted = begun.elapsed();
    REPORT.store(report, Ordering::SeqCst);
    let payload = ended.expect_err("the run is refused");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    let said = format!(
        " is not supervised: its process descriptor gave no watcher answered at the start of \
         this process, so the watcher answered for no descriptor of the child; {KILLED}"
    );
    assert!(message.ends_with(&said), "{message}");
    assert!(lasted < LIMIT / 2, "the refused run ended in {lasted:?}");
}

const FULL: &str = "restart::limits::\
    a_start_whose_record_the_watcher_cannot_take_is_refused_and_its_child_stopped";
const FULL_AT: &str = "KESTRIKE_TOOLS_FULL";

/// The limit of open files, soft and hard, under which the process of the case below starts.
/// Its watcher starts under the same limit and can raise none above it.
const OPEN: libc::rlim_t = 32;

/// A start whose record the watcher cannot take returns no output, and its child has ended when
/// the start returns. The case runs in a process of its own that starts under a limit of
/// [`OPEN`] open files, so its watcher, which starts ahead of `main` and holds descriptors of
/// its own, can hold fewer than [`OPEN`] process descriptors. The process passes the watcher
/// one sleeper after another until a handoff fails, [`OPEN`] sleepers at the most, and the
/// watcher's table is full from then on. A `bounded` start is then refused with the watcher's
/// refusal, and a descriptor that the case opened on that start's child reads the child ended
/// and reaped at the start's return. The case rejects a handoff that returns `Ok` for a record
/// the watcher refused, whose child no watcher holds; a handoff that reads the refusal as the
/// silence of a watcher that gave no answer inside its bound; and a start that runs on with a
/// child that no watcher holds.
#[test]
fn a_start_whose_record_the_watcher_cannot_take_is_refused_and_its_child_stopped() {
    let limited = |role: &mut Command| {
        let limit = libc::rlimit {
            rlim_cur: OPEN,
            rlim_max: OPEN,
        };
        // SAFETY: between fork and exec the hook calls `setrlimit` alone, which is
        // async-signal-safe and reads the limit that the closure owns.
        unsafe {
            role.pre_exec(
                move || match libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) {
                    0 => Ok(()),
                    _ => Err(io::Error::last_os_error()),
                },
            );
        }
    };
    if !alone_as(FULL, FULL_AT, limited) {
        return;
    }
    let mut found = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes this process's limits into the local `found`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut found) };
    assert_eq!(
        (read, found.rlim_cur, found.rlim_max),
        (0, OPEN, OPEN),
        "premise: this process started under the case's limit of open files"
    );
    let most = usize::try_from(OPEN).expect("a count of files fits");
    let mut sleepers = Vec::new();
    let mut refusal = None;
    while refusal.is_none() && sleepers.len() < most {
        let sleeper = Decoy::start();
        let pin = watch(sleeper.id()).expect("premise: a sleeper's process descriptor opens");
        refusal = super::passed(&pin).err();
        sleepers.push(sleeper);
    }
    let refusal = refusal.unwrap_or_else(|| {
        panic!(
            "`passed` returned `Ok` for each of {most} children, and a watcher under a limit \
             of {most} open files holds fewer process descriptors than that: a child is held \
             by nobody"
        )
    });
    assert_eq!(
        (refusal.kind(), refusal.to_string().as_str()),
        (
            io::ErrorKind::Other,
            "the watcher took no descriptor from the record"
        ),
        "the handoff to a watcher whose table is full"
    );
    let child = RefCell::new(None);
    let open = |id| {
        child.replace(Some(Watched::of(id)));
        watch(id)
    };
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(SLEEPS.to_string());
    let message = refused_through(command, &Instant::now, &open);
    let watched = child.take().expect("the run opened its child's descriptor");
    let stopped = watched.ended_within(Duration::ZERO) && watched.reaped();
    drop(sleepers);
    assert!(
        stopped,
        "the child of the refused start stood ended and reaped at the start's return"
    );
    let said = format!(
        " is not supervised: its process descriptor gave {refusal}, so the watcher answered \
         for no descriptor of the child; {KILLED}"
    );
    assert!(message.ends_with(&said), "{message}");
}

const ADOPTED: &str =
    "restart::limits::a_subreaper_reaps_the_ended_watchers_it_adopted_and_no_other_child";
const ADOPTED_AT: &str = "KESTRIKE_TOOLS_ADOPTED";
const ADOPTED_ROLE: &str = "KESTRIKE_TOOLS_ADOPTED_ROLE";

/// `ended_watchers` counts the children of this process's first thread that have ended under
/// the watcher's name and stand unreaped, or returns `None` where the kernel lists no children
/// of a thread.
fn ended_watchers() -> Option<usize> {
    let own = std::process::id();
    let children = fs::read_to_string(format!("/proc/{own}/task/{own}/children")).ok()?;
    let ended = format!(
        "({}) Z ",
        super::watched::NAME.to_str().expect("a name of ASCII")
    );
    let count = children
        .split_ascii_whitespace()
        .filter(|child| {
            fs::read_to_string(format!("/proc/{child}/stat"))
                .is_ok_and(|record| record.contains(&ended))
        })
        .count();
    Some(count)
}

/// A test process that marked itself a subreaper adopts the watcher of each test executable it
/// starts again, and `swept` takes the status of each such watcher that has ended and of no
/// other child. The case runs in a process of its own. It starts three roles, which return at
/// once, and a shell that leaves it one further orphan, a sleeper that ends under its own name.
/// It rejects a process that leaves the watchers it adopted as zombies, and a turn that takes the
/// status of another child that has ended.
#[test]
fn a_subreaper_reaps_the_ended_watchers_it_adopted_and_no_other_child() {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

    if started_again(ADOPTED_ROLE).is_some() {
        return;
    }
    if !alone(ADOPTED, ADOPTED_AT) {
        return;
    }
    if ended_watchers().is_none() {
        eprintln!("skipped: the kernel lists no children of a thread");
        return;
    }
    crate::pre_push_checks::push::subreaper();
    for _ in 0..3 {
        let mut role = restarted(ADOPTED);
        let start = Start::of(&mut role, ADOPTED_ROLE);
        let output = bounded(role, LIMIT);
        assert!(output.status.success(), "{output:?}");
        assert!(start.taken(), "{output:?}");
    }
    let shell = Command::new("/bin/sh")
        .args(["-c", "/usr/bin/sleep 0.2 > /dev/null 2>&1 & echo $!"])
        .output()
        .expect("the shell starts");
    let orphan = id_in(&String::from_utf8_lossy(&shell.stdout));
    let ended = || {
        fs::read_to_string(format!("/proc/{orphan}/stat"))
            .is_ok_and(|record| record.contains("(sleep) Z "))
    };
    let begun = Instant::now();
    while !(ended_watchers() == Some(3) && ended()) && begun.elapsed() < SEEN {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        ended(),
        "premise: the sleeper ended as a child of this process"
    );
    assert_eq!(
        ended_watchers(),
        Some(3),
        "premise: the watchers of the three roles ended as children of this process"
    );
    assert_eq!(super::watched::swept(), 3);
    assert_eq!(ended_watchers(), Some(0));
    let sleeper = Pid::from_raw(orphan).expect("a process id is positive");
    let taken = waitid(
        WaitId::Pid(sleeper),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG,
    );
    assert!(
        matches!(taken, Ok(Some(_))),
        "the sleeper's status stood for its own wait: {taken:?}"
    );
}

const LOST: &str = "restart::limits::a_child_that_another_wait_reaped_gets_no_signal";
const LOST_AT: &str = "KESTRIKE_TOOLS_LOST";

const UNSENT: &str =
    "no signal was sent, and the wait for the child failed: No child processes (os error 10)";

/// `reaped` reads the child PID from the file at `id` and returns what [`reaped_of`] gives for
/// that child, or `None` where the file gives no PID within [`SEEN`].
fn reaped(id: &Path) -> Option<libc::c_int> {
    reaped_of(id_in(waited_for(id)?.split_ascii_whitespace().next()?))
}

/// `reaped_of` polls `waitpid` for `child`, sleeping 5 ms between attempts, and returns the wait
/// status of the child's exit or death by a signal. Otherwise it returns `None` when elapsed time
/// exceeds [`SEEN`] or the wait fails with an error other than an interruption.
fn reaped_of(child: libc::pid_t) -> Option<libc::c_int> {
    let begun = Instant::now();
    loop {
        let mut report = 0;
        // SAFETY: `waitpid` writes the report into a local of this frame, and `child` names a
        // child of this process.
        let waited = unsafe { libc::waitpid(child, &raw mut report, libc::WNOHANG) };
        if waited == child && (libc::WIFEXITED(report) || libc::WIFSIGNALED(report)) {
            return Some(report);
        }
        let interrupted = io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
        if (waited == -1 && !interrupted) || begun.elapsed() > SEEN {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_child_that_another_wait_reaped_gets_no_signal() {
    if !alone(LOST, LOST_AT) {
        return;
    }
    for seen_ended in [false, true] {
        lost(seen_ended);
    }
}

/// The clock reaps the child at an early reading. Where `seen_ended` is `false`, the child runs
/// at the look ahead of that reading, so the next look's `waitid` meets the reaped child. Where
/// it is `true`, that look found the child ended, so the consuming `waitid` of `Held::reap`
/// meets it. The group's sleeper writes to the null device and outlives the refusal.
fn lost(seen_ended: bool) {
    let scratch = Removed::new("lost");
    let (ids, release) = (scratch.0.join("ids"), scratch.0.join("release"));
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", WAITS, "sh"])
        .args([&ids, &release])
        .arg(SLEEPS.to_string());
    let (member, ended) = (RefCell::new(None), Cell::new(None));
    let reaps = 1 + usize::from(seen_ended);
    let now = clock(|index| {
        if index == 1
            && let Some(written) = waited_for(&ids)
        {
            let (leader, id) = written.trim().split_once(' ').expect("two ids");
            member.replace(Some(Watched::of(id_in(id))));
            fs::File::create_new(&release).expect("the release is made");
            assert!(!seen_ended || peeked(id_in(leader)) == Some(libc::CLD_EXITED));
        }
        if index == reaps {
            ended.set(reaped(&ids));
        }
        index > reaps + 1
    });
    let message = refused(command, &now);
    let watched = member.take().expect("the shell wrote both ids");
    let stands = !watched.ended_within(SETTLE);
    if stands {
        watched.kill();
    }
    assert_eq!(ended.get(), Some(0), "the clock reaped the child");
    assert!(
        message.ends_with(&format!(" was not waited for; {UNSENT}")),
        "{message}"
    );
    assert!(stands, "the sleeper of the reaped child's group runs on");
}

#[test]
fn a_child_reaped_at_the_late_reading_gets_no_signal() {
    let scratch = Removed::new("reaped-late");
    let id = scratch.0.join("id");
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "echo $$ > \"$1\"", "sh"]).arg(&id);
    let ended = Cell::new(None);
    let now = clock(|index| {
        if index > 0 && ended.get().is_none() {
            ended.set(reaped(&id));
        }
        index > 0
    });
    let message = refused(command, &now);
    assert_eq!(ended.get(), Some(0), "the clock reaped the child");
    assert!(
        message.ends_with(&format!(" ran past 60s; {UNSENT}")),
        "{message}"
    );
}

/// The sleeper keeps both streams open in the child's group after the clock reaps the child, so
/// a `SIGKILL` to that group would kill the sleeper.
#[test]
fn a_reaped_child_whose_stream_stands_open_gets_no_signal() {
    let scratch = Removed::new("reaped-open");
    let ids = scratch.0.join("ids");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "/usr/bin/sleep \"$2\" & echo \"$$ $!\" > \"$1\""])
        .arg("sh")
        .arg(&ids)
        .arg(SLEEPS.to_string());
    let member = RefCell::new(None);
    let ended = Cell::new(None);
    let now = late_after(&ended, 0, || {
        let written = waited_for(&ids)?;
        let (_, id) = written.trim().split_once(' ').expect("two ids");
        member.replace(Some(Watched::of(id_in(id))));
        reaped(&ids)
    });
    let message = refused(command, &now);
    let watched = member.take().expect("the shell wrote both ids");
    let stands = !watched.ended_within(SETTLE);
    if stands {
        watched.kill();
    }
    assert_eq!(ended.get(), Some(0), "the clock reaped the child");
    assert!(
        message.ends_with(&format!(" ran past 60s; {UNSENT}")),
        "{message}"
    );
    assert!(stands, "the sleeper of the reaped child's group runs on");
    assert!(
        watched.ended_within(Duration::from_secs(30)),
        "the case ends the sleeper"
    );
}

/// The clock panics at its first reading behind the start, so dropping the `Held` runs the stop.
/// In both rows the child has exited at that reading. Where the clock reaped the child first, the
/// sleeper of the child's group runs on; where it did not, the group's `SIGKILL` ends the sleeper.
#[test]
fn a_clock_that_unwinds_ends_the_group_of_an_unreaped_child_alone() {
    for reaps in [true, false] {
        let scratch = Removed::new("unwound");
        let ids = scratch.0.join("ids");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "/usr/bin/sleep \"$2\" & echo \"$$ $!\" > \"$1\""])
            .arg("sh")
            .arg(&ids)
            .arg(SLEEPS.to_string());
        let (member, seen) = (RefCell::new(None), Cell::new(None));
        let now = clock(|index| {
            if index > 0 {
                let written = waited_for(&ids).expect("the shell wrote both ids");
                let (leader, id) = written.trim().split_once(' ').expect("two ids");
                member.replace(Some(Watched::of(id_in(id))));
                let exited = peeked(id_in(leader));
                seen.set(Some((exited, reaps.then(|| reaped(&ids)))));
                panic!("the clock unwinds");
            }
            false
        });
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bounded_by(command, LIMIT, &now)
        }));
        let watched = member.take().expect("the clock watched the sleeper");
        let ended = watched.ended_within(if reaps {
            SETTLE
        } else {
            Duration::from_secs(30)
        });
        if !ended {
            watched.kill();
        }
        let payload = unwound.expect_err("the clock's panic leaves the run");
        assert_eq!(payload.downcast_ref::<&str>(), Some(&"the clock unwinds"));
        let stood = (Some(libc::CLD_EXITED), reaps.then_some(Some(0)));
        assert_eq!(seen.get(), Some(stood), "the child's state at the panic");
        assert_eq!(
            ended, !reaps,
            "the sleeper ends with an unreaped child alone"
        );
    }
}

/// Each row hands the run the pidfd of a decoy that leads a group of its own. A decoy that runs
/// gets the child's `SIGKILL` and the stop's reap, and the run's child, which its group's signal
/// ended, stands unreaped until the case reaps it. A decoy that the case reaped first reads as
/// a lost child: the stop sends no signal, and the run's own child runs on until the case ends
/// it.
#[test]
fn the_stop_looks_at_and_signals_the_process_its_pidfd_names() {
    for reaped in [false, true] {
        let mut decoy = Decoy::start();
        let watched = Watched::of(decoy.id());
        if reaped {
            decoy.0.kill().expect("the decoy is killed");
            decoy.0.wait().expect("the decoy is reaped");
        }
        let started = Cell::new(None);
        let open = |id| {
            started.set(Some(id));
            watched.0.try_clone()
        };
        let mut command = Command::new("/usr/bin/sleep");
        command.arg(SLEEPS.to_string());
        let message = refused_through(command, &clock(|index| index > 0), &open);
        let stopped = !reaped && watched.reaped();
        if stopped {
            std::mem::forget(decoy);
        }
        let child = started.get().expect("the run started its child");
        let said = if reaped { UNSENT } else { KILLED };
        let by_signal = |report: Option<libc::c_int>| {
            report.and_then(|report| libc::WIFSIGNALED(report).then(|| libc::WTERMSIG(report)))
        };
        if reaped {
            let mut report = 0;
            // SAFETY: `child` names a child of this process that no wait has reaped, and
            // `waitpid` writes the report into a local of this frame.
            let ran = unsafe { libc::waitpid(child, &raw mut report, libc::WNOHANG) };
            let ended = match ran {
                // SAFETY: the wait above found the child running, so it stands unreaped and its
                // id still identifies that child.
                0 => (
                    unsafe { libc::kill(child, libc::SIGKILL) },
                    by_signal(reaped_of(child)),
                ),
                _ => (-1, None),
            };
            assert_eq!(ran, 0, "the run's child runs on behind the stop");
            assert_eq!(ended, (0, Some(libc::SIGKILL)), "the run's child");
        } else {
            let ended = watched.ended_within(Duration::from_secs(30));
            let own = by_signal(reaped_of(child));
            assert!(ended, "the decoy got the child's signal");
            assert!(stopped, "the stop reaped the process its pidfd names");
            assert_eq!(own, Some(libc::SIGKILL), "the run's child");
        }
        assert!(
            message.ends_with(&format!(" ran past 60s; {said}")),
            "{message}"
        );
    }
}

const UNOWNED: &str = "restart::limits::a_run_hands_the_watcher_no_process_that_is_not_its_child";
const UNOWNED_AT: &str = "KESTRIKE_TOOLS_UNOWNED";

/// The role's `open` returns a pidfd of a sleeper that the outer case owns, a process that is no
/// child of the role. The role's run is refused at its first look through that pidfd, and the
/// role then ends. The watcher of the role holds no descriptor of the sleeper, so the sleeper
/// runs on behind the role's end, until the case ends and reaps it. The case rejects a `bounded`
/// that hands the watcher whatever its `open` returned: that watcher sends the sleeper `SIGKILL`
/// once the role has ended.
#[test]
fn a_run_hands_the_watcher_no_process_that_is_not_its_child() {
    if let Some(place) = started_again(UNOWNED_AT) {
        let given = fs::read_to_string(place.join("id")).expect("the sleeper's id is given");
        let sleeper = id_in(&given);
        let run = Command::new("/bin/true");
        let message = refused_through(run, &Instant::now, &|_| watch(sleeper));
        assert!(
            message.ends_with(&format!(" was not waited for; {UNSENT}")),
            "{message}"
        );
        return;
    }
    let sleeper = Decoy::start();
    let watched = Watched::of(sleeper.id());
    let mut command = restarted(UNOWNED);
    let start = Start::of(&mut command, UNOWNED_AT);
    let id = format!("{}\n", sleeper.id());
    fs::write(start.place().join("id"), id).expect("the id is written");
    let output = bounded(command, LIMIT);
    let stands = !watched.ended_within(SETTLE);
    drop(sleeper);
    assert!(output.status.success(), "{output:?}");
    assert!(start.taken(), "{output:?}");
    assert!(stands, "the sleeper ran on behind the end of the role");
}

/// The shell writes a line and exits, and its sleeper stays in its group. Each refused row's
/// pidfd open fails after the shell exits: the run panics with the open error in under half its
/// limit, and the stop uses the child's PID to kill the group's sleeper. The first row's sleeper
/// holds stdout and stderr open after the shell exits, so readers cannot observe EOF until the
/// sleeper exits. The other rows' sleepers write to the null device, and the control returns the
/// shell's output.
#[test]
fn a_run_whose_pidfd_cannot_be_opened_is_refused_and_its_group_ends() {
    let holds = "/usr/bin/sleep \"$2\" & echo \"$$ $!\" > \"$1\"; echo ran";
    let script = "/usr/bin/sleep \"$2\" > /dev/null 2>&1 & echo \"$$ $!\" > \"$1\"; echo ran";
    for (refusal, script) in [
        (Some(libc::ENOSYS), holds),
        (Some(libc::ENOSYS), script),
        (Some(libc::EMFILE), script),
        (Some(libc::ENFILE), script),
        (None, script),
    ] {
        let scratch = Removed::new("unopened");
        let ids = scratch.0.join("ids");
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script, "sh"]).arg(&ids);
        command.arg(SLEEPS.to_string());
        let member = RefCell::new(None);
        let open = |id| {
            let written = waited_for(&ids).expect("the shell wrote both ids");
            let (leader, sleeper) = written.trim().split_once(' ').expect("two ids");
            member.replace(Some(Watched::of(id_in(sleeper))));
            assert_eq!(peeked(id_in(leader)), Some(libc::CLD_EXITED));
            match refusal {
                Some(code) => Err(io::Error::from_raw_os_error(code)),
                None => watch(id),
            }
        };
        let begun = Instant::now();
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bounded_with(command, LIMIT, KEPT, &Instant::now, &open)
        }));
        let lasted = begun.elapsed();
        let watched = member.take().expect("the open watched the sleeper");
        let Some(code) = refusal else {
            let stands = !watched.ended_within(SETTLE);
            watched.kill();
            let output = ended.expect("the run returns its output");
            let returned = (output.status.code(), output.stdout);
            assert_eq!(returned, (Some(0), b"ran\n".to_vec()));
            assert!(stands, "the sleeper of a run that returned runs on");
            continue;
        };
        let early = watched.ended_early(begun);
        if !watched.ended_within(Duration::ZERO) {
            watched.kill();
        }
        let payload = ended.expect_err("the run is refused");
        let message = payload.downcast_ref::<String>();
        let message = message.expect("a formatted message");
        let gave = io::Error::from_raw_os_error(code);
        let said = format!(
            " is not supervised: its process descriptor gave {gave}; its group got SIGKILL, \
             and the child was reaped: exit status: 0"
        );
        assert!(message.ends_with(&said), "{message}");
        assert!(lasted < LIMIT / 2, "the refused run ended in {lasted:?}");
        assert!(early, "the sleeper of the refused run ends");
    }
}

/// The open panics behind the start. Dropping the `Held` stops the child by its id and reaps
/// it, so a look through a pidfd of the child reads no child of this process.
#[test]
fn an_open_that_panics_leaves_the_child_stopped_and_reaped() {
    let member = RefCell::new(None);
    let open = |id| -> io::Result<OwnedFd> {
        member.replace(Some(Watched::of(id)));
        panic!("the open unwinds");
    };
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(SLEEPS.to_string());
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded_with(command, LIMIT, KEPT, &Instant::now, &open)
    }));
    let payload = unwound.expect_err("the open's panic leaves the run");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"the open unwinds"));
    let watched = member.take().expect("the open watched the child");
    assert!(
        watched.ended_within(Duration::from_secs(30)),
        "the child ends"
    );
    assert!(watched.reaped(), "the drop reaped the child");
}

const UNSEEN: &str =
    "restart::limits::a_look_that_fails_through_the_descriptor_ends_the_run_by_the_child_s_id";
const UNSEEN_AT: &str = "KESTRIKE_TOOLS_UNSEEN";

/// The shell redirects stdout and stderr to `/dev/null` when `$1` exists or after 6000 sleeps of
/// 0.01 seconds. It then writes `closed` to `$2` to acknowledge the redirection.
const CLOSES: &str = "n=0; while [ ! -e \"$1\" ] && [ $n -lt 6000 ]; do /usr/bin/sleep 0.01; \
    n=$((n+1)); done; exec > /dev/null 2>&1; echo closed > \"$2\"; exec /usr/bin/sleep \"$3\"";

/// The run's descriptor is the null device, so a look through it fails with `EBADF`. The first
/// row's child holds its streams, so the stop makes the first look. The second row's child has
/// closed both streams by the time the first post-start clock read returns, so the loop's next
/// turn reads both streams ended and looks at the child, and that reading is the clock's last.
/// Process isolation confines the pipes' write ends to the child under test, so closing them
/// produces EOF.
#[test]
fn a_look_that_fails_through_the_descriptor_ends_the_run_by_the_child_s_id() {
    if !alone(UNSEEN, UNSEEN_AT) {
        return;
    }
    let open = |_| fs::File::open("/dev/null").map(OwnedFd::from);
    let gave = "its process descriptor gave Bad file descriptor (os error 9)";
    let said = format!(" is not supervised: {gave}; {KILLED}");
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(SLEEPS.to_string());
    let message = refused_through(command, &clock(|index| index > 0), &open);
    assert!(message.ends_with(&said), "{message}");

    let scratch = Removed::new("unseen");
    let (release, closed) = (scratch.0.join("release"), scratch.0.join("closed"));
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", CLOSES, "sh"])
        .args([&release, &closed])
        .arg(SLEEPS.to_string());
    let last = Cell::new(0);
    let now = clock(|index| {
        last.set(index);
        if index == 1 {
            fs::File::create_new(&release).expect("the release is made");
            assert!(
                waited_for(&closed).is_some(),
                "the child closed its streams"
            );
        }
        false
    });
    let message = refused_through(command, &now, &open);
    assert!(message.ends_with(&said), "{message}");
    assert_eq!(last.get(), 1, "no reading follows the failed look");
}

const MOVED: &str = "restart::limits::a_child_that_left_its_group_is_killed_by_its_own_id";
const MOVED_AT: &str = "KESTRIKE_TOOLS_MOVED";
const MOVED_ALONE: &str = "KESTRIKE_TOOLS_MOVED_ALONE";

/// `Decoy` is a sleeper that leads a process group of its own. Dropping it kills and reaps it.
struct Decoy(Child);

impl Decoy {
    fn start() -> Self {
        let child = Command::new("/usr/bin/sleep")
            .arg(SLEEPS.to_string())
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the decoy starts");
        Self(child)
    }

    fn id(&self) -> libc::pid_t {
        libc::pid_t::try_from(self.0.id()).expect("a process id fits")
    }
}

impl Drop for Decoy {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `moved_role` moves this process into the process group whose id the file `group` of `place`
/// holds, writes its own id into the file `id` and sleeps.
fn moved_role(place: &Path) {
    let group = fs::read_to_string(place.join("group")).expect("the group is given");
    // SAFETY: `setpgid` receives the process ID and process-group ID by value.
    assert!(id_in(&group) > 0, "{group:?} names a process group");
    let moved = unsafe { libc::setpgid(0, id_in(&group)) };
    assert_eq!(moved, 0, "setpgid: {}", io::Error::last_os_error());
    let id = format!("{}\n", std::process::id());
    fs::write(place.join("id"), id).expect("the id is written");
    std::thread::sleep(Duration::from_secs(SLEEPS));
    panic!("the role outlasted its sleep");
}

/// Each of two children leaves its original group: the first joins the decoy's group, and the
/// second the group this process leads. The case runs alone, so that group holds this process
/// and the second child. The decoy survives.
#[test]
fn a_child_that_left_its_group_is_killed_by_its_own_id() {
    if let Some(place) = started_again(MOVED_AT) {
        moved_role(&place);
    }
    if !alone(MOVED, MOVED_ALONE) {
        return;
    }
    let decoy = Decoy::start();
    let watched = Watched::of(decoy.id());
    killed_in(decoy.id());
    let stands = !watched.ended_within(SETTLE);
    assert!(stands, "the group the child moved into got no signal");
    drop(decoy);
    // SAFETY: `getpgrp` and `getpid` take no argument and touch no memory.
    let (group, own) = unsafe { (libc::getpgrp(), libc::getpid()) };
    assert_eq!(group, own, "this process leads a group of its own");
    killed_in(group);
}

/// `killed_in` runs the role that joins the process group `joins` and holds that the stop ends
/// it by its own signal.
fn killed_in(joins: libc::pid_t) {
    let mut command = restarted(MOVED);
    let start = Start::of(&mut command, MOVED_AT);
    let group = format!("{joins}\n");
    fs::write(start.place().join("group"), group).expect("the group is written");
    let id = start.place().join("id");
    let joined = Cell::new(None);
    let now = late_after(&joined, 0, || {
        let child = id_in(&waited_for(&id)?);
        // SAFETY: `getpgid` receives the process ID by value.
        Some(unsafe { libc::getpgid(child) })
    });
    let message = refused(command, &now);
    assert_eq!(
        joined.get(),
        Some(joins),
        "the child stood in the group it joined at the reading ahead of the late one"
    );
    assert!(
        message.ends_with(
            " ran past 60s; the SIGKILL to its group failed (No such process (os error 3)), \
             the child got SIGKILL, and the child was reaped: signal: 9 (SIGKILL)"
        ),
        "{message}"
    );
    assert!(start.taken(), "{message}");
}

/// Each shell ends by an exit or by `SIGKILL`, which leaves no core, and its report reads the
/// code of that end. The test supplies `CLD_DUMPED` and `SIGABRT` directly to `raw` to check the
/// core-dump bit.
#[test]
fn a_report_s_status_is_the_status_a_reaping_wait_gives() {
    let rows = [
        ("exit 7", libc::CLD_EXITED),
        ("kill -KILL $$", libc::CLD_KILLED),
    ];
    for (script, expected) in rows {
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", script]).stdin(Stdio::null());
        let started = shell.spawn().expect("the shell starts").id();
        let id = libc::pid_t::try_from(started).expect("a process id fits");
        let ended = peeked(id);
        // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills for this
        // process's unreaped child, and `si_status` reads the field it fills beside the code.
        let (code, status) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_PID, id.cast_unsigned(), &raw mut info, options);
            (info.si_code, info.si_status())
        };
        assert_eq!(
            (ended, code),
            (Some(expected), expected),
            "{script}: the shell's end within the bound"
        );
        let read = reaped_of(id).map(ExitStatus::from_raw);
        let made = ExitStatus::from_raw(raw(code, status));
        assert_eq!(read, Some(made), "{script}");
    }
    let dumped = ExitStatus::from_raw(raw(libc::CLD_DUMPED, libc::SIGABRT));
    assert_eq!(
        (dumped.signal(), dumped.core_dumped()),
        (Some(libc::SIGABRT), true)
    );
}

#[test]
fn a_cleanup_says_what_the_stop_did() {
    let os = io::Error::from_raw_os_error;
    let sent = |group, child| Some(Sent { group, child });
    let rows = [
        (None, Err(os(libc::ECHILD)), UNSENT),
        (
            sent(Ok(()), Ok(())),
            Ok(Some(ExitStatus::from_raw(0))),
            "its group got SIGKILL, and the child was reaped: exit status: 0",
        ),
        (
            sent(Ok(()), Ok(())),
            Ok(Some(ExitStatus::from_raw(libc::SIGKILL))),
            KILLED,
        ),
        (
            sent(Err(os(libc::EPERM)), Ok(())),
            Ok(None),
            "the SIGKILL to its group failed (Operation not permitted (os error 1)), \
             the child got SIGKILL, and the child stood unreaped after 10s",
        ),
        (
            sent(Ok(()), Err(os(libc::EPERM))),
            Ok(None),
            "its group got SIGKILL, the SIGKILL to the child failed \
             (Operation not permitted (os error 1)), and the child stood unreaped after 10s",
        ),
    ];
    for (killed, reaped, said) in rows {
        assert_eq!(Cleanup { killed, reaped }.to_string(), said);
    }
}

const STREAM: &str =
    "restart::limits::a_stream_is_read_without_waiting_and_kept_where_a_read_would_block";
const STREAM_AT: &str = "KESTRIKE_TOOLS_STREAM";

/// The case runs alone, so no child that another test thread forks holds a copy of the write
/// end, and the first read behind the close of this process's end reads the stream's end.
#[test]
fn a_stream_is_read_without_waiting_and_kept_where_a_read_would_block() {
    if !alone(STREAM, STREAM_AT) {
        return;
    }
    let waits = |end: BorrowedFd<'_>| {
        let flags = rustix::fs::fcntl_getfl(end).expect("the flags read");
        !flags.contains(rustix::fs::OFlags::NONBLOCK)
    };
    let (reader, mut writer) = io::pipe().expect("a pipe is made");
    assert!(waits(reader.as_fd()));
    nonblocking(&reader).expect("the flag is set");
    assert!(!waits(reader.as_fd()));
    assert!(waits(writer.as_fd()), "the other end");
    let (mut stream, mut bytes) = (Some(reader), Vec::new());
    let read = |stream: &mut Option<io::PipeReader>, bytes: &mut Vec<u8>| {
        read_once(stream, bytes, 2).map(|fits| assert!(fits, "a read of two bytes or fewer"))
    };
    read(&mut stream, &mut bytes).expect("an empty pipe reads as no progress");
    assert!(stream.is_some() && bytes.is_empty());
    writer.write_all(b"ab").expect("the bytes are written");
    read(&mut stream, &mut bytes).expect("the bytes read");
    assert!(stream.is_some());
    assert_eq!(bytes, b"ab");
    drop(writer);
    read(&mut stream, &mut bytes).expect("the end reads");
    assert!(
        stream.is_none(),
        "the stream ends at the read behind the close"
    );
    assert_eq!(bytes, b"ab");
}
