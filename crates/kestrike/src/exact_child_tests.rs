//! The exact-child supervisor credits only a child's completed one-test run
//! and reaps every child it starts while its waits succeed, whichever way
//! the child ends.

use std::fs;
use std::io::PipeWriter;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::bind::DeviceLock;
use crate::exact_child::{self, ExactChild, Outcome, credited, entered};

const CONTROL: &str = "exact_child_tests::a_control_child";
const SCENARIO: &str = "KESTRIKE_EXACT_CHILD_SCENARIO";
const LOCKS: &str = "KESTRIKE_EXACT_CHILD_LOCKS";
/// `HOLD` names the environment variable containing the inherited pipe
/// descriptor that `lead` passes to `cat` as standard input.
const HOLD: &str = "KESTRIKE_EXACT_CHILD_HOLD";
const DEADLINE: Duration = Duration::from_secs(60);
const STALL: Duration = Duration::from_millis(200);
/// Gives a control child 30 seconds beyond the `DEADLINE` of its own wait.
const OUTER: Duration = Duration::from_secs(90);
/// `STRAY` bounds a stalled control child's lifetime if its parent is killed.
const STRAY: Duration = Duration::from_secs(600);

/// An ordinary run passes `a_control_child` immediately; its scenarios run
/// only under the supervisor.
#[test]
fn a_control_child() {
    if !exact_child::is_child(CONTROL) {
        return;
    }
    exact_child::report(&entered(CONTROL));
    match std::env::var(SCENARIO).as_deref() {
        Ok("pass") => exact_child::report("passing"),
        Ok("diagnostic") => eprintln!("passing child diagnostic"),
        Ok("exit") => std::process::exit(3),
        Ok("panic") => panic!("the control child's test fails"),
        Ok("crash") => std::process::abort(),
        Ok("stall") => {
            println!("stall marker on stdout");
            eprintln!("stall marker on stderr");
            exact_child::report("stalling");
            let start = Instant::now();
            while start.elapsed() < STRAY {
                std::thread::park_timeout(STRAY);
            }
            std::process::exit(4);
        }
        Ok("locks") => {
            let dir = std::env::var(LOCKS).unwrap();
            let lock = fs::canonicalize(format!("{dir}/0000:00:1f.0.lock")).unwrap();
            let held = fs::read_dir("/proc/self/fd")
                .unwrap()
                .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
                .filter(|target| *target == lock)
                .count();
            let refused = DeviceLock::acquire(dir.as_ref(), "0000:00:1f.0")
                .is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock);
            exact_child::report(&format!("lock descriptors {held} refused {refused}"));
        }
        Ok("released") => signals_behind_a_failed_wait(),
        Ok("lead") => lead(),
        other => panic!("unknown scenario {other:?}"),
    }
}

/// `lead` makes its process the leader of a new process group and starts
/// `cat` in that group with the inherited pipe as standard input.
#[expect(
    clippy::zombie_processes,
    reason = "the member outlives the leader and ends when the case closes its pipe"
)]
fn lead() {
    // SAFETY: `setpgid` takes two integers and touches no memory. Zeros make
    // the calling process the leader of a new process group.
    let led = unsafe { libc::setpgid(0, 0) };
    assert_eq!(led, 0, "setpgid: {}", std::io::Error::last_os_error());
    let hold: RawFd = std::env::var(HOLD).unwrap().parse().unwrap();
    // SAFETY: the parent case left the read end of its pipe open at this
    // number for this process, which runs only this scenario, so this
    // `OwnedFd` is the descriptor's one owner here.
    let hold = unsafe { OwnedFd::from_raw_fd(hold) };
    let member = Command::new("cat")
        .stdin(hold)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    exact_child::report(&format!("member {}", member.id()));
}

fn control(scenario: &str) -> ExactChild {
    ExactChild::spawn(CONTROL, &[(SCENARIO, scenario)]).unwrap()
}

/// A process keeps its `/proc` entry, as a zombie, until its parent collects
/// its exit status.
fn reaped(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

fn within(until: Instant, done: impl Fn() -> bool) -> bool {
    loop {
        let done = done();
        let in_time = Instant::now() < until;
        if done || !in_time {
            return done && in_time;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn finished_once(
    child: ExactChild,
    until: Instant,
    gone: impl Fn() -> bool,
) -> (bool, std::thread::Result<Outcome>) {
    let seen = within(until, gone);
    let end = panic::catch_unwind(AssertUnwindSafe(|| child.finish(until)));
    (seen, end)
}

fn stat(pid: u32) -> Option<(String, u32)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
    let state = fields.next()?.to_owned();
    let group = fields.nth(1)?.parse().ok()?;
    Some((state, group))
}

/// The kernel keeps a process ID allocated while a process group of that
/// number has a member.
fn holds(member: u32, leader: u32) -> bool {
    stat(member).is_some_and(|(state, group)| state != "Z" && group == leader)
}

fn leading(until: Instant) -> (PipeWriter, ExactChild, u32) {
    let (read, hold) = std::io::pipe().unwrap();
    // SAFETY: `fcntl` with `F_SETFD` takes integers and touches no memory.
    // It clears close-on-exec on `read`, which this function owns, so the
    // child spawned next inherits that descriptor. This process runs only
    // this case, and `read` is dropped once that child is spawned.
    let inherited = unsafe { libc::fcntl(read.as_raw_fd(), libc::F_SETFD, 0) };
    assert_eq!(inherited, 0, "fcntl: {}", std::io::Error::last_os_error());
    let number = read.as_raw_fd().to_string();
    let mut child = ExactChild::spawn(CONTROL, &[(SCENARIO, "lead"), (HOLD, &number)]).unwrap();
    drop(read);
    let reports = [child.next_report(until), child.next_report(until)];
    let member = match &reports {
        [Some(first), Some(second)] if *first == entered(CONTROL) => second
            .strip_prefix("member ")
            .and_then(|pid| pid.parse().ok()),
        _ => None,
    };
    let Some(member) = member else {
        let end = panic::catch_unwind(AssertUnwindSafe(|| child.finish(until)))
            .map_err(|payload| panic_text(&*payload).to_owned());
        panic!("a leading child reported {reports:?} and ended {end:?}");
    };
    (hold, child, member)
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default()
}

/// The control child runs only this case, with `SIGCHLD` ignored, so the
/// kernel reaps each supervised child that ends and releases its process ID.
/// The poll and the `kill` wait each fail with `ECHILD`, as the case
/// asserts, and the deadline reap's wait fails the same way while `SIGCHLD`
/// stays ignored. After
/// the failed poll of a released child the supervisor's count of `SIGKILL`
/// attempts reads zero. After each of the other two failed waits it reads
/// one, the kill of the running child, so a drop after a failed wait adds
/// none. The case asserts the release after `finish` has polled the child,
/// so a release that misses the deadline drops a supervisor that has
/// already attempted to wait for its child. When the `pass` child that
/// `stalling` starts reports `passing` and ends, `stalling` panics after its
/// `finish` call fails with `ECHILD`, and the count for that failed setup
/// reads zero.
///
/// A `kill` of a released child fails with `ESRCH`, and that refused attempt
/// is the sole signal attempt `refused` counts across the `kill` call and
/// the unwinding of its panic.
fn signals_behind_a_failed_wait() {
    // SAFETY: `SIG_IGN` selects the kernel's ignore disposition for
    // `SIGCHLD`. It holds for this process, which runs only this case, and
    // for the children it spawns. Only the thread running this case waits
    // for children.
    let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
    assert_ne!(previous, libc::SIG_ERR, "ignore SIGCHLD");
    let child = control("pass");
    let until = Instant::now() + DEADLINE;
    let pid = child.id();
    let (first, poll) = attempts(|| finished_once(child, until, || reaped(pid)));
    let (released_in_time, polled) = first.expect("the release wait and the poll return");
    assert!(
        released_in_time,
        "the kernel kept child {pid} past {DEADLINE:?}"
    );
    let late = control("pass");
    let late_pid = late.id();
    let late_released = within(until, || reaped(late_pid));
    let (late, unseen) = attempts(|| finished_once(late, Instant::now() + STALL, || false));
    assert!(
        late_released,
        "the kernel kept child {late_pid} past {DEADLINE:?}"
    );
    let (hold, ended, member) = leading(until);
    let ended_pid = ended.id();
    let pinned = within(until, || reaped(ended_pid)) && holds(member, ended_pid);
    let (ended, refused) = attempts(|| {
        if pinned {
            ended.kill()
        } else {
            ended.finish(until)
        }
    });
    let held = holds(member, ended_pid);
    drop(hold);
    let member_ended = within(until, || {
        reaped(member) || stat(member).is_some_and(|(state, _)| state == "Z")
    });
    assert!(
        pinned,
        "child {ended_pid} is released by {DEADLINE:?} with member {member} in its group"
    );
    assert!(
        held,
        "member {member} stays in group {ended_pid} through the kill"
    );
    assert!(member_ended, "member {member} ends once its pipe closes");
    let killed = stalling("stall", until);
    let killed_pid = killed.id();
    let (killed, kill) = attempts(|| killed.kill());
    let stalled = stalling("stall", until);
    let (stalled, deadline) = attempts(|| stalled.finish(Instant::now() + STALL));
    assert!(
        ignores_sigchld(),
        "SIGCHLD stays ignored through the wait of the deadline leg"
    );
    let (unready, setup) = attempts(|| stalling("pass", until));
    assert!(
        ignores_sigchld(),
        "SIGCHLD stays ignored through the waits of every leg"
    );
    // SAFETY: the successful first `signal` call returned `previous` as the
    // prior `SIGCHLD` handler or disposition.
    let restored = unsafe { libc::signal(libc::SIGCHLD, previous) };
    assert_ne!(restored, libc::SIG_ERR, "restore SIGCHLD");
    exact_child::report(&format!("signals behind a failed poll {poll}"));
    exact_child::report(&format!("signals behind an unseen release {unseen}"));
    exact_child::report(&format!("signals behind a refused kill {refused}"));
    exact_child::report(&format!("signals behind a failed wait of kill {kill}"));
    exact_child::report(&format!(
        "signals behind a failed wait at the deadline {deadline}"
    ));
    exact_child::report(&format!("signals behind a failed setup {setup}"));
    let echild = std::io::Error::from_raw_os_error(libc::ECHILD);
    let polled = polled.expect_err("the poll of a released child fails");
    assert_eq!(
        panic_text(&*polled),
        format!("wait for child {pid}: {echild}")
    );
    let (seen, late) = late.expect("a release wait that runs out returns");
    assert!(!seen, "a probe that reads no release runs out");
    let late = late.expect_err("the poll of a released child fails");
    assert_eq!(
        panic_text(&*late),
        format!("wait for child {late_pid}: {echild}")
    );
    let esrch = std::io::Error::from_raw_os_error(libc::ESRCH);
    let ended = ended.expect_err("the kill of a released child fails");
    assert_eq!(
        panic_text(&*ended),
        format!("kill child {ended_pid}: {esrch}")
    );
    let killed = killed.expect_err("the wait of kill fails");
    assert_eq!(
        panic_text(&*killed),
        format!("wait for child {killed_pid}: {echild}")
    );
    let stalled = stalled.expect("a failed wait at the deadline returns");
    assert!(matches!(stalled, Outcome::Stalled { .. }), "{stalled:?}");
    let Err(unready) = unready else {
        panic!("a child that reports `passing` reads as stalling");
    };
    let unready = panic_text(&*unready);
    assert!(
        unready.contains("Some(\"passing\")") && unready.contains(&echild.to_string()),
        "{unready}"
    );
    assert_eq!(
        (poll, unseen, refused, kill, deadline, setup),
        (0, 0, 1, 1, 1, 0),
        "the supervisor signalled a child behind a failed wait or a refused kill"
    );
}

/// The count includes the `SIGKILL` attempts of a drop during the unwind.
fn attempts<T>(run: impl FnOnce() -> T) -> (std::thread::Result<T>, u64) {
    let before = exact_child::signals_sent();
    let result = panic::catch_unwind(AssertUnwindSafe(run));
    (result, exact_child::signals_sent().saturating_sub(before))
}

/// Bit `n - 1` of the `SigIgn` mask in a process's `/proc` status is set
/// while the process ignores signal `n`.
fn ignores_sigchld() -> bool {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .unwrap();
    let mask = u64::from_str_radix(mask.trim(), 16).unwrap();
    mask & (1 << (libc::SIGCHLD - 1)) != 0
}

/// On a report mismatch, `stalling` calls `finish` before panicking so
/// `Drop` runs after the wait attempt.
fn stalling(scenario: &str, until: Instant) -> ExactChild {
    let mut child = control(scenario);
    let reports = [child.next_report(until), child.next_report(until)];
    if reports != [Some(entered(CONTROL)), Some("stalling".into())] {
        let end = panic::catch_unwind(AssertUnwindSafe(|| child.finish(until)))
            .map_err(|payload| panic_text(&*payload).to_owned());
        panic!("a stall child reported {reports:?} and ended {end:?}");
    }
    child
}

/// With the default `SIGCHLD` disposition each wait returns the child's
/// status. A child that ends by itself draws no signal. `kill`, the
/// deadline's reap and the drop of a running child each count one signal,
/// sent before the wait, so a count of one after a failed wait of `kill` is
/// that same signal.
#[test]
fn each_kill_counts_one_signal_and_a_returned_status_ends_them() {
    let until = Instant::now() + DEADLINE;
    let (ended, own_end) = attempts(|| control("pass").finish(until));
    let (killed, kill) = attempts(|| stalling("stall", until).kill());
    let (stalled, deadline) = attempts(|| stalling("stall", until).finish(Instant::now() + STALL));
    let (started, dropped) = attempts(|| drop(stalling("stall", until)));
    started.expect("a stall child starts and is dropped");
    assert!(matches!(ended, Ok(Outcome::Completed { .. })), "{ended:?}");
    assert!(
        matches!(
            killed,
            Ok(Outcome::Crashed {
                signal: libc::SIGKILL,
                ..
            })
        ),
        "{killed:?}"
    );
    assert!(
        matches!(stalled, Ok(Outcome::Stalled { .. })),
        "{stalled:?}"
    );
    assert_eq!(
        (own_end, kill, deadline, dropped),
        (0, 1, 1, 1),
        "the supervisor's signals to a child whose waits return its status"
    );
}

#[test]
fn a_passing_child_completes_is_credited_and_is_reaped() {
    let child = control("pass");
    let pid = child.id();
    let outcome = child.finish(Instant::now() + DEADLINE);
    let Outcome::Completed { reports } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*reports, [entered(CONTROL), "passing".into()]);
    assert!(credited(CONTROL, &outcome));
    assert!(
        !credited("exact_child_tests::another_case", &outcome),
        "a completed child that entered another case's body credits only that case"
    );
    assert!(reaped(pid));
}

#[test]
fn a_passing_child_preserves_its_stderr_for_the_sanitizer_judge() {
    let child = control("diagnostic");
    let pid = child.id();
    let (outcome, stderr) = child.finish_observed(Instant::now() + DEADLINE);
    assert!(credited(CONTROL, &outcome));
    assert_eq!(stderr, ["passing child diagnostic"]);
    assert!(reaped(pid));
}

#[test]
fn a_selector_matching_no_test_fails_though_the_child_exits_zero() {
    let id = "exact_child_tests::no_such_test";
    let child = ExactChild::spawn(id, &[]).unwrap();
    let pid = child.id();
    let outcome = child.finish(Instant::now() + DEADLINE);
    let Outcome::Failed { status, stdout, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert!(status.success(), "{outcome:?}");
    assert!(
        stdout.iter().any(|line| line == "running 0 tests"),
        "{outcome:?}"
    );
    assert!(!credited(id, &outcome));
    assert!(reaped(pid));
}

#[test]
fn a_test_that_declares_another_id_panics_before_it_spawns() {
    let declared = panic::catch_unwind(|| {
        exact_child::run(CONTROL, DEADLINE, || {});
    })
    .unwrap_err();
    let message = panic_text(&*declared);
    assert!(message.contains("declares another ID"), "{message}");
}

#[test]
fn a_child_that_exits_nonzero_or_fails_its_test_fails() {
    for (scenario, code) in [("exit", 3), ("panic", 101)] {
        let child = control(scenario);
        let pid = child.id();
        let outcome = child.finish(Instant::now() + DEADLINE);
        let Outcome::Failed { status, .. } = &outcome else {
            panic!("{scenario}: {outcome:?}");
        };
        assert_eq!(status.code(), Some(code), "{scenario}: {outcome:?}");
        assert!(!credited(CONTROL, &outcome), "{scenario}");
        assert!(reaped(pid), "{scenario}");
    }
}

#[test]
fn a_crashing_child_reports_its_signal() {
    let child = control("crash");
    let pid = child.id();
    let outcome = child.finish(Instant::now() + DEADLINE);
    let Outcome::Crashed { signal, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*signal, libc::SIGABRT);
    assert!(!credited(CONTROL, &outcome));
    assert!(reaped(pid));
}

#[test]
fn a_stalled_child_is_witnessed_then_killed_and_reaped_at_its_deadline() {
    let mut child = control("stall");
    let pid = child.id();
    let until = Instant::now() + DEADLINE;
    assert_eq!(child.next_report(until), Some(entered(CONTROL)));
    assert_eq!(child.next_report(until).as_deref(), Some("stalling"));
    assert!(!reaped(pid), "the stalled child is still running");
    let outcome = child.finish(Instant::now() + Duration::from_millis(200));
    let Outcome::Stalled { reports, .. } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(*reports, [entered(CONTROL), "stalling".into()]);
    let transcript = format!("{outcome:?}");
    assert!(
        transcript.contains("stall marker on stdout"),
        "{transcript}"
    );
    assert!(
        transcript.contains("stall marker on stderr"),
        "{transcript}"
    );
    assert!(!credited(CONTROL, &outcome));
    assert!(reaped(pid));
}

#[test]
fn a_killed_child_is_reaped_and_keeps_its_transcript() {
    let mut child = control("stall");
    let pid = child.id();
    let until = Instant::now() + DEADLINE;
    assert_eq!(child.next_report(until), Some(entered(CONTROL)));
    assert_eq!(child.next_report(until).as_deref(), Some("stalling"));
    let outcome = child.kill();
    assert!(reaped(pid));
    let Outcome::Crashed {
        signal,
        stdout,
        stderr,
    } = &outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(*signal, libc::SIGKILL);
    assert!(
        stdout.iter().any(|line| line.contains("stalling")),
        "{outcome:?}"
    );
    assert!(
        stdout
            .iter()
            .any(|line| line.contains("stall marker on stdout")),
        "{outcome:?}"
    );
    assert!(
        stderr
            .iter()
            .any(|line| line.contains("stall marker on stderr")),
        "{outcome:?}"
    );
}

#[test]
fn a_dropped_supervisor_kills_and_reaps_its_running_child() {
    let mut child = control("stall");
    let pid = child.id();
    let until = Instant::now() + DEADLINE;
    assert_eq!(child.next_report(until), Some(entered(CONTROL)));
    assert_eq!(child.next_report(until).as_deref(), Some("stalling"));
    assert!(!reaped(pid), "the stalled child is still running");
    drop(child);
    assert!(reaped(pid));
}

#[test]
fn a_child_holds_no_descriptor_of_a_lock_its_parent_holds() {
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "exact-child-locks", 0o700);
    let lock = DeviceLock::acquire(&dir, "0000:00:1f.0").unwrap();
    let outcome = ExactChild::spawn(
        CONTROL,
        &[(SCENARIO, "locks"), (LOCKS, dir.to_str().unwrap())],
    )
    .unwrap()
    .finish(Instant::now() + DEADLINE);
    drop(lock);
    fs::remove_dir_all(&dir).unwrap();
    let Outcome::Completed { reports } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        reports.last().map(String::as_str),
        Some("lock descriptors 0 refused true"),
        "the parent's lock stays held by the parent alone"
    );
}

#[test]
fn no_signal_follows_a_failed_wait_for_a_child() {
    let child = control("released");
    let pid = child.id();
    let spawned = Instant::now();
    let outcome = child.finish(spawned + OUTER);
    let Outcome::Completed { reports } = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        *reports,
        [
            entered(CONTROL),
            "signals behind a failed poll 0".into(),
            "signals behind an unseen release 0".into(),
            "signals behind a refused kill 1".into(),
            "signals behind a failed wait of kill 1".into(),
            "signals behind a failed wait at the deadline 1".into(),
            "signals behind a failed setup 0".into(),
        ],
        "{outcome:?}"
    );
    assert!(credited(CONTROL, &outcome));
    assert!(reaped(pid));
}
