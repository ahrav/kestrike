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
use std::io::{Read, Seek, Write};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::panic;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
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
    let Some((status, printed)) = ran_in_child(id, body) else {
        return;
    };
    assert!(
        status.is_some_and(|status| status.success())
            && printed.contains(ENTERED)
            && printed.contains("test result: ok. 1 passed; 0 failed"),
        "{id} in a fresh child ended with {status:?} (`None`: killed at the deadline) and printed:\n{printed}"
    );
}

fn ran_in_child(id: &str, body: impl FnOnce()) -> Option<(Option<ExitStatus>, String)> {
    if std::env::var_os(MARKER).is_some_and(|marker| marker == id) {
        println!("{ENTERED}");
        body();
        return None;
    }
    let mut output = transcript();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", id, "--test-threads=1", "--nocapture"])
        .env(MARKER, id)
        .stdin(Stdio::null())
        .stdout(output.try_clone().unwrap())
        .stderr(output.try_clone().unwrap())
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
    let mut printed = Vec::new();
    output
        .rewind()
        .expect("the parent rewinds the child's transcript");
    output
        .take(TRANSCRIPT_BYTES + 1)
        .read_to_end(&mut printed)
        .expect("the parent reads the child's transcript");
    assert!(
        u64::try_from(printed.len()).is_ok_and(|length| length <= TRANSCRIPT_BYTES),
        "{id} in a fresh child printed more than {TRANSCRIPT_BYTES} bytes"
    );
    Some((status, String::from_utf8_lossy(&printed).into_owned()))
}

/// The limit applies to the child's combined standard output and error.
const TRANSCRIPT_BYTES: u64 = 16 << 20;

/// An anonymous file captures the child's standard output and error, and
/// the parent reads it through the descriptor it keeps.
fn transcript() -> File {
    // SAFETY: `memfd_create` reads the NUL-terminated name, which is static.
    let made = unsafe { libc::memfd_create(c"case-transcript".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(
        made >= 0,
        "premise: the parent makes a transcript file: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: `memfd_create` returned `made`, its new descriptor, which the
    // returned `File` owns from here on.
    unsafe { File::from_raw_fd(made) }
}

/// The seccomp listener of a thread that runs commands, and the thread's
/// ID.
type Watch = (OwnedFd, u32);

/// Puts the calling thread, and every thread and process it starts from
/// here on, under a seccomp filter that reports each `exit` system call to
/// the listener returned, with the calling thread's ID. A thread ends with
/// `exit`; a process ends with `exit_group`, which the filter lets through.
/// The kernel holds a reported call until the listener's reader answers it.
///
/// `watched` requires the thread's filter count to rise by one across the
/// call and the returned descriptor's link to read
/// `anon_inode:seccomp notify`. Where either fails, it writes each read's
/// result to standard error and calls `_exit` with status `EXIT_FAILURE`
/// before taking ownership of the returned descriptor.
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
    let before = filters();
    assert!(
        before.is_ok(),
        "premise: this thread reads its filter count ahead of the install: {before:?}"
    );
    unprivileged();
    let listener = seccomp(&program, libc::SECCOMP_FILTER_FLAG_NEW_LISTENER);
    // SAFETY: `gettid` takes no argument.
    let caller = unsafe { libc::gettid() };
    assert!(
        listener >= 0,
        "premise: this thread installs a seccomp filter with a listener"
    );
    let listener = i32::try_from(listener).expect("a listener descriptor fits an i32");
    let after = filters();
    let named = link_of(listener);
    let added = matches!(
        (&before, &after),
        (Ok(before), Ok(after)) if before.checked_add(1) == Some(*after)
    );
    let notifies = matches!(&named, Ok(name) if name.as_os_str() == "anon_inode:seccomp notify");
    if !added || !notifies {
        let premise = "premise: this seccomp call adds one filter and returns its listener";
        let read =
            format!("filters {before:?} then {after:?}, descriptor {listener} names {named:?}");
        let _ = writeln!(std::io::stderr(), "{premise}: {read}");
        // SAFETY: `_exit` accepts any `c_int` status.
        unsafe { libc::_exit(libc::EXIT_FAILURE) };
    }
    // SAFETY: the `seccomp` call above raised the thread's filter count by
    // one and the link of `listener` names a seccomp listener, so `listener`
    // is the listener that call created, and the returned `OwnedFd` is its
    // only owner.
    let listener = unsafe { OwnedFd::from_raw_fd(listener) };
    (listener, caller as u32)
}

fn unprivileged() {
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its four operands after the option as `unsigned
    // long` values, the `c_ulong` type of each operand here, and
    // `PR_SET_NO_NEW_PRIVS` takes each of them by value.
    let set = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(
        set,
        0,
        "premise: this thread sets no_new_privs: {}",
        std::io::Error::last_os_error()
    );
}

fn seccomp(program: &libc::sock_fprog, flags: libc::c_ulong) -> libc::c_long {
    // `libc::syscall` is variadic and reads each operand after the number as
    // a `long`, so the mode, the flags and the program's address each pass
    // as a `c_long`.
    let mode: libc::c_long = libc::SECCOMP_SET_MODE_FILTER.into();
    let asked = flags as libc::c_long;
    let address = std::ptr::from_ref(program) as usize as libc::c_long;
    let zero: libc::c_long = 0;
    // SAFETY: `program` and the statements it points at live through the
    // call, during which the kernel reads and copies both.
    unsafe { libc::syscall(libc::SYS_seccomp, mode, asked, address, zero, zero, zero) }
}

/// `filters` reads one byte past this bound to tell a status record that
/// fits from a longer one.
const STATUS_BYTES: u64 = 1 << 20;

fn filters() -> std::io::Result<u64> {
    let file = status_file()?;
    let most = usize::try_from(STATUS_BYTES + 1).map_err(std::io::Error::other)?;
    let mut status = Vec::new();
    let mut block = [0_u8; 4096];
    let mut interrupted = 0;
    while status.len() < most {
        let room = block.len().min(most - status.len());
        let offered = &mut block[..room];
        offered.fill(0);
        let read = match Read::read(&mut &file, offered) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted && interrupted < 16 => {
                interrupted += 1;
                continue;
            }
            other => other?,
        };
        interrupted = 0;
        if read == 0 {
            break;
        }
        let taken = offered.get(..read).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("a status read of {room} bytes returned {read}"),
            )
        })?;
        status.extend_from_slice(taken);
    }
    if u64::try_from(status.len()).map_or(true, |length| length > STATUS_BYTES) {
        return Err(std::io::Error::other("the status passes its bound"));
    }
    let field = status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Seccomp_filters:"));
    let field = field.ok_or_else(|| std::io::Error::other("no Seccomp_filters field"))?;
    let count = std::str::from_utf8(field).map_err(std::io::Error::other)?;
    count.trim().parse().map_err(std::io::Error::other)
}

/// The link of a seccomp listener's descriptor, `anon_inode:seccomp
/// notify`, takes 25 bytes.
const LINK_BYTES: usize = 64;

fn link_of(listener: i32) -> std::io::Result<std::path::PathBuf> {
    let path = std::ffi::CString::new(format!("/proc/thread-self/fd/{listener}"))?;
    let mut link = [0_u8; LINK_BYTES];
    // SAFETY: `readlinkat` reads the NUL-terminated `path` and writes at
    // most `link.len()` bytes to `link`; both live through the call.
    let length = unsafe {
        libc::readlinkat(
            libc::AT_FDCWD,
            path.as_ptr(),
            link.as_mut_ptr().cast(),
            link.len(),
        )
    };
    let length = usize::try_from(length).map_err(|_| std::io::Error::last_os_error())?;
    let named = link.get(..length).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("a link read of {LINK_BYTES} bytes returned {length}"),
        )
    })?;
    let named = std::ffi::OsStr::from_bytes(named);
    Ok(std::path::PathBuf::from(named))
}

/// `status_file` opens `/proc/thread-self/status` and wraps the returned
/// descriptor in a `File` after `fstatfs` confirms procfs and `fstat`
/// confirms a regular file. If either check fails, `status_file` returns an
/// error and leaves the descriptor open.
fn status_file() -> std::io::Result<File> {
    // SAFETY: `open` reads the NUL-terminated path, which is static.
    let number = unsafe {
        libc::open(
            c"/proc/thread-self/status".as_ptr(),
            libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC,
        )
    };
    if number < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut system = mem::MaybeUninit::<libc::statfs>::zeroed();
    let mut kind = mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `system` and `kind` provide aligned, writable storage for the
    // `statfs` and `stat` records, respectively.
    let checked = unsafe {
        (
            libc::fstatfs(number, system.as_mut_ptr()),
            libc::fstat(number, kind.as_mut_ptr()),
        )
    };
    // SAFETY: both records start zeroed, and all-zero bytes form a valid
    // `statfs` and a valid `stat`.
    let (system, kind) = unsafe { (system.assume_init(), kind.assume_init()) };
    let regular = kind.st_mode & libc::S_IFMT == libc::S_IFREG;
    let procfs = i128::from(system.f_type) == i128::from(libc::PROC_SUPER_MAGIC);
    if checked != (0, 0) || !procfs || !regular {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("the status open returned {number}, which names no regular file of procfs"),
        ));
    }
    // SAFETY: an `open` that the kernel runs returns a new descriptor that
    // its caller alone owns. A filter that answers `open` in the kernel's
    // place can return an existing regular procfs descriptor that passes
    // both checks.
    Ok(unsafe { File::from_raw_fd(number) })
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
    thread::scope(|scope| {
        let exited = &exited;
        let (watch, watching) = mpsc::channel();
        let answers = scope.spawn(move || answer(&watching, exited));
        let running = scope.spawn(move || {
            watch.send(watched()).unwrap();
            calls(exited);
        });
        joined(running, answers);
    });
}

fn joined<C, A>(
    case: thread::ScopedJoinHandle<'_, C>,
    answers: thread::ScopedJoinHandle<'_, A>,
) -> (C, A) {
    match (case.join(), answers.join()) {
        (Ok(case), Ok(answers)) => (case, answers),
        (Err(panic), _) | (_, Err(panic)) => panic::resume_unwind(panic),
    }
}

#[test]
fn a_case_thread_s_panic_leaves_the_join_once_the_answering_thread_has_ended() {
    let ended = AtomicUsize::new(0);
    let (left, ended) = thread::scope(|scope| {
        let ended = &ended;
        let (hold, held) = mpsc::channel::<()>();
        let answers = scope.spawn(move || {
            let _ = held.recv_timeout(CHILD_DEADLINE);
            thread::sleep(Duration::from_millis(50));
            ended.store(1, Ordering::SeqCst);
        });
        let case = scope.spawn(move || {
            let _hold = hold;
            panic::resume_unwind(Box::new("the case's own panic"));
        });
        let left = panic::catch_unwind(panic::AssertUnwindSafe(|| joined(case, answers)));
        (left.err(), ended.load(Ordering::SeqCst))
    });
    let payload = left.and_then(|payload| payload.downcast_ref::<&str>().copied());
    assert_eq!(payload, Some("the case's own panic"));
    assert_eq!(ended, 1, "the answering thread ended ahead of the panic");
}

/// The runs one case makes.
const RUNS: usize = 3;

/// The parent uses this marker to detect whether [`watched`] returned a
/// listener.
const ADOPTED: &str = "the watch adopted a listener";

/// The parent uses this premise to find the watch's filter counts and
/// link read in the child's output.
const PREMISE: &str = "premise: this seccomp call adds one filter and returns its listener";

#[test]
fn a_watch_behind_a_filter_that_answers_seccomp_with_0_exits_ahead_of_adopting_a_listener() {
    let id = "source::joined_tests::a_watch_behind_a_filter_that_answers_seccomp_with_0_exits_ahead_of_adopting_a_listener";
    let Some((status, printed)) = ran_in_child(id, || {
        answer_with_0(libc::SYS_seccomp);
        let (listener, _) = watched();
        println!("{ADOPTED} at descriptor {}", listener.as_raw_fd());
    }) else {
        return;
    };
    let premise = format!("{PREMISE}: filters");
    assert!(
        status.and_then(|status| status.code()) == Some(libc::EXIT_FAILURE)
            && printed.contains(ENTERED)
            && printed.contains(&premise)
            && !printed.contains(ADOPTED),
        "{id} in a fresh child ended with {status:?} (`None`: killed at the deadline) and printed:\n{printed}"
    );
}

/// Descriptor 0 is a listener the child already holds, and the child's
/// last filter returns 0 for each `seccomp` call. The link check passes
/// for that descriptor, so the exit reports the unchanged filter count.
#[test]
fn a_watch_exits_where_seccomp_returns_a_listener_the_thread_holds() {
    let id =
        "source::joined_tests::a_watch_exits_where_seccomp_returns_a_listener_the_thread_holds";
    let Some((status, printed)) = ran_in_child(id, || {
        // SAFETY: The child uses descriptor 0 only after the listener takes
        // its place.
        let closed = unsafe { libc::close(0) };
        assert_eq!(closed, 0, "the child closes descriptor 0");
        let mut allow = [libc::sock_filter {
            code: libc::BPF_RET as u16,
            jt: 0,
            jf: 0,
            k: libc::SECCOMP_RET_ALLOW,
        }];
        let program = libc::sock_fprog {
            len: allow.len() as u16,
            filter: allow.as_mut_ptr(),
        };
        unprivileged();
        let held = seccomp(&program, libc::SECCOMP_FILTER_FLAG_NEW_LISTENER);
        answer_with_0(libc::SYS_seccomp);
        let (count, link) = (filters(), link_of(0));
        assert!(
            held == 0 && count.is_ok() && link.is_ok(),
            "premise: descriptor 0 is a listener the child holds: {held}, {count:?}, {link:?}"
        );
        println!("reads filters {count:?} then {count:?}, descriptor 0 names {link:?}");
        let (listener, _) = watched();
        println!("{ADOPTED} at descriptor {}", listener.as_raw_fd());
    }) else {
        return;
    };
    let read = printed.lines().find_map(|line| line.split_once("reads "));
    let read = read.map_or("", |(_, read)| read);
    assert!(
        status.and_then(|status| status.code()) == Some(libc::EXIT_FAILURE)
            && printed.contains(ENTERED)
            && read.ends_with("descriptor 0 names Ok(\"anon_inode:seccomp notify\")")
            && printed.contains(&format!("{PREMISE}: {read}"))
            && !printed.contains(ADOPTED),
        "{id} in a fresh child ended with {status:?} (`None`: killed at the deadline) and printed:\n{printed}"
    );
}

/// The child installs a filter that returns `EACCES` for each `readlinkat`
/// call. The watch's install then adds its filter and returns its
/// listener, and the read of that listener's link fails, so the exit
/// reports a filter count one higher and the failed read.
#[test]
fn a_watch_exits_ahead_of_adopting_a_listener_where_its_link_read_fails() {
    let id = "source::joined_tests::a_watch_exits_ahead_of_adopting_a_listener_where_its_link_read_fails";
    let Some((status, printed)) = ran_in_child(id, || {
        answer_with(
            libc::SYS_readlinkat,
            libc::SECCOMP_RET_ERRNO | libc::EACCES.unsigned_abs(),
        );
        let count = filters().expect("premise: the child reads its filter count");
        println!("reads filters Ok({count}) then Ok({})", count + 1);
        let (listener, _) = watched();
        println!("{ADOPTED} at descriptor {}", listener.as_raw_fd());
    }) else {
        return;
    };
    let read = printed.lines().find_map(|line| line.split_once("reads "));
    let read = read.map_or("", |(_, read)| read);
    let failed = format!("names Err(Os {{ code: {}", libc::EACCES);
    let refusal = printed
        .lines()
        .find(|line| line.contains(&format!("{PREMISE}: {read}, descriptor ")));
    assert!(
        status.and_then(|status| status.code()) == Some(libc::EXIT_FAILURE)
            && printed.contains(ENTERED)
            && read.starts_with("filters Ok(")
            && refusal.is_some_and(|line| line.contains(&failed))
            && !printed.contains(ADOPTED),
        "{id} in a fresh child ended with {status:?} (`None`: killed at the deadline) and printed:\n{printed}"
    );
}

#[test]
fn a_child_transcript_leaves_an_entry_at_its_old_scratch_name_as_it_stands() {
    let id = "source::joined_tests::a_child_transcript_leaves_an_entry_at_its_old_scratch_name_as_it_stands";
    let child = std::env::var_os(MARKER).is_some();
    let planted =
        scratch("child-a_child_transcript_leaves_an_entry_at_its_old_scratch_name_as_it_stands");
    let private = scratch("transcript-sentinel");
    let identity = |status: fs::Metadata| (status.dev(), status.ino());
    let held = (!child).then(|| {
        let directory = private_directory(&private);
        let mut held = created_within(&directory, "sentinel").unwrap();
        held.write_all(b"sentinel").unwrap();
        let sentinel = std::path::absolute(&private).unwrap().join("sentinel");
        std::os::unix::fs::symlink(&sentinel, &planted).unwrap();
        let link = fs::symlink_metadata(&planted).unwrap();
        let made = held.metadata().map(identity).ok();
        let resolved = fs::metadata(&planted).map(identity).ok();
        assert!(
            made.is_some() && resolved == made,
            "premise: the planted link resolves to the held sentinel: {resolved:?} and {made:?}"
        );
        (held, directory, (link.dev(), link.ino()), sentinel)
    });
    in_child(id, || {});
    let Some((mut held, directory, made_link, sentinel)) = held else {
        return;
    };
    let link = fs::read_link(&planted);
    let resolved = fs::metadata(&planted).map(identity).ok();
    let mut kept = Vec::new();
    let read = held
        .rewind()
        .and_then(|()| (&held).take(9).read_to_end(&mut kept));
    let made = held.metadata().map(identity);
    let ours = fs::symlink_metadata(&planted).map(identity).ok() == Some(made_link);
    if ours && fs::read_link(&planted).is_ok_and(|target| target == sentinel) {
        let _ = fs::remove_file(&planted);
    }
    remove_made(&directory, "sentinel", &held);
    remove_held(&private, &directory);
    assert_eq!(
        link.ok().as_deref(),
        Some(sentinel.as_path()),
        "the planted link stands"
    );
    let made = made.ok();
    assert!(
        made.is_some() && resolved == made,
        "the planted link resolves to the held sentinel: {resolved:?} and {made:?}"
    );
    assert!(read.is_ok(), "the sentinel reads: {read:?}");
    assert_eq!(kept, b"sentinel");
}

/// # Panics
///
/// Panics if creating or opening `path` fails or [`own_and_empty`] refuses
/// the opened directory.
fn private_directory(path: &Path) -> File {
    fs::DirBuilder::new().mode(0o700).create(path).unwrap();
    let directory = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .unwrap();
    let own = own_and_empty(&directory);
    assert_eq!(
        own,
        Ok(()),
        "premise: the opened directory is the case's own"
    );
    directory
}

fn own_and_empty(directory: &File) -> Result<(), String> {
    let status = directory
        .metadata()
        .map_err(|error| format!("the directory's status is unread: {error}"))?;
    // SAFETY: `geteuid` is valid to call in any thread state.
    let user = unsafe { libc::geteuid() };
    let mode = status.mode() & 0o777;
    if status.uid() != user || mode != 0o700 {
        return Err(format!("owner {}, mode {mode:o}", status.uid()));
    }
    let listing = format!("/proc/self/fd/{}", directory.as_raw_fd());
    let mut entries =
        fs::read_dir(listing).map_err(|error| format!("the directory is unlisted: {error}"))?;
    match entries.next() {
        None => Ok(()),
        Some(entry) => Err(format!(
            "it holds {:?}",
            entry.map(|entry| entry.file_name())
        )),
    }
}

/// The path goes through the descriptor's entry under `/proc/self/fd`, so
/// the file is created in the held directory whichever directory stands at
/// its name.
fn created_within(directory: &File, name: &str) -> std::io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(format!("/proc/self/fd/{}/{name}", directory.as_raw_fd()))
}

fn remove_held(path: &Path, directory: &File) {
    let identity = |status: fs::Metadata| (status.dev(), status.ino());
    let held = directory.metadata().map(identity).ok();
    if held.is_some() && fs::symlink_metadata(path).map(identity).ok() == held {
        let _ = fs::remove_dir(path);
    }
}

fn remove_made(directory: &File, name: &str, made: &File) {
    let identity = |status: fs::Metadata| (status.dev(), status.ino());
    let within = format!("/proc/self/fd/{}/{name}", directory.as_raw_fd());
    let made = made.metadata().map(identity).ok();
    if made.is_some() && fs::symlink_metadata(&within).map(identity).ok() == made {
        let _ = fs::remove_file(&within);
    }
}

#[test]
fn a_name_in_a_held_directory_that_gives_another_file_is_left_as_it_stands() {
    let path = scratch("held-directory-remove");
    let directory = private_directory(&path);
    let within = format!("/proc/self/fd/{}", directory.as_raw_fd());
    let made = created_within(&directory, "entry").expect("premise: the case adds an entry");
    let moved = fs::rename(format!("{within}/entry"), format!("{within}/moved"));
    let other = created_within(&directory, "entry");
    remove_made(&directory, "entry", &made);
    let kept = fs::symlink_metadata(format!("{within}/entry")).map(drop);
    remove_made(&directory, "moved", &made);
    let gone = fs::symlink_metadata(format!("{within}/moved")).map(drop);
    if let Ok(other) = &other {
        remove_made(&directory, "entry", other);
    }
    remove_held(&path, &directory);
    assert!(
        moved.is_ok() && other.is_ok(),
        "premise: another file stands at the made file's first name: {moved:?}, {other:?}"
    );
    assert!(
        kept.is_ok(),
        "the name that gives another file is left: {kept:?}"
    );
    assert_eq!(
        gone.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound),
        "the name that gives the made file is removed"
    );
}

#[test]
fn a_held_directory_passes_only_at_mode_0700_with_no_entry() {
    let path = scratch("held-directory-checks");
    let directory = private_directory(&path);
    let moded = |mode| directory.set_permissions(fs::Permissions::from_mode(mode));
    let marked = moded(0o2700)
        .and_then(|()| directory.metadata())
        .map(|status| (status.mode() & 0o7777, own_and_empty(&directory)));
    let widened = moded(0o755).map(|()| own_and_empty(&directory));
    let narrowed = moded(0o700).map(|()| own_and_empty(&directory));
    let entry = created_within(&directory, "entry").expect("premise: the case adds an entry");
    let filled = own_and_empty(&directory);
    remove_made(&directory, "entry", &entry);
    remove_held(&path, &directory);
    match marked {
        Ok((0o2700, passed)) => assert_eq!(
            passed,
            Ok(()),
            "mode 0700 beside the set-group-ID bit passes"
        ),
        other => eprintln!("not run: the set-group-ID row: the directory reads {other:?}"),
    }
    assert!(
        matches!(widened, Ok(Err(_))),
        "mode 0755 is refused: {widened:?}"
    );
    assert!(
        matches!(narrowed, Ok(Ok(()))),
        "mode 0700 with no entry passes: {narrowed:?}"
    );
    assert!(filled.is_err(), "a directory with an entry is refused");
}

#[test]
fn a_file_created_through_a_held_directory_stands_in_it_where_its_name_gives_another_directory() {
    let path = scratch("held-directory-create");
    let moved = scratch("held-directory-create-moved");
    let directory = private_directory(&path);
    fs::rename(&path, &moved).unwrap();
    let other = private_directory(&path);
    let identity = |status: fs::Metadata| (status.dev(), status.ino());
    let created = created_within(&directory, "sentinel");
    let made = created
        .as_ref()
        .ok()
        .and_then(|created| created.metadata().map(identity).ok());
    let in_held = fs::symlink_metadata(moved.join("sentinel"))
        .map(identity)
        .ok();
    let at_name = fs::symlink_metadata(path.join("sentinel")).map(drop);
    let again = created_within(&directory, "sentinel").map(drop);
    if let Ok(created) = &created {
        remove_made(&directory, "sentinel", created);
    }
    remove_held(&path, &other);
    remove_held(&moved, &directory);
    assert!(
        made.is_some() && in_held == made,
        "the file stands in the held directory: {in_held:?} and {made:?}"
    );
    assert_eq!(
        at_name.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound),
        "the directory at the old name holds no such file"
    );
    assert_eq!(
        again.map_err(|error| error.kind()),
        Err(std::io::ErrorKind::AlreadyExists),
        "a second creation of the name is refused"
    );
}

#[test]
fn a_watch_behind_a_filter_that_answers_openat_with_0_refuses_and_leaves_descriptor_0() {
    in_child(
        "source::joined_tests::a_watch_behind_a_filter_that_answers_openat_with_0_refuses_and_leaves_descriptor_0",
        || {
            let mut ends = [0; 2];
            // SAFETY: `pipe2` writes two descriptor numbers into `ends`.
            let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
            assert_eq!(made, 0, "the child makes a pipe");
            assert!(
                ends.iter().all(|&end| end > 0),
                "the pipe's ends stand above descriptor 0: {ends:?}"
            );
            let held = b"held";
            // SAFETY: `write` reads `held.len()` bytes of `held`; `dup2` and
            // `close` take descriptor numbers by value.
            let placed = unsafe {
                (
                    libc::write(ends[1], held.as_ptr().cast(), held.len()),
                    libc::dup2(ends[0], 0),
                    libc::close(ends[0]),
                    libc::close(ends[1]),
                )
            };
            assert_eq!(placed, (4, 0, 0, 0), "descriptor 0 holds the pipe");
            answer_with_0(libc::SYS_openat);
            #[cfg(target_arch = "x86_64")]
            answer_with_0(libc::SYS_open);
            // The empty panic hook suppresses backtrace symbolization during
            // the watch. When `RUST_BACKTRACE` enables backtraces, the
            // default hook opens files to name its frames, and each such
            // open returns descriptor 0 to the symbolizer, which closes it.
            let hook = panic::take_hook();
            panic::set_hook(Box::new(|_| {}));
            let refused = panic::catch_unwind(watched);
            panic::set_hook(hook);
            let refused =
                refused.expect_err("the watch refuses a status that names no procfs file");
            let text = refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            let premise = "premise: this thread reads its filter count ahead of the install";
            assert!(text.starts_with(premise), "{text}");
            let mut read = [0u8; 8];
            // SAFETY: `read` writes at most `read.len()` bytes into `read`.
            let got = unsafe { libc::read(0, read.as_mut_ptr().cast(), read.len()) };
            assert_eq!(got, 4, "descriptor 0 still reads the pipe");
            assert_eq!(&read[..4], held, "descriptor 0 still reads the pipe");
        },
    );
}

/// The status reader rejects a reported byte count larger than its buffer.
#[test]
fn a_watch_whose_count_read_answers_past_its_buffer_refuses_ahead_of_its_install() {
    in_child(
        "source::joined_tests::a_watch_whose_count_read_answers_past_its_buffer_refuses_ahead_of_its_install",
        || {
            let (text, offered) = thread::scope(|scope| {
                let (give, take) = mpsc::channel();
                let answers = scope.spawn(move || answer_reads(&take));
                let case = scope.spawn(move || {
                    give.send(listening_on_reads())
                        .expect("the answering thread takes the listener");
                    let refused = panic::catch_unwind(watched)
                        .expect_err("the watch refuses a count past its buffer");
                    refused
                        .downcast_ref::<String>()
                        .cloned()
                        .unwrap_or_default()
                });
                joined(case, answers)
            });
            let Ok(Some(offered)) = offered else {
                panic!("the listener answers the watch's read: {offered:?}");
            };
            let premise = "premise: this thread reads its filter count ahead of the install";
            let refusal = format!("a status read of {offered} bytes returned {}", offered + 1);
            assert!(
                text.starts_with(premise) && text.contains(&refusal),
                "{text}"
            );
        },
    );
}

fn listening_on_reads() -> OwnedFd {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
            jt: 1,
            jf: 0,
            k: u32::try_from(libc::SYS_read).expect("a system call's number fits 32 bits"),
        },
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, libc::SECCOMP_RET_USER_NOTIF),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    unprivileged();
    let installed = seccomp(&program, libc::SECCOMP_FILTER_FLAG_NEW_LISTENER);
    let number = i32::try_from(installed).expect("a listener number fits an i32");
    let link = link_of(number);
    let notifies = matches!(&link, Ok(name) if name.as_os_str() == "anon_inode:seccomp notify");
    assert!(
        number >= 0 && notifies,
        "premise: the filter installs with a listener: {number} names {link:?}"
    );
    // SAFETY: `seccomp` returned `number` as a newly owned listener
    // descriptor.
    unsafe { OwnedFd::from_raw_fd(number) }
}

/// Answers reports from the listener received through `take` until no
/// filtered thread is left, and returns the byte count the first `read`
/// offered.
/// `answer_reads` returns an error if the listener reports a syscall other
/// than `read`, or if neither a report nor the hang-up arrives within
/// [`CHILD_DEADLINE`].
fn answer_reads(take: &Receiver<OwnedFd>) -> Result<Option<u64>, String> {
    let listener = take
        .recv_timeout(CHILD_DEADLINE)
        .map_err(|error| format!("no listener reaches the answers: {error}"))?;
    let wait = libc::c_int::try_from(CHILD_DEADLINE.as_millis()).expect("the bound fits an int");
    let mut offered = None;
    loop {
        let mut ready = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `ready` provides storage for one `pollfd` through the call.
        match unsafe { libc::poll(&raw mut ready, 1, wait) } {
            1 => {}
            0 => return Err("the listener reports nothing inside its bound".to_owned()),
            _ => {
                return Err(format!(
                    "the poll fails: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        if ready.revents & libc::POLLIN == 0 {
            return Ok(offered);
        }
        // SAFETY: all-zero bytes form a valid report, which the kernel fills.
        let mut report: libc::seccomp_notif = unsafe { mem::zeroed() };
        // SAFETY: `report` is writable storage for one report.
        let received = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_RECV,
                &raw mut report,
            )
        };
        if received != 0 {
            let error = std::io::Error::last_os_error();
            return Err(format!("no report arrives: {error}"));
        }
        if libc::c_long::from(report.data.nr) != libc::SYS_read {
            return Err(format!("the listener reports call {}", report.data.nr));
        }
        let mut reply = libc::seccomp_notif_resp {
            id: report.id,
            val: 0,
            error: 0,
            flags: libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE as u32,
        };
        if offered.is_none() {
            let room = report.data.args[2];
            let past = room
                .checked_add(1)
                .and_then(|past| i64::try_from(past).ok());
            reply.val = past.ok_or_else(|| format!("no count follows {room}"))?;
            reply.flags = 0;
            offered = Some(room);
        }
        // SAFETY: `reply` is one valid reply that lives through the call.
        let sent = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_SEND,
                &raw const reply,
            )
        };
        if sent != 0 {
            let error = std::io::Error::last_os_error();
            return Err(format!("the reply is refused: {error}"));
        }
    }
}

/// `answer_with_0` installs a filter on the calling thread that returns 0
/// for system call `call`.
fn answer_with_0(call: libc::c_long) {
    answer_with(call, libc::SECCOMP_RET_ERRNO);
}

/// `answer_with` installs a filter on the calling thread that answers
/// system call `call` with `verdict` and allows every other call.
fn answer_with(call: libc::c_long, verdict: u32) {
    let statement = |code: u32, k: u32| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    };
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0),
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
            jt: 1,
            jf: 0,
            k: u32::try_from(call).expect("a system call's number fits 32 bits"),
        },
        statement(libc::BPF_RET, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, verdict),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    unprivileged();
    assert_eq!(
        seccomp(&program, 0),
        0,
        "premise: this thread installs a seccomp filter"
    );
}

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
