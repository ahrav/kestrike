//! Tests that inject a clock into [`bounded_by`] can trigger expiry after observing a test
//! condition.

use std::cell::{Cell, RefCell};
use std::ffi::CString;
use std::fs;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use super::bounded::{
    BY_ID, Cleanup, Sent, bounded, bounded_by, bounded_with, nonblocking, read_once,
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
    let payload = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded_by(command, LIMIT, now)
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
    if started_again(at).is_some() {
        return true;
    }
    let mut command = restarted(case);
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
    fn of(id: libc::pid_t) -> Self {
        // SAFETY: `pidfd_open` takes a process id and a flags word and touches no memory.
        let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, id, 0) };
        let descriptor = i32::try_from(opened)
            .ok()
            .filter(|&descriptor| descriptor >= 0)
            .unwrap_or_else(|| panic!("pidfd_open({id}): {}", io::Error::last_os_error()));
        // SAFETY: the call returned a descriptor that this value alone owns.
        Self(unsafe { OwnedFd::from_raw_fd(descriptor) })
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

    /// `kill` sends `SIGKILL` to the process the pidfd was opened for.
    fn kill(&self) {
        let none = std::ptr::null::<libc::siginfo_t>();
        // SAFETY: `pidfd_send_signal` receives the descriptor, the signal number, a null
        // `siginfo_t` pointer and the flags word by value.
        let sent = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                self.0.as_raw_fd(),
                libc::SIGKILL,
                none,
                0,
            )
        };
        assert_eq!(sent, 0, "pidfd_send_signal: {}", io::Error::last_os_error());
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
    let open = || fs::read_dir("/proc/self/fd").map(Iterator::count).ok();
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

/// The role's thread that started the sleeper ends when the role's process exits. The sleeper
/// ignores every signal it can ignore, so SIGKILL alone ends it ahead of its own end.
/// `env` sets the ignored signal dispositions before the shell publishes its PID.
#[test]
fn a_child_gets_sigkill_when_its_starter_ends() {
    if let Some(place) = started_again(ORPHAN_AT) {
        let seen = place.join("seen");
        std::thread::spawn(move || {
            let seen = waited_for(&seen);
            std::process::exit(if seen.is_some() { 0 } else { 3 });
        });
        let sleeps = "echo $$ > \"$1\" && exec /usr/bin/sleep \"$2\"";
        let mut sleeper = Command::new("/usr/bin/env");
        sleeper
            .args(["--ignore-signal", "/bin/sh", "-c", sleeps, "sh"])
            .arg(place.join("id"))
            .arg(SLEEPS.to_string());
        let output = bounded(sleeper, AHEAD);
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

const LOST: &str = "restart::limits::a_child_that_another_wait_reaped_gets_no_signal";
const LOST_AT: &str = "KESTRIKE_TOOLS_LOST";

const UNSENT: &str =
    "no signal was sent, and the wait for the child failed: No child processes (os error 10)";

/// `reaped` reads the child PID from the file at `id`, waits for that child, and returns the
/// child's wait status.
fn reaped(id: &Path) -> Option<libc::c_int> {
    let child = id_in(waited_for(id)?.split_ascii_whitespace().next()?);
    let mut report = 0;
    // SAFETY: `waitpid` writes the report into a local of this frame, and `child` names a child
    // of this process.
    let waited = unsafe { libc::waitpid(child, &raw mut report, 0) };
    (waited == child).then_some(report)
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
/// it is `true`, that look found the child ended, so the `waitpid` of [`Held::reap`] meets it.
/// The sleeper of the child's group holds neither stream and runs on behind the refusal.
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
    let stands = !watched.ended_within(Duration::ZERO);
    watched.kill();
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
    let stands = !watched.ended_within(Duration::ZERO);
    watched.kill();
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
/// Where the clock reaped the child first, the sleeper of the child's group runs on; where it did
/// not, the group's `SIGKILL` ends the sleeper.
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
        let member = RefCell::new(None);
        let now = clock(|index| {
            if index > 0 {
                let written = waited_for(&ids).expect("the shell wrote both ids");
                let (_, id) = written.trim().split_once(' ').expect("two ids");
                member.replace(Some(Watched::of(id_in(id))));
                assert_eq!(reaps.then(|| reaped(&ids)), reaps.then_some(Some(0)));
                panic!("the clock unwinds");
            }
            false
        });
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            bounded_by(command, LIMIT, &now)
        }));
        assert!(unwound.is_err(), "the clock's panic leaves the run");
        let watched = member.take().expect("the clock watched the sleeper");
        let ended = watched.ended_within(Duration::from_secs(if reaps { 0 } else { 30 }));
        watched.kill();
        assert_eq!(
            ended, !reaps,
            "the sleeper ends with an unreaped child alone"
        );
    }
}

#[test]
fn a_refused_pidfd_leaves_the_stop_to_the_child_s_id_and_the_panic_says_so() {
    let mut command = Command::new("/usr/bin/sleep");
    command.arg(SLEEPS.to_string());
    let refuse = |_| Err(io::Error::from_raw_os_error(libc::ENOSYS));
    let now = clock(|index| index > 0);
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded_with(command, LIMIT, &now, &refuse)
    }));
    let message = ended
        .err()
        .and_then(|payload| payload.downcast::<String>().ok());
    let message = message.expect("the run is refused with a formatted message");
    let said = format!(" ran past 60s; {KILLED}{BY_ID}Function not implemented (os error 38)");
    assert!(message.ends_with(&said), "{message}");
}

const MOVED: &str = "restart::limits::a_child_that_left_its_group_is_killed_by_its_own_id";
const MOVED_AT: &str = "KESTRIKE_TOOLS_MOVED";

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
    let moved = unsafe { libc::setpgid(0, id_in(&group)) };
    assert_eq!(moved, 0, "setpgid: {}", io::Error::last_os_error());
    let id = format!("{}\n", std::process::id());
    fs::write(place.join("id"), id).expect("the id is written");
    std::thread::sleep(Duration::from_secs(SLEEPS));
    panic!("the role outlasted its sleep");
}

/// The child leaves its original group to join the decoy's group, and then this process's own.
/// The decoy survives the stop.
#[test]
fn a_child_that_left_its_group_is_killed_by_its_own_id() {
    if let Some(place) = started_again(MOVED_AT) {
        moved_role(&place);
    }
    let mut decoy = Decoy::start();
    killed_in(decoy.id());
    let stands = decoy.0.try_wait().expect("the decoy is waited for");
    assert_eq!(stands, None, "the group the child moved into got no signal");
    // SAFETY: `getpgrp` takes no argument and touches no memory.
    killed_in(unsafe { libc::getpgrp() });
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
    let flags = |end: &dyn AsRawFd| {
        // SAFETY: `F_GETFL` requires only the descriptor and touches no memory.
        unsafe { libc::fcntl(end.as_raw_fd(), libc::F_GETFL) }
    };
    let (reader, mut writer) = io::pipe().expect("a pipe is made");
    assert_eq!(flags(&reader) & libc::O_NONBLOCK, 0);
    nonblocking(&reader).expect("the flag is set");
    assert_ne!(flags(&reader) & libc::O_NONBLOCK, 0);
    assert_eq!(flags(&writer) & libc::O_NONBLOCK, 0, "the other end");
    let (mut stream, mut bytes) = (Some(reader), Vec::new());
    read_once(&mut stream, &mut bytes).expect("an empty pipe reads as no progress");
    assert!(stream.is_some() && bytes.is_empty());
    writer.write_all(b"ab").expect("the bytes are written");
    read_once(&mut stream, &mut bytes).expect("the bytes read");
    assert!(stream.is_some());
    assert_eq!(bytes, b"ab");
    drop(writer);
    read_once(&mut stream, &mut bytes).expect("the end reads");
    assert!(
        stream.is_none(),
        "the stream ends at the read behind the close"
    );
    assert_eq!(bytes, b"ab");
}
