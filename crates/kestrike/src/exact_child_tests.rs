//! The exact-child supervisor credits only a child's completed one-test run
//! and reaps every child it starts while its waits succeed, whichever way
//! the child ends.

use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::bind::DeviceLock;
use crate::bind::fixture::{Live, with_non_utf8_base};
use crate::bind::tool_tests::errno_action;
use crate::exact_child::{self, ExactChild, Outcome, credited, entered};

const CONTROL: &str = "exact_child_tests::a_control_child";
const SCENARIO: &str = "KESTRIKE_EXACT_CHILD_SCENARIO";
const LOCKS: &str = "KESTRIKE_EXACT_CHILD_LOCKS";
const DEADLINE: Duration = Duration::from_secs(60);
/// `JOIN` bounds a `lead` child's wait for its parent to join its process
/// group.
const JOIN: Duration = Duration::from_secs(30);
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
        Ok("fill") => {
            fill();
            exact_child::report("passing");
        }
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
            let dir = PathBuf::from(std::env::var_os(LOCKS).unwrap());
            let lock = fs::canonicalize(dir.join("0000:00:1f.0.lock")).unwrap();
            let held = fs::read_dir("/proc/self/fd")
                .unwrap()
                .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
                .filter(|target| *target == lock)
                .count();
            let refused = DeviceLock::acquire(&dir, "0000:00:1f.0")
                .is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock);
            exact_child::report(&format!("lock descriptors {held} refused {refused}"));
        }
        Ok("released") => exact_child::on_the_caller(signals_behind_a_failed_wait),
        Ok("filtered") => exact_child::on_the_caller(signals_under_filters),
        Ok("lead") => lead(),
        other => panic!("unknown scenario {other:?}"),
    }
}

/// `fill` writes one byte more than its stderr pipe holds. The supervisor
/// reads that pipe only after `ExactChild::spawn` has made its first wait, so
/// a `fill` child is still running at that wait.
fn fill() {
    // SAFETY: `fcntl` with `F_GETPIPE_SZ` takes a descriptor and touches no
    // memory.
    let capacity = unsafe { libc::fcntl(libc::STDERR_FILENO, libc::F_GETPIPE_SZ) };
    let Ok(capacity) = usize::try_from(capacity) else {
        panic!(
            "read the capacity of the stderr pipe: {}",
            std::io::Error::last_os_error()
        );
    };
    let mut line = vec![b' '; capacity];
    line.push(b'\n');
    std::io::stderr().write_all(&line).unwrap();
}

/// `lead` makes its process the leader of a new process group, reports, and
/// exits once its parent has joined that group.
fn lead() {
    // SAFETY: `setpgid` takes two integers and touches no memory. Zeros make
    // the calling process the leader of a new process group.
    let led = unsafe { libc::setpgid(0, 0) };
    assert_eq!(led, 0, "setpgid: {}", std::io::Error::last_os_error());
    exact_child::report("leading");
    // SAFETY: `getppid`, `getpgid` and `getpid` take at most one integer and
    // touch no memory.
    let joined = within(Instant::now() + JOIN, || unsafe {
        libc::getpgid(libc::getppid()) == libc::getpid()
    });
    assert!(
        joined,
        "the parent joins this process's group within {JOIN:?}"
    );
}

fn group() -> libc::pid_t {
    // SAFETY: `getpgid` takes one integer and touches no memory. Zero names
    // the calling process.
    unsafe { libc::getpgid(0) }
}

/// The kernel keeps a process ID allocated while a process group of that
/// number has a member.
fn join(group: libc::pid_t) -> bool {
    // SAFETY: `setpgid` takes two integers and touches no memory. It moves
    // the calling process into `group`.
    unsafe { libc::setpgid(0, group) == 0 }
}

fn control(scenario: &str) -> ExactChild {
    ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new(scenario))]).unwrap()
}

/// A process keeps its `/proc` entry, as a zombie, until its parent collects
/// its exit status.
fn reaped(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}"))
        .try_exists()
        .unwrap_or_else(|error| panic!("look up /proc/{pid}: {error}"))
}

/// Once the kernel releases a child's process ID, another process can take
/// that number. `released` returns `true` when `/proc/<pid>/stat` is absent
/// or vanishes during the read, or when its fourth field, the parent's
/// process ID, names another process than this one. An entry whose parent
/// is this process reads as the polled child, so a caller polls only while
/// this process has no other child.
fn released(pid: u32) -> bool {
    released_in(pid, fs::read(format!("/proc/{pid}/stat")))
}

fn released_in(pid: u32, read: std::io::Result<Vec<u8>>) -> bool {
    let stat = match read {
        Ok(stat) => stat,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ESRCH) =>
        {
            return true;
        }
        Err(error) => panic!("look up /proc/{pid}/stat: {error}"),
    };
    let parent = parent_in(&stat).unwrap_or_else(|| {
        panic!(
            "read the parent in /proc/{pid}/stat: {:?}",
            String::from_utf8_lossy(&stat)
        )
    });
    parent != std::process::id()
}

/// The command name in `/proc/<pid>/stat` can contain non-UTF-8 bytes,
/// spaces and `)`, so the final `)` marks the end of the name.
fn parent_in(stat: &[u8]) -> Option<u32> {
    let close = stat.iter().rposition(|byte| *byte == b')')?;
    let fields = std::str::from_utf8(&stat[close + 1..]).ok()?;
    fields.split_ascii_whitespace().nth(1)?.parse().ok()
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

fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default()
}

/// The control child runs only this case, with `SIGCHLD` ignored, so the
/// kernel reaps each supervised child that ends. It releases the child's
/// process ID unless a process group of that number still has a member.
/// The poll and the `kill` wait each fail with `ECHILD`, as the case
/// asserts, and the deadline reap's wait fails the same way while `SIGCHLD`
/// stays ignored. After
/// the failed poll of a released child the supervisor's count of `SIGKILL`
/// attempts reads zero. After each of the other two failed waits it reads
/// one, the kill of the running child, so a drop after a failed wait adds
/// none. A `finish` called after its deadline polls the released child
/// before it would kill it, so that poll fails with `ECHILD` and the count
/// reads zero. The case asserts the release after `finish` has polled the
/// child, so a release that misses the deadline drops a supervisor that has
/// already attempted to wait for its child. When the `fill` child that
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
    let child = control("fill");
    let until = Instant::now() + DEADLINE;
    let pid = child.id();
    let (first, poll) = attempts(|| {
        let seen = within(until, || released(pid));
        let end = panic::catch_unwind(AssertUnwindSafe(|| child.finish(until)));
        (seen, end)
    });
    let (released_in_time, polled) = first.expect("the release wait and the poll return");
    assert!(
        released_in_time,
        "the kernel kept child {pid} past {DEADLINE:?}"
    );
    let late = control("fill");
    let late_pid = late.id();
    let late_released = within(until, || released(late_pid));
    let (late, unseen) = attempts(|| {
        let expired = Instant::now();
        late.finish(expired)
    });
    assert!(
        late_released,
        "the kernel kept child {late_pid} past {DEADLINE:?}"
    );
    let mut ended = control("lead");
    let ended_pid = ended.id();
    let reports = [ended.next_report(until), ended.next_report(until)];
    let own = group();
    let pinned = reports == [Some(entered(CONTROL)), Some("leading".into())]
        && libc::pid_t::try_from(ended_pid).is_ok_and(|leader| {
            join(leader) && within(until, || released(ended_pid)) && group() == leader
        });
    let (ended, refused) = attempts(|| {
        if pinned {
            ended.kill()
        } else {
            ended.finish(until)
        }
    });
    let back = join(own) && group() == own;
    assert!(back, "this process stands in group {own} again");
    assert!(
        pinned,
        "child {ended_pid} reported {reports:?} and is reaped by {DEADLINE:?} with this process in its group"
    );
    let killed = stalling("stall", until);
    let killed_pid = killed.id();
    let (killed, kill) = attempts(|| killed.kill());
    let stalled = stalling("stall", until);
    let (stalled, deadline) = attempts(|| stalled.finish(Instant::now() + STALL));
    assert!(
        ignores_sigchld(),
        "SIGCHLD stays ignored through the wait of the deadline leg"
    );
    let (unready, setup) = attempts(|| stalling("fill", until));
    let unwaited = control("fill");
    let unwaited_pid = unwaited.id();
    let unwaited_released = within(until, || released(unwaited_pid));
    let (unwaited, drop_ahead) = attempts(|| drop(unwaited));
    assert!(
        unwaited_released,
        "the kernel kept child {unwaited_pid} past {DEADLINE:?}"
    );
    unwaited.expect("a drop ahead of any wait returns");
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
    exact_child::report(&format!(
        "signals behind a drop ahead of any wait {drop_ahead}"
    ));
    let echild = std::io::Error::from_raw_os_error(libc::ECHILD);
    let polled = polled.expect_err("the poll of a released child fails");
    assert_eq!(
        panic_text(&*polled),
        format!("wait for child {pid}: {echild}")
    );
    let late = late.expect_err("the poll of a released child fails");
    assert_eq!(
        panic_text(&*late),
        format!("wait for child {late_pid}: {echild}")
    );
    let esrch = std::io::Error::from_raw_os_error(libc::ESRCH);
    let ended = ended.expect_err("the kill of a reaped child fails");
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
        (poll, unseen, refused, kill, deadline, setup, drop_ahead),
        (0, 0, 1, 1, 1, 0, 1),
        "the supervisor signalled a child behind a failed wait or a refused kill, or a drop ahead of any wait made other than one attempt"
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
/// `Drop` runs after the wait attempt. Its caller reads `until` ahead of the
/// spawn: a control child runs one case, so no other membership lives in its
/// process and the spawn waits for none.
fn stalling(scenario: &str, until: Instant) -> ExactChild {
    reporting(control(scenario), until)
}

/// A `stall` child of a case that runs beside other cases. Its spawn waits
/// until no fixture or test membership of the process lives, which is the
/// other cases' time, so `DEADLINE` bounds the child's two reports from the
/// spawn's return.
fn stall_child() -> ExactChild {
    let child = control("stall");
    reporting(child, Instant::now() + DEADLINE)
}

/// Holds `child` to the two reports of a stalling child by `until`, with the
/// mismatch that `stalling` states.
fn reporting(mut child: ExactChild, until: Instant) -> ExactChild {
    let reports = [child.next_report(until), child.next_report(until)];
    if reports != [Some(entered(CONTROL)), Some("stalling".into())] {
        let end = panic::catch_unwind(AssertUnwindSafe(|| child.finish(until)))
            .map_err(|payload| panic_text(&*payload).to_owned());
        panic!("a stall child reported {reports:?} and ended {end:?}");
    }
    child
}

/// `BY_PROCESS_ID` groups the signal calls that take a process or thread ID
/// with `pidfd_open`, which turns a process ID into a descriptor.
const BY_PROCESS_ID: [libc::c_long; 6] = [
    libc::SYS_kill,
    libc::SYS_tkill,
    libc::SYS_tgkill,
    libc::SYS_rt_sigqueueinfo,
    libc::SYS_rt_tgsigqueueinfo,
    libc::SYS_pidfd_open,
];

/// `answered` installs a seccomp filter on the calling thread. The filter
/// returns `verdict` for each system call in `calls` and allows every other
/// system call.
fn answered(calls: &[libc::c_long], verdict: u32) {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: u16::try_from(code).unwrap(),
        jt: 0,
        jf: 0,
        k,
    };
    // `seccomp_data` holds the system call's number at offset 0. Each
    // comparison jumps to the last statement, which returns `verdict`, when
    // the number equals its call.
    let mut filter = vec![statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0)];
    for (to_verdict, call) in (1..=calls.len()).rev().zip(calls) {
        filter.push(libc::sock_filter {
            jt: u8::try_from(to_verdict).unwrap(),
            k: u32::try_from(*call).unwrap(),
            ..statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0)
        });
    }
    filter.push(statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW));
    filter.push(statement(libc::BPF_RET, verdict));
    crate::seccomp::install(&filter, 0);
}

fn failed_spawn() -> (std::io::ErrorKind, String, u64) {
    let (spawned, signals) =
        attempts(|| ExactChild::spawn(CONTROL, &[(SCENARIO, OsStr::new("pass"))]));
    let Some(error) = spawned.expect("a spawn returns").err() else {
        panic!("a spawn whose creation or wait fails returns a supervisor");
    };
    (error.kind(), error.to_string(), signals)
}

/// The state field of a process's `/proc` stat follows the command name's
/// closing parenthesis and reads `Z` from the process's end until its
/// parent collects its exit status.
fn zombie(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with('Z'))
    })
}

fn signals_under_filters() {
    // The worker thread isolates the spawn-failure filters from the signal
    // legs, and its supervisors start on it, under its filters.
    let (wait, creation) = std::thread::spawn(|| {
        exact_child::on_the_caller(|| {
            answered(&[libc::SYS_waitid], errno_action(libc::ECHILD));
            let wait = failed_spawn();
            answered(&[libc::SYS_clone3], errno_action(libc::EAGAIN));
            (wait, failed_spawn())
        })
    })
    .join()
    .expect("both spawns fail");
    let echild = std::io::Error::from_raw_os_error(libc::ECHILD);
    let eagain = std::io::Error::from_raw_os_error(libc::EAGAIN);
    let esrch = std::io::Error::from_raw_os_error(libc::ESRCH);
    let eperm = std::io::Error::from_raw_os_error(libc::EPERM);
    assert!(
        wait.0 == echild.kind()
            && wait.1.starts_with("the creation of child ")
            && wait.1.ends_with(&format!(
                ", through which no wait finds the child: {echild}"
            )),
        "{wait:?}"
    );
    assert_eq!(
        (creation.0, creation.1.as_str()),
        (eagain.kind(), eagain.to_string().as_str())
    );

    let until = Instant::now() + DEADLINE;
    let [killed, stalled, dropped] = [(); 3].map(|()| stalling("stall", until));
    let [eperm_drop, eperm_kill, esrch_drop, esrch_kill] = [(); 4].map(|()| control("fill"));
    let running = [killed.id(), stalled.id(), dropped.id()];
    let refused = [eperm_drop.id(), eperm_kill.id()];
    let exited = [esrch_drop.id(), esrch_kill.id()];

    answered(&BY_PROCESS_ID, libc::SECCOMP_RET_KILL_PROCESS);
    let (killed, kill) = attempts(|| killed.kill());
    let (stalled, deadline) = attempts(|| stalled.finish(Instant::now() + STALL));
    let (_, drop_running) = attempts(|| drop(dropped));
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
        running.map(reaped),
        [true; 3],
        "a signal through the descriptor ends each running child, and its wait reaps it"
    );

    answered(&[libc::SYS_pidfd_send_signal], errno_action(libc::EPERM));
    let (_, eperm_dropped) = attempts(|| drop(eperm_drop));
    let (eperm_killed, eperm_kills) = attempts(|| eperm_kill.kill());
    let eperm_killed = eperm_killed.expect_err("a kill refused with EPERM fails");
    assert_eq!(
        panic_text(&*eperm_killed),
        format!("kill child {}: {eperm}", refused[1])
    );
    assert_eq!(
        refused.map(reaped),
        [true; 2],
        "a wait follows a signal refused with EPERM"
    );

    answered(&[libc::SYS_pidfd_send_signal], errno_action(libc::ESRCH));
    assert!(
        within(until, || exited.iter().all(|pid| zombie(*pid))),
        "premise: children {exited:?} end by {DEADLINE:?}"
    );
    let (_, esrch_dropped) = attempts(|| drop(esrch_drop));
    let (esrch_killed, esrch_kills) = attempts(|| esrch_kill.kill());
    let esrch_killed = esrch_killed.expect_err("a kill refused with ESRCH fails");
    assert_eq!(
        panic_text(&*esrch_killed),
        format!("kill child {}: {esrch}", exited[1])
    );
    assert_eq!(
        exited.map(reaped),
        [true; 2],
        "a wait follows a signal refused with ESRCH"
    );

    exact_child::report(&format!(
        "signals behind a spawn failed at its wait and at its creation {} {}",
        wait.2, creation.2
    ));
    exact_child::report(&format!(
        "signals of a kill, a deadline and a drop through the descriptor {kill} {deadline} {drop_running}"
    ));
    exact_child::report(&format!(
        "signals of a drop and a kill refused with EPERM {eperm_dropped} {eperm_kills}"
    ));
    exact_child::report(&format!(
        "signals of a drop and a kill refused with ESRCH {esrch_dropped} {esrch_kills}"
    ));
}

/// With the default `SIGCHLD` disposition each wait returns the child's
/// status. A child that ends by itself draws no signal. `kill`, the
/// deadline's reap and the drop of a running child each count one signal,
/// sent before the wait, so a count of one after a failed wait of `kill` is
/// that same signal.
///
/// The `filtered` control child checks that a kill, a deadline, and a drop
/// each send one signal through the descriptor.
///
/// Each leg's bound is read behind its spawn's return, so it spans that
/// child's own start and reports and no wait for another case's membership.
///
/// The case counts the signals of its own thread, so its supervisors start
/// and end on that thread.
#[test]
fn each_kill_counts_one_signal_and_a_returned_status_ends_them() {
    exact_child::on_the_caller(kills_counted_on_the_caller);
}

fn kills_counted_on_the_caller() {
    let (ended, own_end) = attempts(|| control("pass").finish(Instant::now() + DEADLINE));
    let (killed, kill) = attempts(|| stall_child().kill());
    let (stalled, deadline) = attempts(|| stall_child().finish(Instant::now() + STALL));
    let (started, dropped) = attempts(|| drop(stall_child()));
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
    let filtered = control("filtered").finish(Instant::now() + OUTER);
    let Outcome::Completed { reports } = &filtered else {
        panic!("{filtered:?}");
    };
    assert_eq!(
        *reports,
        [
            entered(CONTROL),
            "signals behind a spawn failed at its wait and at its creation 0 0".into(),
            "signals of a kill, a deadline and a drop through the descriptor 1 1 1".into(),
            "signals of a drop and a kill refused with EPERM 1 2".into(),
            "signals of a drop and a kill refused with ESRCH 1 1".into(),
        ],
        "{filtered:?}"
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

const PROBE: &str = "KESTRIKE_EXACT_CHILD_PROBE";

/// Starts test `id` of this executable with [`PROBE`] set to `standing`. `unmarked` runs the spawner's one-case
/// command line under `env -u EXACT_CHILD`. In `marked`, the marker names `id` and the arguments select `id`
/// alone. In `beside`, a shell appends [`CONTROL`] to that command line, so the arguments select two cases;
/// [`CONTROL`] returns at once there because the marker names `id`.
fn probe(id: &str, standing: &str) -> ExactChild {
    let env = [(PROBE, OsStr::new(standing))];
    let started = match standing {
        "unmarked" => ExactChild::spawn_under("env", &["-u", "EXACT_CHILD"], id, &env),
        "marked" => ExactChild::spawn(id, &env),
        "beside" => ExactChild::spawn_under("sh", &["-c", r#"exec "$@" "$0""#, CONTROL], id, &env),
        other => panic!("no probe stands as {other}"),
    };
    started.unwrap_or_else(|error| panic!("start the {standing} probe: {error}"))
}

/// `probed` assigns `(1, 0)` to `Completed` and parses the passed and failed counts from the summary line of
/// `Failed` stdout. It preserves report order. Every other outcome, and a `Failed` with no summary line, is
/// `None`.
fn probed(outcome: &Outcome) -> Option<((u32, u32), Vec<String>)> {
    let (status, stdout) = match outcome {
        Outcome::Completed { reports } => return Some(((1, 0), reports.clone())),
        Outcome::Failed { status, stdout, .. } => (status, stdout),
        _ => return None,
    };
    let counts: (u32, u32) = stdout.iter().find_map(|line| {
        let (_, counts) = line.strip_prefix("test result: ")?.split_once(". ")?;
        let (passed, rest) = counts.split_once(" passed; ")?;
        let (failed, _) = rest.split_once(" failed; ")?;
        Some((passed.parse().ok()?, failed.parse().ok()?))
    })?;
    if counts == (1, 0) || status.success() != (counts.1 == 0) {
        return None;
    }
    let reports = stdout
        .iter()
        .filter_map(|line| line.split_once("exact child: "))
        .map(|(_, report)| report.to_owned());
    Some((counts, reports.collect()))
}

#[test]
fn probed_takes_a_one_case_pass_from_a_completed_outcome_alone() {
    use std::os::unix::process::ExitStatusExt;
    let failed = |code: i32, summary: &str| Outcome::Failed {
        status: std::process::ExitStatus::from_raw(code << 8),
        stdout: vec![format!("test result: {summary}")],
        stderr: Vec::new(),
    };
    let rest = "0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
    let one = format!("ok. 1 passed; 0 failed; {rest}");
    let two = format!("ok. 2 passed; 0 failed; {rest}");
    let mixed = format!("FAILED. 1 passed; 1 failed; {rest}");
    let read = [
        (1, &one, None),
        (0, &one, None),
        (101, &two, None),
        (0, &mixed, None),
        (0, &two, Some(((2, 0), Vec::new()))),
        (101, &mixed, Some(((1, 1), Vec::new()))),
    ];
    for (code, summary, expected) in read {
        assert_eq!(
            probed(&failed(code, summary)),
            expected,
            "{code}: {summary}"
        );
    }
}

#[test]
fn child_only_returns_in_a_marked_process_of_one_case_and_panics_in_every_other() {
    const ID: &str = "exact_child_tests::child_only_returns_in_a_marked_process_of_one_case_and_panics_in_every_other";
    if std::env::var_os(PROBE).is_some() {
        let refused = panic::catch_unwind(exact_child::child_only).err();
        let answer = match refused.as_ref().map(|refused| panic_text(&**refused)) {
            None => "returned",
            Some(text) if text.contains("belongs in a one-case child") => "refused",
            Some(_) => "panicked with another text",
        };
        let marker = exact_child::is_child(ID);
        exact_child::report(&format!("marker {marker} child_only {answer}"));
        return;
    }
    let stated = [
        ("unmarked", false, 1, "refused"),
        ("marked", true, 1, "returned"),
        ("beside", true, 2, "refused"),
    ];
    for (standing, marker, cases, answer) in stated {
        let outcome = probe(ID, standing).finish(Instant::now() + DEADLINE);
        let report = format!("marker {marker} child_only {answer}");
        assert_eq!(
            probed(&outcome),
            Some(((cases, 0), vec![report])),
            "{standing}: {outcome:?}"
        );
    }
}

#[test]
fn run_enters_its_body_in_a_marked_process_of_one_case_and_in_none_of_two() {
    const ID: &str =
        "exact_child_tests::run_enters_its_body_in_a_marked_process_of_one_case_and_in_none_of_two";
    const BODY: &str = "the body ran";
    if std::env::var_os(PROBE).is_some() {
        exact_child::run(ID, DEADLINE, || exact_child::report(BODY));
        return;
    }
    let alone = probe(ID, "marked").finish(Instant::now() + DEADLINE);
    assert_eq!(
        probed(&alone),
        Some(((1, 0), vec![entered(ID), BODY.to_owned()])),
        "{alone:?}"
    );
    let (beside, stderr) = probe(ID, "beside").finish_observed(Instant::now() + DEADLINE);
    assert_eq!(
        probed(&beside),
        Some(((1, 1), vec![entered(ID)])),
        "{beside:?}"
    );
    let refusal = |line: &String| line.contains("belongs in a one-case child");
    assert!(stderr.iter().any(refusal), "{beside:?}");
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
fn released_reads_a_running_child_as_held_and_any_other_entry_or_none_as_released() {
    assert!(
        released(std::process::id()),
        "this process's entry names another parent"
    );
    let child = stall_child();
    let pid = child.id();
    let held = !released(pid);
    let outcome = child.kill();
    assert!(held, "the stalled child {pid} runs as this process's child");
    assert!(
        matches!(
            outcome,
            Outcome::Crashed {
                signal: libc::SIGKILL,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert!(released(pid), "the killed child {pid} is reaped");
}

#[test]
fn the_parent_is_read_behind_the_last_parenthesis_of_the_command_name() {
    assert_eq!(parent_in(b"7 (a) b\xff c) S 42 7 7 0"), Some(42));
    assert_eq!(parent_in(b"7 (a) S"), None);
    assert_eq!(parent_in(b"7 42 S 42"), None);
    fs::write("/proc/thread-self/comm", b"a) b\xff c").unwrap();
    let thread = fs::read_link("/proc/thread-self").unwrap();
    let thread = thread.to_str().unwrap().rsplit('/').next().unwrap();
    let thread = thread.parse().unwrap();
    assert!(released(thread), "this thread's entry names another parent");
}

#[test]
fn released_reads_each_lookup_outcome_and_parent() {
    let own = std::process::id();
    let parent = std::os::unix::process::parent_id();
    let line = |state: char, parent: u32| {
        let mut stat = b"7 (a) b\xff c) ".to_vec();
        stat.extend(format!("{state} {parent} 7 7 0").bytes());
        Ok(stat)
    };
    let held = ['S', 'Z'].map(|state| released_in(7, line(state, own)));
    assert_eq!(held, [false; 2], "this process's child holds 7");
    let others = (1..=3)
        .map(|n| own.wrapping_add(n))
        .filter(|p| *p != parent);
    for other in others.take(2) {
        assert!(released_in(7, line('S', other)), "parent {other} holds 7");
    }
    for gone in [libc::ENOENT, libc::ESRCH] {
        let error = std::io::Error::from_raw_os_error(gone);
        assert!(released_in(7, Err(error)), "errno {gone}");
    }
    let refused = panic::catch_unwind(|| {
        released_in(7, Err(std::io::Error::from_raw_os_error(libc::EACCES)))
    })
    .expect_err("a refused lookup panics");
    let eacces = std::io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        panic_text(&*refused),
        format!("look up /proc/7/stat: {eacces}")
    );
    let malformed = panic::catch_unwind(|| released_in(7, Ok(b"7 (a) S".to_vec())))
        .expect_err("a line with no parent panics");
    assert_eq!(
        panic_text(&*malformed),
        "read the parent in /proc/7/stat: \"7 (a) S\""
    );
}

#[test]
fn a_child_holds_no_descriptor_of_a_lock_its_parent_holds() {
    with_non_utf8_base(|dir| {
        let lock = DeviceLock::acquire(dir, "0000:00:1f.0").unwrap();
        let outcome = ExactChild::spawn(
            CONTROL,
            &[(SCENARIO, OsStr::new("locks")), (LOCKS, dir.as_os_str())],
        )
        .unwrap()
        .finish(Instant::now() + DEADLINE);
        drop(lock);
        let Outcome::Completed { reports } = &outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            reports.last().map(String::as_str),
            Some("lock descriptors 0 refused true"),
            "the parent's lock stays held by the parent alone"
        );
    });
}

/// A start on a thread of the table apart waits for no membership and hands its child no descriptor of the
/// caller's cases. The case holds a test membership, a device lock and a descriptor of the lock's file that an
/// execution keeps. A start through `spawn_quiet` would wait for that membership to its bound and panic, and a
/// child created on the cases' table would hold the kept descriptor behind its execution and count it.
#[test]
fn a_child_started_beside_a_membership_holds_no_descriptor_its_parent_s_cases_hold() {
    with_non_utf8_base(|dir| {
        let lock = DeviceLock::acquire(dir, "0000:00:1f.0").unwrap();
        let kept = fs::File::open(dir.join("0000:00:1f.0.lock")).unwrap();
        // SAFETY: `kept` is a live descriptor this case owns, and the call clears its close-on-exec flag alone.
        let inheritable = unsafe { libc::fcntl(kept.as_raw_fd(), libc::F_SETFD, 0) };
        assert_eq!(inheritable, 0, "premise: an execution keeps the descriptor");
        let membership = Live::enter();
        let outcome = ExactChild::spawn(
            CONTROL,
            &[(SCENARIO, OsStr::new("locks")), (LOCKS, dir.as_os_str())],
        )
        .unwrap()
        .finish(Instant::now() + DEADLINE);
        drop((membership, kept, lock));
        let Outcome::Completed { reports } = &outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(
            reports.last().map(String::as_str),
            Some("lock descriptors 0 refused true"),
            "the child holds a descriptor of its parent's case, or the lock left its holder"
        );
    });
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
            "signals behind a drop ahead of any wait 1".into(),
        ],
        "{outcome:?}"
    );
    assert!(credited(CONTROL, &outcome));
    assert!(reaped(pid));
}

/// This crate's manifest takes `kept-threads` with no feature for the
/// library and with the feature `child` alone for its test targets, and
/// that feature enables no other. The feature `test-support`
/// defines `pthread_create` and `pthread_detach` for each executable that
/// links it. Miri refuses a program that defines either, and the two
/// definitions stand ahead of a sanitizer runtime's interceptors, so its
/// threads would start unregistered; the Miri and sanitizer lanes build
/// this crate's test targets.
#[test]
fn the_manifest_takes_the_supervisor_without_the_thread_symbols() {
    let dependency: Vec<&str> = include_str!("../Cargo.toml")
        .lines()
        .filter(|line| line.starts_with("kept-threads"))
        .collect();
    assert_eq!(
        dependency,
        [
            r#"kept-threads = { path = "../kept-threads" }"#,
            r#"kept-threads = { path = "../kept-threads", features = ["child"] }"#
        ]
    );
    let enables: Vec<&str> = include_str!("../../kept-threads/Cargo.toml")
        .lines()
        .filter(|line| line.starts_with("child ="))
        .collect();
    assert_eq!(enables, ["child = []"]);
}
