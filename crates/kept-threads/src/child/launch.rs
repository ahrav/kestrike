//! Starts a program in a child process that the caller creates itself with
//! `clone3`, and holds the child through the process descriptor that call
//! writes. [`Launch`] gathers the program's command, [`Launch::spawn`]
//! creates and executes the child, and [`Launched`] waits for and signals
//! it through its descriptor alone.
//!
//! A process ID can name another process once the kernel has released its
//! first holder, and a seccomp filter can return a value of its choosing
//! in place of executing a call that opens a descriptor. A filter can
//! also return 0 from `pipe2` or `clone3` while leaving the call's output
//! words untouched. [`pipe`] initializes both of its words to
//! [`UNWRITTEN`] to detect an unwritten descriptor word.
//!
//! The checks detect simulated success when only the syscall return value
//! changes. A tracer or a signal handler of the process can also write the
//! caller's output words. The launch requires a thread ID equal to the
//! `clone3` result from its report pipe before it claims the descriptor,
//! both to confirm the child of a launch that succeeds and to clean up
//! the child of a launch that fails. [`confirmed`] claims the descriptor
//! to kill the child when [`filled`] returns [`Filled::Late`] or
//! [`Filled::Untimed`]
//! with a whole thread ID equal to the `clone3` result, and when
//! [`filled`] returns an error, or [`Filled::Untimed`] without that
//! thread ID, and [`retold`] then returns that thread
//! ID. The module's list retains the child if the kernel refuses
//! `SIGKILL` with an error other than `ESRCH`, or if `reaped_by` or
//! `released` returns `false`.
//! When [`filled`] returns an error, or [`Filled::Untimed`] without that
//! thread ID, and [`retold`] returns no thread ID or a thread ID that
//! differs from the `clone3` result, the launch leaves descriptor
//! ownership unchanged. The launch
//! also leaves it unchanged when [`named`] returns an error, or a
//! process ID or thread-group ID that differs from the `clone3` result.
//! The launch preserves descriptor ownership if the second [`waits`]
//! call fails.
//! The
//! report check accepts any writer's thread ID if it matches the
//! `clone3` result.
//!
//! The module builds for x86-64 and for AArch64 with
//! 64-bit pointers alone. [`Signals`] and [`Action`] encode the kernel's
//! data layouts on those targets, and [`acted`] uses their `rt_sigaction`
//! argument order.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::ptr;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use crate::descriptor::{UNDECODED, decoded};

// `raw` requires a 64-bit `c_long` because it passes `c_long` words to
// the variadic `syscall`; on x32 `c_long` holds 32 bits.
#[cfg(not(all(
    any(target_arch = "x86_64", target_arch = "aarch64"),
    target_pointer_width = "64"
)))]
compile_error!(
    "the launch states the kernel's signal set, `sigaction` record and `rt_sigaction` words for \
     x86-64 and AArch64 with 64-bit pointers alone, and passes 64-bit words to `syscall`"
);

/// Bounds the wait of [`Launch::spawn`] for its child to execute the
/// program or report its setup's error.
/// The bound runs from the launch's entry and also bounds its wait for
/// [`CREATING`].
const SETUP: Duration = Duration::from_secs(60);

/// [`Launched::ended_by`] caps its sleep between two waits at `PACE`
/// once a poll has reported the child's descriptor.
/// [`creating`] and [`Launched::reaped_by`] sleep at most `PACE` between
/// two tries.
/// [`retold`] requests a sleep of at most `PACE` between read attempts.
const PACE: Duration = Duration::from_millis(10);

/// Across failed clock reads, [`retold`] requests at most `UNCLOCKED`
/// sleeps of `PACE` each.
const UNCLOCKED: u128 = super::GRACE.as_millis() / PACE.as_millis();

/// The directories a search for a slashless program name tries when the
/// child's environment holds no `PATH`, as glibc's `execvp` does.
const DEFAULT_PATH: &str = "/bin:/usr/bin";

/// The exit status of a child whose setup failed before its program ran,
/// the shell's status for a command that could not run.
const UNEXECUTED: libc::c_int = 127;

/// The longest path, its NUL included, that the kernel takes.
const PATH_MAX: usize = 4096;

/// Each launch holds `CREATING` from its first pipe until it has closed
/// its child's ends, so a child of another launch in this process inherits
/// none of them. A process that other code of the program forks in that
/// window inherits them and holds them until its own `execve` or exit,
/// which delays the launch's return by that long; a crate that forks
/// elsewhere serializes those forks with its starts through its `Start`.
/// A launch that finds `CREATING` held at its deadline fails before its
/// first pipe.
pub(super) static CREATING: Mutex<()> = Mutex::new(());

thread_local! {
    /// The `SIGKILL` sends that [`send`] attempted on this thread.
    static SIGNALS: Cell<u64> = const { Cell::new(0) };
}

/// The count of `SIGKILL` sends that this thread attempted through a
/// child's process descriptor, failed sends included: a supervisor's kill
/// and cleanup, and a launch's kill of a child that executed nothing
/// inside its bound.
pub fn signals_sent() -> u64 {
    SIGNALS.with(Cell::get)
}

pub(super) const UNWRITTEN: libc::c_int = -1;

/// # Errors
///
/// `pipe` propagates `pipe2` errors and returns `InvalidData` when `pipe2`
/// returns 0 with either descriptor word below 0 or with both words equal.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut ends = [UNWRITTEN; 2];
    // SAFETY: `ends` provides writable storage for two descriptor numbers
    // throughout the `pipe2` call.
    let made = unsafe {
        called(
            libc::SYS_pipe2,
            [
                ends.as_mut_ptr() as usize as Word,
                Word::from(libc::O_CLOEXEC),
                0,
                0,
                0,
                0,
            ],
        )
    };
    zero("pipe2", made)?;
    let [read, write] = ends;
    if read < 0 || write < 0 || read == write {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`pipe2` returned 0 and left its descriptor words at {read} and {write}"),
        ));
    }
    // SAFETY: on success the kernel writes the two new descriptor numbers
    // into `ends`, and both words now hold two distinct nonnegative
    // numbers. A responder can also satisfy the check by returning 0 and
    // writing two such numbers. Constructing the pair requires `pipe2` to
    // have transferred both descriptors to the caller. Each `OwnedFd`
    // takes sole ownership of one.
    Ok(unsafe { (OwnedFd::from_raw_fd(read), OwnedFd::from_raw_fd(write)) })
}

struct Stage<'i> {
    image: &'i Image,
    argv: &'i [*const libc::c_char],
    envp: &'i [*const libc::c_char],
    input: RawFd,
    output: RawFd,
    error: RawFd,
    reports: RawFd,
    /// Whether the child shares the caller's memory, as [`Launch::sharing`] asks.
    #[cfg(target_arch = "aarch64")]
    shared: bool,
}

/// The first layout of the kernel's `clone_args`, 64 bytes, whose size
/// `clone3` takes to select the fields it reads. `clone3` needs Linux 5.3.
#[repr(C)]
struct Creation {
    flags: u64,
    pidfd: u64,
    child_tid: u64,
    parent_tid: u64,
    exit_signal: u64,
    stack: u64,
    stack_size: u64,
    tls: u64,
}

/// The flags of each creation. With these alone the child returns on a copy of the calling thread's
/// stack, in a copy of the caller's memory.
const CREATION: libc::c_int =
    libc::CLONE_PIDFD | libc::CLONE_PARENT_SETTID | libc::CLONE_CHILD_SETTID;

/// The flags a sharing creation adds: the child runs in the caller's memory (`CLONE_VM`), and the kernel
/// keeps the calling thread suspended until the child executes its program or exits (`CLONE_VFORK`). The
/// kernel copies no page table of the parent and write-protects none of its pages, so the creation costs
/// the same in a parent that holds gigabytes resident under a hundred running threads as in a small one,
/// and the parent's other threads take no page fault for it. The child keeps a descriptor table and
/// signal actions of its own.
#[cfg(target_arch = "aarch64")]
const SHARING: libc::c_int = libc::CLONE_VM | libc::CLONE_VFORK;

/// `create` creates the child with `clone3` and reports the creation
/// separately from the restore of the caller's signal mask.
///
/// The kernel writes three words for a creation: the descriptor and the
/// child's thread ID in the parent, and the child's thread ID in the child.
/// `create` initializes each word to a sentinel outside the kernel's
/// output range. `create` accepts a zero `clone3` result as the child's
/// return only when the child's thread ID word is nonzero, and
/// [`written`] checks the parent's words.
///
/// `create` blocks all blockable signals across `clone3`, and the child
/// inherits that mask. The caller then attempts to restore its saved
/// mask. A failed restore leaves the caller with all blockable signals
/// blocked. On restore failure, the second result holds `Err(errno)`.
///
/// # Errors
///
/// The first result reports errors from size conversion, signal
/// blocking, `clone3`, or [`written`]. A failed block creates no child
/// and leaves the mask unchanged.
///
/// The first result also reports the error of [`Moment::left`] from
/// either deadline check, and `create` then returns before `clone3`.
fn create(
    stage: &Stage<'_>,
    until: Moment,
    bound: Duration,
) -> (io::Result<(u32, RawFd)>, Result<(), libc::c_int>) {
    let mut descriptor: RawFd = UNWRITTEN;
    let (mut in_parent, mut in_child): (libc::pid_t, libc::pid_t) = (0, 0);
    #[cfg(target_arch = "aarch64")]
    let flags = if stage.shared {
        CREATION | SHARING
    } else {
        CREATION
    };
    #[cfg(not(target_arch = "aarch64"))]
    let flags = CREATION;
    let creation = Creation {
        flags: u64::from(flags.cast_unsigned()),
        pidfd: (&raw mut descriptor) as usize as u64,
        child_tid: (&raw mut in_child) as usize as u64,
        parent_tid: (&raw mut in_parent) as usize as u64,
        exit_signal: u64::from(libc::SIGCHLD.cast_unsigned()),
        stack: 0,
        stack_size: 0,
        tls: 0,
    };
    let size = match Word::try_from(size_of::<Creation>()) {
        Ok(size) => size,
        Err(error) => return (Err(io::Error::other(error)), Ok(())),
    };
    let early = || -> io::Result<()> {
        if until.left()?.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the deadline passed ahead of the creation, and the launch created no child \
                     inside {bound:?}"
                ),
            ));
        }
        Ok(())
    };
    if let Err(error) = early() {
        return (Err(error), Ok(()));
    }
    let saved = match masked(Signals::MAX) {
        Ok(saved) => saved,
        Err(errno) => return (Err(call_error(errno)), Ok(())),
    };
    if let Err(error) = early() {
        return (Err(error), masked(saved).map(drop));
    }
    // SAFETY: `clone3` reads `creation`, whose size the second word gives,
    // and writes the three words it names, each storage for one `c_int`.
    // All four live through the call. With a null stack the child runs on
    // a copy of this stack, in a copy of the caller's memory. The call meets
    // the four rules of `called` for a `clone3` that creates a process:
    // `CREATION` keeps `CLONE_VM` and `CLONE_SETTLS` clear and
    // `creation.stack` is 0; `masked` blocked every blockable signal across
    // the call, and before the child restores the mask `executes` replaces
    // each handler of the parent: `defaults` gives each signal in
    // `RESERVED` the action `SIG_IGN` and each other handled signal its
    // default action; the child's path through
    // `executes` makes async-signal-safe calls alone and ends in `execve` or
    // `_exit`; and among what the two processes share, the child writes the
    // report pipe alone.
    #[cfg(not(target_arch = "aarch64"))]
    let created = unsafe {
        called(
            libc::SYS_clone3,
            [(&raw const creation) as usize as Word, size, 0, 0, 0, 0],
        )
    };
    // SAFETY: `clone3` reads `creation`, whose size the second word gives,
    // and writes the three words it names, each storage for one `c_int`.
    // All four live through the call, and `creation.stack` is 0. The call
    // stands in this frame with no frame of this crate between it and the C
    // library's `syscall`, which on AArch64 holds no frame of its own and
    // returns through the link register. `masked` blocked every blockable
    // signal across the call, and before the child restores the mask
    // `executes` replaces each handler of the parent in the child's own
    // signal actions: `defaults` gives each signal in `RESERVED` the action
    // `SIG_IGN` and each other handled signal its default action. The
    // child's path through `executes` allocates nothing, takes no lock,
    // makes async-signal-safe calls alone, changes its own descriptor
    // table and ends in `execve` or `_exit`.
    // A creation of `CREATION` alone gives the child a copy of this stack
    // in a copy of the caller's memory, where the child writes of what the
    // two processes share the report pipe alone. A sharing creation runs
    // the child in the caller's memory on this stack while the kernel
    // keeps this thread suspended, until the child's `execve` or `_exit`:
    // the child returns into this frame, calls `executes` below it and
    // never returns from it, so what the child writes above its stack
    // pointer is what this thread writes again at the same instructions
    // once it runs on; of what the two share, the child writes the report
    // pipe, the word `in_child`, the stack below this frame and this
    // thread's `errno`, which this thread reads for no result at or
    // above 0.
    #[cfg(target_arch = "aarch64")]
    let created = decoded(unsafe {
        libc::syscall(
            libc::SYS_clone3,
            (&raw const creation) as usize as Word,
            size,
            0 as Word,
            0 as Word,
            0 as Word,
            0 as Word,
        )
    });
    // SAFETY: `in_child` is a live, initialized `c_int` of this frame. The
    // volatile read checks for a kernel write through the address that
    // `creation.child_tid` held as an integer.
    let in_child = unsafe { ptr::read_volatile(&raw const in_child) };
    if created == Ok(0) && in_child != 0 {
        // SAFETY: for a `clone3` the kernel executed, a zero result and a
        // nonzero `in_child` identify the created child, whose one thread
        // runs `executes`; the kernel writes `in_child` in that child
        // alone. A responder that returns zero and writes a nonzero value
        // to `in_child` also satisfies the check.
        unsafe { executes(stage, in_child, saved) }
    }
    let restored = masked(saved).map(drop);
    // SAFETY: `descriptor` is a live, initialized `c_int`. The volatile
    // read checks for a kernel write through `creation.pidfd`.
    let descriptor = unsafe { ptr::read_volatile(&raw const descriptor) };
    // SAFETY: `in_parent` is a live, initialized `c_int`. The volatile
    // read checks for a kernel write through `creation.parent_tid`.
    let in_parent = unsafe { ptr::read_volatile(&raw const in_parent) };
    let words = (descriptor, in_parent, in_child);
    let written = match created {
        Ok(created) => written(created, words),
        Err(errno) => Err(call_error(errno)),
    };
    (written, restored)
}

fn written(
    created: libc::c_long,
    (descriptor, in_parent, in_child): (RawFd, libc::pid_t, libc::pid_t),
) -> io::Result<(u32, RawFd)> {
    let written = created > 0 && created == libc::c_long::from(in_parent) && descriptor >= 0;
    let Some(pid) = u32::try_from(in_parent).ok().filter(|_| written) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "`clone3` returned {created} and left the descriptor word at {descriptor} and \
                 the thread ID words at {in_parent} and {in_child}"
            ),
        ));
    };
    waits(descriptor).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "the creation of child {pid} wrote the descriptor {descriptor}, through which \
                 no wait finds the child: {error}"
            ),
        )
    })?;
    Ok((pid, descriptor))
}

/// The kernel's signal set on x86-64 and AArch64: one bit for each of 64
/// signals, signal 1 lowest.
type Signals = u64;

/// The size of [`Signals`], which the kernel's signal calls take.
const SIGNALS_SIZE: Word = size_of::<Signals>() as Word;

/// The highest signal number of the kernel on x86-64 and AArch64.
const SIGNALS_COUNT: libc::c_int = 64;

/// The C library reserves these signals for internal use.
const RESERVED: std::ops::RangeInclusive<libc::c_int> = if cfg!(target_env = "musl") {
    32..=34
} else {
    32..=33
};

/// The kernel clears the bits of `SIGKILL` and `SIGSTOP` in every former
/// mask it writes. A former mask that still equals `UNREAD_SIGNALS` after
/// a call shows that the kernel wrote none.
const UNREAD_SIGNALS: Signals = Signals::MAX;

/// The error number of a signal call that returned 0 and left its former
/// mask or record as the caller set it. The kernel's error numbers are
/// positive.
const UNREAD: libc::c_int = -1;

fn call_error(errno: libc::c_int) -> io::Error {
    let told = match errno {
        UNREAD => "a signal call returned 0 and wrote no former mask or action",
        UNDECODED => "a call returned a negative result outside the kernel's error numbers",
        errno => return io::Error::from_raw_os_error(errno),
    };
    io::Error::new(io::ErrorKind::InvalidData, told)
}

/// `zero` accepts the result of call `name`, whose one success result is
/// 0.
///
/// # Errors
///
/// `zero` returns [`call_error`] for an error number of [`called`], and
/// `InvalidData` that names the call and its result for a positive
/// result.
fn zero(name: &str, result: Result<libc::c_long, libc::c_int>) -> io::Result<()> {
    match result {
        Ok(0) => Ok(()),
        Ok(other) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`{name}` returned {other}, and its one success result is 0"),
        )),
        Err(errno) => Err(call_error(errno)),
    }
}

/// `masked` sets the calling thread's signal mask to `set` and returns
/// the thread's former mask. The kernel's call blocks glibc's reserved
/// signals when `set` includes them.
///
/// # Errors
///
/// The call's error number as [`called`] gives it, and [`UNREAD`] where
/// the call returned 0 and left the former mask at [`UNREAD_SIGNALS`].
fn masked(set: Signals) -> Result<Signals, libc::c_int> {
    let mut former = UNREAD_SIGNALS;
    // SAFETY: `rt_sigprocmask` reads `set` and writes `former`, each
    // storage for one kernel signal set whose size the fourth word gives.
    // Both live through the call.
    unsafe {
        called(
            libc::SYS_rt_sigprocmask,
            [
                Word::from(libc::SIG_SETMASK),
                (&raw const set) as usize as Word,
                (&raw mut former) as usize as Word,
                SIGNALS_SIZE,
                0,
                0,
            ],
        )
    }?;
    // SAFETY: `former` is a live, initialized set of this frame. The
    // volatile read checks for a kernel write through the address the
    // call took as an integer.
    let former = unsafe { ptr::read_volatile(&raw const former) };
    if former == UNREAD_SIGNALS {
        return Err(UNREAD);
    }
    Ok(former)
}

/// The kernel's `sigaction` record on x86-64 and AArch64 in `usize`
/// words: the handler, the flags and the restorer, then the mask's 8
/// bytes, which fill one word.
type Action = [usize; MASK + size_of::<Signals>() / size_of::<usize>()];

/// The index of the first mask word of an [`Action`].
const MASK: usize = 3;

/// The record of the action `handler`, `SIG_DFL` or `SIG_IGN`, with zero
/// flags, a null restorer and an empty mask.
fn action(handler: libc::sighandler_t) -> Action {
    let mut record: Action = [0; size_of::<Action>() / size_of::<usize>()];
    if let Some(first) = record.first_mut() {
        *first = handler;
    }
    record
}

/// `acted` calls `rt_sigaction` directly for `signal`, with `action` as
/// the new record when given, and returns the former record. The C
/// library's `sigaction` takes a lock for `SIGABRT`, and a child of
/// `clone3` inherits that lock in the state another thread of its parent
/// left it.
///
/// # Errors
///
/// The call's error number as [`called`] gives it, and [`UNREAD`] where
/// the call returned 0 and left every mask word of the former record at
/// `usize::MAX`.
///
/// # Safety
///
/// The handler word of a given `action` is `SIG_DFL` or `SIG_IGN`, and the
/// caller is the single thread of its process.
unsafe fn acted(signal: libc::c_int, action: Option<&Action>) -> Result<Action, libc::c_int> {
    let mut former: Action = [usize::MAX; size_of::<Action>() / size_of::<usize>()];
    let action = action.map_or(ptr::null(), ptr::from_ref);
    // SAFETY: on x86-64 and AArch64 `rt_sigaction` takes the signal, the
    // new record or a null pointer, the former record and the size of a
    // signal set, in that order. It reads one `sigaction` record through
    // a given `action` and writes one to `former`, and both live through
    // the call. If the caller supplies `action`, its handler must be
    // `SIG_DFL` or `SIG_IGN`.
    unsafe {
        called(
            libc::SYS_rt_sigaction,
            [
                Word::from(signal),
                action as usize as Word,
                (&raw mut former) as usize as Word,
                SIGNALS_SIZE,
                0,
                0,
            ],
        )
    }?;
    // SAFETY: `former` is a live, initialized record of this frame. The
    // volatile read checks for a kernel write through the address the
    // call took as an integer.
    let former = unsafe { ptr::read_volatile(&raw const former) };
    let mask = former.get(MASK..).unwrap_or_default();
    if mask.iter().all(|word| *word == usize::MAX) {
        return Err(UNREAD);
    }
    Ok(former)
}

/// `defaults` gives `SIGPIPE` and each signal whose action is a handler of
/// the parent the default action. Each signal in [`RESERVED`] gets the
/// action `SIG_IGN`, as glibc's
/// `posix_spawn` gives them. The scan covers `1..=SIGNALS_COUNT`,
/// skipping `SIGKILL` and `SIGSTOP`. `defaults` returns 0, or the error
/// number of the first call that failed, [`UNREAD`] and [`UNDECODED`]
/// included.
///
/// # Safety
///
/// The caller is the single thread of its process, with every signal
/// blocked.
unsafe fn defaults() -> libc::c_int {
    let (default, ignore) = (action(libc::SIG_DFL), action(libc::SIG_IGN));
    for signal in 1..=SIGNALS_COUNT {
        if signal == libc::SIGKILL || signal == libc::SIGSTOP {
            continue;
        }
        let set = if RESERVED.contains(&signal) {
            Some(&ignore)
        } else {
            // SAFETY: the caller is the single thread of its process, and
            // the call gives a null new record.
            let [handler, ..] = match unsafe { acted(signal, None) } {
                Ok(former) => former,
                Err(errno) => return errno,
            };
            let handled = handler != libc::SIG_DFL && handler != libc::SIG_IGN;
            (handled || signal == libc::SIGPIPE).then_some(&default)
        };
        // SAFETY: the caller is the single thread of its process, and
        // `set` holds `SIG_DFL` or `SIG_IGN`.
        if let Some(set) = set
            && let Err(errno) = unsafe { acted(signal, Some(set)) }
        {
            return errno;
        }
    }
    0
}

/// `executes` runs in the child created by `clone3`. Before `execve` it
/// gives `SIGPIPE` and each signal the parent handles the default action
/// and sets the mask of the thread that launched it, `mask`. A child whose
/// setup
/// fails writes the error number to `stage.reports`, repeats that write
/// when `write` returns `EINTR`, and exits with [`UNEXECUTED`]. Any other
/// failure of the write comes from an answer in the kernel's place.
///
/// # Safety
///
/// The caller is the single thread of a process that `clone3` just
/// created, with all blockable signals blocked: with a copy of its
/// parent's memory or, for a sharing launch on AArch64, in its parent's
/// memory, on the stack of the thread that launched it, which stays
/// suspended until this call's `execve` or `_exit`. `executes` allocates
/// nothing and takes no lock, since a lock that another thread of the
/// parent held at the creation stays held in a copy and is that thread's
/// own in shared memory.
unsafe fn executes(stage: &Stage<'_>, thread: libc::pid_t, mask: Signals) -> ! {
    let thread = thread.to_ne_bytes();
    // SAFETY: `thread.as_ptr()` remains valid for reads of `thread.len()`
    // bytes throughout `write`.
    let told = unsafe { libc::write(stage.reports, thread.as_ptr().cast(), thread.len()) };
    if usize::try_from(told).ok() != Some(thread.len()) {
        // SAFETY: `_exit` ends the child's process.
        unsafe { libc::_exit(UNEXECUTED) }
    }
    // SAFETY: `placed` operates on the child's private descriptor table.
    let placed = unsafe {
        placed(stage.input, libc::STDIN_FILENO)
            && placed(stage.output, libc::STDOUT_FILENO)
            && placed(stage.error, libc::STDERR_FILENO)
    };
    let mut errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
    let mut ready = placed;
    if ready {
        // SAFETY: the child's thread is its process's only thread, and the
        // mask it inherits from `create` blocks all blockable signals.
        errno = unsafe { defaults() };
        ready = errno == 0;
    }
    if ready {
        errno = masked(mask).err().unwrap_or(0);
        ready = errno == 0;
    }
    if ready {
        errno = match &stage.image.search {
            // SAFETY: `path` is a NUL-terminated string of the image, which
            // lives through the call.
            Search::Given(path) => unsafe { executed(stage, path.as_ptr()) },
            Search::Searched { name, path } => searched(stage, name, path),
        };
    }
    let report = errno.to_ne_bytes();
    loop {
        // SAFETY: `report.as_ptr()` remains valid for reads of
        // `report.len()` bytes throughout `write`.
        let told = unsafe { libc::write(stage.reports, report.as_ptr().cast(), report.len()) };
        let interrupted =
            told == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR);
        if !interrupted {
            break;
        }
    }
    // SAFETY: `_exit` ends the child's process.
    unsafe { libc::_exit(UNEXECUTED) }
}

/// `executed` makes the child's `execve` of `path` and returns its error
/// number.
///
/// # Safety
///
/// `path` is a NUL-terminated string that lives through the call.
unsafe fn executed(stage: &Stage<'_>, path: *const libc::c_char) -> libc::c_int {
    // SAFETY: the caller's contract covers `path`, and `argv` and `envp`
    // are null-terminated arrays of NUL-terminated strings that live
    // through the call.
    unsafe { libc::execve(path, stage.argv.as_ptr(), stage.envp.as_ptr()) };
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// `searched` joins `name` to each directory of `path` in turn, in a
/// buffer of `PATH_MAX` bytes on the child's stack, and executes each
/// candidate until an `execve` fails with an error after which glibc's
/// `execvp` stops. An empty entry names the working directory. It returns
/// the last error number, and `EACCES` where an earlier candidate gave
/// it and the search ended at a miss. A candidate longer than the buffer
/// ends the search with `ENAMETOOLONG`, which `execve` gives such a path.
fn searched(stage: &Stage<'_>, name: &[u8], path: &[u8]) -> libc::c_int {
    let mut buffer = [0_u8; PATH_MAX];
    let (mut errno, mut denied) = (libc::ENOENT, false);
    for dir in path.split(|byte| *byte == b':') {
        let dir: &[u8] = if dir.is_empty() { b"." } else { dir };
        let parts = dir.iter().chain(b"/").chain(name).chain(&[0]);
        let wanted = dir.len().saturating_add(name.len()).saturating_add(2);
        let mut written = 0_usize;
        for (slot, byte) in buffer.iter_mut().zip(parts) {
            *slot = *byte;
            written += 1;
        }
        if written != wanted {
            errno = libc::ENAMETOOLONG;
            break;
        }
        // SAFETY: `buffer` holds the candidate and its NUL and lives
        // through the call.
        errno = unsafe { executed(stage, buffer.as_ptr().cast()) };
        match errno {
            libc::EACCES => denied = true,
            errno if missed(errno) => {}
            _ => break,
        }
    }
    if denied && missed(errno) {
        libc::EACCES
    } else {
        errno
    }
}

/// Whether a candidate's `execve` failed with an error after which the
/// search tries the next `PATH` entry, as glibc's `execvp` does.
fn missed(errno: libc::c_int) -> bool {
    matches!(
        errno,
        libc::ENOENT | libc::ENOTDIR | libc::ESTALE | libc::ENODEV | libc::ETIMEDOUT
    )
}

/// A program and the command a child runs it with: its arguments, the
/// variables added to the caller's environment, its standard input and
/// its search of `PATH`.
pub struct Launch {
    program: OsString,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    stdin: Option<OwnedFd>,
    /// Whether [`Self::sharing`] asked for children that share the caller's memory.
    #[cfg(target_arch = "aarch64")]
    shared: bool,
}

impl Launch {
    pub(super) fn of(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            stdin: None,
            #[cfg(target_arch = "aarch64")]
            shared: false,
        }
    }

    pub(super) fn args<A: Into<OsString>>(&mut self, args: impl IntoIterator<Item = A>) {
        self.args.extend(args.into_iter().map(Into::into));
    }

    pub fn env(&mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> &mut Self {
        let pair = (key.as_ref().to_owned(), value.as_ref().to_owned());
        self.env.push(pair);
        self
    }

    /// Makes the child of each later [`Self::spawn`] share the caller's memory until it executes the
    /// program. On AArch64 the creation then copies no page table of the caller's process, and the kernel
    /// keeps the calling thread suspended until the child's `execve` or `_exit`: the deadline of
    /// [`Self::spawn`] bounds nothing ahead of that return, so the launch cannot end a child that stalls
    /// ahead of its `execve`. A caller asks for it where the program's `execve` returns, as for a test
    /// executable that starts itself from a local file system. On x86-64 the call changes nothing: the C
    /// library's `syscall` returns there through a word of the stack that the child's later calls
    /// overwrite.
    pub fn sharing(&mut self) -> &mut Self {
        #[cfg(target_arch = "aarch64")]
        {
            self.shared = true;
        }
        self
    }

    /// Makes `input` the standard input of the child of the next
    /// [`Self::spawn`].
    pub fn stdin(&mut self, input: impl Into<OwnedFd>) -> &mut Self {
        self.stdin = Some(input.into());
        self
    }

    /// Creates a child that executes the program and returns it once the
    /// child has executed. The deadline lies `SETUP`, 60 seconds, past the
    /// call's entry and bounds the wait for the creation lock and every
    /// read of the child's report: a part of the report that `filled` reads
    /// past the deadline counts as late.
    ///
    /// # Errors
    ///
    /// The error of a word the kernel cannot take, of a pipe or of the
    /// creation, which leave no child; `TimedOut` from `creating` where the
    /// creation lock stays held until the deadline, which leaves no pipe
    /// and no child; `InvalidData` or `TimedOut` where
    /// `filled` returns at EOF or timeout with an incomplete thread ID,
    /// which leaves the creation's descriptor open and unowned; the error number of the
    /// child's failed setup, after waiting for the child to exit or the
    /// shared deadline to expire; `InvalidData` for a system call of the
    /// launch or its child that returned a negative result outside
    /// `-4095..=-1`; and `TimedOut` when the deadline expires before the
    /// child executes the program.
    ///
    /// `creating` returns `TimedOut` before pipe and child creation where it
    /// takes the lock at or past the deadline, and the launch returns
    /// `TimedOut` before the creation where the deadline has passed once the
    /// pipes are made. Where `filled` returns `Filled::Late` for a whole
    /// thread ID equal to the creation's result, `confirmed` returns
    /// `InvalidData` if `named` reports another process or returns an
    /// error, or if a second wait through the descriptor fails, and
    /// otherwise owns
    /// the creation's descriptor, kills the child through
    /// `Launched::abandoned`, and returns `TimedOut`.
    ///
    /// Where `filled` returns an error for the thread ID, the launch
    /// returns an error of that kind, which is `TimedOut` for a poll or a
    /// read that fails at or past the deadline, and `retold` reads the
    /// report again. If `retold` returns a thread ID equal to the
    /// creation's result, `confirmed` returns `InvalidData` if `named`
    /// reports another process or returns an error, or if that second wait
    /// fails, and otherwise owns the
    /// creation's
    /// descriptor and kills the child through `Launched::abandoned`. For
    /// every other `retold` result, the launch leaves descriptor ownership
    /// unchanged, as for an incomplete thread ID.
    ///
    /// A thread ID that `filled` reads before the deadline confirms the
    /// child: only then can the launch return `Ok`, and the returned
    /// [`Launched`] owns the descriptor. The descriptor that `confirmed`
    /// owns after a late or failed read serves the failed launch's cleanup
    /// alone, and the launch returns the error.
    ///
    /// After `confirmed` owns the descriptor, the launch sends `SIGKILL`
    /// to a child that reaches the deadline before executing the program
    /// and to a child that still runs at the deadline after
    /// reporting its setup error. Behind a kill the kernel accepted, the
    /// launch waits up to [`GRACE`](super::GRACE) for the exit record, so
    /// it can return that long past the deadline. The module's list keeps
    /// a child whose kill the kernel refused, a child that is still
    /// unreaped after the kernel returns `ESRCH` for the kill, a child with
    /// no exit record inside that wait, and a child whose wait failed.
    ///
    /// If `named` returns a process ID or thread-group ID other than the
    /// creation's result for the creation's descriptor, or fails with
    /// `ESRCH` or `EBADF` from `PIDFD_GET_INFO`, the launch
    /// returns `InvalidData` with the descriptor open and unowned: after a
    /// thread ID that `filled` read before the deadline, after a thread ID
    /// that `filled` read past the deadline, and after a thread ID that
    /// `retold` read. The launch also returns `InvalidData` if the second
    /// wait through the descriptor, with `WNOHANG` and `WNOWAIT`, fails.
    /// For every other error of the request,
    /// the launch claims the descriptor only if the reported thread ID
    /// matches the `clone3` result and that second wait succeeds.
    ///
    /// The child reports a setup error as four bytes on a pipe, fewer than
    /// `PIPE_BUF`, so its write lands whole or not at all, and the launch
    /// holds the pipe's read end until it has read, so `EPIPE` cannot reach
    /// the write. The child repeats a write that `EINTR` interrupted. Any
    /// other failure of that write comes only from an answer in the
    /// kernel's place, such as a seccomp listener's or a tracer's; the
    /// child then exits with status 127 having written nothing, and the
    /// launch reads the empty report as an executed program.
    ///
    /// When the kernel refuses to restore the caller's signal mask after
    /// `clone3`, the launch fails with that error and the calling thread
    /// keeps all blockable signals blocked.
    ///
    /// The launch samples `Moment::now()` at entry to set its setup
    /// deadline. If that read fails, the launch returns the read's error
    /// before it makes a pipe or a child. Each later deadline check calls
    /// `Moment::now()`. If a clock read fails before `clone3` creates the
    /// child, `spawn` returns the clock error. If a clock read fails
    /// while `filled` reads the thread ID, `confirmed` handles a whole
    /// thread ID equal to the `clone3` result as it handles
    /// `Filled::Late`, with the clock error's kind in place of
    /// `TimedOut`.
    /// When a complete `Filled::Untimed` thread ID differs from the `clone3` result, `confirmed` returns the refusal immediately.
    /// If a clock read fails while `filled` reads the setup report, `spawn` calls `Launched::abandoned`.
    /// `Launched::abandoned` kills the child, and `spawn` returns the clock error.
    /// If a clock read fails in `Launched::ended_by` after a setup error, `spawn` kills the child.
    /// `spawn` then returns the setup error.
    pub fn spawn(&mut self) -> io::Result<Launched> {
        self.spawn_within(SETUP)
    }

    pub(super) fn spawn_within(&mut self, bound: Duration) -> io::Result<Launched> {
        let until = Moment::now()?.after(bound);
        let image = Image::of(self)?;
        let (argv, envp) = (terminated(&image.args), terminated(&image.env));
        let creating = creating(until, bound)?;
        let mut standard = Vec::new();
        let input = match self.stdin.take() {
            Some(input) => input,
            // Dropping the write end gives the child end-of-file on its
            // standard input.
            None => piped(&mut standard)?.0,
        };
        let (stdout, output) = piped(&mut standard)?;
        let (stderr, error) = piped(&mut standard)?;
        let (report, reports) = piped(&mut standard)?;
        let stage = Stage {
            image: &image,
            argv: &argv,
            envp: &envp,
            input: input.as_raw_fd(),
            output: output.as_raw_fd(),
            error: error.as_raw_fd(),
            reports: reports.as_raw_fd(),
            #[cfg(target_arch = "aarch64")]
            shared: self.shared,
        };
        let (created, restored) = create(&stage, until, bound);
        drop((input, output, error, reports, standard));
        drop(creating);
        let unrestored = |error: io::Error| match restored {
            Ok(()) => error,
            Err(errno) => io::Error::new(
                error.kind(),
                format!(
                    "{error}; the restore of the launcher's signal mask failed as well, and the \
                     calling thread keeps all blockable signals blocked: {}",
                    call_error(errno)
                ),
            ),
        };
        let (pid, descriptor) = created.map_err(unrestored)?;
        let mut report = File::from(report);
        let descriptor =
            confirmed(&mut report, pid, descriptor, until, bound).map_err(unrestored)?;
        let launched = Launched {
            pid,
            descriptor,
            status: None,
            pipes: Some((File::from(stdout), File::from(stderr))),
        };
        if let Err(errno) = restored {
            let error = call_error(errno);
            return Err(launched.abandoned(io::Error::new(
                error.kind(),
                format!(
                    "the restore of the launcher's signal mask behind the creation of child \
                     {pid} failed, and the calling thread keeps all blockable signals blocked: \
                     {error}"
                ),
            )));
        }
        let mut errno = [0_u8; size_of::<libc::c_int>()];
        match filled(&mut report, &mut errno, until, false) {
            Ok(Filled::Read(0)) => Ok(launched),
            Ok(Filled::Read(count)) if count == errno.len() => {
                launched.ended_by(until);
                Err(call_error(libc::c_int::from_ne_bytes(errno)))
            }
            Ok(Filled::Read(count)) => Err(launched.abandoned(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the child's error report ended after {count} bytes"),
            ))),
            Ok(Filled::Late(_)) => Err(launched.abandoned(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("the child executed no program inside {bound:?}"),
            ))),
            Ok(Filled::Untimed(_, error)) | Err((_, error)) => Err(launched.abandoned(error)),
        }
    }
}

impl Launched {
    fn abandoned(self, error: io::Error) -> io::Error {
        self.killed(true);
        error
    }

    /// `ended_by` waits up to `until` to reap the child. After a poll
    /// that reported the descriptor, `ended_by` sleeps between waits for
    /// the lesser of [`PACE`] and the time left. When `try_wait` returns
    /// `Ok(None)` and the deadline has arrived or the clock read fails,
    /// `ended_by` calls
    /// [`Self::killed`] with `awaited` set; when a sleep between two waits
    /// fails, it calls [`Self::killed`] with `awaited` clear.
    fn ended_by(mut self, until: Moment) {
        let mut reported = false;
        loop {
            let reaped = self.try_wait();
            if let Ok(Some(_)) = reaped {
                return;
            }
            let Some(left) = until.spare() else {
                return self.killed(true);
            };
            if reaped.is_err() {
                return self.kept();
            }
            if reported {
                if paused(left.min(PACE)) {
                    continue;
                }
                return self.killed(false);
            }
            // The kernel reports a process descriptor readable once its
            // process has exited.
            match polled(self.descriptor.as_raw_fd(), left) {
                Ok(ready) => reported = ready,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return self.kept(),
            }
        }
    }

    /// `killed` sends the child `SIGKILL`. After a signal the kernel
    /// accepted, `killed` calls [`Self::reaped_within`] with a bound of
    /// [`GRACE`](super::GRACE) when `awaited` is true and calls
    /// [`Self::released`] otherwise. On `ESRCH`, `killed`
    /// calls [`Self::released`]. The module's list retains the child
    /// when [`Self::reaped_within`] or [`Self::released`] returns
    /// `false`. After any other refusal, the module's list retains the
    /// child because the child may still run.
    fn killed(mut self, awaited: bool) {
        let gone = match self.kill() {
            Ok(()) if awaited => self.reaped_within(super::GRACE),
            Ok(()) => self.released(),
            Err(refused) if refused.raw_os_error() == Some(libc::ESRCH) => self.released(),
            Err(_) => false,
        };
        if !gone {
            self.kept();
        }
    }

    fn kept(mut self) {
        drop(self.pipes());
        super::keep(self);
    }

    /// `reaped_by` calls [`Self::try_wait`] until `until`, with a sleep of
    /// at most [`PACE`] through [`paused`] between two calls. `reaped_by`
    /// treats both an exit record and `ECHILD` as successful reaping and
    /// returns `true`. It returns `false` at once for any other wait error
    /// and for a failed sleep. `reaped_by` calls [`Self::try_wait`] again
    /// only when the post-sleep clock reading precedes `until`; otherwise
    /// it returns `false`.
    ///
    /// A clock read that fails ends the wait as a failed sleep does.
    fn reaped_by(&mut self, until: Moment) -> bool {
        loop {
            match self.try_wait() {
                Ok(Some(_)) => return true,
                Err(error) if error.raw_os_error() == Some(libc::ECHILD) => return true,
                Ok(None) => {}
                Err(_) => return false,
            }
            let Some(left) = until.spare() else {
                return false;
            };
            if !paused(left.min(PACE)) || until.spare().is_none() {
                return false;
            }
        }
    }

    /// `reaped_within` reads the clock and calls [`Self::reaped_by`] with
    /// the deadline `bound` past that reading. If the clock read fails,
    /// `reaped_within` returns the result of a single [`Self::released`]
    /// call.
    pub(super) fn reaped_within(&mut self, bound: Duration) -> bool {
        match Moment::now() {
            Ok(now) => self.reaped_by(now.after(bound)),
            Err(_) => self.released(),
        }
    }
}

struct Image {
    search: Search,
    args: Vec<CString>,
    env: Vec<CString>,
}

impl Image {
    fn of(launch: &Launch) -> io::Result<Self> {
        let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        for (key, value) in &launch.env {
            if key.is_empty() || key.as_bytes().contains(&b'=') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("the variable name {key:?} is empty or holds `=`"),
                ));
            }
            env.insert(key.clone(), value.clone());
        }
        let path = env.get(OsStr::new("PATH")).map(OsString::as_os_str);
        let search = Search::of(&launch.program, path)?;
        let args = std::iter::once(&launch.program)
            .chain(&launch.args)
            .map(|word| CString::new(word.as_bytes()))
            .collect::<Result<_, _>>()?;
        let env = env
            .iter()
            .map(|(key, value)| CString::new([key.as_bytes(), b"=", value.as_bytes()].concat()))
            .collect::<Result<_, _>>()?;
        Ok(Self { search, args, env })
    }
}

/// The program a child executes: the path a name with a slash gives, or a
/// name without one, which the child joins to each `PATH` entry in turn.
enum Search {
    Given(CString),
    Searched { name: Vec<u8>, path: Vec<u8> },
}

impl Search {
    fn of(program: &OsStr, path: Option<&OsStr>) -> io::Result<Self> {
        let program = program.as_bytes();
        if program.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the program's name is empty",
            ));
        }
        if program.contains(&b'/') {
            return Ok(Self::Given(CString::new(program)?));
        }
        // A searched name is one path component.
        let component =
            libc::c_int::try_from(program.len()).is_ok_and(|length| length <= libc::NAME_MAX);
        if !component {
            return Err(io::Error::from_raw_os_error(libc::ENAMETOOLONG));
        }
        let path = path.unwrap_or(OsStr::new(DEFAULT_PATH)).as_bytes();
        Ok(Self::Searched {
            name: program.to_vec(),
            path: path.to_vec(),
        })
    }
}

fn terminated(words: &[CString]) -> Vec<*const libc::c_char> {
    let ends = std::iter::once(ptr::null());
    words.iter().map(|word| word.as_ptr()).chain(ends).collect()
}

/// `placed` makes `target` a copy of `source` that stays open across
/// `execve`.
///
/// # Safety
///
/// The caller owns the descriptor table's entry `target`.
unsafe fn placed(source: RawFd, target: RawFd) -> bool {
    if source == target {
        // SAFETY: `fcntl` clears the close-on-exec flag of `target`, which
        // the caller owns.
        unsafe { libc::fcntl(target, libc::F_SETFD, 0) == 0 }
    } else {
        // SAFETY: `dup2` replaces `target`, which the caller owns.
        unsafe { libc::dup2(source, target) == target }
    }
}

/// `piped` keeps in `standard` each pipe that took a standard descriptor
/// number, so both returned descriptors exceed 2, and so does each
/// descriptor the caller opens while it holds `standard`.
pub(super) fn piped(standard: &mut Vec<(OwnedFd, OwnedFd)>) -> io::Result<(OwnedFd, OwnedFd)> {
    for _ in 0..4 {
        let ends = pipe()?;
        if ends.0.as_raw_fd() > libc::STDERR_FILENO && ends.1.as_raw_fd() > libc::STDERR_FILENO {
            return Ok(ends);
        }
        standard.push(ends);
    }
    Err(io::Error::other(
        "each of four pipes took a standard descriptor's number",
    ))
}

/// `creating` returns [`CREATING`]'s guard once `try_lock` finds the lock
/// free or poisoned and the post-acquisition clock check finds time remaining
/// before `until`. `CREATING` guards only `()`, so `creating` accepts the
/// guard after poisoning.
///
/// # Errors
///
/// `creating` returns `TimedOut` with `bound` in the message if `CREATING`
/// is busy and `until` has elapsed, if the sleep between attempts fails,
/// or if the clock check after acquisition finds that `until` has been
/// reached. In that case, `creating` releases the guard before returning
/// `TimedOut`.
///
/// If [`Moment::left`] fails, `creating` releases the attempt's guard and
/// returns the clock error.
fn creating(until: Moment, bound: Duration) -> io::Result<MutexGuard<'static, ()>> {
    loop {
        let taken = match CREATING.try_lock() {
            Ok(held) => Some(held),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        let left = until.left()?;
        let told = match taken {
            Some(held) if !left.is_zero() => return Ok(held),
            Some(late) => {
                drop(late);
                "the launch took the creation lock past its deadline"
            }
            None if left.is_zero() => "the creation lock stayed held",
            None if paused(left.min(PACE)) => continue,
            None => "the sleep between two tries of the held creation lock failed",
        };
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("{told}, and the launch created no child inside {bound:?}"),
        ));
    }
}

/// [`Filled`] classifies the byte count by whether [`filled`] observes the
/// deadline.
enum Filled {
    /// The byte count when `words` fills or `report` reaches EOF before
    /// the deadline.
    Read(usize),
    /// The total byte count when `filled` detects that the deadline has
    /// been reached. If `filled` detects the deadline after a successful
    /// read, the count includes that read's bytes.
    Late(usize),
    /// The total byte count when a clock read fails, and that read's
    /// error.
    Untimed(usize, io::Error),
}

/// `filled` reads `report` into `words` until `words` is full or the
/// report ends, and returns the count of bytes read as [`Filled::Read`].
/// With `queued` set, `filled` calls `polled` even when `left` is zero, and
/// a ready result triggers one read attempt at the deadline. Where a poll
/// gives no readiness or a read succeeds, and `filled` observes
/// `now >= until`, it returns [`Filled::Late`] with the count. With
/// `queued` clear, `filled` returns [`Filled::Late`] with the count before
/// a poll when `left` is zero, and before a read when the ready poll
/// returns and `filled` then observes `now >= until`.
///
/// If a clock read fails before a poll or after a successful poll or
/// read, `filled` returns [`Filled::Untimed`] with the clock error and
/// the total bytes read.
///
/// # Errors
///
/// Before `until`, `filled` propagates poll errors and read errors other
/// than `Interrupted`, and restarts the loop after an interrupted poll or
/// read. A read that returns more bytes than `filled` offered it fails
/// with `InvalidData`. If `filled` observes `now >= until` after a poll
/// error or a read error, `Interrupted` and `InvalidData` included, it
/// returns `failed_past("poll", &error)` for a poll error or
/// `failed_past("read", &error)` for a read error. If the clock read
/// following a poll or read error fails, `filled` returns the original
/// error, including `Interrupted`.
/// Each `Err` pairs the error with `count`, the bytes that `filled` read before the failed poll or read.
fn filled(
    report: &mut File,
    words: &mut [u8],
    until: Moment,
    queued: bool,
) -> Result<Filled, (usize, io::Error)> {
    let mut count = 0;
    while count < words.len() {
        let left = match until.left() {
            Ok(left) => left,
            Err(unread) => return Ok(Filled::Untimed(count, unread)),
        };
        if left.is_zero() && !queued {
            return Ok(Filled::Late(count));
        }
        let ready = polled(report.as_raw_fd(), left);
        let late = if left.is_zero() {
            Ok(true)
        } else {
            until.left().map(|left| left.is_zero())
        };
        let (ready, late) = match (ready, late) {
            (Ok(ready), Ok(late)) => (ready, late),
            (Ok(_), Err(unread)) => return Ok(Filled::Untimed(count, unread)),
            (Err(error), Ok(true)) => return Err((count, failed_past("poll", &error))),
            (Err(error), Ok(false)) if error.kind() == io::ErrorKind::Interrupted => continue,
            (Err(error), _) => return Err((count, error)),
        };
        if !ready || (late && !queued) {
            if late {
                return Ok(Filled::Late(count));
            }
            continue;
        }
        let room = words.get_mut(count..).unwrap_or_default();
        let offered = room.len();
        let read = report.read(room).and_then(|read| match read <= offered {
            true => Ok(read),
            false => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a read of the report returned {read} bytes for a room of {offered}"),
            )),
        });
        let late = if late {
            Ok(true)
        } else {
            until.left().map(|left| left.is_zero())
        };
        match (read, late) {
            (Ok(read), Ok(true)) => return Ok(Filled::Late(count.saturating_add(read))),
            (Ok(read), Err(unread)) => {
                return Ok(Filled::Untimed(count.saturating_add(read), unread));
            }
            (Ok(0), Ok(false)) => break,
            (Ok(read), Ok(false)) => count = count.saturating_add(read),
            (Err(error), Ok(true)) => return Err((count, failed_past("read", &error))),
            (Err(error), Ok(false)) if error.kind() == io::ErrorKind::Interrupted => {}
            (Err(error), _) => return Err((count, error)),
        }
    }
    Ok(Filled::Read(count))
}

fn failed_past(call: &str, error: &io::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        format!("the report's {call} failed past the deadline: {error}"),
    )
}

/// A reading of `CLOCK_MONOTONIC`, as the time since the clock's origin.
#[derive(Clone, Copy)]
struct Moment(Duration);

impl Moment {
    fn now() -> io::Result<Self> {
        // An unwritten `tv_sec` or `tv_nsec` retains the sentinel `-1`.
        let mut time = libc::timespec {
            tv_sec: -1,
            tv_nsec: -1,
        };
        // SAFETY: `time` provides writable storage for one `timespec`
        // throughout the `clock_gettime` call.
        let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut time) };
        Self::read(result, &time).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("the launch's read of the monotonic clock failed: {error}"),
            )
        })
    }

    /// `result` and the output buffer `time` must come from the same `clock_gettime` call.
    ///
    /// # Errors
    ///
    /// `read` returns the error of [`zero`] for the [`decoded`] `result`.
    /// After [`zero`] succeeds, `read` returns `InvalidData` if `tv_sec` is negative or `tv_nsec` lies outside `0..1_000_000_000`.
    fn read(result: libc::c_int, time: &libc::timespec) -> io::Result<Self> {
        zero("clock_gettime", decoded(libc::c_long::from(result)))?;
        match (u64::try_from(time.tv_sec), u32::try_from(time.tv_nsec)) {
            (Ok(seconds), Ok(nanos)) if nanos < 1_000_000_000 => {
                Ok(Self(Duration::new(seconds, nanos)))
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "`clock_gettime` returned 0 and left its time words at {} and {}",
                    time.tv_sec, time.tv_nsec
                ),
            )),
        }
    }

    fn after(self, time: Duration) -> Self {
        Self(self.0.saturating_add(time))
    }

    fn left(self) -> io::Result<Duration> {
        Ok(self.0.saturating_sub(Self::now()?.0))
    }

    fn spare(self) -> Option<Duration> {
        self.left().ok().filter(|left| !left.is_zero())
    }
}

/// `paused` sleeps for `time` on the monotonic clock and returns `true`
/// when the sleep ends or a signal interrupts it.
pub(super) fn paused(time: Duration) -> bool {
    let wait = libc::timespec {
        tv_sec: libc::time_t::try_from(time.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: libc::c_long::from(time.subsec_nanos()),
    };
    // SAFETY: `clock_nanosleep` takes the clock and the flags by value,
    // reads `wait`, which lives through the call, and takes a null
    // pointer for the remaining time.
    let slept = unsafe {
        called(
            libc::SYS_clock_nanosleep,
            [
                Word::from(libc::CLOCK_MONOTONIC),
                0,
                (&raw const wait) as usize as Word,
                0,
                0,
                0,
            ],
        )
    };
    matches!(slept, Ok(0) | Err(libc::EINTR))
}

/// `polled` makes `ppoll` on `descriptor` with `left` as the timeout, at
/// a 1 ms minimum. A count of 0 yields `Ok(false)`. For a count of 1,
/// `POLLERR` or `POLLNVAL` takes precedence and yields `InvalidData`;
/// otherwise `POLLIN` or `POLLHUP` yields `Ok(true)`.
///
/// # Errors
///
/// `polled` passes every error number from [`called`], `EINTR` included,
/// to [`call_error`].
fn polled(descriptor: RawFd, left: Duration) -> io::Result<bool> {
    let mut readable = libc::pollfd {
        fd: descriptor,
        events: libc::POLLIN,
        revents: 0,
    };
    let left = left.max(Duration::from_millis(1));
    let mut wait = libc::timespec {
        tv_sec: libc::time_t::try_from(left.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: libc::c_long::from(left.subsec_nanos()),
    };
    // SAFETY: `ppoll` reads and writes `readable`, storage for the one
    // `pollfd` its count gives, and `wait`, and takes a null signal set.
    // Both records live through the call.
    let polled = unsafe {
        called(
            libc::SYS_ppoll,
            [
                (&raw mut readable) as usize as Word,
                1,
                (&raw mut wait) as usize as Word,
                0,
                SIGNALS_SIZE,
                0,
            ],
        )
    };
    let count = match polled {
        Ok(count) => count,
        Err(errno) => return Err(call_error(errno)),
    };
    // SAFETY: `readable` is a live, initialized record of this frame. The
    // volatile read reloads `revents` after `ppoll` received the address
    // of `readable` as an integer.
    let events = unsafe { ptr::read_volatile(&raw const readable.revents) };
    let refused = events & (libc::POLLERR | libc::POLLNVAL) != 0;
    let ready = events & (libc::POLLIN | libc::POLLHUP) != 0;
    match count {
        0 => Ok(false),
        1 if ready && !refused => Ok(true),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "`ppoll` returned {count} for descriptor {descriptor} beside the events {events:#x}"
            ),
        )),
    }
}

/// `confirmed` owns `descriptor` once the child of the creation that
/// returned `pid` has written its own thread ID, which the kernel wrote
/// in the child's memory at the creation, as the first word of `report`.
/// No child of another launch holds the report's write end; a process
/// that other code of the program forks while the launch makes its child
/// can.
///
/// # Errors
///
/// `confirmed` returns `InvalidData` when the report ends before a whole
/// thread ID or holds another ID, and `TimedOut` when `until` passes first
/// or when [`filled`] returns `TimedOut`. For any other error of
/// [`filled`], `confirmed` preserves the error kind. After a thread ID
/// read before `until`, `confirmed` returns `InvalidData` if [`named`]
/// returns a pair other than `(pid, pid)` or an error, or if [`waits`]
/// then fails for `descriptor`.
///
/// Where [`filled`] reads a whole thread ID equal to `pid` past `until`,
/// or fails and [`retold`] then reads that ID from `report`: if [`named`]
/// returns a pair other than `(pid, pid)` or an error, or if [`waits`]
/// then fails for `descriptor`, `confirmed` returns
/// `InvalidData`. Otherwise, `confirmed` takes ownership of `descriptor`
/// and passes [`Launched::abandoned`] a new error with the read error's
/// kind or, for the late match, `TimedOut`. Where [`filled`] fails, for
/// every other [`retold`] result `confirmed` returns a new error with the
/// read error's kind, and `descriptor` remains open with unchanged
/// ownership.
///
/// [`filled`] can return [`Filled::Untimed`] with a whole thread ID.
/// For a complete ID equal to `pid`, `confirmed` returns a late-match error with the clock error's kind.
/// When a complete [`Filled::Untimed`] thread ID differs from `pid`, `confirmed` returns the refusal immediately.
/// That refusal has the clock error's kind.
/// `confirmed` handles a [`Filled::Untimed`] of fewer than four bytes as a [`filled`] error.
/// [`retold`] then reads the bytes that the thread ID still lacks.
fn confirmed(
    report: &mut File,
    pid: u32,
    descriptor: RawFd,
    until: Moment,
    bound: Duration,
) -> io::Result<OwnedFd> {
    let mut thread = [0_u8; size_of::<libc::pid_t>()];
    let read = filled(report, &mut thread, until, true);
    let refused = |kind: io::ErrorKind, told: String| {
        io::Error::new(
            kind,
            format!("the creation of child {pid} wrote the descriptor {descriptor}, {told}"),
        )
    };
    let told = libc::pid_t::from_ne_bytes(thread);
    let misnamed = || {
        let named = match named(descriptor) {
            Ok(Some(named)) if named != (pid, pid) => {
                let (process, group) = named;
                format!("which names process {process} of thread group {group}")
            }
            Ok(_) => match waits(descriptor) {
                Ok(()) => return None,
                Err(error) => format!("through which a second wait finds no child: {error}"),
            },
            Err(error) => format!("which names no process: {error}"),
        };
        Some(refused(io::ErrorKind::InvalidData, named))
    };
    let abandoned = |failed: io::Error| {
        if let Some(misnamed) = misnamed() {
            return misnamed;
        }
        // SAFETY: `OwnedFd::from_raw_fd` requires exclusive ownership
        // of the open descriptor. Each caller holds a thread ID equal to
        // `pid` that it read from `report`, and `misnamed` returned
        // `None` for `descriptor`. As in the confirmation below, these
        // checks assume that `clone3` created `descriptor`.
        let descriptor = unsafe { OwnedFd::from_raw_fd(descriptor) };
        let unconfirmed = Launched {
            pid,
            descriptor,
            status: None,
            pipes: None,
        };
        unconfirmed.abandoned(failed)
    };
    let whole = u32::try_from(told) == Ok(pid);
    let reread = |report: &mut File, count: usize, error: io::Error| {
        let failed = refused(
            error.kind(),
            format!("and the read of its child's thread ID failed: {error}"),
        );
        match retold(report, until, thread, count).map(u32::try_from) {
            Some(Ok(thread)) if thread == pid => abandoned(failed),
            _ => failed,
        }
    };
    match read {
        Ok(Filled::Read(count)) if count == thread.len() && whole => {}
        Ok(Filled::Read(count)) if count == thread.len() => {
            return Err(refused(
                io::ErrorKind::InvalidData,
                format!("and its child reported the thread ID {told}"),
            ));
        }
        Ok(Filled::Read(count)) => {
            return Err(refused(
                io::ErrorKind::InvalidData,
                format!(
                    "and no child of it reported its thread ID: the report ended after {count} bytes"
                ),
            ));
        }
        Ok(Filled::Late(count)) if count == thread.len() && whole => {
            return Err(abandoned(refused(
                io::ErrorKind::TimedOut,
                format!("and its child reported its thread ID past {bound:?}"),
            )));
        }
        Ok(Filled::Late(_)) => {
            return Err(refused(
                io::ErrorKind::TimedOut,
                format!("and no child of it reported its thread ID inside {bound:?}"),
            ));
        }
        Ok(Filled::Untimed(count, unread)) if count == thread.len() => {
            let failed = if whole {
                format!("and a clock read behind its child's thread ID failed: {unread}")
            } else {
                format!(
                    "and its child reported the thread ID {told} ahead of a clock read that \
                     failed: {unread}"
                )
            };
            let failed = refused(unread.kind(), failed);
            return Err(if whole { abandoned(failed) } else { failed });
        }
        Ok(Filled::Untimed(count, error)) | Err((count, error)) => {
            return Err(reread(report, count, error));
        }
    }
    // `named` propagates `ESRCH` and `EBADF` from `PIDFD_GET_INFO`. For all
    // remaining request errors, `named`
    // returns `Ok(None)` and the launch rests on the thread ID report and
    // on a second [`waits`] through `descriptor`.
    if let Some(misnamed) = misnamed() {
        return Err(misnamed);
    }
    // SAFETY: `OwnedFd::from_raw_fd` requires exclusive ownership of the
    // open descriptor. `create` read `descriptor` from the word that
    // `clone3` writes with the creation's new descriptor, beside a parent
    // thread ID word equal to the call's result, and `waits` found a
    // waitable process through it. The process with that ID then wrote its
    // own thread ID through the report pipe that this launch made for its
    // child. Where [`named`] gave a process for `descriptor`, the kernel
    // named the process with that ID. Where [`named`] gave `None`, the
    // kernel's write of the descriptor word alone ties `descriptor` to
    // that process: a writer of the caller's memory that replaced the word
    // of a real creation with another waitable child's descriptor passes
    // the checks above. A responder that writes both words and also writes the
    // report's write end satisfies the same checks; constructing the
    // `OwnedFd` requires that `clone3` created the descriptor.
    // A second [`waits`] call confirmed that `descriptor` names a process
    // the caller can wait on.
    Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
}

/// `retold` sets `O_NONBLOCK` on the open file description of `report`,
/// reads the description's status flags back with `F_GETFL`,
/// and accumulates four bytes from `report`, which `retold` returns as a
/// native-endian thread ID. After a read that returns `WouldBlock` or
/// `Interrupted`, `retold` sleeps at most [`PACE`] through [`paused`] and
/// reads again.
/// The caller passes the bytes it already read as the first `count` bytes of `thread`.
/// On each of the first [`UNCLOCKED`] failures of `until.left()`, `retold` passes [`PACE`] to [`paused`].
///
/// `retold` returns `None` when a read returns 0, more bytes than the
/// room the read was offered, or an error other than `WouldBlock` and
/// `Interrupted`.
/// `retold` returns `None` when the clock check after `WouldBlock` or `Interrupted` finds `until` reached.
/// `retold` returns `None` when that clock check fails after [`UNCLOCKED`] earlier failed checks,
/// if the
/// sleep fails, if `F_SETFL` fails or returns a nonzero value, and if
/// `F_GETFL` fails or returns flags with `O_NONBLOCK` clear. With
/// `O_NONBLOCK` clear, a read can block past `until` if the child keeps
/// the report open and empty.
fn retold(
    report: &mut File,
    until: Moment,
    mut thread: [u8; size_of::<libc::pid_t>()],
    mut count: usize,
) -> Option<libc::pid_t> {
    let nonblocking = Word::from(libc::O_NONBLOCK);
    // SAFETY: `fcntl` takes the descriptor, the command and the status
    // flags by value, and `report` keeps the descriptor open across the
    // call. The call changes the status flags of the report's read end,
    // which the launch reads through this function alone from here on.
    let set = unsafe {
        called(
            libc::SYS_fcntl,
            [
                Word::from(report.as_raw_fd()),
                Word::from(libc::F_SETFL),
                nonblocking,
                0,
                0,
                0,
            ],
        )
    };
    if set != Ok(0) {
        return None;
    }
    // SAFETY: `fcntl` takes the descriptor and the command by value and
    // returns the status flags of the report's read end, and `report`
    // keeps the descriptor open across the call.
    let flags = unsafe {
        called(
            libc::SYS_fcntl,
            [
                Word::from(report.as_raw_fd()),
                Word::from(libc::F_GETFL),
                0,
                0,
                0,
                0,
            ],
        )
    };
    if !flags.is_ok_and(|flags| flags & nonblocking != 0) {
        return None;
    }
    let mut unclocked = UNCLOCKED;
    loop {
        let room = thread.get_mut(count..).unwrap_or_default();
        let offered = room.len();
        match report.read(room) {
            Ok(read) if read == 0 || read > offered => return None,
            Ok(read) => {
                count = count.saturating_add(read);
                if count == thread.len() {
                    return Some(libc::pid_t::from_ne_bytes(thread));
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                let wait = match until.left() {
                    Ok(left) if left.is_zero() => return None,
                    Ok(left) => left.min(PACE),
                    Err(_) => {
                        unclocked = unclocked.checked_sub(1)?;
                        PACE
                    }
                };
                if !paused(wait) {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
}

/// `NAMES` encodes `PIDFD_GET_INFO` as `_IOWR(0xFF, 11, struct
/// pidfd_info)`, whose size field gives the 64 bytes of [`Named`].
const NAMES: u32 = 0xC040_FF0B;

/// [`Named`] matches the kernel's 64-byte `pidfd_info` layout. With bit 0
/// of `mask` set, the kernel writes the process ID and the thread-group ID
/// of the descriptor's process, as the caller's PID namespace numbers
/// them.
#[repr(C)]
struct Named {
    mask: u64,
    cgroup: u64,
    process: u32,
    group: u32,
    rest: [u32; 10],
}

const _: () = assert!(size_of::<Named>() == 64);

/// `named` returns the process ID and thread-group ID for the process
/// `descriptor` names.
/// For `PIDFD_GET_INFO`, Linux returns `ENOTTY` before 6.11 and `EINVAL`
/// in 6.11 and 6.12.
///
/// # Errors
///
/// `named` propagates `ESRCH` and `EBADF` from `PIDFD_GET_INFO`: the
/// kernel's answers for a process it has released and for a number that
/// names no open file.
fn named(descriptor: RawFd) -> io::Result<Option<(u32, u32)>> {
    let mut named = Named {
        mask: 0,
        cgroup: 0,
        process: 0,
        group: 0,
        rest: [0; 10],
    };
    // SAFETY: the `ioctl` reads and writes `named`, storage for the 64
    // bytes the request's size field gives, which lives through the call.
    let done = unsafe {
        called(
            libc::SYS_ioctl,
            [
                Word::from(descriptor),
                NAMES as Word,
                (&raw mut named) as usize as Word,
                0,
                0,
                0,
            ],
        )
    };
    match done {
        Ok(_) => {}
        Err(errno @ (libc::ESRCH | libc::EBADF)) => {
            return Err(io::Error::from_raw_os_error(errno));
        }
        Err(_) => return Ok(None),
    }
    // SAFETY: `named` is a live, initialized record of this frame. The
    // volatile read checks for a kernel write through the address the
    // call took as an integer.
    let named = unsafe { ptr::read_volatile(&raw const named) };
    let written = named.mask & 1 != 0 && named.process != 0;
    Ok(written.then_some((named.process, named.group)))
}

/// A child that [`Launch::spawn`] created, with its process descriptor and
/// the read ends of its output pipes. Dropping it closes the descriptor
/// and the pipes and neither signals nor reaps the child.
pub struct Launched {
    pid: u32,
    descriptor: OwnedFd,
    status: Option<ExitStatus>,
    /// The read ends of the child's standard output and standard error,
    /// until [`Self::pipes`] takes both.
    pipes: Option<(File, File)>,
}

impl Launched {
    /// The child's process ID, which can name another process once the
    /// kernel has released the child.
    pub fn id(&self) -> u32 {
        self.pid
    }

    #[cfg(test)]
    pub(super) fn descriptor(&self) -> &OwnedFd {
        &self.descriptor
    }

    pub(super) fn pipes(&mut self) -> (Option<File>, Option<File>) {
        self.pipes.take().unzip()
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            let options = libc::WEXITED | libc::WNOHANG;
            self.status = waited(self.descriptor.as_fd(), options)?.exit();
        }
        Ok(self.status)
    }

    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.status {
                return Ok(status);
            }
            match waited(self.descriptor.as_fd(), libc::WEXITED) {
                Ok(written) if written.signal == libc::SIGCHLD => self.status = written.exit(),
                // On success, a blocking `waitid` call writes a `SIGCHLD`
                // record.
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "`waitid` returned 0 and wrote no state",
                    ));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// `released` makes one [`Self::try_wait`] and returns `true` where the
    /// child is reaped, by this wait or an earlier one, or where the wait
    /// answers `ECHILD`, as it does for a child the kernel has released. It
    /// returns `false` for a child that still runs, for a traced child's stop
    /// and for every other wait error.
    pub(super) fn released(&mut self) -> bool {
        match self.try_wait() {
            Ok(status) => status.is_some(),
            Err(error) => error.raw_os_error() == Some(libc::ECHILD),
        }
    }

    /// Sends `SIGKILL` to the process `descriptor` names. `pidfd_send_signal`
    /// needs Linux 5.1 or later.
    ///
    /// # Errors
    ///
    /// The `pidfd_send_signal` error, `ESRCH` once the kernel has released the
    /// process.
    pub(super) fn kill(&self) -> io::Result<()> {
        send(self.descriptor.as_fd(), libc::SIGKILL)
    }

    /// Sends `SIGTERM` to the process `descriptor` names, as [`Self::kill`]
    /// sends `SIGKILL`.
    ///
    /// # Errors
    ///
    /// The `pidfd_send_signal` error, `ESRCH` once the kernel has released the
    /// process.
    pub(super) fn terminate(&self) -> io::Result<()> {
        send(self.descriptor.as_fd(), libc::SIGTERM)
    }
}

/// One argument slot of a raw system call: the machine word Linux reads
/// from each argument register on the module's targets.
pub(super) type Word = libc::c_long;

/// `raw` passes `number` and the six `c_long` words in order to the
/// variadic `syscall` wrapper, and returns the call's value, or -1 with the
/// thread's last error set.
///
/// # Safety
///
/// The caller must supply each argument in the form `number` requires: a
/// descriptor the caller holds open across the call, a descriptor number
/// the call only queries, a value, 0 for a null pointer that `number`
/// reads as absent, or an address. Each address the kernel reads or writes
/// through, whether a word or an integer stored in memory the call reads,
/// is an integer the caller took from a pointer by `expose_provenance` or
/// by an `as` cast, which exposes the pointer's provenance as well. For
/// each address, the caller must permit every read and write the call
/// performs through the original pointer. That memory, and each range the
/// kernel reaches through an address stored in it, stays valid for every
/// access the call starts, including accesses after `raw` returns. Each
/// byte the call writes, a partial write on an error included, leaves each
/// live Rust value valid for its type. Where such a write changes a value
/// that a safety invariant covers, such as a length that unsafe code
/// trusts, the invariant holds again before any code relies on it.
/// `number` names a call that either ends the process or returns at most
/// once, to its caller on the calling thread. The one exception is a
/// `clone3` that creates a process: it returns once more, in that process,
/// and the caller must satisfy the `clone3` requirements in [`called`]. A
/// handler,
/// callback or later kernel action that the call registers must be safe at
/// each time it runs. The call's effect must leave each descriptor, mapping
/// and thread that Rust code owns in the state its owner relies on, and
/// each resource that Rust code borrows in the state its owner and the
/// borrow rely on.
pub(super) unsafe fn raw(number: libc::c_long, words: [Word; 6]) -> libc::c_long {
    let [first, second, third, fourth, fifth, sixth] = words;
    // SAFETY: the caller's contract covers the words the call uses, and
    // the kernel ignores each word past the call's own arguments.
    unsafe { libc::syscall(number, first, second, third, fourth, fifth, sixth) }
}

/// `called` decodes the result of system call `number`. The kernel
/// returns the negated error number of a failed call, and the C library's
/// `syscall` returns -1 for each such value with the error number in
/// `errno`.
///
/// # Errors
///
/// `called` returns `Err(errno)` for -1 with `errno` in `1..=MAX_ERRNO`,
/// and `Err(UNDECODED)` for every other negative result.
///
/// # Safety
///
/// The caller must meet the contract of [`raw`] for `number` and `words`.
///
/// A `clone3` that creates a process returns twice: in the calling
/// process, to its caller on the calling thread, and in the created
/// process, on that process's one thread. A caller that reaches `clone3`
/// through `called` must also meet these rules; `create` on AArch64 calls
/// the C library's `syscall` itself, also for a child that shares its
/// memory, and states its rules there:
///
/// - The creation keeps the `CLONE_VM` and `CLONE_SETTLS` bits clear and
///   the `clone3` stack field null, so the child returns on a copy of the
///   calling thread's stack with that thread's thread pointer. The child
///   inherits a copy of each private range except a range advised
///   `MADV_DONTFORK`, which it lacks, or `MADV_WIPEONFORK`, which it reads
///   as zeros. The caller must ensure that the child inherits, with their
///   contents, the stack and each range its return path reads. A shared
///   mapping stays shared between the two processes.
/// - In each of the two processes, the contract of [`raw`] holds for the
///   memory the kernel writes there.
/// - A lock in the copied private memory stays locked in the child if
///   another thread of the parent held it at the creation, and the child
///   can inherit a value that thread had partially updated. The caller
///   must keep the child's return path async-signal-safe: it reads the
///   calling thread's own values alone, calls async-signal-safe functions
///   alone, and leaves the child through `execve` or `_exit`. A signal
///   handler that can run in the child before `execve` or `_exit` must
///   satisfy the same restrictions. `create` meets this rule for a child
///   whose thread ID word the kernel wrote; a child that read the word as
///   0 would return into `create`'s caller.
/// - Until that `execve` or `_exit`, the child's acts on a resource it
///   shares with the parent, such as an open file description or a shared
///   mapping, belong to the call's effect on the resources Rust code owns
///   or borrows.
unsafe fn called(number: libc::c_long, words: [Word; 6]) -> Result<libc::c_long, libc::c_int> {
    // SAFETY: `called` requires its caller to satisfy `raw`'s contract,
    // including the rules for a `clone3` that creates a process.
    decoded(unsafe { raw(number, words) })
}

/// `waits` asks through `descriptor` for the state of a process the caller
/// may wait on: its child, or a process it traces. With `WNOHANG` and
/// `WNOWAIT` the call returns at once and
/// preserves any available exit status for a later wait. `waitid` on a
/// process descriptor needs Linux 5.4 or later.
///
/// # Errors
///
/// `waitid` reports `ECHILD` when `descriptor` names any other process or
/// a process the kernel has already reaped. `waits` returns the
/// `InvalidData` error from [`waited`] when `waitid` returns 0 and leaves
/// a signal number outside {0, `SIGCHLD`}.
///
/// `waits` accepts a `RawFd` so that a caller can probe the descriptor
/// word `clone3` wrote before any value owns it.
pub(super) fn waits(descriptor: RawFd) -> io::Result<()> {
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: with `WNOWAIT` the `waitid` only queries `descriptor`, and
    // the kernel answers `EBADF` for a number that names no open file.
    unsafe { state(descriptor, options) }.map(|_| ())
}

fn waited(descriptor: BorrowedFd<'_>, options: libc::c_int) -> io::Result<Written> {
    // SAFETY: `descriptor` borrows a descriptor that stays open for the
    // borrow.
    unsafe { state(descriptor.as_raw_fd(), options) }
}

/// `descriptor` identifies the child. `waited` returns the state reported
/// by `waitid`: in `signal`, 0 for a running child and `SIGCHLD` for an
/// exited child. For `SIGCHLD`, `code` distinguishes a child's exit from a
/// traced child's stop.
///
/// # Errors
///
/// `waited` returns an error if `descriptor` cannot be represented as
/// `libc::id_t` or if `waitid` fails. It returns `InvalidData` when
/// `waitid` returns 0 and leaves a signal number outside {0, `SIGCHLD`},
/// including [`UNWRITTEN`] if `waitid` leaves `state.si_signo` unchanged.
///
/// # Safety
///
/// The caller must hold `descriptor` open across the call or include
/// `WNOWAIT` in `options`.
unsafe fn state(descriptor: RawFd, options: libc::c_int) -> io::Result<Written> {
    let id = libc::id_t::try_from(descriptor).map_err(io::Error::other)?;
    // SAFETY: `siginfo_t` holds integers and pointers alone, so all-zero
    // bytes are a value of it.
    let mut state: libc::siginfo_t = unsafe { std::mem::zeroed() };
    state.si_signo = UNWRITTEN;
    // SAFETY: `waitid` takes the ID's kind, the ID and the options by
    // value, writes `state`, storage for one `siginfo_t`, and takes a null
    // pointer for the resource record. The caller holds `descriptor` open
    // across the call or passes `WNOWAIT`. The kernel returns `EBADF` for an
    // unassigned descriptor number.
    let waited = unsafe {
        called(
            libc::SYS_waitid,
            [
                Word::from(libc::P_PIDFD),
                Word::from(id),
                (&raw mut state) as usize as Word,
                Word::from(options),
                0,
                0,
            ],
        )
    };
    zero("waitid", waited)?;
    if state.si_signo != 0 && state.si_signo != libc::SIGCHLD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "`waitid` returned 0 and wrote no state",
        ));
    }
    Ok(Written {
        signal: state.si_signo,
        code: state.si_code,
        // SAFETY: the zeroed `state` and the kernel's writes initialize
        // every byte of the status word.
        status: unsafe { status(&state) },
    })
}

/// `STATUS` locates the `c_int` word where the kernel writes a `SIGCHLD`
/// record's status: byte 24 on 64-bit targets and byte 20 on 32-bit
/// targets, x32 included.
const STATUS: usize = if cfg!(target_pointer_width = "64") {
    6
} else {
    5
};

const _: () = assert!(size_of::<libc::siginfo_t>() >= (STATUS + 1) * size_of::<libc::c_int>());

/// # Safety
///
/// The `c_int` at index [`STATUS`] of `state` holds initialized bytes.
pub(super) const unsafe fn status(state: &libc::siginfo_t) -> libc::c_int {
    // SAFETY: `siginfo_t` spans at least `STATUS + 1` `c_int` words, as
    // the assertion above checks, and holds `c_int` fields, so it is
    // aligned for one. The caller guarantees that the bytes of the
    // `STATUS` word of `state` are initialized.
    unsafe { (&raw const *state).cast::<libc::c_int>().add(STATUS).read() }
}

#[derive(Clone, Copy)]
pub(super) struct Written {
    pub(super) signal: libc::c_int,
    pub(super) code: libc::c_int,
    pub(super) status: libc::c_int,
}

impl Written {
    /// The wait status of an exit record, in the layout `waitpid` gives:
    /// the exit code in the second byte, or the ending signal in the low
    /// seven bits with the core flag at `0x80`. `None` for a record that
    /// is no exit, such as a running child's or a traced child's stop.
    pub(super) fn exit(self) -> Option<ExitStatus> {
        let status = match self.code {
            libc::CLD_EXITED => (self.status & 0xff) << 8,
            libc::CLD_KILLED => self.status & 0x7f,
            libc::CLD_DUMPED => (self.status & 0x7f) | 0x80,
            _ => return None,
        };
        (self.signal == libc::SIGCHLD).then(|| ExitStatus::from_raw(status))
    }
}

/// `send` counts each `SIGKILL` attempt in [`SIGNALS`] before the call,
/// including failed attempts.
///
/// # Errors
///
/// The `pidfd_send_signal` error, `ESRCH` once the kernel has released the
/// process.
pub(super) fn send(descriptor: BorrowedFd<'_>, signal: libc::c_int) -> io::Result<()> {
    if signal == libc::SIGKILL {
        SIGNALS.with(|sent| sent.set(sent.get().saturating_add(1)));
    }
    // SAFETY: `descriptor` borrows a descriptor that stays open for the
    // borrow. `pidfd_send_signal` takes the descriptor, the signal and the
    // flags by value and a null `siginfo_t` pointer, which it reads as
    // absent.
    let sent = unsafe {
        called(
            libc::SYS_pidfd_send_signal,
            [
                Word::from(descriptor.as_raw_fd()),
                Word::from(signal),
                0,
                0,
                0,
                0,
            ],
        )
    };
    zero("pidfd_send_signal", sent)
}
