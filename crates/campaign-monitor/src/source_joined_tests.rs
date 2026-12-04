//! [`Source::run`] joins each output reader it has heard from, so a run
//! that returns a command's output or its exit returns once both readers
//! have exited.
//!
//! A reader's handle that drops unjoined detaches the reader, and the C
//! library's detach reads the thread's descriptor after it has published
//! the detached state, while a thread that is exiting may free that
//! descriptor. A joined thread has exited before the join returns, so no
//! detach runs beside its exit. The cases assert the order a join gives:
//! both readers a run started have exited once the run returns.
//!
//! The readers run no code of a test, so the kernel reports their exits:
//! the thread that runs the command puts itself under a seccomp filter
//! ([`watched`]) that reports each `exit` system call to a listener, and
//! the kernel copies the filter to every thread and process that thread
//! starts. A thread of the test answers the reports ([`answer`]). It holds
//! each reader's exit for [`HELD`] and then counts it, so a run that does
//! not wait for a reader's exit returns while the exit is still held and
//! finds the count short.
//!
//! Two readers that end together would hide one missing join: the join of
//! one outlasts the hold of the other. So each case's command closes one
//! pipe [`APART`] before the other. The run then joins the first reader
//! while the second still reads, and a run that leaves the second
//! unjoined returns while that reader's exit is held. One case ends the
//! reader of standard output last and the other the reader of standard
//! error, so each reader's join has the case that misses it.
//!
//! Each case runs its body in a fresh child of the test executable that
//! runs only that case ([`in_child`]), and kills a child still running at
//! [`CHILD_DEADLINE`]. `PR_SET_NO_NEW_PRIVS` and a seccomp filter last for
//! a thread's life, and a filtered thread whose listener closed cannot
//! end: its `exit` fails with `ENOSYS`, and the C library's thread exit
//! calls it again without end. In the child, the filter, the held exits
//! and a fault of the answering thread end with the child's process.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::panic;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::tests::{SNAPSHOT, scratch, shell};
use super::{InFlight, Limits, Source};

/// How long a case's child may run before the case kills it and fails. A
/// child that passes ends within a second.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// How long a reader's exit is held before the count takes it. A run
/// that did not wait for the exit returns well inside this span.
const HELD: Duration = Duration::from_millis(250);

/// The seconds, as an argument of `sleep`, between the ends of a case's
/// two readers: the case's command closes one pipe that long before the
/// other. It is well inside [`HELD`], so the first reader's exit is still
/// held when the second reader sends its message.
const APART: &str = "0.05";

/// The environment variable that names the one case whose body a child
/// runs. Only the child's command sets it.
const MARKER: &str = "CAMPAIGN_MONITOR_TEST_CHILD";

/// The line a child prints on entering its case's body.
const ENTERED: &str = "the child entered the body of its case";

/// Runs `body` as the case `id` in a fresh child of the test executable
/// and panics unless the child entered `body`, passed that one case and
/// exited with success before [`CHILD_DEADLINE`]. `id` is the calling
/// case's own libtest name. A child still running at the deadline is
/// killed and reaped before the panic.
fn in_child(id: &str, body: impl FnOnce()) {
    if std::env::var_os(MARKER).is_some_and(|marker| marker == id) {
        println!("{ENTERED}");
        body();
        return;
    }
    let log = scratch(&format!("child-{}", id.rsplit("::").next().unwrap_or(id)));
    let output = File::create(&log).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", id, "--test-threads=1", "--nocapture"])
        .env(MARKER, id)
        .stdin(Stdio::null())
        .stdout(output.try_clone().unwrap())
        .stderr(output)
        .spawn()
        .unwrap();
    let deadline = Instant::now() + CHILD_DEADLINE;
    let status = loop {
        match child.try_wait().unwrap() {
            Some(status) => break Some(status),
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            None => thread::sleep(Duration::from_millis(10)),
        }
    };
    let printed = fs::read_to_string(&log).unwrap_or_default();
    let _ = fs::remove_file(&log);
    assert!(
        status.is_some_and(|status| status.success())
            && printed.contains(ENTERED)
            && printed.contains("test result: ok. 1 passed; 0 failed"),
        "{id} in a fresh child ended with {status:?} (`None`: killed at the deadline) and printed:\n{printed}"
    );
}

/// The seccomp listener of a thread that runs commands, and the thread's
/// ID.
type Watch = (OwnedFd, u32);

/// Puts the calling thread, and every thread and process it starts from
/// here on, under a seccomp filter that reports each `exit` system call to
/// the listener returned, with the calling thread's ID. A thread ends with
/// `exit`; a process ends with `exit_group`, which the filter lets through.
/// The kernel holds a reported call until the listener's reader answers it.
fn watched() -> Watch {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    // The system call's number is the first word of `seccomp_data`.
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
            jt: 1,
            jf: 0,
            k: libc::SYS_exit as u32,
        },
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `PR_SET_NO_NEW_PRIVS` and `gettid` take no memory arguments,
    // and the kernel copies the filter `program` points at during the call.
    let (unprivileged, listener, caller) = unsafe {
        (
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0),
            libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_NEW_LISTENER,
                &raw const program,
            ),
            libc::gettid(),
        )
    };
    assert!(
        unprivileged == 0 && listener >= 0,
        "premise: this thread installs a seccomp filter with a listener"
    );
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    let listener = unsafe { OwnedFd::from_raw_fd(listener as i32) };
    (listener, caller as u32)
}

/// Answers the reports of the filter a running thread installed, letting
/// each exit go on, until the kernel hangs the listener up because no
/// filtered thread or process is left. The exit of a thread the running
/// thread started is answered [`HELD`] after its report, and the exits
/// wait side by side. `exited` moves just before such an answer: a join of
/// a thread returns only after the kernel ended the thread, so a run
/// that joined a reader finds its exit counted. The running thread's own
/// exit, and one of a process it started, is answered at once and not
/// counted.
fn answer(watch: &Receiver<Watch>, exited: &AtomicUsize) {
    let Ok((listener, caller)) = watch.recv() else {
        return;
    };
    // Lets the reported exit go on. The reply fails for a call a signal
    // interrupted, which the kernel reports again.
    let reply = |id: u64| {
        let reply = libc::seccomp_notif_resp {
            id,
            val: 0,
            error: 0,
            flags: libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE as u32,
        };
        // SAFETY: `reply` is one valid reply.
        let sent = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_SEND,
                &raw const reply,
            )
        };
        sent == 0
    };
    // The exits held, each with the instant its answer is due.
    let mut exits = VecDeque::<(Instant, u64)>::new();
    loop {
        while let Some(&(_, id)) = exits.front().filter(|exit| exit.0 <= Instant::now()) {
            exits.pop_front();
            exited.fetch_add(1, Ordering::SeqCst);
            if !reply(id) {
                exited.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let wait = exits.front().map_or(-1, |&(due, _)| {
            due.saturating_duration_since(Instant::now()).as_millis() as i32 + 1
        });
        let mut ready = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `ready` is one valid `pollfd`.
        let polled = unsafe { libc::poll(&mut ready, 1, wait) };
        if ready.revents & libc::POLLIN == 0 {
            // No report. A hang-up ends the answers; otherwise a held exit
            // is due, or a signal interrupted the wait.
            if polled > 0 {
                return;
            }
            continue;
        }
        // SAFETY: an all-zero report is valid, and the kernel fills it.
        let mut report: libc::seccomp_notif = unsafe { mem::zeroed() };
        // SAFETY: `report` is writable for one report.
        let read = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_RECV,
                &raw mut report,
            )
        };
        if read != 0 {
            continue;
        }
        // The thread that reported is held in its call, so it is still
        // listed among this process's threads when it is one of them.
        let reader =
            report.pid != caller && Path::new(&format!("/proc/self/task/{}", report.pid)).exists();
        if reader {
            exits.push_back((Instant::now() + HELD, report.id));
        } else {
            reply(report.id);
        }
    }
}

/// Runs `calls` on a thread under [`watched`], with the count of the
/// exits of the threads that thread started, joins both threads this
/// starts and resumes the first panic among them.
fn watching(calls: impl FnOnce(&AtomicUsize) + Send) {
    let exited = AtomicUsize::new(0);
    let ended = thread::scope(|scope| {
        let exited = &exited;
        let (watch, watching) = mpsc::channel();
        let answers = scope.spawn(move || answer(&watching, exited));
        let running = scope.spawn(move || {
            watch.send(watched()).unwrap();
            calls(exited);
        });
        [running.join(), answers.join()]
    });
    if let Some(panic) = ended.into_iter().find_map(Result::err) {
        panic::resume_unwind(panic);
    }
}

/// The runs one case makes.
const RUNS: usize = 3;

/// Runs `source`'s command as a fetch does, short of parsing its output:
/// the parse starts threads of its own, whose exits the filter would
/// report too.
fn run(source: &Source) -> Result<Vec<u8>, String> {
    let Source::Command { program, args } = source else {
        unreachable!("the cases run command sources");
    };
    let limits = Limits {
        max_bytes: 1 << 20,
        timeout: Duration::from_secs(20),
    };
    source.run(program, args, limits, &InFlight::default())
}

/// The command closes its standard error [`APART`] before it prints its
/// output and exits with success, so the reader of its standard output
/// ends last. When the run returns the output, both readers have exited.
#[test]
fn a_command_s_run_returns_its_output_once_both_readers_have_exited() {
    in_child(
        "source::joined_tests::a_command_s_run_returns_its_output_once_both_readers_have_exited",
        each_run_finds_its_readers_exited,
    );
}

fn each_run_finds_its_readers_exited() {
    let source = shell(&format!(
        "exec 2>&-; sleep {APART}; printf '%s' '{SNAPSHOT}'"
    ));
    watching(|exited| {
        for call in 1..=RUNS {
            let output = run(&source);
            let exited = exited.load(Ordering::SeqCst);
            assert_eq!(
                output.as_deref(),
                Ok(SNAPSHOT.as_bytes()),
                "premise: run {call} returns the command's output"
            );
            assert_eq!(
                exited,
                2 * call,
                "run {call} returned before each of its two readers had exited"
            );
        }
    });
}

/// The command closes its standard output [`APART`] before it exits with
/// a failure, so the reader of its standard error ends last. When the run
/// returns the command's exit, both readers have exited.
#[test]
fn a_failing_command_s_run_returns_its_error_once_both_readers_have_exited() {
    in_child(
        "source::joined_tests::a_failing_command_s_run_returns_its_error_once_both_readers_have_exited",
        each_failed_run_finds_its_readers_exited,
    );
}

fn each_failed_run_finds_its_readers_exited() {
    let source = shell(&format!(
        "echo refused >&2; exec >&-; sleep {APART}; exit 4"
    ));
    watching(|exited| {
        for call in 1..=RUNS {
            let output = run(&source);
            let exited = exited.load(Ordering::SeqCst);
            let error = output.map(drop).unwrap_err();
            assert!(
                error.contains("exited with") && error.contains("refused"),
                "premise: run {call} reports the command's exit: {error}"
            );
            assert_eq!(
                exited,
                2 * call,
                "run {call} returned before each of its two readers had exited"
            );
        }
    });
}
