//! Tests that inject a clock into [`bounded_by`] can trigger expiry after observing a test
//! condition.

use std::cell::{Cell, RefCell};
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;

use super::bounded::{Cleanup, bounded, bounded_by};
use super::run::Start;
use super::token::started_again;

const LIMIT: Duration = Duration::from_secs(60);

/// [`AHEAD`] exceeds [`LIMIT`], so switching from the baseline to the late reading crosses the
/// limit.
const AHEAD: Duration = Duration::from_secs(3600);

/// Readiness polling uses this elapsed-time threshold even when [`bounded_by`] uses an injected
/// clock.
const SEEN: Duration = Duration::from_secs(120);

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

struct Removed(PathBuf);

impl Removed {
    fn new(label: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let prefix = format!("kestrike-tools-limits-{label}-");
        Self(make_temp_dir(&prefix, parent).expect("the directory is made"))
    }
}

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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

    fn ended_within(&self, limit: Duration) -> bool {
        let mut polled = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = libc::c_int::try_from(limit.as_millis()).expect("a wait fits");
        // SAFETY: `polled` is one initialized record that outlives the call.
        let ready = unsafe { libc::poll(&raw mut polled, 1, wait) };
        assert_ne!(ready, -1, "poll: {}", io::Error::last_os_error());
        ready == 1
    }
}

/// `peeked` blocks until the child `id` of this process has ended or stopped, and returns the
/// `si_code` of that report. `WNOWAIT` keeps the report for the child's next waiter.
fn peeked(id: libc::pid_t) -> libc::c_int {
    let id = libc::id_t::try_from(id).expect("a process id is positive");
    let options = libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT;
    // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills.
    let (waited, info) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        (libc::waitid(libc::P_PID, id, &raw mut info, options), info)
    };
    assert_eq!(waited, 0, "waitid: {}", io::Error::last_os_error());
    info.si_code
}

const ENDS: &str =
    " ran past 60s; its group got SIGKILL, and the child was reaped: signal: 9 (SIGKILL)";

#[test]
fn the_limit_counts_from_a_reading_ahead_of_the_start() {
    let scratch = Removed::new("ahead");
    let marker = scratch.0.join("started");
    let name = CString::new(marker.as_os_str().as_bytes()).expect("a path holds no NUL");
    let mut command = Command::new("/bin/true");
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
    let started = RefCell::new(Vec::new());
    let now = clock(|_| {
        started.borrow_mut().push(marker.exists());
        false
    });
    let output = bounded_by(command, LIMIT, &now);
    assert!(output.status.success(), "{output:?}");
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
}

/// The child writes its id and ends once the second file exists, or after about a minute.
const WAITS: &str = "echo $$ > \"$1\"; n=0; \
    while [ ! -e \"$2\" ] && [ $n -lt 6000 ]; do /usr/bin/sleep 0.01; n=$((n+1)); done";

#[test]
fn a_child_first_seen_ended_past_the_limit_is_refused() {
    let scratch = Removed::new("late");
    let (id, release) = (scratch.0.join("id"), scratch.0.join("release"));
    let mut command = Command::new("/bin/sh");
    command.args(["-c", WAITS, "sh"]).arg(&id).arg(&release);
    let ended = Cell::new(None);
    let now = clock(|index| {
        if index == 0 {
            return false;
        }
        if ended.get().is_some() {
            return true;
        }
        let Some(written) = waited_for(&id) else {
            return true;
        };
        fs::File::create_new(&release).expect("the release is made");
        ended.set(Some(peeked(id_in(&written))));
        false
    });
    let message = refused(command, &now);
    assert_eq!(
        ended.get(),
        Some(libc::CLD_EXITED),
        "the child had ended at the reading ahead of the late one"
    );
    assert!(
        message.ends_with(
            " ran past 60s; its group got no signal, and the child was reaped: exit status: 0"
        ),
        "{message}"
    );
}

#[test]
fn a_child_past_its_limit_is_killed_with_its_group_and_named() {
    let scratch = Removed::new("group");
    let ids = scratch.0.join("ids");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "/usr/bin/sleep 120 & echo \"$$ $!\" > \"$1\"; wait"])
        .arg("sh")
        .arg(&ids);
    let member = RefCell::new(None);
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
    assert!(message.ends_with(ENDS), "{message}");
    let (watched, grouped, ran) = member.take().expect("the shell wrote both ids");
    assert!(
        grouped,
        "the sleeper stood in the child's group at the stop"
    );
    assert!(ran, "the sleeper ran at the reading ahead of the stop");
    assert!(
        watched.ended_within(Duration::from_secs(30)),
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
    assert!(message.ends_with(ENDS), "{message}");
    let outcome = waited_for(&scratch.0.join("outcome"));
    assert_eq!(
        outcome.as_deref(),
        Some("released\n"),
        "a holder outside the killed group meets two closed pipes"
    );
}

const TRACED: &str = "restart::limits::a_traced_stop_is_no_end_of_the_child";
const TRACED_AT: &str = "KESTRIKE_TOOLS_TRACED";

fn restarted(case: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.args(["--exact", case, "--nocapture", "--test-threads", "1"]);
    command
}

#[test]
fn a_traced_stop_is_no_end_of_the_child() {
    if let Some(place) = started_again(TRACED_AT) {
        let id = format!("{}\n", std::process::id());
        fs::write(place.join("id"), id).expect("the id is written");
        // SAFETY: `PTRACE_TRACEME` reads no further argument and names this process's parent as
        // the tracer of this thread.
        let traced = unsafe { libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0) };
        assert_eq!(traced, 0, "ptrace: {}", io::Error::last_os_error());
        let mut held = Command::new("/usr/bin/sleep");
        held.arg("30").stdout(Stdio::null()).stderr(Stdio::null());
        panic!("the role is replaced: {}", held.exec());
    }
    let mut command = restarted(TRACED);
    let start = Start::of(&mut command, TRACED_AT);
    let id = start.place().join("id");
    let seen = Cell::new(None);
    let now = clock(|index| {
        if index == 0 {
            return false;
        }
        if seen.get().is_some() {
            return true;
        }
        let Some(written) = waited_for(&id) else {
            return true;
        };
        seen.set(Some(peeked(id_in(&written))));
        false
    });
    let message = refused(command, &now);
    assert_eq!(
        seen.get(),
        Some(libc::CLD_TRAPPED),
        "the child stood stopped under trace at the reading ahead of the late one"
    );
    assert!(message.ends_with(ENDS), "{message}");
    assert!(start.taken(), "{message}");
}

const ORPHAN: &str = "restart::limits::a_child_gets_sigkill_when_the_thread_that_started_it_ends";
const ORPHAN_AT: &str = "KESTRIKE_TOOLS_ORPHAN";

#[test]
fn a_child_gets_sigkill_when_the_thread_that_started_it_ends() {
    if let Some(place) = started_again(ORPHAN_AT) {
        let seen = place.join("seen");
        std::thread::spawn(move || {
            let seen = waited_for(&seen);
            std::process::exit(if seen.is_some() { 0 } else { 3 });
        });
        let mut sleeper = Command::new("/bin/sh");
        sleeper
            .args(["-c", "echo $$ > \"$1\" && exec /usr/bin/sleep 120", "sh"])
            .arg(place.join("id"));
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
        watched.ended_within(Duration::from_secs(30)),
        "the sleeper ends with the thread that started it"
    );
}

#[test]
fn a_cleanup_says_what_the_stop_did() {
    let os = io::Error::from_raw_os_error;
    let rows = [
        (
            None,
            Ok(Some(ExitStatus::from_raw(0))),
            "its group got no signal, and the child was reaped: exit status: 0",
        ),
        (
            Some(Ok(())),
            Ok(Some(ExitStatus::from_raw(libc::SIGKILL))),
            "its group got SIGKILL, and the child was reaped: signal: 9 (SIGKILL)",
        ),
        (
            Some(Err(os(libc::EPERM))),
            Ok(None),
            "the SIGKILL to its group failed (Operation not permitted (os error 1)), \
             and the child stood unreaped after 10s",
        ),
        (
            Some(Ok(())),
            Err(os(libc::ECHILD)),
            "its group got SIGKILL, and the wait for the child failed: \
             No child processes (os error 10)",
        ),
    ];
    for (killed, reaped, said) in rows {
        assert_eq!(Cleanup { killed, reaped }.to_string(), said);
    }
}
