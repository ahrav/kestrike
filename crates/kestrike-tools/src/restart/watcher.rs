//! Each process of the library's test executable marks the descriptors above 2 that it was
//! started with close-on-exec. After the test process exits, a watcher process sends SIGKILL to
//! each registered child and, on kernels that support group signaling, to the process group that
//! child leads. The watcher, its record socket and its start stand in `watched.rs` beside this file,
//! which the test executable `tools` includes too.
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
//! reaches the descendants of a stand-in shell that stay in the shell's group. A forked child
//! opened the descriptor on itself, and the descriptor binds the signal target to the original
//! group across numeric ID reuse. On a kernel that refuses the group signal, the watcher signals
//! each child alone. The kernel permits the watcher's SIGKILL if the watcher's real or effective
//! user ID matches the child's real or saved set-user-ID, or if the watcher holds `CAP_KILL` in
//! the child's user namespace.
//!
//! The fork handlers cover direct children that this process creates through the C library's
//! `fork` on threads outside [`exempt`]. A child that `bounded` starts goes through no fork
//! handler where the standard library starts it through `posix_spawn`, and `bounded` hands the
//! watcher that child's descriptor itself (`passed`). Group signaling covers descendants that remain
//! in a registered child's group.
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
use std::os::fd::RawFd;
#[cfg(target_env = "gnu")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
#[cfg(target_env = "gnu")]
use std::time::{Duration, Instant};

use rustix::process::{Signal, parent_process_death_signal, set_parent_process_death_signal};

use super::watched::{
    ACK, ANSWER_MS, FLOOR, GO, GROUPED, HANDED, Held, Info, PASSED, Queued, REPORT, Record,
    SLICE_MS, Sender, TAKEN, WATCHED, Word, ZERO, acknowledge, again, answer, answered,
    close_range, followed, hung_up, look, named_by, own_child, pair, polled, queued, received,
    record, said, sent, signalled, stands, turned, watched,
};

/// The id of the process `arrange` ran in.
static OWNER: AtomicI32 = AtomicI32::new(0);
/// The id of the process that last entered `fork`: in a child, its parent at the fork.
static FORKER: AtomicI32 = AtomicI32::new(0);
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

/// The forked child exits with this status if it survives its SIGKILL request.
const UNSIGNALLED: libc::c_int = 127;
const NULL_DEVICE: libc::dev_t = libc::makedev(1, 3);

const UNREQUESTED: &[u8] = b"kestrike-tools: a forked child of the test process ends before its \
    program: the kernel refused its request for SIGKILL at the exit of the forking thread\n";
const ORPHANED: &[u8] = b"kestrike-tools: a forked child of the test process ends before its \
    program: the test process ended first\n";
const UNHANDED: &[u8] = b"kestrike-tools: a forked child of the test process ends before its \
    program: the watcher did not acknowledge its process descriptor\n";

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
                acknowledged = match sent(report, &[HANDED], [own], &mut left) {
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

#[cfg(test)]
#[path = "watcher_tests.rs"]
mod tests;
