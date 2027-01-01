//! Each process of the library's test executable marks the descriptors above 2 that it was
//! started with close-on-exec. After the test process exits, a watcher process sends SIGKILL to
//! each registered child and, on kernels that support group signaling, to the process group that
//! child leads.
//!
//! [`arrange`] runs from `.init_array` before `main` and records each setup result in
//! [`Arranged`]. [`arrange`] assumes the process is single-threaded during setup. A part that
//! fails leaves its field false, and the process runs on with the other parts.
//!
//! - It sets close-on-exec on each descriptor above 2 that is open at that point. On Linux 5.11
//!   or later, a successful `CLOSE_RANGE_CLOEXEC` makes `exec` close the marked descriptors, an
//!   inherited lock descriptor above 2 among them. A descriptor opened later keeps the flag its
//!   opener gives it.
//! - It starts a watcher process in a session of its own, which holds a process descriptor of
//!   this process.
//!
//! After this process ends, by any exit, the watcher sends SIGKILL to each child it holds and to
//! the process group that child leads (`PIDFD_SIGNAL_PROCESS_GROUP`, Linux 6.9). The group signal
//! reaches the descendants of a stand-in shell that stay in the shell's group. The child opened
//! the descriptor on itself, and the descriptor binds the signal target to the original group
//! across numeric ID reuse. On a kernel that refuses the group signal, the watcher signals each
//! child alone. The kernel permits the watcher's SIGKILL if the watcher's real or effective
//! user ID matches the child's real or saved set-user-ID, or if the watcher holds `CAP_KILL` in
//! the child's user namespace.
//!
//! The fork handlers cover direct children that this process creates through the C library's
//! `fork` on threads outside [`exempt`]. Group signaling covers descendants that remain in a
//! registered child's group.
//!
//! Ahead of a start through `Start::of`, the process [`arrange`] ran in asks the system allocator
//! to return free memory to the system, at most one claim of a trim in `TRIM_EVERY`
//! (`trim_ahead_of_a_start`, on glibc).
//!
//! On glibc, [`arrange`] also fixes the allocator's trim threshold at `TRIM_THRESHOLD`, glibc's
//! built-in default, in the place of a value the environment gave. The call ends glibc's raising
//! of the trim and mmap thresholds at the free of a large mapped block. Not every later free
//! tries a trim: glibc tries one at a free whose chunk, joined with the free chunks beside it,
//! measures 64 KiB or more, and then trims an arena's top of `TRIM_THRESHOLD` bytes or more. A
//! trim keeps the allocator's top padding and returns whole pages, so it can return nothing. The
//! call leaves the mmap threshold at the value it had.

use std::cell::Cell;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
#[cfg(target_env = "gnu")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

use rustix::io::fcntl_dupfd_cloexec;
use rustix::process::{Signal, parent_process_death_signal, set_parent_process_death_signal};

use crate::process::{self, pidfd};

/// The id of the process `arrange` ran in.
static OWNER: AtomicI32 = AtomicI32::new(0);
/// The id of the process that last entered `fork`: in a child, its parent at the fork.
static FORKER: AtomicI32 = AtomicI32::new(0);
/// The owner's end of the record socket, or -1 until a watcher answers at startup.
static REPORT: AtomicI32 = AtomicI32::new(-1);
/// When `SPARE` holds a descriptor, `forked` closes the child's copy. The close frees one
/// descriptor slot for the child's process descriptor when the child's soft `RLIMIT_NOFILE`
/// exceeds `SPARE`'s number.
static SPARE: AtomicI32 = AtomicI32::new(-1);
/// Whether the watcher answered [`GROUPED`].
static GROUPS: AtomicBool = AtomicBool::new(false);
/// Whether `close_range` marked the descriptors above 2 close-on-exec.
static WITHHELD: AtomicBool = AtomicBool::new(false);
/// Whether `pthread_atfork` registered the fork handlers.
static HANDLED: AtomicBool = AtomicBool::new(false);
/// Whether `mallopt` took the trim threshold.
#[cfg(target_env = "gnu")]
static FIXED: AtomicBool = AtomicBool::new(false);
/// [`arrange`] records the calling thread's parent-death signal: 0 for none, -1 before the read
/// or on error.
static INHERITED: AtomicI32 = AtomicI32::new(-1);

thread_local! {
    /// Whether the thread runs inside [`exempt`]. The constant initializer and `Cell<bool>`'s
    /// trivial drop semantics let the fork handler read `EXEMPT` with a plain thread-local load.
    static EXEMPT: Cell<bool> = const { Cell::new(false) };
}

/// The pause in milliseconds between two group probes of an ended child.
const LOOK_MS: libc::c_int = 20;
/// The bound in milliseconds on the watcher's startup answer and on a forked child's handoff.
const ANSWER_MS: libc::c_int = 10_000;
/// The owner's byte that releases the intermediate child of the startup.
const GO: u8 = b's';
/// The watcher's startup answer when its group-signal probe fails.
const WATCHED: u8 = b'w';
/// The watcher's startup answer when its group-signal probe succeeds.
const GROUPED: u8 = b'g';
/// The byte of a handoff record. [`acknowledge`] queues [`ACK`] with this value.
const HANDED: u8 = b'h';
/// The forked child exits with this status if it survives its SIGKILL request.
const UNSIGNALLED: libc::c_int = 127;
/// `raised` and `watched` place each descriptor copy at or above `FLOOR`, above the standard
/// streams.
const FLOOR: RawFd = 3;
const NULL_DEVICE: libc::dev_t = libc::makedev(1, 3);

const UNREQUESTED: &[u8] = b"kestrike-tools: a forked child of the test process ends before its \
    program: the kernel refused its request for SIGKILL at the exit of the forking thread\n";
const ORPHANED: &[u8] = b"kestrike-tools: a forked child of the test process ends before its \
    program: the test process ended first\n";
const UNHANDED: &[u8] = b"kestrike-tools: a forked child of the test process ends before its \
    program: the watcher did not acknowledge its process descriptor\n";

/// One operand of the C library's variadic `syscall`: a long word. Each raw call passes six, the
/// number musl's `syscall` reads.
type Word = libc::c_long;

/// A zero operand: an absent `siginfo_t` pointer, an empty flag word, or an operand past those
/// the kernel's call reads.
const ZERO: Word = 0;

/// The trim threshold in bytes that [`arrange`] sets: glibc's built-in default of both the trim
/// and the mmap threshold.
#[cfg(target_env = "gnu")]
const TRIM_THRESHOLD: libc::c_int = 128 << 10;

/// The setup results of [`arrange`] in this process. [`arrange`] continues after a setup step
/// fails and reports each step's outcome separately.
///
/// - `withheld`: `close_range` marked the descriptors above 2 close-on-exec.
/// - `handled`: `pthread_atfork` registered the fork handlers.
/// - `watched`: the watcher answered within [`ANSWER_MS`] at startup and the process kept the
///   record socket. The field records that handshake and stays true if the watcher ends later.
/// - `grouped`: the watcher answered [`GROUPED`]. `watched` and `grouped` are both false when
///   the startup handshake failed.
/// - `fixed`: on glibc, `mallopt` took `TRIM_THRESHOLD` as the trim threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Arranged {
    pub(crate) withheld: bool,
    pub(crate) handled: bool,
    pub(crate) watched: bool,
    pub(crate) grouped: bool,
    #[cfg(target_env = "gnu")]
    pub(crate) fixed: bool,
}

pub(crate) fn arranged() -> Arranged {
    Arranged {
        withheld: WITHHELD.load(Ordering::SeqCst),
        handled: HANDLED.load(Ordering::SeqCst),
        watched: REPORT.load(Ordering::SeqCst) >= 0,
        grouped: GROUPS.load(Ordering::SeqCst),
        #[cfg(target_env = "gnu")]
        fixed: FIXED.load(Ordering::SeqCst),
    }
}

/// `exempt` runs `start` and makes the fork handlers skip each child that the calling thread
/// forks inside `start`. Such a child keeps the parent-death setting its starter gives it and
/// stays unregistered with the watcher, so it can outlive the process that starts it. `exempt`
/// affects only the calling thread and restores its previous `EXEMPT` value on exit.
pub(crate) fn exempt<T>(start: impl FnOnce() -> T) -> T {
    struct Restored(bool);
    impl Drop for Restored {
        fn drop(&mut self) {
            EXEMPT.set(self.0);
        }
    }
    let _restored = Restored(EXEMPT.replace(true));
    start()
}

pub(crate) fn inherited_death_signal() -> libc::c_int {
    INHERITED.load(Ordering::SeqCst)
}

pub(crate) fn watcher_answered() -> bool {
    arranged().watched
}

pub(crate) fn fork_handlers_registered() -> bool {
    arranged().handled
}

extern "C" fn arrange() {
    let inherited = parent_process_death_signal().map(|signal| signal.map_or(0, Signal::as_raw));
    INHERITED.store(inherited.unwrap_or(-1), Ordering::SeqCst);
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    let own = unsafe { libc::getpid() };
    OWNER.store(own, Ordering::SeqCst);
    let marked = close_range(3, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC);
    WITHHELD.store(marked, Ordering::SeqCst);
    #[cfg(target_env = "gnu")]
    {
        // SAFETY: `mallopt` takes two integers and writes the allocator's own settings. `arrange`
        // assumes that the process is single-threaded during setup, as the module states, so no
        // other thread reads or writes those settings at a free beside the call.
        let set = unsafe { libc::mallopt(libc::M_TRIM_THRESHOLD, TRIM_THRESHOLD) };
        FIXED.store(set == 1, Ordering::SeqCst);
    }
    if let Some(([report, spare], answer)) = watched(own) {
        REPORT.store(report, Ordering::SeqCst);
        SPARE.store(spare, Ordering::SeqCst);
        GROUPS.store(answer == GROUPED, Ordering::SeqCst);
    }
    // SAFETY: both handlers call async-signal-safe functions. `entering` writes one atomic, and
    // `forked` reads atomics and one thread-local cell. They stay registered for the life of the
    // process.
    let registered = unsafe { libc::pthread_atfork(Some(entering), None, Some(forked)) };
    HANDLED.store(registered == 0, Ordering::SeqCst);
}

// SAFETY: the C library calls each function of `.init_array` once before `main`. `arrange`
// ignores the arguments the C library passes. Allocation in the watcher requires an idle
// allocator at fork. `arrange` assumes the process is single-threaded when it forks the watcher.
#[used]
#[unsafe(link_section = ".init_array")]
static ARRANGE: extern "C" fn() = arrange;

/// `close_range` applies the kernel's `close_range` to the descriptors `first..=last`. With
/// `flags` 0 the kernel closes them; with `CLOSE_RANGE_CLOEXEC` it marks them close-on-exec.
fn close_range(first: libc::c_uint, last: libc::c_uint, flags: libc::c_uint) -> bool {
    // SAFETY: `close_range` takes three integers by value and reads no memory of the caller. The
    // call passes six long words for musl's `syscall`; the kernel reads the first three.
    let done = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            first as Word,
            last as Word,
            flags as Word,
            ZERO,
            ZERO,
            ZERO,
        )
    };
    done == 0
}

/// `raised` returns `descriptor` when it is above 2. For a descriptor of 0, 1 or 2 it returns a
/// close-on-exec copy above 2 and closes the original. The watcher puts the null device on
/// descriptors 0 to 2, so each descriptor it keeps stands above them.
fn raised(descriptor: OwnedFd) -> io::Result<OwnedFd> {
    if descriptor.as_raw_fd() >= FLOOR {
        return Ok(descriptor);
    }
    Ok(fcntl_dupfd_cloexec(&descriptor, FLOOR)?)
}

/// `pair` makes the record socket: two connected, close-on-exec sequenced-packet sockets above
/// descriptor 2, the watcher's end first. The kernel delivers each send as one record.
fn pair() -> io::Result<[OwnedFd; 2]> {
    let mut ends = [-1; 2];
    let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
    // SAFETY: `socketpair` writes two descriptors into `ends`, which holds two.
    if unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, ends.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned two descriptors that these values alone own.
    let [reports, report] = ends.map(|end| unsafe { OwnedFd::from_raw_fd(end) });
    Ok([raised(reports)?, raised(report)?])
}

/// `watched` starts the watcher and returns two descriptors of the owner's end of the record
/// socket, for [`REPORT`] and [`SPARE`], with the watcher's answer, [`WATCHED`] or [`GROUPED`].
/// `watched` sends [`GO`] only after `own_child`
/// confirms the descriptor names a child. If `own_child` returns a descriptor and `watched`
/// receives neither [`WATCHED`] nor [`GROUPED`], `watched` attempts to send SIGKILL through the
/// descriptor. On any handshake failure, `watched` closes its socket end before reaping the
/// intermediate.
fn watched(own: libc::pid_t) -> Option<([RawFd; 2], u8)> {
    let [reports, report] = pair().ok()?;
    // SAFETY: the child allocates after `fork`; `arrange` assumes a single-threaded process at
    // the fork. The child runs `between`, which ends in `_exit`.
    match unsafe { libc::fork() } {
        -1 => None,
        0 => {
            drop(report);
            between(own, &reports)
        }
        child => {
            drop(reports);
            let held = own_child(child);
            let answer = match &held {
                Some(_) if said(&report, GO) => answered(&report, ANSWER_MS),
                _ => None,
            };
            let answer = answer.filter(|answer| [WATCHED, GROUPED].contains(answer));
            if let (None, Some(held)) = (answer, &held) {
                let _an_ended_child_takes_none = signalled(held, libc::SIGKILL, 0);
            }
            // The intermediate's process descriptor closes before the copy, so the copy can take
            // its slot in a descriptor table that has no other free slot.
            drop(held);
            let spare = fcntl_dupfd_cloexec(&report, FLOOR).ok();
            let Some((answer, spare)) = answer.zip(spare) else {
                drop(report);
                reaped(child);
                return None;
            };
            reaped(child);
            Some(([report, spare].map(OwnedFd::into_raw_fd), answer))
        }
    }
}

/// `own_child` opens a process descriptor on `id` and returns it when `waitid` on the descriptor
/// confirms an unreaped child of this process. `waitid` rejects a descriptor for a process
/// outside the caller's waitable children.
fn own_child(id: libc::pid_t) -> Option<OwnedFd> {
    let pin = pidfd(id.unsigned_abs()).ok()?;
    let named = libc::id_t::try_from(pin.as_raw_fd()).ok()?;
    let held = process::answered(libc::P_PIDFD, named, libc::WNOHANG);
    matches!(held, Ok(process::Held::Running | process::Held::Ended(_))).then_some(pin)
}

/// `between` is the intermediate child. It waits for the owner's [`GO`], opens a process
/// descriptor of the owner, forks the watcher and exits. The intermediate is the watcher's
/// immediate parent, so the test process reaps the intermediate independently of the watcher.
fn between(own: libc::pid_t, reports: &OwnedFd) -> ! {
    let released = answered(reports, ANSWER_MS) == Some(GO);
    let parent = pidfd(own.unsigned_abs()).and_then(raised);
    // SAFETY: the watcher allocates after this `fork`; `arrange` assumes a single-threaded
    // process at the first fork, and this child has one thread. Each branch ends in `_exit`.
    unsafe {
        let Ok(parent) = parent else { libc::_exit(1) };
        // If `getppid()` still equals `own` after the open, the owner held that PID throughout
        // the open and `parent` names the owner.
        if !released || libc::getppid() != own {
            libc::_exit(1);
        }
        match libc::fork() {
            0 => watcher(reports, &parent),
            -1 => libc::_exit(1),
            _ => libc::_exit(0),
        }
    }
}

fn reaped(child: libc::pid_t) {
    let mut status = 0;
    // SAFETY: `waitpid` writes the status into `status`, which outlives the call.
    while unsafe { libc::waitpid(child, &raw mut status, 0) } == -1
        && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
    {}
}

/// `said` sends `byte` as one record on `socket` and returns whether the kernel took it.
fn said(socket: &OwnedFd, byte: u8) -> bool {
    // SAFETY: `send` reads the one byte of `byte`, which outlives the call.
    unsafe {
        libc::send(
            socket.as_raw_fd(),
            (&raw const byte).cast(),
            1,
            libc::MSG_NOSIGNAL,
        ) == 1
    }
}

/// `answered` waits up to `wait` milliseconds for a one-byte record on `socket`. End-of-stream,
/// timeout, and read failure yield `None`.
/// `answered` measures every poll timeout against the same start time.
fn answered(socket: &OwnedFd, wait: libc::c_int) -> Option<u8> {
    let mut answer = [0_u8; 1];
    let mut look = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let (begun, wait) = (
        Instant::now(),
        Duration::from_millis(wait.unsigned_abs().into()),
    );
    loop {
        let left = wait
            .saturating_sub(begun.elapsed())
            .as_nanos()
            .div_ceil(1_000_000);
        let left = libc::c_int::try_from(left).unwrap_or(libc::c_int::MAX);
        // SAFETY: `poll` reads and writes the one entry `look`, and `recv` writes at most one
        // byte into `answer`, which holds one.
        let got = unsafe {
            match libc::poll(&raw mut look, 1, left) {
                1 => libc::recv(socket.as_raw_fd(), answer.as_mut_ptr().cast(), 1, 0),
                0 => return None,
                _ => -1,
            }
        };
        if got != -1 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return (got == 1).then_some(answer[0]);
        }
    }
}

extern "C" fn entering() {
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    FORKER.store(unsafe { libc::getpid() }, Ordering::SeqCst);
}

/// The least time from one claim of a trim to the next in one process, and from the call that
/// starts a process's clock to its first claim. A claim stands ahead of its call of
/// `malloc_trim`, so two calls lie closer where the first waits ahead of its call.
#[cfg(target_env = "gnu")]
const TRIM_EVERY: Duration = Duration::from_secs(2);

/// `trim_ahead_of_a_start` asks the system allocator to return free memory to the system
/// (`malloc_trim`) where [`claim_where_due`] finds a claim due. `Start::of` calls it on the
/// thread that is about to start a process, in normal context: no fork handler, `pre_exec`
/// hook or function of `.init_array` calls it, since it waits on a one-time initializer and
/// takes the allocator's locks. A trim returns the free pages inside the arenas and the free
/// top of the main arena. The free tops of the other arenas stay, and a trim can return
/// nothing.
///
/// A `fork` copies page tables for the anonymous memory the process holds resident, and the
/// forks of one process run one behind another, so a start through `fork` waits for the forks
/// ahead of it for as long as that memory makes each of them. In the library's whole test run
/// most of it is memory the cases have freed and the allocator keeps.
///
/// What a trim costs:
///
/// - A thread that touches again a page a trim returned pays its page fault.
/// - The trim runs ahead of its thread's start, so that start waits for it, and a thread that
///   needs an arena's lock waits while the trim walks that arena.
#[cfg(target_env = "gnu")]
pub(super) fn trim_ahead_of_a_start() {
    use std::sync::LazyLock;

    /// The time of the first call that reads the clock.
    static BEGAN: LazyLock<Instant> = LazyLock::new(Instant::now);
    /// The process's schedule of claims, in the milliseconds [`claim_where_due`] is given.
    static CLAIMED: AtomicU64 = AtomicU64::new(0);
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    let own = unsafe { libc::getpid() };
    let ids = [
        OWNER.load(Ordering::SeqCst),
        FORKER.load(Ordering::SeqCst),
        own,
    ];
    let now = || u64::try_from(BEGAN.elapsed().as_millis()).map_or(u64::MAX, |at| at.max(1));
    claim_where_due(HANDLED.load(Ordering::SeqCst), ids, &CLAIMED, now, || {
        // SAFETY: `malloc_trim` takes one integer and moves no block that a caller holds. It
        // takes the allocator's locks, which this thread holds none of in normal context.
        unsafe { libc::malloc_trim(0) };
    });
}

/// `claim_where_due` calls `trim` where the process may trim and a claim is due at `now()`, a
/// time in milliseconds that is 1 or more and never falls.
///
/// The process may trim where its fork handlers are registered (`handled`) and `ids`, the ids
/// of the process [`arrange`] ran in, of the process that last entered `fork` and of this
/// process, are one id: the process is the one [`arrange`] ran in and has entered `fork`
/// through the C library. A forked child that starts a process differs in the third, and a
/// process that never forked in the second. `claim_where_due` calls `now` for no other process.
///
/// `claimed` holds one schedule for the process: 0, then the time of the call that started the
/// clock, then the time of the last claim. The first call that reads the clock stores its time
/// and claims nothing. A later call claims where [`TRIM_EVERY`] has passed since the stored
/// time, and one compare-and-exchange gives each claim to one of the threads that find it due.
#[cfg(target_env = "gnu")]
fn claim_where_due(
    handled: bool,
    [owner, forker, own]: [libc::pid_t; 3],
    claimed: &AtomicU64,
    now: impl FnOnce() -> u64,
    trim: impl FnOnce(),
) {
    if !handled || own != owner || forker != owner {
        return;
    }
    let now = now();
    let last = claimed.load(Ordering::SeqCst);
    let due = last != 0 && u128::from(now.saturating_sub(last)) >= TRIM_EVERY.as_millis();
    let moved = (last == 0 || due)
        && claimed
            .compare_exchange(last, now, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
    if moved && due {
        trim();
    }
}

extern "C" fn forked() {
    let owner = OWNER.load(Ordering::SeqCst);
    // A fork-only child retains `OWNER`. Before its next fork, `entering` stores the child's PID
    // in `FORKER`, so the handler returns here in that child's children.
    if FORKER.load(Ordering::SeqCst) != owner || EXEMPT.try_with(Cell::get).unwrap_or(false) {
        return;
    }
    let (report, spare) = (REPORT.load(Ordering::SeqCst), SPARE.load(Ordering::SeqCst));
    let requested = set_parent_process_death_signal(Some(Signal::KILL)).is_ok();
    // SAFETY: the post-fork handler requires async-signal-safe implementations of `close`,
    // `getpid`, `getppid`, `sigemptyset`, `sigaddset`, `sigprocmask`, `kill`, `_exit` and every
    // call in `handed`, in `told` and in `tests::before_the_line`. `piped` is a valid signal set
    // that outlives the calls that write and read it.
    unsafe {
        if spare >= 0 {
            libc::close(spare);
        }
        // The parent check covers an owner that exited before the child's request. `_exit`
        // terminates the child before `exec` if the child survives its SIGKILL request.
        let failed = if !requested {
            Some(UNREQUESTED)
        } else if libc::getppid() != owner {
            Some(ORPHANED)
        } else if report >= 0 && !handed(report, ANSWER_MS) {
            Some(UNHANDED)
        } else {
            None
        };
        if let Some(line) = failed {
            tests::before_the_line();
            // Blocking `SIGPIPE` and `SIGXFSZ` lets the child continue to its `SIGKILL` request if
            // the line's write fails with `EPIPE` or `EFBIG`.
            let mut piped: libc::sigset_t = std::mem::zeroed();
            let blocked = libc::sigemptyset(&raw mut piped) == 0
                && libc::sigaddset(&raw mut piped, libc::SIGPIPE) == 0
                && libc::sigaddset(&raw mut piped, libc::SIGXFSZ) == 0
                && libc::sigprocmask(libc::SIG_BLOCK, &raw const piped, std::ptr::null_mut()) == 0;
            let _a_line_left_out_ends_the_child_alike = blocked && told(libc::STDERR_FILENO, line);
            libc::kill(libc::getpid(), libc::SIGKILL);
            libc::_exit(UNSIGNALLED);
        }
    }
}

/// `told` attempts at most one write of `line` to `descriptor` and returns true only for a full
/// write. For a regular file or the null device, `told` calls `write`. For a pipe, a FIFO or a
/// socket, it calls [`unwaited`]. For any other character device, terminals included, for any
/// other type, or when `fstat` fails, `told` returns false before attempting a write.
///
/// [`unwaited`] fails with `EAGAIN` or returns a short count when a pipe buffer or connected
/// Unix stream socket buffer lacks
/// room for `line`. [`unwaited`] can wait for the pipe's mutex or the socket's lock, which a
/// reader or another writer of the same stream holds. A file system freeze can block the `write`
/// to a regular file until thaw. On a network or userspace file system, `fstat` or `write` can
/// block while waiting for a server reply.
///
/// Post-fork use of `told` requires async-signal-safe implementations of `fstat`, `write` and
/// `libc::syscall`.
fn told(descriptor: RawFd, line: &[u8]) -> bool {
    // SAFETY: all-zero bytes are a valid `stat`, which `fstat` writes and which outlives the
    // call. `line` provides `line.len()` readable bytes for the duration of `write`.
    let wrote = unsafe {
        let mut found: libc::stat = std::mem::zeroed();
        if libc::fstat(descriptor, &raw mut found) != 0 {
            return false;
        }
        match found.st_mode & libc::S_IFMT {
            libc::S_IFCHR if found.st_rdev != NULL_DEVICE => return false,
            libc::S_IFREG | libc::S_IFCHR => {
                usize::try_from(libc::write(descriptor, line.as_ptr().cast(), line.len()))
            }
            libc::S_IFIFO | libc::S_IFSOCK => usize::try_from(unwaited(descriptor, line)),
            _ => return false,
        }
    };
    wrote.is_ok_and(|wrote| wrote == line.len())
}

#[cfg(all(target_arch = "x86_64", target_pointer_width = "32"))]
compile_error!("`unwaited` passes the offset of `pwritev2` as two words, which x32 takes as one");

/// `unwaited` makes one `pwritev2` call of `bytes` to `descriptor` at its current offset with
/// `RWF_NOWAIT`. When a pipe buffer or a connected Unix stream socket buffer lacks room for
/// `bytes`, the call fails with `EAGAIN`
/// or returns a short count. The call takes the pipe's mutex or the socket's lock and can wait
/// for it. On success, `unwaited` returns the byte count; on error, `libc::syscall` sets `errno`
/// and returns -1.
fn unwaited(descriptor: RawFd, bytes: &[u8]) -> Word {
    let part = libc::iovec {
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    // SAFETY: `part` and the bytes it names remain valid until `pwritev2` returns, and the call
    // only reads them. An offset of -1 in both halves selects the current offset.
    unsafe {
        libc::syscall(
            libc::SYS_pwritev2,
            Word::from(descriptor),
            (&raw const part) as Word,
            Word::from(1_u8),
            Word::from(-1_i8),
            Word::from(-1_i8),
            Word::from(libc::RWF_NOWAIT),
        )
    }
}

const SLICE_MS: libc::c_int = 20;

/// The watcher acknowledges a handoff with this signal through the child's process descriptor.
/// The child blocks the signal for the handoff and takes it with `sigtimedwait`.
const ACK: libc::c_int = libc::SIGURG;

/// `ROOM` includes the control header and alignment padding for one `SCM_RIGHTS` message.
// SAFETY: `CMSG_SPACE` computes a size from its operand and reads no memory.
const ROOM: usize = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as libc::c_uint) } as usize;

/// The control buffer of one handoff record, aligned for a `cmsghdr`.
#[repr(C)]
union Control {
    header: libc::cmsghdr,
    room: [u8; ROOM],
}

/// `handed` registers the calling process with the watcher behind `report`. It blocks [`ACK`],
/// sends one record that carries a process descriptor of the caller, waits for [`ACK`] and
/// returns true only after restoring the caller's signal mask. If `handed` blocks `ACK` and
/// `acknowledged` never reaches `Some(true)`, `ACK` stays blocked and a late acknowledgment
/// stays pending. The send retries and the acknowledgment wait share a budget of
/// `wait / SLICE_MS` tries. `handed` allocates nothing and calls async-signal-safe functions,
/// so a fork handler may call it.
fn handed(report: RawFd, wait: libc::c_int) -> bool {
    let mut left = wait / SLICE_MS;
    // SAFETY: all-zero bytes are a valid `sigset_t`, and each signal-set call reads or writes a
    // local set. The musl `syscall` wrapper takes six argument words; for `pidfd_open`, the
    // kernel reads the first two. `close` takes the descriptor that `pidfd_open` returned.
    unsafe {
        let mut wake: libc::sigset_t = std::mem::zeroed();
        let mut found: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut wake);
        libc::sigaddset(&raw mut wake, ACK);
        if libc::sigprocmask(libc::SIG_BLOCK, &raw const wake, &raw mut found) != 0 {
            return false;
        }
        let own = libc::getpid();
        let own = libc::syscall(
            libc::SYS_pidfd_open,
            Word::from(own),
            ZERO,
            ZERO,
            ZERO,
            ZERO,
            ZERO,
        );
        let own = RawFd::try_from(own).unwrap_or(-1);
        let mut acknowledged = None;
        // The kernel keeps one pending instance of a standard signal, so an `ACK` from another
        // sender can occupy the pending slot when the watcher sends `ACK`. The child resends its
        // record after consuming an `ACK` that fails the `SI_QUEUE` or `HANDED` check.
        if own >= 0 {
            loop {
                acknowledged = match sent(report, &[HANDED], own, &mut left) {
                    true => self::acknowledged(&wake, &mut left),
                    false => None,
                };
                if acknowledged != Some(false) {
                    break;
                }
            }
            libc::close(own);
        }
        acknowledged == Some(true)
            && libc::sigprocmask(libc::SIG_SETMASK, &raw const found, std::ptr::null_mut()) == 0
    }
}

fn again() -> bool {
    let kind = io::Error::last_os_error().kind();
    kind == io::ErrorKind::WouldBlock || kind == io::ErrorKind::Interrupted
}

/// `sent` retries after `EAGAIN`, `EINTR` and `ETOOMANYREFS`, one try of `left` each. For a
/// sender without `CAP_SYS_RESOURCE`, Linux returns `ETOOMANYREFS` when the user's in-flight
/// descriptor count exceeds the sender's `RLIMIT_NOFILE`.
fn sent(report: RawFd, text: &[u8], descriptor: RawFd, left: &mut libc::c_int) -> bool {
    let mut text = libc::iovec {
        iov_base: text.as_ptr().cast_mut().cast(),
        iov_len: text.len(),
    };
    let mut control = Control { room: [0; ROOM] };
    // SAFETY: all-zero bytes are a valid `msghdr`. `message` points at `text` and `control`,
    // which outlive the calls. `control` holds `ROOM` bytes, the space of one header with one
    // descriptor, so `header` and its data lie inside it. `poll` with a count of 0 reads no
    // entry.
    unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut text;
        message.msg_iovlen = 1;
        message.msg_control = (&raw mut control).cast();
        message.msg_controllen = ROOM as _;
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as libc::c_uint) as _;
        libc::CMSG_DATA(header)
            .cast::<RawFd>()
            .write_unaligned(descriptor);
        let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
        let whole = text.iov_len as isize;
        loop {
            if libc::sendmsg(report, &raw const message, flags) == whole {
                return true;
            }
            let crowded = io::Error::last_os_error().raw_os_error() == Some(libc::ETOOMANYREFS);
            if !(crowded || again()) || *left <= 0 {
                return false;
            }
            *left -= 1;
            libc::poll(std::ptr::null_mut(), 0, SLICE_MS);
        }
    }
}

/// The caller must block [`ACK`] in the waiting thread and include it in `wake`. Each wait
/// attempt consumes one unit of `left`.
fn acknowledged(wake: &libc::sigset_t, left: &mut libc::c_int) -> Option<bool> {
    loop {
        if *left <= 0 {
            return None;
        }
        *left -= 1;
        // SAFETY: all-zero bytes are a valid `timespec` and a valid `siginfo_t`. `sigtimedwait`
        // reads `wake` and `pause` and writes the signal's record into `info`, and all three
        // outlive the call.
        let mut info = Info {
            whole: unsafe { std::mem::zeroed() },
        };
        let taken = unsafe {
            let mut pause: libc::timespec = std::mem::zeroed();
            pause.tv_nsec = (SLICE_MS * 1_000_000).into();
            libc::sigtimedwait(wake, &raw mut info.whole, &raw const pause)
        };
        if taken == ACK {
            // SAFETY: the kernel filled `info`, and every bit pattern is valid for the integer
            // and pointer fields of `Queued`.
            let (code, sender) = unsafe { (info.whole.si_code, info.queued.sender) };
            let queued = sender.value.sival_ptr.addr() == usize::from(HANDED);
            let stripped = code == libc::SI_USER && sender.process == 0 && sender.user == 0;
            return Some((code == libc::SI_QUEUE && queued) || stripped);
        }
        if !again() {
            return None;
        }
    }
}

/// The fields of a `siginfo_t` for a signal queued with a value, in the kernel's layout.
#[repr(C)]
#[derive(Clone, Copy)]
struct Queued {
    signal: libc::c_int,
    error: libc::c_int,
    code: libc::c_int,
    sender: Sender,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Sender {
    process: libc::pid_t,
    user: libc::uid_t,
    value: libc::sigval,
}

/// The `whole` member gives `Info` storage large enough and aligned for a `siginfo_t`.
#[repr(C)]
union Info {
    queued: Queued,
    whole: libc::siginfo_t,
}

/// `acknowledge` queues [`ACK`] with the value [`HANDED`] to the process that `pin` names. The
/// kernel permits `SI_QUEUE` for a caller-built record sent to another process.
fn acknowledge(pin: &OwnedFd) -> io::Result<()> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`.
    let mut info = Info {
        whole: unsafe { std::mem::zeroed() },
    };
    info.queued = Queued {
        signal: ACK,
        error: 0,
        code: libc::SI_QUEUE,
        sender: Sender {
            process: 0,
            user: 0,
            value: libc::sigval {
                sival_ptr: std::ptr::without_provenance_mut(usize::from(HANDED)),
            },
        },
    };
    info.whole.si_signo = ACK;
    info.whole.si_errno = 0;
    info.whole.si_code = libc::SI_QUEUE;
    queued(pin, ACK, &raw const info, 0)
}

/// `pin` is the process descriptor the child sent. `ended` marks an exited child the watcher
/// retains while its process group has a member.
struct Held {
    pin: OwnedFd,
    ended: bool,
}

/// `answer` maps the watcher's two probes of its own process descriptor to its startup answer.
/// A failed direct probe gives `None`: the watcher then exits unanswered. After the direct probe
/// succeeds, `answer` returns [`GROUPED`] if the group probe succeeds and [`WATCHED`] if it
/// fails.
fn answer(direct: &io::Result<()>, group: &io::Result<()>) -> Option<u8> {
    match (direct, group) {
        (Err(_), _) => None,
        (Ok(()), Ok(())) => Some(GROUPED),
        (Ok(()), Err(_)) => Some(WATCHED),
    }
}

fn watcher(reports: &OwnedFd, parent: &OwnedFd) -> ! {
    let alone = secluded([reports.as_raw_fd(), parent.as_raw_fd()]);
    // After `setsid`, the watcher leads its own process group, so the group probe has a member
    // to reach.
    let probed = pidfd(std::process::id()).ok().and_then(|own| {
        let group = signalled(&own, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP);
        answer(&signalled(&own, 0, 0), &group)
    });
    // SAFETY: the watcher allocates in `followed`; `arrange` assumes a single-threaded process
    // at the first fork, and the watcher has one thread. Each path ends in `_exit`.
    unsafe {
        let Some(answer) = probed.filter(|_| alone) else {
            libc::_exit(1)
        };
        if !said(reports, answer) {
            libc::_exit(1);
        }
        if let Some(left) = followed(reports, parent, answer == GROUPED) {
            end(&left);
        }
        libc::_exit(0)
    }
}

/// `secluded` detaches the watcher from the test run. It returns true once `setsid` has
/// succeeded and every descriptor numbered 3 or higher outside `kept` is closed.
///
/// - `setsid` moves the watcher into a session and group of its own, so a signal to the test
///   process's group leaves the watcher running.
/// - `secluded` continues after `chdir` or `setrlimit` fails. If `open` or `dup2` fails for a
///   standard stream, `secluded` closes that stream.
/// - The closes release the watcher's copies of the test run's locks and pipes. They run ahead of
///   the `open`, so a full descriptor table leaves the null device a slot.
fn secluded(kept: [RawFd; 2]) -> bool {
    // SAFETY: `setsid` takes no argument.
    if unsafe { libc::setsid() } == -1 {
        return false;
    }
    let [Ok(low), Ok(high)] = kept.map(libc::c_uint::try_from) else {
        return false;
    };
    let (low, high) = (low.min(high), low.max(high));
    // Both values come from non-negative `c_int`s, so each `+ 1` stays in range.
    let closed = [
        (3, low.saturating_sub(1)),
        (low + 1, high.saturating_sub(1)),
        (high + 1, libc::c_uint::MAX),
    ]
    .into_iter()
    .all(|(first, last)| first > last || close_range(first, last, 0));
    // SAFETY: `chdir` and `open` read a C string literal. All-zero bytes are a valid `rlimit`;
    // `getrlimit` writes into `limit` and `setrlimit` reads it.
    unsafe {
        libc::chdir(c"/".as_ptr());
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        for stream in 0..3 {
            if null < 0 || libc::dup2(null, stream) < 0 {
                libc::close(stream);
            }
        }
        if null > 2 {
            libc::close(null);
        }
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) == 0 {
            limit.rlim_cur = limit.rlim_max;
            libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit);
        }
    }
    closed
}

fn look(descriptor: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd: descriptor,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// `followed` tracks children reported through `reports` and returns those still held when the
/// test process ends. `None` means the end of the test process is unknown, and the watcher then
/// signals nothing.
fn followed(reports: &OwnedFd, parent: &OwnedFd, grouped: bool) -> Option<Vec<Held>> {
    let (mut held, mut open) = (Vec::<Held>::new(), true);
    loop {
        let socket = if open { reports.as_raw_fd() } else { -1 };
        let mut looks = vec![look(parent.as_raw_fd()), look(socket)];
        let living = |child: &Held| {
            look(if child.ended {
                -1
            } else {
                child.pin.as_raw_fd()
            })
        };
        looks.extend(held.iter().map(living));
        // The leader's descriptor reports leader exit. While the watcher holds an ended leader,
        // it checks group membership every `LOOK_MS` to detect group exit.
        let ended = held.iter().any(|child| child.ended);
        if polled(&mut looks, if ended { LOOK_MS } else { -1 }).is_err() {
            // A failed poll of the whole set leaves every entry unread. Separate polls isolate
            // a child's poll failure from the other children, and a child whose own poll fails
            // reads as running.
            let (fixed, children) = looks.split_at_mut(2);
            polled(fixed, LOOK_MS).ok()?;
            for child in children {
                child.revents = 0;
                let _a_failed_poll_reads_as_running = polled(std::slice::from_mut(child), 0);
            }
        }
        let over = looks[0].revents & libc::POLLIN != 0;
        // If `reports` remains open when the test process ends, the watcher calls `received` to
        // collect queued child reports.
        let drain = open && (over || looks[1].revents != 0);
        open = turned(reports, &mut held, &looks[2..], drain, grouped) && open;
        if over {
            return Some(held);
        }
    }
}

/// `turned` applies one poll's results to `held` and returns whether the record socket stays
/// open. `seen` holds the poll entry of each child of `held`, in order.
///
/// - `POLLIN` on a child's descriptor means the child has ended.
/// - The group signal goes through the leader's descriptor, so an ended leader stays held
///   while its group has a member.
/// - With `drain`, `turned` calls `received` after it has closed the descriptors of the
///   children it dropped, so `recvmsg` can install a handoff's descriptor in a slot that those
///   closes freed.
fn turned(
    reports: &OwnedFd,
    held: &mut Vec<Held>,
    seen: &[libc::pollfd],
    drain: bool,
    grouped: bool,
) -> bool {
    for (child, seen) in held.iter_mut().zip(seen) {
        child.ended |= seen.revents & libc::POLLIN != 0;
    }
    held.retain(|child| !child.ended || (grouped && group_stands(&child.pin)));
    !drain || received(reports, held)
}

fn polled(looks: &mut [libc::pollfd], pause: libc::c_int) -> io::Result<()> {
    loop {
        let count = looks.len() as libc::nfds_t;
        // SAFETY: `poll` reads and writes the `count` entries of `looks`.
        if unsafe { libc::poll(looks.as_mut_ptr(), count, pause) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// What one read of the record socket gave. `Handed` carries the process descriptor of a child.
/// `record` returns `Handed` for an untruncated message containing exactly one [`HANDED`] byte
/// and one descriptor for which [`names_a_process`] returns true. On a format mismatch,
/// `record` closes the descriptors it receives and returns `Refused`. `Empty` is a socket with
/// nothing queued, and `Closed` is the end of the socket or a failed read.
///
/// A zero-byte read can be an empty record, which may carry descriptors, or the end of the
/// socket.
enum Record {
    Handed(OwnedFd),
    Refused,
    Empty,
    Closed,
}

/// `received` returns whether the socket stays open. Only `Handed` qualifies for [`ACK`].
fn received(reports: &OwnedFd, held: &mut Vec<Held>) -> bool {
    loop {
        match record(reports) {
            Record::Handed(pin) => {
                let _an_ended_child_takes_none = acknowledge(&pin);
                held.push(Held { pin, ended: false });
            }
            Record::Refused => {}
            Record::Empty => return true,
            Record::Closed => return false,
        }
    }
}

fn record(reports: &OwnedFd) -> Record {
    let mut bytes = [0_u8; 2];
    let mut text = libc::iovec {
        iov_base: bytes.as_mut_ptr().cast(),
        iov_len: bytes.len(),
    };
    let mut control = Control { room: [0; ROOM] };
    let mut carried = Vec::new();
    // SAFETY: all-zero bytes are a valid `msghdr`. `message` points at `text` and `control`,
    // which outlive the call. The kernel writes each control header and its data inside the
    // `ROOM` bytes of `control`, and each descriptor it writes there is new and owned by the
    // value that takes it.
    let (got, flags) = unsafe {
        let mut message: libc::msghdr = std::mem::zeroed();
        message.msg_iov = &raw mut text;
        message.msg_iovlen = 1;
        message.msg_control = (&raw mut control).cast();
        message.msg_controllen = ROOM as _;
        let taken = libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC;
        let got = loop {
            let got = libc::recvmsg(reports.as_raw_fd(), &raw mut message, taken);
            if got != -1 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break got;
            }
        };
        if got < 0 {
            let empty = io::Error::last_os_error().kind() == io::ErrorKind::WouldBlock;
            return if empty { Record::Empty } else { Record::Closed };
        }
        let mut header = libc::CMSG_FIRSTHDR(&raw const message);
        while !header.is_null() {
            if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
                let room = ((*header).cmsg_len as u64).saturating_sub(libc::CMSG_LEN(0).into());
                let data = libc::CMSG_DATA(header).cast::<RawFd>();
                for index in 0..usize::try_from(room).unwrap_or(0) / size_of::<RawFd>() {
                    carried.push(OwnedFd::from_raw_fd(data.add(index).read_unaligned()));
                }
            }
            header = libc::CMSG_NXTHDR(&raw const message, header);
        }
        (got, message.msg_flags)
    };
    let cut = flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0;
    if got == 0 && carried.is_empty() && !cut && hung_up(reports) {
        return Record::Closed;
    }
    let whole = got == 1 && bytes[0] == HANDED && !cut;
    match <[OwnedFd; 1]>::try_from(carried) {
        Ok([pin]) if whole && names_a_process(&pin) => Record::Handed(pin),
        _ => Record::Refused,
    }
}

/// The kernel answers a signal-0 probe through a descriptor of another kind with `EBADF`. A
/// process descriptor still identifies a process after reaping: the probe returns `ESRCH`.
fn names_a_process(pin: &OwnedFd) -> bool {
    !matches!(signalled(pin, 0, 0), Err(error) if error.raw_os_error() == Some(libc::EBADF))
}

/// The kernel reports `POLLHUP` or `POLLRDHUP` when the peer of `socket` is closed or has shut
/// down its sending side.
fn hung_up(socket: &OwnedFd) -> bool {
    let mut look = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    };
    let ended = libc::POLLHUP | libc::POLLRDHUP;
    // SAFETY: `poll` reads and writes the one entry `look`.
    unsafe { libc::poll(&raw mut look, 1, 0) == 1 && look.revents & ended != 0 }
}

/// `signalled` sends `signal` through the process descriptor `pin`. With `flags` 0 the signal
/// goes to the process; with `PIDFD_SIGNAL_PROCESS_GROUP` it goes to the process group that the
/// process leads, which the kernel resolves through `pin`.
fn signalled(pin: &impl AsFd, signal: libc::c_int, flags: libc::c_uint) -> io::Result<()> {
    queued(pin, signal, std::ptr::null(), flags)
}

/// A non-null `info` points at the record that the kernel delivers with the signal.
fn queued(
    pin: &impl AsFd,
    signal: libc::c_int,
    info: *const Info,
    flags: libc::c_uint,
) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes its operands by value and reads the record behind
    // `info`, which is null or outlives the call. The call passes six long words for musl's
    // `syscall`; the kernel reads the first four.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            Word::from(pin.as_fd().as_raw_fd()),
            Word::from(signal),
            info as Word,
            flags as Word,
            ZERO,
            ZERO,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// For a signal-0 process-group probe, `ESRCH` means the group has no member. Success and
/// `EPERM` mean it has one. A probe that a security module denies with `EACCES` leaves the
/// group's state unknown, so `stands` conservatively returns `true`.
fn stands(probe: &io::Result<()>) -> bool {
    !matches!(probe, Err(error) if error.raw_os_error() == Some(libc::ESRCH))
}

fn group_stands(pin: &OwnedFd) -> bool {
    stands(&signalled(pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP))
}

fn end(left: &[Held]) {
    for child in left {
        let _an_ended_child_takes_none = signalled(&child.pin, libc::SIGKILL, 0);
        let _a_child_may_lead_no_group =
            signalled(&child.pin, libc::SIGKILL, libc::PIDFD_SIGNAL_PROCESS_GROUP);
    }
}

#[cfg(test)]
#[path = "watcher_tests.rs"]
mod tests;
