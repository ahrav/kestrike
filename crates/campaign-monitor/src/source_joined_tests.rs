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
//! `PR_SET_NO_NEW_PRIVS` and a seccomp filter last for
//! a thread's life, and a filtered thread whose listener closed cannot
//! end: its `exit` fails with `ENOSYS`, and the C library's thread exit
//! retries `exit` indefinitely. The child process that [`in_child`] starts
//! confines the filter and the repeated `exit` calls.

use std::collections::VecDeque;
use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, PipeReader, Read, Write};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::tests::{SNAPSHOT, scratch, shell};
use super::{InFlight, Limits, Source};

/// How long a case's child may run before the case kills it and fails. A
/// child that passes ends within a second.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const RERUN_DEADLINE: Duration = Duration::from_secs(CHILD_DEADLINE.as_secs() + 30);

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

/// Whether the marker names `id`, which holds only in that case's child.
fn is_child(id: &str) -> bool {
    marks(std::env::var_os(MARKER).as_deref(), id)
}

fn marks(marker: Option<&std::ffi::OsStr>, id: &str) -> bool {
    marker.is_some_and(|marker| marker == id)
}

#[test]
fn a_marker_names_its_own_case_alone() {
    let other = std::ffi::OsStr::new("source::joined_tests::another_case");
    let own = std::ffi::OsStr::new(TRANSCRIPT_CASE);
    assert!(marks(Some(own), TRANSCRIPT_CASE), "the case's own marker");
    assert!(
        !marks(Some(other), TRANSCRIPT_CASE),
        "another case's marker"
    );
    assert!(!marks(None, TRANSCRIPT_CASE), "no marker");
}

/// `rerun` clears the inherited `MARKER` before applying `env`, so `case`
/// takes the parent path unless `env` marks it as the child.
fn rerun(case: &str, env: &[(&str, &str)], directory: Option<&Path>) -> Transcript {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", case, "--test-threads=1", "--nocapture"])
        .env_remove(MARKER)
        .envs(env.iter().copied());
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    transcribed(command, RERUN_DEADLINE)
}

fn passed(ran: &Transcript) -> bool {
    let printed = String::from_utf8_lossy(&ran.printed);
    ran.status.is_some_and(|status| status.success())
        && !ran.cut
        && printed.contains("test result: ok. 1 passed; 0 failed")
}

fn ran_in_child(id: &str, body: impl FnOnce()) -> Option<(Option<ExitStatus>, String)> {
    if is_child(id) {
        println!("{ENTERED}");
        body();
        return None;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", id, "--test-threads=1", "--nocapture"])
        .env(MARKER, id);
    let ran = transcribed(command, CHILD_DEADLINE);
    assert!(
        !ran.cut,
        "{id} in a fresh child printed more than {TRANSCRIPT_BYTES} bytes"
    );
    Some((
        ran.status,
        String::from_utf8_lossy(&ran.printed).into_owned(),
    ))
}

/// [`transcribed`] keeps at most this many bytes of a command's combined
/// standard output and error.
const TRANSCRIPT_BYTES: usize = 16 << 20;

const PIECE: usize = 64 << 10;

/// While waiting for the child to exit, [`transcribed`] uses [`POLL`] as
/// the pipe poll timeout.
const POLL: Duration = Duration::from_millis(10);

struct Transcript {
    /// `None` where the runner killed the command at its deadline.
    status: Option<ExitStatus>,
    printed: Vec<u8>,
    /// Whether the pipe gave more than [`TRANSCRIPT_BYTES`] bytes, of which
    /// `printed` keeps the first [`TRANSCRIPT_BYTES`].
    cut: bool,
}

/// # Panics
///
/// Pipe setup, spawn, and child-wait errors panic. An interrupted pipe poll
/// or read, or a read that returns `WouldBlock`, ends the read attempt;
/// other poll or read errors panic.
fn transcribed(mut command: Command, deadline: Duration) -> Transcript {
    let (pipe, write) = io::pipe().expect("premise: the parent makes a transcript pipe");
    // SAFETY: `pipe` keeps the descriptor open, and `F_GETFL` takes only
    // the descriptor and command.
    let flags = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL) };
    assert!(
        flags >= 0,
        "premise: the parent reads its read end's flags: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `pipe` keeps the descriptor open, and `F_SETFL` takes the
    // flags as a C `int` by value.
    let set = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) };
    assert_eq!(
        set,
        0,
        "premise: the parent makes its read end nonblocking: {}",
        io::Error::last_os_error()
    );
    let error = write
        .try_clone()
        .expect("premise: the parent copies the transcript pipe's write end");
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(write)
        .stderr(error)
        .spawn()
        .expect("premise: the parent spawns the command");
    // `command` holds the parent's copies of the write end. The reader sees
    // EOF once it drains the pipe and all writers have closed.
    drop(command);
    let until = Instant::now() + deadline;
    let mut printed = Vec::new();
    let mut open = true;
    loop {
        if open {
            open = !matches!(piece(&pipe, &mut printed, POLL), Piece::Closed);
        } else {
            thread::sleep(POLL);
        }
        if printed.len() > TRANSCRIPT_BYTES {
            let status = stopped(&mut child);
            printed.truncate(TRANSCRIPT_BYTES);
            return Transcript {
                status: Some(status),
                printed,
                cut: true,
            };
        }
        match child
            .try_wait()
            .expect("premise: the parent waits for the command")
        {
            Some(status) => {
                while open && printed.len() <= TRANSCRIPT_BYTES {
                    open = matches!(piece(&pipe, &mut printed, Duration::ZERO), Piece::Read);
                }
                let cut = printed.len() > TRANSCRIPT_BYTES;
                printed.truncate(TRANSCRIPT_BYTES);
                return Transcript {
                    status: Some(status),
                    printed,
                    cut,
                };
            }
            None if Instant::now() >= until => {
                stopped(&mut child);
                printed.truncate(TRANSCRIPT_BYTES);
                return Transcript {
                    status: None,
                    printed,
                    cut: false,
                };
            }
            None => {}
        }
    }
}

enum Piece {
    Read,
    /// The poll found no byte, a signal interrupted the poll or the read, or
    /// the read returned `WouldBlock`.
    Waiting,
    /// The pipe is empty and every writer has closed its write end.
    Closed,
}

/// Polls the pipe for up to `wait` and appends at most [`PIECE`] of the
/// bytes it holds to `printed`, and at most one past [`TRANSCRIPT_BYTES`].
fn piece(pipe: &PipeReader, printed: &mut Vec<u8>, wait: Duration) -> Piece {
    let mut ready = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let wait = libc::c_int::try_from(wait.as_millis()).unwrap_or(libc::c_int::MAX);
    // SAFETY: `ready` is one valid `pollfd` that lives through the call,
    // and `pipe` holds its descriptor open across it.
    let polled = unsafe { libc::poll(&raw mut ready, 1, wait) };
    if polled < 0 {
        let error = io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            io::ErrorKind::Interrupted,
            "premise: the parent polls the transcript pipe: {error}"
        );
        return Piece::Waiting;
    }
    if ready.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) == 0 {
        return Piece::Waiting;
    }
    let room = TRANSCRIPT_BYTES
        .saturating_add(1)
        .saturating_sub(printed.len())
        .min(PIECE);
    let mut block = vec![0_u8; room];
    match Read::read(&mut &*pipe, &mut block) {
        Ok(0) => Piece::Closed,
        Ok(read) => {
            let read = block.get(..read).expect("a read returns at most its room");
            let wanted = printed.len().saturating_add(read.len());
            if wanted > printed.capacity() {
                let grown = printed
                    .capacity()
                    .saturating_mul(2)
                    .clamp(wanted, TRANSCRIPT_BYTES + 1);
                printed.reserve_exact(grown - printed.len());
            }
            printed.extend_from_slice(read);
            Piece::Read
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) =>
        {
            Piece::Waiting
        }
        Err(error) => panic!("premise: the parent reads the transcript pipe: {error}"),
    }
}

/// Kills `child` where it still runs, reaps it and returns its status.
fn stopped(child: &mut std::process::Child) -> ExitStatus {
    let _ = child.kill();
    child
        .wait()
        .expect("premise: the parent reaps the command it killed")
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
    let status = status_bytes(|offered| Read::read(&mut &file, offered))?;
    let field = status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Seccomp_filters:"));
    let field = field.ok_or_else(|| std::io::Error::other("no Seccomp_filters field"))?;
    let count = std::str::from_utf8(field).map_err(std::io::Error::other)?;
    count.trim().parse().map_err(std::io::Error::other)
}

fn status_bytes(
    mut read: impl FnMut(&mut [u8]) -> std::io::Result<usize>,
) -> std::io::Result<Vec<u8>> {
    let most = usize::try_from(STATUS_BYTES + 1).map_err(std::io::Error::other)?;
    let mut status = Vec::new();
    let mut block = [0_u8; 4096];
    let mut interrupted = 0;
    while status.len() < most {
        let room = block.len().min(most - status.len());
        let offered = &mut block[..room];
        offered.fill(0);
        let read = match read(offered) {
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
    Ok(status)
}

#[test]
fn a_status_read_takes_its_bound_and_refuses_one_byte_past_it() {
    let bound = usize::try_from(STATUS_BYTES).expect("the bound fits a usize");
    for (given, kept) in [(bound, Some(bound)), (bound + 1, None)] {
        let mut left = given;
        let read = status_bytes(|block| {
            let taken = left.min(block.len());
            left -= taken;
            Ok(taken)
        });
        assert_eq!(read.map(|bytes| bytes.len()).ok(), kept, "{given} bytes");
    }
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
/// confirms a regular file. If either probe fails, `status_file` returns a
/// new error with the OS error's kind and leaves the descriptor open. If
/// the filesystem differs from procfs or the file type differs from
/// `S_IFREG`, `status_file` returns `InvalidData` and leaves the
/// descriptor open. A filter that answers the `open` in the kernel's place
/// can return the number of a regular procfs file that another value owns;
/// that number passes both probes, and the returned `File` then closes that
/// descriptor when it drops.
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
    let failed = |call: &str| {
        let error = io::Error::last_os_error();
        io::Error::new(
            error.kind(),
            format!("the status open returned {number}, whose {call} fails: {error}"),
        )
    };
    let mut system = mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `fstatfs` takes `number` by value and writes one `statfs`
    // into `system`, storage sized for it.
    if unsafe { libc::fstatfs(number, system.as_mut_ptr()) } != 0 {
        return Err(failed("fstatfs"));
    }
    let mut kind = mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `fstat` takes `number` by value and writes one `stat` into
    // `kind`, storage sized for it.
    if unsafe { libc::fstat(number, kind.as_mut_ptr()) } != 0 {
        return Err(failed("fstat"));
    }
    // SAFETY: both records start zeroed, and all-zero bytes form a valid
    // `statfs` and a valid `stat`.
    let (system, kind) = unsafe { (system.assume_init(), kind.assume_init()) };
    let regular = kind.st_mode & libc::S_IFMT == libc::S_IFREG;
    let procfs = i128::from(system.f_type) == i128::from(libc::PROC_SUPER_MAGIC);
    if !procfs || !regular {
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
        (Err(panic), answers) => {
            // Dropping the answering thread's panic payload during the
            // case's unwind could trigger a second panic.
            kept_threads::forget_payload(answers);
            panic::resume_unwind(panic)
        }
        (Ok(_), Err(panic)) => panic::resume_unwind(panic),
    }
}

struct Unruly;

impl Drop for Unruly {
    fn drop(&mut self) {
        panic!("the answering thread's payload panics as it drops");
    }
}

/// A second panic during an unwind aborts the process, so the case runs in
/// a fresh child, whose abort fails the case.
#[test]
fn a_join_where_both_threads_panic_resumes_the_case_s_panic_and_drops_no_other_payload() {
    in_child(
        "source::joined_tests::a_join_where_both_threads_panic_resumes_the_case_s_panic_and_drops_no_other_payload",
        || {
            let left = panic::catch_unwind(panic::AssertUnwindSafe(|| {
                thread::scope(|scope| {
                    let answers = scope.spawn(|| panic::resume_unwind(Box::new(Unruly)));
                    let case =
                        scope.spawn(|| panic::resume_unwind(Box::new("the case's own panic")));
                    joined(case, answers)
                })
            }));
            let payload = left
                .err()
                .and_then(|payload| payload.downcast_ref::<&str>().copied());
            assert_eq!(payload, Some("the case's own panic"));
        },
    );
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

type Identity = (u64, u64);

fn identity(status: &fs::Metadata) -> Identity {
    (status.dev(), status.ino())
}

/// A case's private directory, held open from its creation, and the
/// entries the case made in it. `Held::drop` removes each entry, newest
/// first, where the named entry's device and inode match the recorded
/// values, and then the directory where its path gives the held
/// directory's device and inode.
struct Held {
    path: PathBuf,
    directory: File,
    made: Vec<(String, Identity, libc::c_int)>,
}

impl Held {
    fn made(path: PathBuf) -> Self {
        let directory = private_directory(&path);
        Self {
            path,
            directory,
            made: Vec::new(),
        }
    }

    fn create(&mut self, name: &str) -> io::Result<File> {
        let file = created_within(&self.directory, name)?;
        let made = identity(&file.metadata()?);
        self.made.push((name.to_owned(), made, 0));
        Ok(file)
    }

    fn create_directory(&mut self, name: &str) -> io::Result<()> {
        let entry = entry_name(name)?;
        // SAFETY: `mkdirat` reads the NUL-terminated `entry`, which lives
        // through the call, and `self.directory` holds its descriptor open
        // across it.
        let made = unsafe { libc::mkdirat(self.directory.as_raw_fd(), entry.as_ptr(), 0o700) };
        if made != 0 {
            return Err(io::Error::last_os_error());
        }
        let made = entry_identity(&self.directory, name).ok_or_else(io::Error::last_os_error)?;
        self.made.push((name.to_owned(), made, libc::AT_REMOVEDIR));
        Ok(())
    }

    /// The path `/proc/self/fd/<n>`, where `n` is the held directory's
    /// descriptor.
    fn within(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))
    }

    /// Renames the entry `from` of the held directory to `to` with
    /// `RENAME_NOREPLACE` and records `to` for removal.
    fn renamed(&mut self, from: &str, to: &str) -> io::Result<()> {
        let (from, named) = (entry_name(from)?, entry_name(to)?);
        let at = libc::c_long::from(self.directory.as_raw_fd());
        // SAFETY: `renameat2` reads the two NUL-terminated names, which live
        // through the call, and `self.directory` holds its descriptor open
        // across it. `libc::syscall` reads six `long` operands after the
        // number, and each operand here is a `c_long`.
        let moved = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                at,
                from.as_ptr() as usize as libc::c_long,
                at,
                named.as_ptr() as usize as libc::c_long,
                libc::c_long::from(libc::RENAME_NOREPLACE),
                libc::c_long::from(0_u8),
            )
        };
        if moved != 0 {
            return Err(io::Error::last_os_error());
        }
        let made = entry_identity(&self.directory, to).ok_or_else(io::Error::last_os_error)?;
        self.made.push((to.to_owned(), made, 0));
        Ok(())
    }

    /// Makes the entry `name` of the held directory a symbolic link to
    /// `target` and records it for removal.
    fn planted(&mut self, target: &Path, name: &str) -> io::Result<()> {
        let (target, entry) = (
            CString::new(target.as_os_str().as_bytes())?,
            entry_name(name)?,
        );
        // SAFETY: `symlinkat` reads the two NUL-terminated strings, which
        // live through the call, and `self.directory` holds its descriptor
        // open across it.
        let made =
            unsafe { libc::symlinkat(target.as_ptr(), self.directory.as_raw_fd(), entry.as_ptr()) };
        if made != 0 {
            return Err(io::Error::last_os_error());
        }
        let made = entry_identity(&self.directory, name).ok_or_else(io::Error::last_os_error)?;
        self.made.push((name.to_owned(), made, 0));
        Ok(())
    }

    fn made_as(&self, name: &str) -> Option<Identity> {
        self.made
            .iter()
            .rev()
            .find(|(made, _, _)| made == name)
            .map(|(_, made, _)| *made)
    }

    fn moved_aside(&mut self, to: &Path) -> io::Result<()> {
        let from = CString::new(self.path.as_os_str().as_bytes())?;
        let named = CString::new(to.as_os_str().as_bytes())?;
        let at = libc::c_long::from(libc::AT_FDCWD);
        // SAFETY: `renameat2` reads the two NUL-terminated paths, which live
        // through the call. `libc::syscall` reads six `long` operands after
        // the number, and each operand here is a `c_long`.
        let moved = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                at,
                from.as_ptr() as usize as libc::c_long,
                at,
                named.as_ptr() as usize as libc::c_long,
                libc::c_long::from(libc::RENAME_NOREPLACE),
                libc::c_long::from(0_u8),
            )
        };
        if moved != 0 {
            return Err(io::Error::last_os_error());
        }
        to.clone_into(&mut self.path);
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        for (name, made, flags) in self.made.iter().rev() {
            remove_made(&self.directory, name, *made, *flags);
        }
        remove_held(&self.path, &self.directory);
    }
}

/// A symbolic link a case planted. `Planted::drop` removes the link when
/// its path names a link with the recorded device, inode and target.
struct Planted {
    path: PathBuf,
    made: Identity,
    target: PathBuf,
}

impl Planted {
    fn new(target: PathBuf, path: PathBuf) -> io::Result<Self> {
        std::os::unix::fs::symlink(&target, &path)?;
        let made = identity(&fs::symlink_metadata(&path)?);
        Ok(Self { path, made, target })
    }

    fn stands(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|link| identity(&link) == self.made)
            && fs::read_link(&self.path).is_ok_and(|target| target == self.target)
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        if self.stands() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// # Panics
///
/// Panics if creating or opening `path` fails or [`own_and_empty`] refuses
/// the opened directory.
fn private_directory(path: &Path) -> File {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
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
    match first_entry(directory) {
        Ok(None) => Ok(()),
        Ok(Some(name)) => Err(format!("it holds {name:?}")),
        Err(error) => Err(format!("the directory is unlisted: {error}")),
    }
}

/// The storage of one `getdents64` call, aligned for the kernel's
/// `linux_dirent64` records.
#[repr(C, align(8))]
struct Records([u8; 4096]);

/// Reads `directory` from its start with `getdents64` through its
/// descriptor and returns the first name other than `.` and `..`.
fn first_entry(directory: &File) -> io::Result<Option<OsString>> {
    let number = directory.as_raw_fd();
    // SAFETY: `lseek` takes the descriptor `directory` holds open by value
    // and reads no memory.
    if unsafe { libc::lseek(number, 0, libc::SEEK_SET) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut records = Records([0; 4096]);
    let room = libc::c_long::try_from(records.0.len()).expect("a listing's room fits a c_long");
    loop {
        // SAFETY: `getdents64` writes at most `room` bytes, the length of
        // `records`, into `records`, which lives through the call, and
        // `directory` holds `number` open across it. `libc::syscall` reads
        // six `long` operands after the number, and each operand here is a
        // `c_long`.
        let read = unsafe {
            libc::syscall(
                libc::SYS_getdents64,
                libc::c_long::from(number),
                records.0.as_mut_ptr() as usize as libc::c_long,
                room,
                libc::c_long::from(0_u8),
                libc::c_long::from(0_u8),
                libc::c_long::from(0_u8),
            )
        };
        let read = usize::try_from(read).map_err(|_| io::Error::last_os_error())?;
        if read == 0 {
            return Ok(None);
        }
        let listed = records.0.get(..read).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a listing of {} bytes returned {read}", records.0.len()),
            )
        })?;
        let mut at = 0_usize;
        while let Some(record) = listed.get(at..).filter(|record| !record.is_empty()) {
            // `linux_dirent64` holds the record's length at bytes 16 and 17
            // and the NUL-terminated name from byte 19.
            let length = record
                .get(16..18)
                .map(|length| usize::from(u16::from_ne_bytes([length[0], length[1]])))
                .filter(|&length| (20..=record.len()).contains(&length))
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "a listing record is malformed")
                })?;
            let name = record[19..length].split(|&byte| byte == 0).next();
            let name = name.unwrap_or_default();
            if name != b"." && name != b".." {
                return Ok(Some(OsString::from_vec(name.to_vec())));
            }
            at = at.checked_add(length).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "a listing passes its bound")
            })?;
        }
    }
}

/// `entry_name` returns `InvalidInput` for a name that is empty, `.` or
/// `..`, or contains `/` or NUL. Each accepted name is a single path
/// component.
fn entry_name(name: &str) -> io::Result<CString> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name:?} names no entry of the directory"),
        ));
    }
    CString::new(name).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))
}

fn created_within(directory: &File, name: &str) -> io::Result<File> {
    let entry = entry_name(name)?;
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mode: libc::c_uint = 0o600;
    // SAFETY: `openat` reads the NUL-terminated `entry`, which lives through
    // the call, and `directory` holds its descriptor open across it.
    let number = unsafe { libc::openat(directory.as_raw_fd(), entry.as_ptr(), flags, mode) };
    if number < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` created the file under `O_EXCL` and returned `number`,
    // its new descriptor, which the returned `File` owns alone.
    Ok(unsafe { File::from_raw_fd(number) })
}

fn entry_identity(directory: &File, name: &str) -> Option<Identity> {
    let entry = entry_name(name).ok()?;
    let mut status = mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: `fstatat` reads the NUL-terminated `entry` and writes one
    // `stat` into `status`, storage sized for it; both live through the
    // call, and `directory` holds its descriptor open across it.
    let read = unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            entry.as_ptr(),
            status.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    // SAFETY: `status` starts zeroed, and all-zero bytes form a valid `stat`.
    let status = unsafe { status.assume_init() };
    (read == 0).then_some((status.st_dev, status.st_ino))
}

fn remove_held(path: &Path, directory: &File) {
    let held = directory.metadata().map(|status| identity(&status)).ok();
    if held.is_some()
        && fs::symlink_metadata(path)
            .map(|status| identity(&status))
            .ok()
            == held
    {
        let _ = fs::remove_dir(path);
    }
}

fn remove_made(directory: &File, name: &str, made: Identity, flags: libc::c_int) {
    let Ok(entry) = entry_name(name) else {
        return;
    };
    if entry_identity(directory, name) == Some(made) {
        // SAFETY: `unlinkat` reads the NUL-terminated `entry`, which lives
        // through the call, and `directory` holds its descriptor open
        // across it.
        unsafe { libc::unlinkat(directory.as_raw_fd(), entry.as_ptr(), flags) };
    }
}

const TRANSCRIPT_CASE: &str =
    "source::joined_tests::a_child_transcript_leaves_an_entry_at_its_old_scratch_name_as_it_stands";

#[test]
fn a_child_transcript_leaves_an_entry_at_its_old_scratch_name_as_it_stands() {
    let planted =
        scratch("child-a_child_transcript_leaves_an_entry_at_its_old_scratch_name_as_it_stands");
    let held = (!is_child(TRANSCRIPT_CASE)).then(|| {
        let mut private = Held::made(scratch("transcript-sentinel"));
        let mut sentinel = private.create("sentinel").unwrap();
        sentinel.write_all(b"sentinel").unwrap();
        let target = std::path::absolute(&private.path).unwrap().join("sentinel");
        let link = Planted::new(target, planted.clone()).unwrap();
        let made = sentinel.metadata().map(|status| identity(&status)).ok();
        let resolved = fs::metadata(&planted).map(|status| identity(&status)).ok();
        assert!(
            made.is_some() && resolved == made,
            "premise: the planted link resolves to the held sentinel: {resolved:?} and {made:?}"
        );
        (private, sentinel, link)
    });
    in_child(TRANSCRIPT_CASE, || {});
    let Some((_private, mut sentinel, link)) = held else {
        return;
    };
    let stands = link.stands();
    let resolved = fs::metadata(&planted).map(|status| identity(&status)).ok();
    let made = sentinel.metadata().map(|status| identity(&status)).ok();
    let mut kept = Vec::new();
    let read =
        io::Seek::rewind(&mut sentinel).and_then(|()| (&sentinel).take(9).read_to_end(&mut kept));
    assert!(
        stands,
        "the planted link stands, with its identity and target"
    );
    assert!(
        made.is_some() && resolved == made,
        "the planted link resolves to the held sentinel: {resolved:?} and {made:?}"
    );
    assert!(read.is_ok(), "the sentinel reads: {read:?}");
    assert_eq!(kept, b"sentinel");
}

#[test]
fn the_transcript_case_passes_under_a_relative_temporary_directory() {
    use std::os::unix::fs::OpenOptionsExt;
    let mut held = Held::made(scratch("relative-temporary-directory"));
    held.create_directory("tmp")
        .expect("premise: the case makes its temporary directory");
    let within = held.within();
    let ran = rerun(TRANSCRIPT_CASE, &[("TMPDIR", "tmp")], Some(&within));
    let printed = String::from_utf8_lossy(&ran.printed);
    let made = held.made_as("tmp");
    let left = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(within.join("tmp"))
        .and_then(|tmp| {
            let listed = identity(&tmp.metadata()?);
            if Some(listed) != made {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("tmp gives {listed:?}, made as {made:?}"),
                ));
            }
            first_entry(&tmp)
        });
    assert!(
        passed(&ran),
        "the transcript case under TMPDIR=tmp ended with {:?} and printed:\n{printed}",
        ran.status
    );
    assert!(
        matches!(left, Ok(None)),
        "the case leaves its temporary directory empty: {left:?}"
    );
}

#[test]
fn the_watch_s_openat_0_case_passes_under_rust_backtrace() {
    let case = "source::joined_tests::a_watch_behind_a_filter_that_answers_openat_with_0_refuses_and_leaves_descriptor_0";
    let ran = rerun(case, &[("RUST_BACKTRACE", "1")], None);
    let printed = String::from_utf8_lossy(&ran.printed);
    assert!(
        passed(&ran),
        "the openat-0 case under RUST_BACKTRACE=1 ended with {:?} and printed:\n{printed}",
        ran.status
    );
}

#[test]
fn a_name_under_the_held_descriptor_s_path_resolves_in_the_held_directory_when_its_path_gives_another()
 {
    let mut held = Held::made(scratch("held-directory-within"));
    let mut other = Held::made(scratch("held-directory-within-other"));
    let (recorded, aside) = (held.path.clone(), scratch("held-directory-within-aside"));
    fs::rename(&recorded, &aside).expect("premise: the case moves the held directory aside");
    other
        .moved_aside(&recorded)
        .expect("premise: the other directory takes the recorded path");
    let base = held.within();
    let probe = Planted::new(PathBuf::from("target"), base.join("probe"))
        .expect("premise: the case plants a probe");
    let (in_held, in_other) = (first_entry(&held.directory), first_entry(&other.directory));
    drop(probe);
    aside.clone_into(&mut held.path);
    assert_eq!(
        in_held.ok().flatten(),
        Some(OsString::from("probe")),
        "the probe is an entry of the held directory"
    );
    assert_eq!(
        in_other.ok().flatten(),
        None,
        "the other directory holds no entry"
    );
}

#[test]
fn a_planted_link_replaced_by_one_of_equal_target_reads_as_replaced() {
    let mut held = Held::made(scratch("planted-link-replaced"));
    let target = std::path::absolute(&held.path).unwrap().join("target");
    let path = held.within().join("link");
    let planted =
        Planted::new(target.clone(), path.clone()).expect("premise: the case plants a link");
    let stood = planted.stands();
    let replaced = held
        .renamed("link", "aside")
        .and_then(|()| held.planted(&target, "link"));
    let stands = planted.stands();
    drop(planted);
    let left = fs::read_link(&path).map(drop).map_err(|error| error.kind());
    assert!(stood, "premise: the planted link stands");
    assert!(
        replaced.is_ok(),
        "premise: a link of equal target replaces it: {replaced:?}"
    );
    assert!(!stands, "the replacing link reads as replaced");
    assert_eq!(left, Ok(()), "the drop leaves the replacing link");
}

fn faulted(end: libc::c_int) -> bool {
    let unmapped = std::ptr::without_provenance::<libc::c_void>(8);
    // SAFETY: The kernel checks the address 8 and fails the call with
    // `EFAULT`, so the call reads no memory of this process.
    let wrote = unsafe { libc::write(end, unmapped, 1) };
    wrote == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT)
}

/// A `write` from an unmapped address into an empty pipe fails with `EFAULT`
/// and leaves an empty slot in the pipe, which `poll` reports as readable.
/// A blocking read of that pipe waits for the next byte or for the last
/// writer's close.
#[test]
fn a_command_that_leaves_an_empty_slot_in_its_pipe_ends_at_its_deadline() {
    let (read, write) = io::pipe().expect("premise: the case makes a pipe");
    assert!(
        faulted(write.as_raw_fd()),
        "premise: a write from an unmapped address fails with EFAULT"
    );
    let mut ready = libc::pollfd {
        fd: read.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut unread: libc::c_int = -1;
    // SAFETY: `ready` is one valid `pollfd` and `unread` one `int`, each of
    // which lives through its call, and `read` holds its descriptor open
    // across both.
    let (polled, counted) = unsafe {
        (
            libc::poll(&raw mut ready, 1, 0),
            libc::ioctl(read.as_raw_fd(), libc::FIONREAD, &raw mut unread),
        )
    };
    assert!(
        polled >= 0 && (counted, unread) == (0, 0),
        "premise: the case polls its pipe, which holds no byte: {polled}, {counted}, {unread}"
    );
    if ready.revents & libc::POLLIN == 0 {
        eprintln!("not run: this kernel leaves no empty slot behind a write that fails");
        return;
    }
    let mut command = Command::new("sleep");
    command.arg("30");
    // SAFETY: the hook runs in the child between `fork` and `exec` and
    // calls `write`, which is async-signal-safe.
    unsafe {
        command.pre_exec(|| match faulted(libc::STDOUT_FILENO) {
            true => Ok(()),
            false => Err(io::Error::from_raw_os_error(libc::EIO)),
        });
    }
    let deadline = Duration::from_secs(2);
    let began = Instant::now();
    let ran = transcribed(command, deadline);
    let took = began.elapsed();
    assert_eq!(
        ran.status, None,
        "the runner kills the command at its deadline"
    );
    assert!(
        took < deadline + Duration::from_secs(5),
        "the run returns inside its deadline's slack: {took:?}"
    );
}

#[test]
fn a_transcript_of_exactly_its_bound_is_kept_whole_and_one_byte_more_is_cut() {
    for (printed, cut) in [(TRANSCRIPT_BYTES, false), (TRANSCRIPT_BYTES + 1, true)] {
        let mut command = Command::new("sh");
        command.args(["-c", &format!("head -c {printed} /dev/zero")]);
        let ran = transcribed(command, CHILD_DEADLINE);
        assert_eq!(
            (ran.cut, ran.printed.len()),
            (cut, TRANSCRIPT_BYTES),
            "a command that prints {printed} bytes"
        );
        assert!(
            ran.printed.capacity() <= TRANSCRIPT_BYTES + 1,
            "a command that prints {printed} bytes leaves a capacity of {}",
            ran.printed.capacity()
        );
    }
}

#[test]
fn a_command_that_prints_past_the_transcript_bound_is_cut_at_it_and_killed_inside_its_deadline() {
    let printed = TRANSCRIPT_BYTES * 4;
    let mut command = Command::new("sh");
    command.args([
        "-c",
        &format!("head -c {printed} /dev/zero; exec sleep 120"),
    ]);
    let started = Instant::now();
    let ran = transcribed(command, CHILD_DEADLINE);
    let took = started.elapsed();
    assert!(
        ran.cut && ran.printed.len() == TRANSCRIPT_BYTES,
        "the transcript is cut at its bound: cut {}, {} bytes",
        ran.cut,
        ran.printed.len()
    );
    assert_eq!(
        ran.status.and_then(|status| status.signal()),
        Some(libc::SIGKILL),
        "the runner kills the command at the cut"
    );
    assert!(
        took < CHILD_DEADLINE / 4,
        "the run returns at the cut, after {took:?}"
    );
}

#[test]
fn a_run_returns_at_its_command_s_exit_while_a_process_it_started_holds_the_pipe() {
    let mut command = Command::new("sh");
    command.args(["-c", "(exec sleep 10) & printf transcribed"]);
    let started = Instant::now();
    let ran = transcribed(command, CHILD_DEADLINE);
    let took = started.elapsed();
    assert!(
        ran.status.is_some_and(|status| status.success()) && !ran.cut,
        "the command exits with success: {:?}",
        ran.status
    );
    assert_eq!(ran.printed, b"transcribed");
    assert!(
        took < Duration::from_secs(5),
        "the run returns at the command's exit, after {took:?}"
    );
}

#[test]
fn a_run_behind_a_filter_that_refuses_memfd_create_transcribes_its_command() {
    in_child(
        "source::joined_tests::a_run_behind_a_filter_that_refuses_memfd_create_transcribes_its_command",
        || {
            for refusal in [libc::EINVAL, libc::EACCES] {
                answer_with(
                    libc::SYS_memfd_create,
                    libc::SECCOMP_RET_ERRNO | refusal.unsigned_abs(),
                );
                // SAFETY: `memfd_create` requires the name pointer to remain
                // valid through the terminating NUL until the call returns.
                let made = unsafe { libc::memfd_create(c"probe".as_ptr(), libc::MFD_CLOEXEC) };
                let error = io::Error::last_os_error().raw_os_error();
                assert_eq!(
                    (made, error),
                    (-1, Some(refusal)),
                    "premise: the filter refuses memfd_create"
                );
                let mut command = Command::new("sh");
                command.args(["-c", "printf transcribed"]);
                let ran = transcribed(command, CHILD_DEADLINE);
                assert!(
                    ran.status.is_some_and(|status| status.success()) && !ran.cut,
                    "error {refusal}: the command exits with success: {:?}",
                    ran.status
                );
                assert_eq!(ran.printed, b"transcribed", "error {refusal}");
            }
        },
    );
}

#[test]
fn a_move_aside_leaves_a_directory_planted_at_its_destination() {
    let mut held = Held::made(scratch("held-directory-move"));
    let planted = Held::made(scratch("held-directory-move-planted"));
    let moved = held
        .moved_aside(&planted.path)
        .map_err(|error| error.kind());
    let at = |path: &Path| {
        fs::symlink_metadata(path)
            .map(|status| identity(&status))
            .ok()
    };
    let planted_stays = at(&planted.path)
        == planted
            .directory
            .metadata()
            .map(|status| identity(&status))
            .ok();
    let held_stays = at(&held.path)
        == held
            .directory
            .metadata()
            .map(|status| identity(&status))
            .ok();
    let path = held.path.clone();
    drop((held, planted));
    assert_eq!(
        moved,
        Err(io::ErrorKind::AlreadyExists),
        "the move refuses the planted directory"
    );
    assert!(
        planted_stays,
        "the planted directory stays at the destination"
    );
    assert!(held_stays, "the held directory stays at {path:?}");
}

#[test]
fn a_creation_in_a_held_directory_refuses_a_name_that_is_no_entry_of_it() {
    let held = Held::made(scratch("held-directory-names"));
    let outside = format!("campaign-monitor-escape-{}", std::process::id());
    let escape = format!("../{outside}");
    let beside = held.path.with_file_name(&outside);
    let names = ["", ".", "..", "a/b", escape.as_str(), "nul\0"];
    let created = names.map(|name| (name, created_within(&held.directory, name)));
    for (_, file) in &created {
        let made = file.as_ref().ok().and_then(|file| file.metadata().ok());
        let made = made.map(|status| identity(&status));
        if made.is_some()
            && fs::symlink_metadata(&beside)
                .map(|status| identity(&status))
                .ok()
                == made
        {
            let _ = fs::remove_file(&beside);
        }
    }
    let left = first_entry(&held.directory);
    for (name, file) in created {
        assert_eq!(
            file.map(drop).map_err(|error| error.kind()),
            Err(io::ErrorKind::InvalidInput),
            "the name {name:?} is refused"
        );
    }
    assert!(
        matches!(left, Ok(None)),
        "the held directory holds no entry: {left:?}"
    );
}

#[test]
fn a_held_directory_lists_through_its_descriptor_behind_a_filter_that_refuses_openat() {
    in_child(
        "source::joined_tests::a_held_directory_lists_through_its_descriptor_behind_a_filter_that_refuses_openat",
        || {
            let empty = Held::made(scratch("held-directory-listing-empty"));
            let mut filled = Held::made(scratch("held-directory-listing-filled"));
            filled
                .create("entry")
                .expect("premise: the case adds an entry");
            let refused = libc::SECCOMP_RET_ERRNO | libc::EACCES.unsigned_abs();
            answer_with(libc::SYS_openat, refused);
            #[cfg(target_arch = "x86_64")]
            answer_with(libc::SYS_open, refused);
            let probed = File::open("/proc/self/status").map(drop);
            assert_eq!(
                probed.map_err(|error| error.raw_os_error()),
                Err(Some(libc::EACCES)),
                "premise: the filter refuses openat"
            );
            assert_eq!(own_and_empty(&empty.directory), Ok(()));
            assert_eq!(
                own_and_empty(&filled.directory),
                Err("it holds \"entry\"".to_owned())
            );
        },
    );
}

#[test]
fn a_held_directory_whose_path_gives_another_directory_is_left_as_it_stands() {
    let path = scratch("held-directory-replaced");
    let mut held = Held::made(path.clone());
    held.moved_aside(&scratch("held-directory-replaced-aside"))
        .expect("premise: the held directory moves aside");
    let other = Held::made(path.clone());
    remove_held(&path, &held.directory);
    let at_path = fs::symlink_metadata(&path)
        .map(|status| identity(&status))
        .ok();
    let stands = at_path.is_some()
        && at_path
            == other
                .directory
                .metadata()
                .map(|status| identity(&status))
                .ok();
    let aside = held.path.clone();
    drop((other, held));
    let gone = [&path, &aside].map(|path| {
        fs::symlink_metadata(path)
            .map(drop)
            .map_err(|error| error.kind())
    });
    assert!(stands, "the other directory at the held one's path stands");
    assert_eq!(
        gone,
        [Err(io::ErrorKind::NotFound), Err(io::ErrorKind::NotFound)],
        "each drop removes its own directory"
    );
}

#[test]
fn a_case_that_panics_leaves_no_entry_of_its_held_directory() {
    let path = scratch("held-directory-unwound");
    let link = scratch("held-directory-unwound-link");
    let unwound = panic::catch_unwind(|| {
        let mut held = Held::made(path.clone());
        held.create("sentinel")
            .expect("premise: the case adds an entry");
        let target = std::path::absolute(&path).unwrap().join("sentinel");
        let _planted = Planted::new(target, link.clone()).expect("premise: the case plants a link");
        panic::resume_unwind(Box::new("the case's own panic"));
    });
    let left = [&path, &link].map(|path| {
        fs::symlink_metadata(path)
            .map(drop)
            .map_err(|error| error.kind())
    });
    let payload = unwound
        .err()
        .and_then(|payload| payload.downcast_ref::<&str>().copied());
    assert_eq!(
        payload,
        Some("the case's own panic"),
        "premise: the case's body reaches its own panic"
    );
    assert_eq!(
        left,
        [Err(io::ErrorKind::NotFound), Err(io::ErrorKind::NotFound)],
        "the unwound case leaves no directory and no link"
    );
}

#[test]
fn a_watch_behind_a_filter_that_answers_openat_with_0_where_0_is_closed_refuses_with_the_probe_s_error()
 {
    in_child(
        "source::joined_tests::a_watch_behind_a_filter_that_answers_openat_with_0_where_0_is_closed_refuses_with_the_probe_s_error",
        || {
            // SAFETY: `close` takes descriptor 0 by value; the child reads
            // nothing from it.
            let closed = unsafe { libc::close(0) };
            assert_eq!(closed, 0, "premise: the child closes descriptor 0");
            answer_with_0(libc::SYS_openat);
            #[cfg(target_arch = "x86_64")]
            answer_with_0(libc::SYS_open);
            let hook = panic::take_hook();
            panic::set_hook(Box::new(|_| {}));
            let refused = panic::catch_unwind(watched);
            panic::set_hook(hook);
            let refused = refused.expect_err("the watch refuses a status it cannot probe");
            let text = refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            let premise = "premise: this thread reads its filter count ahead of the install";
            let failed = format!(
                "returned 0, whose fstatfs fails: Bad file descriptor (os error {})",
                libc::EBADF
            );
            assert!(
                text.starts_with(premise) && text.contains(&failed),
                "{text}"
            );
        },
    );
}

#[test]
fn a_name_in_a_held_directory_that_gives_another_file_is_left_as_it_stands() {
    let mut held = Held::made(scratch("held-directory-remove"));
    let within = format!("/proc/self/fd/{}", held.directory.as_raw_fd());
    let made = held
        .create("entry")
        .expect("premise: the case adds an entry");
    let made = identity(
        &made
            .metadata()
            .expect("premise: the made file has a status"),
    );
    let moved = fs::rename(format!("{within}/entry"), format!("{within}/moved"));
    let other = held.create("entry");
    remove_made(&held.directory, "entry", made, 0);
    let kept = entry_identity(&held.directory, "entry");
    remove_made(&held.directory, "moved", made, 0);
    let gone = entry_identity(&held.directory, "moved");
    assert!(
        moved.is_ok() && other.is_ok(),
        "premise: another file stands at the made file's first name: {moved:?}, {other:?}"
    );
    assert!(
        kept.is_some() && kept != Some(made),
        "the name that gives another file is left: {kept:?}"
    );
    assert_eq!(gone, None, "the name that gives the made file is removed");
}

#[test]
fn a_held_directory_passes_only_at_mode_0700_with_no_entry() {
    let mut held = Held::made(scratch("held-directory-checks"));
    let directory = held
        .directory
        .try_clone()
        .expect("premise: the case copies the held descriptor");
    let moded = |mode| directory.set_permissions(fs::Permissions::from_mode(mode));
    let marked = moded(0o2700)
        .and_then(|()| directory.metadata())
        .map(|status| (status.mode() & 0o7777, own_and_empty(&directory)));
    let widened = moded(0o755).map(|()| own_and_empty(&directory));
    let narrowed = moded(0o700).map(|()| own_and_empty(&directory));
    held.create("entry")
        .expect("premise: the case adds an entry");
    let filled = own_and_empty(&directory);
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
    assert_eq!(
        filled,
        Err("it holds \"entry\"".to_owned()),
        "a directory with an entry is refused for that entry"
    );
}

#[test]
fn a_file_created_through_a_held_directory_stands_in_it_where_its_name_gives_another_directory() {
    let path = scratch("held-directory-create");
    let mut held = Held::made(path.clone());
    held.moved_aside(&scratch("held-directory-create-moved"))
        .expect("premise: the held directory moves aside");
    let other = Held::made(path.clone());
    let created = held.create("sentinel");
    let made = created
        .as_ref()
        .ok()
        .and_then(|created| created.metadata().ok())
        .map(|status| identity(&status));
    let in_held = fs::symlink_metadata(held.path.join("sentinel"))
        .map(|status| identity(&status))
        .ok();
    let at_name = fs::symlink_metadata(path.join("sentinel")).map(drop);
    let again = created_within(&held.directory, "sentinel").map(drop);
    drop((other, held));
    assert!(
        made.is_some() && in_held == made,
        "the file stands in the held directory: {in_held:?} and {made:?}"
    );
    assert_eq!(
        at_name.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound),
        "the directory at the old name holds no such file"
    );
    assert_eq!(
        again.map_err(|error| error.kind()),
        Err(io::ErrorKind::AlreadyExists),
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

#[test]
fn a_watch_behind_a_filter_that_fails_fstatfs_refuses_with_the_probe_s_error() {
    in_child(
        "source::joined_tests::a_watch_behind_a_filter_that_fails_fstatfs_refuses_with_the_probe_s_error",
        || {
            answer_with(
                libc::SYS_fstatfs,
                libc::SECCOMP_RET_ERRNO | libc::EIO.unsigned_abs(),
            );
            let refused =
                panic::catch_unwind(watched).expect_err("the watch refuses a failed probe");
            let text = refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            let premise = "premise: this thread reads its filter count ahead of the install";
            let failed = format!(
                "whose fstatfs fails: Input/output error (os error {})",
                libc::EIO
            );
            assert!(
                text.starts_with(premise)
                    && text.contains(&failed)
                    && !text.contains("InvalidData"),
                "{text}"
            );
        },
    );
}

#[test]
fn a_watch_behind_a_filter_that_refuses_prctl_panics_with_the_error_and_adds_no_filter() {
    in_child(
        "source::joined_tests::a_watch_behind_a_filter_that_refuses_prctl_panics_with_the_error_and_adds_no_filter",
        || {
            answer_with(
                libc::SYS_prctl,
                libc::SECCOMP_RET_ERRNO | libc::EPERM.unsigned_abs(),
            );
            let before = filters().expect("premise: the child reads its filter count");
            let refused =
                panic::catch_unwind(watched).expect_err("the watch refuses a refused prctl");
            let text = refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            let after = filters().expect("premise: the child reads its filter count");
            let premise = "premise: this thread sets no_new_privs";
            let failed = format!("(os error {})", libc::EPERM);
            assert!(text.contains(premise) && text.contains(&failed), "{text}");
            assert_eq!(after, before, "the refused watch adds no filter");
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
